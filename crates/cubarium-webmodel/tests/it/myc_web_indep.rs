//! MYC-WEBMODEL-TESTS (independent): the glowcap's zone pools in the closed loop
//! ([`Web::step`]): what the capgnawers take, and the whole web's mineral books with the seep.
//!
//! The rules (`design/glowcap-troops-plan-2026-12-14.md`, "What the capgnawers eat"; the
//! package's brief): capgnawers eat a troop's caps, and graze the mycelium up to
//! `graze_fraction` of what stands; in the web model a zone's caps go before its mycelium.
//! The seep is drip water from outside, bringing its tissue's mineral (`n_tissue` per unit)
//! into the books.
//!
//! Two zones of 100 hand-built faces each: a **dark** one (sky 0.02, darkness 1, no litter:
//! the seep feeds it) and a **lit** littered one (sky 0.8, darkness 0), each with mycelium in
//! several networks and a troop standing. Every knob the tests read is set here.

use cubarium_voxel_fauna::{Food, Founder};
use cubarium_voxel_flora::{FloraConfig, MyceliumConfig, Species};
use cubarium_webmodel::fauna::{Cohort, FaunaModel};
use cubarium_webmodel::flora::census::Face;
use cubarium_webmodel::flora::climate::DayModel;
use cubarium_webmodel::flora::config;
use cubarium_webmodel::flora::kernel::{Kernel, RunnerBox};
use cubarium_webmodel::flora::model::{Model, NS, Params, Weather};
use cubarium_webmodel::flora::zones::{self, Reading};
use cubarium_webmodel::web::{Web, start};

const FACES: u32 = 100;
const WET: f64 = 0.9;
const N_T: f64 = 0.02;

fn knobs() -> MyceliumConfig {
    MyceliumConfig {
        k_litter: 0.10,
        k_wood: 0.03,
        dark_capacity_per_m2: 1.0,
        growth_per_s: 0.004,
        upkeep_per_s: 2.0e-4,
        fruit_per_s: 3.5e-4,
        uptake_per_s: 0.012,
        food_yield: 0.4,
        seep_per_s: 0.01,
        spread_per_s: 8.0e-4,
        dry_below: 0.3,
        dry_death_per_s: 3.2e-4,
        sun_death_per_s: 0.003,
        over_death_per_s: 0.002,
        gone_per_m2: 5.0e-4,
        graze_fraction: 0.5,
        store_cap_share: 0.75,
        flush_wet: 0.6,
        flush_wet_s: 90.0,
        troop_min_kg: 0.012,
        troop_max_kg: 0.10,
        troop_rise_s: 120.0,
        troop_life_s: 720.0,
        troop_fade_s: 90.0,
        cap_dry_factor: 6.0,
        spore_tries: 4,
        spore_reach_m: 8.0,
        inoculum_kg: 1.5e-5,
        found_wet_min: 0.3,
        found_spacing_m: 2.0,
        found_radius_m: 0.5,
        troop_radius_m: [0.125, 0.6],
        cap_mass_kg: vec![0.0004, 0.003, 0.009, 0.067],
        size_counts: vec![1, 2, 4, 4],
    }
}

fn params() -> cubarium_voxel_sim::params::Params {
    cubarium_voxel_sim::params::Params::defaults()
}

fn flora_config(p: &cubarium_voxel_sim::params::Params, m: MyceliumConfig) -> FloraConfig {
    let mut fc = config::flora_of(p);
    fc.decomposition = 0.0;
    fc.wood_decomposition = 0.0;
    let g = fc.species_mut(Species::Glowcap);
    g.n_tissue = N_T;
    g.energy_density = 20.0;
    g.dark_sky_full = 0.1;
    g.dark_sky_max = 0.45;
    fc.mycelium = m;
    fc
}

