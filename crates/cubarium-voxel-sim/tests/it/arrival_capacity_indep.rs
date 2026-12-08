//! **ARRIVAL-TESTS (independent pass): arrival by capacity.** A lineage arrives when the level
//! below can carry its smallest viable group (Wrysk, 2026-12-03). These tests cover what the
//! implementer's `arrival_tests.rs` leaves open: the default mode through the app's own
//! parameters, the check as a state machine over world days (flow not stock, the sustain
//! wait and its reset, no top-ups, re-arrival), the knobs' directions, the mouth band split,
//! the check wired into `Sim::step`, and a save taken while lineages are pending.
//!
//! Most cases drive [`arrival::check`] by hand on a founded world: the world clock is moved
//! on a day at a time (`World::advance_tick`, nothing else steps) and the plant layer's
//! production over the day is set through the roster's meter, so each check's readiness is
//! a hand-worked number. The litter-eater (code `Blind`) is used for that because litter is
//! not split by mouth band: its supply is exactly `share × litter grown × year / day`.

use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Food, Founder, TICK_HZ};
use cubarium_voxel_flora::{Flora, Species};
use cubarium_voxel_sim::{arrival, habitat, saved, scene, Sim, SimConfig};

const SHREDDER: Founder = Founder::Blind;

fn small_world() -> World {
    scene::authored(Config { width: 64, height: 24, depth: 6, ..Config::default() })
}

fn found(cfg: FaunaConfig) -> (World, Flora, Fauna, habitat::Seeded) {
    let mut world = small_world();
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(cfg);
    let seeded = habitat::seed(&mut world, &mut flora, &mut fauna);
    (world, flora, fauna, seeded)
}

fn bodies_of(fauna: &Fauna, f: Founder) -> usize {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).count()
}

fn day_s(world: &World) -> f64 {
    world.config().ecology_clocks().day_s
}

/// Hand-set costs for the litter-eater, so its yearly need is hand-worked: upkeep `M` per kg a
/// second awake and asleep alike (`sleep_upkeep` 1), no movement cost, no young, litter kept at
/// 0.5, a fifth of every bite spilt. One body then swallows `M·b·Y / 0.5` a year and takes
/// that over 0.8 off the ground: the group of `G` needs `2.5·G·M·b·Y`.
const M: f64 = 1e-6;
const LITTER_YIELD: f64 = 0.5;
const SPILL: f64 = 0.2;

/// A config with only the litter-eater on the roster, its group `group` bodies.
fn shredder_config(group: usize, share: f64, sustain_days: f64, rearrive: bool) -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    let p = &mut cfg.founders[SHREDDER.index()];
    p.founding_count = 1;
    p.arrival_group = group;
    p.core.maintenance_per_s = M;
    p.motor_respiration_per_s = 0.0;
    p.sleep_upkeep = 1.0;
    p.core.reproduction.breeds = false;
    p.yield_by_food = [0.0; Food::COUNT];
    p.yield_by_food[Food::Litter.index()] = LITTER_YIELD;
    p.bite_spill_fraction = SPILL;
    let a = &mut cfg.founding.arrival;
    a.mode = cubarium_voxel_fauna::ArrivalMode::ByCapacity;
    a.plant_take_share = share;
    a.sustain_days = sustain_days;
    a.check_days = 1.0;
    a.rearrive = rearrive;
    cfg
}

/// The litter grown in one day at which a group of `group` at `share` is exactly carried:
/// `share · δ · Y / D = 2.5 · G · M · b · Y`, so `δ* = 2.5 · G · M · b · D / share`.
fn threshold(cfg: &FaunaConfig, group: usize, share: f64, day: f64) -> f64 {
    let b = cfg.founder(SHREDDER).core.body_max;
    2.5 * group as f64 * M * b * day / share
}

/// Move the world clock on one day and make the day's production `litter` kg of litter and
/// nothing else (every other counter as it stood a day ago), then run the check.
fn check_after_a_day(world: &mut World, flora: &mut Flora, fauna: &mut Fauna, litter: f64) -> arrival::Checked {
    let day = day_s(world);
    let ticks = (day * f64::from(TICK_HZ)).round() as u64;
    for _ in 0..ticks {
        world.advance_tick();
    }
    let now = arrival::now_s(world);
    assert!(fauna.arrivals().due(now), "a check is due a day after the last");
    let mut m = arrival::meter_now(flora, now - day);
    m.litter -= litter;
    fauna.arrivals_mut().meter = m;
    arrival::check(world, flora, fauna)
}

