//! **BONDS-CARRIER, the independent pass** (`/build/scratch/BONDS/brief-carrier-tests.md`;
//! Wrysk 2026-12-04, "packmates should feed the carrier"): a hungry grown packmate carrying a
//! litter at the giver's den takes food from a fed packmate there, after the begging pups, by
//! regurgitation or the reserve fallback, mass conserved and booked.
//!
//! Every expectation is worked by hand from the brief's five statements on knobs each case
//! sets itself (den radius, floors, efficiency, ration, gestation length, the switch); no
//! shipped default is asserted. The provisioning cases call [`crate::pack::provision`] once
//! on a hand-built den; the gestation case runs whole ticks. Every body stands still under a
//! stand-still controller, on the predation fixture's flat plain (12 m round, 3 m deep).

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::bonds::{BondKind, Rules};
use crate::test_social::{make_dependent, set_den, tie};
use crate::{Activity, Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};
use fixture::{animal, animal_mut, clock_off, drive, introduce, place, EAST, SURFACE_Y, VOXEL_M};

const VH: Founder = Founder::Chorister;
/// The den's radius every case sets (metres).
const DEN_R: f64 = 1.0;
/// The reserve fallback's giver floor and the regurgitation floor, as fractions of the cap.
const FLOOR: f64 = 0.3;
const REGURGITATE_FLOOR: f64 = 0.2;

/// The den: the middle of the plain.
fn den() -> Site {
    Site { x: 24, y: SURFACE_Y, z: 6 }
}

fn den_centre() -> (f64, f64) {
    crate::pack::centre(den(), VOXEL_M)
}

/// The Veilhound awake always, ties packmate at 0.5 and slow to fade, the den knobs above,
/// regurgitation and the fallback at the given efficiency, the hungriest first (no scramble),
/// and `feed_carrier` as given. The ration is set per case ([`ration`]).
fn config(feed_carrier: bool, eff: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    pk.den_radius_m = DEN_R;
    pk.provision_reserve_fraction = FLOOR;
    pk.regurgitate_reserve_fraction = REGURGITATE_FLOOR;
    pk.provision_efficiency = eff;
    pk.provision_scramble = false;
    pk.provision_rate_per_s = 1.0;
    pk.tactics.feed_carrier = feed_carrier;
    c.founders[VH.index()].pack = Some(pk);
    let mut so = c.founders[VH.index()].social.expect("the Veilhound has a social table");
    so.familiar_level = 0.25;
    so.group_level = 0.5;
    so.bond_drop = 0.05;
    so.familiar_after_days = 5.0;
    c.founders[VH.index()].social = Some(so);
    c
}

/// A giver's ration per tick of exactly `amount` organic (`provision_rate_per_s × body × DT`).
fn ration(f: &mut Fauna, giver: u64, amount: f64) {
    let rate = amount / (animal(f, giver).body * crate::DT);
    f.config_mut().founders[VH.index()].pack.as_mut().unwrap().provision_rate_per_s = rate;
}

fn cap(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
}

fn stomach_k(f: &Fauna, id: u64) -> f64 {
    f.config.founder(VH).gut.capacity(animal(f, id).body)
}

/// A grown hound at `(x, z)` with an empty stomach and its latch off, standing still.
fn hound_at(f: &mut Fauna, w: &World, x: f64, z: f64) -> u64 {
    let id = introduce(f, w, VH, StartingStores::FULL);
    place(f, id, x, z, EAST);
    drive(f, id, 0.0, false);
    let mut a = animal_mut(f, id);
    a.pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
    a.stomach = crate::Stomach::default();
    a.eating = false;
    a.emergency = false;
    id
}

/// Body `id` carrying a litter of two, no instalment paid yet.
fn carry(f: &mut Fauna, id: u64) {
    animal_mut(f, id).reproduction.escrow = Some(crate::Escrow { young: 2, ..Default::default() });
}

/// Carrion worth `organic` in `id`'s stomach.
fn meal_in(f: &mut Fauna, id: u64, organic: f64) {
    animal_mut(f, id).stomach.pools[Food::Carrion.index()] = Taken { organic, mineral: 0.01 * organic, energy: 2.0 * organic };
}

