//! `pipes::steady`, the discharge a face settles to in steady uniform flow, against the
//! law it states: `q (g n² q / h^(7/3) + d) = g h s`, Manning's `h^(5/3) √s / n` where the
//! damping `d` is zero. Expectations are worked by hand (numbers in the comments); every
//! parameter is stated here, none read from a default.

use cubarium_rules::water::pipes::{GRAVITY, PipeParams, steady};

/// Friction alone: no damping, no held film, no deadband, no Froude cap.
fn bare() -> PipeParams {
    PipeParams {
        voxel_m: 0.125,
        manning: [0.035, 0.03],
        retain: [0.0, 0.0],
        cfl: 0.7,
        max_steps: 16,
        theta: 1.0,
        froude_max: 0.0,
        damping: 0.0,
        damping_depth: 0.05,
        deadband: 0.0,
        hold: 0.0,
        q_stop: 0.0,
        still_head: 0.0,
        still_speed: 0.0,
        still_wake: 0.0,
    }
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

/// The balance the steady law states, as a relative residual: zero where `q` is its root.
fn residual(q: f64, h: f64, s: f64, n: f64, d: f64) -> f64 {
    let lhs = q * (GRAVITY * n * n * q / h.powf(7.0 / 3.0) + d);
    let rhs = GRAVITY * h * s;
    (lhs - rhs) / rhs
}

#[test]
fn without_damping_the_steady_discharge_is_mannings() {
    let p = bare();
    // h 0.1 m, s 0.01, n 0.03: 10^(-5/3) · 0.1 / 0.03 = 0.0718144897 m²/s.
    assert!(close(steady(0.1, 0.01, 0.03, &p), 0.071_814_489_7, 1e-9));
    // h 0.2 m, s 0.04, n 0.05: 0.2^(5/3) · 0.2 / 0.05 = 0.2735961515 m²/s.
    assert!(close(steady(0.2, 0.04, 0.05, &p), 0.273_596_151_5, 1e-9));
    // Manning's exponents: four times the slope carries twice; a rougher bed less in
    // proportion to 1/n.
    let q = steady(0.1, 0.01, 0.03, &p);
    assert!(close(steady(0.1, 0.04, 0.03, &p), 2.0 * q, 1e-12));
    assert!(close(steady(0.1, 0.01, 0.06, &p), 0.5 * q, 1e-12));
}

#[test]
fn damping_holds_the_steady_discharge_under_mannings_and_it_solves_the_balance() {
    let p = PipeParams { damping: 1.0, damping_depth: 0.05, ..bare() };
    let manning = steady(0.25, 0.125, 0.035, &bare());
    // h 0.25 m (over the damping depth: the full 1/s), s 1/8, n 0.035: friction coefficient
    // g n² / h^(7/3) = 0.30511, drive g h s = 0.30646; the root of 0.30511 q² + q = 0.30646
    // is q = 0.2821654 m²/s, against Manning's 1.0021983: the damping rules this deep.
    let q = steady(0.25, 0.125, 0.035, &p);
    assert!(close(q, 0.282_165_4, 1e-6), "damped steady discharge {q}");
    assert!(q < 0.3 * manning);
    assert!(residual(q, 0.25, 0.125, 0.035, 1.0).abs() < 1e-12);
    // Half the damping depth deep (0.025 m) the damping is half its rate: the root of the
    // balance with d = 0.5 (0.0181209 m²/s), not with the full rate (0.0152860), and still
    // under Manning's 0.0215917.
    let q = steady(0.025, 0.125, 0.035, &p);
    assert!(close(q, 0.018_120_9, 1e-5), "half-damped steady discharge {q}");
    assert!(residual(q, 0.025, 0.125, 0.035, 0.5).abs() < 1e-12);
    assert!(residual(q, 0.025, 0.125, 0.035, 1.0).abs() > 0.1);
    // Damping overwhelming friction: the drive over the damping, g h s / d.
    let heavy = PipeParams { damping: 1e6, ..p };
    let q = steady(0.25, 0.125, 0.035, &heavy);
    assert!(close(q, GRAVITY * 0.25 * 0.125 / 1e6, 1e-5), "{q}");
    // Deeper and steeper always carry more, damped or not.
    for (h, s) in [(0.01, 0.05), (0.04, 0.2), (0.1, 0.5), (0.4, 0.02)] {
        let q = steady(h, s, 0.035, &p);
        assert!(q > 0.0 && q.is_finite());
        assert!(q < steady(h, s, 0.035, &bare()), "damped over Manning at h {h} s {s}");
        assert!(steady(1.5 * h, s, 0.035, &p) > q && steady(h, 1.5 * s, 0.035, &p) > q);
    }
}

#[test]
fn a_held_film_a_flat_surface_and_the_froude_cap_bound_the_steady_discharge() {
    // Held film 0.04 cells of a 0.125 m voxel: 5 mm conducts nothing, 6 mm does.
    let p = PipeParams { hold: 0.04, deadband: 1e-3, ..bare() };
    assert_eq!(steady(0.005, 0.1, 0.03, &p), 0.0);
    assert!(steady(0.006, 0.1, 0.03, &p) > 0.0);
    // A slope within the deadband carries nothing; just past it, something.
    assert_eq!(steady(0.1, 1e-3, 0.03, &p), 0.0);
    assert!(steady(0.1, 2e-3, 0.03, &p) > 0.0);
    // The Froude cap: no more than Fr h √(g h). At h 0.1 m, s 1, n 0.03 Manning gives
    // 0.718 m²/s, over the cap at Fr 0.5 (0.5 · 0.1 · √0.981 = 0.04952); a gentle slope
    // (s 1e-4: 0.00718) is under it and keeps Manning's.
    let capped = PipeParams { froude_max: 0.5, ..bare() };
    let cap = 0.5 * 0.1 * (GRAVITY * 0.1).sqrt();
    assert!(close(steady(0.1, 1.0, 0.03, &capped), cap, 1e-12));
    assert!(close(steady(0.1, 1e-4, 0.03, &capped), steady(0.1, 1e-4, 0.03, &bare()), 1e-12));
}
