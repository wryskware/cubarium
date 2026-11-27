//! **Map editor checkpoint 2: the check worker** (`design/handoffs/map-editor-2-contract-2026-10-24.md`
//! §2, §6 items 2 and 5; plan §5). The founding's checks, run off the loop on frozen
//! snapshots and shown as rows tagged with the revisions they were read at.
//!
//! - **Scheduling** happens at the loop's command point ([`Loop::map_life_poll`]):
//!   [`EditorChecks::schedule`] watches the editor's revisions. The quick tier runs
//!   `checks_debounce_ms` after the last change; the background tier
//!   `checks_background_debounce_ms` after it, or at once on [`Session::map_checks_run`].
//!   A revision change cancels a background run in flight and restarts its debounce.
//! - **One run at a time**, each on its own thread, holding its own [`EditorSnapshot`] (the
//!   loop takes it, so a snapshot is never taken while another is building). A request that
//!   arrives meanwhile waits as the single pending request.
//! - **Rows**: a run's rows replace that tier's rows from earlier runs as it posts them. A row
//!   whose revisions are not the editor's current ones is kept and marked `current: false`.
//!   Water ticks change no revision, so rows say `as_of_tick` instead.
//! - **Cancel** sets the run's flag, which the checks' watcher reads as `go_on`; rows posted
//!   before it stay.
//!
//! Nothing is shared mutably across threads but the editor's state behind its lock, which
//! a run takes only to post a row or report progress, never while a check runs.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::found::LayerConfig;
use cubarium_voxel_sim::found::checks::{self, CheckRow, CheckWatch, EditorLifeConfig, Group, Tier};
use cubarium_voxel_sim::habitat::FoundingWatch;
use serde_json::{Value, json};

use super::{Editor, EditorSnapshot, Revisions, lock};

/// Run ids are unique across editors, so a run whose editor was cleared never matches a
/// newer one.
static NEXT_RUN: AtomicU64 = AtomicU64::new(1);

/// A new run id.
pub(crate) fn next_run() -> u64 {
    NEXT_RUN.fetch_add(1, Ordering::Relaxed)
}

/// [`EditorChecks::rev`] values: unique across editors, so a cleared editor's never repeats.
static NEXT_REV: AtomicU64 = AtomicU64::new(1);

fn next_rev() -> u64 {
    NEXT_REV.fetch_add(1, Ordering::Relaxed)
}

/// A row, tagged with what it was read at.
#[derive(Clone, Debug)]
pub(crate) struct Tagged {
    pub(crate) row: CheckRow,
    pub(crate) revisions: Revisions,
    pub(crate) tick: u64,
    /// The run that posted it (0 for an operation's rows).
    pub(crate) run: u64,
    /// Its place among its check's rows in that run, for an id when it has no subject.
    pub(crate) index: usize,
}

impl Tagged {
    /// `"<check>:<subject or index>"`: stable across runs of the same check.
    fn id(&self) -> String {
        if self.row.check == "removed_by_edit" && let Some(id) = self.row.subject.as_ref().and_then(|s| s.editor_id) { return format!("removed_by_edit:txn{id}"); }
        let subject = self.row.subject.as_ref().and_then(|s| {
            s.editor_id.map(|id| id.to_string()).or_else(|| s.lineage.clone()).or_else(|| s.species.clone())
        });
        format!("{}:{}", self.row.check, subject.unwrap_or_else(|| self.index.to_string()))
    }

    pub(crate) fn value(&self, now: Revisions) -> Value {
        let mut v = json!({
            "id": self.id(),
            "tier": self.row.tier.name(),
            "check": self.row.check,
            "group": self.row.group.name(),
            "message": self.row.message,
            "revisions": self.revisions.value(),
            "as_of_tick": self.tick,
            "current": self.revisions == now,
        });
        if let Some(at) = self.row.at {
            v["at"] = json!(at);
        }
        if let Some(s) = &self.row.subject {
            let mut o = serde_json::Map::new();
            if let Some(id) = s.editor_id {
                o.insert("editor_id".into(), json!(id));
            }
            if let Some(l) = &s.lineage {
                o.insert("lineage".into(), json!(l));
            }
            if let Some(sp) = &s.species {
                o.insert("species".into(), json!(sp));
            }
            v["subject"] = Value::Object(o);
        }
        v
    }
}

