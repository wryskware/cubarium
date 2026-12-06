//! **Map editor checkpoint 2: life on the editor map** (`design/handoffs/map-editor-2-contract-2026-10-24.md`
//! §2, §4; plan §4). Automatic Populate frozen into authored intent, re-applying the intent,
//! the life mode, and the loop's command-point work for life and the checks
//! ([`Loop::map_life_poll`]).
//!
//! **How a result reaches the world.** Populate and re-apply run on a worker thread on an
//! [`EditorSnapshot`]. The worker leaves its result in `Editor.life` and the loop commits it
//! at its next command point: if the terrain, the water intent or the water epoch moved since
//! the snapshot (`t`, `w`, `water`), the result is dropped with `map_stale`; otherwise it
//! replaces the editor world ([`Loop::install_editor_world`]). Water is paused while either
//! works, so the snapshot's water is the water it is installed over.
//!
//! **Re-apply by itself.** When the editor's water steps (stage `live` or `stale`), its layers
//! are empty and the intent has entries, the loop starts a re-apply: after a Rebuild (which
//! hands the layers back empty) and after a load whose water is live. Once per layers
//! epoch, so a re-apply that every entry refuses is not retried until the map changes.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use cubarium_voxel_sim::found::checks::{CheckRow, Group, Subject, Tier};
use cubarium_voxel_sim::found::intent::{self, AnimalAt, Mode, PopulationIntent, Refusal, RuntimeId};
use cubarium_voxel_sim::found::{self, Population, TerrainFounding};
use cubarium_voxel_sim::habitat::{FoundingPhase, FoundingWatch};

use super::map_checks::{self, RunInputs};
use super::*;

/// **The editor's life** (`Editor.life`).
#[derive(Default)]
pub(crate) struct EditorLife {
    pub(crate) intent: PopulationIntent,
    /// The intent is on the editor world (Populate or a re-apply placed it since the last
    /// install of new terrain or water).
    pub(crate) applied: bool,
    /// The last re-apply's refusals and approximate placements.
    pub(crate) refused: Vec<Refusal>,
    pub(crate) approximate: usize,
    /// Editor IDs to the runtime IDs of the last re-apply; never saved.
    pub(crate) ids: BTreeMap<u64, RuntimeId>,
    /// Entries a whole-map replace removed.
    pub(crate) removed: usize,
    pub(crate) layers_epoch: u64,
    pub(crate) cover_stroke: Option<(i64,u64)>,
    pub(crate) removed_rows: std::collections::VecDeque<(u64, CheckRow)>,
    /// A worker's result, waiting for the loop's command point.
    commit: Option<Box<Commit>>,
    /// The automatic re-apply in flight, and the terrain revision it was last started for.
    pub(crate) auto: Option<Arc<AtomicBool>>,
    pub(crate) auto_for_epoch: Option<u64>,
    /// Worker threads that ended, joined at the next command point.
    finished: Vec<JoinHandle<()>>,
}

enum Kind {
    Populate { frozen: intent::Frozen, refused: Vec<Refusal>, approximate: usize, expectations: Vec<CheckRow> },
    Apply { refused: Vec<Refusal>, approximate: usize, ids: BTreeMap<u64, RuntimeId> },
}

