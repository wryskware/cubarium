//! **The world's side of the GPU water backend** (GPU-WATER-D, Wrysk 2026-11-02: "yes do it";
//! `design/7_Research/gpu-water-scoping-2026-10-31.md` §6 option D, §10).
//!
//! `cubarium-water-gpu` runs the tick's substep loop on the GPU — rain, evaporation,
//! infiltration, fall, the pipes, the local exchange and the spring's share — in `u32` fixed
//! point ([`ONE`] units to a cell), and reads back once a tick. This module is everything it
//! needs from the world and everything it gives back, so the world's water stays the one state
//! every reader and every save sees (the **mirror**):
//!
//! - [`begin`]: the tick's weather with its rain **reserved but not spread** ([`SkyCapture`]),
//!   the evaporation draw, and each substep's spring wants with the stores debited as if all
//!   of it emerged — the CPU's own store rules, run in the CPU's order.
//! - [`writes`]: the cells the CPU wrote since the last readback (the change journal's bricks:
//!   the slow phases, spills, terrain edits, the console), which the GPU applies first.
//! - [`Mirror::put`]: each cell the GPU tick wrote, into the world's water and its wet set.
//! - [`finish`]: the rain refused and refunded, the evaporation booked, each spring want's
//!   unplaced part refunded to its store, the infiltrated water into the soil buckets, what a
//!   full column could not take spilled, and the pipes' discharges kept for the save.
//!
//! The slow phases (drainage, the table, the spring's stream rate, the outlet and the lake
//! drain) then run on the CPU against the mirror, exactly as after the CPU's substeps.

use super::*;

/// Units of free water in a full cell (`cubarium-water-gpu`'s `ONE`).
pub const ONE: u32 = 1 << 30;

/// One unit of free water, m³.
fn unit_m3(w: &World) -> f64 {
    voxel(w) / f64::from(ONE)
}

/// A fill (a fraction of the cell) as units: rounded, clamped to `0..=ONE`.
#[inline]
pub fn units(f: f64) -> u32 {
    if f.is_nan() || f <= 0.0 {
        return 0;
    }
    (f.min(1.0) * f64::from(ONE)).round() as u32
}

/// **What a snap changed, booked** (GPU-WATER-FIX): [`fills`] and [`writes`] round each sent
/// cell to whole units, which moves the world's water by up to half a unit a cell (the brim
/// test's first upload lost 4 units; a lake drain's tick of writes a few hundred). Under the
/// closed budget that change goes through the sky, so the world's water and every store's books
/// stay exact: a gain is a little rain out of the vapour (when the vapour has it), a loss a
/// little evaporation into it. The open budget has no sky to settle with: unbooked, as before.
/// `gained` is m³.
fn book_snap(w: &mut World, gained: f64) {
    if !w.config.closed_water_budget || !gained.is_finite() || gained == 0.0 {
        return;
    }
    if gained > 0.0 {
        if w.atmosphere_m3 >= gained {
            w.atmosphere_m3 -= gained;
            w.ledger.atmosphere_out += gained;
            w.ledger.rain_in += gained;
        }
    } else {
        w.ledger.evaporation_out -= gained;
        release(w, -gained);
    }
}

/// The change of a non-solid cell's fill when it snaps from `f` to `u` units, cells.
#[inline]
fn snapped(solid: bool, f: f64, u: u32) -> f64 {
    if solid || !f.is_finite() { 0.0 } else { fraction(u) - f }
}

/// Units as a fill.
#[inline]
pub fn fraction(u: u32) -> f64 {
    f64::from(u) / f64::from(ONE)
}

/// m³ as whole units, rounded down (never more than there is).
fn floor_units(w: &World, m3: f64) -> u64 {
    if !(m3 > 0.0) {
        return 0;
    }
    (m3 / unit_m3(w)).floor() as u64
}

/// **What the weather reserved for the GPU's rain** this tick: the closed budget's reservation
/// (and the part of it out of the cloud) or the open budget's rain a sky cell, m³. Set while
/// [`begin`] runs the weather; `deliver_sky` and `prescribed_rain` fill it instead of spreading.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SkyCapture {
    pub(crate) reserved_m3: f64,
    pub(crate) from_cloud_m3: f64,
    pub(crate) open_m3_per_cell: f64,
}

/// Why the GPU backend cannot step this world's water (the CPU then does), or `None`.
pub fn unsupported(w: &World) -> Option<&'static str> {
    let c = &w.config;
    if w.water_every > 1 {
        return Some("coarse training water (water_every > 1)");
    }
    if !c.pipes.enabled {
        return Some("the virtual pipes are off");
    }
    if c.height >= 1 << 16 {
        return Some("a world 65,536 or more rows tall");
    }
    if c.water_substeps.max(1) > MAX_SUBSTEPS {
        return Some("more than 16 water substeps");
    }
    None
}

/// The most substeps the GPU's spring region is laid out for.
pub const MAX_SUBSTEPS: u32 = 16;

/// The world's static water geometry: per column its non-solid rows and its soil rows, as the
/// exchange's `u128` masks (`grid.mask_words()` a column), and its sky-open floor.
pub struct Geometry<'a> {
    pub grid: cubarium_rules::water::Grid,
    pub void: &'a [u128],
    pub soil: &'a [u128],
    pub sky: &'a [u32],
    pub version: u64,
}

pub fn geometry(w: &mut World) -> Geometry<'_> {
    super::begin(w);
    w.ensure_void_runs();
    Geometry {
        grid: w.config.water_grid(),
        void: &w.void_runs.mask,
        soil: &w.void_runs.soil,
        sky: &w.void_runs.sky_floor,
        version: w.terrain_version,
    }
}

/// The numbers the GPU's rules read, in their units.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    pub pipes: cubarium_rules::water::pipes::PipeParams,
    /// The pipes' hydraulic substep, s.
    pub dt: f64,
    pub substeps: u32,
    /// The local rule's spreading depth, units (rounded up).
    pub min_spread_units: u32,
    /// `Config::free_transfer_cap`, cells a face a substep (0: none).
    pub transfer_cap: f64,
    /// `Pipes::spring_pool_columns`.
    pub pool_cap: u32,
}

