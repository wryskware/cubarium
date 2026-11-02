//! WATER-CPU: the slow water clock (`Config::slow_water_every`). Drainage, the water table and
//! the outlet run on one water step in `slow_water_every`, each run covering that many steps'
//! time. Three claims, each against an independent statement rather than a number:
//!
//! 1. At 1 the tick is the one it replaced: `World::step_with` ends bit for bit where the
//!    per-tick phase sequence, called by hand, ends.
//! 2. At `n` the slow phases run only on their ticks, at `n` steps' worth: a flux-limited
//!    drainage moves over `2n` ticks what it moves at 1 over the same ticks.
//! 3. Any period conserves: the ledgers close to rounding on a generated world.

use cubarium_voxel::{Command, Config, Material, World, water};

/// The tick as it was before the slow clock, through the public per-tick phases.
fn per_tick_phases(w: &mut World) {
    let due = w.water_due();
    water::begin(w);
    water::rain(w);
    water::evaporate(w);
    let substeps = w.config().water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / f64::from(substeps);
    for _ in 0..substeps {
        water::infiltrate(w, sub_dt, 1);
        water::fall(w, 1);
        if due {
            water::exchange(w, 1);
        }
    }
    if due {
        water::drain(w, 1);
        water::water_table(w, 1);
        water::spring(w);
        water::outlet(w);
    }
    w.advance_tick();
}

/// A small generated world with soil, a water table and an open outlet, under rain.
fn generated(every: u32) -> World {
    let mut w = World::new(Config {
        width: 64,
        height: 32,
        depth: 6,
        seed: 5,
        initial_aquifer_head_m: 1.0,
        rain_m_per_s: 2e-5,
        evaporation_m_per_s: 1e-6,
        slow_water_every: every,
        ..Config::default()
    });
    if !w.outlet_open() {
        w.apply(Command::SetOutlet { open: true });
    }
    w
}

#[test]
fn at_one_the_slow_clock_is_the_tick_it_replaced() {
    let mut a = generated(1);
    let mut b = a.clone();
    for t in 0..60 {
        a.step_with(1);
        per_tick_phases(&mut b);
        if t % 20 == 19 {
            assert!(a.save() == b.save(), "tick {t}: the stepped world left the per-tick phases");
        }
    }
}

/// One column: saturated soil on the bedrock floor under air, an aquifer too wide to rise
/// (the `water_units` fixture), so drainage is the only thing that moves its pore water and
/// it is flux-limited for many ticks.
fn draining_column(every: u32) -> World {
    let mut w = World::empty(Config {
        width: 1,
        height: 4,
        depth: 1,
        voxel_m: 0.25,
        seed: 23,
        aquifer_porosity: 1e4,
        slow_water_every: every,
        ..Config::default()
    });
    let cap = cubarium_voxel::Materials::DEFAULT.pore_capacity(Material::Soil) * w.config().voxel_volume();
    w.apply(Command::AddWater { x: 0, y: 1, z: 0, volume_m3: cap });
    w.apply(Command::SetMaterial { x: 0, y: 1, z: 0, material: Material::Soil });
    w
}

#[test]
fn the_slow_phases_run_once_a_period_at_the_period_s_worth() {
    let n = 4u32;
    let (mut slow, mut every_tick) = (draining_column(n), draining_column(1));
    let pore = |w: &World| w.view().pore_water_m3(0, 1, 0);
    let start = pore(&slow);
    for t in 0..2 * u64::from(n) {
        let due = slow.slow_water_due();
        assert_eq!(due, t % u64::from(n) == 0, "tick {t}: the clock's ticks");
        let before = pore(&slow);
        slow.step_with(1);
        every_tick.step_with(1);
        if due {
            assert!(pore(&slow) < before, "tick {t}: a slow tick drains");
        } else {
            assert_eq!(pore(&slow).to_bits(), before.to_bits(), "tick {t}: nothing drains between slow ticks");
        }
    }
    let (moved_slow, moved_each) = (start - pore(&slow), start - pore(&every_tick));
    assert!(moved_each > 0.0, "fixture: the column drains");
    assert!(
        (moved_slow - moved_each).abs() <= 1e-12 * moved_each,
        "over whole periods the slow clock drains what every tick does: {moved_slow} vs {moved_each}"
    );
    for w in [&slow, &every_tick] {
        assert!(w.view().total_residual().abs() <= 1e-12 * w.view().total_water_m3().max(1.0));
    }
}

#[test]
fn every_period_conserves_water() {
    for every in [1, 3, 20] {
        let mut w = generated(every);
        let total = w.view().total_water_m3();
        for t in 0..60 {
            w.step_with(1);
            let r = w.view().total_residual();
            assert!(r.abs() <= 1e-9 * total.max(1.0), "every {every}, tick {t}: residual {r} of {total} m³");
        }
    }
}
