//! **Shader pipelines compiled ahead of need**, on a thread of their own, from when the app asks
//! ([`super::hosted::Hosted::warm_pipelines`] at renderer startup, or on the first install
//! if the app was already loading a save).
//!
//! Hosted renderers and this warm-up share one GPU in the app process. Compiled
//! pipelines stay resident on that device, so previews and live worlds reuse
//! them safely. A new process warms its pipelines again.
//!
//! So [`start`] compiles once, in the background: first the pipelines a still terrain draws
//! with ([`Pipelines::Still`], every new-world preview), then the rest ([`Pipelines::All`],
//! every world that opens). A renderer about to open asks [`wait`] for the phase it needs: it
//! returns at once when that phase is done (or no warm-up runs for its config), and otherwise
//! blocks only until it is, so the renderer then finds its pipelines cached instead of
//! compiling a second copy beside the warm-up. Nothing here runs on, or locks anything the
//! presenter or the app's main thread takes.
//!
//! The render core's pipelines (the free camera, RCG-WARM) compile beside Still if a live
//! world is already opening, otherwise beside All, in their own store ([`core_for`]). No world waits on
//! them, and a hosted renderer whose world no warm-up covered compiles its own in the
//! background ([`claim_core`], [`build_core_with_water`]). Until they are ready the free camera keeps
//! today's view. WARM-KEY: the warm-up builds the keys a live world of the app opens with
//! ([`live_core_params`]: fed, on a ring and on a torus), not the bare renderer's.
//!
//! RTX-APP: on a device with ray queries, the hardware sun's pipelines follow the cores' on
//! the same thread (a cold driver takes about a minute), into a store of their own
//! ([`hardware_sun_for`]); until they are ready the free camera draws its sun with the march,
//! the same picture. WARM-KEY: only the mode the app's look traces in ([`app_sun_mode`]);
//! another is compiled on a fallback thread when a frame first asks for it.
//!
//! **The backend seam** is [`compile`]: build renderers of the given [`Pipelines`] in turn for
//! a small world with the app's config, on one device, and destroy them. Everything else here
//! is backend-neutral.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cubarium_gpu::Gpu;
use cubarium_gpu::voxel::{Pipelines, VoxelParams, VoxelRenderer};
use cubarium_gpu::wgpu_backend::mesh_core::MeshPipelines;
use cubarium_gpu::wgpu_backend::render_core::{CoreLook, CorePipelines};

use super::{load_textures, params_of};
use crate::voxel::project::Projection;
use crate::voxel::{PX_AUTO, VoxelConfig, WaterConfig, WaterLook, cover_px_per_voxel};

/// The world the warm-up compiles for. Pipelines do not depend on the world's size (their
/// specialisation is the lighting tier and effect switches, their attachments the raster
/// formats), so a small one keeps the warm-up's allocations small.
const WARM_WORLD: (u32, u32, u32) = (64, 32, 16);
/// How often a waiter looks at its give-up flag.
const WAIT_SLICE: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Running,
    /// Compiled, or failed (a waiter then compiles for itself).
    Done,
}

struct State {
    /// What the running or finished warm-up compiled for: the presentation config.
    key: Option<String>,
    still: Phase,
    all: Phase,
    started: Option<Instant>,
}

struct Warm {
    state: Mutex<State>,
    moved: Condvar,
    /// The first live world known before the worker chooses core order. It can be
    /// the world that starts the compile or a matching waiter on an earlier one.
    first_live_wrap_z: OnceLock<bool>,
}

impl Warm {
    const fn empty() -> Self {
        Self {
            state: Mutex::new(State { key: None, still: Phase::Done, all: Phase::Done, started: None }),
            moved: Condvar::new(),
            first_live_wrap_z: OnceLock::new(),
        }
    }
}

static WARM: Warm = Warm::empty();

/// The app's headless/hosted device. Window surfaces select their own device.
static GPU: Mutex<Option<Arc<Gpu>>> = Mutex::new(None);

/// The shared headless/hosted device, opened on first use and kept for the process.
pub fn shared_gpu() -> Result<Arc<Gpu>> {
    let mut stored = GPU.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(gpu) = stored.as_ref() {
        return Ok(gpu.clone());
    }
    let gpu = Arc::new(crate::sink::gpu::open_device().context("opening the shared GPU device")?);
    *stored = Some(gpu.clone());
    Ok(gpu)
}

/// Completion is published even if a worker unwinds during pipeline creation.
struct WarmCompletion<'a>(&'a Warm);
impl Drop for WarmCompletion<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        state.still = Phase::Done;
        state.all = Phase::Done;
        self.0.moved.notify_all();
    }
}

/// The warm-up's thread, for [`stop`].
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
#[cfg(test)]
thread_local! {
    static FAIL_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_CORE_BUILD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// [`stop`] was called: no further phase starts.
static STOPPING: AtomicBool = AtomicBool::new(false);

/// The fallback warm-ups' threads (ASTRA R1: the hardware sun's, started by
/// [`hardware_sun_for`] for a core no warm-up covered), for [`stop`] to join. Admission
/// ([`spawn_fallback`]) holds this lock while it looks at [`STOPPING`] and starts the thread,
/// so none starts after stop has taken the list.
static FALLBACKS: Mutex<Vec<JoinHandle<()>>> = Mutex::new(Vec::new());
#[cfg(test)]
static FAIL_FALLBACK_SPAWN: AtomicBool = AtomicBool::new(false);

/// Start `build` on a fallback warm-up thread named `name` that [`stop`] joins. False, and
/// nothing runs, once stop has begun; false after calling `spawn_failed` when the thread
/// could not be started (the caller gives up what it claimed for the build there).
fn spawn_fallback(name: &str, build: impl FnOnce() + Send + 'static, spawn_failed: impl FnOnce(&std::io::Error)) -> bool {
    let mut threads = FALLBACKS.lock().unwrap_or_else(|e| e.into_inner());
    if STOPPING.load(Ordering::SeqCst) {
        return false;
    }
    threads.retain(|t| !t.is_finished());
    #[cfg(test)]
    let spawned = if FAIL_FALLBACK_SPAWN.load(Ordering::SeqCst) {
        Err(std::io::Error::other("injected spawn failure"))
    } else {
        std::thread::Builder::new().name(name.into()).spawn(build)
    };
    #[cfg(not(test))]
    let spawned = std::thread::Builder::new().name(name.into()).spawn(build);
    match spawned {
        Ok(t) => {
            threads.push(t);
            true
        }
        Err(e) => {
            spawn_failed(&e);
            false
        }
    }
}

/// QUIT-COMPILE: whether [`stop`] would wait on a compile: the warm-up or a fallback warm-up
/// still runs, or any thread is creating a pipeline in the driver. The app asks at quit and,
/// when so, ends the process at once instead of joining (Wrysk, 2026-12-05: quitting during
/// the first shader compile hung with nothing on screen).
pub fn busy() -> bool {
    let warm = THREAD.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|t| !t.is_finished());
    let fallback = FALLBACKS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|t| !t.is_finished());
    warm || fallback || cubarium_gpu::pipeline_cache::compiling()
}

/// Stop the warm-up and join its thread: a phase being compiled is finished first (a
/// pipeline compile cannot be interrupted, and a process that exits with one in the driver
/// can crash on the way out), none is started after. The fallback warm-ups are joined too
/// (ASTRA R1), all before the stores are cleared, so none fills them again afterwards. For
/// the app's unload.
pub fn stop() {
    stop_then(let_device_go);
}

/// **Let the shared device go, in order** (WRAP-APP-2): the warm-up, the fallback warm-ups
/// and the cache saves joined, then the stores cleared and the shared device dropped once it
/// is idle, so a process that ends next has no compile in the driver and no device for its
/// libraries' exit to tear down under a driver thread. (A test process that returned with
/// the device kept crashed on its way out in NVIDIA's SPIR-V compiler, in a driver thread a
/// renderer's core build had started, 2026-10-23.) Unlike [`stop`], later renderers may open
/// the device and compile again. Call it once every renderer is dropped; one still running
/// keeps its own handle on the device, which then goes with it.
pub fn quiesce() {
    join_then(let_device_go);
}

/// Clear the stores, then drop the shared device once its queue is idle (bounded): the
/// stores' pipelines first, so the device is the last of it to go.
fn let_device_go() {
    let gpu = GPU.lock().unwrap_or_else(|e| e.into_inner()).take();
    clear_stores();
    if let Some(gpu) = gpu {
        // FREE-THREAD: the plant fronts handed off are freed now, even if a renderer still
        // running keeps this device past the process's end (its later ones free in place).
        gpu.close_off_frame();
        let _ = gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(10)) });
        drop(gpu);
    }
}

/// [`stop`], with `clear` run once every warm-up thread has been joined.
fn stop_then(clear: impl FnOnce()) {
    STOPPING.store(true, Ordering::SeqCst);
    join_then(clear);
}

/// Join the warm-up, the fallback warm-ups and the cache saves, then run `clear`.
fn join_then(clear: impl FnOnce()) {
    let thread = THREAD.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(t) = thread {
        let _ = t.join();
    }
    let fallbacks = std::mem::take(&mut *FALLBACKS.lock().unwrap_or_else(|e| e.into_inner()));
    for t in fallbacks {
        let _ = t.join();
    }
    // The frames' cache saves ([`save_soon`]) too: none may outlive the extension.
    cubarium_gpu::pipeline_cache::join_saves();
    clear();
}

