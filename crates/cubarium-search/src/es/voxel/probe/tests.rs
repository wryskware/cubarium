//! CHOICE-PROBE, mechanism only, on the staged feed scene's world (lanternjaws and their
//! prey) with an untrained menu brain as the "clone" (a few hundred ticks at most):
//!
//! - a branch from a fork with the baseline's own choice and the same stream reproduces the
//!   parent's (the trunk's) outcome, and a repeat reproduces a branch, each within a precision
//!   tolerance (no bit-identical requirement);
//! - a forced intent is the one the body then holds, in its brain and in the fauna's record;
//!   a perturbed branch makes the baseline's own decision;
//! - the probe reads a branch exactly as the trainer reads a window: its read-only recorder
//!   records what the trainer's exploring recorder records on the same run, and its judge
//!   over a span is the sum of the trainer's per-decision judge rewards over that span.

use std::sync::Arc;

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::Sim;
use cubarium_voxel_sim::mode_scenes::{self, ModeScene};

use super::*;
use crate::es::voxel::kin::{KinShares, LineageKin};
use crate::es::voxel::pg::reward::trajectories;
use crate::es::voxel::pg::{ExplorePlan, Recorder};
use crate::es::voxel::two_layer::{MenuHeads, TwoLayerNet, TwoLayerShape, initial_center};

const F: Founder = Founder::Lanternjaw;

fn lineage() -> ProbeLineage {
    let heads = MenuHeads { kick: false, call_kinds: 0, rest: false, top_hidden: 8, pointer_width: 4 };
    let shape = TwoLayerShape::menu_from_manifest(&F.manifest(), heads);
    let net = Arc::new(TwoLayerNet::new(shape.clone(), initial_center(&shape, 17)).unwrap());
    let kin = LineageKin { shares: KinShares::uniform(0.5), ..Default::default() };
    ProbeLineage::new(F, net, kin)
}

fn knobs(horizons_s: Vec<f64>) -> ProbeKnobs {
    ProbeKnobs { horizons_s, water_every: 1, ..ProbeKnobs::default() }
}

/// A feed-scene world on the "clone", run until its lanternjaws sample.
fn world(l: &ProbeLineage) -> Sim {
    let cfg = mode_scenes::Config { duration_s: 10.0, ..mode_scenes::Config::default() };
    let mut sim = mode_scenes::found(&cfg, ModeScene::Feed, 3).unwrap().sim;
    l.install(&mut sim);
    for _ in 0..12 {
        sim.step();
    }
    sim
}

fn focal(sim: &Sim) -> u64 {
    run::pick_focal(sim, F, &Default::default(), 1, &[]).expect("a lanternjaw sampling")
}

/// Step `sim` until body `id`'s probe log holds its fork decision.
fn until_decided(sim: &mut Sim, log: &Arc<Mutex<ProbeLog>>) -> ForkDecision {
    for _ in 0..40 {
        sim.step();
        if let Some(d) = log.lock().unwrap().decision.clone() {
            return d;
        }
    }
    panic!("the focal body never decided");
}

#[test]
fn a_branch_with_the_baselines_choice_reproduces_the_parent() {
    let l = lineage();
    let k = knobs(vec![2.0, 6.0]);
    let mut trunk = world(&l);
    let id = focal(&trunk);
    let start = SimStart::capture(&trunk, &[F]);
    // The parent: the trunk itself runs on, read as a branch is.
    let records: Vec<KinRecord> = trunk.fauna().view().animals.iter().filter(|a| a.founder.is_some()).map(KinRecord::of).collect();
    let roster = Roster::fixed(&records);
    let log = l.put_probe(&mut trunk, id, Arm::Baseline, &k, 0).unwrap();
    let mut rec = Recorder::observe(&mut trunk, F, false);
    let horizons = k.horizon_ticks();
    let ticks = *horizons.last().unwrap();
    for t in 0..ticks {
        rec.before_step(t);
        trunk.step();
        rec.after_step(&mut trunk, t + 1);
    }
    let parent = read_branch(&rec.finish(), &roster, &l.kin, id, &horizons);
    let parent_decision = log.lock().unwrap().decision.clone().expect("the trunk's decision");

    let branch = run_branch(&start, &l, id, Arm::Baseline, &k, &k.horizon_ticks(), 0).unwrap();
    let repeat = run_branch(&start, &l, id, Arm::Repeat, &k, &k.horizon_ticks(), 0).unwrap();
    // No bit-identical requirement: the parent and a branch agree to a precision far below
    // any choice's effect (the save keeps the state to about 1e-8 relative; a repeat from the
    // same bytes is exact on one thread).
    let tol = 1e-6;
    let close = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol * (1e-3 + x.abs().max(y.abs())));
    let d = branch.decision.as_ref().expect("the branch's decision");
    assert_eq!((d.sample, d.held_before, d.held, d.argmax, &d.valid), (parent_decision.sample, parent_decision.held_before, parent_decision.held, parent_decision.argmax, &parent_decision.valid));
    assert!(close(&d.probs, &parent_decision.probs), "the fork decision reproduces: {:?} vs {:?}", d.probs, parent_decision.probs);
    assert!(close(&branch.reading.judge, &parent.judge), "branch {:?} vs parent {:?}", branch.reading.judge, parent.judge);
    assert!(close(&branch.reading.teacher, &parent.teacher));
    assert!(close(&branch.reading.lineage_judge, &parent.lineage_judge));
    assert!(close(&repeat.reading.judge, &branch.reading.judge), "a repeat reproduces a branch");
}

