//! Independent checks of the face, network and troop rules in the glowcap build plan.

use crate::snapshot::{decode_in_world, encode};
use crate::{Deposit, DepositKind, Flora, FloraConfig, Ground, MyceliumConfig, Provision, Site, Species, Taken};
use cubarium_voxel::weather::DayMode;
use cubarium_voxel::{Command, DT, Material, World, fixture};
use rustc_hash::FxHashSet;

const SIDE: u32 = 8;
const VOXEL_M: f64 = 0.125;
const AREA: f64 = VOXEL_M * VOXEL_M;
const TICKS: u32 = 5;
const STEP_S: f64 = TICKS as f64 * DT;
const LITTER: f64 = 1.0 / 128.0;
const MASS: f64 = LITTER / 2.0;
const FLOOR: f64 = MASS / 16.0;
const STORE_CAP: f64 = MASS / 2.0;
const MINERAL: f64 = 1.0 / 8.0;
const ENERGY: f64 = 4.0;

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

fn sites() -> impl Iterator<Item = Site> {
    (0..SIDE).flat_map(|x| (0..SIDE).map(move |z| site(x, z)))
}

fn world(roof: bool) -> World {
    let mut c = fixture::torus(SIDE, 7, SIDE);
    c.voxel_m = VOXEL_M;
    c.seed = 23;
    c.day.mode = DayMode::Off;
    c.year.distance_light_effect = 0.0;
    c.soil_hold_deg = 0.0;
    fixture::shaped(c, |_, y, _| match y {
        1 | 2 => Material::Soil,
        4 if roof => Material::Rock,
        _ => Material::Air,
    })
}

fn wet(w: &mut World, Site { x, y, z }: Site) {
    let x = i64::from(x);
    let c = w.config();
    let volume_m3 = c.materials.field_capacity(Material::Soil)
        * c.materials.pore_capacity(Material::Soil) * c.voxel_volume();
    // Soil takes pore water when the material changes, as in the builder's fixture.
    w.apply(Command::SetMaterial { x, y, z, material: Material::Air });
    w.apply(Command::AddWater { x, y, z, volume_m3 });
    w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
}

fn dry(w: &mut World, Site { x, y, z }: Site) {
    w.apply(Command::WithdrawPore { x: i64::from(x), y, z, volume_m3: w.config().voxel_volume() });
}

fn config() -> FloraConfig {
    let mut c = FloraConfig::for_voxel_size(VOXEL_M);
    c.step_every = TICKS;
    c.step_every_2x = TICKS;
    c.step_every_3x = TICKS;
    c.plant_slices = 1;
    c.provision = Provision::Lazy;
    c.initial_mineral = 0.0;
    c.decomposition = 0.0;
    c.wood_decomposition = 0.0;
    c.carrion_decomposition = 0.0;
    c.litter_energy_cap = 16.0;
    c.groundcover_field = false;
    c.film_seed_per_m2 = 0.0;
    let glowcap = c.species_mut(Species::Glowcap);
    glowcap.n_tissue = MINERAL;
    glowcap.energy_density = ENERGY;
    glowcap.dark_sky_full = 0.0;
    glowcap.dark_sky_max = 1.0;
    glowcap.dark_damp = 0.0;
    glowcap.wilt_water = 0.125;
    glowcap.full_water = 0.75;
    c.mycelium = MyceliumConfig {
        k_litter: 0.5,
        k_wood: 0.25,
        dark_capacity_per_m2: 0.0,
        growth_per_s: 0.0,
        upkeep_per_s: 0.0,
        fruit_per_s: 0.0,
        uptake_per_s: 1.0 / STEP_S,
        food_yield: 0.5,
        seep_per_s: 0.0,
        spread_per_s: 0.0,
        dry_below: 0.5,
        dry_death_per_s: 0.0,
        sun_death_per_s: 0.0,
        over_death_per_s: 0.0,
        gone_per_m2: FLOOR / AREA,
        graze_fraction: 0.5,
        store_cap_share: 0.25,
        flush_wet: 0.75,
        flush_wet_s: 32.0 * STEP_S,
        troop_min_kg: STORE_CAP,
        troop_max_kg: STORE_CAP,
        troop_rise_s: STEP_S,
        troop_life_s: 8.0 * STEP_S,
        troop_fade_s: STEP_S,
        cap_dry_factor: 0.0,
        spore_tries: 0,
        spore_reach_m: 4.0 * VOXEL_M,
        inoculum_kg: MASS / 64.0,
        found_wet_min: 0.75,
        found_spacing_m: 2.0 * VOXEL_M,
        found_radius_m: 0.0,
        troop_radius_m: [VOXEL_M, VOXEL_M],
        cap_mass_kg: vec![STORE_CAP / 4.0, STORE_CAP / 2.0, STORE_CAP, 2.0 * STORE_CAP],
        size_counts: vec![1, 2, 4, 4],
    };
    c
}

