//! **TEST-PASS (independent), LAKE-SLEEP: sleeping lakes under the pipes.** Asleep sky-open
//! columns joined under water form a pool that shares every change reaching it as one body;
//! a member wakes off its pool's mean by more than `pool_wake_cells`, when the share would
//! take it under its retention and held film, or when it stands off a neighbour outside the
//! pool over a conducting face; a still face moves water but marks nothing, and a sleeper
//! wakes only past `wake_factor` times the still thresholds (`design/water-pipes-2026-10-20.md`,
//! LAKE-SLEEP). Expectations come from that rule, level-water physics and conservation, worked
//! by hand on tiny bedrock `World::empty` fixtures with 1 m cells (one cell of water is one
//! cubic metre, one cell of head one metre); every knob the water reads here is set below.
//! In-crate so the retention test can place a lake floor drain (`World::lake_drain`).

use super::{exchange, fall, step};
use crate::{Command, Config, Material, Pipes, WaterSleep, World};

/// Cells of retention (rock and soil) and held film: 1 cm and 5 mm on 1 m cells.
const RET: f64 = 0.01;
const HOLD: f64 = 0.005;
/// The test's still head, cells, and wake factor; a sleeper wakes past `WAKE * STILL`.
const STILL: f64 = 1e-4;
const WAKE: f64 = 2.0;
/// The test's pool wake, cells.
const POOL: f64 = 0.01;
/// The rest window, substeps.
const REST: u32 = 4;
/// "The same level" after an exact share (sums of a handful of cells: rounding only).
const SAME: f64 = 1e-12;

fn lake_sleep(pool: f64) -> WaterSleep {
    WaterSleep {
        enabled: true,
        eps: 1e-7,
        rest_substeps: REST,
        still_head_cells: STILL,
        still_speed_m_per_s: 1e-3,
        wake_factor: WAKE,
        pool_wake_cells: pool,
    }
}

fn cfg(width: u32, height: u32, depth: u32, sleep: WaterSleep) -> Config {
    Config {
        width,
        height,
        depth,
        voxel_m: 1.0,
        seed: 5,
        water_substeps: 4,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        film_retention_rock_m: RET,
        film_retention_soil_m: RET,
        film_hold_m: HOLD,
        free_flow_deadband: 1.0 / (1u64 << 30) as f64,
        free_transfer_cap: 0.0,
        water_sleep: sleep,
        pipes: Pipes {
            enabled: true,
            manning_rock: 0.035,
            manning_soil: 0.03,
            cfl: 0.7,
            max_steps: 16,
            theta: 1.0,
            froude_max: 0.0,
            damping_per_s: 1.0,
            damping_depth_m: 0.05,
            ..Pipes::default()
        },
        ..Config::default()
    }
}

fn rock(w: &mut World, x: i64, z: u32, ys: std::ops::RangeInclusive<u32>) {
    for y in ys {
        w.apply(Command::SetMaterial { x, y, z, material: Material::Bedrock });
    }
}

fn wall(w: &mut World, x: i64, z: u32) {
    let h = w.config.height;
    rock(w, x, z, 1..=h - 1);
}

/// `cells` of packed water into column `(x, z)` from row `from` up.
fn pour(w: &mut World, x: i64, z: u32, from: u32, cells: f64) {
    let mut left = cells;
    for y in from..w.config.height {
        if left <= 1e-15 {
            break;
        }
        left -= w.apply(Command::AddWater { x, y, z, volume_m3: left.min(1.0) });
    }
    assert!(left <= 1e-12, "fixture: column {x},{z} refused {left}");
}

/// Add `cells` on top of column `(x, z)`'s water, into its surface cell and the one above.
fn add_on_top(w: &mut World, x: i64, z: u32, cells: f64) {
    let top = top_wet(w, x, z).expect("fixture: column is wet");
    let room = 1.0 - w.view().free_at(x, top, z);
    let mut got = w.apply(Command::AddWater { x, y: top, z, volume_m3: cells.min(room) });
    if cells > room {
        got += w.apply(Command::AddWater { x, y: top + 1, z, volume_m3: cells - room });
    }
    assert!((got - cells).abs() < 1e-15, "fixture: refused part of {cells}");
}

