//! Size the terrain and plant lighting queues from the jobs a picture asked for.
//! Each pass has its own limit, demand history and asynchronous read-back. FAR-512 gave
//! the split extra pass room for 1.5 jobs a pixel of the picture (190 MiB at 3840x2160 on
//! 16 bytes a job), though only the listed pixels' other texels make jobs. The plan counts
//! every job it asks for, room or not (`msJobs.head.count`); that count is read back as a
//! frame is submitted, never waited for, and the room follows it: up at once to half again
//! what was asked when a frame asked for more than seven eighths of it, down to that after
//! [`QUIET_READS`] read-backs that all asked for less than half of it. Never past today's
//! room ([`cap`]), never under [`FLOOR_JOBS`] (or today's room, if that is less).
//!
//! A frame past the room loses nothing: a listed pixel whose jobs found no room is shaded
//! in `extra` itself, as with the split off (`mesh_shade.wgsl` `extraPlan`), which
//! `core_tests/far_split.rs` holds to the same picture byte for byte. Only its time differs,
//! on the frames between a jump in the listed pixels and the read-back that grows the room.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::Gpu;

/// The least room, in jobs (1 MiB), unless today's room is less.
pub(crate) const FLOOR_JOBS: u64 = 1 << 16;
/// Rooms are whole multiples of this many jobs (64 KiB).
const GRAIN: u64 = 1 << 12;
/// Read-backs, all asking for under half the room, after which it shrinks to fit.
pub(crate) const QUIET_READS: u32 = 120;
/// Frames a read-back may stay unmapped before it is given up and made again (a frame whose
/// encoder was dropped unsubmitted maps nothing).
const READ_PATIENCE: u32 = 64;

/// Today's room for a picture of `px` pixels: 1.5 jobs a pixel (FAR-512), at least 64.
pub(crate) fn cap(px: u64) -> u64 {
    (px * 3).div_ceil(2).max(64)
}

/// The room's size and its history since it last changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Room {
    /// Jobs the next allocation holds (before the picture's [`cap`]).
    pub(crate) jobs: u64,
    /// The most a read-back asked for since the room last changed or was last checked.
    peak: u64,
    quiet: u32,
}

impl Room {
    pub(crate) fn new() -> Self {
        Self::starting(FLOOR_JOBS)
    }

    /// A room of `jobs` (a test's).
    pub(crate) fn starting(jobs: u64) -> Self {
        Self { jobs, peak: 0, quiet: 0 }
    }

    /// The room for a picture of `px` pixels, with a floor of `floor` jobs.
    pub(crate) fn for_picture(&self, px: u64, floor: u64) -> u64 {
        let cap = cap(px);
        self.jobs.clamp(floor.min(cap), cap)
    }

    /// A frame of `px` pixels asked for `want` jobs: whether the room for it changes.
    pub(crate) fn asked(&mut self, want: u64, px: u64, floor: u64) -> bool {
        self.fit(want, cap(px), floor)
    }

    /// Fit a queue whose maximum is supplied by the pass. Both limits count jobs.
    pub(crate) fn fit(&mut self, want: u64, cap: u64, floor: u64) -> bool {
        let lo = floor.min(cap);
        let now = self.jobs.clamp(lo, cap);
        let fit = |n: u64| (n + n / 2).next_multiple_of(GRAIN).clamp(lo, cap);
        if want * 8 > now * 7 {
            self.peak = 0;
            self.quiet = 0;
            let grown = fit(want);
            if grown > now {
                self.jobs = grown;
                return true;
            }
            return false;
        }
        self.peak = self.peak.max(want);
        self.quiet += 1;
        if self.quiet < QUIET_READS {
            return false;
        }
        // The window's largest ask was under half the room: down to half again that ask (the
        // independent tests found the code asked for a peak under a third, against the rule
        // written above; an ask at 5M of the 4K room's 12.4M never gave memory back).
        let peak = self.peak;
        let shrunk = fit(peak);
        self.peak = 0;
        self.quiet = 0;
        if 2 * peak <= now && shrunk < now {
            self.jobs = shrunk;
            return true;
        }
        false
    }
}

/// Both job heads contain groups, y, z, count. Keep only one read outstanding per pass.
pub(crate) struct Counts {
    read: wgpu::Buffer,
    ready: Arc<AtomicBool>,
    got: Arc<Mutex<Option<u32>>>,
    waited: u32,
    /// Read-backs taken (tests).
    pub(crate) taken: u64,
}

impl Counts {
    pub(crate) fn new(gpu: &Gpu) -> Self {
        Self {
            read: gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("lighting job count"),
                size: 16,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            ready: Arc::new(AtomicBool::new(true)),
            got: Default::default(),
            waited: 0,
            taken: 0,
        }
    }

