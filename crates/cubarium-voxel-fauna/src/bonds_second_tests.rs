//! **BONDS-SECOND, the implementer's own tests** (Wrysk 2026-12-05: a pair ready to breed leaves
//! to found its own den, "but like they shouldnt have another litter unless theres really an
//! abundance of food"): a second pair in a pack whose family den holds another pair's litter
//! founds its own den and may conceive there only with both mates in abundance; a lean or
//! briefly fed pair stays and may not; a pair whose abundance lapses comes back; the pack holds
//! two dens only while two litters exist.
//!
//! Expectations come from the rule as briefed, on hand-built scenes with explicit knobs (a short
//! abundance span, so a test ticks the real record through it), never from a run's output. A
//! child of `step`, sharing its predation fixture.

use super::predation_fixture::{animal, animal_mut, clock_off, introduce, place, EAST, SURFACE_Y};
use crate::bonds::BondKind;
use crate::test_social::{come_of_age, make_dependent, set_den, tie};
use crate::{Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Species, Taken};

const VH: Founder = Founder::Chorister;
/// The abundance span the cases read, ticks (`social.abundance_days` set to match).
const SPAN: u64 = 60;
/// The share of the span that must be abundant.
const SHARE: f64 = 0.8;
/// Above any plausible abundance line, and below it (still above the carrier's
/// `breed_reserve_fraction` line of the shipped table, read in the cases).
const RICH: f64 = 0.98;

fn site(x: u32) -> Site {
    Site { x, y: SURFACE_Y, z: 6 }
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    // The breeding season open all year: the fixture world is never stepped, so its year
    // stays at phase 0, and a pair "ready to conceive but for its den" must be in season.
    c.founders[VH.index()].core.reproduction.breeding_window = 1.0;
    let day_s = c.life.ecological_day_s;
    let s = c.founders[VH.index()].social.as_mut().expect("the Veilhound keeps bonds");
    s.abundance_days = SPAN as f64 * crate::DT / day_s;
    s.abundance_share = SHARE;
    s.abundance_reserve_fraction = 0.9;
    c
}

/// The abundance line of the case's table, and a lean fraction under it but above the
/// carrier's conception line.
fn lean(f: &Fauna) -> f64 {
    let line = f.config().founder(VH).social.unwrap().abundance_reserve_fraction;
    let breed = f.config().founder(VH).pack.unwrap().breed_reserve_fraction;
    assert!(breed < line, "fixture: the abundance line is above the conception line");
    0.5 * (breed + line)
}

struct Scene {
    w: World,
    f: Fauna,
    /// The first pair, with a dependent pup at the family den.
    c: u64,
    m: u64,
    pup: u64,
    /// The second pair, on the family den.
    p: u64,
    q: u64,
    family: Site,
}

/// A pack of four grown Veilhounds, every two packmates at full strength, two pairs (`c`/`m`,
/// `p`/`q`), all on the family den with `c`'s dependent pup; the second pair stands well away
/// from it, each body sated, births off.
fn scene() -> Scene {
    let w = clock_off(91);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let ids: Vec<u64> = (0..4).map(|_| introduce(&mut f, &w, VH, StartingStores::FULL)).collect();
    for (k, &a) in ids.iter().enumerate() {
        for &b in &ids[k + 1..] {
            tie(&mut f, a, b, BondKind::Companion);
        }
    }
    let (c, m, p, q) = (ids[0], ids[1], ids[2], ids[3]);
    tie(&mut f, c, m, BondKind::Mate);
    tie(&mut f, p, q, BondKind::Mate);
    let family = site(6);
    for &id in &ids {
        set_den(&mut f, id, Some(family));
    }
    place(&mut f, c, 1.5, 1.5, EAST);
    place(&mut f, m, 2.0, 1.5, EAST);
    place(&mut f, p, 7.5, 1.5, EAST);
    place(&mut f, q, 8.0, 1.5, EAST);
    let pup = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.5 });
    make_dependent(&mut f, pup, c);
    place(&mut f, pup, 1.6, 1.5, EAST);
    assert!(crate::social::dependent(f.config(), &animal(&f, pup)), "fixture: a dependent pup");
    assert_eq!(f.den_of(pup), Some(family), "fixture: the pup at the family den");
    for &id in &ids {
        sate(&mut f, id);
    }
    f.tick += 1;
    Scene { w, f, c, m, pup, p, q, family }
}

/// Body `id`'s stomach full (not hungry by [`crate::pack::hungry`]), its latch off.
fn sate(f: &mut Fauna, id: u64) {
    let k = f.config.founder(VH).gut.capacity(animal(f, id).body);
    let mut a = animal_mut(f, id);
    a.stomach.pools[Food::Carrion.index()] = Taken { organic: k, mineral: 0.01 * k, energy: 2.0 * k };
    a.eating = false;
}

fn set_fraction(f: &mut Fauna, id: u64, x: f64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    animal_mut(f, id).reserve = x * cap;
}

