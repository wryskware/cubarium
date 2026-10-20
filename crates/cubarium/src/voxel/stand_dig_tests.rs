//! DIG-512-TESTS: the change-only stand rebuild told of a terrain edit
//! ([`Stands::terrain_flipped`]) draws what the full rebuild of the same world draws.
//!
//! Contract (the brief's intent, not the code): after a patched terrain edit the stands, marks
//! and vine restamp wherever the edit can reach them, and every cell of the grid is the full
//! rebuild's. Oracle: a non-incremental [`Stands`] rebuilt from nothing on the same world and
//! library, compared cell by cell by what the cell draws (part kind, resolved style, heart, model
//! cell) rather than by slot numbers. Models are built by hand so each reach is known: the cases
//! sit exactly on a reach's edge (the cover moved in front of a trunk, a model's farthest cell),
//! just outside it, across the x seam, under a stand (a model cell below its anchor), on a mark's
//! cell, on a vine's cell and on a fungus's drawn face; then a seeded random run of digs and fills.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_flora::{
    Command, Deposit, DepositKind, Face, FaceDir, FaceDraw, Flora, FloraConfig, SpurPhase,
};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 6;

/// Soil rows 0..=3 everywhere (support tops at y 3, model anchors at y 4), and a hill at x 20..26,
/// z 1.., up to y 6: a wall facing -x at x 20 for a vine.
fn world() -> World {
    let mut world = World::empty(Config { width: W, height: H, depth: D, ..Config::default() });
    let mut order = Vec::new();
    for z in 0..D {
        for x in 0..i64::from(W) {
            let top = if (20..26).contains(&x) && z >= 1 { 6 } else { 3 };
            for y in 0..=top {
                order.push(cubarium_voxel::CellEdit { x, y, z, material: Material::Soil });
            }
        }
    }
    world.apply_batch(&order);
    world
}

