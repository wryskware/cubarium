//! **FRAME-HANDOFF's Vulkan side: the one module with `unsafe`** for it (the `frame-handoff`
//! feature; Wrysk approved this surface 2026-10-24: "the unsafe handoff thing that bypasses
//! cpu? we should definitely be doing that"). Everything else of the handoff is safe: the slot
//! bookkeeping ([`crate::handoff`]), the pool ([`crate::handoff_pool`]), the ring that submits
//! the copies ([`crate::wgpu_backend::ReadbackRing`]) and the Godot glue.
//!
//! What it does, on one physical GPU with two Vulkan devices (ours, wgpu's; the app's,
//! Godot's):
//! - [`OurDevice::export`]: an image on our device whose memory can be exported (opaque fd).
//! - [`GodotDevice::import`]: the same memory bound to an image on Godot's device, which
//!   Godot wraps with `RenderingDevice.texture_create_from_extension`.
//! - [`OurDevice::record_copy`]: our frame copied into the shared image, then released to
//!   `VK_QUEUE_FAMILY_EXTERNAL` in `TRANSFER_SRC_OPTIMAL` (the layout Godot's tracker holds
//!   it in after its first copy from it: the pool's arming copy).
//! - [`GodotDevice::acquire`]: the matching acquire from `VK_QUEUE_FAMILY_EXTERNAL`, in a
//!   command buffer of our own submitted on Godot's main queue before Godot records its copy
//!   of the slot, so the shared image's contents are defined on Godot's side by the spec.
//! - checks: the extension on both devices, the image format exportable and importable with
//!   opaque fds, both devices on one GPU and driver (device and driver UUIDs), and that
//!   nothing but Godot's render thread submits to its main queue (below).
//!
//! **Why submitting on Godot's queue does not race Godot** (Godot 4.7.2, which exposes no
//! way to record into its own command buffers from an extension: `driver_callback_add`,
//! `servers/rendering/rendering_device.cpp:1183`, is C++ only, never bound to ClassDB):
//! `vkQueueSubmit` needs the queue externally synchronised. Godot makes one `VkQueue` per
//! family (`drivers/vulkan/rendering_device_driver_vulkan.cpp:1310`,
//! `max_queue_count_per_family = 1`) and guards each with a mutex we cannot reach (`:3262`).
//! The main queue (`DRIVER_RESOURCE_COMMAND_QUEUE`, `rendering_device.cpp:8724`) is submitted
//! to by the frame (`:8175`) and present (`:8207`), both on the render thread; the transfer
//! workers, on any thread, submit to the transfer queue (`:7279`), which is a different
//! `VkQueue` exactly when Godot picked a different family for it (`:8416`, its pick
//! [`godot_transfer_family`] repeats). So: acquires are submitted only from the render
//! thread (the caller checks, every time), only when that family differs (checked here), and
//! the pool turns the handoff off otherwise: frames then come the CPU way.
#![allow(unsafe_code)]

use std::ffi::CStr;
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};

use anyhow::{Context, Result, bail, ensure};
use ash::vk::{self, Handle};
use wgpu::hal::api::Vulkan;

use crate::wgpu_backend::Gpu;

/// The shared images' format: what Godot's `ImageTexture` of `FORMAT_RGBA8` uses, and what a
/// copy from the renderer's `Rgba8Unorm`/`Rgba8UnormSrgb` frame keeps bit for bit.
pub const FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;
const HANDLE: vk::ExternalMemoryHandleTypeFlags = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;

fn usage() -> vk::ImageUsageFlags {
    // Our copy writes it, Godot's copies read it (and clear it once, arming); SAMPLED is
    // there so Godot's image view of it is valid.
    vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED
}

fn image_info<'a>(size: (u32, u32), external: &'a mut vk::ExternalMemoryImageCreateInfo<'a>) -> vk::ImageCreateInfo<'a> {
    vk::ImageCreateInfo::default()
        .image_type(vk::ImageType::TYPE_2D)
        .format(FORMAT)
        .extent(vk::Extent3D { width: size.0, height: size.1, depth: 1 })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(usage())
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
        .push_next(external)
}

fn color() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(1)
}

/// What says two devices share a GPU and a driver: opaque fds only cross between such.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceIds {
    pub device_uuid: [u8; 16],
    pub driver_uuid: [u8; 16],
}

