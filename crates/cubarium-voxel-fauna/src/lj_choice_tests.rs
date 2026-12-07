//! Independent budgets for small worlds. The clock, meal sizes and densities are inputs.
use super::{births, maintenance, predation_fixture::*};
use crate::{Attachment, Command, DT, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const LJ: Founder = Founder::Lanternjaw;
const EGG: Site = Site { x: 16, y: SURFACE_Y, z: 6 };

fn close(actual: f64, expected: f64) {
    // Only arithmetic rounding in a few operations on unit-sized parcels.
    assert!((actual - expected).abs() < 1e-12, "got {actual}, expected {expected}");
}

fn bury(f: &mut Fauna, w: &World) {
    assert!(f.apply(w, Command::BuryClutch { site: EGG, lineage: LJ, eggs: 1 }));
}

fn dusk(f: &mut Fauna, w: &World, plants: &mut Flora) -> Vec<u64> {
    f.lane(|cx| {
        let mut young = vec![];
        births::dormant_eggs(cx, &w.view(), plants, true, &mut young);
        let ids = young.iter().map(|a| a.id).collect();
        for a in young { cx.insert(a); }
        ids
    })
}

fn wake_egg(f: &mut Fauna) {
    let tick = f.tick;
    let d = f.clutches.last_mut().unwrap().dormancy.as_mut().unwrap();
    d.threshold = 1;
    d.viable_until_tick = tick + 1;
    d.hear(999, tick);
}

#[test]
fn last_dusk_stock_goes_wholly_to_litter_or_to_the_hatchling() {
    for organic in [0.104999, 0.105, 0.105001] {
        let w = clock_off(610);
        let mut plants = Flora::new(FloraConfig::default());
        let mut c = hunting_config();
        c.hatch_chance_per_dusk = 1.0;
        c.hatch_quest = true;
        c.founders[LJ.index()].core.body_max = 2.1;
        c.founders[LJ.index()].core.birth_body = 0.6;
        c.founders[LJ.index()].core.birth_cost = 0.3;
        c.founders[LJ.index()].core.reproduction.egg_organic = 0.125;
        c.founders[LJ.index()].core.body_min = 0.105;
        let mut f = Fauna::new(c);
        bury(&mut f, &w);
        f.tick = 10;
        wake_egg(&mut f);
        let e = &mut f.clutches[0];
        e.organic = organic;
        e.mineral = 0.013;
        e.energy = organic * 2.0;
        let young = dusk(&mut f, &w, &mut plants);
        assert!(f.clutches.is_empty());
        if organic < 0.105 {
            assert!(young.is_empty());
            assert_eq!(f.ledger.eggs_died, 1);
            let out = plants.take_litter(EGG, 1.0).expect("spent egg on its own face");
            close(out.organic, organic);
            close(out.mineral, 0.013);
            close(out.energy, 2.0 * organic);
        } else {
            assert_eq!(young.len(), 1);
            assert_eq!(f.ledger.eggs_died, 0);
            let a = animal(&f, young[0]);
            close(a.body, 0.105);
            close(a.reserve, organic - 0.105);
            close(a.mineral, 0.013);
            close(a.energy, 2.0 * organic);
            assert!(plants.take_litter(EGG, 1.0).is_none());
        }
    }
}

fn riding(yield_share: f64, riders: usize) -> (Fauna, u64, Vec<u64>) {
    let w = clock_off(611);
    let mut c = hunting_config();
    c.parasite_max_per_host = riders as u32;
    c.life.ecological_day_s = 16.0 * DT;
    c.parasite_tissue_yield = yield_share;
    c.parasite_take_body_per_day = 1.0;
    c.parasite_host_bear_per_day = 0.25;
    let mut f = Fauna::new(c);
    let host = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    {
        let mut a = f.body_mut(host);
        a.body = 1.0;
        a.reserve = 0.5;
        a.energy = 1.5 * 3.0;
        a.mineral = 1.5 / 8.0;
    }
    let ids = (0..riders).map(|_| {
        let id = introduce(&mut f, &w, LJ, StartingStores::FULL);
        let mut a = f.body_mut(id);
        a.body = 0.25;
        a.attached = Some(Attachment { host });
        id
    }).collect();
    (f, host, ids)
}

#[test]
fn host_debit_equals_tissue_plus_egesta_at_three_yields() {
    for y in [0.0, 0.6, 1.0] {
        let (mut f, host, riders) = riding(y, 1);
        let id = riders[0];
        let h0 = animal(&f, host);
        let r0 = animal(&f, id);
        f.in_stage(|c, b| maintenance::drain_riders(c, b, 1));
        let h = animal(&f, host);
        let r = animal(&f, id);
        for (debit, tissue, waste, density) in [
            (h0.reserve - h.reserve, r.reserve - r0.reserve, r.gut.organic - r0.gut.organic, 1.0),
            (h0.mineral - h.mineral, r.mineral - r0.mineral, r.gut.mineral - r0.gut.mineral, 0.125),
            (h0.energy - h.energy, r.energy - r0.energy, r.gut.energy - r0.gut.energy, 3.0),
        ] {
            // A quarter body per day, with sixteen withdrawals per day.
            let meal = density / 64.0;
            close(debit, meal);
            close(tissue, y * meal);
            close(waste, (1.0 - y) * meal);
            close(tissue + waste, debit);
        }
    }
}

#[test]
fn two_riders_share_the_hosts_daily_allowance() {
    let (mut f, host, _) = riding(0.6, 2);
    let before = animal(&f, host);
    f.in_stage(|c, b| maintenance::drain_riders(c, b, 2));
    let after = animal(&f, host);
    let lost = before.reserve + before.body - (after.reserve + after.body);
    assert!(lost > 0.0 && lost <= 1.0 / 64.0, "host paid {lost}, allowance is 1/64");
}

#[test]
fn a_hatchling_only_takes_a_host_that_can_fund_its_demand() {
    for (size, bears) in [(0.29999, false), (0.30, true), (0.30001, true)] {
        let w = clock_off(612);
        let mut plants = Flora::new(FloraConfig::default());
        let mut c = hunting_config();
        c.hatch_chance_per_dusk = 1.0;
        c.parasite_take_body_per_day = 1.0;
        c.parasite_host_bear_per_day = 0.35;
        c.founders[LJ.index()].core.body_max = 2.1;
        c.founders[LJ.index()].core.birth_body = 0.6;
        c.founders[LJ.index()].core.birth_cost = 0.3;
        c.founders[LJ.index()].core.reproduction.egg_organic = 0.125;
        c.founders[LJ.index()].core.body_min = 0.105;
        let mut f = Fauna::new(c);
        let host = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
        f.body_mut(host).body = size;
        place(&mut f, host, 16.5 * VOXEL_M, 6.5 * VOXEL_M, EAST);
        bury(&mut f, &w);
        f.tick = 100;
        wake_egg(&mut f);
        let ids = dusk(&mut f, &w, &mut plants);
        assert_eq!(ids.len(), 1);
        assert_eq!(animal(&f, ids[0]).attached.map(|a| a.host), bears.then_some(host));
    }
}

fn mother_config() -> FaunaConfig {
    let mut c = hunting_config();
    c.life.ecological_day_s = 2.0 * DT;
    let p = &mut c.founders[LJ.index()];
    p.core.maintenance_per_s = 0.0;
    p.motor_respiration_per_s = 0.0;
    p.core.growth_max_per_s = 0.0;
    p.core.reproduction.clutch_max = 1;
    p.core.reproduction.clutch_hold_max_s = 0.0;
    p.core.reproduction.surplus_hold_s = DT;
    p.core.reproduction.birth_interval_s = 6.0 * c.life.ecological_day_s;
    c
}

#[test]
fn recovery_starts_on_first_and_every_later_payment() {
    let w = clock_off(613);
    let mut plants = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(mother_config());
    let id = introduce(&mut f, &w, LJ, StartingStores::FULL);
    drive(&mut f, id, 0.0, false);
    // Delay the first clutch by withholding food. Feeding restores eligibility immediately.
    let full = animal(&f, id).reserve;
    f.body_mut(id).reserve = 0.0;
    for _ in 0..5 {
        f.step_with(&w, &mut plants, 1);
        assert_eq!(animal(&f, id).reproduction.refractory_ticks, 0);
        assert_eq!(f.ledger.eggs_laid, 0);
    }
    for clutch in 1..=3 {
        f.body_mut(id).reserve = full;
        f.step_with(&w, &mut plants, 1);
        assert_eq!(f.ledger.eggs_laid, clutch);
        assert_eq!(animal(&f, id).reproduction.refractory_ticks, 12);
        f.body_mut(id).reserve = full;
        for remaining in (0..12).rev() {
            f.step_with(&w, &mut plants, 1);
            assert_eq!(f.ledger.eggs_laid, clutch);
            assert_eq!(animal(&f, id).reproduction.refractory_ticks, remaining);
        }
    }
}

#[test]
fn old_mother_finishes_saved_recovery_then_pays_the_current_egg_price() {
    use ciborium::Value;
    use cubarium_voxel::statecodec;
    fn field<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
        &mut v.as_map_mut().unwrap().iter_mut().find(|(k, _)| k.as_text() == Some(name)).unwrap().1
    }
    let w = clock_off(614);
    for (saved_rate, migrated) in [(3.5e-6, true), (5.0e-6, true), (2.75e-6, false)] {
        let mut plants = Flora::new(FloraConfig::default());
        let mut c = mother_config();
        c.predation.egg_upkeep_per_s = saved_rate;
        c.founders[LJ.index()].core.reserve_cap = 0.6;
        let rule = &mut c.founders[LJ.index()].core.reproduction;
        rule.egg_organic = 0.156;
        rule.birth_interval_s = 7200.0;
        let mut f = Fauna::new(c);
        let id = introduce(&mut f, &w, LJ, StartingStores::FULL);
        f.step_with(&w, &mut plants, 1);
        assert_eq!(f.ledger.eggs_laid, 1);
        close(f.clutches[0].organic, 0.156);
        f.body_mut(id).reproduction.refractory_ticks = 3;
        // Reconstruct the named pre-C envelope. Its writer knew neither the three new
        // knobs nor that the historical egg rates would subsequently be retired.
        let mut env: Value = statecodec::decode(&f.save()).unwrap();
        *field(&mut env, "explicit_retired") = Value::Array(vec![]);
        let blob = field(&mut env, "config");
        let mut doc: Value = ciborium::from_reader(blob.as_bytes().unwrap().as_slice()).unwrap();
        for name in ["parasite_tissue_yield", "hatchling_carcass_range_fraction", "hatchling_carrion_throughput_fraction"] {
            let map = doc.as_map_mut().unwrap();
            let len = map.len();
            map.retain(|(k, _)| k.as_text() != Some(name));
            assert_eq!(map.len(), len - 1);
        }
        let mut bytes = vec![];
        ciborium::into_writer(&doc, &mut bytes).unwrap();
        *blob = Value::Bytes(bytes);
        let mut back = Fauna::load(&statecodec::encode(&env)).unwrap();
        let current = FaunaConfig::default();
        let price = current.founder(LJ).core.reproduction.egg_organic;
        let rate = if migrated { current.predation.egg_upkeep_per_s } else { saved_rate };
        assert_eq!(back.config().predation.egg_upkeep_per_s, rate);
        assert_eq!(back.clutches, f.clutches);
        assert_eq!(animal(&back, id).reproduction.refractory_ticks, 3);
        for _ in 0..3 {
            back.step_with(&w, &mut plants, 1);
            assert_eq!(back.ledger.eggs_laid, 1);
        }
        back.step_with(&w, &mut plants, 1);
        assert_eq!(back.ledger.eggs_laid, 2);
        close(back.clutches[0].organic, 0.156 * (1.0 - rate * DT).powi(4));
        close(back.clutches[1].organic, price);
        assert_eq!(animal(&back, id).reproduction.refractory_ticks,
                   (current.founder(LJ).core.reproduction.birth_interval_s / DT).ceil() as u64);
    }
}

