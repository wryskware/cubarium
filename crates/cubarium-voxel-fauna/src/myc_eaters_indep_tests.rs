//! **MYC-PAIR-TESTS, package 2 (independent)**: capgnawers eat glowcap troops and the hidden
//! mycelium (`design/glowcap-troops-plan-2026-12-14.md`, "What the capgnawers eat").
//!
//! Expectations come from the plan and hand-worked numbers, not from the code's output:
//!
//! 1. A capgnawer smells a troop from off its footprint (the troop's caps the only fungal
//!    source) and eats from it.
//! 2. A bite on any face the troop covers takes from the troop's one cap pool, books cap tissue
//!    at the pool's own mineral and energy ratios, and both layers' books close.
//! 3. A mycelium bite takes at most `graze_fraction` of the face's mycelium.
//! 4. No cap bite across a ledge, either way up.
//! 5. An egg needs edible mycelium within `egg_fungus_radius_m`; caps alone do not qualify.
//! 6. A troop's light is lit only while it holds caps (one per troop, at its site).
//! 7. Two hungry capgnawers on one troop in one tick take what it holds and no more, and the
//!    result is the same on one thread and eight.
//! 8. A network id freed by death and reused: the old meal and light do not reach the new one.
//!
//! A child of `step`, beside the capgnawer's own tests, so a case reaches the layer's fields.

use super::predation_fixture::*;
use crate::{Diet, EggSite, Fauna, FaunaConfig, Food, Founder, Pose, Reproduction, StartingStores, DT};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{CapDraw, Deposit, DepositKind, Flora, FloraConfig, Site};

const GNAWER: Founder = Founder::Capgnawer;

// ------------------------------------------------------------------ shared fixtures

/// Every cap the flora draws now.
fn drawn(flora: &Flora) -> Vec<CapDraw> {
    let mut out = Vec::new();
    flora.view().troop_caps(&mut out);
    out
}

/// A capgnawer config whose every bite is at most `bite` kg of cap tissue: one food, an empty
/// stomach, a bite linear in body, no diminishing-stock taper and no spill.
fn biter(bite: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[GNAWER.index()];
    p.diet = Diet::only(Food::CapTissue);
    p.gut.s0 = 0.0;
    p.gut.stomach_k = 1.0;
    p.gut.mass_exponent = 1.0;
    p.gut.bite_per_body_s = bite / (p.core.body_max * GNAWER.manifest().controller_period_s);
    p.core.bite_half_stock = 0.0;
    p.bite_spill_fraction = 0.0;
    c
}

/// A grown capgnawer standing still on `site` (centred on it, at its surface), facing
/// `heading`, feeding when `feed`.
fn gnawer_on(fauna: &mut Fauna, world: &World, site: Site, heading: f64, feed: bool) -> u64 {
    let id = introduce(fauna, world, GNAWER, StartingStores { body: 1.0, reserve: 0.0 });
    stand_on(fauna, id, site, heading);
    drive(fauna, id, 0.0, feed);
    id
}

fn stand_on(fauna: &mut Fauna, id: u64, site: Site, heading: f64) {
    let mut a = animal_mut(fauna, id);
    a.pose = Pose {
        x: (f64::from(site.x) + 0.5) * VOXEL_M,
        z: (f64::from(site.z) + 0.5) * VOXEL_M,
        heading_rad: heading,
        y_m: crate::surface_m(site.y, VOXEL_M),
    };
    a.site = site;
}

fn cap_bites(fauna: &Fauna) -> u64 {
    fauna.ledger.bites_by_food[Food::CapTissue.index()]
}

/// Step until the capgnawers' cap-tissue bites reach `n`, at most `max` ticks; the tick.
fn until_bites(fauna: &mut Fauna, world: &World, flora: &mut Flora, n: u64, max: u32, threads: usize) -> Option<u32> {
    for t in 1..=max {
        fauna.step_with(world, flora, threads);
        if cap_bites(fauna) >= n {
            return Some(t);
        }
    }
    None
}

#[track_caller]
fn near(what: &str, got: f64, want: f64) {
    // Sums of a few products of kg-scale numbers: a few ulps at the scale of the larger.
    let tol = 1e-12 * want.abs().max(got.abs()).max(1e-9);
    assert!((got - want).abs() <= tol, "{what}: got {got:e}, want {want:e}");
}

