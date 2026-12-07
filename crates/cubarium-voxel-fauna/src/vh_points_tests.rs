//! **VH-POINTS**, the implementer's focused cases for three Veilhound meeting rules (the
//! parent's rules on Wrysk's standing go, 2026-12-07; `/build/scratch/VH-POINTS/brief.md`):
//!
//! 1. A catch inside a chase the chaser won does not re-open the assessment
//!    ([`Meeting::chase_won`]).
//! 2. A hound keeps off more than one rival ([`Meeting::kept`], `keep_off_max`).
//! 3. A walk to a pack howl keeps off foreign ground ([`call_walk_keeps_off`]).
//!
//! **How the expectations are worked.** Points 1 and 2 run on a flat lane with the BONDS-THIRD
//! knobs: `resolve_ally` 1 per grown hound, no den, young, age, meat or rival memory term,
//! `yield_ratio` 0.8, `meet_m` 4 m, `close_in_m` 2.5 m; all hounds grown, fed, at full stores (one
//! length, so each weighs 1). B, on its own heuristic, reads 1 on its side; against C and C's
//! packmate D in its senses it reads 1 against 0.8 x 2 = 1.6, under the line, so wherever it
//! assesses it yields. Point 3 uses the BONDS-BATCH2 patroller (reserve 0.6, the border line
//! 0.3) and a stranger's fresh mark. A child of `tactics_tests`.

use super::*;
use crate::test_social::set_odour;

const LANE_W: u32 = 160;
const LANE_D: u32 = 16;
const LANE_Z: f64 = 2.125;
const B_X: f64 = 16.0;
const ODOUR_B: u64 = 0x7E57_0000_5B02;
const ODOUR_C: u64 = 0x7E57_0000_5C03;
const ODOUR_E: u64 = 0x7E57_0000_5E05;

fn lane_ticks(s: f64) -> u64 {
    (s / cubarium_voxel::DT).round() as u64
}

fn lane_world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: LANE_W,
        height: 8,
        depth: LANE_D,
        voxel_m: VOXEL_M,
        seed: 7121,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..LANE_D {
        for x in 0..i64::from(LANE_W) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn lane_config(keep_off_max: u32, keep_off_s: f64) -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    let phys = &mut c.founders[CH.index()];
    phys.active = Activity::Always;
    let s = &mut phys.senses;
    s.sight_m = 12.0;
    s.sight_night_m = 12.0;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.close_in_m = 2.5;
    let t = &mut pk.tactics;
    t.meet_m = 4.0;
    t.display_s = 2.0;
    t.yield_ratio = 0.8;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_meat = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    t.rival_factor = 0.0;
    t.keep_off_max = keep_off_max;
    t.yield_keep_off_s = keep_off_s;
    c
}

struct Lane {
    w: World,
    f: Fauna,
    flora: Flora,
}

impl Lane {
    fn new(keep_off_max: u32, keep_off_s: f64) -> Lane {
        let mut f = Fauna::new(lane_config(keep_off_max, keep_off_s));
        f.set_births_enabled(false);
        Lane { w: lane_world(), f, flora: Flora::new(FloraConfig::default()) }
    }

