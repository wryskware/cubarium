//! ECS-B-TESTS-2: independent tests for ECS Phase B's maintenance (S2) and act (S4) slices
//! (`design/fauna-ecs-plan-2026-10-19.md` §1, §5; commits 34120a58, b8d0309c). A child of
//! `step`, for the stage functions and side maps no public path reaches. The public half
//! (one thread against four over whole ticks of a mixed act world) is `tests/ecs_motion.rs`.
//!
//! The oracles are the slices' stated rules and hand-worked cases, never today's output:
//! - **riders**: each host gives to its riders in rider-id order, each take read off the host
//!   as the riders before it left it (reserve first, then structure; never the host's fuel);
//! - **nursing**: a mother's give is split between her young in reach by their reserve room;
//!   her young are hers alone;
//! - **face sky**: a miss is read from the terrain and cached; a terrain version change drops
//!   every cached face;
//! - **voids first**: a body voids on the face it stood on before it disperses or drops off;
//! - **the act reads the layer as it began**: a flyer's flush senses a hunter where it stood
//!   at the act's start, whichever of the two has the lower id;
//! - **own-body rules**: `gate_own` and `take_off_own` on a frozen layer, their claims and
//!   side entries applied after, equal the live rule on the body as the act has it (`me`),
//!   even where the frozen roster row is the body as the act began;
//! - one thread and four give the same bodies and books (the circadian bail lane included).
//!
//! Small worlds, explicit knobs, no shipped number or hash asserted.

use super::predation_fixture::*;
use super::{circadian, drain_riders};
use crate::own::Own;
use crate::temperament::Temperament;
use crate::{Activity, Animal, Attachment, Fauna, FaunaConfig, Founder, Nursing, Pose, State, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const LJ: Founder = Founder::Lanternjaw;
const BR: Founder = Founder::Browser;
const SP: Founder = Founder::Seedporter;
const BW: Founder = Founder::Bellwing;
/// The pack predator, the Veilhound (its code identifier is the old one).
const VH: Founder = Founder::Chorister;

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-12 * want.abs().max(1e-9), "{what}: {got} against {want}");
}

/// The bodies' bytes, for a bitwise comparison (an `Animal` holds floats).
fn bytes(animals: &[Animal]) -> Vec<u8> {
    postcard::to_stdvec(animals).expect("bodies encode")
}

fn neutral(f: &mut Fauna) {
    f.each_body_mut(|a| a.temperament = Temperament::NEUTRAL);
}

/// Run `stage` once at one thread and once at four on two copies of `f`; both copies must
/// end with the same bodies and the same books. Returns the one-thread copy.
fn one_and_four(f: &Fauna, stage: impl Fn(&mut Fauna, usize)) -> Fauna {
    let (mut one, mut four) = (f.clone(), f.clone());
    stage(&mut one, 1);
    stage(&mut four, 4);
    assert!(bytes(&one.animals()) == bytes(&four.animals()), "the bodies at one thread and at four differ");
    assert_eq!(format!("{:?}", one.ledger), format!("{:?}", four.ledger), "the books at one thread and at four");
    one
}

// ------------------------------------------------------------------ the riders' take

/// No upkeep, growth, digestion or deaths: the riders' take is the only flow.
fn rider_config() -> FaunaConfig {
    let mut c = super::lj_budget_tests::whole_tissue_fixture(hunting_config());
    for p in &mut c.founders {
        p.gut.s0 = 0.0;
        p.core.lifespan_median_s = 0.0;
        p.core.maintenance_per_s = 0.0;
        p.core.growth_max_per_s = 0.0;
    }
    c.parasite_take_body_per_day = c.life.ecological_day_s * 0.2;
    // The host bears far more than either take: the take is the rider's own.
    c.parasite_host_bear_per_day = c.life.ecological_day_s * 50.0;
    c.founders[LJ.index()].core.fuel_cap = 1e3;
    c
}

