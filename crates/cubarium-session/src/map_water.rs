//! **Map editor checkpoint 2: live water in the editor** (`design/handoffs/map-editor-2-contract-2026-10-24.md`
//! §1). The editor's water stage, its run state and its authoring verbs: Add water and
//! Rebuild on a worker (W on a drained copy, then the authored water), the live water edits
//! at a loop command point (hose, drain, spring, outlet), the inputs that need a Rebuild
//! (water table, lake level, raised lakes), and the books.
use super::map_session::{Editor, MapJob, RunWas, lock, take_snapshot};
use super::*;
use cubarium_voxel::map::{self, AuthoredApplied, MapMeta, WaterIntent};
use cubarium_voxel::{Books, Command, RaisedLake, SpringReport, SpringSpec, SpringSupply};
use cubarium_voxel_sim::found::{LayerConfig, WaterInputs, WaterPrepared, prepare_water};
use cubarium_voxel_sim::habitat::{FoundingPhase, FoundingWatch, PreRoll};

/// The `map_edit` ops this module answers.
pub(crate) const OPS: [&str; 9] = [
    "hose",
    "drain",
    "spring",
    "outlet",
    "water_table",
    "lake_level",
    "raised_lake",
    "water_run",
    "water_step",
];

/// The editor's water stage (`map_state().water.stage`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    /// No water.
    #[default]
    Dry,
    /// Add water or Rebuild is working.
    Preparing,
    /// The water was prepared from the current water inputs.
    Live,
    /// Inputs that need a Rebuild changed since: the water is still shown and still runs.
    Stale,
}

impl Stage {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Stage::Dry => "dry",
            Stage::Preparing => "preparing",
            Stage::Live => "live",
            Stage::Stale => "stale",
        }
    }

    /// Whether the editor's water may step at this stage.
    pub(crate) fn steps(self) -> bool {
        matches!(self, Stage::Live | Stage::Stale)
    }
}

/// An authoring action's closure: the total before, what was authored, the total after.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LastAction {
    pub(crate) action: String,
    pub(crate) before_m3: f64,
    pub(crate) authored_m3: f64,
    pub(crate) after_m3: f64,
}

impl LastAction {
    pub(crate) fn value(&self) -> Value {
        let tol = 1e-9 * self.after_m3.abs().max(1.0);
        let closed = (self.before_m3 + self.authored_m3 - self.after_m3).abs() <= tol;
        json!({"action": self.action, "before_m3": self.before_m3, "authored_m3": self.authored_m3,
            "after_m3": self.after_m3, "closed": closed})
    }
}

/// The editor's water state, in [`Editor`].
#[derive(Clone)]
pub(crate) struct EditorWater {
    /// W's result for the live water, set by Add water and Rebuild (and a load).
    pub(crate) prepared: Option<Arc<WaterPrepared>>,
    pub(crate) stage: Stage,
    /// `water_run` set it running (stepped only at a stage that [`Stage::steps`]).
    pub(crate) running: bool,
    /// The operation that paused the water ([`Editor::pause_water_for`]).
    pub(crate) busy: Option<String>,
    /// The map job that set `busy`, and the stage before it.
    busy_id: u64,
    prev_stage: Stage,
    pub(crate) speed: f64,
    /// `water_step` ticks still owed.
    pub(crate) pending_steps: u32,
    books: Books,
    as_of_tick: u64,
    books_at: Option<Instant>,
    last: Option<LastAction>,
    spring: Option<SpringReport>,
    outlet: (Option<(u32, u32, u32)>, bool),
    /// Each of the document's raised lakes on the current terrain: valid, or why not.
    raised: Vec<(bool, String)>,
    /// Where the live water came from: `none`, `loaded` (water.bin) or `rebuilt` (W).
    pub(crate) water_bin: &'static str,
    hose_m3_s: f64,
    books_refresh_ms: f64,
    /// The last stroke a hose or drain named (checkpoint 3 groups its sends into one undo
    /// transaction by it).
    stroke: Option<i64>,
    /// Why the water is `stale` (checkpoint 3): `"inputs"` (an input that needs a Rebuild
    /// changed) and `"faded"` (a brush faded water). Cleared by Add water and Rebuild.
    pub(crate) stale_why: Vec<&'static str>,
}

impl Default for EditorWater {
    fn default() -> Self {
        let editor = cubarium_voxel::MapEditor::default();
        Self {
            prepared: None,
            stage: Stage::Dry,
            running: false,
            busy: None,
            busy_id: 0,
            prev_stage: Stage::Dry,
            speed: 1.0,
            pending_steps: 0,
            books: Books::default(),
            as_of_tick: 0,
            books_at: None,
            last: None,
            spring: None,
            outlet: (None, false),
            raised: Vec::new(),
            water_bin: "none",
            hose_m3_s: editor.hose_m3_s,
            books_refresh_ms: editor.books_refresh_ms,
            stroke: None,
            stale_why: Vec::new(),
        }
    }
}

