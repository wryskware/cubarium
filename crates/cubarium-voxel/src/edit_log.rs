//! **The terrain change record** (TERRAIN-EDITS, `design/colony-sim-roadmap-2026-10-19.md` §8
//! "Engine lessons" 1; first as PATH-S1's solidity log, `design/pathfinding-plan-2026-10-18.md`
//! §3.1): every committed material change as an old → new diff, versioned by **batch**, read by
//! every system built from terrain.
//!
//! # The record
//!
//! - **One batch, one version.** A dig or build order is committed whole
//!   ([`crate::World::apply_batch`]): every cell it changes is one [`Edit`] (`cell`, `was`,
//!   `now`), the world's `terrain_version` moves by one, and — when any of its cells turned
//!   solid or void — its `solid_version` by one. A single `Command::SetMaterial` is a batch of
//!   one; [`crate::generate::repair_isolated`] commits its pockets as one batch. A cell written
//!   twice in a batch is one edit (first `was`, last `now`); a write that keeps the material is
//!   no edit; a batch with no edit moves no version. Those two version bumps are the batch's
//!   one notification: a reader compares the version it last saw.
//! - **Grouped by chunk.** A batch's edits are held in [`EDIT_CHUNK`]-column chunk order
//!   (`chunk = (z / EDIT_CHUNK) · ⌈width / EDIT_CHUNK⌉ + x / EDIT_CHUNK`, [`chunk_of`]), cell
//!   order within a chunk, so a reader keyed on chunks walks each chunk's run once.
//! - **Two views.** [`TerrainLog::edits_since`] gives the material diffs after a
//!   `terrain_version`, oldest batch first: what a reader of materials (the sky cache, the
//!   void runs, the read copy, the GPU snapshot) patches from. [`TerrainLog::since`] gives
//!   the cells whose **solidity** flipped after a `solid_version`: what a reader of solidity
//!   alone (the route graph, the water's sleeping columns) patches from; a soil ↔ rock change
//!   is not in it and does not move that version.
//! - **Bounded.** The ring keeps the last [`TERRAIN_LOG_CAP`] edits. A reader whose version
//!   is older than an edit the ring dropped — or a version the log never had — gets `None`
//!   and rebuilds globally, as every reader did before the record.
//!
//! **A cache, not state:** not serialized. A decoded world starts with an empty log at
//! solid version 0 and its saved terrain version; it answers "nothing since" only for the
//! version it holds. Every reader keys on the world's runtime identity as well
//! ([`crate::VoxelView::terrain_cache_key`], [`crate::VoxelView::solid_cache_key`]), and a
//! decoded or cloned world has a fresh one.

use std::collections::VecDeque;

use crate::{Config, Material};
use cubarium_rules::wrap::{Span, Wrap};

/// The most edits the ring keeps (a cache size). A reader further behind than this rebuilds
/// globally. 24 bytes an entry, so 768 KiB when full; a dig order of more cells than this is
/// committed whole and every reader rebuilds once. 32³ (DIG-512): a 3 m pit (24³ = 13 824
/// cells) is listed, where 8 192 sent every reader (the GPU pack among them) global.
pub const TERRAIN_LOG_CAP: usize = 32_768;

/// The old name of [`TERRAIN_LOG_CAP`] (PATH-S1), kept for its readers: the ring holds at
/// most this many solidity flips, because every flip is an edit.
pub const SOLID_LOG_CAP: usize = TERRAIN_LOG_CAP;

/// The edge, in columns, of the chunks a batch's edits are grouped by: the route graph's
/// chunk (`cubarium_voxel_fauna::route_l0::CHUNK`).
pub const EDIT_CHUNK: u32 = 32;

/// The chunk a cell's edits are grouped under: `(z / EDIT_CHUNK) · ⌈width / EDIT_CHUNK⌉ +
/// x / EDIT_CHUNK` of its column.
pub fn chunk_of(config: &Config, cell: usize) -> u32 {
    let (x, _, z) = config.coords(cell);
    (z / EDIT_CHUNK) * config.width.div_ceil(EDIT_CHUNK) + x / EDIT_CHUNK
}

