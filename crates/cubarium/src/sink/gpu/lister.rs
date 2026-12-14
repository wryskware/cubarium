//! VINE-ASIDE (FINE-ASIDE P2): **the lister**, one long-lived thread that keeps the vines'
//! choice of copies, so that no picture waits for that choice.
//!
//! In game terms: which latticevine copies are drawn at which detail is a list a worker
//! refreshes; each picture draws the newest list with its own camera. The pick is made for a
//! camera with a guard round it ([`draw::Guard`]: every copy any camera within it could see),
//! so a picture whose camera moved less than the guard since the pick shows no copy missing.
//!
//! - The thread is spawned from the presenter thread (the hosted picture thread), so it runs
//!   on the presenter's CPUs; it uses no pool of its own (the vine bakers are the presenter's,
//!   as before).
//! - Jobs go through one place per kind ([`Slots`]) under a mutex locked only to put or take
//!   one; a newer job of a kind takes the place of one not yet started (newest wins). Results
//!   come back on a channel the picture thread drains without waiting.
//! - Every device call stays on the picture thread: a vine job carries the core's vine mesh
//!   records lent out ([`VineUploadPlan`]) and comes back with the writes recorded in them;
//!   the picture applies one whole plan in the vines' fault scope. A job's records are lent
//!   until its plan comes back, so one vine job is out at a time.
//! - An epoch voids older plans: [`VineAside::bump`] on a forgotten device, discarded vines, a
//!   dropped core or a vine fault; a plan of an older epoch is dropped unapplied, and the
//!   lister's presenter forgets what it had uploaded when it sees the newer epoch.
//! - A lister that panics answers with a fault (its presenter made afresh); one that dies or
//!   answers no job for [`STALL`] is given up: a vine fault (the vines forgotten, plain marks
//!   meanwhile), and the sink chooses the vines on the picture thread from then on. No wait
//!   anywhere is unbounded; dropping the lister joins it within [`JOIN`].
//!
//! The fine models' lists (FINE-ASIDE P3) are the second kind of job. ASIDE-STALL: they run
//! on a lister of their own ([`Lister::spawn_fine`], the thread `fine-lister`, also spawned
//! from the presenter thread), so a vine job of any length never delays a fine job: one
//! shared thread let a 118 ms vine pick hold a fine list past the picture's bound.
use super::{SinkTarget, VoxelGpuSink};
use crate::voxel::vine_fine::{
    draw::{self, Counts, Guard, Picked, Presenter},
    live::Source,
};
use cubarium_gpu::{
    fine::LodLook,
    wgpu_backend::{
        memory::GpuFault,
        mesh_core::VineUploadPlan,
        render_core::{CoreLook, CoreView},
    },
};
use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// The longest a picture waits for a plan it cannot draw without (a cut, a resize, a load, the
/// first picture): about the slowest whole choice; past it the picture draws what it has.
pub const WAIT: Duration = Duration::from_millis(250);
/// A vine job unanswered this long: the lister is given up (a vine fault, never a hang).
pub const STALL: Duration = Duration::from_secs(3);
/// The longest dropping the lister waits for its thread to end; past it the thread is left.
pub const JOIN: Duration = Duration::from_secs(1);

/// VINE-ASIDE: **where the vines' copies are chosen**: on the picture thread for each picture
/// (`Sync`, today's, the tools' and captures'), or on the lister (`Aside`, the hosted free
/// camera's). `CUBARIUM_VINE_LISTS=sync|aside` overrides the caller's choice (timing A/B).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VineLists {
    #[default]
    Sync,
    Aside,
}

impl VineLists {
    /// `CUBARIUM_VINE_LISTS` (`sync` or `aside`) when set, else `asked`.
    pub fn resolve(asked: VineLists) -> VineLists {
        static ENV: std::sync::OnceLock<Option<VineLists>> = std::sync::OnceLock::new();
        let env = *ENV.get_or_init(|| match std::env::var("CUBARIUM_VINE_LISTS").ok().as_deref() {
            Some("sync") => Some(VineLists::Sync),
            Some("aside") => Some(VineLists::Aside),
            Some(other) => {
                eprintln!("cubarium: CUBARIUM_VINE_LISTS={other} is neither sync nor aside; ignored");
                None
            }
            None => None,
        });
        env.unwrap_or(asked)
    }

    pub fn name(self) -> &'static str {
        match self {
            VineLists::Sync => "sync",
            VineLists::Aside => "aside",
        }
    }
}

// --- the thread -------------------------------------------------------------------------------

/// A vine pick asked of the lister: the picture's camera and look, and the core's vine mesh
/// records lent for it (`uploads`, when the vines draw at all).
pub(crate) struct VineJob {
    pub epoch: u64,
    /// When the picture asked (the plan's age is measured from it).
    pub made_at: Instant,
    pub source: Option<Arc<Source>>,
    pub view: CoreView,
    pub size: (u32, u32),
    pub lod: LodLook,
    /// The presenter clock the levels fade on.
    pub now: f64,
    pub limits: Option<(u32, u32)>,
    pub guard: Guard,
    pub uploads: Option<VineUploadPlan>,
}