/// `holder`'s own slot for `peer` at full strength as a companion; nothing on `peer`'s side.
fn one_way(f: &mut Fauna, holder: u64, peer: u64) {
    let r = Rules::of(f.config(), VH).expect("rules");
    let now = f.tick();
    f.lane(|cx| {
        cx.side.bonds.entry(holder).or_default().note(peer, BondKind::Companion, 1.0, now, &r, 0);
    });
}

fn provision_once(f: &mut Fauna, w: &World) {
    f.lane(|cx| crate::pack::provision(cx, &w.view()));
}

/// The two ways a giver feeds: a meal in its stomach (regurgitation), or none and reserve
/// above its floor (the fallback).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Path {
    Regurgitate,
    Reserve,
}

/// The den scene: giver `g` at the den centre, its den set, its reserve at 0.9 of its cap
/// (over both floors); carrier `c` beside it (0.25 m east), a packmate both ways, carrying,
/// stomach empty and latch off, its reserve at 0.05 of its cap. On `Regurgitate` the giver
/// holds a meal of 0.2 of its stomach. The ration is 0.05 of the giver's reserve cap, under
/// the giver's meal, its reserve over the floor, and the carrier's stomach and reserve room.
struct Den {
    w: World,
    f: Fauna,
    g: u64,
    c: u64,
    ration: f64,
}

fn den_scene(path: Path, feed_carrier: bool, eff: f64) -> Den {
    let w = clock_off(71);
    let mut f = Fauna::new(config(feed_carrier, eff));
    f.set_births_enabled(false);
    f.tick = 100;
    let (cx, cz) = den_centre();
    let g = hound_at(&mut f, &w, cx, cz);
    let c = hound_at(&mut f, &w, cx + 0.25, cz);
    set_den(&mut f, g, Some(den()));
    set_den(&mut f, c, Some(den()));
    tie(&mut f, g, c, BondKind::Companion);
    carry(&mut f, c);
    let (cg, cc) = (cap(&f, g), cap(&f, c));
    animal_mut(&mut f, g).reserve = 0.9 * cg;
    animal_mut(&mut f, c).reserve = 0.05 * cc;
    if path == Path::Regurgitate {
        let k = stomach_k(&f, g);
        meal_in(&mut f, g, 0.2 * k);
    }
    let amount = 0.05 * cg;
    assert!(amount < 0.6 * cg && amount < stomach_k(&f, c) && amount < 0.95 * cc * eff.max(1e-9), "fixture: the ration binds");
    if path == Path::Regurgitate {
        assert!(amount < 0.2 * stomach_k(&f, g), "fixture: the ration is under the meal");
    }
    ration(&mut f, g, amount);
    assert!(crate::pack::packmate(&f, g, c), "fixture: the giver holds the carrier as a packmate");
    assert!(crate::pack::hungry(&f.config, &animal(&f, c)), "fixture: an empty stomach is hungry");
    Den { w, f, g, c, ration: amount }
}

/// What a body holds, the three currencies (stomach, reserve, gut, escrow all counted).
fn held(f: &Fauna, id: u64) -> (f64, f64, f64) {
    let a = animal(f, id);
    (a.stored_organic(), a.stored_mineral(), a.stored_energy())
}

fn close(a: f64, b: f64, scale: f64) -> bool {
    (a - b).abs() <= 1e-9 * scale.abs().max(1e-12)
}

// ------------------------------------------------------------------ 1, 3, 5. fed, conserved, booked

