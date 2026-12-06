//! **CHOICE-PROBE: does one intent choice change the outcome, and by how much?**
//! (`design/handoffs/choice-probe-2026-10-15.md`). A measurement, not a training mode:
//! nothing here changes behaviour, senses, defaults or scores.
//!
//! A lineage's settled starts run on its **baseline** (the lineage's clone on every body of
//! the lineage, every other lineage as its save drives it). Along each start's **trunk**, at
//! spaced fork points, one body of the lineage is picked ([`pick_focal`]) and the world is
//! **forked**: captured as bytes ([`SimStart`]), so every branch of the fork opens from the
//! same state and the same random stream (the sim's draws are keyed hashes of ids, ticks and
//! the saved state; nothing else is random), on one thread with the chained schedule. The
//! branches ([`Arm`]):
//!
//! - **baseline**: the clone as it is;
//! - **forced `k`**, one per intent valid at the focal body's fork decision: its next
//!   decision takes intent `k` as a fresh hold ([`TwoLayerBrain::force_next`]); from the next
//!   decision on it holds and switches by its own rule (HUNT-HOLD: after
//!   [`ProbeKnobs::force_hold_s`] of hold, or a release, [`TwoLayerBrain::force_next_held`]),
//!   and every other body runs the baseline;
//! - **perturbed `j`** (the noise floor): the baseline's own decision, then the focal body's
//!   GRU state nudged by a Gaussian of sd [`ProbeKnobs::perturb_sigma`] per unit right after
//!   it. The sim has no free random stream to reseed (its draws are keyed), so the smallest
//!   perturbation it allows without touching the sim is one in the focal body's own memory:
//!   the choice is the same, the future differs by how chaotic the world is;
//! - **repeat** (every [`ProbeKnobs::repeat_every`]-th fork): the baseline again, the
//!   reproduction check (expected identical; the spread is reported, not required).
//!
//! Each branch is read exactly as the trainer reads a window ([`Recorder::observe`], the
//! trainer's [`teacher_terms`] over its roster and kin knobs): the focal body's **judge**
//! (`own`, `kin`, `life`, `kin_life`), its **teacher** (the judge plus the drives in
//! potential form) and its own energy change (`own`) from the fork to each horizon
//! ([`ProbeKnobs::horizons_s`]), plus the lineage's summed judge. [`run`] schedules trunks and
//! branches over threads and writes one JSON line per fork; `scripts/studies/
//! choice_probe_read.py` reads them.

pub mod run;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex};

use cubarium_voxel_fauna::{BrainMemory, Controller, Decision, DecisionInput, Founder, Response};
use cubarium_voxel_sim::Sim;
use serde::Serialize;

use crate::es::voxel::EpisodeDriver;
use crate::es::voxel::kin::matched::SimStart;
use crate::es::voxel::kin::{KinRecord, LineageKin, Roster};
use crate::es::voxel::pg::reward::{JUDGE_TERMS, PgWorld, RewardTerm, teacher_terms};
use crate::es::voxel::pg::Recorder;
use crate::es::voxel::two_layer::{HoldChange, IntentArbitration, TwoLayerBrain, TwoLayerNet};