/// What a device was found to have (the handoff's report).
#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub name: String,
    /// The physical device's Vulkan version, "major.minor.patch".
    pub api: String,
    /// `VK_KHR_external_memory_fd`: listed by the driver, enabled on the device (its command
    /// resolves through `vkGetDeviceProcAddr`).
    pub memory_fd_listed: bool,
    pub memory_fd_enabled: bool,
    /// `VK_KHR_external_semaphore_fd`, the same two (what GPU-side waits would need).
    pub semaphore_fd_listed: bool,
    pub semaphore_fd_enabled: bool,
    /// Timeline semaphores (Vulkan 1.2's `vkGetSemaphoreCounterValue` resolves).
    pub timeline_enabled: bool,
    /// The shared image's format with opaque fds: exportable here, importable here.
    pub exportable: bool,
    pub importable: bool,
    pub ids: Option<DeviceIds>,
    /// Godot's device only: its main queue's family, and the family its transfer workers'
    /// queue is in ([`godot_transfer_family`]).
    pub queue_family: Option<u32>,
    pub transfer_family: Option<u32>,
}

/// One shared image on our device: its memory and the fd that exports it (until imported).
#[derive(Debug)]
pub struct Exported {
    image: vk::Image,
    memory: vk::DeviceMemory,
    fd: Option<OwnedFd>,
    allocation: u64,
    memory_type: u32,
    pub size: (u32, u32),
}

/// The same memory bound to an image on Godot's device.
#[derive(Debug)]
pub struct Imported {
    image: vk::Image,
    memory: vk::DeviceMemory,
}

impl Imported {
    /// The `VkImage` for `RenderingDevice.texture_create_from_extension`.
    pub fn handle(&self) -> u64 {
        self.image.as_raw()
    }
}

// --- probing ---------------------------------------------------------------------------

fn probe(instance: &ash::Instance, physical: vk::PhysicalDevice, device: Option<vk::Device>) -> Probe {
    let mut out = Probe::default();
    // SAFETY: `instance` is a live instance and `physical` one of its physical devices
    // (ours from wgpu-hal's own handles; Godot's as `GodotDevice::from_godot` requires);
    // the out-structures are default-initialised with correct sType and pNext chains of
    // structures that live through the calls.
    unsafe {
        let mut id = vk::PhysicalDeviceIDProperties::default();
        let mut props = vk::PhysicalDeviceProperties2::default().push_next(&mut id);
        instance.get_physical_device_properties2(physical, &mut props);
        let p = props.properties;
        out.name = p.device_name_as_c_str().map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
        out.api = format!("{}.{}.{}", vk::api_version_major(p.api_version), vk::api_version_minor(p.api_version), vk::api_version_patch(p.api_version));
        out.ids = Some(DeviceIds { device_uuid: id.device_uuid, driver_uuid: id.driver_uuid });
        if let Ok(exts) = instance.enumerate_device_extension_properties(physical) {
            let has = |name: &CStr| exts.iter().any(|e| e.extension_name_as_c_str() == Ok(name));
            out.memory_fd_listed = has(ash::khr::external_memory_fd::NAME);
            out.semaphore_fd_listed = has(ash::khr::external_semaphore_fd::NAME);
        }
        let features = external_features(instance, physical);
        out.exportable = features.contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE);
        out.importable = features.contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE);
        if let Some(d) = device {
            let resolves = |name: &CStr| instance.get_device_proc_addr(d, name.as_ptr()).is_some();
            out.memory_fd_enabled = resolves(c"vkGetMemoryFdKHR");
            out.semaphore_fd_enabled = resolves(c"vkGetSemaphoreFdKHR");
            out.timeline_enabled = resolves(c"vkGetSemaphoreCounterValue");
        }
    }
    out
}

/// What the shared image's format can do with opaque fds on `physical` (empty if nothing).
///
/// # Safety
/// `physical` is a physical device of the live `instance`.
unsafe fn external_features(instance: &ash::Instance, physical: vk::PhysicalDevice) -> vk::ExternalMemoryFeatureFlags {
    let mut external_info = vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(HANDLE);
    let info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(FORMAT)
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(usage())
        .push_next(&mut external_info);
    let mut external = vk::ExternalImageFormatProperties::default();
    let ok = {
        let mut props = vk::ImageFormatProperties2::default().push_next(&mut external);
        // SAFETY: the caller's handles; both chains are valid for the call.
        unsafe { instance.get_physical_device_image_format_properties2(physical, &info, &mut props) }.is_ok()
    };
    if ok { external.external_memory_properties.external_memory_features } else { vk::ExternalMemoryFeatureFlags::empty() }
}

