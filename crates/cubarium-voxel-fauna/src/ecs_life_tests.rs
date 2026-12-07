//! ECS-B-TESTS-1: the crate-internal half of the independent tests for ECS Phase B's senses
//! (S6) and life (S5) slices (`design/fauna-ecs-plan-2026-10-19.md` §1, §5). The public half
//! is `tests/ecs_life.rs`.
//!
//! Oracles are the slices' stated rules, not today's output:
//! - `Bodies::to_frozen`: from `ComponentsAhead` it gathers, after which the roster equals the
//!   components and the sync is `Fresh`; from `Fresh` it changes nothing (ECS-S8b: no roster
//!   write is ahead of the components, a write between ticks is a lane);
//! - `first_feedback`: a free, awake founder at its first sampling (`age == cadence`) has its
//!   feedback cleared; an asleep one, a rider, or one at a later sampling keeps its own;
//! - the parents' fused pass (`decide_parents`: each body's eligibility clock, then its site
//!   query on the body as the clock left it) equals running every clock first and every
//!   query after (`advance_eligibility`, then `lay_query` on the clocked roster).

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use bevy_ecs::prelude::ResMut;
use bevy_ecs::system::SystemState;

use super::*;
use crate::ecs::{Body, IdIndex, RosterSync};
use crate::{Attachment, FaunaConfig, Senses, StartingStores};
use cubarium_voxel_flora::FloraConfig;
use fixture::*;

type CoreAndBodies = SystemState<(ResMut<'static, FaunaCore>, Bodies<'static, 'static>)>;

/// Bit-exact text of a body (`Debug` prints floats round-trip exact).
fn bits(a: &Animal) -> String {
    format!("{a:?}")
}

/// The body components as they stand, in id order (component side only).
fn components(fauna: &mut Fauna) -> Vec<Animal> {
    crate::ecs::bodies_of(fauna.ecs_mut()).into_iter().map(|(_, a, _)| a).collect()
}

/// Three browsers on the plain, settled (`Fresh`).
fn three_browsers() -> (World, Fauna, Vec<u64>) {
    let world = clock_off(3);
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    let ids: Vec<u64> = (0..3).map(|_| introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL)).collect();
    fauna.settle();
    assert_eq!(*fauna.ecs().resource::<RosterSync>(), RosterSync::Fresh, "setup: settled");
    (world, fauna, ids)
}

/// Write body `id`'s component directly (as a component-mode stage would), leaving the roster.
fn edit_component(fauna: &mut Fauna, id: u64, edit: impl FnOnce(&mut Animal)) {
    let world = fauna.ecs_mut();
    let e = world.resource::<IdIndex>().get(id).expect("an entity");
    edit(&mut world.get_mut::<Body>(e).unwrap().0);
}

/// Components ahead: `to_frozen` gathers them into the roster and leaves the two equal and
/// the sync `Fresh` (not `RosterAhead`, which would make the next component stage scatter).
#[test]
fn to_frozen_from_components_ahead_gathers_and_is_fresh() {
    let (_w, mut fauna, ids) = three_browsers();
    edit_component(&mut fauna, ids[1], |a| a.wound = 0.375);
    *fauna.ecs_mut().resource_mut::<RosterSync>() = RosterSync::ComponentsAhead;
    let mut st: CoreAndBodies = SystemState::new(fauna.ecs_mut());
    {
        let (mut core, mut bodies) = st.get_mut(fauna.ecs_mut()).expect("the layer's resources");
        bodies.to_frozen(&mut core);
        assert_eq!(bodies.sync(), RosterSync::Fresh, "after a gather the two sides are equal");
        assert_eq!(bodies.roster().iter().find(|a| a.id == ids[1]).unwrap().wound, 0.375, "the component's write reached the roster");
    }
    let rows: Vec<String> = fauna.roster().iter().map(bits).collect();
    let comps: Vec<String> = components(&mut fauna).iter().map(bits).collect();
    assert_eq!(rows, comps, "roster == components after to_frozen");
}

