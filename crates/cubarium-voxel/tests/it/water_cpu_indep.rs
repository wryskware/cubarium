//! WATER-CPU, independent pass: the flicker fix (the local exchange adds to the pipes' `took`
//! marks) seen through a whole `World`, and the slow water clock (`Config::slow_water_every`)
//! over a long horizon, across a save, and under a coarse training clock.
//!
//! Oracles: hand-worked flow estimates, conservation (a lumped run can differ from the per-tick
//! run only by the water it has parked since its last lump), a resumed world against the one
//! that kept running, and the code default read from `Config::default()`. Every knob the
//! fixtures depend on is set here; tolerances are stated as relations to those knobs.

use cubarium_voxel::water::{self, ExchangeBackend, Parallel, Serial};
use cubarium_voxel::{Command, Config, DT, Material, Pipes, WaterSleep, World};

// ------------------------------------------------------------ the pipes' marks, end to end

const VOXEL: f64 = 0.125;
const STILL_HEAD: f64 = 1e-4;
const STILL_SPEED: f64 = 1e-3;
const WAKE: f64 = 2.0;
const REST: u32 = 8;
/// The feed into the channel's first column, m³/s: about two cells a second at 0.125 m.
const FEED: f64 = 4e-3;

/// A two-column channel, `x = 1` (fed) and `x = 2` (a dead end), between bedrock walls at
/// `x = 0` and `x = 3` (x wraps, so they meet), two cells of water in each.
fn channel(pipes: bool) -> World {
    let mut w = World::empty(Config {
        width: 4,
        height: 16,
        depth: 1,
        voxel_m: VOXEL,
        seed: 3,
        water_substeps: 4,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        spring_k_m2_per_s: 0.0,
        free_transfer_cap: 0.0,
        free_flow_deadband: 1e-6,
        water_sleep: WaterSleep {
            enabled: true,
            eps: 1e-6,
            rest_substeps: REST,
            still_head_cells: STILL_HEAD,
            still_speed_m_per_s: STILL_SPEED,
            wake_factor: WAKE,
            pool_wake_cells: 1e-2,
        },
        pipes: Pipes {
            enabled: pipes,
            manning_rock: 0.035,
            manning_soil: 0.03,
            cfl: 0.7,
            max_steps: 16,
            theta: 1.0,
            froude_max: 0.0,
            damping_per_s: 1.0,
            damping_depth_m: 0.05,
            stop_m2_per_s: 1e-6,
            ..Pipes::default()
        },
        ..Config::default()
    });
    for x in [0i64, 3] {
        for y in 1..16 {
            w.apply(Command::SetMaterial { x, y, z: 0, material: Material::Bedrock });
        }
    }
    for x in [1i64, 2] {
        let v = 2.0 * w.config().voxel_volume();
        add(&mut w, x, v);
    }
    w
}

/// `v` m³ into column `x`, filling from row 1 up.
fn add(w: &mut World, x: i64, v: f64) {
    let mut left = v;
    for y in 1..w.config().height {
        if left <= 1e-18 {
            break;
        }
        left -= w.apply(Command::AddWater { x, y, z: 0, volume_m3: left });
    }
    assert!(left <= 1e-15, "fixture: column {x} refused {left} m³");
}

/// One tick of `water::step`'s phases on one thread, `feed` m³/s into `x = 1` a substep's share
/// before each substep's fall (as the live spring is delivered under the pipes), the exchange
/// through `backend`, and `each` called after every substep's exchange.
fn tick(w: &mut World, feed: f64, backend: &mut dyn ExchangeBackend, mut each: impl FnMut(&World)) {
    let substeps = w.config().water_substeps.max(1);
    let dt = DT / f64::from(substeps);
    water::begin(w);
    water::rain(w);
    water::evaporate(w);
    for _ in 0..substeps {
        if feed > 0.0 {
            add(w, 1, feed * dt);
        }
        water::infiltrate(w, dt, 1);
        water::fall(w, 1);
        water::exchange_with(w, backend);
        each(w);
    }
    water::slow_phases(w, 1);
    w.advance_tick();
}

