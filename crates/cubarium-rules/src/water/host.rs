//! The host's drivers of the water rules in [`super`]: the exchange, serially
//! ([`Serial`]) or across a rayon pool (`Parallel`, feature `par`), each an
//! [`ExchangeBackend`] (which is also what a GPU backend would implement); and the column
//! phases ([`fall`], [`infiltrate`], [`drain`], [`water_table`]) on whichever [`Exec`] the
//! caller hands them: its own thread, or a pool.
//!
//! **How the pool is shared safely.** Every per-column phase writes only the cells of the
//! columns it was given, and the columns are split between tasks, so no two threads ever
//! write one element; the one exception, the exchange's proposals into a neighbour's
//! cells, is an atomic add. The per-cell arrays are strided by column (a cell is `y ·
//! plane + col`), so a task cannot be handed a sub-slice: the drivers view each array,
//! for the length of a phase, as `AtomicU64`s over its own memory (`F64s`, `Words128`,
//! private to this module) and every task reads and writes its columns through relaxed
//! loads and stores, which compile to the plain moves a pointer would. No `unsafe`: the
//! crate forbids it (Wrysk, 2026-10-08).

use super::sleep::{ColumnPass, ColumnSet, columns};
use core::marker::PhantomData;
use core::ops::Range;
use core::sync::atomic::Ordering::Relaxed;
use core::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64};

use super::column::{self, Cells, Ground, Rows, Sets, Store, Table, Words};
use super::sleep::SleepPass;
use super::{
    Field, Grid, HEAD_PASSES, Layout, MASK_ROWS, One, Params, Stride, column_credits_words,
    column_drive_pass, column_edges, column_heads_words, commit, moved,
};

/// One substep's exchange over a world's water. `free` is the fills in the world's index
/// order; `void` and `wet` its per-column row masks (non-solid rows; rows with `free >
/// 0`) and `soil` its soil rows (which retention depth a floor holds, [`Params::retain`];
/// empty: every floor rock), with `grid.mask_words()` contiguous words per column. `wet` is updated in place to the rows that
/// hold water after it; the return is the change in the number of wet cells.
pub trait ExchangeBackend {
    /// Every column awake.
    fn exchange(
        &mut self,
        grid: Grid,
        free: &mut [f64],
        void: &[u128],
        soil: &[u128],
        wet: &mut [u128],
        p: &Params,
    ) -> isize {
        self.exchange_sleeping(grid, free, void, soil, &[], wet, p, None)
    }

    /// With sleeping columns ([`super::sleep`]): a column `sleep.asleep` marks makes no
    /// proposals unless it is looked at (`sleep.heads`, or it has confined rows) and makes
    /// some, which wakes it (`sleep.woke`) and commits them; proposals into it are made and
    /// committed as into any column. Only awake, looked-at and confined wet columns have their
    /// heads computed (the others keep what they last had: their water has not changed and
    /// nothing reads them); an awake wet column is computed whether `sleep.heads` marks it or
    /// not, since water can reach a column after the mask was made. `sleep.gave` and `sleep.took` say which columns proposed and were
    /// proposed into. `None` is every column awake, exactly [`ExchangeBackend::exchange`].
    fn exchange_sleeping(
        &mut self,
        grid: Grid,
        free: &mut [f64],
        void: &[u128],
        soil: &[u128],
        sky: &[u32],
        wet: &mut [u128],
        p: &Params,
        sleep: Option<&mut SleepPass<'_>>,
    ) -> isize {
        self.exchange_marked(grid, free, void, soil, sky, wet, p, sleep, super::Marks::none())
    }

    /// [`ExchangeBackend::exchange_sleeping`], marking every cell whose free water the commit
    /// changes in `marks` ([`super::marks`]): its own column's word, from its row.
    fn exchange_marked(
        &mut self,
        grid: Grid,
        free: &mut [f64],
        void: &[u128],
        soil: &[u128],
        sky: &[u32],
        wet: &mut [u128],
        p: &Params,
        sleep: Option<&mut SleepPass<'_>>,
        marks: super::Marks<'_>,
    ) -> isize;
}

/// Whether column `col` is in a sleep mask; every column without one.
#[inline(always)]
fn on(mask: Option<&[u8]>, col: usize) -> bool {
    mask.is_none_or(|m| m[col] != 0)
}

/// Whether column `col` is awake: not marked in an `asleep` mask.
#[inline(always)]
fn awake(asleep: Option<&[u8]>, col: usize) -> bool {
    asleep.is_none_or(|m| m[col] == 0)
}

/// The per-cell and per-column buffers the phases pass between them, sized to the world
/// on first use. Every per-cell entry a phase reads was written in this substep; the
/// proposal and delta buffers are left zero at the end of each exchange.
#[derive(Default)]
struct Scratch {
    previous: ColumnSet,
    pressure: ColumnSet,
    credits: ColumnSet,
    commits: ColumnSet,
    full: Vec<u128>,
    /// The confined rows ([`super::confined_words`]): the full rows that carry head through
    /// submerged water.
    confined: Vec<u128>,
    touched: Vec<u128>,
    head: Vec<f64>,
    drive: [Vec<f64>; 2],
    proposed: Vec<f64>,
    delta: Vec<f64>,
    /// Phase B's proposals, `(from, to, q)`, kept for phase C's debits. The parallel
    /// driver keeps one list per chunk of columns.
    edges: Vec<Vec<(u32, u32, f64)>>,
    /// The parallel driver's columns that proposed this substep, per chunk.
    #[cfg_attr(not(feature = "par"), allow(dead_code))]
    gave: Vec<Vec<u32>>,
    /// Set when the buffers are (re)made: the next exchange computes every wet column's heads,
    /// since a sleeper's are only kept, never recomputed, while it sleeps.
    fresh: bool,
}

impl Scratch {
    /// Confined sleepers still transmit head even across a sleeping lake. Include their
    /// receivers, and keep a dormant wet column's last heads exactly as the plane pass did.
    fn prepare(&mut self, grid: Grid, wet: &[u128], pass: Option<&mut ColumnPass<'_>>) {
        self.ensure(grid);
        let plane = grid.plane();
        let words = grid.mask_words();
        if self.fresh { self.previous.reset(plane); }
        if let Some(p) = pass {
            if self.fresh { p.set.all(plane); }
            if !p.dense {
                if !self.fresh {
                    for col in columns(Some(&self.pressure), 0..plane) { p.set.include(grid, col); }
                }
                self.previous.departed(p.set, |col| {
                    let range = col * words..(col + 1) * words;
                    if wet[range.clone()].iter().all(|&m| m == 0) {
                        clear_words(&mut self.full[range.clone()]);
                        clear_words(&mut self.confined[range]);
                    }
                });
                self.previous.clone_from(p.set);
                self.credits.reset(plane);
                self.commits.reset(plane);
            } else {
                self.previous.all(plane);
            }
            p.visits.rule += if p.dense { 4 * plane as u64 } else { 2 * p.set.len() };
        } else {
            self.previous.all(plane);
        }
        self.pressure.reset(plane);
    }

    /// Each per-cell and per-column buffer's address range, `(name, start, bytes)`: for a
    /// resident-page reading; addresses as numbers, never dereferenced.
    fn spans(&self) -> [(&'static str, usize, usize); 8] {
        fn s<T>(name: &'static str, v: &Vec<T>) -> (&'static str, usize, usize) {
            (name, v.as_ptr() as usize, v.capacity() * core::mem::size_of::<T>())
        }
        [
            s("head", &self.head),
            s("drive0", &self.drive[0]),
            s("drive1", &self.drive[1]),
            s("proposed", &self.proposed),
            s("delta", &self.delta),
            s("full", &self.full),
            s("confined", &self.confined),
            s("touched", &self.touched),
        ]
    }

    /// Bytes of buffer held (capacity).
    fn bytes(&self) -> usize {
        self.previous.bytes() + self.pressure.bytes() + self.credits.bytes() + self.commits.bytes()
            + 16 * (self.full.capacity() + self.confined.capacity() + self.touched.capacity())
            + 8 * (self.head.capacity()
                + self.drive[0].capacity()
                + self.drive[1].capacity()
                + self.proposed.capacity()
                + self.delta.capacity())
            + self
                .edges
                .iter()
                .map(|e| e.capacity() * core::mem::size_of::<(u32, u32, f64)>())
                .sum::<usize>()
    }

    fn ensure(&mut self, grid: Grid) {
        let (n, plane) = (grid.cells(), grid.plane());
        if self.head.len() != n {
            self.head = vec![0.0; n];
            self.drive = [vec![0.0; n], vec![0.0; n]];
            self.proposed = vec![0.0; n];
            self.delta = vec![0.0; n];
            self.fresh = true;
        }
        let masks = plane * grid.mask_words();
        if self.full.len() != masks {
            self.full = vec![0; masks];
            self.confined = vec![0; masks];
            self.touched = vec![0; masks];
            self.fresh = true;
        }
    }
}

/// The exchange on one thread.
#[derive(Default)]
pub struct Serial {
    sc: Scratch,
}

impl Serial {
    /// Bytes of working buffer this driver holds (capacity).
    pub fn scratch_bytes(&self) -> usize {
        self.sc.bytes()
    }