/// **Two riders on one host take in rider-id order** (ECS-S2 drain_riders pass 2). The host
/// has no reserve and a structure of the lower-id rider's whole take and half the other's,
/// and bears any take. Hand-worked: the lower id takes its whole want; the higher id gets
/// the structure that is left, and the host ends at nothing. The lower-id rider is the
/// smaller, so a host giving by size, or in reverse id order, gives the bigger one all it
/// has (less than its want) and the smaller none. The host's fuel is never part of a take
/// (LJ-RIDER). One thread and four agree.
#[test]
fn two_riders_on_one_host_take_in_rider_id_order() {
    let world = clock_off(71);
    let mut c = rider_config();
    // The host bears any take here: each take is the rider's own, bounded only by what the
    // host has left.
    c.parasite_host_bear_per_day = c.life.ecological_day_s * 1e9;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let host = introduce(&mut f, &world, BR, StartingStores { body: 1.0, reserve: 0.0 });
    let small = introduce(&mut f, &world, LJ, StartingStores { body: 0.1, reserve: 0.0 });
    let big = introduce(&mut f, &world, LJ, StartingStores { body: 0.25, reserve: 0.0 });
    assert!(host < small && small < big, "fixture: ids host < small < big");
    for r in [small, big] {
        animal_mut(&mut f, r).attached = Some(Attachment { host });
    }
    neutral(&mut f);
    let c = (*f.config).clone();
    let want = |id: u64| crate::rider_take_per_s(&c, animal(&f, id).body) * crate::DT;
    let (want_small, want_big) = (want(small), want(big));
    assert!(want_small > 0.0 && want_big > 2.0 * want_small, "fixture: the bigger rider wants more than twice the smaller ({want_small}, {want_big})");
    let structure = want_small + 0.5 * want_big;
    {
        let mut h = animal_mut(&mut f, host);
        assert_eq!(h.reserve, 0.0, "fixture: the host has no reserve");
        h.body = structure;
        h.fuel = 10.0 * structure;
        h.fuel_energy = 7.0 * h.fuel;
    }
    let (h0, s0, b0, taken0) = (animal(&f, host), animal(&f, small), animal(&f, big), f.ledger.parasite_taken_organic);
    assert!(structure < want_big, "fixture: the host holds less than the bigger rider's want");

    let f = one_and_four(&f, |f, t| f.in_stage(|c, b| drain_riders(c, b, t)));

    let (h1, s1, b1) = (animal(&f, host), animal(&f, small), animal(&f, big));
    close(s1.reserve - s0.reserve, want_small, "the lower id takes its whole want");
    // A difference of two stored stocks: rounding at the host's structure's scale.
    let rest = b1.reserve - b0.reserve;
    assert!((rest - 0.5 * want_big).abs() <= 1e-12 * structure, "the higher id gets the structure the lower id left: {rest}");
    assert_eq!((h1.body, h1.reserve), (0.0, 0.0), "the host is taken down to nothing");
    assert_eq!((h1.fuel, h1.fuel_energy), (h0.fuel, h0.fuel_energy), "the host's fuel is not taken");
    assert_eq!((s1.fuel, b1.fuel), (s0.fuel, b0.fuel), "no rider's fuel fills");
    let taken = f.ledger.parasite_taken_organic - taken0;
    assert!((taken - structure).abs() <= 1e-12 * structure, "both takes booked: {taken} against {structure}");
}

// ------------------------------------------------------------------------- nursing

const EFF: f64 = 0.7;
const FLOOR: f64 = 0.3;

/// The seedporter nursing at `rate` per unit of her body a second; every lineage awake.
fn nurse_config(rate: f64) -> FaunaConfig {
    let mut c = hunting_config();
    for g in Founder::ALL {
        c.founders[g.index()].active = Activity::Always;
    }
    c.founders[SP.index()].nursing = Nursing {
        weaning_age_s: 1000.0,
        nurse_radius_m: 0.5,
        nurse_rate_per_s: rate,
        nurse_reserve_floor: FLOOR,
        nurse_efficiency: EFF,
        follow_m: 0.0,
        follow_pull: 0.0,
        leash_m: 0.0,
        mother_memory_s: 0.0,
    };
    c
}

fn reserve_cap(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
}

/// A seedporter at `(x, LANE_Z)`, held still; a young one (`mother`) is newborn-sized and
/// 10 s old, with its reserve at `fill` of its cap.
fn seedporter(f: &mut Fauna, w: &World, x: f64, mother: Option<u64>, fill: f64) -> u64 {
    let core = f.config.founder(SP).core;
    let body = if mother.is_some() { core.body_min / core.body_max } else { 1.0 };
    let id = introduce(f, w, SP, StartingStores { body, reserve: fill });
    place(f, id, x, LANE_Z, 0.0);
    drive(f, id, 0.0, false);
    let mut a = animal_mut(f, id);
    a.mother = mother;
    a.age_ticks = if mother.is_some() { 200 } else { 100_000 };
    a.temperament = Temperament::NEUTRAL;
    id
}

