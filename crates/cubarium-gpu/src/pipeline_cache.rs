//! Device-resident pipelines and an adapter-keyed, atomically saved driver cache.
#![deny(unsafe_code)]
use anyhow::Result;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

static DIRECTORY: Mutex<Option<PathBuf>> = Mutex::new(None);
static CONFIGURED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Set the application-owned disk cache before opening the first device.
pub fn set_dir(dir: Option<PathBuf>) {
    *DIRECTORY.lock().unwrap_or_else(|e| e.into_inner()) = dir;
    CONFIGURED.store(true, Ordering::Release);
}
pub fn use_dir(default: Option<PathBuf>) {
    set_dir(match std::env::var_os("CUBARIUM_PIPELINE_CACHE") {
        Some(v) if v.is_empty() => None,
        Some(v) => Some(PathBuf::from(v)),
        None => default,
    });
}
pub fn dir() -> Option<PathBuf> {
    DIRECTORY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub pipelines: usize,
    pub shader_modules: usize,
    pub layouts: usize,
    pub hits: usize,
    pub misses: usize,
}
/// Native cache bytes saved to disk, when the backend supports them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Saved {
    pub grew: bool,
    pub bytes: usize,
    pub written: bool,
}
pub fn save(gpu: &crate::Gpu) -> Result<Saved> {
    match &gpu.disk_cache {
        Some(cache) => cache.save(),
        None => Ok(Saved::default()),
    }
}

/// Whether pipelines were created with the disk cache since the last save began (a save
/// then may grow the file). Two atomic loads.
pub fn unsaved(gpu: &crate::Gpu) -> bool {
    gpu.disk_cache
        .as_ref()
        .is_some_and(|d| d.uses.load(Ordering::Acquire) > d.claim.started.load(Ordering::Acquire))
}

/// **Save the disk cache soon, off the calling thread, when it may have grown**: for the
/// frame path, so a process killed later keeps what it compiled up to here. Returns at once
/// (two atomic loads) unless pipelines were created with the cache since the last save began;
/// then, unless a save started here is still running (the next call looks again), the
/// creations are claimed and the save runs on a thread of its own, which [`join_saves`]
/// joins; `report` gets its result and how long it took. True when a save started.
pub fn save_soon(
    gpu: &crate::Gpu,
    report: impl FnOnce(Result<Saved>, std::time::Duration) + Send + 'static,
) -> bool {
    let Some(disk) = &gpu.disk_cache else {
        return false;
    };
    let uses = disk.uses.load(Ordering::Acquire);
    if uses <= disk.claim.started.load(Ordering::Acquire) {
        return false;
    }
    let saving = disk.clone();
    soon(&SAVES, &disk.claim, uses, move || {
        let at = std::time::Instant::now();
        let saved = saving.save();
        report(saved, at.elapsed());
    })
}

/// Join every save [`save_soon`] started (one started meanwhile too), so none outlives the
/// caller: for the app's unload (`warm::stop`; a thread left running in an unloaded library
/// crashes the app) and before a device's own last save.
pub fn join_saves() {
    join_all(&SAVES);
}
fn join_all(list: &Saves) {
    loop {
        let saves = std::mem::take(&mut *list.lock().unwrap_or_else(|e| e.into_inner()));
        if saves.is_empty() {
            return;
        }
        for save in saves {
            let _ = save.join();
        }
    }
}

/// The threads [`save_soon`] started, for [`join_saves`].
static SAVES: Saves = Mutex::new(Vec::new());
type Saves = Mutex<Vec<std::thread::JoinHandle<()>>>;

/// How many of a disk cache's pipeline creations ([`Disk::uses`]) the last save started had
/// seen: a later save is only worth starting for more.
#[derive(Default)]
pub(crate) struct Claim {
    started: AtomicUsize,
}
impl Claim {
    /// A save starting now covers `uses` creations: true when no save started before
    /// covered as many (exactly one of racing callers wins).
    fn take(&self, uses: usize) -> bool {
        self.started.fetch_max(uses, Ordering::AcqRel) < uses
    }
}

/// [`save_soon`]'s rule, apart from the device: start `save` on a thread of its own, kept in
/// `list` for [`join_saves`], when `uses` is more than any save started under `claim` saw and
/// no save in `list` is still running. True when it started.
fn soon(list: &Saves, claim: &Claim, uses: usize, save: impl FnOnce() + Send + 'static) -> bool {
    if uses <= claim.started.load(Ordering::Acquire) {
        return false;
    }
    let mut saves = list.lock().unwrap_or_else(|e| e.into_inner());
    saves.retain(|t| !t.is_finished());
    // One at a time: a pile of saves of a cache still growing (a cold warm-up beside the
    // frames) would each serialise it whole. The next frame claims what this one leaves.
    if !saves.is_empty() || !claim.take(uses) {
        return false;
    }
    match std::thread::Builder::new()
        .name("cubarium-cache-save".into())
        .spawn(save)
    {
        Ok(t) => {
            saves.push(t);
            true
        }
        Err(e) => {
            // Claimed but not saved: the next creation, or the device's last save, saves.
            eprintln!("cubarium: no pipeline cache save thread: {e}");
            false
        }
    }
}

