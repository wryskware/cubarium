//! **BONDS-INDEP6: the independent pass over the Veilhound pack odour** (`/build/scratch/BONDS/
//! brief-indep6.md`; Wrysk's decisions of 2026-12-06 in `design/veilhound.md`,
//! "The pack and its odour", and Design A of
//! `design/handoffs/veilhound-scent-bonds-proposal-2026-12-06.md`). Written from those rules, not
//! from the package's own tests. The rule each test protects is numbered as in the brief:
//!
//! 1. Pack = odour: overlap at `odour_match`; ties and kinship alone never make or unmake one.
//! 2. A newborn carries its mother's odour; founders of a group share one key; every hound has one.
//! 3. Odour moves only asleep beside sleeping hounds, toward their mean, over `odour_take_days`;
//!    not awake, not alone, never fading; one pass reads every odour as it was before the pass.
//! 4. A relative that kept the pack's odour is a packmate on sight; one of another odour is a known
//!    neighbour met on the full ladder.
//! 5. Two dispersers that sleep together become a pack matching neither home.
//! 6. A pup never alarms at an unmet hound of its own odour; it flees one of another odour.
//! 7. A howl is classed by the caller's odour, whatever the hearer remembers.
//! 8. A mark carries the maker's whole odour, read by overlap; a packmate's refresh replaces it;
//!    only a mated hound marks; an unmated packmate reads it as own, also after the maker died.
//! 9. Kin at 0.5 never pair; 0.25 only after `kin_patience_days`; unrelated at once.
//! 10. The read-out: packs by odour, pairs by mutual mate memory, a tie into another pack ignored.
//! 11. A lean parent at a kill warns its grown young off by display; a fed parent does not; a
//!     dependent pup is never warned off.
//! 12. Save and load keep every odour and mark exactly; the schema is 102.
//!
//! Every expectation is worked by hand on knobs each case sets itself (no shipped default is
//! asserted): `odour_match` 0.6, and `odour_take_days` set so one sensing pass moves an odour a
//! tenth of the way (`s` = 0.1). One sensing pass is one tick of the sense pass with every body
//! sensing on every tick (`remote_hz` = the tick rate). Scenes run whole ticks on flat soil plains
//! with the day clock off and every Veilhound awake always. A child of `tactics_tests`.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, clock_off, drive, introduce};
use crate::bonds::{BondKind, Rules};
use crate::kin::{Kin, relatedness, synthetic};
use crate::marks::{MarkCell, MarkField};
use crate::odour::{Odour, Relation};
use crate::pack::tactics::{MeetPhase, Meeting};
use crate::test_social::{make_dependent, mark};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const PREY: Founder = Founder::Loftstrider;
const FULL: StartingStores = StartingStores::FULL;
/// Pack keys no founding makes (a test's packs).
const KA: u64 = 0xA0_0001;
const KB: u64 = 0xB0_0002;
const KC: u64 = 0xC0_0003;
/// A body id no body holds (the marker of another pack's mark).
const ABSENT: u64 = 9_999_999;
/// `odour_take_days` is set so a pass moves an odour by `1 / TAKE_PASSES` of the way.
const TAKE_PASSES: f64 = 10.0;
const STEP: f64 = 1.0 / TAKE_PASSES;
const MATCH: f64 = 0.6;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

// ------------------------------------------------------------------ bodies and plains

/// Flat soil 40 m round (160 voxels) and 4 m deep, the day clock off.
const W40: u32 = 160;
const D40: u32 = 16;

fn plain40(seed: u64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W40,
        height: 8,
        depth: D40,
        voxel_m: VOXEL_M,
        seed,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D40 {
        for x in 0..i64::from(W40) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn put(f: &mut Fauna, id: u64, (x, z): (f64, f64), heading_rad: f64) {
    let mut a = f.body_mut(id);
    a.pose = crate::Pose { x, z, heading_rad, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
    a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 };
}

fn own_heuristic(f: &mut Fauna, id: u64) {
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
}

fn set_smell(f: &mut Fauna, id: u64, o: Odour) {
    f.lane(|cx| {
        cx.side.odour.insert(id, o);
    });
}

fn smell(f: &Fauna, id: u64) -> Odour {
    f.odour_of(id).expect("every Veilhound carries an odour")
}

fn rules(f: &Fauna) -> Rules {
    Rules::of(f.config(), VH).expect("the Veilhound keeps bonds")
}

/// `holder`'s own slot for `peer`, `kind` at `strength`, met now (one side; no odour change).
fn remember(f: &mut Fauna, holder: u64, peer: u64, kind: BondKind, strength: f64) {
    let r = rules(f);
    let now = f.tick();
    f.lane(|cx| {
        cx.side.bonds.entry(holder).or_default().note(peer, kind, strength, now, &r, 0);
    });
}

fn has_slot(f: &Fauna, holder: u64, peer: u64) -> bool {
    let r = rules(f);
    f.side().bonds.get(&holder).is_some_and(|t| t.get(peer, f.tick(), &r).is_some())
}

fn set_kin(f: &mut Fauna, id: u64, k: Kin) {
    f.lane(|cx| {
        cx.side.kin.insert(id, k);
    });
}

/// Body `id`'s pedigree as recorded, or a founder's (related to no one) when none is.
fn kin(f: &Fauna, id: u64) -> Kin {
    f.side().kin.get(&id).copied().unwrap_or(Kin::founder(id))
}

/// Full siblings of two parents no body stands for (synthetic, from `seed`).
fn siblings_kin(seed: u64) -> Kin {
    Kin {
        parents: [synthetic(seed, 0), synthetic(seed, 1)],
        grandparents: [synthetic(seed, 2), synthetic(seed, 3), synthetic(seed, 4), synthetic(seed, 5)],
    }
}

fn relation(f: &Fauna, me: u64, other: u64) -> Relation {
    crate::odour::relation_in(f, me, other).expect("a Veilhound")
}

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
}

fn wound(f: &Fauna, id: u64) -> f64 {
    f.view().animal(id).map_or(f64::INFINITY, |a| a.wound)
}

fn gap(w: &World, f: &Fauna, a: u64, b: u64) -> f64 {
    let (p, q) = (animal(f, a).pose, animal(f, b).pose);
    let (dx, dz) = w.config().wrap_m().delta((p.x, p.z), (q.x, q.z));
    dx.hypot(dz)
}

fn near(x: f64, want: f64, tol: f64) -> bool {
    (x - want).abs() <= tol
}

// ------------------------------------------------------------------ the sense pass

/// Every body senses on every tick; senses 6 m all round; `bond_near_m` 2 m; a resting hound
/// senses as an awake one; [`TAKE_PASSES`]; kin known from 0.25; marks on 1 m cells, fresh above
/// 0.25 of a 2-day half-life, re-marked after half a day.
fn sense_config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    let day_s = c.life.ecological_day_s;
    let p = &mut c.founders[VH.index()];
    p.temperament.amplitude.social = 0.0;
    p.rest.rest_sense = 1.0;
    let s = &mut p.senses;
    s.sight_m = 6.0;
    s.sight_night_m = 6.0;
    s.hearing_m = 6.0;
    s.tremor_m = 6.0;
    s.sight_half_angle_deg = 180.0;
    s.sight_still_fraction = 1.0;
    let so = p.social.as_mut().expect("the Veilhound keeps bonds");
    so.bond_near_m = 2.0;
    so.odour_match = MATCH;
    so.odour_take_days = TAKE_PASSES * DT / day_s;
    so.kin_known_r = 0.25;
    so.mark_cell_m = 1.0;
    so.mark_half_life_days = 2.0;
    so.mark_fresh = 0.25;
    so.mark_refresh_days = 0.5;
    c
}

