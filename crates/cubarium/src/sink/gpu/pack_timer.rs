//! Per-phase pack times: `pack-profile` or cached `CUBARIUM_PACK_LAPS=1`.
//! When disabled, each hook checks one cached boolean and reads no clock.

/// Close the current phase under `$name` when measurement is enabled.
macro_rules! lap {
    ($name:expr) => {
        if $crate::sink::gpu::pack_timer::enabled() { $crate::sink::gpu::pack_timer::mark($name); }
    };
}
pub(crate) use lap;

/// Record a count for this pack under `$name` when measurement is enabled.
macro_rules! count {
    ($name:expr, $n:expr) => {
        if $crate::sink::gpu::pack_timer::enabled() { $crate::sink::gpu::pack_timer::tally($name, $n as f64); }
    };
}
pub(crate) use count;

thread_local! {
    static T: std::cell::RefCell<(std::time::Instant, Vec<(&'static str, f64)>)> =
        std::cell::RefCell::new((std::time::Instant::now(), Vec::new()));
}

/// Cached opt-in; also enabled by the profiling feature.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    cfg!(feature = "pack-profile") || *ON.get_or_init(|| std::env::var("CUBARIUM_PACK_LAPS").as_deref() == Ok("1"))
}

/// HOOK-MEASURE: `CUBARIUM_HOOK_SERIAL=1` (read once, off by default): the per-tick world
/// copy runs its parts one after another, each in its own `pool.install`, so each part's lap
/// is its own wall time. A diagnostic: what the copy emits is the same either way.
pub fn hook_serial() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("CUBARIUM_HOOK_SERIAL").as_deref() == Ok("1"))
}

/// HOOK-MEASURE: one part run alone on a pool: its wall ms, and the pool threads' summed CPU
/// ms and run-queue wait ms across it (`/proc/thread-self/schedstat` on each pool thread;
/// zero where unreadable or when `sched` is off). Anything else running on the same pool at
/// the time (the encoder's fan-out) is counted in too.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartTime {
    pub wall: f64,
    pub cpu: f64,
    pub wait: f64,
}

/// Run `f` inside `pool` alone and time it ([`PartTime`]); `sched`: also read the pool
/// threads' CPU and wait around it.
pub fn pool_part<R: Send>(pool: &rayon::ThreadPool, sched: bool, f: impl FnOnce() -> R + Send) -> (R, PartTime) {
    let before = if sched { pool_sched(pool) } else { (0, 0) };
    let t = std::time::Instant::now();
    let r = pool.install(f);
    let wall = t.elapsed().as_secs_f64() * 1e3;
    let after = if sched { pool_sched(pool) } else { (0, 0) };
    let ms = |a: u64, b: u64| a.saturating_sub(b) as f64 * 1e-6;
    (r, PartTime { wall, cpu: ms(after.0, before.0), wait: ms(after.1, before.1) })
}

/// The pool's threads' summed (ns on a CPU, ns waiting on a run queue).
fn pool_sched(pool: &rayon::ThreadPool) -> (u64, u64) {
    pool.broadcast(|_| {
        let ss = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
        let mut it = ss.split_whitespace().map(|x| x.parse::<u64>().unwrap_or(0));
        (it.next().unwrap_or(0), it.next().unwrap_or(0))
    })
    .into_iter()
    .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
}

/// Start a pack's phases.
pub fn start() {
    if !enabled() { return; }
    T.with(|t| {
        let mut t = t.borrow_mut();
        t.0 = std::time::Instant::now();
        t.1.clear();
    });
}

#[doc(hidden)]
pub fn mark(name: &'static str) {
    T.with(|t| {
        let mut t = t.borrow_mut();
        let now = std::time::Instant::now();
        let ms = (now - t.0).as_secs_f64() * 1e3;
        t.0 = now;
        match t.1.iter_mut().find(|(n, _)| *n == name) {
            Some(p) => p.1 += ms,
            None => t.1.push((name, ms)),
        }
    });
}

#[doc(hidden)]
pub fn tally(name: &'static str, n: f64) {
    T.with(|t| t.borrow_mut().1.push((name, n)));
}

/// The last pack's phases, ms, in the order they first closed (and its counts, named `#…`).
pub fn phases() -> Vec<(&'static str, f64)> {
    if enabled() { T.with(|t| t.borrow().1.clone()) } else { Vec::new() }
}

/// `CUBARIUM_RENDER_TIMING`: whether a renderer's start-up stages (device, textures,
/// pack, sky plane, shafts, first frames) are written to stderr.
pub fn render_timing_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_RENDER_TIMING").is_some())
}

/// One line of [`render_timing_on`]'s log: milliseconds since the first line, then `what`.
pub fn render_timing(what: std::fmt::Arguments<'_>) {
    static ORIGIN: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    if render_timing_on() {
        let at = ORIGIN.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1e3;
        eprintln!("cubarium timing +{at:.0}ms {what}");
    }
}
