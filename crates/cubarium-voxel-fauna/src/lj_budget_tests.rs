//! Lanternjaw provisioning and the fate of a rider's meal.
use super::maintenance::drain_riders;
use super::predation_fixture::{animal, clock_off, introduce};
use crate::{Attachment, DT, Fauna, FaunaConfig, Founder, StartingStores};

/// The original whole-tissue transfer cases specify complete assimilation.
pub(super) fn whole_tissue_fixture(config: FaunaConfig) -> FaunaConfig {
    FaunaConfig { parasite_tissue_yield: 1.0, ..config }
}

#[test]
fn a_partial_rider_meal_splits_the_host_debit_between_tissue_and_egesta() {
    let world = clock_off(818);
    let mut c = FaunaConfig::default();
    c.life.ecological_day_s = 10.0;
    c.parasite_take_body_per_day = 4.0;
    c.parasite_host_bear_per_day = 1.0;
    c.parasite_tissue_yield = 0.25;
    let mut f = Fauna::new(c);
    let host = introduce(&mut f, &world, Founder::Browser, StartingStores::FULL);
    let rider = introduce(&mut f, &world, Founder::Lanternjaw, StartingStores::FULL);
    {
        let mut h = f.body_mut(host);
        h.body = 8.0;
        h.reserve = 1.0;
        h.mineral = 9.0 * 0.375;
        h.energy = 9.0 * 7.0;
    }
    {
        let mut r = f.body_mut(rider);
        r.body = 1.0;
        r.attached = Some(Attachment { host });
    }
    let before = animal(&f, rider);
    let old_heat = f.ledger.heat_out;
    let old_respired = f.ledger.respired_out;
    let old_digestion = f.ledger.respired_digestion_out;
    f.in_stage(|c, b| drain_riders(c, b, 2));
    let after = animal(&f, rider);
    let gross = 0.4 * DT;
    let close = |value: f64, expected: f64| assert!((value - expected).abs() < 1e-11, "{value} vs {expected}");
    close(1.0 - animal(&f, host).reserve, gross);
    close(f.ledger.parasite_taken_organic, gross);
    assert_eq!((f.ledger.respired_out, f.ledger.respired_digestion_out, f.ledger.heat_out),
               (old_respired, old_digestion, old_heat));
    for (gain, waste, density) in [
        (after.reserve - before.reserve, after.gut.organic - before.gut.organic, 1.0),
        (after.mineral - before.mineral, after.gut.mineral - before.gut.mineral, 0.375),
        (after.energy - before.energy, after.gut.energy - before.gut.energy, 7.0),
    ] {
        close(gain, gross * density * 0.25);
        close(waste, gross * density * 0.75);
    }
}

#[test]
fn a_later_rider_gets_the_unused_part_of_the_hosts_allowance() {
    let world = clock_off(818);
    let mut c = FaunaConfig::default();
    c.parasite_max_per_host = 2;
    c.life.ecological_day_s = 4.0 * DT;
    c.parasite_host_bear_per_day = 1.0;
    c.parasite_take_body_per_day = 1.0;
    c.parasite_tissue_yield = 0.5;
    let mut f = Fauna::new(c);
    let host = introduce(&mut f, &world, Founder::Browser, StartingStores::FULL);
    {
        let mut h = f.body_mut(host);
        h.body = 1.0;
        h.reserve = 0.0;
        h.mineral = 0.125;
        h.energy = 4.0;
    }
    let riders = [0.25, 1.0].map(|mass| {
        let id = introduce(&mut f, &world, Founder::Lanternjaw, StartingStores::FULL);
        f.body_mut(id).body = mass;
        f.body_mut(id).attached = Some(Attachment { host });
        animal(&f, id)
    });
    f.in_stage(|c, b| drain_riders(c, b, 2));
    // The allowance is 1/4. The first rider wants 1/16, the second wants 1/4.
    for (before, meal) in riders.into_iter().zip([0.0625, 0.1875]) {
        let after = animal(&f, before.id);
        for (gain, waste, density) in [
            (after.reserve - before.reserve, after.gut.organic - before.gut.organic, 1.0),
            (after.mineral - before.mineral, after.gut.mineral - before.gut.mineral, 0.125),
            (after.energy - before.energy, after.gut.energy - before.gut.energy, 4.0),
        ] {
            let half = meal * density * 0.5;
            assert!((gain - half).abs() < 1e-12 && (waste - half).abs() < 1e-12);
        }
    }
    let h = animal(&f, host);
    assert_eq!((h.body, h.mineral, h.energy), (0.75, 0.09375, 3.0));
    assert_eq!(f.ledger.parasite_taken_organic, 0.25);
}

#[test]
fn a_last_dusk_hatch_keeps_the_unspent_yolk_and_all_its_mineral() {
    use super::predation_fixture::{assert_closes, SURFACE_Y};
    use crate::Command;
    use cubarium_voxel_flora::{Flora, FloraConfig, Site};

    let world = clock_off(819);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = FaunaConfig::default();
    c.hatch_quest = true;
    c.hatch_chance_per_dusk = 1.0;
    c.predation.egg_upkeep_per_s = 0.125 / DT;
    let core = &mut c.founders[Founder::Lanternjaw.index()].core;
    core.body_max = 2.5;
    core.reproduction.egg_organic = 1.0;
    core.body_min = 0.75;
    core.birth_body = 2.0;
    core.birth_cost = 1.0;
    core.n_tissue = 0.125;
    core.energy_density = 4.0;
    let mut f = Fauna::new(c);
    let site = Site { x: 16, y: SURFACE_Y, z: 6 };
    assert!(f.apply(&world, Command::BuryClutch { site, lineage: Founder::Lanternjaw, eggs: 1 }));
    let egg = f.clutches[0].dormancy.as_mut().unwrap();
    egg.viable_until_tick = 3;
    egg.threshold = 1;
    egg.hear(101, 1);
    // Two upkeep ticks leave (7/8)^2 = 49/64, just enough for 48/64 structure.
    for tick in 1..=2 {
        f.tick = tick;
        f.in_stage(|core, bodies| super::maintenance::egg_upkeep(&mut bodies.apply(core)));
    }
    let young = f.lane(|cx| {
        let mut young = Vec::new();
        super::births::dormant_eggs(cx, &world.view(), &mut flora, true, &mut young);
        assert_eq!(young.len(), 1);
        let hatchling = young.pop().unwrap();
        let id = hatchling.id;
        cx.insert(hatchling);
        id
    });
    let a = animal(&f, young);
    assert_eq!((a.body, a.reserve, a.mineral, a.energy), (0.75, 1.0 / 64.0, 0.125, 4.0 * 49.0 / 64.0));
    assert_eq!((f.ledger.respired_out, f.ledger.heat_out), (15.0 / 64.0, 4.0 * 15.0 / 64.0));
    assert_closes(&f, "last viable dusk");
}