/// **Requirement 1, 3, 5 by regurgitation**: a fed packmate at the den passes its meal,
/// stomach to stomach, into a hungry carrier whose latch is off (an empty stomach is hunger
/// enough): the carrier takes exactly the tick's ration; what the giver's stomach loses the
/// carrier's gains, organic, mineral and energy; the two bodies' holdings are unchanged in
/// sum; the giver's reserve is untouched; one feeding is booked with the ration as its organic.
#[test]
fn a_fed_packmate_regurgitates_its_ration_into_a_hungry_carrier_mass_conserved() {
    let Den { w, mut f, g, c, ration } = den_scene(Path::Regurgitate, true, 0.6);
    let (g0, c0) = (animal(&f, g), animal(&f, c));
    let (hg0, hc0) = (held(&f, g), held(&f, c));
    let l0 = f.ledger.clone();
    provision_once(&mut f, &w);
    let (g1, c1) = (animal(&f, g), animal(&f, c));
    let (lost, got) = (g0.stomach.total(), c1.stomach.total());
    let lost = Taken {
        organic: lost.organic - g1.stomach.total().organic,
        mineral: lost.mineral - g1.stomach.total().mineral,
        energy: lost.energy - g1.stomach.total().energy,
    };
    let got = Taken {
        organic: got.organic - c0.stomach.total().organic,
        mineral: got.mineral - c0.stomach.total().mineral,
        energy: got.energy - c0.stomach.total().energy,
    };
    assert!(close(got.organic, ration, ration), "the carrier takes the ration: {} of {ration}", got.organic);
    assert!(close(lost.organic, got.organic, ration), "organic: the giver lost {} and the carrier got {}", lost.organic, got.organic);
    assert!(got.mineral > 0.0 && close(lost.mineral, got.mineral, got.mineral), "mineral: lost {} got {}", lost.mineral, got.mineral);
    assert!(got.energy > 0.0 && close(lost.energy, got.energy, got.energy), "energy: lost {} got {}", lost.energy, got.energy);
    let (hg1, hc1) = (held(&f, g), held(&f, c));
    assert!(close(hg0.0 + hc0.0, hg1.0 + hc1.0, hg0.0), "organic held by the two unchanged");
    assert!(close(hg0.1 + hc0.1, hg1.1 + hc1.1, hg0.1), "mineral held by the two unchanged");
    assert!(close(hg0.2 + hc0.2, hg1.2 + hc1.2, hg0.2), "energy held by the two unchanged");
    assert_eq!(g1.reserve, g0.reserve, "regurgitation does not touch the giver's reserve");
    assert_eq!(c1.reserve, c0.reserve, "the carrier's reserve waits for digestion");
    assert!(c1.reproduction.escrow.is_some(), "still carrying");
    assert_eq!(f.ledger.carrier_feeds, l0.carrier_feeds + 1, "one feeding booked");
    assert!(close(f.ledger.carrier_fed_organic - l0.carrier_fed_organic, got.organic, ration), "booked organic = received");
}

/// **Requirement 1, 3, 5 by the reserve fallback**: a giver with an empty stomach and reserve
/// over its floor passes the tick's ration `R` out of its reserve; the carrier receives
/// `eff · R` (eff 0.6 here) into its reserve, and `(1 − eff) · R` is booked respired; the
/// world's organic (the two bodies plus what was respired) is unchanged, its mineral stays in
/// the two bodies (the lost share to the giver's gut), its energy is the two plus the heat.
/// The feeding is booked once with the organic the carrier received, not what was given.
#[test]
fn the_reserve_fallback_feeds_a_hungry_carrier_its_efficiency_share_and_respires_the_rest() {
    let eff = 0.6;
    let Den { w, mut f, g, c, ration } = den_scene(Path::Reserve, true, eff);
    let (g0, c0) = (animal(&f, g), animal(&f, c));
    let (hg0, hc0) = (held(&f, g), held(&f, c));
    let l0 = f.ledger.clone();
    provision_once(&mut f, &w);
    let (g1, c1) = (animal(&f, g), animal(&f, c));
    assert!(close(g0.reserve - g1.reserve, ration, ration), "the giver gives the ration: {}", g0.reserve - g1.reserve);
    let received = c1.reserve - c0.reserve;
    assert!(close(received, eff * ration, ration), "the carrier receives eff × R: {received} vs {}", eff * ration);
    assert!(c1.mineral > c0.mineral && c1.energy > c0.energy, "mineral and energy travel with it");
    let respired = f.ledger.respired_out - l0.respired_out;
    assert!(close(respired, (1.0 - eff) * ration, ration), "the rest respired: {respired} vs {}", (1.0 - eff) * ration);
    let heat = f.ledger.heat_out - l0.heat_out;
    let (hg1, hc1) = (held(&f, g), held(&f, c));
    assert!(close(hg0.0 + hc0.0, hg1.0 + hc1.0 + respired, hg0.0), "organic: bodies + respired unchanged");
    assert!(close(hg0.1 + hc0.1, hg1.1 + hc1.1, hg0.1), "mineral stays in the two bodies");
    assert!(heat > 0.0 && close(hg0.2 + hc0.2, hg1.2 + hc1.2 + heat, hg0.2), "energy: bodies + heat unchanged");
    assert_eq!(f.ledger.carrier_feeds, l0.carrier_feeds + 1, "one feeding booked");
    assert!(close(f.ledger.carrier_fed_organic - l0.carrier_fed_organic, received, ration), "booked organic = received, not given");
}