/// `n` sensing passes (one tick each, every body sensing).
fn passes(f: &mut Fauna, w: &World, n: usize) {
    assert_eq!(f.config().perception.stagger_ticks(), 1, "fixture: every body senses on every pass");
    for _ in 0..n {
        f.tick += 1;
        crate::perception::sense_pass_on(f, &w.view(), false, 1.0, 1);
    }
}

/// A grown hound at `at` of the one key `key`, asleep (light rest, so it still senses) or awake.
fn sense_hound(f: &mut Fauna, w: &World, at: (f64, f64), heading: f64, key: u64, asleep: bool) -> u64 {
    let id = introduce(f, w, VH, FULL);
    put(f, id, at, heading);
    set_smell(f, id, Odour::of_key(key));
    let mut a = f.body_mut(id);
    a.emergency = false;
    if asleep {
        a.state = crate::State::Asleep;
        a.doze.light = true;
    } else {
        a.state = crate::State::Walking;
    }
    id
}

fn tracks(f: &Fauna, me: u64, other: u64) -> bool {
    f.side().percepts.get(&me).is_some_and(|p| p.track(other).is_some_and(|t| t.known))
}

// ------------------------------------------------------------------ 3. how an odour moves

/// **Rule 3: an odour moves only while its hound sleeps beside sleeping hounds, toward theirs by
/// `s` a pass, and never fades.** `a` of key A, `b` of key B, 1 m apart (inside `bond_near_m`):
/// - both asleep, one pass: `a` is A 0.9, B 0.1 (hand-worked: (1 − s)·A + s·B, `s` 0.1);
/// - both awake, 20 passes: `a` is still A alone, though it senses `b`;
/// - `a` awake beside `b` asleep, 20 passes: unchanged;
/// - both asleep 3 m apart (sensed, outside `bond_near_m`), 20 passes: unchanged;
/// - `a` asleep alone (`b` 20 m off, out of every sense), 200 passes: exactly A, nothing faded.
#[test]
fn bonds_indep6_odour_moves_only_while_asleep_beside_sleeping_hounds() {
    let w = plain40(601);
    let c = sense_config();
    // (a's odour after `n` passes, whether a tracked b at the end).
    let run = |gap_m: f64, a_asleep: bool, b_asleep: bool, n: usize| -> (Odour, bool) {
        let mut f = Fauna::new(c.clone());
        f.set_births_enabled(false);
        let a = sense_hound(&mut f, &w, (10.0, 2.0), EAST, KA, a_asleep);
        let b = sense_hound(&mut f, &w, (10.0 + gap_m, 2.0), WEST, KB, b_asleep);
        passes(&mut f, &w, n);
        assert_eq!(animal(&f, a).state == crate::State::Asleep, a_asleep, "fixture: a's state holds");
        (smell(&f, a), tracks(&f, a, b))
    };
    let (o, seen) = run(1.0, true, true, 1);
    assert!(seen, "fixture: the sleeper senses its neighbour");
    assert!(near(o.weight(KA), 1.0 - STEP, 1e-5) && near(o.weight(KB), STEP, 1e-5), "asleep beside a sleeper, one pass: A 0.9 B 0.1, got {o:?}");

    let (o, seen) = run(1.0, false, false, 20);
    assert!(seen, "fixture: awake, it senses the other");
    assert_eq!(o, Odour::of_key(KA), "awake beside another: unchanged");
    let (o, seen) = run(1.0, false, true, 20);
    assert!(seen, "fixture: awake, it senses the sleeper");
    assert_eq!(o, Odour::of_key(KA), "awake beside a sleeper: unchanged");
    let (o, seen) = run(3.0, true, true, 20);
    assert!(seen, "fixture: 3 m off, it senses the other");
    assert_eq!(o, Odour::of_key(KA), "asleep, the other beyond bond_near_m: unchanged");
    let (o, seen) = run(20.0, true, true, 200);
    assert!(!seen, "fixture: 20 m off is out of every sense");
    assert_eq!(o, Odour::of_key(KA), "asleep alone for 200 passes: nothing fades");
}

/// **Rule 3: within one pass no hound sees another's new odour.** Three sleepers of keys A, B
/// and C, each within 1 m of the other two, one pass in which all three sense. Each moves toward
/// the MEAN of the other two as they were before the pass: own key 0.9, each other key 0.05
/// (hand-worked: (1 − s)·own + s·(½·X + ½·Y)). A pass that wrote each new odour before the next
/// hound read it would leave the later hounds off this (B's own key 0.9025, A's 0.0475); one that
/// summed the others instead of averaging would give own key 0.818.
#[test]
fn bonds_indep6_one_pass_reads_every_odour_as_it_was_before_the_pass() {
    let w = plain40(602);
    let mut f = Fauna::new(sense_config());
    f.set_births_enabled(false);
    let a = sense_hound(&mut f, &w, (10.0, 1.5), EAST, KA, true);
    let b = sense_hound(&mut f, &w, (11.0, 1.5), WEST, KB, true);
    let c = sense_hound(&mut f, &w, (10.5, 2.3), WEST, KC, true);
    passes(&mut f, &w, 1);
    for (id, own, others) in [(a, KA, [KB, KC]), (b, KB, [KA, KC]), (c, KC, [KA, KB])] {
        let o = smell(&f, id);
        assert!(near(o.weight(own), 0.9, 1e-5), "body {id}: its own key 0.9, got {o:?}");
        for k in others {
            assert!(near(o.weight(k), 0.05, 1e-5), "body {id}: each other key 0.05, got {o:?}");
        }
    }
}

/// **Rule 5 (and 3, "a disperser smells of home until it sleeps with others"; 10, the read-out
/// by odour).** Disperser `a` from pack A (home packmate `ha`, awake 15 m off) and `b` from
/// pack B (`hb`, awake 22 m off) sleep 1 m apart for 30 passes. Hand-worked: `a`'s weight of A
/// follows w' = (1 − s)·w + s·(1 − w), so w = ½ + ½·(1 − 2s)^30 ≈ 0.5006; `b` mirrors it. So `a`
/// and `b` overlap ≈ 0.999 (one pack) while each overlaps its home ≈ 0.50 < 0.6 (left it). The
/// read-out puts `a` and `b` in one pack and neither home in it.
#[test]
fn bonds_indep6_two_dispersers_sleeping_together_become_a_pack_matching_neither_home() {
    let w = plain40(603);
    let mut f = Fauna::new(sense_config());
    f.set_births_enabled(false);
    let a = sense_hound(&mut f, &w, (10.0, 2.0), EAST, KA, true);
    let b = sense_hound(&mut f, &w, (11.0, 2.0), WEST, KB, true);
    let ha = sense_hound(&mut f, &w, (25.0, 2.0), WEST, KA, false);
    let hb = sense_hound(&mut f, &w, (32.0, 2.0), WEST, KB, false);
    assert!(crate::pack::packmate(&f, a, ha) && crate::pack::packmate(&f, b, hb), "fixture: each starts in its home pack");
    assert!(!crate::pack::packmate(&f, a, b), "fixture: the dispersers start apart");
    passes(&mut f, &w, 30);
    assert!(!tracks(&f, a, ha) && !tracks(&f, b, hb), "fixture: the homes are out of the dispersers' senses");
    let want = 0.5 + 0.5 * (1.0 - 2.0 * STEP).powi(30);
    let (oa, ob) = (smell(&f, a), smell(&f, b));
    assert!(near(oa.weight(KA), want, 1e-4) && near(ob.weight(KB), want, 1e-4), "each keeps {want:.4} of its home key: {oa:?} / {ob:?}");
    assert_eq!((smell(&f, ha), smell(&f, hb)), (Odour::of_key(KA), Odour::of_key(KB)), "the awake homes are unchanged");
    assert!(crate::pack::packmate(&f, a, b) && crate::pack::packmate(&f, b, a), "the two sleepers are one pack");
    assert!(!crate::pack::packmate(&f, a, ha) && !crate::pack::packmate(&f, b, hb), "neither matches its home any more");
    let ro = crate::social::groups(&f);
    assert!(ro.group_of(a).is_some() && ro.group_of(a) == ro.group_of(b), "the read-out: one pack of the two ({ro:?})");
    assert!(ro.group_of(ha) != ro.group_of(a) && ro.group_of(hb) != ro.group_of(a), "the read-out: neither home in it ({ro:?})");
}

