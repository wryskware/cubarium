//! Walking distance to an exposed drinking bank, for each requested living lineage.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::VecDeque;
use std::sync::Arc;

use cubarium_voxel::VoxelView;
use cubarium_voxel::water_journal::BRICK;
use cubarium_voxel_flora::Site;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::encounter::route_splice::Splice;
use crate::{Body, Fauna, FaunaCore, Founder, RouteGraph, RouteL0, RouteTerrain};

use super::distance::{self, Repair, UNREACHED};

/// A free-water voxel, in world `[x, y, z]` order.
pub type WaterCell = [u32; 3];

/// What an animal can do from a face on its drinking graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrinkRoute {
    /// Walk one edge toward the bank. `steps` includes this edge.
    Walk { steps: u32, next: Site },
    /// Drink from this cell at the current face.
    Drink { cell: WaterCell },
}

/// Measured work in one warm, summed across lineages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrinkWork {
    pub builds: usize,
    pub repairs: usize,
    pub rechecked: usize,
    pub relaxed: usize,
    pub work_items: usize,
}

impl DrinkWork {
    fn profile(&self) {
        #[cfg(feature = "profile")]
        {
            use cubarium_voxel::profile::{self, Count};
            profile::add(Count::DrinkMapBuilds, self.builds as u64);
            profile::add(Count::DrinkMapRepairs, self.repairs as u64);
            profile::add(Count::DrinkMapFaces, self.rechecked as u64);
            profile::add(Count::DrinkMapRelaxed, self.relaxed as u64);
            profile::spot::count("maps.drinking.builds", self.builds as u64);
            profile::spot::count("maps.drinking.repairs", self.repairs as u64);
            profile::spot::count("maps.drinking.rechecked", self.rechecked as u64);
            profile::spot::count("maps.drinking.relaxed", self.relaxed as u64);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Reach {
    across: f64,
    floor: f64,
    ceiling: f64,
    wade: f64,
    min_depth: f64,
}

impl Reach {
    fn new(body: &Body, wade: f64, min_depth: f64, voxel_m: f64) -> Self {
        Self {
            across: body.footprint_radius() + body.mouth_reach_m,
            // Even a tall browser lowers its head over the lip of the bank to drink.
            floor: -voxel_m,
            ceiling: body.mouth_ceiling_m,
            wade,
            min_depth: min_depth.max(0.0),
        }
    }

    fn includes(self, height: f64) -> bool {
        height >= self.floor && height <= self.ceiling
    }

    /// The bricks whose water can affect this face. The water journal already marks the
    /// horizontal face-neighbour halo, including both wrapped seams.
    fn bands(self, y: u32, height: u32, voxel_m: f64) -> std::ops::RangeInclusive<u32> {
        let below = (self.min_depth / voxel_m).ceil() as u32;
        // Adjacent water ranges from y through y+2, with y+3 read for exposure.
        // In the standing column we read up to the first cell past wading depth.
        let above = ((self.wade / voxel_m).floor() as u32).saturating_add(2).max(3);
        y.saturating_sub(below) / BRICK..=y.saturating_add(above).min(height - 1) / BRICK
    }
}

/// Check the current mouth geometry and free water at a standing face. The caller checks
/// that the body can stand there. Use this again on the live world before committing a sip.
pub fn drink_source(
    view: &VoxelView<'_>, face: Site, body: &Body, wade_depth_m: f64, min_drink_depth_m: f64,
    protected: &FxHashSet<WaterCell>,
) -> Option<WaterCell> {
    source_at(view, face, Reach::new(body, wade_depth_m, min_drink_depth_m, view.config.voxel_m), protected)
}

fn source_at(view: &VoxelView<'_>, face: Site, reach: Reach, protected: &FxHashSet<WaterCell>) -> Option<WaterCell> {
    let c = view.config;
    let v = c.voxel_m;
    let standing = face.y + 1;
    if standing >= c.height || !view.is_support(i64::from(face.x), face.y, face.z) {
        return None;
    }
    // Follow the free surface in this column only as far as the animal can stand in it.
    // Crossing the wade limit rules out this face even when the route mask is between reads.
    let mut shallow = None;
    for y in standing..c.height {
        let fill = view.free_at(i64::from(face.x), y, face.z);
        if fill <= 0.0 || view.is_solid(i64::from(face.x), y, face.z) {
            break;
        }
        let surface = (f64::from(y - standing) + fill) * v;
        if surface > reach.wade {
            return None;
        }
        shallow = Some(([face.x, y, face.z], surface));
    }
    if let Some((cell, surface)) = shallow
        && reach.includes(surface)
        && exposed(view, cell, reach.min_depth, protected)
    {
        return Some(cell);
    }
    if reach.across < v * 0.5 {
        return None;
    }
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
        let Some((x, z)) = c.wrap().step(face.x, face.z, dx, dz) else { continue };
        if (x, z) == (face.x, face.z) {
            continue;
        }
        for y in [standing, face.y, standing + 1] {
            if y >= c.height {
                continue;
            }
            let fill = view.free_at(i64::from(x), y, z);
            let surface = (f64::from(y) - f64::from(standing) + fill) * v;
            if fill > 0.0 && reach.includes(surface)
                && !view.solid_in(i64::from(face.x), face.z, standing, y.max(standing))
                && exposed(view, [x, y, z], reach.min_depth, protected)
            {
                return Some([x, y, z]);
            }
        }
    }
    None
}

fn exposed(view: &VoxelView<'_>, [x, y, z]: WaterCell, min_depth: f64, protected: &FxHashSet<WaterCell>) -> bool {
    let xq = i64::from(x);
    if protected.contains(&[x, y, z]) || view.solid_in(xq, z, y, view.config.height - 1)
        || (y + 1 < view.config.height && view.free_at(xq, y + 1, z) > 0.0)
    {
        return false;
    }
    let v = view.config.voxel_m;
    let mut depth = view.free_at(xq, y, z) * v;
    let mut below = y;
    while depth < min_depth && below > 0 {
        below -= 1;
        // The water below must reach the bottom of the surface cell to be contiguous.
        if view.free_at(xq, below, z) < 1.0 || view.is_solid(xq, below, z) || protected.contains(&[x, below, z]) {
            break;
        }
        depth += v;
    }
    depth >= min_depth
}

type Key = (u64, u64);
type Brick = (u32, u32, u32);

/// An internally consistent distance field. Its next step is the first live neighbour one
/// step closer in the graph's stable row order, so it needs no second dense array of arrows.
#[derive(Clone)]
pub struct DrinkField {
    graph: Arc<RouteGraph>,
    terrain: Option<Key>,
    water: Option<Key>,
    reach: Reach,
    distances: Vec<u32>,
    sources: FxHashMap<usize, WaterCell>,
    bricks: FxHashMap<Brick, Vec<usize>>,
}

impl DrinkField {
    /// The adult's live walking graph used by this field.
    pub fn graph(&self) -> &RouteGraph {
        &self.graph
    }

    /// A copy for readers: what [`Self::route`] and [`Self::distance`] need, without the
    /// brick index only a pass in progress uses.
    fn shown(&self) -> DrinkField {
        DrinkField {
            graph: self.graph.clone(), terrain: self.terrain, water: self.water, reach: self.reach,
            distances: self.distances.clone(), sources: self.sources.clone(), bricks: FxHashMap::default(),
        }
    }

    /// Distance at a live face, or no route. A source is zero steps away.
    pub fn distance(&self, face: Site) -> Option<u32> {
        let d = self.distances[self.graph.face(face)?];
        (d != UNREACHED).then_some(d)
    }

    /// Look up the next walk step or the water cell to drink from. Validate against the live
    /// pose and world before acting, particularly for a young body or during water changes.
    pub fn route(&self, face: Site) -> Option<DrinkRoute> {
        let i = self.graph.face(face)?;
        let steps = self.distances[i];
        match steps {
            UNREACHED => None,
            0 => Some(DrinkRoute::Drink { cell: self.sources[&i] }),
            _ => self.graph.row(i).find(|&j| self.distances[j] == steps - 1)
                .map(|j| DrinkRoute::Walk { steps, next: self.graph.faces[j] }),
        }
    }
}

#[derive(Clone)]
enum Pending {
    Build(VecDeque<usize>),
    Dirty(Box<Dirty>),
    Repair(Box<Repair>),
}

#[derive(Clone)]
struct Dirty {
    changes: Vec<Brick>,
    tile: usize,
    face: usize,
    /// The faces this pass has rechecked: one bit per face of the field's graph.
    seen: FaceBits,
    repair: Repair,
    flipped: bool,
}

/// A set of graph faces as one bit per face: what a pass's `seen` set needs (insert and
/// test), without hashing.
#[derive(Clone, Default)]
struct FaceBits(Vec<u64>);

impl FaceBits {
    fn new(faces: usize) -> Self {
        Self(vec![0; faces.div_ceil(64)])
    }

    /// Add face `i`; whether it was absent.
    #[inline]
    fn insert(&mut self, i: usize) -> bool {
        let (word, bit) = (&mut self.0[i / 64], 1u64 << (i % 64));
        let absent = *word & bit == 0;
        *word |= bit;
        absent
    }
}

/// Faces read per job when a recheck's reads go on the pool: below this a job costs more to
/// start than its reads take (about 60 ns a face).
const READS_PER_JOB: usize = 1024;

#[derive(Clone)]
struct Entry {
    field: DrinkField,
    // Water last checked on a private walking graph (before movement supplies one).
    graph_water: Option<Key>,
    pending: Option<Pending>,
    catching_up: bool,
    /// The latest complete field, which readers see while `field` is built or repaired behind
    /// it (THIRST-SHOWN: the lake's water moves every few ticks, and a hidden field left the
    /// animals with no way to water most of the time). Kept across a rebuild for a new
    /// walking graph; absent only until the first pass completes.
    shown: Option<Arc<DrinkField>>,
    /// Whether `shown` is the field as it stands (no pass has started since it was copied).
    shown_current: bool,
}

impl Entry {
    fn build(graph: Arc<RouteGraph>, terrain: Option<Key>, water: Option<Key>, reach: Reach) -> Self {
        Self {
            field: DrinkField {
                graph, terrain, water, reach,
                distances: Vec::new(), sources: FxHashMap::default(), bricks: FxHashMap::default(),
            },
            graph_water: water,
            pending: Some(Pending::Build(VecDeque::new())),
            catching_up: false,
            shown: None,
            shown_current: false,
        }
    }

    /// A fresh build that keeps showing this entry's latest complete field until it completes.
    fn rebuild(&mut self, graph: Arc<RouteGraph>, terrain: Option<Key>, water: Option<Key>, reach: Reach) {
        let shown = self.shown.take();
        *self = Self::build(graph, terrain, water, reach);
        self.shown = shown;
    }

    /// Copy the field for readers when a pass has completed since the last copy.
    fn publish(&mut self) {
        if self.pending.is_none() && !self.shown_current {
            self.shown = Some(Arc::new(self.field.shown()));
            self.shown_current = true;
        }
    }

    fn refresh(&mut self, view: &VoxelView<'_>, water: Option<Key>, work: &mut DrinkWork) {
        let changes = self.field.water.and_then(|key| view.free_water_changes_since(key));
        let Some(changes) = changes.filter(|changes| !changes.is_dense()) else {
            self.rebuild(self.field.graph.clone(), self.field.terrain, water, self.field.reach);
            work.builds += 1;
            return;
        };
        // Keep the key at the start of the pass so later edits remain due, even if
        // some faces have already read them by the time the pass completes.
        self.field.water = Some(changes.key());
        if !changes.is_empty() {
            self.shown_current = false;
            self.pending = Some(Pending::Dirty(Box::new(Dirty {
                changes: changes.iter().collect(), tile: 0, face: 0,
                seen: FaceBits::new(self.field.graph.faces.len()), repair: Repair::default(), flipped: false,
            })));
        }
    }

    /// [`Self::advance_on`] on the calling thread alone.
    #[cfg(test)]
    fn advance(&mut self, view: &VoxelView<'_>, protected: &FxHashSet<WaterCell>, stop: usize, work: &mut DrinkWork) {
        self.advance_on(view, protected, stop, work, 1);
    }

    /// Advance the pending pass up to `stop` work items. A recheck's pure reads may go on the
    /// compute pool (`threads`); the field it leaves is the same at any thread count.
    fn advance_on(&mut self, view: &VoxelView<'_>, protected: &FxHashSet<WaterCell>, stop: usize, work: &mut DrinkWork,
        threads: usize,
    ) {
        let Some(mut pending) = self.pending.take() else { return };
        let field = &mut self.field;
        if let Pending::Build(queue) = &mut pending {
            let done = cubarium_voxel::voxel_spot!("maps.drinking.build", {
                while work.work_items < stop && build_step(field, view, protected, queue, work) {
                    work.work_items += 1;
                }
                work.work_items < stop
            });
            if done {
                return;
            }
        }
        if let Pending::Dirty(dirty) = &mut pending {
            let done = cubarium_voxel::voxel_spot!("maps.drinking.sources", {
                dirty.advance(field, view, protected, stop, work, threads)
            });
            if done {
                if !dirty.flipped {
                    return;
                }
                work.repairs += 1;
                pending = Pending::Repair(Box::new(std::mem::take(&mut dirty.repair)));
            }
        }
        if let Pending::Repair(repair) = &mut pending {
            let done = cubarium_voxel::voxel_spot!("maps.drinking.repair", {
                while work.work_items < stop {
                    let Some(wrote) = repair.step(&field.graph, &mut field.distances, UNREACHED - 1) else { break };
                    work.relaxed += wrote;
                    work.work_items += 1;
                }
                work.work_items < stop
            });
            if done {
                return;
            }
        }
        self.pending = Some(pending);
    }
}

fn build_step(field: &mut DrinkField, view: &VoxelView<'_>, protected: &FxHashSet<WaterCell>, queue: &mut VecDeque<usize>, work: &mut DrinkWork) -> bool {
    let i = field.distances.len();
    let Some(&face) = field.graph.faces.get(i) else {
        let Some(wrote) = distance::expand(&field.graph, &mut field.distances, queue, UNREACHED - 1) else { return false };
        work.relaxed += wrote;
        return true;
    };
    field.distances.push(UNREACHED);
    if field.graph.is_node(i) {
        let c = view.config;
        for by in field.reach.bands(face.y, c.height, c.voxel_m) {
            field.bricks.entry((face.x / BRICK, by, face.z / BRICK)).or_default().push(i);
        }
        work.rechecked += 1;
        if let Some(cell) = source_at(view, face, field.reach, protected) {
            field.sources.insert(i, cell);
            field.distances[i] = 0;
            queue.push_back(i);
            work.relaxed += 1;
        }
    }
    true
}

/// A standing column must be wet at y+1 to start a wade. The four neighbours
/// can offer water only at y..=y+2. Leave seams and word carries to source_at.
fn dry_face(view: &VoxelView<'_>, wet: &[u128], face: Site) -> bool {
    let c = view.config;
    let bit = face.y % 128;
    if face.x == 0 || face.x + 1 >= c.width || face.z == 0 || face.z + 1 >= c.depth || bit > 125 {
        return false;
    }
    let words = (c.height as usize).div_ceil(128);
    let row = c.width as usize * words;
    let i = face.z as usize * row + face.x as usize * words + (face.y / 128) as usize;
    let adjacent = wet[i - words] | wet[i + words] | wet[i - row] | wet[i + row];
    (adjacent | wet[i]) & (0b111 << bit) == 0
}

impl Dirty {
    /// Recheck the changed bricks' faces up to `stop` work items; whether the pass is done.
    ///
    /// Three steps, so the reads can share the pool and the field still never depends on the
    /// thread count: walk the bricks as far as the budget goes and list each face the pass has
    /// not seen; read every listed face's source from the frozen view alone (on the pool when
    /// `threads > 1` and there are enough); apply the answers on this thread in that order.
    /// A read depends on the view, the graph and the reach, never on the sources or the
    /// repair the apply step writes, so this is the serial recheck's field exactly.
    fn advance(&mut self, field: &mut DrinkField, view: &VoxelView<'_>, protected: &FxHashSet<WaterCell>,
        stop: usize, work: &mut DrinkWork, threads: usize,
    ) -> bool {
        let mut fresh = Vec::new();
        let done = loop {
            if work.work_items >= stop {
                break false;
            }
            let Some(brick) = self.changes.get(self.tile) else { break true };
            let faces = field.bricks.get(brick).map_or(&[][..], Vec::as_slice);
            let remaining = &faces[self.face..];
            let count = remaining.len().min(stop - work.work_items);
            fresh.extend(remaining[..count].iter().copied().filter(|&i| self.seen.insert(i)));
            // Charge every visit (including duplicates) and a separate brick-end
            // item as before, even when the last face exactly consumed the budget.
            work.work_items += count;
            if work.work_items == stop {
                self.face += count;
                break false;
            }
            work.work_items += 1;
            self.tile += 1;
            self.face = 0;
        };

        // A sliced pass must read the current view on each call, even within one brick.
        let masks = view.wet_solid_masks();
        let (graph, reach) = (&field.graph, field.reach);
        let read = |i: &usize| {
            let face = graph.faces[*i];
            if masks.is_some_and(|(wet, _)| dry_face(view, wet, face)) {
                None
            } else {
                source_at(view, face, reach, protected)
            }
        };
        let ranges = crate::par::ranges(fresh.len(), threads, READS_PER_JOB);
        let cells: Vec<Option<WaterCell>> = if ranges.len() > 1 {
            let jobs = ranges.into_iter().map(|r| {
                let part = &fresh[r];
                Box::new(move || part.iter().map(read).collect::<Vec<_>>()) as crate::par::Job<'_, _>
            }).collect();
            crate::par::run(threads, jobs).concat()
        } else {
            fresh.iter().map(read).collect()
        };

        for (&i, cell) in fresh.iter().zip(cells) {
            let old = match cell {
                Some(cell) => field.sources.insert(i, cell),
                None => field.sources.remove(&i),
            };
            work.rechecked += 1;
            if cell.is_some() != old.is_some() {
                self.repair.flip(i, cell.is_some());
                self.flipped = true;
            }
        }
        done
    }
}

/// Session-only state. Nothing here is serialized with fauna.
#[derive(Clone, Default)]
pub(crate) struct DrinkingFields {
    fields: [Option<Entry>; Founder::COUNT],
    protected: FxHashSet<WaterCell>,
    first: usize,
    /// The compute pool's share for a recheck's reads this warm (one when unset).
    threads: usize,
}

impl DrinkingFields {
    fn retain(&mut self, active: &[bool; Founder::COUNT], protected: &FxHashSet<WaterCell>) {
        if &self.protected != protected {
            self.fields.fill(None);
            self.protected.clone_from(protected);
        }
        for (entry, &keep) in self.fields.iter_mut().zip(active) {
            if !keep {
                *entry = None;
            }
        }
    }

    fn warm_one(&mut self, index: usize, view: &VoxelView<'_>, graph: Arc<RouteGraph>, terrain: Option<Key>,
        water: Option<Key>, reach: Reach, budget: usize, work: &mut DrinkWork,
    ) {
        let threads = self.threads.max(1);
        let entry = &mut self.fields[index];
        let changed = entry.as_ref().is_none_or(|e|
            !Arc::ptr_eq(&e.field.graph, &graph) || e.field.terrain != terrain || e.field.reach != reach);
        if changed {
            match entry {
                Some(e) => e.rebuild(graph, terrain, water, reach),
                None => *entry = Some(Entry::build(graph, terrain, water, reach)),
            }
            work.builds += 1;
        }

        let e = entry.as_mut().expect("initialized above");
        e.graph_water = water;
        if e.pending.is_none() && (e.field.water != water || water.is_none()) {
            e.refresh(view, water, work);
            e.catching_up = false;
        }
        let stop = work.work_items + budget;
        e.advance_on(view, &self.protected, stop, work, threads);
        // A completed pass is still private here. Repair any edits since its start
        // once before publishing, so continuous edits cannot keep the field hidden.
        if e.pending.is_none() && !e.catching_up && e.field.water != water {
            e.refresh(view, water, work);
            e.catching_up = true;
            e.advance_on(view, &self.protected, stop, work, threads);
        }
        e.publish();
    }
}

/// A splice can also carry the walker's component labels onto the bank's new terrain.
struct DrinkTerrain<'a> {
    shape: Cow<'a, RouteTerrain>,
    splice: Option<(&'a RouteGraph, Splice)>,
}

impl DrinkTerrain<'_> {
    fn repair_labels(&self, keep: &[bool]) -> Option<RouteGraph> {
        let (from, splice) = self.splice.as_ref()?;
        #[cfg(feature = "profile")]
        let _spot = cubarium_voxel::profile::spot::start("maps.drinking.label_repair");
        // Use the bank's live mask even where water changed far from the dig.
        let deep: Vec<_> = keep.iter().enumerate().filter_map(|(i, &k)| (!k).then_some(i as u32)).collect();
        let (graph, _work, _) = from.spliced(self.shape.shape_graph(), splice, &deep)?;
        #[cfg(feature = "profile")]
        {
            cubarium_voxel::profile::spot::count("maps.drinking.label_repairs", 1);
            cubarium_voxel::profile::spot::count("maps.drinking.label_visits", _work.visited as u64);
        }
        Some(graph)
    }
}

impl FaunaCore {
    // Drinkers warm before movement. Share one private patch (or its failure) across this
    // warm only: even the shared L0's revision and requested lineages are saved history.
    fn drinking_terrain(&self, founder: Founder, view: &VoxelView<'_>, patch: &OnceCell<Option<RouteL0>>)
        -> Option<DrinkTerrain<'_>>
    {
        let key = view.solid_cache_key()?;
        let shared = self.route_l0.as_ref()?;
        let i = founder.index();
        let slot = shared.slots[i]?;
        let was = shared.l0.key()?;
        if was.0 != key.0 {
            return None;
        }
        let l0 = if was == key {
            &shared.l0
        } else {
            patch.get_or_init(|| {
                // The L0 applies door passage per slot, so it needs the unmodified view.
                let mut l0 = cubarium_voxel::voxel_spot!("maps.drinking.l0_clone", { shared.l0.clone() });
                let limit = l0.chunk_count() / crate::route_l0::GLOBAL_FRACTION_DENOM;
                cubarium_voxel::voxel_spot!("maps.drinking.l0_patch", {
                    l0.patch(view, self.pool_threads.max(1), limit, true)
                }).ok()?;
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::spot::count("maps.drinking.l0_patches", 1);
                Some(l0)
            }).as_ref()?
        };
        if let Some(old) = self.pack_routes.get(&i).filter(|c| c.terrain_key.0 == key.0) {
            if l0.unchanged_since(slot, old.terrain_key) {
                return Some(DrinkTerrain { shape: Cow::Borrowed(&old.terrain), splice: None });
            }
            let splice = cubarium_voxel::voxel_spot!("maps.drinking.splice", {
                let cells: Vec<_> = view.solid_changes_since(old.terrain_key.1)?.collect();
                l0.spliced(view, slot, &old.terrain, &cells)
            });
            if let Some((shape, sp)) = splice {
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::spot::count("maps.drinking.splices", 1);
                // The public graph can retain older numbering after a change under water.
                let from = old.shaped.as_ref().unwrap_or(&old.graph);
                return Some(DrinkTerrain { shape: Cow::Owned(shape), splice: Some((from, sp)) });
            }
        }
        let shape = cubarium_voxel::voxel_spot!("maps.drinking.exports", {
            l0.terrain(view, slot, self.config.founder(founder))
        });
        Some(DrinkTerrain { shape: Cow::Owned(shape), splice: None })
    }

    // Observing a bank must not take a walker's staggered water turn. When movement
    // has not built a graph for this terrain yet, keep a masked graph in the field itself.
    fn drinking_graph(&self, founder: Founder, view: &VoxelView<'_>, reach: Reach, water: Option<Key>,
        patch: &OnceCell<Option<RouteL0>>,
    ) -> Arc<RouteGraph> {
        let i = founder.index();
        let terrain = view.solid_cache_key();
        if let Some(c) = self.pack_routes.get(&i).filter(|c| Some(c.terrain_key) == terrain) {
            return c.graph.clone();
        }
        let passage = crate::passage_view(view, founder.passes_doors());
        if let Some(e) = self.maps.drinking.fields[i].as_ref()
            .filter(|e| terrain.is_some() && e.field.terrain == terrain && e.field.reach == reach)
        {
            let graph = &e.field.graph;
            if water.is_some() && e.graph_water == water {
                return graph.clone();
            }
            let flips: Vec<_> = graph.faces.iter().enumerate().filter_map(|(i, face)| {
                let deep = passage.water_depth_m(i64::from(face.x), face.y, face.z) > reach.wade;
                (deep == graph.is_node(i)).then_some((i as u32, deep))
            }).collect();
            return if flips.is_empty() { graph.clone() } else { Arc::new(graph.rewet(&flips).0) };
        }
        let bank = self.drinking_terrain(founder, view, patch).unwrap_or_else(|| {
            let shape = cubarium_voxel::voxel_spot!("maps.drinking.whole", {
                self.config.walking_terrain(&passage, self.config.founder(founder))
            });
            DrinkTerrain { shape: Cow::Owned(shape), splice: None }
        });
        let mut keep = Vec::new();
        cubarium_voxel::voxel_spot!("maps.drinking.wadeable", { bank.shape.wadeable(&passage, &mut keep) });
        cubarium_voxel::voxel_spot!("maps.drinking.graph", {
            Arc::new(bank.repair_labels(&keep).unwrap_or_else(|| bank.shape.graph(&keep)))
        })
    }

    /// The latest complete drinking field. While a rebuild or repair is in progress behind it,
    /// this is the last one completed (never a part-done pass); absent only until the first
    /// pass for the lineage completes, and when the lineage has no living drinker.
    pub fn drinking_field(&self, founder: Founder) -> Option<&DrinkField> {
        self.maps.drinking.fields[founder.index()].as_ref()?.shown.as_deref()
    }

    /// Whether a build or repair is in progress behind the field [`Self::drinking_field`]
    /// shows, so that a newer field is still to come.
    pub fn drinking_field_updating(&self, founder: Founder) -> bool {
        self.maps.drinking.fields[founder.index()].as_ref().is_some_and(|e| e.pending.is_some())
    }
    /// Warm from the frozen roster and world the controllers read. In copied overlap,
    /// warm on the authoritative world just before lending its water to the read copy,
    /// whose journal gets a fresh identity at every lend.
    pub fn warm_drinking_fields(
        &mut self, animals: &[crate::Animal], view: &VoxelView<'_>, requested: &[Founder],
        protected: &FxHashSet<WaterCell>,
    ) -> DrinkWork {
        let mut asked = [false; Founder::COUNT];
        for &founder in requested {
            asked[founder.index()] = true;
        }
        let mut active = [false; Founder::COUNT];
        if !requested.is_empty() {
            for animal in animals {
                if let Some(f) = animal.founder
                    && asked[f.index()]
                    && animal.body >= crate::body::effective_config(&self.config, animal).body_min
                {
                    active[f.index()] = true;
                }
            }
        }
        self.maps.drinking.retain(&active, protected);
        let mut left = active.iter().filter(|&&live| live).count();
        let mut work = DrinkWork::default();
        if left == 0 {
            return work;
        }
        #[cfg(feature = "profile")]
        let _spot = cubarium_voxel::profile::spot::start("maps.drinking");
        let terrain = view.solid_cache_key();
        let water = view.free_water_key();
        let cfg = self.config.maps;
        let budget = cfg.drink_work_per_tick.max(1);
        let first = self.maps.drinking.first;
        self.maps.drinking.first = (first + 1) % Founder::COUNT;
        let patch = OnceCell::new();
        self.maps.drinking.threads = self.pool_threads.max(1);
        for offset in 0..Founder::COUNT {
            let i = (first + offset) % Founder::COUNT;
            if !active[i] {
                continue;
            }
            let founder = Founder::ALL[i];
            let physiology = self.config.founder(founder);
            let adult = physiology.adult_body();
            let reach = Reach::new(&adult, physiology.wade_depth_m(&adult), cfg.min_drink_depth_m, view.config.voxel_m);
            let graph = self.drinking_graph(founder, view, reach, water, &patch);
            let allowance = (budget - work.work_items).div_ceil(left);
            self.maps.drinking.warm_one(i, view, graph, terrain, water, reach, allowance, &mut work);
            left -= 1;
        }
        work.profile();
        work
    }
}

impl Fauna {
    /// Warm once per tick before the controllers. Only requested founders with living bodies
    /// get a field. Supply the colony's current protected cistern cells.
    pub fn warm_drinking_fields(
        &mut self, view: &VoxelView<'_>, requested: &[Founder], protected: &FxHashSet<WaterCell>,
    ) -> DrinkWork {
        let roster = self.roster().shared_animals();
        self.core_mut().warm_drinking_fields(&roster, view, requested, protected)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod face_bits_tests {
    use super::FaceBits;

    #[test]
    fn a_face_is_absent_once_across_word_edges() {
        let mut bits = FaceBits::new(130);
        for i in [0, 63, 64, 127, 128, 129] {
            assert!(bits.insert(i), "{i} starts absent");
            assert!(!bits.insert(i), "{i} is then present");
        }
        for i in [1, 62, 65, 126] {
            assert!(bits.insert(i), "{i} untouched by its neighbours");
        }
    }
}
