//! Expectations from the independent VH-STAY brief, with explicit small groups.

use crate::step::predation_fixture::{clock_off, introduce, place};
use crate::step::{disperse, grow, DT};
use crate::{Dispersal, DispersalAt, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const VEILHOUND: Founder = Founder::Chorister;
const ADULT: f64 = 1.0;
const GROWTH_PER_TICK: f64 = 0.125;

fn config(founder: Founder, maximum: u32, at: DispersalAt) -> FaunaConfig {
    let mut config = FaunaConfig::default();
    let p = &mut config.founders[founder.index()];
    p.dispersal = Dispersal {
        enabled: true,
        group_max: maximum,
        at,
    };
    p.core.birth_body = ADULT;
    p.core.body_max = 2.0 * ADULT;
    p.core.body_min = 0.05 * ADULT;
    p.core.birth_cost = 0.1 * ADULT;
    p.core.reserve_cap = 2.0;
    p.core.growth_max_per_s = GROWTH_PER_TICK / DT;
    p.core.maintenance_per_s = 0.0;
    p.core.lifespan_median_s = 0.0;
    p.herding.comfort_m = 0.75;
    if let Some(pack) = p.pack.as_mut() {
        pack.independence_age_s = 2.0 * DT;
        pack.provision_rate_per_s = 0.0;
        // Zero reserves hold growth still; unrelated pup starvation is outside this fixture.
        pack.pup_starves_on_empty = false;
    }
    config
}

struct Fixture {
    world: World,
    fauna: Fauna,
    flora: Flora,
    pack: u64,
    ids: Vec<u64>,
}

impl Fixture {
    // First member is the breeder. Tuples explicitly give (body, dependent).
    fn pack(maximum: u32, at: DispersalAt, members: &[(f64, bool)]) -> Self {
        let world = clock_off(417);
        let mut fauna = Fauna::new(config(VEILHOUND, maximum, at));
        let pack = fauna
            .found_pack_sized(
                &world,
                Site { x: 8, y: 2, z: 6 },
                VEILHOUND,
                StartingStores::FULL,
                0.0,
                members.len(),
            )
            .expect("fixture pack fits on soil");
        let ids: Vec<_> = fauna.animals().iter().map(|a| a.id).collect();
        assert_eq!(ids.len(), members.len());
        for (&id, &(body, pup)) in ids.iter().zip(members) {
            let mut a = fauna.body_mut(id);
            a.body = body;
            a.reserve = 0.0;
            // Introduction supplies a meal. These fixtures control every intake explicitly.
            a.stomach = Default::default();
            a.age_ticks = if pup { 0 } else { 3 };
            a.pack.as_mut().unwrap().pup = pup;
        }
        fauna.set_births_enabled(false);
        let flora = Flora::new(FloraConfig {
            litter_energy_cap: 1000.0,
            ..FloraConfig::default()
        });
        Self {
            world,
            fauna,
            flora,
            pack,
            ids,
        }
    }

    fn ready(&mut self, index: usize) {
        let mut a = self.fauna.body_mut(self.ids[index]);
        a.body = ADULT - GROWTH_PER_TICK;
        a.reserve = 4.0 * ADULT;
    }

    fn alive(&self, index: usize) -> bool {
        self.fauna.view().animal(self.ids[index]).is_some()
    }

    fn phases(&mut self) -> Vec<u64> {
        let matured = self.fauna.in_stage(|core, bodies| grow(core, bodies, 1));
        self.fauna.lane(|cx| {
            disperse(
                cx,
                &self.world.view(),
                &mut self.flora,
                &matured,
                DispersalAt::Adult,
            )
        });
        matured
    }

    fn tick(&mut self) {
        self.fauna.step_with(&self.world, &mut self.flora, 1);
    }
}

fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-10 * expected.abs().max(1.0),
        "expected {expected}, got {actual}"
    );
}

#[test]
fn adult_mode_waits_through_independence_and_subadult_growth() {
    let mut f = Fixture::pack(1, DispersalAt::Adult, &[(ADULT, false), (0.75, true)]);
    f.tick();
    assert!(
        f.alive(1),
        "a dependent pup stays even when the pack is full"
    );
    assert!(f.fauna.view().animal(f.ids[1]).unwrap().pack.unwrap().pup);

    f.fauna.body_mut(f.ids[1]).age_ticks = 2;
    f.tick();
    assert!(f.alive(1), "independence is not the adult judgment");
    assert!(!f.fauna.view().animal(f.ids[1]).unwrap().pack.unwrap().pup);
    assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 0);

    f.fauna.body_mut(f.ids[1]).reserve = 4.0;
    f.tick();
    assert!(
        f.alive(1),
        "growing below breeding size cannot trigger departure"
    );
    near(
        f.fauna.view().animal(f.ids[1]).unwrap().body,
        ADULT - GROWTH_PER_TICK,
    );
    f.tick();
    assert!(
        !f.alive(1),
        "the full pack rejects this pup on reaching breeding size"
    );
    assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 1);
}

