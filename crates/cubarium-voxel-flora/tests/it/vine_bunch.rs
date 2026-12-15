//! **FRUIT-BUNCH: a bloom flowers and fruits as a few big bunches** (Wrysk 2026-12-07: the
//! flowers and berries on every face "just form like a grid"; "lets do 3", fewer and bigger;
//! "we can totally change the sim to match the new visual"). Written from the brief:
//!
//! - a bloom's bunches carry its faces between them, and every bloom has one;
//! - only a bunch buds, flowers and fruits; every other face stays bare;
//! - a bloom's nectar and fruit are what its faces made one by one (the budget holds);
//! - a bite takes no more than the bunch holds, and two bites share it without making any.
//!
//! The fixture sets every knob it reads; no shipped value is asserted.

use std::collections::BTreeMap;

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};

fn ticks(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

/// A wet soil plain at 0.25 m with a rock wall at `x = 6` across `z = 0..16`, `y = 1..=12`,
/// the day held at noon. Its west faces `y = 3..=10` are covered by one vine whose purse pays
/// every spur; it never spreads, drinks or buds sisters. Every bloom starts on the first tick
/// (`spur_share` 1: no rest). Blooms of about `per_bloom` faces from 4 m root cubes; bunches
/// in squares of `square` faces.
fn wall(per_bloom: f64, square: u32) -> (World, Flora, Vec<Face>) {
    let (w, d) = (12u32, 16u32);
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 18,
        depth: d,
        voxel_m: 0.25,
        seed: 7,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..d {
        for x in 0..i64::from(w) {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    let mut c = FloraConfig::default();
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.spur_share = 1.0;
    v.bud_s = 2.0;
    v.flower_s = 4.0;
    v.fruit_s = 60.0;
    v.spent_s = 2.0;
    v.nectar_per_face_s = 1e-6;
    v.fruit_per_face_s = 2e-6;
    v.faces_per_bloom = per_bloom;
    v.bloom_span_m = 4.0;
    v.bunch_square = square;
    let mut flora = Flora::new(c);
    let wf = |y: u32, z: u32| Face::new(6, y, z, FaceDir::NegX);
    let id = flora
        .seed_vine(&world, VineSeed { root: Site { x: 5, y: 2, z: 0 }, first: wf(3, 0), reserve: 1e4, lineage: None })
        .expect("the vine roots");
    let mut faces = vec![wf(3, 0)];
    for z in 0..d {
        for y in 3..=10 {
            if (y, z) != (3, 0) {
                assert!(flora.cover_face(&world, id, wf(y, z), 1.0), "fixture: cover {:?}", wf(y, z));
                faces.push(wf(y, z));
            }
        }
    }
    (world, flora, faces)
}

/// Each bloom's faces with each one's bunch share (`Cover::bunch_carry`), the layer indexed.
fn blooms(flora: &mut Flora, w: &mut World, faces: &[Face]) -> BTreeMap<Face, Vec<(Face, f64)>> {
    // One step indexes the layer (the blooms are cut on the plants' first step).
    flora.step(w);
    let v = flora.view();
    let mut out: BTreeMap<Face, Vec<(Face, f64)>> = BTreeMap::new();
    for &f in faces {
        let name = v.cover.bloom_of(f);
        let slots = v.cover.bloom_slots(f);
        let slot = slots.iter().copied().find(|&s| v.cover.in_slot(s).is_some_and(|c| c.face == f)).expect("its own slot is in its bloom");
        out.entry(name).or_default().push((f, v.cover.bunch_carry(slot)));
    }
    out
}

/// **A bloom's bunches carry its faces, and every bloom has one.** For each bloom the shares
/// sum to its face count; a bunch carries the same share as the bloom's other bunches; with a
/// square of one every face is a bunch of its own, and with no squares (0) a bloom has exactly
/// one bunch, on its least face.
#[test]
fn a_blooms_bunches_carry_its_faces_and_every_bloom_has_one() {
    for (per_bloom, square) in [(30.0, 4), (8.0, 4), (30.0, 2), (30.0, 0), (30.0, 1)] {
        let (mut w, mut flora, faces) = wall(per_bloom, square);
        let got = blooms(&mut flora, &mut w, &faces);
        assert!(got.len() > 1, "fixture: several blooms ({per_bloom}, {square})");
        let mut bunches = 0;
        for (name, members) in &got {
            let n = members.len() as f64;
            let shares: Vec<f64> = members.iter().map(|m| m.1).filter(|&c| c > 0.0).collect();
            assert!(!shares.is_empty(), "bloom {name:?} ({per_bloom}, {square}) has a bunch");
            let sum: f64 = shares.iter().sum();
            assert!((sum - n).abs() <= 1e-9, "bloom {name:?}: its bunches carry {sum} of its {n} faces");
            let each = n / shares.len() as f64;
            assert!(shares.iter().all(|&c| (c - each).abs() <= 1e-9), "bloom {name:?}: equal shares, {shares:?}");
            match square {
                1 => assert_eq!(shares.len(), members.len(), "a square of one: every face its own bunch"),
                0 => {
                    assert_eq!(shares.len(), 1, "no squares: one bunch a bloom");
                    let on = members.iter().find(|m| m.1 > 0.0).expect("one").0;
                    assert_eq!(on, *name, "the one bunch hangs on the bloom's least face");
                }
                _ => {}
            }
            bunches += shares.len();
        }
        if square == 4 {
            // A square of 4 × 4 holds one spot. Rows y 4..=7 fill a row of four whole squares
            // (four spots); rows 3 and 8..=10 lie in eight partial squares (at most one spot
            // each); a bloom holding no spot adds its least face.
            assert!((4..=12 + got.len()).contains(&bunches), "{bunches} bunches on 128 faces in squares of 4");
            assert!(bunches < faces.len() / 4, "bunches are few: {bunches} on {} faces", faces.len());
        }
    }
}

/// The faces' phases and stocks now.
fn records(flora: &Flora, faces: &[Face]) -> Vec<cubarium_voxel_flora::CoveredFace> {
    faces.iter().map(|&f| *flora.view().cover.face(f).expect("covered")).collect()
}

/// **Only a bunch flowers and fruits, and a bloom makes what its faces made one by one.** The
/// same wall flowered with every face its own bunch (a square of one) and with bunches in
/// squares of 4: in flower, each bloom's nectar is the same; set, each bloom's fruit is the
/// same (no visits: every bunch at the pollination floor); off the bunches every face stays
/// bare holding nothing; and the books close.
#[test]
fn only_bunches_flower_and_a_bloom_makes_what_its_faces_made() {
    let run = |square: u32| {
        let (mut w, mut flora, faces) = wall(30.0, square);
        let shares = blooms(&mut flora, &mut w, &faces);
        let vc = flora.config().latticevine.clone();
        // Into the flower phase (the first step started every bloom; the bud is 2 s).
        for _ in 0..ticks(vc.bud_s + 0.5 * vc.flower_s) {
            flora.step(&mut w);
        }
        let in_flower = records(&flora, &faces);
        for _ in 0..ticks(0.5 * vc.flower_s + 1.0) {
            flora.step(&mut w);
        }
        let in_fruit = records(&flora, &faces);
        let v = flora.view();
        for (name, got, want) in [
            ("organic", v.organic(), v.ledger.expected_organic()),
            ("energy", v.energy(), v.ledger.expected_energy()),
        ] {
            assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "square {square}: the {name} ledger closes: {got} against {want}");
        }
        (shares, faces, in_flower, in_fruit)
    };
    let (_, faces, flower1, fruit1) = run(1);
    let (shares4, faces4, flower4, fruit4) = run(4);
    assert_eq!(faces, faces4, "fixture: the same wall");
    let bunch_at: BTreeMap<Face, f64> = shares4.values().flatten().copied().collect();
    let mut by_bloom: BTreeMap<Face, [f64; 4]> = BTreeMap::new();
    for (k, &f) in faces.iter().enumerate() {
        let name = shares4.iter().find(|(_, m)| m.iter().any(|x| x.0 == f)).expect("in a bloom").0;
        let e = by_bloom.entry(*name).or_default();
        e[0] += flower1[k].nectar;
        e[1] += flower4[k].nectar;
        e[2] += fruit1[k].fruit;
        e[3] += fruit4[k].fruit;
        assert_eq!(flower1[k].spur, SpurPhase::Flower, "{f:?}: a square of one, every face flowers");
        if bunch_at[&f] > 0.0 {
            assert_eq!(flower4[k].spur, SpurPhase::Flower, "{f:?}: a bunch flowers");
            assert_eq!(fruit4[k].spur, SpurPhase::Fruit, "{f:?}: a bunch sets fruit");
        } else {
            assert_eq!((flower4[k].spur, flower4[k].nectar), (SpurPhase::Bare, 0.0), "{f:?}: off the bunches no flower");
            assert_eq!((fruit4[k].spur, fruit4[k].fruit), (SpurPhase::Bare, 0.0), "{f:?}: off the bunches no fruit");
        }
    }
    for (name, [n1, n4, b1, b4]) in by_bloom {
        assert!(n1 > 0.0 && b1 > 0.0, "fixture: bloom {name:?} flowered and set");
        assert!((n1 - n4).abs() <= 1e-12 * n1.max(1.0), "bloom {name:?}: nectar {n4} in bunches, {n1} face by face");
        assert!((b1 - b4).abs() <= 1e-12 * b1.max(1.0), "bloom {name:?}: fruit {b4} in bunches, {b1} face by face");
    }
}

/// **A bite takes no more than the bunch holds, and two share it.** One bunch in fruit: a bite
/// asking more than it holds gets what it holds; two bites in turn whose asks sum past it get
/// the first's ask and then the rest; nothing is made; the books close.
#[test]
fn bites_at_a_bunch_take_no_more_than_it_holds() {
    let (mut w, mut flora, faces) = wall(30.0, 4);
    let shares = blooms(&mut flora, &mut w, &faces);
    let vc = flora.config().latticevine.clone();
    for _ in 0..ticks(vc.bud_s + vc.flower_s + 1.0) {
        flora.step(&mut w);
    }
    let bunch = shares.values().flatten().find(|m| m.1 > 0.0).expect("a bunch").0;
    let held = flora.spur_stock(bunch, SpurPhase::Fruit);
    assert!(held > 0.0, "fixture: the bunch is in fruit");
    // Two eaters in turn, each asking 0.7 of it.
    let first = flora.take_fruit_patch(&[bunch], 0.7 * held).expect("the first bite").organic;
    let second = flora.take_fruit_patch(&[bunch], 0.7 * held).expect("the second bite").organic;
    assert!((first - 0.7 * held).abs() <= 1e-15, "the first gets its ask: {first} of {held}");
    assert!((second - 0.3 * held).abs() <= 1e-12 * held, "the second gets the rest: {second}");
    assert_eq!(flora.spur_stock(bunch, SpurPhase::Fruit), 0.0, "the bunch is empty");
    assert!(flora.take_fruit_patch(&[bunch], held).is_none(), "an empty bunch gives nothing");
    let v = flora.view();
    assert!((v.organic() - v.ledger.expected_organic()).abs() <= 1e-9 * v.organic().max(1.0), "the books close");
}
