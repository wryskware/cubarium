//! Safe resources for the backend migration. Recording owns uploads: dropping an
//! encoder drops its copies, without a queue write escaping a discarded frame.
#![forbid(unsafe_code)]

pub mod bloom;
pub mod finish_aside;
pub mod flat;
pub mod geometry;
pub mod headless;
mod job_room;
pub mod life_feed;
#[cfg(test)]
mod perf_tests;
#[cfg(test)]
mod readback_tests;
// VRAM-TESTS: the read-back ring's lazily made buffers, checked independently.
#[cfg(test)]
mod readback_independent_tests;
pub mod mesh_core;
pub mod render_core;
pub mod inline;
pub mod memory;
pub(crate) mod off_frame;
#[cfg(test)]
mod inline_tests;
#[cfg(test)]
mod inline_gpu_tests;
#[cfg(test)]
mod inline_spirv_tests;
pub mod shader;
#[cfg(test)]
mod rtx3070_rules;
#[cfg(test)]
mod single_exit_tests;
pub mod sky_bake;
pub mod sunvis;
pub mod timing;
pub(crate) mod work_count;
mod texel_probe;
pub use texel_probe::TexelProbe;
/// The frame upload ring; public for the GPU world's callers (RENDER-FEED: `world_feed` records through an
/// [`upload::Upload`]).
pub mod upload;
pub mod voxel;
mod walk_diag;
pub use walk_diag::WalkDiagSample;
pub mod walk_skip;
pub mod world_feed;
pub mod window;

/// Renderer-neutral target for the shared last pass. The target owns submission
/// and completion; a renderer records into its encoder without queue writes.
pub struct TargetSlot<'a> {
    pub view: &'a wgpu::TextureView,
    pub size: (u32, u32),
    pub format: wgpu::TextureFormat,
    pub transform: [f32; 8],
}

/// Shared safe frame boundary. Recorded frames retire in submission order.
pub trait FrameSource {
    type Frame<'a>;
    fn raster_size(&self) -> (u32, u32);
    fn raster_texture(&self) -> &wgpu::Texture;
    fn raster_view(&self) -> &wgpu::TextureView;
    /// On error, this source rolls back only the failed attempt. The caller drops
    /// the encoder; explicit frame_discarded applies only to successful records.
    fn record_frame(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        frame: Self::Frame<'_>,
        target: Option<TargetSlot<'_>>,
    ) -> Result<()>;
    fn frame_retired(&mut self) {}
    fn frame_discarded(&mut self) {}
    fn frames_in_flight(&self) -> usize {
        0
    }
    fn frame_capacity(&self) -> usize {
        usize::MAX
    }
    fn content_version(&self) -> Option<u64> {
        None
    }
    fn redrew_last(&self) -> bool {
        true
    }
    fn gpu_ms(&self, _gpu: &Gpu) -> f64 {
        0.0
    }
    fn read_raster(&self, gpu: &Gpu) -> Result<Vec<u8>> {
        let mut readback = ReadbackRing::new(gpu, self.raster_size(), 1)?;
        let mut bytes = Vec::new();
        readback.submit(
            gpu,
            gpu.encoder("raster readback"),
            self.raster_texture(),
            0,
        )?;
        readback.drain(gpu, |_, pixels| bytes.extend_from_slice(pixels))?;
        Ok(bytes)
    }
}

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use wgpu::util::DeviceExt;

pub const WORLD_SAMPLED_TEXTURES: u32 = 22;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CreationCounts {
    pub buffers: u64,
    pub bind_groups: u64,
    pub query_sets: u64,
    pub textures: u64,
}

/// PIC-COST: with `CUBARIUM_CREATION_LABELS` set, every buffer and bind group made through
/// [`Gpu::buffer`] / [`Gpu::bind_group`] is counted by its label ([`take_creation_labels`]), so a
/// frame's meter can say which ones are made again every picture.
static CREATION_LABELS: std::sync::LazyLock<Option<std::sync::Mutex<std::collections::BTreeMap<String, u64>>>> =
    std::sync::LazyLock::new(|| std::env::var_os("CUBARIUM_CREATION_LABELS").map(|_| Default::default()));

fn tally_label(kind: &str, label: Option<&str>) {
    if let Some(m) = CREATION_LABELS.as_ref()
        && let Ok(mut m) = m.lock()
    {
        *m.entry(format!("{kind}:{}", label.unwrap_or("?"))).or_default() += 1;
    }
}

/// The creations counted by label since the last call (empty unless `CUBARIUM_CREATION_LABELS`).
pub fn take_creation_labels() -> std::collections::BTreeMap<String, u64> {
    CREATION_LABELS.as_ref().and_then(|m| m.lock().ok().map(|mut m| std::mem::take(&mut *m))).unwrap_or_default()
}

/// RENDER-PAR (2026-12-07): the instance flags every device here opens with: `flags` without
/// wgpu's `DEBUG` unless `WGPU_DEBUG` names it (`WGPU_DEBUG=1`, e.g. for RenderDoc).
/// wgpu sets `DEBUG` by itself wherever its crates build with debug assertions (every test and
/// dev build), and under it the SPIR-V writer puts a source line on every statement of every
/// shader, each found by counting the newlines before it (naga `Span::location`): over our
/// generated shaders that was three fifths of a warm render test's CPU time, half a second per
/// water pipeline. It also adds ray-query debug prints and the debug-utils extension. A release
/// build never has it, so test devices now compile the same SPIR-V the app does.
///
/// VEG-3070 (2026-12-13): also without wgpu's check of indirect draw arguments
/// (`VALIDATION_INDIRECT_CALL`, on in every build by default) unless
/// `WGPU_VALIDATION_INDIRECT_CALL` names it. Under it wgpu records every indirect draw in a batch
/// and runs a compute pass over the arguments before the draw may read them, so that a web page
/// cannot draw past a buffer. The renderer writes its own arguments (27 thousand indirect draws
/// a picture in the mature forest), and the check cost the picture thread 1.4 ms of every picture
/// on the RTX 3070 machine. The water device already opens without it (`cubarium-water-gpu`).
pub fn instance_flags(flags: wgpu::InstanceFlags, wgpu_debug: Option<&str>, indirect_check: Option<&str>) -> wgpu::InstanceFlags {
    let mut flags = flags;
    if wgpu_debug.is_none() {
        flags.remove(wgpu::InstanceFlags::DEBUG);
    }
    if indirect_check.is_none() {
        flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    }
    flags
}

/// [`instance_flags`] with this process's `WGPU_DEBUG` and `WGPU_VALIDATION_INDIRECT_CALL`.
fn device_instance_flags(flags: wgpu::InstanceFlags) -> wgpu::InstanceFlags {
    instance_flags(
        flags,
        std::env::var("WGPU_DEBUG").ok().as_deref(),
        std::env::var("WGPU_VALIDATION_INDIRECT_CALL").ok().as_deref(),
    )
}

#[derive(Default)]
struct Creations {
    buffers: std::sync::atomic::AtomicU64,
    bind_groups: std::sync::atomic::AtomicU64,
    query_sets: std::sync::atomic::AtomicU64,
    textures: std::sync::atomic::AtomicU64,
}

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
    pub(crate) resident: crate::pipeline_cache::Resident,
    pub(crate) disk_cache: Option<Arc<crate::pipeline_cache::Disk>>,
    errors: Arc<Mutex<Vec<String>>>,
    lost: Arc<Mutex<Option<String>>>,
    creations: Creations,
    plant_staging: Arc<Mutex<Vec<wgpu::Buffer>>>,
    /// Blocking waits through [`Gpu::wait`] ([`Gpu::waits`]).
    waits: std::sync::atomic::AtomicU64,
    /// This device's number in the process ([`Gpu::id`]).
    id: u64,
    /// FREE-CAM-OOM: allocations made to fail ([`Gpu::set_fail_hook`]; tests).
    fail_hook: std::sync::RwLock<Option<memory::FailHook>>,
    /// VRAM-FIT: the latest allocations asked through the helpers, by label and bytes
    /// ([`Gpu::bytes_asked`]): what a fault's log line names.
    asked: std::sync::Mutex<memory::Asked>,
    /// FREE-THREAD: what a frame frees off its thread ([`Gpu::free_off_frame`]), joined when
    /// the device goes ([`Gpu::close_off_frame`]).
    off_frame: off_frame::OffFrame,
}