/// The probe's knobs: measurement arguments, nothing in a world or a save.
#[derive(Clone, Debug, Serialize)]
pub struct ProbeKnobs {
    /// Horizons at which a branch is read, simulated seconds after the fork; the longest a
    /// fork reads is its branches' length.
    pub horizons_s: Vec<f64>,
    /// Every this many forks (by fork number; 0: every fork) reads every horizon; the others
    /// read only the horizons up to [`ProbeKnobs::short_s`]. A wide world runs near real time
    /// on one thread, so its long horizon is affordable on a subset only.
    pub long_every: usize,
    /// The longest horizon a short fork reads, simulated seconds.
    pub short_s: f64,
    /// Simulated seconds each start runs on the baseline before its first fork, so brains
    /// put on a save without memory settle their GRU state.
    pub warmup_s: f64,
    /// Simulated seconds of trunk between two forks of one start.
    pub spacing_s: f64,
    /// Forks per start (count).
    pub forks: usize,
    /// One perturbed baseline branch per entry, the noise floor: the standard deviation of
    /// the Gaussian added to each GRU hidden unit of the focal body right after its fork
    /// decision (hidden units are in `(−1, 1)`).
    pub perturb_sigmas: Vec<f64>,
    /// A repeat of the baseline every this many forks (count; 0: never), the reproduction
    /// check.
    pub repeat_every: usize,
    /// Ticks a trunk waits for the focal body's next decision after a capture before it
    /// drops that fork and picks again one second later (a sleeping body does not sample).
    pub peek_ticks: u64,
    /// The water step every this many ticks (the experiment default unless set).
    pub water_every: u32,
    /// Seeds the focal tie-break and the perturbations.
    pub seed: u64,
    /// HUNT-PROBE: the focal body is picked only among the lineage's bodies whose currently
    /// held intent is one of these (intent names of the lineage's menu,
    /// [`cubarium_voxel_fauna::intent::menu_of`]); none qualifying, the trunk steps on and
    /// picks again as when no body decided. Empty: any held intent (CHOICE-PROBE's picking).
    /// An unknown name refuses the run ([`ProbeKnobs::resolve`]).
    pub held_only: Vec<String>,
    /// HUNT-PROBE: right after each start opens, every body of the probed lineage is set to
    /// this fraction of its store capacity, reserve and stomach
    /// ([`crate::es::voxel::two_layer::check::set_lineage_fullness`]); every other lineage
    /// keeps the save's. `None`: the save's own stores. A fraction in `0..=1`.
    pub fullness: Option<f64>,
    /// HUNT-HOLD: simulated seconds a forced arm's brain keeps its forced intent (and subject)
    /// after its fork decision, whatever its proposal and margin say
    /// ([`TwoLayerBrain::force_next_held`]); the lock ends early when the brain's own rule would
    /// end the hold for another reason than preference (intent masked, subject gone or
    /// invalid, an early end told). 0: the forced intent lasts one decision (CHOICE-PROBE's
    /// forcing). Baseline, perturbed and repeat arms never lock. Finite and not negative.
    pub force_hold_s: f64,
}

impl Default for ProbeKnobs {
    fn default() -> Self {
        ProbeKnobs {
            horizons_s: vec![10.0, 30.0, 120.0, 300.0, 600.0],
            long_every: 0,
            short_s: 120.0,
            warmup_s: 60.0,
            spacing_s: 60.0,
            forks: 25,
            perturb_sigmas: vec![1e-2, 1e-2],
            repeat_every: 4,
            peek_ticks: 40,
            water_every: cubarium_voxel_sim::EXPERIMENT_WATER_EVERY,
            seed: 1,
            held_only: Vec::new(),
            fullness: None,
            force_hold_s: 0.0,
        }
    }
}

impl ProbeKnobs {
    /// Check the knobs against `founder`'s lineage before a run: [`ProbeKnobs::held_only`]
    /// as intent indices into its menu (empty: any). Refused, by name: the first name the
    /// menu does not have, a [`ProbeKnobs::fullness`] outside `0..=1`, or a negative or
    /// non-finite [`ProbeKnobs::force_hold_s`].
    pub fn resolve(&self, founder: Founder) -> Result<Vec<usize>, String> {
        if !(self.force_hold_s.is_finite() && self.force_hold_s >= 0.0) {
            return Err(format!("force_hold_s {} is not a finite count of seconds >= 0", self.force_hold_s));
        }
        if let Some(f) = self.fullness
            && !(0.0..=1.0).contains(&f)
        {
            return Err(format!("fullness {f} is not a fraction in 0..=1"));
        }
        let menu = cubarium_voxel_fauna::intent::menu_of(founder);
        self.held_only
            .iter()
            .map(|n| {
                menu.index(n).ok_or_else(|| {
                    let names: Vec<&str> = menu.named.iter().map(|c| c.name).collect();
                    format!("held_only: `{n}` is not an intent of {}'s menu ({})", founder.name(), names.join(", "))
                })
            })
            .collect()
    }

    /// The horizons fork number `k` reads, in ticks ([`ProbeKnobs::long_every`]).
    pub fn horizons_for(&self, k: usize) -> Vec<u64> {
        let all = self.horizon_ticks();
        if self.long_every == 0 || k % self.long_every == 0 {
            return all;
        }
        let cap = (self.short_s * f64::from(cubarium_voxel_fauna::TICK_HZ)).round() as u64;
        let short: Vec<u64> = all.iter().copied().filter(|&h| h <= cap).collect();
        if short.is_empty() { all[..1].to_vec() } else { short }
    }

