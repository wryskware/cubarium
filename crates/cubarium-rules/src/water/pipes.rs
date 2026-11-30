//! **Virtual pipes** (PIPES, Wrysk 2026-10-20: "yes option 1 pipes"): the law that moves
//! water standing open to the sky between neighbouring columns. Design note:
//! `design/water-pipes-2026-10-20.md`; the review that asked for it:
//! `design/7_Research/astra-water-flow-review-2026-10-20.md` (option B, the local-inertial
//! variant).
//!
//! # State and geometry
//!
//! Each column's **sky-open void run** (the run whose top is the world's top row, from the
//! host's `sky` floor) holds a **supported stack**: from its floor `b` up, the full cells,
//! then the first cell that is not full. Its surface `η = s + free[s]` (cells above `y = 0`,
//! `s` that cell's row) and its depth `η − b`. Water above `s` (a shower, a waterfall's
//! falling cells) is **detached**: it falls and does not conduct.
//!
//! Every face between two columns' sky runs carries a **discharge per metre of face**, `q`
//! m²/s, positive towards `+x` / `+z`. It is the state the rule keeps (`qx` for the face to
//! the `+x` neighbour, `qz` to the `+z` one, per column).
//!
//! # One step (Bates, Horritt & Fewtrell 2010)
//!
//! With `z_f` the face's sill (the higher of the two floors), each side's surface clamped up
//! to it (`η' = max(η, z_f)`: water below a sill does not see the face, and a free overfall
//! sees the sill, not the pool far below), the flow depth `h_f = max(η'_a, η'_b) − z_f`, the
//! slope `S = (η'_a − η'_b) / Δx` and the bed's Manning roughness `n`, the update uses
//! conducting depth `h` after retention and centred discharge `q_θ` (the in-line mean is
//! `q_line`, [`PipeParams::theta`] sets the weight):
//!
//! ```text
//! q_θ = θ q + (1 − θ) q_line
//! q ← (q_θ + g h Δt S) / (1 + g Δt n² |q_θ| / h^(7/3) + d Δt)
//! ```
//!
//! — the local-inertial momentum equation with flux centring and semi-implicit friction,
//! using the conducting depth after retention (below). Linear damping `d` is full in
//! deep water and fades below [`PipeParams::damping_depth`], where friction already rules. `q` then crosses as a volume `q Δx Δt` debited from the column
//! upstream of it and credited to the one downstream, **the same number on both sides**.
//! Water reaching a column whose surface stands below the sill enters it **at the sill row**
//! and falls from there (a ledge's lip; the fall phase carries it down). Nothing is delivered
//! twice: the local exchange makes no offer across a face these own
//! ([`super::Field::sky`]).
//!
//! **Positivity** is a limiter, not a deletion: a column whose outflows in one step would
//! take more than its water over the retention depth has every outflow scaled by the same
//! factor, and the scaled `q` is what the face keeps.
//!
//! **Retention** (WATER-FILM): the bottom `retain` of each column's water, by its floor's
//! material, is dead storage — it does not conduct ([`Surface`]'s available water excludes
//! it), and a face whose flow runs off the upstream column's own floor conducts only the
//! depth above it. A face whose conducting depth is no more than the **held film**
//! ([`PipeParams::hold`], PIPES-SLEEP) carries nothing: under Manning friction a film running
//! off a lip thins as a power law and never reaches the retention, so without the hold a
//! drained slope would trickle, and stay awake, for ever.
//!
//! **Lakes at rest** have `S = 0` on every face, so `q` stays exactly zero: level water is a
//! fixed point, whatever the floor under it does (the scheme is well-balanced by building
//! the slope from surfaces only).
//!
//! **Steps.** One call is one hydraulic substep of the tick, split into as many pipe steps as
//! the Courant bound `Δt (|u| + sqrt(g h)) ≤ cfl · Δx` asks, over the fastest face of the last
//! call and the deepest active column now, capped at [`PipeParams::max_steps`]
//! ([`PipeParams::cfl`]).
//!
//! # Determinism and parallelism
//!
//! Four passes per step, each over columns and separated by a barrier: the **scan** (each
//! column's surface), the **faces** (each column computes the two faces it owns from its own
//! and its neighbours' scans), the **limiter** (each column from its four faces), the
//! **apply** (each column from its four faces and its neighbours' limiters writes only its
//! own cells and its own two faces). No value depends on which thread computed it or in what
//! order, so the serial and pooled drivers agree **to the bit**.

use core::sync::atomic::Ordering::Relaxed;
use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64};

use super::host::{Exec, F64s, put_u8, put_u32};
use super::sleep::{ColumnSet, SleepPass, columns};
use super::{Grid, MASK_ROWS, NONE, has_row, is_full};
use crate::math;

/// Standard gravity, m/s². A physical constant, not a knob.
pub const GRAVITY: f64 = 9.80665;