/// The first device-local memory type among `bits` on `physical`.
fn device_local(instance: &ash::Instance, physical: vk::PhysicalDevice, bits: u32) -> Option<u32> {
    // SAFETY: `physical` belongs to the live `instance` (both from wgpu-hal's device).
    let props = unsafe { instance.get_physical_device_memory_properties(physical) };
    props.memory_types_as_slice().iter().enumerate().find_map(|(i, t)| {
        (bits & (1 << i) != 0 && t.property_flags.contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)).then_some(i as u32)
    })
}

// --- our device (wgpu's) -------------------------------------------------------------------

/// Our renderer's device, seen through wgpu-hal for the handoff's few raw calls.
pub struct OurDevice {
    /// Keeps the device (and its instance) alive while the raw clones below are used.
    _device: wgpu::Device,
    instance: ash::Instance,
    device: ash::Device,
    physical: vk::PhysicalDevice,
    family: u32,
    memory_fd: ash::khr::external_memory_fd::Device,
    /// The renderer's device this was made for ([`Gpu::id`]).
    pub gpu_id: u64,
    pub probe: Probe,
}

impl OurDevice {
    /// Our device as the handoff needs it: on Vulkan, with `VK_KHR_external_memory_fd`
    /// enabled (wgpu-hal enables it wherever the driver lists it) and the shared format
    /// exportable.
    pub fn new(gpu: &Gpu) -> Result<OurDevice> {
        ensure!(gpu.adapter.get_info().backend == wgpu::Backend::Vulkan, "the renderer is not on Vulkan");
        // SAFETY: `as_hal` on our live device; the guard is dropped at the end of the block
        // and nothing taken from it is destroyed by us: the ash tables are clones that stay
        // valid while `_device` (a clone of the wgpu device) keeps the device alive.
        let (instance, device, physical, family) = unsafe {
            let hal = gpu.device.as_hal::<Vulkan>().context("the renderer's device is not Vulkan")?;
            (hal.shared_instance().raw_instance().clone(), hal.raw_device().clone(), hal.raw_physical_device(), hal.queue_family_index())
        };
        let probe = probe(&instance, physical, Some(device.handle()));
        ensure!(probe.memory_fd_enabled, "our device has no VK_KHR_external_memory_fd ({probe:?})");
        ensure!(probe.exportable, "our device cannot export RGBA8 images through opaque fds");
        let memory_fd = ash::khr::external_memory_fd::Device::new(&instance, &device);
        Ok(OurDevice { _device: gpu.device.clone(), instance, device, physical, family, memory_fd, gpu_id: gpu.id(), probe })
    }

    /// A shared image of `size` on our device, its memory exported.
    pub fn export(&self, size: (u32, u32)) -> Result<Exported> {
        ensure!(size.0 > 0 && size.1 > 0, "an empty shared image");
        let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(HANDLE);
        let info = image_info(size, &mut external);
        // SAFETY: a valid create info (format and usage checked exportable in `new`) on our
        // live device; the image is ours until `destroy`, or destroyed below on failure.
        let image = unsafe { self.device.create_image(&info, None) }.context("create the shared image")?;
        match self.bind_exported(image, size) {
            Ok(e) => Ok(e),
            Err(e) => {
                // SAFETY: the image was just made, never bound to memory that outlives it and
                // never used by any command.
                unsafe { self.device.destroy_image(image, None) };
                Err(e)
            }
        }
    }

