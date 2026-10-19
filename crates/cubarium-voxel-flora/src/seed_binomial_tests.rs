//! SEED-BINOMIAL-TESTS: independent tests for per-cohort binomial seed attrition.
//!
//! Oracles are the binomial law itself (exact moments, the exact PMF summed from
//! logarithms here) and hand-worked bookkeeping for `age_bank`, never sampler output.
//! Every stream is keyed with a fixed key, so each run is deterministic; tolerances are
//! still sized (z = 5, chi-square at p ~ 3e-7) so that a re-keyed run would not flake.

use super::{age_bank, binomial_stirling, package_of, sample_binomial, seeds_in};
use crate::step::Rng;
use crate::{FloraConfig, FloraLedger, Ground, SeedCohort, Site, Species};
use cubarium_voxel::{Config as VoxelConfig, DT, TICK_HZ, World};

/// The test's own stream domain, apart from every production domain.
const DOMAIN_TEST: u64 = 0xB1_0E_57;
const Z: f64 = 5.0;

fn draws(key: u64, n: u64, p: f64, count: usize) -> Vec<u64> {
    let mut rng = Rng::keyed(DOMAIN_TEST, key, n, p.to_bits());
    (0..count).map(|_| sample_binomial(&mut rng, n, p)).collect()
}

/// Exact Binomial(n, p) PMF from summed log-factorials: independent of the sampler.
fn exact_pmf(n: u64, p: f64) -> Vec<f64> {
    let n = n as usize;
    let mut ln_fact = vec![0.0f64; n + 1];
    for i in 1..=n {
        ln_fact[i] = ln_fact[i - 1] + (i as f64).ln();
    }
    let (lp, lq) = (p.ln(), (1.0 - p).ln());
    (0..=n)
        .map(|k| {
            (ln_fact[n] - ln_fact[k] - ln_fact[n - k] + k as f64 * lp + (n - k) as f64 * lq).exp()
        })
        .collect()
}

/// Upper chi-square quantile by Wilson–Hilferty at standard-normal `z`.
fn chi2_critical(df: f64, z: f64) -> f64 {
    let a = 2.0 / (9.0 * df);
    df * (1.0 - a + z * a.sqrt()).powi(3)
}

/// Sample mean and unbiased variance lie within `Z` standard errors of the exact
/// binomial moments. The variance's standard error uses the exact fourth central moment
/// `npq(1 + 3(n − 2)pq)`.
fn assert_moments(n: u64, p: f64, count: usize, key: u64) {
    let xs = draws(key, n, p, count);
    let k = count as f64;
    let nf = n as f64;
    let q = 1.0 - p;
    let mu = nf * p;
    let var = nf * p * q;
    let mu4 = var * (1.0 + 3.0 * (nf - 2.0) * p * q);
    let mean = xs.iter().map(|&x| x as f64).sum::<f64>() / k;
    let s2 = xs.iter().map(|&x| (x as f64 - mean).powi(2)).sum::<f64>() / (k - 1.0);
    let se_mean = (var / k).sqrt();
    let se_var = ((mu4 - var * var * (k - 3.0) / (k - 1.0)) / k).sqrt();
    assert!(
        (mean - mu).abs() <= Z * se_mean,
        "Binomial({n}, {p}): mean {mean} vs {mu} (se {se_mean})"
    );
    assert!(
        (s2 - var).abs() <= Z * se_var,
        "Binomial({n}, {p}): variance {s2} vs {var} (se {se_var})"
    );
    assert!(xs.iter().all(|&x| x <= n));
}

