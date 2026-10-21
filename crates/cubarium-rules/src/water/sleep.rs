//! **Sleeping columns** (SLEEPING-WATER, `design/7_Research/fidelity-map-2026-10-18.md`
//! §1 (a); Wrysk 2026-10-18, "camera decides drawing only"): a wet column whose water has
//! stopped moving is skipped by the fall and the exchange until something moves it. Work is
//! saved where nothing is happening, never by where anybody is looking.
//!
//! # At rest means the exchange and the fall would do nothing
//!
//! (SLEEPING-WATER-R2.) A wet column is **at rest** in a substep when the exchange made no
//! proposal out of it, took none into it, and its water is **packed** after the fall (no wet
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
//! # Waking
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
//!   the rule's one tolerance;
//! - the host says so ([`Sleep::wake`]: a terrain edit in or beside it).
//!
//! So a disturbance crosses a sleeping region exactly as fast as it crosses an awake one, and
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

use core::sync::atomic::Ordering::Relaxed;
use core::sync::atomic::{AtomicU8, AtomicU16, AtomicU64};

use super::host::Exec;
use super::{Grid, Layout, NONE, has_row, mask_rows};

/// The knobs, in cell units and substeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SleepParams {
    /// Cells of water: how far a sleeper's signature may drift from its anchor (changes from
    /// outside the exchange and the fall) before it wakes.
    pub eps: f64,
    /// Substeps in a row a column must stay at rest before it sleeps.
    pub rest_substeps: u32,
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
}

/// What the exchange reads and writes for one substep of sleeping columns. Per column.
pub struct SleepPass<'a> {
    /// Nonzero: the column is asleep — it makes no proposals unless it is looked at and wakes.
    pub asleep: &'a [u8],
    /// Nonzero: phase A computes the column's heads (it is awake and wet, or asleep beside an
    /// awake wet column) and, if asleep, it is **looked at**: its proposals are made, and if it
    /// makes any it wakes. The exchange also looks at every sleeper with confined rows.
    pub heads: &'a [u8],
    /// Out: set nonzero for a sleeper that made a proposal (and so ran) this substep.
    pub woke: &'a mut [u8],
    /// Out: set nonzero for a column that made a proposal this substep.
    pub gave: &'a mut [u8],
    /// Out: set nonzero for a column that was proposed into this substep.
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
    drifted: Vec<u8>,
    heads: Vec<u8>,
    woke: Vec<u8>,
    gave: Vec<u8>,
    took: Vec<u8>,
    any_asleep: bool,
    pub stats: SleepStats,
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
        *self = Sleep {
            plane,
            asleep: vec![0; plane],
            quiet: vec![0; plane],
            anchor: vec![0.0; plane],
            pending: Vec::new(),
            run: vec![0; plane],
            drifted: vec![0; plane],
            heads: vec![0; plane],
            woke: vec![0; plane],
            gave: vec![0; plane],
            took: vec![0; plane],
            any_asleep: false,
            stats,
        };
    }

    /// Every column awake, every quiet window restarted.
    pub fn reset(&mut self) {
        self.asleep.fill(0);
        self.quiet.fill(0);
        self.pending.clear();
        self.any_asleep = false;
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

    /// **Before the fall**: size the state and wake every sleeper the host woke.
    pub fn begin(&mut self, plane: usize) {
        self.ensure(plane);
        for k in 0..self.pending.len() {
            let col = self.pending[k] as usize;
            if self.asleep[col] != 0 {
                self.asleep[col] = 0;
                self.quiet[col] = 0;
                self.stats.wakes += 1;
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
    /// marked; then which columns are awake and wet, and which have their heads computed (and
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
        let plane = grid.plane();
        self.stats.substeps += 1;
        for &col in woken {
            let col = col as usize;
            self.asleep[col] = 0;
            self.quiet[col] = 0;
            self.stats.wakes += 1;
            self.stats.drift_wakes += 1;
        }
        for &col in drifted {
            self.drifted[col as usize] = 1;
        }
        let asleep: &[u8] = &self.asleep;
        let run = AtomicU8::from_mut_slice(&mut self.run);
        let counts = exec.columns(plane, |cols| {
            let (mut wet_n, mut asleep_n, mut cells) = (0u64, 0u64, 0u64);
            for col in cols {
                let n: u32 = layout.column(wet, col).iter().map(|m| m.count_ones()).sum();
                cells += u64::from(n);
                let (is_wet, a) = (n != 0, asleep[col] != 0);
                wet_n += u64::from(is_wet);
                asleep_n += u64::from(is_wet && a);
                run[col].store(u8::from(is_wet && !a), Relaxed);
            }
            (wet_n, asleep_n, cells)
        });
        let (mut wet_n, mut asleep_n) = (0u64, 0u64);
        for (w, a, c) in counts {
            wet_n += w;
            asleep_n += a;
            self.stats.wet_cells += c;
        }
        self.stats.wet += wet_n;
        self.stats.asleep += asleep_n;
        // Asleep and dry columns alike count here: a dried sleeper woke in the fall.
        self.any_asleep = asleep_n > 0;
        // A sleeper beside an awake wet column is looked at, since that neighbour may have
        // changed; so is a drifted sleeper and every sleeper beside it.
        if self.any_asleep {
            let (run, drifted, asleep) = (&self.run[..], &self.drifted[..], &self.asleep[..]);
            let heads = AtomicU8::from_mut_slice(&mut self.heads);
            let moving = |c: usize| run[c] != 0 || drifted[c] != 0;
            exec.columns(plane, |cols| {
                for col in cols {
                    let h = run[col] != 0
                        || (asleep[col] != 0
                            && (drifted[col] != 0 || grid.neighbours(col).iter().any(|&n| n != NONE && moving(n))));
                    heads[col].store(u8::from(h), Relaxed);
                }
            });
        } else {
            self.heads.copy_from_slice(&self.run);
        }
    }

    /// The exchange's view for this substep, after [`Sleep::check`]; its outputs cleared.
    pub fn pass(&mut self) -> SleepPass<'_> {
        self.woke.fill(0);
        self.gave.fill(0);
        self.took.fill(0);
        SleepPass {
            asleep: &self.asleep,
            heads: &self.heads,
            woke: &mut self.woke,
            gave: &mut self.gave,
            took: &mut self.took,
        }
    }

    /// The same view as [`Sleep::pass`] **without clearing** what the exchange already wrote
    /// this substep: the local exchange runs after the virtual pipes ([`super::pipes`]) and adds
    /// its own `woke`, `gave` and `took` to theirs.
    pub fn pass_more(&mut self) -> SleepPass<'_> {
        SleepPass {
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
        let parts = exec.columns(plane, |cols| {
            let mut st = SleepStats::default();
            for col in cols {
                let was_drifted = drifted[col].swap(0, Relaxed) != 0;
                if asleep[col].load(Relaxed) != 0 {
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
                        quiet[col].store(0, Relaxed);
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
                            }
                        }
                    }
                } else {
                    quiet[col].store(0, Relaxed);
                }
            }
            st
        });
        for st in parts {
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
    }
}

