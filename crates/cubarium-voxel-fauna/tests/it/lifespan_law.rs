//! **The lifespan law, tested against its closed forms** (LIFESPAN-SPREAD, Wrysk 2026-10-22:
//! "lifespan shouldnt be identical for every individual.. there should be some natural
//! variance"). Independent of the implementation: every expectation comes from the stated
//! law, not from the code's algorithm.
//!
//! - A newborn's lifespan, in medians, is a Weibull of shape `k` and median 1 (CDF
//!   `F(x) = 1 − 2^(−x^k)`), truncated to `[lo, hi]` with each half's probability kept: its
//!   CDF is `½ (F(x) − F(lo)) / (½ − F(lo))` on `[lo, 1]` and
//!   `½ + ½ (F(x) − ½) / (F(hi) − ½)` on `[1, hi]`.
//! - An arriving founder is a body of a steady population at least `m` old: its remaining
//!   life `R` has `P(R > r) = ∫_{m+r}^{hi} S(x) dx / ∫_m^{hi} S(x) dx`, `S` the newborn
//!   survival (the stationary residual-life law restricted to age ≥ m).
//!
//! Sampling: draws over consecutive ids are treated as independent. Kolmogorov–Smirnov
//! bound `1.95 / √n` is the α ≈ 0.001 critical value; the share-below-median bound is
//! 4 binomial standard deviations. The sample set is fixed (deterministic in id and salt),
//! so a pass is a pass every run. Configs are explicit; no shipped default is pinned.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_fauna::{
    Command, Fauna, FaunaConfig, Founder, LifeConfig, StartingStores, draw_lifespan_ticks,
};

/// The median in ticks: fine enough that tick rounding (1e-5 medians) is far below every
/// tolerance here.
const MEDIAN_TICKS: f64 = 100_000.0;
const N: u64 = 20_000;

fn median_s() -> f64 {
    MEDIAN_TICKS * DT
}

fn life(k: f64, lo: f64, hi: f64, m: f64) -> LifeConfig {
    LifeConfig {
        lifespan_shape: k,
        lifespan_draw_min: lo,
        lifespan_draw_max: hi,
        arriving_age_min: m,
        ..LifeConfig::default()
    }
}

/// `n` draws, in medians, sorted.
fn draws(life: &LifeConfig, arriving: bool, salt: u64, n: u64) -> Vec<f64> {
    let mut d: Vec<f64> = (0..n)
        .map(|id| draw_lifespan_ticks(life, median_s(), id, salt, arriving) as f64 / MEDIAN_TICKS)
        .collect();
    d.sort_by(f64::total_cmp);
    d
}

fn weibull(k: f64, x: f64) -> f64 {
    1.0 - 2f64.powf(-x.powf(k))
}

/// The newborn CDF in medians, from the law's statement (bounds taken as given, `lo ≤ 1 ≤ hi`).
fn newborn_cdf(k: f64, lo: f64, hi: f64, x: f64) -> f64 {
    if x < lo {
        return 0.0;
    }
    if x >= hi {
        return 1.0;
    }
    let (flo, fhi) = (weibull(k, lo), weibull(k, hi));
    if x < 1.0 {
        0.5 * (weibull(k, x) - flo) / (0.5 - flo)
    } else {
        0.5 + 0.5 * (weibull(k, x) - 0.5) / (fhi - 0.5)
    }
}

/// The arriving founder's remaining-life CDF: `1 − ∫_{m+r}^{hi} S / ∫_m^{hi} S`, by the
/// trapezoid rule on a fine grid (S is continuous and bounded; 200,000 steps put the
/// quadrature error near 1e-9, far below the KS bound).
struct Residual {
    step: f64,
    tail: Vec<f64>, // tail[i] = ∫_{i·step}^{hi} S
    m: f64,
}