impl EditorWater {
    /// `map_state().water`.
    pub(crate) fn value(&self, meta: Option<&MapMeta>) -> Value {
        let b = &self.books;
        let authored = meta
            .and_then(|m| m.water_intent.as_ref())
            .map_or(0.0, |i| i.authored.net_m3);
        let spring = self.spring.map(|s| {
            json!({"at": [s.at.0, s.at.1, s.at.2], "rate_m3_s": s.rate_m3_s, "supply": s.supply.name(),
                "supply_left_m3": s.supply_left_m3, "floor_head_m": s.floor_head_m,
                "seep_m3_s": s.seep_m3_s, "stream_m3_s": s.stream_m3_s,
                "empty": s.supply_left_m3 <= 0.0})
        });
        let inputs = meta.map_or(Value::Null, |m| {
            let lakes: Vec<Value> = m
                .resolved_config
                .raised_lakes
                .iter()
                .enumerate()
                .map(|(k, l)| {
                    let (valid, why) = self.raised.get(k).cloned().unwrap_or((true, String::new()));
                    json!({"at": l.at, "level_y": l.level_y, "sealed": l.sealed,
                        "feed_m3_per_s": l.feed_m3_per_s, "valid": valid, "why": why})
                })
                .collect();
            json!({"water_table_head_m": m.resolved_config.initial_aquifer_head_m,
                "lake_level_y": m.declarations.lake_datum_y, "raised_lakes": lakes})
        });
        // A stale stage with no reason recorded is a keep-water install's: its inputs.
        let stale_why: Vec<&str> = match self.stage {
            Stage::Stale if self.stale_why.is_empty() => vec!["inputs"],
            Stage::Stale => self.stale_why.clone(),
            _ => Vec::new(),
        };
        json!({
            "stage": self.stage.name(),
            "stale_why": stale_why,
            "running": self.running,
            "speed": self.speed,
            "tick": self.as_of_tick,
            "hose_m3_s": self.hose_m3_s,
            "books": {"total_m3": b.total_m3, "free_m3": b.free_m3, "pore_m3": b.pore_m3,
                "aquifer_m3": b.aquifer_m3, "reservoir_m3": b.reservoir_m3,
                "atmosphere_m3": b.atmosphere_m3, "cloud_m3": b.cloud_m3,
                "authored_net_m3": authored, "expected_m3": b.expected_m3,
                "residual_m3": b.residual_m3, "displaced_out_m3": b.displaced_out_m3,
                "as_of_tick": self.as_of_tick, "last": self.last.as_ref().map(LastAction::value)},
            "spring": spring,
            "outlet": {"at": self.outlet.0.map(|c| [c.0, c.1, c.2]), "open": self.outlet.1},
            "inputs": inputs,
            "water_bin": self.water_bin,
        })
    }

    fn books_value(&self) -> Value {
        serde_json::to_value(self.books).expect("books serialise")
    }

    /// The water went back to what it was before job `id` paused it (a cancel or a
    /// failure). Nothing when another operation has replaced it since.
    fn abandon(&mut self, id: u64, was: RunWas) {
        if self.busy.is_some() && self.busy_id == id {
            self.stage = self.prev_stage;
            self.busy = None;
            self.running = was.running && self.stage.steps();
        }
    }

    /// Whether the water steps on the loop's clock now.
    pub(crate) fn steps_now(&self) -> bool {
        self.busy.is_none() && self.stage.steps()
    }

    /// Whether the books are due a refresh while the water runs.
    pub(crate) fn books_due(&self, now: Instant) -> bool {
        self.books_at
            .is_none_or(|at| now.duration_since(at).as_secs_f64() * 1e3 >= self.books_refresh_ms)
    }

    /// A load's or keep-water install's water state on a fresh editor map.
    pub(crate) fn installed(&mut self, stage: Stage, prepared: Option<WaterPrepared>, water_bin: &'static str, last: Option<LastAction>) {
        self.stage = stage;
        self.prepared = prepared.map(Arc::new);
        self.water_bin = water_bin;
        self.last = last;
    }
}

/// Which worker verb made a [`WaterInstall`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    AddWater,
    Rebuild,
}

impl Kind {
    fn op(self) -> &'static str {
        match self {
            Kind::AddWater => "add_water",
            Kind::Rebuild => "rebuild_water",
        }
    }
}

/// Add water's or Rebuild's result, installed at a loop command point
/// ([`Loop::install_water`]).
pub(crate) struct WaterInstall {
    kind: Kind,
    world: World,
    flora: Flora,
    fauna: Fauna,
    prepared: WaterPrepared,
    applied: AuthoredApplied,
    last: LastAction,
    /// The revisions at the worker's snapshot: a terrain or water-input change since drops
    /// the result (`map_stale`).
    revisions: super::map_session::Revisions,
    was: RunWas,
    id: u64,
    cancel: Arc<AtomicBool>,
    editor: Arc<Mutex<Editor>>,
    reply: Sender<Result<Value, String>>,
}

/// Water a load installs with its map ([`prepare_load_water`]).
pub(crate) struct LoadedWater {
    pub(crate) world: World,
    pub(crate) prepared: Option<WaterPrepared>,
    pub(crate) stage: Stage,
    pub(crate) water_bin: &'static str,
    pub(crate) last: Option<LastAction>,
}