/// **A mother splits her give between two young by their room** (ECS-S2 nurse, passes 2
/// and 3). The rate binds (the test checks it is the least of the three limits), so she
/// gives `rate × body × dt`. Her young are the same size, one at a tenth of its reserve cap
/// and one at seven tenths: rooms 0.9 and 0.3 of the cap, so they take ¾ and ¼ of the give,
/// each × the efficiency. A second mother, whose id falls between hers and her young's, feeds
/// her own one young its whole give and none of the first mother's. One thread and four
/// agree. An equal split, a first-come fill or young grouped under the wrong mother all
/// fail it.
#[test]
fn a_mother_splits_her_give_between_two_young_by_their_room() {
    let w = clock_off(73);
    let rate = 1e-3;
    let mut f = Fauna::new(nurse_config(rate));
    f.set_births_enabled(false);
    let ma = seedporter(&mut f, &w, 3.0, None, 0.9);
    let mb = seedporter(&mut f, &w, 8.0, None, 0.9);
    let yb = seedporter(&mut f, &w, 8.2, Some(mb), 0.1);
    let emptier = seedporter(&mut f, &w, 3.2, Some(ma), 0.1);
    let fuller = seedporter(&mut f, &w, 2.8, Some(ma), 0.7);
    assert!(ma < mb && mb < yb && yb < emptier && emptier < fuller, "fixture: ids interleave the two broods");
    let before: Vec<Animal> = [ma, mb, yb, emptier, fuller].iter().map(|&id| animal(&f, id)).collect();
    let room = |a: &Animal| reserve_cap(&f, a.id) - a.reserve;
    let (room_e, room_f) = (room(&before[3]), room(&before[4]));
    close(room_e / room_f, 3.0, "fixture: rooms 0.9 and 0.3 of one cap");
    let give_a = rate * before[0].body * crate::DT;
    let give_b = rate * before[1].body * crate::DT;
    for (m, rooms, give) in [(0, room_e + room_f, give_a), (1, room(&before[2]), give_b)] {
        let headroom = before[m].reserve - FLOOR * reserve_cap(&f, before[m].id);
        assert!(give < headroom && give < rooms / EFF, "fixture: the rate binds for mother {m}");
    }

    let f = one_and_four(&f, |f, t| f.in_stage(|c, b| crate::nurse::nurse(c, b, &w.view(), t)));

    let gained = |k: usize| animal(&f, before[k].id).reserve - before[k].reserve;
    close(-gained(0), give_a, "the first mother gives her rate");
    close(gained(3), EFF * give_a * 0.75, "the emptier young takes three quarters");
    close(gained(4), EFF * give_a * 0.25, "the fuller young takes a quarter");
    close(-gained(1), give_b, "the second mother gives her rate");
    close(gained(2), EFF * give_b, "to her one young alone");
}

// -------------------------------------------------------------------- the face sky

/// **A face-sky miss is cached and the cache is dropped when the terrain changes** (ECS-S2
/// circadian: computed in the pass, inserted in the apply). A dark-active lineage reads the
/// sky at its face. After one circadian stage each body's face is cached with the terrain's
/// own sky there, under the terrain version. A roof over one body and the other body moved:
/// after the next stage the cache is under the new version, holds the roofed face's new sky
/// (not the stale open one) and has lost the face the moved body left.
#[test]
fn a_face_sky_miss_is_cached_and_dropped_when_the_terrain_changes() {
    let mut world = at_hour(12.0, 79);
    let mut c = hunting_config();
    c.founders[BR.index()].active = Activity::DarkActive;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let roofed = introduce(&mut f, &world, BR, StartingStores::FULL);
    place(&mut f, roofed, 3.1, LANE_Z, EAST);
    let moved = introduce(&mut f, &world, BR, StartingStores::FULL);
    place(&mut f, moved, 6.1, LANE_Z, EAST);
    let flora = Flora::new(FloraConfig::default());
    let run = |f: &mut Fauna, world: &World, t: usize| {
        let view = world.view();
        f.in_stage(|c, b| circadian(c, b, &view, &flora.view(), true, 1.0, t));
    };
    // The cached faces, sorted, and the version they are under.
    let cached = |f: &Fauna| {
        let mut faces: Vec<((i64, u32, u32), f64)> = f.face_sky.1.iter().map(|(&k, &s)| (k, s)).collect();
        faces.sort_by(|a, b| a.0.cmp(&b.0));
        (f.face_sky.0, faces)
    };
    let column = |f: &Fauna, id: u64| {
        let s = animal(f, id).site;
        (i64::from(s.x), s.z)
    };

    let mut one = f.clone();
    run(&mut one, &world, 1);
    let mut four = f.clone();
    run(&mut four, &world, 4);
    assert_eq!(cached(&one), cached(&four), "one thread and four cache the same faces");
    let (version, faces) = cached(&one);
    assert_eq!(version, Some(world.view().terrain_version), "the cache is under the terrain's version");
    assert_eq!(faces.len(), 2, "one face per body: {faces:?}");
    for (key, sky) in &faces {
        assert_eq!(*sky, world.view().sky_visibility(key.0, key.1, key.2), "the cached sky is the terrain's at {key:?}");
    }
    let keys: Vec<(i64, u32)> = faces.iter().map(|(k, _)| (k.0, k.2)).collect();
    assert!(keys.contains(&column(&one, roofed)) && keys.contains(&column(&one, moved)), "{keys:?}");
    let roofed_key = faces.iter().find(|(k, _)| (k.0, k.2) == column(&one, roofed)).unwrap().0;
    let left_key = faces.iter().find(|(k, _)| (k.0, k.2) == column(&one, moved)).unwrap().0;

    // A roof two voxels over the first body's face; the second body moves 2 m east.
    let open_sky = world.view().sky_visibility(roofed_key.0, roofed_key.1, roofed_key.2);
    let v0 = world.view().terrain_version;
    for dx in -3..=3 {
        for dz in -3..=3 {
            world.apply(WorldCommand::SetMaterial {
                x: roofed_key.0 + dx,
                y: 6,
                z: (i64::from(roofed_key.2) + dz) as u32,
                material: Material::Rock,
            });
        }
    }
    let v1 = world.view().terrain_version;
    let roofed_sky = world.view().sky_visibility(roofed_key.0, roofed_key.1, roofed_key.2);
    assert!(v1 != v0 && roofed_sky < open_sky, "fixture: the roof changes the terrain ({v0} → {v1}) and the sky ({open_sky} → {roofed_sky})");
    place(&mut one, moved, 8.1, LANE_Z, EAST);

    run(&mut one, &world, 1);
    let (version, faces) = cached(&one);
    assert_eq!(version, Some(v1), "the cache moved to the new version");
    assert_eq!(faces.len(), 2, "the old faces were dropped: {faces:?}");
    assert!(!faces.iter().any(|(k, _)| *k == left_key), "the face the body left is gone: {faces:?}");
    let now = faces.iter().find(|(k, _)| *k == roofed_key).expect("the roofed face is cached again").1;
    assert_eq!(now, roofed_sky, "the roofed face holds its new sky, not the stale open one");
}