/// The day (counted from founding) at which the litter-eater arrives when day `k` grows
/// `k · step` of litter, or `None` within `days`.
fn arrival_day(cfg: FaunaConfig, step: f64, days: u32) -> Option<u32> {
    let (mut world, mut flora, mut fauna, _) = found(cfg);
    assert_eq!(fauna.arrivals().of(SHREDDER).state, ArrivalState::Pending, "fixture: the litter-eater waits");
    for k in 1..=days {
        let out = check_after_a_day(&mut world, &mut flora, &mut fauna, f64::from(k) * step);
        if out.arrived.iter().any(|(f, _)| *f == SHREDDER) {
            return Some(k);
        }
    }
    None
}

// ------------------------------------------------------------------ requirement 1

/// **The default mode founds no roster lineage; at founding places them as before.** The
/// app's own parameters (`Params::defaults()`, the mode left as shipped): every lineage the
/// founding would place is pending with no body or egg in the world. The same parameters in
/// the at-founding mode place every one of those lineages at minute 0 and open no roster: the
/// rimling as soil eggs and young (its stocks, never bodies), the skewgaze as a pair when a
/// free crowned vaulttree is open (RS-ARRIVAL).
#[test]
fn the_default_parameters_found_no_roster_lineage_and_at_founding_places_them() {
    let defaults = cubarium_voxel_sim::params::Params::defaults().fauna;
    let (_, _, by, seeded_by) = found(defaults.clone());
    let mut at_cfg = defaults;
    at_cfg.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
    let (at_world, at_flora, at, seeded_at) = found(at_cfg);
    let roster: Vec<Founder> =
        Founder::ALL.into_iter().filter(|f| by.arrivals().of(*f).state != ArrivalState::Off).collect();
    assert!(!roster.is_empty(), "fixture: the default parameters found some animal lineage");
    for f in &roster {
        assert_eq!(by.arrivals().of(*f).state, ArrivalState::Pending, "{f:?}");
        assert_eq!(bodies_of(&by, *f), 0, "{f:?} has bodies at world creation in the default mode");
        assert_eq!(by.view().clutches.iter().filter(|c| c.lineage == *f).count(), 0, "{f:?} has eggs at world creation");
        assert!(seeded_by.wanted[f.index()] > 0);
    }
    assert!(!at.arrivals().on(), "the at-founding mode opens no roster");
    for f in &roster {
        // The skewgaze (RS-ARRIVAL) is founded only as one pair at a free crowned vaulttree:
        // both birds where such a site is open at minute 0, else neither and no free site
        // left (none yet: not a refusal).
        if *f == Founder::Skewgaze {
            let birds = bodies_of(&at, *f);
            let free = cubarium_voxel_fauna::skewgaze::arrival_site(&at, &at_world, &at_flora).is_some();
            assert!(birds == 2 || (birds == 0 && !free), "{birds} skewgazes at minute 0, a free nest site: {free}");
            continue;
        }
        // A counted lineage (the rimling) is present as its stocks, never as bodies.
        let counted = if at.config().founder(*f).counted() {
            let s = at.view().rimling_stocks();
            usize::from(s.eggs > 0 || s.young > 0.0 || s.adults > 0)
        } else {
            0
        };
        let present = bodies_of(&at, *f) + at.view().clutches.iter().filter(|c| c.lineage == *f).count() + counted;
        assert!(present > 0, "{f:?} is not present at minute 0 in the at-founding mode: {:?}", seeded_at.founders);
    }
}

// ------------------------------------------------------------------ requirement 2