fn top_wet(w: &World, x: i64, z: u32) -> Option<u32> {
    (1..w.config.height).rev().find(|&y| w.view().free_at(x, y, z) > 0.0)
}

/// A packed column's surface, rows: its top wet row plus that cell's fill.
fn surface(w: &World, x: i64, z: u32) -> f64 {
    let top = top_wet(w, x, z).expect("column is wet");
    top as f64 + w.view().free_at(x, top, z)
}

fn column(w: &World, x: i64, z: u32) -> f64 {
    (0..w.config.height).map(|y| w.view().free_at(x, y, z)).sum()
}

fn free_total(w: &World) -> f64 {
    w.view().free.iter().sum()
}

fn asleep(w: &World, x: i64, z: u32) -> bool {
    w.water_column_asleep(z as usize * w.config.width as usize + x as usize)
}

fn substep(w: &mut World) {
    fall(w, 1);
    exchange(w, 1);
}

/// Substep until every listed column sleeps (and has had one more substep to join its pool).
fn settle_asleep(w: &mut World, cols: &[(i64, u32)], limit: usize) {
    for _ in 0..limit {
        substep(w);
        if cols.iter().all(|&(x, z)| asleep(w, x, z)) {
            substep(w);
            assert!(cols.iter().all(|&(x, z)| asleep(w, x, z)), "fixture: the lake woke again at rest");
            return;
        }
    }
    let awake: Vec<_> = cols.iter().filter(|&&(x, z)| !asleep(w, x, z)).collect();
    panic!("fixture: {awake:?} never slept in {limit} substeps ({:?})", w.water_sleep_stats());
}

fn residual_ok(w: &World, what: &str) {
    let r = w.view().water_residual();
    assert!(r.abs() < 1e-11, "{what}: ledger residual {r} m3");
}

/// The 1-row strip `x0..=x1`, z 0.
fn strip(x0: i64, x1: i64) -> Vec<(i64, u32)> {
    (x0..=x1).map(|x| (x, 0)).collect()
}

/// **Two basins at different levels, joined only by a dry sill, are two pools; and a pool fed
/// over its sill spills.** Basin A (columns 1..=3, floor row 2) stands at 4.95; the sill
/// (column 4) is rock to row 4, its sky floor row 5, dry; basin B (5..=8, floor row 2) stands
/// at 3.5. Neither touches the sill's face, so both sleep. 0.004 poured on one B column is
/// B's alone: every B column rises 0.001 (a quarter, within `POOL` of the pourer's change so
/// it is shared, not woken), A not at all. Then A is fed 0.001 a substep at its middle (a
/// third of that off its mean: shared, never woken by the feed itself) for 450 substeps, 0.3
/// over the 0.15 that brings it to the sill, beside an awake twin (sleep off, the rule before
/// sleeping water) fed alike, and both run 1050 substeps: the sleeping A must spill into B as
/// the awake one does. Defects caught: pools joined across the sill (A and B would each rise
/// 0.004/7, B's water carried uphill into A); a risen pool that never spills because its edge
/// member is dormant beside a dry column (A climbs to 5.1, B gains nothing).
#[test]
fn two_basins_over_a_dry_sill_are_two_pools_and_a_risen_pool_spills() {
    let mut w = World::empty(cfg(10, 8, 1, lake_sleep(POOL)));
    wall(&mut w, 0, 0);
    wall(&mut w, 9, 0);
    for x in 1..=8 {
        rock(&mut w, x, 0, 1..=1);
    }
    rock(&mut w, 4, 0, 1..=4);
    for x in 1..=3 {
        pour(&mut w, x, 0, 2, 2.95);
    }
    for x in 5..=8 {
        pour(&mut w, x, 0, 2, 1.5);
    }
    let lake: Vec<_> = strip(1, 3).into_iter().chain(strip(5, 8)).collect();
    settle_asleep(&mut w, &lake, 64);
    let a0: Vec<f64> = (1..=3).map(|x| surface(&w, x, 0)).collect();
    add_on_top(&mut w, 6, 0, 0.004);
    substep(&mut w);
    for x in 5..=8 {
        let s = surface(&w, x, 0);
        assert!((s - 3.501).abs() < SAME, "B column {x} stands at {s}: B's pool did not take the pour as one body (3.501)");
    }
    for (i, x) in (1..=3).enumerate() {
        assert_eq!(surface(&w, x, 0), a0[i], "A column {x} changed: the pour on B reached A across the dry sill");
    }
    residual_ok(&w, "after the pour on B");

    let mut awake = w.clone();
    awake.set_water_sleep(WaterSleep { enabled: false, ..lake_sleep(POOL) });
    let b0: f64 = (5..=8).map(|x| column(&w, x, 0)).sum();
    for s in 0..1050 {
        for v in [&mut w, &mut awake] {
            if s < 450 {
                add_on_top(v, 2, 0, 0.001);
            }
            substep(v);
        }
    }
    let gain = |v: &World| (5..=8).map(|x| column(v, x, 0)).sum::<f64>() - b0;
    let (on, off) = (gain(&w), gain(&awake));
    // The awake rule spills (the excess over the sill is 0.3; a thin weir drains it slowly):
    // the sleeping lake must spill as much, and stand where the awake one stands to within
    // the still head's reach over its 4 faces from the feed to the sill.
    assert!(off > 0.05, "fixture: the awake lake spilled only {off}");
    assert!(on >= 0.9 * off, "B gained {on} asleep against {off} awake: the risen pool never spilled");
    for x in 1..=3 {
        let (a, b) = (surface(&w, x, 0), surface(&awake, x, 0));
        assert!((a - b).abs() <= 4.0 * WAKE * STILL, "A column {x} stands at {a} asleep, {b} awake");
    }
    residual_ok(&w, "after the spill");
}

