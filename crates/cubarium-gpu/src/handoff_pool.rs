//! **FRAME-HANDOFF's pool**: the generations of shared images between the renderer's GPU
//! device and Godot's, and the calls each side makes (safe code over [`crate::handoff_vk`];
//! the slot rules are [`crate::handoff`]'s).
//!
//! A generation is one size of [`SLOTS`] images. It goes:
//! 1. **Exported** (presenter thread, [`FrameHandoff::begin`] on a frame that fits no
//!    generation): images made on our device, their memory exported. Frames go the CPU way.
//! 2. **Imported** (Godot's main thread, [`HandoffPool::service`]): the same memory bound
//!    to images on Godot's device; the app wraps each (`texture_create_from_extension`),
//!    clears it and copies from it once (so Godot's tracker holds it in
//!    `TRANSFER_SRC_OPTIMAL`, where our copies leave it), then waits for that frame to
//!    finish on Godot's GPU.
//! 3. **Armed** ([`HandoffPool::armed`]): frames that fit go through the slots; an older
//!    generation retires. Each frame the app takes from a slot is acquired on Godot's queue
//!    first ([`HandoffPool::acquire`]).
//! 4. **Retired**: no new frames. Our side's images go once none is being written; Godot's
//!    once the app has freed its textures and a later frame has finished
//!    ([`HandoffPool::forget`]).
//!
//! **The self-check**: the first [`HandoffPool::new`]'s `check_frames` frames through the
//! slots are read back as well; the app shows the read-back bytes, copies the slot into a
//! texture of its own and compares the two ([`HandoffPool::checked`]). Only when all were the
//! same does it show the slots; one that differs turns the handoff off.
//!
//! Any failure (no extension, different GPUs, an export, import or acquire refused, a device
//! lost or changed, a self-check frame that differs) turns the handoff off for good: every
//! frame goes the CPU way, nothing is freed early.

use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};

use crate::Gpu;
use crate::handoff::{FrameHandoff, SelfCheck, SlotRing, SlotTicket};
use crate::handoff_vk::{Exported, GodotDevice, Imported, OurDevice, Probe, same_gpu};

/// Shared images per generation: two frames in flight on our GPU, the one offered, and the
/// ones Godot still copies (its frames in flight).
pub const SLOTS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Exported,
    Imported,
    Armed,
    Retired,
}

struct Generation {
    id: u64,
    size: (u32, u32),
    phase: Phase,
    ring: Arc<Mutex<SlotRing>>,
    ours: Vec<Exported>,
    theirs: Vec<Imported>,
    /// The app was told to free its textures of it.
    told: bool,
}

/// What the handoff has done, cumulatively.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandoffStats {
    /// Frames copied into a slot, and frames sent the CPU way while the handoff was on.
    pub gpu_frames: u64,
    pub cpu_frames: u64,
    /// Frames sent the CPU way because every slot of the size was taken.
    pub full: u64,
    pub generations: u64,
    /// Self-check frames the app found the same as their read-back.
    pub checked: u64,
}

/// What the app is to do now ([`HandoffPool::service`]).
#[derive(Debug, Default)]
pub struct Service {
    /// A generation to wrap and arm: its id, size and Godot-side `VkImage`s, one per slot.
    pub import: Option<(u64, (u32, u32), Vec<u64>)>,
    /// Generations whose textures the app frees now (then [`HandoffPool::forget`]s them once
    /// a later frame has finished on its GPU).
    pub retire: Vec<u64>,
    /// Why the handoff turned off (said once).
    pub failed: Option<String>,
}

struct Inner {
    check: SelfCheck,
    ours: Option<OurDevice>,
    failed: Option<String>,
    failed_told: bool,
    generations: Vec<Generation>,
    next_id: u64,
    stats: HandoffStats,
}

impl Inner {
    fn new(check_frames: u64) -> Inner {
        Inner {
            check: SelfCheck::new(check_frames),
            ours: None,
            failed: None,
            failed_told: false,
            generations: Vec::new(),
            next_id: 0,
            stats: HandoffStats::default(),
        }
    }

    fn checking(&self) -> bool {
        self.failed.is_none() && self.check.checking()
    }
}

