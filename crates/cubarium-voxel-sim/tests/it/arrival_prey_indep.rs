//! **ARRIVAL-TESTS-2 (independent pass): prey worth a hunter's while in arrival readiness,
//! small groups, and each lineage's own effort.** What the implementer's `arrival_tests.rs`
//! leaves open:
//!
//! - `arrival::prey_of` flips at the same minimums, just below and just above a prey's size
//!   ratio, as the strike and the Veilhound's target choice do (their side is
//!   `cubarium-voxel-fauna`'s `prey_min_indep_tests.rs`, the same prey and hunter, the same
//!   ratio from `body_max / mass_scale`); at minimum 0 every hunter's list is the table's, as
//!   before the knob; rescaling either lineage's demand changes nothing;
//! - a lineage whose every body is below the minimum adds nothing to readiness: many tiny
//!   prey and nothing else do not admit the pack hunter (against a control at minimum 0);
//! - a positive `arrival_group` is the group as written at any land scale; 0 is the founding
//!   count as the founding scaled it;
//! - a lineage's `arrival_effort` raises its own need monotonically and no other lineage's.
//!
//! Expectations come from the requirements and the rule's definition (size = `body /
//! mass_scale`), with every minimum, group and effort set by the case.

use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalMode, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::{arrival, habitat, scene};

const VH: Founder = Founder::Chorister;
const SP: Founder = Founder::Seedporter;
const BW: Founder = Founder::Bellwing;
const EPS: f64 = 1e-6;

fn adult_size(cfg: &FaunaConfig, f: Founder) -> f64 {
    let p = cfg.founder(f);
    p.core.body_max / p.mass_scale
}

fn set_min(cfg: &mut FaunaConfig, hunter: Founder, min: f64) {
    cfg.founders[hunter.index()].hunter.as_mut().expect("a hunter").prey_min_body_ratio = min;
}

fn found(cfg: FaunaConfig) -> (World, Flora, Fauna, habitat::Seeded) {
    let mut world = scene::authored(Config { width: 64, height: 24, depth: 6, ..Config::default() });
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(cfg);
    let seeded = habitat::seed(&mut world, &mut flora, &mut fauna);
    (world, flora, fauna, seeded)
}

/// Every founding count 0, the by-capacity mode by name.
fn empty_roster() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    cfg.founding.arrival.mode = ArrivalMode::ByCapacity;
    cfg
}

/// Make a check due now and run it.
fn check_now(world: &World, flora: &mut Flora, fauna: &mut Fauna) -> arrival::Checked {
    fauna.arrivals_mut().next_check_s = Some(arrival::now_s(world));
    arrival::check(world, flora, fauna)
}

// ------------------------------------------------------------------ requirements 1 and 2

/// **Arrival's prey list flips at the prey's size ratio, as the strike does, and ignores
/// demand scales.** The Veilhound's table opened to the seedporter alone; `r` = a grown
/// seedporter's size over the hound's adult size. At `r (1 − ε)` the seedporter is on its
/// list, at `r (1 + ε)` it is not. Rescaling the hound's or the seedporter's demand by 7 or
/// by a seventh (mass and body scale together, size unchanged) changes neither answer; a
/// rule read in mass would move the flip by that factor.
#[test]
fn arrivals_prey_list_flips_at_the_size_ratio_and_ignores_demand_scales() {
    let mut base = FaunaConfig::default();
    {
        let vh = &mut base.founders[VH.index()];
        vh.catch_bellwings = false;
        let h = vh.hunter.as_mut().expect("the Veilhound hunts");
        h.prey = [false; Founder::COUNT];
        h.prey[SP.index()] = true;
    }
    let r = adult_size(&base, SP) / adult_size(&base, VH);
    for (min, want) in [(0.0, true), (r * (1.0 - EPS), true), (r * (1.0 + EPS), false)] {
        let mut cfg = base.clone();
        set_min(&mut cfg, VH, min);
        assert_eq!(arrival::prey_of(&cfg, VH).contains(&SP), want, "minimum {min} against ratio {r}");
        for scaled in [VH, SP] {
            for k in [7.0, 1.0 / 7.0] {
                let mut c = cfg.clone();
                c.founders[scaled.index()].scale_mass(k);
                assert_ne!(c.founder(scaled).core.body_max, cfg.founder(scaled).core.body_max, "fixture: the demand moved");
                assert_eq!(arrival::prey_of(&c, VH).contains(&SP), want, "minimum {min}, {scaled:?}'s demand x{k}");
            }
        }
    }
}