    /// Each dense buffer's `(name, start, bytes)`, for a resident-page reading.
    pub fn scratch_spans(&self) -> [(&'static str, usize, usize); 8] {
        self.sc.spans()
    }
}

/// `$f(layout, args…)` with the grid's mask layout: [`One`] when a column fits one word,
/// else [`Stride`]. The choice is made once per call, and each layout runs its own
/// monomorphized copy of the one generic body.
macro_rules! by_layout {
    ($grid:expr, $f:ident($($arg:expr),* $(,)?)) => {{
        let words = $grid.mask_words();
        if words == 1 {
            $f(One, $($arg),*)
        } else {
            $f(Stride(words), $($arg),*)
        }
    }};
}

impl ExchangeBackend for Serial {
    fn exchange_marked(
        &mut self,
        grid: Grid,
        free: &mut [f64],
        void: &[u128],
        soil: &[u128],
        sky: &[u32],
        wet: &mut [u128],
        p: &Params,
        sleep: Option<&mut SleepPass<'_>>,
        marks: super::Marks<'_>,
    ) -> isize {
        by_layout!(
            grid,
            serial_exchange(&mut self.sc, grid, free, void, soil, sky, wet, p, sleep, marks)
        )
    }
}

fn serial_exchange<L: Layout>(
    layout: L,
    sc: &mut Scratch,
    grid: Grid,
    free: &mut [f64],
    void: &[u128],
    soil: &[u128],
    sky: &[u32],
    wet: &mut [u128],
    p: &Params,
    sleep: Option<&mut SleepPass<'_>>,
    marks: super::Marks<'_>,
) -> isize {
    let plane = grid.plane();
    let words = layout.words();
    assert!(soil.is_empty() || soil.len() == plane * words);
    assert!(sky.is_empty() || sky.len() == plane);
    let (mut plan, asleep, heads_mask, mut out) = match sleep {
        Some(s) => (s.columns.as_mut(), Some(s.asleep), Some(s.heads), Some((&mut *s.woke, &mut *s.gave, &mut *s.took))),
        None => (None, None, None, None),
    };
    sc.prepare(grid, wet, plan.as_deref_mut());
    let fresh = std::mem::take(&mut sc.fresh);
    let selected = plan.as_ref().filter(|p| !p.dense).map(|p| &*p.set);
    if sc.edges.is_empty() {
        sc.edges.push(Vec::new());
    }
    let Scratch {
        full,
        confined,
        touched,
        head,
        drive,
        proposed,
        delta,
        edges,
        ..
    } = sc;
    let edges = &mut edges[0];
    edges.clear();

    // A: heads, full masks, both drive buffers. A wet column that is neither awake, nor looked
    // at, nor confined keeps what it had: it is a sleeper beside nothing awake, its water has
    // not changed, and no proposal reads it this substep. A dry column's masks are cleared
    // whatever the masks say: a neighbour's push walks it. An awake wet column always has its
    // heads computed, marked in `heads` or not: the mask was made after the fall, and a column
    // the pipes or a delivery wetted since then proposes this substep from its own heads
    // (SAVE-LAW-2: it used to read heads left from the last substep it was wet in, or zeros).
    let mut any_confined = false;
    for col in columns(selected, 0..plane) {
        let w = layout.column(wet, col);
        let fm = &mut full[col * words..(col + 1) * words];
        let cm = &mut confined[col * words..(col + 1) * words];
        if w.iter().all(|&m| m == 0) {
            clear_words(fm);
            clear_words(cm);
            continue;
        }
        if !(fresh || awake(asleep, col) || on(heads_mask, col) || cm.iter().any(|&m| m != 0)) {
            continue;
        }
        let [d0, d1] = drive;
        // These per-cell outputs are cheaper to store than to load and compare first.
        column_heads_words(grid, layout, col, w, fm, free, |i, h| {
            head[i] = h;
            d0[i] = h;
            d1[i] = h;
        });
        super::confined_words(grid, layout, layout.column(void, col), fm, cm);
        if cm.iter().any(|&m| m != 0) {
            any_confined = true;
            sc.pressure.insert(col);
        }
    }
    // Head through submerged water: Jacobi, the buffers alternating, over every column with
    // confined rows, asleep or not (a sleeper's driving head reaches it from up to
    // `HEAD_PASSES` columns away).
    let mut head_visits = 0;
    let mut cur = 0;
    if any_confined {
        for _ in 0..HEAD_PASSES {
            let (a, b) = drive.split_at_mut(1);
            let (src, dst) = if cur == 0 {
                (&a[0], &mut b[0])
            } else {
                (&b[0], &mut a[0])
            };
            let mut raised = false;
            let confined_set = selected.map(|_| &sc.pressure);
            head_visits += confined_set.map_or(plane as u64, ColumnSet::len);
            for col in columns(confined_set, 0..plane) {
                if layout.column(confined, col).iter().any(|&m| m != 0) {
                    raised |= column_drive_pass(grid, layout, col, &*wet, confined, src, |i, h| {
                        dst[i] = h;
                    });
                }
            }
            cur ^= 1;
            if !raised {
                break;
            }
        }
    }
    let field = Field {
        grid,
        layout,
        free,
        void,
        soil,
        sky,
        wet: &*wet,
        full,
        head,
        drive: &drive[cur],
    };

    // B: the proposals, kept: every awake column's, and every looked-at sleeper's (one that
    // makes any wakes and runs this substep).
    for col in columns(selected, 0..plane) {
        if layout.column(wet, col).iter().all(|&m| m == 0) {
            continue;
        }
        let sleeping = !awake(asleep, col);
        if sleeping && !looked(heads_mask, layout.column(confined, col), col) {
            continue;
        }
        let before = edges.len();
        column_edges(&field, p, col, |from, to_col, to_row, q| {
            let t = to_row * plane + to_col;
            if selected.is_some() {
                sc.credits.insert(to_col);
                sc.commits.insert(to_col);
                sc.commits.insert(col);
            }
            proposed[t] += q;
            touched[layout.index(to_col, to_row)] |= 1u128 << (to_row % MASK_ROWS);
            edges.push(((from * plane + col) as u32, t as u32, q));
        });
        if let Some((woke, gave, _)) = out.as_mut()
            && edges.len() > before
        {
            gave[col] = 1;
            if sleeping {
                woke[col] = 1;
            }
        }
    }
    // C: every cell's net change: credits by column, debits by kept proposal.
    for col in columns(selected.map(|_| &sc.credits), 0..plane) {
        let t = layout.column(touched, col);
        if t.iter().any(|&m| m != 0) {
            column_credits_words(&field, col, t, proposed, |i, d| delta[i] += d);
        }
    }
    for &(from, to, q) in edges.iter() {
        let m = moved(q, proposed[to as usize], free[to as usize]);
        if m > 0.0 {
            delta[from as usize] -= m;
        }
    }
    // D: commit, keeping the wet masks. A sleeper that did not run has no debits: only the
    // rows proposed into change.
    let mut count = 0isize;
    for col in columns(selected.map(|_| &sc.commits), 0..plane) {
        let mut changed = 0u32;
        let ran = awake(asleep, col) || out.as_ref().is_some_and(|(woke, _, _)| woke[col] != 0);
        // Added to, never overwritten: under the virtual pipes this pass runs after them
        // ([`super::sleep::Sleep::pass_more`]), and a column the pipes fed across a stirring
        // face was moved even when this exchange proposed nothing into it.
        if let Some((_, _, took)) = out.as_mut()
            && layout.column(touched, col).iter().any(|&m| m != 0)
        {
            took[col] = 1;
        }
        for k in 0..words {
            let at = col * words + k;
            let t = touched[at];
            let mut rows = if ran { wet[at] | t } else { t };
            if t != 0 {
                touched[at] = 0;
            }
            let word = &mut wet[at];
            while rows != 0 {
                let bit = rows.trailing_zeros() as usize;
                let y = k * MASK_ROWS + bit;
                rows &= rows - 1;
                let i = y * plane + col;
                let d = delta[i];
                zero(&mut delta[i]);
                zero(&mut proposed[i]);
                if d != 0.0 {
                    let old = free[i];
                    let new = commit(old, d);
                    free[i] = new;
                    if marks.is_on() && new.to_bits() != old.to_bits() {
                        changed |= marks.rows(y);
                    }
                    flip_wet(word, &mut count, bit, old, new);
                }
            }
        }
        marks.put(col, changed);
    }
    if let Some(p) = plan {
        p.visits.head += head_visits;
        if !p.dense { p.visits.rule += sc.credits.len() + sc.commits.len(); }
    }
    count
}

/// Zero a column's scratch mask words, writing only the words that are not zero already.
/// Every dry column passes through here each substep and almost all of its words are zero:
/// a store would dirty their cache lines (on a tall world, twice the bytes per column) for
/// nothing, and the memory traffic was most of what a taller world's air cost the exchange
/// (WATER-AIR-SKIP). The words end exactly as a fill would leave them.
#[inline(always)]
fn clear_words(words: &mut [u128]) {
    for m in words {
        if *m != 0 {
            *m = 0;
        }
    }
}

/// Zero one per-cell scratch value, storing only when its bits are not already `+0.0`: the
/// value ends exactly as `*v = 0.0` leaves it, without dirtying a clean line.
#[inline(always)]
fn zero(v: &mut f64) {
    if v.to_bits() != 0 {
        *v = 0.0;
    }
}

#[inline(always)]
pub(super) fn put_u32(a: &AtomicU32, v: u32) {
    if a.load(Relaxed) != v {
        a.store(v, Relaxed);
    }
}

#[inline(always)]
pub(super) fn put_u16(a: &AtomicU16, v: u16) {
    if a.load(Relaxed) != v {
        a.store(v, Relaxed);
    }
}

#[inline(always)]
pub(super) fn put_u8(a: &AtomicU8, v: u8) {
    if a.load(Relaxed) != v {
        a.store(v, Relaxed);
    }
}

/// Whether sleeper `col` is **looked at** this substep: beside an awake wet column (the heads
/// mask) or holding confined rows.
#[inline(always)]
fn looked(heads: Option<&[u8]>, confined: &[u128], col: usize) -> bool {
    on(heads, col) || confined.iter().any(|&m| m != 0)
}

/// Keep a column's wet word through one commit: set or clear row `y` if the cell's
/// wetness changed from `old` to `new`, and count it.
#[inline(always)]
fn flip_wet(word: &mut u128, count: &mut isize, y: usize, old: f64, new: f64) {
    if (old > 0.0) != (new > 0.0) {
        if new > 0.0 {
            *word |= 1u128 << y;
            *count += 1;
        } else {
            *word &= !(1u128 << y);
            *count -= 1;
        }
    }
}

// ------------------------------------------------------------------ the column phases

/// Where the column phases run: on the calling thread, or split into chunks of columns
/// across a rayon pool (feature `par`).
#[derive(Clone, Copy)]
pub struct Exec<'a> {
    #[cfg(feature = "par")]
    pool: Option<&'a rayon::ThreadPool>,
    _pool: PhantomData<&'a ()>,
}

/// Columns per task on a pool.
#[cfg_attr(not(feature = "par"), allow(dead_code))]
const GRAIN: usize = 64;

impl<'a> Exec<'a> {
    /// Every column on the calling thread.
    pub fn serial() -> Exec<'a> {
        Exec {
            #[cfg(feature = "par")]
            pool: None,
            _pool: PhantomData,
        }
    }

