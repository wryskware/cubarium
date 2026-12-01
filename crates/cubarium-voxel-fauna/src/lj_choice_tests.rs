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
    for (size, bears) in [(0.29999, false), (0.30001, true)] {
        let w = clock_off(612);
        let mut plants = Flora::new(FloraConfig::default());
        let mut c = hunting_config();
        c.hatch_chance_per_dusk = 1.0;
        c.parasite_take_body_per_day = 1.0;
        c.parasite_host_bear_per_day = 0.35;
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