/// The rule's numbers, in the units it computes in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipeParams {
    /// The cell's edge, m: a face's width and the distance between column centres.
    pub voxel_m: f64,
    /// Manning's `n`, s/m^(1/3), over `[rock or bedrock or the world floor, soil]`.
    pub manning: [f64; 2],
    /// The retention depth, **cells**, over the same two floors (WATER-FILM).
    pub retain: [f64; 2],
    /// The Courant number a step is held to.
    pub cfl: f64,
    /// The most steps one call takes.
    pub max_steps: u32,
    /// De Almeida et al. 2012's flux-centring weight; 1 is Bates et al. 2010 unmodified.
    pub theta: f64,
    /// The largest Froude number a face carries; zero is no cap.
    pub froude_max: f64,
    /// Linear damping of a face's momentum, per second, beside friction (zero: none), at a
    /// flow depth of `damping_depth` and over; in proportion to the depth below it.
    pub damping: f64,
    /// The flow depth, m, at which [`PipeParams::damping`] reaches its full rate.
    pub damping_depth: f64,
    /// Cells of head (and of volume per step): a face whose surfaces differ by no more than
    /// this has no slope, and once its flow moves no more than this per step it stops
    /// exactly (`Config::free_flow_deadband`, the same fixed point the local exchange has).
    pub deadband: f64,
    /// The **held film**, cells (FILM-HOLD): a face whose conducting depth (its flow depth
    /// over the retention it runs off) is no more than this carries nothing, and its momentum
    /// stops. Surface tension pins a film this thin; without it a drained slope's lips trickle
    /// for ever under Manning friction (the conducting depth decays as a power law and never
    /// reaches zero) and nothing on it sleeps.
    pub hold: f64,
    /// The **stopping discharge**, m²/s: a face with no head drive (its surfaces within
    /// [`PipeParams::deadband`]) whose discharge has decayed to no more than this stops
    /// exactly.
    pub q_stop: f64,
    /// **Still water** (LAKE-SLEEP), cells of head: with sleeping columns, a face whose
    /// surfaces differ by no more than this and whose flow is no faster than
    /// [`PipeParams::still_speed`] is still. Water crossing a still face moves as always but
    /// marks nothing for the sleep rule: it keeps no column awake and wakes no sleeper. Both
    /// zero: every face that moves water marks, as before.
    pub still_head: f64,
    /// Metres per second, depth-averaged (`|q| / h`): the fastest a still face carries water.
    pub still_speed: f64,
    /// How many times the still thresholds a face must pass to wake a sleeper (at least 1):
    /// the hysteresis that keeps a column on the edge of still from sleeping and waking every
    /// few substeps.
    pub still_wake: f64,
}

/// One side of a face, as the scan saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    /// The floor of its sky run: the row its supported water starts at.
    pub bed: u32,
    /// Its surface, cells above `y = 0` (`bed` when dry).
    pub eta: f64,
    /// Its floor's material: 0 rock, bedrock or the world floor; 1 soil.
    pub mat: u8,
}

/// **One face's step**: the new discharge per metre of face from `a` to `b`, m²/s, and the
/// flow depth it was computed over, m (zero for a dry face). `q_old` is the face's own last
/// discharge and `q_line` the mean of the two faces in line with it (θ-centring).
#[inline]
pub fn face(q_old: f64, q_line: f64, a: Side, b: Side, dt: f64, p: &PipeParams) -> (f64, f64) {
    let zf = a.bed.max(b.bed) as f64;
    let ea = a.eta.max(zf);
    let eb = b.eta.max(zf);
    let d = ea - eb;
    let hf = ea.max(eb) - zf;
    // The face's bed is the higher floor (the sill); on a level face, the upstream column's.
    // Water running off the upstream column's own floor conducts only over its retention
    // depth; water rising out of a deeper column over a sill has its film in the sill's
    // column, which holds it as that column's own dead storage.
    let a_up = d >= 0.0;
    let (mat, sill_up) = if a.bed > b.bed {
        (a.mat, a_up)
    } else if b.bed > a.bed {
        (b.mat, !a_up)
    } else if a_up {
        (a.mat, true)
    } else {
        (b.mat, true)
    };
    let hc = if sill_up { hf - p.retain[mat as usize] } else { hf };
    // A film no deeper than the held one does not conduct: the face stops dead, so a drained
    // slope comes to rest in finite time (water at most `hold` over its retention stays).
    if !(hc > p.hold.max(0.0)) {
        return (0.0, 0.0);
    }
    let h = hc * p.voxel_m;
    // Surfaces in cells over a one-cell run: the slope, dimensionless.
    let s = if d.abs() > p.deadband { d } else { 0.0 };
    let qt = p.theta * q_old + (1.0 - p.theta) * q_line;
    let n = p.manning[mat as usize];
    let h73 = h * h * math::cbrt(h);
    // The damping is for deep water, where friction is weak: a few-centimetre stream or a
    // draining film keeps the bed's friction alone.
    let damp = if p.damping_depth > 0.0 { p.damping * (h / p.damping_depth).min(1.0) } else { p.damping };
    let mut q = (qt + GRAVITY * h * dt * s) / (1.0 + GRAVITY * dt * n * n * qt.abs() / h73 + damp * dt);
    if s == 0.0 && (q.abs() <= p.q_stop || q.abs() * dt / (p.voxel_m * p.voxel_m) <= p.deadband) {
        q = 0.0;
    }
    if p.froude_max > 0.0 {
        let cap = p.froude_max * h * math::sqrt(GRAVITY * h);
        q = q.clamp(-cap, cap);
    }
    // Only water standing above the sill crosses it, momentum or not: the column the flow
    // leaves must hold some there, and one step takes no more than it holds there.
    let from = if q > 0.0 { a.eta } else { b.eta };
    let above = from - zf;
    if !(above > 0.0) {
        return (0.0, h);
    }
    let most = above * p.voxel_m * p.voxel_m / dt;
    (q.clamp(-most, most), h)
}