    /// Chunks of columns across `pool`.
    #[cfg(feature = "par")]
    pub fn on(pool: &'a rayon::ThreadPool) -> Exec<'a> {
        Exec {
            pool: Some(pool),
            _pool: PhantomData,
        }
    }

    fn is_serial(&self) -> bool {
        #[cfg(feature = "par")]
        return self.pool.is_none();
        #[cfg(not(feature = "par"))]
        true
    }

    /// Independent pools can have very different numbers of members. Let workers steal
    /// individual pools, retaining result order for the subsequent commit.
    pub(super) fn pools<R: Send>(&self, lists: &[Vec<u32>], f: impl Fn(&[u32]) -> R + Sync) -> Vec<R> {
        #[cfg(feature = "par")]
        if let Some(pool) = self.pool {
            use rayon::prelude::*;
            return pool.install(|| lists.par_iter().map(|members| f(members)).collect());
        }
        lists.iter().map(|members| f(members)).collect()
    }

    /// `f` over every column, in chunks; the chunks' results in column order, so a sum
    /// folded over them has the same order whichever thread finished first.
    pub(crate) fn columns<R: Send>(&self, plane: usize, f: impl Fn(Range<usize>) -> R + Sync) -> Vec<R> {
        #[cfg(feature = "par")]
        if let Some(pool) = self.pool {
            use rayon::prelude::*;
            let chunks = plane.div_ceil(GRAIN);
            return pool.install(|| {
                (0..chunks)
                    .into_par_iter()
                    .map(|c| f(c * GRAIN..((c + 1) * GRAIN).min(plane)))
                    .collect()
            });
        }
        vec![f(0..plane)]
    }
}

/// A per-cell `f64` array as the tasks share it: the array's own memory viewed as
/// `AtomicU64`s holding the floats' bits, for as long as the view borrows it mutably.
/// Every access is a relaxed load or store (a plain `mov` on x86-64 and aarch64) and
/// bounds-checked. The drivers hand every column to exactly one task and a column phase
/// touches only its own column's cells, so the relaxed accesses never actually race; the
/// atomics are what lets safe code say so.
#[derive(Clone, Copy)]
pub(super) struct F64s<'a>(&'a [AtomicU64]);

impl<'a> F64s<'a> {
    pub(super) fn new(v: &'a mut [f64]) -> F64s<'a> {
        F64s(AtomicU64::from_mut_slice(bytemuck::cast_slice_mut(v)))
    }
    #[inline(always)]
    pub(super) fn load(&self, i: usize) -> f64 {
        f64::from_bits(self.0[i].load(Relaxed))
    }
    #[inline(always)]
    pub(super) fn store(&self, i: usize, v: f64) {
        self.0[i].store(v.to_bits(), Relaxed)
    }
    /// Entry `i` set to `v`, stored only when its bits are not already `v.to_bits()`.
    #[inline(always)]
    pub(super) fn put(&self, i: usize, v: f64) {
        let b = v.to_bits();
        if self.0[i].load(Relaxed) != b {
            self.0[i].store(b, Relaxed);
        }
    }
    /// Entry `i` set to `+0.0`, stored only when it is not already (see [`zero`]).
    #[cfg_attr(not(feature = "par"), allow(dead_code))]
    #[inline(always)]
    pub(super) fn clear(&self, i: usize) {
        if self.0[i].load(Relaxed) != 0 {
            self.0[i].store(0, Relaxed)
        }
    }
}

impl Store for F64s<'_> {
    #[inline(always)]
    fn get(&self, i: usize) -> f64 {
        self.load(i)
    }
    #[inline(always)]
    fn set(&mut self, i: usize, v: f64) {
        self.store(i, v)
    }
}

/// A world's water as the column phases work on it: the free and pore fills in the
/// world's index order, and the three active sets as contiguous mask words per column.
pub struct Water<'a> {
    pub grid: Grid,
    /// One cell's volume, m³.
    pub voxel: f64,
    pub free: &'a mut [f64],
    pub pore: &'a mut [f64],
    pub wet: &'a mut [u128],
    pub damp: &'a mut [u128],
    pub drainable: &'a mut [u128],
}

