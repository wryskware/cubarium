//! **M1, the forage index** (FAUNA-MAPS stage 1, SEEDPORTER-FORAGE): what lies in each block
//! of the world that the seedporter's searches look for, so a search reads the blocks its
//! reach overlaps instead of an x strip across the whole world (`glider::stands_in_columns`,
//! `Cover::wall_covered_in_columns`) or every record by id.
//!
//! - **Holds**, per [`Kind`], in blocks of `fauna.maps.forage_block_m` (whole columns): the
//!   stands a glider could climb and, of those, the ones in fruit (stand slots); the covered
//!   wall faces (not undersides) in fruit and in leaf (cover slots); the roost ledges by their
//!   foot and by their top (indices into the ledge list).
//! - **Exact**: an entry is a superset of what its readers accept. Between two of the plants'
//!   crown generations (`CrownCache::generation`: every plant step and command draws a new one)
//!   the stands and faces stay in their slots and their stocks only fall (consumers take;
//!   nothing grows), so a stand or face in fruit, in leaf or climbable now was so at the
//!   build. Every reader re-tests the live record with its own rule, takes every block its
//!   reach overlaps (a column's margin each way, as the strip scans had), and orders its
//!   answer as before (by distance and key, or the ledge list's order), so the answer is the
//!   one the scan gave. The oracle rows `forage_fruit`, `forage_check` and `forage_roost`
//!   (`CUB_ORACLE=1`) run both and book any difference.
//! - **Keys**: the crown generation, the stand and covered-face counts and the lowest glider
//!   climb height for the plant kinds; the ledge list's read tick and length for the ledges;
//!   the world's shape and the block size for all. Not the terrain version (the plan had it):
//!   no entry depends on the terrain (every terrain test is the reader's, live), and a key on it
//!   would rebuild the index on every soil or dig edit for nothing. A reader whose view or
//!   layer does not match them scans as before ([`ForageIndex::plants`],
//!   [`ForageIndex::ledges`]). A generation of 0 (a view built by hand) promises nothing.
//! - **Built** in `maps::warm`, at the frozen point before the controllers' parallel pass, and
//!   again at least every `fauna.maps.forage_safety_refresh_s`. Not saved.
//! - **Spliced** (PLANT-SPREAD C): a spread plant step keeps the generation and edits the
//!   stand list in runs ([`cubarium_voxel_flora::Splices`], carried by the plants' change
//!   list). The stand kinds then drop the replaced runs' entries, read the new runs' stands
//!   as a build reads them and move the rest: the same superset, since outside the runs the
//!   stocks still only fell. The stands the change list names (consumers' takes since the
//!   last build or patch) are read afresh too, so a stand a take emptied leaves as a build
//!   would leave it out. The oracle row `forage_splice` checks it against a full build.

use cubarium_voxel::{Span, VoxelView, Wrap};
use cubarium_voxel_flora::{FloraView, Stand};

use super::MapsConfig;
use crate::Founder;

/// What a block lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Stands a glider could climb ([`may_climb`]): stand slots.
    Climb,
    /// Of those, the ones holding fruit: stand slots.
    Fruit,
    /// Covered wall faces, not undersides, holding fruit: cover slots, by the face's column.
    FruitFace,
    /// Covered wall faces, not undersides, holding leaves: cover slots, by the face's column.
    LeafyFace,
    /// Roost ledges by their foot's column: indices into the ledge list.
    LedgeFoot,
    /// Roost ledges by their top's column: indices into the ledge list.
    LedgeTop,
}

impl Kind {
    const COUNT: usize = 6;
    const PLANTS: [Kind; 4] = [Kind::Climb, Kind::Fruit, Kind::FruitFace, Kind::LeafyFace];
    const LEDGES: [Kind; 2] = [Kind::LedgeFoot, Kind::LedgeTop];
}

/// An entry of the index: a stand slot (`FloraView::stands`), a cover slot
/// (`Cover::in_slot`) or a ledge index, by [`Kind`].
pub(crate) type ForageRef = u32;

