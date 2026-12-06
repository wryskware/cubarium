//! **BONDS-ODOUR, whole-tick scenes** (Wrysk 2026-12-06: a Veilhound's pack is the odour it
//! carries; `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md` §5 stage 1). Three
//! decided rules, each made true by the odour and no special case:
//!
//! 1. A pup never alarms at a hound of its own pack, met or not.
//! 2. A returning relative with no pack (it kept the pack odour, its ties faded) is taken back:
//!    no meeting.
//! 3. One that has slept into another pack meets its family on the full meeting ladder.
//! 4. A lean parent at a kill warns off a grown young of its own by display and never strikes;
//!    the young keeps off and stays of the pack. A parent that is not lean lets it eat.
//!
//! Flat soil 40 m round, the day clock off, every Veilhound awake always on its own heuristic
//! with a neutral temperament, sated. Knobs a case relies on are set here (sight 12 m all
//! round, a percept lost after 1 s, meetings within 4 m, the young-looking cut at 0.8 of the
//! adult length, the pup hold 300 s); no tuned default is asserted. A child of
//! `tactics_tests`.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, drive};
use crate::test_social::{make_dependent, set_odour};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const W: u32 = 160;
const D: u32 = 16;
const DEN: Site = Site { x: 32, y: SURFACE_Y, z: 8 };
/// Another den, 20 m round the ring.
const OTHER_DEN: Site = Site { x: 112, y: SURFACE_Y, z: 8 };
const YOUNG_FRACTION: f64 = 0.8;
/// A key no founding label takes (a pack this file makes up).
const OTHER_KEY: u64 = crate::FOUNDING_GROUP_TAG | 9_999;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 6102,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn config() -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Always;
    phys.intent.subject_lost_s = 1.0;
    let s = &mut phys.senses;
    s.sight_m = 12.0;
    s.sight_night_m = 12.0;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = 1.0;
    pk.rest_radius_m = 0.5;
    pk.independence_age_s = 1000.0;
    pk.pup_flee_hold_s = 300.0;
    let t = &mut pk.tactics;
    t.meet_m = 4.0;
    t.young_length_fraction = YOUNG_FRACTION;
    t.lean_reserve = 0.4;
    t.lean_warn_m = 3.0;
    t.lean_warn_hold_s = 60.0;
    c
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
}

fn scene() -> Scene {
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    Scene { w: plain(), f, flora: Flora::new(FloraConfig::default()) }
}

impl Scene {
    fn run(&mut self, s: f64, mut each: impl FnMut(&Fauna)) {
        for _ in 0..ticks(s) {
            self.f.step_with(&self.w, &mut self.flora, 1);
            each(&self.f);
        }
    }
}

fn own_heuristic(f: &mut Fauna, id: u64) {
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
}

fn place(f: &mut Fauna, id: u64, (x, z): (f64, f64), heading_rad: f64) {
    let mut a = f.body_mut(id);
    a.pose = crate::Pose { x, z, heading_rad, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
    a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 };
}