/// **A face's steady discharge** per metre of face, m²/s: what [`face`] carries in a steady,
/// uniform flow, where the face carries what the faces in line with it do (`q_old = q_line =
/// q`) and a step leaves it as it was. `h` is the **conducting** depth, m (the flow depth over
/// the retention the water runs off), `s` the surface's fall over the run (dimensionless:
/// cells of head over cells of run) and `n` the bed's Manning roughness. Putting `q' = q` into
/// the face's update, `dt` cancels and
///
/// ```text
/// q (g n² q / h^(7/3) + d) = g h s,    d the face's damping at that depth,
/// ```
///
/// whose positive root this returns: Manning's `h^(5/3) √s / n` where `d` is zero, less where
/// the water is deep enough to be damped. It keeps the face's other rules: nothing over a
/// film no deeper than the held one or a slope within the deadband, and the Froude cap. The
/// step count and substeps do not enter it, so it is what a channel carries at any fidelity.
pub fn steady(h: f64, s: f64, n: f64, p: &PipeParams) -> f64 {
    if !(h > p.hold.max(0.0) * p.voxel_m) || !(s > p.deadband) {
        return 0.0;
    }
    let damp = if p.damping_depth > 0.0 { p.damping * (h / p.damping_depth).min(1.0) } else { p.damping };
    let friction = GRAVITY * n * n / (h * h * math::cbrt(h));
    let drive = GRAVITY * h * s;
    // The quadratic's positive root, written so neither term vanishing divides by zero.
    let mut q = 2.0 * drive / (damp + math::sqrt(damp * damp + 4.0 * friction * drive));
    if p.froude_max > 0.0 {
        q = q.min(p.froude_max * h * math::sqrt(GRAVITY * h));
    }
    q
}

/// **A column's supported stack**: the row of its surface cell (the first row at or above
/// `bed` that is not full; `height` when the run is full to the ceiling) and its surface,
/// cells. `None` for a column with no sky-open run (`bed >= height`). `wet` is the column's
/// own mask words; `free` the world's fills.
#[inline]
pub fn stack(grid: Grid, col: usize, bed: u32, wet: &[u128], free: &[f64]) -> Option<(u32, f64)> {
    let (plane, height) = (grid.plane(), grid.height);
    let b = bed as usize;
    if b >= height {
        return None;
    }
    if !has_row(wet, b) {
        return Some((bed, bed as f64));
    }
    let mut y = b;
    while y < height && is_full(free[y * plane + col]) {
        y += 1;
    }
    if y == height {
        return Some((height as u32, height as f64));
    }
    Some((y as u32, y as f64 + free[y * plane + col]))
}

/// What the pipes read and write of a world's water: the fills in the world's index order,
/// the wet set's per-column mask words (`grid.mask_words()` each, kept in step), the soil
/// rows (empty: every floor rock), each column's sky-open floor (`height`: none), and the
/// faces' discharges, m²/s, per column: `qx` to the `+x` neighbour (wrapping), `qz` to the
/// `+z` one (zero at a ring's last row; on a torus the last row's is the seam face to row 0).
pub struct Surface<'a> {
    pub grid: Grid,
    pub free: &'a mut [f64],
    pub wet: &'a mut [u128],
    pub soil: &'a [u128],
    pub sky: &'a [u32],
    pub qx: &'a mut [f64],
    pub qz: &'a mut [f64],
    /// Where the step marks the cells whose free water it changes ([`super::marks`]);
    /// [`super::Marks::none`] marks nothing.
    pub marks: super::Marks<'a>,
}

#[derive(Clone, Default)]
struct FlowColumns {
    donors: ColumnSet,
    ends: ColumnSet,
}

/// Each worker scans in column order. Combine its contributions to a word before
/// publishing it. Other workers may own faces entering the very same word.
#[derive(Clone, Copy, Default)]
struct FlowWord {
    index: usize,
    donors: u64,
    ends: u64,
}

impl FlowWord {
    fn add(&mut self, sets: (&[AtomicU64], &[AtomicU64]), col: usize, donor: bool) {
        let index = col / 64;
        if index != self.index {
            self.flush(sets);
            self.index = index;
        }
        let bit = 1 << (col % 64);
        self.ends |= bit;
        if donor { self.donors |= bit; }
    }

    fn flush(&mut self, (donors, ends): (&[AtomicU64], &[AtomicU64])) {
        if self.donors != 0 { donors[self.index].fetch_or(self.donors, Relaxed); }
        if self.ends != 0 { ends[self.index].fetch_or(self.ends, Relaxed); }
        self.donors = 0;
        self.ends = 0;
    }
}

