//! **BONDS stage 1, P2's own tests** (`/build/scratch/BONDS/plan-stage1.md` §4 P2, §5; the
//! owner's decisions of the bonded-groups review): conception needs a living mate met recently
//! at a shared den, one brood per den; two founded groups are not packmates; mate choice by
//! relatedness with patience, a parent and its young never; a pair settles only on unmarked
//! ground; a loner holds no den and never marks; provisioning by place feeds an unrelated
//! dependant after the giver's own; a save keeps bonds, kin, marks and dens and refuses
//! schema 100; pairing claims give one world at one thread and at four.
//!
//! Expectations come from the brief's rules and hand-built cases, never from a run's output;
//! every knob a case relies on is set here. A child of `step`, sharing its predation fixture.

use super::predation_fixture::{animal, animal_mut, clock_off, introduce, place, EAST, SURFACE_Y, VOXEL_M};
use crate::bonds::BondKind;
use crate::kin::Kin;
use crate::test_social::{make_dependent, set_den, tie};
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Species};

const VH: Founder = Founder::Chorister;

fn den() -> Site {
    Site { x: 8, y: SURFACE_Y, z: 6 }
}

/// The Veilhound awake always, pairing checked every quarter second, marks by the voxel.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    let s = c.founders[VH.index()].social.as_mut().expect("the Veilhound is social");
    s.pair_check_s = 0.25;
    s.mark_cell_m = VOXEL_M;
    c
}

/// A founded pair at [`den`], births off: the world, the fauna, the lower id and the higher.
fn pair() -> (World, Fauna, u64, u64) {
    let w = clock_off(71);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let ids = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 2);
    assert_eq!(ids.len(), 2, "fixture: a pair");
    let (a, b) = (ids[0].min(ids[1]), ids[0].max(ids[1]));
    assert_eq!(crate::bonded::living_mate(&f, a), Some(b), "fixture: mated");
    (w, f, a, b)
}

fn index(f: &Fauna, id: u64) -> usize {
    f.animals().iter().position(|a| a.id == id).expect("a body")
}

fn ready(f: &Fauna, id: u64) -> Option<u64> {
    crate::bonded::pair_ready(f, index(f, id))
}

fn set_fraction(f: &mut Fauna, id: u64, x: f64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    animal_mut(f, id).reserve = x * cap;
}

// ------------------------------------------------------------------ conception