/// W's progress through a map job ([`FoundingWatch`]): its phases as the job's labels, and
/// the job's cancel as `go_on`.
struct Watch<'a> {
    job: &'a MapJob,
    from: f64,
    to: f64,
}

impl FoundingWatch for Watch<'_> {
    fn progress(&self, phase: FoundingPhase, ticks: u32) {
        if ticks != 0 {
            return;
        }
        let (k, label) = match phase {
            FoundingPhase::Settling => (0.2, "Settling the water"),
            FoundingPhase::Placing => (0.9, "The opening pour"),
            _ => (0.5, "The opening pour"),
        };
        let _ = self.job.progress(self.from + (self.to - self.from) * k, label);
    }

    fn go_on(&self) -> bool {
        let e = lock(&self.job.editor);
        e.id == self.job.id && !self.job.cancel.load(Ordering::SeqCst)
    }
}

/// **Stage W on the map's water inputs, then its authored water**: `terrain` drained under
/// `meta`'s inputs ([`map::drained_with`]), W ([`prepare_water`]), then
/// [`map::apply_authored`]. What it made, with the closure of the authored step.
fn prepare(
    job: &MapJob,
    terrain: &World,
    meta: &MapMeta,
    inputs: &WaterInputs,
    (from, to): (f64, f64),
) -> Result<(World, WaterPrepared, AuthoredApplied, LastAction), String> {
    job.progress(from, "Charging the stores")?;
    let mut world = map::drained_with(terrain, meta).map_err(|e| format!("map_water: {e:#}"))?;
    let watch = Watch { job, from, to };
    let prepared = prepare_water(&mut world, inputs, &watch).map_err(|e| match e {
        cubarium_voxel_sim::found::WaterRefusal::Cancelled => "map_cancelled: operation cancelled".to_string(),
        e => format!("map_water: {e}"),
    })?;
    job.progress(to, "The opening pour")?;
    let before = world.books().total_m3;
    let authored = meta.water_intent.clone().unwrap_or_default().authored;
    let applied = map::apply_authored(&mut world, &authored);
    let last = LastAction {
        action: "authored".into(),
        before_m3: before,
        authored_m3: applied.added_m3 - applied.withdrawn_m3,
        after_m3: world.books().total_m3,
    };
    Ok((world, prepared, applied, last))
}

/// A load's water (contract §1): the map's `water.bin` when it matches its `T#` and `W#`;
/// otherwise, when its intent says the water was prepared, a Rebuild inside the load; a
/// dry map as in 1a.
pub(crate) fn prepare_load_water(
    job: &MapJob,
    dir: &Path,
    meta: &MapMeta,
    world: World,
) -> Result<LoadedWater, String> {
    let Some(intent) = &meta.water_intent else {
        return Ok(LoadedWater { world, prepared: None, stage: Stage::Dry, water_bin: "none", last: None });
    };
    match map::load_water_why(dir, meta, &world) {
        Ok(Some(wet)) => {
            let prepared = WaterPrepared {
                pre: PreRoll::from_standing(&wet),
                revision: wet.water_digest(),
                mid_shower: None,
            };
            return Ok(LoadedWater {
                world: wet,
                prepared: Some(prepared),
                stage: Stage::Live,
                water_bin: "loaded",
                last: None,
            });
        }
        Ok(None) => {}
        Err(e) => eprintln!("cubarium map: water.bin ignored, rebuilding from intent: {e:#}"),
    }
    if !intent.prepared {
        return Ok(LoadedWater { world, prepared: None, stage: Stage::Dry, water_bin: "none", last: None });
    }
    let (wet, prepared, _, last) = prepare(job, &world, meta, &WaterInputs::default(), (0.3, 0.75))?;
    Ok(LoadedWater {
        world: wet,
        prepared: Some(prepared),
        stage: Stage::Live,
        water_bin: "rebuilt",
        last: Some(last),
    })
}

/// A map_edit cell, `[x, y, z]`, normalised to the wrap: `x` wraps, `z` wraps on a torus,
/// and anything else outside the world is `map_cell`.
fn cell(world: &World, at: &Value) -> Result<(u32, u32, u32), String> {
    let a: [i64; 3] = serde_json::from_value(at.clone())
        .map_err(|_| "map_spec: `at` must be [x, y, z] integers".to_string())?;
    let c = world.config();
    if a[1] < 0 || a[1] >= i64::from(c.height) {
        return Err(format!("map_cell: row {} is outside the world", a[1]));
    }
    let z = c
        .wrap()
        .z(a[2])
        .ok_or_else(|| format!("map_cell: z {} is outside the world", a[2]))?;
    Ok((a[0].rem_euclid(i64::from(c.width)) as u32, a[1] as u32, z))
}

fn volume(cmd: &Value) -> Result<f64, String> {
    let v = cmd
        .get("volume_m3")
        .and_then(Value::as_f64)
        .ok_or_else(|| "map_spec: `volume_m3` must be a number".to_string())?;
    if !v.is_finite() || v < 0.0 {
        return Err(format!("map_spec: volume_m3 {v} is not a finite, non-negative volume"));
    }
    Ok(v)
}