// ------------------------------------------------------------------ 2. where an odour comes from

/// **Rule 2: founders of one group share one key; every hound carries an odour.** A group of
/// three founded at one den: one odour, of one key, among all three. A second group of two at
/// another den: one odour, not the first's. Two hounds introduced alone: each has an odour, a
/// pack of its own (no match with each other or either group).
#[test]
fn bonds_indep6_founders_share_one_key_and_a_lone_arrival_carries_its_own() {
    let w = plain40(604);
    let mut f = Fauna::new(sense_config());
    f.set_births_enabled(false);
    let g1 = f.found_group(&w, Site { x: 32, y: SURFACE_Y, z: 8 }, VH, FULL, EAST, 3);
    let g2 = f.found_group(&w, Site { x: 112, y: SURFACE_Y, z: 8 }, VH, FULL, EAST, 2);
    assert_eq!((g1.len(), g2.len()), (3, 2), "fixture: the groups");
    let l1 = introduce(&mut f, &w, VH, FULL);
    let l2 = introduce(&mut f, &w, VH, FULL);
    let o1 = smell(&f, g1[0]);
    assert_eq!(o1.entries().count(), 1, "a founding odour is one key: {o1:?}");
    for &m in &g1 {
        assert_eq!(smell(&f, m), o1, "every founder of the first group carries its one key");
    }
    let o2 = smell(&f, g2[0]);
    assert_eq!(smell(&f, g2[1]), o2, "the second group shares its own key");
    assert_eq!(o2.entries().count(), 1, "a founding odour is one key: {o2:?}");
    assert!(o1.overlap(&o2) == 0.0, "two groups carry different keys");
    for l in [l1, l2] {
        let o = smell(&f, l);
        assert_eq!(o.entries().count(), 1, "a lone arrival carries one key: {o:?}");
        for other in [g1[0], g2[0], if l == l1 { l2 } else { l1 }] {
            assert!(!crate::pack::packmate(&f, l, other), "a lone arrival {l} is a pack of its own, not {other}'s");
        }
    }
}

/// A breeding config (conception at once, a one-second gestation) on [`sense_config`]'s table.
fn breeding_config() -> FaunaConfig {
    let mut c = sense_config();
    let p = &mut c.founders[VH.index()];
    let pk = p.pack.as_mut().expect("the Veilhound's pack table");
    pk.litter_interval_s = 0.0;
    pk.breed_reserve_fraction = 0.0;
    p.core.reserve_cap = 10.0;
    p.core.reproduction = crate::Reproduction {
        surplus_floor: 0.0,
        surplus_hold_s: 1.5,
        gestation_s: 1.0,
        birth_interval_s: 0.05,
        litters_per_year: 0,
        breeding_after_dry_days: 0.0,
        breeding_phase: 0.0,
        breeding_window: 1.0,
        ..p.core.reproduction
    };
    let so = p.social.as_mut().expect("social");
    so.mate_recent_days = 10.0;
    c
}

/// **Rule 2: a newborn carries its mother's odour, whole.** A founded pair at its den, awake and
/// held still, each given a different blended odour that still matches the other's (overlap
/// 0.7): A 0.8 + B 0.2, and A 0.7 + C 0.3. Stepped until a young is born: its odour is its
/// mother's (the body its `mother` names) exactly, keys and weights, not a key of its own and not
/// the founding key alone.
#[test]
fn bonds_indep6_a_newborn_carries_its_mothers_whole_odour() {
    let w = clock_off(605);
    let mut f = Fauna::new(breeding_config());
    let den = Site { x: 24, y: SURFACE_Y, z: 6 };
    let g = f.found_group(&w, den, VH, FULL, EAST, 2);
    assert_eq!(g.len(), 2, "fixture: a pair");
    let (lo, hi) = (g[0].min(g[1]), g[0].max(g[1]));
    let (x, z) = crate::pack::centre(den, VOXEL_M);
    let smells = [Odour::from_weights([(KA, 0.8), (KB, 0.2)]), Odour::from_weights([(KA, 0.7), (KC, 0.3)])];
    for (k, (id, fed)) in [(lo, 0.6), (hi, 0.95)].into_iter().enumerate() {
        put(&mut f, id, (x - 0.25 + 0.5 * k as f64, z), EAST);
        drive(&mut f, id, 0.0, false);
        let a = animal(&f, id);
        let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
        f.body_mut(id).reserve = fed * cap;
        set_smell(&mut f, id, smells[k]);
    }
    assert!(crate::pack::packmate(&f, lo, hi), "fixture: the two blends still match");
    let mut flora = Flora::new(FloraConfig::default());
    let mut born = None;
    for _ in 0..600 {
        f.step_with(&w, &mut flora, 1);
        born = f.animals().iter().find(|a| a.mother.is_some_and(|m| m == lo || m == hi)).map(|a| (a.id, a.mother.unwrap()));
        if born.is_some() {
            break;
        }
    }
    let (pup, mother) = born.expect("fixture: a young is born within 600 ticks");
    let k = if mother == lo { 0 } else { 1 };
    assert_eq!(smell(&f, mother), smells[k], "fixture: the awake mother's odour is as set");
    assert_eq!(smell(&f, pup), smell(&f, mother), "the newborn carries its mother's whole odour");
}

// ------------------------------------------------------------------ 1, 4, 9. relations

