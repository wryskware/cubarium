//! **ARRIVAL-ADULTS (independent pass): a hunter's arrival counts prey at breeding size.**
//! A hunter lineage is ready when `hunter_take_share ×` its prey's yearly yield covers its
//! group's yearly need; one prey lineage's yield is `pyramid::prey_yield(n_adults, young a
//! year, carcass, 1)`, made by BREEDING ADULTS: the living bodies of that lineage at or above
//! the `birth_body` of the physiology the body runs. Bodies below it, eggs and clutches add
//! nothing. The re-arrival (extinction) test still counts every body and clutch.
//!
//! Every case drives [`arrival::check`] on the small authored world with the Veilhound (code
//! `Chorister`) pending alone, its own costs cut a billionfold so a single grown prey carries
//! it, and its prey table set by the case. Each prey lineage is given hand-set numbers so its
//! yield is worked by hand: two litters a year of `k` young (no pack, so every adult breeds),
//! `carcass_reserve` 0 so a carcass is `body_max`, take share ½. One grown prey then yields
//! `½ · 2k · body_max` a year to the hunter's supply.

use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalMode, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::{arrival, habitat, scene};

/// The Veilhound; its code identifier.
const HOUND: Founder = Founder::Chorister;
const GRAZER: Founder = Founder::Browser;
const SHREDDER: Founder = Founder::Blind;
const LANTERNJAW: Founder = Founder::Lanternjaw;
const SHARE: f64 = 0.5;
const LITTERS: u32 = 2;

fn found(cfg: FaunaConfig) -> (World, Flora, Fauna) {
    let mut world = scene::authored(Config { width: 64, height: 24, depth: 6, ..Config::default() });
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(cfg);
    habitat::seed(&mut world, &mut flora, &mut fauna);
    (world, flora, fauna)
}

/// Every founding count 0, by capacity, land as written, a check whenever made due, arrival
/// at once when ready, exactly the floor group.
fn empty_roster() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    cfg.founding.reference_land_m2 = 0.0;
    let a = &mut cfg.founding.arrival;
    a.mode = ArrivalMode::ByCapacity;
    a.hunter_take_share = SHARE;
    a.carcass_reserve = 0.0;
    a.sustain_days = 0.0;
    a.check_days = 1.0;
    a.fill = false;
    a.rearrive = false;
    cfg
}

/// Prey lineage `q`: breeding size `birth_frac · body_max`, floor `0.05 · body_max`, two
/// litters (or clutches) a year of `k` young each.
fn set_prey(cfg: &mut FaunaConfig, q: Founder, birth_frac: f64, k: u32) {
    let p = &mut cfg.founders[q.index()];
    assert!(p.pack.is_none() && p.larva.is_none(), "fixture: {q:?} breeds alone (no pack share, no larva)");
    let bm = p.core.body_max;
    p.core.body_min = 0.05 * bm;
    p.core.birth_body = birth_frac * bm;
    // A valid config: an egg or a newborn package must build a body of the new floor. The
    // hunter's yield counts adults' young and carcasses (`body_max`), never these costs.
    let floor = p.core.body_min;
    p.core.birth_cost = p.core.birth_cost.max(floor);
    let r = &mut p.core.reproduction;
    r.egg_organic = r.egg_organic.max(floor);
    r.breeds = true;
    r.litters_per_year = LITTERS;
    r.young_per_birth = k;
    r.clutch_size = k;
    r.clutch_max = k;
}