/// Pour `vol` at the void cell `(x, y, z)`: into that cell first, then what it cannot hold
/// into the void cells with room reachable through void from it, lowest row first and
/// nearest first within a row, no farther across the ground than
/// `map_editor.hose_reach_m` (MAP-2-FIX: a column pour stacked a one-cell pillar to the
/// world's top in about a second of a held hose and then refused everything). Each cell's
/// share is an `AddWater`, booked `user_in` by the world. What each cell accepted; water
/// with no room within reach is refused. A solid cell takes nothing.
pub(crate) fn pour(world: &mut World, (x, y, z): (u32, u32, u32), vol: f64) -> Vec<([u32; 3], f64)> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let c = world.config().clone();
    let mut out = Vec::new();
    let start = c.index(i64::from(x), y, z);
    if !(vol > 0.0) || world.view().material[start].is_solid() {
        return out;
    }
    let reach = (c.map_editor.hose_reach_m / c.voxel_m).floor().max(0.0) as i64;
    let wrap = c.wrap();
    // Wrapped offset across the ground from the spot along one axis.
    let off = |a: u32, b: u32, n: u32| {
        let d = i64::from(a) - i64::from(b);
        let n = i64::from(n);
        let d = d.rem_euclid(n);
        if d > n / 2 { d - n } else { d }
    };
    let mut seen = rustc_hash::FxHashSet::default();
    let mut heap = BinaryHeap::new();
    seen.insert(start);
    heap.push(Reverse((y, 0i64, x, z)));
    let mut left = vol;
    while left > 0.0 {
        let Some(Reverse((row, _, cx, cz))) = heap.pop() else { break };
        let got = world.apply(Command::AddWater { x: i64::from(cx), y: row, z: cz, volume_m3: left });
        if got > 0.0 {
            out.push(([cx, row, cz], got));
            left -= got;
        }
        let v = world.view();
        let steps: [(i64, i64, i64); 6] = [(0, -1, 0), (-1, 0, 0), (1, 0, 0), (0, 0, -1), (0, 0, 1), (0, 1, 0)];
        for (dx, dy, dz) in steps {
            let ny = i64::from(row) + dy;
            if ny < 0 || ny >= i64::from(c.height) {
                continue;
            }
            let Some(nz) = wrap.z(i64::from(cz) + dz) else { continue };
            let nx = (i64::from(cx) + dx).rem_euclid(i64::from(c.width)) as u32;
            let (ox, oz) = (off(nx, x, c.width), if wrap.wrap_z { off(nz, z, c.depth) } else { i64::from(nz) - i64::from(z) });
            if ox.abs() > reach || oz.abs() > reach {
                continue;
            }
            let i = c.index(i64::from(nx), ny as u32, nz);
            if v.material[i].is_solid() || !seen.insert(i) {
                continue;
            }
            heap.push(Reverse((ny as u32, ox * ox + oz * oz, nx, nz)));
        }
    }
    out
}

/// Take up to `vol` from the wet run at and above `(x, y, z)`, top first — or, when that
/// cell is dry, from the wet run under it (a pick on the water's surface). What each cell
/// gave (positive).
fn drain(world: &mut World, (x, y, z): (u32, u32, u32), vol: f64) -> Vec<([u32; 3], f64)> {
    let c = world.config().clone();
    let (lo, hi) = {
        let v = world.view();
        let wet = |row: u32| {
            let i = c.index(i64::from(x), row, z);
            !v.material[i].is_solid() && v.free[i] > 0.0
        };
        let (mut lo, mut hi) = (y, y);
        if wet(y) {
            while hi + 1 < c.height && wet(hi + 1) {
                hi += 1;
            }
        } else if y > 0 && wet(y - 1) {
            hi = y - 1;
            lo = hi;
            while lo > 0 && wet(lo - 1) {
                lo -= 1;
            }
        } else {
            return Vec::new();
        }
        (lo, hi)
    };
    let mut left = vol;
    let mut out = Vec::new();
    for row in (lo..=hi).rev() {
        if left <= 0.0 {
            break;
        }
        let got = -world.apply(Command::RemoveWater { x: i64::from(x), y: row, z, volume_m3: left });
        if got > 0.0 {
            out.push(([x, row, z], got));
            left -= got;
        }
    }
    out
}

fn supply_error(e: anyhow::Error) -> String {
    let why = format!("{e:#}");
    if why.contains("cell") {
        format!("map_cell: {why}")
    } else if why.contains("supply") || why.contains("Core") {
        format!("map_supply: {why}")
    } else {
        format!("map_spec: {why}")
    }
}

impl Session {
    /// **Add water** (contract §1): W on the dry editor map, then its authored water. `spec`
    /// is `{}` (`water_every` reserved).
    pub fn map_add_water(&self, spec: &Value) -> u64 {
        let inputs = match spec.get("water_every").map(Value::as_u64) {
            None => WaterInputs::default(),
            Some(Some(k)) if k >= 1 && k <= u64::from(u32::MAX) => WaterInputs {
                water_every: k as u32,
                ..WaterInputs::default()
            },
            Some(_) => return self.tickets().ready(Err("map_spec: water_every must be a positive integer".into())),
        };
        self.water_work(Kind::AddWater, inputs)
    }

