//! MAT-BUILT-TESTS (independent pass on MAT-BUILT, colony P1): **nothing establishes, climbs
//! or survives on a built cell** (`design/colony-p1-plan-2026-10-21.md` §2.6.1: plants can't
//! root on a wall or a door), and no plant mass is made or lost when ground is built over.
//!
//! - A face whose own cell is built over (soil turned wall or door, still open above) loses
//!   everything on it — the stand, a vine rooted there, the litter and the seed bank — booked
//!   out exactly as a burial of the same face books it, and the books close.
//! - The ground-cover field (when on) is pruned the same way.
//! - A vine climbing a rock wall never takes a face of a built wall stacked on it or beside
//!   it, never roots on one, where the same plan in rock is climbed.
//! - Seeds an animal voids on a wall top, and litter set down there, do not stay on it.
//! - The dev placement (`Flora::check_plant_site`, `place_plant`; the console's `f` and the
//!   founding `Command::Seed`) refuses a built site.
//!
//! Knobs that matter are set here; no shipped default is pinned. Expectations come from the
//! plan's rule and each test's own control arm (the same plan with rock, or a burial).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command, DT, Deposit, DepositKind, Face, FaceDir, Flora, FloraConfig, PlantStage, Site, Species, VineConfig,
    VineSeed,
};

// ------------------------------------------------------------------------ helpers

fn set(world: &mut World, x: i64, y: u32, z: u32, material: Material) {
    world.apply(WorldCommand::SetMaterial { x, y, z, material });
}

/// [organic, mineral, energy] the whole plant layer holds.
fn stock(flora: &Flora) -> [f64; 3] {
    let v = flora.view();
    [v.organic(), v.mineral(), v.energy()]
}

fn removed(flora: &Flora) -> [f64; 3] {
    let l = &flora.view().ledger;
    [l.removed_organic_out, l.removed_mineral_out, l.removed_energy_out]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn near3(got: [f64; 3], want: [f64; 3], what: &str) {
    for (i, name) in ["organic", "mineral", "energy"].iter().enumerate() {
        let (g, w) = (got[i], want[i]);
        assert!(
            g.is_finite() && (g - w).abs() <= 1e-9 * (1.0 + g.abs().max(w.abs())),
            "{what} ({name}): {g} but must be {w}"
        );
    }
}

/// The plant layer's closed identity in all three currencies.
fn closes(flora: &Flora, when: &str) {
    let v = flora.view();
    near3(
        [v.organic(), v.mineral(), v.energy()],
        [v.ledger.expected_organic(), v.ledger.expected_mineral(), v.ledger.expected_energy()],
        &format!("{when}: the ledger must close"),
    );
}

/// A soil plain `w` × `w`, soil at `y = 1..=2` over bedrock (support faces at `y = 2`) at
/// field capacity, 0.25 m cells, open sky, noon, no rain.
fn plain(w: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 10,
        depth: w,
        voxel_m: 0.25,
        seed: 5,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock { start_hour: 12.0, ..Default::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..w {
        for x in 0..i64::from(w) {
            set(&mut world, x, 0, z, Material::Bedrock);
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: m.field_capacity(Material::Soil) * cap });
                set(&mut world, x, y, z, Material::Soil);
            }
        }
    }
    world
}

const HOME: Site = Site { x: 3, y: 2, z: 3 };

// ------------------------------------------------------------------ built over

/// The face [`HOME`] holding a bloomcrown, a latticevine rooted on it (climbing a one-cell
/// rock block at (4, 3, 3)), litter, dead wood and a seed bank.
fn populated(config: FloraConfig) -> (World, Flora) {
    let mut world = plain(8);
    set(&mut world, 4, 3, 3, Material::Rock);
    let mut flora = Flora::new(config);
    assert!(flora.apply(&world, Command::SeedOnFace { site: HOME, species: Species::Bloomcrown, wood: 0.4 }));
    flora.paint_vine(&world, HOME, 1.0).expect("fixture: a vine rooted on the face");
    for (kind, o, n, e) in [(DepositKind::Litter, 0.5, 0.03125, 1.0), (DepositKind::DeadWood, 1.0, 0.0625, 16.0)] {
        assert!(flora.deposit(HOME, Deposit { kind, organic: o, mineral: n, energy: e }));
    }
    let e_b = flora.config().bloomcrown.energy_density;
    assert!(flora.deposit_seeds(HOME, Species::Bloomcrown, 0.25, 0.0078125, e_b * 0.25));
    assert_eq!(flora.stands_at(HOME).len(), 1, "fixture: the stand");
    assert!(flora.view().cover.vines().iter().any(|v| v.root == HOME), "fixture: the vine");
    closes(&flora, "fixture");
    (world, flora)
}