/// The Veilhound pending alone (one pack), needing a billionth of its usual, its table `prey`.
fn hound_config(prey: &[Founder]) -> FaunaConfig {
    let mut cfg = empty_roster();
    let vh = &mut cfg.founders[HOUND.index()];
    vh.founding_count = 1;
    vh.founding_per_world = true;
    vh.arrival_group = 1;
    vh.core.maintenance_per_s *= 1e-9;
    vh.motor_respiration_per_s *= 1e-9;
    vh.core.reproduction.breeds = false;
    vh.catch_bellwings = false;
    let h = vh.hunter.as_mut().expect("the Veilhound hunts");
    h.prey = [false; Founder::COUNT];
    for q in prey {
        h.prey[q.index()] = true;
    }
    h.prey_min_body_ratio = 0.0;
    // VH-PAIR-TAKEABLE: the arriving pair's window opened too, so every lineage on the table
    // counts whatever its grown size (a grown lanternjaw is too big for a pair).
    h.prey_max_ratio = 1e9;
    cfg
}

/// One grown body of `q`'s yearly yield to the hunter, worked by hand: `share · 2k · body_max`.
fn per_adult(cfg: &FaunaConfig, q: Founder, k: u32) -> f64 {
    SHARE * f64::from(LITTERS * k) * cfg.founder(q).core.body_max
}

/// Bodies of `q` at `frac` of its `body_max`, one per x in `xs` (z 2); each must stand.
fn place(world: &World, fauna: &mut Fauna, q: Founder, xs: impl IntoIterator<Item = i64>, frac: f64) {
    for x in xs {
        let stores = StartingStores { body: frac, reserve: 1.0 };
        assert!(fauna.apply(world, Command::IntroduceFounder { x, z: 2, founder: q, stores, heading_rad: 0.0 }), "fixture: {q:?} placed at x {x}");
    }
}

/// One buried lanternjaw clutch on the support face under column `x` (z 3).
fn bury(world: &World, fauna: &mut Fauna, x: i64) {
    let site = cubarium_voxel_flora::highest_support(&world.view(), x, 3).expect("fixture: ground under the column");
    assert!(fauna.apply(world, Command::BuryClutch { site, lineage: LANTERNJAW, eggs: 2 }), "fixture: a clutch buried at x {x}");
}

fn bodies_of(fauna: &Fauna, f: Founder) -> usize {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).count()
}

/// Make a check due now and run it.
fn check_now(world: &World, flora: &mut Flora, fauna: &mut Fauna) -> arrival::Checked {
    fauna.arrivals_mut().next_check_s = Some(arrival::now_s(world));
    arrival::check(world, flora, fauna)
}

fn close(a: f64, want: f64) -> bool {
    (a - want).abs() <= 1e-12 * want.abs()
}

/// The hound's fixture: pending, nothing of its table or itself standing yet.
fn assert_fresh(fauna: &Fauna, prey: &[Founder]) {
    assert_eq!(fauna.arrivals().of(HOUND).state, ArrivalState::Pending, "fixture: the Veilhound waits");
    for f in prey.iter().chain([&HOUND]) {
        assert_eq!(bodies_of(fauna, *f), 0, "fixture: no {f:?} founded");
    }
}