/// A finished vine pick: the copies that changed (`None`: kept, the last pick stands), the
/// lent records with this pick's writes, and the presenter's counts after it.
pub(crate) struct VinePlan {
    pub made_at: Instant,
    pub picked: Option<Picked>,
    pub uploads: Option<VineUploadPlan>,
    pub counts: Counts,
    pub frames: u64,
    pub pending: bool,
    /// Asked again for the same inputs, the pick would be kept ([`Presenter::settled`]).
    pub settled: bool,
    /// The lister's wall for the pick.
    pub elapsed: Duration,
}

/// What the lister hands back.
pub(crate) enum Done {
    /// A vine pick, or the panic that ended one (its message): the lister's presenter was
    /// made afresh, the lent records are gone.
    Vines { epoch: u64, plan: Result<VinePlan, String> },
}

/// The places jobs wait in, one a kind (newest wins in each).
#[derive(Default)]
struct Slots {
    vines: Option<VineJob>,
    /// FINE-ASIDE: a static fine list ([`super::fine_aside::FineJob`]).
    fine: Option<super::fine_aside::FineJob>,
    stop: bool,
}

struct Shared {
    slots: Mutex<Slots>,
    bell: Condvar,
}

fn lock(m: &Mutex<Slots>) -> MutexGuard<'_, Slots> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The lister thread is gone (it ended or was given up).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ListerGone;

/// A lister thread (the vines' [`Lister::spawn`], or the fine lists' [`Lister::spawn_fine`]);
/// it ends when the last handle goes ([`ListerCore`]'s drop) or when stopped.
#[derive(Clone)]
pub(crate) struct Lister {
    core: Arc<ListerCore>,
}

pub(crate) struct ListerCore {
    shared: Arc<Shared>,
    done: Mutex<mpsc::Receiver<Done>>,
    fine_done: Mutex<mpsc::Receiver<super::fine_aside::FineDone>>,
    /// Disconnected once the thread has ended (its sender dropped, also on a panic).
    exited: Mutex<mpsc::Receiver<()>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a vine job runs: the presenter's pick, or a test's stand-in.
pub(crate) type VineRun = Box<dyn FnMut(VineJob) -> VinePlan + Send>;

impl Lister {
    /// The lister with the vines' presenter (`workers` vine bakers), started from the calling
    /// thread, whose CPUs it keeps.
    pub fn spawn(workers: u32) -> std::io::Result<Lister> {
        Self::spawn_with(move || -> VineRun {
            let mut books = VineBooks::new(workers);
            Box::new(move |job| books.pick(job))
        })
    }

    /// The lister running `make()`'s jobs (made on the thread). A panicking run answers with a
    /// fault and is made afresh.
    pub fn spawn_with(make: impl Fn() -> VineRun + Send + 'static) -> std::io::Result<Lister> {
        Self::spawn_named("lister", Some(Box::new(make)))
    }

    /// ASIDE-STALL: **the fine lists' own lister** (the thread `fine-lister`), started from the
    /// calling thread, whose CPUs it keeps. It takes fine jobs only, so no vine job can hold
    /// one back.
    pub fn spawn_fine() -> std::io::Result<Lister> {
        Self::spawn_named("fine-lister", None)
    }

    fn spawn_named(name: &str, make: Option<Box<dyn Fn() -> VineRun + Send>>) -> std::io::Result<Lister> {
        let shared = Arc::new(Shared { slots: Mutex::new(Slots::default()), bell: Condvar::new() });
        let (report, done) = mpsc::channel();
        let (fine_report, fine_done) = mpsc::channel();
        let (exit, exited) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new().name(name.into()).spawn({
            let shared = shared.clone();
            move || {
                let _exit = exit;
                run(&shared, &report, &fine_report, make);
            }
        })?;
        Ok(Lister { core: Arc::new(ListerCore {
            shared, done: Mutex::new(done), fine_done: Mutex::new(fine_done), exited: Mutex::new(exited), thread: Mutex::new(Some(thread)),
        }) })
    }

    /// Put `job` in the vines' place; a job there not yet started is handed back (newest wins).
    pub fn put_vines(&self, job: VineJob) -> Option<VineJob> {
        let old = lock(&self.core.shared.slots).vines.replace(job);
        self.core.shared.bell.notify_all();
        old
    }

    /// The vine job not yet started, taken back.
    pub fn take_vines(&self) -> Option<VineJob> {
        lock(&self.core.shared.slots).vines.take()
    }

    /// FINE-ASIDE: put `job` in the fine lists' place; a job there not yet started is handed
    /// back (newest wins).
    pub fn put_fine(&self, job: super::fine_aside::FineJob) -> Option<super::fine_aside::FineJob> {
        let old = lock(&self.core.shared.slots).fine.replace(job);
        self.core.shared.bell.notify_all();
        old
    }