type Entries<K, V> = Mutex<HashMap<K, Arc<OnceLock<V>>>>;
fn entry<K: std::hash::Hash + Eq, V>(map: &Entries<K, V>, key: K) -> Arc<OnceLock<V>> {
    map.lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_default()
        .clone()
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct LayoutKey {
    groups: Vec<Option<wgpu::BindGroupLayout>>,
    immediate_size: u32,
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct StageKey {
    module: wgpu::ShaderModule,
    entry: Option<String>,
    constants: Vec<(String, u64)>,
    zero: bool,
}
impl StageKey {
    fn new(
        module: &wgpu::ShaderModule,
        name: Option<&str>,
        options: &wgpu::PipelineCompilationOptions<'_>,
    ) -> Self {
        Self {
            module: module.clone(),
            entry: name.map(str::to_owned),
            constants: options
                .constants
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_bits()))
                .collect(),
            zero: options.zero_initialize_workgroup_memory,
        }
    }
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct VertexBufferKey {
    stride: u64,
    step: wgpu::VertexStepMode,
    attributes: Vec<wgpu::VertexAttribute>,
}
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct RenderKey {
    layout: Option<wgpu::PipelineLayout>,
    vertex: StageKey,
    buffers: Vec<Option<VertexBufferKey>>,
    fragment: Option<(StageKey, Vec<Option<wgpu::ColorTargetState>>)>,
    primitive: wgpu::PrimitiveState,
    depth: Option<wgpu::DepthStencilState>,
    multisample: wgpu::MultisampleState,
    multiview: Option<NonZeroU32>,
}
impl RenderKey {
    fn new(d: &wgpu::RenderPipelineDescriptor<'_>) -> Self {
        Self {
            layout: d.layout.cloned(),
            vertex: StageKey::new(
                d.vertex.module,
                d.vertex.entry_point,
                &d.vertex.compilation_options,
            ),
            buffers: d
                .vertex
                .buffers
                .iter()
                .map(|b| {
                    b.as_ref().map(|b| VertexBufferKey {
                        stride: b.array_stride,
                        step: b.step_mode,
                        attributes: b.attributes.to_vec(),
                    })
                })
                .collect(),
            fragment: d.fragment.as_ref().map(|f| {
                (
                    StageKey::new(f.module, f.entry_point, &f.compilation_options),
                    f.targets.to_vec(),
                )
            }),
            primitive: d.primitive,
            depth: d.depth_stencil.clone(),
            multisample: d.multisample,
            multiview: d.multiview_mask,
        }
    }
}
#[derive(Default)]
pub(crate) struct Resident {
    shaders: Entries<String, wgpu::ShaderModule>,
    groups: Entries<Vec<wgpu::BindGroupLayoutEntry>, wgpu::BindGroupLayout>,
    layouts: Entries<LayoutKey, wgpu::PipelineLayout>,
    pipelines: Mutex<HashMap<RenderKey, Arc<Mutex<Option<wgpu::RenderPipeline>>>>>,
    hits: AtomicUsize,
    misses: AtomicUsize,
}
impl Resident {
    pub fn shader(
        &self,
        device: &wgpu::Device,
        descriptor: wgpu::ShaderModuleDescriptor<'_>,
    ) -> wgpu::ShaderModule {
        let wgpu::ShaderSource::Wgsl(ref source) = descriptor.source else {
            return device.create_shader_module(descriptor);
        };
        let slot = entry(&self.shaders, source.to_string());
        slot.get_or_init(|| device.create_shader_module(descriptor))
            .clone()
    }
    /// A module the WGSL key cannot name (an inlined naga module): cached under `key`.
    pub fn shader_keyed(
        &self,
        device: &wgpu::Device,
        key: String,
        descriptor: wgpu::ShaderModuleDescriptor<'_>,
    ) -> wgpu::ShaderModule {
        let slot = entry(&self.shaders, format!("\0{key}"));
        slot.get_or_init(|| device.create_shader_module(descriptor))
            .clone()
    }
    pub fn group(
        &self,
        device: &wgpu::Device,
        d: &wgpu::BindGroupLayoutDescriptor<'_>,
    ) -> wgpu::BindGroupLayout {
        let slot = entry(&self.groups, d.entries.to_vec());
        slot.get_or_init(|| device.create_bind_group_layout(d))
            .clone()
    }
    pub fn layout(
        &self,
        device: &wgpu::Device,
        d: &wgpu::PipelineLayoutDescriptor<'_>,
    ) -> wgpu::PipelineLayout {
        let slot = entry(
            &self.layouts,
            LayoutKey {
                groups: d.bind_group_layouts.iter().map(|l| l.cloned()).collect(),
                immediate_size: d.immediate_size,
            },
        );
        slot.get_or_init(|| device.create_pipeline_layout(d))
            .clone()
    }
    pub fn pipeline(
        &self,
        device: &wgpu::Device,
        d: &wgpu::RenderPipelineDescriptor<'_>,
        disk: Option<&Disk>,
    ) -> Result<wgpu::RenderPipeline> {
        let slot = self
            .pipelines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(RenderKey::new(d))
            .or_default()
            .clone();
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pipeline) = &*slot {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return Ok(pipeline.clone());
        }
        let pipeline = validated(device, d.label.unwrap_or("render pipeline"), || {
            Ok(compile_turn(|| render_pipeline(device, d)))
        })?;
        // Count the descriptor actually submitted to creation, including its
        // exact cache handle. Resident hits do not submit any descriptor.
        if let Some(disk) = disk.filter(|disk| d.cache == Some(&disk.cache)) {
            disk.uses.fetch_add(1, Ordering::Relaxed);
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        *slot = Some(pipeline.clone());
        Ok(pipeline)
    }
    pub fn stats(&self) -> Stats {
        Stats {
            pipelines: self.misses.load(Ordering::Relaxed),
            shader_modules: self.shaders.lock().unwrap_or_else(|e| e.into_inner()).len(),
            layouts: self.layouts.lock().unwrap_or_else(|e| e.into_inner()).len()
                + self.groups.lock().unwrap_or_else(|e| e.into_inner()).len(),
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
        }
    }
}

/// `CUBARIUM_PIPELINE_TRACE=1` (CORE-3070): a stderr line naming each pipeline just before the
/// driver compiles it, flushed, so a crash inside creation leaves that name last; and a second
/// with its creation time once it returns. Off by default.
fn trace_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("CUBARIUM_PIPELINE_TRACE").is_ok_and(|v| v == "1"))
}
fn trace(line: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "pipeline-trace: {line}");
    let _ = err.flush();
}
fn traced<R>(what: &str, create: impl FnOnce() -> R) -> R {
    trace(format_args!("create {what}"));
    let start = std::time::Instant::now();
    let r = create();
    trace(format_args!("ok {what} {} ms", start.elapsed().as_millis()));
    r
}
/// The pipeline creations inside the driver now, for [`compiling`].
static COMPILING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct Compiling;
impl Compiling {
    fn begin() -> Self {
        COMPILING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Compiling
    }
}
impl Drop for Compiling {
    fn drop(&mut self) {
        COMPILING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}
/// QUIT-COMPILE: whether a thread is inside the driver creating a pipeline. A cold creation
/// takes the better part of a minute and cannot be interrupted, so an app asked to quit
/// meanwhile leaves without joining it rather than wait.
pub fn compiling() -> bool {
    COMPILING.load(std::sync::atomic::Ordering::SeqCst) > 0
}
/// Every compute pipeline the crate creates goes through here (traced).
pub fn compute_pipeline(
    device: &wgpu::Device,
    d: &wgpu::ComputePipelineDescriptor<'_>,
) -> wgpu::ComputePipeline {
    let _compiling = Compiling::begin();
    if !trace_on() {
        return device.create_compute_pipeline(d);
    }
    let what = format!(
        "compute {:?} entry {:?} constants {}",
        d.label.unwrap_or(""),
        d.entry_point.unwrap_or(""),
        d.compilation_options.constants.len()
    );
    traced(&what, || device.create_compute_pipeline(d))
}
/// Every render pipeline the crate creates goes through here (traced).
pub fn render_pipeline(
    device: &wgpu::Device,
    d: &wgpu::RenderPipelineDescriptor<'_>,
) -> wgpu::RenderPipeline {
    let _compiling = Compiling::begin();
    if !trace_on() {
        return device.create_render_pipeline(d);
    }
    let what = format!(
        "render {:?} vertex {:?} fragment {:?} constants {}",
        d.label.unwrap_or(""),
        d.vertex.entry_point.unwrap_or(""),
        d.fragment.as_ref().map_or("", |f| f.entry_point.unwrap_or("")),
        d.vertex.compilation_options.constants.len()
            + d.fragment.as_ref().map_or(0, |f| f.compilation_options.constants.len())
    );
    traced(&what, || device.create_render_pipeline(d))
}

/// NVIDIA's first cache miss must load its shader compiler on one thread.
/// Keep main's guard: release parallel creation once that compiler is mapped.
pub(crate) fn compile_turn<R>(create: impl FnOnce() -> R) -> R {
    use std::sync::atomic::AtomicBool;
    static TURN: Mutex<()> = Mutex::new(());
    static FREE: AtomicBool = AtomicBool::new(false);
    if FREE.load(Ordering::Acquire) {
        return create();
    }
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    if FREE.load(Ordering::Acquire) {
        drop(turn);
        return create();
    }
    let result = create();
    let pending = std::fs::read_to_string("/proc/self/maps").is_ok_and(|m| {
        (m.contains("libnvidia-glcore") || m.contains("libnvidia-eglcore"))
            && !m.contains("libnvidia-rtcore")
    });
    if !pending {
        FREE.store(true, Ordering::Release);
    }
    result
}

/// APP-LEAK (2026-11-03): **at most [`ray_query_compiles`] ray-query pipelines compile at
/// once in this process**; `create` waits its turn. NVIDIA's compiler (615.78.08, wardian's
/// RTX 3070) holds gigabytes for each cold ray-query compile for minutes (the water's
/// `waterExtra` about 190 s each); the hardware sun's ~22 compiles side by side, twice where two
/// render cores warm, took the 15 GB host's app past 14 GB RSS and 13 GB swap until
/// systemd-oomd killed it, before any finished or reached a cache, every restart again.
/// Every ray-query pipeline (the mesh sun's, the water's, the plants') is created through here.
#[cfg_attr(not(feature = "rtx"), allow(dead_code))] // ray queries exist only with `rtx`
pub(crate) fn ray_query_turn<R>(create: impl FnOnce() -> R) -> R {
    ray_query_turn_of(&RAY_QUERY_TURNS, ray_query_compiles(), create)
}

/// The ray-query compiles running and the condition a waiter sleeps on, for [`ray_query_turn`].
#[cfg_attr(not(feature = "rtx"), allow(dead_code))] // ray queries exist only with `rtx`
static RAY_QUERY_TURNS: Turns = Turns { running: Mutex::new(0), freed: std::sync::Condvar::new() };

/// A counting gate: how many hold a turn, and the condition the next waits on.
#[cfg_attr(not(feature = "rtx"), allow(dead_code))] // ray queries exist only with `rtx`
pub(crate) struct Turns {
    running: Mutex<usize>,
    freed: std::sync::Condvar,
}

impl Turns {
    #[cfg(test)]
    pub(crate) const fn new() -> Turns {
        Turns { running: Mutex::new(0), freed: std::sync::Condvar::new() }
    }
}

/// [`ray_query_turn`] on `turns` with at most `limit` (at least one) holders at once. The turn
/// is given back when `create` returns or unwinds.
#[cfg_attr(not(feature = "rtx"), allow(dead_code))] // ray queries exist only with `rtx`
pub(crate) fn ray_query_turn_of<R>(turns: &Turns, limit: usize, create: impl FnOnce() -> R) -> R {
    struct Held<'a>(&'a Turns);
    impl Drop for Held<'_> {
        fn drop(&mut self) {
            let mut running = self.0.running.lock().unwrap_or_else(|e| e.into_inner());
            *running -= 1;
            drop(running);
            self.0.freed.notify_one();
        }
    }
    let limit = limit.max(1);
    let mut running = turns.running.lock().unwrap_or_else(|e| e.into_inner());
    while *running >= limit {
        running = turns.freed.wait(running).unwrap_or_else(|e| e.into_inner());
    }
    *running += 1;
    drop(running);
    let _held = Held(turns);
    create()
}

/// Physical memory a cold ray-query compile may take at its peak, bytes: the gate's
/// budget per compile running at once.
pub const RAY_QUERY_COMPILE_BYTES: u64 = 8 << 30;

/// How many ray-query pipelines may compile at once: one per [`RAY_QUERY_COMPILE_BYTES`] of
/// the machine's memory (`MemTotal`), at least one, at most the threads; one where the
/// memory cannot be read. Read once.
pub fn ray_query_compiles() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        compiles_for(std::fs::read_to_string("/proc/meminfo").ok().as_deref().and_then(mem_total_bytes), threads)
    })
}

/// [`ray_query_compiles`] for `mem` bytes of memory (None: unknown) and `threads`.
pub(crate) fn compiles_for(mem: Option<u64>, threads: usize) -> usize {
    mem.map_or(1, |m| (m / RAY_QUERY_COMPILE_BYTES) as usize).clamp(1, threads.max(1))
}

/// `MemTotal` from `/proc/meminfo`'s text, bytes.
pub(crate) fn mem_total_bytes(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    let mut words = line.split_whitespace().skip(1);
    let n: u64 = words.next()?.parse().ok()?;
    match words.next() {
        Some("kB") | None => n.checked_mul(1024),
        _ => None,
    }
}

