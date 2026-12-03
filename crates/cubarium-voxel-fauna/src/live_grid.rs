//! **The live controller stage's occupancy, held between stages and patched** (SPEED-MATURE).
//!
//! A mature world's stage used to lay two whole-ring grids from scratch every tick — every
//! stand's layer discs, every ground pool, every body — although between two plant steps
//! almost nothing in them moves, and a plant step moves only the crowns that crossed a cell.
//! [`LiveGrid`] keeps **one** grid of the stand classes and ground pools and, each stage,
//!
//! - compares every stand with the one it laid (site, species, wood and layer stocks, to
//!   the bit); only a stand whose discs' **cells or class** moved dirties the columns its
//!   old and new discs box, and those columns are re-laid from every stand that reaches
//!   them, in stand order, foliage before trunks — the whole build's order restricted to
//!   them, so they hold exactly what a fresh build holds;
//! - compares the ground entries' organic stocks; a column whose pools' cell runs moved is
//!   re-laid, and the pools' tops are read from a per-column index rebuilt from the ground;
//! - clears and re-lays the bodies, both flavours side by side in their own bits: the v2
//!   cone's one cell per body and the predation occupancy's bodies with volume.
//!
//! A stage with too many dirty columns, another world or shape, or no current reach index
//! in the plant layer rebuilds everything, on the compute pool. Every reading through a
//! [`LiveView`] equals the reading of [`super::build_occupancy_as`] on the same state (the
//! window aside: the live grid covers the whole ring, which a windowed build's observers
//! read the same). Exact: no knob.

use crate::grid_rows::Rows;
use std::ops::Range;

use rustc_hash::FxHashMap;

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FaceLayer, FloraView, Ground, MAX_FOLIAGE_LAYERS, Site, Species, TouchCursor};

use super::{
    BODY_BIT, Band, CellOccupancy, ENV_MASK, ENV_TRUNK, Fine, LayerDisc, POOL_BIT, StandDiscs, bands_of,
    field_disc, field_shows, pool_top_m,
};

/// A second body in a v2-cone cell.
const MULTI_FLAT: u8 = 0b0001_0000;
/// A body with volume (the predation occupancy) fills the cell.
const BODY_VOLUME: u8 = 0b0010_0000;
/// A second body with volume in the cell.
const MULTI_VOLUME: u8 = 0b0100_0000;

/// Which of the two body layers a [`LiveView`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flavour {
    /// One cell per body, the v2 cone's.
    Flat,
    /// Bodies with volume, the predation occupancy's.
    Volume,
}

impl Flavour {
    const fn bits(self) -> (u8, u8) {
        match self {
            Flavour::Flat => (BODY_BIT, MULTI_FLAT),
            Flavour::Volume => (BODY_VOLUME, MULTI_VOLUME),
        }
    }
}

/// A run of [`LiveGrid::discs`], `start..end`: a `Range` that is `Copy`, so the records move
/// in place under a spread plant step's splices (PLANT-SPREAD D).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DiscRun {
    start: u32,
    end: u32,
}

impl DiscRun {
    fn len(&self) -> usize {
        (self.end - self.start) as usize
    }
}

/// A stand as the grid last laid it.
#[derive(Clone, Copy, Debug)]
struct Laid {
    key: (Site, FaceLayer),
    species: Species,
    wood: u64,
    stock: [u64; MAX_FOLIAGE_LAYERS],
    /// Its discs in [`LiveGrid::discs`].
    discs: DiscRun,
    /// The widest disc's half-width in cells: the box its discs can touch.
    span: i64,
}

/// One body's slab as laid, enough to say whether a cell is its own.
#[derive(Clone, Copy, Debug)]
struct Slab {
    id: u64,
    ax: i64,
    az: i64,
    x_m: f64,
    z_m: f64,
    r2: f64,
    span: i64,
    from: i64,
    to: i64,
}

impl Slab {
    /// The same slab, to the bit.
    fn same(&self, o: &Slab) -> bool {
        (self.id, self.ax, self.az, self.span, self.from, self.to) == (o.id, o.ax, o.az, o.span, o.from, o.to)
            && (self.x_m.to_bits(), self.z_m.to_bits(), self.r2.to_bits()) == (o.x_m.to_bits(), o.z_m.to_bits(), o.r2.to_bits())
    }

    /// Every column `(x wrapped, z)` the slab fills, as [`Band::lay_bodies`] walks them: `z`
    /// wrapped too on a torus, cut at a ring's walls. The disc test reads the unwrapped
    /// column, as across the x seam.
    fn for_each_column(&self, c: &cubarium_voxel::Config, mut f: impl FnMut(i64, i64)) {
        let v = c.voxel_m;
        let wrap = c.wrap();
        for dz in -self.span..=self.span {
            let z = self.az + dz;
            let Some(zw) = wrap.z(z) else {
                continue;
            };
            for dx in -self.span..=self.span {
                let x = self.ax + dx;
                if dx != 0 || dz != 0 {
                    let cx = (x as f64 + 0.5) * v - self.x_m;
                    let cz = (z as f64 + 0.5) * v - self.z_m;
                    if cx * cx + cz * cz > self.r2 {
                        continue;
                    }
                }
                f(x.rem_euclid(i64::from(c.width)), i64::from(zw));
            }
        }
    }

    /// The slab's cells in column `(x, z)`.
    fn column_cells(&self, c: &cubarium_voxel::Config, (x, z): (i64, i64), mut f: impl FnMut(usize)) {
        for layer in self.from.max(1)..self.to.min(i64::from(c.height)) {
            f(c.index(x, layer as u32, z as u32));
        }
    }
}

/// One flavour's bodies as laid: a slab per body, and how many fill each cell, so a stage
/// re-lays only the bodies that moved.
#[derive(Clone, Debug, Default)]
struct Bodies {
    /// Nonempty cells only; the dense occupancy byte remains the query path. FxHash: the
    /// keys are cell indices, hashed on the sim path every stage (SIM-SMALL).
    count: FxHashMap<usize, u8>,
    /// Sorted by id (the animals are).
    slabs: Vec<Slab>,
    /// Scratch: the stage's slabs.
    next: Vec<Slab>,
    /// Scratch: a moved slab's columns before and after, kept between stages so that a
    /// body's move allocates nothing (SIM-SMALL).
    was: Vec<(i64, i64)>,
    now: Vec<(i64, i64)>,
}

impl Bodies {
    /// Forget every body, for a grid laid from zero.
    fn reset(&mut self) {
        self.count.clear();
        self.slabs.clear();
    }

    /// Add or take away one slab's bodies, cell by cell, and set each cell's bits from its
    /// count.
    fn apply(&mut self, cells: &mut [u8], c: &cubarium_voxel::Config, slab: &Slab, add: bool, bits: (u8, u8)) {
        let mut columns = std::mem::take(&mut self.was);
        columns.clear();
        slab.for_each_column(c, |x, z| columns.push((x, z)));
        for &col in &columns {
            self.apply_column(cells, c, slab, col, add, bits);
        }
        self.was = columns;
    }

    /// A body moved from slab `o` to slab `n`: when both span the same layers, only the
    /// columns one fills and the other does not change; else all of both.
    fn shift(&mut self, cells: &mut [u8], c: &cubarium_voxel::Config, o: &Slab, n: &Slab, bits: (u8, u8)) {
        if (o.from, o.to) != (n.from, n.to) {
            self.apply(cells, c, o, false, bits);
            self.apply(cells, c, n, true, bits);
            return;
        }
        let (mut was, mut now) = (std::mem::take(&mut self.was), std::mem::take(&mut self.now));
        was.clear();
        now.clear();
        o.for_each_column(c, |x, z| was.push((x, z)));
        n.for_each_column(c, |x, z| now.push((x, z)));
        was.sort_unstable();
        now.sort_unstable();
        for &col in &was {
            if now.binary_search(&col).is_err() {
                self.apply_column(cells, c, o, col, false, bits);
            }
        }
        for &col in &now {
            if was.binary_search(&col).is_err() {
                self.apply_column(cells, c, n, col, true, bits);
            }
        }
        (self.was, self.now) = (was, now);
    }

    fn apply_column(
        &mut self,
        cells: &mut [u8],
        c: &cubarium_voxel::Config,
        slab: &Slab,
        col: (i64, i64),
        add: bool,
        (body, multi): (u8, u8),
    ) {
        let count = &mut self.count;
        slab.column_cells(c, col, |cell| {
            let n = count.entry(cell).or_default();
            *n = if add { n.saturating_add(1) } else { n.saturating_sub(1) };
            let b = &mut cells[cell];
            *b &= !(body | multi);
            if *n >= 1 {
                *b |= body;
            }
            if *n >= 2 {
                *b |= multi;
            }
            if *n == 0 {
                count.remove(&cell);
            }
        });
    }
}

/// The cells `from..to` a ground entry's pool reaches and its top, as [`Band::lay_pools`]
/// walks them; `None` for no pool or none of its cells.
fn pool_run(c: &cubarium_voxel::Config, g: &Ground, density: f64) -> Option<(u32, u32, f64)> {
    let top = pool_top_m(g, c.voxel_m, density)?;
    if g.site.z >= c.depth || g.site.x >= c.width {
        return None;
    }
    let from = g.site.y + 1;
    let mut to = from;
    while to < c.height && f64::from(to) * c.voxel_m < top {
        to += 1;
    }
    (to > from).then_some((from, to, top))
}

type PoolRun = (u32, u32, f64);

