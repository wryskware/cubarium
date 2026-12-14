//! **FINE-ASIDE (P3): the static list made on another thread.**
//!
//! In game terms: which plants, cover bricks and buildings are drawn at which detail is a list
//! another thread (the cubarium sink's lister) refreshes for a guard region round the newest
//! camera; every picture installs the newest finished list, checks that its own camera lies
//! inside that list's guard, and draws it with its own camera. The animals and the drone (the
//! dynamic list) are still listed for each picture, for its poses.
//!
//! How the books travel: the static books ([`FineBooks`]) are lent with each job
//! ([`StaticTask`]) and come home with its answer ([`StaticAnswer`]), so one job is out at a
//! time and every device call stays on the picture thread: the lister records the writes
//! ([`Record`]), the picture applies them whole ([`FinePass::install`]'s order) before it draws.
//! Every answer of the pass's epoch is applied, in order (the books' row mirrors assume it);
//! only its list may be passed over. What the static instances are (plants, cover bricks,
//! buildings) is the owner's: a [`StaticStep`] it lends with the job, through a [`FineLink`].
//!
//! ASIDE-STALL: **a late list is not a fault.** A picture whose camera moved only a little
//! past the newest list's guard ([`late_fits`]: within [`SLACK`] times the guard, at least
//! [`SLACK_FLOOR`], the same size, level look, switches, epoch, projection and sun map
//! window) draws that list at once (`stale`, counted), its plants, cover and buildings still
//! drawn; the newer list is installed when it comes. Anything else (a cut, a resize, a
//! projection, look, switch or epoch change, the first picture, another sun map window) takes
//! the books home (the job out taken back, or waited for as long as it takes, up to
//! [`STALL`] from when it was asked) and makes its own exact list on this thread, as the
//! synchronous path does. Only a lister that died, panicked or held a job past [`STALL`] is
//! a fault. The traced sun keeps the synchronous build (its window is made over both lists'
//! casters).
use super::*;
use std::any::Any;
use std::time::Duration;

/// ASIDE-STALL: the longest a job may stay unanswered (from when it was asked) before the
/// lister is a fault; a picture that needs the books waits for them at most until then. The
/// cubarium sink's lister bound (`lister::STALL`).
pub const STALL: Duration = Duration::from_secs(3);
/// ASIDE-STALL: **"a little past the guard"**: a picture whose camera lies within this many
/// times the drawn list's guard draws that list late rather than waiting.
pub const SLACK: f32 = 4.0;
/// ... and at least within this (eye voxels, turn radians) of the list's camera, so an exact
/// list (a camera at rest) is drawn late for the first pictures of a move too: four times the
/// lister's smallest moving guard (1 voxel, half a degree).
pub const SLACK_FLOOR: (f32, f32) = (4.0, 2.0 * std::f32::consts::PI / 180.0);

/// **What the owner makes a static list's instances from**: the plants it tracks, its cover
/// bricks and buildings. Called on the lister for a job, or on the picture thread for a
/// picture's own exact list, with the books at hand for the models it puts.
pub trait StaticStep: Send {
    /// The static instances (no [`FinePlace::Figure`] or [`FinePlace::Posed`]) for `ask`,
    /// their models put first through `puts`.
    fn step(&mut self, ask: &StepAsk, puts: &mut ModelPuts<'_>) -> Vec<FineInstance>;
    fn as_any(&mut self) -> &mut dyn Any;
}

/// What a step is asked for.
#[derive(Clone, Copy, Debug)]
pub struct StepAsk {
    /// The camera the list is made for (the picture's centred view).
    pub view: CoreView,
    /// The pass's clock.
    pub now: f64,
    /// The pass's models were set whole since the last step (models put before are gone).
    pub models_reset: bool,
}

/// **Models put by a step** into the static books, through the list's sink (recorded on the
/// lister, made at once on the picture thread).
pub struct ModelPuts<'a> {
    books: &'a mut FineBooks,
    sink: PutSink<'a>,
}

enum PutSink<'a> {
    Now(WriteNow<'a>),
    Rec(&'a mut Record),
}

impl ModelPuts<'_> {
    /// Model `index` replaced (or added at the count) as [`FinePass::put_model`] does.
    /// `false`: no room (or skinned).
    pub fn put(&mut self, index: usize, model: Model) -> Result<bool> {
        match &mut self.sink {
            PutSink::Now(s) => self.books.put_model(s, index, model),
            PutSink::Rec(r) => self.books.put_model(&mut **r, index, model),
        }
    }

    /// The models the books hold.
    pub fn models(&self) -> usize {
        self.books.models.len()
    }
}

