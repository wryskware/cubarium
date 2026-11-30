//! **Life bins** (render-feed plan §5.3): the expanded plant cells, binned by brick, that the
//! compose ([`super::WorldFeed::record_compose`]) resolves over air. RF-LIFE's expansion
//! produces them on the GPU; [`LifeBins::build`] packs them on the CPU (tests and tools).
//!
//! Layout, both storage buffers:
//! - `offsets: array<u32, bricks + 1>`: brick `b`'s entries are `cells[offsets[b] ..
//!   offsets[b + 1]]` for compact tool inputs. The resident GPU directory uses two words
//!   per brick (start and end), followed by its format tag;
//! - `cells: array<vec4<u32>>`, one entry a life cell:
//!   - `w0` = the cell within its brick, `x & 7 | (y & 7) << 3 | (z & 7) << 6` (9 bits)
//!     | priority (3 bits) << 9 | slot (20 bits) << 12;
//!   - `w1` = the life bits, the texel's `r >> 2` (part in bits 0–2, glyph in 3–5)
//!     | `b` << 8 | leaving << 24;
//!   - `w2` = the producer's own index of the cell (RF-LIFE: its index in `LifeOut::cells` and
//!     `keys`); the compose does not read it;
//!   - `w3` = the stand's place in the CPU stamp's order (RF-CLAIM-ORDER: `life_expand.wgsl`'s
//!     `orderKey`, by site and face layer); of one rank the higher wins.
//!
//! This is RF-LIFE's `life_feed::LifeBins` (commit 520a5203) field for field; RF-SWITCH keeps
//! one of the two.
//!
//! Priority: 0 over-plant mark, 1 plant, 2 leaving plant (taken only where the cell is dry and
//! holds no vine), 3 mark. In a cell the lowest `(priority, a trunk before a crown)` wins, then
//! the highest order (`w3`: the stand `Stands::place` stamps later), then the earliest entry in
//! the brick (RF-LIFE's order within a brick is not fixed, so only entries of one stand could
//! tie that way); the mark lane's word ranks as 0 (over plants) or 3 and wins a tie. A plant
//! cell writes `a` = 0. RF-LIFE ORs the bricks it changed into [`super::WorldFeed::dirty`].
#![forbid(unsafe_code)]

use anyhow::{Result, ensure};

use super::super::Gpu;
use crate::voxel::{BRICK, brick_dims, brick_of};

/// The life bins the compose reads. The buffers need `STORAGE` usage; `offsets` holds at
/// least `bricks + 1` words and `cells` at least one entry.
#[derive(Clone, Debug)]
pub struct LifeBins {
    pub offsets: wgpu::Buffer,
    pub cells: wgpu::Buffer,
    /// Bricks of the world the bins are for.
    pub bricks: u32,
}

/// One life cell, as [`LifeBins::build`] takes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LifeCell {
    /// Texture order, `(z·h + y)·w + x`.
    pub cell: u32,
    /// 0 over-plant mark, 1 plant, 2 leaving plant, 3 mark.
    pub priority: u8,
    /// The instance slot (20 bits).
    pub slot: u32,
    /// The texel's `r >> 2`: part | glyph << 3 (6 bits).
    pub life: u8,
    /// The texel's `b` (the plant byte).
    pub b: u8,
    pub leaving: bool,
    /// The stand's place in the stamp's order (`w3`): of one rank the higher wins.
    pub order: u32,
}

impl LifeCell {
    /// The entry's `w0` and `w1` in a world `w` wide and `h` high.
    pub fn words(&self, w: u32, h: u32) -> [u32; 4] {
        let (x, y, z) = (self.cell % w, self.cell / w % h, self.cell / (w * h));
        let local = x % BRICK + BRICK * (y % BRICK) + BRICK * BRICK * (z % BRICK);
        [
            local | u32::from(self.priority) << 9 | self.slot << 12,
            u32::from(self.life) | u32::from(self.b) << 8 | u32::from(self.leaving) << 24,
            0,
            self.order,
        ]
    }
}

fn buffer(gpu: &Gpu, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let mut padded = bytes.to_vec();
    padded.resize(bytes.len().max(16), 0);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: padded.len() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    gpu.queue.write_buffer(&buffer, 0, &padded);
    buffer
}

impl LifeBins {
    /// [`LifeBins::compose_source`]'s edits, in order. Declared so the shader listing guard
    /// (`single_exit_tests::unlisted_edited`) applies exactly the edits the app makes.
    pub(crate) const COMPOSE_EDITS: &[(&str, &str)] = &[
        ("let o0 = bin_offsets[brick];", "let o0 = bin_offsets[binDirectoryIndex(brick)];"),
        ("let o1 = bin_offsets[brick + 1u];", "let o1 = bin_offsets[binDirectoryIndex(brick) + 1u];"),
    ];

    /// The resident feed supplies independent begin/end pairs for each brick.
    /// CPU-built bins and raw compact tool inputs keep the original prefix layout.
    pub(crate) fn compose_source(source: &str) -> String {
        let source = Self::COMPOSE_EDITS.iter().fold(source.to_owned(), |s, (from, to)| s.replace(from, to));
        format!("{source}\n{}", include_str!("../render_core/plant_bin_directory.wgsl"))
    }

    /// No life cells in a `dims` world.
    pub fn empty(gpu: &Gpu, dims: (u32, u32, u32)) -> LifeBins {
        Self::build(gpu, dims, &[]).expect("no cells always bin")
    }

    /// `cells` binned by brick, each brick's in the order given.
    pub fn build(gpu: &Gpu, dims: (u32, u32, u32), cells: &[LifeCell]) -> Result<LifeBins> {
        let (w, h, d) = dims;
        let (bw, bh, bd) = brick_dims(w, h, d);
        let bricks = (bw * bh * bd) as usize;
        let n = w * h * d;
        let brick = |c: u32| brick_of(w, h, c % w, c / w % h, c / (w * h)) as usize;
        let mut offsets = vec![0u32; bricks + 1];
        for c in cells {
            ensure!(c.cell < n, "a life cell {} past the world's {n}", c.cell);
            ensure!(c.priority < 8 && c.slot < 1 << 20 && c.life < 64, "a life cell's fields overflow: {c:?}");
            offsets[brick(c.cell) + 1] += 1;
        }
        for b in 0..bricks {
            offsets[b + 1] += offsets[b];
        }
        let mut fill = offsets.clone();
        let mut words = vec![[0u32; 4]; cells.len()];
        for c in cells {
            let at = &mut fill[brick(c.cell)];
            words[*at as usize] = c.words(w, h);
            *at += 1;
        }
        Ok(LifeBins {
            offsets: buffer(gpu, "life bin offsets", bytemuck::cast_slice(&offsets)),
            cells: buffer(gpu, "life bin cells", bytemuck::cast_slice(&words)),
            bricks: bricks as u32,
        })
    }
}
