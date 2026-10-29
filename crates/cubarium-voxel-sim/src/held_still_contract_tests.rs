//! Independent tick-observation tests. A single setup tick installs steer readings;
//! the window then sees hand-authored body states, without running an ecology study.
use super::{founder_bodies, hungry_rester, seeded};
use crate::staged::{StageConfig, Window};
use crate::{Sim, SimConfig};
use cubarium_voxel_fauna::{Founder, State, TICK_HZ};

fn fixture(count: usize) -> (Sim, StageConfig, u64) {
    let mut counts = [0; Founder::COUNT];
    counts[Founder::Blind.index()] = count;
    let (world, flora, fauna, _) = seeded(32, Some(counts), 0.0);
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    // Controllers run on each body's own phase: step until every body has been read once.
    for _ in 0..4 * u64::from(TICK_HZ) {
        sim.step();
        if founder_bodies(sim.fauna()).iter().all(|&(b, _)| sim.fauna().steer_of(b).is_some()) {
            break;
        }
    }
    let bodies = founder_bodies(sim.fauna());
    assert_eq!(bodies.len(), count);
    let id = bodies[0].0;
    for (other, _) in bodies {
        assert!(
            sim.fauna().steer_of(other).is_some(),
            "fixture: controller has read body"
        );
        let mut a = hungry_rester(sim.fauna(), other);
        a.eating = other == id;
        *sim.fauna_mut().body_mut(other) = a;
    }
    let cfg = StageConfig {
        small_lineage_max: 0,
        frozen_samples_min: 2,
        fed_rest_hungry_max: 0.5,
        awake_share_min: 0.25,
        moved_min_voxels: 0.75,
        moved_bodies_min: 1,
        residual_tol: 1e-6,
        ..StageConfig::default()
    };
    (sim, cfg, id)
}

// `ticks = 1` starts just after a sample. Each call ends at the next 1 Hz sample,
// with Resting at that instant. Never insert or remove Window::bit in these tests.
fn second(w: &mut Window, sim: &mut Sim, id: u64, observation: Option<(u64, State)>) {
    let hz = u64::from(TICK_HZ);
    for tick in 1..=hz {
        sim.fauna_mut().body_mut(id).state = match observation {
            Some((at, state)) if tick == at => state,
            _ => State::Resting,
        };
        w.watch(sim);
    }
}

#[test]
fn held_still_between_sample_bites_excuse_only_the_feeder() {
    let (mut sim, cfg, id) = fixture(2);
    let other = founder_bodies(sim.fauna())[1].0;
    sim.fauna_mut().body_mut(other).eating = true;
    for phase in [1, u64::from(TICK_HZ) / 2, u64::from(TICK_HZ) - 1] {
        let mut w = Window::open(&sim);
        w.ticks = 1;
        for _ in 0..3 {
            second(&mut w, &mut sim, id, Some((phase, State::Cropping)));
        }
        assert_eq!(
            w.held[&id],
            (Founder::Blind, 3, 0, 0),
            "between-sample bites excuse the feeding body"
        );
        assert_eq!(
            w.held[&other],
            (Founder::Blind, 3, 3, 0),
            "one body's bite must not excuse its neighbour"
        );
        assert_eq!(
            w.resting_hungry[Founder::Blind.index()],
            3,
            "only the non-feeder rests hungry"
        );
        assert_eq!(w.frozen_bodies(Founder::Blind, &cfg), 1);
    }
}

#[test]
fn held_still_one_bite_does_not_excuse_later_samples() {
    let (mut sim, cfg, id) = fixture(1);
    let mut w = Window::open(&sim);
    w.ticks = 1;
    second(&mut w, &mut sim, id, Some((1, State::Cropping)));
    assert_eq!(w.held[&id].2, 0, "the first sample is excused by the bite");
    assert_eq!(w.resting_hungry[Founder::Blind.index()], 0);
    for expected in 1..=3 {
        second(&mut w, &mut sim, id, None);
        assert_eq!(
            w.held[&id].2, expected,
            "a bite excuses only the next sample"
        );
        assert_eq!(
            w.resting_hungry[Founder::Blind.index()],
            expected,
            "later hungry rests still count"
        );
    }
    let report = w.evaluate(&sim, &cfg);
    assert!(
        report.failures.iter().any(|s| s.contains("frozen:")),
        "a hungry stationary remainder must fail movement: {:?}",
        report.failures
    );
}

#[test]
fn held_still_noncropping_ticks_never_count_as_bites() {
    let (mut sim, _, id) = fixture(1);
    for state in [State::Resting, State::Asleep] {
        let mut w = Window::open(&sim);
        w.ticks = 1;
        second(&mut w, &mut sim, id, Some((1, state)));
        assert_eq!(
            w.held[&id].2, 1,
            "a non-cropping tick cannot excuse a hungry-held sample: {state:?}"
        );
        assert_eq!(
            w.resting_hungry[Founder::Blind.index()],
            1,
            "a non-cropping tick cannot excuse a hungry rest"
        );
    }
}

#[test]
fn held_still_one_frozen_body_defeats_an_otherwise_resting_lineage() {
    let (mut sim, cfg, id) = fixture(4);
    let mut w = Window::open(&sim);
    w.ticks = 1;
    for _ in 0..3 {
        second(&mut w, &mut sim, id, None);
    }
    assert_eq!(w.held[&id], (Founder::Blind, 3, 3, 0));
    assert_eq!(w.chosen_still(Founder::Blind, sim.fauna()), 3);
    assert_eq!(w.resting_hungry[Founder::Blind.index()], 3);
    assert!(
        w.resting_hungry[Founder::Blind.index()] as f64
            <= cfg.fed_rest_hungry_max * w.states[Founder::Blind.index()]["Resting"] as f64,
        "fixture: fed-rest majority would pass without the frozen-body guard"
    );
    let report = w.evaluate(&sim, &cfg);
    assert_eq!(
        report.failures.len(),
        1,
        "exactly the movement item fails: {:?}",
        report.failures
    );
    assert!(
        report.failures[0].contains("frozen:"),
        "{}",
        report.failures[0]
    );
    assert!(report.notes.iter().any(|s| s.contains("1/4 bodies frozen")));
    // Positive control: choosing to rest instead makes the same stationary lineage pass.
    sim.fauna_mut().body_mut(id).eating = false;
    let mut rested = Window::open(&sim);
    rested.ticks = 1;
    for _ in 0..3 {
        second(&mut rested, &mut sim, id, None);
    }
    assert!(
        rested.verdict(&sim, &cfg).is_ok(),
        "sated resting lineage remains allowed"
    );
}
