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

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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

/// One generation of slots (one size; a bigger frame makes a new generation).
#[derive(Debug)]
pub struct SlotRing {
    slots: Vec<SlotState>,
    next_serial: u64,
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
        SlotRing { slots: vec![SlotState::Free; slots], next_serial: 1 }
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
                SlotState::Written { serial: n } if n == serial => *s = SlotState::Free,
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
    /// Hand `frame` over in a slot: an encoder holding its copy (submitted right after the
    /// frame's own, in the same submission, once that encoder ended with a copy from
    /// `frame`), and the slot's ticket; `None`: this frame goes the CPU way.
    fn begin(&self, gpu: &crate::Gpu, frame: &wgpu::Texture) -> Option<(wgpu::CommandEncoder, Arc<SlotTicket>)>;
    /// Read each frame back as well (the verify mode and the self-check: the app compares
    /// the two).
    fn also_read_back(&self) -> bool;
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
