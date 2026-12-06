//! **Staged runs** (WORKING_POLICY "Staged runs and scenario maps", Wrysk 2026-10-04):
//! no study runs for hours unattended. A run advances in segments, saves a checkpoint at
//! every boundary, can be paused, resumed and branched, and stops itself with `FAILED`
//! when a scripted liveness check says the world it is measuring is not alive.
//!
//! The study tools (`succession_study`, `voxel_census`) drive a [`Runner`]: it is told
//! every tick and every sim minute, and says when to stop. Arguments:
//!
//! - `run=DIR`: the run directory. Without it a tool runs unstaged, as before.
//! - `segment_min=N` (30): sim minutes between checkpoints.
//! - `check_min=N` (3): the first segment after any load or founding, at whose end the
//!   full liveness check runs. Reopened at every later segment boundary; clipped to
//!   that segment or the end of the run when shorter.
//! - `keep=N` (3): checkpoints kept; older ones are deleted.
//! - `expect=a,b`: ledger counters the arm's mechanisms must move during the check, by
//!   field name in the plant or animal ledger (`burrs_picked`, `seeds_landed`, ...), or
//!   `flora.NAME` / `fauna.NAME`; an array counter is summed.
//! - `still=lineage,..`: lineages exempt from the movement check (an ambusher that may
//!   sit a whole check out).
//! - `residual_tol=X` (1e-6): the largest relative ledger residual accepted.
//! - `small_lineage_max=N` (2 bodies): movement failures become notes at this size.
//! - `resume_grace_min=N` (3 sim-minutes; 0 disables): a resume within this interval
//!   after a strict checkpointed pass makes its first window's movement failures notes.
//!   Notes never renew that pass; a plain `load=` has no grace.
//! - `awake_share_min=X` (0.25): awake fraction of body-seconds needed to test motion.
//! - `moved_min_voxels=X` (0.5): displacement threshold for a moved body.
//! - `moved_bodies_min=N` (2): required moved bodies, capped by eligible survivors.
//! - `frozen_samples_min=N` (2): samples before an always held body is called frozen.
//! - `fed_rest_hungry_max=X` (0.5): maximum hungry fraction of resting samples.
//!
//! - The water step is the tool's [`crate::SimConfig::experiment`] (`water_every=` on
//!   the run line, 1 by default); the status line reports the world's.
//! - `resume=DIR`: continue `DIR` from its latest checkpoint with its own arguments
//!   ([`resume_args`]). Branching from any checkpoint is `load=DIR/ckpt/mNNNNNN`.
//!
//! These harness thresholds live in [`StageConfig`] (also serde-visible), outside
//! the ecological world/flora/fauna registry dumped to `design/parameters.md`.
//!
//! Files in `DIR`: `args` (the arguments, one a line), `end_minute`, `status` (one line,
//! rewritten every sim minute: minute, end, wall speed, ms/tick, the last check and the
//! state), `ckpt/mNNNNNN/` (the checkpoints, [`crate::saved`]'s layout), and at most one
//! of `DONE`, `PAUSED` or `FAILED` (its reason inside) once the run ends. `STOP` in `DIR`,
//! made by anyone, pauses the run at its next boundary. `notes` retains timestamped
//! check observations; `summary.json` retains those notes and independent `invalid`
//! and `biological_loss` flags. A defect keeps the compatible `FAILED` marker and
//! reports `state=invalid`. Extinction alone does not invalidate a run. Each checkpoint
//! carries `liveness.json`, the minute of its most recent strict pass (or null).
//!
//! **The liveness check.** Right after the load: every founder body has a controller and
//! every lineage with a body a birth factory ([`crate::saved::driven`]), and the ledgers
//! conserve ([`Residuals`]). At the end of each window, over that window:
//! - each lineage present moved (not in `still=`, and awake for at least a quarter of
//!   the window's body-seconds):
//!   its bodies' summed path > 0 and at least two bodies (one, for a lineage of one)
//!   ended half a voxel or more from where they started — or, standing still, it fed
//!   (a body with no controller does neither);
//!   a lineage asleep or resting nearly all the window passes as idle by choice only while
//!   every body is driven, its resting bodies were not hungry (eating and emergency latches
//!   off) for most of their resting samples, and no body was hungry and held still at every
//!   sample (FROZEN-PREY); such frozen bodies are named on a lineage that passes otherwise;
//! - the grazers (every lineage whose diet takes stand tissue) bit plants, counting only
//!   the lineages with a body that wanted food in the window (its eating latch on while
//!   awake): founders arrive fed (`founding.arrival_stomach`) and a sated body is right not
//!   to eat;
//! - every `expect=` counter moved;
//! - the ledgers conserve, and every body is still driven.
//!
//! At every later boundary the ledgers and drivers are checked and another movement
//! window opens. Small-lineage and recent-resume movement failures are retained as
//! notes; driver, ledger, grazing and required-counter failures stay hard. Only living
//! bodies are asked to move. Pairing the same failure across A/B arms belongs to the
//! caller that knows both arms, and is not implemented here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use cubarium_voxel::World;
use cubarium_voxel_fauna::{Fauna, Food, Founder, Pose, State, TICK_HZ};
use cubarium_voxel_flora::Flora;
use serde::{Deserialize, Serialize};

use crate::Sim;

/// Ticks in a sim minute.
pub const TICKS_PER_MIN: u64 = 60 * TICK_HZ as u64;

/// **The colony's flows as the other layers book them** (colony P1 §2.2.8).
pub mod flows {
    use cubarium_voxel_flora::FloraView;

    /// The plants' colony flows, organic, mineral and energy: `(to the colony, back from it)`
    /// (FLORA-TAKE's `colony_*_out` and `colony_*_in`).
    pub fn flora(view: &FloraView<'_>) -> ([f64; 3], [f64; 3]) {
        let l = view.ledger;
        ([l.colony_organic_out, l.colony_mineral_out, l.colony_energy_out], [l.colony_organic_in, l.colony_mineral_in, l.colony_energy_in])
    }
}

/// **The ledgers' residuals**, each relative to its stock: water (stored against the
/// world ledger's expectation), and organic, mineral and energy in the plant and animal
/// layers against theirs. Colony P1 (§2.2.8): the colony's own books, organic, mineral and
/// energy (held against expected), its cells and water; and the three cross-layer equalities,
/// each relative: the plants' `colony_*_out` against the colony's `from_flora`, the colony's
/// `to_flora` against the plants' `colony_*_in`, the colony's `eaten_out` against the animals'
/// `swallowed_colony`. Cells are counts, absolute: the colony's held cells against its flows,
/// and each solid material's change in the world at the colony's writes against what its
/// flows say. No sum mixes units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Residuals {
    pub water: f64,
    pub flora: [f64; 3],
    pub fauna: [f64; 3],
    #[serde(default)]
    pub colony: [f64; 3],
    #[serde(default)]
    pub colony_water: f64,
    /// The worst cells residual, a count: held cells against the flows, and the world's change
    /// against the flows, over every solid material.
    #[serde(default)]
    pub colony_cells: f64,
    /// Plants' `colony_*_out` against the colony's `from_flora`.
    #[serde(default)]
    pub from_flora: [f64; 3],
    /// The colony's `to_flora` against the plants' `colony_*_in`.
    #[serde(default)]
    pub to_flora: [f64; 3],
    /// The colony's `eaten_out` against the animals' `swallowed_colony`.
    #[serde(default)]
    pub eaten: [f64; 3],
    /// REMAINS: the animals' `butchered_out` against the colony's `from_fauna`.
    #[serde(default)]
    pub butchered: [f64; 3],
}

