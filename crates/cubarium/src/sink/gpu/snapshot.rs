//! **The pack off the critical path** (H3 of `design/handoffs/hybrid-renderer-2026-10-07.md`):
//! what the GPU pack reads of one tick's world, copied off the live world so the pack can
//! run on another thread while the next tick steps.
//!
//! # The three pieces
//!
//! - **[`PackSnapshot`]**: one tick's copy. It owns everything the packer reads, except
//!   the dense free-water grid, which is far too large to copy every tick (a wide world's
//!   is 63 MB):
//!   - **free water** travels as the world's wet set and the values there. Free water is
//!     zero outside the wet set (it is the set of void cells holding free water), so the
//!     list is the whole grid. A world whose set is not trusted yet (loaded, not stepped)
//!     sends its whole grid once.
//!   - **pore water** is the world's soil buckets (`cubarium_voxel::soil`, WATER-TABLE
//!     (b)), a few numbers per soil run, copied whole on one fill in [`SOIL_EVERY`] (and on
//!     every new world or terrain edit), each copy numbered so a mirror never takes an older
//!     one over a newer. The pack still compares only one
//!     window of the grid per snapshot against what it drew: a sweep that covers the grid
//!     once every [`crate::voxel::PackConfig::pore_sweep`] snapshots, as the Godot feed's
//!     `pore_sweep` does, so soil wetness on screen catches up over that many ticks. A new
//!     world owes the whole grid; a listed terrain edit with the saturated zone unchanged
//!     adds only its brick columns to the sweep when `pore_local` is on (the default).
//!   - the terrain (material) is shared, not copied, while it stands still: one `Arc` per
//!     terrain version. A terrain edit (TERRAIN-EDITS) copies only the edited cells, from the
//!     world's terrain change record ([`cubarium_voxel::edit_log`]), into a buffer no snapshot
//!     still holds — the copier keeps two and alternates — and the snapshot carries the
//!     **dirty bricks** ([`PackSnapshot::dirty_bricks`]) the edits touched. A new world, or a
//!     record that cannot list the edits, copies the terrain whole and marks it whole.
//!
//! # The dirty-brick list (for the renderer's change-only and ray-skipping structures)
//!
//! [`PackSnapshot::dirty_bricks`] returns `(from, bricks)`:
//! - `from` is the terrain version the list is relative to: the snapshot's terrain differs
//!   from terrain `from` (of the same world, [`PackSnapshot::world_id`]) only inside `bricks`;
//! - `bricks` is sorted and unique, each the brick index `bx + bw · (by + bh · bz)` of a
//!   [`cubarium_gpu::voxel::BRICK`]³-cell brick (`bx = x / BRICK` along the ring, `by = y /
//!   BRICK` up, `bz = z / BRICK` in depth; `bw = ⌈width / BRICK⌉`, `bh = ⌈height / BRICK⌉`),
//!   the order the wgpu backend's change-only upload numbers bricks in;
//! - `None` when the terrain is to be taken whole: the first snapshot of a world, a terrain
//!   change the record could not list, or a list that grew past
//!   [`DIRTY_BRICKS_MAX`].
//!
//! A reader that last took terrain version `from` in patches those bricks; any other reader
//! takes the terrain whole.
//! - **[`SnapshotCopier`]**: fills snapshots from the live world, on the simulation's
//!   thread. It keeps the sweep's cursor and the terrain's `Arc`.
//! - **[`Mirror`]**: the pack's side. It keeps the dense free-water grid the snapshots update
//!   and the latest soil buckets, and makes the views the packer reads: the same
//!   [`VoxelView`], [`FloraView`] and [`FaunaView`] the live world would give, over the
//!   snapshot's data.
//!
//! A snapshot is owned by one side at a time (filled by the copier, then handed to the
//! pack, then handed back to be refilled), so a pack never reads a snapshot being written.

use std::sync::Arc;

use cubarium_voxel::weather::WeatherView;
use cubarium_voxel::{Config, Ledger, Material, VoxelView};
use cubarium_voxel_fauna::{Animal, Clutch, FaunaConfig, FaunaLedger, FaunaView};
use cubarium_voxel_flora::{Burr, Cover, CrownCache, FloraConfig, FloraLedger, FloraView, Ground, Stand};

/// The default sweep ([`crate::voxel::PackConfig::pore_sweep`]): the pack's pore water covers
/// the grid once every this many snapshots.
pub const PORE_SWEEP: u32 = 16;

