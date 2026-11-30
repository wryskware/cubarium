//! **Sleeping columns** (SLEEPING-WATER, `design/7_Research/fidelity-map-2026-10-18.md`
//! §1 (a); Wrysk 2026-10-18, "camera decides drawing only"): a wet column whose water has
//! stopped moving is skipped by the fall and the exchange until something moves it. Work is
//! saved where nothing is happening, never by where anybody is looking.
//!
//! # Exact rest under the local exchange
//!
//! (SLEEPING-WATER-R2.) Without the virtual pipes, a wet column is **at rest** when the
//! exchange made no proposal out of it, took none into it, and its water is **packed** after the fall (no wet
//! cell over a void cell with more than [`super::ROOM_EPS`] of room, [`loose`]). These are
//! exact tests, not tolerances. They can hold because the exchange has a fixed point: only a
//! roofed full cell carries head through submerged water ([`super::confined_words`]) and an
//! offer needs a drop above the deadband ([`super::Params::deadband`]). Before that, settled
//! water circulated (every full cell of a lake pushed with the highest surface within four
//! columns) and a lake relaxed towards level forever, so the first version of this rule had to
//! call a column at rest when its total moved by under `eps`, and a column carrying a steady
//! flow (a full passage, a lake fed at one end and drained at the other) has a constant total.
//!
//! After `rest_substeps` substeps at rest in a row a column falls asleep. Its water is a fixed
//! point of the fall and of its own exchange given its neighbours, so skipping it changes
//! nothing as long as neither it nor a neighbour changes.
//!
//! # Waking under the local exchange
//!
//! A sleeper runs neither the fall nor, normally, the exchange. It is **not** a wall:
//!
//! - an awake column's proposals into a sleeper are made and committed as always, and the
//!   sleeper wakes for the next substep (its water changed);
//! - a sleeper beside an awake wet column, or with confined rows (whose driving head comes from
//!   up to [`super::HEAD_PASSES`] columns away), has its heads computed and its proposals made
//!   like an awake column's; if it makes any, it wakes **in that substep** and they are
//!   committed. A sleeper's proposals depend only on its own water and its neighbours', so one
//!   with no awake neighbour and no confined rows has none to make;
//! - its signature (the sum of its fills) leaving the one it fell asleep with by more than
//!   `eps` wakes it: rain or delivered rain, infiltration, a seep, a drink, the lake drain,
//!   anything outside the exchange and the fall that writes free water. Changes too small to
//!   wake it add up until they do (checked by the fall, [`super::host::fall_free`]). This is
//!   the local rule's wake tolerance;
//! - the host says so ([`Sleep::wake`]: a terrain edit in or beside it).
//!
//! Under this local rule a disturbance crosses a sleeping region exactly as fast as an awake one, and
//! with nothing outside the exchange and the fall touching a sleeper, sleeping columns move
//! the same water as awake ones. Everything else still happens to a sleeper: it is rained on,
//! evaporates, infiltrates, drains and seeps as before, so conservation is exact.
//!
//! **Uniform evaporation.** A level lake evaporating at one rate everywhere stays level, so the
//! host moves an asleep column's anchor by what evaporation took from it ([`Sleep::discount`])
//! when it and every wet neighbour took the whole draw, and a lake sleeps through the draw.
//! Anywhere the draw is uneven the loss counts like any other change.
//!
//! Every decision is per column and reads only the water, the masks and this state, never
//! which thread computed what, so the serial and pooled drivers sleep and wake the same columns
//! and move the same water.
//!
//! # Still water and pools (LAKE-SLEEP)
//!
//! Under the virtual pipes ([`super::pipes`]) a lake is rarely at exact rest: on the wide
//! terrarium (seed 1, 15 sim minutes) the creek's water crosses the whole lake to its floor
//! drain, so every lake column moves 1e-6..1e-5 cells a substep across faces whose surfaces
//! differ by micrometres (median 3e-5 cells) at fractions of a millimetre a second; the
//! vertical terms (evaporation, the lake drain) are uniform to 1e-8. Under the rule above
//! only ~6 % of wet column-substeps slept. Three additions, all off at zero:
//!
//! - **Still faces.** A sky-open face whose surfaces differ by no more than the still head and
//!   whose flow is no faster than the still speed moves its water as always but marks nothing
//!   (`gave`, `took`, `woke`): a column whose faces are all still is at rest. A sleeper wakes
//!   only on a face past the wake factor times those thresholds — the hysteresis that stops a
//!   column on the edge from sleeping and waking every few substeps (without it each wake
//!   restarts its faces' flow and stirs its neighbours, and the lake churns).
//! - **Pools** ([`Sleep::share`]). Asleep sky-open columns joined over submerged faces share
//!   every change that reaches them between substeps, so a sleeping lake rises and falls as one
//!   body with the shape it fell asleep with, as micrometres of head would spread the change.
//!   A member's drift no longer makes the exchange look; a member whose own change is off its
//!   pool's mean by more than `pool_wake`, that would be drawn below its retention and held
//!   film, or that stands off a neighbour outside its pool over a conducting face, wakes.
//! - **Dormant sleepers.** A sleeper the exchange does not look at takes no part in the pipes
//!   at all (no stack read, no face).
//!
//! Measured on that world: 78 % of wet column-substeps asleep, the lake's face differences
//! distributed as awake (over 1e-4 cells on 8.9 % of faces asleep, 9.1 % awake).

use core::sync::atomic::Ordering::Relaxed;
use core::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64};

use super::host::{Exec, F64s, put_u8, put_u16, put_u32};
use super::{Grid, Layout, NONE, has_row, mask_rows};

/// The knobs, in cell units and substeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SleepParams {
    /// Cells of water: how far a sleeper's signature may drift from its anchor (changes from
    /// outside the exchange and the fall) before it wakes.
    pub eps: f64,
    /// Substeps in a row a column must stay at rest before it sleeps.
    pub rest_substeps: u32,
    /// Cells of water: a pool member whose own change since the last share differs from its
    /// pool's mean by more than this wakes instead of sharing it ([`Sleep::share`]). Zero: no
    /// pools.
    pub pool_wake: f64,
    /// Cells of head: a pool member whose surface stands off a neighbour outside the pool,
    /// or a roofed cell beside it, by more than this over a face that would conduct wakes
    /// (the pipes' waking head: the still head times the wake factor).
    pub edge_head: f64,
}

/// What [`Sleep::share`] reads of the world besides its water: each column's sky-open floor
/// (`height`: none), the void and soil rows (empty soil: every floor rock), the local
/// exchange's parameters, and the retention depth over `[rock, soil]` and the held film,
/// cells — the water a member must keep.
#[derive(Clone, Copy)]
pub struct PoolGround<'a> {
    pub sky: &'a [u32],
    pub void: &'a [u128],
    pub soil: &'a [u128],
    pub exchange: &'a super::Params,
    pub retain: [f64; 2],
    pub hold: f64,
}

/// Running totals since the state was built.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SleepStats {
    /// Substeps checked.
    pub substeps: u64,
    /// Wet-column substeps: every check's wet columns, summed.
    pub wet: u64,
    /// Of those, the asleep ones (skipped by the fall, and by the exchange unless an awake
    /// neighbour or confined rows made it look).
    pub asleep: u64,
    /// Columns woken, by any cause.
    pub wakes: u64,
    /// Of those, woken by their own signature.
    pub drift_wakes: u64,
    /// Of those, woken by the exchange: water proposed into it, or a proposal of its own once a
    /// neighbour moved.
    pub push_wakes: u64,
    /// Columns that fell asleep.
    pub sleeps: u64,
    /// Awake wet-column substeps measured, and of those the ones the exchange moved (a
    /// proposal out of or into it) and the ones loose after the fall.
    pub measured: u64,
    pub moved: u64,
    pub loose: u64,
    /// Sleeper substeps whose proposals the exchange made to see whether they wake.
    pub looked: u64,
    /// Wet cells at each check, summed; of those, the ones in sleepers the exchange skipped
    /// outright (asleep and not looked at).
    pub wet_cells: u64,
    pub skipped_cells: u64,
    /// Pools (LAKE-SLEEP): rebuilds of the pools, pool-member substeps shared, and members
    /// woken by the share (their own change off the pool's mean, or water down to their
    /// retention).
    pub pool_builds: u64,
    pub pooled: u64,
    pub pool_wakes: u64,
}

/// Diagnostic work in the last four substeps. Separate from the sleep decisions because
/// a freshly cloned write tracker may need an extra read.
#[derive(Clone, Copy, Debug, Default)]
pub struct SleepWork {
    pub visits: ColumnVisits,
    pub fill_reads: [u64; 4],
    pub pools_shared: [u64; 4],
}