impl Residuals {
    pub fn of(world: &World, flora: &Flora, fauna: &Fauna) -> Residuals {
        let rel = |stock: f64, expected: f64| {
            (stock - expected) / stock.abs().max(expected.abs()).max(1.0)
        };
        let w = world.view();
        let fl = flora.view();
        let fa = fauna.view();
        let tri = |t: cubarium_voxel_flora::Taken| [t.organic, t.mineral, t.energy];
        let rel3 = |a: [f64; 3], b: [f64; 3]| [rel(a[0], b[0]), rel(a[1], b[1]), rel(a[2], b[2])];
        let books = cubarium_voxel_colony::ledger(fauna);
        let held = cubarium_voxel_colony::holdings(fauna, flora.config());
        let (to_colony, from_colony) = flows::flora(&fl);
        let solid = 1..cubarium_voxel_colony::ledger::MATERIAL_SLOTS;
        let cells = solid
            .map(|m| {
                (held.cells[m] - books.expected_cells(m))
                    .abs()
                    .max((books.world_delta[m] - books.flows_world_delta(m)).abs())
            })
            .max()
            .unwrap_or(0);
        Residuals {
            colony: rel3(tri(held.taken), tri(books.expected())),
            colony_water: rel(held.m3, books.expected_m3()),
            colony_cells: cells as f64,
            from_flora: rel3(to_colony, tri(books.from_flora)),
            to_flora: rel3(tri(books.to_flora), from_colony),
            eaten: rel3(tri(books.eaten_out), tri(fa.ledger.swallowed_colony)),
            butchered: rel3(tri(fa.ledger.butchered_out), tri(books.from_fauna)),
            water: rel(w.stored_m3(), w.ledger.expected_stored()),
            flora: [
                rel(fl.organic(), fl.ledger.expected_organic()),
                rel(fl.mineral(), fl.ledger.expected_mineral()),
                rel(fl.energy(), fl.ledger.expected_energy()),
            ],
            fauna: [
                rel(fa.organic(), fa.ledger.expected_organic()),
                rel(fa.mineral(), fa.ledger.expected_mineral()),
                rel(fa.energy(), fa.ledger.expected_energy()),
            ],
        }
    }

    /// Every relative residual, named, in a fixed order.
    fn relative(&self) -> [(&'static str, f64); 23] {
        let [fo, fm, fe] = self.flora;
        let [ao, am, ae] = self.fauna;
        let [co, cm, ce] = self.colony;
        let [xo, xm, xe] = self.from_flora;
        let [to, tm, te] = self.to_flora;
        let [eo, em, ee] = self.eaten;
        let [bo, bm, be] = self.butchered;
        [
            ("water", self.water),
            ("flora organic", fo),
            ("flora mineral", fm),
            ("flora energy", fe),
            ("fauna organic", ao),
            ("fauna mineral", am),
            ("fauna energy", ae),
            ("colony organic", co),
            ("colony mineral", cm),
            ("colony energy", ce),
            ("colony water", self.colony_water),
            ("flora colony_out vs colony from_flora organic", xo),
            ("flora colony_out vs colony from_flora mineral", xm),
            ("flora colony_out vs colony from_flora energy", xe),
            ("colony to_flora vs flora colony_in organic", to),
            ("colony to_flora vs flora colony_in mineral", tm),
            ("colony to_flora vs flora colony_in energy", te),
            ("colony eaten_out vs fauna swallowed_colony organic", eo),
            ("colony eaten_out vs fauna swallowed_colony mineral", em),
            ("colony eaten_out vs fauna swallowed_colony energy", ee),
            ("fauna butchered_out vs colony from_fauna organic", bo),
            ("fauna butchered_out vs colony from_fauna mineral", bm),
            ("fauna butchered_out vs colony from_fauna energy", be),
        ]
    }

    /// The largest residual, absolute (the cells count among them: any cell off is a 1).
    pub fn worst(&self) -> f64 {
        self.relative().iter().map(|(_, r)| r.abs()).fold(self.colony_cells.abs(), f64::max)
    }

    /// `None` when every residual is within `tol` and the colony's cells close exactly, else
    /// which ledger is out and by how much.
    pub fn out_of(&self, tol: f64) -> Option<String> {
        let mut out: Vec<String> = self.relative().iter().filter(|(_, r)| !(r.abs() <= tol)).map(|(n, r)| format!("{n} residual {r:.2e}")).collect();
        if self.colony_cells != 0.0 {
            out.push(format!("colony cells off by {}", self.colony_cells));
        }
        (!out.is_empty()).then(|| format!("ledgers do not conserve ({} > {tol:.0e})", out.join(", ")))
    }
}

/// How a run is staged: the `run=`-family arguments.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StageConfig {
    pub dir: PathBuf,
    pub segment_min: u64,
    /// Sim minutes per liveness window, clipped to the segment/end after start.
    pub check_min: u64,
    pub keep: usize,
    pub expect: Vec<String>,
    pub still: Vec<Founder>,
    pub residual_tol: f64,
    /// Bodies: movement failures at or below this living lineage size are notes.
    pub small_lineage_max: usize,
    /// Sim minutes since a strict pass in the resumed checkpoint; 0 disables grace.
    pub resume_grace_min: u64,
    /// Fraction of sampled body-seconds awake required for a movement check.
    pub awake_share_min: f64,
    /// Voxels of displacement from the starting pose needed to count a moved body.
    pub moved_min_voxels: f64,
    /// Bodies required to move, capped by the number not still by choice.
    pub moved_bodies_min: usize,
    /// Samples required before an always hungry, held body is called frozen.
    pub frozen_samples_min: u64,
    /// Maximum fraction of resting samples hungry and unexcused for chosen rest.
    pub fed_rest_hungry_max: f64,
    /// Ticks in one of the run's minutes: [`TICKS_PER_MIN`]; a test shortens it so a
    /// staged run fits in a few hundred ticks. Not an argument.
    pub ticks_per_min: u64,
}

impl Default for StageConfig {
    fn default() -> Self {
        Self {
            dir: PathBuf::new(),
            segment_min: 30,
            check_min: 3,
            keep: 3,
            expect: Vec::new(),
            still: Vec::new(),
            residual_tol: 1e-6,
            small_lineage_max: 2,
            resume_grace_min: 3,
            awake_share_min: 0.25,
            moved_min_voxels: 0.5,
            moved_bodies_min: 2,
            frozen_samples_min: 2,
            fed_rest_hungry_max: 0.5,
            ticks_per_min: TICKS_PER_MIN,
        }
    }
}