/// The copier copies the soil buckets on one fill in this many, or in every `sweep` fills
/// when its pore sweep is shorter: a wide world's are about 12 MB, and the pack's own sweep
/// already lets soil wetness on screen trail the world by that many ticks, so a sweep of 1
/// still draws exactly what the world draws. Presentation only.
pub const SOIL_EVERY: u64 = 4;

/// The most dirty bricks a snapshot lists before it marks the terrain whole instead (a cost
/// threshold: past it a whole upload is about as cheap).
pub const DIRTY_BRICKS_MAX: usize = 4096;

/// One tick's world as the pack reads it ([`self`]).
pub struct PackSnapshot {
    /// Which world it is of, for a host that installs worlds while snapshots are in flight
    /// (the hosted renderer's install count). The copier leaves it alone.
    pub generation: u64,
    world: WorldPart,
    flora: FloraPart,
    fauna: FaunaPart,
    /// The world's wet set (`Config::index`), and the free water at each; or, when the
    /// world's set is not trusted, `free_all`: the whole grid.
    wet: Vec<usize>,
    wet_free: Vec<f64>,
    wet_trusted: bool,
    free_all: Vec<f64>,
    /// Pore water: the soil buckets, and the `(start, len)` ranges of world indices this
    /// snapshot's sweep owes the pack.
    pore_ranges: Vec<(usize, usize)>,
    soil: cubarium_voxel::soil::Soil,
    /// Which copy of the buckets `soil` is (the copier counts its copies from 1).
    soil_copy: u64,
    /// A mirror has taken this snapshot in. One that was never taken in and is filled again
    /// keeps its pore windows (and takes the new one too), so no window is lost.
    applied: bool,
    /// Milliseconds the last fill took.
    pub(crate) copy_ms: f64,
    /// The terrain's dirty bricks since terrain version `.0` ([`PackSnapshot::dirty_bricks`]);
    /// `None`, whole.
    dirty: Option<(u64, Vec<u32>)>,
    /// The world's runtime identity ([`VoxelView::terrain_cache_key`]), if the view had one.
    world_id: Option<u64>,
}

struct WorldPart {
    config: Config,
    material: Arc<Vec<Material>>,
    tick: u64,
    terrain_version: u64,
    ledger: Ledger,
    aquifer_m3: f64,
    atmosphere_m3: f64,
    outlet_open: bool,
    outlet: Option<(u32, u32, u32)>,
    spring: Option<(u32, u32, u32)>,
    weather: WeatherView,
}

struct FloraPart {
    config: FloraConfig,
    tick: u64,
    stands: Vec<Stand>,
    ground: Vec<Ground>,
    ledger: FloraLedger,
    cover: Cover,
    crowns: CrownCache,
    burrs: Vec<Burr>,
}

struct FaunaPart {
    config: FaunaConfig,
    tick: u64,
    animals: Vec<Animal>,
    clutches: Vec<Clutch>,
    larvae: cubarium_voxel_fauna::larva::LarvaField,
    colony_events: Vec<cubarium_voxel_fauna::colony::ColonyEvent>,
    ledger: FaunaLedger,
}

impl Default for PackSnapshot {
    fn default() -> PackSnapshot {
        PackSnapshot {
            generation: 0,
            world: WorldPart {
                config: Config::default(),
                material: Arc::new(Vec::new()),
                tick: 0,
                terrain_version: 0,
                ledger: Ledger::default(),
                aquifer_m3: 0.0,
                atmosphere_m3: 0.0,
                outlet_open: false,
                outlet: None,
                spring: None,
                weather: WeatherView::CLEAR_NOON,
            },
            flora: FloraPart {
                config: FloraConfig::default(),
                tick: 0,
                stands: Vec::new(),
                ground: Vec::new(),
                ledger: FloraLedger::default(),
                cover: Cover::default(),
                crowns: CrownCache::default(),
                burrs: Vec::new(),
            },
            fauna: FaunaPart {
                config: FaunaConfig::default(),
                tick: 0,
                animals: Vec::new(),
                clutches: Vec::new(),
                larvae: Default::default(),
                colony_events: Vec::new(),
                ledger: FaunaLedger::default(),
            },
            wet: Vec::new(),
            wet_free: Vec::new(),
            wet_trusted: false,
            free_all: Vec::new(),
            pore_ranges: Vec::new(),
            soil: cubarium_voxel::soil::Soil::default(),
            soil_copy: 0,
            applied: true,
            copy_ms: 0.0,
            dirty: None,
            world_id: None,
        }
    }
}