fn litter(f: &mut Flora, s: Site) {
    assert!(f.deposit(s, Deposit {
        kind: DepositKind::Litter, organic: LITTER, mineral: MINERAL * LITTER, energy: ENERGY * LITTER,
    }));
}

fn tick(f: &mut Flora, w: &mut World, threads: usize) {
    for _ in 0..TICKS {
        w.advance_tick();
        f.step_clocked(w, threads);
    }
}

// The largest hand-built book sums 64 faces over only a few steps. Allow 2048 f64 epsilons
// at the stock's scale (or one founder's mass near zero), well below the smallest transfer.
#[track_caller]
fn near(label: &str, actual: f64, expected: f64) {
    let tol = 2048.0 * f64::EPSILON * expected.abs().max(MASS);
    assert!((actual - expected).abs() <= tol, "{label}: got {actual:.16e}, expected {expected:.16e} (tolerance {tol:.2e})");
}

#[track_caller]
fn books(f: &Flora, phase: &str) {
    let v = f.view();
    let l = v.ledger;
    // Only founders, deposits and the seep add stock to these worlds. Bites export
    // all three currencies. Respiration exports organic and heat, with mineral retained.
    let organic = l.seeded_organic_in + l.deposited_organic_in + l.seep_organic_in
        - l.respired_out - l.consumed_organic_out;
    let mineral = l.seeded_mineral_in + l.deposited_mineral_in + l.seep_mineral_in
        - l.consumed_mineral_out;
    let energy = l.seeded_energy_in + l.deposited_energy_in + l.seep_energy_in
        - l.heat_out - l.consumed_energy_out;
    near(&format!("{phase}, organic"), v.organic(), organic);
    near(&format!("{phase}, mineral"), v.mineral(), mineral);
    near(&format!("{phase}, energy"), v.energy(), energy);
}

#[track_caller]
fn parcel(t: Taken, kg: f64) {
    near("organic parcel", t.organic, kg);
    near("mineral parcel", t.mineral, MINERAL * kg);
    near("energy parcel", t.energy, ENERGY * kg);
}

#[track_caller]
fn ground(f: &Flora, s: Site) -> &Ground {
    f.view().ground_at(s).expect("fixture has a ground record")
}

#[track_caller]
fn wetness(f: &Flora, w: &World, s: Site, darkness: f64, expected: f64) {
    near("fixture wetness", crate::face_wetness(&w.view(), f.config().species(Species::Glowcap), s, darkness), expected);
}

#[test]
fn books_close_during_growth_starvation_and_ground_bite() {
    let s = site(4, 4);
    let mut w = world(false);
    wet(&mut w, s);
    let mut c = config();
    c.mycelium.growth_per_s = 0.5 / STEP_S;
    c.mycelium.upkeep_per_s = 0.25 / STEP_S;
    let mut f = Flora::in_world(&w, c);
    litter(&mut f, s);
    f.found_network(&w, s).unwrap();
    wetness(&f, &w, s, 0.0, 1.0);
    books(&f, "founding");

    near("edible half", f.view().edible_mycelium_at(s), MASS / 2.0);
    parcel(f.take_ground_mycelium(s, MASS).unwrap(), MASS / 2.0);
    near("mycelium eaten", f.view().ledger.myc_taken, MASS / 2.0);
    books(&f, "ground bite");

    // Half-full face: growth = (1/2)(M/2)(1/2) = M/8, upkeep = (1/4)(M/2) = M/8.
    // Half yield takes M/2 of litter and respires M/4 of waste plus M/8 of paid upkeep.
    tick(&mut f, &mut w, 1);
    near("litter eaten", f.view().ledger.myc_uptake_by_pool[0], MASS / 2.0);
    near("grown", f.view().ledger.myc_grown, MASS / 8.0);
    near("fed respiration", f.view().ledger.myc_respired, 3.0 * MASS / 8.0);
    near("fed face", ground(&f, s).myc, 5.0 * MASS / 8.0);
    books(&f, "growth");

    f.take_litter(s, LITTER).unwrap();
    let before = f.view().ledger.myc_respired;
    tick(&mut f, &mut w, 1);
    // With no food, upkeep consumes a quarter of the remaining 5M/8.
    near("unpaid upkeep", f.view().ledger.myc_respired - before, 5.0 * MASS / 32.0);
    near("starved face", ground(&f, s).myc, 15.0 * MASS / 32.0);
    books(&f, "starvation");
}