    /// FINE-ASIDE: the fine job not yet started, taken back.
    pub fn take_fine(&self) -> Option<super::fine_aside::FineJob> {
        lock(&self.core.shared.slots).fine.take()
    }

    /// FINE-ASIDE: the next fine answer, waiting at most `bound` (zero: what is in).
    pub fn fine_done(&self, bound: Duration) -> Result<Option<super::fine_aside::FineDone>, ListerGone> {
        let rx = locked(&self.core.fine_done);
        if bound.is_zero() {
            return match rx.try_recv() {
                Ok(d) => Ok(Some(d)),
                Err(mpsc::TryRecvError::Empty) => Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => Err(ListerGone),
            };
        }
        match rx.recv_timeout(bound) {
            Ok(d) => Ok(Some(d)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ListerGone),
        }
    }

    /// The next answer, if one is in.
    pub fn try_done(&self) -> Result<Option<Done>, ListerGone> {
        match locked(&self.core.done).try_recv() {
            Ok(d) => Ok(Some(d)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(ListerGone),
        }
    }

    /// The next answer, waiting at most `bound`.
    pub fn wait_done(&self, bound: Duration) -> Result<Option<Done>, ListerGone> {
        match locked(&self.core.done).recv_timeout(bound) {
            Ok(d) => Ok(Some(d)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ListerGone),
        }
    }

    /// Ask the thread to stop and wait for it at most `bound`: whether it ended (joined). A
    /// thread still busy past the bound is left to end on its own (it stops at its next look
    /// at the slots and touches nothing of the sink). Every handle's thread: it is shared.
    pub fn stop(&mut self, bound: Duration) -> bool {
        self.core.stop(bound)
    }
}

impl ListerCore {
    fn stop(&self, bound: Duration) -> bool {
        lock(&self.shared.slots).stop = true;
        self.shared.bell.notify_all();
        let Some(thread) = locked(&self.thread).take() else { return true };
        match locked(&self.exited).recv_timeout(bound) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                eprintln!("cubarium: the lister did not end within {} ms; left to end on its own", bound.as_millis());
                false
            }
            _ => {
                let _ = thread.join();
                true
            }
        }
    }
}

impl Drop for ListerCore {
    fn drop(&mut self) {
        self.stop(JOIN);
    }
}

fn run(shared: &Shared, report: &mpsc::Sender<Done>, fine_report: &mpsc::Sender<super::fine_aside::FineDone>, make: Option<Box<dyn Fn() -> VineRun + Send>>) {
    // The vines' run, on a vines' lister (a fine lister is never given a vine job: `None`).
    let mut vines = make.as_ref().map(|m| m());
    loop {
        // A thread takes one kind (ASIDE-STALL); a fine list first if both ever wait.
        let (job, fine) = {
            let slots = lock(&shared.slots);
            let mut slots = shared.bell.wait_while(slots, |s| !s.stop && s.vines.is_none() && s.fine.is_none())
                .unwrap_or_else(PoisonError::into_inner);
            if slots.stop {
                return;
            }
            match slots.fine.take() {
                Some(f) => (None, Some(f)),
                None => (slots.vines.take(), None),
            }
        };
        if let Some(fine) = fine {
            if fine_report.send(fine.run_caught()).is_err() {
                return;
            }
            continue;
        }
        let Some(job) = job else { continue };
        let (Some(run), Some(make)) = (vines.as_mut(), make.as_ref()) else { continue };
        let epoch = job.epoch;
        let plan = match std::panic::catch_unwind(AssertUnwindSafe(|| run(job))) {
            Ok(plan) => Ok(plan),
            Err(e) => {
                let why = e.downcast_ref::<&str>().map(|s| s.to_string())
                    .or_else(|| e.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "a panic".into());
                vines = Some(make());
                Err(why)
            }
        };
        if report.send(Done::Vines { epoch, plan }).is_err() {
            return;
        }
    }
}

/// The vines' books on the lister: the presenter and the epoch it last uploaded for.
struct VineBooks {
    presenter: Presenter,
    epoch: Option<u64>,
}

impl VineBooks {
    fn new(workers: u32) -> Self {
        Self { presenter: Presenter::with_workers(workers), epoch: None }
    }

    /// The pick for `job`, as the picture thread's path makes it ([`VoxelGpuSink::vine_frame`],
    /// [`VoxelGpuSink::upload_vines`]): a newer epoch first forgets what was uploaded; a settled
    /// pick asked again for the same inputs is kept.
    fn pick(&mut self, job: VineJob) -> VinePlan {
        let start = Instant::now();
        let VineJob { epoch, made_at, source, view, size, lod, now, limits, guard, mut uploads } = job;
        let p = &mut self.presenter;
        if self.epoch != Some(epoch) {
            if self.epoch.is_some() {
                p.forget_device();
            }
            self.epoch = Some(epoch);
        }
        p.set_guard(guard);
        let picked = if p.keep(source.as_ref(), &view, size, lod, limits) {
            None
        } else {
            Some(match (&source, limits, uploads.as_mut()) {
                (Some(source), Some(limits), Some(plan)) => {
                    let scan = p.scan(source, &view, size, lod, now, limits);
                    p.finish(scan, |faces, budget| plan.upload(faces, budget))
                }
                // No core meshes to upload into: as the core answers then.
                _ => p.frame(source.as_ref(), &view, size, lod, now, limits, |_, _| (false, 0)),
            })
        };
        VinePlan { made_at, picked, uploads, counts: p.counts, frames: p.frames, pending: p.pending(), settled: p.settled(), elapsed: start.elapsed() }
    }
}

