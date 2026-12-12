//! **Soil water as buckets** (WATER-TABLE (b), 2026-10-18): pore water is held per
//! **(soil column, soil run, layer)**, not per voxel.
//!
//! # The geometry
//!
//! A **soil run** is a maximal vertical run of cells of one porous material (pore capacity
//! above zero) in one column: a column can hold several (soil over rock is two runs; an
//! overhang or a ring structure stacks runs with void between them), so the buckets are per
//! (column, run), never per column. Runs are found from `material` alone and rebuilt per
//! column when a terrain edit touches it.
//!
//! Each run is cut into **layers** counted down from its top row: the first holds
//! [`crate::Config::soil_layer_first_rows`] rows, the second as many again, and every
//! deeper one [`crate::Config::soil_layer_growth`] times the one above, up to
//! [`crate::Config::soil_layer_max`] layers, the last taking every row below. With the
//! defaults that is 1, 1, 2, 4, 8 rows and then the rest: the rows a viewer sees wet and dry
//! after a shower, and the rows the small plants root in, keep their own buckets, while the
//! depth nobody sees or drinks from is one bucket. Water inside a layer is uniform: every
//! row of it reads the layer's fill. That is the "wet on top, dry below" band kept sharp
//! where it lives (the first rows) without a stored front: a wetting front is the boundary
//! between a wet thin layer and a dry one under it, and it blurs only once it has gone
//! deeper than the layer it is in.
//!
//! # The saturated zone
//!
//! Rows `0..sat_rows` of every **permeable** run are full by rule (WATER-TABLE (a)): their
//! water is not in any layer, it is `rows · capacity · voxel` counted implicitly, and a layer
//! holds only its rows above that floor. The water table moves water between the aquifer
//! and the layers only when its head crosses a row ([`crate::water::water_table`]).
//!
//! # The index
//!
//! Buckets live on their own index — soil columns, then runs, then layers, each a compact
//! list with offsets — not in voxel order, so the voxel-indexed reads go through
//! [`Soil::fill`] (`VoxelView::pore`), the one read function every consumer uses. Today a
//! soil column is one terrain column.

use serde::{Deserialize, Serialize};

use crate::{Config, Material, material::Materials};

/// The most layers a run may be cut into: what [`crate::Config::soil_layer_max`] is capped at.
/// Every run keeps this many slots, so a run growing a layer moves nothing else.
pub const MAX_LAYERS: usize = 8;

/// How a run is cut into layers, from the config's three knobs.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layering {
    /// Rows in the top layer.
    pub first: u32,
    /// Each layer below the second is this many times the one above.
    pub growth: f64,
    /// Layers per run; the last takes every row below.
    pub max: u32,
}

impl Layering {
    pub fn of(c: &Config) -> Layering {
        Layering {
            first: c.soil_layer_first_rows.max(1),
            growth: c.soil_layer_growth.max(1.0),
            max: c.soil_layer_max.clamp(1, MAX_LAYERS as u32),
        }
    }

    /// The depth (rows from a run's top) each layer ends at, exclusive: layer `k` covers
    /// depths `bounds[k - 1]..bounds[k]`. Past `max` the entries are `u32::MAX`, and the last
    /// layer of `max` is unbounded too.
    fn bounds(&self) -> [u32; MAX_LAYERS] {
        let mut out = [u32::MAX; MAX_LAYERS];
        let mut depth: u64 = 0;
        for (k, slot) in out.iter_mut().enumerate().take(self.max as usize - 1) {
            let rows = if k == 0 {
                f64::from(self.first)
            } else {
                f64::from(self.first) * self.growth.powi(k as i32 - 1)
            };
            depth += (rows.round().max(1.0)).min(f64::from(u32::MAX)) as u64;
            *slot = depth.min(u64::from(u32::MAX)) as u32;
        }
        out
    }
}

impl Default for Layering {
    fn default() -> Layering {
        Layering::of(&Config::default())
    }
}

/// One soil run's geometry: rows `lo..=hi` of one column, all of `material`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub lo: u16,
    pub hi: u16,
    pub material: Material,
}

impl Run {
    #[inline]
    fn rows(&self) -> u32 {
        u32::from(self.hi - self.lo) + 1
    }
}

/// One run's slot: its geometry, how many layers it is cut into, whether it holds water
/// over field capacity (a cache drainage reads), and each layer's water.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct Slot {
    pub(crate) run: Run,
    pub(crate) layers: u8,
    /// **A cache**: some layer holds water over its field capacity.
    #[serde(skip)]
    pub(crate) drainable: bool,
    /// Pore water in each layer's unsaturated rows, m³; top layer first.
    pub(crate) water: [f64; MAX_LAYERS],
}

impl PartialEq for Slot {
    fn eq(&self, o: &Self) -> bool {
        self.run == o.run && self.layers == o.layers && self.water == o.water
    }
}

/// Slots every column has at least, so an edit that adds a run to a column with one or none
/// (the common case, a fixture built cell by cell) rewrites only that column. A layout
/// constant, not a knob.
const SPARE_SLOTS: usize = 2;

const EMPTY_SLOT: Slot = Slot {
    run: Run { lo: 0, hi: 0, material: Material::Air },
    layers: 0,
    drainable: false,
    water: [0.0; MAX_LAYERS],
};

/// The bucket store. State: its water (and the saturated rows) is the world's pore water.
///
/// Each soil column owns a fixed range of run slots (`col_start`), of which it uses the
/// first `col_len`: a terrain edit rewrites its own column's slots and moves nothing else,
/// unless the column needs more runs than it has slots, when the whole layout is laid out
/// again with room to spare.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Soil {
    /// The grid it was built for: columns `width × depth`, `height` rows, one voxel's m³.
    width: u32,
    depth: u32,
    height: u32,
    voxel: f64,
    layering: Layering,
    bounds: [u32; MAX_LAYERS],
    /// Per soil column `c`, its slots are `slots[col_start[c]..col_start[c + 1]]`, of which
    /// the first `col_len[c]` hold its runs, lowest first.
    col_start: Vec<u32>,
    col_len: Vec<u16>,
    slots: Vec<Slot>,
    /// Rows `0..sat_rows` of every permeable run are full by rule.
    pub(crate) sat_rows: u32,
    /// **A cache, not state:** the change journal of the pore water
    /// ([`crate::water_journal`]): every bucket write marks the rows of its layer in its
    /// column; a move of the saturated zone marks everything. Not serialized; a clone or a
    /// rebuilt store starts a fresh one, and [`Soil::clone_from`] keeps its own (the lend's
    /// restore copies back values the world already held).
    #[serde(skip)]
    journal: crate::water_journal::WaterJournal,
}