/// **The oracle rows** of the searches the index serves (`CUB_ORACLE=1`, the profile build's
/// `profile::oracle`: `forage_fruit`, `forage_check`, `forage_roost`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Oracle {
    /// The fruit by sight: stands, fruiting and leafy wall faces, remembered food by key.
    Fruit,
    /// The tree check: climbable stands and vine hosts.
    Check,
    /// The roost and the refuge: climbable stands and ledges.
    Roost,
}

/// Whether the oracles run (never without the profile feature).
#[inline]
pub(crate) fn oracle_on() -> bool {
    #[cfg(feature = "profile")]
    {
        cubarium_voxel::profile::oracle::on()
    }
    #[cfg(not(feature = "profile"))]
    {
        false
    }
}

/// Book one check of `row`: whether the index's answer equalled the scan's.
pub(crate) fn book(row: Oracle, same: bool) {
    #[cfg(feature = "profile")]
    {
        use cubarium_voxel::profile::oracle::Check;
        let check = match row {
            Oracle::Fruit => Check::ForageFruit,
            Oracle::Check => Check::ForageCheck,
            Oracle::Roost => Check::ForageRoost,
        };
        cubarium_voxel::profile::oracle::book(check, same);
    }
    #[cfg(not(feature = "profile"))]
    let _ = (row, same);
}

/// The lowest climb height of any glider lineage: the climb kind holds every stand any glider
/// could climb.
pub(crate) fn climb_min(config: &crate::FaunaConfig) -> f64 {
    Founder::ALL.iter().filter_map(|&f| config.founder(f).glider).map(|g| g.climb_min_stand_m).fold(f64::INFINITY, f64::min)
}

/// Whether a glider whose climb height is at least `climb_min` might climb `s`
/// (`glider::climbable` at the lowest height): the climb kind's test.
pub(crate) fn may_climb(fv: &FloraView<'_>, s: &Stand, climb_min: f64) -> bool {
    s.foliage > 0.0 && fv.config.species(s.species).crown_height_m_at(s.wood) >= climb_min - crate::flight::EPS
}

/// The world's shape in blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    wrap: Wrap,
    voxel_m: f64,
    /// Columns a block side.
    side: u32,
    nbx: u32,
    nbz: u32,
}

impl Grid {
    fn of(view: &VoxelView<'_>, block_m: f64) -> Option<Grid> {
        let c = view.config;
        let v = c.voxel_m;
        if !(v > 0.0) || c.width == 0 || c.depth == 0 {
            return None;
        }
        let side = if block_m.is_finite() { (block_m / v).round().clamp(1.0, f64::from(c.width.max(c.depth))) as u32 } else { 1 };
        Some(Grid { wrap: c.wrap(), voxel_m: v, side, nbx: c.width.div_ceil(side), nbz: c.depth.div_ceil(side) })
    }

    fn blocks(&self) -> usize {
        self.nbx as usize * self.nbz as usize
    }

    fn block(&self, x: u32, z: u32) -> usize {
        (z / self.side) as usize * self.nbx as usize + (x / self.side) as usize
    }

    /// The block of a record's column, canonicalised onto the world (`None` past a ring's wall).
    fn block_of(&self, x: u32, z: u32) -> Option<u32> {
        let (x, z) = self.wrap.col(i64::from(x), i64::from(z))?;
        Some(self.block(x, z) as u32)
    }