// ------------------------------------------------------------- voids come first

fn period(f: &Fauna) -> u64 {
    cubarium_voxel::ticks_at_least_one(f.config.life.gut_void_s)
}

const DUNG: Taken = Taken { organic: 1e-3, mineral: 4e-5, energy: 1e-3 };

/// **A rider dropping off on its void tick voids on its host's face** (ECS-S2 ordering
/// change: the voids before `drop_off_grown`). The rider is past its detach size, so it
/// drops off beside its host this tick, on a face that is not the host's (checked); its gut
/// is due. All the dung lands on the face it rode on.
#[test]
fn a_rider_dropping_off_on_its_void_tick_voids_on_its_hosts_face() {
    let world = clock_off(83);
    let mut c = rider_config();
    c.parasite_take_body_per_day = 0.0;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let mut flora = Flora::new(FloraConfig { litter_energy_cap: 1000.0, ..FloraConfig::default() });
    let host = introduce(&mut f, &world, BR, StartingStores::FULL);
    place(&mut f, host, 3.1, LANE_Z, EAST);
    drive(&mut f, host, 0.0, false);
    let rider = introduce(&mut f, &world, LJ, StartingStores { body: 0.5, reserve: 0.2 });
    let line = f.config.parasite_detach_body_fraction * f.config.founder(LJ).core.body_max;
    let h = animal(&f, host);
    let p = period(&f);
    {
        let mut r = animal_mut(&mut f, rider);
        r.attached = Some(Attachment { host });
        r.site = h.site;
        r.pose = h.pose;
        r.body = r.body.max(line);
        r.gut = DUNG;
        r.age_ticks = p - 1;
    }
    animal_mut(&mut f, host).gut = Taken::default();
    neutral(&mut f);
    let beside = f.beside_host(&world.view(), &animal(&f, rider), &h).map(|(s, _)| s);
    assert!(beside.is_some_and(|s| s != h.site), "fixture: it steps off onto another face ({beside:?} vs {:?})", h.site);

    f.step_with(&world, &mut flora, 1);

    let r = animal(&f, rider);
    assert!(r.attached.is_none(), "it dropped off");
    assert_eq!(r.gut, Taken::default(), "it voided");
    let g = flora.view().ground_at(h.site).expect("the dung's face").clone();
    assert_eq!(g.litter, DUNG.organic, "the dung is on the host's face");
    assert_eq!(f.ledger.deposited_organic_out, DUNG.organic, "and nowhere else");
}

/// **A body dispersing on the tick its gut seeds are due voids them before it leaves**
/// (ECS-S2 ordering change: the gut-seed voids before `disperse(Adult)`). A browser calf
/// crosses into adulthood this tick in a group over its limit, so it disperses: its whole
/// inventory lands as litter on its face. A vine-seed lot in its gut is due this tick: it
/// banks as vine seed on that face first, so it is in the face's vine seed bank and not in
/// the parcel's litter (voided after the dispersal it would have left inside the parcel).
#[test]
fn a_body_dispersing_on_its_seed_void_tick_banks_the_seeds_before_it_leaves() {
    let world = clock_off(89);
    let mut c = rider_config();
    let p = &mut c.founders[BR.index()];
    p.dispersal = crate::Dispersal { enabled: true, group_max: 1, at: crate::DispersalAt::Adult };
    p.herding.young_only = true;
    p.herding.comfort_m = 0.75;
    p.core.growth_max_per_s = p.core.birth_body / crate::DT;
    p.core.growth_reserve_floor = 0.0;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let mut flora = Flora::new(FloraConfig { litter_energy_cap: 1000.0, ..FloraConfig::default() });
    let parent = introduce(&mut f, &world, BR, StartingStores::FULL);
    place(&mut f, parent, 2.0, LANE_Z, EAST);
    drive(&mut f, parent, 0.0, false);
    let calf = introduce(&mut f, &world, BR, StartingStores::FULL);
    place(&mut f, calf, 2.1, LANE_Z, EAST);
    drive(&mut f, calf, 0.0, false);
    let birth = f.config.founder(BR).core.birth_body;
    let seeds = 0.013;
    {
        let mut a = animal_mut(&mut f, calf);
        a.body = birth * 0.9;
        a.reserve = birth * 2.0;
        a.gut_seeds.lots[0] = crate::GutSeedLot {
            plant: Some(crate::SeedPlant::Latticevine),
            organic: seeds,
            mineral: 0.006,
            energy: 0.007,
            source: a.site,
            due_tick: 0,
            ..crate::GutSeedLot::default()
        };
    }
    neutral(&mut f);
    let site = animal(&f, calf).site;

    f.step_with(&world, &mut flora, 1);

    assert!(f.view().animal(calf).is_none(), "fixture: the calf dispersed");
    assert_eq!(f.ledger.dispersed_by_founder[BR.index()], 1, "fixture: one dispersal");
    let g = flora.view().ground_at(site).expect("the calf's face").clone();
    assert_eq!(g.vine_seeds.as_ref().map(|l| l.organic), Some(seeds), "the due seeds banked on its face before it left");
    assert!(g.litter > 0.0, "fixture: the parcel landed as litter");
}

