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
//! lost or changed, a self-check frame that differs, anything the app reports through
//! [`HandoffPool::disable`], slots not given back for [`STALL_LIMIT`]) turns the handoff off for
//! good: every frame goes the CPU way, no slot is acquired again, nothing is freed early. Slots
//! the app never gave back stay its (quarantined): never written again, their images freed
//! only by the deferred owner once the pool is gone (below).
//!
//! **A pool dropped with Godot's side of images left** (a view freed while frames were in
//! flight) hands them to a deferred owner ([`crate::handoff::Deferred`]) in a process-wide
//! list, which a later [`HandoffPool::service`] of any pool steps: a mark on Godot's queue on
//! a later app frame, and once it passed the images go. So repeated views do not pile up VRAM.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

use crate::Gpu;
use crate::handoff::{Bell, Deferred, FrameHandoff, HandedCopy, SelfCheck, SlotRing, SlotTicket};
use crate::handoff_vk::{Exported, GodotDevice, Imported, OurDevice, Probe, SharedFormat, same_gpu};

/// Shared images per generation: two frames in flight on our GPU, the one offered, and the
/// ones Godot still copies (its frames in flight).
pub const SLOTS: usize = 5;

/// How long every slot of the size may stay taken before the handoff gives up on the app
/// giving one back (a GPU-done callback that never came) and frames go the CPU way: the
/// renderer never waits on the app longer than this. The app gives a slot back a few of its
/// frames after it took it.
pub const STALL_LIMIT: Duration = Duration::from_secs(2);

/// Godot's side of the images of pools that went, until a later frame confirms Godot is done
/// with them ([`HandoffPool::service`] steps them).
static DEFERRED: Mutex<Vec<Deferred<GodotDevice, Imported>>> = Mutex::new(Vec::new());

/// Step every deferred owner at app frame `frame` (Godot's render thread).
fn step_deferred(frame: u64) {
    let Ok(mut list) = DEFERRED.lock() else { return };
    list.retain_mut(|d| {
        !d.step(frame, |godot, image| {
            if let Err(e) = godot.destroy(image) {
                eprintln!("cubarium frame handoff: a shared image left: {e:#}");
            }
        })
    });
}

/// Godot's images of the pools that went, not freed yet.
pub fn deferred_images() -> usize {
    DEFERRED.lock().map(|l| l.iter().map(Deferred::len).sum()).unwrap_or(0)
}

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
    format: SharedFormat,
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
    /// A generation to wrap and arm: its id, size, pixel format and Godot-side `VkImage`s, one per slot.
    pub import: Option<(u64, (u32, u32), SharedFormat, Vec<u64>)>,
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
    /// Since when every slot of the frame's size has been taken ([`STALL_LIMIT`]).
    stalled_since: Option<Instant>,
    /// The newest app frame [`HandoffPool::service`] ran in: Godot's work on the images was
    /// recorded no later than it.
    last_frame: u64,
    /// PRESENT-PACE: rung when a slot of any generation comes free ([`FrameHandoff::set_bell`]).
    bell: Option<Arc<Bell>>,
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
            stalled_since: None,
            last_frame: 0,
            bell: None,
        }
    }

    fn checking(&self) -> bool {
        self.failed.is_none() && self.check.checking()
    }

    fn checked(&mut self, same: bool) {
        if !self.checking() {
            return;
        }
        self.check.record(same);
        self.stats.checked = self.check.same();
        if self.check.failed() {
            fail(self, "the self-check found a frame through the shared images that differs from its read-back".into());
        }
    }

    /// [`FrameHandoff::has_room`] at `now`: false only while every slot of the size is taken
    /// and one will come back, and then for [`STALL_LIMIT`] at most (then the handoff is off).
    fn room(&mut self, size: (u32, u32), now: Instant) -> bool {
        if self.failed.is_some() {
            return true;
        }
        let waiting = match self.generations.iter().rev().find(|g| g.phase != Phase::Retired) {
            // Wait a pass only for a slot that will come back; with none (all lost), frames go
            // the CPU way instead of stalling.
            Some(g) if g.phase == Phase::Armed && g.size.0 >= size.0 && g.size.1 >= size.1 => {
                g.ring.lock().is_ok_and(|r| !r.has_free() && r.any_coming_back())
            }
            _ => false,
        };
        if !waiting {
            self.stalled_since = None;
            return true;
        }
        let since = *self.stalled_since.get_or_insert(now);
        if now.duration_since(since) >= STALL_LIMIT {
            fail(self, format!("no slot came back from the app in {STALL_LIMIT:?}"));
            return true;
        }
        false
    }

    /// Whether the app may acquire `slot` of generation `id` for `serial`: never once the
    /// handoff is off (a frame then comes from its bytes, if any), and only for the slot's
    /// current use.
    fn acquirable(&self, id: u64, slot: usize, serial: u64) -> Result<Option<&Imported>, String> {
        if self.failed.is_some() {
            return Ok(None);
        }
        let g = self.generations.iter().find(|g| g.id == id).ok_or_else(|| format!("no generation {id}"))?;
        let shown = g.ring.lock().is_ok_and(|r| r.state(slot) == Some(crate::handoff::SlotState::Shown { serial }));
        match g.theirs.get(slot) {
            Some(image) if shown => Ok(Some(image)),
            _ => Err(format!("slot {slot} of generation {id} is not shown for frame {serial}")),
        }
    }
}

