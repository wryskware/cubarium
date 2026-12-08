//! MAT-BUILT-TESTS (independent pass on MAT-BUILT, colony P1): the built `Wall` and `Door`
//! in the voxel core, against the plan (`design/colony-p1-plan-2026-10-21.md` §2.6, §2.8,
//! §10 dispositions 5-6 and 12), not against the code.
//!
//! - **Passage flips, every pair.** The plan's classes are void (air), solid (bedrock, rock,
//!   soil, wall) and door. The solid version moves exactly when an edit changes that class,
//!   through both edit paths (`apply(SetMaterial)` and `apply_batch`); the terrain version
//!   moves on every real change. The expected table is written out here by hand from the
//!   plan's classes, not read from `Material::passage`.
//! - **Water per material.** A wall reads `[world.materials.stone_wall]`, a door
//!   `[world.materials.door]`: with the wall given rock's row and the door sealed, pooled
//!   water seeps into a wall floor exactly as into a rock floor and never into a door floor;
//!   with the rows swapped, the door soaks and the wall stays dry (each reads its own row).
//!   Water is conserved throughout. The rows are set explicitly; no shipped default is pinned.
//! - **Saves.** A world holding a wall and a door (with water in and against them) reads
//!   back identical and keeps stepping identically; the schema before MAT-BUILT is refused as
//!   a schema mismatch.

use cubarium_voxel::snapshot::{SCHEMA, SchemaMismatch};
use cubarium_voxel::{CellEdit, Command, Config, Material, MaterialProps, Materials, World};

/// The plan's passage classes, by hand (§2.6.1): 0 void, 1 solid, 2 door.
fn class(m: Material) -> u8 {
    match m {
        Material::Air => 0,
        Material::Bedrock | Material::Rock | Material::Soil | Material::StoneWall | Material::TimberWall | Material::EarthWall | Material::DirtPile | Material::Liner => 1,
        Material::Door => 2,
    }
}

const ALL: [Material; 10] = [
    Material::Air,
    Material::Bedrock,
    Material::Rock,
    Material::Soil,
    Material::StoneWall,
    Material::Door,
    Material::TimberWall,
    Material::EarthWall,
    Material::DirtPile,
    Material::Liner,
];

