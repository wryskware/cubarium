//! **APP-SHARES-TESTS (independent pass): the renderer's published cover.** On main the
//! renderer read the live cover itself (`Flora::shared_cover`). Now it reads a publication
//! ([`RenderCover::read`]) that copies part of it. The law: everything the renderer reads of
//! the cover answers as the live cover does, to the bit, whatever the layer went through; a
//! publication never shows another cover's or an older state's picture; holding one changes
//! nothing the simulation saves.
//!
//! The renderer's reads of the cover (crates/cubarium/src/sink/gpu/encode.rs,
//! encode_changes.rs, voxel.rs; crates/cubarium/src/voxel/stand.rs, stand_delta.rs,
//! effects/colony.rs, voxel/mod.rs) are `iter`, `vines`, `vine`, `face`, `face_count`, `draw`,
//! `face_draws` and `flowers`; [`same_as_live`] compares every one of them, `face` at every
//! face of the world box (covered or not), and a few the renderer does not use today
//! (`flowers_in_slots`, `faces`).
//!
//! The world: a soil floor, a rock wall with a rock overhang on one side (wall faces both
//! sides, undersides under the overhang), three vines flood-filled over it, flowers and fruit
//! set by hand; then stepped (no water: vines starve and shed faces, slots swap-removed),
//! sipped, cleared by the editor, painted again, saved and loaded (the face lookup unbuilt),
//! cloned.

use std::sync::Arc;

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{snapshot, Cover, Face, FaceDir, Flora, FloraConfig, RenderCover, Site, SpurPhase, VineId, VineSeed};

const V: f64 = 0.25;
const W: u32 = 16;
const H: u32 = 10;
const D: u32 = 12;
const WALL: u32 = 8;

fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let mut set = |x: u32, y: u32, z: u32, material| w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=2 {
                set(x, y, z, Material::Soil);
            }
        }
    }
    for z in 2..=9 {
        for y in 3..=6 {
            set(WALL, y, z, Material::Rock);
        }
        // The overhang west of the wall: undersides at y = 6, x 5..=7.
        for x in 5..WALL {
            set(x, 6, z, Material::Rock);
        }
    }
    w
}

/// Every face a vine could hold in the world box.
fn all_faces() -> Vec<Face> {
    let mut out = Vec::new();
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                out.extend(FaceDir::ALL.map(|d| Face::new(x, y, z, d)));
            }
        }
    }
    out
}

/// Vines founded at `(root, first)`, then flood-filled in turn over eligible faces, each up
/// to its cap.
fn vines(flora: &mut Flora, world: &World, seeds: &[(Site, Face, usize)]) {
    let ids: Vec<VineId> = seeds
        .iter()
        .map(|&(root, first, _)| flora.seed_vine(world, VineSeed { root, first, reserve: 0.02, lineage: None }).expect("fixture: a vine founded"))
        .collect();
    let faces = all_faces();
    let mut n = vec![1; ids.len()];
    loop {
        let mut grew = false;
        for (k, &id) in ids.iter().enumerate() {
            for &f in &faces {
                if n[k] < seeds[k].2 && flora.cover_face(world, id, f, 0.3 + 0.7 * f64::from((f.x + f.y + f.z) % 3) / 2.0) {
                    n[k] += 1;
                    grew = true;
                    break;
                }
            }
        }
        if !grew {
            return;
        }
    }
}

/// The scene: three vines (the wall's west side and its undersides, its east side, and a
/// second west vine competing), a third of the faces in flower and a sixth in fruit.
fn scene() -> (World, Flora) {
    let world = world();
    let mut flora = Flora::new(FloraConfig { voxel_m: V, step_every: 1, ..FloraConfig::default() });
    vines(&mut flora, &world, &[
        (Site { x: WALL - 1, y: 2, z: 3 }, Face::new(WALL, 3, 3, FaceDir::NegX), 40),
        (Site { x: WALL + 1, y: 2, z: 5 }, Face::new(WALL, 3, 5, FaceDir::PosX), 30),
        (Site { x: WALL - 1, y: 2, z: 9 }, Face::new(WALL, 3, 9, FaceDir::NegX), 25),
    ]);
    let faces: Vec<Face> = flora.view().cover.iter().map(|c| c.face).collect();
    let nectar = flora.config().latticevine.nectar_per_flower();
    for (k, &f) in faces.iter().enumerate() {
        match k % 6 {
            0 | 3 => assert!(flora.set_spur(f, SpurPhase::Flower, nectar * (0.25 + 0.1 * (k % 5) as f64))),
            1 => assert!(flora.set_spur(f, SpurPhase::Fruit, 1e-4)),
            _ => {}
        }
    }
    let v = flora.view();
    assert_eq!(v.cover.vines().len(), 3, "fixture: three vines");
    assert!(v.cover.iter().any(|c| c.face.dir == FaceDir::Down), "fixture: undersides covered");
    assert!(v.cover.iter().any(|c| c.face.dir == FaceDir::PosX) && v.cover.iter().any(|c| c.face.dir == FaceDir::NegX), "fixture: both sides of the wall");
    assert!(v.cover.flowers().count() >= 10, "fixture: flowers");
    (world, flora)
}