/// `n` ticks of the abundance record, the reserves of `ids` held at `fraction` throughout.
fn live(f: &mut Fauna, ids: &[u64], fraction: f64, n: u64) {
    for _ in 0..n {
        for &id in ids {
            set_fraction(f, id, fraction);
        }
        f.lane(crate::bonded::track_abundance);
        f.tick += 1;
    }
}

fn abundant(f: &Fauna, id: u64) -> bool {
    crate::bonded::abundant(f, &animal(f, id))
}

fn ready(f: &Fauna, id: u64) -> Option<u64> {
    crate::bonded::pair_ready(f, f.animals().iter().position(|a| a.id == id).expect("a body"))
}

/// The dens pass (the mate and litter rules).
fn pass(f: &mut Fauna, w: &World) {
    let view = w.view();
    f.lane(|cx| crate::bonded::dens(cx, &view));
    f.tick += 1;
}

/// The den upkeep ([`crate::pack::renew_dens`]) on the tick body `id`'s pair check falls on.
fn renew_on_check(f: &mut Fauna, w: &World, id: u64) {
    let every = cubarium_voxel::ticks_at_least_one(f.config().founder(VH).social.unwrap().pair_check_s);
    f.tick += (id % every + every - f.tick % every) % every;
    let flora = Flora::new(FloraConfig::default());
    let glowcap = flora.config().species(Species::Glowcap);
    let view = w.view();
    f.lane(|cx| crate::pack::renew_dens(cx, &view, glowcap));
    f.tick += 1;
}