#[test]
fn sunny_dry_face_dies_in_half_the_shaded_time() {
    let s = site(4, 4);
    let run = |roof, sun, gone_at| {
        let mut w = world(roof);
        near("fixture sky", w.view().sky_visibility(4, s.y, s.z), sun);
        near("fixture daylight", w.life_light(), 1.0);
        let mut c = config();
        c.mycelium.dry_death_per_s = 0.25 / STEP_S;
        c.mycelium.sun_death_per_s = (3.0 / 16.0) / STEP_S;
        let mut f = Flora::in_world(&w, c);
        litter(&mut f, s);
        let id = f.found_network(&w, s).unwrap();
        wetness(&f, &w, s, 1.0 - sun, 0.0);
        let keep: f64 = if roof { 0.75 } else { 0.75 * 0.75 };
        for n in 1..=gone_at {
            tick(&mut f, &mut w, 1);
            let expected = if n == gone_at { 0.0 } else { MASS * keep.powi(n) };
            let g = ground(&f, s);
            near(&format!("dry face at step {n}, roof {roof}"), g.myc, expected);
            near("drying sent to litter", f.view().ledger.myc_to_litter, MASS - expected);
            assert_eq!(g.net, if n == gone_at { 0 } else { id });
            books(&f, "drying");
        }
    };
    // In shade .75^9 = .07508 > 1/16 and .75^10 = .05631 < 1/16. Full sun retains
    // 9/16 = .75^2 each step, so it crosses on step 5 (1.25 s vs 2.5 s). Both cross
    // well clear of roundoff, so the test allows float noise on mass and zero extra steps.
    run(false, 1.0, 5);
    run(true, 0.0, 10);
}

#[test]
fn wet_spell_and_store_refill_gate_distinct_flushes() {
    let s = site(4, 4);
    let mut w = world(false);
    wet(&mut w, s);
    let mut c = config();
    c.mycelium.fruit_per_s = 0.125 / STEP_S;
    c.mycelium.flush_wet_s = 3.0 * STEP_S;
    c.mycelium.troop_life_s = STEP_S;
    let mut f = Flora::in_world(&w, c);
    litter(&mut f, s);
    let id = f.found_network(&w, s).unwrap();
    let network = |f: &Flora| f.view().network(id).unwrap().clone();
    for n in 1..=2 {
        tick(&mut f, &mut w, 1);
        let net = network(&f);
        near("founder's half store plus M/8 per wet step", net.store.organic, STORE_CAP / 2.0 + f64::from(n) * MASS / 8.0);
        assert_eq!(net.flushes, 0, "flush before three wet steps");
    }
    dry(&mut w, s);
    wetness(&f, &w, s, 0.0, 0.0);
    for _ in 0..4 {
        tick(&mut f, &mut w, 1);
        let net = network(&f);
        near("full dry store", net.store.organic, STORE_CAP);
        near("dry spell reset", net.wet_s, 0.0);
        assert!(net.troop.is_none() && net.flushes == 0, "a full store flushed on dry ground");
    }

    wet(&mut w, s);
    wetness(&f, &w, s, 0.0, 1.0);
    for n in 1..=3 {
        tick(&mut f, &mut w, 1);
        assert_eq!(network(&f).flushes, u32::from(n == 3), "rewet step {n}");
    }
    parcel(network(&f).troop.expect("flush on the third wet step").caps, STORE_CAP);
    books(&f, "flush");

    // A one-step rise empties M/2. Four more wet steps at M/8 refill it.
    for n in 1..=4 {
        tick(&mut f, &mut w, 1);
        let net = network(&f);
        if n < 4 {
            assert!(net.troop.is_none(), "first troop must fade while the store is refilling at step {n}");
            near("refilling store", net.store.organic, f64::from(n) * MASS / 8.0);
        }
        assert_eq!(net.flushes, 1 + u32::from(n == 4), "refill step {n}");
        near("first troop returned to litter", f.view().ledger.caps_to_litter, STORE_CAP);
        books(&f, "fade and refill");
    }
}

