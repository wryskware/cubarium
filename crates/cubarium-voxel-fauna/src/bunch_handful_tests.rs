//! **BUNCH-FIX: a bunch no handful can take from offers nothing** (2026-12-07). With
//! `VineConfig::bunch_handful` 0 a bite at a vine bunch takes nothing, so the patch must read to
//! the giving-up layer as an empty one (its trailing offer 0), or the eater keeps trying a
//! bunch it can never take from.
//!
//! A hungry seedporter walks into a rock wall's vine column, climbs it and holds still feeding
//! (a [`Scripted`] body); the faces hang fruit set by hand and the plants are never stepped.
//! Blooms are off (every face a bunch of its own). The giving-up layer runs only for bodies on
//! their heuristic, so it is sampled here by hand once a controller period
//! ([`crate::step::forage::leave`]). Every knob read is set here.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use crate::{Actions, Command, Fauna, FaunaConfig, Founder, MobilityMode, Scripted, StartingStores};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineSeed};

const V: f64 = 0.25;
const SURFACE: f64 = 0.75;

fn world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: 16,
        height: 20,
        depth: 5,
        voxel_m: V,
        seed: 3,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..5 {
        for x in 0..16 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 1..=12 {
            world.apply(WorldCommand::SetMaterial { x: 6, y, z, material: Material::Rock });
        }
    }
    world
}

/// A vine over the wall's west faces `y = 3..=10` at `z = 2`, each hanging `1e-2` of fruit;
/// a bite at a bunch is `handful` ordinary bites.
fn vine(world: &World, handful: f64) -> Flora {
    let mut c = FloraConfig { decomposition: 0.0, wood_decomposition: 0.0, carrion_decomposition: 0.0, ..FloraConfig::default() };
    let v = &mut c.latticevine;
    v.spread_cost = 1e12;
    v.sister_cost = 1e12;
    v.spur_share = 0.0;
    v.fruit_s = 1e6;
    v.faces_per_bloom = 0.0;
    v.bunch_handful = handful;
    let mut flora = Flora::new(c);
    let first = Face::new(6, 3, 2, FaceDir::NegX);
    let id = flora.seed_vine(world, VineSeed { root: Site { x: 5, y: 2, z: 2 }, first, reserve: 100.0, lineage: None }).expect("fixture: the vine");
    let mut faces = vec![first];
    for y in 4..=10 {
        let f = Face::new(6, y, 2, FaceDir::NegX);
        assert!(flora.cover_face(world, id, f, 1.0), "fixture: cover {f:?}");
        faces.push(f);
    }
    for &f in &faces {
        assert!(flora.set_spur(f, SpurPhase::Fruit, 1e-2), "fixture: fruit on {f:?}");
    }
    flora
}

fn hold(fauna: &mut Fauna, id: u64, forward: f64, feed: f64) {
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward, turn: 0.0, feed }]))));
}

/// The seedporter's trailing offer on the vine after it fed there six controller periods
/// (`None`: no offer sampled).
fn trailing_offer(handful: f64) -> Option<f64> {
    let world = world();
    let mut flora = vine(&world, handful);
    // The rule's give-up off, so the stay stays and its offer can be read (the stays are still
    // watched with it off).
    let mut cfg = FaunaConfig::default();
    cfg.teachers.give_up_fraction = 0.0;
    cfg.founders[Founder::Seedporter.index()].give_up_fraction = Some(0.0);
    cfg.founders[Founder::Seedporter.index()].give_up_vs_memory = 0.0;
    let mut fauna = Fauna::new(cfg);
    assert!(fauna.apply(&world, Command::IntroduceFounder { x: 3, z: 2, founder: Founder::Seedporter, stores: StartingStores { body: 1.0, reserve: 0.3 }, heading_rad: std::f64::consts::FRAC_PI_2 }));
    let id = fauna.view().ledger.births - 1;
    hold(&mut fauna, id, 1.0, 0.0);
    for _ in 0..150 {
        let a = *fauna.view().animal(id).expect("alive");
        if a.mobility.mode == MobilityMode::Climb && a.pose.y_m >= SURFACE + V {
            break;
        }
        fauna.step(&world, &mut flora);
    }
    assert_eq!(fauna.view().animal(id).expect("alive").mobility.mode, MobilityMode::Climb, "fixture: it climbs the vine");
    let still = Actions { forward: 0.0, turn: 0.0, feed: 1.0 };
    hold(&mut fauna, id, 0.0, 1.0);
    let period = fauna.config().manifest(Founder::Seedporter).cadence_ticks().max(1);
    let ring = world.config().wrap_m();
    for _ in 0..7 {
        for _ in 0..period {
            fauna.step(&world, &mut flora);
        }
        let k = fauna.animals().iter().position(|a| a.id == id).expect("alive");
        assert!(fauna.animals()[k].eating, "fixture: it is eating");
        let _ = crate::step::forage::leave(&mut fauna, k, still, ring);
    }
    fauna.forage_stays().iter().find(|s| s.0 == id).and_then(|s| s.2)
}

/// **With a handful of 0 the bunch offers nothing.** The same seedporter feeding at the same
/// fruiting vine: with a handful of 1 its trailing offer is positive (a patch worth staying
/// at); with 0 it is 0, as at an empty patch, so the giving-up layer can move it on.
/// Distinguishes an offer noted from the stock before the handful applies.
#[test]
fn a_bunch_no_handful_can_take_from_offers_nothing() {
    let one = trailing_offer(1.0).expect("fixture: a stay with an offer at a handful of 1");
    assert!(one > 0.0, "fixture: a handful of 1 offers food: {one}");
    let none = trailing_offer(0.0).expect("fixture: a stay with an offer at a handful of 0");
    assert_eq!(none, 0.0, "a handful of 0 offers nothing");
}
