//! The plant pass's cells (`[figures] plants = "models"`, `cubarium_gpu::plants`), packed
//! once a tick beside the voxels.
//!
//! **What a plant cell is**: every trunk or crown cell a stand stamped
//! ([`Stands`]), the same cells the walk then lets its ray through when they are dry. Each
//! names its plant: the flora stand that placed it ([`Stands::owner`]), rooted at the cell
//! above the stand's (drawn) support face. A cell no stand owns (a vine cell) is plant 0,
//! which never moves.
//!
//! **Sway**: a plant's amplitude grows with its height ([`PlantConfig::tip_amplitude`]) and a
//! cell's share of it with its height in the plant ([`PlantConfig::weight`]); the renderer
//! takes the breeze at the plant's root column every frame.
//!
//! **Grow-in**: a cell stamped this tick and not the last **arrives**, one stamped the last
//! tick and not this one **leaves**. Each starts its change at a moment in the window
//! `foliage_fade_s − grow_s` after the tick: its place in the plant's order ([`GrowOrder`]:
//! root up, or from the axis out; leaving reversed) mixed with a per-cell draw by `jitter`,
//! and then scales over `grow_s`. A leaving cell is drawn from the texel it was stamped
//! with (its style slot held in the palette until it is gone). A change reversed half way
//! goes back from the size it has, with no wait. The first tick of a world, and a jump of
//! the clock, draw every cell as it stands.

use rustc_hash::FxHashMap;

use cubarium_gpu::plants::{PlantList, PlantRec, SETTLED, cell_scale, pack_cell, pack_faces, unsmooth};
use cubarium_gpu::voxel::{PART_CROWN, PART_CROWN_HEART, VoxelStaging, VoxelTexel};
use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::FloraView;

use crate::voxel::model::Tag;
use crate::voxel::plant_motion::{GrowOrder, PlantConfig};
use crate::voxel::stand::{Part, Stands, drawn_site};

use super::super::pack_timer::lap;
use super::super::palette::{Palette, StyleKey};

/// A tick further from the last than this is a jump (a load, a seek): nothing grows in.
const SETTLE_GAP: u64 = 100;

#[derive(Clone, Copy, Debug)]
struct Cell {
    /// Texture index, `(z · height + y) · width + x`.
    index: u32,
    /// RB-PACK: its index in the stand grid (`Stands::xyz`), the order `cur` keeps, and its
    /// plant's slot ([`PSlot`]; 0, none), which outlives the plant's number this tick.
    g: u32,
    slot: u32,
    xyz: [u32; 3],
    plant: u32,
    stand: Option<u64>,
    weight: f32,
    /// Its top and bottom faces' weights ([`pack_faces`]): where a drape cord's joins move.
    faces: u32,
    /// A baked model's drape cell (a cord's front quad widens for the long wave).
    drape: bool,
    /// Its place in the plant's order, 0..1 (0 first to arrive).
    rank: f32,
}

#[derive(Clone, Copy, Debug)]
struct Plant {
    stand: u64,
    species: cubarium_voxel_flora::Species,
    rec: PlantRec,
    root: [i64; 3],
    /// The highest cell's height over the root, and the farthest cell from the axis.
    top: i64,
    radius: f64,
}

#[derive(Clone, Copy, Debug)]
struct Change {
    dying: bool,
    /// Frame-clock seconds the cell starts arriving or leaving.
    time: f64,
    xyz: [u32; 3],
    /// Leaving: the texel it was stamped with, and the style it holds in the palette.
    texel: VoxelTexel,
    key: Option<StyleKey>,
    stand: Option<u64>,
    rec: PlantRec,
    weight: f32,
    /// CELL-SHRINK: the crown cells beside it (left, right; `u32::MAX` none) of the same crown,
    /// whose outline edge facing it shows by how much of it is not there.
    edges: [u32; 2],
}

/// RB-PACK: one plant between ticks, under a slot that keeps it while others come and go:
/// its record as the gather made it and its cells' stand-grid indices (any order).
#[derive(Clone, Debug)]
struct PSlot {
    plant: Plant,
    cells: Vec<u32>,
    live: bool,
    /// Its stand's index in this tick's `FloraView::stands`, when the tick read it.
    k: Option<usize>,
}

/// The cells between ticks: see the module.
pub(super) struct PlantTracker {
    cfg: PlantConfig,
    fade_s: f64,
    width: u32,
    height: u32,
    cur: Vec<Cell>,
    prev: Vec<Cell>,
    now_bits: Vec<u64>,
    was_bits: Vec<u64>,
    plants: Vec<Plant>,
    /// Flora stand index → this tick's plant (dense, by index), and stand id → plant.
    slot_of: Vec<u32>,
    by_stand: FxHashMap<u64, u32>,
    prev_plants: FxHashMap<u64, Plant>,
    /// The cells arriving or leaving, by texture index (a few hundred at most: sparse).
    changes: FxHashMap<u32, Change>,
    last_tick: Option<u64>,
    now_s: f64,
    /// The last list built, while it holds for this tick too (nothing moved, nothing
    /// changing): copied instead of built.
    cache: PlantList,
    cache_valid: bool,
    scratch: Vec<u32>,
    /// Cells whose hold in the volume began or ended since the packer last took them
    /// ([`PlantTracker::take_held`]): a leaving cell's texel stays in the volume while it
    /// shrinks, so the light it casts (the AO crease, the sun's shadow) fades with it.
    held: Vec<u32>,
    /// FINE-VOXEL trial: a species whose cells the list leaves out (the trial draws its own
    /// models of it); its texels stay in the volume, so it still shades and casts.
    hide: Option<cubarium_voxel_flora::Species>,
    /// RB-PACK: the change-only gather's state ([`PlantTracker::gather_delta`]): each plant's
    /// slot and cells, the slot of each stand id, the free slots, each slot's number this tick
    /// (0: none), and whether these hold for `cur` (set by a whole gather).
    pslots: Vec<PSlot>,
    pslot_of: FxHashMap<u64, u32>,
    pfree: Vec<u32>,
    num: Vec<u32>,
    /// Each plant number's slot this tick (number 0: none).
    plant_slots: Vec<u32>,
    slots_ready: bool,
    /// Every move gathers every plant cell (the full pack's tracker).
    whole: bool,
}

/// FINE-VOXEL trial: one plant of the plant pass's list this tick ([`PlantTracker::slots`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantSlot {
    pub stand: u64,
    pub species: cubarium_voxel_flora::Species,
    /// Its index in the list's plants (the pass's `tips`).
    pub plant: u32,
    /// Its root cell (the stand's drawn site, one up), and its highest cell over the root.
    pub root: [i64; 3],
    pub top: i64,
    /// FINE-PLANTS: what its fine model draws (a fed world's plant of a fine species).
    pub fine: Option<crate::voxel::fine_plants::FineDraw>,
}

fn bit(bits: &[u64], i: u32) -> bool {
    bits[(i / 64) as usize] & (1 << (i % 64)) != 0
}

fn set_bit(bits: &mut [u64], i: u32, on: bool) {
    let (w, b) = ((i / 64) as usize, 1u64 << (i % 64));
    if on { bits[w] |= b } else { bits[w] &= !b }
}

