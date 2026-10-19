//! **Sleeping columns** (SLEEPING-WATER, `design/7_Research/fidelity-map-2026-10-18.md`
//! §1 (a); Wrysk 2026-10-18, "camera decides drawing only"): a wet column whose water has
//! stopped moving is skipped by the fall and the exchange until something moves it. Work is
//! saved where nothing is happening, never by where anybody is looking.
//!
//! # At rest
//!
//! Settled water in this solver is not still: it circulates. Head reaches across submerged
//! water ([`super::HEAD_PASSES`]), so every full cell pushes with the highest head around it
//! against each neighbour's own, and a lake whose surface differs by a thousandth of a cell
//! from one column to the next trades about that much across every face, every substep, while
//! no column's total moves (the 2026-10-19 probe on the settled wide world: 99.6 % of lake
//! columns changed by under 1e-4 of a cell in a substep, while the exchange thinned stacks by
//! more than that and the next fall packed them again). So rest is measured on what a column
//! **holds**, not on what passes through it. A wet column is at rest in a substep when
//!
//! - the exchange changed its total (the sum of its fills, its **signature**) by no more than
//!   `eps`, and
//! - it was **packed** after its fall: no wet cell over a void cell with more than `eps` of
//!   room, so nothing in it is still on its way down ([`loose`]).
//!
//! After `rest_substeps` such substeps in a row it falls asleep. Changes from outside the
//! exchange (evaporation, infiltration, a seep) do not count against an awake column: they
//! move a column without making it move anything.
//!
//! # An asleep column is a wall
//!
//! It runs neither the fall nor the exchange, and the exchange across every face between it
//! and an awake column is suppressed **both ways**: the awake side's proposals into it are
//! dropped and it makes none, so two columns either both trade or neither does. Suppressing
//! one way only — the first trial of this rule — breaks the circulation at every edge of a
//! sleeping region: the awake side goes on giving and stops getting, moves, wakes the sleeper,
//! and the region frays from its edges until almost nothing sleeps. What a wall gives up is
//! the circulation, which nets to nothing over a settled face.
//!
//! What a wall must not hold back is a real difference, so a sleeper wakes when
//!
//! - an awake neighbour's surface stands more than `eps` above or below its own across a face
//!   both have open (the exchange's own surface heads; an open dry cell's head is its floor):
//!   one of the two would spill into the other ([`SleepPass::pushed`], from the exchange);
//! - an awake neighbour pushes harder than `eps` through submerged water, which the surfaces
//!   do not show: its driving head above the sleeper's where both cells are full (a roofed
//!   passage), or its proposal into the sleeper, before it is dropped, over `eps`;
//! - its own signature leaves the one it fell asleep with by more than `eps`, whatever moved
//!   it: rain or delivered rain, infiltration, a seep, a drip, the spring, a drink, anything
//!   that writes free water. Changes too small to wake it add up until they do
//!   ([`Sleep::check`]);
//! - the host says so ([`Sleep::wake`]: a terrain edit).
//!
//! A woken column runs the next substep and wakes the sleepers beyond it the same way, so a
//! disturbance spreads through a sleeping lake one column a substep, which is as fast as the
//! exchange moves water. Everything else still happens to a sleeper: it is rained on,
//! evaporates, infiltrates, drains and seeps as before, so conservation is exact.
//!
//! **The last fall.** A column that falls asleep at an exchange runs one more fall before it
//! stops ([`Sleep::after_fall`]) and sleeps on the packed state that leaves. Every exchange
//! reads its neighbours after their fall; a sleeper frozen straight after its exchange would
//! show them a stack a few thousandths short in every cell, so lower, so worth pouring into.
//!
//! **Uniform evaporation.** A level lake evaporating at one rate everywhere stays level, so the
//! host moves an asleep column's signature by what evaporation took from it
//! ([`Sleep::discount`]) when it and every wet neighbour took the whole draw, and a lake sleeps
//! through the draw. Anywhere the draw is uneven the loss counts like any other change.
//!
//! Every decision is per column and reads only the water, the masks and this state, never
//! which thread computed what, so the serial and pooled drivers sleep and wake the same columns
//! and move the same water.

use super::{Grid, Layout, NONE, has_row, mask_rows};