/// The handoff between one renderer and the app's view.
pub struct HandoffPool {
    godot: Arc<GodotDevice>,
    slots: usize,
    verify: bool,
    inner: Mutex<Inner>,
}

fn fail(inner: &mut Inner, why: String) {
    if inner.failed.is_none() {
        eprintln!("cubarium frame handoff: off, frames go the CPU way: {why}");
        inner.failed = Some(why);
        if let Some(bell) = &inner.bell {
            bell.ring();
        }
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
        Ok(Arc::new(HandoffPool { godot: Arc::new(godot), slots: slots.max(2), verify, inner: Mutex::new(Inner::new(check_frames)) }))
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
        if let Ok(mut inner) = self.inner.lock() {
            inner.checked(same);
        }
    }

    /// Turn the handoff off for good (`why` is logged once).
    pub fn disable(&self, why: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            fail(&mut inner, why.to_string());
        }
    }

    /// The app is about to copy `slot` of generation `id`, shown for `serial`: acquire it on
    /// Godot's queue first. False when the handoff is off (then nothing is acquired: the app
    /// gives the slot straight back and shows the frame's bytes, if any) or the acquire cannot
    /// be done (then the handoff turns off): the app then must not read the slot. Call it on
    /// Godot's render thread only (the device refuses any other).
    pub fn acquire(&self, id: u64, slot: usize, serial: u64) -> bool {
        let Ok(mut guard) = self.inner.lock() else { return false };
        let inner = &mut *guard;
        let result = match inner.acquirable(id, slot, serial) {
            Ok(None) => return false,
            Ok(Some(image)) => self.godot.acquire(image).map_err(|e| format!("{e:#}")),
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                fail(inner, e);
                false
            }
        }
    }

    /// The app's turn, each app frame `frame` (Godot's process frame) on Godot's main
    /// thread: import a generation the renderer exported, retire old ones, free what is quiet,
    /// and step the deferred owners of pools that went.
    pub fn service(&self, frame: u64) -> Service {
        step_deferred(frame);
        let mut out = Service::default();
        let Ok(mut guard) = self.inner.lock() else { return out };
        let inner = &mut *guard;
        inner.last_frame = inner.last_frame.max(frame);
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
                    if let Err(e) = self.godot.destroy(i) {
                        eprintln!("cubarium frame handoff: a shared image left: {e:#}");
                    }
                }
                g.phase = Phase::Retired;
                g.told = true;
            } else {
                out.import = Some((g.id, g.size, g.format, theirs.iter().map(Imported::handle).collect()));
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
                // A lost slot's copy may still be running: its image waits until it is idle.
                destroy_idle(ours, &mut g.ours);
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
                if let Err(e) = self.godot.destroy(i) {
                    eprintln!("cubarium frame handoff: a shared image left: {e:#}");
                }
            }
        }
        inner.generations.retain(|g| g.phase != Phase::Retired || !g.ours.is_empty() || !g.theirs.is_empty());
    }

    /// A new generation of `size` and `format` on our device (presenter thread).
    fn export(&self, inner: &mut Inner, size: (u32, u32), format: SharedFormat) {
        let Some(ours) = &inner.ours else { return };
        let mut made = Vec::with_capacity(self.slots);
        for _ in 0..self.slots {
            match ours.export_format(size, format) {
                Ok(e) => made.push(e),
                Err(err) => {
                    let mut made = made;
                    destroy_idle(ours, &mut made);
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
            format,
            phase: Phase::Exported,
            ring: Arc::new(Mutex::new({
                let mut ring = SlotRing::new(self.slots);
                ring.set_bell(inner.bell.clone());
                ring
            })),
            ours: made,
            theirs: Vec::new(),
            told: false,
        });
    }
}