    /// **Rebuild** (contract §1): drain a copy, run W, replay the authored water, swap it in.
    /// The editor world's layers come back empty.
    pub fn map_rebuild_water(&self) -> u64 {
        self.water_work(Kind::Rebuild, WaterInputs::default())
    }

    /// `map_edit` (contract §1, §2): one op at a loop command point; its reply by ticket.
    pub fn map_edit(&self, cmd: &Value) -> u64 {
        let (tx, rx) = mpsc::channel();
        let ticket = self.tickets().wait(Source::Map(rx));
        // A closed loop drops the sender with the message: the ticket reports the loop gone.
        let _ = self.to_sim.send(ToSim::MapEdit(cmd.clone(), tx));
        ticket
    }

    fn water_work(&self, kind: Kind, inputs: WaterInputs) -> u64 {
        {
            let e = lock(&self.editor);
            if e.current.is_none() {
                return self.tickets().ready(Err("map_none: no editor map is installed".into()));
            }
            if e.state == "working" || e.water.busy.is_some() {
                return self.tickets().ready(Err("map_busy: another map operation is working".into()));
            }
            if kind == Kind::AddWater && e.water.stage != Stage::Dry {
                return self
                    .tickets()
                    .ready(Err("map_wet: the map already has water: use Rebuild".into()));
            }
        }
        let job = match self.begin_map(kind.op()) {
            Ok(job) => job,
            Err(error) => return self.tickets().ready(Err(error)),
        };
        let was = {
            let mut e = lock(&self.editor);
            let prev = e.water.stage;
            let was = e.pause_water_for(kind.op());
            e.water.busy_id = job.id;
            e.water.prev_stage = prev;
            e.water.stage = Stage::Preparing;
            was
        };
        let (reply, rx) = mpsc::channel();
        let ticket = self.tickets().wait(Source::Map(rx));
        let tx = self.to_sim.clone();
        let busy = Busy::start(&self.workers);
        let failed_reply = reply.clone();
        let handle = std::thread::Builder::new()
            .name(format!("cubarium-map-{}", kind.op()))
            .spawn(move || {
                let _busy = busy;
                let made = (|| -> Result<WaterInstall, String> {
                    job.progress(0.05, "Reading the editor world")?;
                    let snap = take_snapshot(&tx)?;
                    let (world, prepared, applied, last) =
                        prepare(&job, &snap.world, &snap.meta, &inputs, (0.1, 0.85))?;
                    let (flora, fauna) = match kind {
                        Kind::AddWater => (snap.flora, snap.fauna),
                        Kind::Rebuild => {
                            let exec = lock(&job.editor).exec.clone().unwrap_or_default();
                            let params = exec.resolve_sets(&[]).map_err(|e| format!("map_layers: {e:#}"))?;
                            LayerConfig::new(&params, world.config().voxel_m).layers()
                        }
                    };
                    job.progress(0.9, "Installing the water")?;
                    Ok(WaterInstall {
                        kind,
                        world,
                        flora,
                        fauna,
                        prepared,
                        applied,
                        last,
                        revisions: snap.revisions,
                        was,
                        id: job.id,
                        cancel: job.cancel.clone(),
                        editor: job.editor.clone(),
                        reply: reply.clone(),
                    })
                })();
                let error = match made {
                    Ok(install) => match tx.send(ToSim::MapWater(Box::new(install))) {
                        Ok(()) => return,
                        Err(_) => "map_loop_gone: session closed".to_string(),
                    },
                    Err(error) => error,
                };
                let mut e = lock(&job.editor);
                e.water.abandon(job.id, was);
                if e.id == job.id {
                    e.state = "failed";
                    e.error = Some(error.clone());
                    e.label = "Failed".into();
                }
                drop(e);
                let _ = reply.send(Err(error));
            });
        match handle {
            Ok(handle) => self.threads.track(handle),
            Err(error) => {
                let error = format!("map_worker: {error}");
                let mut e = lock(&self.editor);
                let id = e.id;
                e.water.abandon(id, was);
                e.state = "failed";
                e.error = Some(error.clone());
                drop(e);
                let _ = failed_reply.send(Err(error));
            }
        }
        ticket
    }
}

