//! **[`Session`]**: a world and its loop on a thread of its own.
//!
//! Three kinds of thread, and who may wait on whom:
//! - **the loop** (one per session) owns the world, flora and fauna, steps them at 20 Hz
//!   times the speed, applies commands at its command point, and builds the feed and the
//!   publications. It never takes a lock a reader can hold: everything it produces goes
//!   out over a channel. Loads run here too, so a load never races a tick.
//! - **the ingest thread** files what the loop sends into the [`Hub`] under its lock:
//!   chunk changes are unioned, the frame and the snapshot replaced, events appended. A
//!   slow reader holding the lock only delays this thread.
//! - **readers** (Godot's main thread) lock the hub briefly to swap out what they take.
//!
//! Candidates are bare terrains drawn on threads of their own; the picked one is founded
//! on a thread of its own ([`Session::promote`], `crate::founding`) and never touches the
//! loop until it is installed.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cubarium_observatory::{Cadence, Controls, History, HistoryConfig, LifeBook, LifeEvent, Observer, Sample, Snapshot};
use cubarium_voxel::World;
use cubarium_voxel_fauna::{Fauna, Founder};
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::{Sim, colony};
use colony::query::{ColonyEdit, EditEnvelope, EditReply};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::console::{Console, MAX_SPEED, MIN_SPEED, Pacer, console_line};
use crate::create::{self, Populate, Scene, StartLayers, StartSpec};
use crate::feed::{ChunkData, FeedConfig, Frame, Tracker, View};
use crate::founding::{Busy, FoundingInfo, Job, Outcome, TERRAIN_TRIES, found_picked, shower_typical, terrain_candidate};
use crate::hook::{HookClock, LoopHook};
use crate::load_meter::{LoadMeter, LoadProgress, RebuildStep};
use crate::founders::founder_recipes;
use crate::params::{SimParams, VitalsConfig, WorldSpec};
use crate::replies::{Lost, Reply, Source, Tickets};
use crate::store::{self, SaveMeta};
use crate::vitals::{VitalsMinute, VitalsRing, VitalsRun};

#[path = "map_session.rs"]
mod map_session;
use map_session::{Editor, EditorInstall, EditorSnapshot};

/// The session loop thread's stack: the main thread's 8 MiB (see its spawn).
const LOOP_STACK_BYTES: usize = 8 << 20;

#[path = "map_water.rs"]
pub(crate) mod map_water;

/// How a session runs.
#[derive(Clone, Debug)]
pub struct SessionOptions {
    /// Execution settings (threads, water fidelity, history sampling) for worlds that are
    /// loaded rather than made from a [`WorldSpec`].
    pub exec: SimParams,
    /// Logical CPUs left outside automatically sized sim pools for the host. Applied
    /// before the first Sim initializes the process-global compute pool.
    pub worker_reserve: usize,
    /// Start with one view subscription ([`Session::subscribe_view`]). With no subscriber
    /// the loop builds no feed and pays nothing for it: [`Session::take_view`] returns only
    /// the world's shape. Life events, notices and publications flow either way. The live
    /// app renders through the loop hook and leaves this off (RB-FEED).
    pub feed: bool,
    pub feed_config: FeedConfig,
    /// When snapshots for queries are published.
    pub cadence: Cadence,
    /// The speed a session's first world starts at; later worlds keep the current one.
    pub speed: f64,
    /// FRAME-REPRO: whether the session's first world starts paused (later worlds keep the
    /// current state). Its install then tells the loop hook it is paused, so a presenter's
    /// frame clock holds at the installed tick from the first frame: a capture of a frozen
    /// world draws that tick, not a fraction past it that depends on how many frames came
    /// before a `p on` reached the loop.
    pub paused: bool,
    /// Life events held for [`Session::take_events`] before the oldest are dropped.
    pub max_events: usize,
    /// Terrain draws a candidate makes before it reports that none could take the
    /// founders ([`crate::founding::TERRAIN_TRIES`]).
    pub terrain_tries: usize,
    /// Placement tries on a picked terrain before its founding is refused
    /// ([`cubarium_voxel_sim::found::PLACEMENT_TRIES`]).
    pub placement_tries: usize,
    /// Test only: the habitat verdict a founding is judged by, in place of its own.
    #[cfg(test)]
    pub(crate) accept: Option<fn(&cubarium_voxel_sim::habitat::Seeded) -> bool>,
    /// Test only: ticks between vitals rows in place of a simulated minute, so a test
    /// passes minute boundaries within a few hundred ticks.
    #[cfg(test)]
    pub(crate) vitals_every: Option<u64>,
}

impl Default for SessionOptions {
    fn default() -> SessionOptions {
        SessionOptions {
            exec: SimParams::default(),
            worker_reserve: 1,
            feed: true,
            feed_config: FeedConfig::default(),
            cadence: Cadence::default(),
            speed: 1.0,
            paused: false,
            max_events: 4096,
            terrain_tries: TERRAIN_TRIES,
            placement_tries: cubarium_voxel_sim::found::PLACEMENT_TRIES,
            #[cfg(test)]
            accept: None,
            #[cfg(test)]
            vitals_every: None,
        }
    }
}

/// A world ready to run.
pub struct Prepared {
    pub world: World,
    pub flora: Flora,
    pub fauna: Fauna,
    pub label: String,
    pub exec: SimParams,
}

/// Something a reader is told: a console reply, a save landing or failing, a load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    /// `console`, `saved`, `save_failed`, `loaded`, `load_note` (what a load re-founded, right
    /// after `loaded`), `load_failed`, `closed`.
    pub kind: String,
    pub text: String,
    pub path: Option<String>,
    pub meta: Option<SaveMeta>,
}

impl Notice {
    fn say(kind: &str, text: impl Into<String>) -> Notice {
        Notice { kind: kind.into(), text: text.into(), path: None, meta: None }
    }
}

/// The run as it stands, read without waiting on anything.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// A living world is installed (running or paused); editor maps are excluded.
    pub running: bool,
    pub paused: bool,
    pub speed: f64,
    /// The world's tick.
    pub tick: u64,
    /// Ticks this session's loop has stepped, over every world.
    pub stepped: u64,
    /// Counts installed worlds.
    pub generation: u64,
    /// A load is being read.
    pub loading: bool,
    /// A save is being written.
    pub saving: bool,
    pub label: String,
    pub last_error: Option<String>,
    /// Mean milliseconds a tick took to step, and a feed update to build, over this world.
    pub step_ms: f64,
    pub feed_ms: f64,
    /// Feed updates built over this world.
    pub feed_updates: u64,
    /// Mean milliseconds per tick the vitals recorder took on the loop, over this world
    /// (0 with it off): beside `step_ms`, what the `vitals` query costs the sim thread.
    pub vitals_ms: f64,
    /// The recorder's slowest tick over this world, milliseconds (a minute's rows).
    pub vitals_peak_ms: f64,
    /// How far the load under way has got, and how long the latest one's parts took
    /// (LOAD-PROGRESS, [`crate::load_meter`]).
    #[serde(default)]
    pub load: LoadProgress,
    /// LOAD-HOLD: the app holds the world still while its view loads
    /// ([`Session::set_view_hold`]); the player's `paused` and `speed` are untouched by it.
    #[serde(default)]
    pub view_held: bool,
}

/// What a candidate is doing. A candidate is a **bare terrain**: nothing on it is founded
/// until it is picked ([`Session::promote`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CandidateInfo {
    pub index: usize,
    /// `generating`, `ready`, `failed` or `cancelled`.
    pub state: String,
    /// The seed asked for while generating; the terrain's own once ready.
    pub seed: Option<u64>,
    pub label: Option<String>,
    pub error: Option<String>,
    pub summary: Option<cubarium_observatory::query::WorldSummary>,
    pub populations: Option<cubarium_observatory::query::Populations>,
    /// The terrain's hash ([`World::terrain_hash`], hex), once ready.
    pub terrain: Option<String>,
    /// What the feasibility check said: whether the founders could all be placed on the
    /// bare terrain. `None` for a bare spec, which founds no one. A drawn terrain is only
    /// offered when it is `true`; an asked seed is offered either way.
    pub feasible: Option<bool>,
    /// What was said of this terrain: an asked seed kept despite its lake or its
    /// feasibility, the wettest kept when none had the lake asked for.
    pub notes: Vec<String>,
}

enum Slot {
    Generating,
    /// Shared, so a reader (a renderer staging a thumbnail) holds the candidate's world
    /// without holding the list's lock ([`CandidateSource::get`]).
    Ready(Arc<Prepared>),
    Failed(String),
}

struct Candidate {
    slot: Slot,
    info: CandidateInfo,
}

#[derive(Default)]
struct Candidates {
    /// Bumped on every new batch and every promotion, so a draw that finishes late files
    /// into nothing.
    batch: u64,
    list: Vec<Candidate>,
    /// The batch's stop flag: its draws stop at the next one when it is set.
    cancel: Arc<AtomicBool>,
    /// What the batch was made from, for founding the one picked.
    spec: Option<WorldSpec>,
    params: Option<SimParams>,
}

type LoadWorldEdit = Box<dyn FnOnce(&mut World) -> anyhow::Result<()> + Send>;

enum ToSim {
    Install(Box<Prepared>, Option<PathBuf>),
    InstallEditor(Box<EditorInstall>),
    Load(PathBuf, Option<PathBuf>, Option<Sender<Result<(), String>>>, Option<LoadWorldEdit>),
    Line(String),
    Save(PathBuf, Option<Sender<Result<SaveMeta, String>>>),
    Snapshot(PathBuf, Option<Sender<Result<SaveMeta, String>>>),
    Close,
    Shutdown,
    Hook(Option<Box<dyn LoopHook>>),
    /// A world edit (`cubarium_voxel_sim::edit::command`); its JSON reply to the sender, or
    /// as an `edit` notice when there is none.
    Edit(Value, Option<Sender<Value>>),
    ColonyQuery(Option<u64>, Sender<Result<Value, String>>),
    /// PLAN-LAYER: `query("plan")`, its chunks filter (none: every chunk).
    PlanQuery(Option<Vec<u32>>, Sender<Result<Value, String>>),
    JobsAt(JobsAtArgs, Sender<Result<Value, String>>),
    /// PLAN-VIEW: the plan view's reads ([`PlanViewRead`]).
    PlanView(PlanViewRead, Sender<Result<Value, String>>),
    /// SUMMON-READY: the running world's readiness report (`Sim::readiness`).
    Readiness(Sender<Result<Value, String>>),
    /// Map editor 2: the editor world as it stands at this command point
    /// ([`map_session::EditorSnapshot`]).
    EditorSnapshot(Sender<Result<EditorSnapshot, String>>),
    /// Map editor 2: Add water's or Rebuild's result to commit ([`map_water::WaterInstall`]).
    MapWater(Box<map_water::WaterInstall>),
    /// Map editor 2: one `map_edit` op for the dispatcher (`Loop::map_edit`).
    MapEdit(Value, Sender<Result<Value, String>>),
    /// TICK-TAILS: a publication now, with the plant sites, for a watch registered while the
    /// hub held none fresh ([`Session::fresh_plants`]).
    Plants(Sender<Result<PlantsReply, String>>),
}

/// [`ToSim::Plants`]'s reply: the publication the loop made for it, with its plant sites, and
/// the world's generation.
struct PlantsReply {
    generation: u64,
    snapshot: Snapshot,
    plants: Vec<crate::watch::PlantSite>,
}

/// `query("jobs_at", …)`'s arguments: the pick's cell, its animal, and (PICK-STAND) its
/// plant stand and the face number it hit (`free_pick`'s `stand` and `face`).
#[derive(Clone, Copy, Debug)]
struct JobsAtArgs {
    cell: [i64; 3],
    animal: Option<u64>,
    stand: Option<u64>,
    face: Option<u8>,
}

/// **PLAN-VIEW: the plan view's reads**, at the loop's next command point like `colony`:
/// - `blueprint_preview` (`{kind, at: [x,y,z], face?: [nx,ny,nz], wall?}`): the cells a
///   `blueprint` edit with these terms would place, or the words it would be refused with
///   (`{cells: [[x,y,z]…], error: null | "…"}`); nothing is placed.
/// - `buildings`: every blueprint not yet built (not plan or pile buildings): `{buildings:
///   [{id, kind, origin, at, cells, built, orders: [ids]}]}`.
/// - `order_cells` (`{id}`): the cells of an order, blueprint, beacon (its orders' cells and
///   its own) or plan piece, for the plan view's white highlight: `{id, cells: [[x,y,z]…]}`.
#[derive(Clone, Debug)]
enum PlanViewRead {
    BlueprintPreview { kind: colony::BuildingKind, at: [i64; 3], face: [i8; 3], wall: Option<cubarium_voxel_fauna::settlement::WallMaterial> },
    Buildings,
    OrderCells(u64),
    /// CRAFT-SIM: `building_at` `{cell: [x,y,z]}`: the building whose cells or footprint hold it.
    BuildingAt([i64; 3]),
}

impl PlanViewRead {
    fn parse(name: &str, args: &Value) -> Result<PlanViewRead, String> {
        let field = |k: &str| args.get(k).cloned().unwrap_or(Value::Null);
        match name {
            "blueprint_preview" => Ok(PlanViewRead::BlueprintPreview {
                kind: serde_json::from_value(field("kind")).map_err(|e| format!("blueprint_preview kind: {e}"))?,
                at: serde_json::from_value(field("at")).map_err(|e| format!("blueprint_preview at: {e}"))?,
                face: match field("face") {
                    Value::Null => [0, 1, 0],
                    v => serde_json::from_value(v).map_err(|e| format!("blueprint_preview face: {e}"))?,
                },
                wall: serde_json::from_value(field("wall")).map_err(|e| format!("blueprint_preview wall: {e}"))?,
            }),
            "buildings" => Ok(PlanViewRead::Buildings),
            "order_cells" => args.get("id").and_then(Value::as_u64).map(PlanViewRead::OrderCells).ok_or_else(|| "`order_cells` wants {\"id\": N}".into()),
            "building_at" => {
                let cell = args.get("cell").cloned().ok_or("`building_at` wants {cell: [x,y,z]}")?;
                serde_json::from_value::<[i64; 3]>(cell).map(PlanViewRead::BuildingAt).map_err(|e| format!("invalid building_at cell: {e}"))
            }
            _ => Err(format!("no plan view read {name}")),
        }
    }
}

enum ToReader {
    Reset {
        generation: u64,
        label: String,
        dims: [u32; 3],
        chunk_dims: [u32; 3],
        voxel_m: f64,
        history: HistoryConfig,
        vitals: VitalsConfig,
        chunks: Vec<ChunkData>,
        frame: Option<Arc<Frame>>,
    },
    Closed,
    Feed { chunks: Vec<ChunkData>, frame: Option<Arc<Frame>>, events: Vec<LifeEvent> },
    /// The first feed after a view subscription began on a running world: every chunk and
    /// the frame, replacing whatever the hub held, so the next take is a full view.
    Subscribed { generation: u64, chunk_dims: [u32; 3], chunks: Vec<ChunkData>, frame: Option<Arc<Frame>> },
    /// A snapshot, with the plant sites when something watched as it was made (TICK-TAILS:
    /// `None` when nothing did, so the loop did not walk the plants).
    Publication(Box<Snapshot>, Option<Vec<crate::watch::PlantSite>>),
    /// The field guide's table from the running world's config ([`crate::guide`]): after a
    /// reset, and again after a console line (which may change the config).
    Guide(Box<Value>),
    Vitals(Box<VitalsMinute>),
    Notice(Notice),
    Error(Option<String>),
}

/// What readers read, filled by the ingest thread.
struct Hub {
    generation: u64,
    snapshot: Option<Arc<Snapshot>>,
    book: LifeBook,
    history: History,
    /// MENU-TABS: every species' count over ten game days, and today's births and deaths.
    counts: crate::counts::CountSeries,
    vitals: VitalsRing,
    dims: [u32; 3],
    chunk_dims: [u32; 3],
    voxel_m: f64,
    full: bool,
    /// A subscription began and its whole view has not reached the hub yet: takes hand
    /// out nothing (no stale chunks, no delta without its base) until it lands.
    awaiting_full: bool,
    chunks: FxHashMap<u32, ChunkData>,
    frame: Option<Arc<Frame>>,
    events: VecDeque<LifeEvent>,
    dropped_events: u64,
    notices: VecDeque<Notice>,
    guide: Option<Value>,
    watches: crate::watch::WatchBook,
}

impl Hub {
    fn new() -> Hub {
        Hub {
            generation: 0,
            snapshot: None,
            book: LifeBook::default(),
            history: History::new(HistoryConfig::default()),
            counts: crate::counts::CountSeries::new(),
            vitals: VitalsRing::new(VitalsConfig::default()),
            dims: [0; 3],
            chunk_dims: [0; 3],
            voxel_m: 0.0,
            full: false,
            awaiting_full: false,
            chunks: FxHashMap::default(),
            frame: None,
            events: VecDeque::new(),
            dropped_events: 0,
            notices: VecDeque::new(),
            guide: None,
            watches: crate::watch::WatchBook::default(),
        }
    }
}

struct Shared {
    editor: Arc<Mutex<Editor>>,
    hub: Mutex<Hub>,
    /// TICK-TAILS: whether the hub's watch book holds a watch ([`crate::watch::WatchBook::wanted`]):
    /// a publication walks the plants for their sites only then.
    plants_wanted: Arc<AtomicBool>,
    /// Plant fetches in flight ([`Shared::fetching_plants`]): a publication walks the plants
    /// while one is, so none made between the fetch's answer and its watch's registration
    /// leaves the new watch without sites (REVIEW-SIM-FIX).
    plants_fetching: AtomicUsize,
    /// Publications that walked the plants (tests: the walk is skipped while nothing watches).
    #[cfg(test)]
    plant_walks: AtomicU64,
    /// Tests: held by a test, a store watch's caller waits here between its fetch's answer and
    /// its registration, still counted in flight, so the test needs no race to catch it there.
    #[cfg(test)]
    before_register: Mutex<()>,
    /// The run's label and last error: their own lock, so [`Session::status`] never waits
    /// on a reader holding the hub.
    text: Mutex<(String, Option<String>)>,
    running: AtomicBool,
    paused: AtomicBool,
    speed_bits: AtomicU64,
    tick: AtomicU64,
    stepped: AtomicU64,
    generation: AtomicU64,
    loading: AtomicBool,
    /// LOAD-HOLD: set and cleared by the app's thread ([`Session::set_view_hold`]), read by
    /// the loop at every period and before every tick.
    view_hold: AtomicBool,
    /// The load under way, part by part ([`Status::load`]).
    load: LoadMeter,
    saving: AtomicBool,
    step_ns: AtomicU64,
    steps: AtomicU64,
    /// TOP-BAR: the slowest tick since [`Session::take_step_peak_ms`] last took it, ns.
    step_peak_ns: AtomicU64,
    feed_ns: AtomicU64,
    feed_updates: AtomicU64,
    /// View subscribers ([`Session::subscribe_view`]): the loop builds the feed while this
    /// is above zero.
    feed_subscribers: AtomicUsize,
    /// A subscription began since the loop last sent a full view: the next period sends one.
    feed_full: AtomicBool,
    vitals_ns: AtomicU64,
    vitals_peak_ns: AtomicU64,
    /// [`LoopStages`]: nanoseconds the loop spent in each [`LoopStage`], over the session.
    stages: [AtomicU64; LoopStage::ALL.len()],
    /// Where the running world was last loaded from or saved into through
    /// [`Session::load`] / [`Session::save`], with the generation it holds for: a world
    /// installed since (founded, loaded from elsewhere, closed) has none.
    home: Mutex<Option<(u64, PathBuf)>>,
}

/// A plant fetch in flight ([`Shared::plants_fetching`]), until dropped.
struct PlantsFetch<'a>(&'a AtomicUsize);

impl Drop for PlantsFetch<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Shared {
    /// Count a plant fetch in flight from before it is asked until its watch is registered
    /// (the guard's drop), so that every publication in between walks the plants.
    fn fetching_plants(&self) -> PlantsFetch<'_> {
        self.plants_fetching.fetch_add(1, Ordering::SeqCst);
        PlantsFetch(&self.plants_fetching)
    }

    fn status(&self) -> Status {
        let (label, last_error) = self.text.lock().map(|t| t.clone()).unwrap_or_default();
        let steps = self.steps.load(Ordering::Relaxed).max(1);
        let feeds = self.feed_updates.load(Ordering::Relaxed);
        Status {
            running: self.running.load(Ordering::SeqCst),
            paused: self.paused.load(Ordering::SeqCst),
            speed: f64::from_bits(self.speed_bits.load(Ordering::SeqCst)),
            tick: self.tick.load(Ordering::SeqCst),
            stepped: self.stepped.load(Ordering::SeqCst),
            generation: self.generation.load(Ordering::SeqCst),
            loading: self.loading.load(Ordering::SeqCst),
            saving: self.saving.load(Ordering::SeqCst),
            label,
            last_error,
            step_ms: self.step_ns.load(Ordering::Relaxed) as f64 / steps as f64 / 1e6,
            feed_ms: self.feed_ns.load(Ordering::Relaxed) as f64 / feeds.max(1) as f64 / 1e6,
            feed_updates: feeds,
            vitals_ms: self.vitals_ns.load(Ordering::Relaxed) as f64 / steps as f64 / 1e6,
            vitals_peak_ms: self.vitals_peak_ns.load(Ordering::Relaxed) as f64 / 1e6,
            load: self.load.progress(),
            view_held: self.view_hold.load(Ordering::SeqCst),
        }
    }

    /// The running world's home directory ([`Shared::home`]), if it still holds for it.
    fn home(&self) -> Option<PathBuf> {
        if !self.running.load(Ordering::SeqCst) {
            return None;
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let home = self.home.lock().unwrap_or_else(|e| e.into_inner());
        home.as_ref().filter(|(g, _)| *g == generation).map(|(_, dir)| dir.clone())
    }

    fn set_home(&self, generation: u64, dir: Option<PathBuf>) {
        *self.home.lock().unwrap_or_else(|e| e.into_inner()) = dir.map(|d| (generation, d));
    }
}