fn clear_stores() {
    GPU.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut core = CORE.lock().unwrap_or_else(|e| e.into_inner());
    core.ready.clear();
    core.failed.clear();
    core.why.clear();
    #[cfg(feature = "rtx")]
    {
        let mut rtx = RTX.lock().unwrap_or_else(|e| e.into_inner());
        rtx.ready.clear();
        rtx.failed.clear();
    }
    let mut live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    live.ready.clear();
    live.failed.clear();
}

/// The key a config's warm-up goes by.
pub fn key_of(config: &Path, root: &Path) -> String {
    format!("{}|{}", root.display(), config.display())
}

fn timing(what: std::fmt::Arguments<'_>) {
    super::super::pack_timer::render_timing(what);
}

// --- the disk pipeline cache, saved as pipelines compile (APP-CACHE) -----------------------

/// Save the disk pipeline cache on this thread when pipelines were created since the last
/// save began, so a process killed afterwards keeps them. Off the frame path only: it
/// serialises the whole cache (~7 MB, 2026-10-22).
fn save_now(gpu: &Gpu, after: &str) {
    if cubarium_gpu::pipeline_cache::unsaved(gpu) {
        save_here(gpu, after);
    }
}

/// Save the disk pipeline cache on this thread (written only when it grew), with a
/// `CUBARIUM_RENDER_TIMING` line either way.
pub(crate) fn save_here(gpu: &Gpu, after: &str) {
    let at = Instant::now();
    report_save(cubarium_gpu::pipeline_cache::save(gpu), at.elapsed(), after);
}

/// After a frame: save the disk pipeline cache on a thread of its own when the frame (or
/// anything since the last save began) created pipelines; otherwise two atomic loads.
/// [`stop`] joins the save.
pub(crate) fn save_soon(gpu: &Gpu, after: &'static str) {
    cubarium_gpu::pipeline_cache::save_soon(gpu, move |saved, took| report_save(saved, took, after));
}

fn report_save(saved: Result<cubarium_gpu::pipeline_cache::Saved>, took: Duration, after: &str) {
    match saved {
        Ok(s) => timing(format_args!(
            "pipeline cache save after {after}: {} bytes, {} in {:.0} ms",
            s.bytes,
            if s.written { "written" } else { "not grown, unwritten" },
            took.as_secs_f64() * 1e3
        )),
        Err(e) => eprintln!("cubarium: save pipeline cache (after {after}): {e:#}"),
    }
}

/// Start compiling `cfg`'s pipelines in the background, Still first, unless a warm-up has
/// already started in this process (a second config's renderers compile for themselves).
/// `screen` sizes the projection as a hosted renderer's would be. Returns at once.
pub fn start(key: String, cfg: &VoxelConfig, screen: (u32, u32)) -> bool {
    start_with_hint(key, cfg, screen, None)
}

/// Reserve the one compile and publish a known live topology before the worker starts.
/// A matching compile already running can take the hint until it chooses its core order.
fn reserve(warm: &Warm, key: String, first: Option<bool>) -> bool {
    let mut s = warm.state.lock().unwrap_or_else(|e| e.into_inner());
    let start = s.key.is_none();
    if start {
        *s = State { key: Some(key), still: Phase::Running, all: Phase::Running, started: Some(Instant::now()) };
    } else if s.key.as_ref() != Some(&key) {
        return false;
    }
    if let Some(wrap_z) = first {
        let _ = warm.first_live_wrap_z.set(wrap_z);
    }
    start
}

pub(super) fn start_with_hint(key: String, cfg: &VoxelConfig, screen: (u32, u32), first: Option<bool>) -> bool {
    // WARM-KEY: whether live worlds open the GPU world, asked on the thread that opens them.
    let fed = super::hosted::live_worlds_fed();
    // Serialize publication with stop, which must join even a just-started compile.
    let mut thread = THREAD.lock().unwrap_or_else(|e| e.into_inner());
    if STOPPING.load(Ordering::SeqCst) || !reserve(&WARM, key, first) {
        return false;
    }
    let cfg = cfg.clone();
    #[cfg(test)]
    let fail_worker = FAIL_WORKER.with(|flag| flag.replace(false));
    let spawned = std::thread::Builder::new().name("cubarium-pipeline-warm".into()).spawn(move || {
        let _completion = WarmCompletion(&WARM);
        #[cfg(test)]
        if fail_worker {
            panic!("injected warm-up failure");
        }
        let t0 = Instant::now();
        let mut lap = Instant::now();
        let finish = |kind: Pipelines| {
            let mut s = WARM.state.lock().unwrap_or_else(|e| e.into_inner());
            // Every pipeline Still builds is among All's.
            s.still = Phase::Done;
            if kind == Pipelines::All {
                s.all = Phase::Done;
            }
            WARM.moved.notify_all();
        };
        let run = compile(&cfg, screen, fed, Some(&WARM), &[Pipelines::Still, Pipelines::All], |kind, made| {
            match made {
                Ok(()) => timing(format_args!(
                    "warm-up {kind:?} compiled in {:.0} ms ({:.0} ms since start)",
                    lap.elapsed().as_secs_f64() * 1e3,
                    t0.elapsed().as_secs_f64() * 1e3
                )),
                Err(e) => eprintln!("cubarium: the pipeline warm-up ({kind:?}) failed: {e:#}"),
            }
            // Still at the app's own priority: a preview may be waiting on it, behind a
            // terrain generation that fills every core. The rest has until a world opens.
            lower_priority();
            lap = Instant::now();
            finish(kind);
        });
        if let Err(e) = run {
            eprintln!("cubarium: no pipeline warm-up: {e:#}");
        }
        // Whatever happened, nobody waits on it any more.
        finish(Pipelines::All);
    });
    let spawned = spawned.map(|t| *thread = Some(t));
    if let Err(e) = spawned {
        eprintln!("cubarium: no pipeline warm-up thread: {e}");
        let mut s = WARM.state.lock().unwrap_or_else(|e| e.into_inner());
        s.still = Phase::Done;
        s.all = Phase::Done;
        WARM.moved.notify_all();
    }
    true
}

/// The nice value [`lower_priority`] puts a compile thread at. (Linux only, as every use of it
/// is: elsewhere no thread is lowered, and an unused item fails the build.)
#[cfg(target_os = "linux")]
const LOWERED_NICE: i32 = 19;

/// BLANK-START: a world has waited on a compile at the lowered priority ([`hurry`]): from then
/// on no compile thread is lowered.
#[cfg(target_os = "linux")]
static HURRIED: AtomicBool = AtomicBool::new(false);

/// The warm-up's thread, and the compile threads and driver threads it starts from now on
/// (they inherit it), at the lowest CPU priority, so the app's own threads run first. Not
/// once a world has waited on a compile ([`hurry`]).
fn lower_priority() {
    #[cfg(target_os = "linux")]
    {
        if HURRIED.load(Ordering::SeqCst) {
            return;
        }
        let me = rustix::thread::gettid();
        let _ = rustix::process::setpriority_process(Some(me), LOWERED_NICE);
        // A hurry that began meanwhile may have scanned before this thread was lowered.
        if HURRIED.load(Ordering::SeqCst)
            && let Ok(base) = rustix::process::getpriority_process(Some(rustix::process::getpid()))
        {
            let _ = rustix::process::setpriority_process(Some(me), base);
        }
    }
}

/// The last [`hurry`] scan, for its rate bound.
#[cfg(target_os = "linux")]
static HURRY_SCAN: Mutex<Option<Instant>> = Mutex::new(None);
/// The shortest time between two [`hurry`] scans of the process's threads.
#[cfg(target_os = "linux")]
const HURRY_EVERY: Duration = Duration::from_secs(1);