impl PackSnapshot {
    /// The world's tick this snapshot is of.
    pub fn tick(&self) -> u64 {
        self.world.tick
    }

    /// The terrain version this snapshot is of.
    pub fn terrain_version(&self) -> u64 {
        self.world.terrain_version
    }

    /// The world's material, one entry per voxel in `Config::index` order.
    pub fn material(&self) -> &[Material] {
        &self.world.material
    }

    /// The world's config.
    pub fn config(&self) -> &Config {
        &self.world.config
    }

    /// Milliseconds the last fill took on the copier's thread.
    pub fn copy_ms(&self) -> f64 {
        self.copy_ms
    }

    /// **The dirty bricks** (module docs, "The dirty-brick list"): `(from, bricks)` — this
    /// snapshot's terrain differs from terrain version `from` only in `bricks` — or `None`,
    /// take the terrain whole.
    pub fn dirty_bricks(&self) -> Option<(u64, &[u32])> {
        self.dirty.as_ref().map(|(from, b)| (*from, b.as_slice()))
    }

    /// The runtime identity of the world this snapshot is of, if its view had one.
    pub fn world_id(&self) -> Option<u64> {
        self.world_id
    }
}

/// The brick of cell `cell` (`Config::index`) in the dirty-brick numbering.
fn brick_of(c: &Config, cell: usize) -> u32 {
    use cubarium_gpu::voxel::BRICK;
    let (x, y, z) = c.coords(cell);
    let (bw, bh) = (c.width.div_ceil(BRICK), c.height.div_ceil(BRICK));
    x / BRICK + bw * (y / BRICK + bh * (z / BRICK))
}

/// Fills [`PackSnapshot`]s from the live world, on the simulation's thread ([`self`]).
pub struct SnapshotCopier {
    sweep: u32,
    cursor: usize,
    /// The terrain the shared material is of: its version and the grid's size.
    terrain: Option<(u64, usize)>,
    material: Arc<Vec<Material>>,
    /// The other material buffer and the terrain version it holds: refreshed by the edits
    /// since then when no snapshot still holds it.
    spare: Option<(u64, Arc<Vec<Material>>)>,
    /// The world identity the buffers are of.
    world_id: Option<u64>,
    /// Milliseconds the last terrain refresh took, and whether it was local.
    pub(crate) terrain_ms: f64,
    pub(crate) terrain_local: bool,
    /// The tick of the last fill: a world whose tick runs backwards is another world.
    last_tick: Option<u64>,
    /// The next fill carries the whole pore grid.
    whole: bool,
    /// Fills so far ([`SOIL_EVERY`]).
    fills: u64,
    /// The soil buckets are copied on one fill in this many: [`SOIL_EVERY`], at most `sweep`.
    soil_every: u64,
    /// The ground-cover field as tufts (GROUNDCOVER-4, [`crate::voxel::tufts`]), kept
    /// between fills and changed only where the field did; a snapshot carries them among
    /// its stands.
    tufts: crate::voxel::tufts::Tufts,
    /// The soil's saturated rows at the last fill ([`cubarium_voxel::soil::Soil::sat_rows`]).
    sat_rows: Option<u32>,
    /// DIG-512: a listed terrain edit that left the saturated zone where it was owes the
    /// pack's pore water only the soil columns it re-laid ([`SnapshotCopier::set_pore_local`]);
    /// off, the whole grid (DIG-PATH's path).
    pore_local: bool,
}