// --- the picture thread's side ---------------------------------------------------------------

/// The guard's rule: the camera's recent speed (travel voxels a second, turn radians a second)
/// times the time a pick stays drawn (about two of the lister's round trips: [`FACTOR`] with a
/// half again to spare), rounded up to a floor times a power of two (so the guard, and with it
/// the whole test another guard asks of the presenter, changes seldom) and held. Up at once;
/// down after [`LOWER`] of asking less; zero once the camera has been still for [`STILL`] (a
/// still picture is the exact pick, today's).
pub const FACTOR: f64 = 3.0;
pub const FLOOR: (f64, f64) = (1.0, 0.5 * std::f64::consts::PI / 180.0);
pub const CAP: (f64, f64) = (512.0, 0.5);
pub const STILL: Duration = Duration::from_millis(250);
pub const LOWER: Duration = Duration::from_millis(500);
const HALF_LIFE_S: f64 = 0.25;

#[derive(Default)]
pub(crate) struct GuardTrack {
    last: Option<(CoreView, (u32, u32), Instant)>,
    speed: [f64; 2],
    still_since: Option<Instant>,
    lower_since: Option<Instant>,
    current: Guard,
    /// The lister's round trip, seconds (job asked to plan applied), smoothed.
    round_s: Option<f64>,
}

fn rounded(v: f64, floor: f64, cap: f64) -> f32 {
    let mut g = floor;
    while g < v && g < cap {
        g *= 2.0;
    }
    g.min(cap) as f32
}

impl GuardTrack {
    /// The guard for a pick asked with `view` at `at`.
    pub fn observe(&mut self, view: &CoreView, size: (u32, u32), at: Instant) -> Guard {
        let step = match self.last {
            Some((v, s, _)) if s == size => draw::view_step(&v, view, size),
            _ => None,
        };
        let dt = self.last.map_or(0.0, |(_, _, t)| at.saturating_duration_since(t).as_secs_f64());
        self.last = Some((*view, size, at));
        let Some((travel, turn)) = step else {
            // A cut or a new projection: not a motion (the picture asks for its own pick).
            self.speed = [0.0; 2];
            self.still_since = None;
            return self.current;
        };
        if dt > 0.0 {
            let keep = 0.5f64.powf(dt / HALF_LIFE_S);
            let dt = dt.max(1e-3);
            self.speed = [(travel / dt).max(self.speed[0] * keep), (turn / dt).max(self.speed[1] * keep)];
        }
        if travel > 0.0 || turn > 0.0 {
            self.still_since = None;
        } else if self.still_since.is_none() {
            self.still_since = Some(at);
        }
        let still = self.still_since.is_some_and(|s| at.saturating_duration_since(s) >= STILL)
            || self.speed == [0.0; 2];
        let demand = if still {
            Guard::default()
        } else {
            let span = FACTOR * self.round_s.unwrap_or(1.0 / 30.0);
            Guard { travel: rounded(self.speed[0] * span, FLOOR.0, CAP.0), turn: rounded(self.speed[1] * span, FLOOR.1, CAP.1) }
        };
        let c = self.current;
        if demand.is_zero() || demand.travel > c.travel || demand.turn > c.turn {
            // Still (the exact pick), or asking more: at once (asking more, never less).
            self.current = if demand.is_zero() { demand } else {
                Guard { travel: demand.travel.max(c.travel), turn: demand.turn.max(c.turn) }
            };
            self.lower_since = None;
        } else if demand != c {
            let since = *self.lower_since.get_or_insert(at);
            if at.saturating_duration_since(since) >= LOWER {
                self.current = demand;
                self.lower_since = None;
            }
        } else {
            self.lower_since = None;
        }
        self.current
    }

    /// A plan applied `age` after it was asked for.
    pub fn round_trip(&mut self, age: Duration) {
        let s = age.as_secs_f64().clamp(0.005, 0.25);
        self.round_s = Some(self.round_s.map_or(s, |r| 0.8 * r + 0.2 * s));
    }

    pub fn current(&self) -> Guard {
        self.current
    }

    /// CORE-DROP: **what the picks were drawn on is gone** (a render core made again, the
    /// vines forgotten, a fresh fine pass): the next picture asks a pick of its own, so the
    /// camera's travel across the gap, when nothing was drawn, is no motion. The guard starts
    /// at none (a still camera's next pick is exact at once, not after [`STILL`]); the lister's
    /// round trip is kept.
    pub fn restart(&mut self) {
        *self = GuardTrack { round_s: self.round_s, ..GuardTrack::default() };
    }
}