/// Pearson chi-square of `count` samples against the exact PMF, bins pooled from the left
/// until each expects at least 10 (the remainder joins the last bin).
fn assert_matches_pmf(n: u64, p: f64, count: usize, key: u64) {
    let xs = draws(key, n, p, count);
    let pmf = exact_pmf(n, p);
    let mut observed = vec![0u64; n as usize + 1];
    for &x in &xs {
        observed[x as usize] += 1;
    }
    let k = count as f64;
    let mut bins: Vec<(f64, f64)> = Vec::new();
    let (mut e, mut o) = (0.0, 0.0);
    for (i, &pi) in pmf.iter().enumerate() {
        e += pi * k;
        o += observed[i] as f64;
        if e >= 10.0 {
            bins.push((e, o));
            e = 0.0;
            o = 0.0;
        }
    }
    if let Some(last) = bins.last_mut() {
        last.0 += e;
        last.1 += o;
    }
    let chi2: f64 = bins.iter().map(|&(e, o)| (o - e).powi(2) / e).sum();
    let df = (bins.len() - 1) as f64;
    let crit = chi2_critical(df, Z);
    assert!(
        chi2 <= crit,
        "Binomial({n}, {p}): chi-square {chi2:.1} over {df} df exceeds {crit:.1}"
    );
}

/// Draws taken from a splitmix64 stream: each `next_u64` adds the golden gamma to the
/// state, so the count is the state's advance times gamma's inverse mod 2^64.
fn draws_taken(before: u64, after: u64) -> u64 {
    const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut inv = GAMMA; // odd: correct to 3 bits; Newton doubles that each step.
    for _ in 0..6 {
        inv = inv.wrapping_mul(2u64.wrapping_sub(GAMMA.wrapping_mul(inv)));
    }
    after.wrapping_sub(before).wrapping_mul(inv)
}

// ------------------------------------------------------------------- the sampler

/// Endpoints: nothing from an empty cohort or a zero/negative/NaN chance, everything at
/// a chance of one or more, and a single seed dies with frequency q.
#[test]
fn binomial_endpoints_and_single_seed_frequency() {
    let mut rng = Rng::keyed(DOMAIN_TEST, 1, 0, 0);
    for p in [0.0, 0.3, 1.0] {
        assert_eq!(sample_binomial(&mut rng, 0, p), 0, "n = 0 at p = {p}");
    }
    for n in [1, 2, 60, 1_000_000_000, u64::MAX] {
        for p in [0.0, -0.0, -1.0, f64::NAN] {
            assert_eq!(sample_binomial(&mut rng, n, p), 0, "n = {n}, p = {p}");
        }
        for p in [1.0, 1.5, f64::INFINITY] {
            assert_eq!(sample_binomial(&mut rng, n, p), n, "n = {n}, p = {p}");
        }
    }
    // n = 1 is Bernoulli(q). 40 000 draws: se = sqrt(q(1-q)/40000) ~ 0.0023.
    for q in [0.03, 0.3, 0.8] {
        let xs = draws(2, 1, q, 40_000);
        assert!(xs.iter().all(|&x| x <= 1));
        let freq = xs.iter().sum::<u64>() as f64 / 40_000.0;
        let se = (q * (1.0 - q) / 40_000.0).sqrt();
        assert!((freq - q).abs() <= Z * se, "n = 1, q = {q}: frequency {freq}");
    }
}

/// The law, by regime: mean and variance within 5 standard errors (20 000 samples each)
/// for the waiting-time inversion (n·q < 10), BTPE (n·q >= 10, including a mean exactly
/// at 10), the complement for q > 1/2 (into either regime), and cohorts of 10^9.
#[test]
fn binomial_moments_match_in_every_regime() {
    // A mean of exactly ten goes to BTPE: check the boundary is the one claimed.
    assert_eq!(100.0 * 0.1, 10.0);
    let cases: &[(u64, f64)] = &[
        // inversion
        (1000, 0.003),
        (25, 0.2),
        (1_000_000_000, 1e-9),
        // BTPE, at and above the threshold
        (100, 0.1),
        (60, 0.3),
        (500, 0.45),
        (1000, 0.5),
        // complement: 40 · 0.1 = 4 (inversion); 60 · 0.3 and 1000 · 0.03 >= 10 (BTPE)
        (40, 0.9),
        (60, 0.7),
        (1000, 0.97),
        // huge cohorts
        (1_000_000_000, 1e-7),
        (1_000_000_000, 1e-3),
        (1_000_000_000, 0.6),
    ];
    for (i, &(n, p)) in cases.iter().enumerate() {
        assert_moments(n, p, 20_000, 10 + i as u64);
    }
}