/// **One committed material change**: cell `cell` (`Config::index`) went from `was` to
/// `now` in the batch that made terrain version `version`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Edit {
    pub cell: u32,
    pub was: Material,
    pub now: Material,
    /// The terrain version its batch made.
    pub version: u64,
}

impl Edit {
    /// Whether it changed the cell's passage class ([`Material::passage`]): void, solid or
    /// door. Air↔solid as before, and also Air↔Door and Door↔Wall/Rock/Soil, so a door
    /// built or taken out moves the solid version and every warm route graph patches.
    pub fn flips(&self) -> bool {
        self.was.passage() != self.now.passage()
    }
}

/// How far, in cells, a cell `dy` rows above a face can sit sideways and still be sampled
/// by one of that face's sky rays ([`crate::VoxelView::sky_visibility`]): the lowest rays
/// climb at 30°, so `dy · cot 30°`, rounded up, plus one for the sample's own cell and the
/// origin's half cell.
pub fn sky_reach(dy: u32) -> i64 {
    (f64::from(dy) * 3f64.sqrt()).ceil() as i64 + 1
}

/// **The faces whose sky visibility a batch of edits can change** (TERRAIN-EDITS): a face's
/// rays start on its top face and only climb, so an edit at row `ey` reaches the faces of
/// rows below `ey` within [`sky_reach`]`(ey − y)` columns (wrapped in `x`; in `z` clipped on
/// a ring, where a ray leaves the world, and wrapped on a torus, WRAP-CORE). The cone is
/// boxed per [`EDIT_CHUNK`] chunk run of edits (they come chunk by chunk), so a dig order is
/// one widening box: a superset of the cone, never a subset. A box's span on a row is a
/// [`Span`] per axis, so a box across either seam is one box.
#[derive(Clone, Debug)]
pub struct SkyCone {
    /// `(x0, x1, z0, z1, top row)` per chunk run, `x` and `z` canonical and `x0 <= x1`,
    /// `z0 <= z1` (a chunk never crosses a seam).
    boxes: Vec<(i64, i64, i64, i64, u32)>,
    wrap: Wrap,
}

impl Default for SkyCone {
    fn default() -> SkyCone {
        SkyCone { boxes: Vec::new(), wrap: Wrap::ring(1, 1) }
    }
}

impl SkyCone {
    /// The cone of `edits` in a world of `config`'s shape.
    pub fn of(config: &Config, edits: &[Edit]) -> SkyCone {
        let mut boxes: Vec<(i64, i64, i64, i64, u32)> = Vec::new();
        let mut last = None;
        for e in edits {
            let chunk = chunk_of(config, e.cell as usize);
            let (x, y, z) = config.coords(e.cell as usize);
            let (x, z) = (i64::from(x), i64::from(z));
            match boxes.last_mut() {
                Some(b) if last == Some(chunk) => *b = (b.0.min(x), b.1.max(x), b.2.min(z), b.3.max(z), b.4.max(y)),
                _ => boxes.push((x, x, z, z, y)),
            }
            last = Some(chunk);
        }
        SkyCone { boxes, wrap: config.wrap() }
    }

    /// Box `b`'s span on row `y`, `x` then `z`: the box grown by its reach on that row, the
    /// whole axis once where that is as wide as the world, `z` clipped on a ring.
    fn span(&self, b: &(i64, i64, i64, i64, u32), y: u32) -> (Span, Span) {
        let r = sky_reach(b.4 - y);
        let x = self.wrap.x_interval(b.0 - r, b.1 + r);
        let z = self.wrap.z_interval(b.2 - r, b.3 + r).expect("a box of edited cells lies in the world");
        (x, z)
    }

    /// How many face slots the cone's boxes cover (a box's overlap with another counted
    /// twice).
    pub fn volume(&self) -> usize {
        let mut v = 0usize;
        for b in &self.boxes {
            for y in 0..b.4 {
                let (x, z) = self.span(b, y);
                v += x.len as usize * z.len as usize;
            }
        }
        v
    }

