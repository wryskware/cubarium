//! **BUNCH-FIX: each vine pays for its own faces of a bunched bloom** (the parent's rule,
//! 2026-12-07). A bunch stands for faces that two vines may own; each vine pays the nectar and
//! fruit of its own faces from its own reserve, as before bunches, so what a vine spends does
//! not depend on where its bloom's bunches hang.
//!
//! The fixture sets every knob it reads; no shipped value is asserted.

use std::collections::{BTreeMap, BTreeSet};

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, VineId, VineSeed};

const DEPTH: u32 = 16;

fn ticks(seconds: f64) -> usize {
    (seconds / DT).round() as usize
}

fn wf(y: u32, z: u32) -> Face {
    Face::new(6, y, z, FaceDir::NegX)
}

/// A wet soil plain at 0.25 m with a rock wall at `x = 6`, `y = 1..=12`, `z = 0..16` on a ring;
/// the day held at noon.
fn world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: 12,
        height: 18,
        depth: DEPTH,
        voxel_m: 0.25,
        seed: 5,
        topology: Topology::Ring,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..DEPTH {
        for x in 0..12i64 {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    world
}

/// No spreading, sisters or drinking; every bloom starts on the first step (no rest); blooms
/// of about 30 faces from 4 m root cubes; bunches in squares of `square`.
fn config(square: u32) -> FloraConfig {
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
    v.spur_reserve_min = 1e-9;
    v.faces_per_bloom = 30.0;
    v.bloom_span_m = 4.0;
    v.bunch_square = square;
    c
}

/// Vine A owns column `col` (rows 3..=10), vine B every column past it (the wall does not
/// wrap, so the columns before A's stay bare); both rich.
fn two_vines(square: u32, col: u32) -> (World, Flora, VineId, VineId) {
    let world = world();
    let mut flora = Flora::new(config(square));
    let seed = |flora: &mut Flora, z: u32| {
        flora.seed_vine(&world, VineSeed { root: Site { x: 5, y: 2, z }, first: wf(3, z), reserve: 1.0, lineage: None }).expect("fixture: the vine roots")
    };
    let a = seed(&mut flora, col);
    for y in 4..=10 {
        assert!(flora.cover_face(&world, a, wf(y, col), 1.0), "fixture: A covers its column");
    }
    let b = seed(&mut flora, col + 1);
    for z in col + 1..DEPTH {
        for y in 3..=10 {
            if (y, z) != (3, col + 1) {
                assert!(flora.cover_face(&world, b, wf(y, z), 1.0), "fixture: B covers {:?}", wf(y, z));
            }
        }
    }
    (world, flora, a, b)
}

fn reserve(flora: &Flora, id: VineId) -> f64 {
    flora.view().cover.vines().iter().find(|v| v.id == id).expect("the vine lives").reserve
}

/// The bunch faces of a one-vine probe of the same cover (where bunches hang is a function of
/// the cover, not of its owners).
fn probe_bunches(col: u32) -> BTreeSet<Face> {
    let (mut w, mut flora, _, _) = two_vines(4, col);
    flora.step(&mut w);
    let c = &flora.view().cover;
    let mut out = BTreeSet::new();
    for v in c.vines() {
        for cf in c.faces_of(v.id) {
            let slot = c.slot(cf.face).expect("a slot");
            if c.bunch_carry(slot) > 0.0 {
                out.insert(cf.face);
            }
        }
    }
    out
}

/// **Each vine spends the same whatever the square, and each bloom sets the same fruit.** Vine
/// A owns one column holding a bunch, so A's bunch stands for faces of B's (and B's bunches for
/// A's). Through a bloom's opening, the nectar given back and the fruit set, each vine's
/// reserve with bunches in squares of 4 ends where it does with every face its own bunch
/// (a square of one: nobody pays for another's face), each bloom's fruit is the same, and the
/// books close.
#[test]
fn each_vine_pays_for_its_own_faces_of_a_bunched_bloom() {
    // A column of the near half holding a bunch, its bloom mixed with B's faces.
    let col = (2..DEPTH / 2)
        .find(|&z| probe_bunches(z).iter().any(|f| f.z == z))
        .expect("fixture: a column holding a bunch");
    let run = |square: u32| {
        let (mut w, mut flora, a, b) = two_vines(square, col);
        let vc = flora.config().latticevine.clone();
        for _ in 0..ticks(vc.bud_s + vc.flower_s + 1.0) {
            flora.step(&mut w);
        }
        let v = flora.view();
        for (name, got, want) in [
            ("organic", v.organic(), v.ledger.expected_organic()),
            ("energy", v.energy(), v.ledger.expected_energy()),
        ] {
            assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "square {square}: the {name} ledger closes: {got} against {want}");
        }
        let c = &v.cover;
        let mut fruit: BTreeMap<Face, f64> = BTreeMap::new();
        let mut mixed = 0;
        let mut by_bloom: BTreeMap<Face, BTreeSet<VineId>> = BTreeMap::new();
        for vine in c.vines() {
            for cf in c.faces_of(vine.id) {
                *fruit.entry(c.bloom_of(cf.face)).or_default() += cf.fruit;
                by_bloom.entry(c.bloom_of(cf.face)).or_default().insert(vine.id);
            }
        }
        mixed += by_bloom.values().filter(|o| o.len() > 1).count();
        (reserve(&flora, a), reserve(&flora, b), fruit, mixed)
    };
    let (a1, b1, fruit1, _) = run(1);
    let (a4, b4, fruit4, mixed) = run(4);
    assert!(mixed >= 1, "fixture: a bloom of both vines");
    assert!((a4 - a1).abs() <= 1e-9, "vine A spends for its own faces: {a4} in bunches, {a1} face by face");
    assert!((b4 - b1).abs() <= 1e-9, "vine B spends for its own faces: {b4} in bunches, {b1} face by face");
    assert_eq!(fruit1.keys().collect::<Vec<_>>(), fruit4.keys().collect::<Vec<_>>(), "fixture: the same blooms");
    for (name, want) in &fruit1 {
        assert!(*want > 0.0, "fixture: bloom {name:?} set fruit");
        assert!((fruit4[name] - want).abs() <= 1e-9 * want, "bloom {name:?}: fruit {} in bunches, {want} face by face", fruit4[name]);
    }
}