/// LJ-GROW (Wrysk 2026-12-02, "yah 2 days is fine"; 2026-12-07, "yah merge lanternjaws"): a
/// world saved when the derived gap was 0.35 of a biological year (10,080 s at the shipped
/// clocks) loads with the current gap, while a mother part-way through her saved recovery
/// keeps her own clock; a gap the save marks as chosen stays.
#[test]
fn pre_change_gap_follows_the_default_and_a_saved_recovery_keeps_its_clock() {
    use ciborium::Value;
    use cubarium_voxel::statecodec;
    use cubarium_voxel::weather::EcologyClocks;
    let old_gap_s = 0.35 * EcologyClocks::DEFAULT.bio_year_s;
    let current = FaunaConfig::default().founder(LJ).core.reproduction.birth_interval_s;
    assert_ne!(current, old_gap_s, "fixture: the old gap is no longer the default");
    let w = clock_off(615);
    for chosen in [false, true] {
        let mut plants = Flora::new(FloraConfig::default());
        let mut c = mother_config();
        c.founders[LJ.index()].core.reproduction.birth_interval_s = old_gap_s;
        let mut f = Fauna::new(c);
        let id = introduce(&mut f, &w, LJ, StartingStores::FULL);
        f.step_with(&w, &mut plants, 1);
        assert_eq!(f.ledger.eggs_laid, 1, "fixture: the mother lays and starts her recovery");
        let saved_clock = 1_000_000;
        f.body_mut(id).reproduction.refractory_ticks = saved_clock;
        let mut env: Value = statecodec::decode(&f.save()).unwrap();
        if !chosen {
            // A writer before the change saw 10,080 as its default, so never marked it chosen.
            for (k, v) in env.as_map_mut().unwrap().iter_mut() {
                if k.as_text() == Some("explicit_retired") {
                    *v = Value::Array(vec![]);
                }
            }
        }
        let back = Fauna::load(&statecodec::encode(&env)).unwrap();
        let gap = back.config().founder(LJ).core.reproduction.birth_interval_s;
        assert_eq!(gap, if chosen { old_gap_s } else { current });
        assert_eq!(animal(&back, id).reproduction.refractory_ticks, saved_clock);
    }
}

