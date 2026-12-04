//! The one safe load, the staged runner's liveness check and pause/resume, and the
//! founding table's scaling with land area. Hand-built worlds, a few hundred ticks at
//! most; nothing here reads a tuned default.

use cubarium_voxel::weather::DayMode;
use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Flora, Species};

use super::{Ended, Runner, StageConfig, Window};
use crate::{Sim, SimConfig, habitat, saved};

/// A small authored ring with no night (every lineage awake), seeded with the habitat.
fn seeded(width: u32, counts: Option<[usize; Founder::COUNT]>, reference_land_m2: f64) -> (World, Flora, Fauna, habitat::Seeded) {
    let mut cfg = Config { width, height: 24, depth: 6, ..Config::default() };
    cfg.day.mode = DayMode::Off;
    let mut world = crate::scene::authored(cfg);
    let mut flora = Flora::new(Default::default());
    let mut fauna_cfg = FaunaConfig::placeholder();
    fauna_cfg.founding.reference_land_m2 = reference_land_m2;
    // These fixtures watch founded bodies from minute 0: the founding places them (ARRIVAL).
    fauna_cfg.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
    let mut fauna = Fauna::new(fauna_cfg);
    let s = match counts {
        Some(c) => habitat::seed_with_founder_counts(&mut world, &mut flora, &mut fauna, c),
        None => habitat::seed(&mut world, &mut flora, &mut fauna),
    };
    (world, flora, fauna, s)
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("cubarium-staged-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn founder_bodies(fauna: &Fauna) -> Vec<(u64, Founder)> {
    fauna.view().animals.iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect()
}

/// **A saved and reloaded habitat drives every founder body**: a controller on every
/// body and a birth factory for every lineage, through the directory loader and the
/// byte loader every tool uses. A raw `Fauna::load` (what the frozen study did) is
/// caught by the same check.
#[test]
fn a_reloaded_habitat_drives_every_founder_body() {
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    assert!(!founder_bodies(&fauna).is_empty(), "the seeded habitat has founder bodies");
    let dir = scratch("load");
    saved::save(&dir, &world, &flora, &fauna, 7).expect("saves");
    let s = saved::load(&dir, &[]).expect("loads");
    assert_eq!(s.minute, 7);
    let raw = Fauna::load(&std::fs::read(dir.join("fauna.bin")).unwrap()).unwrap();
    let bytes = |n: &str| std::fs::read(dir.join(n)).unwrap();
    let (_, _, decoded) = saved::decode(&bytes("world.bin"), &bytes("flora.bin"), &bytes("fauna.bin"), &[]).expect("decodes");
    std::fs::remove_dir_all(&dir).ok();
    for layer in [&s.fauna, &decoded] {
        saved::driven(layer).expect("every body driven");
        for (id, f) in founder_bodies(layer) {
            assert!(layer.has_controller(id), "body {id} ({f:?}) has a controller");
            assert!(layer.has_founder_factory(f), "{f:?} births are driven");
        }
    }
    assert!(saved::driven(&raw).is_err(), "a raw decode leaves the bodies undriven, and the check says so");
}

/// A policy-driven save is refused unless the caller names that lineage as the one it
/// drives by policy.
#[test]
fn a_policy_driven_save_needs_its_driver() {
    let (_, _, mut fauna, _) = seeded(64, None, 0.0);
    let f = founder_bodies(&fauna)[0].1;
    fauna.set_policy_driven(f, true);
    assert!(saved::restore(&mut fauna.clone(), &[]).is_err(), "no driver named: refused");
    saved::restore(&mut fauna, &[f]).expect("its driver named: restored");
}

fn stage(dir: &std::path::Path, extra: &[&str]) -> (StageConfig, Vec<String>) {
    let mut args = vec!["test".to_string(), format!("run={}", dir.display()), "check_min=1".into(), "segment_min=1".into()];
    args.extend(extra.iter().map(|s| s.to_string()));
    let mut cfg = StageConfig::from_args(&args).unwrap().expect("staged");
    cfg.ticks_per_min = 100;
    (cfg, args)
}

// Explicit liveness fixtures: no simulated minutes and no dependence on tuned ecology.
fn verdict_fixture(name: &str, bodies: usize) -> (Sim, StageConfig, Vec<String>) {
    let mut counts = [0; Founder::COUNT];
    counts[Founder::Blind.index()] = bodies;
    let (world, flora, fauna, _) = seeded(32, Some(counts), 0.0);
    let sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    assert_eq!(founder_bodies(sim.fauna()).len(), bodies);
    let (mut cfg, args) = stage(&scratch(name), &[]);
    cfg.segment_min = 4;
    cfg.small_lineage_max = 2;
    cfg.resume_grace_min = 2;
    cfg.awake_share_min = 0.25;
    cfg.moved_min_voxels = 0.75;
    cfg.moved_bodies_min = 2;
    cfg.frozen_samples_min = 2;
    cfg.fed_rest_hungry_max = 0.5;
    cfg.residual_tol = 1e-6;
    (sim, cfg, args)
}

fn exposed(window: &mut Window, cfg: &StageConfig) {
    for (&id, &(f, _)) in &window.start {
        window.awake[f.index()] = true;
        window.states[f.index()].insert("Resting".into(), cfg.frozen_samples_min);
        window.resting_hungry[f.index()] = cfg.frozen_samples_min;
        window
            .held
            .insert(id, (f, cfg.frozen_samples_min, cfg.frozen_samples_min, 0));
    }
}

fn moving(window: &mut Window, cfg: &StageConfig) {
    exposed(window, cfg);
    for (&id, &(f, _)) in &window.start {
        window.moved.insert(id, cfg.moved_min_voxels * 2.0);
        window.path_m[f.index()] += 1.0;
        window.held.remove(&id);
    }
}

#[test]
fn rolling_verdict_catches_a_world_frozen_after_the_first_segment() {
    let (mut sim, cfg, args) = verdict_fixture("rolling-late-freeze", 4);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 9).unwrap();
    moving(runner.window.as_mut().unwrap(), &cfg);
    assert_eq!(runner.minute(&sim, 1), None);
    moving(runner.window.as_mut().unwrap(), &cfg);
    assert_eq!(runner.minute(&sim, 2), None);
    assert!(
        runner.window.is_none(),
        "the short window closes between boundaries"
    );
    assert_eq!(runner.minute(&sim, 5), None);
    exposed(
        runner
            .window
            .as_mut()
            .expect("next boundary reopens the window"),
        &cfg,
    );
    let Some(Ended::Failed(why)) = runner.minute(&sim, 6) else {
        panic!("late freeze must stop")
    };
    assert!(why.contains("invalid:") && why.contains("frozen"), "{why}");
    assert!(cfg.dir.join("FAILED").exists());
    std::fs::remove_dir_all(cfg.dir).unwrap();
}