/// Both layers' books close, and what left the flora as consumed entered the fauna as eaten.
#[track_caller]
fn books(fauna: &Fauna, flora: &Flora, when: &str) {
    own_books(fauna, flora, when);
    let (f, l) = (flora.view().ledger, &fauna.ledger);
    near(&format!("{when}: organic across"), l.eaten_organic_in, f.consumed_organic_out);
    near(&format!("{when}: mineral across"), l.eaten_mineral_in, f.consumed_mineral_out);
    near(&format!("{when}: energy across"), l.eaten_energy_in, f.consumed_energy_out);
}

/// Each layer's own books close.
#[track_caller]
fn own_books(fauna: &Fauna, flora: &Flora, when: &str) {
    assert_closes(fauna, when);
    let v = flora.view();
    for (held, expected, what) in [
        (v.organic(), v.ledger.expected_organic(), "organic"),
        (v.mineral(), v.ledger.expected_mineral(), "mineral"),
        (v.energy(), v.ledger.expected_energy(), "energy"),
    ] {
        assert!((held - expected).abs() <= 1e-10 * held.abs().max(1.0), "{when}: flora {what} holds {held}, expects {expected}");
    }
}

fn litter(flora: &mut Flora, site: Site, organic: f64) {
    assert!(flora.deposit(site, Deposit { kind: DepositKind::Litter, organic, mineral: 0.02 * organic, energy: 2.0 * organic }));
}

/// A flora whose glowcap tissue has round ratios, so a parcel's mineral and energy are hand
/// numbers: `n_tissue` 0.1, `energy_density` 4.
fn round_flora(mut fc: FloraConfig) -> Flora {
    fc.glowcap.n_tissue = 0.1;
    fc.glowcap.energy_density = 4.0;
    Flora::new(fc)
}

// ------------------------------------------------------------------ 1. found by scent

/// The capgnawer's `Chem(fungal)` reading at body `id`.
fn chem(fauna: &Fauna, id: u64, world: &World, flora: &Flora, senses: &mut crate::Senses) -> f64 {
    let i = fauna.animals().iter().position(|a| a.id == id).expect("alive");
    let manifest = fauna.config().manifest(GNAWER);
    let m = *manifest.modules.iter().find(|m| m.name == "Chem(fungal)").expect("the fungal chem");
    let obs = crate::body::observation(fauna, i, &world.view(), &flora.view(), &manifest, Some(senses), None);
    obs[m.offset]
}