/// **Readiness compares `share × yearly flow` with the group's yearly take, hand-worked.**
/// Group 4 at a fifth: day 1 grows 0.98 of the litter that carries it (not ready), day 2
/// 1.02 of it (ready; sustain 0, so it arrives). The recorded supply and need are the hand
/// figures: supply `0.2 · δ · Y / D`, need `2.5 · 4 · M · b · Y`.
#[test]
fn a_plant_eater_arrives_once_a_share_of_the_days_growth_covers_its_groups_take() {
    let cfg = shredder_config(4, 0.2, 0.0, false);
    let (mut world, mut flora, mut fauna, _) = found(cfg.clone());
    let day = day_s(&world);
    let year = world.config().ecology_clocks().bio_year_s;
    let star = threshold(&cfg, 4, 0.2, day);
    let b = cfg.founder(SHREDDER).core.body_max;
    let close = |a: f64, e: f64| (a - e).abs() <= 1e-6 * e.abs();

    let out = check_after_a_day(&mut world, &mut flora, &mut fauna, 0.98 * star);
    let r = *fauna.arrivals().of(SHREDDER);
    assert!(out.arrived.is_empty(), "arrived on 98 % of its need: {r:?}");
    assert_eq!(r.state, ArrivalState::Pending);
    assert!(close(r.supply_kg_yr, 0.2 * 0.98 * star * year / day), "supply {r:?}");
    assert!(close(r.need_kg_yr, 2.5 * 4.0 * M * b * year), "need {r:?}");

    let out = check_after_a_day(&mut world, &mut flora, &mut fauna, 1.02 * star);
    let r = *fauna.arrivals().of(SHREDDER);
    assert_eq!(r.state, ArrivalState::Arrived, "102 % of its need: {r:?}");
    assert!(out.arrived.iter().any(|(f, n)| *f == SHREDDER && *n > 0), "{:?}", out.arrived);
    assert_eq!(bodies_of(&fauna, SHREDDER), r.arrived_bodies);
}

/// **A large standing stock that does not grow admits no plant-eater.** The founded world
/// stands with leaf on its plants; three days pass in which no counter moves. A frondgrazer
/// whose costs are cut a billionfold and which may take all of the flow still never arrives,
/// and its supply is zero: standing stock is not production.
#[test]
fn standing_leaf_that_does_not_grow_admits_no_plant_eater() {
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    let g = &mut cfg.founders[Founder::Browser.index()];
    g.founding_count = 2;
    g.core.maintenance_per_s *= 1e-9;
    g.motor_respiration_per_s *= 1e-9;
    g.core.reproduction.breeds = false;
    cfg.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::ByCapacity;
    cfg.founding.arrival.plant_take_share = 1.0;
    cfg.founding.arrival.sustain_days = 0.0;
    let (mut world, mut flora, mut fauna, _) = found(cfg);
    let standing: f64 = flora.view().stands.iter().map(|s| s.foliage).sum();
    assert!(standing > 0.0, "fixture: the plants stand in leaf ({standing})");
    for _ in 0..3 {
        let out = check_after_a_day(&mut world, &mut flora, &mut fauna, 0.0);
        assert!(out.arrived.is_empty());
    }
    let r = fauna.arrivals().of(Founder::Browser);
    assert_eq!(r.state, ArrivalState::Pending, "{r:?}");
    assert_eq!(r.supply_kg_yr, 0.0, "standing leaf counted as production: {r:?}");
    assert_eq!((r.checks, r.ready_checks), (3, 0));
    assert_eq!(bodies_of(&fauna, Founder::Browser), 0);
}

// ------------------------------------------------------------------ requirement 3

/// **Readiness must hold for the sustain time; a check that is not ready resets the wait.**
/// Sustain two days, a check a day: ready, ready, not ready, ready, ready, ready. A wait not
/// reset at day 3 would end at day 4; reset, the group cannot arrive before day 5 (two days
/// after the failed check) and must by day 6 (ready at days 4, 5 and 6).
#[test]
fn readiness_must_hold_for_the_sustain_time_and_a_failed_check_resets_the_wait() {
    let cfg = shredder_config(3, 0.2, 2.0, false);
    let (mut world, mut flora, mut fauna, _) = found(cfg.clone());
    let day = day_s(&world);
    let founded = fauna.arrivals().founded_s;
    let plenty = 10.0 * threshold(&cfg, 3, 0.2, day);
    for (k, grown) in [plenty, plenty, 0.0, plenty, plenty].into_iter().enumerate() {
        check_after_a_day(&mut world, &mut flora, &mut fauna, grown);
        let r = fauna.arrivals().of(SHREDDER);
        assert_eq!(r.state, ArrivalState::Pending, "arrived at day {}: {r:?}", k + 1);
        assert_eq!(bodies_of(&fauna, SHREDDER), 0);
        if k == 2 {
            assert_eq!(r.ready_since_s, None, "the failed check did not reset the wait: {r:?}");
        }
    }
    check_after_a_day(&mut world, &mut flora, &mut fauna, plenty);
    let r = *fauna.arrivals().of(SHREDDER);
    assert_eq!(r.state, ArrivalState::Arrived, "ready for days 4 to 6: {r:?}");
    let at = (r.arrived_s.unwrap() - founded) / day;
    assert!((5.0 - 1e-9..=6.0 + 1e-9).contains(&at), "arrived on day {at}");
}