#[test]
fn spores_and_cap_bite_close_all_three_books() {
    let s = site(4, 4);
    let mut w = world(false);
    let mut c = config();
    c.mycelium.fruit_per_s = 0.25 / STEP_S;
    c.mycelium.flush_wet_s = STEP_S;
    c.mycelium.gone_per_m2 = MASS / (256.0 * AREA);
    c.mycelium.spore_tries = 16;
    let mut f = Flora::in_world(&w, c);
    for face in sites() {
        wet(&mut w, face);
        litter(&mut f, face);
    }
    let parent = f.found_network(&w, s).unwrap();
    tick(&mut f, &mut w, 1);

    // Uniform wet litter makes every other face eligible. The keyed throws can miss or
    // repeat, so check the transfer per new owner without fixing their number or locations.
    let v = f.view();
    let young: Vec<_> = v.ground.iter().filter(|g| g.net != 0 && g.net != parent).collect();
    assert!((1..=16).contains(&young.len()), "expected 1..=16 landed spores, got {}", young.len());
    let ids: FxHashSet<_> = young.iter().map(|g| g.net).collect();
    assert_eq!(ids.len(), young.len(), "each landed spore founds a network");
    assert_eq!(v.network_ids().count(), 1 + young.len());
    for g in &young {
        near("spore organic", g.myc, MASS / 64.0);
        near("spore mineral", g.myc_mineral, MINERAL * MASS / 64.0);
        near("spore energy", g.myc_energy, ENERGY * MASS / 64.0);
    }
    let spored = young.len() as f64 * MASS / 64.0;
    near("caps spent on spores", v.ledger.caps_spored, spored);
    near("caps left after spores", v.edible_caps(parent), STORE_CAP - spored);
    books(&f, "spore landing");
    let bite = STORE_CAP / 4.0;
    parcel(f.take_caps(parent, bite).unwrap(), bite);
    near("caps eaten", f.view().ledger.caps_taken, bite);
    near("caps left after bite", f.view().edible_caps(parent), STORE_CAP - spored - bite);
    books(&f, "cap bite");
}

#[test]
fn dark_bare_face_lives_on_seep_while_lit_bare_face_starves() {
    let s = site(4, 4);
    for roof in [true, false] {
        let mut w = world(roof);
        let mut c = config();
        c.species_mut(Species::Glowcap).dark_damp = 1.0;
        c.mycelium.dark_capacity_per_m2 = MASS / AREA;
        c.mycelium.upkeep_per_s = 0.5 / STEP_S;
        c.mycelium.seep_per_s = 0.5 / STEP_S;
        let mut f = Flora::in_world(&w, c);
        if !roof {
            // Equally wet from water in the soil. Give the lit face a founder, then strip
            // its food. The dark face has capacity from darkness alone.
            wet(&mut w, s);
            litter(&mut f, s);
        }
        let id = f.found_network(&w, s).unwrap();
        if !roof {
            f.take_litter(s, LITTER).unwrap();
        }
        near("bare face", ground(&f, s).litter, 0.0);
        wetness(&f, &w, s, if roof { 1.0 } else { 0.0 }, 1.0);
        for n in 1..=5 {
            tick(&mut f, &mut w, 1);
            // Seep pays M/2 each step in the dark. In the light each step halves the
            // living mass. M/16 is still held at step 4, and step 5 crosses the floor.
            let expected = if roof { MASS } else if n < 5 { MASS / f64::from(1 << n) } else { 0.0 };
            near(&format!("bare face at step {n}, roof {roof}"), ground(&f, s).myc, expected);
            assert_eq!(ground(&f, s).net, if expected > 0.0 { id } else { 0 });
            near("seep organic input", f.view().ledger.seep_organic_in, if roof { f64::from(n) * MASS / 2.0 } else { 0.0 });
            books(&f, "bare face upkeep");
        }
    }
}

