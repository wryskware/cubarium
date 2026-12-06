//! **BONDS-DENS, the implementer's own tests** (Wrysk 2026-12-05: "a Veilhound moves to its
//! mate's den"; "one active den per litter"): the mate rule's yield (an active den, else the
//! older den, stays; mates never trade), the litter rule (a hound without a litter of its own
//! joins its packmates' active den; a pair with its own litter keeps its den; with no active
//! den a pack ends on its oldest den), the near-term share, and the den's age in a save.
//!
//! Expectations come from the rules as briefed, on hand-built scenes, never from a run's
//! output. A child of `step`, sharing its predation fixture.

use super::predation_fixture::{animal, animal_mut, clock_off, introduce, place, EAST, SURFACE_Y};
use crate::bonds::BondKind;
use crate::test_social::{make_dependent, set_den, set_odour, tie};
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::Site;

const VH: Founder = Founder::Chorister;

fn site(x: u32) -> Site {
    Site { x, y: SURFACE_Y, z: 6 }
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    c
}

/// `n` unpaired grown Veilhounds, every two packmates at full strength, each awake, standing
/// apart on the plain, births off.
fn hounds(n: usize) -> (World, Fauna, Vec<u64>) {
    let w = clock_off(91);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let ids: Vec<u64> = (0..n).map(|_| introduce(&mut f, &w, VH, StartingStores::FULL)).collect();
    for (k, &a) in ids.iter().enumerate() {
        for &b in &ids[k + 1..] {
            tie(&mut f, a, b, BondKind::Companion);
        }
        place(&mut f, a, 1.0 + 1.5 * k as f64, 1.5, EAST);
    }
    (w, f, ids)
}

/// Body `id`'s den set to `den`, stamped with the fauna's tick then; the tick then moves on,
/// so each later den is younger.
fn den_at(f: &mut Fauna, id: u64, den: Site) {
    set_den(f, id, Some(den));
    f.tick += 3;
}

fn pass(f: &mut Fauna, w: &World) {
    let view = w.view();
    f.lane(|cx| crate::bonded::dens(cx, &view));
    f.tick += 1;
}

fn since(f: &Fauna, id: u64) -> u64 {
    f.side().place_memory.get(&id).map_or(0, |m| m.den_since)
}

/// **Two mates on different dens end on the older one, in one pass, and never trade** (the
/// mate rule: neither den active, so the one who took its den first stays). Both decide on
/// the same tick; each age order is tried, so neither the lower id nor the body order decides.
#[test]
fn split_mates_end_on_the_older_den_and_never_trade() {
    for older_first in [true, false] {
        let (w, mut f, ids) = hounds(2);
        let (a, b) = (ids[0], ids[1]);
        tie(&mut f, a, b, BondKind::Mate);
        let (da, db) = (site(10), site(30));
        if older_first {
            den_at(&mut f, a, da);
            den_at(&mut f, b, db);
        } else {
            den_at(&mut f, b, db);
            den_at(&mut f, a, da);
        }
        let old = if older_first { da } else { db };
        let taken = f.ledger.dens_taken;
        pass(&mut f, &w);
        assert_eq!((f.den_of(a), f.den_of(b)), (Some(old), Some(old)), "older_first {older_first}: one den, the older");
        assert_eq!(f.ledger.dens_taken, taken + 1, "one of the two moved");
        assert_eq!(since(&f, a), since(&f, b), "the adopted den keeps its age");
        for _ in 0..3 {
            pass(&mut f, &w);
        }
        assert_eq!((f.den_of(a), f.den_of(b)), (Some(old), Some(old)), "settled");
        assert_eq!(f.ledger.dens_taken, taken + 1, "no move after");
    }
}

/// **The mate whose den holds a litter stays, even on the younger den** (the mate rule's
/// first key). `b` cares for a dependent pup at its younger den; `a`, on the older den,
/// moves to it; `b` keeps its own.
#[test]
fn the_mate_with_pups_at_its_den_stays() {
    let (w, mut f, ids) = hounds(2);
    let (a, b) = (ids[0], ids[1]);
    tie(&mut f, a, b, BondKind::Mate);
    let (da, db) = (site(10), site(30));
    den_at(&mut f, a, da);
    den_at(&mut f, b, db);
    let pup = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.5 });
    make_dependent(&mut f, pup, b);
    place(&mut f, pup, 7.5, 1.5, EAST);
    assert!(crate::social::dependent(f.config(), &animal(&f, pup)), "fixture: a dependent pup");
    pass(&mut f, &w);
    assert_eq!((f.den_of(a), f.den_of(b)), (Some(db), Some(db)), "the den with the pup");
}