impl Clone for Soil {
    fn clone(&self) -> Soil {
        let mut out = Soil::default();
        out.clone_from(self);
        out
    }

    /// Field by field, reusing this store's allocations: the overlapped tick copies a
    /// world's buckets back every tick.
    fn clone_from(&mut self, src: &Soil) {
        self.width = src.width;
        self.depth = src.depth;
        self.height = src.height;
        self.voxel = src.voxel;
        self.layering = src.layering;
        self.bounds = src.bounds;
        self.col_start.clone_from(&src.col_start);
        self.col_len.clone_from(&src.col_len);
        self.slots.clone_from(&src.slots);
        self.sat_rows = src.sat_rows;
    }
}

impl Default for Soil {
    fn default() -> Soil {
        let layering = Layering::default();
        Soil {
            width: 0,
            depth: 0,
            height: 0,
            voxel: 0.0,
            layering,
            bounds: layering.bounds(),
            col_start: vec![0],
            col_len: Vec::new(),
            slots: Vec::new(),
            sat_rows: 0,
            journal: Default::default(),
        }
    }
}

/// **The soil as the world's named save writes it** (WORLD-SAVE, [`crate::snapshot`]): every
/// field by name, the per-column and per-run arrays compact
/// ([`crate::statecodec::compact`]: a change to their element types is a bump). The
/// positional form ([`Soil`]'s own derive) stays for the schema-29 converter and `water.bin`.
#[derive(Serialize)]
pub(crate) struct SavedOut<'a> {
    width: u32,
    depth: u32,
    height: u32,
    voxel: f64,
    layering: Layering,
    bounds: [u32; MAX_LAYERS],
    #[serde(with = "crate::statecodec::compact")]
    col_start: &'a Vec<u32>,
    #[serde(with = "crate::statecodec::compact")]
    col_len: &'a Vec<u16>,
    #[serde(with = "crate::statecodec::compact")]
    slots: &'a Vec<Slot>,
    sat_rows: u32,
}

/// [`SavedOut`] read back. A field added here takes `#[serde(default)]`.
#[derive(Deserialize)]
pub(crate) struct SavedIn {
    width: u32,
    depth: u32,
    height: u32,
    voxel: f64,
    layering: Layering,
    bounds: [u32; MAX_LAYERS],
    #[serde(with = "crate::statecodec::compact")]
    col_start: Vec<u32>,
    #[serde(with = "crate::statecodec::compact")]
    col_len: Vec<u16>,
    #[serde(with = "crate::statecodec::compact")]
    slots: Vec<Slot>,
    sat_rows: u32,
}

impl Soil {
    /// The soil's saved fields, borrowed, for the world's named save.
    pub(crate) fn saved(&self) -> SavedOut<'_> {
        SavedOut {
            width: self.width,
            depth: self.depth,
            height: self.height,
            voxel: self.voxel,
            layering: self.layering,
            bounds: self.bounds,
            col_start: &self.col_start,
            col_len: &self.col_len,
            slots: &self.slots,
            sat_rows: self.sat_rows,
        }
    }

    /// The soil a named save holds; its caches (the drainable marks, the journal) start empty,
    /// as a positional decode's did. [`crate::World::validate_loaded`] checks it.
    pub(crate) fn from_saved(s: SavedIn) -> Soil {
        Soil {
            width: s.width,
            depth: s.depth,
            height: s.height,
            voxel: s.voxel,
            layering: s.layering,
            bounds: s.bounds,
            col_start: s.col_start,
            col_len: s.col_len,
            slots: s.slots,
            sat_rows: s.sat_rows,
            journal: Default::default(),
        }
    }
}

/// What the slot arithmetic needs besides the slot: the layer bounds, the saturated rows and
/// one voxel's m³. Copy, so a chunk of columns on a pool worker carries its own.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Geo {
    bounds: [u32; MAX_LAYERS],
    pub(crate) sat_rows: u32,
    voxel: f64,
}

impl Geo {
    /// The layer of `slot` holding depth `d` (rows below its top).
    #[inline]
    pub(crate) fn layer_at(&self, slot: &Slot, d: u32) -> usize {
        let layers = slot.layers as usize;
        let mut k = 0;
        while k + 1 < layers && d >= self.bounds[k] {
            k += 1;
        }
        k
    }

    /// The `(lowest, highest)` row of layer `k` of a run cut into `layers`, before the
    /// saturated floor cuts it. The last layer reaches the run's bottom.
    #[inline]
    fn layer_rows(&self, run: Run, k: usize, layers: usize) -> (u32, u32) {
        let hi = u32::from(run.hi);
        let lo = u32::from(run.lo);
        let top_depth = if k == 0 { 0 } else { self.bounds[k - 1] };
        let high = hi - top_depth.min(hi - lo);
        let low = if k + 1 == layers {
            lo
        } else {
            (hi + 1).saturating_sub(self.bounds[k]).max(lo)
        };
        (low, high)
    }

    /// The first unsaturated row of `run`: above the saturated zone for a permeable run, its
    /// bottom otherwise.
    #[inline]
    pub(crate) fn floor(&self, m: &Materials, run: Run) -> u32 {
        if m.permeability_per_s(run.material) > 0.0 {
            u32::from(run.lo).max(self.sat_rows)
        } else {
            u32::from(run.lo)
        }
    }

    /// Unsaturated rows of layer `k` of `slot`, and its lowest and highest such row.
    #[inline]
    pub(crate) fn unsat(&self, m: &Materials, slot: &Slot, k: usize) -> (u32, u32, u32) {
        self.unsat_above(slot, k, self.floor(m, slot.run))
    }

    /// Column reads share the same water table boundary across all layers of a run.
    #[inline]
    fn unsat_above(&self, slot: &Slot, k: usize, floor: u32) -> (u32, u32, u32) {
        let (low, high) = self.layer_rows(slot.run, k, slot.layers as usize);
        let low = low.max(floor);
        if low > high { (0, low, high) } else { (high - low + 1, low, high) }
    }

    /// One row's pore space in `slot`'s material, m³.
    #[inline]
    pub(crate) fn unit(&self, m: &Materials, slot: &Slot) -> f64 {
        m.pore_capacity(slot.run.material) * self.voxel
    }

    /// What layer `k` holds over its field capacity, m³ (negative: under it).
    #[inline]
    pub(crate) fn excess(&self, m: &Materials, slot: &Slot, k: usize) -> f64 {
        if m.permeability_per_s(slot.run.material) <= 0.0 {
            return 0.0;
        }
        let (n, _, _) = self.unsat(m, slot, k);
        slot.water[k] - m.field_capacity(slot.run.material) * f64::from(n) * self.unit(m, slot)
    }

