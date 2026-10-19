//! **The probe's schedule and output** (CHOICE-PROBE): every start's trunk and every fork's
//! branches over a pool of threads, one JSON line per fork as its last branch finishes.
//!
//! - A **trunk** opens a start on one thread with the baseline ([`open_start`], the
//!   lineage's stores set if [`ProbeKnobs::fullness`] says so), warms up
//!   ([`ProbeKnobs::warmup_s`]), then repeatedly runs [`ProbeKnobs::spacing_s`], picks a focal
//!   body ([`pick_focal_held`], among bodies holding a [`ProbeKnobs::held_only`] intent when
//!   it names any), captures the world and steps on until the focal body's next
//!   decision, which it logs (the arms are the intents valid there). A body that does not
//!   decide within [`ProbeKnobs::peek_ticks`] (asleep) drops the fork; the trunk picks again
//!   a second later.
//! - A **branch** ([`super::run_branch`]) opens the fork's capture. Workers take branches
//!   before trunks, so only about a pool's worth of captures is ever held (a wide world's
//!   capture is ~150 MB).
//! - Output, under `out`: `forks.jsonl` (one line per fork: the start, the focal body, its
//!   situation, the trunk's view of the decision, every branch's reading, and where each
//!   branch first parts from the baseline), `status` (progress), and once every fork is
//!   written, `summary.json` and the `DONE` marker.

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::Sim;
use serde::Serialize;

use super::{Arm, BranchResult, ForkDecision, ForkSubject, ProbeKnobs, ProbeLineage, mix, run_branch, subject_of};
use crate::es::voxel::kin::matched::SimStart;
use crate::es::voxel::pg::judge::{drives, life_stage};

/// A settled start: a save directory.
#[derive(Clone, Debug)]
pub struct StartDir {
    pub index: usize,
    pub dir: PathBuf,
}

/// The focal body's situation at a fork (bookkeeping for the read, never behaviour).
#[derive(Clone, Debug, Serialize)]
pub struct Situation {
    /// The intent it held (the fauna's record) and its name.
    pub held: usize,
    pub held_name: String,
    /// Its life stage, drives and energy (body references).
    pub stage: crate::es::voxel::pg::judge::LifeStage,
    pub hunger: f64,
    pub wound: f64,
    pub sleep: f64,
    pub energy: f64,
    pub age_s: f64,
    /// The subject it held ([`subject_of`]).
    pub subject: Option<ForkSubject>,
}

/// One fork waiting for its branches.
struct Fork {
    id: usize,
    start: usize,
    k: usize,
    world_tick: u64,
    focal: u64,
    capture: SimStart,
    situation: Situation,
    trunk: ForkDecision,
    /// The subject the focal body held right after the trunk's decision.
    trunk_subject: Option<ForkSubject>,
    /// The horizons its branches read, ticks.
    horizons: Vec<u64>,
    /// The world's hold and margin for the lineage (its own brain table).
    hold_s: f64,
    switch_margin: f64,
    arms: Vec<Arm>,
    results: Mutex<Vec<Option<Result<BranchResult, String>>>>,
}

/// One start's trunk between forks.
struct Trunk {
    start: usize,
    dir: PathBuf,
    sim: Option<Sim>,
    forks: usize,
    /// Forks so far by the focal body's held intent (the situation spread).
    by_intent: BTreeMap<usize, usize>,
}

enum Job {
    Trunk(Box<Trunk>),
    Branch(Arc<Fork>, usize),
}

/// The focal body for a fork: among the lineage's bodies sampling now (sampled within one
/// controller period: a sleeping body is not deciding), the one whose held intent this trunk
/// has forked least, ties broken by a hash of `seed` and the id; `exclude` (bodies that just
/// failed to decide) left out. Any held intent ([`pick_focal_held`] with none named).
pub fn pick_focal(sim: &Sim, founder: Founder, by_intent: &BTreeMap<usize, usize>, seed: u64, exclude: &[u64]) -> Option<u64> {
    pick_focal_held(sim, founder, by_intent, seed, exclude, &[])
}

