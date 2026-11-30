//! **PIPES-TESTS-2 (independent): where the virtual pipes meet everything else** — the old
//! exchange under a roof, a lip over a shaft into a cave, sleeping water, the save file, and
//! the pooled driver on a world that has all of them at once.
//!
//! Expectations come from the PIPES rule (`design/water-pipes-2026-10-20.md`: sky-open faces
//! are the pipes', roofed rows the exchange's, nothing delivered twice; connected water at
//! rest has one head; the face flow is state, saved under schema 27; pooled = serial to the
//! bit) and from hand-worked volumes, never from the solver's output. Small bedrock
//! `World::empty` fixtures (no pores, no infiltration); every knob the water reads that
//! matters is set in [`cfg`].

use cubarium_voxel::snapshot::{SCHEMA, SchemaMismatch};
use cubarium_voxel::{Command, Config, Material, Pipes, WaterSleep, World};

fn pipes() -> Pipes {
    Pipes {
        enabled: true,
        manning_rock: 0.035,
        manning_soil: 0.03,
        cfl: 0.7,
        max_steps: 16,
        theta: 1.0,
        froude_max: 0.0,
        damping_per_s: 1.0,
        damping_depth_m: 0.05,
        spring_pool_columns: 9,
        stop_m2_per_s: 1e-6,
        ..Pipes::default()
    }
}

fn cfg(width: u32, height: u32, depth: u32, voxel_m: f64, retention_m: f64) -> Config {
    Config {
        width,
        height,
        depth,
        voxel_m,
        seed: 11,
        water_substeps: 4,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        spring_k_m2_per_s: 0.0,
        film_retention_rock_m: retention_m,
        film_retention_soil_m: retention_m,
        film_hold_m: 5e-4,
        free_transfer_cap: 0.0,
        free_flow_deadband: 1e-6,
        water_sleep: WaterSleep {
            enabled: false,
            eps: 1e-3,
            rest_substeps: 4,
            ..WaterSleep::default()
        },
        pipes: pipes(),
        ..Config::default()
    }
}

/// Bedrock in column `(x, z)` over rows `ys`.
fn rock(w: &mut World, x: i64, z: u32, ys: std::ops::RangeInclusive<u32>) {
    for y in ys {
        w.apply(Command::SetMaterial {
            x,
            y,
            z,
            material: Material::Bedrock,
        });
    }
}

/// `cells` of settled water into column `(x, z)` from row `from` up.
fn pour(w: &mut World, x: i64, z: u32, from: u32, cells: f64) {
    let cell = w.config().voxel_volume();
    let mut left = cells * cell;
    for y in from..w.config().height {
        if left <= 1e-15 * cell {
            break;
        }
        left -= w.apply(Command::AddWater {
            x,
            y,
            z,
            volume_m3: left,
        });
    }
    assert!(left <= 1e-12 * cell, "fixture: column {x},{z} refused {left}");
}

fn column(w: &World, x: i64, z: u32) -> f64 {
    let v = w.view();
    (0..w.config().height).map(|y| v.free_at(x, y, z)).sum()
}

fn cells(w: &World) -> f64 {
    w.view().free.iter().sum()
}

// ------------------------------------------------------------ the pipes meet the exchange

/// **Two shafts over a flooded passage level to one head, over the roof and under it.** 1 m
/// cells, one row deep: walls at x = 0 and 5; shafts at x = 1 and 4 on the floor (row 1); a
/// two-column passage at x = 2..=3, row 1, full, under a roof (rows 2..=3) that is open to the
/// sky above (its top is row 4's floor). Shaft A holds 4.5 cells (surface 5.5, over the roof),
/// shaft B 0.5. Water reaches B two ways: over the roof by the pipes (falling off its lip into
/// B) and through the passage by the exchange (roofed rows). At rest with one surface `H`:
/// `2 (H − 1) + 2 + 2 max(H − 4, 0) = 7`, so `H = 3.5`, under the roof's top — both shafts hold
/// 2.5 cells and the roof keeps at most a film. Twenty seconds is ample on a 2 m reach.
/// Defect caught: a face both laws move (the volume grows or the heads overshoot), the exchange
/// still offering across the shafts' sky-open faces, a shaft's stack misread over the cave
/// mouth so it never levels (the order bug the design note records), water lost at the lip.
#[test]
fn two_shafts_over_a_flooded_passage_level_to_one_head() {
    let mut w = World::empty(cfg(6, 8, 1, 1.0, 0.0));
    rock(&mut w, 0, 0, 1..=7);
    rock(&mut w, 5, 0, 1..=7);
    for x in [2, 3] {
        rock(&mut w, x, 0, 2..=3);
        pour(&mut w, x, 0, 1, 1.0);
    }
    pour(&mut w, 1, 0, 1, 4.5);
    pour(&mut w, 4, 0, 1, 0.5);
    let start = cells(&w);
    for _ in 0..400 {
        w.step();
    }
    let (a, b) = (1.0 + column(&w, 1, 0), 1.0 + column(&w, 4, 0));
    let roof = column(&w, 2, 0) + column(&w, 3, 0) - 2.0;
    assert!(
        (a - 3.5).abs() < 0.02 && (b - 3.5).abs() < 0.02,
        "shaft surfaces {a:.4} and {b:.4} cells, both should be 3.5 (roof water {roof:.4})"
    );
    assert!(roof.abs() < 0.02, "the roof and passage hold {roof:.4} cells beyond the full passage");
    for x in [2, 3] {
        assert!(w.view().free_at(x, 1, 0) > 0.999, "the passage at {x} drained to {}", w.view().free_at(x, 1, 0));
    }
    assert!((cells(&w) - start).abs() <= 1e-12 * start, "free water {} against {start}", cells(&w));
    assert!(w.view().water_residual().abs() < 1e-12);
}