// ------------------------------------------------------------------ requirement 5

/// **After arrival nothing is topped up; with re-arrival off a lineage that died out stays
/// gone.** Arrived on day 1 (sustain 0); day 2 is as ready and brings no one more. Every body
/// is then taken out: days 3 and 4 are ready and nothing comes back.
#[test]
fn an_arrived_lineage_is_not_topped_up_and_without_rearrival_stays_gone() {
    let cfg = shredder_config(3, 0.2, 0.0, false);
    let (mut world, mut flora, mut fauna, _) = found(cfg.clone());
    let plenty = 10.0 * threshold(&cfg, 3, 0.2, day_s(&world));
    check_after_a_day(&mut world, &mut flora, &mut fauna, plenty);
    let n = bodies_of(&fauna, SHREDDER);
    assert!(n > 0, "fixture: the group arrived");
    let out = check_after_a_day(&mut world, &mut flora, &mut fauna, plenty);
    assert!(out.arrived.is_empty(), "topped up: {:?}", out.arrived);
    assert_eq!(bodies_of(&fauna, SHREDDER), n);
    remove_all(&mut fauna, SHREDDER);
    for _ in 0..2 {
        let out = check_after_a_day(&mut world, &mut flora, &mut fauna, plenty);
        assert!(out.arrived.is_empty(), "came back with re-arrival off: {:?}", out.arrived);
    }
    assert_eq!(bodies_of(&fauna, SHREDDER), 0);
    assert_eq!(fauna.arrivals().of(SHREDDER).state, ArrivalState::Arrived);
}

/// **With re-arrival on, a lineage that died out is pending again and must pass readiness
/// again.** Sustain one day: ready days 1 and 2, it arrives on day 2. All bodies taken out.
/// Day 3 ready: pending, nobody yet (its wait starts over). Day 4 not ready: the wait resets.
/// Days 5 and 6 ready: back on day 6, not before.
#[test]
fn with_rearrival_a_lineage_that_died_out_waits_and_passes_readiness_again() {
    let cfg = shredder_config(3, 0.2, 1.0, true);
    let (mut world, mut flora, mut fauna, _) = found(cfg.clone());
    let plenty = 10.0 * threshold(&cfg, 3, 0.2, day_s(&world));
    check_after_a_day(&mut world, &mut flora, &mut fauna, plenty);
    assert_eq!(bodies_of(&fauna, SHREDDER), 0, "sustain one day: not on the first ready check");
    check_after_a_day(&mut world, &mut flora, &mut fauna, plenty);
    assert!(bodies_of(&fauna, SHREDDER) > 0, "fixture: arrived on day 2");
    remove_all(&mut fauna, SHREDDER);
    for (day, grown) in [(3, plenty), (4, 0.0), (5, plenty)] {
        let out = check_after_a_day(&mut world, &mut flora, &mut fauna, grown);
        let r = fauna.arrivals().of(SHREDDER);
        assert!(out.arrived.is_empty(), "back on day {day} without a sustained readiness: {r:?}");
        assert_eq!(r.state, ArrivalState::Pending, "day {day}: {r:?}");
        assert_eq!(bodies_of(&fauna, SHREDDER), 0);
    }
    let out = check_after_a_day(&mut world, &mut flora, &mut fauna, plenty);
    assert!(out.arrived.iter().any(|(f, n)| *f == SHREDDER && *n > 0), "not back on day 6: {:?}", fauna.arrivals().of(SHREDDER));
    assert_eq!(fauna.arrivals().of(SHREDDER).state, ArrivalState::Arrived);
}

fn remove_all(fauna: &mut Fauna, f: Founder) {
    let ids: Vec<u64> = fauna.view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.id).collect();
    for id in ids {
        fauna.remove_body(id).expect("the body is removed");
    }
    assert_eq!(bodies_of(fauna, f), 0);
}

// ------------------------------------------------------------------ requirement 8

