//! SCHEDULE-TESTS: the independent tests of FIELD-PHASES (the four cue fields each on its own
//! tick of their period: 10 ticks then, 40 since SIM3X-SMELL, `fauna.cue.field_period_s`).
//!
//! The laws, from Wrysk's approval (2026-11-30: "re-phasing the water map and four cue fields
//! across ticks (same rules and period)"):
//! - each field updates exactly once a period, by the same rule as before: with inputs that
//!   do not change, a field after `m` whole periods equals `m` of the old one-tick updates
//!   ([`Senses::update`], the three cue fields' update as the old tick ran it) for each step of
//!   the period (SIM3X-SMELL: an update runs the period's 0.5 s steps);
//! - each field on its own tick, as the cadence table assigns it (detritus, fungal, film,
//!   scent = [`cubarium_voxel::cadence::fauna_field_phases`]); no tick updates two;
//! - the same ticks after a load at any tick of the period, and at 1 and 8 threads.
//! Which tick of the fauna clock carries which field is read relative to the detritus field,
//! so a test does not pin the clocks' numbering, only the table's spacing.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::{Fauna, FaunaConfig, Founder, Senses, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, Site};
use cubarium_voxel::cadence::fauna_field_phases;
use cubarium_voxel_flora::{Deposit, DepositKind};
use fixture::*;

/// The fixture plain with edible film on every face (the film field's sources) and litter on
/// a few sites (the detritus field's), the plants never stepped: the fields' inputs hold
/// still unless an animal moves them.
fn arena() -> (World, Flora) {
    let mut world = clock_off(13);
    let mut flora = crate::reflex_test_support::plants();
    crate::reflex_test_support::seed_land_film(&mut world, &mut flora);
    for (x, z) in [(4u32, 3u32), (20, 7), (33, 2), (41, 10)] {
        let organic = 0.6;
        assert!(flora.deposit(
            Site { x, y: SURFACE_Y, z },
            Deposit { kind: DepositKind::Litter, organic, mineral: 0.02 * organic, energy: 2.0 * organic }
        ));
    }
    (world, flora)
}

/// **With inputs that hold still, every cue field after whole periods is the old tick's
/// update applied once a period.** No animals, so nothing moves the litter or the film:
/// from a start `s0` of 0, 3 and 8 ticks into the clock, the senses after 20 more ticks
/// (two periods: each phase falls twice in any 20 consecutive ticks) equal the senses at
/// `s0` given two old one-tick updates. A field updated twice in a period, skipped, or
/// updated by another field's rule fails it.
#[test]
fn field_phases_after_whole_periods_equal_the_old_update_once_a_period() {
    let period = crate::field_period_ticks(&FaunaConfig::placeholder().cue);
    let steps = period / crate::CUE_STEP_TICKS;
    for s0 in [0u64, 3, 8] {
        let (world, mut flora) = arena();
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        let mut senses = Senses::new();
        for _ in 0..s0 {
            fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
        }
        let mut oracle = senses.clone();
        let before = senses.fields_text();
        for _ in 0..2 * period {
            fauna.step_with_senses(&world, &mut flora, 1, &mut senses);
        }
        let (view, fv) = (world.view(), flora.view());
        for _ in 0..2 * steps {
            oracle.update(&view, &fv);
        }
        let (got, want) = (senses.fields_text(), oracle.fields_text());
        for (k, name) in ["detritus", "fungal", "film"].iter().enumerate() {
            assert_eq!(got[k], want[k], "start {s0}: the {name} field after two periods is not two of the old updates");
        }
        assert_ne!(want[0], before[0], "non-vacuous: the litter feeds the detritus field");
        assert_ne!(want[2], before[2], "non-vacuous: the film feeds the film field");
    }
}

/// Per tick: the fauna's tick after the step, and whether the detritus, fungal, film and
/// scent fields changed in it.
type Row = (u64, [bool; 4]);

fn texts(fauna: &Fauna, senses: &Senses) -> [String; 4] {
    let [a, b, c] = senses.fields_text();
    // The scent's levels: SIM3X-SMELL's layings between its updates are not the field.
    [a, b, c, fauna.core().scent.levels_text()]
}