#[test]
fn recovery_ride_meal_and_egg_bank_continue_byte_for_byte() {
    use cubarium_voxel_flora::{Taken, snapshot as flora_save};
    use cubarium_voxel::snapshot as terrain_save;
    use crate::Food;
    bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(8).build());
    for threads in [1, 2, 8] {
        let mut w = clock_off(615);
        let mut plants = Flora::new(FloraConfig::default());
        let mut c = mother_config();
        // Keep ecological upkeep and the ride on ordinary time in this clock test.
        c.life.ecological_day_s = 7200.0;
        let mut f = Fauna::new(c);
        let mother = introduce(&mut f, &w, LJ, StartingStores::FULL);
        let host = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
        let rider = introduce(&mut f, &w, LJ, StartingStores::FULL);
        let eater = introduce(&mut f, &w, LJ, StartingStores::FULL);
        let lj_min = f.config().founder(LJ).core.body_min;
        let lj_rcap = f.config().founder(LJ).core.reserve_cap;
        for id in [rider, eater] {
            let mut a = f.body_mut(id);
            a.body = lj_min;
            a.reserve = 0.5 * lj_rcap * lj_min;
        }
        f.body_mut(rider).attached = Some(Attachment { host });
        let meat = Food::Carrion.index();
        f.body_mut(eater).stomach.pools[meat] = Taken { organic: 0.01, mineral: 0.001, energy: 0.02 };
        let step = |w: &mut World, p: &mut Flora, f: &mut Fauna| {
            w.step();
            p.step(w);
            f.step_with(w, p, threads);
        };
        for _ in 0..3 { step(&mut w, &mut plants, &mut f); }
        assert_eq!(f.ledger.eggs_laid, 1);
        assert_eq!(animal(&f, mother).reproduction.refractory_ticks, 10);
        assert_eq!(animal(&f, rider).attached, Some(Attachment { host }));
        assert!(f.ledger.parasite_taken_organic > 0.0);
        let meal = animal(&f, eater).stomach.pools[meat].organic;
        assert!(meal > 0.0 && meal < 0.01);
        let mut w2 = terrain_save::decode(&terrain_save::encode(&w)).unwrap();
        let mut p2 = flora_save::decode_in_world(&flora_save::encode(&plants), &w2).unwrap();
        let mut f2 = Fauna::load(&f.save()).unwrap();
        for t in 1..=13 {
            step(&mut w, &mut plants, &mut f);
            step(&mut w2, &mut p2, &mut f2);
            assert!(f.save() == f2.save(), "fauna, {threads} threads, tick +{t}");
            assert!(flora_save::encode(&plants) == flora_save::encode(&p2), "flora, {threads} threads, tick +{t}");
            assert!(terrain_save::encode(&w) == terrain_save::encode(&w2), "terrain, {threads} threads, tick +{t}");
        }
        assert_eq!(f.ledger.eggs_laid, 2);
    }
}