fn quiet(width: u32, depth: u32, height: u32, materials: Materials) -> World {
    World::empty(Config {
        width,
        depth,
        height,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        materials,
        ..Config::default()
    })
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

// ------------------------------------------------------------------ passage flips

/// Every (from, to) pair of the six materials, `from == to` included, on a cell over a
/// bedrock floor, by `SetMaterial` and by a one-cell `apply_batch`: the solid version moves
/// iff the hand table's class changes, the change record lists exactly that cell, the
/// batch's `flips` count agrees, and the terrain version moves iff the material changed.
/// Catches: a flip still read as `is_solid()` (Air<->Door would still move but Door<->Wall,
/// Door<->Rock, Door<->Soil, Door<->Bedrock would not), a door counted as void, a
/// solid-to-solid natural change (Rock<->Soil, Wall<->Rock) wrongly moving routes, and the
/// batch path disagreeing with the single-command path.
#[test]
fn every_material_pair_moves_the_solid_version_iff_its_passage_class_changes() {
    for batch in [false, true] {
        for from in ALL {
            for to in ALL {
                let mut w = quiet(4, 1, 4, Materials::DEFAULT);
                for x in 0..4 {
                    set(&mut w, x, 0, 0, Material::Bedrock);
                }
                set(&mut w, 1, 1, 0, from);
                assert_eq!(w.view().material_at(1, 1, 0), from, "fixture");
                let (solid0, terrain0) = (w.solid_version(), w.terrain_version());
                let flips = if batch {
                    let c = w.apply_batch(&[CellEdit { x: 1, y: 1, z: 0, material: to }]);
                    assert_eq!(c.changed, usize::from(from != to), "{from:?} -> {to:?}: batch changed");
                    assert_eq!(c.solid_version, w.solid_version(), "{from:?} -> {to:?}: the receipt's solid version");
                    Some(c.flips)
                } else {
                    set(&mut w, 1, 1, 0, to);
                    None
                };
                let what = format!("{} {from:?} -> {to:?}", if batch { "batch" } else { "command" });
                assert_eq!(w.view().material_at(1, 1, 0), to, "{what}: the cell");
                let want = class(from) != class(to);
                assert_eq!(w.solid_version() != solid0, want, "{what}: solid version {solid0} -> {}", w.solid_version());
                assert_eq!(w.terrain_version() != terrain0, from != to, "{what}: terrain version");
                if let Some(f) = flips {
                    assert_eq!(f, usize::from(want), "{what}: the batch's flip count");
                }
                let cells: Vec<usize> = w.solid_log().since(solid0).expect("the ring holds the edit").collect();
                let expect = if want { vec![w.config().index(1, 1, 0)] } else { vec![] };
                assert_eq!(cells, expect, "{what}: the cells the change record lists as flipped");
            }
        }
    }
}

// ------------------------------------------------------------------ water

/// Explicit, fast-seeping props so a short run shows seepage plainly.
const SEEPS: MaterialProps = MaterialProps {
    pore_capacity: 0.3,
    permeability_per_s: 0.5,
    field_capacity: 0.5,
    wilting_point: 0.2,
};

/// A 6 × 3 floor one cell thick of `floor` over bedrock, a pool of `pool_cells` voxels of
/// free water over it, stepped `ticks`: (pore water in the floor, total stored, the water
/// residual at its largest, free water still over the floor).
fn pool_over(floor: Material, materials: Materials, ticks: u32) -> (f64, f64, f64, f64) {
    let (w_, d_) = (6u32, 3u32);
    let mut w = quiet(w_, d_, 6, materials);
    for z in 0..d_ {
        for x in 0..i64::from(w_) {
            set(&mut w, x, 0, z, Material::Bedrock);
            set(&mut w, x, 1, z, floor);
        }
    }
    let v = w.config().voxel_volume();
    for z in 0..d_ {
        for x in 0..i64::from(w_) {
            w.apply(Command::AddWater { x, y: 2, z, volume_m3: 0.5 * v });
        }
    }
    let stored0 = w.view().stored_m3();
    let mut worst: f64 = 0.0;
    for _ in 0..ticks {
        w.step();
        worst = worst.max(w.view().water_residual().abs());
    }
    let view = w.view();
    let mut pore = 0.0;
    let mut free = 0.0;
    for z in 0..d_ {
        for x in 0..i64::from(w_) {
            pore += view.pore_water_m3(x, 1, z);
            free += (2..6).map(|y| view.free_at(x, y, z)).sum::<f64>() * v;
        }
    }
    assert!(
        (view.stored_m3() - stored0).abs() <= 1e-9 * stored0,
        "{floor:?}: stored {stored0} -> {} with no source or sink",
        view.stored_m3()
    );
    (pore, view.stored_m3(), worst, free)
}

/// With the wall given rock's row and the door sealed (both set here), a pool over a wall
/// floor loses to the floor's pores exactly what a pool over a rock floor does, and a pool
/// over a door floor loses nothing: the door holds no pore water and all the water stays
/// free above it. Conserved at every tick. Then the rows swapped (wall sealed, door
/// seeping): the door floor soaks as rock does and the wall floor stays dry. Catches: a wall
/// or door read through another material's row (rock's, soil's, or each other's: the
/// swapped arm), a door with pore space, the water tables sized or indexed for four
/// materials, and water lost or made at a built face.
#[test]
fn a_wall_seeps_as_rock_a_door_is_sealed_and_each_reads_its_own_row() {
    let ticks = 200;
    let rock_and_sealed = Materials { rock: SEEPS, soil: MaterialProps::SOIL, stone_wall: SEEPS, door: MaterialProps::NONE, ..Materials::DEFAULT };
    let (rock_pore, _, rock_res, _) = pool_over(Material::Rock, rock_and_sealed, ticks);
    assert!(rock_pore > 1e-3, "the rock floor took no water in {ticks} ticks: the test cannot see seepage ({rock_pore})");
    let (wall_pore, _, wall_res, _) = pool_over(Material::StoneWall, rock_and_sealed, ticks);
    assert!(
        (wall_pore - rock_pore).abs() <= 1e-9 * rock_pore,
        "a wall with rock's row must seep as rock: wall {wall_pore} m3, rock {rock_pore} m3"
    );
    let (door_pore, door_stored, door_res, door_free) = pool_over(Material::Door, rock_and_sealed, ticks);
    assert_eq!(door_pore, 0.0, "a sealed door took pore water");
    assert!(
        (door_free - door_stored).abs() <= 1e-9 * door_stored,
        "over a sealed door all the water stays free: free {door_free}, stored {door_stored}"
    );
    for (what, r) in [("rock", rock_res), ("wall", wall_res), ("door", door_res)] {
        assert!(r <= 1e-9, "{what}: water residual reached {r}");
    }

    // Swapped: each built material must read its own row.
    let swapped = Materials { rock: SEEPS, soil: MaterialProps::SOIL, stone_wall: MaterialProps::NONE, door: SEEPS, ..Materials::DEFAULT };
    let (door_pore, ..) = pool_over(Material::Door, swapped, ticks);
    assert!(
        (door_pore - rock_pore).abs() <= 1e-9 * rock_pore,
        "a door given rock's row must seep as rock: door {door_pore}, rock {rock_pore}"
    );
    let (wall_pore, ..) = pool_over(Material::StoneWall, swapped, ticks);
    assert_eq!(wall_pore, 0.0, "a wall given a sealed row took pore water");
}

// ------------------------------------------------------------------ saves

/// A world with a wall (holding pore water, by a seeping wall row set here) and a door
/// with a pool standing against it reads back equal to the one saved, cell for cell, with
/// the same terrain version, writes the same bytes again, and the two step on
/// identically; a save tagged with the schema before MAT-BUILT is refused as a
/// `SchemaMismatch`. Catches: a built material not surviving the encoding (decoded as
/// another, or refused as damaged), the schema not bumped, and a decoded world whose derived
/// water tables disagree with the saved one's.
#[test]
fn a_world_with_a_wall_and_a_door_round_trips_and_the_older_schema_is_refused() {
    let mut w = quiet(8, 1, 6, Materials { stone_wall: SEEPS, ..Materials::DEFAULT });
    for x in 0..8 {
        set(&mut w, x, 0, 0, Material::Bedrock);
    }
    let v = w.config().voxel_volume();
    // Water in a cell while it is air, then built over: the wall keeps it as pore water.
    w.apply(Command::AddWater { x: 6, y: 1, z: 0, volume_m3: 0.1 * v });
    for y in 1..5 {
        set(&mut w, 4, y, 0, Material::Door);
        set(&mut w, 6, y, 0, Material::StoneWall);
    }
    for x in 1..4 {
        w.apply(Command::AddWater { x, y: 1, z: 0, volume_m3: v });
    }
    for _ in 0..40 {
        w.step();
    }
    assert!(w.view().pore_water_m3(6, 1, 0) > 0.0, "fixture: the wall holds pore water");

    let bytes = w.save();
    let mut back = World::load(&bytes).expect("a world with built cells reads back");
    for y in 0..6 {
        for x in 0..8 {
            assert_eq!(back.view().material_at(x, y, 0), w.view().material_at(x, y, 0), "cell ({x}, {y})");
        }
    }
    assert_eq!(back.view().material_at(4, 2, 0), Material::Door);
    assert_eq!(back.view().material_at(6, 2, 0), Material::StoneWall);
    // The terrain version is state; the solid change record is not (a decoded world is
    // another world to every route cache, which rebuilds it whole).
    assert_eq!(back.terrain_version(), w.terrain_version(), "terrain version");
    assert!(back == w, "the world read back differs from the one saved");
    assert_eq!(back.save(), bytes, "saved again, it wrote other bytes");
    for _ in 0..20 {
        w.step();
        back.step();
    }
    assert!(back == w, "the decoded world stepped differently from the saved one");

    // MAT-BUILT made it 28 (plan §2.8); a later bump keeps refusing every older one.
    assert!(SCHEMA >= 28, "the world schema is MAT-BUILT's or later");
    assert_eq!(cubarium_voxel::snapshot::schema_tag(&bytes), Some(SCHEMA), "the save is tagged with this build's schema");
    // A positional save (the form schema 27 was written in) under the older tag.
    let mut old = cubarium_voxel::snapshot::v29::encode_for_tests(&w);
    old[0] = 27;
    let err = World::load(&old).expect_err("a schema-27 save (before MAT-BUILT) must be refused");
    let m = err.downcast_ref::<SchemaMismatch>().unwrap_or_else(|| panic!("refused for another reason: {err:#}"));
    assert_eq!((m.found, m.expected), (27, SCHEMA));
}
