//! **The pack off the critical path** (H3 of `design/handoffs/hybrid-renderer-2026-10-07.md`):
//! what the GPU pack reads of one tick's world, copied off the live world so the pack can
//! run on another thread while the next tick steps.
//!
//! # The three pieces
//!
//! - **[`PackSnapshot`]**: one tick's copy. It owns everything the packer reads, except
//!   the dense free-water grid, which is far too large to copy every tick (a wide world's
//!   is 63 MB):
//!   - **free water** (RB-PACK) travels as the 8³ bricks the world's free-water journal
//!     ([`cubarium_voxel::water_journal`]) says changed since the last fill and their cells,
//!     while those are fewer than the wet set's; else as the world's wet set and the values
//!     there. Free water is zero outside the wet set (it is the set of void cells holding
//!     free water), so the list is the whole grid. A world whose set is not trusted yet
//!     (loaded, not stepped) sends its whole grid once.
//!   - **pore water** is the world's soil buckets (`cubarium_voxel::soil`, WATER-TABLE
//!     (b)), a few numbers per soil run. RB-PACK-2: every fill leaves the snapshot holding
//!     the buckets as they are at its tick, whatever came before: the copy it holds (a
//!     mirror takes copies by a swap and hands back its older one, saying what it is of) is
//!     brought forward by the columns the soil's journal says moved since, or copied whole
//!     (a new world, a terrain edit, another layout, a journal that cannot say, dense
//!     changes), and left alone when nothing moved. Each copy is numbered so a mirror never
//!     takes an older one over a newer. RB-PACK: the snapshot names the
//!     bricks the soil's journal says changed (and every brick of a soil column a listed
//!     edit re-laid), and the pack reads the pore bytes of those bricks' columns again; a
//!     new world, an unlisted edit, a moved saturated zone, a journal that cannot say or
//!     dense changes owe the whole grid. The old sweep
//!     ([`crate::voxel::PackConfig::pore_sweep`]) is no longer read: soil wetness on screen
//!     is the tick's.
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
//!   thread. It keeps the journals' keys and the terrain's `Arc`.
//! - **[`Mirror`]**: the pack's side. It keeps the dense free-water grid the snapshots update
//!   and the latest soil buckets, and makes the views the packer reads: the same
//!   [`VoxelView`], [`FloraView`] and [`FaunaView`] the live world would give, over the
//!   snapshot's data.
//!
//! A snapshot is owned by one side at a time (filled by the copier, then handed to the
//! pack, then handed back to be refilled), so a pack never reads a snapshot being written.

use std::sync::Arc;

use super::feed::{FieldDelta, FieldFeed, Lane, MaterialFeed};

/// STEP3-FLORA: what a snapshot's flora changed since an earlier fill
/// ([`PackSnapshot::flora_changes`]).
#[path = "flora_changes.rs"]
pub mod flora_changes;

/// RS-DRAW: the rimling's pods through every fill.
#[cfg(test)]
#[path = "snapshot_pods_tests.rs"]
mod pods_tests;
/// RS-DRAW-TESTS: the pods through every fill (independent pass).
#[cfg(test)]
#[path = "snapshot_pods_indep_tests.rs"]
mod pods_indep_tests;
use flora_changes::{FloraChanges, FloraTrack};

use cubarium_gpu::voxel::BRICK;
use cubarium_voxel::weather::WeatherView;
use cubarium_voxel::{Config, Ledger, Material, VoxelView};
use cubarium_voxel_fauna::{Animal, Clutch, FaunaConfig, FaunaLedger, FaunaView};
use cubarium_voxel_flora::{Burr, Cover, CrownCache, FloraConfig, FloraLedger, FloraView, Ground, Site, Stand};

/// The default sweep ([`crate::voxel::PackConfig::pore_sweep`]). RB-PACK: no longer read
/// (the pack's pore water follows the soil's journal); kept for the config's field.
pub const PORE_SWEEP: u32 = 16;

/// The most dirty bricks a snapshot lists before it marks the terrain whole instead (a cost
/// threshold: past it a whole upload is about as cheap).
pub const DIRTY_BRICKS_MAX: usize = 4096;

