//! BELLWING-PIGMENT: the gain, the fade, a newborn's start, the save, and a real bellwing's sips
//! at a crown. Expectations are hand-worked from the rule (module note), with explicit knobs:
//! none of them reads the shipped gain or half-life.

use super::*;
use crate::{Actions, Command, Fauna, FaunaConfig, Founder, Pose, Scripted, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species, Taken};

const M: usize = 0; // Pigment::Magenta's slot, checked below
const A: usize = 1; // Pigment::Amber's slot

fn uptake(gain: f64, half_life_s: f64) -> PigmentUptake {
    PigmentUptake { gain, half_life_s }
}

#[test]
fn the_slots_are_the_pigments_indices() {
    assert_eq!(Pigment::Magenta.index(), M);
    assert_eq!(Pigment::Amber.index(), A);
}

/// One sip by hand: gain 2, strength 0.5, nectar 0.3 at body_max 0.6 is an exponent of
/// 2 × 0.5 × 0.3 / 0.6 = 0.5, so from 0 the amount is 1 − e^−0.5 = 0.393469, and from 0.6 it is
/// 1 − 0.4 e^−0.5 = 0.757388. The other pigment does not move.
#[test]
fn one_sip_is_the_saturating_rule_by_hand() {
    let u = uptake(2.0, 0.0);
    let mut p: Pigments = [0.0, 0.25];
    gain(&mut p, Some(Pigment::Magenta), 0.5, 0.3, 0.6, &u);
    assert!((f64::from(p[M]) - 0.393_469).abs() < 1e-5, "{p:?}");
    assert_eq!(p[A], 0.25);
    let mut p: Pigments = [0.6, 0.0];
    gain(&mut p, Some(Pigment::Magenta), 0.5, 0.3, 0.6, &u);
    assert!((f64::from(p[M]) - 0.757_388).abs() < 1e-5, "{p:?}");
    let mut p: Pigments = [0.0, 0.0];
    gain(&mut p, Some(Pigment::Amber), 0.5, 0.3, 0.6, &u);
    assert_eq!(p[M], 0.0);
    assert!((f64::from(p[A]) - 0.393_469).abs() < 1e-5, "{p:?}");
}

/// More nectar and a stronger nectar both give more; the same sip adds a tenth as much at 0.9
/// as at 0 (the room left, 1 − p, is a tenth); a thousand big sips come to 1 and never past it.
#[test]
fn the_gain_rises_with_nectar_and_strength_and_saturates_below_one() {
    let u = uptake(10.0, 0.0);
    let after = |strength: f64, nectar: f64, from: f32| {
        let mut p: Pigments = [from, 0.0];
        gain(&mut p, Some(Pigment::Magenta), strength, nectar, 1.0, &u);
        f64::from(p[M])
    };
    assert!(after(1.0, 0.02, 0.0) > after(1.0, 0.01, 0.0));
    assert!(after(1.0, 0.01, 0.0) > after(0.5, 0.01, 0.0));
    // Twice the strength is twice the nectar.
    assert!((after(1.0, 0.02, 0.0) - after(2.0, 0.01, 0.0)).abs() < 1e-7);
    let low = after(1.0, 0.01, 0.0);
    let high = after(1.0, 0.01, 0.9) - 0.9;
    assert!((high / low - 0.1).abs() < 1e-3, "at 0.9 the sip adds {high}, at 0 {low}");
    let mut p: Pigments = [0.0, 0.0];
    let mut last = 0.0f32;
    for _ in 0..1000 {
        gain(&mut p, Some(Pigment::Magenta), 1.0, 0.05, 1.0, &u);
        assert!(p[M] >= last && p[M] <= 1.0, "{p:?}");
        last = p[M];
    }
    assert!(p[M] > 0.999, "{p:?}");
}

