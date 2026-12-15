//! FREE-CAM-OOM: what the device's memory holds, by label ([`Gpu::memory_report`]);
//! allocation faults caught in error scopes instead of left to cascade ([`Gpu::scoped`]);
//! and a hook that makes chosen allocations fail the way an out-of-memory one does (the
//! resource comes back invalid and an error is raised), for tests of the recovery
//! ([`Gpu::set_fail_hook`]).
#![forbid(unsafe_code)]

use super::Gpu;
use std::sync::Arc;

/// Decides, from a resource's label and its bytes, whether its allocation fails
/// ([`Gpu::set_fail_hook`]). It is handed the device, so a test can read the
/// [`Gpu::memory_report`] at the moment of the allocation.
pub type FailHook = Arc<dyn Fn(&Gpu, &str, u64) -> bool + Send + Sync>;

/// An error a [`Gpu::scoped`] block raised: out of memory first (a texture or buffer the
/// device could not back), otherwise the first validation error (an invalid resource used,
/// or a descriptor refused).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GpuFault {
    OutOfMemory(String),
    Validation(String),
}

impl GpuFault {
    /// FINISH-ASIDE: what one scope over all of `faults` would have caught, given them in the
    /// order they were raised (scopes closed, or helpers' finishes): the first out of memory,
    /// else the first fault.
    pub fn first_of(faults: impl IntoIterator<Item = Option<GpuFault>>) -> Option<GpuFault> {
        let mut first: Option<GpuFault> = None;
        for f in faults.into_iter().flatten() {
            if first.as_ref().is_none_or(|g| !g.out_of_memory() && f.out_of_memory()) {
                first = Some(f);
            }
        }
        first
    }

    pub fn out_of_memory(&self) -> bool {
        matches!(self, GpuFault::OutOfMemory(_))
    }
    pub fn message(&self) -> &str {
        match self {
            GpuFault::OutOfMemory(m) | GpuFault::Validation(m) => m,
        }
    }
    /// VRAM-FIT: the label of the resource whose making raised it, where wgpu's text names
    /// one (`label = '...'`).
    pub fn label(&self) -> Option<&str> {
        let m = self.message();
        let at = m.find("label = '")? + "label = '".len();
        let len = m[at..].find('\'')?;
        Some(&m[at..at + len])
    }
}

/// VRAM-FIT: wgpu's error text with its sources, so an out-of-memory error says where it
/// came from (wgpu prints only "Out of Memory"; its source names the call and the label).
pub fn error_text(e: &wgpu::Error) -> String {
    let mut s = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(cause) = src {
        let c = cause.to_string();
        if !c.is_empty() && !s.contains(&c) {
            s.push_str(": ");
            s.push_str(&c);
        }
        src = cause.source();
    }
    s
}

/// VRAM-FIT: the latest allocations asked through a device's helpers (label, bytes), newest
/// last, a few dozen at most.
#[derive(Default)]
pub struct Asked(std::collections::VecDeque<(String, u64)>);

impl Asked {
    const KEEP: usize = 64;
    fn note(&mut self, label: &str, bytes: u64) {
        if self.0.len() >= Self::KEEP {
            self.0.pop_front();
        }
        self.0.push_back((label.to_string(), bytes));
    }
    fn bytes_of(&self, label: &str) -> Option<u64> {
        self.0.iter().rev().find(|(l, _)| l == label).map(|&(_, b)| b)
    }
}

impl std::fmt::Display for GpuFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GpuFault::OutOfMemory(m) => write!(f, "out of GPU memory: {m}"),
            GpuFault::Validation(m) => write!(f, "GPU validation: {m}"),
        }
    }
}

/// The live allocations of one label: their bytes and how many.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelBytes {
    pub label: String,
    pub bytes: u64,
    pub count: u32,
}

/// The device allocator's report (Vulkan and DX12; `None` elsewhere): bytes allocated, bytes
/// reserved in memory blocks, and the allocations summed by label, largest first. Host-visible
/// read-back buffers are included (they sit in system memory on a discrete card).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemoryReport {
    pub allocated: u64,
    pub reserved: u64,
    pub labels: Vec<LabelBytes>,
}