fn step(fauna: &mut Fauna, world: &World, flora: &mut Flora, senses: &mut Senses, threads: usize) -> Row {
    let was = texts(fauna, senses);
    fauna.step_with_senses(world, flora, threads, senses);
    let now = texts(fauna, senses);
    (fauna.core().tick, [0, 1, 2, 3].map(|k| was[k] != now[k]))
}

/// The arena with eight browsers and blind ones that smell (the scent field updates), some
/// short-lived (corpses feed the detritus field), as `the_four_fields_at_one_thread_equal_four`.
fn lively() -> (World, Flora, Fauna, Senses) {
    let (world, flora) = arena();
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
    assert!(fauna.scent_wanted(), "setup: a lineage smells");
    (world, flora, fauna, Senses::new())
}

/// **Each field on its own tick of the period, as the cadence table spaces them, never two
/// on one tick; the same ticks at 8 threads and after a load on any tick of the period.**
/// With animals moving (the inputs change between the fields' ticks, the approved change):
/// over seven periods each field that changes at all changes on one residue of the period
/// only; the residues sit apart as `fauna_field_phases` puts them (detritus, fungal, film, scent); no
/// tick changes two fields. At 8 threads every field is bit-identical tick by tick. A layer
/// saved and loaded after 10 + L ticks, for every L of the period, changes the same fields on
/// the same ticks as the unbroken layer.
#[test]
fn field_phases_each_field_on_its_own_tick_as_the_table_spaces_them() {
    let period = crate::field_period_ticks(&FaunaConfig::placeholder().cue);
    let phases = fauna_field_phases(period);
    let total = 7 * period;
    let (world, mut flora, mut fauna, mut senses) = lively();
    let (_, mut flora8, mut fauna8, mut senses8) = lively();
    let mut run: Vec<Row> = Vec::new();
    for t in 0..total {
        run.push(step(&mut fauna, &world, &mut flora, &mut senses, 1));
        step(&mut fauna8, &world, &mut flora8, &mut senses8, 8);
        assert_eq!(texts(&fauna, &senses), texts(&fauna8, &senses8), "tick {t}: the fields at 1 and 8 threads");
    }
    for (tick, changed) in &run {
        assert!(changed.iter().filter(|&&c| c).count() <= 1, "fauna tick {tick}: two fields changed {changed:?}");
    }
    let residues = |k: usize| -> std::collections::BTreeSet<u64> { run.iter().filter(|r| r.1[k]).map(|r| r.0 % period).collect() };
    let names = ["detritus", "fungal", "film", "scent"];
    let counts: Vec<usize> = (0..4).map(|k| run.iter().filter(|r| r.1[k]).count()).collect();
    eprintln!("field phases: changes per field over {total} ticks {counts:?}, residues {:?}", (0..4).map(residues).collect::<Vec<_>>());
    for k in [0usize, 2, 3] {
        assert!(counts[k] as u64 >= total / period - 2, "non-vacuous: the {} field changed in most periods ({})", names[k], counts[k]);
    }
    let detritus = residues(0);
    assert_eq!(detritus.len(), 1, "the detritus field changes on one tick of the period: {detritus:?}");
    let r0 = *detritus.iter().next().unwrap();
    for k in 1..4 {
        let r = residues(k);
        assert!(r.len() <= 1, "the {} field changes on one tick of the period: {r:?}", names[k]);
        if let Some(&rk) = r.iter().next() {
            let want = (r0 + phases[k] + period - phases[0]) % period;
            assert_eq!(rk, want, "the {} field's tick sits {} ticks after the detritus field's, as the cadence table has it", names[k], (phases[k] + period - phases[0]) % period);
        }
    }
    for l in 0..period {
        let (world, mut flora, mut fauna, mut senses) = lively();
        let at = (period + l) as usize;
        for _ in 0..at {
            step(&mut fauna, &world, &mut flora, &mut senses, 1);
        }
        let mut loaded = Fauna::load_in_world(&fauna.save(), &world).expect("the layer loads");
        assert_eq!(loaded.core().tick, fauna.core().tick, "the fauna's tick is saved");
        // Two periods after the load (seven before SIM3X-SMELL's 40-tick period, when the
        // whole run was seven 10-tick periods).
        let end = at + 2 * period as usize;
        let after: Vec<Row> = (at..end).map(|_| step(&mut loaded, &world, &mut flora, &mut senses, 1)).collect();
        assert_eq!(after, run[at..end], "loaded after {at} ticks: the fields change on other ticks than the unbroken layer's");
    }
}
