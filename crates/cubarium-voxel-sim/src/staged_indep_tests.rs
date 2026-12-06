//! Independent checks of the staged runner's rolling verdict (RUN-VERDICT): a movement
//! window at every segment boundary, small-lineage and resume-grace movement notes that
//! persist, hard failures that stay hard, invalid runs kept apart from biological loss,
//! and thresholds read from the config.
//!
//! Worlds are tiny and never stepped: what a window saw is written into it directly
//! (bodies walked off their start, or held still and hungry at every sample), so no
//! verdict here depends on tuned ecology. Every threshold a test relies on is set
//! explicitly; none reads a default.

use std::collections::BTreeMap;

use cubarium_voxel::weather::DayMode;
use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::Flora;

use super::{Ended, Runner, StageConfig, Window};
use crate::{Sim, SimConfig, habitat};

const BIG: Founder = Founder::Blind;
const SMALL: Founder = Founder::Capgnawer;

/// A 32-wide authored ring, no night, seeded with exactly these lineage sizes.
fn world(sizes: &[(Founder, usize)]) -> Sim {
    let mut cfg = Config { width: 32, height: 24, depth: 6, ..Config::default() };
    cfg.day.mode = DayMode::Off;
    let mut w: World = crate::scene::authored(cfg);
    let mut flora = Flora::new(Default::default());
    let mut fauna_cfg = FaunaConfig::placeholder();
    fauna_cfg.founding.reference_land_m2 = 0.0;
    fauna_cfg.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
    let mut fauna = Fauna::new(fauna_cfg);
    let mut counts = [0; Founder::COUNT];
    for &(f, n) in sizes {
        counts[f.index()] = n;
    }
    habitat::seed_with_founder_counts(&mut w, &mut flora, &mut fauna, counts);
    let sim = Sim::ambient(w, flora, fauna, SimConfig::with_threads(1));
    for &(f, n) in sizes {
        assert_eq!(bodies_of(&sim, f).len(), n, "fixture seeds {n} {f:?} bodies");
    }
    sim
}

fn bodies_of(sim: &Sim, f: Founder) -> Vec<u64> {
    sim.fauna().view().animals.iter().filter(|a| a.founder == Some(f)).map(|a| a.id).collect()
}