    /// Every horizon in ticks, in order.
    pub fn horizon_ticks(&self) -> Vec<u64> {
        let mut h: Vec<u64> = self
            .horizons_s
            .iter()
            .map(|s| (s * f64::from(cubarium_voxel_fauna::TICK_HZ)).round().max(1.0) as u64)
            .collect();
        h.sort_unstable();
        h.dedup();
        h
    }

    /// The arms of fork number `k` (counted over the whole run) whose decision `valid`ates
    /// these intents: the baseline first, then each valid intent forced, the perturbed
    /// baselines and, every `repeat_every`-th fork, the repeat.
    pub fn arms(&self, k: usize, valid: &[bool]) -> Vec<Arm> {
        let mut arms = vec![Arm::Baseline];
        arms.extend(valid.iter().enumerate().filter(|v| *v.1).map(|(i, _)| Arm::Forced(i)));
        arms.extend((0..self.perturb_sigmas.len() as u32).map(Arm::Perturbed));
        if self.repeat_every > 0 && k % self.repeat_every == 0 {
            arms.push(Arm::Repeat);
        }
        arms
    }
}

/// One branch of a fork.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "arm", content = "k", rename_all = "snake_case")]
pub enum Arm {
    /// The clone as it is.
    Baseline,
    /// The baseline again (the reproduction check).
    Repeat,
    /// The baseline's decision, then the focal body's GRU state nudged by
    /// [`ProbeKnobs::perturb_sigmas`]`[j]`.
    Perturbed(u32),
    /// The focal body's next decision takes this intent (index into the named menu).
    Forced(usize),
}

/// The focal body's first decision after a fork, as its brain saw and settled it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForkDecision {
    /// Samples from the fork to this decision (0: the first sample).
    pub sample: u64,
    /// The intent held before it, and for how long, seconds.
    pub held_before: Option<usize>,
    pub hold_age_s: f64,
    /// Which named intents were valid.
    pub valid: Vec<bool>,
    /// The top's proposal probabilities at the arbitration temperature (`M'` long).
    pub probs: Vec<f64>,
    /// The proposal's most probable intent (the clone's own choice).
    pub argmax: usize,
    /// The intent held after the decision.
    pub held: usize,
    /// What changed the hold, if anything did.
    pub change: Option<HoldChange>,
}

/// A body's intent subject as the fork line reports it (HUNT-PROBE's readout of what the
/// focal body chose to act on): a body by id with its kind (`species` is its lineage's code
/// name, or its plain species; `None` once the body is gone), or a place by kind.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ForkSubject {
    /// `none`, `body` or `place`.
    pub kind: &'static str,
    pub id: Option<u64>,
    pub species: Option<&'static str>,
    pub place: Option<String>,
}

/// Body `id`'s held subject in the fauna's record now (`None`: the body is gone).
pub fn subject_of(sim: &Sim, id: u64) -> Option<ForkSubject> {
    let view = sim.fauna().view();
    let a = view.animal(id)?;
    Some(match a.intent.subject {
        cubarium_voxel_fauna::intent::Subject::None => ForkSubject { kind: "none", ..ForkSubject::default() },
        cubarium_voxel_fauna::intent::Subject::Body { id, .. } => ForkSubject {
            kind: "body",
            id: Some(id),
            species: view.animal(id).map(|b| b.founder.map_or(b.species.name(), |f| f.name())),
            place: None,
        },
        cubarium_voxel_fauna::intent::Subject::Place { kind, .. } => {
            ForkSubject { kind: "place", place: Some(format!("{kind:?}")), ..ForkSubject::default() }
        }
    })
}

/// What a [`ProbeBrain`] noted over its branch.
#[derive(Clone, Debug, Default)]
pub struct ProbeLog {
    /// Samples it answered.
    pub samples: u64,
    /// Its first decision after the fork.
    pub decision: Option<ForkDecision>,
    /// Samples after that decision until the held intent first changed (`None`: held to
    /// the branch's end, or never decided).
    pub held_samples: Option<u64>,
    /// HUNT-HOLD: seconds after that decision at which the forced intent's lock ended early
    /// (`None`: it ran to [`ProbeKnobs::force_hold_s`], or there was no lock).
    pub lock_released_s: Option<f64>,
}

/// splitmix64.
pub(crate) fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn unit(state: &mut u64) -> f64 {
    *state = mix(*state);
    ((*state >> 11) as f64 + 0.5) / (1u64 << 53) as f64
}