/// CORE-3070: whether the render core's pipelines compile one at a time on the calling
/// thread instead of side by side ([`spawn_compile`]). `CUBARIUM_SERIAL_COMPILES=1` sets it
/// for the process (read once); unset or anything else, they compile side by side as before.
/// For separating a driver compiler crash (eidolon's RTX 3070 on 615.78.08) from a race.
pub(crate) fn serial_compiles() -> bool {
    static SERIAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SERIAL.get_or_init(|| std::env::var("CUBARIUM_SERIAL_COMPILES").is_ok_and(|v| matches!(v.trim(), "1" | "on" | "true" | "yes")))
}

/// A named compile thread in `scope`, or an error when [`serial_compiles`] (or the OS) says
/// no: every caller's fallback then compiles the same pipelines on its own thread.
pub(crate) fn spawn_compile<'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    name: &str,
    create: impl FnOnce() -> T + Send + 'scope,
) -> std::io::Result<std::thread::ScopedJoinHandle<'scope, T>> {
    if serial_compiles() {
        return Err(std::io::Error::other("serial pipeline compiles"));
    }
    std::thread::Builder::new().name(name.into()).spawn_scoped(scope, create)
}

/// Construction scopes are thread-local in wgpu, including warm workers.
/// Pop even when the constructor returns an ordinary application error.
pub(crate) fn validated<T>(
    device: &wgpu::Device,
    label: &str,
    create: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = create();
    if let Some(error) = pollster::block_on(scope.pop()) {
        anyhow::bail!("GPU validation during {label}: {error}");
    }
    result
}

#[cfg(not(test))]
pub(crate) fn init_default_dir() {
    if CONFIGURED.load(Ordering::Acquire) {
        return;
    }
    let mut directory = DIRECTORY.lock().unwrap_or_else(|e| e.into_inner());
    if CONFIGURED.load(Ordering::Acquire) {
        return;
    }
    *directory = match std::env::var_os("CUBARIUM_PIPELINE_CACHE") {
        Some(value) if value.is_empty() => None,
        Some(value) => Some(value.into()),
        None => std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
            .map(|p| p.join("cubarium/pipeline-cache")),
    };
    CONFIGURED.store(true, Ordering::Release);
}

/// The envelope rejects accidental corruption and foreign-adapter files before
/// their contents reach the driver. The payload is only PipelineCache::get_data.
/// PIPE-CACHE (2026-11-27): version 2 adds a flags word ([`FRESH`]); a version 1 file is
/// refused like any other foreign file (one cold start).
const MAGIC: &[u8; 8] = b"CUBPC002";
/// The envelope's fixed part: magic, key length, blob length, the blob's SHA-256, flags.
const ENVELOPE: usize = 56;
/// Flag: the blob holds only the pipelines of the start that saved it (it imported no seed,
/// or the driver refused the one it was given), so [`seed`] never drops it for its size.
const FRESH: u32 = 1;
fn envelope(key: &str, blob: &[u8], fresh: bool) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut out = Vec::with_capacity(ENVELOPE + key.len() + blob.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(key.len() as u32).to_le_bytes());
    out.extend_from_slice(&(blob.len() as u64).to_le_bytes());
    out.extend_from_slice(&Sha256::digest(blob));
    out.extend_from_slice(&(if fresh { FRESH } else { 0 }).to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(blob);
    out
}
/// An intact envelope's blob and whether it is [`FRESH`].
#[derive(Debug, PartialEq, Eq)]
struct Sealed<'a> {
    blob: &'a [u8],
    fresh: bool,
}
fn payload<'a>(key: &str, bytes: &'a [u8]) -> Option<Sealed<'a>> {
    use sha2::{Digest, Sha256};
    if bytes.get(..8)? != MAGIC {
        return None;
    }
    let key_len = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?) as usize;
    let length = usize::try_from(u64::from_le_bytes(bytes.get(12..20)?.try_into().ok()?)).ok()?;
    let flags = u32::from_le_bytes(bytes.get(52..56)?.try_into().ok()?);
    let start = ENVELOPE.checked_add(key_len)?;
    if bytes.get(ENVELOPE..start)? != key.as_bytes() || start.checked_add(length)? != bytes.len() {
        return None;
    }
    let blob = bytes.get(start..)?;
    (bytes.get(20..52)? == Sha256::digest(blob).as_slice()).then_some(Sealed {
        blob,
        fresh: flags & FRESH != 0,
    })
}

/// PIPE-CACHE: **the most bytes a start imports from a file that gathered its pipelines over
/// several starts.** Nothing is ever taken out of a driver's cache, so every build whose
/// shaders changed adds its pipelines and the file only grows (410 MB, 1,900 pipelines, on
/// 2026-11-27, where one hosted World 5 start at 4K builds 213 pipelines, 33 MB). The driver
/// holds the whole seed in host memory for the device's life, and every save hashes and
/// writes all of it. A start whose file is larger imports nothing: it compiles cold once and
/// its saves write only its own pipelines ([`FRESH`]), which later starts build on again.
/// 256 MiB leaves room for about seven such builds; a [`FRESH`] file is imported whatever
/// its size, so a start whose own pipelines are larger is still warm the next time.
const MAX_SEED_BYTES: usize = 256 << 20;

/// What a start imports from its file: the blob of an intact envelope for `name`, unless it
/// is over `max` bytes and gathered over several starts (not [`FRESH`]).
fn seed<'a>(name: &str, bytes: &'a [u8], max: usize) -> Option<&'a [u8]> {
    let sealed = payload(name, bytes)?;
    (sealed.fresh || sealed.blob.len() <= max).then_some(sealed.blob)
}

/// Bytes of wgpu's own header at the front of `get_data` (wgpu-core's `PipelineCacheHeader`;
/// it begins `WGPUPLCH`). The driver's data follows it.
const WGPU_HEADER: usize = 64;

/// The driver's `pipelineCacheUUID`, read from the Vulkan pipeline cache header
/// (`VkPipelineCacheHeaderVersionOne`: size, version, vendor, device, UUID) that follows
/// wgpu's header in a `get_data` blob; None for anything else.
fn driver_uuid(blob: &[u8]) -> Option<[u8; 16]> {
    if blob.get(..8)? != b"WGPUPLCH" {
        return None;
    }
    let vk = blob.get(WGPU_HEADER..)?;
    let size = u32::from_le_bytes(vk.get(0..4)?.try_into().ok()?);
    let version = u32::from_le_bytes(vk.get(4..8)?.try_into().ok()?);
    if size < 32 || version != 1 {
        return None;
    }
    vk.get(16..32)?.try_into().ok()
}

/// The disk cache's file name and envelope key: [`disk_key`] and the driver's
/// `pipelineCacheUUID` (PIPE-CACHE). wgpu's own check covers only the driver's version, but
/// NVIDIA's driver (615.71.09) reports a different UUID to a process that reaches an X
/// display (DISPLAY set and served) than to one that does not (labd's jobs, a headless
/// shell), and refuses a whole cache written under the other. Sharing one file, each kind
/// started cold on the other's file, and its smaller save never replaced it.
pub(crate) fn file_name(key: &str, uuid: Option<[u8; 16]>) -> String {
    match uuid {
        Some(uuid) => {
            let hex: String = uuid.iter().map(|b| format!("{b:02x}")).collect();
            format!("{key}-{hex}")
        }
        None => key.to_owned(),
    }
}

/// The disk cache's file name and envelope key: wgpu's adapter key, extended with the
/// shader inlining setting when it is on (SHADER-INLINE), so pipelines built from inlined
/// modules never share a file with ones built from the WGSL as written. [`file_name`] adds
/// the driver's cache UUID. Public for the integration tests' cache-key contract.
pub fn disk_key(info: &wgpu::AdapterInfo) -> Option<String> {
    Some(wgpu::util::pipeline_cache_key(info)? + &crate::wgpu_backend::shader::inline_cache_suffix())
}