/// [`Water`]'s per-cell arrays as the tasks share them.
#[derive(Clone, Copy)]
struct Shared<'a, L> {
    plane: usize,
    height: usize,
    /// The set arrays' layout, chosen once per phase ([`by_layout`]).
    layout: L,
    voxel: f64,
    free: F64s<'a>,
    pore: F64s<'a>,
}

/// [`Water`]'s three per-column set arrays (wet, damp, drainable), or one task's chunk of
/// them: columns are contiguous here, so each task is handed its own sub-slices.
type SetArrays<'s> = [&'s mut [u128]; 3];

impl Water<'_> {
    /// The per-cell arrays shared, and the set arrays to hand out by chunk.
    fn split<L: Layout>(&mut self, layout: L) -> (Shared<'_, L>, SetArrays<'_>) {
        let plane = self.grid.plane();
        assert!(self.free.len() == self.grid.cells() && self.pore.len() == self.grid.cells());
        let words = self.grid.mask_words();
        assert_eq!(layout.words(), words);
        let masks = plane * words;
        assert!(
            self.wet.len() == masks && self.damp.len() == masks && self.drainable.len() == masks
        );
        (
            Shared {
                plane,
                height: self.grid.height,
                layout,
                voxel: self.voxel,
                free: F64s::new(self.free),
                pore: F64s::new(self.pore),
            },
            [&mut *self.wet, &mut *self.damp, &mut *self.drainable],
        )
    }
}

impl Exec<'_> {
    /// `f` over every column, in chunks, each handed its own columns' set words
    /// (`sets[k][j]` is column `cols.start + j`); the chunks' results in column order.
    fn columns_with_sets<R: Send>(
        &self,
        plane: usize,
        words: usize,
        sets: SetArrays<'_>,
        f: impl Fn(Range<usize>, SetArrays<'_>) -> R + Sync,
    ) -> Vec<R> {
        let [wet, damp, drainable] = sets;
        #[cfg(feature = "par")]
        if let Some(pool) = self.pool {
            use rayon::prelude::*;
            return pool.install(|| {
                wet.par_chunks_mut(GRAIN * words)
                    .zip(damp.par_chunks_mut(GRAIN * words))
                    .zip(drainable.par_chunks_mut(GRAIN * words))
                    .enumerate()
                    .map(|(c, ((w, d), dr))| f(c * GRAIN..c * GRAIN + w.len() / words, [w, d, dr]))
                    .collect()
            });
        }
        debug_assert_eq!(wet.len(), plane * words);
        vec![f(0..plane, [wet, damp, drainable])]
    }
}

impl<'a, L: Layout> Shared<'a, L> {
    /// Run `f` on one column with its three sets' words (its entries in the task's
    /// chunk), store them back, and return its result and the sets' count changes.
    #[inline(always)]
    fn column<R>(
        &self,
        words: SetArrays<'_>,
        f: impl FnOnce(&mut Cells<'_, F64s<'a>, F64s<'a>, ColumnSets<'_, L>>) -> R,
    ) -> (R, [isize; 3]) {
        let (mut free, mut pore) = (self.free, self.pore);
        let mut sets = ColumnSets {
            low: [words[0][0], words[1][0], words[2][0]],
            sets: words,
            layout: self.layout,
            delta: [0; 3],
        };
        let r = {
            let mut c = Cells {
                free: &mut free,
                pore: &mut pore,
                sets: &mut sets,
                voxel: self.voxel,
                plane: self.plane,
            };
            f(&mut c)
        };
        for k in 0..3 {
            sets.sets[k][0] = sets.low[k];
        }
        (r, sets.delta)
    }
}

/// The task's column `k` of its chunk, as [`Shared::column`] takes it.
#[inline(always)]
fn words_at<'s>(sets: &'s mut SetArrays<'_>, k: usize, words: usize) -> SetArrays<'s> {
    let [w, d, dr] = sets;
    let a = k * words;
    let b = a + words;
    [&mut w[a..b], &mut d[a..b], &mut dr[a..b]]
}

/// One column's words; a transfer may update the word on either side of a boundary.
/// Each set's lowest word — a short world's only one — is held in `low` for the call and
/// stored back after it ([`Shared::column`]), so the one-word build keeps it in registers.
struct ColumnSets<'s, L> {
    sets: SetArrays<'s>,
    low: [u128; 3],
    layout: L,
    delta: [isize; 3],
}

impl<L: Layout> ColumnSets<'_, L> {
    /// Word `w` of set `k` as it stands now.
    #[inline(always)]
    fn word(&self, k: usize, w: usize) -> u128 {
        if w == 0 { self.low[k] } else { self.sets[k][w] }
    }

    #[inline(always)]
    fn flip(&mut self, k: usize, y: usize, member: bool) {
        let word = if self.layout.words() == 1 || y < MASK_ROWS {
            &mut self.low[k]
        } else {
            &mut self.sets[k][y / MASK_ROWS]
        };
        let bit = 1u128 << (y % MASK_ROWS);
        if member != (*word & bit != 0) {
            if member {
                *word |= bit;
                self.delta[k] += 1;
            } else {
                *word &= !bit;
                self.delta[k] -= 1;
            }
        }
    }
}

impl<L: Layout> Sets for ColumnSets<'_, L> {
    #[inline(always)]
    fn wet(&mut self, _: usize, y: usize, member: bool) {
        self.flip(0, y, member);
    }
    #[inline(always)]
    fn damp(&mut self, _: usize, y: usize, member: bool) {
        self.flip(1, y, member);
    }
    #[inline(always)]
    fn drainable(&mut self, _: usize, y: usize, member: bool) {
        self.flip(2, y, member);
    }
}

fn add3(a: &mut [isize; 3], b: [isize; 3]) {
    for k in 0..3 {
        a[k] += b[k];
    }
}

/// [`column::fall`] over every column: the wet rows at the start of the call, bottom-up.
/// Returns the change in the three sets' member counts (wet, damp, drainable).
pub fn fall<G: Fn(usize) -> Ground + Sync>(exec: Exec<'_>, w: Water<'_>, ground: &G) -> [isize; 3] {
    by_layout!(w.grid, fall_in(exec, w, ground))
}

fn fall_in<L: Layout, G: Fn(usize) -> Ground + Sync>(
    layout: L,
    exec: Exec<'_>,
    mut w: Water<'_>,
    ground: &G,
) -> [isize; 3] {
    let (sh, sets) = w.split(layout);
    let mut total = [0; 3];
    for d in exec.columns_with_sets(sh.plane, sh.layout.words(), sets, |cols, mut sets| {
        let mut delta = [0; 3];
        for (k, col) in cols.enumerate() {
            if sh.layout.column(sets[0], k).iter().all(|&m| m == 0) {
                continue;
            }
            let ((), d) = sh.column(words_at(&mut sets, k, sh.layout.words()), |c| {
                // Bottom-up transfers only change this word or an earlier one. Taking
                // each word just before visiting it preserves the phase's snapshot.
                for k in 0..sh.layout.words() {
                    let word = c.sets.word(0, k);
                    column::fall(c, col, Rows(word).map(|y| k * MASK_ROWS + y), ground);
                }
            });
            add3(&mut delta, d);
        }
        delta
    }) {
        add3(&mut total, d);
    }
    total
}

/// [`column::fall`] over every column of **free water alone**: the form of [`fall`] for a
/// host whose pore water is not kept per cell (`cubarium-voxel`'s soil buckets,
/// WATER-TABLE (b)). `wet` is the free water's per-column row masks, updated in place; the
/// return is the change in the number of wet cells, the sleepers that woke, and the sleepers
/// that drifted.
///
/// With `sleep` ([`super::sleep`]), an asleep column is skipped unless it has dried out or its
/// water is **loose** — something outside the fall and the exchange (a drink, infiltration
/// out of its bottom cell) left room under it, so the fall has work in it again: then it wakes,
/// falls as an awake column, and is listed as woken. A skipped sleeper whose signature has
/// moved more than `eps` from its anchor is listed as drifted. Both are checked here, on the
/// pool, in the pass the fall makes anyway.
pub fn fall_free<G: Fn(usize) -> Ground + Sync>(
    exec: Exec<'_>,
    grid: Grid,
    voxel: f64,
    free: &mut [f64],
    wet: &mut [u128],
    ground: &G,
    sleep: Option<super::sleep::SleepFall<'_>>,
    marks: super::Marks<'_>,
) -> (isize, Vec<u32>, Vec<u32>) {
    let (delta, woke, drift, _) = fall_free_counted(exec, grid, voxel, free, wet, ground, sleep, marks);
    (delta, woke, drift)
}