impl Loop {
    /// Add water's or Rebuild's commit, at a command point.
    pub(crate) fn install_water(&mut self, i: WaterInstall) {
        let WaterInstall { kind, world, flora, fauna, prepared, applied, last, revisions, was, id, cancel, editor, reply } = i;
        {
            let mut e = lock(&editor);
            let refuse = if e.id != id || cancel.load(Ordering::SeqCst) {
                Some("map_cancelled: operation cancelled".to_string())
            } else if e.revisions.t != revisions.t || e.revisions.w != revisions.w {
                Some("map_stale: the terrain or the water inputs changed while the water was prepared".to_string())
            } else {
                None
            };
            if let Some(error) = refuse {
                e.water.abandon(id, was);
                if e.id == id {
                    e.state = "failed";
                    e.error = Some(error.clone());
                }
                drop(e);
                let _ = reply.send(Err(error));
                return;
            }
            e.committing = true;
        }
        // Contract §4: Add water changes W# (`prepared`) and the water epoch; Rebuild only the epoch.
        let bump = match kind {
            Kind::AddWater => super::map_session::Revisions { w: 1, water: 1, ..Default::default() },
            Kind::Rebuild => super::map_session::Revisions { water: 1, ..Default::default() },
        };
        self.install_editor_world(world, flora, fauna, true, bump);
        {
            let mut e = lock(&editor);
            e.water.prepared = Some(Arc::new(prepared));
            e.water.busy = None;
            e.water.stage = Stage::Live;
            e.water.stale_why.clear();
            // Checkpoint 3: the brushes' faded water came back with the total.
            e.sculpt.faded_m3 = 0.0;
            let rev = e.revisions;
            e.checks.set_op_rows("water_faded", Vec::new(), rev, 0);
            e.water.water_bin = "rebuilt";
            e.restore_run(was);
            if let Some(c) = e.current.as_mut() {
                let intent = c.meta.water_intent.get_or_insert_with(WaterIntent::default);
                intent.prepared = true;
                c.meta.refresh_keys();
            }
            e.dirty = true;
            e.state = "ready";
            e.progress = 1.0;
            e.label = "Ready".into();
            e.error = None;
        }
        self.refresh_water(Some(last), true);
        let e = lock(&editor);
        let water = e.water.value(e.current.as_ref().map(|c| &c.meta));
        drop(e);
        let value = match kind {
            Kind::AddWater => json!({"ok": true, "water": water}),
            Kind::Rebuild => json!({"ok": true, "water": water, "applied": {"added_m3": applied.added_m3,
                "withdrawn_m3": applied.withdrawn_m3, "short_m3": applied.short_m3}}),
        };
        let _ = reply.send(Ok(value));
    }

    /// The editor's books, spring and outlet off the editor world now, and (with `lakes`)
    /// each raised lake's validity on its terrain. `last` is the authoring action that
    /// prompted it.
    pub(crate) fn refresh_water(&mut self, last: Option<LastAction>, lakes: bool) {
        self.refresh_water_with(last, lakes, None);
    }

    /// [`Loop::refresh_water`] with the books when the caller has just read them off the
    /// editor world as it stands (a hose or drain send reads them once, not twice).
    pub(crate) fn refresh_water_with(&mut self, last: Option<LastAction>, lakes: bool, books: Option<Books>) {
        let Some(r) = self.run.as_ref().filter(|r| r.editor) else { return };
        let world = r.sim.world();
        let books = books.unwrap_or_else(|| world.books());
        let spring = world.spring_report();
        let outlet = (world.outlet_cell(), world.outlet_open());
        let editor = world.config().map_editor;
        let tick = world.tick();
        let mut e = lock(&self.shared.editor);
        let raised = if lakes {
            e.current.as_ref().map(|c| {
                c.meta
                    .resolved_config
                    .raised_lakes
                    .iter()
                    .map(|l| match world.check_raised_lake(l) {
                        Ok(_) => (true, String::new()),
                        Err(why) => (false, format!("{why:#}")),
                    })
                    .collect()
            })
        } else {
            None
        };
        let w = &mut e.water;
        w.books = books;
        w.spring = spring;
        w.outlet = outlet;
        w.as_of_tick = tick;
        w.books_at = Some(Instant::now());
        w.hose_m3_s = editor.hose_m3_s;
        w.books_refresh_ms = editor.books_refresh_ms;
        if let Some(raised) = raised {
            w.raised = raised;
        }
        if last.is_some() {
            w.last = last;
        }
    }