/// Column numbers keep their plane indices. Workers mask their first and last word,
/// so even a range ending in the middle of a word visits each column exactly once.
#[derive(Clone, Default, Debug)]
pub struct ColumnSet {
    words: Vec<u64>,
}

impl ColumnSet {
    pub(super) fn reset(&mut self, plane: usize) {
        self.words.resize(plane.div_ceil(64), 0);
        self.words.fill(0);
    }

    pub(super) fn shared_empty(&mut self, plane: usize) -> &[AtomicU64] {
        self.reset(plane);
        AtomicU64::from_mut_slice(&mut self.words)
    }

    pub(super) fn insert(&mut self, col: usize) {
        self.words[col / 64] |= 1 << (col % 64);
    }

    pub(super) fn include(&mut self, grid: Grid, col: usize) {
        self.insert(col);
        for n in grid.neighbours(col) {
            if n != NONE { self.insert(n); }
        }
    }

    pub(super) fn all(&mut self, plane: usize) {
        self.words.resize(plane.div_ceil(64), 0);
        self.words.fill(u64::MAX);
        if plane % 64 != 0 {
            *self.words.last_mut().unwrap() = (1 << (plane % 64)) - 1;
        }
    }

    pub(super) fn bytes(&self) -> usize { self.words.capacity() * size_of::<u64>() }

    pub(super) fn len(&self) -> u64 {
        self.words.iter().map(|w| u64::from(w.count_ones())).sum()
    }

    pub(super) fn departed(&self, next: &Self, mut clear: impl FnMut(usize)) {
        for (k, (&old, &new)) in self.words.iter().zip(&next.words).enumerate() {
            let mut bits = old & !new;
            while bits != 0 {
                clear(k * 64 + bits.trailing_zeros() as usize);
                bits &= bits - 1;
            }
        }
    }
}

/// With no bitmap the same phase walks its original column range.
pub(super) fn columns(set: Option<&ColumnSet>, range: core::ops::Range<usize>) -> impl Iterator<Item = usize> + '_ {
    let mut word = range.start / 64;
    let mut bits = 0u64;
    let mut base = 0;
    let mut dense = range.clone();
    core::iter::from_fn(move || {
        let Some(set) = set else { return dense.next() };
        while bits == 0 {
            base = word * 64;
            if base >= range.end { return None; }
            bits = set.words[word] & (u64::MAX << range.start.saturating_sub(base));
            if range.end - base < 64 {
                bits &= (1 << (range.end - base)) - 1;
            }
            word += 1;
        }
        let col = base + bits.trailing_zeros() as usize;
        bits &= bits - 1;
        Some(col)
    })
}

/// Selection and visit counts for the CPU exchange. A caller supplying its own sleep
/// masks can omit this and run the full plane.
pub struct ColumnPass<'a> {
    pub(super) set: &'a mut ColumnSet,
    pub(super) dense: bool,
    pub(super) flow_checked: bool,
    pub(super) visits: &'a mut ColumnVisits,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct ColumnVisits {
    pub pipes: u64,
    pub rule: u64,
    pub head: u64,
    pub update: u64,
    pub clears: u64,
}

/// What the exchange reads and writes for one substep of sleeping columns. Per column.
pub struct SleepPass<'a> {
    pub columns: Option<ColumnPass<'a>>,
    /// Nonzero: the column is asleep — it makes no proposals unless it is looked at and wakes.
    pub asleep: &'a [u8],
    /// Nonzero: phase A computes the column's heads (it is awake and wet, or asleep beside an
    /// awake wet column) and, if asleep, it is **looked at**: its proposals are made, and if it
    /// makes any it wakes. The exchange also looks at every sleeper with confined rows.
    pub heads: &'a [u8],
    /// Out: set nonzero for a sleeper that made a proposal (and so ran) this substep — for the
    /// pipes, one across a face that stirs (LAKE-SLEEP's still faces mark nothing).
    pub woke: &'a mut [u8],
    /// Out: set nonzero for a column that made a proposal this substep (the pipes: across a
    /// stirring face).
    pub gave: &'a mut [u8],
    /// Out: set nonzero for a column that was proposed into this substep (the pipes: across a
    /// stirring face).
    pub took: &'a mut [u8],
}

/// What the fall reads to skip sleepers and wake the drifted ones ([`super::host::fall_free`]).
#[derive(Clone, Copy)]
pub struct SleepFall<'a> {
    pub asleep: &'a [u8],
    pub anchor: &'a [f64],
    pub eps: f64,
}

/// Asleep: skipped by the fall and the exchange.
const ASLEEP: u8 = 1;

/// The per-column sleep state of one world's water. A cache: a fresh one has every column
/// awake, so dropping it costs at most `rest_substeps` of work and changes no water.
#[derive(Clone, Debug, Default)]
pub struct Sleep {
    plane: usize,
    /// Per column: 0 awake, [`ASLEEP`].
    asleep: Vec<u8>,
    /// Per column: substeps at rest in a row.
    quiet: Vec<u16>,
    /// Per column: the signature it sleeps on.
    anchor: Vec<f64>,
    /// Columns the host woke, applied before the next fall.
    pending: Vec<u32>,
    /// Per column, this substep: awake and wet; drifted (asleep, its signature off its anchor
    /// by more than `eps`); heads computed (looked at, if asleep); the exchange's outputs.
    run: Vec<u8>,
    /// Wet membership at the previous check, including sleepers. A drying column must
    /// still make its neighbours look after it has disappeared from the current wet set.
    wet: Vec<u32>,
    asleep_cells: u64,
    flow_checked: bool,
    active: ColumnSet,
    previous: ColumnSet,
    force_plane: bool,
    drifted: Vec<u8>,
    heads: Vec<u8>,
    woke: Vec<u8>,
    gave: Vec<u8>,
    took: Vec<u8>,
    any_asleep: bool,
    /// The sleeping pools (LAKE-SLEEP, [`Sleep::share`]).
    pools: Pools,
    pub stats: SleepStats,
    pub work: SleepWork,
}

/// Not in a pool.
const NO_POOL: u32 = u32::MAX;

/// Substeps the pools may go without a build after members left them (a cache policy: a
/// departed member is skipped, and a pool it bridged shares through it, through its water,
/// until then; a host's wake, a sleeper that dried or came loose, or a member drying out
/// builds them at once). Numerics, not a world number.
const REBUILD_SUBSTEPS: u32 = 64;

/// The sleeping pools (LAKE-SLEEP): a cache over the asleep columns, never saved; a fresh one
/// has none, and the next share builds them.
#[derive(Clone, Debug, Default)]
struct Pools {
    /// Per column: its pool, or [`NO_POOL`].
    of: Vec<u32>,
    /// Each pool's members in the order they joined. One that left stays listed, skipped
    /// (`of` no longer names the pool), until the next build; a pool merged into another is
    /// left empty.
    lists: Vec<Vec<u32>>,
    /// Columns that fell asleep this substep, column order: they join at the share.
    fresh: Vec<u32>,
    /// Members left since the last build (a pool may have come apart).
    left: bool,
    /// Build before the next share.
    hard: bool,
    since_build: u32,
    /// Per column, this substep's share: the member's change (then its correction), its depth
    /// over its floor, its surface row, and 0 (no share), 1 (shares) or 2 (off its pool's
    /// edge: it wakes).
    d: Vec<f64>,
    h: Vec<f64>,
    t: Vec<u32>,
    /// The stack at the last share. A NaN surface requires a read.
    surface: Vec<f64>,
    /// The bottom-up sum below the stack's top, or the whole signature for a loose
    /// column. Keeping the actual sum preserves the rounding of nearly full rows.
    prefix: Vec<f64>,
    /// Fill in the first unfilled row of a packed stack, or NaN for other shapes.
    top_fill: Vec<f64>,
    k: Vec<u8>,
    /// The build's union-find parents and surfaces, per column.
    uf: Vec<u32>,
    eta: Vec<f64>,
    /// Per column, the last pass that listed it, and the pass count: each member is shared once.
    stamp: Vec<u32>,
    pass: u32,
}

impl Pools {
    fn sized(plane: usize) -> Pools {
        Pools {
            of: vec![NO_POOL; plane],
            hard: true,
            d: vec![0.0; plane],
            h: vec![0.0; plane],
            t: vec![0; plane],
            surface: vec![f64::NAN; plane],
            prefix: vec![0.0; plane],
            top_fill: vec![f64::NAN; plane],
            k: vec![0; plane],
            ..Pools::default()
        }
    }

    /// No pools; the next share builds them.
    fn clear(&mut self) {
        for list in &self.lists {
            for &c in list {
                self.of[c as usize] = NO_POOL;
            }
        }
        self.lists.clear();
        self.fresh.clear();
        self.hard = true;
    }