/// One tick's world as the pack reads it ([`self`]).
pub struct PackSnapshot {
    /// Which world it is of, for a host that installs worlds while snapshots are in flight
    /// (the hosted renderer's install count). The copier leaves it alone.
    pub generation: u64,
    /// EDITOR-VANISH: every change since the last snapshot posted was made with the world
    /// not running (an edit to a paused world, the Map Editor's): what it removed or added
    /// is drawn gone or whole at once, not faded in or out on the frame clock, which a world
    /// that does not run holds still. The host sets it; the copier leaves it alone.
    pub still: bool,
    world: WorldPart,
    flora: FloraPart,
    fauna: FaunaPart,
    /// The world's wet set (`Config::index`), and the free water at each; or, when the
    /// world's set is not trusted, `free_all`: the whole grid.
    wet: Vec<usize>,
    wet_free: Vec<f64>,
    wet_trusted: bool,
    free_all: Vec<f64>,
    /// RB-PACK: free water as the bricks the world's journal says changed since the last
    /// fill (`Some`, [`brick_of`]'s numbering, sorted), each brick's cells in `free_vals`
    /// ([`BRICK`]³ a brick, rows `y` then `z` then `x`, cells past the world's edge 0);
    /// `None`, the wet set or the whole grid above.
    free_bricks: Option<Vec<u32>>,
    free_vals: Vec<f64>,
    /// Pore water: the soil buckets, and the bricks the soil's journal says changed since
    /// the last fill (`pore_all`: every brick).
    pore_bricks: Vec<u32>,
    pore_all: bool,
    soil: cubarium_voxel::soil::Soil,
    /// Which copy of the buckets `soil` is (the copier counts its copies from 1).
    soil_copy: u64,
    /// RB-PACK-2: what `soil` is a copy of (`None`: nothing known, copy it whole). A mirror
    /// takes the buckets by a swap, so a snapshot comes back holding an older copy and says
    /// which: the next fill brings that copy forward by the columns the journal names.
    soil_at: Option<SoilAt>,
    /// RB-PACK-2: the last fill's parts, ms, when the pack's phases are measured
    /// ([`crate::sink::gpu::pack_timer::enabled`]).
    pub(crate) copy_parts: Vec<(&'static str, f64)>,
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
    /// RENDER-FEED ([`SnapshotCopier::fill_scene`]): the material records from the terrain
    /// edit log and the session's water and pore records since the last snapshot the
    /// encoder took ([`PackSnapshot::take_feed`]).
    feed_material: Lane,
    /// RF-SWITCH 4b: the last post's producer milliseconds (the water and pore records).
    producer_ms: f64,
    fields: FieldDelta,
    /// STEP3-FLORA: its flora's changes since an earlier fill ([`flora_changes`]); `None`
    /// before its first fill.
    flora_changes: Option<flora_changes::Held>,
    /// This buffer's live journal position, independent of the encoder's packet base.
    scene_cursor: Option<cubarium_voxel_flora::TouchCursor>,
    scene_shares: Option<SceneShares>,
    /// COVER-WIRE: with `[render.meadow] cover_looks` on, the covered faces of the species the
    /// cover looks draw, as of the last plant step ([`crate::voxel::cover_feed::CoverReader`]);
    /// the same list (by pointer) until it is read again. `None` with the switch off.
    cover: Option<Arc<crate::voxel::cover_feed::CoverFaces>>,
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
    /// The scene's stand list is stands[stand_head..]. A short unused prefix lets a
    /// birth or death early in the list leave the long suffix in its original slots.
    stand_head: usize,
    stands: Vec<Stand>,
    /// Reused live scene. A flat list remains necessary for the merged
    /// tuft view and for input containing just one dense run.
    stand_pages: Option<cubarium_voxel_flora::StandSnapshot>,
    ground: Vec<Ground>,
    ledger: FloraLedger,
    cover: Cover,
    burrs: Vec<Burr>,
}

struct FaunaPart {
    config: FaunaConfig,
    tick: u64,
    animals: Vec<Animal>,
    clutches: Vec<Clutch>,
    larvae: cubarium_voxel_fauna::larva::LarvaField,
    /// REMAINS: the dead bodies, copied whole every fill (a light list, in id order).
    remains: Vec<cubarium_voxel_fauna::Remains>,
    /// RS-DRAW: the rimling's swarms, copied whole every fill (a light list, in id order) in
    /// every path, the shared scene's included, so the presenter draws their dots.
    pods: cubarium_voxel_fauna::pods::PodField,
    colony_events: Vec<cubarium_voxel_fauna::colony::ColonyEvent>,
    ledger: FaunaLedger,
    /// VEILHOUND-DISPLAY: the bodies at a meeting's display, ascending
    /// ([`FaunaView::displaying_ids`]), read at every fill.
    displaying: Vec<u64>,
}

/// COVER-WIRE: the tufts the stands carry: all of them, or with the cover looks on only those
/// of species the cover looks do not draw (gathered in `keep`).
fn kept_tufts<'a>(drawn: &'a [Stand], cover_on: bool, keep: &'a mut Vec<Stand>) -> &'a [Stand] {
    if !cover_on {
        return drawn;
    }
    keep.clear();
    keep.extend(drawn.iter().filter(|t| !crate::voxel::cover_feed::drawn(t.species)));
    keep
}

impl Default for PackSnapshot {
    fn default() -> PackSnapshot {
        PackSnapshot {
            generation: 0,
            still: false,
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
                stand_head: 0,
                stand_pages: None,
                stands: Vec::new(),
                ground: Vec::new(),
                ledger: FloraLedger::default(),
                cover: Default::default(),
                burrs: Vec::new(),
            },
            fauna: FaunaPart {
                config: FaunaConfig::default(),
                tick: 0,
                animals: Vec::new(),
                clutches: Vec::new(),
                larvae: Default::default(),
                remains: Vec::new(),
                pods: cubarium_voxel_fauna::pods::PodField::new(),
                colony_events: Vec::new(),
                ledger: FaunaLedger::default(),
                displaying: Vec::new(),
            },
            wet: Vec::new(),
            wet_free: Vec::new(),
            wet_trusted: false,
            free_all: Vec::new(),
            free_bricks: None,
            free_vals: Vec::new(),
            pore_bricks: Vec::new(),
            pore_all: true,
            soil: cubarium_voxel::soil::Soil::default(),
            soil_copy: 0,
            soil_at: None,
            copy_parts: Vec::new(),
            cover: None,
            applied: true,
            copy_ms: 0.0,
            dirty: None,
            world_id: None,
            feed_material: Lane::default(),
            producer_ms: 0.0,
            fields: FieldDelta::default(),
            flora_changes: None,
            scene_cursor: None,
            scene_shares: None,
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

    /// Which copy of the soil buckets it holds (0: none yet), for tests.
    #[cfg(test)]
    pub(crate) fn soil_copy(&self) -> u64 {
        self.soil_copy
    }

    /// The soil buckets it holds, for tests.
    #[cfg(test)]
    pub(crate) fn soil_buckets(&self) -> &cubarium_voxel::soil::Soil {
        &self.soil
    }

    /// RB-PACK-2: the last fill's parts (name, ms), when the pack's phases are measured.
    pub fn copy_parts(&self) -> &[(&'static str, f64)] {
        &self.copy_parts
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

    /// COVER-WIRE: the covered faces the cover looks draw (`None`: the switch is off).
    pub fn cover_faces(&self) -> Option<Arc<crate::voxel::cover_feed::CoverFaces>> {
        self.cover.clone()
    }

    /// RENDER-FEED: the material and field records it carries, taken (the snapshot counts
    /// as taken in: a refill starts its lists afresh).
    pub fn take_feed(&mut self) -> (Lane, FieldDelta) {
        self.applied = true;
        (std::mem::take(&mut self.feed_material), std::mem::take(&mut self.fields))
    }

    /// RF-SWITCH 4b: the last post's producer milliseconds (the material and field records:
    /// [`SnapshotCopier::fill_scene`]'s or [`SnapshotCopier::fill_feed`]'s).
    pub fn producer_ms(&self) -> f64 {
        self.producer_ms
    }

    /// RF-SWITCH 4b: the columns (`x + z·width`) its material records moved, ascending,
    /// before the encoder takes them (the weather's column tops patch these); `None` when
    /// the records are whole.
    pub(crate) fn feed_material_columns(&self) -> Option<Vec<u32>> {
        if self.feed_material.whole {
            return None;
        }
        let (w, h) = (self.world.config.width.max(1), self.world.config.height.max(1));
        let mut cols: Vec<u32> = self.feed_material.cells.iter().map(|&t| t % w + (t / (w * h)) * w).collect();
        cols.sort_unstable();
        cols.dedup();
        Some(cols)
    }

    /// **STEP3-FLORA: how its flora differs from an earlier fill's** ([`flora_changes`]):
    /// immutable, read as often as wanted by any number of readers (each keeps its place in
    /// a [`flora_changes::FloraReader`]); `None` before its first fill (read it whole).
    pub fn flora_changes(&self) -> Option<FloraChanges<'_>> {
        self.flora_changes.as_ref().map(|h| FloraChanges::of(self.generation, h))
    }

    /// RENDER-FEED: drop the records it still holds (a snapshot of another world).
    pub fn drop_feed(&mut self) {
        self.feed_material.clear();
        self.fields.clear();
    }

    /// RENDER-FEED: the views of its scene parts. The terrain view holds material only (no
    /// water, no soil): the encoder reads water and pore as records.
    pub fn scene_views(&self) -> (VoxelView<'_>, FloraView<'_>, FaunaView<'_>) {
        let w = &self.world;
        let mut view = VoxelView::of_terrain(&w.config, &w.material, &w.ledger);
        view.tick = w.tick;
        view.terrain_version = w.terrain_version;
        view.aquifer_m3 = w.aquifer_m3;
        view.atmosphere_m3 = w.atmosphere_m3;
        view.outlet_open = w.outlet_open;
        view.outlet = w.outlet;
        view.spring = w.spring;
        view.weather = w.weather;
        (view, self.flora_view(), self.fauna_view())
    }

    pub(crate) fn shared_cover(&self) -> Option<&Arc<Cover>> {
        self.scene_shares.as_ref().map(|s| &s.cover)
    }

    /// A spent buffer no longer has a reader. Release the simulation's COW data before
    /// the next tick writes it, keeping the private stand/ground buffers for reuse.
    pub(crate) fn release_scene(&mut self) {
        self.scene_shares = None;
    }

    fn flora_view(&self) -> FloraView<'_> {
        let f = &self.flora;
        FloraView {
            config: &f.config,
            tick: f.tick,
            stands: match &f.stand_pages {
                Some(pages) => pages.view(),
                None => (&f.stands[f.stand_head..]).into(),
            },
            ground: &f.ground,
            ledger: &f.ledger,
            cover: self.shared_cover().map_or(&f.cover, Arc::as_ref),
            journal: None,
            // No crown cache, no field: as `Mirror::views`.
            crowns: CrownCache::none(),
            burrs: self.scene_shares.as_ref().map_or(&f.burrs[..], |s| s.burrs.as_slice()),
            field: cubarium_voxel_flora::GroundCover::none(),
            // MYC-FIELD: the troops are not mirrored yet (package 3 draws them).
            mycelium: cubarium_voxel_flora::Mycelium::none(),
        }
    }

    fn fauna_view(&self) -> FaunaView<'_> {
        let a = &self.fauna;
        FaunaView {
            config: self.scene_shares.as_ref().map_or(&a.config, |s| &*s.fauna.config),
            tick: a.tick,
            animals: self.scene_shares.as_ref().map_or(&a.animals[..], |s| s.fauna.animals.as_slice()),
            clutches: self.scene_shares.as_ref().map_or(&a.clutches[..], |s| s.fauna.clutches.as_slice()),
            larvae: self.scene_shares.as_ref().map_or(&a.larvae, |s| &*s.fauna.larvae),
            // RS-DRAW: the rimling's pods (their eggs are not drawn).
            pods: &a.pods,
            eggs: &cubarium_voxel_fauna::rimling_eggs::NO_EGGS,
            remains: &a.remains,
            ledger: &a.ledger,
            colony_events: self.scene_shares.as_ref().map_or(&a.colony_events[..], |s| s.fauna.events.as_slice()),
            displays: cubarium_voxel_fauna::Displays::Ids(&a.displaying),
        }
    }
}

/// RB-PACK-2: what a copy of the soil buckets is of: the soil journal's key at its fill, and
/// the world and terrain version it was of. Journal identities are unique in the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SoilAt {
    key: (u64, u64),
    world: Option<u64>,
    terrain: u64,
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
    /// RB-PACK: the water journals' keys at the last fill
    /// ([`cubarium_voxel::water_journal`]): the next fill sends what changed since.
    free_key: Option<(u64, u64)>,
    /// The wet set's size at the last fill that read it: the free-water bricks are read
    /// instead only while their cells are fewer.
    wet_len: usize,
    soil_key: Option<(u64, u64)>,
    /// RB-PACK-2: how the last fill brought the soil forward ([`SnapshotCopier::soil_into`]).
    soil_how: f64,
    /// RENDER-FEED: the material records of [`SnapshotCopier::fill_scene`].
    material_feed: MaterialFeed,
    /// STEP3-FLORA: its place in the live flora's change list ([`flora_changes`]).
    flora_track: FloraTrack,
    /// Sorted keys of the live ground. Hints only, shared by all buffers this copier fills.
    ground_keys: Vec<Site>,
    render_cover: cubarium_voxel_flora::RenderCover,
    /// COVER-WIRE: the cover looks' face reader, with `[render.meadow] cover_looks` on: the
    /// tufts of the species it draws are then left out of the stands.
    cover: Option<crate::voxel::cover_feed::CoverReader>,
    /// COVER-DRAPE (`[render.meadow] cover_drape`): how the cover reader drapes risers.
    cover_drape: cubarium_voxel::registry::CoverDrape,
    /// The tufts kept beside the cover looks (a buffer reused between fills).
    cover_tufts: Vec<Stand>,
    /// HOOK-MEASURE ([`crate::sink::gpu::pack_timer::hook_serial`]): the live scene's parts
    /// run one after another, each alone on the pool. The snapshot is the same either way.
    pub(crate) serial: bool,
}