/// **BLANK-START: a world waits on a compile, so no compile stays at the lowered priority.**
/// The warm-up lowers its compiles to nice 19 on the understanding that they finish before a
/// world opens ("the rest has until a world opens"). On a cold driver cache they do not: a
/// live world then waits on the render core (or on All) compiled at nice 19 while the sim's
/// workers fill the CPUs at the app's own priority, and a nice-19 thread gets about 1.5 % of
/// a CPU against a nice-0 one: on vesper (RTX 3080 Ti laptop) the world stayed blank past
/// five minutes, 2026-12-05. So from the first wait on: no thread is lowered again
/// ([`lower_priority`]), and every thread of this process at the lowered nice (the compile
/// threads, and the driver's own threads they started, which inherited it) is set back to the
/// process's (its main thread's). Scans `/proc/self/task` at most once a [`HURRY_EVERY`], so
/// a driver thread started later is caught by the next call. `why` names the waiter in the
/// note left the first time. Never blocks on a compile.
pub(crate) fn hurry(why: &str) {
    #[cfg(target_os = "linux")]
    {
        let first = !HURRIED.swap(true, Ordering::SeqCst);
        {
            let mut last = HURRY_SCAN.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_some_and(|t| t.elapsed() < HURRY_EVERY) {
                return;
            }
            *last = Some(Instant::now());
        }
        let (raised, refused) = raise_lowered();
        if first || raised > 0 || refused > 0 {
            note(format!(
                "render warm-up: {why}: {raised} compile thread(s) set back from nice {LOWERED_NICE} to the app's priority{}",
                if refused > 0 { format!(", {refused} refused (RLIMIT_NICE): they compile at the lowest priority") } else { String::new() }
            ));
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = why;
}

/// Every thread of this process at [`LOWERED_NICE`] set to the main thread's nice: how many
/// were raised and how many the kernel refused.
#[cfg(target_os = "linux")]
fn raise_lowered() -> (usize, usize) {
    use rustix::process::{Pid, getpid, getpriority_process, setpriority_process};
    let Ok(base) = getpriority_process(Some(getpid())) else { return (0, 0) };
    if base >= LOWERED_NICE {
        return (0, 0);
    }
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else { return (0, 0) };
    let (mut raised, mut refused) = (0, 0);
    for task in tasks.flatten() {
        let Some(tid) = task.file_name().to_str().and_then(|s| s.parse::<i32>().ok()).and_then(Pid::from_raw) else { continue };
        if getpriority_process(Some(tid)) != Ok(LOWERED_NICE) {
            continue;
        }
        match setpriority_process(Some(tid), base) {
            Ok(()) => raised += 1,
            Err(_) => refused += 1,
        }
    }
    (raised, refused)
}

/// BLANK-START: the warm-up's and the render core builds' lines for the app's log, not yet
/// taken ([`take_notes`]); at most [`NOTES_KEPT`], the oldest dropped first.
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());
const NOTES_KEPT: usize = 64;

/// A line for the app's log (the Godot log, through the hosted renderer's notes) and stderr.
pub(crate) fn note(line: String) {
    eprintln!("cubarium: {line}");
    let mut notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    if notes.len() >= NOTES_KEPT {
        notes.remove(0);
    }
    notes.push(line);
}

/// The lines [`note`] left since the last call, oldest first.
pub(crate) fn take_notes() -> Vec<String> {
    std::mem::take(&mut *NOTES.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Block until the warm-up for `key` has compiled what a renderer building `want` needs, or
/// `give_up` says so. Returns at once when no warm-up runs for `key`. How long it waited.
pub fn wait(key: &str, want: Pipelines, give_up: impl Fn() -> bool) -> Duration {
    wait_in(&WARM, key, want, give_up)
}
fn wait_in(warm: &Warm, key: &str, want: Pipelines, give_up: impl Fn() -> bool) -> Duration {
    wait_observed_in(warm, key, want, None, give_up, |_, _| {})
}

/// Report completed warm-up tiers to a worker waiting for its renderer.
/// The observer must not block or take renderer locks.
pub(crate) fn wait_observed(key: &str, want: Pipelines, wrap_z: bool, give_up: impl Fn() -> bool, observed: impl FnMut(bool, bool)) -> Duration {
    wait_observed_in(&WARM, key, want, Some(wrap_z), give_up, observed)
}

fn wait_observed_in(warm: &Warm, key: &str, want: Pipelines, wrap_z: Option<bool>, give_up: impl Fn() -> bool, mut observed: impl FnMut(bool, bool)) -> Duration {
    let started = Instant::now();
    let mut s = warm.state.lock().unwrap_or_else(|e| e.into_inner());
    if s.key.as_deref() != Some(key) {
        return Duration::ZERO;
    }
    let pending = |s: &State| match want {
        Pipelines::Still => s.still == Phase::Running,
        Pipelines::All => s.all == Phase::Running,
    };
    observed(s.still == Phase::Done, s.all == Phase::Done);
    if !pending(&s) {
        return Duration::ZERO;
    }
    if want == Pipelines::All && let Some(wrap_z) = wrap_z {
        let _ = warm.first_live_wrap_z.set(wrap_z);
    }
    let since = s.started.map_or(Duration::ZERO, |t| t.elapsed());
    timing(format_args!("waiting for the warm-up's {want:?} pipelines ({:.0} ms into it)", since.as_secs_f64() * 1e3));
    // BLANK-START: a renderer now waits on the warm-up: what it compiles at the lowered
    // priority is the app's own work from here (the process's store only, not a test's).
    // Still compiles at the app's priority already: a preview waiting on it hurries nothing.
    if want == Pipelines::All && std::ptr::eq(warm, &WARM) {
        hurry(&format!("a world opening waits for the warm-up's {want:?} pipelines ({:.0} s into it)", since.as_secs_f64()));
    }
    while pending(&s) && !give_up() {
        s = warm.moved.wait_timeout(s, WAIT_SLICE).unwrap_or_else(|e| e.into_inner()).0;
        observed(s.still == Phase::Done, s.all == Phase::Done);
    }
    let waited = started.elapsed();
    timing(format_args!("waited {:.0} ms for the warm-up's {want:?} pipelines", waited.as_secs_f64() * 1e3));
    waited
}

/// **The backend seam**: compile each of `kinds`' pipelines in turn by building a renderer
/// for a small world with `cfg` and destroying it, calling `done` after each. One device for
/// all of them: opening a device stalls the app's own frame for about as long as it takes
/// (~60 ms on the desktop's NVIDIA driver, 2026-10-11), so the warm-up opens one. Each
/// renderer leaves its compiled pipelines resident on the shared device.
fn compile(cfg: &VoxelConfig, screen: (u32, u32), fed: bool, warm: Option<&Warm>, kinds: &[Pipelines], mut done: impl FnMut(Pipelines, Result<()>)) -> Result<()> {
    let mut cfg = cfg.clone();
    // The real world's pixels per voxel, so the small world's raster is small too.
    if cfg.px_per_voxel == PX_AUTO {
        cfg.px_per_voxel = cover_px_per_voxel(cfg.tilt_degrees, cfg.raster_height, &cfg.sim.world, screen);
    }
    let (w, h, d) = WARM_WORLD;
    cfg.sim.world.width = w;
    cfg.sim.world.height = h;
    cfg.sim.world.depth = d;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let params = params_of(&cfg, proj, true);
    let gpu = shared_gpu()?;
    let textures = load_textures(&cfg, None, &params);
    // An opening save normally tells us the first live topology before
    // construction. Start its camera as soon as the world layout is available.
    // With no live request, leave Still alone and look for a hint again after it.
    let build = |layout: &wgpu::BindGroupLayout, first| {
        if STOPPING.load(Ordering::SeqCst) {
            return;
        }
        let cores: Vec<_> = live_core_params(&params, fed, first).into_iter().filter(|p| claim_core(layout, p)).collect();
        if !cores.is_empty() {
            warm_cores(&gpu, layout, &cores, &cfg.water);
        }
    };
    let live = || warm.and_then(|w| w.first_live_wrap_z.get().copied());
    std::thread::scope(|scope| {
        let mut core_started = false;
        for &kind in kinds {
            if STOPPING.load(Ordering::SeqCst) {
                break;
            }
            let mut layout = None;
            let made = VoxelRenderer::with_pipeline_warmup(&gpu, params, &textures, kind, |layout| {
                if kind != Pipelines::Still || core_started || STOPPING.load(Ordering::SeqCst) {
                    return;
                }
                let Some(first) = live() else { return };
                let layout = layout.clone();
                let spawned = std::thread::Builder::new().name("cubarium-core-warm".into()).spawn_scoped(scope, move || {
                    lower_priority();
                    build(&layout, Some(first));
                });
                match spawned {
                    Ok(_) => core_started = true,
                    Err(e) => eprintln!("cubarium: deferring render core warm-up: {e}"),
                }
            }).map(|mut r| {
                layout = Some(r.world_layout().clone());
                r.destroy(&gpu)
            });
            done(kind, made);
            save_now(&gpu, if kind == Pipelines::Still { "the warm-up's Still" } else { "the warm-up's All" });
            if let Some(layout) = layout.filter(|_| !core_started)
                && !STOPPING.load(Ordering::SeqCst)
            {
                core_started = true;
                // Tools, previews, serial mode and a failed early spawn all use
                // this path. A later world open still gets the first build.
                let first = live();
                let theirs = layout.clone();
                let spawned = std::thread::Builder::new().name("cubarium-core-warm".into())
                    .spawn_scoped(scope, move || build(&theirs, first));
                if let Err(e) = spawned {
                    eprintln!("cubarium: no render core warm-up thread: {e}");
                    build(&layout, first);
                }
            }
        }
    });
    // Each phase and the core saved as they ended; this catches anything left.
    save_now(&gpu, "the warm-up");
    Ok(())
}

/// The warm-up's compile on the calling thread, to its end: the walk's [`Pipelines::All`],
/// the render core's beside them, then the disk cache saved. For tools that measure a
/// renderer apart from its compile (`examples/mem_audit.rs`); the app warms with [`start`].
pub fn compile_now(cfg: &VoxelConfig, screen: (u32, u32)) -> Result<()> {
    let mut failed = None;
    compile(cfg, screen, super::hosted::live_worlds_fed(), None, &[Pipelines::All], |kind, made| {
        if let Err(e) = made {
            failed = Some(e.context(format!("warm {kind:?} pipelines")));
        }
    })?;
    failed.map_or(Ok(()), Err)
}

// --- the render core's pipelines (RCG-WARM) ------------------------------------------------

/// **The render core keys a live world of the app opens with** (WARM-KEY), from the warm-up
/// renderer's `params` (the app's config on a small world): fed where live worlds are (`fed`,
/// [`super::hosted::live_worlds_fed`]: the GPU world owns life, the same
/// [`VoxelParams::with_feed_life`] its `take_feed_life` applies), on both topologies.
/// Build a waiting live world's topology first, otherwise the config's. A later arrival
/// never interrupts a build. The effect switches and plant drawing are the config's, as a world's
/// are. Not warmed: a still preview's core (a torus candidate's, unfed), which compiles when
/// first drawn, as before.
pub(crate) fn live_core_params(params: &VoxelParams, fed: bool, first_wrap_z: Option<bool>) -> [VoxelParams; 2] {
    let mut live = if fed { params.with_feed_life() } else { *params };
    live.wrap_z = first_wrap_z.unwrap_or(params.wrap_z);
    [live, VoxelParams { wrap_z: !live.wrap_z, ..live }]
}

/// Render core builds ([`CorePipelines::build`]) and hardware sun builds (each a
/// [`RtxPipelines`] set, first or on-demand) this process has started: the counts the warm
/// key's tests read.
static CORE_BUILDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(feature = "rtx")]
static RTX_BUILDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many render core builds this process has started ([`build_core_with_water`]).
#[cfg(test)]
pub(crate) fn core_builds() -> usize {
    CORE_BUILDS.load(Ordering::SeqCst)
}

/// Whether this process is compiling render core pipelines now: a render core build claimed
/// and not yet published ([`claim_core`] to the end of [`build_core_with_water`]'s compile), a LIVE
/// build ([`live_for`] to the end of [`build_live`]), or a free camera's core compiled on its
/// own thread ([`compiling`]). The renderer tests' waits stop their clock while it is true
/// ([`Deadline`]).
#[cfg(test)]
pub(crate) fn core_building() -> bool {
    !CORE.lock().unwrap_or_else(|e| e.into_inner()).building.is_empty()
        || !LIVE.lock().unwrap_or_else(|e| e.into_inner()).building.is_empty()
        || COMPILING_INLINE.load(Ordering::SeqCst) > 0
}

/// Compiles of render core pipelines running on their caller's thread ([`compiling`]).
#[cfg(test)]
static COMPILING_INLINE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The wall time of every render core, LIVE and inline core compile this process has
/// finished, in nanoseconds: a wait whose own thread ran a compile between two looks at
/// [`core_building`] (a synchronous sink's first frame) still sees it ([`Deadline`]).
#[cfg(test)]
static COMPILED_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
fn compiled_for(at: Instant) {
    COMPILED_NANOS.fetch_add(u64::try_from(at.elapsed().as_nanos()).unwrap_or(u64::MAX), Ordering::SeqCst);
}

/// [`COMPILED_NANOS`] as a duration.
#[cfg(test)]
fn compiled_total() -> Duration {
    Duration::from_nanos(COMPILED_NANOS.load(Ordering::SeqCst))
}

/// `make`, a free camera's render core compiled on the calling thread (no warm pipelines for
/// its world): in tests it counts as a compile for [`core_building`] and [`Deadline`].
pub(crate) fn compiling<T>(make: impl FnOnce() -> T) -> T {
    #[cfg(test)]
    {
        struct Inline(Instant);
        impl Drop for Inline {
            fn drop(&mut self) {
                compiled_for(self.0);
                COMPILING_INLINE.fetch_sub(1, Ordering::SeqCst);
            }
        }
        COMPILING_INLINE.fetch_add(1, Ordering::SeqCst);
        let _inline = Inline(Instant::now());
        make()
    }
    #[cfg(not(test))]
    make()
}

/// The most a wait adds to its own bound for render core compiles. With a cold driver cache
/// that compile alone took 42 s on an idle RTX 5090 and 93-134 s inside the full render
/// suite (RTX 5090 and 3080 Ti, 2026-12-04/05), against 3 s warm.
#[cfg(test)]
pub(crate) const CORE_COMPILE_ALLOWANCE: Duration = Duration::from_secs(300);

/// **A renderer test's wait deadline whose clock stops while this process compiles render
/// core pipelines**: a wait bounds the renderer's own delivery, and the driver's compile,
/// which a cold cache under load stretches past any fixed first-frame bound, gets at most
/// [`CORE_COMPILE_ALLOWANCE`] on top. A compile is seen two ways: in progress at a look
/// ([`core_building`]: the whole gap since the last look is stopped), or finished between
/// two looks (its time, at most that gap), as on a synchronous sink whose frame call
/// compiled its core on the waiting thread.
#[cfg(test)]
pub(crate) struct Deadline {
    at: Instant,
    cap: Instant,
    last: Instant,
    seen: Duration,
}

#[cfg(test)]
impl Deadline {
    pub(crate) fn after(within: Duration) -> Self {
        let now = Instant::now();
        Deadline { at: now + within, cap: now + within + CORE_COMPILE_ALLOWANCE, last: now, seen: compiled_total() }
    }

    /// Whether the deadline has passed, the compile time since the last look not counted.
    pub(crate) fn passed(&mut self) -> bool {
        let building = core_building();
        let now = Instant::now();
        let total = compiled_total();
        let gap = now - self.last;
        let stopped = if building { gap } else { total.saturating_sub(self.seen).min(gap) };
        self.at = (self.at + stopped).min(self.cap);
        self.seen = total;
        self.last = now;
        now >= self.at
    }
}

/// Resolve the same presets and invalid-config fallback as the hosted camera.
/// The initial water numbers are kept for a switch before the first picture.
fn initial_water(water: &WaterConfig) -> (CoreLook, WaterLook) {
    let mut look = CoreLook::four_samples();
    let preset = if water.apply(&mut look).is_ok() { water.look } else { WaterLook::Today };
    (look, preset)
}

/// Each key has been claimed. As each build starts, `build_core_only` takes
/// responsibility for that key even on unwind. Give back every unstarted key
/// if shutdown or a panic interrupts the batch.
struct PendingCores<'a> {
    layout: &'a wgpu::BindGroupLayout,
    remaining: std::slice::Iter<'a, VoxelParams>,
}

impl Drop for PendingCores<'_> {
    fn drop(&mut self) {
        for params in self.remaining.by_ref() {
            release_core(self.layout, params);
        }
    }
}