/// What a device asks for beyond the shared set: nothing, but on the RTX trial's device
/// ([`Gpu::open_ray_query_trial`]), and ray queries on a device opened while they are
/// allowed ([`allow_ray_queries`]) where the adapter has them (RTX-APP).
#[derive(Default)]
struct DeviceExtras {
    features: wgpu::Features,
    experimental: wgpu::ExperimentalFeatures,
    acceleration_structures: bool,
    /// FSR-ON's tests: features the device does not ask for even where the adapter has them
    /// ([`Gpu::open_without`]); empty everywhere else.
    withheld: wgpu::Features,
}

static PREFERRED_DEVICE: Mutex<Option<String>> = Mutex::new(None);

/// RTX-APP (Wrysk, 2026-10-20: "yes enable in app"): devices opened from now on ask for
/// wgpu's experimental ray queries where the adapter has them. Off until a caller turns it
/// on: the Godot app does (unless its setting says no), the cube, the panel and the tools
/// never do. `CUBARIUM_RTX=0` keeps it off whatever the caller says. Only with the `rtx`
/// feature; without it, nothing asks.
static RAY_QUERIES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Let devices opened from now on ask for ray queries where the adapter has them
/// ([`RAY_QUERIES`]). A device already open keeps what it has.
pub fn allow_ray_queries(on: bool) {
    RAY_QUERIES.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// Whether devices opened now ask for ray queries: allowed, not refused by `CUBARIUM_RTX=0`,
/// and built with the `rtx` feature.
pub fn ray_queries_allowed() -> bool {
    cfg!(feature = "rtx")
        && RAY_QUERIES.load(std::sync::atomic::Ordering::SeqCst)
        && !std::env::var("CUBARIUM_RTX").is_ok_and(|v| matches!(v.trim(), "0" | "off" | "false" | "no"))
}

/// Whether a device opened on an adapter with `features` asks for ray queries, given they are
/// `allowed`: only where the adapter has them, so an adapter without them gets the march.
pub fn asks_ray_queries(allowed: bool, features: wgpu::Features) -> bool {
    allowed && features.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
}

/// The extras a device on `adapter` asks for when nobody asked for any: ray queries where
/// allowed and the adapter has them (RTX-APP).
fn app_extras(adapter: &wgpu::Adapter) -> DeviceExtras {
    #[cfg(feature = "rtx")]
    if asks_ray_queries(ray_queries_allowed(), adapter.features()) {
        return DeviceExtras {
            features: wgpu::Features::EXPERIMENTAL_RAY_QUERY,
            experimental: crate::rtx_token::experimental_features(),
            acceleration_structures: true,
            withheld: wgpu::Features::empty(),
        };
    }
    let _ = adapter;
    DeviceExtras::default()
}

/// The next [`Gpu::id`].
static NEXT_GPU_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Keep rendering on the host's adapter when possible. `CUBARIUM_GPU` takes priority.
pub fn prefer_device(name: &str) {
    *PREFERRED_DEVICE.lock().unwrap_or_else(|e| e.into_inner()) = Some(name.to_owned());
}

fn preferred_device() -> Option<String> {
    std::env::var("CUBARIUM_GPU")
        .ok()
        .filter(|name| !name.is_empty())
        .or_else(|| {
            PREFERRED_DEVICE
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        })
}

impl Gpu {
    /// This device's number, unique in the process: wgpu numbers its resource ids per
    /// instance, so two devices' layouts made in the same order compare equal, and only this
    /// tells them apart (WARM-TESTS, 2026-10-20).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Whether this device traces rays in hardware: it was opened with wgpu's experimental
    /// ray queries (RTX-APP, [`allow_ray_queries`]; or RTX-TRIAL's own device). Without them
    /// the free camera's sun is marched, the same picture.
    pub fn ray_queries(&self) -> bool {
        self.device.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
    }

    pub fn open() -> Result<Self> {
        // RENDER-FAST: this crate's own tests keep no cache file unless the run names one (the
        // render check's setup script does: one file per adapter that every test seeds from).
        #[cfg(test)]
        let directory = std::env::var_os("CUBARIUM_PIPELINE_CACHE").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
        #[cfg(not(test))]
        let directory = {
            crate::pipeline_cache::init_default_dir();
            crate::pipeline_cache::dir()
        };
        Self::open_with_cache_dir(directory)
    }

    /// Open with an explicit per-device cache directory, independent of the
    /// application default. Passing None disables disk writes.
    pub fn open_with_cache_dir(directory: Option<std::path::PathBuf>) -> Result<Self> {
        pollster::block_on(Self::open_async(directory))
    }

    /// Create the window's instance and surface before selecting its adapter.
    /// Pass a descriptor created with `new_with_display_handle_from_env`.
    /// The owned display is essential for GLES presentation. The surface retains
    /// the window owner, so neither handle borrows the platform event loop.
    pub fn open_for_window<W>(
        mut descriptor: wgpu::InstanceDescriptor,
        window: Arc<W>,
    ) -> Result<(Self, wgpu::Surface<'static>)>
    where
        W: wgpu::DisplayAndWindowHandle + 'static,
    {
        descriptor.flags = device_instance_flags(descriptor.flags);
        ensure!(
            descriptor.display.is_some(),
            "window GPU requires an owned display"
        );
        let backends = descriptor.backends;
        let instance = wgpu::Instance::new(descriptor);
        let surface = instance
            .create_surface(window)
            .context("create owned window surface")?;
        #[cfg(test)]
        let directory = None;
        #[cfg(not(test))]
        let directory = {
            crate::pipeline_cache::init_default_dir();
            crate::pipeline_cache::dir()
        };
        let gpu = pollster::block_on(Self::open_instance(
            instance,
            backends,
            Some(&surface),
            directory,
            DeviceExtras::default(),
        ))?;
        Ok((gpu, surface))
    }

    /// FSR-ON's tests: a device like [`Gpu::open`]'s that does not ask for `withheld` (to
    /// stand for an adapter without them, such as one FSR cannot run on).
    #[cfg(test)]
    pub(crate) fn open_without(withheld: wgpu::Features) -> Result<Self> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        descriptor.flags = device_instance_flags(descriptor.flags);
        let backends = descriptor.backends;
        let directory = std::env::var_os("CUBARIUM_PIPELINE_CACHE").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
        let extras = DeviceExtras { withheld, ..DeviceExtras::default() };
        pollster::block_on(Self::open_instance(wgpu::Instance::new(descriptor), backends, None, directory, extras))
    }

    async fn open_async(directory: Option<std::path::PathBuf>) -> Result<Self> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        descriptor.flags = device_instance_flags(descriptor.flags);
        let backends = descriptor.backends;
        Self::open_instance(wgpu::Instance::new(descriptor), backends, None, directory, DeviceExtras::default()).await
    }

    /// RTX-TRIAL's own headless Vulkan device (Wrysk, 2026-10-20): asks for
    /// `EXPERIMENTAL_RAY_QUERY` and the acceleration-structure limits (every device takes
    /// the adapter's buffer sizes). Built only with the `rtx` feature, which is off by
    /// default. (The app's own device asks for ray queries too where allowed,
    /// [`allow_ray_queries`], RTX-APP.)
    #[cfg(feature = "rtx")]
    pub fn open_ray_query_trial() -> Result<Self> {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        descriptor.flags = device_instance_flags(descriptor.flags);
        descriptor.backends = wgpu::Backends::VULKAN;
        let backends = descriptor.backends;
        let extras = DeviceExtras {
            features: wgpu::Features::EXPERIMENTAL_RAY_QUERY,
            experimental: crate::rtx_token::experimental_features(),
            acceleration_structures: true,
            withheld: wgpu::Features::empty(),
        };
        pollster::block_on(Self::open_instance(wgpu::Instance::new(descriptor), backends, None, None, extras))
    }

    async fn open_instance(
        instance: wgpu::Instance,
        backends: wgpu::Backends,
        surface: Option<&wgpu::Surface<'_>>,
        cache_directory: Option<std::path::PathBuf>,
        extras: DeviceExtras,
    ) -> Result<Self> {
        let preferred = if let Some(name) = preferred_device() {
            let name = name.to_lowercase();
            instance
                .enumerate_adapters(backends)
                .await
                .into_iter()
                .find(|adapter| {
                    adapter.get_info().name.to_lowercase().contains(&name)
                        && surface.is_none_or(|surface| adapter.is_surface_supported(surface))
                })
        } else {
            None
        };
        let adapter = match preferred {
            Some(adapter) => adapter,
            None => instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: surface,
                    ..Default::default()
                })
                .await
                .context("request wgpu adapter")?,
        };
        let name = adapter.get_info().name;
        // RTX-APP: a device nobody asked extras of asks for ray queries where allowed and
        // the adapter has them; if the driver then refuses the device, it is asked for again
        // without them (the march draws the sun).
        let asked_app = extras.features.is_empty() && !extras.acceleration_structures;
        let extras = if asked_app { DeviceExtras { withheld: extras.withheld, ..app_extras(&adapter) } } else { extras };
        let opened = Self::request(&adapter, &name, &extras).await;
        let (device, queue) = match opened {
            Err(e) if asked_app && extras.acceleration_structures => {
                eprintln!("cubarium GPU: {name} refused a device with ray queries ({e:#}); opening one without");
                Self::request(&adapter, &name, &DeviceExtras::default()).await?
            }
            other => other?,
        };
        let errors = Arc::new(Mutex::new(Vec::new()));
        let reported = errors.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            eprintln!("cubarium GPU: {error}");
            let mut errors = reported.lock().unwrap_or_else(|e| e.into_inner());
            if errors.len() < 64 {
                errors.push(error.to_string());
            }
        }));
        Self::finish_open(instance, adapter, device, queue, name, errors, cache_directory)
    }

    /// The device and queue for `extras` on `adapter`.
    async fn request(adapter: &wgpu::Adapter, name: &str, extras: &DeviceExtras) -> Result<(wgpu::Device, wgpu::Queue)> {
        let required_features = adapter.features()
            & (wgpu::Features::IMMEDIATES
                | wgpu::Features::TIMESTAMP_QUERY
                | wgpu::Features::PIPELINE_STATISTICS_QUERY
                | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
                | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
                | wgpu::Features::PIPELINE_CACHE
                // PIC-FINE: the fine pass's multi-draws name each draw's entries by its first
                // instance (without it every fine draw is recorded on its own, as before).
                // PIC-VINES: so do the fine vine's (their meshes' places in one slab,
                // `mesh_core/vines.rs`; drawn directly without it).
                | wgpu::Features::INDIRECT_FIRST_INSTANCE
                // PLANT-WHY: the counted frame's plant visibility statistics
                // (`render_core::plant_why::VisStats`); a query only a counted frame begins.
                | wgpu::Features::PIPELINE_STATISTICS_QUERY);
        ensure!(
            adapter.features().contains(extras.features),
            "{name} lacks {:?}",
            extras.features - adapter.features()
        );
        // FSR-PORT (from the fsr-spike trial): the FSR upscaler's features where the adapter has
        // them (`render_core/fsr.rs`; the full SDK resource set on the desktop's cards). Only the
        // `smooth_resolve = "fsr"` switch uses them. CUBARIUM_FSR_SDK_FORMATS=1 asks only for
        // the port's no-subgroup, buffer-atomics set (the trial's diagnosis).
        let fsr = if std::env::var("CUBARIUM_FSR_SDK_FORMATS").as_deref() == Ok("1") {
            adapter.features() & sp_fidelity_wgpu::sdk_formats_required_features()
        } else {
            sp_fidelity_wgpu::features_for(adapter.features()).unwrap_or_default()
        };
        let required_features = (required_features | fsr | extras.features) - extras.withheld;
        // Portable defaults cover our 4096x2048 figure atlas, <=4 MiB storage
        // records, <=4 KiB uniforms, six storage buffers and four attachments.
        // Figure composites add four images to the world's seventeen; plants
        // use the largest immediate block (64 bytes). Preserve adapter texture
        // resolution for wide worlds/displays; those caps reserve no images.
        let required_limits = wgpu::Limits {
            // WATER-SPEED: six more where the adapter has them (the water shade then reads the
            // core's images directly rather than copies of them).
            max_sampled_textures_per_shader_stage: mesh_core::water::DIRECT_SAMPLED_TEXTURES
                .min(adapter.limits().max_sampled_textures_per_shader_stage),
            // WATER-FAR: the water shade's storage buffers (its copies of the core's images on
            // a device short of sampled images, its counters, the mesh's floors) past the
            // portable eight, where the adapter has them.
            // MODELS-SHADOW: one more, the core's fine sun buffer in every pass that shades
            // with the sun (`render_core/fine_sun.rs`; the plant shade then holds 13).
            // FINE-PLANTS-6: the grown plants in the plant pass fit within it (the fine pass's
            // one arena in the plant shade: 13; the hand-over list only in its visibility).
            max_storage_buffers_per_shader_stage: 13.min(adapter.limits().max_storage_buffers_per_shader_stage).max(8),
            // FSR-PORT: the FSR upscaler's passes bind up to six storage images.
            max_storage_textures_per_shader_stage: 6.min(adapter.limits().max_storage_textures_per_shader_stage),
            max_immediate_size: if required_features.contains(wgpu::Features::IMMEDIATES) {
                64
            } else {
                0
            },
            // WATER-FAR-3: the adapter's buffer sizes, on every device: the mesh's floor room
            // under water (`mesh_core.rs` `floor_bytes`) is 16 B a sample of every pixel,
            // 133 MB at 1080p on 4 samples and 531 MB at 4K, over wgpu's default binding of
            // 128 MiB (the room is clamped to what the device has; past it no pixel lends).
            // RTX-MESH's trial device took them already (the walk's upload ring for a
            // 512x128x512 world is 418 MB, over the default 256 MB; it splits where smaller).
            max_buffer_size: adapter.limits().max_buffer_size,
            max_storage_buffer_binding_size: adapter.limits().max_storage_buffer_binding_size,
            ..wgpu::Limits::default().using_resolution(adapter.limits())
        };
        let required_limits = if extras.acceleration_structures {
            required_limits.using_acceleration_structure_values(adapter.limits())
        } else {
            required_limits
        };
        adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Cubarium"),
                required_features,
                required_limits,
                memory_hints: wgpu::MemoryHints::Performance,
                experimental_features: extras.experimental,
                ..Default::default()
            })
            .await
            .context("request wgpu device")
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_open(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        name: String,
        errors: Arc<Mutex<Vec<String>>>,
        cache_directory: Option<std::path::PathBuf>,
    ) -> Result<Self> {
        let lost = Arc::new(Mutex::new(None));
        let reported = lost.clone();
        device.set_device_lost_callback(move |reason, message| {
            if reason == wgpu::DeviceLostReason::Destroyed {
                return;
            }
            let message = format!("device lost ({reason:?}): {message}");
            eprintln!("cubarium GPU: {message}");
            *reported.lock().unwrap_or_else(|e| e.into_inner()) = Some(message);
        });
        let disk_cache =
            crate::pipeline_cache::Disk::open(&device, &adapter.get_info(), cache_directory).map(Arc::new);
        Ok(Self {
            disk_cache,
            errors,
            lost,
            creations: Default::default(),
            plant_staging: Default::default(),
            waits: Default::default(),
            id: NEXT_GPU_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            fail_hook: Default::default(),
            asked: Default::default(),
            off_frame: Default::default(),
            instance,
            adapter,
            device,
            queue,
            name,
            resident: Default::default(),
        })
    }

    pub fn disk_cache_stats(&self) -> Option<(bool, usize)> {
        self.disk_cache
            .as_ref()
            .map(|c| (c.loaded, c.uses.load(std::sync::atomic::Ordering::Relaxed)))
    }

    /// The disk cache's bytes: what it was seeded with at open, or last saved. The driver
    /// holds a cache this size in host memory for the device's life (diagnostics).
    pub fn disk_cache_bytes(&self) -> Option<usize> {
        self.disk_cache.as_ref().map(|c| c.bytes())
    }

    pub fn pipeline_cache_stats(&self) -> crate::pipeline_cache::Stats {
        self.resident.stats()
    }
    pub(crate) fn cached_shader_module(
        &self,
        d: wgpu::ShaderModuleDescriptor<'_>,
    ) -> wgpu::ShaderModule {
        self.resident.shader(&self.device, d)
    }
    /// The fragment module for `shader` under `spec`, and whether a pipeline sets its
    /// override constants: its specialised, inlined naga module when inlining is on and
    /// succeeded (SHADER-INLINE; no overrides left, so no constants), else its WGSL (whose
    /// overrides the pipeline sets); both cached for the device's life.
    pub(crate) fn fragment_module(
        &self,
        shader: crate::wgpu_backend::shader::Shader,
        spec: crate::wgpu_backend::shader::Specialization,
    ) -> (wgpu::ShaderModule, bool) {
        match shader.inlined(spec) {
            Some(module) => (
                self.resident.shader_keyed(
                    &self.device,
                    format!("{}-{}", shader.inlined_key(), crate::wgpu_backend::shader::spec_bits(spec)),
                    wgpu::ShaderModuleDescriptor {
                        label: Some(shader.name()),
                        source: wgpu::ShaderSource::Naga(std::borrow::Cow::Borrowed(module)),
                    },
                ),
                false,
            ),
            None => (
                self.cached_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(shader.name()),
                    source: wgpu::ShaderSource::Wgsl(shader.runtime_source().into()),
                }),
                true,
            ),
        }
    }
    pub(crate) fn cached_bind_group_layout(
        &self,
        d: &wgpu::BindGroupLayoutDescriptor<'_>,
    ) -> wgpu::BindGroupLayout {
        self.resident.group(&self.device, d)
    }
    pub(crate) fn cached_pipeline_layout(
        &self,
        d: &wgpu::PipelineLayoutDescriptor<'_>,
    ) -> wgpu::PipelineLayout {
        self.resident.layout(&self.device, d)
    }
    pub(crate) fn cached_render_pipeline(
        &self,
        d: &wgpu::RenderPipelineDescriptor<'_>,
    ) -> Result<wgpu::RenderPipeline> {
        let mut descriptor = d.clone();
        descriptor.cache = self.disk_cache.as_ref().map(|c| &c.cache);
        self.resident
            .pipeline(&self.device, &descriptor, self.disk_cache.as_deref())
    }

    /// The disk pipeline cache for a pipeline about to be created outside
    /// [`Self::cached_render_pipeline`] (compute pipelines, the resolves), counted among the
    /// cache's uses so a later [`crate::pipeline_cache::save_soon`] saves it.
    pub(crate) fn disk_pipeline_cache(&self) -> Option<&wgpu::PipelineCache> {
        self.disk_cache.as_ref().map(|c| {
            c.uses.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            &c.cache
        })
    }

    pub(crate) fn validated<T>(
        &self,
        label: &str,
        create: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        crate::pipeline_cache::validated(&self.device, label, create)
    }

    /// Validation errors are logged at their origin and can be collected without
    /// poisoning another renderer sharing this device. Device loss is permanent.
    pub fn take_errors(&self) -> Vec<String> {
        std::mem::take(&mut *self.errors.lock().unwrap_or_else(|e| e.into_inner()))
    }
    pub fn check_alive(&self) -> Result<()> {
        if let Some(error) = self.lost.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            anyhow::bail!("{error}");
        }
        Ok(())
    }
    /// **Mark this device faulted** (SKY-BAKE-BOUND, after the 10-21 freeze): from now on
    /// [`Self::check_alive`] fails, as on a lost device, so every path that asks before it
    /// submits stops submitting to it, and [`Self::wait`] fails without polling it. A device that
    /// is already lost or faulted keeps its first reason.
    pub fn fault(&self, why: &str) {
        let mut lost = self.lost.lock().unwrap_or_else(|e| e.into_inner());
        if lost.is_none() {
            eprintln!("cubarium GPU: {why}: nothing more is submitted to this device");
            *lost = Some(format!("device faulted: {why}"));
        }
    }
    /// Block until `submission` (`None`: everything submitted) finishes on the GPU, or
    /// `timeout`; counted ([`Self::waits`]). ASTRA D4: the free camera's asynchronous frames
    /// and picks wait through none of these. As [`Self::wait_off_frame`].
    pub fn wait(&self, submission: Option<wgpu::SubmissionIndex>, timeout: Duration) -> Result<wgpu::PollStatus> {
        self.waits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.wait_off_frame(submission, timeout)
    }
    /// [`Self::wait`], not counted: for waits off the frame path (the sky bake's). A device that
    /// is lost or faulted fails at once and is not polled (wgpu panics polling a lost device);
    /// a wait that times out marks the device faulted ([`Self::fault`]): a submission that
    /// outruns it is one the GPU could not finish or preempt, and another would only pile up.
    pub fn wait_off_frame(&self, submission: Option<wgpu::SubmissionIndex>, timeout: Duration) -> Result<wgpu::PollStatus> {
        self.check_alive()?;
        match self.device.poll(wgpu::PollType::Wait { submission_index: submission, timeout: Some(timeout) }) {
            Ok(status) => Ok(status),
            Err(error) => {
                if matches!(error, wgpu::PollError::Timeout) {
                    self.fault(&format!("a submission still running after {timeout:?}"));
                }
                Err(error.into())
            }
        }
    }
    /// PRESENT-PACE: **wait for `submission` until `deadline`, as an idle wait**: true once it
    /// has finished (its callbacks have run on this thread's poll), false at the deadline. A
    /// deadline passing is no fault (the caller only waits for whichever comes first: this
    /// frame, or the time to begin the next); a lost or faulted device fails at once, unpolled.
    /// Not counted in [`Self::waits`] (no frame waits on it).
    pub fn wait_until(&self, submission: wgpu::SubmissionIndex, deadline: Instant) -> Result<bool> {
        self.check_alive()?;
        let timeout = deadline.saturating_duration_since(Instant::now());
        match self.device.poll(wgpu::PollType::Wait { submission_index: Some(submission), timeout: Some(timeout) }) {
            Ok(_) => Ok(true),
            Err(wgpu::PollError::Timeout) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
    /// **A poll that never blocks** (map callbacks, finished submissions): as
    /// `device.poll(Poll)`, but a lost or faulted device fails at once and is not polled
    /// (SKYCUT-BOUND: wgpu panics polling a lost device; [`Self::wait_off_frame`] does the same).
    pub fn poll_now(&self) -> Result<wgpu::PollStatus> {
        self.check_alive()?;
        Ok(self.device.poll(wgpu::PollType::Poll)?)
    }
    /// FREE-THREAD: **free `item` (a replaced plant front) on this device's freeing thread**,
    /// never waiting for it: a full or closed queue frees it here (`off_frame.rs`).
    pub(crate) fn free_off_frame<T: Send + 'static>(&self, item: T) -> off_frame::Freed {
        self.off_frame.hand(item)
    }
    /// FREE-THREAD: close the freeing thread's queue and wait (bounded) for it to free what
    /// it holds; later hand-overs free in place. The device's drop does this; an owner that
    /// lets a shared device go at teardown calls it first, in case another holder keeps the
    /// device past the process's end.
    pub fn close_off_frame(&self) {
        self.off_frame.close();
    }
    /// How many blocking waits went through [`Self::wait`] on this device (the readback
    /// ring's drain, the render core's synchronous frames and readbacks, headless frames).
    pub fn waits(&self) -> u64 {
        self.waits.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn creation_counts(&self) -> CreationCounts {
        use std::sync::atomic::Ordering::Relaxed;
        CreationCounts {
            buffers: self.creations.buffers.load(Relaxed),
            bind_groups: self.creations.bind_groups.load(Relaxed),
            query_sets: self.creations.query_sets.load(Relaxed),
            textures: self.creations.textures.load(Relaxed),
        }
    }
    pub(crate) fn buffer(&self, d: &wgpu::BufferDescriptor<'_>) -> wgpu::Buffer {
        self.creations
            .buffers
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tally_label("buffer", d.label);
        if self.fails(d.label.unwrap_or(""), d.size) {
            // FREE-CAM-OOM's test hook: an invalid buffer (both map usages: refused).
            let usage = d.usage | wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::MAP_WRITE;
            return self.device.create_buffer(&wgpu::BufferDescriptor { usage, mapped_at_creation: false, ..d.clone() });
        }
        self.device.create_buffer(d)
    }
    pub(crate) fn bind_group(&self, d: &wgpu::BindGroupDescriptor<'_>) -> wgpu::BindGroup {
        self.creations
            .bind_groups
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tally_label("group", d.label);
        self.device.create_bind_group(d)
    }
    pub(crate) fn query_set(&self, d: &wgpu::QuerySetDescriptor<'_>) -> wgpu::QuerySet {
        self.creations
            .query_sets
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.device.create_query_set(d)
    }

    pub fn encoder(&self, label: &str) -> wgpu::CommandEncoder {
        self.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) })
    }

    pub fn texture(
        &self,
        label: &str,
        size: wgpu::Extent3d,
        dimension: wgpu::TextureDimension,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::Texture {
        self.creations
            .textures
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.sized_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension,
            format,
            usage,
            view_formats: &[],
        })
    }

    /// A staging buffer retained by the command encoder, not a deferred queue write.
    pub fn upload_texture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        origin: wgpu::Origin3d,
        size: wgpu::Extent3d,
        bytes_per_texel: u32,
        bytes: &[u8],
    ) -> Result<()> {
        ensure!(
            size.width > 0
                && size.height > 0
                && size.depth_or_array_layers > 0
                && bytes_per_texel > 0,
            "texture upload requires nonempty dimensions"
        );
        let row = size
            .width
            .checked_mul(bytes_per_texel)
            .context("upload row overflow")?;
        let stride =
            row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let rows = (size.height as usize)
            .checked_mul(size.depth_or_array_layers as usize)
            .context("upload rows overflow")?;
        ensure!(
            bytes.len() == row as usize * rows,
            "texture upload byte count does not match extent"
        );
        let mut padded = vec![0; stride as usize * rows];
        for (src, dst) in bytes
            .chunks_exact(row as usize)
            .zip(padded.chunks_exact_mut(stride as usize))
        {
            dst[..src.len()].copy_from_slice(src);
        }
        let staging = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("texture upload"),
                contents: &padded,
                usage: wgpu::BufferUsages::COPY_SRC,
            });
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: Some(size.height),
                },
            },
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            },
            size,
        );
        Ok(())
    }
}