/// What a vine pick is asked for (a job's inputs, kept beside it and with the plan drawn).
#[derive(Clone)]
pub(crate) struct Ask {
    pub source: Option<Arc<Source>>,
    pub view: CoreView,
    pub size: (u32, u32),
    pub lod: LodLook,
    pub limits: Option<(u32, u32)>,
    pub now: f64,
    pub guard: Guard,
    pub at: Instant,
}

impl Ask {
    /// The same inputs (the same version of the vines, camera, size, look, caps and guard): a
    /// settled pick asked again for them is kept, so it need not be asked.
    pub fn same(&self, o: &Ask) -> bool {
        let source = match (&self.source, &o.source) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        source && self.view == o.view && self.size == o.size && self.lod == o.lod && self.limits == o.limits && self.guard == o.guard
    }

    /// Whether a picture asking `now` may draw the pick made for `self`: the same size, level
    /// look, caps and world (a newer version of it is drawn by the next pick), and its camera
    /// within this pick's guard.
    pub fn fits(&self, now: &Ask) -> bool {
        let world = match (&self.source, &now.source) {
            (None, None) => true,
            (Some(a), Some(b)) => draw::same_world(a, b),
            _ => false,
        };
        world && self.size == now.size && self.lod == now.lod && self.limits == now.limits
            && draw::guard_holds(&self.view, &now.view, now.size, self.guard)
    }
}

/// This picture's vine meter (the `free_submit` row).
#[derive(Clone, Copy, Debug, Default)]
pub struct AsideMeter {
    /// Applying plans on the picture thread (records restored, writes, copies set), ms.
    pub apply_ms: f64,
    /// The drawn pick's age: this picture's time since it was asked, ms.
    pub plan_age_ms: f64,
    /// The picture's wait for a pick it could not draw without, ms.
    pub wait_ms: f64,
    /// The picture asked for its own pick and waited (a cut, a resize, a load, the first).
    pub waited: bool,
    /// Plans of an older epoch dropped unapplied this picture.
    pub dropped: u32,
}

/// VINE-ASIDE: the picture thread's side of the lister's vine picks.
pub(crate) struct VineAside {
    workers: u32,
    lister: Option<Lister>,
    /// Bumped whenever what the core holds of the vines is gone: older plans are void.
    epoch: u64,
    /// The job out (its records lent), and what it asked for.
    flight: Option<Ask>,
    /// What the pick the core draws was asked for.
    drawn: Option<Ask>,
    pub guard: GuardTrack,
    /// The presenter's counts and frames as of the last plan applied, and whether it had work
    /// in progress (bakes, fades).
    pub counts: Counts,
    pub frames: u64,
    pub pending: bool,
    settled: bool,
    pub meter: AsideMeter,
    pub faults: u64,
}

/// Why the lister was given up.
pub(crate) enum Failed {
    Gone,
    Stalled,
}

impl VineAside {
    pub fn new(workers: u32) -> Self {
        Self {
            workers, lister: None, epoch: 0, flight: None, drawn: None, guard: GuardTrack::default(),
            counts: Counts::default(), frames: 0, pending: false, settled: false, meter: AsideMeter::default(), faults: 0,
        }
    }

    /// With a lister already made (a test's).
    #[cfg(test)]
    pub fn with_lister(lister: Lister) -> Self {
        Self { lister: Some(lister), ..Self::new(1) }
    }

