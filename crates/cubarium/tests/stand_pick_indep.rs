//! PICK-STAND-TESTS: independent tests for requirement 1, **the stand a drawn cell names**
//! (`Stands::owner_id`, what the free camera's pick reads from the renderer packer's own
//! stand-owner grid under the cursor), through the packer grid's public API.
//!
//! Oracle: geometry, not the implementation's output. Trees stand far apart on the ring, so
//! every cell a tree draws lies nearer its own root column than any other root; a cell that
//! names a stand must therefore name the live stand whose root is nearest. A tree's trunk is
//! drawn straight above its root, so the cell just above each live root names that stand.
//! Terrain cells name nothing. Checked after adding a stand that sorts **before** the others
//! (every later stand's place in the view moves up), clearing a middle one (later places move
//! down), and replanting the cleared site (a new id where an old one drew), under both the
//! change-only and the full rebuild, on one grid carried through the whole sequence.

use cubarium::voxel::stand::Stands;
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Site, Species};

const W: u32 = 48;
const H: u32 = 32;
const D: u32 = 12;
const Z: u32 = 6;

/// Bedrock at y 0, soil at y 1 (the support tops) over the whole ring.
fn world() -> World {
    let mut world = World::empty(Config { width: W, height: H, depth: D, voxel_m: 0.25, ..Config::default() });
    for z in 0..D {
        for x in 0..i64::from(W) {
            world.apply(VoxelCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(VoxelCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    world
}

fn seed(world: &World, flora: &mut Flora, x: i64) -> u64 {
    let wood = FloraConfig::default().species(Species::Vaulttree).wood_max;
    assert!(flora.apply(world, Command::Seed { x, z: Z, species: Species::Vaulttree, wood }), "fixture: seed at x {x}");
    flora.view().stand_at(Site { x: x as u32, y: 1, z: Z }).expect("fixture: the seeded stand").id
}

/// Wrapped horizontal distance (squared) from cell (x, z) to the root column (rx, Z).
fn dist2(x: u32, z: u32, rx: u32) -> i64 {
    let dx = (i64::from(x) - i64::from(rx)).rem_euclid(i64::from(W));
    let dx = dx.min(i64::from(W) - dx);
    let dz = i64::from(z) - i64::from(Z);
    dx * dx + dz * dz
}

/// The requirement-1 invariants for `grid` drawn from `flora`, whose live stands are `live`
/// (id, root x).
fn check(grid: &Stands, live: &[(u64, u32)], label: &str) {
    let mut named = 0;
    for (x, y, z) in grid.cells() {
        let Some(id) = grid.owner_id(i64::from(x), y, z) else { continue };
        named += 1;
        let Some(&(_, rx)) = live.iter().find(|s| s.0 == id) else {
            panic!("{label}: ({x}, {y}, {z}) names stand {id}, which is not live ({live:?})")
        };
        let nearest = live.iter().map(|s| dist2(x, z, s.1)).min().unwrap();
        assert_eq!(dist2(x, z, rx), nearest, "{label}: ({x}, {y}, {z}) names stand {id} rooted at x {rx}, not the nearest tree ({live:?})");
    }
    assert!(named > 0, "{label}: no drawn cell names a stand");
    for &(id, rx) in live {
        assert_eq!(grid.owner_id(i64::from(rx), 2, Z), Some(id), "{label}: the trunk cell above root x {rx}");
    }
    for z in 0..D {
        for x in 0..W {
            for y in 0..=1 {
                assert_eq!(grid.owner_id(i64::from(x), y, z), None, "{label}: terrain ({x}, {y}, {z}) names no stand");
            }
        }
    }
}

#[test]
fn a_drawn_cell_names_its_stands_id_through_adds_clears_and_replants() {
    for incremental in [true, false] {
        let world = world();
        let mut flora = Flora::new(FloraConfig::default());
        let mut grid = Stands::empty(W, H, D);
        grid.set_incremental(incremental);
        grid.track_owners();
        let mode = if incremental { "change-only" } else { "full" };

        // Two trees, then one rooted before both (lower x, same y and z: it sorts first in the
        // view, so the other two's places there move up).
        let b = seed(&world, &mut flora, 20);
        let c = seed(&world, &mut flora, 36);
        grid.rebuild(&world.view(), flora.view());
        check(&grid, &[(b, 20), (c, 36)], &format!("{mode}, two trees"));
        let a = seed(&world, &mut flora, 4);
        grid.rebuild(&world.view(), flora.view());
        check(&grid, &[(a, 4), (b, 20), (c, 36)], &format!("{mode}, one added first"));

        // Clear the middle one: the last one's place moves down.
        assert!(flora.apply(&world, Command::Clear { x: 20, z: Z }), "fixture: clear x 20");
        grid.rebuild(&world.view(), flora.view());
        check(&grid, &[(a, 4), (c, 36)], &format!("{mode}, the middle one cleared"));

        // Replant the cleared site: a new id draws where the cleared one drew.
        let b2 = seed(&world, &mut flora, 20);
        assert_ne!(b2, b, "fixture: a replant is a new stand");
        grid.rebuild(&world.view(), flora.view());
        check(&grid, &[(a, 4), (b2, 20), (c, 36)], &format!("{mode}, replanted"));
    }
}