/// **A capgnawer finds a troop by scent from off its footprint.** The healthiest troop (several
/// caps over about a metre) with no edible mycelium anywhere (`graze_fraction` 0), so its caps
/// are the only fungal source and the only food. A hungry young capgnawer starts 1.5 m west of
/// the troop's westmost cap and two rows to the side, its light sense off. It reads the scent
/// over its gate at the start, reaches a face the troop covers and eats: every kg it ate came
/// out of the troop's cap pool.
#[test]
fn a_capgnawer_smells_a_troop_from_off_its_footprint_and_eats_from_its_pool() {
    let world = clock_off(53);
    let mut fc = FloraConfig::default();
    fc.mycelium.graze_fraction = 0.0;
    let mut flora = Flora::new(fc);
    let centre = Site { x: 30, y: SURFACE_Y, z: 6 };
    let peak = flora.config().mycelium.troop_max_kg;
    let net = flora.seed_troop(&world, centre, 1e-3, peak).expect("fixture: a troop");
    let caps = drawn(&flora);
    assert!(caps.len() >= 3, "fixture: a troop of several caps, not {}", caps.len());
    let west = caps.iter().map(|c| c.site.x).min().unwrap();
    let (x0, z0) = ((f64::from(west) + 0.5) * VOXEL_M - 1.5, 4.5 * VOXEL_M);
    for c in &caps {
        let (cx, cz) = ((f64::from(c.site.x) + 0.5) * VOXEL_M, (f64::from(c.site.z) + 0.5) * VOXEL_M);
        assert!((cx - x0).hypot(cz - z0) >= 1.5 - 1e-9, "fixture: cap {:?} within 1.5 m of the start", c.site);
    }

    let mut c = FaunaConfig::default();
    c.cue.fungal_half_life_s = 300.0;
    c.founders[GNAWER.index()].senses.light_m = 0.0;
    let gate = c.teachers.chem_response_gate;
    let teachers = c.teachers;
    let mut fauna = Fauna::new(c);
    let core = fauna.config().founders[GNAWER.index()].core;
    let id = introduce(&mut fauna, &world, GNAWER, StartingStores { body: core.body_min / core.body_max, reserve: 0.3 });
    place(&mut fauna, id, x0, z0, EAST);
    let start = animal(&fauna, id).site;
    assert_eq!(flora.view().troop_at(start), None, "the start is off the footprint");
    assert!(fauna.set_controller(id, crate::controller::heuristic(GNAWER, teachers)));
    let mut senses = crate::Senses::with_cue(fauna.config().cue);
    for _ in 0..(8.0 * 300.0 / crate::senses::UPDATE_S).ceil() as usize {
        senses.update(&world.view(), &flora.view());
    }
    let q = chem(&fauna, id, &world, &flora, &mut senses);
    assert!(q > gate, "the troop's scent at the start reads {q}, the gate is {gate}");

    let mut bit = None;
    for t in 1..=900u32 {
        fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
        if cap_bites(&fauna) > 0 {
            bit = Some(t);
            break;
        }
    }
    let at = animal(&fauna, id).site;
    assert!(bit.is_some(), "no bite in 900 ticks: from {start:?} to {at:?}, troop at {centre:?}");
    assert!(caps.iter().any(|c| c.site == at), "it ate standing on {at:?}, a face the troop covers");
    let f = flora.view().ledger;
    let taken = peak - flora.view().edible_caps(net);
    assert!(taken > 0.0);
    near("caps booked taken", f.caps_taken, taken);
    assert_eq!(f.myc_taken, 0.0, "no mycelium is edible here");
    near("cap tissue eaten", fauna.ledger.eaten_by_food[Food::CapTissue.index()], taken);
    books(&fauna, &flora, "after the walk");
}

// ------------------------------------------------------------------ 2. any covered face

/// **A bite on any face the troop covers takes from the troop's one pool.** For each cap of
/// the healthiest troop, a fresh grown capgnawer standing on that cap's face bites once (at
/// most a fifth of the troop, so every bite is caps alone). The troop's pool falls by what it
/// ate, booked `caps_taken` and as cap tissue, with the pool's own mineral (0.1 kg/kg) and
/// energy (4 per kg); the mycelium under the troop's site is untouched; both books close.
#[test]
fn a_bite_on_any_covered_face_takes_from_the_troops_one_pool() {
    let centre = Site { x: 20, y: SURFACE_Y, z: 6 };
    let world = clock_off(59);
    let probe = {
        let mut f = round_flora(FloraConfig::default());
        let peak = f.config().mycelium.troop_max_kg;
        f.seed_troop(&world, centre, 2e-3, peak).unwrap();
        drawn(&f)
    };
    assert!(probe.len() >= 3, "fixture: a troop of several caps");
    assert!(probe.iter().any(|c| c.site != centre), "fixture: caps off the troop's site");
    for cap in &probe {
        let mut flora = round_flora(FloraConfig::default());
        let peak = flora.config().mycelium.troop_max_kg;
        let net = flora.seed_troop(&world, centre, 2e-3, peak).unwrap();
        let myc0 = flora.view().ground_at(centre).unwrap().myc;
        let bite = 0.2 * peak;
        let mut fauna = Fauna::new(biter(bite));
        gnawer_on(&mut fauna, &world, cap.site, EAST, true);
        assert!(until_bites(&mut fauna, &world, &mut flora, 1, 40, 1).is_some(), "no bite on the cap at {:?}", cap.site);
        assert_eq!(cap_bites(&fauna), 1);
        let d = peak - flora.view().edible_caps(net);
        assert!(d > 0.0 && d <= bite * (1.0 + 1e-12), "on {:?}: took {d} with a bite of {bite}", cap.site);
        let f = flora.view().ledger;
        near("caps_taken", f.caps_taken, d);
        assert_eq!(f.myc_taken, 0.0, "on {:?}: caps alone", cap.site);
        assert_eq!(flora.view().ground_at(centre).unwrap().myc, myc0);
        let l = &fauna.ledger;
        near("cap tissue eaten", l.eaten_by_food[Food::CapTissue.index()], d);
        near("cap tissue by the capgnawer", l.eaten_by_founder_food[GNAWER.index()][Food::CapTissue.index()], d);
        assert_eq!(l.eaten_mycelium_by_founder[GNAWER.index()], 0.0);
        near("mineral eaten", l.eaten_mineral_in, 0.1 * d);
        near("energy eaten", l.eaten_energy_in, 4.0 * d);
        books(&fauna, &flora, &format!("a bite on {:?}", cap.site));
    }
}