/// **A world and its loop on a thread of its own.** Every call returns at once: the slow
/// ones (founding candidates, loading, saving) run off the caller's thread and report
/// through [`Session::status`], [`Session::candidates`] and [`Session::take_notices`].
pub struct Session {
    placement: crate::HostedCpus,
    to_sim: Sender<ToSim>,
    shared: Arc<Shared>,
    threads: Arc<Threads>,
    candidates: Arc<Mutex<Candidates>>,
    /// The picked candidate's founding, the last one started.
    job: Arc<Mutex<Option<Arc<Job>>>>,
    /// Candidate and founding threads still running.
    workers: Arc<AtomicUsize>,
    terrain_tries: usize,
    placement_tries: usize,
    /// Replies sent for and not yet taken ([`Session::edit_send`], [`crate::replies`]).
    tickets: Mutex<Tickets>,
    editor: Arc<Mutex<Editor>>,
    #[cfg(test)]
    accept: Option<fn(&cubarium_voxel_sim::habitat::Seeded) -> bool>,
}

/// Every thread a session starts, and how to stop them ([`Threads::stop`]): the candidate
/// draws and the founding are cancelled (a draw stops between draws, a founding at its next
/// tick), then the loop is asked to shut down and joined (it joins a save's writer on the
/// way out), then the ingest thread, which ends when the loop's channel closes. The Godot
/// extension's library is unloaded at exit, and a thread still running its code then
/// faults; see `stop` for the draws and foundings it does not wait for.
struct Threads {
    to_sim: Sender<ToSim>,
    /// The loop first, then the ingest thread.
    handles: Mutex<Vec<JoinHandle<()>>>,
    /// Candidate draws and foundings not yet joined.
    workers: Mutex<Vec<JoinHandle<()>>>,
    /// Their stop flags: the batch's and the founding's.
    candidates: Arc<Mutex<Candidates>>,
    job: Arc<Mutex<Option<Arc<Job>>>>,
    editor: Arc<Mutex<Editor>>,
}

impl Threads {
    /// Keep a candidate or founding thread to join; the finished ones are joined here.
    fn track(&self, h: JoinHandle<()>) {
        let mut w = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        let (done, live): (Vec<_>, Vec<_>) = std::mem::take(&mut *w).into_iter().partition(|t| t.is_finished());
        *w = live;
        w.push(h);
        drop(w);
        for t in done {
            let _ = t.join();
        }
    }

    /// Stop and join; returns whether anything was still to stop. Idempotent.
    fn stop(&self) -> bool {
        self.editor.lock().unwrap_or_else(|e| e.into_inner()).cancel();
        if let Ok(c) = self.candidates.lock() {
            c.cancel.store(true, Ordering::SeqCst);
        }
        if let Some(j) = self.job.lock().ok().and_then(|j| j.clone()) {
            j.cancel.store(true, Ordering::SeqCst);
        }
        // Draws and foundings that have ended are joined. Ones still running are cancelled
        // above and end at their next check, but are not waited for: a draw checks only
        // between draws (about 10 s on the wide world), and quitting must stay quick. They
        // are pure computation on state they hold by `Arc` and send nothing anyone waits on,
        // so ending with the process is harmless; the Godot extension is linked so its code
        // stays mapped until then (crates/cubarium-godot/build.rs).
        let workers = std::mem::take(&mut *self.workers.lock().unwrap_or_else(|e| e.into_inner()));
        let (done, running): (Vec<_>, Vec<_>) = workers.into_iter().partition(|w| w.is_finished());
        for w in done {
            let _ = w.join();
        }
        let busy = !running.is_empty();
        drop(running);
        let _ = self.to_sim.send(ToSim::Shutdown);
        let handles = std::mem::take(&mut *self.handles.lock().unwrap_or_else(|e| e.into_inner()));
        let live = busy || !handles.is_empty();
        for h in handles {
            let _ = h.join();
        }
        live
    }
}

/// A handle on a [`Session`] that does not own it, holding it only weakly: it stops every
/// thread of the session ([`Threads::stop`]) for an owner whose drop may come too late (the
/// Godot extension stops every session still alive when its library is being unloaded),
/// and reads and saves its world from another thread (the extension's signal saves).
#[derive(Clone)]
pub struct SessionStop {
    threads: std::sync::Weak<Threads>,
    shared: std::sync::Weak<Shared>,
}

impl SessionStop {
    /// Cancel what is being made, stop the loop (and with it the running world) and join
    /// it and the ingest thread, as dropping the session would. Returns whether any thread
    /// was still running.
    pub fn shutdown(&self) -> bool {
        self.threads.upgrade().is_some_and(|t| t.stop())
    }

    /// Whether the session has not been dropped yet.
    pub fn alive(&self) -> bool {
        self.threads.strong_count() > 0
    }

    /// [`Session::status`], or `None` once the session is dropped.
    pub fn status(&self) -> Option<Status> {
        self.shared.upgrade().map(|s| s.status())
    }

    /// [`Session::home`]; `None` also once the session is dropped.
    pub fn home(&self) -> Option<PathBuf> {
        self.shared.upgrade().and_then(|s| s.home())
    }

    /// Write a snapshot without changing the world's home. Automatic saves must not
    /// become the destination of the player's next save, or rename a fresh world's slot.
    pub fn save_snapshot_blocking(&self, dir: &Path, timeout: Duration) -> Result<SaveMeta, String> {
        let threads = self.threads.upgrade().ok_or("the session is gone")?;
        let (tx, rx) = mpsc::channel();
        threads
            .to_sim
            .send(ToSim::Snapshot(dir.to_path_buf(), Some(tx)))
            .map_err(|_| "the session has stopped".to_string())?;
        drop(threads);
        rx.recv_timeout(timeout).map_err(|_| "the save did not finish in time".to_string())?
    }

    /// [`Session::save_blocking`].
    pub fn save_blocking(&self, dir: &Path, timeout: Duration) -> Result<SaveMeta, String> {
        let threads = self.threads.upgrade().ok_or("the session is gone")?;
        let (tx, rx) = mpsc::channel();
        threads
            .to_sim
            .send(ToSim::Save(dir.to_path_buf(), Some(tx)))
            .map_err(|_| "the session has stopped".to_string())?;
        drop(threads);
        rx.recv_timeout(timeout).map_err(|_| "the save did not finish in time".to_string())?
    }
}