/// The knobs, in cell units and substeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SleepParams {
    /// Cells of water: the most an exchange may move a column, the most room under the water
    /// of a packed column, the most a sleeper's water may move, and the most an awake
    /// neighbour's level may differ or its proposal be, without it counting as motion.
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
    /// Of those, the asleep ones (skipped by the fall and the exchange).
    pub asleep: u64,
    /// Columns woken, by any cause.
    pub wakes: u64,
    /// Of those, woken by their own signature.
    pub drift_wakes: u64,
    /// Of those, woken across a wall by an awake neighbour.
    pub push_wakes: u64,
    /// Columns that fell asleep.
    pub sleeps: u64,
    /// Awake wet-column substeps measured, and of those the ones the exchange moved by more
    /// than `eps` and the ones loose after the fall.
    pub measured: u64,
    pub moved: u64,
    pub loose: u64,
}

/// What the exchange reads and writes for one substep of sleeping columns. Per column.
pub struct SleepPass<'a> {
    /// Nonzero: the column is asleep — a wall the exchange neither runs nor proposes into.
    pub asleep: &'a [u8],
    /// Nonzero: phase A computes the column's heads (it is awake and wet, or beside one): an
    /// awake column reads them across its faces, a sleeper's to decide whether to wake it.
    pub heads: &'a [u8],
    /// Out: set nonzero for a sleeper an awake neighbour's level differs from by more than
    /// `eps` across an open face, or proposed more than `eps` into.
    pub pushed: &'a mut [u8],
    /// Out, for every awake wet column: its signature after the commit ([`signature`]).
    pub sig: &'a mut [f64],
    pub eps: f64,
}

/// A column that has just fallen asleep: it skips the exchange from now on, but runs one more
/// fall first and takes its anchor after it ([`Sleep::after_fall`]).
const DROWSY: u8 = 2;
/// Asleep: skipped by the fall and the exchange.
const ASLEEP: u8 = 1;