/// **What the pass asks of its owner's lister**: implemented by the cubarium sink.
pub trait FineLink: Send {
    /// `task` put in the lister's place, with the owner's step lent to it. `Err`: it cannot
    /// be taken (the lister could not start, or the step is out): the task handed back.
    fn post(&mut self, task: StaticTask) -> Result<(), StaticTask>;
    /// The task out, taken back before the lister started it.
    fn take_back(&mut self) -> Option<StaticTask>;
    /// The next answer of `epoch` (answers of other epochs dropped, their step kept),
    /// waiting at most `bound`; `Ok(None)` when none is in (or none is out).
    fn receive(&mut self, epoch: u64, bound: Duration) -> Result<Option<StaticAnswer>, LinkFault>;
    /// A task of any epoch is out.
    fn out(&self) -> bool;
    /// The static instances for `ask` made on this thread (`None`: the step is out).
    fn step_now(&mut self, ask: &StepAsk, puts: &mut ModelPuts<'_>) -> Option<Vec<FineInstance>>;
    /// The guard (eye voxels, turn radians) for a list asked now for `view`.
    fn guard(&mut self, view: &CoreView, size: (u32, u32)) -> (f32, f32);
    /// The plant numbers (ascending) whose stand changed since list `id` was made (`None`:
    /// none, or not known).
    fn changed_stands(&mut self, id: u64) -> Option<Arc<[u32]>>;
}

/// Why the lister failed a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkFault {
    /// Its thread ended.
    Gone,
    /// It answered no job for its bound.
    Stalled,
    /// The job panicked (the books and the step went with it).
    Panicked(String),
}

impl std::fmt::Display for LinkFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkFault::Gone => write!(f, "its thread ended"),
            LinkFault::Stalled => write!(f, "it answered no list in time"),
            LinkFault::Panicked(why) => write!(f, "a list panicked: {why}"),
        }
    }
}

/// Book changes asked while the books were away, made before the next list (in order).
#[derive(Default)]
pub(super) struct Pending {
    pub(super) puts: Vec<(usize, Model)>,
    pub(super) timing: Option<PlantTiming>,
    pub(super) forget: bool,
    pub(super) models_reset: bool,
}

impl Pending {
    /// `newer` after these.
    fn then(mut self, newer: Pending) -> Pending {
        self.puts.extend(newer.puts);
        Pending {
            puts: self.puts,
            timing: newer.timing.or(self.timing),
            forget: self.forget || newer.forget,
            models_reset: self.models_reset || newer.models_reset,
        }
    }

    /// Made on `books` through `sink`: the index of every put that found no room is pushed
    /// on `failed`. Whether the models were set whole since the last step.
    fn apply(self, books: &mut FineBooks, sink: &mut impl FineSink, failed: &mut Vec<usize>) -> bool {
        if let Some(t) = self.timing
            && books.plant_timing != t
        {
            books.plant_timing = t;
            books.inputs += 1;
        }
        if self.forget {
            books.forget_levels();
        }
        for (index, model) in self.puts {
            if !books.put_model(sink, index, model).unwrap_or(false) {
                failed.push(index);
            }
        }
        self.models_reset
    }
}

/// What a static list is made for, owned (a [`Job`] with nothing of a picture lent).
#[derive(Clone)]
struct OwnedJob {
    view: CoreView,
    size: (u32, u32),
    lod_size: (u32, u32),
    world: World,
    now: f64,
    sun: [f32; 3],
    raster: Option<super::super::life::raster_sun::Frame>,
    marks: bool,
    life_tips: bool,
    /// The plant pass's sway bound, and whether the camera has an eye (the bound is taken
    /// when the books hold plants: [`FinePass::prepare`]'s rule).
    sway: Option<(u32, f32)>,
    eye: bool,
    switches: Switches,
    guard: Guard,
    epoch: u64,
    /// TRI-WHY: the list keeps a census ([`Job::census`]).
    census: bool,
    /// CULL-SIZE: the oracle the list leaves hidden entries out by ([`Job::oracle`]).
    oracle: Option<std::sync::Arc<super::census::Oracle>>,
}