/// The two zones' faces: the dark one's mycelium `dark_myc` a face in five networks and a
/// troop of `dark_caps` with a store of `dark_store`; the lit one's `lit_myc` a face on 0.02
/// kg of litter in four networks, a troop of `lit_caps`.
fn faces(fc: &FloraConfig, dark_myc: f64, dark_caps: f64, dark_store: f64, lit_myc: f64, lit_caps: f64) -> Vec<Face> {
    let gsc = fc.species(Species::Glowcap);
    let mut out = Vec::new();
    for x in 0..FACES {
        let mut f = Face::bare(x, 1, 0, 0.02, 0.05);
        f.darkness = gsc.darkness(f.sky);
        f.myc = dark_myc;
        f.net = 1 + x / 20;
        out.push(f);
        let mut f = Face::bare(x, 1, 1, 0.8, 0.05);
        f.darkness = gsc.darkness(f.sky);
        f.litter = 0.02;
        f.myc = lit_myc;
        f.net = 6 + x / 25;
        out.push(f);
    }
    out[0].troops = if dark_caps > 0.0 { 5 } else { 0 };
    out[0].caps = dark_caps;
    out[0].store = dark_store;
    out[1].troops = if lit_caps > 0.0 { 4 } else { 0 };
    out[1].caps = lit_caps;
    out
}

/// The plant half on `faces`, both zones' glowcap wetness held at `WET`, weather frozen.
fn model(fc: &FloraConfig, p: &cubarium_voxel_sim::params::Params, faces: &[Face]) -> (Model, usize, usize) {
    let mut z = zones::build(fc, &[faces.to_vec()]);
    assert_eq!(z.zones.len(), 2, "fixture: two zones");
    let at = |mu: f64| Reading { mu, available: mu, saturated: 0.0, stress_target: 0.0, gate: 1.0, mu_held: mu, stress_held: 0.0, available_held: mu };
    for zn in z.zones.iter_mut() {
        zn.weather = vec![[at(WET); NS]];
    }
    let nz = z.zones.len();
    let eye: Vec<Vec<f64>> = (0..nz).map(|i| (0..nz).map(|j| if i == j { 1.0 } else { 0.0 }).collect()).collect();
    let k = (0..NS).map(|_| Kernel { land: eye.clone(), lost: vec![0.0; nz] }).collect();
    let rb = (0..NS).map(|_| RunnerBox { faces: 8.0, same_zone: 1.0 }).collect();
    let mp = Params { weather: Weather::Frozen, ..Params::default() };
    let m = Model::new(fc.clone(), DayModel::of(&p.world, fc.upkeep_q10), z, k, rb, faces, 0.0, mp);
    let dark = (0..nz).find(|&i| m.zones.zones[i].darkness > 0.99).expect("fixture: a dark zone");
    let lit = (0..nz).find(|&i| m.zones.zones[i].darkness < 0.01).expect("fixture: a lit zone");
    (m, dark, lit)
}

/// The whole web: the plant half and `n` hungry capgnawers, the only lineage stepped.
fn web(p: &cubarium_voxel_sim::params::Params, flora: Model, n: f64) -> Web {
    let mut fauna = FaunaModel::new(p, start::closed_fits(), 1.0);
    for f in Founder::ALL {
        fauna.enabled[f.index()] = f == Founder::Capgnawer;
    }
    let core = p.fauna.founder(Founder::Capgnawer).core;
    fauna.add(Founder::Capgnawer, Cohort::new(n, core.body_max, 0.0));
    fauna.mineral = fauna.mineral_wanted();
    Web::new(flora, fauna)
}