/// A worker's result for the loop to commit.
struct Commit {
    kind: Kind,
    world: World,
    flora: Flora,
    fauna: Fauna,
    snap: Revisions,
    tick: u64,
    /// The editor operation it belongs to; `None` for the automatic re-apply.
    job: Option<MapJob>,
    auto: Option<Arc<AtomicBool>>,
    reply: Option<Sender<Result<Value, String>>>,
    was: RunWas,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PopulateSpec {
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    fill: bool,
    counts: Option<BTreeMap<String, usize>>,
    tries: Option<usize>,
}

/// `map_state().life` (contract §2).
pub(crate) fn state_value(e: &Editor) -> Value {
    let l = &e.life;
    let mut value = json!({"mode": l.intent.mode.name(), "applied": l.applied, "entries": l.intent.entries(),
        "refused": l.refused.len(), "approximate": l.approximate, "removed": l.removed,
        "waiting_for_water": l.intent.placeable() > 0 && !e.water.stage.steps()});
    if let (Some(v), Some(hand)) = (value.as_object_mut(), super::map_hand::life_state(e).as_object()) { v.extend(hand.clone()); }
    value
}

/// Keep the map document's `population_intent` and `P#` in step with the intent, so a save
/// writes what the editor holds. Absent when the mode is `none` with no entries (§4).
pub(crate) fn sync_meta(e: &mut Editor) {
    let intent = &e.life.intent;
    let present = intent.mode != Mode::None || intent.has_entries();
    let (value, digest) = if present {
        (serde_json::to_value(intent).ok(), Some(intent::digest(intent)))
    } else {
        (None, None)
    };
    if let Some(c) = e.current.as_mut() {
        c.meta.population_intent = value;
        c.meta.population_digest = digest;
        c.meta.refresh_keys();
    }
}

/// **A new map was installed** (blank, generate, load): the intent is the map's own
/// (`population_intent`, its `P#` checked), nothing of it is on the world yet. With
/// `removed_by_edit` (a whole-map replace that keeps the water, §1), the old entries are
/// counted as removed by the edit, with a row saying so.
pub(crate) fn on_map_install(e: &mut Editor, removed_by_edit: bool) {
    let before = e.life.intent.entries();
    let next_id = e.life.intent.next_id;
    let layers_epoch = e.life.layers_epoch + 1;
    let read = e.current.as_ref().and_then(|c| c.meta.population_intent.clone().filter(|v| !v.is_null()).map(|v| {
        let digest = c.meta.population_digest.clone();
        intent::parse(&v).and_then(|i| match digest {
            Some(want) if !intent::matches_digest(&v, &i, &want) => Err(format!("population_digest mismatch: the map says {want}")),
            _ => Ok(i),
        })
    }));
    let mut rows = Vec::new();
    let intent = match read {
        None => PopulationIntent { next_id, ..PopulationIntent::default() },
        Some(Ok(i)) => i,
        Some(Err(why)) => {
            rows.push(CheckRow {
                tier: Tier::Quick,
                check: "population_intent".into(),
                group: Group::Errors,
                message: format!("the map's population could not be read, so it holds none: {why}"),
                at: None,
                subject: None,
            });
            PopulationIntent { next_id, ..PopulationIntent::default() }
        }
    };
    if let Some(a) = &e.life.auto {
        a.store(true, Ordering::SeqCst);
    }
    let removed = if removed_by_edit { before.plants + before.animals + before.dens + before.cover + before.extras } else { 0 };
    let rev = e.revisions;
    e.life = EditorLife {
        intent,
        layers_epoch,
        removed,
        finished: std::mem::take(&mut e.life.finished),
        ..EditorLife::default()
    };
    e.checks.op_rows_mut().clear();
    if e.life.intent.mode == Mode::Automatic && e.life.intent.has_entries() {
        e.checks.set_op_rows("population_mode_read", vec![CheckRow { tier: Tier::Quick, check: "population_mode_read".into(), group: Group::Expectations,
            message: "automatic population with entries is read as fill around the fixed entries".into(), at: None, subject: None }], rev, 0);
    }
    if removed > 0 {
        rows.push(CheckRow {
            tier: Tier::Quick,
            check: "removed_by_edit".into(),
            group: Group::Removed,
            message: format!(
                "the new terrain removed the map's life: {} plants, {} animals, {} dens, {} cover patches, {} extras",
                before.plants, before.animals, before.dens, before.cover, before.extras
            ),
            at: None,
            subject: None,
        });
    }
    e.checks.set_op_rows("population_intent", rows.iter().filter(|r| r.check == "population_intent").cloned().collect(), rev, 0);
    e.checks.set_op_rows("removed_by_edit", rows.into_iter().filter(|r| r.check == "removed_by_edit").collect(), rev, 0);
}

/// **`map_edit({op: "life_mode", mode})`** (contract §2): the map's life mode. Bumps `p`.
/// MAP-WATER's `map_edit` dispatcher routes `life_mode` here:
/// `"life_mode" => map_life::life_edit(&mut lock(&self.shared.editor), cmd)`.
#[allow(dead_code)] // until the dispatcher lands with MAP-WATER
pub(crate) fn life_edit(e: &mut Editor, cmd: &Value) -> Result<Value, String> {
    if e.current.is_none() {
        return Err("map_none: no editor map is installed".into());
    }
    let mode = cmd["mode"].as_str().and_then(Mode::parse).ok_or_else(|| {
        format!("map_spec: life_mode needs mode none, automatic or authored, not {}", cmd["mode"])
    })?;
    if e.life.intent.mode != mode {
        e.life.intent.mode = mode;
        e.revisions.p += 1;
        e.dirty = true;
        sync_meta(e);
    }
    Ok(json!({"ok": true, "mode": mode.name()}))
}

/// The layers and founder counts the editor map's run parameters give, at `voxel_m`.
/// The layers the editor's life operations place with. **Their animals are placed at
/// once** (the at-founding mode by name, ARRIVAL-2): Populate, Fill around and re-apply
/// make the map's authored life, which the author sees, the checks judge and the intent
/// freezes, and authored life counts as arrived. Arrival by capacity is for the world the
/// map founds when it is played (`found_map_into`), not for authoring it.
fn layers_for(e: &Editor, voxel_m: f64) -> Result<(LayerConfig, [usize; Founder::COUNT]), String> {
    let exec = e.exec.clone().ok_or_else(|| "map_none: no editor map is installed".to_string())?;
    let params = exec.resolve_sets(&[]).map_err(|e| format!("map_layers: {e:#}"))?;
    let mut layers = LayerConfig::new(&params, voxel_m);
    layers.fauna.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
    Ok((layers, params.fauna.founder_counts()))
}

/// Progress for an editor operation from the founding's watcher, and its stop.
struct LifeWatch<'a> {
    job: Option<&'a MapJob>,
    cancel: Arc<AtomicBool>,
    /// Entries to place (re-apply), for a bar through them.
    total: usize,
}