// ------------------------------------------------------------------ 3. graze_fraction

/// **A mycelium bite takes at most `graze_fraction` of the face.** One face founded with
/// mycelium and no troop: litter 0.04 kg at `k_litter` 0.1 holds 4 g; `graze_fraction` 0.25
/// lets a grazer reach 1 g. A bite ten times that takes exactly 1 g and leaves 3 g, the face
/// still its network's; a bite of a tenth of the face's mycelium takes no more than itself.
#[test]
fn a_mycelium_bite_stops_at_graze_fraction() {
    let world = clock_off(61);
    let site = Site { x: 20, y: SURFACE_Y, z: 6 };
    let (litter_kg, k, f) = (0.04, 0.1, 0.25);
    let m = k * litter_kg;
    for (bite, want) in [(10.0 * m, f * m), (0.1 * m, 0.1 * m)] {
        let mut fc = FloraConfig::default();
        fc.mycelium.k_litter = k;
        fc.mycelium.k_wood = 0.0;
        fc.mycelium.dark_capacity_per_m2 = 0.0;
        fc.mycelium.found_radius_m = 0.0;
        fc.mycelium.graze_fraction = f;
        let mut flora = round_flora(fc);
        litter(&mut flora, site, litter_kg);
        let net = flora.found_network(&world, site).expect("fixture: a network on the littered face");
        near("fixture: the face at capacity", flora.view().ground_at(site).unwrap().myc, m);
        assert!(flora.view().troops().next().is_none(), "fixture: no troop");
        let mut fauna = Fauna::new(biter(bite));
        gnawer_on(&mut fauna, &world, site, EAST, true);
        assert!(until_bites(&mut fauna, &world, &mut flora, 1, 40, 1).is_some(), "no bite on the mycelium");
        assert_eq!(cap_bites(&fauna), 1);
        let g = flora.view().ground_at(site).unwrap();
        let taken = m - g.myc;
        if bite > f * m {
            near("taken: the graze share", taken, want);
            near("left", g.myc, (1.0 - f) * m);
        } else {
            // Upkeep may shrink the body before its bite: the bite is an upper bound.
            assert!(taken > 0.0 && taken <= want * (1.0 + 1e-12), "took {taken} with a bite of {want}");
        }
        assert_eq!(g.net, net, "a grazed face stays its network's");
        near("myc_taken", flora.view().ledger.myc_taken, taken);
        near("mycelium eaten", fauna.ledger.eaten_mycelium_by_founder[GNAWER.index()], taken);
        near("as cap tissue", fauna.ledger.eaten_by_food[Food::CapTissue.index()], taken);
        near("mineral eaten", fauna.ledger.eaten_mineral_in, 0.1 * taken);
        assert_eq!(flora.view().ledger.caps_taken, 0.0);
        books(&fauna, &flora, "a mycelium bite");
    }
}

// ------------------------------------------------------------------ 4. no bite across a ledge

/// The plain with a terrace: columns `x >= 21` one row higher (their support face `y = 3`).
fn terrace(seed: u64) -> World {
    let mut w = clock_off(seed);
    let (width, depth) = (w.config().width, w.config().depth);
    for z in 0..depth {
        for x in 21..i64::from(width) {
            w.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y + 1, z, material: Material::Soil });
        }
    }
    w
}