impl Session {
    pub(crate) fn spawn_sim_worker<F>(&self, name: String, work: F) -> std::io::Result<JoinHandle<()>>
    where F: FnOnce() + Send + 'static {
        let placement = self.placement.clone();
        std::thread::Builder::new().name(name).spawn(move || {
            placement.place_sim();
            work();
        })
    }

    /// A session with no world yet.
    pub fn new(options: SessionOptions) -> Session {
        Self::with_placement(options, crate::HostedCpus::default())
    }

    /// Place simulation workers on the cores left by the hosted presenter's reserve.
    pub fn with_placement(mut options: SessionOptions, placement: crate::HostedCpus) -> Session {
        let (terrain_tries, placement_tries) = (options.terrain_tries, options.placement_tries);
        #[cfg(test)]
        let accept = options.accept;
        let editor = Arc::new(Mutex::new(Editor::default()));
        let hub = Hub::new();
        let shared = Arc::new(Shared {
            editor: editor.clone(),
            plants_wanted: hub.watches.wanted(),
            plants_fetching: AtomicUsize::new(0),
            #[cfg(test)]
            plant_walks: AtomicU64::new(0),
            #[cfg(test)]
            before_register: Mutex::new(()),
            hub: Mutex::new(hub),
            text: Mutex::new((String::new(), None)),
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            speed_bits: AtomicU64::new(options.speed.to_bits()),
            tick: AtomicU64::new(0),
            stepped: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            loading: AtomicBool::new(false),
            view_hold: AtomicBool::new(false),
            load: LoadMeter::default(),
            saving: AtomicBool::new(false),
            step_ns: AtomicU64::new(0),
            step_peak_ns: AtomicU64::new(0),
            steps: AtomicU64::new(0),
            feed_ns: AtomicU64::new(0),
            feed_updates: AtomicU64::new(0),
            feed_subscribers: AtomicUsize::new(options.feed as usize),
            feed_full: AtomicBool::new(false),
            vitals_ns: AtomicU64::new(0),
            vitals_peak_ns: AtomicU64::new(0),
            stages: Default::default(),
            home: Mutex::new(None),
        });
        let (to_sim, sim_rx) = mpsc::channel();
        let (to_reader, reader_rx) = mpsc::channel();
        let ingest = {
            let shared = shared.clone();
            let max = options.max_events;
            std::thread::Builder::new()
                .name("cubarium-session-ingest".into())
                .spawn(move || ingest_main(reader_rx, &shared, max))
                .expect("spawning the session's ingest thread")
        };
        let sim = {
            let cpus = placement.clone();
            let shared = shared.clone();
            // The loop decodes whole saves and grown caches (a load decodes the animal layer,
            // building the default animal config inside the decoder, `store::load_grown`), and
            // its unoptimised frames came to just over the 2 MiB a spawned thread gets by default:
            // a grown cache's load overflowed it (ARRIVAL-2, measured under gdb: 2.09 MB deep).
            // The main thread's 8 MiB.
            std::thread::Builder::new()
                .name("cubarium-session-loop".into())
                .stack_size(LOOP_STACK_BYTES)
                .spawn(move || {
                    options.worker_reserve = cpus.place_loop(options.worker_reserve);
                    Loop::new(options, to_reader, shared).main(sim_rx)
                })
                .expect("spawning the session's loop")
        };
        let candidates = Arc::new(Mutex::new(Candidates::default()));
        let job = Arc::new(Mutex::new(None));
        Session {
            placement,
            threads: Arc::new(Threads {
                to_sim: to_sim.clone(),
                handles: Mutex::new(vec![sim, ingest]),
                workers: Mutex::new(Vec::new()),
                candidates: candidates.clone(),
                job: job.clone(),
                editor: editor.clone(),
            }),
            to_sim,
            shared,
            candidates,
            job,
            workers: Arc::new(AtomicUsize::new(0)),
            terrain_tries,
            placement_tries,
            tickets: Mutex::new(Tickets::default()),
            editor,
            #[cfg(test)]
            accept,
        }
    }

    /// A handle that stops this session's threads from elsewhere ([`SessionStop`]).
    pub fn stopper(&self) -> SessionStop {
        SessionStop { threads: Arc::downgrade(&self.threads), shared: Arc::downgrade(&self.shared) }
    }

    fn send(&self, m: ToSim) {
        let _ = self.to_sim.send(m);
    }

    // --- Lifecycle ------------------------------------------------------------------

    /// Start drawing `count` **terrain** candidates from `spec`, in parallel: bare worlds,
    /// each checked for room for the founders ([`crate::founding::terrain_candidate`]),
    /// nothing founded. Candidate `k` takes `spec.seed + k` when a seed is given, else its
    /// own drawn one. Replaces any earlier candidates, and stops their draws and any
    /// founding in flight. Refused at once only for a spec that does not parse.
    pub fn generate_candidates(&self, spec: &WorldSpec, count: usize) -> Result<(), String> {
        let seeds: Vec<Option<u64>> = (0..count).map(|k| spec.seed.map(|s| s.wrapping_add(k as u64))).collect();
        self.generate_candidates_seeded(spec, &seeds)
    }

    /// [`Session::generate_candidates`] with each candidate's seed named: one candidate per
    /// entry, `Some(seed)` that terrain (kept whatever its lake and feasibility say, as an
    /// asked seed is), `None` a drawn one. What the picker's water slider does to bring the
    /// same terrains back at another water level. `spec.seed` is not read.
    pub fn generate_candidates_seeded(&self, spec: &WorldSpec, seeds: &[Option<u64>]) -> Result<(), String> {
        let count = seeds.len();
        let params = spec.sim_params().map_err(|e| format!("{e:#}"))?;
        self.cancel_founding();
        let mut c = self.candidates.lock().map_err(|_| "the candidate list is poisoned")?;
        c.cancel.store(true, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        c.cancel = cancel.clone();
        c.batch += 1;
        let batch = c.batch;
        c.spec = Some(spec.clone());
        c.params = Some(params.clone());
        c.list = (0..count)
            .map(|index| {
                let seed = seeds[index];
                Candidate {
                    slot: Slot::Generating,
                    info: CandidateInfo {
                        index,
                        state: "generating".into(),
                        seed,
                        label: None,
                        error: None,
                        summary: None,
                        populations: None,
                        terrain: None,
                        feasible: None,
                        notes: Vec::new(),
                    },
                }
            })
            .collect();
        drop(c);
        for index in 0..count {
            let mut spec = spec.clone();
            spec.seed = seeds[index];
            let params = params.clone();
            let list = self.candidates.clone();
            let cancel = cancel.clone();
            let busy = Busy::start(&self.workers);
            let tries = self.terrain_tries;
            let h = self.spawn_sim_worker(format!("cubarium-candidate-{index}"), move || {
                    let _busy = busy;
                    let go_on = || !cancel.load(Ordering::Relaxed);
                    let made = terrain_candidate(&params, &spec, tries, &go_on);
                    let Ok(mut c) = list.lock() else { return };
                    if c.batch != batch {
                        return;
                    }
                    let Some(cand) = c.list.get_mut(index) else { return };
                    if cand.info.state != "generating" {
                        return;
                    }
                    match made {
                        Ok((p, note)) => {
                            cand.info.state = "ready".into();
                            cand.info.seed = Some(note.seed);
                            cand.info.label = Some(p.label.clone());
                            cand.info.terrain = Some(format!("{:016x}", p.world.terrain_hash()));
                            cand.info.feasible = note.feasibility.as_ref().map(|a| a.accepted);
                            cand.info.notes = note.warnings;
                            cand.info.summary = Some(cubarium_observatory::query::summary(&p.world, &p.label));
                            cand.info.populations = Some(cubarium_observatory::query::populations(&p.flora, &p.fauna));
                            cand.slot = Slot::Ready(Arc::new(p));
                        }
                        Err(_) if !go_on() => {
                            cand.info.state = "cancelled".into();
                            cand.slot = Slot::Failed("cancelled".into());
                        }
                        Err(e) => {
                            cand.info.state = "failed".into();
                            cand.info.error = Some(e.clone());
                            cand.slot = Slot::Failed(e);
                        }
                    }
                })
                .map_err(|e| format!("spawning a candidate: {e}"))?;
            self.threads.track(h);
        }
        Ok(())
    }

    /// The candidates and what each is doing.
    pub fn candidates(&self) -> Vec<CandidateInfo> {
        self.candidates
            .lock()
            .map(|c| c.list.iter().map(|x| x.info.clone()).collect())
            .unwrap_or_default()
    }

    /// A whole view of a ready candidate (every chunk; a bare terrain has no organisms),
    /// for a thumbnail or to pan across before choosing. `None` while it is being drawn.
    ///
    /// Built outside the candidate list's lock, from the candidate's shared world: it walks
    /// every chunk, which on a wide world takes a while. A world view drawn by the renderer
    /// needs none of it ([`Session::candidate_ready`]).
    pub fn candidate_view(&self, index: usize) -> Option<View> {
        let p = self.candidate_source().get(index)?;
        Some(View::whole(&p.world, &p.flora, &p.fauna, 0))
    }

    /// Whether candidate `index` is ready (drawn, and its world held): what a world view
    /// needs before it renders the candidate through [`Session::candidate_source`].
    pub fn candidate_ready(&self, index: usize) -> bool {
        self.candidates
            .lock()
            .is_ok_and(|c| c.list.get(index).is_some_and(|x| matches!(x.slot, Slot::Ready(_))))
    }

    /// **Found candidate `index` on its own terrain and run it** once founded. Returns at
    /// once; the founding runs on a thread of its own and is followed through
    /// [`Session::founding`]. Its terrain is never changed: a refused placement is tried
    /// again on the same terrain ([`cubarium_voxel_sim::found::found_terrain`]), and when
    /// every try is refused the founding fails with a plain message and the candidates
    /// stay. Once founded the world is installed in place of whatever was running and the
    /// candidates are dropped. Refused at once while another founding runs.
    pub fn promote(&self, index: usize) -> Result<(), String> {
        self.promote_into(index, None)
    }

    /// Found a candidate with its persistent home attached when it is installed.
    pub fn promote_into(&self, index: usize, home: Option<PathBuf>) -> Result<(), String> {
        let mut slot = self.job.lock().map_err(|_| "the founding is poisoned")?;
        if slot.as_ref().is_some_and(|j| j.info.lock().is_ok_and(|i| i.state == "founding")) {
            return Err("a world is already being founded".into());
        }
        let c = self.candidates.lock().map_err(|_| "the candidate list is poisoned")?;
        let Some(cand) = c.list.get(index) else {
            return Err(format!("no candidate {index}"));
        };
        let world = match &cand.slot {
            Slot::Generating => return Err(format!("candidate {index} is still being drawn")),
            Slot::Failed(e) => return Err(format!("candidate {index} failed: {e}")),
            Slot::Ready(p) => p.world.clone(),
        };
        let (Some(spec), Some(params), Some(seed)) = (c.spec.clone(), c.params.clone(), cand.info.seed) else {
            return Err(format!("candidate {index} has no spec"));
        };
        let batch = c.batch;
        let terrain = cand.info.terrain.clone();
        drop(c);
        let tries = self.placement_tries.max(1);
        let job = Arc::new(Job {
            info: Mutex::new(FoundingInfo {
                state: "founding".into(),
                candidate: Some(index),
                seed: Some(seed),
                terrain,
                attempts: tries,
                ..FoundingInfo::default()
            }),
            cancel: AtomicBool::new(false),
            started: Instant::now(),
            shower_typical: shower_typical(&params),
            #[cfg(test)]
            accept: self.accept,
            #[cfg(not(test))]
            accept: None,
        });
        *slot = Some(job.clone());
        drop(slot);
        let list = self.candidates.clone();
        let to_sim = self.to_sim.clone();
        let busy = Busy::start(&self.workers);
        let h = self.spawn_sim_worker(format!("cubarium-founding-{index}"), move || {
                let _busy = busy;
                let outcome = found_picked(world, seed, &params, &spec, tries, &job);
                // The job's lock decides between this ending and a cancel: whichever takes
                // it first is what happened.
                let Ok(mut info) = job.info.lock() else { return };
                info.elapsed_s = job.started.elapsed().as_secs_f64();
                if info.state != "founding" || job.cancel.load(Ordering::SeqCst) {
                    info.state = "cancelled".into();
                    return;
                }
                match outcome {
                    Outcome::Founded(p) => {
                        let Ok(mut c) = list.lock() else { return };
                        if c.batch != batch {
                            info.state = "cancelled".into();
                            return;
                        }
                        c.list.clear();
                        c.batch += 1;
                        drop(c);
                        info.state = "done".into();
                        info.progress = 1.0;
                        // The founded world's own terrain: the picked one's, which a reader
                        // can check against the candidate's `terrain`.
                        info.terrain = Some(format!("{:016x}", p.world.terrain_hash()));
                        info.label = Some(p.label.clone());
                        let _ = to_sim.send(ToSim::Install(p, home));
                    }
                    Outcome::Refused(why) | Outcome::Failed(why) => {
                        info.state = "failed".into();
                        info.error = Some(why);
                    }
                    Outcome::Rejected(why) => {
                        info.state = "rejected".into();
                        info.error = Some(why.to_string());
                        info.terrain_rejection = Some(why);
                    }
                    Outcome::Cancelled => info.state = "cancelled".into(),
                }
            })
            .map_err(|e| format!("spawning the founding: {e}"))?;
        self.threads.track(h);
        Ok(())
    }

    /// Found a saved map asynchronously, with today's ecology from `spec` and a separate
    /// world home. Geometry, climate and water come exclusively from the map, never spec.
    /// Follow through `founding()` and stop through `cancel()`, as for a candidate.
    pub fn found_map_into(&self, dir: &Path, spec: &WorldSpec, home: Option<PathBuf>) -> Result<(), String> {
        if !dir.is_absolute() {
            return Err("map_path: expected an absolute map directory".into());
        }
        if home.as_ref().is_some_and(|h| h.starts_with(dir)) {
            return Err("map_home: the world's home must be outside the source map".into());
        }
        let mut slot = self.job.lock().map_err(|_| "the founding is poisoned")?;
        if slot.as_ref().is_some_and(|j| j.info.lock().is_ok_and(|i| i.state == "founding")) {
            return Err("a world is already being founded".into());
        }
        let tries = self.placement_tries.max(1);
        let job = Arc::new(Job {
            info: Mutex::new(FoundingInfo { state: "founding".into(), attempts: tries,
                ..FoundingInfo::default() }),
            cancel: AtomicBool::new(false), started: Instant::now(),
            shower_typical: shower_typical(&SimParams::default()), accept: None,
        });
        *slot = Some(job.clone());
        drop(slot);
        let dir = dir.to_path_buf();
        let spec = spec.clone();
        let list = self.candidates.clone();
        let batch = list.lock().map_err(|_| "the candidate list is poisoned")?.batch;
        let to_sim = self.to_sim.clone();
        let busy = Busy::start(&self.workers);
        let h = self.spawn_sim_worker("cubarium-map-founding".into(), move || {
            let _busy = busy;
            let name = cubarium_voxel::map::read_info(&dir).map(|i| i.name)
                .unwrap_or_else(|_| dir.file_name().unwrap_or_default().to_string_lossy().into_owned());
            let outcome = crate::founding::found_saved(&dir, &spec, tries, &job);
            let Ok(mut info) = job.info.lock() else { return };
            info.elapsed_s = job.started.elapsed().as_secs_f64();
            if info.state != "founding" || job.cancel.load(Ordering::SeqCst) {
                info.state = "cancelled".into();
                return;
            }
            match outcome {
                Outcome::Founded(p) => {
                    let Ok(mut c) = list.lock() else { return };
                    if c.batch != batch {
                        info.state = "cancelled".into();
                        return;
                    }
                    c.cancel.store(true, Ordering::SeqCst);
                    c.list.clear();
                    c.batch += 1;
                    drop(c);
                    info.state = "done".into();
                    info.progress = 1.0;
                    info.terrain = Some(format!("{:016x}", p.world.terrain_hash()));
                    info.label = Some(p.label.clone());
                    let _ = to_sim.send(ToSim::Install(p, home));
                }
                Outcome::Refused(why) | Outcome::Failed(why) => {
                    info.state = "failed".into();
                    info.error = Some(format!("Map “{name}”: {why}"));
                }
                Outcome::Rejected(why) => {
                    info.state = "rejected".into();
                    info.error = Some(format!("Map “{name}”: {why}"));
                    info.terrain_rejection = Some(why);
                }
                Outcome::Cancelled => info.state = "cancelled".into(),
            }
        }).map_err(|e| format!("spawning the map founding: {e}"))?;
        self.threads.track(h);
        Ok(())
    }

    /// The picked candidate's founding: `state` `idle` before any, else `founding`,
    /// `done`, `failed` (with `error`) or `cancelled`, and while founding its stage,
    /// progress and placement try ([`FoundingInfo`]).
    pub fn founding(&self) -> FoundingInfo {
        let job = self.job.lock().ok().and_then(|j| j.clone());
        match job {
            None => FoundingInfo { state: "idle".into(), ..FoundingInfo::default() },
            Some(j) => {
                let mut info = j.info.lock().map(|i| i.clone()).unwrap_or_default();
                if info.state == "founding" {
                    info.elapsed_s = j.started.elapsed().as_secs_f64();
                }
                info
            }
        }
    }

    /// **Stop what is being made**: the candidates still being drawn (they become
    /// `cancelled`; ready ones stay) and the founding in flight (`cancelled`, nothing
    /// installed). Their threads stop at the next draw or the next tick.
    pub fn cancel(&self) {
        self.editor.lock().unwrap_or_else(|e| e.into_inner()).cancel();
        if let Ok(mut c) = self.candidates.lock() {
            c.cancel.store(true, Ordering::SeqCst);
            for cand in c.list.iter_mut().filter(|x| x.info.state == "generating") {
                cand.info.state = "cancelled".into();
                cand.slot = Slot::Failed("cancelled".into());
            }
        }
        self.cancel_founding();
    }

    fn cancel_founding(&self) {
        let job = self.job.lock().ok().and_then(|j| j.clone());
        if let Some(j) = job {
            j.cancel.store(true, Ordering::SeqCst);
            if let Ok(mut info) = j.info.lock()
                && info.state == "founding"
            {
                info.state = "cancelled".into();
                info.elapsed_s = j.started.elapsed().as_secs_f64();
            }
        }
    }

    /// Candidate and founding threads still running (a cancelled one until it notices).
    pub fn workers(&self) -> usize {
        self.workers.load(Ordering::SeqCst)
    }

    /// Install a world made elsewhere (a tool, a test) in place of whatever was running.
    pub fn install(&self, prepared: Prepared) {
        self.drop_tickets(Lost::Replaced);
        self.send(ToSim::Install(Box::new(prepared), None));
    }

    /// Load the save in `dir` in place of whatever is running. Returns at once; the world
    /// changes when it has loaded ([`Status::generation`]), and a failure — a save from
    /// another version is refused with a plain error — leaves the running world alone and
    /// is told as a `load_failed` notice.
    pub fn load(&self, dir: &Path) {
        self.load_with_home(dir, dir);
    }

    /// Load a snapshot while attaching its world's persistent home in the same install.
    pub fn load_with_home(&self, dir: &Path, home: &Path) {
        self.drop_tickets(Lost::Replaced);
        self.shared.load.queue();
        self.shared.loading.store(true, Ordering::SeqCst);
        self.send(ToSim::Load(dir.to_path_buf(), Some(home.to_path_buf()), None, None));
    }

    /// [`Session::load`], waiting up to `timeout` for the outcome.
    pub fn load_blocking(&self, dir: &Path, timeout: Duration) -> Result<(), String> {
        self.load_blocking_inner(dir, timeout, None)
    }

    /// Load a save and edit its world before it is installed or advances a tick.
    pub fn load_blocking_edited(
        &self, dir: &Path, timeout: Duration, edit: impl FnOnce(&mut World) -> anyhow::Result<()> + Send + 'static,
    ) -> Result<(), String> {
        self.load_blocking_inner(dir, timeout, Some(Box::new(edit)))
    }

    fn load_blocking_inner(&self, dir: &Path, timeout: Duration, edit: Option<LoadWorldEdit>) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.drop_tickets(Lost::Replaced);
        self.shared.load.queue();
        self.shared.loading.store(true, Ordering::SeqCst);
        self.send(ToSim::Load(dir.to_path_buf(), Some(dir.to_path_buf()), Some(tx), edit));
        rx.recv_timeout(timeout).map_err(|_| "the load did not finish in time".to_string())?
    }

    /// Save the whole world into `dir` (made if missing), with its `meta.json`. Returns at
    /// once; the world is copied at the loop's next command point and written off it, and
    /// the outcome is told as a `saved` or `save_failed` notice. Once written, `dir` is the
    /// world's [`Session::home`].
    pub fn save(&self, dir: &Path) {
        self.send(ToSim::Save(dir.to_path_buf(), None));
    }

    /// Save an app-owned snapshot without changing the running world's persistent home.
    pub fn save_snapshot(&self, dir: &Path) {
        self.send(ToSim::Snapshot(dir.to_path_buf(), None));
    }

    /// Update the current world's home after an app-owned directory rename.
    pub fn attach_home(&self, dir: &Path) {
        let generation = self.shared.generation.load(Ordering::SeqCst);
        self.shared.set_home(generation, Some(dir.to_path_buf()));
    }

    /// [`Session::save`], waiting up to `timeout` for the write.
    pub fn save_blocking(&self, dir: &Path, timeout: Duration) -> Result<SaveMeta, String> {
        let (tx, rx) = mpsc::channel();
        self.send(ToSim::Save(dir.to_path_buf(), Some(tx)));
        rx.recv_timeout(timeout).map_err(|_| "the save did not finish in time".to_string())?
    }

    /// Where the running world was last loaded from or saved into by [`Session::load`] or
    /// [`Session::save`] (and their blocking forms); `None` for a world founded here, or none
    /// running. A console `save` does not count.
    pub fn home(&self) -> Option<PathBuf> {
        self.shared.home()
    }

    /// Stop and drop the running world; the session stays, empty.
    pub fn close(&self) {
        self.drop_tickets(Lost::Closed);
        self.send(ToSim::Close);
    }

    /// Follow the running world on the loop's thread ([`LoopHook`]); `None` removes the
    /// hook (it is dropped on the loop). A hook set while a world runs is told about it at
    /// once ([`LoopHook::installed`]).
    pub fn set_hook(&self, hook: Option<Box<dyn LoopHook>>) {
        self.send(ToSim::Hook(hook));
    }

    /// A handle on the candidates that outlives this borrow: a renderer reads a candidate
    /// world through it from a thread of its own ([`CandidateSource::with`]).
    pub fn candidate_source(&self) -> CandidateSource {
        CandidateSource(self.candidates.clone())
    }

    // --- Run control ----------------------------------------------------------------

    /// A run command, the dashboard's and the console's own.
    pub fn command(&self, command: cubarium_observatory::Command) {
        self.send(ToSim::Line(console_line(command)));
    }

    /// A console line ([`crate::COMMANDS`]); its reply comes back as a `console` notice.
    /// `edit {json}` is a world edit; its JSON reply comes back as an `edit` notice.
    pub fn console(&self, line: &str) {
        self.send(ToSim::Line(line.to_string()));
    }

    /// **A world edit** (WORLD-EDIT, `cubarium_voxel_sim::edit::command`: place, remove,
    /// lift, set down and move animals and plants, paint and clear cover, thin, populate,
    /// pick), applied at the loop's next command point, waiting up to `timeout` for its JSON
    /// reply: `{"ok": true, …ids}` or `{"ok": false, "refused": reason}`.
    /// Colony edits use CONTRACT’s `EditEnvelope` and return `EditReply` instead.
    pub fn edit(&self, cmd: &Value, timeout: Duration) -> Result<Value, String> {
        let (tx, rx) = mpsc::channel();
        self.send(ToSim::Edit(cmd.clone(), Some(tx)));
        rx.recv_timeout(timeout).map_err(|_| "the edit did not finish in time".to_string())
    }

    /// [`Session::edit`] without the wait, for a caller on a frame clock: the edit goes to
    /// the loop now and its reply is taken later with [`Session::take_reply`]. Returns the
    /// ticket at once. See [`crate::replies`] for how long a ticket lives.
    pub fn edit_send(&self, cmd: &Value) -> u64 {
        let (tx, rx) = mpsc::channel();
        self.send(ToSim::Edit(cmd.clone(), Some(tx)));
        self.tickets().wait(Source::Edit(rx))
    }

    /// [`Session::query`] without the wait: the loop-bound reads (`colony`, `colonist`,
    /// `jobs_at`) go to the loop now; any other read is answered at once and its ticket is
    /// ready on the first take. A refusal (bad arguments, or `pick`, which is an edit: send
    /// it with [`Session::edit_send`]) is the ticket's ready `Err`. Returns the ticket.
    pub fn query_send(&self, name: &str, args: &Value) -> u64 {
        if name == "pick" {
            return self.tickets().ready(Err("`pick` is an edit: send {\"op\": \"pick\", …} with edit_send".into()));
        }
        match self.loop_read(name, args) {
            Ok(Some(rx)) => self.tickets().wait(Source::Read(rx)),
            Ok(None) => {
                let reply = self.query(name, args);
                self.tickets().ready(reply)
            }
            Err(e) => self.tickets().ready(Err(e)),
        }
    }

    /// The reply for a ticket from [`Session::edit_send`] or [`Session::query_send`]:
    /// [`Reply::Pending`] until the loop has answered, then the answer once; a ticket that
    /// will never be answered is [`Reply::Lost`] once. Never waits.
    pub fn take_reply(&self, ticket: u64) -> Reply {
        self.tickets().take(ticket)
    }

    fn tickets(&self) -> std::sync::MutexGuard<'_, Tickets> {
        self.tickets.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn drop_tickets(&self, why: Lost) {
        self.editor.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.tickets().drop_waiting(why);
    }

    /// Age every ticket (tests of the lifetime rule).
    #[cfg(test)]
    pub(crate) fn age_tickets(&self, by: Duration) {
        self.tickets().age(by);
    }

    #[cfg(test)]
    pub(crate) fn ticket_count(&self) -> usize {
        self.tickets().len()
    }

    /// Send a loop-bound read (`colony`, `colonist`, `jobs_at`) and return where its answer
    /// will come; `None` for any other name; `Err` for bad arguments (nothing sent).
    fn loop_read(&self, name: &str, args: &Value) -> Result<Option<Receiver<Result<Value, String>>>, String> {
        let (tx, rx) = mpsc::channel();
        match name {
            "colony" | "colonist" => {
                let id = if name == "colonist" {
                    Some(
                        args.get("id")
                            .and_then(Value::as_u64)
                            .ok_or("`colonist` wants {\"id\": N}")?,
                    )
                } else {
                    None
                };
                self.send(ToSim::ColonyQuery(id, tx));
            }
            "jobs_at" => {
                let cell = serde_json::from_value::<[i64; 3]>(args.get("cell").cloned().ok_or("`jobs_at` wants {cell: [x,y,z], animal: id or -1}")?)
                    .map_err(|e| format!("invalid jobs_at cell: {e}"))?;
                // An id, or −1 / absent for none.
                let id_or_none = |key: &str| -> Result<Option<u64>, String> {
                    match args.get(key) {
                        None | Some(Value::Null) => Ok(None),
                        Some(v) if v.as_i64() == Some(-1) => Ok(None),
                        // MYC-DRAW: an id past `i64::MAX` (a troop cap's draw id) comes from
                        // Godot as its two's-complement negative.
                        Some(v) => v
                            .as_u64()
                            .or_else(|| v.as_i64().filter(|&i| i < -1).map(|i| i as u64))
                            .map(Some)
                            .ok_or_else(|| format!("jobs_at {key} must be an id or -1")),
                    }
                };
                let animal = id_or_none("animal")?;
                let stand = id_or_none("stand")?;
                let face = match id_or_none("face")? {
                    None => None,
                    Some(f) if f <= 5 => Some(f as u8),
                    Some(_) => return Err("jobs_at face must be 0..=5 or -1".into()),
                };
                self.send(ToSim::JobsAt(JobsAtArgs { cell, animal, stand, face }, tx));
            }
            "readiness" => self.send(ToSim::Readiness(tx)),
            // PLAN-LAYER: `{chunks: [n…]}` optional.
            "plan" => {
                let chunks = match args.get("chunks") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(serde_json::from_value::<Vec<u32>>(v.clone()).map_err(|e| format!("invalid plan chunks: {e}"))?),
                };
                self.send(ToSim::PlanQuery(chunks, tx));
            }
            // PLAN-VIEW: the plan view's reads.
            "blueprint_preview" | "buildings" | "order_cells" | "building_at" => self.send(ToSim::PlanView(PlanViewRead::parse(name, args)?, tx)),
            _ => return Ok(None),
        }
        Ok(Some(rx))
    }

    // --- Reading --------------------------------------------------------------------

    /// The run as it stands.
    pub fn status(&self) -> Status {
        self.shared.status()
    }

    /// **LOAD-HOLD: hold the world still while the app's view loads** (Wrysk, 2026-12-05:
    /// "can we pause the sim until the world finishes loading?"). While held, the loop steps
    /// no tick of a living world (installed now or later), so the graphics load has the CPU;
    /// everything else goes on as for a paused world: commands, edits and saves at every
    /// command point, the loop hook's install and its period calls (a renderer's first
    /// version is posted at the next period, paused or not), the feed and publications. The
    /// hook's clock reads paused while held, so a renderer's frame clock and wind stand still.
    ///
    /// Separate from the player's pause: `paused`, `speed` and pending single steps are
    /// neither read nor changed, and on release the world goes on as they say. Nothing sets
    /// the hold but this call (a session never asked steps as it always did), and only
    /// `set_view_hold(false)` clears it: the app owns every release. A map editor's world is
    /// never held (its water runs on its own switch).
    pub fn set_view_hold(&self, on: bool) {
        self.shared.view_hold.store(on, Ordering::SeqCst);
    }

    /// Whether [`Session::set_view_hold`] holds the world now.
    pub fn view_held(&self) -> bool {
        self.shared.view_hold.load(Ordering::SeqCst)
    }

    /// TOP-BAR: the slowest tick the loop stepped since the last call, milliseconds (0 when
    /// none was stepped), and starts the next span. One reader (the dev panel's readout):
    /// a second reader would split the spans between them.
    pub fn take_step_peak_ms(&self) -> f64 {
        self.shared.step_peak_ns.swap(0, Ordering::Relaxed) as f64 / 1e6
    }

    /// **The loop's time by stage** (WRAP-APP-4), over the session, read without waiting on
    /// the loop: what a probe differences to see where a tick's wall time goes beside the step.
    pub fn loop_stages(&self) -> LoopStages {
        LoopStages(std::array::from_fn(|i| self.shared.stages[i].load(Ordering::Relaxed)))
    }

    /// **Ask for the view feed** (RB-FEED). The loop builds the feed only while at least one
    /// subscription is held; each call adds one, [`Session::unsubscribe_view`] drops one.
    /// Every subscription makes the loop's next period send every chunk and the frame. Until
    /// that whole view reaches the hub, [`Session::take_view`] hands out no chunks and no
    /// frame, so the first take with content after subscribing is full: never a delta without
    /// its base, nor chunks left from an earlier subscription.
    ///
    /// [`Session::take_view`] is destructive, so the view has **one reader**. Several
    /// subscriptions keep the feed running, but two readers taking in turn split the deltas
    /// between them; a second reader needs its own session view (none exists today).
    pub fn subscribe_view(&self) {
        // Mark the hub first: a whole view built for an earlier request may still clear the
        // mark, and that is fine (it is whole); one built for this request lands after.
        if let Ok(mut h) = self.shared.hub.lock() {
            h.awaiting_full = true;
            h.chunks.clear();
            h.frame = None;
            h.full = false;
        }
        self.shared.feed_subscribers.fetch_add(1, Ordering::SeqCst);
        self.shared.feed_full.store(true, Ordering::SeqCst);
    }

    /// Drop one view subscription ([`Session::subscribe_view`]); the last one stops the feed.
    /// Without a subscription to drop, nothing changes.
    pub fn unsubscribe_view(&self) {
        let _ = self.shared.feed_subscribers.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    }

    /// Whether the loop builds the view feed: some subscription is held.
    pub fn view_subscribed(&self) -> bool {
        self.shared.feed_subscribers.load(Ordering::SeqCst) > 0
    }

    /// The chunks that changed since the last take — every chunk on the first take after a
    /// world is installed or a subscription begins — and the newest frame. Without a
    /// subscription ([`Session::subscribe_view`]) only the world's shape.
    pub fn take_view(&self) -> View {
        let Ok(mut h) = self.shared.hub.lock() else {
            return View::default();
        };
        if h.awaiting_full {
            return View {
                generation: h.generation,
                dims: h.dims,
                chunk_dims: h.chunk_dims,
                voxel_m: h.voxel_m,
                ..View::default()
            };
        }
        let chunks = std::mem::take(&mut h.chunks);
        let full = std::mem::replace(&mut h.full, false);
        let view = View {
            generation: h.generation,
            dims: h.dims,
            chunk_dims: h.chunk_dims,
            voxel_m: h.voxel_m,
            full,
            chunks: Vec::new(),
            frame: h.frame.clone(),
        };
        drop(h);
        let mut list: Vec<(u32, ChunkData)> = chunks.into_iter().collect();
        list.sort_unstable_by_key(|(k, _)| *k);
        View { chunks: list.into_iter().map(|(_, c)| c).collect(), ..view }
    }

    /// The life events (birth, meal, kill, injury, death and the rest) since the last take,
    /// oldest first.
    pub fn take_events(&self) -> Vec<LifeEvent> {
        self.shared
            .hub
            .lock()
            .map(|mut h| h.events.drain(..).collect())
            .unwrap_or_default()
    }

    /// Console replies and save and load outcomes since the last take, oldest first.
    pub fn take_notices(&self) -> Vec<Notice> {
        self.shared
            .hub
            .lock()
            .map(|mut h| h.notices.drain(..).collect())
            .unwrap_or_default()
    }

    /// Replace watch policy; existing observations are discarded so periods never mix.
    pub fn set_watch_config(&self, config: crate::watch::WatchConfig) -> Result<(), String> {
        self.shared
            .hub
            .lock()
            .map_err(|_| "the session hub is poisoned")?
            .watches
            .configure(config)
    }

    /// Hook for future stores: the caller supplies the surroundings in metres.
    /// Use a stable store key; unregister it when the store is removed.
    pub fn watch_store(
        &self,
        key: &str,
        bounds: crate::watch::PatchBox,
        label: &str,
    ) -> Result<(), String> {
        {
            let mut h = self
                .shared
                .hub
                .lock()
                .map_err(|_| "the session hub is poisoned")?;
            let snap = h.snapshot.clone().ok_or("nothing has been published yet")?;
            if h.watches.plants_fresh() {
                return h.watches.register(format!("store:{key}"), bounds, label.into(), true, &snap);
            }
        }
        let _fetch = self.shared.fetching_plants();
        let fresh = self.fresh_plants()?;
        #[cfg(test)]
        drop(self.shared.before_register.lock());
        let mut h = self.shared.hub.lock().map_err(|_| "the session hub is poisoned")?;
        if h.generation != fresh.generation {
            return Err("the world changed; ask again".into());
        }
        h.watches
            .register_with(format!("store:{key}"), bounds, label.into(), true, &fresh.snapshot, Some(&fresh.plants))
    }

    /// TICK-TAILS: a publication made now with its plant sites, for a watch registered while
    /// the hub holds none fresh (no publication walks the plants while nothing watches). At
    /// the loop's next command point, like `colony`; waits up to five seconds without a hub lock.
    fn fresh_plants(&self) -> Result<PlantsReply, String> {
        let (tx, rx) = mpsc::channel();
        self.send(ToSim::Plants(tx));
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| "the plant sites read did not finish in time".to_string())?
    }

    pub fn unwatch_store(&self, key: &str) -> Result<(), String> {
        self.shared
            .hub
            .lock()
            .map_err(|_| "the session hub is poisoned")?
            .watches
            .remove(&format!("store:{key}"));
        Ok(())
    }

    /// **A query** over the latest published snapshot, as a serde value:
    /// `summary`, `clock`, `environment`, `populations`, `run`, `snapshot`, `animals`,
    /// `animal` (`{"id": N}`: the body and its life history), `history`
    /// (`{"since": tick}` optional), `counts` (`{"since": tick, "after_s": s, "limit": n}`
    /// optional: every species' count over ten game days, in pages, and today's births and
    /// deaths, [`crate::counts`]), `species`, `status`, `candidates`, `founding`, `saves`
    /// (`{"dir": path}`: the save slots under it, read without loading any), `presets`
    /// (the landform and climate presets a [`WorldSpec`] can name), `vitals`
    /// (`{"since": minute}` optional: the study recorder's per-minute rows, [`VitalsRing`]),
    /// `guide` (the field guide's per-species facts from the running world's config,
    /// [`crate::guide`]), `patch` (`{box: {min: [x,y,z], max: [x,y,z]}, label?: string}`,
    /// metres). Querying a patch watches it until eviction or world replacement. Its
    /// stocks use organic material units; `other_eaters_seen` lists every eater lineage
    /// seen in the box, including the asked lineage, counting samples with each present
    /// over the comparison hour, not unique animals or proven meals.
    /// `change_1h` is null until a comparison row exists.
    /// `colony` and `colonist` (`{id}`) read CONTRACT’s reply types at the next command
    /// point, including edits while paused; they wait up to five seconds without a hub lock.
    /// `plan` (PLAN-LAYER, `{chunks: [n…]}` optional) is read the same way: the plan's pieces
    /// and its cells, sparse, by index chunk (`colony::query::PlanReply`).
    /// `readiness` (SUMMON-READY) is read the same way: the running world's readiness report
    /// for the landing party (`cubarium_voxel_colony::readiness::Readiness`) plus `why`, its
    /// plain words when it is not ready (empty when it is).
    pub fn query(&self, name: &str, args: &Value) -> Result<Value, String> {
        match name {
            "colony" | "colonist" | "jobs_at" | "readiness" | "plan" | "blueprint_preview" | "buildings" | "order_cells" | "building_at" => {
                let rx = self.loop_read(name, args)?.expect("a loop-bound read");
                let what = match name {
                    "jobs_at" => "jobs_at",
                    "readiness" => "readiness",
                    "plan" => "plan",
                    "blueprint_preview" | "buildings" | "order_cells" | "building_at" => name,
                    _ => "colony",
                };
                return rx
                    .recv_timeout(Duration::from_secs(5))
                    .map_err(|_| format!("the {what} query did not finish in time"))?;
            }
            "patch" => {
                {
                    let mut h = self.shared.hub.lock().map_err(|_| "the session hub is poisoned")?;
                    let snap = h.snapshot.clone().ok_or("nothing has been published yet")?;
                    if h.watches.plants_fresh() {
                        return h.watches.patch(args, &snap);
                    }
                }
                let _fetch = self.shared.fetching_plants();
                let fresh = self.fresh_plants()?;
                let mut h = self.shared.hub.lock().map_err(|_| "the session hub is poisoned")?;
                if h.generation != fresh.generation {
                    return Err("the world changed; ask again".into());
                }
                return h.watches.patch_with(args, &fresh.snapshot, &fresh.plants);
            }
            "species" => return Ok(crate::species_table()),
            "presets" => return Ok(crate::params::preset_table()),
            "status" => return Ok(to(&self.status())),
            "candidates" => return Ok(to(&self.candidates())),
            "founding" => return Ok(to(&self.founding())),
            "spec" => return spec_info(args),
            "saves" => {
                let dir = args.get("dir").and_then(Value::as_str).ok_or("`saves` wants {\"dir\": path}")?;
                return Ok(to(&store::list_saves(Path::new(dir))));
            }
            // The live world, not the snapshot: what stands near a point, for picking.
            "pick" => {
                let mut cmd = args.clone();
                if !cmd.is_object() {
                    return Err("`pick` wants {\"x_m\", \"y_m\", \"z_m\", \"radius_m\"?}".into());
                }
                cmd["op"] = json!("pick");
                let out = self.edit(&cmd, Duration::from_secs(5))?;
                return match out.get("picked") {
                    Some(p) => Ok(p.clone()),
                    None => Err(out.get("refused").and_then(Value::as_str).unwrap_or("pick failed").to_string()),
                };
            }
            _ => {}
        }
        let h = self.shared.hub.lock().map_err(|_| "the session hub is poisoned")?;
        match name {
            "history" => {
                let since = args.get("since").and_then(Value::as_u64);
                let samples: Vec<&Sample> = h.history.since(since).collect();
                return Ok(json!({ "config": h.history.config(), "samples": to(&samples) }));
            }
            "vitals" => return Ok(h.vitals.query(args.get("since").and_then(Value::as_f64))),
            "counts" => {
                let limit = args.get("limit").and_then(Value::as_u64).map(|n| n as usize);
                let page = h.counts.page(args.get("since").and_then(Value::as_u64), args.get("after_s").and_then(Value::as_f64), limit);
                return Ok(page);
            }
            "guide" => return h.guide.clone().ok_or_else(|| "no world is running".to_string()),
            "animal" => {
                let id = args.get("id").and_then(Value::as_u64).ok_or("`animal` wants {\"id\": N}")?;
                let life = h.book.record(id).cloned();
                let snap = h.snapshot.clone();
                drop(h);
                let body = snap.as_ref().and_then(|s| s.animals.iter().find(|a| a.row.id == id).cloned());
                if body.is_none() && life.is_none() {
                    return Err(format!("no animal {id} is alive or remembered"));
                }
                return Ok(json!({ "animal": to(&body), "life": to(&life) }));
            }
            _ => {}
        }
        let snap = h.snapshot.clone().ok_or("nothing has been published yet")?;
        drop(h);
        Ok(match name {
            "summary" => to(&snap.summary),
            "clock" => to(&snap.clock),
            "environment" => to(&snap.environment),
            "populations" => to(&snap.populations),
            "run" => to(&snap.run),
            "animals" => to(&snap.animals),
            "snapshot" => to(&*snap),
            other => {
                return Err(format!(
                    "unknown query `{other}`; known: summary clock environment populations run \
                     snapshot animals animal history counts vitals guide species status candidates founding spec saves presets pick patch colony colonist jobs_at readiness building_at"
                ));
            }
        })
    }

    /// The tick of the frame waiting for the next take, without taking it.
    #[cfg(test)]
    pub(crate) fn pending_frame_tick(&self) -> Option<u64> {
        self.shared.hub.lock().ok()?.frame.as_ref().map(|f| f.tick)
    }

    #[cfg(test)]
    pub(crate) fn hold_hub_for(&self, d: Duration) {
        let _h = self.shared.hub.lock();
        std::thread::sleep(d);
    }
}