/// The whole distribution, not only its moments: a chi-square against the exact PMF
/// (100 000 samples each) for the inversion (60, 0.1), BTPE's explicit-ratio acceptance
/// (60, 0.3), the complement into each regime (20, 0.8) and (60, 0.7), and BTPE's
/// squeeze/Stirling acceptance (1000, 0.3; sd 14.5, so candidates beyond 20 of the mode
/// take that path). A wrong acceptance step shifts mass between values with the same
/// mean, which moments alone can miss.
#[test]
fn binomial_distribution_matches_exact_pmf() {
    for (i, &(n, p)) in [(60, 0.1), (60, 0.3), (20, 0.8), (60, 0.7), (1000, 0.3)]
        .iter()
        .enumerate()
    {
        assert_matches_pmf(n, p, 100_000, 100 + i as u64);
    }
}

/// BTPE's Stirling correction is ln Γ(x) − [(x − ½) ln x − x + ½ ln 2π]; checked against
/// log-factorials summed here, so a wrong constant (13860 / 166320 = 1/12) is caught.
#[test]
fn btpe_stirling_correction_matches_log_factorials() {
    let half_ln_2pi = 0.5 * (2.0 * std::f64::consts::PI).ln();
    for k in [10u64, 30, 100, 400] {
        let ln_fact: f64 = (2..=k).map(|i| (i as f64).ln()).sum();
        let x = k as f64 + 1.0;
        let exact = ln_fact - ((x - 0.5) * x.ln() - x + half_ln_2pi);
        let got = binomial_stirling(x);
        assert!(
            (got - exact).abs() < 1e-10,
            "corr({x}) = {got}, log-factorials give {exact}"
        );
    }
}

/// Never more dead than seeds, never a panic, across both regimes, both sides of 1/2,
/// subnormal and near-one chances, and cohorts up to u64::MAX; and the same keyed
/// stream gives the same counts.
#[test]
fn binomial_stays_in_range_and_is_deterministic() {
    let ns = [2u64, 3, 7, 20, 21, 1000, 1 << 40, 1 << 62, u64::MAX];
    let ps = [
        f64::MIN_POSITIVE,
        1e-300,
        1e-12,
        0.01,
        0.0999,
        0.1,
        0.3,
        0.499_999,
        0.5,
        0.500_001,
        0.9,
        1.0 - 1e-12,
    ];
    let run = |seed: u64| {
        let mut rng = Rng::keyed(DOMAIN_TEST, 3, seed, 0);
        let mut out = Vec::new();
        for &n in &ns {
            for &p in &ps {
                for _ in 0..20 {
                    let x = sample_binomial(&mut rng, n, p);
                    assert!(x <= n, "Binomial({n}, {p}) gave {x}");
                    out.push(x);
                }
            }
        }
        out
    };
    let a = run(7);
    assert_eq!(a, run(7), "the same keyed stream gave different counts");
    assert_ne!(a, run(8), "a different key gave the same counts");
}