impl FoundingWatch for LifeWatch<'_> {
    fn attempt(&self, k: usize, of: usize, _seed: u64) {
        if let Some(job) = self.job {
            let _ = job.progress(0.1, &format!("{} (try {} of {of})", crate::founding::phase_label("placing"), k + 1));
        }
    }

    fn progress(&self, phase: FoundingPhase, ticks: u32) {
        let Some(job) = self.job else { return };
        let at = if self.total > 0 {
            0.1 + 0.8 * (f64::from(ticks) / self.total as f64).min(1.0)
        } else {
            crate::founding::progress_of(phase, ticks, 1)
        };
        let _ = job.progress(at, crate::founding::phase_label(phase.name()));
    }

    fn accepting(&self) {
        if let Some(job) = self.job {
            let _ = job.progress(0.92, "Judging the habitat");
        }
    }

    fn go_on(&self) -> bool {
        !self.cancel.load(Ordering::SeqCst)
    }
}

/// An operation failed before its commit: the editor's op state, the water's run, a reply.
fn fail(job: &MapJob, was: RunWas, error: String, reply: &Sender<Result<Value, String>>, value: Option<Value>) {
    let mut e = lock(&job.editor);
    if e.id == job.id {
        e.state = "failed";
        e.error = Some(error.clone());
        e.label = if error.starts_with("map_cancelled") { "Cancelled".into() } else { "Failed".into() };
        e.restore_run(was);
    }
    drop(e);
    let _ = reply.send(match value {
        Some(v) => Ok(v),
        None => Err(error),
    });
}

/// Rows for refused entries, each naming its entry and where it was asked for.
fn refusal_rows(intent: &PopulationIntent, refused: &[Refusal]) -> Vec<CheckRow> {
    let centre = |[x, y, z]: [u32; 3]| [f64::from(x) + 0.5, f64::from(y) + 1.0, f64::from(z) + 0.5];
    refused
        .iter()
        .map(|r| {
            let mut subject = Subject { editor_id: Some(r.id), ..Subject::default() };
            let mut at = None;
            if let Some(p) = intent.plants.iter().find(|p| p.id == r.id) {
                subject.species = Some(p.species.clone());
                at = Some(centre(p.face));
            } else if let Some(c) = intent.cover.iter().find(|c| c.id == r.id) {
                subject.species = Some(c.species.clone());
                at = c.faces.first().copied().map(centre);
            } else if let Some(d) = intent.dens.iter().find(|d| d.id == r.id) {
                subject.lineage = Some(d.lineage.clone());
                at = Some(centre(d.face));
            } else if let Some(a) = intent.animals.iter().find(|a| a.id == r.id) {
                subject.lineage = Some(a.lineage.clone());
                if let AnimalAt::Face(f) = a.at {
                    at = Some(centre(f));
                }
            }
            CheckRow {
                tier: Tier::Quick,
                check: "placement_refused".into(),
                group: Group::Errors,
                message: format!("{} {} was refused: {}", r.kind, r.id, r.reason),
                at,
                subject: Some(subject),
            }
        })
        .collect()
}