// ------------------------------------------------- the act reads the layer as it began

/// The flush knobs (HUNT-ESCAPE's test scale): a 1 m loom sense, a 1 s loom time.
fn flush_config() -> FaunaConfig {
    let mut c = hunting_config();
    for g in [BW, VH] {
        c.founders[g.index()].active = Activity::Always;
    }
    let bw = &mut c.founders[BW.index()];
    bw.agility = 0.0;
    bw.senses.loom_m = 1.0;
    let fl = bw.flight.as_mut().expect("a flyer");
    fl.flush_reaction_s = 0.05;
    fl.flush_speed_factor = 3.0;
    fl.flush_climb_fraction = 0.5;
    fl.flush_burst_s = 0.3;
    fl.flush_s = 3.0;
    c.light.loom_tau_s = 1.0;
    // A mechanism fixture: the Veilhound's smallest prey worth its while off, so it still
    // strikes a bellwing (ARRIVAL-2's shipped 0.05 leaves bellwings off its list; that rule
    // has its own test, `prey_size_tests`).
    if let Some(h) = c.founders[VH.index()].hunter.as_mut() {
        h.prey_min_body_ratio = 0.0;
    }
    c
}

/// One approach: a Veilhound walking east down the lane at a bellwing perched 3 m ahead,
/// the hound introduced first (`hound_first`) or second. Returns (ticks from the hound's
/// first step to the tick the flush is recorded, the hound's x where the flush says it was
/// minus its x at the end of the tick before, minus its x at the end of the flush's tick).
fn approach(hound_first: bool) -> (u32, f64, f64) {
    let world = plain_of_height(cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() }, 97, 24);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(flush_config());
    f.set_births_enabled(false);
    let mut ids = Vec::new();
    for k in 0..2 {
        if (k == 0) == hound_first {
            let id = introduce(&mut f, &world, VH, HUNTING);
            place(&mut f, id, STRIKER_X, LANE_Z, EAST);
            animal_mut(&mut f, id).pose.y_m = SURFACE_M;
            drive(&mut f, id, 1.0, false);
            ids.push(("hound", id));
        } else {
            let (x, z) = (STRIKER_X + 3.0, LANE_Z);
            assert!(f.apply(&world, crate::Command::IntroduceAloft { pose: Pose { x, z, heading_rad: WEST, y_m: SURFACE_M }, founder: BW, stores: StartingStores::FULL }));
            let id = f.animals().last().unwrap().id;
            drive(&mut f, id, 0.0, false);
            let site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 };
            let mut a = animal_mut(&mut f, id);
            a.site = site;
            crate::flight::perch_on_face(&mut a, site);
            ids.push(("bellwing", id));
        }
    }
    neutral(&mut f);
    let hound = ids.iter().find(|(w, _)| *w == "hound").unwrap().1;
    let bw = ids.iter().find(|(w, _)| *w == "bellwing").unwrap().1;
    assert_eq!(hound < bw, hound_first, "fixture: the id order");
    let x0 = animal(&f, hound).pose.x;
    let mut moved_at = None;
    let mut last_x = x0;
    for t in 1..=200u32 {
        f.step_with(&world, &mut flora, 1);
        let x = animal(&f, hound).pose.x;
        if moved_at.is_none() && x != x0 {
            moved_at = Some(t);
        }
        if let Some(fl) = f.side().flushes.get(&bw).copied() {
            let m = moved_at.expect("the hound moved before the flush");
            assert_eq!(fl.from, hound, "flushed from the hound");
            return (t - m, fl.from_x - last_x, x - fl.from_x);
        }
        last_x = x;
    }
    panic!("fixture: no flush in 200 ticks (hound first: {hound_first})");
}