/// Explicit thresholds: every one the verdict reads is set here, none left at a default.
fn config(name: &str, check_min: u64, segment_min: u64) -> (StageConfig, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("cubarium-staged-indep-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let args = vec!["indep".to_string(), format!("run={}", dir.display())];
    let cfg = StageConfig {
        dir,
        segment_min,
        check_min,
        keep: 4,
        expect: Vec::new(),
        still: Vec::new(),
        residual_tol: 1e-6,
        small_lineage_max: 2,
        resume_grace_min: 2,
        awake_share_min: 0.2,
        moved_min_voxels: 1.0,
        moved_bodies_min: 2,
        frozen_samples_min: 3,
        fed_rest_hungry_max: 0.5,
        ticks_per_min: 10,
    };
    (cfg, args)
}

fn resumed_args(args: &[String]) -> Vec<String> {
    let mut a = args.to_vec();
    a.push("resumed=1".into());
    a
}

/// The lineage's window-start bodies each walked `voxels` off their start, awake.
fn walked(w: &mut Window, f: Founder, voxels: f64) {
    let ids: Vec<u64> = w.start.iter().filter(|(_, (g, _))| *g == f).map(|(id, _)| *id).collect();
    w.awake[f.index()] = true;
    w.states[f.index()] = BTreeMap::from([("Walking".to_string(), 3 * ids.len() as u64)]);
    for id in ids {
        w.held.remove(&id);
        w.moved.insert(id, voxels);
    }
    w.path_m[f.index()] = voxels.max(0.1);
}

/// The lineage's window-start bodies awake, unexcused, hungry and held still at every
/// one of `samples` samples, with no path: a frozen lineage.
fn frozen(w: &mut Window, f: Founder, samples: u64) {
    let ids: Vec<u64> = w.start.iter().filter(|(_, (g, _))| *g == f).map(|(id, _)| *id).collect();
    w.awake[f.index()] = true;
    w.states[f.index()] = BTreeMap::from([("Walking".to_string(), samples * ids.len() as u64)]);
    w.resting_hungry[f.index()] = 0;
    w.path_m[f.index()] = 0.0;
    for id in ids {
        w.moved.remove(&id);
        w.held.insert(id, (f, samples, samples, 0));
    }
}

/// Drive minutes `from+1..=to`, letting `see` describe each open window before the
/// minute closes. Returns the first ending and its minute.
fn drive(
    runner: &mut Runner,
    sim: &Sim,
    from: u64,
    to: u64,
    mut see: impl FnMut(u64, &mut Window),
) -> Option<(u64, Ended)> {
    for m in from + 1..=to {
        if let Some(w) = runner.window.as_mut() {
            see(m, w);
        }
        if let Some(e) = runner.minute(sim, m) {
            return Some((m, e));
        }
    }
    None
}

fn read(dir: &std::path::Path, file: &str) -> String {
    std::fs::read_to_string(dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn summary(dir: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&read(dir, "summary.json")).expect("summary.json parses")
}

/// Req 1: a world that runs normally for its first segments and then freezes is caught
/// by the window the next boundary opens, long before the end. Two healthy segments come
/// first, so a window reopened only once (at the first boundary) would miss it.
#[test]
fn indep_a_freeze_after_two_healthy_segments_is_caught_at_the_next_window() {
    let mut sim = world(&[(BIG, 4)]);
    let (cfg, args) = config("late-freeze", 1, 3);
    let end = 40;
    let freeze_from = 2 * cfg.segment_min + 1;
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, end).unwrap();
    let samples = cfg.frozen_samples_min;
    let ended = drive(&mut runner, &sim, 0, end, |m, w| {
        if m > freeze_from { frozen(w, BIG, samples) } else { walked(w, BIG, 3.0) }
    });
    let Some((at, Ended::Failed(why))) = ended else {
        panic!("a world frozen after minute {freeze_from} must stop: {ended:?}")
    };
    // The next boundary after the freeze is at most a segment away, and its window
    // closes check_min later.
    assert!(
        at > freeze_from && at <= freeze_from + cfg.segment_min + cfg.check_min,
        "caught at m{at}, freeze from m{freeze_from}, end m{end}: {why}"
    );
    assert!(why.contains(BIG.name()) && why.contains("frozen"), "{why}");
    assert_eq!(summary(&cfg.dir)["invalid"], true);
    std::fs::remove_dir_all(&cfg.dir).unwrap();
}

/// Req 2 and 6: a 2-body lineage that does not move beside a 4-body lineage that does is
/// a note, and the run finishes; the note names the lineage and survives a resume into
/// both `notes` and `summary.json`.
#[test]
fn indep_a_resting_small_lineage_is_a_note_that_survives_resume() {
    let mut sim = world(&[(BIG, 4), (SMALL, 2)]);
    let (cfg, args) = config("small-note", 1, 2);
    let end = 8;
    let samples = cfg.frozen_samples_min;
    let see = |_: u64, w: &mut Window| {
        walked(w, BIG, 3.0);
        frozen(w, SMALL, samples);
    };
    let mut first = Runner::start(cfg.clone(), &args, &mut sim, 0, end).unwrap();
    assert_eq!(drive(&mut first, &sim, 0, 3, see), None, "a small-lineage failure does not stop the run");
    let noted = |text: &str| text.lines().filter(|l| l.contains(SMALL.name())).count();
    assert!(noted(&read(&cfg.dir, "notes")) > 0, "first leg notes {}", SMALL.name());
    drop(first);
    // Resume from the latest checkpoint, as `resume=DIR` does.
    let (at, _) = *super::checkpoints(&cfg.dir).last().expect("a checkpoint");
    let mut second = Runner::start(cfg.clone(), &resumed_args(&args), &mut sim, at, end).unwrap();
    assert_eq!(drive(&mut second, &sim, at, end, see), Some((end, Ended::Done)));
    let notes = read(&cfg.dir, "notes");
    let first_leg = notes.lines().filter(|l| l.contains(SMALL.name())).any(|l| l.starts_with("m0-") || l.starts_with("m1-"));
    assert!(first_leg, "the first leg's note is kept after the resume:\n{notes}");
    let s = summary(&cfg.dir);
    let in_summary: Vec<String> = s["notes"].as_array().expect("notes array").iter().map(|n| n.as_str().unwrap().to_string()).collect();
    assert!(
        in_summary.iter().any(|l| l.contains(SMALL.name()) && (l.starts_with("m0-") || l.starts_with("m1-"))),
        "summary.json keeps the first leg's note: {in_summary:?}"
    );
    assert_eq!(s["invalid"], false);
    assert!(!cfg.dir.join("FAILED").exists());
    std::fs::remove_dir_all(&cfg.dir).unwrap();
}

/// Req 6 (and 4): the same 2-body lineage fails once `small_lineage_max` is 1, and a body
/// that moved 1.5 voxels counts as moved at `moved_min_voxels` 1 but not at 2.
#[test]
fn indep_thresholds_from_config_change_the_verdict() {
    let mut sim = world(&[(BIG, 4), (SMALL, 2)]);
    let (mut cfg, args) = config("threshold", 1, 2);
    cfg.small_lineage_max = 1;
    let samples = cfg.frozen_samples_min;
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 6).unwrap();
    let ended = drive(&mut runner, &sim, 0, 6, |_, w| {
        walked(w, BIG, 3.0);
        frozen(w, SMALL, samples);
    });
    let Some((_, Ended::Failed(why))) = ended else {
        panic!("small_lineage_max=1 makes a 2-body freeze hard: {ended:?}")
    };
    assert!(why.contains(SMALL.name()), "{why}");
    std::fs::remove_dir_all(&cfg.dir).unwrap();

    let (mut cfg, _) = config("threshold-moved", 1, 2);
    let mut w = Window::open(&sim);
    walked(&mut w, BIG, 1.5);
    walked(&mut w, SMALL, 1.5);
    cfg.moved_min_voxels = 1.0;
    w.verdict(&sim, &cfg).expect("1.5 voxels is a move at a 1-voxel threshold");
    cfg.moved_min_voxels = 2.0;
    let why = w.verdict(&sim, &cfg).expect_err("1.5 voxels is no move at a 2-voxel threshold");
    assert!(why.contains(BIG.name()), "{why}");
}