    /// What the core holds of the vines is gone: every plan asked before is void, nothing is
    /// drawn from a pick, and the lister's presenter forgets its uploads with the next job.
    /// CORE-DROP: the camera's guard starts afresh ([`GuardTrack::restart`]).
    pub fn bump(&mut self) {
        self.epoch += 1;
        self.drawn = None;
        self.settled = false;
        self.guard.restart();
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn in_flight(&self) -> bool {
        self.flight.is_some()
    }

    fn lister(&mut self) -> std::io::Result<&Lister> {
        if self.lister.is_none() {
            self.lister = Some(Lister::spawn(self.workers)?);
        }
        Ok(self.lister.as_ref().unwrap())
    }

    /// Send `job`; `ask` is what it asked for. A job not yet started is handed back (its lent
    /// records are then the caller's).
    pub fn send(&mut self, job: VineJob, ask: Ask) -> std::io::Result<Option<VineJob>> {
        let old = self.lister()?.put_vines(job);
        self.flight = Some(ask);
        Ok(old)
    }

    /// The job out, taken back before the lister started it (its records with it).
    pub fn take_back(&mut self) -> Option<VineJob> {
        let job = self.lister.as_ref()?.take_vines()?;
        self.flight = None;
        Some(job)
    }

    /// The next answer for this epoch (waiting at most `bound`; zero: none). Answers of an
    /// older epoch are dropped unapplied (counted). `Err` when the lister is gone or stalled.
    pub fn receive(&mut self, bound: Duration) -> Result<Option<Result<(VinePlan, Ask), String>>, Failed> {
        let Some(lister) = self.lister.as_ref() else { return Ok(None) };
        let deadline = Instant::now() + bound;
        loop {
            // No job out (none sent, or an old epoch's answer just dropped): nothing is coming,
            // so take only what is already back.
            let left = if self.flight.is_none() { Duration::ZERO } else { deadline.saturating_duration_since(Instant::now()) };
            let got = if left.is_zero() { lister.try_done() } else { lister.wait_done(left) };
            let done = match got {
                Ok(Some(d)) => d,
                Ok(None) => {
                    if self.flight.as_ref().is_some_and(|f| f.at.elapsed() >= STALL) {
                        return Err(Failed::Stalled);
                    }
                    return Ok(None);
                }
                Err(ListerGone) => return Err(Failed::Gone),
            };
            let Done::Vines { epoch, plan } = done;
            // One vine job is out at a time: this answers it.
            let ask = self.flight.take();
            if epoch != self.epoch {
                self.meter.dropped += 1;
                continue;
            }
            return Ok(Some(match (plan, ask) {
                (Ok(plan), Some(ask)) => Ok((plan, ask)),
                (Ok(_), None) => Err("a vine plan nobody asked for".into()),
                (Err(why), _) => Err(why),
            }));
        }
    }

    /// The pick drawn now fits a picture asking `ask`.
    pub fn fits(&self, ask: &Ask) -> bool {
        self.drawn.as_ref().is_some_and(|d| d.fits(ask))
    }

    /// The job out was asked for a camera that fits `ask` (waiting for it is enough).
    pub fn flight_fits(&self, ask: &Ask) -> bool {
        self.flight.as_ref().is_some_and(|f| f.fits(ask))
    }

    /// A plan asked with `ask` is drawn from now on.
    pub fn drawn(&mut self, ask: Ask, plan: &VinePlan, at: Instant) {
        self.guard.round_trip(at.saturating_duration_since(plan.made_at));
        self.drawn = Some(ask);
        self.counts = plan.counts;
        self.frames = plan.frames;
        self.pending = plan.pending;
        self.settled = plan.settled;
    }

    /// A pick is owed: one out, the last one left work in progress, or the guard is not yet
    /// back to none (the exact pick of a camera at rest is still to come).
    pub fn owed(&self) -> bool {
        self.in_flight() || self.pending || !self.guard.current().is_zero()
    }

    /// Nothing to ask for `ask`: the pick drawn is settled and was asked with the same inputs.
    pub fn kept(&self, ask: &Ask) -> bool {
        self.settled && self.drawn.as_ref().is_some_and(|d| d.same(ask))
    }

    pub fn drawn_at(&self) -> Option<Instant> {
        self.drawn.as_ref().map(|d| d.at)
    }

    /// Give the lister up: its thread stopped (joined within [`JOIN`], else left), nothing of
    /// it drawn or awaited again.
    pub fn give_up(&mut self) {
        self.flight = None;
        self.drawn = None;
        self.settled = false;
        self.epoch += 1;
        if let Some(mut l) = self.lister.take() {
            l.stop(Duration::from_millis(50));
        }
    }
}

// --- the sink's vine picture with the lister --------------------------------------------------

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// VINE-ASIDE: where this sink chooses the vines' copies (`CUBARIUM_VINE_LISTS` overrides
    /// `asked`). A change forgets the vines on the core (plain marks until the next pick); a
    /// sink whose lister was given up stays on the picture thread.
    pub fn set_vine_lists(&mut self, asked: VineLists) {
        let want = VineLists::resolve(asked);
        let now = if self.vine_aside.is_some() { VineLists::Aside } else { VineLists::Sync };
        if want == now || (want == VineLists::Aside && self.vine_aside_failed) {
            return;
        }
        // Dropped first: a job out holds the core's records, forgotten next.
        self.vine_aside = None;
        self.discard_vines();
        if want == VineLists::Aside {
            self.vine_aside = Some(VineAside::new(self.vine_workers));
        }
    }

    /// Where the vines' copies are chosen now.
    pub fn vine_lists(&self) -> VineLists {
        if self.vine_aside.is_some() { VineLists::Aside } else { VineLists::Sync }
    }

    /// The vine presenter's frames and counts as of the last pick drawn, and whether it has
    /// work in progress.
    pub fn vine_state(&self) -> (u64, Counts, bool) {
        match &self.vine_aside {
            Some(a) => (a.frames, a.counts, a.owed()),
            None => (self.vine_presenter.frames, self.vine_presenter.counts, self.vine_presenter.pending()),
        }
    }

    /// VINE-ASIDE: this picture's vine meter (`None` on the picture thread's path), the guard
    /// drawn and the faults so far.
    pub fn vine_aside_meter(&self) -> Option<(AsideMeter, Guard, u64)> {
        self.vine_aside.as_ref().map(|a| (a.meter, a.guard.current(), a.faults))
    }