/// A run's stable address is its column and its bottom (one above the ground site).
/// Runs in a column have the same order as their ground sites.
#[derive(Default)]
struct PoolIndex {
    columns: Vec<smallvec::SmallVec<[PoolRun; 1]>>,
    width: usize,
    keys: Rows<(Site, u64)>,
    #[cfg(test)]
    flat: std::sync::OnceLock<FlatPools>,
}

impl PoolIndex {
    fn build(view: &VoxelView<'_>, ground: &[Ground], density: f64) -> Self {
        let c = view.config;
        let width = c.width as usize;
        let mut p = Self {
            columns: vec![smallvec::SmallVec::new(); width * c.depth as usize],
            width,
            keys: Rows::new(width),
            ..Self::default()
        };
        for g in ground {
            p.keys.push(g.site.x, (g.site, ground_organic(g)));
            if let Some(run) = pool_run(c, g, density) {
                p.columns[g.site.z as usize * width + g.site.x as usize].push(run);
            }
        }
        p
    }

    fn column(&self, col: usize) -> &[PoolRun] {
        self.columns.get(col).map_or(&[], |runs| runs.as_slice())
    }

    /// Return whether the occupied cells changed. A change of top inside the same cells
    /// updates the query's height without requiring those cells to be laid again.
    fn set_run(&mut self, site: Site, run: Option<PoolRun>) -> bool {
        #[cfg(test)]
        self.flat.take();
        if site.x as usize >= self.width {
            return false;
        }
        let col = site.z as usize * self.width + site.x as usize;
        let Some(runs) = self.columns.get_mut(col) else { return false };
        let mut _probes = 0;
        let at = runs.partition_point(|r| {
            _probes += 1;
            r.0 - 1 < site.y
        });
        let before = runs.get(at).copied().filter(|r| r.0 - 1 == site.y);
        match (before, run) {
            (Some(_), Some(r)) => runs[at] = r,
            (None, None) => return false,
            _ => {
                #[cfg(feature = "profile")]
                {
                    use cubarium_voxel::profile::{Count, add};
                    add(Count::GridPoolEdits, 1);
                    add(Count::GridPoolRuns, _probes + (runs.len() - at - usize::from(before.is_some())) as u64);
                }
                if let Some(r) = run {
                    runs.insert(at, r);
                } else {
                    runs.remove(at);
                }
            }
        }
        before.map(|r| (r.0, r.1)) != run.map(|r| (r.0, r.1))
    }

    #[cfg(test)]
    fn reshape(&mut self, keys: &[(Site, u64)], edits: &[(usize, Option<PoolRun>)], width: usize) {
        assert_eq!(width, self.width);
        for &(gi, run) in edits {
            self.set_run(keys[gi].0, run);
        }
    }

    fn same(&self, other: &Self) -> bool {
        self.keys.iter().eq(other.keys.iter())
            && self.columns.len() == other.columns.len()
            && self.columns.iter().zip(&other.columns).all(|(a, b)| {
                a.len() == b.len()
                    && a.iter().zip(b).all(|(a, b)| (a.0, a.1, a.2.to_bits()) == (b.0, b.1, b.2.to_bits()))
            })
    }
}

// Packed diagnostic view used by the independent rebuild checks. Derive its offsets and
// inverse from the actual stored columns, so inspecting an index checks its logical order.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct FlatPools {
    ground: Vec<(Site, u64)>,
    col_start: Vec<u32>,
    slot: Vec<u32>,
    owner: Vec<u32>,
    runs: Vec<PoolRun>,
}
#[cfg(test)]
impl std::ops::Deref for PoolIndex {
    type Target = FlatPools;
    fn deref(&self) -> &FlatPools {
        self.flat.get_or_init(|| {
            let ground: Vec<_> = self.keys.iter().copied().collect();
            let mut flat = FlatPools { slot: vec![u32::MAX; ground.len()], ground, ..Default::default() };
            for (col, runs) in self.columns.iter().enumerate() {
                flat.col_start.push(flat.runs.len() as u32);
                for &run in runs {
                    let site = Site { x: (col % self.width) as u32, z: (col / self.width) as u32, y: run.0 - 1 };
                    let gi = flat.ground.binary_search_by_key(&site, |k| k.0).expect("run has a ground site");
                    flat.slot[gi] = flat.runs.len() as u32;
                    flat.owner.push(gi as u32);
                    flat.runs.push(run);
                }
            }
            flat.col_start.push(flat.runs.len() as u32);
            flat
        })
    }
}
#[cfg(test)]
impl std::ops::Deref for LiveGrid {
    type Target = FlatPools;
    fn deref(&self) -> &FlatPools {
        &self.pools
    }
}
// Fixtures seed the packed keys immediately before assigning the matching pool build.
// Replacing the index installs both its runs and its authoritative slabbed keys.
#[cfg(test)]
impl std::ops::DerefMut for LiveGrid {
    fn deref_mut(&mut self) -> &mut FlatPools {
        let _ = &*self.pools;
        self.pools.flat.get_mut().unwrap()
    }
}

/// The live stage's occupancy grid, kept on the fauna between stages. Session state, like
/// the controllers: not saved and not cloned.
#[derive(Default)]
pub(crate) struct LiveGrid {
    built: bool,
    shape: (u64, u32, u32, u32, bool, u64, u64),
    cells: Vec<u8>,
    stands: Rows<Laid>,
    discs: Vec<LayerDisc>,
    pools: PoolIndex,
    flat: Bodies,
    volume: Bodies,
    /// Per column, scratch: dirty this stage.
    mask: Vec<bool>,
    /// PLANT-SPREAD F: whether the last patch read the ground from the change list's sites
    /// (the oracle's `ground_listed` row).
    ground_by_list: bool,
    /// The ground-cover field's change log as laid (GROUNDCOVER-3): the cells it lists since
    /// dirty their columns, which are re-laid like a moved stand's.
    field: cubarium_voxel_flora::FieldCursor,
    /// GC-FAUNA: each field cell's showing as the grid last laid it over its whole disc (a
    /// cell with no showing is absent): a listed cell whose showing is still this one changes
    /// nothing the grid holds.
    field_laid: FxHashMap<Site, cubarium_voxel_flora::Shown>,
    /// Statistics for a diagnostic: full rebuilds and patched stages so far.
    pub(crate) rebuilds: u64,
    pub(crate) patches: u64,
    /// Columns re-laid by patches so far.
    pub(crate) relaid: u64,
    /// GC-FAUNA: field sites the patches read off the change log so far, those whose showing
    /// had moved from the one laid, and of those the ones whose disc alone moved (the same
    /// rows and class).
    pub(crate) field_listed: u64,
    pub(crate) field_moved: u64,
    pub(crate) field_disc_only: u64,
    /// Patches whose stands were compared in place.
    pub(crate) in_place: u64,
    /// FAUNA-MAPS M2 (PLANT-CLOCK): where the plant layer's change list stood when the grid
    /// last read the layer, and the ground list it read (a view built by hand over another is
    /// read whole): between plant steps a patch re-reads only the stands and ground entries the
    /// list names since.
    touch: Option<(TouchCursor, usize)>,
    /// Patches that read only the change list's entries.
    pub(crate) touched: u64,
    /// Vacated disc spans by length, reused by subsequent replacements.
    free_discs: Vec<Vec<DiscRun>>,
    near_words: Vec<u64>,
}

/// One stand's comparison with its record: `None` when the list changed shape there (another
/// stand in its place, or another disc count), `Some(None)` when its wood and stocks are the
/// record's to the bit, else its new record and discs.
type Restand = Option<Option<(usize, Laid, Vec<LayerDisc>)>>;

fn restand(fv: &FloraView<'_>, si: usize, was: &Laid, buf: &mut Vec<cubarium_voxel_flora::StandLayer>) -> Restand {
    let stand = &fv.stands[si];
    if was.key != (stand.site, stand.place) || was.species != stand.species {
        return None;
    }
    if was.wood == stand.wood.to_bits() && was.stock == stand.layer_stock.map(f64::to_bits) {
        return Some(None);
    }
    let mut discs = Vec::new();
    let laid = read_stand(fv, si, buf, &mut discs);
    if discs.len() != was.discs.len() {
        return None;
    }
    Some(Some((si, laid, discs)))
}

/// A ground entry's organic stock as the grid keys it.
fn ground_organic(g: &Ground) -> u64 {
    (g.litter + g.carrion + g.dead_wood).to_bits()
}

impl Clone for LiveGrid {
    fn clone(&self) -> Self {
        LiveGrid::default()
    }
}

impl std::fmt::Debug for LiveGrid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "LiveGrid({} stands, {} rebuilds, {} patches ({} in place), {} columns re-laid)",
            self.stands.len(),
            self.rebuilds,
            self.patches,
            self.in_place,
            self.relaid
        )
    }
}

/// The share of the plane's columns over which a stage rebuilds instead of patching.
const REBUILD_SHARE: usize = 4;
/// The fewest stands one job reads discs for.
const STANDS_PER_JOB: usize = 512;
/// The fewest ground entries one job compares.
const GROUND_PER_JOB: usize = 4096;

/// One stand's discs and the record of it, read through the view's own stand (so its
/// cached crown is used).
fn read_stand(fv: &FloraView<'_>, si: usize, buf: &mut Vec<cubarium_voxel_flora::StandLayer>, discs: &mut Vec<LayerDisc>) -> Laid {
    let stand = &fv.stands[si];
    buf.clear();
    fv.profile_layers_into(stand, buf);
    let from = discs.len() as u32;
    let mut span = 0;
    for (li, layer) in buf.iter().enumerate() {
        let d = LayerDisc::of(stand.site, layer, si, li);
        span = span.max(d.span);
        discs.push(d);
    }
    Laid {
        key: (stand.site, stand.place),
        species: stand.species,
        wood: stand.wood.to_bits(),
        stock: stand.layer_stock.map(f64::to_bits),
        discs: DiscRun { start: from, end: discs.len() as u32 },
        span,
    }
}