/// **A pool on a step shares one rise of surface, not one fraction of depth.** One lake over
/// two floors: columns 1..=3 floor row 2 (1.6 deep), columns 4..=6 floor row 3 (0.6 deep),
/// one surface at 3.6, every face submerged by 0.6 over the step, so one pool. 0.006 poured on
/// the deep end (0.005 off the mean of 0.001: under `POOL`, shared) must leave every member,
/// deep and shallow, at 3.601 after one substep. Defects caught: a share weighted by depth (the
/// shallow end rising 0.6/1.6 as much: a lake standing on a slope), members on the step left
/// out of the deep end's pool (3.602 against 3.6), a share placed at the floor of the higher
/// member.
#[test]
fn a_pool_on_a_step_rises_as_one_level_surface() {
    let mut w = World::empty(cfg(8, 7, 1, lake_sleep(POOL)));
    wall(&mut w, 0, 0);
    wall(&mut w, 7, 0);
    for x in 1..=3 {
        rock(&mut w, x, 0, 1..=1);
        pour(&mut w, x, 0, 2, 1.6);
    }
    for x in 4..=6 {
        rock(&mut w, x, 0, 1..=2);
        pour(&mut w, x, 0, 3, 0.6);
    }
    let lake = strip(1, 6);
    settle_asleep(&mut w, &lake, 64);
    let start = free_total(&w);
    add_on_top(&mut w, 1, 0, 0.006);
    substep(&mut w);
    for x in 1..=6 {
        let s = surface(&w, x, 0);
        assert!((s - 3.601).abs() < SAME, "column {x} stands at {s} after the share; the level is 3.601");
    }
    assert!((free_total(&w) - start - 0.006).abs() < SAME);
    residual_ok(&w, "after the share on the step");
}