/// The run in flight.
pub(crate) struct Running {
    pub(crate) tier: Tier,
    pub(crate) run: u64,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) revisions: Revisions,
    pub(crate) handle: Option<JoinHandle<()>>,
}

/// One tier's last run.
#[derive(Clone, Debug, Default)]
pub(crate) struct TierState {
    /// `idle`, `running`, `done`, `cancelled` or `failed`.
    pub(crate) state: &'static str,
    pub(crate) run: u64,
    pub(crate) as_of_tick: Option<u64>,
    pub(crate) progress: f64,
    pub(crate) phase: String,
    pub(crate) label: String,
    pub(crate) error: Option<String>,
    /// The revisions its last finished (or cancelled) run read: a tier is not run again for them.
    pub(crate) done_for: Option<Revisions>,
}

/// **The editor's checks** (`Editor.checks`).
pub(crate) struct EditorChecks {
    pub(crate) config: EditorLifeConfig,
    pub(crate) route_cache: Option<checks::RouteCache>,
    /// The revisions last seen, and when they last changed.
    pub(crate) seen: Option<Revisions>,
    pub(crate) changed_at: Instant,
    pub(crate) quick: TierState,
    pub(crate) background: TierState,
    /// The tiers' rows.
    rows: Vec<Tagged>,
    /// The editor operations' rows (Populate, re-apply), replaced by the next of the same check
    /// (changed elsewhere only through [`EditorChecks::op_rows_mut`]).
    op_rows: Vec<Tagged>,
    /// **What `map_checks()` reports moved** (its rows or a tier's state): a fresh number from
    /// [`next_rev`] at every change, so it never repeats across editor clears.
    /// `map_state().checks.rev`: the editor fetches the rows only when it (or the revisions,
    /// which set the rows' `current`) changes.
    rev: u64,
    pub(crate) running: Option<Running>,
    /// "Run checks" waits for the run in flight: the single pending request, with the id its
    /// run will have.
    pub(crate) manual: Option<u64>,
    /// A finished run's thread, joined at the next command point.
    pub(crate) finished: Vec<JoinHandle<()>>,
}

impl Default for EditorChecks {
    fn default() -> Self {
        Self {
            config: EditorLifeConfig::default(),
            route_cache: None,
            seen: None,
            changed_at: Instant::now(),
            quick: TierState { state: "idle", ..TierState::default() },
            background: TierState { state: "idle", ..TierState::default() },
            rows: Vec::new(),
            op_rows: Vec::new(),
            rev: next_rev(),
            running: None,
            manual: None,
            finished: Vec::new(),
        }
    }
}