/// Every copier's soil copies, numbered from 1 across the process, so a mirror fed by a
/// new copier still knows a newer copy from an older one.
static SOIL_COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl SnapshotCopier {
    /// A copier whose pore sweep covers the grid once every `sweep` fills (at least one).
    pub fn new(sweep: u32) -> SnapshotCopier {
        SnapshotCopier {
            sweep: sweep.max(1),
            cursor: 0,
            terrain: None,
            material: Arc::new(Vec::new()),
            spare: None,
            world_id: None,
            terrain_ms: 0.0,
            terrain_local: false,
            last_tick: None,
            whole: true,
            fills: 0,
            soil_every: SOIL_EVERY.min(u64::from(sweep.max(1))),
            tufts: Default::default(),
            sat_rows: None,
            pore_local: true,
        }
    }

    /// DIG-512's switch for the pore water after a terrain edit: on (the default), a listed
    /// edit owes only the soil columns of its dirty bricks, every row of them (an edit
    /// re-lays its column's water, `cubarium_voxel::water::set_material`), when the
    /// saturated zone stayed put; off, every edit owes the whole grid, as before.
    pub fn set_pore_local(&mut self, on: bool) {
        self.pore_local = on;
    }

    /// Another world: the next fill carries everything.
    pub fn reset(&mut self) {
        self.terrain = None;
        self.spare = None;
        self.world_id = None;
        self.last_tick = None;
        self.cursor = 0;
        self.whole = true;
        self.tufts.reset();
    }

    /// Copy what the pack reads of this tick's world into `snap`.
    pub fn fill(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, snap: &mut PackSnapshot) {
        let at = std::time::Instant::now();
        let n = view.material.len();
        if self.last_tick.is_some_and(|t| view.tick < t) {
            self.reset();
        }
        self.last_tick = Some(view.tick);
        let world_id = view.terrain_cache_key().map(|k| k.0);
        // What the snapshot's terrain differs in from the copier's previous fill: `Some`
        // bricks, or `None` for whole.
        let mut dirty: Option<Vec<u32>> = Some(Vec::new());
        let was = self.terrain.map(|t| t.0);
        let sat_rows = view.soil().map(|s| s.sat_rows());
        // DIG-512: the soil columns a listed edit re-laid, as `(x, z)` brick columns.
        let mut relaid: Vec<(u32, u32)> = Vec::new();
        if self.terrain != Some((view.terrain_version, n)) || self.world_id != world_id {
            let t = std::time::Instant::now();
            dirty = self.refresh_terrain(view, world_id);
            self.terrain = Some((view.terrain_version, n));
            self.world_id = world_id;
            self.terrain_local = dirty.is_some();
            self.terrain_ms = t.elapsed().as_secs_f64() * 1e3;
            // An edit re-lays its column's pore water, and one may lower the saturated zone
            // everywhere (a porous cell made inside it the aquifer cannot fill), which the
            // record does not list: the columns of a listed edit when the zone stayed put,
            // else the whole grid.
            match &dirty {
                Some(bricks) if self.pore_local && sat_rows.is_some() && sat_rows == self.sat_rows => {
                    use cubarium_gpu::voxel::BRICK;
                    let c = view.config;
                    let (bw, bh) = (c.width.div_ceil(BRICK), c.height.div_ceil(BRICK));
                    relaid.extend(bricks.iter().map(|&b| (b % bw, b / (bw * bh))));
                    relaid.sort_unstable_by_key(|&(bx, bz)| (bz, bx));
                    relaid.dedup();
                }
                _ => self.whole = true,
            }
        }
        self.sat_rows = sat_rows;
        // A snapshot refilled before a mirror took it in keeps what it owed.
        snap.dirty = match (dirty, was) {
            (Some(mut bricks), Some(from)) => {
                let from = match snap.dirty.take() {
                    Some((old_from, old)) if !snap.applied && snap.world_id == world_id => {
                        bricks.extend(old);
                        old_from
                    }
                    _ if !snap.applied => u64::MAX,
                    _ => from,
                };
                bricks.sort_unstable();
                bricks.dedup();
                (from != u64::MAX && bricks.len() <= DIRTY_BRICKS_MAX).then_some((from, bricks))
            }
            _ => None,
        };
        snap.world_id = world_id;
        let w = &mut snap.world;
        w.config.clone_from(view.config);
        w.material = self.material.clone();
        w.tick = view.tick;
        w.terrain_version = view.terrain_version;
        w.ledger.clone_from(view.ledger);
        w.aquifer_m3 = view.aquifer_m3;
        w.atmosphere_m3 = view.atmosphere_m3;
        w.outlet_open = view.outlet_open;
        w.outlet = view.outlet;
        w.spring = view.spring;
        w.weather = view.weather;

        // Free water: the wet set and its values, or the whole grid.
        snap.wet_trusted = view.wet_cells(&mut snap.wet);
        snap.wet_free.clear();
        snap.free_all.clear();
        if snap.wet_trusted {
            snap.wet_free.extend(snap.wet.iter().map(|&i| view.free[i]));
        } else {
            snap.free_all.extend_from_slice(view.free);
        }

        // Pore water: this snapshot's window of the sweep (and any window a snapshot that
        // was never taken in still carries), or the whole grid.
        if !snap.applied && !self.whole {
            // Refilled before a mirror took it: its windows stand, refreshed below.
        } else {
            snap.pore_ranges.clear();
        }
        let copy_soil = self.whole || !relaid.is_empty() || self.fills.is_multiple_of(self.soil_every) || snap.soil_copy == 0;
        self.fills += 1;
        if self.whole || n == 0 {
            snap.pore_ranges.clear();
            snap.pore_ranges.push((0, n));
            self.cursor = 0;
            self.whole = false;
        } else {
            // `share <= n`, so a window that wraps ends before it began.
            let share = n.div_ceil(self.sweep as usize).clamp(1, n);
            let start = self.cursor % n;
            let first = share.min(n - start);
            snap.pore_ranges.push((start, first));
            if first < share {
                snap.pore_ranges.push((0, share - first));
            }
            self.cursor = (start + share) % n;
            // The re-laid soil columns, every row: one range per row of each run of brick
            // columns side by side along x.
            let c = view.config;
            let (w, h, d) = (c.width as usize, c.height as usize, c.depth as usize);
            let b = cubarium_gpu::voxel::BRICK as usize;
            let mut k = 0;
            while k < relaid.len() {
                let (bx0, bz) = (relaid[k].0 as usize, relaid[k].1 as usize);
                let mut bx1 = bx0;
                while k + 1 < relaid.len() && relaid[k + 1] == (bx1 as u32 + 1, bz as u32) {
                    k += 1;
                    bx1 += 1;
                }
                k += 1;
                let (x0, x1) = (bx0 * b, ((bx1 + 1) * b).min(w));
                for y in 0..h {
                    for z in bz * b..((bz + 1) * b).min(d) {
                        snap.pore_ranges.push(((y * d + z) * w + x0, x1 - x0));
                    }
                }
            }
        }
        if copy_soil {
            match view.soil() {
                Some(soil) => snap.soil.clone_from(soil),
                None => snap.soil = cubarium_voxel::soil::Soil::default(),
            }
            snap.soil_copy = SOIL_COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        }

        let f = &mut snap.flora;
        f.config.clone_from(flora.config);
        f.tick = flora.tick;
        if flora.field.is_empty() {
            f.stands.clear();
            f.stands.extend_from_slice(flora.stands);
        } else {
            // The field drawn as tufts among the stands (the view then omits the field).
            self.tufts.update(flora, view.config.width, view.config.depth);
            crate::voxel::tufts::merge_into(flora.stands, self.tufts.drawn(), &mut f.stands);
        }
        f.ground.clone_from_slice_or_extend(flora.ground);
        f.ledger.clone_from(flora.ledger);
        f.cover.clone_from(flora.cover);
        f.crowns.clone_from(flora.crowns);
        f.burrs.clear();
        f.burrs.extend_from_slice(flora.burrs);

        let a = &mut snap.fauna;
        a.config.clone_from(fauna.config);
        a.tick = fauna.tick;
        a.animals.clear();
        a.animals.extend_from_slice(fauna.animals);
        a.clutches.clear();
        a.clutches.extend_from_slice(fauna.clutches);
        a.ledger = *fauna.ledger;
        a.larvae.clone_from(fauna.larvae);
        a.colony_events.clear();
        a.colony_events.extend_from_slice(fauna.colony_events);

        snap.applied = false;
        snap.copy_ms = at.elapsed().as_secs_f64() * 1e3;
    }
}