/// A draw in `[0, 1)` for a cell of a stand: the same every time.
fn draw(stand: u64, index: u32) -> f64 {
    let mut z = stand ^ u64::from(index).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

impl PlantTracker {
    /// RB-UNTANGLE: what the presenter reads of this tracker between packs (its plants for
    /// the fine trial, its arriving and leaving cells for their light), without its cell
    /// lists: the twin packer's copy.
    pub(super) fn presenter_copy(&self) -> PlantTracker {
        PlantTracker {
            cfg: self.cfg.clone(),
            fade_s: self.fade_s,
            width: self.width,
            height: self.height,
            cur: Vec::new(),
            prev: Vec::new(),
            now_bits: Vec::new(),
            was_bits: Vec::new(),
            plants: self.plants.clone(),
            slot_of: Vec::new(),
            by_stand: FxHashMap::default(),
            prev_plants: FxHashMap::default(),
            changes: self.changes.clone(),
            last_tick: self.last_tick,
            now_s: self.now_s,
            cache: PlantList::default(),
            cache_valid: false,
            scratch: Vec::new(),
            held: Vec::new(),
            hide: self.hide,
            pslots: Vec::new(),
            pslot_of: FxHashMap::default(),
            pfree: Vec::new(),
            num: Vec::new(),
            plant_slots: Vec::new(),
            slots_ready: false,
            whole: false,
        }
    }

    pub(super) fn new(cfg: PlantConfig, fade_s: f64, width: u32, height: u32, depth: u32) -> PlantTracker {
        let n = width as usize * height as usize * depth as usize;
        PlantTracker {
            cfg,
            fade_s: fade_s.max(0.0),
            width,
            height,
            cur: Vec::new(),
            prev: Vec::new(),
            now_bits: vec![0; n.div_ceil(64)],
            was_bits: vec![0; n.div_ceil(64)],
            plants: Vec::new(),
            slot_of: Vec::new(),
            by_stand: FxHashMap::default(),
            prev_plants: FxHashMap::default(),
            changes: FxHashMap::default(),
            last_tick: None,
            now_s: 0.0,
            cache: PlantList::default(),
            cache_valid: false,
            scratch: Vec::new(),
            held: Vec::new(),
            hide: None,
            pslots: Vec::new(),
            pslot_of: FxHashMap::default(),
            pfree: Vec::new(),
            num: Vec::new(),
            plant_slots: Vec::new(),
            slots_ready: false,
            whole: false,
        }
    }

    /// FINE-VOXEL trial: leave `species`' cells out of the list (`None`: draw every one).
    pub(super) fn set_hidden(&mut self, species: Option<cubarium_voxel_flora::Species>) {
        if self.hide != species {
            self.hide = species;
            self.cache_valid = false;
        }
    }

    /// FINE-VOXEL trial: this tick's plants, as the next list numbers them.
    pub(super) fn slots(&self) -> Vec<PlantSlot> {
        self.plants
            .iter()
            .enumerate()
            .skip(1)
            .map(|(k, p)| PlantSlot { stand: p.stand, species: p.species, plant: k as u32, root: p.root, top: p.top, fine: None })
            .collect()
    }

    /// A leaving cell's texel as it was stamped and the style it holds, while it shrinks:
    /// what the volume keeps at texture index `i` so the light it casts fades with its
    /// size, `None` for any other cell.
    pub(super) fn ghost(&self, i: u32) -> Option<(VoxelTexel, Option<StyleKey>)> {
        if !self.cfg.light_by_size {
            return None;
        }
        self.changes.get(&i).filter(|ch| ch.dying).map(|ch| (ch.texel, ch.key))
    }

    /// Every leaving cell's texture index (the full pack's overlay takes them).
    pub(super) fn ghost_cells(&self) -> impl Iterator<Item = u32> + '_ {
        let on = self.cfg.light_by_size;
        self.changes.iter().filter(move |(_, ch)| on && ch.dying).map(|(&i, _)| i)
    }

    /// The cells whose hold began or ended since the last call: the change-only pack
    /// composes them again.
    pub(super) fn take_held(&mut self, mut f: impl FnMut(u32)) {
        for i in self.held.drain(..) {
            f(i);
        }
    }

    /// Whether cell `i` (texture index) is arriving: its crown neighbours keep their edges
    /// toward it drawn, faded by its size ([`PlantTracker::lights`]), until it has grown.
    pub(super) fn arriving(&self, i: u32) -> bool {
        self.cfg.light_by_size && self.changes.get(&i).is_some_and(|ch| !ch.dying)
    }

    /// The crown cells beside a changing cell at `xyz` (left, right) whose outline edge faces
    /// it: crown cells of the same crown, as `Stands::crown_continues` reads it. Arriving
    /// (`leaving` none): from the stamped cell's own part. Leaving, from the last tick's
    /// texels (`master`) and the one it leaves with: the same stand, or the same style.
    fn edges(
        &self,
        flora: FloraView<'_>,
        stands: &Stands,
        xyz: [u32; 3],
        stand: Option<u64>,
        leaving: Option<(&[VoxelTexel], VoxelTexel)>,
    ) -> [u32; 2] {
        let [x, y, z] = xyz;
        let (w, h) = (self.width, self.height);
        let own = stands.at(i64::from(x), i64::from(y), z);
        [w - 1, 1].map(|dx| {
            let nx = (x + dx) % w;
            let p = stands.at(i64::from(nx), i64::from(y), z);
            let n = VoxelStaging::index(w, h, nx, y, z);
            let same = matches!(p, Part::Crown { .. })
                && match leaving {
                    None => stands.crown_continues(p, i64::from(x), y, z) && own != Part::None,
                    Some((master, texel)) => {
                        let was = master[n];
                        (matches!(was.part(), PART_CROWN | PART_CROWN_HEART) && was.style() == texel.style())
                            || (stand.is_some()
                                && stands
                                    .owner(i64::from(nx), y, z)
                                    .and_then(|o| flora.stands.get(o))
                                    .is_some_and(|s| Some(s.id) == stand))
                    }
                };
            if same { n as u32 } else { u32::MAX }
        })
    }

    /// Whether some cell is arriving or leaving.
    pub(super) fn changing(&self) -> bool {
        self.cfg.light_by_size && !self.changes.is_empty()
    }

    /// Each arriving or leaving cell's size at frame-clock `now` (seconds), as the plant pass
    /// draws it, and its crown neighbours ([`Change::edges`]): the weight its light (the AO
    /// crease and the sun's shadow it casts) takes, and one less it, the share of the
    /// neighbours' outline edge toward it drawn.
    pub(super) fn lights(&self, now: f64, mut f: impl FnMut(u32, f32, [u32; 2])) {
        if !self.cfg.light_by_size {
            return;
        }
        let grow = self.grow_s() as f32;
        for (&i, ch) in &self.changes {
            f(i, cell_scale((now - ch.time) as f32, 0.0, ch.dying, grow), ch.edges);
        }
    }

    fn grow_s(&self) -> f64 {
        self.cfg.grow_s.max(0.0)
    }

    /// When a cell of rank `rank` starts its change after a tick at `now`: arriving in
    /// order, leaving in reverse.
    fn moment(&self, now: f64, stand: Option<u64>, index: u32, rank: f32, leaving: bool) -> f64 {
        let window = (self.fade_s - self.grow_s()).max(0.0);
        let j = self.cfg.jitter.clamp(0.0, 1.0);
        let place = if leaving { 1.0 - f64::from(rank) } else { f64::from(rank) };
        now + window * ((1.0 - j) * place.clamp(0.0, 1.0) + j * draw(stand.unwrap_or(0), index))
    }

    /// This tick's plant cells from the rebuilt stands, and what arrives and leaves: call
    /// after the stands' rebuild and **before** the voxels are filled, while `master` still
    /// holds the last tick's texels (a leaving cell's) and `keyed` says which of them hold a
    /// palette slot. `now` is the frame clock's seconds at this tick.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn detect(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        stands: &Stands,
        master: &[VoxelTexel],
        keyed: impl Fn(usize) -> bool,
        palette: &mut Palette,
        tick: u64,
        now: f64,
    ) {
        self.now_s = now;
        let settle = match self.last_tick {
            None => true,
            Some(last) => tick < last || tick > last + SETTLE_GAP,
        };
        self.last_tick = Some(tick);
        // A change-only rebuild that moved nothing leaves every plant cell, its plant and its
        // owner as they were: most ticks. Gathering reads the stand grid at every plant
        // cell, scattered over the volume (2 ms a tick on the wide world).
        let (w, h) = (self.width, self.height);
        let now_bits = &self.now_bits;
        let plant_cell = |g: u32| {
            let (x, y, z) = stands.xyz(g);
            matches!(stands.at_index(g), Part::Trunk(_) | Part::Crown { .. })
                || bit(now_bits, VoxelStaging::index(w, h, x, y, z) as u32)
        };
        // Only a dirty cell that is, or was, a plant cell moves a plant (not a mark).
        let moved = settle || self.whole || !stands.incremental() || stands.dirty().iter().any(|&g| plant_cell(g));
        self.cache_valid &= !moved;
        // RB-PACK: a change-only rebuild's moves are gathered where they are (the stands'
        // dirty cells and the plants they belong to), not over every plant cell: the cells
        // that arrive and leave are then exactly those dirty cells that became or stopped
        // being plant cells.
        let delta = moved && !settle && !self.whole && stands.incremental() && self.slots_ready;
        let (mut arrived, mut departed) = (Vec::new(), Vec::new());
        if delta {
            lap!("plants");
            self.gather_delta(view, flora, stands, &mut arrived, &mut departed);
            lap!("plant gather");
        } else if moved {
            // The last tick's cells become `prev`; `now_bits` is cleared for this tick's.
            if self.slots_ready {
                // The change-only gather kept `now_bits` alone: clear the whole of `was_bits`.
                self.was_bits.fill(0);
            } else {
                for c in &self.prev {
                    set_bit(&mut self.was_bits, c.index, false);
                }
            }
            std::mem::swap(&mut self.prev, &mut self.cur);
            std::mem::swap(&mut self.was_bits, &mut self.now_bits);
            self.cur.clear();
            lap!("plants");
            self.gather(view, flora, stands);
            self.index_slots();
            lap!("plant gather");
        }
        if settle {
            for (i, ch) in self.changes.drain() {
                if let Some(key) = ch.key {
                    release_key(palette, &key);
                }
                if ch.dying {
                    self.held.push(i);
                }
                self.held.extend(ch.edges.iter().copied().filter(|&n| n != u32::MAX));
            }
        } else {
            let grow = self.grow_s();
            let as_f32 = |s: f64| s as f32;
            // Arrivals.
            let arrivals = if delta { arrived.len() } else if moved { self.cur.len() } else { 0 };
            for k in 0..arrivals {
                let c = if delta { arrived[k] } else { self.cur[k] };
                if !delta && bit(&self.was_bits, c.index) {
                    continue;
                }
                let start = match self.changes.get(&c.index) {
                    // Leaving still: back from the size it has.
                    Some(ch) if ch.dying => {
                        let s = cell_scale(as_f32(now - ch.time), 0.0, true, as_f32(grow));
                        if let Some(key) = ch.key {
                            release_key(palette, &key);
                        }
                        now - f64::from(unsmooth(s)) * grow
                    }
                    Some(ch) => ch.time,
                    None => self.moment(now, c.stand, c.index, c.rank, false),
                };
                self.changes.insert(
                    c.index,
                    Change {
                        dying: false,
                        time: start,
                        xyz: c.xyz,
                        texel: VoxelTexel::default(),
                        key: None,
                        stand: c.stand,
                        rec: PlantRec::default(),
                        weight: c.weight,
                        edges: self.edges(flora, stands, c.xyz, c.stand, None),
                    },
                );
            }
            // Departures.
            let departures = if delta { departed.len() } else if moved { self.prev.len() } else { 0 };
            for k in 0..departures {
                let c = if delta { departed[k] } else { self.prev[k] };
                if !delta && bit(&self.now_bits, c.index) {
                    continue;
                }
                let start = match self.changes.get(&c.index) {
                    Some(ch) if !ch.dying => {
                        let s = cell_scale(as_f32(now - ch.time), 0.0, false, as_f32(grow));
                        if s <= 0.0 {
                            // It never showed: it simply is not there.
                            self.changes.remove(&c.index);
                            continue;
                        }
                        now - f64::from(unsmooth(1.0 - s)) * grow
                    }
                    Some(ch) => ch.time,
                    None => self.moment(now, c.stand, c.index, c.rank, true),
                };
                let texel = master[c.index as usize];
                let key = if keyed(c.index as usize) {
                    palette.key(texel.style()).copied().inspect(|k| {
                        palette.acquire(k);
                    })
                } else {
                    None
                };
                let rec = c
                    .stand
                    .and_then(|s| self.prev_plants.get(&s))
                    .map_or(PlantRec::default(), |p| p.rec);
                self.changes.insert(
                    c.index,
                    Change {
                        dying: true,
                        time: start,
                        xyz: c.xyz,
                        texel,
                        key,
                        stand: c.stand,
                        rec,
                        weight: c.weight,
                        edges: if matches!(texel.part(), PART_CROWN | PART_CROWN_HEART) {
                            self.edges(flora, stands, c.xyz, c.stand, Some((master, texel)))
                        } else {
                            [u32::MAX; 2]
                        },
                    },
                );
                self.held.push(c.index);
            }
            // Changes done.
            let mut done = Vec::new();
            for (&i, ch) in &self.changes {
                if now >= ch.time + grow {
                    done.push(i);
                }
            }
            for i in done {
                if let Some(ch) = self.changes.remove(&i) {
                    if let Some(key) = ch.key {
                        release_key(palette, &key);
                    }
                    // A leaving cell's hold ends; an arrived cell's crown neighbours close
                    // their edges toward it again.
                    if ch.dying {
                        self.held.push(i);
                    }
                    self.held.extend(ch.edges.iter().copied().filter(|&n| n != u32::MAX));
                }
            }
        }
        if moved && !delta {
            self.prev_plants.clear();
            self.prev_plants.extend(self.plants[1..].iter().map(|p| (p.stand, *p)));
        }
    }

    /// Gather every plant cell at every move (`true`: the full pack's tracker), or only where
    /// the stands moved.
    pub(super) fn set_whole(&mut self, whole: bool) {
        self.whole = whole;
    }

    /// RB-PACK: the change-only gather's slots from a whole gather's plants and cells: each
    /// plant's slot is its number.
    fn index_slots(&mut self) {
        self.pslots.clear();
        self.pslot_of.clear();
        self.pfree.clear();
        self.pslots.extend(self.plants.iter().map(|&plant| PSlot { plant, cells: Vec::new(), live: true, k: None }));
        if let Some(p) = self.pslots.first_mut() {
            p.live = false;
        }
        for (k, p) in self.plants.iter().enumerate().skip(1) {
            self.pslot_of.insert(p.stand, k as u32);
        }
        for c in &mut self.cur {
            c.slot = c.plant;
            if c.plant != 0 {
                self.pslots[c.plant as usize].cells.push(c.g);
            }
        }
        self.num.clear();
        self.num.extend(0..self.pslots.len() as u32);
        self.plant_slots.clear();
        self.plant_slots.extend(0..self.pslots.len() as u32);
        self.slots_ready = true;
    }

    /// RB-PACK: **the change-only gather.** What [`PlantTracker::gather`] would make of this
    /// tick's stands, from last tick's and the stands' dirty cells (`Stands::dirty`, every
    /// cell whose claims moved: a cell can stop or start being a plant cell, or change its
    /// plant, only there). The plants owning a dirty cell, before or after, are made again
    /// from their cells (root, height, reach, sway, every cell's weights and place in the
    /// order); every other plant and its cells are as they were, its number aside: the
    /// plants are numbered again in their first cell's grid order, as the whole gather
    /// numbers them, so `cur`, `plants` and the list come out the same. `arrived` and
    /// `departed` are the dirty cells that became, and stopped being, plant cells (the
    /// departed as they were); `prev_plants` holds the plants they leave from as they were.
    fn gather_delta(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        stands: &Stands,
        arrived: &mut Vec<Cell>,
        departed: &mut Vec<Cell>,
    ) {
        let (w, h) = (self.width, self.height);
        let mut dirty: Vec<u32> = stands.dirty().to_vec();
        dirty.sort_unstable();
        dirty.dedup();
        self.prev_plants.clear();
        let mut affected: Vec<u32> = Vec::new();
        let mut aff = vec![false; self.pslots.len()];
        // RB-PACK-2 (Astra P2): the plants whose record before this gather is kept, apart
        // from `aff`: an earlier dirty cell newly a plant's sets `aff` for it, and its own
        // leaving cells later still need the record they leave with.
        let mut kept = vec![false; self.pslots.len()];
        // Each dirty cell: what it was and what it is.
        let mut news: Vec<(u32, Option<u32>, Option<u32>)> = Vec::with_capacity(dirty.len());
        for &g in &dirty {
            let old = self.cur.binary_search_by_key(&g, |c| c.g).ok().map(|p| self.cur[p]);
            if let Some(c) = old
                && c.slot != 0
            {
                let si = c.slot as usize;
                if !aff[si] {
                    aff[si] = true;
                    affected.push(c.slot);
                }
                if !kept[si] {
                    kept[si] = true;
                    let p = &self.pslots[si];
                    self.prev_plants.insert(p.plant.stand, p.plant);
                }
            }
            let new = if matches!(stands.at_index(g), Part::Trunk(_) | Part::Crown { .. }) {
                let (x, y, z) = stands.xyz(g);
                Some(match stands.owner(i64::from(x), y, z).filter(|&o| o < flora.stands.len()) {
                    Some(o) => {
                        let s = &flora.stands[o];
                        let slot = match self.pslot_of.get(&s.id) {
                            Some(&slot) => slot,
                            None => {
                                let plant = Plant {
                                    stand: s.id,
                                    species: s.species,
                                    rec: PlantRec::default(),
                                    root: [0; 3],
                                    top: 0,
                                    radius: 0.0,
                                };
                                let slot = match self.pfree.pop() {
                                    Some(slot) => {
                                        self.pslots[slot as usize] = PSlot { plant, cells: Vec::new(), live: true, k: None };
                                        slot
                                    }
                                    None => {
                                        self.pslots.push(PSlot { plant, cells: Vec::new(), live: true, k: None });
                                        self.num.push(0);
                                        (self.pslots.len() - 1) as u32
                                    }
                                };
                                self.pslot_of.insert(s.id, slot);
                                slot
                            }
                        };
                        if aff.len() <= slot as usize {
                            aff.resize(slot as usize + 1, false);
                        }
                        if !aff[slot as usize] {
                            aff[slot as usize] = true;
                            affected.push(slot);
                        }
                        self.pslots[slot as usize].k = Some(o);
                        slot
                    }
                    None => 0,
                })
            } else {
                None
            };
            if let Some(c) = old
                && new.is_none()
            {
                departed.push(c);
            }
            news.push((g, old.map(|c| c.slot), new));
        }
        // Each plant's cells.
        for &(g, old, new) in &news {
            if let Some(slot) = old.filter(|&s| s != 0) {
                let cells = &mut self.pslots[slot as usize].cells;
                if let Some(at) = cells.iter().position(|&c| c == g) {
                    cells.swap_remove(at);
                }
            }
            if let Some(slot) = new.filter(|&s| s != 0) {
                self.pslots[slot as usize].cells.push(g);
            }
        }
        // The plants made again: those left with no cell go; the rest from their cells.
        let ring = i64::from(w.max(1));
        let wrap = |dx: i64| (dx + ring / 2).rem_euclid(ring) - ring / 2;
        let mut fresh: Vec<Cell> = Vec::new();
        for &slot in &affected {
            let si = slot as usize;
            if self.pslots[si].cells.is_empty() {
                let stand = self.pslots[si].plant.stand;
                self.pslots[si].live = false;
                self.pslots[si].k = None;
                self.pslot_of.remove(&stand);
                self.pfree.push(slot);
                continue;
            }
            let k = self.pslots[si].k.take().or_else(|| {
                let (x, y, z) = stands.xyz(self.pslots[si].cells[0]);
                stands.owner(i64::from(x), y, z).filter(|&o| o < flora.stands.len())
            });
            // Its root where its stand is drawn now (a cell's owner is always found; else
            // the root it had).
            let was = self.pslots[si].plant;
            let mut p = Plant { top: 0, radius: 0.0, rec: PlantRec { x: was.rec.x, amp: 0.0, lag: 0.0 }, ..was };
            if let Some(k) = k {
                let st = &flora.stands[k];
                let site = drawn_site(view, flora, st);
                p.rec.x = site.x as f32;
                p.root = [i64::from(site.x), i64::from(site.y) + 1, i64::from(site.z)];
            }
            for &g in &self.pslots[si].cells {
                let (x, y, z) = stands.xyz(g);
                p.top = p.top.max(i64::from(y) - p.root[1]);
                let (dx, dz) = (wrap(i64::from(x) - p.root[0]), i64::from(z) - p.root[2]);
                p.radius = p.radius.max(((dx * dx + dz * dz) as f64).sqrt());
            }
            let height = (p.top + 1) as f64;
            p.rec.amp = self.cfg.tip_amplitude(height, p.species) as f32;
            p.rec.lag = (self.cfg.lag_s_per_voxel * height) as f32;
            self.pslots[si].plant = p;
            for &g in &self.pslots[si].cells {
                fresh.push(self.cell_of(stands, g, slot, Some(&p)));
            }
        }
        // The dirty plant cells no stand owns: plant 0.
        for &(g, _, new) in &news {
            if new == Some(0) {
                fresh.push(self.cell_of(stands, g, 0, None));
            }
        }
        fresh.sort_unstable_by_key(|c| c.g);
        for &(g, old, new) in &news {
            if old.is_none()
                && new.is_some()
                && let Ok(at) = fresh.binary_search_by_key(&g, |c| c.g)
            {
                arrived.push(fresh[at]);
            }
            let index = {
                let (x, y, z) = stands.xyz(g);
                VoxelStaging::index(w, h, x, y, z) as u32
            };
            set_bit(&mut self.now_bits, index, new.is_some());
        }
        // `cur` again, in grid order: the kept cells and the made ones merged.
        let old = std::mem::take(&mut self.cur);
        let mut cur = std::mem::take(&mut self.prev);
        cur.clear();
        cur.reserve(old.len() + fresh.len());
        let (mut di, mut fi) = (0, 0);
        for c in &old {
            while di < dirty.len() && dirty[di] < c.g {
                di += 1;
            }
            if (di < dirty.len() && dirty[di] == c.g) || (c.slot != 0 && aff[c.slot as usize]) {
                continue;
            }
            while fi < fresh.len() && fresh[fi].g < c.g {
                cur.push(fresh[fi]);
                fi += 1;
            }
            cur.push(*c);
        }
        cur.extend_from_slice(&fresh[fi..]);
        // Numbered again by their first cell's grid order, as the whole gather numbers them.
        for &slot in self.plant_slots.iter().chain(&affected) {
            self.num[slot as usize] = 0;
        }
        self.plants.truncate(1);
        self.plant_slots.truncate(1);
        for c in &mut cur {
            if c.slot == 0 {
                c.plant = 0;
                continue;
            }
            let n = &mut self.num[c.slot as usize];
            if *n == 0 {
                *n = self.plants.len() as u32;
                self.plants.push(self.pslots[c.slot as usize].plant);
                self.plant_slots.push(c.slot);
            }
            c.plant = *n;
        }
        self.by_stand.clear();
        self.cur = cur;
        self.prev = old;
        super::super::pack_timer::count!("#plants made", affected.len());
    }

    /// One plant cell at stand-grid index `g` of plant slot `slot` (`plant` its record; none
    /// for plant 0), as [`PlantTracker::gather`] makes it.
    fn cell_of(&self, stands: &Stands, g: u32, slot: u32, plant: Option<&Plant>) -> Cell {
        let (w, h) = (self.width, self.height);
        let ring = i64::from(w.max(1));
        let wrap = |dx: i64| (dx + ring / 2).rem_euclid(ring) - ring / 2;
        let (x, y, z) = stands.xyz(g);
        let index = VoxelStaging::index(w, h, x, y, z) as u32;
        let drape = matches!(stands.model_tag(stands.at_index(g)), Some(Tag::Drape(_)));
        let mut c = Cell {
            index,
            g,
            slot,
            xyz: [x, y, z],
            plant: 0,
            stand: plant.map(|p| p.stand),
            weight: 0.0,
            faces: pack_faces(0.0, 0.0, drape),
            drape,
            rank: 0.0,
        };
        if let Some(p) = plant {
            let hgt = i64::from(y) - p.root[1];
            c.weight = self.cfg.weight(hgt, p.top);
            c.faces = pack_faces(
                self.cfg.face_weight(hgt as f64 + 0.5, p.top),
                self.cfg.face_weight(hgt as f64 - 0.5, p.top),
                c.drape,
            );
            c.rank = match self.cfg.order {
                GrowOrder::RootUp => {
                    if p.top > 0 { (hgt.clamp(0, p.top) as f64 / p.top as f64) as f32 } else { 0.0 }
                }
                GrowOrder::CentreOut => {
                    let (dx, dz) = (wrap(i64::from(x) - p.root[0]), i64::from(z) - p.root[2]);
                    let r = ((dx * dx + dz * dz) as f64).sqrt();
                    if p.radius > 0.0 { (r / p.radius) as f32 } else { 0.0 }
                }
            };
        }
        c
    }



    /// The stamped plant cells, their plants and their weights and ranks.
    fn gather(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, stands: &Stands) {
        let (w, h) = (self.width, self.height);
        self.slot_of.clear();
        self.slot_of.resize(flora.stands.len(), u32::MAX);
        self.by_stand.clear();
        self.plants.clear();
        self.plants.push(Plant {
            stand: u64::MAX,
            species: cubarium_voxel_flora::Species::Glowcap,
            rec: PlantRec::default(),
            root: [0; 3],
            top: 0,
            radius: 0.0,
        });
        let ring = i64::from(w.max(1));
        let wrap = |dx: i64| (dx + ring / 2).rem_euclid(ring) - ring / 2;
        // In grid order: the grid and its owners are read front to back, not scattered.
        self.scratch.clear();
        self.scratch.extend(stands.stamped());
        self.scratch.sort_unstable();
        lap!("gather sort");
        for k in 0..self.scratch.len() {
            let g = self.scratch[k];
            if !matches!(stands.at_index(g), Part::Trunk(_) | Part::Crown { .. }) {
                continue;
            }
            let (x, y, z) = stands.xyz(g);
            let index = VoxelStaging::index(w, h, x, y, z) as u32;
            let (plant, stand) = match stands.owner(i64::from(x), y, z).filter(|&o| o < flora.stands.len()) {
                Some(o) => {
                    if self.slot_of[o] == u32::MAX {
                        let s = &flora.stands[o];
                        let site = drawn_site(view, flora, s);
                        self.slot_of[o] = self.plants.len() as u32;
                        self.by_stand.insert(s.id, self.plants.len() as u32);
                        self.plants.push(Plant {
                            stand: s.id,
                            species: s.species,
                            rec: PlantRec { x: site.x as f32, amp: 0.0, lag: 0.0 },
                            root: [i64::from(site.x), i64::from(site.y) + 1, i64::from(site.z)],
                            top: 0,
                            radius: 0.0,
                        });
                    }
                    let k = self.slot_of[o];
                    (k, Some(flora.stands[o].id))
                }
                None => (0, None),
            };
            if plant != 0 {
                let p = &mut self.plants[plant as usize];
                p.top = p.top.max(i64::from(y) - p.root[1]);
                let (dx, dz) = (wrap(i64::from(x) - p.root[0]), i64::from(z) - p.root[2]);
                p.radius = p.radius.max(((dx * dx + dz * dz) as f64).sqrt());
            }
            set_bit(&mut self.now_bits, index, true);
            let drape = matches!(stands.model_tag(stands.at_index(g)), Some(Tag::Drape(_)));
            self.cur.push(Cell { index, g, slot: plant, xyz: [x, y, z], plant, stand, weight: 0.0, faces: pack_faces(0.0, 0.0, drape), drape, rank: 0.0 });
        }
        lap!("gather cells");
        super::super::pack_timer::count!("#plant cells", self.cur.len());
        super::super::pack_timer::count!("#stamped", self.scratch.len());
        // Each plant's sway, each cell's share and place in the order.
        for p in self.plants.iter_mut().skip(1) {
            let height = (p.top + 1) as f64;
            p.rec.amp = self.cfg.tip_amplitude(height, p.species) as f32;
            p.rec.lag = (self.cfg.lag_s_per_voxel * height) as f32;
        }
        for c in &mut self.cur {
            if c.plant == 0 {
                continue;
            }
            let p = &self.plants[c.plant as usize];
            let hgt = i64::from(c.xyz[1]) - p.root[1];
            c.weight = self.cfg.weight(hgt, p.top);
            c.faces = pack_faces(
                self.cfg.face_weight(hgt as f64 + 0.5, p.top),
                self.cfg.face_weight(hgt as f64 - 0.5, p.top),
                c.drape,
            );
            c.rank = match self.cfg.order {
                GrowOrder::RootUp => {
                    if p.top > 0 { (hgt.clamp(0, p.top) as f64 / p.top as f64) as f32 } else { 0.0 }
                }
                GrowOrder::CentreOut => {
                    let (dx, dz) = (wrap(i64::from(c.xyz[0]) - p.root[0]), i64::from(c.xyz[2]) - p.root[2]);
                    let r = ((dx * dx + dz * dz) as f64).sqrt();
                    if p.radius > 0.0 { (r / p.radius) as f32 } else { 0.0 }
                }
            };
        }
    }

    /// Write the tick's list: every plant cell, and every leaving cell with its texel. `full`: the fill packed in full, which reset the palette, so the
    /// leaving cells take their styles' slots again.
    pub(super) fn build(&mut self, palette: &mut Palette, full: bool, list: &mut PlantList) {
        if self.cache_valid && self.changes.is_empty() {
            list.clone_from(&self.cache);
            list.epoch = self.now_s;
            return;
        }
        let epoch = self.now_s;
        list.cells.clear();
        list.plants.clear();
        list.plants.extend(self.plants.iter().map(|p| p.rec));
        list.epoch = epoch;
        let grow = self.grow_s();
        let mut settled_at = f64::NEG_INFINITY;
        for c in &self.cur {
            if self.hide.is_some() && c.plant != 0 && Some(self.plants[c.plant as usize].species) == self.hide {
                continue;
            }
            let time = match self.changes.get(&c.index) {
                Some(ch) if !ch.dying => {
                    settled_at = settled_at.max(ch.time + grow);
                    (ch.time - epoch) as f32
                }
                _ => SETTLED,
            };
            // A cell in the volume draws the volume's texel; only a leaving one carries its
            // own. The others carry their faces' weights in its place.
            list.cells.push(pack_cell(c.xyz, c.plant, c.weight, false, time, c.faces));
        }
        let mut ghosts: FxHashMap<u64, u32> = FxHashMap::default();
        let (ready, pslot_of, num, by_stand) = (self.slots_ready, &self.pslot_of, &self.num, &self.by_stand);
        let plant_of = |id: u64| -> Option<u32> {
            if ready {
                pslot_of.get(&id).map(|&slot| num[slot as usize]).filter(|&n| n != 0)
            } else {
                by_stand.get(&id).copied()
            }
        };
        for ch in self.changes.values_mut().filter(|ch| ch.dying) {
            if full && let Some(key) = &ch.key {
                // The palette started again: hold the style anew, at whatever slot it has.
                ch.texel.0[3] = palette.acquire(key).unwrap_or(0);
            }
            let plant = match ch.stand {
                None => 0,
                Some(s) => match plant_of(s) {
                    Some(k) => k,
                    None => *ghosts.entry(s).or_insert_with(|| {
                        list.plants.push(ch.rec);
                        (list.plants.len() - 1) as u32
                    }),
                },
            };
            settled_at = settled_at.max(ch.time + grow);
            list.cells.push(pack_cell(
                ch.xyz,
                plant,
                ch.weight,
                true,
                (ch.time - epoch) as f32,
                u32::from_le_bytes(ch.texel.0),
            ));
        }
        list.settled_at = settled_at;
        if self.changes.is_empty() {
            self.cache.clone_from(list);
            self.cache_valid = true;
        } else {
            self.cache_valid = false;
        }
    }
}