/// A handle on a session's candidates ([`Session::candidate_source`]).
#[derive(Clone)]
pub struct CandidateSource(Arc<Mutex<Candidates>>);

impl CandidateSource {
    /// Ready candidate `index`'s world, shared: the list's lock is held only to clone the
    /// handle, so a reader may take as long as it likes over it (open a renderer, pack it)
    /// while the picker polls [`Session::candidates`] and other draws file their results.
    /// `None` while it is being drawn, after it failed, or once the list moved on (a new
    /// batch, a promotion); a world already handed out stays valid for its holder.
    pub fn get(&self, index: usize) -> Option<Arc<Prepared>> {
        let c = self.0.lock().ok()?;
        match &c.list.get(index)?.slot {
            Slot::Ready(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// Run `f` over ready candidate `index`'s layers ([`CandidateSource::get`]), without the
    /// list's lock held.
    pub fn with<R>(&self, index: usize, f: impl FnOnce(&World, &Flora, &Fauna) -> R) -> Option<R> {
        let p = self.get(index)?;
        Some(f(&p.world, &p.flora, &p.fauna))
    }
}

/// Query `spec`: what a [`WorldSpec`] (the query's argument) resolves to, for a picker
/// setting its controls — the landform's generator (`terrarium`, `staged`, `ridge`), its
/// water table when it has one (`water_level_m`), and the water steps a picker offers
/// ([`crate::params::WATER_LEVELS`]).
fn spec_info(args: &Value) -> Result<Value, String> {
    let spec: WorldSpec = serde_json::from_value(args.clone()).map_err(|e| format!("the world spec: {e}"))?;
    let params = spec.sim_params().map_err(|e| format!("{e:#}"))?;
    let (landform, level) = match &params.world.landform {
        cubarium_voxel::Landform::Terrarium(t) => ("terrarium", Some(t.water_level_m)),
        cubarium_voxel::Landform::Staged(_) => ("staged", None),
        cubarium_voxel::Landform::Ridge => ("ridge", None),
        cubarium_voxel::Landform::Planned(_) => ("planned", None),
    };
    let steps: Vec<Value> = crate::params::WATER_LEVELS
        .iter()
        .map(|(name, m)| json!({ "name": name, "water_level_m": m }))
        .collect();
    Ok(json!({
        "landform": landform,
        "water_level_m": level,
        "water_levels": steps,
        "size": [params.world.width, params.world.height, params.world.depth],
    }))
}

/// A serde value of `v` (`null` for one that does not serialize).
fn to<T: Serialize + ?Sized>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel();
        self.threads.stop();
    }
}

/// Found a new world from a spec, seeded and driven, ready to run.
pub fn prepare_new(params: &SimParams, spec: &WorldSpec) -> anyhow::Result<Prepared> {
    let _profile = cubarium_voxel::profile::founding::span("prepare_new");
    let mut stage = cubarium_voxel::profile::founding::span("resolve_sets");
    let p = params.resolve_sets(&spec.sets)?;
    stage.next("founder_recipes");
    let recipes = founder_recipes(&[], &[])?;
    let founder_counts = p.fauna.founder_counts();
    let start = StartSpec {
        load: None,
        scene: Scene::Generated,
        seed: spec.seed,
        empty: spec.empty,
        founder_counts,
    };
    stage.next("load_or_create");
    let (world, label, resumed, layers) = create::load_or_create_world(&p, &start)?;
    stage.next("populate");
    let (world, flora, fauna) = create::populate(
        world,
        resumed,
        layers,
        &p,
        &Populate { recipes: &recipes, introductions: &[], empty: spec.empty, founder_counts, no_egg_bank: false },
    )?;
    stage.next("prepared");
    Ok(Prepared { world, flora, fauna, label, exec: params.clone() })
}

/// A save read back, seeded with its own layers and its drivers put back.
pub fn prepare_loaded(exec: &SimParams, dir: &Path) -> Result<Prepared, String> {
    prepare_loaded_metered(exec, dir, &LoadMeter::default())
}

/// [`prepare_loaded`], telling `meter` how far it has got ([`store::load_save_metered`], then
/// [`RebuildStep::LivingWorld`]).
pub fn prepare_loaded_metered(exec: &SimParams, dir: &Path, meter: &LoadMeter) -> Result<Prepared, String> {
    prepare_loaded_edited(exec, dir, meter, None).map(|(p, _)| p)
}

/// [`prepare_loaded_metered`] with a world edit applied after the load, and the load note
/// ([`load_note`]) when the animals were re-founded: a save whose animal layer this build
/// cannot read loads with fresh animals from this session's animal config.
fn prepare_loaded_edited(
    exec: &SimParams,
    dir: &Path,
    meter: &LoadMeter,
    edit: Option<LoadWorldEdit>,
) -> Result<(Prepared, Option<String>), String> {
    let p = exec.resolve_sets(&[]).map_err(|e| format!("{e:#}"))?;
    let mut loaded = store::load_save_metered(dir, meter, store::OnAnimals::Refound(&p.fauna)).map_err(|e| e.to_string())?;
    let note = loaded.refounded.as_ref().map(load_note);
    if let Some(note) = &note {
        eprintln!("cubarium: {}: {note}", dir.display());
    }
    if let Some(edit) = edit {
        edit(&mut loaded.world).map_err(|e| format!("{e:#}"))?;
    }
    meter.rebuild(RebuildStep::LivingWorld);
    let recipes = founder_recipes(&[], &[]).map_err(|e| format!("{e:#}"))?;
    let (world, flora, fauna) = create::populate(
        loaded.world,
        true,
        Some(StartLayers::Restored(loaded.flora, loaded.fauna)),
        &p,
        &Populate {
            recipes: &recipes,
            introductions: &[],
            empty: false,
            founder_counts: [0; Founder::COUNT],
            no_egg_bank: false,
        },
    )
    .map_err(|e| format!("{e:#}"))?;
    Ok((Prepared { world, flora, fauna, label: format!("loaded {}", dir.display()), exec: exec.clone() }, note))
}

/// **The load note**: one line telling the player what a re-founding load did, the lineages
/// by their player labels ([`cubarium_observatory::query::lineage_label`]).
pub fn load_note(r: &cubarium_voxel_sim::refound::Refounded) -> String {
    use cubarium_observatory::query::lineage_label;
    use cubarium_voxel_sim::refound::Source;
    let reads = cubarium_voxel_fauna::SCHEMA;
    let schema = match r.found_schema {
        Some(found) => format!("schema {found}; it reads {reads}"),
        None => format!("its schema does not read; this build reads {reads}"),
    };
    let placed: Vec<String> = r
        .lineages
        .iter()
        .filter(|(_, _, placed, _)| *placed > 0)
        .map(|(f, _, placed, _)| format!("{placed} {}", lineage_label(*f)))
        .collect();
    let mut out = format!("This build can't read the saved animals ({schema}), so they were put in fresh");
    match r.source {
        Source::Summary => out.push_str(" near their old places"),
        Source::MetaCounts => {}
        Source::Nothing => out.push_str(" as a new world gets them"),
    }
    if placed.is_empty() {
        out.push('.');
    } else {
        out.push_str(&format!(": {}.", placed.join(", ")));
    }
    out.push_str(" Bonds, families, ages, pregnancies and what they had eaten are gone, and the world's totals moved.");
    let moved: Vec<(u64, u64)> = r.colonists.iter().filter_map(|(old, new)| new.map(|n| (*old, n))).collect();
    if !moved.is_empty() {
        let list = |ids: Vec<String>| ids.join(", ");
        let (word, verb) = if moved.len() == 1 { ("Colonist", "is") } else { ("Colonists", "are") };
        out.push_str(&format!(
            " {word} {} {verb} now {}.",
            list(moved.iter().map(|(o, _)| o.to_string()).collect()),
            list(moved.iter().map(|(_, n)| n.to_string()).collect()),
        ));
    }
    let unplaced: Vec<String> = r.colonists.iter().filter(|(_, new)| new.is_none()).map(|(old, _)| old.to_string()).collect();
    if !unplaced.is_empty() {
        let word = if unplaced.len() == 1 { "Colonist" } else { "Colonists" };
        out.push_str(&format!(" {word} {} found no place; what they carried was set down where they stood.", unplaced.join(", ")));
    }
    if r.colony_lost.is_some() {
        out.push_str(" The colony could not be read and was lost");
        match r.landed {
            0 => out.push('.'),
            n => out.push_str(&format!("; a landing party of {n} came down.")),
        }
    }
    if !r.skipped.is_empty() {
        out.push_str(&format!(" Not in this build, left out: {}.", r.skipped.join(", ")));
    }
    if r.source == Source::MetaCounts {
        out.push_str(" (This save has no animal summary; counts came from its metadata.)");
    }
    out
}

// --- The loop ---------------------------------------------------------------------------

struct Run {
    sim: Sim,
    console: Console,
    pacer: Pacer,
    observer: Observer,
    tracker: Option<Tracker>,
    events: Vec<LifeEvent>,
    /// The world or its layers moved since the last feed update.
    moved: bool,
    step_ns: u64,
    steps: u64,
    feed_ns: u64,
    feed_updates: u64,
    /// The study recorder, when `[vitals] enabled`.
    vitals: Option<VitalsRun>,
    /// What world edits hold off this world (WORLD-EDIT); a save writes copies back at
    /// their lift spots. Dropped with the world.
    held: cubarium_voxel_sim::edit::HeldTable,
    editor: bool,
}

struct Loop {
    options: SessionOptions,
    out: Sender<ToReader>,
    shared: Arc<Shared>,
    run: Option<Run>,
    generation: u64,
    speed: f64,
    /// A world installed over a paused one starts paused (a load from a pause menu stays
    /// paused until the menu resumes it); the first world runs.
    paused: bool,
    writer: Option<JoinHandle<()>>,
    /// Whether the writer is still writing: cleared by the writer before it replies, so a
    /// caller that has its reply can save again at once (the thread may not have exited yet).
    writing: Arc<AtomicBool>,
    next: Instant,
    /// What follows the world on this thread ([`Session::set_hook`]), and whether the world
    /// moved since it was last called.
    hook: Option<Box<dyn LoopHook>>,
    hook_moved: bool,
    #[cfg(test)]
    after_tick: Option<Box<dyn FnMut(u64) + Send>>,
}

const PERIOD: Duration = Duration::from_millis(1000 / cubarium_voxel::TICK_HZ as u64);
/// The longest one command point drains messages before the clock gets its turn
/// ([`Loop::commands`]): one clock period, so commands and ticks share a loaded loop.
const COMMAND_BUDGET: Duration = PERIOD;

/// **A stage of the loop** ([`Session::loop_stages`], WRAP-APP-4): every message the command
/// point handles (edits, colony reads, saves...), the world's step, the observer after it, the
/// vitals recorder, the feed, the loop hook, publications and the status store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopStage {
    Commands,
    Step,
    Observer,
    Vitals,
    Feed,
    Hook,
    Publish,
    Status,
}

impl LoopStage {
    pub const ALL: [LoopStage; 8] = [
        LoopStage::Commands,
        LoopStage::Step,
        LoopStage::Observer,
        LoopStage::Vitals,
        LoopStage::Feed,
        LoopStage::Hook,
        LoopStage::Publish,
        LoopStage::Status,
    ];

    pub fn name(self) -> &'static str {
        match self {
            LoopStage::Commands => "commands",
            LoopStage::Step => "step",
            LoopStage::Observer => "observer",
            LoopStage::Vitals => "vitals",
            LoopStage::Feed => "feed",
            LoopStage::Hook => "hook",
            LoopStage::Publish => "publish",
            LoopStage::Status => "status",
        }
    }
}

/// Nanoseconds the loop spent in each [`LoopStage`] ([`LoopStage::ALL`] order), cumulative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoopStages(pub [u64; LoopStage::ALL.len()]);

impl LoopStages {
    pub fn get(&self, stage: LoopStage) -> u64 {
        self.0[stage as usize]
    }
}

/// A loop stage that holds the loop this long is reported on stderr ([`slow`]): edits and
/// colony reads wait for the loop's next command point, so a stage this long shows as a
/// reply that comes late (WRAP-APP-2).
const SLOW_STAGE: Duration = Duration::from_secs(1);

/// Report on stderr a loop stage `what`, begun `at`, that took [`SLOW_STAGE`] or more. A debug
/// build says so on the line (WRAP-APP-4): its ticks run the PATH-S7 route oracles beside every
/// route search (`RouteGraph::distances`, `path`, `reaches`) at opt-level 1, tens of times
/// slower than a release build on a 512² world, so its slow lines say nothing of the app's.
fn slow(what: &str, at: Instant, tick: Option<u64>) {
    let took = at.elapsed();
    if took >= SLOW_STAGE {
        let tick = tick.map_or(String::new(), |t| format!(" at tick {t}"));
        let build = if cfg!(debug_assertions) { " (a debug build)" } else { "" };
        eprintln!("cubarium session: {what} held the loop {:.1} s{tick}{build}", took.as_secs_f64());
    }
}

impl ToSim {
    /// What the message is, for [`slow`].
    fn name(&self) -> &'static str {
        match self {
            ToSim::Install(..) => "an install",
            ToSim::InstallEditor(..) => "an editor install",
            ToSim::Load(..) => "a load",
            ToSim::Line(..) => "a console line",
            ToSim::Save(..) => "a save",
            ToSim::Snapshot(..) => "a snapshot save",
            ToSim::Close => "a close",
            ToSim::Shutdown => "the shutdown",
            ToSim::Hook(..) => "a hook change",
            ToSim::Edit(..) => "an edit",
            ToSim::ColonyQuery(..) => "a colony read",
            ToSim::PlanQuery(..) => "a plan read",
            ToSim::JobsAt(..) => "a jobs_at read",
            ToSim::PlanView(..) => "a plan view read",
            ToSim::Readiness(..) => "a readiness read",
            ToSim::EditorSnapshot(..) => "an editor snapshot",
            ToSim::MapWater(..) => "a map water install",
            ToSim::MapEdit(..) => "a map edit",
            ToSim::Plants(..) => "a plant sites read",
        }
    }
}

impl Loop {
    fn new(options: SessionOptions, out: Sender<ToReader>, shared: Arc<Shared>) -> Loop {
        let speed = options.speed.clamp(MIN_SPEED, MAX_SPEED);
        let paused = options.paused;
        Loop {
            options,
            out,
            shared,
            run: None,
            generation: 0,
            speed,
            paused,
            writer: None,
            writing: Arc::new(AtomicBool::new(false)),
            next: Instant::now(),
            hook: None,
            hook_moved: false,
            #[cfg(test)]
            after_tick: None,
        }
    }

    fn main(mut self, rx: Receiver<ToSim>) {
        while self.advance(&rx) {}
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
    }