/// **The flicker fix through the world.** The dead-end column `x = 2` gains water only across
/// its face with the fed column and never gives any back, so the only mark that keeps it
/// awake is the pipes' `took` (with the pipes off, the local exchange's own). By hand: in the
/// filling channel both columns rise together, so `x = 2` takes `FEED / 2` through a face
/// `VOXEL` wide and at most ~6 cells deep, a flow of `FEED / (2 · 0.125 · 0.75)` ≈ 2e-2 m/s,
/// twenty times the still speed (and ten times its waking speed), so that face stirs. Before
/// the fix the local exchange, running after the pipes, reset `took[2]` to "I proposed nothing
/// here": `x = 2` counted as at rest, slept after `REST` substeps and was woken by the same
/// inflow (the flicker). Required: never asleep while fed; once the feed stops and the channel
/// levels, both columns sleep and stay asleep with nothing touching them; water poured on
/// one side wakes the dead end again. Under both drivers, pipes on and off.
#[test]
fn a_dead_end_fed_across_a_stirring_face_stays_awake_until_the_feed_stops() {
    let dead_end = 2usize; // column index of (2, 0): depth 1.
    let drivers: [(&str, fn() -> Box<dyn ExchangeBackend>); 2] =
        [("serial", || Box::new(Serial::default())), ("parallel", || Box::new(Parallel::new(2)))];
    for pipes in [true, false] {
        for (label, make) in drivers {
            let label = format!("{label}, pipes {}", if pipes { "on" } else { "off" });
            let mut w = channel(pipes);
            let mut backend = make();
            let start = w.view().stored_m3();
            // Feed for 3 s: 240 substeps, 30 rest windows.
            let mut slept = 0;
            for _ in 0..60 {
                tick(&mut w, FEED, backend.as_mut(), |w| slept += usize::from(w.water_column_asleep(dead_end)));
            }
            assert_eq!(slept, 0, "{label}: the fed dead end fell asleep on {slept} substeps while water kept arriving");
            let fed = FEED * DT * 60.0;
            let got = w.view().stored_m3() - start;
            assert!((got - fed).abs() <= 1e-12 * fed, "{label}: fixture: fed {fed} m³, stored {got} m³");
            assert!(w.view().water_residual().abs() <= 1e-12, "{label}: conservation");

            // The feed stops: the channel levels and both columns sleep.
            let mut both = false;
            for _ in 0..600 {
                tick(&mut w, 0.0, backend.as_mut(), |w| {
                    both = w.water_column_asleep(1) && w.water_column_asleep(dead_end);
                });
                if both {
                    break;
                }
            }
            assert!(both, "{label}: the levelled channel never slept in 30 s ({:?})", w.water_sleep_stats());
            // Settled water stays asleep while nothing touches it.
            let wakes = w.water_sleep_stats().wakes;
            let mut woke = 0;
            for _ in 0..40 {
                tick(&mut w, 0.0, backend.as_mut(), |w| {
                    woke += usize::from(!(w.water_column_asleep(1) && w.water_column_asleep(dead_end)));
                });
            }
            assert_eq!(woke, 0, "{label}: settled water woke on {woke} substeps with nothing touching it");
            assert_eq!(w.water_sleep_stats().wakes, wakes, "{label}: a wake with nothing touching the channel");

            // A real disturbance: half a cell poured on the fed side reaches the sleeping dead
            // end across their face.
            let v = 0.5 * w.config().voxel_volume();
            add(&mut w, 1, v);
            let mut awake = false;
            for _ in 0..2 {
                tick(&mut w, 0.0, backend.as_mut(), |w| awake |= !w.water_column_asleep(dead_end));
            }
            assert!(awake, "{label}: half a cell poured beside the sleeping dead end never woke it");
            assert!(w.view().water_residual().abs() <= 1e-12, "{label}: conservation");
        }
    }
}

// ------------------------------------------------------------ the slow clock, long horizon