/// **Requirement 3, the giver's floors**: with an ample ration, a giver only 0.05 of its cap
/// above the fallback floor gives exactly down to the floor and no further (the carrier gets
/// `eff` of that); a giver holding a meal but under the regurgitation floor keeps its meal and
/// does not fall back on its reserve: the carrier gets nothing.
#[test]
fn the_giver_never_feeds_a_carrier_below_its_floors() {
    let eff = 0.6;
    let Den { w, mut f, g, c, .. } = den_scene(Path::Reserve, true, eff);
    let cg = cap(&f, g);
    animal_mut(&mut f, g).reserve = (FLOOR + 0.05) * cg;
    ration(&mut f, g, 0.5 * cg);
    let r0 = animal(&f, c).reserve;
    provision_once(&mut f, &w);
    let left = animal(&f, g).reserve;
    assert!(left >= FLOOR * cg * (1.0 - 1e-12), "the giver stops at its floor: {left} vs {}", FLOOR * cg);
    assert!(close(left, FLOOR * cg, cg), "and gives all it may above it: {left} vs {}", FLOOR * cg);
    assert!(close(animal(&f, c).reserve - r0, eff * 0.05 * cg, cg), "the carrier gets eff of what was over the floor");

    let Den { w, mut f, g, c, .. } = den_scene(Path::Regurgitate, true, eff);
    let cg = cap(&f, g);
    animal_mut(&mut f, g).reserve = 0.5 * REGURGITATE_FLOOR * cg;
    let (g0, c0) = (animal(&f, g), animal(&f, c));
    provision_once(&mut f, &w);
    let (g1, c1) = (animal(&f, g), animal(&f, c));
    assert_eq!(g1.stomach.organic(), g0.stomach.organic(), "a lean giver keeps its meal");
    assert_eq!(g1.reserve, g0.reserve, "and does not fall back on its reserve");
    assert_eq!((c1.stomach.organic(), c1.reserve), (c0.stomach.organic(), c0.reserve), "the carrier gets nothing");
    assert_eq!(f.ledger.carrier_feeds, 0);
}

// ------------------------------------------------------------------ 2. not fed

/// Nothing moved into `c`, out of `g`, or booked.
fn assert_unfed(f: &Fauna, g: u64, c: u64, before: (crate::Animal, crate::Animal), why: &str) {
    let (g1, c1) = (animal(f, g), animal(f, c));
    assert_eq!(c1.stomach.organic(), before.1.stomach.organic(), "{why}: no food into its stomach");
    assert_eq!(c1.reserve, before.1.reserve, "{why}: no reserve into it");
    assert_eq!(g1.stomach.organic(), before.0.stomach.organic(), "{why}: the giver keeps its meal");
    assert_eq!(g1.reserve, before.0.reserve, "{why}: the giver keeps its reserve");
    assert_eq!(f.ledger.carrier_feeds, 0, "{why}: no feeding booked");
}

/// **Leaner only** (Wrysk 2026-12-04): by either path a hungry carrier whose reserve fraction
/// is above the giver's, or equal to it, gets nothing; the same carrier below the giver's is fed.
#[test]
fn a_carrier_is_fed_only_while_leaner_than_the_giver() {
    for path in [Path::Regurgitate, Path::Reserve] {
        for (share, fed) in [(0.8, false), (0.6, false), (0.4, true)] {
            let Den { w, mut f, g, c, .. } = den_scene(path, true, 0.6);
            let (cg, cc) = (cap(&f, g), cap(&f, c));
            animal_mut(&mut f, g).reserve = 0.6 * cg;
            animal_mut(&mut f, c).reserve = share * cc;
            let before = (animal(&f, g), animal(&f, c));
            provision_once(&mut f, &w);
            if fed {
                assert_eq!(f.ledger.carrier_feeds, 1, "a carrier at {share} beside a giver at 0.6 is fed");
            } else {
                assert_unfed(&f, g, c, before, &format!("a carrier at {share} beside a giver at 0.6"));
            }
        }
    }
}

