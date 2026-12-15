//! **FAUNA-MAPS M1: the forage index against brute force.** On small ring and torus worlds
//! (stands scattered, many by the seams; latticevine walls with faces in fruit and in leaf;
//! a made-up ledge list), every entry of each kind whose column lies within a query's reach
//! of the query point (across the wrap) is among the index's answer, the answer holds each
//! entry once and only entries of that kind, and the keys refuse a view the index was not
//! built from. Queries at random points across both seams, reaches from none to wider than
//! the world. No tuned number is asserted.

use super::*;
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species, SpurPhase, VineSeed};

const W: u32 = 120;
const D: u32 = 72;
const H: u32 = 16;
const V: f64 = 0.125;
const SURFACE_Y: u32 = 3;
const WALLS: [u32; 2] = [2, 70];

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

fn scene(seed: u64, topology: Topology) -> (World, Flora) {
    let mut rng = Rng(seed);
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed,
        topology,
        day: DayClock { start_hour: 10.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for wx in WALLS {
            for y in SURFACE_Y + 1..=SURFACE_Y + 3 + (wx % 3) {
                world.apply(WorldCommand::SetMaterial { x: i64::from(wx), y, z, material: Material::Rock });
            }
        }
    }
    let mut c = FloraConfig::default();
    c.lanternberry.fruit_per_s = 1e-3;
    // FRUIT-RAIN off: this fixture's root water is not its question.
    c.lanternberry.fruit_dry_water = 0.0;
    c.lanternberry.fruit_wet_water = 0.0;
    c.lanternberry.fruit_cap = 2e-3;
    c.lanternberry.fruit_drop_s = 1e9;
    c.lanternberry.flower_s = 0.0;
    c.lanternberry.fruit_rest_s = 0.0;
    c.lanternberry.propagule_rate = 0.0;
    let mut flora = Flora::new(c);
    let mut taken = std::collections::BTreeSet::new();
    for k in 0..90 {
        // A third by the x seam, a third by the z seam, the rest anywhere.
        let x = if k % 3 == 0 { (W - 6 + rng.below(12) as u32) % W } else { rng.below(u64::from(W)) as u32 };
        let z = if k % 3 == 1 { (D - 5 + rng.below(10) as u32) % D } else { rng.below(u64::from(D)) as u32 };
        if WALLS.iter().any(|&wx| x.abs_diff(wx) <= 1) || !taken.insert((x, z)) {
            continue;
        }
        let species = [Species::Lanternberry, Species::Bloomcrown, Species::Vaulttree][k % 3];
        let wood = flora.config().species(species).wood_max * (0.2 + 0.8 * rng.unit());
        let _ = flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood });
    }
    for wx in WALLS {
        let first = Face::new(wx, SURFACE_Y + 1, 0, FaceDir::NegX);
        let id = flora
            .seed_vine(&world, VineSeed { root: Site { x: wx - 1, y: SURFACE_Y, z: 0 }, first, reserve: 100.0, lineage: None })
            .expect("fixture: a vine founder");
        let mut faces = vec![first];
        for z in 0..D {
            for y in SURFACE_Y + 1..=SURFACE_Y + 3 + (wx % 3) {
                for dir in [FaceDir::NegX, FaceDir::PosX] {
                    let f = Face::new(wx, y, z, dir);
                    // Some bare runners (no leaves), the rest in leaf.
                    let leaf = if rng.below(4) == 0 { 0.0 } else { 0.3 + 0.7 * rng.unit() };
                    if f != first && flora.cover_face(&world, id, f, leaf) {
                        faces.push(f);
                    }
                }
            }
        }
        for &f in &faces {
            if rng.below(3) == 0 {
                assert!(flora.set_spur(f, SpurPhase::Fruit, 1e-3 * (0.1 + rng.unit())));
            }
        }
    }
    for _ in 0..40 {
        world.step();
        flora.step(&mut world);
    }
    (world, flora)
}

/// A made-up ledge list: feet and tops at random columns (the index reads only those).
fn ledges(rng: &mut Rng, n: usize) -> Vec<crate::Ledge> {
    (0..n)
        .map(|_| {
            let mut col = || Site { x: rng.below(u64::from(W)) as u32, y: SURFACE_Y, z: rng.below(u64::from(D)) as u32 };
            let (foot, top) = (col(), col());
            crate::Ledge { face: Face::new(foot.x, SURFACE_Y + 1, foot.z, FaceDir::NegX), foot, top, low: SURFACE_Y + 1, high: SURFACE_Y + 2, gap: 0 }
        })
        .collect()
}