/// The handoff between one renderer and the app's view.
pub struct HandoffPool {
    godot: GodotDevice,
    slots: usize,
    verify: bool,
    inner: Mutex<Inner>,
}

fn fail(inner: &mut Inner, why: String) {
    if inner.failed.is_none() {
        eprintln!("cubarium frame handoff: off, frames go the CPU way: {why}");
        inner.failed = Some(why);
    }
}

impl HandoffPool {
    /// A pool over Godot's device; refused when that device cannot import the images or
    /// acquire them on its queue. `verify`: every frame is read back as well, for the app to
    /// compare; `check_frames`: the self-check's frames (0: none).
    pub fn new(godot: GodotDevice, slots: usize, verify: bool, check_frames: u64) -> Result<Arc<HandoffPool>> {
        if let Some(why) = godot.refusal() {
            bail!(why);
        }
        Ok(Arc::new(HandoffPool { godot, slots: slots.max(2), verify, inner: Mutex::new(Inner::new(check_frames)) }))
    }

    pub fn godot_probe(&self) -> &Probe {
        &self.godot.probe
    }

    /// Our device's probe, once a frame has opened it.
    pub fn our_probe(&self) -> Option<Probe> {
        self.inner.lock().ok()?.ours.as_ref().map(|d| d.probe.clone())
    }

    pub fn stats(&self) -> HandoffStats {
        self.inner.lock().map(|i| i.stats).unwrap_or_default()
    }

    /// "off: why", "starting", "arming", "checking" (armed, the self-check not passed yet),
    /// or "on".
    pub fn state(&self) -> String {
        let Ok(inner) = self.inner.lock() else { return "off: poisoned".into() };
        if let Some(f) = &inner.failed {
            return format!("off: {f}");
        }
        match inner.generations.iter().rev().find(|g| g.phase != Phase::Retired).map(|g| g.phase) {
            None => "starting".into(),
            Some(Phase::Armed) if inner.checking() => "checking".into(),
            Some(Phase::Armed) => "on".into(),
            Some(_) => "arming".into(),
        }
    }

    /// The self-check has not passed yet: a frame from a slot is a check frame (shown from
    /// its read-back bytes, compared with the slot).
    pub fn checking(&self) -> bool {
        self.inner.lock().is_ok_and(|i| i.checking())
    }

    /// The app compared a self-check frame's slot with its read-back: the same, or not (the
    /// handoff turns off).
    pub fn checked(&self, same: bool) {
        let Ok(mut inner) = self.inner.lock() else { return };
        if !inner.checking() {
            return;
        }
        inner.check.record(same);
        inner.stats.checked = inner.check.same();
        if inner.check.failed() {
            fail(&mut inner, "the self-check found a frame through the shared images that differs from its read-back".into());
        }
    }