/// Whether two disc lists of one stand cover the same cells with the same classes: the
/// same rows, and the same integer disc (`dx² + dz² ≤ r²` over integers is `≤ ⌊r²⌋`).
fn same_discs(a: &[LayerDisc], b: &[LayerDisc]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(p, q)| {
            p.rows == q.rows && p.code == q.code && p.r2.floor() == q.r2.floor() && p.x == q.x && p.z == q.z
        })
}

/// One chunk of the stand comparison: the new records and discs of `fv.stands[new]`, and
/// the boxes `(x, z, span)` whose columns moved, against the old records `old`.
struct DiffPart {
    laid: Vec<Laid>,
    discs: Vec<LayerDisc>,
    boxes: Vec<(i64, i64, i64)>,
}

fn diff_chunk(fv: &FloraView<'_>, new: Range<usize>, old: &[Laid], old_discs: &[LayerDisc]) -> DiffPart {
    let mut part = DiffPart {
        laid: Vec::with_capacity(new.len()),
        discs: Vec::new(),
        boxes: Vec::new(),
    };
    let mut buf = Vec::new();
    let mut k = 0;
    let mut _changed = 0;
    let box_of = |l: &Laid| (i64::from(l.key.0.x), i64::from(l.key.0.z), l.span);
    for si in new {
        let stand = &fv.stands[si];
        let key = (stand.site, stand.place);
        while k < old.len() && old[k].key < key {
            part.boxes.push(box_of(&old[k]));
            _changed += 1;
            k += 1;
        }
        let same = k < old.len() && old[k].key == key && old[k].species == stand.species;
        if !same {
            _changed += 1;
            if k < old.len() && old[k].key == key {
                part.boxes.push(box_of(&old[k]));
                k += 1;
            }
            let laid = read_stand(fv, si, &mut buf, &mut part.discs);
            part.boxes.push(box_of(&laid));
            part.laid.push(laid);
            continue;
        }
        let was = &old[k];
        k += 1;
        let wood = stand.wood.to_bits();
        let stock = stand.layer_stock.map(f64::to_bits);
        let was_discs = &old_discs[was.discs.start as usize..was.discs.end as usize];
        if was.wood == wood && was.stock == stock {
            let from = part.discs.len() as u32;
            part.discs.extend(was_discs.iter().map(|d| LayerDisc { stand: si as u32, ..*d }));
            part.laid.push(Laid {
                discs: DiscRun { start: from, end: part.discs.len() as u32 },
                ..was.clone()
            });
            continue;
        }
        _changed += 1;
        let laid = read_stand(fv, si, &mut buf, &mut part.discs);
        let now = &part.discs[laid.discs.start as usize..laid.discs.end as usize];
        if !same_discs(was_discs, now) {
            part.boxes.push(box_of(was));
            part.boxes.push(box_of(&laid));
        }
        part.laid.push(laid);
    }
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add(cubarium_voxel::profile::Count::GridStandChanged, _changed + (old.len() - k) as u64);
    part.boxes.extend(old[k..].iter().map(box_of));
    part
}

impl LiveGrid {
    /// Bring the grid up to the world, the plant layer and the bodies as they stand, with
    /// the body flavours a stage will read (`flat`, `volume`) laid and the others cleared:
    /// a [`LiveView`] of a flavour not laid by the last refresh reads no bodies.
    pub(crate) fn refresh(
        &mut self,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        fauna: &crate::FaunaView<'_>,
        threads: usize,
        (flat, volume): (bool, bool),
    ) {
        let c = view.config;
        let density = fauna.config.cue.pool_bulk_density;
        // The grid lays stands, ground pools and bodies and reads no terrain (`lay_disc_in`,
        // `Band::lay_pool_runs`, `build_occupancy_as` alike), so a terrain edit dirties none
        // of it (TERRAIN-EDITS): it is keyed on the world, not its terrain version. What an
        // edit does to the plants (a stand pruned, a pool moved) reaches it as the stand and
        // ground changes it already patches.
        #[cfg(feature = "profile")]
        let before_arm = if cubarium_voxel::profile::record_off() { view.terrain_version } else { 0 };
        #[cfg(not(feature = "profile"))]
        let before_arm = 0u64;
        let shape = (
            view.terrain_cache_key().map_or(u64::MAX, |k| k.0) ^ before_arm.rotate_left(32),
            c.width,
            c.height,
            c.depth,
            // The topology (WRAP-CORE): a ring's grid is never patched onto a torus.
            c.topology.wraps_z(),
            c.voxel_m.to_bits(),
            density.to_bits(),
        );
        #[cfg(feature = "profile")]
        let mut tm = cubarium_voxel::profile::start(cubarium_voxel::profile::Phase::FaunaWindowRead);
        let plant_clock = fauna.config.maps.plant_clock;
        if !self.built || self.shape != shape || !self.patch(view, fv, density, threads, plant_clock) {
            #[cfg(feature = "profile")]
            let _reader_timer = (self.built && self.shape.0 != shape.0).then(|| {
                let mut t = cubarium_voxel::profile::reader_timer(cubarium_voxel::profile::Reader::LiveGrid);
                t.whole();
                t
            });
            self.rebuild(view, fv, density, threads);
            self.shape = shape;
            self.built = true;
            self.rebuilds += 1;
        } else {
            self.patches += 1;
            // FAUNA-MAPS-2 oracle `grid_patch`: the patched stand classes and pools, to the
            // byte, against a grid rebuilt from nothing (the bodies are laid after this).
            if crate::maps::clock_oracle_on() {
                let mut whole = LiveGrid::default();
                whole.rebuild(view, fv, density, threads);
                let env = ENV_MASK | POOL_BIT;
                let same = whole.cells.len() == self.cells.len()
                    && whole.cells.iter().zip(&self.cells).all(|(a, b)| a & env == b & env)
                    && whole.pools.same(&self.pools);
                crate::maps::clock_book(crate::maps::ClockOracle::GridPatch, same);
                if self.ground_by_list {
                    crate::maps::clock_book(crate::maps::ClockOracle::GroundListed, same);
                }
            }
        }
        #[cfg(feature = "profile")]
        tm.next(cubarium_voxel::profile::Phase::FaunaWindowLay);
        for (flavour, wanted) in [(Flavour::Flat, flat), (Flavour::Volume, volume)] {
            if wanted {
                self.lay_bodies(view, fauna, flavour);
            } else {
                self.clear_bodies(view.config, flavour);
            }
        }
    }

    /// What the stage reads, in one flavour.
    pub(crate) fn view<'a>(&'a self, view: &VoxelView<'_>, flavour: Flavour) -> LiveView<'a> {
        let c = view.config;
        LiveView {
            grid: self,
            flavour,
            width: c.width,
            depth: c.depth,
            wrap_z: c.topology.wraps_z(),
            voxel_m: c.voxel_m,
        }
    }