    /// One WATER `map_edit` op at this command point.
    pub(crate) fn water_edit(&mut self, op: &str, cmd: &Value) -> Result<Value, String> {
        let editor = self.shared.editor.clone();
        let (stage, busy) = {
            let e = lock(&editor);
            if e.current.is_none() {
                return Err("map_none: no editor map is installed".into());
            }
            (e.water.stage, e.water.busy.is_some() || (e.state == "working" && e.op != "save"))
        };
        if busy {
            return Err("map_busy: another map operation is working".into());
        }
        let Some(r) = self.run.as_mut().filter(|r| r.editor) else {
            return Err("map_none: no editor map is installed".into());
        };
        let dry = || Err::<Value, String>("map_dry: the map has no water: Add water first".into());
        let stroke = cmd.get("stroke").and_then(Value::as_i64);
        match op {
            "hose" | "drain" => {
                if !stage.steps() {
                    return dry();
                }
                let at = cell(r.sim.world(), cmd.get("at").unwrap_or(&Value::Null))?;
                let vol = volume(cmd)?;
                let before = r.sim.world().books().total_m3;
                let world = r.sim.world_mut();
                let (cells, sign) = if op == "hose" { (pour(world, at, vol), 1.0) } else { (drain(world, at, vol), -1.0) };
                let moved: f64 = cells.iter().map(|(_, m)| m).sum();
                if cells.is_empty() {
                    // MAP-2-FIX: nothing poured or taken changes nothing, so it moves no
                    // revision, leaves the map clean and restarts no check (a held hose over
                    // a full column bumped `w` once a frame, 8940 times in one drive).
                    let books = lock(&editor).water.books_value();
                    return Ok(if op == "hose" {
                        json!({"ok": true, "accepted_m3": 0.0, "books": books})
                    } else {
                        json!({"ok": true, "removed_m3": 0.0, "books": books})
                    });
                }
                let trimmed;
                {
                    let mut e = lock(&editor);
                    e.water.stroke = stroke.or(e.water.stroke);
                    // Checkpoint 3: the send's pours, into its stroke's undo transaction.
                    trimmed = super::map_session::map_sculpt::record_pours(&mut e, stroke, op, &cells, sign);
                    if let Some(c) = e.current.as_mut() {
                        let intent = c.meta.water_intent.get_or_insert_with(WaterIntent::default);
                        for (cell, m3) in &cells {
                            intent.authored.add(*cell, sign * m3);
                        }
                        c.meta.refresh_keys();
                    }
                    e.revisions.w += 1;
                    e.revisions.water += 1;
                    e.dirty = true;
                }
                r.moved = true;
                r.observer.request();
                self.hook_moved = true;
                // The books after, read once: the action's closure and the readout both.
                let after = self.run.as_ref().map(|r| r.sim.world().books());
                let last = LastAction {
                    action: op.into(),
                    before_m3: before,
                    authored_m3: sign * moved,
                    after_m3: after.map_or(0.0, |b| b.total_m3),
                };
                self.refresh_water_with(Some(last), false, after);
                if trimmed > 0 {
                    self.notice(Notice::say("map_undo", format!("trimmed: {trimmed} oldest edits dropped to stay under the undo budget")));
                }
                let books = lock(&editor).water.books_value();
                Ok(if op == "hose" {
                    json!({"ok": true, "accepted_m3": moved, "books": books})
                } else {
                    json!({"ok": true, "removed_m3": moved, "books": books})
                })
            }
            "spring" => {
                let world = r.sim.world_mut();
                let at = match cmd.get("at") {
                    None | Some(Value::Null) => None,
                    Some(at) => Some(cell(world, at)?),
                };
                let rate = match cmd.get("rate_m3_s") {
                    None => world.config().reentry_m3_per_s,
                    Some(v) => v.as_f64().ok_or("map_spec: rate_m3_s must be a number")?,
                };
                let supply = match cmd.get("supply").and_then(Value::as_str) {
                    None => world.spring_supply(),
                    Some(s) => SpringSupply::parse(s).ok_or_else(|| format!("map_supply: unknown supply `{s}`"))?,
                };
                // MAP-2-FIX: the spring as it already stands changes nothing.
                let same = match at {
                    None => world.spring_cell().is_none(),
                    Some(at) => {
                        world.spring_cell() == Some(at)
                            && world.config().reentry_m3_per_s == rate
                            && world.spring_supply() == supply
                    }
                };
                if same {
                    let e = lock(&editor);
                    let water = e.water.value(e.current.as_ref().map(|c| &c.meta));
                    return Ok(json!({"ok": true, "spring": water["spring"]}));
                }
                let before = world.books().total_m3;
                world
                    .set_spring(at.map(|at| SpringSpec { at, rate_m3_s: rate, supply }))
                    .map_err(supply_error)?;
                let (spring_cell, c) = (world.spring_cell(), world.config().clone());
                self.after_input(&editor, |m| {
                    m.declarations.spring = spring_cell;
                    m.resolved_config.reentry_m3_per_s = c.reentry_m3_per_s;
                    m.resolved_config.reentry_from_aquifer = c.reentry_from_aquifer;
                    m.resolved_config.core.enabled = c.core.enabled;
                });
                let after = self.run.as_ref().map_or(0.0, |r| r.sim.world().books().total_m3);
                self.refresh_water(Some(LastAction { action: op.into(), before_m3: before, authored_m3: 0.0, after_m3: after }), false);
                let e = lock(&editor);
                let water = e.water.value(e.current.as_ref().map(|c| &c.meta));
                Ok(json!({"ok": true, "spring": water["spring"]}))
            }
            "outlet" => {
                let open = cmd.get("open").and_then(Value::as_bool).ok_or("map_spec: `open` must be a bool")?;
                let world = r.sim.world_mut();
                let at = world.outlet_cell();
                if world.outlet_open() == open {
                    // MAP-2-FIX: the outlet as it already stands changes nothing.
                    return Ok(json!({"ok": true, "outlet": {"at": at.map(|c| [c.0, c.1, c.2]), "open": open}}));
                }
                world.apply(Command::SetOutlet { open });
                self.after_input(&editor, |m| m.declarations.outlet_open = open);
                self.refresh_water(None, false);
                Ok(json!({"ok": true, "outlet": {"at": at.map(|c| [c.0, c.1, c.2]), "open": open}}))
            }
            "water_table" => {
                let head = cmd.get("head_m").and_then(Value::as_f64).ok_or("map_spec: `head_m` must be a number")?;
                if !head.is_finite() || head < 0.0 {
                    return Err(format!("map_spec: head_m {head} is not a finite, non-negative head"));
                }
                self.stale_input(&editor, stage, |m| m.resolved_config.initial_aquifer_head_m = head)
            }
            "lake_level" => {
                let height = r.sim.world().config().height;
                let y = match cmd.get("y") {
                    None | Some(Value::Null) => None,
                    Some(v) => match v.as_i64() {
                        Some(y) if (0..i64::from(height)).contains(&y) => Some(y as u32),
                        _ => return Err(format!("map_spec: lake_level y {v} is outside the world")),
                    },
                };
                self.stale_input(&editor, stage, |m| m.declarations.lake_datum_y = y)
            }
            "raised_lake" => {
                let action = cmd.get("action").and_then(Value::as_str).unwrap_or("");
                let world = r.sim.world();
                let at = cell(world, cmd.get("at").unwrap_or(&Value::Null))
                    .map_err(|e| format!("map_raised_lake: {e}"))?;
                let at = [at.0, at.1, at.2];
                match action {
                    "add" => {
                        let level = cmd.get("level_y").and_then(Value::as_i64).unwrap_or(-1);
                        if level < 0 || level > i64::from(world.config().height) {
                            return Err("map_raised_lake: level".into());
                        }
                        let lake = RaisedLake {
                            at,
                            level_y: level as u32,
                            sealed: cmd.get("sealed").and_then(Value::as_bool).unwrap_or(true),
                            feed_m3_per_s: cmd.get("feed_m3_per_s").and_then(Value::as_f64).unwrap_or(0.0),
                        };
                        world.check_raised_lake(&lake).map_err(|e| format!("map_raised_lake: {e:#}"))?;
                        self.stale_input(&editor, stage, move |m| m.resolved_config.raised_lakes.push(lake))
                    }
                    "remove" => {
                        let found = lock(&editor)
                            .current
                            .as_ref()
                            .is_some_and(|c| c.meta.resolved_config.raised_lakes.iter().any(|l| l.at == at));
                        if !found {
                            return Err(format!("map_raised_lake: no raised lake declared at {at:?}"));
                        }
                        self.stale_input(&editor, stage, move |m| m.resolved_config.raised_lakes.retain(|l| l.at != at))
                    }
                    other => Err(format!("map_spec: raised_lake action `{other}` is not add or remove")),
                }
            }
            "water_run" => {
                if !stage.steps() {
                    return dry();
                }
                let running = cmd.get("running").and_then(Value::as_bool).ok_or("map_spec: `running` must be a bool")?;
                let mut e = lock(&editor);
                if let Some(speed) = cmd.get("speed") {
                    let speed = speed.as_f64().filter(|s| s.is_finite()).ok_or("map_spec: speed must be a number")?;
                    e.water.speed = speed.clamp(MIN_SPEED, MAX_SPEED);
                }
                e.water.running = running;
                Ok(json!({"ok": true, "running": running, "speed": e.water.speed}))
            }
            "water_step" => {
                if !stage.steps() {
                    return dry();
                }
                let ticks = cmd.get("ticks").and_then(Value::as_u64).ok_or("map_spec: `ticks` must be a non-negative integer")?;
                let mut e = lock(&editor);
                e.water.pending_steps = e.water.pending_steps.saturating_add(ticks.min(u64::from(u32::MAX)) as u32);
                Ok(json!({"ok": true, "pending": e.water.pending_steps}))
            }
            other => Err(format!("map_op: unknown water op `{other}`")),
        }
    }