    /// The room left in layer `k`, m³.
    #[inline]
    pub(crate) fn room(&self, m: &Materials, slot: &Slot, k: usize) -> f64 {
        let (n, _, _) = self.unsat(m, slot, k);
        (f64::from(n) * self.unit(m, slot) - slot.water[k]).max(0.0)
    }

    /// Add at most `vol` m³ to layer `k`, to its room; the drainable mark is the caller's.
    /// Returns what it took.
    #[inline]
    pub(crate) fn add_raw(&self, m: &Materials, slot: &mut Slot, k: usize, vol: f64) -> f64 {
        if !(vol > 0.0) {
            return 0.0;
        }
        let room = self.room(m, slot, k);
        let got = vol.min(room);
        if got <= 0.0 {
            return 0.0;
        }
        slot.water[k] = if got == room {
            // Brim full exactly, so the layer reads 1 and not a rounding under it.
            let (n, _, _) = self.unsat(m, slot, k);
            f64::from(n) * self.unit(m, slot)
        } else {
            slot.water[k] + got
        };
        got
    }

    /// Take at most `vol` m³ out of layer `k`; the drainable mark is the caller's. Returns
    /// what it gave.
    #[inline]
    pub(crate) fn take_raw(&self, slot: &mut Slot, k: usize, vol: f64) -> f64 {
        if !(vol > 0.0) {
            return 0.0;
        }
        let have = slot.water[k];
        let got = vol.min(have);
        if got <= 0.0 {
            return 0.0;
        }
        slot.water[k] = if got == have { 0.0 } else { (have - got).max(0.0) };
        got
    }

    /// Re-mark `slot` as drainable or not.
    #[inline]
    pub(crate) fn mark(&self, m: &Materials, slot: &mut Slot) {
        slot.drainable = (0..slot.layers as usize).any(|k| self.excess(m, slot, k) > 0.0);
    }
}

/// A run of whole soil columns' slots, for one pool worker: columns `first..first + len`.
pub(crate) struct ColChunk<'a> {
    pub(crate) first: usize,
    /// The slot index of `slots[0]`.
    base: usize,
    col_start: &'a [u32],
    col_len: &'a [u16],
    pub(crate) slots: &'a mut [Slot],
    /// The pore water's change marks ([`crate::water_journal`]), shared by every chunk; a
    /// chunk marks only its own columns.
    marks: cubarium_rules::water::Marks<'a>,
}

impl ColChunk<'_> {
    /// Mark layer `k` of local slot `r` (of the chunk's `j`-th column) changed: the rows the
    /// layer covers, before the saturated floor cuts it.
    #[inline]
    pub(crate) fn mark_layer(&self, geo: &Geo, j: usize, r: usize, k: usize) {
        let slot = &self.slots[r];
        let (low, high) = geo.layer_rows(slot.run, k, slot.layers as usize);
        self.marks.put(self.first + j, self.marks.span(low as usize, high as usize));
    }

    /// Credit a GPU infiltration receipt to the top layer of its run. The
    /// infiltration table names global slots. Each worker owns whole columns.
    #[cfg(feature = "parallel")]
    pub(crate) fn infiltrate(&mut self, geo: &Geo, mats: &Materials, col: usize, run: usize, volume: f64) -> f64 {
        let r = run - self.base;
        let got = geo.add_raw(mats, &mut self.slots[r], 0, volume);
        if got > 0.0 {
            geo.mark(mats, &mut self.slots[r]);
            self.mark_layer(geo, col - self.first, r, 0);
        }
        got
    }

    /// How many columns the chunk holds.
    #[inline]
    pub(crate) fn columns(&self) -> usize {
        self.col_len.len()
    }

    /// Local slot indices of the chunk's `j`-th column's runs, lowest first.
    #[inline]
    pub(crate) fn runs(&self, j: usize) -> std::ops::Range<usize> {
        let a = self.col_start[j] as usize - self.base;
        a..a + self.col_len[j] as usize
    }
}

#[inline]
pub(crate) fn porous(m: &Materials, material: Material) -> bool {
    m.pore_capacity(material) > 0.0
}

impl Soil {
    /// The slot arithmetic's constants.
    #[inline]
    pub(crate) fn geo(&self) -> Geo {
        Geo { bounds: self.bounds, sat_rows: self.sat_rows, voxel: self.voxel }
    }

    /// Soil columns the store holds runs for (none before it is built).
    #[inline]
    pub(crate) fn columns_built(&self) -> usize {
        self.col_len.len()
    }

    /// The slots cut into chunks of `grain` whole columns, in column order, for a pool.
    pub(crate) fn column_chunks(&mut self, grain: usize) -> (Geo, Vec<ColChunk<'_>>) {
        let geo = self.geo();
        let marks = self.journal.marks();
        let grain = grain.max(1);
        let plane = self.col_len.len();
        let mut out = Vec::with_capacity(plane.div_ceil(grain));
        let mut rest: &mut [Slot] = &mut self.slots;
        let mut base = 0usize;
        let mut first = 0;
        while first < plane {
            let last = (first + grain).min(plane);
            let end = self.col_start[last] as usize;
            let (head, tail) = rest.split_at_mut(end - base);
            out.push(ColChunk {
                first,
                base,
                col_start: &self.col_start[first..=last],
                col_len: &self.col_len[first..last],
                slots: head,
                marks,
            });
            rest = tail;
            base = end;
            first = last;
        }
        (geo, out)
    }

    // ------------------------------------------------------------------ geometry

    /// The change journal of the pore water ([`crate::water_journal`]).
    pub fn journal(&self) -> &crate::water_journal::WaterJournal {
        &self.journal
    }

    /// Fit the journal to `config`'s shape ([`crate::water_journal::WaterJournal::fit`]).
    pub(crate) fn fit_journal(&mut self, config: &Config) {
        self.journal.fit(config);
    }

    /// Forget the pore water's change history under a new identity
    /// ([`crate::water_journal::WaterJournal::reset`]): the buckets were replaced by a route
    /// that marks nothing, such as the lend's swap into a read copy.
    pub(crate) fn reset_journal(&mut self) {
        self.journal.reset();
    }

    /// Swap the buckets, not the journals, with `other`: the overlapped tick's lend.
    pub(crate) fn swap_buckets(&mut self, other: &mut Soil) {
        std::mem::swap(self, other);
        std::mem::swap(&mut self.journal, &mut other.journal);
    }

    /// The soil column holding run `r`.
    fn col_of(&self, r: usize) -> usize {
        self.col_start.partition_point(|&s| s as usize <= r) - 1
    }

    /// Mark layer `k` of run `r` changed ([`ColChunk::mark_layer`]).
    fn mark_layer(&self, r: usize, k: usize) {
        if !self.journal.marks().is_on() {
            return;
        }
        self.mark_layer_in_column(self.col_of(r), r, k);
    }