/// What is booked out removed, and what leaves the layer's stock, in the step after `edit`.
fn after_edit(edit: impl FnOnce(&mut World)) -> (World, Flora, [f64; 3], [f64; 3]) {
    let (mut world, mut flora) = populated(FloraConfig::default());
    edit(&mut world);
    let (r0, s0) = (removed(&flora), stock(&flora));
    flora.step(&mut world);
    let (got, lost) = (sub3(removed(&flora), r0), sub3(s0, stock(&flora)));
    (world, flora, got, lost)
}

/// The face's own cell turned to a wall, and to a door, open air still over it: the stand,
/// the vine rooted there and the face's ground all go in the next step, booked out removed by
/// exactly what a burial of the same face (rock set on the cell over it) books, and the
/// layer's books close. Catches: a built-over stand, vine or seed bank surviving (the support
/// face is still a support face, so only a built check can take it), its mass dropped without
/// a booking (a residual), or booked twice.
#[test]
fn ground_built_over_is_booked_out_as_a_burial_is() {
    let (_, buried, burial_removed, _) = after_edit(|w| set(w, 3, 3, 3, Material::Rock));
    assert!(buried.stands_at(HOME).is_empty(), "fixture: a burial takes the stand");
    assert!(burial_removed[0] > 0.0, "fixture: a burial books something out");
    for built in [Material::Wall, Material::Door] {
        let (world, flora, got, _) = after_edit(|w| set(w, 3, 2, 3, built));
        let what = format!("the face built over with a {built:?}");
        assert!(world.view().is_support(3, 2, 3), "fixture: {what} is still a support face");
        assert!(flora.stands_at(HOME).is_empty(), "{what}: the stand survived");
        assert!(!flora.view().cover.vines().iter().any(|v| v.root == HOME), "{what}: the vine survived");
        assert!(flora.view().ground_at(HOME).is_none(), "{what}: the face's ground (litter, seeds) survived");
        near3(got, burial_removed, &format!("{what}: booked out against the burial"));
        closes(&flora, &what);
    }
}

/// With the ground-cover field on, a springturf founded on a face, then the face's cell
/// built over: the field cell goes in the next step, booked out removed (its stocks leave
/// the layer and the books close), as a burial of the face takes it.
///
/// DEFECT (MAT-BUILT): `groundcover::prune` (`crates/cubarium-voxel-flora/src/groundcover.rs:417`)
/// keeps a field cell whenever its site `is_support`, with no built check, so field cover on
/// a face built over with a wall or a door lives on (the stand path, `step.rs:580`, has the
/// check). Repro: this test, `cargo nextest run -p cubarium-voxel-flora --test
/// built_ground_contract field_cover --run-ignored all`.
#[test]
#[ignore = "DEFECT: ground-cover field cells survive on a built cell (groundcover.rs:417 has no built check)"]
fn field_cover_built_over_is_booked_out() {
    let config = FloraConfig { groundcover_field: true, ..FloraConfig::default() };
    let species = Species::Springturf;
    assert!(config.species(species).ground_cover, "fixture: springturf is a ground cover");
    let arm = |edit: &dyn Fn(&mut World)| -> (Flora, [f64; 3], f64) {
        let mut world = plain(8);
        let mut flora = Flora::new(config.clone());
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, Command::SeedOnFace { site: HOME, species, wood }), "fixture: springturf founded");
        let cell = flora.view().field.cell_at(HOME).expect("fixture: a field cell on the face");
        let held: f64 = cell.stocks.iter().map(|s| s.organic()).sum();
        assert!(held > 0.0, "fixture: the cell holds cover");
        edit(&mut world);
        let r0 = removed(&flora);
        flora.step(&mut world);
        let got = sub3(removed(&flora), r0);
        closes(&flora, "after the edit");
        (flora, got, held)
    };
    let (buried, _, held) = arm(&|w| set(w, 3, 3, 3, Material::Rock));
    assert!(buried.view().field.cell_at(HOME).is_none(), "fixture: a burial takes the field cell ({held})");
    for built in [Material::Wall, Material::Door] {
        let (flora, got, held) = arm(&|w| set(w, 3, 2, 3, built));
        assert!(flora.view().field.cell_at(HOME).is_none(), "{built:?}: the field cover survived on a built cell");
        assert!(got[0] >= held * (1.0 - 1e-9), "{built:?}: booked out {} of the {held} the cell held", got[0]);
    }
}

