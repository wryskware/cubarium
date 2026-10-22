//! DOOR-ROUTE (colony P1): **the door-open view** (`VoxelView::doors_open`) answers every
//! solidity query by `Material::blocks(true)` — a door void, every other cell as it is — and
//! the world's view by `blocks(false)`, through every edit (Air -> Door -> Wall -> Door -> Air),
//! a save and load (the bits rebuilt from the materials), and on a world too tall for column
//! bits (the direct test). Expectations are read off the materials cell by cell, the
//! definition, not off the bits.

use cubarium_voxel::{Command, Config, Material, VoxelView, World};

fn set(w: &mut World, x: u32, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
}

/// A `4 × 4` floor of rock `height` tall, a door post and a wall post on it, stepped once.
fn posts(height: u32) -> World {
    let mut w = World::empty(Config { width: 4, depth: 4, height, rain_m_per_s: 0.0, evaporation_m_per_s: 0.0, initial_aquifer_head_m: 0.0, ..Config::default() });
    for z in 0..4 {
        for x in 0..4 {
            set(&mut w, x, 0, z, Material::Bedrock);
            set(&mut w, x, 1, z, Material::Rock);
        }
    }
    for y in 2..5 {
        set(&mut w, 1, y, 1, Material::Door);
        set(&mut w, 2, y, 2, Material::StoneWall);
    }
    w.step_with(1);
    w
}

/// Every cell's solidity and support face as `view` answers them, against `passes_doors`'
/// reading of the materials.
fn reads_as(view: &VoxelView<'_>, passes_doors: bool, what: &str) {
    let c = view.config;
    let blocks = |x: u32, y: u32, z: u32| view.material_at(i64::from(x), y, z).blocks(passes_doors);
    for z in 0..c.depth {
        for x in 0..c.width {
            let xi = i64::from(x);
            for y in 0..c.height {
                assert_eq!(view.is_solid(xi, y, z), blocks(x, y, z), "{what}: solid at ({x}, {y}, {z})");
                let support = y + 1 < c.height && blocks(x, y, z) && !blocks(x, y + 1, z);
                assert_eq!(view.is_support(xi, y, z), support, "{what}: support at ({x}, {y}, {z})");
            }
            let faces: Vec<u32> = (0..c.height).filter(|&y| y + 1 < c.height && blocks(x, y, z) && !blocks(x, y + 1, z)).collect();
            assert_eq!(view.supports_in_column(xi, z), faces, "{what}: faces of column ({x}, {z})");
            assert_eq!(view.solid_in(xi, z, 2, 4), (2..=4).any(|y| blocks(x, y, z)), "{what}: solid in rows 2..=4 of ({x}, {z})");
        }
    }
}

fn both(w: &World, what: &str) {
    let view = w.view();
    reads_as(&view, false, what);
    reads_as(&view.doors_open(), true, &format!("{what}, doors open"));
    assert!(view.doors_open().passes_doors() && !view.passes_doors());
}

#[test]
fn the_door_open_view_reads_a_door_as_void_through_every_edit() {
    for height in [12, 130] {
        let mut w = posts(height);
        both(&w, &format!("h{height} built"));
        // The door post through the passage classes, its top cell alone.
        for m in [Material::Air, Material::Door, Material::StoneWall, Material::Door, Material::Air, Material::Door] {
            set(&mut w, 1, 4, 1, m);
            both(&w, &format!("h{height} top {m:?}"));
        }
        // A door where there was none: a fresh one on open ground.
        set(&mut w, 3, 2, 0, Material::Door);
        both(&w, &format!("h{height} a second door"));
        let loaded = World::load(&w.save()).expect("loads");
        both(&loaded, &format!("h{height} loaded"));
        let cloned = w.clone();
        both(&cloned, &format!("h{height} cloned"));
    }
}

#[test]
fn a_world_without_doors_has_one_reading() {
    let mut w = posts(12);
    // Every door made rock: the world has held one, and both readings agree again.
    for y in 2..5 {
        set(&mut w, 1, y, 1, Material::Rock);
    }
    both(&w, "doors gone");
    reads_as(&w.view().doors_open(), false, "doors gone, doors open");
    // A world that never held a door: no second reading at all.
    let mut never = World::empty(Config { width: 4, depth: 4, height: 8, ..Config::default() });
    set(&mut never, 0, 0, 0, Material::Rock);
    never.step_with(1);
    assert!(!never.view().may_hold_doors(), "a door-free world");
    reads_as(&never.view().doors_open(), false, "never a door, doors open");
}
