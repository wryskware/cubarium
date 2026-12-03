//! SIM3X-SMELL: the smell fields every `fauna.cue.field_period_s` (2 s), an update running the
//! elapsed time in 0.5 s steps. The laws: an update of `n` steps is `n` of the old one-step
//! updates when the sources hold still (so a point source's reach and peak are the old ones);
//! the bodies' layings between updates are each laid once, on the step they were laid in; the
//! period knob rounds to whole steps.

use super::*;

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use cubarium_voxel::{World, fixture as world_fixture};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig};

/// A wide flat ring with one saturated litter pile in its middle: a point source emitting
/// `min(0.2 / 0.05, 1) = 1` cue unit a second.
fn point_source() -> (World, Flora) {
    let world = world_fixture::flat(world_fixture::ring(64, 8, 64), 1);
    let mut flora = Flora::new(FloraConfig::default());
    assert!(flora.deposit(
        Site { x: 32, y: 1, z: 32 },
        Deposit { kind: DepositKind::Litter, organic: 0.2, mineral: 0.01, energy: 0.4 }
    ));
    (world, flora)
}

/// The peak node (the source's) and its level, one face and two faces off along `x`.
fn profile(field: &DetritusField, view: &VoxelView<'_>) -> (f64, f64, f64, f64) {
    let cells = field.active_cells();
    let peak = *cells
        .iter()
        .max_by(|&&a, &&b| field.value_at(a).total_cmp(&field.value_at(b)))
        .expect("the field holds the source");
    let (x, y, z) = view.config.coords(peak);
    let at = |dx: i64| field.value_at(view.config.index(i64::from(x) + dx, y, z));
    let total: f64 = cells.iter().map(|&c| field.value_at(c)).sum();
    (at(0), at(1), at(2), total)
}

/// **A point source's steady reach and peak are the old ones, at a 2 s period.** The old field
/// (one 0.5 s step an update) and the new (four steps an update, the default 2 s) after 120 s
/// of world time: every node bit for bit the same. And both are the field's own steady state,
/// worked by hand on the open lattice (independently of this code: the lattice Green's
/// function of `u ← K·d·(u + e)`, `K = 1 − f(1 − (cos kx + cos kz)/2)`, `f` 0.4, `d = 2^(−0.5/2)`,
/// `e` 0.5, summed by FFT on a 256² plane): the source's node 0.6707, one face off 0.2380, two
/// faces off 0.0516, and in all `e·d/(1 − d)` = 2.643 (mass: the mix conserves it, the decay
/// takes `1 − d` a step). Tolerance 1e-3 relative: the threshold drops values under 1e-5, which
/// is about four faces out, a 1e-5 share of the mass.
#[test]
fn a_point_source_reaches_as_far_and_as_strongly_at_a_two_second_period() {
    let (world, flora) = point_source();
    let (view, fv) = (world.view(), flora.view());
    let cue = crate::CueConfig::default();
    assert_eq!(field_steps(&cue), 4, "the default period is four steps");
    let mut old = DetritusField { cue, ..DetritusField::default() };
    let mut new = old.clone();
    for _ in 0..240 {
        old.update(&view, &fv);
    }
    for _ in 0..60 {
        new.update_with_threads(&view, &fv, 1, field_steps(&cue));
    }
    assert_eq!(old.active_cells(), new.active_cells(), "the same nodes hold scent");
    for c in old.active_cells() {
        assert_eq!(old.value_at(c).to_bits(), new.value_at(c).to_bits(), "cell {c}");
    }
    let (peak, one, two, total) = profile(&new, &view);
    let near = |got: f64, want: f64| (got - want).abs() <= 1e-3 * want;
    assert!(near(peak, 0.6707), "peak {peak}");
    assert!(near(one, 0.2380), "one face off {one}");
    assert!(near(two, 0.05157), "two faces off {two}");
    let d = (-(std::f64::consts::LN_2 * 0.5 / 2.0)).exp();
    assert!(near(total, 0.5 * d / (1.0 - d)), "total {total}");
}

/// The same with the source appearing mid-run: from an empty field, after one 2 s update the
/// new field is the old one after four steps (the transient, not only the steady state).
#[test]
fn one_update_is_the_old_four_steps_from_an_empty_field() {
    let (world, flora) = point_source();
    let (view, fv) = (world.view(), flora.view());
    let cue = crate::CueConfig::default();
    let mut old = DetritusField { cue, ..DetritusField::default() };
    let mut new = old.clone();
    for _ in 0..4 {
        old.update(&view, &fv);
    }
    new.update_with_threads(&view, &fv, 1, 4);
    assert!(!old.active_cells().is_empty(), "non-vacuous");
    assert_eq!(format!("{:?}", old.value), format!("{:?}", new.value));
    assert_eq!(old.active, new.active, "the active list, in its order");
}