fn arg<'a>(args: &'a [String], k: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix(k))
}

impl StageConfig {
    /// The staging arguments, or `None` with no `run=` (an unstaged run).
    pub fn from_args(args: &[String]) -> Result<Option<StageConfig>, String> {
        let Some(dir) = arg(args, "run=") else {
            for k in [
                "segment_min=",
                "check_min=",
                "keep=",
                "expect=",
                "still=",
                "residual_tol=",
                "small_lineage_max=",
                "resume_grace_min=",
                "awake_share_min=",
                "moved_min_voxels=",
                "moved_bodies_min=",
                "frozen_samples_min=",
                "fed_rest_hungry_max=",
            ] {
                if arg(args, k).is_some() {
                    return Err(format!("{k} stages a run: it needs run=DIR"));
                }
            }
            return Ok(None);
        };
        let num = |k: &str, d: u64| -> Result<u64, String> {
            arg(args, k).map_or(Ok(d), |v| v.parse().map_err(|e| format!("{k}{v}: {e}")))
        };
        let float = |k: &str, d: f64| -> Result<f64, String> {
            arg(args, k).map_or(Ok(d), |v| v.parse().map_err(|e| format!("{k}{v}: {e}")))
        };
        let defaults = Self::default();
        let list = |k: &str| -> Vec<String> {
            arg(args, k).map_or(Vec::new(), |v| {
                v.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
        };
        let mut still = Vec::new();
        for name in list("still=") {
            still.push(
                Founder::ALL
                    .into_iter()
                    .find(|f| f.name() == name)
                    .ok_or_else(|| format!("still={name}: no such lineage"))?,
            );
        }
        let cfg = StageConfig {
            dir: PathBuf::from(dir),
            segment_min: num("segment_min=", defaults.segment_min)?,
            check_min: num("check_min=", defaults.check_min)?,
            keep: num("keep=", defaults.keep as u64)? as usize,
            expect: list("expect="),
            still,
            residual_tol: float("residual_tol=", defaults.residual_tol)?,
            small_lineage_max: num("small_lineage_max=", defaults.small_lineage_max as u64)?
                as usize,
            resume_grace_min: num("resume_grace_min=", defaults.resume_grace_min)?,
            awake_share_min: float("awake_share_min=", defaults.awake_share_min)?,
            moved_min_voxels: float("moved_min_voxels=", defaults.moved_min_voxels)?,
            moved_bodies_min: num("moved_bodies_min=", defaults.moved_bodies_min as u64)? as usize,
            frozen_samples_min: num("frozen_samples_min=", defaults.frozen_samples_min)?,
            fed_rest_hungry_max: float("fed_rest_hungry_max=", defaults.fed_rest_hungry_max)?,
            ticks_per_min: TICKS_PER_MIN,
        };
        cfg.validate()?;
        Ok(Some(cfg))
    }

    fn validate(&self) -> Result<(), String> {
        if self.segment_min == 0
            || self.check_min == 0
            || self.keep == 0
            || self.ticks_per_min == 0
            || self.moved_bodies_min == 0
            || self.frozen_samples_min == 0
        {
            return Err("segment_min, check_min, keep, ticks_per_min, moved_bodies_min and frozen_samples_min must be positive".into());
        }
        if !self.residual_tol.is_finite()
            || self.residual_tol <= 0.0
            || !self.moved_min_voxels.is_finite()
            || self.moved_min_voxels <= 0.0
            || !self.awake_share_min.is_finite()
            || !(0.0..=1.0).contains(&self.awake_share_min)
            || !self.fed_rest_hungry_max.is_finite()
            || !(0.0..=1.0).contains(&self.fed_rest_hungry_max)
        {
            return Err("residual_tol and moved_min_voxels must be finite and positive; awake_share_min and fed_rest_hungry_max must be fractions in [0, 1]".into());
        }
        Ok(())
    }
}

/// The checkpoints in a run directory, oldest first: `(minute, dir)`.
pub fn checkpoints(run: &Path) -> Vec<(u64, PathBuf)> {
    let mut out: Vec<(u64, PathBuf)> = std::fs::read_dir(run.join("ckpt"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let m = name.strip_prefix('m')?.parse().ok()?;
            e.path().join("fauna.bin").is_file().then(|| (m, e.path()))
        })
        .collect();
    out.sort();
    out
}

/// **`resume=DIR`**: the run's own arguments (`DIR/args`), with `load=` its latest
/// checkpoint, `run=DIR` and a `resumed=1` marker ([`resumed`]); every argument that only
/// shapes a fresh world (`drop`: prefixes the tool names, such as `seed=` or `preset=`)
/// is left out, because the checkpoint carries the world. `threads=` given beside
/// `resume=` replaces the saved one; nothing else may be given. Arguments without
/// `resume=` are returned as they are.
pub fn resume_args(args: &[String], drop: &[&str]) -> Result<Vec<String>, String> {
    let Some(dir) = arg(args, "resume=") else {
        return Ok(args.to_vec());
    };
    let dir = PathBuf::from(dir);
    for a in args.iter().skip(1) {
        if !(a.starts_with("resume=") || a.starts_with("threads=")) {
            return Err(format!("resume= continues a run with its own arguments; `{a}` cannot be changed (branch with load=DIR/ckpt/mN instead)"));
        }
    }
    let saved = std::fs::read_to_string(dir.join("args")).map_err(|e| format!("{}: {e}", dir.join("args").display()))?;
    let (_, latest) = checkpoints(&dir).pop().ok_or_else(|| format!("{} holds no checkpoint to resume from", dir.display()))?;
    let threads = arg(args, "threads=");
    let mut out: Vec<String> = Vec::new();
    for a in saved.lines() {
        let a = a.trim_end();
        let dropped = drop.iter().any(|d| a == *d || a.starts_with(d))
            || ["load=", "run=", "resumed=", "resume="].iter().any(|d| a.starts_with(d))
            || (threads.is_some() && a.starts_with("threads="));
        if !dropped {
            out.push(a.to_string());
        }
    }
    if let Some(t) = threads {
        out.push(format!("threads={t}"));
    }
    out.push(format!("load={}", latest.display()));
    out.push(format!("run={}", dir.display()));
    out.push("resumed=1".into());
    let _ = std::fs::remove_file(dir.join("STOP"));
    let _ = std::fs::remove_file(dir.join("PAUSED"));
    Ok(out)
}

/// Whether these arguments continue a run ([`resume_args`] marks them): a tool skips
/// whatever it does once at an arm's start, such as introducing animals.
pub fn resumed(args: &[String]) -> bool {
    arg(args, "resumed=") == Some("1")
}

/// How a staged run ended, when the runner says stop.
#[derive(Clone, Debug, PartialEq)]
pub enum Ended {
    /// Reached its end minute (`DONE`).
    Done,
    /// A `STOP` file paused it at a boundary (`PAUSED`); `resume=DIR` continues it.
    Paused,
    /// A setup/world check failed (`FAILED`, reason prefixed `invalid:`).
    Failed(String),
}

/// What one check window watches after a load or segment boundary.
pub struct Window {
    start: HashMap<u64, (Founder, Pose)>,
    last: HashMap<u64, Pose>,
    path_m: [f64; Founder::COUNT],
    moved: HashMap<u64, f64>,
    resume_after_pass: bool,
    awake: [bool; Founder::COUNT],
    flora: serde_json::Value,
    fauna: serde_json::Value,
    bites: [[u64; Food::COUNT]; Founder::COUNT],
    /// Awake ticks with the eating latch on, per lineage, at the window's start: a lineage
    /// that never wanted food in the window is not asked to have bitten a plant.
    wanting: [u64; Founder::COUNT],
    /// Each lineage's bodies by state, sampled once a second: what a frozen lineage was
    /// doing instead.
    states: [std::collections::BTreeMap<String, u64>; Founder::COUNT],
    /// FROZEN-PREY: each lineage's sampled body-seconds standing in `State::Resting` with
    /// the eating or the emergency latch on and no chosen reason to stand still (BW-STUCK:
    /// the excuses [`hungry_held`] takes): hungry, so not a rest it chose.
    resting_hungry: [u64; Founder::COUNT],
    /// FROZEN-PREY: per founder body, its lineage, its samples in the window, those in
    /// which it was [`hungry_held`] (hungry at every one is a body frozen by a bug) and
    /// those in which it had a chosen reason to stand still
    /// ([`cubarium_voxel_fauna::still_reason`]; at every one, still by choice).
    held: HashMap<u64, (Founder, u64, u64, u64)>,
    /// HELD-STILL: the founder bodies that bit since their last sample. `State::Cropping` is
    /// set only on the tick of a bite (a controller period's due tick) and reads `Resting`
    /// on every other, so a 1 Hz sample whose phase misses a body's due tick never saw it
    /// crop: capgnawers and littershredders biting at nearly every due tick were counted
    /// hungry and held still all window.
    bit: std::collections::HashSet<u64>,
    ticks: u64,
}

/// **Hungry and held still** at a sample (FROZEN-PREY): exposed, that is with no chosen
/// reason to stand still (`reason`, the body's [`cubarium_voxel_fauna::still_reason`]:
/// not asleep, carried, hunkered, perched, sated, in ambush, roosting, under a threat or
/// held by its pack), not biting (`State::Cropping`), and still for at least the last
/// second. A flee layer that never lets go, or a walk that never goes, holds a body like
/// this.
pub(crate) fn hungry_held(a: &cubarium_voxel_fauna::Animal, reason: Option<&str>) -> bool {
    reason.is_none() && a.state != State::Cropping && a.still_ticks >= u64::from(TICK_HZ)
}

/// **Digesting** (VEILHOUND-IDLE, 2026-12-01): the liveness check's reason to stand still for
/// a body whose emergency latch is on and whose eating latch is off. The eating latch goes off
/// only at a full stomach and comes back on once the stomach has fallen to its appetite line
/// (`Gut::s_start` at its hunger); until then the body can neither bite nor strike (both read
/// the eating latch), so no walk would feed it and standing still is not a frozen behaviour.
/// The emergency latch alone reads the reserve, and a growing young's never clears while it
/// grows (its growth buffer does not sate it, YOUNG-GROWTH): the continuation run's two
/// growing Veilhounds at fullness 0.67 stood digesting by their carcass, the rest of the pack
/// asleep at dusk, and failed the check as frozen. The reason lasts only while the stomach
/// drains: a body truly stuck has its eating latch back on within that and is exposed again.
/// The check's own reason, not [`cubarium_voxel_fauna::still_reason`]'s: the observatory's
/// stuck rule keeps the emergency latch alone as wanting food.
pub(crate) fn digesting(a: &cubarium_voxel_fauna::Animal) -> Option<&'static str> {
    // Only a body standing: one that walks with a full stomach is moving, not still by choice
    // (counted so, it lowered the pack's need AND filled it as the mover, and a packmate held
    // hungry all window passed).
    (a.emergency && !a.eating && a.state == State::Resting).then_some("digesting")
}

impl Window {
    pub fn open(sim: &Sim) -> Window {
        let v = sim.fauna().view();
        let mut start = HashMap::new();
        let mut last = HashMap::new();
        for a in v.animals {
            if let Some(f) = a.founder {
                start.insert(a.id, (f, a.pose));
                last.insert(a.id, a.pose);
            }
        }
        let w = Window {
            start,
            last,
            path_m: [0.0; Founder::COUNT],
            moved: HashMap::new(),
            resume_after_pass: false,
            awake: [false; Founder::COUNT],
            flora: counters_of(sim.flora().view().ledger),
            fauna: counters_of(v.ledger),
            bites: v.ledger.bites_by_founder_food,
            wanting: v.ledger.wanting_ticks_by_founder,
            states: std::array::from_fn(|_| std::collections::BTreeMap::new()),
            resting_hungry: [0; Founder::COUNT],
            held: HashMap::new(),
            bit: std::collections::HashSet::new(),
            ticks: 0,
        };
        // BW-STUCK: no sample at the open. Right after a load no body has its steer source
        // yet (`Fauna::steer` is not saved), so a body still for a reason it chose would be
        // read as exposed at this one instant; the ticked watches take the samples, each
        // body's once its controller has read it ([`Window::read`], LJ-FROZEN).
        w
    }