/// **Requirement 2**: by either path, each case one change from the fed scene: a carrier of
/// another odour, not the giver's pack (BONDS-ODOUR; this was "a carrier the giver holds no tie
/// to"), the giver holding no tie to it (the carrier's own tie to the giver does not count); a hungry
/// packmate (latch on, stomach empty) neither wounded nor carrying; a carrier 0.25 m beyond
/// the den radius (and, the boundary's other side, one 0.25 m inside it is fed); and the
/// switch off. A sated carrier (a full stomach, reserve low with room) gets nothing from the
/// reserve fallback, the path a full stomach does not already bar.
#[test]
fn not_fed_a_stranger_a_plain_hungry_adult_one_away_from_the_den_or_with_the_switch_off() {
    for path in [Path::Regurgitate, Path::Reserve] {
        // Another odour; a tie held by the carrier only.
        let Den { w, mut f, g, c, .. } = den_scene(path, true, 0.6);
        f.lane(|cx| {
            cx.side.bonds.remove(&g);
            cx.side.bonds.remove(&c);
        });
        one_way(&mut f, c, g);
        crate::test_social::set_odour(&mut f, c, crate::FOUNDING_GROUP_TAG | c);
        assert!(!crate::pack::packmate(&f, g, c) && !crate::pack::packmate(&f, c, g), "fixture: another odour");
        let before = (animal(&f, g), animal(&f, c));
        provision_once(&mut f, &w);
        assert_unfed(&f, g, c, before, &format!("{path:?}, a carrier of another odour"));

        // A hungry packmate, not carrying, not wounded.
        let Den { w, mut f, g, c, .. } = den_scene(path, true, 0.6);
        animal_mut(&mut f, c).reproduction.escrow = None;
        animal_mut(&mut f, c).eating = true;
        let before = (animal(&f, g), animal(&f, c));
        provision_once(&mut f, &w);
        assert_unfed(&f, g, c, before, &format!("{path:?}, a hungry adult neither wounded nor carrying"));

        // Beyond the den radius; just inside it, fed.
        let (cx, cz) = den_centre();
        for (dx, fed) in [(DEN_R + 0.25, false), (DEN_R - 0.25, true)] {
            let Den { w, mut f, g, c, .. } = den_scene(path, true, 0.6);
            place(&mut f, c, cx + dx, cz, EAST);
            let before = (animal(&f, g), animal(&f, c));
            provision_once(&mut f, &w);
            if fed {
                assert_eq!(f.ledger.carrier_feeds, 1, "{path:?}: a carrier {dx} m from the den centre is fed");
            } else {
                assert_unfed(&f, g, c, before, &format!("{path:?}, a carrier {dx} m from the den centre"));
            }
        }

        // The switch off.
        let Den { w, mut f, g, c, .. } = den_scene(path, false, 0.6);
        let before = (animal(&f, g), animal(&f, c));
        provision_once(&mut f, &w);
        assert_unfed(&f, g, c, before, &format!("{path:?}, feed_carrier off"));
    }

    // Sated: a full stomach, its latch off, reserve low (room for the fallback).
    let Den { w, mut f, g, c, .. } = den_scene(Path::Reserve, true, 0.6);
    let k = stomach_k(&f, c);
    meal_in(&mut f, c, k);
    assert!(!crate::pack::hungry(&f.config, &animal(&f, c)), "fixture: a full stomach is sated");
    let before = (animal(&f, g), animal(&f, c));
    provision_once(&mut f, &w);
    assert_unfed(&f, g, c, before, "a sated carrier");
}

// ------------------------------------------------------------------ 4. pups first

/// The den scene plus a begging pup of the giver's beside it with room on `path` (eff 0.5)
/// and a ration of 0.9 of what fills it; on `Regurgitate` the giver's meal is the pup's whole
/// room and 0.2 of its own stomach more. Returns the scene, the pup and the ration.
fn pup_scene(path: Path) -> (Den, u64, f64) {
    let eff = 0.5;
    let Den { w, mut f, g, c, .. } = den_scene(path, true, eff);
    let (cx, cz) = den_centre();
    let pup = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    make_dependent(&mut f, pup, g);
    place(&mut f, pup, cx - 0.25, cz, EAST);
    drive(&mut f, pup, 0.0, false);
    {
        let mut p = animal_mut(&mut f, pup);
        p.stomach = crate::Stomach::default();
        p.eating = true;
        p.reserve = 0.0;
    }
    assert!(crate::social::dependent(f.config(), &animal(&f, pup)), "fixture: a dependent pup");
    let pup_take = match path {
        Path::Regurgitate => stomach_k(&f, pup),
        // Reserve room for 0.1 of the giver's cap given (`eff` of it received).
        Path::Reserve => 0.1 * cap(&f, g),
    };
    if path == Path::Regurgitate {
        let k = stomach_k(&f, g);
        meal_in(&mut f, g, pup_take + 0.2 * k);
    } else {
        let full = cap(&f, pup) - eff * pup_take;
        assert!(full >= 0.0, "fixture: the pup's cap holds the room");
        animal_mut(&mut f, pup).reserve = full;
    }
    // The ration is 0.9 of what fills the pup: it binds on the pup, with no round-off doubt
    // about whether anything is over for the carrier.
    let pup_take = 0.9 * pup_take;
    ration(&mut f, g, pup_take);
    (Den { w, f, g, c, ration: pup_take }, pup, pup_take)
}