/// As `fall_free`, also returning the fill reads for its sleeper checks.
pub fn fall_free_counted<G: Fn(usize) -> Ground + Sync>(
    exec: Exec<'_>, grid: Grid, voxel: f64, free: &mut [f64], wet: &mut [u128], ground: &G,
    sleep: Option<super::sleep::SleepFall<'_>>, marks: super::Marks<'_>,
) -> (isize, Vec<u32>, Vec<u32>, u64) {
    by_layout!(grid, fall_free_in(exec, grid, voxel, free, wet, ground, sleep, marks))
}

fn fall_free_in<L: Layout, G: Fn(usize) -> Ground + Sync>(
    layout: L,
    exec: Exec<'_>,
    grid: Grid,
    voxel: f64,
    free: &mut [f64],
    wet: &mut [u128],
    ground: &G,
    sleep: Option<super::sleep::SleepFall<'_>>,
    marks: super::Marks<'_>,
) -> (isize, Vec<u32>, Vec<u32>, u64) {
    let plane = grid.plane();
    let words = layout.words();
    assert!(free.len() == grid.cells() && wet.len() == plane * words);
    let free = F64s::new(free);
    let mut total = 0;
    let mut reads = 0;
    let (mut woken, mut drifted) = (Vec::new(), Vec::new());
    for (d, wk, dr, n) in exec.columns_with_one(plane, words, wet, |cols, wet| {
        let mut delta = 0;
        let mut reads = 0;
        let (mut woke, mut drift) = (Vec::new(), Vec::new());
        for (k, col) in cols.enumerate() {
            let own = &mut wet[k * words..(k + 1) * words];
            let dry = own.iter().all(|&m| m == 0);
            if let Some(s) = sleep
                && s.asleep[col] != 0
            {
                if !marks.written(col) && !dry {
                    continue;
                }
                let mut loose = false;
                if !dry {
                    let mut sig = 0.0;
                    let mut previous = None;
                    for y in super::mask_rows(own) {
                        let i = y * plane + col;
                        reads += 1;
                        let fill = free.load(i);
                        sig += fill;
                        if y > 0 && !loose {
                            let below = i - plane;
                            if !ground(below).solid {
                                let under = match previous {
                                    Some((row, f)) if row + 1 == y => f,
                                    _ => {
                                        reads += 1;
                                        free.load(below)
                                    }
                                };
                                loose = 1.0 - under > super::ROOM_EPS;
                            }
                        }
                        previous = Some((y, fill));
                    }
                    if !loose {
                        if (sig - s.anchor[col]).abs() > s.eps {
                            drift.push(col as u32);
                        } else {
                            marks.checked_fall(col);
                        }
                        continue;
                    }
                }
                woke.push(col as u32);
            }
            if dry {
                continue;
            }
            let (mut f, mut none) = (free, NoPore);
            let mut sets = WetWords { words: own, delta: 0, marks, changed: 0 };
            let mut c = Cells {
                free: &mut f,
                pore: &mut none,
                sets: &mut sets,
                voxel,
                plane,
            };
            // Bottom-up transfers only change this word or an earlier one. Taking each word
            // just before visiting it preserves the phase's snapshot, as in [`fall`].
            for w in 0..words {
                let word = c.sets.words[w];
                column::fall(&mut c, col, Rows(word).map(|y| w * MASK_ROWS + y), ground);
            }
            delta += sets.delta;
            marks.put(col, sets.changed);
        }
        (delta, woke, drift, reads)
    }) {
        total += d;
        reads += n;
        woken.extend(wk);
        drifted.extend(dr);
    }
    (total, woken, drifted, reads)
}

/// The pore store of a host that keeps none per cell: [`fall_free`] never touches it.
struct NoPore;

impl Store for NoPore {
    #[inline(always)]
    fn get(&self, _: usize) -> f64 {
        0.0
    }
    #[inline(always)]
    fn set(&mut self, _: usize, _: f64) {}
}

/// One column's wet words, how many members the set gained, and the bands of its rows whose
/// free water a store primitive wrote ([`super::marks`]): every free write goes through
/// [`Sets::wet`], so it is where the column's marks gather.
struct WetWords<'s> {
    words: &'s mut [u128],
    delta: isize,
    marks: super::Marks<'s>,
    changed: u32,
}

impl Sets for WetWords<'_> {
    #[inline(always)]
    fn wet(&mut self, _: usize, y: usize, member: bool) {
        if self.marks.is_on() {
            self.changed |= self.marks.rows(y);
        }
        let word = &mut self.words[y / MASK_ROWS];
        let bit = 1u128 << (y % MASK_ROWS);
        if member != (*word & bit != 0) {
            if member {
                *word |= bit;
                self.delta += 1;
            } else {
                *word &= !bit;
                self.delta -= 1;
            }
        }
    }
    #[inline(always)]
    fn damp(&mut self, _: usize, _: usize, _: bool) {}
    #[inline(always)]
    fn drainable(&mut self, _: usize, _: usize, _: bool) {}
}

impl Exec<'_> {
    /// `f` over every column, in chunks, each handed its own columns' words of one set
    /// array; the chunks' results in column order.
    pub(super) fn columns_with_one<R: Send>(
        &self,
        plane: usize,
        words: usize,
        set: &mut [u128],
        f: impl Fn(Range<usize>, &mut [u128]) -> R + Sync,
    ) -> Vec<R> {
        #[cfg(feature = "par")]
        if let Some(pool) = self.pool {
            use rayon::prelude::*;
            return pool.install(|| {
                set.par_chunks_mut(GRAIN * words)
                    .enumerate()
                    .map(|(c, w)| f(c * GRAIN..c * GRAIN + w.len() / words, w))
                    .collect()
            });
        }
        debug_assert_eq!(set.len(), plane * words);
        vec![f(0..plane, set)]
    }
}

/// [`column::infiltrate`] over every column, from its wet rows at the start of the call.
/// `ground`'s flux is over the substep. Returns the sets' count changes.
pub fn infiltrate<G: Fn(usize) -> Ground + Sync>(
    exec: Exec<'_>,
    w: Water<'_>,
    ground: &G,
) -> [isize; 3] {
    by_layout!(w.grid, infiltrate_in(exec, w, ground))
}

fn infiltrate_in<L: Layout, G: Fn(usize) -> Ground + Sync>(
    layout: L,
    exec: Exec<'_>,
    mut w: Water<'_>,
    ground: &G,
) -> [isize; 3] {
    let (sh, sets) = w.split(layout);
    let mut total = [0; 3];
    for d in exec.columns_with_sets(sh.plane, sh.layout.words(), sets, |cols, mut sets| {
        let mut delta = [0; 3];
        for (k, col) in cols.enumerate() {
            if sh.layout.column(sets[0], k).iter().all(|&m| m == 0) {
                continue;
            }
            let ((), d) = sh.column(words_at(&mut sets, k, sh.layout.words()), |c| {
                for k in 0..sh.layout.words() {
                    let word = c.sets.word(0, k);
                    column::infiltrate(c, col, Rows(word).map(|y| k * MASK_ROWS + y), ground);
                }
            });
            add3(&mut delta, d);
        }
        delta
    }) {
        add3(&mut total, d);
    }
    total
}

/// [`column::drain`] over every column, from its drainable rows at the start of the call,
/// against the table `table` (metres) as it stood when the phase began. Returns the sets'
/// count changes and what the aquifer gained, m³, summed over chunks in column order.
pub fn drain<G: Fn(usize) -> Ground + Sync>(
    exec: Exec<'_>,
    w: Water<'_>,
    ground: &G,
    voxel_m: f64,
    table: f64,
) -> ([isize; 3], f64) {
    by_layout!(w.grid, drain_in(exec, w, ground, voxel_m, table))
}