impl MemoryReport {
    pub fn from_allocations(allocated: u64, reserved: u64, allocations: impl IntoIterator<Item = (String, u64)>) -> Self {
        let mut by: std::collections::BTreeMap<String, (u64, u32)> = Default::default();
        for (label, bytes) in allocations {
            let e = by.entry(label).or_default();
            e.0 += bytes;
            e.1 += 1;
        }
        let mut labels: Vec<LabelBytes> = by.into_iter().map(|(label, (bytes, count))| LabelBytes { label, bytes, count }).collect();
        labels.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.label.cmp(&b.label)));
        Self { allocated, reserved, labels }
    }

    /// Bytes held under `label`.
    pub fn bytes_of(&self, label: &str) -> u64 {
        self.labels.iter().find(|l| l.label == label).map_or(0, |l| l.bytes)
    }

    /// Allocations held under `label`.
    pub fn count_of(&self, label: &str) -> u32 {
        self.labels.iter().find(|l| l.label == label).map_or(0, |l| l.count)
    }

    /// The `top` largest labels, one a line: MiB, count, label.
    pub fn table(&self, top: usize) -> String {
        let mib = |b: u64| b as f64 / (1024.0 * 1024.0);
        let mut s = format!("allocated {:.1} MiB in {:.1} MiB of blocks\n", mib(self.allocated), mib(self.reserved));
        for l in self.labels.iter().take(top) {
            s.push_str(&format!("{:>9.1} MiB {:>4}x  {}\n", mib(l.bytes), l.count, l.label));
        }
        s
    }
}

/// A texture's bytes as allocated, near enough (a texel's bytes x texels x samples x layers;
/// mips and the driver's padding left out).
pub fn texture_bytes(desc: &wgpu::TextureDescriptor<'_>) -> u64 {
    let texel = desc
        .format
        .block_copy_size(None)
        .or_else(|| desc.format.block_copy_size(Some(wgpu::TextureAspect::DepthOnly)))
        .unwrap_or(4);
    u64::from(texel)
        * u64::from(desc.size.width)
        * u64::from(desc.size.height)
        * u64::from(desc.size.depth_or_array_layers)
        * u64::from(desc.sample_count.max(1))
}

/// An out-of-memory and a validation error scope held open ([`Gpu::fault_scope`]) until
/// [`FaultScope::end`], on the thread that opened them (wgpu's scopes are per thread).
#[must_use = "a fault scope is ended to read what it caught"]
pub struct FaultScope {
    oom: wgpu::ErrorScopeGuard,
    validation: wgpu::ErrorScopeGuard,
}

impl FaultScope {
    /// Open both scopes on `device`, for this thread ([`Gpu::fault_scope`]; FINISH-ASIDE's
    /// helpers, which hold no [`Gpu`]).
    pub fn open(device: &wgpu::Device) -> FaultScope {
        let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        FaultScope { oom, validation }
    }

    /// Close both scopes: what they caught, out of memory first.
    pub fn end(self) -> Option<GpuFault> {
        let v = pollster::block_on(self.validation.pop());
        let o = pollster::block_on(self.oom.pop());
        match (o, v) {
            (Some(e), _) => Some(GpuFault::OutOfMemory(error_text(&e))),
            (None, Some(e)) => Some(GpuFault::Validation(error_text(&e))),
            (None, None) => None,
        }
    }
}

impl Gpu {
    /// Open an out-of-memory and a validation scope: what is raised on this thread until
    /// [`FaultScope::end`] comes back from it, rather than going to the device's handler.
    pub fn fault_scope(&self) -> FaultScope {
        FaultScope::open(&self.device)
    }

    /// Run `f` inside a [`Gpu::fault_scope`] and hand back what it raised, rather than
    /// letting the device's handler print it and later work trip over the invalid objects.
    pub fn scoped<T>(&self, f: impl FnOnce() -> T) -> (T, Option<GpuFault>) {
        let scope = self.fault_scope();
        let out = f();
        (out, scope.end())
    }

    /// The device allocator's live allocations by label (`None` where the backend keeps no
    /// report).
    pub fn memory_report(&self) -> Option<MemoryReport> {
        let r = self.device.generate_allocator_report()?;
        let reserved = r.total_reserved_bytes;
        Some(MemoryReport::from_allocations(r.total_allocated_bytes, reserved, r.allocations.into_iter().map(|a| (a.name, a.size))))
    }

    /// VRAM-FIT: the device allocator's live bytes (`None` where the backend keeps no report).
    pub fn allocated_bytes(&self) -> Option<u64> {
        self.device.generate_allocator_report().map(|r| r.total_allocated_bytes)
    }