    #[inline]
    fn mark_layer_in_column(&self, col: usize, r: usize, k: usize) {
        let slot = &self.slots[r];
        let (low, high) = self.geo().layer_rows(slot.run, k, slot.layers as usize);
        self.journal.mark_rows(col, low, high);
    }

    /// The buckets of `material` under `config`, every layer empty.
    pub fn build(config: &Config, material: &[Material]) -> Soil {
        assert!(config.height <= u32::from(u16::MAX), "a soil run's rows are u16");
        let layering = Layering::of(config);
        let mut soil = Soil {
            width: config.width,
            depth: config.depth,
            height: config.height,
            voxel: config.voxel_volume(),
            layering,
            bounds: layering.bounds(),
            col_start: Vec::with_capacity(config.width as usize * config.depth as usize + 1),
            col_len: Vec::with_capacity(config.width as usize * config.depth as usize),
            slots: Vec::new(),
            sat_rows: 0,
            journal: Default::default(),
        };
        soil.col_start.push(0);
        let mut found = Vec::new();
        for col in 0..soil.plane() {
            found.clear();
            column_runs(config, material, col, &mut found);
            for &run in &found {
                let layers = soil.layers_of(run) as u8;
                soil.slots.push(Slot { run, layers, ..EMPTY_SLOT });
            }
            // Room for a column to gain a run without the layout moving.
            for _ in found.len()..SPARE_SLOTS {
                soil.slots.push(EMPTY_SLOT);
            }
            soil.col_len.push(found.len() as u16);
            soil.col_start.push(soil.slots.len() as u32);
        }
        soil
    }

    /// Whether this store was built for `config`'s grid and layering over `material`: every
    /// column's runs are the ones the terrain has.
    pub(crate) fn matches(&self, config: &Config, material: &[Material]) -> bool {
        if !self.built_for(config)
            || self.voxel != config.voxel_volume()
            || self.layering != Layering::of(config)
        {
            return false;
        }
        let mut found = Vec::new();
        (0..self.plane()).all(|col| {
            found.clear();
            column_runs(config, material, col, &mut found);
            self.col_range(col).len() == found.len()
                && self.col_range(col).zip(&found).all(|(r, f)| self.slots[r].run == *f)
        })
    }

    /// Re-derive the geometry from `material` and `config`, carrying every row's water across:
    /// a row that is still porous keeps what it held (to its capacity), one that is not drops
    /// it. For writes that bypass the commands (generation, a decoded or resized world); a
    /// terrain edit goes through [`Soil::replace_column`], which conserves.
    pub(crate) fn ensure(&mut self, config: &Config, material: &[Material]) {
        if self.matches(config, material) {
            return;
        }
        let same_grid = self.built_for(config);
        let mut fresh = Soil::build(config, material);
        fresh.sat_rows = self.sat_rows.min(config.height);
        if same_grid {
            let mut rows = Vec::new();
            for col in 0..self.plane() {
                self.column_water(&config.materials, col, &mut rows);
                fresh.pour_column(&config.materials, col, &rows);
            }
        }
        *self = fresh;
    }

    /// Whether this store was built for `config`'s grid at all (not whether its runs are
    /// current: [`Soil::matches`] says that).
    #[inline]
    pub(crate) fn built_for(&self, config: &Config) -> bool {
        (self.width, self.depth, self.height) == (config.width, config.depth, config.height)
            && self.col_start.len() == self.plane() + 1
            && self.col_len.len() == self.plane()
    }

    #[inline]
    pub(crate) fn plane(&self) -> usize {
        self.width as usize * self.depth as usize
    }

    /// The runs of soil column `col`, lowest first.
    pub fn col_runs(&self, col: usize) -> Vec<Run> {
        self.col_range(col).map(|r| self.slots[r].run).collect()
    }

    /// The run indices of soil column `col`, lowest first.
    #[inline]
    /// Feed the pore water this store holds into `h`: the saturated rows and, per column, each
    /// run's layer water. For [`crate::World::water_digest`].
    pub(crate) fn hash_water(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.sat_rows.hash(h);
        for col in 0..self.col_len.len() {
            for r in self.col_range(col) {
                let slot = &self.slots[r];
                (col, slot.run.lo, slot.run.hi).hash(h);
                for w in &slot.water[..slot.layers as usize] {
                    w.to_bits().hash(h);
                }
            }
        }
    }

    pub(crate) fn col_range(&self, col: usize) -> std::ops::Range<usize> {
        let a = self.col_start[col] as usize;
        a..a + self.col_len[col] as usize
    }

    #[inline]
    pub(crate) fn run(&self, r: usize) -> Run {
        self.slots[r].run
    }

    /// Rows `0..sat_rows()` of every permeable run are full by rule (the saturated zone).
    #[inline]
    pub fn sat_rows(&self) -> u32 {
        self.sat_rows
    }

    /// The soil column of terrain column `col` (today the same column).
    #[inline]
    pub fn soil_col(&self, col: usize) -> usize {
        col
    }

    /// How many layers a run of `run.rows()` rows is cut into.
    fn layers_of(&self, run: Run) -> usize {
        let n = run.rows();
        let max = self.layering.max as usize;
        (0..max).find(|&k| self.bounds[k] >= n).map_or(max, |k| k + 1)
    }

    /// Layers of run `r`, `0..layers`.
    #[inline]
    pub(crate) fn layer_range(&self, r: usize) -> std::ops::Range<usize> {
        0..self.slots[r].layers as usize
    }

    /// The layer of run `r` holding depth `d` (rows below its top).
    #[inline]
    fn layer_at(&self, r: usize, d: u32) -> usize {
        self.geo().layer_at(&self.slots[r], d)
    }

    /// The first unsaturated row of `run`: above the saturated zone for a permeable run, its
    /// bottom otherwise.
    #[inline]
    pub(crate) fn floor(&self, m: &Materials, run: Run) -> u32 {
        self.geo().floor(m, run)
    }

    /// Unsaturated rows of layer `k` of run `r`, and its lowest and highest such row.
    #[inline]
    pub(crate) fn unsat(&self, m: &Materials, r: usize, k: usize) -> (u32, u32, u32) {
        self.geo().unsat(m, &self.slots[r], k)
    }

    // ------------------------------------------------------------------ reads

    /// **The one read**: the pore fill of row `y` in terrain column `col`, a fraction of the
    /// cell's pore capacity in `0..=1` — 1 in the saturated zone, its layer's fill above it,
    /// and 0 in a cell that holds no pore water. What `VoxelView::pore` returns.
    #[inline]
    pub fn fill(&self, m: &Materials, col: usize, y: u32) -> f64 {
        match self.locate(self.soil_col(col), y) {
            Some(r) => self.fill_in(m, r, y),
            None => 0.0,
        }
    }

