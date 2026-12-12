//! Settled ground cover. The grid owns one stable slot per patch, with the four
//! layered levels side by side. A camera entry is a reference to one level, its
//! figure number and a lap translation. Ordinary entries stay in the arena.
//!
//! One vertex binding holds the two frame words, the draw-order list (room for
//! the entry cap), then the levels. Addresses are in 16-byte words, as read by
//! `fineCameraEntry`. Changing the camera never moves or rewrites a level.

use super::{CoverLook, EntryGpu, FineInstance, FinePlace, Gpu, MeadowGrid, Model, ModelGpu, Src, Toward,
    band, changed_span, entry_dirs, max_entries, storage};

const LEVELS: usize = 4;
const HEADER: usize = 2;
const WORD: u64 = 16;
const DYNAMIC: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct Level {
    pos: [f32; 4],
    origin: [f32; 4],
    // First palette row, first face, still, debug level.
    info: [u32; 4],
}

type Patch = [Level; LEVELS];

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct CopyRef {
    at: u32,
    local: u32,
    shift: [f32; 2],
}

const _: () = assert!(size_of::<Level>() == 48 && size_of::<CopyRef>() == 16);

fn first_level() -> u32 {
    (HEADER + max_entries()) as u32
}

fn patch(inst: &FineInstance, m: &Model, gpu: &ModelGpu) -> Patch {
    let FinePlace::Meadow { pos, still, .. } = inst.place else { unreachable!("a grid patch") };
    let mut out = Patch::default();
    for ((level, lv), g) in out.iter_mut().zip(&m.levels).zip(&gpu.levels) {
        *level = Level {
            pos: [pos[0], pos[1], pos[2], lv.size],
            origin: [lv.origin[0], lv.origin[1], lv.origin[2], m.top],
            info: [gpu.palette, g.first, u32::from(still), band(lv.size) as u32 + 1],
        };
    }
    out
}

impl CopyRef {
    fn level(self, patches: &[Patch]) -> &Level {
        let n = self.at as usize;
        &patches[n / LEVELS][n % LEVELS]
    }

    fn position(self, l: &Level) -> [f32; 4] {
        [l.pos[0] + self.shift[0], l.pos[1], l.pos[2] + self.shift[1], l.pos[3]]
    }

    // entry_dirs for the unposed, identity axes of a cover patch.
    fn dirs(self, l: &Level, dims: [u32; 3], toward: Toward) -> u8 {
        let mut dirs = 0;
        let pos = self.position(l);
        let (rel, lo, hi) = match toward {
            Toward::Along(d) => {
                let eps = 1e-5 * (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                (d, [-eps; 3], [eps; 3])
            }
            Toward::Eye(eye) => (
                [0, 1, 2].map(|i| eye[i] - pos[i]),
                [0, 1, 2].map(|i| l.origin[i]),
                [0, 1, 2].map(|i| l.origin[i] + dims[i] as f32 * pos[3]),
            ),
        };
        for i in 0..3 {
            dirs |= (u8::from(rel[i] > lo[i]) * 2 + u8::from(rel[i] < hi[i])) << (2 * i);
        }
        dirs
    }
}

/// Coalesce nearby edits. A broad rebuild costs one upload, never a queue
/// write per brick. `changed` is in instance order, deduplicated by the grid.
fn spans(changed: &[usize], mut write: impl FnMut(std::ops::Range<usize>)) {
    let Some((&first, rest)) = changed.split_first() else { return };
    let last = *changed.last().unwrap();
    if changed.len() > 128 {
        write(first..last + 1);
        return;
    }
    let (mut start, mut end) = (first, first + 1);
    for &i in rest {
        if i > end + 4 {
            write(start..end);
            start = i;
        }
        end = i + 1;
    }
    write(start..end);
}

pub(super) struct CoverData {
    pub(super) buffer: wgpu::Buffer,
    patches: Vec<Patch>,
    list: Vec<CopyRef>,
    held: Vec<CopyRef>,
}

impl CoverData {
    pub(super) fn new(gpu: &Gpu) -> Self {
        Self {
            buffer: storage(gpu, "core fine copies", u64::from(first_level()) * WORD),
            patches: Vec::new(),
            list: Vec::new(),
            held: Vec::new(),
        }
    }