/// A body write between ticks (ECS-S8b: [`Fauna::body_mut`], a lane) reaches the component and
/// the roster both and leaves the sync `Fresh`; from `Fresh`, `to_frozen` changes nothing.
#[test]
fn a_write_between_ticks_and_to_frozen_from_fresh_leave_the_two_equal() {
    let (_w, mut fauna, ids) = three_browsers();
    fauna.body_mut(ids[0]).wound = 0.25;
    assert_eq!(*fauna.ecs().resource::<RosterSync>(), RosterSync::Fresh, "a lane between ticks leaves the roster current");
    assert_eq!(fauna.roster()[0].wound, 0.25, "the write is in the roster");
    let rows: Vec<String> = fauna.roster().iter().map(bits).collect();
    assert_eq!(rows, components(&mut fauna).iter().map(bits).collect::<Vec<_>>(), "and in the component");
    assert_eq!(fauna.roster()[0].id, ids[0]);

    // Fresh: stays Fresh, nothing moves.
    let (_w, mut fauna, _ids) = three_browsers();
    let before: Vec<String> = fauna.roster().iter().map(bits).collect();
    let mut st: CoreAndBodies = SystemState::new(fauna.ecs_mut());
    {
        let (mut core, mut bodies) = st.get_mut(fauna.ecs_mut()).expect("the layer's resources");
        bodies.to_frozen(&mut core);
        assert_eq!(bodies.sync(), RosterSync::Fresh, "fresh stays fresh (not marked roster ahead)");
    }
    assert_eq!(fauna.roster().iter().map(bits).collect::<Vec<_>>(), before);
}

/// The first sampling's feedback reset, on the four kinds of founder at its call: only the
/// free, awake founder whose age is its cadence loses its feedback; the asleep one, the
/// rider and the one at its second sampling keep theirs to the bit. Every founder's other
/// fields are untouched, and the pass leaves the components ahead (component mode).
#[test]
fn first_feedback_clears_only_a_free_awake_founder_at_its_first_sampling() {
    let world = clock_off(5);
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    let f = Founder::Browser;
    let cadence = fauna.config.manifest(f).cadence_ticks();
    assert!(cadence >= 1);
    let ids: Vec<u64> = (0..4).map(|_| introduce(&mut fauna, &world, f, StartingStores::FULL)).collect();
    let fb = IntervalFeedback { intake: 0.125, structural_loss: 0.0625, motor_respiration: 0.03125, ..IntervalFeedback::default() };
    fauna.each_body_mut(|a| {
        a.founder_state.feedback = fb;
        a.age_ticks = cadence;
        a.state = State::Resting;
    });
    fauna.body_mut(ids[1]).state = State::Asleep;
    fauna.body_mut(ids[2]).attached = Some(Attachment { host: ids[0] });
    fauna.body_mut(ids[3]).age_ticks = 2 * cadence;
    fauna.settle();
    let before: Vec<Animal> = fauna.roster().to_vec();
    let mut st: CoreAndBodies = SystemState::new(fauna.ecs_mut());
    {
        let (mut core, mut bodies) = st.get_mut(fauna.ecs_mut()).expect("the layer's resources");
        first_feedback(&mut core, &mut bodies);
        assert_eq!(bodies.sync(), RosterSync::ComponentsAhead, "a component-mode write");
    }
    fauna.settle();
    let after = fauna.roster().to_vec();
    assert_eq!(after[0].founder_state.feedback, IntervalFeedback::default(), "free, awake, age == cadence: cleared");
    for (k, why) in [(1, "asleep"), (2, "a rider"), (3, "a later sampling")] {
        assert_eq!(after[k].founder_state.feedback, fb, "{why} keeps its feedback");
        assert_eq!(bits(&after[k]), bits(&before[k]), "{why}: untouched");
    }
    let mut expect0 = before[0];
    expect0.founder_state.feedback = IntervalFeedback::default();
    assert_eq!(bits(&after[0]), bits(&expect0), "only the feedback changed");
}

