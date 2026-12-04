//! Independent mechanism tests: hand-built groups and a compressed breeding clock.
//! None of the assertions depend on shipped ecological tuning.

#[path = "vh_stay_tests.rs"]
mod independent_vh_stay;

use super::predation_fixture::*;
use super::{disperse, grow};
use crate::{
    Dispersal, DispersalAt, Escrow, Fauna, FaunaConfig, Founder, GutSeedLot, Reproduction,
    SeedPlant, StartingStores,
};
use cubarium_voxel::weather::{Climate, DayClock, DayMode};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const L: Founder = Founder::Browser;
const V: Founder = Founder::Chorister;

fn configuration(founder: Founder, maximum: u32, at: DispersalAt) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[founder.index()];
    p.dispersal = Dispersal {
        enabled: true,
        group_max: maximum,
        at,
    };
    p.herding.young_only = true;
    p.herding.comfort_m = 0.75;
    p.core.growth_max_per_s = p.core.birth_body / super::DT;
    p.core.growth_reserve_floor = 0.0;
    c
}

fn flora() -> Flora {
    Flora::new(FloraConfig {
        litter_energy_cap: 1000.0,
        ..FloraConfig::default()
    })
}

fn member(fauna: &mut Fauna, world: &World, founder: Founder, x: f64, z: f64, young: bool) -> u64 {
    let id = introduce(fauna, world, founder, StartingStores::FULL);
    place(fauna, id, x, z, EAST);
    if young {
        let birth = fauna.config.founder(founder).core.birth_body;
        let mut a = animal_mut(fauna, id);
        a.body = birth * 0.9;
        a.reserve = birth * 2.0;
    }
    id
}

fn grow_and_disperse(fauna: &mut Fauna, world: &World, flora: &mut Flora) -> Vec<u64> {
    let crossed = fauna.in_stage(|c, b| grow(c, b, 1));
    fauna.lane(|cx| disperse(cx, &world.view(), flora, &crossed, DispersalAt::Adult));
    crossed
}

fn alive(fauna: &Fauna, id: u64) -> bool {
    fauna.view().animal(id).is_some()
}

fn near(left: f64, right: f64) {
    assert!(
        (left - right).abs() <= 1e-11 * left.abs().max(right.abs()).max(1.0),
        "{left} differs from {right}"
    );
}

#[test]
fn adulthood_dispersal_requires_strictly_more_than_the_group_limit() {
    for maximum in [1, 2, 3] {
        let world = clock_off(501);
        let mut f = Fauna::new(configuration(L, maximum, DispersalAt::Adult));
        let mut plants = flora();
        let parent = member(&mut f, &world, L, 2.0, 1.5, false);
        let calf = member(&mut f, &world, L, 2.1, 1.5, true);
        let crossed = grow_and_disperse(&mut f, &world, &mut plants);
        assert_eq!(crossed, vec![calf]);
        assert!(alive(&f, parent), "an established adult is never selected");
        assert_eq!(alive(&f, calf), maximum >= 2);
        assert_eq!(
            f.ledger.dispersed_by_founder[L.index()],
            u64::from(maximum < 2)
        );
        assert_eq!(f.ledger.deaths_accounted(), 0);
    }
}

#[test]
fn a_group_over_its_limit_does_not_remove_established_adults_on_a_later_tick() {
    let world = clock_off(502);
    let mut f = Fauna::new(configuration(L, 1, DispersalAt::Adult));
    let mut plants = flora();
    let parent = member(&mut f, &world, L, 2.0, 1.5, false);
    let adult = member(&mut f, &world, L, 2.1, 1.5, false);
    assert!(grow_and_disperse(&mut f, &world, &mut plants).is_empty());
    assert!(alive(&f, parent) && alive(&f, adult));
    assert_eq!(f.ledger.dispersed_by_founder[L.index()], 0);
}