    /// VINE-ASIDE: **this picture's vines with the lister**: the newest pick applied (every
    /// device call here, in the vines' fault scope), then the next pick asked for this camera.
    /// A picture the drawn pick does not fit (a cut, a resize, a load, the first, or `exact`)
    /// asks for a pick of its own camera and waits for it, at most [`WAIT`]. A fault is handed
    /// back for the caller to charge to the fit, as the picture thread's path does; a lister
    /// that panicked, died or stalled is a vine fault of its own (the vines forgotten, said).
    pub(super) fn vines_aside(&mut self, view: &CoreView, size: (u32, u32), look: CoreLook, exact: bool) -> Option<GpuFault> {
        let at = Instant::now();
        let ask = self.vine_ask(view, size, look)?;
        if let Some(a) = &mut self.vine_aside {
            a.meter = AsideMeter::default();
        }
        let mut applied = false;
        // What has come back.
        match self.vine_receive(Duration::ZERO, &mut applied) {
            Ok(()) => {}
            Err(fault) => return fault,
        }
        let fits = |s: &Self| s.vine_aside.as_ref().is_some_and(|a| a.fits(&ask) && !exact);
        if !fits(self) {
            let wait_at = Instant::now();
            if let Some(a) = &mut self.vine_aside {
                a.meter.waited = true;
            }
            // The job out not yet started is asked again for this camera (its records reused);
            // one started that fits is waited for; any other is waited for and then asked again.
            let back = self.vine_aside.as_mut().and_then(VineAside::take_back);
            let flight_fits = self.vine_aside.as_ref().is_some_and(|a| a.flight_fits(&ask) && !exact);
            if back.is_none() && self.vine_aside.as_ref().is_some_and(VineAside::in_flight) {
                if let Err(fault) = self.vine_receive(WAIT, &mut applied) {
                    return fault;
                }
            }
            // A job of an older epoch lent records the core has since forgotten: not reused.
            let epoch = self.vine_aside.as_ref().map(VineAside::epoch);
            let mut lent = back.filter(|j| Some(j.epoch) == epoch).and_then(|j| j.uploads);
            if !(flight_fits && fits(self)) && !self.vine_aside.as_ref().is_some_and(VineAside::in_flight) {
                if let Err(fault) = self.vine_send(&ask, lent.take()) {
                    return fault;
                }
                if let Err(fault) = self.vine_receive(WAIT, &mut applied) {
                    return fault;
                }
            }
            // Records taken back but not sent again: home.
            if let Some(plan) = lent
                && let Some((core, _)) = self.core.as_mut()
                && !core.apply_vine_uploads(&self.gpu, plan)
            {
                self.discard_vines();
            }
            if let Some(a) = &mut self.vine_aside {
                a.meter.wait_ms = wait_at.elapsed().as_secs_f64() * 1e3;
            }
        }
        // The next pick, for this camera (none while the pick drawn is settled and asked the same:
        // the lister would keep it).
        if self.vine_aside.as_ref().is_some_and(|a| !a.in_flight() && !a.kept(&ask))
            && let Err(fault) = self.vine_send(&ask, None)
        {
            return fault;
        }
        let Some(a) = &mut self.vine_aside else { return None };
        if !applied {
            a.counts.idle();
            if let Some((core, _)) = self.core.as_mut() {
                core.idle_vine_meter();
            }
        }
        a.meter.plan_age_ms = a.drawn_at().map_or(0.0, |d| at.saturating_duration_since(d).as_secs_f64() * 1e3);
        None
    }

    /// This picture's ask, after the core's vine epoch is checked (its allocations gone: the
    /// picks before are void). `None` without a core or a lister.
    fn vine_ask(&mut self, view: &CoreView, size: (u32, u32), look: CoreLook) -> Option<Ask> {
        let (core, _) = self.core.as_mut()?;
        let aside = self.vine_aside.as_mut()?;
        let epoch = core.vine_epoch();
        if epoch != self.vine_epoch {
            if self.vine_epoch.is_some() {
                aside.bump();
            }
            self.vine_epoch = epoch;
        }
        let at = self.presenter_now.unwrap_or_else(Instant::now);
        let lod = LodLook { target_px: self.fine_config.target_px(size.1), ..Default::default() };
        let now = at.saturating_duration_since(self.opened).as_secs_f64();
        let limits = look.vine_limits.filter(|_| look.stamped && look.plan.amount == 0.);
        let view = core.vine_view(view, look);
        let guard = aside.guard.observe(&view, size, at);
        Some(Ask { source: self.packer.vine_source.clone(), view, size, lod, limits, now, guard, at: Instant::now() })
    }