pub fn params(w: &World) -> Params {
    let substeps = w.config.water_substeps.max(1);
    let min_spread = MIN_SPREAD_DEPTH_M / w.config.voxel_m;
    Params {
        pipes: pipe_params(&w.config),
        dt: w.water_dt() / f64::from(substeps),
        substeps,
        min_spread_units: (min_spread * f64::from(ONE)).ceil().clamp(0.0, f64::from(ONE)) as u32,
        transfer_cap: w.config.free_transfer_cap,
        pool_cap: w.config.pipes.spring_pool_columns.max(1) as u32,
    }
}

/// **Where free water meets the soil** (`water::infiltrate`): per column, each permeable soil
/// run's top row's cell over it, with the run's flux a substep, units. Static while the
/// terrain and the raised lakes stand; [`rooms`] gives each run's room every tick.
#[derive(Clone, Debug, Default)]
pub struct Infiltration {
    /// Per column, the first entry; `plane + 1` of them.
    pub offsets: Vec<u32>,
    /// Per entry: the row of the cell over the run, and the flux a substep, units.
    pub rows: Vec<u32>,
    pub flux: Vec<u32>,
    /// Per entry: the run (`Soil`'s slot index).
    runs: Vec<u32>,
    key: (u64, usize, u64),
}

impl Infiltration {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Whether this table is the world's as it stands.
    pub fn is_for(&self, w: &World) -> bool {
        !self.offsets.is_empty() && self.key == infiltration_key(w)
    }
}

fn infiltration_key(w: &World) -> (u64, usize, u64) {
    let sub_dt = DT / f64::from(w.config.water_substeps.max(1));
    (w.terrain_version, w.config.raised_lakes.len(), sub_dt.to_bits())
}

pub fn infiltration(w: &mut World) -> Infiltration {
    ensure_sets(w);
    let seal = if w.config.raised_lakes.is_empty() {
        crate::raised::Seal::default()
    } else {
        std::mem::take(&mut w.raised_seal).ensure(w)
    };
    let plane = w.config.width as usize * w.config.depth as usize;
    let height = w.config.height as usize;
    let sub_dt = DT / f64::from(w.config.water_substeps.max(1));
    let unit = unit_m3(w);
    let mut t = Infiltration {
        offsets: Vec::with_capacity(plane + 1),
        key: infiltration_key(w),
        ..Infiltration::default()
    };
    for col in 0..plane {
        t.offsets.push(t.rows.len() as u32);
        for r in w.soil.col_range(w.soil.soil_col(col)) {
            let run = w.soil.run(r);
            if w.config.materials.permeability_per_s(run.material) <= 0.0 {
                continue;
            }
            let y = usize::from(run.hi) + 1;
            if y >= height || w.material[y * plane + col].is_solid() {
                continue;
            }
            if !seal.cols.is_empty() && crate::raised::Seal::holds(&seal.cols, col, y) {
                continue;
            }
            let flux = (pore_flux_m3(run.material, &w.config, sub_dt) / unit).floor().clamp(0.0, f64::from(u32::MAX));
            t.rows.push(y as u32);
            t.flux.push(flux as u32);
            t.runs.push(r as u32);
        }
    }
    t.offsets.push(t.rows.len() as u32);
    if !w.config.raised_lakes.is_empty() {
        w.raised_seal = seal;
    }
    t
}

/// Each entry's room this tick, units (rounded down: the GPU never fills past it).
pub fn rooms(w: &World, t: &Infiltration, out: &mut Vec<u32>) {
    rooms_on(w, t, out, crate::world::default_threads())
}

pub fn rooms_on(w: &World, t: &Infiltration, out: &mut Vec<u32>, threads: usize) {
    let _ = threads;
    let unit = unit_m3(w);
    let room = |r| room_units(w, r, unit);
    out.clear();
    // On the water pool when it pays (GPU-WATER-FIX: a quarter of a million runs on World 5).
    #[cfg(feature = "parallel")]
    {
        if pooled(w.config.width as usize * w.config.depth as usize, threads) {
            use rayon::prelude::*;
            out.resize(t.runs.len(), 0);
            cubarium_rules::water::host::pool(threads).install(|| {
                out.par_chunks_mut(4096).zip(t.runs.par_chunks(4096)).for_each(|(o, r)| {
                    for (o, &r) in o.iter_mut().zip(r) {
                        *o = room(r);
                    }
                });
            });
            return;
        }
    }
    out.extend(t.runs.iter().map(|&r| room(r)));
}

/// Capacity depends on soil buckets, including withdrawals by biology. A new table,
/// changed materials, or a dense/expired soil journal needs a complete room calculation.
#[derive(Default)]
pub struct RoomCache {
    values: Vec<u32>,
    previous: Option<RoomVersion>,
    dense_receipts: bool,
}

struct RoomVersion {
    soil: (u64, u64),
    materials: crate::Materials,
    unit: u64,
    table: (u64, usize, u64),
}

impl RoomCache {
    pub fn values(&self) -> &[u32] { &self.values }

    /// A downpour already tells us when a linear refresh will be cheaper than
    /// sealing the journal and projecting its bricks back onto infiltration runs.
    pub fn note_receipts(&mut self, got: &[u32]) {
        self.dense_receipts = !got.is_empty() && got.iter().filter(|&&v| v != 0).count() > got.len() / 2;
    }