/// **With the minimum at 0 nothing changes from before the knob**: every hunter's list is its
/// prey table less itself, plus the bellwing when it catches bellwings (the list as it was
/// read before the knob), compared as sets. (VH-PAIR-TAKEABLE: every window opened as well,
/// so the arriving group's size test leaves nothing out either.)
#[test]
fn with_no_minimum_every_hunters_prey_list_is_its_table() {
    let mut cfg = FaunaConfig::default();
    let hunters: Vec<Founder> = Founder::ALL.into_iter().filter(|f| cfg.founder(*f).hunter.is_some()).collect();
    assert!(hunters.len() >= 2, "fixture: several hunters {hunters:?}");
    for &f in &hunters {
        set_min(&mut cfg, f, 0.0);
        cfg.founders[f.index()].hunter.as_mut().expect("a hunter").prey_max_ratio = 1e9;
    }
    for f in hunters {
        let p = cfg.founder(f);
        let h = p.hunter.expect("a hunter");
        let mut want: Vec<Founder> = Founder::ALL.into_iter().filter(|q| h.prey[q.index()] && *q != f).collect();
        if p.catch_bellwings && !want.contains(&BW) {
            want.push(BW);
        }
        let mut got = arrival::prey_of(&cfg, f);
        want.sort_by_key(|q| q.index());
        got.sort_by_key(|q| q.index());
        assert_eq!(got, want, "{f:?}");
    }
}

// ------------------------------------------------------------------ requirement 4

/// The Veilhound pending alone (one pack, its group one pack) with a need cut a billionfold
/// and no young of its own, its table the bellwing alone; and `n` grown bellwings standing on
/// the founded world, no other body on its table. The Veilhound's roster record after one
/// check, and the bellwings standing.
fn hound_after_a_check_among_bellwings(min: f64, n: i64) -> (cubarium_voxel_fauna::arrival::ArrivalRecord, usize) {
    let mut cfg = empty_roster();
    cfg.founding.arrival.sustain_days = 0.0;
    let vh = &mut cfg.founders[VH.index()];
    vh.founding_count = 1;
    vh.arrival_group = 1;
    vh.core.maintenance_per_s *= 1e-9;
    vh.motor_respiration_per_s *= 1e-9;
    vh.core.reproduction.breeds = false;
    let h = vh.hunter.as_mut().expect("the Veilhound hunts");
    h.prey = [false; Founder::COUNT];
    h.prey[BW.index()] = true;
    h.prey_min_body_ratio = min;
    let (world, mut flora, mut fauna, _) = found(cfg);
    assert_eq!(fauna.arrivals().of(VH).state, ArrivalState::Pending, "fixture: the Veilhound waits");
    // The tree-guard colony (founded per host, not on the roster) may stand; it is not on the
    // hound's table, so only the bellwings placed below are prey.
    assert!(
        fauna.view().animals.iter().all(|a| a.founder != Some(BW) && a.founder != Some(VH)),
        "fixture: no bellwing or Veilhound at founding by capacity"
    );
    let depth = world.config().depth;
    for k in 0..n {
        let x = 1 + 2 * (k % 31);
        let z = 1 + (k / 31) as u32 % (depth - 2).max(1);
        fauna.apply(&world, Command::IntroduceFounder { x, z, founder: BW, stores: StartingStores::FULL, heading_rad: 0.0 });
    }
    let bellwings = fauna.view().animals.iter().filter(|a| a.founder == Some(BW)).count();
    check_now(&world, &mut flora, &mut fauna);
    (*fauna.arrivals().of(VH), bellwings)
}

/// **A lineage whose every body is below the minimum adds nothing, however many.** Many grown
/// bellwings and no larger prey: at minimum 0 (the control) their yield carries the cheap
/// Veilhound and it is ready at the check; at twice the bellwing's size ratio the same
/// bellwings yield it nothing (supply exactly 0), it is not ready, and it stays pending with
/// no body in the world.
#[test]
fn many_tiny_prey_and_no_large_prey_do_not_admit_the_veilhound() {
    let cfg = FaunaConfig::default();
    let r_bw = adult_size(&cfg, BW) / adult_size(&cfg, VH);
    let (control, n) = hound_after_a_check_among_bellwings(0.0, 60);
    // "A great many" is relative to the need: the control's bellwings yield at least a
    // thousand times what the cut-down hound needs (the world refuses some placements).
    assert!(n >= 10, "fixture: many bellwings stand ({n})");
    assert!(control.need_kg_yr > 0.0 && control.supply_kg_yr >= 1e3 * control.need_kg_yr, "control: {n} bellwings carry it many times over: {control:?}");
    assert_eq!(control.ready_checks, 1, "control: {control:?}");
    let (record, m) = hound_after_a_check_among_bellwings(2.0 * r_bw, 60);
    assert_eq!(m, n, "fixture: the same bellwings stand");
    assert_eq!(record.supply_kg_yr, 0.0, "{m} bellwings below the minimum yielded {record:?}");
    assert_eq!(record.ready_checks, 0, "{record:?}");
    assert_eq!(record.state, ArrivalState::Pending, "{record:?}");
    assert_eq!(record.arrived_bodies, 0);
}

// ------------------------------------------------------------------ requirement 5

