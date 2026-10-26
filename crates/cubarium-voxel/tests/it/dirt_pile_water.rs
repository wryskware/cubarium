//! DIRT-PILE: **rain and standing water never enter a covered dirt pile** (Wrysk, 2026-10-25: "a
//! dirt pile they cover so that ... it doesnt get soggy"). A pile reads its own water row
//! (`[world.materials.dirt_pile]`): sealed, a pool over a pile floor and rain on a pile leave
//! its cells without pore water while the soil beside them soaks, and every drop stays in the
//! books; given soil's row instead, the same pile soaks as soil does (it reads its own row, not
//! a hard-coded rule).

use cubarium_voxel::{Command, Config, Material, MaterialProps, Materials, World};

fn quiet(width: u32, depth: u32, height: u32, materials: Materials, rain_m_per_s: f64) -> World {
    World::empty(Config {
        width,
        depth,
        height,
        rain_m_per_s,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        materials,
        ..Config::default()
    })
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

/// A 6 × 3 world: bedrock, soil at y = 1, and a pile two cells high at x = 2..=3 (y = 2, 3);
/// half a cell of water poured on every column's top, then `ticks` steps (with `rain`): the
/// pile's pore water, the soil's beside it (x = 5), and the worst water residual.
fn wetted(materials: Materials, rain: f64, ticks: u32) -> (f64, f64, f64) {
    let (w_, d_) = (6u32, 3u32);
    let mut w = quiet(w_, d_, 8, materials, rain);
    for z in 0..d_ {
        for x in 0..i64::from(w_) {
            set(&mut w, x, 0, z, Material::Bedrock);
            set(&mut w, x, 1, z, Material::Soil);
        }
        for x in 2..=3 {
            set(&mut w, x, 2, z, Material::DirtPile);
            set(&mut w, x, 3, z, Material::DirtPile);
        }
    }
    let v = w.config().voxel_volume();
    for z in 0..d_ {
        for x in 0..i64::from(w_) {
            let top = if (2..=3).contains(&x) { 4 } else { 2 };
            w.apply(Command::AddWater { x, y: top, z, volume_m3: 0.5 * v });
        }
    }
    let mut worst: f64 = 0.0;
    let mut pile = 0.0f64;
    for _ in 0..ticks {
        w.step();
        worst = worst.max(w.view().water_residual().abs());
        let view = w.view();
        let now: f64 = (0..d_).flat_map(|z| (2..=3).flat_map(move |x| (2..=3).map(move |y| (x, y, z)))).map(|(x, y, z)| view.pore_water_m3(x, y, z)).sum();
        pile = pile.max(now);
    }
    let view = w.view();
    let soil: f64 = (0..d_).map(|z| view.pore_water_m3(5, 1, z)).sum();
    (pile, soil, worst)
}

#[test]
fn a_sealed_pile_takes_no_water_while_the_soil_beside_it_soaks() {
    let sealed = Materials { dirt_pile: MaterialProps::NONE, ..Materials::DEFAULT };
    for rain in [0.0, 1e-4] {
        let (pile, soil, worst) = wetted(sealed, rain, 200);
        assert_eq!(pile, 0.0, "rain {rain}: a sealed pile took pore water");
        assert!(soil > 1e-6, "rain {rain}: the soil beside it took none: the test cannot see soaking ({soil})");
        assert!(worst <= 1e-9, "rain {rain}: water residual reached {worst}");
    }
    // Given soil's row, the same pile soaks: it reads its own row.
    let soaks = Materials { dirt_pile: MaterialProps::SOIL, ..Materials::DEFAULT };
    let (pile, _, worst) = wetted(soaks, 0.0, 200);
    assert!(pile > 1e-6, "a pile given soil's row took no water ({pile})");
    assert!(worst <= 1e-9, "water residual reached {worst}");
}