#[test]
fn rolling_verdict_notes_a_resting_two_body_lineage_and_preserves_the_note() {
    let (mut sim, cfg, args) = verdict_fixture("rolling-small", 2);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 3).unwrap();
    exposed(runner.window.as_mut().unwrap(), &cfg);
    assert_eq!(runner.minute(&sim, 1), None);
    assert!(
        runner.last_pass_minute.is_none(),
        "a movement note is not a strict pass"
    );
    moving(runner.window.as_mut().unwrap(), &cfg);
    assert_eq!(runner.minute(&sim, 2), None);
    assert_eq!(runner.minute(&sim, 3), Some(Ended::Done));
    for file in ["notes", "summary.json"] {
        let text = std::fs::read_to_string(cfg.dir.join(file)).unwrap();
        assert!(text.contains("movement note (small lineage)"), "{text}");
    }
    assert!(!cfg.dir.join("FAILED").exists());
    std::fs::remove_dir_all(cfg.dir).unwrap();
}

#[test]
fn rolling_verdict_dropped_controllers_fail_at_load_even_with_grace() {
    let (mut sim, cfg, mut args) = verdict_fixture("rolling-no-drivers", 2);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 6).unwrap();
    moving(runner.window.as_mut().unwrap(), &cfg);
    assert_eq!(runner.minute(&sim, 1), None);
    for (id, _) in founder_bodies(sim.fauna()) {
        sim.fauna_mut().take_controller(id);
    }
    args.push("resumed=1".into());
    let why = Runner::start(cfg.clone(), &args, &mut sim, 1, 6)
        .err()
        .expect("load defect fails immediately");
    assert!(
        why.contains("invalid:") && why.contains("no controller"),
        "{why}"
    );
    let summary = std::fs::read_to_string(cfg.dir.join("summary.json")).unwrap();
    assert!(summary.contains("\"invalid\": true"), "{summary}");
    std::fs::remove_dir_all(cfg.dir).unwrap();
}

#[test]
fn rolling_verdict_ledger_break_stays_hard_in_a_small_lineage_window() {
    let (mut sim, cfg, args) = verdict_fixture("rolling-ledger", 2);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 3).unwrap();
    exposed(runner.window.as_mut().unwrap(), &cfg);
    // A missing colony-to-fauna transfer: no stepping or ecological tuning involved.
    sim.fauna_mut()
        .ecs_mut()
        .resource_mut::<cubarium_voxel_colony::ColonyState>()
        .ledger
        .eaten_out
        .organic += 1.0;
    let Some(Ended::Failed(why)) = runner.minute(&sim, 1) else {
        panic!("ledger defect must stop")
    };
    assert!(why.contains("invalid:") && why.contains("organic"), "{why}");
    assert!(
        std::fs::read_to_string(cfg.dir.join("notes"))
            .unwrap()
            .contains("movement note")
    );
    std::fs::remove_dir_all(cfg.dir).unwrap();
}

#[test]
fn rolling_verdict_resume_grace_is_recent_first_window_only_and_does_not_renew() {
    let (mut sim, cfg, mut args) = verdict_fixture("rolling-resume", 4);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 8).unwrap();
    moving(runner.window.as_mut().unwrap(), &cfg);
    assert_eq!(runner.minute(&sim, 1), None);
    args.push("resumed=1".into());
    let mut resumed = Runner::start(cfg.clone(), &args, &mut sim, 1, 8).unwrap();
    assert!(resumed.window.as_ref().unwrap().resume_after_pass);
    exposed(resumed.window.as_mut().unwrap(), &cfg);
    assert_eq!(resumed.minute(&sim, 2), None);
    assert_eq!(
        resumed.last_pass_minute,
        Some(1),
        "notes do not renew the pass"
    );
    assert!(
        std::fs::read_to_string(cfg.dir.join("notes"))
            .unwrap()
            .contains("resume after recent pass")
    );
    exposed(resumed.window.as_mut().unwrap(), &cfg);
    assert!(
        matches!(resumed.minute(&sim, 3), Some(Ended::Failed(_))),
        "later windows remain strict"
    );
    // A checkpoint whose strict pass is too old, and a plain load, have no grace.
    let late = cfg.resume_grace_min + 2;
    runner.checkpoint(&sim, late).unwrap();
    let stale = Runner::start(cfg.clone(), &args, &mut sim, late, 8).unwrap();
    assert!(!stale.window.as_ref().unwrap().resume_after_pass);
    args.pop();
    let load = Runner::start(cfg.clone(), &args, &mut sim, 1, 8).unwrap();
    assert!(!load.window.as_ref().unwrap().resume_after_pass);
    std::fs::remove_dir_all(cfg.dir).unwrap();
}

#[test]
fn rolling_verdict_extinction_is_a_result_but_required_counters_stay_hard() {
    let (mut sim, mut cfg, args) = verdict_fixture("rolling-loss", 4);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 1).unwrap();
    exposed(runner.window.as_mut().unwrap(), &cfg);
    for (id, _) in founder_bodies(sim.fauna()) {
        sim.fauna_mut().remove_body(id).unwrap();
    }
    cfg.expect = vec!["burrs_picked".into()];
    let why = runner
        .window
        .as_ref()
        .unwrap()
        .verdict(&sim, &cfg)
        .expect_err("required counter still checked after loss");
    assert!(why.contains("burrs_picked did not move"), "{why}");
    assert_eq!(runner.minute(&sim, 1), Some(Ended::Done));
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(cfg.dir.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary["invalid"], false);
    assert_eq!(summary["biological_loss"], true);
    std::fs::remove_dir_all(cfg.dir).unwrap();
}