/// **A pool never takes a member below its retention and held film.** The same step, the
/// shallow end (columns 4..=5, floor row 3) only 0.018 deep: 0.003 over its retention (0.01)
/// and held film (0.005). A floor drain under the deep end (column 1) takes water on its phase;
/// shared over the five members it would draw the shallow end below its floor. The shallow
/// members must keep 0.015 at every substep (asleep, the share must stop at it and wake them
/// instead; awake, the face from their floor
/// carries nothing at the held film), while the deep end keeps draining. Defects caught: a
/// share clamped at zero water or at the retention alone, a share with no floor at all
/// (negative fills, a column emptied by its lake's drain).
#[test]
fn a_draining_pool_never_takes_a_member_under_its_retention_and_film() {
    let mut w = World::empty(Config { lake_drain_m2_per_s: 0.04, ..cfg(7, 6, 1, lake_sleep(POOL)) });
    wall(&mut w, 0, 0);
    wall(&mut w, 6, 0);
    for x in 1..=3 {
        rock(&mut w, x, 0, 1..=1);
        pour(&mut w, x, 0, 2, 1.018);
    }
    for x in 4..=5 {
        rock(&mut w, x, 0, 1..=2);
        pour(&mut w, x, 0, 3, 0.018);
    }
    settle_asleep(&mut w, &strip(1, 5), 64);
    w.lake_drain = vec![(1, 2, 0)];
    let deep0: f64 = (1..=3).map(|x| column(&w, x, 0)).sum();
    let floor = RET + HOLD;
    for t in 0..40 {
        w.step_with(1);
        for x in 4..=5 {
            let d = column(&w, x, 0);
            assert!(d >= floor - 1e-12, "tick {t}: shallow column {x} holds {d}, under its retention and film {floor}");
            assert!(w.view().free.iter().all(|&f| f >= 0.0), "tick {t}: a negative fill");
        }
    }
    let deep: f64 = (1..=3).map(|x| column(&w, x, 0)).sum();
    assert!(deep < deep0 - 0.1, "the drain took only {} from the deep end", deep0 - deep);
    residual_ok(&w, "after the drain");
}

/// **Rain on half a sleeping lake levels it as one body or wakes it: it never stands piled.**
/// An 8 × 4 lake (floor row 2, surface 3.5, closed by walls at x 0 and 9 and the plane's z
/// edges) asleep; the 16 columns with x <= 4 rained on. 0.008 each (0.004 off the mean: under
/// `POOL`) must be shared; 0.03 (0.015 off: over it) wakes the rained half and the pipes
/// spread it. Either way, 800 substeps (200 ticks) later the lake is level to the still
/// head's reach: at most `WAKE * STILL` a face over the 10 faces between its far corners
/// (2e-3, against the 0.008 or 0.03 a piled half would show), its mean up by half the rain
/// exactly. Defects caught: a share among the rained columns only, a pool member woken but its
/// dormant neighbours never looking (the rained half held up), rain lost or doubled in the
/// share.
#[test]
fn rain_on_half_a_sleeping_lake_never_stands_piled() {
    let (w_x, d_z) = (10u32, 4u32);
    let lake: Vec<(i64, u32)> = (1..=8).flat_map(|x| (0..d_z).map(move |z| (x, z))).collect();
    let reach = 10.0 * WAKE * STILL;
    for r in [0.008, 0.03] {
        let mut w = World::empty(cfg(w_x, 6, d_z, lake_sleep(POOL)));
        for z in 0..d_z {
            wall(&mut w, 0, z);
            wall(&mut w, 9, z);
        }
        for &(x, z) in &lake {
            rock(&mut w, x, z, 1..=1);
            pour(&mut w, x, z, 2, 1.5);
        }
        settle_asleep(&mut w, &lake, 64);
        let start = free_total(&w);
        for &(x, z) in lake.iter().filter(|&&(x, _)| x <= 4) {
            add_on_top(&mut w, x, z, r);
        }
        for _ in 0..800 {
            substep(&mut w);
        }
        let s: Vec<f64> = lake.iter().map(|&(x, z)| surface(&w, x, z)).collect();
        let (lo, hi) = s.iter().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(hi - lo <= reach, "rain {r}: the lake stands {lo}..{hi} ({} apart, reach {reach})", hi - lo);
        let mean = s.iter().sum::<f64>() / s.len() as f64;
        assert!((mean - (3.5 + r / 2.0)).abs() < 1e-9, "rain {r}: mean surface {mean}, want {}", 3.5 + r / 2.0);
        assert!((free_total(&w) - start - 16.0 * r).abs() < 1e-11);
        residual_ok(&w, "after the rain");
    }
}