/// Destroy the images of `list` no use of which is counted on our GPU; the rest stay in it.
fn destroy_idle(ours: &OurDevice, list: &mut Vec<Exported>) {
    let (idle, busy): (Vec<Exported>, Vec<Exported>) = list.drain(..).partition(Exported::idle);
    *list = busy;
    for e in idle {
        if let Err(err) = ours.destroy(e) {
            eprintln!("cubarium frame handoff: a shared image of ours left: {err:#}");
        }
    }
}

impl FrameHandoff for HandoffPool {
    fn has_room(&self, size: (u32, u32)) -> bool {
        self.inner.lock().map_or(true, |mut inner| inner.room(size, Instant::now()))
    }

    fn begin(&self, gpu: &Gpu, frame: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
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
        let Some(format) = SharedFormat::from_wgpu(frame.format()) else {
            inner.stats.cpu_frames += 1;
            return None;
        };
        if format.is_hdr()
            && (!self.godot.probe.importable_hdr || inner.ours.as_ref().is_some_and(|d| !d.probe.exportable_hdr))
        {
            inner.stats.cpu_frames += 1;
            return None;
        }
        let current = inner.generations.iter().rposition(|g| g.phase != Phase::Retired);
        let fits = current.is_some_and(|i| {
            let g = &inner.generations[i];
            g.format == format && g.size.0 >= size.0 && g.size.1 >= size.1
        });
        let Some(i) = current.filter(|_| fits) else {
            // None yet, format changed, or this frame outgrew it: a generation for `format`.
            let old = current
                .filter(|&i| inner.generations[i].format == format)
                .map_or((0, 0), |i| inner.generations[i].size);
            self.export(inner, (size.0.max(old.0), size.1.max(old.1)), format);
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
            Ok(copy) => {
                inner.stats.gpu_frames += 1;
                Some((copy, ticket))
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

    fn set_bell(&self, bell: Option<Arc<Bell>>) {
        let Ok(mut inner) = self.inner.lock() else { return };
        for g in &inner.generations {
            if let Ok(mut r) = g.ring.lock() {
                r.set_bell(bell.clone());
            }
        }
        inner.bell = bell;
    }
}

impl Drop for HandoffPool {
    fn drop(&mut self) {
        // Our side: every image no copy of ours still uses goes (the rest are left). Godot's
        // side is never destroyed here (frames of the app's may still use it): a deferred
        // owner frees it once a mark on Godot's queue, made on a later app frame, passed.
        let Ok(inner) = self.inner.get_mut() else { return };
        if let Some(ours) = inner.ours.take() {
            for g in inner.generations.iter_mut() {
                destroy_idle(&ours, &mut g.ours);
            }
        }
        let theirs: Vec<Imported> = inner.generations.iter_mut().flat_map(|g| g.theirs.drain(..)).collect();
        if !theirs.is_empty()
            && let Ok(mut list) = DEFERRED.lock()
        {
            list.push(Deferred::new(self.godot.clone(), theirs, inner.last_frame));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pool's state with one armed generation of `slots` slots (no device: the decisions
    /// below never touch one).
    fn armed(slots: usize, check_frames: u64) -> (Inner, Arc<Mutex<SlotRing>>) {
        let mut inner = Inner::new(check_frames);
        let ring = Arc::new(Mutex::new(SlotRing::new(slots)));
        inner.generations.push(Generation {
            id: 1,
            size: (8, 8),
            format: SharedFormat::Rgba8,
            phase: Phase::Armed,
            ring: ring.clone(),
            ours: Vec::new(),
            theirs: Vec::new(),
            told: false,
        });
        (inner, ring)
    }

    /// Every slot taken by the app (shown, never released).
    fn fill(ring: &Arc<Mutex<SlotRing>>) -> Vec<(usize, u64)> {
        let mut r = ring.lock().unwrap();
        let mut held = Vec::new();
        while let Some((slot, serial)) = r.begin() {
            r.written(slot, serial);
            assert_eq!(r.show(slot, serial), crate::handoff::Show::Shown);
            held.push((slot, serial));
        }
        held
    }

    #[test]
    fn the_renderer_waits_for_a_slot_the_app_holds_but_never_past_the_limit() {
        let (mut inner, ring) = armed(2, 0);
        let t0 = Instant::now();
        assert!(inner.room((8, 8), t0), "free slots");
        let held = fill(&ring);
        assert!(!inner.room((8, 8), t0), "all held: wait a pass");
        assert!(!inner.room((8, 8), t0 + STALL_LIMIT / 2));
        // One comes back: the wait is over, and a later one starts its own clock.
        assert!(ring.lock().unwrap().release(held[0].0, held[0].1));
        assert!(inner.room((8, 8), t0 + STALL_LIMIT * 3 / 4));
        fill(&ring);
        let t1 = t0 + STALL_LIMIT;
        assert!(!inner.room((8, 8), t1), "a new wait, not the old one's");
        assert!(inner.failed.is_none());
        assert!(inner.room((8, 8), t1 + STALL_LIMIT), "never longer than the limit");
        assert!(inner.failed.is_some(), "and the handoff is off");
        assert!(inner.room((8, 8), t1 + STALL_LIMIT * 10), "off: frames go the CPU way, never waiting");
        assert!(!ring.lock().unwrap().has_free(), "the slots the app holds stay its (quarantined)");
    }

    #[test]
    fn disabling_a_full_handoff_wakes_presentation_for_cpu_readback() {
        let (mut inner, slots) = armed(1, 0);
        let bell = Arc::new(Bell::default());
        inner.bell = Some(bell.clone());
        fill(&slots);
        assert!(!inner.room((8, 8), Instant::now()));
        let seen = bell.count();
        fail(&mut inner, "test fallback".into());
        assert_ne!(bell.count(), seen);
        assert!(inner.room((8, 8), Instant::now()));
    }

    #[test]
    fn a_ring_of_lost_slots_or_another_size_never_waits() {
        let (mut inner, ring) = armed(1, 0);
        let t0 = Instant::now();
        {
            let mut r = ring.lock().unwrap();
            let (slot, serial) = r.begin().unwrap();
            r.dropped(slot, serial);
        }
        assert!(inner.room((8, 8), t0), "nothing will come back: no wait");
        let (mut inner, ring) = armed(1, 0);
        fill(&ring);
        assert!(inner.room((16, 8), t0), "a bigger frame makes a new generation, it does not wait");
    }

    #[test]
    fn nothing_is_acquired_once_the_handoff_is_off_and_a_failed_self_check_turns_it_off() {
        let (mut inner, ring) = armed(2, 3);
        let held = fill(&ring);
        let (slot, serial) = held[0];
        assert!(inner.checking());
        // Before: a slot with no image here is an error (and the pool turns off on it).
        assert!(inner.acquirable(1, slot, serial).is_err());
        assert!(inner.acquirable(1, slot, serial + 7).is_err(), "not the slot's use");
        inner.checked(true);
        assert!(inner.checking(), "one of three");
        inner.checked(false);
        assert!(inner.failed.is_some() && !inner.checking(), "one differs: off");
        // Check frames still queued now come as bytes: no acquire, nothing to read.
        assert!(matches!(inner.acquirable(1, slot, serial), Ok(None)));
        assert!(matches!(inner.acquirable(9, 0, 1), Ok(None)), "any slot, any generation");
        inner.checked(true);
        assert!(inner.failed.is_some(), "a late comparison changes nothing");
    }
}