// ------------------------------------------------------------------ vines

/// Fast vine numbers (`tests/latticevine.rs`' `fast`): a few hundred ticks show spread.
fn fast_vines() -> FloraConfig {
    let mut c = FloraConfig {
        decomposition: 0.0,
        wood_decomposition: 0.0,
        carrion_decomposition: 0.0,
        ..FloraConfig::default()
    };
    c.latticevine = VineConfig {
        rooting_depth: 2,
        rooting_radius: 1,
        transpiration_m3_per_s: 1e-9,
        wilt_water: 0.1,
        full_water: 0.5,
        dry_water: 0.2,
        wet_water: 0.5,
        dry_spell_s: 0.5,
        wet_spell_s: 1.0,
        leaf_fall_s: 0.5,
        assimilation: 20.0,
        underside_light: 0.15,
        leaf_mass: 0.1,
        runner_mass: 0.05,
        leaf_upkeep: 0.01,
        wood_upkeep: 0.001,
        regrow_rate: 1.0,
        spread_cost: 0.2,
        spread_check_s: DT,
        sister_cost: 0.5,
        contest_threshold: 0.3,
        contest_check_s: DT,
        ..VineConfig::default()
    };
    c
}

/// Soil at `y = 1..=2` over bedrock, 12 × 3, 16 tall, wet; a rock wall at `x = 6`,
/// `y = 1..=6` on slabs 0 and 1; over it (`y = 7..=12`, slabs 0 and 1) and the whole of slab
/// 2's column (`y = 3..=12`) of `built` (rock for the control).
fn stacked(built: Material) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 12,
        height: 16,
        depth: 3,
        voxel_m: 0.25,
        seed: 11,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock { start_hour: 12.0, ..Default::default() },
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..3 {
        for x in 0..12 {
            set(&mut w, x, 0, z, Material::Bedrock);
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: m.field_capacity(Material::Soil) * cap });
                set(&mut w, x, y, z, Material::Soil);
            }
        }
    }
    for z in 0..2 {
        for y in 1..=6 {
            set(&mut w, 6, y, z, Material::Rock);
        }
        for y in 7..=12 {
            set(&mut w, 6, y, z, built);
        }
    }
    for y in 3..=12 {
        set(&mut w, 6, y, 2, built);
    }
    w
}