/// **Water over a lip falls down a shaft and fills the cave beside its foot, once.** 1 m
/// cells: a plateau at x = 1..=2 (floor row 5) holding 2 cells each; an open shaft at x = 3
/// down to row 1; a cave at x = 4..=5, row 1 only, roofed to the world's top, reached only
/// from the shaft's foot; walls at x = 0 and 6..=7. The plateau's 4 cells leave over the lip
/// (the pipes), fall down the shaft, and the exchange carries the foot's water into the cave:
/// at rest the cave's two cells are full and the shaft holds the other 2 (rows 1..=2), less
/// whatever film the plateau still drains. Every drop is accounted for. Defect caught: a lip's
/// inflow delivered both at the sill and at the receiver's floor (water made), the exchange
/// also moving the plateau's sky-open face (made or doubled), lip water parked mid-air in the
/// shaft and never reaching the cave, a cave mouth the exchange no longer feeds once the
/// pipes own the shaft.
#[test]
fn water_over_a_lip_falls_down_a_shaft_and_fills_the_cave_once() {
    let mut w = World::empty(cfg(8, 8, 1, 1.0, 0.0));
    rock(&mut w, 0, 0, 1..=7);
    for x in [1, 2] {
        rock(&mut w, x, 0, 1..=4);
        pour(&mut w, x, 0, 5, 2.0);
    }
    for x in [4, 5] {
        rock(&mut w, x, 0, 2..=7);
    }
    for x in [6, 7] {
        rock(&mut w, x, 0, 1..=7);
    }
    let start = cells(&w);
    assert!((start - 4.0).abs() < 1e-12);
    for _ in 0..400 {
        w.step();
    }
    let v = w.view();
    for x in [4, 5] {
        assert!(v.free_at(x, 1, 0) > 0.999, "the cave cell at {x} holds {}", v.free_at(x, 1, 0));
    }
    let plateau = column(&w, 1, 0) + column(&w, 2, 0);
    assert!(plateau < 0.02, "the plateau still holds {plateau:.4} cells");
    let shaft = column(&w, 3, 0);
    assert!((shaft - (2.0 - plateau)).abs() < 2e-3, "the shaft holds {shaft:.4}, want {:.4}", 2.0 - plateau);
    for y in 3..8 {
        assert!(v.free_at(3, y, 0) < 1e-3, "water hangs in the shaft at row {y}: {}", v.free_at(3, y, 0));
    }
    assert!((cells(&w) - start).abs() <= 1e-12 * start, "free water {} against {start}", cells(&w));
    assert!(w.view().water_residual().abs() < 1e-12);
}

// ------------------------------------------------------------ sleeping water

/// A 1:2 stepped slope (0.125 m cells) from x = 1 (bed top row 9) down to x = 16 (row 2),
/// into a sink basin at x = 17..=20 on the floor; walls at x = 0 and 21..=23.
const SINK: std::ops::RangeInclusive<i64> = 17..=20;
fn slope(sleep: bool) -> World {
    let mut c = cfg(24, 12, 1, 0.125, 0.002);
    c.water_sleep.enabled = sleep;
    let mut w = World::empty(c);
    rock(&mut w, 0, 0, 1..=11);
    for x in 1..=16i64 {
        rock(&mut w, x, 0, 1..=(9 - (x as u32 - 1) / 2));
    }
    for x in 21..=23 {
        rock(&mut w, x, 0, 1..=11);
    }
    w
}