/// A nectar with no pigment, at no strength, no nectar, or a lineage with no gain: nothing.
#[test]
fn no_pigment_strength_nectar_or_gain_adds_none() {
    let on = uptake(10.0, 0.0);
    let cases: [(Option<Pigment>, f64, f64, PigmentUptake); 4] = [
        (None, 1.0, 0.01, on),
        (Some(Pigment::Magenta), 0.0, 0.01, on),
        (Some(Pigment::Magenta), 1.0, 0.0, on),
        (Some(Pigment::Magenta), 1.0, 0.01, uptake(0.0, 0.0)),
    ];
    for (pigment, strength, nectar, u) in cases {
        let mut p: Pigments = [0.3, 0.2];
        gain(&mut p, pigment, strength, nectar, 1.0, &u);
        assert_eq!(p, [0.3, 0.2], "{pigment:?} {strength} {nectar} {u:?}");
    }
}

/// At a half-life of 100 s and ticks of 0.05 s, 2,000 ticks halve every pigment and 4,000
/// quarter it. A half-life of 0 or less never fades.
#[test]
fn a_pigment_halves_in_one_half_life() {
    let k = kept(100.0, 0.05);
    let mut p: Pigments = [0.8, 0.4];
    for _ in 0..2000 {
        fade(&mut p, k);
    }
    assert!((p[M] - 0.4).abs() < 1e-3 && (p[A] - 0.2).abs() < 1e-3, "{p:?}");
    for _ in 0..2000 {
        fade(&mut p, k);
    }
    assert!((p[M] - 0.2).abs() < 1e-3 && (p[A] - 0.1).abs() < 1e-3, "{p:?}");
    for h in [0.0, -1.0] {
        assert_eq!(kept(h, 0.05), 1.0);
    }
    let mut q: Pigments = [0.5, 0.5];
    fade(&mut q, kept(0.0, 0.05));
    assert_eq!(q, [0.5, 0.5]);
}

/// Only the bellwing takes pigment up, and it fades (a positive half-life).
#[test]
fn only_the_bellwing_takes_pigment_up_and_fades() {
    for f in Founder::ALL {
        let u = uptake_of(f);
        assert_eq!(u.gain > 0.0, f == Founder::Bellwing, "{f:?}");
    }
    assert!(uptake_of(Founder::Bellwing).half_life_s > 0.0);
    // The shipped table carries it.
    assert_eq!(FaunaConfig::default().founder(Founder::Bellwing).pigment.gain > 0.0, true);
}

/// A newborn bellwing carries no pigment (colour from diet only).
#[test]
fn a_newborn_carries_no_pigment() {
    let mut fauna = Fauna::new(FaunaConfig::default());
    let site = Site { x: 1, y: 2, z: 1 };
    let n = fauna.lane(|cx| {
        crate::step::newborn(
            cx,
            (crate::Species::Frondgrazer, Some(Founder::Bellwing)),
            (site, Pose::at_site(site, 0.25)),
            0.0003,
            Taken { organic: 0.0006, mineral: 0.00002, energy: 0.001 },
            100.0,
            None,
        )
    });
    assert_eq!(n.pigment, [0.0; Pigment::COUNT]);
}