/// Cost does not grow with the cohort: at the same mean, a cohort of 10^9 takes about
/// as many uniform draws per sample as one of 10^3 (a per-seed loop would take 10^9).
/// Inversion expects mean + 1 draws (4 here); BTPE about 2–3; the bound is generous.
#[test]
fn binomial_draw_count_is_bounded_independent_of_cohort_size() {
    let avg_draws = |n: u64, p: f64| {
        let mut rng = Rng::keyed(DOMAIN_TEST, 4, n, p.to_bits());
        let before = rng.state();
        for _ in 0..2000 {
            sample_binomial(&mut rng, n, p);
        }
        draws_taken(before, rng.state()) as f64 / 2000.0
    };
    for (small, big) in [((1000, 3e-3), (1_000_000_000, 3e-9)), ((1000, 0.1), (1_000_000_000, 1e-7))] {
        let a = avg_draws(small.0, small.1);
        let b = avg_draws(big.0, big.1);
        assert!(a <= 8.0 && b <= 8.0, "draws per sample {a} (n = 10^3), {b} (n = 10^9)");
        assert!(b <= 1.5 * a + 0.5, "n = 10^9 costs {b} draws vs {a} at n = 10^3");
    }
    for p in [1e-3, 0.6] {
        let b = avg_draws(1_000_000_000, p);
        assert!(b <= 8.0, "Binomial(10^9, {p}) took {b} draws per sample");
    }
}

// ------------------------------------------------------------------- age_bank

const SITE: Site = Site { x: 1, y: 2, z: 0 };

fn tiny_world() -> World {
    World::empty(VoxelConfig {
        width: 3,
        height: 4,
        depth: 1,
        voxel_m: 1.0,
        seed: 5,
        rain_m_per_s: 0.0,
        ..VoxelConfig::default()
    })
}

/// A config whose bloomcrown has the test's own rates: attrition `rate` per second, a
/// maximum age of `max_age_s`, energy density 3 and a litter cap `cap`.
fn config(rate: f64, max_age_s: f64, cap: f64) -> FloraConfig {
    let mut c = FloraConfig::default();
    c.bloomcrown.seed_attrition_per_s = rate;
    c.bloomcrown.seed_max_age_s = max_age_s;
    c.bloomcrown.energy_density = 3.0;
    c.litter_energy_cap = cap;
    c
}

/// `seeds` packages of bloomcrown in a bin opened at `start`,
/// carrying mineral at 0.07 of its organic matter.
fn cohort(config: &FloraConfig, seeds: f64, start: u64) -> SeedCohort {
    let organic = seeds * package_of(&config.bloomcrown);
    SeedCohort {
        species: Species::Bloomcrown,
        organic,
        mineral: 0.07 * organic,
        bin_start_tick: start,
    }
}

fn ground_with(cohorts: Vec<SeedCohort>) -> Ground {
    let mut g = Ground::new(SITE, 0.0);
    g.seeds = cohorts;
    g
}

/// One `age_bank` at `tick` with check period `period`, returning the ledger.
fn age(config: &FloraConfig, world: &World, g: &mut Ground, seed: u64, tick: u64, period: u64) -> FloraLedger {
    let mut ledger = FloraLedger::default();
    age_bank(config, &world.view(), seed, tick, period, g, &mut ledger);
    ledger
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0)
}

/// Organic, mineral and energy are conserved across bank + litter + heat, and the ledger's
/// dead count is the drop in whole seeds.
fn assert_books(config: &FloraConfig, before: &Ground, after: &Ground, ledger: &FloraLedger) {
    let e_v = config.bloomcrown.energy_density;
    let package = package_of(&config.bloomcrown);
    let bank = |g: &Ground| -> (f64, f64, u64) {
        g.seeds.iter().fold((0.0, 0.0, 0), |(o, m, n), c| {
            (o + c.organic, m + c.mineral, n + seeds_in(c, package))
        })
    };
    let (o0, m0, n0) = bank(before);
    let (o1, m1, n1) = bank(after);
    assert!(close(o0 + before.litter, o1 + after.litter), "organic not conserved");
    assert!(close(m0 + before.litter_mineral, m1 + after.litter_mineral), "mineral not conserved");
    assert!(
        close(
            e_v * o0 + before.litter_energy,
            e_v * o1 + after.litter_energy + ledger.heat_out
        ),
        "energy not conserved"
    );
    assert_eq!(ledger.seeds_died[Species::Bloomcrown.index()], n0 - n1, "seeds_died is not the drop in seeds");
    assert!(after.litter_energy <= config.litter_energy_cap * after.litter * (1.0 + 1e-12));
}

