//! **BONDS-ODOUR, the sense pass** (Wrysk 2026-12-06: a Veilhound's pack odour changes only by
//! sleeping beside packmates; a scent mark carries the pack's key). Mechanisms on the sense pass
//! alone (no controller, no sleep rule: states are set by hand), each body sensing once per
//! stagger, every knob a case reads set here:
//!
//! 1. A newcomer's odour moves only while it sleeps beside sleeping hounds of the pack: not
//!    awake beside them, not asleep beside them awake, not asleep alone. Asleep beside them it
//!    becomes their packmate; the pack moves less than it does.
//! 2. Two dispersers resting together become one pack that matches neither home.
//! 3. A hound asleep alone a long while keeps its odour: still its pack's packmate with no
//!    slot left either way.
//! 4. A mated packmate refreshes its pack's mark though its marker is gone; a hound of another
//!    pack reads that ground as foreign and lays nothing there.
//! 5. Kin at `kin_known_r` is a known neighbour for life, never a packmate by kinship alone.
//! 6. Siblings never pair however long they wait; a half sibling pairs only after the wait.
//! 7. (BONDS-ODOUR2) A mark carries the marker's whole odour: two hounds blended into one new
//!    pack read each other's marks as their own, though their heaviest keys differ.
//! 8. (BONDS-ODOUR2) Only a hound with a mate marks: an unmated den holder lays nothing and
//!    still reads its pack's mark as its own.
//! 9. (BONDS-ODOUR2) Every Veilhound carries an odour: one introduced alone carries a key of
//!    its own, and sleeping beside a pack moves it by the step, never a take-over at once.
//!
//! The odour moves 10 % of the way per sensing (`odour_take_days` set to ten sensing intervals).

use super::predation_fixture::{EAST, SURFACE_Y, VOXEL_M, animal, animal_mut, introduce, place};
use crate::bonds::{BondKind, Rules};
use crate::kin::{Kin, relatedness};
use crate::odour::Odour;
use crate::test_social::{set_den, set_odour, tie};
use crate::{Activity, Fauna, FaunaConfig, Founder, Social, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{DT, World};
use cubarium_voxel_flora::Site;

const VH: Founder = Founder::Chorister;
const A: u64 = crate::FOUNDING_GROUP_TAG | 1_001;
const B: u64 = crate::FOUNDING_GROUP_TAG | 1_002;
const Z: f64 = 1.5;

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    let stagger = c.perception.stagger_ticks();
    let day_s = c.life.ecological_day_s;
    let p = &mut c.founders[VH.index()];
    p.social = Some(Social {
        bond_near_m: 1.5,
        odour_match: 0.6,
        odour_take_days: 10.0 * stagger as f64 * DT / day_s,
        mark_cell_m: 1.0,
        mark_half_life_days: 2.0,
        mark_fresh: 0.25,
        mark_refresh_days: 0.5,
        ..Social::VEILHOUND
    });
    p.temperament.amplitude.social = 0.0;
    p.rest.rest_sense = 1.0;
    let s = &mut p.senses;
    s.sight_half_angle_deg = 180.0;
    s.sight_m = 6.0;
    s.sight_night_m = 6.0;
    s.hearing_m = 6.0;
    s.tremor_m = 6.0;
    c
}