    /// Column `col` woke: it leaves its pool.
    #[inline]
    fn leave(&mut self, col: usize) {
        if let Some(p) = self.of.get_mut(col)
            && *p != NO_POOL
        {
            *p = NO_POOL;
            self.surface[col] = f64::NAN;
            self.left = true;
        }
    }
}

/// A column's signature: the sum of its fills over its wet rows, cells.
#[inline]
pub fn signature(plane: usize, col: usize, wet: &[u128], free: &[f64]) -> f64 {
    let mut s = 0.0;
    for y in mask_rows(wet) {
        s += free[y * plane + col];
    }
    s
}

/// Whether a column's water is **loose**: some wet cell stands over a void cell with more than
/// `room` of room, so the fall still has work in it (a film or a shower on its way down). A
/// packed column — every wet cell on ground or on a cell full to within `room` — has none.
/// `void` is the column's non-solid rows.
#[inline]
pub fn loose(plane: usize, col: usize, wet: &[u128], void: &[u128], free: &[f64], room: f64) -> bool {
    for y in mask_rows(wet) {
        if y > 0 && has_row(void, y - 1) && 1.0 - free[(y - 1) * plane + col] > room {
            return true;
        }
    }
    false
}

impl Sleep {
    /// Size the state for `plane` columns; a different size starts over with every column
    /// awake.
    pub fn ensure(&mut self, plane: usize) {
        if self.plane == plane && self.asleep.len() == plane {
            return;
        }
        let stats = self.stats;
        let mut active = ColumnSet::default();
        active.all(plane);
        *self = Sleep {
            plane,
            asleep: vec![0; plane],
            quiet: vec![0; plane],
            anchor: vec![0.0; plane],
            pending: Vec::new(),
            run: vec![0; plane],
            wet: vec![0; plane],
            asleep_cells: 0,
            flow_checked: false,
            active,
            previous: ColumnSet::default(),
            force_plane: self.force_plane,
            drifted: vec![0; plane],
            heads: vec![0; plane],
            woke: vec![0; plane],
            gave: vec![0; plane],
            took: vec![0; plane],
            any_asleep: false,
            pools: Pools::sized(plane),
            stats,
            work: SleepWork::default(),
        };
    }

    /// Run the plane reference while retaining the same sleep and written flags.
    pub fn force_plane(&mut self, force: bool) {
        self.force_plane = force;
    }

    /// A column written after the fall and its four possible exchange neighbours.
    pub fn include_delivery(&mut self, grid: Grid, col: usize) {
        self.active.include(grid, col);
    }

    /// Overflow may have been placed anywhere reachable from a full column.
    pub fn include_plane(&mut self) {
        self.active.all(self.plane);
    }

    /// Every column awake, every quiet window restarted.
    pub fn reset(&mut self) {
        self.active.all(self.plane);
        self.asleep_cells = 0;
        self.asleep.fill(0);
        self.quiet.fill(0);
        self.pending.clear();
        self.any_asleep = false;
        self.clear_pools();
    }

    /// No pools: every column on its own.
    fn clear_pools(&mut self) {
        self.pools.clear();
        self.pools.surface.fill(f64::NAN);
    }

    /// Whether column `col` is a member of a sleeping pool.
    #[inline]
    pub fn in_pool(&self, col: usize) -> bool {
        self.pools.of.get(col).is_some_and(|&p| p != NO_POOL)
    }

    /// Wake column `col` before the next fall: a host's own reason.
    pub fn wake(&mut self, col: usize) {
        if col < self.plane && self.asleep[col] != 0 {
            self.pending.push(col as u32);
        }
    }

    /// Whether column `col` is asleep.
    #[inline]
    pub fn is_asleep(&self, col: usize) -> bool {
        self.asleep.get(col).is_some_and(|&a| a != 0)
    }

    /// Whether any column was asleep at the last check.
    pub fn any_asleep(&self) -> bool {
        self.any_asleep
    }

    /// Move asleep column `col`'s anchor by `taken` cells the host has decided do not break its
    /// rest (uniform evaporation, module doc).
    pub fn discount(&mut self, col: usize, taken: f64) {
        if self.is_asleep(col) {
            self.anchor[col] -= taken;
        }
    }

    /// A whole sky draw from a packed, partial top changes only its last addend.
    /// Keep the original anchor subtraction and the separately rounded bottom-up sum.
    /// Writes below the top, an unknown stack or an unfitted journal take the full check.
    pub fn discount_draws(
        &mut self, exec: &Exec<'_>, free: &[f64], marks: super::Marks<'_>, eps: f64,
        draw: impl Fn(usize) -> Option<f64> + Sync,
    ) -> u64 {
        let anchor = F64s::new(&mut self.anchor);
        let Pools { of, t, surface, top_fill, prefix, .. } = &mut self.pools;
        let surface = F64s::new(surface);
        let top_fill = F64s::new(top_fill);
        let plane = self.plane;
        exec.columns(plane, |cols| {
            let mut reads = 0;
            for col in cols {
                if self.asleep[col] == 0 { continue; }
                let Some(taken) = draw(col) else { continue };
                let new_anchor = anchor.load(col) - taken;
                anchor.store(col, new_anchor);
                let row = t[col];
                if of[col] == NO_POOL || !marks.only_row(col, row) || !surface.load(col).is_finite()
                    || !(top_fill.load(col) > 0.0) {
                    continue;
                }
                let fill = free[row as usize * plane + col];
                reads += 1;
                if super::is_full(fill) { continue; }
                top_fill.store(col, fill);
                surface.store(col, f64::from(row) + fill);
                if ((prefix[col] + fill) - new_anchor).abs() <= eps {
                    marks.checked_fall(col);
                }
                marks.anchored(col);
            }
            reads
        }).into_iter().sum()
    }

    /// **Before the fall**: size the state and wake every sleeper the host woke.
    pub fn begin(&mut self, plane: usize) {
        self.ensure(plane);
        for k in 0..self.pending.len() {
            let col = self.pending[k] as usize;
            if self.asleep[col] != 0 {
                self.asleep[col] = 0;
                self.quiet[col] = 0;
                self.stats.wakes += 1;
                self.pools.leave(col);
                self.pools.hard = true;
            }
        }
        self.pending.clear();
    }