/// A partial loss: whole seeds die, and the cohort's organic matter, mineral and energy
/// go to litter in exactly dead / n; the survivors keep the rest; the books close; and
/// the same key gives the same outcome.
#[test]
fn age_bank_moves_exactly_the_dead_share_to_litter() {
    let period = 30 * u64::from(TICK_HZ);
    // r · t = 0.4 over the period: q = 1 − e^−0.4 ≈ 0.33 of 1000 seeds.
    let cfg = config(0.4 / (period as f64 * DT), 1e9, 100.0);
    let world = tiny_world();
    let n = 1000.0;
    let before = ground_with(vec![cohort(&cfg, n, 0)]);
    let (o0, m0) = (before.seeds[0].organic, before.seeds[0].mineral);
    let mut g = before.clone();
    let ledger = age(&cfg, &world, &mut g, 11, period, period);

    assert_eq!(g.seeds.len(), 1, "a partial loss keeps the cohort");
    let left = seeds_in(&g.seeds[0], package_of(&cfg.bloomcrown)) as f64;
    let dead = n - left;
    assert!(dead > 0.0 && left > 0.0, "a third of 1000 seeds: {dead} died");
    let f = dead / n;
    assert!(close(g.seeds[0].organic, o0 * (1.0 - f)));
    assert!(close(g.seeds[0].mineral, m0 * (1.0 - f)));
    assert!(close(g.litter, o0 * f));
    assert!(close(g.litter_mineral, m0 * f));
    assert!(close(g.litter_energy, 3.0 * o0 * f));
    assert_eq!(ledger.heat_out, 0.0, "under the cap nothing is respired");
    assert_books(&cfg, &before, &g, &ledger);

    let mut again = before.clone();
    age(&cfg, &world, &mut again, 11, period, period);
    assert_eq!(again.seeds, g.seeds, "the same key gave a different outcome");
}

/// No attrition: the bank and litter are untouched. Certain attrition (q rounds to 1):
/// the cohort leaves whole, all of it in litter, every seed counted.
#[test]
fn age_bank_none_dead_and_all_dead() {
    let period = 30 * u64::from(TICK_HZ);
    let world = tiny_world();

    let cfg = config(0.0, 1e9, 100.0);
    let before = ground_with(vec![cohort(&cfg, 500.0, 0)]);
    let mut g = before.clone();
    let ledger = age(&cfg, &world, &mut g, 1, period, period);
    assert_eq!(g.seeds, before.seeds);
    assert_eq!((g.litter, g.litter_mineral, g.litter_energy), (0.0, 0.0, 0.0));
    assert_books(&cfg, &before, &g, &ledger);

    let cfg = config(1e3, 1e9, 100.0); // e^−30000 = 0
    let before = ground_with(vec![cohort(&cfg, 500.0, 0)]);
    let (o0, m0) = (before.seeds[0].organic, before.seeds[0].mineral);
    let mut g = before.clone();
    let ledger = age(&cfg, &world, &mut g, 1, period, period);
    assert!(g.seeds.is_empty(), "a certain death leaves nothing banked");
    assert!(close(g.litter, o0) && close(g.litter_mineral, m0) && close(g.litter_energy, 3.0 * o0));
    assert_eq!(ledger.seeds_died[Species::Bloomcrown.index()], 500);
    assert_books(&cfg, &before, &g, &ledger);
}