/// **Requirement 5, a pup's meal is not a carrier feeding**: the whole ration fits the
/// begging pup, so the carrier is not fed and no carrier feeding may be booked (a transfer
/// of round-off left in the ration is not a feeding).
#[test]
fn a_ration_that_only_fills_the_pup_books_no_carrier_feeding() {
    let mut booked = Vec::new();
    for path in [Path::Regurgitate, Path::Reserve] {
        let (Den { w, mut f, c, .. }, _, take) = pup_scene(path);
        let c0 = animal(&f, c);
        provision_once(&mut f, &w);
        let c1 = animal(&f, c);
        let dust = (c1.stomach.organic() - c0.stomach.organic()) + (c1.reserve - c0.reserve);
        if (f.ledger.carrier_feeds, f.ledger.carrier_fed_organic) != (0, 0.0) {
            booked.push(format!(
                "{path:?}: {} feeding(s), {:e} organic booked; the carrier received {dust:e} of a ration of {take}",
                f.ledger.carrier_feeds, f.ledger.carrier_fed_organic
            ));
        }
    }
    assert!(booked.is_empty(), "no carrier feeding may be booked: {booked:#?}");
}

/// **Requirement 4**: a begging pup of the pack at the den with room for more than the tick's
/// ration takes all of it and the hungry carrier none (beyond float round-off, 1e-9 of the
/// ration); the next tick, the pup full, the carrier is fed. By both paths.
#[test]
fn begging_pups_are_served_before_the_carrier_on_a_short_ration() {
    for path in [Path::Regurgitate, Path::Reserve] {
        let eff = 0.5;
        let (Den { w, mut f, c, .. }, pup, pup_take) = pup_scene(path);
        let (p0, c0) = (animal(&f, pup), animal(&f, c));
        provision_once(&mut f, &w);
        let (p1, c1) = (animal(&f, pup), animal(&f, c));
        let pup_got = match path {
            Path::Regurgitate => p1.stomach.organic() - p0.stomach.organic(),
            Path::Reserve => (p1.reserve - p0.reserve) / eff,
        };
        assert!(close(pup_got, pup_take, pup_take), "{path:?}: the pup takes the ration: {pup_got} of {pup_take}");
        let carrier_got = (c1.stomach.organic() - c0.stomach.organic()) + (c1.reserve - c0.reserve);
        assert!(carrier_got.abs() <= 1e-9 * pup_take, "{path:?}: the carrier waits behind the pup, got {carrier_got:e}");
        // The pup full and its latch off (sated), the carrier is next: it takes a real share.
        animal_mut(&mut f, pup).eating = false;
        provision_once(&mut f, &w);
        let c2 = animal(&f, c);
        let got = (c2.stomach.organic() - c1.stomach.organic()) + (c2.reserve - c1.reserve);
        assert!(got > 1e-3 * pup_take, "{path:?}: the pup full, the carrier is fed: {got:e}");
    }
}

// ------------------------------------------------------------------ 5. each feeding counted

