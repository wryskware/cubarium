//! Independent sleeping-water/pipe-shortcut contracts. Every hydraulic knob used by
//! these small basins is explicit; comparisons use the configured deadband, not a hash.
use cubarium_voxel::water::{evaporate, exchange, fall, infiltrate};
use cubarium_voxel::{Command, Config, DT, Material, Pipes, Topology, WaterSleep, World};

const DEADBAND: f64 = 1e-4;
const BOOKS: f64 = 1e-9;
const REST: u32 = 4;
const SUBSTEPS: u32 = 4;
// About 250 ticks with settling stays within the few-hundred-tick budget.
const TICKS: usize = 240;

fn config(sleep: bool, width: u32, depth: u32) -> Config {
    Config {
        width,
        depth,
        height: 7,
        voxel_m: 1.0,
        seed: 31,
        topology: if depth == 1 {
            Topology::Ring
        } else {
            Topology::Torus
        },
        water_substeps: SUBSTEPS,
        free_flow_deadband: DEADBAND,
        free_transfer_cap: 0.0,
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        water_sleep: WaterSleep {
            enabled: sleep,
            eps: DEADBAND / 16.0,
            rest_substeps: REST,
            still_head_cells: DEADBAND,
            still_speed_m_per_s: 1e-3,
            wake_factor: 1.0,
            pool_wake_cells: 4.0 * DEADBAND,
        },
        pipes: Pipes {
            enabled: true,
            manning_rock: 0.035,
            manning_soil: 0.03,
            cfl: 0.7,
            max_steps: 16,
            theta: 1.0,
            froude_max: 0.0,
            damping_per_s: 2.0,
            damping_depth_m: 0.05,
            spring_pool_columns: 1,
            stop_m2_per_s: 1e-6,
        },
        ..Config::default()
    }
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

fn add(w: &mut World, x: i64, y: u32, z: u32, volume: f64) {
    let got = w.apply(Command::AddWater {
        x,
        y,
        z,
        volume_m3: volume,
    });
    assert!(
        (got - volume).abs() < BOOKS,
        "fixture refused water at {x},{y},{z}"
    );
}

fn packed(w: &mut World, x: i64, from: u32, z: u32, volume: f64) {
    let mut left = volume;
    for y in from..w.config().height {
        let give = left.min(1.0);
        if give <= 0.0 {
            break;
        }
        add(w, x, y, z, give);
        left -= give;
    }
    assert!(left < BOOKS);
}

fn column(w: &World, x: i64, z: u32) -> f64 {
    (0..w.config().height)
        .map(|y| w.view().free_at(x, y, z))
        .sum()
}

fn books(w: &World, context: &str) {
    let v = w.view();
    assert!(
        v.water_residual().abs() < BOOKS,
        "{context}: stored residual {}",
        v.water_residual()
    );
    assert!(
        v.atmosphere_residual().abs() < BOOKS,
        "{context}: atmosphere residual {}",
        v.atmosphere_residual()
    );
    assert!(
        (v.total_water_m3() - v.ledger.expected_total()).abs() < BOOKS,
        "{context}: total water differs from ledger"
    );
}

fn step(w: &mut World) {
    fall(w, 1);
    exchange(w, 1);
    books(w, "substep");
}

fn asleep(w: &World, x: i64, z: u32) -> bool {
    w.water_column_asleep(z as usize * w.config().width as usize + x as usize)
}

fn settle(w: &mut World, wet: &[(i64, u32)]) {
    for _ in 0..4 * REST {
        step(w);
        if wet.iter().all(|&(x, z)| asleep(w, x, z)) {
            step(w); // Give fresh sleepers a substep to join their pool.
            assert!(wet.iter().all(|&(x, z)| asleep(w, x, z)));
            return;
        }
    }
    panic!("level fixture never slept: {:?}", w.water_sleep_stats());
}

// Two level columns at eta=3.5. Column 3 is a dry, higher sill: supported
// open stacks and the dry receiver have no local faces, so pipes own their work.
fn basin(sleep: bool) -> World {
    let mut w = World::empty(config(sleep, 5, 1));
    for x in 0..5 {
        for y in 1..7 {
            let solid = x == 0 || x == 4 || y == 1 || (x == 3 && y <= 3);
            if solid {
                set(&mut w, x, y, 0, Material::Bedrock);
            }
        }
    }
    for x in 1..=2 {
        packed(&mut w, x, 2, 0, 1.5);
    }
    w
}

fn compare(a: &World, b: &World, label: &str) {
    for (i, (&x, &y)) in a.view().free.iter().zip(b.view().free).enumerate() {
        assert!(
            (x - y).abs() <= a.config().free_flow_deadband,
            "{label}: cell {i} sleep={x:.12} awake={y:.12}, difference {} exceeds deadband",
            (x - y).abs()
        );
    }
    books(a, label);
    books(b, label);
}

fn finish_pair(a: &mut World, b: &mut World, label: &str) {
    for _ in 0..TICKS {
        for _ in 0..SUBSTEPS {
            step(a);
            step(b);
        }
    }
    compare(a, b, label);
}

#[test]
fn sleeping_lake_really_skips_exchange() {
    let mut w = basin(true);
    settle(&mut w, &[(1, 0), (2, 0)]);
    let before = w.water_sleep_stats();
    let water = w.view().free.to_vec();
    for _ in 0..12 {
        step(&mut w);
    }
    let after = w.water_sleep_stats();
    assert_eq!(after.asleep - before.asleep, 24);
    assert_eq!(
        after.measured, before.measured,
        "resting water still measured"
    );
    assert_eq!(
        after.looked, before.looked,
        "resting water still makes exchange proposals"
    );
    assert_eq!(after.moved, before.moved);
    assert_eq!(after.wakes, before.wakes);
    assert_eq!(
        after.skipped_cells - before.skipped_cells,
        after.wet_cells - before.wet_cells
    );
    assert!(after.skipped_cells > before.skipped_cells);
    assert_eq!(w.view().free, water, "resting lake creeps");
}

#[test]
fn mass_survives_sleep_wake_and_pore_transfers() {
    let mut w = basin(true);
    // A separate soil bucket and aquifer make free-only mass checks insufficient.
    set(&mut w, 4, 1, 0, Material::Soil);
    set(&mut w, 4, 2, 0, Material::Air);
    add(&mut w, 4, 2, 0, 0.2);
    infiltrate(&mut w, DT, 1);
    assert!(
        w.view().stored_m3() - w.view().free.iter().sum::<f64>() > 0.0,
        "fixture has no pore water"
    );
    w.apply(Command::ChargeAquifer { volume_m3: 0.3 });
    settle(&mut w, &[(1, 0), (2, 0)]);
    let before = w.water_sleep_stats();
    let initial = w.view().total_water_m3();
    let mut delivered = 0.0;
    for tick in 0..TICKS {
        if tick == 0 || tick == 80 || tick == 160 {
            let sign = if tick == 80 { -1.0 } else { 1.0 };
            let command = if sign > 0.0 {
                Command::AddWater {
                    x: 1,
                    y: 3,
                    z: 0,
                    volume_m3: 20.0 * DEADBAND,
                }
            } else {
                Command::RemoveWater {
                    x: 1,
                    y: 3,
                    z: 0,
                    volume_m3: 20.0 * DEADBAND,
                }
            };
            delivered += w.apply(command);
        }
        for _ in 0..SUBSTEPS {
            infiltrate(&mut w, DT / f64::from(SUBSTEPS), 1);
            step(&mut w);
            assert!(
                (w.view().total_water_m3() - initial - delivered).abs() < BOOKS,
                "tick {tick}: physical mass changed across sleep/wake"
            );
        }
    }
    let after = w.water_sleep_stats();
    assert!(
        after.wakes - before.wakes >= 3,
        "disturbances did not wake water"
    );
    assert!(after.sleeps > before.sleeps, "lake never returned to sleep");
}

#[test]
fn pour_onto_or_beside_and_rain_wake_lake() {
    for disturbance in ["onto", "beside", "rain"] {
        let (mut a, mut b) = (basin(true), basin(false));
        settle(&mut a, &[(1, 0), (2, 0)]);
        let wakes = a.water_sleep_stats().wakes;
        let far = column(&a, 2, 0);
        for w in [&mut a, &mut b] {
            match disturbance {
                "onto" => add(w, 1, 3, 0, 0.4),
                "beside" => add(w, 3, 4, 0, 0.6),
                _ => {
                    assert!(w.apply(Command::RainPulse { volume_m3: 0.6 }) > 0.0);
                }
            }
        }
        finish_pair(&mut a, &mut b, disturbance);
        assert!(
            a.water_sleep_stats().wakes > wakes,
            "{disturbance}: never woke"
        );
        assert!(
            column(&a, 2, 0) > far + 10.0 * DEADBAND,
            "{disturbance}: far column received no water"
        );
    }
}

#[test]
fn digging_wall_or_floor_drains_sleeping_lake() {
    for floor in [false, true] {
        let (mut a, mut b) = (basin(true), basin(false));
        // Before the cut the wall reaches the roof, or the pond sits on row 1.
        if !floor {
            for w in [&mut a, &mut b] {
                for y in 4..7 {
                    set(w, 3, y, 0, Material::Bedrock);
                }
            }
        }
        settle(&mut a, &[(1, 0), (2, 0)]);
        let wakes = a.water_sleep_stats().wakes;
        for w in [&mut a, &mut b] {
            if floor {
                set(w, 1, 1, 0, Material::Air);
            } else {
                for y in 2..=3 {
                    set(w, 3, y, 0, Material::Air);
                }
            }
        }
        finish_pair(&mut a, &mut b, if floor { "floor" } else { "breach" });
        let receiver = if floor {
            a.view().free_at(1, 1, 0)
        } else {
            column(&a, 3, 0)
        };
        assert!(receiver > 0.5, "cut receiver stayed dry: {receiver}");
        assert!(
            a.water_sleep_stats().wakes > wakes,
            "terrain edit never woke water"
        );
        assert!(
            column(&a, 2, 0) < 1.5 - 10.0 * DEADBAND,
            "pond did not drain"
        );
    }
}

#[test]
fn evaporation_of_shallow_edge_wakes_deeper_water() {
    let build = |sleep| {
        let mut c = config(sleep, 5, 1);
        c.evaporation_m_per_s = 0.04 / DT;
        let mut w = World::empty(c);
        for x in [0, 3, 4] {
            for y in 1..7 {
                set(&mut w, x, y, 0, Material::Bedrock);
            }
        }
        set(&mut w, 1, 1, 0, Material::Bedrock);
        for y in 1..=2 {
            set(&mut w, 2, y, 0, Material::Bedrock);
        }
        // A roof protects the deeper side from evaporation; the shallow sky edge dries.
        set(&mut w, 1, 6, 0, Material::Bedrock);
        packed(&mut w, 1, 2, 0, 1.02);
        packed(&mut w, 2, 3, 0, 0.02);
        w
    };
    let (mut a, mut b) = (build(true), build(false));
    settle(&mut a, &[(1, 0), (2, 0)]);
    let wakes = a.water_sleep_stats().wakes;
    // A neighbour drying out must invalidate sleep even after it leaves the wet set.
    evaporate(&mut a);
    evaporate(&mut b);
    assert_eq!(
        column(&a, 2, 0),
        0.0,
        "evaporation did not dry the shallow edge"
    );
    let deep = column(&a, 1, 0);
    finish_pair(&mut a, &mut b, "evaporated shallow edge");
    assert!(
        a.water_sleep_stats().wakes > wakes,
        "edge dried without a wake"
    );
    assert!(
        column(&a, 2, 0) > DEADBAND,
        "deep water never refilled the dry edge"
    );
    assert!(
        column(&a, 1, 0) < deep - DEADBAND,
        "deeper water remained stranded"
    );
}

#[test]
fn torus_x_and_z_seams_wake_as_one_lake() {
    // Two-column basins isolate each seam: the only route to the other half is
    // across that seam, in both flow directions. Translating them removes the seam.
    for axis in [0, 1] {
        for reverse in [false, true] {
            let build = |wrapped: bool, sleep| {
                let mut c = config(sleep, 5, 5);
                // Isolate neighbour wakes: pool-wide sharing must not rescue a broken seam.
                c.water_sleep.pool_wake_cells = 0.0;
                let mut w = World::empty(c);
                let pair = if wrapped { [4, 0] } else { [1, 2] };
                for z in 0..5 {
                    for x in 0..5 {
                        for y in 1..7 {
                            let open = if axis == 0 {
                                z == 2 && pair.contains(&x)
                            } else {
                                x == 2 && pair.contains(&z)
                            };
                            if !open || y == 1 {
                                set(&mut w, x as i64, y, z, Material::Bedrock);
                            }
                        }
                    }
                }
                let coords: Vec<_> = pair
                    .iter()
                    .map(|&v| if axis == 0 { (v as i64, 2) } else { (2, v) })
                    .collect();
                for &(x, z) in &coords {
                    packed(&mut w, x, 2, z, 1.5);
                }
                (w, coords)
            };
            let (mut seam, sc) = build(true, true);
            let (mut interior, ic) = build(false, true);
            let (mut awake, _) = build(true, false);
            settle(&mut seam, &sc);
            settle(&mut interior, &ic);
            let source = usize::from(reverse);
            let target = 1 - source;
            let wakes = seam.water_sleep_stats().wakes;
            for (w, c) in [(&mut seam, &sc), (&mut interior, &ic), (&mut awake, &sc)] {
                add(w, c[source].0, 3, c[source].1, 0.4);
            }
            // A missing wake on one side must fail before any later pool rebuild
            // or another disturbance can accidentally rescue the seam.
            for _ in 0..8 {
                step(&mut seam);
                step(&mut interior);
                step(&mut awake);
            }
            assert!(
                !asleep(&seam, sc[target].0, sc[target].1),
                "axis {axis}, reverse {reverse}: seam neighbour stayed asleep"
            );
            assert!(seam.water_sleep_stats().wakes - wakes >= 2);
            for _ in 0..(TICKS * SUBSTEPS as usize - 8) {
                step(&mut seam);
                step(&mut interior);
                step(&mut awake);
            }
            compare(&seam, &awake, "torus seam vs sleep off");
            for k in 0..2 {
                let (s, i) = (
                    column(&seam, sc[k].0, sc[k].1),
                    column(&interior, ic[k].0, ic[k].1),
                );
                assert!((s - i).abs() < BOOKS, "axis {axis}: seam {s}, interior {i}");
            }
            assert!(column(&seam, sc[target].0, sc[target].1) > 1.5 + DEADBAND);
        }
    }
}

#[test]
fn residual_above_deadband_cannot_sleep_or_creep() {
    let (mut a, mut b) = (basin(true), basin(false));
    // Start just above the permitted resting difference, with no initial momentum.
    add(&mut a, 1, 3, 0, 8.0 * DEADBAND);
    add(&mut b, 1, 3, 0, 8.0 * DEADBAND);
    let mut slept = false;
    for tick in 0..TICKS {
        for _ in 0..SUBSTEPS {
            step(&mut a);
            step(&mut b);
            if asleep(&a, 1, 0) && asleep(&a, 2, 0) {
                let head = (column(&a, 1, 0) - column(&a, 2, 0)).abs();
                assert!(
                    head <= a.config().free_flow_deadband,
                    "tick {tick}: entered sleep with residual head {head} above deadband"
                );
                slept = true;
            }
        }
    }
    assert!(slept, "near-level lake never slept");
    compare(&a, &b, "near-deadband relaxation");
    let at_rest = a.view().free.to_vec();
    for _ in 0..16 {
        step(&mut a);
    }
    for (i, (&x, &y)) in a.view().free.iter().zip(&at_rest).enumerate() {
        assert!((x - y).abs() <= DEADBAND, "sleeping cell {i} creeps");
    }
}