impl SnapshotCopier {
    /// Bring the shared material to `view`'s terrain: the edited cells only, into a buffer
    /// no snapshot holds, when the record lists the edits since that buffer's version (the
    /// dirty bricks since the previous fill returned); else a whole copy (`None`).
    fn refresh_terrain(&mut self, view: &VoxelView<'_>, world_id: Option<u64>) -> Option<Vec<u32>> {
        let n = view.material.len();
        let local = world_id.is_some() && self.world_id == world_id && self.material.len() == n;
        let prev = self.terrain.map(|t| t.0);
        let mut current = std::mem::replace(&mut self.material, Arc::new(Vec::new()));
        let mut spare = self.spare.take();
        if local && let Some(prev) = prev {
            // The bricks since the previous fill, from the record.
            let bricks: Option<Vec<u32>> = view
                .terrain_changes_since(prev)
                .map(|edits| edits.map(|e| brick_of(view.config, e.cell as usize)).collect());
            // A buffer to write: the spare if no snapshot holds it and the record reaches
            // back to it, else the current one if no snapshot holds it.
            let patch = |buf: &mut Arc<Vec<Material>>, from: u64| -> bool {
                let Some(edits) = view.terrain_changes_since(from) else { return false };
                let Some(m) = Arc::get_mut(buf) else { return false };
                if m.len() != n {
                    return false;
                }
                for e in edits {
                    m[e.cell as usize] = e.now;
                }
                true
            };
            if let Some(bricks) = bricks {
                if let Some((v, mut buf)) = spare.take() {
                    if patch(&mut buf, v) {
                        self.material = buf;
                        self.spare = Some((prev, current));
                        return Some(bricks);
                    }
                    spare = Some((v, buf));
                }
                if patch(&mut current, prev) {
                    self.material = current;
                    self.spare = spare;
                    return Some(bricks);
                }
                // Both held by snapshots in flight: copy whole, still a known list.
                self.material = Arc::new(view.material.to_vec());
                self.spare = Some((prev, current));
                return Some(bricks);
            }
        }
        self.material = Arc::new(view.material.to_vec());
        self.spare = prev.filter(|_| local).map(|v| (v, current));
        None
    }
}