/// The per-column buffers the passes hand each other, sized on first use. Nothing here is
/// state: every entry is written before it is read inside one step.
#[derive(Clone, Default)]
pub struct PipeScratch {
    previous: ColumnSet,
    flow: FlowColumns,
    eta: Vec<f64>,
    avail: Vec<f64>,
    top: Vec<u32>,
    mat: Vec<u8>,
    on: Vec<u8>,
    lam: Vec<f64>,
    nx: Vec<f64>,
    nz: Vec<f64>,
    /// Per column, its two owned faces this step: nonzero when the face stirs (it is not still,
    /// [`PipeParams::still_head`]).
    sx: Vec<u8>,
    sz: Vec<u8>,
}

impl PipeScratch {
    fn ensure(&mut self, plane: usize) {
        if self.eta.len() != plane {
            *self = PipeScratch {
                previous: ColumnSet::default(),
                flow: FlowColumns::default(),
                eta: vec![0.0; plane],
                avail: vec![0.0; plane],
                top: vec![0; plane],
                mat: vec![0; plane],
                on: vec![0; plane],
                lam: vec![1.0; plane],
                nx: vec![0.0; plane],
                nz: vec![0.0; plane],
                sx: vec![0; plane],
                sz: vec![0; plane],
            };
        }
    }

    /// Bytes of buffer held.
    pub fn bytes(&self) -> usize {
        self.previous.bytes() + self.flow.donors.bytes() + self.flow.ends.bytes()
            + 8 * (self.eta.len() + self.avail.len() + self.lam.len() + self.nx.len() + self.nz.len())
            + 4 * self.top.len()
            + self.mat.len()
            + self.on.len()
            + self.sx.len()
            + self.sz.len()
    }
}

/// What one call did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PipeReport {
    /// The change in the number of wet cells.
    pub wet: isize,
    /// Pipe steps taken.
    pub steps: u32,
    /// The fastest face of the last step, `|u| + sqrt(g h)`, m/s: the next call's Courant
    /// bound reads it (the host keeps it with the faces).
    pub speed: f64,
    /// Water a column could not take because its sky run was full to the ceiling, `(column,
    /// cells)`, for the host to place. Never debited from anywhere else twice: it was
    /// debited once, upstream.
    pub unplaced: Vec<(u32, f64)>,
    /// Cells of water that crossed a face, summed over the steps.
    pub moved: f64,
}

/// The grid's `+x` neighbour (wrapping) and `-x` neighbour of column `c`.
#[inline(always)]
fn east_west(width: usize, c: usize) -> (usize, usize) {
    let x = c % width;
    let e = if x + 1 == width { c + 1 - width } else { c + 1 };
    let w = if x == 0 { c + width - 1 } else { c - 1 };
    (e, w)
}

/// **One hydraulic substep of the pipes**, `dt` seconds, on `exec`. `speed` is the last
/// call's [`PipeReport::speed`]. With `sleep` ([`super::sleep`]), a sleeping column takes
/// part only if it is looked at (`heads`); any column that gives or takes water is marked
/// (`gave`, `took`; `woke` for a sleeper) when the face exceeds its still thresholds
/// ([`PipeParams::still_head`], [`PipeParams::still_speed`], [`PipeParams::still_wake`]).
/// Flow over a still face can count as at rest.
pub fn step(
    exec: &Exec<'_>,
    s: Surface<'_>,
    sc: &mut PipeScratch,
    p: &PipeParams,
    dt: f64,
    speed: f64,
    mut sleep: Option<&mut SleepPass<'_>>,
) -> PipeReport {
    let grid = s.grid;
    let plane = grid.plane();
    let words = grid.mask_words();
    assert!(
        s.free.len() == grid.cells()
            && s.wet.len() == plane * words
            && (s.soil.is_empty() || s.soil.len() == plane * words)
            && s.sky.len() == plane
            && s.qx.len() == plane
            && s.qz.len() == plane
    );
    sc.ensure(plane);
    let Surface {
        free,
        wet,
        soil,
        sky,
        qx,
        qz,
        marks: jm,
        ..
    } = s;
    let mut rep = PipeReport::default();
    let mut plan = sleep.as_deref_mut().and_then(|s| s.columns.take());
    if let Some(plan) = plan.as_mut() {
        if !plan.dense && !plan.flow_checked {
            for c in 0..plane {
                if qx[c] != 0.0 || qz[c] != 0.0 { plan.set.insert(c); }
            }
        }
        if !plan.dense {
            // A retained column still reads its neighbour across the set boundary. After
            // a dense scan, a departed column's old on/eta can supply a fictitious flow.
            sc.previous.departed(plan.set, |c| {
                sc.on[c] = 0;
                sc.nx[c] = 0.0;
                sc.nz[c] = 0.0;
                sc.sx[c] = 0;
                sc.sz[c] = 0;
                sc.lam[c] = 1.0;
            });
        }
    }
    let selected = plan.as_ref().filter(|p| !p.dense).map(|p| &*p.set);
    let deepest = scan(exec, selected, grid, &*free, &*wet, soil, sky, &*qx, &*qz, sc, p, sleep.as_deref());
    let fastest = speed.max(math::sqrt(GRAVITY * deepest * p.voxel_m));
    let want = dt * fastest / (p.cfl * p.voxel_m);
    let steps = if want > 1.0 {
        (math::ceil(want) as u32).clamp(1, p.max_steps.max(1))
    } else {
        1
    };
    let sub = dt / f64::from(steps);
    rep.steps = steps;
    let mut flow = core::mem::take(&mut sc.flow);
    for k in 0..steps {
        let selected = plan.as_ref().filter(|p| !p.dense).map(|p| &*p.set);
        let visits = selected.map_or(plane as u64, ColumnSet::len);
        if k > 0 {
            scan(exec, selected, grid, &*free, &*wet, soil, sky, &*qx, &*qz, sc, p, sleep.as_deref());
        }
        let fast = faces(exec, selected, grid, soil, sky, &*qx, &*qz, sc, p, sub, sleep.is_some(), selected.map(|_| &mut flow));
        rep.speed = rep.speed.max(fast);
        let donors = selected.map(|_| &flow.donors);
        let ends = selected.map(|_| &flow.ends);
        limit(exec, donors, grid, sc, p, sub);
        let arrived = apply(exec, ends, grid, free, wet, sky, qx, qz, sc, p, sub, sleep.as_deref_mut(), &mut rep, jm);
        if let Some(plan) = plan.as_mut() {
            plan.visits.pipes += 2 * visits + donors.map_or(plane as u64, ColumnSet::len)
                + ends.map_or(plane as u64, ColumnSet::len);
            for c in arrived { plan.set.include(grid, c); }
        }
    }
    if let Some(p) = plan.as_ref().filter(|p| !p.dense) {
        sc.previous.clone_from(p.set);
    } else {
        sc.previous.all(plane);
    }
    sc.flow = flow;
    if let Some(sp) = sleep { sp.columns = plan; }
    rep
}

