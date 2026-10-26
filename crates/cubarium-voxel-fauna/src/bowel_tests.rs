//! LATRINE, the animal layer's side (`crate::bowel`): a lineage that holds its waste moves its
//! gut's void into its bowel; every other lineage voids onto its face as before; a bowel past its
//! capacity voids where the body stands; a body's threshold follows its knobs, its id and its
//! age. A child of `step`, so a case can set a gut directly (booked as introduced matter, so the
//! layer's books stay closed). Every number a case reads is set here or read from the config it
//! built.

use crate::{Command, DT, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};

/// A flat soil plain, one voxel deep, top face at y = 2, the day clock off.
fn plain(width: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 10,
        depth: 1,
        voxel_m: 1.0,
        seed: 5,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for x in 0..width as i64 {
        for y in 1..=2 {
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w
}

/// No upkeep and an empty stomach on arrival, so the gut holds only what a case puts there.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::placeholder();
    for p in c.founders.iter_mut() {
        p.gut.s0 = 0.0;
        p.core.maintenance_per_s = 0.0;
    }
    c
}

fn introduce(fauna: &mut Fauna, world: &World, founder: Founder, x: i64) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder { x, z: 0, founder, stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: 0.0 }));
    fauna.animals().last().expect("introduced").id
}

fn give_gut(fauna: &mut Fauna, id: u64, t: Taken) {
    {
        let mut a = fauna.body_mut(id);
        a.gut.organic += t.organic;
        a.gut.mineral += t.mineral;
        a.gut.energy += t.energy;
    }
    fauna.ledger_mut().introduced_organic_in += t.organic;
    fauna.ledger_mut().introduced_mineral_in += t.mineral;
    fauna.ledger_mut().introduced_energy_in += t.energy;
}

fn animal(fauna: &Fauna, id: u64) -> crate::Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("it stands")
}

fn period(fauna: &Fauna) -> u64 {
    (fauna.config().life.gut_void_s / DT).round() as u64
}

fn closes(fauna: &Fauna, flora: &Flora, when: &str) {
    let v = fauna.view();
    for (held, expected, what) in [(v.organic(), v.ledger.expected_organic(), "organic"), (v.mineral(), v.ledger.expected_mineral(), "mineral"), (v.energy(), v.ledger.expected_energy(), "energy")] {
        assert!((held - expected).abs() <= 1e-12 * held.abs().max(1e-6), "{when}: fauna {what} holds {held}, the ledger expects {expected}");
    }
    let v = flora.view();
    for (held, expected, what) in [(v.organic(), v.ledger.expected_organic(), "organic"), (v.mineral(), v.ledger.expected_mineral(), "mineral"), (v.energy(), v.ledger.expected_energy(), "energy")] {
        assert!((held - expected).abs() <= 1e-9 * held.abs().max(1.0), "{when}: flora {what} holds {held}, the ledger expects {expected}");
    }
}

/// **An animal voids at its face as before; a colonist holds it**: the same dung in a grazer's and
/// a colonist's gut on their void tick: the grazer's lands whole as litter on its face, the
/// colonist's is in its bowel and nothing of it reaches the ground; both layers' books close.
#[test]
fn an_animal_voids_at_its_face_and_a_colonist_holds_its_void_in_its_bowel() {
    let world = plain(12);
    let mut flora = Flora::new(FloraConfig::default());
    let mut config = config();
    config.founders[Founder::Colonist.index()].bowel.holds = true;
    config.founders[Founder::Browser.index()].bowel.holds = false;
    let mut fauna = Fauna::new(config);
    let grazer = introduce(&mut fauna, &world, Founder::Browser, 2);
    let settler = introduce(&mut fauna, &world, Founder::Colonist, 8);
    let dung = Taken { organic: 1e-3, mineral: 4e-5, energy: 1e-3 };
    for id in [grazer, settler] {
        give_gut(&mut fauna, id, dung);
        let p = period(&fauna);
        fauna.body_mut(id).age_ticks = p - 1;
    }
    fauna.step(&world, &mut flora);
    let (g, s) = (animal(&fauna, grazer), animal(&fauna, settler));
    assert_eq!(g.gut, Taken::default());
    assert_eq!(g.bowel, Taken::default(), "a lineage that does not hold its waste has no bowel");
    let face = flora.view().ground_at(g.site).expect("the grazer's dung provisioned its face").clone();
    assert_eq!((face.litter, face.litter_mineral, face.litter_energy), (dung.organic, dung.mineral, dung.energy));
    assert_eq!(s.gut, Taken::default(), "the colonist's gut voided too");
    assert_eq!(s.bowel, dung, "into its bowel");
    assert_eq!(s.bowel_since, s.age_ticks, "its bowel began to hold at this void");
    assert!(flora.view().ground_at(s.site).is_none_or(|g| g.litter == 0.0), "nothing of it on the ground");
    let l = fauna.view().ledger;
    assert_eq!((l.deposited_organic_out, l.deposited_mineral_out, l.deposited_energy_out), (dung.organic, dung.mineral, dung.energy), "only the grazer's dung left the layer");
    closes(&fauna, &flora, "after the voids");

    // The next void adds to the bowel and keeps the age it began to hold.
    give_gut(&mut fauna, settler, dung);
    let since = s.bowel_since;
    for _ in 0..period(&fauna) {
        fauna.step(&world, &mut flora);
    }
    let s = animal(&fauna, settler);
    assert!((s.bowel.organic - 2.0 * dung.organic).abs() <= 1e-18, "{:?}", s.bowel);
    assert_eq!(s.bowel_since, since);
    closes(&fauna, &flora, "after a second void");
}