impl Session {
    /// **Populate** (contract §2): the founding table placed on the editor's water and frozen
    /// into authored intent. Needs water (`map_dry`) and, over an intent that has entries,
    /// `replace: true` (`map_populated`). Op `"populate"`.
    pub fn map_populate(&self, spec: &Value) -> u64 {
        let spec: PopulateSpec = match serde_json::from_value(spec.clone()) {
            Ok(s) => s,
            Err(e) => return self.tickets().ready(Err(format!("map_spec: {e}"))),
        };
        if let Some(bad) = spec.counts.iter().flat_map(|c| c.keys()).find(|k| intent::lineage(k).is_none()) {
            return self.tickets().ready(Err(format!("map_spec: unknown lineage `{bad}` in counts")));
        }
        {
            let e = lock(&self.editor);
            let refusal = if e.current.is_none() {
                Some("map_none: no editor map is installed")
            } else if !e.water.stage.steps() {
                Some("map_dry: Populate places life on the map's water; add water first")
            } else if spec.fill && spec.replace {
                Some("map_spec: choose fill or replace")
            } else if e.life.intent.has_entries() && !spec.replace && !spec.fill {
                Some("map_populated: the map already has life; choose fill around or replace")
            } else {
                None
            };
            if let Some(why) = refusal {
                return self.tickets().ready(Err(why.into()));
            }
        }
        let job = match self.begin_map("populate") {
            Ok(job) => job,
            Err(error) => return self.tickets().ready(Err(error)),
        };
        let was = lock(&self.editor).pause_water_for("populate");
        #[cfg(test)]
        let accept = self.accept;
        #[cfg(not(test))]
        let accept: Option<fn(&cubarium_voxel_sim::habitat::Seeded) -> bool> = None;
        self.life_worker(job, was, move |job, to_sim| populate(job, to_sim, spec, accept))
    }

    /// **Re-apply the intent** on the editor world (contract §2), through the real placement
    /// checks. Op `"apply_life"`.
    pub fn map_life_apply(&self) -> u64 {
        {
            let e = lock(&self.editor);
            let refusal = if e.current.is_none() {
                Some("map_none: no editor map is installed")
            } else if !e.water.stage.steps() {
                Some("map_dry: the map's life is not applied until water is added")
            } else {
                None
            };
            if let Some(why) = refusal {
                return self.tickets().ready(Err(why.into()));
            }
        }
        let job = match self.begin_map("apply_life") {
            Ok(job) => job,
            Err(error) => return self.tickets().ready(Err(error)),
        };
        let was = lock(&self.editor).pause_water_for("apply_life");
        self.life_worker(job, was, |job, to_sim| {
            job.progress(0.05, "Reading the editor world").map_err(|e| (e, None))?;
            let snap = take_snapshot(to_sim).map_err(|e| (e, None))?;
            let intent = lock(&job.editor).life.intent.clone();
            apply_on(snap, intent, Some(job), job.cancel.clone())
        })
    }

    /// **"Run checks"** (contract §2): the background tier at once, replacing a background
    /// run in flight. `{ok, run}` at once.
    pub fn map_checks_run(&self) -> u64 {
        let mut e = lock(&self.editor);
        if e.current.is_none() {
            drop(e);
            return self.tickets().ready(Err("map_none: no editor map is installed".into()));
        }
        let run = e.checks.manual.unwrap_or_else(map_checks::next_run);
        e.checks.manual = Some(run);
        if let Some(r) = e.checks.running.as_ref().filter(|r| r.tier == Tier::Background) {
            r.cancel.store(true, Ordering::SeqCst);
        }
        drop(e);
        self.tickets().ready(Ok(json!({"ok": true, "run": run})))
    }