/// A bin past `seed_max_age_s` falls whole even with no attrition, beside a young bin
/// that stays; dust under half a package falls whole and counts no seed.
#[test]
fn age_bank_expiry_and_dust_fall_whole() {
    let world = tiny_world();
    let cfg = config(0.0, 60.0, 100.0);
    let tick = 61 * u64::from(TICK_HZ); // the old bin is 61 s old; the young one 1 s.
    let young_start = 60 * u64::from(TICK_HZ);
    let before = ground_with(vec![cohort(&cfg, 40.0, 0), cohort(&cfg, 0.3, young_start - 1), cohort(&cfg, 25.0, young_start)]);
    let (old_o, old_m) = (before.seeds[0].organic, before.seeds[0].mineral);
    let (dust_o, dust_m) = (before.seeds[1].organic, before.seeds[1].mineral);
    let mut g = before.clone();
    let ledger = age(&cfg, &world, &mut g, 2, tick, 30 * u64::from(TICK_HZ));
    assert_eq!(g.seeds, vec![before.seeds[2]], "only the young whole-seed bin stays, untouched");
    assert!(close(g.litter, old_o + dust_o));
    assert!(close(g.litter_mineral, old_m + dust_m));
    assert!(close(g.litter_energy, 3.0 * (old_o + dust_o)));
    assert_eq!(ledger.seeds_died[Species::Bloomcrown.index()], 40, "dust is no seed");
    assert_books(&cfg, &before, &g, &ledger);
}

/// The litter energy cap: litter keeps at most `cap` per unit of litter and the rest of
/// a dead seed's energy is respired, for a partial and a total loss alike.
#[test]
fn age_bank_respects_the_litter_energy_cap() {
    let period = 30 * u64::from(TICK_HZ);
    let world = tiny_world();
    for rate in [0.4 / (period as f64 * DT), 1e3] {
        let cfg = config(rate, 1e9, 1.0); // cap 1 < e_v 3
        let before = ground_with(vec![cohort(&cfg, 1000.0, 0)]);
        let o0 = before.seeds[0].organic;
        let mut g = before.clone();
        let ledger = age(&cfg, &world, &mut g, 5, period, period);
        assert!(g.litter > 0.0);
        assert!(close(g.litter_energy, 1.0 * g.litter), "litter holds cap · litter");
        assert!(close(ledger.heat_out, 2.0 * g.litter), "the rest is respired");
        assert!(g.litter <= o0 * (1.0 + 1e-12));
        assert_books(&cfg, &before, &g, &ledger);
    }
}

/// The chance per check is q = 1 − exp(−r · min(period, age)): over 300 keyed checks of
/// 1000 seeds, an old bin's dead share (r · period = 0.5, q = 0.3935) and a young bin's
/// (age = period / 4, q = 0.1175) each sit within 5 standard errors (~0.0045). A linear
/// chance (0.5), a bin paying its whole age (0.632) or a young bin paying the whole
/// period (0.3935) all fail.
#[test]
fn age_bank_death_rate_follows_exp_of_capped_elapsed_time() {
    let period = 40 * u64::from(TICK_HZ);
    let cfg = config(0.5 / (period as f64 * DT), 1e9, 100.0);
    let world = tiny_world();
    let package = package_of(&cfg.bloomcrown);
    let n = 1000u64;
    let checks = 300u64;
    let (mut dead_old, mut dead_young) = (0u64, 0u64);
    for i in 0..checks {
        let tick = 2 * period + i; // old bin aged 2 periods
        let young = tick - period / 4;
        let mut g = ground_with(vec![cohort(&cfg, n as f64, i), cohort(&cfg, n as f64, young)]);
        let _ = age(&cfg, &world, &mut g, 9, tick, period);
        let left = |start: u64| {
            g.seeds
                .iter()
                .find(|c| c.bin_start_tick == start)
                .map_or(0, |c| seeds_in(c, package))
        };
        dead_old += n - left(i);
        dead_young += n - left(young);
    }
    let total = (n * checks) as f64;
    for (dead, q) in [(dead_old, 1.0 - (-0.5f64).exp()), (dead_young, 1.0 - (-0.125f64).exp())] {
        let share = dead as f64 / total;
        let se = (q * (1.0 - q) / total).sqrt();
        assert!((share - q).abs() <= Z * se, "dead share {share}, expected {q} (se {se})");
    }
}