    /// One pass through the command point and the clock.
    fn advance(&mut self, rx: &Receiver<ToSim>) -> bool {
        let first = if self.run.is_none() {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return false,
            }
        } else {
            let now = Instant::now();
            if now < self.next {
                match rx.recv_timeout(self.next - now) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return false,
                }
            } else {
                None
            }
        };
        if !self.commands(rx, first) {
            return false;
        }
        // Map editor 2 (MAP-LIFE): life commits, the automatic re-apply and the check worker,
        // at this command point.
        self.map_life_poll();
        self.map_sculpt_poll();
        if self.run.is_some() && Instant::now() >= self.next {
            return self.period(rx);
        }
        true
    }

    /// Drain even when no blocking receive was needed (including while catching up), for at
    /// most [`COMMAND_BUDGET`] after the first message: what is left waits for the next
    /// command point. MAP-2-FIX: a client sending faster than the loop answers (the map
    /// editor's hose, a send each frame at ~30 ms a send on a 512² map) kept the queue from
    /// ever emptying, so the drain never returned and the world took 28 ticks in 300 s.
    fn commands(&mut self, rx: &Receiver<ToSim>, first: Option<ToSim>) -> bool {
        let start = Instant::now();
        if let Some(m) = first {
            if !self.timed_handle(m) {
                return false;
            }
        }
        while start.elapsed() < COMMAND_BUDGET {
            let Ok(m) = rx.try_recv() else { break };
            if !self.timed_handle(m) {
                return false;
            }
        }
        true
    }

    /// [`Loop::handle`], with a [`slow`] line when it held the loop past [`SLOW_STAGE`].
    fn timed_handle(&mut self, m: ToSim) -> bool {
        let (what, at) = (m.name(), Instant::now());
        let go_on = self.handle(m);
        slow(what, at, self.run.as_ref().map(|r| r.sim.world().tick()));
        self.stage(LoopStage::Commands, at);
        go_on
    }

    /// Book the time since `at` to `stage` ([`Session::loop_stages`]).
    fn stage(&self, stage: LoopStage, at: Instant) {
        self.shared.stages[stage as usize].fetch_add(at.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }

    /// One clock period: the ticks it owes, the feed, a publication if one is due.
    fn period(&mut self, rx: &Receiver<ToSim>) -> bool {
        let now = Instant::now();
        self.next += PERIOD;
        if self.next + Duration::from_secs(1) < now {
            // Behind by more than a second (a slow machine at a high speed): re-base rather
            // than chase a schedule that will never be met.
            self.next = now + PERIOD;
        }
        let Some(r) = self.run.as_mut() else {
            return true;
        };
        if r.editor {
            // Map editor 2: the editor's water runs on its own switch (`water_run`,
            // `water_step`), never the console's, and only at a stage that steps.
            let mut e = self.shared.editor.lock().unwrap_or_else(|e| e.into_inner());
            let steps = e.water.steps_now();
            r.console.paused = !(steps && e.water.running);
            r.console.speed = e.water.speed;
            if steps {
                r.console.pending_steps = r.console.pending_steps.saturating_add(std::mem::take(&mut e.water.pending_steps));
            } else {
                r.console.pending_steps = 0;
            }
        }
        // LOAD-HOLD: no tick is owed while the app's view loads, and no speed debt builds
        // up to be paid in a burst on release.
        if !Self::held_run(&self.shared, r) {
            r.pacer.begin(&mut r.console);
        }
        let mut stepped = 0u64;
        loop {
            if !self.commands(rx, None) {
                return false;
            }
            let Some(r) = self.run.as_mut() else { break };
            // Asked again before every tick: a hold set in the middle of a batch stops it.
            if Self::held_run(&self.shared, r) || !r.pacer.take_tick() {
                break;
            }
            let at = Instant::now();
            if r.editor {
                r.sim.step_water();
            } else {
                r.sim.step();
            }
            slow("a tick", at, Some(r.sim.world().tick()));
            let ns = at.elapsed().as_nanos() as u64;
            self.shared.stages[LoopStage::Step as usize].fetch_add(ns, Ordering::Relaxed);
            self.shared.step_peak_ns.fetch_max(ns, Ordering::Relaxed);
            r.step_ns += ns;
            r.steps += 1;
            let at = Instant::now();
            r.observer.after_tick(r.sim.world(), r.sim.fauna(), ns);
            r.events.extend(r.observer.take_events());
            self.shared.stages[LoopStage::Observer as usize].fetch_add(at.elapsed().as_nanos() as u64, Ordering::Relaxed);
            let at = Instant::now();
            if let Some(v) = r.vitals.as_mut()
                && let Some(m) = v.tick(&r.sim)
            {
                let _ = self.out.send(ToReader::Vitals(Box::new(m)));
            }
            self.shared.stages[LoopStage::Vitals as usize].fetch_add(at.elapsed().as_nanos() as u64, Ordering::Relaxed);
            self.shared
                .tick
                .store(r.sim.world().tick(), Ordering::SeqCst);
            self.shared.stepped.fetch_add(1, Ordering::SeqCst);
            r.moved = true;
            self.hook_moved = true;
            stepped += 1;
            #[cfg(test)]
            if let Some(hook) = &mut self.after_tick {
                hook(r.sim.world().tick());
            }
        }
        // Running water refreshes the books at most every `books_refresh_ms`; a step taken
        // while paused (`water_step`) always refreshes them, so a Step shows its tick.
        if stepped > 0
            && self.run.as_ref().is_some_and(|r| r.editor)
            && {
                let e = self.shared.editor.lock().unwrap_or_else(|e| e.into_inner());
                !e.water.running || e.water.books_due(Instant::now())
            }
        {
            self.refresh_water(None, false);
        }
        let tick = self.run.as_ref().map(|r| r.sim.world().tick());
        let at = Instant::now();
        self.feed();
        slow("the feed", at, tick);
        self.stage(LoopStage::Feed, at);
        let at = Instant::now();
        self.call_hook(stepped);
        slow("the loop hook", at, tick);
        self.stage(LoopStage::Hook, at);
        let at = Instant::now();
        self.publish(false);
        slow("a publication", at, tick);
        self.stage(LoopStage::Publish, at);
        let at = Instant::now();
        self.store_status();
        self.stage(LoopStage::Status, at);
        true
    }

    /// LOAD-HOLD: whether the app's view hold stops `r` stepping ([`Session::set_view_hold`]).
    fn held_run(shared: &Shared, r: &Run) -> bool {
        !r.editor && shared.view_hold.load(Ordering::SeqCst)
    }

    /// The hook's period call, with the world borrowed.
    fn call_hook(&mut self, stepped: u64) {
        let (Some(hook), Some(r)) = (self.hook.as_mut(), self.run.as_ref()) else { return };
        let clock = HookClock {
            tick: r.sim.world().tick(),
            stepped,
            speed: r.console.speed,
            // LOAD-HOLD: a held world is still to its hook (a renderer's clock and wind).
            paused: r.console.paused || Self::held_run(&self.shared, r),
        };
        let (world, flora, fauna) = r.sim.layers();
        hook.period(world, flora, fauna, std::mem::take(&mut self.hook_moved), clock);
    }

    /// Tell the hook about the world now running.
    fn hook_installed(&mut self) {
        let (Some(hook), Some(r)) = (self.hook.as_mut(), self.run.as_ref()) else { return };
        let paused = r.console.paused || Self::held_run(&self.shared, r);
        let clock = HookClock { tick: r.sim.world().tick(), stepped: 0, speed: r.console.speed, paused };
        let (world, flora, fauna) = r.sim.layers();
        hook.installed(world, flora, fauna, clock);
        self.hook_moved = false;
    }

    /// Start or stop the feed's tracker as subscriptions come and go. A tracker started on a
    /// running world sends a full view at once (the install path's first feed, built the
    /// same way), so a late subscriber never gets a delta from nothing.
    fn follow_subscription(&mut self) {
        let want = self.shared.feed_subscribers.load(Ordering::SeqCst) > 0;
        let generation = self.generation;
        let Some(r) = self.run.as_mut() else { return };
        if !want {
            r.tracker = None;
            return;
        }
        let fresh = self.shared.feed_full.swap(false, Ordering::SeqCst);
        if fresh || r.tracker.is_none() {
            let at = Instant::now();
            let (world, flora, fauna) = r.sim.layers();
            let mut t = Tracker::new(world, self.options.feed_config);
            t.update_surfaces(world, flora);
            let chunk_dims = t.dims().1;
            let chunks = t.take_dirty();
            let frame = Some(Arc::new(Frame::of(world, flora, fauna)));
            r.tracker = Some(t);
            // The full view is the world as it stands: nothing has moved since.
            r.moved = false;
            r.feed_ns += at.elapsed().as_nanos() as u64;
            r.feed_updates += 1;
            let _ = self.out.send(ToReader::Subscribed { generation, chunk_dims, chunks, frame });
        }
    }

    fn feed(&mut self) {
        self.follow_subscription();
        let Some(r) = self.run.as_mut() else { return };
        if !r.moved && r.events.is_empty() {
            return;
        }
        let at = Instant::now();
        let mut chunks = Vec::new();
        let mut frame = None;
        if r.moved
            && let Some(t) = r.tracker.as_mut()
        {
            let (world, flora, fauna) = r.sim.layers();
            t.update(world);
            t.update_surfaces(world, flora);
            chunks = t.take_dirty();
            frame = Some(Arc::new(Frame::of(world, flora, fauna)));
            r.feed_ns += at.elapsed().as_nanos() as u64;
            r.feed_updates += 1;
        }
        r.moved = false;
        let events = std::mem::take(&mut r.events);
        let _ = self.out.send(ToReader::Feed { chunks, frame, events });
    }

    fn publish(&mut self, force: bool) {
        self.publish_keeping(force, false);
    }

    /// [`Loop::publish`]; with `keep`, the plant sites are walked whatever watches, and the
    /// snapshot and sites sent are handed back too (a new watch's first sample, [`ToSim::Plants`]).
    /// TICK-TAILS: otherwise the plants are walked only while the hub's watch book holds a
    /// watch ([`Shared::plants_wanted`]): no one else reads the sites.
    fn publish_keeping(&mut self, force: bool, keep: bool) -> Option<PlantsReply> {
        let Some(r) = self.run.as_mut() else { return None };
        if force {
            r.observer.request();
        }
        let now = Instant::now();
        if !r.observer.due(r.sim.world().tick(), now, r.console.paused) {
            return None;
        }
        let controls = Controls { speed: r.console.speed, paused: r.console.paused, min_speed: MIN_SPEED, max_speed: MAX_SPEED };
        let (world, flora, fauna) = r.sim.layers();
        let p = r.observer.publish(world, flora, fauna, controls, now);
        // The observer's events are taken tick by tick for the feed, which files them
        // into the life book; what a publication still carries (the bodies standing
        // when the record began) goes the same way, with the next feed.
        r.events.extend(p.events);
        let wanted = self.shared.plants_wanted.load(Ordering::SeqCst) || self.shared.plants_fetching.load(Ordering::SeqCst) > 0;
        let plants = (keep || wanted)
            .then(|| crate::watch::plant_sites(flora, world.config().voxel_m));
        #[cfg(test)]
        if plants.is_some() {
            self.shared.plant_walks.fetch_add(1, Ordering::SeqCst);
        }
        let kept = keep.then(|| PlantsReply {
            generation: self.generation,
            snapshot: p.snapshot.clone(),
            plants: plants.clone().unwrap_or_default(),
        });
        let _ = self.out.send(ToReader::Publication(Box::new(p.snapshot), plants));
        kept
    }

    fn store_status(&self) {
        let s = &self.shared;
        match &self.run {
            Some(r) => {
                s.running.store(!r.editor, Ordering::SeqCst);
                s.paused.store(r.console.paused, Ordering::SeqCst);
                s.speed_bits.store(r.console.speed.to_bits(), Ordering::SeqCst);
                s.tick.store(r.sim.world().tick(), Ordering::SeqCst);
                s.step_ns.store(r.step_ns, Ordering::Relaxed);
                s.steps.store(r.steps, Ordering::Relaxed);
                s.feed_ns.store(r.feed_ns, Ordering::Relaxed);
                s.feed_updates.store(r.feed_updates, Ordering::Relaxed);
                s.vitals_ns.store(r.vitals.as_ref().map_or(0, |v| v.ns), Ordering::Relaxed);
                s.vitals_peak_ns.store(r.vitals.as_ref().map_or(0, |v| v.peak_ns), Ordering::Relaxed);
            }
            None => s.running.store(false, Ordering::SeqCst),
        }
        s.saving.store(self.save_in_flight(), Ordering::SeqCst);
    }

    fn notice(&self, n: Notice) {
        let _ = self.out.send(ToReader::Notice(n));
    }

    /// Apply one message; `false` ends the loop.
    fn handle(&mut self, m: ToSim) -> bool {
        match m {
            ToSim::Shutdown => return false,
            ToSim::Install(p, home) => self.install_at(*p, 0, home),
            ToSim::InstallEditor(install) => self.install_editor(*install),
            ToSim::Load(dir, home, reply, edit) => {
                // A grown-world cache is never a home: an autosave never writes into it.
                let home = home.filter(|h| !store::loads_as_grown(h));
                self.shared.load.begin(store::read_meta(&dir).ok().map(|m| m.size));
                let made = prepare_loaded_edited(&self.options.exec, &dir, &self.shared.load, edit);
                self.shared.loading.store(false, Ordering::SeqCst);
                let result = match made {
                    Ok((p, note)) => {
                        self.install_at(p, 1, home);
                        self.shared.load.finish();
                        self.notice(Notice { path: Some(dir.display().to_string()), ..Notice::say("loaded", "loaded") });
                        if let Some(note) = note {
                            self.notice(Notice { path: Some(dir.display().to_string()), ..Notice::say("load_note", note) });
                        }
                        Ok(())
                    }
                    Err(e) => {
                        self.shared.load.fail();
                        let _ = self.out.send(ToReader::Error(Some(e.clone())));
                        self.notice(Notice { path: Some(dir.display().to_string()), ..Notice::say("load_failed", e.clone()) });
                        Err(e)
                    }
                };
                if let Some(tx) = reply {
                    let _ = tx.send(result);
                }
            }
            ToSim::Save(dir, reply) => self.save(dir, reply, true),
            ToSim::Snapshot(dir, reply) => self.save(dir, reply, false),
            ToSim::Hook(hook) => {
                self.hook = hook;
                self.hook_installed();
            }
            ToSim::Close => {
                self.shared.editor.lock().unwrap_or_else(|e| e.into_inner()).clear();
                self.run = None;
                if let Some(h) = self.hook.as_mut() {
                    h.closed();
                }
                let _ = self.out.send(ToReader::Closed);
                self.notice(Notice::say("closed", "closed"));
                self.store_status();
            }
            ToSim::Edit(cmd, reply) => self.edit(&cmd, reply),
            ToSim::EditorSnapshot(reply) => {
                let _ = reply.send(self.editor_snapshot());
            }
            ToSim::MapWater(install) => self.install_water(*install),
            ToSim::MapEdit(cmd, reply) => self.map_edit_reply(&cmd, reply),
            ToSim::Plants(reply) => {
                let out = match self.run.is_some() {
                    false => Err("no world is running".to_string()),
                    true => self.publish_keeping(true, true).ok_or_else(|| "the publication was not made".to_string()),
                };
                let _ = reply.send(out);
            }
            ToSim::ColonyQuery(id, reply) => {
                let out = self
                    .run
                    .as_ref()
                    .ok_or_else(|| "no world is running".to_string())
                    .and_then(|r| colony_query(&r.sim, id));
                let _ = reply.send(out);
            }
            ToSim::PlanQuery(chunks, reply) => {
                let out = self.run.as_ref().ok_or_else(|| "no world is running".to_string()).map(|r| {
                    to(&colony_plan(&r.sim, &colony_state_ref(r.sim.fauna()), true, chunks.as_deref()))
                });
                let _ = reply.send(out);
            }
            ToSim::PlanView(read, reply) => {
                let out = self.run.as_ref().ok_or_else(|| "no world is running".to_string()).and_then(|r| colony_plan_view(&r.sim, read));
                let _ = reply.send(out);
            }
            ToSim::JobsAt(args, reply) => {
                let out = self.run.as_mut().ok_or_else(|| "no world is running".to_string())
                    .map(|r| to(&colony_jobs_at(&mut r.sim, args)));
                let _ = reply.send(out);
            }
            ToSim::Readiness(reply) => {
                let out = match self.run.as_ref() {
                    None => Err("no world is running".to_string()),
                    Some(r) if r.editor => Err("the map editor's world has no colonists to summon".to_string()),
                    Some(r) => {
                        let report = r.sim.readiness();
                        let why = report.why();
                        let mut v = to(&report);
                        v["why"] = json!(why);
                        Ok(v)
                    }
                };
                let _ = reply.send(out);
            }
            ToSim::Line(line) if line.trim_start().starts_with("edit ") => {
                let text = line.trim_start()["edit ".len()..].trim();
                match serde_json::from_str::<Value>(text) {
                    Ok(cmd) => self.edit(&cmd, None),
                    Err(e) => self.notice(Notice::say("edit", json!({ "ok": false, "refused": format!("not JSON: {e}") }).to_string())),
                }
            }
            ToSim::Line(line) => {
                let Some(r) = self.run.as_mut() else {
                    self.notice(Notice::say("console", "no world is running"));
                    return true;
                };
                if r.editor {
                    self.notice(Notice::say("console", "editor_map: gameplay commands require a living world"));
                    return true;
                }
                let Run { sim, console, pacer, observer, .. } = r;
                sim.with_layers_mut(|world, flora, fauna| console.handle(world, flora, fauna, &line));
                let _ = self.out.send(ToReader::Guide(Box::new(crate::guide::guide_table(sim.flora().config(), sim.fauna().config()))));
                if pacer.sync(console) {
                    self.next = Instant::now() + PERIOD;
                }
                observer.request();
                r.moved = true;
                self.hook_moved = true;
                let said = r.console.take_said();
                let quit = std::mem::take(&mut r.console.quit);
                let save = r.console.save_to.take();
                for text in said {
                    self.notice(Notice::say("console", text));
                }
                if let Some(dir) = save {
                    self.save(dir, None, false);
                }
                if quit {
                    return self.handle(ToSim::Close);
                }
                self.store_status();
            }
        }
        true
    }

    /// A world edit at this command point: the reply to `reply`, or an `edit` notice.
    fn edit(&mut self, cmd: &Value, reply: Option<Sender<Value>>) {
        if self.run.as_ref().is_some_and(|r| r.editor) {
            let value = json!({"error": "editor_map: gameplay edits require a living world"});
            if let Some(tx) = reply { let _ = tx.send(value); }
            else { self.notice(Notice::say("edit", value.to_string())); }
            return;
        }
        let out = match self.run.as_mut() {
            None if cmd.get("colony").is_some() => colony_reply(Err("no world is running".into())),
            None => json!({ "ok": false, "refused": "no world is running" }),
            Some(r) => {
                let Run { sim, held, observer, .. } = r;
                let (out, scene_changed) = if cmd.get("colony").is_some() {
                    dispatch_colony_edit(sim, cmd)
                } else {
                    (sim.edit(|e| cubarium_voxel_sim::edit::command(e, held, cmd)), true)
                };
                observer.request();
                r.moved |= scene_changed;
                self.hook_moved |= scene_changed;
                out
            }
        };
        match reply {
            Some(tx) => {
                let _ = tx.send(out);
            }
            None => self.notice(Notice::say("edit", out.to_string())),
        }
    }

    /// Run `p`; `segment` is the vitals rows' (0 for a world made here, 1 for a load).
    #[cfg(test)]
    fn install(&mut self, p: Prepared, segment: u32) {
        self.install_at(p, segment, None);
    }

    fn install_at(&mut self, p: Prepared, segment: u32, home: Option<PathBuf>) {
        self.shared.editor.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.install_mode(p, segment, home, false);
    }

    fn install_mode(&mut self, p: Prepared, segment: u32, home: Option<PathBuf>, editor: bool) {
        if let Some(r) = &self.run {
            self.speed = r.console.speed;
            self.paused = r.console.paused;
        }
        if editor { self.paused = true; }
        self.run = None;
        let c = p.world.config();
        let dims = (c.width, c.height, c.depth);
        let voxel_m = c.voxel_m;
        self.shared.load.set_size([dims.0, dims.1, dims.2]);
        self.shared.load.rebuild(RebuildStep::Simulation);
        let mut sim = create::ready_sim(p.world, p.flora, p.fauna, p.exec.sim_config_with_reserve(self.options.worker_reserve));
        sim.flora_mut().apply_play_speed(self.speed);
        create::set_water_every(&mut sim, p.exec.water_every);
        if !editor && segment == 0 { create::open_closed_outlet(&mut sim); }
        self.generation += 1;
        self.shared.load.rebuild(RebuildStep::FirstView);
        let subscribed = self.shared.feed_subscribers.load(Ordering::SeqCst) > 0;
        if subscribed {
            // The reset carries a full view: a subscription that began before it is served.
            self.shared.feed_full.store(false, Ordering::SeqCst);
        }
        let mut tracker = subscribed.then(|| Tracker::new(sim.world(), self.options.feed_config));
        let chunk_dims = tracker.as_ref().map_or([0; 3], |t| t.dims().1);
        // The first feed travels with the reset, so no reader can take the new world's
        // generation without its chunks.
        let (chunks, frame) = match tracker.as_mut() {
            Some(t) => {
                let (world, flora, fauna) = sim.layers();
                t.update_surfaces(world, flora);
                (t.take_dirty(), Some(Arc::new(Frame::of(world, flora, fauna))))
            }
            None => (Vec::new(), None),
        };
        let _ = self.out.send(ToReader::Reset {
            generation: self.generation,
            label: p.label.clone(),
            dims: [dims.0, dims.1, dims.2],
            chunk_dims,
            voxel_m,
            history: p.exec.observatory,
            vitals: p.exec.vitals,
            chunks,
            frame,
        });
        let _ = self.out.send(ToReader::Guide(Box::new(crate::guide::guide_table(sim.flora().config(), sim.fauna().config()))));
        let mut console = Console::new(self.speed, dims);
        console.paused = self.paused;
        console.default_save_dir = crate::console::tick_save_dir;
        let pacer = Pacer::new(&console);
        let observer = Observer::new(p.label, self.options.cadence);
        #[cfg(test)]
        let every = self.options.vitals_every.unwrap_or(VitalsRun::MINUTE);
        #[cfg(not(test))]
        let every = VitalsRun::MINUTE;
        let vitals = p.exec.vitals.enabled.then(|| {
            let (run, first) = VitalsRun::new(&sim, &p.exec.vitals, segment, every);
            let _ = self.out.send(ToReader::Vitals(Box::new(first)));
            run
        });
        self.shared.tick.store(sim.world().tick(), Ordering::SeqCst);
        self.run = Some(Run {
            sim,
            console,
            pacer,
            observer,
            tracker,
            events: Vec::new(),
            moved: false,
            step_ns: 0,
            steps: 0,
            feed_ns: 0,
            feed_updates: 0,
            vitals,
            held: Default::default(),
            editor,
        });
        self.shared.set_home(self.generation, home);
        self.shared.generation.store(self.generation, Ordering::SeqCst);
        self.hook_installed();
        // The first publication at once, whatever the speed or pause.
        self.publish(true);
        self.store_status();
        self.next = Instant::now() + PERIOD;
    }

    /// A save is still writing: its writer has not replied yet (a writer that died without
    /// replying counts as done).
    fn save_in_flight(&self) -> bool {
        self.writing.load(Ordering::SeqCst) && self.writer.as_ref().is_some_and(|w| !w.is_finished())
    }

    /// Save the running world into `dir`; with `home`, a written save makes `dir` its home
    /// ([`Session::home`]) unless another world was installed meanwhile.
    fn save(&mut self, dir: PathBuf, reply: Option<Sender<Result<SaveMeta, String>>>, home: bool) {
        let refuse = |why: String, this: &Loop| {
            this.notice(Notice { path: Some(dir.display().to_string()), ..Notice::say("save_failed", why.clone()) });
            if let Some(tx) = &reply {
                let _ = tx.send(Err(why));
            }
        };
        let Some(r) = &self.run else {
            refuse("no world is running".into(), self);
            return;
        };
        if r.editor {
            refuse("editor_map: use map_save for an editor map".into(), self);
            return;
        }
        if self.save_in_flight() {
            refuse("the last save is still writing; ask again".into(), self);
            return;
        }
        if let Some(w) = self.writer.take() {
            let _ = w.join();
        }
        let (world, flora, fauna) = r.sim.layers();
        let (world, mut flora, mut fauna) = (world.clone(), flora.clone(), fauna.clone_for_save());
        // Held things are not saved off the world: copies go back at their lift spots.
        r.held.restore_copies(&mut flora, &mut fauna);
        let out = self.out.clone();
        let (shared, generation) = (self.shared.clone(), self.generation);
        let writing = self.writing.clone();
        writing.store(true, Ordering::SeqCst);
        self.writer = Some(std::thread::spawn(move || {
            let result = store::save_whole(&dir, &world, &flora, &fauna).map_err(|e| format!("{e:#}"));
            if home && result.is_ok() {
                let mut h = shared.home.lock().unwrap_or_else(|e| e.into_inner());
                if shared.generation.load(Ordering::SeqCst) == generation {
                    *h = Some((generation, dir.clone()));
                }
            }
            writing.store(false, Ordering::SeqCst);
            let path = Some(dir.display().to_string());
            let notice = match &result {
                Ok(meta) => Notice { path, meta: Some(meta.clone()), ..Notice::say("saved", "saved") },
                Err(e) => Notice { path, ..Notice::say("save_failed", e.clone()) },
            };
            let _ = out.send(ToReader::Notice(notice));
            if let Some(tx) = reply {
                let _ = tx.send(result);
            }
        }));
        self.store_status();
    }
}