#[test]
fn rolling_verdict_thresholds_parse_validate_and_round_trip() {
    let args: Vec<String> = [
        "run=unused",
        "check_min=2",
        "small_lineage_max=4",
        "resume_grace_min=5",
        "awake_share_min=0.3",
        "moved_min_voxels=0.8",
        "moved_bodies_min=3",
        "frozen_samples_min=4",
        "fed_rest_hungry_max=0.4",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let cfg = StageConfig::from_args(&args).unwrap().unwrap();
    assert_eq!(cfg.small_lineage_max, 4);
    assert_eq!(cfg.resume_grace_min, 5);
    assert_eq!(cfg.moved_min_voxels, 0.8);
    assert_eq!(
        serde_json::from_str::<StageConfig>(&serde_json::to_string(&cfg).unwrap()).unwrap(),
        cfg
    );
    for bad in [
        "awake_share_min=NaN",
        "fed_rest_hungry_max=2",
        "moved_min_voxels=0",
        "residual_tol=-1",
        "frozen_samples_min=0",
    ] {
        assert!(
            StageConfig::from_args(&["run=unused".into(), bad.into()]).is_err(),
            "{bad}"
        );
    }
    assert!(StageConfig::from_args(&["small_lineage_max=4".into()]).is_err());
}

/// A failed save stops before continuing, pausing or declaring completion. A file
/// obstructs the checkpoint's temporary directory, including when tests run as root.
#[test]
fn a_checkpoint_write_failure_fails_the_run() {
    for (name, end, stop) in [
        ("running", 3, false),
        ("paused", 3, true),
        ("done", 1, false),
    ] {
        let dir = scratch(&format!("write-failure-{name}"));
        let (world, flora, fauna, _) = seeded(32, Some([0; Founder::COUNT]), 0.0);
        let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
        let (mut cfg, args) = stage(&dir, &[]);
        cfg.ticks_per_min = 1;
        let mut runner = Some(Runner::start(cfg, &args, &mut sim, 0, end).unwrap());
        std::fs::write(dir.join("ckpt/m000001.partial"), "obstruct the write").unwrap();
        if stop {
            std::fs::write(dir.join("STOP"), "").unwrap();
        }
        let tick0 = sim.world().tick();
        let ended = super::drive(&mut sim, &mut runner, 0, end, |_| {}, |_, _| {});
        let Ended::Failed(why) = ended else {
            panic!("failed checkpoint must stop: {ended:?}")
        };
        assert!(
            why.contains("checkpoint") && why.contains("m000001"),
            "{why}"
        );
        assert_eq!(sim.world().tick(), tick0 + 1, "no later segment runs");
        assert!(
            std::fs::read_to_string(dir.join("FAILED"))
                .unwrap()
                .contains(&why)
        );
        assert!(
            std::fs::read_to_string(dir.join("status"))
                .unwrap()
                .contains("state=invalid")
        );
        assert!(!dir.join("PAUSED").exists() && !dir.join("DONE").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// **The liveness check fails a frozen world**: bodies with no controller are refused at
/// the load, and, watched over a window, a lineage that neither moved nor fed is called
/// frozen.
#[test]
fn the_liveness_check_fails_frozen_animals() {
    let (world, flora, mut fauna, _) = seeded(64, None, 0.0);
    for (id, _) in founder_bodies(&fauna) {
        fauna.take_controller(id);
    }
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let dir = scratch("frozen");
    let (cfg, args) = stage(&dir, &[]);
    let err = Runner::start(cfg.clone(), &args, &mut sim, 0, 3).err().expect("the load check refuses it");
    assert!(err.contains("no controller"), "{err}");
    assert!(dir.join("FAILED").is_file());
    // Past the load check (as if the bodies had drivers there), the window still finds
    // them frozen: a factory with no body controllers.
    habitat::install_heuristics(sim.fauna_mut());
    let mut window = Window::open(&sim);
    for _ in 0..cfg.ticks_per_min {
        sim.step();
        window.watch(&sim);
    }
    let verdict = window.verdict(&sim, &cfg);
    std::fs::remove_dir_all(&dir).ok();
    let why = verdict.expect_err("frozen bodies fail");
    assert!(why.contains("frozen"), "{why}");
}

/// **A lineage idle by choice passes; the same idleness without controllers does not**: a
/// window in which every body was resting (a pack lying up at its den) and none moved or
/// fed is noted as idle while every body is driven, and called frozen once the bodies lose
/// their controllers.
#[test]
fn a_resting_driven_lineage_is_idle_and_an_undriven_one_is_frozen() {
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let dir = scratch("idle");
    let (cfg, _) = stage(&dir, &[]);
    std::fs::remove_dir_all(&dir).ok();
    // A window with no ticks in it: nobody moved or fed, and every sample says resting.
    let rested = |sim: &Sim| {
        let mut window = Window::open(sim);
        for f in Founder::ALL {
            let s = &mut window.states[f.index()];
            let n: u64 = s.values().sum();
            s.clear();
            s.insert("Resting".into(), n.max(1));
            window.awake[f.index()] = true;
        }
        window
    };
    let ok = rested(&sim).verdict(&sim, &cfg).expect("resting, driven lineages pass");
    assert!(ok.contains("idle"), "{ok}");
    for (id, _) in founder_bodies(sim.fauna()) {
        sim.fauna_mut().take_controller(id);
    }
    let why = rested(&sim).verdict(&sim, &cfg).expect_err("resting, undriven lineages fail");
    assert!(why.contains("frozen"), "{why}");
}

/// **A sated grazer is not asked to bite; one that wanted food is**: in a window where no
/// body ate, a grazer lineage whose bodies never had their eating latch on passes as sated,
/// and the same window counted as wanting fails for want of plant bites. Every lineage is
/// movement-exempt here, so only the grazing item is under test.
#[test]
fn a_sated_grazer_is_not_asked_to_bite_but_a_wanting_one_is() {
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let dir = scratch("sated");
    let names: Vec<&str> = Founder::ALL.iter().map(|f| f.name()).collect();
    let still = format!("still={}", names.join(","));
    let (cfg, _) = stage(&dir, &[still.as_str()]);
    std::fs::remove_dir_all(&dir).ok();
    // A window with no ticks in it: nobody ate, and every lineage was seen awake.
    let awake = |sim: &Sim| {
        let mut window = Window::open(sim);
        for f in Founder::ALL {
            let s = &mut window.states[f.index()];
            s.clear();
            s.insert("Walking".into(), 1);
            window.awake[f.index()] = true;
        }
        window
    };
    let ok = awake(&sim).verdict(&sim, &cfg).expect("sated grazers pass");
    assert!(ok.contains("sated"), "{ok}");
    // The same window, with each lineage's wanting count moved since its start.
    let mut wanting = awake(&sim);
    wanting.wanting = [u64::MAX; Founder::COUNT];
    let why = wanting.verdict(&sim, &cfg).expect_err("grazers that wanted food and took no bite fail");
    assert!(why.contains("no grazer bit a plant"), "{why}");
}

/// **An expected counter that stays zero fails the check**: the arm asks for burrs, and
/// no species carries any.
#[test]
fn an_expected_counter_that_stays_zero_fails() {
    let (world, mut flora, fauna, _) = seeded(64, None, 0.0);
    let mut fc = flora.config().clone();
    for s in Species::ALL {
        fc.species_mut(s).burr_pickup = 0.0;
    }
    flora.replace_config(fc).expect("valid");
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let dir = scratch("expect");
    let (cfg, args) = stage(&dir, &["expect=burrs_picked"]);
    let mut runner = Some(Runner::start(cfg, &args, &mut sim, 0, 3).expect("a driven world passes the load check"));
    let ended = super::drive(&mut sim, &mut runner, 0, 3, |_| {}, |_, _| {});
    std::fs::remove_dir_all(&dir).ok();
    match ended {
        Ended::Failed(why) => assert!(why.contains("burrs_picked did not move"), "{why}"),
        other => panic!("expected a failed check, got {other:?}"),
    }
    // An unknown counter is a failure too, not a pass.
    let none = serde_json::json!({});
    assert!(super::counter_delta("no_such_counter", (&none, &none), (&none, &none)).is_err());
}

/// **Stopped and resumed reaches the same state class as unstopped**: the same tick, the
/// ledgers conserved, the same animals present (no bit-identical requirement).
#[test]
fn a_stopped_and_resumed_run_matches_an_unstopped_one() {
    // Shredders only (no grazer to be asked for a bite in a few hundred ticks), exempt
    // from the movement test: this is about the stop and the resume.
    let mut counts = [0; Founder::COUNT];
    counts[Founder::Blind.index()] = 4;
    let (world, flora, fauna, _) = seeded(64, Some(counts), 0.0);
    let end = 3;
    // Unstopped.
    let a = scratch("straight");
    // A cloned layer has no minds (controllers are not cloned): it gets them back as a
    // load does.
    let mut twin = fauna.clone();
    saved::restore(&mut twin, &[]).unwrap();
    let mut sim = Sim::ambient(world.clone(), flora.clone(), twin, SimConfig::with_threads(1));
    let (cfg, args) = stage(&a, &["still=littershredder"]);
    let mut r = Some(Runner::start(cfg.clone(), &args, &mut sim, 0, end).unwrap());
    assert_eq!(super::drive(&mut sim, &mut r, 0, end, |_| {}, |_, _| {}), Ended::Done);
    // Stopped at the first boundary, then resumed from its checkpoint.
    let b = scratch("stopped");
    std::fs::create_dir_all(&b).unwrap();
    std::fs::write(b.join("STOP"), "").unwrap();
    let mut first = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let (cfg_b, args_b) = stage(&b, &args[4..].iter().map(String::as_str).collect::<Vec<_>>());
    let mut r = Some(Runner::start(cfg_b.clone(), &args_b, &mut first, 0, end).unwrap());
    assert_eq!(super::drive(&mut first, &mut r, 0, end, |_| {}, |_, _| {}), Ended::Paused);
    let resumed = super::resume_args(&["test".into(), format!("resume={}", b.display())], &[]).unwrap();
    assert!(super::resumed(&resumed));
    let load = resumed.iter().find_map(|x| x.strip_prefix("load=")).expect("the latest checkpoint");
    let s = saved::load(std::path::Path::new(load), &[]).unwrap();
    let minute0 = s.minute;
    assert!(minute0 > 0 && minute0 < end, "paused at a boundary");
    let mut second = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::with_threads(1));
    let mut cfg_r = StageConfig::from_args(&resumed).unwrap().unwrap();
    cfg_r.ticks_per_min = cfg_b.ticks_per_min;
    let mut r = Some(Runner::start(cfg_r, &resumed, &mut second, minute0, 999).unwrap());
    assert_eq!(r.as_ref().unwrap().end_minute(), end, "a resumed run keeps its own end");
    assert_eq!(super::drive(&mut second, &mut r, minute0, end, |_| {}, |_, _| {}), Ended::Done);
    for d in [&a, &b] {
        assert!(d.join("DONE").is_file());
        std::fs::remove_dir_all(d).ok();
    }
    assert_eq!(second.world().tick(), sim.world().tick(), "the same tick");
    for s in [&sim, &second] {
        let (w, fl, fa) = s.layers();
        assert!(super::Residuals::of(w, fl, fa).worst() <= 1e-6, "ledgers conserve");
    }
    let lineages = |s: &Sim| {
        let mut l: Vec<Founder> = founder_bodies(s.fauna()).into_iter().map(|b| b.1).collect();
        l.dedup();
        l
    };
    assert_eq!(lineages(&second), lineages(&sim), "the same animals present");
}

/// **The founding table scales with land area**: on two ring sizes the asked-for
/// founders per square metre of dry land agree within rounding, and the scale is the
/// land over the table's own area.
#[test]
fn the_founding_table_scales_with_land_area() {
    let mut counts = [0; Founder::COUNT];
    counts[Founder::Blind.index()] = 10;
    counts[Founder::Browser.index()] = 7;
    let reference = 20.0;
    let (_, _, _, small) = seeded(48, Some(counts), reference);
    let (_, _, _, large) = seeded(96, Some(counts), reference);
    for s in [&small, &large] {
        assert!(s.land_m2 > 0.0);
        assert!((s.land_scale - s.land_m2 / reference).abs() < 1e-12);
    }
    assert!(large.land_m2 > small.land_m2);
    for f in [Founder::Blind, Founder::Browser] {
        let i = f.index();
        for s in [&small, &large] {
            let exact = counts[i] as f64 * s.land_scale;
            assert!((s.wanted[i] as f64 - exact).abs() <= 0.5 + 1e-9, "{f:?}: {} for {exact}", s.wanted[i]);
        }
        // Per area: each side is within half a founder of the table's own density.
        let density = counts[i] as f64 / reference;
        for s in [&small, &large] {
            assert!((s.wanted[i] as f64 / s.land_m2 - density).abs() <= 0.5 / s.land_m2 + 1e-9);
        }
    }
    // Zero stays zero: a lineage the map leaves out is not founded by rounding up.
    assert_eq!(small.wanted[Founder::Lanternjaw.index()], 0);
    // With no reference the table is taken as written.
    let (_, _, _, as_written) = seeded(48, Some(counts), 0.0);
    assert_eq!(as_written.wanted, counts);
}

/// **Hungry and held still** (FROZEN-PREY): an awake body with its eating or emergency latch
/// on, still for a second, not biting and not resting by choice is held; each of those
/// conditions undone lets it go.
#[test]
fn a_hungry_still_awake_body_is_held_and_a_fed_or_moving_one_is_not() {
    let (_, _, fauna, _) = seeded(64, None, 0.0);
    let mut a = fauna.view().animals[0];
    a.state = cubarium_voxel_fauna::State::Walking;
    a.rest = None;
    a.hunkered = false;
    a.attached = None;
    a.mobility.mode = cubarium_voxel_fauna::MobilityMode::Ground;
    a.eating = true;
    a.emergency = false;
    a.mobility.retract_ticks = 0;
    a.still_ticks = u64::from(cubarium_voxel_fauna::TICK_HZ);
    let held = |a: &cubarium_voxel_fauna::Animal| {
        super::hungry_held(a, cubarium_voxel_fauna::still_reason_of(fauna.config(), a, None, false, false))
    };
    assert!(held(&a), "hungry, awake and still: held");
    let mut b = a;
    b.eating = false;
    assert!(!held(&b), "fed: a chosen stillness");
    b.emergency = true;
    assert!(held(&b), "the emergency latch is hunger too");
    let mut c = a;
    c.still_ticks = 0;
    assert!(!held(&c), "moving");
    let mut d = a;
    d.state = cubarium_voxel_fauna::State::Asleep;
    assert!(!held(&d), "asleep");
    let mut e = a;
    e.state = cubarium_voxel_fauna::State::Cropping;
    assert!(!held(&e), "biting");
}

/// **Resting while hungry is not idle by choice** (FROZEN-PREY): a window in which every
/// driven body rested passes as idle while the resting was fed; with the resting samples
/// hungry for most of the window, or with one body hungry and held still at every sample,
/// the lineage is no longer idle and, having neither moved nor fed, is called frozen.
#[test]
fn a_hungry_resting_lineage_is_frozen_not_idle() {
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let dir = scratch("hungry-idle");
    let (cfg, _) = stage(&dir, &[]);
    std::fs::remove_dir_all(&dir).ok();
    let samples = 10u64;
    let rested = |sim: &Sim| {
        let mut window = Window::open(sim);
        window.held.clear();
        for f in Founder::ALL {
            let s = &mut window.states[f.index()];
            s.clear();
            s.insert("Resting".into(), samples);
            window.awake[f.index()] = true;
        }
        window
    };
    let ok = rested(&sim).verdict(&sim, &cfg).expect("fed, resting, driven lineages pass");
    assert!(ok.contains("idle"), "{ok}");
    let mut hungry = rested(&sim);
    hungry.resting_hungry = [samples; Founder::COUNT];
    let why = hungry.verdict(&sim, &cfg).expect_err("hungry resting lineages fail");
    assert!(why.contains("frozen"), "{why}");
    let mut light = rested(&sim);
    light.resting_hungry = [samples / 2 - 1; Founder::COUNT];
    assert!(light.verdict(&sim, &cfg).is_ok(), "hungry for under half the resting: still idle");
    let (id, f) = founder_bodies(sim.fauna())[0];
    let mut one = rested(&sim);
    one.held.insert(id, (f, samples, samples, 0));
    let why = one.verdict(&sim, &cfg).expect_err("a body hungry and held all window");
    assert!(why.contains(&format!("{} frozen", f.name())), "{why}");
}

/// **Sleeping is not frozen**: a window started at night in which every driven body of
/// every lineage was asleep or resting with a chosen reason at each sample (a pack asleep
/// 59 % and resting 41 %, its resting samples hungry, so not idle by the state count:
/// the m186 failure) passes as still by choice. The same window with the bodies awake,
/// hungry and held still (no chosen reason), or with one body exposed among chosen ones,
/// or with the bodies undriven, is still called frozen.
#[test]
fn an_asleep_pack_is_still_by_choice_and_a_hungry_awake_one_is_frozen() {
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let dir = scratch("chosen-still");
    let (cfg, _) = stage(&dir, &[]);
    std::fs::remove_dir_all(&dir).ok();
    let samples = 100u64;
    let bodies = founder_bodies(sim.fauna());
    let window = |sim: &Sim, held: u64, excused: u64| {
        let mut w = Window::open(sim);
        w.held.clear();
        for f in Founder::ALL {
            let s = &mut w.states[f.index()];
            s.clear();
            s.insert("Asleep".into(), 59);
            s.insert("Resting".into(), 41);
            w.awake[f.index()] = true;
            w.resting_hungry[f.index()] = 41;
        }
        for &(id, f) in &bodies {
            w.held.insert(id, (f, samples, held, excused));
        }
        w
    };
    let ok = window(&sim, 0, samples).verdict(&sim, &cfg).expect("an all-asleep pack passes");
    assert!(ok.contains("still by choice"), "{ok}");
    let why = window(&sim, samples, 0).verdict(&sim, &cfg).expect_err("awake, hungry and unmoving fails");
    assert!(why.contains("frozen"), "{why}");
    let (id, f) = bodies[0];
    let mut one = window(&sim, 0, samples);
    one.held.insert(id, (f, samples, samples, 0));
    let why = one.verdict(&sim, &cfg).expect_err("an exposed body among sleepers still counts");
    assert!(why.contains(&format!("{} frozen", f.name())), "{why}");
    for &(id, _) in &bodies {
        sim.fauna_mut().take_controller(id);
    }
    let why = window(&sim, 0, samples).verdict(&sim, &cfg).expect_err("undriven sleepers fail");
    assert!(why.contains("frozen"), "{why}");
}

/// A founder body copied out of `fauna` and made hungry (eating latch on), awake, resting
/// and still for a minute, on the ground, outside any pack: [`super::hungry_held`] with no
/// reason, until a test gives it one.
fn hungry_rester(fauna: &Fauna, id: u64) -> cubarium_voxel_fauna::Animal {
    let mut a = *fauna.view().animal(id).expect("alive");
    a.state = cubarium_voxel_fauna::State::Resting;
    a.rest = None;
    a.hunkered = false;
    a.attached = None;
    a.mobility.mode = cubarium_voxel_fauna::MobilityMode::Ground;
    a.mobility.retract_ticks = 0;
    a.eating = true;
    a.emergency = false;
    a.still_ticks = 60 * u64::from(cubarium_voxel_fauna::TICK_HZ);
    a
}

/// **BW-STUCK: a window opened right after a load counts only ticked samples.** A save's
/// bodies come back with no steer source (`Fauna::steer` is not saved), so at the load
/// instant a still hungry body has no chosen reason it will have once it ticks. Opening
/// the window samples no body; the first tick's watch does. A body hungry but excused
/// (perched) at every ticked sample is never counted hungry-held, is still by choice, and
/// adds nothing to its lineage's hungry resting.
#[test]
fn a_window_opened_after_a_load_counts_only_ticked_samples() {
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let dir = scratch("open-sample");
    saved::save(&dir, &world, &flora, &fauna, 3).expect("saves");
    let s = saved::load(&dir, &[]).expect("loads");
    std::fs::remove_dir_all(&dir).ok();
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::with_threads(1));
    let bodies = founder_bodies(sim.fauna());
    assert!(bodies.iter().all(|&(id, _)| sim.fauna().steer_of(id).is_none()), "fixture: a load restores no steer");
    let mut w = Window::open(&sim);
    assert!(w.held.is_empty(), "opening samples no body");
    assert!(w.states.iter().all(|s| s.is_empty()), "opening counts no state");
    assert!(w.resting_hungry.iter().all(|&n| n == 0), "opening counts no hungry rest");
    sim.step();
    w.watch(&sim);
    assert!(bodies.iter().all(|(id, _)| w.held.get(id).is_some_and(|h| h.1 == 1)), "the first ticked watch samples every body once");

    let (id, f) = bodies[0];
    let mut a = hungry_rester(sim.fauna(), id);
    a.mobility.mode = cubarium_voxel_fauna::MobilityMode::Perched;
    let reason = cubarium_voxel_fauna::still_reason_of(sim.fauna().config(), &a, None, false, false);
    assert!(reason.is_some(), "fixture: perched is an excuse");
    let mut w = Window::open(&sim);
    for _ in 0..30 {
        w.sample(f, &a, reason);
    }
    assert_eq!(w.held.get(&id).copied(), Some((f, 30, 0, 30)), "excused at every sample: never hungry-held");
    assert_eq!(w.resting_hungry[f.index()], 0, "an excused hungry rest is not counted hungry");
    assert!(w.chosen_still(f, sim.fauna()) >= 1, "still by choice");
}

/// **BW-STUCK: a lineage grounded by rain and perched is idle by choice.** Every bellwing
/// perched with its eating latch on and its rain latch set, resting at every sample, the
/// other lineages resting fed: the bellwings pass as idle, not as hungry resters.
#[test]
fn a_rain_grounded_perched_lineage_is_idle_by_choice() {
    let mut counts = [1usize; Founder::COUNT];
    counts[Founder::Bellwing.index()] = 3;
    let (world, flora, fauna, _) = seeded(64, Some(counts), 0.0);
    let sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let dir = scratch("rain-perched");
    let (cfg, _) = stage(&dir, &[]);
    std::fs::remove_dir_all(&dir).ok();
    let bodies = founder_bodies(sim.fauna());
    assert!(bodies.iter().any(|&(_, f)| f == Founder::Bellwing), "fixture: bellwings");
    let mut w = Window::open(&sim);
    for f in Founder::ALL {
        w.awake[f.index()] = true;
    }
    for _ in 0..20 {
        for &(id, f) in &bodies {
            let mut a = hungry_rester(sim.fauna(), id);
            if f == Founder::Bellwing {
                a.mobility.mode = cubarium_voxel_fauna::MobilityMode::Perched;
                a.mobility.rain_grounded = true;
            } else {
                a.eating = false;
            }
            let reason = cubarium_voxel_fauna::still_reason_of(sim.fauna().config(), &a, None, false, false);
            w.sample(f, &a, reason);
        }
    }
    let ok = w.verdict(&sim, &cfg).expect("a rain-grounded perched lineage passes");
    assert!(ok.contains("bellwing idle"), "{ok}");
}

/// **BW-STUCK: a pack-held hungry body still counts as a hungry rest.** The hold that
/// keeps a Veilhound resting while it starves (pack steer, emergency latch on) is no
/// excuse (`still_reason` gives none), so each of its resting samples counts against its
/// lineage's fed rest, and it is hungry-held.
#[test]
fn a_pack_held_hungry_body_still_counts_in_fed_rest() {
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let (id, _) = founder_bodies(sim.fauna())[0];
    let f = Founder::Chorister;
    let mut a = hungry_rester(sim.fauna(), id);
    a.emergency = true;
    // BONDS stage 1: the pack-held body is a Veilhound's (no stored pack to hand another's).
    a.founder = Some(f);
    let reason = cubarium_voxel_fauna::still_reason_of(sim.fauna().config(), &a, Some(cubarium_voxel_fauna::Steer::Pack), false, false);
    assert_eq!(reason, None, "fixture: a starving pack-held body has no excuse");
    let mut w = Window::open(&sim);
    for _ in 0..12 {
        w.sample(f, &a, reason);
    }
    assert_eq!(w.resting_hungry[f.index()], 12, "every pack-held hungry rest counts");
    assert_eq!(w.held.get(&id).map(|h| h.2), Some(12), "and it is hungry-held");
}

/// **STILL-REST-2: a Veilhound lying up wounded is still by choice; a starving one that is not
/// lying up is frozen.** The same starving pack-held body (pack steer, emergency latch on),
/// resting at every 1 Hz reading of the window: read as lying up by HOUND-WOUND's rule
/// ([`cubarium_voxel_fauna::Fauna::lying_up`]) it is excused at every reading and not frozen;
/// read as not lying up it is hungry-held at every reading: frozen.
#[test]
fn a_hound_lying_up_is_excused_and_a_starving_one_not_lying_up_is_frozen() {
    use cubarium_voxel_fauna::Steer;
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let (id, _) = founder_bodies(sim.fauna())[0];
    let f = Founder::Chorister;
    let mut a = hungry_rester(sim.fauna(), id);
    a.emergency = true;
    // BONDS stage 1: a hound is a grown body of the pack lineage (there is no stored pack to
    // hand a body of another lineage, as this fixture did), so the read body is a Veilhound's.
    a.founder = Some(f);
    let stage = StageConfig { frozen_samples_min: 2, ..Default::default() };

    let mut w = Window::open(&sim);
    for _ in 0..30 {
        w.read(sim.fauna().config(), f, &a, Some(Steer::Pack), false, true);
    }
    assert_eq!(w.held.get(&id).copied(), Some((f, 30, 0, 30)), "lying up: excused at every reading");
    assert_eq!(w.frozen_bodies(f, &stage), 0, "not frozen");
    assert_eq!(w.resting_hungry[f.index()], 0, "and no hungry rest");

    let mut w = Window::open(&sim);
    for _ in 0..30 {
        w.read(sim.fauna().config(), f, &a, Some(Steer::Pack), false, false);
    }
    assert_eq!(w.held.get(&id).copied(), Some((f, 30, 30, 0)), "not lying up: hungry-held at every reading");
    assert_eq!(w.frozen_bodies(f, &stage), 1, "starving and held still all window: frozen");
}

/// **VEILHOUND-IDLE: a pack digesting at dusk is idle; held still with the eating latch on, it
/// is frozen.** The continuation run's failed window, rebuilt by hand: six pack bodies on
/// their pack's steer read once a second for three minutes, four asleep and two awake and
/// resting, unmoved and unbitten, with the emergency latch on. With the two's eating latch
/// off (stomachs past their appetite line: digesting) the lineage is idle by choice and the
/// check passes. With it on (stomachs down to the appetite line, and still no bite, no step)
/// the two are hungry and held still at every reading: the lineage is frozen and fails.
#[test]
fn a_pack_digesting_at_dusk_is_idle_and_one_held_hungry_is_frozen() {
    use cubarium_voxel_fauna::{State, Steer};
    let (sim, cfg, _) = verdict_fixture("vh-idle", 6);
    let bodies = founder_bodies(sim.fauna());
    let f = bodies[0].1;
    assert!(bodies.iter().all(|b| b.1 == f) && bodies.len() == 6, "fixture: one lineage of six");
    let window = |eating: bool| {
        let mut w = Window::open(&sim);
        w.awake[f.index()] = true;
        for _ in 0..180 {
            for (k, &(id, g)) in bodies.iter().enumerate() {
                let mut a = hungry_rester(sim.fauna(), id);
                if k < 4 {
                    a.state = State::Asleep;
                } else {
                    a.emergency = true;
                    a.eating = eating;
                }
                w.read(sim.fauna().config(), g, &a, Some(Steer::Pack), false, false);
            }
        }
        w
    };
    let digesting = window(false);
    assert_eq!(digesting.frozen_bodies(f, &cfg), 0, "digesting is not held");
    let ok = digesting.verdict(&sim, &cfg).expect("a pack asleep and digesting passes");
    assert!(ok.contains(&format!("{} idle", f.name())), "{ok}");
    let hungry = window(true);
    assert_eq!(hungry.frozen_bodies(f, &cfg), 2, "the two held hungry are frozen");
    let why = hungry.verdict(&sim, &cfg).expect_err("held still with the eating latch on fails");
    assert!(why.contains(&format!("{} frozen", f.name())), "{why}");
    std::fs::remove_dir_all(&cfg.dir).ok();
}

/// **HELD-STILL: a body that bit between its samples is feeding, not held.** `Cropping` is
/// the state of a bite's tick only, so a 1 Hz sample can miss every bite of a body cropping
/// at each controller period. A hungry rester that bit before each of its samples is never
/// hungry-held and adds nothing to its lineage's hungry rest; one sample with no bite since
/// counts as before. The watch notes a body cropping on a tick that takes no sample.
#[test]
fn a_body_that_bit_between_samples_is_not_held() {
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let (id, f) = founder_bodies(sim.fauna())[0];
    let a = hungry_rester(sim.fauna(), id);
    let reason = cubarium_voxel_fauna::still_reason_of(sim.fauna().config(), &a, Some(cubarium_voxel_fauna::Steer::Heuristic), false, false);
    assert_eq!(reason, None, "fixture: a hungry rester has no excuse");
    let mut w = Window::open(&sim);
    for _ in 0..12 {
        w.bit.insert(id);
        w.sample(f, &a, reason);
    }
    assert_eq!(w.held.get(&id).copied(), Some((f, 12, 0, 0)), "bit before every sample: never hungry-held");
    assert_eq!(w.resting_hungry[f.index()], 0, "a body that bit is not a hungry rest");
    w.sample(f, &a, reason);
    assert_eq!(w.held.get(&id).map(|h| h.2), Some(1), "no bite since the last sample: held");
    assert_eq!(w.resting_hungry[f.index()], 1, "and a hungry rest");
    // The watch: a tick past the sample instant, the body cropping.
    let mut w = Window::open(&sim);
    w.ticks = 1;
    sim.fauna_mut().body_mut(id).state = cubarium_voxel_fauna::State::Cropping;
    w.watch(&sim);
    assert!(w.bit.contains(&id), "a cropping tick between samples is noted");
    assert!(w.held.get(&id).is_none(), "that tick takes no sample");
}

/// **LJ-FROZEN: a body its controller has not yet read since a load is not sampled.** A
/// body's controller is consulted once every few ticks, on its own phase (`age_ticks` by its
/// lineage's cadence), so one tick after a load most bodies still have no steer source, and
/// an ambusher waiting with its lure lit reads as exposed (its excuse needs the patrol's
/// steer). Long-check branch s1: two lanternjaws in ambush the whole m100-103 window, each
/// read once unexcused at the first tick, failed the lineage as frozen. A body with no steer
/// yet and no excuse that needs none (asleep, riding, sated...) is left unsampled until its
/// controller has read it; by the next sample every body has been read.
#[test]
fn a_body_not_yet_read_after_a_load_is_not_sampled() {
    // Bodies on two controller phases: the founders, stepped two ticks, and one placed after.
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    sim.step();
    sim.step();
    let dir = scratch("unread");
    let (w0, fl0, fa0) = sim.layers();
    saved::save(&dir, w0, fl0, fa0, 3).expect("saves");
    let mut s = saved::load(&dir, &[]).expect("loads");
    std::fs::remove_dir_all(&dir).ok();
    let spots: Vec<(Founder, crate::Site)> = s.fauna.view().animals.iter().filter_map(|a| a.founder.map(|f| (f, a.site))).collect();
    let placed = spots.iter().any(|&(f, site)| {
        let spec = cubarium_voxel_fauna::BodySpec { fullness: Some(0.0), ..Default::default() };
        s.fauna.place_body(&s.world, &s.flora, f, cubarium_voxel_fauna::Spot::Face(site), spec).is_ok()
    });
    assert!(placed, "fixture: a body placed off the founders' phase");
    saved::restore(&mut s.fauna, &[]).expect("drivers");
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::with_threads(1));
    let bodies = founder_bodies(sim.fauna());
    let mut w = Window::open(&sim);
    sim.step();
    w.watch(&sim);
    let fauna = sim.fauna();
    let unread: Vec<u64> = bodies
        .iter()
        .map(|&(id, _)| id)
        .filter(|&id| {
            let a = fauna.view().animal(id).copied().expect("alive");
            fauna.steer_of(id).is_none() && cubarium_voxel_fauna::still_reason(fauna, &a).is_none()
        })
        .collect();
    assert!(!unread.is_empty(), "fixture: one tick after the load, some body is unread and unexcused");
    for id in &unread {
        assert!(!w.held.contains_key(id), "body {id}, not yet read by its controller, is not sampled");
    }
    for _ in 1..cubarium_voxel_fauna::TICK_HZ {
        sim.step();
        w.watch(&sim);
    }
    sim.step();
    w.watch(&sim);
    for (id, _) in &bodies {
        assert!(w.held.get(id).is_some_and(|h| h.1 >= 1), "body {id} is sampled once its controller has read it");
    }
}

/// **LJ-FROZEN: an ambusher read once before its first controller sample is still by
/// choice; the same body walking nowhere is not.** A hungry lanternjaw waiting on its patch
/// (hunt `Wait`): its reading with no steer yet is unknown, not exposed, and at every reading
/// after it waits on the patrol's steer, so it is still by choice. The same body held still
/// by its own heuristic (no patrol, no excuse) is hungry-held at every reading: frozen.
#[test]
fn an_ambusher_unread_at_the_load_is_still_by_choice_and_an_exposed_one_is_frozen() {
    use cubarium_voxel_fauna::{HuntMode, Steer};
    let (world, flora, fauna, _) = seeded(64, None, 0.0);
    let sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(1));
    let (id, _) = founder_bodies(sim.fauna())[0];
    let f = Founder::Lanternjaw;
    let mut a = hungry_rester(sim.fauna(), id);
    a.hunt.mode = HuntMode::Wait;
    assert_eq!(cubarium_voxel_fauna::still_reason_of(sim.fauna().config(), &a, None, false, false), None, "fixture: no steer, no ambush excuse");
    assert_eq!(cubarium_voxel_fauna::still_reason_of(sim.fauna().config(), &a, Some(Steer::Patrol), false, false), Some("ambush"), "fixture: on the patrol, in ambush");

    let mut w = Window::open(&sim);
    w.read(sim.fauna().config(), f, &a, None, false, false);
    for _ in 0..30 {
        w.read(sim.fauna().config(), f, &a, Some(Steer::Patrol), false, false);
    }
    assert_eq!(w.held.get(&id).copied(), Some((f, 30, 0, 30)), "the unread reading is not counted; every other is excused");
    assert!(w.chosen_still(f, sim.fauna()) >= 1, "still by choice");
    assert_eq!(w.frozen_bodies(f, &StageConfig { frozen_samples_min: 2, ..Default::default() }), 0, "not frozen");

    let mut w = Window::open(&sim);
    w.read(sim.fauna().config(), f, &a, None, false, false);
    for _ in 0..30 {
        w.read(sim.fauna().config(), f, &a, Some(Steer::Heuristic), false, false);
    }
    assert_eq!(w.held.get(&id).copied(), Some((f, 30, 30, 0)), "exposed at every read sample");
    assert_eq!(w.chosen_still(f, sim.fauna()), 0, "not still by choice");
    assert_eq!(w.frozen_bodies(f, &StageConfig { frozen_samples_min: 2, ..Default::default() }), 1, "hungry and held still all window: frozen");
}