    /// The fall's view: skip the sleepers, wake the ones that drifted more than `eps` or dried
    /// out. `None` when nothing is asleep.
    pub fn fall_view(&self, p: &SleepParams) -> Option<SleepFall<'_>> {
        self.any_asleep.then_some(SleepFall { asleep: &self.asleep, anchor: &self.anchor, eps: p.eps })
    }

    /// **After the fall**: the sleepers the fall woke wake, and the ones that drifted are
    /// marked, including any column that lost its last wet row; then which columns are awake
    /// and wet, and which have their heads computed (and
    /// are looked at, if asleep): awake wet columns, and sleepers beside one or beside or at a
    /// drifted one. Per column, on `exec`'s pool.
    pub fn after_fall<L: Layout>(
        &mut self,
        exec: &Exec<'_>,
        grid: Grid,
        layout: L,
        wet: &[u128],
        woken: &[u32],
        drifted: &[u32],
    ) {
        self.after_fall_with_faces(exec, grid, layout, wet, woken, drifted, None);
        // This public interface lends writable movement masks to arbitrary callers.
        // They may mark even a remote sleeper after the check.
        self.include_plane();
    }

    /// A saved face can still carry discharge after its column dries. Discover its owner
    /// during the same wet-mask walk so the pipes can retire that discharge. The CPU host
    /// registers late deliveries with `include_delivery` and unknown spill sites with
    /// `include_plane` before the next pass.
    pub fn after_fall_with_faces<L: Layout>(
        &mut self, exec: &Exec<'_>, grid: Grid, layout: L, wet: &[u128],
        woken: &[u32], drifted: &[u32], faces: Option<(&[f64], &[f64])>,
    ) {
        self.flow_checked = faces.is_some();
        let plane = grid.plane();
        self.stats.substeps += 1;
        for &col in woken {
            let col = col as usize;
            self.asleep[col] = 0;
            self.quiet[col] = 0;
            self.stats.wakes += 1;
            self.stats.drift_wakes += 1;
            // A member that came loose leaves its pool; one that dried out may have bared a
            // sill under it, so the pools are built again.
            if self.pools.of[col] != NO_POOL {
                self.pools.leave(col);
                self.pools.hard |= layout.column(wet, col).iter().all(|&m| m == 0);
            }
        }
        // A pool member's drift is its share of what reached its pool: [`Sleep::share`] deals
        // with it, so it does not make the exchange look.
        for &col in drifted {
            if self.pools.of[col as usize] == NO_POOL {
                self.drifted[col as usize] = 1;
            }
        }
        core::mem::swap(&mut self.previous, &mut self.active);
        self.active.reset(plane);
        let asleep = &self.asleep;
        let run = AtomicU8::from_mut_slice(&mut self.run);
        let previous_wet = AtomicU32::from_mut_slice(&mut self.wet);
        let drying = AtomicU8::from_mut_slice(&mut self.drifted);
        self.asleep_cells = 0;
        let mut sleeping = 0;
        // Discover wet/dry transitions once. Return one mask per 64 columns, including
        // the final partial word, in plane order on either execution path.
        let parts = exec.columns(plane.div_ceil(64), |words| {
            let mut masks = Vec::with_capacity(words.len());
            let (mut wet_n, mut asleep_n, mut cells, mut asleep_cells) = (0u64, 0u64, 0u64, 0u64);
            for k in words {
                let mut moving = 0u64;
                let mut flowing = 0u64;
                for col in k * 64..((k + 1) * 64).min(plane) {
                    let n: u32 = layout.column(wet, col).iter().map(|m| m.count_ones()).sum();
                    let a = asleep[col] != 0;
                    if n == 0 && previous_wet[col].load(Relaxed) != 0 {
                        drying[col].store(1, Relaxed);
                    }
                    put_u32(&previous_wet[col], n);
                    put_u8(&run[col], u8::from(n != 0 && !a));
                    if (n != 0 && !a) || drying[col].load(Relaxed) != 0 {
                        moving |= 1 << (col % 64);
                    }
                    if faces.is_some_and(|(x, z)| x.get(col).is_some_and(|&q| q != 0.0) || z.get(col).is_some_and(|&q| q != 0.0)) {
                        flowing |= 1 << (col % 64);
                    }
                    cells += u64::from(n);
                    wet_n += u64::from(n != 0);
                    if a {
                        asleep_n += u64::from(n != 0);
                        asleep_cells += u64::from(n);
                    }
                }
                masks.push((moving, flowing));
            }
            (masks, wet_n, asleep_n, cells, asleep_cells)
        });
        let mut base = 0;
        let mut flows = Vec::new();
        for (masks, w, a, cells, asleep_cells) in parts {
            self.stats.wet += w;
            self.stats.asleep += a;
            self.stats.wet_cells += cells;
            self.asleep_cells += asleep_cells;
            sleeping += a;
            for (mut bits, flowing) in masks {
                if flowing != 0 { flows.push((base / 64, flowing)); }
                while bits != 0 {
                    let col = base + bits.trailing_zeros() as usize;
                    self.active.include(grid, col);
                    bits &= bits - 1;
                }
                base += 64;
            }
        }
        self.any_asleep = sleeping != 0;
        if self.force_plane {
            let moving = |c: usize| self.run[c] != 0 || self.drifted[c] != 0;
            for col in 0..plane {
                self.heads[col] = u8::from(self.run[col] != 0 || (self.any_asleep && asleep[col] != 0
                    && (self.drifted[col] != 0 || grid.neighbours(col).into_iter().any(|n| n != NONE && moving(n)))));
            }
            self.active.all(plane);
            return;
        }
        // Every sleeper in this first ring is either disturbed itself or touches a
        // disturbance. Its proposals can reach another column beyond the ring.
        let mut looked = Vec::new();
        for col in columns(Some(&self.active), 0..plane) {
            self.heads[col] = u8::from(self.run[col] != 0 || (self.any_asleep && asleep[col] != 0));
            if self.heads[col] != 0 && asleep[col] != 0 { looked.push(col); }
        }
        // A former head in the new outer ring must lose its old mark too.
        self.previous.departed(&self.active, |col| self.heads[col] = 0);
        for col in looked { self.active.include(grid, col); }
        for (k, bits) in flows { self.active.words[k] |= bits; }
        self.previous.departed(&self.active, |col| {
            self.work.visits.clears += 3;
            self.woke[col] = 0;
            self.gave[col] = 0;
            self.took[col] = 0;
            if self.asleep[col] == 0 { self.quiet[col] = 0; }
        });
    }

    /// SIM-SCOPE (a diagnostic): columns marked so far this substep as having given or taken
    /// water across a face that counts.
    pub fn marked(&self) -> u64 {
        columns((!self.force_plane).then_some(&self.active), 0..self.plane)
            .filter(|&col| self.gave[col] != 0 || self.took[col] != 0).count() as u64
    }

    /// Clear the exchange outputs once, before its first pass.
    pub fn pass(&mut self) -> SleepPass<'_> {
        let selected = (!self.force_plane).then_some(&self.active);
        for col in columns(selected, 0..self.plane) {
            self.woke[col] = 0;
            self.gave[col] = 0;
            self.took[col] = 0;
        }
        self.work.visits.clears += 3 * selected.map_or(self.plane as u64, ColumnSet::len);
        self.pass_more()
    }

    /// The same view as [`Sleep::pass`] **without clearing** what the exchange already wrote
    /// this substep: the local exchange runs after the virtual pipes ([`super::pipes`]) and adds
    /// its own `woke`, `gave` and `took` to theirs.
    pub fn pass_more(&mut self) -> SleepPass<'_> {
        SleepPass {
            columns: Some(ColumnPass { set: &mut self.active, dense: self.force_plane, flow_checked: self.flow_checked, visits: &mut self.work.visits }),
            asleep: &self.asleep,
            heads: &self.heads,
            woke: &mut self.woke,
            gave: &mut self.gave,
            took: &mut self.took,
        }
    }

    /// Count column `col` as proposed into this substep, after the exchange and before
    /// [`Sleep::update`]: water the host put there itself (the spring's delivery). A sleeper
    /// wakes; an awake column does not count towards rest.
    pub fn took(&mut self, col: usize) {
        if col < self.plane {
            self.active.insert(col);
            self.took[col] = 1;
        }
    }

    /// **After the exchange**: every sleeper that ran or was proposed into wakes; a drifted
    /// sleeper that did neither sleeps on its new water; every awake wet column at rest — no
    /// proposal out or in — counts on and, packed, falls asleep at `rest_substeps` on the
    /// signature it holds now. Per column, on `exec`'s pool.
    #[allow(clippy::too_many_arguments)]
    pub fn update<L: Layout>(
        &mut self,
        exec: &Exec<'_>,
        grid: Grid,
        layout: L,
        free: &[f64],
        wet: &[u128],
        void: &[u128],
        p: &SleepParams,
    ) {
        let plane = grid.plane();
        debug_assert_eq!(plane, self.plane);
        let rest = p.rest_substeps.clamp(1, u32::from(u16::MAX)) as u16;
        let (run, heads, woke, gave, took) = (&self.run[..], &self.heads[..], &self.woke[..], &self.gave[..], &self.took[..]);
        let asleep = AtomicU8::from_mut_slice(&mut self.asleep);
        let drifted = AtomicU8::from_mut_slice(&mut self.drifted);
        let quiet = AtomicU16::from_mut_slice(&mut self.quiet);
        let anchor = AtomicU64::from_mut_slice(bytemuck::cast_slice_mut(&mut self.anchor));
        let selected = (!self.force_plane).then_some(&self.active);
        self.work.visits.update += selected.map_or(plane as u64, ColumnSet::len);
        // Untouched sleepers have the same rows as at discovery. Count those once;
        // the dense reference counts every sleeper from its actual post-exchange mask.
        let mut skipped = if selected.is_some() { self.asleep_cells } else { 0 };
        let parts = exec.columns(plane, |cols| {
            let mut st = SleepStats::default();
            let mut fresh = Vec::new();
            let mut checked_cells = 0;
            for col in columns(selected, cols) {
                // A load and a store, not a swap: each column is one task's, and a locked
                // read-modify-write on every column of the plane each substep is not free.
                let was_drifted = drifted[col].load(Relaxed) != 0;
                if was_drifted {
                    drifted[col].store(0, Relaxed);
                }
                if asleep[col].load(Relaxed) != 0 {
                    if selected.is_some() { checked_cells += u64::from(self.wet[col]); }
                    st.looked += u64::from(heads[col] != 0);
                    if heads[col] == 0 {
                        st.skipped_cells += u64::from(layout.column(wet, col).iter().map(|m| m.count_ones()).sum::<u32>());
                    }
                    if woke[col] != 0 || took[col] != 0 {
                        asleep[col].store(0, Relaxed);
                        quiet[col].store(0, Relaxed);
                        st.wakes += 1;
                        if was_drifted {
                            st.drift_wakes += 1;
                        } else {
                            st.push_wakes += 1;
                        }
                    } else if was_drifted {
                        // Looked at in its new state and still at rest: it sleeps on that.
                        let sig = signature(plane, col, layout.column(wet, col), free);
                        anchor[col].store(sig.to_bits(), Relaxed);
                    }
                } else if run[col] != 0 {
                    st.measured += 1;
                    // A loose column (a wet cell over room) always offers down, so `gave`
                    // covers it; it is checked again, exactly, on the substep it would sleep.
                    let moved = gave[col] != 0 || took[col] != 0;
                    st.moved += u64::from(moved);
                    if moved {
                        put_u16(&quiet[col], 0);
                    } else {
                        let q = quiet[col].load(Relaxed).saturating_add(1);
                        quiet[col].store(q, Relaxed);
                        if q >= rest {
                            let w = layout.column(wet, col);
                            if loose(plane, col, w, layout.column(void, col), free, super::ROOM_EPS) {
                                st.loose += 1;
                                quiet[col].store(0, Relaxed);
                            } else {
                                asleep[col].store(ASLEEP, Relaxed);
                                anchor[col].store(signature(plane, col, w, free).to_bits(), Relaxed);
                                st.sleeps += 1;
                                fresh.push(col as u32);
                            }
                        }
                    }
                } else {
                    put_u16(&quiet[col], 0);
                }
            }
            (st, fresh, checked_cells)
        });
        self.pools.fresh.clear();
        for (st, fresh, checked_cells) in parts {
            skipped -= checked_cells;
            self.pools.fresh.extend(fresh);
            let t = &mut self.stats;
            t.looked += st.looked;
            t.skipped_cells += st.skipped_cells;
            t.wakes += st.wakes;
            t.drift_wakes += st.drift_wakes;
            t.push_wakes += st.push_wakes;
            t.measured += st.measured;
            t.moved += st.moved;
            t.loose += st.loose;
            t.sleeps += st.sleeps;
        }
        self.stats.skipped_cells += skipped;
    }

    /// **After [`Sleep::update`], with the pipes**: the sleeping pools share what reached them
    /// (LAKE-SLEEP). A **pool** is a set of asleep columns joined over faces both of whose
    /// surfaces stand above the face's sill by more than the sill column's retention and held
    /// film. A member holds water only in its sky-open run, packed, deeper than its own
    /// retention and held film, with a free row over its surface; a sleeper that is not one
    /// keeps the rule before pools (its drift makes the exchange look). Every change to a
    /// member's water since the last share (its signature off its anchor: evaporation,
    /// seepage, the lake drain, rain, water across a still face) is pooled, and every member
    /// takes the pool's mean, so a still pool rises and falls as one body and keeps the shape
    /// it fell asleep with: water a quiet lake's floor drain takes, or its inflow brings
    /// across a still face, is spread the way micrometres of head would spread it. Exactly
    /// conservative: what one member gives another takes. A member's drift does not make the
    /// exchange look at it, and the pipes skip it unless a neighbour is awake.
    ///
    /// A member **wakes** and keeps its own change when that change is off the pool's mean by
    /// more than `pool_wake` (a pour, a dig, a big drink: something the pipes should spread,
    /// not the share), when the share would take it below its retention and held film, or —
    /// on its pool's edge, unless the exchange looked at it — when its surface stands off a
    /// neighbour outside the pool or a roofed cell by more than `edge_head` over a face that
    /// would conduct (a pool risen over a dry sill spills, and a cave beside it follows).
    /// A column that fell asleep this substep joins the
    /// pools of its neighbours at once (merging them) or starts its own. Returns the change in
    /// the number of wet cells. Every sum is taken in member order on one thread, so any
    /// driver shares the same water.
    #[allow(clippy::too_many_arguments)]
    pub fn share(
        &mut self,
        exec: &Exec<'_>,
        grid: Grid,
        free: &mut [f64],
        wet: &mut [u128],
        g: &PoolGround<'_>,
        p: &SleepParams,
        marks: super::Marks<'_>,
    ) -> isize {
        let plane = grid.plane();
        if p.pool_wake <= 0.0 {
            if !self.pools.lists.is_empty() {
                self.clear_pools();
            }
            self.pools.fresh.clear();
            return 0;
        }
        if self.plane != plane || g.sky.len() != plane || self.pools.of.len() != plane {
            return 0;
        }
        let mut topology_reads = 0;
        let pl = &mut self.pools;
        pl.since_build = pl.since_build.saturating_add(1);
        if pl.hard || (pl.left && pl.since_build >= REBUILD_SUBSTEPS) {
            self.build_pools(grid, free, wet, g, marks, &mut topology_reads);
        } else {
            let fresh = std::mem::take(&mut self.pools.fresh);
            for &c in &fresh {
                self.join(grid, c as usize, free, wet, g, marks, &mut topology_reads);
            }
            self.pools.fresh = fresh;
            self.pools.fresh.clear();
        }
        if self.pools.lists.is_empty() {
            return 0;
        }
        let words = grid.mask_words();
        let pool_wake = p.pool_wake.min(0.5);
        // Each member's change, depth over its floor, surface row, and whether it shares,
        // from the water as the substep left it. Per column, on `exec`'s pool.
        {
            let (asleep, heads, anchor) = (&self.asleep[..], &self.heads[..], &self.anchor[..]);
            let Pools { of, d, h, t, k, surface, prefix, top_fill, .. } = &mut self.pools;
            let of: &[u32] = of;
            let free: &[f64] = free;
            let wet: &[u128] = wet;
            let (d, h, surface, prefix) = (F64s::new(d), F64s::new(h), F64s::new(surface), F64s::new(prefix));
            let t = AtomicU32::from_mut_slice(t);
            let k = AtomicU8::from_mut_slice(k);
            let top_fill = F64s::new(top_fill);
            let counts = exec.columns(plane, |cols| {
                let mut reads = 0;
                for c in cols {
                    if of[c] == NO_POOL || asleep[c] == 0 {
                        put_u8(&k[c], 0);
                        continue;
                    }
                    let bed = g.sky[c];
                    let mut eta = surface.load(c);
                    // A pipe or surface draw often changed only the partial top.
                    // All rows below it retain the cached bottom-up sum.
                    let row = t[c].load(Relaxed);
                    let mut rescan = marks.pool_written(c) || eta.is_nan();
                    if eta.is_finite() && top_fill.load(c).is_finite() && marks.only_row(c, row) {
                        let fill = free[row as usize * plane + c];
                        reads += 1;
                        if !super::is_full(fill) {
                            eta = f64::from(row) + fill;
                            top_fill.store(c, fill);
                            surface.store(c, eta);
                            rescan = false;
                        }
                    }
                    if rescan {
                        let own = &wet[c * words..(c + 1) * words];
                        let (mut sum, mut next, mut prev) = (0.0, bed as usize, 1.0);
                        let mut packed = true;
                        let mut below_top = 0.0;
                        for y in mask_rows(own) {
                            packed &= y == next && super::is_full(prev) && 1.0 - prev <= super::ROOM_EPS;
                            prev = free[y * plane + c];
                            next = y + 1;
                            below_top = sum;
                            sum += prev;
                            reads += 1;
                        }
                        // The signature scan also found the first unfilled row of a
                        // packed column. Other shapes use the ordinary stack walk.
                        let (row, level) = if packed && marks.tracks_sleep() {
                            if next == bed as usize || super::is_full(prev) {
                                (next as u32, next as f64)
                            } else {
                                ((next - 1) as u32, (next - 1) as f64 + prev)
                            }
                        } else {
                            counted_stack(grid, c, bed, own, free, &mut reads).unwrap_or((bed, bed as f64))
                        };
                        eta = level;
                        put_u32(&t[c], row);
                        surface.store(c, eta);
                        if packed && marks.tracks_sleep() {
                            if super::is_full(prev) || next == bed as usize {
                                prefix.store(c, sum);
                                top_fill.store(c, 0.0);
                            } else {
                                prefix.store(c, below_top);
                                top_fill.store(c, prev);
                            }
                        } else {
                            prefix.store(c, sum);
                            top_fill.store(c, f64::NAN);
                        }
                    }
                    let sum = stack_sum(prefix.load(c), top_fill.load(c));
                    d.put(c, sum - anchor[c]);
                    h.put(c, eta - bed as f64 - floor_of(grid, c, g));
                    // An unchanged member can still wake on a changed neighbour.
                    let off = heads[c] == 0 && off_edge(grid, c, eta, of, wet, free, g, p.edge_head, &mut reads);
                    put_u8(&k[c], if off { 2 } else { 1 });
                }
                reads
            });
            let phase = (self.stats.substeps.wrapping_sub(1) % 4) as usize;
            self.work.fill_reads[phase] += topology_reads + counts.iter().sum::<u64>();
        }
        // A column can leave and rejoin before a rebuild. Keep its first occurrence in
        // the current pool, preserving the reference summation order.
        let pl = &mut self.pools;
        pl.stamp.resize(plane, 0);
        for (q, list) in pl.lists.iter_mut().enumerate() {
            pl.pass = pl.pass.wrapping_add(1);
            list.retain(|&c| {
                let c = c as usize;
                let keep = pl.of[c] == q as u32 && pl.stamp[c] != pl.pass;
                pl.stamp[c] = pl.pass;
                keep
            });
        }
        // Lists are now disjoint. Exclude departing members locally, then apply their
        // wakes after all pools finish. Each sum still runs in its original member order.
        let d = F64s::new(&mut pl.d);
        let k = AtomicU8::from_mut_slice(&mut pl.k);
        let groups = exec.pools(&pl.lists, |list| {
            share_pool(list, &pl.h, &d, k, marks, pool_wake)
        });
        let phase = (self.stats.substeps.wrapping_sub(1) % 4) as usize;
        self.work.pools_shared[phase] = 0;
        for (wakes, shared) in groups {
            self.work.pools_shared[phase] += u64::from(shared);
            for (c, dries) in wakes {
                self.pools.hard |= dries;
                self.wake_member(c);
            }
        }
        let height = grid.height;
        let Pools { k, d, t, prefix, surface, top_fill, .. } = &mut self.pools;
        let top = AtomicU32::from_mut_slice(t);
        let top_fill = F64s::new(top_fill);
        let prefix = F64s::new(prefix);
        let surface = F64s::new(surface);
        let anchor = F64s::new(&mut self.anchor);
        let freev = F64s::new(free);
        let parts = exec.columns_with_one(plane, words, wet, |cols, wet| {
            let (mut delta, mut shared, mut reads) = (0isize, 0u64, 0u64);
            for (j, c) in cols.enumerate() {
                if k[c] != 1 { continue; }
                let corr = d[c];
                shared += 1;
                if corr == 0.0 && !marks.pool_written(c) {
                    // Equal discounts can leave every delta one rounding bit off its
                    // anchor, even when the mean calls for no transfer.
                    anchor.put(c, stack_sum(prefix.load(c), top_fill.load(c)));
                    continue;
                }
                let own = &mut wet[j * words..(j + 1) * words];
                let bed = g.sky[c] as usize;
                let from = top[c].load(Relaxed) as usize;
                let known = top_fill.load(c);
                let mut below_top = prefix.load(c);
                let mut sum = stack_sum(below_top, known);
                if corr != 0.0 {
                    // A debit crossing below the cached top needs the actual lower
                    // fills. A nearly full cell conducts as full but has its own bits.
                    let fill = (known.is_finite() && corr >= -known).then_some(known);
                    let (dw, last) = if corr > 0.0 {
                        add_at(&freev, own, plane, height, c, from, corr, marks, fill, &mut reads)
                    } else {
                        take_at(&freev, own, plane, c, from, bed, -corr, marks, fill, &mut reads)
                    };
                    delta += dw;
                    if fill.is_some() && let Some((y, fill)) = last {
                        // Any rows the credit crossed are now exactly full. Continue
                        // the original fold from the saved prefix in bottom-up order.
                        for _ in from..y { below_top += 1.0; }
                        sum = below_top + fill;
                        let full = super::is_full(fill);
                        let t = y + usize::from(full);
                        top[c].store(t as u32, Relaxed);
                        if full {
                            top_fill.store(c, 0.0);
                            prefix.store(c, sum);
                            surface.store(c, t as f64);
                        } else {
                            top_fill.store(c, fill);
                            prefix.store(c, below_top);
                            surface.store(c, y as f64 + fill);
                        }
                        marks.checked_fall(c);
                    } else {
                        sum = 0.0;
                        for y in mask_rows(own) {
                            sum += freev.load(y * plane + c);
                            reads += 1;
                        }
                        surface.store(c, f64::NAN);
                    }
                } else if !marks.tracks_sleep() {
                    // Forced reference: independently read the post-share signature.
                    sum = 0.0;
                    for y in mask_rows(own) {
                        sum += freev.load(y * plane + c);
                        reads += 1;
                    }
                } else if top_fill.load(c).is_finite() {
                    marks.checked_fall(c);
                }
                anchor.put(c, sum);
                marks.anchored(c);
            }
            (delta, shared, reads)
        });
        let mut delta = 0;
        for (dw, sh, reads) in parts {
            delta += dw;
            self.stats.pooled += sh;
            self.work.fill_reads[phase] += reads;
        }
        delta
    }

    /// Pool member `col` wakes and leaves its pool this substep, keeping its own change.
    fn wake_member(&mut self, col: usize) {
        self.pools.k[col] = 0;
        self.pools.leave(col);
        if self.asleep[col] != 0 {
            self.asleep[col] = 0;
            self.quiet[col] = 0;
            self.stats.wakes += 1;
            self.stats.pool_wakes += 1;
        }
    }

    /// Rebuilding connectivity does not change a member's water or sky floor.
    fn member_stack(&self, grid: Grid, c: usize, free: &[f64], wet: &[u128], bed: u32,
                    marks: super::Marks<'_>, reads: &mut u64) -> Option<(u32, f64)> {
        let eta = self.pools.surface[c];
        if !marks.pool_written(c) && eta.is_finite() {
            Some((self.pools.t[c], eta))
        } else {
            counted_stack(grid, c, bed, wet, free, reads)
        }
    }

    /// Whether asleep column `c` can be a pool member, and its surface row and surface.
    fn member_surface(&self, grid: Grid, c: usize, free: &[f64], wet: &[u128], g: &PoolGround<'_>, marks: super::Marks<'_>, reads: &mut u64) -> Option<(u32, f64)> {
        let (height, words) = (grid.height, grid.mask_words());
        if self.asleep[c] == 0 {
            return None;
        }
        let bed = g.sky[c] as usize;
        let own = &wet[c * words..(c + 1) * words];
        // Water in the sky-open run only: its lowest wet row is the run's floor or above.
        if bed >= height || mask_rows(own).next().is_none_or(|y| y < bed) {
            return None;
        }
        let (t, eta) = self.member_stack(grid, c, free, own, bed as u32, marks, reads)?;
        ((t as usize) + 1 < height && eta - bed as f64 > floor_of(grid, c, g)).then_some((t, eta))
    }

    /// Whether members `a` and `b` (surfaces `ea`, `eb`) are joined: both surfaces over the
    /// face's sill by more than the sill column's floor of water.
    fn joined(grid: Grid, a: usize, ea: f64, b: usize, eb: f64, g: &PoolGround<'_>) -> bool {
        let sill = if g.sky[a] >= g.sky[b] { a } else { b };
        ea.min(eb) - g.sky[sill] as f64 > floor_of(grid, sill, g)
    }

    /// A column that fell asleep this substep joins its neighbours' pools, merging them into
    /// the lowest-numbered, or starts its own.
    fn join(&mut self, grid: Grid, c: usize, free: &[f64], wet: &[u128], g: &PoolGround<'_>, marks: super::Marks<'_>, reads: &mut u64) {
        if self.pools.of[c] != NO_POOL {
            return;
        }
        let Some((_, ec)) = self.member_surface(grid, c, free, wet, g, marks, reads) else {
            return;
        };
        let words = grid.mask_words();
        let mut into: Vec<u32> = Vec::new();
        for n in grid.neighbours(c) {
            if n == NONE || self.pools.of[n] == NO_POOL || self.asleep[n] == 0 {
                continue;
            }
            let Some((_, en)) = self.member_stack(grid, n, free, &wet[n * words..(n + 1) * words], g.sky[n], marks, reads) else {
                continue;
            };
            if Self::joined(grid, c, ec, n, en, g) && !into.contains(&self.pools.of[n]) {
                into.push(self.pools.of[n]);
            }
        }
        let pl = &mut self.pools;
        let Some(&target) = into.iter().min() else {
            pl.of[c] = pl.lists.len() as u32;
            pl.lists.push(vec![c as u32]);
            return;
        };
        pl.of[c] = target;
        pl.lists[target as usize].push(c as u32);
        for &q in &into {
            if q == target {
                continue;
            }
            let moved = std::mem::take(&mut pl.lists[q as usize]);
            for &m in &moved {
                if pl.of[m as usize] == q {
                    pl.of[m as usize] = target;
                    pl.lists[target as usize].push(m);
                }
            }
        }
    }

    /// The pools from the asleep columns as they stand: union-find over the joining faces,
    /// roots at each pool's lowest column, pools and their members in column order.
    fn build_pools(&mut self, grid: Grid, free: &[f64], wet: &[u128], g: &PoolGround<'_>, marks: super::Marks<'_>, reads: &mut u64) {
        const OUT: u32 = u32::MAX;
        let (plane, width) = (grid.plane(), grid.width);
        self.pools.clear();
        self.pools.hard = false;
        self.pools.left = false;
        self.pools.since_build = 0;
        self.stats.pool_builds += 1;
        let mut uf = std::mem::take(&mut self.pools.uf);
        let mut eta = std::mem::take(&mut self.pools.eta);
        uf.clear();
        uf.resize(plane, OUT);
        eta.resize(plane, 0.0);
        for c in 0..plane {
            if let Some((_, e)) = self.member_surface(grid, c, free, wet, g, marks, reads) {
                uf[c] = c as u32;
                eta[c] = e;
            }
        }
        fn find(uf: &mut [u32], mut c: u32) -> u32 {
            while uf[c as usize] != c {
                let up = uf[uf[c as usize] as usize];
                uf[c as usize] = up;
                c = up;
            }
            c
        }
        for c in 0..plane {
            if uf[c] == OUT {
                continue;
            }
            let x = c % width;
            let east = if width > 1 { Some(if x + 1 == width { c + 1 - width } else { c + 1 }) } else { None };
            // The +z face's column: across the seam from a torus's last row; none past a ring's.
            let north = Some(grid.north(c)).filter(|&n| n != NONE);
            for n in [east, north].into_iter().flatten() {
                if uf[n] == OUT || !Self::joined(grid, c, eta[c], n, eta[n], g) {
                    continue;
                }
                let (ra, rb) = (find(&mut uf, c as u32), find(&mut uf, n as u32));
                if ra != rb {
                    let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                    uf[hi as usize] = lo;
                }
            }
        }
        // Pools numbered by their roots in column order; members in column order.
        let pl = &mut self.pools;
        for c in 0..plane {
            if uf[c] == OUT {
                continue;
            }
            let r = find(&mut uf, c as u32) as usize;
            if r == c {
                pl.of[c] = pl.lists.len() as u32;
                pl.lists.push(vec![c as u32]);
            } else {
                let q = pl.of[r];
                pl.of[c] = q;
                pl.lists[q as usize].push(c as u32);
            }
        }
        self.pools.uf = uf;
        self.pools.eta = eta;
    }
}