pub(crate) struct Disk {
    pub cache: wgpu::PipelineCache,
    path: Option<PathBuf>,
    /// The file name, also the envelope's key ([`file_name`]).
    pub(crate) name: String,
    /// Bytes the driver's cache held once the seed was imported, or at the last save that
    /// wrote: a save writes only when `get_data` is longer.
    held: AtomicUsize,
    /// The driver's cache held nothing but its header after import (no seed, or the driver
    /// refused it): saves are [`FRESH`].
    fresh: bool,
    save_turn: Mutex<()>,
    pub loaded: bool,
    /// Pipelines created with [`Self::cache`] in their descriptor.
    pub uses: AtomicUsize,
    /// [`Self::uses`] as of the last save started ([`save_soon`]).
    claim: Claim,
    /// RENDER-FAST: the checksum field of the file as this start read it at open, or as it last
    /// wrote it (None: no file). A file whose checksum differs at a save was written by another
    /// process meanwhile ([`superseded`]).
    known: Mutex<Option<[u8; 32]>>,
}
impl Disk {
    pub fn open(
        device: &wgpu::Device,
        info: &wgpu::AdapterInfo,
        directory: Option<PathBuf>,
    ) -> Option<Self> {
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return None;
        }
        let key = disk_key(info)?;
        if let Some(directory) = &directory {
            remove_stale_temps(directory, std::time::SystemTime::now());
        }
        // An empty cache first, for the driver's UUID in its header (and the empty length).
        let empty = import_cache(
            device,
            &wgpu::PipelineCacheDescriptor {
                label: Some("Cubarium disk cache"),
                data: None,
                fallback: true,
            },
        );
        let empty_blob = empty.get_data();
        let empty_bytes = empty_blob.as_ref().map_or(0, Vec::len);
        let name = file_name(&key, empty_blob.as_deref().and_then(driver_uuid));
        let path = directory.map(|d| d.join(&name));
        let bytes = path.as_ref().and_then(|p| std::fs::read(p).ok());
        let known = bytes.as_deref().and_then(checksum_field);
        let data = bytes.as_deref().and_then(|b| seed(&name, b, MAX_SEED_BYTES));
        if let (Some(bytes), None) = (&bytes, data) {
            if payload(&name, bytes).is_some() {
                eprintln!(
                    "cubarium: pipeline cache {name} holds {} MB gathered over several starts, over {} MB: \
                     this start compiles its pipelines and saves only them",
                    bytes.len() >> 20,
                    MAX_SEED_BYTES >> 20
                );
            }
        }
        let (cache, held) = match data {
            None => (empty, empty_bytes),
            Some(data) => {
                drop(empty);
                let cache = import_cache(
                    device,
                    &wgpu::PipelineCacheDescriptor {
                        label: Some("Cubarium disk cache"),
                        data: Some(data),
                        fallback: true,
                    },
                );
                // What the driver took, not what it was given: it may refuse a seed whole.
                let held = cache.get_data().map_or(0, |d| d.len());
                if held <= empty_bytes {
                    eprintln!(
                        "cubarium: the driver refused pipeline cache {name} ({} bytes): this start compiles its pipelines and saves only them",
                        data.len()
                    );
                }
                (cache, held)
            }
        };
        Some(Self {
            cache,
            path,
            name,
            held: AtomicUsize::new(held),
            fresh: held <= empty_bytes,
            save_turn: Mutex::new(()),
            loaded: data.is_some(),
            uses: AtomicUsize::new(0),
            claim: Default::default(),
            known: Mutex::new(known),
        })
    }
    /// Bytes the driver's cache held after import, or at the last save that wrote.
    pub fn bytes(&self) -> usize {
        self.held.load(Ordering::Relaxed)
    }
    pub fn save(&self) -> Result<Saved> {
        let _turn = self.save_turn.lock().unwrap_or_else(|e| e.into_inner());
        self.claim.take(self.uses.load(Ordering::Acquire));
        save_grown(&self.held, self.cache.get_data(), |data| match &self.path {
            Some(path) => {
                let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
                if superseded(&read_head(path, &self.name), &self.name, *known, data.len()) {
                    return Ok(false);
                }
                let sealed = envelope(&self.name, data, self.fresh);
                atomic_write(path, &sealed)?;
                *known = checksum_field(&sealed);
                Ok(true)
            }
            None => Ok(false),
        })
    }
}

/// The checksum field of an envelope's fixed part (bytes 20..52), whatever the rest holds.
fn checksum_field(bytes: &[u8]) -> Option<[u8; 32]> {
    (bytes.get(..8)? == MAGIC).then_some(())?;
    bytes.get(20..52)?.try_into().ok()
}

/// The first bytes of the file at `path`: the envelope's fixed part and `name`'s key, or fewer
/// (empty when there is no file).
fn read_head(path: &std::path::Path, name: &str) -> Vec<u8> {
    use std::io::Read;
    let mut head = Vec::new();
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.take((ENVELOPE + name.len()) as u64).read_to_end(&mut head);
    }
    head
}

/// RENDER-FAST: **whether a save of `ours` bytes should leave the file alone because another
/// process saved at least as much there since this start read it.** `head` is the file's
/// first bytes now ([`read_head`]), `known` the checksum field this start read or wrote
/// ([`Disk::known`]). Every device test of a render check opens the same file (one per adapter
/// and driver under the tests' own directory), several processes at once, each seeded with it
/// and adding the pipelines it builds; with nothing to merge two blobs, the longer one is kept
/// rather than whichever save came last. A file this start read itself (unchanged), one that
/// would not be imported (another name, damaged, gathered over the bound) and a shorter one are
/// replaced as before.
fn superseded(head: &[u8], name: &str, known: Option<[u8; 32]>, ours: usize) -> bool {
    let Some(sum) = checksum_field(head) else {
        return false;
    };
    if Some(sum) == known {
        return false;
    }
    let field = |range: std::ops::Range<usize>| head.get(range);
    let (Some(key_len), Some(blob_len), Some(flags)) = (field(8..12), field(12..20), field(52..56)) else {
        return false;
    };
    let key_len = u32::from_le_bytes(key_len.try_into().unwrap_or_default()) as usize;
    let blob_len = u64::from_le_bytes(blob_len.try_into().unwrap_or_default()) as usize;
    let fresh = u32::from_le_bytes(flags.try_into().unwrap_or_default()) & FRESH != 0;
    key_len == name.len()
        && field(ENVELOPE..ENVELOPE + key_len) == Some(name.as_bytes())
        && blob_len >= ours
        && (fresh || blob_len <= MAX_SEED_BYTES)
}

/// PIPE-CACHE: **a save's rule, apart from the driver**: `data` (the driver's `get_data`) is
/// handed to `write` only when it is longer than `held`, the bytes the driver's cache held
/// after import or at the last write, never than the file it was seeded from (a seed the
/// driver refused would otherwise outweigh every save after it). `write` returns whether a
/// file was written; `held` then becomes the blob's length.
fn save_grown(
    held: &AtomicUsize,
    data: Option<Vec<u8>>,
    write: impl FnOnce(&[u8]) -> Result<bool>,
) -> Result<Saved> {
    let Some(data) = data else {
        return Ok(Saved::default());
    };
    if data.len() <= held.load(Ordering::Relaxed) {
        return Ok(Saved {
            grew: false,
            bytes: data.len(),
            written: false,
        });
    }
    let written = write(&data)?;
    held.store(data.len(), Ordering::Relaxed);
    Ok(Saved {
        grew: true,
        bytes: data.len(),
        written,
    })
}

#[allow(unsafe_code)]
fn import_cache(
    device: &wgpu::Device,
    descriptor: &wgpu::PipelineCacheDescriptor<'_>,
) -> wgpu::PipelineCache {
    // SAFETY: only intact, checksummed get_data blobs bearing this adapter's
    // pipeline_cache_key are imported from the app-owned cache directory (or no data: the
    // empty cache Disk::open reads the driver's UUID from, PIPE-CACHE).
    // wgpu validates its driver/version header; fallback rejects obsolete data.
    // Wrysk approved this one call on 2026-10-12.
    unsafe { device.create_pipeline_cache(descriptor) }
}