    /// The blocks a column span touches, each once, ascending.
    fn axis(&self, span: Option<Span>) -> Vec<u32> {
        let Some(span) = span else { return Vec::new() };
        let mut out = Vec::new();
        for run in span.runs() {
            if run.is_empty() {
                continue;
            }
            out.extend(run.start / self.side..=(run.end - 1) / self.side);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The block columns and rows holding every column whose centre lies within `reach_m` of
    /// `(x, z)` across the world's wrap, and a column more each way (the strip scans'
    /// margin): `(xs, zs)`. The whole world once when the reach spans it or is not finite.
    fn around(&self, (x, z): (f64, f64), reach_m: f64) -> (Vec<u32>, Vec<u32>) {
        let v = self.voxel_m;
        let (w, d) = (self.wrap.width, self.wrap.depth);
        if reach_m < 0.0 {
            return (Vec::new(), Vec::new());
        }
        let whole = !(reach_m.is_finite() && x.is_finite() && z.is_finite()) || reach_m / v > f64::from(w.max(d)) + 4.0;
        if whole {
            return (self.axis(Some(Span::whole(w, true))), self.axis(Some(Span::whole(d, self.wrap.wrap_z))));
        }
        let lo = |p: f64| ((p - reach_m) / v - 0.5).floor() as i64 - 1;
        let hi = |p: f64| ((p + reach_m) / v - 0.5).ceil() as i64 + 1;
        let xs = self.wrap.x_interval(lo(x), hi(x));
        let zs = self.wrap.z_interval(lo(z), hi(z));
        (self.axis(Some(xs)), self.axis(zs))
    }
}

/// One kind's blocks: entries of block `b` are `refs[start[b]..start[b + 1]]`, ascending.
#[derive(Clone, Default)]
struct Csr {
    start: Vec<u32>,
    refs: Vec<ForageRef>,
}

impl Csr {
    /// This index after the stand list's splices: each entry through `map` (`u32::MAX`
    /// dropped), each block's `fresh` entries (pairs ascending by block, then entry) merged
    /// in ascending.
    fn spliced(&self, map: impl Fn(ForageRef) -> ForageRef, fresh: &[(u32, ForageRef)]) -> Csr {
        let blocks = self.start.len().saturating_sub(1);
        let mut start = Vec::with_capacity(blocks + 1);
        let mut refs = Vec::with_capacity(self.refs.len() + fresh.len());
        start.push(0u32);
        let mut f = 0usize;
        for b in 0..blocks {
            let mut kept = self.block(b).iter().map(|&r| map(r)).filter(|&r| r != u32::MAX).peekable();
            let from = f;
            while f < fresh.len() && fresh[f].0 as usize == b {
                f += 1;
            }
            let mut new = fresh[from..f].iter().map(|p| p.1).peekable();
            loop {
                let take_kept = match (kept.peek(), new.peek()) {
                    (Some(a), Some(b)) => a < b,
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                    (None, None) => break,
                };
                refs.push(if take_kept { kept.next() } else { new.next() }.expect("peeked"));
            }
            start.push(refs.len() as u32);
        }
        Csr { start, refs }
    }

    /// FAUNA-TRIM: [`Csr::spliced`] for a patch that moves only the entries of blocks
    /// `dirty`: each dirty block's entries that `keep` keeps, with its `fresh` entries (pairs
    /// ascending by block, then entry, every one in a dirty block) merged in ascending; every
    /// other block copied as it stands. The same index as `spliced` with `map` dropping what
    /// `keep` refuses, when every entry `keep` refuses lies in a dirty block.
    fn patched(&self, dirty: &[bool], keep: impl Fn(ForageRef) -> bool, fresh: &[(u32, ForageRef)]) -> Csr {
        let blocks = self.start.len().saturating_sub(1);
        let mut start = Vec::with_capacity(blocks + 1);
        let mut refs = Vec::with_capacity(self.refs.len() + fresh.len());
        start.push(0u32);
        let mut f = 0usize;
        for b in 0..blocks {
            let from = f;
            while f < fresh.len() && fresh[f].0 as usize == b {
                f += 1;
            }
            if !dirty.get(b).copied().unwrap_or(false) {
                debug_assert_eq!(from, f, "FAUNA-TRIM: a fresh entry in a block not marked dirty");
                refs.extend_from_slice(self.block(b));
            } else {
                let mut kept = self.block(b).iter().copied().filter(|&r| keep(r)).peekable();
                let mut new = fresh[from..f].iter().map(|p| p.1).peekable();
                loop {
                    let take_kept = match (kept.peek(), new.peek()) {
                        (Some(a), Some(b)) => a < b,
                        (Some(_), None) => true,
                        (None, Some(_)) => false,
                        (None, None) => break,
                    };
                    refs.push(if take_kept { kept.next() } else { new.next() }.expect("peeked"));
                }
            }
            start.push(refs.len() as u32);
        }
        Csr { start, refs }
    }

    /// From `(block, ref)` pairs in ascending ref order (a counting sort: each block's refs
    /// stay ascending).
    fn of(blocks: usize, pairs: &[(u32, ForageRef)]) -> Csr {
        let mut start = vec![0u32; blocks + 1];
        for &(b, _) in pairs {
            start[b as usize + 1] += 1;
        }
        for k in 0..blocks {
            start[k + 1] += start[k];
        }
        let mut at = start.clone();
        let mut refs = vec![0; pairs.len()];
        for &(b, r) in pairs {
            let slot = &mut at[b as usize];
            refs[*slot as usize] = r;
            *slot += 1;
        }
        Csr { start, refs }
    }

    fn block(&self, b: usize) -> &[ForageRef] {
        match (self.start.get(b), self.start.get(b + 1)) {
            (Some(&a), Some(&e)) => &self.refs[a as usize..e as usize],
            _ => &[],
        }
    }
}

/// What the plant kinds were built from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlantKey {
    generation: u64,
    /// PLANT-SPREAD C: the spread steps since the generation began ([`cubarium_voxel_flora::CrownCache::spread_epoch`]).
    spread: u64,
    stands: usize,
    faces: usize,
    climb_min: f64,
}

impl PlantKey {
    fn of(fv: &FloraView<'_>, climb_min: f64) -> Option<PlantKey> {
        let generation = fv.crowns.generation();
        (generation != 0).then(|| PlantKey { generation, spread: fv.crowns.spread_epoch(), stands: fv.stands.len(), faces: fv.cover.face_count(), climb_min })
    }
}

/// **The forage index** (module note). Empty until [`ForageIndex::refresh`] first builds it.
#[derive(Clone, Default)]
pub(crate) struct ForageIndex {
    grid: Option<Grid>,
    plants: Option<PlantKey>,
    /// The ledge list's read tick and length the ledge kinds were built from.
    ledges: Option<(u64, usize)>,
    /// The fauna tick of the last plant build, for the safety rebuild.
    built_tick: u64,
    /// PLANT-SPREAD C: where the plants' change list stood at the last plant build or patch.
    touch: Option<cubarium_voxel_flora::TouchCursor>,
    kinds: [Csr; Kind::COUNT],
    /// FAUNA-TRIM: the block each cover slot's face entries are filed in (`u32::MAX`: none),
    /// set wherever the face kinds file a slot, so that a patch knows the blocks a listed slot
    /// leaves without reading every entry.
    face_block: Vec<u32>,
    /// Readout: plant builds and ledge builds so far.
    pub(crate) plant_builds: u64,
    pub(crate) ledge_builds: u64,
    /// Readout: plant kinds patched by splices (PLANT-SPREAD C).
    pub(crate) plant_patches: u64,
}

impl std::fmt::Debug for ForageIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ForageIndex")
            .field("grid", &self.grid)
            .field("plants", &self.plants)
            .field("ledges", &self.ledges)
            .field("built_tick", &self.built_tick)
            .field("entries", &self.kinds.iter().map(|k| k.refs.len()).collect::<Vec<_>>())
            .finish()
    }
}