/// Every copier's soil copies, numbered from 1 across the process, so a mirror fed by a
/// new copier still knows a newer copy from an older one.
static SOIL_COPIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl SnapshotCopier {
    /// A copier. RB-PACK: `_sweep` ([`crate::voxel::PackConfig::pore_sweep`]) is no longer
    /// read: the pore water follows the soil's change journal, every fill.
    pub fn new(_sweep: u32) -> SnapshotCopier {
        SnapshotCopier {
            terrain: None,
            material: Arc::new(Vec::new()),
            spare: None,
            world_id: None,
            terrain_ms: 0.0,
            terrain_local: false,
            last_tick: None,
            whole: true,
            tufts: Default::default(),
            sat_rows: None,
            pore_local: true,
            free_key: None,
            wet_len: 0,
            soil_key: None,
            soil_how: 0.0,
            material_feed: MaterialFeed::new(),
            flora_track: FloraTrack::default(),
            ground_keys: Vec::new(),
            render_cover: Default::default(),
            cover: None,
            cover_drape: Default::default(),
            cover_tufts: Vec::new(),
            serial: crate::sink::gpu::pack_timer::hook_serial(),
        }
    }

    /// COVER-WIRE: draw springturf, velvetpad and stonecushion with the accepted cover looks
    /// (`[render.meadow] cover_looks`): every fill then carries their covered faces
    /// ([`PackSnapshot::cover_faces`]) and its stands no tufts of them. Off (the default),
    /// the fills are as before.
    pub fn set_cover_looks(&mut self, on: bool) {
        if on != self.cover.is_some() {
            let way = self.cover_drape;
            self.cover = on.then(|| {
                let mut reader = crate::voxel::cover_feed::CoverReader::default();
                reader.drape = crate::voxel::cover_feed::drape::DrapeReader::new(way);
                reader
            });
        }
    }

    /// COVER-DRAPE (`[render.meadow] cover_drape`): with the cover looks on, draw a tread's cover
    /// down over the riser below its edge where soil holds there, this way (hang by default,
    /// Wrysk 2026-12-14). Off: the fills are as before.
    pub fn set_cover_drape(&mut self, way: cubarium_voxel::registry::CoverDrape) {
        self.cover_drape = way;
        if let Some(c) = &mut self.cover && c.drape.way != way {
            c.drape = crate::voxel::cover_feed::drape::DrapeReader::new(way);
            c.reset();
        }
    }

    /// COVER-PAUSED: the cover looks' faces of `view`'s world as a fill would hand them on
    /// (`None`: the switch is off), for an install, which posts no snapshot: a world opened
    /// paused draws its ground cover without waiting for a tick or an edit.
    pub fn read_cover_faces(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>) -> Option<Arc<crate::voxel::cover_feed::CoverFaces>> {
        let world_id = view.terrain_cache_key().map(|k| k.0);
        self.cover.as_mut().map(|c| c.read(view, flora, world_id))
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
        self.whole = true;
        self.tufts.reset();
        self.free_key = None;
        self.soil_key = None;
        self.material_feed.reset();
        self.flora_track.reset();
        self.ground_keys.clear();
        self.render_cover = Default::default();
        if let Some(c) = &mut self.cover {
            c.reset();
        }
    }

    /// Copy what the pack reads of this tick's world into `snap`.
    pub fn fill(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, snap: &mut PackSnapshot) {
        let at = std::time::Instant::now();
        // RB-PACK-2: the fill's parts, when the pack's phases are measured.
        let timed = crate::sink::gpu::pack_timer::enabled();
        let mut parts = std::mem::take(&mut snap.copy_parts);
        parts.clear();
        let mut lap_at = at;
        let mut lap = |name: &'static str| {
            if timed {
                let now = std::time::Instant::now();
                parts.push((name, (now - lap_at).as_secs_f64() * 1e3));
                lap_at = now;
            }
        };
        let n = view.material.len();
        if self.last_tick.is_some_and(|t| view.tick < t) {
            self.reset();
        }
        self.last_tick = Some(view.tick);
        let world_id = view.terrain_cache_key().map(|k| k.0);
        // STEP3-FLORA: no reader took the snapshot since its last fill.
        let flora_kept = !snap.applied;
        snap.scene_cursor = None;
        snap.release_scene();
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
        lap("copy terrain");

        // Free water (RB-PACK): the bricks the journal says changed since the last fill and
        // their cells, when it can say and they are not dense; else the wet set and its
        // values, or the whole grid. A snapshot refilled before a mirror took it in sends
        // the wet set, which owes nothing of the fill it replaces.
        snap.wet_free.clear();
        snap.free_all.clear();
        snap.free_vals.clear();
        snap.free_bricks = None;
        // The bricks' cells are read only while fewer than the wet set's (rain rewrites
        // every wet brick each tick: the set is then the cheaper read).
        let free_changes = self.free_key.filter(|_| snap.applied).and_then(|k| view.free_water_changes_since(k));
        match free_changes {
            Some(ch) if !ch.is_dense() && ch.len() * (BRICK as usize).pow(3) <= self.wet_len => {
                let c = view.config;
                let (w, h, d) = (c.width as usize, c.height as usize, c.depth as usize);
                let (bw, bh) = (c.width.div_ceil(BRICK), c.height.div_ceil(BRICK));
                let b = BRICK as usize;
                let mut bricks: Vec<u32> = ch.iter().map(|(bx, by, bz)| bx + bw * (by + bh * bz)).collect();
                bricks.sort_unstable();
                for &brick in &bricks {
                    let (bx, by, bz) = ((brick % bw) as usize, ((brick / bw) % bh) as usize, (brick / (bw * bh)) as usize);
                    for y in by * b..by * b + b {
                        for z in bz * b..bz * b + b {
                            for x in bx * b..bx * b + b {
                                snap.free_vals.push(if x < w && y < h && z < d { view.free[(y * d + z) * w + x] } else { 0.0 });
                            }
                        }
                    }
                }
                snap.free_bricks = Some(bricks);
                snap.wet_trusted = false;
                self.free_key = Some(ch.key());
            }
            _ => {
                self.free_key = view.free_water_key();
                snap.wet_trusted = view.wet_cells(&mut snap.wet);
                self.wet_len = snap.wet.len();
                if snap.wet_trusted {
                    snap.wet_free.extend(snap.wet.iter().map(|&i| view.free[i]));
                } else {
                    snap.free_all.extend_from_slice(view.free);
                }
            }
        }
        lap("copy free water");

        // Pore water (RB-PACK): the bricks the soil's journal says changed since the last
        // fill, and every brick of the soil columns a listed edit re-laid; or every brick (a
        // new world, an unlisted edit, the saturated zone moved, a journal that cannot
        // say, dense changes). A snapshot refilled before a mirror took it in keeps what it
        // owed.
        if snap.applied {
            snap.pore_bricks.clear();
            snap.pore_all = false;
        }
        let soil_changes = self.soil_key.and_then(|k| view.soil_water_changes_since(k));
        self.soil_key = match &soil_changes {
            Some(ch) => Some(ch.key()),
            None => view.soil_water_key(),
        };
        let whole = self.whole;
        let pore_whole = whole || n == 0 || soil_changes.as_ref().is_none_or(|ch| ch.is_dense());
        if pore_whole {
            snap.pore_all = true;
            snap.pore_bricks.clear();
            self.whole = false;
        } else if !snap.pore_all {
            let c = view.config;
            let (bw, bh) = (c.width.div_ceil(BRICK), c.height.div_ceil(BRICK));
            if let Some(ch) = &soil_changes {
                snap.pore_bricks.extend(ch.iter().map(|(bx, by, bz)| bx + bw * (by + bh * bz)));
            }
            // The re-laid soil columns, every brick up them.
            for &(bx, bz) in &relaid {
                snap.pore_bricks.extend((0..bh).map(|by| bx + bw * (by + bh * bz)));
            }
            snap.pore_bricks.sort_unstable();
            snap.pore_bricks.dedup();
        }
        // The buckets (RB-PACK-2): the world's at this fill, whatever fills came before.
        self.soil_into(view, world_id, whole, snap);
        lap("copy soil");

        let f = &mut snap.flora;
        f.config.clone_from(flora.config);
        f.tick = flora.tick;
        f.stand_head = 0;
        f.stand_pages = None;
        if flora.field.is_empty() {
            f.stands.clear();
            f.stands.extend(flora.stands.iter().copied());
        } else {
            // The field drawn as tufts among the stands (the view then omits the field).
            self.tufts.update(flora, view.config.width, view.config.depth);
            let drawn = kept_tufts(self.tufts.drawn(), self.cover.is_some(), &mut self.cover_tufts);
            crate::voxel::tufts::merge_into(flora.stands, drawn, &mut f.stands);
        }
        snap.cover = self.cover.as_mut().map(|c| c.read(view, flora, world_id));
        lap("copy stands");
        snap.flora_changes = Some(self.flora_track.fill(flora, world_id, snap.flora_changes.as_ref(), flora_kept));
        let f = &mut snap.flora;
        lap("flora changes");
        // RB-PACK-2: field by field into the grounds already held, each seed bank's vector
        // reused (a derived clone made a new one per site every fill).
        f.ground.truncate(flora.ground.len());
        let have = f.ground.len();
        for (d, s) in f.ground.iter_mut().zip(flora.ground) {
            copy_ground(d, s);
        }
        f.ground.extend_from_slice(&flora.ground[have..]);
        lap("copy ground");
        f.ledger.clone_from(flora.ledger);
        f.cover.clone_from(flora.cover);
        f.burrs.clear();
        f.burrs.extend_from_slice(flora.burrs);
        lap("copy cover");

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
        a.remains.clear();
        a.remains.extend_from_slice(fauna.remains);
        a.pods.clone_from(fauna.pods);
        fauna.displaying_ids(&mut a.displaying);
        lap("copy animals");
        if timed {
            // How the soil came forward: brick columns copied (0: none, it was current), or
            // why whole ([`SnapshotCopier::soil_into`]).
            parts.push(("#copy soil cols", self.soil_how));
        }

        snap.copy_parts = parts;
        snap.applied = false;
        snap.copy_ms = at.elapsed().as_secs_f64() * 1e3;
    }

    /// **RENDER-FEED: one post's scene** (the plan's §1.2; stage 1 plan §2.2 item 3 and
    /// §2.4). The terrain is shared (an `Arc`, patched by its edits, with the dirty bricks as
    /// [`SnapshotCopier::fill`] gives them); the material records come from the edit log and
    /// the water and pore records from `feed`, the session's producer; the flora and fauna
    /// parts are copied. Everything after the terrain runs as parallel tasks on `feed`'s
    /// pool. No free water, soil or pore copy: the producer's records replace them.
    ///
    /// **P-09:** the snapshot lets go of its old terrain before the refresh, so a dig
    /// patches a buffer no snapshot holds instead of copying the terrain whole.
    ///
    /// A snapshot refilled before the encoder took its lists ([`PackSnapshot::take_feed`])
    /// keeps them, the new records merged in, so nothing is lost.
    pub fn fill_scene(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, feed: &mut FieldFeed, snap: &mut PackSnapshot) {
        self.fill_scene_parts(view, flora, fauna, None, feed, snap);
    }

    /// Publish the cover records and lend the immutable roster and host cohorts to the packet.
    pub fn fill_live_scene(&mut self, view: &VoxelView<'_>, flora: &cubarium_voxel_flora::Flora, fauna: &cubarium_voxel_fauna::Fauna, feed: &mut FieldFeed, snap: &mut PackSnapshot) {
        self.fill_scene_parts(view, flora.view(), fauna.view(), Some((flora, fauna.render_inputs())), feed, snap);
    }

    fn fill_scene_parts(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, live: Option<(&cubarium_voxel_flora::Flora, cubarium_voxel_fauna::RenderInputs)>, feed: &mut FieldFeed, snap: &mut PackSnapshot) {
        let at = std::time::Instant::now();
        let timed = crate::sink::gpu::pack_timer::enabled();
        let mut parts = std::mem::take(&mut snap.copy_parts);
        parts.clear();
        let n = view.material.len();
        if self.last_tick.is_some_and(|t| view.tick < t) {
            self.reset();
        }
        self.last_tick = Some(view.tick);
        let world_id = view.terrain_cache_key().map(|k| k.0);
        let kept = !snap.applied;
        let mut dirty: Option<Vec<u32>> = Some(Vec::new());
        let was = self.terrain.map(|t| t.0);
        if self.terrain != Some((view.terrain_version, n)) || self.world_id != world_id {
            let t = std::time::Instant::now();
            // P-09: this snapshot's hold on its old buffer would force a whole copy.
            snap.world.material = Arc::new(Vec::new());
            dirty = self.refresh_terrain(view, world_id);
            self.terrain = Some((view.terrain_version, n));
            self.world_id = world_id;
            self.terrain_local = dirty.is_some();
            self.terrain_ms = t.elapsed().as_secs_f64() * 1e3;
        }
        snap.dirty = match (dirty, was) {
            (Some(mut bricks), Some(from)) => {
                let from = match snap.dirty.take() {
                    Some((old_from, old)) if kept && snap.world_id == world_id => {
                        bricks.extend(old);
                        old_from
                    }
                    _ if kept => u64::MAX,
                    _ => from,
                };
                bricks.sort_unstable();
                bricks.dedup();
                (from != u64::MAX && bricks.len() <= DIRTY_BRICKS_MAX).then_some((from, bricks))
            }
            _ => None,
        };
        let live_records = live.is_some() && flora.field.is_empty();
        let cursor_at = snap.scene_cursor;
        let fresh = snap.flora.ground.is_empty() && snap.flora.stands.is_empty() && snap.flora.stand_pages.is_none();
        let mut touched_asked = 0u8;
        let touched = snap.scene_cursor
            .filter(|_| live_records && world_id == snap.world_id && flora.tick >= snap.flora.tick && snap.flora.config == *flora.config)
            .and_then(|cursor| {
                touched_asked = 1;
                flora.touched_since(cursor)
            });
        snap.scene_cursor = live_records.then(|| flora.touch_cursor());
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
        let terrain_ms = at.elapsed().as_secs_f64() * 1e3;

        let serial = self.serial;
        let SnapshotCopier { tufts, material_feed, flora_track, ground_keys, render_cover, cover: cover_reader, cover_tufts, .. } = self;
        let cover_before = render_cover.counts();
        let reader_before = cover_reader.as_ref().map_or(0, |c| c.reads);
        let PackSnapshot { flora: f, fauna: a, scene_shares, fields, feed_material, flora_changes: changes, cover: cover_faces, .. } = snap;
        let pool = feed.pool().clone();
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
        let (mut fields_ms, mut stands_ms, mut ground_ms, mut rest_ms, mut changes_ms) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let FloraPart { config, tick, stand_head, stands, stand_pages, ground, ledger, cover, burrs } = f;
        let (mut stands_copied, mut ground_copied) = (StandCopied::default(), GroundCopied::default());
        let mut part_fields = || {
            let t = std::time::Instant::now();
            if kept {
                let (mut m, mut d) = (Lane::default(), FieldDelta::default());
                material_feed.fill(view, &mut m);
                feed.fill(view, &mut d);
                feed_material.merge(m);
                fields.merge(d);
            } else {
                material_feed.fill(view, feed_material);
                feed.fill(view, fields);
            }
            fields_ms = ms(t);
        };
        let mut part_stands = || {
            let t = std::time::Instant::now();
            if config != flora.config { config.clone_from(flora.config); }
            *tick = flora.tick;
            if flora.field.is_empty() {
                if let Some(flat) = flora.stands.as_slice() {
                    let reuse = stand_pages.take().is_none();
                    stands_copied = copy_stands(stands, stand_head, flat, touched.as_ref().filter(|_| reuse));
                } else {
                    let reuse = stand_pages.is_some();
                    if !reuse {
                        *stand_head = 0;
                        *stands = Vec::new();
                    }
                    let pages = stand_pages.get_or_insert_with(Default::default);
                    stands_copied.copied = pages.update(flora.stands, touched.as_ref().filter(|_| reuse));
                }
            } else {
                *stand_pages = None;
                tufts.update(flora, view.config.width, view.config.depth);
                let drawn = kept_tufts(tufts.drawn(), cover_reader.is_some(), cover_tufts);
                *stand_head = 0;
                crate::voxel::tufts::merge_into(flora.stands, drawn, stands);
                stands_copied.copied = stands.len();
            }
            *cover_faces = cover_reader.as_mut().map(|c| c.read(view, flora, world_id));
            stands_ms = ms(t);
        };
        // STEP3-FLORA: the changes, read off the live view's change list (beside the
        // copies: it reads the live view only).
        let mut part_changes = || {
            let t = std::time::Instant::now();
            *changes = Some(flora_track.fill(flora, world_id, changes.as_ref(), kept));
            changes_ms = ms(t);
        };
        let mut part_ground = || {
            let t = std::time::Instant::now();
            ground_copied = copy_ground_sites(ground, flora, touched.as_ref(), live_records.then_some(ground_keys));
            ground_ms = ms(t);
        };
        let part_rest = || {
            let t = std::time::Instant::now();
            ledger.clone_from(flora.ledger);
            *scene_shares = live.map(|(plants, fauna)| SceneShares {
                cover: render_cover.read(plants), burrs: plants.shared_burrs(), fauna,
            });
            if scene_shares.is_none() {
                cover.clone_from(flora.cover);
                a.animals.clear();
                a.animals.extend_from_slice(fauna.animals);
                a.larvae.clone_from(fauna.larvae);
                burrs.clear();
                burrs.extend_from_slice(flora.burrs);
                a.config.clone_from(fauna.config);
                a.clutches.clear();
                a.clutches.extend_from_slice(fauna.clutches);
                a.colony_events.clear();
                a.colony_events.extend_from_slice(fauna.colony_events);
            }
            a.tick = fauna.tick;
            a.ledger = *fauna.ledger;
            a.remains.clear();
            a.remains.extend_from_slice(fauna.remains);
            a.pods.clone_from(fauna.pods);
            fauna.displaying_ids(&mut a.displaying);
            rest_ms = ms(t);
        };
        let pool_at = std::time::Instant::now();
        // HOOK-MEASURE: serially, each part alone on the pool (its own wall, CPU and wait).
        let mut serial_times = [crate::sink::gpu::pack_timer::PartTime::default(); 5];
        if serial {
            use crate::sink::gpu::pack_timer::pool_part;
            serial_times = [
                pool_part(&pool, timed, part_fields).1,
                pool_part(&pool, timed, part_stands).1,
                pool_part(&pool, timed, part_changes).1,
                pool_part(&pool, timed, part_ground).1,
                pool_part(&pool, timed, part_rest).1,
            ];
        } else {
            pool.install(|| {
                rayon::scope(|s| {
                    s.spawn(move |_| part_fields());
                    s.spawn(move |_| part_stands());
                    s.spawn(move |_| part_changes());
                    s.spawn(move |_| part_ground());
                    s.spawn(move |_| part_rest());
                });
            });
        }
        if timed {
            parts.extend([
                ("scene pool wall", ms(pool_at)),
                ("copy terrain", terrain_ms),
                ("feed fields", fields_ms),
                ("copy stands", stands_ms),
                ("#copied stand records", stands_copied.copied as f64),
                ("#stand copies avoided by offset", stands_copied.avoided as f64),
                ("#copied ground records", ground_copied.copied as f64),
                ("#listed ground sites", ground_copied.listed as f64),
                ("#ground index hits", ground_copied.hits as f64),
                ("#ground entries", flora.ground.len() as f64),
                ("#stand entries", flora.stands.len() as f64),
                ("#no cursor", f64::from(u8::from(cursor_at.is_none()))),
                ("#cursor refused", f64::from(u8::from(cursor_at.is_some() && touched.is_none()))),
                ("#ground all", f64::from(u8::from(touched.as_ref().is_some_and(|t| t.ground_all)))),
                ("#stand splices", f64::from(u8::from(touched.as_ref().is_some_and(|t| t.splices.is_some())))),
                ("flora changes", changes_ms),
                ("copy ground", ground_ms),
                (if touched.is_some() { "copy ground listed" } else { "copy ground whole" }, ground_ms),
                (if touched.is_some() { "copy stands listed" } else { "copy stands whole" }, stands_ms),
                ("#new buffer", f64::from(u8::from(fresh))),
                ("#ground shifts", ground_copied.shifts as f64),
                ("feed water", feed.laps[0]),
                ("feed pore", feed.laps[1]),
                ("#feed water path", feed.laps[2]),
                ("#feed water cells", feed.laps[3]),
                ("copy cover+animals", rest_ms),
            ]);
            // HOOK-MEASURE: what each part walked and emitted.
            parts.extend(feed.counts.laps(feed.serial));
            let cover_now = render_cover.counts();
            let reader_now = cover_reader.as_ref().map_or(0, |c| c.reads);
            parts.extend([
                ("#feed pool threads", pool.current_num_threads() as f64),
                ("#hook serial", f64::from(u8::from(serial))),
                ("#cover publishes", (cover_now.publishes - cover_before.publishes) as f64),
                ("#cover whole pictures", (cover_now.wholes - cover_before.wholes) as f64),
                ("#cover picture copies", (cover_now.copies - cover_before.copies) as f64),
                ("#cover spares reused", (cover_now.spares_reused - cover_before.spares_reused) as f64),
                ("#cover records compared", (cover_now.compared - cover_before.compared) as f64),
                ("#cover records listed", (cover_now.listed - cover_before.listed) as f64),
                ("#cover reader reads", (reader_now - reader_before) as f64),
                ("#touched_since a fill", f64::from(touched_asked + flora_track.touched_runs)),
            ]);
            if serial {
                for (k, (cpu, wait)) in [
                    ("serial feed fields cpu", "serial feed fields wait"),
                    ("serial copy stands cpu", "serial copy stands wait"),
                    ("serial flora changes cpu", "serial flora changes wait"),
                    ("serial copy ground cpu", "serial copy ground wait"),
                    ("serial copy cover+animals cpu", "serial copy cover+animals wait"),
                ].into_iter().enumerate() {
                    parts.extend([(cpu, serial_times[k].cpu), (wait, serial_times[k].wait)]);
                }
            }
        }
        snap.copy_parts = parts;
        snap.applied = false;
        snap.producer_ms = fields_ms;
        snap.copy_ms = at.elapsed().as_secs_f64() * 1e3;
    }

    /// **RENDER-FEED beside [`SnapshotCopier::fill`]** (RF-SWITCH, until the hosted pack's old
    /// path goes): the material records from the edit log and the water and pore records
    /// from `feed`, the session's producer, into a snapshot `fill` just filled. Records the
    /// encoder has not taken yet (a snapshot of this world not encoded) are kept, the new
    /// ones merged in.
    pub fn fill_feed(&mut self, view: &VoxelView<'_>, feed: &mut FieldFeed, snap: &mut PackSnapshot) {
        let at = std::time::Instant::now();
        let (mut m, mut d) = (Lane::default(), FieldDelta::default());
        let material_feed = &mut self.material_feed;
        feed.pool().clone().install(|| rayon::join(|| material_feed.fill(view, &mut m), || feed.fill(view, &mut d)));
        snap.producer_ms = at.elapsed().as_secs_f64() * 1e3;
        snap.feed_material.merge(m);
        snap.fields.merge(d);
    }

    /// RENDER-FEED: an install sent `view`'s material whole: the next fill's material records
    /// are only what moved since.
    pub fn sent_material(&mut self, view: &VoxelView<'_>) {
        self.material_feed.sent_whole(view);
    }

    /// RB-PACK-2: bring `snap`'s soil buckets to `view`'s, whatever the snapshot held: left
    /// alone when they are of this fill's journal key already and the journal answers that
    /// nothing changed since it (RB-PACK-3); else the columns the soil's
    /// journal says moved since the copy the snapshot holds, when it can say and the world,
    /// terrain and layout are the same; else whole (`whole`: a new world). Numbered whenever
    /// they move, so a mirror takes only a newer copy. A view without soil gives empty
    /// buckets.
    fn soil_into(&mut self, view: &VoxelView<'_>, world: Option<u64>, whole: bool, snap: &mut PackSnapshot) {
        let number = || SOIL_COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let Some(live) = view.soil() else {
            snap.soil = cubarium_voxel::soil::Soil::default();
            snap.soil_at = None;
            snap.soil_copy = number();
            return;
        };
        let at = self.soil_key.map(|key| SoilAt { key, world, terrain: view.terrain_version });
        // RB-PACK-3: an equal key says nothing unless the journal can say: an unfitted one
        // (a clone before its first water phase) marks no write and keeps its key. Left
        // alone only on the journal's own empty answer since that key; `None` copies.
        let unmoved = || at.is_some_and(|a| view.soil_water_changes_since(a.key).is_some_and(|ch| ch.is_empty()));
        if !whole && at.is_some() && snap.soil_at == at && unmoved() {
            self.soil_how = 0.0;
            return;
        }
        // How it comes forward, for the measured phases: the brick columns copied, or why
        // whole (-1 a new world or nothing known, -2 the journal cannot say, -3 dense, -4
        // past half the columns, -5 another layout).
        let how: f64 = if whole {
            -1.0
        } else {
            match (snap.soil_at, at) {
                (Some(have), Some(now)) if have.world == now.world && have.terrain == now.terrain && have.key.0 == now.key.0 => {
                    let c = view.config;
                    let (w, d, b) = (c.width as usize, c.depth as usize, BRICK as usize);
                    match view.soil_water_changes_since(have.key) {
                        None => -2.0,
                        Some(ch) if ch.is_dense() => -3.0,
                        Some(ch) => {
                            let mut cols: Vec<(u32, u32)> = ch.iter().map(|(bx, _, bz)| (bz, bx)).collect();
                            cols.sort_unstable();
                            cols.dedup();
                            // Past half the brick columns a whole copy is the cheaper read.
                            if cols.len() * 2 > w.div_ceil(b) * d.div_ceil(b) {
                                -4.0
                            } else if snap.soil.copy_columns_from(
                                live,
                                cols.iter().flat_map(move |&(bz, bx)| {
                                    let (bx, bz) = (bx as usize * b, bz as usize * b);
                                    (bz..(bz + b).min(d)).flat_map(move |z| (bx..(bx + b).min(w)).map(move |x| z * w + x))
                                }),
                            ) {
                                cols.len() as f64
                            } else {
                                -5.0
                            }
                        }
                    }
                }
                _ => -1.0,
            }
        };
        let patched = how >= 0.0;
        if !patched {
            snap.soil.clone_from(live);
        }
        snap.soil_at = at;
        snap.soil_copy = number();
        self.soil_how = how;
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

struct SceneShares {
    cover: Arc<Cover>,
    burrs: Arc<Vec<Burr>>,
    fauna: cubarium_voxel_fauna::RenderInputs,
}

#[derive(Default)]
struct StandCopied {
    /// All row writes, including prefix initialization and repeated journal hits.
    copied: usize,
    /// Extra rows kept in place compared with a fixed start for these splices.
    avoided: usize,
}

// Enough room for small changes in either direction, bounded per packet.
const STAND_MARGIN: usize = 256;

// The unchanged rows between consecutive edits, as an old start and a new range.
fn stand_gaps(edits: &cubarium_voxel_flora::Splices) -> impl Iterator<Item = (usize, std::ops::Range<usize>)> {
    let starts = std::iter::once((0, 0)).chain(edits.list().iter().map(|e| (e.old_range().end, e.new_range().end)));
    let ends = edits.list().iter().map(|e| e.new as usize).chain(std::iter::once(edits.to_len as usize));
    starts.zip(ends).map(|((old, new), end)| (old, new..end))
}

// Count gaps by the start that preserves their physical slots, preferring the
// current start on a tie.
fn stand_offset(edits: &cubarium_voxel_flora::Splices, head: usize) -> (usize, usize) {
    let mut kept = [0usize; 2 * STAND_MARGIN + 1];
    let mut best = head;
    for (old, gap) in stand_gaps(edits) {
        if let Some(start) = (head + old).checked_sub(gap.start).filter(|&s| s < kept.len()) {
            kept[start] += gap.len();
            if kept[start] > kept[best] {
                best = start;
            }
        }
    }
    if kept[best] == kept[head] { best = head; }
    (best, kept[best] - kept[head])
}

fn whole_stands(out: &mut Vec<Stand>, head: &mut usize, live: &[Stand]) -> StandCopied {
    *head = (live.len() / 64).min(STAND_MARGIN);
    out.clear();
    if out.capacity() < live.len() + *head {
        *out = Vec::with_capacity(live.len() + 2 * *head + (live.len() / 32).max(8));
    }
    out.resize(*head, live[0]);
    out.extend_from_slice(live);
    StandCopied { copied: out.len(), avoided: 0 }
}

// The stock journal excludes the drink receipt, which no drawing reads.
fn copy_stands(out: &mut Vec<Stand>, head: &mut usize, live: &[Stand], touched: Option<&cubarium_voxel_flora::TouchedSince<'_>>) -> StandCopied {
    if live.is_empty() {
        out.clear();
        *head = 0;
        return StandCopied::default();
    }
    let old_len = out.len() - *head;
    let Some(t) = touched.filter(|t| t.splices.as_ref().map_or(old_len == live.len(), |s| {
        s.from_len as usize == old_len && s.to_len as usize == live.len()
    })) else {
        return whole_stands(out, head, live);
    };
    let mut count = StandCopied::default();
    if let Some(edits) = &t.splices {
        let old_head = *head;
        (*head, count.avoided) = stand_offset(edits, old_head);
        let end = *head + live.len();
        if end > out.capacity() {
            // A new allocation needs every row anyway. Refill and recenter it.
            return whole_stands(out, head, live);
        }
        out.truncate(end);
        // Append directly from live, then fill only the gaps between retained runs.
        let existing = out.len() - *head;
        out.extend_from_slice(&live[existing..]);
        count.copied += live.len() - existing;
        let rows = &mut out[*head..];
        let mut from = 0;
        for (old, gap) in stand_gaps(edits) {
            if old_head + old == *head + gap.start {
                rows[from..gap.start].copy_from_slice(&live[from..gap.start]);
                count.copied += gap.start - from;
                from = gap.end;
            }
        }
        rows[from..existing].copy_from_slice(&live[from..existing]);
        count.copied += existing - from;
    }
    for &index in t.stands.iter() {
        let i = index as usize;
        out[*head + i] = live[i];
        count.copied += 1;
    }
    count
}

/// What a scene fill's ground copy did ([`copy_ground_sites`]): entries copied (listed sites
/// once each, or the whole layer), the list's length with its repeats, and entries inserted
/// or removed.
#[derive(Clone, Copy, Debug, Default)]
struct GroundCopied {
    copied: usize,
    listed: usize,
    shifts: usize,
    /// Live records found without searching the full-size ground entries.
    hits: usize,
}

#[derive(Default)]
struct GroundRun {
    copied: usize,
    hits: usize,
    shifts: Vec<(usize, Option<usize>)>,
    key_shifts: Vec<(usize, Option<Site>)>,
}

/// Listed ground sites a parallel run of [`copy_ground_sites`] copies (a work size).
const GROUND_RUN: usize = 1024;

/// The first index at or after `from` whose site is not below `site`, in `s` sorted by site:
/// a galloping search from `from`, so ascending sites cost about the log of the gap between
/// them, not of the layer.
fn seek_site<T>(s: &[T], from: usize, site: Site, key: impl Fn(&T) -> Site) -> usize {
    let (mut lo, mut hi, mut step) = (from, from, 1);
    while hi < s.len() && key(&s[hi]) < site {
        lo = hi + 1;
        hi += step;
        step *= 2;
    }
    let hi = hi.min(s.len());
    lo + s[lo..hi].partition_point(|g| key(g) < site)
}

/// The ground as the live layer has it: the listed sites only, when the change list can say
/// (each site once, in site order, one forward pass over both layers; an arrival inserted and
/// a departure removed), else the whole layer. APP-POST: the list names a site as often as it
/// moved, in the order it moved, and each entry is read from the live layer as it stands, so
/// one ascending pass leaves `out` as the old per-entry binary searches did.
fn copy_ground_sites(
    out: &mut Vec<Ground>, flora: FloraView<'_>, touched: Option<&cubarium_voxel_flora::TouchedSince<'_>>,
    mut index: Option<&mut Vec<Site>>,
) -> GroundCopied {
    if let (Some(t), Some(keys)) = (touched.filter(|t| !t.ground_all), index.as_deref_mut()) {
        let mut sites = t.ground.to_vec();
        sites.sort_unstable();
        sites.dedup();
        let live = flora.ground;
        // In parallel runs of sites: each run writes only the entries of `out` from its first
        // site's index to the next run's (every site it holds is below the next run's first),
        // and lists its inserts (`Some(live index)`) and removals (`None`) at their index in
        // `out` before any of them, in ascending site order. The copy is bound by memory
        // latency (cold entries of a large layer), so the runs overlap their misses.
        let runs = sites.chunks(GROUND_RUN);
        let mut parts = Vec::with_capacity(runs.len());
        let mut rest: &mut [Ground] = out.as_mut_slice();
        for run in runs.rev() {
            let start = seek_site(rest, 0, run[0], |g| g.site);
            let (head, tail) = rest.split_at_mut(start);
            parts.push((start, tail, run));
            rest = head;
        }
        parts.reverse();
        use rayon::prelude::*;
        let done: Vec<GroundRun> = parts
            .into_par_iter()
            .map(|(base, out, run)| {
                let mut done = GroundRun::default();
                let (mut ki, mut li, mut oi) = (0, 0, 0);
                for (i, &site) in run.iter().enumerate() {
                    // Gallop over compact keys, avoiding a string of cold Ground
                    // reads. Re-anchor on the live layer whenever a guess fails.
                    let slot = seek_site(keys, ki, site, |&k| k);
                    let hint = li + (slot - ki);
                    let next = if live.get(hint).is_some_and(|g| g.site == site) {
                        done.hits += 1;
                        hint
                    } else {
                        seek_site(live, li, site, |g| g.site)
                    };
                    ki = slot;
                    // Between insertions and removals both cursors move the
                    // same distance. Confirm the key before using that slot.
                    let guess = if i == 0 { 0 } else { oi + (next - li) };
                    oi = if out.get(guess).is_some_and(|g| g.site == site) {
                        guess
                    } else {
                        seek_site(out, oi, site, |g| g.site)
                    };
                    li = next;
                    let here = li < live.len() && live[li].site == site;
                    let held = oi < out.len() && out[oi].site == site;
                    // The keys may be newer than this buffer. Update membership
                    // independently, even for a site that came and went since it.
                    if (keys.get(ki) == Some(&site)) != here {
                        done.key_shifts.push((ki, here.then_some(site)));
                    }
                    match (held, here) {
                        (true, true) => {
                            copy_ground(&mut out[oi], &live[li]);
                            done.copied += 1;
                        }
                        (false, true) => done.shifts.push((base + oi, Some(li))),
                        (true, false) => done.shifts.push((base + oi, None)),
                        (false, false) => {}
                    }
                }
                done
            })
            .collect();
        let mut stats = GroundCopied { listed: t.ground.len(), ..Default::default() };
        // Last first: each touches only the entries at and after its own index.
        for run in done.into_iter().rev() {
            stats.copied += run.copied + run.shifts.len();
            stats.shifts += run.shifts.len();
            stats.hits += run.hits;
            for (at, from) in run.shifts.into_iter().rev() {
                match from {
                    Some(li) => out.insert(at, live[li].clone()),
                    None => { out.remove(at); }
                }
            }
            for (at, key) in run.key_shifts.into_iter().rev() {
                match key {
                    Some(site) => keys.insert(at, site),
                    None => { keys.remove(at); }
                }
            }
        }
        return stats;
    }
    out.truncate(flora.ground.len());
    let kept = out.len();
    if let Some(keys) = index {
        keys.clear();
        let n = flora.ground.len();
        if keys.capacity() < n {
            keys.reserve_exact(n + n / 32);
        }
        for (g, src) in out.iter_mut().zip(flora.ground) {
            copy_ground(g, src);
            keys.push(src.site);
        }
        keys.extend(flora.ground[kept..].iter().map(|g| g.site));
    } else {
        for (g, src) in out.iter_mut().zip(flora.ground) {
            copy_ground(g, src);
        }
    }
    out.extend_from_slice(&flora.ground[kept..]);
    GroundCopied { copied: flora.ground.len(), listed: flora.ground.len(), ..Default::default() }
}

/// RB-PACK-2: `*d = s.clone()` without a new seed-bank vector: every field (the pattern is
/// exhaustive, so a field added to `Ground` must be added here), the seeds into `d`'s own.
fn copy_ground(d: &mut Ground, s: &Ground) {
    let Ground {
        site,
        mineral,
        litter,
        litter_energy,
        litter_mineral,
        fragmented_s,
        seeds,
        dead_wood,
        dead_wood_mineral,
        dead_wood_energy,
        carrion,
        carrion_mineral,
        carrion_energy,
        last_landing,
        sprouting,
        sprouting_fungus,
        film,
        film_mineral,
        film_energy,
        myc,
        myc_mineral,
        myc_energy,
        net,
        vine_seeds,
    } = s;
    d.site = *site;
    d.mineral = *mineral;
    d.litter = *litter;
    d.litter_energy = *litter_energy;
    d.litter_mineral = *litter_mineral;
    d.fragmented_s = *fragmented_s;
    d.seeds.clear();
    d.seeds.extend_from_slice(seeds);
    d.dead_wood = *dead_wood;
    d.dead_wood_mineral = *dead_wood_mineral;
    d.dead_wood_energy = *dead_wood_energy;
    d.carrion = *carrion;
    d.carrion_mineral = *carrion_mineral;
    d.carrion_energy = *carrion_energy;
    d.last_landing = *last_landing;
    d.sprouting = *sprouting;
    d.sprouting_fungus = *sprouting_fungus;
    d.film = *film;
    d.myc = *myc;
    d.myc_mineral = *myc_mineral;
    d.myc_energy = *myc_energy;
    d.net = *net;
    d.film_mineral = *film_mineral;
    d.film_energy = *film_energy;
    d.vine_seeds = *vine_seeds;
}

/// The pack's side of the snapshots ([`self`]): the dense water grids they update, and the
/// views over a snapshot that the packer reads.
#[derive(Default)]
pub struct Mirror {
    /// Free water, dense, and every cell a snapshot may have left wet since the last whole
    /// one (to clear before the next whole one; `in_set` one bit per cell, so each is listed
    /// once).
    free: Vec<f64>,
    set: Vec<usize>,
    in_set: Vec<u64>,
    /// The newest soil buckets a snapshot has brought, and which copy they are.
    soil: cubarium_voxel::soil::Soil,
    soil_copy: u64,
    soil_at: Option<SoilAt>,
    /// RB-PACK: the bricks whose free water, and whose pore water, snapshots taken in since
    /// the last pack that landed changed (sorted, unique); `None`, any (a whole snapshot or
    /// a new grid). The packer compares only those against what it holds.
    owed_free: Option<Vec<u32>>,
    owed_pore: Option<Vec<u32>>,
}

/// RB-PACK: which cells of a water channel a pack must compare against what it drew.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum WaterHint<'a> {
    /// Ask the view's own change journal ([`cubarium_voxel::water_journal`]); a view with
    /// none, or one that cannot say, compares everything.
    #[default]
    Ask,
    /// Everything (the free water: the wet set, now and before).
    Whole,
    /// Only the cells of these bricks ([`brick_of`]'s numbering).
    Bricks(&'a [u32]),
}

/// What a pack of a snapshot may skip, from the [`Mirror`]: the wet set it would otherwise
/// rebuild from the free-water grid, and the only free-water and pore-water bricks that can
/// have moved.
#[derive(Clone, Copy, Default)]
pub(crate) struct Hint<'a> {
    pub terrain: Option<&'a Arc<Vec<Material>>>,
    pub wet: Option<&'a [usize]>,
    pub free: WaterHint<'a>,
    pub pore: WaterHint<'a>,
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
            self.in_set = vec![0; n.div_ceil(64)];
            self.owed_free = None;
            self.owed_pore = None;
        }
        let bit = |bits: &[u64], i: usize| bits[i / 64] >> (i % 64) & 1 != 0;
        match &snap.free_bricks {
            Some(bricks) => {
                // RB-PACK: the changed bricks' cells, over the grid's.
                let c = &snap.world.config;
                let (w, h, d) = (c.width as usize, c.height as usize, c.depth as usize);
                let (bw, bh) = (c.width.div_ceil(BRICK), c.height.div_ceil(BRICK));
                let b = BRICK as usize;
                let mut vals = snap.free_vals.iter();
                for &brick in bricks {
                    let (bx, by, bz) = ((brick % bw) as usize, ((brick / bw) % bh) as usize, (brick / (bw * bh)) as usize);
                    for y in by * b..by * b + b {
                        for z in bz * b..bz * b + b {
                            for x in bx * b..bx * b + b {
                                let v = vals.next().copied().unwrap_or(0.0);
                                if x < w && y < h && z < d {
                                    let i = (y * d + z) * w + x;
                                    self.free[i] = v;
                                    if v != 0.0 && !bit(&self.in_set, i) {
                                        self.in_set[i / 64] |= 1 << (i % 64);
                                        self.set.push(i);
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(owed) = &mut self.owed_free {
                    owed.extend_from_slice(bricks);
                    owed.sort_unstable();
                    owed.dedup();
                }
            }
            None => {
                if snap.wet_trusted {
                    for &i in &self.set {
                        self.free[i] = 0.0;
                        self.in_set[i / 64] = 0;
                    }
                    for (&i, &v) in snap.wet.iter().zip(&snap.wet_free) {
                        self.free[i] = v;
                    }
                    self.set.clear();
                    self.set.extend_from_slice(&snap.wet);
                } else if snap.free_all.len() == n {
                    self.free.copy_from_slice(&snap.free_all);
                    self.in_set.fill(0);
                    self.set.clear();
                    self.set.extend((0..n).filter(|&i| self.free[i] != 0.0));
                }
                for &i in &self.set {
                    self.in_set[i / 64] |= 1 << (i % 64);
                }
                self.owed_free = None;
            }
        }
        if snap.soil_copy > self.soil_copy {
            // RB-PACK: taken by a swap, not a clone. RB-PACK-2: the snapshot takes the older
            // copy with its number and what it is of, so its next fill brings it forward by
            // what moved since.
            std::mem::swap(&mut self.soil, &mut snap.soil);
            std::mem::swap(&mut self.soil_copy, &mut snap.soil_copy);
            std::mem::swap(&mut self.soil_at, &mut snap.soil_at);
        }
        crate::sink::gpu::pack_timer::count!("#snap free bricks", snap.free_bricks.as_ref().map_or(-1.0, |b| b.len() as f64));
        crate::sink::gpu::pack_timer::count!("#snap pore bricks", if snap.pore_all { -1.0 } else { snap.pore_bricks.len() as f64 });
        if snap.pore_all {
            self.owed_pore = None;
        } else if let Some(owed) = &mut self.owed_pore {
            owed.extend_from_slice(&snap.pore_bricks);
            owed.sort_unstable();
            owed.dedup();
        }
        snap.applied = true;
    }

    /// A pack of what was taken in landed: nothing more is owed.
    pub fn packed(&mut self) {
        for owed in [&mut self.owed_free, &mut self.owed_pore] {
            match owed {
                Some(o) => o.clear(),
                None => *owed = Some(Vec::new()),
            }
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
        (view, snap.flora_view(), snap.fauna_view())
    }

    /// RB-PACK-2: the copy held to the world it was copied from, for the oracle: `None` when
    /// this mirror's free water (cell by cell, to the bit) and soil buckets are `view`'s own
    /// (the live world's at the snapshot's tick), else what differs.
    #[doc(hidden)]
    pub fn differs_from(&self, view: &VoxelView<'_>) -> Option<String> {
        let live: &[f64] = view.free;
        if self.free.len() != live.len() {
            return Some(format!("the mirror's free water has {} cells, the world's {}", self.free.len(), live.len()));
        }
        if let Some(i) = self.free.iter().zip(live).position(|(a, b)| a.to_bits() != b.to_bits()) {
            let (x, y, z) = view.config.coords(i);
            return Some(format!("free water at ({x}, {y}, {z}) is {}, the world's {}", self.free[i], live[i]));
        }
        let empty = cubarium_voxel::soil::Soil::default();
        let soil = view.soil().unwrap_or(&empty);
        if *soil != self.soil {
            let m = &view.config.materials;
            return Some(format!(
                "the soil buckets differ: {} m³ in {} saturated rows, the world's {} m³ in {}",
                self.soil.total_m3(m),
                self.soil.sat_rows(),
                soil.total_m3(m),
                soil.sat_rows()
            ));
        }
        None
    }

    /// What the pack of the snapshot last taken in may skip.
    pub(crate) fn hint<'a>(&'a self, snap: &'a PackSnapshot) -> Hint<'a> {
        let water = |owed: &'a Option<Vec<u32>>| match owed {
            Some(b) => WaterHint::Bricks(b),
            None => WaterHint::Whole,
        };
        Hint {
            terrain: Some(&snap.world.material),
            wet: (snap.wet_trusted && snap.free_bricks.is_none()).then_some(snap.wet.as_slice()),
            free: water(&self.owed_free),
            pore: water(&self.owed_pore),
            dirty: snap.dirty_bricks(),
            world: snap.world_id(),
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for PackSnapshot {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        if let Some(s) = &self.scene_shares {
            s.cover.heap_bytes(r, &child(path, "flora.cover"));
            s.burrs.heap_bytes(r, &child(path, "flora.burrs"));
            s.fauna.config.heap_bytes(r, &child(path, "fauna.config"));
            s.fauna.animals.heap_bytes(r, &child(path, "fauna.animals"));
            s.fauna.larvae.heap_bytes(r, &child(path, "fauna.larvae"));
            s.fauna.clutches.heap_bytes(r, &child(path, "fauna.clutches"));
            s.fauna.events.heap_bytes(r, &child(path, "fauna.colony_events"));
        }
        self.world.heap_bytes(r, &child(path, "world"));
        self.flora.heap_bytes(r, &child(path, "flora"));
        self.fauna.heap_bytes(r, &child(path, "fauna"));
        self.wet.heap_bytes(r, &child(path, "wet"));
        self.wet_free.heap_bytes(r, &child(path, "wet_free"));
        self.free_all.heap_bytes(r, &child(path, "free_all"));
        self.free_bricks.heap_bytes(r, &child(path, "free_bricks"));
        self.free_vals.heap_bytes(r, &child(path, "free_vals"));
        self.pore_bricks.heap_bytes(r, &child(path, "pore_bricks"));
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
        if let Some(pages) = &self.stand_pages { pages.heap_bytes(r, &child(path, "stands")); }
        self.ground.heap_bytes(r, &child(path, "ground"));
        self.cover.heap_bytes(r, &child(path, "cover"));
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
        self.pods.heap_bytes(r, &child(path, "pods"));
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for SnapshotCopier {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.material.heap_bytes(r, &child(path, "material"));
        self.spare.heap_bytes(r, &child(path, "spare"));
        self.render_cover.heap_bytes(r, &child(path, "cover"));
        r.vec(&child(path, "ground_keys"), &self.ground_keys);
        self.tufts.heap_bytes(r, &child(path, "tufts"));
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Mirror {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.free.heap_bytes(r, &child(path, "free"));
        self.set.heap_bytes(r, &child(path, "set"));
        self.in_set.heap_bytes(r, &child(path, "in_set"));
        self.soil.heap_bytes(r, &child(path, "soil"));
        self.owed_free.heap_bytes(r, &child(path, "owed_free"));
        self.owed_pore.heap_bytes(r, &child(path, "owed_pore"));
    }
}