    /// Read every stand's discs and lay everything but the bodies from scratch.
    fn rebuild(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, density: f64, threads: usize) {
        let c = view.config;
        let plane = c.width as usize * c.depth as usize;
        // The stands' discs, in chunks across the pool.
        let ranges = crate::par::ranges(fv.stands.len(), threads, STANDS_PER_JOB);
        let jobs: Vec<crate::par::Job<'_, DiffPart>> = ranges
            .into_iter()
            .map(|r| -> crate::par::Job<'_, DiffPart> {
                Box::new(move || {
                    let mut part = DiffPart { laid: Vec::with_capacity(r.len()), discs: Vec::new(), boxes: Vec::new() };
                    let mut buf = Vec::new();
                    for si in r {
                        let laid = read_stand(fv, si, &mut buf, &mut part.discs);
                        part.laid.push(laid);
                    }
                    part
                })
            })
            .collect();
        self.stands = Rows::new(c.width as usize);
        self.discs.clear();
        self.free_discs.clear();
        for part in crate::par::run(threads, jobs) {
            self.append(part);
        }
        self.pools = PoolIndex::build(view, fv.ground, density);
        self.touch = Some((fv.touch_cursor(), fv.ground.as_ptr() as usize));
        self.flat.reset();
        self.volume.reset();
        self.mask.clear();
        self.mask.resize(plane, false);
        // Lay in interleaved bands of cell layers, as the stage's grids always were.
        let bands = if cfg!(feature = "parallel") {
            threads.clamp(1, (c.height as usize).max(1))
        } else {
            1
        };
        let mut sorted = StandDiscs {
            parts: vec![(vec![Vec::new(); bands], vec![Vec::new(); bands])],
        };
        for d in &self.discs {
            let lists = if d.code == ENV_TRUNK { &mut sorted.parts[0].1 } else { &mut sorted.parts[0].0 };
            bands_of(d.rows.0, d.rows.1, c.height, bands, |b| lists[b].push(*d));
        }
        let mut cells = std::mem::take(&mut self.cells);
        cells.resize(c.cells(), 0);
        let shows = field_shows(fv);
        self.field = fv.field.cursor();
        self.field_laid = shows.iter().map(|sh| (sh.site, *sh)).collect();
        {
            let (sorted, pools, shows) = (&sorted, &self.pools, &shows);
            let jobs: Vec<crate::par::Job<'_, ()>> = Band::interleaved(&mut cells, view, bands)
                .into_iter()
                .map(|mut band| -> crate::par::Job<'_, ()> {
                    Box::new(move || {
                        for row in band.rows.iter_mut().flatten() {
                            row.fill(0);
                        }
                        band.lay_stands(view, sorted, None, |_, _, _| {});
                        band.lay_field(view, shows, None);
                        band.lay_pool_runs(view, pools);
                    })
                })
                .collect();
            crate::par::run(threads, jobs);
        }
        self.cells = cells;
    }

    fn append(&mut self, part: DiffPart) {
        let base = self.discs.len() as u32;
        self.discs.extend(part.discs);
        for mut l in part.laid {
            l.discs = DiscRun { start: l.discs.start + base, end: l.discs.end + base };
            self.stands.push(l.key.0.x, l);
        }
    }

    /// Patch the grid from what moved since the last stage; `false` when it must be rebuilt
    /// instead (left as it was).
    fn patch(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, density: f64, threads: usize, plant_clock: bool) -> bool {
        let c = view.config;
        let width = i64::from(c.width);
        let wrap = c.wrap();
        let plane = c.width as usize * c.depth as usize;
        // FAUNA-MAPS M2: between plant steps only consumers' takes and deposits move the layer,
        // and its change list names every entry they touched; what it does not name is, to the
        // bit, what the grid last read. A plant step, a command, a terrain edit or any change
        // the list cannot name begins it afresh, and the grid compares everything, as before.
        // PLANT-SPREAD C: a spread plant step's splices are in the list too; its ground moves
        // are not when it may have moved the ground anywhere (`ground_all`, a pruned entry):
        // the ground is then compared whole. GRID-BY-LIST: a ground list at another address
        // is read from the list when a spread step closed an epoch since: the step re-lays the
        // layer's list when an entry arrives (`ensure_slots`) and lists every site it moved or
        // added, as the stands' own runs are trusted across it. Between steps a list at another
        // address (a view built by hand) is still compared whole.
        let same_ground = self.touch.is_some_and(|t| t.1 == fv.ground.as_ptr() as usize);
        let touched = if plant_clock {
            self.touch.and_then(|t| fv.touched_since(t.0)).filter(|t| same_ground || t.splices.is_some())
        } else {
            None
        };
        let ground_listed = touched.as_ref().is_some_and(|t| !t.ground_all);
        self.ground_by_list = false;
        // The stands: only the listed ones (after the splices' runs); else in place when the
        // list kept its shape (the usual stage: bites and a plant step's growth), else
        // re-recorded whole. Either way the records are the new ones from here, and a `false`
        // below rebuilds them all again.
        // The splices' boxes are kept whatever follows: the records already describe the
        // list after them, so a fallback below compares against those.
        let mut spliced: Vec<(i64, i64, i64)> = Vec::new();
        cubarium_voxel::voxel_seq!(spots, "grid.diff_stands");
        let listed = touched.as_ref().and_then(|t| {
            if let Some(sp) = &t.splices {
                spliced = self.diff_spliced(fv, sp)?;
            }
            self.diff_touched(fv, &t.stands)
        });
        let by_list = listed.is_some();
        let mut boxes = match listed {
            Some(boxes) => {
                self.touched += 1;
                boxes
            }
            // GRID-BY-LIST: a spot whose calls count the stages that compared every stand.
            None => cubarium_voxel::voxel_spot!("grid.whole_stands", {
                match self.diff_in_place(fv, threads) {
                    Some(boxes) => {
                        self.in_place += 1;
                        boxes
                    }
                    None => self.diff_general(fv, threads),
                }
            }),
        };
        boxes.append(&mut spliced);
        cubarium_voxel::voxel_seq_next!(spots, "grid.mark_dirty");
        // The dirty columns.
        self.mask.resize(plane, false);
        let mut dirty: Vec<usize> = Vec::new();
        let mark = |mask: &mut Vec<bool>, col: usize, dirty: &mut Vec<usize>| {
            if !mask[col] {
                mask[col] = true;
                dirty.push(col);
            }
        };
        // A box's rows: wrapped on a torus (once each, however wide), cut at a ring's walls.
        let rows = |z: i64, span: i64| wrap.z_interval(z - span, z + span).into_iter().flat_map(|s| s.iter());
        for &(x, z, span) in &boxes {
            let (x0, xn) = if 2 * span + 1 >= width { (0, width) } else { (x - span, 2 * span + 1) };
            for zz in rows(z, span) {
                for xx in x0..x0 + xn {
                    mark(&mut self.mask, zz as usize * width as usize + xx.rem_euclid(width) as usize, &mut dirty);
                }
            }
        }
        // The field cells whose showing changed since the last lay: every column their disc
        // covered before or covers now (GROUNDCOVER-PARITY: a cell shows over its disc). The
        // log lists every cell whose showing may have changed, and more (a write that moved
        // what the tufts draw and not the showing); GC-FAUNA: a listed cell whose showing is
        // the one the grid laid over its whole disc changes no byte of it and dirties nothing.
        // A log that no longer reaches back rebuilds.
        let Some(changed) = fv.field.changes_since(self.field) else {
            for &col in &dirty {
                self.mask[col] = false;
            }
            return false;
        };
        let (mut listed_n, mut moved_n) = (0u64, 0u64);
        for site in changed {
            listed_n += 1;
            let now = fv.field.cell_at(*site).and_then(|cell| cubarium_voxel_flora::GroundCover::shown_of(fv.config, cell));
            let was = match now {
                Some(n) => self.field_laid.insert(*site, n),
                None => self.field_laid.remove(site),
            };
            if was == now {
                continue;
            }
            moved_n += 1;
            if site.x < c.width && site.z < c.depth {
                // The columns whose bytes its change can move: where only its disc moved (the
                // same rows, the same class), the columns one disc covers and the other does
                // not — on those both cover, it lays the same class on the same rows in the same
                // place in the lay order — else every column of either disc.
                let laid = |sh: Option<cubarium_voxel_flora::Shown>| {
                    sh.map(|sh| field_disc(&sh)).filter(|d| d.rows.0.max(1) <= d.rows.1.min(i64::from(c.height) - 1))
                };
                let (a, b) = (laid(was), laid(now));
                let (mut ca, mut cb) = (Vec::new(), Vec::new());
                if let Some(d) = &a {
                    disc_columns(c, d, &mut ca);
                }
                if let Some(d) = &b {
                    disc_columns(c, d, &mut cb);
                }
                let only_disc = matches!((&a, &b), (Some(a), Some(b))
                    if (a.rows.0.max(1), a.rows.1.min(i64::from(c.height) - 1)) == (b.rows.0.max(1), b.rows.1.min(i64::from(c.height) - 1))
                        && a.code == b.code);
                self.field_disc_only += u64::from(only_disc);
                for &col in &ca {
                    if !(only_disc && cb.binary_search(&col).is_ok()) {
                        mark(&mut self.mask, col, &mut dirty);
                    }
                }
                for &col in &cb {
                    if !(only_disc && ca.binary_search(&col).is_ok()) {
                        mark(&mut self.mask, col, &mut dirty);
                    }
                }
            }
        }
        self.field_listed += listed_n;
        self.field_moved += moved_n;
        #[cfg(feature = "profile")]
        {
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::GridFieldListed, listed_n);
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::GridFieldMoved, moved_n);
        }
        let env_dirty = dirty.len();
        let clear_mask = |mask: &mut Vec<bool>, dirty: &[usize]| {
            for &col in dirty {
                mask[col] = false;
            }
        };
        if env_dirty * REBUILD_SHARE > plane {
            clear_mask(&mut self.mask, &dirty);
            return false;
        }
        // Who reaches the dirty columns, ascending: the plant layer's reach index.
        // Marked in a bit per stand and read back in order: a growing plant step dirties
        // thousands of columns, each listing the same few dozen stands.
        cubarium_voxel::voxel_seq_next!(spots, "grid.stands_near");
        self.near_words.resize(fv.stands.len().div_ceil(64), 0);
        let marks = &mut self.near_words;
        let mut words = Vec::new();
        for &col in &dirty {
            let (x, z) = ((col % width as usize) as i64, (col / width as usize) as u32);
            match fv.stands_near(x, z, c.width, c.depth) {
                Some(s) => {
                    for si in s {
                        let w = si as usize / 64;
                        if marks[w] == 0 { words.push(w); }
                        marks[w] |= 1 << (si % 64);
                    }
                }
                None => {
                    for w in words { marks[w] = 0; }
                    clear_mask(&mut self.mask, &dirty);
                    return false;
                }
            }
        }
        let mut near: Vec<u32> = Vec::new();
        words.sort_unstable();
        for w in words {
            let mut bits = std::mem::take(&mut marks[w]);
            while bits != 0 {
                near.push((w * 64) as u32 + bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
        // Ground: the pools' tops in place while no pool's cells moved (only the listed
        // entries when the stands were), else the runs re-indexed and the columns whose runs
        // moved re-laid.
        cubarium_voxel::voxel_seq_next!(spots, "grid.ground");
        let in_place = match touched.as_ref().filter(|_| by_list && ground_listed) {
            Some(t) => match self.ground_list_changes(view, fv, density, t.ground, t.splices.is_some()) {
                Some(moved) => {
                    for col in moved {
                        mark(&mut self.mask, col, &mut dirty);
                    }
                    self.ground_by_list = true;
                    true
                }
                None => false,
            },
            // PLANT-SPREAD D: a pool whose cells moved, came or went no longer sends the
            // whole ground to a rebuild while the list kept its sites: its run is patched and
            // its column re-laid.
            // GRID-BY-LIST: a spot whose calls count the stages that compared every ground
            // entry (and, under it, `grid.ground_reindexed` those that also re-indexed it).
            None => match cubarium_voxel::voxel_spot!("grid.whole_ground", { self.ground_in_place(view, fv, density, threads) }) {
                Some(moved) => {
                    for col in moved {
                        mark(&mut self.mask, col, &mut dirty);
                    }
                    true
                }
                None => false,
            },
        };
        if !in_place {
            #[cfg(feature = "profile")]
            let _reindexed = cubarium_voxel::profile::spot::start("grid.ground_reindexed");
            let pools = PoolIndex::build(view, fv.ground, density);
            for col in 0..plane {
                let cells = |r: &PoolRun| (r.0, r.1);
                if !self.pools.column(col).iter().map(cells).eq(pools.column(col).iter().map(cells)) {
                    mark(&mut self.mask, col, &mut dirty);
                }
            }
            self.pools = pools;
        }
        self.field = fv.field.cursor();
        self.touch = Some((fv.touch_cursor(), fv.ground.as_ptr() as usize));
        if dirty.is_empty() {
            return true;
        }
        self.relaid += dirty.len() as u64;
        cubarium_voxel::voxel_seq_next!(spots, "grid.relay");
        #[cfg(feature = "profile")]
        {
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::GridColumnsRelaid, dirty.len() as u64);
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::GridStandsRelaid, near.len() as u64);
        }
        // Re-lay the stand classes over the stand-dirty columns, then every dirty column's
        // pools.
        let height = c.height as usize;
        for &col in &dirty[..env_dirty] {
            for y in 0..height {
                self.cells[y * plane + col] &= !(ENV_MASK | POOL_BIT);
            }
        }
        for foliage_pass in [true, false] {
            for &si in &near {
                let l = &self.stands[si as usize];
                for d in &self.discs[l.discs.start as usize..l.discs.end as usize] {
                    if (d.code != ENV_TRUNK) == foliage_pass {
                        lay_disc_in(c, d, &self.mask, &mut self.cells);
                    }
                }
            }
        }
        // Then the field cells whose discs may cover those columns, after every stand and in
        // field order as in the whole build, each laid over the masked columns only.
        if !fv.field.is_empty() && env_dirty > 0 {
            let cols: Vec<(i64, u32)> = dirty[..env_dirty]
                .iter()
                .map(|&col| ((col % width as usize) as i64, (col / width as usize) as u32))
                .collect();
            // GC-FAUNA: a cell none of whose box of the field's widest reach holds a dirty column
            // lays nothing here (its disc lies inside that box): its showing is not read.
            let reach = cubarium_voxel_flora::field_reach_span(fv.config);
            let wrap = c.wrap();
            let mask = &self.mask;
            let reaches_dirty = |cell: &cubarium_voxel_flora::FieldCell| {
                let (x, z) = (i64::from(cell.site.x), i64::from(cell.site.z));
                let xs = wrap.x_interval(x - reach, x + reach);
                wrap.z_interval(z - reach, z + reach).is_some_and(|zs| {
                    zs.iter().any(|zz| xs.iter().any(|xx| mask[zz as usize * width as usize + xx as usize]))
                })
            };
            let mut near: Vec<&cubarium_voxel_flora::FieldCell> = Vec::new();
            // The world's own wrap: on a torus a cell across the `z` seam lays over these
            // columns too (the disc wraps; a walk that did not missed it once the dirty
            // columns stopped being whole boxes round every listed cell).
            crate::body::each_field_cell_near_in(fv, wrap, &cols, |cell, _| {
                if reaches_dirty(cell) {
                    near.push(cell);
                }
                true
            });
            near.sort_unstable_by_key(|cell| cell.site);
            near.dedup_by_key(|cell| cell.site);
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::add(cubarium_voxel::profile::Count::GridFieldRelaid, near.len() as u64);
            for cell in near {
                if let Some(sh) = cubarium_voxel_flora::GroundCover::shown_of(fv.config, cell) {
                    lay_disc_in(c, &field_disc(&sh), &self.mask, &mut self.cells);
                }
            }
        }
        for &col in &dirty {
            for y in 0..height {
                self.cells[y * plane + col] &= !POOL_BIT;
            }
            for &(from, to, _) in self.pools.column(col) {
                for y in from..to {
                    let b = &mut self.cells[y as usize * plane + col];
                    if *b & (ENV_MASK | POOL_BIT) == 0 {
                        *b |= POOL_BIT;
                    }
                }
            }
        }
        clear_mask(&mut self.mask, &dirty);
        true
    }

    /// The stands compared in place, when the list kept its length and every position
    /// its stand (site, face layer, species): each stand whose wood or stocks moved is
    /// read again, and its record and discs overwritten where they lie. The boxes whose
    /// columns moved, or `None` — nothing touched — when the list changed shape or a
    /// stand's disc count did.
    fn diff_in_place(&mut self, fv: &FloraView<'_>, threads: usize) -> Option<Vec<(i64, i64, i64)>> {
        let n = fv.stands.len();
        if n != self.stands.len() || n == 0 {
            return None;
        }
        type Changed = Option<Vec<(usize, Laid, Vec<LayerDisc>)>>;
        let parts: Vec<Changed> = {
            let old = &self.stands;
            let jobs: Vec<crate::par::Job<'_, Changed>> = crate::par::ranges(n, threads, STANDS_PER_JOB * 4)
                .into_iter()
                .map(|r| -> crate::par::Job<'_, Changed> {
                    Box::new(move || {
                        let mut changed = Vec::new();
                        let mut buf = Vec::new();
                        let records = old.from_rank(r.start);
                        for (si, (_, record)) in r.zip(records) {
                            if let Some(c) = restand(fv, si, record, &mut buf)? {
                                changed.push(c);
                            }
                        }
                        Some(changed)
                    })
                })
                .collect();
            crate::par::run(threads, jobs)
        };
        // Nothing is written until every chunk said yes: a record must always describe
        // what the grid holds.
        if parts.iter().any(Option::is_none) {
            return None;
        }
        Some(self.commit_changed(parts.into_iter().flatten().flatten()))
    }

    /// FAUNA-MAPS M2: [`LiveGrid::diff_in_place`] over the stands `listed` (the plant layer's
    /// change list since the grid last read it: possibly repeated, in any order) instead of
    /// every stand. Every stand it does not list is, to the bit, the one the grid recorded, so
    /// the boxes are the whole comparison's. `None`, nothing touched, as there.
    fn diff_touched(&mut self, fv: &FloraView<'_>, listed: &[u32]) -> Option<Vec<(i64, i64, i64)>> {
        let n = fv.stands.len();
        if n != self.stands.len() {
            return None;
        }
        let mut order: Vec<u32> = listed.to_vec();
        order.sort_unstable();
        order.dedup();
        let mut changed = Vec::new();
        let mut buf = Vec::new();
        for si in order {
            let si = si as usize;
            if si >= n {
                return None;
            }
            if let Some(c) = restand(fv, si, &self.stands[si], &mut buf)? {
                changed.push(c);
            }
        }
        Some(self.commit_changed(changed))
    }

    /// Compare only the replacement runs. Slabs beyond them keep their records and disc
    /// spans, and new discs reuse vacated spans of the same length.
    fn diff_spliced(&mut self, fv: &FloraView<'_>, splices: &cubarium_voxel_flora::Splices) -> Option<Vec<(i64, i64, i64)>> {
        if self.stands.len() != splices.from_len as usize || fv.stands.len() != splices.to_len as usize {
            return None;
        }
        let mut boxes = Vec::new();
        for sp in splices.list() {
            let at = sp.new as usize;
            let old = self.stands.copy_range(at..at + sp.old_len as usize);
            let mut part = diff_chunk(fv, sp.new_range(), &old, &self.discs);
            boxes.append(&mut part.boxes);
            for l in old {
                let n = l.discs.len();
                if n > 0 {
                    if self.free_discs.len() <= n { self.free_discs.resize_with(n + 1, Vec::new); }
                    self.free_discs[n].push(l.discs);
                }
            }
            for l in &mut part.laid {
                let src = &part.discs[l.discs.start as usize..l.discs.end as usize];
                let dst = self.free_discs.get_mut(src.len()).and_then(Vec::pop);
                l.discs = if let Some(run) = dst {
                    self.discs[run.start as usize..run.end as usize].copy_from_slice(src);
                    run
                } else {
                    let start = self.discs.len() as u32;
                    self.discs.extend_from_slice(src);
                    DiscRun { start, end: self.discs.len() as u32 }
                };
            }
            let _shifted = self.stands.replace(at, sp.old_len as usize, &part.laid, |l| l.key.0.x);
            #[cfg(feature = "profile")]
            {
                use cubarium_voxel::profile::{add, Count};
                add(Count::GridStandShift, _shifted as u64);
                add(Count::GridStandRows, u64::from(sp.new_len));
            }
        }
        Some(boxes)
    }

    /// Overwrite the changed stands' records and discs where they lie; the boxes whose columns
    /// moved.
    fn commit_changed(&mut self, changed: impl IntoIterator<Item = (usize, Laid, Vec<LayerDisc>)>) -> Vec<(i64, i64, i64)> {
        let box_of = |l: &Laid| (i64::from(l.key.0.x), i64::from(l.key.0.z), l.span);
        let mut boxes = Vec::new();
        for (si, mut laid, discs) in changed {
            let was = &self.stands[si];
            let slot = was.discs.start as usize..was.discs.end as usize;
            if !same_discs(&self.discs[slot.clone()], &discs) {
                boxes.push(box_of(was));
                boxes.push(box_of(&laid));
            }
            self.discs[slot].copy_from_slice(&discs);
            laid.discs = was.discs;
            self.stands[si] = laid;
        }
        boxes
    }

    /// The stands re-recorded whole against the old records, chunk by chunk across the
    /// pool (each chunk of the new stands against the old records whose keys fall in its
    /// range); the boxes whose columns moved.
    fn diff_general(&mut self, fv: &FloraView<'_>, threads: usize) -> Vec<(i64, i64, i64)> {
        let box_of = |l: &Laid| (i64::from(l.key.0.x), i64::from(l.key.0.z), l.span);
        let old: Vec<_> = self.stands.iter().copied().collect();
        if fv.stands.is_empty() {
            let boxes = old.iter().map(box_of).collect();
            self.stands = Rows::new(self.stands.width());
            self.discs.clear();
            self.free_discs.clear();
            return boxes;
        }
        let ranges = crate::par::ranges(fv.stands.len(), threads, STANDS_PER_JOB * 4);
        let starts: Vec<usize> = ranges
            .iter()
            .map(|r| {
                if r.start == 0 {
                    return 0;
                }
                let s = &fv.stands[r.start];
                let key = (s.site, s.place);
                old.partition_point(|l| l.key < key)
            })
            .chain(std::iter::once(self.stands.len()))
            .collect();
        let parts = {
            let (old, old_discs) = (&old, &self.discs);
            let jobs: Vec<crate::par::Job<'_, DiffPart>> = ranges
                .into_iter()
                .enumerate()
                .map(|(j, r)| -> crate::par::Job<'_, DiffPart> {
                    let mine = &old[starts[j]..starts[j + 1]];
                    Box::new(move || diff_chunk(fv, r, mine, old_discs))
                })
                .collect();
            crate::par::run(threads, jobs)
        };
        self.stands = Rows::new(self.stands.width());
        self.discs.clear();
        self.free_discs.clear();
        let mut boxes = Vec::new();
        for mut part in parts {
            boxes.append(&mut part.boxes);
            self.append(part);
        }
        boxes
    }

    /// FAUNA-MAPS M2: [`LiveGrid::ground_in_place`] over the ground entries on the sites
    /// `listed` (the change list's) instead of every entry. A deposit on a face with no entry
    /// gives the layer a new one, and the list names its site: a new entry is merged into the
    /// keys where it sorts. PLANT-SPREAD F: a spread plant step lists every entry it moved
    /// (its slice's, and what it wrote elsewhere), so this is its patch too: like the whole
    /// comparison, a pool whose cells moved, came or went is patched and its column re-laid
    /// (the columns returned). `None`, nothing touched, when an entry went or the layer holds
    /// an entry the list does not name; the caller then re-indexes the runs.
    #[cfg(test)]
    fn ground_touched(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, density: f64, listed: &[Site]) -> Option<Vec<usize>> {
        self.ground_list_changes(view, fv, density, listed, false)
    }

    fn ground_list_changes(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, density: f64, listed: &[Site], allow_removal: bool) -> Option<Vec<usize>> {
        let c = view.config;
        let keys = &self.pools.keys;
        let mut sites = listed.to_vec();
        sites.sort();
        sites.dedup();
        let mut arrivals = 0;
        let mut departures = Vec::new();
        let mut moves = Vec::new();
        for sites in sites.chunk_by(|a, b| keys.slab(a.x) == keys.slab(b.x)) {
            let (base, rows) = keys.slab_rows(keys.slab(sites[0].x));
            let mut offset = 0;
            let earlier_arrivals = arrivals;
            for &site in sites {
                // The sites ascend. Gallop only over keys between consecutive sites in
                // the same slab; neither a tree search nor a wide ground search per site.
                let rest = &rows[offset..];
                let mut hi = 1;
                while hi < rest.len() && rest[hi].0 < site { hi *= 2; }
                offset += rest[..rest.len().min(hi + 1)].partition_point(|k| k.0 < site);
                let j = (base + offset + arrivals).checked_sub(departures.len())?;
                if j > fv.ground.len() || (j > 0 && fv.ground[j - 1].site >= site)
                    || fv.ground.get(j).is_some_and(|g| g.site < site) {
                    return None;
                }
                let was = rows.get(offset).filter(|k| k.0 == site).map(|k| k.1);
                let Some(g) = fv.ground.get(j).filter(|g| g.site == site) else {
                    if was.is_some() {
                        if !allow_removal { return None; }
                        departures.push(site);
                    }
                    continue;
                };
                let organic = ground_organic(g);
                if was != Some(organic) {
                    moves.push((offset + (arrivals - earlier_arrivals), site, organic, was.is_none(), pool_run(c, g, density)));
                }
                arrivals += usize::from(was.is_none());
            }
        }
        if keys.len() + arrivals != fv.ground.len() + departures.len() { return None; }
        // Validate the full list first. The insertion offsets above still count
        // departing rows, so apply the insertions before removing those rows.
        let mut moved = self.apply_ground_moves(moves);
        for site in departures {
            let keys = &mut self.pools.keys;
            let rank = keys.rank(site.x, |k| k.0 < site);
            keys.replace(rank, 1, &[], |k| k.0.x);
            if self.pools.set_run(site, None) {
                moved.push(site.z as usize * self.pools.width + site.x as usize);
            }
        }
        Some(moved)
    }

    fn apply_ground_moves(&mut self, moves: Vec<(usize, Site, u64, bool, Option<PoolRun>)>) -> Vec<usize> {
        let mut moved = Vec::new();
        for (offset, site, organic, came, run) in moves {
            self.pools.keys.set_local(site.x, offset, (site, organic), came);
            if self.pools.set_run(site, run) {
                moved.push(site.z as usize * self.pools.width + site.x as usize);
            }
        }
        moved
    }

    /// The ground compared in place: `None`, nothing touched, when it did not keep its sites;
    /// else every entry's organic key and pool brought up where they lie, and the columns
    /// whose pool cells moved, came or went (PLANT-SPREAD D: those used to send the whole
    /// ground to a rebuild). The pools are then what [`PoolIndex::build`] gives.
    /// Compared in chunks across the pool: the ground is long and its entries wide.
    fn ground_in_place(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, density: f64, threads: usize) -> Option<Vec<usize>> {
        let n = fv.ground.len();
        if n == 0 { return (self.pools.keys.len() == 0).then(Vec::new); }
        if n != self.pools.keys.len() {
            return None;
        }
        let c = view.config;
        /// `(entry, its organic bits, its pool's run now)`, or `None` for a moved list.
        type Moves = Option<Vec<(usize, Site, u64, bool, Option<PoolRun>)>>;
        let parts: Vec<Moves> = {
            let keys = &self.pools.keys;
            let jobs: Vec<crate::par::Job<'_, Moves>> = crate::par::ranges(n, threads, GROUND_PER_JOB)
                .into_iter()
                .map(|r| -> crate::par::Job<'_, Moves> {
                    Box::new(move || {
                        let mut moves = Vec::new();
                        let records = keys.from_rank(r.start);
                        for (g, (offset, key)) in fv.ground[r].iter().zip(records) {
                            if key.0 != g.site {
                                return None;
                            }
                            let organic = ground_organic(g);
                            if key.1 != organic {
                                moves.push((offset, g.site, organic, false, pool_run(c, g, density)));
                            }
                        }
                        Some(moves)
                    })
                })
                .collect();
            crate::par::run(threads, jobs)
        };
        if parts.iter().any(Option::is_none) {
            return None;
        }
        let moves = parts.into_iter().flatten().flatten().collect();
        Some(self.apply_ground_moves(moves))
    }

    /// Clear one flavour's bodies.
    fn clear_bodies(&mut self, c: &cubarium_voxel::Config, flavour: Flavour) {
        let bits = flavour.bits();
        let bodies = match flavour {
            Flavour::Flat => &mut self.flat,
            Flavour::Volume => &mut self.volume,
        };
        let slabs = std::mem::take(&mut bodies.slabs);
        for slab in &slabs {
            bodies.apply(&mut self.cells, c, slab, false, bits);
        }
    }

    /// Bring one flavour's bodies up to the animals, as [`Band::lay_bodies`] lays them
    /// over a whole grid: a body whose slab is the one laid stays, and only the others
    /// are taken away and laid again.
    fn lay_bodies(&mut self, view: &VoxelView<'_>, fauna: &crate::FaunaView<'_>, flavour: Flavour) {
        let c = view.config;
        let v = c.voxel_m;
        let bits = flavour.bits();
        let bodies = match flavour {
            Flavour::Flat => &mut self.flat,
            Flavour::Volume => &mut self.volume,
        };
        let mut next = std::mem::take(&mut bodies.next);
        next.clear();
        let height = i64::from(c.height);
        for a in fauna.animals {
            let Some((ax, az)) = a.pose.column(v, c.depth) else {
                continue;
            };
            let first = i64::from(a.sense_layer(v)) + 1;
            let geometry = if flavour == Flavour::Volume { crate::body_of(fauna.config, a) } else { None };
            let (radius, tall) = match geometry {
                Some(b) => (
                    b.footprint_radius(),
                    (b.height_m / v).ceil().max(1.0).min(f64::from(c.height)) as i64,
                ),
                None => (0.0, 1),
            };
            let (from, to) = (first, first + tall);
            if !(from..to).any(|y| y > 0 && y < height) {
                continue;
            }
            next.push(Slab {
                id: a.id,
                ax,
                az: i64::from(az),
                x_m: a.pose.x,
                z_m: a.pose.z,
                r2: radius * radius,
                span: (radius / v).ceil() as i64,
                from,
                to,
            });
        }
        // The animals are sorted by id; keep the walk and the lookup sound regardless.
        if !next.is_sorted_by_key(|s| s.id) {
            next.sort_by_key(|s| s.id);
        }
        let old = std::mem::take(&mut bodies.slabs);
        let (mut i, mut j) = (0, 0);
        while i < old.len() || j < next.len() {
            match (old.get(i), next.get(j)) {
                (Some(o), Some(n)) if o.id == n.id => {
                    if !o.same(n) {
                        bodies.shift(&mut self.cells, c, o, n, bits);
                    }
                    i += 1;
                    j += 1;
                }
                (Some(o), n) if n.is_none_or(|n| o.id < n.id) => {
                    bodies.apply(&mut self.cells, c, o, false, bits);
                    i += 1;
                }
                (_, Some(n)) => {
                    bodies.apply(&mut self.cells, c, n, true, bits);
                    j += 1;
                }
                (_, None) => unreachable!("the walk ends when both lists do"),
            }
        }
        bodies.slabs = next;
        bodies.next = old;
    }
}