/// Req 4: every animal in the world frozen is a hard failure even when each lineage is
/// small enough for a note on its own: the small-lineage exemption must not hide a
/// whole-world freeze.
#[test]
fn indep_a_whole_world_freeze_of_small_lineages_stays_hard() {
    let mut sim = world(&[(BIG, 2), (SMALL, 2)]);
    let (cfg, args) = config("world-freeze", 1, 2);
    let samples = cfg.frozen_samples_min;
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 6).unwrap();
    let ended = drive(&mut runner, &sim, 0, 6, |_, w| {
        frozen(w, BIG, samples);
        frozen(w, SMALL, samples);
    });
    let _ = std::fs::remove_dir_all(&cfg.dir);
    assert!(
        matches!(ended, Some((_, Ended::Failed(_)))),
        "every animal frozen must fail the run, got {ended:?}"
    );
}

/// Req 3 and 6: after a resume from a checkpoint just past a strict pass, a large frozen
/// lineage in the resumed window is a note; the next window, beyond `resume_grace_min`
/// of the resume, is strict. With `resume_grace_min` 0 the resumed window is strict.
#[test]
fn indep_resume_grace_covers_only_the_resumed_window() {
    let mut sim = world(&[(BIG, 4)]);
    for grace in [2, 0] {
        let (mut cfg, args) = config(&format!("grace-{grace}"), 2, 2);
        cfg.resume_grace_min = grace;
        let samples = cfg.frozen_samples_min;
        let end = 12;
        let mut first = Runner::start(cfg.clone(), &args, &mut sim, 0, end).unwrap();
        assert_eq!(drive(&mut first, &sim, 0, 4, |_, w| walked(w, BIG, 3.0)), None);
        drop(first);
        let (at, _) = *super::checkpoints(&cfg.dir).last().expect("a checkpoint");
        assert_eq!(at, 4, "boundaries every 2 minutes put a checkpoint at m4");
        let mut resumed = Runner::start(cfg.clone(), &resumed_args(&args), &mut sim, at, end).unwrap();
        let ended = drive(&mut resumed, &sim, at, end, |_, w| frozen(w, BIG, samples));
        let Some((failed_at, Ended::Failed(why))) = ended else {
            panic!("grace={grace}: a frozen 4-body lineage must fail once out of grace: {ended:?}")
        };
        assert!(why.contains(BIG.name()), "{why}");
        if grace == 0 {
            assert_eq!(failed_at, at + cfg.check_min, "no grace: the resumed window is strict");
        } else {
            assert!(
                failed_at > at + cfg.check_min && failed_at <= at + cfg.segment_min + cfg.check_min,
                "grace covers the resumed window only: failed at m{failed_at}"
            );
            assert!(read(&cfg.dir, "notes").lines().any(|l| l.contains(BIG.name()) && l.starts_with(&format!("m{at}-"))));
        }
        std::fs::remove_dir_all(&cfg.dir).unwrap();
    }
}