fn one_step(cells: &[([i32; 3], Tag)]) -> model::PlantModel {
    model::PlantModel {
        steps: vec![model::PlantStep {
            height_m: 1.0,
            radius_m: 1.0,
            variants: vec![cells.iter().map(|&(offset, tag)| ModelCell { offset, material: 0, tag }).collect()],
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn leaf() -> Tag {
    Tag::Foliage(MAX_FOLIAGE_LAYERS as u8)
}

fn seed(flora: &mut Flora, world: &World, x: i64, z: u32, species: Species) {
    let wood = flora.config().species(species).wood_max;
    assert!(flora.apply(world, Command::Seed { x, z, species, wood }), "fixture: a face for {species:?} at ({x}, {z})");
}

fn beneath(flora: &mut Flora, world: &World, x: u32, z: u32, species: Species) {
    let wood = flora.config().species(species).wood_max;
    let site = Site { x, y: 3, z };
    assert!(flora.apply(world, Command::SeedBeneath { site, species, wood }), "fixture: {species:?} beneath at ({x}, {z})");
}

/// A grid on `turn` (quarter turns on or off), change-only when `incremental`.
fn stands(incremental: bool, turn: bool, draws: &Option<Vec<FaceDraw>>) -> Stands {
    let mut s = Stands::empty(W, H, D);
    s.set_plant_turn(turn);
    s.set_incremental(incremental);
    s.set_cover_draws(draws.clone());
    s
}

/// What a cell draws: its part's kind, its resolved colours, the heart flag and the model cell.
type Drawn = (std::mem::Discriminant<Part>, Option<Style>, bool, Option<(Species, Tag)>);

fn drawn(s: &Stands, x: i64, y: i64, z: u32) -> Drawn {
    let p = s.at(x, y, z);
    (std::mem::discriminant(&p), s.style(p), matches!(p, Part::Crown { heart: true, .. }), s.model_cell(p))
}

/// Every cell of `told` against a full rebuild of `world`.
fn same_as_full(told: &Stands, world: &World, flora: &Flora, lib: &ModelLibrary, turn: bool, draws: &Option<Vec<FaceDraw>>, what: &str) {
    let mut full = stands(false, turn, draws);
    full.rebuild_with(&world.view(), flora.view(), lib);
    for z in 0..D {
        for y in 0..i64::from(H) {
            for x in 0..i64::from(W) {
                let (t, f) = (drawn(told, x, y, z), drawn(&full, x, y, z));
                assert_eq!(t, f, "{what}: cell ({x}, {y}, {z}) is {:?} in the change-only rebuild, {:?} in the full one", told.at(x, y, z), full.at(x, y, z));
            }
        }
    }
}

/// The cells of the batch whose solidity flipped, as the packer tells them.
fn flips(before: &[Material], world: &World) -> Vec<(u32, u32, u32)> {
    let v = world.view();
    before
        .iter()
        .zip(v.material)
        .enumerate()
        .filter(|(_, (a, b))| a.is_solid() != b.is_solid())
        .map(|(i, _)| v.config.coords(i))
        .collect()
}

/// Apply `batch`, tell `told` the flips, rebuild it and hold it to the full rebuild.
#[allow(clippy::too_many_arguments)]
fn edit_and_check(
    told: &mut Stands,
    world: &mut World,
    flora: &Flora,
    lib: &ModelLibrary,
    turn: bool,
    draws: &Option<Vec<FaceDraw>>,
    batch: &[((i64, u32, u32), Material)],
    what: &str,
) {
    let before = world.view().material.to_vec();
    let order: Vec<_> = batch.iter().map(|&((x, y, z), material)| cubarium_voxel::CellEdit { x, y, z, material }).collect();
    world.apply_batch(&order);
    let f = flips(&before, world);
    if !f.is_empty() {
        told.terrain_flipped(f);
    }
    told.rebuild_with(&world.view(), flora.view(), lib);
    same_as_full(told, world, flora, lib, turn, draws, what);
}

/// **The cover drawn in front of a trunk sits one cell past both models' reach, and an edit
/// there restamps it.** The tree's trunk holds its anchor and the cell in front (`z − 1`), so the
/// cover's one cell, inside the trunk, is drawn two cells toward the camera (`z − 2`): one more
/// than either model's own reach (1). Rock there clips it; dug again, the cover is back — in the
/// change-only rebuild exactly as in the full one. Rejects a touch test that stops at the
/// models' own reach (no margin for the moved cover cell).
#[test]
fn a_cover_moved_two_cells_in_front_of_a_trunk_restamps_when_that_cell_is_filled_and_dug() {
    let mut lib = ModelLibrary::default();
    lib.insert_plant(
        Species::Vaulttree,
        one_step(&[([0, 0, 0], Tag::Trunk), ([0, 0, -1], Tag::Trunk), ([0, 1, 0], Tag::Trunk), ([0, 2, 0], Tag::Trunk)]),
    );
    lib.insert_plant(Species::Springturf, one_step(&[([0, 0, 0], leaf())]));
    let mut world = world();
    let mut flora = Flora::new(FloraConfig::default());
    seed(&mut flora, &world, 10, 2, Species::Vaulttree);
    beneath(&mut flora, &world, 10, 2, Species::Springturf);
    let draws = None;
    let mut told = stands(true, false, &draws);
    told.rebuild_with(&world.view(), flora.view(), &lib);
    // Worked by hand: anchor (10, 4, 2); trunk (10, 4, 2) and (10, 4, 1); the cover's cell walks
    // to (10, 4, 0).
    assert!(matches!(told.at(10, 4, 1), Part::Trunk(_)), "fixture: the trunk in front of the anchor");
    assert!(matches!(told.at(10, 4, 0), Part::Crown { .. }), "fixture: the cover two cells in front");
    same_as_full(&told, &world, &flora, &lib, false, &draws, "before");

    let cell = ((10, 4, 0), Material::Rock);
    edit_and_check(&mut told, &mut world, &flora, &lib, false, &draws, &[cell], "the cover's cell filled");
    assert_eq!(told.at(10, 4, 0), Part::None, "rock clips the cover");
    edit_and_check(&mut told, &mut world, &flora, &lib, false, &draws, &[((10, 4, 0), Material::Air)], "the cover's cell dug");
    assert!(matches!(told.at(10, 4, 0), Part::Crown { .. }), "dug again, the cover is drawn there");
}

/// **A model's farthest cell is in reach; a stand one cell further away keeps its cells.** Two
/// trees whose branch reaches three columns out (+x, two rows up). An edit on the first tree's
/// branch cell clips it and gives it back; the second tree, whose nearest cell is beyond its own
/// reach of the edit, draws exactly as before throughout. Both match the full rebuild.
#[test]
fn an_edit_on_a_models_farthest_cell_restamps_it_and_a_stand_beyond_reach_keeps_its_cells() {
    let mut lib = ModelLibrary::default();
    lib.insert_plant(
        Species::Vaulttree,
        one_step(&[([0, 0, 0], Tag::Trunk), ([0, 1, 0], Tag::Trunk), ([0, 2, 0], Tag::Trunk), ([3, 2, 0], leaf())]),
    );
    let mut world = world();
    let mut flora = Flora::new(FloraConfig::default());
    seed(&mut flora, &world, 4, 2, Species::Vaulttree);
    seed(&mut flora, &world, 12, 2, Species::Vaulttree);
    let draws = None;
    let mut told = stands(true, false, &draws);
    told.rebuild_with(&world.view(), flora.view(), &lib);
    // The first tree's branch: (4 + 3, 4 + 2, 2) = (7, 6, 2). The second's cells: x 12 and 15.
    assert!(matches!(told.at(7, 6, 2), Part::Crown { .. }), "fixture: the first tree's branch");
    let second: Vec<Drawn> = (8..16).flat_map(|x| (4..7).map(move |y| (x, y))).map(|(x, y)| drawn(&told, x, y, 2)).collect();
    let second_now = |s: &Stands| -> Vec<Drawn> { (8..16).flat_map(|x| (4..7).map(move |y| (x, y))).map(|(x, y)| drawn(s, x, y, 2)).collect() };

    edit_and_check(&mut told, &mut world, &flora, &lib, false, &draws, &[((7, 6, 2), Material::Rock)], "the branch's cell filled");
    assert_eq!(told.at(7, 6, 2), Part::None, "rock clips the branch");
    assert_eq!(second_now(&told), second, "the tree beyond reach is untouched");
    edit_and_check(&mut told, &mut world, &flora, &lib, false, &draws, &[((7, 6, 2), Material::Air)], "the branch's cell dug");
    assert!(matches!(told.at(7, 6, 2), Part::Crown { .. }), "dug again, the branch is back");
    assert_eq!(second_now(&told), second, "the tree beyond reach is untouched");
}

/// The library for the mixed run: a tree with a long branch and a cell in front of its anchor, a
/// cover, a frond with a root cell one row under its anchor (inside the support) and a crown two
/// columns out, a fungus of one cell.
fn mixed_lib() -> ModelLibrary {
    let mut lib = ModelLibrary::default();
    lib.insert_plant(
        Species::Vaulttree,
        one_step(&[
            ([0, 0, 0], Tag::Trunk),
            ([0, 0, -1], Tag::Trunk),
            ([0, 1, 0], Tag::Trunk),
            ([0, 2, 0], Tag::Trunk),
            ([3, 2, 0], leaf()),
            ([-1, 3, 1], leaf()),
        ]),
    );
    lib.insert_plant(Species::Springturf, one_step(&[([0, 0, 0], leaf()), ([1, 0, 0], leaf())]));
    lib.insert_plant(
        Species::Umbrellafrond,
        one_step(&[([0, -1, 0], Tag::Trunk), ([0, 0, 0], Tag::Trunk), ([0, 1, 0], Tag::Trunk), ([2, 2, 0], leaf()), ([-2, 2, 1], leaf()), ([0, 2, -2], leaf())]),
    );
    lib.insert_plant(Species::Glowcap, one_step(&[([0, 0, 0], leaf())]));
    lib
}

/// Stands, a log mark and a vine face on [`world`]; returns the flora and the vine draws.
fn mixed_flora(world: &World) -> (Flora, Option<Vec<FaceDraw>>) {
    let mut flora = Flora::new(FloraConfig::default());
    seed(&mut flora, world, 8, 2, Species::Vaulttree);
    beneath(&mut flora, world, 8, 2, Species::Springturf);
    // A fungus on the tree's face is drawn on a neighbouring face (`drawn_site`).
    seed(&mut flora, world, 8, 2, Species::Glowcap);
    // Across the seam: the crown reaches x 31 + 2 = 1 and 31 - 2 = 29.
    seed(&mut flora, world, 31, 3, Species::Umbrellafrond);
    seed(&mut flora, world, 16, 4, Species::Umbrellafrond);
    let log = Site { x: 14, y: 3, z: 4 };
    assert!(
        flora.deposit(log, Deposit { kind: DepositKind::DeadWood, organic: 0.8, mineral: 0.0, energy: 0.0 }),
        "fixture: a log on (14, 3, 4)"
    );
    // A vine face on the hill's -x wall at (20, 5, 2): its cell is the air in front, (19, 5, 2).
    let draws = Some(vec![FaceDraw {
        face: Face::new(20, 5, 2, FaceDir::NegX),
        owner: 1,
        leafiness: 0.9,
        rooted: false,
        dormant: false,
        spur: SpurPhase::Bare,
    }]);
    (flora, draws)
}

/// xorshift64: the run's edits, reproducible from the printed seed.
fn next(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

/// **Scripted then random digs and fills, each told to the change-only rebuild, draw the full
/// rebuild after every batch** — models quarter-turned as in the product. Scripted first, each
/// on a cell a wrong reach would miss: the vine's cell and the log's cell filled and dug, the
/// fungus's neighbouring faces built over and dug (its drawn face moves), the frond's root cell
/// under its anchor dug and filled, a fill across the x seam in the frond's crown, a soil ↔ rock
/// swap under a stand (no flip, nothing told). Then 40 seeded batches of one to four cells over the
/// stands' neighbourhood. Rejects a reach missing the cell below an anchor, the seam, a turned
/// model's other axis, a mark or vine left unstamped when its cell moved.
#[test]
fn scripted_and_random_digs_told_to_the_stands_draw_the_full_rebuild() {
    let lib = mixed_lib();
    let mut world = world();
    let (flora, draws) = mixed_flora(&world);
    let mut told = stands(true, true, &draws);
    told.rebuild_with(&world.view(), flora.view(), &lib);
    same_as_full(&told, &world, &flora, &lib, true, &draws, "before");
    assert!(matches!(told.at(14, 4, 4), Part::Log(_)), "fixture: the log mark at (14, 4, 4)");
    assert!(matches!(told.at(19, 5, 2), Part::Crown { .. }), "fixture: the vine's cell at (19, 5, 2)");

    use Material::{Air, Rock, Soil};
    let scripted: Vec<(&str, Vec<((i64, u32, u32), Material)>)> = vec![
        ("the vine's cell filled", vec![((19, 5, 2), Rock)]),
        ("the vine's cell dug", vec![((19, 5, 2), Air)]),
        ("the log's cell filled", vec![((14, 4, 4), Rock)]),
        ("the log's cell dug", vec![((14, 4, 4), Air)]),
        ("the fungus's neighbours built over", vec![((9, 4, 2), Rock), ((8, 4, 3), Rock)]),
        ("the fungus's neighbours dug back", vec![((9, 4, 2), Air), ((8, 4, 3), Air)]),
        ("a neighbour's support dug", vec![((7, 3, 2), Air)]),
        ("the frond's root cell dug", vec![((16, 3, 4), Air)]),
        ("the frond's root cell filled", vec![((16, 3, 4), Soil)]),
        ("across the seam, in the frond's crown", vec![((1, 6, 3), Rock), ((0, 6, 4), Rock), ((29, 6, 3), Rock)]),
        ("the seam fill dug", vec![((1, 6, 3), Air), ((0, 6, 4), Air), ((29, 6, 3), Air)]),
        ("soil to rock under a stand (no flip)", vec![((8, 3, 2), Rock), ((31, 3, 3), Rock)]),
    ];
    for (what, batch) in &scripted {
        edit_and_check(&mut told, &mut world, &flora, &lib, true, &draws, batch, what);
    }

    let seed = 0x5EED_D16_512u64;
    let mut s = seed;
    for k in 0..40 {
        let n = 1 + next(&mut s) % 4;
        let batch: Vec<_> = (0..n)
            .map(|_| {
                let x = (next(&mut s) % u64::from(W)) as i64;
                let y = 1 + (next(&mut s) % 9) as u32;
                let z = (next(&mut s) % u64::from(D)) as u32;
                let m = [Air, Air, Rock, Soil][(next(&mut s) % 4) as usize];
                ((x, y, z), m)
            })
            .collect();
        edit_and_check(&mut told, &mut world, &flora, &lib, true, &draws, &batch, &format!("random batch {k} of seed {seed:#x}: {batch:?}"));
    }
}