/// **No bite across a ledge.** A one-cap troop (a 45 cm cap's mass alone, of explicit sizes)
/// beside a one-row terrace. A hungry capgnawer on the other level's neighbouring face, facing
/// the cap, eats nothing in 40 ticks, cap below or cap above; one standing on the cap's own
/// face eats (the fixture can feed).
#[test]
fn no_cap_bite_across_a_ledge_either_way_up() {
    let low = Site { x: 20, y: SURFACE_Y, z: 6 };
    let high = Site { x: 21, y: SURFACE_Y + 1, z: 6 };
    // (troop's face, where the capgnawer stands, its heading, whether it may eat)
    for (cap, stand, heading, eats) in [
        (low, high, WEST, false),
        (high, low, EAST, false),
        (low, low, EAST, true),
        (high, high, WEST, true),
    ] {
        let world = terrace(67);
        let mut fc = FloraConfig::default();
        fc.mycelium.cap_mass_kg = vec![0.001, 0.002, 0.004, 0.008];
        fc.mycelium.size_counts = vec![1, 2, 4, 4];
        fc.mycelium.graze_fraction = 0.0;
        let mut flora = Flora::new(fc);
        let net = flora.seed_troop(&world, cap, 1e-3, 0.008).expect("fixture: a troop");
        let caps = drawn(&flora);
        assert_eq!(caps.iter().map(|c| c.site).collect::<Vec<_>>(), vec![cap], "fixture: one cap on the troop's face");
        let mut fauna = Fauna::new(biter(0.002));
        let id = gnawer_on(&mut fauna, &world, stand, heading, true);
        let bit = until_bites(&mut fauna, &world, &mut flora, 1, 40, 1).is_some();
        assert_eq!(animal(&fauna, id).site, stand, "fixture: it stood still");
        assert_eq!(bit, eats, "cap on {cap:?}, capgnawer on {stand:?}: bit {bit}");
        if !eats {
            assert_eq!(flora.view().edible_caps(net), 0.008, "the troop across the ledge is whole");
            assert_eq!(flora.view().ledger.caps_taken, 0.0);
        }
    }
}

// ------------------------------------------------------------------ 5. eggs at edible mycelium

fn egg_rule(egg: f64, floor: f64, radius_m: f64) -> Reproduction {
    Reproduction {
        surplus_floor: floor,
        surplus_hold_s: DT,
        birth_interval_s: 1000.0 * DT,
        clutch_size: 1,
        clutch_max: 2,
        egg_organic: egg,
        incubation_s: 1000.0 * DT,
        nest_radius_m: 0.0,
        clutch_hold_max_s: 0.0,
        egg_fungus_radius_m: radius_m,
        ..Reproduction::EGGS_PLACEHOLDER
    }
}

/// Whether a ready capgnawer standing on `at` lays in one tick, eggs within `radius_m` of
/// edible mycelium.
fn lays_on(world: &World, flora: &mut Flora, at: Site, radius_m: f64) -> bool {
    let core = FaunaConfig::default().founders[GNAWER.index()].core;
    let (egg, floor) = (core.body_min, 0.05 * core.body_max);
    let mut c = FaunaConfig::default();
    for p in c.founders.iter_mut() {
        p.gut.s0 = 0.0;
    }
    c.founders[GNAWER.index()].core.reserve_cap = 1.0;
    c.founders[GNAWER.index()].core.reproduction = egg_rule(egg, floor, radius_m);
    c.founders[GNAWER.index()].egg_site = EggSite::Fungus;
    let mut fauna = Fauna::new(c);
    let id = introduce(&mut fauna, world, GNAWER, StartingStores { body: 1.0, reserve: (floor + 2.5 * egg) / core.body_max });
    stand_on(&mut fauna, id, at, EAST);
    drive(&mut fauna, id, 0.0, false);
    fauna.step_with(world, flora, 1);
    assert_closes(&fauna, "after the egg tick");
    !fauna.clutches.is_empty()
}