impl Drop for EditorChecks {
    /// A cleared editor stops its run: the run's posts no longer find it.
    fn drop(&mut self) {
        if let Some(r) = &self.running {
            r.cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl EditorChecks {
    /// Something `map_checks()` reports changed.
    fn touch(&mut self) {
        self.rev = next_rev();
    }

    /// The operations' rows, to change: counts as a change of what `map_checks()` reports.
    pub(crate) fn op_rows_mut(&mut self) -> &mut Vec<Tagged> {
        self.touch();
        &mut self.op_rows
    }

    fn tier(&mut self, tier: Tier) -> &mut TierState {
        self.touch();
        match tier {
            Tier::Quick => &mut self.quick,
            Tier::Background => &mut self.background,
        }
    }

    /// **What to start now**, at a command point with the editor's `revisions`: a revision
    /// change cancels a background run in flight and restarts the debounces; with no run in
    /// flight, the quick tier once `checks_debounce_ms` have passed since the change, then a
    /// pending "Run checks", then the background tier once `checks_background_debounce_ms`
    /// have. Each tier runs once per revisions (a cancelled background run is not restarted
    /// by itself until the revisions change again).
    pub(crate) fn schedule(&mut self, revisions: Revisions, now: Instant) -> Option<(Tier, Option<u64>)> {
        if self.seen != Some(revisions) {
            self.seen = Some(revisions);
            self.changed_at = now;
            if let Some(r) = self.running.as_ref().filter(|r| r.tier == Tier::Background) {
                r.cancel.store(true, Ordering::SeqCst);
            }
        }
        if self.running.is_some() {
            return None;
        }
        let quiet = now.saturating_duration_since(self.changed_at);
        if self.quick.done_for != Some(revisions) && quiet >= Duration::from_millis(self.config.checks_debounce_ms) {
            return Some((Tier::Quick, None));
        }
        if let Some(run) = self.manual.take() {
            return Some((Tier::Background, Some(run)));
        }
        if self.background.done_for != Some(revisions)
            && quiet >= Duration::from_millis(self.config.checks_background_debounce_ms)
        {
            return Some((Tier::Background, None));
        }
        None
    }

    /// A run of `tier` begins on a snapshot at `revisions`: its id and stop flag.
    pub(crate) fn begin(&mut self, tier: Tier, revisions: Revisions, run: Option<u64>) -> (u64, Arc<AtomicBool>) {
        let run = run.unwrap_or_else(next_run);
        let cancel = Arc::new(AtomicBool::new(false));
        self.running = Some(Running { tier, run, cancel: cancel.clone(), revisions, handle: None });
        let t = self.tier(tier);
        *t = TierState { state: "running", run, done_for: t.done_for, ..TierState::default() };
        if tier == Tier::Background {
            t.label = "Starting".into();
        }
        (run, cancel)
    }

    fn current(&self, run: u64) -> bool {
        self.running.as_ref().is_some_and(|r| r.run == run)
    }

    /// Run `run` posts a row: the tier's rows of earlier runs go, then this one is kept.
    pub(crate) fn post(&mut self, run: u64, mut row: CheckRow, revisions: Revisions, tick: u64) {
        if !self.current(run) {
            return;
        }
        row.message = checks::row_message(&row.message);
        self.touch();
        let tier = row.tier;
        self.rows.retain(|t| t.row.tier != tier || t.run == run);
        let index = self.rows.iter().filter(|t| t.run == run && t.row.check == row.check).count();
        self.rows.push(Tagged { row, revisions, tick, run, index });
    }

    /// Run `run` ended: `Ok` done, `Err(None)` cancelled, `Err(Some(why))` failed.
    pub(crate) fn finish(&mut self, run: u64, result: Result<(), Option<String>>, tick: u64) {
        let Some(r) = self.running.take_if(|r| r.run == run) else { return };
        if let Some(h) = r.handle {
            self.finished.push(h);
        }
        let tier = r.tier;
        if result.is_ok() {
            // A run that found nothing still replaces what earlier runs said.
            self.rows.retain(|t| t.row.tier != tier || t.run == run);
        }
        let t = self.tier(tier);
        t.as_of_tick = Some(tick);
        match result {
            Ok(()) => {
                t.state = "done";
                t.progress = 1.0;
                t.label = "Done".into();
                t.done_for = Some(r.revisions);
            }
            Err(None) => {
                t.state = "cancelled";
                t.label = "Cancelled".into();
                // Not run again by itself at these revisions: a revision change (which is what
                // cancels a run by itself) or "Run checks" starts the next.
                t.done_for = Some(r.revisions);
            }
            Err(Some(why)) => {
                t.state = "failed";
                t.label = "Failed".into();
                t.error = Some(why);
                t.done_for = Some(r.revisions);
            }
        }
    }

    /// The background run's progress, from its watcher.
    pub(crate) fn progress(&mut self, run: u64, name: &str, k: usize, of: usize) {
        if !self.current(run) {
            return;
        }
        self.touch();
        let t = &mut self.background;
        t.progress = k as f64 / of.max(1) as f64;
        t.phase = name.into();
        t.label = label(name).into();
    }

    /// An editor operation's rows for `check` (Populate, re-apply), replacing its last ones.
    pub(crate) fn set_op_rows(&mut self, check: &str, rows: Vec<CheckRow>, revisions: Revisions, tick: u64) {
        self.touch();
        self.op_rows.retain(|t| t.row.check != check);
        for (index, mut row) in rows.into_iter().enumerate() {
            row.message = checks::row_message(&row.message);
            self.op_rows.push(Tagged { row, revisions, tick, run: 0, index });
        }
    }

    /// `map_checks()` (contract §2).
    pub(crate) fn value(&self, now: Revisions) -> Value {
        let rows: Vec<Value> = self.op_rows.iter().chain(&self.rows).map(|t| t.value(now)).collect();
        let b = &self.background;
        json!({
            "revisions": now.value(),
            "quick": {"state": self.quick.state, "as_of_tick": self.quick.as_of_tick},
            "background": {"state": b.state, "run": b.run, "progress": b.progress, "phase": b.phase,
                "label": b.label, "error": b.error, "as_of_tick": b.as_of_tick},
            "rows": rows,
        })
    }

    /// `map_state().checks` (contract §2): counts by group, and the background run.
    pub(crate) fn summary(&self) -> Value {
        let count = |g: Group| self.op_rows.iter().chain(&self.rows).filter(|t| t.row.group == g).count();
        let running = self.running.is_some();
        let b = &self.background;
        json!({"errors": count(Group::Errors), "expectations": count(Group::Expectations),
            "removed": count(Group::Removed), "running": running, "rev": self.rev,
            "progress": if b.state == "running" { b.progress } else { 0.0 }, "label": b.label})
    }

    /// Join the threads of runs that ended.
    pub(crate) fn reap(&mut self) -> Vec<JoinHandle<()>> {
        std::mem::take(&mut self.finished)
    }
}

/// A check's progress label.
fn label(check: &str) -> &'static str {
    match check {
        "walk_route" => "Checking the walk route",
        "dark_food" => "Checking dark food habitat",
        "terrain_food" => "Checking terrain food",
        "founding_faces" => "Checking founding faces",
        "dens" => "Checking dens",
        "acceptance" => "Judging the life placed",
        _ => "Checking",
    }
}

/// The background run's watcher: progress into the editor, `go_on` off the run's flag.
struct Watch {
    editor: Arc<std::sync::Mutex<Editor>>,
    run: u64,
    cancel: Arc<AtomicBool>,
}

impl FoundingWatch for Watch {
    fn go_on(&self) -> bool {
        !self.cancel.load(Ordering::SeqCst)
    }
}

impl CheckWatch for Watch {
    fn check(&self, name: &str, k: usize, of: usize) {
        lock(&self.editor).checks.progress(self.run, name, k, of);
    }
}

/// What a run reads besides its snapshot.
pub(crate) struct RunInputs {
    pub(crate) layers: Option<LayerConfig>,
    pub(crate) counts: [usize; Founder::COUNT],
    pub(crate) intent: cubarium_voxel_sim::found::intent::PopulationIntent,
}

/// **One run**, on its own thread: `tier` on `snap`, rows posted into `editor` as they come.
pub(crate) fn spawn(
    editor: Arc<std::sync::Mutex<Editor>>,
    tier: Tier,
    run: u64,
    cancel: Arc<AtomicBool>,
    snap: EditorSnapshot,
    inputs: RunInputs,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name(format!("cubarium-checks-{}", tier.name())).spawn(move || {
        let (revisions, tick) = (snap.revisions, snap.tick);
        let post = |row: CheckRow| lock(&editor).checks.post(run, row, revisions, tick);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match tier {
            Tier::Quick => {
                for row in checks::quick(&snap.world) {
                    post(row);
                }
                Ok(())
            }
            Tier::Background => {
                let Some(layers) = inputs.layers.as_ref() else {
                    return Err(Some("map_layers: the editor map has no layer config".to_string()));
                };
                let watch = Watch { editor: editor.clone(), run, cancel: cancel.clone() };
                let mut cache = checks::background_cached(&snap.world, &snap.flora, &snap.fauna, layers, inputs.counts, &inputs.intent, &watch, &mut |r| post(r)).map_err(|_| None)?;
                cache.t = revisions.t;
                cache.water = revisions.water;
                let mut e = lock(&editor);
                if e.checks.current(run) && !cancel.load(Ordering::SeqCst) {
                    e.checks.op_rows.retain(|r| r.row.check != "route_pending");
                    e.checks.route_cache = Some(cache);
                }
                Ok(())
            }
        }));
        let result = result.unwrap_or_else(|_| Err(Some("map_checks: a check failed".into())));
        let result = if cancel.load(Ordering::SeqCst) && result.is_ok() && tier == Tier::Background { Err(None) } else { result };
        lock(&editor).checks.finish(run, result, tick);
    })
}

#[cfg(test)]
#[path = "map_checks_tests.rs"]
mod tests;