fn ingest_main(rx: Receiver<ToReader>, shared: &Shared, max_events: usize) {
    while let Ok(m) = rx.recv() {
        let Ok(mut h) = shared.hub.lock() else { return };
        match m {
            ToReader::Reset { generation, label, dims, chunk_dims, voxel_m, history, vitals, chunks, frame } => {
                if let Ok(mut t) = shared.text.lock() {
                    *t = (label, None);
                }
                h.generation = generation;
                h.snapshot = None;
                h.watches.clear();
                h.book = LifeBook::default();
                h.history = History::new(history);
                h.counts = crate::counts::CountSeries::new();
                h.vitals = VitalsRing::new(vitals);
                h.dims = dims;
                h.chunk_dims = chunk_dims;
                h.voxel_m = voxel_m;
                h.full = true;
                h.awaiting_full = false;
                h.chunks.clear();
                for c in chunks {
                    let k = c.at[0] + chunk_dims[0] * (c.at[1] + chunk_dims[1] * c.at[2]);
                    h.chunks.insert(k, c);
                }
                h.frame = frame;
                h.events.clear();
            }
            ToReader::Closed => {
                // Nothing of the closed world stays readable: its snapshot, life records and
                // events, and every series (history, vitals, counts); the next install starts
                // them afresh.
                h.snapshot = None;
                h.watches.clear();
                h.guide = None;
                h.book = LifeBook::default();
                h.history = History::new(h.history.config());
                h.events.clear();
                h.voxel_m = 0.0;
                h.chunks.clear();
                h.frame = None;
                h.full = false;
                h.awaiting_full = false;
                h.dims = [0; 3];
                h.chunk_dims = [0; 3];
                h.vitals.clear();
                h.counts = crate::counts::CountSeries::new();
                if let Ok(mut t) = shared.text.lock() {
                    t.0.clear();
                }
            }
            ToReader::Subscribed { generation, chunk_dims, chunks, frame } => {
                if generation == h.generation {
                    h.chunk_dims = chunk_dims;
                    h.full = true;
                    h.awaiting_full = false;
                    h.chunks.clear();
                    for c in chunks {
                        let k = c.at[0] + chunk_dims[0] * (c.at[1] + chunk_dims[1] * c.at[2]);
                        h.chunks.insert(k, c);
                    }
                    h.frame = frame;
                }
            }
            ToReader::Feed { chunks, frame, events } => {
                for c in chunks {
                    let k = c.at[0] + h.chunk_dims[0] * (c.at[1] + h.chunk_dims[1] * c.at[2]);
                    h.chunks.insert(k, c);
                }
                if frame.is_some() {
                    h.frame = frame;
                }
                h.book.apply(&events);
                let Hub { counts, book, .. } = &mut *h;
                counts.tally(&events, book);
                h.events.extend(events);
                while h.events.len() > max_events {
                    h.events.pop_front();
                    h.dropped_events += 1;
                }
            }
            ToReader::Vitals(m) => h.vitals.push(*m),
            ToReader::Guide(g) => h.guide = Some(*g),
            ToReader::Publication(s, plants) => {
                for text in h.watches.publish_sites(&s, plants) {
                    h.notices.push_back(Notice::say("colony", text));
                    while h.notices.len() > 256 {
                        h.notices.pop_front();
                    }
                }
                let sample = Sample::of(&s.clock, &s.populations, &s.environment);
                h.history.offer(sample);
                h.counts.publish(&s.clock, &s.populations);
                h.snapshot = Some(Arc::from(s));
            }
            ToReader::Notice(n) => {
                h.notices.push_back(n);
                while h.notices.len() > 256 {
                    h.notices.pop_front();
                }
            }
            ToReader::Error(e) => {
                if let Ok(mut t) = shared.text.lock() {
                    t.1 = e;
                }
            }
        }
    }
}

// Colony commands are planned and validated before the first write. They run only at the
// session command point; job/world writes remain the colony Commit phase's responsibility.
/// **A colony edit applied to `sim` directly**, as the loop applies one at its command point
/// (`{"colony": {...}}`, CONTRACT's `EditEnvelope`), with the loop's reply: for probes that step
/// a [`Sim`] themselves (WRAP-APP-3), so their edits take the app's path.
pub fn colony_edit_value(sim: &mut Sim, cmd: &Value) -> Value {
    dispatch_colony_edit(sim, cmd).0
}

/// Colony work normally changes orders or marks. A landing also adds bodies to the scene.
fn dispatch_colony_edit(sim: &mut Sim, cmd: &Value) -> (Value, bool) {
    let scene = |sim: &Sim| (sim.world().terrain_version(), sim.fauna().view().animals.len());
    let before = scene(sim);
    let result = serde_json::from_value::<EditEnvelope>(cmd.clone())
        .map_err(|e| format!("invalid colony edit: {e}"))
        .and_then(|e| colony_edit(sim, e.colony));
    (colony_reply(result), scene(sim) != before)
}

fn colony_reply(result: Result<(Option<u64>, u32, Vec<u64>), String>) -> Value {
    to(&match result {
        Ok((id, count, ids)) => EditReply {
            ok: true,
            id,
            count,
            ids,
            error: None,
        },
        Err(error) => EditReply {
            ok: false,
            id: None,
            count: 0,
            ids: Vec::new(),
            error: Some(error),
        },
    })
}

fn colony_face(face: [i8; 3]) -> Result<(), String> {
    if face.iter().map(|&v| i16::from(v).abs()).sum::<i16>() != 1 {
        return Err("face must be an axis unit normal".into());
    }
    Ok(())
}

fn colony_cells(
    world: &World,
    bounds: colony::query::BoxSel,
    layer: colony::query::Layer,
    kind: colony::query::DesignateKind,
) -> Result<Vec<colony::Cell>, String> {
    use colony::query::{DesignateKind, Layer};
    let c = world.config();
    // x and z canonical intervals (z crosses its seam only on a torus), y inside.
    let region = bounds.region(c.wrap(), c.height)?;
    if layer == Layer::Slice && bounds.y[0] != bounds.y[1] {
        return Err("a slice needs y0 == y1".into());
    }
    let mut cells = Vec::new();
    region.for_each_col(|x, z| {
        let y = match layer {
            Layer::Slice => Some(region.y.0),
            Layer::Top => world.view().surface_y(i64::from(x), z).and_then(|y| {
                // Spoil occupies the open cell above the ground; the other tools
                // target the surface itself. A ceiling column has no dump cell.
                if kind == DesignateKind::Dump {
                    y.checked_add(1).filter(|&above| above < c.height)
                } else {
                    Some(y)
                }
            }),
        };
        if let Some(y) = y {
            cells.push([x, y, z]);
        }
    });
    cells.sort_unstable();
    Ok(cells)
}

/// Store resolved orders exactly as a box designation does, returning all new ids.
fn colony_orders(
    sim: &mut Sim,
    orders: Vec<colony::DesignationKind>,
    priority: Option<u8>,
    instant: bool,
) -> Result<(Option<u64>, u32, Vec<u64>), String> {
    use colony::{ColonyState, Designation, DesignationKind as K};
    if orders.is_empty() {
        return Err("no targets in the selection".into());
    }
    let count = orders
        .iter()
        .map(|o| match o {
            K::Dig { cells } | K::Dump { cells } => cells.len() as u32,
            K::Gather { sites } => sites.len() as u32,
            _ => 1,
        })
        .sum();
    let tick = sim.world().tick();
    let knobs = sim.fauna().config().settlement.orders;
    let dots = knobs.dots(priority.unwrap_or(knobs.normal));
    let c = sim.world().config();
    let (voxel_m, wrap) = (c.voxel_m, c.wrap_m());
    let poses: Vec<_> = sim
        .fauna()
        .view()
        .animals
        .iter()
        .map(|a| (a.id, [a.pose.x, a.pose.y_m, a.pose.z]))
        .collect();
    let mut state = sim.ecs().resource_mut::<ColonyState>();
    let mut ids = Vec::with_capacity(orders.len());
    for kind in orders {
        let id = state.ids.take();
        ids.push(id);
        let mut d = Designation::new(id, kind, tick, dots, colony::Delivery::Instant);
        if !instant {
            let place = d.place(
                voxel_m,
                |a| {
                    poses
                        .binary_search_by_key(&a, |p| p.0)
                        .ok()
                        .map(|k| poses[k].1)
                },
                |b| state.buildings.get(b).map(|b| b.origin),
            );
            d.delivery_from = colony::designate::drone_origin(&state);
            d.delivery = colony::designate::drone(&state, place, &knobs, tick, wrap);
        }
        state.designations.push(d);
    }
    Ok((ids.first().copied(), count, ids))
}

/// Validate the whole stroke before resolving anything; union discs on the horizontal ring.
fn colony_brush_columns(
    world: &World,
    at: &[[i64; 3]],
    radius: f64,
) -> Result<Vec<(u32, u32)>, String> {
    let c = world.config();
    if !radius.is_finite() || radius < 0.0 {
        return Err("paint radius must be finite and nonnegative".into());
    }
    for p in at {
        if p[0] < 0
            || p[0] >= i64::from(c.width)
            || p[1] < 0
            || p[1] >= i64::from(c.height)
            || p[2] < 0
            || p[2] >= i64::from(c.depth)
        {
            return Err("paint cell is outside the world".into());
        }
    }
    let mut columns = std::collections::BTreeSet::new();
    let wrap = c.wrap();
    // Clip the integer search extent to the world before converting even a huge radius: half
    // an axis that wraps (x, and z on a torus), the whole depth of a ring's.
    let rx = radius.ceil().min(f64::from(c.width / 2)) as i64;
    let rz = radius.ceil().min(f64::from(if wrap.wrap_z { c.depth / 2 } else { c.depth })) as i64;
    let samples: std::collections::BTreeSet<_> = at.iter().map(|p| (p[0], p[2])).collect();
    for (sx, sz) in samples {
        for dz in -rz..=rz {
            // z wraps on a torus; past a ring's walls there is nothing.
            let Some(z) = wrap.z(sz + dz) else { continue };
            for dx in -rx..=rx {
                if (dx as f64).hypot(dz as f64) <= radius {
                    columns.insert(((sx + dx).rem_euclid(i64::from(c.width)) as u32, z));
                }
            }
        }
    }
    Ok(columns.into_iter().collect())
}

/// The brush's hunt target (`colony::brush::hunt`, shared with the beacons): a live body, no
/// colonist.
fn colony_hunt_target(fauna: &Fauna, id: u64) -> Option<&cubarium_voxel_fauna::Animal> {
    colony::jobs::hunt::target(fauna, id).filter(|a| colony::brush::hunt(a))
}

fn colony_paint(
    sim: &mut Sim,
    kind: colony::query::BrushKind,
    at: &[[i64; 3]],
    radius: f64,
    animals: &[u64],
    picked_stands: &[u64],
) -> Result<Vec<colony::DesignationKind>, String> {
    use colony::DesignationKind as K;
    use colony::query::BrushKind;
    if at.is_empty() && animals.is_empty() && picked_stands.is_empty() {
        return Err("paint needs picked cells, animals or stands".into());
    }
    let columns = colony_brush_columns(sim.world(), at, radius)?;
    let mut sites: Vec<_> = columns
        .iter()
        .filter_map(|&(x, z)| {
            sim.world()
                .view()
                .surface_y(i64::from(x), z)
                .map(|y| cubarium_voxel_flora::Site { x, y, z })
        })
        .collect();
    sites.sort_unstable();
    let mut orders = Vec::new();
    match kind {
        BrushKind::Fell => {
            // BRUSH-TARGET: the verb comes from a standing stand carrying the fellable role;
            // who can take the order is assignment's business.
            let mut stands: Vec<_> = sim
                .flora()
                .view()
                .stands
                .iter()
                .filter(|s| sites.binary_search(&s.site).is_ok() || picked_stands.contains(&s.id))
                .map(|s| (s.id, s.site))
                .filter(|&(stand, site)| colony::brush::fell(sim.flora(), stand, site))
                .collect();
            stands.sort_unstable_by_key(|s| s.0);
            orders.extend(stands.into_iter().map(|(stand, site)| K::Fell { stand, site }));
        }
        BrushKind::Gather => {
            // PICK-STAND: the picked stands' own sites (a crown pick names its tree, whose
            // fruit is booked on its site) and the vine-bearing wall cells the stroke picked
            // (a vine hangs below its column's top, which the footprint alone never reaches).
            let flora = sim.flora().view();
            sites.extend(flora.stands.iter().filter(|s| picked_stands.contains(&s.id)).map(|s| s.site));
            sites.extend(at.iter().filter_map(|&cell| colony_vine_site(sim.world(), sim.flora(), cell, None)));
            sites.sort_unstable();
            sites.dedup();
            let sites: Vec<_> = sites
                .into_iter()
                .filter(|&s| colony::brush::gather(sim.flora(), s))
                .collect();
            if !sites.is_empty() {
                orders.push(K::Gather { sites });
            }
        }
        BrushKind::Hunt => {
            let mut ids: std::collections::BTreeSet<_> = sim
                .fauna()
                .view()
                .animals
                .iter()
                .filter(|a| columns.binary_search(&(a.site.x, a.site.z)).is_ok())
                .map(|a| a.id)
                .collect();
            ids.extend(animals.iter().copied());
            orders.extend(
                ids.into_iter()
                    .filter(|&id| colony_hunt_target(sim.fauna(), id).is_some())
                    .map(|animal| K::Hunt { animal }),
            );
        }
    }
    if orders.is_empty() {
        return Err("no targets in the selection".into());
    }
    Ok(orders)
}

/// A species as `jobs_at` shows it: the field guide's name, or the id when the guide lacks it.
fn shown_species(id: &str) -> String {
    crate::guide::display_name(id).unwrap_or(id).to_string()
}

/// **The vine-bearing wall voxel a pick names** (PICK-STAND), as gather's sites are: the
/// solid voxel `cell` itself when a covered face of it is the one hit (`face`, the pick's face
/// number: 0 −z, 2 +z, 3 −x, 4 +x, 5 −y; any of its covered faces when `None`), or, for a
/// pick on a stamped vine cell (the vine drawn as voxels: the air cell in front of its
/// face), the wall voxel behind it whose covered face looks into `cell`.
fn colony_vine_site(
    world: &World,
    flora: &cubarium_voxel_flora::Flora,
    cell: [i64; 3],
    face: Option<u8>,
) -> Option<cubarium_voxel_flora::Site> {
    use cubarium_voxel_flora::{Face, FaceDir, Site};
    let c = world.config();
    if cell[0] < 0
        || cell[0] >= i64::from(c.width)
        || cell[1] < 0
        || cell[1] >= i64::from(c.height)
        || cell[2] < 0
        || cell[2] >= i64::from(c.depth)
    {
        return None;
    }
    let [x, y, z] = cell.map(|v| v as u32);
    let cover = flora.view().cover;
    let covered = |s: (u32, u32, u32), dir| cover.face(Face::new(s.0, s.1, s.2, dir)).is_some();
    if world.view().material_at(cell[0], y, z).is_solid() {
        let dirs: &[FaceDir] = match face {
            None => &FaceDir::ALL,
            Some(0) => &[FaceDir::NegZ],
            Some(2) => &[FaceDir::PosZ],
            Some(3) => &[FaceDir::NegX],
            Some(4) => &[FaceDir::PosX],
            Some(5) => &[FaceDir::Down],
            // The top face carries no vine.
            Some(_) => &[],
        };
        return dirs.iter().any(|&d| covered((x, y, z), d)).then_some(Site { x, y, z });
    }
    FaceDir::ALL.iter().find_map(|&d| {
        let (dx, dy, dz) = d.offset();
        let (wx, wy) = (cell[0] - dx, cell[1] - dy);
        // The wall voxel behind: z across the seam on a torus, none past a ring's wall.
        let wz = c.wrap().z(cell[2] - dz)?;
        if wy < 0 || wy >= i64::from(c.height) {
            return None;
        }
        let w = (wx.rem_euclid(i64::from(c.width)) as u32, wy as u32, wz);
        covered(w, d).then_some(Site { x: w.0, y: w.1, z: w.2 })
    })
}

fn colony_jobs_at(sim: &mut Sim, args: JobsAtArgs) -> colony::query::JobsAtReply {
    let JobsAtArgs { cell, animal, stand, face } = args;
    use colony::query::{BrushKind as J, BrushTarget as T, JobsAtReply};
    let mut reply = JobsAtReply {
        jobs: Vec::new(),
        target: T::None,
        species: None,
        troop: None,
    };
    if let Some(id) = animal {
        if let Some(a) = colony::jobs::hunt::target(sim.fauna(), id) {
            reply.target = T::Animal;
            reply.species = a.founder.map(|f| shown_species(f.name()));
            if colony_hunt_target(sim.fauna(), id).is_some() {
                reply.jobs.push(J::Hunt);
            }
        }
        return reply;
    }
    if colony_brush_columns(sim.world(), &[cell], 0.0).is_err() {
        return reply;
    }
    let [x, y, z] = cell.map(|v| v as u32);
    let site = cubarium_voxel_flora::Site { x, y, z };
    // PICK-STAND: the stand the pick drew (a crown or trunk cell above its root names it by
    // id); else one rooted on the picked cell, when its top was hit (or no face is given): a
    // side of that cell is the wall, and maybe its vine.
    let flora = sim.flora().view();
    let on_top = face.is_none_or(|f| f == 1);
    // MYC-DRAW: a troop cap's draw id (the presenter's `stand::cap_draw_id`: `CapDraw::id`,
    // `1 << 63 | net << 8 | slot`, with bit 62 set too) names its troop.
    let cap_net = stand.filter(|&id| id >> 62 == 0b11).map(|id| ((id >> 8) & u64::from(u32::MAX)) as u32);
    let picked = stand
        .filter(|_| cap_net.is_none())
        .and_then(|id| flora.stands.iter().find(|s| s.id == id))
        .or_else(|| flora.stand_at(site).or_else(|| flora.fungus_at(site)).filter(|_| on_top && cap_net.is_none()));
    // MYC-DRAW: else the troop whose caps cover the picked face.
    let troop = match picked {
        Some(_) => None,
        None => cap_net.or_else(|| flora.troop_at(site).filter(|_| on_top)),
    };
    if let Some(net) = troop
        && let Some(tr) = flora.network(net).and_then(|n| n.troop.as_ref())
    {
        let mut caps = Vec::new();
        flora.troop_caps(&mut caps);
        let sums = flora.network_sums(net).unwrap_or_default();
        reply.target = T::Stand;
        reply.species = Some(shown_species(cubarium_voxel_flora::Species::Glowcap.name()));
        reply.troop = Some(colony::query::TroopPick {
            net,
            caps: caps.iter().filter(|c| c.net == net).count() as u32,
            cap_kg: tr.caps.organic.max(0.0),
            mass_kg: sums.mass,
            capacity_kg: sums.capacity,
            health: if sums.capacity > 0.0 { sums.mass / sums.capacity } else { 0.0 },
        });
        return reply;
    }
    if let Some(st) = picked {
        let (id, site) = (st.id, st.site);
        reply.target = T::Stand;
        reply.species = Some(shown_species(st.species.name()));
        // BRUSH-TARGET: target-only, as `paint` filters it.
        if colony::brush::fell(sim.flora(), id, site) {
            reply.jobs.push(J::Fell);
        }
        if colony::brush::gather(sim.flora(), site) {
            reply.jobs.push(J::Gather);
        }
    } else if let Some(wall) = colony_vine_site(sim.world(), sim.flora(), cell, face) {
        reply.target = T::Vine;
        reply.species = Some(shown_species(crate::guide::LATTICEVINE));
        if colony::brush::gather(sim.flora(), wall) {
            reply.jobs.push(J::Gather);
        }
    } else if sim
        .world()
        .view()
        .material_at(i64::from(x), y, z)
        .is_solid()
    {
        reply.target = T::Ground;
    }
    reply
}

fn colony_edit(sim: &mut Sim, edit: ColonyEdit) -> Result<(Option<u64>, u32, Vec<u64>), String> {
    use colony::query::DesignateKind;
    use colony::DesignationKind as K;
    let result = match edit {
        ColonyEdit::Designate {
            kind,
            bounds,
            layer,
            face,
            priority,
            instant,
        } => {
            colony_face(face)?;
            let cells = colony_cells(sim.world(), bounds, layer, kind)?;
            let sites: Vec<_> = cells
                .iter()
                .map(|&[x, y, z]| cubarium_voxel_flora::Site { x, y, z })
                .collect();
            let mut orders = Vec::new();
            match kind {
                DesignateKind::Dig => orders.push(K::Dig { cells }),
                DesignateKind::Dump => orders.push(K::Dump { cells }),
                DesignateKind::Gather => orders.push(K::Gather { sites }),
                DesignateKind::Fell => {
                    // BRUSH-REASON: the brush's fell rule (`fell::target`: a standing stand that
                    // carries the fellable role), shared with paint and jobs_at.
                    let mut stands: Vec<_> = sim
                        .flora()
                        .view()
                        .stands
                        .iter()
                        .filter(|s| sites.binary_search(&s.site).is_ok())
                        .map(|s| (s.id, s.site))
                        .filter(|&(stand, site)| colony::brush::fell(sim.flora(), stand, site))
                        .collect();
                    stands.sort_unstable_by_key(|s| s.0);
                    orders.extend(stands.into_iter().map(|(stand, site)| K::Fell { stand, site }));
                }
                DesignateKind::Hunt => {
                    orders.extend(
                        sim.fauna()
                            .view()
                            .animals
                            .iter()
                            .filter(|a| {
                                colony::brush::hunt(a) && sites.binary_search(&a.site).is_ok()
                            })
                            .map(|a| K::Hunt { animal: a.id }),
                    );
                }
            }
            orders.retain(|o| match o {
                K::Dig { cells } | K::Dump { cells } => !cells.is_empty(),
                K::Gather { sites } => !sites.is_empty(),
                _ => true,
            });
            if orders.is_empty() {
                return Err("no targets in the selection".into());
            }
            colony_orders(sim, orders, priority, instant)
        }
        ColonyEdit::Paint { kind, at, radius, animals, stands, priority, instant } => {
            let orders = colony_paint(sim, kind, &at, radius, &animals, &stands)?;
            colony_orders(sim, orders, priority, instant)
        }
        ColonyEdit::Cancel { id } => colony_cancel(sim, id).map(|(id, count)| (id, count, Vec::new())),
        ColonyEdit::Priority { id, dots } => {
            colony::set_priority(sim.fauna_mut(), id, dots)?;
            Ok((Some(id), 1, Vec::new()))
        }
        // LANDING-PROVISIONS: the landing party knob unless told otherwise, with its store and
        // provisions (`Sim::land`). Dev: kept for tests and the dev menu.
        ColonyEdit::Spawn { at, n } => sim.land(at, n).map(|(first, count)| (first, count, Vec::new())),
        // SUMMON-READY: the landing party at the site the readiness check judged, refused with
        // the check's words while the world is not ready (`Sim::summon`). SUMMON-AGES: the
        // party's ages, young adults unless told otherwise.
        ColonyEdit::Summon { ages } => sim
            .summon_with(ages.unwrap_or(cubarium_voxel_fauna::ArrivalAge::Young))
            .map(|(_, first, count)| (first, count, Vec::new())),
        ColonyEdit::Craft { building, count } => {
            colony::jobs::craft::order(sim.fauna_mut(), building, count)?;
            Ok((Some(building), count, Vec::new()))
        }
        // CRAFT-SIM: the colony window's keep-N order and its cancel.
        ColonyEdit::CraftKeep { building, count } => {
            colony::jobs::craft::keep(sim.fauna_mut(), building, count)?;
            Ok((Some(building), count, Vec::new()))
        }
        ColonyEdit::CraftCancel { building } => {
            colony::jobs::craft::cancel(sim.fauna_mut(), building)?;
            Ok((Some(building), 0, Vec::new()))
        }
        ColonyEdit::Blueprint { kind, at, face, wall, priority } => {
            let bp = colony_blueprint(sim, kind, at, face, wall)?;
            let id = colony::blueprints::place_at_dots(sim.fauna_mut(), bp, priority)?;
            Ok((Some(id), 1, Vec::new()))
        }
        ColonyEdit::Unlock { what: _ } => {
            Err("unlock state is not available in the colony contract yet".into())
        }
        // BEACONS: ongoing work in an area, flown out like a painted order (`colony::beacons`).
        ColonyEdit::Beacon { kind, at, radius, crew, until, priority, instant } => {
            let at = colony_beacon_cell(sim.world(), at)?;
            let terms = colony::beacons::Terms { kind, at, radius, crew, until, dots: priority };
            let id = colony::beacons::place(sim.fauna_mut(), terms, instant)?;
            Ok((Some(id), 1, Vec::new()))
        }
        ColonyEdit::BeaconSet { id, radius, crew, until, priority } => {
            colony::beacons::set(sim.fauna_mut(), id, radius, crew, until.map(|u| u.until()), priority)?;
            Ok((Some(id), 1, Vec::new()))
        }
        ColonyEdit::BeaconMove { id, at, instant } => {
            let at = colony_beacon_cell(sim.world(), at)?;
            colony::beacons::move_to(sim.fauna_mut(), id, at, instant)?;
            Ok((Some(id), 1, Vec::new()))
        }
        // PLAN-LAYER: the AI's plan (`colony::plan`); no drone, its diff opens at once.
        ColonyEdit::Plan { bounds, cells, target, priority } => {
            let cells = colony_plan_cells(sim, bounds.as_ref(), &cells)?;
            let change = sim.with_layers_mut(|world, _, fauna| colony::plan::set(fauna, &world.view(), &cells, target, priority))?;
            Ok((None, change.cells, change.opened))
        }
        ColonyEdit::PlanClear { bounds, cells } => {
            let cells = colony_plan_cells(sim, bounds.as_ref(), &cells)?;
            let change = sim.with_layers_mut(|world, _, fauna| colony::plan::clear(fauna, &world.view(), &cells))?;
            Ok((None, change.cells, change.opened))
        }
        // DIRT-PILE: a covered dirt pile centred on the column at `at` (`colony::pile::place_at`).
        ColonyEdit::Pile { at } => {
            let c = sim.world().config();
            if at[0] < 0 || at[0] >= i64::from(c.width) || at[2] < 0 || at[2] >= i64::from(c.depth) {
                return Err("pile column is outside the world".into());
            }
            let (x, z) = (at[0] as u32, at[2] as u32);
            let id = sim.with_layers_mut(|world, _, fauna| colony::pile::place_at(fauna, &world.view(), x, z))?;
            Ok((Some(id), 1, Vec::new()))
        }
        ColonyEdit::PlanPriority { bounds, cells, dots } => {
            let cells = colony_plan_cells(sim, bounds.as_ref(), &cells)?;
            let change = sim.with_layers_mut(|world, _, fauna| colony::plan::set_dots(fauna, &world.view(), &cells, dots))?;
            Ok((None, change.cells, change.opened))
        }
    };
    if result.is_ok() {
        // Publish commands while paused too, without advancing the simulation or committing jobs.
        sim.with_layers_mut(|world, _, fauna| colony::marks::publish(fauna.ecs_mut(), &world.view()));
    }
    result
}