/// **A pool crosses the ring's seam.** Columns 6, 7, 0, 1 of an 8-wide ring are one lake
/// (floor row 2, surface 3.5; walls 2..=5). 0.004 on column 7 must lift all four to 3.501 in
/// one substep: column 7 and column 0 are neighbours across x = 0/W. Defect caught: pools built
/// or joined without the wrap ({6, 7} at 3.502, {0, 1} untouched, a seam in the lake).
#[test]
fn a_pool_shares_across_the_ring_seam() {
    let mut w = World::empty(cfg(8, 6, 1, lake_sleep(POOL)));
    for x in 2..=5 {
        wall(&mut w, x, 0);
    }
    let lake = vec![(6i64, 0u32), (7, 0), (0, 0), (1, 0)];
    for &(x, z) in &lake {
        rock(&mut w, x, z, 1..=1);
        pour(&mut w, x, z, 2, 1.5);
    }
    settle_asleep(&mut w, &lake, 64);
    add_on_top(&mut w, 7, 0, 0.004);
    substep(&mut w);
    for &(x, z) in &lake {
        let s = surface(&w, x, z);
        assert!((s - 3.501).abs() < SAME, "column {x} stands at {s}; the lake across the seam is at 3.501");
    }
    residual_ok(&w, "across the seam");
}

/// **A sleeping lake beside a flooded cave keeps level with it.** Lake columns 1..=4 (floor row
/// 2, surface 3.5); column 5 is a cave: rock floor row 1, void rows 2..=4 under a roof at
/// rows 5..=6, flooded to 3.5 through its open face to column 4 (the local exchange's face:
/// one side roofed). All asleep. The lake is then fed 0.002 a substep on column 1 for 100
/// substeps (shared over the pool, a member never off its mean by `POOL`) and left 400; an
/// awake twin (sleep off: the rule before sleeping water) gets the same feed. The cave must
/// follow as it does awake (there it takes ~0.039 of the 0.04 a level body would give it),
/// and every column stand where the awake one does to within the still head's reach over the
/// 5 faces (`5 * WAKE * STILL`). Defect caught: a pool's shared rise that never reaches the
/// water under a roof beside it (the members absorb their drift, so the exchange never looks;
/// the edge check sees only the dry roof over the cave): the lake piles up, the cave stays.
#[test]
fn a_sleeping_lake_beside_a_flooded_cave_keeps_level_with_it() {
    let mut w = World::empty(cfg(7, 8, 1, lake_sleep(POOL)));
    wall(&mut w, 0, 0);
    wall(&mut w, 6, 0);
    for x in 1..=5 {
        rock(&mut w, x, 0, 1..=1);
    }
    rock(&mut w, 5, 0, 5..=6);
    for x in 1..=5 {
        pour(&mut w, x, 0, 2, 1.5);
    }
    let lake = strip(1, 5);
    settle_asleep(&mut w, &lake, 64);
    let mut awake = w.clone();
    awake.set_water_sleep(WaterSleep { enabled: false, ..lake_sleep(POOL) });
    for s in 0..500 {
        for v in [&mut w, &mut awake] {
            if s < 100 {
                add_on_top(v, 1, 0, 0.002);
            }
            substep(v);
        }
    }
    let rise = |v: &World| surface(v, 5, 0) - 3.5;
    assert!(rise(&awake) > 0.03, "fixture: the awake cave rose only {}", rise(&awake));
    for x in 1..=5 {
        let (a, b) = (surface(&w, x, 0), surface(&awake, x, 0));
        assert!((a - b).abs() <= 5.0 * WAKE * STILL, "column {x} stands at {a} asleep, {b} awake (5 is the cave)");
    }
    residual_ok(&w, "beside the cave");
}

