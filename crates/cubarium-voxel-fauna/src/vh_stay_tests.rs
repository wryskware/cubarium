//! Expectations from the independent VH-STAY brief, with explicit small groups.
//!
//! BONDS stage 1 (owner's decision: no pack-size limit; nothing removes a hound): the pack
//! branch of dispersal is gone, so the VH-STAY cases of a full pack, places held and taken, the
//! protected breeder and the matter of a departing hound are replaced by one requirement: a
//! grown Veilhound is never removed by dispersal, however many share its den. The herd path is
//! kept as it was.

use crate::step::predation_fixture::{clock_off, introduce, place};
use crate::step::{disperse, grow, DT};
use crate::{Dispersal, DispersalAt, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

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
    ids: Vec<u64>,
}

impl Fixture {
    // A founded group (the first two the pair). Tuples explicitly give (body, dependent); a
    // dependent is made the first member's young.
    fn pack(maximum: u32, at: DispersalAt, members: &[(f64, bool)]) -> Self {
        let world = clock_off(417);
        let mut fauna = Fauna::new(config(VEILHOUND, maximum, at));
        fauna
            .found_group(
                &world,
                Site { x: 8, y: 2, z: 6 },
                VEILHOUND,
                StartingStores::FULL,
                0.0,
                members.len(),
            ).first().copied()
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
            drop(a);
            if pup {
                crate::test_social::make_dependent(&mut fauna, id, ids[0]);
            }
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

/// **A grown Veilhound is never removed by dispersal** (owner's decision: no pack-size limit):
/// at `group_max` 0 and 1, a pair and a third member growing to adult size this tick stay, both
/// through the dispersal phase called directly and through a whole step, and no Veilhound
/// departure is booked.
#[test]
fn a_grown_veilhound_is_never_dispersed_whatever_the_group_size() {
    for maximum in [0, 1] {
        let mut f = Fixture::pack(maximum, DispersalAt::Adult, &[(ADULT, false), (ADULT, false), (0.5, false)]);
        f.ready(2);
        let matured = f.phases();
        assert_eq!(matured, vec![f.ids[2]], "fixture: the third member matures this tick");
        assert!(f.alive(0) && f.alive(1) && f.alive(2), "max {maximum}: every hound stays");
        f.ready(2);
        f.tick();
        assert!(f.alive(0) && f.alive(1) && f.alive(2), "max {maximum}: every hound stays through a step");
        assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 0, "max {maximum}: no departure booked");
    }
}

/// **An independent-mode Veilhound coming of age is not removed either**: a dependent young
/// past its independence age in a group of three at `group_max` 1 stays.
#[test]
fn a_veilhound_coming_of_age_is_never_dispersed() {
    let mut f = Fixture::pack(1, DispersalAt::Independent, &[(ADULT, false), (ADULT, false), (0.75, true)]);
    f.fauna.body_mut(f.ids[2]).age_ticks = 2;
    for _ in 0..3 {
        f.tick();
    }
    assert!(f.alive(0) && f.alive(1) && f.alive(2), "the grown young stays");
    assert!(!crate::social::dependent(f.fauna.config(), &f.fauna.view().animal(f.ids[2]).unwrap()), "fixture: it came of age");
    assert_eq!(f.fauna.ledger.dispersed_by_founder[VEILHOUND.index()], 0);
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
                assert!(!crate::test_social::hound(&a));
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