/// **Only a mated body that met its mate recently, at a shared den, with no brood there,
/// carries — the better fed, the lower id on a tie** (decisions 1, 3, 4).
#[test]
fn conception_needs_a_living_mate_met_recently_at_a_shared_den_with_no_brood_there() {
    // Equal condition: the lower id carries, the higher does not.
    let (w, mut f, a, b) = pair();
    set_fraction(&mut f, a, 0.9);
    set_fraction(&mut f, b, 0.9);
    assert_eq!((ready(&f, a), ready(&f, b)), (Some(b), None), "a tie: the lower id");
    // The better fed carries.
    set_fraction(&mut f, a, 0.5);
    assert_eq!((ready(&f, a), ready(&f, b)), (None, Some(a)), "the better fed");
    set_fraction(&mut f, a, 0.9);
    // Not met within `mate_recent_days`: neither.
    let mut stale = f.clone();
    let r = crate::bonds::Rules::of(stale.config(), VH).unwrap();
    stale.tick += (r.social.mate_recent_days * r.day_s / crate::DT).ceil() as u64 + 1;
    assert_eq!((ready(&stale, a), ready(&stale, b)), (None, None), "a mate not met recently");
    // Dens apart: neither.
    let mut apart = f.clone();
    set_den(&mut apart, b, Some(Site { x: 30, ..den() }));
    assert_eq!((ready(&apart, a), ready(&apart, b)), (None, None), "no shared den");
    // A brood at the den, even another carer's: neither (one litter per den).
    let mut brood = f.clone();
    let other = introduce(&mut brood, &w, VH, StartingStores::FULL);
    let young = introduce(&mut brood, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    set_den(&mut brood, other, Some(den()));
    make_dependent(&mut brood, young, other);
    assert!(crate::social::dependent(brood.config(), &animal(&brood, young)), "fixture: a dependant");
    assert_eq!((ready(&brood, a), ready(&brood, b)), (None, None), "a brood at the den");
    // The mate dead: its slot is cleared at death, and no conception.
    let mut widow = f.clone();
    widow.remove_body(b).expect("removed");
    assert_eq!(crate::bonded::living_mate(&widow, a), None, "the dead mate's slot is cleared");
    assert!(widow.bonds_of(a).iter().all(|x| x.peer != b), "no slot names the dead");
    assert_eq!(ready(&widow, a), None, "a dead mate");
}

// ------------------------------------------------------------------ groups

/// **Two founded groups are not packmates** (no meeting ladder in stage 1): within a group
/// every two grown members are, across groups none are, and the read-out keeps them apart.
#[test]
fn two_founded_groups_are_two_groups_of_packmates() {
    let w = clock_off(72);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let g1 = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 2);
    let g2 = f.found_group(&w, Site { x: 36, ..den() }, VH, StartingStores::FULL, EAST, 2);
    assert_eq!((g1.len(), g2.len()), (2, 2), "fixture: two pairs");
    for (x, y) in [(g1[0], g1[1]), (g2[0], g2[1])] {
        assert!(crate::pack::packmate(&f, x, y) && crate::pack::packmate(&f, y, x), "{x} and {y} are packmates");
    }
    for &x in &g1 {
        for &y in &g2 {
            assert!(!crate::pack::packmate(&f, x, y) && !crate::pack::packmate(&f, y, x), "{x} and {y} are not");
        }
    }
    let ro = crate::social::groups(&f);
    assert_ne!(ro.group_of(g1[0]), ro.group_of(g2[0]), "two groups");
    assert_eq!(ro.group_of(g1[0]), ro.group_of(g1[1]));
}

// ------------------------------------------------------------------ mate choice

/// Three unpaired grown hounds, all tied at full strength; `a` and `b` full siblings (parents
/// two synthetic ids), `c` unrelated. Returns the fauna and the ids.
fn suitors() -> (Fauna, u64, u64, u64) {
    let w = clock_off(73);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let ids: Vec<u64> = (0..3).map(|_| introduce(&mut f, &w, VH, StartingStores::FULL)).collect();
    let (a, b, c) = (ids[0], ids[1], ids[2]);
    for (x, y) in [(a, b), (a, c), (b, c)] {
        tie(&mut f, x, y, BondKind::Companion);
    }
    let (p, q) = ((1u64 << 61) | 0x10, (1u64 << 61) | 0x20);
    f.lane(|cx| {
        cx.side.kin.insert(a, Kin::of_birth(a, (p, None), Some((q, None))));
        cx.side.kin.insert(b, Kin::of_birth(b, (p, None), Some((q, None))));
        cx.side.kin.insert(c, Kin::founder(c));
    });
    (f, a, b, c)
}