#[cfg(not(target_arch = "nvptx64"))]
impl Sleep {
    /// Retained and live bytes per buffer, for host diagnostics.
    pub fn heap_usage(&self) -> [(&'static str, usize, usize); 10] {
        [
            ("asleep", self.asleep.capacity() * core::mem::size_of::<u8>(), self.asleep.len() * core::mem::size_of::<u8>()),
            ("quiet", self.quiet.capacity() * core::mem::size_of::<u16>(), self.quiet.len() * core::mem::size_of::<u16>()),
            ("anchor", self.anchor.capacity() * core::mem::size_of::<f64>(), self.anchor.len() * core::mem::size_of::<f64>()),
            ("pending", self.pending.capacity() * core::mem::size_of::<u32>(), self.pending.len() * core::mem::size_of::<u32>()),
            ("run", self.run.capacity() * core::mem::size_of::<u8>(), self.run.len() * core::mem::size_of::<u8>()),
            ("drifted", self.drifted.capacity() * core::mem::size_of::<u8>(), self.drifted.len() * core::mem::size_of::<u8>()),
            ("heads", self.heads.capacity() * core::mem::size_of::<u8>(), self.heads.len() * core::mem::size_of::<u8>()),
            ("woke", self.woke.capacity() * core::mem::size_of::<u8>(), self.woke.len() * core::mem::size_of::<u8>()),
            ("gave", self.gave.capacity() * core::mem::size_of::<u8>(), self.gave.len() * core::mem::size_of::<u8>()),
            ("took", self.took.capacity() * core::mem::size_of::<u8>(), self.took.len() * core::mem::size_of::<u8>()),
        ]
    }
}