#[test]
fn simultaneous_maturations_a_calf_that_stays_counts_for_the_next() {
    let world = clock_off(503);
    let mut f = Fauna::new(configuration(L, 2, DispersalAt::Adult));
    let mut plants = flora();
    let parent = member(&mut f, &world, L, 2.0, 1.5, false);
    let one = member(&mut f, &world, L, 2.1, 1.5, true);
    let two = member(&mut f, &world, L, 2.2, 1.5, true);
    let crossed = grow_and_disperse(&mut f, &world, &mut plants);
    assert_eq!(crossed, vec![one, two]);
    assert!(alive(&f, parent));
    assert!(alive(&f, one), "parent plus the first calf is the limit");
    assert!(!alive(&f, two), "the first calf now counts as established");
    assert_eq!(f.ledger.dispersed_by_founder[L.index()], 1);
}

#[test]
fn the_herd_is_every_adult_chained_within_comfort_and_only_adults_count() {
    // comfort_m is 0.75. Adults at 2.0, 2.6 and 3.2 form one herd by chain although the
    // ends are 1.2 m apart; the calf at 3.7 is beside the last only.
    for (adults, maximum, leaves) in [(3usize, 3u32, true), (3, 4, false), (2, 3, false), (2, 2, true)] {
        let world = clock_off(504);
        let mut f = Fauna::new(configuration(L, maximum, DispersalAt::Adult));
        let mut plants = flora();
        let xs = [3.2, 2.6, 2.0];
        let kept: Vec<u64> = xs[..adults]
            .iter()
            .map(|&x| member(&mut f, &world, L, x, 1.5, false))
            .collect();
        let calf = member(&mut f, &world, L, 3.7, 1.5, true);
        // Dependent young in the herd never count, however many.
        for x in [2.3, 2.9, 3.4] {
            let y = member(&mut f, &world, L, x, 1.5, true);
            animal_mut(&mut f, y).reserve = 0.0;
        }
        let crossed = grow_and_disperse(&mut f, &world, &mut plants);
        assert_eq!(crossed, vec![calf]);
        assert!(kept.iter().all(|&id| alive(&f, id)), "adults never leave");
        assert_eq!(!alive(&f, calf), leaves, "{adults} adults, limit {maximum}");
        assert_eq!(f.ledger.deaths_accounted(), 0);
    }
}

#[test]
fn separate_herds_are_counted_separately_and_x_wraps() {
    let world = clock_off(505);
    let ring = f64::from(world.config().width) * world.config().voxel_m;
    let mut f = Fauna::new(configuration(L, 2, DispersalAt::Adult));
    let mut plants = flora();
    // Herd one straddles the seam: adults at 0.1 and ring - 0.3, a calf at ring - 0.8.
    let a = member(&mut f, &world, L, 0.1, 1.5, false);
    let b = member(&mut f, &world, L, ring - 0.3, 1.5, false);
    let seam_calf = member(&mut f, &world, L, ring - 0.8, 1.5, true);
    // Herd two, far away: one adult and its calf.
    let c = member(&mut f, &world, L, 6.0, 1.5, false);
    let far_calf = member(&mut f, &world, L, 6.3, 1.5, true);
    grow_and_disperse(&mut f, &world, &mut plants);
    assert!(alive(&f, a) && alive(&f, b) && alive(&f, c));
    assert!(!alive(&f, seam_calf), "two adults across the seam plus the calf exceed 2");
    assert!(alive(&f, far_calf), "the far herd has one adult plus its calf");
    assert_eq!(f.ledger.dispersed_by_founder[L.index()], 1);
}

#[test]
fn herd_labels_join_chains_and_wrap_x() {
    let world = clock_off(512);
    let ring = f64::from(world.config().width) * world.config().voxel_m;
    let mut f = Fauna::new(FaunaConfig::default());
    for x in [0.2, ring - 0.2, 5.0, 5.5, 6.0, 9.0] {
        member(&mut f, &world, L, x, 1.5, false);
    }
    let refs: Vec<&crate::Animal> = f.animals().iter().collect();
    assert_eq!(crate::herd_labels(&refs, 0.6, world.config().wrap_m()), vec![0, 0, 2, 2, 2, 5]);
    assert_eq!(crate::herd_labels(&refs, 0.3, world.config().wrap_m()), vec![0, 1, 2, 3, 4, 5]);
}