/// **Rules 1, 4 and 9 ("kin are known for life"): a packmate is odour alone; kin is a neighbour
/// for life.** Hound `p` of key A and, each alone with it, an other:
/// - unrelated, never met, key A: a packmate;
/// - unrelated, key B, `p` and it remembering each other as mates at full strength: a neighbour,
///   never a packmate (memory makes none);
/// - unrelated, key A, remembered as a rival it lost to: still a packmate (memory unmakes none);
/// - a full sibling (r 0.5), key B, no slot either way: a neighbour; so after 10 million ticks
///   (centuries of world days, past any slot's fading);
/// - unrelated, key B, never met: a stranger.
#[test]
fn bonds_indep6_packmate_is_odour_alone_and_kin_is_a_neighbour_for_life() {
    let w = plain40(606);
    let c = sense_config();
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    f.tick = 1000;
    let p = sense_hound(&mut f, &w, (10.0, 2.0), EAST, KA, false);
    let same = sense_hound(&mut f, &w, (30.0, 2.0), WEST, KA, false);
    let mate = sense_hound(&mut f, &w, (30.0, 2.0), WEST, KB, false);
    let rival = sense_hound(&mut f, &w, (30.0, 2.0), WEST, KA, false);
    let sib = sense_hound(&mut f, &w, (30.0, 2.0), WEST, KB, false);
    let stranger = sense_hound(&mut f, &w, (30.0, 2.0), WEST, KB, false);
    remember(&mut f, p, mate, BondKind::Mate, 1.0);
    remember(&mut f, mate, p, BondKind::Mate, 1.0);
    remember(&mut f, p, rival, BondKind::Rival { won: false }, 1.0);
    remember(&mut f, rival, p, BondKind::Rival { won: true }, 1.0);
    set_kin(&mut f, p, siblings_kin(900));
    set_kin(&mut f, sib, siblings_kin(900));
    assert_eq!(relatedness(p, &kin(&f, p), sib, &kin(&f, sib)), 0.5, "fixture: full siblings");
    for o in [same, mate, rival, stranger] {
        assert_eq!(relatedness(p, &kin(&f, p), o, &kin(&f, o)), 0.0, "fixture: {o} is unrelated");
    }
    assert!(!has_slot(&f, p, same) && !has_slot(&f, p, sib) && !has_slot(&f, p, stranger), "fixture: never met");

    assert_eq!(relation(&f, p, same), Relation::Packmate, "one odour, never met: a packmate");
    assert!(crate::pack::packmate(&f, same, p), "and from its side");
    assert_eq!(relation(&f, p, mate), Relation::Neighbour, "a remembered mate of another odour: a neighbour");
    assert!(!crate::pack::packmate(&f, mate, p), "and not a packmate from its side");
    assert_eq!(relation(&f, p, rival), Relation::Packmate, "a rival of one odour: still a packmate");
    assert_eq!(relation(&f, p, sib), Relation::Neighbour, "a sibling of another odour: a known neighbour");
    assert_eq!(relation(&f, sib, p), Relation::Neighbour, "and from its side");
    assert_eq!(relation(&f, p, stranger), Relation::Stranger, "unrelated, another odour, never met: a stranger");

    f.tick += 10_000_000;
    assert!(!has_slot(&f, p, mate), "fixture: the mate's slot has faded");
    assert_eq!(relation(&f, p, sib), Relation::Neighbour, "kin are known for life");
    assert_eq!(relation(&f, p, mate), Relation::Stranger, "a faded memory of another odour leaves a stranger");
    assert_eq!(relation(&f, p, same), Relation::Packmate, "odour alone, for life");
}

/// The meeting knobs (as the meeting pass sets them): meetings from 3 m; a 2 s display; each
/// grown hound weighs 1 and a side yields under 0.5 of the other; no den, young or age counts.
fn meeting_config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    let mut so = c.founders[VH.index()].social.expect("the Veilhound has a social table");
    let t = &mut pk.tactics;
    t.meet_m = 3.0;
    t.display_s = 2.0;
    t.chase_max_m = 3.0;
    t.yield_ratio = 0.5;
    t.resolve_den = 1.0;
    t.resolve_young = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    t.resolve_wound_half = 0.5;
    t.rival_factor = 0.5;
    pk.den_radius_m = 1.0;
    pk.close_in_m = 2.5;
    so.odour_match = MATCH;
    so.kin_known_r = 0.25;
    c.founders[VH.index()].pack = Some(pk);
    c.founders[VH.index()].social = Some(so);
    c
}

/// **Rule 4: a relative is met by odour, not by kin.** Two full siblings (r 0.5), no slot either
/// way, no den, 1.5 m apart facing each other on their own heuristics, 20 s:
/// - one odour (the one that lived alone kept the family's smell): a packmate on sight: no
///   meeting is ever named or counted, no strike;
/// - two odours (one slept into another pack): a known neighbour, and the full ladder runs:
///   each one's meeting opens with a display, and with neither yielding (1 against 1, yield
///   under 0.5) it goes on to a fight (Wrysk 2026-12-05: "follow the wolves ... fights
///   included").
#[test]
fn bonds_indep6_a_relative_is_met_by_its_odour_not_by_kinship() {
    for one_odour in [true, false] {
        let w = clock_off(607);
        let mut f = Fauna::new(meeting_config());
        f.set_births_enabled(false);
        let lane_z = 1.625;
        let a = introduce(&mut f, &w, VH, FULL);
        let b = introduce(&mut f, &w, VH, FULL);
        for (id, x, h) in [(a, 5.125, EAST), (b, 6.625, WEST)] {
            own_heuristic(&mut f, id);
            put(&mut f, id, (x, lane_z), h);
            set_kin(&mut f, id, siblings_kin(901));
        }
        set_smell(&mut f, a, Odour::of_key(KA));
        set_smell(&mut f, b, Odour::of_key(if one_odour { KA } else { KB }));
        let want = if one_odour { Relation::Packmate } else { Relation::Neighbour };
        assert_eq!(relation(&f, a, b), want, "fixture: one odour {one_odour}");
        assert!(!has_slot(&f, a, b) && !has_slot(&f, b, a), "fixture: no slot either way");
        let mut flora = Flora::new(FloraConfig::default());
        let mut first = [None; 2];
        for _ in 0..ticks(20.0) {
            f.step_with(&w, &mut flora, 1);
            for (j, (me, other)) in [(a, b), (b, a)].into_iter().enumerate() {
                let m = meet(&f, me);
                if one_odour {
                    assert_ne!(m.rival, Some(other), "tick {}: {me} meets a sibling of its own odour", f.tick());
                } else if m.rival == Some(other) && m.phase != MeetPhase::None && first[j].is_none() {
                    first[j] = Some(m.phase);
                }
            }
        }
        let strikes = f.ledger.strikes_by_founder[VH.index()];
        if one_odour {
            assert_eq!((f.ledger.meetings, strikes), (0, 0), "one odour: no meeting, no strike");
        } else {
            assert_eq!(first, [Some(MeetPhase::Display); 2], "two odours: each one's meeting opens with a display");
            assert!(f.ledger.meeting_fights > 0 && strikes > 0, "two odours: the ladder runs on to a fight ({} fights, {strikes} strikes)", f.ledger.meeting_fights);
        }
    }
}

// ------------------------------------------------------------------ 6, 11. pups and lean parents

const DEN: Site = Site { x: 32, y: SURFACE_Y, z: 8 };
const OTHER_DEN: Site = Site { x: 112, y: SURFACE_Y, z: 8 };
const DEN_R: f64 = 1.0;
const INDEPENDENCE_S: f64 = 1000.0;
const TRAVEL_AGE_S: f64 = 0.6 * INDEPENDENCE_S;
const LOST_S: f64 = 1.0;
const YOUNG_FRACTION: f64 = 0.8;
const KILL_DX: f64 = 5.0;
const LEAN: f64 = 0.4;
const WARN_M: f64 = 3.0;

/// The kill-scene knobs: sight 12 m all round, a percept lost after 1 s; den radius 1 m, pups
/// travel from half of independence (1000 s) and go to kills within 8 m; a stranger keeps a pup
/// home for 300 s; meetings from 3 m; young-looking under 0.8 of the adult length; a parent is
/// lean under 0.4 of its reserve and warns a grown young within 3 m, who keeps off 60 s.
fn scene_config() -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.hunt.carcass_scan_m = 6.0;
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Always;
    phys.intent.subject_lost_s = LOST_S;
    let s = &mut phys.senses;
    s.sight_m = 12.0;
    s.sight_night_m = 12.0;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    let so = phys.social.as_mut().expect("social");
    so.odour_match = MATCH;
    so.kin_known_r = 0.25;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = DEN_R;
    pk.rest_radius_m = 0.5 * DEN_R;
    pk.pup_feast_m = 2.0;
    pk.pup_kill_m = 8.0;
    pk.pup_travel_age_fraction = 0.5;
    pk.independence_age_s = INDEPENDENCE_S;
    pk.pup_flee_hold_s = 300.0;
    pk.close_in_m = 2.5;
    let t = &mut pk.tactics;
    t.heed_howl = true;
    t.howl_keep_s = 60.0;
    t.follow_m = 0.5;
    t.meet_m = 3.0;
    t.young_length_fraction = YOUNG_FRACTION;
    t.lean_reserve = LEAN;
    t.lean_warn_m = WARN_M;
    t.lean_warn_hold_s = 60.0;
    c
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
    /// Bodies whose wound must stay 0 on every tick.
    unhurt: Vec<u64>,
}