/// The warm-up's cores ([`live_core_params`], each claimed by the caller) in turn, then their
/// hardware sun's for the app's mode: the cores first, so a world of the second topology
/// does not wait behind the first's hardware sun (which only replaces a marched sun).
fn warm_cores(gpu: &Gpu, layout: &wgpu::BindGroupLayout, cores: &[VoxelParams], water: &WaterConfig) {
    let mut pending = PendingCores { layout, remaining: cores.iter() };
    let (look, water) = initial_water(water);
    let mut built = Vec::new();
    while !STOPPING.load(Ordering::SeqCst) {
        let Some(params) = pending.remaining.next() else { break };
        built.extend(build_core_only(gpu, layout, params, Some(&look)));
    }
    drop(pending);
    #[cfg(feature = "rtx")]
    for p in built {
        if STOPPING.load(Ordering::SeqCst) {
            break;
        }
        warm_sampling_modes(gpu, p.mesh(), water);
    }
    #[cfg(not(feature = "rtx"))]
    let _ = (built, water);
}

/// Where a renderer's render core pipelines stand ([`core_for`]).
pub(crate) enum CoreWarm {
    /// Compiled: the first free frame only makes the bricks.
    Ready(CorePipelines),
    /// Being compiled on some thread (the warm-up's, or a hosted renderer's own).
    Building,
    /// Nobody has asked for them yet.
    Missing,
    /// A background build failed, or the renderer can't have a core (not the lit tier): the
    /// first free frame compiles for itself and reports what went wrong.
    Failed,
}

/// What one build is for: the world layout (shared by entries on a device), the effects,
/// whether plants are drawn as models (the life passes' plant pipelines, WARM-LIFE), and
/// whether the world wraps in z too (a torus, WRAP-RENDER: `WRAP_Z` set).
type CoreKey = (wgpu::BindGroupLayout, [bool; cubarium_gpu::wgpu_backend::shader::SPEC_IDS], bool, bool);

struct CoreStore {
    ready: Vec<CorePipelines>,
    building: Vec<CoreKey>,
    failed: Vec<CoreKey>,
    /// LOAD-FAIL: why each failed build failed (the renderer's error, one line), for the
    /// player ([`core_failure`]).
    why: Vec<(CoreKey, String)>,
}

/// The render core's pipelines compiled in this process, by world layout and effect set:
/// the free camera's first frame takes them from here instead of compiling on the frame
/// path (a cold driver cache took the driver over a minute, 2026-10-20).
static CORE: Mutex<CoreStore> = Mutex::new(CoreStore { ready: Vec::new(), building: Vec::new(), failed: Vec::new(), why: Vec::new() });

fn core_key(layout: &wgpu::BindGroupLayout, params: &VoxelParams) -> CoreKey {
    (layout.clone(), CorePipelines::spec_of(params), CorePipelines::plant_models_of(params), params.wrap_z)
}

/// Where `renderer`'s render core pipelines stand. Never blocks on a build.
pub(crate) fn core_for(renderer: &VoxelRenderer) -> CoreWarm {
    let params = renderer.params();
    if !params.lit {
        return CoreWarm::Failed;
    }
    let key = core_key(renderer.world_layout(), &params);
    let store = CORE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = store.ready.iter().find(|p| p.fits(renderer)) {
        return CoreWarm::Ready(p.clone());
    }
    if store.building.contains(&key) {
        CoreWarm::Building
    } else if store.failed.contains(&key) {
        CoreWarm::Failed
    } else {
        CoreWarm::Missing
    }
}