#[test]
fn dispersal_transfers_every_inventory_to_the_leavers_face_without_an_external_term() {
    let world = clock_off(505);
    let mut f = Fauna::new(configuration(L, 1, DispersalAt::Adult));
    let mut plants = flora();
    member(&mut f, &world, L, 2.0, 1.5, false);
    let calf = member(&mut f, &world, L, 2.1, 1.5, true);
    let mut a = animal_mut(&mut f, calf);
    a.gut = Taken {
        organic: 0.07,
        mineral: 0.02,
        energy: 0.03,
    };
    a.stomach.pools[crate::Food::Foliage.index()] = Taken {
        organic: 0.11,
        mineral: 0.04,
        energy: 0.05,
    };
    a.gut_seeds.lots[0] = GutSeedLot {
        plant: Some(SeedPlant::Latticevine),
        organic: 0.13,
        mineral: 0.06,
        energy: 0.07,
        source: a.site,
        ..GutSeedLot::default()
    };
    a.reproduction.escrow = Some(Escrow {
        organic: 0.17,
        mineral: 0.08,
        energy: 0.09,
        ..Escrow::default()
    });
    drop(a);
    let held = animal(&f, calf);
    let before = [f.view().organic(), f.view().mineral(), f.view().energy()];
    let seeded_mineral = plants.view().ledger.seeded_mineral_in;
    let removed = [
        f.ledger.removed_organic_out,
        f.ledger.removed_mineral_out,
        f.ledger.removed_energy_out,
    ];
    grow_and_disperse(&mut f, &world, &mut plants);
    let g = plants.view().ground_at(held.site).unwrap().clone();
    let parcel = [
        held.stored_organic(),
        held.stored_mineral(),
        held.stored_energy(),
    ];
    let after = [f.view().organic(), f.view().mineral(), f.view().energy()];
    for i in 0..3 {
        near(before[i] - after[i], parcel[i]);
    }
    near(g.litter, parcel[0]);
    near(g.litter_mineral, parcel[1]);
    near(plants.view().ledger.seeded_mineral_in, seeded_mineral);
    near(g.litter_energy, parcel[2]);
    near(f.ledger.deposited_organic_out, parcel[0]);
    near(f.ledger.deposited_mineral_out, parcel[1]);
    near(f.ledger.deposited_energy_out, parcel[2]);
    assert_eq!(
        [
            f.ledger.removed_organic_out,
            f.ledger.removed_mineral_out,
            f.ledger.removed_energy_out
        ],
        removed
    );
    assert_eq!(f.ledger.deaths_accounted(), 0);
    assert_eq!(f.ledger.dispersed_by_founder[L.index()], 1);
}

#[test]
fn disabling_dispersal_matches_growth_without_a_dispersal_call() {
    let world = clock_off(506);
    let mut config = configuration(L, 1, DispersalAt::Adult);
    config.founders[L.index()].dispersal.enabled = false;
    let mut f = Fauna::new(config);
    member(&mut f, &world, L, 2.0, 1.5, false);
    member(&mut f, &world, L, 2.1, 1.5, true);
    let mut baseline = Fauna::load(&f.save()).expect("fixture loads");
    let mut plants = flora();
    for _ in 0..3 {
        baseline.in_stage(|c, b| grow(c, b, 1));
        grow_and_disperse(&mut f, &world, &mut plants);
        assert_eq!(
            f.save(),
            baseline.save(),
            "off follows the ordinary growth path"
        );
        assert_eq!(f.ledger.dispersed_by_founder[L.index()], 0);
        assert!(plants.view().ground.is_empty());
    }
}