/// The per-column sleep state of one world's water. A cache: a fresh one has every column
/// awake, so dropping it costs at most `rest_substeps` of work and changes no water.
#[derive(Clone, Debug, Default)]
pub struct Sleep {
    plane: usize,
    /// Per column: 0 awake, [`DROWSY`], [`ASLEEP`].
    asleep: Vec<u8>,
    /// Per column, nonzero where the fall skips it: [`ASLEEP`] only.
    skip_fall: Vec<u8>,
    /// Per column: substeps at rest in a row.
    quiet: Vec<u16>,
    /// Per column: the signature it sleeps on.
    anchor: Vec<f64>,
    /// Per column, this substep: the signature after the fall, before the exchange.
    before: Vec<f64>,
    /// Per column, set by the host, read by the next check.
    pending: Vec<u8>,
    /// Per column, this substep: wet at the check; awake and wet; heads computed; loose after
    /// the fall; pushed or pulled across a wall while asleep.
    wet: Vec<u8>,
    run: Vec<u8>,
    heads: Vec<u8>,
    loose: Vec<u8>,
    pushed: Vec<u8>,
    sig: Vec<f64>,
    any_asleep: bool,
    any_drowsy: bool,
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
/// `eps` of room, so the fall still has work in it (a film or a shower on its way down). A
/// packed column — every wet cell on ground or on a cell full to within `eps` — has none.
/// `void` is the column's non-solid rows.
#[inline]
pub fn loose(plane: usize, col: usize, wet: &[u128], void: &[u128], free: &[f64], eps: f64) -> bool {
    for y in mask_rows(wet) {
        if y > 0 && has_row(void, y - 1) && 1.0 - free[(y - 1) * plane + col] > eps {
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
            skip_fall: vec![0; plane],
            quiet: vec![0; plane],
            anchor: vec![0.0; plane],
            before: vec![0.0; plane],
            pending: vec![0; plane],
            wet: vec![0; plane],
            run: vec![0; plane],
            heads: vec![0; plane],
            loose: vec![0; plane],
            pushed: vec![0; plane],
            sig: vec![0.0; plane],
            any_asleep: false,
            any_drowsy: false,
            stats,
        };
    }

    /// Every column awake, every quiet window restarted.
    pub fn reset(&mut self) {
        self.asleep.fill(0);
        self.skip_fall.fill(0);
        self.quiet.fill(0);
        self.pending.fill(0);
        self.any_asleep = false;
        self.any_drowsy = false;
    }

    /// Wake column `col` at the next check: a host's own reason.
    pub fn wake(&mut self, col: usize) {
        if col < self.plane {
            self.pending[col] = 1;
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

    /// **Before the fall**: wake every sleeper the host woke or whose water moved more than
    /// `eps` since it fell asleep; then which columns are awake and wet, and which have their
    /// heads computed.
    pub fn check<L: Layout>(&mut self, grid: Grid, layout: L, free: &[f64], wet: &[u128], p: &SleepParams) {
        let plane = grid.plane();
        self.ensure(plane);
        self.stats.substeps += 1;
        let mut any_asleep = false;
        for col in 0..plane {
            let w = layout.column(wet, col);
            let is_wet = w.iter().any(|&m| m != 0);
            self.wet[col] = u8::from(is_wet);
            if self.asleep[col] != 0 {
                // A drowsy column takes its anchor after this substep's fall; until then it has
                // none to drift from.
                let woke = if self.pending[col] != 0 {
                    true
                } else if self.asleep[col] == ASLEEP
                    && (signature(plane, col, w, free) - self.anchor[col]).abs() > p.eps
                {
                    self.stats.drift_wakes += 1;
                    true
                } else {
                    false
                };
                if woke {
                    self.asleep[col] = 0;
                    self.quiet[col] = 0;
                    self.stats.wakes += 1;
                }
            }
            self.pending[col] = 0;
            let asleep = self.asleep[col] != 0;
            any_asleep |= asleep;
            if is_wet {
                self.stats.wet += 1;
                self.stats.asleep += u64::from(asleep);
            }
            self.run[col] = u8::from(is_wet && !asleep);
            self.skip_fall[col] = u8::from(self.asleep[col] == ASLEEP);
            self.pushed[col] = 0;
        }
        self.any_asleep = any_asleep;
        // A sleeper's heads are read by every awake neighbour, wet or dry: a wet one proposes
        // across the face, a dry one asks whether the sleeper would spill into it.
        for col in 0..plane {
            self.heads[col] = u8::from(
                self.run[col] != 0
                    || (self.wet[col] != 0
                        && self.asleep[col] != 0
                        && grid.neighbours(col).iter().any(|&n| n != NONE && self.asleep[n] == 0)),
            );
        }
    }

    /// Per column, nonzero where the fall skips it; `None` when nothing is asleep.
    pub fn skip(&self) -> Option<&[u8]> {
        self.any_asleep.then_some(&self.skip_fall[..])
    }

    /// **After the fall**: every awake column's looseness, and every column that fell asleep at
    /// the last exchange — which has now run its last fall — takes its anchor and sleeps on.
    pub fn after_fall<L: Layout>(
        &mut self,
        grid: Grid,
        layout: L,
        free: &[f64],
        wet: &[u128],
        void: &[u128],
        p: &SleepParams,
    ) {
        let plane = grid.plane();
        let drowsy = std::mem::take(&mut self.any_drowsy);
        for col in 0..plane {
            if self.run[col] != 0 {
                let w = layout.column(wet, col);
                self.before[col] = signature(plane, col, w, free);
                self.loose[col] = u8::from(loose(plane, col, w, layout.column(void, col), free, p.eps));
            } else if drowsy && self.asleep[col] == DROWSY {
                self.anchor[col] = signature(plane, col, layout.column(wet, col), free);
                self.asleep[col] = ASLEEP;
            }
        }
    }

    /// The exchange's view for this substep, after [`Sleep::check`].
    pub fn pass(&mut self, p: &SleepParams) -> SleepPass<'_> {
        SleepPass {
            asleep: &self.asleep,
            heads: &self.heads,
            pushed: &mut self.pushed,
            sig: &mut self.sig,
            eps: p.eps,
        }
    }

    /// **After the exchange**: every awake wet column measured — moved by the exchange or loose
    /// after the fall restarts its count, at rest counts on and falls asleep at
    /// `rest_substeps` — and every sleeper the exchange found a real difference at wakes.
    pub fn update(&mut self, grid: Grid, p: &SleepParams) {
        let plane = grid.plane();
        debug_assert_eq!(plane, self.plane);
        let rest = p.rest_substeps.clamp(1, u32::from(u16::MAX)) as u16;
        for col in 0..plane {
            if self.run[col] != 0 {
                self.stats.measured += 1;
                let moved = (self.sig[col] - self.before[col]).abs() > p.eps;
                let loose = self.loose[col] != 0;
                self.stats.moved += u64::from(moved);
                self.stats.loose += u64::from(loose);
                if moved || loose {
                    self.quiet[col] = 0;
                } else {
                    self.quiet[col] = self.quiet[col].saturating_add(1);
                    if self.quiet[col] >= rest {
                        self.asleep[col] = DROWSY;
                        self.any_drowsy = true;
                        self.stats.sleeps += 1;
                    }
                }
            } else if self.asleep[col] != 0 {
                if self.pushed[col] != 0 {
                    self.asleep[col] = 0;
                    self.quiet[col] = 0;
                    self.stats.wakes += 1;
                    self.stats.push_wakes += 1;
                }
            } else {
                self.quiet[col] = 0;
            }
        }
    }
}