    /// Every face `(x, y, z)` in the cone (`x` in `0..width`, `z` in `0..depth`), box by box; a
    /// face two boxes share comes twice.
    pub fn for_each(&self, mut f: impl FnMut(u32, u32, u32)) {
        for b in &self.boxes {
            for y in 0..b.4 {
                let (xs, zs) = self.span(b, y);
                for z in zs.iter() {
                    for x in xs.iter() {
                        f(x, y, z);
                    }
                }
            }
        }
    }

    /// Whether row `z` (unwrapped on a torus) is among `b`'s rows `b.2..=b.3`.
    #[inline]
    fn rows_hold(&self, b: &(i64, i64, i64, i64, u32), z: i64) -> bool {
        if self.wrap.wrap_z {
            (z - b.2).rem_euclid(i64::from(self.wrap.depth)) <= b.3 - b.2
        } else {
            (b.2..=b.3).contains(&z)
        }
    }

    /// Whether column `(x, z)` lies under an edit's box (no reach added): where an edited
    /// cell can be.
    pub fn footprint_holds(&self, x: i64, z: u32) -> bool {
        let w = i64::from(self.wrap.width.max(1));
        let (x, z) = (x.rem_euclid(w), i64::from(z));
        self.boxes.iter().any(|b| self.rows_hold(b, z) && (x - b.0).rem_euclid(w) <= b.1 - b.0)
    }

    /// Whether any column of `xa..=xb` × `za..=zb` (unwrapped, `xa ≤ xb`, `za ≤ zb`) lies
    /// under an edit's box.
    pub fn footprint_meets(&self, xa: i64, xb: i64, za: i64, zb: i64) -> bool {
        let w = i64::from(self.wrap.width.max(1));
        let d = i64::from(self.wrap.depth.max(1));
        // Whether `lo..=hi` meets `b0..=b1` round a circle of `n`.
        let round = |lo: i64, hi: i64, b0: i64, b1: i64, n: i64| {
            let off = (lo - b0).rem_euclid(n);
            off <= b1 - b0 || off + (hi - lo) >= n
        };
        self.boxes.iter().any(|b| {
            let rows = if self.wrap.wrap_z { round(za, zb, b.2, b.3, d) } else { za <= b.3 && zb >= b.2 };
            rows && round(xa, xb, b.0, b.1, w)
        })
    }

    /// Whether the face `(x, y, z)` is in the cone: its sky may have changed.
    pub fn contains(&self, x: i64, y: u32, z: u32) -> bool {
        if z >= self.wrap.depth {
            return false;
        }
        let x = self.wrap.x(x);
        self.boxes.iter().any(|b| {
            if y >= b.4 {
                return false;
            }
            let (xs, zs) = self.span(b, y);
            zs.contains(z) && xs.contains(x)
        })
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct Entry {
    edit: Edit,
    /// The solid version after its batch.
    solid: u64,
}

/// The world's terrain change record ([`crate::edit_log`]).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct TerrainLog {
    /// Batches with at least one solidity flip committed since the world was built or
    /// decoded.
    solid: u64,
    /// The terrain version the record is complete from: every edit of every later batch is
    /// in the ring. `None` before the first batch of a decoded world, which knows nothing
    /// of its history.
    from: Option<u64>,
    /// The solid version the flips are complete from.
    solid_from: u64,
    /// The last edits, oldest first; versions never decrease along it.
    entries: VecDeque<Entry>,
}

/// The solidity view of a [`TerrainLog`] under PATH-S1's name.
pub type SolidLog = TerrainLog;

/// A log compares equal whatever it holds: it is a cache of the edit history, and two worlds
/// holding the same terrain are the same world (a snapshot round trip compares them).
impl PartialEq for TerrainLog {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl TerrainLog {
    /// The **solid version**: how many committed batches flipped a cell between solid and
    /// void since this world was built or decoded.
    pub fn version(&self) -> u64 {
        self.solid
    }