fn independence(f: &mut Fauna, world: &World, plants: &mut Flora) {
    let before: Vec<u64> = f
        .animals()
        .iter()
        .filter(|a| crate::test_social::born_hound(a))
        .map(|a| a.id)
        .collect();
    f.lane(|cx| crate::pack::upkeep(cx, &world.view()));
    let transitioned: Vec<u64> = before
        .into_iter()
        .filter(|&id| {
            f.view()
                .animal(id)
                .is_some_and(|a| crate::test_social::founded_hound(a))
        })
        .collect();
    f.lane(|cx| disperse(
        cx,
        &world.view(),
        plants,
        &transitioned,
        DispersalAt::Independent,
    ));
}

#[test]
fn repeated_veilhound_cohorts_all_stay_whatever_the_limit() {
    // BONDS stage 1 rewrite (owner's decision: no pack-size limit, nothing removes a hound):
    // every cohort comes of age at the den and stays, the founders too.
    let world = clock_off(507);
    let mut c = configuration(V, 3, DispersalAt::Independent);
    c.founders[V.index()].core.reserve_cap = 100.0;
    let p = c.founders[V.index()].pack.as_mut().unwrap();
    p.pack_size = 2;
    p.independence_age_s = 0.1;
    let mut f = Fauna::new(c);
    assert!(f.apply(
        &world,
        crate::Command::FoundPack {
            den: Site {
                x: 8,
                y: SURFACE_Y,
                z: 6
            },
            founder: V,
            stores: StartingStores::FULL,
            heading_rad: EAST
        }
    ));
    let pack = crate::test_social::carrier(&f).expect("a carrier");
    let breeder = pack;
    let established: Vec<u64> = f.animals().iter().map(|a| a.id).collect();
    let mut plants = flora();
    for _ in 0..3 {
        f.set_reserve_fraction(breeder, 1.0);
        let pups = f.whelp(&world.view(), pack, 2).unwrap();
        independence(&mut f, &world, &mut plants);
        assert!(
            pups.iter().all(|&id| alive(&f, id)),
            "dependent pups remain"
        );
        let dependent = f
            .animals()
            .iter()
            .filter(|a| crate::test_social::born_hound(a))
            .count();
        assert!(dependent >= pups.len(), "the litter is dependent");
        for &id in &pups {
            animal_mut(&mut f, id).age_ticks = 3;
        }
        independence(&mut f, &world, &mut plants);
        assert!(pups.iter().all(|&id| alive(&f, id)), "the grown cohort stays");
        assert!(established.iter().all(|&id| alive(&f, id)));
    }
    assert_eq!(f.ledger.dispersed_by_founder[V.index()], 0, "no hound ever leaves");
    assert_eq!(f.ledger.deaths_accounted(), 0);
}

#[test]
fn an_independent_pup_stays_at_any_limit() {
    // BONDS stage 1 rewrite: the limit no longer removes a hound (was: 2 adults plus itself
    // against the limit).
    for (maximum, leaves) in [(3u32, false), (2, false)] {
        let world = clock_off(513);
        let mut c = configuration(V, maximum, DispersalAt::Independent);
        c.founders[V.index()].core.reserve_cap = 100.0;
        let p = c.founders[V.index()].pack.as_mut().unwrap();
        p.pack_size = 2;
        p.independence_age_s = 0.1;
        let mut f = Fauna::new(c);
        assert!(f.apply(
            &world,
            crate::Command::FoundPack {
                den: Site { x: 8, y: SURFACE_Y, z: 6 },
                founder: V,
                stores: StartingStores::FULL,
                heading_rad: EAST
            }
        ));
        let pack = crate::test_social::carrier(&f).expect("a carrier");
        let breeder = pack;
        let adults: Vec<u64> = f.animals().iter().map(|a| a.id).collect();
        assert_eq!(adults.len(), 2);
        f.set_reserve_fraction(breeder, 1.0);
        let pups = f.whelp(&world.view(), pack, 4).unwrap();
        assert!(pups.len() > 1, "a litter larger than one");
        let mut plants = flora();
        // One pup reaches independence; its siblings stay dependent at the den.
        animal_mut(&mut f, pups[0]).age_ticks = 3;
        independence(&mut f, &world, &mut plants);
        assert!(pups[1..].iter().all(|&id| alive(&f, id)), "dependent pups never leave");
        assert_eq!(!alive(&f, pups[0]), leaves, "2 adults plus itself against limit {maximum}");
        assert!(adults.iter().all(|&id| alive(&f, id)));
    }
}