/// LOAD-FAIL: why `renderer`'s render core build failed (the renderer's error, one line),
/// or None when no build of its core has failed. Never blocks on a build.
pub(crate) fn core_failure(renderer: &VoxelRenderer) -> Option<String> {
    core_failure_of(renderer.world_layout(), &renderer.params())
}

/// [`core_failure`] for the core of `layout` and `params`.
fn core_failure_of(layout: &wgpu::BindGroupLayout, params: &VoxelParams) -> Option<String> {
    let key = core_key(layout, params);
    let store = CORE.lock().unwrap_or_else(|e| e.into_inner());
    store.why.iter().find(|(k, _)| *k == key).map(|(_, why)| why.clone())
}

/// The first line of an error's chain, for the player: no newlines, at most `MAX` chars.
fn one_line(text: &str) -> String {
    const MAX: usize = 240;
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no reason given");
    if line.chars().count() > MAX {
        format!("{}…", line.chars().take(MAX).collect::<String>())
    } else {
        line.to_owned()
    }
}

/// Take the build of the core pipelines for `layout` and `params` on: true when nobody has
/// built or is building them (the caller then must call [`build_core_with_water`]).
pub(crate) fn claim_core(layout: &wgpu::BindGroupLayout, params: &VoxelParams) -> bool {
    if !params.lit {
        return false;
    }
    let key = core_key(layout, params);
    let mut store = CORE.lock().unwrap_or_else(|e| e.into_inner());
    let known = store.building.contains(&key) || store.failed.contains(&key)
        || store.ready.iter().any(|p| core_key_of(p) == key);
    if known {
        return false;
    }
    store.building.push(key);
    true
}

/// Give up an unstarted [`claim_core`] so another renderer can build it.
pub(crate) fn release_core(layout: &wgpu::BindGroupLayout, params: &VoxelParams) {
    let key = core_key(layout, params);
    CORE.lock().unwrap_or_else(|e| e.into_inner()).building.retain(|k| *k != key);
    note(format!("render core build for {} discarded before it began", core_label(params)));
}

/// What a render core build is for, in the app's log: the topology and whether life is fed.
fn core_label(params: &VoxelParams) -> String {
    let fed = CorePipelines::spec_of(params)[cubarium_gpu::wgpu_backend::shader::FEED_LIFE];
    format!("a {} world{}", if params.wrap_z { "torus" } else { "ring" }, if fed { " (GPU world)" } else { "" })
}

fn core_key_of(p: &CorePipelines) -> CoreKey {
    (p.world_layout().clone(), p.spec(), p.plant_models(), p.wrap_z())
}

#[cfg(test)]
pub(crate) fn build_core(gpu: &Gpu, layout: &wgpu::BindGroupLayout, params: &VoxelParams) {
    // Direct fixtures may draw either look without going through the presenter.
    let made = build_core_only(gpu, layout, params, None);
    #[cfg(feature = "rtx")]
    if let Some(p) = made { warm_sampling_modes(gpu, p.mesh(), WaterLook::default()); }
    #[cfg(not(feature = "rtx"))]
    let _ = made;
}

/// Compile the core pipelines a [`claim_core`] took on, and publish them (or the failure).
/// Blocks for as long as the driver takes: call it off the frame path.
pub(crate) fn build_core_with_water(gpu: &Gpu, layout: &wgpu::BindGroupLayout, params: &VoxelParams, water: &WaterConfig) {
    let (look, water) = initial_water(water);
    let made = build_core_only(gpu, layout, params, Some(&look));
    // RTX-APP: the hardware sun's after them, on this thread (the free camera marches its sun
    // meanwhile), for the app's mode (WARM-KEY).
    #[cfg(feature = "rtx")]
    if let Some(p) = made { warm_sampling_modes(gpu, p.mesh(), water); }
    #[cfg(not(feature = "rtx"))]
    let _ = (made, water);
}

/// [`build_core_with_water`]'s render core alone: the pipelines published (or the failure), and returned.
fn build_core_only(gpu: &Gpu, layout: &wgpu::BindGroupLayout, params: &VoxelParams, water: Option<&CoreLook>) -> Option<CorePipelines> {
    /// A build that unwinds is published as failed, so no free camera waits on it.
    struct Unwound(Option<(CoreKey, String)>);
    impl Drop for Unwound {
        fn drop(&mut self) {
            if let Some((key, label)) = self.0.take() {
                let mut store = CORE.lock().unwrap_or_else(|e| e.into_inner());
                store.building.retain(|k| *k != key);
                store.why.push((key.clone(), "the shader build crashed".to_owned()));
                store.failed.push(key);
                drop(store);
                note(format!("render core build for {label} panicked: the free camera compiles for itself and reports the error"));
            }
        }
    }
    let key = core_key(layout, params);
    let label = core_label(params);
    let mut unwound = Unwound(Some((key.clone(), label.clone())));
    #[cfg(test)]
    if FAIL_CORE_BUILD.with(|flag| flag.replace(false)) {
        panic!("injected render core build failure");
    }
    let at = Instant::now();
    CORE_BUILDS.fetch_add(1, Ordering::SeqCst);
    // BLANK-START: the build's start and end reach the app's log, with the thread and its
    // priority (a nice-19 build under a busy sim is what kept vesper's world blank).
    let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
    #[cfg(target_os = "linux")]
    let nice = rustix::process::getpriority_process(Some(rustix::thread::gettid())).map_or_else(|_| "?".into(), |n| n.to_string());
    #[cfg(not(target_os = "linux"))]
    let nice = "?";
    note(format!("render core build for {label} started on {thread} (nice {nice})"));
    let made = CorePipelines::build_base_with_water(gpu, layout, params, water);
    #[cfg(test)]
    compiled_for(at);
    let ms = at.elapsed().as_secs_f64() * 1e3;
    unwound.0 = None;
    let mut store = CORE.lock().unwrap_or_else(|e| e.into_inner());
    store.building.retain(|k| *k != key);
    let (made, line) = match made {
        Ok(p) => {
            store.ready.push(p.clone());
            (Some(p), format!("render core build for {label} finished in {:.1} s", ms / 1e3))
        }
        Err(e) => {
            store.why.push((key.clone(), one_line(&format!("{e:#}"))));
            store.failed.push(key);
            (None, format!("render core build for {label} FAILED after {:.1} s: {e:#}", ms / 1e3))
        }
    };
    drop(store);
    note(line);
    if let Some(p) = &made { p.warm_map(gpu); }
    save_now(gpu, "the render core's build");
    made
}

/// Draw with the previous water until the requested ordinary shaders are ready.
/// The mesh owns the claim and publication across all clones of the core.
pub(super) fn ready_water(gpu: &Arc<Gpu>, mesh: &MeshPipelines, look: &mut CoreLook, previous: Option<&CoreLook>) {
    let Some(want) = mesh.select_water(look, previous) else { return };
    let (gpu, mesh) = (gpu.clone(), mesh.clone());
    spawn_fallback(
        "cubarium-water-warm",
        move || {
            lower_priority();
            match mesh.warm_water_look(&gpu, want) {
                Ok(()) => save_now(&gpu, "water look"),
                Err(e) => eprintln!("cubarium: compiling {want:?} water failed, keeping the previous water: {e:#}"),
            }
        },
        |e| eprintln!("cubarium: no water warm-up thread, keeping the previous water: {e}"),
    );
}

// --- the hardware sun's pipelines (RTX-APP) ------------------------------------------------

#[cfg(feature = "rtx")]
use cubarium_gpu::wgpu_backend::mesh_core::{rtx::{MeshSun, RtxMode, RtxPipelines}, water::WaterPasses};

/// The four-sample traced variant, also used by the historical warm-up fixtures.
#[cfg(feature = "rtx")]
pub(crate) fn app_sun_mode() -> Option<RtxMode> {
    use cubarium_gpu::wgpu_backend::render_core::{CoreLook, SunPath};
    CoreLook { sun: SunPath::HardwarePlantMarch, ..CoreLook::four_samples() }.hardware_sun_mode()
}

#[cfg(feature = "rtx")]
fn water_passes(look: WaterLook) -> WaterPasses {
    match look {
        WaterLook::Today => WaterPasses::Today,
        WaterLook::Weather | WaterLook::Calm | WaterLook::Lake | WaterLook::Lively => WaterPasses::Screen,
    }
}

/// Both sample counts, just the configured water. A later change warms the
/// missing water passes on demand in [`hardware_sun_for`].
#[cfg(feature = "rtx")]
fn warm_sampling_modes(gpu: &Gpu, mesh: &MeshPipelines, look: WaterLook) {
    let water = water_passes(look);
    if let Some(base) = app_sun_mode() {
        for multisampled in [false, true] {
            let mode = RtxMode { multisampled, ..base };
            if !STOPPING.load(Ordering::SeqCst) && claim_hardware_sun(gpu, mesh, mode, water) {
                build_hardware_sun(gpu, mesh, mode, water);
            }
        }
    }
}

/// What one hardware sun build is for: the device, the mesh pipelines, the mode.
#[cfg(feature = "rtx")]
type RtxKey = (u64, MeshPipelines, RtxMode);

/// The hardware sun's pipelines compiled in this process (one set a device and mesh
/// pipelines, holding every mode built for them), the modes being compiled and those that
/// failed.
#[cfg(feature = "rtx")]
struct RtxStore {
    ready: Vec<RtxPipelines>,
    building: Vec<RtxKey>,
    /// Which sampling mode is compiling the receivers shared by both.
    receivers: Vec<RtxKey>,
    failed: Vec<(RtxKey, WaterPasses)>,
}