    /// The first four levels of up to the frame cap of patches have resident
    /// slots. Extra levels or higher grid indices use the full entry path,
    /// so neither the draw cap nor which copies can be kept changes.
    pub(super) fn refresh(&mut self, gpu: &Gpu, grid: &MeadowGrid, look: &CoverLook<'_>) -> u64 {
        let limit = max_entries();
        let changed = &grid.updated[..grid.updated.partition_point(|&i| i < limit)];
        let Some(&last_index) = changed.last() else { return 0 };
        // Retain unused slots, even after a list shrinks. A slot that becomes
        // a patch again is always among the grid's updates.
        let last = self.patches.len().max(last_index + 1);
        self.patches.resize(last, Patch::default());
        for &i in changed {
            let inst = &look.instances[grid.first + i];
            self.patches[i] = patch(inst, &look.models[inst.model], &look.gpu_models[inst.model]);
        }
        let start = u64::from(first_level()) * WORD;
        let stride = size_of::<Patch>() as u64;
        let grow = start + stride * last as u64 > self.buffer.size();
        if grow {
            let room = last.next_power_of_two().min(max_entries());
            self.buffer = storage(gpu, "core fine copies", start + stride * room as u64);
            self.held.clear();
        }
        let mut bytes = 0;
        let mut write = |range: std::ops::Range<usize>| {
            let offset = start + stride * range.start as u64;
            let data = bytemuck::cast_slice(&self.patches[range]);
            gpu.queue.write_buffer(&self.buffer, offset, data);
            bytes += data.len() as u64;
        };
        if grow {
            write(0..last);
        } else {
            spans(changed, write);
        }
        bytes
    }

    pub(super) fn begin(&mut self, look: &CoverLook<'_>) {
        self.list.clear();
        self.list.push(bytemuck::cast(super::super::meadow::BANDS));
        self.list.push(bytemuck::cast([look.focal.to_bits(), look.cover_far_px.to_bits(), u32::from(look.debug), first_level()]));
    }

    pub(super) fn push(&mut self, src: Src, first: usize, laps: &[(f32, f32)], entries: &mut Vec<EntryGpu>, full: impl FnOnce() -> EntryGpu) {
        if let Src::Cover { inst, local, lap, level, settled: true } = src
            && let Some(row) = (inst as usize).checked_sub(first)
            && row < self.patches.len() && usize::from(level) < LEVELS
        {
            let at = (row * LEVELS + usize::from(level)) as u32;
            let (dx, dz) = laps[lap as usize];
            self.list.push(CopyRef { at, local, shift: [dx, dz] });
        } else {
            self.list.push(CopyRef { at: entries.len() as u32, local: DYNAMIC, shift: [0.; 2] });
            entries.push(full());
        }
    }

    pub(super) fn dirs(&self, i: usize, dims: [u32; 3], toward: Toward, entries: &[EntryGpu]) -> u8 {
        let copy = self.list[HEADER + i];
        if copy.local == DYNAMIC {
            entry_dirs(&entries[copy.at as usize], dims, toward)
        } else {
            copy.dirs(copy.level(&self.patches), dims, toward)
        }
    }

    pub(super) fn upload(&mut self, gpu: &Gpu) -> u64 {
        let (from, to) = changed_span(&self.list, &self.held);
        if from < to {
            gpu.queue.write_buffer(&self.buffer, from as u64 * WORD, bytemuck::cast_slice(&self.list[from..to]));
        }
        std::mem::swap(&mut self.held, &mut self.list);
        ((to - from) as u64) * WORD
    }

