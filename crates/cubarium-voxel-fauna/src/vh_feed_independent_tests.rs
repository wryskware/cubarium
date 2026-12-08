//! Independent checks of the VH-FEED brief, using explicit radii, sensory inputs and yields.

use super::{body, config, found_in, plain, put, site, whelp, C};
use crate::controller::Actions;
use crate::perception::{class, Percept, Track, HEARING, SIGHT};
use crate::{Fauna, Food, Founder, Taken};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    adult: u64,
    pup: u64,
    den: Site,
    kill: Site,
    /// REMAINS: the dead body lying on `kill`.
    kill_id: u64,
}

impl Scene {
    fn new(den_x: u32, kill_x: u32) -> Self {
        let world = plain();
        let mut cfg = config();
        cfg.hunt.carcass_scan_m = 0.0;
        let phys = &mut cfg.founders[C.index()];
        phys.senses.live = true;
        phys.intent.subject_lost_s = 0.5;
        phys.core.growth_max_per_s = 0.0;
        phys.yield_by_food[Food::Carrion.index()] = 0.6;
        let pk = phys.pack.as_mut().unwrap();
        pk.den_radius_m = 0.5;
        pk.pup_feast_m = 4.0;
        pk.provision_rate_per_s = 0.0;
        let mut fauna = Fauna::new(cfg);
        fauna.set_births_enabled(false);
        let (den, kill) = (site(den_x, 6), site(kill_x, 6));
        let pack = found_in(&mut fauna, &world, den);
        let adult = crate::test_social::carrier(&fauna).expect("a carrier");
        let pup = whelp(&mut fauna, &world, pack, 1).unwrap()[0];
        put(&mut fauna, adult, kill);
        put(&mut fauna, pup, den);
        fauna.tick = 1000;
        fauna.body_mut(adult).founder_state.held.feed = 1.0;
        fauna.body_mut(adult).eating = true;
        fauna.body_mut(adult).stomach = Default::default();
        fauna.body_mut(pup).eating = true;
        // The bookkeeping kill and the adult's private target are deliberately absent.
        fauna.side_mut(|s| { s.hounds.entry(adult).or_default().feast = None; });
        let flora = Flora::new(FloraConfig::default());
        let kill_id = fauna.lay_remains(kill, Founder::Browser, 10.0, 0.0, world.config().voxel_m).expect("a body is laid");
        let mut s = Self {
            world,
            flora,
            fauna,
            adult,
            pup,
            den,
            kill,
            kill_id,
        };
        s.track(Some(adult), SIGHT, true, 0);
        s
    }

    fn track(&mut self, id: Option<u64>, modes: u8, known: bool, age_ticks: u64) {
        let mut percept = Percept {
            tick: self.fauna.tick,
            ..Default::default()
        };
        if let Some(id) = id {
            let a = body(&self.fauna, id);
            percept.n = 1;
            percept.tracks[0] = Track {
                known,
                id,
                modes,
                class: class::KIN,
                lineage: C.index() as u8,
                x: a.pose.x,
                z: a.pose.z,
                y_m: a.pose.y_m,
                site: (a.site.x, a.site.y, a.site.z),
                tick: self.fauna.tick - age_ticks,
                grounded: true,
                ..Default::default()
            };
        }
        self.fauna.side_mut(|s| {
            s.percepts.insert(self.pup, percept);
        });
    }

    fn act(&mut self) -> Actions {
        let (view, fv, pup) = (self.world.view(), self.flora.view(), self.pup);
        self.fauna.with_parts(|core, bodies| {
            bodies.to_frozen(core);
            bodies.frozen_lane(core, |cx| {
                let i = cx.animals.index_of(pup).unwrap();
                crate::pack::steer(cx, i, &view, &fv, false, 1.0, Actions::default(), None).unwrap()
            })
        })
    }