/// A steady 2 L/s into the top column, added at its surface each tick.
fn feed(w: &mut World) {
    let v = 2e-3 * cubarium_voxel::DT;
    let mut left = v;
    for y in 10..12 {
        left -= w.apply(Command::AddWater {
            x: 1,
            y,
            z: 0,
            volume_m3: left,
        });
    }
    assert!(left < 1e-15, "the feed was refused");
}

/// The slope with sleeping on and with it off, both fed for 10 s.
fn fed_pair() -> (World, World) {
    let (mut on, mut off) = (slope(true), slope(false));
    for _ in 0..200 {
        feed(&mut on);
        feed(&mut off);
        on.step();
        off.step();
    }
    (on, off)
}

fn sink(w: &World) -> f64 {
    SINK.map(|x| column(w, x, 0)).sum()
}

/// Asleep columns per substep over the next `ticks` ticks.
fn asleep_per_substep(w: &mut World, ticks: u32) -> f64 {
    let s0 = w.water_sleep_stats();
    for _ in 0..ticks {
        w.step();
    }
    let s1 = w.water_sleep_stats();
    assert!(s1.wet > s0.wet, "fixture: nothing wet");
    (s1.asleep - s0.asleep) as f64 / (s1.substeps - s0.substeps) as f64
}

/// **A fed stream never sleeps, and once drained some of its water does.** The same slope with
/// sleeping on and off, fed 2 L/s for 10 s: the sink receives the same water either way, to
/// within what sleeping may hold back (`eps` = 1e-3 cells on each of 24 columns, doubled), so
/// no column carrying the stream was put to sleep. Then the feed stops; 30 s on, some wet
/// column sleeps (the brief's bar; see the ignored test below for the slope's own columns).
/// Defect caught: a column whose volume is steady while water runs through it called at rest
/// (the stream stops at the first sleeper), a sleeper whose faces keep their discharge (a
/// frozen flow), sleeping that never engages after a stream.
#[test]
fn a_fed_stream_never_sleeps_and_after_it_drains_water_sleeps() {
    let (mut on, off) = fed_pair();
    let fed = 200.0 * 2e-3 * cubarium_voxel::DT / on.config().voxel_volume();
    assert!(sink(&off) > 0.25 * fed, "fixture: the stream never reached the sink ({} of {fed})", sink(&off));
    assert!(
        (sink(&on) - sink(&off)).abs() <= 24.0 * 2.0 * 1e-3,
        "the sink holds {} with sleeping on, {} off",
        sink(&on),
        sink(&off)
    );
    for _ in 0..600 {
        on.step();
    }
    let asleep = asleep_per_substep(&mut on, 40);
    assert!(asleep > 0.0, "30 s after the feed stopped nothing sleeps");
    assert!(on.view().water_residual().abs() < 1e-12);
}

/// **Was a DEFECT (PIPES-TESTS-2, 2026-10-20; fixed by the held film, PIPES-SLEEP): a drained
/// stepped slope never fell asleep.** The
/// fixture above, one minute after its 10 s feed stopped: of its ~20 wet columns (16 on the
/// slope, 4 in the sink) about 0.2 are asleep per substep, and still under 0.7 four minutes
/// on, while the slope holds 3.5 times its 2 mm retention (0.90 cells against 0.26) and keeps
/// draining. Cause, as read: a column sleeps only at exact rest (no transfer), and a lip
/// face's flow depth over the upstream retention decays as a power law under Manning
/// friction (`h^(5/3)`), never to zero; the deadband zeroes a face only where the surfaces
/// differ by under it, which a lip (a sill and a film) never does. So every wetted slope stays
/// awake indefinitely (the design note's "Open" item, here measured). Expected: once the
/// stream has drained, at least half of the slope's columns are asleep within a minute.
#[test]
fn a_drained_stepped_slope_sleeps_within_a_minute() {
    let (mut on, _) = fed_pair();
    for _ in 0..1200 {
        on.step();
    }
    let asleep = asleep_per_substep(&mut on, 40);
    assert!(asleep >= 8.0, "a minute after the feed stopped, {asleep:.2} columns asleep per substep of 16 on the slope");
}

// ------------------------------------------------------------ the save file

/// A dam break 1 s in, still running.
fn dam_break() -> World {
    let mut w = World::empty(cfg(16, 8, 2, 0.125, 0.002));
    for z in 0..2 {
        rock(&mut w, 0, z, 1..=7);
        rock(&mut w, 15, z, 1..=7);
        for x in 1..4 {
            pour(&mut w, x, z, 1, 5.0);
        }
    }
    for _ in 0..20 {
        w.step();
    }
    w
}