impl OwnedJob {
    fn of(job: &Job<'_>, centred: &CoreView, sway: Option<(u32, f32)>, eye: bool, guard: Guard, epoch: u64) -> OwnedJob {
        OwnedJob {
            view: *centred, size: job.size, lod_size: job.lod_size, world: job.world, now: job.now, sun: job.sun,
            raster: job.raster.clone(), marks: job.marks, life_tips: job.life_tips, sway, eye, switches: job.switches, guard, epoch,
            census: job.census,
            oracle: job.oracle.clone(),
        }
    }

    fn job(&self, books: &FineBooks) -> Job<'static> {
        Job {
            view: self.view,
            size: self.size,
            lod_size: self.lod_size,
            world: self.world,
            now: self.now,
            sun: self.sun,
            raster: self.raster.clone(),
            marks: self.marks,
            life_tips: self.life_tips,
            sway_bound: self.sway.filter(|_| self.switches.dirs_cull && books.has_plants && self.eye),
            switches: self.switches,
            began: Instant::now(),
            picture: Picture::none(),
            guard: self.guard,
            epoch: self.epoch,
            census: self.census,
            oracle: self.oracle.clone(),
        }
    }
}

/// **A static list asked of the lister**: the books lent, the changes owed them, and what the
/// list is made for.
pub struct StaticTask {
    epoch: u64,
    id: u64,
    books: Box<FineBooks>,
    pending: Pending,
    job: OwnedJob,
    look: LodLook,
    made_at: Instant,
}

impl StaticTask {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// When the picture asked for it.
    pub fn made_at(&self) -> Instant {
        self.made_at
    }

    /// **The list made** (on the lister): the changes owed the books made, `step`'s static
    /// instances set, the list built for the job's camera and guard, every write recorded.
    pub fn run(self, step: &mut dyn StaticStep) -> StaticAnswer {
        let start = Instant::now();
        let StaticTask { epoch, id, mut books, pending, job, look, made_at } = self;
        let mut writes = Record::default();
        let mut failed = Vec::new();
        let models_reset = pending.apply(&mut books, &mut writes, &mut failed);
        let ask = StepAsk { view: job.view, now: job.now, models_reset };
        let instances = step.step(&ask, &mut ModelPuts { books: &mut books, sink: PutSink::Rec(&mut writes) });
        books.set_instances(instances, look, None);
        let lists = books.build(&job.job(&books), &mut writes);
        StaticAnswer { epoch, id, books, update: FineUpdate { writes, lists }, failed, made_at, elapsed: start.elapsed(), look }
    }
}

/// **A static list made**: the books home with the writes recorded and the list.
pub struct StaticAnswer {
    epoch: u64,
    id: u64,
    books: Box<FineBooks>,
    update: FineUpdate,
    failed: Vec<usize>,
    made_at: Instant,
    elapsed: Duration,
    look: LodLook,
}

impl StaticAnswer {
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn made_at(&self) -> Instant {
        self.made_at
    }

    /// The lister's wall for the list.
    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }
}

/// **This picture's static list meter** (the `free_submit` row's `fine_list_*` fields).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AsideMeter {
    /// The drawn static list's age: this picture's time since it was asked, ms, and the
    /// pictures it has been drawn before this one.
    pub list_age_ms: f64,
    pub list_age_pics: u32,
    /// ASIDE-STALL: this picture drew the newest list late (its camera a little past the
    /// list's guard: [`late_fits`]), without waiting.
    pub stale: bool,
    /// This picture made its own list (the newest did not fit).
    pub sync: bool,
    /// It waited for the books to come home, and how long, ms.
    pub waited: bool,
    pub wait_ms: f64,
    /// Applying answers' writes (and the books coming home), ms.
    pub install_ms: f64,
    /// The dynamic list (animals and the drone: walk and lay), ms.
    pub dynamic_ms: f64,
    /// The lister's wall for the drawn list (a list made here: this thread's), ms.
    pub list_build_ms: f64,
    /// The drawn list's guard (voxels, degrees).
    pub guard: [f32; 2],
    /// The drawn static list's instances and entries.
    pub instances: u32,
    pub entries: u32,
    /// Answers of an older epoch dropped, and plants shown coarse again (their stand changed
    /// since the list was made).
    pub dropped: u32,
    pub shown_stands: u32,
    /// The lister's faults so far (this pass's; the sink counts the session's).
    pub faults: u32,
    /// ASIDE-STALL, the rest of the picture thread's `prepare` with the list made aside, ms:
    /// before the list (the prepare's key and inputs), the fit test, the static list's copy,
    /// the stand comparison, the merge, posting the next job (its inputs cloned), and the
    /// frame's finish (its data group, plant cells and frame).
    pub setup_ms: f64,
    pub fit_ms: f64,
    pub clone_ms: f64,
    pub stands_ms: f64,
    pub merge_ms: f64,
    pub post_ms: f64,
    pub finish_ms: f64,
}

