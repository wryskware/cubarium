//! Per-visible-copy LOD and admission. A worker owns each immutable bake input.
//! The render thread only tries channels; it never waits for a bake or a slot.
//!
//! VINE-PICK: **the pick keeps its choice from frame to frame and changes only what changed.**
//! Every copy of a vine brick in view (a brick in one lap of the world) keeps its level state
//! and its admission (the meshes it draws, what it holds of the frame's caps) in a table. A
//! frame checks the visibility and level of new bricks, those whose turn has come as the camera
//! moved ([`super::watch`]: a copy waits until the camera has moved far enough that its place
//! in view or its level could differ; laps and clusters of bricks wait the same way, so whole
//! groups enter and leave view together), and those still in progress (fading, waiting for a
//! bake or an upload, or set back). An edit to an existing brick updates its admission
//! without resetting that watch. When a cap binds, the copies asking for detail compete
//! in current camera order. Stable choices still fitting their turn keep their admission.
//! Only changes go to the core ([`CopyChange`]). A new projection, picture size, level aim,
//! cutaway, haze, cap or world tests everything and admits all detail copies afresh.
use super::{
    Cell,
    live::{CLUSTER_BRICKS, OwnerRun, SIDE, Source, StampCache},
    watch::{self, Pose, Schedule},
};
use cubarium_gpu::{
    fine::{LodLook, LodState, ideal_level},
    wgpu_backend::{
        mesh_core::laps_2d,
        render_core::{
            CoreView,
            fine::VoxelProjection,
            vine::{CopyChange, CopyDraw, Faces, Ranges, Sides, side_bounds, side_quads},
        },
    },
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::{
    Arc, Mutex, Condvar, Weak,
    mpsc::{Receiver, channel},
};

#[cfg(test)]
use cubarium_gpu::wgpu_backend::render_core::fine::px_per_voxel;

type Key = (Cell, u64, u8);
/// A bake asked for, and the presenter's generation that asked ([`Presenter::forget_device`]).
type Job = (Key, Arc<Source>, u64);
type Answer = (Key, Faces, Vec<OwnerRun>, u64);
const WORLD: u8 = 3;
const JOBS_PER_WORKER: usize = 24;
const UPLOAD_BYTES: usize = 512 * 1024;
const UPLOAD_WRITES: u32 = 64;
/// VINE-CHURN: the most the meshes no copy keeps may hold on the CPU ([`Presenter::spare`]).
/// 256 MB (it was 64): on the RTX 3070 machine's forest orbit the 64 MB store threw away 4 meshes
/// a picture that were asked for again at the same revision (3.4 bakes a picture, a quarter of
/// the bakers' time); with room the store settles near 100 MB there and no mesh is baked twice.
const SPARE_BYTES: usize = if cfg!(test) { 4096 } else { 256 * 1024 * 1024 };
type Lap = (i32, i32);
type CopyId = (Cell, Lap);

#[derive(Clone, Copy, Default, Debug, serde::Serialize)]
pub struct Counts {
    pub copies_by_level: [u32; 4],
    pub submitted_quads: u64,
    pub resident_bytes: u64,
    pub demoted: u32,
    pub waiting: u32,
    pub workers: usize,
    pub upload_writes: u32,
    pub upload_bytes: usize,
    pub table_bytes: usize,
    pub peak_total_bytes: usize,
    pub peak_total_writes: u32,
    pub peak_upload_writes: u32,
    pub peak_upload_bytes: usize,
    pub fading: u32,
    /// First fully ready frame since detail was enabled; zero while still cold.
    pub first_ready_frame: u64,
    /// PRESENTER-LEAN: vine bricks whose visibility and level this frame tested (0 when the
    /// frame kept the last frame's copies, [`Presenter::keep`]). VINE-PICK: only those whose
    /// turn had come, newly watched bricks, or those still in progress.
    pub scanned: u32,
    /// PIC-VINES: this frame's vine work on the presenter, ms: choosing the copies (the scan
    /// and admission, uploads included) and setting them on the core (draws, rows, table).
    pub select_ms: f32,
    pub set_ms: f32,
    /// PIC-VINES: of the choice, the scan (bricks tested and levels moved, before sorting), ms.
    pub scan_ms: f32,
    /// All visible copies, and the subset asking for detail (including cut copies).
    pub active: u32,
    pub detail: u32,
    /// Detail candidates checked against the caps in priority order, including reused picks.
    pub budgeted: u32,
    /// VINE-PICK: copies admitted this frame, and why the frame tested and admitted
    /// everything (0: incremental, including a binding budget; 1: first frame, a forgotten device or
    /// no usable camera frame; 2: another size, level aim, cutaway, haze or caps; 3: another
    /// projection; 4: the world version's changes unknown).
    pub admitted: u32,
    pub full: u32,
    /// Bakes accepted this frame (current device generation and brick revision).
    pub baked: u32,
    /// Those with an earlier revision's mesh still available for this brick and level.
    /// First bakes, retries of the same key and bakes after eviction lack that baseline.
    pub compared_bakes: u32,
    /// Of the compared bakes, those with identical packed quads in the same order.
    pub same_bakes: u32,
    /// Of the identical meshes, those whose owner runs also match for survivor filtering.
    pub same_bakes_with_owners: u32,
    /// VINE-CHURN: of the bakes, those of a brick and level baked before at the same revision
    /// (its mesh let go and asked for again), and at an older one (the brick changed).
    pub rebakes: u32,
    pub revised_bakes: u32,
    /// VINE-CHURN: meshes taken back from the spares instead of baked again this frame, and
    /// the spares held after it (meshes, bytes).
    pub reused: u32,
    pub spare_meshes: u32,
    pub spare_bytes: usize,
}

/// VINE-ASIDE: **the room a pick leaves round its camera**: every copy that any camera within
/// `travel` voxels of the pick's eye, turned by at most `turn` radians, could see is chosen
/// (with the sides such an eye could see), so a picture drawn with a camera that moved that
/// much since the pick shows no copy missing. Zero (the default): exactly the pick's camera,
/// today's pick. The bound is the watch's ([`super::watch`]): such a move shifts a point at
/// distance `r` in the camera's frame by at most `travel + turn r`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Guard {
    pub travel: f32,
    pub turn: f32,
}

impl Guard {
    pub fn is_zero(&self) -> bool {
        self.travel <= 0.0 && self.turn <= 0.0
    }

    /// How far a point at distance `reach` from the eye may move in the camera's frame.
    fn room(&self, reach: f64) -> f64 {
        f64::from(self.travel) + f64::from(self.turn) * reach
    }
}

/// VINE-ASIDE: **whether a picture drawn with `view` may show a pick made for `planned` with
/// `guard`**: the same projection, slice and haze, and a move between them (travel, and the
/// turn of the camera's frame) within the guard. A zero guard asks for the same camera.
pub fn guard_holds(planned: &CoreView, view: &CoreView, size: (u32, u32), guard: Guard) -> bool {
    if planned == view {
        return true;
    }
    if planned.slice != view.slice || planned.haze_full != view.haze_full || guard.is_zero() {
        return false;
    }
    let (Some(a), Some(b)) = (Pose::of(planned, size), Pose::of(view, size)) else { return false };
    if !b.same_projection(&a) {
        return false;
    }
    let (travel, turn) = b.step(&a);
    travel <= f64::from(guard.travel) && turn <= f64::from(guard.turn)
}

/// VINE-ASIDE: whether two sources are of one world (a new version of it keeps it; a load,
/// a new world or a new map does not).
pub fn same_world(a: &Source, b: &Source) -> bool {
    Arc::ptr_eq(&a.world_id, &b.world_id)
}

/// VINE-ASIDE: how far the camera moved from `from` to `to` (travel voxels, turn radians), when
/// both have a usable frame and the same projection.
pub fn view_step(from: &CoreView, to: &CoreView, size: (u32, u32)) -> Option<(f64, f64)> {
    let (a, b) = (Pose::of(from, size)?, Pose::of(to, size)?);
    b.same_projection(&a).then(|| b.step(&a))
}

impl Counts {
    /// PRESENTER-LEAN, VINE-ASIDE: a picture that chose nothing: this picture's counts none,
    /// the totals held kept.
    pub fn idle(&mut self) {
        self.scanned = 0;
        (self.baked, self.compared_bakes, self.same_bakes, self.same_bakes_with_owners) = (0, 0, 0, 0);
        (self.rebakes, self.revised_bakes, self.reused) = (0, 0, 0);
        self.admitted = 0;
        self.budgeted = 0;
        self.full = 0;
        self.upload_writes = 0;
        self.upload_bytes = 0;
        self.table_bytes = 0;
        (self.select_ms, self.set_ms, self.scan_ms) = (0., 0., 0.);
    }
}

/// VINE-PICK: what a frame's pick hands the core: the copies that changed, and the packed
/// meshes no copy wants any more ([`cubarium_gpu::wgpu_backend::render_core::RenderCore::change_vine_draws`]).
#[derive(Default)]
pub struct Picked {
    pub changes: Vec<CopyChange>,
    pub released: Vec<Faces>,
}

#[derive(Default)]
struct Queue {
    pending: std::collections::VecDeque<Job>,
    active: FxHashSet<Key>,
    stopped: bool,
}
struct Worker {
    work: Arc<(Mutex<Queue>, Condvar)>,
    done: Receiver<Answer>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, bell) = &*self.work;
        lock.lock().unwrap().stopped = true;
        bell.notify_all();
    }
}
impl Worker {
    fn new(threads: usize) -> std::io::Result<Self> {
        let (report, done) = channel();
        let worker = Self { work: Arc::default(), done };
        let cache = Arc::new(StampCache::default());
        for i in 0..threads {
            let cache = cache.clone();
            let work = worker.work.clone();
            let report = report.clone();
            std::thread::Builder::new().name(format!("vine bake {i}")).spawn(move || {
                // APP-PACE: the bakers are made by the presenter; off its reserved CPUs.
                cubarium_session::place_off_presenter();
                let (lock, bell) = &*work;
                loop {
                    let (key, source, generation) = {
                        let queue = lock.lock().unwrap();
                        let mut queue = bell.wait_while(queue, |q| !q.stopped && q.pending.is_empty()).unwrap();
                        if queue.stopped { break; }
                        let job = queue.pending.pop_front().unwrap();
                        queue.active.insert(job.0);
                        job
                    };
                    let (faces, runs) = source.bake_with_owners(key.0, key.2 as usize, Some(&cache));
                    if report.send((key, Arc::new(faces), runs, generation)).is_err() { break; }
                }
            })?;
        }
        Ok(worker)
    }

    fn prioritize(&self, source: &Arc<Source>, requests: &[Key], received: &mut Vec<Key>, generation: u64) {
        let (lock, bell) = &*self.work;
        let Ok(mut queue) = lock.try_lock() else { return };
        for k in received.drain(..) { queue.active.remove(&k); }
        queue.pending.clear();
        for k in requests {
            if !queue.active.contains(k) { queue.pending.push_back((*k, source.clone(), generation)); }
        }
        drop(queue);
        bell.notify_all();
    }
}

/// VINE-PICK: a box the pick watches: a lap of the world, a cluster of bricks in a lap, or a
/// vine brick in a lap (a copy).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Unit {
    Lap(Lap),
    Cluster(Cell, Lap),
    Brick(Cell, Lap),
}

/// A watched box: whether it was in view when last tested, the boxes in it watched while it
/// is (none for a brick), and for a brick what its admission was last given.
struct Node {
    unit: Unit,
    parent: u32,
    /// Bumped whenever the box is scheduled again or let go: a scheduled turn carrying an
    /// older ticket is stale.
    ticket: u32,
    visible: bool,
    children: Vec<u32>,
    /// The frame that last tested it, and the frame that queued it for admission.
    tested: u64,
    queued: u64,
    pixels: f32,
    distance2: f32,
    a: u8,
    b: Option<(u8, f32)>,
}

const NO_PARENT: u32 = u32::MAX;

/// What a copy draws: its place and lap, its meshes, the faces it keeps, its fade weight.
#[derive(Clone)]
struct Drawn {
    origin: Cell,
    lap: Lap,
    layers: [Option<Faces>; 2],
    ranges: Option<Ranges>,
    weight_b: f32,
    /// VINE-PREP: the sides it draws ([`Sides::of_brick`]).
    sides: u8,
}

impl Drawn {
    fn same(&self, o: &Drawn) -> bool {
        let arc = |a: &Option<Faces>, b: &Option<Faces>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.origin == o.origin
            && self.lap == o.lap
            && arc(&self.layers[0], &o.layers[0])
            && arc(&self.layers[1], &o.layers[1])
            && match (&self.ranges, &o.ranges) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && self.weight_b == o.weight_b
            && self.sides == o.sides
    }
    fn copy(&self) -> CopyDraw {
        CopyDraw { origin: self.origin, lap: self.lap, layers: self.layers.clone(), ranges: self.ranges.clone(), weight_b: self.weight_b, sides: self.sides }
    }
}

/// VINE-PICK: one copy's admission and what it holds of the table's totals: the keys it
/// looked at (their costs kept), those whose meshes it keeps, those whose bytes it is charged
/// for, its quads, levels and state.
#[derive(Default)]
struct Outcome {
    drawn: Option<Drawn>,
    /// The mesh it falls back to next time while another is unfinished.
    last: Option<Key>,
    quads: u64,
    seen: Vec<Key>,
    retained: Vec<Key>,
    charged: Vec<Key>,
    levels: [u32; 4],
    waiting: bool,
    fading: bool,
    demoted: u32,
    /// Its level state set back to the mesh it shows (the next update may start a fade).
    reset: bool,
}

#[derive(Clone, Copy, Default)]
struct Totals {
    quads: u64,
    bytes: u64,
    levels: [u32; 4],
    waiting: u32,
    fading: u32,
    demoted: u32,
}

impl Totals {
    fn add(&mut self, o: &Outcome, sign: i64) {
        let f = |v: &mut u32, d: u32| *v = (i64::from(*v) + sign * i64::from(d)) as u32;
        for (l, d) in self.levels.iter_mut().zip(o.levels) {
            f(l, d);
        }
        f(&mut self.waiting, u32::from(o.waiting));
        f(&mut self.fading, u32::from(o.fading));
        f(&mut self.demoted, o.demoted);
    }
}

/// A frame's admission: the running totals against the caps, and the bakes asked for.
struct Pass {
    quads: u64,
    bytes: u64,
    qcap: u64,
    bcap: u64,
    window: usize,
    requests: Vec<Key>,
    requested: FxHashSet<Key>,
    reset: bool,
    demoted: bool,
    /// During ordered admission, quads held for later coarse levels and for earlier
    /// choices still loading ([`Presenter::admit_all`]). Never charged to the draw.
    reserve: u64,
    /// VINE-PREP: which sides of a brick can face this picture's eye.
    sides: Sides,
}

impl Pass {
    fn fits_quads(&self, quads: u64) -> bool {
        self.qcap != 0 && self.bcap != 0
            && self.quads + quads + self.reserve <= self.qcap
    }
}

/// VINE-PICK: what the watch's margins hold for; any change tests everything again.
#[derive(Clone, Copy, PartialEq)]
struct Aim {
    size: (u32, u32),
    look: LodLook,
    top: i32,
    haze_full: f32,
    limits: (u32, u32),
    /// VINE-ASIDE: the margins below hold for the guard they were taken with.
    guard: Guard,
}

/// A frame's inputs, for testing boxes.
struct Ctx<'a> {
    source: &'a Arc<Source>,
    view: &'a CoreView,
    projection: VoxelProjection<'a>,
    pose: Option<Pose>,
    size: (u32, u32),
    look: LodLook,
    now: f64,
    top: i32,
    dims: [f32; 3],
    guard: Guard,
}

/// CPU work up to the first admission. Finish this on the same presenter, or forget
/// the presenter and core together: the watch has advanced but no draws have changed yet.
pub(crate) struct Scanned<'a> {
    ctx: Ctx<'a>,
    previous: Counts,
    pass: Pass,
    out: Picked,
    full: bool,
    binding: bool,
    visible: Vec<Visible>,
}