    /// Number of infiltration entries whose capacity was calculated.
    pub fn refresh(&mut self, w: &World, table: &Infiltration, threads: usize) -> usize {
        if std::mem::take(&mut self.dense_receipts) {
            // No key was taken. The first sparse tick rebuilds once to establish
            // a key, including any intervening plant withdrawals or terrain edit.
            self.previous = None;
            rooms_on(w, table, &mut self.values, threads);
            return self.values.len();
        }
        if table.is_empty() {
            self.values.clear();
            self.previous = None;
            return 0;
        }
        let journal = w.soil.journal();
        let mats = w.config.materials;
        let unit = unit_m3(w);
        let changes = self.previous.as_ref()
            .filter(|v| v.materials == mats && v.unit == unit.to_bits() && v.table == table.key)
            .and_then(|v| journal.changes_since(v.soil));
        let soil = changes.as_ref().map_or_else(|| journal.key(), |c| c.key());
        self.previous = Some(RoomVersion { soil, materials: mats, unit: unit.to_bits(), table: table.key });
        if let Some(changed) = changes.filter(|c| !c.is_dense()) {
            if changed.is_empty() { return 0; }
            let brick = crate::water_journal::BRICK;
            let (width, depth) = (w.config.width, w.config.depth);
            let mut tiles: Vec<_> = changed.iter().map(|(x, _, z)| (z, x)).collect();
            tiles.sort_unstable();
            tiles.dedup();
            // Once most brick columns are dirty, the water pool's linear pass is cheaper.
            if tiles.len() * 2 < (width.div_ceil(brick) * depth.div_ceil(brick)) as usize {
                let mut entries = 0;
                for (bz, bx) in tiles {
                    for z in bz * brick..((bz + 1) * brick).min(depth) {
                        let first = (z * width + bx * brick) as usize;
                        let end = (z * width + ((bx + 1) * brick).min(width)) as usize;
                        for e in table.offsets[first] as usize..table.offsets[end] as usize {
                            self.values[e] = room_units(w, table.runs[e], unit);
                            entries += 1;
                        }
                    }
                }
                return entries;
            }
        }
        rooms_on(w, table, &mut self.values, threads);
        self.values.len()
    }
}

fn room_units(w: &World, run: u32, unit: f64) -> u32 {
    (w.soil.room(&w.config.materials, run as usize, 0) / unit).floor().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// The tick's sky and springs for the GPU.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// The closed budget's reserved rain, units.
    pub rain_units: u64,
    /// The open budget's rain a sky cell, units (floored; [`Plan::rain_open_exact`] unfloored, so
    /// a caller can carry the fraction from tick to tick).
    pub rain_open_units: u32,
    pub rain_open_exact: f64,
    /// The evaporation a sky-open surface gives, units.
    pub evap_units: u32,
    /// Per substep, `sources` wants of `(x, y, z, units lo, units hi)`, substep-major.
    pub sources: Vec<[u32; 5]>,
    pub n_sources: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// Out of the aquifer: the head-driven seep, a raised lake's feed.
    Aquifer,
    /// The stream (`reentry`): out of the aquifer, the Core's reservoir, or the sky.
    Stream,
}

/// What [`begin`] took from the stores, for [`finish`] to settle.
#[derive(Debug, Default)]
pub struct Pending {
    sky: SkyCapture,
    /// Per source in [`Plan::sources`] order: its store and its want, m³.
    sources: Vec<Option<(Source, f64)>>,
}

/// **The tick's start, on the CPU**: the weather (its rain reserved, not spread), the
/// evaporation draw, and every substep's spring wants, each store debited as if the GPU places
/// all of it ([`finish`] refunds what it did not). Wakes every sleeping column: the GPU has no
/// sleep, so a CPU tick after a GPU one starts awake.
pub fn begin(w: &mut World) -> (Plan, Pending) {
    super::begin(w);
    w.water_sleep = SleepCache { force_written: w.water_sleep.force_written, ..SleepCache::default() };
    let unit = unit_m3(w);
    let mut plan = Plan::default();
    let mut pending = Pending::default();

    w.sky_capture = Some(SkyCapture::default());
    rain(w);
    let sky = w.sky_capture.take().unwrap_or_default();
    plan.rain_units = floor_units(w, sky.reserved_m3);
    plan.rain_open_units = floor_units(w, sky.open_m3_per_cell).min(u64::from(ONE)) as u32;
    plan.rain_open_exact = if sky.open_m3_per_cell > 0.0 { (sky.open_m3_per_cell / unit_m3(w)).min(f64::from(ONE)) } else { 0.0 };
    pending.sky = sky;

    let air = if w.config.closed_water_budget {
        crate::weather::evaporation_scale(&w.config.climate, w.rh(), w.weather.temp_c)
    } else {
        1.0
    };
    // A near sun dries harder under either budget (SEASONS-YEAR, `World::life_heat`: 1 at
    // a heat effect of 0).
    let scale = air * w.life_heat();
    let per_column = w.config.evaporation_m_per_s * DT * w.config.cell_area() * scale;
    plan.evap_units = if per_column > 0.0 { (per_column / unit).round().min(f64::from(ONE)) as u32 } else { 0 };

    let substeps = w.config.water_substeps.max(1);
    let frac = 1.0 / f64::from(substeps);
    let mut subs: Vec<Vec<((u32, u32, u32), f64, Source)>> = Vec::with_capacity(substeps as usize);
    for _ in 0..substeps {
        let mut rec: Vec<((u32, u32, u32), f64, Source)> = Vec::new();
        let mut cols = Vec::new();
        {
            let mut take = |_: &mut World, cell: (u32, u32, u32), want: f64, _: &mut Vec<usize>| {
                rec.push((cell, want, Source::Aquifer));
                want
            };
            aquifer_seep_deliver(w, frac, &mut cols, &mut take);
        }
        {
            let mut take = |_: &mut World, cell: (u32, u32, u32), want: f64, _: &mut Vec<usize>| {
                rec.push((cell, want, Source::Stream));
                want
            };
            let got = reentry_deliver(w, frac, &mut cols, &mut take);
            w.spring_tick_m3 += got;
        }
        {
            let mut take = |_: &mut World, cell: (u32, u32, u32), want: f64, _: &mut Vec<usize>| {
                rec.push((cell, want, Source::Aquifer));
                want
            };
            raised_feed_deliver(w, frac, &mut cols, &mut take);
        }
        subs.push(rec);
    }
    let n = subs.iter().map(Vec::len).max().unwrap_or(0);
    plan.n_sources = n as u32;
    for rec in &subs {
        for k in 0..n {
            match rec.get(k) {
                Some(&((x, y, z), want, kind)) if want > 0.0 => {
                    let u = floor_units(w, want);
                    plan.sources.push([x, y, z, u as u32, (u >> 32) as u32]);
                    pending.sources.push(Some((kind, want)));
                }
                Some(&(_, want, kind)) => {
                    plan.sources.push([u32::MAX, 0, 0, 0, 0]);
                    pending.sources.push(Some((kind, want.max(0.0))));
                }
                None => {
                    plan.sources.push([u32::MAX, 0, 0, 0, 0]);
                    pending.sources.push(None);
                }
            }
        }
    }
    (plan, pending)
}