    /// The run of soil column `col` holding row `y`.
    #[inline]
    pub(crate) fn locate(&self, col: usize, y: u32) -> Option<usize> {
        if col >= self.col_len.len() {
            return None;
        }
        for r in self.col_range(col) {
            let run = self.slots[r].run;
            if y < u32::from(run.lo) {
                return None;
            }
            if y <= u32::from(run.hi) {
                return Some(r);
            }
        }
        None
    }

    /// [`Soil::fill`] of row `y` of run `r`.
    #[inline]
    pub(crate) fn fill_in(&self, m: &Materials, r: usize, y: u32) -> f64 {
        let run = self.slots[r].run;
        if y < self.floor(m, run) {
            return 1.0;
        }
        let k = self.layer_at(r, u32::from(run.hi) - y);
        let (n, _, _) = self.unsat(m, r, k);
        let unit = m.pore_capacity(run.material) * self.voxel;
        if n == 0 || unit <= 0.0 {
            return 0.0;
        }
        (self.slots[r].water[k] / (f64::from(n) * unit)).clamp(0.0, 1.0)
    }

    /// RB-PACK: [`Soil::fill`] of every row of terrain column `col` at once, as `f(lo, hi,
    /// fill)` over disjoint row ranges in ascending order; a row no range covers fills 0.
    /// For a reader that wants a whole column without locating each row (the renderer's pore
    /// diff): a run's saturated rows are one range and each layer's unsaturated rows another.
    pub fn column_fills(&self, m: &Materials, col: usize, mut f: impl FnMut(u32, u32, f64)) {
        let col = self.soil_col(col);
        if col >= self.col_len.len() {
            return;
        }
        let geo = self.geo();
        for slot in &self.slots[self.col_range(col)] {
            let run = slot.run;
            let (lo, hi) = (u32::from(run.lo), u32::from(run.hi));
            let floor = geo.floor(m, run);
            if floor > lo {
                f(lo, (floor - 1).min(hi), 1.0);
                if floor > hi {
                    continue;
                }
            }
            let unit = geo.unit(m, slot);
            // Layer 0 is the top: the last layer is the lowest.
            for k in (0..slot.layers as usize).rev() {
                let (n, low, high) = geo.unsat_above(slot, k, floor);
                if n == 0 {
                    continue;
                }
                let fill = if unit <= 0.0 {
                    0.0
                } else {
                    (slot.water[k] / (f64::from(n) * unit)).clamp(0.0, 1.0)
                };
                f(low, high, fill);
            }
        }
    }

    /// RB-PACK-2: bring this store's buckets to `src`'s in soil columns `cols` only (each
    /// column's whole slot range and its run count) and take `src`'s saturated rows: for a
    /// reader whose journal says no other column moved. False, and nothing written, unless
    /// both stores have the same layout (grid, layering, every column's slot range): copy the
    /// whole store then ([`Clone::clone_from`]). A column past the grid is skipped.
    pub fn copy_columns_from(&mut self, src: &Soil, cols: impl IntoIterator<Item = usize>) -> bool {
        if (self.width, self.depth, self.height, self.voxel.to_bits()) != (src.width, src.depth, src.height, src.voxel.to_bits())
            || self.layering != src.layering
            || self.bounds != src.bounds
            || self.slots.len() != src.slots.len()
            || self.col_len.len() != src.col_len.len()
            || self.col_start != src.col_start
        {
            return false;
        }
        self.sat_rows = src.sat_rows;
        for col in cols {
            if col >= self.col_len.len() {
                continue;
            }
            let r = self.col_start[col] as usize..self.col_start[col + 1] as usize;
            self.slots[r.clone()].copy_from_slice(&src.slots[r]);
            self.col_len[col] = src.col_len[col];
        }
        true
    }

    /// Run `r`'s row `y`: whether it is in the saturated zone, or its layer and the layer's
    /// unsaturated row count.
    #[inline]
    pub(crate) fn row_slot(&self, m: &Materials, r: usize, y: u32) -> RowSlot {
        let run = self.slots[r].run;
        if y < self.floor(m, run) {
            return RowSlot::Saturated;
        }
        let k = self.layer_at(r, u32::from(run.hi) - y);
        let (n, _, _) = self.unsat(m, r, k);
        RowSlot::Layer { k, rows: n }
    }

    /// The water in layer `k` of run `r`, m³.
    #[inline]
    pub(crate) fn layer_water(&self, r: usize, k: usize) -> f64 {
        self.slots[r].water[k]
    }

    /// Every row's pore water of soil column `col`, m³, into `out` (one per row of the world;
    /// zero where nothing porous stands).
    pub(crate) fn column_water(&self, m: &Materials, col: usize, out: &mut Vec<f64>) {
        out.clear();
        out.resize(self.height as usize, 0.0);
        for r in self.col_range(col) {
            let run = self.slots[r].run;
            let unit = m.pore_capacity(run.material) * self.voxel;
            let floor = self.floor(m, run);
            for y in u32::from(run.lo)..floor.min(u32::from(run.hi) + 1) {
                out[y as usize] = unit;
            }
            for k in self.layer_range(r) {
                let (n, low, high) = self.unsat(m, r, k);
                if n == 0 {
                    continue;
                }
                let share = self.layer_water(r, k) / f64::from(n);
                for y in low..=high {
                    out[y as usize] = share;
                }
            }
        }
    }

    /// Pore water held in the buckets and the saturated zone, m³.
    pub fn total_m3(&self, m: &Materials) -> f64 {
        let mut total = 0.0;
        for col in 0..self.col_len.len() {
            for r in self.col_range(col) {
                let slot = &self.slots[r];
                total += slot.water[..slot.layers as usize].iter().sum::<f64>();
                let run = slot.run;
                if m.permeability_per_s(run.material) <= 0.0 {
                    continue;
                }
                let lo = u32::from(run.lo);
                let top = (u32::from(run.hi) + 1).min(self.sat_rows);
                if top > lo {
                    total += f64::from(top - lo) * m.pore_capacity(run.material) * self.voxel;
                }
            }
        }
        total
    }

