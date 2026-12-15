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
    Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed,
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
pub(super) fn scene(seed: u64) -> (World, Flora, Vec<Face>, Vec<Site>, Vec<Site>) {
    scene_on(seed, cubarium_voxel::Topology::Ring)
}

pub(super) fn scene_on(seed: u64, topology: cubarium_voxel::Topology) -> (World, Flora, Vec<Face>, Vec<Site>, Vec<Site>) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        topology,
        seed,
        day: DayClock { start_hour: 11.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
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
    // The whole step's clock: these read the beacons' live path between plant steps, and
    // spread (PLANT-SPREAD) every tick is some slice's step.
    let mut fc = FloraConfig { step_every: STEP_EVERY, plant_slices: 1, ..FloraConfig::default() };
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
        let site = Site { x, y: SURFACE_Y, z };
        if species == Species::Glowcap {
            let caps = flora.config().mycelium.troop_min_kg;
            flora.seed_troop(&world, site, caps, caps).unwrap();
            glowcaps.push(site);
        } else if flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood }) {
            flowering.push(site);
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
            if let Some(net) = flora.view().troop_at(g) { let _ = flora.take_caps(net, 1e9); }
        }
        1 => {
            let _ = flora.take_ground_mycelium(g, 1e-3 * rng.unit());
        }
        _ => {
            if let Some(net) = flora.view().troop_at(g) { let _ = flora.take_caps(net, 1e-3 * rng.unit()); }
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


#[test]
fn flower_phase_beacon_build_equals_full_scan_after_every_mutation() {
    for topology in [cubarium_voxel::Topology::Ring, cubarium_voxel::Topology::Torus] {
        let (mut world, mut flora, faces, glowcaps, flowering) = scene_on(23, topology);
        let full = FaunaConfig::default().scent.nectar_full;
        let check = |world: &World, flora: &Flora| {
            let (view, fv) = (world.view(), flora.view());
            let old = Beacons::build_sourced_with_flowers(&view, &fv, full,
                fv.cover.iter().enumerate().filter(|(_, f)| f.spur == SpurPhase::Flower));
            let indexed = Beacons::build_sourced(&view, &fv, full);
            assert_eq!(indexed, old);
            let mut beacons = Beacons::default();
            beacons.set_built(indexed.0, indexed.1, indexed.2);
            let p = (0.125, 1.5, 0.125);
            let ring = view.config.wrap_m();
            let distance = |b: &Beacon| {
                let (dx, dz) = ring.delta((p.0, p.2), (b.x, b.z));
                let dy = b.y_m - p.1;
                (dx * dx + dy * dy + dz * dz).sqrt()
            };
            if let Some(first) = old.0.first() {
                let edge = distance(first);
                for radius in [edge - 1e-12, edge, edge + 1e-12] {
                    let got: Vec<_> = beacons.nearby(p, ring, radius).into_iter()
                        .map(|i| beacons.list[i]).filter(|b| distance(b) <= radius).collect();
                    let expected: Vec<_> = old.0.iter().copied().filter(|b| distance(b) <= radius).collect();
                    assert_eq!(got, expected);
                }
            }
        };
        check(&world, &flora); // Warm before additions, phase changes and slot swaps.
        for &face in faces.iter().take(4) {
            assert!(flora.set_spur(face, SpurPhase::Flower, 0.01));
        }
        check(&world, &flora);
        let _ = flora.take_nectar(faces[0], 1.0); // Empty members must keep their geometric vote.
        assert!(flora.set_spur(faces[1], SpurPhase::Fruit, 0.02));
        let mut rng = Rng(29);
        withdraw(&mut rng, &mut flora, &faces, &glowcaps, &flowering);
        check(&world, &flora);
        for _ in 0..STEP_EVERY {
            world.step();
            flora.step_clocked(&mut world, 1);
        }
        check(&world, &flora); // Natural growth and phase transitions.
        world.apply(WorldCommand::SetMaterial { x: i64::from(WALL_X), y: SURFACE_Y + 2, z: 0, material: Material::Air });
        flora.step(&mut world);
        check(&world, &flora);
        let root = flora.view().cover.vines()[0].root;
        flora.clear_vines_at(root);
        check(&world, &flora); // Death and swap removal.
        let first = Face::new(WALL_X, SURFACE_Y + 1, 0, FaceDir::NegX);
        assert!(flora.seed_vine(&world, VineSeed { root, first, reserve: 100.0, lineage: None }).is_some());
        assert!(flora.set_spur(first, SpurPhase::Flower, 0.01));
        check(&world, &flora); // Birth after the index was warmed empty.
    }
}

#[test]
fn local_light_readings_equal_roster_scan_at_seams_edges_and_after_changes() {
    use cubarium_voxel::Topology;
    for topology in [Topology::Ring, Topology::Torus] {
        let mut world = World::empty(VoxelConfig { width: 35, height: 16, depth: 19,
            voxel_m: V, topology, soil_hold_deg: 0.0, ..VoxelConfig::default() });
        for x in 0..35 {
            for z in 0..19 {
                for y in 1..=SURFACE_Y {
                    world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
        let mut config = FaunaConfig::default();
        config.light.loom_tau_s = 0.0;
        config.perception.remote_hz = f64::from(crate::TICK_HZ);
        let mut fauna = crate::Fauna::new(config);
        assert!(fauna.apply(&world, Command::IntroduceAloft { pose: crate::Pose {
            x: 2.0, z: 2.0, y_m: 1.5, heading_rad: 0.0 },
            founder: Founder::Bellwing, stores: StartingStores::FULL }));
        let observer = fauna.animals()[0].id;
        for (x, z) in [(1, 1), (33, 17), (15, 10)] {
            assert!(fauna.apply(&world, Command::IntroduceFounder { x, z,
                founder: Founder::Lanternjaw, stores: StartingStores::FULL, heading_rad: 0.0 }));
            let id = fauna.animals().last().unwrap().id;
            let mut a = fauna.body_mut(id);
            a.founder_state.lure = 1.0;
            a.still_ticks = 0;
            a.state = crate::State::Resting;
        }
        let target = fauna.animals()[1].id;
        let mut readings = 0;
        for change in 0..6 {
            match change {
                1 => { fauna.body_mut(target).body *= 0.75; }, // growth changes geometry
                2 => { fauna.body_mut(target).founder_state.lure = 0.0;
                       fauna.body_mut(target).still_ticks = u64::MAX / 2; },
                3 => { world.apply(WorldCommand::SetMaterial { x: 0, y: 6, z: 0, material: Material::Rock }); },
                4 => { fauna.lane(|f| { f.animals.remove(1); }); },
                5 => { assert!(fauna.apply(&world, Command::IntroduceFounder { x: 2, z: 2,
                    founder: Founder::Lanternjaw, stores: StartingStores::FULL, heading_rad: 0.0 })); },
                _ => {}
            }
            for (x, z) in [(0.125, 0.125), (8.625, 4.625), (4.0, 2.0)] {
                let mut a = *fauna.animals().iter().find(|a| a.id == observer).unwrap();
                a.pose.x = x;
                a.pose.z = z;
                a.site.x = (x / V) as u32;
                a.site.z = (z / V) as u32;
                let view = world.view();
                let o = fauna.animals().last().unwrap();
                let g = crate::body_of(&fauna.config, o).unwrap();
                let eye = eye_of(&fauna.config, &a, V).unwrap();
                let (dx, dz) = view.config.wrap_m().delta((x, z), (o.pose.x, o.pose.z));
                let dy = crate::perception::base_m(o, V) + 0.5 * g.height_m - eye.1;
                let edge = (dx * dx + dy * dy + dz * dz).sqrt();
                for radius in [0.1, edge - 1e-12, edge, edge + 1e-12, 10.0] {
                    fauna.config_mut().founders[Founder::Bellwing.index()].senses.loom_m = radius;
                    let bodies = BodyLights::new(&fauna.config, fauna.animals(), &view, fauna.tick);
                    let old = light_reading_among(&fauna, None, &a, &view, 0.0, None);
                    let new = light_reading_among(&fauna, None, &a, &view, 0.0, Some(&bodies));
                    assert_eq!(new, old, "{topology:?} change={change} ({x},{z}) radius={radius}");
                    readings += usize::from(new.unwrap().looming > 0.0);
                }
            }
        }
        assert!(readings > 0, "fixture sees moving bodies");
    }
}

/// **FAUNA-MAPS M2: the plant clock's listed read is the whole live read** (`Beacons::refresh_clocked`):
/// the change list's entries re-read between plant steps leave every entry, share, place in the
/// list and query as the whole read and a fresh build leave them, through withdrawals of every
/// kind (and two refreshes a tick, the second a no-op), on a ring and a torus; and the listed
/// read is what answers between steps.
#[test]
fn the_listed_read_equals_the_whole_read_and_a_fresh_build() {
    for (seed, topology) in [(3, cubarium_voxel::Topology::Ring), (17, cubarium_voxel::Topology::Torus), (4242, cubarium_voxel::Topology::Ring)] {
        let (mut world, mut flora, faces, glowcaps, flowering) = scene_on(seed, topology);
        let mut rng = Rng(seed ^ 0x77);
        let nf = FaunaConfig::default().scent.nectar_full;
        let (mut listed, mut whole) = (Beacons::default(), Beacons::default());
        for tick in 0..120 {
            withdraw(&mut rng, &mut flora, &faces, &glowcaps, &flowering);
            world.step();
            flora.step_clocked(&mut world, 1);
            let (view, fv) = (world.view(), flora.view());
            listed.refresh_clocked(&view, &fv, nf, true);
            whole.refresh_clocked(&view, &fv, nf, false);
            let what = format!("seed {seed} {topology:?} tick {tick}");
            assert_eq!(listed.list, whole.list, "{what}: the list");
            assert_eq!(listed.scent, whole.scent, "{what}: the shares");
            assert_eq!(listed.live, whole.live, "{what}: the live places");
            assert_eq!(listed.built, whole.built, "{what}: the built entries");
            let mut fresh = Beacons::default();
            fresh.refresh(&view, &fv, nf);
            if topology == cubarium_voxel::Topology::Ring {
                assert_same(&listed, &fresh, &mut rng, &what);
            } else {
                assert_eq!(listed.list(), fresh.list(), "{what}: the list against a fresh build");
                assert_eq!(listed.scent, fresh.scent, "{what}: the shares against a fresh build");
            }
        }
        assert!(listed.listed > 0, "seed {seed}: the listed read answered ({} listed, {} whole)", listed.listed, listed.whole);
        assert_eq!(whole.listed, 0, "seed {seed}: the switch off reads whole");
    }
}

/// PLANT-SPREAD D: the beacon tree built on the pool is the serial build's, node for node
/// (bounds, shares to the bit, children, each leaf's entries in order), for random beacons of
/// both kinds, with ties on every axis, at sizes around the parallel threshold.
#[test]
fn the_tree_built_on_the_pool_is_the_serial_tree() {
    fn same(a: &BeaconNode, b: &BeaconNode) -> bool {
        let bits = |v: [f64; 3]| v.map(f64::to_bits);
        bits(a.lo) == bits(b.lo)
            && bits(a.hi) == bits(b.hi)
            && a.max_share.to_bits() == b.max_share.to_bits()
            && a.sum_share.to_bits() == b.sum_share.to_bits()
            && a.entries == b.entries
            && match (&a.children, &b.children) {
                (None, None) => true,
                (Some(x), Some(y)) => same(&x[0], &y[0]) && same(&x[1], &y[1]),
                _ => false,
            }
    }
    let mut rng = Rng(41);
    for n in [0usize, 9, PAR_MIN - 1, PAR_MIN, PAR_MIN + 777, 3 * PAR_MIN] {
        let list: Vec<Beacon> = (0..n)
            .map(|_| Beacon {
                kind: if rng.below(3) == 0 { BeaconKind::Glowcap } else { BeaconKind::Flower },
                // Coarse coordinates, so many beacons tie on an axis.
                x: rng.below(40) as f64 * 0.5,
                z: rng.below(40) as f64 * 0.5,
                y_m: rng.below(6) as f64 * 0.25,
                sky: rng.unit(),
                power: rng.unit(),
                moving: false,
                body: 0,
            })
            .collect();
        let scent: Vec<f64> = (0..n).map(|_| rng.unit() * 2.0).collect();
        let serial = BeaconNode::build(&list, &scent, (0..n).collect());
        for threads in [1usize, 2, 8] {
            let par = BeaconNode::build_parallel(&list, &scent, (0..n).collect(), threads);
            match (&serial, &par) {
                (None, None) => {}
                (Some(a), Some(b)) => assert!(same(a, b), "n {n} threads {threads}"),
                _ => panic!("n {n} threads {threads}: one tree is empty"),
            }
        }
    }
}

/// FIRST-TICK: a full beacon build split over the pool — the stands and the blooms read in
/// ranges, each beacon's sky marched on whichever thread reads it — is the serial build:
/// the same list, scent shares to the bit, sources and bloom members, in the same order. Each
/// build runs on a fresh clone of the world (a clone's sky memo starts empty, as a load's
/// does), so every sky is marched inside the split; then again on the warm memo. Ranges of one
/// item and of two, so every split point falls somewhere, and on a plant layer whose blooms are
/// not yet indexed (a decoded snapshot: every flower face its own bloom).
#[test]
fn a_beacon_build_split_over_the_pool_is_the_serial_build() {
    type Built = (Vec<Beacon>, Vec<f64>, Vec<Source>, Vec<(u32, Face)>);
    fn bits(b: &Built) -> (Vec<Beacon>, Vec<u64>, Vec<Source>, Vec<(u32, Face)>) {
        (b.0.clone(), b.1.iter().map(|x| x.to_bits()).collect(), b.2.clone(), b.3.clone())
    }
    let full = FaunaConfig::default().scent.nectar_full;
    for seed in [5u64, 23] {
        let (world, flora, ..) = scene(seed);
        let decoded = cubarium_voxel_flora::snapshot::decode_unindexed(&cubarium_voxel_flora::snapshot::encode(&flora)).expect("decodes");
        for (what, layer) in [("stepped", &flora), ("decoded", &decoded)] {
            let build = |world: &World, split: (usize, usize)| -> Built {
                let (view, fv) = (world.view(), layer.view());
                Beacons::build_split(&view, &fv, full, fv.cover.flower_phase_in_slots(), split)
            };
            let cold = world.clone();
            let serial = build(&cold, (1, 1));
            assert!(serial.0.iter().any(|b| b.kind == BeaconKind::Flower) && serial.3.len() > 1, "fixture {seed} {what}: flowers and blooms");
            assert!(layer.view().stands.len() >= 4, "fixture {seed} {what}: stands to split");
            for threads in [2usize, 3, 8] {
                for min in [1usize, 2] {
                    let fresh = world.clone();
                    let split = build(&fresh, (threads, min));
                    assert_eq!(bits(&split), bits(&serial), "seed {seed} {what}: {threads} threads, ranges of {min}, cold sky");
                    let warm = build(&fresh, (threads, min));
                    assert_eq!(bits(&warm), bits(&serial), "seed {seed} {what}: {threads} threads, ranges of {min}, warm sky");
                }
            }
        }
    }
}

#[test]
fn load_equal_bloom_list_after_withdrawals() {
    let (mut world, mut flora, faces, caps, flowers) = scene(23);
    let mut config = flora.config().clone();
    config.plant_slices = STEP_EVERY;
    flora.replace_config(config).unwrap();
    let mut rng = Rng(23);
    let mut fauna = crate::Fauna::new(FaunaConfig::default());
    let full = fauna.config.scent.nectar_full;
    for tick in 0..2 * STEP_EVERY {
        withdraw(&mut rng, &mut flora, &faces, &caps, &flowers);
        world.step();
        flora.step_clocked(&mut world, 1);
        fauna.beacons.refresh(&world.view(), &flora.view(), full);
        let (w, f) = crate::reflex_test_support::reload(&world, &flora);
        assert_eq!(crate::flight::bloom_flowers(&flora.view(), faces.iter().copied()),
            crate::flight::bloom_flowers(&f.view(), faces.iter().copied()), "bloom membership and stock at {tick}");
        let mut loaded = crate::Fauna::load_in_world(&fauna.save(), &w).unwrap();
        loaded.beacons.refresh(&w.view(), &f.view(), full);
        assert_same(&fauna.beacons, &loaded.beacons, &mut rng, &format!("load at {tick}"));
    }
}

#[test]
fn the_last_cap_extinguishes_the_troop_in_the_same_tick() {
    let (world, _, _, _, _) = scene(23);
    let site = Site { x: 1, y: SURFACE_Y, z: 1 };
    for slices in [1, 2] {
        let mut flora = Flora::new(FloraConfig { plant_slices: slices, ..Default::default() });
        let mass = flora.config().mycelium.troop_max_kg;
        let mut cached = Beacons::default();
        let full = FaunaConfig::default().scent.nectar_full;
        cached.refresh(&world.view(), &flora.view(), full);
        assert!(cached.list.is_empty());
        let net = flora.seed_troop(&world, site, mass, mass).unwrap();
        cached.refresh(&world.view(), &flora.view(), full);
        assert_eq!(cached.sources, vec![Source::Troop { net }]);
        assert_eq!(cached.list[0].kind, BeaconKind::Glowcap);
        flora.take_caps(net, mass / 2.0).unwrap();
        cached.refresh(&world.view(), &flora.view(), full);
        assert_eq!(cached.list.len(), 1);
        flora.take_caps(net, f64::MAX).unwrap();
        cached.refresh(&world.view(), &flora.view(), full);
        assert!(cached.list.is_empty());
        assert!(flora.view().edible_mycelium_at(site) > 0.0);
    }
}
