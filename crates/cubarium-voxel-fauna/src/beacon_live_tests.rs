//! **REFLEX-FIX: the beacons read live between plant steps** ([`Beacons::refresh`]). The
//! cached beacons — built at a plant step, their nectar and caps read live at their sources
//! on every later plant tick — must answer every query exactly as a fresh build at that
//! tick does: the list and the scent shares, the strongest flowers, whether the flowers
//! reach a smell floor, and the beacons near a point. Real ticks of a clocked plant layer
//! (several plant ticks between steps), withdrawals of every kind between them — sips at
//! stands and at vine faces, grazed caps, mycelium taken — and, in the second case, real
//! bellwings and capgnawers stepping beside them, their light readings and nectar plumes
//! compared too. Several seeds. No tuned number is asserted.

use super::*;
use crate::{Command, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Face, FaceDir, FaceLayer, Flora, FloraConfig, Site, SpurPhase, VineSeed,
};

const V: f64 = 0.25;
const W: u32 = 48;
const H: u32 = 24;
const D: u32 = 12;
const SURFACE_Y: u32 = 3;
const WALL_X: u32 = 30;
const STEP_EVERY: u32 = 5;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        self.next() as f64 / f64::from(1u32 << 31)
    }
}

/// A plain with a rock wall at `WALL_X` (a latticevine over its west faces, some in flower),
/// bloomcrowns and lanternberries in flower and glowcaps with caps scattered over it; the
/// plant layer on a clock of `STEP_EVERY` ticks. `(world, flora, vine faces, glowcap sites,
/// flowering stand sites)`.
fn scene(seed: u64) -> (World, Flora, Vec<Face>, Vec<Site>, Vec<Site>) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in SURFACE_Y + 1..=SURFACE_Y + 8 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y, z, material: Material::Rock });
        }
    }
    let mut fc = FloraConfig { step_every: STEP_EVERY, ..FloraConfig::default() };
    for sp in [Species::Bloomcrown, Species::Lanternberry] {
        fc.species_mut(sp).nectar_per_s = 1e-3;
        fc.species_mut(sp).nectar_cap = 2e-3;
    }
    let mut flora = Flora::new(fc);
    let mut flowering = Vec::new();
    let mut glowcaps = Vec::new();
    let mut taken = std::collections::BTreeSet::new();
    for k in 0..14 {
        let (x, z) = loop {
            let x = rng.below(u64::from(WALL_X - 2)) as u32;
            let z = rng.below(u64::from(D)) as u32;
            if taken.insert((x, z)) {
                break (x, z);
            }
        };
        let species = match k % 3 {
            0 => Species::Bloomcrown,
            1 => Species::Lanternberry,
            _ => Species::Glowcap,
        };
        let wood = flora.config().species(species).wood_max * (0.6 + 0.4 * rng.unit());
        if flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood }) {
            let site = Site { x, y: SURFACE_Y, z };
            if species == Species::Glowcap { glowcaps.push(site) } else { flowering.push(site) }
        }
    }
    let first = Face::new(WALL_X, SURFACE_Y + 1, 0, FaceDir::NegX);
    let id = flora
        .seed_vine(&world, VineSeed { root: Site { x: WALL_X - 1, y: SURFACE_Y, z: 0 }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine founder");
    let mut faces = vec![first];
    for z in 0..D {
        for y in SURFACE_Y + 1..=SURFACE_Y + 8 {
            let f = Face::new(WALL_X, y, z, FaceDir::NegX);
            if f != first && flora.cover_face(&world, id, f, 1.0) {
                faces.push(f);
            }
        }
    }
    for &f in &faces {
        if rng.below(3) == 0 {
            assert!(flora.set_spur(f, SpurPhase::Flower, 1e-4 * (0.2 + rng.unit())), "fixture: a flower on {f:?}");
        }
    }
    // Grow the stands into flower on the plant clock.
    for _ in 0..12 * STEP_EVERY {
        world.step();
        flora.step_clocked(&mut world, 1);
    }
    assert!(flora.view().stands.iter().any(|s| s.nectar > 0.0), "fixture: a stand in flower");
    assert!(flora.view().cover.flowers().next().is_some(), "fixture: a vine face in flower");
    assert!(!glowcaps.is_empty(), "fixture: glowcaps");
    (world, flora, faces, glowcaps, flowering)
}

/// Withdrawals of every kind a consumer makes between plant steps.
fn withdraw(rng: &mut Rng, flora: &mut Flora, faces: &[Face], glowcaps: &[Site], flowering: &[Site]) {
    for _ in 0..3 {
        let s = flowering[rng.below(flowering.len() as u64) as usize];
        let want = if rng.below(2) == 0 { 1e9 } else { 2e-4 * rng.unit() };
        let _ = flora.take_stand_nectar(s, want);
    }
    for _ in 0..4 {
        let f = faces[rng.below(faces.len() as u64) as usize];
        let want = if rng.below(2) == 0 { 1e9 } else { 3e-5 * rng.unit() };
        let _ = flora.take_nectar(f, want);
    }
    let g = glowcaps[rng.below(glowcaps.len() as u64) as usize];
    match rng.below(4) {
        0 => {
            let _ = flora.take_foliage_of(g, FaceLayer::Fungus, 1e9, &(i64::MIN..=i64::MAX));
        }
        1 => {
            let _ = flora.take_mycelium(g, 1e-3 * rng.unit());
        }
        _ => {
            let _ = flora.take_foliage_of(g, FaceLayer::Fungus, 1e-3 * rng.unit(), &(i64::MIN..=i64::MAX));
        }
    }
}

/// Every query of `cached` answers as `fresh`'s, at points over the whole plain.
fn assert_same(cached: &Beacons, fresh: &Beacons, rng: &mut Rng, what: &str) {
    assert_eq!(cached.list(), fresh.list(), "{what}: the list");
    assert_eq!(cached.scent, fresh.scent, "{what}: the scent shares");
    let ring = f64::from(W) * V;
    for _ in 0..24 {
        let p = (rng.unit() * ring, (f64::from(SURFACE_Y) + 1.0 + 6.0 * rng.unit()) * V, rng.unit() * f64::from(D) * V);
        for (spread, limit) in [(0.3, 1), (0.8, 6), (2.0, 40)] {
            let threshold = 1e-4 * rng.unit();
            let a: Vec<Beacon> = cached.strongest_flowers(p, cubarium_voxel::WrapM::ring(ring, f64::INFINITY), V, 1.0, spread, 1.0, threshold, limit).into_iter().map(|i| cached.list[i]).collect();
            let b: Vec<Beacon> = fresh.strongest_flowers(p, cubarium_voxel::WrapM::ring(ring, f64::INFINITY), V, 1.0, spread, 1.0, threshold, limit).into_iter().map(|i| fresh.list[i]).collect();
            assert_eq!(a, b, "{what}: the strongest flowers at {p:?}");
            for k in a.iter().map(|b| b.x) {
                assert!(k.is_finite());
            }
            for floor in [1e-3, 0.05, 0.5, 2.0] {
                assert_eq!(
                    cached.flowers_reach_floor(p, cubarium_voxel::WrapM::ring(ring, f64::INFINITY), V, 1.0, spread, 1.0, threshold, floor),
                    fresh.flowers_reach_floor(p, cubarium_voxel::WrapM::ring(ring, f64::INFINITY), V, 1.0, spread, 1.0, threshold, floor),
                    "{what}: the floor {floor} at {p:?}"
                );
            }
        }
        let r = 0.5 + 3.0 * rng.unit();
        let near = |bs: &Beacons| -> Vec<Beacon> {
            bs.nearby(p, cubarium_voxel::WrapM::ring(ring, f64::INFINITY), r)
                .into_iter()
                .map(|i| bs.list[i])
                .filter(|b| {
                    let (dx, dz) = crate::pose::wrapped_delta(p.0, p.2, b.x, b.z, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
                    let dy = b.y_m - p.1;
                    (dx * dx + dy * dy + dz * dz).sqrt() <= r
                })
                .collect()
        };
        assert_eq!(near(cached), near(fresh), "{what}: the beacons within {r} of {p:?}");
    }
}

/// **The live read equals a fresh build at every plant tick**, through withdrawals and plant
/// steps, and the live path is what answers between steps.
#[test]
fn live_beacons_answer_as_a_fresh_build_through_withdrawals_and_plant_steps() {
    for seed in [3, 17, 101, 4242] {
        let (mut world, mut flora, faces, glowcaps, flowering) = scene(seed);
        let mut rng = Rng(seed ^ 0x9e37);
        let nf = FaunaConfig::default().scent.nectar_full;
        let mut cached = Beacons::default();
        let (mut live_ticks, mut drops, mut rebuilds) = (0, 0, 0);
        for tick in 0..120 {
            withdraw(&mut rng, &mut flora, &faces, &glowcaps, &flowering);
            world.step();
            flora.step_clocked(&mut world, 1);
            let (view, fv) = (world.view(), flora.view());
            let key = cached.key;
            let built = cached.built.len();
            cached.refresh(&view, &fv, nf);
            if key.is_some() && cached.key == key && cached.built.len() == built {
                live_ticks += 1;
                drops += usize::from(cached.list.len() < cached.built.len());
            } else {
                rebuilds += 1;
            }
            let mut fresh = Beacons::default();
            fresh.refresh(&view, &fv, nf);
            assert_same(&cached, &fresh, &mut rng, &format!("seed {seed} tick {tick}"));
        }
        assert!(live_ticks > 0 && drops > 0 && rebuilds > 0, "seed {seed}: live {live_ticks}, with drops {drops}, rebuilds {rebuilds}");
    }
}

/// **A fixture's spur between plant steps** (matter introduced by hand) is read at once, as
/// a fresh build reads it.
#[test]
fn a_spur_set_between_plant_steps_is_seen_at_once() {
    let (mut world, mut flora, faces, _, _) = scene(9);
    let nf = FaunaConfig::default().scent.nectar_full;
    let mut cached = Beacons::default();
    let mut rng = Rng(9);
    // Onto a plant tick that is not a step.
    loop {
        world.step();
        flora.step_clocked(&mut world, 1);
        cached.refresh(&world.view(), &flora.view(), nf);
        if world.tick() % u64::from(STEP_EVERY) == 2 {
            break;
        }
    }
    let bare = *faces.iter().find(|&&f| !flora.view().cover.face(f).unwrap().in_flower()).expect("fixture: a bare face");
    assert!(flora.set_spur(bare, SpurPhase::Flower, 5e-4));
    world.step();
    flora.step_clocked(&mut world, 1);
    let (view, fv) = (world.view(), flora.view());
    cached.refresh(&view, &fv, nf);
    let mut fresh = Beacons::default();
    fresh.refresh(&view, &fv, nf);
    assert_same(&cached, &fresh, &mut rng, "after a spur");
}

/// **Bellwings and capgnawers at work**: their light readings and nectar plumes off the live
/// beacons equal those off a fresh build, tick after tick.
#[test]
fn readings_off_live_beacons_equal_a_fresh_builds_with_animals_feeding() {
    for seed in [5, 77] {
        let (mut world, mut flora, faces, glowcaps, flowering) = scene(seed);
        let mut rng = Rng(seed);
        let mut fauna = crate::Fauna::new(FaunaConfig::default());
        let teachers = fauna.config.teachers;
        for k in 0..8u32 {
            let founder = if k % 2 == 0 { Founder::Bellwing } else { Founder::Capgnawer };
            let (x, z) = (2 + 3 * k, (k * 5) % D);
            if fauna.apply(&world, Command::IntroduceFounder { x: i64::from(x), z, founder, stores: StartingStores::HUNGRY, heading_rad: 0.0 }) {
                let id = fauna.animals().last().unwrap().id;
                fauna.set_controller(id, crate::heuristic(founder, teachers));
            }
        }
        assert!(fauna.animals().len() >= 4, "fixture: animals");
        let nf = fauna.config.scent.nectar_full;
        for tick in 0..80 {
            if tick % 3 == 0 {
                withdraw(&mut rng, &mut flora, &faces, &glowcaps, &flowering);
            }
            world.step();
            flora.step_clocked(&mut world, 1);
            {
                let (view, fv) = (world.view(), flora.view());
                fauna.beacons.refresh(&view, &fv, nf);
                let mut fresh = fauna.clone();
                fresh.beacons = Beacons::default();
                fresh.beacons.refresh(&view, &fv, nf);
                assert_same(&fauna.beacons, &fresh.beacons, &mut rng, &format!("seed {seed} tick {tick}"));
                for a in fauna.animals() {
                    let what = format!("seed {seed} tick {tick} body {}", a.id);
                    assert_eq!(light_reading(&fauna, a, &view, 0.8), light_reading(&fresh, a, &view, 0.8), "{what}: light");
                    let Some(eye) = eye_of(&fauna.config, a, V) else { continue };
                    for floor in [0.0, 1e-6, 1e-3] {
                        assert_eq!(
                            crate::scent::nectar_plume_indexed(&fauna, &view, eye, a.id, floor),
                            crate::scent::nectar_plume_indexed(&fresh, &view, eye, a.id, floor),
                            "{what}: plume over {floor}"
                        );
                    }
                }
            }
            fauna.step_with(&world, &mut flora, 1);
        }
    }
}