/// **A save made mid-flow reads back as the same world, face flow and all; the schema before
/// PIPES is refused.** `World` compares every field of its state, so equality after a round
/// trip says the faces' discharges came back (a field left out of the save reads back empty
/// and differs from a running world's). The same bytes tagged one schema back (26: no face
/// flow in its layout) are refused as a schema mismatch naming both numbers, not read as a
/// world with its water at rest. Defect caught: `pipe_flow` skipped by serde (momentum lost on
/// every load), the schema not bumped (an old save silently loaded with q = 0).
#[test]
fn a_save_mid_flow_round_trips_and_the_schema_before_pipes_is_refused() {
    let w = dam_break();
    let bytes = w.save();
    let back = World::load(&bytes).expect("round trip");
    assert!(back == w, "the world read back differs from the one saved");
    assert_eq!(back.save(), bytes, "saved again, it wrote other bytes");

    // A positional save (the form schema 26 was written in) under the tag before PIPES.
    let mut old = cubarium_voxel::snapshot::v29::encode_for_tests(&w);
    old[0] = 26;
    let err = World::load(&old).expect_err("a schema-26 save must be refused");
    let m = err
        .downcast_ref::<SchemaMismatch>()
        .unwrap_or_else(|| panic!("refused for another reason: {err:#}"));
    assert_eq!((m.found, m.expected), (26, SCHEMA));
}

// ------------------------------------------------------------ pooled = serial

/// 32 × 16 columns (the pooled driver's 512): a 1:2 stepped slope with a spring at its head
/// (the per-substep pool delivery), a lake on the floor, and a shaft in the lake leading into a
/// cave under a roof (the exchange) — varied along z so no two rows are alike.
fn mixed() -> World {
    let mut c = cfg(32, 12, 16, 0.125, 0.002);
    c.spring_k_m2_per_s = 0.02;
    c.aquifer_porosity = 0.1;
    let mut w = World::empty(c);
    for z in 0..16u32 {
        let lift = z / 6;
        rock(&mut w, 0, z, 1..=11);
        rock(&mut w, 1, z, 1..=11);
        for x in 2..=19i64 {
            rock(&mut w, x, z, 1..=(9 - (x as u32 - 2) / 2 + lift).min(10));
        }
        for x in 20..=26i64 {
            pour(&mut w, x, z, 1, 2.0 + 0.1 * f64::from(z % 3));
        }
        for x in 28..=30i64 {
            rock(&mut w, x, z, 3..=11);
        }
        pour(&mut w, 28, z, 1, 0.5);
        rock(&mut w, 31, z, 1..=11);
        if (4..=6).contains(&z) {
            pour(&mut w, 2, z, 11 - lift.min(1), 0.3);
        }
    }
    w.set_spring_cell(Some((2, 11, 5)));
    // Head 2 m over a 1.375 m spring: 0.1 · 8 m² · 2 m.
    w.apply(Command::ChargeAquifer { volume_m3: 1.6 });
    w
}

/// **Pooled (12 threads) and serial (1) step the same world to the same bytes.** Two hundred
/// ticks of the mixed fixture: a running stream, a lake, a cave under a shaft, the spring's pool
/// delivery each substep. The whole save — water, face flow, aquifer, ledger — must be
/// identical, checked every 50 ticks; and things moved (the stream reached the lake, the cave
/// took water). Defect caught: any pass whose result depends on which worker ran which
/// columns (a face written from both sides, a limiter read before it was written, a pooled sum
/// in chunk order), including at the pipes/exchange seam and in the spring's pool.
#[test]
fn twelve_threads_and_one_step_a_stream_lake_and_cave_to_the_same_bytes() {
    let (mut one, mut many) = (mixed(), mixed());
    let below = |w: &World| (20..=31).flat_map(|x| (0..16).map(move |z| (x, z))).map(|(x, z)| column(w, x, z)).sum::<f64>();
    let below0 = below(&one);
    for t in 0..200 {
        one.step_with(1);
        many.step_with(12);
        if t % 50 == 49 {
            assert!(one.save() == many.save(), "tick {t}: the pooled world went another way");
        }
    }
    assert!(below(&one) > below0 + 1.0, "the stream never reached the lake: {below0} -> {}", below(&one));
    let cave: f64 = (0..16).map(|z| column(&one, 29, z) + column(&one, 30, z)).sum();
    assert!(cave > 0.5, "the cave took {cave} cells");
    assert!(one.view().water_residual().abs() < 1e-9);
}