/// Lay one disc's cells that fall in a masked column, keeping the first claim, as
/// [`super::for_each_disc_cell`] walks them.
/// The columns [`lay_disc_in`] visits for `d` (rows aside), sorted, each once.
fn disc_columns(c: &cubarium_voxel::Config, d: &LayerDisc, out: &mut Vec<usize>) {
    let (width, wrap) = (i64::from(c.width), c.wrap());
    for dz in -d.span..=d.span {
        let Some(z) = wrap.z(d.z + dz) else {
            continue;
        };
        for dx in -d.span..=d.span {
            if (dx * dx + dz * dz) as f64 > d.r2 {
                continue;
            }
            out.push((i64::from(z) * width + (d.x + dx).rem_euclid(width)) as usize);
        }
    }
    out.sort_unstable();
    out.dedup();
}

fn lay_disc_in(c: &cubarium_voxel::Config, d: &LayerDisc, mask: &[bool], cells: &mut [u8]) {
    let (width, depth) = (i64::from(c.width), i64::from(c.depth));
    let wrap = c.wrap();
    let plane = (width * depth) as usize;
    let (y0, y1) = (d.rows.0.max(1), d.rows.1.min(i64::from(c.height) - 1));
    if y0 > y1 {
        return;
    }
    for dz in -d.span..=d.span {
        let Some(z) = wrap.z(d.z + dz) else {
            continue;
        };
        for dx in -d.span..=d.span {
            if (dx * dx + dz * dz) as f64 > d.r2 {
                continue;
            }
            let col = (i64::from(z) * width + (d.x + dx).rem_euclid(width)) as usize;
            if !mask[col] {
                continue;
            }
            for y in y0..=y1 {
                let b = &mut cells[y as usize * plane + col];
                if *b & ENV_MASK == 0 {
                    *b |= d.code;
                }
            }
        }
    }
}