#[test]
fn rolling_verdict_records_extinction_between_movement_windows() {
    let (mut sim, cfg, args) = verdict_fixture("rolling-loss-between", 4);
    let mut runner = Runner::start(cfg.clone(), &args, &mut sim, 0, 5).unwrap();
    moving(runner.window.as_mut().unwrap(), &cfg);
    assert_eq!(runner.minute(&sim, 1), None);
    moving(runner.window.as_mut().unwrap(), &cfg);
    assert_eq!(runner.minute(&sim, 2), None);
    assert!(runner.window.is_none());
    for (id, _) in founder_bodies(sim.fauna()) { sim.fauna_mut().remove_body(id).unwrap(); }
    assert_eq!(runner.minute(&sim, 3), None);
    assert_eq!(runner.minute(&sim, 5), Some(Ended::Done));
    let summary: serde_json::Value = serde_json::from_slice(&std::fs::read(cfg.dir.join("summary.json")).unwrap()).unwrap();
    assert_eq!(summary["invalid"], false);
    assert_eq!(summary["biological_loss"], true);
    assert!(std::fs::read_to_string(cfg.dir.join("notes")).unwrap().contains("biological_loss"));
    std::fs::remove_dir_all(cfg.dir).unwrap();
}

#[path = "held_still_contract_tests.rs"]
mod held_still_contract_tests;