/// The water a pool member keeps under its share: its floor's retention and the held film,
/// cells.
#[inline]
fn floor_of(grid: Grid, col: usize, g: &PoolGround<'_>) -> f64 {
    let words = grid.mask_words();
    let bed = g.sky[col] as usize;
    let soil = bed > 0 && !g.soil.is_empty() && has_row(&g.soil[col * words..(col + 1) * words], bed - 1);
    g.retain[usize::from(soil)] + g.hold.max(0.0)
}

#[inline]
fn stack_sum(prefix: f64, top_fill: f64) -> f64 {
    if top_fill.is_nan() { prefix } else { prefix + top_fill }
}

/// The mean in member order, excluding departures until it holds for everyone left.
fn share_pool(
    list: &[u32], depth: &[f64], d: &F64s<'_>, k: &[AtomicU8], marks: super::Marks<'_>, pool_wake: f64,
) -> (Vec<(usize, bool)>, bool) {
    let mut wakes = Vec::new();
    let mut needs_share = false;
    for &c in list {
        let c = c as usize;
        match k[c].load(Relaxed) {
            0 | 2 => wakes.push((c, false)),
            _ => needs_share |= marks.pool_written(c) || d.load(c) != 0.0 || depth[c] < 0.0,
        }
    }
    if !needs_share {
        return (wakes, false);
    }
    let mean = loop {
        let (mut sum, mut n) = (0.0, 0);
        for &c in list {
            let c = c as usize;
            if k[c].load(Relaxed) == 1 {
                sum += d.load(c);
                n += 1;
            }
        }
        if n == 0 {
            break 0.0;
        }
        let mean = sum / n as f64;
        let mut left = false;
        for &c in list {
            let c = c as usize;
            if k[c].load(Relaxed) != 1 {
                continue;
            }
            let dc = d.load(c);
            let dries = depth[c] + (mean - dc) < 0.0;
            if (dc - mean).abs() > pool_wake || dries {
                k[c].store(2, Relaxed);
                wakes.push((c, dries));
                left = true;
            }
        }
        if !left {
            break mean;
        }
    };
    for &c in list {
        let c = c as usize;
        if k[c].load(Relaxed) == 1 {
            d.put(c, mean - d.load(c));
        }
    }
    (wakes, true)
}