    /// Turn the handoff off for good (`why` is logged once).
    pub fn disable(&self, why: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            fail(&mut inner, why.to_string());
        }
    }

    /// The app is about to copy `slot` of generation `id`, shown for `serial`: acquire it on
    /// Godot's queue first. False (and the handoff off) when that cannot be done: the app
    /// then must not read the slot. Call it on Godot's render thread only.
    pub fn acquire(&self, id: u64, slot: usize, serial: u64) -> bool {
        let Ok(mut guard) = self.inner.lock() else { return false };
        let inner = &mut *guard;
        let Some(g) = inner.generations.iter().find(|g| g.id == id) else { return false };
        let shown = g.ring.lock().is_ok_and(|r| r.state(slot) == Some(crate::handoff::SlotState::Shown { serial }));
        let result = match g.theirs.get(slot) {
            Some(image) if shown => self.godot.acquire(image),
            _ => Err(anyhow::anyhow!("slot {slot} of generation {id} is not shown for frame {serial}")),
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                fail(inner, format!("{e:#}"));
                false
            }
        }
    }

    /// The app's turn, each frame on Godot's main thread: import a generation the renderer
    /// exported, retire old ones, free what is quiet.
    pub fn service(&self) -> Service {
        let mut out = Service::default();
        let Ok(mut guard) = self.inner.lock() else { return out };
        let inner = &mut *guard;
        if let Some(f) = &inner.failed
            && !inner.failed_told
        {
            out.failed = Some(f.clone());
            inner.failed_told = true;
        }
        let mut failure = None;
        if inner.failed.is_none()
            && let Some(g) = inner.generations.iter_mut().find(|g| g.phase == Phase::Exported)
        {
            let mut theirs = Vec::with_capacity(g.ours.len());
            for e in g.ours.iter_mut() {
                match self.godot.import(e) {
                    Ok(i) => theirs.push(i),
                    Err(err) => {
                        failure = Some(format!("{err:#}"));
                        break;
                    }
                }
            }
            if failure.is_some() {
                // Godot never saw these: they go at once.
                for i in theirs {
                    self.godot.destroy(i);
                }
                g.phase = Phase::Retired;
                g.told = true;
            } else {
                out.import = Some((g.id, g.size, theirs.iter().map(Imported::handle).collect()));
                g.theirs = theirs;
                g.phase = Phase::Imported;
            }
        }
        if let Some(f) = failure {
            fail(inner, f);
        }
        for g in inner.generations.iter_mut().filter(|g| g.phase == Phase::Retired) {
            let ring = g.ring.lock().map(|r| (r.quiet_ours(), r.quiet_app())).unwrap_or((false, false));
            if ring.0
                && let Some(ours) = &inner.ours
            {
                for e in g.ours.drain(..) {
                    ours.destroy(e);
                }
            }
            if ring.1 && !g.told && !g.theirs.is_empty() {
                g.told = true;
                out.retire.push(g.id);
            }
        }
        inner.generations.retain(|g| g.phase != Phase::Retired || !g.ours.is_empty() || !g.theirs.is_empty());
        out
    }

    /// The app wrapped generation `id` and its arming frame finished on Godot's GPU (`ok`),
    /// or it could not wrap it.
    pub fn armed(&self, id: u64, ok: bool) {
        let Ok(mut guard) = self.inner.lock() else { return };
        let inner = &mut *guard;
        if !ok {
            fail(inner, format!("Godot could not wrap the shared images of generation {id}"));
            return;
        }
        let Some(i) = inner.generations.iter().position(|g| g.id == id && g.phase == Phase::Imported) else { return };
        inner.generations[i].phase = Phase::Armed;
        for (j, g) in inner.generations.iter_mut().enumerate() {
            if j != i && g.phase == Phase::Armed {
                g.phase = Phase::Retired;
            }
        }
    }

    /// Godot's GPU finished the frame that copied `slot` of generation `id` for `serial`.
    pub fn release(&self, id: u64, slot: usize, serial: u64) -> bool {
        let ring = self.inner.lock().ok().and_then(|i| i.generations.iter().find(|g| g.id == id).map(|g| g.ring.clone()));
        ring.is_some_and(|r| r.lock().is_ok_and(|mut r| r.release(slot, serial)))
    }

    /// The app freed generation `id`'s textures and a frame recorded after that finished on
    /// its GPU: Godot's side of its images goes.
    pub fn forget(&self, id: u64) {
        let Ok(mut inner) = self.inner.lock() else { return };
        if let Some(g) = inner.generations.iter_mut().find(|g| g.id == id && g.phase == Phase::Retired && g.told) {
            for i in g.theirs.drain(..) {
                self.godot.destroy(i);
            }
        }
        inner.generations.retain(|g| g.phase != Phase::Retired || !g.ours.is_empty() || !g.theirs.is_empty());
    }

    /// A new generation of `size` on our device (presenter thread).
    fn export(&self, inner: &mut Inner, size: (u32, u32)) {
        let Some(ours) = &inner.ours else { return };
        let mut made = Vec::with_capacity(self.slots);
        for _ in 0..self.slots {
            match ours.export(size) {
                Ok(e) => made.push(e),
                Err(err) => {
                    for e in made {
                        ours.destroy(e);
                    }
                    fail(inner, format!("{err:#}"));
                    return;
                }
            }
        }
        inner.next_id += 1;
        inner.stats.generations += 1;
        let id = inner.next_id;
        inner.generations.push(Generation {
            id,
            size,
            phase: Phase::Exported,
            ring: Arc::new(Mutex::new(SlotRing::new(self.slots))),
            ours: made,
            theirs: Vec::new(),
            told: false,
        });
    }
}