/// REMAINS: a littershredder's body holding 1 organic unit, lying on `site`.
fn carrion(fauna: &mut Fauna, site: Site, voxel_m: f64) {
    fauna.lay_remains(site, Founder::Blind, 1.0, 0.0, voxel_m);
}

#[test]
fn perception_boundary_and_gut_flow_converge_at_breeding_size() {
    use crate::{Food, perception};
    use cubarium_voxel_flora::Taken;
    let w = clock_off(616);
    let mut c = hunting_config();
    c.hunt.carcass_scan_m = 4.0;
    c.hatchling_carcass_range_fraction = 0.25;
    c.hatchling_carrion_throughput_fraction = 0.5;
    c.hatchling_ramp_end_fraction = 1.0; // the ramp runs to breeding size (C's shape)
    let meat = Food::Carrion.index();
    let p = &mut c.founders[LJ.index()];
    p.core.body_max = 2.1;
    p.core.birth_cost = 0.3;
    p.core.reproduction.egg_organic = 0.15;
    p.core.body_min = 0.125;
    p.core.birth_body = 0.625;
    p.gut.mass_exponent = 1.0; // no allometric scaling of throughput per unit of body
    p.gut.digestion_s[meat] = 4.0 * DT;
    let mut f = Fauna::new(c);
    let site = Site { x: 32, ..EGG };
    carrion(&mut f, site, w.config().voxel_m);
    let id = introduce(&mut f, &w, LJ, StartingStores::FULL);
    for growth in [0.0_f64, 0.25, 0.5, 0.75, 1023.0/1024.0, 1.0, 1.25] {
        let filled = growth.min(1.0);
        let radius = 1.0 + 3.0 * filled;
        {
            let mut a = f.body_mut(id);
            a.body = 0.125 + 0.5 * growth;
            a.reserve = 0.0;
            a.stomach.pools[meat] = Taken { organic: 0.01, mineral: 0.002, energy: 0.02 };
        }
        for (offset, visible) in [(0.0, true), (1.0/4096.0, false)] {
            place(&mut f, id, 32.5 * VOXEL_M - radius - offset, 6.5 * VOXEL_M, EAST);
            f.lane(|cx| perception::refresh(cx, 0, &w.view(), None,
                perception::Want { carcasses: true, ..Default::default() }));
            let seen = f.percept(id).unwrap().carcass_ids().any(|c| f.view().remains.iter().any(|r| r.id == c && r.site == site));
            assert_eq!(seen, visible, "growth {growth}, offset {offset}");
        }
        f.in_stage(|c,b| maintenance::digest(c,b,1));
        // A quarter of a full-speed meal per tick. Juvenile efficiency starts at half.
        close(0.01 - animal(&f, id).stomach.pools[meat].organic, 0.01 / 4.0 * (0.5 + 0.5 * filled));
    }
}