#[cfg(feature = "rtx")]
static RTX: Mutex<RtxStore> = Mutex::new(RtxStore {
    ready: Vec::new(), building: Vec::new(), receivers: Vec::new(), failed: Vec::new(),
});

#[cfg(feature = "rtx")]
static RECEIVERS_DONE: Condvar = Condvar::new();

#[cfg(feature = "rtx")]
impl RtxStore {
    fn claim_receivers(&mut self, id: u64, mesh: &MeshPipelines, mode: RtxMode) -> bool {
        if self.receivers.iter().any(|(other, m, _)| *other == id && m.same(mesh)) {
            return false;
        }
        self.receivers.push((id, mesh.clone(), mode));
        true
    }

    fn finish(&mut self, id: u64, mesh: &MeshPipelines, mode: RtxMode) {
        self.building.retain(|k| !same_key(k, id, mesh, mode));
        self.receivers.retain(|k| !same_key(k, id, mesh, mode));
        RECEIVERS_DONE.notify_all();
    }
}

#[cfg(feature = "rtx")]
fn same_key(k: &RtxKey, gpu: u64, mesh: &MeshPipelines, mode: RtxMode) -> bool {
    k.0 == gpu && k.1.same(mesh) && k.2 == mode
}

/// How many hardware sun builds this process has started ([`build_hardware_sun`]).
#[cfg(all(test, feature = "rtx"))]
pub(crate) fn rtx_builds() -> usize {
    RTX_BUILDS.load(Ordering::SeqCst)
}

/// The hardware sun's pipelines for meshes drawn with `mesh` on `gpu` in `mode`, when
/// compiled. Never blocks on a build: when nobody has started one (a core whose pipelines no
/// warm-up built, or a mode the warm-up did not compile, WARM-KEY), one starts on a thread of
/// its own and this returns `None` until it is done. `None` too on a device without ray
/// queries, or after a failed build (the march draws the sun).
#[cfg(feature = "rtx")]
pub(crate) fn hardware_sun_for(gpu: &Arc<Gpu>, mesh: &MeshPipelines, mode: RtxMode, water: WaterPasses) -> Option<RtxPipelines> {
    if !gpu.ray_queries() {
        return None;
    }
    {
        let store = RTX.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = store.ready.iter().find(|p| p.fits(gpu, mesh) && p.has_for_water(mode, water)) {
            return Some(p.clone());
        }
    }
    if claim_hardware_sun(gpu, mesh, mode, water) {
        let (theirs, built) = ((gpu.clone(), mesh.clone()), mesh.clone());
        let started = spawn_fallback(
            "cubarium-rtx-warm",
            move || {
                lower_priority();
                build_hardware_sun(&theirs.0, &theirs.1, mode, water);
            },
            |e| eprintln!("cubarium free camera: no hardware sun warm-up thread ({e}); the sun stays marched"),
        );
        if !started {
            // Not started (stopping, or no thread): the claim is given up as failed, so the
            // key is never left `building` and the sun stays marched.
            let mut store = RTX.lock().unwrap_or_else(|e| e.into_inner());
            store.building.retain(|k| !same_key(k, gpu.id(), &built, mode));
            store.failed.push(((gpu.id(), built, mode), water));
        }
    }
    None
}

/// Take the build of the hardware sun's pipelines for `mesh` on `gpu` in `mode` on: true when
/// nobody has built, is building or failed to build them (the caller then must call
/// [`build_hardware_sun`]).
#[cfg(feature = "rtx")]
fn claim_hardware_sun(gpu: &Gpu, mesh: &MeshPipelines, mode: RtxMode, water: WaterPasses) -> bool {
    if !gpu.ray_queries() {
        return false;
    }
    let mut store = RTX.lock().unwrap_or_else(|e| e.into_inner());
    // A switch mid-build asks again next frame. Finish this mode once, then
    // reuse its sun passes. A failed water look leaves the other available.
    if store.building.iter().any(|k| same_key(k, gpu.id(), mesh, mode))
        || store.failed.iter().any(|(k, w)| *w == water && same_key(k, gpu.id(), mesh, mode))
        || store.ready.iter().any(|p| p.fits(gpu, mesh) && p.has_for_water(mode, water))
    {
        return false;
    }
    store.building.push((gpu.id(), mesh.clone(), mode));
    true
}

/// Compile the hardware sun's pipelines for `mode` a [`claim_hardware_sun`] took on, and
/// publish them (or the failure: the sun then stays marched): a first set, or the set already
/// here with `mode` added (WARM-KEY: only the modes asked for are compiled). Blocks for as
/// long as the driver takes.
#[cfg(feature = "rtx")]
fn build_hardware_sun(gpu: &Gpu, mesh: &MeshPipelines, mode: RtxMode, water: WaterPasses) {
    struct Unwound<'a>(Option<(u64, &'a MeshPipelines, RtxMode, WaterPasses)>);
    impl Drop for Unwound<'_> {
        fn drop(&mut self) {
            if let Some((id, mesh, mode, water)) = self.0.take() {
                let mut store = RTX.lock().unwrap_or_else(|e| e.into_inner());
                store.finish(id, mesh, mode);
                store.failed.push(((id, mesh.clone(), mode), water));
            }
        }
    }
    let mut unwound = Unwound(Some((gpu.id(), mesh, mode, water)));
    // Reserve the receivers before the first mesh compile when they can run
    // together. A racing sample count still gets to start its own mesh at once.
    let parallel = mode.sun == MeshSun::HardwarePlantMarch && cubarium_gpu::pipeline_cache::ray_query_compiles() > 1;
    let mut store = RTX.lock().unwrap_or_else(|e| e.into_inner());
    let base = store.ready.iter().find(|p| p.fits(gpu, mesh)).cloned();
    let early = parallel && base.is_none() && !STOPPING.load(Ordering::SeqCst) && store.claim_receivers(gpu.id(), mesh, mode);
    drop(store);
    let at = Instant::now();
    RTX_BUILDS.fetch_add(1, Ordering::SeqCst);
    let made = match &base {
        Some(b) => b.with_modes_for_water(gpu, &[mode], water),
        None if early => RtxPipelines::build_plant_march(gpu, mesh, mode.multisampled, water),
        None => RtxPipelines::build_for_water(gpu, mesh, &[mode], water),
    }.and_then(|mut p| {
        if mode.sun != MeshSun::HardwarePlantMarch {
            return Ok(p);
        }
        if !early {
            // Only the warm worker waits. Reuse the winner's receivers or
            // take over if it failed or unwound.
            let mut store = RTX.lock().unwrap_or_else(|e| e.into_inner());
            while !store.claim_receivers(gpu.id(), mesh, mode) {
                store = RECEIVERS_DONE.wait(store).unwrap_or_else(|e| e.into_inner());
            }
            if let Some(ready) = store.ready.iter().find(|q| q.fits(gpu, mesh)) {
                p.absorb(ready);
            }
        }
        if STOPPING.load(Ordering::SeqCst) {
            anyhow::bail!("shutting down before the hardware sun receivers compiled");
        }
        p.warm_plant_march_receivers(gpu)?;
        Ok(p)
    });
    let ms = at.elapsed().as_secs_f64() * 1e3;
    unwound.0 = None;
    let mut store = RTX.lock().unwrap_or_else(|e| e.into_inner());
    store.finish(gpu.id(), mesh, mode);
    match made {
        Ok(p) => {
            eprintln!("cubarium free camera: the hardware sun's pipelines ({mode:?}, water {water:?}) compiled in {ms:.0} ms");
            // One set a device and mesh: another mode finished meanwhile is kept.
            match store.ready.iter_mut().find(|q| q.fits(gpu, mesh)) {
                Some(q) => q.absorb(&p),
                None => store.ready.push(p),
            }
        }
        Err(e) => {
            eprintln!("cubarium free camera: compiling the hardware sun's pipelines ({mode:?}, water {water:?}) failed ({ms:.0} ms), the sun stays marched: {e:#}");
            store.failed.push(((gpu.id(), mesh.clone(), mode), water));
        }
    }
    drop(store);
    save_now(gpu, "the hardware sun's build");
}

// --- FINE-RIG Arm LIVE's pipelines (LIVE-WARM) --------------------------------------------

use cubarium_gpu::wgpu_backend::render_core::LivePipelines;

/// What one LIVE build is for: device, world layout, effect switches, wrap
/// ([`LivePipelines::key`]).
type LiveKey = (u64, wgpu::BindGroupLayout, [bool; cubarium_gpu::wgpu_backend::shader::SPEC_IDS], bool);

struct LiveStore {
    ready: Vec<LivePipelines>,
    building: Vec<LiveKey>,
    failed: Vec<LiveKey>,
}

/// LIVE's pipelines compiled in this process, those being compiled and those that failed.
static LIVE: Mutex<LiveStore> = Mutex::new(LiveStore { ready: Vec::new(), building: Vec::new(), failed: Vec::new() });