/// The `blueprint` edit's checks and its planned blueprint (PLAN-VIEW: shared with the
/// `blueprint_preview` read, so a preview is refused with the words the edit would be).
fn colony_blueprint(sim: &Sim, kind: colony::BuildingKind, at: [i64; 3], face: [i8; 3], wall: Option<cubarium_voxel_fauna::settlement::WallMaterial>) -> Result<colony::blueprints::Blueprint, String> {
    colony_face(face)?;
    let c = sim.world().config();
    if at[0] < 0 || at[0] >= i64::from(c.width) || at[1] < 0 || at[1] >= i64::from(c.height) || at[2] < 0 || at[2] >= i64::from(c.depth) {
        return Err("blueprint origin is outside the world".into());
    }
    // STATIONS-A: a blueprint goes on a top face: its origin is the picked floor cell
    // (J-DIG-BUILD's templates, `blueprints::plan_with`), its Build orders open at once.
    if face != [0, 1, 0] {
        return Err("a blueprint goes on the top of the ground".into());
    }
    // PLAN-LAYER: a plan building is the plan's own (its `plan` edit), never placed.
    if kind == colony::BuildingKind::Plan {
        return Err("a plan building comes from the plan (the `plan` edit)".into());
    }
    // DIRT-PILE: a pile is placed by the `pile` edit (or by the colony), not a blueprint.
    if kind == colony::BuildingKind::DirtPile {
        return Err("a dirt pile is placed with the `pile` edit".into());
    }
    let origin = [at[0] as u32, at[1] as u32, at[2] as u32];
    if !sim.world().view().material_at(at[0], origin[1], origin[2]).is_solid() {
        return Err("a blueprint needs solid ground under it".into());
    }
    let config = sim.fauna().config().clone();
    let wall = wall.unwrap_or(config.settlement.dig.shelter_wall);
    Ok(colony::blueprints::plan_with(&config, kind, origin, &sim.world().view(), wall))
}

/// **PLAN-VIEW: the plan view's reads** ([`PlanViewRead`]).
fn colony_plan_view(sim: &Sim, read: PlanViewRead) -> Result<Value, String> {
    use colony::DesignationKind as K;
    let xyz = |c: [u32; 3]| json!([c[0], c[1], c[2]]);
    // A preview reads the world, not the colony: the colony is borrowed only by the reads
    // that use it, never cloned (PLAN-VIEW review, 2026-11-26).
    if let PlanViewRead::BlueprintPreview { kind, at, face, wall } = read {
        return Ok(match colony_blueprint(sim, kind, at, face, wall) {
            Ok(bp) => json!({"cells": bp.cells.iter().map(|c| xyz(c.cell)).collect::<Vec<_>>(), "error": null}),
            Err(e) => json!({"cells": [], "error": e}),
        });
    }
    let state = colony_state_ref(sim.fauna());
    match read {
        PlanViewRead::BlueprintPreview { .. } => unreachable!("answered above"),
        // CRAFT-SIM: null, or the building's id, kind and whether it crafts or stores.
        PlanViewRead::BuildingAt(cell) => Ok(to(&colony::query::building_at(&state, sim.fauna().config(), sim.world().config(), cell))),
        PlanViewRead::Buildings => {
            let voxel_m = sim.world().config().voxel_m;
            // Each building's Build orders, indexed once (not a scan of every order per building).
            let mut orders_of: FxHashMap<u64, Vec<u64>> = FxHashMap::default();
            for d in &state.designations.list {
                if let K::Build { blueprint } = d.kind {
                    orders_of.entry(blueprint).or_default().push(d.id);
                }
            }
            let rows: Vec<Value> = state
                .buildings
                .0
                .iter()
                .filter(|b| !b.complete && !matches!(b.kind, colony::BuildingKind::Plan | colony::BuildingKind::DirtPile))
                .map(|b| {
                    let orders = orders_of.get(&b.id).map_or(&[][..], Vec::as_slice);
                    json!({"id": b.id, "kind": b.kind.name(), "origin": xyz(b.origin), "at": b.at(voxel_m),
                        "cells": b.cells.len(), "built": b.cells.iter().filter(|c| c.built).count(), "orders": orders})
                })
                .collect();
            Ok(json!({"buildings": rows}))
        }
        PlanViewRead::OrderCells(id) => {
            let site = |s: &cubarium_voxel_flora::Site| [s.x, s.y, s.z];
            let unbuilt = |b: u64| -> Vec<[u32; 3]> { state.buildings.get(b).map_or_else(Vec::new, |b| b.cells.iter().filter(|c| !c.built).map(|c| c.cell).collect()) };
            let of_order = |d: &colony::Designation| -> Vec<[u32; 3]> {
                match &d.kind {
                    K::Dig { cells } | K::Dump { cells } => cells.clone(),
                    K::Gather { sites } => sites.iter().map(site).collect(),
                    K::Fell { site: s, .. } | K::Butcher { site: s, .. } => vec![site(s)],
                    K::Hunt { animal } => sim.fauna().view().animals.iter().filter(|a| a.id == *animal).map(|a| site(&a.site)).collect(),
                    K::Build { blueprint } => unbuilt(*blueprint),
                    K::Haul { .. } => Vec::new(),
                }
            };
            let mut cells: Vec<[u32; 3]> = if let Some(d) = state.designations.get(id) {
                of_order(d)
            } else if state.buildings.get(id).is_some() {
                unbuilt(id)
            } else if let Some(b) = state.beacons.0.iter().find(|b| b.id == id) {
                let (open, taken) = colony::beacons::orders_of(&state, b);
                let mut c: Vec<_> = open.iter().chain(&taken).filter_map(|o| state.designations.get(*o)).flat_map(|d| of_order(d)).collect();
                c.push(b.at);
                c
            } else if let Some(p) = state.plan.piece(id) {
                p.cells.iter().map(|c| c.cell).collect()
            } else {
                return Err(format!("no order, blueprint, beacon or plan piece {id}"));
            };
            cells.sort_unstable();
            cells.dedup();
            Ok(json!({"id": id, "cells": cells.into_iter().map(xyz).collect::<Vec<_>>()}))
        }
    }
}

/// PLAN-LAYER: a plan edit's cells (its box's every row and its listed cells), at most the
/// running world's `plan.edit_max_cells`.
fn colony_plan_cells(sim: &Sim, bounds: Option<&colony::query::BoxSel>, cells: &[[i64; 3]]) -> Result<Vec<colony::Cell>, String> {
    let c = sim.world().config();
    let max = sim.fauna().config().settlement.plan.edit_max_cells;
    colony::query::plan_cells(bounds, cells, c.wrap(), c.height, max)
}

/// A beacon's cell from an edit's `at`: inside the world (x and z as given, not wrapped).
fn colony_beacon_cell(world: &World, at: [i64; 3]) -> Result<colony::Cell, String> {
    let c = world.config();
    if at[0] < 0
        || at[0] >= i64::from(c.width)
        || at[1] < 0
        || at[1] >= i64::from(c.height)
        || at[2] < 0
        || at[2] >= i64::from(c.depth)
    {
        return Err("beacon cell is outside the world".into());
    }
    Ok([at[0] as u32, at[1] as u32, at[2] as u32])
}

fn colony_cancel(sim: &mut Sim, id: u64) -> Result<(Option<u64>, u32), String> {
    use colony::{ColonyState, DesignationKind as K};
    // Read borrowed, never cloned (the plan reads' rule, PLAN-VIEW review 2026-11-26); the
    // borrow ends before the edit.
    let state = colony_state_ref(sim.fauna());
    // BEACONS: a beacon's removal cancels its orders not done the way `cancel` does any order
    // (their workers idle, their ops cancelled), then the beacon goes.
    let beacon = colony::beacons::live_orders(&state, id);
    let designation = state.designations.get(id);
    let building =
        state
            .buildings
            .get(id)
            .map(|b| b.id)
            .or_else(|| match designation.map(|d| &d.kind) {
                Some(K::Build { blueprint }) => Some(*blueprint),
                _ => None,
            });
    if designation.is_none() && building.is_none() && beacon.is_none() {
        return Err(format!("no designation, blueprint or beacon {id}"));
    }
    // DIRT-PILE: a pile is the colony's store of dirt, not a blueprint: nothing to cancel.
    if building.and_then(|b| state.buildings.get(b)).is_some_and(|b| b.kind == colony::BuildingKind::DirtPile) {
        return Err(format!("building {id} is a dirt pile, not a blueprint"));
    }
    let ids: Vec<_> = state
        .designations
        .list
        .iter()
        .filter(|d| {
            d.id == id
                || matches!(d.kind, K::Build { blueprint } if Some(blueprint) == building)
                || beacon.as_ref().is_some_and(|b| b.contains(&d.id))
        })
        .map(|d| d.id)
        .collect();
    let workers: Vec<_> = colony::colonists(sim.fauna()).into_iter().filter_map(|(id, _)| {
        let (_, job, _, _) = colony::colonist(sim.fauna(), id)?;
        (job.designation.is_some_and(|d| ids.contains(&d))
            || matches!(job.dest, Some(colony::Dest::Blueprint { building: b, .. }) if Some(b) == building))
            .then_some(id)
    }).collect();
    let ops: Vec<_> = state.ops.0.values().filter(|op| op.colonist.is_some_and(|c| workers.contains(&c))
        || matches!(op.request, colony::Request::Build { blueprint, .. } | colony::Request::Supply { blueprint, .. }
            if Some(blueprint) == building)).map(|op| op.id).collect();
    drop(state);
    sim.with_layers_mut(|world, _, fauna| {
        for op in ops {
            colony::cancel(fauna, op)?;
        }
        for worker in workers {
            colony::set_job(fauna, worker, colony::Job::idle())?;
        }
        let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
        for id in ids {
            state.designations.remove(id);
        }
        if beacon.is_some() {
            colony::beacons::remove(&mut state, id);
        }
        if let Some(id) = building {
            let b = state.buildings.get_mut(id).ok_or("blueprint disappeared")?;
            let supplied = b.take_supplied(world.config().voxel_m);
            b.cells.retain(|c| c.built);
            b.complete = true;
            let remove = b.cells.is_empty();
            let store_id = b.store;
            for (held, at) in supplied {
                state.put_loose(held, at);
            }
            if remove {
                if let Some(sid) = store_id {
                    if let Some(k) = state.stores.0.iter().position(|s| s.id == sid) {
                        let store = state.stores.0.remove(k);
                        for lot in store.lots {
                            state.put_loose(lot, store.at);
                        }
                    }
                }
                state.buildings.0.retain(|b| b.id != id);
            }
        }
        Ok((Some(id), 1))
    })
}

fn colony_worker(
    fauna: &Fauna,
    state: &colony::ColonyState,
    id: u64,
    wrap: cubarium_voxel::Wrap,
) -> Result<colony::query::ColonistReply, String> {
    use colony::{Dest, Target};
    let (interrupted, refused) = colony::query::colonist_offers(state, id);
    let (_, job, carry, needs) =
        colony::colonist(fauna, id).ok_or_else(|| format!("no colonist {id}"))?;
    let urge = colony::urge(fauna, id);
    let view = fauna.view();
    let body = view
        .animals
        .iter()
        .find(|a| a.id == id)
        .ok_or_else(|| format!("no living colonist {id}"))?;
    let units = &fauna.config().settlement.units;
    Ok(colony::query::ColonistReply {
        colonist: colony::query::ColonistRow {
            id,
            job: job.kind.name().into(),
            phase: job.phase.name().into(),
            blocked: job.blocked.map(|b| b.name().into()),
            equipped: carry.spear.as_ref().map(|h| colony_stock(h, units)),
            carry: carry.load.as_ref().map(|h| colony_stock(h, units)),
            hunger: needs.hunger,
            rest: needs.rest,
            fear: needs.fear,
            at: [body.pose.x, body.pose.y_m, body.pose.z],
            interrupted,
            refused,
            doing: colony::pile::doing(state, &job, wrap).map(str::to_owned),
            relieve: urge.map_or(0.0, |u| u.level),
            relieved: urge.and_then(|u| u.last).map(colony::query::ReliefRow::of),
        },
        designation: job.designation,
        target: job.target.map(|t| match t {
            Target::Workshop(id) => format!("workshop {id}"),
            Target::ArmAtStore(id) => format!("store {id}"),
            Target::Animal(id) => format!("animal {id}"),
            Target::Plant(id) => format!("plant {id}"),
            Target::Item(id) => format!("item {id}"),
            Target::Designation(id) => format!("designation {id}"),
            Target::Site(c) => format!("site {},{},{}", c[0], c[1], c[2]),
            Target::Seat { party, seat } => format!("party {party} seat {seat}"),
        }),
        dest: job.dest.map(|d| match d {
            Dest::Store(id) => format!("store {id}"),
            Dest::Shelter(id) => format!("shelter {id}"),
            Dest::Blueprint { building, cell } => {
                format!("blueprint {building} {},{},{}", cell[0], cell[1], cell[2])
            }
            Dest::Dump(c) => format!("dump {},{},{}", c[0], c[1], c[2]),
            Dest::Column { x, z } => format!("column {x},{z}"),
            Dest::Station(s) => format!("station {s}"),
            Dest::Pile(c) => format!("pile {},{},{}", c[0], c[1], c[2]),
            Dest::Latrine(b) => format!("latrine {b}"),
            Dest::Away(c) => format!("away {},{},{}", c[0], c[1], c[2]),
            Dest::InPlace { accident } => if accident { "in place (accident)".into() } else { "in place".into() },
            Dest::Cistern(b) => format!("cistern {b}"),
        }),
        op: job.op,
        progress: job.progress,
    })
}

fn colony_stock(
    held: &colony::Held,
    units: &cubarium_voxel_fauna::ItemUnits,
) -> colony::query::StockRow {
    colony::query::StockRow {
        id: held.id,
        item: held.stock.item(),
        items: held.stock.items(units),
    }
}

fn colony_query(sim: &Sim, id: Option<u64>) -> Result<Value, String> {
    use colony::DesignationKind as K;
    use colony::query::{Backlog, ColonyReply, DesignationRow, StoreRow};
    let fauna = sim.fauna();
    let state = colony_state_ref(fauna);
    if let Some(id) = id {
        return colony_worker(fauna, &state, id, sim.world().config().wrap()).map(|r| to(&r));
    }
    let tick = sim.world().tick();
    let units = &fauna.config().settlement.units;
    let colonists: Vec<_> = colony::colonists(fauna)
        .into_iter()
        .filter_map(|(id, _)| colony_worker(fauna, &state, id, sim.world().config().wrap()).ok().map(|r| r.colonist))
        .collect();
    // STATIONS-A: the stations, their dials counted for the colonists standing.
    let stations = colony::query::station_rows(&state, fauna.config(), colonists.len(), sim.world().config().day.day_s(), sim.world().config().voxel_m, sim.world().tick());
    let designations = state
        .designations
        .list
        .iter()
        .map(|d| {
            let (status, by) = match d.status {
                colony::Status::Open => ("open", None),
                colony::Status::Claimed(by) => ("claimed", Some(by)),
                colony::Status::Done => ("done", None),
            };
            let cells = match &d.kind {
                K::Dig { cells } | K::Dump { cells } => cells.len(),
                K::Gather { sites } => sites.len(),
                K::Build { blueprint } => {
                    state.buildings.get(*blueprint).map_or(0, |b| b.cells.len())
                }
                _ => 1,
            };
            DesignationRow {
                id: d.id,
                at: d.place(
                    sim.world().config().voxel_m,
                    |id| fauna.view().animals.iter().find(|a| a.id == id).map(|a| [a.pose.x, a.pose.y_m, a.pose.z]),
                    |id| state.buildings.get(id).map(|b| b.origin),
                ),
                kind: d.kind.name().into(),
                status: status.into(),
                by,
                cells: cells as u32,
                blocked: d.blocked.map(|b| b.name().into()),
                priority: d.priority,
                not_delivered: colony::query::not_delivered(d, tick),
                interrupted: colony::query::interrupted(d),
                refused: colony::query::refused(d),
                beacon: d.beacon,
                plan: d.plan,
            }
        })
        .collect();
    let stores = state
        .stores
        .0
        .iter()
        .map(|s| StoreRow {
            id: s.id,
            building: s.building,
            capacity: s.capacity,
            held_items: s.held_items(units),
            lots: s.lots.iter().map(|h| colony_stock(h, units)).collect(),
        })
        .collect();
    Ok(to(&ColonyReply {
        orders: colony::query::OrderLevels { levels: fauna.config().settlement.orders.levels, normal: fauna.config().settlement.orders.normal },
        colonists,
        designations,
        stores,
        loose: state
            .items
            .0
            .iter()
            .map(|i| colony_stock(&i.stock, units))
            .collect(),
        backlog: Backlog {
            ops: state.pending.queue.len() as u32,
            next_flush_tick: state.pending.next_flush_tick,
        },
        stations,
        // BEACONS: each beacon's terms and state.
        beacons: colony::query::beacon_rows(&state, tick, sim.world().config().voxel_m),
        // PLAN-LAYER: each plan piece's counts (its cells: `query("plan")`).
        plan: colony_plan(sim, &state, false, None).pieces,
        // DIRT-PILE: each pile's footprint and how full it is.
        piles: colony::pile::rows(&state, sim.world().config().voxel_m, sim.world().config().width),
        // CRAFT-SIM: each grill's and workbench's recipe, order, maker and wait.
        crafting: colony::jobs::craft::rows(fauna, &sim.world().view()),
        // GOAL-LINE: the staged goal shown now.
        goal: Some(colony::query::goal_row(&state)),
    }))
}

/// The colony's state, borrowed (an empty one, owned, with no colony layer): reads that only
/// look never clone it.
fn colony_state_ref(fauna: &cubarium_voxel_fauna::Fauna) -> std::borrow::Cow<'_, colony::ColonyState> {
    fauna.ecs().get_resource::<colony::ColonyState>().map_or_else(|| std::borrow::Cow::Owned(colony::ColonyState::default()), std::borrow::Cow::Borrowed)
}

/// PLAN-LAYER: the plan's rows against the running world (`colony::query::plan_rows`).
fn colony_plan(sim: &Sim, state: &colony::ColonyState, cells: bool, only: Option<&[u32]>) -> colony::query::PlanReply {
    let fauna = sim.fauna();
    let blocked = |c: u64| colony::colonist(fauna, c).and_then(|(_, j, _, _)| j.blocked);
    colony::query::plan_rows(state, &sim.world().view(), &blocked, cells, only)
}

#[cfg(test)]
mod founding_rejection_tests {
    use super::*;
    use cubarium_voxel_sim::found::{LayerConfig, TerrainRejection};