    #[cfg(test)]
    pub(super) fn uploads(&self) -> [(u64, &[u8]); 2] {
        [(0, bytemuck::cast_slice(&self.held)), (u64::from(first_level()) * WORD, bytemuck::cast_slice(&self.patches))]
    }

    /// Expand the device's two kinds of record to the same logical entries for
    /// the independent full-walk, seam and cap comparisons.
    #[cfg(test)]
    pub(super) fn logical(&self, entries: &[EntryGpu]) -> Vec<u8> {
        if self.held.is_empty() {
            return bytemuck::cast_slice(entries).to_vec();
        }
        let params: [u32; 4] = bytemuck::cast(self.held[1]);
        let mut out = Vec::new();
        let mut dynamic = 0;
        for &copy in &self.held[HEADER..] {
            if copy.local == DYNAMIC {
                out.extend_from_slice(bytemuck::bytes_of(&entries[copy.at as usize]));
                dynamic += 1;
                continue;
            }
            let l = copy.level(&self.patches);
            let e = EntryGpu {
                pos: copy.position(l),
                ax: [1., 0., 0., 0.], ay: [0., 1., 0., 0.], az: [0., 0., 1., 0.],
                origin: l.origin,
                sway: [f32::from_bits(params[0]), l.info[2] as f32, -2., f32::from_bits(params[1])],
                k: [-1, copy.local as i32, l.info[0] as i32, (l.info[3] * params[2]) as i32],
                cast: bytemuck::cast(self.held[0]),
                face: [l.info[1], 0, 0, 0],
                ..Default::default()
            };
            out.extend_from_slice(bytemuck::bytes_of(&e));
        }
        out.extend_from_slice(bytemuck::cast_slice(&entries[dynamic..]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_laps_share_one_level_and_cull_against_their_own_boxes() {
        let mut patches = [Patch::default(); 2];
        patches[1][2] = Level {
            pos: [3., 2., 4., 0.5], origin: [-1., 0., -1., 2.], info: [17, 29, 1, 3],
        };
        let a = CopyRef { at: 6, local: 12, shift: [0., 0.] };
        let b = CopyRef { shift: [32., -16.], ..a };
        let level = a.level(&patches);
        assert!(std::ptr::eq(level, b.level(&patches)));
        assert_eq!(b.position(level), [35., 2., -12., 0.5]);
        let dims = [4, 2, 4];
        let eye = Toward::Eye([8., 9., 0.]);
        // A faces +x, +y, -z. The translated copy faces -x, +y, +z.
        assert_eq!(a.dirs(level, dims, eye), 0b01_10_10);
        assert_eq!(b.dirs(level, dims, eye), 0b10_10_01);
        for r in [a, b] {
            let full = EntryGpu {
                pos: r.position(level), origin: level.origin, k: [-1, 12, 17, 0],
                ax: [1., 0., 0., 0.], ay: [0., 1., 0., 0.], az: [0., 0., 1., 0.],
                sway: [10., 1., -2., 0.], ..Default::default()
            };
            for toward in [eye, Toward::Eye([2., 3., 4.]), Toward::Along([0., -1., 0.25])] {
                assert_eq!(r.dirs(level, dims, toward), entry_dirs(&full, dims, toward));
            }
        }
    }

    #[test]
    fn sparse_patch_changes_leave_the_middle_resident() {
        let mut writes = Vec::new();
        spans(&[], |r| writes.push(r));
        assert!(writes.is_empty());
        spans(&[1, 2, 1000], |r| writes.push(r));
        assert_eq!(writes, [1..3, 1000..1001]);
        let mut page = vec![0; 1001];
        for range in writes {
            page[range].fill(1);
        }
        assert_eq!(page.iter().sum::<u32>(), 3);
        let mut whole = Vec::new();
        spans(&(0..1000).collect::<Vec<_>>(), |r| whole.push(r));
        assert_eq!(whole.len(), 1);
        assert_eq!(whole[0], 0..1000);
    }
}