impl Scene {
    fn new() -> Scene {
        let mut f = Fauna::new(scene_config());
        f.set_births_enabled(false);
        Scene { w: plain40(611), f, flora: Flora::new(FloraConfig::default()), unhurt: Vec::new() }
    }

    fn step(&mut self) {
        self.f.step_with(&self.w, &mut self.flora, 1);
        for &id in &self.unhurt {
            let wd = wound(&self.f, id);
            assert!(wd == 0.0, "tick {}: body {id} is struck (wound {wd})", self.f.tick());
        }
    }

    fn from(&self, id: u64, (x, z): (f64, f64)) -> f64 {
        let a = animal(&self.f, id);
        let (dx, dz) = self.w.config().wrap_m().delta((x, z), (a.pose.x, a.pose.z));
        dx.hypot(dz)
    }
}

fn centre(s: Site) -> (f64, f64) {
    crate::pack::centre(s, VOXEL_M)
}

fn kill_site() -> Site {
    Site { x: ((centre(DEN).0 + KILL_DX) / VOXEL_M).floor() as u32, y: SURFACE_Y, z: DEN.z }
}

fn cap(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
}

/// Hungry: an empty stomach, the eating latch on, the reserve at `reserve` of its cap.
fn hungry(f: &mut Fauna, id: u64, reserve: f64) {
    let c = cap(f, id);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.eating = true;
    m.reserve = reserve * c;
}