    /// Cancel the background run in flight and any pending "Run checks"; rows already posted stay.
    pub fn map_checks_cancel(&self) {
        let mut e = lock(&self.editor);
        e.checks.manual = None;
        if let Some(r) = e.checks.running.as_ref().filter(|r| r.tier == Tier::Background) {
            r.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// The check rows and both tiers' state (contract §2); never waits on a run.
    pub fn map_checks(&self) -> Value {
        let e = lock(&self.editor);
        e.checks.value(e.revisions)
    }

    /// The frame's read of [`Session::map_checks`]: `None`, without waiting, while another
    /// holder has the editor. Its caller fetches only when `map_state().checks.rev` (or the
    /// revisions) moved since the rows it holds.
    pub fn map_checks_try(&self) -> Option<Value> {
        super::try_lock(&self.editor).map(|e| e.checks.value(e.revisions))
    }

    /// A life operation's worker: `work` makes a [`Commit`] the loop installs, or fails the op.
    fn life_worker(
        &self,
        job: MapJob,
        was: RunWas,
        work: impl FnOnce(&MapJob, &Sender<ToSim>) -> Result<Commit, (String, Option<Value>)> + Send + 'static,
    ) -> u64 {
        let (reply, rx) = mpsc::channel();
        let ticket = self.tickets().wait(Source::Map(rx));
        let to_sim = self.to_sim.clone();
        let busy = Busy::start(&self.workers);
        let fallback = (reply.clone(), job.editor.clone(), job.id, job.cancel.clone());
        let handle = std::thread::Builder::new().name("cubarium-map-life".into()).spawn(move || {
            let _busy = busy;
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&job, &to_sim)))
                .unwrap_or_else(|_| Err(("map_life: the operation failed".into(), None)));
            match made {
                Ok(mut commit) => {
                    commit.job = Some(job);
                    commit.reply = Some(reply);
                    commit.was = was;
                    let editor = commit.job.as_ref().map(|j| j.editor.clone()).expect("just set");
                    lock(&editor).life.commit = Some(Box::new(commit));
                }
                Err((error, value)) => fail(&job, was, error, &reply, value),
            }
        });
        match handle {
            Ok(h) => self.threads.track(h),
            Err(e) => {
                let (reply, editor, id, cancel) = fallback;
                let job = MapJob { id, cancel, editor };
                fail(&job, was, format!("map_worker: {e}"), &reply, None);
            }
        }
        ticket
    }
}

/// Populate's work on the worker thread.
fn populate(
    job: &MapJob,
    to_sim: &Sender<ToSim>,
    spec: PopulateSpec,
    accept: Option<fn(&cubarium_voxel_sim::habitat::Seeded) -> bool>,
) -> Result<Commit, (String, Option<Value>)> {
    let plain = |e: String| (e, None);
    job.progress(0.05, "Reading the editor world").map_err(plain)?;
    let snap = take_snapshot(to_sim).map_err(plain)?;
    let prepared = snap.prepared.clone().ok_or_else(|| plain("map_dry: Populate needs the map's prepared water".into()))?;
    let (layers, mut counts, tries, next_id) = {
        let e = lock(&job.editor);
        let (layers, counts) = layers_for(&e, snap.world.config().voxel_m).map_err(plain)?;
        (layers, counts, spec.tries.unwrap_or(e.checks.config.populate_tries).max(1), e.life.intent.next_id)
    };
    for (name, n) in spec.counts.iter().flatten() {
        counts[intent::lineage(name).expect("checked").index()] = *n;
    }
    let watch = LifeWatch { job: Some(job), cancel: job.cancel.clone(), total: 0 };
    let fixed = lock(&job.editor).life.intent.clone();
    let population = if spec.fill { Population::Around(Box::new(fixed.clone())) } else { Population::Automatic };
    let founded = found::place_life_judged(
        &snap.world,
        &prepared,
        &population,
        &layers,
        counts,
        tries,
        &watch,
        |s: &cubarium_voxel_sim::habitat::Seeded| {
            let verdict = if spec.fill { s.fill_acceptance() } else { &s.acceptance };
            accept.map_or(verdict.accepted, |f| f(s))
        },
    );
    let f = match founded {
        TerrainFounding::Founded(f) => f,
        TerrainFounding::Cancelled => return Err(plain("map_cancelled: operation cancelled".into())),
        TerrainFounding::Refused(why) => {
            let rows = why
                .iter()
                .enumerate()
                .map(|(k, w)| CheckRow {
                    tier: Tier::Quick,
                    check: "populate_refused".into(),
                    group: Group::Errors,
                    message: cubarium_voxel_sim::found::checks::row_message(format!("Populate try {} of {} was refused: {w}", k + 1, why.len())),
                    at: None,
                    subject: None,
                })
                .collect();
            lock(&job.editor).checks.set_op_rows("populate_refused", rows, snap.revisions, snap.tick);
            // The reply's text reaches the editor's status line: display names, never lineage codes.
            let why: Vec<String> = why.iter().map(|w| cubarium_voxel_sim::found::checks::row_message(w)).collect();
            let error = format!("map_populate_refused: every placement try was refused ({})", why.join(" | "));
            return Err((error.clone(), Some(json!({"error": error, "refused": why}))));
        }
        TerrainFounding::Rejected(r) => {
            let row = CheckRow {
                tier: Tier::Quick,
                check: "populate_refused".into(),
                group: Group::Errors,
                message: cubarium_voxel_sim::found::checks::row_message(format!("Populate: the founding refused this terrain: {r}")),
                at: None,
                subject: None,
            };
            lock(&job.editor).checks.set_op_rows("populate_refused", vec![row], snap.revisions, snap.tick);
            let error = cubarium_voxel_sim::found::checks::row_message(format!("map_populate_rejected: {r}"));
            return Err((error.clone(), Some(json!({"error": error, "rejection": r}))));
        }
    };
    job.progress(0.95, "Freezing the life into the map").map_err(plain)?;
    let mut next = next_id;
    let mut frozen = if spec.fill { intent::freeze_around(&f.world, &f.flora, &f.fauna, &fixed, &f.placed.ids, &mut next) }
        else { intent::freeze(&f.world, &f.flora, &f.fauna, &mut next) };
    let intent = &mut frozen.intent;
    intent.counts = Some(Founder::ALL.iter().filter(|l| counts[l.index()] > 0).map(|l| (l.name().to_string(), counts[l.index()])).collect());
    intent.source = Some(intent::Source {
        placement_seed: f.placement_seed,
        terrain_digest: Some(snap.meta.terrain_digest.clone()).filter(|d| !d.is_empty()),
        water_digest: snap.meta.water_digest.clone(),
        tick: snap.tick,
    });
    let expectations = f.seeded.fill_verdict.map(|v| v.expectations).unwrap_or_default();
    let found::FoundedTerrain { world, flora, fauna, placed, .. } = *f;
    Ok(Commit {
        kind: Kind::Populate { frozen, refused: placed.refused, approximate: placed.approximate, expectations },
        world,
        flora,
        fauna,
        snap: snap.revisions,
        tick: snap.tick,
        job: None,
        auto: None,
        reply: None,
        was: RunWas { running: false },
    })
}