/// **Digging a channel out of a sleeping lake wakes all of it and it drains.** Lake 1..=5
/// (floor row 2, surface 3.5) asleep behind a rock dam (column 6, rock to row 6); 7..=12 a dry
/// basin on the same floor. The dam is dug out to the floor (rows 2..=6 to air): the water
/// spreads over 12 columns, 7.5 cells over 12, so one level at 2.625, give or take the
/// retention and film the dry floor keeps (which only lowers the lake's share: under 0.015 a
/// column). 1600 substeps (400 ticks) later every column, the dam's far side and the lake's far
/// end (column 1, four columns from the edit) alike, must stand within 0.02 of 2.625. Defect
/// caught: the edit waking only its own and its neighbours' columns while the rest of the pool
/// stays asleep, dormant and full (column 1 left near 3.5, a cliff of water in the lake).
#[test]
fn digging_a_channel_out_of_a_sleeping_lake_wakes_it_and_it_drains() {
    let mut w = World::empty(cfg(14, 8, 1, lake_sleep(POOL)));
    wall(&mut w, 0, 0);
    wall(&mut w, 13, 0);
    for x in 1..=12 {
        rock(&mut w, x, 0, 1..=1);
    }
    rock(&mut w, 6, 0, 2..=6);
    for x in 1..=5 {
        pour(&mut w, x, 0, 2, 1.5);
    }
    settle_asleep(&mut w, &strip(1, 5), 64);
    let start = free_total(&w);
    for y in 2..=6 {
        w.apply(Command::SetMaterial { x: 6, y, z: 0, material: Material::Air });
    }
    for _ in 0..1600 {
        substep(&mut w);
    }
    for x in 1..=12 {
        let s = surface(&w, x, 0);
        assert!((s - 2.625).abs() <= 0.02, "column {x} stands at {s} after the dig; the drained level is 2.625");
    }
    assert!((free_total(&w) - start).abs() < 1e-11);
    residual_ok(&w, "after the dig");
}

/// **A still face moves water without waking a sleeper; the wake waits for the wake factor.**
/// Pools off (so a drift makes the exchange look), two asleep columns 1 and 2 (floor row 2,
/// surface 3.5). Column 1 is lifted by `d`. At d = 1.5 `STILL` (over the still head, under
/// `WAKE` times it) its face to column 2 moves water but both stay asleep for 20 substeps,
/// and the head between them falls; at d = 3 `STILL` (past `WAKE` times it) column 1 wakes in
/// its first substep; and with `wake_factor` 1, 1.5 `STILL` wakes it too (the factor is what
/// the wake waits for). Defects caught: a still face that moves nothing (the head stands for
/// ever), still water that wakes a sleeper (no hysteresis: a lake flickering awake), a wake
/// threshold that ignores the factor.
#[test]
fn a_still_face_moves_water_and_wakes_nobody_until_the_wake_factor() {
    for (lift, factor, wakes) in [(1.5 * STILL, WAKE, false), (3.0 * STILL, WAKE, true), (1.5 * STILL, 1.0, true)] {
        let sleep = WaterSleep { wake_factor: factor, ..lake_sleep(0.0) };
        let mut w = World::empty(cfg(4, 6, 1, sleep));
        wall(&mut w, 0, 0);
        wall(&mut w, 3, 0);
        for x in 1..=2 {
            rock(&mut w, x, 0, 1..=1);
            pour(&mut w, x, 0, 2, 1.5);
        }
        settle_asleep(&mut w, &strip(1, 2), 64);
        add_on_top(&mut w, 1, 0, lift);
        substep(&mut w);
        let label = format!("lift {lift:e}, wake factor {factor}");
        if wakes {
            assert!(!asleep(&w, 1, 0), "{label}: column 1 slept through a face past the wake threshold");
            continue;
        }
        for s in 0..20 {
            assert!(asleep(&w, 1, 0) && asleep(&w, 2, 0), "{label}: a still face woke a sleeper at substep {s}");
            substep(&mut w);
        }
        let head = surface(&w, 1, 0) - surface(&w, 2, 0);
        assert!(head.abs() < 0.9 * lift, "{label}: the head stands at {head:e}; the still face moved no water");
        residual_ok(&w, &label);
    }
}

const VOXEL_M: f64 = 0.125;
const LAKE_DEPTH: f64 = 0.125; // 15.625 mm
const STILL_HEAD_ARMS: [f64; 2] = [1e-4, 4e-4];

fn slow_lake(still_head: f64, enabled: bool, intake: f64, width: u32) -> World {
    let mut c = cfg(width, 6, 1, WaterSleep {
        enabled,
        still_head_cells: still_head,
        ..lake_sleep(POOL)
    });
    c.voxel_m = VOXEL_M;
    c.film_retention_rock_m = 0.0;
    c.film_retention_soil_m = 0.0;
    c.film_hold_m = 0.0;
    c.free_flow_deadband = 1e-4;
    c.pipes.stop_m2_per_s = 1e-6;
    c.spring_k_m2_per_s = 0.0;
    c.aquifer_porosity = 0.35;
    c.lake_drain_m2_per_s = intake;
    c.outlet_m3_per_s = 0.0;
    let mut w = World::empty(c);
    w.set_water_backend(crate::WaterBackend::Cpu);
    wall(&mut w, 0, 0);
    wall(&mut w, 3, 0);
    rock(&mut w, 1, 0, 1..=1);
    rock(&mut w, 2, 0, 1..=1);
    w
}