/// **Past its capacity it voids where it stands**: a void that takes the bowel past
/// `capacity_x × threshold` puts the whole bowel on the body's face (an accident, counted); one
/// that keeps it at or under the capacity keeps it.
#[test]
fn a_bowel_past_its_capacity_voids_where_the_body_stands() {
    let world = plain(12);
    let mut flora = Flora::new(FloraConfig::default());
    let mut config = config();
    let b = &mut config.founders[Founder::Colonist.index()].bowel;
    b.holds = true;
    b.threshold_body = 1e-4;
    b.capacity_x = 2.0;
    b.spread = 0.0;
    b.age_drop = 0.0;
    let mut fauna = Fauna::new(config);
    let me = introduce(&mut fauna, &world, Founder::Colonist, 6);
    let cap = fauna.config().founder(Founder::Colonist).bowel.capacity(&animal(&fauna, me));
    assert!(cap > 0.0, "fixture: a capacity");
    let under = Taken { organic: 0.9 * cap, mineral: 1e-6, energy: 0.9 * cap };
    give_gut(&mut fauna, me, under);
    let p = period(&fauna);
    fauna.body_mut(me).age_ticks = p - 1;
    fauna.step(&world, &mut flora);
    assert_eq!(animal(&fauna, me).bowel, under, "under its capacity it holds it");
    assert_eq!(fauna.view().ledger.bowel_accidents, 0);
    let over = Taken { organic: 0.2 * cap, mineral: 1e-6, energy: 0.2 * cap };
    give_gut(&mut fauna, me, over);
    for _ in 0..p {
        fauna.step(&world, &mut flora);
    }
    let a = animal(&fauna, me);
    assert_eq!(a.bowel, Taken::default(), "past its capacity the bowel voided");
    assert_eq!(fauna.view().ledger.bowel_accidents, 1, "an accident");
    let g = flora.view().ground_at(a.site).expect("where it stood").clone();
    assert!((g.litter - (under.organic + over.organic)).abs() <= 1e-15, "the whole bowel is on its face: {} vs {}", g.litter, under.organic + over.organic);
    closes(&fauna, &flora, "after the accident");
}

/// **A body's threshold** follows its knobs: `threshold_body × body` with no spread or age; with a
/// spread, within `(1 ± spread)` of that, fixed for an id and differing between ids (both signs
/// over many ids); at the end of its lifespan, `(1 − age_drop)` of what it was at birth.
#[test]
fn a_threshold_follows_its_knobs_its_id_and_its_age() {
    let world = plain(12);
    let mut fauna = Fauna::new(config());
    let me = introduce(&mut fauna, &world, Founder::Colonist, 6);
    let mut a = animal(&fauna, me);
    let mut b = crate::Bowel { holds: true, threshold_body: 0.05, spread: 0.0, age_drop: 0.0, capacity_x: 3.0 };
    assert!((b.threshold(&a) - 0.05 * a.body).abs() <= 1e-12 * a.body);
    assert!((b.capacity(&a) - 3.0 * b.threshold(&a)).abs() <= 1e-12 * a.body);
    b.spread = 0.4;
    let (mut above, mut below) = (0, 0);
    for id in 0..200u64 {
        a.id = id;
        let t = b.threshold(&a);
        let mean = 0.05 * a.body;
        assert!(t >= 0.6 * mean - 1e-12 && t <= 1.4 * mean + 1e-12, "id {id}: {t} outside 0.6..1.4 of {mean}");
        assert_eq!(t, b.threshold(&a), "fixed for an id");
        if t > mean { above += 1 } else if t < mean { below += 1 }
    }
    assert!(above > 0 && below > 0, "ids draw both ways: {above} above, {below} below");
    b.spread = 0.0;
    b.age_drop = 0.3;
    a.lifespan_ticks = 1000;
    a.age_ticks = 0;
    let young = b.threshold(&a);
    a.age_ticks = 500;
    let mid = b.threshold(&a);
    a.age_ticks = 1000;
    let old = b.threshold(&a);
    assert!((old - 0.7 * young).abs() <= 1e-12 * young, "old {old} vs young {young}");
    assert!((mid - 0.85 * young).abs() <= 1e-12 * young, "halfway {mid}");
    a.lifespan_ticks = 0;
    assert_eq!(b.threshold(&a), young, "a body with no lifespan has no age effect");
}