/// Re-apply `intent` on a snapshot (an operation's worker, or the automatic re-apply's).
fn apply_on(
    snap: EditorSnapshot,
    intent: PopulationIntent,
    job: Option<&MapJob>,
    cancel: Arc<AtomicBool>,
) -> Result<Commit, (String, Option<Value>)> {
    let editor = job.map(|j| j.editor.clone());
    let layers = match &editor {
        Some(ed) => layers_for(&lock(ed), snap.world.config().voxel_m),
        None => Err("map_layers: no editor".into()),
    };
    apply_with(snap, intent, job, cancel, layers.map(|(l, _)| l))
}

fn apply_with(
    snap: EditorSnapshot,
    intent: PopulationIntent,
    job: Option<&MapJob>,
    cancel: Arc<AtomicBool>,
    layers: Result<LayerConfig, String>,
) -> Result<Commit, (String, Option<Value>)> {
    let layers = layers.map_err(|e| (e, None))?;
    let watch = LifeWatch { job, cancel, total: intent.placeable().max(1) };
    let applied = intent::apply(snap.world, &layers, &intent, &watch)
        .map_err(|_| ("map_cancelled: operation cancelled".to_string(), None))?;
    Ok(Commit {
        kind: Kind::Apply { refused: applied.refused, approximate: applied.approximate, ids: applied.ids },
        world: applied.world,
        flora: applied.flora,
        fauna: applied.fauna,
        snap: snap.revisions,
        tick: snap.tick,
        job: None,
        auto: None,
        reply: None,
        was: RunWas { running: false },
    })
}

impl Loop {
    /// **The editor's life and checks at the command point** (called once per pass of the
    /// loop, between ticks): commit a finished Populate or re-apply, start the automatic
    /// re-apply when the water steps over empty layers, and schedule the check worker.
    pub(crate) fn map_life_poll(&mut self) {
        if !self.run.as_ref().is_some_and(|r| r.editor) {
            return;
        }
        let editor = self.shared.editor.clone();
        let (commit, finished) = {
            let mut e = lock(&editor);
            (e.life.commit.take(), std::mem::take(&mut e.life.finished))
        };
        for h in finished {
            let _ = h.join();
        }
        if let Some(c) = commit {
            self.life_commit(*c);
        }
        self.life_auto_apply(&editor);
        self.checks_poll(&editor);
    }