/// A vine founded at the rock wall's foot (5, 2, 0) on its west face at y = 3, run 300
/// ticks: with the wall above and beside built, no face it covers and no root it holds is
/// ever on a built cell (checked after every step), and the books close; with the same plan
/// all rock, it does cover faces in the cells that are built in the other arm, so the test can
/// see a refusal. Catches: spread or a sister onto a wall or a door face (a path that skips
/// `face_eligible`), a sister rooted on a wall top, cover kept on a cell built over.
#[test]
fn a_vine_never_climbs_or_roots_onto_a_built_wall() {
    let run = |built: Material| -> (usize, Flora) {
        let mut world = stacked(built);
        let config = fast_vines();
        let reserve = 3.0 * config.latticevine.spread_cost + 0.05;
        let mut flora = Flora::new(config);
        let root = Site { x: 5, y: 2, z: 0 };
        flora
            .seed_vine(&world, VineSeed { root, first: Face::new(6, 3, 0, FaceDir::NegX), reserve, lineage: None })
            .expect("fixture: the founder at the rock wall's foot");
        let in_built_zone = |f: &Face| f.x == 6 && (f.y >= 7 || f.z == 2);
        let mut reached = 0;
        for t in 0..300 {
            flora.step(&mut world);
            let view = world.view();
            for c in flora.view().cover.faces() {
                let m = view.material_at(i64::from(c.face.x), c.face.y, c.face.z);
                assert!(!m.is_built(), "tick {t}: {built:?} arm: vine {} covers {:?} on a {m:?}", c.owner, c.face);
                reached = reached.max(usize::from(in_built_zone(&c.face)));
            }
            for v in flora.view().cover.vines() {
                let m = view.material_at(i64::from(v.root.x), v.root.y, v.root.z);
                assert!(!m.is_built(), "tick {t}: vine {} rooted on a {m:?} at {:?}", v.id, v.root);
            }
        }
        closes(&flora, &format!("{built:?} arm"));
        (reached, flora)
    };
    let (rock_reached, _) = run(Material::Rock);
    assert!(rock_reached > 0, "the all-rock control never covered the faces that are built in the other arms: the test cannot see a refusal");
    for built in [Material::Wall, Material::Door] {
        let (reached, flora) = run(built);
        assert_eq!(reached, 0, "{built:?}: a vine covered a built face");
        assert!(!flora.view().cover.faces().is_empty(), "{built:?}: the vine died on the rock (fixture)");
    }
}

// ------------------------------------------------------------------ landings

/// [`plain`] with a wall cell on the face at (5, 2, 3)'s column: `(5, 3, 3)` is Wall, so the
/// column's highest support face is the wall's top.
const WALL_TOP: Site = Site { x: 5, y: 3, z: 3 };

/// Seeds voided on a wall top (an animal standing on it) and litter set down there do not
/// stay: after one step there is no ground on the built face, the seed bank and litter are
/// booked out, and the books close; on a natural face beside it the same deposits stay.
/// Catches a seed bank kept (and later sprouting or counted) on a built cell, and a deposit
/// on one dropped without booking.
#[test]
fn seeds_and_litter_set_down_on_a_wall_top_do_not_stay() {
    let mut world = plain(8);
    set(&mut world, 5, 3, 3, Material::Wall);
    let mut flora = Flora::new(FloraConfig::default());
    let beside = Site { x: 4, y: 2, z: 3 };
    let e_b = flora.config().bloomcrown.energy_density;
    for site in [WALL_TOP, beside] {
        // Whether `deposit_seeds` refuses a built site or books it out a step later, the
        // plan's rule is that nothing remains there; both are accepted here.
        flora.deposit_seeds(site, Species::Bloomcrown, 0.25, 0.0078125, e_b * 0.25);
        flora.deposit(site, Deposit { kind: DepositKind::Litter, organic: 0.5, mineral: 0.03125, energy: 1.0 });
    }
    closes(&flora, "after the deposits");
    flora.step(&mut world);
    assert!(flora.view().ground_at(WALL_TOP).is_none(), "ground (seeds, litter) stayed on a wall top");
    let g = flora.view().ground_at(beside).expect("the natural face beside it keeps its ground");
    assert!(!g.seeds.is_empty() && g.litter > 0.0, "the natural face kept its seed bank and litter");
    closes(&flora, "after the step");
}

// ------------------------------------------------------------------ dev placement