impl Band<'_> {
    /// [`Band::lay_pools`] from a [`PoolIndex`], column by column; within a column the runs
    /// are in ground order, and only an entry in a column reaches its cells, so this is
    /// the ground-order lay.
    fn lay_pool_runs(&mut self, view: &VoxelView<'_>, pools: &PoolIndex) {
        let c = view.config;
        let plane = self.plane;
        for col in 0..plane {
            for &(from, to, _) in pools.column(col) {
                for y in from..to {
                    if !self.owns[y as usize] {
                        continue;
                    }
                    let b = Band::byte(&mut self.rows, plane, y as usize * plane + col, y);
                    if *b & (ENV_MASK | POOL_BIT) == 0 {
                        *b |= POOL_BIT;
                    }
                }
            }
        }
        let _ = c;
    }
}

/// The live grid as one stage's occupancy reads it.
#[derive(Clone, Copy)]
pub(crate) struct LiveView<'a> {
    grid: &'a LiveGrid,
    flavour: Flavour,
    width: u32,
    depth: u32,
    /// WRAP-FAUNA: whether `z` wraps (a torus).
    wrap_z: bool,
    voxel_m: f64,
}

impl LiveView<'_> {
    #[inline]
    fn byte(&self, cell: usize) -> u8 {
        self.grid.cells.get(cell).copied().unwrap_or(0)
    }

    fn bodies(&self) -> &Bodies {
        match self.flavour {
            Flavour::Flat => &self.grid.flat,
            Flavour::Volume => &self.grid.volume,
        }
    }
}