/// **A hound without a litter of its own joins the active den of its packmates; a pair with
/// its own litter keeps its den** (the litter rule; two carrying pairs, two dens). A breeding
/// pair `c`/`m` with a pup at the younger den `d1`; two helpers on the older den `d0`, both
/// packmates of the breeders, join `d1`. A second pair whose carrier is near term on its own
/// den `d2` keeps `d2`, so the pack holds two dens.
#[test]
fn helpers_join_the_active_den_and_a_carrying_pair_keeps_its_own() {
    let (w, mut f, ids) = hounds(6);
    let (c, m, h1, h2, p, q) = (ids[0], ids[1], ids[2], ids[3], ids[4], ids[5]);
    tie(&mut f, c, m, BondKind::Mate);
    tie(&mut f, p, q, BondKind::Mate);
    let (d0, d1, d2) = (site(6), site(20), site(40));
    for id in [h1, h2] {
        set_den(&mut f, id, Some(d0));
    }
    f.tick += 3;
    for id in [c, m] {
        set_den(&mut f, id, Some(d1));
    }
    f.tick += 3;
    for id in [p, q] {
        set_den(&mut f, id, Some(d2));
    }
    f.tick += 3;
    let pup = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.5 });
    make_dependent(&mut f, pup, c);
    // `p` carries, one instalment from its birth.
    let g = crate::body::effective_config(f.config(), &animal(&f, p)).reproduction.gestation_ticks();
    animal_mut(&mut f, p).reproduction.escrow = Some(crate::Escrow { organic: 0.0, mineral: 0.0, energy: 0.0, ticks: g.saturating_sub(1), young: 1, sire: None });
    for _ in 0..4 {
        pass(&mut f, &w);
    }
    assert_eq!((f.den_of(h1), f.den_of(h2)), (Some(d1), Some(d1)), "the helpers at the litter's den");
    assert_eq!((f.den_of(c), f.den_of(m)), (Some(d1), Some(d1)), "the breeders keep theirs");
    assert_eq!((f.den_of(p), f.den_of(q)), (Some(d2), Some(d2)), "the carrying pair keeps its own");
}

/// **A carrier early in its gestation does not make its den active; near term it does**
/// (`den_term_share`). A lone hound `h` on the older den, packmate of a carrier on a younger
/// den: early, `h` stays (no active den; its own is the older); near term, `h` moves.
#[test]
fn a_den_is_active_only_near_term() {
    for near in [false, true] {
        let (w, mut f, ids) = hounds(2);
        let (h, carrier) = (ids[0], ids[1]);
        let (dh, dc) = (site(10), site(30));
        den_at(&mut f, h, dh);
        den_at(&mut f, carrier, dc);
        let share = f.config().founder(VH).social.unwrap().den_term_share;
        let g = crate::body::effective_config(f.config(), &animal(&f, carrier)).reproduction.gestation_ticks();
        let left = if near { (share * g as f64 * 0.5) as u64 } else { (g as f64 * (share + (1.0 - share) * 0.5)) as u64 };
        animal_mut(&mut f, carrier).reproduction.escrow = Some(crate::Escrow { organic: 0.0, mineral: 0.0, energy: 0.0, ticks: g - left, young: 1, sire: None });
        pass(&mut f, &w);
        let want = if near { dc } else { dh };
        assert_eq!(f.den_of(h), Some(want), "near term {near}");
        assert_eq!(f.den_of(carrier), Some(dc), "the carrier keeps its den");
    }
}

/// **With no active den, a pack ends on one den, the oldest, each body moving only to older
/// dens** (the litter rule's convergence; no cycles). Four packmates, tied alike, on four
/// dens, the oldest held by the highest id: a body on the k-th oldest den can move at most k
/// times (0 + 1 + 2 + 3 = 6 in all), and the pack then stays put.
#[test]
fn with_no_active_den_a_pack_ends_on_its_oldest_den() {
    let (w, mut f, ids) = hounds(4);
    let dens = [site(4), site(16), site(28), site(40)];
    for (k, &id) in ids.iter().rev().enumerate() {
        den_at(&mut f, id, dens[k]);
    }
    for _ in 0..8 {
        pass(&mut f, &w);
    }
    for &id in &ids {
        assert_eq!(f.den_of(id), Some(dens[0]), "#{id} on the oldest den");
    }
    let taken = f.ledger.dens_taken;
    assert!((3..=6).contains(&taken), "only moves to older dens: {taken}");
    for _ in 0..4 {
        pass(&mut f, &w);
    }
    assert_eq!(f.ledger.dens_taken, taken, "settled");
}

/// **A hound of another odour is not followed** (BONDS-ODOUR: a pack is a shared odour; this
/// was "a tie below `group_level`"): two unpaired hounds, each of its own odour, tied to each
/// other below `group_level`, keep their own dens.
#[test]
fn a_hound_of_another_odour_is_not_followed() {
    let (w, mut f, ids) = hounds(2);
    let (a, b) = (ids[0], ids[1]);
    let r = crate::bonds::Rules::of(f.config(), VH).unwrap();
    let now = f.tick;
    f.lane(|cx| {
        for (x, y) in [(a, b), (b, a)] {
            let t = cx.side.bonds.entry(x).or_default();
            t.forget(y);
            t.note(y, BondKind::Companion, r.social.group_level * 0.5, now, &r, 0);
        }
    });
    set_odour(&mut f, b, crate::FOUNDING_GROUP_TAG | b);
    assert!(!crate::pack::packmate(&f, a, b), "fixture: two odours");
    let (da, db) = (site(10), site(30));
    den_at(&mut f, a, da);
    den_at(&mut f, b, db);
    pass(&mut f, &w);
    assert_eq!((f.den_of(a), f.den_of(b)), (Some(da), Some(db)));
}

/// **A save keeps the den's age by name**.
#[test]
fn a_save_keeps_the_den_age() {
    let (_, mut f, ids) = hounds(1);
    f.tick += 40;
    den_at(&mut f, ids[0], site(10));
    let back = Fauna::load(&f.save()).expect("the layer round-trips");
    assert_eq!(since(&back, ids[0]), since(&f, ids[0]));
    assert!(since(&f, ids[0]) > 0, "fixture: a stamp to keep");
}