/// Shared last pass: nearest panel mapping or the existing linear-light window
/// area average. Uniform data is captured in the recording's own buffer.
pub struct PresentPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    resources: Mutex<Vec<PresentResources>>,
}
struct PresentResources {
    raster: wgpu::TextureView,
    uniform: wgpu::Buffer,
    stride: u64,
    groups: Vec<wgpu::BindGroup>,
    uploads: upload::UploadRing,
}

impl PresentPass {
    pub fn panel_transform(
        transform: crate::render::PresentTransform,
        target_size: (u32, u32),
    ) -> [f32; 8] {
        transform.push(target_size)
    }

    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Result<Self> {
        gpu.validated("present construction", || Self::build(gpu, format))
    }
    fn build(gpu: &Gpu, format: wgpu::TextureFormat) -> Result<Self> {
        let shader = gpu.cached_shader_module(wgpu::include_wgsl!("../shaders/present.wgsl"));
        let layout = gpu.cached_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("present resources"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(32),
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = gpu.cached_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("present"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = gpu.cached_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("present"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })?;
        Ok(Self {
            pipeline,
            layout,
            resources: Mutex::new(Vec::new()),
        })
    }

    pub fn record(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        raster: &wgpu::TextureView,
        target: &wgpu::TextureView,
        transform: [f32; 8],
    ) -> bool {
        match self.record_inner(gpu, encoder, raster, target, transform) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("cubarium: present recording failed: {error:#}");
                false
            }
        }
    }
    fn record_inner(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        raster: &wgpu::TextureView,
        target: &wgpu::TextureView,
        transform: [f32; 8],
    ) -> Result<()> {
        let mut resources = self.resources.lock().unwrap_or_else(|e| e.into_inner());
        let index = if let Some(i) = resources.iter().position(|r| r.raster == *raster) {
            i
        } else {
            let stride = u64::from(gpu.device.limits().min_uniform_buffer_offset_alignment).max(32);
            let uniform = upload::buffer(
                gpu,
                "present uniform ring",
                stride * 4,
                wgpu::BufferUsages::UNIFORM,
            );
            let groups = (0..4)
                .map(|slot| {
                    gpu.bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("present"),
                        layout: &self.layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(raster),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: &uniform,
                                    offset: stride * slot,
                                    size: wgpu::BufferSize::new(32),
                                }),
                            },
                        ],
                    })
                })
                .collect();
            resources.push(PresentResources {
                raster: raster.clone(),
                uniform,
                stride,
                groups,
                uploads: upload::UploadRing::new(gpu, 256, 4),
            });
            resources.len() - 1
        };
        gpu.poll_now()?;
        let r = &mut resources[index];
        r.uploads.reclaim_completed();
        let slot = r.uploads.available().context("present ring is full")?;
        let uploaded = (|| -> Result<()> {
            let mut writer = r.uploads.begin(gpu, slot)?;
            writer.bytes(
                encoder,
                &r.uniform,
                r.stride * slot as u64,
                bytemuck::cast_slice(&transform),
            )?;
            writer.finish(encoder);
            Ok(())
        })();
        if uploaded.is_err() {
            r.uploads.discard_slot(slot);
        }
        uploaded?;
        let bind = &r.groups[slot];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("present"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
    pub(crate) fn discarded(&self) {
        for r in self
            .resources
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter_mut()
        {
            r.uploads.discard_last();
        }
    }
}