fn release_key(palette: &mut Palette, key: &StyleKey) {
    if let Some(slot) = palette.find(key) {
        palette.release(slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_gpu::plants::{SETTLED, cell_scale, unpack_cell};
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};

    const FADE: f64 = 2.0;
    const GROW: f64 = 0.4;

    struct Rig {
        world: World,
        flora: Flora,
        stands: Stands,
        tracker: PlantTracker,
        palette: Palette,
        master: Vec<VoxelTexel>,
        list: PlantList,
    }

    impl Rig {
        fn new(cfg: PlantConfig) -> Rig {
            let c = Config { width: 24, height: 32, depth: 8, ..Config::default() };
            let mut world = World::empty(c.clone());
            for x in 0..i64::from(c.width) {
                for z in 0..c.depth {
                    world.apply(Command::SetMaterial { x, y: 0, z, material: Material::Soil });
                }
            }
            let fc = FloraConfig::default();
            let mut flora = Flora::new(fc.clone());
            let wood = fc.species(Species::Vaulttree).wood_max;
            assert!(flora.apply(&world, FloraCommand::Seed { x: 12, z: 4, species: Species::Vaulttree, wood }));
            let mut stands = Stands::empty(c.width, c.height, c.depth);
            stands.track_owners();
            let n = (c.width * c.height * c.depth) as usize;
            Rig {
                tracker: PlantTracker::new(cfg, FADE, c.width, c.height, c.depth),
                world,
                flora,
                stands,
                palette: Palette::new(),
                master: vec![VoxelTexel::default(); n],
                list: PlantList::default(),
            }
        }

        /// One tick at `now`, the stand there or not; the list's cells as (height, absolute
        /// time, dying, weight).
        fn tick(&mut self, tick: u64, now: f64, present: bool) -> Vec<(u32, f64, bool, f32)> {
            let view = self.world.view();
            let fv = self.flora.view();
            let none = FloraView { stands: (&[]).into(), ..fv };
            let fv = if present { fv } else { none };
            self.stands.rebuild(&view, fv);
            self.tracker.detect(&view, fv, &self.stands, &self.master, |_| false, &mut self.palette, tick, now);
            self.tracker.build(&mut self.palette, false, &mut self.list);
            let epoch = self.list.epoch;
            self.list
                .cells
                .iter()
                .map(|&c| {
                    let (xyz, _, w, dying, t) = unpack_cell(c);
                    let abs = if t == SETTLED { f64::NEG_INFINITY } else { epoch + f64::from(t) };
                    (xyz[1], abs, dying, w)
                })
                .collect()
        }
    }

    fn still_order() -> PlantConfig {
        PlantConfig { jitter: 0.0, grow_s: GROW, ..PlantConfig::default() }
    }

    fn scale(at: f64, t: f64, dying: bool) -> f32 {
        cell_scale((at - t) as f32, 0.0, dying, GROW as f32)
    }

    #[test]
    fn the_first_tick_shows_every_cell_as_it_stands() {
        let mut r = Rig::new(still_order());
        let cells = r.tick(1, 10.0, true);
        assert!(cells.len() > 4, "a vaulttree of several cells");
        assert!(cells.iter().all(|c| c.1 == f64::NEG_INFINITY && !c.2), "nothing grows in on a world's first tick");
    }

    #[test]
    fn an_arriving_plant_grows_in_from_the_root_up_and_is_whole_at_the_end() {
        let mut r = Rig::new(still_order());
        assert!(r.tick(1, 0.0, false).is_empty());
        let cells = r.tick(2, 0.05, true);
        assert!(cells.iter().all(|c| c.1 >= 0.05 && !c.2), "every cell arrives, from the tick on");
        // Root up: a higher cell never starts before a lower one; the lowest first.
        let mut by_h = cells.clone();
        by_h.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        for w in by_h.windows(2) {
            assert!(w[1].1 >= w[0].1 - 1e-6, "h {} starts at {} before h {} at {}", w[1].0, w[1].1, w[0].0, w[0].1);
        }
        assert!(by_h.last().unwrap().1 > by_h[0].1, "the top waits for the root");
        // Mid-change some voxels are whole and some not yet there; at the end all whole.
        let mid = 0.05 + FADE / 2.0;
        let shown: Vec<f32> = cells.iter().map(|c| scale(mid, c.1, false)).collect();
        assert!(shown.iter().any(|&s| s == 1.0) && shown.iter().any(|&s| s < 1.0), "partial mid-change: {shown:?}");
        assert!(cells.iter().all(|c| scale(0.05 + FADE + 1e-3, c.1, false) == 1.0), "whole after foliage_fade_s");
        assert!((r.list.settled_at - (0.05 + FADE)).abs() < 1e-3, "moving until {}", r.list.settled_at);
    }

    #[test]
    fn a_leaving_plant_shrinks_from_the_top_down_and_is_then_gone() {
        let mut r = Rig::new(still_order());
        let whole = r.tick(1, 0.0, true).len();
        let cells = r.tick(2, 1.0, false);
        assert_eq!(cells.len(), whole, "every cell still drawn, leaving");
        assert!(cells.iter().all(|c| c.2), "all leaving");
        let mut by_h = cells.clone();
        by_h.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)));
        for w in by_h.windows(2) {
            assert!(w[1].1 <= w[0].1 + 1e-6, "top first: h {} at {} after h {} at {}", w[1].0, w[1].1, w[0].0, w[0].1);
        }
        assert!(cells.iter().all(|c| scale(1.0 + FADE + 1e-3, c.1, true) == 0.0), "gone after foliage_fade_s");
        assert!(r.tick(3, 1.0 + FADE + 0.1, false).is_empty(), "and out of the list");
    }

    #[test]
    fn a_change_reversed_half_way_goes_back_from_the_size_it_has() {
        let mut r = Rig::new(still_order());
        r.tick(1, 0.0, false);
        r.tick(2, 0.0, true);
        let at = 1.0;
        let key = |c: &[u32; 4]| unpack_cell(*c).0;
        let arriving: FxHashMap<[u32; 3], f64> = r
            .list
            .cells
            .iter()
            .map(|c| (key(c), r.list.epoch + f64::from(unpack_cell(*c).4)))
            .collect();
        let shown = arriving.values().filter(|&&t| scale(at, t, false) > 0.0).count();
        r.tick(3, at, false);
        // Each cell that had begun leaves from the size it had; one not begun is gone.
        assert_eq!(r.list.cells.len(), shown, "the cells that had begun to show");
        assert!(shown > 0 && shown < arriving.len(), "reversed mid-change");
        for c in &r.list.cells {
            let (xyz, _, _, dying, t) = unpack_cell(*c);
            assert!(dying);
            let was = scale(at, arriving[&xyz], false);
            let now = scale(at, r.list.epoch + f64::from(t), true);
            assert!((was - now).abs() < 1e-3, "{xyz:?} at {was} jumped to {now}");
            assert!(scale(at + 0.05, r.list.epoch + f64::from(t), true) < now, "and shrinks from there");
        }
    }

    #[test]
    fn the_root_never_moves_and_a_cell_moves_more_the_higher_it_is() {
        let mut r = Rig::new(still_order());
        let cells = r.tick(1, 0.0, true);
        let root = cells.iter().map(|c| c.0).min().unwrap();
        for c in &cells {
            if c.0 == root {
                assert_eq!(c.3, 0.0, "a root cell's weight");
            }
            for d in &cells {
                if d.0 > c.0 {
                    assert!(d.3 > c.3, "h {} weight {} vs h {} weight {}", d.0, d.3, c.0, c.3);
                }
            }
        }
        assert!(r.list.plants.iter().skip(1).any(|p| p.amp > 0.0), "the tree sways");
        assert_eq!(r.list.plants[0].amp, 0.0, "plant 0 is still");
    }

    /// Every cell's size from `lights` at `now`, by texture index, and the edge neighbours.
    fn lights_at(t: &PlantTracker, now: f64) -> (FxHashMap<u32, f32>, Vec<(u32, u32)>) {
        let (mut sizes, mut edges) = (FxHashMap::default(), Vec::new());
        t.lights(now, |i, s, e| {
            sizes.insert(i, s);
            edges.extend(e.iter().filter(|&&n| n != u32::MAX).map(|&n| (i, n)));
        });
        (sizes, edges)
    }

    fn held(t: &mut PlantTracker) -> Vec<u32> {
        let mut v = Vec::new();
        t.take_held(|i| v.push(i));
        v.sort_unstable();
        v.dedup();
        v
    }

    /// CELL-SHRINK: a leaving cell stays held (its texel, for the volume) from the tick it
    /// leaves until it has shrunk, the packer is told when the hold begins and ends, and the
    /// weight of its light follows its drawn size down without a step.
    #[test]
    fn a_leaving_cell_is_held_while_it_shrinks_and_its_light_follows_its_size() {
        let mut r = Rig::new(still_order());
        r.tick(1, 0.0, true);
        assert!(held(&mut r.tracker).is_empty(), "nothing is held on a world's first tick");
        r.tick(2, 1.0, false);
        let mut ghosts: Vec<u32> = r.tracker.ghost_cells().collect();
        ghosts.sort_unstable();
        assert!(!ghosts.is_empty() && ghosts.iter().all(|&i| r.tracker.ghost(i).is_some()));
        assert_eq!(held(&mut r.tracker), ghosts, "each hold begins at the tick it leaves");
        // Frame by frame, each cell's weight is the size the plant pass draws, and moves no
        // faster than the grow-in's own ease allows.
        let dt = 1.0 / 60.0;
        let mut before = lights_at(&r.tracker, 1.0).0;
        assert!(before.values().all(|&s| s == 1.0), "whole at the tick");
        let mut t = 1.0;
        while t < 1.0 + FADE {
            t += dt;
            let now = lights_at(&r.tracker, t).0;
            for (i, &s) in &now {
                assert!((s - before[i]).abs() <= 1.5 * dt as f32 / GROW as f32 + 1e-4, "cell {i} steps at {t}");
            }
            before = now;
        }
        assert!(before.values().all(|&s| s == 0.0), "shrunk away by foliage_fade_s");
        r.tick(3, 1.0 + FADE + 0.01, false);
        assert_eq!(r.tracker.ghost_cells().count(), 0, "no hold once shrunk");
        assert_eq!(held(&mut r.tracker), ghosts, "and the packer hears each hold end");
        assert!(!r.tracker.changing());
    }

    /// Off, nothing is held and no cell carries a weight: the light comes and goes at the tick.
    #[test]
    fn without_light_by_size_nothing_is_held_or_weighted() {
        let mut r = Rig::new(PlantConfig { light_by_size: false, ..still_order() });
        r.tick(1, 0.0, true);
        r.tick(2, 1.0, false);
        assert!(r.list.cells.iter().any(|&c| unpack_cell(c).3), "the cells still shrink in the plant pass");
        assert_eq!(r.tracker.ghost_cells().count(), 0);
        assert!(!r.tracker.changing() && lights_at(&r.tracker, 1.5).0.is_empty());
    }

    /// An arriving cell's light grows from nothing; the crown cells beside it of its crown are
    /// named, so their edge toward it fades out as it grows, and are recomposed once it has.
    #[test]
    fn an_arriving_cell_names_its_crown_neighbours_and_releases_them_when_grown() {
        let mut r = Rig::new(still_order());
        r.tick(1, 0.0, false);
        r.tick(2, 0.05, true);
        let (w, h) = (24u32, 32u32);
        let xyz = |i: u32| (i % w, (i / w) % h, i / (w * h));
        let (sizes, edges) = lights_at(&r.tracker, 0.05);
        assert!(!sizes.is_empty() && sizes.values().all(|&s| s == 0.0), "nothing shown at the tick");
        assert!(sizes.keys().all(|&i| r.tracker.arriving(i)));
        assert!(!edges.is_empty(), "a vaulttree's crown has cells side by side");
        for &(c, n) in &edges {
            let ((cx, cy, cz), (nx, ny, nz)) = (xyz(c), xyz(n));
            assert!((cy, cz) == (ny, nz) && ((nx + 1) % w == cx || (cx + 1) % w == nx), "{c} beside {n}");
            assert!(matches!(r.stands.at(i64::from(nx), i64::from(ny), nz), Part::Crown { .. }), "a crown cell");
        }
        held(&mut r.tracker);
        r.tick(3, 0.05 + FADE + 0.01, true);
        assert!(sizes.keys().all(|&i| !r.tracker.arriving(i)), "grown");
        let after = held(&mut r.tracker);
        assert!(edges.iter().all(|(_, n)| after.binary_search(n).is_ok()), "each neighbour recomposed");
    }

    /// GROUNDCOVER-4 (GC4-TESTS): a ground-cover tuft is a plant to the tracker, so cover
    /// crossing a face's draw never pops it: the tuft that appears arrives, nothing of it
    /// shown at the tick and whole after `foliage_fade_s`; the tuft that goes leaves, still
    /// shown at the tick and gone after the fade. Catches tuft cells drawn whole the tick
    /// they appear or dropped the tick they go (no owner, or not tracked as plant cells).
    #[test]
    fn a_ground_cover_tuft_grows_in_when_cover_reaches_its_face_and_shrinks_out_when_it_leaves() {
        use crate::voxel::tufts::Tufts;
        use cubarium_voxel_flora::{CoverStock, FieldCell, GroundCover, Site};
        let c = Config { width: 24, height: 32, depth: 8, ..Config::default() };
        let mut world = World::empty(c.clone());
        for x in 0..i64::from(c.width) {
            for z in 0..c.depth {
                world.apply(Command::SetMaterial { x, y: 0, z, material: Material::Soil });
            }
        }
        let flora = Flora::new(FloraConfig { step_every: 1, ..FloraConfig::default() });
        let field = |cover: f64| -> GroundCover {
            let stock = CoverStock {
                species: Species::Springturf,
                cover,
                wood: 0.5 * cover,
                foliage: 0.5 * cover,
                reserve: 0.0,
                mineral: 0.0,
                aeration_stress: 0.0,
                cured: false,
                dry_s: 0.0,
                defence: 0.0,
                light: 0.0,
                moisture: 1.0,
                water_m3: 0.0,
                parcel: 0.0,
            };
            let cell = FieldCell { site: Site { x: 12, y: 0, z: 4 }, faces: 1, stocks: vec![stock] };
            // The field's cells are saved compact (SAVE-FORMAT): built as their bytes.
            let cells = cubarium_voxel::statecodec::compact::encode(&vec![cell]);
            serde_json::from_value(serde_json::json!({ "cells": cells })).expect("a field")
        };
        let mut stands = Stands::empty(c.width, c.height, c.depth);
        stands.track_owners();
        let mut tracker = PlantTracker::new(still_order(), FADE, c.width, c.height, c.depth);
        let mut palette = Palette::new();
        let master = vec![VoxelTexel::default(); (c.width * c.height * c.depth) as usize];
        let mut list = PlantList::default();
        let mut tufts = Tufts::default();
        let view = world.view();
        let mut tick = |t: u64, now: f64, cover: f64| -> Vec<(f64, bool)> {
            let f = field(cover);
            let fv = tufts.view(FloraView { field: &f, ..flora.view() }, c.width, c.depth);
            stands.rebuild(&view, fv);
            tracker.detect(&view, fv, &stands, &master, |_| false, &mut palette, t, now);
            tracker.build(&mut palette, false, &mut list);
            let epoch = list.epoch;
            list.cells
                .iter()
                .map(|&cell| {
                    let (_, _, _, dying, at) = unpack_cell(cell);
                    (if at == SETTLED { f64::NEG_INFINITY } else { epoch + f64::from(at) }, dying)
                })
                .collect()
        };

        assert!(tick(1, 0.0, 0.0).is_empty(), "bare: no tuft");
        let t0 = 0.05;
        let arriving = tick(2, t0, 1.0);
        assert!(!arriving.is_empty(), "full cover: the tuft is drawn");
        assert!(arriving.iter().all(|&(at, dying)| !dying && at >= t0), "every cell arrives, from the tick on");
        assert!(arriving.iter().all(|&(at, _)| scale(t0, at, false) == 0.0), "nothing of it shown at the tick");
        assert!(arriving.iter().all(|&(at, _)| scale(t0 + FADE + 1e-3, at, false) == 1.0), "whole after the fade");

        let t1 = 5.0;
        tick(3, t0 + FADE + 0.1, 1.0);
        let leaving = tick(4, t1, 0.0);
        assert_eq!(leaving.len(), arriving.len(), "every cell still drawn, leaving");
        assert!(leaving.iter().all(|&(at, dying)| dying && at >= t1), "every cell leaves, from the tick on");
        assert!(leaving.iter().all(|&(at, _)| scale(t1, at, true) == 1.0), "all of it still shown at the tick");
        assert!(leaving.iter().all(|&(at, _)| scale(t1 + FADE + 1e-3, at, true) == 0.0), "gone after the fade");
    }

    /// RB-PACK-2 (Astra P2): the change-only gather keeps the record of every plant a cell
    /// leaves, even when an earlier dirty cell (in grid order) has just become that same
    /// plant's. A stand that grows gains crown cells in columns before those where its old
    /// crown leaves, then goes while those leave: at each tick the change-only tracker's list,
    /// each cell's place, plant record and leaving flag, is the whole gather's.
    #[test]
    fn a_plant_that_gains_a_cell_before_it_loses_others_keeps_their_record_through_its_removal() {
        use cubarium_voxel_flora::Stand;
        let mut r = Rig::new(still_order());
        r.stands.set_incremental(true);
        let c = r.world.view().config.clone();
        let (w, h, d) = (c.width, c.height, c.depth);
        let mut whole = PlantTracker::new(still_order(), FADE, w, h, d);
        whole.set_whole(true);
        let (mut wpal, mut wlist) = (Palette::new(), PlantList::default());
        type Row = ([u32; 3], [u32; 3], bool);
        let rows = |list: &PlantList| -> Vec<Row> {
            let mut v: Vec<Row> = list
                .cells
                .iter()
                .map(|&c| {
                    let (xyz, plant, _, dying, _) = unpack_cell(c);
                    let p = list.plants.get(plant as usize).copied().unwrap_or_default();
                    (xyz, [p.x.to_bits(), p.amp.to_bits(), p.lag.to_bits()], dying)
                })
                .collect();
            v.sort_unstable();
            v
        };
        let mut step = |r: &mut Rig, tick: u64, now: f64, stands: &[Stand], what: &str| -> Vec<Row> {
            let view = r.world.view();
            let fv = FloraView { stands: stands.into(), ..r.flora.view() };
            r.stands.rebuild(&view, fv);
            r.tracker.detect(&view, fv, &r.stands, &r.master, |_| false, &mut r.palette, tick, now);
            whole.detect(&view, fv, &r.stands, &r.master, |_| false, &mut wpal, tick, now);
            r.tracker.build(&mut r.palette, false, &mut r.list);
            whole.build(&mut wpal, false, &mut wlist);
            let (a, b) = (rows(&r.list), rows(&wlist));
            assert_eq!(a, b, "{what}: the change-only gather's list, the whole gather's");
            a
        };
        let mut stand = r.flora.view().stands[0];
        let wood = stand.wood;
        stand.wood = 0.4 * wood;
        let small = step(&mut r, 1, 0.0, &[stand], "planted small");
        stand.wood = wood;
        let grown = step(&mut r, 2, 0.05, &[stand], "grown");
        // The fixture is the case: in grid order (column by column, `z` then `x`, then up) a
        // cell arrives before one that leaves.
        let g = |c: [u32; 3]| (c[2], c[0], c[1]);
        let left: Vec<[u32; 3]> = grown.iter().filter(|c| c.2).map(|c| c.0).collect();
        assert!(!left.is_empty(), "fixture: the growth leaves cells");
        assert!(
            grown.iter().any(|c| !c.2 && !small.iter().any(|t| t.0 == c.0) && left.iter().any(|&l| g(l) > g(c.0))),
            "fixture: a cell arrives before one that leaves"
        );
        let leaving = step(&mut r, 3, 0.1, &[], "removed while the growth's cells still leave");
        assert!(leaving.iter().all(|c| c.2 && c.1 != [0; 3]), "every cell leaving with its plant's record");
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for PlantTracker {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "cur"), &self.cur);
        r.vec(&child(path, "prev"), &self.prev);
        r.vec(&child(path, "now_bits"), &self.now_bits);
        r.vec(&child(path, "was_bits"), &self.was_bits);
        r.vec(&child(path, "plants"), &self.plants);
        r.vec(&child(path, "slot_of"), &self.slot_of);
        r.vec(&child(path, "scratch"), &self.scratch);
        r.vec(&child(path, "held"), &self.held);
        crate::memory::map(
            r,
            &child(path, "by_stand.payload_lower_bound"),
            &self.by_stand,
        );
        crate::memory::map(
            r,
            &child(path, "prev_plants.payload_lower_bound"),
            &self.prev_plants,
        );
        crate::memory::map(
            r,
            &child(path, "changes.payload_lower_bound"),
            &self.changes,
        );
        r.vec(&child(path, "cache.cells"), &self.cache.cells);
        r.vec(&child(path, "cache.plants"), &self.cache.plants);
    }
}