#[test]
fn spread_stops_at_a_wet_face_without_capacity() {
    let [source, first, gap, far] = [site(2, 4), site(3, 4), site(4, 4), site(5, 4)];
    let mut w = world(false);
    let mut c = config();
    c.mycelium.spread_per_s = 0.25 / STEP_S;
    let mut f = Flora::in_world(&w, c);
    for s in [source, first, gap, far] {
        wet(&mut w, s);
        if s != gap {
            litter(&mut f, s);
        }
    }
    let id = f.found_network(&w, source).unwrap();
    wetness(&f, &w, gap, 0.0, 1.0);
    tick(&mut f, &mut w, 1);
    near("first face gets one quarter of M", ground(&f, first).myc, MASS / 4.0);
    near("source gives one quarter", ground(&f, source).myc, 3.0 * MASS / 4.0);
    books(&f, "first spread transfer");
    for _ in 0..5 {
        tick(&mut f, &mut w, 1);
        assert_eq!(ground(&f, first).net, id);
        assert!(f.view().ground_at(gap).is_none_or(|g| g.net == 0 && g.myc == 0.0));
        assert_eq!(ground(&f, far).net, 0, "the litter past the bare gap stayed empty");
        books(&f, "spread");
    }
}

#[test]
fn competing_fronts_keep_exclusive_ownership_on_uniform_litter() {
    let [left, middle, right] = [site(2, 4), site(3, 4), site(4, 4)];
    let mut w = world(false);
    let mut c = config();
    c.mycelium.spread_per_s = 0.125 / STEP_S;
    let mut f = Flora::in_world(&w, c);
    for s in sites() {
        wet(&mut w, s);
        litter(&mut f, s);
    }
    let b = f.found_network(&w, right).unwrap();
    let a = f.found_network(&w, left).unwrap();
    assert_ne!(a, b);
    for step in 0..=4 {
        let mut seen = FxHashSet::default();
        for g in f.view().ground {
            assert!(seen.insert(g.site), "duplicate face at step {step}: {:?}", g.site);
            assert_eq!(g.myc > 0.0, g.net != 0, "step {step}, {:?}", g.site);
            assert!([0, a, b].contains(&g.net), "unknown owner at step {step}: {:?}", g.site);
        }
        assert_eq!(ground(&f, left).net, a);
        assert_eq!(ground(&f, right).net, b);
        if step > 0 {
            assert!(f.view().ground.iter().filter(|g| g.net == a).count() > 1);
            assert!(f.view().ground.iter().filter(|g| g.net == b).count() > 1);
            assert_eq!(ground(&f, middle).net, a, "site order decides the contested face");
        }
        if step == 1 {
            near("contested face got one M/8 transfer", ground(&f, middle).myc, MASS / 8.0);
        }
        books(&f, "competing fronts");
        if step < 4 {
            tick(&mut f, &mut w, 1);
        }
    }
}

#[test]
fn death_returns_face_store_and_caps_and_reuses_the_id() {
    let [s, survivor, later] = [site(2, 4), site(4, 4), site(6, 4)];
    let mut w = world(false);
    wet(&mut w, s);
    wet(&mut w, survivor);
    let mut c = config();
    c.mycelium.fruit_per_s = 0.25 / STEP_S;
    c.mycelium.flush_wet_s = STEP_S;
    c.mycelium.dry_death_per_s = 1.0 / STEP_S;
    let mut f = Flora::in_world(&w, c);
    for face in [s, survivor, later] {
        litter(&mut f, face);
    }
    let dying = f.found_network(&w, s).unwrap();
    tick(&mut f, &mut w, 1);
    tick(&mut f, &mut w, 1);
    let live = f.found_network(&w, survivor).unwrap();
    let net = f.view().network(dying).unwrap();
    parcel(net.store, MASS / 4.0);
    parcel(net.troop.as_ref().unwrap().caps, STORE_CAP);
    near("mycelium before death", ground(&f, s).myc, MASS);
    let before = ground(&f, s).clone();

    dry(&mut w, s);
    tick(&mut f, &mut w, 1);
    assert_eq!(ground(&f, s).net, 0);
    assert!(f.view().network(dying).is_none());
    assert!(f.view().network(live).is_some());
    let g = ground(&f, s);
    parcel(Taken {
        organic: g.litter - before.litter,
        mineral: g.litter_mineral - before.litter_mineral,
        energy: g.litter_energy - before.litter_energy,
    }, MASS + MASS / 4.0 + STORE_CAP);
    near("dead store to litter", f.view().ledger.store_to_litter, MASS / 4.0);
    near("dead caps to litter", f.view().ledger.caps_to_litter, STORE_CAP);
    books(&f, "network death");
    assert_eq!(f.found_network(&w, later), Some(dying), "reuse the freed id while a higher id lives");
    books(&f, "id reuse");
}

