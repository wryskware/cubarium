//! R3-PACKER-TESTS: the stand grid's part and owner, now sparse, through plant and remove
//! sequences in the change-only rebuild.
//!
//! Contract (the brief, not the code): after any sequence of stands planted and removed, every
//! voxel's part and owner read as a full rebuild of the same flora draws them (the dense grid's
//! answer), owner and part in step (an empty cell has no owner, a stand's cell names the stand
//! that drew it); a column's crown count is what reading the column cell by cell finds, the same
//! as the full rebuild's.
//!
//! Oracle: a non-incremental [`Stands`] tracking owners, rebuilt from nothing on the same flora
//! after each step, compared cell by cell (part kind, colours, model cell, owner). The model is
//! made by hand so each stand's reach is known: a three-cell trunk with a leaf either side of
//! its top and one above, so two stands in the seam's two columns (x = 0 and x = width − 1) each
//! put a leaf into the other's trunk across the seam, and removing one leaves the other's leaf
//! where its trunk was (a cell whose part and owner both change).
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 4;

/// Soil rows 0..=3: support tops at y 3, anchors at y 4.
fn world() -> World {
    let mut world = World::empty(Config { width: W, height: H, depth: D, ..Config::default() });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 0..=3 {
                world.apply(VoxelCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn lib() -> ModelLibrary {
    let leaf = Tag::Foliage(MAX_FOLIAGE_LAYERS as u8);
    let cells = [
        ([0, 0, 0], Tag::Trunk),
        ([0, 1, 0], Tag::Trunk),
        ([0, 2, 0], Tag::Trunk),
        ([-1, 2, 0], leaf),
        ([1, 2, 0], leaf),
        ([0, 3, 0], leaf),
    ];
    let mut lib = ModelLibrary::default();
    lib.insert_plant(
        Species::Vaulttree,
        model::PlantModel {
            steps: vec![model::PlantStep {
                height_m: 1.0,
                radius_m: 1.0,
                variants: vec![cells.iter().map(|&(offset, tag)| ModelCell { offset, material: 0, tag }).collect()],
                ..Default::default()
            }],
            ..Default::default()
        },
    );
    lib
}

fn grid(incremental: bool) -> Stands {
    let mut s = Stands::empty(W, H, D);
    s.set_plant_turn(false);
    s.set_incremental(incremental);
    s.track_owners();
    s
}

/// What a cell holds: part kind, colours, model cell, and the id of the stand that owns it.
type Held = (std::mem::Discriminant<Part>, Option<Style>, Option<(Species, Tag)>, Option<u64>);

fn held(s: &Stands, flora: &Flora, x: u32, y: u32, z: u32) -> Held {
    let p = s.at(i64::from(x), i64::from(y), z);
    let owner = s.owner(i64::from(x), y, z).map(|k| flora.view().stands[k].id);
    (std::mem::discriminant(&p), s.style(p), s.model_cell(p), owner)
}

fn same_as_full(delta: &Stands, world: &World, flora: &Flora, lib: &ModelLibrary, what: &str) {
    let mut full = grid(false);
    full.rebuild_with(&world.view(), flora.view(), lib);
    for z in 0..D {
        for x in 0..W {
            for y in 0..H {
                let (d, f) = (held(delta, flora, x, y, z), held(&full, flora, x, y, z));
                assert_eq!(d, f, "{what}: cell ({x}, {y}, {z}): change-only {:?}, full {:?}", delta.at(i64::from(x), i64::from(y), z), full.at(i64::from(x), i64::from(y), z));
                let empty = delta.at(i64::from(x), i64::from(y), z) == Part::None;
                assert_eq!(d.3.is_none(), empty, "{what}: cell ({x}, {y}, {z}): owner {:?} out of step with its part", d.3);
            }
            let read = (0..H).filter(|&y| matches!(delta.at(i64::from(x), i64::from(y), z), Part::Crown { .. })).count();
            assert_eq!(usize::from(delta.crowns_in_column(x, z)), read, "{what}: column ({x}, {z}) crown count");
            assert_eq!(delta.crowns_in_column(x, z), full.crowns_in_column(x, z), "{what}: column ({x}, {z}) crown count against the full rebuild");
        }
    }
}

/// Requirements 3 and 4: stands planted either side of the seam and away from it, removed one by
/// one and planted again, leave the change-only grid's parts, owners and crown counts the full
/// rebuild's after every step.
#[test]
fn stand_owners_and_parts_stay_in_step_through_plants_and_removals_across_the_seam() {
    let (world, lib) = (world(), lib());
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Species::Vaulttree).wood_max;
    let mut delta = grid(true);
    let step = |delta: &mut Stands, flora: &mut Flora, cmd: Option<Command>, what: &str| {
        if let Some(cmd) = cmd {
            assert!(flora.apply(&world, cmd), "fixture: {what}");
        }
        delta.rebuild_with(&world.view(), flora.view(), &lib);
        same_as_full(delta, &world, flora, &lib, what);
        (0..W).map(|x| delta.crowns_in_column(x, 1)).collect::<Vec<_>>()
    };
    let seed = |x: i64, z: u32| Some(Command::Seed { x, z, species: Species::Vaulttree, wood });
    let clear = |x: i64, z: u32| Some(Command::Clear { x, z });

    step(&mut delta, &mut flora, seed(0, 1), "a stand at x = 0");
    step(&mut delta, &mut flora, seed(31, 1), "and its neighbour across the seam");
    step(&mut delta, &mut flora, seed(15, 2), "and one away from it");
    // The fixture does what the docs say: each seam stand's trunk top holds over the other's leaf.
    let crowns = step(&mut delta, &mut flora, None, "nothing moved");
    assert!(matches!(delta.at(0, 6, 1), Part::Trunk(_)) && matches!(delta.at(-1, 6, 1), Part::Trunk(_)), "fixture: trunk over leaf both sides of the seam");
    assert_eq!((crowns[0], crowns[31], crowns[1], crowns[30]), (1, 1, 1, 1), "fixture: each seam column's crown is its own top leaf");
    let a = delta.owner(0, 6, 1);
    step(&mut delta, &mut flora, clear(0, 1), "the x = 0 stand removed");
    assert!(matches!(delta.at(0, 6, 1), Part::Crown { .. }), "across the seam, its neighbour's leaf is left where its trunk was");
    assert_ne!(delta.owner(0, 6, 1), a, "the cell's owner moved to the neighbour");
    assert_eq!(delta.at(0, 4, 1), Part::None);
    step(&mut delta, &mut flora, seed(0, 1), "planted again at x = 0");
    step(&mut delta, &mut flora, clear(31, 1), "the x = 31 stand removed");
    step(&mut delta, &mut flora, clear(15, 2), "the far stand removed");
    step(&mut delta, &mut flora, seed(31, 1), "x = 31 planted again");
    step(&mut delta, &mut flora, clear(0, 1), "x = 0 removed again");
    step(&mut delta, &mut flora, clear(31, 1), "every stand removed");
    assert_eq!(delta.cells().count(), 0, "nothing left standing");
}
