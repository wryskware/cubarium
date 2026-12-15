//! **FRAME-HANDOFF: the slots a frame is handed to the app in, and who may touch each.**
//! Safe bookkeeping only; the Vulkan side is `handoff_vk` (the crate's one `unsafe` module
//! for it, approved by Wrysk 2026-10-24) and its glue `handoff_pool`, both behind the
//! `frame-handoff` feature.
//!
//! A ring of images shared by two GPU devices on one physical GPU: the renderer's (ours,
//! wgpu) writes a frame into a slot, the app's (Godot's) copies it into the texture it
//! draws. Neither device can wait on the other's semaphores (Godot enables no external
//! semaphores and has no API to wait on one), so each hand-over is fenced on the CPU:
//!
//! - **ours → Godot:** a slot is offered ([`SlotState::Written`]) only once the submission
//!   that wrote it has finished on our GPU ([`SlotTicket::mark_done`], from
//!   `on_submitted_work_done`). Godot records its copy after it took the slot, so its read
//!   starts after our write ended.
//! - **Godot → ours:** a slot Godot took ([`SlotState::Shown`]) is ours again only when Godot
//!   says the frame that copied it has finished on Godot's GPU ([`SlotRing::release`], from
//!   a `RenderingDevice.buffer_get_data_async` callback recorded in that frame: Godot calls
//!   it after waiting on that frame's fence). Until then the renderer cannot pick it.
//!
//! The states and every move between them:
//!
//! ```text
//!   Free --begin--> Writing --mark_done--> Written --show--> Shown --release--> Free
//!                      |                      |
//!                      | ticket dropped        | ticket dropped (never shown: the mailbox
//!                      v (GPU not done)        v  replaced it, or it was thrown away)
//!                    Lost (never reused)      Free
//!
//!   Writing --unsubmitted--> Free   (nothing of it reached our GPU)
//! ```
//!
//! Every move names the slot's serial, so a late or repeated call for an earlier use of a
//! slot changes nothing.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use anyhow::{Result, bail};

/// Where a slot is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    /// The renderer may write it.
    Free,
    /// A frame is being written into it on our GPU (its submission has not finished).
    Writing { serial: u64 },
    /// The frame is in it, finished on our GPU, offered to the app.
    Written { serial: u64 },
    /// The app took it: its GPU copies it in a frame not known to have finished.
    Shown { serial: u64 },
    /// Its ticket went before our GPU was known to be done: it is never written again.
    Lost,
}

/// PRESENT-PACE: **a wake-up that counts**: whoever frees what a waiter waits for rings it
/// ([`Bell::ring`]); the waiter waits for a ring after the count it last saw, or a deadline
/// ([`Bell::wait_past`]). A ring before the wait is never lost (the count moved), and every
/// wait ends by its deadline. The hosted presenter waits on one for a handoff slot coming
/// free (Godot's release, a frame replaced unseen) and for its shutdown.
#[derive(Debug, Default)]
pub struct Bell {
    rung: Mutex<u64>,
    cv: std::sync::Condvar,
}

impl Bell {
    /// Wake every waiter (and the next one that waits past an older count).
    pub fn ring(&self) {
        let mut n = self.rung.lock().unwrap_or_else(|e| e.into_inner());
        *n = n.wrapping_add(1);
        self.cv.notify_all();
    }