/// **The knobs move arrival in their stated directions.** Day `k` grows `k × 0.4 δ*` of
/// litter, `δ*` the litter that carries a group of 4 at a fifth. By hand: the base (group 4,
/// a fifth, sustain 0) is first ready on day 3 (`1.2 δ*`); twice the share or half the group
/// halves what it needs, ready on day 2 (`0.8 δ* = 1.6×` its own); a group of 6 needs
/// `1.5 δ*`, day 4; sustain one day arrives a day after first ready, day 4.
#[test]
fn a_larger_share_or_smaller_group_arrives_sooner_and_a_longer_sustain_later() {
    let base_cfg = shredder_config(4, 0.2, 0.0, false);
    let day = day_s(&small_world());
    let step = 0.4 * threshold(&base_cfg, 4, 0.2, day);
    let base = arrival_day(base_cfg, step, 8);
    let more_share = arrival_day(shredder_config(4, 0.4, 0.0, false), step, 8);
    let smaller = arrival_day(shredder_config(2, 0.2, 0.0, false), step, 8);
    let larger = arrival_day(shredder_config(6, 0.2, 0.0, false), step, 8);
    let longer = arrival_day(shredder_config(4, 0.2, 1.0, false), step, 8);
    assert_eq!(base, Some(3), "base");
    assert_eq!(more_share, Some(2), "twice the take share");
    assert_eq!(smaller, Some(2), "half the group");
    assert_eq!(larger, Some(4), "a group of 6");
    assert_eq!(longer, Some(4), "sustain one day");
}

// ------------------------------------------------------------------ requirement 6

/// **Only the leaf inside the mouth band counts, a straddling crown by its share inside.**
/// On the founded scene, the frondgrazer's band is set by hand (adult height 1 m, band
/// fractions in metres): a band over everything counts all of every species (share 1), one
/// far above every crown counts none, and two bands that split the layers at one height
/// between them count each species exactly once (shares add to 1) — a crown counted whole
/// when any of it is inside would add to more, one counted only when all inside to less.
/// The split height is chosen inside a crown that has leaf in two layers, so at least one
/// species is split strictly.
#[test]
fn leaf_outside_the_mouth_band_does_not_count_and_a_straddling_crown_counts_its_share() {
    let (world, flora, fauna, _) = found(shredder_config(1, 0.2, 0.0, false));
    let v = world.config().voxel_m;
    let fv = flora.view();
    let base_phys = *fauna.config().founder(Founder::Browser);
    let banded = |floor_m: f64, ceiling_m: f64| {
        let mut p = base_phys;
        p.adult_height_m = 1.0;
        p.mouth_floor_fraction = floor_m;
        p.mouth_ceiling_fraction = ceiling_m;
        arrival::band_shares(&fv, &p, v)
    };
    // A crown of an accepted species with leaf capacity in two or more cells.
    let straddler = fv
        .stands
        .iter()
        .filter(|s| base_phys.diet.accepts(fv.config.species(s.species).trophic))
        .find_map(|s| {
            let cells: Vec<i64> = fv.layers(s).filter(|l| l.capacity - l.floor > 0.0).map(|l| l.cell).collect();
            let lo = *cells.iter().min()?;
            (cells.iter().any(|&c| c > lo)).then_some((s.species, lo - (i64::from(s.site.y) + 1) + 1))
        });
    let (split_species, k) = straddler.expect("fixture: some crown has leaf in two layers");
    let all = banded(0.0, 1_000.0);
    let none = banded(900.0, 1_000.0);
    // Layers base..base+k-1, then base+k and up.
    let low = banded(0.0, (k as f64 - 0.5) * v);
    let high = banded((k as f64 + 0.5) * v, 1_000.0);
    for s in Species::ALL {
        let i = s.index();
        assert_eq!(none[i], 0.0, "{s:?}: leaf far above the band counted");
        if all[i] == 0.0 {
            assert_eq!((low[i], high[i]), (0.0, 0.0), "{s:?}");
            continue;
        }
        assert!((all[i] - 1.0).abs() < 1e-12, "{s:?}: a band over everything counts {}", all[i]);
        assert!((low[i] + high[i] - 1.0).abs() < 1e-9, "{s:?}: split bands count {} + {}", low[i], high[i]);
    }
    let i = split_species.index();
    assert!(low[i] > 0.0 && low[i] < 1.0, "{split_species:?}: the straddling crown is not split ({})", low[i]);
}

// ------------------------------------------------------------- requirements 4 and 2 (live)