    /// A grown fed hound at `x` on the lane carrying pack odour `odour`; `held`: stood still by
    /// a script, else on its own heuristic.
    fn hound(&mut self, x: f64, heading: f64, odour: u64, held: bool) -> u64 {
        let id = introduce(&mut self.f, &self.w, CH, StartingStores::FULL);
        let teachers = self.f.config.teachers;
        self.f.controllers.set(id, crate::heuristic(CH, teachers));
        self.f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
        set_odour(&mut self.f, id, odour);
        {
            let mut a = self.f.body_mut(id);
            a.pose = crate::Pose { x, z: LANE_Z, heading_rad: heading, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
            a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M).floor() as u32 };
        }
        let cap = {
            let a = animal(&self.f, id);
            crate::body::effective_config(&self.f.config, &a).reserve_of(a.body)
        };
        let k = self.f.config.founder(CH).gut.capacity(animal(&self.f, id).body);
        {
            let mut m = self.f.body_mut(id);
            m.stomach = crate::Stomach::default();
            m.stomach.pools[crate::Food::Carrion.index()].organic = k;
            m.eating = false;
            m.reserve = cap;
        }
        if held {
            fixture::drive(&mut self.f, id, 0.0, false);
        }
        id
    }

    fn meet(&self, id: u64) -> Meeting {
        self.f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
    }

    fn set_meet(&mut self, id: u64, m: Meeting) {
        self.f.side_mut(|s| s.hounds.entry(id).or_default().meet = m);
    }

    fn step(&mut self) {
        self.f.step_with(&self.w, &mut self.flora, 1);
    }
}

// ------------------------------------------------------------------ 1. a catch in a won chase

/// B chasing C (its meeting at the chase, the chase begun where B stands), C 2 m east (inside
/// `close_in_m`: a catch), C's packmate D 4.5 m east (sensed: B reads 1 against 1.6). C and D
/// held standing. `c_yielded`: C's meeting stands yielded to B, its yield record naming B made
/// in B's meeting; else C has no meeting.
fn chase_scene(c_yielded: bool) -> (Lane, u64, u64) {
    let mut s = Lane::new(4, 60.0);
    let b = s.hound(B_X, EAST, ODOUR_B, false);
    let c = s.hound(B_X + 2.0, WEST, ODOUR_C, true);
    s.hound(B_X + 4.5, WEST, ODOUR_C, true);
    let now = s.f.tick;
    s.set_meet(b, Meeting { rival: Some(c), phase: MeetPhase::Chase, since: now, chased: true, chase_from: [B_X, LANE_Z], seen: [B_X + 2.0, LANE_Z], seen_tick: now, ..Meeting::default() });
    if c_yielded {
        s.set_meet(c, Meeting { rival: Some(b), phase: MeetPhase::Yield, since: now, keep_off: Some((b, now)), keep_off_seen: [B_X, LANE_Z], ..Meeting::default() });
    }
    (s, b, c)
}

/// Step 2 s; whether B fought C, whether it yielded to it, and whether it marked the chase won.
fn watch_chase(s: &mut Lane, b: u64, c: u64) -> (bool, bool, bool) {
    let (mut fought, mut yielded, mut won) = (false, false, false);
    for _ in 0..lane_ticks(2.0) {
        s.step();
        let m = s.meet(b);
        if m.rival == Some(c) {
            fought |= m.phase == MeetPhase::Fight;
            yielded |= m.phase == MeetPhase::Yield;
            won |= m.chase_won;
        }
    }
    (fought, yielded, won)
}

/// **The control: a catch of one that has not yielded assesses again.** C has no yield record: B
/// catches it (fights), and at the fight it reads 1 against 1.6 and yields, as before the rule.
/// Shows the scene's two arms differ only by the yield.
#[test]
fn vh_points_a_catch_of_one_that_did_not_yield_still_assesses() {
    let (mut s, b, c) = chase_scene(false);
    let (fought, yielded, won) = watch_chase(&mut s, b, c);
    assert!(fought, "fixture: B catches C and fights ({:?})", s.meet(b));
    assert!(yielded && !won, "no yield of C's: the catch assesses and B yields (yielded {yielded}, won {won}): {:?}", s.meet(b));
}

/// **A catch in a chase B won goes to the fight and B does not yield.** The same scene, C
/// yielded to B in B's meeting: B marks the chase won, catches C and fights, and never yields
/// although it reads under its line. Catches a fight at a catch that runs the resolve sum again.
#[test]
fn vh_points_a_catch_in_a_won_chase_fights_and_does_not_reassess() {
    let (mut s, b, c) = chase_scene(true);
    let (fought, yielded, won) = watch_chase(&mut s, b, c);
    assert!(won, "B marks the chase won: {:?}", s.meet(b));
    assert!(fought, "the catch goes to the fight: {:?}", s.meet(b));
    assert!(!yielded, "no new assessment: B does not yield to the one it ran down: {:?}", s.meet(b));
}