    /// One tick's movement: each founder body's step along its path, and whether it is
    /// awake.
    pub fn watch(&mut self, sim: &Sim) {
        let voxel_m = sim.world().config().voxel_m;
        let ring_m = f64::from(sim.world().config().width) * voxel_m;
        let sample = self.ticks % u64::from(TICK_HZ) == 0;
        self.ticks += 1;
        let fauna = sim.fauna();
        for a in fauna.view().animals {
            let Some(f) = a.founder else { continue };
            if a.state == State::Cropping {
                self.bit.insert(a.id);
            }
            if sample {
                let freezes = fauna.config().founder(f).vigilance.mode
                    == cubarium_voxel_fauna::VigilMode::Freeze;
                self.read(fauna.config(), f, a, fauna.steer_of(a.id), freezes, fauna.lying_up(a.id));
            }
            if a.state != State::Asleep {
                self.awake[f.index()] = true;
            }
            if let Some(prev) = self.last.insert(a.id, a.pose) {
                self.path_m[f.index()] += pose_distance(prev, a.pose, ring_m);
            }
            if let Some((_, p0)) = self.start.get(&a.id) {
                let displacement = pose_distance(*p0, a.pose, ring_m) / voxel_m;
                let furthest = self.moved.entry(a.id).or_default();
                *furthest = furthest.max(displacement);
            }
        }
    }