    fn bind_exported(&self, image: vk::Image, size: (u32, u32)) -> Result<Exported> {
        let mut dedicated_req = vk::MemoryDedicatedRequirements::default();
        let mut reqs = vk::MemoryRequirements2::default().push_next(&mut dedicated_req);
        // SAFETY: `image` is a live image of this device; the out-chain is valid.
        unsafe { self.device.get_image_memory_requirements2(&vk::ImageMemoryRequirementsInfo2::default().image(image), &mut reqs) };
        let req = reqs.memory_requirements;
        let memory_type = device_local(&self.instance, self.physical, req.memory_type_bits).context("no device-local memory for the shared image")?;
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(HANDLE);
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(req.size)
            .memory_type_index(memory_type)
            .push_next(&mut export)
            .push_next(&mut dedicated);
        // SAFETY: a dedicated, exportable allocation for `image` (both of this device), then
        // bound at offset 0 (the size and type its requirements asked); on any failure the
        // memory is freed before return, unused. The fd vkGetMemoryFdKHR returns is a new
        // one that we own (the spec transfers it to the application), so it is wrapped once.
        unsafe {
            let memory = self.device.allocate_memory(&alloc, None).context("allocate the shared memory")?;
            if let Err(e) = self.device.bind_image_memory(image, memory, 0) {
                self.device.free_memory(memory, None);
                bail!("bind the shared memory: {e}");
            }
            let info = vk::MemoryGetFdInfoKHR::default().memory(memory).handle_type(HANDLE);
            match self.memory_fd.get_memory_fd(&info) {
                Ok(fd) if fd >= 0 => Ok(Exported {
                    image,
                    memory,
                    fd: Some(OwnedFd::from_raw_fd(fd)),
                    allocation: req.size,
                    memory_type,
                    size,
                }),
                result => {
                    self.device.free_memory(memory, None);
                    bail!("export the shared memory: {result:?}")
                }
            }
        }
    }

    /// Destroy a shared image of ours. The caller guarantees no submission of ours that
    /// uses it is unfinished ([`crate::handoff::SlotRing::quiet_ours`]); Godot's import of
    /// the same memory lives on (the memory is freed when its last handle goes).
    pub fn destroy(&self, e: Exported) {
        // SAFETY: as stated: no pending GPU use on this device; image and memory are this
        // device's and are destroyed once (`e` is consumed).
        unsafe {
            self.device.destroy_image(e.image, None);
            self.device.free_memory(e.memory, None);
        }
    }

    /// An encoder holding the copy of `from` (the frame, in `TRANSFER_SRC_OPTIMAL`: the
    /// caller's encoder submitted before this one ends with a wgpu copy from it) into `to`,
    /// then `to`'s release to Godot: `TRANSFER_SRC_OPTIMAL`, queue family external. Submit
    /// it right after that encoder, in the same submission.
    pub fn record_copy(&self, gpu: &Gpu, from: &wgpu::Texture, to: &Exported, size: (u32, u32)) -> Result<wgpu::CommandEncoder> {
        ensure!(
            matches!(from.format(), wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb),
            "the frame is {:?}, not RGBA8",
            from.format()
        );
        ensure!(from.width() == size.0 && from.height() == size.1, "the frame is not {size:?}");
        ensure!(size.0 <= to.size.0 && size.1 <= to.size.1, "the frame does not fit the shared image");
        ensure!(from.usage().contains(wgpu::TextureUsages::COPY_SRC), "the frame cannot be copied from");
        // SAFETY: `as_hal` on a live texture; only its raw handle is taken (not destroyed),
        // and the caller keeps `from` alive until the submission holding this copy finishes
        // (the ring drains before a renderer's textures are replaced).
        let src = unsafe {
            let hal = from.as_hal::<Vulkan>().context("the frame is not a Vulkan texture")?;
            hal.raw_handle()
        };
        let (dst, family, device) = (to.image, self.family, &self.device);
        let record = move |encoder: Option<&mut wgpu::hal::vulkan::CommandEncoder>| -> bool {
            let Some(encoder) = encoder else { return false };
            let range = color();
            let layers = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
            let acquire = vk::ImageMemoryBarrier::default()
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(dst)
                .subresource_range(range);
            let region = vk::ImageCopy::default()
                .src_subresource(layers)
                .dst_subresource(layers)
                .extent(vk::Extent3D { width: size.0, height: size.1, depth: 1 });
            let release = vk::ImageMemoryBarrier::default()
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .src_queue_family_index(family)
                .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
                .image(dst)
                .subresource_range(range);
            // SAFETY: `cb` is the open command buffer wgpu-hal hands this callback (not
            // ended or destroyed here); `src` is the live frame in TRANSFER_SRC_OPTIMAL by
            // queue order (above); `dst` is our live shared image, whole and free of other
            // use on our GPU (its slot is Writing, `crate::handoff`), so it is taken from
            // UNDEFINED (its old contents are not needed) and left as Godot's tracker holds
            // it. Both are this device's; the region lies inside both.
            unsafe {
                let cb = encoder.raw_handle();
                device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &[acquire]);
                device.cmd_copy_image(cb, src, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, dst, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[region]);
                device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::BOTTOM_OF_PIPE, vk::DependencyFlags::empty(), &[], &[], &[release]);
            }
            true
        };
        let mut encoder = gpu.encoder("frame handoff copy");
        // SAFETY: this encoder is used only through this callback (never the wgpu API, which
        // wgpu forbids mixing), which records into it and neither ends nor destroys it.
        let recorded = unsafe { encoder.as_hal_mut::<Vulkan, _, _>(record) };
        ensure!(recorded, "the handoff encoder is not a recording Vulkan encoder");
        Ok(encoder)
    }
}