#[test]
fn a_forced_intent_is_the_one_the_body_holds() {
    let l = lineage();
    let k = knobs(vec![1.0]);
    let trunk = world(&l);
    let id = focal(&trunk);
    let start = SimStart::capture(&trunk, &[F]);
    let base = run_branch(&start, &l, id, Arm::Baseline, &k, &k.horizon_ticks(), 0).unwrap().decision.expect("a decision");
    let valid: Vec<usize> = base.valid.iter().enumerate().filter(|v| *v.1).map(|(i, _)| i).collect();
    assert!(valid.len() > 1, "the scene offers a choice");
    for &want in &valid {
        let mut sim = start.open(1, k.water_every).unwrap();
        l.install(&mut sim);
        let log = l.put_probe(&mut sim, id, Arm::Forced(want), &k, 0).unwrap();
        let d = until_decided(&mut sim, &log);
        assert_eq!(d.held, want, "the brain holds the forced intent");
        assert_eq!(d.change, Some(HoldChange::Forced));
        assert_eq!(d.probs, base.probs, "the top's own proposal is untouched");
        let a = sim.fauna().view().animal(id).copied().unwrap();
        assert_eq!(usize::from(a.intent.held), want, "the fauna's record holds it");
        assert_eq!(usize::from(a.intent.proposal), base.argmax, "the proposal stays the brain's");
        let r = run_branch(&start, &l, id, Arm::Forced(want), &k, &k.horizon_ticks(), 0).unwrap();
        assert_eq!(r.forced_held, Some(true));
    }
    // A perturbed branch makes the baseline's own decision; only what follows differs.
    let p = run_branch(&start, &l, id, Arm::Perturbed(0), &ProbeKnobs { perturb_sigmas: vec![0.1], ..k.clone() }, &k.horizon_ticks(), 7).unwrap();
    assert_eq!(p.decision.as_ref(), Some(&base));
}

#[test]
fn the_probe_reads_a_branch_as_the_trainer_reads_its_window() {
    let l = lineage();
    let mut sim = world(&l);
    let records: Vec<KinRecord> = sim.fauna().view().animals.iter().filter(|a| a.founder.is_some()).map(KinRecord::of).collect();
    let roster = Roster::fixed(&records);
    let arbitration = sim.fauna().config().founder(F).brain;
    // The trainer's exploring recorder drives and logs; the probe's reads the same run.
    let plan = ExplorePlan { net: Arc::clone(&l.net), arbitration, seed: 5 };
    let mut trainer = Recorder::begin(&mut sim, F, plan, false);
    let mut probe = Recorder::observe(&mut sim, F, false);
    let ticks = 120;
    for t in 0..ticks {
        trainer.before_step(t);
        probe.before_step(t);
        sim.step();
        trainer.after_step(&mut sim, t + 1);
        probe.after_step(&mut sim, t + 1);
    }
    let (a, b) = (trainer.finish(), probe.finish());
    assert_eq!(a.bodies.len(), b.bodies.len());
    for (x, y) in a.bodies.iter().zip(&b.bodies) {
        assert_eq!((x.id, x.start, x.died, x.stage, x.born_to), (y.id, y.start, y.died, y.stage, y.born_to));
        assert_eq!(x.series, y.series, "body {} reads the same energy", x.id);
        assert_eq!(x.drives, y.drives);
        assert!(y.decisions.is_empty(), "the probe's recorder logs nothing");
    }
    // The judge over a span is the trainer's per-decision judge rewards summed over it.
    let terms = crate::es::voxel::pg::reward::teacher_terms(&a, &roster, &l.kin.shares, &l.kin.pg);
    let judge: Vec<&dyn RewardTerm> = terms.iter().filter(|t| JUDGE_TERMS.contains(&t.name())).map(|t| t.as_ref()).collect();
    let (trajs, _) = trajectories(&a, 0, &judge, cubarium_voxel::DT);
    let mut checked = 0;
    for traj in &trajs {
        let i = a.bodies.iter().position(|x| x.id == traj.body).unwrap();
        let d = &a.bodies[i].decisions;
        let n = traj.steps.len();
        let to = if n < d.len() { d[n].tick } else { a.bodies[i].end() };
        let want: f64 = traj.steps.iter().map(|s| s.reward).sum();
        let (got, _) = judge_between(&b, &roster, &l.kin, i, d[0].tick, to);
        assert!((got - want).abs() <= 1e-12 * (1.0 + want.abs()), "body {}: probe {got} trainer {want}", traj.body);
        checked += 1;
    }
    assert!(checked > 0, "some body decided");
}

#[test]
fn a_fork_runs_the_baseline_every_valid_intent_and_the_floor() {
    let k = ProbeKnobs { perturb_sigmas: vec![1e-3, 1e-2], repeat_every: 3, ..ProbeKnobs::default() };
    let valid = [true, false, true, true];
    let arms = k.arms(3, &valid);
    assert_eq!(
        arms,
        vec![Arm::Baseline, Arm::Forced(0), Arm::Forced(2), Arm::Forced(3), Arm::Perturbed(0), Arm::Perturbed(1), Arm::Repeat]
    );
    assert!(!k.arms(4, &valid).contains(&Arm::Repeat));
    // Long forks read every horizon, short ones up to `short_s`.
    let k = ProbeKnobs { horizons_s: vec![10.0, 30.0, 120.0, 600.0], long_every: 4, short_s: 120.0, ..k };
    assert_eq!(k.horizons_for(8), k.horizon_ticks());
    assert_eq!(k.horizons_for(9), k.horizon_ticks()[..3].to_vec());
}