    /// A job for `ask` sent, with the core's records lent (`lent`, or taken now). `Err`: the
    /// lister could not be made (a vine fault, the picture thread's path from now on).
    fn vine_send(&mut self, ask: &Ask, lent: Option<VineUploadPlan>) -> Result<(), Option<GpuFault>> {
        let Some((core, _)) = self.core.as_mut() else { return Ok(()) };
        let uploads = match (&ask.source, ask.limits) {
            (Some(_), Some(limits)) => lent.or_else(|| core.plan_vine_uploads(limits.1)),
            _ => {
                if let Some(plan) = lent
                    && !core.apply_vine_uploads(&self.gpu, plan)
                {
                    self.discard_vines();
                }
                None
            }
        };
        let Some(aside) = self.vine_aside.as_mut() else { return Ok(()) };
        let job = VineJob {
            epoch: aside.epoch(), made_at: ask.at, source: ask.source.clone(), view: ask.view, size: ask.size,
            lod: ask.lod, now: ask.now, limits: ask.limits, guard: ask.guard, uploads,
        };
        match aside.send(job, ask.clone()) {
            Ok(None) => Ok(()),
            Ok(Some(_)) => {
                // Never two out: the records of the one handed back are lost with it.
                self.discard_vines();
                Ok(())
            }
            Err(e) => {
                eprintln!("cubarium: the vine lister could not start ({e}); the vines are chosen on the picture thread");
                self.vine_given_up();
                Err(None)
            }
        }
    }

    /// Answers taken (waiting at most `bound` for the first) and the current epoch's applied.
    /// `Err` carries what the picture returns: a vine fault of the device (charged to the fit
    /// by the caller) or of the lister (`None`: said here, not charged).
    fn vine_receive(&mut self, bound: Duration, applied: &mut bool) -> Result<(), Option<GpuFault>> {
        let mut bound = bound;
        loop {
            let Some(aside) = self.vine_aside.as_mut() else { return Ok(()) };
            let got = aside.receive(bound);
            bound = Duration::ZERO;
            match got {
                Ok(None) => return Ok(()),
                Ok(Some(Ok((plan, ask)))) => {
                    if let Some(fault) = self.apply_vine_plan(plan, ask) {
                        return Err(Some(fault));
                    }
                    *applied = true;
                }
                Ok(Some(Err(why))) => {
                    eprintln!("cubarium: the vine lister failed a pick ({why}); the vines are forgotten and chosen again");
                    if let Some(a) = &mut self.vine_aside {
                        a.faults += 1;
                    }
                    self.discard_vines();
                    return Err(None);
                }
                Err(failed) => {
                    let why = match failed {
                        Failed::Gone => "its thread ended",
                        Failed::Stalled => "it answered no pick for 3 s",
                    };
                    eprintln!("cubarium: the vine lister was given up ({why}); the vines are chosen on the picture thread");
                    self.vine_given_up();
                    return Err(None);
                }
            }
        }
    }

    /// The lister given up for good: the vines forgotten (plain marks until the picture
    /// thread's presenter, made afresh, chooses them again).
    fn vine_given_up(&mut self) {
        if let Some(mut a) = self.vine_aside.take() {
            a.give_up();
        }
        self.vine_aside_failed = true;
        self.vine_presenter = crate::voxel::vine_fine::draw::Presenter::with_workers(self.vine_workers);
        self.discard_vines();
    }

    /// A plan of the current epoch applied on the core, in the vines' fault scope: the lent
    /// records restored with their writes, then the copies that changed.
    fn apply_vine_plan(&mut self, plan: VinePlan, ask: Ask) -> Option<GpuFault> {
        let at = Instant::now();
        let Some((core, _)) = self.core.as_mut() else { return None };
        let scope = self.gpu.fault_scope();
        let VinePlan { picked, uploads, elapsed, .. } = plan;
        if let Some(uploads) = uploads
            && !core.apply_vine_uploads(&self.gpu, uploads)
        {
            let fault = scope.end();
            self.discard_vines();
            return fault;
        }
        let set_at = Instant::now();
        let table = match picked {
            Some(p) => core.change_vine_draws(&self.gpu, p.changes, p.released),
            None => {
                core.idle_vine_meter();
                Ok(0)
            }
        };
        let set_ms = set_at.elapsed().as_secs_f32() * 1e3;
        let fault = scope.end();
        let table = match (fault, table) {
            (None, Ok(table)) => table,
            (Some(fault), _) | (None, Err(fault)) => {
                self.discard_vines();
                return Some(fault);
            }
        };
        let aside = self.vine_aside.as_mut()?;
        let peaks = (aside.counts.peak_total_bytes, aside.counts.peak_total_writes);
        let plan_view = VinePlan { picked: None, uploads: None, elapsed, ..plan };
        aside.drawn(ask, &plan_view, Instant::now());
        let c = &mut aside.counts;
        c.select_ms = elapsed.as_secs_f32() * 1e3;
        c.set_ms = set_ms;
        c.table_bytes = table;
        c.peak_total_bytes = peaks.0.max(c.peak_total_bytes).max(c.upload_bytes + table);
        c.peak_total_writes = peaks.1.max(c.peak_total_writes).max(c.upload_writes + u32::from(table != 0));
        aside.meter.apply_ms += at.elapsed().as_secs_f64() * 1e3;
        None
    }
}

#[cfg(test)]
#[path = "lister_tests.rs"]
mod tests;