impl FrameHandoff for HandoffPool {
    fn has_room(&self, size: (u32, u32)) -> bool {
        let Ok(inner) = self.inner.lock() else { return true };
        if inner.failed.is_some() {
            return true;
        }
        match inner.generations.iter().rev().find(|g| g.phase != Phase::Retired) {
            // Wait a pass only for a slot that will come back; with none (all lost), frames go
            // the CPU way instead of stalling.
            Some(g) if g.phase == Phase::Armed && g.size.0 >= size.0 && g.size.1 >= size.1 => {
                g.ring.lock().is_ok_and(|r| r.has_free() || !r.any_coming_back())
            }
            _ => true,
        }
    }

    fn begin(&self, gpu: &Gpu, frame: &wgpu::Texture) -> Option<(wgpu::CommandEncoder, Arc<SlotTicket>)> {
        let size = (frame.width(), frame.height());
        let mut guard = self.inner.lock().ok()?;
        let inner = &mut *guard;
        if inner.failed.is_some() {
            return None;
        }
        if let Err(e) = gpu.check_alive() {
            fail(inner, format!("the renderer's device: {e:#}"));
            return None;
        }
        if inner.ours.as_ref().is_some_and(|d| d.gpu_id != gpu.id()) {
            fail(inner, "the renderer's device changed".into());
            return None;
        }
        if inner.ours.is_none() {
            match OurDevice::new(gpu) {
                Ok(d) if same_gpu(&d.probe, &self.godot.probe) => inner.ours = Some(d),
                Ok(d) => {
                    fail(inner, format!("the renderer ({}) and Godot ({}) are on different GPUs or drivers", d.probe.name, self.godot.probe.name));
                    return None;
                }
                Err(e) => {
                    fail(inner, format!("{e:#}"));
                    return None;
                }
            }
        }
        let current = inner.generations.iter().rposition(|g| g.phase != Phase::Retired);
        let fits = current.is_some_and(|i| {
            let g = &inner.generations[i];
            g.size.0 >= size.0 && g.size.1 >= size.1
        });
        let Some(i) = current.filter(|_| fits) else {
            // None yet, or this frame outgrew it: a generation big enough for both.
            let old = current.map_or((0, 0), |i| inner.generations[i].size);
            self.export(inner, (size.0.max(old.0), size.1.max(old.1)));
            inner.stats.cpu_frames += 1;
            return None;
        };
        if inner.generations[i].phase != Phase::Armed {
            inner.stats.cpu_frames += 1;
            return None;
        }
        let g = &inner.generations[i];
        let begun = g.ring.lock().ok()?.begin();
        let Some((slot, serial)) = begun else {
            inner.stats.full += 1;
            inner.stats.cpu_frames += 1;
            return None;
        };
        let ticket = Arc::new(SlotTicket::new(g.ring.clone(), g.id, slot, serial, size));
        let recorded = inner.ours.as_ref()?.record_copy(gpu, frame, &g.ours[slot], size);
        match recorded {
            Ok(encoder) => {
                inner.stats.gpu_frames += 1;
                Some((encoder, ticket))
            }
            Err(e) => {
                // Nothing was submitted: the slot is free again.
                ticket.unsubmitted();
                fail(inner, format!("{e:#}"));
                None
            }
        }
    }

    fn also_read_back(&self) -> bool {
        self.verify || self.checking()
    }
}

impl Drop for HandoffPool {
    fn drop(&mut self) {
        // Our side of every quiet generation goes; Godot's side is never destroyed here (the
        // app may still hold textures of it): it lives until the process ends.
        let Ok(inner) = self.inner.get_mut() else { return };
        let Some(ours) = inner.ours.take() else { return };
        for g in inner.generations.iter_mut() {
            if g.ring.lock().is_ok_and(|r| r.quiet_ours()) {
                for e in g.ours.drain(..) {
                    ours.destroy(e);
                }
            }
            std::mem::forget(std::mem::take(&mut g.theirs));
        }
    }
}