/// A query's blocks: the index's grid and the block columns and rows to read.
pub(crate) struct Near<'a> {
    index: &'a ForageIndex,
    grid: Grid,
    xs: Vec<u32>,
    zs: Vec<u32>,
}

impl ForageIndex {
    /// **Bring the index up** for this view (module note): the plant kinds when a key moved or
    /// the safety period ran out, the ledge kinds when `ledges` (the list's read tick and the
    /// list) is a read they were not built from. `ledges` `None`: the list is not current, so
    /// the ledge kinds answer nothing.
    pub(crate) fn refresh(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, cfg: &MapsConfig, climb_min: f64, tick: u64, ledges: Option<(u64, &[crate::Ledge])>) {
        let Some(grid) = Grid::of(view, cfg.forage_block_m) else {
            *self = ForageIndex { plant_builds: self.plant_builds, ledge_builds: self.ledge_builds, plant_patches: self.plant_patches, ..ForageIndex::default() };
            return;
        };
        if self.grid != Some(grid) {
            self.grid = Some(grid);
            self.plants = None;
            self.ledges = None;
        }
        let key = PlantKey::of(fv, climb_min);
        let safety = cubarium_voxel::ticks_at_least_one(cfg.forage_safety_refresh_s.max(0.0));
        let stale = tick.saturating_sub(self.built_tick) >= safety || tick < self.built_tick;
        if key.is_none() {
            self.plants = None;
        } else {
            // PLANT-SPREAD C: a spread plant step keeps the generation and edits the stands by
            // splices, which the change list carries: patched by them; built afresh when the
            // generation or the faces moved, the safety period ran out, or the list since the
            // last build no longer reaches back.
            // PLANT-SPREAD F: a spread step steps its vines too and lists every face slot it
            // moved: the faces' kinds are patched by the list, so the face count may move.
            let same = self.plants.zip(key).is_some_and(|(k, now)| PlantKey { stands: now.stands, spread: now.spread, faces: now.faces, ..k } == now);
            let since = (self.plants != key).then(|| self.touch.and_then(|t| fv.touched_since(t))).flatten();
            let rebuild = stale
                || !same
                || self.plants != key && match since.as_ref().map(|l| (l.splices.as_deref(), &*l.faces, &*l.stands)) {
                    None | Some((None, _, _)) => true,
                    Some((Some(splices), faces, stands)) if splices.from_len as usize == self.plants.map_or(0, |k| k.stands) => {
                        cubarium_voxel::voxel_spot!("maps.forage.patch_plants", { self.patch_plants(&grid, fv, climb_min, splices, stands) });
                        cubarium_voxel::voxel_spot!("maps.forage.patch_faces", { self.patch_faces(&grid, fv, faces) });
                        if oracle_on() {
                            let mut whole = self.clone();
                            whole.build_plants(&grid, fv, climb_min);
                            let same = Kind::PLANTS.iter().all(|&k| {
                                let (a, b) = (&whole.kinds[k as usize], &self.kinds[k as usize]);
                                a.start == b.start && a.refs == b.refs
                            });
                            super::clock_book(super::ClockOracle::ForageSplice, same);
                        }
                        false
                    }
                    Some((Some(_), _, _)) => true,
                };
            if rebuild {
                self.build_plants(&grid, fv, climb_min);
                self.built_tick = tick;
            }
            self.plants = key;
            self.touch = Some(fv.touch_cursor());
        }
        match ledges {
            Some((t, list)) => {
                if self.ledges != Some((t, list.len())) {
                    self.build_ledges(&grid, list);
                    self.ledges = Some((t, list.len()));
                }
            }
            None => self.ledges = None,
        }
    }