/// What the CPU wrote since the GPU last read back, grouped by column for the GPU.
pub enum Writes {
    /// Send everything ([`fills`]): no key, another journal, or most of the world changed.
    All,
    /// Per written column `(column, first pair, pairs)`, and the pairs `(row, fill units)`.
    Cells { groups: Vec<[u32; 3]>, pairs: Vec<[u32; 2]> },
}

/// **The CPU's writes since key `since`** (the change journal: whole bricks, so it over-sends,
/// never under-sends). Snaps each sent cell to the units it is sent as, so the world's water is
/// what the GPU holds to the bit (a CPU write is an `f64`; the difference is under a unit, too
/// small to mark; [`book_snap`] settles it).
pub fn writes(w: &mut World, since: Option<(u64, u64)>) -> Writes {
    writes_for_upload(w, since, None)
}

/// Values upload and weather preparation can change before biology reads the world.
/// Only non-representable fills need saving. Pore water stays in place until readback.
pub struct BeforeWater {
    snaps: Vec<(usize, f64)>,
    weather: crate::weather::Weather,
    ledger: crate::Ledger,
    aquifer: f64,
    atmosphere: f64,
    cloud: f64,
    reservoir: f64,
    spring: f64,
}

impl BeforeWater {
    pub fn new(w: &World) -> Self {
        Self {
            snaps: Vec::new(), weather: w.weather.clone(), ledger: w.ledger.clone(),
            aquifer: w.aquifer_m3, atmosphere: w.atmosphere_m3, cloud: w.cloud_m3,
            reservoir: w.reservoir_m3, spring: w.spring_tick_m3,
        }
    }

    pub fn saved_fills(&self) -> usize { self.snaps.len() }

    fn swap(&mut self, w: &mut World) {
        use std::mem::swap;
        swap(&mut self.weather, &mut w.weather);
        swap(&mut self.ledger, &mut w.ledger);
        swap(&mut self.aquifer, &mut w.aquifer_m3);
        swap(&mut self.atmosphere, &mut w.atmosphere_m3);
        swap(&mut self.cloud, &mut w.cloud_m3);
        swap(&mut self.reservoir, &mut w.reservoir_m3);
        swap(&mut self.spring, &mut w.spring_tick_m3);
        let free = w.free.cells_unjournaled();
        for (i, f) in &mut self.snaps {
            swap(f, &mut free[*i]);
            if (*f > 0.0) != (free[*i] > 0.0) {
                w.wet.set(*i, free[*i] > 0.0);
            }
        }
    }

    pub fn read(&mut self, w: &mut World, read: impl FnOnce(&World)) {
        crate::voxel_spot!("gpu.frozen_swap", { self.swap(w) });
        read(w);
        crate::voxel_spot!("gpu.frozen_swap", { self.swap(w) });
    }

    /// [`BeforeWater::read`] with `beside` run on its own thread (`water-submit`) meanwhile, on
    /// the same frozen world, shared: what the device needs that only reads the world (the
    /// soil's rooms) and the device's submission, kept off the reader's thread. Both have
    /// finished before the world is swapped back; a panic in `beside` is raised here.
    pub fn read_beside<R: Send>(&mut self, w: &mut World, read: impl FnOnce(&World), beside: impl FnOnce(&World) -> R + Send) -> R {
        crate::voxel_spot!("gpu.frozen_swap", { self.swap(w) });
        let frozen: &World = w;
        let out = std::thread::scope(|s| {
            let side = std::thread::Builder::new()
                .name("water-submit".into())
                .spawn_scoped(s, move || beside(frozen))
                .expect("spawn the water's submit thread");
            read(frozen);
            side.join()
        });
        crate::voxel_spot!("gpu.frozen_swap", { self.swap(w) });
        out.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }
}

fn remember(before: &mut Option<&mut BeforeWater>, i: usize, old: f64, units: u32) {
    if let Some(b) = before && old.to_bits() != fraction(units).to_bits() {
        b.snaps.push((i, old));
    }
}

pub fn writes_for_upload(w: &mut World, since: Option<(u64, u64)>, mut before: Option<&mut BeforeWater>) -> Writes {
    let Some(since) = since else { return Writes::All };
    let Some(changes) = crate::voxel_spot!("gpu.write_journal", { w.free.journal().changes_since(since) }) else { return Writes::All };
    // GPU-WATER-FIX: the exact cells when every write since the key went through the cell log
    // (`FreeWater::log_take`): a tick's lake drain, outlet, spring and spills, not their bricks.
    if let Some(log) = w.free.log_take() {
        return exact_writes(w, log, before);
    }
    if changes.is_dense() {
        return Writes::All;
    }
    if changes.is_empty() {
        return Writes::Cells { groups: Vec::new(), pairs: Vec::new() };
    }
    let (width, depth, height) = (w.config.width, w.config.depth, w.config.height);
    let plane = width as usize * depth as usize;
    let b = crate::water_journal::BRICK;
    // GPU-WATER-FIX: the bricks by brick column, then each column's rows bottom up, so the
    // groups come out one per column in order with no sort of the cells (sorting a million
    // cells a tick was most of the leg's CPU time).
    let bx_n = width.div_ceil(b);
    let mut bricks: Vec<(u32, u32)> = changes.iter().map(|(bx, by, bz)| (bz * bx_n + bx, by)).collect();
    bricks.sort_unstable();
    let material = &w.material;
    let free = w.free.cells_for_gpu_snap();
    let mut groups: Vec<[u32; 3]> = Vec::new();
    let mut pairs: Vec<[u32; 2]> = Vec::with_capacity(bricks.len() * (b * b * b) as usize);
    let mut dried = Vec::new();
    let mut gained = 0.0;
    let mut at = 0;
    while at < bricks.len() {
        let bcol = bricks[at].0;
        let mut end = at;
        while end < bricks.len() && bricks[end].0 == bcol {
            end += 1;
        }
        let (bx, bz) = (bcol % bx_n, bcol / bx_n);
        for z in bz * b..((bz + 1) * b).min(depth) {
            for x in bx * b..((bx + 1) * b).min(width) {
                let col = z * width + x;
                let first = pairs.len() as u32;
                for &(_, by) in &bricks[at..end] {
                    for y in by * b..((by + 1) * b).min(height) {
                        let i = y as usize * plane + col as usize;
                        let f = free[i];
                        let u = units(f);
                        // The snap: the world holds exactly what the GPU will.
                        if u == 0 && f > 0.0 {
                            dried.push(i);
                        }
                        gained += snapped(material[i].is_solid(), f, u);
                        remember(&mut before, i, f, u);
                        free[i] = fraction(u);
                        pairs.push([y, u]);
                    }
                }
                let n = pairs.len() as u32 - first;
                if n > 0 {
                    groups.push([col, first, n]);
                }
            }
        }
        at = end;
    }
    let gained = gained * voxel(w);
    for i in dried {
        w.wet.set(i, false);
    }
    book_snap(w, gained);
    Writes::Cells { groups, pairs }
}