/// `Vec::clone_from` for a slice source: reuse what is there, element by element.
trait CloneFromSlice<T> {
    fn clone_from_slice_or_extend(&mut self, src: &[T]);
}

impl<T: Clone> CloneFromSlice<T> for Vec<T> {
    fn clone_from_slice_or_extend(&mut self, src: &[T]) {
        self.truncate(src.len());
        let have = self.len();
        for (d, s) in self.iter_mut().zip(src) {
            d.clone_from(s);
        }
        self.extend_from_slice(&src[have..]);
    }
}

/// The pack's side of the snapshots ([`self`]): the dense water grids they update, and the
/// views over a snapshot that the packer reads.
#[derive(Default)]
pub struct Mirror {
    /// Free water, dense, and the cells the last snapshot set (to clear before the next).
    free: Vec<f64>,
    set: Vec<usize>,
    /// The newest soil buckets a snapshot has brought, and which copy they are.
    soil: cubarium_voxel::soil::Soil,
    soil_copy: u64,
    /// Pore ranges taken in since the last pack that landed; `None`, everything (a new
    /// grid). The packer compares only these against what it holds.
    owed: Option<Vec<(usize, usize)>>,
}

/// What a pack of a snapshot may skip, from the [`Mirror`]: the wet set it would otherwise
/// rebuild from the free-water grid, and the only pore ranges that can have moved.
#[derive(Clone, Copy, Default)]
pub(crate) struct Hint<'a> {
    pub terrain: Option<&'a Arc<Vec<Material>>>,
    pub wet: Option<&'a [usize]>,
    pub pore: Option<&'a [(usize, usize)]>,
    /// DIG-PATH: the snapshot's dirty bricks ([`PackSnapshot::dirty_bricks`]) and the world
    /// they are of; `None` (with `terrain` given), take the terrain whole.
    pub dirty: Option<(u64, &'a [u32])>,
    pub world: Option<u64>,
}

impl Mirror {
    /// Take `snap` in: its free water over the grid's, its pore windows over the grid's.
    /// Taking the same snapshot in twice (a pack refused and tried again) changes nothing.
    pub fn apply(&mut self, snap: &mut PackSnapshot) {
        let n = snap.world.material.len();
        if self.free.len() != n {
            self.free = vec![0.0; n];
            self.set.clear();
            self.owed = None;
        }
        if snap.wet_trusted {
            for &i in &self.set {
                self.free[i] = 0.0;
            }
            for (&i, &v) in snap.wet.iter().zip(&snap.wet_free) {
                self.free[i] = v;
            }
            self.set.clear();
            self.set.extend_from_slice(&snap.wet);
        } else if snap.free_all.len() == n {
            self.free.copy_from_slice(&snap.free_all);
            self.set.clear();
            self.set.extend((0..n).filter(|&i| self.free[i] != 0.0));
        }
        if snap.soil_copy > self.soil_copy {
            self.soil.clone_from(&snap.soil);
            self.soil_copy = snap.soil_copy;
        }
        for &(start, len) in &snap.pore_ranges {
            if start == 0 && len == n {
                self.owed = None;
            } else if let Some(owed) = &mut self.owed {
                owed.push((start, len));
            }
        }
        snap.applied = true;
    }