/// One column, `voxel_m` 0.25, bedrock floor, nothing in or out unless a test says so: no rain,
/// evaporation, spring, lake drain or re-entry; an aquifer too wide to rise (porosity 1e4, as
/// `slow_water_clock.rs`'s draining column), so the table never seeps back.
fn column(every: u32) -> Config {
    Config {
        width: 1,
        height: 4,
        depth: 1,
        voxel_m: 0.25,
        seed: 11,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        aquifer_porosity: 1e4,
        closed_water_budget: false,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        spring_k_m2_per_s: 0.0,
        slow_water_every: every,
        ..Config::default()
    }
}

/// Soil at row 1 filled to its field capacity, under steady rain at a quarter of the soil's
/// conductivity (so the per-tick drainage keeps up with the rain and never hits its flux cap,
/// and `N` ticks of rain fit in the pores above field capacity).
fn raining_soil(every: u32) -> World {
    let mats = cubarium_voxel::Materials::DEFAULT;
    let mut c = column(every);
    c.rain_m_per_s = 0.25 * mats.conductivity_m_per_s(Material::Soil);
    let mut w = World::empty(c);
    let fc = mats.field_capacity(Material::Soil) * mats.pore_capacity(Material::Soil) * w.config().voxel_volume();
    w.apply(Command::AddWater { x: 0, y: 1, z: 0, volume_m3: fc });
    w.apply(Command::SetMaterial { x: 0, y: 1, z: 0, material: Material::Soil });
    w
}

/// **Drainage over a long horizon.** The column's only sink is drainage into the aquifer, so
/// what the aquifer gained is what drained. Both runs take the same rain, so by conservation
/// their drained totals differ exactly by the water each still holds above the aquifer. The
/// per-tick run drains each tick's excess; the slow run drains on its ticks only, so at a
/// whole number of periods it holds at most the rain since its last lump, `N` ticks of it:
/// the tolerance is one lump, `N × rain a tick`. A slow run that drained less than `N` steps'
/// worth per lump would fall behind by a lump every period, past that bound within a few.
#[test]
fn drainage_over_a_long_horizon_matches_the_per_tick_clock_within_one_lump() {
    let n = 8u32;
    let ticks = 50 * n;
    let (mut slow, mut each) = (raining_soil(n), raining_soil(1));
    let a0 = slow.view().aquifer_m3;
    let mut each_late = 0.0;
    for t in 0..ticks {
        if t == ticks - 100 {
            each_late = each.view().aquifer_m3;
        }
        slow.step_with(1);
        each.step_with(1);
    }
    let rain_tick = slow.config().rain_m_per_s * DT * slow.config().cell_area();
    let (d_slow, d_each) = (slow.view().aquifer_m3 - a0, each.view().aquifer_m3 - a0);
    // Fixture: the per-tick run is draining the rain as it lands (steady, not flux-limited).
    let late = each.view().aquifer_m3 - each_late;
    assert!((late - 100.0 * rain_tick).abs() <= 0.01 * 100.0 * rain_tick, "fixture: per-tick drainage {late} of {} rained", 100.0 * rain_tick);
    let lump = f64::from(n) * rain_tick;
    assert!(
        (d_slow - d_each).abs() <= lump * (1.0 + 1e-9),
        "drained {d_slow} m³ at every {n}, {d_each} m³ every tick: {} apart, one lump is {lump}",
        (d_slow - d_each).abs()
    );
    for w in [&slow, &each] {
        assert!(w.view().total_residual().abs() <= 1e-12 * w.view().total_water_m3().max(1.0));
    }
}

/// The weir's share a tick, this test's own (not the shipped one), and the feed: four tenths
/// of the weir's full-head rate, so the per-tick pond settles at `h* = 0.4^(2/3)` ≈ 0.54 of
/// the sill cell. A lump of `N = 4` passes `4 × 0.04 × h^1.5` of the cell, under the sill
/// cell's `h`, so the sill's own water never caps it.
const WEIR: f64 = 0.04;

