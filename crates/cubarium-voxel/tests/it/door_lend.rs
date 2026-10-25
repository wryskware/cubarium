//! DOOR-ROUTE independent pass: **a read copy reads doors as its live world does**.
//! `World::take_readable_from` copies the terrain either cell by cell (the edits since the
//! copy's terrain) or whole; through either, the copy's door-open view
//! (`VoxelView::doors_open`) must answer by `Material::blocks(true)` and its own view by
//! `blocks(false)` — the first door in a door-free world, that door made a wall, and the door
//! taken away. Expectations are read off the copy's materials cell by cell (the definition), and
//! the copy's materials are checked against the live world's.

use cubarium_voxel::{Command, Config, Material, VoxelView, WaterLend, World};

fn reads_as(view: &VoxelView<'_>, passes_doors: bool, what: &str) {
    let c = view.config;
    for z in 0..c.depth {
        for x in 0..c.width {
            let xi = i64::from(x);
            for y in 0..c.height {
                let b = |y: u32| view.material_at(xi, y, z).blocks(passes_doors);
                assert_eq!(view.is_solid(xi, y, z), b(y), "{what}: solid at ({x}, {y}, {z})");
                assert_eq!(view.is_support(xi, y, z), y + 1 < c.height && b(y) && !b(y + 1), "{what}: support at ({x}, {y}, {z})");
            }
        }
    }
}

fn copy_reads_like(live: &World, copy: &World, what: &str) {
    assert!(live.view().material == copy.view().material, "{what}: the copy holds the live terrain");
    reads_as(&copy.view(), false, &format!("{what}, copy"));
    reads_as(&copy.view().doors_open(), true, &format!("{what}, copy doors open"));
}

fn set(w: &mut World, x: u32, y: u32, z: u32, m: Material) {
    w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: m });
}

#[test]
fn a_read_copy_reads_doors_as_its_live_world_does() {
    // `whole`: a fresh lend every time, so nothing ties the copy to the live world's record and
    // the terrain is copied whole; otherwise one lend, cell by cell.
    for whole in [false, true] {
        let mut live = World::empty(Config { width: 6, depth: 4, height: 10, rain_m_per_s: 0.0, evaporation_m_per_s: 0.0, initial_aquifer_head_m: 0.0, ..Config::default() });
        for z in 0..4 {
            for x in 0..6 {
                set(&mut live, x, 0, z, Material::Bedrock);
                set(&mut live, x, 1, z, Material::Rock);
            }
        }
        live.step_with(1);
        let mut copy = live.clone();
        let mut lend = WaterLend::default();
        copy.take_readable_from(&mut live, &mut lend);
        live.restore_water_from(&copy, &mut lend, 1);
        assert!(!copy.view().may_hold_doors(), "the copy starts door-free");
        for (k, m) in [Material::Door, Material::StoneWall, Material::Door, Material::Air].into_iter().enumerate() {
            for y in 2..5 {
                set(&mut live, 2, y, 1, m);
            }
            live.step_with(1);
            if whole {
                lend = WaterLend::default();
            }
            copy.take_readable_from(&mut live, &mut lend);
            live.restore_water_from(&copy, &mut lend, 1);
            copy_reads_like(&live, &copy, &format!("whole {whole}, edit {k} ({m:?})"));
        }
    }
}
