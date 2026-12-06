//! **BONDS-BATCH2**, the implementer's focused cases for two Veilhound decisions:
//!
//! - **A. The den-holding mother's reach** (Wrysk 2026-12-06: "she may go to a meal she knows of
//!   within the 10 m her young pups can reach, and they come with her"): a hound holding the den
//!   ([`crate::pack::holds_den`]) goes to a carcass it knows within `pup_feast_m` of the den
//!   centre, or to its pack's regroup howl from inside that ring, and no farther; a hungry young
//!   pup that sees her feed there goes to her; fed, she walks home.
//! - **B. The patrol keeps off foreign ground** (Wrysk 2026-12-05: "1, keep off unless in real
//!   need like wolves do"): a searching hound on ground freshly marked by a body it does not
//!   hold as a packmate turns back home, and its patrol's patch is remembered fruitless, while
//!   its reserve (less what it holds back) is at or above `border_cross_reserve`; under it, or on
//!   its own or a packmate's ground, or with its own den on that ground, it patrols on.
//!
//! Every knob a case relies on is set here: den radius 1 m, `pup_feast_m` 3 m, carcass scan 6 m,
//! sight 12 m all round, howls heeded for 60 s and reached within 0.5 m, the search line 0.7,
//! the border line 0.3. No tuned default is asserted. A child of `tactics_tests`.

use super::*;

const DEN_R: f64 = 1.0;
const FEAST_M: f64 = 3.0;
const SCAN_M: f64 = 6.0;
const SEARCH_LINE: f64 = 0.7;
const BORDER_LINE: f64 = 0.3;
/// A marker id no body holds a slot for: a stranger to every hound here.
const STRANGER: u64 = 999_999;

fn set_knobs(f: &mut Fauna) {
    let c = f.config_mut();
    c.hunt.carcass_scan_m = SCAN_M;
    c.hunt.patrol = true;
    let phys = &mut c.founders[CH.index()];
    let s = &mut phys.senses;
    s.sight_m = 12.0;
    s.sight_night_m = 12.0;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = DEN_R;
    pk.rest_radius_m = 0.5 * DEN_R;
    pk.pup_feast_m = FEAST_M;
    pk.tactics.heed_howl = true;
    pk.tactics.howl_keep_s = 60.0;
    pk.tactics.follow_m = 0.5;
    pk.tactics.search_reserve = SEARCH_LINE;
    pk.tactics.border_cross_reserve = BORDER_LINE;
}