impl Slab {
    /// Whether `(x, y, z)` (x wrapped, and z on a torus) is in this body's slab, by the lay's
    /// own test.
    fn contains(&self, x: i64, y: i64, z: i64, wrap: cubarium_voxel::Wrap, v: f64) -> bool {
        if y < self.from || y >= self.to {
            return false;
        }
        let dz = wrap.dz(self.az, z);
        if dz.abs() > self.span {
            return false;
        }
        let width = i64::from(wrap.width);
        let mut dx = (x - self.ax).rem_euclid(width);
        if dx > width / 2 {
            dx -= width;
        }
        if dx.abs() > self.span {
            return false;
        }
        if dx != 0 || dz != 0 {
            let cx = ((self.ax + dx) as f64 + 0.5) * v - self.x_m;
            let cz = ((self.az + dz) as f64 + 0.5) * v - self.z_m;
            if cx * cx + cz * cz > self.r2 {
                return false;
            }
        }
        true
    }
}

impl CellOccupancy for LiveView<'_> {
    #[inline]
    fn any(&self, cell: usize) -> bool {
        let (body, _) = self.flavour.bits();
        self.byte(cell) & (ENV_MASK | POOL_BIT | body) != 0
    }

    #[inline]
    fn other_body(&self, cell: usize, observer_id: u64) -> bool {
        let (body, multi) = self.flavour.bits();
        let b = self.byte(cell);
        if b & body == 0 {
            return false;
        }
        if b & multi != 0 {
            return true;
        }
        // One body here: another's, unless the cell is in the observer's own slab.
        let slabs = &self.bodies().slabs;
        let Ok(k) = slabs.binary_search_by_key(&observer_id, |s| s.id) else {
            return true;
        };
        let (w, d) = (self.width as usize, self.depth as usize);
        let (x, rest) = (cell % w, cell / w);
        let (z, y) = (rest % d, rest / d);
        let wrap = cubarium_voxel::Wrap { width: self.width, depth: self.depth, wrap_z: self.wrap_z };
        !slabs[k].contains(x as i64, y as i64, z as i64, wrap, self.voxel_m)
    }

    #[inline]
    fn environment(&self, cell: usize) -> Option<Fine> {
        match self.byte(cell) & ENV_MASK {
            0 => None,
            super::ENV_FOLIAGE => Some(Fine::FoliageCrown),
            super::ENV_STRIPPED => Some(Fine::StrippedCrown),
            _ => Some(Fine::Trunk),
        }
    }

    #[inline]
    fn pool_top(&self, cell: usize) -> Option<f64> {
        if self.byte(cell) & POOL_BIT == 0 {
            return None;
        }
        let plane = self.width as usize * self.depth as usize;
        let (col, y) = (cell % plane, (cell / plane) as u32);
        self.grid
            .pools
            .column(col)
            .iter()
            .find(|r| r.0 <= y && y < r.1)
            .map(|r| r.2)
    }
}

crate::memory::owner!(Bodies { vectors [slabs, next] maps [count] fields [] });
impl cubarium_voxel::memory::HeapBytes for PoolIndex {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        self.keys.heap_bytes(r, p);
        r.vec(p, &self.columns);
        for runs in self.columns.iter().filter(|runs| runs.spilled()) {
            let bytes = std::mem::size_of::<PoolRun>();
            r.record(p, runs.capacity() * bytes, runs.len() * bytes);
        }
    }
}
crate::memory::owner!(LiveGrid { vectors [cells, discs, mask, near_words] maps [field_laid] fields [stands, pools, flat, volume, free_discs] });
cubarium_voxel::heap_struct!(DiscRun {});


/// **WRAP-FAUNA: a body's slab and a crown's disc across the z seam** (plan §2.5, "spatial
/// grids"): on a torus they fill the rows across the seam as they fill the columns across the
/// x seam; on a ring they stop at the walls. Expectations from the geometry: a slab of span 2
/// on row 0 reaches rows `d - 2 ..= 2`, and a cell of row `d - 1` beside it is its own.
#[cfg(test)]
mod wrap_tests {
    use super::*;
    use cubarium_voxel::{Topology, fixture};

    fn slab(az: i64, x_m: f64, z_m: f64) -> Slab {
        Slab { id: 1, ax: 3, az, x_m, z_m, r2: 0.6 * 0.6, span: 2, from: 1, to: 3 }
    }

    #[test]
    fn a_slab_on_the_first_row_fills_the_rows_across_the_seam_on_a_torus_only() {
        let (w, h, d) = (12u32, 6u32, 10u32);
        for topology in [Topology::Torus, Topology::Ring] {
            let c = fixture::config(w, h, d, topology);
            let v = c.voxel_m;
            let s = slab(0, 3.5 * v, 0.5 * v);
            let mut rows: Vec<i64> = Vec::new();
            s.for_each_column(&c, |x, z| {
                assert!((0..i64::from(w)).contains(&x) && (0..i64::from(d)).contains(&z), "{topology:?}: a column on the map ({x}, {z})");
                rows.push(z);
            });
            rows.sort_unstable();
            rows.dedup();
            let want: Vec<i64> = if topology == Topology::Torus { vec![0, 1, 2, 8, 9] } else { vec![0, 1, 2] };
            assert_eq!(rows, want, "{topology:?}: the slab's rows");
            let wrap = c.wrap();
            assert_eq!(s.contains(3, 1, i64::from(d) - 1, wrap, v), topology == Topology::Torus, "{topology:?}: the cell of row d - 1 beside it");
            assert!(s.contains(3, 1, 1, wrap, v), "{topology:?}: the cell of row 1 beside it");
            // Every column it fills holds a cell it owns, and none it does not fill.
            let mut cols: Vec<(i64, i64)> = Vec::new();
            s.for_each_column(&c, |x, z| cols.push((x, z)));
            for z in 0..i64::from(d) {
                for x in 0..i64::from(w) {
                    assert_eq!(s.contains(x, 1, z, wrap, v), cols.contains(&(x, z)), "{topology:?}: column ({x}, {z})");
                }
            }
        }
    }