#[test]
fn loftstrider_season_limits_conceptions_and_births_follow_gestation() {
    // 1.2 s per year lets four years fit into fewer than 100 fixture ticks.
    let mut world = World::empty(cubarium_voxel::Config {
        width: 16,
        height: 8,
        depth: 12,
        voxel_m: VOXEL_M,
        seed: 508,
        day: DayClock {
            mode: DayMode::Off,
            length_min: 0.02,
            ..DayClock::default()
        },
        climate: Climate {
            bio_year_days: 1.0,
            dry_season: false,
            dry_season_every_days: 1.0,
            dry_season_phase_days: 0.0,
            ..Climate::default()
        },
        ..cubarium_voxel::Config::default()
    });
    for z in 0..12 {
        for x in 0..16 {
            for y in 1..=SURFACE_Y {
                world.apply(cubarium_voxel::Command::SetMaterial {
                    x,
                    y,
                    z,
                    material: cubarium_voxel::Material::Soil,
                });
            }
        }
    }
    let mut c = FaunaConfig::default();
    let rule = Reproduction {
        surplus_hold_s: 0.05,
        surplus_floor: 0.0,
        gestation_s: 0.4 * world.config().climate.year_s(&world.config().day),
        birth_interval_s: 0.05,
        litters_per_year: 1,
        breeding_phase: 0.125,
        breeding_window: 0.25,
        ..Reproduction::LIVE_BIRTH_PLACEHOLDER
    };
    c.founders[L.index()].core.reproduction = rule;
    let mut f = Fauna::new(c);
    let parent = introduce(&mut f, &world, L, StartingStores::FULL);
    let mut openings = Vec::new();
    let mut births = Vec::new();
    let year_s = world.config().climate.year_s(&world.config().day);
    let year_ticks = (year_s / super::DT).round() as u64;
    for tick in 0..4 * year_ticks {
        let index = f.animals().iter().position(|a| a.id == parent).unwrap();
        let sc = crate::body::effective_config(&f.config, &f.animals()[index]);
        f.body_mut(f.animals()[index].id).reserve = sc.reproduction.package_cost(&sc) * 10.0;
        super::advance_eligibility(&mut f, index, &sc, &rule);
        let opened = f.ledger.gestations_opened;
        let mut newborns = Vec::new();
        let year = world.view().year();
        f.lane(|cx| super::gestate(
            cx,
            index,
            &sc,
            &rule,
            (world.config().seed, year),
            &mut newborns,
        ));
        if f.ledger.gestations_opened > opened {
            let y = year.unwrap();
            let distance = (y.phase - rule.breeding_phase).rem_euclid(1.0);
            assert!(
                distance < rule.breeding_window,
                "conception outside the window"
            );
            openings.push((tick, y.number));
        }
        if !newborns.is_empty() {
            births.push(tick);
        }
        world.advance_tick();
    }
    assert_eq!(
        openings.len(),
        4,
        "one well-funded conception in each fixture year"
    );
    assert_eq!(births.len(), openings.len());
    for ((opened, year), born) in openings.iter().zip(&births) {
        assert_eq!(*born - *opened, rule.gestation_ticks() - 1);
        assert!(
            openings.iter().filter(|(_, y)| y == year).count() <= rule.litters_per_year as usize
        );
        let phase = (*born % year_ticks) as f64 / year_ticks as f64;
        assert!(
            (phase - rule.breeding_phase).rem_euclid(1.0) >= rule.breeding_window,
            "the gate controls conception; birth can follow outside the window"
        );
    }
}