    /// One body's reading at a 1 Hz sample instant, given its steer source (`steer`,
    /// [`cubarium_voxel_fauna::Fauna::steer_of`]) and whether its lineage freezes under a
    /// threat. LJ-FROZEN: a body its controller has not read since the load (or its birth)
    /// has no steer source yet, and a body with none and no excuse that needs none (asleep,
    /// riding, hunkered, perched, sated, a pup) is not sampled: its reason to stand still is
    /// unknown, not absent. Controllers run every few ticks on each body's own phase, so one
    /// tick after a load most bodies are unread; an ambusher waiting with its lure lit (an
    /// excuse only on the patrol's steer) read then as exposed, and two lanternjaws in ambush
    /// all window failed long-check branch s1 as frozen. A body without a controller still
    /// gets a steer source (`Steer::Rest`) when its turn comes, so it is sampled.
    ///
    /// VEILHOUND-IDLE: the check's own reason besides those, [`digesting`].
    pub(crate) fn read(&mut self, config: &cubarium_voxel_fauna::FaunaConfig, f: Founder, a: &cubarium_voxel_fauna::Animal, steer: Option<cubarium_voxel_fauna::Steer>, freezes: bool, lying_up: bool) {
        let reason = cubarium_voxel_fauna::still_reason_of(config, a, steer, freezes, lying_up).or_else(|| digesting(a));
        if steer.is_none() && reason.is_none() {
            return;
        }
        self.sample(f, a, reason);
    }

    /// One body's 1 Hz sample: its state, and whether it rested hungry, was
    /// [`hungry_held`] or had a chosen reason to stand still (`reason`, its
    /// [`cubarium_voxel_fauna::still_reason`]). BW-STUCK: a hungry `Resting` sample counts
    /// against its lineage's fed rest only without such a reason: exactly the excuses
    /// [`hungry_held`] takes (asleep or den-resting, carried, hunkered, perched — a
    /// rain-grounded flyer included — sated, in ambush, roosting, under a threat, a pup,
    /// held by its pack while not starving; and [`Window::read`]'s own, [`digesting`]). A
    /// pack hold on a starving body is no excuse and still counts. HELD-STILL: a body that bit on any tick since its last sample
    /// ([`Window::watch`]) was feeding: neither held nor a hungry rest.
    pub(crate) fn sample(&mut self, f: Founder, a: &cubarium_voxel_fauna::Animal, reason: Option<&str>) {
        *self.states[f.index()].entry(format!("{:?}", a.state)).or_default() += 1;
        // HELD-STILL: a body that bit since its last sample was feeding, not resting or held.
        let bit = self.bit.remove(&a.id);
        if a.state == State::Resting && (a.eating || a.emergency) && reason.is_none() && !bit {
            self.resting_hungry[f.index()] += 1;
        }
        let h = self.held.entry(a.id).or_insert((f, 0, 0, 0));
        h.1 += 1;
        h.2 += u64::from(hungry_held(a, reason) && !bit);
        h.3 += u64::from(reason.is_some());
    }

    /// The share of a lineage's sampled body-seconds it was not asleep (0 if never seen
    /// awake).
    fn awake_share(&self, f: Founder) -> f64 {
        if !self.awake[f.index()] {
            return 0.0;
        }
        let seen: u64 = self.states[f.index()].values().sum();
        let asleep = self.states[f.index()].get("Asleep").copied().unwrap_or(0);
        1.0 - asleep as f64 / seen.max(1) as f64
    }

    /// The share of a lineage's sampled body-seconds spent asleep or resting.
    fn idle_share(&self, f: Founder) -> f64 {
        let s = &self.states[f.index()];
        let seen: u64 = s.values().sum();
        let idle: u64 = ["Asleep", "Resting"].iter().map(|k| s.get(*k).copied().unwrap_or(0)).sum();
        idle as f64 / seen.max(1) as f64
    }

    /// FROZEN-PREY: the lineage's bodies that were [`hungry_held`] at every sample of the
    /// window (two at least): frozen by a behaviour, whatever their state says.
    fn frozen_bodies(&self, f: Founder, cfg: &StageConfig) -> usize {
        self.held
            .values()
            .filter(|&&(g, n, h, _)| g == f && n >= cfg.frozen_samples_min && h == n)
            .count()
    }

    /// The lineage's bodies still by choice all window: sampled at least once, with a
    /// chosen reason to stand still ([`cubarium_voxel_fauna::still_reason`]: asleep,
    /// resting sated or at the den, roosting, perched, in ambush, pack-held...) at every
    /// sample, and driven now. A body with no controller is never still by choice.
    fn chosen_still(&self, f: Founder, fauna: &cubarium_voxel_fauna::Fauna) -> usize {
        self.held
            .iter()
            .filter(|&(id, &(g, n, _, e))| g == f && n >= 1 && e == n && fauna.has_controller(*id))
            .count()
    }

    /// Idle by choice: asleep or resting for all but [`StageConfig::awake_share_min`] of the window
    /// (a pack lying up at its den by day) with every body of the lineage still driven. A
    /// body with no controller is never idle: it is the frozen-world failure. FROZEN-PREY:
    /// nor is a lineage whose resting bodies were hungry (eating or emergency latch on) and
    /// unexcused (BW-STUCK: [`Window::sample`]) for most of their resting samples, or with a body hungry and held still the whole window.
    fn idle_by_choice(
        &self,
        f: Founder,
        fauna: &cubarium_voxel_fauna::Fauna,
        cfg: &StageConfig,
    ) -> Option<f64> {
        let idle = self.idle_share(f);
        let driven = fauna
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(f))
            .all(|a| fauna.has_controller(a.id));
        let resting = self.states[f.index()].get("Resting").copied().unwrap_or(0);
        let fed_rest =
            self.resting_hungry[f.index()] as f64 <= cfg.fed_rest_hungry_max * resting as f64;
        (idle > 1.0 - cfg.awake_share_min && driven && fed_rest && self.frozen_bodies(f, cfg) == 0)
            .then_some(idle)
    }

    /// The full check over the window, as one verdict per item; `Err` lists the failures.
    pub fn verdict(&self, sim: &Sim, cfg: &StageConfig) -> Result<String, String> {
        let report = self.evaluate(sim, cfg);
        if report.failures.is_empty() {
            Ok(report.notes.join("; "))
        } else {
            Err(report.failures.join("; "))
        }
    }