/// Charge every full row tested by the stack and both references to a partial top.
fn counted_stack(grid: Grid, col: usize, bed: u32, wet: &[u128], free: &[f64], reads: &mut u64) -> Option<(u32, f64)> {
    let stack = super::pipes::stack(grid, col, bed, wet, free)?;
    if has_row(wet, bed as usize) {
        *reads += u64::from(stack.0 - bed) + 2 * u64::from((stack.0 as usize) < grid.height);
    }
    Some(stack)
}

/// Whether pool member `col`, surface `eta`, stands off a neighbour's sky-open water outside
/// its pool or a roofed cell beside it
/// by more than `edge` cells over a face that would conduct: both surfaces clamped up to the
/// face's sill, the difference over `edge`, and the higher one over the sill by more than the
/// sill column's floor of water. A dry sky-open neighbour's surface is its floor. Below its
/// sky-open run, check the local exchange's void faces too: a cave's head is the water beside
/// the member, not the dry sky-open floor above its roof.
#[allow(clippy::too_many_arguments)]
fn off_edge(grid: Grid, col: usize, eta: f64, pool_of: &[u32], wet: &[u128], free: &[f64], g: &PoolGround<'_>, edge: f64, reads: &mut u64) -> bool {
    let words = grid.mask_words();
    let height = grid.height as u32;
    for n in grid.neighbours(col) {
        if n == NONE {
            continue;
        }
        if off_local_edge(grid, col, n, eta, wet, free, g, edge, reads) {
            return true;
        }
        if pool_of[n] == pool_of[col] || g.sky[n] >= height {
            continue;
        }
        let bn = g.sky[n];
        let en = counted_stack(grid, n, bn, &wet[n * words..(n + 1) * words], free, reads).map_or(bn as f64, |(_, e)| e);
        let sill = if g.sky[col] >= bn { col } else { n };
        let zf = g.sky[sill] as f64;
        let (a, b) = (eta.max(zf), en.max(zf));
        if (a - b).abs() > edge && a.max(b) - zf > floor_of(grid, sill, g) {
            return true;
        }
    }
    false
}