/// **A flush senses the hunter where it stood as the act began, whichever id is lower**
/// (ECS-S4 ordering change 1). The flush records where its threat was when sensed: that is
/// the hunter's pose at the end of the tick before (the act's start), not after its motion
/// this tick, and the step from the hound's first move to the flush is the same with the
/// hound's id below the bellwing's and above it. A motion pass reading the live roster
/// would see a lower-id hound after its step.
#[test]
fn a_flush_senses_the_hunter_as_the_act_began_whichever_id_is_lower() {
    let first = approach(true);
    let second = approach(false);
    for (case, (_, from_minus_before, after_minus_from)) in [("hound first", first), ("bellwing first", second)] {
        assert_eq!(from_minus_before, 0.0, "{case}: the flush read the hound as the tick began");
        assert!(after_minus_from > 0.0, "{case}: the hound moved on in the flush's tick ({after_minus_from})");
    }
    assert_eq!(first.0, second.0, "the flush comes the same number of ticks after the hound's first step");
}

// -------------------------------------------- own-body rules on the frozen layer

/// A tiny deterministic stream for the random cases (splitmix64).
struct Mix(u64);
impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn coin(&mut self) -> bool {
        self.next() & 1 == 1
    }
}

/// Apply a frozen decision's writes the way the act's serial pass does: the body, then its
/// side entries, then its claims in the order made.
fn apply_frozen(out: &mut Fauna, mut o: Own<'_>) {
    let me: Animal = *o.me;
    let (side, kinds) = o.take_side();
    let (i, id, claims) = (o.i, o.id, o.claims);
    out.lane(|cx| {
        cx.animals[i] = me;
        if let Some(s) = side {
            s.apply(&mut cx.side, id, kinds);
        }
        for c in claims {
            c(cx);
        }
    });
}

/// The sprint gate as it was before ECS-S4 (`gait::gate`, the live rule on the roster row),
/// restated as the reference.
fn gate_before(fauna: &mut Fauna, i: usize, founder: Founder, may: bool, held: &mut crate::Actions) {
    fauna.lane(|fauna| {
        let p = *fauna.config.founder(founder);
        let fs = &mut fauna.animals[i].founder_state;
        let (forward, winded) = p.sprint.gate(p.cruise_body_lengths_per_s, fs, held.forward, may, cubarium_voxel::DT);
        if forward > 1.0 {
            fauna.ledger_mut().sprint_ticks_by_founder[founder.index()] += 1;
        }
        if winded {
            fauna.ledger_mut().winded_by_founder[founder.index()] += 1;
        }
        held.forward = forward;
        let (id, tick) = (fauna.animals[i].id, fauna.tick);
        if let Some(tap) = fauna.tap.as_mut() {
            tap.gait(id, tick, forward, p.sprint.effort(p.cruise_body_lengths_per_s));
        }
    });
}

/// **`gate_own` on a frozen layer equals the live gate on the body as the act has it**
/// (ECS-S4). Random stamina, winded flags, asks and permissions; the frozen roster row is a
/// different body (the act's start), the acting copy `me` the one gated. With its claims
/// applied after, the stamina, the forward, the sprint and winded counts and the tap's gait
/// label equal [`gate_before`] on a layer whose row is `me`. A gate that read the frozen row's
/// stamina, dropped a claim, or stamped the tap with another tick fails a case.
#[test]
fn gate_own_on_the_frozen_layer_equals_the_live_gate() {
    let world = clock_off(101);
    let mut f = Fauna::new(hunting_config());
    f.set_births_enabled(false);
    let id = introduce(&mut f, &world, VH, HUNTING);
    let mut base = f.clone();
    base.tick = 40;
    let sample = crate::TapSample {
        tick: 40,
        observation: Vec::new(),
        own: crate::Held::default(),
        executed: crate::Held::default(),
        steer: crate::Steer::Heuristic,
    };
    let mut tap = crate::ActionTap::default();
    tap.push(id, VH, sample);
    base.tap = Some(tap);
    let p = *base.config.founder(VH);
    assert!(p.sprint.effort(p.cruise_body_lengths_per_s) > 1.0, "fixture: the Veilhound sprints");
    let mut rng = Mix(0x5eed);
    let (mut sprinted, mut winded) = (0, 0);
    for case in 0..300 {
        let mut stale = base.roster()[0];
        stale.founder_state.sprint_spent = rng.unit();
        stale.founder_state.winded = rng.coin();
        let mut me = base.roster()[0];
        me.founder_state.sprint_spent = if rng.unit() < 0.2 { 1.0 - 1e-3 * rng.unit() } else { rng.unit() };
        me.founder_state.winded = rng.coin();
        let asked = 3.0 * rng.unit();
        let may = rng.unit() < 0.8;

        let mut live = base.clone();
        *live.body_mut(id) = me;
        let mut held_live = crate::Actions { forward: asked, ..crate::Actions::REST };
        gate_before(&mut live, 0, VH, may, &mut held_live);

        let mut frozen = base.clone();
        *frozen.body_mut(id) = stale;
        let mut held_own = crate::Actions { forward: asked, ..crate::Actions::REST };
        let mut out = frozen.clone();
        {
            let mut o = Own::frozen(frozen.see(), 0);
            o.me = crate::own::Me::Copy(me);
            crate::gait::gate_own(&mut o, VH, may, &mut held_own);
            apply_frozen(&mut out, o);
        }
        assert_eq!(held_own.forward, held_live.forward, "case {case}: the forward");
        assert!(bytes(out.roster()) == bytes(live.roster()), "case {case}: the body differs: stamina {:?} against {:?}", out.roster()[0].founder_state.sprint_spent, live.roster()[0].founder_state.sprint_spent);
        let k = VH.index();
        assert_eq!(out.ledger.sprint_ticks_by_founder[k], live.ledger.sprint_ticks_by_founder[k], "case {case}: sprint ticks");
        assert_eq!(out.ledger.winded_by_founder[k], live.ledger.winded_by_founder[k], "case {case}: windings");
        let label = |c: &Fauna| c.tap.as_ref().unwrap().stream(id).unwrap()[0].executed;
        assert_eq!(label(&out), label(&live), "case {case}: the tap's gait label");
        sprinted += usize::from(live.ledger.sprint_ticks_by_founder[k] > 0);
        winded += usize::from(live.ledger.winded_by_founder[k] > 0);
    }
    assert!(sprinted > 30 && winded > 0, "fixture: the cases sprint ({sprinted}) and wind ({winded})");
}