    fn build_plants(&mut self, grid: &Grid, fv: &FloraView<'_>, climb_min: f64) {
        let (mut climb, mut fruit) = (Vec::new(), Vec::new());
        for (k, s) in fv.stands.iter().enumerate() {
            if !may_climb(fv, s, climb_min) {
                continue;
            }
            let Some(b) = grid.block_of(s.site.x, s.site.z) else { continue };
            climb.push((b, k as u32));
            if s.fruit > 0.0 {
                fruit.push((b, k as u32));
            }
        }
        let (mut fruit_faces, mut leafy) = (Vec::new(), Vec::new());
        self.face_block.clear();
        self.face_block.resize(fv.cover.face_count(), u32::MAX);
        for k in 0..fv.cover.face_count() {
            let Some(cf) = fv.cover.in_slot(k) else { continue };
            let f = cf.face;
            if f.dir.is_underside() {
                continue;
            }
            let Some(b) = grid.block_of(f.x, f.z) else { continue };
            if cf.fruit > 0.0 {
                fruit_faces.push((b, k as u32));
            }
            if cf.leafiness > 0.0 {
                leafy.push((b, k as u32));
            }
            if cf.fruit > 0.0 || cf.leafiness > 0.0 {
                self.face_block[k] = b;
            }
        }
        let n = grid.blocks();
        for (kind, pairs) in Kind::PLANTS.into_iter().zip([climb, fruit, fruit_faces, leafy]) {
            self.kinds[kind as usize] = Csr::of(n, &pairs);
        }
        self.plant_builds += 1;
    }