/// The face `dx` metres east of `(x, z)`.
fn face_east((x, z): (f64, f64), dx: f64) -> Site {
    Site { x: ((x + dx) / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 }
}

fn lay(f: &mut Fauna, s: Site) -> u64 {
    f.lay_remains(s, LS, 3.0, 0.0, VOXEL_M).expect("a dead body is laid")
}

fn from(f: &Fauna, id: u64, (x, z): (f64, f64)) -> f64 {
    let a = animal(f, id);
    dist((a.pose.x, a.pose.z), (x, z))
}

/// Whether `act` from where `id` stands turns it toward `(x, z)` (or keeps it on that bearing).
fn turns_toward(f: &Fauna, id: u64, act: Actions, (x, z): (f64, f64)) -> bool {
    let a = animal(f, id);
    let want = bearing((a.pose.x, a.pose.z), (x, z));
    angle_between(a.pose.heading_rad + act.turn, want) <= angle_between(a.pose.heading_rad, want) + 1e-9
}

// ------------------------------------------------------------------ A. the den holder's reach

/// A carrier near term, hungry at half its reserve, at the den centre, the knobs above set.
fn holder() -> (World, Flora, Fauna, u64, (f64, f64)) {
    let (w, flora, mut f, hs, den) = whelping(1, 0.5);
    set_knobs(&mut f);
    assert!(crate::pack::holds_den(&f, &animal(&f, hs[0])), "fixture: it holds the den");
    (w, flora, f, hs[0], den)
}

/// **A den holder goes to a carcass it senses inside the ring and not to one beyond it.** A
/// carrier near term at the den centre, hungry, a dead body 2 m east (past the 1 m den radius,
/// inside the 3 m ring, inside its 6 m scan): it walks to it (labelled `feed`, forward, turning
/// toward it). The same body 4.5 m east (beyond the ring, inside its scan): it rests at the den
/// (labelled `den`). Rejects the old den-radius reach (it would rest in the first case) and a
/// reach of the whole scan (it would go in the second).
#[test]
fn bonds_batch2_a_den_holder_goes_to_a_carcass_inside_the_pup_ring_only() {
    let (w, flora, mut f, b, den) = holder();
    let c = lay(&mut f, face_east(den, 2.0));
    let at = crate::pack::centre(f.view().remains.iter().find(|r| r.id == c).expect("laid").site, VOXEL_M);
    assert!(dist(den, at) > DEN_R && dist(den, at) <= FEAST_M, "fixture: inside the ring, beyond the den radius");
    let (act, label) = decide_walking(&mut f, &w, &flora, b);
    assert_eq!(label, "feed", "it goes to the carcass inside the ring ({act:?})");
    assert!(act.forward > 0.0 && turns_toward(&f, b, act, at), "it walks toward it ({act:?})");

    let (w, flora, mut f, b, den) = holder();
    let c = lay(&mut f, face_east(den, 4.5));
    let at = crate::pack::centre(f.view().remains.iter().find(|r| r.id == c).expect("laid").site, VOXEL_M);
    assert!(dist(den, at) > FEAST_M && dist(den, at) <= SCAN_M, "fixture: beyond the ring, inside the scan");
    let (act, label) = decide_walking(&mut f, &w, &flora, b);
    assert_eq!((act, label), (Actions::REST, "den"), "a carcass beyond the ring does not draw it out");
}

/// **A den holder walks to its pack's regroup howl heard from inside the ring, not beyond.** No
/// carcass in the world; a regroup howl of its pack remembered from 2 m east of the den: it
/// walks toward the howl (labelled `feed`). The same howl from 4.5 m east: it rests at the den.
#[test]
fn bonds_batch2_a_den_holder_walks_to_a_howl_from_inside_the_ring_only() {
    for (dx, goes) in [(2.0, true), (4.5, false)] {
        let (w, flora, mut f, b, den) = holder();
        let howl = (den.0 + dx, den.1);
        f.side_mut(|s| {
            let m = s.hounds.entry(b).or_default();
            m.howl = [howl.0, howl.1];
            m.howl_tick = 1;
        });
        set_percept(&mut f, b, &[]);
        let (act, label) = decide_walking(&mut f, &w, &flora, b);
        if goes {
            assert_eq!(label, "feed", "a howl {dx} m out draws it ({act:?})");
            assert!(act.forward > 0.0 && turns_toward(&f, b, act, howl), "it walks toward the howl ({act:?})");
        } else {
            assert_eq!((act, label), (Actions::REST, "den"), "a howl {dx} m out does not draw it");
        }
    }
}

/// The mother (her litter born, its one pup a newborn), the pup, and the den centre: the
/// mother at the den centre, hungry at half her reserve with an empty stomach; the pup beside
/// her, hungry (eating latch on, empty stomach).
fn nursery() -> (World, Flora, Fauna, u64, u64, (f64, f64)) {
    let (w, flora, mut f, hs, den) = whelping(1, 0.5);
    set_knobs(&mut f);
    let m = hs[0];
    animal_mut(&mut f, m).reproduction.escrow = None;
    let pup = f.whelp(&w.view(), m, 1).expect("fixture: the mother pays")[0];
    let teachers = f.config.teachers;
    f.controllers.set(pup, crate::controller::heuristic(CH, teachers));
    assert_eq!(f.den_of(pup), f.den_of(m), "fixture: the pup's den is its mother's");
    place(&mut f, m, den.0, den.1, EAST);
    place(&mut f, pup, den.0, den.1 + 0.4, EAST);
    {
        let cap = crate::body::effective_config(&f.config, &animal(&f, m)).reserve_of(animal(&f, m).body);
        let mut a = animal_mut(&mut f, m);
        a.reserve = 0.5 * cap;
        a.eating = true;
        a.emergency = false;
        a.stomach = crate::Stomach::default();
    }
    {
        let mut p = animal_mut(&mut f, pup);
        p.eating = true;
        p.stomach = crate::Stomach::default();
    }
    let pk = f.config.founder(CH).pack.expect("pack");
    assert!(!pup_travels(&pk, &animal(&f, pup)), "fixture: the pup is under the travel age");
    assert!(crate::pack::holds_den(&f, &animal(&f, m)), "fixture: the mother holds the den");
    (w, flora, f, m, pup, den)
}

/// **The mother goes to a carcass inside the ring, her hungry young pup comes to her there, and
/// fed she walks home** (whole ticks). A dead body 2.5 m east of the den (inside the 3 m ring,
/// beyond the 1 m den radius). Over 30 s: the mother comes within 1 m of it and her stomach
/// takes meat; the pup (under the travel age) comes within 1 m of it and never farther than the
/// ring + 0.5 m from the den. Then the mother made fed (full stomach, latch off, full reserve,
/// held so) for 30 s: she ends within the den radius.
#[test]
fn bonds_batch2_the_mother_eats_inside_the_ring_her_young_pup_comes_and_she_walks_home() {
    let (w, mut flora, mut f, m, pup, den) = nursery();
    let c = lay(&mut f, face_east(den, 2.5));
    let at = crate::pack::centre(f.view().remains.iter().find(|r| r.id == c).expect("laid").site, VOXEL_M);
    let (mut m_near, mut pup_near, mut pup_far, mut ate) = (f64::INFINITY, f64::INFINITY, 0.0f64, 0.0f64);
    for _ in 0..ticks_s(30.0) {
        f.step_with(&w, &mut flora, 1);
        m_near = m_near.min(from(&f, m, at));
        pup_near = pup_near.min(from(&f, pup, at));
        pup_far = pup_far.max(from(&f, pup, den));
        ate = ate.max(animal(&f, m).stomach.organic());
        assert!(!animal(&f, m).emergency, "fixture: not her emergency");
    }
    assert!(m_near <= 1.0 && ate > 0.0, "the mother went to the carcass and ate (nearest {m_near:.2} m, stomach peak {ate})");
    assert!(pup_near <= 1.0, "her young pup came to her at the carcass (nearest {pup_near:.2} m)");
    assert!(pup_far <= FEAST_M + 0.5, "the young pup stayed inside its ring ({pup_far:.2} m out)");

    let gut = f.config.founder(CH).gut;
    let fill = |f: &mut Fauna| {
        let cap = crate::body::effective_config(&f.config, &animal(f, m)).reserve_of(animal(f, m).body);
        let mut a = animal_mut(f, m);
        a.eating = false;
        a.reserve = cap;
        a.stomach = crate::Stomach::default();
        a.stomach.pools[crate::Food::Carrion.index()].organic = gut.full_tolerance * gut.capacity(a.body);
    };
    for _ in 0..ticks_s(30.0) {
        fill(&mut f);
        f.step_with(&w, &mut flora, 1);
    }
    assert!(from(&f, m, den) <= DEN_R, "fed, she walked home ({:.2} m from the den)", from(&f, m, den));
}

/// **A carcass beyond the ring keeps both home** (whole ticks): the same nursery with the dead
/// body 4 m east (beyond the 3 m ring, inside the 6 m scan). Over 30 s the mother and the
/// young pup stay within the den radius.
#[test]
fn bonds_batch2_a_carcass_beyond_the_ring_keeps_the_mother_and_her_young_pup_home() {
    let (w, mut flora, mut f, m, pup, den) = nursery();
    lay(&mut f, face_east(den, 4.0));
    let (mut m_far, mut pup_far) = (0.0f64, 0.0f64);
    for _ in 0..ticks_s(30.0) {
        f.step_with(&w, &mut flora, 1);
        m_far = m_far.max(from(&f, m, den));
        pup_far = pup_far.max(from(&f, pup, den));
    }
    assert!(m_far <= DEN_R, "the mother stayed home ({m_far:.2} m out)");
    assert!(pup_far <= DEN_R, "the young pup stayed home ({pup_far:.2} m out)");
}

// ------------------------------------------------------------------ B. foreign ground

/// A pack of `n`, the first hound 5 m east of its den on the arena's middle row facing east,
/// hungry (stomach empty, latch on, not in its emergency) with its reserve at `share` of its
/// cap, its patrol travelling to a patch 6 m farther east. The knobs above set. Returns the
/// hounds and the den centre.
fn patroller(n: usize, share: f64) -> (World, Flora, Fauna, Vec<u64>, (f64, f64)) {
    let w = arena(17);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    set_knobs(&mut f);
    let hs = pack(&mut f, &w, n);
    let den = crate::pack::centre(f.den_of(hs[0]).expect("a den"), VOXEL_M);
    let h = hs[0];
    place(&mut f, h, den.0 + 5.0, den.1, EAST);
    let cap = crate::body::effective_config(&f.config, &animal(&f, h)).reserve_of(animal(&f, h).body);
    {
        let mut a = animal_mut(&mut f, h);
        a.reserve = share * cap;
        a.eating = true;
        a.emergency = false;
        a.stomach = crate::Stomach::default();
        a.hunt.mode = crate::hunt::HuntMode::Travel;
        a.hunt.patch = (den.0 + 11.0, den.1);
    }
    for &o in &hs[1..] {
        place(&mut f, o, den.0, den.1, EAST);
    }
    set_percept(&mut f, h, &[]);
    (w, flora, f, hs, den)
}

fn mark_at(f: &mut Fauna, w: &World, s: Site, marker: u64) {
    crate::test_social::mark(f, &w.view(), s, marker);
}

fn patch_fruitless(f: &Fauna, h: u64) -> bool {
    let a = animal(f, h);
    a.hunt.is_fruitless(&f.config.hunt, a.hunt.patch.0, a.hunt.patch.1, f.tick, cubarium_voxel::WrapM::ring(RING, f64::INFINITY))
}

/// **On a stranger's fresh mark, well stocked, it turns back.** The patroller at 0.6 of its
/// reserve (under the 0.7 search line, at or over the 0.3 border line) on a cell a stranger
/// marked now: labelled `den`, it walks (forward) turning toward its den, its patrol is idle
/// and the patch it travelled to is remembered fruitless.
#[test]
fn bonds_batch2_a_patroller_on_fresh_foreign_marks_turns_back_home() {
    let (w, flora, mut f, hs, den) = patroller(1, 0.6);
    let h = hs[0];
    let site = animal(&f, h).site;
    mark_at(&mut f, &w, site, STRANGER);
    let patch = animal(&f, h).hunt.patch;
    let (act, label) = decide_walking(&mut f, &w, &flora, h);
    assert_eq!(label, "den", "it turns back ({act:?})");
    assert!(act.forward > 0.0 && turns_toward(&f, h, act, den), "it walks toward its den ({act:?})");
    let a = animal(&f, h);
    assert_eq!(a.hunt.mode, crate::hunt::HuntMode::Idle, "its patrol chooses again");
    assert!(a.hunt.is_fruitless(&f.config.hunt, patch.0, patch.1, f.tick, cubarium_voxel::WrapM::ring(RING, f64::INFINITY)), "the patch beyond is remembered fruitless");
}

/// **In real need it crosses**: the same, its reserve at 0.2 (under the 0.3 border line, not
/// its emergency): it searches on (labelled `search`), its patch not remembered fruitless.
#[test]
fn bonds_batch2_a_patroller_in_real_need_crosses_foreign_ground() {
    let (w, flora, mut f, hs, _) = patroller(1, 0.2);
    let h = hs[0];
    let site = animal(&f, h).site;
    mark_at(&mut f, &w, site, STRANGER);
    let (act, label) = decide_walking(&mut f, &w, &flora, h);
    assert_eq!(label, "search", "it searches on ({act:?})");
    assert!(!patch_fruitless(&f, h), "its patch is not given up");
}

/// **The line is the knob**: at 0.6 of its reserve with the border line moved to 0.65, it
/// crosses; with it at 0.55, it turns back.
#[test]
fn bonds_batch2_the_border_line_is_the_knob() {
    for (line, turns) in [(0.65, false), (0.55, true)] {
        let (w, flora, mut f, hs, _) = patroller(1, 0.6);
        f.config_mut().founders[CH.index()].pack.as_mut().unwrap().tactics.border_cross_reserve = line;
        let h = hs[0];
        let site = animal(&f, h).site;
        mark_at(&mut f, &w, site, STRANGER);
        let (act, label) = decide_walking(&mut f, &w, &flora, h);
        assert_eq!(label == "den", turns, "line {line}: turns back {turns} ({act:?}, {label})");
    }
}

/// **Not foreign, no turn**: well stocked (0.6) on a cell a stranger marked now, and also
/// (a) marked by itself now, (b) marked by a packmate now; or (c) with only the stranger's mark
/// but `mark_fresh` raised to 1 (no mark fresh); or (d) with its own den's cell marked by the
/// stranger as well (its den lies on that ground): in each it searches on (`search`).
#[test]
fn bonds_batch2_own_or_packmate_marks_stale_marks_and_a_den_on_that_ground_do_not_turn_it() {
    for case in ["own", "packmate", "stale", "den"] {
        let (w, flora, mut f, hs, _) = patroller(2, 0.6);
        let h = hs[0];
        let site = animal(&f, h).site;
        mark_at(&mut f, &w, site, STRANGER);
        match case {
            "own" => mark_at(&mut f, &w, site, h),
            "packmate" => {
                assert!(crate::pack::packmate(&f, h, hs[1]), "fixture: packmates");
                mark_at(&mut f, &w, site, hs[1]);
            }
            "stale" => f.config_mut().founders[CH.index()].social.as_mut().expect("a social table").mark_fresh = 1.0,
            _ => {
                let den = f.den_of(h).expect("a den");
                mark_at(&mut f, &w, den, STRANGER);
            }
        }
        let (act, label) = decide_walking(&mut f, &w, &flora, h);
        assert_eq!(label, "search", "{case}: it searches on ({act:?})");
        assert!(!patch_fruitless(&f, h), "{case}: its patch is not given up");
    }
}