    /// VRAM-FIT: the card's free memory as its driver reports it (`None`: not reported).
    /// NVIDIA's `nvidia-smi`, matched to this adapter's PCI address, waited for at most half
    /// a second; for a log line, never a frame.
    pub fn card_free_bytes(&self) -> Option<u64> {
        let info = self.adapter.get_info();
        if info.vendor != 0x10de {
            return None;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let out = std::process::Command::new("nvidia-smi")
                .args(["--query-gpu=pci.bus_id,memory.free", "--format=csv,noheader,nounits"])
                .output();
            let _ = tx.send(out);
        });
        let out = rx.recv_timeout(std::time::Duration::from_millis(500)).ok()?.ok()?;
        let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
        let rows: Vec<(String, u64)> = text
            .lines()
            .filter_map(|l| {
                let (bus, mib) = l.split_once(',')?;
                Some((bus.trim().to_string(), mib.trim().parse::<u64>().ok()?))
            })
            .collect();
        // wgpu writes `dddd:bb:dd.f`, nvidia-smi `dddddddd:bb:dd.f`: the bus, device and
        // function name the card.
        let ours = info.device_pci_bus_id.to_ascii_lowercase();
        let tail = |s: &str| s.split_once(':').map(|(_, t)| t.to_string());
        let mib = match tail(&ours) {
            Some(t) => rows.iter().find(|(bus, _)| tail(bus).as_deref() == Some(t.as_str())).map(|r| r.1),
            None if rows.len() == 1 => Some(rows[0].1),
            None => None,
        }?;
        Some(mib << 20)
    }

    /// Make the allocations `hook` picks fail from now on (`None`: none), as an allocation
    /// the device has no memory for would: the texture or buffer comes back invalid and a
    /// validation error is raised. Applies to the textures and buffers made through this
    /// device's helpers ([`Gpu::texture`], [`Gpu::sized_texture`], [`Gpu::buffer`]).
    pub fn set_fail_hook(&self, hook: Option<FailHook>) {
        *self.fail_hook.write().unwrap_or_else(|e| e.into_inner()) = hook;
    }

    pub(crate) fn fails(&self, label: &str, bytes: u64) -> bool {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).note(label, bytes);
        let hook = self.fail_hook.read().unwrap_or_else(|e| e.into_inner()).clone();
        hook.is_some_and(|h| h(self, label, bytes))
    }

    /// VRAM-FIT: the bytes last asked under `label` through this device's helpers (`None`:
    /// not among the latest few dozen).
    pub fn bytes_asked(&self, label: &str) -> Option<u64> {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).bytes_of(label)
    }

    /// VRAM-FIT: **whether the device has room for `bytes` more right now**: that many bytes
    /// of device memory made (in buffers of at most 512 MiB, or the device's buffer limit)
    /// and freed at once, never used, inside a fault scope. Cheap next to a frame: no picture
    /// is released for it, so a free-camera retry that finds no room costs no frame.
    pub fn room_for(&self, bytes: u64) -> bool {
        if bytes == 0 {
            return true;
        }
        let chunk = self.device.limits().max_buffer_size.min(512 << 20).max(4) & !3;
        let scope = self.fault_scope();
        let mut held = Vec::new();
        let mut left = bytes;
        while left > 0 {
            let size = left.min(chunk).max(4).div_ceil(4) * 4;
            held.push(self.buffer(&wgpu::BufferDescriptor {
                label: Some("fit headroom probe"),
                size,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            }));
            left = left.saturating_sub(size);
        }
        let fault = scope.end();
        drop(held);
        fault.is_none()
    }

    /// `desc`'s texture, or, when the fail hook picks it, an invalid one (no usage: wgpu
    /// refuses it and raises a validation error, as it raises out of memory for one it
    /// could not back).
    pub(crate) fn sized_texture(&self, desc: &wgpu::TextureDescriptor<'_>) -> wgpu::Texture {
        if self.fails(desc.label.unwrap_or(""), texture_bytes(desc)) {
            return self.device.create_texture(&wgpu::TextureDescriptor { usage: wgpu::TextureUsages::empty(), ..desc.clone() });
        }
        self.device.create_texture(desc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_sums_each_label_and_lists_the_largest_first() {
        let r = MemoryReport::from_allocations(
            70,
            128,
            [("b".to_string(), 10), ("a".to_string(), 30), ("b".to_string(), 25), ("c".to_string(), 5)],
        );
        let rows: Vec<(&str, u64, u32)> = r.labels.iter().map(|l| (l.label.as_str(), l.bytes, l.count)).collect();
        assert_eq!(rows, vec![("b", 35, 2), ("a", 30, 1), ("c", 5, 1)]);
        assert_eq!((r.bytes_of("b"), r.count_of("b"), r.bytes_of("none")), (35, 2, 0));
        assert!(r.table(2).lines().count() == 3, "a header and two rows");
    }

    #[test]
    fn texture_bytes_count_texels_samples_and_layers() {
        let desc = |format, samples, layers| wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 10, height: 4, depth_or_array_layers: layers },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        assert_eq!(texture_bytes(&desc(wgpu::TextureFormat::Rgba16Float, 4, 1)), 8 * 40 * 4);
        assert_eq!(texture_bytes(&desc(wgpu::TextureFormat::Depth32Float, 1, 1)), 4 * 40);
        assert_eq!(texture_bytes(&desc(wgpu::TextureFormat::R32Uint, 1, 3)), 4 * 40 * 3);
    }
}