fn gaussian(state: &mut u64) -> f64 {
    let (u, v) = (unit(state), unit(state));
    (-2.0 * u.ln()).sqrt() * (std::f64::consts::TAU * v).cos()
}

/// **The focal body's brain in a branch**: the lineage's clone ([`TwoLayerBrain`]) with the
/// branch's arm applied at its first decision, and a log. Everything else is the brain's own:
/// the fauna hands it the saved memory before its first sample, as it would the clone's.
pub struct ProbeBrain {
    brain: TwoLayerBrain,
    arm: Arm,
    perturb_sigma: f64,
    perturb_seed: u64,
    /// HUNT-HOLD: a forced arm's lock, seconds ([`ProbeKnobs::force_hold_s`]).
    force_hold_s: f64,
    log: Arc<Mutex<ProbeLog>>,
}

impl ProbeBrain {
    pub fn new(brain: TwoLayerBrain, arm: Arm, perturb_sigma: f64, perturb_seed: u64) -> (ProbeBrain, Arc<Mutex<ProbeLog>>) {
        let log = Arc::new(Mutex::new(ProbeLog::default()));
        (ProbeBrain { brain, arm, perturb_sigma, perturb_seed, force_hold_s: 0.0, log: Arc::clone(&log) }, log)
    }

    /// HUNT-HOLD: a forced arm keeps its intent `force_hold_s` seconds ([`ProbeKnobs::force_hold_s`]).
    pub fn with_force_hold(mut self, force_hold_s: f64) -> ProbeBrain {
        self.force_hold_s = force_hold_s;
        self
    }

    fn perturb(&mut self) {
        let mut state = self.brain.state();
        let mut rng = mix(self.perturb_seed);
        for h in &mut state.hidden {
            *h += self.perturb_sigma * gaussian(&mut rng);
        }
        self.brain.restore_state(state).expect("a nudged state keeps its shape");
    }
}

impl Controller for ProbeBrain {
    fn drive(&mut self, observation: &[f64]) -> Response {
        self.brain.drive(observation)
    }

    fn reset(&mut self) {
        self.brain.reset_state();
    }

    fn decide(&mut self, observation: &[f64], input: &DecisionInput<'_>) -> (Response, Option<Decision>) {
        let pending = self.log.lock().expect("probe log").decision.is_none();
        let before = self.brain.state();
        if pending && let Arm::Forced(k) = self.arm {
            self.brain.force_next_held(k, self.force_hold_s);
        }
        let out = Controller::decide(&mut self.brain, observation, input);
        let answer = self.brain.answer();
        let mut log = self.log.lock().expect("probe log");
        let sample = log.samples;
        log.samples += 1;
        if pending && answer.decided {
            let named = self.brain.net().shape().menu;
            let probs = answer.intent_probs.clone();
            let argmax = (0..probs.len()).fold(0, |b, k| if probs[k] > probs[b] { k } else { b });
            log.decision = Some(ForkDecision {
                sample,
                held_before: before.held.map(|h| h.intent),
                hold_age_s: before.hold_age_s,
                valid: input.intent_mask[..named.min(input.intent_mask.len())].to_vec(),
                probs,
                argmax,
                held: answer.intent,
                change: answer.change,
            });
            drop(log);
            if let Arm::Perturbed(_) = self.arm {
                self.perturb();
            }
        } else if let Some(d) = &log.decision {
            if log.held_samples.is_none() && answer.intent != d.held {
                log.held_samples = Some(sample - d.sample);
            }
            if log.lock_released_s.is_none() {
                log.lock_released_s = self.brain.lock_released_s();
            }
        }
        out
    }

    fn memory(&self) -> Option<BrainMemory> {
        Controller::memory(&self.brain)
    }

    fn restore(&mut self, memory: &BrainMemory) -> bool {
        Controller::restore(&mut self.brain, memory)
    }
}

/// The lineage a probe runs: its clone, as a driver for every body and as the focal body's
/// net.
#[derive(Clone)]
pub struct ProbeLineage {
    pub founder: Founder,
    pub net: Arc<TwoLayerNet>,
    pub driver: EpisodeDriver,
    /// The lineage's kin knobs: its shares and its judge's and teacher's knobs.
    pub kin: LineageKin,
}

impl ProbeLineage {
    pub fn new(founder: Founder, net: Arc<TwoLayerNet>, kin: LineageKin) -> ProbeLineage {
        // The arbitration here is replaced by the world's own brain table on install.
        let driver = EpisodeDriver::two_layer(Arc::clone(&net), IntentArbitration::default(), founder);
        ProbeLineage { founder, net, driver, kin }
    }