/// [`pick_focal`] among only the bodies whose held intent is in `held_only` (intent indices,
/// [`ProbeKnobs::held_only`]; empty: any): `None` when no sampling body of the lineage holds
/// one.
pub fn pick_focal_held(
    sim: &Sim,
    founder: Founder,
    by_intent: &BTreeMap<usize, usize>,
    seed: u64,
    exclude: &[u64],
    held_only: &[usize],
) -> Option<u64> {
    let now = sim.fauna().tick();
    let cadence = founder.manifest().cadence_ticks();
    sim.fauna()
        .view()
        .animals
        .iter()
        .filter(|a| a.founder == Some(founder) && !exclude.contains(&a.id))
        .filter(|a| held_only.is_empty() || held_only.contains(&usize::from(a.intent.held)))
        .filter(|a| a.intent.sample_tick > 0 && a.intent.sample_tick + cadence >= now)
        .min_by_key(|a| (by_intent.get(&usize::from(a.intent.held)).copied().unwrap_or(0), mix(seed ^ a.id)))
        .map(|a| a.id)
}

fn situation(sim: &Sim, founder: Founder, id: u64) -> Option<Situation> {
    let a = sim.fauna().view().animal(id)?;
    let p = sim.fauna().config().founder(founder);
    let menu = cubarium_voxel_fauna::intent::menu_of(founder);
    let d = drives(a, p, sim.fauna().tick());
    let held = usize::from(a.intent.held);
    Some(Situation {
        held,
        held_name: menu.named.get(held).map_or("?", |c| c.name).to_string(),
        stage: life_stage(a, p),
        hunger: d[0],
        wound: d[1],
        sleep: d[2],
        energy: crate::es::voxel::live::window::body_energy(a) / founder.manifest().body_reference,
        age_s: a.age_ticks as f64 * cubarium_voxel::DT,
        subject: subject_of(sim, id),
    })
}

fn steps(sim: &mut Sim, seconds: f64) {
    for _ in 0..(seconds * f64::from(cubarium_voxel_fauna::TICK_HZ)).round() as u64 {
        sim.step();
    }
}

/// **Open start `index`** for a trunk: on one thread, the clone's mass checked, the baseline
/// installed and, with [`ProbeKnobs::fullness`], the probed lineage's stores set (printing
/// one line; every other lineage keeps the save's).
pub fn open_start(start: &SimStart, index: usize, lineage: &ProbeLineage, knobs: &ProbeKnobs) -> Result<Sim, String> {
    let mut sim = start.open(1, knobs.water_every)?;
    // The clone's senses were read at its manifest's mass: a save at another mass would
    // feed it mis-scaled Self channels (the x30 clones on GUT-MASS saves, 2026-10-15).
    crate::es::voxel::live::search::check_lineage_mass(lineage.founder, sim.fauna().config().founder(lineage.founder).mass_scale)?;
    lineage.install(&mut sim);
    if let Some(f) = knobs.fullness {
        let n = crate::es::voxel::two_layer::check::set_lineage_fullness(&mut sim, lineage.founder, f);
        eprintln!("# start {index}: {} stores set to {f} ({n} bodies)", lineage.founder.name());
    }
    Ok(sim)
}

/// Run the trunk to its next fork: `None` when it has made every fork (or its lineage died).
fn advance(
    t: &mut Trunk,
    lineage: &ProbeLineage,
    knobs: &ProbeKnobs,
    held_only: &[usize],
    next_id: &Mutex<usize>,
) -> Result<Option<Fork>, String> {
    if t.forks >= knobs.forks {
        return Ok(None);
    }
    let first = t.sim.is_none();
    if first {
        let start = SimStart::read(&t.dir, &[lineage.founder])?;
        t.sim = Some(open_start(&start, t.start, lineage, knobs)?);
    }
    let sim = t.sim.as_mut().expect("opened");
    steps(sim, if first { knobs.warmup_s } else { knobs.spacing_s });
    let mut exclude = Vec::new();
    // At most a minute of retries (a lineage all asleep waits that long), then the fork is
    // skipped and the trunk moves on.
    for attempt in 0..60 {
        if attempt > 0 {
            steps(sim, 1.0);
        }
        let seed = knobs.seed ^ mix(t.start as u64) ^ mix((t.forks as u64) << 20 | attempt);
        let Some(focal) = pick_focal_held(sim, lineage.founder, &t.by_intent, seed, &exclude, held_only) else {
            exclude.clear();
            continue;
        };
        let situation = situation(sim, lineage.founder, focal).expect("a living body");
        let world_tick = sim.fauna().tick();
        let capture = SimStart::capture(sim, &[lineage.founder]);
        let log = lineage.put_probe(sim, focal, Arm::Baseline, knobs, 0).expect("a living body");
        let mut decided = None;
        for _ in 0..knobs.peek_ticks {
            sim.step();
            if let Some(d) = log.lock().expect("probe log").decision.clone() {
                decided = Some(d);
                break;
            }
        }
        let Some(trunk) = decided else {
            exclude.push(focal);
            continue;
        };
        let trunk_subject = subject_of(sim, focal);
        *t.by_intent.entry(situation.held).or_default() += 1;
        let id = {
            let mut n = next_id.lock().expect("fork ids");
            *n += 1;
            *n - 1
        };
        let arms = knobs.arms(id, &trunk.valid);
        let k = t.forks;
        t.forks += 1;
        let brain = sim.fauna().config().founder(lineage.founder).brain;
        return Ok(Some(Fork {
            horizons: knobs.horizons_for(id),
            hold_s: brain.hold_s,
            switch_margin: brain.switch_margin,
            id,
            start: t.start,
            k,
            world_tick,
            focal,
            capture,
            situation,
            results: Mutex::new(vec![None; arms.len()]),
            arms,
            trunk,
            trunk_subject,
        }));
    }
    t.forks += 1;
    eprintln!("# start {}: no body (holding a `held_only` intent, if named) decided for a minute; fork {} skipped", t.start, t.forks - 1);
    advance(t, lineage, knobs, held_only, next_id)
}