fn drain_in<L: Layout, G: Fn(usize) -> Ground + Sync>(
    layout: L,
    exec: Exec<'_>,
    mut w: Water<'_>,
    ground: &G,
    voxel_m: f64,
    table: f64,
) -> ([isize; 3], f64) {
    let (sh, sets) = w.split(layout);
    // The saturated zone is skipped by `column::drain` row by row; `submerged` is monotone
    // in `y`, so its rows are a prefix of every column and are masked out of the words
    // here instead of being visited (WATER-TABLE (a)): the band's cells are full, and so
    // drainable, but have nowhere to go.
    let band = super::column::Table::new(table, voxel_m, sh.height).band;
    let above = |k: usize| -> u128 {
        let lo = k * MASK_ROWS;
        if band <= lo {
            u128::MAX
        } else if band >= lo + MASK_ROWS {
            0
        } else {
            u128::MAX << (band - lo)
        }
    };
    let mut total = ([0; 3], 0.0);
    for (d, gained) in
        exec.columns_with_sets(sh.plane, sh.layout.words(), sets, |cols, mut sets| {
            let (mut delta, mut gained) = ([0; 3], 0.0);
            for (k, col) in cols.enumerate() {
                if sh
                    .layout
                    .column(sets[2], k)
                    .iter()
                    .enumerate()
                    .all(|(word, &m)| m & above(word) == 0)
                {
                    continue;
                }
                let (g, d) = sh.column(words_at(&mut sets, k, sh.layout.words()), |c| {
                    let mut gained = 0.0;
                    for k in 0..sh.layout.words() {
                        let word = c.sets.word(2, k) & above(k);
                        gained += column::drain(
                            c,
                            col,
                            Rows(word).map(|y| k * MASK_ROWS + y),
                            ground,
                            voxel_m,
                            table,
                        );
                    }
                    gained
                });
                gained += g;
                add3(&mut delta, d);
            }
            (delta, gained)
        })
    {
        add3(&mut total.0, d);
        total.1 += gained;
    }
    total
}

/// The whole arrays' set masks, for a pass that walks cells in index order rather than
/// column by column (on the calling thread).
struct Masks<'s> {
    plane: usize,
    words: usize,
    sets: SetArrays<'s>,
    delta: [isize; 3],
}

impl Masks<'_> {
    #[inline(always)]
    fn flip(&mut self, k: usize, i: usize, y: usize, member: bool) {
        let col = i - y * self.plane;
        let word = &mut self.sets[k][col * self.words + y / MASK_ROWS];
        let count = &mut self.delta[k];
        let bit = 1u128 << (y % MASK_ROWS);
        if member == (*word & bit != 0) {
            return;
        }
        if member {
            *word |= bit;
            *count += 1;
        } else {
            *word &= !bit;
            *count -= 1;
        }
    }
}

impl Sets for Masks<'_> {
    #[inline(always)]
    fn wet(&mut self, i: usize, y: usize, member: bool) {
        self.flip(0, i, y, member);
    }
    #[inline(always)]
    fn damp(&mut self, i: usize, y: usize, member: bool) {
        self.flip(1, i, y, member);
    }
    #[inline(always)]
    fn drainable(&mut self, i: usize, y: usize, member: bool) {
        self.flip(2, i, y, member);
    }
}

/// **The water table** over every cell it reaches ([`column::saturate`], then
/// [`column::seep`]), out of an aquifer holding `charged` m³. Returns the sets' count
/// changes and what the aquifer gave up, m³.
///
/// The aquifer is shared in **index order by rule**: a cell earlier in the world's order is
/// filled first when the stock cannot pay for everyone. On one thread that is the walk
/// itself. On a pool, each half first sums what every cell would take from an unlimited
/// stock (read only, in parallel); when the stock covers that, nobody's share depends on
/// anybody else's, and the half runs column by column. When it does not, that half and
/// what follows run in index order on the calling thread, which is the rule exactly.
pub fn water_table<G: Fn(usize) -> Ground + Sync>(
    exec: Exec<'_>,
    w: Water<'_>,
    ground: &G,
    t: Table,
    charged: f64,
) -> ([isize; 3], f64) {
    by_layout!(w.grid, water_table_in(exec, w, ground, t, charged))
}

fn water_table_in<L: Layout, G: Fn(usize) -> Ground + Sync>(
    layout: L,
    exec: Exec<'_>,
    mut w: Water<'_>,
    ground: &G,
    t: Table,
    charged: f64,
) -> ([isize; 3], f64) {
    let (sh, mut sets) = w.split(layout);
    if exec.is_serial() {
        return table_in_order(&sh, sets, ground, t, charged, 0.0, true);
    }
    let sum = |v: Vec<f64>| v.into_iter().sum::<f64>();

    // Saturation: rows 0..band.
    let demand = sum(exec.columns(sh.plane, |cols| {
        let (mut free, mut pore) = (sh.free, sh.pore);
        let mut none = Words::default();
        let c = Cells {
            free: &mut free,
            pore: &mut pore,
            sets: &mut none,
            voxel: sh.voxel,
            plane: sh.plane,
        };
        let mut d = 0.0;
        for y in 0..t.band {
            if !t.submerged(y) {
                continue;
            }
            for col in cols.clone() {
                let i = y * sh.plane + col;
                d += column::saturate_demand(&c, i, ground(i));
            }
        }
        d
    }));
    if !(demand <= charged) {
        return table_in_order(&sh, sets, ground, t, charged, 0.0, true);
    }
    let mut total = [0; 3];
    let mut taken = 0.0;
    let [a, b, c] = &mut sets;
    for (d, took) in exec.columns_with_sets(
        sh.plane,
        sh.layout.words(),
        [&mut **a, &mut **b, &mut **c],
        |cols, mut sets| {
            let (mut delta, mut took) = ([0; 3], 0.0);
            for (k, col) in cols.enumerate() {
                let (t1, d) = sh.column(words_at(&mut sets, k, sh.layout.words()), |c| {
                    let mut took = 0.0;
                    for y in 0..t.band {
                        if t.submerged(y) {
                            let i = y * sh.plane + col;
                            took += column::saturate(c, (i, y, ground(i)), f64::INFINITY);
                        }
                    }
                    took
                });
                took += t1;
                add3(&mut delta, d);
            }
            (delta, took)
        },
    ) {
        add3(&mut total, d);
        taken += took;
    }

    // Seepage: rows 1..seep_top, read after saturation.
    let demand = sum(exec.columns(sh.plane, |cols| {
        let (mut free, mut pore) = (sh.free, sh.pore);
        let mut none = Words::default();
        let c = Cells {
            free: &mut free,
            pore: &mut pore,
            sets: &mut none,
            voxel: sh.voxel,
            plane: sh.plane,
        };
        let mut d = 0.0;
        for y in 1..t.seep_top {
            let (level, top_row) = (t.level(y), y + 1 == sh.height);
            for col in cols.clone() {
                d += column::seep_demand(&c, y * sh.plane + col, level, top_row, ground);
            }
        }
        d
    }));
    if !(demand <= charged - taken) {
        let (d, taken) = table_in_order(&sh, sets, ground, t, charged, taken, false);
        add3(&mut total, d);
        return (total, taken);
    }
    for (d, took) in exec.columns_with_sets(sh.plane, sh.layout.words(), sets, |cols, mut sets| {
        let (mut delta, mut took) = ([0; 3], 0.0);
        for (k, col) in cols.enumerate() {
            let (t2, d) = sh.column(words_at(&mut sets, k, sh.layout.words()), |c| {
                let mut took = 0.0;
                for y in 1..t.seep_top {
                    let (level, top_row) = (t.level(y), y + 1 == sh.height);
                    took += column::seep(
                        c,
                        y * sh.plane + col,
                        y,
                        level,
                        top_row,
                        ground,
                        f64::INFINITY,
                    );
                }
                took
            });
            took += t2;
            add3(&mut delta, d);
        }
        (delta, took)
    }) {
        add3(&mut total, d);
        taken += took;
    }
    (total, taken)
}