/// A flat plain 16 × 8 at 0.25 m (soil rows 1..=3), the day clock off.
fn plain() -> World {
    let (width, depth) = (16u32, 8u32);
    let mut world = World::empty(VoxelConfig {
        width,
        height: 14,
        depth,
        voxel_m: 0.25,
        topology: Topology::Ring,
        seed: 9,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=3 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Pigment survives save and load, entry by entry, and is saved under the pigments' names; a
/// save without the entry (from before it) loads with none.
#[test]
fn pigment_survives_save_and_load() {
    let world = plain();
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(fauna.apply(
        &world,
        Command::IntroduceAloft {
            pose: Pose { x: 2.0, z: 1.0, heading_rad: 0.0, y_m: 2.0 },
            founder: Founder::Bellwing,
            stores: StartingStores::FULL
        },
    ));
    let id = fauna.view().ledger.births - 1;
    fauna.body_mut(id).pigment = [0.625, 0.125];
    let loaded = Fauna::load(&fauna.save()).expect("the save loads");
    let a = loaded.animals().iter().find(|a| a.id == id).expect("the bellwing");
    assert_eq!(a.pigment, [0.625, 0.125]);

    let row = *fauna.animals().iter().find(|a| a.id == id).expect("the bellwing");
    let value: serde_json::Value = cubarium_voxel::statecodec::decode(&cubarium_voxel::statecodec::encode(&row)).expect("as a document");
    assert_eq!(value["pigment"]["magenta"].as_f64(), Some(0.625), "{}", value["pigment"]);
    assert_eq!(value["pigment"]["amber"].as_f64(), Some(0.125), "{}", value["pigment"]);
    let mut older = value.clone();
    older.as_object_mut().expect("a map").remove("pigment");
    let back: crate::Animal = cubarium_voxel::statecodec::decode(&cubarium_voxel::statecodec::encode(&older)).expect("an older row loads");
    assert_eq!(back.pigment, [0.0; Pigment::COUNT]);
}

/// A plain with a bloomcrown holding nectar (its rate raised so it holds some), and a hungry
/// bellwing hovering with its mouth over the crown's head, held there feeding by a script.
/// `flora_config` and `fauna_config` set the knobs each case needs.
fn crown_scene(flora_config: FloraConfig, fauna_config: FaunaConfig) -> (World, Flora, Fauna, u64) {
    let mut world = plain();
    let mut flora = Flora::new(flora_config);
    let wood = 0.23 * flora.config().species(Species::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 6, z: 4, species: Species::Bloomcrown, wood }), "fixture: the crown");
    for _ in 0..60 {
        flora.step(&mut world);
    }
    let fv = flora.view();
    let crown = fv.stands.iter().find(|s| s.species == Species::Bloomcrown).expect("fixture: the crown");
    assert!(crown.nectar > 0.0, "fixture: the crown holds nectar");
    let head = fv.profile_layers(crown).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
    let top = (head + 1) as f64 * 0.25;
    let (cx, cz) = ((f64::from(crown.site.x) + 0.5) * 0.25, (f64::from(crown.site.z) + 0.5) * 0.25);
    let mut fauna = Fauna::new(fauna_config);
    let fits = (0..40).any(|k| {
        let y_m = top + 0.02 + 0.01 * f64::from(k);
        fauna.apply(
            &world,
            Command::IntroduceAloft {
                pose: Pose { x: cx, z: cz, heading_rad: 0.0, y_m },
                founder: Founder::Bellwing,
                stores: StartingStores::HUNGRY,
            },
        )
    });
    assert!(fits, "fixture: a bellwing over the crown");
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]).lifting(0.0))));
    fauna.body_mut(id).eating = true;
    (world, flora, fauna, id)
}

fn sip_configs() -> (FloraConfig, FaunaConfig) {
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    let mut config = FaunaConfig::default();
    config.founders[Founder::Bellwing.index()].active = crate::Activity::Always;
    // The test's own knobs: a gain large enough to read after a few sips, no fade.
    config.founders[Founder::Bellwing.index()].pigment = uptake(50.0, 0.0);
    (fc, config)
}

fn nectar_sips(fauna: &Fauna) -> u64 {
    fauna.view().ledger.bites_by_founder_food[Founder::Bellwing.index()][crate::Food::Nectar.index()]
}