/// Every read the renderer makes of the cover, on `picture`, answers as on `live`, to the bit
/// (Debug of the records: floats printed round-trip, so equal text is equal bits).
fn same_as_live(picture: &Cover, live: &Cover, what: &str) {
    let dbg = |x: &dyn std::fmt::Debug| format!("{x:?}");
    assert_eq!(picture.face_count(), live.face_count(), "{what}: face_count");
    assert_eq!(dbg(&picture.vines()), dbg(&live.vines()), "{what}: vines");
    assert_eq!(dbg(&picture.iter().collect::<Vec<_>>()), dbg(&live.iter().collect::<Vec<_>>()), "{what}: iter (storage order)");
    assert_eq!(dbg(&picture.draw()), dbg(&live.draw()), "{what}: draw");
    assert_eq!(dbg(&picture.face_draws().collect::<Vec<_>>()), dbg(&live.face_draws().collect::<Vec<_>>()), "{what}: face_draws");
    assert_eq!(dbg(&picture.flowers().collect::<Vec<_>>()), dbg(&live.flowers().collect::<Vec<_>>()), "{what}: flowers");
    assert_eq!(dbg(&picture.flowers_in_slots().collect::<Vec<_>>()), dbg(&live.flowers_in_slots().collect::<Vec<_>>()), "{what}: flowers_in_slots");
    assert_eq!(dbg(&picture.faces()), dbg(&live.faces()), "{what}: faces");
    for v in live.vines() {
        assert_eq!(dbg(&picture.vine(v.id)), dbg(&live.vine(v.id)), "{what}: vine {}", v.id);
    }
    let gone = live.vines().iter().map(|v| v.id).max().unwrap_or(0) + 1;
    assert!(picture.vine(gone).is_none() && picture.vine(0).is_none() == live.vine(0).is_none(), "{what}: vines not there");
    for f in all_faces() {
        let (p, l) = (picture.face(f), live.face(f));
        assert!(dbg(&p) == dbg(&l), "{what}: face {f:?}: {p:?} against the live {l:?}");
    }
}

/// The live cover's whole readable state, for comparing one moment with another.
fn record(c: &Cover) -> String {
    format!("{:?} {:?} {:?}", c.vines(), c.iter().collect::<Vec<_>>(), c.flowers_in_slots().collect::<Vec<_>>())
}