#[derive(Serialize)]
struct BranchLine<'a> {
    #[serde(flatten)]
    result: &'a BranchResult,
    /// Seconds after the fork at which the focal body's pose first differs from the
    /// baseline's (`None`: never within the branch).
    parted_s: Option<u64>,
    /// The largest gap between this branch's decision probabilities and the trunk's (the
    /// reproduction of the fork's own decision across the capture: 0 when the save is
    /// lossless).
    trunk_probs_gap: Option<f64>,
}

#[derive(Serialize)]
struct ForkLine<'a> {
    lineage: &'static str,
    start: usize,
    start_dir: &'a str,
    fork: usize,
    k: usize,
    world_tick: u64,
    focal: u64,
    menu: Vec<&'static str>,
    horizons_s: Vec<f64>,
    situation: &'a Situation,
    trunk: &'a ForkDecision,
    trunk_subject: &'a Option<ForkSubject>,
    hold_s: f64,
    switch_margin: f64,
    /// HUNT-HOLD: the forced arms' lock ([`ProbeKnobs::force_hold_s`]; 0: one decision).
    force_hold_s: f64,
    branches: Vec<BranchLine<'a>>,
    errors: Vec<String>,
}

/// What [`run`] did.
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub lineage: &'static str,
    pub starts: usize,
    pub forks: usize,
    pub branches: usize,
    pub errors: usize,
    pub wall_s: f64,
    pub knobs: ProbeKnobs,
}

struct Shared {
    queue: Mutex<(VecDeque<Job>, VecDeque<Job>, usize)>,
    cv: Condvar,
}