impl Residual {
    fn new(k: f64, lo: f64, hi: f64, m: f64) -> Residual {
        let steps = 200_000usize;
        let step = hi / steps as f64;
        let s = |x: f64| 1.0 - newborn_cdf(k, lo, hi, x);
        let mut tail = vec![0.0; steps + 1];
        for i in (0..steps).rev() {
            let (a, b) = (i as f64 * step, (i + 1) as f64 * step);
            tail[i] = tail[i + 1] + 0.5 * (s(a) + s(b)) * step;
        }
        Residual { step, tail, m }
    }
    fn tail_at(&self, x: f64) -> f64 {
        let f = (x / self.step).clamp(0.0, (self.tail.len() - 1) as f64);
        let i = (f.floor() as usize).min(self.tail.len() - 2);
        let w = f - i as f64;
        self.tail[i] * (1.0 - w) + self.tail[i + 1] * w
    }
    fn cdf(&self, r: f64) -> f64 {
        if r < 0.0 {
            return 0.0;
        }
        1.0 - self.tail_at(self.m + r) / self.tail_at(self.m)
    }
}

/// The two-sided KS distance of sorted samples from a continuous CDF.
fn ks(sorted: &[f64], cdf: impl Fn(f64) -> f64) -> f64 {
    let n = sorted.len() as f64;
    sorted
        .iter()
        .enumerate()
        .map(|(i, &x)| {
            let c = cdf(x);
            (c - i as f64 / n).abs().max(((i + 1) as f64 / n - c).abs())
        })
        .fold(0.0, f64::max)
}

fn ks_bound(n: u64) -> f64 {
    1.95 / (n as f64).sqrt()
}

/// One tick, in medians: the rounding slack on a hard bound.
const TICK: f64 = 1.0 / MEDIAN_TICKS;

/// **The newborn law.** Three explicit configs: a tight senescence shape (k 6, [0.5, 1.4]);
/// a wide shape cut hard below the median (k 2, [0.9, 3]: 43 % of the Weibull lies under
/// 0.9, so a draw that renormalised the whole truncated range, or that clamped instead of
/// truncating, would put its median near 1.35 or pile 43 % of draws on the lower bound);
/// and min 0 (k 3, [0, 2]). Rejects: a lost median, a lost truncation or a clamped one,
/// the wrong Weibull shape or scale, and draws outside the bounds.
#[test]
fn newborn_lifespans_follow_the_half_preserving_truncated_weibull() {
    for (k, lo, hi) in [(6.0, 0.5, 1.4), (2.0, 0.9, 3.0), (3.0, 0.0, 2.0)] {
        let l = life(k, lo, hi, 0.1);
        let d = draws(&l, false, 17, N);
        let (first, last) = (d[0], d[d.len() - 1]);
        assert!(first >= lo - TICK && last <= hi + TICK, "k {k} [{lo}, {hi}]: draws span [{first}, {last}]");
        assert!(first > 0.0, "k {k}: a lifespan is at least a tick");
        let below = d.iter().filter(|&&x| x < 1.0 - TICK).count() as f64 / N as f64;
        let sigma = (0.25 / N as f64).sqrt();
        assert!((below - 0.5).abs() < 4.0 * sigma, "k {k} [{lo}, {hi}]: share under the median {below}");
        let dks = ks(&d, |x| newborn_cdf(k, lo, hi, x));
        assert!(dks < ks_bound(N), "k {k} [{lo}, {hi}]: KS {dks} against the closed form (bound {})", ks_bound(N));
    }
}

/// **A senescence shape**: with the truncation out of the way ([0, 10]) the early tail is
/// longer than the late one, at k 6, as the law's Weibull is for k above ~3.6. Rejects a
/// symmetric or right-skewed spread.
#[test]
fn the_early_tail_is_longer_than_the_late_one() {
    let d = draws(&life(6.0, 0.0, 10.0, 0.1), false, 5, N);
    let q = |p: f64| d[(p * N as f64) as usize];
    assert!(1.0 - q(0.05) > q(0.95) - 1.0, "5 % at {} vs 95 % at {}", q(0.05), q(0.95));
    assert!(1.0 - q(0.01) > q(0.99) - 1.0, "1 % at {} vs 99 % at {}", q(0.01), q(0.99));
}