/// **A real bellwing's sips at a crown**: magenta rises and amber does not; with the crown's
/// nectar set to amber in the plants' config the reverse; with strength 0 neither. And the
/// pigment changes nothing else: the same scene with the bellwing's gain at 0 leaves the plants,
/// the books and every body (its pigment aside) the same, tick by tick.
#[test]
fn a_bellwing_sipping_at_a_crown_takes_up_the_crowns_pigment_and_nothing_else_changes() {
    const TICKS: usize = 200;
    let run = |fc: FloraConfig, config: FaunaConfig| {
        let (world, mut flora, mut fauna, id) = crown_scene(fc, config);
        let mut trace = Vec::new();
        for _ in 0..TICKS {
            fauna.step_with(&world, &mut flora, 1);
            let mut bodies: Vec<crate::Animal> = fauna.animals().to_vec();
            for b in &mut bodies {
                b.pigment = [0.0; Pigment::COUNT];
            }
            trace.push((cubarium_voxel_flora::snapshot::encode(&flora), format!("{:?}", fauna.view().ledger), bodies));
        }
        let pigment = fauna.animals().iter().find(|a| a.id == id).map(|a| a.pigment).expect("the bellwing lives");
        (pigment, nectar_sips(&fauna), trace)
    };
    let (fc, config) = sip_configs();
    let (magenta, sips, with) = run(fc.clone(), config.clone());
    assert!(sips >= 3, "fixture: the bellwing sips ({sips})");
    assert!(magenta[M] > 0.0 && magenta[A] == 0.0, "bloomcrown nectar: {magenta:?}");

    let mut amber_fc = fc.clone();
    amber_fc.bloomcrown.nectar_pigment = Some(Pigment::Amber);
    let (amber, _, _) = run(amber_fc, config.clone());
    assert!(amber[A] > 0.0 && amber[M] == 0.0, "the crown's nectar as amber: {amber:?}");

    let mut weak = fc.clone();
    weak.bloomcrown.nectar_pigment_strength = 0.0;
    let (none, _, _) = run(weak, config.clone());
    assert_eq!(none, [0.0; Pigment::COUNT]);

    let mut off = config.clone();
    off.founders[Founder::Bellwing.index()].pigment = uptake(0.0, 0.0);
    let (zero, _, without) = run(fc, off);
    assert_eq!(zero, [0.0; Pigment::COUNT]);
    for (t, (a, b)) in with.iter().zip(&without).enumerate() {
        assert!(a.0 == b.0, "tick {t}: the plants differ with pigment");
        assert_eq!(a.1, b.1, "tick {t}: the books differ with pigment");
        assert_eq!(a.2, b.2, "tick {t}: the bodies differ with pigment");
    }
}

/// **The fade in the running layer**: a bellwing aloft over a bare plain (nothing to sip) with
/// its half-life set to 5 s keeps half its pigment after 5 s of ticks (100 at 20 Hz).
#[test]
fn a_bellwing_with_nothing_to_sip_fades_by_its_half_life() {
    let world = plain();
    let mut flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let mut config = FaunaConfig::default();
    config.founders[Founder::Bellwing.index()].active = crate::Activity::Always;
    config.founders[Founder::Bellwing.index()].pigment = uptake(50.0, 5.0);
    let mut fauna = Fauna::new(config);
    assert!(fauna.apply(
        &world,
        Command::IntroduceAloft {
            pose: Pose { x: 2.0, z: 1.0, heading_rad: 0.0, y_m: 2.0 },
            founder: Founder::Bellwing,
            stores: StartingStores::FULL
        },
    ));
    let id = fauna.view().ledger.births - 1;
    fauna.body_mut(id).pigment = [0.8, 0.4];
    let ticks = (5.0 * f64::from(crate::TICK_HZ)).round() as usize;
    for _ in 0..ticks {
        fauna.step_with(&world, &mut flora, 1);
    }
    let p = fauna.animals().iter().find(|a| a.id == id).expect("the bellwing lives").pigment;
    assert!((p[M] - 0.4).abs() < 2e-3 && (p[A] - 0.2).abs() < 2e-3, "{p:?}");
}

/// The read-out: the mean over a lineage's bodies only.
#[test]
fn the_mean_is_over_the_lineages_bodies_only() {
    let world = plain();
    let mut fauna = Fauna::new(FaunaConfig::default());
    for x in [2.0, 3.0] {
        assert!(fauna.apply(
            &world,
            Command::IntroduceAloft {
                pose: Pose { x, z: 1.0, heading_rad: 0.0, y_m: 2.0 },
                founder: Founder::Bellwing,
                stores: StartingStores::FULL
            },
        ));
    }
    let ids: Vec<u64> = fauna.animals().iter().map(|a| a.id).collect();
    fauna.body_mut(ids[0]).pigment = [0.5, 0.0];
    fauna.body_mut(ids[1]).pigment = [0.25, 1.0];
    let (mean, n) = mean_of(fauna.animals(), Founder::Bellwing);
    assert_eq!(n, 2);
    assert_eq!(mean, [0.375, 0.5]);
    let (none, zero) = mean_of(fauna.animals(), Founder::Seedporter);
    assert_eq!((none, zero), ([0.0; Pigment::COUNT], 0));
}