    /// [`TerrainLog::version`].
    pub fn solid_version(&self) -> u64 {
        self.solid
    }

    /// Commit one batch: `edits` (any order, each cell at most once, `was != now`) made
    /// terrain version `version` out of `version − 1`. Sorts them into chunk order first.
    /// Returns whether the solid version moved.
    pub(crate) fn commit(&mut self, config: &Config, version: u64, edits: &mut [Edit]) -> bool {
        debug_assert!(!edits.is_empty(), "an empty batch is no batch");
        edits.sort_unstable_by_key(|e| (chunk_of(config, e.cell as usize), e.cell));
        if self.from.is_none() {
            self.from = Some(version - 1);
        }
        let flips = edits.iter().any(Edit::flips);
        if flips {
            self.solid += 1;
        }
        for e in edits.iter() {
            if self.entries.len() == TERRAIN_LOG_CAP
                && let Some(old) = self.entries.pop_front()
            {
                // Whoever has not seen that batch can no longer be told all of it.
                self.from = self.from.map(|f| f.max(old.edit.version));
                if old.edit.flips() {
                    self.solid_from = self.solid_from.max(old.solid);
                }
            }
            self.entries.push_back(Entry {
                edit: Edit { version, ..*e },
                solid: self.solid,
            });
        }
        flips
    }

    /// The cells whose solidity flipped after solid version `v`, oldest batch first (a cell
    /// flipped in two batches appears twice), or `None` when the ring no longer holds all of
    /// them or `v` is ahead of this log: the reader has lost changes and rebuilds globally.
    /// `since(version())` is empty.
    pub fn since(&self, v: u64) -> Option<impl Iterator<Item = usize> + '_> {
        if v > self.solid || v < self.solid_from {
            return None;
        }
        let start = self.entries.partition_point(|e| e.solid <= v);
        Some(
            self.entries
                .range(start..)
                .filter(|e| e.edit.flips())
                .map(|e| e.edit.cell as usize),
        )
    }

    /// **The material diffs after terrain version `v`** of a world now at terrain version
    /// `now`: every edit of every later batch, oldest batch first and each batch in chunk
    /// order; `None` when the ring has dropped some of them, `v` is ahead of `now`, or the
    /// log does not reach back to `v` (a decoded world's history): rebuild globally.
    /// `edits_since(now, now)` is empty.
    pub fn edits_since(&self, v: u64, now: u64) -> Option<impl Iterator<Item = Edit> + '_> {
        #[cfg(feature = "profile")]
        if v != now && crate::profile::record_off() {
            return None;
        }
        let start = if v == now {
            self.entries.len()
        } else if v < now && self.from.is_some_and(|f| v >= f) {
            self.entries.partition_point(|e| e.edit.version <= v)
        } else {
            return None;
        };
        Some(self.entries.range(start..).map(|e| e.edit))
    }

    pub(crate) fn rewind(&self, revision: u64, materials: &mut [Material]) -> Option<()> {
        let _ = self.since(revision)?;
        for entry in self.entries.iter().rev().take_while(|e| e.solid > revision) {
            *materials.get_mut(entry.edit.cell as usize)? = entry.edit.was;
        }
        Some(())
    }

    pub(crate) fn valid(&self, cells: usize, terrain: u64) -> bool {
        self.entries.len() <= TERRAIN_LOG_CAP && self.solid <= terrain && self.solid_from <= self.solid
            && self.from.is_none_or(|v| v <= terrain)
            && self.entries.iter().all(|e| (e.edit.cell as usize) < cells && e.edit.version <= terrain && e.solid <= self.solid)
            && self.entries.iter().zip(self.entries.iter().skip(1)).all(|(a,b)| a.solid <= b.solid && a.edit.version <= b.edit.version)
    }

    /// How many edits the ring holds now (at most [`TERRAIN_LOG_CAP`]).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the ring is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for TerrainLog {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        self.entries.heap_bytes(r, &child(p, "entries"));
    }
}

crate::heap_struct!(Entry {});
