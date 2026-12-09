//! COVER-WIRE: the switch's mechanism through the snapshot copier (the hosted app's feed)
//! and the brick build, on a hand-laid field. Mechanism only: which faces, tufts and bricks
//! come out, never the looks' numbers.
use super::*;
use crate::sink::gpu::voxel::snapshot::{Mirror, PackSnapshot, SnapshotCopier};
use crate::voxel::tufts::is_tuft;
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_flora::{CoverStock, FieldCell, Flora, GroundCover};

/// A 32 x 12 x 4 world, soil up to `y` 3 everywhere.
fn world() -> World {
    let (w, h, d) = (32, 12, 4);
    let mut world = World::empty(Config { width: w, height: h, depth: d, ..Config::default() });
    for z in 0..d {
        for x in 0..i64::from(w) {
            for y in 0..=3 {
                world.apply(VoxelCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A full-grown stock of `species` at `cover` (its per-face base at the species' most, its
/// foliage at its cap).
fn stock(config: &FloraConfig, species: Species, cover: f64) -> CoverStock {
    let sc = config.species(species);
    let wood = sc.wood_max * cover;
    CoverStock {
        species, cover, wood, foliage: sc.alpha * wood, reserve: 0.0, mineral: 0.0, aeration_stress: 0.0,
        cured: false, dry_s: 0.0, defence: 0.0, light: 0.0, moisture: 1.0, water_m3: 0.0, parcel: 0.0,
    }
}

/// A field from cells laid by hand (saved compact, loaded like a save).
fn field(mut cells: Vec<FieldCell>) -> GroundCover {
    cells.sort_by_key(|c| c.site);
    let cells = cubarium_voxel::statecodec::compact::encode(&cells);
    serde_json::from_value(serde_json::json!({ "cells": cells })).expect("a field")
}

/// Springturf on `x` 2..7 and 20..23 (two bricks), velvetpad on `x` 9..11 and stonecushion
/// on 12..14, all along `z` 2 on the soil top (`y` 3); `edit` changes each stock.
fn meadow(config: &FloraConfig, edit: impl Fn(u32, &mut CoverStock)) -> GroundCover {
    let mut cells = Vec::new();
    for x in (2..7).chain(9..15).chain(20..23) {
        let species = match x {
            9..=11 => Species::Velvetpad,
            12..=14 => Species::Stonecushion,
            _ => Species::Springturf,
        };
        let mut s = stock(config, species, 1.0);
        edit(x, &mut s);
        cells.push(FieldCell { site: Site { x, y: 3, z: 2 }, faces: 1, stocks: vec![s] });
    }
    field(cells)
}

fn rig() -> (World, Flora, cubarium_voxel_fauna::Fauna) {
    let fc = FloraConfig { step_every: 10, ..FloraConfig::default() };
    (world(), Flora::new(fc), cubarium_voxel_fauna::Fauna::new(cubarium_voxel_fauna::FaunaConfig::default()))
}

/// One fill of `copier` from `flora` with `f` as its field at `tick`: the snapshot's stands
/// (as the pack reads them) and its cover faces.
fn fill(copier: &mut SnapshotCopier, world: &World, flora: &Flora, fauna: &cubarium_voxel_fauna::Fauna, f: &GroundCover, tick: u64, snap: &mut PackSnapshot) -> (Vec<Stand>, Option<Arc<CoverFaces>>) {
    let view = FloraView { field: f, tick, ..flora.view() };
    copier.fill(&world.view(), view, fauna.view(), snap);
    let mut mirror = Mirror::default();
    mirror.apply(snap);
    let (_, fl, _) = mirror.views(snap);
    (fl.stands.to_vec(), snap.cover_faces())
}

#[test]
fn with_the_switch_off_the_tufts_stay_and_nothing_new_is_fed() {
    let (world, flora, fauna) = rig();
    let f = meadow(flora.config(), |_, _| {});
    let mut copier = SnapshotCopier::new(1);
    copier.set_cover_looks(false);
    let mut snap = PackSnapshot::default();
    let (stands, cover) = fill(&mut copier, &world, &flora, &fauna, &f, 0, &mut snap);
    let tufts: Vec<Species> = stands.iter().filter(|s| is_tuft(s.id)).map(|s| s.species).collect();
    assert_eq!(tufts.len(), 14, "one tuft a covered face, as before");
    for sp in SPECIES {
        assert!(tufts.contains(&sp), "{sp:?} still drawn as tufts");
    }
    assert!(cover.is_none(), "switch off: no cover faces fed");
}

#[test]
fn with_the_switch_on_the_three_species_feed_bricks_and_drop_their_tufts() {
    let (world, flora, fauna) = rig();
    let f = meadow(flora.config(), |_, _| {});
    let mut copier = SnapshotCopier::new(1);
    copier.set_cover_looks(true);
    let mut snap = PackSnapshot::default();
    let (stands, cover) = fill(&mut copier, &world, &flora, &fauna, &f, 0, &mut snap);
    assert!(stands.iter().all(|s| !is_tuft(s.id)), "no tufts of the drawn species: {:?}",
        stands.iter().filter(|s| is_tuft(s.id)).map(|s| (s.site, s.species)).collect::<Vec<_>>());
    let cover = cover.expect("switch on: the faces are fed");
    let count = |sp: Species| cover.faces.iter().filter(|f| f.face.species == sp).count();
    assert_eq!([count(Species::Springturf), count(Species::Velvetpad), count(Species::Stonecushion)], [8, 3, 3]);
    // The support (y 3) is solid and the voxel above it open, as the world has them.
    let one = cover.faces[0];
    assert_eq!((one.solid_at(0, 0, 0), one.solid_at(0, 1, 0)), (Some(true), Some(false)));

    let built = build(&cover, &mut BrickCache::default()).expect("the bricks build");
    for (i, sp) in SPECIES.iter().enumerate() {
        let bricks: Vec<&Brick> = built.bricks.iter().filter(|b| usize::from(b.key.look) == i).collect();
        assert!(!bricks.is_empty(), "{sp:?} has bricks");
        for b in bricks {
            assert!(b.model.levels.iter().any(|l| !l.faces.is_empty()), "{sp:?}'s brick draws faces");
            assert_eq!(b.place(), FinePlace::Meadow { pos: b.pos, layered: true, still: i != 0 },
                "the grass sways with the meadow's wind, the mosses stand still");
            assert_eq!(b.key.id() & KEY, KEY);
        }
    }
    assert_eq!(built.flat.len(), 8, "the grass's flat paint, a face each");
    assert_eq!(built.quarters.len(), 6, "the mosses' quarter paint, a face each");
}

#[test]
fn a_cover_change_in_the_field_reaches_the_feed_and_rebuilds_only_its_brick() {
    let (world, flora, fauna) = rig();
    let config = flora.config().clone();
    let mut copier = SnapshotCopier::new(1);
    copier.set_cover_looks(true);
    let mut snap = PackSnapshot::default();
    let whole = meadow(&config, |_, _| {});
    let (_, first) = fill(&mut copier, &world, &flora, &fauna, &whole, 0, &mut snap);
    let first = first.expect("fed");
    let mut cache = BrickCache::default();
    let a = build(&first, &mut cache).expect("built");

    // Within the plant step, the same list (nothing re-read, nothing to build).
    let (_, again) = fill(&mut copier, &world, &flora, &fauna, &whole, 5, &mut snap);
    assert!(Arc::ptr_eq(&first, &again.expect("fed")), "within a plant step the list is kept");

    // A plant step on: the face at x 4 bare, the one at x 5 grazed to a tenth.
    let changed = meadow(&config, |x, s| {
        if x == 4 { s.cover = 0.0; }
        if x == 5 { s.foliage *= 0.1; }
    });
    let (_, next) = fill(&mut copier, &world, &flora, &fauna, &changed, 10, &mut snap);
    let next = next.expect("fed");
    assert!(!Arc::ptr_eq(&first, &next), "the next plant step reads the field again");
    let at = |faces: &CoverFaces, x: u32| faces.faces.iter().find(|f| f.face.site.x == x).map(|f| f.face);
    assert!(at(&next, 4).is_none(), "the bared face is gone from the feed");
    assert!(at(&next, 5).expect("grazed face").fill < at(&first, 5).expect("full face").fill, "the grazed face's fill fell");

    let b = build(&next, &mut cache).expect("built");
    let key = BrickKey::of(0, Site { x: 4, y: 3, z: 2 });
    let model = |built: &Built| built.bricks.iter().find(|b| b.key == key).map(|b| b.model.clone()).expect("the brick");
    assert_ne!(*model(&a), *model(&b), "the changed brick draws otherwise");
    assert_eq!(b.rebuilt, 1, "only the changed brick is built again");
    assert_eq!(b.reused, a.bricks.len() - 1, "every other brick keeps its model");
    let far = BrickKey::of(0, Site { x: 20, y: 3, z: 2 });
    let same = |built: &Built| built.bricks.iter().find(|b| b.key == far).map(|b| b.model.clone()).expect("the far brick");
    assert!(Arc::ptr_eq(&same(&a), &same(&b)), "an unchanged brick is the same model");
}

/// Bricks of springturf at `xs` (one face each, full), as a build.
fn built_at(xs: &[u32], cache: &mut BrickCache, fill: f32) -> Built {
    let config = FloraConfig::default();
    let faces = xs.iter().map(|&x| {
        let face = FaceIn { site: Site { x, y: 3, z: 2 }, species: Species::Springturf, cover: 1.0, fill, size: 1.0,
            cured: false, moisture: 1.0, defence: 0.0, stripped: false, parcel: 0.0, colours: colours(&config, Species::Springturf) };
        CoverFace { face, solid: 0b111_111_111 }
    }).collect();
    build(&CoverFaces { faces, width: 64, height: 12, depth: 4, wrap_z: false, tick: 0 }, cache).expect("built")
}

#[test]
fn the_scene_puts_only_changed_and_new_bricks_and_reuses_a_gone_bricks_slot() {
    let mut cache = BrickCache::default();
    let mut scene = CoverScene::default();
    // Bricks at x 0, 8 and 16.
    scene.take(built_at(&[1, 9, 17], &mut cache, 1.0));
    let models = scene.whole(5);
    assert_eq!((models.len(), scene.count, scene.base), (3, 3, Some(5)));
    assert_eq!(scene.owed(), 0);
    let slot_of = |scene: &CoverScene, x: u32| scene.instances(5).into_iter()
        .find(|i| i.key == BrickKey::of(0, Site { x, y: 3, z: 2 }).id()).map(|i| i.model);
    let at8 = slot_of(&scene, 9).expect("brick 8");

    // Brick 8 grazed (its cells change), brick 16 gone, brick 24 new; brick 0 as it was.
    let mut next = built_at(&[1, 17], &mut cache, 1.0);
    let other = built_at(&[9, 25], &mut BrickCache::default(), 0.6);
    assert_eq!(other.bricks.len(), 2, "the grazed brick still draws");
    next.bricks.retain(|b| b.key.x == 0);
    next.bricks.extend(other.bricks);
    let at16 = slot_of(&scene, 17).expect("brick 16");
    scene.take(next);
    assert_eq!(scene.owed(), 2, "the changed and the new brick are owed, the kept one is not");
    let puts = scene.puts(usize::MAX);
    let slots: Vec<usize> = puts.iter().map(|(s, _)| *s + 5).collect();
    assert!(slots.contains(&at8), "the changed brick keeps its slot");
    assert!(slots.contains(&at16), "the new brick takes the gone brick's slot");
    assert_eq!(scene.count, 3, "no slot added");
    assert_eq!(scene.instances(5).len(), 3, "one instance a brick drawn");
    assert!(slot_of(&scene, 17).is_none(), "the gone brick is not drawn");
    assert_eq!(scene.puts(usize::MAX).len(), 0, "nothing left owed");
}

#[test]
fn bricks_carry_a_coarser_one_voxel_level_with_fewer_faces() {
    let config = FloraConfig::default();
    let mut faces = Vec::new();
    for (sp, x0) in [(Species::Springturf, 0u32), (Species::Velvetpad, 8), (Species::Stonecushion, 16)] {
        let col = colours(&config, sp);
        for dz in 0..8 {
            for dx in 0..8 {
                let face = FaceIn {
                    site: Site { x: x0 + dx, y: 3, z: dz },
                    species: sp,
                    cover: 1.0,
                    fill: 1.0,
                    size: 1.0,
                    cured: false,
                    moisture: 1.0,
                    defence: 0.0,
                    stripped: false,
                    parcel: 0.0,
                    colours: col,
                };
                faces.push(CoverFace { face, solid: 0b111_111_111 });
            }
        }
    }
    let built = build(&CoverFaces { faces, width: 32, height: 12, depth: 8, wrap_z: false, tick: 0 }, &mut BrickCache::default()).expect("built");
    assert_eq!(built.bricks.len(), 3);
    for b in &built.bricks {
        assert_eq!(b.model.levels.len(), 4, "brick {:?}: 0.125, 0.25, 0.5, 1.0", b.key);
        assert_eq!(b.model.levels[2].size, 0.5);
        assert_eq!(b.model.levels[3].size, 1.0);
        assert!(!b.model.levels[3].faces.is_empty(), "brick {:?}: 1-voxel level has faces", b.key);
        assert!(b.model.levels[3].faces.len() < b.model.levels[2].faces.len(),
            "brick {:?}: 1-voxel level ({}) should have fewer faces than 0.5-voxel level ({})",
            b.key, b.model.levels[3].faces.len(), b.model.levels[2].faces.len());
    }
}