    /// A pack of what was taken in landed: nothing more is owed.
    pub fn packed(&mut self) {
        match &mut self.owed {
            Some(o) => o.clear(),
            None => self.owed = Some(Vec::new()),
        }
    }

    /// The views over `snap` and this mirror's grids, as the live world's would be.
    pub fn views<'a>(&'a self, snap: &'a PackSnapshot) -> (VoxelView<'a>, FloraView<'a>, FaunaView<'a>) {
        let w = &snap.world;
        let mut view = VoxelView::of_terrain(&w.config, &w.material, &w.ledger).with_soil(&self.soil);
        view.free = &self.free;
        view.tick = w.tick;
        view.terrain_version = w.terrain_version;
        view.aquifer_m3 = w.aquifer_m3;
        view.atmosphere_m3 = w.atmosphere_m3;
        view.outlet_open = w.outlet_open;
        view.outlet = w.outlet;
        view.spring = w.spring;
        view.weather = w.weather;
        let f = &snap.flora;
        let flora = FloraView {
            config: &f.config,
            tick: f.tick,
            stands: &f.stands,
            ground: &f.ground,
            ledger: &f.ledger,
            cover: &f.cover,
            crowns: &f.crowns,
            burrs: &f.burrs,
            // The ground-cover field travels as tufts among the stands (GROUNDCOVER-4,
            // `SnapshotCopier::fill`), so the copy omits it.
            field: cubarium_voxel_flora::GroundCover::none(),
        };
        let a = &snap.fauna;
        let fauna = FaunaView {
            config: &a.config,
            tick: a.tick,
            animals: &a.animals,
            clutches: &a.clutches,
            // The effects presenter needs the hosts for colony grounds.
            larvae: &a.larvae,
            ledger: &a.ledger,
            colony_events: &a.colony_events,
        };
        (view, flora, fauna)
    }

    /// What the pack of the snapshot last taken in may skip.
    pub(crate) fn hint<'a>(&'a self, snap: &'a PackSnapshot) -> Hint<'a> {
        Hint {
            terrain: Some(&snap.world.material),
            wet: snap.wet_trusted.then_some(snap.wet.as_slice()),
            pore: self.owed.as_deref(),
            dirty: snap.dirty_bricks(),
            world: snap.world_id(),
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for PackSnapshot {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.world.heap_bytes(r, &child(path, "world"));
        self.flora.heap_bytes(r, &child(path, "flora"));
        self.fauna.heap_bytes(r, &child(path, "fauna"));
        self.wet.heap_bytes(r, &child(path, "wet"));
        self.wet_free.heap_bytes(r, &child(path, "wet_free"));
        self.free_all.heap_bytes(r, &child(path, "free_all"));
        self.pore_ranges.heap_bytes(r, &child(path, "pore_ranges"));
        self.soil.heap_bytes(r, &child(path, "soil"));
        self.dirty.heap_bytes(r, &child(path, "dirty"));
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for WorldPart {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.material.heap_bytes(r, &child(path, "material"));
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for FloraPart {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.stands.heap_bytes(r, &child(path, "stands"));
        self.ground.heap_bytes(r, &child(path, "ground"));
        self.cover.heap_bytes(r, &child(path, "cover"));
        self.crowns.heap_bytes(r, &child(path, "crowns"));
        self.burrs.heap_bytes(r, &child(path, "burrs"));
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for FaunaPart {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.animals.heap_bytes(r, &child(path, "animals"));
        self.clutches.heap_bytes(r, &child(path, "clutches"));
        self.config.heap_bytes(r, &child(path, "config"));
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for SnapshotCopier {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.material.heap_bytes(r, &child(path, "material"));
        self.spare.heap_bytes(r, &child(path, "spare"));
        self.tufts.heap_bytes(r, &child(path, "tufts"));
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Mirror {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.free.heap_bytes(r, &child(path, "free"));
        self.set.heap_bytes(r, &child(path, "set"));
        self.soil.heap_bytes(r, &child(path, "soil"));
        self.owed.heap_bytes(r, &child(path, "owed"));
    }
}