fn remove_stale_temps(directory: &std::path::Path, now: std::time::SystemTime) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "tmp") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_file()
            && metadata
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > std::time::Duration::from_secs(24 * 60 * 60))
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn atomic_write(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    atomic_write_before_rename(path, bytes, || Ok(()))
}
fn atomic_write_before_rename(
    path: &std::path::Path,
    bytes: &[u8],
    before_rename: impl FnOnce() -> Result<()>,
) -> Result<()> {
    use std::io::Write;
    static SERIAL: AtomicUsize = AtomicUsize::new(0);
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("cache path has no parent"))?;
    std::fs::create_dir_all(parent)?;
    let temp = path.with_extension(format!(
        "{}-{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        before_rename()?;
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
#[forbid(unsafe_code)]
mod tests {
    use super::*;
    use crate::{Gpu, PresentPass};
    struct CacheDir {
        path: PathBuf,
    }
    impl CacheDir {
        fn new() -> Self {
            static SERIAL: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "cubarium-perf-cache-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }
    impl Drop for CacheDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
    fn render(gpu: &Gpu) -> Vec<u8> {
        let size = wgpu::Extent3d {
            width: 5,
            height: 3,
            depth_or_array_layers: 1,
        };
        let source = gpu.texture(
            "cache test source",
            size,
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let target = gpu.texture(
            "cache test target",
            size,
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        let bytes: Vec<u8> = (0..15u8).flat_map(|i| [i * 7, i * 3, i, 255]).collect();
        let mut encoder = gpu.encoder("cache test");
        gpu.upload_texture(&mut encoder, &source, wgpu::Origin3d::ZERO, size, 4, &bytes)
            .unwrap();
        let present = PresentPass::new(gpu, target.format()).unwrap();
        present.record(
            gpu,
            &mut encoder,
            &source.create_view(&Default::default()),
            &target.create_view(&Default::default()),
            crate::present::WindowFit::fit((5, 3), (5, 3), false).push(),
        );
        gpu.queue.submit([encoder.finish()]);
        let image = crate::wgpu_backend::headless::read_texture(gpu, &target).unwrap();
        assert_eq!(image, bytes);
        assert!(gpu.take_errors().is_empty());
        image
    }
    #[test]
    fn saved_cache_reloads_and_is_used_and_corrupt_or_foreign_files_render_identically() {
        let directory = CacheDir::new();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        let expected = render(&gpu);
        let saved = save(&gpu).unwrap();
        assert!(
            saved.written && saved.bytes > 0,
            "acceptance requires a disk-cache adapter"
        );
        let key = gpu.disk_cache.as_ref().unwrap().name.clone();
        let path = directory.path.join(&key);
        drop(gpu);
        let valid = std::fs::read(&path).unwrap();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(
            gpu.disk_cache_stats().unwrap().0,
            "the saved payload was loaded"
        );
        assert_eq!(render(&gpu), expected);
        assert_eq!(
            gpu.disk_cache_stats().unwrap().1,
            gpu.pipeline_cache_stats().misses,
            "every created pipeline received the reloaded cache in its descriptor"
        );
        assert!(gpu.disk_cache_stats().unwrap().1 > 0);
        let unchanged = save(&gpu).unwrap();
        assert!(
            !unchanged.grew && !unchanged.written,
            "unchanged caches are not rewritten"
        );
        assert_eq!(std::fs::read(&path).unwrap(), valid);
        drop(gpu);
        let foreign = envelope(
            "wgpu_pipeline_cache_vulkan_other_adapter",
            payload(&key, &valid).unwrap().blob,
            false,
        );
        let mut seed = 0x1234_abcd_u32;
        let random: Vec<u8> = (0..valid.len())
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as u8
            })
            .collect();
        // Keep our envelope valid while corrupting wgpu's native header. This
        // reaches create_pipeline_cache(data=Some(..), fallback=true), rather
        // than stopping at the app's key or SHA checks.
        let mut damaged_payload = payload(&key, &valid).unwrap().blob.to_vec();
        damaged_payload[0] ^= 0xff;
        let damaged = envelope(&key, &damaged_payload, false);
        assert!(payload(&key, &damaged).is_some());
        std::fs::write(&path, &damaged).unwrap();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(
            gpu.disk_cache_stats().unwrap().0,
            "valid envelope reached wgpu import"
        );
        assert_eq!(render(&gpu), expected, "wgpu native payload fallback image");
        assert!(gpu.disk_cache_stats().unwrap().1 > 0);
        drop(gpu);
        for (name, bytes) in [
            ("truncated", valid[..valid.len() / 2].to_vec()),
            ("random", random),
            ("foreign", foreign),
        ] {
            std::fs::write(&path, bytes).unwrap();
            let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
            assert!(
                !gpu.disk_cache_stats().unwrap().0,
                "{name} file fell back before driver import"
            );
            assert_eq!(render(&gpu), expected, "{name} fallback image");
            drop(gpu);
        }
    }
    #[test]
    fn construction_validation_errors_are_returned_and_never_cached() {
        let gpu = Gpu::open_with_cache_dir(None).unwrap();
        let before = gpu.pipeline_cache_stats();
        for _ in 0..2 {
            let result = PresentPass::new(&gpu, wgpu::TextureFormat::Depth32Float);
            assert!(
                result.is_err(),
                "invalid color format must fail construction"
            );
            assert_eq!(gpu.pipeline_cache_stats().misses, before.misses);
            assert!(
                gpu.resident
                    .pipelines
                    .lock()
                    .unwrap()
                    .values()
                    .all(|slot| slot.lock().unwrap().is_none())
            );
        }
        assert!(
            gpu.take_errors().is_empty(),
            "scopes capture construction errors"
        );
        render(&gpu);
        assert_eq!(gpu.pipeline_cache_stats().misses, before.misses + 1);
    }

    #[test]
    fn an_interrupted_atomic_write_preserves_the_real_file() {
        let directory = CacheDir::new();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        let expected = render(&gpu);
        assert!(save(&gpu).unwrap().written);
        let key = gpu.disk_cache.as_ref().unwrap().name.clone();
        let path = directory.path.join(&key);
        drop(gpu);
        let previous = std::fs::read(&path).unwrap();
        let interrupted = atomic_write_before_rename(&path, b"replacement cache", || {
            anyhow::bail!("injected interruption before rename")
        });
        assert!(interrupted.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), previous);
        assert_eq!(std::fs::read_dir(&directory.path).unwrap().count(), 1);
        // A process killed before cleanup leaves a separate partial temp file.
        // Reopen through the production loader to prove it selects the complete
        // file and supplies a usable cache, despite that interrupted write.
        std::fs::write(path.with_extension("interrupted.tmp"), b"partial").unwrap();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(gpu.disk_cache_stats().unwrap().0);
        assert_eq!(render(&gpu), expected);
        assert_eq!(std::fs::read(&path).unwrap(), previous);
    }

    /// APP-CACHE: **a frame's save starts only for creations no save has covered, one at a
    /// time, and joining leaves none running.** CPU only: the claim and the thread list,
    /// with a stand-in save. Rejects a save every frame (nothing grew), a second save while
    /// one runs, a claim lost when a save could not start for a running one, a synchronous
    /// save's coverage ignored, and a join that returns with a save still going.
    #[test]
    fn a_save_soon_starts_only_for_new_creations_one_at_a_time_and_joins() {
        use std::sync::mpsc;
        let list: Saves = Mutex::new(Vec::new());
        let claim = Claim::default();
        let ran = Arc::new(AtomicUsize::new(0));
        let counting = |ran: &Arc<AtomicUsize>| {
            let ran = ran.clone();
            move || {
                ran.fetch_add(1, Ordering::SeqCst);
            }
        };
        assert!(!soon(&list, &claim, 0, counting(&ran)), "nothing created: no save");
        assert!(list.lock().unwrap().is_empty());

        // Three creations: one save, held mid-way.
        let (release, held) = mpsc::channel::<()>();
        let (enter, entered) = mpsc::channel::<()>();
        let r = ran.clone();
        assert!(soon(&list, &claim, 3, move || {
            enter.send(()).unwrap();
            held.recv().unwrap();
            r.fetch_add(1, Ordering::SeqCst);
        }));
        entered.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(!soon(&list, &claim, 3, counting(&ran)), "the same creations again: no save");
        assert!(!soon(&list, &claim, 4, counting(&ran)), "a save still runs: none beside it");
        assert_eq!(list.lock().unwrap().len(), 1);

        // Joining waits for the held save.
        let list = Arc::new(list);
        let (joined, joining) = mpsc::channel::<()>();
        let theirs = list.clone();
        let joiner = std::thread::spawn(move || {
            join_all(&theirs);
            joined.send(()).unwrap();
        });
        assert!(
            joining.recv_timeout(std::time::Duration::from_millis(200)).is_err(),
            "join returned with a save running"
        );
        release.send(()).unwrap();
        joining.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        joiner.join().unwrap();
        assert_eq!(ran.load(Ordering::SeqCst), 1, "the held save ran once");
        assert!(list.lock().unwrap().is_empty(), "nothing pending after the join");

        // The creation the refused call saw is still unclaimed: the next frame saves it.
        assert!(soon(&list, &claim, 4, counting(&ran)));
        join_all(&list);
        assert_eq!(ran.load(Ordering::SeqCst), 2);
        assert!(!soon(&list, &claim, 4, counting(&ran)), "saved: no save again");

        // A synchronous save covering more creations claims them too (`Disk::save` takes
        // the claim as it starts).
        assert!(claim.take(9));
        assert!(!soon(&list, &claim, 9, counting(&ran)), "covered by the synchronous save");
        assert!(soon(&list, &claim, 10, counting(&ran)), "one more creation: saved");
        join_all(&list);
        assert_eq!(ran.load(Ordering::SeqCst), 3);
        assert!(list.lock().unwrap().is_empty());
    }

    /// PIPE-CACHE: **a seed the driver refuses does not keep the start's pipelines off
    /// disk.** The file's driver UUID is changed (as one written by a process on the other
    /// side of NVIDIA's display split would carry), so the driver refuses the whole seed;
    /// the seed is also made longer than the start's own pipelines can be, so the save is of a
    /// blob shorter than the seed, which the old rule (longer than the seed) never wrote. The
    /// save must write it, flagged [`FRESH`], and the next start must import it.
    ///
    /// RENDER-FAST: the seed used to be the same pipelines unpadded, and the test asked for a
    /// blob of exactly its length. NVIDIA's blob for one pipeline is not the same length every
    /// time while other processes use the driver: eight of these renders side by side gave
    /// 22,150 to 22,155 bytes, alone always 22,151 (the 5090, 615.71.09, 2026-12-07). So the
    /// test failed in the render check's parallel runs. Padding the refused seed by 4 KiB (wgpu's
    /// header told the new length, so it still reaches the driver) keeps the case exact.
    #[test]
    fn a_seed_the_driver_refuses_is_replaced_by_the_starts_own_pipelines() {
        let directory = CacheDir::new();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        let expected = render(&gpu);
        assert!(save(&gpu).unwrap().written, "acceptance requires a disk-cache adapter");
        let name = gpu.disk_cache.as_ref().unwrap().name.clone();
        let path = directory.path.join(&name);
        drop(gpu);
        let valid = std::fs::read(&path).unwrap();
        let mut foreign = payload(&name, &valid).unwrap().blob.to_vec();
        assert!(driver_uuid(&foreign).is_some(), "a Vulkan header follows wgpu's");
        foreign[WGPU_HEADER + 31] ^= 0x5a;
        foreign.extend_from_slice(&[0x5a; 4096]);
        // wgpu's header (wgpu-core `PipelineCacheHeader`): the driver data's length, a
        // big-endian u64 at byte 48.
        let driver_bytes = (foreign.len() - WGPU_HEADER) as u64;
        foreign[48..56].copy_from_slice(&driver_bytes.to_be_bytes());
        std::fs::write(&path, envelope(&name, &foreign, false)).unwrap();

        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(gpu.disk_cache_stats().unwrap().0, "the seed reached the driver");
        assert_eq!(render(&gpu), expected);
        let saved = save(&gpu).unwrap();
        assert!(saved.written, "the start's own pipelines are saved: {saved:?}");
        assert!(saved.bytes < foreign.len(), "the precondition: a blob shorter than the refused seed ({} of {})", saved.bytes, foreign.len());
        drop(gpu);
        let rewritten = std::fs::read(&path).unwrap();
        let sealed = payload(&name, &rewritten).unwrap();
        assert!(sealed.fresh);
        assert_eq!(driver_uuid(sealed.blob), driver_uuid(&valid[ENVELOPE + name.len()..]));

        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert_eq!(gpu.disk_cache_bytes(), Some(sealed.blob.len()), "the driver took it");
        assert_eq!(render(&gpu), expected);
        assert!(!save(&gpu).unwrap().written, "warm and unchanged: not rewritten");
    }

    /// PIPE-CACHE: the save rule with explicit blobs (no driver). Writes only a blob longer
    /// than what the cache held, measures later saves from what it wrote, passes the blob
    /// itself to the writer, and reports an unwritten save when there is no file.
    #[test]
    fn a_save_writes_only_a_blob_longer_than_the_cache_held() {
        let held = AtomicUsize::new(100);
        let mut wrote = Vec::new();
        let saved = save_grown(&held, Some(vec![7; 100]), |_| panic!("not longer")).unwrap();
        assert!(!saved.grew && !saved.written && saved.bytes == 100);
        let saved = save_grown(&held, Some(vec![1; 60]), |_| panic!("shorter")).unwrap();
        assert!(!saved.grew && !saved.written && saved.bytes == 60);
        let saved = save_grown(&held, Some(vec![2; 101]), |d| {
            wrote.push(d.to_vec());
            Ok(true)
        })
        .unwrap();
        assert!(saved.grew && saved.written && saved.bytes == 101);
        assert_eq!(wrote, vec![vec![2; 101]]);
        assert_eq!(held.load(Ordering::Relaxed), 101);
        let saved = save_grown(&held, Some(vec![3; 101]), |_| panic!("written already")).unwrap();
        assert!(!saved.written);
        // No path: grown but unwritten, and measured from there.
        let saved = save_grown(&held, Some(vec![4; 150]), |_| Ok(false)).unwrap();
        assert!(saved.grew && !saved.written);
        assert_eq!(held.load(Ordering::Relaxed), 150);
        // A failed write leaves the mark where it was, so the next save tries again.
        assert!(save_grown(&held, Some(vec![5; 200]), |_| anyhow::bail!("disk full")).is_err());
        assert_eq!(held.load(Ordering::Relaxed), 150);
        let saved = save_grown(&held, None, |_| panic!("no data")).unwrap();
        assert!(!saved.grew && !saved.written && saved.bytes == 0);
    }

    /// RENDER-FAST: **a save leaves a file another process wrote meanwhile when that file holds
    /// at least as much, and replaces anything else.** CPU only, explicit envelopes. Rejects
    /// a save that overwrites a longer newer file (the last writer used to win), one that
    /// skips over the file this start read itself (no save would ever replace it), and one
    /// that defers to a file which would not be imported (another name, damaged, gathered past
    /// the bound).
    #[test]
    fn a_save_keeps_a_newer_file_of_another_process_that_holds_at_least_as_much() {
        let name = "wgpu_pipeline_cache_vulkan_test-00ff";
        let head = |bytes: &[u8]| bytes[..ENVELOPE + name.len()].to_vec();
        let read = envelope(name, &[1u8; 100], false);
        let known = checksum_field(&read);
        assert!(known.is_some());
        assert!(!superseded(&head(&read), name, known, 50), "the file this start read: replaced");
        assert!(!superseded(&[], name, known, 50), "no file: written");
        let theirs = envelope(name, &[2u8; 120], false);
        assert!(superseded(&head(&theirs), name, known, 120), "another's, as long: kept");
        assert!(superseded(&head(&theirs), name, known, 80), "another's, longer: kept");
        assert!(!superseded(&head(&theirs), name, known, 121), "another's, shorter: replaced");
        assert!(superseded(&head(&theirs), name, None, 100), "no file at open, one now: kept");
        let other = envelope("wgpu_pipeline_cache_vulkan_test-00fe", &[2u8; 120], false);
        assert!(!superseded(&other[..ENVELOPE + name.len()], name, known, 10), "another name's: replaced");
        let mut damaged = head(&theirs);
        damaged[0] ^= 1;
        assert!(!superseded(&damaged, name, known, 10), "not an envelope: replaced");
        // Past the bound only a fresh file counts (a gathered one would not be imported).
        let mut gathered = head(&theirs);
        gathered[12..20].copy_from_slice(&((MAX_SEED_BYTES + 1) as u64).to_le_bytes());
        assert!(!superseded(&gathered, name, known, 10), "gathered past the bound: replaced");
        gathered[52..56].copy_from_slice(&FRESH.to_le_bytes());
        assert!(superseded(&gathered, name, known, 10), "fresh past the bound: kept");
    }

    /// PIPE-CACHE: what a start imports. An intact envelope for its own name only; one over
    /// the bound is dropped when it gathered over several starts and kept when [`FRESH`].
    #[test]
    fn a_seed_over_the_bound_is_dropped_unless_one_start_saved_it() {
        let name = "wgpu_pipeline_cache_vulkan_test-00ff";
        let blob = vec![9u8; 1000];
        let sealed = envelope(name, &blob, false);
        assert_eq!(seed(name, &sealed, 1000), Some(&blob[..]), "at the bound: imported");
        assert_eq!(seed(name, &sealed, 999), None, "over it, gathered: dropped");
        let fresh = envelope(name, &blob, true);
        assert_eq!(seed(name, &fresh, 999), Some(&blob[..]), "over it, one start's: kept");
        assert_eq!(seed(name, &fresh, 1000), Some(&blob[..]));
        assert_eq!(payload(name, &fresh).unwrap().fresh, true);
        assert_eq!(payload(name, &sealed).unwrap().fresh, false);
        assert_eq!(seed("wgpu_pipeline_cache_vulkan_test-00fe", &sealed, 1 << 20), None, "another name");
        let mut flipped = sealed.clone();
        *flipped.last_mut().unwrap() ^= 1;
        assert_eq!(seed(name, &flipped, 1 << 20), None, "checksum");
        let mut old = sealed.clone();
        old[..8].copy_from_slice(b"CUBPC001");
        assert_eq!(seed(name, &old, 1 << 20), None, "the old envelope");
    }

    /// PIPE-CACHE: the file name carries the driver's UUID from the Vulkan header after
    /// wgpu's, and anything else leaves the name as the key.
    #[test]
    fn the_file_name_carries_the_drivers_cache_uuid() {
        let mut blob = b"WGPUPLCH".to_vec();
        blob.resize(WGPU_HEADER, 0);
        blob.extend_from_slice(&32u32.to_le_bytes());
        blob.extend_from_slice(&1u32.to_le_bytes());
        blob.extend_from_slice(&0x10deu32.to_le_bytes());
        blob.extend_from_slice(&0x2b85u32.to_le_bytes());
        let uuid: [u8; 16] = std::array::from_fn(|i| (i as u8) * 17);
        blob.extend_from_slice(&uuid);
        blob.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(driver_uuid(&blob), Some(uuid));
        assert_eq!(
            file_name("k", driver_uuid(&blob)),
            "k-00112233445566778899aabbccddeeff"
        );
        assert_eq!(file_name("k", None), "k");
        assert_eq!(driver_uuid(&blob[..WGPU_HEADER + 31]), None, "short");
        let mut other = blob.clone();
        other[0] = b'X';
        assert_eq!(driver_uuid(&other), None, "not wgpu's");
        let mut version = blob.clone();
        version[WGPU_HEADER + 4] = 2;
        assert_eq!(driver_uuid(&version), None, "an unknown header version");
    }

    #[test]
    fn opening_a_cache_removes_only_day_old_temp_files() {
        let directory = CacheDir::new();
        let old = directory.path.join("old.tmp");
        let recent = directory.path.join("recent.tmp");
        let complete = directory.path.join("complete");
        for path in [&old, &recent, &complete] {
            std::fs::write(path, b"cache bytes").unwrap();
        }
        let previous_day =
            std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 60 * 60);
        for path in [&old, &complete] {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(previous_day))
                .unwrap();
        }
        let _gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(!old.exists());
        assert_eq!(std::fs::read(recent).unwrap(), b"cache bytes");
        assert_eq!(std::fs::read(complete).unwrap(), b"cache bytes");
    }

    /// APP-LEAK: the gate never lets more than its limit run at once, and every caller gets
    /// through (a turn is given back, also by one that unwinds).
    #[test]
    fn the_ray_query_gate_holds_its_limit_and_lets_everyone_through() {
        static TURNS: Turns = Turns::new();
        for limit in [1usize, 3] {
            let (now, peak, done) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
            std::thread::scope(|s| {
                for i in 0..12 {
                    let (now, peak, done) = (&now, &peak, &done);
                    s.spawn(move || {
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            ray_query_turn_of(&TURNS, limit, || {
                                let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                                peak.fetch_max(n, Ordering::SeqCst);
                                std::thread::sleep(std::time::Duration::from_millis(5));
                                now.fetch_sub(1, Ordering::SeqCst);
                                assert!(i % 5 != 0, "an unwinding compile");
                            })
                        }));
                        let _ = r;
                        done.fetch_add(1, Ordering::SeqCst);
                    });
                }
            });
            assert_eq!(done.load(Ordering::SeqCst), 12);
            assert!(peak.load(Ordering::SeqCst) <= limit, "limit {limit}: {} at once", peak.load(Ordering::SeqCst));
            assert_eq!(*TURNS.running.lock().unwrap(), 0);
        }
    }

    #[test]
    fn ray_query_compiles_are_one_per_budget_of_memory() {
        let gib = 1u64 << 30;
        let meminfo = "MemTotal:       16272636 kB\nMemFree:  1 kB\n";
        assert_eq!(mem_total_bytes(meminfo), Some(16272636 * 1024));
        // wardian's 15.5 GiB: one at a time; the desktop's 92 GiB: eleven; never none, never
        // more than the threads; unknown memory: one.
        assert_eq!(compiles_for(mem_total_bytes(meminfo), 12), 1);
        assert_eq!(compiles_for(Some(96258156 * 1024), 32), 11);
        assert_eq!(compiles_for(Some(gib), 8), 1);
        assert_eq!(compiles_for(Some(1024 * gib), 4), 4);
        assert_eq!(compiles_for(None, 16), 1);
        assert_eq!(mem_total_bytes("MemFree: 3 kB\n"), None);
    }

    // PIPE-CACHE-TESTS: independent tests of the PIPE-CACHE rules (the brief's numbered
    // requirements are cited as R1..R6).

    /// The version 1 envelope as the previous build wrote it (magic `CUBPC001`, key length,
    /// blob length, SHA-256, key, blob: no flags word), written out here so the test does
    /// not depend on the current encoder.
    fn v1_envelope(key: &str, blob: &[u8]) -> Vec<u8> {
        use sha2::{Digest, Sha256};
        let mut out = b"CUBPC001".to_vec();
        out.extend_from_slice(&(key.len() as u32).to_le_bytes());
        out.extend_from_slice(&(blob.len() as u64).to_le_bytes());
        out.extend_from_slice(&Sha256::digest(blob));
        out.extend_from_slice(key.as_bytes());
        out.extend_from_slice(blob);
        out
    }
    fn files_in(directory: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(directory)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
    fn tag(name: &str) -> String {
        name.rsplit('-').next().unwrap().to_owned()
    }

    /// R6: **an envelope that is cut short anywhere, has bytes after its blob, or has any
    /// byte changed outside the flags word is refused**, so it never reaches the driver.
    /// Exhaustive over a small envelope. Rejects a length check that accepts a short or long
    /// file (`<=` for `!=`), a header read that panics on a file cut inside the new 56-byte
    /// part, and a key, length or checksum field that is not checked.
    #[test]
    fn every_truncation_extension_and_byte_change_outside_the_flags_is_refused() {
        let name = "wgpu_pipeline_cache_vulkan_test-0123456789abcdef0123456789abcdef";
        let blob: Vec<u8> = (0..40u8).map(|i| i.wrapping_mul(37)).collect();
        for fresh in [false, true] {
            let sealed = envelope(name, &blob, fresh);
            assert_eq!(payload(name, &sealed), Some(Sealed { blob: &blob, fresh }));
            for cut in 0..sealed.len() {
                assert_eq!(payload(name, &sealed[..cut]), None, "cut to {cut} bytes");
            }
            let mut longer = sealed.clone();
            longer.push(0);
            assert_eq!(payload(name, &longer), None, "a byte after the blob");
            // The flags word sits after magic (8), key length (4), blob length (8) and the
            // SHA-256 (32): bytes 52..56. Every other byte is covered.
            for at in (0..sealed.len()).filter(|at| !(52..56).contains(at)) {
                let mut changed = sealed.clone();
                changed[at] ^= 0x01;
                assert_eq!(payload(name, &changed), None, "byte {at} changed");
                assert_eq!(seed(name, &changed, usize::MAX), None, "byte {at} changed: not seeded");
            }
        }
        // The envelope key carries the UUID (R1): a file sealed for the bare adapter key,
        // or for another UUID, is not this name's.
        let bare = "wgpu_pipeline_cache_vulkan_test";
        assert_eq!(seed(name, &envelope(bare, &blob, true), usize::MAX), None);
        let other = "wgpu_pipeline_cache_vulkan_test-0123456789abcdef0123456789abcdee";
        assert_eq!(seed(name, &envelope(other, &blob, true), usize::MAX), None);
        // R4: the previous build's format is refused even under the current name.
        assert_eq!(seed(name, &v1_envelope(name, &blob), usize::MAX), None);
    }

    /// R1 + R4: **files under another driver UUID's name and under the old, UUID-less name
    /// (in the old format) are neither imported nor overwritten**, and this start's save goes
    /// to a file of its own whose envelope is keyed by the UUID-bearing name. Real device.
    /// Rejects a name without the UUID (it is the old name: the save would overwrite that
    /// file), a fallback that reads the old file or another UUID's, and a save that removes
    /// or rewrites files it does not own.
    #[test]
    fn files_of_another_uuid_or_the_old_name_are_neither_imported_nor_overwritten() {
        let directory = CacheDir::new();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        let expected = render(&gpu);
        assert!(save(&gpu).unwrap().written, "acceptance requires a disk-cache adapter");
        let name = gpu.disk_cache.as_ref().unwrap().name.clone();
        let key = disk_key(&gpu.adapter.get_info()).unwrap();
        drop(gpu);
        let suffix = name.strip_prefix(&format!("{key}-")).expect("the name extends the adapter key");
        assert!(
            suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()),
            "the name ends in the driver's 16-byte UUID as hex: {name}"
        );
        let path = directory.path.join(&name);
        let blob = payload(&name, &std::fs::read(&path).unwrap()).unwrap().blob.to_vec();
        std::fs::remove_file(&path).unwrap();

        // The other side of the display split: the same pipelines under another UUID, in a
        // file sealed for its own name.
        let mut theirs = blob.clone();
        theirs[WGPU_HEADER + 16] ^= 0xff;
        let their_uuid = driver_uuid(&theirs).unwrap();
        let their_name = file_name(&key, Some(their_uuid));
        assert_ne!(their_name, name);
        let their_bytes = envelope(&their_name, &theirs, true);
        std::fs::write(directory.path.join(&their_name), &their_bytes).unwrap();
        // The previous build's file: the bare key, the old envelope, this driver's own blob.
        let old_bytes = v1_envelope(&key, &blob);
        std::fs::write(directory.path.join(&key), &old_bytes).unwrap();

        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(!gpu.disk_cache_stats().unwrap().0, "neither the old file nor theirs was imported");
        assert_eq!(render(&gpu), expected);
        let saved = save(&gpu).unwrap();
        assert!(saved.written, "this start's pipelines are saved: {saved:?}");
        drop(gpu);
        assert_eq!(std::fs::read(directory.path.join(&their_name)).unwrap(), their_bytes, "theirs untouched");
        assert_eq!(std::fs::read(directory.path.join(&key)).unwrap(), old_bytes, "the old file untouched");
        let mine = std::fs::read(&path).unwrap();
        let sealed = payload(&name, &mine).expect("sealed for the UUID-bearing name");
        assert!(sealed.fresh, "nothing was imported: the save is this start's alone");
        assert_eq!(payload(&key, &mine), None, "not sealed for the bare key");
        let mut want = vec![key.clone(), name.clone(), their_name.clone()];
        want.sort();
        assert_eq!(files_in(&directory.path), want, "no other file appeared or went");
    }

    /// R1 at the process level: **a process that reaches the X display and one that does
    /// not (NVIDIA reports different cache UUIDs to the two) keep side-by-side files**: the
    /// second neither imports nor overwrites the first's. Two short child runs of this test
    /// binary into one scratch directory, `DISPLAY` removed for the first. Skipped (with a
    /// line on stderr) where this process has no `DISPLAY` to give.
    #[test]
    fn a_display_process_and_a_headless_one_keep_side_by_side_files() {
        let Some(display) = std::env::var_os("DISPLAY") else {
            eprintln!("skipped: no DISPLAY in this process, so the display side cannot be run");
            return;
        };
        let directory = CacheDir::new();
        let exe = std::env::current_exe().unwrap();
        // This module is built into the library's tests and, through `shader_inline`, the
        // integration tests: the child's path is this module's, less the crate's name.
        let here = module_path!().split_once("::").unwrap().1;
        let child = format!("{here}::display_split_child");
        let run = |display: Option<&std::ffi::OsStr>| -> (String, bool, bool) {
            let mut command = std::process::Command::new("timeout");
            command
                .arg("60")
                .arg(&exe)
                .args(["--exact", &child, "--ignored", "--nocapture", "--test-threads", "1"])
                .env("CUBARIUM_PIPE_CACHE_TEST_DIR", &directory.path);
            match display {
                Some(d) => command.env("DISPLAY", d),
                None => command.env_remove("DISPLAY"),
            };
            let out = command.output().unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "child failed: {}\n{stdout}\n{}", out.status, String::from_utf8_lossy(&out.stderr));
            // libtest prints "test <name> ... " before the test's own output on that line.
            let line = stdout
                .lines()
                .find_map(|l| l.split_once("CHILD ").map(|(_, rest)| rest))
                .unwrap_or_else(|| panic!("the child reports:\n{stdout}"));
            let mut words = line.split(' ');
            let (name, loaded, written) = (words.next().unwrap(), words.next().unwrap(), words.next().unwrap());
            (name.to_owned(), loaded == "loaded=true", written == "written=true")
        };
        let (headless, loaded, written) = run(None);
        assert!(!loaded && written, "headless side: cold, then saved");
        let headless_bytes = std::fs::read(directory.path.join(&headless)).unwrap();
        let (shown, loaded, written) = run(Some(&display));
        assert_ne!(shown, headless, "the two sides' files have different names (the driver's UUIDs differ)");
        assert_eq!(
            shown.rsplit_once('-').unwrap().0,
            headless.rsplit_once('-').unwrap().0,
            "the same adapter key; only the UUID differs ({} against {})",
            tag(&shown),
            tag(&headless)
        );
        assert!(!loaded, "the display side did not import the headless side's file");
        assert!(written, "the display side saved its own pipelines");
        assert_eq!(std::fs::read(directory.path.join(&headless)).unwrap(), headless_bytes, "headless file untouched");
        let mut want = vec![headless, shown];
        want.sort();
        assert_eq!(files_in(&directory.path), want);
    }

    /// The child run of [`a_display_process_and_a_headless_one_keep_side_by_side_files`]:
    /// open, draw, save, report. Does nothing unless that test runs it.
    #[test]
    #[ignore = "child of a_display_process_and_a_headless_one_keep_side_by_side_files"]
    fn display_split_child() {
        let Some(directory) = std::env::var_os("CUBARIUM_PIPE_CACHE_TEST_DIR") else {
            return;
        };
        let gpu = Gpu::open_with_cache_dir(Some(directory.into())).unwrap();
        let name = gpu.disk_cache.as_ref().expect("a disk-cache adapter").name.clone();
        let loaded = gpu.disk_cache_stats().unwrap().0;
        render(&gpu);
        let saved = save(&gpu).unwrap();
        println!("CHILD {name} loaded={loaded} written={}", saved.written);
    }

    /// R2 + R3: **a start seeded from an accepted file that builds a pipeline the file
    /// lacked saves it, and that save is not marked fresh; the next start is seeded with all
    /// of it.** Real device. Rejects a save rule measured from anything but what the driver
    /// held after import (nothing would be written, or the seed would be dropped), and a
    /// flag set on every save (a gathered file would then never be bounded).
    #[test]
    fn a_seeded_start_that_grows_saves_a_file_not_marked_fresh() {
        // The second pipeline must be one the driver stores apart from the first (NVIDIA
        // stores the present pass to an Rgba8, Bgra8 or Rgba16Float target as one entry, so
        // this one has shaders of its own): checked on a device without a file, whose saves
        // measure but never write.
        fn other(gpu: &Gpu) {
            let shader = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("cache test other"),
                source: wgpu::ShaderSource::Wgsl(
                    "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                         return vec4<f32>(f32(i & 1u) * 2.0 - 1.0, f32(i >> 1u) * 2.0 - 1.0, 0.25, 1.0);
                     }
                     @fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
                         return vec4<f32>(fract(p.x * 0.37), fract(p.y * 0.61), 0.5, 1.0);
                     }"
                    .into(),
                ),
            });
            let misses = gpu.pipeline_cache_stats().misses;
            gpu.cached_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("cache test other"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
            .unwrap();
            assert_eq!(gpu.pipeline_cache_stats().misses, misses + 1, "the other pipeline was built");
        }
        {
            let gpu = Gpu::open_with_cache_dir(None).unwrap();
            render(&gpu);
            let one = save(&gpu).unwrap();
            other(&gpu);
            let two = save(&gpu).unwrap();
            assert!(two.grew && two.bytes > one.bytes, "precondition: the driver stores the second pipeline: {one:?} {two:?}");
        }
        let directory = CacheDir::new();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        render(&gpu);
        let first = save(&gpu).unwrap();
        assert!(first.written, "acceptance requires a disk-cache adapter");
        let name = gpu.disk_cache.as_ref().unwrap().name.clone();
        let path = directory.path.join(&name);
        drop(gpu);
        assert!(payload(&name, &std::fs::read(&path).unwrap()).unwrap().fresh, "a cold start's save is fresh");

        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(gpu.disk_cache_stats().unwrap().0, "seeded");
        let seeded = gpu.disk_cache_bytes().unwrap();
        assert!(seeded >= first.bytes, "the driver took the seed: {seeded} of {}", first.bytes);
        render(&gpu);
        other(&gpu);
        let grown = save(&gpu).unwrap();
        assert!(grown.grew && grown.written, "the new pipeline is saved: {grown:?}");
        assert!(grown.bytes > seeded);
        drop(gpu);
        let sealed_bytes = std::fs::read(&path).unwrap();
        let sealed = payload(&name, &sealed_bytes).unwrap();
        assert_eq!(sealed.blob.len(), grown.bytes);
        assert!(!sealed.fresh, "a save after a seeded start holds more than its own start's pipelines");

        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(gpu.disk_cache_stats().unwrap().0);
        assert_eq!(gpu.disk_cache_bytes(), Some(grown.bytes), "the next start took all of it");
    }

    /// R3: **a file over the size bound that gathered over several starts is not imported;
    /// that start saves only its own pipelines, marked fresh, in its place; a fresh file over
    /// the bound is imported.** The bound is read from [`MAX_SEED_BYTES`], never written
    /// here. The oversized blobs are zeros, which wgpu's own header check refuses, so none of
    /// it reaches the driver. Rejects an import of the gathered file, a save that keeps it
    /// (the old longer-than-the-file rule), a save that keeps its size, a missing fresh flag
    /// (the next start would start cold again), and a fresh file dropped for its size.
    #[test]
    fn a_gathered_file_over_the_bound_is_replaced_by_the_starts_own_fresh_save() {
        let directory = CacheDir::new();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        let expected = render(&gpu);
        let own = save(&gpu).unwrap();
        assert!(own.written, "acceptance requires a disk-cache adapter");
        let name = gpu.disk_cache.as_ref().unwrap().name.clone();
        let path = directory.path.join(&name);
        drop(gpu);
        assert!(own.bytes < MAX_SEED_BYTES, "one start's pipelines fit under the bound");

        let write_oversized = |fresh: bool| {
            let blob = vec![0u8; MAX_SEED_BYTES + 1];
            let bytes = envelope(&name, &blob, fresh);
            drop(blob);
            std::fs::write(&path, bytes).unwrap();
        };
        write_oversized(false);
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(!gpu.disk_cache_stats().unwrap().0, "a gathered file over the bound is not imported");
        assert_eq!(render(&gpu), expected);
        let saved = save(&gpu).unwrap();
        assert!(saved.written, "the start's own pipelines replace it: {saved:?}");
        drop(gpu);
        let replaced = std::fs::read(&path).unwrap();
        let sealed = payload(&name, &replaced).unwrap();
        assert!(sealed.fresh, "marked fresh");
        assert_eq!(sealed.blob.len(), saved.bytes, "the file holds what this start's driver held");
        // Only this start's pipelines: a cold start's length. RENDER-FAST: not to the byte, as
        // the driver's blob for the same pipeline varies by a few bytes while other processes
        // use it (22,150 to 22,155 for this one; see the refused-seed test above); 64 bytes is
        // far under one more pipeline and 2^28 under the file it replaces.
        assert!(sealed.blob.len().abs_diff(own.bytes) <= 64, "only this start's pipelines (a cold start's {} bytes, saved {})", own.bytes, sealed.blob.len());

        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(gpu.disk_cache_stats().unwrap().0, "the fresh replacement is imported");
        drop(gpu);

        write_oversized(true);
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(gpu.disk_cache_stats().unwrap().0, "a fresh file is imported whatever its size");
        assert_eq!(render(&gpu), expected);
    }

    /// R5 + R6 through a real device's save: **a write that fails is not recorded as saved,
    /// leaves no temp file and no file behind, and the next save writes the same pipelines.**
    /// The file's place is taken by a directory, so the rename fails. Rejects a save that
    /// marks the data held before (or despite) a failed write, which would leave the start's
    /// pipelines off disk for the rest of its life.
    #[test]
    fn a_failed_write_is_not_recorded_and_the_next_save_writes() {
        let directory = CacheDir::new();
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        let expected = render(&gpu);
        let name = gpu.disk_cache.as_ref().expect("a disk-cache adapter").name.clone();
        let path = directory.path.join(&name);
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("occupant"), b"x").unwrap();
        let failed = save(&gpu);
        assert!(!matches!(failed, Ok(Saved { written: true, .. })), "a failed write is not reported written: {failed:?}");
        assert_eq!(files_in(&directory.path), vec![name.clone()], "no temp file left");
        std::fs::remove_dir_all(&path).unwrap();
        let retried = save(&gpu).unwrap();
        assert!(retried.written && retried.grew, "the next save tries again: {retried:?}");
        let held = gpu.disk_cache_bytes().unwrap();
        drop(gpu);
        let sealed_bytes = std::fs::read(&path).unwrap();
        let sealed = payload(&name, &sealed_bytes).unwrap();
        assert_eq!(sealed.blob.len(), retried.bytes);
        assert_eq!(held, retried.bytes);
        let gpu = Gpu::open_with_cache_dir(Some(directory.path.clone())).unwrap();
        assert!(gpu.disk_cache_stats().unwrap().0);
        assert_eq!(render(&gpu), expected);
    }
}