    fn evaluate(&self, sim: &Sim, cfg: &StageConfig) -> CheckReport {
        let mut report = CheckReport::default();
        let mut fail = Vec::new();
        let mut notes = Vec::new();
        let fauna = sim.fauna();
        let phys = |f: Founder| fauna.config().founder(f).diet;
        let now = fauna.view().ledger.bites_by_founder_food;
        let wanting_now = fauna.view().ledger.wanting_ticks_by_founder;
        if let Err(why) = instant_check(sim, cfg.residual_tol) {
            fail.push(format!("world defect (possibly frozen): {why}"));
        }
        // Dead bodies cannot demonstrate movement. Loss is an ecological result, even
        // if an independent required counter or ledger check invalidates the run.
        let mut alive = [0usize; Founder::COUNT];
        for a in fauna.view().animals {
            if let Some(f) = a.founder {
                alive[f.index()] += 1;
            }
        }
        let mut lost = [0usize; Founder::COUNT];
        // Movement, per surviving body present at the window's start.
        let mut bodies = [0usize; Founder::COUNT];
        let mut moved = [0usize; Founder::COUNT];
        for (id, (f, _)) in &self.start {
            if fauna.view().animal(*id).is_none() {
                lost[f.index()] += 1;
                continue;
            }
            bodies[f.index()] += 1;
            if self
                .moved
                .get(id)
                .is_some_and(|d| *d > cfg.moved_min_voxels)
            {
                moved[f.index()] += 1;
            }
        }
        // A whole-world freeze (two or more lineages judged, every one frozen, none moved or
        // fed) is the broken load path or dropped controllers: it fails even when each lineage
        // alone would be a small-lineage or resume-grace note, unless the whole world is itself
        // that small. One judged lineage can't tell a freeze from a rest, so it keeps its note.
        let (mut judged, mut frozen_lineages, mut world_frozen_noted) = (0usize, 0usize, Vec::new());
        for f in Founder::ALL {
            let n = bodies[f.index()];
            if lost[f.index()] > 0 {
                report.biological_loss = true;
                notes.push(format!(
                    "biological_loss: {} lost {} window-start bodies; {} alive",
                    f.name(),
                    lost[f.index()],
                    alive[f.index()]
                ));
            }
            if n == 0 {
                continue;
            }
            if cfg.still.contains(&f) {
                notes.push(format!("{} still-exempt", f.name()));
                continue;
            }
            let awake_share = self.awake_share(f);
            if awake_share < cfg.awake_share_min {
                notes.push(format!(
                    "{} asleep ({:.0}% awake)",
                    f.name(),
                    100.0 * awake_share
                ));
                continue;
            }
            if let Some(idle) = self.idle_by_choice(f, fauna, cfg) {
                notes.push(format!(
                    "{} idle ({:.0}% asleep or resting), driven",
                    f.name(),
                    100.0 * idle
                ));
                continue;
            }
            // Bodies still by choice all window are not asked to have moved; a lineage
            // made only of them passes this item.
            let chosen = self.chosen_still(f, fauna);
            if chosen >= n {
                notes.push(format!(
                    "{} still by choice ({chosen}/{n} bodies asleep, resting or held)",
                    f.name()
                ));
                continue;
            }
            judged += 1;
            let need = (n - chosen).min(cfg.moved_bodies_min);
            let path = self.path_m[f.index()];
            let ate: u64 = Food::ALL
                .iter()
                .map(|food| now[f.index()][food.index()] - self.bites[f.index()][food.index()])
                .sum();
            let frozen = self.frozen_bodies(f, cfg);
            if frozen > 0 {
                notes.push(format!(
                    "{} {frozen}/{n} bodies frozen (hungry and held still all window)",
                    f.name()
                ));
            }
            if path > 0.0 && moved[f.index()] >= need {
                notes.push(format!(
                    "{} moved {path:.1} m, {}/{n} bodies off their start",
                    f.name(),
                    moved[f.index()]
                ));
            } else if ate > 0 {
                // Still but feeding: a sated browser cropping one crown. A body with no
                // controller cannot feed, so this is not the frozen-world failure.
                notes.push(format!("{} stayed put but took {ate} bites", f.name()));
            } else {
                let seen: u64 = self.states[f.index()].values().sum();
                let states: Vec<String> = self.states[f.index()]
                    .iter()
                    .map(|(k, c)| format!("{k} {:.0}%", 100.0 * *c as f64 / seen.max(1) as f64))
                    .collect();
                let issue = format!(
                    "{} frozen: {path:.2} m walked, {}/{n} bodies off their start (need {need}), no bites; states {}",
                    f.name(),
                    moved[f.index()],
                    states.join(" ")
                );
                // Pair-aware classification belongs to the A/B reducer, which has
                // both arms. Keep the lineage and evidence in this movement note.
                frozen_lineages += 1;
                if alive[f.index()] <= cfg.small_lineage_max || self.resume_after_pass {
                    world_frozen_noted.push(issue.clone());
                    report.movement_noted = true;
                    let reason = if alive[f.index()] <= cfg.small_lineage_max {
                        "small lineage"
                    } else {
                        "resume after recent pass"
                    };
                    notes.push(format!("movement note ({reason}): {issue}"));
                } else {
                    fail.push(issue);
                }
            }
        }
        let world_alive: usize = alive.iter().sum();
        if judged >= 2
            && frozen_lineages == judged
            && !world_frozen_noted.is_empty()
            && world_alive > cfg.small_lineage_max
        {
            fail.push(format!(
                "whole world frozen ({frozen_lineages} lineages, {world_alive} bodies): {}",
                world_frozen_noted.join("; ")
            ));
        }
        // Grazing: the lineages that take stand tissue, together.
        let stand_foods: Vec<Food> = Food::ALL.into_iter().filter(|f| !f.is_pool()).collect();
        let mut grazers = Vec::new();
        let mut grazed = 0u64;
        for f in Founder::ALL {
            if bodies[f.index()] == 0
                || !phys(f).eats_stands()
                || self.awake_share(f) < cfg.awake_share_min
                || self.idle_by_choice(f, fauna, cfg).is_some()
            {
                continue;
            }
            if wanting_now[f.index()] == self.wanting[f.index()] {
                notes.push(format!("{} sated (never wanted food)", f.name()));
                continue;
            }
            let b: u64 = stand_foods
                .iter()
                .map(|food| now[f.index()][food.index()] - self.bites[f.index()][food.index()])
                .sum();
            grazers.push(format!("{} {b}", f.name()));
            grazed += b;
        }
        if !grazers.is_empty() {
            if grazed > 0 {
                notes.push(format!("plant bites: {}", grazers.join(", ")));
            } else {
                fail.push(format!("no grazer bit a plant ({})", grazers.join(", ")));
            }
        }
        // The arm's own mechanisms.
        let flora_now = counters_of(sim.flora().view().ledger);
        let fauna_now = counters_of(fauna.view().ledger);
        for name in &cfg.expect {
            match counter_delta(name, (&self.flora, &flora_now), (&self.fauna, &fauna_now)) {
                Ok(d) if d > 0.0 => notes.push(format!("{name} +{d}")),
                Ok(_) => fail.push(format!("{name} did not move")),
                Err(e) => fail.push(e),
            }
        }
        report.notes = notes;
        report.failures = fail;
        report
    }
}

#[derive(Default)]
struct CheckReport {
    notes: Vec<String>,
    failures: Vec<String>,
    biological_loss: bool,
    movement_noted: bool,
}

/// The distance between two poses, metres, with `x` wrapped around `ring_m`.
fn pose_distance(a: Pose, b: Pose, ring_m: f64) -> f64 {
    let dx = (a.x - b.x).abs();
    let dx = dx.min(ring_m - dx);
    let dy = a.y_m - b.y_m;
    let dz = a.z - b.z;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn counters_of<T: Serialize>(ledger: &T) -> serde_json::Value {
    serde_json::to_value(ledger).unwrap_or(serde_json::Value::Null)
}

/// A ledger value as one number: an array, or a per-key map (a per-founder or per-food counter,
/// keyed by name since SAVE-FORMAT), is summed, at any depth.
fn total(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::Array(a) => a.iter().map(total).sum(),
        serde_json::Value::Object(m) => m.values().map(total).sum(),
        _ => None,
    }
}