/// **Mate choice prefers the least related; a full sibling never, a half sibling only after
/// its patience; a parent and its own young never** (decision 2; BONDS-ODOUR, Wrysk
/// 2026-12-06: relatedness `kin_bar_r` (0.5) or more never pairs, a lesser relative from
/// `kin_close_r` (0.25) keeps the wait; this test took a full sibling after the wait before).
#[test]
fn mate_choice_prefers_the_least_related_never_a_sibling_and_a_half_sibling_only_after_patience() {
    let (f, a, b, c) = suitors();
    let ka = f.side().kin[&a];
    let kb = f.side().kin[&b];
    let social = f.config().founder(VH).social.unwrap();
    let r_ab = crate::kin::relatedness(a, &ka, b, &kb);
    assert!(r_ab >= social.kin_bar_r, "fixture: full siblings ({r_ab})");
    assert_eq!(crate::bonded::first_choice(&f, a), Some(c), "the unrelated suitor first");
    let day_s = crate::bonds::Rules::of(f.config(), VH).unwrap().day_s;
    let patient = (social.kin_patience_days * day_s / crate::DT).ceil() as u64 + 1;
    let wait = |f: &mut Fauna| {
        for id in [a, b] {
            animal_mut(f, id).age_ticks = patient;
        }
    };
    // Without `c`, the full sibling never, before the wait or after it.
    let mut f2 = f.clone();
    crate::test_social::detach(&mut f2, c);
    assert_eq!(crate::bonded::first_choice(&f2, a), None, "a full sibling before patience");
    wait(&mut f2);
    assert_eq!(crate::bonded::first_choice(&f2, a), None, "a full sibling never, however patient");
    // `b` a half sibling (one parent shared, r 0.25): only once `a` has waited its patience.
    let mut f4 = f.clone();
    crate::test_social::detach(&mut f4, c);
    let q2 = (1u64 << 61) | 0x30;
    f4.lane(|cx| {
        cx.side.kin.insert(b, Kin::of_birth(b, (ka.parents[0], None), Some((q2, None))));
    });
    let r_half = crate::kin::relatedness(a, &ka, b, &f4.side().kin[&b]);
    assert!(r_half >= social.kin_close_r && r_half < social.kin_bar_r, "fixture: half siblings ({r_half})");
    assert_eq!(crate::bonded::first_choice(&f4, a), None, "a half sibling before patience");
    wait(&mut f4);
    assert_eq!(crate::bonded::first_choice(&f4, a), Some(b), "the half sibling after patience");
    // A parent and its own young: never, however patient.
    let mut f3 = f4.clone();
    f3.lane(|cx| {
        cx.side.kin.insert(b, Kin::of_birth(b, (a, Some(&ka)), None));
    });
    assert_eq!(crate::bonded::first_choice(&f3, a), None, "a parent and its young never pair");
    assert_eq!(crate::bonded::first_choice(&f3, b), None);
}

// ------------------------------------------------------------------ dens and marks

/// The den the lower of a denless mated pair takes when the pair settles, on a plain at
/// `stranger_mark` marked by a stranger (or unmarked).
fn settle(stranger_mark: Option<Site>) -> (Site, Fauna, u64) {
    let w = clock_off(74);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let a = introduce(&mut f, &w, VH, StartingStores::FULL);
    let b = introduce(&mut f, &w, VH, StartingStores::FULL);
    let stranger = introduce(&mut f, &w, VH, StartingStores::FULL);
    tie(&mut f, a, b, BondKind::Mate);
    place(&mut f, a, 4.125, 1.625, EAST);
    place(&mut f, b, 4.375, 1.625, EAST);
    place(&mut f, stranger, 10.0, 1.5, EAST);
    if let Some(s) = stranger_mark {
        crate::test_social::mark(&mut f, &w.view(), s, stranger);
    }
    assert_eq!((f.den_of(a), f.den_of(b)), (None, None), "fixture: denless");
    let flora = Flora::new(FloraConfig::default());
    let glowcap = flora.config().species(Species::Glowcap);
    let view = w.view();
    let _ = f.pack_routes(&view, VH);
    let every = cubarium_voxel::ticks_at_least_one(f.config().founder(VH).social.unwrap().pair_check_s);
    for _ in 0..every {
        f.lane(|cx| crate::pack::renew_dens(cx, &view, glowcap));
        if f.den_of(a).is_some() {
            break;
        }
        f.tick += 1;
    }
    (f.den_of(a).expect("the pair settles"), f, a)
}

/// **A pair settles only on ground no stranger has marked** (plan §2): the den it takes on an
/// unmarked plain, marked by a stranger, is not taken again.
#[test]
fn a_pair_settles_only_on_unmarked_ground() {
    let (open, _, _) = settle(None);
    let (marked, f, a) = settle(Some(open));
    assert_ne!(marked, open, "the marked face is passed over");
    let w = clock_off(74);
    assert!(!crate::pack::foreign_to(&f, &animal(&f, a), marked, &w.view()), "the den taken is not foreign ground");
}