/// **Young alone yield nothing however many; clutches add nothing.** 24 frondgrazers and 4
/// lanternjaws at 0.3 of `body_max` (breeding size 0.5), and three lanternjaw clutches: the
/// supply is exactly 0 and the hound stays pending with no body. Counted as adults those
/// young would yield `24 · ½ · 6 · b` a year, many times the cut-down need. Control: one
/// grown frondgrazer added makes the supply exactly its one-adult yield and the hound ready,
/// so the need is small enough that any counted young would have admitted it.
#[test]
fn young_alone_yield_nothing_however_many_and_clutches_add_nothing() {
    let prey = [GRAZER, LANTERNJAW];
    let mut cfg = hound_config(&prey);
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    set_prey(&mut cfg, LANTERNJAW, 0.5, 2);
    let (world, mut flora, mut fauna) = found(cfg.clone());
    assert_fresh(&fauna, &prey);
    place(&world, &mut fauna, GRAZER, (0..24).map(|k| 2 + 2 * k), 0.3);
    place(&world, &mut fauna, LANTERNJAW, [51, 53, 55, 57], 0.3);
    for x in [10, 20, 30] {
        bury(&world, &mut fauna, x);
    }
    assert_eq!(fauna.view().clutches.iter().filter(|c| c.lineage == LANTERNJAW).count(), 6, "fixture: 3 clutches of 2 eggs");

    let out = check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(HOUND);
    assert_eq!(r.supply_kg_yr, 0.0, "young and clutches yielded {r:?}");
    assert!(r.need_kg_yr > 0.0 && r.need_kg_yr.is_finite(), "{r:?}");
    assert!(24.0 * per_adult(&cfg, GRAZER, 3) > 1e3 * r.need_kg_yr, "fixture: the young, counted, would carry it");
    assert_eq!((r.checks, r.ready_checks, r.state), (1, 0, ArrivalState::Pending), "{r:?}");
    assert!(out.arrived.is_empty());
    assert_eq!(bodies_of(&fauna, HOUND), 0);

    place(&world, &mut fauna, GRAZER, [60], 1.0);
    check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(HOUND);
    assert!(close(r.supply_kg_yr, per_adult(&cfg, GRAZER, 3)), "one adult among 24 young: {r:?} against {}", per_adult(&cfg, GRAZER, 3));
    assert_eq!(r.ready_checks, 1, "control: one adult carries the cut-down hound: {r:?}");
}

/// **Adults yield exactly `share × Σ prey_yield`, worked by hand.** Three grown frondgrazers
/// (3 young a litter, 2 litters: 6 a year) and two grown littershredders (2 a litter: 4 a
/// year): supply `½ · (3 · 6 · b_g + 2 · 4 · b_s)`.
#[test]
fn adults_yield_exactly_the_share_of_their_lineages_summed_yield() {
    let prey = [GRAZER, SHREDDER];
    let mut cfg = hound_config(&prey);
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    set_prey(&mut cfg, SHREDDER, 0.5, 2);
    let (world, mut flora, mut fauna) = found(cfg.clone());
    assert_fresh(&fauna, &prey);
    place(&world, &mut fauna, GRAZER, [4, 8, 12], 1.0);
    place(&world, &mut fauna, SHREDDER, [30, 34], 0.75);
    check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(HOUND);
    let b_g = cfg.founder(GRAZER).core.body_max;
    let b_s = cfg.founder(SHREDDER).core.body_max;
    let want = 0.5 * (3.0 * 6.0 * b_g + 2.0 * 4.0 * b_s);
    assert!(close(r.supply_kg_yr, want), "supply {} against {want}: {r:?}", r.supply_kg_yr);
}

/// **A mixed population counts only its adults.** Frondgrazers: 2 grown and 5 young;
/// lanternjaws: 1 grown, 3 young and two buried clutches. Supply `½ · (2 · 6 · b_g + 1 · 4 ·
/// b_j)`; every living body counted would give `½ · (7 · 6 · b_g + 4 · 4 · b_j)`.
#[test]
fn a_mixed_population_counts_only_its_adults() {
    let prey = [GRAZER, LANTERNJAW];
    let mut cfg = hound_config(&prey);
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    set_prey(&mut cfg, LANTERNJAW, 0.5, 2);
    let (world, mut flora, mut fauna) = found(cfg.clone());
    assert_fresh(&fauna, &prey);
    place(&world, &mut fauna, GRAZER, [4, 8], 1.0);
    place(&world, &mut fauna, GRAZER, [12, 14, 16, 18, 20], 0.2);
    place(&world, &mut fauna, LANTERNJAW, [40], 0.9);
    place(&world, &mut fauna, LANTERNJAW, [44, 46, 48], 0.4);
    bury(&world, &mut fauna, 30);
    bury(&world, &mut fauna, 34);
    check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(HOUND);
    let b_g = cfg.founder(GRAZER).core.body_max;
    let b_j = cfg.founder(LANTERNJAW).core.body_max;
    let want = 0.5 * (2.0 * 6.0 * b_g + 1.0 * 4.0 * b_j);
    assert!(close(r.supply_kg_yr, want), "supply {} against adults' {want}: {r:?}", r.supply_kg_yr);
}