/// **An egg needs edible mycelium within its radius; caps alone do not qualify.** The healthiest
/// troop's mycelium is on its site alone. A ready capgnawer on a cap face at least two faces
/// (0.5 m) from the site, with an egg radius of one face (0.25 m), has caps underfoot and no
/// edible mycelium within reach: it lays nothing. With a radius of 1 m it lays. A network with
/// no troop (a bare founded face) qualifies the face it is on.
#[test]
fn an_egg_needs_edible_mycelium_in_its_radius_and_caps_alone_do_not_qualify() {
    let world = clock_off(71);
    let centre = Site { x: 20, y: SURFACE_Y, z: 6 };
    let troop = || {
        let mut f = Flora::new(FloraConfig::default());
        let peak = f.config().mycelium.troop_max_kg;
        f.seed_troop(&world, centre, 2e-3, peak).unwrap();
        f
    };
    let flora = troop();
    let caps = drawn(&flora);
    let far = caps
        .iter()
        .map(|c| c.site)
        .find(|s| (f64::from(s.x) - f64::from(centre.x)).hypot(f64::from(s.z) - f64::from(centre.z)) >= 2.0)
        .expect("fixture: a cap two faces or more from the troop's site");
    assert_eq!(flora.view().edible_mycelium_at(far), 0.0, "fixture: no mycelium under the far cap");
    assert!(flora.view().troop_at(far).is_some(), "fixture: a standing cap underfoot");
    assert!(!lays_on(&world, &mut troop(), far, VOXEL_M), "caps underfoot, mycelium 0.5 m off, radius 0.25 m: no egg");
    assert!(lays_on(&world, &mut troop(), far, 1.0), "mycelium within 1 m: an egg");

    // A network with no troop: its mycelium alone is an egg site.
    let mut fc = FloraConfig::default();
    fc.mycelium.found_radius_m = 0.0;
    let mut f = Flora::new(fc);
    litter(&mut f, centre, 0.04);
    f.found_network(&world, centre).expect("fixture: a bare network");
    assert!(f.view().troops().next().is_none() && f.view().edible_mycelium_at(centre) > 0.0);
    assert!(lays_on(&world, &mut f, centre, 0.0), "edible mycelium underfoot, no troop: an egg");
}

// ------------------------------------------------------------------ 6. lit while it holds caps

fn glowcap_lights(beacons: &crate::light::Beacons) -> Vec<(f64, f64)> {
    beacons.list().iter().filter(|b| b.kind == crate::light::BeaconKind::Glowcap).map(|b| (b.x, b.z)).collect()
}

fn centre_of(s: Site) -> (f64, f64) {
    ((f64::from(s.x) + 0.5) * VOXEL_M, (f64::from(s.z) + 0.5) * VOXEL_M)
}

/// **A troop is lit only while it holds caps.** A founded network with no troop gives no
/// light. Two troops give two lights, each at its own site. One eaten bare (its mycelium still
/// there) goes dark and the other stays lit; a part-eaten troop stays lit. On the plain list
/// and on the spread index (two plant slices).
#[test]
fn a_troop_is_lit_only_while_it_holds_caps() {
    let world = clock_off(73);
    let full = FaunaConfig::default().scent.nectar_full;
    let (bare, a, b) = (Site { x: 6, y: SURFACE_Y, z: 6 }, Site { x: 18, y: SURFACE_Y, z: 6 }, Site { x: 34, y: SURFACE_Y, z: 6 });
    for slices in [1, 2] {
        let mut flora = Flora::new(FloraConfig { plant_slices: slices, ..Default::default() });
        let mut lights = crate::light::Beacons::default();
        litter(&mut flora, bare, 0.04);
        flora.found_network(&world, bare).expect("fixture: a network with no troop");
        lights.refresh(&world.view(), &flora.view(), full);
        assert!(glowcap_lights(&lights).is_empty(), "{slices} slices: a network without a troop is dark");

        let kg = flora.config().mycelium.troop_min_kg;
        let na = flora.seed_troop(&world, a, 1e-3, kg).unwrap();
        let nb = flora.seed_troop(&world, b, 1e-3, kg).unwrap();
        lights.refresh(&world.view(), &flora.view(), full);
        let mut got = glowcap_lights(&lights);
        got.sort_by(|p, q| p.0.total_cmp(&q.0));
        assert_eq!(got, vec![centre_of(a), centre_of(b)], "{slices} slices: one light per troop, at its site");

        flora.take_caps(nb, 0.5 * kg).unwrap();
        lights.refresh(&world.view(), &flora.view(), full);
        assert_eq!(glowcap_lights(&lights).len(), 2, "{slices} slices: a part-eaten troop is still lit");

        flora.take_caps(na, f64::MAX).unwrap();
        assert!(flora.view().edible_mycelium_at(a) > 0.0, "fixture: the mycelium stays");
        lights.refresh(&world.view(), &flora.view(), full);
        assert_eq!(glowcap_lights(&lights), vec![centre_of(b)], "{slices} slices: the bare troop is dark, the other lit");
    }
}