/// A plain 40 m round, the day clock off.
fn plain() -> World {
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};
    let mut w = World::empty(VoxelConfig {
        width: 160,
        height: 8,
        depth: 12,
        voxel_m: VOXEL_M,
        seed: 6101,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..12 {
        for x in 0..160 {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn sense_for(f: &mut Fauna, w: &World, ticks: u64) {
    for _ in 0..ticks {
        f.tick += 1;
        crate::perception::sense_pass_on(f, &w.view(), false, 1.0, 1);
    }
}

/// A grown hound at `x` on the lane, its odour the one key `key`, asleep (light rest, so it
/// senses) or awake.
fn hound(f: &mut Fauna, w: &World, x: f64, key: u64, asleep: bool) -> u64 {
    let id = introduce(f, w, VH, StartingStores::FULL);
    place(f, id, x, Z, EAST);
    let mut a = animal_mut(f, id);
    a.pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
    a.emergency = false;
    if asleep {
        a.state = crate::State::Asleep;
        a.doze.light = true;
    }
    drop(a);
    set_odour(f, id, key);
    id
}

fn odour(f: &Fauna, id: u64) -> Odour {
    f.side().odour.get(&id).copied().unwrap_or_default()
}

fn stagger(f: &Fauna) -> u64 {
    f.config.perception.stagger_ticks()
}

// ------------------------------------------------------------------ 1. only by sleeping beside

#[derive(Clone, Copy, PartialEq, Debug)]
enum Arm {
    /// The newcomer and the pack asleep side by side.
    SleepBeside,
    /// All awake side by side.
    AwakeBeside,
    /// The newcomer asleep beside the pack awake.
    SleepBesideAwake,
    /// The newcomer asleep 15 m from the pack asleep.
    SleepAlone,
}

/// The pack (three of key A, 0.4 m apart) and a newcomer of key B 0.4 m from the nearest;
/// `sensings` sensings each. Returns the newcomer's odour, a pack member's, and whether the
/// newcomer and that member are packmates at the end.
fn newcomer(arm: Arm, sensings: u64) -> (Odour, Odour, bool) {
    let w = plain();
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let pack_asleep = matches!(arm, Arm::SleepBeside | Arm::SleepAlone);
    let pack: Vec<u64> = [10.4, 10.8, 11.2].into_iter().map(|x| hound(&mut f, &w, x, A, pack_asleep)).collect();
    let x = if arm == Arm::SleepAlone { 25.0 } else { 10.0 };
    let n = hound(&mut f, &w, x, B, arm != Arm::AwakeBeside);
    assert!(!crate::pack::packmate(&f, n, pack[0]), "fixture: the newcomer starts outside the pack");
    let s = stagger(&f);
    sense_for(&mut f, &w, sensings * s);
    (odour(&f, n), odour(&f, pack[0]), crate::pack::packmate(&f, n, pack[0]))
}

#[test]
fn bonds_odour_a_newcomers_odour_moves_only_while_it_sleeps_beside_the_sleeping_pack() {
    let start = Odour::of_key(B);
    for arm in [Arm::AwakeBeside, Arm::SleepBesideAwake, Arm::SleepAlone] {
        let (o, p, mates) = newcomer(arm, 30);
        assert_eq!(o, start, "{arm:?}: the newcomer's odour is unchanged");
        assert_eq!(p, Odour::of_key(A), "{arm:?}: the pack's odour is unchanged");
        assert!(!mates, "{arm:?}: still not packmates");
    }
    // Asleep beside the sleeping pack: hand-worked, with the pack held at A it would carry
    // 1 − 0.9^n of A after n sensings (0.41 at 5, 0.96 at 30); the pack drifts a little toward
    // B, so the newcomer's share of A is at most that, and well past the line at 30.
    let (o5, p5, mates5) = newcomer(Arm::SleepBeside, 5);
    assert!(o5.weight(A) > 0.2 && o5.weight(A) <= 1.0 - 0.9f64.powi(5) + 1e-6, "five sensings: {o5:?}");
    assert!(!mates5, "five sensings: not yet past the line");
    assert!(p5.weight(B) < o5.weight(A), "one against three: the pack moves less than the newcomer ({p5:?} vs {o5:?})");
    let (o30, _, mates30) = newcomer(Arm::SleepBeside, 30);
    assert!(o30.weight(A) >= 0.6, "thirty sensings: past the line ({o30:?})");
    assert!(mates30, "it sleeps its way into the pack");
}

// ------------------------------------------------------------------ 2. a new pack

#[test]
fn bonds_odour_two_dispersers_resting_together_become_a_pack_that_matches_neither_home() {
    let w = plain();
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    // Each home is one awake hound far from the pair and from each other.
    let home_a = hound(&mut f, &w, 20.0, A, false);
    let home_b = hound(&mut f, &w, 30.0, B, false);
    let da = hound(&mut f, &w, 5.0, A, true);
    let db = hound(&mut f, &w, 6.0, B, true);
    assert!(crate::pack::packmate(&f, da, home_a) && crate::pack::packmate(&f, db, home_b), "fixture: each disperser smells of home");
    let s = stagger(&f);
    sense_for(&mut f, &w, 60 * s);
    let (oa, ob) = (odour(&f, da), odour(&f, db));
    // Two moving toward each other by 10 % a sensing meet at half and half.
    for o in [oa, ob] {
        assert!((o.weight(A) - 0.5).abs() < 0.05 && (o.weight(B) - 0.5).abs() < 0.05, "half and half: {o:?}");
    }
    assert!(crate::pack::packmate(&f, da, db) && crate::pack::packmate(&f, db, da), "the two are one pack");
    for (d, home) in [(da, home_a), (da, home_b), (db, home_a), (db, home_b)] {
        assert!(!crate::pack::packmate(&f, d, home) && !crate::pack::packmate(&f, home, d), "{d} matches neither home ({home})");
    }
    assert_eq!(odour(&f, home_a), Odour::of_key(A), "a home's odour never moved");
}

// ------------------------------------------------------------------ 3. alone, nothing fades

#[test]
fn bonds_odour_a_hound_alone_keeps_its_pack_odour_and_is_a_packmate_with_no_slot_left() {
    let w = plain();
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let home = hound(&mut f, &w, 30.0, A, false);
    let away = hound(&mut f, &w, 5.0, A, true);
    let s = stagger(&f);
    sense_for(&mut f, &w, 200 * s);
    assert_eq!(odour(&f, away), Odour::of_key(A), "asleep alone: nothing changes");
    assert!(f.side().bonds.get(&away).is_none_or(|t| t.slots().is_empty()), "fixture: it holds no slot");
    assert!(f.side().bonds.get(&home).is_none_or(|t| t.slots().is_empty()), "fixture: no slot names it");
    assert!(crate::pack::packmate(&f, home, away) && crate::pack::packmate(&f, away, home), "a packmate by odour");
    assert_eq!(crate::odour::relation_in(&f, home, away), Some(crate::odour::Relation::Packmate));
}

// ------------------------------------------------------------------ 4. marks by pack key

#[test]
fn bonds_odour_a_packmate_refreshes_its_packs_mark_and_another_pack_reads_it_foreign() {
    let w = plain();
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let r = Rules::of(f.config(), VH).expect("the Veilhound keeps bonds");
    let den = Site { x: 40, y: SURFACE_Y, z: 6 };
    // Y of pack A at 10 m, Z of pack B at 20 m, both awake, grown, holding a den, each with a
    // mate of its pack far off (only a hound with a mate marks).
    let y = hound(&mut f, &w, 10.0, A, false);
    let z = hound(&mut f, &w, 20.0, B, false);
    for (id, x) in [(y, 30.0), (z, 36.0)] {
        set_den(&mut f, id, Some(den));
        assert!(!crate::social::dependent(&f.config, &animal(&f, id)), "fixture: grown");
        let m = hound(&mut f, &w, x, A, false);
        tie(&mut f, id, m, BondKind::Mate);
    }
    assert_eq!(odour(&f, z), Odour::of_key(B), "fixture: the tie gave Z's mate Z's odour");
    let width = 160.0 * VOXEL_M;
    let cell_of = |f: &Fauna, id: u64| {
        let a = animal(f, id);
        crate::marks::MarkCell::at(a.pose.x, a.pose.z, width, r.social.mark_cell_m)
    };
    let (cy, cz) = (cell_of(&f, y), cell_of(&f, z));
    // Pack A's marks under both, laid by no body in the world (its marker gone); older than
    // the refresh, still fresh.
    let t0 = f.tick;
    let (pa, pb) = (Odour::of_key(A), Odour::of_key(B));
    f.marks.lay(&r, cy, &pa, t0);
    f.marks.lay(&r, cz, &pa, t0);
    let refresh = (r.social.mark_refresh_days * r.day_s / DT).ceil() as u64;
    f.tick += refresh + 1;
    let s = stagger(&f);
    sense_for(&mut f, &w, s);
    let refreshed = f.marks.laid_by(&r, cy, &pa).expect("pack A's mark is there");
    assert!(refreshed > t0 + refresh, "Y refreshed its pack's mark ({refreshed} after {t0})");
    let ground = |id: u64| f.side().percepts.get(&id).map(|p| p.ground).unwrap_or_default();
    assert!(ground(y).is_own(), "Y stands on its pack's ground");
    assert!(ground(z).is_foreign(), "Z stands on foreign ground");
    assert_eq!(f.marks.laid_by(&r, cz, &pb), None, "Z lays nothing on foreign ground");
    assert_eq!(f.marks.laid_by(&r, cz, &pa), Some(t0), "and pack A's mark there is untouched");
}

// ------------------------------------------------------------------ 7, 8. whole-odour marks; pairs mark

/// Two grown hounds on the lane, awake, holding a den, each with odour `odours[k]`; the
/// first at 10 m, the second at 20 m.
fn den_holders(f: &mut Fauna, w: &World, odours: [Odour; 2]) -> [u64; 2] {
    let den = Site { x: 40, y: SURFACE_Y, z: 6 };
    let ids = [hound(f, w, 10.0, A, false), hound(f, w, 20.0, A, false)];
    for (id, o) in ids.into_iter().zip(odours) {
        set_den(f, id, Some(den));
        f.lane(|cx| {
            cx.side.odour.insert(id, o);
        });
    }
    ids
}

fn cell_under(f: &Fauna, r: &Rules, id: u64) -> crate::marks::MarkCell {
    let a = animal(f, id);
    crate::marks::MarkCell::at(a.pose.x, a.pose.z, 160.0 * VOXEL_M, r.social.mark_cell_m)
}

#[test]
fn bonds_odour2_hounds_blended_into_one_pack_read_each_others_marks_as_their_own() {
    // Y (A 0.55, B 0.45) and Z (B 0.55, A 0.45): overlap 0.9 at odour_match 0.6, one pack,
    // their heaviest keys differ. Y's mark under Z (laid with Y's whole odour) is Z's own
    // ground, and Z, a mated packmate, refreshes it once stale rather than laying beside it.
    let w = plain();
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let r = Rules::of(f.config(), VH).expect("the Veilhound keeps bonds");
    let (oy, oz) = (Odour::from_weights([(A, 0.55), (B, 0.45)]), Odour::from_weights([(B, 0.55), (A, 0.45)]));
    let [y, z] = den_holders(&mut f, &w, [oy, oz]);
    tie(&mut f, y, z, BondKind::Mate);
    f.lane(|cx| {
        cx.side.odour.insert(y, oy);
        cx.side.odour.insert(z, oz);
    });
    assert!(crate::pack::packmate(&f, y, z), "fixture: one pack by overlap");
    assert_ne!(oy.key(), oz.key(), "fixture: heaviest keys differ");
    let cz = cell_under(&f, &r, z);
    let t0 = f.tick;
    f.marks.lay(&r, cz, &oy, t0);
    let s = stagger(&f);
    sense_for(&mut f, &w, s);
    let ground = f.side().percepts.get(&z).map(|p| p.ground).unwrap_or_default();
    assert!(ground.is_own() && !ground.is_foreign(), "Z reads Y's mark as its pack's: {ground:?}");
    assert_eq!(f.marks.read(&r, cz, f.tick).count(), 1, "fresh: Z lays nothing beside it");
    let refresh = (r.social.mark_refresh_days * r.day_s / DT).ceil() as u64;
    f.tick += refresh + 1;
    sense_for(&mut f, &w, s);
    let marks: Vec<crate::marks::Mark> = f.marks.read(&r, cz, f.tick).map(|(m, _)| m).collect();
    assert_eq!(marks.len(), 1, "stale: refreshed in place, not a second mark");
    assert!(marks[0].laid > t0 + refresh, "Z refreshed it");
    assert_eq!(marks[0].odour, oz, "the refreshed mark carries the refresher's odour");
}

#[test]
fn bonds_odour2_only_a_hound_with_a_mate_marks_and_an_unmated_one_still_reads_its_packs_marks() {
    // Y (mated) and Z (no mate), one pack, both grown den holders, awake, on unmarked ground.
    let w = plain();
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let r = Rules::of(f.config(), VH).expect("the Veilhound keeps bonds");
    let pa = Odour::of_key(A);
    let [y, z] = den_holders(&mut f, &w, [pa, pa]);
    let m = hound(&mut f, &w, 33.0, A, false);
    tie(&mut f, y, m, BondKind::Mate);
    assert!(crate::bonded::living_mate(&f, y).is_some() && crate::bonded::living_mate(&f, z).is_none(), "fixture: Y mated, Z not");
    let (cy, cz) = (cell_under(&f, &r, y), cell_under(&f, &r, z));
    let s = stagger(&f);
    sense_for(&mut f, &w, s);
    assert!(f.marks.laid_by(&r, cy, &pa).is_some(), "the mated hound marks unmarked ground");
    assert_eq!(f.marks.read(&r, cz, f.tick).count(), 0, "the unmated hound lays nothing");
    // A stale mark of its pack under Z: Z reads it as its own and does not refresh it.
    let t0 = f.tick;
    f.marks.lay(&r, cz, &pa, t0);
    let refresh = (r.social.mark_refresh_days * r.day_s / DT).ceil() as u64;
    f.tick += refresh + 1;
    sense_for(&mut f, &w, s);
    let ground = f.side().percepts.get(&z).map(|p| p.ground).unwrap_or_default();
    assert!(ground.is_own(), "Z reads its pack's mark as its own: {ground:?}");
    assert_eq!(f.marks.laid_by(&r, cz, &pa), Some(t0), "Z does not refresh it");
    // Given a mate, Z refreshes it.
    let n = hound(&mut f, &w, 37.0, A, false);
    tie(&mut f, z, n, BondKind::Mate);
    sense_for(&mut f, &w, s);
    assert!(f.marks.laid_by(&r, cz, &pa).is_some_and(|t| t > t0 + refresh), "mated, Z refreshes it");
}

// ------------------------------------------------------------------ 9. every hound has an odour

#[test]
fn bonds_odour2_a_hound_introduced_alone_carries_its_own_key_and_moves_by_the_step() {
    let w = plain();
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let lone = introduce(&mut f, &w, VH, StartingStores::FULL);
    let other = introduce(&mut f, &w, VH, StartingStores::FULL);
    for id in [lone, other] {
        assert_eq!(f.odour_of(id), Some(Odour::of_key(crate::FOUNDING_GROUP_TAG | id)), "introduced alone: a key of its own");
    }
    assert!(!crate::pack::packmate(&f, lone, other), "two lone arrivals are two packs");
    // Asleep beside two sleeping hounds of pack A for one sensing (step 0.1): it carries 0.9
    // of its own key and 0.1 of A, not A whole.
    for (id, x) in [(lone, 10.0)] {
        place(&mut f, id, x, Z, EAST);
        let mut a = animal_mut(&mut f, id);
        a.pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
        a.emergency = false;
        a.state = crate::State::Asleep;
        a.doze.light = true;
    }
    hound(&mut f, &w, 10.5, A, true);
    hound(&mut f, &w, 11.0, A, true);
    // Exactly the lone hound's one sensing: the pass on its stagger slot. A whole stagger of
    // passes would let the A hounds (other slots) sense first and already carry some of its
    // key when it reads them.
    let s = stagger(&f);
    while (f.tick + 1) % s != lone % s {
        f.tick += 1;
    }
    sense_for(&mut f, &w, 1);
    let o = odour(&f, lone);
    let own = crate::FOUNDING_GROUP_TAG | lone;
    assert!((o.weight(own) - 0.9).abs() < 1e-3 && (o.weight(A) - 0.1).abs() < 1e-3, "one step, not a take-over: {o:?}");
}

// ------------------------------------------------------------------ 5, 6. kin for life

/// Hounds `a`, full sibling `s` (r ½), half sibling `h` (¼) and first cousin `c` (⅛) by
/// hand-built pedigrees (grandparents g1 × g2 with children p1, p2; a and s = p1 × x, h = p1 ×
/// z, c = p2 × y), none of them met, each of its own pack.
fn family(f: &mut Fauna, w: &World) -> [u64; 4] {
    let ids: Vec<u64> = (0..4).map(|k| hound(f, w, 5.0 + 6.0 * k as f64, B + k as u64, false)).collect();
    let (a, s, h, c) = (ids[0], ids[1], ids[2], ids[3]);
    let syn = |n: u64| (1u64 << 61) | (0x900 + n);
    let (g1, g2, p1, p2, x, y, z) = (syn(1), syn(2), syn(3), syn(4), syn(5), syn(6), syn(7));
    let kp1 = Kin::of_birth(p1, (g1, None), Some((g2, None)));
    let kp2 = Kin::of_birth(p2, (g1, None), Some((g2, None)));
    let ka = Kin::of_birth(a, (p1, Some(&kp1)), Some((x, None)));
    let ks = Kin::of_birth(s, (p1, Some(&kp1)), Some((x, None)));
    let kh = Kin::of_birth(h, (p1, Some(&kp1)), Some((z, None)));
    let kc = Kin::of_birth(c, (p2, Some(&kp2)), Some((y, None)));
    f.lane(|cx| {
        for (id, k) in [(a, ka), (s, ks), (h, kh), (c, kc)] {
            cx.side.kin.insert(id, k);
        }
    });
    assert_eq!(relatedness(a, &ka, s, &ks), 0.5, "fixture: full siblings");
    assert_eq!(relatedness(a, &ka, h, &kh), 0.25, "fixture: half siblings");
    assert_eq!(relatedness(a, &ka, c, &kc), 0.125, "fixture: first cousins");
    [a, s, h, c]
}

#[test]
fn bonds_odour_kin_is_a_known_neighbour_for_life_and_never_a_packmate_by_kinship() {
    use crate::odour::Relation;
    let w = plain();
    let mut c = config();
    c.founders[VH.index()].social.as_mut().unwrap().kin_known_r = 0.25;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let [a, s, h, cousin] = family(&mut f, &w);
    let rel = |f: &Fauna, x: u64| crate::odour::relation_in(f, a, x);
    for now in [f.tick, f.tick + 1_000_000_000] {
        f.tick = now;
        assert_eq!(rel(&f, s), Some(Relation::Neighbour), "a full sibling of another pack, never met: known");
        assert_eq!(rel(&f, h), Some(Relation::Neighbour), "a half sibling: known");
        assert_eq!(rel(&f, cousin), Some(Relation::Stranger), "a cousin, under kin_known_r: a stranger");
    }
    // Kinship never makes a packmate; a shared odour does.
    assert!(!crate::pack::packmate(&f, a, s));
    let key = odour(&f, a).key().expect("fixture: a has an odour");
    set_odour(&mut f, s, key);
    assert_eq!(rel(&f, s), Some(Relation::Packmate));
}

#[test]
fn bonds_odour_siblings_never_pair_however_long_they_wait_and_a_half_sibling_only_after_it() {
    let w = plain();
    let mut c = config();
    {
        let soc = c.founders[VH.index()].social.as_mut().unwrap();
        soc.pair_level = 0.5;
        soc.kin_close_r = 0.25;
        soc.kin_bar_r = 0.5;
        soc.kin_patience_days = 2.0;
    }
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let [a, s, h, cousin] = family(&mut f, &w);
    // The cousin out of the way; a tied at full strength to both siblings.
    crate::test_social::detach(&mut f, cousin);
    tie(&mut f, a, s, BondKind::Companion);
    tie(&mut f, a, h, BondKind::Companion);
    let first = |f: &Fauna| crate::bonded::first_choice(f, a);
    let day_s = Rules::of(f.config(), VH).unwrap().day_s;
    assert_eq!(first(&f), None, "before the wait: neither sibling");
    animal_mut(&mut f, a).age_ticks = (2.0 * day_s / DT).ceil() as u64 + 1;
    assert_eq!(first(&f), Some(h), "after the wait: the half sibling");
    crate::test_social::detach(&mut f, h);
    for days in [3.0, 30.0, 3000.0] {
        animal_mut(&mut f, a).age_ticks = (days * day_s / DT).ceil() as u64;
        assert_eq!(first(&f), None, "{days} days grown: never the full sibling");
    }
}