#[test]
fn exactly_full_pack_keeps_the_new_adult() {
    let mut f = Fixture::pack(2, DispersalAt::Adult, &[(ADULT, false), (0.5, false)]);
    f.ready(1);
    assert_eq!(
        f.phases(),
        [f.ids[1]],
        "the test really crosses breeding size"
    );
    assert!(
        f.alive(1),
        "one grown member plus this pup exactly fills two places"
    );
    assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 0);
}

#[test]
fn growing_independent_siblings_do_not_hold_places() {
    let mut f = Fixture::pack(
        2,
        DispersalAt::Adult,
        &[(ADULT, false), (0.5, false), (0.5, false), (0.25, false)],
    );
    f.ready(1);
    assert_eq!(f.phases(), [f.ids[1]]);
    assert!(
        f.ids.iter().all(|&id| f.fauna.view().animal(id).is_some()),
        "three independent young do not occupy three grown places"
    );
}

#[test]
fn dependent_den_pups_never_hold_grown_places() {
    let mut f = Fixture::pack(
        2,
        DispersalAt::Adult,
        &[(ADULT, false), (0.5, false), (0.25, true), (1.25, true)],
    );
    f.ready(1);
    assert_eq!(f.phases(), [f.ids[1]]);
    assert!(
        f.alive(1),
        "neither den pup counts, even one above breeding size"
    );
    assert!(f.alive(2) && f.alive(3));
}

#[test]
fn later_maturer_finds_the_first_siblings_place_taken() {
    let mut f = Fixture::pack(
        2,
        DispersalAt::Adult,
        &[(ADULT, false), (0.5, false), (0.5, false)],
    );
    // The higher id matures first: birth/id order must not reserve the vacancy.
    f.ready(2);
    assert_eq!(f.phases(), [f.ids[2]]);
    assert!(f.alive(2));
    f.ready(1);
    assert_eq!(f.phases(), [f.ids[1]]);
    assert!(
        !f.alive(1),
        "the later maturer is one over the two-place limit"
    );
    assert!(f.alive(0) && f.alive(2));
    assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 1);
}

#[test]
fn simultaneous_maturers_cannot_both_take_one_place() {
    let mut f = Fixture::pack(
        2,
        DispersalAt::Adult,
        &[(ADULT, false), (0.5, false), (0.5, false)],
    );
    f.ready(1);
    f.ready(2);
    let matured = f.phases();
    assert_eq!(matured.len(), 2);
    assert!(matured.contains(&f.ids[1]) && matured.contains(&f.ids[2]));
    assert_eq!(
        usize::from(f.alive(1)) + usize::from(f.alive(2)),
        1,
        "one vacancy admits exactly one sibling; no particular tie winner is required"
    );
    assert!(f.alive(0));
    assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 1);
}

#[test]
fn retained_adult_is_not_judged_again_on_later_ticks() {
    let mut f = Fixture::pack(2, DispersalAt::Adult, &[(ADULT, false), (0.5, false)]);
    f.ready(1);
    f.tick();
    assert!(f.alive(1));
    assert!(f.fauna.view().animal(f.ids[1]).unwrap().body >= ADULT);
    f.fauna.config_mut().founders[VEILHOUND.index()]
        .dispersal
        .group_max = 1;
    for _ in 0..3 {
        f.tick();
        assert!(
            f.alive(1),
            "an accepted adult keeps its place after later crowding"
        );
    }
    assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 0);
}

#[test]
fn breeder_is_protected_even_as_a_maturation_candidate_at_zero_limit() {
    let mut f = Fixture::pack(0, DispersalAt::Adult, &[(ADULT, false), (ADULT, false)]);
    let breeder = f.fauna.pack(f.pack).unwrap().breeder.unwrap();
    assert_eq!(breeder, f.ids[0]);
    f.ready(0);
    assert_eq!(f.phases(), [breeder]);
    assert!(
        f.alive(0),
        "a genuine transition candidate still cannot evict the breeder"
    );
    assert!(f.alive(1), "established adults are not candidates");
    assert_eq!(f.fauna.pack(f.pack).unwrap().breeder, Some(breeder));
    assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 0);
}

#[test]
fn independent_mode_counts_growing_members_and_judges_only_independence() {
    for maximum in [2, 3] {
        let mut f = Fixture::pack(
            maximum,
            DispersalAt::Independent,
            &[(ADULT, false), (0.5, false), (0.5, true), (0.25, true)],
        );
        f.fauna.body_mut(f.ids[2]).age_ticks = 2;
        f.tick();
        assert_eq!(
            f.alive(2),
            maximum == 3,
            "independence counts breeder + growing independent sibling + candidate"
        );
        assert!(f.alive(0) && f.alive(1) && f.alive(3));
        assert_eq!(
            f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()],
            u64::from(maximum == 2)
        );
        if maximum == 3 {
            f.fauna.config_mut().founders[VEILHOUND.index()]
                .dispersal
                .group_max = 1;
            f.ready(2);
            f.tick();
            assert!(
                f.alive(2),
                "independent mode does not rejudge at adult size"
            );
        }
    }
}