#[test]
fn a_split_network_stands_one_troop_even_with_a_refilled_store() {
    let [left, middle, right] = [site(3, 4), site(4, 4), site(5, 4)];
    let mut w = world(false);
    let mut c = config();
    c.mycelium.found_radius_m = VOXEL_M;
    c.mycelium.graze_fraction = 1.0;
    c.mycelium.fruit_per_s = 0.125 / STEP_S;
    c.mycelium.flush_wet_s = STEP_S;
    let mut f = Flora::in_world(&w, c);
    for s in [left, middle, right] {
        wet(&mut w, s);
        litter(&mut f, s);
    }
    let id = f.found_network(&w, middle).unwrap();
    parcel(f.take_ground_mycelium(middle, MASS).unwrap(), MASS);
    for n in 1..=5 {
        tick(&mut f, &mut w, 1);
        let v = f.view();
        assert_eq!(ground(&f, middle).net, 0);
        assert_eq!(ground(&f, left).net, id);
        assert_eq!(ground(&f, right).net, id);
        assert_eq!(v.network_ids().collect::<Vec<_>>(), [id]);
        assert_eq!(v.troops().map(|(owner, _)| owner).collect::<Vec<_>>(), [id]);
        let net = v.network(id).unwrap();
        assert_eq!(net.flushes, 1, "two patches still stand one troop, step {n}");
        if n >= 3 {
            // Two faces each fruit M/8 per wet step, so after two refill steps there
            // is a second troop's worth in the store while the first is still standing.
            near("refilled store under standing troop", net.store.organic, STORE_CAP);
        }
    }
}

#[test]
fn round_trip_rebuilds_sums_from_two_distinct_faces() {
    let [a, b] = [site(2, 4), site(5, 4)];
    let mut w = world(false);
    wet(&mut w, a);
    let mut c = config();
    c.mycelium.fruit_per_s = 0.25 / STEP_S;
    c.mycelium.flush_wet_s = STEP_S;
    let mut f = Flora::in_world(&w, c);
    litter(&mut f, a);
    litter(&mut f, b);
    let wet_id = f.found_network(&w, a).unwrap();
    let dry_id = f.found_network(&w, b).unwrap();
    tick(&mut f, &mut w, 1);
    f.rebuild_mycelium(&w);
    let bytes = encode(&f);
    let back = decode_in_world(&bytes, &w).unwrap();
    let v = back.view();
    assert!(encode(&back) == bytes, "persistent flora state changed through the save");
    assert_eq!(v.network_ids().collect::<Vec<_>>(), [wet_id, dry_id]);
    // Only the wet founder fruits, taking M/2 of litter at half yield. Its capacity
    // falls by half that uptake. Each one-face network's wet sum is its face's wetness.
    for (id, capacity, wet_sum, home) in [
        (wet_id, 3.0 * MASS / 4.0, 1.0, Some((a, MASS))),
        (dry_id, MASS, 0.0, None),
    ] {
        let sums = v.network_sums(id).unwrap();
        assert_eq!(sums.faces, 1);
        near("rebuilt mass", sums.mass, MASS);
        near("rebuilt capacity", sums.capacity, capacity);
        near("rebuilt wet sum", sums.wet_sum, wet_sum);
        assert_eq!(sums.home, home);
        assert_eq!(Some(sums), f.view().network_sums(id));
    }
    parcel(v.network(dry_id).unwrap().store, STORE_CAP / 2.0);
    parcel(v.network(wet_id).unwrap().troop.as_ref().unwrap().caps, STORE_CAP);
    assert_eq!(v.troop_at(a), Some(wet_id), "troop coverage rebuilt");
    books(&back, "after load");
}