    /// The stand kinds after `splices` (module note): the faces' kinds kept. `listed` are the
    /// stands a consumer's take moved since the last build or patch (indices in the list as
    /// it is now, possibly repeated): read afresh with the new runs, since a take can empty a
    /// stand's fruit or foliage and a build would then leave it out.
    fn patch_plants(&mut self, grid: &Grid, fv: &FloraView<'_>, climb_min: f64, splices: &cubarium_voxel_flora::Splices, listed: &[u32]) {
        let n = fv.stands.len();
        let mut reread: Vec<u32> = splices.list().iter().flat_map(|sp| sp.new_range()).map(|k| k as u32).chain(listed.iter().copied().filter(|&k| (k as usize) < n)).collect();
        reread.sort_unstable();
        reread.dedup();
        let (mut climb, mut fruit) = (Vec::new(), Vec::new());
        for &k in &reread {
            let s = &fv.stands[k as usize];
            if !may_climb(fv, s, climb_min) {
                continue;
            }
            let Some(b) = grid.block_of(s.site.x, s.site.z) else { continue };
            climb.push((b, k));
            if s.fruit > 0.0 {
                fruit.push((b, k));
            }
        }
        climb.sort_unstable();
        fruit.sort_unstable();
        let map = splices.dense();
        // FAUNA-TRIM: whether a stand is re-read, by its index, instead of a search per entry.
        let mut fresh_stand = vec![false; if crate::old_path(crate::Trim::Maps) { 0 } else { n }];
        for &k in &reread {
            if let Some(m) = fresh_stand.get_mut(k as usize) {
                *m = true;
            }
        }
        let moved = |r: ForageRef| match map[r as usize] {
            u32::MAX => u32::MAX,
            k if crate::old_path(crate::Trim::Maps) && reread.binary_search(&k).is_ok() => u32::MAX,
            k if fresh_stand.get(k as usize).copied().unwrap_or(false) => u32::MAX,
            k => k,
        };
        for (kind, fresh) in [(Kind::Climb, climb), (Kind::Fruit, fruit)] {
            self.kinds[kind as usize] = self.kinds[kind as usize].spliced(moved, &fresh);
        }
        self.plant_patches += 1;
    }

    /// PLANT-SPREAD F: the faces' kinds after the cover slots `listed` moved (possibly
    /// repeated; a slot past the cover's end names a face gone): each listed slot's entries
    /// dropped and read afresh, every other entry kept.
    fn patch_faces(&mut self, grid: &Grid, fv: &FloraView<'_>, listed: &[u32]) {
        if listed.is_empty() {
            return;
        }
        let mut slots = listed.to_vec();
        slots.sort_unstable();
        slots.dedup();
        // FAUNA-TRIM: the blocks a listed slot's entries leave (where it was filed) or enter;
        // only those are merged, every other block is copied whole.
        let mut dirty = vec![false; grid.blocks()];
        let (mut fruit_faces, mut leafy) = (Vec::new(), Vec::new());
        for &k in &slots {
            let slot = k as usize;
            if let Some(&b) = self.face_block.get(slot).filter(|&&b| b != u32::MAX) {
                dirty[b as usize] = true;
            }
            let mut filed = u32::MAX;
            if let Some(cf) = fv.cover.in_slot(slot) {
                let f = cf.face;
                if !f.dir.is_underside() {
                    if let Some(b) = grid.block_of(f.x, f.z) {
                        if cf.fruit > 0.0 {
                            fruit_faces.push((b, k));
                        }
                        if cf.leafiness > 0.0 {
                            leafy.push((b, k));
                        }
                        if cf.fruit > 0.0 || cf.leafiness > 0.0 {
                            filed = b;
                            dirty[b as usize] = true;
                        }
                    }
                }
            }
            if filed != u32::MAX && slot >= self.face_block.len() {
                self.face_block.resize(slot + 1, u32::MAX);
            }
            if let Some(at) = self.face_block.get_mut(slot) {
                *at = filed;
            }
        }
        fruit_faces.sort_unstable();
        leafy.sort_unstable();
        // Fine clocks only: the patch's work, the entries read through `keep` against all.
        #[cfg(feature = "profile")]
        if cubarium_voxel::profile::fine() {
            use cubarium_voxel::profile::spot;
            let kinds = [Kind::FruitFace, Kind::LeafyFace].map(|k| &self.kinds[k as usize]);
            let merged: usize = kinds.iter().map(|c| (0..grid.blocks()).filter(|&b| dirty[b]).map(|b| c.block(b).len()).sum::<usize>()).sum();
            spot::count("maps.forage.faces_listed", slots.len() as u64);
            spot::count("maps.forage.faces_dirty_blocks", dirty.iter().filter(|&&d| d).count() as u64);
            spot::count("maps.forage.faces_blocks", dirty.len() as u64);
            spot::count("maps.forage.faces_entries", kinds.iter().map(|c| c.refs.len() as u64).sum());
            spot::count("maps.forage.faces_entries_merged", merged as u64);
        }
        let keep = |r: ForageRef| slots.binary_search(&r).is_err();
        for (kind, fresh) in [(Kind::FruitFace, fruit_faces), (Kind::LeafyFace, leafy)] {
            self.kinds[kind as usize] = if crate::old_path(crate::Trim::Maps) {
                self.kinds[kind as usize].spliced(|r| if keep(r) { r } else { u32::MAX }, &fresh)
            } else {
                self.kinds[kind as usize].patched(&dirty, keep, &fresh)
            };
        }
    }