/// A run's roster: a cheap frondgrazer that becomes ready within the first check, a
/// litter-eater whose group no small world could carry (a billion bodies each spending its
/// own body a second), and one Veilhound pack. Checks every 0.01 day, sustain two of them.
fn live_config() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    let g = &mut cfg.founders[Founder::Browser.index()];
    g.founding_count = 3;
    g.core.maintenance_per_s *= 1e-6;
    g.motor_respiration_per_s *= 1e-6;
    let s = &mut cfg.founders[SHREDDER.index()];
    s.founding_count = 1;
    s.arrival_group = 1_000_000_000;
    s.core.maintenance_per_s = 1.0;
    cfg.founders[Founder::Chorister.index()].founding_count = 1;
    let a = &mut cfg.founding.arrival;
    a.mode = cubarium_voxel_fauna::ArrivalMode::ByCapacity;
    a.check_days = 0.01;
    a.sustain_days = 0.02;
    a.plant_take_share = 1.0;
    cfg
}

fn live_sim(cfg: FaunaConfig) -> Sim {
    let (world, flora, fauna, _) = found(cfg);
    Sim::ambient(world, flora, fauna, SimConfig::with_threads(1))
}

/// **In a plain run the check runs itself; a lineage never ready never arrives and is
/// reported pending; a hunter reads its living prey.** 1,500 ticks (about ten checks) of
/// `Sim::step` with nothing forced: the frondgrazer arrives on its own; the litter-eater is
/// read at every check, never ready, has no body, no arrival minute and stays pending; at
/// the first check after the frondgrazers arrive (one of them taken out first, so the living
/// count differs from the group and the founding count), the Veilhound's supply is its take
/// share of the frondgrazers' yearly yield (count × young a year × carcass).
///
/// ARRIVAL-ADULTS (independent pass): the count is the frondgrazers at breeding size (body at
/// or above `birth_body`), the `n_adults` of `pyramid::prey_yield`, not every living body.
/// This test first counted living bodies and still passed only because the group arrives at
/// `arrival_body` (full grown) and no young is born before that check; it now counts adults,
/// the rule's expectation, and keeps the living count for the take-one-out fixture.
#[test]
fn in_a_plain_run_checks_run_themselves_and_a_lineage_never_ready_stays_pending() {
    let cfg = live_config();
    let hound = cfg.founder(Founder::Chorister);
    assert!(hound.hunter.as_ref().is_some_and(|h| h.prey[Founder::Browser.index()]), "fixture: the Veilhound hunts frondgrazers");
    let mut sim = live_sim(cfg.clone());
    let clocks = sim.world().config().ecology_clocks();
    let b = arrival::budget(Founder::Browser, cfg.founder(Founder::Browser), &clocks, &cfg.founding.arrival);
    let birth_body = cfg.founder(Founder::Browser).core.birth_body;
    let mut hound_read: Option<(usize, usize, f64)> = None;
    let mut taken_out = false;
    for _ in 0..1_500 {
        let grazers_arrived = sim.fauna().arrivals().of(Founder::Browser).state == ArrivalState::Arrived;
        if grazers_arrived && !taken_out {
            sim.with_layers_mut(|_, _, fauna| {
                let id = fauna.view().animals.iter().find(|a| a.founder == Some(Founder::Browser)).map(|a| a.id).unwrap();
                fauna.remove_body(id).expect("a frondgrazer is taken out");
            });
            taken_out = true;
        }
        let due = sim.fauna().arrivals().due(arrival::now_s(sim.world()));
        let grazers = bodies_of(sim.fauna(), Founder::Browser);
        let grown = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Browser) && a.body >= birth_body).count();
        sim.step();
        if due && grazers_arrived && hound_read.is_none() {
            hound_read = Some((grazers, grown, sim.fauna().arrivals().of(Founder::Chorister).supply_kg_yr));
        }
    }
    let roster = sim.fauna().arrivals().clone();
    let grazer = roster.of(Founder::Browser);
    assert_eq!(grazer.state, ArrivalState::Arrived, "the frondgrazer did not arrive in a plain run: {grazer:?}");
    assert!(roster.arrival_minute(Founder::Browser).is_some());
    let never = roster.of(SHREDDER);
    assert_eq!(never.state, ArrivalState::Pending, "{never:?}");
    assert!(never.checks >= 8, "the check did not run every 0.01 day: {never:?}");
    assert_eq!(never.ready_checks, 0, "{never:?}");
    assert_eq!(roster.arrival_minute(SHREDDER), None);
    assert_eq!(bodies_of(sim.fauna(), SHREDDER), 0);
    let (n, adults, supply) = hound_read.expect("a check ran after the frondgrazers arrived");
    let group = roster.of(Founder::Browser).arrived_bodies;
    assert!(n > 0 && n + 1 == group, "fixture: one of the {group} arrived frondgrazers was taken out before that check ({n} stood)");
    assert!(adults > 0, "fixture: some frondgrazer is grown at that check ({adults} of {n})");
    let want = cfg.founding.arrival.hunter_take_share * adults as f64 * b.young * b.carcass;
    assert!(want > 0.0, "fixture: frondgrazers breed");
    assert!((supply - want).abs() <= 1e-9 * want, "hunter supply {supply} against {want} from {adults} grown prey of {n} living");
}