/// The water table in index order on the calling thread, from `taken` already given up:
/// both halves, or (`saturation` false) seepage only.
fn table_in_order<L: Layout, G: Fn(usize) -> Ground>(
    sh: &Shared<'_, L>,
    sets: SetArrays<'_>,
    ground: &G,
    t: Table,
    charged: f64,
    mut taken: f64,
    saturation: bool,
) -> ([isize; 3], f64) {
    let (mut free, mut pore) = (sh.free, sh.pore);
    let mut sets = Masks {
        plane: sh.plane,
        words: sh.layout.words(),
        sets,
        delta: [0; 3],
    };
    let mut c = Cells {
        free: &mut free,
        pore: &mut pore,
        sets: &mut sets,
        voxel: sh.voxel,
        plane: sh.plane,
    };
    if saturation {
        for y in 0..t.band {
            if !t.submerged(y) {
                continue;
            }
            for col in 0..sh.plane {
                let i = y * sh.plane + col;
                taken += column::saturate(&mut c, (i, y, ground(i)), charged - taken);
            }
        }
    }
    for y in 1..t.seep_top {
        let (level, top_row) = (t.level(y), y + 1 == sh.height);
        for col in 0..sh.plane {
            taken += column::seep(
                &mut c,
                y * sh.plane + col,
                y,
                level,
                top_row,
                ground,
                charged - taken,
            );
        }
    }
    (sets.delta, taken)
}

#[cfg(feature = "par")]
pub use par::{Parallel, pool};

#[cfg(feature = "par")]
mod par {
    use core::sync::atomic::{AtomicU8, Ordering};
    use std::sync::{Arc, Mutex};

    use rayon::prelude::*;

    use super::{
        ColumnSet, columns, ExchangeBackend, F64s, Field, Grid, HEAD_PASSES, Layout, MASK_ROWS, One, Params, Scratch,
        SleepPass, Stride, awake, clear_words, column_credits_words, column_drive_pass,
        column_edges, column_heads_words, commit, flip_wet, looked, moved, on,
    };