// --- Godot's device ---------------------------------------------------------------------

/// How long an acquire waits for the one submitted [`ACQUIRES`] takes ago to have finished on
/// Godot's GPU (it always has: Godot keeps at most three frames in flight) before the handoff
/// gives up.
const ACQUIRE_WAIT_NS: u64 = 100_000_000;
/// Acquire command buffers in turn.
const ACQUIRES: usize = 8;

/// The family Godot 4.7 gives its transfer workers' queue: of the families with graphics,
/// compute or transfer (the ones it makes a queue in), the one with the least flags that has
/// transfer (`RenderingDeviceDriverVulkan::command_queue_family_get`, the first such on a tie).
/// `flags` are the physical device's families in order.
pub fn godot_transfer_family(flags: &[vk::QueueFlags]) -> Option<u32> {
    let used = vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE | vk::QueueFlags::TRANSFER;
    let mut picked: Option<(u32, u32)> = None;
    for (i, f) in flags.iter().enumerate() {
        if !f.intersects(used) || !f.contains(vk::QueueFlags::TRANSFER) {
            continue;
        }
        if picked.is_none_or(|(_, p)| f.as_raw() < p) {
            picked = Some((i as u32, f.as_raw()));
        }
    }
    picked.map(|(i, _)| i)
}

/// Why Godot's device (probed) cannot take the shared images, or None.
pub fn godot_refusal(p: &Probe) -> Option<String> {
    if !p.memory_fd_listed {
        Some(format!("Godot's GPU ({}) lists no VK_KHR_external_memory_fd", p.name))
    } else if !p.memory_fd_enabled {
        Some("Godot's device did not enable VK_KHR_external_memory_fd".into())
    } else if !p.importable {
        Some("Godot's device cannot import RGBA8 images through opaque fds".into())
    } else if p.queue_family.is_none() {
        Some("Godot gave no main queue".into())
    } else if p.transfer_family.is_none_or(|t| Some(t) == p.queue_family) {
        Some("Godot's transfer workers share its main queue, so an acquire on it could race them".into())
    } else {
        None
    }
}

/// The acquire command buffers on Godot's device: a pool of our own and a fence per buffer.
struct Acquires {
    pool: vk::CommandPool,
    entries: Vec<(vk::CommandBuffer, vk::Fence)>,
    next: usize,
}

/// Godot's Vulkan device, from the handles its RenderingDevice gives
/// (`get_driver_resource`), for importing the shared images and acquiring them on its queue.
pub struct GodotDevice {
    /// The loader: the same libvulkan Godot loaded (the process has it open already).
    _entry: ash::Entry,
    _instance: ash::Instance,
    device: ash::Device,
    queue: vk::Queue,
    family: u32,
    acquires: std::sync::Mutex<Option<Acquires>>,
    pub probe: Probe,
}