#[test]
fn a_fresh_free_hatchling_lives_on_its_yolk_then_needs_a_meal() {
    use crate::{Departure, Food};
    for fed in [false, true] {
        let w = clock_off(617);
        let mut c = hunting_config();
        c.life.ecological_day_s = 16.0 * DT;
        c.hatch_chance_per_dusk = 1.0;
        c.parasite_switch_give_up_s = DT;
        let p = &mut c.founders[LJ.index()];
        p.core.body_max = 2.1;
        p.core.birth_body = 0.6;
        p.core.birth_cost = 0.3;
        p.core.body_min = 0.105;
        p.core.reproduction.egg_organic = 0.125;
        p.core.maintenance_per_s = 0.07 / c.life.ecological_day_s;
        p.motor_respiration_per_s = 0.0;
        p.core.reserve_cap = 0.6;
        p.core.growth_reserve_floor = 0.4; // 0.0252 buffer, above the 0.020 yolk
        p.core.growth_max_per_s = 0.01 / DT;
        p.gut.bite_per_body_s = 0.5 / DT;
        p.gut.digestion_s[Food::Carrion.index()] = 2.0 * DT;
        let mut f = Fauna::new(c);
        let mut plants = Flora::new(FloraConfig::default());
        bury(&mut f, &w);
        f.tick = 10;
        wake_egg(&mut f);
        let ids = dusk(&mut f, &w, &mut plants);
        assert_eq!(ids.len(), 1);
        let id = ids[0];
        let a = animal(&f, id);
        close(a.reserve, 0.020);
        assert!(a.attached.is_none());
        if fed {
            let g = f.config().founder(LJ).body_at(a.body);
            let (x, z) = crate::body::mouth_columns(&w.view(), &a.pose, &g)[0];
            carrion(&mut f, Site { x: x as u32, z, ..EGG }, w.config().voxel_m);
            assert!(crate::hunt::mouth_on_carcass(&f.view().remains, &w.view(), &a, &g, None));
        }
        f.set_controller(id, crate::controller::heuristic(LJ, f.config().teachers));
        // 0.020 / (0.105 * 0.07) = 2.721 awake days. At 16 ticks/day, the
        // reserve covers 43 complete ticks. Tick 44 first consumes structure.
        for t in 1..=64 {
            f.step_with(&w, &mut plants, 1);
            if !fed && t == 44 {
                assert!(f.view().animal(id).is_none());
                assert_eq!(f.ledger.departed_founder(LJ, Departure::Starved), 1);
                assert_eq!(f.ledger.eaten_carrion_by_founder[LJ.index()], 0.0);
                break;
            }
            assert!(f.view().animal(id).is_some(), "fed={fed}, tick {t}");
        }
        if fed {
            assert!(f.ledger.eaten_carrion_by_founder[LJ.index()] > 0.0);
            assert!(animal(&f, id).body > 0.105);
            assert_eq!(f.ledger.departed_founder(LJ, Departure::Starved), 0);
        }
    }
}