fn fill_slow_lake(w: &mut World, x: i64, y: u32, fills: f64) {
    let volume_m3 = fills * w.config.voxel_volume();
    let got = w.apply(Command::AddWater { x, y, z: 0, volume_m3 });
    assert_eq!(got, volume_m3);
}

#[test]
fn a_slow_floor_drain_empties_a_sleeping_lake_on_time() {
    const INTAKE: f64 = 3e-4; // m²/s, one small grate spanning the two floor cells
    let run = |still_head, enabled| {
        let mut w = slow_lake(still_head, enabled, INTAKE, 4);
        for x in 1..=2 {
            fill_slow_lake(&mut w, x, 2, LAKE_DEPTH);
        }
        if enabled {
            settle_asleep(&mut w, &strip(1, 2), 64);
        }
        w.lake_drain = vec![(1, 2, 0), (2, 2, 0)];
        let area = 2.0 * w.config.cell_area();
        let depth = LAKE_DEPTH * VOXEL_M;
        let max_table = w.config.aquifer_head_m(w.aquifer_m3 + area * depth);
        let min_flow = INTAKE * (2.0 * VOXEL_M - max_table);
        // A wake step is WAKE * still_head / LAKE_DEPTH of the starting depth. Allow
        // enough whole ticks to drain that fraction at the minimum flow (floor head
        // against a table holding all the drained water).
        let allowed_ticks = (WAKE * still_head / LAKE_DEPTH * area * depth / (min_flow * crate::DT)).ceil() as usize;
        for tick in 1usize..=300 {
            w.step_with(1);
            residual_ok(&w, "slow floor drain");
            if free_total(&w) == 0.0 {
                return (tick, allowed_ticks);
            }
        }
        panic!("still head {still_head}: after 300 ticks the lake holds {} cells", free_total(&w));
    };
    for still_head in STILL_HEAD_ARMS {
        let (awake_ticks, _) = run(still_head, false);
        let (asleep_ticks, allowed_ticks) = run(still_head, true);
        println!("still head {still_head}: drained in {asleep_ticks} ticks asleep and {awake_ticks} awake, allowance {allowed_ticks} ticks");
        assert!(asleep_ticks.abs_diff(awake_ticks) <= allowed_ticks);
    }
}

/// **The same race with the floor drain on every water step** (SIM3X-LAKE test pass). With
/// seepage batched once a slow period, both arms above can finish only on a seepage tick, so
/// their finish ticks differ by 0 or a whole period and a sleeping lake that lags by less
/// than the last call's slack passes the one-tick allowance unseen. At `slow_water_every` 1
/// (the every-step rule) the drain draws every tick, as the test was written for, and the
/// one-tick allowance means what it says again.
#[test]
fn a_slow_floor_drain_empties_a_sleeping_lake_on_time_drawing_every_step() {
    const INTAKE: f64 = 3e-4;
    let run = |still_head, enabled| {
        let mut w = slow_lake(still_head, enabled, INTAKE, 4);
        w.config.slow_water_every = 1;
        for x in 1..=2 {
            fill_slow_lake(&mut w, x, 2, LAKE_DEPTH);
        }
        if enabled {
            settle_asleep(&mut w, &strip(1, 2), 64);
        }
        w.lake_drain = vec![(1, 2, 0), (2, 2, 0)];
        let area = 2.0 * w.config.cell_area();
        let depth = LAKE_DEPTH * VOXEL_M;
        let max_table = w.config.aquifer_head_m(w.aquifer_m3 + area * depth);
        let min_flow = INTAKE * (2.0 * VOXEL_M - max_table);
        let allowed_ticks = (WAKE * still_head / LAKE_DEPTH * area * depth / (min_flow * crate::DT)).ceil() as usize;
        for tick in 1usize..=300 {
            w.step_with(1);
            residual_ok(&w, "slow floor drain, every step");
            if free_total(&w) == 0.0 {
                return (tick, allowed_ticks);
            }
        }
        panic!("still head {still_head}: after 300 ticks the lake holds {} cells", free_total(&w));
    };
    for still_head in STILL_HEAD_ARMS {
        let (awake_ticks, _) = run(still_head, false);
        let (asleep_ticks, allowed_ticks) = run(still_head, true);
        println!("every step, still head {still_head}: drained in {asleep_ticks} ticks asleep and {awake_ticks} awake, allowance {allowed_ticks} ticks");
        assert!(asleep_ticks.abs_diff(awake_ticks) <= allowed_ticks);
    }
}

