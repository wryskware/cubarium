//! CISTERN-3: **a lined pit neither seeps out nor takes the ground's water in** (Wrysk,
//! 2026-12-08: "cistern is lined. we can use intial ship supplied \"plastic film\" or \"liner\"
//! for that"). A pit dug into soil, its floor and the cells beside it `Material::Liner`, read its
//! own water row (`[world.materials.liner]`, sealed by default). Every CPU water phase runs
//! (`World::step`: infiltration, drainage, the water table's exchange): water standing in the pit
//! stays in it while soil round it is dry, and while the soil round it is soaked neither the pit
//! nor its liner takes any of that water (water reaches the pit only through the liner's cells);
//! given soil's row instead, the same liner passes water (it reads its own row, not a hard-coded
//! rule).

use cubarium_voxel::{Command, Config, Material, MaterialProps, Materials, World};

const W: u32 = 9;
const D: u32 = 9;
const H: u32 = 12;
/// The soil's top row (bedrock 0, soil 1..=TOP).
const TOP: u32 = 7;
/// The pit's inside: x and z 3..=5, the courses TOP-2..=TOP (three, the top one the ground's).
const IN: std::ops::RangeInclusive<u32> = 3..=5;
const COURSES: std::ops::RangeInclusive<u32> = TOP - 2..=TOP;

fn world(liner: MaterialProps) -> World {
    let mut w = World::empty(Config {
        width: W,
        depth: D,
        height: H,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        materials: Materials { liner, ..Materials::DEFAULT },
        ..Config::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=TOP {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    // The pit dug, then lined: its floor under it, its walls beside it (not the corners).
    for z in IN {
        for x in IN {
            for y in COURSES {
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
            }
            w.apply(Command::SetMaterial { x: i64::from(x), y: *COURSES.start() - 1, z, material: Material::Liner });
        }
    }
    let (lo, hi) = (*IN.start() - 1, *IN.end() + 1);
    for y in COURSES {
        for k in IN {
            for (x, z) in [(lo, k), (hi, k), (k, lo), (k, hi)] {
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Liner });
            }
        }
    }
    // The kerb, one course of stone round the rim, so water standing on the ground cannot run
    // over the rim into the pit (the cistern's own kerb).
    for z in lo..=hi {
        for x in lo..=hi {
            if x == lo || x == hi || z == lo || z == hi {
                w.apply(Command::SetMaterial { x: i64::from(x), y: TOP + 1, z, material: Material::StoneWall });
            }
        }
    }
    w
}

fn inside() -> Vec<(u32, u32, u32)> {
    COURSES.flat_map(|y| IN.flat_map(move |z| IN.map(move |x| (x, y, z)))).collect()
}

fn in_pit(w: &World) -> f64 {
    let v = w.view();
    inside().into_iter().map(|(x, y, z)| v.free_at(i64::from(x), y, z)).sum::<f64>() * w.config().voxel_volume()
}

/// Pore water in the soil round the pit (every soil cell within two cells of the liner), m³.
fn round(w: &World) -> f64 {
    let v = w.view();
    let mut sum = 0.0;
    for y in 1..=TOP {
        for z in 1..D - 1 {
            for x in 1..W - 1 {
                if v.material_at(i64::from(x), y, z) == Material::Soil {
                    sum += v.pore_water_m3(i64::from(x), y, z);
                }
            }
        }
    }
    sum
}

/// The pit filled to its top course's middle, then `ticks` steps: what it holds before and after,
/// the soil's pore water before and after, and the worst water residual.
fn standing(liner: MaterialProps, ticks: u32) -> (f64, f64, f64, f64, f64) {
    let mut w = world(liner);
    let cell = w.config().voxel_volume();
    for (x, y, z) in inside() {
        let share = if y == TOP { 0.5 } else { 1.0 };
        w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: share * cell });
    }
    let (held0, soil0) = (in_pit(&w), round(&w));
    let mut worst: f64 = 0.0;
    for _ in 0..ticks {
        w.step();
        worst = worst.max(w.view().water_residual().abs());
    }
    (held0, in_pit(&w), soil0, round(&w), worst)
}

/// Pore water in the liner's cells, m³.
fn in_liner(w: &World) -> f64 {
    let v = w.view();
    let mut sum = 0.0;
    for y in 0..H {
        for z in 0..D {
            for x in 0..W {
                if v.material_at(i64::from(x), y, z) == Material::Liner {
                    sum += v.pore_water_m3(i64::from(x), y, z);
                }
            }
        }
    }
    sum
}

/// The soil round the pit soaked (a cell and a half of water poured on every column's top outside
/// its kerb, under what the soil holds), then `ticks` steps: the most free water the pit and the most
/// pore water its liner ever held, and the worst residual.
fn soaked(liner: MaterialProps, ticks: u32) -> (f64, f64, f64) {
    let mut w = world(liner);
    let cell = w.config().voxel_volume();
    for z in 0..D {
        for x in 0..W {
            let kerbed = (*IN.start() - 1..=*IN.end() + 1).contains(&x) && (*IN.start() - 1..=*IN.end() + 1).contains(&z);
            if !kerbed {
                w.apply(Command::AddWater { x: i64::from(x), y: TOP + 1, z, volume_m3: 1.5 * cell });
            }
        }
    }
    let (mut most, mut film, mut worst) = (0.0f64, 0.0f64, 0.0f64);
    for _ in 0..ticks {
        w.step();
        most = most.max(in_pit(&w));
        film = film.max(in_liner(&w));
        worst = worst.max(w.view().water_residual().abs());
    }
    (most, film, worst)
}

#[test]
fn a_lined_pit_holds_its_water_and_takes_none_from_the_ground() {
    let ticks = 300;
    let (held0, held, soil0, soil, worst) = standing(MaterialProps::NONE, ticks);
    assert!(held0 > 0.0, "fixture: water in the pit");
    assert!((held0 - held).abs() <= 1e-12 * held0.max(1.0), "the lined pit lost {} m3 of {held0}", held0 - held);
    assert!((soil - soil0).abs() <= 1e-12, "the soil round it gained {} m3 of pore water", soil - soil0);
    assert!(worst <= 1e-9, "water residual reached {worst}");
    let (most, film, worst) = soaked(MaterialProps::NONE, ticks);
    assert_eq!(most, 0.0, "the soaked ground's water came into the lined pit");
    assert_eq!(film, 0.0, "the liner took pore water from the soaked ground");
    assert!(worst <= 1e-9, "water residual reached {worst}");
}

/// The same pit with soil's row for its liner loses its water into the ground: the check above
/// can see seepage, and the liner reads its own row. (The soaked half has no such control: the
/// CPU's soil moves pore water down its own column and through the water table, so the ground's
/// water could only reach the pit through the liner's own pores, which the sealed row closes; the
/// sealed check above asserts the liner never holds any.)
#[test]
fn a_pit_lined_with_soils_row_seeps_out() {
    let ticks = 300;
    let (held0, held, _, soil, _) = standing(MaterialProps::SOIL, ticks);
    assert!(held < held0 - 1e-6, "an unsealed pit kept its water ({held} of {held0}): the test cannot see seepage");
    assert!(soil > 1e-6, "the soil round an unsealed pit took nothing ({soil})");
}