fn centre(x: u32, z: u32) -> (f64, f64) {
    ((f64::from(x) + 0.5) * V, (f64::from(z) + 0.5) * V)
}

/// Brute force: every entry of `kind` whose column lies within `reach` of `at`.
fn within(view: &VoxelView<'_>, fv: &FloraView<'_>, list: &[crate::Ledge], climb_min: f64, kind: Kind, at: (f64, f64), reach: f64) -> Vec<ForageRef> {
    let ring = view.config.wrap_m();
    let near = |x: u32, z: u32| {
        let (dx, dz) = ring.delta(at, centre(x, z));
        !(dx.hypot(dz) > reach)
    };
    let mut out = Vec::new();
    match kind {
        Kind::Climb | Kind::Fruit => {
            for (k, s) in fv.stands.iter().enumerate() {
                let of = may_climb(fv, s, climb_min) && (kind == Kind::Climb || s.fruit > 0.0);
                if of && near(s.site.x, s.site.z) {
                    out.push(k as ForageRef);
                }
            }
        }
        Kind::FruitFace | Kind::LeafyFace => {
            for k in 0..fv.cover.face_count() {
                let cf = fv.cover.in_slot(k).expect("a slot below the count");
                let of = !cf.face.dir.is_underside() && if kind == Kind::FruitFace { cf.fruit > 0.0 } else { cf.leafiness > 0.0 };
                if of && near(cf.face.x, cf.face.z) {
                    out.push(k as ForageRef);
                }
            }
        }
        Kind::LedgeFoot | Kind::LedgeTop => {
            for (k, l) in list.iter().enumerate() {
                let s = if kind == Kind::LedgeFoot { l.foot } else { l.top };
                if near(s.x, s.z) {
                    out.push(k as ForageRef);
                }
            }
        }
    }
    out
}

/// Whether entry `r` is one of `kind` at all (whatever its distance).
fn is_of(fv: &FloraView<'_>, list: &[crate::Ledge], climb_min: f64, kind: Kind, r: ForageRef) -> bool {
    let k = r as usize;
    match kind {
        Kind::Climb => fv.stands.get(k).is_some_and(|s| may_climb(fv, s, climb_min)),
        Kind::Fruit => fv.stands.get(k).is_some_and(|s| may_climb(fv, s, climb_min) && s.fruit > 0.0),
        Kind::FruitFace => fv.cover.in_slot(k).is_some_and(|f| !f.face.dir.is_underside() && f.fruit > 0.0),
        Kind::LeafyFace => fv.cover.in_slot(k).is_some_and(|f| !f.face.dir.is_underside() && f.leafiness > 0.0),
        Kind::LedgeFoot | Kind::LedgeTop => k < list.len(),
    }
}

const ALL: [Kind; Kind::COUNT] = [Kind::Climb, Kind::Fruit, Kind::FruitFace, Kind::LeafyFace, Kind::LedgeFoot, Kind::LedgeTop];

#[test]
fn every_entry_within_reach_is_answered_once_on_ring_and_torus() {
    for (seed, topology) in [(5, Topology::Ring), (17, Topology::Torus), (404, Topology::Torus)] {
        let (world, flora) = scene(seed, topology);
        let (view, fv) = (world.view(), flora.view());
        let mut rng = Rng(seed);
        let list = ledges(&mut rng, 40);
        let climb_min = 0.3;
        for block_m in [1.0, 0.3, 2.6] {
            let cfg = MapsConfig { forage_block_m: block_m, ..MapsConfig::default() };
            let mut ix = ForageIndex::default();
            ix.refresh(&view, &fv, &cfg, climb_min, 0, Some((7, &list)));
            assert!(ix.plants(&view, &fv, climb_min), "seed {seed}: the index answers for the view it was built from");
            assert!(ix.ledges(&view, Some(7), list.len()), "seed {seed}: and for the ledge read it was built from");
            let mut answered = [0usize; Kind::COUNT];
            for q in 0..120 {
                // Points across both seams (and off the canonical range), reaches from none
                // to wider than the world.
                let x = (rng.unit() * 1.2 - 0.1) * f64::from(W) * V;
                let z = if q % 2 == 0 { (rng.unit() * 0.999 + 0.0005) * f64::from(D) * V } else { (f64::from(D) - 0.5 * rng.unit()) * V };
                let reach = [0.0, 0.2, 1.0, 2.5, 4.0, 9.0, 40.0][q % 7] * (0.5 + rng.unit());
                for kind in ALL {
                    let got = ix.near((x, z), reach, kind);
                    let mut once = got.clone();
                    once.sort_unstable();
                    once.dedup();
                    assert_eq!(once.len(), got.len(), "seed {seed} block {block_m} {kind:?} at ({x:.2}, {z:.2}) reach {reach:.2}: an entry twice");
                    assert!(got.iter().all(|&r| is_of(&fv, &list, climb_min, kind, r)), "seed {seed} {kind:?}: an entry not of its kind");
                    let want = within(&view, &fv, &list, climb_min, kind, (x, z), reach);
                    for r in &want {
                        assert!(once.binary_search(r).is_ok(), "seed {seed} block {block_m} {kind:?} at ({x:.2}, {z:.2}) reach {reach:.2}: entry {r} within reach is missing");
                    }
                    answered[kind as usize] += want.len();
                }
            }
            assert!(answered.iter().all(|&n| n > 0), "seed {seed}: fixture: every kind found something ({answered:?})");
        }
    }
}