#[test]
fn a_pack_breeder_is_protected_even_if_it_is_a_transition_candidate() {
    let world = clock_off(509);
    let mut c = configuration(V, 1, DispersalAt::Independent);
    c.founders[V.index()].pack.as_mut().unwrap().pack_size = 2;
    let mut f = Fauna::new(c);
    assert!(f.apply(
        &world,
        crate::Command::FoundPack {
            den: Site {
                x: 8,
                y: SURFACE_Y,
                z: 6
            },
            founder: V,
            stores: StartingStores::FULL,
            heading_rad: EAST,
        }
    ));
    let breeder = crate::test_social::carrier(&f).expect("a carrier");
    let mut plants = flora();
    f.lane(|cx| disperse(
        cx,
        &world.view(),
        &mut plants,
        &[breeder],
        DispersalAt::Independent,
    ));
    assert!(alive(&f, breeder));
    assert_eq!(f.ledger.dispersed_by_founder[V.index()], 0);
    assert!(plants.view().ground.is_empty());
}

#[test]
fn litter_energy_overflow_is_heat_and_the_whole_closed_world_still_conserves() {
    let world = clock_off(510);
    let mut f = Fauna::new(configuration(L, 1, DispersalAt::Adult));
    let mut plants = Flora::new(FloraConfig {
        litter_energy_cap: 0.01,
        ..FloraConfig::default()
    });
    member(&mut f, &world, L, 2.0, 1.5, false);
    let calf = member(&mut f, &world, L, 2.1, 1.5, true);
    let mut a = animal_mut(&mut f, calf);
    a.energy = a.stored_organic() * 2.0;
    drop(a);
    let held = animal(&f, calf);
    grow_and_disperse(&mut f, &world, &mut plants);
    let g = plants.view().ground_at(held.site).unwrap().clone();
    assert!(plants.view().ledger.heat_out > 0.0);
    near(
        g.litter_energy + plants.view().ledger.heat_out,
        held.stored_energy(),
    );
    near(g.litter, held.stored_organic());
    near(g.litter_mineral, held.stored_mineral());
    assert_eq!(f.ledger.removed_energy_out, 0.0);
}

#[test]
fn dispersal_census_counters_survive_save_and_load() {
    let world = clock_off(511);
    let mut f = Fauna::new(configuration(L, 1, DispersalAt::Adult));
    let mut plants = flora();
    member(&mut f, &world, L, 2.0, 1.5, false);
    member(&mut f, &world, L, 2.1, 1.5, true);
    grow_and_disperse(&mut f, &world, &mut plants);
    assert_eq!(f.ledger.dispersed_by_founder[L.index()], 1);
    // Exercise every census lineage, including those absent from this tiny world.
    for founder in Founder::ALL.into_iter().filter(|&founder| founder != L) {
        f.ledger_mut().dispersed_by_founder[founder.index()] = founder.index() as u64 + 2;
    }
    let resumed = Fauna::load(&f.save()).expect("saved census loads");
    assert_eq!(resumed.ledger.dispersed_by_founder, f.ledger.dispersed_by_founder);
    assert_eq!(resumed.ledger.departed_founder(L, crate::Departure::Dispersed), 1);
    assert_eq!(resumed.ledger.departed(crate::Departure::Dispersed), f.ledger.dispersed_by_founder.iter().sum::<u64>());
    assert_eq!(resumed.ledger.deaths_accounted(), f.ledger.deaths);
    assert!(!crate::Departure::Dispersed.is_death());
    assert_eq!(resumed.save(), f.save());
}