#[cfg(feature = "parallel")]
#[test]
fn one_and_eight_threads_leave_identical_bits() {
    let run = |threads| {
        let mut w = world(false);
        let mut c = config();
        c.mycelium.found_radius_m = 2.0 * VOXEL_M;
        c.mycelium.spread_per_s = 0.125 / STEP_S;
        c.mycelium.dry_death_per_s = 0.25 / STEP_S;
        c.mycelium.fruit_per_s = 0.125 / STEP_S;
        c.mycelium.flush_wet_s = STEP_S;
        let mut f = Flora::in_world(&w, c);
        for s in sites() {
            if s.x < SIDE / 2 {
                wet(&mut w, s);
            }
            litter(&mut f, s);
        }
        let wet_id = f.found_network(&w, site(1, 4)).unwrap();
        f.found_network(&w, site(5, 4)).unwrap();
        // The two discs supply more than eight faces. Use the existing small-world
        // chunk override so the eight-thread run actually splits the face plans.
        crate::step::with_test_pieces(false, 1, || {
            for _ in 0..4 {
                tick(&mut f, &mut w, threads);
            }
        });
        assert!(f.view().ledger.myc_to_litter > 0.0);
        assert!(f.view().ledger.caps_built > 0.0);
        assert!(f.view().ground.iter().filter(|g| g.net == wet_id).count() > 13, "spread past the radius-two disc");
        let sums: Vec<_> = f.view().network_ids().map(|id| {
            let s = f.view().network_sums(id).unwrap();
            (s.faces, [s.mass, s.capacity, s.wet_sum].map(f64::to_bits), s.home.map(|(site, m)| (site, m.to_bits())))
        }).collect();
        (encode(&f), sums)
    };
    let (serial, serial_sums) = run(1);
    let (parallel, parallel_sums) = run(8);
    let first_difference = serial.iter().zip(&parallel).position(|(a, b)| a != b);
    assert!(serial == parallel, "save bytes differed at {first_difference:?}, lengths {} and {}", serial.len(), parallel.len());
    assert_eq!(serial_sums, parallel_sums, "derived network sums differ");
}

fn contested_trace(trace: f64) -> (Flora, Site, u32, u32) {
    let [target, keeper, left, right] = [site(4, 4), site(4, 5), site(3, 4), site(5, 4)];
    let mut w = world(false);
    wet(&mut w, left);
    wet(&mut w, right);
    let mut c = config();
    c.mycelium.found_radius_m = VOXEL_M;
    c.mycelium.graze_fraction = 1.0;
    c.mycelium.spread_per_s = (1.0 / 64.0) / STEP_S;
    let mut f = Flora::in_world(&w, c);
    for s in [target, keeper] {
        litter(&mut f, s);
    }
    let owner = f.found_network(&w, target).unwrap();
    parcel(f.take_ground_mycelium(target, MASS - trace).unwrap(), MASS - trace);
    // Keep A alive elsewhere so its store cannot become litter on the face under test.
    assert_eq!(ground(&f, keeper).net, owner);
    assert_eq!(ground(&f, target).net, owner);
    near("trace before spread", ground(&f, target).myc, trace);
    for s in [left, right] {
        litter(&mut f, s);
    }
    let last = f.found_network(&w, right).unwrap();
    let first = f.found_network(&w, left).unwrap();
    assert_ne!(first, last);
    books(&f, "before the two claims");
    tick(&mut f, &mut w, 1);
    assert_eq!(ground(&f, keeper).net, owner);
    books(&f, "after the two claims");
    (f, target, owner, first)
}

#[test]
fn first_spreader_takes_foreign_trace_and_litters_it_in_place() {
    let trace = FLOOR / 2.0;
    let (f, target, _, first) = contested_trace(trace);
    let g = ground(&f, target);
    assert_eq!(g.net, first, "first claimant keeps the face even though its transfer is sub-floor too");
    near("one spread transfer", g.myc, MASS / 64.0);
    near("trace discarded to litter", g.litter, LITTER + trace);
    near("trace mineral in litter", g.litter_mineral, MINERAL * (LITTER + trace));
    near("trace energy in litter", g.litter_energy, ENERGY * (LITTER + trace));
    near("trace ledger", f.view().ledger.myc_to_litter, trace);
}

#[test]
fn spread_respects_foreign_claim_at_and_above_the_floor() {
    for held in [FLOOR, 2.0 * FLOOR] {
        let (f, target, owner, _) = contested_trace(held);
        let g = ground(&f, target);
        assert_eq!(g.net, owner, "owner keeps {held} kg");
        near("held mycelium", g.myc, held);
        near("no trace fell to litter", g.litter, LITTER);
        near("no loss to litter booked", f.view().ledger.myc_to_litter, 0.0);
    }
}