    fn life_commit(&mut self, c: Commit) {
        let editor = self.shared.editor.clone();
        let Commit { kind, world, flora, fauna, snap, tick, job, auto, reply, was } = c;
        let send = |r: Result<Value, String>| {
            if let Some(tx) = &reply {
                let _ = tx.send(r);
            }
        };
        let mut e = lock(&editor);
        // Still this editor's operation (an editor cleared or replaced since owns its water).
        let ours = match (&job, &auto) {
            (Some(j), _) => e.id == j.id,
            (None, Some(a)) => e.life.auto.as_ref().is_some_and(|x| Arc::ptr_eq(x, a)),
            (None, None) => true,
        };
        if !ours {
            drop(e);
            send(Err("map_cancelled: operation cancelled".into()));
            return;
        }
        if auto.is_some() {
            e.life.auto = None;
        }
        let cancelled = job.as_ref().is_some_and(|j| j.cancel.load(Ordering::SeqCst))
            || auto.as_ref().is_some_and(|a| a.load(Ordering::SeqCst));
        if cancelled {
            e.restore_run(was);
            drop(e);
            send(Err("map_cancelled: operation cancelled".into()));
            return;
        }
        let now = e.revisions;
        if (now.t, now.w, now.water) != (snap.t, snap.w, snap.water) {
            let error = "map_stale: the map's terrain or water changed while the life was placed; run it again".to_string();
            if let Some(j) = &job {
                e.state = "failed";
                e.error = Some(error.clone());
                e.label = "Out of date".into();
                let _ = j;
            }
            e.restore_run(was);
            drop(e);
            send(Err(error));
            return;
        }
        if job.is_some() {
            e.committing = true;
        }
        drop(e);
        // Contract §4: a Populate commit changes the population (`p`); a re-apply changes
        // no input, so it bumps nothing.
        let bump = match &kind {
            Kind::Populate { .. } => super::Revisions { p: 1, ..Default::default() },
            _ => super::Revisions::default(),
        };
        self.install_editor_world(world, flora, fauna, true, bump);
        let mut e = lock(&editor);
        let rev = e.revisions;
        let (value, notice) = match kind {
            Kind::Populate { frozen, refused, approximate, expectations } => {
                let placed = frozen.intent.entries();
                e.life.intent = frozen.intent;
                e.life.applied = true;
                e.life.refused = refused;
                e.life.approximate = approximate;
                e.life.ids = frozen.ids;
                e.undo.clear("Populate");
                e.life.removed_rows.clear();
                e.life.removed = 0;
                e.dirty = true;
                sync_meta(&mut e);
                e.checks.set_op_rows("populate_refused", Vec::new(), rev, tick);
                e.checks.set_op_rows("fill_acceptance", expectations, rev, tick);
                let rows = refusal_rows(&e.life.intent, &e.life.refused);
                e.checks.set_op_rows("placement_refused", rows, rev, tick);
                e.checks.set_op_rows("removed_by_edit", Vec::new(), rev, tick);
                e.checks.set_op_rows("reapplied_approximately", Vec::new(), rev, tick);
                (json!({"ok": true, "placed": placed, "life": state_value(&e)}), None)
            }
            Kind::Apply { refused, approximate, ids } => {
                let rows = refusal_rows(&e.life.intent, &refused);
                e.checks.set_op_rows("placement_refused", rows, rev, tick);
                let extras = e.life.intent.extras.len();
                let approx = (approximate + extras > 0).then(|| CheckRow {
                    tier: Tier::Quick,
                    check: "reapplied_approximately".into(),
                    group: Group::Expectations,
                    message: format!(
                        "the life was re-applied approximately: {approximate} entries at the nearest stage the editor offers, \
                         {extras} founding extras (logs, litter, film, seed banks, vines, larvae) not placed"
                    ),
                    at: None,
                    subject: None,
                });
                e.checks.set_op_rows("reapplied_approximately", approx.into_iter().collect(), rev, tick);
                let applied = ids.len();
                let refused_value: Vec<Value> =
                    refused.iter().map(|r| json!({"id": r.id, "kind": r.kind, "reason": r.reason})).collect();
                e.life.applied = true;
                e.life.refused = refused;
                e.life.approximate = approximate;
                e.life.ids = ids;
                let value = json!({"ok": true, "applied": applied, "refused": refused_value, "approximate": approximate});
                let notice = auto.is_some().then(|| value.to_string());
                (value, notice)
            }
        };
        e.life.auto_for_epoch = Some(e.life.layers_epoch);
        e.restore_run(was);
        if let Some(j) = &job
            && e.id == j.id
        {
            e.state = "ready";
            e.progress = 1.0;
            e.label = "Ready".into();
            e.error = None;
        }
        drop(e);
        if let Some(text) = notice {
            self.notice(Notice::say("map_life", text));
        }
        send(Ok(value));
    }