    fn act_live(&mut self) -> Actions {
        let (view, fv, pup) = (self.world.view(), self.flora.view(), self.pup);
        self.fauna.lane(|cx| {
            let i = cx.animals.index_of(pup).unwrap();
            crate::pack::steer(cx, i, &view, &fv, false, 1.0, Actions::default(), None).unwrap()
        })
    }

    fn stays_at_den(&mut self, why: &str) {
        let act = self.act();
        assert_eq!(act.forward, 0.0, "{why}: {act:?}");
        assert_eq!(act.feed, 0.0, "{why}: {act:?}");
    }

    fn sets_out(&mut self, why: &str) {
        let act = self.act();
        assert!(act.forward > 0.0 && act.feed > 0.0, "{why}: {act:?}");
    }
}

#[test]
fn visible_feeding_packmate_reveals_a_kill_beyond_the_pups_scan() {
    let mut s = Scene::new(4, 10);
    s.sets_out("a hungry pup can follow its adult three metres from the den");
    assert_eq!(
        s.fauna.percept(s.pup).unwrap().n_carcasses,
        0,
        "the adult is the cue, rather than the pup's own carcass scan"
    );
}

#[test]
fn a_recorded_pack_kill_without_an_escort_does_not_draw_a_pup() {
    let mut s = Scene::new(4, 10);
    s.fauna.config_mut().hunt.carcass_scan_m = 8.0;
    let (adult, kill) = (s.adult, s.kill_id);
    s.fauna.side_mut(|x| { x.hounds.entry(adult).or_default().feast = Some(kill); });
    s.track(None, 0, false, 0);
    s.stays_at_den("a known carcass and pack feast record cannot replace an escort");
}

#[test]
fn another_packs_adult_and_a_dependent_sibling_are_not_escorts() {
    for sibling in [false, true] {
        let mut s = Scene::new(4, 10);
        if sibling {
            // BONDS stage 1: a dependent young (a real mother, newborn).
            let mut a = s.fauna.body_mut(s.adult);
            a.mother = Some(999);
            a.age_ticks = 0;
        } else {
            // BONDS stage 1: another group's adult holds no bond with the pup and another den.
            let other = found_in(&mut s.fauna, &s.world, site(28, 6));
            crate::test_social::detach(&mut s.fauna, s.adult);
            crate::test_social::make_group(&mut s.fauna, &[other, s.adult], site(28, 6), false);
        }
        s.stays_at_den(if sibling {
            "a feeding sibling is dependent"
        } else {
            "a feeding stranger belongs to another pack"
        });
    }
}

#[test]
fn an_idle_adult_or_one_feeding_elsewhere_does_not_escort() {
    for elsewhere in [false, true] {
        let mut s = Scene::new(4, 10);
        s.fauna.config_mut().hunt.carcass_scan_m = 8.0;
        if elsewhere {
            put(&mut s.fauna, s.adult, site(18, 6));
            s.track(Some(s.adult), SIGHT, true, 0);
        } else {
            s.fauna.body_mut(s.adult).founder_state.held.feed = 0.0;
        }
        s.stays_at_den(if elsewhere {
            "feed action away from any carcass"
        } else {
            "visible adult at the kill, but not feeding"
        });
    }
}

#[test]
fn hearing_unknown_and_expired_sight_do_not_replace_a_visible_escort() {
    for (modes, known, age, why) in [
        (HEARING, true, 0, "heard but unseen"),
        (SIGHT, false, 0, "unidentified track"),
        (
            SIGHT,
            true,
            100,
            "sight older than the explicit half-second memory",
        ),
    ] {
        let mut s = Scene::new(4, 10);
        s.track(Some(s.adult), modes, known, age);
        s.stays_at_den(why);
    }
}