/// **Stepped, sipped, cleared, painted, loaded: every publication answers as the live
/// cover.** Published every tick (the renderer's copier), sometimes twice, with the previous
/// picture held across the step as a packet in flight is.
#[test]
fn every_publication_answers_every_renderer_read_as_the_live_cover() {
    let (mut world, mut flora) = scene();
    let mut publication = RenderCover::default();
    let mut held: Option<Arc<Cover>> = None;
    let mut cleared = None;
    for tick in 0..90u32 {
        match tick {
            20 => {
                let a = flora.view().cover.flowers().next().map(|c| c.face);
                if let Some(a) = a {
                    assert!(flora.take_nectar(a, 1e9).is_some());
                }
            }
            35 => {
                let root = flora.view().cover.vines()[0].root;
                let slots: Vec<Face> = flora.view().cover.iter().map(|c| c.face).collect();
                assert!(flora.clear_vines_at(root) > 0, "the editor clears a vine");
                cleared = Some(root);
                let moved = flora.view().cover.iter().enumerate().filter(|(s, c)| slots[*s] != c.face).count();
                assert!(moved > 0, "fixture: the clear swap-removed slots, moving other vines' faces");
            }
            45 => {
                // On the cleared vine's root: its faces are free again.
                flora.paint_vine(&world, cleared.unwrap(), 1.0).expect("the editor paints a vine");
            }
            60 => {
                // Saved and loaded unindexed: the cover read before any step indexes it (the
                // face lookup built on the first read of the unindexed layer).
                flora = snapshot::decode_unindexed(&snapshot::encode(&flora)).expect("the plants load");
                assert!(!flora.view().cover.indexed_for(flora.config()), "fixture: the loaded cover is not indexed yet");
            }
            0 => assert!(flora.view().cover.indexed_for(flora.config()), "fixture: the built cover is indexed"),
            _ => {}
        }
        let picture = publication.read(&flora);
        same_as_live(&picture, flora.view().cover, &format!("tick {tick}"));
        if tick % 7 == 0 {
            let again = publication.read(&flora);
            assert!(Arc::ptr_eq(&picture, &again), "tick {tick}: no write, the same picture");
        }
        held = Some(picture);
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    drop(held);
}

/// **The publication's cache.** Twice with no write: the same picture (no copy), even after
/// reads of the live cover. A write after a publication (a sip, which changes no count): the
/// next publication is the written cover, and the picture held across the write is what it
/// was. Another layer (a load) between publications: its own picture. Two layers sharing a
/// cover (a clone), one written: each publication shows its own layer, whichever was
/// published last.
#[test]
fn a_publication_follows_writes_loads_and_clones_and_a_held_picture_stays() {
    let (world, mut flora) = scene();
    let mut publication = RenderCover::default();
    let first = publication.read(&flora);
    let _ = flora.view().cover.face(Face::new(WALL, 3, 3, FaceDir::NegX));
    let _ = flora.view().cover.flowers().count();
    assert!(Arc::ptr_eq(&first, &publication.read(&flora)), "no write: the same picture");
    let was = record(&first);
    let a = flora.view().cover.flowers().next().unwrap().face;
    assert!(flora.take_nectar(a, 1e-7).is_some());
    let second = publication.read(&flora);
    assert!(!Arc::ptr_eq(&first, &second), "a sip: a new picture");
    same_as_live(&second, flora.view().cover, "after a sip");
    assert_eq!(record(&first), was, "the picture held across the sip is unchanged");
    assert!(second.face(a).unwrap().nectar < first.face(a).unwrap().nectar, "fixture: the sip took nectar");
    // A visit (a counter on the bloom's faces) and a crop: writes that change no flower set.
    assert!(flora.visit_face(a));
    same_as_live(&publication.read(&flora), flora.view().cover, "after a visit");
    let leafy = flora.view().cover.iter().find(|c| c.leafiness > 0.0).unwrap().face;
    assert!(flora.crop(leafy, 1e-6).is_some());
    same_as_live(&publication.read(&flora), flora.view().cover, "after a crop");

    // Another layer read by the same publication: a different world state loaded.
    let mut other = snapshot::decode_in_world(&snapshot::encode(&flora), &world).expect("the plants load");
    let b = other.view().cover.flowers().nth(1).unwrap().face;
    assert!(other.take_nectar(b, 1e9).is_some());
    same_as_live(&publication.read(&other), other.view().cover, "the loaded layer");
    same_as_live(&publication.read(&flora), flora.view().cover, "back on the first layer");

    // A clone shares the cover until one of them writes.
    let mut twin = flora.clone();
    same_as_live(&publication.read(&twin), twin.view().cover, "the clone");
    assert!(twin.take_nectar(b, 1e9).is_some());
    let mine = RenderCover::default().read(&flora);
    same_as_live(&publication.read(&flora), flora.view().cover, "the original after the clone's write");
    same_as_live(&publication.read(&twin), twin.view().cover, "the clone after its write");
    assert!(flora.view().cover.face(b).unwrap().nectar > 0.0 && twin.view().cover.face(b).unwrap().nectar == 0.0, "fixture: the layers differ");
    same_as_live(&mine, flora.view().cover, "a second publication of the original");
    // The original written while the clone's picture is current.
    assert!(flora.take_nectar(b, 1e-7).is_some());
    same_as_live(&publication.read(&flora), flora.view().cover, "the original written after the clone was published");
}

/// **A held publication changes nothing the plants save.** Two twins, one published every
/// tick with each picture held across the next step and the editor's writes, one never
/// published: their saved bytes are equal after every tick.
#[test]
fn holding_publications_changes_no_saved_byte() {
    let (world, flora) = scene();
    let bytes = snapshot::encode(&flora);
    let (mut wa, mut wb) = (world.clone(), world);
    let mut a = snapshot::decode_in_world(&bytes, &wa).unwrap();
    let mut b = snapshot::decode_in_world(&bytes, &wb).unwrap();
    let mut publication = RenderCover::default();
    let mut held = Vec::new();
    for tick in 0..40u32 {
        held.push(publication.read(&a));
        if held.len() > 3 {
            held.remove(0);
        }
        if tick == 10 {
            for f in [&mut a, &mut b] {
                let x = f.view().cover.flowers().next().map(|c| c.face);
                if let Some(x) = x {
                    let _ = f.take_nectar(x, 1e9);
                }
            }
        }
        if tick == 20 {
            for f in [&mut a, &mut b] {
                let root = f.view().cover.vines()[0].root;
                assert!(f.clear_vines_at(root) > 0);
            }
        }
        wa.step();
        a.step_clocked(&mut wa, 1);
        wb.step();
        b.step_clocked(&mut wb, 1);
        assert!(snapshot::encode(&a) == snapshot::encode(&b), "tick {tick}: the plants' bytes");
        assert!(wa.save() == wb.save(), "tick {tick}: the world's bytes");
    }
}