// ------------------------------------------------------------------ 2. more than one rival

/// B (on its heuristic) with yield records of C then E (E newest), seeded by the record's own
/// rule at `keep_off_max` `max`. C 3 m east (inside `meet_m`, held); E 18 m east (out of its
/// sight, its last-seen point beyond `meet_m`).
fn two_rivals(max: u32) -> (Lane, u64, u64) {
    let mut s = Lane::new(max, 60.0);
    let b = s.hound(B_X, EAST, ODOUR_B, false);
    let c = s.hound(B_X + 3.0, WEST, ODOUR_C, true);
    let e = s.hound(B_X + 18.0, WEST, ODOUR_E, true);
    let now = s.f.tick;
    let mut m = Meeting::default();
    m.record_yield(KeepOff { rival: c, at: now, seen: [B_X + 3.0, LANE_Z] }, max);
    m.record_yield(KeepOff { rival: e, at: now, seen: [B_X + 18.0, LANE_Z] }, max);
    s.set_meet(b, m);
    (s, b, c)
}

/// **It keeps off both.** At `keep_off_max` 4 both records stand; with C inside `meet_m` B opens
/// no meeting with it and gets farther from it. At 1 (the old single record) the newer record
/// (E) pushed C's out, and B meets C. The two arms differ only by the knob.
#[test]
fn vh_points_a_hound_keeps_off_both_rivals_it_yielded_to() {
    for (max, keeps) in [(4, true), (1, false)] {
        let (mut s, b, c) = two_rivals(max);
        let held = s.meet(b).kept().iter().flatten().count();
        assert_eq!(held, if keeps { 2 } else { 1 }, "max {max}: records held");
        let start = dist((animal(&s.f, b).pose.x, 0.0), (animal(&s.f, c).pose.x, 0.0));
        let mut met = false;
        for _ in 0..lane_ticks(2.0) {
            s.step();
            met |= s.meet(b).rival == Some(c);
        }
        let end = dist((animal(&s.f, b).pose.x, 0.0), (animal(&s.f, c).pose.x, 0.0));
        if keeps {
            assert!(!met, "max {max}: B does not meet C, whose record still binds: {:?}", s.meet(b));
            assert!(end > start, "max {max}: B gets off C ({start:.2} m -> {end:.2} m)");
        } else {
            assert!(met, "max {max}: C's record was dropped; B meets C: {:?}", s.meet(b));
        }
    }
}

/// **The record set's own rules**: a new yield goes first; a second yield to the same rival
/// replaces its record (no duplicate); at the cap the oldest goes.
#[test]
fn vh_points_records_newest_first_one_per_rival_oldest_dropped_at_the_cap() {
    let k = |rival: u64, at: u64| KeepOff { rival, at, seen: [rival as f64, 0.0] };
    let mut m = Meeting::default();
    for (r, at) in [(1, 10), (2, 20), (3, 30)] {
        m.record_yield(k(r, at), 3);
    }
    let ids = |m: &Meeting| m.kept().iter().flatten().map(|k| k.rival).collect::<Vec<_>>();
    assert_eq!(ids(&m), vec![3, 2, 1]);
    assert_eq!(m.keep_off, Some((3, 30)), "the latest stays in the record's old field");
    m.record_yield(k(1, 40), 3);
    assert_eq!(ids(&m), vec![1, 3, 2], "a second yield to 1 replaces its record");
    m.record_yield(k(4, 50), 3);
    assert_eq!(ids(&m), vec![4, 1, 3], "at the cap the oldest (2) goes");
    let over = Meeting { rival: Some(9), phase: MeetPhase::Fight, chase_won: true, ..m }.over();
    assert_eq!((ids(&over), over.chase_won, over.rival), (vec![4, 1, 3], false, None), "the end of a meeting keeps the records, not the chase");
}