    /// Put the baseline on `sim`: the clone on every body of the lineage, newborns too.
    pub fn install(&self, sim: &mut Sim) {
        crate::es::voxel::live::install_centres(sim.fauna_mut(), &[(self.founder, self.driver.clone())]);
    }

    /// Put body `id` on a [`ProbeBrain`] for `arm`, the clone's net under the world's brain
    /// table. `false` when the body is gone.
    pub fn put_probe(&self, sim: &mut Sim, id: u64, arm: Arm, knobs: &ProbeKnobs, perturb_seed: u64) -> Option<Arc<Mutex<ProbeLog>>> {
        sim.fauna().view().animal(id)?;
        let arbitration = sim.fauna().config().founder(self.founder).brain;
        let mut brain = self.net.brain(arbitration, self.founder.manifest().controller_period_s);
        // In a running world the body's memory is its controller's; in a world just opened
        // the fauna still holds the saved memory and hands it to whatever controller the
        // body has before its next sample.
        if let Some(m) = sim.fauna_mut().take_controller(id).and_then(|c| c.memory()) {
            let _ = brain.restore_record(&m);
        }
        let sigma = match arm {
            Arm::Perturbed(j) => knobs.perturb_sigmas.get(j as usize).copied().unwrap_or(0.0),
            _ => 0.0,
        };
        let (probe, log) = ProbeBrain::new(brain, arm, sigma, perturb_seed);
        let probe = probe.with_force_hold(knobs.force_hold_s);
        sim.fauna_mut().set_controller(id, Box::new(probe));
        Some(log)
    }
}

/// One branch's reading of its focal body (and its lineage) at each horizon.
#[derive(Clone, Debug, Default, Serialize)]
pub struct BranchReading {
    /// The focal body's judge from the fork to each horizon, body references.
    pub judge: Vec<f64>,
    /// Its teacher (judge plus the drives in potential form).
    pub teacher: Vec<f64>,
    /// Its own condition change (the judge's `own` term alone).
    pub own: Vec<f64>,
    /// The lineage's judge summed over every body recorded in the branch.
    pub lineage_judge: Vec<f64>,
    /// Whether the focal body was alive at each horizon.
    pub alive: Vec<bool>,
}

/// Body `b`'s (an index into `w.bodies`) judge and teacher over window ticks `from..to`, read
/// with the trainer's own terms ([`teacher_terms`] under the lineage's kin knobs and the
/// window's `roster`): `(judge, teacher)`.
pub fn judge_between(w: &PgWorld, roster: &Roster, kin: &LineageKin, b: usize, from: u64, to: u64) -> (f64, f64) {
    let terms = teacher_terms(w, roster, &kin.shares, &kin.pg);
    let mut judge = 0.0;
    let mut teacher = 0.0;
    for t in &terms {
        let r = t.reward(w, b, from, to);
        teacher += r;
        if JUDGE_TERMS.contains(&t.name()) {
            judge += r;
        }
    }
    (judge, teacher)
}

/// The focal body `focal`'s judge, teacher and own terms and the lineage's summed judge over
/// window ticks `0..h` for each `h`, read from `w` with the trainer's own terms.
pub fn read_branch(w: &PgWorld, roster: &Roster, kin: &LineageKin, focal: u64, horizons: &[u64]) -> BranchReading {
    let mut r = BranchReading::default();
    let b = w.bodies.iter().position(|x| x.id == focal);
    let own = crate::es::voxel::pg::OwnEnergy;
    for &h in horizons {
        match b {
            Some(b) => {
                let (judge, teacher) = judge_between(w, roster, kin, b, 0, h);
                r.judge.push(judge);
                r.teacher.push(teacher);
                r.own.push(own.reward(w, b, 0, h));
                let x = &w.bodies[b];
                r.alive.push(!x.died || x.end() > h);
            }
            None => {
                r.judge.push(0.0);
                r.teacher.push(0.0);
                r.own.push(0.0);
                r.alive.push(false);
            }
        }
        r.lineage_judge.push((0..w.bodies.len()).map(|i| judge_between(w, roster, kin, i, 0, h).0).sum());
    }
    r
}