impl Ctx<'_> {
    fn lap_offset(&self, (lx, lz): Lap) -> [i32; 3] {
        let c = &self.source.config;
        [lx * c.width as i32, 0, lz * c.depth as i32]
    }
}

#[derive(Default)]
pub struct Presenter {
    worker: Option<Worker>,
    world_id: Option<Arc<()>>,
    threads: usize,
    owners: FxHashMap<Key, Vec<OwnerRun>>,
    survivors: FxHashMap<Key, (u64, Option<Ranges>)>,
    received: Vec<Key>,
    /// Keep counts after evicting a level, so a demoted copy never requests it again
    /// merely to rediscover that it cannot fit.
    costs: FxHashMap<Key, usize>,
    /// VINE-PREP: where each side's quads start in a key's mesh (meshes grouped by side).
    bounds: FxHashMap<Key, [u32; 7]>,
    ready: FxHashMap<Key, Faces>,
    /// VINE-PREP: each brick-level's newest bake (its key).
    latest: FxHashMap<(Cell, u8), Key>,
    /// Packed GPU allocations (some of the mesh sent), and those sent whole.
    allocated: FxHashSet<Key>,
    resident: FxHashSet<Key>,
    book: FxHashMap<CopyId, LodState>,
    /// VINE-VRAM: bumped when what was uploaded is gone ([`Self::forget_device`]); bakes
    /// asked before it are discarded when they arrive.
    generation: u64,
    /// VINE-VRAM: forgotten since the last frame: the visible bricks are owed a request, so
    /// the presenter keeps drawing until they are asked for again ([`Self::pending`]).
    forgotten: bool,
    /// PRESENTER-LEAN: what the last chosen frame was chosen for, when it left nothing in
    /// progress ([`Self::keep`]).
    settled: Option<Settled>,
    /// VINE-PICK: each copy's admission, and the keys' holders: copies that looked at a key,
    /// keep its mesh, or are charged its bytes (charged once, the amount charged).
    outcomes: FxHashMap<CopyId, Outcome>,
    seen_by: FxHashMap<Key, u32>,
    kept_by: FxHashMap<Key, u32>,
    charged: FxHashMap<Key, (u32, u64)>,
    totals: Totals,
    /// Keys whose holders may have gone this frame (or that arrived): let go at its end
    /// when no copy holds them.
    loose: Vec<Key>,
    /// VINE-PICK: the watched boxes, a free list, and each box's node.
    nodes: Vec<Node>,
    free: Vec<u32>,
    units: FxHashMap<Unit, u32>,
    laps: Vec<u32>,
    lap_range: Option<(std::ops::Range<i32>, std::ops::Range<i32>)>,
    schedule: Schedule,
    pose: Option<Pose>,
    /// The pose and aim of the last frame that tested everything.
    reference: Option<(Pose, Aim)>,
    /// Copies fading (tested every frame until the fade ends), and copies owed another
    /// admission (waiting or set back).
    fading: FxHashSet<CopyId>,
    owed: FxHashSet<CopyId>,
    /// Visible brick nodes asking for at least one fine layer, including copies a cap cut.
    /// Plain marks stay in the level book and watch, but never need a mesh or a budget.
    detail: FxHashSet<u32>,
    /// VINE-PREP: the sides the last frame's eye could see ([`Sides`]); another eye tests
    /// the drawn copies' sides again.
    sides_seen: Option<Sides>,
    /// This frame's copies to admit (nodes queued this frame) and copies gone from view.
    dirty: Vec<u32>,
    gone: Vec<CopyId>,
    moving: bool,
    /// The source the last frame read, and its revision.
    source_seen: Weak<Source>,
    revision_seen: Option<u64>,
    stamp: u64,
    /// VINE-CHURN: **the meshes no copy keeps, kept on the CPU while their brick is unchanged**,
    /// so a copy coming back to a level takes its mesh again instead of baking it: one per
    /// brick and level, of the brick's current revision, the least recently let go dropped
    /// first past [`SPARE_BYTES`]. A spare's cost and side bounds stay known while it is held.
    spare: FxHashMap<(Cell, u8), Spare>,
    spare_order: std::collections::BTreeMap<u64, (Cell, u8)>,
    spare_bytes: usize,
    spare_seq: u64,
    /// VINE-CHURN: the revision each brick and level was last baked at ([`Counts::rebakes`]).
    baked_revs: FxHashMap<(Cell, u8), u64>,
    pub counts: Counts,
    pub frames: u64,
    /// VINE-ASIDE: the room the picks leave round their camera ([`Self::set_guard`]).
    guard: Guard,
}

/// VINE-CHURN: a baked mesh no copy keeps ([`Presenter::spare`]): its revision, mesh and owner
/// runs, its place in the order it was let go, and what it holds in bytes.
struct Spare {
    rev: u64,
    faces: Faces,
    owners: Vec<OwnerRun>,
    seq: u64,
    bytes: usize,
}

/// PRESENTER-LEAN: the inputs of a frame that left nothing in progress: no bake waited for,
/// no level fading and none set back, nothing forgotten. Asked again with the same inputs,
/// [`Presenter::frame`] would choose the same copies and leave the same state (a fixed point:
/// a settled level state does not move for the same ideal, and every mesh drawn is uploaded
/// whole), so those copies are kept instead ([`Presenter::keep`]).
struct Settled {
    source: Arc<Source>,
    view: CoreView,
    size: (u32, u32),
    look: LodLook,
    limits: (u32, u32),
    guard: Guard,
}

pub(super) fn surviving_ranges(source: &Source, runs: &[OwnerRun]) -> Option<Ranges> {
    let mut ranges = Vec::<std::ops::Range<u32>>::new();
    let mut start = 0;
    let mut missing = false;
    for run in runs {
        if source.survives(run) {
            if let Some(last) = ranges.last_mut().filter(|r| r.end == start) {
                last.end = run.end;
            } else {
                ranges.push(start..run.end);
            }
        } else {
            missing = true;
        }
        start = run.end;
    }
    missing.then(|| Arc::new(ranges))
}

struct Visible {
    brick: Cell,
    rev: u64,
    lap: Lap,
    origin: Cell,
    pixels: f32,
    distance2: f32,
    a: u8,
    b: Option<(u8, f32)>,
    dirty: bool,
    /// This lap's facing sides and, for an ordered pass, its coarsest fine quads.
    sides: u8,
    floor: Option<u32>,
}

/// VINE-PREP: `CUBARIUM_VINE_ALL_SIDES=1` draws and counts every side of every copy, as before
/// the sides were chosen (a check that leaving out the sides facing away changes no picture).
fn every_side() -> bool {
    static ALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALL.get_or_init(|| std::env::var_os("CUBARIUM_VINE_ALL_SIDES").is_some_and(|v| v == "1"))
}

/// VINE-ASIDE: a box's test widened by `guard`: seen when some camera within the guard could
/// see it. A box out of view whose margin (at least the move that brings it into view) is
/// within the guard's room at its reach counts as seen, and stays so until it may have moved
/// out of that room (its margin: the room left); one beyond it waits until the room could
/// reach it. A box in view keeps its own margin (leaving the view is sooner than leaving the
/// room, and testing early is always safe).
fn guarded(judged: watch::Judged, guard: Guard) -> watch::Judged {
    if judged.visible || !judged.margin.is_finite() {
        return judged;
    }
    let room = guard.room(judged.reach);
    if judged.margin <= room {
        watch::Judged { visible: true, margin: room - judged.margin, reach: judged.reach }
    } else {
        watch::Judged { visible: false, margin: judged.margin - room, reach: judged.reach }
    }
}

fn by_priority(visible: &mut [Visible]) {
    visible.sort_unstable_by(|a, b| b.pixels.total_cmp(&a.pixels).then_with(|| a.distance2.total_cmp(&b.distance2)).then(a.origin.cmp(&b.origin)));
}