/// **Each record ends by its own clock.** `yield_keep_off_s` 2 s; B holds a record of C made at
/// the start and one of E made 1 s later, both far off (18 m and 12 m, last seen there, beyond
/// `meet_m` and its band). At 2.5 s C's (2.5 s old) has gone and E's (1.5 s old) stands.
#[test]
fn vh_points_each_record_ends_by_its_own_clock() {
    let mut s = Lane::new(4, 2.0);
    let b = s.hound(B_X, EAST, ODOUR_B, false);
    let c = s.hound(B_X + 18.0, WEST, ODOUR_C, true);
    let e = s.hound(B_X - 12.0, EAST, ODOUR_E, true);
    let mut m = Meeting::default();
    m.record_yield(KeepOff { rival: c, at: s.f.tick, seen: [B_X + 18.0, LANE_Z] }, 4);
    s.set_meet(b, m);
    for _ in 0..lane_ticks(1.0) {
        s.step();
    }
    let mut m = s.meet(b);
    m.record_yield(KeepOff { rival: e, at: s.f.tick, seen: [B_X - 12.0, LANE_Z] }, 4);
    s.set_meet(b, m);
    for _ in 0..lane_ticks(1.5) {
        s.step();
    }
    let ids: Vec<u64> = s.meet(b).kept().iter().flatten().map(|k| k.rival).collect();
    assert_eq!(ids, vec![e], "C's record ran out, E's stands: {:?}", s.meet(b));
}

/// **A schema-102 meeting loads**: a meeting saved before VH-POINTS (by name, no
/// `keep_off_earlier`, no `chase_won`) reads its one yield record as the latest, none earlier,
/// the chase not won.
#[test]
fn vh_points_a_meeting_saved_before_the_record_set_loads_with_its_record() {
    let old = r#"{"rival":null,"phase":"None","since":0,"chased":false,"chase_from":[0.0,0.0],"fought":false,"seen":[0.0,0.0],"seen_tick":0,"away":false,"keep_off":[7,120],"keep_off_seen":[3.5,4.5],"ran_off":null}"#;
    let m: Meeting = serde_json::from_str(old).expect("an old meeting loads");
    let recs: Vec<KeepOff> = m.kept().iter().flatten().copied().collect();
    assert_eq!(recs, vec![KeepOff { rival: 7, at: 120, seen: [3.5, 4.5] }]);
    assert!(!m.chase_won);
}

// ------------------------------------------------------------------ 3. walks to a howl

/// The BONDS-BATCH2 patroller (one hound, 5 m east of its den, reserve `share`), with a regroup
/// howl of its pack remembered from 6 m farther east (well inside `howl_keep_s`, beyond
/// `follow_m`), heard now.
fn howl_walker(share: f64) -> (World, Flora, Fauna, u64, (f64, f64), (f64, f64)) {
    let w = arena(17);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    {
        let c = f.config_mut();
        let phys = &mut c.founders[CH.index()];
        let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
        pk.den_radius_m = 1.0;
        pk.tactics.heed_howl = true;
        pk.tactics.howl_keep_s = 60.0;
        pk.tactics.follow_m = 0.5;
        pk.tactics.search_reserve = 0.7;
        pk.tactics.border_cross_reserve = 0.3;
    }
    let hs = pack(&mut f, &w, 1);
    let h = hs[0];
    let den = crate::pack::centre(f.den_of(h).expect("a den"), VOXEL_M);
    place(&mut f, h, den.0 + 5.0, den.1, EAST);
    let cap = crate::body::effective_config(&f.config, &animal(&f, h)).reserve_of(animal(&f, h).body);
    {
        let mut a = animal_mut(&mut f, h);
        a.reserve = share * cap;
        a.eating = true;
        a.emergency = false;
        a.stomach = crate::Stomach::default();
    }
    let howl = (den.0 + 11.0, den.1);
    let now = f.tick;
    f.side_mut(|s| {
        let m = s.hounds.entry(h).or_default();
        m.howl = [howl.0, howl.1];
        m.howl_tick = now.max(1);
    });
    set_percept(&mut f, h, &[]);
    (w, flora, f, h, den, howl)
}