fn fed_sill(every: u32) -> World {
    let mut c = column(every);
    c.outlet_weir_per_tick = WEIR;
    // A ceiling far above what the weir passes, so the weir alone sets the export.
    c.outlet_m3_per_s = 1.0;
    let mut w = World::empty(c);
    w.set_outlet_cell(Some((0, 1, 0)));
    w.apply(Command::SetOutlet { open: true });
    w
}

/// A tick's feed into the sill's column (from the sill up, so a pond that outgrows its sill
/// cell still takes it).
fn feed_sill(w: &mut World) -> f64 {
    let v = 0.4 * WEIR * w.config().voxel_volume();
    let mut left = v;
    for y in 1..w.config().height {
        left -= w.apply(Command::AddWater { x: 0, y, z: 0, volume_m3: left });
    }
    assert!(left <= 1e-18, "fixture: the column refused the feed");
    v
}

/// **The outlet over a long horizon.** Water fed into the sill cell every tick has one way
/// out, the weir. Same argument as drainage: the exported totals differ only by the water
/// the ponds hold, and at a whole number of periods the slow pond holds at most the `N`
/// ticks' feed since its last lump beyond the per-tick pond's level (it settles where a lump
/// passes `N` ticks' feed, the same head the per-tick weir passes one tick's at). Tolerance:
/// one lump, `N × feed`.
#[test]
fn the_outlet_over_a_long_horizon_exports_what_the_per_tick_clock_does_within_one_lump() {
    let n = 4u32;
    let ticks = 100 * n;
    let (mut slow, mut each) = (fed_sill(n), fed_sill(1));
    let mut fed = 0.0;
    let mut each_late = 0.0;
    for t in 0..ticks {
        if t == ticks - 100 {
            each_late = each.view().ledger.outlet_out;
        }
        fed += feed_sill(&mut slow);
        feed_sill(&mut each);
        slow.step_with(1);
        each.step_with(1);
    }
    let feed = fed / f64::from(ticks);
    let late = each.view().ledger.outlet_out - each_late;
    assert!((late - 100.0 * feed).abs() <= 0.01 * 100.0 * feed, "fixture: per-tick export {late} of {} fed", 100.0 * feed);
    let (o_slow, o_each) = (slow.view().ledger.outlet_out, each.view().ledger.outlet_out);
    let lump = f64::from(n) * feed;
    assert!(
        (o_slow - o_each).abs() <= lump * (1.0 + 1e-9),
        "exported {o_slow} m³ at every {n}, {o_each} m³ every tick: {} apart, one lump is {lump}",
        (o_slow - o_each).abs()
    );
    for w in [&slow, &each] {
        assert!(w.view().total_residual().abs() <= 1e-12 * w.view().total_water_m3().max(1.0));
    }
}

// ------------------------------------------------------------ the slow clock's phase

/// **A load keeps the slow clock's phase.** A world saved mid-period and loaded runs its slow
/// phases on the same ticks as the world that kept running (not on the load tick, not twice),
/// once every `N` ticks, and ends where it does.
#[test]
fn a_world_loaded_mid_period_runs_the_slow_phases_on_the_ticks_it_would_have() {
    let n = 4u32;
    let mut a = fed_sill(n);
    for _ in 0..(n + n / 2) {
        feed_sill(&mut a);
        a.step_with(1);
    }
    assert!(!a.slow_water_due(), "fixture: the save is mid-period");
    let mut b = World::load(&a.save()).expect("the save loads");
    let (mut on_a, mut on_b) = (Vec::new(), Vec::new());
    for _ in 0..3 * n {
        if a.slow_water_due() {
            on_a.push(a.tick());
        }
        if b.slow_water_due() {
            on_b.push(b.tick());
        }
        for w in [&mut a, &mut b] {
            feed_sill(w);
            w.step_with(1);
        }
    }
    assert_eq!(on_b, on_a, "the loaded world's slow ticks");
    assert_eq!(on_b.len(), 3, "three periods hold three slow ticks: {on_b:?}");
    assert!(on_b.windows(2).all(|p| p[1] - p[0] == u64::from(n)), "slow ticks {n} apart: {on_b:?}");
    let rel = |x: f64, y: f64| (x - y).abs() <= 1e-12 * x.abs().max(y.abs()).max(1e-300);
    assert!(rel(a.view().ledger.outlet_out, b.view().ledger.outlet_out), "exported {} against {}", a.view().ledger.outlet_out, b.view().ledger.outlet_out);
    assert!(rel(a.view().stored_m3(), b.view().stored_m3()), "stored {} against {}", a.view().stored_m3(), b.view().stored_m3());
}