/// Whether column `c`'s sky-open floor `b` rests on a soil cell (`1`) or rock (`0`).
#[inline(always)]
fn floor_mat(soil: &[u128], words: usize, c: usize, b: u32) -> u8 {
    u8::from(b > 0 && !soil.is_empty() && has_row(&soil[c * words..(c + 1) * words], b as usize - 1))
}

/// **Scan**: every active column's supported surface, its water over retention, its floor's
/// material, and whether each column takes part this step (it holds supported water or has a
/// face flowing, and is awake or looked at). Only active columns (`on == 1`) write their
/// surface, available depth and material: an inactive sky-open column (`on == 0`) is dry at
/// `sky[c]`, so its scratch lines and `soil` mask words stay untouched unless it takes part
/// (PIPES-SCAN). Returns the deepest active column's depth, cells.
#[allow(clippy::too_many_arguments)]
fn scan(
    exec: &Exec<'_>, selected: Option<&ColumnSet>,
    grid: Grid,
    free: &[f64],
    wet: &[u128],
    soil: &[u128],
    sky: &[u32],
    qx: &[f64],
    qz: &[f64],
    sc: &mut PipeScratch,
    p: &PipeParams,
    sleep: Option<&SleepPass<'_>>,
) -> f64 {
    let (plane, width, words) = (grid.plane(), grid.width, grid.mask_words());
    let eta = F64s::new(&mut sc.eta);
    let avail = F64s::new(&mut sc.avail);
    let top: &[AtomicU32] = AtomicU32::from_mut_slice(&mut sc.top);
    let mat: &[AtomicU8] = AtomicU8::from_mut_slice(&mut sc.mat);
    let on: &[AtomicU8] = AtomicU8::from_mut_slice(&mut sc.on);
    let parts = exec.columns(plane, |cols| {
        let mut deepest = 0.0f64;
        for c in columns(selected, cols) {
            // A **dormant** sleeper (asleep, and the exchange does not look at it) takes no
            // part and no face of it is computed (`DORMANT`): its water is a fixed point of its
            // faces, or shared by its pool (LAKE-SLEEP), so its stack is not even read.
            if sleep.is_some_and(|sp| sp.asleep[c] != 0 && sp.heads[c] == 0) {
                put_u8(&on[c], DORMANT);
                continue;
            }
            let b = sky[c];
            let Some((t, e)) = stack(grid, c, b, &wet[c * words..(c + 1) * words], free) else {
                put_u8(&on[c], 0);
                continue;
            };
            let depth = e - b as f64;
            let (_, w) = east_west(width, c);
            let s = grid.south(c);
            let active = depth > 0.0
                || qx[c] != 0.0
                || qx[w] != 0.0
                || qz[c] != 0.0
                || (s != NONE && qz[s] != 0.0);
            if !active {
                put_u8(&on[c], 0);
                continue;
            }
            let m = floor_mat(soil, words, c, b);
            eta.put(c, e);
            avail.put(c, (depth - p.retain[m as usize]).max(0.0));
            put_u32(&top[c], t);
            put_u8(&mat[c], m);
            put_u8(&on[c], 1);
            if depth > deepest {
                deepest = depth;
            }
        }
        deepest
    });
    parts.into_iter().fold(0.0, f64::max)
}