    #[test]
    fn rejected_terrain_reports_structured_reason_without_installing_or_redrawing() {
        let params = SimParams {
            world: cubarium_voxel::Config {
                width: 16,
                height: 12,
                depth: 4,
                voxel_m: 0.25,
                ..Default::default()
            },
            ..Default::default()
        };
        // A raised wall across the whole strip breaks its closed walking route.
        let mut world = World::empty(params.world.clone());
        for z in 0..params.world.depth {
            for x in 0..params.world.width as i64 {
                let top = if x == 8 { 7 } else { 4 };
                for y in 1..=top {
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x, y, z, material: cubarium_voxel::Material::Rock,
                    });
                }
            }
        }
        let terrain = format!("{:016x}", world.terrain_hash());
        let layers = LayerConfig::new(&params.resolve_sets(&[]).unwrap(), params.world.voxel_m);
        let (flora, fauna) = layers.layers();
        let seed = world.config().seed;
        let mut session = Session::new(SessionOptions {
            placement_tries: 3,
            ..Default::default()
        });
        {
            let mut candidates = session.candidates.lock().unwrap();
            candidates.spec = Some(WorldSpec {
                seed: Some(seed),
                ..Default::default()
            });
            candidates.params = Some(params.clone());
            candidates.list.push(Candidate {
                slot: Slot::Ready(Arc::new(Prepared {
                    world,
                    flora,
                    fauna,
                    label: "no-route fixture".into(),
                    exec: params,
                })),
                info: CandidateInfo {
                    index: 0,
                    state: "ready".into(),
                    seed: Some(seed),
                    terrain: Some(terrain.clone()),
                    label: None,
                    error: None,
                    summary: None,
                    populations: None,
                    feasible: Some(false),
                    notes: Vec::new(),
                },
            });
        }
        // Intercept the worker's install channel; completion is joined, with no polling.
        let (to_sim, installs) = mpsc::channel();
        session.to_sim = to_sim;
        session.promote(0).unwrap();
        let worker = session.threads.workers.lock().unwrap().pop().unwrap();
        worker.join().unwrap();

        let info = session.founding();
        assert_eq!(info.state, "rejected");
        assert_eq!(
            info.terrain_rejection,
            Some(TerrainRejection::NoClosedWalkRoute)
        );
        assert!(info.error.as_deref().is_some_and(|e| !e.is_empty()));
        assert_eq!(
            (info.attempt, info.phase.as_str()),
            (0, ""),
            "no pre-roll or placement"
        );
        assert_eq!(
            (info.seed, info.terrain.as_ref()),
            (Some(seed), Some(&terrain))
        );
        let status = serde_json::to_value(&info).unwrap();
        assert_eq!(status["terrain_rejection"]["check"], "no_closed_walk_route");
        assert_eq!(
            serde_json::from_value::<FoundingInfo>(status).unwrap(),
            info
        );
        let candidates = session.candidates();
        assert_eq!(candidates.len(), 1);
        assert_eq!(
            (candidates[0].seed, candidates[0].terrain.as_ref()),
            (Some(seed), Some(&terrain))
        );
        assert!(
            matches!(installs.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "nothing sent for installation"
        );
        assert_eq!(session.status().generation, 0);
        assert_eq!(session.workers(), 0);
    }

    /// A flat open soil plane over the whole strip: a closed walking route, no shade.
    fn open_plane(config: &cubarium_voxel::Config) -> World {
        let mut world = World::empty(config.clone());
        for z in 0..config.depth {
            for x in 0..config.width as i64 {
                for y in 1..=2 {
                    world.apply(cubarium_voxel::Command::SetMaterial {
                        x, y, z, material: cubarium_voxel::Material::Soil,
                    });
                }
            }
        }
        world
    }

    /// Promote `world` as the only ready candidate and join its founding: the founding's
    /// status, the install channel, and the session (for its candidates and generation).
    fn found_one(
        world: World,
        params: SimParams,
        sets: Vec<String>,
        options: SessionOptions,
    ) -> (Session, FoundingInfo, mpsc::Receiver<ToSim>) {
        let resolved = params.resolve_sets(&sets).unwrap();
        let layers = LayerConfig::new(&resolved, params.world.voxel_m);
        let (flora, fauna) = layers.layers();
        let seed = world.config().seed;
        let terrain = format!("{:016x}", world.terrain_hash());
        let mut session = Session::new(options);
        {
            let mut candidates = session.candidates.lock().unwrap();
            candidates.spec = Some(WorldSpec { seed: Some(seed), sets, ..Default::default() });
            candidates.params = Some(params.clone());
            candidates.list.push(Candidate {
                slot: Slot::Ready(Arc::new(Prepared {
                    world, flora, fauna, label: "fixture".into(), exec: params,
                })),
                info: CandidateInfo {
                    index: 0,
                    state: "ready".into(),
                    seed: Some(seed),
                    terrain: Some(terrain),
                    label: None,
                    error: None,
                    summary: None,
                    populations: None,
                    feasible: None,
                    notes: Vec::new(),
                },
            });
        }
        let (to_sim, installs) = mpsc::channel();
        session.to_sim = to_sim;
        session.promote(0).unwrap();
        let worker = session.threads.workers.lock().unwrap().pop().unwrap();
        worker.join().unwrap();
        let info = session.founding();
        (session, info, installs)
    }

    fn tiny_world() -> cubarium_voxel::Config {
        let mut world = cubarium_voxel::Config {
            width: 16,
            height: 12,
            depth: 4,
            voxel_m: 0.25,
            landform: cubarium_voxel::Landform::Staged(cubarium_voxel::Recipe::DEFAULT),
            ..Default::default()
        };
        world.climate.opening_min_s = 1.0;
        world
    }

    /// Contract 6 (FOUNDING-TESTS, 2026-10-09): a lineage-keyed hard reason (capgnawers
    /// asked for, no face dark enough for their glowcaps) reaches the app as data — state
    /// `rejected`, a `terrain_rejection` object with its `check`, plant and lineage —
    /// before any pre-roll, with nothing installed and the terrain not redrawn.
    #[test]
    fn a_dark_habitat_rejection_reaches_the_app_as_keyed_data() {
        let params = SimParams { world: tiny_world(), ..Default::default() };
        let world = open_plane(&params.world);
        let sets = vec![
            "fauna.founders.capgnawer.founding_count=1".to_string(),
            // Open sky everywhere, and no dark capacity: rule 9 founds no glowcap network.
            "flora.mycelium.dark_capacity_per_m2=0".to_string(),
        ];
        let options = SessionOptions { placement_tries: 3, ..Default::default() };
        let (session, info, installs) = found_one(world, params, sets, options);
        assert_eq!(info.state, "rejected", "{info:?}");
        assert!(
            matches!(info.terrain_rejection, Some(TerrainRejection::NoDarkFoodHabitat { .. })),
            "{info:?}"
        );
        assert_eq!((info.attempt, info.phase.as_str()), (0, ""), "no pre-roll or placement");
        let status = serde_json::to_value(&info).unwrap();
        let why = &status["terrain_rejection"];
        assert_eq!(why["check"], "no_dark_food_habitat");
        assert!(!why["plant"].is_null() && !why["lineage"].is_null(), "{why}");
        assert!(matches!(installs.try_recv(), Err(mpsc::TryRecvError::Empty)), "nothing installed");
        assert_eq!(session.candidates().len(), 1, "the picked terrain stays; nothing redrawn");
        assert_eq!(session.status().generation, 0);
    }

    /// Contracts 3 and 6: a picked terrain short of its lake is a poor picture, not a
    /// rejection — the app founds it (`done`, no `terrain_rejection`) and installs it.
    #[test]
    fn a_short_lake_never_rejects_a_picked_terrain_in_the_app() {
        let mut params = SimParams { world: tiny_world(), ..Default::default() };
        let ring_m2 = f64::from(params.world.width) * f64::from(params.world.depth) * params.world.cell_area();
        let cubarium_voxel::Landform::Staged(recipe) = &mut params.world.landform else { unreachable!() };
        recipe.water.min_lake_m2 = 2.0 * ring_m2;
        let world = open_plane(&params.world);
        // The verdict is not under test: the lake is.
        let options = SessionOptions { placement_tries: 1, accept: Some(|_| true), ..Default::default() };
        let (_session, info, installs) = found_one(world, params, Vec::new(), options);
        assert_eq!(info.state, "done", "{info:?}");
        assert_eq!(info.terrain_rejection, None);
        assert!(info.attempt >= 1, "pre-rolled and placed: {info:?}");
        assert!(matches!(installs.try_recv(), Ok(ToSim::Install(_, _))), "the founded world is installed");
    }
}

#[cfg(test)]
mod command_point_tests {
    use super::*;

    fn tiny_loop() -> (Loop, Sender<ToSim>, Receiver<ToSim>, Receiver<ToReader>) {
        let options = SessionOptions {
            feed: false,
            speed: 8.0,
            ..SessionOptions::default()
        };
        let session = Session::new(options.clone());
        let (out, reader) = mpsc::channel();
        let mut host = Loop::new(options, out, session.shared.clone());
        drop(session);
        host.install(Prepared {
            world: World::empty(cubarium_voxel::Config {
                width: 8,
                height: 4,
                depth: 2,
                ..Default::default()
            }),
            flora: Flora::new(Default::default()),
            fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
            label: "command point test".into(),
            exec: SimParams {
                threads: 1,
                ..Default::default()
            },
        }, 0);
        let (tx, rx) = mpsc::channel();
        (host, tx, rx, reader)
    }

    #[test]
    fn installed_home_stays_attached_across_manual_snapshots() {
        let (mut host, _, _, _) = tiny_loop();
        let home = PathBuf::from("/worlds/this world (autosave)");
        let (world, flora, fauna) = host.run.as_ref().unwrap().sim.layers();
        let prepared = Prepared {
            world: world.clone(),
            flora: flora.clone(),
            fauna: fauna.clone(),
            label: "attached home".into(),
            exec: SimParams {
                threads: 1,
                ..Default::default()
            },
        };
        host.install_at(prepared, 0, Some(home.clone()));
        assert_eq!(host.shared.home(), Some(home.clone()));
        let generation = host.shared.status().generation;
        let dir = std::env::temp_dir().join(format!(
            "cubarium-home-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (reply, written) = mpsc::channel();
        host.save(dir.clone(), Some(reply), false);
        written
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        host.writer.take().unwrap().join().unwrap();
        assert_eq!(host.shared.home(), Some(home));
        assert_eq!(host.shared.status().generation, generation);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn behind(host: &mut Loop) {
        // Model the clock after an unsustainable step without sleeping or depending on
        // this machine's throughput. It is still behind after the next clock period.
        host.next = Instant::now() - PERIOD * 4;
    }

    #[test]
    fn catchup_applies_pause_speed_save_and_step_at_the_next_command_point() {
        let (mut host, tx, rx, _reader) = tiny_loop();
        let tick = host.run.as_ref().unwrap().sim.world().tick();
        behind(&mut host);
        tx.send(ToSim::Line(console_line(
            cubarium_observatory::Command::Pause,
        )))
        .unwrap();
        assert!(host.advance(&rx));
        let r = host.run.as_ref().unwrap();
        assert!(r.console.paused, "pause was starved by catch-up");
        assert_eq!(
            r.sim.world().tick(),
            tick,
            "pause stops at the command point"
        );

        behind(&mut host);
        tx.send(ToSim::Line("speed 0.5".into())).unwrap();
        assert!(host.advance(&rx));
        assert_eq!(host.run.as_ref().unwrap().console.speed, 0.5);

        let dir = std::env::temp_dir().join(format!("cubarium-command-point-paused-save-{}", std::process::id()));
        let (reply, saved) = mpsc::channel();
        behind(&mut host);
        tx.send(ToSim::Save(dir.clone(), Some(reply))).unwrap();
        assert!(host.advance(&rx));
        host.writer.take().expect("save follows pause and speed at its command point").join().unwrap();
        assert_eq!(saved.try_recv().unwrap().unwrap().tick, tick);
        std::fs::remove_dir_all(dir).unwrap();

        behind(&mut host);
        tx.send(ToSim::Line(console_line(cubarium_observatory::Command::Resume))).unwrap();
        let command_at = Instant::now();
        assert!(host.advance(&rx));
        assert!(!host.run.as_ref().unwrap().console.paused);
        assert_eq!(host.run.as_ref().unwrap().sim.world().tick(), tick, "resume drops the backlog");
        assert!(host.next > command_at);

        behind(&mut host);
        tx.send(ToSim::Line("speed 2".into())).unwrap();
        let command_at = Instant::now();
        assert!(host.advance(&rx));
        assert_eq!(host.run.as_ref().unwrap().console.speed, 2.0);
        assert_eq!(host.run.as_ref().unwrap().sim.world().tick(), tick, "speed drops the backlog");
        assert!(host.next > command_at);

        behind(&mut host);
        tx.send(ToSim::Line(console_line(
            cubarium_observatory::Command::Step(1),
        )))
        .unwrap();
        assert!(host.advance(&rx));
        assert!(host.run.as_ref().unwrap().console.paused);
        behind(&mut host);
        assert!(host.advance(&rx));
        assert_eq!(host.run.as_ref().unwrap().sim.world().tick(), tick + 1);
    }

    #[test]
    fn catchup_commands_interrupt_a_speed_batch_within_one_tick() {
        for lines in [vec!["p on"], vec!["speed 0.5"], vec!["s 1"], vec!["p on", "p off"]] {
            let (mut host, tx, rx, _reader) = tiny_loop();
            let tick = host.run.as_ref().unwrap().sim.world().tick();
            host.after_tick = Some(Box::new(move |_| {
                for line in &lines {
                    tx.send(ToSim::Line((*line).into())).unwrap();
                }
            }));
            behind(&mut host);
            let command_at = Instant::now();
            assert!(host.advance(&rx));
            assert_eq!(host.run.as_ref().unwrap().sim.world().tick(), tick + 1, "the command interrupts the batch");
            assert!(host.next > command_at, "the clock has no stale backlog");
        }
    }

    #[test]
    fn catchup_save_inside_a_speed_batch_captures_within_one_tick() {
        let (mut host, tx, rx, _reader) = tiny_loop();
        let dir = std::env::temp_dir().join(format!("cubarium-command-point-batch-save-{}", std::process::id()));
        let (reply, saved) = mpsc::channel();
        let tick = host.run.as_ref().unwrap().sim.world().tick();
        let target = dir.clone();
        host.after_tick = Some(Box::new(move |now| {
            if now == tick + 1 {
                tx.send(ToSim::Save(target.clone(), Some(reply.clone()))).unwrap();
            }
        }));
        behind(&mut host);
        assert!(host.advance(&rx));
        host.writer.take().expect("the save reached its command point").join().unwrap();
        assert_eq!(saved.try_recv().unwrap().unwrap().tick, tick + 1);
        assert!(host.run.as_ref().unwrap().sim.world().tick() > tick + 1, "catch-up continues after a save");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn catchup_save_captures_the_next_command_point() {
        let (mut host, tx, rx, _reader) = tiny_loop();
        let dir = std::env::temp_dir().join(format!(
            "cubarium-command-point-save-{}",
            std::process::id()
        ));
        let (reply, saved) = mpsc::channel();
        let tick = host.run.as_ref().unwrap().sim.world().tick();
        behind(&mut host);
        tx.send(ToSim::Save(dir.clone(), Some(reply))).unwrap();
        assert!(host.advance(&rx));
        assert!(host.writer.is_some(), "save was starved by catch-up");
        host.writer.take().unwrap().join().unwrap();
        let meta = saved.try_recv().unwrap().unwrap();
        assert_eq!(meta.tick, tick, "the save precedes the next tick");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod surface_union_tests {
    use super::*;
    use crate::feed_tests::{deposit, flora, world};
    use cubarium_voxel_flora::DepositKind;

    /// Feed messages use exactly the terrain's union, including an empty replacement.
    #[test]
    fn surface_updates_between_takes_union_and_latest_removal_wins() {
        let session = Session::new(SessionOptions::default());
        let w = world();
        let mut f = flora();
        let mut t = Tracker::new(&w, FeedConfig::default());
        let (tx, rx) = mpsc::channel();
        tx.send(ToReader::Reset {
            generation: 1,
            label: "fixture".into(),
            dims: t.dims().0,
            chunk_dims: t.dims().1,
            voxel_m: w.config().voxel_m,
            history: HistoryConfig::default(),
            vitals: VitalsConfig::default(),
            chunks: t.take_dirty(),
            frame: None,
        })
        .unwrap();
        drop(tx);
        ingest_main(rx, &session.shared, 16);
        assert!(session.take_view().full);

        let (tx, rx) = mpsc::channel();
        for x in [3, 20] {
            deposit(&mut f, x, DepositKind::DeadWood, 1.0);
            t.update_surfaces(&w, &f);
            tx.send(ToReader::Feed { chunks: t.take_dirty(), frame: None, events: Vec::new() }).unwrap();
        }
        // Remove the first log after it was queued, before the reader takes anything.
        // The per-cell ground is saved compact (SAVE-FORMAT): edited as its bytes.
        use cubarium_voxel::statecodec::compact;
        let mut state = toml::Value::try_from(&f).unwrap();
        let bytes: Vec<u8> = state["ground"].clone().try_into().unwrap();
        let mut ground: Vec<cubarium_voxel_flora::Ground> = compact::decode(&bytes).unwrap();
        ground[0].dead_wood = 0.0;
        state["ground"] = toml::Value::try_from(compact::encode(&ground)).unwrap();
        f = state.try_into().unwrap();
        t.update_surfaces(&w, &f);
        tx.send(ToReader::Feed { chunks: t.take_dirty(), frame: None, events: Vec::new() }).unwrap();
        drop(tx);
        ingest_main(rx, &session.shared, 16);
        let view = session.take_view();
        assert!(!view.full);
        assert_eq!(view.chunks.len(), 2);
        assert!(view.chunks[0].marks.is_empty(), "empty list clears the earlier mark");
        assert_eq!(view.chunks[1].marks.len(), 1, "the other chunk was retained");
        assert!(session.take_view().chunks.is_empty());
    }
}

#[cfg(test)]
mod watch_session_tests {
    use super::*;
    use crate::watch::{PatchBox, PlantSite, WatchConfig};

    fn deliver(session: &Session, messages: Vec<ToReader>) {
        let (tx, rx) = mpsc::channel();
        for message in messages {
            tx.send(message).unwrap();
        }
        drop(tx);
        ingest_main(rx, &session.shared, 8);
    }

    #[test]
    fn patch_query_publications_notices_store_hooks_and_close() {
        let session = Session::new(SessionOptions {
            feed: false,
            ..Default::default()
        });
        let mut config = WatchConfig::default();
        config.sample_period_s = 1.0;
        config.comparison_s = 4.0;
        config.absent_s = 8.0;
        config.retention_s = 12.0;
        config.habitual_hours = 1;
        config.habitual_min_hours = 1;
        config.max_boxes = 2;
        config.stock_fraction = 0.25;
        session.set_watch_config(config).unwrap();
        let world = World::empty(cubarium_voxel::Config {
            width: 8,
            height: 4,
            depth: 2,
            ..Default::default()
        });
        let flora = Flora::new(Default::default());
        let fauna = Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder());
        let mut observer = Observer::new("patch query test", Cadence::default());
        let mut snap = observer
            .publish(
                &world,
                &flora,
                &fauna,
                Controls {
                    speed: 1.0,
                    paused: true,
                    min_speed: MIN_SPEED,
                    max_speed: MAX_SPEED,
                },
                Instant::now(),
            )
            .snapshot;
        let plants = |stock| {
            vec![
                PlantSite {
                    at: [0.0; 3],
                    species: "vaulttree",
                    pools: [stock, 0.0, 0.0, 0.0, 0.0],
                },
                PlantSite {
                    at: [1.0; 3],
                    species: "vaulttree",
                    pools: [1000.0, 0.0, 0.0, 0.0, 0.0],
                },
            ]
        };
        deliver(
            &session,
            vec![ToReader::Publication(Box::new(snap.clone()), Some(plants(12.0)))],
        );
        let bounds = PatchBox {
            min: [0.0; 3],
            max: [1.0; 3],
        };
        let args = json!({"box": bounds, "label": "east grove"});
        let q = session.query("patch", &args).unwrap();
        assert_eq!(q["stock_now"]["vaulttree"]["organic"], 12.0);
        assert!(q["change_1h"].is_null());
        session.watch_store("food", bounds, "food store").unwrap();
        session.watch_store("food", bounds, "food store").unwrap();
        // The selected patch and the stable store key coexist; repeated queries and
        // repeated registrations do not restart their history or consume more slots.
        session.query("patch", &args).unwrap();
        for t in 1..=5 {
            snap.clock.sim_elapsed_s = t as f64;
            deliver(
                &session,
                vec![ToReader::Publication(Box::new(snap.clone()), Some(plants(1.0)))],
            );
        }
        let q = session.query("patch", &args).unwrap();
        assert_eq!(q["stock_now"]["vaulttree"]["organic"], 1.0);
        assert_eq!(q["change_1h"]["vaulttree"]["organic"], 0.0);
        let notices = session.take_notices();
        assert_eq!(
            notices.len(),
            2,
            "one notice per watched box, with no repeated event"
        );
        assert!(notices.iter().all(|n| n.kind == "colony"));
        assert!(notices.iter().any(|n| n.text.contains("east grove")));
        session.unwatch_store("food").unwrap();
        deliver(&session, vec![ToReader::Closed]);
        assert!(session.query("patch", &args).is_err());
        deliver(
            &session,
            vec![ToReader::Publication(Box::new(snap), Some(plants(6.0)))],
        );
        let q = session.query("patch", &args).unwrap();
        assert_eq!(q["samples"], 1);
        assert!(q["change_1h"].is_null());
        assert_eq!(q["stock_now"]["vaulttree"]["organic"], 6.0);
    }
}

#[cfg(test)]
#[path = "watch_reset_tests.rs"]
mod watch_reset_tests;

#[cfg(test)]
#[path = "counts_close_tests.rs"]
mod counts_close_tests;

#[cfg(test)]
#[path = "wrap_app_tests.rs"]
mod wrap_app_tests;

#[cfg(test)]
#[path = "feed_subscription_tests.rs"]
mod feed_subscription_tests;

#[cfg(test)]
#[path = "tick_tails_tests.rs"]
mod tick_tails_tests;

#[cfg(test)]
#[path = "tick_tails_indep_tests.rs"]
mod tick_tails_indep_tests;

#[cfg(test)]
#[path = "review_sim_fix_tests.rs"]
mod review_sim_fix_tests;

#[cfg(test)]
#[path = "review_sim_fix_indep_tests.rs"]
mod review_sim_fix_indep_tests;

#[cfg(test)]
#[path = "load_maps_indep_tests.rs"]
mod load_maps_indep_tests;

#[cfg(test)]
#[path = "load_hold_tests.rs"]
mod load_hold_tests;

#[cfg(test)]
#[path = "load_hold_indep_tests.rs"]
mod load_hold_indep_tests;