/// The distinct dens the grown hounds of `f` hold.
fn dens_held(f: &Fauna) -> Vec<Site> {
    let mut out: Vec<Site> = crate::test_social::grown_hounds(f).into_iter().filter_map(|id| f.den_of(id)).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// **A well-fed second pair leaves, founds a den, and may conceive there** (the rule's main
/// path): through a full span of abundance, its lower id founds a new den on its pair check;
/// its mate follows on the next dens pass; the litter rule does not pull them back; and the
/// conception gate opens for it there. At the family den it could not (one brood per den).
#[test]
fn a_well_fed_second_pair_leaves_founds_a_den_and_may_conceive() {
    let Scene { w, mut f, c, m, pup, p, q, family } = scene();
    live(&mut f, &[p, q], RICH, SPAN);
    assert!(abundant(&f, p) && abundant(&f, q), "a full span of abundance");
    assert_eq!(ready(&f, p), None, "fixture: at the family den the pup's brood blocks a conception");
    renew_on_check(&mut f, &w, p.min(q));
    let new = f.den_of(p.min(q)).expect("a den");
    assert_ne!(new, family, "the lower id founded its own den");
    for _ in 0..4 {
        pass(&mut f, &w);
    }
    assert_eq!((f.den_of(p), f.den_of(q)), (Some(new), Some(new)), "the mate followed, and neither was pulled back");
    assert_eq!((f.den_of(c), f.den_of(m), f.den_of(pup)), (Some(family), Some(family), Some(family)), "the first pair keeps its litter's den");
    assert_eq!(dens_held(&f).len(), 2, "two dens while two pairs breed");
    assert_eq!(ready(&f, p.min(q)), Some(p.max(q)), "the pair may conceive at its own den");
}

/// **A lean second pair stays at the family den and may not conceive**: its reserve above the
/// carrier's conception line but under the abundance line through a full span. It founds
/// nothing; and put on a den of its own, the litter rule takes it back to the litter's den and
/// the conception gate stays shut there meanwhile.
#[test]
fn a_lean_second_pair_stays_and_may_not_conceive() {
    let Scene { w, mut f, p, q, family, .. } = scene();
    let x = lean(&f);
    live(&mut f, &[p, q], x, SPAN);
    assert!(!abundant(&f, p) && !abundant(&f, q), "lean is not abundance");
    renew_on_check(&mut f, &w, p.min(q));
    pass(&mut f, &w);
    assert_eq!((f.den_of(p), f.den_of(q)), (Some(family), Some(family)), "it stays at the family den");
    assert_eq!(ready(&f, p.min(q)), None);
    // On a den of its own: no conception while another pair's brood is in the pack.
    let own = site(34);
    set_den(&mut f, p, Some(own));
    set_den(&mut f, q, Some(own));
    assert_eq!(ready(&f, p.min(q)), None, "no second litter without abundance");
    pass(&mut f, &w);
    assert_eq!((f.den_of(p), f.den_of(q)), (Some(family), Some(family)), "pulled back to the litter's den");
}

/// **One big meal is not abundance**: a pair lean for most of the span and rich only for its
/// last part (less than the share) is not in abundance and founds nothing; rich for the
/// share and more, it is.
#[test]
fn a_briefly_fed_second_pair_is_not_in_abundance() {
    let Scene { w, mut f, p, q, family, .. } = scene();
    let x = lean(&f);
    let rich = (SHARE * SPAN as f64).ceil() as u64 - 2;
    live(&mut f, &[p, q], x, SPAN - rich);
    live(&mut f, &[p, q], RICH, rich);
    assert!(!abundant(&f, p) && !abundant(&f, q), "rich for less than the share of the span");
    renew_on_check(&mut f, &w, p.min(q));
    assert_eq!((f.den_of(p), f.den_of(q)), (Some(family), Some(family)), "it founds nothing");
    live(&mut f, &[p, q], RICH, 4);
    assert!(abundant(&f, p) && abundant(&f, q), "rich for the share: abundance");
}

/// **A hungry hound's ticks are not abundant**: rich in reserve with an empty stomach for the
/// whole span is not abundance.
#[test]
fn a_hungry_hound_is_not_in_abundance() {
    let Scene { mut f, p, .. } = scene();
    animal_mut(&mut f, p).stomach = crate::Stomach::default();
    assert!(crate::pack::hungry(f.config(), &animal(&f, p)), "fixture: hungry by its stomach");
    live(&mut f, &[p], RICH, SPAN);
    assert!(!abundant(&f, p));
}

/// **A pair whose abundance lapses before it conceives comes back**: founded on its own den,
/// then lean for a span, the litter rule takes both back to the family den.
#[test]
fn a_pair_whose_abundance_lapses_returns_to_the_family_den() {
    let Scene { w, mut f, p, q, family, .. } = scene();
    live(&mut f, &[p, q], RICH, SPAN);
    renew_on_check(&mut f, &w, p.min(q));
    pass(&mut f, &w);
    let new = f.den_of(p).expect("a den");
    assert_ne!(new, family, "fixture: founded");
    let x = lean(&f);
    live(&mut f, &[p, q], x, SPAN);
    assert!(!abundant(&f, p), "fixture: lapsed");
    pass(&mut f, &w);
    assert_eq!((f.den_of(p), f.den_of(q)), (Some(family), Some(family)), "back at the litter's den");
}

/// **The pack holds two dens only while two litters exist**: the second pair carries near term
/// at its own den and the first pair's pup is still dependent: two dens. The pup grows up:
/// the first pair, its litter grown, joins the second litter's den, and the pack holds one.
#[test]
fn two_dens_only_while_two_litters_exist() {
    let Scene { w, mut f, c, m, pup, p, q, family } = scene();
    live(&mut f, &[p, q], RICH, SPAN);
    renew_on_check(&mut f, &w, p.min(q));
    pass(&mut f, &w);
    let new = f.den_of(p).expect("a den");
    assert_ne!(new, family, "fixture: founded");
    let carrier = p.min(q);
    let g = crate::body::effective_config(f.config(), &animal(&f, carrier)).reproduction.gestation_ticks();
    animal_mut(&mut f, carrier).reproduction.escrow = Some(crate::Escrow { organic: 0.0, mineral: 0.0, energy: 0.0, ticks: g.saturating_sub(1), young: 1, sire: None });
    // Lean now: a pair with its own litter keeps its den whatever its condition.
    let x = lean(&f);
    live(&mut f, &[p, q], x, SPAN);
    for _ in 0..3 {
        pass(&mut f, &w);
    }
    assert_eq!(dens_held(&f), { let mut v = vec![family, new]; v.sort_unstable(); v }, "two litters, two dens");
    come_of_age(&mut f);
    assert!(!crate::social::dependent(f.config(), &animal(&f, pup)), "fixture: the pup grown");
    // The first pair lean too: a pair in abundance beside another pair's brood would itself
    // breed apart and keep its own den.
    live(&mut f, &[c, m], x, SPAN);
    assert!(!abundant(&f, c) && !abundant(&f, m), "fixture: the first pair not in abundance");
    for _ in 0..3 {
        pass(&mut f, &w);
    }
    for id in [c, m, pup, p, q] {
        assert_eq!(f.den_of(id), Some(new), "#{id} at the one litter's den");
    }
}

/// **With no other brood in the pack, conception needs no abundance** (the first pair's rule
/// is unchanged): a lean pair alone at its den may conceive.
#[test]
fn a_lean_pair_with_no_other_brood_may_conceive() {
    let Scene { mut f, c, m, pup, p, q, .. } = scene();
    // No pup: the first pair's litter gone, so no brood in the pack.
    come_of_age(&mut f);
    assert!(!crate::social::dependent(f.config(), &animal(&f, pup)), "fixture: no dependent");
    let x = lean(&f);
    live(&mut f, &[c, m, p, q], x, SPAN);
    assert!(!abundant(&f, p));
    assert_eq!(ready(&f, p.min(q)), Some(p.max(q)), "no other brood: no abundance needed");
}

/// **A save keeps the abundance record by name**.
#[test]
fn a_save_keeps_the_abundance_record() {
    let Scene { mut f, p, .. } = scene();
    live(&mut f, &[p], RICH, SPAN);
    let back = Fauna::load(&f.save()).expect("the layer round-trips");
    assert_eq!(back.side().abundance.get(&p), f.side().abundance.get(&p));
    assert!(abundant(&back, p), "in abundance after the load");
    // The record's cost in the save, per hound (reported, not pinned).
    let with = f.save().len();
    f.lane(|cx| {
        cx.side.abundance.remove(&p);
    });
    eprintln!("abundance record: {} save bytes per hound", with as i64 - f.save().len() as i64);
}