/// How far the named counter moved between two ledger readings: `flora.NAME`,
/// `fauna.NAME`, or a bare `NAME` found in either (the plant ledger first).
pub fn counter_delta(
    name: &str,
    flora: (&serde_json::Value, &serde_json::Value),
    fauna: (&serde_json::Value, &serde_json::Value),
) -> Result<f64, String> {
    let (layers, field): (Vec<(&serde_json::Value, &serde_json::Value)>, &str) = if let Some(f) = name.strip_prefix("flora.") {
        (vec![flora], f)
    } else if let Some(f) = name.strip_prefix("fauna.") {
        (vec![fauna], f)
    } else {
        (vec![flora, fauna], name)
    };
    for (before, after) in layers {
        if let (Some(b), Some(a)) = (before.get(field).and_then(total), after.get(field).and_then(total)) {
            return Ok(a - b);
        }
    }
    Err(format!("expect={name}: no ledger counter by that name"))
}

/// Check that every founder body has its driver and the ledgers conserve within `tol`.
pub fn instant_check(sim: &Sim, tol: f64) -> Result<(), String> {
    let mut why = Vec::new();
    if let Err(e) = crate::saved::driven(sim.fauna()) {
        why.push(e);
    }
    let (w, fl, fa) = sim.layers();
    if let Some(e) = Residuals::of(w, fl, fa).out_of(tol) {
        why.push(e);
    }
    if why.is_empty() { Ok(()) } else { Err(why.join("; ")) }
}

/// **The staged run**: told every tick and every sim minute, it checks, checkpoints,
/// reports and says when to stop.
pub struct Runner {
    cfg: StageConfig,
    start_minute: u64,
    end_minute: u64,
    check_end: u64,
    window_start: u64,
    next_boundary: u64,
    last_pass_minute: Option<u64>,
    notes: Vec<String>,
    biological_loss: bool,
    previous_bodies: HashMap<u64, Founder>,
    window: Option<Window>,
    last_check: String,
    wall: Instant,
    minute_wall: Instant,
    ms_per_tick: f64,
    water_every: u32,
}

