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

/// The same "clone" with its top layer's weights scaled up: a sharp proposal that, on its own
/// rule, leaves an intent it does not prefer once the world's hold allows.
fn sharp_lineage(scale: f64) -> ProbeLineage {
    let heads = MenuHeads { kick: false, call_kinds: 0, rest: false, top_hidden: 8, pointer_width: 4 };
    let shape = TwoLayerShape::menu_from_manifest(&F.manifest(), heads);
    let mut theta = initial_center(&shape, 17);
    for i in crate::es::voxel::two_layer::TwoLayerLayout::new(&shape).range(crate::es::voxel::two_layer::Layer::Top) {
        theta[i] *= scale;
    }
    let net = Arc::new(TwoLayerNet::new(shape, theta).unwrap());
    let kin = LineageKin { shares: KinShares::uniform(0.5), ..Default::default() };
    ProbeLineage::new(F, net, kin)
}

fn knobs(horizons_s: Vec<f64>) -> ProbeKnobs {
    ProbeKnobs { horizons_s, water_every: 1, ..ProbeKnobs::default() }
}

/// A feed-scene world on the "clone", run until its lanternjaws sample.
fn world(l: &ProbeLineage) -> Sim {
    let cfg = mode_scenes::Config { duration_s: 10.0, ..mode_scenes::Config::default() };
    let base = mode_scenes::found(&cfg, ModeScene::Feed, 3).unwrap().sim;
    let mut sim = SimStart::capture(&base, &[]).open(1, 1).unwrap();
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

/// HUNT-PROBE: with `held_only`, the focal picker returns only a body whose held intent is in
/// the set, and none when no living body of the lineage holds one.
#[test]
fn held_only_picks_only_a_body_holding_a_named_intent() {
    let l = lineage();
    let sim = world(&l);
    let menu = cubarium_voxel_fauna::intent::menu_of(F);
    let held_of = |id: u64| usize::from(sim.fauna().view().animal(id).unwrap().intent.held);
    let living: Vec<usize> =
        sim.fauna().view().animals.iter().filter(|a| a.founder == Some(F)).map(|a| usize::from(a.intent.held)).collect();
    let (mut picked, mut unheld) = (0, 0);
    for k in 0..menu.named.len() {
        for seed in 0..8 {
            let got = run::pick_focal_held(&sim, F, &Default::default(), seed, &[], &[k]);
            if let Some(id) = got {
                assert_eq!(held_of(id), k, "the pick holds a named intent");
                picked += 1;
            }
            if !living.contains(&k) {
                assert_eq!(got, None, "no living body holds `{}`", menu.named[k].name);
                unheld += 1;
            }
        }
    }
    assert!(picked > 0 && unheld > 0, "the scene has a held and an unheld intent ({living:?})");
    // A set of several: every pick is in it.
    let set: Vec<usize> = living.iter().copied().take(2).collect();
    for seed in 0..16 {
        let id = run::pick_focal_held(&sim, F, &Default::default(), seed, &[], &set).expect("a body holding one");
        assert!(set.contains(&held_of(id)));
    }
    // Empty: the picking before the knob.
    for seed in 0..8 {
        assert_eq!(
            run::pick_focal_held(&sim, F, &Default::default(), seed, &[], &[]),
            run::pick_focal(&sim, F, &Default::default(), seed, &[])
        );
    }
}

/// HUNT-PROBE: an intent name not on the lineage's menu refuses the knobs and the run at
/// startup, naming it.
#[test]
fn an_unknown_held_only_name_refuses_the_run_by_name() {
    let menu = cubarium_voxel_fauna::intent::menu_of(F);
    let good = menu.named[1].name.to_string();
    let ok = ProbeKnobs { held_only: vec![good.clone()], ..ProbeKnobs::default() };
    assert_eq!(ok.resolve(F).unwrap(), vec![1]);
    let bad = ProbeKnobs { held_only: vec![good, "no_such_intent".into()], ..ProbeKnobs::default() };
    let e = bad.resolve(F).unwrap_err();
    assert!(e.contains("no_such_intent"), "{e}");
    let out = std::env::temp_dir().join("hunt-probe-refused-never-written");
    let e = run::run(&lineage(), &[], &bad, 1, &out).unwrap_err();
    assert!(e.contains("no_such_intent"), "{e}");
    assert!(!out.exists(), "a refused run writes nothing");
}

/// HUNT-PROBE: with `fullness`, every body of the probed lineage holds that fraction of its
/// store capacity right after the start opens (reserve and stomach proportional to the
/// fraction, empty at 0), and every other lineage keeps the save's stores. On the give-way
/// scene (a lanternjaw and a Veilhound).
#[test]
fn fullness_sets_the_probed_lineages_stores_and_no_one_elses() {
    let l = lineage();
    let cfg = mode_scenes::Config { duration_s: 10.0, ..mode_scenes::Config::default() };
    let mut sim = mode_scenes::found(&cfg, ModeScene::GiveWay, 3).unwrap().sim;
    l.install(&mut sim);
    let start = SimStart::capture(&sim, &[F]);
    let open = |fullness: Option<f64>| run::open_start(&start, 0, &l, &ProbeKnobs { fullness, water_every: 1, ..ProbeKnobs::default() }).unwrap();
    let stores = |sim: &Sim| -> Vec<(u64, Option<Founder>, f64, f64)> {
        sim.fauna().view().animals.iter().map(|a| (a.id, a.founder, a.reserve, a.stomach.total().organic)).collect()
    };
    let (base, zero, a, b) = (stores(&open(None)), stores(&open(Some(0.0))), stores(&open(Some(0.3))), stores(&open(Some(0.6))));
    let near = |x: f64, y: f64| (x - y).abs() <= 1e-9 * (1e-12 + x.abs().max(y.abs()));
    let mut probed = 0;
    let mut others = 0;
    for i in 0..base.len() {
        assert_eq!((zero[i].0, a[i].0, b[i].0), (base[i].0, base[i].0, base[i].0), "the same bodies");
        if base[i].1 == Some(F) {
            assert_eq!((zero[i].2, zero[i].3), (0.0, 0.0), "fullness 0 empties body {}", base[i].0);
            assert!(a[i].2 > 0.0 && a[i].3 > 0.0, "fullness 0.3 fills body {}", base[i].0);
            assert!(near(b[i].2, 2.0 * a[i].2), "reserve in proportion: {} vs {}", b[i].2, a[i].2);
            assert!(near(b[i].3, 2.0 * a[i].3), "stomach in proportion: {} vs {}", b[i].3, a[i].3);
            probed += 1;
        } else {
            for s in [&zero, &a, &b] {
                assert_eq!((s[i].2, s[i].3), (base[i].2, base[i].3), "body {} is untouched", base[i].0);
            }
            others += 1;
        }
    }
    assert!(probed > 0 && others > 0, "the scene has the lineage and another");
    let refused = ProbeKnobs { fullness: Some(1.5), ..ProbeKnobs::default() };
    assert!(refused.resolve(F).is_err());
}

/// HUNT-HOLD: with `force_hold_s` = H, a forced arm's focal body holds the forced intent in the
/// fauna's record at every tick from its decision until H has passed, its hold growing (the
/// record's hold start does not move), unless its lock is released; a released lock is
/// recorded before H, and the branch result carries it. H is past the world's own hold, and
/// the same forcing without the lock leaves some forced intent before H (the check bites).
#[test]
fn a_held_force_keeps_the_forced_intent_in_the_world_until_its_hold_passes() {
    let l = sharp_lineage(20.0);
    let trunk = world(&l);
    let hold_s = trunk.fauna().config().founder(F).brain.hold_s + 5.0;
    let k = ProbeKnobs { force_hold_s: hold_s, ..knobs(vec![hold_s + 1.0]) };
    let id = focal(&trunk);
    let start = SimStart::capture(&trunk, &[F]);
    let base = run_branch(&start, &l, id, Arm::Baseline, &k, &k.horizon_ticks(), 0).unwrap().decision.expect("a decision");
    let valid: Vec<usize> = base.valid.iter().enumerate().filter(|v| *v.1).map(|(i, _)| i).collect();
    assert!(valid.len() > 1, "the scene offers a choice");
    let period = F.manifest().controller_period_s;
    let per_s = f64::from(cubarium_voxel_fauna::TICK_HZ);
    let mut kept_through = 0;
    for &want in &valid {
        let mut sim = start.open(1, k.water_every).unwrap();
        l.install(&mut sim);
        let log = l.put_probe(&mut sim, id, Arm::Forced(want), &k, 0).unwrap();
        let d = until_decided(&mut sim, &log);
        assert_eq!(d.held, want);
        let Some(a) = sim.fauna().view().animal(id).copied() else { continue };
        let since = a.intent.since_tick;
        let decided_at = sim.fauna().tick();
        let mut released = None;
        loop {
            let elapsed = (sim.fauna().tick() - decided_at) as f64 / per_s;
            // The lock ends at the first decision whose hold age reaches H.
            if elapsed + period > hold_s {
                break;
            }
            if let Some(r) = log.lock().unwrap().lock_released_s {
                assert!(r < hold_s, "a release comes before the hold has passed: {r}");
                released = Some(r);
                break;
            }
            let Some(a) = sim.fauna().view().animal(id).copied() else { break };
            assert_eq!(usize::from(a.intent.held), want, "{elapsed} s after the decision the forced intent is held");
            assert_eq!(a.intent.since_tick, since, "the hold grows; it does not restart");
            sim.step();
        }
        if released.is_none() {
            kept_through += 1;
        }
        let r = run_branch(&start, &l, id, Arm::Forced(want), &k, &k.horizon_ticks(), 0).unwrap();
        match released {
            Some(x) => assert_eq!(r.lock_released_s, Some(x), "the branch records the release"),
            // A release in the last sample period before H is past the loop above.
            None => assert!(r.lock_released_s.is_none_or(|s| s + period + 1e-9 >= hold_s), "{:?}", r.lock_released_s),
        }
        if r.lock_released_s.is_none() {
            assert!(r.held_s.is_none_or(|h| h + 1e-9 >= hold_s), "a kept lock holds at least H: {:?}", r.held_s);
        }
    }
    assert!(kept_through > 0, "some forced intent runs its whole lock in this scene");
    // Unlocked, the brain's own rule leaves some forced intent within H.
    let k0 = ProbeKnobs { force_hold_s: 0.0, ..k.clone() };
    let left = valid.iter().any(|&want| {
        let r = run_branch(&start, &l, id, Arm::Forced(want), &k0, &k0.horizon_ticks(), 0).unwrap();
        r.held_s.is_some_and(|h| h + 1e-9 < hold_s)
    });
    assert!(left, "without the lock some forced intent is left before H");
}

/// HUNT-HOLD: the baseline, perturbed and repeat arms behave the same for any
/// `force_hold_s`, and never record a lock.
#[test]
fn the_unforced_arms_do_not_see_force_hold_s() {
    let l = lineage();
    let trunk = world(&l);
    let id = focal(&trunk);
    let start = SimStart::capture(&trunk, &[F]);
    let k0 = ProbeKnobs { perturb_sigmas: vec![0.1], ..knobs(vec![3.0]) };
    for arm in [Arm::Baseline, Arm::Perturbed(0), Arm::Repeat] {
        let a = run_branch(&start, &l, id, arm, &k0, &k0.horizon_ticks(), 7).unwrap();
        for h in [2.0, 60.0] {
            let k = ProbeKnobs { force_hold_s: h, ..k0.clone() };
            let b = run_branch(&start, &l, id, arm, &k, &k.horizon_ticks(), 7).unwrap();
            assert_eq!(a.decision, b.decision, "{arm:?} at force_hold_s {h}: the same decision");
            assert_eq!((a.held_s, a.lock_released_s), (b.held_s, b.lock_released_s), "{arm:?}");
            assert_eq!(a.trace, b.trace, "{arm:?} at force_hold_s {h}: the same path");
            assert_eq!(
                (&a.reading.judge, &a.reading.teacher, &a.reading.own, &a.reading.lineage_judge),
                (&b.reading.judge, &b.reading.teacher, &b.reading.own, &b.reading.lineage_judge),
                "{arm:?}"
            );
            assert_eq!(b.lock_released_s, None);
        }
    }
}

/// HUNT-HOLD: a negative or non-finite `force_hold_s` refuses the knobs at `resolve`, naming
/// it; 0 and a positive count resolve.
#[test]
fn a_negative_or_nan_force_hold_s_is_refused_by_name() {
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        let e = ProbeKnobs { force_hold_s: bad, ..ProbeKnobs::default() }.resolve(F).unwrap_err();
        assert!(e.contains("force_hold_s"), "{e}");
    }
    for ok in [0.0, 20.0] {
        assert!(ProbeKnobs { force_hold_s: ok, ..ProbeKnobs::default() }.resolve(F).is_ok());
    }
}