    /// A live input changed (spring, outlet): the document follows the world, and `w` and
    /// the water epoch move.
    fn after_input(&mut self, editor: &Arc<Mutex<Editor>>, edit: impl FnOnce(&mut MapMeta)) {
        if let Some(r) = self.run.as_mut() {
            r.moved = true;
            r.observer.request();
        }
        self.hook_moved = true;
        let mut e = lock(editor);
        if let Some(c) = e.current.as_mut() {
            edit(&mut c.meta);
            c.meta.water_intent.get_or_insert_with(WaterIntent::default);
            c.meta.refresh_keys();
        }
        e.revisions.w += 1;
        e.revisions.water += 1;
        e.dirty = true;
    }

    /// An input that needs a Rebuild changed (water table, lake level, raised lake): the
    /// document holds it until Rebuild, `w` moves, and live water becomes `stale`.
    fn stale_input(
        &mut self,
        editor: &Arc<Mutex<Editor>>,
        stage: Stage,
        edit: impl FnOnce(&mut MapMeta),
    ) -> Result<Value, String> {
        {
            let mut e = lock(editor);
            if let Some(c) = e.current.as_mut() {
                let mut meta = c.meta.clone();
                edit(&mut meta);
                if (&meta.resolved_config, &meta.declarations) == (&c.meta.resolved_config, &c.meta.declarations) {
                    // MAP-2-FIX: an input set to what it already is changes nothing: no
                    // revision, no stale water, no dirty map.
                    return Ok(json!({"ok": true, "stale": e.water.stage == Stage::Stale}));
                }
                c.meta = meta;
                c.meta.water_intent.get_or_insert_with(WaterIntent::default);
                c.meta.refresh_keys();
            }
            e.revisions.w += 1;
            e.dirty = true;
            if stage.steps() {
                e.water.stage = Stage::Stale;
                if !e.water.stale_why.contains(&"inputs") {
                    e.water.stale_why.push("inputs");
                }
            }
        }
        self.refresh_water(None, true);
        Ok(json!({"ok": true, "stale": stage.steps()}))
    }
}

#[cfg(test)]
#[path = "map_water_tests.rs"]
mod tests;