/// **A loner holds no den and never marks; a mated hound of a group does** (plan §2;
/// BONDS-ODOUR2, Wrysk 2026-12-06: only a hound with a mate marks): a lone introduced hound
/// and a founded pair, awake, over the same steps.
#[test]
fn a_loner_never_marks_and_a_mated_hound_of_a_group_does() {
    let w = clock_off(75);
    let mut flora = Flora::new(FloraConfig::default());
    for grouped in [false, true] {
        let mut f = Fauna::new(config());
        f.set_births_enabled(false);
        let id = if grouped {
            f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 2)[0]
        } else {
            introduce(&mut f, &w, VH, StartingStores::FULL)
        };
        assert_eq!(f.den_of(id).is_some(), grouped, "fixture: a den only for the grouped");
        for _ in 0..40 {
            f.step_with(&w, &mut flora, 1);
        }
        assert!(f.view().animal(id).is_some(), "grouped {grouped}: alive (nothing removes a hound)");
        assert_eq!(f.ledger.marks_laid > 0, grouped, "grouped {grouped}: marks laid {}", f.ledger.marks_laid);
        if !grouped {
            assert_eq!(f.den_of(id), None, "the loner holds no den");
        }
    }
}

/// **Two mates asleep side by side end up on one den** (plan §2 "Home and den": a hound that
/// sleeps within `rest_radius_m` of its mate, near the mate's den, adopts it; BONDS-SPLIT, the
/// stage check's square world counted 2,678 dens taken in four hours). A founded pair, each
/// holding its own den, the two dens 1 m apart (both inside the 12-voxel-deep fixture world:
/// a den off the world is not usable and is never adopted); both asleep 0.25 m apart (inside the 0.5 m
/// `rest_radius_m`) beside them, so each is within `den_radius_m` (4 m) of the other's den.
/// After the adoption pass both hold the same den, and a second pass takes no den: adoption
/// joins the two, it does not swap them.
#[test]
fn mates_asleep_side_by_side_share_one_den_after_adoption() {
    let (w, mut f, a, b) = pair();
    let (da, db) = (Site { x: 8, y: SURFACE_Y, z: 6 }, Site { x: 12, y: SURFACE_Y, z: 6 });
    set_den(&mut f, a, Some(da));
    set_den(&mut f, b, Some(db));
    place(&mut f, a, 2.5, 1.625, EAST);
    place(&mut f, b, 2.75, 1.625, EAST);
    for id in [a, b] {
        let mut x = animal_mut(&mut f, id);
        x.state = crate::State::Asleep;
    }
    let view = w.view();
    f.lane(|cx| crate::bonded::dens(cx, &view));
    let (na, nb) = (f.den_of(a), f.den_of(b));
    assert!(na.is_some() && na == nb, "one den for the two: {na:?} and {nb:?}");
    assert!(na == Some(da) || na == Some(db), "one of their own dens: {na:?}");
    let taken = f.ledger.dens_taken;
    f.tick += 1;
    f.lane(|cx| crate::bonded::dens(cx, &view));
    assert_eq!((f.den_of(a), f.den_of(b)), (na, nb), "settled: the next pass keeps it");
    assert_eq!(f.ledger.dens_taken, taken, "no den taken on the next pass");
}

// ------------------------------------------------------------------ provisioning