// ------------------------------------------------------------------ 7. two mouths, one troop

/// What a run of two capgnawers on one troop leaves, for comparing thread counts.
#[derive(Debug, PartialEq)]
struct Outcome {
    tick: u32,
    bites: u64,
    caps_taken: u64,
    myc_taken: u64,
    caps_left: u64,
    myc_left: u64,
    eaten: Vec<u64>,
    animals: String,
}

/// Two grown capgnawers, each biting at most 12 g, on the centre face of a troop of 16 g of caps
/// (a centrepiece of 8 g and two caps of 4 g, explicit sizes, 0.75 m of spread) over 4 g of
/// mycelium,
/// `graze_fraction` 0.5. Stepped until both have bitten.
fn two_on_one_troop(threads: usize) -> Outcome {
    let world = clock_off(79);
    let centre = Site { x: 20, y: SURFACE_Y, z: 6 };
    let mut fc = FloraConfig::default();
    fc.mycelium.cap_mass_kg = vec![0.001, 0.002, 0.004, 0.008];
    fc.mycelium.size_counts = vec![1, 2, 4, 4];
    fc.mycelium.graze_fraction = 0.5;
    // Three faces of radius, so the three caps each have a face of their own on 0.25 m faces.
    fc.mycelium.troop_radius_m = [0.75, 0.75];
    let mut flora = round_flora(fc);
    let net = flora.seed_troop(&world, centre, 0.004, 0.016).unwrap();
    assert_eq!(drawn(&flora).len(), 3, "fixture: 8 g + 2 x 4 g");
    let mut fauna = Fauna::new(biter(0.012));
    let one = gnawer_on(&mut fauna, &world, centre, EAST, true);
    let two = gnawer_on(&mut fauna, &world, centre, WEST, true);
    // Two bodies on one 0.25 m face, a tenth of a metre apart.
    let mut a = animal(&fauna, one).pose;
    a.x -= 0.05;
    animal_mut(&mut fauna, one).pose = a;
    let mut b = animal(&fauna, two).pose;
    b.x += 0.05;
    animal_mut(&mut fauna, two).pose = b;
    let mut tick = 0;
    for t in 1..=40u32 {
        fauna.step_with(&world, &mut flora, threads);
        if cap_bites(&fauna) > 0 {
            tick = t;
            break;
        }
    }
    assert!(tick > 0, "no bite in 40 ticks");
    books(&fauna, &flora, &format!("two mouths, {threads} threads"));
    let f = flora.view().ledger;
    let l = &fauna.ledger;
    let mut eaten = vec![l.eaten_by_food[Food::CapTissue.index()].to_bits(), l.eaten_mycelium_by_founder[GNAWER.index()].to_bits()];
    eaten.extend([l.eaten_organic_in, l.eaten_mineral_in, l.eaten_energy_in].map(f64::to_bits));
    Outcome {
        tick,
        bites: cap_bites(&fauna),
        caps_taken: f.caps_taken.to_bits(),
        myc_taken: f.myc_taken.to_bits(),
        caps_left: flora.view().edible_caps(net).to_bits(),
        myc_left: flora.view().ground_at(centre).unwrap().myc.to_bits(),
        eaten,
        animals: format!("{:?}", fauna.animals()),
    }
}

/// **Two hungry capgnawers on one troop in one tick take what it holds and no more.** Their
/// bites ask 24 g of a pool of 16 g: both bite in the same tick; the troop's 16 g go, exactly;
/// the rest of the second bite is the face's graze share, 0.5 of 4 g = 2 g, exactly (each bite
/// is at least 8 g); every kg eaten left the flora. On one thread and on eight the outcome is
/// the same to the bit.
#[test]
fn two_mouths_on_one_troop_take_what_it_holds_on_any_thread_count() {
    let one = two_on_one_troop(1);
    assert_eq!(one.bites, 2, "both bite in the same tick ({one:?})");
    near("the troop's caps all taken", f64::from_bits(one.caps_taken), 0.016);
    assert_eq!(f64::from_bits(one.caps_left), 0.0);
    near("then the graze share", f64::from_bits(one.myc_taken), 0.002);
    near("mycelium left", f64::from_bits(one.myc_left), 0.002);
    near("eaten = caps + mycelium", f64::from_bits(one.eaten[0]), 0.018);
    let eight = two_on_one_troop(8);
    assert_eq!(one, eight, "one thread against eight");
}