/// The period knob in whole steps of 0.5 s, at least one, and the step is exactly the old 0.5 s.
#[test]
fn the_period_knob_rounds_to_whole_steps() {
    assert_eq!(CUE_STEP_S.to_bits(), 0.5f64.to_bits(), "ten ticks of the clock are the old 0.5 s");
    let at = |s: f64| {
        let cue = crate::CueConfig { field_period_s: s, ..crate::CueConfig::default() };
        (field_steps(&cue), field_period_ticks(&cue))
    };
    assert_eq!(crate::CueConfig::default().field_period_s, 2.0);
    assert_eq!(at(0.5), (1, 10), "the old schedule");
    assert_eq!(at(2.0), (4, 40));
    assert_eq!(at(1.2), (2, 20), "rounded to the nearest step");
    assert_eq!(at(0.1), (1, 10), "at least one step");
    assert_eq!(at(0.0), (1, 10));
    assert_eq!(at(f64::NAN), (1, 10));
    assert_eq!(at(1e12), (MAX_STEPS, MAX_STEPS * CUE_STEP_TICKS), "clamped");
}

/// The scent fixture: a plain, the layer with two grazers, the channel they lay.
fn walkers() -> (World, Flora, crate::FaunaConfig, Vec<crate::Animal>, crate::scent::ScentChannel) {
    use fixture::*;
    let world = clock_off(11);
    let flora = Flora::new(FloraConfig::default());
    let config = crate::FaunaConfig::default();
    let mut fauna = crate::Fauna::new(config);
    for k in 0..2u64 {
        let id = introduce(&mut fauna, &world, crate::Founder::Browser, crate::StartingStores::FULL);
        place(&mut fauna, id, 1.0 + 4.0 * k as f64, 1.0 + 0.5 * k as f64, EAST);
    }
    let rows = fauna.animals().to_vec();
    let ch = config.founder(crate::Founder::Browser).senses.scent.expect("a grazer lays a scent");
    (world, flora, config, rows, ch)
}

/// The bodies walk a voxel east each step.
fn walked(rows: &[crate::Animal], step: u32) -> Vec<crate::Animal> {
    rows.iter().map(|a| crate::Animal { site: Site { x: a.site.x + step, ..a.site }, ..*a }).collect()
}

/// **The bodies' scent is laid where they walked, once a step, and an update of four steps is
/// four of the old updates.** Two bodies walking a voxel a step: the old field updated every
/// step with the bodies where they stood; the new one laying every step and updating every
/// fourth. After eight steps the levels are the same, bit for bit: no laying lost, doubled or
/// moved to the update's tick.
#[test]
fn the_scent_laid_between_updates_is_laid_once_where_it_was_laid() {
    let (world, flora, config, rows, ch) = walkers();
    let (view, fv) = (world.view(), flora.view());
    let mut old = crate::scent::ScentField::default();
    let mut new = crate::scent::ScentField::default();
    for step in 0..8u32 {
        let here = walked(&rows, step);
        old.update(&view, &fv, &here, &config);
        new.lay(&here, &config);
        if step % 4 == 3 {
            new.run(&view, &fv, &config, 4);
            assert_eq!(old.levels_text(), new.levels_text(), "after step {step}");
        }
    }
    let a = &rows[0];
    assert!(old.level(&view, ch, i64::from(a.site.x) + 7, a.site.y, a.site.z) > 0.0, "non-vacuous: the trail's end smells");
}

/// **The first update after a load from before (fewer layings than steps)** lays nothing on the
/// steps that have none, as the old field updated with no bodies; **more layings than steps**
/// (a longer wait) all reach the field: with no decay, the field holds exactly what was laid.
#[test]
fn missing_layings_lay_nothing_and_extra_ones_are_kept() {
    let (world, flora, mut config, rows, _) = walkers();
    let (view, fv) = (world.view(), flora.view());
    let mut old = crate::scent::ScentField::default();
    let mut new = crate::scent::ScentField::default();
    for step in 0..4u32 {
        let here = if step < 2 { Vec::new() } else { walked(&rows, step) };
        old.update(&view, &fv, &here, &config);
        if step >= 2 {
            new.lay(&here, &config);
        }
    }
    new.run(&view, &fv, &config, 4);
    assert_eq!(old.levels_text(), new.levels_text(), "two empty steps, then the two layings");

    // Mass: no decay, nothing dropped; five layings into a four-step update.
    config.scent.half_life_s = f64::INFINITY;
    config.scent.threshold = 0.0;
    let mut field = crate::scent::ScentField::default();
    let mut laid = 0.0;
    for step in 0..5u32 {
        let here = walked(&rows, step);
        laid += here.iter().map(|a| config.scent.deposit_per_s * a.organic() * CUE_STEP_S).sum::<f64>();
        field.lay(&here, &config);
    }
    field.run(&view, &fv, &config, 4);
    let held: f64 = (0..view.config.width)
        .flat_map(|x| (0..view.config.depth).map(move |z| (x, z)))
        .filter(|&(x, z)| x % 2 == 0 && z % 2 == 0)
        .map(|(x, z)| {
            crate::scent::ScentChannel::ALL.iter().map(|&c| field.level(&view, c, i64::from(x), fixture::SURFACE_Y, z)).sum::<f64>()
        })
        .sum();
    assert!(laid > 0.0 && (held - laid).abs() <= 1e-9 * laid, "laid {laid}, held {held}");
}