#[test]
fn feast_radius_uses_the_den_includes_its_edge_and_obeys_retuning() {
    let mut edge = Scene::new(4, 12); // Exactly four metres from the den.
    edge.sets_out("the configured radius includes its boundary");
    let mut outside = Scene::new(4, 14); // Five metres from den; pup is beside the kill.
    put(&mut outside.fauna, outside.pup, site(13, 6));
    let act = outside.act();
    assert_eq!(
        act.feed, 0.0,
        "proximity of the pup cannot enlarge the den's radius: {act:?}"
    );
    let mut tuned = Scene::new(4, 10);
    tuned.fauna.config_mut().founders[C.index()]
        .pack
        .as_mut()
        .unwrap()
        .pup_feast_m = 2.0;
    tuned.stays_at_den("a smaller feast radius takes effect");
    tuned.fauna.config_mut().founders[C.index()]
        .pack
        .as_mut()
        .unwrap()
        .pup_feast_m = 3.0;
    tuned.sets_out("enlarging the radius makes the same kill reachable");
}

#[test]
fn an_escorted_kill_across_the_ring_seam_is_near_the_den() {
    let mut s = Scene::new(38, 4); // Three metres across the twenty-metre ring's seam.
    s.sets_out("den distance uses the wrapped ring");
}

#[test]
fn exhausting_the_carrion_revokes_the_feast_even_with_a_feeding_escort() {
    let mut s = Scene::new(4, 10);
    s.sets_out("the intact carcass is reachable first");
    let id = s.kill_id;
    s.fauna.lane(|cx| crate::remains::find_mut(&mut cx.remains, id).map(|r| crate::remains::take(r, f64::MAX)));
    s.stays_at_den("an exhausted kill cannot draw the pup");
}

#[test]
fn den_radius_food_needs_no_escort_even_when_feast_radius_is_zero() {
    let mut s = Scene::new(4, 6);
    let pk = s.fauna.config_mut().founders[C.index()]
        .pack
        .as_mut()
        .unwrap();
    pk.den_radius_m = 1.0;
    pk.pup_feast_m = 0.0;
    s.fauna.config_mut().hunt.carcass_scan_m = 2.0;
    s.track(None, 0, false, 0);
    s.sets_out("the old den-radius path remains reachable without an escort");
}

#[test]
fn a_sated_pup_does_not_leave_for_an_escorted_kill() {
    let mut s = Scene::new(4, 10);
    s.fauna.body_mut(s.pup).eating = false;
    s.stays_at_den("a visible feeding adult does not override satiety");
}

/// BONDS-STAY (Wrysk 2026-12-05, "she stays and is fed like wolves do"): the scene's adult is
/// the newborn pup's mother, who holds the den in a real step and no longer feeds at a kill
/// beyond it. The escort feeding at the kill here is a second grown hound of the pack, tied to
/// the pup and its mother and not its mother, in the adult's place and state; the mother is
/// put at the den.
#[test]
fn a_hungry_pup_at_the_kill_takes_meat_into_its_stomach() {
    let mut s = Scene::new(4, 10);
    let helper = found_in(&mut s.fauna, &s.world, s.den);
    crate::test_social::tie(&mut s.fauna, helper, s.adult, crate::bonds::BondKind::Companion);
    crate::test_social::tie(&mut s.fauna, helper, s.pup, crate::bonds::BondKind::Companion);
    put(&mut s.fauna, s.adult, s.den);
    put(&mut s.fauna, helper, s.kill);
    {
        let mut h = s.fauna.body_mut(helper);
        h.founder_state.held.feed = 1.0;
        h.eating = true;
        h.stomach = Default::default();
    }
    s.fauna.side_mut(|x| { x.hounds.entry(helper).or_default().feast = None; });
    assert!(crate::pack::holds_den(&s.fauna, &body(&s.fauna, s.adult)), "fixture: the pup's mother holds the den");
    assert!(crate::pack::packmate(&s.fauna, s.pup, helper), "fixture: the escort is the pup's packmate");
    assert_ne!(body(&s.fauna, s.pup).mother, Some(helper), "fixture: the escort is not the pup's mother");
    assert!(!crate::pack::holds_den(&s.fauna, &body(&s.fauna, helper)), "fixture: the escort does not hold the den");
    s.adult = helper;
    s.track(Some(helper), SIGHT, true, 0);
    put(&mut s.fauna, s.pup, s.kill);
    {
        let mut pup = s.fauna.body_mut(s.pup);
        pup.stomach = Default::default();
        pup.eating = true;
        pup.founder_state.held = Actions {
            forward: 0.0,
            turn: 0.0,
            feed: 1.0,
        };
    }
    let act = s.act();
    assert_eq!(act.forward, 0.0, "at the food it stops walking");
    assert!(act.feed > 0.0, "at the food it eats");
    // Real bites occur on the body's controller cadence, rather than on every tick.
    for _ in 0..C.manifest().cadence_ticks() {
        s.fauna.step_with(&s.world, &mut s.flora, 1);
        if body(&s.fauna, s.pup).stomach.pools[Food::Carrion.index()].organic > 0.0 {
            break;
        }
    }
    assert!(
        body(&s.fauna, s.pup).stomach.pools[Food::Carrion.index()].organic > 0.0,
        "the pup actually receives carrion within one feeding interval; pup eating={}, held={:?}; adult eating={}, held={:?}",
        body(&s.fauna, s.pup).eating,
        body(&s.fauna, s.pup).founder_state.held,
        body(&s.fauna, s.adult).eating,
        body(&s.fauna, s.adult).founder_state.held
    );
}