impl GodotDevice {
    /// Godot's device from `instance`, `physical`, `device`, `queue` and `family`: the raw
    /// `VkInstance`, `VkPhysicalDevice`, `VkDevice`, main `VkQueue` and its family index of
    /// Godot's main RenderingDevice (`DRIVER_RESOURCE_TOPMOST_OBJECT`, `_PHYSICAL_DEVICE`,
    /// `_LOGICAL_DEVICE`, `_COMMAND_QUEUE`, `_QUEUE_FAMILY`). They must be exactly those, and
    /// that RenderingDevice must outlive this value (the app's lives until it exits): the
    /// handles cannot be checked beyond non-null. [`godot_refusal`] of its probe says whether
    /// it can take the shared images.
    pub fn from_godot(instance: u64, physical: u64, device: u64, queue: u64, family: u64) -> Result<GodotDevice> {
        ensure!(instance != 0 && physical != 0 && device != 0, "Godot gave no Vulkan handles");
        // SAFETY: loading the system Vulkan loader, which Godot's Vulkan driver already
        // loaded into this process (volk, libvulkan.so.1): no new initialisation runs.
        let entry = unsafe { ash::Entry::load() }.context("load the Vulkan loader")?;
        // SAFETY: per this function's contract, `instance` is Godot's live VkInstance, made
        // through this same loader, and `device` its live VkDevice: loading their dispatch
        // tables only resolves function pointers.
        let (instance, device) = unsafe {
            let i = ash::Instance::load(entry.static_fn(), vk::Instance::from_raw(instance));
            let d = ash::Device::load(i.fp_v1_0(), vk::Device::from_raw(device));
            (i, d)
        };
        let physical = vk::PhysicalDevice::from_raw(physical);
        let mut probe = probe(&instance, physical, Some(device.handle()));
        // SAFETY: `physical` is a physical device of the live `instance` (this function's
        // contract); the call only fills a returned vector.
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let flags: Vec<vk::QueueFlags> = families.iter().map(|f| f.queue_flags).collect();
        let family = u32::try_from(family).ok().filter(|f| (*f as usize) < families.len());
        probe.queue_family = family.filter(|_| queue != 0);
        probe.transfer_family = godot_transfer_family(&flags);
        Ok(GodotDevice {
            _entry: entry,
            _instance: instance,
            device,
            queue: vk::Queue::from_raw(queue),
            family: family.unwrap_or(0),
            acquires: std::sync::Mutex::new(None),
            probe,
        })
    }

    /// Whether this device can take the shared images: the reason it cannot, or None.
    pub fn refusal(&self) -> Option<String> {
        godot_refusal(&self.probe)
    }

    /// The shared image `e` (made on our device) on Godot's device: the same memory, through
    /// its fd (taken from `e`; an image is imported once).
    pub fn import(&self, e: &mut Exported) -> Result<Imported> {
        let fd = e.fd.take().context("the shared image was imported already")?;
        let mut external = vk::ExternalMemoryImageCreateInfo::default().handle_types(HANDLE);
        let info = image_info(e.size, &mut external);
        // SAFETY: a valid create info (the exporter's, checked importable) on Godot's live
        // device (this type's contract); the image is ours until `destroy`, or destroyed
        // below on failure, and Godot never sees it before this returns.
        let image = unsafe { self.device.create_image(&info, None) }.context("create Godot's shared image")?;
        // SAFETY: `image` is a live image of Godot's device; the out-structure is valid.
        let req = unsafe { self.device.get_image_memory_requirements(image) };
        if req.memory_type_bits & (1 << e.memory_type) == 0 || req.size > e.allocation {
            // SAFETY: the image was just made and never bound or used.
            unsafe { self.device.destroy_image(image, None) };
            bail!("Godot's device cannot hold the shared memory (type {}, {} bytes; it asks {:?})", e.memory_type, e.allocation, req);
        }
        let raw = fd.into_raw_fd();
        let mut import = vk::ImportMemoryFdInfoKHR::default().handle_type(HANDLE).fd(raw);
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let alloc = vk::MemoryAllocateInfo::default()
            .allocation_size(e.allocation)
            .memory_type_index(e.memory_type)
            .push_next(&mut import)
            .push_next(&mut dedicated);
        // SAFETY: an opaque-fd import with the exporter's allocation size and memory type on
        // a device of the same GPU and driver (the pool checks the UUIDs first), dedicated to
        // `image` as the export was. A successful vkAllocateMemory owns `raw`; a failed one
        // does not, so it is closed here (wrapped exactly once). On a failure the image and
        // memory made here are destroyed before return, unused.
        unsafe {
            let memory = match self.device.allocate_memory(&alloc, None) {
                Ok(m) => m,
                Err(err) => {
                    drop(OwnedFd::from_raw_fd(raw));
                    self.device.destroy_image(image, None);
                    bail!("import the shared memory into Godot's device: {err}");
                }
            };
            if let Err(err) = self.device.bind_image_memory(image, memory, 0) {
                self.device.destroy_image(image, None);
                self.device.free_memory(memory, None);
                bail!("bind Godot's shared image: {err}");
            }
            Ok(Imported { image, memory })
        }
    }