/// Req 4: a required counter still at zero beside a small-lineage note, and a ledger
/// break inside a resumed window under grace, both stay hard.
#[test]
fn indep_ledger_breaks_and_dead_counters_are_never_downgraded() {
    let mut sim = world(&[(BIG, 4), (SMALL, 2)]);
    let (mut cfg, _) = config("dead-counter", 1, 2);
    let samples = cfg.frozen_samples_min;
    cfg.expect = vec!["burrs_picked".into()];
    let mut w = Window::open(&sim);
    walked(&mut w, BIG, 3.0);
    frozen(&mut w, SMALL, samples);
    let why = w.verdict(&sim, &cfg).expect_err("a required counter at zero is hard");
    assert!(why.contains("burrs_picked"), "{why}");

    let (cfg, args) = config("ledger", 2, 2);
    let mut first = Runner::start(cfg.clone(), &args, &mut sim, 0, 10).unwrap();
    assert_eq!(drive(&mut first, &sim, 0, 4, |_, w| { walked(w, BIG, 3.0); walked(w, SMALL, 3.0) }), None);
    drop(first);
    let (at, _) = *super::checkpoints(&cfg.dir).last().expect("a checkpoint");
    let mut resumed = Runner::start(cfg.clone(), &resumed_args(&args), &mut sim, at, 10).unwrap();
    assert!(resumed.window.as_ref().unwrap().resume_after_pass, "fixture: the resumed window has grace");
    // A colony-to-fauna transfer booked on one side only.
    sim.fauna_mut()
        .ecs_mut()
        .resource_mut::<cubarium_voxel_colony::ColonyState>()
        .ledger
        .eaten_out
        .organic += 1.0;
    let ended = drive(&mut resumed, &sim, at, 10, |_, w| frozen(w, BIG, samples));
    let Some((failed_at, Ended::Failed(why))) = ended else { panic!("a ledger break must stop: {ended:?}") };
    assert!(why.contains("organic"), "the ledger break is in the reason: {why}");
    // The grace window's own check is the first one after the break; a later strict
    // window catching it would mean the grace window downgraded it.
    assert!(failed_at <= at + cfg.check_min, "the grace window's check fails it: m{failed_at}");
    assert_eq!(summary(&cfg.dir)["invalid"], true);
    std::fs::remove_dir_all(&cfg.dir).unwrap();
}