#[test]
fn a_sated_pup_at_the_kill_sets_off_home() {
    let mut s = Scene::new(4, 10);
    put(&mut s.fauna, s.pup, s.kill);
    {
        let mut pup = s.fauna.body_mut(s.pup);
        pup.eating = false;
        pup.pose.heading_rad = -std::f64::consts::FRAC_PI_2; // Facing the den.
    }
    let act = s.act();
    assert!(
        act.forward > 0.0 && act.turn.abs() < 1e-9 && act.feed == 0.0,
        "the sated pup walks toward its den: {act:?}"
    );
}

#[test]
fn independent_young_and_grown_members_can_eat_without_a_pup_escort() {
    for grown in [false, true] {
        let mut s = Scene::new(4, 10);
        let adult_body = body(&s.fauna, s.adult).body;
        put(&mut s.fauna, s.pup, s.kill);
        {
            let mut a = s.fauna.body_mut(s.pup);
            a.mother = None; // BONDS stage 1: grown, not a dependent young
            if grown {
                a.body = adult_body;
            }
        }
        s.fauna.config_mut().hunt.carcass_scan_m = 8.0;
        s.fauna.config_mut().founders[C.index()]
            .pack
            .as_mut()
            .unwrap()
            .pup_feast_m = 0.0;
        s.track(None, 0, false, 0);
        let act = s.act_live();
        assert!(
            act.feed > 0.0,
            "independent member (grown={grown}) can feed without an escort: {act:?}"
        );
    }
}

#[test]
fn escort_decisions_read_the_frozen_roster_when_components_disagree() {
    for frozen_feeding in [false, true] {
        let mut s = Scene::new(4, 10);
        s.fauna.body_mut(s.adult).founder_state.held.feed = f64::from(frozen_feeding);
        let (adult, pup) = (s.adult, s.pup);
        let (view, fv) = (s.world.view(), s.flora.view());
        let act = s.fauna.with_parts(|core, bodies| {
            bodies.to_frozen(core);
            // A component edit deliberately has not crossed the next frozen-view barrier.
            bodies.lane(core, |cx| {
                let i = cx.animals.index_of(adult).unwrap();
                cx.animals[i].founder_state.held.feed = f64::from(!frozen_feeding);
            });
            bodies.frozen_lane(core, |cx| {
                let i = cx.animals.index_of(pup).unwrap();
                crate::pack::steer(cx, i, &view, &fv, false, 1.0, Actions::default(), None).unwrap()
            })
        });
        assert_eq!(
            act.forward > 0.0,
            frozen_feeding,
            "the frozen adult's feed state controls the escort: {act:?}"
        );
    }
}