/// **FINE-RIG Arm LIVE's pipelines for `renderer`'s world on `gpu`, when compiled** (LIVE-WARM).
/// Never blocks on a build: the first call for a world starts one on a fallback warm-up thread
/// ([`spawn_fallback`], joined by [`stop`] and [`quiesce`]) and this returns `None` until it is
/// done; the fine pass meanwhile keeps the rig's animals in SKIN, so the first switch to LIVE
/// never stalls a frame (it cost 0.74 s on the frame path, LIVE-APP 2026-10-25). `None` for
/// good after a failed build (the animals stay SKIN; the failure is printed once).
pub(crate) fn live_for(gpu: &Arc<Gpu>, renderer: &VoxelRenderer) -> Option<LivePipelines> {
    let key = LivePipelines::key_of(gpu, renderer);
    {
        let mut store = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = store.ready.iter().find(|p| p.fits(gpu, renderer)) {
            return Some(p.clone());
        }
        if store.building.contains(&key) || store.failed.contains(&key) {
            return None;
        }
        store.building.push(key.clone());
    }
    let (theirs, layout, params) = (gpu.clone(), renderer.world_layout().clone(), renderer.params());
    let built = key.clone();
    let started = spawn_fallback(
        "cubarium-live-warm",
        move || {
            lower_priority();
            build_live(&theirs, &layout, &params, built);
        },
        |e| eprintln!("cubarium fine pass: no LIVE warm-up thread ({e}); the animals stay SKIN"),
    );
    if !started {
        // Not started (stopping, or no thread): the claim is given up as failed, so the key is
        // never left `building`.
        let mut store = LIVE.lock().unwrap_or_else(|e| e.into_inner());
        store.building.retain(|k| *k != key);
        store.failed.push(key);
    }
    None
}

/// Compile LIVE's pipelines a [`live_for`] took on, and publish them (or the failure).
fn build_live(gpu: &Gpu, layout: &wgpu::BindGroupLayout, params: &VoxelParams, key: LiveKey) {
    /// A build that unwinds is published as failed, so no fine pass waits on it.
    struct Unwound(Option<LiveKey>);
    impl Drop for Unwound {
        fn drop(&mut self) {
            if let Some(key) = self.0.take() {
                let mut store = LIVE.lock().unwrap_or_else(|e| e.into_inner());
                store.building.retain(|k| *k != key);
                store.failed.push(key);
            }
        }
    }
    let mut unwound = Unwound(Some(key.clone()));
    let at = Instant::now();
    let made = LivePipelines::build(gpu, layout, params);
    #[cfg(test)]
    compiled_for(at);
    let ms = at.elapsed().as_secs_f64() * 1e3;
    unwound.0 = None;
    let mut store = LIVE.lock().unwrap_or_else(|e| e.into_inner());
    store.building.retain(|k| *k != key);
    match made {
        Ok(p) => {
            eprintln!("cubarium fine pass: LIVE's pipelines compiled in the background in {ms:.0} ms");
            store.ready.push(p);
        }
        Err(e) => {
            eprintln!("cubarium fine pass: compiling LIVE's pipelines failed ({ms:.0} ms), the animals stay SKIN: {e:#}");
            store.failed.push(key);
        }
    }
    drop(store);
    save_now(gpu, "LIVE's build");
}

// --- LIVE's arm (LIVE-WARM-2) ---------------------------------------------------------------

use cubarium_gpu::wgpu_backend::render_core::LiveArm;

/// One LIVE arm being made off the frame path ([`live_arm`]): `None` while it is made, then
/// the arm (taken once, [`take_live_arm`]) or the failure.
pub(crate) type LiveArmSlot = Arc<Mutex<Option<std::result::Result<LiveArm, ()>>>>;

/// **FINE-RIG Arm LIVE's arm made on a fallback warm-up thread** (LIVE-WARM-2): `pipes` with
/// `rig` uploaded (world voxels of `unit_m` metres) and the arm's buffers made, which cost
/// 20 ms on the first frame drawing LIVE. Asked for when a switch to LIVE is first asked, not
/// before, so a session that stays SKIN holds none of its ~122 MiB. Never blocks; joined by
/// [`stop`] and [`quiesce`] as every fallback is ([`spawn_fallback`]). A failure (or no thread)
/// is printed once and kept in the slot: the animals stay SKIN.
pub(crate) fn live_arm(gpu: &Arc<Gpu>, pipes: LivePipelines, rig: Arc<cubarium_gpu::frig::Rig>, unit_m: f32) -> LiveArmSlot {
    let slot: LiveArmSlot = Default::default();
    let (theirs, out) = (gpu.clone(), slot.clone());
    let started = spawn_fallback(
        "cubarium-live-arm",
        move || {
            /// A build that unwinds is published as failed, so no fine pass waits on it.
            struct Unwound(Option<LiveArmSlot>);
            impl Drop for Unwound {
                fn drop(&mut self) {
                    if let Some(slot) = self.0.take() {
                        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Err(()));
                    }
                }
            }
            let mut unwound = Unwound(Some(out.clone()));
            // At normal priority (unlike the compiles): a switch the viewer asked for waits on
            // it, and it is ~20 ms of buffer making and upload, not seconds of compiling.
            let at = Instant::now();
            let made = LiveArm::build(&theirs, &pipes, rig, unit_m);
            let ms = at.elapsed().as_secs_f64() * 1e3;
            unwound.0 = None;
            let made = match made {
                Ok(arm) => {
                    eprintln!("cubarium fine pass: LIVE's arm made in the background in {ms:.1} ms ({} MiB)", arm.bytes() >> 20);
                    Ok(arm)
                }
                Err(e) => {
                    eprintln!("cubarium fine pass: making LIVE's arm failed ({ms:.0} ms), the animals stay SKIN: {e:#}");
                    Err(())
                }
            };
            *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(made);
        },
        |e| eprintln!("cubarium fine pass: no LIVE arm thread ({e}); the animals stay SKIN"),
    );
    if !started {
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Err(()));
    }
    slot
}

/// The arm [`live_arm`] made, once (`None` while it is made, after a failure, and once taken).
pub(crate) fn take_live_arm(slot: &LiveArmSlot) -> Option<LiveArm> {
    let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
    match s.take() {
        Some(Ok(arm)) => Some(arm),
        other => {
            *s = other;
            None
        }
    }
}

#[cfg(test)]
#[path = "warm_tests.rs"]
pub(crate) mod warm_tests;

#[cfg(test)]
mod ordinary_water_tests {
    use super::*;
    use cubarium_gpu::wgpu_backend::mesh_core::water::WaterPasses::{Both, Screen, Today};

    #[test]
    fn ordinary_water_warms_the_camera_choice_including_invalid_tuning() {
        for preset in [WaterLook::Calm, WaterLook::Lake, WaterLook::Lively, WaterLook::Weather, WaterLook::Today] {
            let config = WaterConfig { look: preset, ..Default::default() };
            let (look, selected) = initial_water(&config);
            assert_eq!(selected, preset);
            assert_eq!(look.water_passes(), if preset == WaterLook::Today { Today } else { Screen });
        }
        let mut invalid = WaterConfig { look: WaterLook::Lake, ..Default::default() };
        invalid.tune.insert("unknown".into(), toml::Value::Float(1.0));
        let (look, selected) = initial_water(&invalid);
        assert_eq!((look.water_passes(), selected), (Today, WaterLook::Today));
    }

    #[test]
    fn ordinary_water_switch_keeps_drawing_and_publishes_to_existing_and_rebound_cores() {
        use cubarium_gpu::target::Headless;
        use cubarium_gpu::voxel::{SLOW_PLANES, VoxelStaging, VoxelTexel, VoxelTextures, write_upload};
        use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, Primary, RenderCore, SunPath};
        let gpu = match Gpu::open_with_cache_dir(None) {
            Ok(g) => g,
            Err(e) => { eprintln!("skipped: no GPU device ({e:#})"); return; }
        };
        let mut cfg = VoxelConfig { lighting: crate::voxel::Lighting::Lit, px_per_voxel: 4, ..Default::default() };
        let (w, h, d) = (32, 16, 12);
        (cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth) = (w, h, d);
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world).unwrap();
        let mut p = params_of(&cfg, proj, true);
        p.plants = None;
        let mut cells = vec![VoxelTexel::default(); (w * h * d) as usize];
        for z in 0..d {
            for x in 0..w {
                cells[VoxelStaging::index(w, h, x, 0, z)] = VoxelTexel::pack(1, 0, 0., true, 0., 0);
                cells[VoxelStaging::index(w, h, x, 1, z)] = VoxelTexel::pack(0, 0, 0.8, false, 0., 0);
            }
        }
        let staged = || {
            let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).unwrap();
            assert!(r.stage([1; SLOW_PLANES], |st| {
                st.owed.mark_full();
                write_upload(&cells, w, h, d, st.owed, st.voxels, st.carried);
                st.sky.fill(255);
            }));
            Headless::new(&gpu, &r).unwrap().draw(&gpu, &mut r, ()).unwrap();
            r
        };
        let (world, replacement) = (staged(), staged());
        let size = (48, 32);
        let view = CoreCamera::orthographic([16., 1., 6.], 0., 80., 10.).view(size);
        let water = |preset| initial_water(&WaterConfig { look: preset, ..Default::default() }).0;
        let (screen, today) = (water(WaterLook::Weather), water(WaterLook::Today));
        for (first, next) in [(screen, today), (today, screen)] {
            let pipes = CorePipelines::build_base_with_water(&gpu, world.world_layout(), &p, Some(&first)).unwrap();
            assert!(pipes.fits(&replacement));
            let mut core = RenderCore::with_pipelines(&gpu, &world, &pipes).unwrap();
            pipes.warm_map(&gpu);
            core.sync_meshes(&gpu, &world, &cells).unwrap();
            let worker = pipes.mesh().clone();
            let want = next.water_passes();
            assert!(worker.has_water(first.water_passes()) && !worker.has_water(want));
            #[cfg(feature = "gpu-counters")]
            let count = || gpu.device.get_internal_counters().hal.compute_pipelines.read();
            #[cfg(feature = "gpu-counters")]
            let before = count();

            // Hold the worker between its claim and publication. Another world can
            // request the same switch and both sample counts must still draw.
            let mut pending = next;
            assert_eq!(worker.select_water(&mut pending, None), Some(want));
            assert_eq!(pending, first);
            let previous = if want == Today { water(WaterLook::Lake) } else { first };
            for samples in [1, 4] {
                let edit = CoreLook { primary: Primary::Mesh { samples }, sun: SunPath::March, camera_epoch: 9, ..next };
                let mut frame = edit;
                assert_eq!(core.mesh_pipelines().select_water(&mut frame, Some(&previous)), None);
                assert_eq!(frame, CoreLook { water_screen: previous.water_screen, water_weather: previous.water_weather, ..edit });
                core.render(&gpu, &world, &view, frame, size).unwrap();
            }
            assert!(!worker.has_water(want));
            #[cfg(feature = "gpu-counters")]
            assert_eq!(count(), before, "the frame built a pipeline");
            worker.warm_water_look(&gpu, want).unwrap();
            assert!(pipes.mesh().has_water(Both) && core.mesh_pipelines().has_water(Both));
            core.rebind(&gpu, &replacement);
            core.rebuild_bricks(&gpu).unwrap();
            core.sync_meshes(&gpu, &replacement, &cells).unwrap();
            for look in [next, first] {
                let mut frame = look;
                assert_eq!(core.mesh_pipelines().select_water(&mut frame, None), None);
                assert_eq!(frame, look);
                core.render(&gpu, &replacement, &view, frame, size).unwrap();
            }
            #[cfg(feature = "gpu-counters")]
            assert_eq!(count(), before + if want == Today { 4 } else { 2 }, "only the missing water passes");
            assert!(gpu.take_errors().is_empty());
        }
    }
}