/// **A body exactly at `birth_body` counts; one just below does not.** Breeding size half of
/// `body_max`. One frondgrazer at `0.5 · (1 − 10⁻⁹)` of it: supply 0. Then one at exactly
/// 0.5 (the very value of `birth_body`) beside it: supply one adult's yield, `½ · 6 · b`.
#[test]
fn a_body_exactly_at_birth_body_counts_and_one_just_below_does_not() {
    let prey = [GRAZER];
    let mut cfg = hound_config(&prey);
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    let birth_body = cfg.founder(GRAZER).core.birth_body;
    let (world, mut flora, mut fauna) = found(cfg.clone());
    assert_fresh(&fauna, &prey);
    place(&world, &mut fauna, GRAZER, [10], 0.5 * (1.0 - 1e-9));
    assert!(fauna.view().animals.iter().all(|a| a.founder != Some(GRAZER) || a.body < birth_body), "fixture: just below");
    check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(HOUND);
    assert_eq!((r.supply_kg_yr, r.ready_checks), (0.0, 0), "a body just under breeding size counted: {r:?}");

    place(&world, &mut fauna, GRAZER, [20], 0.5);
    let at = fauna.view().animals.iter().filter(|a| a.founder == Some(GRAZER) && a.body == birth_body).count();
    assert_eq!(at, 1, "fixture: one body exactly at birth_body {birth_body}");
    check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(HOUND);
    assert!(close(r.supply_kg_yr, per_adult(&cfg, GRAZER, 3)), "a body at breeding size: {r:?} against {}", per_adult(&cfg, GRAZER, 3));
}

/// **Each body is judged by its own lineage's `birth_body`, in body, not by size or a shared
/// fraction.** Frondgrazers breed at 0.3 of `body_max` with mass scale 4; littershredders at
/// 0.8 with mass scale ¼. One of each at 0.6 and a littershredder at 0.9: the frondgrazer
/// (0.6 ≥ 0.3) and the 0.9 shredder are adults, the 0.6 shredder is young. Supply
/// `½ · (6 · b_g + 4 · b_s)`. One fraction for every lineage (0.3 or 0.8), or size
/// (`body / mass_scale`) against `birth_body`, each gives another sum.
#[test]
fn each_body_is_judged_by_its_own_lineages_birth_body() {
    let prey = [GRAZER, SHREDDER];
    let mut cfg = hound_config(&prey);
    set_prey(&mut cfg, GRAZER, 0.3, 3);
    set_prey(&mut cfg, SHREDDER, 0.8, 2);
    cfg.founders[GRAZER.index()].mass_scale = 4.0;
    cfg.founders[SHREDDER.index()].mass_scale = 0.25;
    let (world, mut flora, mut fauna) = found(cfg.clone());
    assert_fresh(&fauna, &prey);
    place(&world, &mut fauna, GRAZER, [6], 0.6);
    place(&world, &mut fauna, SHREDDER, [20], 0.6);
    place(&world, &mut fauna, SHREDDER, [30], 0.9);
    check_now(&world, &mut flora, &mut fauna);
    let r = *fauna.arrivals().of(HOUND);
    let want = per_adult(&cfg, GRAZER, 3) + per_adult(&cfg, SHREDDER, 2);
    assert!(close(r.supply_kg_yr, want), "supply {} against {want}: {r:?}", r.supply_kg_yr);
}