/// **What the capgnawers take of caps and of mycelium is what leaves the pools, caps before
/// mycelium, mycelium never past `graze_fraction` of what stands** (closed loop).
///
/// The plant half's own glowcap flows are switched off by the knobs (no growth, no fruiting,
/// no flush or fade within the run, wet ground so no drying, capacity well over the
/// mycelium, the upkeep paid by the seep in the dark and the litter in the light), and the
/// test checks they stayed off, so every change in a zone's caps and mycelium over a
/// [`Web::step`] is a bite. Per step and per zone: the caps and mycelium that left equal, in
/// sum, what the capgnawers swallowed as cap tissue, what the loop booked and got, and what
/// the plant half booked as taken (the mycelium's part as `mycelium_taken`); mycelium leaves
/// a zone only once its caps are gone; and it never takes more than `graze_fraction` of the
/// mycelium standing before the bite. The lit zone's troop is a trace (1e-9 kg), so its first
/// bite takes the last caps and goes on into the mycelium; the dark zone's caps outlast the run.
#[test]
fn capgnawers_take_caps_before_mycelium_and_never_past_graze_fraction() {
    let p = params();
    let mut kn = knobs();
    kn.growth_per_s = 0.0;
    kn.fruit_per_s = 0.0;
    kn.flush_wet_s = 1e12;
    kn.troop_life_s = 1e12;
    kn.k_litter = 10.0;
    let gf = kn.graze_fraction;
    let fc = flora_config(&p, kn);
    let (m, dark, lit) = model(&fc, &p, &faces(&fc, 1e-5, 1e-3, 0.0, 5e-6, 1e-9));
    for zi in [dark, lit] {
        let zs = &m.z[zi];
        let zn = &m.zones.zones[zi];
        let k = fc.mycelium.capacity(zs.litter, zs.dead_wood, zn.darkness, zn.area * fc.voxel_m * fc.voxel_m);
        assert!(zs.fungus.myc.organic < 0.5 * k, "fixture: zone {zi} well under its capacity");
        assert!(zs.fungus.caps.organic > 0.0 && zs.fungus.troop.is_some(), "fixture: zone {zi} has a troop");
    }
    let mut w = web(&p, m, 2000.0);
    let cg = Founder::Capgnawer.index();
    let glow = Species::Glowcap.index();
    let cap_food = Food::CapTissue.index();
    let mut eaten = [[0.0f64; 2]; 2];
    for step in 0..60 {
        let before: Vec<(f64, f64)> = w.flora.z.iter().map(|z| (z.fungus.caps.organic, z.fungus.myc.organic)).collect();
        let swallowed0 = w.fauna.ledger[cg].swallowed[cap_food];
        let (booked0, got0) = (w.ledger.booked.foliage[glow], w.ledger.got.foliage[glow]);
        let (taken0, mt0) = (w.flora.c.taken.foliage[glow], w.flora.c.mycelium_taken);
        w.step();
        let (mut caps_out, mut myc_out) = (0.0, 0.0);
        for zi in [dark, lit] {
            let f = &w.flora.z[zi].fungus;
            let (c0, m0) = before[zi];
            let (dc, dm) = (c0 - f.caps.organic, m0 - f.myc.organic);
            assert!(dc >= -1e-15 && dm >= -1e-15, "step {step} zone {zi}: the pools only fall ({dc}, {dm})");
            if dm > 1e-15 {
                assert!(f.caps.organic <= 1e-15, "step {step} zone {zi}: mycelium eaten ({dm}) while {} of caps stand", f.caps.organic);
            }
            assert!(dm <= gf * m0 * (1.0 + 1e-12) + 1e-15, "step {step} zone {zi}: grazed {dm} of {m0}, over graze_fraction {gf}");
            eaten[usize::from(zi == lit)][0] += dc;
            eaten[usize::from(zi == lit)][1] += dm;
            caps_out += dc;
            myc_out += dm;
        }
        let swallowed = w.fauna.ledger[cg].swallowed[cap_food] - swallowed0;
        let booked = w.ledger.booked.foliage[glow] - booked0;
        let got = w.ledger.got.foliage[glow] - got0;
        let taken = w.flora.c.taken.foliage[glow] - taken0;
        let out = caps_out + myc_out;
        let tol = 1e-12 * out.max(1e-6);
        assert!((swallowed - out).abs() <= tol, "step {step}: capgnawers swallowed {swallowed} of cap tissue, {out} left the pools");
        assert!((booked - out).abs() <= tol && (got - out).abs() <= tol, "step {step}: the loop booked {booked}, got {got}, {out} left");
        assert!((taken - out).abs() <= tol, "step {step}: the plant half booked {taken} taken, {out} left");
        assert!(((w.flora.c.mycelium_taken - mt0) - myc_out).abs() <= tol, "step {step}: mycelium_taken {} vs {myc_out} left", w.flora.c.mycelium_taken - mt0);
    }
    let c = &w.flora.c;
    assert!(c.myc_grown == 0.0 && c.myc_respired == 0.0 && c.myc_to_litter == 0.0 && c.caps_built == 0.0 && c.caps_to_litter <= 1e-15, "fixture: the plant half's own glowcap flows stayed off: {} {} {} {} {}", c.myc_grown, c.myc_respired, c.myc_to_litter, c.caps_built, c.caps_to_litter);
    let [[dark_caps, dark_myc], [lit_caps, lit_myc]] = eaten;
    assert!(dark_caps > 0.0 && w.flora.z[dark].fungus.caps.organic > 0.0 && dark_myc == 0.0, "fixture: in the dark zone the bites took caps only ({dark_caps}, {dark_myc})");
    assert!(lit_caps > 0.0 && lit_myc > 0.0, "fixture: in the lit zone the bites took the last caps and then mycelium ({lit_caps}, {lit_myc})");
    // The ceiling: the closed loop's own take ([`Model::take_from`], what `Web::step` calls)
    // asked for far more than stands takes every cap and exactly `graze_fraction` of the
    // mycelium, zone by zone. (In the loop above the animals' bites stay far under it.)
    let before: Vec<(f64, f64)> = w.flora.z.iter().map(|z| (z.fungus.caps.organic, z.fungus.myc.organic)).collect();
    let mt0 = w.flora.c.mycelium_taken;
    let mut take = cubarium_webmodel::exchange::Take::default();
    take.foliage[glow] = 10.0 * w.flora.offer().foliage[glow];
    let (got, _) = w.flora.take_from(&take);
    let mut want = 0.0;
    for zi in [dark, lit] {
        let f = &w.flora.z[zi].fungus;
        let (c0, m0) = before[zi];
        assert!(f.caps.organic <= 1e-15, "zone {zi}: every cap taken, {} left", f.caps.organic);
        assert!(((m0 - f.myc.organic) - gf * m0).abs() <= 1e-12 * m0, "zone {zi}: took {} of {m0} mycelium, graze_fraction {gf}", m0 - f.myc.organic);
        want += c0 + gf * m0;
    }
    assert!((got.foliage[glow] - want).abs() <= 1e-12 * want, "the take got {}, the ceiling is {want}", got.foliage[glow]);
    let myc_ceiling: f64 = [dark, lit].iter().map(|&zi| gf * before[zi].1).sum();
    assert!(((w.flora.c.mycelium_taken - mt0) - myc_ceiling).abs() <= 1e-12 * myc_ceiling, "mycelium_taken at the ceiling");
}