    /// Start the automatic re-apply when the editor's water steps, its layers are empty, the
    /// intent has entries, no operation is working, and none was started for these layers.
    fn life_auto_apply(&mut self, editor: &Arc<Mutex<Editor>>) {
        let empty = self.run.as_ref().is_some_and(|r| {
            let (_, flora, fauna) = r.sim.layers();
            flora.view().stands.is_empty() && flora.view().field.is_empty() && fauna.view().animals.is_empty()
        });
        let wanted = {
            let e = lock(editor);
            empty
                && e.state != "working"
                && e.current.is_some()
                && e.life.auto.is_none()
                && e.life.commit.is_none()
                && e.water.busy.is_none()
                && e.water.stage.steps()
                && e.life.intent.placeable() > 0
                && e.life.auto_for_epoch != Some(e.life.layers_epoch)
        };
        if !wanted {
            return;
        }
        let Ok(snap) = self.editor_snapshot() else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        let (intent, layers, was) = {
            let mut e = lock(editor);
            e.life.auto_for_epoch = Some(e.life.layers_epoch);
            e.life.auto = Some(cancel.clone());
            let layers = layers_for(&e, snap.world.config().voxel_m).map(|(l, _)| l);
            (e.life.intent.clone(), layers, e.pause_water_for("apply_life"))
        };
        let ed = editor.clone();
        let spawned = std::thread::Builder::new().name("cubarium-map-life-auto".into()).spawn(move || {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                apply_with(snap, intent, None, cancel.clone(), layers)
            }))
            .unwrap_or_else(|_| Err(("map_life: the re-apply failed".into(), None)));
            let mut e = lock(&ed);
            let ours = e.life.auto.as_ref().is_some_and(|x| Arc::ptr_eq(x, &cancel));
            match made {
                Ok(mut commit) if ours => {
                    commit.auto = Some(cancel);
                    commit.was = was;
                    e.life.commit = Some(Box::new(commit));
                }
                _ if ours => {
                    e.life.auto = None;
                    e.restore_run(was);
                }
                _ => (),
            }
        });
        let mut e = lock(editor);
        match spawned {
            Ok(h) => e.life.finished.push(h),
            Err(_) => {
                e.life.auto = None;
                e.restore_run(was);
            }
        }
    }

    /// Schedule the check worker ([`map_checks::EditorChecks::schedule`]) and start a run.
    fn checks_poll(&mut self, editor: &Arc<Mutex<Editor>>) {
        let (start, reaped) = {
            let mut e = lock(editor);
            let rev = e.revisions;
            (e.checks.schedule(rev, Instant::now()), e.checks.reap())
        };
        for h in reaped {
            let _ = h.join();
        }
        let Some((tier, run)) = start else { return };
        let snap = match self.editor_snapshot() {
            Ok(s) => s,
            Err(_) => return,
        };
        let (run, cancel, inputs) = {
            let mut e = lock(editor);
            let (layers, mut counts) = match layers_for(&e, snap.world.config().voxel_m) {
                Ok((l, c)) => (Some(l), c),
                Err(_) => (None, [0; Founder::COUNT]),
            };
            // The counts Populate was asked for, when it was: what the founding would judge.
            if e.life.intent.counts.is_some() {
                counts = [0; Founder::COUNT];
            }
            for (name, n) in e.life.intent.counts.iter().flatten() {
                if let Some(l) = intent::lineage(name) {
                    counts[l.index()] = *n;
                }
            }
            let (run, cancel) = e.checks.begin(tier, snap.revisions, run);
            (run, cancel, RunInputs { layers, counts, intent: e.life.intent.clone() })
        };
        let spawned = map_checks::spawn(editor.clone(), tier, run, cancel, snap, inputs);
        let mut e = lock(editor);
        match spawned {
            Ok(h) => match e.checks.running.as_mut().filter(|r| r.run == run) {
                Some(r) => r.handle = Some(h),
                None => e.checks.finished.push(h),
            },
            Err(why) => {
                let tick = e.checks.quick.as_of_tick.unwrap_or(0);
                e.checks.finish(run, Err(Some(format!("map_worker: {why}"))), tick);
            }
        }
    }
}

#[cfg(test)]
#[path = "map_life_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "map_2_indep_tests.rs"]
mod indep_tests;

#[cfg(test)]
#[path = "map_3_indep_tests.rs"]
mod indep3_tests;

#[cfg(test)]
#[path = "map_arrival_indep_tests.rs"]
mod arrival_indep_tests;

#[cfg(test)]
#[path = "map_brush_owed_tests.rs"]
mod brush_owed_tests;