// ------------------------------------------------------------------ requirement 7

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn bytes(sim: &Sim) -> Bytes {
    (sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save())
}

/// **A save taken while a lineage is pending and part-way through its wait continues to the
/// same arrivals.** The uninterrupted run is saved at the first tick the frondgrazer is ready
/// but still waiting (its `ready_since` set); the save is read back as the sim reads a save
/// and stepped to the same tick. Every lineage's state, arrival minute, bodies and checks
/// agree, and the frondgrazer arrives after the save.
#[test]
fn a_save_taken_while_pending_continues_to_the_same_arrivals_at_the_same_minutes() {
    let cfg = live_config();
    let total = 800usize;
    let mut a = live_sim(cfg);
    let mut kept: Option<(usize, Bytes, Option<f64>)> = None;
    for t in 1..=total {
        a.step();
        let r = a.fauna().arrivals().of(Founder::Browser);
        if kept.is_none() && r.state == ArrivalState::Pending && r.ready_since_s.is_some() {
            kept = Some((t, bytes(&a), r.ready_since_s));
        }
    }
    let (at, b, waiting_since) = kept.expect("fixture: the frondgrazer was ready and waiting at some tick");
    let (world, flora, fauna) = saved::decode(&b.0, &b.1, &b.2, &[]).expect("the save reads");
    assert_eq!(fauna.arrivals().of(Founder::Browser).ready_since_s, waiting_since, "the wait is saved");
    let mut loaded = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    for _ in at + 1..=total {
        loaded.step();
    }
    assert_eq!(loaded.world().tick(), a.world().tick());
    let (want, got) = (a.fauna().arrivals(), loaded.fauna().arrivals());
    let arrived_after = want.of(Founder::Browser).arrived_s.expect("fixture: the frondgrazer arrived in the run");
    assert!(arrived_after > arrival::now_s(&World::load(&b.0).unwrap()), "fixture: it arrived after the save");
    for f in Founder::ALL {
        let (w, g) = (want.of(f), got.of(f));
        assert_eq!(
            (g.state, want.arrival_minute(f) == got.arrival_minute(f), g.arrived_bodies, g.checks, g.ready_checks),
            (w.state, true, w.arrived_bodies, w.checks, w.ready_checks),
            "{f:?}: loaded {:?} against uninterrupted {:?}",
            g,
            w
        );
    }
}

/// **A save of a fauna schema this build no longer reads is refused cleanly**: the same layer's
/// bytes tagged one schema before the oldest read (SAVE-103: 102) are an error that names both
/// schemas, not a panic or a silent load; tagged
/// with the current schema they read (so the refusal is the tag's, not damaged bytes).
#[test]
fn a_save_of_the_previous_fauna_schema_is_refused_cleanly() {
    let (_, _, fauna, _) = found(live_config());
    let bytes = fauna.save();
    let current = cubarium_voxel_fauna::SCHEMA;
    let same = cubarium_voxel::statecodec::retag(&bytes, current).expect("a named envelope");
    saved::decode_fauna(&same).expect("the current schema reads");
    // SAVE-103: 103 reads since 2026-12-08; the schema before the oldest read is refused.
    let refused = cubarium_voxel_fauna::READS[0] - 1;
    let old = cubarium_voxel::statecodec::retag(&bytes, refused).expect("a named envelope");
    let err = match saved::decode_fauna(&old) {
        Ok(_) => panic!("a schema {refused} save loaded"),
        Err(e) => format!("{e:#}"),
    };
    assert!(
        err.contains(&refused.to_string()) && err.contains(&current.to_string()),
        "the refusal does not name the schemas: {err}"
    );
}
