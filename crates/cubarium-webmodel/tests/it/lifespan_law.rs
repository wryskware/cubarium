//! **The model's lifespan survival is the sim's lifespan law** (LIFESPAN-SPREAD,
//! `laws::lifespan_survival` against `draw_lifespan_ticks`). Expectations come from the
//! law's closed form, not from either implementation:
//!
//! - newborn survival in medians: `S(x) = 1 − G(x)`, `G` the Weibull (shape `k`, median 1,
//!   `F(x) = 1 − 2^(−x^k)`) truncated to `[lo, hi]` with each half's probability kept;
//! - an arriving founder: `S_R(t) = ∫_{m+t}^{hi} S / ∫_m^{hi} S` (a steady population's
//!   remaining life at ages ≥ m).
//!
//! Tolerances: the model integrates the founder law on 512 quantile midpoints, so a
//! quadrature slack of 2e-3 (one quantile cell holds 1/512 ≈ 2e-3 of the mass) against the closed form; the
//! sim's draws sit within the KS α ≈ 0.001 bound `1.95/√n` of the model plus that slack.
//! Explicit configs; no shipped default is pinned.

use cubarium_voxel::DT;
use cubarium_voxel_fauna::{LifeConfig, draw_lifespan_ticks};
use cubarium_webmodel::fauna::laws::lifespan_survival;

const MEDIAN_TICKS: f64 = 100_000.0;
const QUAD: f64 = 2e-3;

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

fn weibull(k: f64, x: f64) -> f64 {
    1.0 - 2f64.powf(-x.powf(k))
}

/// Newborn survival from the law's statement (`lo ≤ 1 ≤ hi`).
fn newborn_s(k: f64, lo: f64, hi: f64, x: f64) -> f64 {
    if x < lo {
        return 1.0;
    }
    if x >= hi {
        return 0.0;
    }
    let (flo, fhi) = (weibull(k, lo), weibull(k, hi));
    if x < 1.0 {
        1.0 - 0.5 * (weibull(k, x) - flo) / (0.5 - flo)
    } else {
        0.5 - 0.5 * (weibull(k, x) - 0.5) / (fhi - 0.5)
    }
}

/// `∫_a^{hi} S`, trapezoid on 4,000 steps (S is continuous with three kinks: error ~1e-7).
fn tail(k: f64, lo: f64, hi: f64, a: f64) -> f64 {
    if a >= hi {
        return 0.0;
    }
    let n = 4_000;
    let h = (hi - a) / n as f64;
    (0..n)
        .map(|i| {
            let x = a + i as f64 * h;
            0.5 * (newborn_s(k, lo, hi, x) + newborn_s(k, lo, hi, x + h)) * h
        })
        .sum()
}

fn founder_s(k: f64, lo: f64, hi: f64, m: f64, t: f64) -> f64 {
    tail(k, lo, hi, m + t) / tail(k, lo, hi, m)
}

/// Explicit configs: tight (k 6, [0.5, 1.4], m 0.1), wide and hard-cut below the median
/// (k 2, [0.9, 3], m 0.5), and `m` above `lo` (k 6, [0.5, 1.4], m 0.7).
const CONFIGS: [(f64, f64, f64, f64); 3] = [(6.0, 0.5, 1.4, 0.1), (2.0, 0.9, 3.0, 0.5), (6.0, 0.5, 1.4, 0.7)];

/// The model's survival is the closed-form law, newborn and arriving, on a fine age grid;
/// survival starts at 1, never rises, stays in [0, 1], and is 0 from `hi` (newborn) and
/// `hi − m` (arriving). Rejects a model that keeps the old uniform law, drops the length
/// bias or the half-preserving truncation, or mixes up the median scale.
#[test]
fn the_models_survival_is_the_closed_form_law() {
    for (k, lo, hi, m) in CONFIGS {
        let l = life(k, lo, hi, m);
        for arriving in [false, true] {
            let end = if arriving { hi - m } else { hi };
            let mut prev = f64::INFINITY;
            for i in 0..=600 {
                let x = 1.2 * hi * i as f64 / 600.0;
                let got = lifespan_survival(&l, median_s(), x * median_s(), arriving);
                assert!(got.is_finite() && (0.0..=1.0).contains(&got), "k {k} m {m} arriving {arriving} x {x}: {got}");
                assert!(got <= prev + 1e-12, "k {k} m {m} arriving {arriving}: survival rose at x {x}: {prev} -> {got}");
                prev = got;
                if x >= end {
                    assert!(got <= 1e-12, "k {k} m {m} arriving {arriving}: alive past the end at x {x}: {got}");
                }
                let want = if arriving { founder_s(k, lo, hi, m, x) } else { newborn_s(k, lo, hi, x) };
                let tol = if arriving { QUAD } else { 1e-9 };
                assert!((got - want).abs() <= tol, "k {k} [{lo}, {hi}] m {m} arriving {arriving} x {x}: model {got} law {want}");
            }
            assert!((lifespan_survival(&l, median_s(), 0.0, arriving) - 1.0).abs() < 1e-12, "everyone alive at 0");
        }
        // The median is the median: half of newborns outlive it.
        assert!((lifespan_survival(&l, median_s(), median_s(), false) - 0.5).abs() < 1e-9);
    }
}

/// The sim's draws follow the model's survival curve: the empirical survival of 20,000
/// draws, newborn and arriving, stays within the KS bound of the model at every age on a
/// fine grid. Includes the edge configs: a near-constant shape, bounds both 1, and max
/// below the median (both sides clamp it to the median).
#[test]
fn the_sims_draws_follow_the_models_survival() {
    let n = 20_000u64;
    let bound = 1.95 / (n as f64).sqrt() + QUAD;
    let edges = [(1e6, 0.5, 1.4, 0.2), (6.0, 1.0, 1.0, 0.2), (4.0, 0.5, 0.8, 0.2)];
    for (k, lo, hi, m) in CONFIGS.into_iter().chain(edges) {
        let l = life(k, lo, hi, m);
        for arriving in [false, true] {
            let mut d: Vec<f64> = (0..n)
                .map(|id| draw_lifespan_ticks(&l, median_s(), id, 0x5EED, arriving) as f64 / MEDIAN_TICKS)
                .collect();
            d.sort_by(f64::total_cmp);
            let mut worst = (0.0, 0.0);
            for i in 0..=400 {
                let x = 1.1 * hi.max(1.0) * i as f64 / 400.0;
                // Share with a lifespan strictly longer than x (survival is P(L > x)).
                let alive = (d.len() - d.partition_point(|&v| v <= x)) as f64 / n as f64;
                let model = lifespan_survival(&l, median_s(), x * median_s(), arriving);
                if (alive - model).abs() > worst.0 {
                    worst = ((alive - model).abs(), x);
                }
            }
            assert!(worst.0 < bound, "k {k} [{lo}, {hi}] m {m} arriving {arriving}: sim and model differ by {} at x {} (bound {bound})", worst.0, worst.1);
        }
    }
}