#[test]
fn a_reach_wider_than_the_world_answers_every_entry_once() {
    let (world, flora) = scene(31, Topology::Torus);
    let (view, fv) = (world.view(), flora.view());
    let mut rng = Rng(31);
    let list = ledges(&mut rng, 25);
    let mut ix = ForageIndex::default();
    ix.refresh(&view, &fv, &MapsConfig::default(), 0.3, 0, Some((1, &list)));
    for reach in [f64::from(W.max(D)) * V * 2.0, f64::INFINITY, f64::NAN] {
        for kind in ALL {
            let mut got = ix.near((3.0, 2.0), reach, kind);
            got.sort_unstable();
            let all: Vec<ForageRef> = within(&view, &fv, &list, 0.3, kind, (3.0, 2.0), f64::INFINITY);
            assert_eq!(got, all, "{kind:?} reach {reach}: every entry, once");
        }
    }
}

#[test]
fn the_keys_refuse_another_plant_generation_ledge_read_or_a_lower_climb() {
    let (mut world, mut flora) = scene(8, Topology::Ring);
    let mut rng = Rng(8);
    let list = ledges(&mut rng, 10);
    let mut ix = ForageIndex::default();
    {
        let (view, fv) = (world.view(), flora.view());
        ix.refresh(&view, &fv, &MapsConfig::default(), 0.5, 100, Some((3, &list)));
        assert!(ix.plants(&view, &fv, 0.5));
        assert!(ix.plants(&view, &fv, 2.0), "a reader climbing only higher stands reads a superset");
        assert!(!ix.plants(&view, &fv, 0.4), "a reader climbing lower stands than were indexed scans");
        assert!(!ix.ledges(&view, Some(4), list.len()), "another ledge read");
        assert!(!ix.ledges(&view, Some(3), list.len() + 1), "another ledge count");
        assert!(!ix.ledges(&view, None, list.len()), "no current read");
    }
    // A plant step draws a new crown generation: the plant kinds no longer answer until rebuilt.
    world.step();
    flora.step(&mut world);
    let (view, fv) = (world.view(), flora.view());
    assert!(!ix.plants(&view, &fv, 0.5), "a new plant generation");
    ix.refresh(&view, &fv, &MapsConfig::default(), 0.5, 101, None);
    assert!(ix.plants(&view, &fv, 0.5), "rebuilt for it");
    assert!(!ix.ledges(&view, Some(3), list.len()), "no current ledge read: the ledge kinds answer nothing");
    // The safety rebuild: no key moved, the period ran out.
    let builds = ix.plant_builds;
    let every = cubarium_voxel::ticks_at_least_one(MapsConfig::default().forage_safety_refresh_s);
    ix.refresh(&view, &fv, &MapsConfig::default(), 0.5, 101 + every - 1, None);
    assert_eq!(ix.plant_builds, builds, "within the period, no key moved: no rebuild");
    ix.refresh(&view, &fv, &MapsConfig::default(), 0.5, 101 + every, None);
    assert_eq!(ix.plant_builds, builds + 1, "the period ran out: rebuilt");
}

/// A view built by hand (no crown cache: generation 0) promises nothing: the index never
/// answers for it.
#[test]
fn a_hand_built_view_is_never_answered() {
    let (world, flora) = scene(2, Topology::Ring);
    let view = world.view();
    let real = flora.view();
    let hand = FloraView { crowns: cubarium_voxel_flora::CrownCache::none(), ..real };
    let mut ix = ForageIndex::default();
    ix.refresh(&view, &hand, &MapsConfig::default(), 0.5, 0, None);
    assert!(!ix.plants(&view, &hand, 0.5));
    ix.refresh(&view, &real, &MapsConfig::default(), 0.5, 0, None);
    assert!(!ix.plants(&view, &hand, 0.5), "built from the real view, still not for the hand-built one");
}