impl Presenter {
    pub fn with_workers(limit: u32) -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, usize::from);
        Self { threads: (limit as usize).clamp(1, 8).min((cpus / 2).max(1)), ..Default::default() }
    }

    pub fn pending(&self) -> bool {
        self.forgotten || self.counts.waiting > 0 || self.counts.fading > 0
    }

    /// VINE-ASIDE: the room the following picks leave round their camera ([`Guard`]). Another
    /// guard than the last pick's tests everything again, as another level aim does.
    pub fn set_guard(&mut self, guard: Guard) {
        self.guard = guard;
    }

    pub fn guard(&self) -> Guard {
        self.guard
    }

    /// PRESENTER-LEAN: the last pick left nothing in progress: asked again for the same
    /// inputs it is kept ([`Self::keep`]).
    pub fn settled(&self) -> bool {
        self.settled.is_some()
    }

    /// PRESENTER-LEAN: **whether this frame keeps the copies the last one chose**, with no scan
    /// of the visible bricks: true when the last frame was settled ([`Settled`]) and this one
    /// asks for the same source (the world version's vines), view, size, level look and caps.
    /// The caller then leaves the core's vine draws as they are; on false it calls
    /// [`Self::frame`]. A kept frame uploads nothing and counts no scanned bricks.
    pub fn keep(&mut self, source: Option<&Arc<Source>>, view: &CoreView, size: (u32, u32), look: LodLook, limits: Option<(u32, u32)>) -> bool {
        let same = match (&self.settled, source, limits) {
            (Some(s), Some(source), Some(limits)) => {
                Arc::ptr_eq(&s.source, source) && s.view == *view && s.size == size && s.look == look && s.limits == limits
                    && s.guard == self.guard
            }
            _ => false,
        };
        if same {
            self.frames += 1;
            self.counts.idle();
        }
        same
    }

    /// VINE-VRAM: **the device's vine meshes are gone** (the render core dropped or made anew,
    /// or the vines forgotten after a fault in their allocations): everything this presenter
    /// knew of them is forgotten, as for a fresh build (what is allocated, held or charged,
    /// the baked meshes, the levels and the counts), so no stale mesh is drawn, charged or
    /// awaited. The plain marks show until the visible bricks are baked and uploaded again,
    /// asked for by the next frame. The bake workers keep running; a bake asked before this
    /// is discarded when it arrives.
    pub fn forget_device(&mut self) {
        let worker = self.worker.take();
        // The keys of bakes already answered still leave the workers' in-flight set.
        let received = std::mem::take(&mut self.received);
        *self = Self {
            threads: self.threads,
            worker,
            received,
            generation: self.generation + 1,
            forgotten: true,
            settled: None,
            frames: self.frames,
            guard: self.guard,
            ..Default::default()
        };
    }

    /// Every copy drawn taken away and every mesh uploaded let go (the presenter is about to
    /// start afresh).
    fn drop_all(&mut self, out: &mut Picked) {
        for o in self.outcomes.values() {
            if let Some(d) = &o.drawn {
                out.changes.push(CopyChange::Gone(d.origin));
            }
        }
        for k in &self.allocated {
            if let Some(f) = self.ready.get(k) {
                out.released.push(f.clone());
            }
        }
    }

    pub fn frame(
        &mut self,
        source: Option<&Arc<Source>>,
        view: &CoreView,
        size: (u32, u32),
        look: LodLook,
        now: f64,
        limits: Option<(u32, u32)>,
        upload: impl FnMut(&Faces, usize) -> (bool, usize),
    ) -> Picked {
        let (Some(source), Some(limits)) = (source, limits) else {
            let mut out = Picked::default();
            if self.world_id.is_some() {
                self.drop_all(&mut out);
                *self = Self { threads: self.threads, guard: self.guard, ..Default::default() };
            }
            // CORE-DROP: no vines drawn fine (none in the world, or the fine vine off): a
            // forgotten device owes no request, so the presenter may go quiet.
            self.forgotten = false;
            return out;
        };
        let scanned = self.scan(source, view, size, look, now, limits);
        self.finish(scanned, upload)
    }

    pub(crate) fn scan<'a>(
        &mut self,
        source: &'a Arc<Source>,
        view: &'a CoreView,
        size: (u32, u32),
        look: LodLook,
        now: f64,
        (qcap, bcap): (u32, u32),
    ) -> Scanned<'a> {
        let mut out = Picked::default();
        if self.world_id.as_ref().is_some_and(|id| !Arc::ptr_eq(id, &source.world_id)) {
            self.drop_all(&mut out);
            *self = Self { threads: self.threads, guard: self.guard, ..Default::default() };
        }
        self.world_id = Some(source.world_id.clone());
        self.forgotten = false;
        self.settled = None;
        self.moving = false;
        self.stamp += 1;
        let previous = self.counts;
        self.counts = Counts::default();
        self.frames += 1;
        self.counts.workers = self.threads.max(1);
        if let Some(w) = &self.worker {
            for (k, faces, runs, generation) in w.done.try_iter() {
                self.received.push(k);
                if generation == self.generation && source.bricks.get(&k.0) == Some(&k.1) {
                    self.counts.baked += 1;
                    match self.baked_revs.insert((k.0, k.2), k.1) {
                        Some(r) if r == k.1 => self.counts.rebakes += 1,
                        Some(r) if r < k.1 => self.counts.revised_bakes += 1,
                        _ => {}
                    }
                    if let Some(prev) = self.latest.insert((k.0, k.2), k).filter(|p| p.1 < k.1)
                        && let Some(old) = self.ready.get(&prev)
                    {
                        self.counts.compared_bakes += 1;
                        if **old == *faces {
                            self.counts.same_bakes += 1;
                            if self.owners.get(&prev).is_some_and(|old| {
                                old.len() == runs.len() && old.iter().zip(&runs).all(|(a, b)|
                                    (a.end, a.face, a.owner) == (b.end, b.face, b.owner))
                            }) {
                                self.counts.same_bakes_with_owners += 1;
                            }
                        }
                    }
                    // VINE-CHURN: the newer mesh replaces an older spare of its level.
                    // (Fields, not `drop_spare`: the worker is borrowed.)
                    if self.spare.get(&(k.0, k.2)).is_some_and(|s| s.rev <= k.1)
                        && let Some(s) = self.spare.remove(&(k.0, k.2))
                    {
                        self.spare_order.remove(&s.seq);
                        self.spare_bytes -= s.bytes;
                    }
                    self.owners.insert(k, runs);
                    self.costs.insert(k, faces.len());
                    if let Some(b) = side_bounds(&faces) { self.bounds.insert(k, b); }
                    self.ready.insert(k, faces);
                    self.loose.push(k);
                }
            }
        }
        let c = &source.config;
        let aim = Aim { size, look, top: view.visible_top(c.height), haze_full: view.haze_full, limits: (qcap, bcap), guard: self.guard };
        let pose = Pose::of(view, size);
        let changed = self.source_changes(source);
        self.drop_stale_spares(source, changed.as_deref());
        // Why everything is tested again (0: it is not; [`Counts::full`]).
        let (step, why) = match (&pose, &self.reference, &self.pose) {
            (Some(p), Some((r, a)), Some(prev)) if *a == aim && p.same_projection(r) => (Some(p.step(prev)), 0),
            (Some(_), Some((_, a)), Some(_)) if *a != aim => (None, 2),
            (Some(_), Some(_), Some(_)) => (None, 3),
            _ => (None, 1),
        };
        let why = if why == 0 && changed.is_none() { 4 } else { why };
        let full = why != 0;
        self.pose = pose;
        let ctx = Ctx {
            source,
            view,
            projection: VoxelProjection::new(view, size),
            pose,
            size,
            look,
            now,
            top: aim.top,
            dims: [c.width, c.height, c.depth].map(|v| v as f32),
            guard: self.guard,
        };
        let window = self.threads.max(1) * JOBS_PER_WORKER;
        let pass = Pass {
            quads: 0,
            bytes: 0,
            qcap: u64::from(qcap),
            bcap: u64::from(bcap),
            window,
            requests: Vec::with_capacity(window),
            requested: FxHashSet::default(),
            reset: false,
            demoted: false,
            reserve: 0,
            // VINE-ASIDE: with a guard, the sides any eye within it could see.
            sides: if every_side() { Sides::every() } else if self.guard.is_zero() { Sides::of(view) } else {
                Sides::of(view).padded(self.guard.travel, self.guard.turn)
            },
        };
        let scan_at = std::time::Instant::now();
        self.dirty.clear();
        self.gone.clear();
        if full {
            self.counts.full = why;
            self.schedule.clear();
            self.reference = pose.map(|p| (p, aim));
            self.watch_laps(&ctx, true);
            let laps = self.laps.clone();
            for id in laps {
                self.test(id, &ctx, true);
            }
        } else {
            let (travel, turn) = step.unwrap();
            self.schedule.advance(travel, turn);
            self.watch_laps(&ctx, false);
            let mut due = Vec::new();
            self.schedule.due(&mut due);
            let nodes = &self.nodes;
            due.retain(|&(id, ticket)| nodes.get(id as usize).is_some_and(|n| n.ticket == ticket));
            due.sort_unstable_by_key(|&(id, _)| match nodes[id as usize].unit {
                Unit::Lap(_) => 0,
                Unit::Cluster(..) => 1,
                Unit::Brick(..) => 2,
            });
            for (id, ticket) in due {
                if self.nodes[id as usize].ticket == ticket && self.nodes[id as usize].tested != self.stamp {
                    self.test(id, &ctx, false);
                }
            }
            self.apply_changes(&ctx, changed.unwrap_or_default());
            let again: Vec<CopyId> = self.fading.iter().chain(&self.owed).copied().collect();
            for (brick, lap) in again {
                if let Some(&id) = self.units.get(&Unit::Brick(brick, lap)) {
                    self.touch(id, &ctx, true);
                }
            }
            // VINE-PREP: another eye: the drawn copies whose sides facing it changed are
            // admitted again (their quads change with them).
            if self.sides_seen != Some(pass.sides) {
                let resided: Vec<CopyId> = self.outcomes.iter()
                    .filter(|(_, o)| o.drawn.as_ref().is_some_and(|d| pass.sides.of_brick(d.origin) != d.sides))
                    .map(|(id, _)| *id)
                    .collect();
                for (brick, lap) in resided {
                    if let Some(&id) = self.units.get(&Unit::Brick(brick, lap)) {
                        self.touch(id, &ctx, true);
                    }
                }
            }
        }
        self.sides_seen = Some(pass.sides);
        self.counts.scan_ms = scan_at.elapsed().as_secs_f32() * 1e3;
        // A move can swap priorities even when no level changed. A still picture with
        // nothing in progress can keep its picks even under a binding cap.
        let binding = self.totals.demoted > 0 && (step.is_some_and(|s| s != (0., 0.))
            || !self.dirty.is_empty() || !self.gone.is_empty());
        let visible = self.ranked(&ctx, pass.sides, full || binding);
        Scanned { ctx, previous, pass, out, full, binding, visible }
    }

    fn ranked(&self, ctx: &Ctx, sides: Sides, all: bool) -> Vec<Visible> {
        let mut visible: Vec<_> = if all {
            self.detail.iter().filter_map(|&id| self.visible_of(ctx, &self.nodes[id as usize])).collect()
        } else {
            self.dirty.iter().filter_map(|&id| {
                let n = &self.nodes[id as usize];
                if n.queued != self.stamp || !n.visible { return None; }
                self.visible_of(ctx, n)
            }).collect()
        };
        by_priority(&mut visible);
        self.price_copies(&mut visible, sides, all);
        visible
    }

    pub(crate) fn finish(
        &mut self,
        scanned: Scanned<'_>,
        mut upload: impl FnMut(&Faces, usize) -> (bool, usize),
    ) -> Picked {
        let Scanned { ctx, previous, mut pass, mut out, full, binding, visible } = scanned;
        let source = ctx.source;
        if full || binding {
            self.admit_all(source, visible, !full, &mut pass, &mut upload, &mut out);
        } else {
            self.admit_some(source, visible, &mut pass, &mut upload, &mut out);
            if pass.demoted {
                let visible = self.ranked(&ctx, pass.sides, true);
                self.admit_all(source, visible, true, &mut pass, &mut upload, &mut out);
            }
        }
        if self.worker.is_none() && !pass.requests.is_empty() {
            self.worker = Worker::new(self.threads.max(1)).ok();
        }
        if let Some(worker) = &self.worker {
            worker.prioritize(source, &pass.requests, &mut self.received, self.generation);
        }
        self.let_go(&mut out);
        let live = self.nodes.len() - self.free.len();
        let nodes = &self.nodes;
        self.schedule.tidy(live, |id, ticket| nodes.get(id as usize).is_some_and(|n| n.ticket == ticket));
        self.count_totals();
        self.counts.spare_meshes = self.spare.len() as u32;
        self.counts.spare_bytes = self.spare_bytes;
        self.counts.active = self.book.len() as u32;
        self.counts.detail = self.detail.len() as u32;
        self.counts.copies_by_level[WORLD as usize] += self.counts.active - self.counts.detail;
        self.counts.peak_upload_bytes = previous.peak_upload_bytes.max(self.counts.upload_bytes);
        self.counts.peak_upload_writes = previous.peak_upload_writes.max(self.counts.upload_writes);
        self.counts.peak_total_writes = previous.peak_total_writes;
        self.counts.peak_total_bytes = previous.peak_total_bytes;
        let first_ready = previous.first_ready_frame;
        self.counts.first_ready_frame = if first_ready == 0 && !self.pending() {
            self.frames
        } else {
            first_ready
        };
        if !self.pending() && !self.moving && !pass.reset {
            self.settled = Some(Settled { source: source.clone(), view: *ctx.view, size: ctx.size,
                look: ctx.look, limits: (pass.qcap as u32, pass.bcap as u32), guard: ctx.guard });
        }
        out
    }

    fn count_totals(&mut self) {
        let t = self.totals;
        let c = &mut self.counts;
        c.copies_by_level = t.levels;
        c.submitted_quads = t.quads;
        c.resident_bytes = t.bytes;
        c.demoted = t.demoted;
        c.waiting = t.waiting;
        c.fading = t.fading;
    }

    /// VINE-PICK: the bricks changed since the source the last frame read (from its change
    /// log); `None` when that cannot be told (a first frame, a gap in the log, a fixture's
    /// unpublished source): then every brick is read again.
    fn source_changes(&mut self, source: &Arc<Source>) -> Option<Vec<Cell>> {
        let same = std::ptr::eq(self.source_seen.as_ptr(), Arc::as_ptr(source));
        let changed = if same {
            Some(Vec::new())
        } else {
            match self.revision_seen {
                Some(r) if r > 0 && source.revision == r => Some(Vec::new()),
                Some(r) if r > 0 && source.revision > r && source.changes.front().is_some_and(|(first, _)| *first <= r + 1) => {
                    let mut bricks: Vec<Cell> = source.changes.iter().filter(|(v, _)| *v > r).flat_map(|(_, b)| b.iter().copied()).collect();
                    bricks.sort_unstable();
                    bricks.dedup();
                    Some(bricks)
                }
                _ => None,
            }
        };
        self.source_seen = Arc::downgrade(source);
        self.revision_seen = Some(source.revision);
        changed
    }

    // --- the watched boxes ------------------------------------------------------------------

    fn node(&mut self, unit: Unit, parent: u32) -> u32 {
        let node = Node { unit, parent, ticket: 0, visible: false, children: Vec::new(), tested: 0, queued: 0, pixels: 0., distance2: 0., a: WORLD, b: None };
        let id = if let Some(id) = self.free.pop() {
            let ticket = self.nodes[id as usize].ticket;
            self.nodes[id as usize] = Node { ticket, ..node };
            id
        } else {
            self.nodes.push(node);
            (self.nodes.len() - 1) as u32
        };
        self.units.insert(unit, id);
        if parent != NO_PARENT {
            self.nodes[parent as usize].children.push(id);
        }
        id
    }

    /// Box `id` let go with everything in it; a copy in view leaves the picture.
    fn remove(&mut self, id: u32, detach: bool) {
        let children = std::mem::take(&mut self.nodes[id as usize].children);
        for c in children {
            self.remove(c, false);
        }
        let n = &mut self.nodes[id as usize];
        n.ticket = n.ticket.wrapping_add(1);
        n.queued = 0;
        let (unit, parent) = (n.unit, n.parent);
        if let Unit::Brick(brick, lap) = unit {
            self.detail.remove(&id);
            let id = (brick, lap);
            self.book.remove(&id);
            self.fading.remove(&id);
            self.owed.remove(&id);
            if self.outcomes.contains_key(&id) {
                self.gone.push(id);
            }
        }
        self.units.remove(&unit);
        self.free.push(id);
        if detach && parent != NO_PARENT {
            self.nodes[parent as usize].children.retain(|&c| c != id);
        }
    }

    /// The laps the view can see watched: those that left the range let go, new ones tested.
    fn watch_laps(&mut self, x: &Ctx, full: bool) {
        let c = &x.source.config;
        // VINE-ASIDE: with a guard, the laps any camera within it could see (the turn's room
        // taken at the farthest the view reaches).
        let margin = if x.guard.is_zero() { 0. } else {
            let reach = if x.view.haze_full > 0.0 { x.view.haze_full } else { x.view.rays.reach };
            x.guard.room(f64::from(reach.max(0.0))) as f32
        };
        let laps = laps_2d(x.view, x.dims, c.topology.wraps_z(), margin);
        let range = (laps.x.clone(), laps.z.clone());
        if self.lap_range.as_ref() == Some(&range) {
            return;
        }
        let ids = std::mem::take(&mut self.laps);
        for id in ids {
            let Unit::Lap((lx, lz)) = self.nodes[id as usize].unit else { continue };
            if range.0.contains(&lx) && range.1.contains(&lz) {
                self.laps.push(id);
            } else {
                self.remove(id, false);
            }
        }
        for l in laps.iter() {
            if !self.units.contains_key(&Unit::Lap(l)) {
                let id = self.node(Unit::Lap(l), NO_PARENT);
                self.laps.push(id);
                if !full {
                    self.test(id, x, false);
                }
            }
        }
        self.lap_range = Some(range);
    }

    /// Box `id` tested unless this frame already did; a brick in view queued for admission
    /// when `admit` (its brick changed) or its test moved it.
    fn touch(&mut self, id: u32, x: &Ctx, admit: bool) {
        if self.nodes[id as usize].tested != self.stamp {
            self.test(id, x, false);
        }
        if admit && self.detail.contains(&id) {
            self.queue(id);
        }
    }

    fn queue(&mut self, id: u32) {
        let n = &mut self.nodes[id as usize];
        if n.queued != self.stamp {
            n.queued = self.stamp;
            self.dirty.push(id);
        }
    }

    /// VINE-PICK: **box `id` tested again** and scheduled for its next turn. A lap or cluster
    /// coming into view starts watching what is in it, one leaving view lets it go; `full`
    /// tests everything in it again and follows the source's clusters and bricks. A brick's
    /// level state moves as before; a brick whose place or level changed is queued for
    /// admission, one that left view leaves the picture.
    fn test(&mut self, id: u32, x: &Ctx, full: bool) {
        let unit = self.nodes[id as usize].unit;
        self.nodes[id as usize].tested = self.stamp;
        let was = self.nodes[id as usize].visible;
        let (lo, hi, top) = match unit {
            Unit::Lap(l) => {
                let o = x.lap_offset(l).map(|v| v as f32);
                (o, [o[0] + x.dims[0], o[1] + x.dims[1], o[2] + x.dims[2]], None)
            }
            Unit::Cluster(g, l) | Unit::Brick(g, l) => {
                let edge = if matches!(unit, Unit::Cluster(..)) { SIDE * CLUSTER_BRICKS } else { SIDE };
                let o = x.lap_offset(l);
                let lo = [g[0] * edge + o[0], g[1] * edge, g[2] * edge + o[2]].map(|v| v as f32);
                (lo, lo.map(|v| v + edge as f32), Some(x.top))
            }
        };
        let judged = watch::judge(x.view, x.pose.as_ref(), lo, hi, top);
        let (in_view, view_margin) = (judged.visible, judged.margin);
        let judged = if x.pose.is_some() && !x.guard.is_zero() { guarded(judged, x.guard) } else { judged };
        let mut margin = judged.margin;
        self.nodes[id as usize].visible = judged.visible;
        match unit {
            Unit::Lap(l) => {
                if judged.visible && (!was || full) {
                    let wanted: Vec<Unit> = x.source.clusters.keys().map(|g| Unit::Cluster(*g, l)).collect();
                    self.follow(id, &wanted, x, full);
                } else if !judged.visible && was {
                    self.let_children_go(id);
                }
            }
            Unit::Cluster(g, l) => {
                if judged.visible && (!was || full) {
                    let wanted: Vec<Unit> = x.source.clusters.get(&g).into_iter().flatten().map(|b| Unit::Brick(*b, l)).collect();
                    self.follow(id, &wanted, x, full);
                } else if !judged.visible && was {
                    self.let_children_go(id);
                }
            }
            Unit::Brick(brick, lap) => {
                self.counts.scanned += 1;
                let cid = (brick, lap);
                if judged.visible {
                    let centre = lo.map(|v| v + SIDE as f32 * 0.5);
                    let pixels = x.projection.at(centre);
                    // VINE-GUARD: a brick seen only through the guard (or whose centre this
                    // camera gives no pixels) takes the level the nearest camera within the
                    // guard could want ([`watch::Pose::guard_pixels`]), not this camera's.
                    let near = match &x.pose {
                        Some(p) if !x.guard.is_zero() && (!in_view || !(pixels > 0.0)) => p.guard_pixels(centre, f64::from(x.guard.travel)),
                        _ => None,
                    };
                    let ideal = ideal_level(near.map_or(pixels, |(px, _)| px), 0.125, x.look.target_px);
                    let lod = self.book.entry(cid).or_insert_with(|| LodState::new(ideal, 4));
                    lod.update(ideal, 4, x.now, &x.look);
                    let fading = lod.fading(x.now, &x.look);
                    let (a, b) = lod.draw(x.now, &x.look);
                    margin = margin.min(match (&x.pose, fading, near) {
                        // Tested again before it may come into this camera's view (its
                        // level then this camera's), or its distance move it out of its band; a
                        // brick in view whose centre has no pixels, every picture.
                        (Some(_), false, Some((_, distance))) if !in_view => {
                            watch::Pose::guard_level_margin(distance, ideal, lod.level(), 4, &x.look).min(view_margin)
                        }
                        (Some(p), false, None) => p.level_margin(centre, ideal, lod.level(), 4, &x.look),
                        _ => 0.0,
                    });
                    self.moving |= fading;
                    if fading {
                        self.fading.insert(cid);
                    } else {
                        self.fading.remove(&cid);
                    }
                    let n = &mut self.nodes[id as usize];
                    let moved = !was || n.a != a || n.b != b;
                    n.pixels = pixels;
                    n.distance2 = (0..3).map(|i| (centre[i] - x.view.eye[i]).powi(2)).sum();
                    (n.a, n.b) = (a, b);
                    if moved {
                        if a < WORLD || b.is_some() {
                            self.detail.insert(id);
                            self.queue(id);
                        } else if self.detail.remove(&id) {
                            // The fade to plain can finish after an edit queued the
                            // old fine layer earlier in this frame.
                            n.queued = 0;
                            self.owed.remove(&cid);
                            self.gone.push(cid);
                        }
                    }
                } else if was {
                    self.book.remove(&cid);
                    self.fading.remove(&cid);
                    self.owed.remove(&cid);
                    self.detail.remove(&id);
                    if self.outcomes.contains_key(&cid) {
                        self.gone.push(cid);
                    }
                }
            }
        }
        let n = &mut self.nodes[id as usize];
        n.ticket = n.ticket.wrapping_add(1);
        let ticket = n.ticket;
        self.schedule.put(id, ticket, judged.reach, watch::usable(margin, judged.reach));
    }

    /// Box `id` (in view) watches exactly the boxes `wanted` in it: new ones made and tested,
    /// those no longer in the source let go; on `full` the others tested again too.
    fn follow(&mut self, id: u32, wanted: &[Unit], x: &Ctx, full: bool) {
        let mut have: FxHashMap<Unit, u32> = self.nodes[id as usize].children.iter().map(|&c| (self.nodes[c as usize].unit, c)).collect();
        for &unit in wanted {
            match have.remove(&unit) {
                Some(c) => {
                    if full {
                        self.test(c, x, true);
                    }
                }
                None => {
                    let c = self.node(unit, id);
                    self.test(c, x, full);
                }
            }
        }
        for (_, c) in have {
            self.remove(c, true);
        }
    }

    fn let_children_go(&mut self, id: u32) {
        let children = std::mem::take(&mut self.nodes[id as usize].children);
        for c in children {
            self.remove(c, false);
        }
    }

    /// VINE-PICK: the bricks a new world version changed, followed in the laps in view: a new
    /// brick (or cluster) in a cluster (lap) in view is watched and tested, a gone one let go,
    /// a changed one queued for admission (its revision or the faces it keeps moved).
    fn apply_changes(&mut self, x: &Ctx, bricks: Vec<Cell>) {
        if bricks.is_empty() {
            return;
        }
        let laps: Vec<(u32, Lap)> = self.laps.iter().filter_map(|&id| {
            let n = &self.nodes[id as usize];
            match n.unit { Unit::Lap(l) if n.visible => Some((id, l)), _ => None }
        }).collect();
        for b in bricks {
            let g = b.map(|v| v / CLUSTER_BRICKS);
            let present = x.source.bricks.contains_key(&b);
            let cluster_present = x.source.clusters.contains_key(&g);
            for &(lap_id, l) in &laps {
                match self.units.get(&Unit::Cluster(g, l)).copied() {
                    None => {
                        if cluster_present {
                            let c = self.node(Unit::Cluster(g, l), lap_id);
                            self.test(c, x, false);
                        }
                    }
                    Some(c) => {
                        if !cluster_present {
                            self.remove(c, true);
                            continue;
                        }
                        if !self.nodes[c as usize].visible {
                            continue;
                        }
                        match self.units.get(&Unit::Brick(b, l)).copied() {
                            None if present => {
                                let id = self.node(Unit::Brick(b, l), c);
                                self.test(id, x, false);
                            }
                            None => {}
                            Some(id) if present => {
                                // A new bake or owner list changes admission only. The
                                // box and its level keep the camera watch set above.
                                if self.detail.contains(&id) {
                                    self.queue(id);
                                }
                            }
                            Some(id) => self.remove(id, true),
                        }
                    }
                }
            }
        }
    }

    /// A watched level can stand through a camera move, but priority always follows
    /// this picture's eye. Compute it here for detail copies whose tests weren't due.
    fn visible_of(&self, x: &Ctx, n: &Node) -> Option<Visible> {
        let Unit::Brick(brick, lap) = n.unit else { return None };
        let rev = *x.source.bricks.get(&brick)?;
        let o = x.lap_offset(lap);
        let origin = [brick[0] * SIDE + o[0], brick[1] * SIDE, brick[2] * SIDE + o[2]];
        let (pixels, distance2) = if n.tested == self.stamp {
            (n.pixels, n.distance2)
        } else {
            let centre = origin.map(|v| v as f32 + SIDE as f32 * 0.5);
            (x.projection.at(centre), (0..3).map(|i| (centre[i] - x.view.eye[i]).powi(2)).sum())
        };
        Some(Visible { brick, rev, lap, origin, pixels, distance2, a: n.a, b: n.b, dirty: n.queued == self.stamp,
            sides: 0, floor: None })
    }

    // --- admission --------------------------------------------------------------------------

    fn cost(&self, k: &Key) -> u64 {
        self.costs.get(k).copied().unwrap_or(0) as u64
    }

    /// Price each lap in the scan, after receiving bakes. Bounds and costs stay fixed
    /// through admission until let_go. A partial pass needs no coarse reservation.
    fn price_copies(&self, visible: &mut [Visible], sides: Sides, all: bool) {
        for v in visible {
            v.sides = sides.of_brick(v.origin);
            let wanted = v.b.map_or(v.a, |b| v.a.min(b.0));
            v.floor = (all && wanted < WORLD).then(|| {
                let k = (v.brick, v.rev, WORLD - 1);
                // Facing runs are disjoint subsets of one u32-length mesh.
                side_quads(self.bounds.get(&k), self.cost(&k) as u32, None, v.sides) as u32
            });
        }
    }

    /// Whole meshes only. A held mesh with surviving ranges is counted separately.
    fn quads(&self, v: &Visible, k: &Key) -> u64 {
        if k.2 == WORLD - 1 && let Some(n) = v.floor && (k.0, k.1) == (v.brick, v.rev) {
            return u64::from(n);
        }
        side_quads(self.bounds.get(k), self.cost(k) as u32, None, v.sides)
    }

    fn extra_bytes(&self, k: &Key) -> u64 {
        if self.charged.contains_key(k) { 0 } else { self.cost(k) * 8 }
    }

    fn charge(&mut self, o: &mut Outcome, pass: &mut Pass, k: Key, amount: u64) {
        if o.charged.contains(&k) {
            return;
        }
        o.charged.push(k);
        self.charge_key(pass, k, amount);
    }

    fn charge_key(&mut self, pass: &mut Pass, k: Key, amount: u64) {
        let e = self.charged.entry(k).or_insert((0, amount));
        if e.0 == 0 {
            e.1 = amount;
            pass.bytes += amount;
        }
        e.0 += 1;
    }

    fn see(&mut self, o: &mut Outcome, k: Key) {
        if !o.seen.contains(&k) {
            o.seen.push(k);
            *self.seen_by.entry(k).or_default() += 1;
        }
    }

    fn keep_mesh(&mut self, o: &mut Outcome, k: Key) {
        if !o.retained.contains(&k) {
            o.retained.push(k);
            *self.kept_by.entry(k).or_default() += 1;
        }
    }

    /// Copy `o`'s hold on the totals and keys given back.
    fn unaccount(&mut self, o: &Outcome, pass: &mut Pass) {
        pass.quads -= o.quads;
        for k in &o.charged {
            let e = self.charged.get_mut(k).expect("a charged key");
            e.0 -= 1;
            if e.0 == 0 {
                pass.bytes -= e.1;
                self.charged.remove(k);
            }
        }
        self.release_holders(o);
    }

    /// Release only the persistent references. An ordered budget pass recounts the
    /// quads and byte charges from zero, leaving all other totals and holders intact.
    fn release_holders(&mut self, o: &Outcome) {
        self.totals.add(o, -1);
        let drop_ref = |map: &mut FxHashMap<Key, u32>, k: &Key, loose: &mut Vec<Key>| {
            let n = map.get_mut(k).expect("a held key");
            *n -= 1;
            if *n == 0 {
                map.remove(k);
                loose.push(*k);
            }
        };
        for k in &o.seen {
            drop_ref(&mut self.seen_by, k, &mut self.loose);
        }
        for k in &o.retained {
            drop_ref(&mut self.kept_by, k, &mut self.loose);
        }
    }

    /// Copy `id`'s new admission `o` recorded, its change for the core, and whether it is owed
    /// another admission next frame.
    fn record(&mut self, id: CopyId, old: Option<Outcome>, o: Outcome, out: &mut Picked) {
        self.totals.add(&o, 1);
        match (old.as_ref().and_then(|o| o.drawn.as_ref()), &o.drawn) {
            (Some(a), Some(b)) if a.same(b) => {}
            (_, Some(b)) => out.changes.push(CopyChange::Set(b.copy())),
            (Some(a), None) => out.changes.push(CopyChange::Gone(a.origin)),
            (None, None) => {}
        }
        // A copy only cut by a cap waits for the next ordered budget pass.
        if o.waiting || o.reset {
            self.owed.insert(id);
        } else {
            self.owed.remove(&id);
        }
        self.outcomes.insert(id, o);
    }

    fn retire(&mut self, pass: &mut Pass, out: &mut Picked) {
        pass.quads = self.totals.quads;
        pass.bytes = self.totals.bytes;
        for id in std::mem::take(&mut self.gone) {
            if let Some(o) = self.outcomes.remove(&id) {
                self.unaccount(&o, pass);
                self.owed.remove(&id);
                self.record_gone(o, out);
            }
        }
    }

    /// VINE-PICK: **only the copies given admitted again** (in the order given), against the
    /// table's totals less what each held; the copies gone from view taken away.
    fn admit_some(
        &mut self,
        source: &Arc<Source>,
        visible: Vec<Visible>,
        pass: &mut Pass,
        upload: &mut impl FnMut(&Faces, usize) -> (bool, usize),
        out: &mut Picked,
    ) {
        self.retire(pass, out);
        self.counts.budgeted += visible.len() as u32;
        for v in visible {
            let id = (v.brick, v.lap);
            let old = self.outcomes.remove(&id);
            if let Some(o) = &old {
                self.unaccount(o, pass);
            }
            let (o, _) = self.admit_copy(source, &v, old.as_ref().and_then(|o| o.last), pass, upload);
            pass.reset |= o.reset;
            pass.demoted |= o.demoted > 0;
            self.counts.admitted += 1;
            self.record(id, old, o, out);
        }
        self.totals.quads = pass.quads;
        self.totals.bytes = pass.bytes;
    }

    fn record_gone(&mut self, o: Outcome, out: &mut Picked) {
        if let Some(d) = o.drawn {
            out.changes.push(CopyChange::Gone(d.origin));
        }
    }

    /// Replay just the cap comparisons of an unchanged, settled single-layer choice.
    /// Its seen keys run from the desired level through the first one that fit, or
    /// through the coarsest if all were cut. A different first fit needs real admission
    /// (including the held-mesh fallback). If the old winner still wins, it is already
    /// resident, and we need only charge it in this frame's order. A formerly cut copy
    /// has no drawn sides to watch, so price its rejected levels against today's eye.
    fn reuse_pick(&mut self, v: &Visible, pass: &mut Pass) -> bool {
        if v.dirty || v.b.is_some() {
            return false;
        }
        let Some(o) = self.outcomes.get(&(v.brick, v.lap)) else { return false };
        debug_assert!(!o.waiting && !o.reset && !o.fading);
        for &k in &o.seen {
            let winner = Some(k) == o.last;
            let quads = if winner { o.quads } else { self.quads(v, &k) };
            if !pass.fits_quads(quads) { continue; }
            let bytes = self.extra_bytes(&k);
            if pass.bytes + bytes <= pass.bcap {
                if !winner { return false; }
                pass.quads += quads;
                // Only the first lap adds bytes. Later laps add a reference.
                self.charge_key(pass, k, bytes);
                return true;
            }
        }
        o.last.is_none()
    }

    /// **Every detail copy budgeted in priority order**. On a move under a binding
    /// cap keep stable outcomes and their mesh references. A full test starts afresh.
    ///
    /// VINE-GRID: the quad cap goes to the nearest copies first, but never at the price of a
    /// copy further down the order drawn as its plain mark (a whole-voxel cube) while its
    /// coarsest fine level would fit: each copy is admitted against the cap less what the
    /// copies after it need at that level (its baked cost; nothing for a copy whose level is
    /// the plain mark anyway, or not baked yet). When even the coarsest level of every copy
    /// exceeds the cap, nothing is held back and the nearest win as before. The byte cap
    /// holds nothing back: copies of one brick share its meshes, so a copy's own coarse
    /// bytes may never be spent.
    fn admit_all(
        &mut self,
        source: &Arc<Source>,
        visible: Vec<Visible>,
        reuse: bool,
        pass: &mut Pass,
        upload: &mut impl FnMut(&Faces, usize) -> (bool, usize),
        out: &mut Picked,
    ) {
        let mut old = if reuse {
            self.retire(pass, out);
            None
        } else {
            self.seen_by.clear();
            self.kept_by.clear();
            self.owed.clear();
            self.gone.clear();
            self.totals = Totals::default();
            Some(std::mem::take(&mut self.outcomes))
        };
        self.counts.budgeted += visible.len() as u32;
        self.charged.clear();
        pass.quads = 0;
        pass.bytes = 0;
        let total: u64 = visible.iter().map(|v| u64::from(v.floor.unwrap_or(0))).sum();
        let hold = total <= pass.qcap;
        let mut after = if hold { total } else { 0 };
        let mut pending = 0;
        for v in visible {
            if hold {
                after -= u64::from(v.floor.unwrap_or(0));
            }
            pass.reserve = after + pending;
            let id = (v.brick, v.lap);
            let before = if let Some(old) = &mut old {
                old.remove(&id)
            } else {
                if self.reuse_pick(&v, pass) { continue; }
                let before = self.outcomes.remove(&id);
                if let Some(o) = &before {
                    self.release_holders(o);
                }
                before
            };
            let (o, extra) = self.admit_copy(source, &v, before.as_ref().and_then(|o| o.last), pass, upload);
            // A held mesh can cost more than its replacement. Leave later copies
            // their coarse allowance before holding room for upgrades.
            pending = (pending + extra).min(pass.qcap.saturating_sub(pass.quads + after));
            pass.reset |= o.reset;
            self.counts.admitted += 1;
            self.record(id, before, o, out);
        }
        pass.reserve = 0;
        if let Some(old) = old {
            for (_, o) in old {
                self.record_gone(o, out);
            }
            self.loose.extend(self.ready.keys().chain(self.costs.keys()).chain(self.allocated.iter()).copied());
        }
        self.totals.quads = pass.quads;
        self.totals.bytes = pass.bytes;
    }

    /// A mesh no copy keeps leaves the CPU and device. Keep all learned prices for a
    /// brick revision while a copy still considers it. Forgetting its coarse floor on
    /// promotion gives those quads to earlier copies, undoing the promotion next frame.
    fn let_go(&mut self, out: &mut Picked) {
        let source = self.source_seen.upgrade();
        let loose = std::mem::take(&mut self.loose);
        for &k in &loose {
            if !self.kept_by.contains_key(&k) {
                let faces = self.ready.remove(&k);
                if self.latest.get(&(k.0, k.2)) == Some(&k) { self.latest.remove(&(k.0, k.2)); }
                let owners = self.owners.remove(&k);
                self.survivors.remove(&k);
                self.resident.remove(&k);
                if self.allocated.remove(&k) && let Some(f) = &faces {
                    out.released.push(f.clone());
                }
                // VINE-CHURN: a mesh of the brick as it is now waits on the CPU for its copy.
                if let (Some(faces), Some(owners)) = (faces, owners)
                    && source.as_ref().is_some_and(|s| s.bricks.get(&k.0) == Some(&k.1))
                {
                    self.put_spare(k, faces, owners);
                }
            }
        }
        // After every spare is in: a brick's spare levels keep their costs.
        for k in loose {
            self.forget_costs(k);
        }
        self.trim_spares();
    }

    /// The costs and side bounds of brick revision `k` forgotten when no copy looks at any of
    /// its levels, except those of spares held.
    fn forget_costs(&mut self, k: Key) {
        if !(0..WORLD).any(|l| self.seen_by.contains_key(&(k.0, k.1, l))) {
            for l in 0..WORLD {
                if self.spare.get(&(k.0, l)).is_some_and(|s| s.rev == k.1) { continue; }
                self.costs.remove(&(k.0, k.1, l));
                self.bounds.remove(&(k.0, k.1, l));
            }
        }
    }

    /// VINE-CHURN: mesh `k`, which no copy keeps, held as a spare.
    fn put_spare(&mut self, k: Key, faces: Faces, owners: Vec<OwnerRun>) {
        let bytes = faces.len() * std::mem::size_of::<[u32; 2]>() + owners.len() * std::mem::size_of::<OwnerRun>();
        // Its price stays known while it is held ([`Self::forget_costs`]).
        self.costs.entry(k).or_insert(faces.len());
        self.drop_spare((k.0, k.2));
        self.spare_seq += 1;
        let seq = self.spare_seq;
        self.spare_order.insert(seq, (k.0, k.2));
        self.spare_bytes += bytes;
        self.spare.insert((k.0, k.2), Spare { rev: k.1, faces, owners, seq, bytes });
    }

    /// The spare of a brick and level taken out of the spares (its costs are the caller's).
    fn drop_spare(&mut self, at: (Cell, u8)) -> Option<Spare> {
        let s = self.spare.remove(&at)?;
        self.spare_order.remove(&s.seq);
        self.spare_bytes -= s.bytes;
        Some(s)
    }

    /// The spares let go least recently dropped until they fit [`SPARE_BYTES`].
    fn trim_spares(&mut self) {
        while self.spare_bytes > SPARE_BYTES && let Some((_, at)) = self.spare_order.pop_first() {
            let s = self.spare.remove(&at).expect("an ordered spare");
            self.spare_bytes -= s.bytes;
            self.forget_costs((at.0, s.rev, at.1));
        }
    }

    /// VINE-CHURN: mesh `k` taken back from the spares when it is held there (and not ready).
    fn take_spare(&mut self, k: Key) {
        if self.ready.contains_key(&k) || !self.spare.get(&(k.0, k.2)).is_some_and(|s| s.rev == k.1) {
            return;
        }
        let s = self.drop_spare((k.0, k.2)).expect("a spare");
        self.counts.reused += 1;
        self.costs.insert(k, s.faces.len());
        if !self.bounds.contains_key(&k) && let Some(b) = side_bounds(&s.faces) { self.bounds.insert(k, b); }
        if self.latest.get(&(k.0, k.2)).is_none_or(|p| p.1 <= k.1) { self.latest.insert((k.0, k.2), k); }
        self.owners.insert(k, s.owners);
        self.ready.insert(k, s.faces);
        self.loose.push(k);
    }

    /// VINE-CHURN: the spares of bricks changed since the last frame (all, when that is not
    /// known) dropped unless they are of the brick's current revision.
    fn drop_stale_spares(&mut self, source: &Source, changed: Option<&[Cell]>) {
        if self.spare.is_empty() {
            return;
        }
        let stale: Vec<(Cell, u8)> = match changed {
            Some(bricks) => bricks.iter().flat_map(|&b| (0..WORLD).map(move |l| (b, l))).collect(),
            None => self.spare.keys().copied().collect(),
        };
        for at in stale {
            if self.spare.get(&at).is_some_and(|s| source.bricks.get(&at.0) != Some(&s.rev)) {
                let s = self.drop_spare(at).expect("a spare");
                self.forget_costs((at.0, s.rev, at.1));
            }
        }
    }

    /// One copy's admission: its levels against the caps (coarser while they do not fit),
    /// its meshes uploaded within the frame's budget or asked for, the last complete mesh
    /// drawn meanwhile. Also return the extra known quads an unfinished choice will
    /// need over that draw. Only an ordered pass reserves them for later comparisons.
    fn admit_copy(
        &mut self,
        source: &Source,
        v: &Visible,
        held_key: Option<Key>,
        pass: &mut Pass,
        upload: &mut impl FnMut(&Faces, usize) -> (bool, usize),
    ) -> (Outcome, u64) {
        let mut o = Outcome::default();
        if v.a == WORLD && v.b.is_none() {
            o.levels[3] = 1;
            return (o, 0);
        }
        let key = |l| (v.brick, v.rev, l);
        let sides = v.sides;
        let membership = source.membership.get(&v.brick).copied().unwrap_or(0);
        let held = held_key.and_then(|k| {
            let faces = self.ready.get(&k)?.clone();
            let ranges = if k.1 < membership {
                let entry = self.survivors.entry(k).or_insert((k.1, None));
                if entry.0 != membership {
                    *entry = (membership, self.owners.get(&k).and_then(|runs| surviving_ranges(source, runs)));
                }
                entry.1.clone()
            } else {
                None
            };
            let n = side_quads(self.bounds.get(&k), faces.len() as u32, ranges.as_deref().map(|r| &r[..]), sides);
            if n == 0 || pass.quads + n > pass.qcap { return None; }
            let extra = self.extra_bytes(&k);
            (pass.bytes + extra <= pass.bcap).then_some((k, ranges, n, extra))
        });
        let mut a = v.a;
        let mut b = v.b;
        let mut available = None;
        let mut pending_quads = 0;
        loop {
            let layers = [Some(a), b.map(|p| p.0)].map(|l| l.filter(|&n| n < WORLD).map(key));
            let keys = || layers.iter().flatten().copied();
            for k in keys() {
                self.see(&mut o, k);
            }
            if keys().next().is_none() {
                break;
            }
            let q = keys().map(|k| self.quads(v, &k)).sum::<u64>();
            let fits = pass.fits_quads(q) && {
                let mem = keys().map(|k| self.extra_bytes(&k)).sum::<u64>();
                // An incomplete replacement and the held mesh may both need space.
                let reserve = held.as_ref().map_or(0, |(k, _, _, extra)|
                    if keys().any(|next| next == *k) { 0 } else { *extra });
                pass.bytes + mem + reserve <= pass.bcap
            };
            if !fits {
                if a == v.a && b == v.b { o.demoted += 1; }
                a = b.map_or_else(|| (a + 1).min(WORLD), |p| a.max(p.0));
                b = None;
                continue;
            }
            let mut complete = true;
            for k in keys() {
                self.take_spare(k);
                if let Some(faces) = self.ready.get(&k).cloned() {
                    self.keep_mesh(&mut o, k);
                    if !self.resident.contains(&k) {
                        let budget = if self.counts.upload_writes < UPLOAD_WRITES {
                            UPLOAD_BYTES - self.counts.upload_bytes
                        } else { 0 };
                        let (done, sent) = upload(&faces, budget);
                        self.counts.upload_bytes += sent;
                        self.counts.upload_writes += u32::from(sent != 0);
                        if done { self.resident.insert(k); } else { complete = false; }
                        if done || sent > 0 { self.allocated.insert(k); }
                    }
                    if self.allocated.contains(&k) {
                        self.charge(&mut o, pass, k, faces.len() as u64 * 8);
                    }
                } else {
                    complete = false;
                    if pass.requests.len() < pass.window && pass.requested.insert(k) { pass.requests.push(k); }
                }
            }
            if !complete {
                o.waiting = true;
                pending_quads = q;
                available = keys().find(|k| self.resident.contains(k)).map(|k| (k, None, self.quads(v, &k)));
                break;
            }
            pass.quads += q;
            o.quads = q;
            o.levels[a as usize] += 1;
            if let Some((other, _)) = b {
                o.levels[other as usize] += 1;
                o.fading = true;
            }
            let weight_b = b.map_or(0., |p| p.1);
            o.last = layers[usize::from(weight_b >= 0.5)].or(layers[0]).or(layers[1]);
            o.drawn = Some(Drawn { origin: v.origin, lap: v.lap, ranges: None,
                layers: layers.map(|k| k.map(|k| self.ready[&k].clone())), weight_b, sides });
            return (o, 0);
        }
        // A rejected, unfinished or superseded request can fall back to the
        // last complete mesh, even when all candidate levels exceeded a cap.
        let fallback = held
            .filter(|(k, _, _, _)| self.resident.contains(k))
            .map(|(k, ranges, n, _)| (k, ranges, n))
            .or(available);
        let id = (v.brick, v.lap);
        if let Some((k, ranges, n)) = fallback {
            pass.quads += n;
            o.quads = n;
            let amount = self.cost(&k) * 8;
            self.charge(&mut o, pass, k, amount);
            self.keep_mesh(&mut o, k);
            self.see(&mut o, k);
            o.last = Some(k);
            o.levels[k.2 as usize] += 1;
            o.drawn = Some(Drawn { origin: v.origin, lap: v.lap, ranges,
                layers: [Some(self.ready[&k].clone()), None], weight_b: 0., sides });
            // A budget change can select a different level without the camera
            // asking for a fade. While that bake is missing keep the camera's
            // choice, as on a cache hit. Resetting it to the held level starts
            // a fade to the ideal that can crowd out the very bake we asked for.
            if v.b.is_some() || k.1 != v.rev {
                self.book.insert(id, LodState::new(f32::from(k.2), 4));
                o.reset = true;
            }
        } else {
            if b.is_some() {
                self.book.insert(id, LodState::new(f32::from(WORLD), 4));
                o.reset = true;
            }
            o.levels[3] += 1;
        }
        let extra = pending_quads.saturating_sub(o.quads);
        (o, extra)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voxel::vine_fine::live::empty_source;
    use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
    use cubarium_voxel::{Config, Topology};

    impl Presenter {
        /// The whole admission of `visible` (in the order given) as a frame makes it; the
        /// draws of the copies given, in that order.
        fn admit(&mut self, source: &Arc<Source>, mut visible: Vec<Visible>, qcap: u64, bcap: u64,
                 mut upload: impl FnMut(&Faces, usize) -> (bool, usize)) -> Vec<CopyDraw> {
            let ids: Vec<CopyId> = visible.iter().map(|v| (v.brick, v.lap)).collect();
            let window = self.threads.max(1) * JOBS_PER_WORKER;
            let mut pass = Pass { quads: 0, bytes: 0, qcap, bcap, window, requests: Vec::new(),
                requested: FxHashSet::default(), reset: false, demoted: false, reserve: 0, sides: Sides::every() };
            let mut out = Picked::default();
            self.price_copies(&mut visible, pass.sides, true);
            self.admit_all(source, visible, false, &mut pass, &mut upload, &mut out);
            self.let_go(&mut out);
            self.count_totals();
            ids.iter().filter_map(|id| self.outcomes.get(id)?.drawn.as_ref().map(Drawn::copy)).collect()
        }

        /// Every copy drawn now.
        fn drawn_now(&self) -> Vec<CopyDraw> {
            self.outcomes.values().filter_map(|o| o.drawn.as_ref().map(Drawn::copy)).collect()
        }
    }

    fn copy(lap: i32, fade: Option<(u8, f32)>) -> Visible {
        Visible {
            brick: [0; 3],
            rev: 1,
            lap: (0, lap),
            origin: [0, 0, 32 * lap],
            pixels: 1.,
            distance2: 1.,
            a: 0,
            b: fade,
            dirty: true,
            sides: 0,
            floor: None,
        }
    }

    #[test]
    fn unbuilt_stays_plain_and_both_fade_layers_and_laps_pay_their_cost() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let key = |level| ([0; 3], 1, level);
        assert!(p.admit(&source, vec![copy(0, None)], 20, 160, |_, _| (true, 0)).is_empty());
        assert_eq!(p.counts.waiting, 1);
        let fill = |p: &mut Presenter| {
            for (l, n) in [(0, 4), (1, 2), (2, 1)] {
                p.ready.insert(key(l), Arc::new(vec![[0; 2]; n]));
                p.costs.insert(key(l), n);
            }
        };
        fill(&mut p);
        let fade = Some((1, 0.5));
        let draws = p.admit(&source, vec![copy(0, fade), copy(1, None)], 10, 48, |_, _| (true, 0));
        assert_eq!(draws.len(), 2);
        assert!(Arc::ptr_eq(
            draws[0].layers[0].as_ref().unwrap(),
            draws[1].layers[0].as_ref().unwrap()
        ));
        assert_eq!(
            (p.counts.submitted_quads, p.counts.resident_bytes),
            (10, 48)
        );
        // Six faces exceed either limit. The coarser half alone fits.
        for (q, b) in [(5, 48), (6, 40)] {
            fill(&mut p);
            let draws = p.admit(&source, vec![copy(0, fade)], q, b, |_, _| (true, 0));
            assert_eq!(draws.len(), 1);
            assert_eq!(draws[0].layers[0].as_ref().unwrap().len(), 2);
            assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (2, 16));
            assert_eq!(p.ready.len(), 1);
        }
    }

    #[test]
    fn an_unbuilt_level_does_not_hide_the_current_mesh_during_a_fade() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let outgoing = ([0; 3], 1, 0);
        p.ready.insert(outgoing, Arc::new(vec![[0; 2]; 4]));
        p.costs.insert(outgoing, 4);
        let draws = p.admit(&source, vec![copy(0, Some((1, 0.5)))], 4, 32, |_, _| (true, 0));
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].layers[0].as_ref().unwrap().len(), 4);
        assert!(draws[0].layers[1].is_none());
        assert_eq!(p.counts.waiting, 1);
        assert_eq!((p.counts.submitted_quads, p.counts.resident_bytes), (4, 32));
        assert_eq!(p.book[&([0; 3], (0, 0))].level(), 0);
    }

    #[test]
    fn changing_bricks_keep_their_last_draw_through_growth_rock_edits_and_partial_uploads() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let old = Arc::new(vec![[10, 0]; 4]);
        let new = Arc::new(vec![[20, 0]; 5]);
        let key = |rev| ([0; 3], rev, 0);
        p.ready.insert(key(1), old.clone());
        p.costs.insert(key(1), 4);
        p.admit(&source, vec![copy(0,None)], 10, 80, |_,_| (true,0));
        let next = |rev| Visible { rev, ..copy(0,None) };
        for rev in [2,3] {
            let draw = p.admit(&source, vec![next(rev)], 10, 80, |_,_| (true,0));
            assert!(Arc::ptr_eq(&old, draw[0].layers[0].as_ref().unwrap()));
            assert_eq!(p.counts.resident_bytes, 32);
        }
        p.ready.insert(key(3), new.clone());
        p.costs.insert(key(3), 5);
        let held = p.admit(&source, vec![next(3)], 10, 80, |f,_|
            if Arc::ptr_eq(f, &old) { (true,0) } else { (false,8) });
        assert!(Arc::ptr_eq(&old, held[0].layers[0].as_ref().unwrap()));
        assert_eq!(p.counts.resident_bytes, (4 + 5) * 8);
        let swap = p.admit(&source, vec![next(3)], 10, 80, |_,_| (true,32));
        assert!(Arc::ptr_eq(&new, swap[0].layers[0].as_ref().unwrap()));
        assert_eq!(p.counts.resident_bytes, 40);
        assert!(p.admit(&source, vec![], 10, 80, |_,_| (true,0)).is_empty());
        assert!(p.ready.is_empty() && p.outcomes.is_empty());
    }

    #[test]
    fn vine_bake_comparisons_need_an_older_mesh_at_the_same_level() {
        use cubarium_voxel_flora::{Face, FaceDir};
        let (send, done) = channel();
        let mut p = Presenter::default();
        p.worker = Some(Worker { work: Arc::default(), done });
        let mut source = empty_source(Config { width: 32, height: 16, depth: 32, ..Default::default() });
        let faces = |word| Arc::new(vec![[word, 0]]);
        let runs = |owner| vec![OwnerRun { end: 1, face: Face::new(0, 0, 0, FaceDir::Down), owner }];
        // One unchanged, one with a new owner, one changed quad and one first bake.
        for (x, word, owner) in [(0, 1, 7), (1, 1, 8), (2, 2, 7), (3, 1, 7)] {
            let b = [x, 0, 0];
            source.set_brick(b, Some(2));
            if x < 3 {
                let old = (b, 1, 0);
                p.latest.insert((b, 0), old);
                p.ready.insert(old, faces(1));
                p.owners.insert(old, runs(7));
            }
            send.send(((b, 2, 0), faces(word), runs(owner), 0)).unwrap();
        }
        // A retry and a new level count as accepted only. A stale answer is discarded.
        let answer = |rev, level| (([0; 3], rev, level), faces(1), runs(7), 0);
        for a in [answer(2, 0), answer(2, 1), answer(1, 0)] { send.send(a).unwrap(); }
        let size = (320, 180);
        // Outside the haze distance, so no copy holds the meshes after this frame.
        let view = eye_view([0., 256., 0.], 0., 0., size);
        let source = Arc::new(source);
        let limits = Some((1000, 1000));
        let counts = |c: Counts| (c.baked, c.compared_bakes, c.same_bakes, c.same_bakes_with_owners);
        p.frame(Some(&source), &view, size, LodLook::default(), 0., limits, |_, _| (true, 0));
        assert_eq!(counts(p.counts), (6, 3, 2, 1));
        assert!(!p.latest.contains_key(&([0; 3], 0)));
        assert!(p.keep(Some(&source), &view, size, LodLook::default(), limits));
        assert_eq!(counts(p.counts), (0, 0, 0, 0));
    }

    #[test]
    fn camera_jump_replaces_waiting_requests_in_visible_priority_order() {
        let source = Arc::new(empty_source(Config::default()));
        let worker = Worker { work: Arc::default(), done: channel().1 };
        let key = |x| ([x,0,0], 1, 0);
        worker.prioritize(&source, &[key(0), key(1), key(2)], &mut Vec::new(), 0);
        {
            let mut q = worker.work.0.lock().unwrap();
            let job = q.pending.pop_front().unwrap();
            q.active.insert(job.0);
        }
        worker.prioritize(&source, &[key(9), key(0), key(8)], &mut Vec::new(), 0);
        assert_eq!(worker.work.0.lock().unwrap().pending.iter().map(|j| j.0).collect::<Vec<_>>(),
            [key(9), key(8)]);
    }

    #[test]
    fn a_large_result_spans_upload_frames_without_exposing_an_incomplete_mesh() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        let key = ([0;3],1,0);
        let bytes = UPLOAD_BYTES + 8;
        p.ready.insert(key, Arc::new(vec![[0;2]; bytes/8]));
        p.costs.insert(key, bytes/8);
        let mut offset = 0;
        let mut upload = |_: &Faces, budget| {
            let sent = (bytes-offset).min(budget);
            offset += sent;
            (offset == bytes, sent)
        };
        let first = p.admit(&source, vec![copy(0,None)], bytes as u64, bytes as u64, &mut upload);
        assert!(first.is_empty());
        assert_eq!(p.counts.upload_bytes, UPLOAD_BYTES);
        assert_eq!(p.counts.waiting, 1);
        p.counts = Counts::default();
        let second = p.admit(&source, vec![copy(0,None)], bytes as u64, bytes as u64, &mut upload);
        assert_eq!(second.len(), 1);
        assert_eq!(p.counts.upload_bytes, 8);
        assert_eq!(p.counts.waiting, 0);
    }

    #[test]
    fn near_and_far_copies_of_one_brick_take_different_levels() {
        let c = Config {
            width: 32,
            height: 16,
            depth: 32,
            topology: Topology::Torus,
            ..Default::default()
        };
        let mut source = empty_source(c);
        source.set_brick([0; 3], Some(1));
        let mut p = Presenter::default();
        for l in 0..3 {
            let k = ([0; 3], 1, l);
            p.ready.insert(k, Arc::new(vec![[l as u32, 0]]));
            p.costs.insert(k, 1);
        }
        let size = (320, 180);
        let view = CoreCamera::perspective([4., 4., 4.], 0., 5., 45., 12.).view(size);
        let look = LodLook {
            target_px: px_per_voxel(&view, size, [4.; 3]) * 0.125,
            ..Default::default()
        };
        p.frame(
            Some(&Arc::new(source)),
            &view,
            size,
            look,
            0.,
            Some((1000, 1000)), |_, _| (true, 0),
        );
        let draws = p.drawn_now();
        let level = |lap| {
            draws.iter().find(|d| d.lap == (0, lap)).unwrap().layers[0]
                .as_ref()
                .unwrap()[0][0]
        };
        assert!(level(0) < level(1));
    }

    #[test]
    fn refused_level_upload_keeps_the_resident_revision() {
        let source = Arc::new(empty_source(Config::default()));
        let mut presenter = Presenter::default();
        let old = Arc::new(vec![[0, 0]]);
        let next = Arc::new(vec![[1 << 21, 0]]);
        let old_key = ([0; 3], 1, 0);
        let next_key = ([0; 3], 2, 1);
        presenter.costs.insert(old_key, 1);
        presenter.ready.insert(old_key, old.clone());
        let first = presenter.admit(&source, vec![copy(0, None)], 1, 8, |_, _| (true, 8));
        assert_eq!(first.len(), 1);

        // A new revision and level arrive together. Either quad fits alone.
        // The allocator still holds the old eight bytes and declines to stage
        // the replacement this frame. The old mesh remains complete and fits.
        presenter.costs.insert(next_key, 1);
        presenter.ready.insert(next_key, next);
        presenter.counts = Counts::default();
        let changed = Visible { rev: 2, a: 1, ..copy(0, None) };
        let draws = presenter.admit(&source, vec![changed], 1, 8,
            |faces, _| (Arc::ptr_eq(faces, &old), 0));
        assert_eq!(draws.len(), 1, "a refused allocation hid the complete mesh");
        assert!(Arc::ptr_eq(draws[0].layers[0].as_ref().unwrap(), &old));
        assert!(draws[0].layers[1].is_none());
    }

    #[test]
    fn vine_replacement_over_the_quad_cap_keeps_the_resident_mesh() {
        let source = Arc::new(empty_source(Config::default()));
        let mut presenter = Presenter::default();
        let old = Arc::new(vec![[0, 0]]);
        let key = ([0; 3], 1, 0);
        presenter.costs.insert(key, old.len());
        presenter.ready.insert(key, old.clone());
        let first = presenter.admit(&source, vec![copy(0, None)], 1, 64, |_, _| (true, 8));
        assert_eq!(first.len(), 1);

        for level in 0..3 {
            let key = ([0; 3], 2, level);
            presenter.costs.insert(key, 2);
            presenter.ready.insert(key, Arc::new(vec![[0, 0]; 2]));
        }
        presenter.counts = Counts::default();
        let changed = Visible { rev: 2, ..copy(0, None) };
        let draws = presenter.admit(&source, vec![changed], 1, 64, |faces, bytes| {
            assert!(Arc::ptr_eq(faces, &old), "over-cap geometry began uploading");
            assert_eq!(bytes, 0);
            (true, 0)
        });
        assert_eq!(draws.len(), 1);
        assert!(Arc::ptr_eq(draws[0].layers[0].as_ref().unwrap(), &old));
        assert_eq!((presenter.counts.submitted_quads, presenter.counts.resident_bytes), (1, 8));
    }

    #[test]
    fn a_cold_view_uses_bakes_for_its_budgeted_levels() {
        let size = (320, 180);
        let view = eye_view([128., 4., 0.], 0., 0., size);
        let mut source = empty_source(Config { width: 256, height: 16, depth: 256, ..Default::default() });
        for z in 3..=5 {
            for x in 13..19 {
                source.set_brick([x, 0, z], Some(1));
            }
        }
        let source = Arc::new(source);
        let away = eye_view([128., 4., 0.], 180., 0., size);
        let limits = |cap| Some((cap, 1 << 20));
        for dt in [1. / 60., 0.21] {
            let look = LodLook { target_px: 1e-4, fade_s: 0.05, ..Default::default() };
            let (report, done) = channel();
            let mut p = Presenter { worker: Some(Worker { work: Arc::default(), done }), ..Default::default() };
            // Complete every requested bake between pictures. The cap buys one
            // quad per brick plus 16, enough to upgrade five to four quads and
            // one to two, in priority order.
            let picture = |p: &mut Presenter, cap, now| {
                p.frame(Some(&source), &view, size, look, now, limits(cap), |_, _| (true, 0));
                assert!(p.counts.submitted_quads <= u64::from(cap));
                let mut q = p.worker.as_ref().unwrap().work.0.lock().unwrap();
                for (key, _, generation) in q.pending.drain(..) {
                    let n = [4, 2, 1][usize::from(key.2)];
                    report.send((key, Arc::new(vec![[0; 2]; n]), vec![], generation)).unwrap();
                }
            };
            let mut bakes = 0;
            for frame in 0..32 {
                picture(&mut p, 34, f64::from(frame) * dt);
                bakes += p.counts.baked;
                if p.settled.is_some() { break; }
            }
            eprintln!("cold view at dt={dt}: {bakes} bakes in {} frames", p.frames);
            assert_eq!(p.counts.copies_by_level, [5, 1, 12, 0]);
            assert!(p.keep(Some(&source), &view, size, look, limits(34)));
            // VINE-CHURN: settling baked the second middle mesh, and it waits as a spare
            // (taken back at once by the cap below). Dropped, as past the spares' bound:
            let spares: Vec<_> = p.spare.keys().copied().collect();
            assert!(!spares.is_empty());
            for at in spares { p.drop_spare(at); }
            // One more quad buys a second middle mesh. Its old coarse mesh shows
            // while the bake is in flight. The new mesh must win once it lands.
            picture(&mut p, 35, 8.);
            assert_eq!(p.counts.copies_by_level, [5, 1, 12, 0]);
            picture(&mut p, 35, 8. + dt);
            assert_eq!(p.counts.copies_by_level, [5, 2, 11, 0]);
            assert!(p.keep(Some(&source), &view, size, look, limits(35)));
            p.frame(Some(&source), &away, size, look, 9., limits(35), |_, _| unreachable!());
            // Nothing ready; the prices kept are those of the spares (VINE-CHURN).
            let spare = |k: &Key| p.spare.get(&(k.0, k.2)).is_some_and(|s| s.rev == k.1);
            assert!(p.ready.is_empty() && p.costs.keys().all(spare) && p.bounds.keys().all(spare));
            assert_eq!(p.costs.len(), p.spare.len());
        }
    }

    /// VINE-GRID: a quad cap the finest levels overrun goes to the nearest copies first, but
    /// no copy further down is left as its plain mark (the whole-voxel cube at a wall's foot)
    /// while the coarsest fine level of every copy fits; when even those overrun it, the
    /// nearest still win.
    #[test]
    fn a_binding_quad_cap_coarsens_later_copies_before_leaving_any_plain() {
        let source = Arc::new(empty_source(Config::default()));
        let key = |level| ([0; 3], 1, level);
        let fill = |p: &mut Presenter| {
            // Finest 4 quads, then 2, then 1: three copies want 12 at the finest, 3 at the coarsest.
            for (l, n) in [(0, 4), (1, 2), (2, 1)] {
                p.ready.insert(key(l), Arc::new(vec![[0; 2]; n]));
                p.costs.insert(key(l), n);
            }
        };
        let three = || vec![copy(0, None), copy(1, None), copy(2, None)];
        let cap = 8;
        let mut p = Presenter::default();
        fill(&mut p);
        let draws = p.admit(&source, three(), cap, 1 << 20, |_, _| (true, 0));
        assert_eq!(draws.len(), 3, "a copy was left plain though every coarsest level fits under {cap}");
        assert_eq!(draws[0].layers[0].as_ref().unwrap().len(), 4, "the nearest copy keeps its finest level");
        assert!(p.counts.submitted_quads <= cap);
        assert_eq!(p.counts.copies_by_level[3], 0);
        // Coarsest levels of 3 over a cap of 2: nothing is held back, the nearest is drawn.
        let mut p = Presenter::default();
        fill(&mut p);
        let draws = p.admit(&source, three(), 2, 1 << 20, |_, _| (true, 0));
        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].origin, copy(0, None).origin);
        assert!(p.counts.submitted_quads <= 2);
    }

    #[test]
    fn superseding_a_staged_vine_level_releases_its_bytes_after_the_frame() {
        let source = Arc::new(empty_source(Config::default()));
        let mut presenter = Presenter::default();
        let old = Arc::new(vec![[0, 0]]);
        let staged = Arc::new(vec![[1, 0]; 2]);
        let replacement = Arc::new(vec![[2, 0]; 2]);
        let put = |presenter: &mut Presenter, rev, level, faces: &Faces| {
            let key = ([0; 3], rev, level);
            presenter.costs.insert(key, faces.len());
            presenter.ready.insert(key, faces.clone());
        };
        put(&mut presenter, 1, 0, &old);
        presenter.admit(&source, vec![copy(0, None)], 3, 24, |_, _| (true, 8));
        put(&mut presenter, 2, 1, &staged);

        for sent in [8, 0] {
            presenter.counts = Counts::default();
            let changed = Visible { rev: 2, a: 1, ..copy(0, None) };
            let draws = presenter.admit(&source, vec![changed], 3, 24, |faces, _| {
                if Arc::ptr_eq(faces, &old) { (true, 0) } else { (false, sent) }
            });
            assert!(Arc::ptr_eq(draws[0].layers[0].as_ref().unwrap(), &old));
            assert_eq!((presenter.counts.submitted_quads, presenter.counts.resident_bytes), (1, 24));
        }

        put(&mut presenter, 2, 2, &replacement);
        for (complete, expected, quads, bytes) in [(false, &old, 1, 8), (true, &replacement, 2, 16)] {
            presenter.counts = Counts::default();
            let changed = Visible { rev: 2, a: 2, ..copy(0, None) };
            let draws = presenter.admit(&source, vec![changed], 3, 24, |faces, _| {
                if Arc::ptr_eq(faces, &old) { (true, 0) } else {
                    assert!(Arc::ptr_eq(faces, &replacement));
                    (complete, if complete { 16 } else { 0 })
                }
            });
            assert!(Arc::ptr_eq(draws[0].layers[0].as_ref().unwrap(), expected));
            assert_eq!((presenter.counts.submitted_quads, presenter.counts.resident_bytes), (quads, bytes));
        }
        assert!(presenter.admit(&source, Vec::new(), 3, 24, |_, _| unreachable!()).is_empty());
        assert_eq!(presenter.counts.resident_bytes, 0);
        assert!(presenter.allocated.is_empty());
    }

    /// VINE-VRAM: the device's vine meshes gone (a core dropped by the fit, or the vines
    /// forgotten after a fault): the presenter starts afresh with the same bake workers. A bake
    /// asked before arrives afterwards and is never drawn; its key leaves the workers' in-flight
    /// set, so the brick is asked for again under the new generation and drawn once that bake
    /// arrives. Rejects a presenter that drops its workers, that draws a stale bake, or that
    /// never asks again for a brick whose bake was in flight.
    #[test]
    fn forgetting_the_device_keeps_the_workers_and_discards_earlier_bakes() {
        let c = Config { width: 32, height: 16, depth: 32, topology: Topology::Torus, ..Default::default() };
        let mut source = empty_source(c);
        source.set_brick([0; 3], Some(1));
        let source = Arc::new(source);
        let (report, done) = channel();
        let mut p = Presenter { threads: 1, ..Default::default() };
        p.worker = Some(Worker { work: Arc::default(), done });
        let work = p.worker.as_ref().unwrap().work.clone();
        let size = (320, 180);
        let view = CoreCamera::perspective([4., 4., 4.], 0., 5., 45., 12.).view(size);
        let look = LodLook { target_px: px_per_voxel(&view, size, [4.; 3]) * 0.125, ..Default::default() };
        let frame = |p: &mut Presenter| {
            p.frame(Some(&source), &view, size, look, 0., Some((1000, 1000)), |_, _| (true, 0));
            p.drawn_now()
        };
        assert!(frame(&mut p).is_empty(), "nothing baked yet: plain marks");
        // A worker takes the first bake asked (generation 0) ...
        let (key, _, asked_in) = {
            let mut q = work.0.lock().unwrap();
            let job = q.pending.pop_front().expect("a bake asked for");
            q.active.insert(job.0);
            job
        };
        assert_eq!(asked_in, 0);
        p.forget_device();
        assert!(p.worker.as_ref().is_some_and(|w| Arc::ptr_eq(&w.work, &work)), "the same bake workers");
        assert!(p.pending(), "a forgotten presenter owes the next frame its requests");
        // ... and answers after the forget.
        let faces = || Arc::new(vec![[0u32; 2]; 3]);
        report.send((key, faces(), Vec::new(), asked_in)).unwrap();
        assert!(frame(&mut p).is_empty(), "a bake asked before the forget is drawn");
        assert!(p.ready.is_empty(), "a bake asked before the forget is kept");
        {
            let q = work.0.lock().unwrap();
            assert!(!q.active.contains(&key), "the discarded bake's key stays in flight");
            assert!(q.pending.iter().any(|j| j.0 == key && j.2 == 1), "the brick is not asked for again under the new generation");
        }
        report.send((key, faces(), Vec::new(), 1)).unwrap();
        assert!(!frame(&mut p).is_empty(), "the bake asked again is drawn");
    }

    /// CORE-DROP: a forgotten device with no vines drawn fine (no source, or no caps: the fine
    /// vine off) owes nothing once a frame has run: the presenter may go quiet. Rejects a
    /// `forgotten` cleared only by a scan, which keeps a world without fine vines drawing on
    /// for ever after a core's drop.
    #[test]
    fn a_forgotten_presenter_with_no_vines_drawn_owes_nothing_after_a_frame() {
        let size = (320, 180);
        let view = CoreCamera::perspective([4., 4., 4.], 0., 5., 45., 12.).view(size);
        let source = Arc::new(empty_source(Config { width: 32, height: 16, depth: 32, topology: Topology::Torus, ..Default::default() }));
        for (src, limits) in [(None, Some((1000, 1000))), (Some(&source), None), (None, None)] {
            let mut p = Presenter::default();
            p.forget_device();
            assert!(p.pending(), "fixture: a forgotten presenter owes the next frame");
            let picked = p.frame(src, &view, size, LodLook::default(), 0., limits, |_, _| (true, 0));
            assert!(picked.changes.is_empty() && picked.released.is_empty());
            assert!(!p.pending(), "no vines drawn fine (source {}, caps {limits:?}): nothing owed", src.is_some());
        }
    }

    /// PRESENTER-LEAN: a settled choice asked again with the same inputs keeps its copies and
    /// scans nothing; a moved camera, another world version (a new source), a frame still
    /// waiting for a bake, or a fade in progress choose again.
    #[test]
    fn a_still_settled_frame_keeps_its_copies_and_a_change_scans_again() {
        let c = Config { width: 32, height: 16, depth: 32, topology: Topology::Torus, ..Default::default() };
        let built = |rev| {
            let mut s = empty_source(c.clone());
            s.set_brick([0; 3], Some(rev));
            Arc::new(s)
        };
        let source = built(1);
        let size = (320, 180);
        let view = CoreCamera::perspective([4., 4., 4.], 0., 5., 45., 12.).view(size);
        let look = LodLook { target_px: px_per_voxel(&view, size, [4.; 3]) * 0.125, ..Default::default() };
        let mut p = Presenter::default();
        for l in 0..3 {
            p.ready.insert(([0; 3], 1, l), Arc::new(vec![[l as u32, 0]]));
            p.costs.insert(([0; 3], 1, l), 1);
        }
        let limits = Some((1000, 1000));
        p.frame(Some(&source), &view, size, look, 0., limits, |_, _| (true, 0));
        assert!(!p.drawn_now().is_empty() && !p.pending());
        assert!(p.counts.scanned > 0, "the first frame tests the visible bricks");
        // The same inputs a moment later: kept, nothing scanned.
        assert!(p.keep(Some(&source), &view, size, look, limits));
        assert_eq!(p.counts.scanned, 0);
        // A camera move, another world version or other caps: chosen again.
        let moved = CoreCamera::perspective([4., 4., 4.], 10., 5., 45., 12.).view(size);
        assert!(!p.keep(Some(&source), &moved, size, look, limits));
        assert!(!p.keep(Some(&built(1)), &view, size, look, limits), "a new source is a new world version");
        assert!(!p.keep(Some(&source), &view, size, look, Some((999, 1000))));
        assert!(!p.keep(None, &view, size, look, limits));
        // A frame drawn from the moved camera is settled for that camera only.
        p.frame(Some(&source), &moved, size, look, 1., limits, |_, _| (true, 0));
        assert!(p.keep(Some(&source), &moved, size, look, limits));
        assert!(!p.keep(Some(&source), &view, size, look, limits));
        // Waiting for a bake (nothing ready for the new revision): never settled.
        let next = built(2);
        let mut q = Presenter::default();
        q.frame(Some(&next), &view, size, look, 0., limits, |_, _| (true, 0));
        assert!(q.pending() && !q.keep(Some(&next), &view, size, look, limits));
        // A level change fading (a coarser aim moves the near brick two levels): never settled
        // until its fade ends.
        let coarse = LodLook { target_px: look.target_px * 4., ..look };
        p.frame(Some(&source), &view, size, look, 2., limits, |_, _| (true, 0));
        p.frame(Some(&source), &view, size, coarse, 2.01, limits, |_, _| (true, 0));
        assert!(p.counts.fading > 0, "the coarser aim changes the brick's level");
        assert!(!p.keep(Some(&source), &view, size, coarse, limits), "a fade in progress is drawn every frame");
        p.frame(Some(&source), &view, size, coarse, 2.01 + f64::from(look.fade_s) + 0.01, limits, |_, _| (true, 0));
        assert!(p.keep(Some(&source), &view, size, coarse, limits), "settled once the fade is over");
    }

    /// VINE-PICK: a field of `n x n` vine bricks on the ground of a torus `8n` wide, at
    /// revision 1, and every level of each baked (one quad, its level in the first word).
    /// VINE-PREP: a perspective view from `eye`, looking along `yaw` and down `pitch`.
    fn eye_view(eye: [f32; 3], yaw: f32, pitch: f32, size: (u32, u32)) -> CoreView {
        let (y, p) = (yaw.to_radians(), pitch.to_radians());
        let f = [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
        let view = CoreCamera {
            focus: std::array::from_fn(|i| eye[i] + f[i] * 30.),
            yaw_deg: yaw,
            pitch_deg: pitch,
            zoom: 30.,
            projection: cubarium_gpu::wgpu_backend::render_core::Projection::Perspective { fov_y_deg: 60. },
            slice: None,
        }.view(size);
        // Only the first lap of the world in reach.
        CoreView { haze_full: 60., ..view }
    }

    /// VINE-PREP: a mesh of `per_side[k]` quads of side `k`, grouped by side; its meshes ready
    /// in `p` at every level for brick `b` (revision 1), as a bake's answer leaves them.
    fn stock_sided(p: &mut Presenter, b: Cell, per_side: [u32; 6]) {
        for l in 0..3u8 {
            let faces: Vec<[u32; 2]> = (0..6u32).flat_map(|k| (0..per_side[k as usize]).map(move |i| [i | k << 18 | u32::from(l) << 21, 0])).collect();
            let k = (b, 1, l);
            p.bounds.insert(k, side_bounds(&faces).expect("grouped by side"));
            p.costs.insert(k, faces.len());
            p.ready.insert(k, Arc::new(faces));
        }
    }

    #[test]
    fn a_cut_lap_can_fit_from_the_other_side_and_share_the_first_laps_bytes() {
        let source = Arc::new(empty_source(Config::default()));
        let mut p = Presenter::default();
        stock_sided(&mut p, [0; 3], [1, 0, 3, 0, 0, 0]); // -z costs 1, +z costs 3.
        let mesh = ([0; 3], 1, WORLD - 1);
        // Both laps face +z at first. Moving between them brings the cut lap's
        // single -z quad into view. Once both fit, reverse priority and reuse both.
        for (eye_z, reuse, admitted, quads, holders) in [(48., false, 2, 3, 1), (16., true, 1, 4, 2), (16., true, 0, 4, 2)] {
            let view = eye_view([4., 4., eye_z], 0., 0., (320, 180));
            let mut pass = Pass { quads: 0, bytes: 0, qcap: 4, bcap: 32, window: 1, requests: Vec::new(),
                requested: FxHashSet::default(), reset: false, demoted: false, reserve: 0, sides: Sides::of(&view) };
            let mut visible: Vec<_> = [0, 1].map(|lap|
                Visible { a: WORLD - 1, dirty: false, ..copy(lap, None) }).into();
            if admitted == 0 { visible.reverse(); }
            p.counts = Counts::default();
            p.price_copies(&mut visible, pass.sides, true);
            let mut out = Picked::default();
            p.admit_all(&source, visible, reuse, &mut pass, &mut |_, _| (true, 0), &mut out);
            p.let_go(&mut out);
            assert_eq!((p.counts.admitted, pass.quads, pass.bytes), (admitted, quads, 32));
            assert_eq!(p.charged[&mesh], (holders, 32));
            assert_eq!(p.outcomes[&([0; 3], (0, 0))].quads, 3);
            assert_eq!(p.outcomes[&([0; 3], (0, 1))].quads, quads - 3);
        }
    }

    /// VINE-PREP: the quad cap counts the quads a copy submits, those of the sides that can
    /// face the eye: worked by hand for an eye beyond the brick's planes on every axis (+x,
    /// +y and -z face it). A cap that holds those sides' quads, and not the whole mesh, keeps
    /// the finest level, cutting nothing.
    #[test]
    fn the_quad_cap_counts_only_the_sides_a_copy_submits() {
        let c = Config { width: 256, height: 32, depth: 256, topology: Topology::Torus, ..Default::default() };
        let mut source = empty_source(c);
        source.set_brick([1, 0, 1], Some(1));
        let source = Arc::new(source);
        let size = (320, 180);
        // The brick spans 8..16 on x and z, 0..8 on y; the eye is past +x and +y and before -z.
        let view = eye_view([20.5, 14.5, 4.5], -60., 35., size);
        let per_side = [1, 2, 3, 4, 5, 6];
        let look = LodLook { target_px: px_per_voxel(&view, size, [12., 4., 12.]) * 0.125, ..Default::default() };
        // -z (0), +y (1) and +x (4).
        let facing = per_side[0] + per_side[1] + per_side[4];
        for cap in [facing, facing - 1] {
            let mut p = Presenter::default();
            stock_sided(&mut p, [1, 0, 1], per_side);
            p.frame(Some(&source), &view, size, look, 0., Some((cap, 1 << 20)), |_, _| (true, 0));
            let drawn = p.drawn_now();
            if cap == facing {
                assert_eq!(drawn.len(), 1);
                assert_eq!(drawn[0].sides, 1 << 0 | 1 << 1 | 1 << 4);
                assert_eq!(p.counts.submitted_quads, u64::from(facing));
                assert_eq!((p.counts.copies_by_level[0], p.counts.demoted), (1, 0), "the finest level fits the cap");
            } else {
                assert!(p.counts.demoted > 0 && p.counts.copies_by_level[0] == 0, "one quad short of its sides: cut");
            }
        }
    }

    /// VINE-PREP: the eye crossing a brick's planes changes the sides its copy draws, picture
    /// by picture as a presenter that admits everything afresh (and the sides worked by
    /// hand: +x faces only once the eye is past the brick's low x plane, -x until it is past
    /// the high one); a still eye admits nothing again.
    #[test]
    fn crossing_a_brick_plane_changes_its_sides_as_a_fresh_admission_does() {
        let c = Config { width: 256, height: 32, depth: 256, topology: Topology::Torus, ..Default::default() };
        let mut source = empty_source(c);
        source.set_brick([2, 0, 2], Some(1));
        let source = Arc::new(source);
        let size = (320, 180);
        let per_side = [3, 3, 3, 3, 3, 3];
        let look = LodLook { target_px: 0.5, ..Default::default() };
        let (mut a, mut r) = (Presenter::default(), Presenter::default());
        stock_sided(&mut a, [2, 0, 2], per_side);
        stock_sided(&mut r, [2, 0, 2], per_side);
        let mut seen = std::collections::BTreeSet::new();
        for i in 0..40 {
            // The eye slides along x from 10 to 30 over the brick (x 16..24), 12 above it.
            let x = 10.25 + 0.5 * i as f32;
            let view = eye_view([x, 20., 2.], 0., 50., size);
            a.frame(Some(&source), &view, size, look, f64::from(i), Some((1000, 1 << 20)), |_, _| (true, 0));
            r.reference = None;
            r.frame(Some(&source), &view, size, look, f64::from(i), Some((1000, 1 << 20)), |_, _| (true, 0));
            let (da, dr) = (a.drawn_now(), r.drawn_now());
            assert_eq!(da.len(), 1, "x {x}");
            assert_eq!((da[0].sides, a.counts.submitted_quads), (dr[0].sides, r.counts.submitted_quads), "x {x}");
            let by_hand = 1 << 0 | 1 << 1 | u8::from(x > 16.) << 4 | u8::from(x < 24.) << 3;
            assert_eq!(da[0].sides, by_hand, "x {x}");
            seen.insert(da[0].sides);
        }
        assert_eq!(seen.len(), 3, "the walk crosses both x planes");
        // The same picture again: nothing admitted.
        let view = eye_view([29.75, 20., 2.], 0., 50., size);
        a.frame(Some(&source), &view, size, look, 41., Some((1000, 1 << 20)), |_, _| (true, 0));
        a.frame(Some(&source), &view, size, look, 42., Some((1000, 1 << 20)), |_, _| (true, 0));
        assert_eq!((a.counts.admitted, a.counts.full), (0, 0));
    }

    /// VINE-PREP: a still picture under a binding quad cap is a fixed point: once the copies
    /// are admitted (the cap cutting most of them), the same view again admits nothing and
    /// draws what a fresh whole admission draws. Before, each cut copy was owed an admission
    /// every picture, and owing one under a binding cap admitted everything again.
    #[test]
    fn a_still_picture_under_a_binding_cap_admits_nothing_again() {
        let (source, meshes) = field(6);
        let size = (320, 180);
        let view = camera(20., 0., size);
        let look = LodLook { target_px: px_per_voxel(&view, size, [20., 0., 24.]) * 0.125 * 2., ..Default::default() };
        let limits = Some((5, 1 << 30));
        let (mut a, mut r) = (Presenter::default(), Presenter::default());
        for (i, now) in [0., 0.5, 1.0, 1.5].into_iter().enumerate() {
            stock(&mut a, &meshes);
            stock(&mut r, &meshes);
            a.frame(Some(&source), &view, size, look, now, limits, |_, _| (true, 0));
            r.reference = None;
            r.frame(Some(&source), &view, size, look, now, limits, |_, _| (true, 0));
            assert!(a.counts.demoted > 0, "the cap binds");
            assert_eq!(picture(&a), picture(&r), "picture {i}");
            if i > 0 {
                assert_eq!((a.counts.admitted, a.counts.full), (0, 0), "picture {i}: a still binding cap admits again");
            }
        }
    }

    fn field(n: i32) -> (Arc<Source>, Vec<(Key, Faces)>) {
        let c = Config { width: (8 * n) as u32, height: 16, depth: (8 * n) as u32, topology: Topology::Torus, ..Default::default() };
        let mut source = empty_source(c);
        let mut meshes = Vec::new();
        for x in 0..n {
            for z in 0..n {
                source.set_brick([x, 0, z], Some(1));
                for l in 0..3u8 {
                    meshes.push((([x, 0, z], 1, l), Arc::new(vec![[u32::from(l), 0]])));
                }
            }
        }
        (Arc::new(source), meshes)
    }

    /// Every mesh in `meshes` ready in `p` (the same one when it is still there).
    fn stock(p: &mut Presenter, meshes: &[(Key, Faces)]) {
        for (k, f) in meshes {
            p.ready.entry(*k).or_insert_with(|| f.clone());
            p.costs.insert(*k, f.len());
        }
    }

    /// What is drawn, comparable between presenters given the same meshes.
    fn picture(p: &Presenter) -> Vec<(Cell, (i32, i32), [usize; 2], u32, bool)> {
        let mut v: Vec<_> = p.drawn_now().into_iter().map(|d| (d.origin, d.lap,
            d.layers.each_ref().map(|l| l.as_ref().map_or(0, |f| Arc::as_ptr(f) as usize)),
            d.weight_b.to_bits(), d.ranges.is_some())).collect();
        v.sort_unstable();
        v
    }

    fn camera(yaw: f32, x: f32, size: (u32, u32)) -> CoreView {
        CoreCamera::perspective([20. + x, 0., 24.], yaw, 45., 45., 40.).view(size)
    }

    /// VINE-PICK: a camera orbiting and drifting in steps, with levels changing and fading on
    /// the way and copies entering and leaving view: the pick that tests only what may have
    /// changed draws, frame after frame, exactly what testing and admitting everything every
    /// frame (as before) draws; at a slow turn (a few degrees a second at 60 frames a second)
    /// it tests a small share of the bricks. Rejects a margin that is not safe (a copy that
    /// should have entered, left or changed level is missed) and an incremental admission that
    /// differs from the whole one.
    #[test]
    fn testing_only_what_may_have_changed_draws_what_testing_everything_draws() {
        let (source, meshes) = field(12);
        let size = (320, 180);
        let look = LodLook { target_px: px_per_voxel(&camera(0., 0., size), size, [20., 0., 24.]) * 0.125 * 2., ..Default::default() };
        let limits = Some((1 << 20, 1 << 30));
        // Degrees and voxels a frame: (bricks tested, bricks there, copies fading, frames
        // whose picture changed).
        let walk = |turn: f32, drift: f32| {
            let (mut a, mut r) = (Presenter::default(), Presenter::default());
            let (mut tested, mut everything, mut fades, mut moves) = (0, 0, 0, 0);
            let mut last = Vec::new();
            for i in 0..160 {
                let view = camera(i as f32 * turn, i as f32 * drift, size);
                let now = f64::from(i) * 0.05;
                stock(&mut a, &meshes);
                stock(&mut r, &meshes);
                a.frame(Some(&source), &view, size, look, now, limits, |_, _| (true, 0));
                r.reference = None;
                r.frame(Some(&source), &view, size, look, now, limits, |_, _| (true, 0));
                assert_eq!(picture(&a), picture(&r), "frame {i} turning {turn}");
                assert_eq!(a.counts.copies_by_level, r.counts.copies_by_level, "frame {i} turning {turn}");
                assert_eq!(a.counts.submitted_quads, r.counts.submitted_quads, "frame {i} turning {turn}");
                if i > 0 {
                    tested += a.counts.scanned;
                    everything += r.counts.scanned;
                }
                fades += r.counts.fading;
                let now_drawn = picture(&r);
                moves += usize::from(now_drawn != last);
                last = now_drawn;
            }
            (tested, everything, fades, moves)
        };
        let (_, _, fades, moves) = walk(0.6, 0.15);
        assert!(fades > 0 && moves > 20, "the fast walk changes levels ({fades}) and copies ({moves})");
        let (tested, everything, fades, moves) = walk(0.1, 0.03);
        assert!(fades > 0 && moves > 5, "the slow walk changes levels ({fades}) and copies ({moves})");
        assert!(tested * 5 < everything, "tested {tested} bricks of {everything}");
    }

    /// VINE-ASIDE: **a pick made with a guard draws every copy that a camera within the guard
    /// sees**, and its incremental tests (the watch's margins taken with the guard) draw what
    /// testing everything with the guard draws. Every brick asks for detail (a tiny pixel
    /// aim), so a copy seen is a copy drawn. Rejects a guard that misses a copy entering the
    /// view (an edge, a lap) and margins that hold a guarded decision too long.
    #[test]
    fn a_guarded_pick_draws_every_copy_a_camera_within_its_guard_sees() {
        let (source, meshes) = field(12);
        let size = (320, 180);
        let look = LodLook { target_px: 0.01, ..Default::default() };
        let limits = Some((1 << 20, 1 << 30));
        let guard = Guard { travel: 3.0, turn: 4f32.to_radians() };
        let copies = |p: &Presenter| -> FxHashSet<[i32; 3]> { p.drawn_now().into_iter().map(|d| d.origin).collect() };
        let (mut g, mut r) = (Presenter::default(), Presenter::default());
        g.set_guard(guard);
        r.set_guard(guard);
        let (mut checked, mut extra) = (0, 0);
        for i in 0..60 {
            let (yaw, x) = (i as f32 * 1.5, i as f32 * 0.2);
            let planned = camera(yaw, x, size);
            let now = f64::from(i) * 0.05;
            stock(&mut g, &meshes);
            stock(&mut r, &meshes);
            g.frame(Some(&source), &planned, size, look, now, limits, |_, _| (true, 0));
            r.reference = None;
            r.frame(Some(&source), &planned, size, look, now, limits, |_, _| (true, 0));
            assert_eq!(picture(&g), picture(&r), "frame {i}: the incremental guarded pick");
            let drawn = copies(&g);
            // Cameras turned and moved about the planned one; those inside the guard checked.
            for (dy, dx) in [(-3.5, 0.0), (3.5, 0.0), (-2.0, 0.6), (2.0, -0.6), (0.0, 1.0), (1.0, 1.0)] {
                let view = camera(yaw + dy, x + dx, size);
                if !guard_holds(&planned, &view, size, guard) { continue; }
                let mut e = Presenter::default();
                stock(&mut e, &meshes);
                e.frame(Some(&source), &view, size, look, now, limits, |_, _| (true, 0));
                let seen = copies(&e);
                let missing: Vec<_> = seen.difference(&drawn).collect();
                assert!(missing.is_empty(), "frame {i}, camera turned {dy} moved {dx}: {missing:?} seen but not drawn");
                checked += 1;
                extra += drawn.len() - seen.len();
            }
        }
        assert!(checked > 100, "{checked} cameras inside the guard checked");
        assert!(extra > 0, "the guard draws copies just out of view ({extra})");
        // A zero guard draws exactly its camera's copies.
        let view = camera(10., 1., size);
        let (mut z, mut e) = (Presenter::default(), Presenter::default());
        z.set_guard(Guard::default());
        stock(&mut z, &meshes);
        stock(&mut e, &meshes);
        z.frame(Some(&source), &view, size, look, 0., limits, |_, _| (true, 0));
        e.frame(Some(&source), &view, size, look, 0., limits, |_, _| (true, 0));
        assert_eq!(picture(&z), picture(&e));
    }

    /// A model failure between scan and upload drops the pending changes. After the
    /// core and presenter forget together, even an unchanged eye needs a full new set.
    #[test]
    fn an_abandoned_scan_rebuilds_the_draws_after_forgetting() {
        let (source, meshes) = field(6);
        let size = (320, 180);
        let view = camera(30., 0., size);
        let look = LodLook { target_px: 0.1, ..Default::default() };
        let limits = (1 << 20, 1 << 30);
        let mut p = Presenter::default();
        stock(&mut p, &meshes);
        p.frame(Some(&source), &view, size, look, 0., Some(limits), |_, _| (true, 0));
        let expected = picture(&p);
        assert!(!expected.is_empty());
        let moved = camera(60., 0., size);
        drop(p.scan(&source, &moved, size, look, 1., limits));
        p.forget_device();
        assert!(p.pending() && !p.keep(Some(&source), &view, size, look, Some(limits)));
        stock(&mut p, &meshes);
        let scanned = p.scan(&source, &view, size, look, 2., limits);
        assert!(p.drawn_now().is_empty());
        let out = p.finish(scanned, |_, _| (true, 0));
        assert_eq!(out.changes.len(), expected.len());
        assert!(out.released.is_empty());
        assert_eq!(picture(&p), expected);
    }

    /// VINE-PICK: a still camera over the same world version tests and admits nothing and
    /// changes nothing on the core.
    #[test]
    fn a_still_camera_on_the_same_version_tests_nothing() {
        let (source, meshes) = field(8);
        let size = (320, 180);
        let view = camera(30., 0., size);
        let look = LodLook { target_px: 1.0, ..Default::default() };
        let limits = Some((1 << 20, 1 << 30));
        let mut p = Presenter::default();
        stock(&mut p, &meshes);
        p.frame(Some(&source), &view, size, look, 0., limits, |_, _| (true, 0));
        assert!(p.counts.scanned > 0 && !p.drawn_now().is_empty() && !p.pending());
        let out = p.frame(Some(&source), &view, size, look, 1., limits, |_, _| (true, 0));
        assert_eq!((p.counts.scanned, p.counts.admitted, p.counts.full), (0, 0, 0));
        assert!(out.changes.is_empty() && out.released.is_empty());
    }

    /// VINE-PICK: a new world version whose change log names one brick admits that brick's
    /// copies alone and changes only their draws; a version past a gap in the log tests and
    /// admits everything again.
    #[test]
    fn a_version_admits_only_the_bricks_its_log_names() {
        let (field_source, mut meshes) = field(8);
        let mut first = (*field_source).clone();
        first.revision = 1;
        first.changes.push_back((1, Arc::new(Vec::new())));
        let first = Arc::new(first);
        let size = (320, 180);
        let view = camera(30., 0., size);
        let look = LodLook { target_px: 1.0, ..Default::default() };
        let limits = Some((1 << 20, 1 << 30));
        let mut p = Presenter::default();
        stock(&mut p, &meshes);
        p.frame(Some(&first), &view, size, look, 0., limits, |_, _| (true, 0));
        let brick = [3, 0, 3];
        let copies = p.drawn_now().iter().filter(|d| d.origin[1] == 0 && d.origin[0].rem_euclid(64) == 24 && d.origin[2].rem_euclid(64) == 24).count();
        assert!(copies > 0, "the changed brick is drawn");
        let mut next = (*first).clone();
        next.set_brick(brick, Some(2));
        next.revision = 2;
        next.changes.push_back((2, Arc::new(vec![brick])));
        for l in 0..3u8 {
            meshes.push(((brick, 2, l), Arc::new(vec![[u32::from(l) + 10, 0]])));
        }
        stock(&mut p, &meshes);
        let out = p.frame(Some(&Arc::new(next.clone())), &view, size, look, 1., limits, |_, _| (true, 0));
        assert_eq!(p.counts.full, 0);
        let in_view = p.units.iter().filter(|(u, id)| matches!(u, Unit::Brick(b, _) if *b == brick) && p.nodes[**id as usize].visible).count();
        assert_eq!(p.counts.admitted as usize, in_view);
        assert_eq!(out.changes.len(), copies, "only the changed brick's copies are set again");
        assert!(out.changes.iter().all(|c| matches!(c, CopyChange::Set(d) if d.layers[0].as_ref().unwrap()[0][0] >= 10)));
        // A version past a gap in the log: everything again.
        let mut later = next;
        later.revision = 9;
        later.changes.clear();
        later.changes.push_back((9, Arc::new(Vec::new())));
        p.frame(Some(&Arc::new(later)), &view, size, look, 2., limits, |_, _| (true, 0));
        assert_eq!(p.counts.full, 4, "the log has a gap");
    }

    /// VINE-CHURN: a brick whose meshes leave the detailed set (a quad cap none fits) and come
    /// back (the cap restored) draws the very meshes it drew before and asks for no bake; one
    /// whose brick changed while it was out asks for bakes of the new revision and draws
    /// nothing of the old. Rejects a presenter that throws a mesh away when no copy keeps it
    /// (a returning copy bakes again), and one that hands back a mesh of an older revision.
    #[test]
    fn a_mesh_coming_back_is_taken_again_and_a_changed_brick_is_baked_again() {
        let c = Config { width: 32, height: 16, depth: 32, topology: Topology::Torus, ..Default::default() };
        let mut s = empty_source(c);
        s.set_brick([0; 3], Some(1));
        let one = Arc::new(s.clone());
        // The same world, the brick revised.
        s.set_brick([0; 3], Some(2));
        let two = Arc::new(s);
        let (report, done) = channel();
        let mut p = Presenter { threads: 1, ..Default::default() };
        p.worker = Some(Worker { work: Arc::default(), done });
        let work = p.worker.as_ref().unwrap().work.clone();
        let asked = || -> Vec<Job> { work.0.lock().unwrap().pending.drain(..).collect() };
        let size = (320, 180);
        let view = CoreCamera::perspective([4., 4., 4.], 0., 5., 45., 12.).view(size);
        let look = LodLook { target_px: px_per_voxel(&view, size, [4.; 3]) * 0.125, ..Default::default() };
        let frame = |p: &mut Presenter, source: &Arc<Source>, qcap: u32| {
            p.frame(Some(source), &view, size, look, 0., Some((qcap, 1 << 20)), |_, _| (true, 0));
            let mut meshes: Vec<usize> = p.drawn_now().iter()
                .flat_map(|d| d.layers.iter().flatten().map(|f| Arc::as_ptr(f) as usize)).collect();
            meshes.sort_unstable();
            meshes
        };
        assert!(frame(&mut p, &one, 1000).is_empty(), "nothing baked yet");
        let jobs = asked();
        assert!(!jobs.is_empty(), "the brick's levels asked for");
        for (k, _, generation) in jobs {
            report.send((k, Arc::new(vec![[u32::from(k.2), 0]; 3]), Vec::new(), generation)).unwrap();
        }
        let first = frame(&mut p, &one, 1000);
        assert!(!first.is_empty(), "the bakes drawn");
        assert!(frame(&mut p, &one, 0).is_empty(), "a cap no mesh fits leaves the brick plain");
        assert!(p.ready.is_empty() && !p.spare.is_empty(), "the meshes no copy keeps are spares");
        asked();
        assert_eq!(frame(&mut p, &one, 1000), first, "the same meshes come back");
        assert!(asked().is_empty(), "a mesh coming back is baked again");
        assert!(p.counts.reused > 0 && p.counts.baked == 0);
        // Out again; the brick changes meanwhile.
        frame(&mut p, &one, 0);
        assert!(frame(&mut p, &two, 1000).is_empty(), "a changed brick draws its old mesh");
        let jobs = asked();
        assert!(!jobs.is_empty() && jobs.iter().all(|(k, _, _)| k.1 == 2), "the new revision asked for");
        assert!(p.spare.is_empty(), "an old revision's mesh is still held");
    }

    /// VINE-CHURN: the spares hold at most [`SPARE_BYTES`]; past it the one let go longest ago
    /// leaves, its cost with it, and a spare taken back leaves the count of bytes held.
    #[test]
    fn the_spares_keep_to_their_bytes_and_drop_the_oldest_first() {
        let mut p = Presenter::default();
        let quads = SPARE_BYTES / 8 / 2;
        let mesh = |n: usize| Arc::new(vec![[0u32; 2]; n]);
        let keys: Vec<Key> = (0..3).map(|i| ([i, 0, 0], 1, 0)).collect();
        for &k in &keys {
            p.costs.insert(k, quads);
            p.put_spare(k, mesh(quads), Vec::new());
            p.trim_spares();
            assert!(p.spare_bytes <= SPARE_BYTES);
        }
        assert!(!p.spare.contains_key(&(keys[0].0, 0)) && p.spare.contains_key(&(keys[2].0, 0)), "the oldest leaves first");
        assert!(!p.costs.contains_key(&keys[0]) && p.costs.contains_key(&keys[2]), "a dropped spare's cost stays known");
        p.take_spare(keys[2]);
        assert!(p.ready.contains_key(&keys[2]) && !p.spare.contains_key(&(keys[2].0, 0)));
        assert_eq!(p.spare_bytes, p.spare.values().map(|s| s.bytes).sum::<usize>());
        assert_eq!(p.spare_order.len(), p.spare.len());
    }
}

/// VINE-PICK-TESTS: the independent test pass over the pick.
#[cfg(test)]
mod pick_tests;

/// PIC-TESTS: the independent pass on the sides the presenter gives its copies.
#[cfg(test)]
#[path = "draw_sides_indep_tests.rs"]
mod draw_sides_indep_tests;

/// VINE-ASIDE: the independent pass on the guard (superset law, fit refusal).
#[cfg(test)]
#[path = "draw_guard_indep_tests.rs"]
mod draw_guard_indep_tests;