    fn make_acquires(&self) -> Result<Acquires> {
        ensure!(self.refusal().is_none(), "no acquires on this device");
        let info = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER | vk::CommandPoolCreateFlags::TRANSIENT)
            .queue_family_index(self.family);
        // SAFETY: a valid create info on Godot's live device, for its main queue's family;
        // the pool is ours (Godot never sees it) and lives until `Drop`.
        let pool = unsafe { self.device.create_command_pool(&info, None) }.context("create the acquire pool")?;
        let alloc = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(ACQUIRES as u32);
        let mut out = Acquires { pool, entries: Vec::with_capacity(ACQUIRES), next: 0 };
        // SAFETY: buffers from our live pool; fences made signalled (nothing pending) on the
        // same device. On a failure everything made here is destroyed before return: nothing
        // was submitted, so nothing is in use.
        unsafe {
            let buffers = match self.device.allocate_command_buffers(&alloc) {
                Ok(b) => b,
                Err(e) => {
                    self.device.destroy_command_pool(pool, None);
                    bail!("allocate the acquire buffers: {e}");
                }
            };
            for cb in buffers {
                match self.device.create_fence(&vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED), None) {
                    Ok(f) => out.entries.push((cb, f)),
                    Err(e) => {
                        for (_, f) in out.entries.drain(..) {
                            self.device.destroy_fence(f, None);
                        }
                        self.device.destroy_command_pool(pool, None);
                        bail!("create an acquire fence: {e}");
                    }
                }
            }
        }
        Ok(out)
    }

    /// Acquire `image` (its slot just shown, released by our device in `TRANSFER_SRC_OPTIMAL`
    /// to `VK_QUEUE_FAMILY_EXTERNAL`) on Godot's main queue, for Godot's copy of it recorded
    /// after this returns. **Call it only on Godot's render thread** (the only thread that
    /// submits to that queue, module docs) and only once our GPU finished the release (the slot
    /// is offered only then, [`crate::handoff`]).
    pub fn acquire(&self, image: &Imported) -> Result<()> {
        let mut guard = self.acquires.lock().map_err(|_| anyhow::anyhow!("the acquire lock is poisoned"))?;
        if guard.is_none() {
            *guard = Some(self.make_acquires()?);
        }
        let Some(ring) = guard.as_mut() else { bail!("no acquire buffers") };
        let (cb, fence) = ring.entries[ring.next];
        ring.next = (ring.next + 1) % ring.entries.len();
        // SAFETY: a fence of Godot's live device, ours (made in `make_acquires`, only used
        // under this lock).
        match unsafe { self.device.wait_for_fences(&[fence], true, ACQUIRE_WAIT_NS) } {
            Ok(()) => {}
            Err(vk::Result::TIMEOUT) => bail!("an acquire {ACQUIRES} frames ago has not finished on Godot's GPU"),
            Err(e) => bail!("wait for an earlier acquire: {e}"),
        }
        let acquire = vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::empty())
            .dst_access_mask(vk::AccessFlags::TRANSFER_READ)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
            .dst_queue_family_index(self.family)
            .image(image.image)
            .subresource_range(color());
        let buffers = [cb];
        let submit = vk::SubmitInfo::default().command_buffers(&buffers);
        // SAFETY: `cb` and `fence` are ours, under this lock, and no longer in use: the fence
        // (signalled by the last submission of `cb`) was waited on above, so `cb` may be
        // reset and re-recorded. `image` is a live image of this device (an `Imported` lives
        // until `destroy`, which the pool calls only after Godot's later frames finished). The
        // barrier is the acquire half of the release `OurDevice::record_copy` recorded: the
        // same layouts, external to this queue's family. `self.queue` is Godot's main queue of
        // `self.family` (this type's contract); host synchronisation of it holds because the
        // caller is on Godot's render thread, the only other submitter (module docs), and
        // `refusal` said no transfer worker shares it.
        unsafe {
            self.device.reset_command_buffer(cb, vk::CommandBufferResetFlags::empty()).context("reset an acquire buffer")?;
            let begin = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
            self.device.begin_command_buffer(cb, &begin).context("begin an acquire buffer")?;
            self.device.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &[acquire]);
            self.device.end_command_buffer(cb).context("end an acquire buffer")?;
            self.device.reset_fences(&[fence]).context("reset an acquire fence")?;
            self.device.queue_submit(self.queue, &[submit], fence).context("submit an acquire on Godot's queue")?;
        }
        Ok(())
    }

    /// Destroy an imported image. The caller guarantees Godot no longer refers to it: its
    /// RenderingDevice texture was freed, and a frame recorded after that one has finished on
    /// Godot's GPU (the pool's forget step), which also finished every acquire of it (they
    /// were submitted before it on the same queue).
    pub fn destroy(&self, i: Imported) {
        // SAFETY: as stated: no Godot texture or pending Godot work refers to it; image and
        // memory are this device's and destroyed once (`i` is consumed).
        unsafe {
            self.device.destroy_image(i.image, None);
            self.device.free_memory(i.memory, None);
        }
    }
}