/// **Requirement 5**: two fed packmates at the den feed one carrier in one tick; two feedings
/// are booked, and `carrier_fed_organic` is what the carrier received from both (`2 · eff · R`
/// by the fallback, eff 0.6).
#[test]
fn two_givers_feeding_one_carrier_in_a_tick_book_two_feedings_and_what_it_received() {
    let eff = 0.6;
    let Den { w, mut f, g, c, ration: r } = den_scene(Path::Reserve, true, eff);
    let (cx, cz) = den_centre();
    let g2 = hound_at(&mut f, &w, cx, cz + 0.25);
    set_den(&mut f, g2, Some(den()));
    tie(&mut f, g2, c, BondKind::Companion);
    tie(&mut f, g2, g, BondKind::Companion);
    let cg2 = cap(&f, g2);
    animal_mut(&mut f, g2).reserve = 0.9 * cg2;
    // The ration is per giver body: the two must give the same R, so the second's body matches.
    assert!(close(animal(&f, g2).body, animal(&f, g).body, 1.0), "fixture: givers of one size");
    let r0 = animal(&f, c).reserve;
    provision_once(&mut f, &w);
    let received = animal(&f, c).reserve - r0;
    assert!(close(received, 2.0 * eff * r, r), "the carrier got eff × R from each: {received} vs {}", 2.0 * eff * r);
    assert_eq!(f.ledger.carrier_feeds, 2, "one feeding per giver");
    assert!(close(f.ledger.carrier_fed_organic, received, r), "booked = received: {} vs {received}", f.ledger.carrier_fed_organic);
}

// ------------------------------------------------------------------ 1. whole ticks

/// The whole-tick scene: births on, a 30 s gestation of two, the carrier's reserve five
/// instalments (it cannot pay the run's 80 without food), a fed giver beside it (reserve 0.9
/// of its cap and, with `meal`, a meal of half its stomach), its own breeding held off, the
/// ration ample. Runs 80 ticks; returns the carrier's escrow at the end and the failures.
fn gestation_run(feed_carrier: bool, meal: bool) -> (Option<crate::Escrow>, u64, f64, f64) {
    let Den { w, mut f, g, c, .. } = den_scene(Path::Reserve, feed_carrier, 0.8);
    f.config_mut().founders[VH.index()].core.reproduction.gestation_s = 30.0;
    f.set_births_enabled(true);
    animal_mut(&mut f, g).reproduction.refractory_ticks = 1_000_000;
    let a = animal(&f, c);
    let sc = crate::body::effective_config(&f.config, &a);
    let n = sc.reproduction.gestation_ticks();
    let instalment = sc.reproduction.package_cost(&sc) * 2.0 / n as f64;
    let steps: u64 = 80;
    assert!(steps < n, "fixture: no term within the run");
    assert!(instalment > 0.0 && 5.0 * instalment < 0.5 * cap(&f, c), "fixture: five instalments are a small reserve");
    animal_mut(&mut f, c).reserve = 5.0 * instalment;
    if meal {
        let k = stomach_k(&f, g);
        meal_in(&mut f, g, 0.5 * k);
    }
    let cg = cap(&f, g);
    ration(&mut f, g, 0.5 * cg);
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..steps {
        f.step(&w, &mut flora);
    }
    let (dx, dz) = (animal(&f, g).pose.x - den_centre().0, animal(&f, g).pose.z - den_centre().1);
    assert!((dx * dx + dz * dz).sqrt() <= DEN_R, "fixture: the giver stayed at the den");
    let a = animal(&f, c);
    (a.reproduction.escrow, f.ledger.gestations_failed, 5.0 * instalment, f.ledger.carrier_fed_organic)
}

/// **Requirement 1 over whole ticks**: a carrier with a reserve of five instalments beside a
/// fed packmate keeps its gestation for 80 ticks, every instalment paid; with `feed_carrier`
/// off, the same scene loses it. The fed packmate both ways: reserve only, and a meal too
/// (so the carrier is first fed into its stomach and pays from what it digests).
#[test]
fn a_fed_packmate_keeps_a_lean_carriers_gestation_and_the_switch_off_loses_it() {
    let (escrow, failed, _, fed) = gestation_run(false, false);
    assert!(failed >= 1 && escrow.is_none(), "switch off: the gestation fails (failed {failed}, escrow {escrow:?}, fed {fed})");
    for meal in [false, true] {
        let (escrow, failed, r0, fed) = gestation_run(true, meal);
        assert_eq!(failed, 0, "meal {meal}: no failed gestation (reserve was {r0}, fed {fed})");
        let e = escrow.unwrap_or_else(|| panic!("meal {meal}: still carrying"));
        assert_eq!(e.ticks, 80, "meal {meal}: every instalment paid");
        assert!(fed > 0.0, "meal {meal}: it was fed");
    }
}