/// **An arriving founder** has a steady population's remaining life: from about nothing to
/// at most `hi − m`, distributed as the stationary residual of the newborn law at ages ≥ m.
/// Configs: tight (k 6, m 0.1); wide (k 2, [0.9, 3], m 0.5), where the length bias moves the
/// mean remaining life by about a quarter, so a draw without it fails the KS bound; and
/// `m` above `lo` (k 6, [0.5, 1.4], m 0.7), where lives shorter than `m` must never be picked.
#[test]
fn arriving_founders_remaining_life_follows_the_steady_population_residual() {
    for (k, lo, hi, m) in [(6.0, 0.5, 1.4, 0.1), (2.0, 0.9, 3.0, 0.5), (6.0, 0.5, 1.4, 0.7)] {
        let l = life(k, lo, hi, m);
        let r = draws(&l, true, 23, N);
        let last = r[r.len() - 1];
        assert!(r[0] > 0.0, "at least a tick");
        assert!(last <= hi - m + TICK, "k {k} m {m}: remaining {last} > max − m {}", hi - m);
        let law = Residual::new(k, lo, hi, m);
        let dks = ks(&r, |x| law.cdf(x));
        assert!(dks < ks_bound(N), "k {k} [{lo}, {hi}] m {m}: KS {dks} against the residual law (bound {})", ks_bound(N));
        // Old-age deaths from minute 0: the residual's density at 0 is 1 / E[(L − m)⁺] > 0,
        // so a few founders are within 2 % of a median of their end.
        let soon = r.iter().filter(|&&x| x < 0.02).count() as f64 / N as f64;
        let want = law.cdf(0.02);
        assert!(want > 0.005 && (soon - want).abs() < 4.0 * (want / N as f64).sqrt() + TICK, "k {k} m {m}: {soon} gone by 0.02 vs {want}");
    }
}

/// **Edge configs.**
/// - A very large shape is a near-constant lifespan; a founder's remaining life is then
///   uniform on `[0, 1 − m]` (L ≡ 1, age uniform on [m, 1]).
/// - Bounds both 1: every newborn lives exactly the median; founders as above.
/// - Max below the median (a config error): the documented clamp makes it 1, so no newborn
///   outlives the median, the upper half sits on it, and the lower half keeps its law.
/// - A median that is zero, negative or not finite: no lifespan (0), newborn or arriving.
/// - A shape that is zero, negative or not finite: the median.
#[test]
fn edge_configs_behave_as_their_limits() {
    let m = 0.2;
    let uniform = |x: f64| (x / (1.0 - m)).clamp(0.0, 1.0);
    for l in [life(1e6, 0.5, 1.4, m), life(6.0, 1.0, 1.0, m)] {
        let d = draws(&l, false, 3, 2000);
        assert!(d.iter().all(|&x| (x - 1.0).abs() < 1e-3), "k {} [{}, {}]: newborns {}..{}", l.lifespan_shape, l.lifespan_draw_min, l.lifespan_draw_max, d[0], d[d.len() - 1]);
        let r = draws(&l, true, 3, N);
        let dks = ks(&r, uniform);
        assert!(dks < ks_bound(N), "k {} [{}, {}]: founders KS {dks} against uniform [0, 1 − m]", l.lifespan_shape, l.lifespan_draw_min, l.lifespan_draw_max);
    }
    let exact = life(6.0, 1.0, 1.0, m);
    assert!((0..200).all(|id| draw_lifespan_ticks(&exact, median_s(), id, 1, false) == MEDIAN_TICKS as u64));

    let capped = life(4.0, 0.5, 0.8, m);
    let d = draws(&capped, false, 9, N);
    assert!(d[d.len() - 1] <= 1.0 + TICK, "max below the median: nobody outlives it ({})", d[d.len() - 1]);
    let at = d.iter().filter(|&&x| (x - 1.0).abs() <= TICK).count() as f64 / N as f64;
    assert!((at - 0.5).abs() < 4.0 * (0.25 / N as f64).sqrt(), "the upper half sits on the median: {at}");
    let lower: Vec<f64> = d.iter().copied().filter(|&x| x < 1.0 - TICK).collect();
    let dks = ks(&lower, |x| 2.0 * newborn_cdf(4.0, 0.5, 1.4, x));
    assert!(dks < ks_bound(lower.len() as u64), "the lower half keeps its law: KS {dks}");

    for median in [0.0, -5.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for arriving in [false, true] {
            assert_eq!(draw_lifespan_ticks(&life(6.0, 0.5, 1.4, m), median, 4, 4, arriving), 0, "median {median} arriving {arriving}");
        }
    }
    for k in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        let t = draw_lifespan_ticks(&life(k, 0.5, 1.4, m), median_s(), 11, 2, false);
        assert_eq!(t, MEDIAN_TICKS as u64, "shape {k}: the median");
    }
}