/// **Under a coarse training clock** (`World::set_water_every`) the slow phases fall on one
/// water step in `N`: every slow tick is a water tick, and they are `water_every × N` ticks
/// apart. `water_every` 2 and `N` 4 tell that from "a tick that is a multiple of both" (every
/// 4 ticks, i.e. one water step in 2).
#[test]
fn under_a_coarse_water_clock_the_slow_phases_fall_on_one_water_step_in_n() {
    let (every, n) = (2u32, 4u32);
    let mut w = World::empty(column(n));
    w.set_water_every(every);
    let mut slow = Vec::new();
    for _ in 0..4 * every * n {
        if w.slow_water_due() {
            assert!(w.water_due(), "tick {}: a slow tick that is not a water tick", w.tick());
            slow.push(w.tick());
        }
        w.advance_tick();
    }
    assert_eq!(slow.len(), 4, "four periods of {n} water steps: {slow:?}");
    assert!(slow.windows(2).all(|p| p[1] - p[0] == u64::from(every * n)), "spacing: {slow:?}");
}

// ------------------------------------------------------------ the slow clock in a save

/// **A save without the knob takes the code default.** A world saved at a period other than
/// the default, with `slow_water_every` taken out of its config document (a save from before
/// the knob), loads at `Config::default()`'s period; with the key left in it keeps its own.
#[test]
fn a_save_without_slow_water_every_loads_the_code_default() {
    let default = Config::default().slow_water_every;
    let own = default + 3;
    let w = World::empty(column(own));
    let bytes = w.save();
    assert_eq!(World::load(&bytes).expect("the save loads").config().slow_water_every, own);

    // The config document is a CBOR map of the config's fields by name.
    let old = edit_config_doc(&bytes, |map| {
        let before = map.len();
        map.retain(|(k, _)| k.as_text() != Some("slow_water_every"));
        assert_eq!(map.len(), before - 1, "fixture: the document named the knob");
    });

    let back = World::load(&old).expect("a save without the knob loads");
    assert_eq!(back.config().slow_water_every, default, "the knob a save lacks takes the code default");
    assert_eq!(back.config().voxel_m, w.config().voxel_m, "the rest of the config is the save's");
    assert_eq!(back.config().aquifer_porosity, w.config().aquifer_porosity);
}

/// `save` (the named world envelope: `{schema, config, world}`, the config a CBOR document in a
/// binary entry) with its config document's top-level fields edited by `f`.
fn edit_config_doc(save: &[u8], f: impl FnOnce(&mut Vec<(ciborium::Value, ciborium::Value)>)) -> Vec<u8> {
    use ciborium::Value;
    let mut env: Value = rmp_serde::from_slice(save).expect("a world save is a named envelope");
    let Value::Map(top) = &mut env else { panic!("the envelope is a map") };
    let (_, Value::Bytes(doc)) = top.iter_mut().find(|(k, _)| k.as_text() == Some("config")).expect("a config entry")
    else {
        panic!("the config is a binary entry")
    };
    let mut cfg: Value = ciborium::from_reader(&doc[..]).expect("the config is CBOR");
    let Value::Map(fields) = &mut cfg else { panic!("a config document is a map") };
    f(fields);
    doc.clear();
    ciborium::into_writer(&cfg, &mut *doc).unwrap();
    cubarium_voxel::statecodec::encode(&env)
}