/// [`writes`] from the cell log: each logged cell once, by column then row.
fn exact_writes(w: &mut World, log: Vec<u32>, mut before: Option<&mut BeforeWater>) -> Writes {
    let plane = w.config.width as usize * w.config.depth as usize;
    let mut keys: Vec<u64> = log.iter().map(|&i| ((i as usize % plane) as u64) << 32 | (i as usize / plane) as u64).collect();
    keys.sort_unstable();
    keys.dedup();
    let material = &w.material;
    let free = w.free.cells_for_gpu_snap();
    let mut groups: Vec<[u32; 3]> = Vec::new();
    let mut pairs: Vec<[u32; 2]> = Vec::with_capacity(keys.len());
    let mut dried = Vec::new();
    let mut gained = 0.0;
    for k in keys {
        let (col, y) = ((k >> 32) as u32, k as u32);
        let i = y as usize * plane + col as usize;
        let f = free[i];
        let u = units(f);
        if u == 0 && f > 0.0 {
            dried.push(i);
        }
        gained += snapped(material[i].is_solid(), f, u);
        remember(&mut before, i, f, u);
        free[i] = fraction(u);
        match groups.last_mut() {
            Some(g) if g[0] == col => g[2] += 1,
            _ => groups.push([col, pairs.len() as u32, 1]),
        }
        pairs.push([y, u]);
    }
    let gained = gained * voxel(w);
    for i in dried {
        w.wet.set(i, false);
    }
    book_snap(w, gained);
    Writes::Cells { groups, pairs }
}

/// **Every cell's fill, units**, snapping the world to them (a full upload; [`book_snap`]
/// settles the rounding).
pub fn fills(w: &mut World) -> Vec<u32> {
    fills_for_upload(w, None)
}

pub fn fills_for_upload(w: &mut World, mut before: Option<&mut BeforeWater>) -> Vec<u32> {
    super::begin(w);
    let material = &w.material;
    let free = w.free.cells_for_gpu_snap();
    let mut out = Vec::with_capacity(free.len());
    let mut dried = Vec::new();
    let mut gained = 0.0;
    for (i, f) in free.iter_mut().enumerate() {
        let u = units(*f);
        gained += snapped(material[i].is_solid(), *f, u);
        if u == 0 && *f > 0.0 {
            dried.push(i);
        }
        remember(&mut before, i, *f, u);
        *f = fraction(u);
        out.push(u);
    }
    for i in dried {
        w.wet.set(i, false);
    }
    let gained = gained * voxel(w);
    book_snap(w, gained);
    out
}

/// The faces' discharges per column (`+x`, `+z`, m²/s) and the last call's fastest face.
pub fn pipe_state(w: &mut World) -> (Vec<[f32; 2]>, f32) {
    let plane = w.config.width as usize * w.config.depth as usize;
    w.pipe_flow.ensure(plane);
    let q = w.pipe_flow.x.iter().zip(&w.pipe_flow.z).map(|(&x, &z)| [x as f32, z as f32]).collect();
    (q, w.pipe_flow.speed as f32)
}

/// Install a complete, immutable checkpoint. Reading or cloning the world after the
/// GPU goes away still needs only this already-mapped memory.
pub fn defer_pipe_state(w: &mut World, speed: f32, read: impl FnOnce() -> (Vec<f64>, Vec<f64>) + Send + Sync + 'static) {
    w.pipe_flow = PipeFlow::Device(std::sync::LazyLock::new(Box::new(move || {
        let (x, z) = read();
        PipeValues { x, z, speed: f64::from(speed) }
    })));
}

/// The free water's journal key now (sealing every write so far), and the cell log restarted
/// with it: [`writes`] then sends exactly the cells written after this point when it can.
pub fn key(w: &mut World) -> (u64, u64) {
    let k = w.free.journal().key();
    w.free.log_restart();
    k
}

/// The world's water as the GPU tick's cells come back.
pub struct Mirror<'a> {
    free: &'a mut crate::water_journal::FreeWater,
    wet: &'a mut crate::sparse::CellSet,
}

pub fn mirror(w: &mut World) -> Mirror<'_> {
    Mirror { free: &mut w.free, wet: &mut w.wet }
}

impl Mirror<'_> {
    /// Cell `i` now holds `u` units.
    #[inline]
    pub fn put(&mut self, i: usize, u: u32) {
        let new = fraction(u.min(ONE));
        let old = self.free[i];
        if old.to_bits() != new.to_bits() {
            self.free.set(i, new);
            if (old > 0.0) != (new > 0.0) {
                self.wet.set(i, new > 0.0);
            }
        }
    }
}

/// A complete readback: one final fill per changed cell, or the whole field if the
/// device's list overflowed. A failed read never partially updates the CPU mirror.
pub enum Fills {
    Cells(Vec<[u32; 2]>),
    All(Vec<u32>),
}

