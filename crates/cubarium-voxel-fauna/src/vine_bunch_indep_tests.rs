//! **FRUIT-BUNCH, the independent pass: a bellwing finds a bloom's nectar at its bunches**
//! (BUNCH-TESTS, 2026-12-07). With bunches a bloom's nectar is only on its bunch faces, so the
//! flower a bellwing is drawn to must stand where the nectar is, and a sip there must find it.
//! In-crate because the flower beacons ([`crate::light::Beacons::build`]) are crate-private.
//!
//! The wall is a rock wall at `x = 6` with one vine over its west faces `y = 3..=10` across
//! every `z` of a 16-deep world, in blooms of about 30 faces with bunches in squares of 4,
//! flowered by stepping the plants (so only the bunches open, each with its share of nectar).
//! Every knob read is set here.

use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};

use crate::{Actions, Command, Fauna, FaunaConfig, Food, Founder, Pose, Scripted, StartingStores};

const V: f64 = 0.25;
const BW: Founder = Founder::Bellwing;
/// The plane of the wall's west faces.
const WALL_FACE_M: f64 = 6.0 * V;

fn wall_in_flower() -> (World, Flora, Vec<Face>) {
    let depth = 16;
    let mut world = World::empty(VoxelConfig {
        width: 16,
        height: 20,
        depth,
        voxel_m: V,
        seed: 5,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..depth {
        for x in 0..16 {
            for y in 1..=2 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    let mut c = FloraConfig { decomposition: 0.0, wood_decomposition: 0.0, carrion_decomposition: 0.0, ..FloraConfig::default() };
    c.step_every = 1;
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.transpiration_m3_per_s = 0.0;
    v.spur_reserve_min = 1e-6;
    v.spur_share = 1.0;
    v.bud_s = 0.5;
    v.flower_s = 30.0;
    v.fruit_s = 0.5;
    v.spent_s = 0.5;
    // About 1e-3 of nectar a face's flower over the 30.5 s cycle.
    v.nectar_per_face_s = 1e-3 / 30.5;
    v.fruit_per_face_s = 1e-3 / 30.5;
    v.faces_per_bloom = 30.0;
    v.bloom_span_m = 4.0;
    v.bunch_square = 4;
    let mut flora = Flora::new(c);
    let wf = |y: u32, z: u32| Face::new(6, y, z, FaceDir::NegX);
    let id = flora.seed_vine(&world, VineSeed { root: Site { x: 5, y: 2, z: 0 }, first: wf(3, 0), reserve: 100.0, lineage: None }).expect("fixture: the vine");
    let mut faces = vec![wf(3, 0)];
    for z in 0..depth {
        for y in 3..=10 {
            if (y, z) != (3, 0) {
                assert!(flora.cover_face(&world, id, wf(y, z), 1.0), "fixture: cover {:?}", wf(y, z));
                faces.push(wf(y, z));
            }
        }
    }
    // Past the 0.5 s bud: every bunch in flower.
    for _ in 0..30 {
        flora.step(&mut world);
    }
    (world, flora, faces)
}

/// The point on the wall a face's flower is at (the face's centre).
fn face_point(f: Face) -> (f64, f64, f64) {
    (WALL_FACE_M, (f64::from(f.y) + 0.5) * V, (f64::from(f.z) + 0.5) * V)
}

/// **Every flower beacon of a bunched wall stands on a face holding nectar, and a bellwing
/// sipping there drinks from that bloom.** Only the bunches open (the faces holding nectar are
/// few, and each bloom's nectar is all on them); each flower beacon is within half a voxel of
/// a face holding nectar (the beacon sits just off the face's centre); and a hungry bellwing
/// hovering with its mouth at the lowest beacon takes a sip within 40 ticks, the bloom under the beacon
/// loses nectar, the wall loses what it ate, and the books close. Distinguishes a beacon left
/// at a bloom's middle or name face where no flower opened, and a sip that looks for nectar
/// on the faces in front of the mouth rather than on the bunches.
#[test]
fn a_bellwing_at_a_bunched_blooms_flower_finds_its_nectar() {
    let (world, mut flora, faces) = wall_in_flower();
    let nectar = |flora: &Flora, f: Face| flora.view().cover.face(f).expect("covered").nectar;
    let holding: Vec<Face> = faces.iter().copied().filter(|&f| nectar(&flora, f) > 0.0).collect();
    assert!(!holding.is_empty() && holding.len() * 4 < faces.len(), "fixture: a few bunches in flower ({} of {})", holding.len(), faces.len());
    for &f in &holding {
        let s = flora.view().cover.slot(f).expect("covered");
        assert!(flora.view().cover.is_bunch(s), "{f:?} holds nectar but is no bunch");
        assert_eq!(flora.view().cover.face(f).expect("covered").spur, SpurPhase::Flower);
    }
    let nectar_full = 0.02;
    let (list, _) = crate::light::Beacons::build(&world.view(), &flora.view(), nectar_full);
    let flowers: Vec<&crate::light::Beacon> = list.iter().filter(|b| b.kind == crate::light::BeaconKind::Flower).collect();
    assert!(!flowers.is_empty(), "the bunched wall shows flowers");
    for b in &flowers {
        let near = holding.iter().any(|&f| {
            let p = face_point(f);
            (p.0 - b.x).abs() <= 0.5 * V + 1e-9 && (p.1 - b.y_m).abs() <= 0.5 * V + 1e-9 && (p.2 - b.z).abs() <= 0.5 * V + 1e-9
        });
        assert!(near, "the flower beacon at ({:.3}, {:.3}, {:.3}) stands on no face holding nectar", b.x, b.y_m, b.z);
    }

    // A bellwing at the lowest flower (within its flight band over the floor).
    let b = *flowers.iter().min_by(|p, q| p.y_m.total_cmp(&q.y_m).then(p.z.total_cmp(&q.z))).expect("a flower");
    let under = *holding
        .iter()
        .min_by(|&&f, &&g| {
            let d = |f: Face| {
                let p = face_point(f);
                (p.1 - b.y_m).powi(2) + (p.2 - b.z).powi(2)
            };
            d(f).total_cmp(&d(g))
        })
        .expect("a face under the beacon");
    let bloom = flora.view().cover.bloom_of(under);
    let bloom_nectar = |flora: &Flora| faces.iter().filter(|&&f| flora.view().cover.bloom_of(f) == bloom).map(|&f| nectar(flora, f)).sum::<f64>();
    let (wall_before, bloom_before, organic) = (faces.iter().map(|&f| nectar(&flora, f)).sum::<f64>(), bloom_nectar(&flora), flora.view().organic());
    let mut fauna = Fauna::new(FaunaConfig::default());
    let r = fauna.config().founder(BW).flight.expect("the bellwing flies").span_m / 2.0;
    let pose = Pose { x: WALL_FACE_M - r - 0.005, z: b.z, heading_rad: std::f64::consts::FRAC_PI_2, y_m: b.y_m - 0.1 };
    assert!(fauna.apply(&world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::HUNGRY }), "fixture: the bellwing aloft");
    let id = fauna.view().ledger.births - 1;
    let a = *fauna.view().animal(id).expect("alive");
    let height = fauna.config().founder(BW).body_at(a.body).height_m;
    // Its mouth (half its height up) at the flower's height.
    fauna.body_mut(id).pose.y_m = b.y_m - 0.5 * height;
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]).lifting(0.0))));
    let mut t = 0;
    while fauna.view().ledger.bites_by_food[Food::Nectar.index()] == 0 && t < 40 {
        fauna.step(&world, &mut flora);
        t += 1;
    }
    let l = &fauna.view().ledger;
    assert_eq!(l.bites_by_food[Food::Nectar.index()], 1, "a sip at the flower ({t} ticks)");
    let eaten = l.eaten_by_food[Food::Nectar.index()];
    assert!(eaten > 0.0, "the sip drank");
    assert!(bloom_nectar(&flora) < bloom_before, "the bloom under the beacon gave nectar");
    let wall_after: f64 = faces.iter().map(|&f| nectar(&flora, f)).sum();
    assert!((wall_before - wall_after - eaten).abs() <= 1e-12, "the wall lost what the bellwing ate: {} against {eaten}", wall_before - wall_after);
    let (av, fv) = (fauna.view(), flora.view());
    assert!((av.organic() - av.ledger.expected_organic()).abs() <= 1e-9 * av.organic().max(1.0), "the fauna books close");
    assert!((fv.organic() - fv.ledger.expected_organic()).abs() <= 1e-9 * fv.organic().max(1.0), "the flora books close");
    let net = av.ledger.eaten_organic_in - av.ledger.deposited_organic_out;
    assert!(((organic - fv.organic()) - net).abs() <= 1e-12, "the plants lost what the bellwing booked");
}