    /// The jobs the last read-back frame asked for, once it is back.
    pub(crate) fn take(&mut self, gpu: &Gpu) -> Option<u32> {
        if !self.ready.load(Ordering::Acquire) {
            self.waited += 1;
            if self.waited > READ_PATIENCE {
                *self = Self { taken: self.taken, ..Self::new(gpu) };
            }
            return None;
        }
        let got = self.got.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.taken += u64::from(got.is_some());
        got
    }

    /// Read the jobs' head of `jobs` back as `encoder` is submitted, unless one is out.
    pub(crate) fn read(&mut self, encoder: &mut wgpu::CommandEncoder, jobs: &wgpu::Buffer) {
        if !self.ready.load(Ordering::Acquire) {
            return;
        }
        self.ready.store(false, Ordering::Release);
        self.waited = 0;
        encoder.copy_buffer_to_buffer(jobs, 0, &self.read, 0, 16);
        let (read, ready, got) = (self.read.clone(), self.ready.clone(), self.got.clone());
        encoder.map_buffer_on_submit(&self.read, wgpu::MapMode::Read, .., move |result| {
            if result.is_ok() {
                if let Ok(view) = read.slice(..).get_mapped_range() {
                    let count = u32::from_le_bytes(view[12..16].try_into().unwrap());
                    drop(view);
                    read.unmap();
                    *got.lock().unwrap_or_else(|e| e.into_inner()) = Some(count);
                }
            }
            ready.store(true, Ordering::Release);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PX: u64 = 3840 * 2160;

    #[test]
    fn the_job_room_starts_at_the_floor_and_never_passes_todays_room() {
        let room = Room::new();
        assert_eq!(room.for_picture(PX, FLOOR_JOBS), FLOOR_JOBS);
        // A small picture's room is today's whole room (the floor is more than it).
        let small = 96 * 64;
        assert_eq!(room.for_picture(small, FLOOR_JOBS), cap(small));
        let mut room = Room::new();
        assert!(room.asked(10 * PX, PX, FLOOR_JOBS));
        assert_eq!(room.for_picture(PX, FLOOR_JOBS), cap(PX), "asked for more than today's room: today's");
    }

    #[test]
    fn a_frame_asking_for_most_of_the_room_grows_it_to_half_again_at_once() {
        let mut room = Room::new();
        let want = 3 * FLOOR_JOBS;
        assert!(room.asked(want, PX, FLOOR_JOBS));
        let r = room.for_picture(PX, FLOOR_JOBS);
        assert!(r >= want + want / 2 && r < want + want / 2 + GRAIN, "{want} asked: room {r}");
        // Seven eighths of it is still in; just past grows again.
        assert!(!room.asked(r * 7 / 8, PX, FLOOR_JOBS));
        assert!(room.asked(r * 7 / 8 + 1, PX, FLOOR_JOBS));
        assert!(room.for_picture(PX, FLOOR_JOBS) > r);
    }

    #[test]
    fn the_room_shrinks_only_after_quiet_reads_all_under_half_and_to_their_peak() {
        let mut room = Room::new();
        room.asked(1_000_000, PX, FLOOR_JOBS);
        let big = room.for_picture(PX, FLOOR_JOBS);
        // Under half, but not for long enough: kept.
        for _ in 0..QUIET_READS - 1 {
            assert!(!room.asked(100_000, PX, FLOOR_JOBS));
        }
        assert_eq!(room.for_picture(PX, FLOOR_JOBS), big);
        assert!(room.asked(200_000, PX, FLOOR_JOBS), "the quiet window's last read shrinks it");
        let small = room.for_picture(PX, FLOOR_JOBS);
        assert!(small >= 300_000 && small < 300_000 + GRAIN, "fits the window's peak (200000) and half again: {small}");
        // A window whose peak is more than half the room keeps it.
        for _ in 0..QUIET_READS {
            assert!(!room.asked(small * 5 / 8, PX, FLOOR_JOBS));
        }
        assert_eq!(room.for_picture(PX, FLOOR_JOBS), small);
        // A grow restarts the window.
        let mut room = Room::new();
        room.asked(1_000_000, PX, FLOOR_JOBS);
        for _ in 0..QUIET_READS / 2 {
            room.asked(10, PX, FLOOR_JOBS);
        }
        let r = room.for_picture(PX, FLOOR_JOBS);
        assert!(room.asked(r, PX, FLOOR_JOBS));
        for _ in 0..QUIET_READS - 1 {
            assert!(!room.asked(10, PX, FLOOR_JOBS));
        }
        assert!(room.asked(10, PX, FLOOR_JOBS));
        assert_eq!(room.for_picture(PX, FLOOR_JOBS), FLOOR_JOBS, "nothing asked: the floor");
    }
}