/// The local exchange owns a face when either cell is roofed. A pool member's cells are
/// sky-open, so only the neighbour's rows below its sky floor need checking. Read each
/// contacting stack's head just as the exchange does, and require a giver above retention
/// and spreading depth and room in the receiver's void run. Waking changes no water; the
/// ordinary exchange handles the transfer on the next substep.
#[allow(clippy::too_many_arguments)]
fn off_local_edge(grid: Grid, col: usize, n: usize, eta: f64, wet: &[u128], free: &[f64], g: &PoolGround<'_>, edge: f64, reads: &mut u64) -> bool {
    let words = grid.mask_words();
    let neighbour_void = grid.column(g.void, n);
    let neighbour_wet = grid.column(wet, n);
    let field = super::Field {
        grid,
        layout: super::Stride(words),
        free,
        void: g.void,
        soil: g.soil,
        sky: g.sky,
        wet,
        full: &[],
        head: &[],
        drive: &[],
    };
    let end = (eta.ceil() as usize).min(g.sky[n] as usize).min(grid.height);
    for y in g.sky[col] as usize..end {
        if !has_row(neighbour_void, y) {
            continue;
        }
        let (top, there) = counted_stack(grid, n, y as u32, neighbour_wet, free, reads).expect("row below height");
        if (eta - there).abs() <= edge.max(g.exchange.deadband) {
            continue;
        }
        let giver = if eta > there { col } else { n };
        *reads += 1;
        let have = free[y * grid.plane() + giver];
        if have < g.exchange.min_spread || have <= g.exchange.retain(&field, giver, y) {
            continue;
        }
        // The member has room above its surface. The neighbour might instead be full
        // right up to a solid roof: its apparent lower head cannot receive an offer.
        if giver == n || ((top as usize) < grid.height && has_row(neighbour_void, top as usize)) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod dry_wake_tests;

#[cfg(test)]
mod column_set_tests {
    use super::*;

    #[test]
    fn adjacent_worker_ranges_can_start_and_stop_inside_a_word() {
        let plane = 173;
        let mut set = ColumnSet::default();
        set.reset(plane);
        for c in (0..plane).filter(|c| c % 5 < 2 || *c == 63 || *c == 64) {
            set.insert(c);
        }
        for split in 0..=plane {
            let got: Vec<_> = columns(Some(&set), 0..split)
                .chain(columns(Some(&set), split..plane)).collect();
            let expected: Vec<_> = (0..plane).filter(|c| c % 5 < 2 || *c == 63 || *c == 64).collect();
            assert_eq!(got, expected);
        }
    }
}

#[cfg(test)]
mod lake_sleep_edge_tests {
    use super::*;

    /// A mouth above the lake's floor, including across a mask-word boundary. The roof
    /// may have a dry sky-open run above it or may reach the world's ceiling.
    #[test]
    fn local_faces_wake_on_head_only_when_the_exchange_can_conduct() {
        let edge = 2e-4;
        for base in [0, 125] {
            let grid = Grid { width: 2, depth: 1, height: base + 9, wrap_z: false };
            let mut free = vec![0.0; grid.cells()];
            let mut wet = vec![0; grid.plane() * grid.mask_words()];
            let mut void = wet.clone();
            let mut set = |col: usize, y: usize, fill: f64| {
                void[grid.mask_index(col, y)] |= 1 << (y % 128);
                if fill > 0.0 {
                    wet[grid.mask_index(col, y)] |= 1 << (y % 128);
                    free[y * grid.plane() + col] = fill;
                }
            };
            for y in base + 2..grid.height {
                set(0, y, if y < base + 4 { 1.0 } else if y == base + 4 { 0.5 } else { 0.0 });
            }
            for y in base + 3..=base + 5 {
                set(1, y, if y == base + 3 { 1.0 } else if y == base + 4 { 0.5 } else { 0.0 });
            }
            let p = super::super::Params {
                min_spread: 1e-7, transfer_cap: 0.0, deadband: 1e-9,
                retain_rock: 0.01, retain_soil: 0.02,
            };
            for roof_top in [base + 7, grid.height] {
                let sky = [(base + 2) as u32, roof_top as u32];
                let g = PoolGround { sky: &sky, void: &void, soil: &[], exchange: &p, retain: [0.01, 0.02], hold: 0.005 };
                let off = |free: &[f64]| {
                    let eta = (base + 4) as f64 + free[(base + 4) * grid.plane()];
                    off_edge(grid, 0, eta, &[0, NO_POOL], &wet, free, &g, edge, &mut 0)
                };
                let lake_top = (base + 4) * grid.plane();
                free[lake_top] = 0.5;
                assert!(!off(&free), "level cave, base {base}");
                free[lake_top] = 0.5 + edge / 2.0;
                assert!(!off(&free), "below waking head");
                free[lake_top] = 0.5 + 4.0 * edge;
                assert!(off(&free), "lake must spill through the elevated mouth");
                free[lake_top] = 0.5 - 4.0 * edge;
                assert!(off(&free), "cave must feed the lake");
            }
            // A completely flooded, sealed receiver cannot accept the lake's water.
            for y in base + 3..=base + 5 {
                free[y * grid.plane() + 1] = 1.0;
                wet[grid.mask_index(1, y)] |= 1 << (y % 128);
            }
            for y in base + 2..=base + 6 {
                free[y * grid.plane()] = 1.0;
                wet[grid.mask_index(0, y)] |= 1 << (y % 128);
            }
            let sky = [(base + 2) as u32, grid.height as u32];
            let g = PoolGround { sky: &sky, void: &void, soil: &[], exchange: &p, retain: [0.01, 0.02], hold: 0.005 };
            assert!(!off_edge(grid, 0, (base + 7) as f64, &[0, NO_POOL], &wet, &free, &g, edge, &mut 0));

            // The sky-open water above the roof can belong to the same pool. Sharing
            // that water still must not hide a dry cave below it from the lake's side.
            for y in base + 3..=base + 5 {
                free[y * grid.plane() + 1] = 0.0;
                wet[grid.mask_index(1, y)] &= !(1 << (y % 128));
            }
            for col in 0..2 {
                for y in base + 7..=base + 8 {
                    void[grid.mask_index(col, y)] |= 1 << (y % 128);
                    wet[grid.mask_index(col, y)] |= 1 << (y % 128);
                    free[y * grid.plane() + col] = if y == base + 7 { 1.0 } else { 0.5 };
                }
            }
            let sky = [(base + 2) as u32, (base + 7) as u32];
            let g = PoolGround { sky: &sky, void: &void, soil: &[], exchange: &p, retain: [0.01, 0.02], hold: 0.005 };
            assert!(off_edge(grid, 0, base as f64 + 8.5, &[0, 0], &wet, &free, &g, edge, &mut 0));
        }
    }
}

/// Add `amount` cells to column `col` from row `from` up, each cell to full; returns the change
/// in wet cells. The caller leaves room (a member has a free row over its surface and takes
/// under half a cell).
#[allow(clippy::too_many_arguments)]
fn add_at(free: &F64s<'_>, own: &mut [u128], plane: usize, height: usize, col: usize, from: usize, amount: f64, marks: super::Marks<'_>, top_fill: Option<f64>, reads: &mut u64) -> (isize, Option<(usize, f64)>) {
    let mut last = None;
    let (mut left, mut y, mut delta) = (amount, from, 0isize);
    while left > 0.0 && y < height {
        let i = y * plane + col;
        let f = match top_fill {
            Some(fill) if y == from => fill,
            Some(_) => 0.0,
            None => { *reads += 1; free.load(i) }
        };
        let room = 1.0 - f;
        if room > 0.0 {
            let (t, new) = if left >= room { (room, 1.0) } else { (left, f + left) };
            free.store(i, new);
            last = Some((y, new));
            marks.mark(col, y);
            if f <= 0.0 && new > 0.0 {
                own[y / super::MASK_ROWS] |= 1u128 << (y % super::MASK_ROWS);
                delta += 1;
            }
            left -= t;
        }
        y += 1;
    }
    (delta, last)
}

/// Take `amount` cells from column `col` from row `from` down to `bed`; returns the change in
/// wet cells. The caller takes no more than the column holds over its floor.
#[allow(clippy::too_many_arguments)]
fn take_at(free: &F64s<'_>, own: &mut [u128], plane: usize, col: usize, from: usize, bed: usize, amount: f64, marks: super::Marks<'_>, top_fill: Option<f64>, reads: &mut u64) -> (isize, Option<(usize, f64)>) {
    let mut last = None;
    let (mut left, mut y, mut delta) = (amount, from, 0isize);
    loop {
        let i = y * plane + col;
        let f = match top_fill {
            Some(fill) if y == from => fill,
            Some(_) => 1.0,
            None => { *reads += 1; free.load(i) }
        };
        if f > 0.0 {
            let (t, new) = if left >= f { (f, 0.0) } else { (left, f - left) };
            free.store(i, new);
            last = Some((y, new));
            marks.mark(col, y);
            if new <= 0.0 {
                own[y / super::MASK_ROWS] &= !(1u128 << (y % super::MASK_ROWS));
                delta -= 1;
            }
            left -= t;
        }
        if left <= 0.0 || y <= bed {
            break;
        }
        y -= 1;
    }
    (delta, last)
}

#[cfg(not(target_arch = "nvptx64"))]
impl Sleep {
    /// Retained and live bytes per buffer, for host diagnostics.
    pub fn heap_usage(&self) -> [(&'static str, usize, usize); 16] {
        [
            ("active", self.active.bytes(), self.active.words.len() * 8),
            ("previous_active", self.previous.bytes(), self.previous.words.len() * 8),
            ("asleep", self.asleep.capacity() * core::mem::size_of::<u8>(), self.asleep.len() * core::mem::size_of::<u8>()),
            ("quiet", self.quiet.capacity() * core::mem::size_of::<u16>(), self.quiet.len() * core::mem::size_of::<u16>()),
            ("pool_surface", self.pools.surface.capacity() * 8, self.pools.surface.len() * 8),
            ("pool_prefix", self.pools.prefix.capacity() * 8, self.pools.prefix.len() * 8),
            ("pool_top_fill", self.pools.top_fill.capacity() * 8, self.pools.top_fill.len() * 8),
            ("anchor", self.anchor.capacity() * core::mem::size_of::<f64>(), self.anchor.len() * core::mem::size_of::<f64>()),
            ("pending", self.pending.capacity() * core::mem::size_of::<u32>(), self.pending.len() * core::mem::size_of::<u32>()),
            ("run", self.run.capacity() * core::mem::size_of::<u8>(), self.run.len() * core::mem::size_of::<u8>()),
            ("wet", self.wet.capacity() * 4, self.wet.len() * 4),
            ("drifted", self.drifted.capacity() * core::mem::size_of::<u8>(), self.drifted.len() * core::mem::size_of::<u8>()),
            ("heads", self.heads.capacity() * core::mem::size_of::<u8>(), self.heads.len() * core::mem::size_of::<u8>()),
            ("woke", self.woke.capacity() * core::mem::size_of::<u8>(), self.woke.len() * core::mem::size_of::<u8>()),
            ("gave", self.gave.capacity() * core::mem::size_of::<u8>(), self.gave.len() * core::mem::size_of::<u8>()),
            ("took", self.took.capacity() * core::mem::size_of::<u8>(), self.took.len() * core::mem::size_of::<u8>()),
        ]
    }
}