/// Sated: a full stomach, the latch off, a full reserve.
fn fed(f: &mut Fauna, id: u64) {
    let c = cap(f, id);
    let k = f.config.founder(VH).gut.capacity(animal(f, id).body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    m.eating = false;
    m.reserve = c;
}

fn stomach(f: &Fauna, id: u64) -> f64 {
    animal(f, id).stomach.organic()
}

fn length_fraction(f: &Fauna, id: u64) -> f64 {
    let phys = f.config.founder(VH);
    phys.body_at(animal(f, id).body).length_m / phys.adult_length_m
}

/// A group of `n` founded at `den`, each on its own heuristic, grown and not young-looking.
fn group_at(s: &mut Scene, den: Site, n: usize) -> Vec<u64> {
    let ids = s.f.found_group(&s.w, den, VH, FULL, EAST, n);
    assert_eq!(ids.len(), n, "fixture: the group");
    for &id in &ids {
        own_heuristic(&mut s.f, id);
        assert!(crate::pack::grown_hound(&s.f.config, &animal(&s.f, id)), "fixture: grown");
        assert!(length_fraction(&s.f, id) >= YOUNG_FRACTION, "fixture: a grown hound does not look young");
    }
    ids
}

/// A dependent pup of `mother` at `site` (its den hers), old enough to travel, hungry.
fn pup_of(s: &mut Scene, site: Site, mother: u64) -> u64 {
    assert!(
        s.f.apply(&s.w, Command::IntroduceFounderOnFace { site, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
        "fixture: the pup"
    );
    let id = s.f.animals().last().expect("just introduced").id;
    make_dependent(&mut s.f, id, mother);
    own_heuristic(&mut s.f, id);
    s.f.body_mut(id).age_ticks = (TRAVEL_AGE_S / DT).round() as u64;
    put(&mut s.f, id, centre(site), EAST);
    hungry(&mut s.f, id, 0.5);
    assert!(crate::social::dependent(&s.f.config, &animal(&s.f, id)), "fixture: a dependent pup");
    assert!(length_fraction(&s.f, id) < YOUNG_FRACTION, "fixture: the pup looks young");
    id
}

/// What a watch saw of a pup at the kill.
#[derive(Debug, Default)]
struct PupSeen {
    far_from_kill_m: f64,
    home: bool,
    ate_in_last_s: bool,
    alarm_tick: u64,
}

/// **Rule 6: a pup never alarms at an unmet grown hound of its own odour; it flees one of
/// another odour.** The pup's mother feeds at a kill 5 m from the den (held hungry, reserve full,
/// so she stays); her travelling pup eats beside her, held hungry so it never sates. A grown
/// hound founded alone at another den (unrelated, no slot either way: never met) is held still
/// 4 m beyond the kill (in the pup's sight, outside the meeting range of the mother). Watched
/// 15 s:
/// - the newcomer given the pup's own odour: the pup stays within 1.5 m of the kill, is still
///   eating in the last second, and no alarm is ever written;
/// - the same newcomer with its own odour: the pup leaves the kill and reaches its den.
#[test]
fn bonds_indep6_a_pup_never_flees_an_unmet_hound_of_its_own_odour() {
    let run = |own_odour: bool| -> PupSeen {
        let mut s = Scene::new();
        let b = group_at(&mut s, DEN, 1)[0];
        let p = pup_of(&mut s, DEN, b);
        s.unhurt.push(p);
        let k = centre(kill_site());
        put(&mut s.f, b, (k.0 - 0.9, k.1), EAST);
        hungry(&mut s.f, b, 1.0);
        s.f.lay_remains(kill_site(), PREY, 3.0, 0.0, VOXEL_M).expect("a dead body is laid");
        let nc = group_at(&mut s, OTHER_DEN, 1)[0];
        drive(&mut s.f, nc, 0.0, false);
        fed(&mut s.f, nc);
        if own_odour {
            let o = smell(&s.f, p);
            set_smell(&mut s.f, nc, o);
        }
        assert_eq!(crate::pack::packmate(&s.f, p, nc), own_odour, "fixture: the newcomer's odour");
        assert!(!has_slot(&s.f, p, nc) && !has_slot(&s.f, nc, p), "fixture: never met");
        assert_eq!(relatedness(p, &kin(&s.f, p), nc, &kin(&s.f, nc)), 0.0, "fixture: unrelated");
        put(&mut s.f, p, (k.0 - 0.6, k.1 + 0.4), EAST);
        put(&mut s.f, nc, (k.0 + 4.0, k.1), WEST);
        let mut seen = PupSeen::default();
        let n = ticks(15.0);
        for t in 0..n {
            hungry(&mut s.f, p, 0.5);
            s.step();
            hungry(&mut s.f, b, 1.0);
            seen.far_from_kill_m = seen.far_from_kill_m.max(s.from(p, k));
            seen.home |= s.from(p, centre(DEN)) <= DEN_R;
            seen.ate_in_last_s |= t >= n - ticks(1.0) && stomach(&s.f, p) > 0.0;
            seen.alarm_tick = seen.alarm_tick.max(s.f.side().hounds.get(&p).map_or(0, |h| h.stranger_tick));
        }
        seen
    };
    let same = run(true);
    assert!(same.far_from_kill_m < 1.5, "own odour, never met: the pup stays at the kill ({same:?})");
    assert!(same.ate_in_last_s, "own odour, never met: the pup keeps eating ({same:?})");
    assert_eq!(same.alarm_tick, 0, "own odour, never met: no alarm ({same:?})");
    let other = run(false);
    assert!(other.home, "another odour: the pup runs home from the kill ({other:?})");
}

/// What a lean-parent watch saw.
#[derive(Debug, Default)]
struct LeanSeen {
    end_gap_m: f64,
    young_ate_late: bool,
    pup_far_m: f64,
    pup_ate_late: bool,
    any_meeting: bool,
    packmates_at_end: bool,
}

/// One lean-parent watch: a founded group of three (a pair and their grown young `y`); parent
/// `m` at a kill 5 m from the den, held hungry with its reserve at `reserve` of its cap; the
/// other parent 20 m off, held still. With `pup`, a travelling pup of `m`'s eats beside it and
/// `y` is held still 20 m off; without, `y` (hungry, reserve 0.3) starts 2.5 m from `m` across
/// the kill. Every hound's wound is checked every tick; 15 s.
fn lean_run(reserve: f64, pup: bool) -> LeanSeen {
    let mut s = Scene::new();
    let g = group_at(&mut s, DEN, 3);
    let (m, other, y) = (g[0], g[1], g[2]);
    assert!(kin(&s.f, y).parents.contains(&m), "fixture: y is m's young by the pedigree");
    assert!(!crate::social::dependent(&s.f.config, &animal(&s.f, y)), "fixture: y is grown");
    let p = pup.then(|| pup_of(&mut s, DEN, m));
    let far = centre(OTHER_DEN);
    drive(&mut s.f, other, 0.0, false);
    fed(&mut s.f, other);
    put(&mut s.f, other, far, WEST);
    let k = centre(kill_site());
    s.f.lay_remains(kill_site(), PREY, 3.0, 0.0, VOXEL_M).expect("a dead body is laid");
    put(&mut s.f, m, (k.0 - 0.9, k.1), EAST);
    hungry(&mut s.f, m, reserve);
    if let Some(p) = p {
        put(&mut s.f, p, (k.0 - 0.6, k.1 + 0.4), EAST);
        drive(&mut s.f, y, 0.0, false);
        fed(&mut s.f, y);
        put(&mut s.f, y, (far.0, far.1 + 1.5), WEST);
    } else {
        put(&mut s.f, y, (k.0 + 1.6, k.1), WEST);
        hungry(&mut s.f, y, 0.3);
    }
    s.unhurt = [m, y].into_iter().chain(p).collect();
    let mut seen = LeanSeen::default();
    let n = ticks(15.0);
    for t in 0..n {
        let late = t >= n - ticks(5.0);
        if p.is_none() {
            let r = animal(&s.f, y).reserve / cap(&s.f, y);
            hungry(&mut s.f, y, r.min(0.3));
        }
        if let Some(p) = p {
            hungry(&mut s.f, p, 0.5);
        }
        s.step();
        hungry(&mut s.f, m, reserve);
        for id in [m, y] {
            seen.any_meeting |= meet(&s.f, id).phase != MeetPhase::None;
        }
        if let Some(p) = p {
            seen.pup_far_m = seen.pup_far_m.max(s.from(p, k));
            seen.pup_ate_late |= t >= n - ticks(1.0) && stomach(&s.f, p) > 0.0;
        } else {
            seen.young_ate_late |= late && stomach(&s.f, y) > 0.0;
        }
    }
    seen.any_meeting |= s.f.ledger.meetings > 0;
    seen.end_gap_m = gap(&s.w, &s.f, m, y);
    seen.packmates_at_end = crate::pack::packmate(&s.f, m, y) && crate::pack::packmate(&s.f, y, m);
    seen
}

/// **Rule 11: a lean parent at a kill warns its own grown young off by display, never a strike;
/// a fed parent does not; a dependent pup is never warned off.** [`lean_run`], hand-set against
/// `lean_reserve` 0.4 and `lean_warn_m` 3 m:
/// - parent at 0.25 of its reserve (lean): the young is never struck, no meeting starts on
///   either side, it eats nothing in the last 5 s and ends farther than 3 m from the parent; the
///   two are still packmates;
/// - parent at a full reserve (not lean), the same scene: the young eats at the kill in the last
///   5 s and ends within 3 m of the parent (the control: it wanted the kill);
/// - lean parent, its dependent pup at the kill: the pup stays within 1.5 m of the kill and is
///   eating in the last second.
#[test]
fn bonds_indep6_a_lean_parent_warns_its_grown_young_off_a_kill_without_a_strike() {
    let lean = lean_run(0.25, false);
    assert!(!lean.any_meeting, "lean: no meeting starts ({lean:?})");
    assert!(!lean.young_ate_late && lean.end_gap_m > WARN_M, "lean: the young keeps clear of the kill ({lean:?})");
    assert!(lean.packmates_at_end, "lean: the two stay packmates ({lean:?})");
    let fed = lean_run(1.0, false);
    assert!(fed.young_ate_late && fed.end_gap_m < WARN_M, "a fed parent: the young eats at the kill ({fed:?})");
    let pup = lean_run(0.25, true);
    assert!(pup.pup_far_m < 1.5 && pup.pup_ate_late, "lean: the dependent pup is not warned off ({pup:?})");
    assert!(!pup.any_meeting, "lean with a pup: no meeting ({pup:?})");
}

// ------------------------------------------------------------------ 7. howls

/// **Rule 7: a howl is classed by the caller's odour, whatever the hearer remembers.** A
/// founded hound hears a regroup howl from a hound 2 m off:
/// - of its own odour, never met: a packmate's (its group's);
/// - of another odour that it and the caller remember as mates at full strength: a
///   neighbour's, not its group's;
/// - of another odour, unrelated, never met: a stranger's.
#[test]
fn bonds_indep6_a_howl_is_classed_by_the_callers_odour_not_by_memory() {
    let howl = crate::calls::kinds_of(VH).iter().position(|k| *k == "regroup_howl").expect("the Veilhound howls");
    let mut c = sense_config();
    let calls = &mut c.founders[VH.index()].calls;
    calls.range_m = 10.0;
    calls.keep_s = 30.0;
    let w = plain40(608);
    // (the howl's relation as heard, whether it is heeded as the hearer's group's).
    let run = |case: &str| -> (u8, bool) {
        let mut f = Fauna::new(c.clone());
        f.set_births_enabled(false);
        let h = f.found_group(&w, DEN, VH, FULL, EAST, 1)[0];
        let o = introduce(&mut f, &w, VH, FULL);
        let (x, z) = centre(DEN);
        put(&mut f, h, (x, z), EAST);
        put(&mut f, o, (x + 2.0, z), WEST);
        f.tick = 100;
        match case {
            "own odour" => {
                let s = smell(&f, h);
                set_smell(&mut f, o, s);
            }
            "remembered mate" => {
                remember(&mut f, h, o, BondKind::Mate, 1.0);
                remember(&mut f, o, h, BondKind::Mate, 1.0);
            }
            _ => {}
        }
        assert_eq!(crate::pack::packmate(&f, h, o), case == "own odour", "fixture: {case}");
        assert_eq!(has_slot(&f, h, o), case == "remembered mate", "fixture: {case}");
        let view = w.view();
        let i = f.animals().iter().position(|a| a.id == o).expect("the caller");
        assert!(f.lane(|cx| crate::calls::emit(cx, i, howl)), "fixture: {case}: the caller howls");
        f.lane(|cx| crate::calls::hear(cx, &view));
        crate::calls::heard(&f, h)
            .iter()
            .find(|r| usize::from(r.kind) == howl)
            .map(|r| (r.relation, crate::calls::from_own(r)))
            .expect("fixture: the howl is heard")
    };
    assert_eq!(run("own odour"), (crate::calls::PACKMATE, true), "own odour, never met: its group's howl");
    assert_eq!(run("remembered mate"), (crate::calls::NEIGHBOUR, false), "another odour, remembered as a mate: a neighbour's");
    assert_eq!(run("stranger"), (crate::calls::STRANGER, false), "another odour, never met: a stranger's");
}

// ------------------------------------------------------------------ 8. marks

/// **Rule 8: a mark carries its maker's whole odour and is read by the overlap rule; a
/// packmate's refresh replaces it.** One cell, `odour_match` 0.6:
/// - a mark of A 0.55 + B 0.45 is FOREIGN to a reader of A alone (overlap 0.55), though A is its
///   heaviest key, and OWN to a reader of B 0.55 + A 0.45 (overlap 0.9), though its heaviest key
///   is B: no single key decides;
/// - that second reader re-marking (its pack's mark, a packmate's) leaves one mark in the cell,
///   now carrying the refresher's odour and tick;
/// - a hound of C marking there adds a second mark, foreign to both readers and own to C.
#[test]
fn bonds_indep6_a_mark_is_read_by_the_overlap_of_its_whole_odour_and_refreshed_in_place() {
    let f = Fauna::new(sense_config());
    let r = rules(&f);
    let cell = MarkCell(7);
    let maker = Odour::from_weights([(KA, 0.55), (KB, 0.45)]);
    let a_only = Odour::of_key(KA);
    let b_heavy = Odour::from_weights([(KB, 0.55), (KA, 0.45)]);
    let c_only = Odour::of_key(KC);
    let mut field = MarkField::default();
    field.lay(&r, cell, &maker, 0);
    let g = field.classify(&r, cell, 1, Some(&a_only));
    assert!(g.is_foreign() && !g.is_own(), "A alone against A 0.55 + B 0.45: foreign ({g:?})");
    let g = field.classify(&r, cell, 1, Some(&b_heavy));
    assert!(g.is_own(), "B 0.55 + A 0.45 against A 0.55 + B 0.45: own ({g:?})");

    field.lay(&r, cell, &b_heavy, 10);
    let marks: Vec<_> = field.read(&r, cell, 11).map(|(m, _)| m).collect();
    assert_eq!(marks.len(), 1, "a packmate's refresh replaces the mark: {marks:?}");
    assert_eq!((marks[0].odour, marks[0].laid), (b_heavy, 10), "the refreshed mark carries the refresher's odour and tick");

    field.lay(&r, cell, &c_only, 12);
    assert_eq!(field.read(&r, cell, 13).count(), 2, "another pack's mark is added beside it");
    let g = field.classify(&r, cell, 13, Some(&c_only));
    assert!(g.is_own(), "C reads its own mark ({g:?})");
    let g = field.classify(&r, cell, 13, Some(&a_only));
    assert!(g.is_foreign(), "A alone matches neither mark ({g:?})");
}

fn cell_of(f: &Fauna, w: &World, id: u64) -> MarkCell {
    let a = animal(f, id);
    let r = rules(f);
    MarkCell::at(a.pose.x, a.pose.z, f64::from(w.config().width) * VOXEL_M, r.social.mark_cell_m)
}

fn ground(f: &Fauna, id: u64) -> crate::marks::Ground {
    f.side().percepts.get(&id).map(|p| p.ground).unwrap_or_default()
}

/// **Rule 8: only a hound with a living mate marks; an unmated packmate reads its pack's marks as
/// its own, also after the makers are dead, and another pack's as foreign.** A founded group of
/// three at its den (the pair and a grown helper, one odour), all awake and held still, the sense
/// pass alone:
/// - the pair on one 1 m cell, the helper on another, two passes: the pair's cell holds the
///   pack's mark, the helper's cell none;
/// - the helper moved onto the pair's cell: its own ground; onto a cell marked by a hound of
///   another odour: foreign ground;
/// - both of the pair dead of age (one whole step), the helper back on their cell: still its own
///   ground, and the mark is the one the pair laid (the unmated helper does not refresh it).
#[test]
fn bonds_indep6_only_a_mated_hound_marks_and_its_unmated_packmate_reads_the_mark_after_its_death() {
    let w = plain40(609);
    let mut f = Fauna::new(sense_config());
    f.set_births_enabled(false);
    let g = f.found_group(&w, DEN, VH, FULL, EAST, 3);
    assert_eq!(g.len(), 3, "fixture: the group");
    let (m1, m2, helper) = (g[0], g[1], g[2]);
    assert!(crate::bonded::living_mate(&f, m1) == Some(m2), "fixture: the first two are mates");
    assert!(crate::bonded::living_mate(&f, helper).is_none(), "fixture: the helper is unmated");
    for &id in &g {
        drive(&mut f, id, 0.0, false);
        let mut a = f.body_mut(id);
        a.state = crate::State::Walking;
        a.emergency = false;
    }
    put(&mut f, m1, (8.3, 2.3), EAST);
    put(&mut f, m2, (8.7, 2.7), WEST);
    put(&mut f, helper, (14.5, 2.5), EAST);
    let foreign_site = Site { x: (20.5 / VOXEL_M) as u32, y: SURFACE_Y, z: (2.5 / VOXEL_M) as u32 };
    mark(&mut f, &w.view(), foreign_site, ABSENT);
    f.tick = 50;
    passes(&mut f, &w, 2);
    let r = rules(&f);
    let pack = smell(&f, m1);
    assert_eq!(smell(&f, helper), pack, "fixture: one odour");
    let (pair_cell, helper_cell) = (cell_of(&f, &w, m1), cell_of(&f, &w, helper));
    assert_eq!(cell_of(&f, &w, m2), pair_cell, "fixture: the pair share a cell");
    let laid = f.marks.laid_by(&r, pair_cell, &pack).expect("the mated pair marks its cell");
    assert_eq!(f.marks.read(&r, helper_cell, f.tick()).count(), 0, "the unmated helper lays no mark");

    put(&mut f, helper, (8.5, 2.1), EAST);
    passes(&mut f, &w, 1);
    assert!(ground(&f, helper).is_own(), "the helper reads the pair's mark as its own: {:?}", ground(&f, helper));
    put(&mut f, helper, (20.5, 2.5), EAST);
    passes(&mut f, &w, 1);
    assert!(ground(&f, helper).is_foreign(), "another odour's mark is foreign to it: {:?}", ground(&f, helper));

    for id in [m1, m2] {
        let age = animal(&f, id).age_ticks;
        f.body_mut(id).lifespan_ticks = age.max(1);
    }
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..5 {
        f.step_with(&w, &mut flora, 1);
        if f.view().animal(m1).is_none() && f.view().animal(m2).is_none() {
            break;
        }
    }
    assert!(f.view().animal(m1).is_none() && f.view().animal(m2).is_none(), "fixture: the pair died of age");
    put(&mut f, helper, (8.5, 2.1), EAST);
    {
        let mut a = f.body_mut(helper);
        a.state = crate::State::Walking;
    }
    passes(&mut f, &w, 1);
    assert!(ground(&f, helper).is_own(), "the dead pair's mark is still its pack's ground: {:?}", ground(&f, helper));
    assert_eq!(f.marks.laid_by(&r, pair_cell, &pack), Some(laid), "the mark is still the one the pair laid");
}

// ------------------------------------------------------------------ 9. mate choice

/// **Rule 9: kin at 0.5 never pair; a 0.25 relative pairs only after `kin_patience_days`;
/// unrelated pair at once.** Two founded grown hounds, each the other's only candidate (a
/// companion at full strength both ways), `pair_level` 0.5, a mate weighed every tick, the
/// patience 1 world day; one round of mate choice through the pairing upkeep:
/// - full siblings, both unpaired 100 patience spans: no pair;
/// - parent and young, the same: no pair;
/// - half siblings at half a patience span: no pair; at two: a pair;
/// - unrelated at half a patience span: a pair.
#[test]
fn bonds_indep6_close_kin_never_pair_lesser_kin_wait_and_unrelated_pair_at_once() {
    let w = plain40(610);
    let mut c = sense_config();
    let day_s = c.life.ecological_day_s;
    let so = c.founders[VH.index()].social.as_mut().expect("social");
    so.pair_level = 0.5;
    so.pair_check_s = DT;
    so.kin_close_r = 0.25;
    so.kin_bar_r = 0.5;
    so.kin_patience_days = 1.0;
    let patience_ticks = day_s / DT;
    // (relatedness, the pair formed).
    let run = |case: &str, spans: f64| -> (f64, bool) {
        let mut f = Fauna::new(c.clone());
        f.set_births_enabled(false);
        f.tick = 1000;
        let a = introduce(&mut f, &w, VH, FULL);
        let b = introduce(&mut f, &w, VH, FULL);
        put(&mut f, a, (10.0, 2.0), EAST);
        put(&mut f, b, (11.0, 2.0), WEST);
        let s = |k: u64| synthetic(902, k);
        let (ka, kb) = match case {
            "full siblings" => (siblings_kin(903), siblings_kin(903)),
            "parent and young" => {
                let ka = Kin::founder(a);
                (ka, Kin { parents: [a, s(0)], grandparents: [ka.parents[0], ka.parents[1], s(1), s(2)] })
            }
            "half siblings" => (
                Kin { parents: [s(0), s(1)], grandparents: [s(2), s(3), s(4), s(5)] },
                Kin { parents: [s(0), s(6)], grandparents: [s(2), s(3), s(7), s(8)] },
            ),
            _ => (Kin::founder(a), Kin::founder(b)),
        };
        set_kin(&mut f, a, ka);
        set_kin(&mut f, b, kb);
        for id in [a, b] {
            f.body_mut(id).age_ticks = (spans * patience_ticks).round() as u64;
        }
        remember(&mut f, a, b, BondKind::Companion, 1.0);
        remember(&mut f, b, a, BondKind::Companion, 1.0);
        assert!(crate::bonded::living_mate(&f, a).is_none(), "fixture: unpaired");
        f.lane(|cx| crate::bonded::pair_up(cx));
        let paired = crate::bonded::living_mate(&f, a) == Some(b) && crate::bonded::living_mate(&f, b) == Some(a);
        (relatedness(a, &ka, b, &kb), paired)
    };
    let (r, paired) = run("full siblings", 100.0);
    assert_eq!(r, 0.5, "fixture: full siblings");
    assert!(!paired, "full siblings never pair, however long the wait");
    let (r, paired) = run("parent and young", 100.0);
    assert_eq!(r, 0.5, "fixture: parent and young");
    assert!(!paired, "parent and young never pair, however long the wait");
    let (r, paired) = run("half siblings", 0.5);
    assert_eq!(r, 0.25, "fixture: half siblings");
    assert!(!paired, "half siblings do not pair before the patience");
    let (_, paired) = run("half siblings", 2.0);
    assert!(paired, "half siblings pair after the patience");
    let (r, paired) = run("unrelated", 0.5);
    assert_eq!(r, 0.0, "fixture: unrelated");
    assert!(paired, "unrelated hounds pair at once");
}

// ------------------------------------------------------------------ 10. the read-out

/// **Rule 10: the read-out groups by odour; pairs come from mutual mate memory; a tie into
/// another pack does not move a hound.** Seven grown hounds, no step:
/// - `a`, `b` of key X, each the other's mate; `c` of X with no slot at all; `g` of X holding a
///   mate slot for `c` that `c` does not return;
/// - `e`, `f2` of key Y, each the other's mate; `d` of Y, tied to `a` and `b` as a companion at
///   full strength both ways and to no one of Y.
///
/// Two packs: {a, b, c, g} and {d, e, f2}; two pairs (g and c are none); no loners.
#[test]
fn bonds_indep6_the_read_out_groups_by_odour_and_pairs_by_mutual_mate_memory() {
    let w = plain40(612);
    let mut f = Fauna::new(sense_config());
    f.set_births_enabled(false);
    f.tick = 1000;
    let ids: Vec<u64> = (0..7).map(|_| introduce(&mut f, &w, VH, FULL)).collect();
    let [a, b, c, g, d, e, f2] = ids[..] else { unreachable!() };
    for id in [a, b, c, g] {
        set_smell(&mut f, id, Odour::of_key(KA));
    }
    for id in [d, e, f2] {
        set_smell(&mut f, id, Odour::of_key(KB));
    }
    for (x, y) in [(a, b), (e, f2)] {
        remember(&mut f, x, y, BondKind::Mate, 1.0);
        remember(&mut f, y, x, BondKind::Mate, 1.0);
    }
    remember(&mut f, g, c, BondKind::Mate, 1.0);
    for x in [a, b] {
        remember(&mut f, d, x, BondKind::Companion, 1.0);
        remember(&mut f, x, d, BondKind::Companion, 1.0);
    }
    let ro = crate::social::groups(&f);
    let x = ro.group_of(a).expect("a is in a pack");
    let y = ro.group_of(e).expect("e is in a pack");
    assert_ne!(x, y, "two packs ({ro:?})");
    for id in [b, c, g] {
        assert_eq!(ro.group_of(id), Some(x), "{id} is in X's pack ({ro:?})");
    }
    for id in [d, f2] {
        assert_eq!(ro.group_of(id), Some(y), "{id} is in Y's pack, its odour's, whatever its ties ({ro:?})");
    }
    assert_eq!(ro.groups.len(), 2, "two packs ({ro:?})");
    assert_eq!(ro.pairs(), 2, "two mutual pairs; a one-sided mate slot is none ({ro:?})");
    assert!(ro.loners.is_empty(), "no loners ({ro:?})");
}

// ------------------------------------------------------------------ 12. save and load

/// **Rule 12: a save and load keeps every hound's odour and every mark's odour exactly; the
/// schema is 102.** A founded pair and a lone arrival; the pair given blended odours of three
/// keys at thirds (weights no decimal writes short) and of two keys; marks of those odours and of
/// the arrival's in two cells (one cell holding two packs' marks). Through the layer's own save
/// and load: each odour equal, keys and weights; the mark field equal.
#[test]
fn bonds_indep6_save_and_load_keep_every_odour_and_mark_exactly() {
    // BELLWING-LIFE bumped the schema to 103; the odours have been saved since 102.
    assert!(crate::snapshot::SCHEMA >= 102, "the odour save's schema");
    let w = plain40(613);
    let mut f = Fauna::new(sense_config());
    f.set_births_enabled(false);
    f.tick = 500;
    let g = f.found_group(&w, DEN, VH, FULL, EAST, 2);
    let lone = introduce(&mut f, &w, VH, FULL);
    let thirds = Odour::from_weights([(KA, 1.0), (KB, 1.0), (KC, 1.0)]);
    let pair = Odour::from_weights([(KA, 0.62), (KB, 0.38)]);
    set_smell(&mut f, g[0], thirds);
    set_smell(&mut f, g[1], pair);
    assert_eq!(thirds.entries().count(), 3, "fixture: three keys");
    let r = rules(&f);
    let lone_smell = smell(&f, lone);
    f.marks.lay(&r, MarkCell(3), &thirds, 400);
    f.marks.lay(&r, MarkCell(3), &lone_smell, 450);
    f.marks.lay(&r, MarkCell((9u64 << 32) | 2), &pair, 499);
    assert_eq!(f.marks.read(&r, MarkCell(3), 500).count(), 2, "fixture: two packs' marks in one cell");
    let ids: Vec<u64> = f.animals().iter().map(|a| a.id).collect();
    let before: Vec<Option<Odour>> = ids.iter().map(|&id| f.odour_of(id)).collect();
    let back = Fauna::load(&f.save()).expect("the save loads");
    let after: Vec<Option<Odour>> = ids.iter().map(|&id| back.odour_of(id)).collect();
    assert_eq!(after, before, "every hound's odour round-trips exactly");
    assert!(after.iter().all(Option::is_some), "every hound still carries one");
    assert_eq!(back.marks.len(), 2, "both marked cells come back");
    assert!(back.marks == f.marks, "every mark's odour and tick round-trip exactly");
}