/// The drop scene of `testpass3_drop_tests`: a small seedporter (glider off) on a rock
/// pocket face at (20, 5, 8), its jump planned to (19, 3, 8) over the edge column (19, 5, 8).
fn drop_scene() -> (World, Fauna) {
    use crate::testpass3_support::{introduce as put, place as at, plain as rock_plain, V};
    let mut w = rock_plain(48, 16, 24);
    for (xs, zs, ys) in [(14..=19, 4..=8, 3..=3), (20..=20, 8..=8, 3..=5), (21..=23, 4..=12, 3..=11), (14..=23, 9..=11, 3..=11)] {
        for z in zs {
            for x in xs.clone() {
                for y in ys.clone() {
                    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    }
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[SP.index()];
    p.active = Activity::Always;
    p.glider = None;
    p.adult_length_m = 0.4;
    p.adult_width_m = 0.3;
    p.adult_height_m = 0.2;
    p.core.body_min = 0.01 * p.core.body_max;
    p.step_up_m = V;
    p.step_down_m = V;
    p.drop = crate::DropRule { after_s: 4.0 * crate::DT, max_m: 3.0, wound_per_m: 0.4, water_max_m: 0.0 };
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    put(&mut f, &w, SP, 4, 2);
    at(&mut f, 0, Site { x: 20, y: 5, z: 8 }, -std::f64::consts::FRAC_PI_2);
    let a = f.animals()[0];
    let plan = super::jump::DropPlan { from: a.site, land: Site { x: 19, y: 3, z: 8 }, edge: Site { x: 19, y: 5, z: 8 }, at: 0 };
    f.side_mut(|s| { s.drop_plans.insert(a.id, plan); });
    f.side_mut(|s| { s.trapped.insert(a.id, super::jump::Trapped { since: 0, checked: 0, site: a.site, cornered: true, aloft: None }); });
    (w, f)
}

/// **`take_off_own` on a frozen layer equals the live jump on the body as the act has it**
/// (ECS-S4). On random poses about the pocket face's edge (some in reach of the edge, some
/// not, some facing away), the frozen roster row stands where the take-off could never go
/// (the far side of the face, facing away), the acting copy `me` at the random pose. With its
/// side entries and claims applied after, the body, the drop plan and trapped entries and
/// the drop books equal the live rule (`take_off`) on a layer whose row is `me`. A jump that
/// read the frozen row's pose never jumps here; one that kept the plan, or lost its books,
/// differs from the live rule.
#[test]
fn take_off_own_on_the_frozen_layer_equals_the_live_jump() {
    use crate::testpass3_support::V;
    let (w, f) = drop_scene();
    let view = w.view();
    let base = f.clone();
    let id = base.roster()[0].id;
    let go = crate::Actions { forward: 1.0, turn: 0.0, feed: 0.0 };
    let mut stale = base.roster()[0];
    stale.pose.x = 20.0 * V + 0.24;
    stale.pose.heading_rad = std::f64::consts::FRAC_PI_2;
    let mut rng = Mix(0xd209);
    let mut jumps = 0;
    for case in 0..200 {
        let mut me = base.roster()[0];
        me.pose.x = 20.0 * V + 0.25 * V * rng.unit() * 2.0;
        me.pose.z = 8.0 * V + V * rng.unit();
        me.pose.heading_rad = -std::f64::consts::FRAC_PI_2 + (rng.unit() - 0.5) * 2.0;
        me.wound = 0.1 * rng.unit();

        let mut live = base.clone();
        *live.body_mut(id) = me;
        super::jump::take_off(&mut live, 0, SP, &view, go);

        let mut frozen = base.clone();
        *frozen.body_mut(id) = stale;
        let mut out = frozen.clone();
        {
            let mut o = Own::frozen(frozen.see(), 0);
            o.me = crate::own::Me::Copy(me);
            super::jump::take_off_own(&mut o, SP, &view, go);
            apply_frozen(&mut out, o);
        }
        assert!(bytes(out.roster()) == bytes(live.roster()), "case {case}: the body differs: {:?} against {:?}", out.roster()[0].pose, live.roster()[0].pose);
        assert_eq!(out.side().drop_plans.get(&id), live.side().drop_plans.get(&id), "case {case}: the drop plan");
        assert_eq!(out.side().trapped.contains_key(&id), live.side().trapped.contains_key(&id), "case {case}: the trapped clock");
        let k = SP.index();
        let books = |c: &Fauna| (c.ledger.drops_by_founder[k], c.ledger.drop_m_by_founder[k], c.ledger.drop_wound_by_founder[k]);
        assert_eq!(books(&out), books(&live), "case {case}: the drop books");
        jumps += usize::from(live.ledger.drops_by_founder[k] > 0);
    }
    assert!(jumps > 20 && jumps < 200, "fixture: some cases jump and some do not ({jumps} of 200)");
}

// ------------------------------------------------ circadian's bail lane, 1 thread == 4

/// **Circadian with its bail lane gives the same bodies and books at one thread and at
/// four** (ECS-S2). At night, with diurnal lineages: two Veilhound packs' adults resting far
/// from their dens under their heuristic (each a walk-home ask: the bail lane, on the live
/// route caches), awake heuristic seedporters perched on the ground going to roost (the
/// glider's better-roost ask: the bail lane too), sleepers and plain resters around them.
/// Whole ticks, 1 thread against 4: the saves are equal and the roster equals the components
/// after every barrier; and a pack adult was sent home (its homing clock runs only in the
/// live walk-home check, which the frozen pass never reaches).
#[test]
fn circadian_with_its_bail_lane_is_the_same_at_one_thread_and_four() {
    let world = at_hour(0.0, 103);
    let mut c = hunting_config();
    for g in [VH, SP, BR] {
        c.founders[g.index()].active = Activity::Diurnal;
    }
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    for (k, den_x) in [(0, 4u32), (1, 40u32)] {
        let den = Site { x: den_x, y: SURFACE_Y, z: 2 + 6 * k };
        assert!(f.apply(&world, crate::Command::FoundPack { den, founder: VH, stores: HUNTING, heading_rad: EAST }), "a pack at {den:?}");
    }
    let hounds: Vec<u64> = f.animals().iter().filter(|a| a.founder == Some(VH)).map(|a| a.id).collect();
    assert!(hounds.len() >= 2, "fixture: pack adults");
    for (n, &id) in hounds.iter().enumerate() {
        place(&mut f, id, 18.0 + 0.7 * n as f64, 0.5 + 0.4 * (n % 5) as f64, EAST);
        // BONDS-PATROL: fed (a hound with an empty stomach is hungry and stays up).
        let gut = f.config.founder(VH).gut;
        let mut a = animal_mut(&mut f, id);
        let full = gut.full_tolerance * gut.capacity(a.body);
        a.stomach.pools[crate::Food::Carrion.index()].organic = full;
    }
    for n in 0..6 {
        let id = introduce(&mut f, &world, SP, StartingStores::FULL);
        place(&mut f, id, 2.0 + 1.3 * n as f64, 2.2, WEST);
        let mut a = animal_mut(&mut f, id);
        let site = a.site;
        crate::flight::perch_on_face(&mut a, site);
    }
    for n in 0..6 {
        let id = introduce(&mut f, &world, BR, StartingStores::FULL);
        place(&mut f, id, 3.0 + 1.5 * n as f64, 1.0, EAST);
        if n % 2 == 0 {
            animal_mut(&mut f, id).state = State::Asleep;
        }
    }
    neutral(&mut f);
    // Every body under its own heuristic (a copy of the layer starts mindless).
    let heuristics = |f: &mut Fauna| {
        let teachers = f.config.teachers;
        let ids: Vec<(u64, Founder)> = f.animals().iter().map(|a| (a.id, a.founder.unwrap())).collect();
        for (id, g) in ids {
            f.controllers.set(id, crate::heuristic(g, teachers));
            assert!(f.controllers.layer(id) == crate::Layer::Heuristic, "fixture: {id} runs its heuristic");
        }
    };
    let (mut one, mut four) = (f.clone(), f);
    heuristics(&mut one);
    heuristics(&mut four);
    let (mut flora_one, mut flora_four) = (Flora::new(FloraConfig::default()), Flora::new(FloraConfig::default()));
    let mut walk_home = 0;
    for t in 1..=120 {
        one.step_with(&world, &mut flora_one, 1);
        four.step_with(&world, &mut flora_four, 4);
        assert!(one.bodies_agree() && four.bodies_agree(), "tick {t}: the roster equals the components after the barrier");
        walk_home += one
            .animals()
            .iter()
            .filter(|a| a.founder == Some(VH) && a.homing_ticks > 0)
            .count();
        if t % 40 == 0 {
            let (a, b) = (one.save(), four.save());
            assert!(a == b, "tick {t}: the saves at one thread and at four differ ({} and {} bytes)", a.len(), b.len());
        }
    }
    assert!(walk_home > 0, "fixture: a pack adult was asked home by the live heuristic");
}