/// **Provisioning by place: an unrelated dependant at the den is fed, after the giver's own**
/// (plan §2, adoption): a well-fed adult at its den with its own begging pup and another
/// carer's begging pup there. With only the unrelated one begging, it is fed; with both, the
/// giver's own is first.
#[test]
fn an_adult_feeds_an_unrelated_dependant_at_its_den_after_its_own() {
    let run = |own_begs: bool| -> (f64, f64) {
        let w = clock_off(76);
        let mut f = Fauna::new(config());
        f.set_births_enabled(false);
        let giver = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 1)[0];
        let stranger = introduce(&mut f, &w, VH, StartingStores::FULL);
        let own = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
        let other = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
        make_dependent(&mut f, own, giver);
        make_dependent(&mut f, other, stranger);
        set_den(&mut f, other, Some(den()));
        let (x, z) = crate::pack::centre(den(), VOXEL_M);
        for (k, &id) in [giver, own, other].iter().enumerate() {
            place(&mut f, id, x + 0.1 * k as f64, z, EAST);
        }
        place(&mut f, stranger, x + 8.0, z, EAST);
        set_fraction(&mut f, giver, 1.0);
        for id in [own, other] {
            let mut p = animal_mut(&mut f, id);
            p.stomach = crate::Stomach::default();
            p.eating = id == other || own_begs;
        }
        let before = (animal(&f, own).reserve + animal(&f, own).stomach.organic(), animal(&f, other).reserve + animal(&f, other).stomach.organic());
        let view = w.view();
        f.lane(|cx| crate::pack::upkeep(cx, &view));
        let after = (animal(&f, own).reserve + animal(&f, own).stomach.organic(), animal(&f, other).reserve + animal(&f, other).stomach.organic());
        (after.0 - before.0, after.1 - before.1)
    };
    let (_, alone) = run(false);
    assert!(alone > 0.0, "the unrelated dependant alone is fed: {alone}");
    let (own, other) = run(true);
    assert!(own > 0.0, "its own young is fed: {own}");
    assert!(own >= other, "its own first: own {own}, other {other}");
}

// ------------------------------------------------------------------ saves and threads

/// **A save keeps bonds, kin, marks and dens, and a schema-100 save is refused** (plan §4 P2):
/// a pair with a dependent young and a fresh mark round-trip; the same bytes retagged 100 fail
/// with the message naming the packs and a fresh world.
#[test]
fn a_save_keeps_bonds_kin_marks_and_dens_and_schema_100_is_refused() {
    let (w, mut f, a, b) = pair();
    let young = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    make_dependent(&mut f, young, a);
    crate::test_social::mark(&mut f, &w.view(), den(), a);
    let back = Fauna::load(&f.save()).expect("the layer round-trips");
    for id in [a, b, young] {
        assert_eq!(format!("{:?}", back.bonds_of(id)), format!("{:?}", f.bonds_of(id)), "#{id}'s bonds");
        assert_eq!(back.side().kin.get(&id), f.side().kin.get(&id), "#{id}'s pedigree");
        assert_eq!(back.den_of(id), f.den_of(id), "#{id}'s den");
    }
    assert_eq!(serde_json::to_string(&back.marks).unwrap(), serde_json::to_string(&f.marks).unwrap(), "the marks");
    assert!(!f.bonds_of(a).is_empty() && f.den_of(young).is_some(), "fixture: something to keep");
    let old = cubarium_voxel::statecodec::retag(&f.save(), 100).expect("a named envelope");
    let err = format!("{:#}", Fauna::load(&old).expect_err("schema 100"));
    assert!(err.contains("schema 100") && err.contains("start a fresh world"), "{err}");
}

/// **Conflicting pairing claims give one world at one thread and at four**: four unpaired
/// grown hounds all tied at full strength (each one's first choice the lowest id it is not)
/// stepped alike; the saves match.
#[test]
fn pairing_claims_give_the_same_world_at_one_thread_and_at_four() {
    let w = clock_off(77);
    let mut base = Fauna::new(config());
    base.set_births_enabled(false);
    let ids: Vec<u64> = (0..4).map(|_| introduce(&mut base, &w, VH, StartingStores::FULL)).collect();
    for (k, &x) in ids.iter().enumerate() {
        for &y in &ids[k + 1..] {
            tie(&mut base, x, y, BondKind::Companion);
        }
        place(&mut base, x, 3.0 + 0.5 * k as f64, 1.5, EAST);
    }
    let run = |threads: usize| -> (Vec<u8>, u64) {
        let mut f = base.clone();
        f.set_pool_threads(threads);
        let mut flora = Flora::new(FloraConfig::default());
        for _ in 0..30 {
            f.step_with(&w, &mut flora, 1);
        }
        (f.save(), f.ledger.pairings)
    };
    let (one, pairs) = run(1);
    let (four, _) = run(4);
    assert_eq!(pairs, 2, "fixture: both pairs formed");
    assert!(one == four, "one thread and four give the same world");
}