// ------------------------------------------------------------------ 8. a reused network id

/// **A network id freed by death and reused names the new network only.** A troop at `a` is
/// lit and bitten by a capgnawer standing on it; its mycelium is then grazed off whole
/// (`graze_fraction` 1) and the flora steps until the network dies, its caps going to litter
/// at `a`. A troop seeded at `b`, 4 m east, takes the freed id. The light cache built over the
/// old troop now shows one light, at `b`; the capgnawer, still on `a` and feeding again, takes
/// nothing from the new troop in 40 ticks. On the plain list and the spread index.
#[test]
fn a_reused_network_id_neither_feeds_nor_lights_from_the_old_troop() {
    let full = FaunaConfig::default().scent.nectar_full;
    let (a, b) = (Site { x: 10, y: SURFACE_Y, z: 6 }, Site { x: 26, y: SURFACE_Y, z: 6 });
    for slices in [1, 2] {
        let mut world = clock_off(83);
        let mut fc = FloraConfig { plant_slices: slices, step_every: 1, step_every_2x: 1, step_every_3x: 1, ..Default::default() };
        fc.mycelium.graze_fraction = 1.0;
        fc.mycelium.spore_tries = 0;
        let mut flora = Flora::new(fc);
        let kg = flora.config().mycelium.troop_max_kg;
        let old = flora.seed_troop(&world, a, 1e-3, kg).unwrap();
        let mut lights = crate::light::Beacons::default();
        lights.refresh(&world.view(), &flora.view(), full);
        assert_eq!(glowcap_lights(&lights), vec![centre_of(a)], "fixture: the old troop lit");

        let mut fauna = Fauna::new(biter(0.1 * kg));
        let id = gnawer_on(&mut fauna, &world, a, EAST, true);
        assert!(until_bites(&mut fauna, &world, &mut flora, 1, 40, 1).is_some(), "fixture: a bite of the old troop");
        drive(&mut fauna, id, 0.0, false);
        let myc = flora.view().ground_at(a).unwrap().myc;
        assert!(flora.take_ground_mycelium(a, f64::MAX).is_some());
        assert_eq!(flora.view().ground_at(a).unwrap().net, 0, "fixture: the face is nobody's ({myc} kg grazed)");

        let mut died = false;
        for _ in 0..200 {
            world.step();
            flora.step_clocked(&mut world, 1);
            // Read every tick, as the animals' light is: the cache follows the death itself.
            lights.refresh(&world.view(), &flora.view(), full);
            if flora.view().network(old).is_none() {
                died = true;
                break;
            }
        }
        assert!(died, "{slices} slices: the faceless network died within 200 plant ticks");
        assert!(glowcap_lights(&lights).is_empty(), "{slices} slices: the dead troop's light is out");
        let new = flora.seed_troop(&world, b, 1e-3, kg).unwrap();
        assert_eq!(new, old, "{slices} slices: the freed id is reused");
        assert_eq!(flora.view().troop_at(a), None);

        lights.refresh(&world.view(), &flora.view(), full);
        assert_eq!(glowcap_lights(&lights), vec![centre_of(b)], "{slices} slices: one light, at the new troop");

        let (bites, taken) = (cap_bites(&fauna), flora.view().ledger.caps_taken);
        drive(&mut fauna, id, 0.0, true);
        for _ in 0..40 {
            fauna.step_with(&world, &mut flora, 1);
        }
        assert_eq!(animal(&fauna, id).site, a, "fixture: it stood on the old troop's face");
        assert_eq!(cap_bites(&fauna), bites, "{slices} slices: no bite from the old troop's face");
        assert_eq!(flora.view().edible_caps(new), kg, "{slices} slices: the new troop is whole");
        assert_eq!(flora.view().ledger.caps_taken, taken);
        // The test grazed the face itself, so only each layer's own books are checked.
        own_books(&fauna, &flora, "after the reuse");
    }
}