impl Drop for GodotDevice {
    fn drop(&mut self) {
        let Ok(acquires) = self.acquires.get_mut() else { return };
        let Some(a) = acquires.take() else { return };
        let fences: Vec<vk::Fence> = a.entries.iter().map(|(_, f)| *f).collect();
        // SAFETY: our fences of Godot's live device. Only when every one is signalled (no
        // acquire pending on Godot's GPU) are the fences and the pool (its buffers with it)
        // destroyed; otherwise they are left to the process's end, never freed in use.
        unsafe {
            if self.device.wait_for_fences(&fences, true, ACQUIRE_WAIT_NS).is_ok() {
                for f in fences {
                    self.device.destroy_fence(f, None);
                }
                self.device.destroy_command_pool(a.pool, None);
            }
        }
    }
}

/// Our device's probe, for the report before any import (the same checks as [`OurDevice::new`]).
pub fn probe_ours(gpu: &Gpu) -> Option<Probe> {
    OurDevice::new(gpu).ok().map(|d| d.probe)
}

/// Whether two probed devices are one GPU and driver.
pub fn same_gpu(a: &Probe, b: &Probe) -> bool {
    a.ids.is_some() && a.ids == b.ids
}


#[cfg(test)]
mod tests {
    use super::*;

    fn godot_probe() -> Probe {
        Probe {
            name: "gpu".into(),
            memory_fd_listed: true,
            memory_fd_enabled: true,
            importable: true,
            exportable: true,
            queue_family: Some(0),
            transfer_family: Some(1),
            ids: Some(DeviceIds { device_uuid: [1; 16], driver_uuid: [2; 16] }),
            ..Probe::default()
        }
    }

    #[test]
    fn godots_transfer_family_is_the_one_with_the_fewest_flags_that_can_transfer() {
        let (g, c, t, s) = (vk::QueueFlags::GRAPHICS, vk::QueueFlags::COMPUTE, vk::QueueFlags::TRANSFER, vk::QueueFlags::SPARSE_BINDING);
        let video = vk::QueueFlags::from_raw(0x20);
        // A desktop GPU: graphics, a transfer-only family, async compute, a video family.
        assert_eq!(godot_transfer_family(&[g | c | t | s, t | s, c | t | s, video]), Some(1));
        // Only one family: the transfer workers share the main queue's.
        assert_eq!(godot_transfer_family(&[g | c | t]), Some(0));
        // A family that does not list transfer is never it, even with fewer flags.
        assert_eq!(godot_transfer_family(&[g | c | t, c]), Some(0));
        assert_eq!(godot_transfer_family(&[video, c]), None);
    }

    #[test]
    fn godots_device_is_refused_without_the_extension_import_or_a_queue_of_its_own() {
        assert_eq!(godot_refusal(&godot_probe()), None);
        let refused = |change: fn(&mut Probe)| {
            let mut p = godot_probe();
            change(&mut p);
            godot_refusal(&p).is_some()
        };
        assert!(refused(|p| p.memory_fd_listed = false));
        assert!(refused(|p| p.memory_fd_enabled = false));
        assert!(refused(|p| p.importable = false));
        assert!(refused(|p| p.queue_family = None));
        assert!(refused(|p| p.transfer_family = Some(0)), "transfer workers on the main queue: an acquire could race them");
        assert!(refused(|p| p.transfer_family = None));
    }

    #[test]
    fn only_devices_with_the_same_device_and_driver_ids_share_images() {
        let a = godot_probe();
        assert!(same_gpu(&a, &a.clone()));
        let mut other_driver = a.clone();
        other_driver.ids = Some(DeviceIds { device_uuid: [1; 16], driver_uuid: [3; 16] });
        assert!(!same_gpu(&a, &other_driver));
        let unknown = Probe { ids: None, ..a.clone() };
        assert!(!same_gpu(&unknown, &unknown.clone()), "no ids: never the same");
    }
}