/// Req 5: a lineage dying out is biological loss on a valid run; a world defect (every
/// controller dropped mid-run) is invalid and is not reported as loss.
#[test]
fn indep_loss_and_invalid_are_reported_apart() {
    let mut sim = world(&[(BIG, 4), (SMALL, 2)]);
    let (cfg, args) = config("loss", 1, 2);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 4).unwrap();
    walked(runner.window.as_mut().unwrap(), BIG, 3.0);
    for id in bodies_of(&sim, SMALL) {
        sim.fauna_mut().remove_body(id).unwrap();
    }
    let ended = drive(&mut runner, &sim, 0, 4, |_, w| walked(w, BIG, 3.0));
    assert_eq!(ended, Some((4, Ended::Done)), "extinction under the treatment is a result");
    let s = summary(&cfg.dir);
    assert_eq!((s["invalid"].clone(), s["biological_loss"].clone()), (false.into(), true.into()), "{s}");
    std::fs::remove_dir_all(&cfg.dir).unwrap();

    // A fresh run on the same (now one-lineage) world: no loss, then a defect.
    let (cfg, args) = config("defect", 1, 2);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 6).unwrap();
    assert_eq!(drive(&mut runner, &sim, 0, 2, |_, w| walked(w, BIG, 3.0)), None);
    for id in bodies_of(&sim, BIG) {
        sim.fauna_mut().take_controller(id);
    }
    let ended = drive(&mut runner, &sim, 2, 6, |_, w| walked(w, BIG, 3.0));
    assert!(matches!(ended, Some((_, Ended::Failed(_)))), "dropped controllers stop the run: {ended:?}");
    let s = summary(&cfg.dir);
    assert_eq!((s["invalid"].clone(), s["biological_loss"].clone()), (true.into(), false.into()), "{s}");
    std::fs::remove_dir_all(&cfg.dir).unwrap();
}

/// Parent's call (2026-10-28): a whole-world freeze right after a resume is the broken
/// load path (controllers dropped on load), so resume grace never hides it: two lineages,
/// both frozen in the resumed window, fail at that window's own check.
#[test]
fn a_whole_world_freeze_inside_resume_grace_stays_hard() {
    let mut sim = world(&[(BIG, 4), (SMALL, 3)]);
    let (mut cfg, args) = config("grace-world-freeze", 2, 2);
    cfg.resume_grace_min = 2;
    let samples = cfg.frozen_samples_min;
    let end = 12;
    let mut first = Runner::start(cfg.clone(), &args, &mut sim, 0, end).unwrap();
    let walk = |_: u64, w: &mut _| {
        walked(w, BIG, 3.0);
        walked(w, SMALL, 3.0);
    };
    assert_eq!(drive(&mut first, &sim, 0, 4, walk), None);
    drop(first);
    let (at, _) = *super::checkpoints(&cfg.dir).last().expect("a checkpoint");
    let mut resumed = Runner::start(cfg.clone(), &resumed_args(&args), &mut sim, at, end).unwrap();
    let ended = drive(&mut resumed, &sim, at, end, |_, w| {
        frozen(w, BIG, samples);
        frozen(w, SMALL, samples);
    });
    let _ = std::fs::remove_dir_all(&cfg.dir);
    let Some((failed_at, Ended::Failed(why))) = ended else {
        panic!("a whole world frozen after a resume must fail: {ended:?}")
    };
    assert_eq!(failed_at, at + cfg.check_min, "grace does not cover a whole-world freeze");
    assert!(why.contains("whole world frozen"), "{why}");
}