/// **Faces**: every column's two owned faces' new discharge (unlimited), zero where neither
/// side takes part or either side has no sky run. Returns the fastest face's `|u| + sqrt(g h)`.
#[allow(clippy::too_many_arguments)]
fn faces(
    exec: &Exec<'_>, selected: Option<&ColumnSet>,
    grid: Grid,
    soil: &[u128],
    sky: &[u32],
    qx: &[f64],
    qz: &[f64],
    sc: &mut PipeScratch,
    p: &PipeParams,
    dt: f64,
    stir: bool,
    flow: Option<&mut FlowColumns>,
) -> f64 {
    let (plane, width, words, height) = (grid.plane(), grid.width, grid.mask_words(), grid.height as u32);
    let PipeScratch {
        eta, mat, on, nx, nz, sx, sz, ..
    } = sc;
    let (eta, mat, on): (&[f64], &[u8], &[u8]) = (eta, mat, on);
    let nx = F64s::new(nx);
    let nz = F64s::new(nz);
    let sx: &[AtomicU8] = AtomicU8::from_mut_slice(sx);
    let sz: &[AtomicU8] = AtomicU8::from_mut_slice(sz);
    let eta_of = |c: usize| if on[c] == 1 { eta[c] } else { sky[c] as f64 };
    // A face stirs unless its surfaces (each clamped to the sill, as the face sees them) are
    // within the still head and its flow within the still speed (LAKE-SLEEP).
    let stirs = |a: usize, b: usize, q: f64, h: f64| {
        let zf = sky[a].max(sky[b]) as f64;
        let d = (eta_of(a).max(zf) - eta_of(b).max(zf)).abs();
        let awake = d > p.still_head || q.abs() > p.still_speed * h;
        let k = p.still_wake.max(1.0);
        let asleep = d > k * p.still_head || q.abs() > k * p.still_speed * h;
        u8::from(awake) | (u8::from(asleep) << 1)
    };
    let side = |c: usize| {
        let b = sky[c];
        Side {
            bed: b,
            eta: if on[c] == 1 { eta[c] } else { b as f64 },
            mat: if on[c] == 1 { mat[c] } else { floor_mat(soil, words, c, b) },
        }
    };
    let speed = |q: f64, h: f64| if h > 0.0 { q.abs() / h + math::sqrt(GRAVITY * h) } else { 0.0 };
    let sets = flow.map(|flow| (flow.donors.shared_empty(plane), flow.ends.shared_empty(plane)));
    let parts = exec.columns(plane, |cols| {
        let [mut own, mut east, mut north] = [FlowWord::default(); 3];
        let mut fastest = 0.0f64;
        for c in columns(selected, cols) {
            let (e, w) = east_west(width, c);
            let (mut q, mut st) = (0.0, 0u8);
            if width > 1 && takes_part(on[c], on[e]) && sky[c] < height && sky[e] < height {
                let (qn, h) = face(qx[c], line(qx[c], qx[w], qx[e]), side(c), side(e), dt, p);
                q = qn;
                st = if stir && qn != 0.0 { stirs(c, e, qn, h) } else { 0 };
                fastest = fastest.max(speed(qn, h));
            }
            let east_q = q;
            nx.put(c, q);
            put_u8(&sx[c], st);
            let (mut q, mut st) = (0.0, 0u8);
            // The +z face, to the next row: on a torus the last row's is the seam face to row 0,
            // and its in-line faces (the second-order fit) are read across the seam too, so the
            // seam face is a face like any other.
            let n = grid.north(c);
            if n != NONE {
                if takes_part(on[c], on[n]) && sky[c] < height && sky[n] < height {
                    let s = grid.south(c);
                    let before = if s != NONE { qz[s] } else { qz[c] };
                    let after = if grid.north(n) != NONE { qz[n] } else { qz[c] };
                    let (qn, h) = face(qz[c], line(qz[c], before, after), side(c), side(n), dt, p);
                    q = qn;
                    st = if stir && qn != 0.0 { stirs(c, n, qn, h) } else { 0 };
                    fastest = fastest.max(speed(qn, h));
                }
            }
            nz.put(c, q);
            put_u8(&sz[c], st);
            if let Some(sets) = sets {
                // Only a source of outgoing discharge needs a limiter. Apply also
                // visits receivers and owners whose old discharge must become zero.
                if east_q != 0.0 || q != 0.0 || qx[c] != 0.0 || qz[c] != 0.0 {
                    own.add(sets, c, east_q > 0.0 || q > 0.0);
                }
                if east_q != 0.0 { east.add(sets, e, east_q < 0.0); }
                if q != 0.0 { north.add(sets, n, q < 0.0); }
            }
        }
        if let Some(sets) = sets {
            own.flush(sets);
            east.flush(sets);
            north.flush(sets);
        }
        fastest
    });
    parts.into_iter().fold(0.0, f64::max)
}

/// [`scan`]'s mark for a dormant sleeper: no part, no faces, no stack read.
const DORMANT: u8 = 2;

/// Whether a face between columns marked `a` and `b` by [`scan`] is computed: one side takes
/// part and neither is dormant.
#[inline(always)]
fn takes_part(a: u8, b: u8) -> bool {
    (a == 1 || b == 1) && a != DORMANT && b != DORMANT
}