#[test]
fn an_older_named_save_defaults_missing_dispersal_counters() {
    let f = Fauna::new(configuration(L, 1, DispersalAt::Adult));
    let mut saved: ciborium::Value = cubarium_voxel::statecodec::decode(&f.save()).unwrap();
    fn field<'a>(v: &'a mut ciborium::Value, name: &str) -> &'a mut ciborium::Value {
        let ciborium::Value::Map(fields) = v else { panic!("expected named state") };
        &mut fields.iter_mut().find(|(k, _)| k.as_text() == Some(name)).unwrap().1
    }
    let ledger = field(field(&mut saved, "fauna"), "ledger");
    let ciborium::Value::Map(fields) = ledger else { panic!("expected named ledger") };
    fields.retain(|(k, _)| k.as_text() != Some("dispersed_by_founder"));
    // Older saves also lack the new departure key in each cause map.
    fn remove_cause(v: &mut ciborium::Value) {
        if let ciborium::Value::Map(fields) = v {
            fields.retain(|(k, _)| k.as_text() != Some("dispersed"));
            for (_, value) in fields { remove_cause(value); }
        }
    }
    remove_cause(ledger);
    let resumed = Fauna::load(&cubarium_voxel::statecodec::encode(&saved)).expect("older named save loads");
    assert_eq!(resumed.ledger.dispersed_by_founder, [0; Founder::COUNT]);
    assert_eq!(resumed.ledger.births, f.ledger.births);
}

#[test]
fn dispersal_still_happens_with_all_age_herding_on() {
    // LS-DEFEND (§11.6): the herd is the group whether the pull is for calves or every age.
    for young_only in [true, false] {
        let world = clock_off(505);
        let mut c = configuration(L, 1, DispersalAt::Adult);
        c.founders[L.index()].herding.young_only = young_only;
        let mut f = Fauna::new(c);
        let mut plants = flora();
        let parent = member(&mut f, &world, L, 2.0, 1.5, false);
        let calf = member(&mut f, &world, L, 2.1, 1.5, true);
        let crossed = grow_and_disperse(&mut f, &world, &mut plants);
        assert_eq!(crossed, vec![calf]);
        assert!(alive(&f, parent));
        assert!(!alive(&f, calf), "young_only {young_only}: over its limit, the new adult leaves");
        assert_eq!(f.ledger.dispersed_by_founder[L.index()], 1);
    }
}

// VH-STAY (Wrysk 2026-10-26) judged a pack's grown young at `adult` against its places. BONDS
// stage 1 (owner's decision: no pack-size limit) rewrites these cases: a grown young stays
// whether or not a place is free.

/// A Veilhound pack of `adults` founded adults judged at `adult` against `maximum`, and a
/// litter of `pups` made independent and still growing (each below `birth_body`, with no
/// reserve to build from, so none grows until a test feeds it).
fn adult_judged_pack(seed: u64, adults: usize, maximum: u32, pups: u32) -> (World, Fauna, u64, Vec<u64>) {
    let world = clock_off(seed);
    let mut c = configuration(V, maximum, DispersalAt::Adult);
    c.founders[V.index()].core.reserve_cap = 100.0;
    c.founders[V.index()].pack.as_mut().unwrap().pack_size = adults;
    let mut f = Fauna::new(c);
    assert!(f.apply(
        &world,
        crate::Command::FoundPack {
            den: Site { x: 8, y: SURFACE_Y, z: 6 },
            founder: V,
            stores: StartingStores::FULL,
            heading_rad: EAST
        }
    ));
    let pack = crate::test_social::carrier(&f).expect("a carrier");
    assert_eq!(f.animals().len(), adults);
    let birth = f.config.founder(V).core.birth_body;
    assert!(
        f.animals().iter().all(|a| a.body >= birth),
        "founded adults are grown"
    );
    f.set_reserve_fraction(pack, 1.0);
    let young = f.whelp(&world.view(), pack, pups).unwrap();
    assert_eq!(young.len(), pups as usize);
    for &id in &young {
        let mut a = animal_mut(&mut f, id);
        a.mother = None; // independent: not a dependent young
        a.body = birth * 0.5;
        a.reserve = 0.0;
    }
    (world, f, pack, young)
}