    /// The count now: a later [`Bell::wait_past`] of it returns at the next ring.
    pub fn count(&self) -> u64 {
        *self.rung.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wait until the count passes `seen` or `deadline` passes, whichever is first. The count
    /// then (`!= seen`: rung).
    pub fn wait_past(&self, seen: u64, deadline: std::time::Instant) -> u64 {
        let mut n = self.rung.lock().unwrap_or_else(|e| e.into_inner());
        while *n == seen {
            let now = std::time::Instant::now();
            if now >= deadline {
                break;
            }
            n = self.cv.wait_timeout(n, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
        *n
    }
}

/// One generation of slots (one size; a bigger frame makes a new generation).
#[derive(Debug)]
pub struct SlotRing {
    slots: Vec<SlotState>,
    next_serial: u64,
    /// PRESENT-PACE: rung whenever a slot comes free (a renderer refused for want of one waits
    /// on it).
    bell: Option<Arc<Bell>>,
}

/// What [`SlotRing::show`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// Now the app's, until [`SlotRing::release`].
    Shown,
    /// The ticket is not the slot's current use, or its frame is not finished: not shown.
    Refused,
}

impl SlotRing {
    pub fn new(slots: usize) -> SlotRing {
        SlotRing { slots: vec![SlotState::Free; slots], next_serial: 1, bell: None }
    }

    /// PRESENT-PACE: ring `bell` whenever a slot comes free from now on.
    pub fn set_bell(&mut self, bell: Option<Arc<Bell>>) {
        self.bell = bell;
    }

    fn freed(&self) {
        if let Some(b) = &self.bell {
            b.ring();
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn state(&self, slot: usize) -> Option<SlotState> {
        self.slots.get(slot).copied()
    }

    /// Whether a slot is free to write.
    pub fn has_free(&self) -> bool {
        self.slots.contains(&SlotState::Free)
    }

    /// A slot not free now will be: one being written, offered or held (not lost).
    pub fn any_coming_back(&self) -> bool {
        self.slots.iter().any(|s| matches!(s, SlotState::Writing { .. } | SlotState::Written { .. } | SlotState::Shown { .. }))
    }

    /// Take the lowest free slot for a frame: `(slot, serial)`.
    pub fn begin(&mut self) -> Option<(usize, u64)> {
        let slot = self.slots.iter().position(|s| *s == SlotState::Free)?;
        let serial = self.next_serial;
        self.next_serial += 1;
        self.slots[slot] = SlotState::Writing { serial };
        Some((slot, serial))
    }

    /// Our GPU finished writing `slot` for `serial`.
    pub fn written(&mut self, slot: usize, serial: u64) {
        if let Some(s) = self.slots.get_mut(slot)
            && *s == (SlotState::Writing { serial })
        {
            *s = SlotState::Written { serial };
        }
    }

    /// The frame begun in `slot` for `serial` was never submitted (its recording or the
    /// frame's checks failed): nothing of ours can land in the slot, so it is free again.
    pub fn unsubmitted(&mut self, slot: usize, serial: u64) {
        if let Some(s) = self.slots.get_mut(slot)
            && *s == (SlotState::Writing { serial })
        {
            *s = SlotState::Free;
            self.freed();
        }
    }

    /// The app takes `slot`'s frame `serial`.
    pub fn show(&mut self, slot: usize, serial: u64) -> Show {
        match self.slots.get_mut(slot) {
            Some(s) if *s == (SlotState::Written { serial }) => {
                *s = SlotState::Shown { serial };
                Show::Shown
            }
            _ => Show::Refused,
        }
    }

    /// The app's GPU is done with `slot`'s frame `serial`: the renderer may write it again.
    pub fn release(&mut self, slot: usize, serial: u64) -> bool {
        match self.slots.get_mut(slot) {
            Some(s) if *s == (SlotState::Shown { serial }) => {
                *s = SlotState::Free;
                self.freed();
                true
            }
            _ => false,
        }
    }

    /// The last handle on `slot`'s frame `serial` went: a frame never shown frees its slot
    /// if our GPU finished it, and loses it if not (a write may still be landing in it). A
    /// shown frame stays the app's until it is released.
    pub fn dropped(&mut self, slot: usize, serial: u64) {
        if let Some(s) = self.slots.get_mut(slot) {
            match *s {
                SlotState::Written { serial: n } if n == serial => {
                    *s = SlotState::Free;
                    self.freed();
                }
                SlotState::Writing { serial: n } if n == serial => *s = SlotState::Lost,
                _ => {}
            }
        }
    }

    /// No slot is being written on our GPU: our side's images may be destroyed.
    pub fn quiet_ours(&self) -> bool {
        !self.slots.iter().any(|s| matches!(s, SlotState::Writing { .. }))
    }

    /// No slot is offered to or held by the app: the app's side of the images may go.
    pub fn quiet_app(&self) -> bool {
        self.slots.iter().all(|s| matches!(s, SlotState::Free | SlotState::Lost))
    }
}

/// A frame in a slot: handed along with the frame from the renderer to the app. The last
/// handle dropped before the app shows it gives the slot back ([`SlotRing::dropped`]).
#[derive(Debug)]
pub struct SlotTicket {
    ring: Arc<Mutex<SlotRing>>,
    pub generation: u64,
    pub slot: usize,
    pub serial: u64,
    /// The frame's picture size (the slot may be bigger).
    pub size: (u32, u32),
    done: AtomicBool,
}

impl SlotTicket {
    /// The ticket for `ring`'s `slot` just begun for `serial`.
    pub fn new(ring: Arc<Mutex<SlotRing>>, generation: u64, slot: usize, serial: u64, size: (u32, u32)) -> SlotTicket {
        SlotTicket { ring, generation, slot, serial, size, done: AtomicBool::new(false) }
    }

    /// Our GPU finished the submission that wrote it.
    pub fn mark_done(&self) {
        self.done.store(true, Ordering::Release);
        if let Ok(mut r) = self.ring.lock() {
            r.written(self.slot, self.serial);
        }
    }

    /// Nothing holding this frame was submitted: its slot is free again at once.
    pub fn unsubmitted(&self) {
        if let Ok(mut r) = self.ring.lock() {
            r.unsubmitted(self.slot, self.serial);
        }
    }

    pub fn done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// The app takes the frame (its GPU will copy the slot).
    pub fn show(&self) -> Show {
        self.ring.lock().map_or(Show::Refused, |mut r| r.show(self.slot, self.serial))
    }
}

impl Drop for SlotTicket {
    fn drop(&mut self) {
        if let Ok(mut r) = self.ring.lock() {
            r.dropped(self.slot, self.serial);
        }
    }
}

/// What the read-back ring asks of a handoff (`handoff_pool::HandoffPool` with the
/// `frame-handoff` feature; nothing else implements it).
pub trait FrameHandoff: Send + Sync {
    /// Whether a frame of `size` may be submitted now: false only while the slots for that
    /// size are all taken (the renderer waits a pass; the app holds them).
    fn has_room(&self, size: (u32, u32)) -> bool;
    /// Hand `frame` over in a slot: its copy ([`HandedCopy::submit`] it with the frame's own
    /// commands) and the slot's ticket; `None`: this frame goes the CPU way.
    fn begin(&self, gpu: &crate::Gpu, frame: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)>;
    /// Read each frame back as well (the verify mode and the self-check: the app compares
    /// the two).
    fn also_read_back(&self) -> bool;
    /// PRESENT-PACE: ring `bell` whenever a slot comes free (`None`: stop). A renderer refused
    /// for want of a slot ([`FrameHandoff::has_room`] false) waits on it, not a fixed period.
    fn set_bell(&self, _bell: Option<Arc<Bell>>) {}
}

/// **A frame's copy into a slot, ready to submit.** Only the handoff's Vulkan side makes one
/// (`handoff_vk::OurDevice::record_copy`, which checked that the device, the frame and the
/// slot's image are one device's), so nothing else can hand a raw copy to a queue. It holds a
/// wgpu copy of one texel from the frame (wgpu then leaves the frame a copy source, and keeps
/// it alive until the submission finishes) and the raw copy into the slot with its release to
/// the app; [`HandedCopy::submit`] submits both after the frame's own commands, in one
/// submission, which wgpu makes all or nothing.
pub struct HandedCopy {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::CommandBuffer,
    copy: wgpu::CommandBuffer,
    in_use: InUse,
}

impl HandedCopy {
    #[cfg(feature = "frame-handoff")]
    pub(crate) fn new(device: wgpu::Device, queue: wgpu::Queue, layout: wgpu::CommandBuffer, copy: wgpu::CommandBuffer, in_use: InUse) -> HandedCopy {
        HandedCopy { device, queue, layout, copy, in_use }
    }

    /// Submit `frame` (the frame's own commands) and then this copy, in one submission;
    /// `done` runs once it finished on our GPU. An error: nothing was submitted (wgpu refuses
    /// a submission whole) and `done` never runs.
    pub fn submit(self, frame: wgpu::CommandBuffer, done: impl FnOnce() + Send + 'static) -> Result<wgpu::SubmissionIndex> {
        self.submit_timed(Vec::new(), frame, |_| {}, done)
    }

    /// [`Self::submit`], with `before` (FINISH-ASIDE: the frame's earlier parts) submitted
    /// ahead of `frame` in the same submission.
    pub(crate) fn submit_timed(
        self,
        before: Vec<wgpu::CommandBuffer>,
        frame: wgpu::CommandBuffer,
        mut stamp: impl FnMut(usize),
        done: impl FnOnce() + Send + 'static,
    ) -> Result<wgpu::SubmissionIndex> {
        let HandedCopy { device, queue, layout, copy, in_use } = self;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        stamp(0);
        let index = queue.submit(before.into_iter().chain([frame, layout, copy]));
        stamp(1);
        if let Some(error) = pollster::block_on(scope.pop()) {
            bail!("the frame handoff's submission was refused: {error}");
        }
        stamp(2);
        queue.on_submitted_work_done(move || {
            // The image is free on our GPU before its slot is offered (the pool frees an
            // image only once no use of it is counted, [`InUse`]).
            drop(in_use);
            done();
        });
        Ok(index)
    }
}

/// One use of a shared image on our GPU, counted while it lasts (from the copy's recording
/// until its submission finished, or until it was dropped unsubmitted): an image is destroyed
/// only when none is counted.
#[derive(Debug)]
pub struct InUse(Arc<AtomicU32>);

impl InUse {
    pub fn take(counter: &Arc<AtomicU32>) -> InUse {
        counter.fetch_add(1, Ordering::AcqRel);
        InUse(counter.clone())
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// **Which device made a resource**: a number unique in the process, given to each device the
/// handoff opens. Every raw call on a resource first checks it is the calling device's, so a
/// resource handed to another device is an error, never a call on the wrong device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Owner(u64);

impl Owner {
    pub fn fresh() -> Owner {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Owner(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// `what`, made by `made_by`, may be used by this device.
    pub fn check(self, made_by: Owner, what: &str) -> Result<()> {
        if self != made_by {
            bail!("{what} belongs to another device (#{} is not #{})", made_by.0, self.0);
        }
        Ok(())
    }
}

/// **The one thread a queue may be submitted to from**: the thread a device was opened on
/// (the app's render thread, for Godot's queue). Submitting from another is an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadBound(ThreadId);

impl ThreadBound {
    pub fn here() -> ThreadBound {
        ThreadBound(std::thread::current().id())
    }

    pub fn check(self, what: &str) -> Result<()> {
        if std::thread::current().id() != self.0 {
            bail!("{what} off the thread it is bound to");
        }
        Ok(())
    }
}

/// What a [`Deferred`] owner needs of the app's device: a mark on its queue after everything
/// submitted to it so far, and whether that mark passed.
pub trait QueueMarks {
    type Mark;
    fn mark(&self) -> Result<Self::Mark>;
    fn passed(&self, mark: &Self::Mark) -> bool;
    /// Done with `mark` (it passed, or it is given up: then its resources are left).
    fn forget_mark(&self, mark: Self::Mark);
}

/// **A deferred owner**: things the app's GPU may still use when their owner went (a view
/// dropped while its last frames were in flight). Their app frame `after` may have recorded
/// work on them; on a later app frame a mark goes on the app's queue (after that frame's work,
/// by queue order), and once it passed they are freed, each exactly once.
pub struct Deferred<D: QueueMarks, T> {
    device: Arc<D>,
    items: Vec<T>,
    after: u64,
    mark: Option<D::Mark>,
}

impl<D: QueueMarks, T> Deferred<D, T> {
    pub fn new(device: Arc<D>, items: Vec<T>, after: u64) -> Deferred<D, T> {
        Deferred { device, items, after, mark: None }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// One step at app frame `frame`: true once everything was freed (`free`, once each) and
    /// this owner may go. A mark that cannot be made is tried again next frame.
    pub fn step(&mut self, frame: u64, mut free: impl FnMut(&D, T)) -> bool {
        if self.items.is_empty() {
            if let Some(m) = self.mark.take() {
                self.device.forget_mark(m);
            }
            return true;
        }
        match &self.mark {
            None => {
                if frame > self.after
                    && let Ok(m) = self.device.mark()
                {
                    self.mark = Some(m);
                }
                false
            }
            Some(m) if self.device.passed(m) => {
                for t in self.items.drain(..) {
                    free(&self.device, t);
                }
                if let Some(m) = self.mark.take() {
                    self.device.forget_mark(m);
                }
                true
            }
            Some(_) => false,
        }
    }
}

/// **The self-check's verdict so far**: the first `need` frames through the slots are compared
/// by the app with their read-back; the slots are shown only once all of them were the same,
/// and one that differs fails the check for good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelfCheck {
    need: u64,
    same: u64,
    differed: bool,
}

impl SelfCheck {
    pub fn new(need: u64) -> SelfCheck {
        SelfCheck { need, same: 0, differed: false }
    }

    /// Still comparing: frames from a slot are shown from their read-back bytes.
    pub fn checking(&self) -> bool {
        !self.differed && self.same < self.need
    }

    /// Every frame compared was the same: the slots may be shown.
    pub fn passed(&self) -> bool {
        !self.differed && self.same >= self.need
    }

    pub fn failed(&self) -> bool {
        self.differed
    }

    /// Frames found the same so far.
    pub fn same(&self) -> u64 {
        self.same
    }

    /// One comparison's result; ignored once the check is decided (late results of frames
    /// read back while it was still running).
    pub fn record(&mut self, same: bool) {
        if !self.checking() {
            return;
        }
        if same {
            self.same += 1;
        } else {
            self.differed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(n: usize) -> Arc<Mutex<SlotRing>> {
        Arc::new(Mutex::new(SlotRing::new(n)))
    }

    fn ticket(r: &Arc<Mutex<SlotRing>>) -> Option<SlotTicket> {
        let (slot, serial) = r.lock().unwrap().begin()?;
        Some(SlotTicket::new(r.clone(), 1, slot, serial, (4, 4)))
    }

    /// PRESENT-PACE: every way a slot comes free rings the bell, and only those; a ring
    /// before the wait is not lost; a wait with no ring ends at its deadline.
    #[test]
    fn a_slot_coming_free_rings_the_bell_and_a_wait_is_bounded() {
        use std::time::{Duration, Instant};
        let bell = Arc::new(Bell::default());
        let r = ring(3);
        r.lock().unwrap().set_bell(Some(bell.clone()));
        let rings = || bell.count();
        let n0 = rings();
        // Released by the app after it showed the frame.
        let t = ticket(&r).unwrap();
        t.mark_done();
        assert_eq!(rings(), n0, "written: not free");
        assert_eq!(t.show(), Show::Shown);
        let (slot, serial) = (t.slot, t.serial);
        drop(t);
        assert_eq!(rings(), n0, "shown: still the app's");
        assert!(r.lock().unwrap().release(slot, serial));
        assert_eq!(rings(), n0 + 1, "released");
        // Replaced unseen (written, its ticket dropped).
        let t = ticket(&r).unwrap();
        t.mark_done();
        drop(t);
        assert_eq!(rings(), n0 + 2, "dropped unseen");
        // Never submitted.
        let t = ticket(&r).unwrap();
        t.unsubmitted();
        assert_eq!(rings(), n0 + 3, "unsubmitted");
        drop(t);
        // Lost (dropped while our GPU may still write it): not free, no ring.
        let t = ticket(&r).unwrap();
        drop(t);
        assert_eq!(rings(), n0 + 3, "lost");
        // A ring before the wait returns it at once; no ring: the deadline.
        let seen = rings() - 1;
        let at = Instant::now();
        assert_ne!(bell.wait_past(seen, at + Duration::from_secs(5)), seen);
        assert!(at.elapsed() < Duration::from_secs(1));
        let at = Instant::now();
        let n = rings();
        assert_eq!(bell.wait_past(n, at + Duration::from_millis(30)), n);
        assert!(at.elapsed() >= Duration::from_millis(30) && at.elapsed() < Duration::from_secs(2));
        // A ring from another thread ends the wait (before or during it, either way).
        let b = bell.clone();
        let ringer = std::thread::spawn(move || b.ring());
        let at = Instant::now();
        assert_eq!(bell.wait_past(n, at + Duration::from_secs(10)), n + 1);
        assert!(at.elapsed() < Duration::from_secs(5));
        ringer.join().unwrap();
    }

    #[test]
    fn a_frame_goes_round_once_and_its_slot_comes_back() {
        let r = ring(2);
        let t = ticket(&r).unwrap();
        assert_eq!(r.lock().unwrap().state(t.slot), Some(SlotState::Writing { serial: t.serial }));
        assert_eq!(t.show(), Show::Refused, "not shown before our GPU is done");
        t.mark_done();
        assert_eq!(t.show(), Show::Shown);
        let (slot, serial) = (t.slot, t.serial);
        drop(t);
        assert_eq!(r.lock().unwrap().state(slot), Some(SlotState::Shown { serial }), "a shown frame outlives its ticket");
        assert!(r.lock().unwrap().release(slot, serial));
        assert_eq!(r.lock().unwrap().state(slot), Some(SlotState::Free));
    }

    #[test]
    fn the_renderer_never_gets_a_slot_the_app_holds() {
        let r = ring(2);
        let a = ticket(&r).unwrap();
        let b = ticket(&r).unwrap();
        assert!(ticket(&r).is_none(), "two slots, both writing");
        a.mark_done();
        b.mark_done();
        assert_eq!(a.show(), Show::Shown);
        assert_eq!(b.show(), Show::Shown);
        drop(a);
        drop(b);
        assert!(ticket(&r).is_none(), "both held by the app until released");
        assert!(r.lock().unwrap().release(1, 2));
        assert_eq!(ticket(&r).map(|t| t.slot), Some(1));
    }

    #[test]
    fn a_frame_replaced_before_it_was_shown_frees_its_slot_and_a_torn_one_is_lost() {
        let r = ring(3);
        let done = ticket(&r).unwrap();
        done.mark_done();
        let (s0, _) = (done.slot, done.serial);
        drop(done);
        assert_eq!(r.lock().unwrap().state(s0), Some(SlotState::Free));
        let writing = ticket(&r).unwrap();
        let s1 = writing.slot;
        drop(writing);
        assert_eq!(r.lock().unwrap().state(s1), Some(SlotState::Lost), "a write may still land: never reused");
        assert!(r.lock().unwrap().quiet_ours());
    }

    #[test]
    fn a_ring_of_lost_slots_has_nothing_coming_back() {
        let r = ring(2);
        let a = ticket(&r).unwrap();
        let b = ticket(&r).unwrap();
        assert!(r.lock().unwrap().any_coming_back(), "both being written");
        drop(a);
        assert!(r.lock().unwrap().any_coming_back(), "one still being written");
        drop(b);
        let ring = r.lock().unwrap();
        assert!(!ring.has_free() && !ring.any_coming_back(), "both lost: never again");
    }

    #[test]
    fn late_and_repeated_calls_change_nothing() {
        let r = ring(1);
        let t = ticket(&r).unwrap();
        t.mark_done();
        assert_eq!(t.show(), Show::Shown);
        let (slot, serial) = (t.slot, t.serial);
        drop(t);
        assert!(r.lock().unwrap().release(slot, serial));
        assert!(!r.lock().unwrap().release(slot, serial), "a second release");
        let next = ticket(&r).unwrap();
        assert_ne!(next.serial, serial);
        assert!(!r.lock().unwrap().release(slot, serial), "the old use's release does not free the new one");
        assert_eq!(r.lock().unwrap().show(slot, serial), Show::Refused);
        assert_eq!(r.lock().unwrap().state(slot), Some(SlotState::Writing { serial: next.serial }));
    }

    #[test]
    fn a_frame_never_submitted_gives_its_slot_back_but_a_submitted_one_cannot() {
        let r = ring(1);
        let t = ticket(&r).unwrap();
        t.unsubmitted();
        assert_eq!(r.lock().unwrap().state(t.slot), Some(SlotState::Free));
        drop(t);
        assert_eq!(r.lock().unwrap().state(0), Some(SlotState::Free), "the late drop changes nothing");
        let shown = ticket(&r).unwrap();
        shown.mark_done();
        assert_eq!(shown.show(), Show::Shown);
        shown.unsubmitted();
        assert_eq!(r.lock().unwrap().state(0), Some(SlotState::Shown { serial: shown.serial }), "the app still holds it");
    }

    #[test]
    fn the_self_check_passes_only_after_every_frame_was_the_same_and_one_difference_fails_it() {
        let mut c = SelfCheck::new(3);
        assert!(c.checking() && !c.passed());
        c.record(true);
        c.record(true);
        assert!(c.checking(), "two of three");
        c.record(true);
        assert!(c.passed() && !c.checking() && !c.failed());
        c.record(false);
        assert!(c.passed(), "a late result after the verdict changes nothing");

        let mut d = SelfCheck::new(3);
        d.record(true);
        d.record(false);
        assert!(d.failed() && !d.checking() && !d.passed());
        d.record(true);
        d.record(true);
        d.record(true);
        assert!(d.failed() && !d.passed(), "a failed check never passes later");
        assert!(SelfCheck::new(0).passed(), "no frames asked: nothing to check");
    }

    #[test]
    fn quiet_reports_whose_side_may_go() {
        let r = ring(2);
        let t = ticket(&r).unwrap();
        assert!(!r.lock().unwrap().quiet_ours());
        t.mark_done();
        assert!(r.lock().unwrap().quiet_ours());
        assert!(!r.lock().unwrap().quiet_app(), "offered to the app");
        assert_eq!(t.show(), Show::Shown);
        drop(t);
        assert!(!r.lock().unwrap().quiet_app(), "held by the app");
        r.lock().unwrap().release(0, 1);
        assert!(r.lock().unwrap().quiet_app());
    }

    #[test]
    fn a_use_is_counted_until_it_goes() {
        let counter = Arc::new(AtomicU32::new(0));
        let a = InUse::take(&counter);
        let b = InUse::take(&counter);
        assert_eq!(counter.load(Ordering::Acquire), 2);
        drop(a);
        assert_eq!(counter.load(Ordering::Acquire), 1, "one use still running");
        drop(b);
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_resource_of_another_device_or_a_call_off_the_bound_thread_is_refused() {
        let (ours, theirs) = (Owner::fresh(), Owner::fresh());
        assert!(ours.check(ours, "image").is_ok());
        assert!(ours.check(theirs, "image").is_err(), "made by another device");
        assert!(theirs.check(ours, "image").is_err());
        let bound = ThreadBound::here();
        assert!(bound.check("submit").is_ok());
        let elsewhere = std::thread::spawn(move || bound.check("submit").is_err()).join().unwrap();
        assert!(elsewhere, "another thread is refused");
    }

    /// A stand-in for Godot's queue: marks pass when the test says so; a mark can be made to
    /// fail once.
    #[derive(Default)]
    struct FakeQueue {
        made: std::cell::Cell<u32>,
        passed_up_to: std::cell::Cell<u32>,
        refuse_next: std::cell::Cell<bool>,
        forgotten: std::cell::Cell<u32>,
    }

    impl QueueMarks for FakeQueue {
        type Mark = u32;
        fn mark(&self) -> Result<u32> {
            if self.refuse_next.replace(false) {
                bail!("refused");
            }
            self.made.set(self.made.get() + 1);
            Ok(self.made.get())
        }
        fn passed(&self, mark: &u32) -> bool {
            *mark <= self.passed_up_to.get()
        }
        fn forget_mark(&self, _mark: u32) {
            self.forgotten.set(self.forgotten.get() + 1);
        }
    }

    #[test]
    fn a_deferred_owner_frees_each_thing_once_only_after_a_mark_from_a_later_frame_passed() {
        let q = Arc::new(FakeQueue::default());
        let mut d = Deferred::new(q.clone(), vec!["a", "b"], 10);
        let mut freed = Vec::new();
        assert!(!d.step(10, |_, t| freed.push(t)), "the frame its work may be in: no mark yet");
        assert_eq!(q.made.get(), 0);
        q.refuse_next.set(true);
        assert!(!d.step(11, |_, t| freed.push(t)), "a mark refused is tried again");
        assert_eq!(q.made.get(), 0);
        assert!(!d.step(12, |_, t| freed.push(t)));
        assert_eq!(q.made.get(), 1, "one mark, on a later frame");
        assert!(!d.step(13, |_, t| freed.push(t)), "the mark has not passed");
        assert!(freed.is_empty() && d.len() == 2);
        q.passed_up_to.set(1);
        assert!(d.step(14, |_, t| freed.push(t)));
        assert_eq!(freed, vec!["a", "b"]);
        assert!(d.step(15, |_, t| freed.push(t)), "nothing left: done, nothing freed twice");
        assert_eq!(freed.len(), 2);
        assert_eq!(q.made.get(), 1, "no second mark");
        assert_eq!(q.forgotten.get(), 1, "its mark let go once");
        let mut empty: Deferred<FakeQueue, &str> = Deferred::new(q.clone(), Vec::new(), 0);
        assert!(empty.step(0, |_, _| panic!("nothing to free")));
    }

    /// Any interleaving of the renderer, its GPU, the mailbox and the app keeps the
    /// invariants: a slot is written only while no one else holds it, and the app only ever
    /// holds a slot whose write finished. A small seeded random walk over the moves.
    #[test]
    fn random_interleavings_never_share_a_slot() {
        let mut seed = 0x9e3779b97f4a7c15u64;
        let mut rand = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..200 {
            let r = ring(3);
            let mut writing: Vec<SlotTicket> = Vec::new();
            let mut offered: Vec<SlotTicket> = Vec::new();
            let mut shown: Vec<(usize, u64)> = Vec::new();
            for _ in 0..200 {
                match rand(5) {
                    0 => {
                        if let Some(t) = ticket(&r) {
                            assert!(!shown.iter().any(|(s, _)| *s == t.slot), "begun on a slot the app holds");
                            assert!(!offered.iter().any(|o| o.slot == t.slot), "begun on a slot offered");
                            assert!(!writing.iter().any(|w| w.slot == t.slot), "begun on a slot being written");
                            writing.push(t);
                        }
                    }
                    1 if !writing.is_empty() => {
                        let t = writing.remove(rand(writing.len()));
                        t.mark_done();
                        offered.push(t);
                    }
                    2 if !offered.is_empty() => {
                        // The mailbox keeps the newest: an older offer is replaced and dropped.
                        let t = offered.remove(0);
                        if rand(2) == 0 {
                            assert_eq!(t.show(), Show::Shown);
                            shown.push((t.slot, t.serial));
                        }
                    }
                    3 if !shown.is_empty() => {
                        let (s, n) = shown.remove(rand(shown.len()));
                        assert!(r.lock().unwrap().release(s, n));
                    }
                    _ => {}
                }
            }
        }
    }
}