/// The edit API's placement check (`Flora::check_plant_site`, used by `place_plant` and so
/// by the sim's `edit::place_plant` and the session's plant tools) refuses a wall top and a
/// door top for every stage, where the same column with soil on top takes a plant.
///
/// DEFECT (MAT-BUILT, flagged by the implementer and confirmed here):
/// `crates/cubarium-voxel-flora/src/edit.rs:89` accepts a site when `gates.soil_voxels > 0 ||
/// gates.pore_ok`, and the stage checks after it read every gate but `ground_ok`, so a seed,
/// seedling or mature plant is placed on a built cell over soil (then pruned, booked out, a
/// step later). Repro: this test with `--run-ignored all`.
#[test]
#[ignore = "DEFECT: dev placement (edit.rs:89) never reads Gates::ground_ok, so it plants on a wall or door top"]
fn the_dev_placement_refuses_a_built_site() {
    for built in [Material::Wall, Material::Door] {
        let mut world = plain(8);
        set(&mut world, 5, 3, 3, built);
        let mut flora = Flora::new(FloraConfig::default());
        let soil_face = Site { x: 4, y: 2, z: 3 };
        assert!(
            flora.check_plant_site(&world, Species::Bloomcrown, soil_face, PlantStage::Seedling).is_ok(),
            "fixture: the soil face beside it takes a seedling"
        );
        for stage in [PlantStage::Seed, PlantStage::Seedling, PlantStage::Mature] {
            assert!(
                flora.check_plant_site(&world, Species::Bloomcrown, WALL_TOP, stage).is_err(),
                "{built:?}: the placement check accepts a {stage:?} on a built top"
            );
            let before = flora.view().ledger.clone();
            assert!(flora.place_plant(&world, Species::Bloomcrown, WALL_TOP, stage).is_err(), "{built:?}: placed a {stage:?}");
            assert_eq!(flora.view().ledger.seeded_organic_in, before.seeded_organic_in, "{built:?}: a refused placement booked seed");
        }
    }
}

/// The founding command the console's `f X Z` sends (`Command::Seed` on a column's highest
/// support face) refuses a column topped by a built cell, as the plan's "nothing establishes
/// on a built cell" asks; the same column with rock on top takes it (a support face).
///
/// DEFECT (MAT-BUILT): `Command::Seed` (`crates/cubarium-voxel-flora/src/lib.rs:6234-6243`)
/// and `Command::SeedOnFace` (`:6245-6258`) found a stand on any support face, built or not;
/// the stand is pruned a step later. Repro: this test with `--run-ignored all`.
#[test]
#[ignore = "DEFECT: Command::Seed / SeedOnFace found a stand on a built cell (lib.rs:6234-6258)"]
fn the_founding_commands_refuse_a_built_column_top() {
    for built in [Material::Wall, Material::Door] {
        let mut world = plain(8);
        set(&mut world, 5, 3, 3, built);
        let mut flora = Flora::new(FloraConfig::default());
        let wood = 0.4;
        assert!(
            !flora.apply(&world, Command::Seed { x: 5, z: 3, species: Species::Bloomcrown, wood }),
            "{built:?}: Command::Seed founded a stand on a built column top"
        );
        assert!(
            !flora.apply(&world, Command::SeedOnFace { site: WALL_TOP, species: Species::Bloomcrown, wood }),
            "{built:?}: Command::SeedOnFace founded a stand on a built face"
        );
        assert!(flora.stands_at(WALL_TOP).is_empty());
    }
    let mut world = plain(8);
    set(&mut world, 5, 3, 3, Material::Rock);
    let mut flora = Flora::new(FloraConfig::default());
    assert!(flora.apply(&world, Command::Seed { x: 5, z: 3, species: Species::Bloomcrown, wood: 0.4 }), "control: a rock top takes a founder");
}

/// Whatever a dev placement or a founding command puts on a built cell today does not
/// outlive the next step, and its mass is booked out, not lost: the books close and nothing
/// stands or lies on the built face. (The defects above are about the refusal; this is the
/// conservation that holds meanwhile.)
#[test]
fn whatever_is_placed_on_a_built_top_is_booked_out_within_a_step() {
    let mut world = plain(8);
    set(&mut world, 5, 3, 3, Material::Wall);
    let mut flora = Flora::new(FloraConfig::default());
    let _ = flora.apply(&world, Command::SeedOnFace { site: WALL_TOP, species: Species::Bloomcrown, wood: 0.4 });
    let _ = flora.place_plant(&world, Species::Umbrellafrond, WALL_TOP, PlantStage::Seed);
    closes(&flora, "after the placements");
    flora.step(&mut world);
    assert!(flora.stands_at(WALL_TOP).is_empty(), "a stand lives on a wall top");
    assert!(flora.view().ground_at(WALL_TOP).is_none(), "ground lives on a wall top");
    closes(&flora, "after the step");
}
