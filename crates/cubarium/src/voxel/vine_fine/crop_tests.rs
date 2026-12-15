use super::{Cell, Config, Face, FaceDir, live::{Publisher, Source, StampCache}};
use cubarium_voxel::{CellEdit, Material, Topology, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, VineSeed};

// The first two walls touch across the Z seam. The last vine lives in a brick
// starting at x=8, six cells from the cropped support at x=2.
const CROPPED: Cell = [0, 0, 0];
const ACROSS: Cell = [0, 0, 2];
const OTHER: Cell = [1, 0, 0];

fn seed(x: u32, z: u32) -> VineSeed {
    VineSeed {
        root: Site { x: x - 1, y: 3, z },
        first: Face::new(x, 4, z, FaceDir::NegX),
        reserve: 1.,
        lineage: None,
    }
}

fn walls() -> (World, Flora, Publisher) {
    let mut world = World::empty(Config {
        width: 24, height: 8, depth: 24, topology: Topology::Torus, soil_hold_deg: 0.0, ..Config::default()
    });
    let mut flora = Flora::new(FloraConfig::default());
    for (x, z) in [(2, 0), (2, 23), (12, 3)] {
        world.apply_batch(&[
            CellEdit { x: i64::from(x) - 1, y: 3, z, material: Material::Soil },
            CellEdit { x: x.into(), y: 4, z, material: Material::Rock },
        ]);
        flora.seed_vine(&world, seed(x, z)).unwrap();
    }
    let mut publisher = Publisher::default();
    publisher.update(&world.view(), flora.view(), false, true, &[]);
    (world, flora, publisher)
}

#[test]
fn crop_refreshes_both_sides_of_the_seam_and_keeps_unrelated_work() {
    let (world, mut flora, mut publisher) = walls();
    let before = publisher.source.clone().unwrap();
    flora.crop(seed(2, 0).first, flora.config().latticevine.leaf_mass).unwrap();
    publisher.update(&world.view(), flora.view(), false, false, &[]);
    let after = publisher.source.unwrap();
    let mut fresh = Publisher::default();
    fresh.update(&world.view(), flora.view(), false, true, &[]);
    let fresh = fresh.source.unwrap();

    let cache = StampCache::default();
    for b in [CROPPED, ACROSS, OTHER] {
        for level in 0..3 {
            let bake = |source: &Source, cache: Option<&StampCache>| {
                let (quads, runs) = source.bake_with_owners(b, level, cache);
                let owners: Vec<_> = runs.iter().map(|r| (r.end, r.face, r.owner)).collect();
                (quads, owners)
            };
            let old = bake(&before, Some(&cache));
            let want = bake(&fresh, None);
            if level == 0 {
                assert!(!old.0.is_empty(), "expected a visible vine in {b:?}");
                assert_eq!(old.0 != want.0, b != OTHER, "crop footprint in {b:?}");
            }
            // A reader reuses a mesh by revision and shares face stamps across bakes.
            let got = if before.bricks[&b] == after.bricks[&b] {
                old
            } else {
                bake(&after, Some(&cache))
            };
            assert!(got == want, "stale geometry or picks at {b:?}, level {level}");
        }
    }
    assert_eq!(before.membership, after.membership);
    assert!(!after.changes.back().unwrap().1.contains(&OTHER));
    assert_eq!(before.bricks[&OTHER], after.bricks[&OTHER], "unrelated mesh discarded");
}

#[test]
fn replacing_a_cropped_vine_still_revises_the_wider_ownership_area() {
    let (world, mut flora, mut publisher) = walls();
    let first = seed(2, 0);
    flora.crop(first.first, flora.config().latticevine.leaf_mass).unwrap();
    publisher.update(&world.view(), flora.view(), false, false, &[]);
    let cropped = publisher.source.clone().unwrap();
    assert_eq!(flora.clear_vines_at(first.root), 1);
    flora.seed_vine(&world, first).unwrap();
    publisher.update(&world.view(), flora.view(), false, false, &[]);
    let replaced = publisher.source.unwrap();
    assert_ne!(cropped.bricks[&OTHER], replaced.bricks[&OTHER]);
    assert!(replaced.changes.back().unwrap().1.contains(&OTHER));
    assert_ne!(cropped.membership.get(&OTHER), replaced.membership.get(&OTHER));
}