    fn build_ledges(&mut self, grid: &Grid, list: &[crate::Ledge]) {
        let (mut foot, mut top) = (Vec::new(), Vec::new());
        for (k, l) in list.iter().enumerate() {
            if let Some(b) = grid.block_of(l.foot.x, l.foot.z) {
                foot.push((b, k as u32));
            }
            if let Some(b) = grid.block_of(l.top.x, l.top.z) {
                top.push((b, k as u32));
            }
        }
        let n = grid.blocks();
        for (kind, pairs) in Kind::LEDGES.into_iter().zip([foot, top]) {
            self.kinds[kind as usize] = Csr::of(n, &pairs);
        }
        self.ledge_builds += 1;
    }

    /// Whether the plant kinds answer for `view` and `fv` (built from these plants, this
    /// terrain, this world's shape, and `climb_min` no higher than the reader's climb height).
    pub(crate) fn plants(&self, view: &VoxelView<'_>, fv: &FloraView<'_>, climb_m: f64) -> bool {
        let Some(key) = self.plants else { return false };
        self.same_world(view) && PlantKey::of(fv, key.climb_min) == Some(key) && key.climb_min <= climb_m
    }

    fn same_world(&self, view: &VoxelView<'_>) -> bool {
        self.grid.is_some_and(|g| g.wrap == view.config.wrap() && g.voxel_m == view.config.voxel_m)
    }

    /// Whether the ledge kinds answer for the ledge list read at `tick` with `len` entries,
    /// in `view`'s world.
    pub(crate) fn ledges(&self, view: &VoxelView<'_>, tick: Option<u64>, len: usize) -> bool {
        tick.is_some_and(|t| self.ledges == Some((t, len))) && self.same_world(view)
    }

    /// **The blocks around `(x_m, z_m)` within `reach_m`** (and a column's margin), to read
    /// kinds from ([`Near::of`]). The caller has checked [`ForageIndex::plants`] or
    /// [`ForageIndex::ledges`] for the kinds it reads.
    pub(crate) fn around(&self, at: (f64, f64), reach_m: f64) -> Option<Near<'_>> {
        let grid = self.grid?;
        let (xs, zs) = grid.around(at, reach_m);
        Some(Near { index: self, grid, xs, zs })
    }

    /// [`ForageIndex::around`] and one kind's entries in those blocks, each once, block by
    /// block (no particular order across blocks).
    pub(crate) fn near(&self, at: (f64, f64), reach_m: f64, kind: Kind) -> Vec<ForageRef> {
        self.around(at, reach_m).map(|n| n.of(kind).collect()).unwrap_or_default()
    }
}

impl Near<'_> {
    /// Kind `kind`'s entries in these blocks, each once.
    pub(crate) fn of(&self, kind: Kind) -> impl Iterator<Item = ForageRef> + '_ {
        let csr = &self.index.kinds[kind as usize];
        let nbx = self.grid.nbx as usize;
        self.zs.iter().flat_map(move |&bz| self.xs.iter().flat_map(move |&bx| csr.block(bz as usize * nbx + bx as usize).iter().copied()))
    }
}

#[cfg(test)]
#[path = "forage_tests.rs"]
mod forage_tests;

#[cfg(test)]
#[path = "forage_trim_indep_tests.rs"]
mod forage_trim_indep_tests;
