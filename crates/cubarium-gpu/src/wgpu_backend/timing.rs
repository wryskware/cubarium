//! Encoder-scoped timestamp readback; discarded encoders never submit callbacks.
#![forbid(unsafe_code)]
use super::Gpu;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
};
pub struct Timing {
    values: Arc<Mutex<BTreeMap<u64, (Vec<u64>, [u32; 2])>>>,
    pending: VecDeque<Option<(u64, usize)>>,
    next: u64,
    done: Option<u64>,
    slots: Vec<Frame>,
}
#[derive(Clone)]
pub struct Frame {
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    ticket: u64,
    count: u32,
    ready: Arc<std::sync::atomic::AtomicBool>,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            values: Default::default(),
            pending: Default::default(),
            next: 0,
            done: None,
            slots: Vec::new(),
        }
    }
}
impl Timing {
    pub fn begin(&mut self, gpu: &Gpu, count: u32) -> Option<Frame> {
        if !gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS)
        {
            self.pending.push_back(None);
            return None;
        }
        if self.slots.is_empty() {
            self.slots = (0..crate::voxel::STAGING_RING)
                .map(|_| Frame {
                    queries: gpu.query_set(&wgpu::QuerySetDescriptor {
                        label: Some("frame timing"),
                        ty: wgpu::QueryType::Timestamp,
                        count,
                    }),
                    resolve: gpu.buffer(&wgpu::BufferDescriptor {
                        label: Some("resolved timestamps"),
                        size: u64::from(count) * 8,
                        usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                        mapped_at_creation: false,
                    }),
                    read: gpu.buffer(&wgpu::BufferDescriptor {
                        label: Some("timestamp readback"),
                        size: u64::from(count) * 8 + 8,
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    }),
                    ticket: 0,
                    count,
                    ready: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                })
                .collect();
        }
        let ticket = self.next;
        let Some(slot) = self
            .slots
            .iter()
            .position(|slot| slot.ready.load(std::sync::atomic::Ordering::Acquire))
        else {
            self.pending.push_back(None);
            return None;
        };
        self.slots[slot]
            .ready
            .store(false, std::sync::atomic::Ordering::Release);
        self.next += 1;
        self.pending.push_back(Some((ticket, slot)));
        let mut frame = self.slots[slot].clone();
        frame.ticket = ticket;
        Some(frame)
    }

    pub fn finish(&self, encoder: &mut wgpu::CommandEncoder, frame: Frame) {
        encoder.resolve_query_set(&frame.queries, 0..frame.count, &frame.resolve, 0);
        encoder.copy_buffer_to_buffer(
            &frame.resolve,
            0,
            &frame.read,
            0,
            u64::from(frame.count) * 8,
        );
        let buffer = frame.read.clone();
        let values = self.values.clone();
        let ticket = frame.ticket;
        let count = frame.count as usize;
        let ready = frame.ready.clone();
        encoder.map_buffer_on_submit(&frame.read, wgpu::MapMode::Read, .., move |result| {
            if result.is_ok() {
                if let Ok(view) = buffer.slice(..).get_mapped_range() {
                    let end = count * 8;
                    let stamps = view[..end]
                        .chunks_exact(8)
                        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
                        .collect();
                    let aux = [
                        u32::from_le_bytes(view[end..end + 4].try_into().unwrap()),
                        u32::from_le_bytes(view[end + 4..end + 8].try_into().unwrap()),
                    ];
                    drop(view);
                    buffer.unmap();
                    values
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(ticket, (stamps, aux));
                }
            }
            ready.store(true, std::sync::atomic::Ordering::Release);
        });
    }
    /// Retire a picture in submission order. A frame without a query slot
    /// must not inherit the previous frame's timestamps.
    pub fn retire(&mut self) {
        self.done = self.pending.pop_front().flatten().map(|(ticket, _)| ticket);
        if let Some(ticket) = self.done {
            self.values
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retain(|&key, _| key >= ticket);
        }
    }
    /// For an independently submitted stream (the world feed), collect each
    /// completed query once. A late callback stays eligible for the next call.
    /// Use this instead of retiring one ticket per displayed picture.
    pub fn take_completed(&mut self) -> impl Iterator<Item = (Vec<u64>, [u32; 2])> + use<> {
        self.pending.clear();
        self.done = None;
        let mut values = self.values.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *values).into_values()
    }
    pub fn discard(&mut self) {
        if let Some(Some((ticket, slot))) = self.pending.pop_back() {
            self.slots[slot]
                .ready
                .store(true, std::sync::atomic::Ordering::Release);
            self.values
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&ticket);
        }
    }
    pub fn stamps(&self) -> Option<Vec<u64>> {
        self.stamps_and_aux().map(|(s, _)| s)
    }
    pub fn stamps_and_aux(&self) -> Option<(Vec<u64>, [u32; 2])> {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&self.done?)
            .cloned()
    }
}
#[cfg(test)]
mod tests {
    use super::Timing;

    #[test]
    fn an_untimed_picture_does_not_repeat_the_last_sample() {
        let mut timer = Timing::default();
        timer.pending.extend([Some((0, 0)), None]);
        timer.values.lock().unwrap().insert(0, (vec![1, 2], [0; 2]));
        timer.retire();
        assert_eq!(timer.stamps(), Some(vec![1, 2]));
        timer.retire();
        assert_eq!(timer.stamps(), None);
    }

    #[test]
    fn independent_submissions_are_collected_once_even_when_late_or_batched() {
        let mut timer = Timing::default();
        timer.pending.extend([Some((0, 0)), None, Some((1, 1))]);
        assert_eq!(timer.take_completed().count(), 0);
        for i in [1, 0] {
            timer.values.lock().unwrap().insert(i, (vec![i, i + 1], [i as u32, 0]));
        }
        let values: Vec<_> = timer.take_completed().collect();
        assert_eq!(values, [(vec![0, 1], [0, 0]), (vec![1, 2], [1, 0])]);
        assert!(timer.pending.is_empty());
        assert_eq!(timer.take_completed().count(), 0);
    }
}

impl Frame {
    pub fn stamp(&self, encoder: &mut wgpu::CommandEncoder, index: u32) {
        encoder.write_timestamp(&self.queries, index);
    }
    pub fn read_buffer(&self) -> &wgpu::Buffer {
        &self.read
    }
    pub fn aux_offset(&self) -> u64 {
        u64::from(self.count) * 8
    }
}