#[test]
fn provisioning_still_uses_the_den_radius_rather_than_the_feast_radius() {
    for at_den in [false, true] {
        let mut s = Scene::new(4, 10);
        let ration = 0.001;
        let adult_body = body(&s.fauna, s.adult).body;
        let pk = s.fauna.config_mut().founders[C.index()]
            .pack
            .as_mut()
            .unwrap();
        pk.provision_rate_per_s = ration / (adult_body * cubarium_voxel::DT);
        pk.provision_reserve_fraction = 0.0;
        pk.regurgitate_reserve_fraction = 0.0;
        let at = if at_den { s.den } else { s.kill };
        put(&mut s.fauna, s.adult, at);
        put(&mut s.fauna, s.pup, at);
        s.fauna.body_mut(s.adult).stomach.pools[Food::Carrion.index()] = Taken {
            organic: 1.0,
            mineral: 0.1,
            energy: 2.0,
        };
        s.fauna.body_mut(s.pup).stomach = Default::default();
        s.fauna.lane(|cx| crate::pack::upkeep(cx, &s.world.view()));
        let received = body(&s.fauna, s.pup).stomach.pools[Food::Carrion.index()].organic;
        let expected = if at_den { ration } else { 0.0 };
        assert!(
            (received - expected).abs() < 1e-12,
            "provisioning at_den={at_den}: received {received}, expected {expected}"
        );
    }
}

#[test]
fn digestion_uses_explicit_meat_yield_without_changing_other_classes_or_lineages() {
    // A distinct yield per (lineage, food), spread over [0.1, 0.9) so it stays a valid
    // fraction however many lineages and food classes there are (RS-SEAMS added two).
    let distinct_yield =
        |f: Founder, food: Food| 0.1 + 0.8 * (f.index() * Food::COUNT + food.index()) as f64 / (Founder::COUNT * Food::COUNT) as f64;
    let world = plain();
    let mut cfg = config();
    for f in Founder::ALL {
        let p = &mut cfg.founders[f.index()];
        p.core.reserve_cap = 10.0;
        p.core.fuel_cap = 0.0;
        p.core.n_tissue = 0.0;
        p.gut.digestion_s = [cubarium_voxel::DT / 100.0; Food::COUNT];
        for food in Food::ALL {
            p.yield_by_food[food.index()] =
                distinct_yield(f, food);
        }
    }
    cfg.founders[C.index()].yield_by_food[Food::Carrion.index()] = 0.6;
    let mut fauna = Fauna::new(cfg);
    found_in(&mut fauna, &world, site(4, 6));
    let id = fauna.animals()[0].id;
    // RS-SEAMS: a counted lineage (the rimling) never has a body to digest with.
    let bodied: Vec<Founder> = Founder::ALL.into_iter().filter(|f| !fauna.config.founder(*f).counted()).collect();
    for f in bodied {
        for food in Food::ALL {
            let phys = *fauna.config.founder(f);
            {
                let mut a = fauna.body_mut(id);
                a.founder = Some(f);
                a.body = phys.core.body_max;
                a.reserve = 0.0;
                a.fuel = 0.0;
                a.stomach = Default::default();
                a.stomach.pools[food.index()] = Taken {
                    organic: 0.01,
                    mineral: 0.001,
                    energy: 0.02,
                };
            }
            let before = fauna.ledger.assimilated_by_founder[f.index()];
            fauna.with_parts(|core, bodies| crate::step::maintenance::digest(core, bodies, 1));
            let placed = fauna.ledger.assimilated_by_founder[f.index()] - before;
            let yield_fraction = if f == C && food == Food::Carrion {
                0.6
            } else {
                distinct_yield(f, food)
            };
            let expected = 0.01 * yield_fraction;
            assert!(
                (placed - expected).abs() < 1e-12,
                "lineage index {}, {food:?}: assimilated {placed}, expected {expected}",
                f.index()
            );
            assert_eq!(body(&fauna, id).stomach.pools[food.index()].organic, 0.0);
        }
    }
}