#[cfg(test)]
#[path = "warm_key_tests.rs"]
mod warm_key_tests;

// BLANK-START: lowered until a world waits (independent pass).
#[cfg(test)]
#[path = "warm_indep_tests.rs"]
mod warm_indep_tests;

// TEST-WAITS: the test deadline stops for compiles and runs for real waiting (independent pass).
#[cfg(test)]
#[path = "warm_deadline_indep_tests.rs"]
mod warm_deadline_indep_tests;

#[cfg(test)]
mod completion_tests {
    use super::*;

    /// ASTRA R1: **stop joins a fallback warm-up before it clears the stores, and admits none
    /// after**; a fallback whose thread cannot start hands its claim back through the caller
    /// and leaves no thread. A fallback held mid-build by a channel: stop's clearing does not
    /// run while it is held, and when it runs it sees the build finished. Rejects a fallback
    /// thread nobody joins (the clearing would run at once and a late build refill the stores)
    /// and one admitted after stop.
    #[test]
    fn stop_joins_a_fallback_warm_up_before_clearing_and_admits_none_after() {
        use std::sync::mpsc;
        FAIL_FALLBACK_SPAWN.store(true, Ordering::SeqCst);
        let mut gave_up = false;
        assert!(!spawn_fallback("fallback-unstarted", || panic!("an unstarted fallback ran"), |_| gave_up = true));
        FAIL_FALLBACK_SPAWN.store(false, Ordering::SeqCst);
        assert!(gave_up, "a failed spawn did not hand its claim back");
        assert!(FALLBACKS.lock().unwrap().is_empty(), "a failed spawn left a thread");

        let (release, held) = mpsc::channel::<()>();
        let built = Arc::new(AtomicBool::new(false));
        let b = built.clone();
        assert!(spawn_fallback(
            "fallback-held",
            move || {
                held.recv().unwrap();
                b.store(true, Ordering::SeqCst);
            },
            |e| panic!("{e}")
        ));
        let (cleared, clearing) = mpsc::channel::<bool>();
        let seen = built.clone();
        let stopper = std::thread::spawn(move || stop_then(|| cleared.send(seen.load(Ordering::SeqCst)).unwrap()));
        assert!(clearing.recv_timeout(Duration::from_millis(200)).is_err(), "the stores were cleared with the fallback mid-build");
        release.send(()).unwrap();
        assert_eq!(clearing.recv_timeout(Duration::from_secs(10)), Ok(true), "the stores were cleared before the fallback's build ended");
        stopper.join().unwrap();
        assert!(!spawn_fallback("fallback-late", || panic!("a fallback started after stop"), |e| panic!("{e}")), "admitted after stop");
        assert!(FALLBACKS.lock().unwrap().is_empty());
        STOPPING.store(false, Ordering::SeqCst);
    }
    #[test]
    fn failed_warmup_releases_the_first_live_world_waiter() {
        FAIL_WORKER.with(|flag| flag.set(true));
        assert!(start("injected".into(), &VoxelConfig::default(), (64, 64)));
        let thread = THREAD.lock().unwrap().take().unwrap();
        assert!(thread.join().is_err(), "the worker failed inside start");
        assert_eq!(WARM.state.lock().unwrap().still, Phase::Done);
        assert_eq!(WARM.state.lock().unwrap().all, Phase::Done);
        wait("injected", Pipelines::All, || panic!("a completed failed warm-up must never wait"));
        *WARM.state.lock().unwrap() = State {
            key: None, still: Phase::Done, all: Phase::Done, started: None,
        };
    }
}

/// WARM-PROGRESS-TESTS: what a renderer waiting on the warm-up hears about finished tiers
/// (the loading bar's terrain/plants steps come from it). It reports only tiers that are
/// done for its own key, at once when they already are, and a tier that finishes while it
/// waits before it returns. A private store, so no other test's warm-up is involved.
#[cfg(test)]
mod observed_tests {
    use super::*;

    fn store(key: &str, still: Phase, all: Phase) -> Warm {
        Warm { state: Mutex::new(State { key: Some(key.into()), still, all, started: None }), moved: Condvar::new(), first_live_wrap_z: OnceLock::new() }
    }

    #[test]
    fn a_load_at_startup_sets_core_order_before_a_waiter_can_arrive() {
        for hint in [None, Some(false), Some(true)] {
            let w = Warm::empty();
            assert!(reserve(&w, "k".into(), hint));
            assert_eq!(w.first_live_wrap_z.get().copied(), hint);
            assert!(!reserve(&w, "other".into(), Some(true)));
            assert_eq!(w.first_live_wrap_z.get().copied(), hint);
            assert!(!reserve(&w, "k".into(), Some(false)));
            assert_eq!(w.first_live_wrap_z.get().copied(), Some(hint.unwrap_or(false)));
        }
    }

    #[test]
    fn only_the_first_live_waiter_for_this_config_picks_core_order() {
        for wrap_z in [false, true] {
            let w = store("k", Phase::Running, Phase::Running);
            let request = |key, want, hint| {
                wait_observed_in(&w, key, want, hint, || true, |_, _| {});
            };
            request("other", Pipelines::All, Some(!wrap_z));
            request("k", Pipelines::Still, Some(!wrap_z));
            request("k", Pipelines::All, None);
            assert_eq!(w.first_live_wrap_z.get(), None);
            request("k", Pipelines::All, Some(wrap_z));
            request("k", Pipelines::All, Some(!wrap_z));
            assert_eq!(w.first_live_wrap_z.get(), Some(&wrap_z));
        }
    }

    #[test]
    fn wait_observed_reports_only_finished_tiers_of_its_own_key() {
        let deadline = Instant::now() + Duration::from_secs(10);
        let give_up = || Instant::now() > deadline;

        // Still compiled, All running: a still-wanting renderer hears exactly that, at once.
        let w = store("k", Phase::Done, Phase::Running);
        let mut heard = Vec::new();
        wait_observed_in(&w, "k", Pipelines::Still, None, give_up, |t, a| heard.push((t, a)));
        assert!(!heard.is_empty(), "a finished tier went unreported");
        assert!(heard.iter().all(|&h| h == (true, false)), "reported {heard:?} for still done, all running");

        // Another config's warm-up compiled nothing this renderer can use.
        let w = store("other", Phase::Done, Phase::Done);
        let mut heard = Vec::new();
        wait_observed_in(&w, "k", Pipelines::All, None, give_up, |t, a| heard.push((t, a)));
        assert!(heard.iter().all(|&h| h == (false, false)), "another key's tiers reported {heard:?}");

        // All finishes while the renderer waits for it: heard before the wait returns.
        let w = store("k", Phase::Done, Phase::Running);
        let mut heard = Vec::new();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                w.state.lock().unwrap().all = Phase::Done;
                w.moved.notify_all();
            });
            wait_observed_in(&w, "k", Pipelines::All, None, give_up, |t, a| heard.push((t, a)));
        });
        assert!(Instant::now() <= deadline, "the waiter only returned at its give-up deadline");
        assert_eq!(heard.last(), Some(&(true, true)), "the finished All tier went unreported: {heard:?}");
        assert!(heard.iter().all(|&(t, _)| t), "still was done throughout: {heard:?}");
    }
}