    /// Runs over their field capacity in some layer, ascending: what drainage visits.
    #[cfg(test)]
    pub(crate) fn drainable_runs(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.col_len.len())
            .flat_map(move |col| self.col_range(col))
            .filter(move |&r| self.slots[r].drainable)
    }

    /// What layer `k` of run `r` holds over its field capacity, m³ (negative: under it).
    #[inline]
    #[cfg(test)]
    pub(crate) fn excess(&self, m: &Materials, r: usize, k: usize) -> f64 {
        self.geo().excess(m, &self.slots[r], k)
    }

    /// Re-mark run `r` as drainable or not.
    #[inline]
    pub(crate) fn mark(&mut self, m: &Materials, r: usize) {
        let g = self.geo();
        g.mark(m, &mut self.slots[r]);
    }

    /// Re-mark every run from its water (after a decode, whose marks are not saved).
    pub(crate) fn refresh_drainable(&mut self, m: &Materials) {
        for col in 0..self.col_len.len() {
            for r in self.col_range(col) {
                self.mark(m, r);
            }
        }
    }

    /// Whether the drainable marks say exactly what the water does (a test's check).
    #[cfg(test)]
    pub(crate) fn drainable_is_true(&self, m: &Materials) -> bool {
        (0..self.col_len.len()).flat_map(|c| self.col_range(c)).all(|r| {
            self.slots[r].drainable == self.layer_range(r).any(|k| self.excess(m, r, k) > 0.0)
        })
    }

    /// The room left in layer `k` of run `r`, m³ (GPU-WATER-D: the infiltration upload).
    #[inline]
    pub(crate) fn room(&self, m: &Materials, r: usize, k: usize) -> f64 {
        self.geo().room(m, &self.slots[r], k)
    }

    // ------------------------------------------------------------------ writes

    /// Add at most `vol` m³ to layer `k` of run `r`, to its room. Returns what it took.
    #[inline]
    pub(crate) fn add(&mut self, m: &Materials, r: usize, k: usize, vol: f64) -> f64 {
        self.add_at(m, r, k, vol, None)
    }

    /// When the caller is already walking columns it can name the changed column
    /// directly, saving the reverse lookup of the run in the slot layout.
    #[inline]
    pub(crate) fn add_at(&mut self, m: &Materials, r: usize, k: usize, vol: f64, col: Option<usize>) -> f64 {
        let g = self.geo();
        let got = g.add_raw(m, &mut self.slots[r], k, vol);
        if got > 0.0 {
            g.mark(m, &mut self.slots[r]);
            if self.journal.marks().is_on() {
                self.mark_layer_in_column(col.unwrap_or_else(|| self.col_of(r)), r, k);
            }
        }
        got
    }

    /// Take at most `vol` m³ out of layer `k` of run `r`. Returns what it gave.
    #[inline]
    pub(crate) fn take(&mut self, m: &Materials, r: usize, k: usize, vol: f64) -> f64 {
        let g = self.geo();
        let got = g.take_raw(&mut self.slots[r], k, vol);
        if got > 0.0 {
            g.mark(m, &mut self.slots[r]);
            self.mark_layer(r, k);
        }
        got
    }

    /// Every used run index, by column then height.
    fn used(&self) -> Vec<usize> {
        (0..self.col_len.len()).flat_map(|c| self.col_range(c)).collect()
    }

    /// Keep the old water volume when a loaded world's timber changes capacity. From the
    /// first affected saturated row upward, materialize the old water into its buckets. The
    /// water table can raise the band again as the aquifer pays for the new pore space.
    pub(crate) fn retune_timber(&mut self, before: &Config, after: &Config, material: &[Material]) -> anyhow::Result<()> {
        let old = before.materials.timber_wall;
        let new = after.materials.timber_wall;
        if old.pore_capacity == new.pore_capacity && (old.permeability_per_s > 0.0) == (new.permeability_per_s > 0.0) {
            return Ok(());
        }
        let cells = (before.width as usize).checked_mul(before.depth as usize)
            .and_then(|plane| plane.checked_mul(before.height as usize));
        anyhow::ensure!(cells == Some(material.len()), "material length does not match the timber water grid");
        self.validate(before, material)?;
        let from = self.used().into_iter().map(|r| self.slots[r].run)
            .filter(|run| run.material == Material::TimberWall)
            .map(|run| u32::from(run.lo)).min();
        if let Some(y) = from {
            self.lower_sat_rows(&before.materials, y);
        }
        self.validate(after, material)
    }

    /// **Rows leave the saturated zone**: `sat_rows` falls to `to`, and every row it leaves in
    /// a permeable run joins that run's layer with its full pore space. Moves no water in or
    /// out of the store.
    pub(crate) fn lower_sat_rows(&mut self, m: &Materials, to: u32) {
        if to >= self.sat_rows {
            return;
        }
        let from = self.sat_rows;
        // The layers each row joins depend only on its depth, not on the zone: read them
        // first, then move the floor and pour.
        let mut adds: Vec<(usize, usize, f64)> = Vec::new();
        for r in self.used() {
            let run = self.slots[r].run;
            if m.permeability_per_s(run.material) <= 0.0 {
                continue;
            }
            let (lo, hi) = (u32::from(run.lo), u32::from(run.hi));
            let unit = m.pore_capacity(run.material) * self.voxel;
            for y in to.max(lo)..from.min(hi + 1) {
                adds.push((r, self.layer_at(r, hi - y), unit));
            }
        }
        self.sat_rows = to;
        // Every permeable run's rows read the floor: everything may have changed.
        self.journal.mark_all();
        for &(r, k, unit) in &adds {
            self.slots[r].water[k] += unit;
        }
        for (r, _, _) in adds {
            self.mark(m, r);
        }
    }

    /// **A row joins the saturated zone**: row `y == sat_rows` of every permeable run that
    /// holds it leaves its layer — taking its share of the layer's water with it — and is
    /// topped up to full out of `budget` m³, in index order. Returns what the row took from
    /// the budget and whether the budget covered all of it; only then does `sat_rows` rise.
    /// A budget that runs short puts what it has into the layers it reached and leaves the
    /// row outside the zone.
    pub(crate) fn raise_sat_row(&mut self, m: &Materials, budget: f64) -> (f64, bool) {
        let y = self.sat_rows;
        let mut need = Vec::new();
        for r in self.used() {
            let run = self.slots[r].run;
            if m.permeability_per_s(run.material) <= 0.0
                || y < u32::from(run.lo)
                || y > u32::from(run.hi)
            {
                continue;
            }
            let k = self.layer_at(r, u32::from(run.hi) - y);
            let (n, _, _) = self.unsat(m, r, k);
            let unit = m.pore_capacity(run.material) * self.voxel;
            let have = self.layer_water(r, k);
            let share = if n <= 1 { have } else { have / f64::from(n) };
            need.push((r, k, n, share, (unit - share).max(0.0)));
        }
        let total: f64 = need.iter().map(|e| e.4).sum();
        let budget = budget.max(0.0);
        if total > budget {
            // Short: the budget tops the layers up in index order, and the row stays out.
            let mut left = budget;
            for &(r, k, _, _, want) in &need {
                if left <= 0.0 {
                    break;
                }
                left -= self.add(m, r, k, want.min(left));
            }
            return (budget - left, false);
        }
        self.sat_rows = y + 1;
        self.journal.mark_all();
        for &(r, k, n, share, _) in &need {
            let w = &mut self.slots[r].water[k];
            *w = if n <= 1 { 0.0 } else { (*w - share).max(0.0) };
            self.mark(m, r);
        }
        (total, true)
    }

    /// Pour per-row water (`rows[y]` m³, as [`Soil::column_water`] gives it) into soil column
    /// `col`'s layers: each unsaturated row's water to its layer, capped at the layer's room.
    /// Rows in the saturated zone take nothing (they are full by rule). Returns what it
    /// placed.
    pub(crate) fn pour_column(&mut self, m: &Materials, col: usize, rows: &[f64]) -> f64 {
        let mut placed = 0.0;
        for r in self.col_range(col) {
            for k in self.layer_range(r) {
                let (n, low, high) = self.unsat(m, r, k);
                if n == 0 {
                    continue;
                }
                let want: f64 =
                    (low..=high).map(|y| rows.get(y as usize).copied().unwrap_or(0.0)).sum();
                placed += self.add(m, r, k, want);
            }
        }
        placed
    }

    /// **A terrain edit in soil column `col`**: replace its runs with the ones `material` now
    /// has and pour `rows` (per-row water, m³) into them. The caller has taken the edited
    /// cell's own water out of `rows` and settles it, and any row the new geometry puts in the
    /// saturated zone that `rows` cannot fill, itself. Touches only this column's slots
    /// unless it needs more than it has. Returns what was placed.
    pub(crate) fn replace_column(
        &mut self,
        config: &Config,
        material: &[Material],
        col: usize,
        rows: &[f64],
    ) -> f64 {
        let mut found = Vec::new();
        column_runs(config, material, col, &mut found);
        let cap = (self.col_start[col + 1] - self.col_start[col]) as usize;
        if found.len() > cap {
            self.widen(col, found.len());
        }
        let a = self.col_start[col] as usize;
        for (j, &run) in found.iter().enumerate() {
            let layers = self.layers_of(run) as u8;
            self.slots[a + j] = Slot { run, layers, ..EMPTY_SLOT };
        }
        let end = self.col_start[col + 1] as usize;
        for s in &mut self.slots[a + found.len()..end] {
            *s = EMPTY_SLOT;
        }
        self.col_len[col] = found.len() as u16;
        // The column's geometry changed: every row of it may read differently.
        self.journal.mark_rows(col, 0, self.height.saturating_sub(1));
        self.pour_column(&config.materials, col, rows)
    }

    /// Lay the slots out again with room for `need` runs in column `col` (and twice that,
    /// so a column carved run by run does not do this every time).
    fn widen(&mut self, col: usize, need: usize) {
        let mut slots = Vec::with_capacity(self.slots.len() + 2 * need);
        let mut starts = Vec::with_capacity(self.col_start.len());
        starts.push(0u32);
        for c in 0..self.col_len.len() {
            let range = self.col_start[c] as usize..self.col_start[c + 1] as usize;
            let cap = if c == col { (2 * need).max(range.len()) } else { range.len() };
            slots.extend_from_slice(&self.slots[range.clone()]);
            slots.resize(slots.len() + (cap - range.len()), EMPTY_SLOT);
            starts.push(slots.len() as u32);
        }
        self.slots = slots;
        self.col_start = starts;
    }

    /// Check a decoded store against the world it came with.
    pub(crate) fn validate(&self, config: &Config, material: &[Material]) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.col_start.len() == self.col_len.len() + 1
                && *self.col_start.last().unwrap_or(&0) as usize == self.slots.len()
                && (0..self.col_len.len()).all(|c| {
                    self.col_start[c] <= self.col_start[c + 1]
                        && usize::from(self.col_len[c])
                            <= (self.col_start[c + 1] - self.col_start[c]) as usize
                }),
            "the soil buckets' column offsets are inconsistent"
        );
        anyhow::ensure!(
            self.matches(config, material),
            "the soil buckets do not match the terrain or the layering"
        );
        anyhow::ensure!(self.sat_rows <= config.height, "the saturated zone is taller than the world");
        let m = &config.materials;
        for r in self.used() {
            anyhow::ensure!(
                usize::from(self.slots[r].layers) == self.layers_of(self.slots[r].run),
                "soil run {r} is cut into the wrong number of layers"
            );
            for k in self.layer_range(r) {
                let w = self.layer_water(r, k);
                let (n, _, _) = self.unsat(m, r, k);
                let cap = f64::from(n) * m.pore_capacity(self.slots[r].run.material) * self.voxel;
                anyhow::ensure!(
                    w.is_finite() && w >= 0.0 && w <= cap * (1.0 + 1e-9) + 1e-15,
                    "soil run {r} layer {k} holds {w} m³ in {cap} m³ of pore space"
                );
            }
        }
        Ok(())
    }
}