#[test]
fn a_slow_inflow_and_matching_draw_hold_the_lake_level() {
    const RATE: f64 = 1.0 / 32768.0; // cells per tick, about 0.0038 mm per column per tick
    for still_head in STILL_HEAD_ARMS {
        let mut w = slow_lake(still_head, true, 0.0, 4);
        for x in 1..=2 {
            fill_slow_lake(&mut w, x, 2, LAKE_DEPTH);
        }
        settle_asleep(&mut w, &strip(1, 2), 64);
        let volume = RATE * w.config.voxel_volume();
        let source = w.config.index(1, 2, 0);
        let sink = w.config.index(2, 2, 0);
        let mut max_error = 0.0f64;
        for _ in 0..1024 {
            assert_eq!(super::add_free(&mut w, source, volume), volume);
            assert_eq!(super::take_free(&mut w, sink, volume), volume);
            step(&mut w, 1);
            for x in 1..=2 {
                let error = (column(&w, x, 0) - LAKE_DEPTH).abs();
                assert!(error <= WAKE * still_head, "still head {still_head}, column {x}, error {error} cells");
                max_error = max_error.max(error);
            }
            residual_ok(&w, "balanced slow inflow and drain");
        }
        println!("still head {still_head}: maximum level error {} mm in 1024 ticks", max_error * VOXEL_M * 1000.0);
    }
}

#[test]
fn a_slow_seep_crosses_a_sill_after_the_wake_head_is_reached() {
    const FEED: f64 = 1.0 / 16384.0; // cells per tick, exactly representable
    for still_head in STILL_HEAD_ARMS {
        let mut w = slow_lake(still_head, true, 0.0, 6);
        rock(&mut w, 2, 0, 2..=2); // the sill is flush with the full cell to its left
        wall(&mut w, 5, 0);
        rock(&mut w, 4, 0, 1..=1);
        fill_slow_lake(&mut w, 1, 2, 1.0);
        fill_slow_lake(&mut w, 4, 2, 1.0 / 16.0); // isolated reservoir feeding the seep
        settle_asleep(&mut w, &[(1, 0)], 64);
        let total = free_total(&w);
        let reservoir = w.config.index(4, 2, 0);
        let intake = w.config.index(1, 3, 0);
        let volume = FEED * w.config.voxel_volume();
        let first_wake = (WAKE * still_head / FEED).floor() as usize + 1;
        let mut crossed = None;
        for tick in 1..=first_wake + 1 {
            assert_eq!(super::take_free(&mut w, reservoir, volume), volume);
            assert_eq!(super::add_free(&mut w, intake, volume), volume);
            assert_eq!(free_total(&w), total);
            for _ in 0..w.config.water_substeps {
                substep(&mut w);
                assert_eq!(free_total(&w), total, "still head {still_head}, tick {tick}");
                if column(&w, 2, 0) > 0.0 {
                    crossed.get_or_insert(tick);
                }
            }
            if tick < first_wake {
                assert!(asleep(&w, 1, 0));
                assert_eq!(column(&w, 2, 0), 0.0);
            } else if tick == first_wake {
                assert!(!asleep(&w, 1, 0), "the seep crossed the wake head without waking");
            }
        }
        let crossed = crossed.expect("water never crossed the sill");
        assert!((first_wake..=first_wake + 1).contains(&crossed));
        println!("still head {still_head}: woke on tick {first_wake} at {} mm, crossed on tick {crossed}, mass exact", first_wake as f64 * FEED * VOXEL_M * 1000.0);
    }
}