impl Fills {
    /// Every positive infiltration called put(), even when the cell ended the tick dry.
    /// Preserve the CPU's column order when a full soil run spills to a neighbour.
    pub fn infiltration_columns(&self, plane: usize, table: &Infiltration, got: &[u32]) -> Vec<u32> {
        let mut columns = Vec::new();
        match self {
            Self::Cells(cells) if cells.len() >= plane.div_ceil(64) => {
                // A bit per column also orders the receipts. Keep the short-list
                // path below for large worlds with only a handful of deltas.
                let mut seen = vec![0u64; plane.div_ceil(64)];
                for &[i, _] in cells {
                    let col = i as usize % plane;
                    seen[col / 64] |= 1 << (col % 64);
                }
                for (word, mut bits) in seen.into_iter().enumerate() {
                    while bits != 0 {
                        columns.push((64 * word + bits.trailing_zeros() as usize) as u32);
                        bits &= bits - 1;
                    }
                }
            }
            Self::Cells(cells) => {
                for &[i, _] in cells {
                    let col = (i as usize % plane) as u32;
                    if columns.last() != Some(&col) { columns.push(col); }
                }
                columns.sort_unstable();
                columns.dedup();
            }
            Self::All(_) => {
                // No delta list. Use the receipts, including those from cells now dry.
                for (e, _) in got.iter().enumerate().filter(|(_, units)| **units != 0) {
                    let col = table.offsets.partition_point(|&off| off as usize <= e) as u32 - 1;
                    if columns.last() != Some(&col) { columns.push(col); }
                }
            }
        }
        columns
    }

    /// Each band owns its wet words and a disjoint slice of each free-water plane.
    pub fn scatter(&self, w: &mut World, threads: usize) {
        #[cfg(feature = "parallel")]
        {
            let plane = w.config.water_grid().plane();
            let n = match self { Self::Cells(pairs) => pairs.len(), Self::All(all) => all.len() };
            if pooled(plane, threads) && n >= SERIAL_BELOW_COLUMNS && let Some(wet) = w.wet.columns_mut() {
                use rayon::prelude::*;
                let width = plane.div_ceil(threads);
                let words = wet.len() / plane;
                let mut bands: Vec<_> = wet.chunks_mut(width * words)
                    .map(|wet| (wet, Vec::new(), Vec::new())).collect();
                let (free, marks) = w.free.split_mut();
                for row in free.chunks_mut(plane) {
                    for (band, slice) in bands.iter_mut().zip(row.chunks_mut(width)) {
                        band.1.push(slice);
                    }
                }
                let power_of_two = plane.is_power_of_two();
                let column = |i: usize| if power_of_two { i & (plane - 1) } else { i % plane };
                let row_shift = plane.trailing_zeros();
                if let Self::Cells(pairs) = self {
                    // Compact emits entire workgroup runs together. Assign their slices
                    // without copying the cell payload again when partitioning the bands.
                    let mut rest = pairs.as_slice();
                    while let Some(&[i, _]) = rest.first() {
                        let band = column(i as usize) / width;
                        let first = band * width;
                        // One band division per run. An out-of-order column below
                        // this band wraps to a distance greater than its width.
                        let len = rest[1..].iter()
                            .take_while(|p| column(p[0] as usize).wrapping_sub(first) < width)
                            .count() + 1;
                        let (run, tail) = rest.split_at(len);
                        bands[band].2.push(run);
                        rest = tail;
                    }
                }
                let count: isize = cubarium_rules::water::host::pool(threads).install(|| {
                    bands.into_par_iter().enumerate().map(|(band, (wet, mut rows, changes))| {
                        let first = band * width;
                        let mut count = 0isize;
                        let mut put = |cell: &mut f64, y: usize, col: usize, u: u32| {
                            let f = fraction(u.min(ONE));
                            if cell.to_bits() == f.to_bits() { return; }
                            if (*cell > 0.0) != (f > 0.0) {
                                let word = &mut wet[(col - first) * words + y / crate::world::MASK_ROWS];
                                *word ^= 1 << (y % crate::world::MASK_ROWS);
                                count += if f > 0.0 { 1 } else { -1 };
                            }
                            *cell = f;
                            marks.mark(col, y);
                        };
                        match self {
                            Self::Cells(_) => {
                                for &[i, u] in changes.into_iter().flatten() {
                                    let i = i as usize;
                                    let y = if power_of_two { i >> row_shift } else { i / plane };
                                    let col = column(i);
                                    put(&mut rows[y][col - first], y, col, u);
                                }
                            }
                            Self::All(all) => {
                                for (y, row) in rows.into_iter().enumerate() {
                                    for (j, cell) in row.iter_mut().enumerate() {
                                        put(cell, y, first + j, all[y * plane + first + j]);
                                    }
                                }
                            }
                        }
                        count
                    }).sum()
                });
                w.wet.adjust(count);
                return;
            }
        }
        let _ = threads;
        let mut mirror = mirror(w);
        match self {
            Self::Cells(cells) => {
                for &[i, u] in cells { mirror.put(i as usize, u); }
            }
            Self::All(all) => {
                for (i, &u) in all.iter().enumerate() { mirror.put(i, u); }
            }
        }
    }
}

/// What the GPU tick did, for [`finish`].
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    /// Rain credited (either budget), units.
    pub rain_units: u64,
    /// Evaporated, units.
    pub evap_units: u64,
    /// Per source in [`Plan::sources`] order: placed, units.
    pub placed: Vec<u64>,
    /// Per infiltration entry: what entered the run, units.
    pub got: Vec<u32>,
    /// What full columns could not take: `(column, units)`, and the rest the list had no room
    /// for.
    pub unplaced: Vec<(u32, u64)>,
    pub unplaced_rest: u64,
    /// The faces' discharges and the fastest face.
    pub q: Vec<[f32; 2]>,
    pub speed: f32,
}

/// **The tick's end, on the CPU**: settle what [`begin`] reserved against what the GPU did.
pub fn finish(w: &mut World, pending: Pending, infil: &Infiltration, out: Outcome) {
    finish_columns(w, pending, infil, out, None);
}

/// Settle changed columns in ascending order, retaining the original soil overflow order.
/// Every positive infiltration called the kernel's put(), including cells dry at tick end.
pub fn finish_columns(w: &mut World, pending: Pending, infil: &Infiltration, out: Outcome, columns: Option<&[u32]>) {
    finish_columns_on(w, pending, infil, out, columns, 1);
}