/// Full stomach and reserve, so hunger moves nobody.
fn fed(f: &mut Fauna, id: u64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let k = f.config.founder(VH).gut.capacity(a.body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    m.eating = false;
    m.reserve = cap;
}

fn length_fraction(f: &Fauna, id: u64) -> f64 {
    let phys = f.config.founder(VH);
    phys.body_at(animal(f, id).body).length_m / phys.adult_length_m
}

/// `n` grown hounds founded at `den` (one group), each on its own heuristic, sated.
fn founded(s: &mut Scene, den: Site, n: usize) -> Vec<u64> {
    let ids = s.f.found_group(&s.w, den, VH, StartingStores::FULL, EAST, n);
    assert_eq!(ids.len(), n, "fixture: the group");
    for &id in &ids {
        own_heuristic(&mut s.f, id);
        fed(&mut s.f, id);
        assert!(length_fraction(&s.f, id) >= YOUNG_FRACTION, "fixture: a grown hound does not look young");
    }
    ids
}

fn centre(s: Site) -> (f64, f64) {
    crate::pack::centre(s, VOXEL_M)
}

/// Every slot `x` holds and every slot naming `x` gone (ties long faded both ways).
fn forget_both_ways(f: &mut Fauna, x: u64) {
    f.lane(|cx| {
        cx.side.bonds.remove(&x);
        let holders: Vec<u64> = cx.side.bonds.iter().map(|(k, _)| *k).collect();
        for h in holders {
            if let Some(t) = cx.side.bonds.get_mut(&h) {
                t.forget(x);
            }
        }
    });
}

// ------------------------------------------------------------------ 1. the pup

/// The pup (dependent, at its den, young-looking) of a founded mother; a grown hound `h` of a
/// group founded elsewhere held still 3 m from it, with no slot either way; `h`'s odour set to
/// the pup's pack's when `same_pack`. Stepped 5 s: whether the pup ever alarmed (its
/// stranger tick written).
fn pup_alarm(same_pack: bool) -> bool {
    let mut s = scene();
    let mother = founded(&mut s, DEN, 1)[0];
    let (dx, dz) = centre(DEN);
    place(&mut s.f, mother, (dx - 0.5, dz), EAST);
    assert!(
        s.f.apply(&s.w, Command::IntroduceFounderOnFace { site: DEN, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
        "fixture: the pup"
    );
    let pup = s.f.animals().last().expect("just introduced").id;
    make_dependent(&mut s.f, pup, mother);
    own_heuristic(&mut s.f, pup);
    place(&mut s.f, pup, (dx, dz), EAST);
    fed(&mut s.f, pup);
    assert!(crate::social::dependent(&s.f.config, &animal(&s.f, pup)), "fixture: a dependent pup");
    assert!(length_fraction(&s.f, pup) < YOUNG_FRACTION, "fixture: the pup looks young");
    let h = founded(&mut s, OTHER_DEN, 1)[0];
    drive(&mut s.f, h, 0.0, false);
    place(&mut s.f, h, (dx + 3.0, dz), WEST);
    if same_pack {
        let key = s.f.side().odour.get(&mother).and_then(crate::odour::Odour::key).expect("fixture: the mother has an odour");
        set_odour(&mut s.f, h, key);
    }
    assert!(s.f.side().bonds.get(&pup).is_none_or(|t| t.slots().iter().all(|b| b.peer != h)), "fixture: the pup never met h");
    assert!(s.f.side().bonds.get(&h).is_none_or(|t| t.slots().iter().all(|b| b.peer != pup)), "fixture: h never met the pup");
    assert_eq!(crate::pack::packmate(&s.f, pup, h), same_pack, "fixture: h is the pup's packmate by odour exactly when set so");
    let mut alarmed = false;
    s.run(5.0, |f| alarmed |= f.side().hounds.get(&pup).is_some_and(|m| m.stranger_tick != 0));
    alarmed
}

#[test]
fn bonds_odour_a_pup_never_alarms_at_a_hound_of_its_pack_it_never_met() {
    assert!(pup_alarm(false), "control: a grown hound of another pack in sight alarms the pup");
    assert!(!pup_alarm(true), "a grown hound carrying the pup's pack odour, never met, does not alarm it");
}

// ------------------------------------------------------------------ 2, 3. meetings

/// A founded group of three; the third, `x`, held 2 m from the other two (all awake, sated);
/// `edit` makes `x` what the case needs. Stepped 6 s: the meetings counted.
fn meetings_with(edit: impl FnOnce(&mut Fauna, u64)) -> u64 {
    let mut s = scene();
    let g = founded(&mut s, DEN, 3);
    let (dx, dz) = centre(DEN);
    place(&mut s.f, g[0], (dx, dz), EAST);
    place(&mut s.f, g[1], (dx, dz + 1.0), EAST);
    place(&mut s.f, g[2], (dx + 2.0, dz), WEST);
    edit(&mut s.f, g[2]);
    let before = s.f.ledger.meetings;
    s.run(6.0, |_| {});
    s.f.ledger.meetings - before
}

#[test]
fn bonds_odour_a_returning_relative_that_kept_the_pack_odour_is_taken_back() {
    // Away alone, its ties to the pack long faded both ways; its odour is the pack's still.
    let n = meetings_with(|f, x| forget_both_ways(f, x));
    assert_eq!(n, 0, "no meeting: it is a packmate on sight");
}

#[test]
fn bonds_odour_one_that_slept_into_another_pack_meets_its_family_on_the_ladder() {
    // It carries another pack's odour now; it still holds its old slots (it knows them).
    let n = meetings_with(|f, x| set_odour(f, x, OTHER_KEY));
    assert!(n > 0, "a meeting: it is not their packmate");
}

// ------------------------------------------------------------------ 4. lean parents

const PREY: Founder = Founder::Loftstrider;

/// Body `id` hungry (stomach empty, eating latch on) with its reserve at `reserve` of its cap.
fn hungry_at(f: &mut Fauna, id: u64, reserve: f64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.eating = true;
    m.reserve = reserve * cap;
}

/// A founded pair and their grown young; the parent `p` (the pair's first) at a kill 5 m east
/// of the den, hungry with its reserve at `parent_reserve` of its cap (held so every tick); the
/// young `y` hungry, its reserve half full, 1.9 m from the parent on the far side of the kill.
/// Stepped 10 s. Returns (the parent warned the young, the young's stomach ever rose, the
/// young's wound, strikes by Veilhounds, meetings, packmates at the end).
fn lean_run(parent_reserve: f64) -> (bool, bool, f64, u64, u64, bool) {
    let mut s = scene();
    let g = founded(&mut s, DEN, 3);
    let (p, y) = (g[0], g[2]);
    assert!(crate::odour::relation_in(&s.f, p, y) == Some(crate::odour::Relation::Packmate), "fixture: one pack");
    assert!(s.f.kin_of(y).is_some_and(|k| k.parents.contains(&p)), "fixture: y is p's young by the pedigree");
    let (dx, dz) = centre(DEN);
    let site = Site { x: ((dx + 5.0) / VOXEL_M).floor() as u32, y: SURFACE_Y, z: DEN.z };
    let k = centre(site);
    s.f.lay_remains(site, PREY, 3.0, 0.0, VOXEL_M).expect("a dead body is laid");
    place(&mut s.f, p, (k.0 - 0.9, k.1), EAST);
    place(&mut s.f, y, (k.0 + 1.0, k.1), WEST);
    place(&mut s.f, g[1], (dx - 8.0, dz), EAST);
    drive(&mut s.f, g[1], 0.0, false);
    hungry_at(&mut s.f, y, 0.5);
    let strikes0 = s.f.ledger.strikes_by_founder[VH.index()];
    let meetings0 = s.f.ledger.meetings;
    let (mut warned, mut ate) = (false, false);
    for _ in 0..ticks(10.0) {
        hungry_at(&mut s.f, p, parent_reserve);
        let y0 = animal(&s.f, y).stomach.organic();
        s.f.step_with(&s.w, &mut s.flora, 1);
        warned |= s.f.side().hounds.get(&p).is_some_and(|m| m.warns == Some(y));
        ate |= animal(&s.f, y).stomach.organic() > y0;
    }
    let mates = crate::pack::packmate(&s.f, y, p) && crate::pack::packmate(&s.f, p, y);
    (warned, ate, animal(&s.f, y).wound, s.f.ledger.strikes_by_founder[VH.index()] - strikes0, s.f.ledger.meetings - meetings0, mates)
}

#[test]
fn bonds_odour_a_lean_parent_warns_its_grown_young_off_a_kill_and_never_strikes() {
    let mut c = config();
    let t = &mut c.founders[VH.index()].pack.as_mut().unwrap().tactics;
    assert!(t.lean_reserve > 0.1 && t.lean_reserve < 1.0, "fixture: lean lies between the two arms");
    let (warned, ate, wound, strikes, meetings, mates) = lean_run(0.2);
    assert!(warned, "the lean parent warns its grown young");
    assert!(!ate, "the warned young does not eat at the kill");
    assert_eq!((wound, strikes, meetings), (0.0, 0, 0), "a display only: no wound, no strike, no meeting");
    assert!(mates, "the young stays of the pack");
    let (warned, ate, _, strikes, _, _) = lean_run(1.0);
    assert!(!warned, "control: a parent with its reserve full does not warn");
    assert!(ate, "control: the young eats at the kill beside it");
    assert_eq!(strikes, 0);
}