/// A hash of body `id`'s pose (0 when it is gone): where two branches first differ.
pub fn pose_hash(sim: &Sim, id: u64) -> u64 {
    sim.fauna().view().animal(id).map_or(0, |a| {
        [a.pose.x, a.pose.z, a.pose.heading_rad, a.pose.y_m]
            .iter()
            .fold(0x9E37_79B9_7F4A_7C15u64, |h, v| mix(h ^ v.to_bits()))
    })
}

/// One branch run.
#[derive(Clone, Debug, Serialize)]
pub struct BranchResult {
    #[serde(flatten)]
    pub arm: Arm,
    /// The focal body's fork decision in this branch.
    pub decision: Option<ForkDecision>,
    /// Whether the forced intent is the one the body held after its decision (forced arms).
    pub forced_held: Option<bool>,
    /// The subject the focal body held right after its fork decision ([`subject_of`]).
    pub subject: Option<ForkSubject>,
    /// Seconds the decision's held intent lasted (`None`: to the branch's end).
    pub held_s: Option<f64>,
    /// HUNT-HOLD: seconds after the decision at which the forced intent's lock ended early
    /// (`None`: it ran to [`ProbeKnobs::force_hold_s`], or no lock).
    pub lock_released_s: Option<f64>,
    #[serde(flatten)]
    pub reading: BranchReading,
    /// The focal body's pose hash once a second (dropped from the output: where branches
    /// first differ is computed from it).
    #[serde(skip)]
    pub trace: Vec<u64>,
    /// Wall seconds to open the capture and install the brains, and per tick after.
    pub open_s: f64,
    pub tick_ms: f64,
    pub wall_s: f64,
}

/// Run one branch of a fork: `start` opened on one thread, the baseline installed, the focal
/// body on its arm, read by the trainer's recorder at `horizons` (ticks, ascending; the last
/// is the branch's length).
pub fn run_branch(
    start: &SimStart,
    lineage: &ProbeLineage,
    focal: u64,
    arm: Arm,
    knobs: &ProbeKnobs,
    horizons: &[u64],
    perturb_seed: u64,
) -> Result<BranchResult, String> {
    let t0 = std::time::Instant::now();
    let ticks = *horizons.last().ok_or("no horizon")?;
    let mut sim = start.open(1, knobs.water_every)?;
    lineage.install(&mut sim);
    let log = lineage.put_probe(&mut sim, focal, arm, knobs, perturb_seed).ok_or("the focal body is gone")?;
    let open_s = t0.elapsed().as_secs_f64();
    let records: Vec<KinRecord> =
        Roster::records(sim.fauna());
    let mut roster = Roster::fixed(&records);
    let mut rec = Recorder::observe(&mut sim, lineage.founder, false);
    let per_s = u64::from(cubarium_voxel_fauna::TICK_HZ);
    let mut trace = Vec::with_capacity((ticks / per_s) as usize + 1);
    let mut subject = None;
    for t in 0..ticks {
        rec.before_step(t);
        sim.step();
        rec.after_step(&mut sim, t + 1);
        if subject.is_none() && log.lock().expect("probe log").decision.is_some() {
            subject = Some(subject_of(&sim, focal));
        }
        // A newborn joins its mother's roster at birth (the window's rule).
        for a in sim.fauna().view().animals.iter().filter(|a| a.founder.is_some()) {
            if !roster.contains(a.id) {
                let groups = cubarium_voxel_fauna::social::groups(sim.fauna());
                roster.join(KinRecord::of(sim.fauna(), a, &groups));
            }
        }
        if (t + 1) % per_s == 0 {
            trace.push(pose_hash(&sim, focal));
        }
    }
    let w = rec.finish();
    let reading = read_branch(&w, &roster, &lineage.kin, focal, horizons);
    let log = log.lock().expect("probe log").clone();
    let period = lineage.founder.manifest().controller_period_s;
    Ok(BranchResult {
        arm,
        forced_held: match (arm, &log.decision) {
            (Arm::Forced(k), Some(d)) => Some(d.held == k),
            (Arm::Forced(_), None) => Some(false),
            _ => None,
        },
        held_s: log.held_samples.map(|n| n as f64 * period),
        lock_released_s: log.lock_released_s,
        subject: subject.flatten(),
        decision: log.decision,
        reading,
        trace,
        open_s,
        tick_ms: (t0.elapsed().as_secs_f64() - open_s) * 1e3 / ticks as f64,
        wall_s: t0.elapsed().as_secs_f64(),
    })
}