/// **The whole web's mineral books close over a day with a dark zone** (the seep's mineral
/// in): with the glowcap live (growth, fruiting, a flush, the seep in the dark, the litter in
/// the light) and capgnawers eating it, the mineral held by both halves stays within 1e-9 of
/// `start + seep_mineral (+ the hold lever, off)`, and the plant half's own mineral books
/// (`start − out in bites + back in returns + seep`) close too. The seep's mineral over the
/// day is checked to be thousands of times the tolerance, so books that left it out would
/// fail.
#[test]
fn the_whole_web_mineral_books_close_over_a_day_with_the_seep() {
    let p = params();
    let fc = flora_config(&p, knobs());
    let c = &fc.mycelium;
    // The dark pool at a fifth of its capacity, its store a little short of its cap.
    let a_dark = f64::from(FACES) * fc.voxel_m * fc.voxel_m;
    let m_dark = 0.2 * c.capacity(0.0, 0.0, 1.0, a_dark);
    let store = 0.9 * 5.0 * c.store_cap(m_dark / 5.0);
    let (m, dark, _) = model(&fc, &p, &faces(&fc, m_dark / f64::from(FACES), 0.0, store, 0.0005, 0.005));
    let mut w = web(&p, m, 50.0);
    let steps = (w.day_s() / w.flora.p.dt).round() as usize;
    assert!(steps > 10, "fixture: a day is {steps} steps");
    for _ in 0..steps {
        w.step();
    }
    let cl = w.closure();
    let fl = &w.flora.c;
    let tol = 1e-9 * cl.mineral_held.abs();
    assert!(fl.seep_mineral > 1e3 * tol, "fixture: the seep brought mineral ({}) well over the tolerance {tol}", fl.seep_mineral);
    assert!((fl.seep_mineral - N_T * fl.seep).abs() <= 1e-12 * fl.seep_mineral, "the seep's mineral is n_tissue of its organic");
    assert!(fl.caps_built > 0.0 && fl.myc_grown > 0.0 && fl.mycelium_taken > 0.0 && fl.taken_mineral > 0.0, "fixture: a flush, growth and grazing ({} {} {} {})", fl.caps_built, fl.myc_grown, fl.mycelium_taken, fl.taken_mineral);
    assert!(w.flora.z[dark].fungus.flushes > 0, "fixture: the dark zone flushed");
    assert!((cl.mineral_held - cl.mineral_expected).abs() <= tol, "whole web mineral: held {} vs books {} (residual {:.3e}, seep {})", cl.mineral_held, cl.mineral_expected, cl.mineral_held - cl.mineral_expected, fl.seep_mineral);
    assert!(cl.flora_mineral_gap.abs() <= tol, "the plant half's mineral books: gap {:.3e}", cl.flora_mineral_gap);
}