/// The newest static list installed (its writes on the device).
struct Installed {
    lists: FineLists,
    /// The level look it was made with.
    look: LodLook,
    id: u64,
    made_at: Instant,
    build_ms: f64,
    pictures: u32,
}

/// **FINE-ASIDE: the pass's side of the lister.**
pub(super) struct Aside {
    link: Box<dyn FineLink>,
    epoch: u64,
    /// The job out (the books lent): its id and when it was asked.
    pub(super) lent: Option<(u64, Instant)>,
    installed: Option<Installed>,
    pub(super) pending: Pending,
    next_id: u64,
    /// The presenter's helpers, the books' at home (none on the lister).
    pub(super) helpers: Option<Arc<rayon::ThreadPool>>,
    /// The models the pass holds once the puts asked are made.
    pub(super) expected_models: usize,
    put_failures: Vec<usize>,
    meter: AsideMeter,
    /// The lister failed (the books are gone): the owner turns the pass off.
    failed: Option<LinkFault>,
}

static EPOCHS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_epoch() -> u64 {
    EPOCHS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Aside {
    /// A put asked: made with the next list. Optimistic (`true`): a put that found no room is
    /// told by [`FinePass::take_put_failures`].
    pub(super) fn queue_put(&mut self, index: usize, model: Model) -> bool {
        if self.failed.is_some() {
            return false;
        }
        if index == self.expected_models {
            self.expected_models += 1;
        }
        self.pending.puts.push((index, model));
        true
    }
}

impl FineLists {
    /// FINE-ASIDE: a copy of a static list for one more picture (it has no LIVE batch).
    pub(super) fn clone_static(&self) -> FineLists {
        FineLists {
            draws: self.draws.clone(),
            steps: self.steps.clone(),
            layers: self.layers,
            has_cover: self.has_cover,
            figs: self.figs.clone(),
            more_figs: self.more_figs.clone(),
            merged: self.merged,
            hidden: self.hidden.clone(),
            b_spheres: self.b_spheres.clone(),
            a_spheres: self.a_spheres.clone(),
            a_sphere_ends: self.a_sphere_ends.clone(),
            handing: self.handing.clone(),
            casting_plants: self.casting_plants.clone(),
            hidden_plants: self.hidden_plants.clone(),
            sun: self.sun.as_ref().map(|s| SunList {
                window: s.window, draws: s.draws.clone(), steps: s.steps.clone(), casters: s.casters, faces: s.faces, whole: s.whole,
            }),
            needs: self.needs.clone(),
            live: None,
            lap_shifts: self.lap_shifts.clone(),
            new_swap: self.new_swap,
            stats: self.stats,
            cpu: self.cpu,
            picks: self.picks.clone(),
            fit: self.fit,
            census: self.census.clone(),
            cull_rows: self.cull_rows,
        }
    }

    /// FINE-ASIDE: an empty static list (a picture whose books were lost draws its animals).
    fn empty(fit: Fit, indirect: bool) -> FineLists {
        FineLists {
            draws: Vec::new(), steps: indirect.then(Default::default), layers: [false; 3], has_cover: false, figs: Vec::new(),
            more_figs: None, merged: false, hidden: Vec::new(), b_spheres: Vec::new(), a_spheres: Vec::new(), a_sphere_ends: Vec::new(),
            handing: Vec::new(), casting_plants: Vec::new(), hidden_plants: Vec::new(), sun: None, needs: Vec::new(), live: None,
            lap_shifts: Vec::new(), new_swap: false, stats: FineStats::default(), cpu: FineCpu::default(), picks: Vec::new(), fit,
            census: None, cull_rows: 0,
        }
    }
}

impl FinePass {
    /// **FINE-ASIDE: the static list made on `link`'s lister** from now on (`None`: on this
    /// thread again, the books brought home first). The frame is split ([`Self::set_split`]).
    pub(crate) fn set_link(&mut self, gpu: &Gpu, link: Option<Box<dyn FineLink>>) {
        if let Some(mut a) = self.aside.take() {
            self.aside_home(&mut a, gpu);
            if a.failed.is_none() {
                let pending = std::mem::take(&mut a.pending);
                let mut failed = Vec::new();
                pending.apply(&mut self.books, &mut WriteNow { gpu, dev: &mut self.dev }, &mut failed);
                if let Some(d) = &mut self.split {
                    d.mirror_models(&self.books);
                }
            }
            self.books.helpers = a.helpers;
        }
        let Some(link) = link else { return };
        self.set_split(true);
        let helpers = self.books.helpers.clone();
        self.aside = Some(Box::new(Aside {
            link,
            epoch: next_epoch(),
            lent: None,
            installed: None,
            pending: Pending { models_reset: true, ..Pending::default() },
            next_id: 1,
            helpers,
            expected_models: self.books.models.len(),
            put_failures: Vec::new(),
            meter: AsideMeter::default(),
            failed: None,
        }));
    }

    /// FINE-ASIDE: whether the static list is made aside.
    pub(crate) fn aside_on(&self) -> bool {
        self.aside.is_some()
    }

    /// FINE-ASIDE: this picture's static list meter (`None`: made on this thread).
    pub(crate) fn aside_meter(&self) -> Option<AsideMeter> {
        self.aside.as_ref().map(|a| a.meter)
    }

    /// ASIDE-STALL: the frame's finish took `ms` (the meter's last lap).
    pub(super) fn aside_finished(&mut self, ms: f64) {
        if let Some(a) = &mut self.aside {
            a.meter.finish_ms = ms;
        }
    }

    /// FINE-ASIDE: the lister failed and the books are gone (the owner turns the pass off).
    pub(crate) fn aside_failed(&self) -> Option<LinkFault> {
        self.aside.as_ref().and_then(|a| a.failed.clone())
    }

    /// FINE-ASIDE: the model puts asked that found no room, taken (each index once).
    pub(crate) fn take_put_failures(&mut self) -> Vec<usize> {
        self.aside.as_mut().map(|a| std::mem::take(&mut a.put_failures)).unwrap_or_default()
    }

    /// FINE-ASIDE, a whole set of `n` models: the books home, every list before void, the
    /// puts asked before dropped (the whole list holds their models' newest). `false`: the
    /// books are gone (nothing to set).
    pub(super) fn aside_whole_set(&mut self, gpu: &Gpu, n: usize) -> bool {
        let Some(mut a) = self.aside.take() else { return true };
        self.aside_home(&mut a, gpu);
        let ok = a.failed.is_none();
        if ok {
            a.epoch = next_epoch();
            a.installed = None;
            a.pending.puts.clear();
            a.pending.models_reset = true;
            a.expected_models = n;
        }
        self.aside = Some(a);
        ok
    }

    /// The books home: the job out taken back unstarted, else waited for as long as it takes,
    /// up to [`STALL`] from when it was asked (ASIDE-STALL: a long list is not a fault, a
    /// lister holding one past the bound is); its answer installed. A fault marks the link
    /// failed.
    fn aside_home(&mut self, a: &mut Aside, gpu: &Gpu) {
        let Some((_, asked)) = a.lent else { return };
        if a.failed.is_some() {
            return;
        }
        if let Some(task) = a.link.take_back() {
            let StaticTask { books, pending, .. } = task;
            self.books_home(a, *books);
            a.pending = pending.then(std::mem::take(&mut a.pending));
            return;
        }
        let deadline = asked + STALL;
        while a.lent.is_some() && a.failed.is_none() {
            let left = deadline.saturating_duration_since(Instant::now());
            self.aside_receive(a, gpu, left);
            if left.is_zero() {
                break;
            }
        }
        if a.lent.is_some() && a.failed.is_none() {
            a.failed = Some(LinkFault::Stalled);
            a.meter.faults += 1;
        }
    }

    /// Answers taken (waiting at most `bound` for the first) and installed: every answer of
    /// this epoch's writes applied in order, the newest list kept.
    fn aside_receive(&mut self, a: &mut Aside, gpu: &Gpu, bound: Duration) {
        let mut bound = bound;
        while a.failed.is_none() {
            match a.link.receive(a.epoch, bound) {
                Ok(Some(answer)) => self.install_answer(a, gpu, answer),
                Ok(None) => return,
                Err(fault) => {
                    // Said by the owner, which turns the pass off and tries the lister again.
                    a.failed = Some(fault);
                    a.meter.faults += 1;
                    a.lent = None;
                    return;
                }
            }
            bound = Duration::ZERO;
        }
    }

    fn books_home(&mut self, a: &mut Aside, books: FineBooks) {
        let spare = std::mem::take(&mut self.books.spare_picks);
        self.books = books;
        self.books.helpers = a.helpers.clone();
        if self.books.spare_picks.capacity() < spare.capacity() {
            self.books.spare_picks = spare;
        }
        a.lent = None;
    }

    /// One answer of this epoch installed: the books home, its writes made, the dynamic
    /// books' mirror brought up to the static books', its list the newest.
    fn install_answer(&mut self, a: &mut Aside, gpu: &Gpu, answer: StaticAnswer) {
        let at = Instant::now();
        let StaticAnswer { id, books, update, failed, made_at, elapsed, look, .. } = answer;
        self.books_home(a, *books);
        let FineUpdate { writes, lists } = update;
        self.apply_static(gpu, &writes);
        a.put_failures.extend(failed);
        a.installed = Some(Installed { lists, look, id, made_at, build_ms: elapsed.as_secs_f64() * 1e3, pictures: 0 });
        a.meter.install_ms += at.elapsed().as_secs_f64() * 1e3;
    }

    /// The static books' writes made on the device, and what the dynamic books keep of them
    /// brought up to date (a copies buffer made afresh, the models' places).
    fn apply_static(&mut self, gpu: &Gpu, writes: &Record) {
        let copies = self.dev.cover.clone();
        writes.apply(&mut WriteNow { gpu, dev: &mut self.dev });
        if let Some(d) = &mut self.split {
            if self.dev.cover != copies {
                d.cover_data.forget_held();
            }
            d.mirror_models(&self.books);
        }
        self.arena_stats();
    }

    /// **FINE-ASIDE: this picture's list.** The newest static list installed; if it does not
    /// fit this picture, the books home and this picture's own exact list made here; the
    /// dynamic list made; the next static list asked for this camera. `None` (the traced sun):
    /// the books are home with this picture's static instances set, and the caller makes the
    /// split frame on this thread.
    pub(super) fn aside_lists(&mut self, gpu: &Gpu, job: &Job<'_>, centred: &CoreView, sway: Option<(u32, f32)>, eye: bool) -> Option<FineLists> {
        let mut a = self.aside.take()?;
        let faults = a.meter.faults;
        a.meter = AsideMeter { faults, ..AsideMeter::default() };
        let lists = self.aside_lists_with(&mut a, gpu, job, centred, sway, eye);
        self.aside = Some(a);
        lists
    }

    fn aside_lists_with(&mut self, a: &mut Aside, gpu: &Gpu, job: &Job<'_>, centred: &CoreView, sway: Option<(u32, f32)>, eye: bool) -> Option<FineLists> {
        let picture_at = Instant::now();
        a.meter.setup_ms = picture_at.saturating_duration_since(job.began).as_secs_f64() * 1e3;
        let window = job.raster.as_ref().and_then(|r| r.window);
        let mapped = job.raster.is_some();
        let look = self.split.as_ref().map_or(self.books.scene.look, |d| d.scene.look);
        // What has come back.
        self.aside_receive(a, gpu, Duration::ZERO);
        let fit_at = Instant::now();
        // A guarded list a cap cut is no superset: not drawn as fitting (it may be drawn late).
        let fits = |a: &Aside| {
            mapped && a.installed.as_ref().is_some_and(|i| {
                i.look == look
                    && !(i.lists.capped() && !i.lists.guard().is_exact())
                    && i.lists.fits(centred, job.size, job.lod_size, job.switches, a.epoch)
                    && i.lists.fits_sun(window)
            })
        };
        // ASIDE-STALL: a camera a little past the list's guard: the list drawn late, at once.
        let late = |a: &Aside| {
            mapped && a.installed.as_ref().is_some_and(|i| {
                i.look == look && late_fits(&i.lists, centred, job.size, job.lod_size, job.switches, a.epoch, window)
            })
        };
        let fitted = fits(a);
        if !fitted && a.failed.is_none() && late(a) {
            a.meter.stale = true;
        }
        a.meter.fit_ms = fit_at.elapsed().as_secs_f64() * 1e3;
        if !fitted && !a.meter.stale && a.failed.is_none() {
            a.meter.sync = true;
            if a.lent.is_some() {
                let wait_at = Instant::now();
                a.meter.waited = true;
                self.aside_home(a, gpu);
                a.meter.wait_ms = wait_at.elapsed().as_secs_f64() * 1e3;
            }
            if !fits(a) && a.failed.is_none() {
                // This picture's own list, made here: the owed changes and the step's
                // instances for this camera first.
                let built_at = Instant::now();
                let models_reset = std::mem::take(&mut a.pending).apply(&mut self.books, &mut WriteNow { gpu, dev: &mut self.dev }, &mut a.put_failures);
                let ask = StepAsk { view: *centred, now: job.now, models_reset };
                let mut instances = a.link.step_now(&ask, &mut ModelPuts { books: &mut self.books, sink: PutSink::Now(WriteNow { gpu, dev: &mut self.dev }) });
                if instances.is_none() && a.link.out() {
                    // An older epoch's job holds the step: its answer is dropped as it comes
                    // (at most until it is a stall).
                    let _ = a.link.receive(a.epoch, STALL);
                    instances = a.link.step_now(&ask, &mut ModelPuts { books: &mut self.books, sink: PutSink::Now(WriteNow { gpu, dev: &mut self.dev }) });
                }
                let Some(instances) = instances else {
                    a.failed = Some(LinkFault::Stalled);
                    a.meter.faults += 1;
                    return Some(self.dynamic_only(gpu, a, job));
                };
                self.books.set_instances(instances, look, None);
                if let Some(d) = &mut self.split {
                    d.mirror_models(&self.books);
                }
                if !mapped {
                    // The traced sun: the caller makes the split frame (one window over both).
                    return None;
                }
                let still = OwnedJob::of(job, centred, sway, eye, Guard::EXACT, a.epoch).job(&self.books);
                let copies = self.dev.cover.clone();
                let lists = self.books.build(&still, &mut WriteNow { gpu, dev: &mut self.dev });
                if let Some(d) = &mut self.split {
                    if self.dev.cover != copies {
                        d.cover_data.forget_held();
                    }
                    d.mirror_models(&self.books);
                }
                self.arena_stats();
                a.installed = Some(Installed { lists, look, id: 0, made_at: built_at, build_ms: built_at.elapsed().as_secs_f64() * 1e3, pictures: 0 });
            }
        }
        if a.failed.is_some() {
            return Some(self.dynamic_only(gpu, a, job));
        }
        let clone_at = Instant::now();
        let installed = a.installed.as_mut().expect("a static list fits");
        let mut still = installed.lists.clone_static();
        a.meter.list_age_ms = picture_at.saturating_duration_since(installed.made_at).as_secs_f64() * 1e3;
        a.meter.list_age_pics = installed.pictures;
        a.meter.list_build_ms = installed.build_ms;
        a.meter.guard = [still.fit.guard.eye, still.fit.guard.turn.to_degrees()];
        a.meter.instances = still.stats.instances;
        a.meter.entries = still.stats.entries;
        installed.pictures += 1;
        let id = installed.id;
        let stands_at = Instant::now();
        a.meter.clone_ms = (stands_at - clone_at).as_secs_f64() * 1e3;
        if id != 0
            && let Some(changed) = a.link.changed_stands(id)
        {
            a.meter.shown_stands = still.show_changed_stands(|n| changed.binary_search(&n).is_ok()) as u32;
        }
        if a.meter.stale {
            // ASIDE-STALL: a list drawn past its guard marks the whole screen (as a guarded
            // list does), so nothing it draws falls outside the tiles it asks for.
            still.needs = vec![super::super::layer_b::Need::Full];
        } else if job.view != *centred {
            // An exact list made for the centred view, drawn through a jittered one: its screen
            // tiles a pixel wider each way, as a frame drawn again takes them.
            for n in &mut still.needs {
                if let super::super::layer_b::Need::Rect([x0, y0, x1, y1]) = *n {
                    *n = super::super::layer_b::Need::Rect([x0.saturating_sub(1), y0.saturating_sub(1), (x1 + 1).min(job.size.0), (y1 + 1).min(job.size.1)]);
                }
            }
        }
        a.meter.stands_ms = stands_at.elapsed().as_secs_f64() * 1e3;
        let animals = self.dynamic_list(gpu, a, job);
        let merge_at = Instant::now();
        let lists = FineLists::merge(still, animals);
        let post_at = Instant::now();
        a.meter.merge_ms = (post_at - merge_at).as_secs_f64() * 1e3;
        // The next list, for this camera, while this picture records.
        if a.lent.is_none() && mapped {
            let (eye_r, turn) = a.link.guard(centred, job.size);
            let guard = Guard { eye: eye_r, turn };
            let id = a.next_id;
            a.next_id += 1;
            let mut books = std::mem::replace(&mut self.books, FineBooks::away());
            books.helpers = None;
            let task = StaticTask {
                epoch: a.epoch, id, books: Box::new(books), pending: std::mem::take(&mut a.pending),
                job: OwnedJob::of(job, centred, sway, eye, guard, a.epoch), look, made_at: Instant::now(),
            };
            match a.link.post(task) {
                Ok(()) => a.lent = Some((id, Instant::now())),
                Err(task) => {
                    let StaticTask { books, pending, .. } = task;
                    self.books_home(a, *books);
                    a.pending = pending.then(std::mem::take(&mut a.pending));
                }
            }
        }
        a.meter.post_ms = post_at.elapsed().as_secs_f64() * 1e3;
        Some(lists)
    }

    /// The dynamic list for this picture (written as it goes; the mapped sun's window, or the
    /// traced sun's over its own casters).
    fn dynamic_list(&mut self, gpu: &Gpu, a: &mut Aside, job: &Job<'_>) -> FineLists {
        let at = Instant::now();
        let d = self.split.as_deref_mut().expect("an aside pass is split");
        let animals = d.walk(job, &mut WriteNow { gpu, dev: &mut self.dev });
        let window = sun_window(job, &[&animals]);
        let lists = d.lay(job, animals, window, &mut WriteNow { gpu, dev: &mut self.dev });
        a.meter.dynamic_ms = at.elapsed().as_secs_f64() * 1e3;
        lists
    }

    /// A picture whose static books were lost: its animals alone.
    fn dynamic_only(&mut self, gpu: &Gpu, a: &mut Aside, job: &Job<'_>) -> FineLists {
        let fit = Fit {
            view: job.view, size: job.size, lod_size: job.lod_size, switches: job.switches, epoch: a.epoch, guard: Guard::EXACT,
            window: job.raster.as_ref().and_then(|r| r.window), capped: false,
        };
        let animals = self.dynamic_list(gpu, a, job);
        FineLists::merge(FineLists::empty(fit, job.switches.indirect), animals)
    }
}

/// **ASIDE-STALL: whether a static list may be drawn late for `view`**: made for the same
/// target and level sizes, switches, device epoch and sun map window (casts laid out in
/// another window would land in the wrong texels: that is a cut, not a late list), and `view`
/// within [`SLACK`] times its guard, at least [`SLACK_FLOOR`] (the same projection, slice,
/// haze and bend: [`Guard::admits`]). A capped list is drawn late as any other: past a cap
/// the nearest entries are kept, so what a camera a little away misses is far, at the edge.
pub(super) fn late_fits(lists: &FineLists, view: &CoreView, size: (u32, u32), lod_size: (u32, u32), switches: Switches, epoch: u64, window: Option<super::super::fine_sun::SunWindow>) -> bool {
    let f = &lists.fit;
    if size != f.size || lod_size != f.lod_size || switches != f.switches || epoch != f.epoch || f.window != window {
        return false;
    }
    let g = f.guard;
    let slack = Guard {
        eye: (g.eye.max(0.0) * SLACK).max(SLACK_FLOOR.0),
        turn: (g.turn.max(0.0) * SLACK).max(SLACK_FLOOR.1),
    };
    slack.admits(&f.view, view)
}

impl FineBooks {
    /// FINE-ASIDE: what stands in the pass for the books while they are on the lister.
    fn away() -> FineBooks {
        FineBooks::new(FineScene::default(), Vec::new(), Slots::new(0, 0), 0, 0, 0, 0, resident::CoverData::new())
    }
}

const _: () = {
    const fn send<T: Send>() {}
    send::<StaticTask>();
    send::<StaticAnswer>();
};