    /// The process's water pool of `threads` workers: built on the first call for that
    /// count and shared by every later one, for the life of the process.
    ///
    /// Process-global like the schedule's `bevy_tasks` compute pool, and for the same
    /// reason: a tool that runs many simulations side by side, each asking for `k`
    /// threads, gets one pool of `k` between them rather than `k` per simulation. Keyed by
    /// the count (not first-caller-wins) so a bench can compare counts in one process;
    /// nothing live asks for more than one. The workers inherit the CPU affinity of the
    /// thread that first asks, so a host that pins its loop builds the pool before it pins
    /// (`cubarium-voxel-sim`'s `Sim::new` does).
    pub fn pool(threads: usize) -> Arc<rayon::ThreadPool> {
        static POOLS: Mutex<Vec<(usize, Arc<rayon::ThreadPool>)>> = Mutex::new(Vec::new());
        let threads = threads.max(1);
        let mut pools = POOLS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, p)) = pools.iter().find(|(n, _)| *n == threads) {
            return p.clone();
        }
        let p = Arc::new(
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .thread_name(|i| format!("water-{i}"))
                .build()
                .expect("a water pool"),
        );
        pools.push((threads, p.clone()));
        p
    }

    /// The exchange across a rayon pool. Columns are handed out in chunks of `grain`.
    pub struct Parallel {
        pool: Arc<rayon::ThreadPool>,
        sc: Scratch,
        grain: usize,
    }

    impl Parallel {
        /// On the process's shared pool of `threads` workers ([`pool`]).
        pub fn new(threads: usize) -> Parallel {
            Parallel::on(pool(threads))
        }

        /// On a pool the caller owns.
        pub fn on(pool: Arc<rayon::ThreadPool>) -> Parallel {
            Parallel {
                pool,
                sc: Scratch::default(),
                grain: 64,
            }
        }

        pub fn threads(&self) -> usize {
            self.pool.current_num_threads()
        }

        /// Bytes of working buffer this driver holds (capacity); the pool is shared.
        pub fn scratch_bytes(&self) -> usize {
            self.sc.bytes()
        }

        /// Each dense buffer's `(name, start, bytes)`, for a resident-page reading.
        pub fn scratch_spans(&self) -> [(&'static str, usize, usize); 8] {
            self.sc.spans()
        }
    }

    impl ExchangeBackend for Parallel {
        fn exchange_marked(
            &mut self,
            grid: Grid,
            free: &mut [f64],
            void: &[u128],
            soil: &[u128],
            sky: &[u32],
            wet: &mut [u128],
            p: &Params,
            sleep: Option<&mut SleepPass<'_>>,
            marks: super::super::Marks<'_>,
        ) -> isize {
            by_layout!(grid, parallel_exchange(self, grid, free, void, soil, sky, wet, p, sleep, marks))
        }
    }

    fn parallel_exchange<L: Layout>(
        layout: L,
        this: &mut Parallel,
        grid: Grid,
        free: &mut [f64],
        void: &[u128],
        soil: &[u128],
        sky: &[u32],
        wet: &mut [u128],
        p: &Params,
        sleep: Option<&mut SleepPass<'_>>,
        marks: super::super::Marks<'_>,
    ) -> isize {
        let grain = this.grain;
        let (mut plan, asleep, heads_mask, mut out) = match sleep {
            Some(s) => (s.columns.as_mut(), Some(s.asleep), Some(s.heads), Some((&mut *s.woke, &mut *s.gave, &mut *s.took))),
            None => (None, None, None, None),
        };
        let sc = &mut this.sc;
        sc.prepare(grid, wet, plan.as_deref_mut());
        let selected = plan.as_ref().filter(|p| !p.dense).map(|p| &*p.set);
        let fresh = std::mem::take(&mut sc.fresh);
        let plane = grid.plane();
        let words = layout.words();
        assert!(
            free.len() == grid.cells() && void.len() == plane * words && wet.len() == plane * words
        );
        assert!(soil.is_empty() || soil.len() == plane * words);
        assert!(sky.is_empty() || sky.len() == plane);
        assert!(
            u32::try_from(grid.cells()).is_ok(),
            "kept proposals index cells as u32"
        );
        let chunks = plane.div_ceil(grain);
        sc.edges.resize_with(chunks, Vec::new);
        let Scratch {
            full,
            touched,
            head,
            drive,
            proposed,
            delta,
            edges,
            gave: gave_lists,
            confined,
            ..
        } = sc;
        let (count, head_visits) = this.pool.install(|| {
            // A: heads, full masks, both drive buffers.
            let mut head_visits = 0;
            let mut any_full = false;
            {
                let wet: &[u128] = wet;
                let [d0, d1] = drive;
                let (h, d0, d1) = (F64s::new(head), F64s::new(d0), F64s::new(d1));
                let free: &[f64] = free;
                let confined_lists: Vec<_> = full.par_chunks_mut(grain * words)
                    .zip(confined.par_chunks_mut(grain * words))
                    .enumerate()
                    .map(|(chunk, (full, confined))| {
                        let mut list = Vec::new();
                        let start = chunk * grain;
                        for col in columns(selected, start..start + full.len() / words) {
                            let j = (col - start) * words;
                            let (fm, cm) = (&mut full[j..j + words], &mut confined[j..j + words]);
                            let w = layout.column(wet, col);
                            if w.iter().all(|&m| m == 0) {
                                clear_words(fm);
                                clear_words(cm);
                            } else if fresh || awake(asleep, col) || on(heads_mask, col) || cm.iter().any(|&m| m != 0) {
                                // Otherwise a wet column keeps what it had (as Serial;
                                // an awake one is always computed).
                                // Store each visited cell directly; comparing adds three loads.
                                column_heads_words(grid, layout, col, w, fm, free, |i, v| {
                                    h.store(i, v);
                                    d0.store(i, v);
                                    d1.store(i, v);
                                });
                                super::super::confined_words(grid, layout, layout.column(void, col), fm, cm);
                                if cm.iter().any(|&m| m != 0) {
                                    list.push(col);
                                }
                            }
                        }
                        list
                    }).collect();
                for col in confined_lists.into_iter().flatten() {
                    any_full = true;
                    sc.pressure.insert(col);
                }
            }
            // Head through submerged water.
            let mut cur = 0;
            if any_full {
                for _ in 0..HEAD_PASSES {
                    let [a, b] = &mut *drive;
                    let (src, dst) = if cur == 0 { (&*a, b) } else { (&*b, a) };
                    let (src, dst) = (&src[..], F64s::new(dst));
                    let confined: &[u128] = confined;
                    let wet: &[u128] = wet;
                    let confined_set = selected.map(|_| &sc.pressure);
                    head_visits += confined_set.map_or(plane as u64, ColumnSet::len);
                    let raised = (0..chunks).into_par_iter().map(|chunk| {
                        let mut raised = false;
                        for col in columns(confined_set, chunk * grain..((chunk + 1) * grain).min(plane)) {
                            if layout.column(confined, col).iter().any(|&m| m != 0) {
                                raised |= column_drive_pass(grid, layout, col, wet, confined, src, |i, v| {
                                    dst.store(i, v);
                                });
                            }
                        }
                        raised
                    }).reduce(|| false, |a, b| a | b);
                    cur ^= 1;
                    if !raised {
                        break;
                    }
                }
            }
            let field = Field {
                grid,
                layout,
                free,
                void,
                soil,
                sky,
                wet: &*wet,
                full,
                head,
                drive: &drive[cur],
            };

            // B: keep proposals per chunk of giver columns, then sum them in giver
            // order, exactly as Serial does. Atomic floating-point adds depended on
            // worker arrival order: rounding changed the pre-roll's water and plant
            // establishment, so even identical seeds could found different worlds.
            {
                gave_lists.resize_with(chunks, Vec::new);
                let confined: &[u128] = confined;
                edges.par_iter_mut().zip(gave_lists.par_iter_mut()).enumerate().for_each(|(c, (list, gv))| {
                    list.clear();
                    gv.clear();
                    for col in columns(selected, c * grain..((c + 1) * grain).min(plane)) {
                        if layout.column(field.wet, col).iter().all(|&m| m == 0) {
                            continue;
                        }
                        if !awake(asleep, col) && !looked(heads_mask, layout.column(confined, col), col) {
                            continue;
                        }
                        let before = list.len();
                        column_edges(&field, p, col, |from, to_col, to_row, q| {
                            let t = to_row * plane + to_col;
                            list.push(((from * plane + col) as u32, t as u32, q));
                        });
                        if list.len() > before {
                            gv.push(col as u32);
                        }
                    }
                });
                if let Some((woke, gave, _)) = out.as_mut() {
                    for &c in gave_lists.iter().flatten() {
                        let c = c as usize;
                        gave[c] = 1;
                        if !awake(asleep, c) {
                            woke[c] = 1;
                        }
                    }
                }
                for &(from, to, q) in edges.iter().flatten() {
                    let to = to as usize;
                    if selected.is_some() {
                        sc.credits.insert(to % plane);
                        sc.commits.insert(to % plane);
                        sc.commits.insert(from as usize % plane);
                    }
                    proposed[to] += q;
                    let y = to / plane;
                    touched[layout.index(to % plane, y)] |= 1u128 << (y % MASK_ROWS);
                }
            }
            // C: every cell's net change, into its own chunk's cells: the credits of
            // its columns, the debits of its kept proposals.
            {
                let d = F64s::new(delta);
                let proposed: &[f64] = proposed;
                let touched: &[u128] = touched;
                let free: &[f64] = field.free;
                edges.par_iter().enumerate().for_each(|(c, list)| {
                    for col in columns(selected.map(|_| &sc.credits), c * grain..((c + 1) * grain).min(plane)) {
                        let t = layout.column(touched, col);
                        if t.iter().any(|&m| m != 0) {
                            column_credits_words(&field, col, t, proposed, |i, v| {
                                d.store(i, d.load(i) + v);
                            });
                        }
                    }
                    for &(from, to, q) in list {
                        let m = moved(q, proposed[to as usize], free[to as usize]);
                        if m > 0.0 {
                            d.store(from as usize, d.load(from as usize) - m);
                        }
                    }
                });
            }
            // D: commit, keeping each chunk's wet words and counting its flips.
            let (fr, d, pr) = (F64s::new(free), F64s::new(delta), F64s::new(proposed));
            let (woke, took) = match out.as_mut() {
                Some((w, _, t)) => (Some(&**w), Some(&*AtomicU8::from_mut_slice(*t))),
                None => (None, None),
            };
            let counts: Vec<isize> = touched
                .par_chunks_mut(grain * words)
                .zip(wet.par_chunks_mut(grain * words))
                .enumerate()
                .map(|(c, (tch, wt))| {
                    let mut count = 0isize;
                    // Added to, never overwritten (as Serial): the pipes' marks stand.
                    let start = c * grain;
                    for col in columns(selected.map(|_| &sc.commits), start..start + tch.len() / words) {
                        let j = (col - start) * words;
                        let touched = &mut tch[j..j + words];
                        if let Some(tk) = took && touched.iter().any(|&m| m != 0) {
                            tk[col].store(1, Ordering::Relaxed);
                        }
                        let mut changed = 0u32;
                        // A sleeper that did not run has no debits: only the rows proposed
                        // into change (as Serial).
                        let ran = awake(asleep, col) || woke.is_some_and(|w| w[col] != 0);
                        for (k, (t, word)) in touched.iter_mut().zip(&mut wt[j..j + words]).enumerate() {
                            let tv = *t;
                            if tv != 0 {
                                *t = 0;
                            }
                            let mut rows = if ran { *word | tv } else { tv };
                            while rows != 0 {
                                let bit = rows.trailing_zeros() as usize;
                                let y = k * MASK_ROWS + bit;
                                rows &= rows - 1;
                                let i = y * plane + col;
                                let dv = d.load(i);
                                if dv.to_bits() != 0 {
                                    d.store(i, 0.0);
                                }
                                pr.clear(i);
                                if dv != 0.0 {
                                    let old = fr.load(i);
                                    let new = commit(old, dv);
                                    fr.store(i, new);
                                    if marks.is_on() && new.to_bits() != old.to_bits() {
                                        changed |= marks.rows(y);
                                    }
                                    flip_wet(word, &mut count, bit, old, new);
                                }
                            }
                        }
                        marks.put(col, changed);
                    }
                    count
                })
                .collect();
            (counts.into_iter().sum(), head_visits)
        });
        if let Some(p) = plan {
            p.visits.head += head_visits;
            if !p.dense { p.visits.rule += sc.credits.len() + sc.commits.len(); }
        }
        count
    }
    #[cfg(test)]
    mod active_tests {
        use super::*;
        use crate::water::host::Exec;
        use crate::water::sleep::{Sleep, SleepParams};

        #[test]
        fn exchange_chunks_splitting_bitmap_words_match_the_plane_at_each_tick() {
            let grid = Grid { width: 67, depth: 3, height: 3, wrap_z: true };
            let plane = grid.plane();
            let mut void = vec![7; plane];
            let mut wet = vec![0; plane];
            let mut free = vec![0.0; grid.cells()];
            // A confined row and a free surface straddle both kinds of boundary.
            for col in [0, 36, 63, 64, 66, plane - 1] {
                wet[col] = 1;
                free[col] = 1.0;
                if col == 63 { void[col] = 1; }
            }
            let p = Params { min_spread: 1e-6, transfer_cap: 0.25, deadband: 1e-6,
                retain_rock: 0.0, retain_soil: 0.0 };
            let sp = SleepParams { eps: 1e-6, rest_substeps: 2, pool_wake: 0.0, edge_head: 0.0 };
            let mut fast = (Sleep::default(), Parallel::new(2), free.clone(), wet.clone());
            let mut full = (Sleep::default(), Parallel::new(2), free, wet);
            fast.1.grain = 37;
            full.0.force_plane(true);
            for _ in 0..8 {
                for (sleep, backend, free, wet) in [&mut fast, &mut full] {
                    sleep.begin(plane);
                    sleep.after_fall_with_faces(&Exec::serial(), grid, One, wet, &[], &[], None);
                    backend.exchange_sleeping(grid, free, &void, &[], &[], wet, &p, Some(&mut sleep.pass()));
                    sleep.update(&Exec::serial(), grid, One, free, wet, &void, &sp);
                }
                assert_eq!(fast.3, full.3);
                assert!(fast.2.iter().zip(&full.2).all(|(a, b)| a.to_bits() == b.to_bits()));
                assert_eq!(fast.0.stats, full.0.stats);
            }
        }
    }

}