/// Borrowed GPU mapping. Consumers copy complete rows straight into their final
/// destination; padding never becomes another frame-sized allocation.
#[derive(Clone, Copy)]
pub struct ReadbackRows<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub row_bytes: usize,
    pub height: usize,
    /// FRAME-HANDOFF: the slot the frame was handed over in (no rows are read back then,
    /// unless the handoff verifies: `height` 0 means none).
    pub handoff: Option<&'a Arc<crate::handoff::SlotTicket>>,
}
impl ReadbackRows<'_> {
    pub fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.data
            .chunks_exact(self.stride)
            .take(self.height)
            .map(|row| &row[..self.row_bytes])
    }
    pub fn copy_into(&self, destination: &mut Vec<u8>) {
        destination.clear();
        destination.reserve(self.row_bytes * self.height);
        if self.row_bytes == self.stride {
            destination.extend_from_slice(&self.data[..self.row_bytes * self.height]);
        } else {
            for row in self.rows() {
                destination.extend_from_slice(row);
            }
        }
    }
}

type MapReply = Arc<Mutex<Option<Result<(), wgpu::BufferAsyncError>>>>;

struct ReadbackSlot {
    /// VRAM: made the first time a frame in this slot is read back; never while the frame
    /// handoff takes every frame (at 3840x2160 each is 32 MiB).
    buffer: Option<wgpu::Buffer>,
    ready: MapReply,
    // Map and handoff callbacks may be dispatched by another device poller.
    callbacks: Arc<crate::handoff::Bell>,
    callbacks_due: u64,
    tag: u64,
    submission: Option<wgpu::SubmissionIndex>,
    /// The frame's bytes were copied into `buffer` and it is mapping (false: handed over in
    /// a slot alone).
    read_back: bool,
    /// FRAME-HANDOFF: the slot the frame went into, done once our GPU finished it.
    handoff: Option<Arc<crate::handoff::SlotTicket>>,
}