/// Settle a dense set of receipts across the caller's water pool.
pub fn finish_columns_on(w: &mut World, pending: Pending, infil: &Infiltration, out: Outcome, columns: Option<&[u32]>, threads: usize) {
    let unit = unit_m3(w);
    // Rain: credited; the closed budget refunds the rest to each store its share.
    let sky = pending.sky;
    let credited = out.rain_units as f64 * unit;
    if sky.reserved_m3 > 0.0 {
        let credited = credited.min(sky.reserved_m3);
        w.ledger.rain_in += credited;
        let refund = sky.reserved_m3 - credited;
        if refund > 0.0 {
            let to_cloud = if sky.from_cloud_m3 > 0.0 { refund * (sky.from_cloud_m3 / sky.reserved_m3) } else { 0.0 };
            w.cloud_m3 += to_cloud;
            w.ledger.cloud_rain -= to_cloud;
            w.atmosphere_m3 += refund - to_cloud;
            w.ledger.atmosphere_out -= refund;
        }
    } else if sky.open_m3_per_cell > 0.0 {
        w.ledger.rain_in += credited;
    }
    // Evaporation.
    let debited = out.evap_units as f64 * unit;
    if debited > 0.0 {
        w.ledger.evaporation_out += debited;
        release(w, debited);
    }
    // The springs: what did not emerge goes back where it came from.
    for (k, src) in pending.sources.iter().enumerate() {
        let Some((kind, want)) = *src else { continue };
        let placed = (out.placed.get(k).copied().unwrap_or(0) as f64 * unit).min(want);
        let refund = want - placed;
        if !(refund > 0.0) {
            continue;
        }
        match kind {
            Source::Aquifer => w.aquifer_m3 += refund,
            Source::Stream => {
                w.spring_tick_m3 -= refund;
                if w.config.reentry_from_aquifer && w.config.core.enabled {
                    w.reservoir_m3 += refund;
                    w.ledger.core_pumped -= refund;
                } else if w.config.reentry_from_aquifer {
                    w.aquifer_m3 += refund;
                } else {
                    w.atmosphere_m3 += refund;
                    w.ledger.atmosphere_out -= refund;
                    w.ledger.reentry_in -= refund;
                }
            }
        }
    }
    // Infiltration: into the top layer of each run; what a bucket could not take after all
    // (rounding) goes back to the cell it came from.
    let plane = w.config.width as usize * w.config.depth as usize;
    if !out.got.is_empty() {
        settle_infiltration(w, infil, &out.got, columns, threads);
    }
    // A column full to the ceiling: what it could not take goes to the nearest room.
    let height = w.config.height as usize;
    for &(col, u) in &out.unplaced {
        let from = (height - 1) * plane + col as usize;
        spill_to_nearest_void(w, from, u as f64 * unit);
    }
    if out.unplaced_rest > 0 {
        spill_to_nearest_void(w, (height - 1) * plane, out.unplaced_rest as f64 * unit);
    }
    // The pipes' state, kept for the save and for a CPU tick after.
    if out.q.len() == plane {
        w.pipe_flow.ensure(plane);
        for (c, q) in out.q.iter().enumerate() {
            w.pipe_flow.x[c] = f64::from(q[0]);
            w.pipe_flow.z[c] = f64::from(q[1]);
        }
        w.pipe_flow.speed = f64::from(out.speed);
    }
}

fn refund_infiltration(w: &mut World, i: usize, back: f64) {
    let put = add_free(w, i, back);
    if back > put {
        spill_to_nearest_void(w, i, back - put);
    }
}