/// The parents' fused pass equals the two old loops: every eligibility clock first, then
/// every site query on the clocked roster. The bellwings (vine layers, no vines on the
/// plain: a made query is `Some(Vine(None))`, a skipped one `None`) are set up so a query
/// read off the body *before* its own clock would differ: one reaches its hold this tick,
/// one's refractory starts this tick (its hold is lost), one's retry ends this tick.
#[test]
fn decide_parents_equals_all_clocks_then_all_queries() {
    let world = clock_off(9);
    let flora = Flora::new(FloraConfig::default());
    let mut config = hunting_config();
    let bw = Founder::Bellwing;
    let hold = 4u64;
    // BELLWING-LIFE: the bellwing's animal rule no longer breeds; the egg rule's clocks are
    // exercised on its retired insect life.
    crate::larva::insect_life(&mut config.founders[bw.index()]);
    {
        let r = &mut config.founders[bw.index()].core.reproduction;
        r.surplus_hold_s = hold as f64 * cubarium_voxel::DT;
        r.surplus_share = 1.0;
    }
    let mut fauna = Fauna::new(config);
    let n = 5;
    for _ in 0..n {
        introduce(&mut fauna, &world, bw, StartingStores::FULL);
    }
    // Pre-clock: body k has had `clocks[k]` eligible ticks.
    let clocks = [hold - 1, hold, hold, 0, hold];
    for i in 0..n {
        let sc = body::effective_config(&fauna.config, &fauna.roster()[i]);
        let rule = sc.reproduction;
        assert_eq!(rule.mode, crate::BirthMode::Eggs, "setup: the bellwing lays");
        for _ in 0..clocks[i] {
            advance_eligibility(&mut fauna, i, &sc, &rule);
        }
        fauna.body_mut(fauna.roster()[i].id).mobility.climb = None;
    }
    let rule = body::effective_config(&fauna.config, &fauna.roster()[4]).reproduction;
    assert!(rule.hold_met(&fauna.roster()[4].reproduction), "setup: a full hold is met (the bellwing is eligible)");
    assert!(!rule.hold_met(&fauna.roster()[0].reproduction), "setup: one tick short");
    fauna.body_mut(fauna.roster()[1].id).reproduction.refractory_ticks = 1;
    fauna.body_mut(fauna.roster()[2].id).reproduction.retry_ticks = 1;
    fauna.settle();
    let view = world.view();

    // The oracle on a copy: all clocks, then all queries.
    let mut twin = fauna.clone();
    let expect: Vec<String> = {
        if let Some(flight) = twin.config.founder(bw).flight {
            let _ = twin.core_mut().open_air(&view, &flight);
        }
        for i in 0..n {
            let sc = body::effective_config(&twin.config, &twin.roster()[i]);
            let rule = sc.reproduction;
            advance_eligibility(&mut twin, i, &sc, &rule);
        }
        (0..n).map(|i| {
            let me = twin.roster()[i];
            format!("{:?}", lay_query(&twin, i, &me, &view, &flora))
        }).collect()
    };
    let expect_rows: Vec<String> = twin.roster().iter().map(bits).collect();
    assert!(expect[0].starts_with("Some"), "non-vacuous: the body reaching its hold this tick queries ({})", expect[0]);
    assert_eq!(expect[1], "None", "non-vacuous: the refractory body does not");
    assert!(expect[2].starts_with("Some"), "non-vacuous: the body whose retry ends this tick queries ({})", expect[2]);

    let mut st: CoreAndBodies = SystemState::new(fauna.ecs_mut());
    let got: Vec<String> = {
        let (mut core, mut bodies) = st.get_mut(fauna.ecs_mut()).expect("the layer's resources");
        decide_parents(&mut core, &mut bodies, &view, &flora).iter().map(|s| format!("{s:?}")).collect()
    };
    fauna.settle();
    assert_eq!(got, expect, "fused pass == clocks then queries, per parent in roster order");
    let rows: Vec<String> = fauna.roster().iter().map(bits).collect();
    assert_eq!(rows, expect_rows, "the clocks leave every body as the clock loop does");
}

/// The due field update's four fields (the detritus, fungal and film cue fields and the scent
/// field, ECS-S6's side-by-side jobs) come out the same at one thread and at four, to the
/// bit, through the static arena's driver; corpses (aged-out bodies) give the cue fields
/// litter and a smelling lineage keeps the scent field on.
#[test]
fn the_four_fields_at_one_thread_equal_four() {
    let world = clock_off(13);
    let mut config = FaunaConfig::placeholder();
    let t = &mut config.founders[Founder::Browser.index()].senses;
    t.live = true;
    t.smell_min = 1e-6;
    let make = || {
        let mut fauna = Fauna::new(config.clone());
        for k in 0..8u64 {
            let id = introduce(&mut fauna, &world, if k % 2 == 0 { Founder::Browser } else { Founder::Blind }, StartingStores::FULL);
            place(&mut fauna, id, 1.0 + 1.3 * k as f64, 0.5 + 0.25 * k as f64, EAST);
            if k % 3 == 0 {
                animal_mut(&mut fauna, id).lifespan_ticks = 3 + 4 * k;
            }
        }
        assert!(fauna.scent_wanted(), "setup: a lineage smells, so the scent field updates");
        (fauna, Flora::new(FloraConfig::default()), Senses::new())
    };
    let (mut one, mut fl1, mut s1) = make();
    let (mut four, mut fl4, mut s4) = make();
    let fresh = (format!("{:?}", crate::scent::ScentField::default()), format!("{:?}", Senses::new()));
    for tick in 0..(4 * crate::UPDATE_TICKS) {
        one.step_with_senses(&world, &mut fl1, 1, &mut s1);
        four.step_with_senses(&world, &mut fl4, 4, &mut s4);
        assert_eq!(format!("{s1:?}"), format!("{s4:?}"), "tick {tick}: the cue fields");
        assert_eq!(format!("{:?}", one.core().scent), format!("{:?}", four.core().scent), "tick {tick}: the scent field");
    }
    assert!(one.core().ledger.deaths > 0, "non-vacuous: corpses fed the litter");
    assert_ne!(format!("{:?}", one.core().scent), fresh.0, "non-vacuous: the scent field was updated");
    assert_ne!(format!("{s1:?}"), fresh.1, "non-vacuous: the cue fields were updated");
}