/// The mean of a face's two in-line neighbours for θ-centring, a neighbour that carries no
/// flow (a wall, a dry face, a face past the last row) standing in as the face itself: the
/// centring damps the scheme's own short waves inside moving water and never drags a face
/// that runs alone (a sill, a lip, a channel's first face) towards rest.
#[inline(always)]
fn line(own: f64, before: f64, after: f64) -> f64 {
    let b = if before != 0.0 { before } else { own };
    let a = if after != 0.0 { after } else { own };
    0.5 * (b + a)
}

/// **Limiter**: per column, the factor its outflows are scaled by so that one step never
/// takes more than its water over retention.
fn limit(exec: &Exec<'_>, selected: Option<&ColumnSet>, grid: Grid, sc: &mut PipeScratch, p: &PipeParams, dt: f64) {
    let (plane, width) = (grid.plane(), grid.width);
    let k = dt / (p.voxel_m * p.voxel_m);
    let PipeScratch {
        avail, nx, nz, lam, ..
    } = sc;
    let (avail, nx, nz): (&[f64], &[f64], &[f64]) = (avail, nx, nz);
    let lam = F64s::new(lam);
    exec.columns(plane, |cols| {
        for c in columns(selected, cols) {
            let (_, w) = east_west(width, c);
            let mut out = 0.0;
            if nx[c] > 0.0 {
                out += nx[c];
            }
            if nx[w] < 0.0 {
                out -= nx[w];
            }
            if grid.north(c) != NONE && nz[c] > 0.0 {
                out += nz[c];
            }
            let s = grid.south(c);
            if s != NONE && nz[s] < 0.0 {
                out -= nz[s];
            }
            let vol = out * k;
            let l = if out > 0.0 && vol > avail[c] { avail[c] / vol } else { 1.0 };
            lam.put(c, l);
        }
    });
}

/// One column's cells and wet words while it is applied.
struct Column<'a, 'f> {
    free: &'a F64s<'f>,
    words: &'a mut [u128],
    delta: isize,
    plane: usize,
    height: usize,
    col: usize,
    /// Mark the exact row of a changed fill so a pool can reuse its lower stack.
    marks: super::Marks<'a>,
}

impl Column<'_, '_> {
    #[inline]
    fn set(&mut self, y: usize, old: f64, new: f64) {
        self.free.store(y * self.plane + self.col, new);
        if self.marks.is_on() && new.to_bits() != old.to_bits() {
            self.marks.mark(self.col, y);
        }
        if (old > 0.0) != (new > 0.0) {
            let word = &mut self.words[y / MASK_ROWS];
            let bit = 1u128 << (y % MASK_ROWS);
            if new > 0.0 {
                *word |= bit;
                self.delta += 1;
            } else {
                *word &= !bit;
                self.delta -= 1;
            }
        }
    }

    /// Add `amount` cells from row `from` upward, filling each cell to full; what does not
    /// fit under the ceiling is returned.
    fn add(&mut self, from: u32, amount: f64) -> f64 {
        let mut left = amount;
        let mut y = from as usize;
        while left > 0.0 && y < self.height {
            let f = self.free.load(y * self.plane + self.col);
            let room = 1.0 - f;
            if room > 0.0 {
                let (t, new) = if left >= room { (room, 1.0) } else { (left, f + left) };
                self.set(y, f, new);
                left -= t;
            }
            y += 1;
        }
        left.max(0.0)
    }

    /// Take `amount` cells from row `from` downward to `bed`.
    fn take(&mut self, from: u32, bed: u32, amount: f64) {
        let mut left = amount;
        let mut y = (from as usize).min(self.height - 1);
        loop {
            let f = self.free.load(y * self.plane + self.col);
            if f > 0.0 {
                let (t, new) = if left >= f { (f, 0.0) } else { (left, f - left) };
                self.set(y, f, new);
                left -= t;
            }
            if left <= 0.0 || y <= bed as usize {
                break;
            }
            y -= 1;
        }
    }
}