fn settle_infiltration(w: &mut World, infil: &Infiltration, receipts: &[u32], columns: Option<&[u32]>, threads: usize) {
    let plane = w.config.water_grid().plane();
    let unit = unit_m3(w);
    #[cfg(feature = "parallel")]
    if columns.is_none() && pooled(plane, threads) {
        use rayon::prelude::*;
        let mats = w.config.materials;
        let (geo, chunks) = w.soil.column_chunks(BUCKET_GRAIN);
        let refunds: Vec<_> = cubarium_rules::water::host::pool(threads).install(|| {
            chunks.into_par_iter().map(|mut chunk| {
                let mut refunds = Vec::new();
                for col in chunk.first..chunk.first + chunk.columns() {
                    for e in infil.offsets[col] as usize..infil.offsets[col + 1] as usize {
                        let got = receipts.get(e).copied().unwrap_or(0);
                        if got == 0 { continue; }
                        let v = f64::from(got) * unit;
                        let back = v - chunk.infiltrate(&geo, &mats, col, infil.runs[e] as usize, v);
                        if back > 0.0 {
                            refunds.push((infil.rows[e] as usize * plane + col, back));
                        }
                    }
                }
                refunds
            }).collect()
        });
        // Neighbouring spills compete for free water. Refunds read no soil, so
        // applying them after the bucket writes in the original order is exact.
        for (i, back) in refunds.into_iter().flatten() {
            refund_infiltration(w, i, back);
        }
        return;
    }
    let _ = threads;
    let mats = w.config.materials;
    let mut settle_column = |col: usize| {
        let (a, b) = (infil.offsets[col] as usize, infil.offsets[col + 1] as usize);
        for e in a..b {
            let got = receipts.get(e).copied().unwrap_or(0);
            if got == 0 {
                continue;
            }
            let v = f64::from(got) * unit;
            let taken = w.soil.add_at(&mats, infil.runs[e] as usize, 0, v, Some(w.soil.soil_col(col)));
            let back = v - taken;
            if back > 0.0 {
                let i = infil.rows[e] as usize * plane + col;
                refund_infiltration(w, i, back);
            }
        }
    };
    if let Some(columns) = columns {
        for &col in columns { settle_column(col as usize); }
    } else {
        for col in 0..plane { settle_column(col); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

    #[test]
    fn water_reader_sees_pre_upload_fill_wet_set_and_weather() {
        let mut w = World::empty(Config { width: 8, depth: 4, height: 8, ..Config::default() });
        let i = w.config.index(1, 2, 1);
        let film = 0.25 / f64::from(ONE);
        w.free.set(i, film);
        w.wet.set(i, true);
        let mut start = BeforeWater::new(&w);
        let old = w.weather.clone();
        let sky = w.atmosphere_m3;
        fills_for_upload(&mut w, Some(&mut start));
        let (_plan, _pending) = begin(&mut w);
        let prepared = w.weather.clone();
        assert_eq!(start.snaps.len(), 1);
        start.read(&mut w, |w| {
            assert_eq!(w.free[i], film);
            assert!(w.wet.contains(i));
            assert_eq!(w.atmosphere_m3, sky);
            assert_eq!(w.weather, old);
        });
        assert_eq!(w.free[i], 0.0);
        assert!(!w.wet.contains(i));
        assert_eq!(w.weather, prepared);
    }

    /// GPU-BOOKENDS: what runs beside the reader runs on another thread, at the same time as
    /// the reader, on the same frozen world; the world is swapped back only after both.
    #[test]
    fn water_beside_runs_on_its_own_thread_with_the_reader_on_the_frozen_world() {
        use std::sync::Barrier;
        let mut w = World::empty(Config { width: 8, depth: 4, height: 8, ..Config::default() });
        let i = w.config.index(1, 2, 1);
        let film = 0.25 / f64::from(ONE);
        w.free.set(i, film);
        w.wet.set(i, true);
        let mut start = BeforeWater::new(&w);
        fills_for_upload(&mut w, Some(&mut start));
        let (_plan, _pending) = begin(&mut w);
        let prepared = w.weather.clone();
        let reader = std::thread::current().id();
        // Each side waits for the other: this returns only if both run at once.
        let met = Barrier::new(2);
        let side = start.read_beside(
            &mut w,
            |w| {
                assert_eq!(w.free[i], film);
                met.wait();
            },
            |w| {
                met.wait();
                (std::thread::current().id(), w.free[i], w.wet.contains(i))
            },
        );
        assert_ne!(side.0, reader, "beside ran on the reader's thread");
        assert_eq!((side.1, side.2), (film, true), "beside saw the frozen world");
        assert_eq!(w.free[i], 0.0);
        assert!(!w.wet.contains(i));
        assert_eq!(w.weather, prepared);
    }

    #[test]
    #[should_panic(expected = "the device side failed")]
    fn water_a_panic_beside_the_reader_reaches_the_caller() {
        let mut w = World::empty(Config { width: 8, depth: 4, height: 8, ..Config::default() });
        let mut start = BeforeWater::new(&w);
        start.read_beside(&mut w, |_| {}, |_| -> () { panic!("the device side failed") });
    }

    #[test]
    fn water_scatter_bands_update_tall_rows_counts_and_journal() {
        for width in [64, 65] {
            check_scattered_bands(width);
        }
    }

    fn check_scattered_bands(width: u32) {
        let mut w = World::empty(Config { width, depth: 8, height: 140, ..Config::default() });
        super::super::begin(&mut w);
        let plane = w.config.water_grid().plane();
        let key = w.free.journal().key();
        let mut changes = Vec::new();
        for c in (0..plane).rev() {
            let dry = plane + c;
            w.free.cells_unjournaled()[dry] = 0.5;
            w.wet.set(dry, true);
            changes.push([dry as u32, 0]);
            changes.push([(130 * plane + c) as u32, ONE / 4]);
        }
        Fills::Cells(changes).scatter(&mut w, 3);
        let marks = w.free.journal().changes_since(key).unwrap();
        assert_eq!(w.wet.len(), plane);
        for c in 0..plane {
            assert_eq!(w.free[plane + c], 0.0);
            assert!(!w.wet.contains(plane + c));
            assert_eq!(w.free[130 * plane + c], 0.25);
            assert!(w.wet.contains(130 * plane + c));
            assert!(marks.contains_cell(c as u32 % width, 130, c as u32 / width));
        }
    }

    #[test]
    fn water_room_cache_refreshes_a_changed_soil_bucket() {
        let mut w = World::empty(Config { width: 80, depth: 8, height: 8, initial_aquifer_head_m: 0.0, ..Config::default() });
        for x in [3, 67] {
            w.apply(crate::Command::SetMaterial { x, y: 1, z: 2, material: Material::Soil });
        }
        let table = infiltration(&mut w);
        let mut cache = RoomCache::default();
        assert_eq!(cache.refresh(&w, &table, 1), 2);
        assert_eq!(cache.refresh(&w, &table, 1), 0);
        let soil = table.runs[0] as usize;
        let m = w.config.materials;
        let room = w.soil.room(&m, soil, 0);
        assert!(w.soil.add(&m, soil, 0, room / 2.0) > 0.0);
        assert_eq!(cache.refresh(&w, &table, 1), 1);
        let mut dense = Vec::new();
        rooms_on(&w, &table, &mut dense, 1);
        assert_eq!(cache.values(), dense);
        cache.note_receipts(&[1, 1]);
        assert_eq!(cache.refresh(&w, &table, 2), 2);
        assert!(w.soil.take(&m, soil, 0, room / 4.0) > 0.0);
        assert_eq!(cache.refresh(&w, &table, 2), 2);
        rooms_on(&w, &table, &mut dense, 1);
        assert_eq!(cache.values(), dense);
        assert_eq!(cache.refresh(&w, &table, 1), 0);
    }

    #[test]
    fn water_infiltration_visits_a_changed_column_once_even_if_it_dried() {
        let plane = 262144;
        let table = Infiltration::default();
        let fills = Fills::Cells(vec![[17 + plane as u32, 0], [9, ONE], [17, 0]]);
        assert_eq!(fills.infiltration_columns(plane, &table, &[]), [9, 17]);

        let table = Infiltration { offsets: vec![0, 0, 2, 2, 3], ..Default::default() };
        let dense = Fills::All(vec![0; 4]);
        assert_eq!(dense.infiltration_columns(4, &table, &[1, 2, 3]), [1, 3]);
    }

    #[test]
    fn water_discharge_is_read_once_on_demand_and_saves_as_plain_faces() {
        let mut w = World::empty(Config { width: 8, depth: 4, height: 8, ..Config::default() });
        let reads = Arc::new(AtomicUsize::new(0));
        let count = reads.clone();
        defer_pipe_state(&mut w, 3.0, move || {
            count.fetch_add(1, Ordering::Relaxed);
            (vec![0.25; 32], vec![-0.5; 32])
        });
        let _ = w.view();
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        let loaded = World::load(&w.save()).unwrap();
        assert_eq!(loaded.pipe_flow.speed, 3.0);
        assert_eq!(loaded.pipe_faces().0, &[0.25; 32]);
        assert_eq!(w.pipe_faces().1, &[-0.5; 32]);
        assert_eq!(reads.load(Ordering::Relaxed), 1);
    }
}