/// Where a row of a run keeps its water.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowSlot {
    /// In the saturated zone: full by rule, the aquifer's to give.
    Saturated,
    /// In layer `k`, which has `rows` unsaturated rows.
    Layer { k: usize, rows: u32 },
}

/// The soil runs of terrain column `col` in `material`, lowest first, into `out`.
fn column_runs(config: &Config, material: &[Material], col: usize, out: &mut Vec<Run>) {
    let plane = config.width as usize * config.depth as usize;
    let height = config.height as usize;
    let m = &config.materials;
    let mut y = 0;
    while y < height {
        let here = material[y * plane + col];
        if !porous(m, here) {
            y += 1;
            continue;
        }
        let lo = y;
        while y + 1 < height && material[(y + 1) * plane + col] == here {
            y += 1;
        }
        out.push(Run {
            lo: lo as u16,
            hi: y as u16,
            material: here,
        });
        y += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        Config {
            width: 2,
            height: 40,
            depth: 1,
            voxel_m: 0.125,
            ..Config::default()
        }
    }

    fn column(c: &Config, solid: &[(u32, u32, Material)]) -> Vec<Material> {
        let mut mat = vec![Material::Air; c.cells()];
        for &(lo, hi, m) in solid {
            for y in lo..=hi {
                for x in 0..c.width as i64 {
                    mat[c.index(x, y, 0)] = m;
                }
            }
        }
        mat
    }

    #[test]
    fn layers_count_down_from_the_top_one_one_two_four() {
        let c = cfg();
        let l = Layering::of(&c);
        let b = l.bounds();
        assert_eq!(&b[..5], &[1, 2, 4, 8, 16], "{b:?}");
        assert_eq!(b[l.max as usize - 1], u32::MAX, "the last layer takes the rest");
    }

    #[test]
    fn runs_split_by_material_and_by_void() {
        let c = cfg();
        let mat = column(
            &c,
            &[(0, 0, Material::Bedrock), (1, 10, Material::Rock), (11, 14, Material::Soil), (20, 22, Material::Soil)],
        );
        let s = Soil::build(&c, &mat);
        let runs = s.col_runs(0);
        assert_eq!(runs.len(), 3, "{runs:?}");
        assert_eq!((runs[0].lo, runs[0].hi, runs[0].material), (1, 10, Material::Rock));
        assert_eq!((runs[1].lo, runs[1].hi), (11, 14));
        assert_eq!((runs[2].lo, runs[2].hi), (20, 22));
    }

    #[test]
    fn a_column_pours_back_row_for_row_into_the_top_layers() {
        let c = cfg();
        let m = &c.materials;
        let mat = column(&c, &[(0, 0, Material::Bedrock), (1, 12, Material::Soil)]);
        let mut s = Soil::build(&c, &mat);
        let unit = m.pore_capacity(Material::Soil) * c.voxel_volume();
        let mut rows = vec![0.0; c.height as usize];
        rows[12] = 0.9 * unit;
        rows[11] = 0.4 * unit;
        for y in 1..=10 {
            rows[y] = 0.5 * unit;
        }
        let placed = s.pour_column(m, 0, &rows);
        assert!((placed - rows.iter().sum::<f64>()).abs() < 1e-15);
        assert!((s.fill(m, 0, 12) - 0.9).abs() < 1e-12, "the top row is its own layer");
        assert!((s.fill(m, 0, 11) - 0.4).abs() < 1e-12, "and so is the second");
        assert!((s.fill(m, 0, 5) - 0.5).abs() < 1e-12);
        assert_eq!(s.fill(m, 0, 13), 0.0, "air holds no pore water");
    }

    /// RB-PACK: a whole column's fills read at once are the rows' fills read one by one,
    /// across runs, layers and a saturated zone cutting a run.
    #[test]
    fn a_column_read_whole_gives_every_row_its_own_fill() {
        let c = cfg();
        let m = &c.materials;
        let mat = column(
            &c,
            &[(0, 0, Material::Bedrock), (1, 10, Material::Rock), (11, 24, Material::Soil), (28, 37, Material::Soil)],
        );
        let mut s = Soil::build(&c, &mat);
        let unit = m.pore_capacity(Material::Soil) * c.voxel_volume();
        let rows: Vec<f64> = (0..c.height).map(|y| f64::from(y % 7) / 7.0 * unit).collect();
        s.pour_column(m, 0, &rows);
        for sat in 0..=c.height {
            s.sat_rows = sat;
            let mut got = vec![0.0; c.height as usize];
            let mut last = None;
            s.column_fills(m, 0, |lo, hi, fill| {
                assert!(lo <= hi && last.is_none_or(|l| lo > l), "ascending and disjoint: {lo}..={hi} after {last:?}");
                last = Some(hi);
                for y in lo..=hi {
                    got[y as usize] = fill;
                }
            });
            for y in 0..c.height {
                assert_eq!(got[y as usize], s.fill(m, 0, y), "row {y}, saturated rows {sat}");
            }
        }
    }

    /// RB-PACK-2: copying the columns that moved brings a store of the same layout to the
    /// source's (equal, saturated rows too) and leaves the other columns alone; a store of
    /// another layout is refused untouched.
    #[test]
    fn copying_the_moved_columns_makes_a_same_layout_store_equal() {
        let c = Config { width: 3, ..cfg() };
        let m = &c.materials;
        let mat = column(&c, &[(0, 0, Material::Bedrock), (1, 10, Material::Rock), (11, 24, Material::Soil)]);
        let src = |w: f64| {
            let mut s = Soil::build(&c, &mat);
            let unit = m.pore_capacity(Material::Soil) * c.voxel_volume();
            for col in 0..3 {
                s.pour_column(m, col, &vec![w * (col + 1) as f64 * unit / 4.0; c.height as usize]);
            }
            s
        };
        let (old, mut new) = (src(0.2), src(0.2));
        new.pour_column(m, 1, &vec![0.9 * m.pore_capacity(Material::Soil) * c.voxel_volume(); c.height as usize]);
        new.sat_rows = 3;
        let mut copy = old.clone();
        assert!(copy.copy_columns_from(&new, [1, 99]));
        assert_eq!(copy, new, "column 1 and the saturated rows were all that moved");
        let mut part = old.clone();
        assert!(part.copy_columns_from(&new, [0]));
        assert_ne!(part, new, "column 1 not copied");
        assert_eq!(part.col_runs(1), old.col_runs(1));
        assert_eq!(part.fill(m, 1, 15), old.fill(m, 1, 15), "column 1 as it was");
        // Another grid: two columns, not three.
        let c2 = cfg();
        let other = Soil::build(&c2, &column(&c2, &[(0, 0, Material::Bedrock), (1, 10, Material::Rock), (11, 24, Material::Soil)]));
        let mut refused = other.clone();
        assert!(!refused.copy_columns_from(&new, [1]), "another layout");
        assert_eq!(refused, other, "untouched");
    }

    #[test]
    fn rows_cross_into_and_out_of_the_saturated_zone_exactly() {
        let c = cfg();
        let m = &c.materials;
        let mat = column(&c, &[(0, 0, Material::Bedrock), (1, 30, Material::Soil)]);
        let mut s = Soil::build(&c, &mat);
        let unit = m.pore_capacity(Material::Soil) * c.voxel_volume();
        let rows = vec![0.3 * unit; c.height as usize];
        s.pour_column(m, 0, &rows);
        s.pour_column(m, 1, &rows);
        let before = s.total_m3(m);
        s.sat_rows = 1; // the bedrock row
        let (paid, whole) = s.raise_sat_row(m, 1.0);
        assert!(whole);
        assert!((paid - 2.0 * 0.7 * unit).abs() < 1e-15, "two columns topped up from 0.3: {paid}");
        assert!((s.total_m3(m) - before - paid).abs() < 1e-15);
        assert_eq!(s.fill(m, 0, 1), 1.0);
        let before = s.total_m3(m);
        s.lower_sat_rows(m, 1);
        assert!((s.total_m3(m) - before).abs() < 1e-15, "a fall moves nothing");
    }
}

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for Soil {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        r.vec(&child(p, "col_start"), &self.col_start);
        r.vec(&child(p, "col_len"), &self.col_len);
        r.vec(&child(p, "slots"), &self.slots);
    }
}