#[test]
fn herd_adult_path_preserves_grouping_age_and_same_tick_capacity() {
    for young_only in [false, true] {
        for maximum in [1, 2] {
            let world = clock_off(418);
            let founder = Founder::Browser;
            let mut cfg = config(founder, maximum, DispersalAt::Adult);
            cfg.founders[founder.index()].herding.young_only = young_only;
            let mut fauna = Fauna::new(cfg);
            let mut ids = Vec::new();
            for (x, body, reserve) in [
                (2.0, ADULT, 0.0),
                (2.1, ADULT - GROWTH_PER_TICK, 4.0),
                (2.2, ADULT - GROWTH_PER_TICK, 4.0),
                (2.3, 0.5, 0.0),
                (5.0, ADULT, 0.0),
            ] {
                let id = introduce(&mut fauna, &world, founder, StartingStores::FULL);
                place(&mut fauna, id, x, 1.5, 0.0);
                let mut a = fauna.body_mut(id);
                a.body = body;
                a.reserve = reserve;
                assert!(a.pack.is_none());
                ids.push(id);
            }
            let mut flora = Flora::new(FloraConfig::default());
            let matured = fauna.in_stage(|core, bodies| grow(core, bodies, 1));
            assert_eq!(matured.len(), 2);
            fauna.lane(|cx| disperse(cx, &world.view(), &mut flora, &matured, DispersalAt::Adult));
            let alive = |i: usize| fauna.view().animal(ids[i]).is_some();
            assert_eq!(
                usize::from(alive(1)) + usize::from(alive(2)),
                (maximum - 1) as usize,
                "only grown members of this herd count (young_only={young_only})"
            );
            assert!(alive(0) && alive(3) && alive(4));
            assert_eq!(
                fauna.ledger.dispersed_by_founder[founder.index()],
                u64::from(3 - maximum)
            );
        }
    }
}

#[test]
fn one_over_limit_leaves_all_held_matter_in_litter_and_books_the_departure() {
    let mut f = Fixture::pack(1, DispersalAt::Adult, &[(ADULT, false), (0.5, false)]);
    f.ready(1);
    {
        let mut a = f.fauna.body_mut(f.ids[1]);
        a.fuel = 0.25;
        a.mineral = 0.125;
        a.n_pool = 0.25;
        a.energy = 0.75;
        a.fuel_energy = 0.5;
        a.gut = Taken {
            organic: 0.375,
            mineral: 0.5,
            energy: 0.625,
        };
        a.bowel = Taken {
            organic: 0.75,
            mineral: 0.875,
            energy: 1.0,
        };
        a.stomach.pools[0] = Taken {
            organic: 1.125,
            mineral: 1.25,
            energy: 1.375,
        };
    }
    // Explicit inventories, independent of stored_* and the departure implementation.
    let expected = Taken {
        organic: 0.875 + 4.0 + 0.25 + 0.375 + 0.75 + 1.125,
        mineral: 0.125 + 0.25 + 0.5 + 0.875 + 1.25,
        energy: 0.75 + 0.5 + 0.625 + 1.0 + 1.375,
    };
    let a = f.fauna.view().animal(f.ids[1]).unwrap();
    let site = a.site;
    near(a.stored_organic(), expected.organic);
    near(a.stored_mineral(), expected.mineral);
    near(a.stored_energy(), expected.energy);
    let before = f.fauna.ledger.clone();
    let total = |f: &Fixture| {
        let fv = f.flora.view();
        Taken {
            organic: fv.organic()
                + f.fauna
                    .animals()
                    .iter()
                    .map(|a| a.stored_organic())
                    .sum::<f64>(),
            mineral: fv.mineral()
                + f.fauna
                    .animals()
                    .iter()
                    .map(|a| a.stored_mineral())
                    .sum::<f64>(),
            energy: fv.energy()
                + f.fauna
                    .animals()
                    .iter()
                    .map(|a| a.stored_energy())
                    .sum::<f64>(),
        }
    };
    let world_before = total(&f);
    assert_eq!(f.phases(), [f.ids[1]]);
    assert!(
        !f.alive(1),
        "a breeder at exactly birth_body already fills this one-place pack"
    );
    assert!(f.alive(0));
    let fv = f.flora.view();
    let litter = fv
        .ground_at(site)
        .expect("departure creates litter at the leaver's site");
    near(litter.litter, expected.organic);
    near(litter.litter_mineral, expected.mineral);
    near(litter.litter_energy, expected.energy);
    near(litter.carrion, 0.0);
    near(
        f.fauna.ledger.deposited_organic_out - before.deposited_organic_out,
        expected.organic,
    );
    near(
        f.fauna.ledger.deposited_mineral_out - before.deposited_mineral_out,
        expected.mineral,
    );
    near(
        f.fauna.ledger.deposited_energy_out - before.deposited_energy_out,
        expected.energy,
    );
    let mut departures = [0; Founder::COUNT];
    departures[VEILHOUND.index()] = 1;
    assert_eq!(f.fauna.ledger.dispersed_by_founder, departures);
    let world_after = total(&f);
    near(world_after.organic, world_before.organic);
    near(world_after.mineral, world_before.mineral);
    near(world_after.energy, world_before.energy);
}