/// Feed `id` so this tick's growth carries it through `birth_body`.
fn ready_to_mature(f: &mut Fauna, id: u64) {
    let birth = f.config.founder(V).core.birth_body;
    let mut a = animal_mut(f, id);
    a.body = birth * 0.9;
    // A full reserve (the fixture's `reserve_cap` is 100 x body), so it grows at full pace.
    a.reserve = birth * 100.0;
}

/// A founded adult other than the carrier dies (its body taken out, the survivors' slots for
/// it cleared).
fn a_member_dies(f: &mut Fauna, pack: u64, adults: &[u64]) {
    let dead = *adults.iter().find(|&&id| id != pack).unwrap();
    f.lane(|cx| {
        cx.animals.retain(|a| a.id != dead);
        cx.controllers.take(dead);
        crate::bonded::forget_dead(cx, &[dead]);
    });
    assert!(!alive(f, dead));
}

#[test]
fn a_young_maturing_into_a_full_pack_stays() {
    let (world, mut f, _, young) = adult_judged_pack(601, 3, 3, 2);
    let mut plants = flora();
    ready_to_mature(&mut f, young[0]);
    let crossed = grow_and_disperse(&mut f, &world, &mut plants);
    assert_eq!(crossed, vec![young[0]]);
    assert!(alive(&f, young[0]), "3 grown members plus itself over 3: it stays (no size limit)");
    assert!(alive(&f, young[1]), "a sibling still growing stays");
    assert_eq!(f.ledger.dispersed_by_founder[V.index()], 0);
}

#[test]
fn a_young_maturing_after_a_death_stays() {
    let (world, mut f, pack, young) = adult_judged_pack(602, 3, 3, 2);
    let adults: Vec<u64> = f
        .animals()
        .iter()
        .filter(|a| !young.contains(&a.id))
        .map(|a| a.id)
        .collect();
    a_member_dies(&mut f, pack, &adults);
    let mut plants = flora();
    ready_to_mature(&mut f, young[0]);
    let crossed = grow_and_disperse(&mut f, &world, &mut plants);
    assert_eq!(crossed, vec![young[0]]);
    assert!(alive(&f, young[0]), "2 grown members plus itself fit 3");
    assert_eq!(f.ledger.dispersed_by_founder[V.index()], 0);
}

#[test]
fn both_young_maturing_past_the_single_open_place_stay() {
    // 2 grown members against 3: one place. BONDS stage 1: both siblings stay as they mature.
    let (world, mut f, _, young) = adult_judged_pack(603, 2, 3, 2);
    let mut plants = flora();
    ready_to_mature(&mut f, young[1]);
    assert_eq!(grow_and_disperse(&mut f, &world, &mut plants), vec![young[1]]);
    assert!(alive(&f, young[1]), "the still-growing sibling does not count against it");
    assert!(alive(&f, young[0]));
    ready_to_mature(&mut f, young[0]);
    assert_eq!(grow_and_disperse(&mut f, &world, &mut plants), vec![young[0]]);
    assert!(alive(&f, young[0]), "3 grown plus itself over 3: it stays");
    assert!(alive(&f, young[1]));
    assert_eq!(f.ledger.dispersed_by_founder[V.index()], 0);
}

#[test]
fn the_breeder_never_leaves_when_judged_at_adult() {
    let (world, mut f, pack, _) = adult_judged_pack(604, 3, 1, 1);
    let breeder = pack;
    let mut plants = flora();
    ready_to_mature(&mut f, breeder);
    assert_eq!(grow_and_disperse(&mut f, &world, &mut plants), vec![breeder]);
    assert!(alive(&f, breeder), "a grown hound never leaves");
}