/// **Run the probe** for `lineage` over `starts` on `threads` threads, writing under `out`.
pub fn run(lineage: &ProbeLineage, starts: &[StartDir], knobs: &ProbeKnobs, threads: usize, out: &Path) -> Result<Summary, String> {
    let held_only = knobs.resolve(lineage.founder)?;
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let t0 = std::time::Instant::now();
    let lines = Mutex::new(
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(out.join("forks.jsonl"))
            .map_err(|e| format!("forks.jsonl: {e}"))?,
    );
    let counts = Mutex::new((0usize, 0usize, 0usize));
    let next_id = Mutex::new(0usize);
    let menu: Vec<&'static str> = cubarium_voxel_fauna::intent::menu_of(lineage.founder).named.iter().map(|c| c.name).collect();
    // (branches, trunks, jobs in flight)
    let shared = Shared {
        queue: Mutex::new((
            VecDeque::new(),
            starts
                .iter()
                .map(|s| {
                    Job::Trunk(Box::new(Trunk { start: s.index, dir: s.dir.clone(), sim: None, forks: 0, by_intent: BTreeMap::new() }))
                })
                .collect(),
            0,
        )),
        cv: Condvar::new(),
    };
    let dir_of: BTreeMap<usize, String> = starts.iter().map(|s| (s.index, s.dir.display().to_string())).collect();
    let status = |done: usize, branches: usize| {
        let _ = std::fs::write(
            out.join("status"),
            format!("forks {done} branches {branches} wall {:.0}s\n", t0.elapsed().as_secs_f64()),
        );
    };
    let finish_fork = |fork: &Fork| {
        let results = fork.results.lock().expect("results");
        let baseline_trace = results.first().and_then(|r| r.as_ref()).and_then(|r| r.as_ref().ok()).map(|r| r.trace.clone());
        let mut errors = Vec::new();
        let mut branches = Vec::new();
        for r in results.iter() {
            match r {
                Some(Ok(b)) => branches.push(BranchLine {
                    result: b,
                    parted_s: baseline_trace.as_ref().and_then(|base| {
                        base.iter().zip(&b.trace).position(|(x, y)| x != y).map(|i| i as u64 + 1)
                    }),
                    trunk_probs_gap: b.decision.as_ref().map(|d| {
                        d.probs.iter().zip(&fork.trunk.probs).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max)
                    }),
                }),
                Some(Err(e)) => errors.push(e.clone()),
                None => errors.push("branch never ran".into()),
            }
        }
        let p = lineage.founder;
        let line = ForkLine {
            lineage: p.name(),
            start: fork.start,
            start_dir: dir_of.get(&fork.start).map_or("", |s| s.as_str()),
            fork: fork.id,
            k: fork.k,
            world_tick: fork.world_tick,
            focal: fork.focal,
            menu: menu.clone(),
            horizons_s: fork.horizons.iter().map(|&t| t as f64 / f64::from(cubarium_voxel_fauna::TICK_HZ)).collect(),
            situation: &fork.situation,
            trunk: &fork.trunk,
            trunk_subject: &fork.trunk_subject,
            hold_s: fork.hold_s,
            switch_margin: fork.switch_margin,
            force_hold_s: knobs.force_hold_s,
            branches,
            errors,
        };
        let text = serde_json::to_string(&line).expect("a fork line");
        let mut f = lines.lock().expect("forks.jsonl");
        let _ = writeln!(f, "{text}");
        let _ = f.flush();
        let mut c = counts.lock().expect("counts");
        c.0 += 1;
        c.1 += line.branches.len();
        c.2 += line.errors.len();
        status(c.0, c.1);
    };
    let worker = || loop {
        let job = {
            let mut q = shared.queue.lock().expect("queue");
            loop {
                if let Some(j) = q.0.pop_front() {
                    q.2 += 1;
                    break Some(j);
                }
                if let Some(j) = q.1.pop_front() {
                    q.2 += 1;
                    break Some(j);
                }
                if q.2 == 0 {
                    break None;
                }
                q = shared.cv.wait(q).expect("queue");
            }
        };
        let Some(job) = job else {
            shared.cv.notify_all();
            return;
        };
        match job {
            Job::Trunk(mut t) => {
                let fork = advance(&mut t, lineage, knobs, &held_only, &next_id);
                let mut q = shared.queue.lock().expect("queue");
                match fork {
                    Ok(Some(fork)) => {
                        let fork = Arc::new(fork);
                        for i in 0..fork.arms.len() {
                            q.0.push_back(Job::Branch(Arc::clone(&fork), i));
                        }
                        q.1.push_back(Job::Trunk(t));
                    }
                    Ok(None) => {}
                    Err(e) => eprintln!("# start {}: {e}", t.start),
                }
                q.2 -= 1;
                shared.cv.notify_all();
            }
            Job::Branch(fork, i) => {
                let arm = fork.arms[i];
                let seed = mix(knobs.seed ^ mix(fork.id as u64) ^ (i as u64));
                let r = run_branch(&fork.capture, lineage, fork.focal, arm, knobs, &fork.horizons, seed);
                let last = {
                    let mut res = fork.results.lock().expect("results");
                    res[i] = Some(r);
                    res.iter().all(|x| x.is_some())
                };
                if last {
                    finish_fork(&fork);
                }
                let mut q = shared.queue.lock().expect("queue");
                q.2 -= 1;
                shared.cv.notify_all();
            }
        }
    };
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(worker);
        }
    });
    let c = *counts.lock().expect("counts");
    let summary = Summary {
        lineage: lineage.founder.name(),
        starts: starts.len(),
        forks: c.0,
        branches: c.1,
        errors: c.2,
        wall_s: t0.elapsed().as_secs_f64(),
        knobs: knobs.clone(),
    };
    std::fs::write(out.join("summary.json"), serde_json::to_string_pretty(&summary).expect("summary"))
        .map_err(|e| format!("summary.json: {e}"))?;
    std::fs::write(out.join("DONE"), "done\n").map_err(|e| format!("DONE: {e}"))?;
    Ok(summary)
}
