//! This fixture uses only APIs present at fab7256e. Run there with
//! RB_JOURNAL_RECORD=/tmp/reference, then here with RB_JOURNAL_REFERENCE=/tmp/reference.
//! The reference is generated for the comparison, never committed as a pinned hash.

use cubarium_voxel::{Command, Config, Material, Pipes, Topology, WaterSleep, World};

fn trace() -> String {
    let mut out = String::new();
    for topology in [Topology::Ring, Topology::Torus] {
        for threads in [1, 3] {
            for pipes in [false, true] {
                let c = Config {
                    width: 32,
                    height: 18,
                    depth: 17,
                    seed: 0x5eed,
                    topology,
                    voxel_m: 0.125,
                    water_substeps: 2,
                    rain_m_per_s: 0.0002,
                    evaporation_m_per_s: 0.00001,
                    closed_water_budget: false,
                    initial_aquifer_head_m: 0.0,
                    free_transfer_cap: 0.25,
                    free_flow_deadband: 0.0001,
                    film_retention_rock_m: 0.0,
                    film_retention_soil_m: 0.0,
                    film_hold_m: 0.0,
                    pipes: Pipes {
                        enabled: pipes,
                        max_steps: 2,
                        ..Pipes::default()
                    },
                    water_sleep: WaterSleep {
                        enabled: true,
                        rest_substeps: 2,
                        ..WaterSleep::default()
                    },
                    ..Config::default()
                };
                let mut w = World::empty(c);
                let mut random = 0x243f_6a88_85a3_08d3u64;
                for tick in 0..12 {
                    random ^= random << 13;
                    random ^= random >> 7;
                    random ^= random << 17;
                    let x = (random % 32) as i64;
                    let z = ((random >> 16) % 17) as u32;
                    w.apply(Command::SetMaterial {
                        x,
                        y: 1,
                        z,
                        material: Material::Soil,
                    });
                    w.apply(Command::AddWater {
                        x,
                        y: 2,
                        z,
                        volume_m3: 0.002,
                    });
                    w.apply(Command::ChargeAquifer {
                        volume_m3: if tick % 2 == 0 { 0.1 } else { -0.07 },
                    });
                    w.step_with(threads);
                    w.apply(Command::WithdrawPore {
                        x,
                        y: 1,
                        z,
                        volume_m3: 1e-5,
                    });
                    if tick % 3 == 2 {
                        w.apply(Command::SetMaterial {
                            x,
                            y: 1,
                            z,
                            material: Material::Air,
                        });
                    }
                    out.push_str(&format!(
                        "{topology:?} {threads} {pipes} {tick} {:016x}\n",
                        w.water_digest()
                    ));
                }
            }
        }
    }
    out
}

#[test]
fn seed_and_commands_match_reference_water_state() {
    let actual = trace();
    if let Ok(path) = std::env::var("RB_JOURNAL_REFERENCE") {
        assert_eq!(
            actual,
            std::fs::read_to_string(path).expect("fresh fab7256e digest trace"),
            "journal build changed simulation values from the reference commit"
        );
    } else {
        assert_eq!(
            actual,
            trace(),
            "the same seed and commands replay identically"
        );
    }
    if let Ok(path) = std::env::var("RB_JOURNAL_RECORD") {
        std::fs::write(path, actual).unwrap();
    }
}