/// **FIELD-PHASES: each field updates once a period, on its own tick, never two on one
/// tick, across a save and load.** The schedule first, for every tick of six periods: each of
/// the four fields is due on exactly one tick of every [`crate::UPDATE_TICKS`], and no tick
/// has two due. Then through the static arena's driver (the fixture of
/// `the_four_fields_at_one_thread_equal_four`: corpses feed the detritus field, a smelling
/// lineage keeps the scent field on): the detritus and scent fields change on one residue of
/// the period each, different ones, once a period; a layer saved and loaded in the middle of
/// a period (both the scent levels and the tick are saved) changes them on the same ticks after
/// the load as the unbroken layer does.
#[test]
fn field_phases_each_field_on_its_own_tick_once_a_period() {
    use cubarium_voxel::cadence::{FAUNA_FIELDS, on_phase};
    let period = crate::UPDATE_TICKS;
    for tick in 0..6 * period {
        let due = FAUNA_FIELDS.iter().filter(|&&p| on_phase(tick, period, p)).count();
        assert!(due <= 1, "tick {tick}: {due} fields due");
    }
    for &p in &FAUNA_FIELDS {
        assert_eq!((0..6 * period).filter(|&t| on_phase(t, period, p)).count(), 6, "phase {p}: once a period");
    }

    let world = clock_off(13);
    let mut config = FaunaConfig::placeholder();
    let t = &mut config.founders[Founder::Browser.index()].senses;
    t.live = true;
    t.smell_min = 1e-6;
    let mut fauna = Fauna::new(config);
    for k in 0..8u64 {
        let id = introduce(&mut fauna, &world, if k % 2 == 0 { Founder::Browser } else { Founder::Blind }, StartingStores::FULL);
        place(&mut fauna, id, 1.0 + 1.3 * k as f64, 0.5 + 0.25 * k as f64, EAST);
        if k % 3 == 0 {
            animal_mut(&mut fauna, id).lifespan_ticks = 3 + 4 * k;
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut senses = Senses::new();
    // Per tick (the fauna's tick after the step): whether the detritus and the scent field
    // changed.
    let step = |fauna: &mut Fauna, flora: &mut Flora, senses: &mut Senses| -> (u64, bool, bool) {
        let (cue, scent) = (senses.fields_text()[0].clone(), format!("{:?}", fauna.core().scent));
        fauna.step_with_senses(&world, flora, 1, senses);
        (fauna.core().tick, senses.fields_text()[0] != cue, format!("{:?}", fauna.core().scent) != scent)
    };
    let mut run = Vec::new();
    for _ in 0..13 {
        run.push(step(&mut fauna, &mut flora, &mut senses));
    }
    let mut loaded = Fauna::load_in_world(&fauna.save(), &world).unwrap();
    let (mut loaded_flora, mut loaded_senses) = (flora.clone(), senses.clone());
    assert_eq!(loaded.core().tick, fauna.core().tick, "the tick is saved");
    let mut after = Vec::new();
    for _ in 0..4 * period {
        run.push(step(&mut fauna, &mut flora, &mut senses));
        after.push(step(&mut loaded, &mut loaded_flora, &mut loaded_senses));
    }
    let residues = |rows: &[(u64, bool, bool)], which: usize| -> std::collections::BTreeSet<u64> {
        rows.iter().filter(|r| if which == 0 { r.1 } else { r.2 }).map(|r| r.0 % period).collect()
    };
    let changes = |rows: &[(u64, bool, bool)], which: usize| rows.iter().filter(|r| if which == 0 { r.1 } else { r.2 }).count();
    let (cue, scent) = (residues(&run, 0), residues(&run, 1));
    assert_eq!(cue.len(), 1, "the detritus field changes on one tick of the period: {cue:?}");
    assert_eq!(scent.len(), 1, "the scent field changes on one tick of the period: {scent:?}");
    assert_ne!(cue, scent, "the two fields update on different ticks");
    assert!(changes(&run, 0) >= 4 && changes(&run, 1) >= 4, "non-vacuous: both fields changed in most periods");
    assert!(changes(&run, 0) as u64 <= run.len() as u64 / period + 1, "at most once a period");
    // After the load: the same ticks as the unbroken layer's, none skipped or doubled.
    let tail = &run[13..];
    assert_eq!(residues(&after, 0), cue);
    assert_eq!(residues(&after, 1), scent);
    assert_eq!(changes(&after, 0), changes(tail, 0), "the detritus field's updates after the load");
    assert_eq!(changes(&after, 1), changes(tail, 1), "the scent field's updates after the load");
}