/// Ordered asynchronous readback. A mapped slot is reusable only after poll has
/// copied its bytes and unmapped it. Completion callbacks never touch renderer state.
/// VRAM: a slot's buffer is made when a frame first goes the CPU way in it, so a ring whose
/// frames the handoff takes holds none, and one is made as soon as a frame is not taken.
pub struct ReadbackRing {
    slots: Vec<ReadbackSlot>,
    /// The bytes of one slot's buffer.
    slot_bytes: u64,
    flight: VecDeque<usize>,
    size: (u32, u32),
    bytes_per_pixel: u32,
    stride: u32,
    tight: Vec<u8>,
    /// FRAME-HANDOFF: where frames go instead of (or, verifying, as well as) the read-back.
    handoff: Option<Arc<dyn crate::handoff::FrameHandoff>>,
}

/// Bytes per pixel for a texture format supported by [`ReadbackRing`] (`4` for RGBA8, `8` for
/// `Rgba16Float`).
pub fn readback_bytes_per_pixel(format: wgpu::TextureFormat) -> Result<u32> {
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => Ok(4),
        wgpu::TextureFormat::Rgba16Float => Ok(8),
        other => anyhow::bail!("readback expects RGBA8 or RGBA16F texture, got {other:?}"),
    }
}

/// Aligned row stride in bytes for `width` pixels of `bytes_per_pixel` bytes each.
pub fn readback_stride(width: u32, bytes_per_pixel: u32) -> Result<u32> {
    let row = width.checked_mul(bytes_per_pixel).context("readback row overflow")?;
    Ok(row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

impl ReadbackRing {
    /// The ring's buffers are made as frames are read back (VRAM), not here.
    pub fn new(gpu: &Gpu, size: (u32, u32), slots: usize) -> Result<Self> {
        Self::new_for_format(gpu, size, slots, wgpu::TextureFormat::Rgba8UnormSrgb)
    }

    /// HDR-OUTPUT: a readback ring sized for `format` (`Rgba8Unorm`/`Rgba8UnormSrgb` at 4 B/px,
    /// or `Rgba16Float` at 8 B/px). Buffers are allocated lazily on first CPU readback.
    pub fn new_for_format(_gpu: &Gpu, size: (u32, u32), slots: usize, format: wgpu::TextureFormat) -> Result<Self> {
        ensure!(
            size.0 > 0 && size.1 > 0 && slots > 0,
            "readback requires a nonempty extent and ring"
        );
        let bytes_per_pixel = readback_bytes_per_pixel(format)?;
        let stride = readback_stride(size.0, bytes_per_pixel)?;
        let slots = (0..slots)
            .map(|_| ReadbackSlot {
                buffer: None,
                ready: Arc::new(Mutex::new(None)),
                callbacks: Arc::default(),
                callbacks_due: 0,
                tag: 0,
                submission: None,
                read_back: false,
                handoff: None,
            })
            .collect();
        Ok(Self {
            slots,
            slot_bytes: u64::from(stride) * u64::from(size.1),
            flight: VecDeque::new(),
            size,
            bytes_per_pixel,
            stride,
            tight: Vec::new(),
            handoff: None,
        })
    }

    /// FRAME-HANDOFF: hand frames over through `handoff` from the next submit (`None`: read
    /// every frame back).
    pub fn set_handoff(&mut self, handoff: Option<Arc<dyn crate::handoff::FrameHandoff>>) {
        self.handoff = handoff;
    }

    pub fn in_flight(&self) -> usize {
        self.flight.len()
    }

    /// PRESENT-PACE: the oldest frame in flight, its tag and its submission (what finishes
    /// first: the queue runs in order).
    pub fn oldest(&self) -> Option<(u64, wgpu::SubmissionIndex)> {
        let slot = &self.slots[*self.flight.front()?];
        Some((slot.tag, slot.submission.clone()?))
    }

    /// VRAM: the slots holding a read-back buffer (made at a slot's first frame read back).
    pub fn buffers_made(&self) -> usize {
        self.slots.iter().filter(|s| s.buffer.is_some()).count()
    }
    pub fn can_submit(&self) -> bool {
        self.flight.len() < self.slots.len() && self.handoff.as_ref().is_none_or(|h| h.has_room(self.size))
    }

    pub fn can_submit_source<S: FrameSource>(&self, source: &S) -> bool {
        self.can_submit() && source.frames_in_flight() < source.frame_capacity()
    }

    pub fn submit_source<S: FrameSource>(
        &mut self,
        gpu: &Gpu,
        source: &mut S,
        frame: S::Frame<'_>,
        tag: u64,
    ) -> Result<bool> {
        if !self.can_submit_source(source) {
            return Ok(false);
        }
        let mut encoder = gpu.encoder("world and readback");
        source.record_frame(gpu, &mut encoder, frame, None)?;
        match self.submit(gpu, encoder, source.raster_texture(), tag) {
            Ok(true) => Ok(true),
            result => {
                source.frame_discarded();
                result
            }
        }
    }

    pub fn poll_source<S: FrameSource>(
        &mut self,
        gpu: &Gpu,
        source: &mut S,
        mut done: impl FnMut(u64, &[u8]),
    ) -> Result<usize> {
        let mut tight = std::mem::take(&mut self.tight);
        let result = self.poll_source_rows(gpu, source, |tag, rows| {
            if rows.stride == rows.row_bytes {
                done(tag, rows.data);
            } else {
                rows.copy_into(&mut tight);
                done(tag, &tight);
            }
        });
        self.tight = tight;
        result
    }
    pub fn drain_source<S: FrameSource>(
        &mut self,
        gpu: &Gpu,
        source: &mut S,
        mut done: impl FnMut(u64, &[u8]),
    ) -> Result<usize> {
        let mut tight = std::mem::take(&mut self.tight);
        let result = self.drain_source_rows(gpu, source, |tag, rows| {
            if rows.stride == rows.row_bytes {
                done(tag, rows.data);
            } else {
                rows.copy_into(&mut tight);
                done(tag, &tight);
            }
        });
        self.tight = tight;
        result
    }
    pub fn poll_source_rows<S: FrameSource>(
        &mut self,
        gpu: &Gpu,
        source: &mut S,
        mut done: impl FnMut(u64, ReadbackRows<'_>),
    ) -> Result<usize> {
        let before = self.in_flight();
        let mut delivered = 0;
        let result = self.poll_rows(gpu, |tag, rows| {
            source.frame_retired();
            delivered += 1;
            done(tag, rows);
        });
        for _ in delivered..before - self.in_flight() {
            source.frame_retired();
        }
        result
    }
    pub fn drain_source_rows<S: FrameSource>(
        &mut self,
        gpu: &Gpu,
        source: &mut S,
        mut done: impl FnMut(u64, ReadbackRows<'_>),
    ) -> Result<usize> {
        let before = self.in_flight();
        let mut delivered = 0;
        let result = self.drain_rows(gpu, |tag, rows| {
            source.frame_retired();
            delivered += 1;
            done(tag, rows);
        });
        for _ in delivered..before - self.in_flight() {
            source.frame_retired();
        }
        result
    }

    /// Submit the world/present recording and its readback copy in one ordered batch.
    pub fn submit(
        &mut self,
        gpu: &Gpu,
        encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        tag: u64,
    ) -> Result<bool> {
        self.submit_checked(gpu, encoder, texture, tag, || Ok(()))
    }

    /// [`Self::submit`], with `check` asked after the encoder is finished and before anything
    /// is submitted (FREE-CAM-OOM: the error scopes the frame was recorded in). When it fails
    /// nothing is submitted, no slot is taken, and its error comes back.
    pub fn submit_checked(
        &mut self,
        gpu: &Gpu,
        encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        tag: u64,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        self.submit_checked_timed(gpu, encoder, texture, tag, None, check)
    }

    /// As [`Self::submit_checked`], optionally stamping entry, copy prepared, encoder finished,
    /// check passed, queue submit start and end, and handoff validation done (same as queue
    /// end for readback alone). Use the stamps only on success (`Ok(true)`).
    pub fn submit_checked_timed(
        &mut self,
        gpu: &Gpu,
        encoder: wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        tag: u64,
        stamps: Option<&mut [Instant; 7]>,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        self.submit_parts_timed(gpu, encoder, Vec::new(), None, texture, tag, stamps, |_| check())
    }

    /// FINISH-ASIDE: [`Self::submit_checked_timed`] for a frame recorded in parts: `before`,
    /// its earlier encoders (being finished on helpers, [`finish_aside`]), are joined once
    /// `encoder` (the last part, with the read-back copy) is finished here, and submitted
    /// ahead of it in the same submission. The last part's finish has a fault scope of its
    /// own, so `check` is handed what the helpers' finishes and then the last raised
    /// ([`GpuFault::first_of`]); a fault there must fail `check`, and then nothing is
    /// submitted. The waits and finishes are counted into `meter`. With `before` empty this
    /// is [`Self::submit_checked_timed`] (`check` handed `None`); the finish stamp then spans
    /// the last part's finish and the waits for the helpers.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_parts_timed(
        &mut self,
        gpu: &Gpu,
        mut encoder: wgpu::CommandEncoder,
        before: Vec<finish_aside::Finishing>,
        meter: Option<&mut finish_aside::FinishMeter>,
        texture: &wgpu::Texture,
        tag: u64,
        mut stamps: Option<&mut [Instant; 7]>,
        check: impl FnOnce(Option<memory::GpuFault>) -> Result<()>,
    ) -> Result<bool> {
        let mut own_meter = finish_aside::FinishMeter::default();
        let meter = meter.unwrap_or(&mut own_meter);
        let mut stamp = |i: usize| {
            if let Some(s) = &mut stamps { s[i] = Instant::now(); }
        };
        stamp(0);
        if !self.can_submit() {
            return Ok(false);
        }
        ensure!(
            texture.width() == self.size.0 && texture.height() == self.size.1,
            "readback texture extent changed"
        );
        ensure!(
            readback_bytes_per_pixel(texture.format()).is_ok_and(|bpp| bpp == self.bytes_per_pixel),
            "readback expects a {}-byte-per-pixel texture, got {:?}",
            self.bytes_per_pixel,
            texture.format()
        );
        let i = (0..self.slots.len())
            .find(|i| !self.flight.contains(i))
            .expect("free readback slot");
        // FRAME-HANDOFF: the frame into a slot when the handoff takes it (its copy submitted
        // after this encoder, in the same submission: `HandedCopy::submit`); read back
        // otherwise, and also when it verifies.
        let handed = self.handoff.as_ref().and_then(|h| h.begin(gpu, texture));
        let read_back = handed.is_none() || self.handoff.as_ref().is_some_and(|h| h.also_read_back());
        let slot = &mut self.slots[i];
        // VRAM: the slot's buffer made at its first frame read back (in the caller's fault
        // scope, which `check` ends: a refused one is dropped below, never mapped).
        let made = read_back && slot.buffer.is_none();
        if made {
            slot.buffer = Some(gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("readback"),
                size: self.slot_bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if read_back {
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: slot.buffer.as_ref().expect("a read-back slot's buffer"),
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(self.stride),
                        rows_per_image: Some(self.size.1),
                    },
                },
                wgpu::Extent3d {
                    width: self.size.0,
                    height: self.size.1,
                    depth_or_array_layers: 1,
                },
            );
        }
        stamp(1);
        let (earlier, commands, fault) = if before.is_empty() {
            let commands = encoder.finish();
            meter.finished_here();
            (Vec::new(), commands, None)
        } else {
            // Raised in order, the helpers' parts' faults come before the last part's.
            let scope = memory::FaultScope::open(&gpu.device);
            let commands = encoder.finish();
            let last = scope.end();
            meter.finished_here();
            let (earlier, fault) = finish_aside::join_all(before, meter);
            (earlier, commands, memory::GpuFault::first_of([fault, last]))
        };
        stamp(2);
        if let Err(e) = check(fault) {
            // Nothing is submitted: a slot begun for this frame is free again at once.
            if let Some((_, ticket)) = handed {
                ticket.unsubmitted();
            }
            if made {
                slot.buffer = None;
            }
            return Err(e);
        }
        stamp(3);
        let submission = match handed {
            Some((copy, ticket)) => {
                // Our GPU's side of the hand-over: the slot is offered once this finishes.
                let done = ticket.clone();
                let callbacks = slot.callbacks.clone();
                match copy.submit_timed(earlier, commands, |i| stamp(4 + i), move || {
                    done.mark_done();
                    callbacks.ring();
                }) {
                    Ok(submission) => {
                        slot.callbacks_due = slot.callbacks_due.wrapping_add(1);
                        slot.handoff = Some(ticket);
                        submission
                    }
                    Err(e) => {
                        // Refused whole: nothing of it reached our GPU.
                        ticket.unsubmitted();
                        return Err(e);
                    }
                }
            }
            None => {
                stamp(4);
                let submission = gpu.queue.submit(earlier.into_iter().chain([commands]));
                stamp(5);
                if let Some(s) = stamps { s[6] = s[5]; }
                submission
            }
        };
        slot.tag = tag;
        slot.read_back = read_back;
        slot.submission = Some(submission);
        if read_back {
            let ready = slot.ready.clone();
            let callbacks = slot.callbacks.clone();
            slot.callbacks_due = slot.callbacks_due.wrapping_add(1);
            slot.buffer
                .as_ref()
                .expect("a read-back slot's buffer")
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    *ready.lock().expect("readback callback mutex") = Some(result);
                    callbacks.ring();
                });
        }
        self.flight.push_back(i);
        Ok(true)
    }

    pub fn poll(&mut self, gpu: &Gpu, mut done: impl FnMut(u64, &[u8])) -> Result<usize> {
        let mut tight = std::mem::take(&mut self.tight);
        let result = self.poll_rows(gpu, |tag, rows| {
            if rows.stride == rows.row_bytes {
                done(tag, rows.data);
            } else {
                rows.copy_into(&mut tight);
                done(tag, &tight);
            }
        });
        self.tight = tight;
        result
    }
    pub fn poll_rows(
        &mut self,
        gpu: &Gpu,
        mut done: impl FnMut(u64, ReadbackRows<'_>),
    ) -> Result<usize> {
        if let Err(error) = gpu.poll_now() {
            self.cancel();
            return Err(error);
        }
        let mut count = 0;
        while let Some(&i) = self.flight.front() {
            let slot = &mut self.slots[i];
            // A frame handed over is ready once our GPU finished its copy (FRAME-HANDOFF).
            if slot.handoff.as_ref().is_some_and(|t| !t.done()) {
                break;
            }
            let row_bytes = self.size.0 as usize * self.bytes_per_pixel as usize;
            let delivered = if slot.read_back {
                let Some(result) = slot.ready.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                    break;
                };
                let buffer = slot.buffer.as_ref().expect("a read-back slot's buffer");
                let delivered = result.context("map readback buffer").and_then(|_| {
                    let view = buffer.slice(..).get_mapped_range()?;
                    done(
                        slot.tag,
                        ReadbackRows {
                            data: &view,
                            stride: self.stride as usize,
                            row_bytes,
                            height: self.size.1 as usize,
                            handoff: slot.handoff.as_ref(),
                        },
                    );
                    Ok(())
                });
                buffer.unmap();
                delivered
            } else {
                let rows = ReadbackRows { data: &[], stride: row_bytes, row_bytes, height: 0, handoff: slot.handoff.as_ref() };
                done(slot.tag, rows);
                Ok(())
            };
            slot.handoff = None;
            slot.submission = None;
            self.flight.pop_front();
            delivered?;
            count += 1;
        }
        Ok(count)
    }
    pub fn drain(&mut self, gpu: &Gpu, mut done: impl FnMut(u64, &[u8])) -> Result<usize> {
        let mut tight = std::mem::take(&mut self.tight);
        let result = self.drain_rows(gpu, |tag, rows| {
            if rows.stride == rows.row_bytes {
                done(tag, rows.data);
            } else {
                rows.copy_into(&mut tight);
                done(tag, &tight);
            }
        });
        self.tight = tight;
        result
    }
    pub fn drain_rows(
        &mut self,
        gpu: &Gpu,
        mut done: impl FnMut(u64, ReadbackRows<'_>),
    ) -> Result<usize> {
        let mut count = 0;
        while let Some(&i) = self.flight.front() {
            let timeout = Duration::from_secs(30);
            let deadline = Instant::now() + timeout;
            let slot = &self.slots[i];
            if let Err(error) = gpu.wait(slot.submission.clone(), timeout) {
                self.cancel();
                return Err(error.into());
            }
            let mut seen = slot.callbacks.count();
            while seen != slot.callbacks_due {
                let next = slot.callbacks.wait_past(seen, deadline);
                if next == seen {
                    self.cancel();
                    anyhow::bail!("timed out waiting for frame callbacks");
                }
                seen = next;
            }
            count += self.poll_rows(gpu, &mut done)?;
            if self.flight.front() == Some(&i) {
                self.cancel();
                anyhow::bail!("frame callbacks finished without handing back the frame");
            }
        }
        Ok(count)
    }
    fn cancel(&mut self) {
        for i in self.flight.drain(..) {
            let slot = &mut self.slots[i];
            if slot.read_back
                && let Some(buffer) = &slot.buffer
            {
                buffer.unmap();
            }
            slot.ready = Arc::new(Mutex::new(None));
            slot.callbacks = Arc::default();
            slot.callbacks_due = 0;
            slot.submission = None;
            // A slot whose copy may still be running is never reused (`SlotRing::dropped`).
            slot.handoff = None;
        }
    }
}

pub struct Headless {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub readback: ReadbackRing,
}

impl Headless {
    pub fn new(gpu: &Gpu, size: (u32, u32), slots: usize) -> Result<Self> {
        let texture = gpu.texture(
            "headless output",
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            wgpu::TextureDimension::D2,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        );
        let view = texture.create_view(&Default::default());
        let readback = ReadbackRing::new(gpu, size, slots)?;
        Ok(Self {
            texture,
            view,
            readback,
        })
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        // FREE-THREAD: what the frames handed off is freed while the device is whole.
        self.off_frame.close();
        // A save still running from a frame finishes first (this one then finds less new).
        crate::pipeline_cache::join_saves();
        if let Err(error) = crate::pipeline_cache::save(self) {
            eprintln!("cubarium: save pipeline cache: {error:#}");
        }
    }
}

#[cfg(test)]
mod ray_query_tests {
    use super::asks_ray_queries;
    use wgpu::Features as F;

    #[test]
    fn a_device_asks_for_ray_queries_only_where_allowed_and_the_adapter_has_them() {
        let with = F::EXPERIMENTAL_RAY_QUERY | F::TIMESTAMP_QUERY;
        assert!(asks_ray_queries(true, with));
        assert!(!asks_ray_queries(false, with), "not allowed: the march");
        assert!(!asks_ray_queries(true, F::TIMESTAMP_QUERY), "an adapter without them: the march");
        assert!(!asks_ray_queries(false, F::empty()));
    }
}

#[cfg(test)]
#[path = "wgpu_backend/present_drain_independent.rs"]
mod present_drain_independent;

/// RENDER-PAR: a device opens without wgpu's shader debug info unless `WGPU_DEBUG` asks.
/// VEG-3070: and without wgpu's indirect-argument check unless `WGPU_VALIDATION_INDIRECT_CALL` asks.
#[cfg(test)]
mod instance_flags_tests {
    use super::instance_flags;
    use wgpu::InstanceFlags as F;

    #[test]
    fn debug_is_dropped_unless_wgpu_debug_names_it_and_the_rest_is_kept() {
        let debugging = F::DEBUG | F::VALIDATION | F::VALIDATION_INDIRECT_CALL;
        // The indirect check is named here, so only `DEBUG` is in question.
        assert_eq!(instance_flags(debugging, None, Some("1")), F::VALIDATION | F::VALIDATION_INDIRECT_CALL);
        // WGPU_DEBUG set: wgpu's own `with_env` already applied it; the flags stand as given.
        assert_eq!(instance_flags(debugging, Some("1"), Some("1")), debugging);
        assert_eq!(instance_flags(F::VALIDATION, Some("0"), Some("1")), F::VALIDATION);
    }

    #[test]
    fn the_indirect_check_is_dropped_unless_its_variable_names_it() {
        let release = F::VALIDATION_INDIRECT_CALL;
        // Not named: a device opens without it, whatever else is set.
        assert_eq!(instance_flags(release, None, None), F::empty());
        assert_eq!(instance_flags(F::VALIDATION | release, Some("1"), None), F::VALIDATION);
        // Named: wgpu's own `with_env` already applied the value, on or off; the flags stand.
        assert_eq!(instance_flags(release, None, Some("1")), release);
        assert_eq!(instance_flags(F::empty(), None, Some("0")), F::empty());
        // It never adds the check.
        assert_eq!(instance_flags(F::VALIDATION, None, None), F::VALIDATION);
    }
}