impl Runner {
    /// Start (or continue) the run in `cfg.dir` on a world just loaded or founded at
    /// `minute`. `args` are recorded for [`resume_args`]; `end_minute` is the run's end,
    /// unless the directory already records one (a resumed run keeps its own). Runs the
    /// load check; `Err` (with `FAILED` written) when it fails.
    pub fn start(
        cfg: StageConfig,
        args: &[String],
        sim: &mut Sim,
        minute: u64,
        end_minute: u64,
    ) -> Result<Runner, String> {
        let sim: &Sim = sim;
        std::fs::create_dir_all(cfg.dir.join("ckpt"))
            .map_err(|e| format!("{}: {e}", cfg.dir.display()))?;
        let prior: serde_json::Value = if resumed(args) {
            std::fs::read(cfg.dir.join("summary.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        } else {
            let _ = std::fs::remove_file(cfg.dir.join("notes"));
            serde_json::Value::Null
        };
        // Grace must be backed by the actual resumed checkpoint, not a later status
        // line or an arbitrary load. Old checkpoints without this metadata are strict.
        let last_pass_minute = if resumed(args) {
            std::fs::read(
                cfg.dir
                    .join("ckpt")
                    .join(format!("m{minute:06}"))
                    .join("liveness.json"),
            )
            .ok()
            .and_then(|b| serde_json::from_slice::<Option<u64>>(&b).ok())
            .flatten()
            .filter(|passed| *passed <= minute)
        } else {
            None
        };
        let resume_after_pass = cfg.resume_grace_min > 0
            && last_pass_minute.is_some_and(|passed| minute - passed <= cfg.resume_grace_min);
        for f in ["DONE", "PAUSED", "FAILED"] {
            let _ = std::fs::remove_file(cfg.dir.join(f));
        }
        let end_file = cfg.dir.join("end_minute");
        let end_minute = if resumed(args) {
            std::fs::read_to_string(&end_file)
                .ok()
                .and_then(|t| t.trim().parse().ok())
                .unwrap_or(end_minute)
        } else {
            let keep: Vec<&str> = args
                .iter()
                .skip(1)
                .map(String::as_str)
                .filter(|a| !a.starts_with("resumed="))
                .collect();
            let mut text = args.first().cloned().unwrap_or_default();
            for a in keep {
                text.push('\n');
                text.push_str(a);
            }
            std::fs::write(cfg.dir.join("args"), text + "\n").map_err(|e| e.to_string())?;
            std::fs::write(&end_file, end_minute.to_string()).map_err(|e| e.to_string())?;
            end_minute
        };
        let check_end = minute.saturating_add(cfg.check_min).min(end_minute);
        let mut runner = Runner {
            start_minute: minute,
            end_minute,
            check_end,
            window_start: minute,
            next_boundary: check_end,
            last_pass_minute,
            notes: prior
                .get("notes")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
            biological_loss: prior
                .get("biological_loss")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            previous_bodies: sim.fauna().view().animals.iter().filter_map(|a| a.founder.map(|f| (a.id, f))).collect(),
            window: None,
            last_check: "load: pending".into(),
            wall: Instant::now(),
            minute_wall: Instant::now(),
            ms_per_tick: 0.0,
            water_every: sim.world().water_every(),
            cfg,
        };
        if let Err(why) = runner.cfg.validate() {
            runner.fail(minute, &why);
            return Err(format!("invalid: {why}"));
        }
        match instant_check(sim, runner.cfg.residual_tol) {
            Ok(()) => runner.last_check = format!("load m{minute}: driven, ledgers conserve"),
            Err(why) => {
                let why = format!("load m{minute}: {why}");
                runner.fail(minute, &why);
                return Err(format!("invalid: {why}"));
            }
        }
        let mut window = Window::open(sim);
        window.resume_after_pass = resume_after_pass;
        runner.window = Some(window);
        runner.status(minute, "running");
        Ok(runner)
    }

    /// The minute the run ends at (a resumed run's own).
    pub fn end_minute(&self) -> u64 {
        self.end_minute
    }

    /// The run directory.
    pub fn dir(&self) -> &Path {
        &self.cfg.dir
    }

    /// After every tick.
    pub fn tick(&mut self, sim: &Sim) {
        if let Some(w) = self.window.as_mut() {
            w.watch(sim);
        }
    }

    /// After the last tick of sim minute `minute`. `Some` means stop: the run ended.
    pub fn minute(&mut self, sim: &Sim, minute: u64) -> Option<Ended> {
        let elapsed = self.minute_wall.elapsed().as_secs_f64();
        self.ms_per_tick = elapsed * 1e3 / self.cfg.ticks_per_min as f64;
        self.minute_wall = Instant::now();
        let check_due = minute >= self.check_end && self.window.is_some();
        let boundary = minute >= self.next_boundary || minute >= self.end_minute;
        let mut failure = None;
        let current: HashMap<u64, Founder> = sim.fauna().view().animals.iter()
            .filter_map(|a| a.founder.map(|f| (a.id, f))).collect();
        let mut lost = [0usize; Founder::COUNT];
        for (id, f) in &self.previous_bodies {
            if !current.contains_key(id) { lost[f.index()] += 1; }
        }
        self.previous_bodies = current;
        for f in Founder::ALL {
            if lost[f.index()] > 0 {
                self.biological_loss = true;
                self.notes.push(format!("m{minute}: biological_loss: {} lost {} bodies", f.name(), lost[f.index()]));
            }
        }
        if check_due {
            let window = self.window.take().expect("a window is open");
            let report = window.evaluate(sim, &self.cfg);
            self.biological_loss |= report.biological_loss;
            for note in report.notes.iter().filter(|note| !note.starts_with("biological_loss:")) {
                self.notes
                    .push(format!("m{}-{minute}: {note}", self.window_start));
            }
            if report.failures.is_empty() {
                if !report.movement_noted {
                    self.last_pass_minute = Some(minute);
                }
                self.last_check = format!(
                    "check m{}-{minute} ok: {}",
                    self.window_start,
                    report.notes.join("; ")
                );
            } else {
                self.last_pass_minute = None;
                failure = Some(format!(
                    "check m{}-{minute}: {}",
                    self.window_start,
                    report.failures.join("; ")
                ));
            }
        } else if boundary {
            if let Err(why) = instant_check(sim, self.cfg.residual_tol) {
                failure = Some(format!("boundary m{minute}: {why}"));
            }
        }
        if check_due || lost.iter().any(|n| *n > 0) {
            if let Err(why) = std::fs::write(self.cfg.dir.join("notes"), self.notes.join("\n") + "\n") {
                failure = Some(match failure {
                    Some(previous) => format!("{previous}; cannot write run notes: {why}"),
                    None => format!("cannot write run notes: {why}"),
                });
            }
        }
        if failure.is_some() {
            self.last_pass_minute = None;
        }
        if (boundary || failure.is_some())
            && let Err(why) = self.checkpoint(sim, minute)
        {
            failure = Some(match failure {
                Some(previous) => format!("{previous}; {why}"),
                None => why,
            });
        }
        if let Some(why) = failure {
            self.fail(minute, &why);
            return Some(Ended::Failed(format!("invalid: {why}")));
        }
        if minute >= self.end_minute {
            self.status(minute, "done");
            let _ = std::fs::write(self.cfg.dir.join("DONE"), format!("{minute}\n"));
            return Some(Ended::Done);
        }
        if boundary && self.cfg.dir.join("STOP").exists() {
            self.status(minute, "paused");
            let _ = std::fs::write(self.cfg.dir.join("PAUSED"), format!("{minute}\n"));
            return Some(Ended::Paused);
        }
        if boundary {
            self.next_boundary = minute
                .saturating_add(self.cfg.segment_min)
                .min(self.end_minute);
            self.window_start = minute;
            self.check_end = minute
                .saturating_add(self.cfg.check_min)
                .min(self.next_boundary);
            self.window = Some(Window::open(sim));
        }
        self.status(minute, "running");
        None
    }

    fn checkpoint(&self, sim: &Sim, minute: u64) -> Result<(), String> {
        let dir = self.cfg.dir.join("ckpt").join(format!("m{minute:06}"));
        let (w, fl, fa) = sim.layers();
        crate::saved::save(&dir, w, fl, fa, minute)
            .map_err(|e| format!("checkpoint {} failed: {e}", dir.display()))?;
        std::fs::write(
            dir.join("liveness.json"),
            serde_json::to_vec(&self.last_pass_minute).expect("serializable minute"),
        )
        .map_err(|e| format!("checkpoint {} liveness metadata failed: {e}", dir.display()))?;
        let all = checkpoints(&self.cfg.dir);
        for (_, old) in all.iter().take(all.len().saturating_sub(self.cfg.keep)) {
            let _ = std::fs::remove_dir_all(old);
        }
        Ok(())
    }

    fn fail(&mut self, minute: u64, why: &str) {
        eprintln!("staged: invalid {why}");
        self.last_check = format!("invalid: {why}");
        let _ = std::fs::write(self.cfg.dir.join("FAILED"), format!("invalid: {why}\n"));
        self.status(minute, "invalid");
    }

    fn status(&self, minute: u64, state: &str) {
        let sim_s =
            ((minute - self.start_minute) * self.cfg.ticks_per_min) as f64 / f64::from(TICK_HZ);
        let wall_s = self.wall.elapsed().as_secs_f64().max(1e-9);
        let line = format!(
            "minute={minute} end={} speed={:.2}x ms_tick={:.2} water_every={} state={state} check={}\n",
            self.end_minute,
            sim_s / wall_s,
            self.ms_per_tick,
            self.water_every,
            self.last_check.replace('\n', " ")
        );
        let tmp = self.cfg.dir.join("status.tmp");
        if std::fs::write(&tmp, line).is_ok() {
            let _ = std::fs::rename(&tmp, self.cfg.dir.join("status"));
        }
        let summary = serde_json::json!({
            "minute": minute, "state": state, "invalid": state == "invalid",
            "biological_loss": self.biological_loss, "last_check": self.last_check,
            "notes": self.notes,
        });
        let tmp = self.cfg.dir.join("summary.json.tmp");
        if std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(&summary).expect("serializable summary"),
        )
        .is_ok()
        {
            let _ = std::fs::rename(&tmp, self.cfg.dir.join("summary.json"));
        }
    }
}

/// A run's stepping, staged or not: `steps` one tick at a time from `minute0` to the
/// end (the runner's, when staged), calling `each_tick` after every tick and `each_minute`
/// after every sim minute. Returns how it ended (`Done` for an unstaged run).
pub fn drive(
    sim: &mut Sim,
    runner: &mut Option<Runner>,
    minute0: u64,
    end_minute: u64,
    mut each_tick: impl FnMut(&mut Sim),
    mut each_minute: impl FnMut(&mut Sim, u64),
) -> Ended {
    let end = runner.as_ref().map_or(end_minute, Runner::end_minute);
    let per_min = runner.as_ref().map_or(TICKS_PER_MIN, |r| r.cfg.ticks_per_min);
    for minute in minute0 + 1..=end {
        for _ in 0..per_min {
            sim.step();
            each_tick(sim);
            if let Some(r) = runner.as_mut() {
                r.tick(sim);
            }
        }
        each_minute(sim, minute);
        if let Some(r) = runner.as_mut()
            && let Some(ended) = r.minute(sim, minute)
        {
            return ended;
        }
    }
    Ended::Done
}

#[cfg(test)]
#[path = "staged_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "staged_indep_tests.rs"]
mod indep_tests;

#[cfg(test)]
#[path = "staged_vh_idle_indep_tests.rs"]
mod vh_idle_indep_tests;