fn stranger_mark(f: &mut Fauna, w: &World, (x, z): (f64, f64)) {
    crate::test_social::mark(f, &w.view(), Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 }, 999_999);
}

/// Whether `act` from where `id` stands turns it toward `(x, z)` (or keeps it on that bearing)
/// and moves it.
fn walks_toward(f: &Fauna, id: u64, act: Actions, (x, z): (f64, f64)) -> bool {
    let a = animal(f, id);
    let want = bearing((a.pose.x, a.pose.z), (x, z));
    act.forward > 0.0 && angle_between(a.pose.heading_rad + act.turn, want) <= angle_between(a.pose.heading_rad, want) + 1e-9
}

/// **Standing on a stranger's fresh marks, well stocked, it does not walk on to the howl: it
/// turns home** (labelled `den`). Before the rule the howl took it across. The control: in real
/// need (reserve 0.2, under the 0.3 line) the same howl draws it on (labelled `search`).
#[test]
fn vh_points_a_howl_walk_turns_back_on_foreign_ground_unless_in_real_need() {
    for (share, keeps_off) in [(0.6, true), (0.2, false)] {
        let (w, flora, mut f, h, den, howl) = howl_walker(share);
        let at = (animal(&f, h).pose.x, animal(&f, h).pose.z);
        stranger_mark(&mut f, &w, at);
        assert!(crate::pack::foreign_to(&f, &animal(&f, h), animal(&f, h).site, &w.view()), "fixture: it stands on foreign ground");
        let (act, label) = decide_walking(&mut f, &w, &flora, h);
        if keeps_off {
            assert_eq!(label, "den", "share {share}: it turns home, not on to the howl ({act:?})");
            assert!(!walks_toward(&f, h, act, howl) || walks_toward(&f, h, act, den), "share {share}: not on toward the howl ({act:?})");
        } else {
            assert_eq!(label, "search", "share {share}: in real need it heeds the howl ({act:?})");
            assert!(walks_toward(&f, h, act, howl), "share {share}: it walks toward the howl ({act:?})");
        }
    }
}

/// **The place it would walk to counts too, and its own den is never kept off**: on clean ground
/// with the howl's place marked by a stranger, the walk is kept off; unmarked, it is not; a howl
/// from its den (within `den_radius_m` of the den centre), with the ground it stands on marked,
/// is not kept off.
#[test]
fn vh_points_a_howl_from_foreign_ground_is_kept_off_and_one_from_its_den_is_not() {
    let (w, _flora, mut f, h, den, howl) = howl_walker(0.6);
    let view = w.view();
    let a = animal(&f, h);
    let tac = tac(&f);
    let pk = f.config.founder(CH).pack.expect("a pack table");
    let den_site = f.den_of(h).expect("a den");
    assert!(!call_walk_keeps_off(&f, &view, &a, &tac, &pk, den_site, howl), "clean ground both ends: it walks");
    stranger_mark(&mut f, &w, howl);
    assert!(call_walk_keeps_off(&f, &view, &a, &tac, &pk, den_site, howl), "the howl's place is foreign: kept off");
    stranger_mark(&mut f, &w, (a.pose.x, a.pose.z));
    assert!(!call_walk_keeps_off(&f, &view, &a, &tac, &pk, den_site, den), "toward its own den: never kept off");
}