/// **Apply**: every column's four faces, each limited by its upstream column's factor, as
/// one net change to its supported stack plus the water arriving over a lip at its sill row;
/// each column keeps its two owned faces' limited discharge.
#[allow(clippy::too_many_arguments)]
fn apply(
    exec: &Exec<'_>, selected: Option<&ColumnSet>,
    grid: Grid,
    free: &mut [f64],
    wet: &mut [u128],
    sky: &[u32],
    qx: &mut [f64],
    qz: &mut [f64],
    sc: &PipeScratch,
    p: &PipeParams,
    dt: f64,
    sleep: Option<&mut SleepPass<'_>>,
    rep: &mut PipeReport,
    jm: super::Marks<'_>,
) -> Vec<usize> {
    let (plane, width, words, height) = (grid.plane(), grid.width, grid.mask_words(), grid.height);
    let k = dt / (p.voxel_m * p.voxel_m);
    let (eta, top, on, lam, nx, nz) = (&sc.eta[..], &sc.top[..], &sc.on[..], &sc.lam[..], &sc.nx[..], &sc.nz[..]);
    let (sx, sz) = (&sc.sx[..], &sc.sz[..]);
    let free = F64s::new(free);
    let qx = F64s::new(qx);
    let qz = F64s::new(qz);
    let marks = sleep.map(|sp| {
        (
            sp.asleep,
            &*AtomicU8::from_mut_slice(&mut *sp.woke),
            &*AtomicU8::from_mut_slice(&mut *sp.gave),
            &*AtomicU8::from_mut_slice(&mut *sp.took),
        )
    });
    let parts = exec.columns_with_one(plane, words, wet, |cols, wet| {
        let mut delta = 0isize;
        let mut moved = 0.0;
        let mut unplaced = Vec::new();
        let mut arrived = Vec::new();
        let start = cols.start;
        for c in columns(selected, cols) {
            let j = c - start;
            let (e, w) = east_west(width, c);
            let mut out = 0.0;
            let mut surf = 0.0;
            let mut lips = [(0u32, 0.0f64); 4];
            let mut nl = 0;
            // Whether water left or reached the column across a stirring face (LAKE-SLEEP):
            // only those mark it for the sleep rule.
            let (mut stir_out, mut stir_in) = (false, false);
            let bit = match &marks {
                Some((asleep, ..)) if asleep[c] != 0 => 2u8,
                _ => 1u8,
            };
            let ec = if on[c] == 1 { eta[c] } else { sky[c] as f64 };
            let inflow = |v: f64, from: usize, lips: &mut [(u32, f64); 4], nl: &mut usize, surf: &mut f64| {
                let zf = sky[c].max(sky[from]);
                if ec >= zf as f64 {
                    *surf += v;
                } else {
                    lips[*nl] = (zf, v);
                    *nl += 1;
                }
            };
            // The +x face, owned.
            let q = nx[c];
            let lim = if q > 0.0 { q * lam[c] } else if q < 0.0 { q * lam[e] } else { 0.0 };
            if qx.load(c) != lim {
                qx.store(c, lim);
            }
            if lim > 0.0 {
                out += lim * k;
                stir_out |= sx[c] & bit != 0;
            } else if lim < 0.0 {
                inflow(-lim * k, e, &mut lips, &mut nl, &mut surf);
                stir_in |= sx[c] & bit != 0;
            }
            // The +z face, owned (a torus's last row owns the seam face).
            let n = grid.north(c);
            if n != NONE {
                let q = nz[c];
                let lim = if q > 0.0 { q * lam[c] } else if q < 0.0 { q * lam[n] } else { 0.0 };
                if qz.load(c) != lim {
                    qz.store(c, lim);
                }
                if lim > 0.0 {
                    out += lim * k;
                    stir_out |= sz[c] & bit != 0;
                } else if lim < 0.0 {
                    inflow(-lim * k, n, &mut lips, &mut nl, &mut surf);
                    stir_in |= sz[c] & bit != 0;
                }
            }
            // The -x face, the western neighbour's: the same product it keeps.
            let q = nx[w];
            let lim = if q > 0.0 { q * lam[w] } else if q < 0.0 { q * lam[c] } else { 0.0 };
            if lim > 0.0 {
                inflow(lim * k, w, &mut lips, &mut nl, &mut surf);
                stir_in |= sx[w] & bit != 0;
            } else if lim < 0.0 {
                out -= lim * k;
                stir_out |= sx[w] & bit != 0;
            }
            // The -z face, the southern neighbour's (across the seam from row 0 on a torus).
            let s = grid.south(c);
            if s != NONE {
                let q = nz[s];
                let lim = if q > 0.0 { q * lam[s] } else if q < 0.0 { q * lam[c] } else { 0.0 };
                if lim > 0.0 {
                    inflow(lim * k, s, &mut lips, &mut nl, &mut surf);
                    stir_in |= sz[s] & bit != 0;
                } else if lim < 0.0 {
                    out -= lim * k;
                    stir_out |= sz[s] & bit != 0;
                }
            }
            if out == 0.0 && surf == 0.0 && nl == 0 {
                continue;
            }
            let was_dry = selected.is_some() && wet[j * words..(j + 1) * words].iter().all(|&m| m == 0);
            let mut col = Column {
                free: &free,
                words: &mut wet[j * words..(j + 1) * words],
                delta: 0,
                plane,
                height,
                col: c,
                marks: jm,
            };
            let net = surf - out;
            let tc = if on[c] == 1 { top[c] } else { sky[c] };
            let mut left = 0.0;
            if net > 0.0 {
                left += col.add(tc, net);
            } else if net < 0.0 {
                col.take(tc, sky[c], -net);
            }
            for &(row, v) in &lips[..nl] {
                left += col.add(row, v);
            }
            if was_dry && col.delta > 0 { arrived.push(c); }
            delta += col.delta;
            moved += out;
            if left > 0.0 {
                unplaced.push((c as u32, left));
            }
            if let Some((asleep, woke, gave, took)) = &marks {
                if stir_out {
                    gave[c].store(1, Relaxed);
                }
                if stir_in {
                    took[c].store(1, Relaxed);
                }
                if asleep[c] != 0 && (stir_out || stir_in) {
                    woke[c].store(1, Relaxed);
                }
            }
        }
        (delta, moved, unplaced, arrived)
    });
    let mut arrivals = Vec::new();
    for (d, m, u, a) in parts {
        arrivals.extend(a);
        rep.wet += d;
        rep.moved += m;
        rep.unplaced.extend(u);
    }
    arrivals
}