#[test]
fn last_dusk_after_a_long_dormancy_still_makes_a_living_young() {
    // Use 0.5x, 1x and 2x the current median viability and take the actual egg stock,
    // body minimum and respiration from the table. Fold prior ticks analytically.
    let med = hunting_config().predation.egg_viability_median_s;
    for seconds in [0.5 * med, med, 2.0 * med] {
        let w = clock_off(618);
        let mut plants = Flora::new(FloraConfig::default());
        let mut c = hunting_config();
        c.hatch_chance_per_dusk = 1.0;
        let min = c.founder(LJ).core.body_min;
        let keep = 1.0 - c.predation.egg_upkeep_per_s * DT;
        let mut f = Fauna::new(c);
        bury(&mut f, &w);
        let laid = f.clutches[0];
        let deadline = (seconds / DT).round() as u64;
        f.tick = deadline - 1;
        wake_egg(&mut f);
        let e = &mut f.clutches[0];
        let previous = keep.powf((deadline - 2) as f64);
        e.organic *= previous;
        e.energy *= previous;
        f.in_stage(|c,b| maintenance::egg_upkeep(&mut b.apply(c)));
        let young = dusk(&mut f, &w, &mut plants);
        assert_eq!(young.len(), 1, "deadline {deadline}");
        let a = animal(&f, young[0]);
        close(a.body, min);
        close(a.reserve, laid.organic * previous * keep - min);
        close(a.energy, laid.energy * previous * keep);
        close(a.mineral, laid.mineral);
        assert_eq!(f.ledger.eggs_died, 0);
    }
}

#[test]
fn the_lineage_ceiling_refuses_a_clutch_without_removing_any_living_animal() {
    let w = clock_off(619);
    let mut plants = Flora::new(FloraConfig::default());
    let mut c = mother_config();
    c.lineage_body_ceiling = 1;
    let mut f = Fauna::new(c);
    let ids = [0, 1].map(|_| introduce(&mut f, &w, LJ, StartingStores::FULL));
    for _ in 0..3 { f.step_with(&w, &mut plants, 1); }
    assert!(ids.iter().all(|&id| f.view().animal(id).is_some()));
    assert!(f.ledger.ceiling_refusals_by_founder[LJ.index()] >= 2);
    assert_eq!(f.ledger.eggs_laid, 0);
    assert_eq!(f.ledger.deaths, 0);
}

#[test]
fn respiration_follows_the_eggs_dormancy_and_leaves_incubating_eggs_alone() {
    let w = clock_off(620);
    let mut c = hunting_config();
    // Make a second egg layer bank its eggs in this world to expose the scope of the knob.
    c.founders[Founder::Blind.index()].core.reproduction.dormant = true;
    c.predation.egg_upkeep_per_s = 0.125 / DT;
    let mut f = Fauna::new(c);
    bury(&mut f, &w);
    assert!(f.apply(&w, Command::BuryClutch { site: EGG, lineage: Founder::Blind, eggs: 1 }));
    let mut incubating = f.clutches[1];
    incubating.dormancy = None;
    f.clutches.push(incubating);
    let original = f.clutches.clone();
    f.in_stage(|c,b| maintenance::egg_upkeep(&mut b.apply(c)));
    for (i, keep) in [(0, 0.875), (1, 0.875), (2, 1.0)] {
        close(f.clutches[i].organic, original[i].organic * keep);
        close(f.clutches[i].energy, original[i].energy * keep);
        close(f.clutches[i].mineral, original[i].mineral);
    }
}