/// **A positive `arrival_group` is used as given; 0 is the founding count as the founding
/// scaled it.** The frondgrazer founded 3 with group 0, the littershredder founded 3 with
/// group 5. On the same world with the founding table's reference land set to a quarter and
/// to four times the world's land (land scales 4 and ¼): the littershredder's group is 5 at
/// both, and the frondgrazer's is the scaled count the founding wanted (12 at scale 4, under
/// 3 at scale ¼), in bodies as well.
#[test]
fn a_positive_group_is_not_scaled_by_land_and_zero_is_the_scaled_founding_count() {
    let mut cfg = empty_roster();
    cfg.founders[Founder::Browser.index()].founding_count = 3;
    cfg.founders[Founder::Browser.index()].arrival_group = 0;
    cfg.founders[Founder::Blind.index()].founding_count = 3;
    cfg.founders[Founder::Blind.index()].arrival_group = 5;
    cfg.founding.reference_land_m2 = 0.0;
    let land = found(cfg.clone()).3.land_m2;
    assert!(land > 0.0, "fixture: the world has land");
    for (scale, grazer_check) in [(4.0, Some(12usize)), (0.25, None)] {
        let mut c = cfg.clone();
        c.founding.reference_land_m2 = land / scale;
        let (_, _, fauna, seeded) = found(c);
        assert!((seeded.land_scale - scale).abs() <= 1e-9 * scale, "fixture: land scale {} for {scale}", seeded.land_scale);
        let shredder = fauna.arrivals().of(Founder::Blind);
        assert_eq!(shredder.state, ArrivalState::Pending);
        assert_eq!(shredder.group, 5, "scale {scale}: a positive group is as written");
        assert_eq!(shredder.group_bodies, 5.0);
        let grazer = fauna.arrivals().of(Founder::Browser);
        let wanted = seeded.wanted[Founder::Browser.index()];
        assert_eq!(grazer.group, wanted, "scale {scale}: group 0 is the founding count the world would have placed");
        assert_eq!(grazer.group_bodies, wanted as f64);
        match grazer_check {
            Some(n) => assert_eq!(wanted, n, "3 founders at land scale 4"),
            None => assert!((1..3).contains(&wanted), "3 founders at land scale 1/4: {wanted}"),
        }
    }
}

// ------------------------------------------------------------------ requirement 6

/// **A lineage's `arrival_effort` raises its own need, monotonically, and no other
/// lineage's.** One founded world with the frondgrazer, the littershredder and the Veilhound
/// pending. The world's configs are swapped arm by arm and a check made due at the same
/// instant (no production between: every supply is 0, nothing arrives): the frondgrazer's
/// effort at 0, 0.3, 1 and 2.5 gives a strictly rising need for it and the others' needs
/// exactly as at the base; the Veilhound's effort raised does the same for it alone.
#[test]
fn a_lineages_effort_raises_its_own_need_and_no_other() {
    let mut cfg = empty_roster();
    for (f, n) in [(Founder::Browser, 3), (Founder::Blind, 2), (VH, 1)] {
        cfg.founders[f.index()].founding_count = n;
        cfg.founders[f.index()].arrival_group = n;
    }
    for f in [Founder::Browser, VH] {
        assert!(cfg.founder(f).motor_respiration_per_s > 0.0, "fixture: {f:?} pays to move");
    }
    let (world, mut flora, mut fauna, _) = found(cfg.clone());
    let lineages = [Founder::Browser, Founder::Blind, VH];
    for f in lineages {
        assert_eq!(fauna.arrivals().of(f).state, ArrivalState::Pending, "fixture: {f:?} waits");
    }
    let mut needs = |c: FaunaConfig| -> [f64; 3] {
        fauna.replace_config(c).expect("a valid config");
        let out = check_now(&world, &mut flora, &mut fauna);
        assert!(out.arrived.is_empty(), "nothing arrives with no production: {:?}", out.arrived);
        lineages.map(|f| fauna.arrivals().of(f).need_kg_yr)
    };
    let base = needs(cfg.clone());
    assert!(base.iter().all(|n| n.is_finite() && *n > 0.0), "{base:?}");
    let mut last = f64::NEG_INFINITY;
    for effort in [0.0, 0.3, 1.0, 2.5] {
        let mut c = cfg.clone();
        c.founders[Founder::Browser.index()].arrival_effort = effort;
        let got = needs(c);
        assert!(got[0] > last, "the frondgrazer's need at effort {effort} ({}) does not rise past {last}", got[0]);
        last = got[0];
        assert_eq!((got[1], got[2]), (base[1], base[2]), "the frondgrazer's effort {effort} moved another lineage's need");
    }
    let mut c = cfg.clone();
    c.founders[VH.index()].arrival_effort = cfg.founder(VH).arrival_effort + 1.0;
    let got = needs(c);
    assert!(got[2] > base[2], "the Veilhound's need {} does not rise past {}", got[2], base[2]);
    assert_eq!((got[0], got[1]), (base[0], base[1]), "the Veilhound's effort moved another lineage's need");
}