    #[test]
    fn a_crown_disc_on_the_first_row_lays_cells_across_the_seam_on_a_torus_only() {
        let (w, h, d) = (12u32, 6u32, 10u32);
        for topology in [Topology::Torus, Topology::Ring] {
            let c = fixture::config(w, h, d, topology);
            let plane = (w * d) as usize;
            let disc = LayerDisc { x: 0, z: 0, rows: (2, 2), span: 1, r2: 1.0, code: super::super::ENV_FOLIAGE, stand: 0, layer: 0 };
            let mask = vec![true; plane];
            let mut cells = vec![0u8; plane * h as usize];
            lay_disc_in(&c, &disc, &mask, &mut cells);
            let at = |x: u32, z: u32| cells[2 * plane + (z * w + x) as usize] != 0;
            assert!(at(0, 0) && at(1, 0) && at(w - 1, 0) && at(0, 1), "{topology:?}: the disc's own row and the x seam");
            assert_eq!(at(0, d - 1), topology == Topology::Torus, "{topology:?}: row d - 1 across the z seam");
            assert!(!at(1, d - 1) && !at(1, 1), "{topology:?}: the disc's corners lie outside it");
        }
    }
}

#[cfg(test)]
#[path = "sim_small_grid_indep_tests.rs"]
mod sim_small_grid_indep_tests;
#[cfg(test)]
#[path = "gc_fauna_tests.rs"]
mod gc_fauna_tests;
#[cfg(test)]
#[path = "gc_fauna_indep_tests.rs"]
mod gc_fauna_indep_tests;
#[cfg(test)]
#[path = "live_grid_clock_tests.rs"]
mod clock_tests;
#[cfg(test)]
#[path = "fm2_grid_tests.rs"]
mod fm2_tests;
#[cfg(test)]
#[path = "grid_by_list_tests.rs"]
mod grid_by_list_tests;
#[cfg(test)]
#[path = "grid_by_list_indep_tests.rs"]
mod grid_by_list_indep_tests;
#[cfg(test)]
#[path = "patch_follow_grid_indep_tests.rs"]
mod patch_follow_grid_indep_tests;

/// PLANT-SPREAD F: the pool index re-cut where pools came or went, and the ground read from
/// a listed set of sites, against a build from nothing. Random grounds (a fixed key), every
/// expectation from [`PoolIndex::build`] itself.
#[cfg(test)]
mod pool_patch_tests {
    use super::*;
    use cubarium_voxel::{Topology, fixture};

    fn same(a: &PoolIndex, b: &PoolIndex) -> bool {
        a.col_start == b.col_start
            && a.slot == b.slot
            && a.owner == b.owner
            && a.runs.len() == b.runs.len()
            && a.runs.iter().zip(&b.runs).all(|(x, y)| (x.0, x.1, x.2.to_bits()) == (y.0, y.1, y.2.to_bits()))
    }

    /// A deterministic stream of numbers below `n`.
    fn stream(seed: u64) -> impl FnMut(u64) -> u64 {
        let mut s = seed;
        move |n| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) % n.max(1)
        }
    }

    #[test]
    fn patching_the_listed_ground_gives_the_built_keys_and_pools() {
        let (w, h, d) = (9u32, 12u32, 7u32);
        let c = fixture::config(w, h, d, Topology::Torus);
        let world = cubarium_voxel::World::empty(c.clone());
        let view = world.view();
        let density = 40.0;
        for seed in 0..40u64 {
            let mut next = stream(seed);
            // Ground on a random third of the support faces, some holding a pile.
            let mut ground: Vec<Ground> = Vec::new();
            for x in 0..w {
                for z in 0..d {
                    for y in [1u32, 4] {
                        if next(3) == 0 {
                            let mut g = Ground::new(Site { x, y, z }, 0.0);
                            g.litter = if next(2) == 0 { 0.0 } else { next(40) as f64 * 0.01 };
                            ground.push(g);
                        }
                    }
                }
            }
            ground.sort_by_key(|g| g.site);
            let mut grid = LiveGrid::default();
            grid.ground = ground.iter().map(|g| (g.site, ground_organic(g))).collect();
            grid.pools = PoolIndex::build(&view, &ground, density);
            // A step: some piles grow, shrink, come or go; some entries arrive; the moved
            // sites listed.
            let mut listed: Vec<Site> = Vec::new();
            for g in ground.iter_mut() {
                if next(4) == 0 {
                    g.litter = if next(3) == 0 { 0.0 } else { next(60) as f64 * 0.01 };
                    listed.push(g.site);
                }
            }
            for _ in 0..next(4) {
                let site = Site { x: next(u64::from(w)) as u32, y: 7, z: next(u64::from(d)) as u32 };
                if ground.iter().all(|g| g.site != site) {
                    let mut g = Ground::new(site, 0.0);
                    g.litter = next(30) as f64 * 0.01;
                    ground.push(g);
                    listed.push(site);
                }
            }
            ground.sort_by_key(|g| g.site);
            let flora = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::default());
            let fv = FloraView { ground: &ground, ..flora.view() };
            assert!(grid.ground_touched(&view, &fv, density, &listed).is_some(), "seed {seed}: the listed ground patches");
            let built = PoolIndex::build(&view, &ground, density);
            assert!(same(&grid.pools, &built), "seed {seed}: the pools patched are the pools built");
            let keys: Vec<(Site, u64)> = ground.iter().map(|g| (g.site, ground_organic(g))).collect();
            assert_eq!(grid.ground, keys, "seed {seed}: the keys");
        }
    }

    #[test]
    fn an_unlisted_arrival_or_a_departure_is_refused() {
        let c = fixture::config(6, 10, 4, Topology::Torus);
        let world = cubarium_voxel::World::empty(c.clone());
        let view = world.view();
        let mut ground = vec![Ground::new(Site { x: 1, y: 1, z: 1 }, 0.0), Ground::new(Site { x: 3, y: 1, z: 2 }, 0.0)];
        let mut grid = LiveGrid::default();
        grid.ground = ground.iter().map(|g| (g.site, ground_organic(g))).collect();
        grid.pools = PoolIndex::build(&view, &ground, 40.0);
        let flora = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::default());
        let mut more = ground.clone();
        more.push(Ground::new(Site { x: 4, y: 1, z: 0 }, 0.0));
        let fv = FloraView { ground: &more, ..flora.view() };
        assert!(grid.ground_touched(&view, &fv, 40.0, &[]).is_none(), "an arrival the list does not name");
        ground.remove(0);
        let fv = FloraView { ground: &ground, ..flora.view() };
        assert!(grid.ground_touched(&view, &fv, 40.0, &[Site { x: 1, y: 1, z: 1 }]).is_none(), "a departure");
    }
}


#[cfg(test)]
#[test]
fn grid_splices_match_a_full_shift_across_empty_and_occupied_slabs() {
    use cubarium_voxel::{fixture, Topology, World};
    use cubarium_voxel_flora::{Command, Flora, FloraConfig, Splices};
    let world = World::empty(fixture::config(12, 12, 4, Topology::Ring));
    let mut flora = Flora::new(FloraConfig::default());
    let mut ground = world.clone();
    for x in 0..12 {
        ground.apply(cubarium_voxel::Command::SetMaterial { x, y: 1, z: 1, material: cubarium_voxel::Material::Rock });
        flora.apply(&ground, Command::Seed { x, z: 1, species: Species::ALL[0], wood: 0.1 });
    }
    let fv = flora.view();
    assert!(fv.stands.len() >= 6);
    let old = fv.stands;
    let gone = [0, 3, old.len() - 1];
    let kept: Vec<_> = old.iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, s)| *s).collect();
    let remove = Splices::removing(old.len(), &gone);
    let insert = Splices::inserting(old.len(), &gone);
    for threads in [1, 2, 8] {
        let mut grid = LiveGrid::default();
        grid.rebuild(&ground.view(), &fv, 40.0, threads);
        for (sp, stands) in [(&remove, kept.as_slice()), (&insert, old)] {
            let view = FloraView { stands, ..fv };
            let before: Vec<_> = grid.stands.iter().map(|l| l.key).collect();
            let expected = sp.apply(&before, |_, range, out| out.extend(range.map(|i| (stands[i].site, stands[i].place))));
            grid.diff_spliced(&view, sp).expect("splice fits");
            assert_eq!(grid.stands.iter().map(|l| l.key).collect::<Vec<_>>(), expected);
            let mut fresh = LiveGrid::default();
            fresh.rebuild(&ground.view(), &view, 40.0, threads);
            for (a, b) in grid.stands.iter().zip(fresh.stands.iter()) {
                assert!(same_discs(&grid.discs[a.discs.start as usize..a.discs.end as usize],
                    &fresh.discs[b.discs.start as usize..b.discs.end as usize]));
            }
        }
    }
}