/// **A hunter that has arrived is not un-arrived when its prey fall below breeding size.**
/// Re-arrival on. Three grown frondgrazers admit the hound (one pack arrives). The grown
/// prey are taken out and six young put in their place: at the next check the hound is still
/// arrived, at the same minute, with every body, nobody new arrives and it is not re-read.
#[test]
fn an_arrived_hunter_stays_arrived_when_its_prey_fall_below_breeding_size() {
    let prey = [GRAZER];
    let mut cfg = hound_config(&prey);
    cfg.founding.arrival.rearrive = true;
    set_prey(&mut cfg, GRAZER, 0.5, 3);
    let (world, mut flora, mut fauna) = found(cfg);
    assert_fresh(&fauna, &prey);
    place(&world, &mut fauna, GRAZER, [4, 8, 12], 1.0);
    check_now(&world, &mut flora, &mut fauna);
    let before = *fauna.arrivals().of(HOUND);
    let hounds = bodies_of(&fauna, HOUND);
    assert_eq!(before.state, ArrivalState::Arrived, "fixture: three grown prey admit the hound: {before:?}");
    assert!(hounds > 0 && hounds == before.arrived_bodies, "fixture: the pack stands ({hounds})");

    let ids: Vec<u64> = fauna.view().animals.iter().filter(|a| a.founder == Some(GRAZER)).map(|a| a.id).collect();
    for id in ids {
        fauna.remove_body(id).expect("a grown frondgrazer taken out");
    }
    place(&world, &mut fauna, GRAZER, [20, 22, 24, 26, 28, 30], 0.2);
    let out = check_now(&world, &mut flora, &mut fauna);
    let after = *fauna.arrivals().of(HOUND);
    assert_eq!(after.state, ArrivalState::Arrived, "un-arrived when its prey fell below breeding size: {after:?}");
    assert_eq!((after.arrived_s, after.arrived_bodies, after.checks), (before.arrived_s, before.arrived_bodies, before.checks), "{after:?}");
    assert!(out.arrived.is_empty(), "{:?}", out.arrived);
    assert_eq!(bodies_of(&fauna, HOUND), hounds);
}

/// **The re-arrival test still sees juveniles and clutches as "not gone".** Re-arrival on;
/// the lanternjaw arrived (opened so by hand), nothing else on the roster. With one young
/// lanternjaw (0.2 of `body_max`, breeding size 0.5) and no clutch, or one buried clutch and
/// no body, a check leaves it arrived; with neither (the control) the check puts it back on
/// the pending roster.
#[test]
fn rearrival_still_sees_juveniles_and_clutches_as_not_gone() {
    let after_a_check = |young: bool, clutch: bool| {
        let mut cfg = empty_roster();
        cfg.founding.arrival.rearrive = true;
        set_prey(&mut cfg, LANTERNJAW, 0.5, 2);
        let (world, mut flora, mut fauna) = found(cfg);
        assert_eq!(bodies_of(&fauna, LANTERNJAW), 0, "fixture: no lanternjaw founded");
        let groups: [(ArrivalState, usize); Founder::COUNT] =
            std::array::from_fn(|i| if Founder::ALL[i] == LANTERNJAW { (ArrivalState::Arrived, 1) } else { (ArrivalState::Off, 0) });
        arrival::open(&world, &flora, &mut fauna, groups, [1; Founder::COUNT]);
        assert_eq!(fauna.arrivals().of(LANTERNJAW).state, ArrivalState::Arrived, "fixture");
        if young {
            place(&world, &mut fauna, LANTERNJAW, [20], 0.2);
        }
        if clutch {
            bury(&world, &mut fauna, 30);
        }
        check_now(&world, &mut flora, &mut fauna);
        fauna.arrivals().of(LANTERNJAW).state
    };
    assert_eq!(after_a_check(true, false), ArrivalState::Arrived, "a living juvenile counted as gone");
    assert_eq!(after_a_check(false, true), ArrivalState::Arrived, "a buried clutch counted as gone");
    assert_eq!(after_a_check(false, false), ArrivalState::Pending, "control: a lineage with nothing left goes back on the roster");
}