/// **Determinism**: a draw is a function of `(id, salt)` alone, newborn or arriving; a
/// different id or salt draws differently (no shared stream, no hidden state).
#[test]
fn draws_are_a_function_of_id_and_salt() {
    let l = life(6.0, 0.5, 1.4, 0.1);
    for arriving in [false, true] {
        let a: Vec<u64> = (0..64).map(|id| draw_lifespan_ticks(&l, median_s(), id, 41, arriving)).collect();
        // Interleave other draws: no state carries between calls.
        let _ = draws(&l, !arriving, 7, 100);
        let b: Vec<u64> = (0..64).rev().map(|id| draw_lifespan_ticks(&l, median_s(), id, 41, arriving)).collect();
        assert!(a.iter().eq(b.iter().rev()), "arriving {arriving}: same (id, salt), same draw");
        let other_salt = (0..64).filter(|&id| draw_lifespan_ticks(&l, median_s(), id, 42, arriving) != a[id as usize]).count();
        assert!(other_salt > 60, "arriving {arriving}: a new salt redraws ({other_salt} of 64 differ)");
    }
}

fn plain(width: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 10,
        depth: 1,
        voxel_m: 1.0,
        seed: 5,
        ..VoxelConfig::default()
    });
    for x in 0..width as i64 {
        for y in 1..=2 {
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w
}

/// **The founding call site**: an introduced adult (above its birth body) draws the
/// founder residual, an introduced youngster (under its birth body) a newborn's whole life.
/// With [0.5, 1.4] and m 0.1, a residual is under half a median about 60 % of the time and a
/// newborn never is, so 20 of each separate the two cleanly (a wrong branch fails with
/// probability above 1 − 1e-7).
#[test]
fn introduced_youngsters_draw_a_whole_life_and_adults_a_residual() {
    let mut c = FaunaConfig::placeholder();
    c.life = life(6.0, 0.5, 1.4, 0.1);
    let f = Founder::Browser;
    c.founders[f.index()].core.lifespan_median_s = median_s();
    let core = c.founder(f).core;
    assert!(core.body_min < core.birth_body && core.birth_body <= core.body_max, "the founder has a youth");
    let young = StartingStores { body: 0.5 * (core.body_min + core.birth_body) / core.body_max, reserve: 0.5 };
    let adult = StartingStores { body: 0.5 * (core.birth_body + core.body_max) / core.body_max, reserve: 0.5 };
    let world = plain(44);
    let mut fauna = Fauna::new(c);
    let mut spans = |stores: StartingStores, xs: std::ops::Range<i64>| -> Vec<f64> {
        xs.map(|x| {
            let id = fauna.view().ledger.births;
            assert!(fauna.apply(&world, Command::IntroduceFounder { x, z: 0, founder: f, stores, heading_rad: 0.0 }), "placed at {x}");
            fauna.view().animal(id).expect("placed").lifespan_ticks as f64 / MEDIAN_TICKS
        })
        .collect()
    };
    let adults = spans(adult, 1..21);
    let youngs = spans(young, 22..42);
    assert!(youngs.iter().all(|&t| (0.5 - TICK..=1.4 + TICK).contains(&t)), "youngsters draw a newborn's life: {youngs:?}");
    assert!(adults.iter().all(|&t| t <= 1.3 + TICK), "adults' remaining life ≤ max − m: {adults:?}");
    assert!(adults.iter().filter(|&&t| t < 0.5).count() >= 4, "adults arrive part-way through: {adults:?}");
}
