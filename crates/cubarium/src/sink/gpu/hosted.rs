//! **The renderer hosted in an app** (H1 of `design/handoffs/hybrid-renderer-2026-10-07.md`,
//! D-0005): `cubarium voxel`'s GPU sink drawing a [`cubarium_session::Session`]'s world into
//! frames another program shows — the Godot app's world view.
//!
//! # How a frame flows
//!
//! - **The session's loop** steps the world and, through a [`LoopHook`], copies what the
//!   pack reads into a [`PackSnapshot`] once a loop period when the world moved, and hands
//!   it to the pack thread ([`PackLane`]). That copy is all the pack costs the loop (H3).
//! - **The pack thread** prepares each snapshot on its own CPU state while the loop steps
//!   the next tick, publishing a packet through [`Handover`]. After a pack it publishes a
//!   [`PickMap`] (which animal each drawn body cell belongs to, and which voxels are solid).
//! - **The presenter thread** adopts ready packets at frame boundaries and moves the frame
//!   clock to the adopted tick. It draws frames at the display rate: the frame clock (the tick
//!   plus the fraction elapsed toward the next), the view's turn round the ring and the
//!   highlight, then the renderer's passes and a copy of the raster into a
//!   [`ReadbackRing`] slot. It never waits on the GPU: it polls the ring, and a finished
//!   slot's bytes go to the [`Mailbox`], where the newest frame replaces an untaken one. A
//!   frame is drawn only when the picture would change (the renderer's content version).
//! - **The app** takes the newest frame when it likes ([`Hosted::take_frame`]) and shows it
//!   with the same fit and nearest upscale as the desktop window.
//!
//! The presenter alone owns the live sink's GPU state; preparation never takes its lock.
//! The hand-over's lock only moves packet boxes; merging runs on the pack thread. New texels,
//! classes and meshes become visible together; until then frames draw the last complete
//! version (see [`super::prepared`]).
//!
//! A static world (a candidate in the new-world picker) is staged once from a
//! [`CandidateSource`] on a thread of its own and drawn the same way; its clock stands
//! still, and it redraws only when the view turns or the highlight moves. The stager holds
//! the candidate's world by its own handle, never the session's candidate list (which the
//! picker reads every frame). Two still worlds stage at once, in request order, and each
//! gives its turn up once its first picture is installed.
//!
//! **A still world's fast tier** ([`StillLighting`]): its renderer builds only the
//! pipelines a still terrain draws with ([`Pipelines::Still`]; a driver meeting this
//! build's shaders for the first time compiles a few of them, not all of them), and its
//! first picture is drawn at once under open sky, with no sky-occlusion bake and no light
//! shafts. Refined (the default), the exact sky plane is then baked in turn behind the
//! other previews' and eases in over `[light] sky_fade_s`; fast, that first picture is the
//! last. A new live world eases its first sky plane in the same way.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cubarium_gpu::target::readback::ReadbackRing;
use cubarium_gpu::FrameSource;
use cubarium_gpu::voxel::Highlight;
use cubarium_session::{CandidateSource, HookClock, LoopHook, Prepared};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use rustc_hash::FxHashMap;

use super::snapshot::{PackSnapshot, SnapshotCopier};
use super::warm::{self, CoreWarm};
use super::{Offscreen, OffscreenOptions, Pipelines, SkyBake, VoxelGpuSink};
use super::prepared::{FeedTimes, Handover, PackSide, Prep, PrepCtx, Refused, StandAsk};

// RF-SWITCH checks: a live world installed on this thread keeps today's CPU texel path (the
// still beside main's).
#[cfg(test)]
thread_local!(static NO_FEED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// Whether a live world installed on this thread opens the GPU world (RENDER-FEED): always
/// in the app. The install asks it, and so does the warm-up (WARM-KEY: its render core is
/// built for the fed world's key, [`super::warm::start`]).
pub(super) fn live_worlds_fed() -> bool {
    #[cfg(test)]
    return !NO_FEED.with(|c| c.get());
    #[cfg(not(test))]
    true
}
use crate::voxel::effects::ParticleLevel;
use crate::voxel::figure::{AnimalDraw, EnvPins, FigureMotion, FigurePick};
use crate::voxel::project::Projection;
use crate::voxel::{PX_AUTO, VoxelConfig, cover_px_per_voxel, load_config, load_models};
use crate::voxel::live_option;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, horizon::Bend, plan::PlanTreatment};

#[path = "animal_poses.rs"]
mod animal_poses;

#[path = "plan_view.rs"]
mod plan_view;
use plan_view::PlanView;

/// RC-GODOT: the free camera, drawn through the render core.
#[path = "free_cam.rs"]
pub mod free_cam;
use free_cam::{Collide, FreeFlight, FreeRig, OrbitPose, SurfaceHit};

/// PRESENT-PACE: when the presenter begins a picture, and what it waits for.
#[path = "pace.rs"]
mod pace;

#[path = "warm_progress.rs"]
mod warm_progress;
pub use warm_progress::WarmProgress;
use warm_progress::{Progress, Stage, Ticket};
/// RCG-TESTS: the free camera's independent checks (no GPU).
#[cfg(test)]
#[path = "hosted_free_tests.rs"]
mod free_tests;
#[cfg(test)]
#[path = "hosted_camera_independent.rs"]
mod camera_independent;
/// CAM-ZOOM, the independent pass: the wheel toward the seen ground (no GPU).
#[cfg(test)]
#[path = "hosted_wheel_independent.rs"]
mod free_cam_wheel_independent;
/// CAM-COLLIDE: the wheel and the pick map against the eye's clearance (no GPU).
#[cfg(test)]
#[path = "hosted_clear_tests.rs"]
mod free_cam_clear_hosted;
/// CAM-COLLIDE, the independent pass: the eye's clearance through the rig, a pick map and the
/// wheel (no GPU).
#[cfg(test)]
#[path = "hosted_collide_independent.rs"]
mod free_cam_collide_independent;
#[cfg(test)]
#[path = "hosted_warm_tests.rs"]
mod hosted_warm_tests;
/// RENDER-TESTS-B: the free camera's frame handoff, edits, lift and core claims (GPU).
#[cfg(test)]
#[path = "hosted_frame_tests.rs"]
mod hosted_frame_tests;

#[cfg(test)]
#[path = "plan_independent_tests.rs"]
mod plan_independent_tests;

/// MODELS-WORLD: the buildings as fine models through the presenter (GPU).
#[cfg(test)]
#[path = "models_world_tests.rs"]
mod models_world_tests;

// RF-SWITCH: the hosted pack's lists, adopted, build the live world.
#[cfg(test)]
#[path = "tests/hosted_feed.rs"]
mod hosted_feed_tests;

/// FREE-CAM-OOM: the free camera when its allocations fail; its VRAM study (GPU).
#[cfg(test)]
#[path = "free_fit_tests.rs"]
mod free_fit_tests;

#[cfg(test)]
#[path = "strip_lazy_study.rs"]
mod strip_lazy_study;

/// Read-back slots: one being copied out while the GPU draws the next.
const RING: usize = 2;
/// FIGURE-PICK: how far behind the surface under the cursor (voxels, view depth) a figure's
/// cell may lie and still pick by nearness: a figure standing on that surface, not one
/// behind a wall or a hill.
const FIGURE_FRONT_SLACK: f32 = 1.0;
/// FIGURE-PICK: free frames whose figures are kept for their picks (the frames in flight,
/// the probes between them, and room).
const FREE_FIGURES: usize = 8;
/// How many still worlds stage at once in this process ([`StageTurns`]).
const STATIC_STAGERS: usize = 2;
/// How often a waiting stager looks at its quit flag (a shutdown joins it, on the app's
/// thread).
const STAGE_SLICE: Duration = Duration::from_millis(10);
/// How often a still world looks whether its lighting has been baked (the look itself is
/// cheap; the world is packed again only once, to take the sky plane in); the pack
/// thread's wait for the lit tier's sky plane too.
const RESTAGE_EVERY: Duration = Duration::from_millis(50);
/// How long a still world waits for its lighting after its first picture, its turn
/// behind other previews' included, before that picture is left as the last one and its
/// renderer let go. Generous: four wide previews bake in turn well inside it.
const STATIC_LIGHT_WAIT: Duration = Duration::from_secs(120);
/// TRI-WHY: the most counted frames a tool's count waits for a fine census with the static list
/// (the lister's lists come a picture or two apart).
const CENSUS_WAITS: u32 = 60;

/// The process's still-world stagers take turns ([`StageTurns`]).
static STAGE_TURNS: StageTurns = StageTurns::new(STATIC_STAGERS);

// --- turns ----------------------------------------------------------------------------------

/// **Still worlds stage a few at a time, first asked first served.** A stager's work is
/// opening a renderer, packing the world and refining its sky plane. Concurrent planes
/// share a bounded pool. A stager told to quit while waiting leaves the queue at once.
pub struct StageTurns {
    state: Mutex<TurnQueue>,
    moved: Condvar,
}

struct TurnQueue {
    limit: usize,
    held: usize,
    next: u64,
    waiting: VecDeque<u64>,
}

/// A turn taken from [`StageTurns::take`]; dropping it gives the turn back.
pub struct StageTurn<'a>(&'a StageTurns);

impl StageTurns {
    /// At most `limit` turns held at once (at least one).
    pub const fn new(limit: usize) -> StageTurns {
        StageTurns {
            state: Mutex::new(TurnQueue {
                limit: if limit == 0 { 1 } else { limit },
                held: 0,
                next: 0,
                waiting: VecDeque::new(),
            }),
            moved: Condvar::new(),
        }
    }

    /// Wait for a turn, behind everyone who asked before; `None` once `give_up` says so
    /// (looked at every [`STAGE_SLICE`] at least).
    pub fn take(&self, give_up: impl Fn() -> bool) -> Option<StageTurn<'_>> {
        let mut q = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let ticket = q.next;
        q.next += 1;
        q.waiting.push_back(ticket);
        loop {
            if give_up() {
                q.waiting.retain(|&t| t != ticket);
                drop(q);
                self.moved.notify_all();
                return None;
            }
            if q.waiting.front() == Some(&ticket) && q.held < q.limit {
                q.waiting.pop_front();
                q.held += 1;
                drop(q);
                // The next in line may fit too.
                self.moved.notify_all();
                return Some(StageTurn(self));
            }
            q = self.moved.wait_timeout(q, STAGE_SLICE).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Have every waiting stager look at its `give_up` now.
    pub fn wake(&self) {
        self.moved.notify_all();
    }

    /// Stagers waiting for a turn.
    pub fn waiting(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).waiting.len()
    }
}

impl Drop for StageTurn<'_> {
    fn drop(&mut self) {
        let mut q = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
        q.held -= 1;
        drop(q);
        self.0.moved.notify_all();
    }
}

// --- the mailbox ------------------------------------------------------------------------

/// **The newest value wins.** A writer posts and never waits on a reader: posting over an
/// untaken value replaces it (and hands the old one back, to reuse its buffer); a reader
/// takes whatever is newest, or nothing. The lock is held only for a swap, never while a
/// value is read or written.
pub struct Mailbox<T> {
    slot: Mutex<Option<T>>,
    posted: AtomicU64,
    displaced: AtomicU64,
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Mailbox { slot: Mutex::new(None), posted: AtomicU64::new(0), displaced: AtomicU64::new(0) }
    }
}

impl<T> Mailbox<T> {
    /// Leave `value` for the reader; returns the untaken one it replaced.
    pub fn post(&self, value: T) -> Option<T> {
        self.posted.fetch_add(1, Ordering::Relaxed);
        let old = self.slot.lock().map(|mut s| s.replace(value)).unwrap_or(None);
        if old.is_some() {
            self.displaced.fetch_add(1, Ordering::Relaxed);
        }
        old
    }

    /// The newest value, if one was posted since the last take.
    pub fn take(&self) -> Option<T> {
        self.slot.lock().ok()?.take()
    }

    /// Values posted, and how many of them were replaced before a reader took them.
    pub fn counts(&self) -> (u64, u64) {
        (self.posted.load(Ordering::Relaxed), self.displaced.load(Ordering::Relaxed))
    }
}

// --- the pack lane ---------------------------------------------------------------------

/// **One snapshot waits; one is packed.** The loop fills a snapshot only when the slot is
/// free ([`PackLane::claim`]), so a snapshot is never displaced unpacked (its pore-water
/// window is never lost) and the copy is paid only for a snapshot that will be packed. The
/// pack thread takes the posted snapshot, packs it, and gives its buffer back to be filled
/// again. A snapshot is owned by one side at a time: the pack never reads one being filled.
///
/// APP-POST: **every buffer given back is kept** (at most [`PackLane::SPARES`]), and the loop
/// claims the one given back last, the newest fill. A pack that finished before the loop
/// claimed the buffer before it used to replace that buffer, so the loop's next claim, while
/// the pack held the only other one, made a new buffer and copied the scene whole (on World 5,
/// 22 ms of ground and 5 of stands against about 2 each by the change list, on 6-25% of
/// posts). Only buffers move: what is filled, posted and
/// packed, and when, is as before. A buffer is made only while none is spare and none is
/// posted, so the pack holds the only other one: there are never more than two.
pub struct PackLane<S> {
    state: Mutex<Lane<S>>,
    moved: Condvar,
}

struct Lane<S> {
    posted: Option<S>,
    /// Buffers given back, oldest first.
    spare: Vec<S>,
    quit: bool,
    /// RB-UNTANGLE-3: the pack thread has work besides a snapshot ([`PackLane::poke`]).
    poked: bool,
}

impl<S> Default for PackLane<S> {
    fn default() -> Self {
        PackLane { state: Mutex::new(Lane { posted: None, spare: Vec::new(), quit: false, poked: false }), moved: Condvar::new() }
    }
}

impl<S> PackLane<S> {
    /// The most buffers kept spare (a bound; two is all the lane ever makes).
    pub const SPARES: usize = 2;

    fn lock(&self) -> std::sync::MutexGuard<'_, Lane<S>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The copier's turn: while the slot is free, `Some` of a spent buffer to fill again
    /// (the one given back last), or `None` inside: make one; `None` while a posted snapshot
    /// still waits, or after [`PackLane::quit`].
    pub fn claim(&self) -> Option<Option<S>> {
        let mut l = self.lock();
        (!l.quit && l.posted.is_none()).then(|| l.spare.pop())
    }

    /// Keep a buffer given back (the oldest goes past [`PackLane::SPARES`]).
    fn keep(l: &mut Lane<S>, s: S) {
        l.spare.push(s);
        if l.spare.len() > Self::SPARES {
            l.spare.remove(0);
        }
    }

    /// Hand a filled snapshot to the pack thread. False after [`PackLane::quit`].
    pub fn post(&self, s: S) -> bool {
        let mut l = self.lock();
        if l.quit {
            return false;
        }
        l.posted = Some(s);
        drop(l);
        self.moved.notify_all();
        true
    }

    /// The pack thread's wait: until a snapshot is posted (it replaces `held`, whose buffer
    /// goes back to the copier), until `retry` has passed with one `held`, or until the
    /// lane quits (false). Looks at its quit flag every [`STAGE_SLICE`] at least.
    pub fn wait(&self, held: &mut Option<S>, retry: Option<Duration>) -> bool {
        let deadline = retry.filter(|_| held.is_some()).map(|d| Instant::now() + d);
        let mut l = self.lock();
        loop {
            if l.quit {
                return false;
            }
            if let Some(s) = l.posted.take() {
                if let Some(old) = held.replace(s) {
                    Self::keep(&mut l, old);
                }
                l.poked = false;
                return true;
            }
            if std::mem::take(&mut l.poked) {
                return true;
            }
            let now = Instant::now();
            if deadline.is_some_and(|d| now >= d) {
                return true;
            }
            let slice = deadline.map_or(STAGE_SLICE, |d| (d - now).min(STAGE_SLICE));
            l = self.moved.wait_timeout(l, slice).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// RB-UNTANGLE-3 (Astra P1.2): wake the pack thread for work that needs no snapshot
    /// (whole meshes the presenter asked for while the world is paused): its wait returns.
    pub fn poke(&self) {
        self.lock().poked = true;
        self.moved.notify_all();
    }

    /// A snapshot packed (or of a world no longer shown): its buffer back for the copier.
    pub fn done(&self, s: S) {
        Self::keep(&mut self.lock(), s);
    }

    /// Stop: the pack thread's wait returns false, and nothing more is posted.
    pub fn quit(&self) {
        self.lock().quit = true;
        self.moved.notify_all();
    }
}

/// What became of a snapshot the pack thread tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Packed {
    /// Prepared and handed over (RB-UNTANGLE: the presenter adopts it when its renderer can
    /// stage; a packet it cannot take yet waits, absorbed by any newer one).
    Done,
    /// Not prepared, or prepared before the lit tier's sky plane arrived: prepare again until
    /// it has.
    AwaitingLight,
    /// Of a world no longer installed (or none is): drop it.
    Stale,
}

// --- picking ------------------------------------------------------------------------------

/// What picking reads, published after each pack: the projection, every drawn body cell
/// and its animal, and which voxels are solid.
#[derive(Clone, Debug)]
pub struct PickMap {
    pub s: u32,
    pub rise: u32,
    pub base: i32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// Whether z wraps too (a torus world; WRAP-APP): set by [`Self::wrapping_z`].
    pub wrap_z: bool,
    /// `(z · width + x) · height + y` → animal id.
    cells: FxHashMap<u32, u64>,
    by_animal: FxHashMap<u64, Vec<(u32, u32, u32)>>,
    /// One bit per voxel in the world's own order, `(y · depth + z) · width + x`.
    solid: Arc<Vec<u64>>,
    /// Bumped by every new map, so a highlight knows when to follow.
    pub version: u64,
}

impl PickMap {
    /// A map for a world of `proj`'s geometry, its solid voxels given by `solid` (the
    /// world's order), with these drawn body cells.
    pub fn new(proj: &Projection, solid: Arc<Vec<u64>>, cells: &[((u32, u32, u32), u64)], version: u64) -> PickMap {
        let mut map = FxHashMap::default();
        let mut by_animal: FxHashMap<u64, Vec<(u32, u32, u32)>> = FxHashMap::default();
        for &((x, y, z), id) in cells {
            map.insert((z * proj.width + x) * proj.height + y, id);
            by_animal.entry(id).or_default().push((x, y, z));
        }
        PickMap {
            s: proj.s,
            rise: proj.rise,
            base: proj.base,
            width: proj.width,
            height: proj.height,
            depth: proj.depth,
            wrap_z: false,
            cells: map,
            by_animal,
            solid,
            version,
        }
    }

    /// The same map on a world that wraps in z too when `wrap_z` (a torus).
    pub fn wrapping_z(mut self, wrap_z: bool) -> PickMap {
        self.wrap_z = wrap_z;
        self
    }

    /// Which ways its world repeats, for the free camera's laps and follow.
    pub fn wraps(&self) -> free_cam::Wraps {
        free_cam::Wraps::of(self.width, self.depth, self.wrap_z)
    }

    /// The solid bits of a world, in its own order.
    pub fn solid_bits(world: &World) -> Vec<u64> {
        Self::solid_bits_of(world.view().material)
    }

    /// The solid bits of a world's material, in its own order.
    pub fn solid_bits_of(m: &[cubarium_voxel::Material]) -> Vec<u64> {
        let mut bits = vec![0u64; m.len().div_ceil(64)];
        for (i, v) in m.iter().enumerate() {
            if v.is_solid() {
                bits[i / 64] |= 1 << (i % 64);
            }
        }
        bits
    }

    fn raster_w(&self) -> i32 {
        (self.width * self.s) as i32
    }

    /// The top of the highest solid voxel of column `(x, z)` (`x` wraps round the ring, and
    /// `z` on a torus), voxels up; `None` for an empty column or one off a ring's strip.
    pub fn ground(&self, x: i32, z: i32) -> Option<f32> {
        if self.width == 0 || self.depth == 0 {
            return None;
        }
        let z = if self.wrap_z {
            z.rem_euclid(self.depth as i32)
        } else if (0..self.depth as i32).contains(&z) {
            z
        } else {
            return None;
        };
        let x = x.rem_euclid(self.width as i32) as u32;
        (0..self.height).rev().find(|&y| self.is_solid(x, y, z as u32)).map(|y| (y + 1) as f32)
    }

    /// CAM: whether cell `(x, y, z)` is solid, `x` on any lap round the ring (and `z` on a
    /// torus); off a ring's strip or above the world, not.
    pub fn solid_at(&self, x: i32, y: i32, z: i32) -> bool {
        if self.width == 0 || self.depth == 0 || !(0..self.height as i32).contains(&y) {
            return false;
        }
        let z = if self.wrap_z {
            z.rem_euclid(self.depth as i32)
        } else if (0..self.depth as i32).contains(&z) {
            z
        } else {
            return false;
        };
        self.is_solid(x.rem_euclid(self.width as i32) as u32, y as u32, z as u32)
    }

    /// CAM: how far along the ray from `o` in unit direction `d` it first meets the world's
    /// terrain (its solid cells, or under level 0), within `reach` voxels.
    pub fn march(&self, o: [f32; 3], d: [f32; 3], reach: f32) -> Option<f32> {
        cubarium_gpu::wgpu_backend::render_core::camera::first_solid(o, d, reach, self.height, |x, y, z| self.solid_at(x, y, z)).0
    }

    /// HORIZON: [`Self::march`] for a camera ray drawn under `bend`: how far along the drawn
    /// ray it first meets the terrain as drawn (flat, the same as [`Self::march`]).
    pub fn march_bent(&self, o: [f32; 3], d: [f32; 3], reach: f32, bend: Bend) -> Option<f32> {
        cubarium_gpu::wgpu_backend::render_core::camera::first_solid_bent(o, d, reach, self.height, bend, |x, y, z| self.solid_at(x, y, z)).0
    }

    /// Terrain depth along the perspective camera's centre line, including slice
    /// cuts. A ray leaving a ring's strip cannot land on its implicit floor. HORIZON: the
    /// terrain as drawn under `bend` (the shown frame's).
    fn middle_ground(&self, cam: CoreCamera, size: (u32, u32), bend: Bend) -> Option<f32> {
        let view = cam.view(size);
        let (o, d) = (view.eye, view.forward);
        let (hit, _) = cubarium_gpu::wgpu_backend::render_core::camera::first_solid_bent(
            o, d, view.rays.reach, view.visible_top(self.height) as u32, bend, |x, y, z| self.solid_at(x, y, z));
        let t = hit?;
        let z = o[2] + t * d[2];
        (self.wrap_z || (0.0..self.depth as f32).contains(&z) || o[1] + t * d[1] > 1e-3).then_some(t)
    }

    /// CAM-COLLIDE: whether any bit of `[a, b)` in the world's order is solid.
    fn any_bit(&self, a: usize, b: usize) -> bool {
        if a >= b {
            return false;
        }
        let (w0, w1) = (a / 64, (b - 1) / 64);
        (w0..=w1).any(|w| {
            let lo = if w == w0 { a % 64 } else { 0 };
            let hi = if w == w1 { (b - 1) % 64 + 1 } else { 64 };
            let mask = if hi - lo == 64 { u64::MAX } else { ((1u64 << (hi - lo)) - 1) << lo };
            self.solid.get(w).is_some_and(|v| v & mask != 0)
        })
    }

    fn is_solid(&self, x: u32, y: u32, z: u32) -> bool {
        let i = ((y * self.depth + z) * self.width + x) as usize;
        self.solid.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
    }

    fn animal(&self, x: u32, y: u32, z: u32) -> Option<u64> {
        self.cells.get(&((z * self.width + x) * self.height + y)).copied()
    }

    /// The animal under world raster pixel `(px, py)` (`px` wraps round the ring): the
    /// renderer's own walk inverted — slabs near to far, a voxel's front face before the cap
    /// of the voxel under it — ending at the first solid voxel. Failing that, the animal with
    /// a drawn cell nearest the pixel within `radius` raster pixels, the nearer slab on a tie.
    pub fn pick(&self, px: i32, py: i32, radius: f32) -> Option<u64> {
        if self.width == 0 || self.s == 0 {
            return None;
        }
        let px = px.rem_euclid(self.raster_w());
        let x = (px / self.s as i32) as u32;
        let s = self.s as i32;
        for z in 0..self.depth {
            let q = self.base - (z * self.rise) as i32 - py - 1;
            if q < 0 {
                break;
            }
            let level = q / s;
            let r = q - level * s;
            if level < self.height as i32 {
                let y = level as u32;
                if self.is_solid(x, y, z) {
                    break;
                }
                if let Some(id) = self.animal(x, y, z) {
                    return Some(id);
                }
            }
            let below = level - 1;
            if r < self.rise as i32 && below >= 0 && below < self.height as i32 {
                let y = below as u32;
                if self.is_solid(x, y, z) {
                    break;
                }
                if let Some(id) = self.animal(x, y, z) {
                    return Some(id);
                }
            }
        }
        self.nearest(px, py, radius)
    }

    /// Where the walk's ray through world raster pixel `(px, py)` first meets solid terrain,
    /// z in voxels (a front face at its slab, a cap across its rows), as `voxel_main.wgsl`'s
    /// `WalkOut.depth` has it for terrain; `f32::MAX` where it meets none.
    pub fn terrain_z(&self, px: i32, py: i32) -> f32 {
        if self.width == 0 || self.s == 0 {
            return f32::MAX;
        }
        let px = px.rem_euclid(self.raster_w());
        let x = (px / self.s as i32) as u32;
        let s = self.s as i32;
        for z in 0..self.depth {
            let q = self.base - (z * self.rise) as i32 - py - 1;
            if q < 0 {
                break;
            }
            let level = q / s;
            let r = q - level * s;
            if level < self.height as i32 && self.is_solid(x, level as u32, z) {
                return z as f32;
            }
            let below = level - 1;
            if r < self.rise as i32 && below >= 0 && below < self.height as i32 && self.is_solid(x, below as u32, z) {
                return z as f32 + (r as f32 + 0.5) / self.rise as f32;
            }
        }
        f32::MAX
    }

    /// The animal with a drawn cell nearest `(px, py)` within `radius` raster pixels.
    fn nearest(&self, px: i32, py: i32, radius: f32) -> Option<u64> {
        if radius <= 0.0 {
            return None;
        }
        let rw = self.raster_w();
        let mut best: Option<(f32, u32, u64)> = None;
        for (&key, &id) in &self.cells {
            let y = key % self.height;
            let col = key / self.height;
            let (x, z) = (col % self.width, col / self.width);
            let (x0, x1, y0, y1) = self.footprint(x, y, z);
            let dx = {
                // Round the ring, the short way.
                let c = (x0 + x1) as f32 / 2.0;
                let d = (px as f32 - c).rem_euclid(rw as f32);
                let d = d.min(rw as f32 - d);
                (d - (x1 - x0) as f32 / 2.0).max(0.0)
            };
            let dy = if py < y0 { (y0 - py) as f32 } else if py > y1 { (py - y1) as f32 } else { 0.0 };
            let d = (dx * dx + dy * dy).sqrt();
            if d <= radius && best.is_none_or(|(bd, bz, _)| d < bd || (d == bd && z < bz)) {
                best = Some((d, z, id));
            }
        }
        best.map(|(_, _, id)| id)
    }

    /// A voxel's drawn pixels: columns `x0..=x1`, rows `y0..=y1` (its top face and its front
    /// face), in world raster pixels.
    fn footprint(&self, x: u32, y: u32, z: u32) -> (i32, i32, i32, i32) {
        let x0 = (x * self.s) as i32;
        let front = self.base - ((y + 1) * self.s) as i32 - (z * self.rise) as i32;
        (x0, x0 + self.s as i32 - 1, front - self.rise as i32, front + self.s as i32 - 1)
    }

    /// Where animal `id` is drawn: the middle of its cells' pixels, in world raster pixels
    /// (`x` in `0..raster_w`), or `None` when it is not drawn.
    pub fn animal_at(&self, id: u64) -> Option<(f32, f32)> {
        let cells = self.by_animal.get(&id)?;
        let rw = self.raster_w() as f32;
        let first = cells.first()?;
        let ref_x = (first.0 * self.s) as f32;
        let (mut sx, mut sy) = (0.0f32, 0.0f32);
        for &(x, y, z) in cells {
            let (x0, x1, y0, y1) = self.footprint(x, y, z);
            let c = (x0 + x1) as f32 / 2.0;
            // Each cell the short way round from the first, so a body across the seam
            // averages to its middle.
            let d = (c - ref_x + rw / 2.0).rem_euclid(rw) - rw / 2.0;
            sx += ref_x + d;
            sy += (y0 + y1) as f32 / 2.0;
        }
        let n = cells.len() as f32;
        Some(((sx / n).rem_euclid(rw), sy / n))
    }

    /// The cells animal `id` is drawn in.
    pub fn cells_of(&self, id: u64) -> &[(u32, u32, u32)] {
        self.by_animal.get(&id).map_or(&[], |v| v.as_slice())
    }
}

/// The highest level holding a solid voxel (0 for none).
fn top_solid(m: &PickMap) -> i32 {
    let layer = (m.width * m.depth) as usize;
    (0..m.height as usize)
        .rev()
        .find(|&y| {
            let (a, b) = (y * layer, (y + 1) * layer);
            (a / 64..b.div_ceil(64)).any(|w| {
                let word = m.solid.get(w).copied().unwrap_or(0);
                let lo = if w == a / 64 { a % 64 } else { 0 };
                let hi = if w == b / 64 { b % 64 } else { 64 };
                let mask = if hi - lo == 64 { u64::MAX } else { ((1u64 << (hi - lo)) - 1) << lo };
                word & mask != 0
            })
        })
        .map_or(0, |y| y as i32)
}

/// CAM-COLLIDE: the eye's clearance reads the world's solid cells a row of x at a time (64 to
/// a word): x round the ring, z round a torus or off a ring's strip empty, above the world air.
impl free_cam::clear::EyeTerrain for PickMap {
    fn any_solid(&self, lo: [i32; 3], hi: [i32; 3]) -> bool {
        let (w, h, d) = (self.width as i64, self.height as i64, self.depth as i64);
        if w == 0 || d == 0 || hi[0] < lo[0] {
            return false;
        }
        let (y0, y1) = (i64::from(lo[1]).max(0), i64::from(hi[1]).min(h - 1));
        let n = i64::from(hi[0]) - i64::from(lo[0]) + 1;
        let xs = i64::from(lo[0]).rem_euclid(w);
        // The row's x cells as at most two runs on the first lap.
        let runs: [(i64, i64); 2] = if n >= w { [(0, w), (0, 0)] } else if xs + n <= w { [(xs, xs + n), (0, 0)] } else { [(xs, w), (0, xs + n - w)] };
        let zs = if self.wrap_z { i64::from(lo[2])..=i64::from(hi[2]).min(i64::from(lo[2]) + d - 1) } else { i64::from(lo[2]).max(0)..=i64::from(hi[2]).min(d - 1) };
        for z in zs {
            let z = if self.wrap_z { z.rem_euclid(d) } else if (0..d).contains(&z) { z } else { continue };
            for y in y0..=y1 {
                let row = ((y * d + z) * w) as usize;
                if runs.iter().any(|&(a, b)| self.any_bit(row + a as usize, row + b as usize)) {
                    return true;
                }
            }
        }
        false
    }
}

// --- the shared state ---------------------------------------------------------------------

/// How the app wants the world shown.
#[derive(Clone, Debug)]
pub struct HostedOptions {
    /// The presentation config (`[light]`, haze, `px_per_voxel`, …): a `cubarium voxel`
    /// config file. Its world table is ignored; the world is whatever the session runs.
    pub config: PathBuf,
    /// What the config's relative asset paths (`models_dir`, `textures_dir`) are relative
    /// to: the repository root.
    pub root: PathBuf,
    /// The screen the world is drawn for, pixels: `px_per_voxel = "auto"` covers it as the
    /// desktop window does ([`cover_px_per_voxel`]).
    pub screen: (u32, u32),
    /// Frames a second the presenter draws at most.
    pub fps: f64,
    /// How far a highlighted animal leans toward white (the mesh view's overlay: 0.4).
    pub highlight_mix: f32,
}

/// One frame for the app.
#[derive(Clone, Debug, Default)]
pub struct HostedFrame {
    /// Read-back pixels (see `hdr`). Empty for a shared GPU image without verification.
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The raster columns this frame is turned round the ring ([`Hosted::set_view_x`]).
    pub view_x: i32,
    pub view_y: i32,
    pub s: u32,
    pub rise: u32,
    pub base_s: u32,
    pub base_rise: u32,
    pub ring_width: u32,
    pub full_height: u32,
    /// Whether the final lighting is in this frame: the sky plane and the light shafts
    /// baked, and their ease finished.
    pub lighting_ready: bool,
    /// Whether nothing more is coming for a still world: its lighting is ready, it is the
    /// fast tier alone, or the wait for its lighting gave up. A thumbnail may let its
    /// renderer go then.
    pub settled: bool,
    /// The world's tick it shows, and which world (counts installs).
    pub tick: u64,
    pub generation: u64,
    /// Drawn by the free camera (the render core, [`Hosted::set_free`]): `width x height`
    /// is the picture the app asked for, shown one to one; the raster fields above are the
    /// overview's.
    pub free: bool,
    /// Recorded with the submitted pixels for headless comparisons.
    pub capture_day: Option<[f32; 3]>,
    /// REAL-LIGHT: the light model a capture held this frame at (`None`: the config's).
    pub capture_light: Option<cubarium_gpu::weather::LightModel>,
    pub capture_view: Option<(CoreCamera, cubarium_gpu::wgpu_backend::render_core::SunPath)>,
    /// The viewer's animal controls this frame was drawn with ([`Hosted::set_highlight`],
    /// and the motion [`Hosted::figure_motion`] reports drawn): frames are handed over
    /// asynchronously, so one in flight when a control changes arrives after the change,
    /// drawn with the controls before it.
    pub highlight: Option<u64>,
    pub motion: Option<FigureMotion>,
    /// FRAME-HANDOFF: the shared slot the picture is in, finished on the GPU (`rgba` is then
    /// empty unless the handoff verifies); dropping the frame unshown gives the slot back.
    pub handoff: Option<Arc<cubarium_gpu::handoff::SlotTicket>>,
    /// HDR-OUTPUT: `true` when `rgba` (and any shared `handoff` slot) holds `Rgba16Float`
    /// linear HDR pixels (8 bytes/pixel) instead of `Rgba8UnormSrgb` SDR pixels (4 bytes/pixel).
    pub hdr: bool,
}

/// GPU-only frames have no mapped rows. They use neither a CPU buffer nor its pool lock.
/// A self-check or verify frame has both a shared slot and rows, so test the rows alone.
fn copy_frame_rows(spare: &Mutex<Vec<Vec<u8>>>, rows: cubarium_gpu::wgpu_backend::ReadbackRows<'_>) -> Vec<u8> {
    if rows.height == 0 {
        return Vec::new();
    }
    let mut buf = spare.lock().ok().and_then(|mut s| s.pop()).unwrap_or_default();
    rows.copy_into(&mut buf);
    buf
}

fn recycle_frame_bytes(spare: &Mutex<Vec<Vec<u8>>>, bytes: Vec<u8>) {
    if !bytes.is_empty()
        && let Ok(mut s) = spare.lock()
        && s.len() < 4
    {
        s.push(bytes);
    }
}

/// What the presenter has spent, cumulatively.
#[derive(Clone, Copy, Debug, Default)]
pub struct HostedStats {
    /// Frames drawn and handed to the mailbox.
    pub frames: u64,
    /// Milliseconds: recording and submitting a frame (CPU), the GPU's three stages
    /// (uploads, the walk, the present pass; the last retired frame's), copying a frame out
    /// of its read-back slot, and successful packs (on the pack thread). Pack time
    /// excludes renderer-lock waits, pick publication and refused sky-wait retries.
    pub record_ms: f64,
    pub gpu_ms: f64,
    pub copy_ms: f64,
    pub pack_ms: f64,
    pub packs: u64,
    /// Current world's image-upload bytes and staged batches recorded for submission.
    /// Empty batches count; overwritten packs do not. Uniforms and the model atlas are separate.
    pub upload_bytes: u64,
    pub uploads: u64,
    /// Milliseconds the loop spent copying what the pack reads (H3: the pack's whole cost
    /// to the loop), over this many snapshots.
    pub snapshot_ms: f64,
    pub snapshots: u64,
    /// Ticks whose pack was refused because the GPU held every staging buffer.
    pub packs_refused: u64,
    /// Frames posted over an untaken one.
    pub displaced: u64,
    /// The picture is visible while its sky shading is still being baked or eased in.
    pub unlit: bool,
    /// Free-camera pictures delivered, cumulative timed GPU work (core through
    /// display resolve plus separate world feed submissions), presenter wall ms
    /// and uploads. GPU work per picture is a window average. Feed submissions
    /// can retire independently, including when a picture was withheld.
    pub free_frames: u64,
    pub free_gpu_ms: f64,
    pub free_wall_ms: f64,
    pub free_uploads: u64,
    /// APP-FRAME: ms from each free frame's submit to its picture handed over (the GPU's
    /// frame and the asynchronous read-back), and passes whose world upload was held back
    /// because the last one was still on the GPU.
    pub free_latency_ms: f64,
    pub free_uploads_owed: u64,
    /// Cumulative hardware build CPU ms, build count, slots written and BLASes built;
    /// instances and total slots describe the most recently submitted hardware frame.
    pub rtx_wall_ms: f64,
    pub rtx_builds: u64,
    pub rtx_slots_written: u64,
    pub rtx_blas_built: u64,
    pub rtx_instances: u64,
    pub rtx_slots_total: u64,
    /// APP-PERF-AB: cumulative GPU ms per pass, named by [`PASS_NAMES`]; the fixed view's
    /// (the last retired frame's split, once per delivery: `pass_fixed_n` samples) and the free
    /// camera's (every free frame's [`CoreTimes`](cubarium_gpu::wgpu_backend::render_core::CoreTimes):
    /// `pass_free_n` samples). A measurement only; nothing reads it but the stats.
    pub passes: [f64; PASS_NAMES.len()],
    pub pass_fixed_n: u64,
    pub pass_free_n: u64,
    /// STEP4-MEASURE: cumulative GPU ms of the free plant pass's parts ([`PLANT_PASS_NAMES`]),
    /// over the same `pass_free_n` frames.
    pub plant_passes: [f64; PLANT_PASS_NAMES.len()],
    /// Largest single-frame sum of the four sun-map GPU passes in the measurement window.
    pub shadow_map_max_ms: f64,
    /// FREE-CAM-OOM: free frames whose allocations failed (not submitted; the fit stepped
    /// down), and the fit's step now (0: full settings; see [`free_cam::FreeFit`]).
    pub free_faults: u64,
    pub free_fit_step: u32,
    /// VRAM-FIT: what the player is told of the fit's step ([`free_cam::FitNotice`] as a
    /// number: 0 full quality, 1 lower quality, 2 lower resolution, 3 nothing drawn).
    pub free_fit_notice: u8,
    /// PERF-MEASURE: cumulative `CoreTimes.water_listed` and `water_tiles` over `pass_free_n`
    /// timed free frames, and the latest fixed-walk step diagnostic sample when
    /// `CUBARIUM_WALK_DIAG=1`.
    pub free_water_listed: u64,
    pub free_water_tiles: u64,
    pub walk_diag: Option<cubarium_gpu::wgpu_backend::WalkDiagSample>,
    /// FRAME-HANDOFF: frames handed over in a shared slot (the rest were read back).
    pub handoff_frames: u64,
    /// RENDER-METER: cumulative costs/counts and lifetime maxima; measurement only.
    pub present_wait_ms: f64,
    pub present_wait_max_ms: f64,
    pub present_calls: u64,
    /// PRESENT-LAPS (measurement only): the presenter's free-camera calls, cumulative ms:
    /// the call whole (its lock wait included), the intake before the free branch (particles,
    /// the newest world, poses, stats), finished frames taken off the card, frames posted to
    /// the app, and the new picture's submit.
    /// Then, inside the submit lap: the picture's preparation before the sink's submit, and
    /// the sink's submit call itself (what is left of the lap is its tail: the meter, stats).
    pub present_laps_ms: [f64; 7],
    pub pack_hold_ms: f64,
    pub pack_hold_max_ms: f64,
    pub pack_max_ms: f64,
    pub whole_paths: u64,
    pub remeshed_chunks: u64,
    pub mesh_all_reclasses: u64,
    pub full_uploads: u64,
    /// RB-UNTANGLE: world packets adopted by the presenter, its milliseconds adopting them
    /// (sum, lifetime max), packets absorbed unadopted by a newer one, chunks meshed on the
    /// pack thread and written by the presenter, and tiles the presenter reclassed itself.
    pub adoptions: u64,
    pub adopt_ms: f64,
    pub adopt_max_ms: f64,
    pub packets_absorbed: u64,
    pub installed_chunks: u64,
    pub shape_tiles: u64,
    /// RB-PACK: each pack phase's cumulative ms over the published packs, when the laps are
    /// on ([`crate::sink::gpu::pack_timer`]); `#` names are cumulative counts.
    pub pack_laps: PackLaps,
    /// APP-POST: the loop hook's period by part, cumulative ms (`hook ...` the hook's own
    /// steps, every period that posted or copied; the rest the snapshot fill's parts, over
    /// `snapshots`), when the laps are on ([`crate::sink::gpu::pack_timer`]).
    pub post_laps: PackLaps,
    /// RF-SWITCH 4b (plan §7, the bench's keys; measurement only). The session post's
    /// producer (water and pore records) ms over `producers` posts (the post itself is
    /// `snapshot_ms` over `snapshots`); the encoder's ms on the pack thread (the fed
    /// preparation, the encode and the meshes) over `encodes` versions, and its lifetime max;
    /// the records and bytes those versions' lists carried.
    pub producer_ms: f64,
    pub producers: u64,
    pub encode_ms: f64,
    pub encodes: u64,
    pub encode_max_ms: f64,
    pub list_records: u64,
    pub list_bytes: u64,
    /// The GPU world's stages' cumulative GPU ms ([`FEED_PASS_NAMES`]) over `feed_pass_n`
    /// timed frames (devices that stamp inside encoders); the scrub's running count of stale
    /// texels fixed and the plant cells expanded, as of the last timed frame.
    pub feed_passes: [f64; FEED_PASS_NAMES.len()],
    pub feed_pass_n: u64,
    pub scrub_fixed_texels: u64,
    pub plant_cells: u64,
    /// The device allocator's live bytes (VRAM), sampled every [`VRAM_EVERY`] free frames
    /// (`vram_frame`: the free frame it was last sampled at); 0 where the backend keeps no
    /// report. RF-VRAM: the largest sample (`vram_peak_bytes`).
    pub vram_bytes: u64,
    pub vram_frame: u64,
    pub vram_peak_bytes: u64,
    /// VRAM-GROW: the allocator's reserved bytes at the same sample (its memory blocks, live
    /// or not): what the driver holds for it beyond `vram_bytes`.
    pub vram_reserved_bytes: u64,
}

/// RF-VRAM: free frames between the VRAM samples ([`HostedStats::vram_bytes`]): about a
/// second at the app's slowest pictures.
pub const VRAM_EVERY: u64 = 8;

/// RF-VRAM: `CUBARIUM_VRAM_LABELS=1` prints the allocator's largest labels to stderr whenever
/// a sample has moved this far from the last one printed (development output only).
const VRAM_LABELS_STEP: u64 = 64 << 20;

/// The total last printed by [`vram_labels`].
static VRAM_PRINTED: AtomicU64 = AtomicU64::new(0);

/// RF-VRAM: whether a VRAM sample is due at free frame `frames`, last taken at `last` (none
/// yet when `bytes` is 0).
fn vram_due(bytes: u64, last: u64, frames: u64) -> bool {
    bytes == 0 || frames >= last + VRAM_EVERY
}

/// RF-VRAM: the allocator's labels by bytes, largest first, to stderr, when
/// `CUBARIUM_VRAM_LABELS` is set and the total moved [`VRAM_LABELS_STEP`] since the last print.
fn vram_labels(report: &wgpu::AllocatorReport) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("CUBARIUM_VRAM_LABELS").is_some_and(|v| v != "0" && !v.is_empty())) {
        return;
    }
    let total = report.total_allocated_bytes;
    if total.abs_diff(VRAM_PRINTED.load(Ordering::Relaxed)) < VRAM_LABELS_STEP {
        return;
    }
    VRAM_PRINTED.store(total, Ordering::Relaxed);
    let mut by: std::collections::HashMap<&str, (u64, u64)> = std::collections::HashMap::new();
    for a in &report.allocations {
        let e = by.entry(a.name.as_str()).or_default();
        e.0 += 1;
        e.1 += a.size;
    }
    let mut rows: Vec<_> = by.into_iter().collect();
    rows.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    let mib = |b: u64| b as f64 / (1u64 << 20) as f64;
    let mut line = format!("cubarium vram: {:.0} MiB live, {:.0} MiB reserved:", mib(total), mib(report.total_reserved_bytes));
    for (name, (n, bytes)) in rows.iter().take(16) {
        line.push_str(&format!(" {name} {:.0}{}", mib(*bytes), if *n > 1 { format!("x{n}") } else { String::new() }));
        line.push(';');
    }
    eprintln!("{line}");
}

#[cfg(test)]
mod vram_tests {
    use super::{VRAM_EVERY, vram_due};

    /// RF-VRAM: the first sample comes at once, then one every [`VRAM_EVERY`] free frames.
    #[test]
    fn a_vram_sample_is_due_at_first_then_every_few_free_frames() {
        assert!(vram_due(0, 0, 0), "none taken yet");
        assert!(vram_due(0, 40, 41), "none taken yet (a backend with no report)");
        assert!(!vram_due(1 << 30, 40, 40 + VRAM_EVERY - 1), "too soon");
        assert!(vram_due(1 << 30, 40, 40 + VRAM_EVERY), "due");
    }
}

/// RF-SWITCH 4c: [`Hosted::read_volume`]'s answer: dimensions, the tick last adopted,
/// whether the GPU world has settled, and the texels.
pub type VolumeRead = ([u32; 3], Option<u64>, bool, Vec<u8>);

/// RF-SWITCH 4b: the GPU world's timed stages ([`HostedStats::feed_passes`]).
pub const FEED_PASS_NAMES: [&str; 9] = super::feed_world::FEED_PASS_NAMES;

/// RB-PACK: cumulative pack phases by name ([`HostedStats::pack_laps`]), a fixed table so the
/// stats stay `Copy`; a name past the table's room is dropped.
#[derive(Clone, Copy, Debug)]
pub struct PackLaps {
    names: [&'static str; PackLaps::ROOM],
    ms: [f64; PackLaps::ROOM],
    len: usize,
}

impl Default for PackLaps {
    fn default() -> PackLaps {
        PackLaps { names: [""; PackLaps::ROOM], ms: [0.0; PackLaps::ROOM], len: 0 }
    }
}

impl PackLaps {
    const ROOM: usize = 128;

    /// Add one pack's phases.
    pub fn add(&mut self, phases: &[(&'static str, f64)]) {
        for &(name, ms) in phases {
            match self.names[..self.len].iter().position(|n| *n == name) {
                Some(k) => self.ms[k] += ms,
                None if self.len < PackLaps::ROOM => {
                    self.names[self.len] = name;
                    self.ms[self.len] = ms;
                    self.len += 1;
                }
                None => {}
            }
        }
    }

    /// Every phase so far and its cumulative ms (or count).
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, f64)> + '_ {
        self.names[..self.len].iter().copied().zip(self.ms[..self.len].iter().copied())
    }
}

/// The passes [`HostedStats::passes`] sums. `fixed_*`: `gpu_split` (uploads, world, present),
/// then the walk, the plants, the span from the walk's end to the figures' end (plants and
/// figures) and the weather. `free_*`: the render core's passes (primary, of it raster/shade/
/// extra on the mesh path, water, flag, refine, plants, figures, atmos, particles, bloom,
/// resolve) and the particles' CPU preparation and upload. APP-PERF-4K: then the fixed view's
/// sky and sun, its figures alone and its bloom. FREE-WATER: then the free water's parts: its
/// build, its raster alone, its every-pixel shade (with the copies of the core's images) and
/// its pass over the listed pixels (their sum is `free_water`).
pub const PASS_NAMES: [&str; 31] = [
    "fixed_upload", "fixed_world", "fixed_present", "fixed_walk", "fixed_plants", "fixed_after_walk",
    "fixed_weather", "free_primary", "free_raster", "free_shade", "free_extra", "free_water", "free_flag",
    "free_refine", "free_plants", "free_figures", "free_atmos", "free_particles", "free_bloom",
    "free_resolve", "free_particle_prep_cpu", "free_particle_upload_cpu", "fixed_sky_sun", "fixed_figures",
    "fixed_bloom", "free_water_build", "free_water_raster", "free_water_shade", "free_water_extra",
    "free_figure_cube_sun", "free_pre",
];

/// STEP4-MEASURE: [`HostedStats::plant_passes`]' names: of `free_plants`, the visibility pass
/// (its GPU cull inside), and the shade's plan, jobs and full-screen shade (0 where a part did
/// not run). `free_plant_cull` is a part of `free_plant_vis`: the other four add up to
/// `free_plants`; leave the cull out of any sum.
pub const PLANT_PASS_NAMES: [&str; 9] = ["free_plant_vis", "free_plant_cull", "free_plant_plan", "free_plant_jobs", "free_plant_shade",
    "sun_terrain", "sun_plants", "sun_figures", "sun_depth_copy"];

/// What the free camera's cursor is over ([`Hosted::free_pick`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreePick {
    /// The cursor, picture pixels.
    pub at: (u32, u32),
    /// The surface under it (`None`: sky).
    pub hit: Option<SurfaceHit>,
    /// The animal under it, or the nearest within the pick radius in front of the surface.
    pub animal: Option<u64>,
    /// PICK-STAND: the flora stand whose drawn cell the surface is (a stamped plant cell:
    /// trunk, crown, a model's voxel), read from the packer's own stand-owner grid at that
    /// cell; `None` for terrain, sky, an animal, a ground mark, a log or a vine.
    pub stand: Option<u64>,
    /// The camera and picture size of the frame the pick was read from, and that frame's tag
    /// in the free camera's flight (it is handed over with or before the pick).
    pub cam: CoreCamera,
    pub size: (u32, u32),
    pub tag: u64,
}

impl FreePick {
    /// The support face and species of a picked ground-cover tuft. The hit cell
    /// itself can be elsewhere in the tuft's model.
    pub fn groundcover(&self) -> Option<(cubarium_voxel_flora::Site, cubarium_voxel_flora::Species)> {
        crate::voxel::tufts::tuft_site_species(self.stand?)
    }

    /// ORBIT-PIVOT: what this pick names as the pivot of an orbit drag pressed at picture pixel
    /// `at`: `Some(Some(p))` the surface point under it, `Some(None)` sky, and `None` when the
    /// pick is of another pixel (more than [`free_cam::PIVOT_SLOP_PX`] away), so says nothing.
    pub fn pivot_for(&self, at: (u32, u32)) -> Option<Option<[f32; 3]>> {
        let slop = free_cam::PIVOT_SLOP_PX;
        if self.at.0.abs_diff(at.0) > slop || self.at.1.abs_diff(at.1) > slop {
            return None;
        }
        Some(self.surface_point())
    }

    fn surface_point(&self) -> Option<[f32; 3]> {
        self.hit.and_then(|h| free_cam::surface_point(&self.cam, self.size, self.at, h.depth))
    }
}

/// ORBIT-PIVOT: an orbit drag pressed where the newest pick was not yet read: the press pixel,
/// when, and the turn held back until a pick there names the pivot.
#[derive(Clone, Copy, Debug)]
struct GrabWait {
    at: (u32, u32),
    since: Instant,
    owed: (f32, f32),
}

/// **How a still world (a new-world preview) is lit**: a renderer option a lighting
/// setting can switch ([`Hosted::set_still_lighting`]). Both draw the first picture with
/// the fast tier: only the pipelines a still terrain draws with, under open sky, at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StillLighting {
    /// The fast tier alone: the first picture is the last (no sky-occlusion bake, no light
    /// shafts).
    Fast,
    /// The fast tier, then the exact sky plane and shafts baked in turn behind other
    /// previews' and eased in over `[light] sky_fade_s`.
    #[default]
    Refined,
}

struct Clock {
    tick: u64,
    at: Instant,
    /// Ticks a second at the run's speed.
    tps: f64,
    /// Ticks the last step moved: how far the clock may run ahead of the packed tick.
    ahead: f64,
    paused: bool,
    /// The last time drawn, so a pause holds it and the clock never runs backwards.
    drawn: f64,
}

impl Clock {
    fn still(tick: u64) -> Clock {
        Clock { tick, at: Instant::now(), tps: 0.0, ahead: 0.0, paused: true, drawn: tick as f64 }
    }

    /// The frame's time in ticks, now.
    fn now(&mut self) -> f64 {
        if !self.paused {
            let run = (self.at.elapsed().as_secs_f64() * self.tps).min(self.ahead.max(1.0) - 1e-6);
            self.drawn = self.drawn.max(self.tick as f64 + run.max(0.0));
        }
        self.drawn
    }
}

#[derive(Clone, Copy)]
struct Camera { zoom: f32, center: [f32; 2], screen: (u32, u32) }

/// The fixed view's elevation, degrees below the horizon: its view ray falls `rise` px for
/// every `s` px across a voxel of depth. The free camera's first tilt, and the locked sides'
/// (APP-LOCKED-ORTHO).
fn today_elevation(ov: &Projection) -> f32 {
    (ov.rise as f32).atan2(ov.s.max(1) as f32).to_degrees()
}

// Preserve the original overview, including cover/auto sizing. Detail multiplies
// both projection axes by the same integer; 64 is a detail ceiling, not an overview cap.
fn detail_factor(base_s: u32, zoom: f32) -> u32 {
    [4, (64 / base_s.max(1)).clamp(1, 4), 2, 1].into_iter().find(|&f| f as f32 <= zoom + 0.001 && (f == 1 || base_s * f <= 64)).unwrap_or(1)
}

/// A detail tier covers the fitted screen at its entry zoom. One voxel of pad
/// absorbs the centered whole-voxel vertical snap and fractional panning.
fn detail_projection(overview: Projection, factor: u32, screen: (u32, u32)) -> Result<(Projection, Projection)> {
    let mut full = overview;
    full.s *= factor;
    full.rise *= factor;
    full.base *= factor as i32;
    full.raster_w = u16::try_from(u32::from(full.raster_w) * factor)?;
    full.raster_h = u16::try_from(u32::from(full.raster_h) * factor)?;
    let mut target = full;
    if factor > 1 {
        let (w, h) = (screen.0.max(1), screen.1.max(1));
        let step = (f64::from(overview.raster_w) / f64::from(w))
            .max(f64::from(overview.raster_h) / f64::from(h));
        let pad = full.s;
        target.raster_w = ((f64::from(w) * step).ceil() as u32 + pad).min(u32::from(full.raster_w)) as u16;
        target.raster_h = ((f64::from(h) * step).ceil() as u32 + pad).min(u32::from(full.raster_h)) as u16;
    }
    Ok((full, target))
}

fn detail_origin(center: [f32; 2], factor: u32, raster_w: u32, raster_h: u32, s: u32) -> (i32, i32) {
    let f = factor as f32;
    let x = (center[0] * f - raster_w as f32 * 0.5).floor() as i32;
    // set_view_y floors to a whole voxel; offset by half a voxel so the
    // remaining displacement is centered inside the crop's one-voxel pad.
    let y = (center[1] * f - (raster_h as f32 - s as f32) * 0.5).floor() as i32;
    (x, y)
}

struct Controls {
    plan: PlanView,
    view_x: i32,
    camera: Option<Camera>,
    highlight: Option<u64>,
    /// The animals' live settings asked for ([`Hosted::set_figure_motion`]); `None`: the
    /// config's.
    motion: Option<FigureMotion>,
    /// The settings the newest frame's animals were drawn with; `None` before one, or with
    /// stamped animals.
    drawn: Option<FigureMotion>,
    /// The free camera, while it is on.
    free: Option<FreeState>,
    /// The particle level a viewer picked ([`Hosted::set_particle_level`]); `None`: the
    /// config's `[particles]` as they are.
    particles: Option<ParticleLevel>,
    fine: Option<bool>,
    /// The fine models' detail a viewer picked ([`Hosted::set_fine_detail`]).
    fine_detail: Option<crate::voxel::FineDetail>,
    vine_fine: bool,
    sun_shadows: cubarium_voxel::registry::SunShadows,
    antialiasing: cubarium_voxel::registry::Antialiasing,
    render_ratio: f32,
    /// FSR-PORT: what resolves Smooth's frames ([`Hosted::set_smooth_resolve`]; the config's
    /// `light.smooth_resolve` to begin with).
    smooth_resolve: cubarium_voxel::registry::SmoothResolve,
    /// PLANT-MV: what FSR's motion vectors hold ([`Hosted::set_fsr_motion`]; the config's
    /// `light.fsr_motion` to begin with).
    fsr_motion: cubarium_voxel::registry::FsrMotion,
    /// How rigged fine animals draw, as a viewer picked ([`Hosted::set_fine_animal_draw`]).
    fine_draw: Option<crate::voxel::FineAnimalDraw>,
    /// MODELS-WORLD: the buildings' settings as the dev menu left them
    /// ([`Hosted::set_building_model`]); `None`: the config's.
    buildings: Option<crate::voxel::buildings::BuildingsConfig>,
    /// HDR-OUTPUT: display output format and HDR tone step (off by default).
    hdr: cubarium_gpu::wgpu_backend::render_core::hdr::HdrOutput,
    /// FAR-LOOKS: optional override for `[render.meadow] cover_far_px`.
    cover_far_px: Option<f32>,
    /// FAR-LOOKS: how fine models and animals query direct sun under traced shadows.
    fine_sun: cubarium_voxel::registry::FineSun,
    /// CAM-POSE: the pose the next world installed opens at ([`Hosted::free_open_at`]).
    opening: Option<Opening>,
}

/// CAM-POSE: a loaded world's saved orbit pose, for the first world installed after it was
/// asked (`after`: the renderer's generation then): that world's free camera is framed at it.
#[derive(Clone, Copy, Debug)]
struct Opening {
    after: u64,
    pose: OrbitPose,
}

#[derive(Clone, Copy, Debug)]
struct FreeState {
    /// `None` until the presenter frames it from today's view.
    rig: Option<FreeRig>,
    size: (u32, u32),
    look: CoreLook,
    perspective: bool,
    /// The cursor, picture pixels, and the pick radius round it, pixels.
    pointer: Option<(u32, u32, f32)>,
    follow: Option<u64>,
    /// SENSOR: the animal picked on the drone's screen ([`Hosted::free_sensor_pick`]).
    sensor_pick: Option<u64>,
    last: Option<Instant>,
    /// How the drawn camera keeps its eye above the terrain (a study choice,
    /// [`free_cam::COLLIDE`]).
    collide: Collide,
    /// Read each frame back synchronously instead of through the ring (the fallback).
    sync: bool,
    /// FREE-CAM-OOM: the picture's size as last drawn (`size`, or smaller while the free
    /// camera's fit draws it smaller): what the app's picture pixels are.
    drawn: (u32, u32),
    /// APP-LOCKED-ORTHO: the view is asked locked ([`free_cam::Locked`]); a rig framed afresh
    /// starts locked then.
    locked: bool,
    /// The fixed view's elevation, degrees (`atan2(rise, s)` of the world drawn), which the
    /// locked sides look down at; set by the presenter.
    elevation_deg: f32,
    /// ORBIT-PIVOT: an orbit drag still waiting for the pick at its press pixel.
    grab: Option<GrabWait>,
    /// ZOOM-LATCH: the nearest zoom the last wheel notch's anchor allowed, while that notch
    /// moved the focus onto the ground it aimed at ([`Hosted::free_wheel_zoom`]); a held
    /// notch ([`Hosted::free_wheel_zoom_held`]) zooms on about the same point. `None`:
    /// the last notch zoomed about the focus as it was (sky, following, locked, orthographic).
    wheel_hold: Option<f32>,
}

impl FreeState {
    /// The free camera as it is first asked for, at picture `size`: framed by the presenter
    /// from today's view, with the free-camera look resolved from `[water]`.
    fn fresh(size: (u32, u32), look: CoreLook) -> FreeState {
        FreeState {
            rig: None,
            size,
            // MESH-GLYPHS: the mesh primary at 4x (`free_edit_look` switches back to
            // Ray), APP-FRAME's falling-water sheet (`free_cam::app_look`).
            look,
            perspective: true,
            pointer: None,
            follow: None,
            sensor_pick: None,
            last: None,
            collide: free_cam::COLLIDE,
            sync: false,
            drawn: size,
            locked: false,
            elevation_deg: 30.0,
            grab: None,
            wheel_hold: None,
        }
    }
}

/// What a free frame in flight hands over with its picture.
struct FreeMeta {
    tag: u64,
    frame: HostedFrame,
    cam: CoreCamera,
    size: (u32, u32),
    look: CoreLook,
}

/// The renderer for one world, and its read-back ring. The ring is declared first so it
/// is dropped first: it waits for its frames, then the sink frees the device.
struct SinkState {
    poses: animal_poses::Playback,
    // Cell prefixes staged on the CPU and submitted to the shared model buffer.
    models_staged: usize,
    models_submitted: usize,
    warm_ticket: Ticket,
    ring: Option<ReadbackRing>,
    sink: VoxelGpuSink<Offscreen>,
    generation: u64,
    /// The lit tier's sky plane has arrived (or the flat tier, which has none): frames may
    /// be shown.
    ready: bool,
    /// The content version last submitted.
    drawn_version: Option<u64>,
    /// The key of a current free draw. Pending work can invalidate it while a completed
    /// frame of this world still exists.
    free_drawn: Option<(CoreCamera, (u32, u32), CoreLook, u64, u64, (bool, crate::voxel::FineDetail, crate::voxel::FineAnimalDraw, u64), (Option<u64>, Option<FigureMotion>))>,
    /// VRAM-FIT: the fit's step the last free frame was drawn at: another step draws again
    /// (a plant step changes the picture at the same size).
    free_fit_drawn: Option<free_cam::FitStep>,
    /// DRONE-THIRD: the revision of the drone's face this world's sink holds.
    drone_face_seen: u64,
    /// The look handed over with the latest completed free frame of this world.
    last_free_look: Option<CoreLook>,
    plan_revision: u64,
    /// MODELS-WORLD: the standing buildings' revision last handed to the sink.
    standing_seen: u64,
    free_uploaded: Option<u64>,
    /// The cursor last handled (`Some(pointer)`, with or without a hit).
    free_picked: Option<Option<(u32, u32, f32)>>,
    /// The free camera's frames in flight (APP-FRAME).
    free_flight: FreeFlight<FreeMeta>,
    /// FREE-CAM-OOM: the free camera has drawn (or tried to) since it was last put away.
    free_held: bool,
    /// FIGURE-PICK: the figures each free frame drew, by its tag, newest last
    /// ([`FREE_FIGURES`] of them): a pick names the figure its frame drew at the pixel.
    free_plants: VecDeque<(u64, cubarium_gpu::wgpu_backend::life_feed::PlantPickMap)>,
    free_figures: VecDeque<(u64, Arc<FigurePick>)>,
    /// `(tag, view_x, tick)` of the frames in flight.
    flight: VecDeque<(u64, HostedFrame)>,
    /// RB-UNTANGLE-4: the first fixed-view frame recorded with the renderer's volume complete
    /// (`u64::MAX`: none yet). Frames before it (a fresh renderer's, its whole volume still
    /// going up in slices) are never handed over: the last picture stays shown.
    shown_from: u64,
    /// The highlight drawn: the animal and the pick map's version it was taken from.
    highlight_drawn: Option<(u64, u64)>,
    /// The projection it draws with, for the pick map.
    proj: Projection,
    overview: Projection,
    factor: u32,
    /// `CUBARIUM_RENDER_TIMING`'s name for this renderer, and which of its first frames
    /// (any, lit) have been handed over.
    trace: u64,
    traced: (bool, bool),
    /// A still world whose wait for its lighting gave up ([`STATIC_LIGHT_WAIT`]): every
    /// frame from now on is [`HostedFrame::settled`].
    gave_up: bool,
}

/// What delivery needs from the world while the sink prepares the next picture.
/// Lookups always use the completed frame's tag, even halfway through a new draw.
struct FreeHistory<'a> {
    generation: u64,
    figures: &'a VecDeque<(u64, Arc<FigurePick>)>,
    plants: &'a VecDeque<(u64, cubarium_gpu::wgpu_backend::life_feed::PlantPickMap)>,
    last_look: &'a mut Option<CoreLook>,
}

fn figures_for_frame(figures: &VecDeque<(u64, Arc<FigurePick>)>, tag: u64) -> Option<Arc<FigurePick>> {
    figures.iter().rev().find(|(t, _)| *t == tag).map(|(_, f)| f.clone())
}

impl SinkState {
    fn free_parts(&mut self) -> (&mut VoxelGpuSink<Offscreen>, &mut FreeFlight<FreeMeta>, FreeHistory<'_>) {
        let history = FreeHistory {
            generation: self.generation,
            figures: &self.free_figures,
            plants: &self.free_plants,
            last_look: &mut self.last_free_look,
        };
        (&mut self.sink, &mut self.free_flight, history)
    }

    #[cfg(test)]
    fn figures_at(&self, tag: u64) -> Option<Arc<FigurePick>> {
        figures_for_frame(&self.free_figures, tag)
    }
}

impl Drop for SinkState {
    fn drop(&mut self) {
        if let Some(ring) = &mut self.ring
            && let Err(error) = ring.drain_source(&self.sink.gpu, &mut self.sink.renderer, |_, _| {})
        {
            eprintln!("cubarium: hosted readback completion failed: {error:#}");
        }
        if let Err(error) = self.sink.free_drop(&mut self.free_flight) {
            eprintln!("cubarium: free camera readback completion failed: {error:#}");
        }
    }
}

/// Names renderers in the `CUBARIUM_RENDER_TIMING` log across every host in the process.
static TRACE_IDS: AtomicU64 = AtomicU64::new(0);

fn timing(what: std::fmt::Arguments<'_>) {
    super::super::pack_timer::render_timing(what);
}

// Safe wgpu resources are Send; installation hands them to the presenter under
// the state mutex. The live pack thread keeps separate CPU state.

struct Shared {
    warm_progress: Progress,
    warm_on_open: AtomicBool,
    /// VINE-ASIDE: the free camera's vine copies chosen on the lister
    /// ([`Hosted::free_set_vine_lists`]).
    vine_aside: AtomicBool,
    /// FINE-ASIDE: the free camera's fine static list made on the lister
    /// ([`Hosted::free_set_fine_lists`]).
    fine_aside: AtomicBool,
    /// ASIDE-STALL: what the presenter's passes did and waited for since the last picture
    /// began (the `free_submit` row's `pace_*` fields; written and read on the presenter).
    pace_meter: PaceMeter,
    options: HostedOptions,
    cfg: VoxelConfig,
    /// The live figure settings the environment named at startup.
    pins: EnvPins,
    sink: Mutex<Option<SinkState>>,
    mailbox: Mailbox<HostedFrame>,
    /// Spent frame buffers, for the next copy.
    spare: Mutex<Vec<Vec<u8>>>,
    clock: Mutex<Clock>,
    poses: Arc<Mutex<animal_poses::Pair>>,
    pose_worker: Mutex<Option<animal_poses::Worker>>,
    controls: Mutex<Controls>,
    pick: Mutex<Option<Arc<PickMap>>>,
    /// The figures of the newest frame drawn (the model pass, H2): what picking reads when
    /// animals are drawn as models.
    figures: Mutex<Option<Arc<FigurePick>>>,
    stats: Mutex<HostedStats>,
    error: Mutex<Option<String>>,
    /// VRAM-FIT-3: how often [`Shared::fail`] prints.
    fail_log: Mutex<FailLog>,
    /// VRAM-FIT: the free camera fit's log lines not yet taken by the app
    /// ([`Hosted::take_fit_notes`]).
    fit_notes: Mutex<Vec<String>>,
    /// BLANK-START: the presenter's wait for the render core ([`CoreWait`]).
    core_wait: Mutex<CoreWait>,
    /// LOAD-FAIL: what the player is told of the render core ([`Hosted::graphics`]).
    graphics: Mutex<Graphics>,
    generation: AtomicU64,
    baseline_s: std::sync::atomic::AtomicU32,
    quit: AtomicBool,
    /// [`HostedStats::unlit`].
    unlit: AtomicBool,
    /// The installed world's pack is dedicated to the render core ([`Hosted::free_only`]).
    world_core_only: AtomicBool,
    /// APP-LOCKED-ORTHO (Wrysk 2026-10-25: "the two render modes were the same for everything
    /// but the camera"): every world this renderer draws goes through the render core, as a
    /// torus does; the fixed view (the slab walk) is never drawn ([`Hosted::set_core_only`]).
    core_only: AtomicBool,
    /// [`StillLighting`] as a number (0 fast, 1 refined), read when a still world stages.
    still_lighting: std::sync::atomic::AtomicU8,
    /// The newest still world asked for: an older stager still opening its renderer
    /// installs nothing over it.
    still_asked: AtomicU64,
    /// How long a still world waits for its lighting ([`STATIC_LIGHT_WAIT`]; a test sets a
    /// shorter one).
    light_wait: Mutex<Duration>,
    /// The presenter, the pack thread, the still-world stagers and renderers being
    /// released: joined by [`Shared::shutdown`].
    threads: Mutex<Vec<JoinHandle<()>>>,
    /// The free camera's cursor pick, and the camera and size of its newest frame.
    free_pick: Mutex<Option<FreePick>>,
    plan_cells: Mutex<super::plan_cells::PlanCells>,
    /// RB-UNTANGLE-3 (Astra P2.6): bumped, under `free_pick`'s lock, by every write of a new
    /// pick (or none) into it: a plant pick's stand answer lands only in the very pick it was
    /// asked for, never a newer one of the same frame.
    pick_serial: AtomicU64,
    free_shown: Mutex<Option<(CoreCamera, (u32, u32))>>,
    /// DRONE-THIRD: the drone's face asked for ([`Hosted::set_drone_face`]): its revision and
    /// its RGBA8 pixels (`None`: clear); each world's sink takes each revision once.
    drone_face: Mutex<(u64, Option<Vec<u8>>)>,
    /// DRONE-THIRD: the newest free frame drew the drone.
    drone_shown: AtomicBool,
    /// HORIZON: the newest shown free frame's bend (its strength and play area; flat on a
    /// ring or a flat horizon): [`Shared::bend_for`] measures it from a camera's focus.
    free_bend: Mutex<Bend>,
    /// Delivered camera and raster size only when its centre texel has a surface.
    wheel_shown: Mutex<Option<(CoreCamera, (u32, u32))>>,
    /// CAM-COLLIDE: how far in front of that picture's eye its middle shows a plant or an
    /// animal (the render core's middle texel), voxels; `None`: terrain or nothing there.
    wheel_seen: Mutex<Option<f32>>,
    /// CAM-COLLIDE (a development hook for before-and-after captures): the wheel counts what
    /// `wheel_seen` names (`true`, the app's) or terrain alone, as before (`false`).
    wheel_sees: AtomicBool,
    /// The live world's snapshots, from the loop to the pack thread (H3).
    lane: PackLane<Box<PackSnapshot>>,
    /// The pack thread has been started.
    packing: AtomicBool,
    /// The render core's pipelines to compile on a thread of their own (RCG-WARM): claimed
    /// by the presenter ([`warm::claim_core`]), started by its loop.
    core_job: Mutex<Option<CoreJob>>,
    /// FRAME-HANDOFF: where frames go instead of being read back ([`Hosted::set_handoff`]).
    handoff: Mutex<Option<Arc<dyn cubarium_gpu::handoff::FrameHandoff>>>,
    /// RB-UNTANGLE: the live world's pack-side state, the pack thread's alone (the presenter
    /// only tries it, never waits, for a pick's stand), and the slot its packets wait in for
    /// the presenter ([`super::prepared`]).
    pack_side: Mutex<Option<PackSide>>,
    handover: Handover,
    /// What the pack reads of the presenter each pack: the frame clock, the light shafts.
    prep_ctx: Mutex<PrepCtx>,
    /// The projection the pick map is drawn in (the presenter's; the pack publishes the map).
    pick_proj: Mutex<Option<Projection>>,
    /// A plant pick whose stand waits for the pack thread (RB-UNTANGLE-2: asked after the
    /// pick is published; answered by the pack thread or the presenter's next pass).
    stand_ask: StandAsk,
    /// The renderer's store lost its planes (a new renderer): the pack sends them all again.
    resend_planes: AtomicBool,
    /// STEP4-MEASURE: a tool asked for one counted free frame ([`Hosted::free_count_next`]),
    /// and the counts of the last one ([`Hosted::free_take_counts`]). Nothing is counted,
    /// read or kept while no one asks.
    count_ask: std::sync::atomic::AtomicU8,
    /// TRI-WHY: counted frames read whose fine census lacked the static list (made on the
    /// lister before the census was asked); the count waits for a whole one, at most
    /// [`CENSUS_WAITS`] frames.
    census_waits: std::sync::atomic::AtomicU32,
    counts: Mutex<Option<cubarium_gpu::wgpu_backend::render_core::WorkCounts>>,
    /// PRESENT-PACE: what the presenter sleeps on between passes when no frame of its own is
    /// on the GPU: rung by the handoff when a slot comes free, and by a shutdown.
    bell: Arc<cubarium_gpu::handoff::Bell>,
    /// DEV-ROWS: the presentation config as the dev panel has changed it this run
    /// ([`Hosted::set_option`]); the free camera's look and every world opened from now on
    /// read it (`cfg` is the file's, overlaid as it was when this renderer started).
    /// `None` until the panel has set an option: `cfg` is in force.
    live: Mutex<Option<VoxelConfig>>,
    /// SENSOR: the drone sensor view's `[sensor]` in force (`cfg`'s, or the dev panel's of
    /// this run); the presenter reads it every picture.
    sensor: Mutex<crate::voxel::sensor_view::SensorConfig>,
    /// The voxel size (m) of the world last opened: the horizon's metres become voxels of the
    /// world on screen, not of the presentation config's own `[world]`.
    shown_voxel_m: Mutex<Option<f64>>,
    /// DEV-ROWS: the most pictures a second (`f64` bits), [`HostedOptions::fps`] until
    /// [`Hosted::set_fps_cap`]; the presenter takes a change on its next pass.
    fps_cap: AtomicU64,
    #[cfg(test)]
    wait_probe: Mutex<Option<present_pace_independent::WaitProbe>>,
}

/// PRESENT-PACE: what one presenter pass did: what it did with a due picture (`None`: no
/// world, or not due) and the oldest frame it has in flight (its tag and submission, on its
/// device), which the presenter waits on.
#[derive(Default)]
struct Pass {
    camera: Option<(u64, bool)>,
    tried: Option<pace::Try>,
    oldest: Option<(u64, wgpu::SubmissionIndex, Arc<cubarium_gpu::Gpu>)>,
}

/// A device, a world layout and the effect switches to compile the render core for.
type CoreJob = (Arc<cubarium_gpu::Gpu>, wgpu::BindGroupLayout, cubarium_gpu::voxel::VoxelParams);

#[repr(u8)]
enum CountAsk {
    None,
    Next,
    Still,
    /// TRI-WHY: the next frame, with the fine lists' census ([`Hosted::free_count_census`]).
    Census,
}

/// VRAM-FIT-3: the shortest time between two of the renderer's error lines.
const FAIL_LOG_EVERY: Duration = Duration::from_secs(10);

/// VRAM-FIT-3: **the renderer's error lines, bounded.** The first error is printed at once;
/// those that follow within [`FAIL_LOG_EVERY`] of the last line printed are only counted, and
/// the first after it is printed with that count. An error every pass, for good, prints a line
/// every ten seconds, never one a frame.
#[derive(Debug, Default)]
struct FailLog {
    /// When the last line was printed.
    printed: Option<Instant>,
    /// Errors since then not printed.
    held: u64,
}

impl FailLog {
    /// The line to print for `text` at `now` (`None`: counted, not printed).
    fn note(&mut self, text: &str, now: Instant) -> Option<String> {
        if self.printed.is_some_and(|t| now.saturating_duration_since(t) < FAIL_LOG_EVERY) {
            self.held += 1;
            return None;
        }
        let line = match std::mem::take(&mut self.held) {
            0 => text.to_string(),
            n => format!("{text} (and {n} more renderer errors since the last line)"),
        };
        self.printed = Some(now);
        Some(line)
    }
}

/// BLANK-START: the first line of a wait for the render core, after this long.
const CORE_WAIT_NOTE: Duration = Duration::from_secs(30);
/// BLANK-START: then a line this often while it lasts.
const CORE_WAIT_AGAIN: Duration = Duration::from_secs(60);

/// BLANK-START: **how long the presenter has wanted the render core and not had it**, for the
/// app's log: nothing for a wait under [`CORE_WAIT_NOTE`] (a warm start), then a line with
/// the reason and every [`CORE_WAIT_AGAIN`] another, and one when the core comes after a wait
/// that was told. Never a line a frame.
#[derive(Debug, Default)]
struct CoreWait {
    since: Option<Instant>,
    noted: Option<Instant>,
}

impl CoreWait {
    /// Still waiting at `now`, for `reason`: the line to log, if one is due.
    fn waiting(&mut self, now: Instant, reason: &str) -> Option<String> {
        let since = *self.since.get_or_insert(now);
        let waited = now.saturating_duration_since(since);
        if waited < CORE_WAIT_NOTE || self.noted.is_some_and(|t| now.saturating_duration_since(t) < CORE_WAIT_AGAIN) {
            return None;
        }
        self.noted = Some(now);
        Some(format!(
            "render core: the world has waited {:.0} s for its render core's pipelines, nothing drawn meanwhile: {reason}",
            waited.as_secs_f64()
        ))
    }

    /// Not (or no longer) waiting at `now`: the line to log when a told wait ended.
    fn have(&mut self, now: Instant) -> Option<String> {
        let since = self.since.take()?;
        self.noted.take()?;
        Some(format!("render core: ready after {:.0} s of waiting; the world is drawn", now.saturating_duration_since(since).as_secs_f64()))
    }
}

/// LOAD-FAIL: **where the graphics a world waits on stand, for the player**: the shell shows a
/// failure on its loading screen (or in a notice once that is gone), and a slow build with how
/// long it has taken. Only while the world is drawn through the render core and has no core
/// yet; otherwise [`GraphicsState::Idle`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GraphicsState {
    /// Nothing to say: the core is drawn, ready, or not wanted (the fixed view).
    #[default]
    Idle,
    /// The world waits on its render core's pipelines being compiled (or claimed).
    Building,
    /// Its render core build failed; [`Graphics::reason`] says why.
    Failed,
}

/// LOAD-FAIL: [`GraphicsState`] with how long the world has waited and, when failed, why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graphics {
    pub state: GraphicsState,
    /// Seconds since the world began waiting for its render core (0 when idle).
    pub waited_s: f32,
    /// The renderer's error, one line (empty unless failed).
    pub reason: String,
    since: Option<Instant>,
}

impl Graphics {
    /// The presenter's reading at `now`: `core` as [`warm::core_for`] gave it (None: the core
    /// is built), `free_asked` whether the world is drawn through it, `failure` the failed
    /// build's reason ([`warm::core_failure`]).
    fn observe(&mut self, now: Instant, free_asked: bool, core: Option<&CoreWarm>, failure: impl FnOnce() -> Option<String>) {
        let (state, reason) = match core {
            Some(CoreWarm::Building | CoreWarm::Missing) if free_asked => (GraphicsState::Building, String::new()),
            // A renderer that can't have a core (not the lit tier) has no failed build: no reason.
            Some(CoreWarm::Failed) if free_asked => match failure() {
                Some(why) => (GraphicsState::Failed, why),
                None => (GraphicsState::Idle, String::new()),
            },
            _ => (GraphicsState::Idle, String::new()),
        };
        if state == GraphicsState::Idle {
            *self = Graphics::default();
            return;
        }
        let since = *self.since.get_or_insert(now);
        self.state = state;
        self.reason = reason;
        self.waited_s = now.saturating_duration_since(since).as_secs_f32();
    }
}

impl Shared {
    /// HORIZON: the bend of the newest shown free frame measured from `cam`'s focus: how the
    /// land is drawn under that camera ([`Bend::bent`] world to drawn, [`Bend::unbent`] back).
    fn bend_for(&self, cam: &CoreCamera) -> Bend {
        self.free_bend.lock().map_or(Bend::default(), |b| b.centred([cam.focus[0], cam.focus[2]]))
    }

    fn fail(&self, e: anyhow::Error) {
        let text = format!("{e:#}");
        // VRAM-FIT-3: an error that persists (the presenter fails every pass) is printed
        // once, then at most once every [`FAIL_LOG_EVERY`] with how many came between.
        let line = self.fail_log.lock().unwrap_or_else(|e| e.into_inner()).note(&text, Instant::now());
        if let Some(line) = line {
            eprintln!("cubarium hosted renderer: {line}");
        }
        if let Ok(mut s) = self.error.lock() {
            *s = Some(text);
        }
    }

    /// DEV-ROWS: the presentation config in force: the dev panel's of this run once it has set
    /// an option, else `cfg`.
    fn live_cfg(&self) -> VoxelConfig {
        self.live.lock().ok().and_then(|l| l.clone()).unwrap_or_else(|| self.cfg.clone())
    }

    /// The renderer for a world of `world`'s shape: a live world's, or a still world's
    /// lit as `still` says.
    fn open(&self, world: &cubarium_voxel::Config, still: Option<StillLighting>, ticket: Ticket) -> Result<(VoxelGpuSink<Offscreen>, Projection)> {
        let started = Instant::now();
        let key = warm::key_of(&self.options.config, &self.options.root);
        // Resolve once so the warm-up and the open see the same dev-panel edits.
        let mut cfg = self.live_cfg();
        // A load already queued at startup installs here before we load models. Give the
        // worker the topology before it can claim either core. A preview has no preference.
        if self.warm_on_open.swap(false, Ordering::Relaxed) {
            let first = still.is_none().then_some(world.wrap().wrap_z);
            warm::start_with_hint(key.clone(), &cfg, self.options.screen, first);
        }
        cfg.sim.world = world.clone();
        if let Ok(mut v) = self.shown_voxel_m.lock() {
            *v = Some(world.voxel_m);
        }
        // A free camera already on (from an earlier world) takes the new world's voxels too.
        let horizon = crate::sink::gpu::voxel::horizon_of(&cfg.light, world.voxel_m);
        if let Ok(mut c) = self.controls.lock() {
            if let Some(fs) = c.free.as_mut() {
                fs.look.horizon = horizon;
            }
            if let Some(enabled) = c.fine {
                cfg.render.fine.enabled = enabled;
            }
        }
        if cfg.px_per_voxel == PX_AUTO {
            cfg.px_per_voxel = cover_px_per_voxel(cfg.tilt_degrees, cfg.raster_height, world, self.options.screen);
        }
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, world)?;
        super::check(proj)?;
        let models = load_models(&cfg);
        self.warm_progress.complete(ticket, Stage::Models);
        let model_time = started.elapsed();
        let fade = cfg.light.sky_fade_s;
        let options = match still {
            None => OffscreenOptions { pipelines: Pipelines::All, sky: SkyBake::Now, sky_fade_s: fade },
            Some(StillLighting::Refined) => {
                OffscreenOptions { pipelines: Pipelines::Still, sky: SkyBake::Queued, sky_fade_s: fade }
            }
            Some(StillLighting::Fast) => {
                OffscreenOptions { pipelines: Pipelines::Still, sky: SkyBake::Never, sky_fade_s: 0.0 }
            }
        };
        // Opened while the background warm-up compiles: wait for the phase this renderer
        // needs rather than compile a second copy beside it (`super::warm`).
        let (sink, assets) = super::fine_load::beside_open(&cfg, still.is_none(), || {
            super::warm::wait_observed(&key, options.pipelines, world.wrap().wrap_z, || self.quit.load(Ordering::SeqCst), |terrain, all| {
                if terrain { self.warm_progress.complete(ticket, Stage::Terrain); }
                if all || still.is_some() { self.warm_progress.complete(ticket, Stage::Plants); }
            });
            VoxelGpuSink::offscreen_with(&cfg, proj, models, options)
        });
        let mut sink = sink?;
        sink.fine_assets = assets;
        // The app and explicitly core-only captures, torus worlds and the live GPU feed
        // can use plain vine cells. Shared sinks deliberately keep tile packing when the
        // atlas is enabled: the fixed view draws those tiles and the free camera skips them.
        if world.wrap().wrap_z || self.core_only.load(Ordering::SeqCst) {
            sink.pack_core_vines();
        }
        // A missing/failed background warm-up compiled on this worker instead.
        self.warm_progress.complete(ticket, Stage::Terrain);
        self.warm_progress.complete(ticket, Stage::Plants);
        timing(format_args!("opened: models {:.0} ms, sink {:.0} ms", model_time.as_secs_f64() * 1e3, (started.elapsed() - model_time).as_secs_f64() * 1e3));
        Ok((sink, proj))
    }

    /// Install a renderer for a world just staged into it. Returns its generation.
    fn install(&self, sink: VoxelGpuSink<Offscreen>, proj: Projection, ready: bool, ticket: Ticket) -> Result<u64> {
        self.install_with_poses(sink, proj, ready, ticket, None)
    }

    fn install_with_poses(&self, sink: VoxelGpuSink<Offscreen>, proj: Projection, ready: bool, ticket: Ticket, initial: Option<animal_poses::Sample>) -> Result<u64> {
        // The fixed view's read-back ring, for a world that has one: not a torus, nor any world
        // of a renderer drawing through the render core only (made lazily if it is asked).
        // RF-SWITCH 4a: nor a live world on the GPU world (the render feed): drawn through the
        // core only, its plants the colour table's.
        let world_core_only = sink.core_vines();
        let ring = if world_core_only || sink.renderer.params().wrap_z || self.core_only.load(Ordering::SeqCst) || sink.feeds() {
            None
        } else {
            Some(ReadbackRing::new(&sink.gpu, sink.renderer.raster_size(), RING)?)
        };
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.baseline_s.store(proj.s, Ordering::SeqCst);
        let sink_complete = sink.renderer.front_complete() || sink.split().is_none();
        let trace = TRACE_IDS.fetch_add(1, Ordering::Relaxed) + 1;
        timing(format_args!("r{trace} installed ({}x{} raster, lighting pending {})", proj.raster_w, proj.raster_h, sink.light_pending()));
        self.warm_progress.complete(ticket, Stage::World);
        let state = SinkState {
            poses: Default::default(),
            models_staged: 0,
            models_submitted: 0,
            warm_ticket: ticket,
            trace,
            traced: (false, false),
            gave_up: false,
            ring,
            sink,
            generation,
            ready,
            drawn_version: None,
            free_drawn: None,
            free_fit_drawn: None,
            drone_face_seen: 0,
            last_free_look: None,
            plan_revision: 0,
            standing_seen: 0,
            free_uploaded: None,
            free_picked: None,
            free_flight: FreeFlight::default(),
            free_held: false,
            free_figures: VecDeque::new(),
            free_plants: VecDeque::new(),
            flight: VecDeque::new(),
            shown_from: if sink_complete { 0 } else { u64::MAX },
            highlight_drawn: None,
            proj,
            overview: proj,
            factor: 1,
        };
        // A new world is framed afresh by the free camera.
        if let Ok(mut c) = self.controls.lock()
            && let Some(fs) = c.free.as_mut()
        {
            if fs.look.temporal.is_some() { fs.look.camera_epoch = fs.look.camera_epoch.wrapping_add(1); }
            fs.rig = None;
            fs.follow = None;
        }
        // The old renderer goes outside the lock: dropping it waits for its GPU. A renderer
        // shut down ([`Shared::shutdown`]) takes no new one: checked under the lock its
        // release takes, so none is left behind.
        let old = self.sink.lock().map(|mut s| {
            if self.quit.load(Ordering::SeqCst) {
                Some(state)
            } else {
                // RB-UNTANGLE-4 (Astra P2.6): a new world: no pick of the old one stays, nor its
                // serial (an answer still in flight lands nowhere), nor its question.
                // RB-UNTANGLE-5 (Astra P2): cleared under the sink's lock, in the swap: an old
                // world's presenter pass publishes its picks under this lock too, so none can
                // land after the clear (every later pass draws the new world).
                if let Ok(mut p) = self.free_pick.lock() {
                    *p = None;
                    self.pick_serial.fetch_add(1, Ordering::SeqCst);
                }
                self.stand_ask.clear();
                *self.figures.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.poses.lock().unwrap_or_else(|e| e.into_inner()).reset(generation, initial);
                self.plan_cells.lock().unwrap_or_else(|e| e.into_inner()).install(generation);
                self.world_core_only.store(world_core_only, Ordering::SeqCst);
                s.replace(state)
            }
        });
        drop(old);
        Ok(generation)
    }

    /// Stop every thread of this renderer and free it: the presenter and any still-world
    /// stager are told to quit, woken and joined, then the GPU renderer (with its sky-plane
    /// and sun-visibility workers, which join their own threads) is dropped. Idempotent;
    /// called from [`Hosted`]'s drop and from [`HostedStop::shutdown`]. Never from one of
    /// those threads.
    fn shutdown(&self) {
        self.quit.store(true, Ordering::SeqCst);
        // A stager waiting for its turn looks at its quit flag now, not at its next slice;
        // so does the pack thread waiting for a snapshot (one mid-pack finishes it first).
        STAGE_TURNS.wake();
        self.lane.quit();
        // PRESENT-PACE: the presenter sleeping on the bell looks at the flag now; one in its
        // GPU wait looks within a period.
        self.bell.ring();
        self.pose_worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        let threads = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for t in &threads {
            t.thread().unpark();
        }
        for t in threads {
            let _ = t.join();
        }
        // A core build claimed but never started (the presenter quit first) is given up,
        // or its world layout would stay `Building` for the rest of the process.
        if let Some((_, layout, params)) = self.core_job.lock().ok().and_then(|mut j| j.take()) {
            warm::release_core(&layout, &params);
        }
        let old = self.sink.lock().ok().and_then(|mut s| s.take());
        drop(old);
        self.poses.lock().unwrap_or_else(|e| e.into_inner()).reset(0, None);
        *self.figures.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let side = self.pack_side.lock().ok().and_then(|mut s| s.take());
        drop(side);
    }

    /// Publish the pick map of the pack just staged.
    fn publish_pick(&self, sink: &VoxelGpuSink<Offscreen>, proj: &Projection, solid: Arc<Vec<u64>>) {
        self.publish_pick_cells(&sink.packer.animals.owned_cells(), proj, sink.renderer.params().wrap_z, solid);
    }

    fn publish_pick_cells(&self, cells: &[((u32, u32, u32), u64)], proj: &Projection, wrap_z: bool, solid: Arc<Vec<u64>>) {
        let version = self.pick.lock().ok().and_then(|p| p.as_ref().map(|m| m.version)).unwrap_or(0) + 1;
        let map = PickMap::new(proj, solid, cells, version).wrapping_z(wrap_z);
        if let Ok(mut p) = self.pick.lock() {
            *p = Some(Arc::new(map));
        }
    }

    /// Prepare one snapshot of the live world on the pack thread (RB-UNTANGLE): the pack
    /// works on its own state ([`PackSide`]) and publishes a packet the presenter adopts at its
    /// next frame; it never takes the renderer's lock. Publishes the pick map from the pack's
    /// own animals. `solid` caches the solid bits by world generation and terrain version.
    fn pack_snapshot(&self, snap: &mut PackSnapshot, solid: &mut Option<(u64, u64, Arc<Vec<u64>>)>) -> Packed {
        let Ok(mut guard) = self.pack_side.lock() else { return Packed::Stale };
        let Some(side) = guard.as_mut() else { return Packed::Stale };
        if side.generation != snap.generation {
            return Packed::Stale;
        }
        let ctx = self.prep_ctx.lock().map(|c| *c).unwrap_or_default();
        if let Some(level) = self.controls.lock().ok().and_then(|c| c.particles) {
            side.set_particles(level.config(&self.cfg.particles), ctx.clock_s);
        }
        if self.resend_planes.swap(false, Ordering::SeqCst) {
            side.resend_planes();
        }
        // RB-UNTANGLE-2: the packets the presenter adopted are freed here, off the presenter.
        side.recycle(self.handover.take_spent());
        let started = Instant::now();
        let prep = side.prepare(snap, ctx);
        let pack_ms = started.elapsed().as_secs_f64() * 1e3;
        // RENDER-FEED: the same version's lists, on the frame clock the pack read (the
        // snapshot's tick before the first frame).
        let now = if ctx.clock_s > 0.0 { ctx.clock_s } else { snap.tick() as f64 / f64::from(cubarium_voxel::TICK_HZ) };
        let encode_at = Instant::now();
        let mut lists = side.encode(snap, now);
        let mut encode_ms = encode_at.elapsed().as_secs_f64() * 1e3;
        let fed = side.fed();
        let (records, bytes) = lists.as_ref().map_or((0, 0), |l| (l.records(), l.bytes()));
        let enc_laps = lists.as_ref().map(|l| (l.laps, l.mark_laps));
        let mut feed_times = FeedTimes::default();
        let (mut full, mut published) = (false, false);
        let packed = match prep {
            Prep::AwaitingLight => {
                if let Some(l) = lists.take() {
                    side.hold_lists(l);
                }
                Packed::AwaitingLight
            }
            Prep::Ready(mut p) => {
                p.lists = lists.take();
                let feed_at = Instant::now();
                feed_times = side.feed_meshes(snap, &mut p, &ctx);
                encode_ms += feed_at.elapsed().as_secs_f64() * 1e3;
                full = p.carried.full;
                published = true;
                // RB-UNTANGLE-2 (Astra P2.7): prepared again until both the sky plane and the
                // light shafts are in, as the locked pack restaged while either was pending.
                let pending = super::prepared::light_unfinished(&p, &ctx);
                let key = (snap.generation, snap.terrain_version());
                let bits = match solid {
                    Some((g, v, bits)) if (*g, *v) == key => bits.clone(),
                    _ => {
                        let bits = Arc::new(PickMap::solid_bits_of(snap.material()));
                        *solid = Some((key.0, key.1, bits.clone()));
                        bits
                    }
                };
                if let Some(proj) = self.pick_proj.lock().ok().and_then(|p| *p) {
                    self.publish_pick_cells(&side.animal_cells(), &proj, side.params().wrap_z, bits);
                }
                let held = Instant::now();
                // RB-UNTANGLE-3: with the pack's texels, so a merge past a quarter of the bricks
                // goes whole from here, never copied out on the presenter.
                // RF-SWITCH 4b: a fed packet carries lists alone (no texels to go whole from).
                match side.encoder() {
                    Some(enc) => {
                        let (view, _, _) = snap.scene_views();
                        if fed {
                            self.handover.publish_feed(p, super::encode::LIST_CAP, &enc.images(&view));
                        } else {
                            self.handover.publish_with_feed(p, side.master(), super::encode::LIST_CAP, &enc.images(&view));
                        }
                    }
                    None => self.handover.publish_with(p, side.master()),
                }
                let hold_ms = held.elapsed().as_secs_f64() * 1e3;
                if let Ok(mut s) = self.stats.lock() {
                    (s.pack_hold_ms, s.pack_hold_max_ms) = crate::render_meter::sample(s.pack_hold_ms, s.pack_hold_max_ms, hold_ms);
                }
                if pending { Packed::AwaitingLight } else { Packed::Done }
            }
        };
        // A plant pick the presenter could not name while this pack ran.
        self.answer_stand(side);
        drop(guard);
        // RF-SWITCH 4b: a fed version's encoder: its preparation, encode and meshes.
        if fed && published {
            let ms = pack_ms + encode_ms;
            if let Ok(mut s) = self.stats.lock() {
                s.encode_ms += ms;
                s.encodes += 1;
                s.encode_max_ms = s.encode_max_ms.max(ms);
                s.list_records += records;
                s.list_bytes += bytes;
            }
            meter_encoder(ms, pack_ms, feed_times, enc_laps, records, bytes);
        }
        meter_pack(pack_ms);
        if let Ok(mut s) = self.stats.lock() {
            s.pack_max_ms = s.pack_max_ms.max(pack_ms);
            s.full_uploads += u64::from(full);
            s.pack_ms += pack_ms;
            s.packs += u64::from(published);
            s.packets_absorbed = self.handover.absorbed();
            if published && crate::sink::gpu::pack_timer::enabled() {
                s.pack_laps.add(&crate::sink::gpu::pack_timer::phases());
                if s.packs % 10 == 0 {
                    eprintln!("RENDER_LAPS {:?}", crate::sink::gpu::pack_timer::phases());
                }
            }
        }
        // The presenter adopts it at its next frame: wake it now rather than at its period.
        if published {
            self.bell.ring();
        }
        packed
    }

    /// RB-UNTANGLE-3 (Astra P1.2): on the pack thread, whole meshes the presenter asked for
    /// since they were last made, as of the last packet published: handed over at once
    /// ([`Handover::publish_whole`]), with no snapshot needed (a paused world posts none).
    fn whole_chore(&self) {
        let ctx = self.prep_ctx.lock().map(|c| *c).unwrap_or_default();
        let Ok(mut guard) = self.pack_side.lock() else { return };
        let Some(side) = guard.as_mut() else { return };
        if let Some(w) = side.whole_if_asked(&ctx) {
            let generation = side.generation;
            drop(guard);
            self.handover.publish_whole(generation, w);
            self.bell.ring();
        }
    }

    /// RB-UNTANGLE: a plant pick's stand in `cell` read at once off the idle pack side, when
    /// that side packs world `generation` (`Some(stand)`); `None` when it must be asked
    /// ([`StandAsk`]): the side is busy, or (RB-UNTANGLE-5, Astra P2) it is another world's
    /// (the pack side and the presenter's world are swapped apart, so an old side's stands
    /// never answer a new world's pick). No pack side at all: no stand.
    fn stand_now(&self, generation: u64, cell: [u32; 3]) -> Option<Option<u64>> {
        let side = self.pack_side.try_lock().ok()?;
        match side.as_ref() {
            None => Some(None),
            Some(s) if s.generation == generation => Some(s.stand_at(cell)),
            Some(_) => None,
        }
    }

    /// RB-UNTANGLE-2: answer a plant pick's stand question with the pack's own stands; the
    /// answer lands only in the pick it was asked for.
    fn answer_stand(&self, side: &PackSide) {
        self.stand_ask.answer(
            side.generation,
            |cell| side.stand_at(cell),
            |serial, generation, stand| {
                if let Ok(mut slot) = self.free_pick.lock()
                    && self.pick_serial.load(Ordering::SeqCst) == serial
                    && generation == side.generation
                    && let Some(p) = slot.as_mut()
                {
                    p.stand = stand;
                }
            },
        );
    }

    fn apply_poses(&self, st: &mut SinkState) {
        let samples = {
            let mut poses = self.poses.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(track) = &st.sink.figure_track {
                poses.note_drawn(st.generation, track);
            }
            poses.after(st.generation, st.poses.sequence())
        };
        for sample in samples.into_iter().flatten() {
            let sink = &mut st.sink;
            let Some(track) = &mut sink.figure_track else { return };
            if st.models_staged < sample.revision {
                if !sink.renderer.put_figure_models(st.models_staged, &sample.models.voxels()[st.models_staged..]) {
                    return;
                }
                st.models_staged = sample.revision;
            }
            // The core shares the strip renderer's model buffer. New cells reach it
            // on the upload submission. While its slot is busy, draw the old track.
            if st.models_submitted < sample.revision {
                st.free_uploaded = None;
                st.free_drawn = None;
                if sink.renderer.world_inputs().is_some() { return; }
            }
            sink.feed_figures = Some((sample.models.clone(), sample.revision));
            sample.play(track);
            sink.figure_tick = None;
            sink.packer.fine_animals.clone_from(&sample.fine);
            if let Some(feed) = &mut sink.feed_world {
                feed.animal_emitters = sample.emitters.clone();
            }
            let paused = self.clock.lock().unwrap_or_else(|e| e.into_inner()).paused;
            st.poses.apply(sample, paused);
            st.free_drawn = None;
            st.drawn_version = None;
        }
    }

    fn draw_clocks(&self, st: &mut SinkState) -> f64 {
        let mut clock = self.clock.lock().unwrap_or_else(|e| e.into_inner());
        let t = clock.now();
        let tps = if clock.paused { 0.0 } else { clock.tps };
        // WIND-PAUSE: the meadow wind runs while the world does, at real pace at every speed.
        st.sink.set_world_running(!clock.paused);
        drop(clock);
        let pose = st.poses.time(Instant::now(), tps).unwrap_or(t);
        let before_figures = st.sink.set_clocks(t.floor() as u64, t.fract(), pose);
        // set_figures also invalidates the strip picture. Its pose alone does not
        // need a world upload. Preserve pending weather, model and world uploads.
        if st.poses.latest.is_some() && st.free_uploaded == Some(before_figures) {
            st.free_uploaded = Some(st.sink.renderer.content_version());
        }
        t
    }

    /// RB-UNTANGLE, the presenter at a frame boundary: adopt the newest packet if it applies to
    /// what this renderer holds, then tell the pack what it reads of the presenter. Moves the
    /// frame clock to the adopted tick (the frames run on from the world shown).
    fn adopt_ready(&self, st: &mut SinkState) {
        let Some(adopted) = st.sink.split().map(|s| s.adopted) else { return };
        // RB-UNTANGLE-4: one version pending at a time while the free camera draws.
        if st.sink.may_adopt()
            && let Some(p) = self.handover.take(st.generation, adopted)
        {
            let tick = p.tick;
            match st.sink.adopt(p) {
                Ok(spent) => {
                    // RB-UNTANGLE-2: freed on the pack thread, not here.
                    self.handover.recycle(spent);
                    st.ready = true;
                    let pending = st.sink.light_pending();
                    self.unlit.store(pending || st.sink.light_fading(), Ordering::SeqCst);
                    if let Ok(mut k) = self.clock.lock()
                        && tick != k.tick
                    {
                        k.ahead = tick.saturating_sub(k.tick).max(1) as f64;
                        k.tick = tick;
                        k.at = Instant::now();
                        if k.drawn < tick as f64 {
                            k.drawn = tick as f64;
                        }
                    }
                }
                Err(Refused::NoBuffer(p)) => self.handover.give_back(p),
                Err(Refused::PlanesMissing(p)) => {
                    self.handover.give_back(p);
                    self.resend_planes.store(true, Ordering::SeqCst);
                }
            }
        }
        // RB-UNTANGLE-3 (Astra P1.2): whole meshes the pack made with no packet, once the
        // packet they are as of is adopted.
        if let Some(adopted) = st.sink.split().map(|s| s.adopted)
            && let Some(w) = self.handover.take_whole(st.generation, adopted)
        {
            st.sink.put_whole(w);
        }
        let now = st.sink.clock_s;
        let (pending, wants) = st.sink.sunvis.as_ref().map_or((false, false), |sv| (sv.pending(), sv.wants_world(now)));
        let whole_asked = st.sink.split().map_or(0, |s| s.whole_asked);
        let asked_more = self.prep_ctx.lock().map(|mut c| {
            // FINE-PLANTS-9: a new world's asks are counted from none, not from the last world's.
            let more = whole_asked > if c.generation == st.generation { c.whole_asked } else { 0 };
            *c = PrepCtx { clock_s: now, sunvis_pending: pending, sunvis_wants_world: wants, whole_asked, generation: st.generation };
            more
        });
        // RB-UNTANGLE-3 (Astra P1.2): whole meshes asked: the pack thread is woken for them
        // now, snapshot or none (a paused world posts none).
        if asked_more.unwrap_or(false) {
            self.lane.poke();
        }
        // A plant pick's stand still unanswered: asked here while the pack is idle (never
        // waited for).
        if self.stand_ask.waiting()
            && let Ok(side) = self.pack_side.try_lock()
            && let Some(side) = side.as_ref()
        {
            self.answer_stand(side);
        }
        if let Ok(mut s) = self.stats.lock()
            && let Some(split) = st.sink.split()
        {
            s.adoptions = split.adoptions;
            s.adopt_ms = split.adopt_ms;
            s.adopt_max_ms = split.adopt_max_ms;
        }
    }

    /// The voxel size (m) the horizon's metres are divided by: the opened world's, or the
    /// config's own before any world is open.
    fn voxel_m(&self, cfg: &VoxelConfig) -> f64 {
        self.shown_voxel_m.lock().ok().and_then(|v| *v).unwrap_or(cfg.sim.world.voxel_m)
    }

    /// Resolve the presentation config for the free camera.
    fn free_look(&self, controls: &Controls) -> CoreLook {
        let live = self.live_cfg();
        let cfg = &live;
        let mut look = CoreLook::four_samples();
        cfg.light.apply_antialiasing(&mut look, controls.antialiasing, controls.render_ratio);
        cfg.light.apply_smooth_resolve(&mut look, controls.smooth_resolve, controls.fsr_motion, self.voxel_m(cfg) as f32);
        look.sun = free_cam::sun_path(controls.sun_shadows);
        look.shadow_growth_steps = cfg.light.shadow_growth_steps;
        look.shadow_index_pages_per_frame = cfg.light.shadow_index_pages_per_frame;
        look.shadow_tile_texels = cfg.light.shadow_tile_texels;
        look.shadow_tiles_per_frame = cfg.light.shadow_tiles_per_frame;
        look.shadow_drift_texels = cfg.light.shadow_drift_texels;
        look.shadow_ground_mask = cfg.light.shadow_ground_mask;
        look.image_aa = cubarium_gpu::wgpu_backend::render_core::image_aa::ImageAa::from_mode(cfg.light.image_aa);
        look.shadow_hold_tiles = cfg.light.shadow_hold_tiles;
        look.horizon = crate::sink::gpu::voxel::horizon_of(&cfg.light, self.voxel_m(cfg));
        look.clouds = crate::sink::gpu::voxel::clouds_of(&cfg.render);
        look.capture_clouds = cfg.render.clouds_weather.forced();
        look.shadow_swap_painted = cfg.light.shadow_swap_painted;
        look.hdr = controls.hdr;

        if cfg.light.figure_sun_per_cube {
            look.figure_sun = cubarium_gpu::wgpu_backend::render_core::FigureSun::PerCube;
        }
        look.fine_sun = match controls.fine_sun {
            cubarium_voxel::registry::FineSun::March => cubarium_gpu::wgpu_backend::render_core::FineSun::March,
            cubarium_voxel::registry::FineSun::Hardware => cubarium_gpu::wgpu_backend::render_core::FineSun::Hardware,
        };
        if let Err(e) = cfg.water.apply(&mut look) {
            eprintln!("cubarium: [water]: {e:#}; the free camera draws today's water");
        }
        if let Err(e) = cfg.render.apply_meadow(&mut look) {
            eprintln!("cubarium: [render.meadow]: {e:#}; the meadow keeps its default wind");
        }
        if let Some(px) = controls.cover_far_px {
            look.meadow.cover_far_px = px;
        }
        match cfg.render.rock_draw() {
            Ok(rock) => look.rock = rock,
            Err(e) => eprintln!("cubarium: [render.rock]: {e:#}; bare rock keeps its default look"),
        }
        look
    }

    fn apply_particles(&self, sink: &mut VoxelGpuSink<Offscreen>) {
        if let Some(enabled) = self.controls.lock().ok().and_then(|c| c.fine) {
            sink.set_fine_enabled(enabled);
        }
        if let Some(detail) = self.controls.lock().ok().and_then(|c| c.fine_detail) {
            sink.set_fine_detail(detail);
        }
        if let Some(draw) = self.controls.lock().ok().and_then(|c| c.fine_draw) {
            sink.set_fine_animal_draw(draw);
        }
        if let Some(b) = self.controls.lock().ok().and_then(|c| c.buildings.clone()) {
            sink.set_buildings_config(b);
        }
        if let Some(level) = self.controls.lock().ok().and_then(|c| c.particles) {
            sink.set_particles(level.config(&self.cfg.particles));
        }
    }

    /// One pass of the presenter: hand back finished frames, and draw a new one if one is
    /// due and the picture would change. Returns what it did with the picture and the
    /// oldest frame still in flight ([`Pass`]).
    fn present(&self, due: bool) -> Result<Pass> {
        let waiting = Instant::now();
        let mut guard = self.sink.lock().map_err(|_| anyhow::anyhow!("the renderer's lock is poisoned"))?;
        let wait_ms = waiting.elapsed().as_secs_f64() * 1e3;
        if let Ok(mut s) = self.stats.lock() {
            (s.present_wait_ms, s.present_wait_max_ms) = crate::render_meter::sample(s.present_wait_ms, s.present_wait_max_ms, wait_ms);
            s.present_calls += 1;
        }
        meter_event("present", wait_ms, 0.0);
        let Some(st) = guard.as_mut() else { return Ok(Pass::default()) };
        let intake_at = Instant::now();
        self.apply_particles(&mut st.sink);
        // RB-UNTANGLE: the newest prepared world, at this frame boundary.
        self.adopt_ready(st);
        self.apply_poses(st);
        // What the app's stats read of the renderer, published here: the app's thread never
        // takes this lock (`Hosted::stats`).
        if let Ok(mut s) = self.stats.lock() {
            s.packs_refused = st.sink.packs_skipped;
            (s.upload_bytes, s.uploads) = st.sink.renderer.upload_totals();
            s.walk_diag = st.sink.renderer.walk_diag_sample();
        }
        // FRAME-HANDOFF: both read-back rings hand frames over where the app asked for it.
        let handoff = self.handoff.lock().ok().and_then(|h| h.clone());
        st.free_flight.set_handoff(handoff.clone());
        // Finished frames, oldest first.
        let mut out = Vec::new();
        let mut copy_ms = 0.0;
        let gpu = st.sink.gpu.clone();
        if let Some(ring) = &mut st.ring {
            let flight = &mut st.flight;
            let shown_from = st.shown_from;
            let (trace, traced) = (st.trace, &mut st.traced);
            ring.poll_source_rows(&gpu, &mut st.sink.renderer, |tag, bytes| {
                let at = Instant::now();
                let mut buf = copy_frame_rows(&self.spare, bytes);
                copy_ms += at.elapsed().as_secs_f64() * 1e3;
                while let Some((t, mut meta)) = flight.pop_front() {
                    if t == tag && t < shown_from {
                        // RB-UNTANGLE-4: drawn before the volume was complete: not shown.
                        break;
                    }
                    if t == tag {
                        if !traced.0 || (meta.lighting_ready && !traced.1) {
                            timing(format_args!("r{trace} frame handed over (lighting ready {})", meta.lighting_ready));
                            traced.0 = true;
                            traced.1 |= meta.lighting_ready;
                        }
                        meta.rgba = std::mem::take(&mut buf);
                        meta.handoff = bytes.handoff.cloned();
                        out.push(meta);
                        break;
                    }
                }
                if !buf.is_empty()
                    && let Ok(mut s) = self.spare.lock()
                {
                    s.push(buf);
                }
            })?;
        }
        // A torus world is drawn through the free camera only: it opens in it, and the fixed
        // view is never asked for it (`set_free(false)` is refused while it is staged).
        let core_only = st.ready && (st.sink.core_vines() || st.sink.renderer.params().wrap_z
            || st.sink.feeds() || self.core_only.load(Ordering::SeqCst));
        if core_only
            && let Ok(mut c) = self.controls.lock()
            && c.free.is_none()
        {
            c.free = Some(FreeState::fresh(self.options.screen, self.free_look(&c)));
        }
        let free_asked = self.controls.lock().is_ok_and(|c| c.free.is_some());
        // The render core's pipelines (RCG-WARM): compiled off the frame path, from when a
        // live world is drawn (or the free camera is asked for), by the app's warm-up or a
        // thread of this renderer's own. Until they are, the free camera keeps today's view.
        let core = (!st.sink.core_built()).then(|| warm::core_for(&st.sink.renderer));
        if matches!(core, Some(CoreWarm::Missing)) && st.ready && (free_asked || self.packing.load(Ordering::Relaxed)) {
            let params = st.sink.renderer.params();
            let layout = st.sink.renderer.world_layout().clone();
            if warm::claim_core(&layout, &params)
                && let Ok(mut job) = self.core_job.lock()
            {
                if free_asked {
                    timing(format_args!("r{} free camera asked before the render core's pipelines: compiling them", st.trace));
                }
                *job = Some((gpu.clone(), layout, params));
            }
        }
        let core_usable = matches!(core, None | Some(CoreWarm::Ready(_) | CoreWarm::Failed));
        // BLANK-START: a world drawn through the core waits on it: its build may not stay at
        // the warm-up's lowered priority, and a long wait is said in the app's log, with why.
        {
            let now = Instant::now();
            let mut wait = self.core_wait.lock().unwrap_or_else(|e| e.into_inner());
            let line = if free_asked && !core_usable {
                if matches!(core, Some(CoreWarm::Building)) {
                    warm::hurry("the world waits for the render core");
                }
                let reason = match core {
                    Some(CoreWarm::Building) => "they are being compiled (a cold driver shader cache takes minutes)",
                    Some(CoreWarm::Missing) if !st.ready => "the world is not ready to draw yet",
                    _ => "nobody has taken on their build",
                };
                wait.waiting(now, reason)
            } else {
                wait.have(now)
            };
            drop(wait);
            if let Some(line) = line {
                warm::note(line);
            }
        }
        if let Ok(mut g) = self.graphics.lock() {
            g.observe(Instant::now(), free_asked, core.as_ref(), || warm::core_failure(&st.sink.renderer));
        }
        if !free_asked || core_usable {
            self.warm_progress.complete(st.warm_ticket, Stage::Core);
        }
        if !free_asked || st.sink.core.as_ref().is_some_and(|(core, _)| core.map_warm_finished()) {
            self.warm_progress.complete(st.warm_ticket, Stage::SunMap);
        }
        st.sink.set_free_live(free_asked && core_usable);
        if free_asked && core_usable {
            // A walk frame finishing now would only flash the old view; the walk's in flight
            // retire before the volume is uploaded by the free camera's own frames.
            drop(out);
            if let Some(ring) = &mut st.ring
                && ring.in_flight() > 0
            {
                ring.drain_source(&gpu, &mut st.sink.renderer, |_, _| {})?;
                st.flight.clear();
            }
            st.drawn_version = None;
            st.highlight_drawn = None;
            // Finished frames first (every pass, due or not), then a new one when due.
            let mut frames = Vec::new();
            let deliver_at = Instant::now();
            self.free_deliver(st, false, &mut frames)?;
            let post_at = Instant::now();
            // PRESENT-PACE: handed over before the next frame is begun, not after it: the app
            // has them a submit sooner, and a frame they replace unseen gives its handoff slot
            // back for the frame begun now.
            let ticket = st.warm_ticket;
            let camera = Some((st.generation, true));
            let warming_map = st.sink.core.as_ref().is_none_or(|(c, _)| !c.map_warm_finished());
            self.post_frames(std::mem::take(&mut frames), ticket, warming_map);
            let free_at = Instant::now();
            let mut tried = None;
            if due && st.ready {
                st.free_held = true;
                tried = Some(self.present_free(st, &mut frames)?);
            }
            let freed_at = Instant::now();
            let oldest = st.free_flight.oldest().map(|(tag, at)| (tag, at, gpu.clone()));
            drop(guard);
            self.post_frames(frames, ticket, warming_map);
            // PRESENT-LAPS: where this call's time went (measurement only).
            if let Ok(mut s) = self.stats.lock() {
                let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_secs_f64() * 1e3;
                let done = Instant::now();
                let laps = [ms(waiting, done), ms(intake_at, deliver_at), ms(deliver_at, post_at),
                    ms(post_at, free_at) + ms(freed_at, done), ms(free_at, freed_at)];
                for (sum, lap) in s.present_laps_ms.iter_mut().zip(laps) {
                    *sum += lap;
                }
            }
            return Ok(Pass { tried, oldest, camera });
        }
        // There is no fixed picture to show while the core is warming (a torus, or a renderer
        // drawing through the core only): no frame of this world is handed over before the
        // core's first, so the app's loading screen waits for that one.
        if core_only {
            return Ok(Pass::default());
        }
        if st.free_held {
            // Off the free camera: its frames still in flight are not shown, and what the core
            // sized by its picture is freed (FREE-CAM-OOM: today's view does not keep it).
            st.sink.free_release(&mut st.free_flight)?;
            st.free_held = false;
            // VRAM-FIT: its fit starts afresh: no notice is left up for it.
            self.publish_fit(st);
        } else if st.free_flight.in_flight() > 0 {
            st.sink.free_drop(&mut st.free_flight)?;
        }
        st.last_free_look = None;
        if st.free_drawn.take().is_some() {
            st.free_flight.forget_uploads();
            st.free_uploaded = None;
            st.free_picked = None;
            if let Ok(mut p) = self.free_pick.lock() {
                *p = None;
                self.pick_serial.fetch_add(1, Ordering::SeqCst);
            }
        }
        let gpu_ms = (!out.is_empty()).then(|| st.sink.renderer.gpu_split(&gpu)).flatten();
        let more = gpu_ms.map(|_| {
            let r = &st.sink.renderer;
            let (walk, plants) = r.walk_plant_gpu_ms(&gpu).unwrap_or((0.0, 0.0));
            let stage = r.stage_gpu_ms(&gpu).unwrap_or([0.0; 3]);
            ([walk, plants, r.figure_gpu_ms(&gpu).unwrap_or(0.0), r.weather_gpu_ms(&gpu).unwrap_or(0.0)], stage)
        });
        let camera = self.controls.lock().ok().and_then(|c| c.camera);
        let factor = camera.map_or(1, |c| detail_factor(st.overview.s, c.zoom));
        let (proj, target) = detail_projection(st.overview, factor, camera.map_or((1, 1), |c| c.screen))?;
        let p = st.sink.renderer.params();
        if due && st.ready && (factor != st.factor || u32::from(target.raster_w) != p.raster_w || u32::from(target.raster_h) != p.raster_h) {
            // Retire readbacks before replacing their renderer resources.
            if let Some(ring) = &mut st.ring {
                ring.drain_source(&gpu, &mut st.sink.renderer, |_, _| {})?;
            }
            st.flight.clear();
            let mut next = st.sink.projected_renderer(&self.cfg, target)?;
            let ring = match ReadbackRing::new(&gpu, next.raster_size(), RING) {
                Ok(ring) => ring,
                Err(e) => { next.destroy(&gpu); return Err(e.into()); }
            };
            drop(st.ring.replace(ring));
            st.sink.replace_renderer(next);
            // RB-UNTANGLE-4 (Astra P2.4): the new renderer's frames are shown once its volume
            // is complete; until then the last picture stays.
            st.shown_from = if st.sink.renderer.front_complete() || st.sink.split().is_none() { 0 } else { u64::MAX };
            st.proj = proj; st.factor = factor;
            if let Ok(mut pp) = self.pick_proj.lock() { *pp = Some(proj); }
            st.drawn_version = None; st.highlight_drawn = None;
            if let Ok(mut map) = self.pick.lock() && let Some(old) = map.as_ref() {
                let mut new = (**old).clone();
                new.s = proj.s; new.rise = proj.rise; new.base = proj.base;
                new.version += 1;
                *map = Some(Arc::new(new));
            }
        }
        // Normally eager on a ring. Keep this lazy fallback for any later fixed-view request.
        if due && st.ready && st.ring.is_none() {
            st.ring = Some(ReadbackRing::new(&gpu, st.sink.renderer.raster_size(), RING)?);
        }
        let mut tried = due.then_some(pace::Try::Idle);
        if due && st.ready {
            let ring = st.ring.as_mut().expect("ready fixed camera has a ring");
            ring.set_handoff(handoff);
            if ring.in_flight() >= RING || st.sink.renderer.frames_in_flight() >= st.sink.renderer.frame_capacity() {
                tried = Some(pace::Try::FlightFull);
            } else if !ring.can_submit() {
                tried = Some(pace::Try::Refused);
            }
        }
        if due && st.ready && tried == Some(pace::Try::Idle) {
            let view_x = self.controls.lock().map_or(0, |c| c.view_x);
            let figures = st.sink.figures_on();
            let (highlight, motion) = self.apply_figure_controls(st);
            st.sink.renderer.capture_day = None;
            st.sink.renderer.capture_year = None;
            st.sink.renderer.capture_light = None;
            let t = self.draw_clocks(st);
            if figures && let Ok(mut f) = self.figures.lock() {
                *f = Some(st.sink.figure_pick());
            }
            let p = st.sink.renderer.params();
            let (x, y) = camera.map_or((view_x, 0), |c| {
                detail_origin(c.center, st.factor, p.raster_w, p.raster_h, p.s)
            });
            st.sink.renderer.set_view_x(x);
            st.sink.renderer.set_view_y(y, u32::from(st.overview.raster_h) * st.factor);
            let pick = self.pick.lock().ok().and_then(|p| p.clone());
            let want = highlight.zip(pick.as_ref().map(|p| p.version));
            if !figures && want != st.highlight_drawn {
                st.highlight_drawn = want;
                let h = highlight.zip(pick).map(|(id, p)| Highlight {
                    cells: p.cells_of(id).to_vec(),
                    mix: self.options.highlight_mix,
                });
                st.sink.renderer.set_highlight(h.filter(|h| !h.cells.is_empty()));
            }
            let version = st.sink.renderer.content_version();
            if st.drawn_version != Some(version) || st.sink.feed_owed() {
                let at = Instant::now();
                let lit = !st.sink.light_pending() && !st.sink.light_fading();
                if lit && self.unlit.load(Ordering::Relaxed) {
                    self.unlit.store(false, Ordering::SeqCst);
                }
                if let Some(sv) = &mut st.sink.sunvis {
                    sv.frame(st.sink.clock_s, st.sink.renderer.params().sun, &mut st.sink.renderer);
                }
                let tag = st.sink.frames;
                // RENDER-FEED: the GPU world's frame first; the walk's frame carries the waiting
                // pack (the fixed view never holds one), so its version flips here.
                let carries = st.sink.renderer.waiting_carried().is_some();
                st.sink.feed_frame(carries)?;
                if st.ring.as_mut().unwrap().submit_source(&gpu, &mut st.sink.renderer, (), tag)? {
                    tried = Some(pace::Try::Began);
                    // APP-CACHE: what this frame compiled reaches the disk even on a kill.
                    warm::save_soon(&gpu, "a hosted frame");
                    st.sink.frames += 1;
                    st.flight.push_back((tag, HostedFrame {
                        width: p.raster_w, height: p.raster_h,
                        view_x: st.sink.renderer.view_x(), view_y: st.sink.renderer.view_y(),
                        s: st.proj.s, rise: st.proj.rise, base_s: st.overview.s, base_rise: st.overview.rise,
                        ring_width: u32::from(st.overview.raster_w), full_height: u32::from(st.overview.raster_h),
                        lighting_ready: lit,
                        settled: lit || st.gave_up,
                        tick: t.floor() as u64, generation: st.generation, highlight, motion, ..Default::default()
                    }));
                    // RB-UNTANGLE-3: a whole volume still going up in slices draws again next
                    // pass (its frames carry the slices; the last one flips it).
                    st.drawn_version = (!st.sink.renderer.slicing() && !st.sink.feed_owed()).then(|| st.sink.renderer.content_version());
                    // RB-UNTANGLE-4: shown only from the frame whose volume is complete; texels
                    // carried up with mesh work waiting leave the free camera's core behind.
                    if st.sink.split().is_some() && (!st.sink.renderer.front_complete() || st.sink.feed_withholds()) {
                        st.shown_from = u64::MAX;
                    } else if st.shown_from == u64::MAX {
                        st.shown_from = tag;
                    }
                    st.sink.after_fixed_frame();
                    if let Ok(mut s) = self.stats.lock() {
                        s.record_ms += at.elapsed().as_secs_f64() * 1e3;
                    }
                } else {
                    tried = Some(pace::Try::Refused);
                }
            }
        }
        let camera = Some((st.generation, false));
        let oldest = st.ring.as_ref().and_then(|ring| ring.oldest()).map(|(tag, at)| (tag, at, gpu.clone()));
        let ticket = st.warm_ticket;
        drop(guard);
        if let Ok(mut s) = self.stats.lock() {
            s.copy_ms += copy_ms;
            if let Some(g) = gpu_ms {
                s.gpu_ms += g.iter().sum::<f64>();
                let (four, stage) = more.unwrap_or_default();
                for (acc, ms) in s.passes.iter_mut().zip(g.iter().chain(four.iter())) {
                    *acc += ms;
                }
                for (acc, ms) in s.passes[22..].iter_mut().zip(stage) {
                    *acc += ms;
                }
                s.pass_fixed_n += 1;
            }
            s.frames += out.len() as u64;
        }
        self.post_frames(out, ticket, free_asked);
        Ok(Pass { tried, oldest, camera })
    }

    /// Frames finished, oldest first, into the mailbox (the newest wins; a replaced one's
    /// buffer is kept for reuse, and its handoff slot, never shown, comes free).
    fn post_frames(&self, frames: Vec<HostedFrame>, ticket: Ticket, warming_map: bool) {
        for f in frames {
            let old = self.mailbox.post(f);
            if warming_map {
                self.warm_progress.complete(ticket, Stage::Frame);
            } else {
                self.warm_progress.finish(ticket);
            }
            if let Some(old) = old {
                recycle_frame_bytes(&self.spare, old.rgba);
            }
        }
    }
}

impl Shared {
    /// Hand over the free frames finished on the GPU (all of them, waiting, when `wait`),
    /// oldest first, into `out` (APP-FRAME).
    fn free_deliver(&self, st: &mut SinkState, wait: bool, out: &mut Vec<HostedFrame>) -> Result<()> {
        let (sink, flight, mut history) = st.free_parts();
        self.deliver_ready(sink, flight, &mut history, wait, out)
    }

    fn deliver_ready(
        &self, sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<FreeMeta>,
        history: &mut FreeHistory<'_>, wait: bool, out: &mut Vec<HostedFrame>,
    ) -> Result<()> {
        let mut copy_ms = 0.0;
        let mut done = Vec::new();
        sink.free_poll(flight, wait, |meta: FreeMeta, rows, times, latency| {
            let at = Instant::now();
            let buf = copy_frame_rows(&self.spare, rows);
            copy_ms += at.elapsed().as_secs_f64() * 1e3;
            done.push((meta, buf, times, latency, rows.handoff.cloned()));
        })?;
        // ASTRA D4: the picks read with those frames (or between them), each published with
        // the camera of the frame it read; the newest wins. None while no pointer is set (the
        // picks taken before the pointer was cleared or left the picture are forgotten).
        let (width, depth, wrap_z) = {
            let p = sink.renderer.params();
            (p.width, p.depth, p.wrap_z)
        };
        let mut picks = Vec::new();
        sink.free_picks(flight, |tag, p, hit| picks.push((tag, p, hit)))?;
        if let Some((tag, p, hit)) = picks.pop() {
            // A figure index is meaningful only in the frame that produced the hit.
            let figures = figures_for_frame(history.figures, tag);
            let animal = self.free_animal(hit, figures.as_deref(), &p.cam, p.size, p.at, p.radius);
            let hit = hit.and_then(|h| {
                let Some(i) = h.figure() else { return Some(h) };
                let f = figures.as_ref()?.figures.get(i)?;
                // Translate the original frame's figure index to its world cell.
                let x = (f.pos[0].floor() as i64).rem_euclid(i64::from(width.max(1))) as u32;
                let z = if wrap_z { (f.pos[2].floor() as i64).rem_euclid(i64::from(depth.max(1))) as u32 } else { f.pos[2].floor().max(0.0) as u32 };
                Some(SurfaceHit { cell: [x, f.pos[1].floor().max(0.0) as u32, z], ..h })
            });
            // What you see is what you pick: the stand the packer stamped in the hit cell.
            let plant = hit.filter(|h| h.kind == 2 && animal.is_none());
            let mut ask = None;
            let stand = match plant.map(|h| (h.cell, h.plant_slot)) {
                None => None,
                // RF-SWITCH 3: a plant the GPU instances drew names its slot; the GPU world's
                // slot table names its stand.
                Some((_, Some(slot))) if sink.feeds() => history.plants.iter().rev()
                    .find(|(frame, _)| *frame == tag).and_then(|(_, map)| map.stand(slot)),
                Some((cell, _)) if sink.split().is_some() => match self.stand_now(history.generation, cell) {
                    Some(stand) => stand,
                    None => {
                        ask = Some(cell);
                        None
                    }
                },
                Some((cell, _)) => sink.packer.stands.owner_id(i64::from(cell[0]), cell[1], cell[2]),
            };
            let serial = self.free_pick.lock().ok().map(|mut slot| {
                *slot = Some(FreePick { at: p.at, hit, animal, stand, cam: p.cam, size: p.size, tag });
                self.pick_serial.fetch_add(1, Ordering::SeqCst) + 1
            });
            // RB-UNTANGLE-3 (Astra P2.6): asked for this very pick (its serial) of this world.
            if let (Some(cell), Some(serial)) = (ask, serial) {
                self.stand_ask.ask(serial, history.generation, cell);
            }
        }
        let n = done.len();
        for (meta, buf, times, latency, handoff) in done {
            if let Ok(mut s) = self.stats.lock() {
                s.free_frames += 1;
                // A finished camera frame: its GPU core and resolve ms, and its ms from submit.
                if meter_on() {
                    let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
                    eprintln!("RENDER_METER {}", serde_json::json!({"event":"free_frame","wall_s":wall_s,
                        "ms":times.as_ref().map_or(-1.0, |t| t.frame()),"hold_ms":latency,
                        "frame_gpu_ms":times.as_ref().map(|t| t.frame()),
                        // GPU-PROF: every pass in order (`STAMP_LAPS`) and the frame's span on the GPU clock.
                        "laps":times.as_ref().map(|t| t.laps.to_vec()),"span":times.as_ref().map(|t| t.span_ms),
                        "generation":meta.frame.generation,"tag":meta.tag}));
                }
                s.frames += 1;
                s.free_latency_ms += latency;
                if let Some(t) = times {
                    s.free_gpu_ms += t.frame();
                    s.gpu_ms += t.frame();
                    let each = [
                        t.primary, t.raster, t.shade, t.extra, t.water, t.flag, t.refine, t.plants, t.figures,
                        t.atmos, t.particles, t.bloom, t.resolve, t.particle_prep, t.particle_upload,
                    ];
                    for (acc, ms) in s.passes[7..].iter_mut().zip(each) {
                        *acc += ms;
                    }
                    let water = [t.water_build, t.water_raster - t.water_build, t.water - t.water_raster - t.water_extra, t.water_extra];
                    for (acc, ms) in s.passes[25..].iter_mut().zip(water) {
                        *acc += ms;
                    }
                    s.passes[29] += t.figure_cube_sun;
                    s.passes[30] += t.laps[0];
                    let plants = [t.plant_vis, t.plant_cull, t.plant_plan, t.plant_jobs, t.plant_shade];
                    s.shadow_map_max_ms = s.shadow_map_max_ms.max(t.sun_map_ms.iter().sum());
                    for (acc, ms) in s.plant_passes.iter_mut().zip(plants.into_iter().chain(t.sun_map_ms)) {
                        *acc += ms;
                    }
                    s.free_water_listed += u64::from(t.water_listed);
                    s.free_water_tiles += u64::from(t.water_tiles);
                    s.pass_free_n += 1;
                }
            }
            if let Ok(mut s) = self.free_shown.lock() {
                *s = Some((meta.cam, meta.size));
            }
            // HORIZON: the bend that frame was drawn under (the render core's own rule,
            // `RenderCore::bend`: a torus only, from the drawn focus).
            let side = self.pick.lock().ok().and_then(|m| m.as_ref().filter(|m| m.wrap_z).map(|m| m.width.max(m.depth)));
            if let Ok(mut b) = self.free_bend.lock() {
                *b = side.map_or(Bend::default(), |_| meta.look.horizon.bend([meta.cam.focus[0], meta.cam.focus[2]]));
            }
            *history.last_look = Some(meta.look);
            if meta.frame.lighting_ready && self.unlit.load(Ordering::Relaxed) {
                self.unlit.store(false, Ordering::SeqCst);
            }
            out.push(HostedFrame { rgba: buf, handoff, ..meta.frame });
        }
        if let (Ok(shown), Ok(mut wheel), Ok(mut seen)) = (self.free_shown.lock(), self.wheel_shown.lock(), self.wheel_seen.lock()) {
            *wheel = if flight.middle_visible() { *shown } else { None };
            *seen = flight.middle_hit().filter(|h| h.kind != 1).map(|h| h.depth).filter(|d| d.is_finite() && *d > 0.0);
        }
        if n > 0
            && let Ok(mut s) = self.stats.lock()
        {
            s.free_wall_ms += copy_ms;
            s.copy_ms += copy_ms;
        }
        Ok(())
    }

    /// The viewer's animal settings onto the sink before either path draws a frame: the
    /// highlighted animal and the live motion (modelled animals only), and the motion they
    /// are drawn with into `drawn` ([`Hosted::figure_motion`]). CORE-FIGURE-CONTROLS: the
    /// fixed view alone did this, so a world drawn through the core (every one since
    /// APP-LOCKED-ORTHO) never took the Settings page's motion or the highlight.
    /// The highlighted animal and the motion drawn.
    fn apply_figure_controls(&self, st: &mut SinkState) -> (Option<u64>, Option<FigureMotion>) {
        let (highlight, motion) = self.controls.lock().map(|c| (c.highlight, c.motion)).unwrap_or((None, None));
        if st.sink.figures_on() {
            st.sink.set_figure_highlight(highlight.map(|id| (id, self.options.highlight_mix)));
            if let Some(m) = motion {
                st.sink.set_figure_motion(m);
            }
        }
        let drawn = st.sink.figure_motion();
        if let Ok(mut c) = self.controls.lock() {
            c.drawn = drawn;
        }
        (highlight, drawn)
    }

    /// One pass of the free camera (RC-GODOT): ease it, and submit a frame through the render
    /// core when the camera, the picture's size, the look or the world changed (APP-FRAME:
    /// read back asynchronously, handed over by [`Self::free_deliver`] a pass or so later;
    /// at once into `out` when the fallback is on); then pick under the cursor when it moved
    /// or the picture changed.
    /// VRAM-FIT: the fit's step and notice into the stats, its log lines to stderr and the
    /// app's queue ([`Hosted::take_fit_notes`]).
    fn publish_fit(&self, st: &mut SinkState) {
        let fit = &mut st.free_flight.fit;
        if let Ok(mut s) = self.stats.lock() {
            s.free_fit_step = fit.step() as u32;
            s.free_fit_notice = fit.notice() as u8;
        }
        let notes = fit.take_notes();
        if !notes.is_empty() {
            for n in &notes {
                eprintln!("{n}");
            }
            if let Ok(mut q) = self.fit_notes.lock() {
                // Bounded: an app that never takes them keeps the newest.
                q.extend(notes);
                let over = q.len().saturating_sub(64);
                q.drain(..over);
            }
        }
    }

    fn present_free(&self, st: &mut SinkState, out: &mut Vec<HostedFrame>) -> Result<pace::Try> {
        let now = Instant::now();
        // The world's laps (x round, z round on a torus): the rig keeps its focus on the first.
        let wraps = {
            let p = st.sink.renderer.params();
            free_cam::Wraps::of(p.width, p.depth, p.wrap_z)
        };
        let follow = self.controls.lock().ok().and_then(|c| c.free.and_then(|f| f.follow));
        let followed = follow.map(|id| self.animal_world(id));
        let today = self.controls.lock().ok().and_then(|c| c.camera);
        let fresh = self.controls.lock().is_ok_and(|c| c.free.is_some_and(|f| f.rig.is_none()));
        let framing = fresh.then(|| self.today_camera(st, today));
        let ground = self.pick.lock().ok().and_then(|p| p.clone());
        let elevation = today_elevation(&st.overview);
        let params = st.sink.renderer.params();
        let generation = st.generation;
        // SENSOR: the animals where they stand, for the drone sensor view's choice.
        let animals = self.figures.lock().ok().and_then(|f| f.clone());
        let voxel_m = self.voxel_m(&self.cfg) as f32;
        let mut fs = {
            let Ok(mut c) = self.controls.lock() else { return Ok(pace::Try::Idle) };
            let Controls { free, plan, vine_fine, opening, .. } = &mut *c;
            let Some(fs) = free.as_mut() else { return Ok(pace::Try::Idle) };
            fs.elevation_deg = elevation;
            // CAM-POSE: a world installed after a loaded save's pose was asked is framed at that
            // pose, on its first frame (no ease from the framed view); a pose that does not fit
            // the world, or a locked or orthographic view, frames it as ever. Taken either way.
            let open = if fs.rig.is_none() && opening.is_some_and(|o| generation > o.after) {
                opening.take().and_then(|o| o.pose.camera_in(&params)).filter(|_| !fs.locked && fs.perspective)
            } else {
                None
            };
            if fs.rig.is_none()
                && let Some(cam) = open
            {
                let mut rig = FreeRig::new(cam);
                rig.set_two_sided(!params.wrap_z);
                fs.rig = Some(rig);
            }
            if fs.rig.is_none() {
                let mut rig = FreeRig::new(framing.flatten().unwrap_or_else(|| {
                    CoreCamera::framing([0.0; 3], 0.0, elevation, free_cam::FOV_Y_DEG, 100.0, fs.size)
                }));
                rig.set_perspective(fs.perspective);
                rig.set_two_sided(!params.wrap_z);
                // APP-LOCKED-ORTHO: framed afresh locked, it is today's side and elevation
                // (yaw 0, the tilt of today's framing). APP-LOCKED-ORTHO-2: at the locked
                // view's own default picture, at once (a ring's whole width, sitting on the
                // picture's bottom edge; a torus well under one world).
                if fs.locked {
                    rig.lock(elevation);
                    rig.frame_locked(free_cam::LockedWorld::of(&params), fs.size);
                } else {
                    rig.target.frame_one_lap(fs.size, params.width, params.depth, params.wrap_z);
                    rig.current = rig.target;
                }
                fs.rig = Some(rig);
            }
            let dt = fs.last.map_or(0.0, |l| (now - l).as_secs_f32()).min(0.25);
            fs.last = Some(now);
            let collide = fs.collide;
            let cloud_bend = self.free_bend.lock().map_or(Bend::default(), |b| *b);
            let cloud_floor = fs.look.clouds.eye_limit(params.height).map(|floor| (floor, cloud_bend));
            let rig = fs.rig.as_mut().unwrap();
            // CLOUDS-R2: the eye stays under the cloud layer while it is drawn ("under").
            rig.cloud_floor = cloud_floor;
            // APP-LOCKED-ORTHO-2: a ring's locked view has its two long sides only.
            rig.set_two_sided(!params.wrap_z);
            match followed {
                Some(Some(p)) => rig.look_at(p, wraps),
                Some(None) => fs.follow = None,
                None => {}
            }
            let terrain = ground.as_deref().map(|m| m as &dyn free_cam::clear::EyeTerrain);
            rig.advance_framed(dt, wraps, collide, |x, z| ground.as_ref().and_then(|m| m.ground(x, z)), terrain,
                fs.size, &params);
            let mut frame = *fs;
            frame.look.vine_limits = (*vine_fine && !fs.locked).then_some((self.cfg.light.vine_fine_quads, self.cfg.light.vine_fine_bytes));
            frame.look.plan = plan.advance(dt, &self.cfg.plan);
            // SENSOR: the drone's sensor view, on exactly while the free camera is the drone's.
            let drone = fs.rig.filter(|r| r.drone).map(|r| r.current.eye());
            let at: Vec<(u64, [f32; 3])> = animals.as_deref().map_or_else(Vec::new, |a| a.figures.iter().map(|f| (f.id, f.pos)).collect());
            let style = self.cfg.plan.style(cubarium_gpu::wgpu_backend::render_core::plan::PlanTreatment::Solid);
            let sensor = self.sensor.lock().map_or(self.cfg.sensor, |s| *s);
            // SENSOR-LOOKS: with `through_ground`, whether terrain stands over a chosen
            // animal's head, from the pick map's solid cells (none yet: as if it did).
            let roof = |feet: [f32; 3]| ground.as_deref().is_none_or(|m| {
                crate::voxel::sensor_view::roofed(feet, m.height, |lo, hi| free_cam::clear::EyeTerrain::any_solid(m, lo, hi))
            });
            frame.look.sensor = sensor_look(drone, fs.sensor_pick, &at, &sensor, style, voxel_m, wraps, dt, roof);
            frame
        };
        // Keep the requested look in the controls. The draw and the paused
        // camera's key both use this frame's available sun and water.
        let previous = st.free_drawn.as_ref().map(|key| &key.2).or(st.last_free_look.as_ref());
        if let Some((core, _)) = &st.sink.core {
            fs.look = core.ready_look(fs.look);
            warm::ready_water(&st.sink.gpu, core.mesh_pipelines(), &mut fs.look, previous);
        } else if let CoreWarm::Ready(p) = warm::core_for(&st.sink.renderer) {
            if matches!(fs.look.sun, cubarium_gpu::wgpu_backend::render_core::SunPath::Cached { .. }) && !p.map_warm_finished() {
                fs.look.sun = free_cam::sun_path(cubarium_voxel::registry::SunShadows::Traced);
            }
            warm::ready_water(&st.sink.gpu, p.mesh(), &mut fs.look, previous);
        }
        let cam = fs.rig.unwrap().camera();
        // DRONE-THIRD: the drone where the first-person eye is, seen from the chase camera; its
        // face as last asked (taken once this world's sink has the drone's model).
        st.sink.set_drone(fs.rig.and_then(|r| r.drone_at()).map(|(pos, yaw_deg)| super::DroneDraw { pos, yaw_deg }));
        if let Ok(face) = self.drone_face.lock()
            && face.0 != st.drone_face_seen
            && st.sink.set_drone_face(face.1.as_deref())
        {
            st.drone_face_seen = face.0;
        }
        // FREE-CAM-OOM: the size the fit draws the asked one at (smaller only after an
        // allocation failed); nothing when nothing fits (the last frame stays shown).
        // VRAM-FIT: a try back up first asks the device for the room it adds.
        st.free_flight.fit.set_schedule(self.cfg.render.fit);
        // RESOLVE-FIT: a change of the antialiasing choice or the render scale starts the fit
        // afresh (the frames in flight let finish first when it had stepped down).
        let (antialiasing, render_ratio) = {
            let c = self.controls.lock().unwrap_or_else(|e| e.into_inner());
            (c.antialiasing, c.render_ratio)
        };
        if st.sink.free_resample(&mut st.free_flight, free_cam::FitSampling::new(antialiasing, render_ratio))? {
            st.free_drawn = None;
        }
        let gpu = st.sink.gpu.clone();
        let plant_samples = if fs.look.one_sample() { 1 } else { st.sink.free_plant_supersample() };
        let plan = st.free_flight.fit.plan(fs.size, plant_samples, Instant::now(), |bytes| gpu.room_for(bytes));
        self.publish_fit(st);
        let Some(plan) = plan else { return Ok(pace::Try::Idle) };
        if st.free_fit_drawn != Some(plan) {
            st.free_drawn = None;
        }
        let size = plan.size;
        if size != fs.drawn
            && let Ok(mut c) = self.controls.lock()
            && let Some(f) = c.free.as_mut()
        {
            f.drawn = size;
        }
        // CORE-FIGURE-CONTROLS: the core draws the animals with the viewer's settings too.
        let figure_controls = self.apply_figure_controls(st);
        st.sink.renderer.capture_day = fs.look.capture_day;
        st.sink.renderer.capture_year = fs.look.capture_year;
        st.sink.renderer.capture_light = fs.look.capture_light;
        st.sink.renderer.capture_clouds = fs.look.capture_clouds;
        // PIC-COST: the clock's figure move poses only the animals this picture can show (the
        // view as the core will draw it: bent, its haze's laps cut) and the followed one.
        // Before the core is made, every animal.
        let figure_view = st.sink.core.as_ref().map(|(core, _)| (core.drawn_view(&cam.view(size), &fs.look), fs.follow));
        st.sink.set_figure_view(figure_view);
        let t = self.draw_clocks(st);
        let drawn_figures = st.sink.figures_on().then(|| st.sink.figure_pick());
        let version = st.sink.renderer.content_version();
        // PARTICLE-CORE: a still camera redraws while particles move (not a world change, so
        // not `version`, which also owns the upload).
        // MODELS-WORLD: the standing buildings, in any mode (a paused world's new one too).
        if let Some((revision, marks)) = self.plan_cells.lock().ok().and_then(|p| p.standing_changed(st.generation, st.standing_seen)) {
            st.sink.set_standing(crate::voxel::buildings::standing(&marks));
            st.standing_seen = revision;
        }
        if fs.look.plan.amount > 0.0 {
            let changed = self.plan_cells.lock().ok().and_then(|p| p.changed(st.generation, st.plan_revision));
            if let Some((revision, marks, highlight)) = changed {
                if st.sink.update_plan_marks(marks, highlight) {
                    st.free_drawn = None;
                }
                st.plan_revision = revision;
            }
        }
        // MODELS-SHADOW: building models that finished loading since the last frame move the
        // revision in the key, so a still camera over a paused world draws them once.
        st.sink.poll_buildings();
        let key = (cam, size, fs.look, version, st.sink.renderer.particle_revision(), (st.sink.fine_config.enabled, st.sink.fine_config.detail, st.sink.fine_config.animal_draw, st.sink.buildings_revision()), figure_controls);
        let probe = fs.pointer.map(|(x, y, radius)| free_cam::ProbeAt { at: (x, y), radius, cam, size });
        // A level fading, or a rigged fine animal walking, grazing or changing clip.
        let fine_fading = st.sink.fine_animating();
        // RB-UNTANGLE-3 (Astra P1.1): meshes still waiting for the core, or a whole volume
        // still going up in slices, keep the frames coming (a still camera on a paused world
        // included) until they are in.
        let shadow_work = st.sink.core.as_ref().is_some_and(|(c,_)| c.shadow_work_pending());
        #[cfg(feature = "rtx")]
        let traced_work = st.sink.core.as_ref().is_some_and(|(core, _)| {
            let look = super::sun_allowed(fs.look);
            if !st.sink.gpu.ray_queries() || look.hardware_sun_mode().is_none() || core.hardware_sun_drawn() {
                return false;
            }
            core.hardware_sun_missing(&look).map_or(core.hardware_sun_ready(), |mode| {
                warm::hardware_sun_for(&st.sink.gpu, core.mesh_pipelines(), mode, look.water_passes()).is_some()
            })
        });
        #[cfg(not(feature = "rtx"))]
        let traced_work = false;
        let owed_work = st.sink.vine_state().2 || traced_work || shadow_work || st.sink.mesh_work_pending() || st.sink.renderer.slicing() || st.sink.feed_owed()
            // COVER-PAUSED: a cover build running, or its bricks and paint not yet in.
            || st.sink.cover_owed()
            // QUAD-MERGE-2: a fine plant's model building or not yet put, or a hand-over under way.
            || st.sink.fine_plants_arriving()
            // ASIDE-STALL: the fine static list drawn late or guarded (the exact one to come).
            || st.sink.fine_aside_owed();
        let count_ask = self.count_ask.load(Ordering::SeqCst);
        let mut tried = pace::Try::Idle;
        if st.free_drawn != Some(key) || fine_fading || owed_work || fs.look.temporal.is_some() || count_ask == CountAsk::Still as u8 {
            let upload = st.free_uploaded != Some(version);
            let lit = !st.sink.light_pending() && !st.sink.light_fading();
            let day_ready = fs.look.capture_day.is_none() || st.sink.renderer.capture_sun_is_bound();
            let meta = FreeMeta {
                tag: st.free_flight.next_tag(),
                frame: HostedFrame {
                    width: size.0,
                    height: size.1,
                    s: st.overview.s,
                    rise: st.overview.rise,
                    base_s: st.overview.s,
                    base_rise: st.overview.rise,
                    ring_width: u32::from(st.overview.raster_w),
                    full_height: u32::from(st.overview.raster_h),
                    lighting_ready: lit,
                    settled: lit || st.gave_up,
                    tick: t.floor() as u64,
                    generation: st.generation,
                    free: true,
                    capture_day: fs.look.capture_day.filter(|_| day_ready),
                    capture_light: fs.look.capture_light,
                    capture_view: Some((cam, fs.look.sun)),
                    highlight: figure_controls.0,
                    motion: figure_controls.1,
                    hdr: fs.look.hdr.enabled,
                    ..Default::default()
                },
                cam,
                size,
                look: fs.look,
            };
            st.free_flight.probe_middle = fs.perspective && !fs.locked;
            st.free_flight.set_probe(probe);
            let bytes_before = st.sink.renderer.upload_totals().0;
            let creates = meter_on().then(|| st.sink.gpu.creation_counts());
            let sched_before = creates.as_ref().and_then(|_| thread_sched());
            // STEP4-MEASURE: a tool's counted frame (nothing happens unless one asked).
            // COUNT-LOAD: asked before a new world's first frame, that frame (which makes the
            // core) counts; the request is answered only by a frame read back, never dropped.
            let counting = count_ask != CountAsk::None as u8;
            if counting {
                // TRI-WHY: the fine census only for the count that asked for it: a census
                // picture makes its list afresh and its whole census comes a picture later, so
                // a plain count goes without and stays one frame, drawn as nobody's count.
                st.sink.free_set_census(count_ask == CountAsk::Census as u8);
                st.sink.free_set_counting(true);
            }
            let ticket = st.warm_ticket;
            let (sink, flight, mut history) = st.free_parts();
            // VINE-ASIDE: where the vines' copies are chosen ([`Hosted::free_set_vine_lists`]).
            sink.set_vine_lists(if self.vine_aside.load(Ordering::Relaxed) { super::VineLists::Aside } else { super::VineLists::Sync });
            // FINE-ASIDE: where the fine models' static list is made ([`Hosted::free_set_fine_lists`]).
            sink.set_fine_lists(if self.fine_aside.load(Ordering::Relaxed) { super::FineLists::Aside } else { super::FineLists::Sync });
            let mut submit_cpu_us = [0; 8];
            let timing = creates.as_ref().map(|_| &mut submit_cpu_us);
            let prep_ms = now.elapsed().as_secs_f64() * 1e3;
            let submit_at = Instant::now();
            let sub = sink.free_submit_with_delivery(flight, &cam.view(size), fs.look, size, upload, meta, timing, |sink, flight| {
                // Publish a prior copy as soon as either check finds it ready.
                // Synchronous callers collect all their frames together below.
                if !fs.sync {
                    let mut ready = Vec::new();
                    self.deliver_ready(sink, flight, &mut history, false, &mut ready)?;
                    let warming = sink.core.as_ref().is_none_or(|(c, _)| !c.map_warm_finished());
                    self.post_frames(ready, ticket, warming);
                }
                Ok(())
            })?;
            if let Ok(mut s) = self.stats.lock() {
                s.present_laps_ms[5] += prep_ms;
                s.present_laps_ms[6] += submit_at.elapsed().as_secs_f64() * 1e3;
            }
            let sched = sched_fields(sched_before, sched_before.and_then(|_| thread_sched()));
            tried =if !sub.refused {
                pace::Try::Began
            } else if st.free_flight.in_flight() >= free_cam::FREE_RING {
                pace::Try::FlightFull
            } else {
                pace::Try::Refused
            };
            // TRI-WHY: a census whose static list was made before it was asked waits for the
            // lister's next list (each picture asks one), counting each picture meanwhile.
            if counting
                && sub.submitted
                && let Some(counts) = st.sink.free_work_counts()?
                && (counts.fine_census.is_none_or(|c| c.whole) || self.census_waits.fetch_add(1, Ordering::SeqCst) >= CENSUS_WAITS)
            {
                self.census_waits.store(0, Ordering::SeqCst);
                st.sink.free_set_counting(false);
                self.count_ask.store(CountAsk::None as u8, Ordering::SeqCst);
                if let Ok(mut c) = self.counts.lock() {
                    *c = Some(counts);
                }
            }
            // APP-STALL: the submit's CPU parts (its uploads include the GPU world's frame).
            if let Some(before) = creates {
                let after = st.sink.gpu.creation_counts();
                let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
                let c = &sub.cpu;
                let rebuild = st.sink.core.as_ref().map(|(core, _)| core.shadow_rebuild()).unwrap_or_default();
                // PRESENTER-LEAN: the vine bricks this picture scanned, and the vine lists built.
                let vine_builds = st.sink.core.as_ref().map_or((0, 0), |(core, _)| core.vine_builds());
                let fine = st.sink.core.as_ref().and_then(|(core, _)| core.fine_stats());
                let vine_meter = st.sink.core.as_ref().map(|(core, _)| core.vine_meter()).unwrap_or_default();
                // A refused or withheld submit can still have the last picture's counts.
                // Divide summed same-bake counts by summed comparisons across submitted frames.
                let (_, vc, _) = st.sink.vine_state();
                let bakes = if sub.submitted { vc } else { Default::default() };
                let mut meter = serde_json::json!({"event":"free_submit","wall_s":wall_s,"ms":sub.wall_ms,
                    "generation":st.generation,"tag":sub.submitted.then_some(sub.tag),
                    "solar_phase":st.sink.renderer.world_solar_phase(),
                    "shadow_rebuild":rebuild.in_progress,"shadow_rebuild_started":rebuild.started,"shadow_rebuild_swapped":rebuild.swapped,
                    "uploads_ms":c.uploads_ms,"upload_record_ms":c.upload_record_ms,"feed_ms":c.feed_ms,"world_tick":sub.world_tick,"prepare_fine_ms":c.prepare_fine_ms,"record_ms":c.record_ms,"submit_ms":c.submit_ms,
                    // PIC-FINE: the fine models' host share, the fine pass's prepare (inside
                    // `record_ms`) and what it drew.
                    "fine_models_ms":c.fine_models_ms,"fine_prepare_ms":c.fine.map(|f| f.prepare_ms),"fine_stage_us":c.fine.map(|f| f.stage_us),"fine_reused":c.fine.map(|f| f.reused),
                    "fine_draws":fine.map(|f| f.draws),"fine_calls":fine.map(|f| f.calls),"fine_passed":fine.map(|f| f.passed),"fine_entries":fine.map(|f| f.entries),"fine_candidates":fine.map(|f| f.candidates),"fine_instances":fine.map(|f| f.instances),
                    // GPU-PROF: the faces the fine pass submits (its vertex work) and its instances by level.
                    "fine_faces":fine.map(|f| f.faces),"fine_per_level":fine.map(|f| f.per_level),
                    "buffers_created":after.buffers-before.buffers,"bind_groups_created":after.bind_groups-before.bind_groups,
                    "submitted":sub.submitted,"uploaded":sub.uploaded,"withheld":sub.withheld,"owed":sub.upload_owed,"waits":st.sink.gpu.waits(),
                    "vine_scanned":vc.scanned,"vine_builds":vine_builds,
                    // VINE-PICK: copies admitted, whether everything was, and the totals held.
                    "vine_admitted":vc.admitted,"vine_full":vc.full,
                    "vine_quads":vc.submitted_quads,"vine_demoted":vc.demoted});
                // PIC-VINES: the vine part of prepare_fine (choice, set on the core), the draw
                // calls the vine pass records, the vine buffers made so far and the set's work
                // (a second object: one `json!` this long passes the macro's recursion limit).
                let vines = serde_json::json!({"vine_select_ms":vc.select_ms,"vine_set_ms":vc.set_ms,"vine_scan_ms":vc.scan_ms,
                    "vine_copies":vc.copies_by_level[..3].iter().sum::<u32>(),
                    "vine_active":vc.active,"vine_detail":vc.detail,
                    "vine_budgeted":vc.budgeted,
                    "vine_calls":vine_meter.0,"vine_buffers":vine_meter.1,
                    "vine_installed":vine_meter.2.installed,"vine_weights":vine_meter.2.weights,"vine_removed":vine_meter.2.removed,
                    "vine_writes":vine_meter.2.writes,"vine_bytes":vine_meter.2.bytes,"vine_resided":vine_meter.2.sides,
                    "vine_baked":bakes.baked,"vine_compared_bakes":bakes.compared_bakes,
                    "vine_uncompared_bakes":bakes.baked - bakes.compared_bakes,
                    "vine_same_bakes":bakes.same_bakes,"vine_same_bakes_with_owners":bakes.same_bakes_with_owners,
                    "record_cpu_us":st.sink.core.as_ref().map(|(core, _)| core.record_cpu_us().to_vec()),
                    // Parts of submit_ms in us: resolve/picks, handoff or readback prep,
                    // encoder.finish (FINISH-ASIDE: the last part's, and the waits for the
                    // helpers' parts), frame scope check, queue setup, queue.submit,
                    // handoff validation, callbacks/mapping and arming picks.
                    "submit_cpu_us":sub.submitted.then_some(submit_cpu_us),
                    "figure_plan_us":st.sink.core.as_ref().map(|(core, _)| core.figure_plan_us()),
                    "vine_set_us":vine_meter.2.us,"vine_patches":vine_meter.2.patches});
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), vines) {
                    m.extend(v);
                }
                // VINE-CHURN: bakes of a mesh let go before and of a changed brick, meshes taken
                // back from the spares, and the spares held.
                let churn = serde_json::json!({"vine_rebakes":bakes.rebakes,"vine_revised_bakes":bakes.revised_bakes,
                    "vine_reused":bakes.reused,"vine_spare_meshes":vc.spare_meshes,"vine_spare_bytes":vc.spare_bytes});
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), churn) {
                    m.extend(v);
                }
                // VINE-ASIDE: where the vines' copies were chosen; with the lister, applying its
                // picks here, the drawn pick's age, this picture's wait for a pick of its own
                // (`vine_select_ms` is then the lister's wall for the pick applied), the guard
                // drawn (voxels, degrees) and the lister's faults so far.
                let aside = st.sink.vine_aside_meter();
                let lists = serde_json::json!({"vine_lists":st.sink.vine_lists().name(),
                    "vine_apply_ms":c.vine_apply_ms,"vine_plan_age_ms":aside.map(|_| c.vine_plan_age_ms),"vine_wait_ms":c.vine_wait_ms,
                    "vine_waited":aside.map(|a| a.0.waited),"vine_dropped":aside.map(|a| a.0.dropped),
                    "vine_guard":aside.map(|a| [a.1.travel, a.1.turn.to_degrees()]),"vine_faults":aside.map(|a| a.2)});
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), lists) {
                    m.extend(v);
                }
                // FINE-ASIDE: where the fine models' static list is made; with the lister, the
                // drawn list's age (ms, pictures), whether this picture made its own (or waited
                // for the books), its wait, the install of the lister's writes, the animals' own
                // list, the lister's wall for the drawn list, its guard (voxels, degrees), its
                // instances and entries. ASIDE-STALL: whether it drew the newest list late (its
                // camera a little past the list's guard), the lister's faults this session and
                // the times it was tried again, and the rest of the fine prepare's laps (before
                // the list, the fit test, the static list's copy, the stand comparison, the
                // merge, posting the next job, the frame's finish).
                let fa = c.fine_aside;
                let (faults, again) = st.sink.fine_aside_faults();
                let fine_lists = serde_json::json!({"fine_lists":st.sink.fine_lists().name(),
                    "fine_list_age_ms":fa.map(|a| a.list_age_ms),"fine_list_age_pics":fa.map(|a| a.list_age_pics),
                    "fine_list_stale":fa.map(|a| a.stale),
                    "fine_list_sync":fa.map(|a| a.sync),"fine_list_waited":fa.map(|a| a.waited),"fine_list_wait_ms":fa.map(|a| a.wait_ms),
                    "fine_install_ms":fa.map(|a| a.install_ms),"fine_dynamic_ms":fa.map(|a| a.dynamic_ms),
                    "fine_list_build_ms":fa.map(|a| a.list_build_ms),"fine_guard":fa.map(|a| a.guard),
                    "fine_list_instances":fa.map(|a| a.instances),"fine_list_entries":fa.map(|a| a.entries),
                    "fine_list_shown_stands":fa.map(|a| a.shown_stands),"fine_list_faults":faults,"fine_list_rearms":again,
                    "fine_aside_laps":fa.map(|a| serde_json::json!({"setup":a.setup_ms,"fit":a.fit_ms,"clone":a.clone_ms,
                        "stands":a.stands_ms,"merge":a.merge_ms,"post":a.post_ms,"finish":a.finish_ms}))});
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), fine_lists) {
                    m.extend(v);
                }
                // FINISH-ASIDE: the picture's encoders finished on the helpers and on this
                // thread, this thread's waits for the helpers (inside `submit_cpu_us`' finish
                // part for the core's, inside `feed_ms` for the upload's and the feed's), and
                // each helper finish's own duration in submission order.
                let finish = serde_json::json!({"finish_aside":c.finish.aside,"finish_here":c.finish.here,
                    "finish_wait_us":c.finish.wait_us,"finish_aside_us":c.finish.aside_us()});
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), finish) {
                    m.extend(v);
                }
                // ASIDE-STALL: what the presenter's passes did and waited for since the last
                // picture began, before this one.
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), self.pace_meter.row()) {
                    m.extend(v);
                }
                // FINE-MOVE: the cover bricks' rows made again, the bricks the cover walk took,
                // and the bytes the fine pass uploaded.
                let moved = serde_json::json!({"fine_rows_made":c.fine.map(|f| f.rows_made),"fine_cover_walked":c.fine.map(|f| f.cover_walked),
                    "fine_plant_rows_made":c.fine.map(|f| f.plant_rows_made),"fine_plant_rows_sent":c.fine.map(|f| f.plant_rows_sent),
                    "fine_plant_writes":c.fine.map(|f| f.plant_writes),
                    "fine_plant_rows_checked":c.fine.map(|f| f.plant_rows_checked),"fine_plant_rows_verified":c.fine.map(|f| f.plant_rows_verified),
                    "fine_walk_us":c.fine.map(|f| f.walk_us),"fine_draws_us":c.fine.map(|f| f.draws_us),
                    "fine_helper_us":c.fine.map(|f| f.fine_helper_us),
                    "fine_plant_faces":fine.map(|f| f.plant_faces),"fine_plant_entries":fine.map(|f| f.plant_entries),
                    "fine_plant_growth":c.fine.map(|f| f.plant_growth),"fine_plant_glow":c.fine.map(|f| f.plant_glow),
                    "fine_plant_handover":c.fine.map(|f| f.plant_handover),
                    "fine_upload_bytes":fine.map(|f| f.upload_bytes),
                    // FINE-DIRS: every face of the drawn entries' levels (before the cull by direction), the
                    // multi-draws' indirect records, and the sun map's faces (submitted, and whole).
                    "fine_faces_whole":fine.map(|f| f.faces_whole),"fine_records":fine.map(|f| f.records),
                    "fine_cast_faces":fine.map(|f| f.cast_faces),"fine_cast_faces_whole":fine.map(|f| f.cast_faces_whole)});
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), moved) {
                    m.extend(v);
                }
                // POSE-PAR: the clock move before this submit, and its figure parts.
                let f = st.sink.figure_laps;
                let figs = serde_json::json!({"clocks_ms":f.clocks_ms,"figure_walk_ms":f.walk_ms,"figure_seen_ms":f.seen_ms,
                    "figure_set_ms":f.set_ms,"figure_pick_ms":f.pick_ms});
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), figs) {
                    m.extend(v);
                }
                // FINE-SPIKE: where the fine models' share went this picture.
                let l = st.sink.fine_laps;
                let laps = serde_json::json!({"fine_laps":{"took":l.took,"poll":l.poll_ms,"load":l.load_ms,"ground":l.ground_ms,"lists":l.lists_ms,
                    "puts_ms":l.puts_ms,"puts":l.puts,"put_bytes":l.put_bytes,"live":l.live_ms,"animals":l.animals_ms,
                    "plants":l.plants_ms,"plant_filter":l.plant_filter_ms,"plant_slots":l.plant_slots,
                    "plant_budget":l.plant_budget_ms,"plant_admitted":l.plant_admitted,"plant_step":l.plant_step_ms,
                    "plant_observe":l.plant_observe_ms,
                    "plant_puts_ms":l.plant_puts_ms,"plant_puts":l.plant_puts,"plant_put_bytes":l.plant_put_bytes,
                    "plant_instances_ms":l.plant_instances_ms,"plant_instances":l.plant_instances,
                    "instances":l.instances_ms,"cover_instances":l.cover_instances_ms,"set":l.set_ms}});
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), laps) {
                    m.extend(v);
                }
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), sched) {
                    m.extend(v);
                }
                // PIC-COST: which buffers and bind groups this picture made (CUBARIUM_CREATION_LABELS).
                let labels = cubarium_gpu::wgpu_backend::take_creation_labels();
                if !labels.is_empty()
                    && let Some(m) = meter.as_object_mut()
                {
                    m.insert("created".into(), serde_json::json!(labels));
                }
                // TRACED-PACE: the record's parts and the hardware sun's sync this picture.
                #[cfg_attr(not(feature = "rtx"), allow(unused_mut))]
                let mut rtx = serde_json::json!({"rec_inputs_ms":c.inputs_ms,"rec_sun_ms":c.sun_ms});
                #[cfg(feature = "rtx")]
                // The latest sync, the first build's steps (drawn with the march) included.
                if let (Some(b), Some(r)) = (st.sink.core.as_ref().and_then(|(core, _)| core.hardware_sun_build()), rtx.as_object_mut()) {
                    let b = serde_json::json!({"rtx_drawn":u8::from(sub.rtx.is_some()),"rtx_built":u8::from(b.built),"rtx_blas":b.blas,"rtx_stop_blas":b.stop_blas,
                        "rtx_terrain_chunks":b.terrain_chunks,"rtx_stop_chunks":b.stop_chunks,"rtx_slots_written":b.slots_written,"rtx_instances":b.instances,
                        "rtx_stop_ms":b.stop_ms,"rtx_wall_ms":b.wall_ms,"rtx_gpu_ms":if b.gpu_ms.is_finite() { b.gpu_ms } else { -1.0 },
                        "rtx_pending":b.pending,"rtx_deferred":b.deferred,"rtx_triangles":b.triangles,
                        "rtx_slots_ms":b.slots_ms,"rtx_encode_ms":b.encode_ms,"rtx_submit_ms":b.submit_ms});
                    if let serde_json::Value::Object(b) = b { r.extend(b); }
                }
                if let (Some(m), serde_json::Value::Object(v)) = (meter.as_object_mut(), rtx) {
                    m.extend(v);
                }
                eprintln!("RENDER_METER {meter}");
            }
            // Feed commands precede the core's first stamp. Their timings can
            // become readable a different number of frames later.
            if let Ok(mut s) = self.stats.lock() {
                for t in st.sink.feed_times() {
                    if meter_on() {
                        let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
                        eprintln!("RENDER_METER {}", serde_json::json!({"event":"feed_gpu","wall_s":wall_s,
                            "span":t.span_ms,"ms":t.ms,"scrub_fixed_texels":t.scrub_fixed_texels}));
                    }
                    let total = t.ms.iter().sum::<f64>();
                    s.free_gpu_ms += total;
                    s.gpu_ms += total;
                    for (acc, ms) in s.feed_passes.iter_mut().zip(t.ms) {
                        *acc += ms;
                    }
                    s.feed_pass_n += 1;
                    s.scrub_fixed_texels = u64::from(t.scrub_fixed_texels);
                    s.plant_cells = u64::from(t.plant_cells);
                }
                if vram_due(s.vram_bytes, s.vram_frame, s.free_frames) {
                    s.vram_frame = s.free_frames;
                    let report = st.sink.gpu.device.generate_allocator_report();
                    s.vram_bytes = report.as_ref().map_or(0, |r| r.total_allocated_bytes);
                    s.vram_reserved_bytes = report.as_ref().map_or(0, |r| r.total_reserved_bytes);
                    s.vram_peak_bytes = s.vram_peak_bytes.max(s.vram_bytes);
                    if let Some(r) = &report {
                        vram_labels(r);
                    }
                }
            }
            // RB-UNTANGLE-4: a withheld frame's upload went up all the same.
            if sub.uploaded { st.models_submitted = st.models_staged; }
            if sub.withheld && sub.uploaded && !sub.upload_owed {
                st.free_uploaded = Some(version);
            }
            if sub.faulted
                && let Ok(mut s) = self.stats.lock()
            {
                s.free_faults += 1;
            }
            self.publish_fit(st);
            if sub.submitted {
                st.free_fit_drawn = Some(plan);
                self.drone_shown.store(st.sink.drone_drawn(), Ordering::SeqCst);
                if let Some(picks) = st.sink.feed_picks() {
                    if st.free_plants.len() >= FREE_FIGURES { st.free_plants.pop_front(); }
                    st.free_plants.push_back((sub.tag, picks));
                }
                if let Some(d) = drawn_figures {
                    *self.figures.lock().unwrap_or_else(|e| e.into_inner()) = Some(d.clone());
                    st.poses.meter_draw(&d, st.sink.renderer.upload_totals().0 - bytes_before);
                    if st.free_figures.len() >= FREE_FIGURES {
                        st.free_figures.pop_front();
                    }
                    st.free_figures.push_back((sub.tag, d));
                }
                if !sub.upload_owed {
                    st.free_uploaded = Some(version);
                }
                // An owed upload draws again next pass, with the world.
                st.free_drawn = (!sub.upload_owed && day_ready).then_some(key);
                // ASTRA D4: the frame carries the pick under the cursor.
                st.free_picked = sub.probed.then_some(fs.pointer);
                st.sink.frames += 1;
                if let Ok(mut s) = self.stats.lock() {
                    s.whole_paths += u64::from(sub.tiles.is_none());
                    s.remeshed_chunks += sub.remesh.map_or(0, |r| r.chunks as u64);
                    s.mesh_all_reclasses += u64::from(sub.mesh_all);
                    s.installed_chunks += sub.installed.map_or(0, |r| r.chunks as u64);
                    s.shape_tiles += sub.shape_tiles as u64;
                    s.free_wall_ms += sub.wall_ms;
                    s.free_uploads += u64::from(sub.uploaded);
                    if sub.uploaded { meter_event("upload", 0.0, 0.0); }
                    s.free_uploads_owed += u64::from(sub.upload_owed);
                    #[cfg(feature = "rtx")]
                    if let Some(b) = sub.rtx {
                        s.rtx_wall_ms += b.wall_ms;
                        s.rtx_builds += u64::from(b.built);
                        s.rtx_slots_written += b.slots_written as u64;
                        s.rtx_blas_built += (b.blas + b.stop_blas) as u64;
                        s.rtx_instances = b.instances as u64;
                        s.rtx_slots_total = b.slots_total as u64;
                    }
                }
                if fs.sync {
                    self.free_deliver(st, true, out)?;
                }
            }
        }
        if st.free_picked != Some(fs.pointer) {
            // The pointer moved with nothing to redraw: read the pick off the frame drawn for
            // this very camera, waiting on nothing (ASTRA D4); handed over by free_deliver.
            // Cleared or off the picture: no pick, at once, and none of the picks still in
            // flight for where it was.
            match probe {
                Some(p) if p.at.0 < size.0 && p.at.1 < size.1 => {
                    if st.free_drawn == Some(key) && st.sink.free_probe(&mut st.free_flight, p)? {
                        st.free_picked = Some(fs.pointer);
                    }
                }
                _ => {
                    st.free_flight.forget_picks();
                    st.free_picked = Some(fs.pointer);
                    if let Ok(mut p) = self.free_pick.lock() {
                        *p = None;
                        self.pick_serial.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
        }
        Ok(tried)
    }

    /// The free camera that starts where today's view looks (`today`: the app's camera).
    fn today_camera(&self, st: &SinkState, today: Option<Camera>) -> Option<CoreCamera> {
        let ov = st.overview;
        let (rw, rh) = (f32::from(ov.raster_w), f32::from(ov.raster_h));
        let screen = today.map_or(self.options.screen, |c| c.screen);
        let size = self.controls.lock().ok()?.free?.size;
        let cam = today.unwrap_or(Camera { zoom: 1.0, center: [rw * 0.5, rh * 0.5], screen });
        let step = (rw / screen.0.max(1) as f32).max(rh / screen.1.max(1) as f32);
        let across = screen.0 as f32 * step / cam.zoom / ov.s.max(1) as f32;
        let map = self.pick.lock().ok().and_then(|p| p.clone());
        let ground = map.and_then(|m| {
            let mf = m.s as f32 / ov.s.max(1) as f32;
            let z = m.terrain_z((cam.center[0] * mf) as i32, (cam.center[1] * mf) as i32);
            (z < f32::MAX).then_some(z)
        });
        let p = st.sink.renderer.params();
        let tilt = today_elevation(&ov);
        Some(free_cam::today_framing(ov.s, ov.rise, ov.base, cam.center, ground, p.depth, tilt, across, size))
    }

    /// Where animal `id` stands, voxels (its model's place, or the middle of its stamped
    /// cells).
    fn animal_world(&self, id: u64) -> Option<[f32; 3]> {
        if let Some(f) = self.figures.lock().ok().and_then(|f| f.clone())
            && let Some(p) = f.figures.iter().find(|p| p.id == id)
        {
            return Some(p.pos);
        }
        let map = self.pick.lock().ok().and_then(|p| p.clone())?;
        let cells = map.cells_of(id);
        let first = cells.first()?;
        let wraps = map.wraps();
        let mut sum = [0.0f32; 3];
        for &(x, y, z) in cells {
            // Each cell at its lap nearest the first (x always, z on a torus).
            let p = wraps.nearest([first.0 as f32, 0.0, first.2 as f32], [x as f32, y as f32, z as f32]);
            sum[0] += p[0];
            sum[1] += y as f32;
            sum[2] += p[2];
        }
        let n = cells.len() as f32;
        Some([sum[0] / n + 0.5, sum[1] / n, sum[2] / n + 0.5])
    }

    /// The animal under picture pixel `at`: a stamped animal's cell; the figure the figure
    /// pass drew there (FIGURE-PICK: `hit` a kind-3 texel, an index into `figures`, the
    /// frame's own); else, for a small figure or a cursor at a figure's edge, the figure
    /// with a body cell within `radius` pixels and half a voxel of the cursor, not behind the
    /// surface there ([`FigurePick::near_on_screen`]).
    fn free_animal(&self, hit: Option<SurfaceHit>, figures: Option<&FigurePick>, cam: &CoreCamera, size: (u32, u32), at: (u32, u32), radius: f32) -> Option<u64> {
        if let Some(h) = hit
            && h.kind == 2
            && let Some(id) = self.pick.lock().ok().and_then(|p| p.clone()).and_then(|m| m.animal(h.cell[0], h.cell[1], h.cell[2]))
        {
            return Some(id);
        }
        let figures = figures?;
        if let Some(i) = hit.and_then(|h| h.figure()) {
            // A dead body's figure names no animal (REMAINS-MODEL): the nearest living one
            // in front of it may still be meant, as round a stamped body's cell.
            match figures.figures.get(i) {
                None => return None,
                Some(f) if !crate::voxel::figure::is_remains(f.id) => return Some(f.id),
                Some(_) => {}
            }
        }
        // HORIZON: figures are drawn where the bend puts them; their depths and pixels are the
        // drawn points' (the surface depth is the drawn surface's).
        let bend = self.bend_for(cam);
        let view = cam.view(size).with_bend(bend);
        let (eye, fwd) = (cam.eye(), view.forward);
        let depth = |p: [f32; 3]| {
            let p = bend.bent(p);
            (p[0] - eye[0]) * fwd[0] + (p[1] - eye[1]) * fwd[1] + (p[2] - eye[2]) * fwd[2]
        };
        // A voxel's size in pixels at depth `d`.
        let voxel_px = |d: f32| {
            size.1 as f32 / cam.picture_height()
                * match cam.projection {
                    cubarium_gpu::wgpu_backend::render_core::Projection::Perspective { .. } => cam.zoom / d.max(0.25),
                    cubarium_gpu::wgpu_backend::render_core::Projection::Orthographic => 1.0,
                }
        };
        let surface = hit.map(|h| h.depth);
        let q = (at.0 as f32 + 0.5, at.1 as f32 + 0.5);
        // The cull: a cell at depth d passes only within radius / voxel_px(d) + ½ voxels of
        // the cursor's ray (a pixel and a voxel spare, for the ray's pixel centre and the pose).
        let (o, dir) = view.rays.at([q.0, q.1]);
        let k = size.1 as f32 / cam.picture_height();
        let perspective = matches!(cam.projection, cubarium_gpu::wgpu_backend::render_core::Projection::Perspective { .. });
        let may_reach = |c: [f32; 3], r: f32| {
            let b = bend.bent(c);
            let v = [b[0] - o[0], b[1] - o[1], b[2] - o[2]];
            let along = v[0] * dir[0] + v[1] * dir[1] + v[2] * dir[2];
            let perp = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2] - along * along).max(0.0).sqrt();
            let px_vox = if perspective { (depth(c) + r).max(0.25) / (k * cam.zoom) } else { 1.0 / k };
            perp - r - 1.0 <= (radius + 1.0) * px_vox + 0.5
        };
        let z_period = self.pick.lock().ok().and_then(|m| m.as_ref().map(|m| m.wraps().z)).unwrap_or(0);
        figures.near_on_screen_in(
            cam.focus,
            z_period,
            q,
            |p| view.project_drawn(p, size).map(|s| ([s[0], s[1]], depth(p))),
            |d| radius + 0.5 * voxel_px(d),
            |d| surface.is_none_or(|s| d <= s + FIGURE_FRONT_SLACK),
            may_reach,
        )
    }
}

/// Run `work` on a thread of `shared`'s own, joined by [`Shared::shutdown`]: [`Hosted::spawn`].
/// Returns false when the renderer is shutting down and the thread was refused.
fn spawn_on(shared: &Arc<Shared>, name: &str, work: impl FnOnce(&Arc<Shared>) + Send + 'static) -> bool {
    // Under the thread list's lock, so a shutdown either joins this thread or has
    // already refused it.
    let mut threads = shared.threads.lock().unwrap_or_else(|e| e.into_inner());
    if shared.quit.load(Ordering::SeqCst) {
        return false;
    }
    // Threads that have finished are joined here, so the list holds only live ones.
    let (done, live): (Vec<_>, Vec<_>) = std::mem::take(&mut *threads).into_iter().partition(|t| t.is_finished());
    *threads = live;
    for t in done {
        let _ = t.join();
    }
    let worker = shared.clone();
    match std::thread::Builder::new().name(name.into()).spawn(move || work(&worker)) {
        Ok(t) => threads.push(t),
        Err(e) => shared.fail(e.into()),
    }
    true
}

/// The presenter: a pass (hand back finished frames; begin a picture when due), then a
/// bounded wait for what lets the next pass do something (PRESENT-PACE, `pace.rs`): the
/// oldest frame in flight finishing on the GPU, or the bell (a handoff slot free, a
/// shutdown), or the next start a period after the last, or (a picture due and refused, or
/// nothing to draw) one period. Never a poll, and never longer than a period.
fn presenter_main(shared: Arc<Shared>) {
    let mut pace = pace::Pace::of_fps(shared.options.fps);
    let mut fps = shared.options.fps;
    while !shared.quit.load(Ordering::Relaxed) {
        let cap = f64::from_bits(shared.fps_cap.load(Ordering::Relaxed));
        if cap != fps {
            fps = cap;
            pace.set_fps(fps);
        }
        // Counted before the pass: a slot freed during it wakes the wait at once.
        let seen = shared.bell.count();
        let at = Instant::now();
        let due = pace.due(at);
        let pass = match shared.present(due) {
            Ok(pass) => pass,
            Err(e) => {
                shared.fail(e);
                Pass::default()
            }
        };
        let tried = due.then(|| pass.tried.unwrap_or(pace::Try::Idle));
        if let Some(t) = tried {
            pace.tried(at, t);
            shared.pace_meter.tried(t);
        }
        // The render core's pipelines the presenter claimed, compiled beside it (RCG-WARM).
        if let Some((gpu, layout, params)) = shared.core_job.lock().ok().and_then(|mut j| j.take()) {
            let (l, p) = (layout.clone(), params);
            if !spawn_on(&shared, "cubarium-hosted-core", move |s| warm::build_core_with_water(&gpu, &l, &p, &s.live_cfg().water)) {
                warm::release_core(&layout, &params);
            }
        }
        if shared.quit.load(Ordering::Relaxed) {
            break;
        }
        pace.set_camera(pass.camera);
        let wait = pace.wait(Instant::now(), tried, pass.oldest.as_ref().map(|o| o.0));
        #[cfg(test)]
        present_pace_independent::at_wait(&shared, &pass, wait);
        if let (pace::Wait::Frame { tag, until }, Some((_, submission, gpu))) = (wait, pass.oldest) {
            // The GPU's own wait (its callbacks run here, as a poll's would). Finished: the
            // next pass hands it back. A deadline, or a device lost: the bell, to the deadline.
            let card_at = Instant::now();
            let finished = matches!(gpu.wait_until(submission, until), Ok(true));
            PaceMeter::add(&shared.pace_meter.card_us, card_at);
            if finished {
                pace.finished(tag);
                continue;
            }
        }
        let bell_at = Instant::now();
        shared.bell.wait_past(seen, wait.until());
        PaceMeter::add(&shared.pace_meter.bell_us, bell_at);
    }
}

/// ASIDE-STALL: **what set a picture's start**: the pace's outcomes of the passes since the
/// last picture began (refused for a handoff slot, the flight full, nothing to draw), and the
/// presenter's waits meanwhile (on the card's oldest frame, on the bell), µs. The presenter
/// alone writes and reads them; atomics so `Shared` stays shared.
#[derive(Default)]
struct PaceMeter {
    refused: std::sync::atomic::AtomicU32,
    flight_full: std::sync::atomic::AtomicU32,
    idle: std::sync::atomic::AtomicU32,
    card_us: AtomicU64,
    bell_us: AtomicU64,
}

impl PaceMeter {
    /// A due pass did `t`: counted, or (a picture began, its row written) all cleared.
    fn tried(&self, t: pace::Try) {
        let n = match t {
            pace::Try::Began => {
                for c in [&self.refused, &self.flight_full, &self.idle] {
                    c.store(0, Ordering::Relaxed);
                }
                self.card_us.store(0, Ordering::Relaxed);
                self.bell_us.store(0, Ordering::Relaxed);
                return;
            }
            pace::Try::Refused => &self.refused,
            pace::Try::FlightFull => &self.flight_full,
            pace::Try::Idle => &self.idle,
        };
        n.fetch_add(1, Ordering::Relaxed);
    }

    fn add(to: &AtomicU64, since: Instant) {
        to.fetch_add(since.elapsed().as_micros() as u64, Ordering::Relaxed);
    }

    /// The row's fields.
    fn row(&self) -> serde_json::Value {
        serde_json::json!({
            "pace_refused":self.refused.load(Ordering::Relaxed),"pace_flight_full":self.flight_full.load(Ordering::Relaxed),
            "pace_idle":self.idle.load(Ordering::Relaxed),
            "pace_card_wait_ms":self.card_us.load(Ordering::Relaxed) as f64 * 1e-3,
            "pace_bell_wait_ms":self.bell_us.load(Ordering::Relaxed) as f64 * 1e-3,
        })
    }
}

/// The pack thread: packs each snapshot the loop posts, trying a refused one again soon and
/// one still waiting for its sky plane every [`RESTAGE_EVERY`], until the lane quits.
fn pack_main(shared: &Arc<Shared>) {
    let mut held: Option<Box<PackSnapshot>> = None;
    let mut retry = None;
    let mut solid = None;
    while shared.lane.wait(&mut held, retry) {
        // RB-UNTANGLE-3 (Astra P1.2): whole meshes the presenter asked for, snapshot or none.
        shared.whole_chore();
        let Some(snap) = held.as_mut() else { continue };
        retry = match shared.pack_snapshot(snap, &mut solid) {
            Packed::Done | Packed::Stale => {
                if let Some(mut s) = held.take() {
                    s.release_scene();
                    shared.lane.done(s);
                }
                None
            }
            Packed::AwaitingLight => {
                if crate::sink::gpu::pack_timer::enabled() && let Ok(mut s) = shared.stats.lock() {
                    s.post_laps.add(&[("#pack awaiting light", 1.0)]);
                }
                Some(RESTAGE_EVERY)
            }
        };
    }
}

// --- the host -------------------------------------------------------------------------------

/// **The world's renderer for an app**: a presenter thread and the frames it draws. Draw a
/// live session through [`Hosted::hook`], or a candidate through [`Hosted::show_static`].
///
/// Dropping it stops and joins every thread it started ([`HostedStop`] does the same from
/// elsewhere): an app that unloads this code (the Godot extension, at exit) must not leave
/// a thread of it running.
pub struct Hosted {
    shared: Arc<Shared>,
}

/// A handle that stops a [`Hosted`] renderer's threads without owning it: for an owner
/// whose drop may come too late (the Godot extension stops every renderer still alive when
/// its library is being unloaded). Holds the renderer only weakly.
#[derive(Clone)]
pub struct HostedStop(Weak<Shared>);

impl HostedStop {
    /// Stop and join the renderer's threads and free it, as dropping it would. Returns
    /// whether it was still alive. The `Hosted` itself stays usable but draws nothing.
    pub fn shutdown(&self) -> bool {
        match self.0.upgrade() {
            Some(s) => {
                let live = !s.quit.load(Ordering::SeqCst);
                s.shutdown();
                live
            }
            None => false,
        }
    }

    /// Whether anything of the renderer is still alive (the `Hosted` or a hook of it).
    pub fn alive(&self) -> bool {
        self.0.strong_count() > 0
    }
}

impl Hosted {
    /// Read the presentation config and start the presenter (it draws nothing until a world
    /// is given).
    pub fn new(options: HostedOptions) -> Result<Hosted> {
        Self::with_placement(options, cubarium_session::HostedCpus::current(super::WORKER_RESERVE))
    }

    pub fn with_placement(options: HostedOptions, placement: cubarium_session::HostedCpus) -> Result<Hosted> {
        let cfg = load_config(&options.config)
            .with_context(|| format!("the presentation config {}", options.config.display()))?;
        // DEV-ROWS: the options the dev panel set this run, as if the file said so.
        let mut cfg = crate::voxel::live_option::overlay(cfg);
        let pins = cfg.figures.apply_env_overrides()?;
        let plan = PlanView::new(&cfg.plan);
        let rooted = |p: &Path| if p.is_relative() { options.root.join(p) } else { p.to_path_buf() };
        cfg.models_dir = rooted(&cfg.models_dir);
        cfg.render.fine.models_dir = rooted(&cfg.render.fine.models_dir);
        cfg.render.fine.plants_dir = rooted(&cfg.render.fine.plants_dir);
        cfg.render.fine.drone_dir = rooted(&cfg.render.fine.drone_dir);
        // SHREDDER-APP: the old form read into the frondgrazer's entry, then every rig rooted.
        cfg.render.fine.rigs = cfg.render.fine.rig_entries();
        cfg.render.fine.rig_dir = None;
        cfg.render.fine.rig_per_world = None;
        // Every folder a rig names, not just its own (the app runs in game/, so a relative one
        // left alone is looked for there): its age stages', its perched rig's and its other
        // bodies'. An empty folder means none and stays empty.
        let rooted_some = |p: &Path| if p.as_os_str().is_empty() { p.to_path_buf() } else { rooted(p) };
        for rig in cfg.render.fine.rigs.values_mut() {
            rig.dir = rooted(&rig.dir);
            rig.perched_dir = rooted_some(&rig.perched_dir);
            for stage in &mut rig.age_stages {
                stage.dir = rooted_some(&stage.dir);
            }
            for body in &mut rig.bodies {
                *body = rooted_some(body);
            }
        }
        cfg.render.buildings.models_dir = rooted(&cfg.render.buildings.models_dir);
        cfg.textures_dir = rooted(&cfg.textures_dir);
        let vine_fine = cfg.light.vine_fine;
        let sun_shadows = cfg.light.sun_shadows;
        let antialiasing = cfg.light.antialiasing;
        let render_ratio = cfg.light.taa_render_ratio;
        let smooth_resolve = cfg.light.smooth_resolve;
        let fsr_motion = cfg.light.fsr_motion;
        let hdr = cfg.light.hdr_output_config();
        let fine_sun = cfg.light.fine_sun;
        let fps = options.fps;
        let shared = Arc::new(Shared {
            warm_progress: Progress::default(),
            warm_on_open: AtomicBool::new(false),
            vine_aside: AtomicBool::new(false),
            fine_aside: AtomicBool::new(false),
            pace_meter: PaceMeter::default(),
            options,
            sensor: Mutex::new(cfg.sensor),
            cfg,
            pins,
            sink: Mutex::new(None),
            mailbox: Mailbox::default(),
            spare: Mutex::new(Vec::new()),
            clock: Mutex::new(Clock::still(0)),
            poses: Default::default(),
            pose_worker: Mutex::new(None),
            controls: Mutex::new(Controls { plan, view_x: 0, camera: None, highlight: None, motion: None, drawn: None, free: None, particles: None, fine: None, fine_detail: None, vine_fine, sun_shadows, antialiasing, render_ratio, smooth_resolve, fsr_motion, fine_draw: None, buildings: None, hdr, cover_far_px: None, fine_sun, opening: None }),
            pick: Mutex::new(None),
            figures: Mutex::new(None),
            stats: Mutex::new(HostedStats::default()),
            error: Mutex::new(None),
            fail_log: Mutex::new(FailLog::default()),
            fit_notes: Mutex::new(Vec::new()),
            core_wait: Mutex::new(CoreWait::default()),
            graphics: Mutex::new(Graphics::default()),
            generation: AtomicU64::new(0),
            baseline_s: std::sync::atomic::AtomicU32::new(1),
            quit: AtomicBool::new(false),
            unlit: AtomicBool::new(false),
            world_core_only: AtomicBool::new(false),
            core_only: AtomicBool::new(false),
            still_lighting: std::sync::atomic::AtomicU8::new(1),
            still_asked: AtomicU64::new(0),
            light_wait: Mutex::new(STATIC_LIGHT_WAIT),
            threads: Mutex::new(Vec::new()),
            free_pick: Mutex::new(None),
            plan_cells: Mutex::default(),
            free_shown: Mutex::new(None),
            free_bend: Mutex::new(Bend::default()),
            drone_face: Mutex::new((0, None)),
            drone_shown: AtomicBool::new(false),
            wheel_shown: Mutex::new(None),
            wheel_seen: Mutex::new(None),
            wheel_sees: AtomicBool::new(true),
            lane: PackLane::default(),
            packing: AtomicBool::new(false),
            core_job: Mutex::new(None),
            handoff: Mutex::new(None),
            pack_side: Mutex::new(None),
            handover: Handover::default(),
            prep_ctx: Mutex::new(PrepCtx::default()),
            pick_proj: Mutex::new(None),
            stand_ask: StandAsk::default(),
            pick_serial: AtomicU64::new(0),
            resend_planes: AtomicBool::new(false),
            count_ask: std::sync::atomic::AtomicU8::new(CountAsk::None as u8),
            census_waits: std::sync::atomic::AtomicU32::new(0),
            counts: Mutex::new(None),
            bell: Arc::default(),
            live: Mutex::new(None),
            shown_voxel_m: Mutex::new(None),
            fps_cap: AtomicU64::new(fps.to_bits()),
            #[cfg(test)]
            wait_probe: Mutex::default(),
        });
        let presenter = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("cubarium-hosted-presenter".into())
                .spawn(move || {
                    placement.place_presenter();
                    presenter_main(shared);
                })
                .context("spawning the presenter")?
        };
        shared.threads.lock().unwrap_or_else(|e| e.into_inner()).push(presenter);
        Ok(Hosted { shared })
    }

    /// A handle that stops this renderer from elsewhere ([`HostedStop`]).
    pub fn stopper(&self) -> HostedStop {
        HostedStop(Arc::downgrade(&self.shared))
    }

    /// The hook a session's loop runs this renderer from ([`cubarium_session::Session::set_hook`]).
    /// Starts the pack thread the hook's snapshots go to (once).
    pub fn hook(&self) -> Box<dyn LoopHook> {
        if !self.shared.packing.swap(true, Ordering::SeqCst) {
            self.spawn("cubarium-hosted-pack", pack_main);
        }
        // COVER-WIRE: `[render.meadow] cover_looks` has the copier read the cover looks' faces.
        let mut copier = SnapshotCopier::new(self.shared.cfg.pack.pore_sweep);
        copier.set_cover_looks(self.shared.cfg.render.meadow.cover_looks);
        copier.set_cover_drape(self.shared.cfg.render.meadow.cover_drape);
        Box::new(LiveHook {
            shared: self.shared.clone(),
            proj: None,
            owed: false,
            copier,
            feed: super::feed::FieldFeed::new(super::feed::shared_pool()),
            generation: 0,
            fed: false,
            ran: false,
        })
    }

    /// Draw one still world: candidate `index` of `source`, staged on a thread of its own
    /// (opening the renderer and the lit tier's sky plane take a moment). Its clock stands
    /// at its tick. A `queued` one (a thumbnail) waits its turn behind the other queued
    /// stagers of the process ([`StageTurns`]); one that is not (a candidate opened large,
    /// asked for by hand) starts at once.
    pub fn show_static(&self, source: CandidateSource, index: usize, queued: bool) {
        self.show_still(move || source.get(index), index, queued);
    }

    /// [`Hosted::show_static`] of the world `get` hands over (a test's own).
    fn show_still(&self, get: impl FnOnce() -> Option<Arc<Prepared>> + Send + 'static, index: usize, queued: bool) {
        let ticket = self.shared.warm_progress.begin();
        let asked = self.shared.still_asked.fetch_add(1, Ordering::SeqCst) + 1;
        let lighting = match self.shared.still_lighting.load(Ordering::SeqCst) {
            0 => StillLighting::Fast,
            _ => StillLighting::Refined,
        };
        self.spawn("cubarium-hosted-static", move |shared| {
            if let Err(e) = stage_static(shared, get, index, queued, asked, lighting, ticket) {
                shared.fail(e);
            }
        });
    }

    /// How still worlds shown from now on are lit ([`StillLighting`]); one already shown
    /// keeps its own.
    pub fn set_still_lighting(&self, lighting: StillLighting) {
        let n = match lighting {
            StillLighting::Fast => 0,
            StillLighting::Refined => 1,
        };
        self.shared.still_lighting.store(n, Ordering::SeqCst);
    }

    /// Run `work` on a thread of this renderer's own, joined by [`Shared::shutdown`]. Nothing
    /// runs after a shutdown, or when the thread can't be started (the failure is reported,
    /// and `work` is dropped here).
    fn spawn(&self, name: &str, work: impl FnOnce(&Arc<Shared>) + Send + 'static) {
        spawn_on(&self.shared, name, work);
    }

    /// The app warms immediately unless it is already loading a save. On the first
    /// open, supply the topology to the pending or already running compile.
    pub fn warm_for_view(&self, loading: bool) {
        self.shared.warm_on_open.store(true, Ordering::Relaxed);
        if !loading {
            self.warm_pipelines();
        }
    }

    /// Compile this config's shader pipelines in the background now (`super::warm`): the
    /// still terrain's first, then the rest. Once per process; returns at once. A renderer
    /// opened before they are done waits for the ones it needs instead of compiling them too.
    pub fn warm_pipelines(&self) -> bool {
        let key = super::warm::key_of(&self.shared.options.config, &self.shared.options.root);
        super::warm::start(key, &self.shared.live_cfg(), self.shared.options.screen)
    }

    /// First-frame work for the current world. One atomic read; no renderer locks.
    pub fn warm_progress(&self) -> WarmProgress {
        self.shared.warm_progress.snapshot()
    }

    /// The newest frame not yet taken.
    pub fn take_frame(&self) -> Option<HostedFrame> {
        let frame = self.shared.mailbox.take();
        if frame.as_ref().is_some_and(|f| f.handoff.is_some())
            && let Ok(mut s) = self.shared.stats.lock()
        {
            s.handoff_frames += 1;
        }
        frame
    }

    /// FRAME-HANDOFF: hand frames over through `handoff` from the next frame on (`None`: read
    /// them back, the default).
    pub fn set_handoff(&self, handoff: Option<Arc<dyn cubarium_gpu::handoff::FrameHandoff>>) {
        // PRESENT-PACE: a slot coming free wakes a presenter refused for want of one.
        if let Some(h) = &handoff {
            h.set_bell(Some(self.shared.bell.clone()));
        }
        if let Ok(mut h) = self.shared.handoff.lock() {
            let replaced = h.as_ref().is_some_and(|old| handoff.as_ref().is_none_or(|new| !Arc::ptr_eq(old, new)));
            *h = handoff;
            if replaced {
                self.shared.bell.ring();
            }
        }
    }

    /// Give a taken frame's buffer back for reuse.
    pub fn recycle(&self, frame: HostedFrame) {
        recycle_frame_bytes(&self.shared.spare, frame.rgba);
    }

    /// Turn the picture round the ring by `x` raster columns (the camera's pan, whole
    /// pixels; the app shifts the shown frame by the fraction).
    pub fn set_view_x(&self, x: i32) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.view_x = x;
        }
    }

    /// Camera coordinates are in the original overview raster, independent of detail.
    pub fn set_camera(&self, zoom: f32, center: [f32; 2], screen: (u32, u32)) {
        if !zoom.is_finite() || center.iter().any(|x| !x.is_finite()) { return; }
        if let Ok(mut c) = self.shared.controls.lock() {
            c.camera = Some(Camera { zoom: zoom.clamp(1.0, 4.0), center, screen });
        }
    }

    // --- the free camera (RC-GODOT) -------------------------------------------------------

    /// Ease into the colony's plan view or back to the lit world on the frame clock.
    pub fn set_plan_mode(&self, enabled: bool) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.plan.enabled = enabled;
        }
    }

    /// Select the treatment, including before enabling plan mode or attaching a world.
    pub fn set_plan_treatment(&self, treatment: PlanTreatment) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.plan.treatment = treatment;
        }
    }

    /// SHADE-LIVE: the solid treatment's share of the volumetric shading for this session,
    /// clamped to 0 to 1; the next frame draws with it, in or out of the plan view.
    pub fn set_plan_solid_shading(&self, share: f32) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.plan.set_solid_shading(share);
        }
    }

    /// The solid treatment's share in use: the one set, else the config's or the preset's.
    pub fn plan_solid_shading(&self) -> f32 {
        self.shared.controls.lock().map_or_else(
            |_| self.shared.cfg.plan.style(PlanTreatment::Solid).volumetric_shading,
            |c| c.plan.solid_shading(&self.shared.cfg.plan))
    }

    /// Draw through the free camera (the render core) or today's view (the default). The
    /// free camera starts where today's view is looking, and keeps its place while it is
    /// off; [`Hosted::free_reset`] frames it from today's view again.
    pub fn set_free(&self, on: bool) {
        if let Ok(mut c) = self.shared.controls.lock() {
            match (on, &mut c.free) {
                (true, None) => c.free = Some(FreeState::fresh(self.shared.options.screen, self.shared.free_look(&c))),
                // A torus world has no fixed view (WRAP-APP), nor any world of a renderer
                // drawing through the core only (APP-LOCKED-ORTHO): the free camera stays.
                (false, Some(_)) if self.free_only() => {}
                (false, Some(_)) => c.free = None,
                _ => return,
            }
            self.shared.bell.ring();
        }
    }

    pub fn free_on(&self) -> bool {
        self.shared.controls.lock().is_ok_and(|c| c.free.is_some())
    }

    /// Whether the world staged is drawn through the free camera only (a torus: WRAP-APP, his
    /// 2026-10-23 call). The app hides the fixed view's toggle while it is; `set_free(false)`
    /// does nothing then.
    pub fn free_only(&self) -> bool {
        self.shared.world_core_only.load(Ordering::SeqCst) || self.shared.core_only.load(Ordering::SeqCst)
    }

    /// **APP-LOCKED-ORTHO** (Wrysk 2026-10-25): draw every world through the render core, a
    /// strip as a torus is drawn. On: it opens in the free camera, `set_free(false)` does
    /// nothing, the fixed view's read-back ring is not made, and no frame of a world is handed
    /// over before the core's first of it. The app's view sets it before its world; the LED
    /// cube, the Tachyon panel and the CLI never do, and keep the fixed view. A world
    /// packed for the core stays core-only until replaced.
    pub fn set_core_only(&self, on: bool) {
        self.shared.core_only.store(on, Ordering::SeqCst);
        if on {
            self.set_free(true);
        }
    }

    fn with_free(&self, f: impl FnOnce(&mut FreeState)) {
        if let Ok(mut c) = self.shared.controls.lock()
            && let Some(fs) = c.free.as_mut()
        {
            f(fs);
        }
    }

    fn with_rig(&self, f: impl FnOnce(&mut FreeRig, (u32, u32))) {
        self.with_free(|fs| {
            let size = fs.drawn;
            if let Some(r) = fs.rig.as_mut() {
                f(r, size);
            }
        });
    }

    /// RELAX-LOOK (a development hook for captures): the free camera at `cam` at once, asked
    /// and drawn (no ease), so pictures taken apart are of the very same view. Off a framed
    /// camera (before the first free frame) it does nothing.
    pub fn free_place(&self, cam: CoreCamera) {
        self.with_free(|fs| {
            if let Some(r) = fs.rig.as_mut() {
                if fs.look.temporal.is_some() && r.current != cam {
                    fs.look.camera_epoch = fs.look.camera_epoch.wrapping_add(1);
                }
                r.target = cam;
                r.current = cam;
            }
        });
    }

    /// Frame the free camera from today's view again, on the next frame. A loaded world's
    /// pose not yet taken ([`Self::free_open_at`]) is dropped.
    pub fn free_reset(&self) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.opening = None;
        }
        self.with_free(|fs| {
            if fs.look.temporal.is_some() { fs.look.camera_epoch = fs.look.camera_epoch.wrapping_add(1); }
            fs.rig = None;
            fs.follow = None;
        });
    }

    /// The picture's size, pixels (the app's view).
    pub fn free_set_size(&self, size: (u32, u32)) {
        self.with_free(|fs| fs.size = (size.0.max(1), size.1.max(1)));
    }

    /// Turn by `dyaw` and tilt by `dpitch` degrees, about the focus (the keys' turn).
    pub fn free_orbit(&self, dyaw: f32, dpitch: f32) {
        if dyaw.is_finite() && dpitch.is_finite() {
            self.with_rig(|r, _| r.orbit(dyaw, dpitch));
        }
    }

    /// ORBIT-PIVOT (Wrysk, 2026-11-02: "when you right click, a ray is cast to whatever terrain
    /// youre mouse is on and thats what the camera orbits around"): an orbit drag is pressed at
    /// picture pixel `at` (`None`: off the picture). Its pivot is the surface point the newest
    /// pick read there ([`FreePick::pivot_for`]); sky, off the picture, following an animal or
    /// locked, there is none and the drag turns about the focus. When the newest pick is of
    /// another pixel, the drag holds its turn back until a pick of the press pixel lands (the
    /// app keeps the cursor there while it drags), at most [`free_cam::PIVOT_WAIT_S`].
    pub fn free_orbit_begin(&self, at: Option<(u32, u32)>) {
        let pick = self.free_pick();
        let wraps = self.free_wraps();
        let bend = self.free_bend();
        self.with_free(|fs| {
            fs.grab = None;
            let fixed = fs.follow.is_some() || wraps.is_none();
            let Some(r) = fs.rig.as_mut() else { return };
            r.bend = bend;
            let found = match at {
                // DRONE: the drag turns about the eye; no pivot to wait for.
                _ if r.drone => Some(None),
                Some(at) if !fixed && r.lock.is_none() => pick.and_then(|p| p.pivot_for(at)),
                _ => Some(None),
            };
            r.grab(found.flatten(), wraps.unwrap_or_default());
            if let (None, Some(at)) = (found, at) {
                fs.grab = Some(GrabWait { at, since: Instant::now(), owed: (0.0, 0.0) });
            }
        });
    }

    /// DRONE (Wrysk 2026-12-09, card 20261209-66wk9 A): fly the free camera like a first-person
    /// drone (`true`: turns pivot on the eye, [`Self::free_fly`] moves it) or orbit it as ever.
    /// Stops following. Returns whether the camera is now as asked: `false` while there is no
    /// framed camera yet, or it is locked or orthographic.
    pub fn free_set_drone(&self, on: bool) -> bool {
        let mut done = false;
        self.with_free(|fs| {
            fs.grab = None;
            if let Some(r) = fs.rig.as_mut() {
                done = r.set_drone(on);
                if done && on {
                    fs.follow = None;
                }
            }
        });
        done
    }

    /// DRONE-THIRD (Wrysk, card 20261209-s5pmk): see the drone from behind (`true`) or fly in
    /// first person. Returns whether the view is now as asked: `false` off drone mode.
    pub fn free_set_third(&self, on: bool) -> bool {
        let mut done = false;
        self.with_free(|fs| {
            if let Some(r) = fs.rig.as_mut() {
                done = r.set_third(on);
            }
        });
        done
    }

    /// DRONE-THIRD: whether the drone is seen from behind.
    pub fn free_third(&self) -> bool {
        self.shared.controls.lock().is_ok_and(|c| c.free.is_some_and(|f| f.rig.is_some_and(|r| r.drone && r.third)))
    }

    /// DRONE-THIRD: where the drone is (the drawn first-person eye, world voxels) while it is
    /// seen from behind.
    pub fn free_drone_at(&self) -> Option<[f32; 3]> {
        self.shared.controls.lock().ok()?.free?.rig?.drone_at().map(|(p, _)| p)
    }

    /// DRONE-THIRD: whether the newest free frame drew the drone.
    pub fn free_drone_shown(&self) -> bool {
        self.shared.drone_shown.load(Ordering::SeqCst)
    }

    /// DRONE-THIRD: whether the newest shown free frame's eye is clear of the terrain by the
    /// eye's clearance ([`free_cam::clear::Clearance::clear`]; `None`: no frame or no map yet).
    pub fn free_shown_clear(&self) -> Option<bool> {
        use cubarium_gpu::wgpu_backend::render_core::camera::visible_top;
        let (cam, _) = (*self.shared.free_shown.lock().ok()?)?;
        let map = self.pick_map()?;
        let rule = free_cam::clear::Clearance::new(Some(&*map as &dyn free_cam::clear::EyeTerrain), free_cam::clear::EYE_CLEARANCE, visible_top(cam.slice, map.height));
        Some(rule.clear(cam.eye()))
    }

    /// DRONE-THIRD: the drone's face, an image of [`crate::voxel::drone::FACE_W`] x
    /// [`crate::voxel::drone::FACE_H`] RGBA8 pixels, row 0 at the top, column 0 on the left as
    /// one faces the drone; a pixel at least half opaque glows its colour, the rest is the
    /// glass (`None`: all glass). Drawn from the next frame. `false`: the wrong size.
    pub fn set_drone_face(&self, rgba: Option<Vec<u8>>) -> bool {
        let n = (crate::voxel::drone::FACE_W * crate::voxel::drone::FACE_H * 4) as usize;
        if rgba.as_ref().is_some_and(|p| p.len() != n) {
            return false;
        }
        let Ok(mut face) = self.shared.drone_face.lock() else { return false };
        if face.1 != rgba {
            face.0 += 1;
            face.1 = rgba;
        }
        true
    }

    /// DRONE: fly the eye `right`, `up` and `forward` voxels (right level as the camera faces,
    /// up straight up, forward along the look), kept out of the terrain by the eye's clearance
    /// (CAM-COLLIDE). Off drone mode it does nothing. Returns how far the eye went, voxels.
    pub fn free_fly(&self, right: f32, up: f32, forward: f32) -> f32 {
        use cubarium_gpu::wgpu_backend::render_core::camera::visible_top;
        let map = self.pick_map();
        let mut flown = 0.0;
        self.with_free(|fs| {
            let Some(r) = fs.rig.as_mut().filter(|r| r.drone) else { return };
            let rule = match (fs.collide, map.as_deref()) {
                (Collide::Clear { clearance }, Some(m)) if clearance > 0.0 => Some(free_cam::clear::Clearance::new(
                    Some(m as &dyn free_cam::clear::EyeTerrain), clearance, visible_top(r.target.slice, m.height))),
                _ => None,
            };
            flown = r.drone_fly(right, up, forward, rule.as_ref());
        });
        flown
    }

    /// DRONE-FEEL (Wrysk 2026-12-09): the eye's height above the first solid cell under it in
    /// its own column, voxels ([`free_cam::clear::height_above`] over the terrain the clearance
    /// reads, held under the visible top); above the world's floor with no map yet; 0 with no
    /// framed camera. The view flies faster the higher it is.
    pub fn free_drone_height(&self) -> f32 {
        use cubarium_gpu::wgpu_backend::render_core::camera::visible_top;
        let map = self.pick_map();
        let mut h = 0.0;
        self.with_free(|fs| {
            let Some(r) = fs.rig.as_ref() else { return };
            let eye = r.target.eye();
            h = match map.as_deref() {
                Some(m) => free_cam::clear::height_above(
                    Some(m as &dyn free_cam::clear::EyeTerrain), eye, visible_top(r.target.slice, m.height)),
                None => free_cam::clear::height_above(None, eye, 0),
            };
        });
        h
    }

    /// ORBIT-PIVOT: an orbit drag's turn by `dyaw` and tilt by `dpitch` degrees, about the
    /// pivot its press found ([`Self::free_orbit_begin`]), else about the focus.
    pub fn free_orbit_drag(&self, dyaw: f32, dpitch: f32) {
        if dyaw.is_finite() && dpitch.is_finite() {
            self.settle_grab((dyaw, dpitch), false);
        }
    }

    /// ORBIT-PIVOT: the orbit drag is let go. A turn still held back is made now, about the
    /// pivot if the newest pick names it, else about the focus.
    pub fn free_orbit_end(&self) {
        self.settle_grab((0.0, 0.0), true);
        self.with_rig(|r, _| r.let_go());
    }

    /// Turn the drag by `turn`, settling a pivot still waited for: found by now, or given up
    /// (`last`, or [`free_cam::PIVOT_WAIT_S`] gone), the turn held back is made with it.
    fn settle_grab(&self, turn: (f32, f32), last: bool) {
        let pick = self.free_pick();
        let wraps = self.free_wraps();
        let bend = self.free_bend();
        self.with_free(|fs| {
            let fixed = fs.follow.is_some() || wraps.is_none();
            let Some(r) = fs.rig.as_mut() else { return };
            r.bend = bend;
            let Some(mut g) = fs.grab.take() else {
                r.drag_orbit(turn.0, turn.1);
                return;
            };
            g.owed = (g.owed.0 + turn.0, g.owed.1 + turn.1);
            let found = if fixed { Some(None) } else { pick.and_then(|p| p.pivot_for(g.at)) };
            let given_up = last || g.since.elapsed().as_secs_f32() >= free_cam::PIVOT_WAIT_S;
            match found.or(given_up.then_some(None)) {
                Some(p) => {
                    r.grab(p, wraps.unwrap_or_default());
                    r.drag_orbit(g.owed.0, g.owed.1);
                }
                None => fs.grab = Some(g),
            }
        });
    }

    /// HORIZON: the bend the newest free frame was drawn under (its strength; flat before
    /// one, on a ring, or with a flat horizon).
    fn free_bend(&self) -> Bend {
        self.shared.free_bend.lock().map_or(Bend::default(), |b| *b)
    }

    /// The ways the world shown repeats (`None` before one is shown).
    fn free_wraps(&self) -> Option<free_cam::Wraps> {
        self.shared.pick.lock().ok().and_then(|m| m.as_ref().map(|m| m.wraps()))
    }

    /// Zoom by `factor` (under 1 moves in) toward the focus.
    pub fn free_zoom(&self, factor: f32) {
        if factor.is_finite() && factor > 0.0 {
            self.with_rig(|r, _| r.zoom_by(factor));
        }
    }

    /// The wheel aims at what the middle of the delivered picture shows: the terrain there, or
    /// a plant or an animal in front of it (CAM-COLLIDE). It comes no nearer than `ZOOM_MIN`
    /// from that, nor than the eye's clearance lets it ([`free_cam::Collide::Clear`]).
    /// Following keeps the animal as the focus, and orthographic zoom scales the view.
    pub fn free_wheel_zoom(&self, factor: f32) {
        use cubarium_gpu::wgpu_backend::render_core::camera::{ZOOM_MIN, visible_top};
        if !factor.is_finite() || factor <= 0.0 { return; }
        let shown = self.shared.wheel_shown.lock().ok().and_then(|s| *s);
        let seen = self.shared.wheel_seen.lock().ok().and_then(|s| *s).filter(|_| self.shared.wheel_sees.load(Ordering::Relaxed));
        let map = self.pick_map();
        let shape = self.free_bend();
        self.with_free(|fs| {
            let Some(r) = fs.rig.as_mut() else { return };
            r.bend = shape;
            if fs.follow.is_none() && r.lock.is_none() && fs.perspective
                && let Some((cam, size)) = shown
                && matches!(cam.projection, cubarium_gpu::wgpu_backend::render_core::Projection::Perspective { .. })
                && let Some(m) = map
                && let Some(distance) = match (m.middle_ground(cam, size, self.shared.bend_for(&cam)), seen) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                }
            {
                let distance = distance.max(f32::EPSILON);
                let nearest = match fs.collide {
                    Collide::Clear { clearance } if clearance > 0.0 => {
                        let rule = free_cam::clear::Clearance::new(Some(&*m as &dyn free_cam::clear::EyeTerrain), clearance, visible_top(cam.slice, m.height));
                        let go = (distance - ZOOM_MIN).max(0.0);
                        (distance - rule.reach(cam.eye(), cam.basis().0, go)).max(ZOOM_MIN)
                    }
                    _ => ZOOM_MIN,
                };
                r.zoom_to_ground_near(cam, distance, factor, m.wraps(), nearest);
                fs.wheel_hold = Some(nearest);
            } else {
                r.zoom_by(factor);
                fs.wheel_hold = None;
            }
        });
    }

    /// ZOOM-LATCH (Wrysk, 2026-12-05: the zoom "takes the new raycast point (or object) as the
    /// reference anchor and gets all glitchy"): a wheel notch of a gesture already running. The
    /// view calls this instead of [`Self::free_wheel_zoom`] while the pointer is still and the
    /// wheel has not gone quiet (`game/world/world_view.gd`, `ZOOM_ANCHOR_MOVE_PX` and
    /// `ZOOM_ANCHOR_QUIET_S`). It zooms about the anchor the gesture's first notch picked, which
    /// that notch made the focus, and does not aim again, so neither the ease's lag nor a plant
    /// or an animal coming into the middle moves it. With no anchor held (the first notch found
    /// no ground, or the view is following, locked or orthographic) it is a plain zoom about
    /// the focus, as such a first notch was.
    pub fn free_wheel_zoom_held(&self, factor: f32) {
        if !factor.is_finite() || factor <= 0.0 { return; }
        self.with_free(|fs| {
            let Some(r) = fs.rig.as_mut() else { return };
            match fs.wheel_hold {
                Some(nearest) if fs.follow.is_none() && r.lock.is_none() && fs.perspective => r.zoom_held(factor, nearest),
                _ => r.zoom_by(factor),
            }
        });
    }

    /// CAM-COLLIDE (a development hook for before-and-after captures): the wheel counts a plant
    /// or an animal the middle shows (`true`, the default) or terrain alone (`false`, before).
    pub fn free_set_wheel_sees(&self, on: bool) {
        self.shared.wheel_sees.store(on, Ordering::Relaxed);
    }

    /// CAM (Wrysk, 2026-12-01: "panning should feel 1:1 with the mouse movement at all zoom
    /// levels"): a pan drag is pressed at picture point `at` (pixels). The point it holds under
    /// the cursor comes from a pick of that exact pixel in the view shown, or the terrain the
    /// press ray in that view first meets ([`PickMap::march`]). Sky uses the shown focus's
    /// level. A press does not stop following (it may be a click).
    pub fn free_pan_begin(&self, at: (f32, f32)) {
        if !(at.0.is_finite() && at.1.is_finite()) {
            return;
        }
        let shown = self.shared.free_shown.lock().ok().and_then(|s| *s);
        let pick = self.free_pick();
        let map = self.shared.pick.lock().ok().and_then(|p| p.clone());
        let wraps = map.as_ref().map(|m| m.wraps()).unwrap_or_default();
        let shape = self.free_bend();
        self.with_free(|fs| {
            let Some(r) = fs.rig.as_mut() else { return };
            r.bend = shape;
            let (cam, size) = shown.unwrap_or_else(|| (r.camera(), fs.drawn));
            let q = [at.0, at.1];
            let px = (at.0 >= 0.0 && at.1 >= 0.0).then(|| (at.0 as u32, at.1 as u32));
            // HORIZON: the point drawn under the press, as the world point it is of.
            let bend = shape.centred([cam.focus[0], cam.focus[2]]);
            let drawn = match pick.filter(|p| Some(p.at) == px && p.cam == cam && p.size == size) {
                Some(p) => p.surface_point(),
                None => map.as_ref().and_then(|m| {
                    let (o, d, reach) = cam.ray(q, size);
                    m.march_bent(o, d, reach, bend).map(|t| [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t])
                }),
            };
            let surface = drawn.map(|p| bend.unbent(p));
            r.pan_grab_from(cam, q, surface, size, wraps);
        });
    }

    /// CAM: the pan drag's cursor is at picture point `at` (pixels): the point its press holds
    /// goes under it. Stops following.
    pub fn free_pan_to(&self, at: (f32, f32)) {
        if at.0.is_finite() && at.1.is_finite() {
            let bend = self.free_bend();
            self.with_free(|fs| {
                fs.follow = None;
                let size = fs.drawn;
                if let Some(r) = fs.rig.as_mut() {
                    r.bend = bend;
                    r.pan_to([at.0, at.1], size);
                }
            });
        }
    }

    /// CAM: the pan drag is let go.
    pub fn free_pan_end(&self) {
        self.with_rig(|r, _| r.pan_let_go());
    }

    /// A drag of `(dx, dy)` picture pixels: the ground at the focus follows the cursor. Stops
    /// following. (The app's drag holds the point pressed on: [`Self::free_pan_begin`].)
    pub fn free_pan_pixels(&self, dx: f32, dy: f32) {
        if dx.is_finite() && dy.is_finite() {
            self.with_free(|fs| {
                fs.follow = None;
                let size = fs.drawn;
                if let Some(r) = fs.rig.as_mut() {
                    r.pan_pixels(dx, dy, size);
                }
            });
        }
    }

    /// Move `right` and `forward` picture heights over the ground. Stops following. CAM: a
    /// picture height at the terrain the middle of the picture shows (its ray marched through
    /// the world's solid cells, [`PickMap::march`]), so that ground crosses the picture at the
    /// same rate at every zoom; at the focus when the middle shows none.
    pub fn free_pan_views(&self, right: f32, forward: f32) {
        if !(right.is_finite() && forward.is_finite()) {
            return;
        }
        let mut ray = None;
        self.with_rig(|r, size| ray = Some((r.middle_ray(size), r.target.focus)));
        let map = self.shared.pick.lock().ok().and_then(|p| p.clone());
        // HORIZON: the surface the middle shows as drawn (its distance along the drawn ray).
        let shape = self.free_bend();
        let depth = ray.zip(map).and_then(|(((o, d, reach), f), m)| m.march_bent(o, d, reach, shape.centred([f[0], f[2]])));
        self.with_free(|fs| {
            fs.follow = None;
            if let Some(r) = fs.rig.as_mut() {
                r.pan_views_at(right, forward, depth);
            }
        });
    }

    /// Step the max visible level by `steps` (positive shows more; the first step down cuts
    /// the highest solid level). Returns the level now shown, `None` for all.
    pub fn free_step_slice(&self, steps: i32) -> Option<i32> {
        let top = self.shared.pick.lock().ok().and_then(|p| p.clone()).map_or(0, |m| top_solid(&m));
        let mut out = None;
        self.with_rig(|r, _| {
            let next = free_cam::step_slice(r.target.slice, steps, top);
            r.set_slice(next);
            out = next;
        });
        out
    }

    /// Hide everything above `level`, or show all.
    pub fn free_set_slice(&self, level: Option<i32>) {
        self.with_rig(|r, _| r.set_slice(level));
    }

    /// Perspective (the default) or orthographic, for the free camera; a locked view stays
    /// orthographic and takes it when unlocked.
    pub fn free_set_perspective(&self, perspective: bool) {
        self.with_free(|fs| {
            fs.perspective = perspective;
            if let Some(r) = fs.rig.as_mut()
                && r.lock.is_none()
            {
                r.set_perspective(perspective);
            }
        });
    }

    /// APP-LOCKED-ORTHO: lock the view (`true`: orthographic, from the cardinal side nearest
    /// where it looks, at the fixed view's elevation; [`free_cam::Locked`]) or free it where it
    /// looks (`false`: orbit and tilt free, in perspective unless asked otherwise). Kept for a
    /// camera framed afresh (a new world, [`Self::free_reset`]).
    pub fn free_set_locked(&self, locked: bool) {
        self.with_free(|fs| {
            fs.locked = locked;
            let (elevation, perspective) = (fs.elevation_deg, fs.perspective);
            if let Some(r) = fs.rig.as_mut() {
                if locked { r.lock(elevation) } else { r.unlock(perspective) }
            }
        });
    }

    /// Locked: turn `steps` quarter turns to the next side (positive toward +x), easing.
    pub fn free_turn_side(&self, steps: i32) {
        self.with_rig(|r, _| r.turn_side(steps));
    }

    /// Locked: look straight down (`true`) or from the side again (`false`).
    pub fn free_set_top(&self, top: bool) {
        self.with_rig(|r, _| r.set_top(top));
    }

    /// The locked view (`None`: free, off, or not framed yet).
    pub fn free_lock(&self) -> Option<free_cam::Locked> {
        self.shared.controls.lock().ok()?.free?.rig?.lock
    }

    /// Whether the view is asked locked ([`Self::free_set_locked`]), framed yet or not.
    pub fn free_locked(&self) -> bool {
        self.shared.controls.lock().is_ok_and(|c| c.free.is_some_and(|f| f.locked))
    }

    pub fn set_vine_fine(&self, enabled: bool) {
        if let Ok(mut c) = self.shared.controls.lock() { c.vine_fine = enabled; }
        self.shared.bell.ring();
    }

    pub fn vine_fine(&self) -> bool {
        self.shared.controls.lock().unwrap_or_else(|e| e.into_inner()).vine_fine
    }

    pub fn set_sun_shadows(&self, choice: cubarium_voxel::registry::SunShadows) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.sun_shadows = choice;
            if let Some(free) = &mut c.free {
                free.look.sun = free_cam::sun_path(choice);
            }
        }
        self.shared.bell.ring();
    }

    /// FAR-LOOKS: set `[render.meadow] cover_far_px` live (`0` off: today's three levels).
    pub fn set_cover_far_px(&self, px: f32) {
        let px = if px.is_finite() && px > 0.0 { px } else { 0.0 };
        if let Ok(mut c) = self.shared.controls.lock() {
            c.cover_far_px = Some(px);
            if let Some(free) = &mut c.free {
                free.look.meadow.cover_far_px = px;
            }
        }
        self.shared.bell.ring();
    }

    /// FAR-LOOKS: set `[light] fine_sun` live (`march` or `hardware`).
    pub fn set_fine_sun(&self, choice: cubarium_voxel::registry::FineSun) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.fine_sun = choice;
            if let Some(free) = &mut c.free {
                free.look.fine_sun = match choice {
                    cubarium_voxel::registry::FineSun::March => cubarium_gpu::wgpu_backend::render_core::FineSun::March,
                    cubarium_voxel::registry::FineSun::Hardware => cubarium_gpu::wgpu_backend::render_core::FineSun::Hardware,
                };
            }
        }
        self.shared.bell.ring();
    }

    pub fn set_antialiasing(&self, mode: cubarium_voxel::registry::Antialiasing) {
        self.change_sampling(Some(mode), None);
    }

    pub fn set_render_ratio(&self, ratio: f32) {
        if (1.0..=2.0).contains(&ratio) {
            self.change_sampling(None, Some(ratio));
        }
    }

    /// FSR-PORT: resolve Smooth's frames by the game's own resolve or by AMD's FSR (a trial
    /// switch, not in the settings menu). Kept while the free camera is away, as the
    /// antialiasing choice is; a change starts history cold.
    pub fn set_smooth_resolve(&self, resolve: cubarium_voxel::registry::SmoothResolve) {
        let mut c = self.shared.controls.lock().unwrap_or_else(|e| e.into_inner());
        let changed = resolve != c.smooth_resolve;
        c.smooth_resolve = resolve;
        let motion = c.fsr_motion;
        if let Some(free) = &mut c.free {
            let cfg = &self.shared.cfg;
            cfg.light.apply_smooth_resolve(&mut free.look, resolve, motion, self.shared.voxel_m(cfg) as f32);
            if changed { free.look.camera_epoch = free.look.camera_epoch.wrapping_add(1); }
        }
        drop(c);
        self.shared.bell.ring();
    }

    /// PLANT-MV: what FSR's motion vectors hold, the camera's alone or the plants' own too (a
    /// trial switch for comparing them, not in the settings menu). Kept while the free camera
    /// is away; a change starts history cold.
    pub fn set_fsr_motion(&self, motion: cubarium_voxel::registry::FsrMotion) {
        let mut c = self.shared.controls.lock().unwrap_or_else(|e| e.into_inner());
        let changed = motion != c.fsr_motion;
        c.fsr_motion = motion;
        let resolve = c.smooth_resolve;
        if let Some(free) = &mut c.free {
            let cfg = &self.shared.cfg;
            cfg.light.apply_smooth_resolve(&mut free.look, resolve, motion, self.shared.voxel_m(cfg) as f32);
            if changed { free.look.camera_epoch = free.look.camera_epoch.wrapping_add(1); }
        }
        drop(c);
        self.shared.bell.ring();
    }

    pub fn fsr_motion(&self) -> cubarium_voxel::registry::FsrMotion {
        self.shared.controls.lock().unwrap_or_else(|e| e.into_inner()).fsr_motion
    }

    pub fn smooth_resolve(&self) -> cubarium_voxel::registry::SmoothResolve {
        self.shared.controls.lock().unwrap_or_else(|e| e.into_inner()).smooth_resolve
    }

    /// FSR-ON: what really resolved the free camera's last Smooth frame, `"fsr"` or `"own"`:
    /// the game's own where FSR cannot run on this device, whatever [`Self::smooth_resolve`]
    /// asks. `None` before a Smooth frame or while the frames are not Smooth's.
    pub fn smooth_resolve_drawn(&self) -> Option<&'static str> {
        let sink = self.shared.sink.lock().ok()?;
        sink.as_ref()?.sink.core.as_ref()?.0.smooth_resolve_drawn()
    }

    // Keep preferences even while the free camera is away. Install both together so a
    // presenter sees one coherent look, and cut history even after a quick switch back.
    fn change_sampling(&self, mode: Option<cubarium_voxel::registry::Antialiasing>, ratio: Option<f32>) {
        let mut c = self.shared.controls.lock().unwrap_or_else(|e| e.into_inner());
        let mode = mode.unwrap_or(c.antialiasing);
        let ratio = ratio.unwrap_or(c.render_ratio);
        let changed = (mode, ratio) != (c.antialiasing, c.render_ratio);
        c.antialiasing = mode;
        c.render_ratio = ratio;
        if let Some(free) = &mut c.free {
            self.shared.cfg.light.apply_antialiasing(&mut free.look, mode, ratio);
            if changed { free.look.camera_epoch = free.look.camera_epoch.wrapping_add(1); }
        }
        drop(c);
        self.shared.bell.ring();
    }

    pub fn sampling(&self) -> (cubarium_voxel::registry::Antialiasing, f32) {
        let c = self.shared.controls.lock().unwrap_or_else(|e| e.into_inner());
        (c.antialiasing, c.render_ratio)
    }

    pub fn sun_shadows(&self) -> cubarium_voxel::registry::SunShadows {
        self.shared.controls.lock().unwrap_or_else(|e| e.into_inner()).sun_shadows
    }

    /// HDR-OUTPUT: switch HDR display output and tone-step knobs live (`enabled = false` returns
    /// to SDR `Rgba8UnormSrgb` unchanged).
    pub fn set_hdr_output(&self, hdr: cubarium_gpu::wgpu_backend::render_core::hdr::HdrOutput) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.hdr = hdr;
            if let Some(free) = &mut c.free {
                free.look.hdr = hdr;
            }
        }
        self.shared.bell.ring();
    }

    /// HDR-OUTPUT: current HDR display output settings.
    pub fn hdr_output(&self) -> cubarium_gpu::wgpu_backend::render_core::hdr::HdrOutput {
        self.shared.controls.lock().unwrap_or_else(|e| e.into_inner()).hdr
    }

    /// How the core draws (edge rules, antialiasing).
    pub fn free_set_look(&self, look: CoreLook) {
        self.with_free(|fs| fs.look = look);
    }

    /// DEV-ROWS: set presentation option `key` (its dotted config path) to `value`, checked
    /// as the config file's would be ([`live_option::set`]). The free camera's rock, meadow,
    /// horizon and torus haze take it from the next picture; any other option the next
    /// world opened takes ([`live_option::reach`]). Every renderer started afterwards in
    /// this process starts with it ([`live_option::remember`]).
    pub fn set_option(&self, key: &str, value: toml::Value) -> Result<live_option::Reach> {
        use live_option::Reach;
        let next = live_option::set(&self.shared.live_cfg(), key, value.clone())?;
        let reach = live_option::reach(key);
        match reach {
            Reach::Rock => {
                let rock = next.render.rock_draw()?;
                self.free_edit_look(|l| l.rock = rock);
            }
            Reach::Meadow => {
                let mut look = CoreLook::default();
                next.render.apply_meadow(&mut look)?;
                self.free_edit_look(|l| l.meadow = look.meadow);
            }
            Reach::Horizon | Reach::Haze => {
                let voxel_m = self.shared.voxel_m(&next);
                let horizon = crate::sink::gpu::voxel::horizon_of(&next.light, voxel_m);
                self.free_edit_look(|l| l.horizon = horizon);
                if let Ok(mut st) = self.shared.sink.lock()
                    && let Some(st) = st.as_mut()
                {
                    st.sink.set_torus_view(&next.light, voxel_m)?;
                }
            }
            Reach::Hdr => {
                self.set_hdr_output(next.light.hdr_output_config());
            }
            Reach::Sensor => {
                if let Ok(mut s) = self.shared.sensor.lock() {
                    *s = next.sensor;
                }
            }
            Reach::Restart => {}
        }
        if let Ok(mut live) = self.shared.live.lock() {
            *live = Some(next);
        }
        live_option::remember(key, value);
        Ok(reach)
    }

    /// DEV-ROWS: presentation option `key`'s value in force (as set by [`Self::set_option`]
    /// or the config file); `None`: no such option.
    pub fn option(&self, key: &str) -> Option<toml::Value> {
        live_option::get(&self.shared.live_cfg(), key)
    }

    /// DEV-ROWS: draw at most `fps` pictures a second (1..=1000) from the presenter's next
    /// pass, in place of [`HostedOptions::fps`].
    pub fn set_fps_cap(&self, fps: f64) {
        if fps.is_finite() {
            self.shared.fps_cap.store(fps.clamp(1.0, 1000.0).to_bits(), Ordering::Relaxed);
            self.shared.bell.ring();
        }
    }

    /// DEV-ROWS: the most pictures a second the presenter draws.
    pub fn fps_cap(&self) -> f64 {
        f64::from_bits(self.shared.fps_cap.load(Ordering::Relaxed))
    }

    /// The look the free camera draws with (`None` while it is off).
    pub fn free_look(&self) -> Option<CoreLook> {
        self.shared.controls.lock().ok()?.free.map(|fs| fs.look)
    }

    /// How the drawn camera keeps its eye above the terrain under it: a **study choice**
    /// for Wrysk (APP-FRAME; [`free_cam::COLLIDE`] by default).
    pub fn free_set_collide(&self, collide: Collide) {
        self.with_free(|fs| fs.collide = collide);
    }

    /// VINE-ASIDE: choose the free camera's vine copies on the lister thread (`true`: the app's,
    /// no picture waits for the choice) or on the picture thread for each picture (`false`,
    /// the default: tools and captures, exact for every picture). `CUBARIUM_VINE_LISTS=sync|aside`
    /// overrides it.
    pub fn free_set_vine_lists(&self, aside: bool) {
        self.shared.vine_aside.store(aside, Ordering::Relaxed);
    }

    /// FINE-ASIDE: make the free camera's fine static list (plants, cover bricks, buildings)
    /// on the lister thread (`true`: the app's; each picture draws the newest list made for a
    /// guard round a recent camera) or on the picture thread for each picture (`false`, the
    /// default: tools and captures). `CUBARIUM_FINE_LISTS=sync|aside` overrides it.
    pub fn free_set_fine_lists(&self, aside: bool) {
        self.shared.fine_aside.store(aside, Ordering::Relaxed);
    }

    /// Read each free frame back synchronously (`true`: the fallback, a frame's picture
    /// with no latency, the presenter waiting for the GPU) or through the asynchronous ring
    /// (`false`, the default).
    pub fn free_set_sync(&self, sync: bool) {
        self.with_free(|fs| fs.sync = sync);
    }

    /// Change part of how the core draws, keeping the rest (the primary, say:
    /// `|l| l.primary = Primary::Ray`).
    pub fn free_edit_look(&self, f: impl FnOnce(&mut CoreLook)) {
        self.with_free(|fs| f(&mut fs.look));
    }

    /// Select temporal sampling using the desktop config's render ratio and history controls.
    pub fn free_enable_temporal(&self) {
        self.free_edit_look(|look| self.shared.cfg.light.apply_temporal(look));
    }

    /// Keep animal `id` at the focus, easing (`None`: stop).
    pub fn free_follow(&self, id: Option<u64>) {
        self.with_free(|fs| fs.follow = id);
    }

    /// SENSOR: the animal picked on the drone's screen (`None`: none), which the drone's sensor
    /// view looks for at any range.
    pub fn free_sensor_pick(&self, id: Option<u64>) {
        self.with_free(|fs| fs.sensor_pick = id);
    }

    /// The cursor, picture pixels (`None`: off the view), and the pick radius round it.
    pub fn free_set_pointer(&self, at: Option<(u32, u32)>, radius: f32) {
        self.with_free(|fs| fs.pointer = at.map(|(x, y)| (x, y, radius.max(0.0))));
    }

    /// What the cursor was over in the newest frame picked (a frame behind the cursor).
    pub fn free_pick(&self) -> Option<FreePick> {
        *self.shared.free_pick.lock().ok()?
    }

    /// CAM-POSE: open the next world installed at `pose` (a loaded save's orbit pose): its free
    /// camera is framed there on its first frame, unless the pose does not fit that world or the
    /// view is locked or orthographic ([`OrbitPose::camera_in`]); then it is framed as ever.
    /// Asked before the load is sent, so the world drawn now never takes it. `None` drops a
    /// pose not yet taken (a load that failed).
    pub fn free_open_at(&self, pose: Option<OrbitPose>) {
        let after = self.shared.generation.load(Ordering::SeqCst);
        if let Ok(mut c) = self.shared.controls.lock() {
            c.opening = pose.map(|pose| Opening { after, pose });
        }
    }

    /// CAM-POSE: the orbit camera's pose to keep with a save ([`FreeRig::orbit_pose`]): `None`
    /// while off, not framed yet, locked or orthographic.
    pub fn free_orbit_pose(&self) -> Option<OrbitPose> {
        self.shared.controls.lock().ok()?.free?.rig?.orbit_pose()
    }

    /// The camera asked for (`None` while off or not framed yet).
    pub fn free_camera(&self) -> Option<CoreCamera> {
        self.shared.controls.lock().ok()?.free?.rig.map(|r| r.target)
    }

    /// DRONE: whether the free camera is flown like a drone ([`Self::free_set_drone`]); a
    /// camera framed afresh (a new world, [`Self::free_reset`]) is not.
    pub fn free_drone(&self) -> bool {
        self.shared.controls.lock().is_ok_and(|c| c.free.is_some_and(|f| f.rig.is_some_and(|r| r.drone)))
    }

    /// CLOUDS-R2: the furthest zoom the free camera allows camera `cam` while it stays under the
    /// clouds (`None`: no limit now: no volumes drawn, or a view other than "under", or no
    /// frame framed yet). The rig's own limit, from the layer and the bend of the frame shown.
    pub fn free_under_clouds_zoom(&self, cam: &CoreCamera) -> Option<f32> {
        let rig = self.shared.controls.lock().ok()?.free?.rig?;
        rig.cloud_floor.map(|(floor, bend)| free_cam::under_clouds_zoom(cam, floor, &bend))
    }

    /// The camera of the newest free frame handed over (`None` before one).
    pub fn free_shown_camera(&self) -> Option<CoreCamera> {
        self.shared.free_shown.lock().ok()?.map(|(c, _)| c)
    }

    /// Where animal `id` is in the free camera's newest frame, picture pixels.
    pub fn free_animal_screen(&self, id: u64) -> Option<(f32, f32)> {
        let (cam, size) = (*self.shared.free_shown.lock().ok()?)?;
        let p = self.shared.animal_world(id)?;
        let wraps = self.shared.pick.lock().ok().and_then(|m| m.as_ref().map(|m| m.wraps())).unwrap_or(free_cam::Wraps { x: 1, z: 0 });
        // The animal's lap nearest the focus (x always, z on a torus).
        let p = wraps.nearest(cam.focus, p);
        let p = [p[0], p[1] + 0.5, p[2]];
        let s = cam.view(size).with_bend(self.shared.bend_for(&cam)).project_drawn(p, size)?;
        Some((s[0], s[1]))
    }

    /// Picture-space bounds of the picked body's cells on the nearest world lap. Only
    /// the selected body is visited. Use the same posed axes as the pick pass.
    pub fn free_animal_bounds(&self, id: u64) -> Option<[f32; 4]> {
        let (cam, size) = (*self.shared.free_shown.lock().ok()?)?;
        let view = cam.view(size).with_bend(self.shared.bend_for(&cam));
        let map = self.pick_map()?;
        let wraps = map.wraps();
        let mut bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        let mut include = |p| {
            if let Some([x, y, _]) = view.project_drawn(p, size) {
                bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x), bounds[3].max(y)];
            }
        };
        let corners = (0..8).map(|n| [(n & 1) as f32, ((n >> 1) & 1) as f32, ((n >> 2) & 1) as f32]);
        if let Some(figures) = self.figure_pick()
            && let Some(f) = figures.figures.iter().find(|f| f.id == id)
        {
            let pos = wraps.nearest(cam.focus, f.pos);
            for voxel in figures.voxels.get(f.first as usize..(f.first + f.count) as usize)? {
                let [x, y, z] = voxel.offset().map(f32::from);
                for [dx, dy, dz] in corners.clone() {
                    include([0, 1, 2].map(|i| pos[i] + f.axes[0][i] * (x + dx - 0.5)
                        + f.axes[1][i] * (y + dy) + f.axes[2][i] * (z + dz - 0.5)));
                }
            }
        } else {
            for &(x, y, z) in map.cells_of(id) {
                let pos = wraps.nearest(cam.focus, [x as f32, y as f32, z as f32]);
                for offset in corners.clone() {
                    include([0, 1, 2].map(|i| pos[i] + offset[i]));
                }
            }
        }
        bounds[0].is_finite().then_some(bounds)
    }

    /// Where point `p` (voxels) lands in the newest free frame, picture pixels. The point
    /// uses the nearest lap of the ring (and of the torus in z); `None` before a frame or
    /// behind the camera.
    pub fn free_world_screen(&self, p: [f32; 3]) -> Option<(f32, f32)> {
        if !p.iter().all(|v| v.is_finite()) {
            return None;
        }
        let (cam, size) = (*self.shared.free_shown.lock().ok()?)?;
        let wraps = self.shared.pick.lock().ok()?.as_ref()?.wraps();
        let p = wraps.nearest(cam.focus, p);
        // HORIZON: where the point is drawn, so a marker sits on the land drawn under it.
        let view = cam.view(size).with_bend(self.shared.bend_for(&cam));
        let drawn = view.bend.bent(p);
        let depth: f32 = (0..3).map(|i| (drawn[i] - view.rays.origin[i]) * view.forward[i]).sum();
        if depth <= 0.0 {
            return None;
        }
        let s = view.project_drawn(p, size)?;
        Some((s[0], s[1]))
    }

    /// Move the asked focus to `p` (voxels), keeping yaw, pitch and zoom. Stops following.
    pub fn free_set_focus(&self, p: [f32; 3]) {
        if !p.iter().all(|v| v.is_finite()) {
            return;
        }
        let Some(wraps) = self.shared.pick.lock().ok().and_then(|m| m.as_ref().map(|m| m.wraps())) else { return };
        self.with_free(|fs| {
            if fs.look.temporal.is_some() { fs.look.camera_epoch = fs.look.camera_epoch.wrapping_add(1); }
            fs.follow = None;
            if let Some(r) = fs.rig.as_mut() {
                r.look_at(p, wraps);
            }
        });
    }

    /// The Settings tab's particle level, from the next frame on, in this world and every
    /// one after: over the config's `[particles]` once a viewer has picked one. Kinds it
    /// turns off fade out, kinds it turns on ease in.
    pub fn set_particle_level(&self, level: ParticleLevel) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.particles = Some(level);
        }
    }

    /// The level in force: the viewer's, else what the config's `[particles]` read as.
    pub fn particle_level(&self) -> ParticleLevel {
        self.shared.controls.lock().ok().and_then(|c| c.particles)
            .unwrap_or_else(|| ParticleLevel::of(&self.shared.cfg.particles))
    }

    /// The Settings checkbox overrides the config in this and subsequent worlds.
    pub fn set_fine_enabled(&self, enabled: bool) {
        if let Ok(mut c) = self.shared.controls.lock() { c.fine = Some(enabled); }
    }

    pub fn fine_enabled(&self) -> bool {
        self.shared.controls.lock().ok().and_then(|c| c.fine)
            .unwrap_or(self.shared.cfg.render.fine.enabled)
    }

    /// The Settings page's fine detail ("normal" or "fine": a fine voxel's 1080-row pixels)
    /// over the config's, in this and subsequent worlds.
    pub fn set_fine_detail(&self, detail: crate::voxel::FineDetail) {
        if let Ok(mut c) = self.shared.controls.lock() { c.fine_detail = Some(detail); }
    }

    pub fn fine_detail(&self) -> crate::voxel::FineDetail {
        self.shared.controls.lock().ok().and_then(|c| c.fine_detail)
            .unwrap_or(self.shared.cfg.render.fine.detail)
    }

    /// The Settings page's animal style ("skin" or "live": how rigged fine animals draw) over
    /// the config's, in this and subsequent worlds; a switch cross-fades each animal in view.
    pub fn set_fine_animal_draw(&self, draw: crate::voxel::FineAnimalDraw) {
        if let Ok(mut c) = self.shared.controls.lock() { c.fine_draw = Some(draw); }
    }

    pub fn fine_animal_draw(&self) -> crate::voxel::FineAnimalDraw {
        self.shared.controls.lock().ok().and_then(|c| c.fine_draw)
            .unwrap_or(self.shared.cfg.render.fine.animal_draw)
    }

    /// MODELS-WORLD: the buildings' settings in force (the dev menu's, else the config's).
    pub fn buildings_config(&self) -> crate::voxel::buildings::BuildingsConfig {
        self.shared.controls.lock().ok().and_then(|c| c.buildings.clone())
            .unwrap_or_else(|| self.shared.cfg.render.buildings.clone())
    }

    /// **MODELS-WORLD: the dev menu's candidate switch**: subject `subject` ("store",
    /// "workbench", "rack", "latrine", "beacon") draws candidate `name` (one of
    /// [`Self::building_candidates`]) from the next frame on, in this and later worlds; every
    /// building of it in view cross-fades. Refused (a message) for an unknown subject; a name
    /// with no model is taken, said loudly in the log, and its buildings keep today's picture.
    pub fn set_building_model(&self, subject: &str, name: &str) -> Result<(), String> {
        let s = crate::voxel::buildings::Subject::from_name(subject)
            .ok_or_else(|| format!("no building subject \"{subject}\" (store, workbench, rack, latrine, beacon)"))?;
        let mut cfg = self.buildings_config();
        cfg.set_candidate(s, name);
        if let Ok(mut c) = self.shared.controls.lock() { c.buildings = Some(cfg); }
        Ok(())
    }

    /// MODELS-WORLD: the candidate subject `subject` draws ("" for an unknown subject).
    pub fn building_model(&self, subject: &str) -> String {
        crate::voxel::buildings::Subject::from_name(subject)
            .map(|s| self.buildings_config().candidate(s).to_string())
            .unwrap_or_default()
    }

    /// MODELS-WORLD: subject `subject`'s candidates, in the models folder's order (empty for an
    /// unknown subject or a folder that is not there).
    pub fn building_candidates(&self, subject: &str) -> Vec<String> {
        let Some(s) = crate::voxel::buildings::Subject::from_name(subject) else { return Vec::new() };
        match crate::voxel::buildings::candidates(&self.buildings_config().models_dir) {
            Ok(lists) => lists.into_iter().find(|(k, _)| *k == s).map(|(_, l)| l).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    /// MODELS-WORLD: draw the buildings as models (true) or keep today's picture (false).
    pub fn set_buildings_enabled(&self, on: bool) {
        let mut cfg = self.buildings_config();
        cfg.enabled = on;
        if let Ok(mut c) = self.shared.controls.lock() { c.buildings = Some(cfg); }
    }

    /// The highlighted world cells in the colony plan. An empty set clears the highlight.
    pub fn set_plan_highlight(&self, cells: Vec<[u32; 3]>) {
        if let Ok(mut plan) = self.shared.plan_cells.lock() {
            plan.highlight(cells);
        }
    }

    /// Draw animal `id` highlighted, or none.
    pub fn set_highlight(&self, id: Option<u64>) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.highlight = id;
        }
    }

    /// Draw the animals with the live settings `m` (movement, subpixel placement), from
    /// the next frame on, in this world and every one after: a viewer's change while it
    /// runs, over the config and the environment. Nothing with stamped animals.
    pub fn set_figure_motion(&self, m: FigureMotion) {
        if let Ok(mut c) = self.shared.controls.lock() {
            c.motion = Some(m);
        }
    }

    /// A viewer's stored settings as a renderer starts: what the environment named at
    /// startup keeps its value ([`FigureMotion::at_startup`]), the rest are `stored`.
    pub fn set_stored_figure_motion(&self, stored: FigureMotion) {
        let env = self.shared.cfg.figures.motion();
        self.set_figure_motion(FigureMotion::at_startup(stored, env, self.shared.pins));
    }

    /// The live settings asked for (or the config's, after the environment), and those
    /// the newest frame drew with (`None` before one); both `None` with stamped animals.
    pub fn figure_motion(&self) -> (Option<FigureMotion>, Option<FigureMotion>) {
        if self.shared.cfg.figures.animals != AnimalDraw::Models {
            return (None, None);
        }
        let c = self.shared.controls.lock().ok();
        let asked = c.as_ref().and_then(|c| c.motion).unwrap_or(self.shared.cfg.figures.motion());
        (Some(asked), c.and_then(|c| c.drawn))
    }

    /// The live settings the environment named at startup.
    pub fn figure_env_pins(&self) -> EnvPins {
        self.shared.pins
    }

    /// The animal under world raster pixel `(px, py)`, or near it: with the model pass, the
    /// figure whose cell the pixel's ray meets first in front of the terrain's own hit
    /// ([`FigurePick::hit`], [`PickMap::terrain_z`]), else the one with a cell nearest within
    /// `radius`; with stamped animals, [`PickMap::pick`].
    pub fn pick(&self, px: i32, py: i32, radius: f32) -> Option<u64> {
        // Picking must stay independent of the render lock: a detail-tier allocation
        // can take longer than a frame, while the old raster remains interactive.
        let base = self.shared.baseline_s.load(Ordering::SeqCst).max(1) as f32;
        let map = self.pick_map();
        let mf = map.as_ref().map_or(1.0, |m| m.s as f32 / base);
        let (mx, my) = ((px as f32 * mf).round() as i32, (py as f32 * mf).round() as i32);
        if let Some(f) = self.figure_pick() {
            let ff = f.s as f32 / base;
            let (fx, fy) = ((px as f32 * ff).round() as i32, (py as f32 * ff).round() as i32);
            let ground = map.as_ref().map_or(f32::MAX, |m| m.terrain_z(mx, my));
            if let Some((z, id)) = f.hit(fx, fy)
                && z <= ground + cubarium_gpu::figures::DEPTH_BIAS
            {
                return Some(id);
            }
            return map.and_then(|m| m.pick(mx, my, 0.0)).or_else(|| f.nearest(fx, fy, radius * ff));
        }
        map?.pick(mx, my, radius * mf)
    }

    /// Where animal `id` is drawn, in baseline overview pixels.
    pub fn animal_at(&self, id: u64) -> Option<(f32, f32)> {
        let base = self.shared.baseline_s.load(Ordering::SeqCst).max(1) as f32;
        if let Some(f) = self.figure_pick() && let Some((x, y)) = f.animal_at(id) {
            let scale = base / f.s as f32;
            return Some((x * scale, y * scale));
        }
        let map = self.pick_map()?;
        let (x, y) = map.animal_at(id)?;
        let scale = base / map.s as f32;
        Some((x * scale, y * scale))
    }

    fn figure_pick(&self) -> Option<Arc<FigurePick>> {
        self.shared.figures.lock().ok()?.clone()
    }

    fn pick_map(&self) -> Option<Arc<PickMap>> {
        self.shared.pick.lock().ok()?.clone()
    }

    /// STEP4-MEASURE, **tools only**: count the work of the next free frame the presenter
    /// submits (`RenderCore::set_counting`); [`Self::free_take_counts`] hands the counts over.
    /// The presenter waits on the GPU to read them: never the app's call. The request waits for
    /// the next frame that would already be drawn. Move the camera to count a new view.
    pub fn free_count_next(&self) {
        self.shared.count_ask.store(CountAsk::Next as u8, Ordering::SeqCst);
    }

    /// TRI-WHY, **tools only**: as [`Self::free_count_next`], and the counted frame takes the
    /// fine lists' census too (`WorkCounts::fine_census`). With the static list made on the
    /// lister thread the census is whole a picture or two later: the presenter goes on counting
    /// each frame until it is (at most [`CENSUS_WAITS`] frames), so more than one frame is
    /// counted and the answer is the last one's.
    pub fn free_count_census(&self) {
        self.shared.count_ask.store(CountAsk::Census as u8, Ordering::SeqCst);
    }

    /// Tools only: count the current view, even when the world and camera are still.
    pub fn free_count_still(&self) {
        self.shared.count_ask.store(CountAsk::Still as u8, Ordering::SeqCst);
        self.shared.bell.ring();
    }

    /// STEP4-MEASURE: the counts of the frame [`Self::free_count_next`] asked for, once read
    /// (taken: `None` until then and after).
    pub fn free_take_counts(&self) -> Option<cubarium_gpu::wgpu_backend::render_core::WorkCounts> {
        self.shared.counts.lock().ok()?.take()
    }

    /// Begin a bench window under the same lock that retires GPU timestamp samples.
    pub fn begin_shadow_measurement(&self) -> HostedStats {
        let mut stats = self.shared.stats.lock().expect("presenter stats");
        stats.shadow_map_max_ms = 0.;
        *stats
    }

    /// VRAM-FIT: the free camera fit's log lines since the last call (the first fault of an
    /// episode, each step change, each recovery): the app prints them to its log.
    /// BLANK-START: also the render warm-up's and the render core's lines (a build begun,
    /// finished, failed or discarded; a compile set back from the lowered priority; a long
    /// wait for the core, with why), which are the process's, so the app's log has them.
    pub fn take_fit_notes(&self) -> Vec<String> {
        let mut notes = self.shared.fit_notes.lock().map(|mut n| std::mem::take(&mut *n)).unwrap_or_default();
        notes.extend(super::warm::take_notes());
        notes
    }

    /// What the presenter has spent so far.
    pub fn stats(&self) -> HostedStats {
        // RB-UNTANGLE: never the renderer's lock (the presenter publishes its part each pass):
        // the app's thread calls this every frame with the frame log on.
        let mut s = self.shared.stats.lock().map(|s| *s).unwrap_or_default();
        s.displaced = self.shared.mailbox.counts().1;
        s.unlit = self.shared.unlit.load(Ordering::SeqCst);
        s
    }

    /// Draw comparison frames against the same installed GPU world, figure poses and
    /// presentation clock. The presenter resumes after the diagnostic releases the sink.
    pub fn with_frozen_free_frame<R>(&self, draw: impl FnOnce(
        &cubarium_gpu::Gpu, &cubarium_gpu::VoxelRenderer,
        &mut cubarium_gpu::wgpu_backend::render_core::RenderCore, CoreLook,
    ) -> Result<R>) -> Result<R> {
        let mut guard = self.shared.sink.lock().map_err(|_| anyhow::anyhow!("presenter lock poisoned"))?;
        let st = guard.as_mut().context("no installed world")?;
        self.shared.free_deliver(st, true, &mut Vec::new())?;
        let look = st.last_free_look.context("no free frame")?;
        let sink = &mut st.sink;
        let core = &mut sink.core.as_mut().context("no free render core")?.0;
        let result = draw(&sink.gpu, &sink.renderer, core, look);
        core.use_configured_shade_cap();
        core.set_counting(&sink.gpu, false);
        st.free_drawn = None;
        result
    }

    /// **Captures only** (NIGHT-LIGHT): draw the installed world's nights with this sky
    /// light instead of the config's `[light] night_*` (until another world is installed).
    pub fn set_night_light(&self, night: cubarium_gpu::weather::NightLight) -> Result<()> {
        let mut guard = self.shared.sink.lock().map_err(|_| anyhow::anyhow!("presenter lock poisoned"))?;
        let st = guard.as_mut().context("no installed world")?;
        st.sink.set_night_light(night)?;
        st.free_drawn = None;
        drop(guard);
        self.shared.bell.ring();
        Ok(())
    }

    /// **Captures only** (REAL-LIGHT round 2): draw the installed world with these real-light
    /// knobs instead of the config's `[light]` ones (until another world is installed).
    pub fn set_real_light(&self, real: cubarium_gpu::weather::RealLight) -> Result<()> {
        let mut guard = self.shared.sink.lock().map_err(|_| anyhow::anyhow!("presenter lock poisoned"))?;
        let st = guard.as_mut().context("no installed world")?;
        st.sink.set_real_light(real)?;
        st.free_drawn = None;
        drop(guard);
        self.shared.bell.ring();
        Ok(())
    }

    /// RF-SWITCH 4c, **diagnostics only** (the capture's texel diff, plan §7): the live
    /// world's voxel volume as the GPU world composed it (`rgba8uint`, index
    /// `(z·height + y)·width + x`), its `[width, height, depth]`, the tick last adopted and
    /// whether the GPU world has settled (loaded, applied and composed; the sky may still
    /// bake). `None` before a world, or for a world not on the GPU world. Waits on the GPU
    /// under the renderer's lock: a tool's call, never a frame's.
    pub fn read_volume(&self) -> Result<Option<VolumeRead>> {
        let guard = self.shared.sink.lock().map_err(|_| anyhow::anyhow!("the renderer's lock is poisoned"))?;
        let Some(st) = guard.as_ref() else { return Ok(None) };
        let Some(feed) = st.sink.feed_world.as_ref() else { return Ok(None) };
        let p = st.sink.renderer.params();
        let texels = feed.world().read_volume(&st.sink.gpu, st.sink.renderer.volume_texture())?;
        Ok(Some(([p.width, p.height, p.depth], st.sink.staged_tick(), feed.settled(), bytemuck::cast_slice(&texels).to_vec())))
    }

    /// Whether the current camera is waiting for a retained plant tile or a projection.
    pub fn shadow_map_pending(&self) -> bool {
        self.shared.sink.lock().ok().and_then(|g| g.as_ref().and_then(|s| s.sink.core.as_ref().map(|(c,_)| c.shadow_work_pending()))).unwrap_or(false)
    }

    /// POSE-DIFF: whether the free camera's look traces its sun in hardware but its last frame
    /// still marched it: the hardware sun's pipelines compiling off the frame path (a cold
    /// driver cache takes tens of seconds), or its structures not yet made. The app draws the
    /// march meanwhile (a first-frame fallback); a capture waits this out, or its still is
    /// the march's picture on a cold start and the traced one on a warm start.
    #[cfg(not(feature = "rtx"))]
    pub fn hardware_sun_pending(&self) -> bool { false }

    /// See the build without the hardware sun above: nothing is ever pending there.
    #[cfg(feature = "rtx")]
    pub fn hardware_sun_pending(&self) -> bool {
        let look = self.shared.controls.lock().ok().and_then(|c| c.free.as_ref().map(|f| f.look));
        let Some(look) = look.map(super::sun_allowed) else { return false };
        if look.hardware_sun_mode().is_none() {
            return false;
        }
        let Ok(sink) = self.shared.sink.lock() else { return false };
        sink.as_ref().is_some_and(|st| {
            st.sink.gpu.ray_queries() && !st.sink.core.as_ref().is_some_and(|(core, _)| core.hardware_sun_drawn())
        })
    }

    /// The solar hour in the world uniform available to the free camera.
    pub fn rendered_solar_hour(&self) -> Option<f64> {
        let sink = self.shared.sink.lock().ok()?;
        sink.as_ref()?.sink.renderer.world_solar_phase().map(|phase| f64::from(phase) * 24.0)
    }

    /// QUAD-MERGE-2, for headless captures: what the fine plants did on the last frame.
    pub fn fine_plant_stats(&self) -> Option<crate::voxel::fine_plants::Stats> {
        let guard = self.shared.sink.lock().ok()?;
        guard.as_ref()?.sink.fine_plant_stats()
    }

    /// Counts from the last vine preparation, for headless captures.
    pub fn vine_counts(&self) -> Option<(u64, crate::voxel::vine_fine::draw::Counts)> {
        let guard = self.shared.sink.lock().ok()?;
        let (frames, counts, _) = guard.as_ref()?.sink.vine_state();
        Some((frames, counts))
    }

    /// Run a headless colour comparison on one installed world at a settled pose.
    pub fn with_frozen_free_view<R>(&self, cam: CoreCamera, size: (u32, u32), draw: impl FnOnce(
        &cubarium_gpu::Gpu, &cubarium_gpu::VoxelRenderer,
        &mut cubarium_gpu::wgpu_backend::render_core::RenderCore, CoreLook,
    ) -> Result<R>) -> Result<R> {
        let mut guard = self.shared.sink.lock().map_err(|_| anyhow::anyhow!("presenter lock poisoned"))?;
        let st = guard.as_mut().context("no installed world")?;
        self.shared.free_deliver(st, true, &mut Vec::new())?;
        let look = st.last_free_look.context("no free frame")?;
        let sink = &mut st.sink;
        sink.prepare_fine(size, &cam.view(size))?;
        if let Some(fault) = sink.prepare_vines(&cam.view(size),size,look) {
            anyhow::bail!("the fine vine's allocations failed: {fault}");
        }
        let core = &mut sink.core.as_mut().context("no render core")?.0;
        core.reset_history();
        let result = draw(&sink.gpu, &sink.renderer, core, look);
        core.reset_history();
        st.free_drawn = None;
        result
    }

    /// Replay the ground-cover switch A/B/A on the same bound world, pose, water and camera.
    pub fn shadow_ground_pair(&self, cam: CoreCamera, size: (u32,u32)) -> Result<Vec<Vec<u8>>> {
        use cubarium_gpu::wgpu_backend::render_core::SunPath;
        let mut guard = self.shared.sink.lock().map_err(|_| anyhow::anyhow!("renderer lock poisoned"))?;
        let st = guard.as_mut().ok_or_else(|| anyhow::anyhow!("no installed renderer"))?;
        let mut look = st.last_free_look.context("no completed free view")?;
        let sink = &mut st.sink;
        let feed = sink.feed_world.as_ref().ok_or_else(|| anyhow::anyhow!("no plant feed"))?.shadow_feed();
        let (core,_) = sink.core.as_mut().ok_or_else(|| anyhow::anyhow!("no render core"))?;
        let view = cam.view(size);
        let mut images = Vec::new();
        for include_ground in [true,false,true] {
            look.sun = SunPath::Cached { include_ground, filtered: false };
            core.sync_shadow_feed(feed,look);
            loop {
                let (rgba,_) = core.render(&sink.gpu,&sink.renderer,&view,look,size)?;
                if !core.shadow_work_pending() { images.push(rgba); break; }
            }
        }
        st.free_drawn = None;
        Ok(images)
    }

    /// CLOUDS-R2: the light the renderer draws with now: the unit direction toward the sun (the
    /// moon at night), the sun's share of the light (0..1) and the weather's cloud cover, for a
    /// capture's record (`None` before a renderer is installed).
    pub fn sun_now(&self) -> Option<([f32; 3], f32, f32)> {
        let guard = self.shared.sink.lock().ok()?;
        let st = guard.as_ref()?;
        let look = st.sink.renderer.look();
        Some((look.sun, look.sun_strength, look.cloud_cover))
    }

    /// Single frozen-frame inventory for the ground-cover shadow comparison.
    pub fn shadow_species_counts(&self) -> Result<Vec<[u64; 3]>> {
        let guard = self.shared.sink.lock().map_err(|_| anyhow::anyhow!("renderer lock poisoned"))?;
        let st = guard.as_ref().ok_or_else(|| anyhow::anyhow!("no installed renderer"))?;
        let feed = st.sink.feed_world.as_ref().ok_or_else(|| anyhow::anyhow!("no published plant feed"))?;
        let volume = feed.world().read_volume(&st.sink.gpu, st.sink.renderer.volume_texture())?;
        feed.shadow_feed().shadow_species_counts(&st.sink.gpu, &volume, st.sink.renderer.sun_direction())
    }

    /// Headless capture only. Keep the installed renderer locked across both arms so
    /// neither the simulation nor the presentation worker can advance the adopted feed.
    pub fn replay_plant_visibility(&self, camera: CoreCamera, look: CoreLook, size: (u32, u32),
        plant: &str, cull: &str) -> Result<cubarium_gpu::wgpu_backend::render_core::PlantReplay> {
        let mut guard = self.shared.sink.lock().map_err(|_| anyhow::anyhow!("renderer lock poisoned"))?;
        let st = guard.as_mut().ok_or_else(|| anyhow::anyhow!("no installed renderer"))?;
        let sink = &mut st.sink;
        let (core, _) = sink.core.as_mut().ok_or_else(|| anyhow::anyhow!("no free camera frame"))?;
        core.replay_plant_visibility(&sink.gpu, &sink.renderer, &camera.view(size), look, size, plant, cull)
    }

    /// LOAD-FAIL: where the graphics the world waits on stand ([`Graphics`]), as the presenter
    /// last saw them. Never blocks on the presenter.
    pub fn graphics(&self) -> Graphics {
        self.shared.graphics.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// The last thing that went wrong, if anything.
    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().ok()?.clone()
    }

    /// Drop the renderer (its GPU memory), keeping the last frame taken. A thumbnail that
    /// will not move again does this. Returns at once: the renderer is freed on a thread of
    /// this renderer's own (freeing it waits for its GPU, tens of milliseconds, which the
    /// app's frame should not), joined like the others at shutdown.
    pub fn release(&self) {
        let Some(old) = self.shared.sink.lock().ok().and_then(|mut s| s.take()) else { return };
        self.spawn("cubarium-hosted-release", move |_| drop(old));
    }
}

/// SENSOR stage 2: the drone sensor view's look for a frame. On exactly while the free camera
/// is the drone's, first or third
/// person (`drone`: the drone's eye, world voxels); off in the orbit and plan views. Its look is
/// the plan view's solid one as configured (`style`) with `[sensor]`'s numbers, eased on the
/// frame clock's step `dt`, and its animals [`sensor_choice`]'s. SENSOR-LOOKS: with
/// `[sensor] through_ground`, each chosen animal `roofed` says terrain stands over (by where its
/// feet are, world voxels) is marked so ([`SensorAnimals::roofed_where`]); `roofed` is not
/// asked while the switch is off.
#[allow(clippy::too_many_arguments)]
fn sensor_look(drone: Option<[f32; 3]>, picked: Option<u64>, animals: &[(u64, [f32; 3])], cfg: &crate::voxel::sensor_view::SensorConfig,
    style: cubarium_gpu::wgpu_backend::render_core::plan::PlanStyle, voxel_m: f32, wraps: free_cam::Wraps, dt: f32,
    roofed: impl Fn([f32; 3]) -> bool)
    -> cubarium_gpu::wgpu_backend::render_core::sensor::SensorLook {
    use cubarium_gpu::wgpu_backend::render_core::sensor::{SensorAnimals, SensorLook, SensorShow};
    let Some(eye) = drone else { return SensorLook { style, patch: cfg.style(), ..SensorLook::OFF } };
    let range = cfg.range_m / voxel_m.max(1e-6);
    let mut chosen = SensorAnimals::of(&sensor_choice(picked, eye, animals, cfg.nearby.then_some(range), cfg.most, wraps));
    if cfg.through_ground {
        chosen = chosen.roofed_where(|id| animals.iter().find(|a| a.0 == id).is_none_or(|a| roofed(a.1)));
    }
    SensorLook {
        show: SensorShow::Patch,
        animals: chosen,
        style,
        patch: cfg.style(),
        dt,
        ..SensorLook::OFF
    }
}

/// SENSOR: which animals the drone's sensor looks for (Wrysk 2026-12-15, "A ... leave it as A
/// for now. in the dev, let me toggle B"): the animal `picked` on the drone's screen, at any
/// range; with `nearby` (the dev switch, `[sensor] nearby`), every other animal within that
/// many voxels of the drone's `eye` (on the nearest lap) after it, nearest first, `most` in
/// all. `animals`: each animal's sim id and where it stands (world voxels). The drone's own
/// model is not an animal.
pub fn sensor_choice(picked: Option<u64>, eye: [f32; 3], animals: &[(u64, [f32; 3])], nearby: Option<f32>, most: usize,
    wraps: free_cam::Wraps) -> Vec<u64> {
    let Some(range) = nearby else { return picked.into_iter().take(most).collect() };
    let mut near: Vec<(f32, u64)> = animals.iter().filter(|a| Some(a.0) != picked).filter_map(|&(id, pos)| {
        let p = wraps.nearest(eye, pos);
        let d2: f32 = (0..3).map(|k| (p[k] - eye[k]).powi(2)).sum();
        (d2 <= range * range).then_some((d2, id))
    }).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    picked.into_iter().chain(near.into_iter().map(|(_, id)| id)).take(most).collect()
}

impl Drop for Hosted {
    fn drop(&mut self) {
        self.shared.shutdown();
    }
}

/// Stage candidate `index` of `source` as a still world: wait for a turn
/// ([`STAGE_TURNS`]) when `queued`, open a fast-tier renderer for it, pack it, install its
/// first picture and give the turn up. Then, `Refined`, look every [`RESTAGE_EVERY`] for its
/// lighting (packing the world once more when the sky plane lands, which then eases in) for
/// up to [`STATIC_LIGHT_WAIT`]. The candidate's world is held by its own handle throughout,
/// never under the session's candidate list. `asked` orders the requests: a stager overtaken
/// by a newer one installs nothing.
fn stage_static(
    shared: &Arc<Shared>,
    get: impl FnOnce() -> Option<Arc<Prepared>>,
    index: usize,
    queued: bool,
    asked: u64,
    lighting: StillLighting,
    ticket: Ticket,
) -> Result<()> {
    let quit = || shared.quit.load(Ordering::SeqCst);
    let overtaken = || shared.still_asked.load(Ordering::SeqCst) != asked;
    timing(format_args!("candidate {index} asked (queued {queued}, {lighting:?})"));
    let turn = if queued { STAGE_TURNS.take(|| quit() || overtaken()) } else { None };
    if queued && turn.is_none() {
        return Ok(());
    }
    timing(format_args!("candidate {index} has its turn"));
    let p = get().context("the candidate is not ready")?;
    let (world, flora, fauna) = (&p.world, &p.flora, &p.fauna);
    let (mut sink, proj) = shared.open(world.config(), Some(lighting), ticket)?;
    sink.set_clock(world.tick(), 0.0);
    let packed = Instant::now();
    sink.stage_world(world, flora, fauna);
    timing(format_args!("candidate {index} packed in {:.0} ms", packed.elapsed().as_secs_f64() * 1e3));
    let (tick, solid) = (world.tick(), Arc::new(PickMap::solid_bits(world)));
    if quit() || overtaken() {
        // Dropping the renderer here cancels its sky plane and joins that worker.
        return Ok(());
    }
    let pending = sink.light_pending();
    shared.unlit.store(pending, Ordering::SeqCst);
    shared.publish_pick(&sink, &proj, solid);
    if let Ok(mut c) = shared.clock.lock() {
        *c = Clock::still(tick);
    }
    let generation = shared.install(sink, proj, true, ticket)?;
    // The first picture is up: the next preview may open its renderer.
    drop(turn);
    let light_wait = *shared.light_wait.lock().unwrap_or_else(|e| e.into_inner());
    let started = Instant::now();
    loop {
        if quit() {
            return Ok(());
        }
        let waiting = {
            let mut guard = shared.sink.lock().map_err(|_| anyhow::anyhow!("the renderer's lock is poisoned"))?;
            let Some(st) = guard.as_mut().filter(|st| st.generation == generation) else { return Ok(()) };
            // Polls without waiting: the presenter never waits behind the lighting worker.
            if st.sink.sky_landed() {
                // The one pack after the first: it takes the sky plane in.
                let at = Instant::now();
                st.sink.stage_world(world, flora, fauna);
                timing(format_args!("r{} restaged in {:.0} ms (pending {})", st.trace, at.elapsed().as_secs_f64() * 1e3, st.sink.light_pending()));
            } else {
                st.sink.land_shafts();
            }
            // Once nothing is pending the presenter eases the sky in and reports the last
            // frame itself.
            let pending = st.sink.light_pending();
            if pending && started.elapsed() >= light_wait {
                timing(format_args!("r{} gave up waiting for its lighting", st.trace));
                // The picture drawn next is the last; a frame is owed so the view hears it.
                st.gave_up = true;
                st.drawn_version = None;
            }
            pending && !st.gave_up
        };
        if !waiting {
            return Ok(());
        }
        // Parked, so shutdown wakes and joins this stager promptly.
        std::thread::park_timeout(RESTAGE_EVERY);
    }
}

/// The live hook: on the session's loop, it copies what the pack reads and hands it to the
/// pack thread. Only a new world is packed here (its renderer is opened with it).
struct LiveHook {
    shared: Arc<Shared>,
    proj: Option<Projection>,
    /// The world moved while a snapshot still waited: copy one at the next period.
    owed: bool,
    copier: SnapshotCopier,
    /// RENDER-FEED: the session's producer of water and pore records (§1.2), on the feed
    /// pool; reset with each world installed.
    feed: super::feed::FieldFeed,
    /// The installed renderer's generation, carried by every snapshot.
    generation: u64,
    /// RF-SWITCH 4b: the installed world is fed (its pack side packs nothing): posts carry
    /// the scene and the producer's records only ([`SnapshotCopier::fill_scene`]).
    fed: bool,
    /// EDITOR-VANISH: the world ran (a period stepped it, or found it unpaused) since the
    /// last snapshot posted. A snapshot posted without it is `still`: its changes were edits
    /// to a world that does not run, drawn at once ([`PackSnapshot::still`]).
    ran: bool,
}

impl LiveHook {
    fn clock(&self, c: HookClock) {
        // The tick the frames run from moves when a packet is adopted (`Shared::adopt_ready`).
        if let Ok(mut k) = self.shared.clock.lock() {
            k.tps = f64::from(cubarium_voxel::TICK_HZ) * c.speed;
            k.paused = c.paused;
        }
    }

    fn publish_plan(&self, fauna: &Fauna) {
        use cubarium_voxel_sim::colony::marks::PublishedMarks;
        if let Some(marks) = fauna.ecs().get_resource::<PublishedMarks>()
            && let Ok(mut plan) = self.shared.plan_cells.lock()
        {
            plan.publish(self.generation, &marks.0);
        }
    }

    /// Copy the world into a snapshot for the pack thread. False when the last one is still
    /// waiting to be packed (the world stays owed).
    fn post(&mut self, world: &World, flora: &Flora, fauna: &Fauna) -> bool {
        if self.proj.is_none() {
            return true;
        }
        let Some(spare) = self.shared.lane.claim() else { return false };
        let mut snap = spare.unwrap_or_default();
        let view = world.view();
        // RENDER-FEED: the version's records ride on the same snapshot; another world's
        // records it never handed to an encoder are dropped.
        if snap.generation != self.generation {
            snap.drop_feed();
        }
        if self.fed {
            // RF-SWITCH 4b: the scene alone (shared buffers and journalled flora) and the
            // producer's records: no water, pore or soil copy.
            self.copier.fill_live_scene(&view, flora, fauna, &mut self.feed, &mut snap);
        } else {
            self.copier.fill(&view, flora.view(), fauna.view(), &mut snap);
            self.copier.fill_feed(&view, &mut self.feed, &mut snap);
        }
        snap.generation = self.generation;
        snap.still = !std::mem::take(&mut self.ran);
        let ms = snap.copy_ms();
        let producer_ms = snap.producer_ms();
        let parts = crate::sink::gpu::pack_timer::enabled().then(|| snap.copy_parts().to_vec());
        self.shared.lane.post(snap);
        if let Ok(mut s) = self.shared.stats.lock() {
            if let Some(parts) = parts {
                s.post_laps.add(&parts);
            }
            s.snapshot_ms += ms;
            s.snapshots += 1;
            s.producer_ms += producer_ms;
            s.producers += 1;
        }
        true
    }

    /// RENDER-FEED (§4.6): a new world's whole lists (lanes, every mark, every instance) at
    /// frame-clock `now`, and the encoder that goes on from them. The producers start again
    /// here: the field producer from `world`'s lanes, the copier's material records from its
    /// terrain.
    fn whole_lists(&mut self, world: &World, flora: &Flora, fauna: &Fauna, packer: &super::Packer, now: f64) -> Result<(super::encode::Encoder, Box<super::encode::Encoded>, cubarium_gpu::wgpu_backend::mesh_core::MeshPrep)> {
        let view = world.view();
        let mut fields = super::feed::FieldDelta::default();
        self.feed.reset_from(&view, &mut fields);
        self.copier.sent_material(&view);
        let models = packer.models.clone().unwrap_or_default();
        let mut encoder = super::encode::Encoder::new(&self.shared.cfg, models)?;
        encoder.set_pool(Some(self.feed.pool().clone()));
        encoder.set_vine_tiles(packer.vine_tiles);
        encoder.set_species_faces(packer.species.clone());
        let whole = encoder.whole(&view, flora.view(), fauna.view(), fields, now);
        // RF-SWITCH 4a: the mesh classes of the same version, which the pack's meshes go on from.
        let mesh = encoder.mesh_prep(&view, view.config.wrap().wrap_z);
        Ok((encoder, Box::new(whole), mesh))
    }
}

impl LoopHook for LiveHook {
    fn installed(&mut self, world: &World, flora: &Flora, fauna: &Fauna, clock: HookClock) {
        if self.shared.quit.load(Ordering::SeqCst) {
            return;
        }
        let ticket = self.shared.warm_progress.begin();
        self.shared.pose_worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.copier.reset();
        self.fed = false;
        self.ran = !clock.paused;
        if let Ok(mut c) = self.shared.clock.lock() {
            *c = Clock::still(clock.tick);
        }
        self.clock(clock);
        match self.shared.open(world.config(), None, ticket) {
            Ok((mut sink, proj)) => {
                let now = world.tick() as f64 / f64::from(cubarium_voxel::TICK_HZ);
                sink.clock_s = now;
                // WIND-PAUSE: the meadow wind from zero, held if the world opened paused.
                sink.restart_meadow(!clock.paused);
                // RENDER-FEED (RF-SWITCH): the live world's volume is composed on the GPU from
                // the encoder's lists; its sky baked resident (the pack bakes none). Before the
                // world is staged, so the pack never waits for a sky plane.
                if live_worlds_fed() && let Err(e) = sink.open_feed(&self.shared.cfg, world.config()) {
                    eprintln!("cubarium: the GPU world could not start; the volume goes up from the CPU: {e:#}");
                }
                if sink.feeds() {
                    sink.pack_core_vines();
                }
                // PRESENT-PACE: its plant revisions step off the presenter.
                sink.split_feed_revisions();
                // COVER-PAUSED: the cover looks' faces of the world as installed, which no
                // snapshot brings to a paused world: its ground cover is built and drawn at
                // once (the split's twin keeps them for the presenter).
                sink.packer.cover_faces = self.copier.read_cover_faces(&world.view(), flora.view());
                // RENDER-FEED (§4.6): the world's whole lists, made here; the presenter's
                // renderer starts from them, the pack thread's encoder goes on from them. Made
                // before the world is staged, so the first pack's style plane is the encoder's
                // table (the GPU world composes marks with its slots).
                let at = Instant::now();
                let lists = match self.whole_lists(world, flora, fauna, &sink.packer, now) {
                    Ok((encoder, whole, mesh)) => {
                        sink.feed_styles(&whole);
                        Some((encoder, whole, mesh))
                    }
                    Err(e) => {
                        eprintln!("cubarium: the render feed's encoder could not start: {e:#}");
                        None
                    }
                };
                let lists_ms = at.elapsed().as_secs_f64() * 1e3;
                // RF-SWITCH 4b: a fed world's pack packs nothing (the encoder makes its
                // lists), the presenter keeps no texels, the session posts only the scene.
                self.fed = lists.is_some() && sink.feeds_all();
                sink.packer.published_poses = lists.is_some() && sink.feeds() && sink.figures_on();
                // RF-SWITCH 4c: nor does its install: the GPU world composes the whole volume
                // from the whole lists; the renderer takes the glyph and style planes, the
                // weather and the column tops alone ([`VoxelGpuSink::stage_fed`]).
                let at = Instant::now();
                let staged = if self.fed { sink.stage_fed(&world.view()) } else { sink.stage_world(world, flora, fauna) };
                // Initialize the weather ease from the staged world. A paused clock cannot
                // ease away from the renderer's default clear noon.
                if staged {
                    sink.set_clock(world.tick(), 0.0);
                }
                timing(format_args!("install: whole lists {lists_ms:.0} ms, {} {:.0} ms", if self.fed { "fed stage" } else { "CPU pack" }, at.elapsed().as_secs_f64() * 1e3));
                let pending = sink.light_pending();
                let ready = staged;
                self.proj = Some(proj);
                let solid = Arc::new(PickMap::solid_bits(world));
                match &lists {
                    // A fed world's pick map holds the encoder's carcasses (living animals are
                    // figures), as every fed pack's does.
                    Some((encoder, ..)) if self.fed => self.shared.publish_pick_cells(&encoder.animal_cells(), &proj, sink.renderer.params().wrap_z, solid),
                    _ => self.shared.publish_pick(&sink, &proj, solid),
                }
                // RB-UNTANGLE: from here on the pack thread owns the pack's state.
                let mut producer = sink.packer.published_poses.then(||
                    animal_poses::Producer::new(&self.shared.cfg, world.config(), sink.packer.models.clone()));
                let initial = producer.as_mut().map(|p| p.initial(world.tick(), fauna.view()));
                let mut side = match lists {
                    Some((encoder, whole, mesh)) if self.fed => {
                        let side = sink.split_fed(0, encoder, now, mesh);
                        sink.stage_lists(whole);
                        side
                    }
                    Some((encoder, whole, mesh)) => {
                        let mut side = sink.split_pack_side(0);
                        sink.stage_lists(whole);
                        side.set_encoder(encoder, now, mesh);
                        side
                    }
                    None => sink.split_pack_side(0),
                };
                let p = side.params();
                if let Ok(mut pp) = self.shared.pick_proj.lock() {
                    *pp = Some(proj);
                }
                match self.shared.install_with_poses(sink, proj, ready, ticket, initial) {
                    Ok(g) => {
                        self.generation = g;
                        if let Some(p) = producer {
                            match animal_poses::Worker::start(p, g, self.shared.poses.clone()) {
                                Ok(worker) => {
                                    let mut slot = self.shared.pose_worker.lock().unwrap_or_else(|e| e.into_inner());
                                    if !self.shared.quit.load(Ordering::SeqCst) { *slot = Some(worker); }
                                }
                                Err(e) => self.shared.fail(e.into()),
                            }
                        }
                        self.publish_plan(fauna);
                        side.generation = g;
                        self.shared.handover.reset(g, (p.width, p.height, p.depth));
                        if let Ok(mut s) = self.shared.pack_side.lock() {
                            *s = Some(side);
                        }
                        // FINE-PLANTS-9: the presenter may have drawn the new world and asked
                        // for its whole meshes before its pack side was in (the old side then
                        // answered nothing, and a paused world posts no snapshot to wake the
                        // pack again): the pack thread looks at the asks now.
                        self.shared.lane.poke();
                    }
                    Err(e) => self.shared.fail(e),
                }
                // Not ready yet (the sky plane is coming): the pack thread packs the next
                // snapshot until it is.
                self.shared.unlit.store(pending, Ordering::SeqCst);
                // RF-SWITCH 4c: a fed install packed nothing, so the presenter's particles,
                // candle and fine plants come with the first packet: the install's tick is
                // posted at the next period, paused or not.
                self.owed = !ready || pending || self.fed;
            }
            Err(e) => {
                self.proj = None;
                self.shared.fail(e);
            }
        }
    }

    fn period(&mut self, world: &World, flora: &Flora, fauna: &Fauna, moved: bool, clock: HookClock) {
        let timed = crate::sink::gpu::pack_timer::enabled();
        let at = Instant::now();
        self.clock(clock);
        self.publish_plan(fauna);
        let plan_ms = at.elapsed().as_secs_f64() * 1e3;
        let at = Instant::now();
        let running = clock.stepped > 0 || !clock.paused;
        self.ran |= running;
        if moved && let Some(worker) = self.shared.pose_worker.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            worker.post(self.generation, world.tick(), fauna.view(), !running);
        }
        let pose_ms = at.elapsed().as_secs_f64() * 1e3;
        if moved || self.owed {
            let at = Instant::now();
            self.owed = !self.post(world, flora, fauna);
            if timed && let Ok(mut s) = self.shared.stats.lock() {
                s.post_laps.add(&[("hook plan", plan_ms), ("hook poses", pose_ms), ("hook post", at.elapsed().as_secs_f64() * 1e3), ("#hook periods", 1.0)]);
            }
        }
    }

    fn closed(&mut self) {
        self.shared.pose_worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.proj = None;
        let old = self.shared.sink.lock().ok().and_then(|mut s| s.take());
        drop(old);
        self.shared.poses.lock().unwrap_or_else(|e| e.into_inner()).reset(0, None);
        *self.shared.figures.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let side = self.shared.pack_side.lock().ok().and_then(|mut s| s.take());
        drop(side);
        self.shared.handover.reset(0, (0, 0, 0));
    }
}

#[cfg(test)]
mod tests {
    /// SENSOR stage 2: the sensor view is on exactly while the free camera is the drone's;
    /// off (no animals, nothing drawn) in the orbit and plan views, whatever is picked.
    #[test]
    fn the_sensor_view_is_on_only_in_the_drone_view() {
        use cubarium_gpu::wgpu_backend::render_core::{plan::PlanTreatment, sensor::SensorShow};
        let cfg = crate::voxel::sensor_view::SensorConfig::default();
        let style = PlanTreatment::Solid.style();
        let wraps = super::free_cam::Wraps { x: 1024, z: 0 };
        let animals = [(7, [10.0, 0.0, 10.0]), (8, [11.0, 0.0, 10.0])];
        let orbit = super::sensor_look(None, Some(7), &animals, &cfg, style, 0.125, wraps, 0.016, |_| false);
        assert_eq!(orbit.show, SensorShow::Off);
        assert!(!orbit.on() && orbit.animals.ids().is_empty());
        let drone = super::sensor_look(Some([12.0, 4.0, 10.0]), Some(7), &animals, &cfg, style, 0.125, wraps, 0.016, |_| false);
        assert_eq!(drone.show, SensorShow::Patch);
        assert_eq!(drone.animals.ids(), &[7], "by default only the picked animal, though 8 stands near");
        assert_eq!(drone.dt, 0.016);
        let nearby = crate::voxel::sensor_view::SensorConfig { nearby: true, ..cfg };
        let drone = super::sensor_look(Some([12.0, 4.0, 10.0]), Some(7), &animals, &nearby, style, 0.125, wraps, 0.016, |_| false);
        assert_eq!(drone.animals.ids(), &[7, 8]);
        let none = super::sensor_look(Some([12.0, 4.0, 10.0]), None, &animals, &cfg, style, 0.125, wraps, 0.016, |_| false);
        assert!(none.animals.ids().is_empty(), "nothing picked, the switch off: no animal");
    }

    /// SENSOR-LOOKS: with `[sensor] through_ground` each chosen animal is asked whether
    /// terrain stands over it (by its feet) and marked so; with the switch off (the default)
    /// none is asked or marked.
    #[test]
    fn through_ground_marks_the_chosen_animals_under_terrain() {
        use cubarium_gpu::wgpu_backend::render_core::plan::PlanTreatment;
        let style = PlanTreatment::Solid.style();
        let wraps = super::free_cam::Wraps { x: 1024, z: 0 };
        let animals = [(7, [10.0, 0.0, 10.0]), (8, [11.0, 0.0, 10.0])];
        let eye = Some([12.0, 4.0, 10.0]);
        let under = |feet: [f32; 3]| feet[0] > 10.5;
        let on = crate::voxel::sensor_view::SensorConfig { through_ground: true, nearby: true, ..Default::default() };
        let look = super::sensor_look(eye, Some(7), &animals, &on, style, 0.125, wraps, 0.016, under);
        assert!(look.patch.through_ground);
        assert_eq!(look.animals.ids(), &[7, 8]);
        assert!(!look.animals.roofed(7) && look.animals.roofed(8));
        let off = crate::voxel::sensor_view::SensorConfig { nearby: true, ..Default::default() };
        let look = super::sensor_look(eye, Some(7), &animals, &off, style, 0.125, wraps, 0.016,
            |_: [f32; 3]| -> bool { panic!("asked with the switch off") });
        assert!(!look.patch.through_ground && !look.animals.roofed(8));
    }

    /// SENSOR: the picked animal alone at any range; with the `nearby` switch, then those
    /// within the range (20 m at 0.125 m a voxel: 160 voxels) nearest first, across the
    /// world's wrap, at most `most` in all.
    #[test]
    fn the_sensor_looks_for_the_picked_animal_then_the_nearest_in_range() {
        let wraps = super::free_cam::Wraps { x: 1000, z: 0 };
        let eye = [5.0, 10.0, 50.0];
        let animals = [
            (1, [100.0, 10.0, 50.0]), // 95 voxels
            (2, [990.0, 10.0, 50.0]), // 15 voxels across the seam
            (3, [5.0, 10.0, 220.0]),  // 170 voxels: out of range
            (4, [500.0, 10.0, 50.0]), // far: picked
            (5, [45.0, 10.0, 50.0]),  // 40 voxels
        ];
        assert_eq!(super::sensor_choice(Some(4), eye, &animals, None, 16, wraps), vec![4]);
        assert_eq!(super::sensor_choice(None, eye, &animals, None, 16, wraps), Vec::<u64>::new());
        assert_eq!(super::sensor_choice(Some(4), eye, &animals, Some(160.0), 16, wraps), vec![4, 2, 5, 1]);
        assert_eq!(super::sensor_choice(None, eye, &animals, Some(160.0), 16, wraps), vec![2, 5, 1]);
        assert_eq!(super::sensor_choice(Some(4), eye, &animals, Some(160.0), 2, wraps), vec![4, 2]);
    }

    #[test]
    fn detail_crop_covers_the_fitted_screen_when_aspects_differ() {
        let c = cubarium_voxel::Config { width: 128, height: 64, depth: 1, ..Default::default() };
        let overview = Projection::new(30.0, 2, 0, &c).unwrap();
        for screen in [(1600, 900), (900, 1600), (900, 900)] {
            for factor in [2, 4] {
                let (full, target) = super::detail_projection(overview, factor, screen).unwrap();
                let step = (f64::from(overview.raster_w) / f64::from(screen.0))
                    .max(f64::from(overview.raster_h) / f64::from(screen.1));
                assert!(f64::from(target.raster_w) >= (step * f64::from(screen.0)).min(f64::from(full.raster_w)));
                assert!(f64::from(target.raster_h) >= (step * f64::from(screen.1)).min(f64::from(full.raster_h)));
                assert_eq!(full.s, overview.s * factor);
                assert_eq!(full.rise, overview.rise * factor);
            }
        }
        let (_, target) = super::detail_projection(overview, 1, (1600, 900)).unwrap();
        assert_eq!((target.raster_w, target.raster_h), (overview.raster_w, overview.raster_h));
    }

    #[test]
    fn detail_preserves_overview_and_scales_both_axes() {
        assert_eq!(super::detail_factor(13, 4.0), 4);
        assert_eq!(super::detail_factor(18, 4.0), 3);
        assert_eq!(super::detail_factor(40, 4.0), 1);
        assert_eq!(super::detail_factor(80, 1.0), 1);
        assert_eq!(super::detail_factor(7, 1.9), 1);
        assert_eq!(super::detail_factor(7, 2.2), 2);
    }

    #[test]
    fn detail_crop_covers_subpixel_pan_bounds() {
        let c = cubarium_voxel::Config { width: 288, height: 138, depth: 48, ..Default::default() };
        // Hand-built scales exercise rounding, both detail factors, and portrait crops.
        for (s, screen, factor) in [
            (3, (192, 108), 2), (7, (1920, 1080), 4),
            (13, (3840, 2160), 4), (14, (2160, 3840), 4),
        ] {
            let overview = Projection::new(30.0, s, 0, &c).unwrap();
            let (_, fit) = super::detail_projection(overview, 1, screen).unwrap();
            assert_eq!((fit.raster_w, fit.raster_h), (overview.raster_w, overview.raster_h));
            let (_, crop) = super::detail_projection(overview, factor, screen).unwrap();
            let step = (f64::from(overview.raster_w) / f64::from(screen.0))
                .max(f64::from(overview.raster_h) / f64::from(screen.1));
            let vis_w = f64::from(screen.0) * step;
            let vis_h = f64::from(screen.1) * step;
            let base_cx = f32::from(overview.raster_w) * 0.5;
            let base_cy = f32::from(overview.raster_h) * 0.5;
            // Sweep sub-pixel offsets across a full voxel in both axes.
            for ix in 0..=(s * factor * 2) {
                for iy in 0..=(s * factor * 2) {
                    let center = [base_cx + ix as f32 * 0.125, base_cy + iy as f32 * 0.125];
                    let (vx, vy_raw) = super::detail_origin(center, factor, u32::from(crop.raster_w), u32::from(crop.raster_h), crop.s);
                    let vy = vy_raw.div_euclid(crop.s as i32) * crop.s as i32;
                    let src_x = f64::from(center[0]) * f64::from(factor) - f64::from(vx);
                    let src_y = f64::from(center[1]) * f64::from(factor) - f64::from(vy);
                    let lo_x = (src_x - 0.5 * vis_w).floor() as i32;
                    let hi_x = (src_x + 0.5 * vis_w).ceil() as i32 - 1;
                    let lo_y = (src_y - 0.5 * vis_h).floor() as i32;
                    let hi_y = (src_y + 0.5 * vis_h).ceil() as i32 - 1;
                    assert!(lo_x >= 0 && hi_x < i32::from(crop.raster_w), "x bounds {lo_x}..={hi_x} outside {}", crop.raster_w);
                    assert!(lo_y >= 0 && hi_y < i32::from(crop.raster_h), "y bounds {lo_y}..={hi_y} outside {}", crop.raster_h);
                }
            }
        }
    }

    use super::*;

    #[test]
    fn gpu_only_frames_leave_the_readback_spare_ready_for_fallback() {
        use cubarium_gpu::wgpu_backend::ReadbackRows;
        let spare = Mutex::new(Vec::new());
        let pixels = ReadbackRows {
            data: &[1, 2, 3, 4, 99, 99, 99, 99, 5, 6, 7, 8, 99, 99, 99, 99],
            stride: 8, row_bytes: 4, height: 2, handoff: None,
        };
        let first = copy_frame_rows(&spare, pixels);
        assert_eq!(first, [1, 2, 3, 4, 5, 6, 7, 8]);
        let ptr = first.as_ptr();
        recycle_frame_bytes(&spare, first);
        let shared = ReadbackRows { data: &[], stride: 4, height: 0, ..pixels };
        let empty = copy_frame_rows(&spare, shared);
        assert_eq!(empty.capacity(), 0);
        recycle_frame_bytes(&spare, empty);
        assert_eq!(spare.lock().unwrap().len(), 1);
        let resumed = copy_frame_rows(&spare, ReadbackRows { data: &[8, 7, 6, 5], height: 1, ..shared });
        assert_eq!(resumed.as_ptr(), ptr);
        assert_eq!(resumed, [8, 7, 6, 5]);
    }

    #[test]
    fn the_newest_frame_wins() {
        let m = Mailbox::default();
        assert_eq!(m.take(), None::<u32>);
        for i in 1..=5u32 {
            m.post(i);
        }
        assert_eq!(m.take(), Some(5));
        assert_eq!(m.take(), None);
        assert_eq!(m.counts(), (5, 4));
    }

    #[test]
    fn a_slow_reader_never_blocks_the_presenter() {
        // The reader takes a frame and sits on it; the presenter keeps posting and never
        // waits for it, and the reader's next take is the newest.
        let m = Arc::new(Mailbox::default());
        m.post(0u32);
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let reader = {
            let m = m.clone();
            std::thread::spawn(move || {
                let held = m.take();
                held_tx.send(held).unwrap();
                go_rx.recv().unwrap(); // a slow reader: busy with its frame until told
                m.take()
            })
        };
        assert_eq!(held_rx.recv().unwrap(), Some(0));
        for i in 1..=1000u32 {
            m.post(i);
        }
        // Every post returned while the reader still held its frame.
        go_tx.send(()).unwrap();
        assert_eq!(reader.join().unwrap(), Some(1000));
    }

    /// Wait until `turns` has `n` stagers queued.
    // ---- the pack lane (H3) ----

    /// The copier fills only a free slot, and gets the packed buffer back to fill again.
    #[test]
    fn the_copier_fills_only_a_free_slot_and_reuses_the_packed_buffer() {
        let lane: PackLane<Vec<u64>> = PackLane::default();
        assert_eq!(lane.claim(), Some(None), "free, no buffer yet");
        assert!(lane.post(vec![1]));
        assert_eq!(lane.claim(), None, "a posted snapshot still waits");
        let mut held = None;
        assert!(lane.wait(&mut held, None));
        assert_eq!(held, Some(vec![1]));
        assert_eq!(lane.claim(), Some(None), "taken: the slot is free again");
        lane.done(held.take().unwrap());
        assert_eq!(lane.claim(), Some(Some(vec![1])), "the packed buffer comes back");
        // A refused snapshot held for a retry is replaced by a newer one, its buffer spare.
        assert!(lane.post(vec![2]));
        assert!(lane.wait(&mut held, None));
        assert!(lane.wait(&mut held, Some(Duration::from_millis(1))), "the retry comes due");
        assert_eq!(held, Some(vec![2]));
        assert!(lane.post(vec![3]));
        assert!(lane.wait(&mut held, Some(Duration::from_secs(60))));
        assert_eq!(held, Some(vec![3]));
        assert_eq!(lane.claim(), Some(Some(vec![2])));
        lane.quit();
        assert_eq!(lane.claim(), None);
        assert!(!lane.post(vec![4]));
        assert!(!lane.wait(&mut held, None));
    }

    /// A quit while the pack thread is in the middle of a pack: the pack finishes, the
    /// thread sees the quit and ends, and the join returns.
    #[test]
    fn a_quit_while_the_pack_thread_is_busy_joins_it() {
        let lane = Arc::new(PackLane::<u64>::default());
        let (busy, finished) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let t = {
            let (lane, busy, finished) = (lane.clone(), busy.clone(), finished.clone());
            std::thread::spawn(move || {
                let mut held = None;
                while lane.wait(&mut held, None) {
                    busy.store(true, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(150));
                    finished.store(true, Ordering::SeqCst);
                    lane.done(held.take().unwrap());
                }
            })
        };
        assert!(lane.post(7));
        let at = Instant::now();
        while !busy.load(Ordering::SeqCst) {
            assert!(at.elapsed() < Duration::from_secs(5), "the pack never started");
            std::thread::yield_now();
        }
        lane.quit();
        t.join().expect("the pack thread ends");
        assert!(finished.load(Ordering::SeqCst), "the pack in hand was finished, not torn off");
    }

    /// The pack never reads a snapshot while it is being filled: every snapshot the pack
    /// thread takes is whole (all of one tick) and newer than the last.
    #[test]
    fn the_pack_never_sees_a_torn_snapshot() {
        let lane = Arc::new(PackLane::<Vec<u64>>::default());
        let packer = {
            let lane = lane.clone();
            std::thread::spawn(move || {
                let (mut held, mut last, mut seen) = (None, 0u64, 0u64);
                while lane.wait(&mut held, None) {
                    let s: Vec<u64> = held.take().unwrap();
                    assert!(s.iter().all(|&v| v == s[0]), "a torn snapshot");
                    assert!(s[0] > last, "an old snapshot after a newer one");
                    last = s[0];
                    seen += 1;
                    lane.done(s);
                }
                seen
            })
        };
        let mut tick = 0u64;
        let at = Instant::now();
        while tick < 2000 && at.elapsed() < Duration::from_secs(20) {
            if let Some(spare) = lane.claim() {
                tick += 1;
                let mut s = spare.unwrap_or_else(|| vec![0; 4096]);
                // Filled element by element, as a copy is.
                for v in s.iter_mut() {
                    *v = tick;
                }
                lane.post(s);
            } else {
                std::thread::yield_now();
            }
        }
        // Let the last posted one be taken, then stop.
        while lane.claim().is_none() {
            std::thread::yield_now();
        }
        lane.quit();
        let seen = packer.join().expect("no torn or stale snapshot");
        assert!(seen > 0);
    }

    /// APP-POST: **a pack that finishes before the loop claims again keeps both buffers**: the
    /// loop then claims the one packed last (the newest fill), and the next claim, while the
    /// pack holds that one, gets the other instead of nothing (nothing meant a new buffer,
    /// filled whole). Two buffers in all, never a third.
    #[test]
    fn a_pack_done_before_the_next_claim_keeps_both_buffers_and_the_newest_is_claimed_first() {
        let lane: PackLane<Vec<u64>> = PackLane::default();
        let mut held = None;
        assert_eq!(lane.claim(), Some(None), "no buffer yet: the loop makes the first");
        assert!(lane.post(vec![1]));
        assert!(lane.wait(&mut held, None));
        assert_eq!(lane.claim(), Some(None), "the pack holds the only one: the loop makes the second");
        assert!(lane.post(vec![2]));
        lane.done(held.take().unwrap());
        assert!(lane.wait(&mut held, None));
        assert_eq!(held, Some(vec![2]));
        // The pack finishes 2 while 1 is still spare (the loop is stepping).
        lane.done(held.take().unwrap());
        assert_eq!(lane.claim(), Some(Some(vec![2])), "the buffer packed last, the newest fill");
        assert!(lane.post(vec![3]));
        assert!(lane.wait(&mut held, None));
        assert_eq!(lane.claim(), Some(Some(vec![1])), "the other buffer, not a new one");
        assert!(lane.post(vec![4]));
        // Spares never pile up past the bound, whatever comes back.
        lane.done(held.take().unwrap());
        lane.done(vec![9]);
        lane.done(vec![10]);
        assert_eq!(lane.lock().spare, vec![vec![9], vec![10]], "the oldest goes past the bound of {}", PackLane::<Vec<u64>>::SPARES);
        assert!(lane.wait(&mut held, None));
        assert_eq!(held, Some(vec![4]));
        assert_eq!(lane.claim(), Some(Some(vec![10])));
    }

    /// APP-POST: **a slow and uneven pack against a loop that posts whenever the slot is
    /// free**: every posted version is packed exactly once and in order (the lane never
    /// displaces a posted snapshot: a busy slot leaves the world owed and the next period posts
    /// the newer version), the loop never holds more than two buffers, and a quit in the middle
    /// ends both sides (every wait bounded).
    #[test]
    fn under_a_slow_pack_versions_go_in_order_none_posted_is_lost_and_two_buffers_suffice() {
        let lane = Arc::new(PackLane::<(u64, u64)>::default());
        let (tx, rx) = std::sync::mpsc::channel();
        let packer = {
            let lane = lane.clone();
            std::thread::spawn(move || {
                let (mut held, mut packed) = (None, Vec::new());
                let mut k = 0u64;
                while lane.wait(&mut held, None) {
                    let (buffer, version) = held.take().unwrap();
                    packed.push(version);
                    // Uneven work: some packs end before the loop's next period, some span
                    // several (the work, not a wait for readiness).
                    k += 1;
                    std::thread::sleep(Duration::from_micros([50, 1500, 200, 4000, 0][(k % 5) as usize]));
                    lane.done((buffer, version));
                }
                let _ = tx.send(packed);
            })
        };
        let (mut made, mut version, mut posted) = (0u64, 0u64, Vec::new());
        let at = Instant::now();
        while version < 600 && at.elapsed() < Duration::from_secs(20) {
            version += 1;
            if let Some(spare) = lane.claim() {
                let buffer = spare.map_or_else(|| { made += 1; made }, |(b, _)| b);
                posted.push(version);
                lane.post((buffer, version));
            }
            std::thread::sleep(Duration::from_micros(700));
        }
        lane.quit();
        let packed = rx.recv_timeout(Duration::from_secs(10)).expect("the pack thread ends after the quit");
        packer.join().expect("the pack thread");
        assert!(made <= 2, "{made} buffers made: a third means a buffer was dropped");
        assert!(packed.windows(2).all(|w| w[0] < w[1]), "versions packed out of order");
        // Every posted version but possibly the last (the quit may beat its take) was packed.
        let n = packed.len();
        assert!(n + 1 >= posted.len() && posted[..n] == packed[..], "a posted version was lost or one never posted packed");
        assert!(posted.len() < version as usize, "fixture: the slow pack left the world owed at some periods");
    }

    fn queued(turns: &StageTurns, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while turns.waiting() != n {
            assert!(Instant::now() < deadline, "{} queued, not {n}", turns.waiting());
            std::thread::yield_now();
        }
    }

    #[test]
    fn stagers_take_turns_first_asked_first_served() {
        let turns = Arc::new(StageTurns::new(1));
        let first = turns.take(|| false).expect("a free turn is taken at once");
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut threads = Vec::new();
        for k in 0..4 {
            let (t, order) = (turns.clone(), order.clone());
            threads.push(std::thread::spawn(move || {
                let _turn = t.take(|| false).expect("a turn");
                order.lock().unwrap().push(k);
            }));
            // Each asks only once the one before is in the queue.
            queued(&turns, k + 1);
        }
        assert!(order.lock().unwrap().is_empty(), "nobody stages while the turn is held");
        drop(first);
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(*order.lock().unwrap(), vec![0, 1, 2, 3]);
    }

    #[test]
    fn no_more_turns_are_held_than_the_limit() {
        for limit in [1, 2, 3] {
            let turns = Arc::new(StageTurns::new(limit));
            let (now, most) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let (turns, now, most) = (turns.clone(), now.clone(), most.clone());
                    std::thread::spawn(move || {
                        let _turn = turns.take(|| false).expect("a turn");
                        let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(n, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(5));
                        now.fetch_sub(1, Ordering::SeqCst);
                    })
                })
                .collect();
            for t in threads {
                t.join().unwrap();
            }
            let most = most.load(Ordering::SeqCst);
            assert!(most >= 1 && most <= limit as u64, "{most} held at once, limit {limit}");
        }
    }

    #[test]
    fn a_stager_told_to_quit_leaves_the_queue_and_the_next_goes_on() {
        let turns = Arc::new(StageTurns::new(1));
        let held = turns.take(|| false).expect("a free turn");
        let quit = Arc::new(AtomicBool::new(false));
        let quitter = {
            let (turns, quit) = (turns.clone(), quit.clone());
            std::thread::spawn(move || turns.take(|| quit.load(Ordering::SeqCst)).is_some())
        };
        queued(&turns, 1);
        let next = {
            let turns = turns.clone();
            std::thread::spawn(move || turns.take(|| false).is_some())
        };
        queued(&turns, 2);
        quit.store(true, Ordering::SeqCst);
        assert!(!quitter.join().unwrap(), "the quitter gave up without a turn");
        queued(&turns, 1);
        drop(held);
        assert!(next.join().unwrap(), "the one behind it got its turn");
        assert_eq!(turns.waiting(), 0);
    }

    /// A 4×2×3 world at 2 px a voxel, rise 1: raster 8 wide, base 2·2 + 3·1 = 7.
    fn proj() -> Projection {
        let mut c = cubarium_voxel::Config::default();
        c.width = 4;
        c.height = 2;
        c.depth = 3;
        Projection::new(30.0, 2, 0, &c).unwrap()
    }

    fn solid(p: &Projection, cells: &[(u32, u32, u32)]) -> Arc<Vec<u64>> {
        let mut bits = vec![0u64; ((p.width * p.height * p.depth) as usize).div_ceil(64)];
        for &(x, y, z) in cells {
            let i = ((y * p.depth + z) * p.width + x) as usize;
            bits[i / 64] |= 1 << (i % 64);
        }
        Arc::new(bits)
    }

    #[test]
    fn a_screen_point_inverts_to_its_cell() {
        let p = proj();
        assert_eq!((p.s, p.rise, p.base), (2, 1, 7));
        // Animal 9 in cell (1, 0, 1): its front face is columns 2..=3, rows
        // base − (0+1)·2 − 1·1 = 4 ..= 5; its top face row 3.
        let map = PickMap::new(&p, solid(&p, &[]), &[((1, 0, 1), 9)], 1);
        assert_eq!(map.pick(2, 4, 0.0), Some(9));
        assert_eq!(map.pick(3, 5, 0.0), Some(9));
        assert_eq!(map.pick(2, 3, 0.0), Some(9), "its top face");
        assert_eq!(map.pick(4, 4, 0.0), None, "the next column");
        // Round the ring: column 2 + 8 is column 2.
        assert_eq!(map.pick(10, 4, 0.0), Some(9));
        // A rock in front (cell (1, 0, 0), rows 5..=6 front, 4 top) hides it where it
        // covers it.
        let hidden = PickMap::new(&p, solid(&p, &[(1, 0, 0)]), &[((1, 0, 1), 9)], 1);
        assert_eq!(hidden.pick(2, 5, 0.0), None);
        assert_eq!(hidden.pick(2, 4, 0.0), None, "the rock's top covers the body's front row 4");
        assert_eq!(hidden.pick(2, 3, 0.0), Some(9), "above the rock the body shows");
    }

    #[test]
    fn the_nearer_body_wins_and_a_near_miss_finds_the_nearest() {
        let p = proj();
        // Two bodies in one column: (0, 0, 0) in front of (0, 1, 1)? Same pixel rows differ;
        // put them where one walk meets both: (0, 0, 1) front rows 4..=5 and (0, 1, 2)
        // front rows 7 − 4 − 2 = 1 ..= 2 — no overlap, so stack the nearer at z 0 over
        // the farther's top face instead: (0, 0, 0) front rows 5..=6, (0, 0, 1) top row 4.
        let map = PickMap::new(&p, solid(&p, &[]), &[((0, 0, 0), 1), ((0, 0, 1), 2)], 1);
        assert_eq!(map.pick(0, 5, 0.0), Some(1));
        assert_eq!(map.pick(0, 4, 0.0), Some(1), "the nearer body's cap row before the farther's front");
        // Nothing at column 6, row 5; within 3 px the nearest drawn cell is body 1's
        // (columns 0..=1 round the ring from 6: 2 px away).
        assert_eq!(map.pick(6, 5, 0.0), None);
        assert_eq!(map.pick(6, 5, 3.0), Some(1));
        assert_eq!(map.pick(6, 5, 1.0), None);
    }

    #[test]
    fn a_body_across_the_seam_is_drawn_at_its_middle() {
        let p = proj();
        let map = PickMap::new(&p, solid(&p, &[]), &[((3, 0, 0), 5), ((0, 0, 0), 5)], 1);
        let (x, _) = map.animal_at(5).unwrap();
        // Pixels 6..=7 and then 0..=1 round the ring: the middle is 7.5, not 3.5.
        assert!((x - 7.5).abs() < 1e-3, "{x}");
    }

    // ---- still worlds (the fast preview tier) ----

    use super::super::super::light::{hold_plane_turns, preview_queues};
    use super::super::fast_preview_tests::sheltered;

    /// A GPU device opens here; a test needing one says so and passes without it.
    fn gpu_here() -> bool {
        match crate::sink::gpu::open_device() {
            Ok(_) => true,
            Err(e) => {
                eprintln!("skipped: no GPU device: {e:#}");
                false
            }
        }
    }

    /// A hosted renderer on a small lit presentation config of its own.
    fn still_host(name: &str) -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
        let dir = std::env::temp_dir().join(format!("cubarium-hosted-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("still.toml");
        std::fs::write(
            &config,
            "tilt_degrees = 30.0\npx_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n\n[light]\nsky_fade_s = 0.2\n",
        )
        .unwrap();
        let root = crate::manifest_dir().join("../..");
        let host = Hosted::new(HostedOptions { config, root, screen: (256, 128), fps: 120.0, highlight_mix: 0.4 });
        // The config is read once, at the start.
        let _ = std::fs::remove_dir_all(&dir);
        host.expect("a hosted renderer").into()
    }

    /// A bare terrain of its own (`mark`: no other test's terrain, so no sky plane of it
    /// is already known), as a candidate is handed over.
    fn candidate(width: u32, mark: u32) -> Arc<Prepared> {
        let c = cubarium_voxel::Config { width, height: 10, depth: 6, ..Default::default() };
        Arc::new(Prepared {
            world: sheltered(&c, mark),
            flora: Flora::new(cubarium_voxel_flora::FloraConfig::default()),
            fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::default()),
            label: String::new(),
            exec: cubarium_session::SimParams::default(),
        })
    }

    /// Take frames until `done` says so; the frames taken, oldest first.
    fn frames_until(host: &Hosted, within: Duration, mut done: impl FnMut(&[HostedFrame]) -> bool) -> Vec<HostedFrame> {
        let deadline = Instant::now() + within;
        let mut seen = Vec::new();
        loop {
            while let Some(mut f) = host.take_frame() {
                f.rgba = Vec::new();
                seen.push(f);
            }
            if let Some(e) = host.error() {
                panic!("the renderer failed: {e}");
            }
            if done(&seen) {
                return seen;
            }
            let brief: Vec<_> = seen.iter().map(|f| (f.generation, f.width, f.lighting_ready, f.settled)).collect();
            assert!(Instant::now() < deadline, "not within {within:?}: frames (generation, width, lit, settled) {brief:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Whether every still-world stager this renderer started has ended.
    fn stagers_done(host: &Hosted) -> bool {
        let threads = host.shared.threads.lock().unwrap();
        threads.iter().filter(|t| t.thread().name() == Some("cubarium-hosted-static")).all(|t| t.is_finished())
    }

    /// The packs of the world installed: staged and refused alike.
    fn packs(host: &Hosted) -> u64 {
        let guard = host.shared.sink.lock().unwrap();
        let st = guard.as_ref().expect("a world installed");
        st.sink.ticks_staged + st.sink.packs_skipped
    }

    /// **A preview gives its turn up once its first picture is up.** With every preview's
    /// sky plane held back, one more queued preview than there are turns still gets its
    /// first picture: none of them waits for another's lighting.
    #[test]
    fn a_queued_preview_gets_its_first_picture_while_the_ones_before_still_light() {
        let _queues = preview_queues();
        if !gpu_here() {
            return;
        }
        let held = hold_plane_turns();
        let hosts: Vec<_> = (0..STATIC_STAGERS + 1).map(|k| still_host(&format!("turns{k}"))).collect();
        for (k, host) in hosts.iter().enumerate() {
            let p = candidate(24, 100 + k as u32);
            host.show_still(move || Some(p), k, true);
        }
        for (k, host) in hosts.iter().enumerate() {
            let frames = frames_until(host, Duration::from_secs(60), |f| !f.is_empty());
            assert!(
                frames.iter().all(|f| !f.lighting_ready && !f.settled),
                "preview {k}'s lighting cannot have landed: {:?}",
                frames.iter().map(|f| (f.lighting_ready, f.settled)).collect::<Vec<_>>()
            );
        }
        assert_eq!(STAGE_TURNS.waiting(), 0, "no preview still waits for a turn");
        drop(hosts);
        drop(held);
    }

    /// **The wait for lighting is bounded.** A preview whose sky plane never comes keeps
    /// its first picture, and after the wait (a short one here) a frame says `settled`
    /// without its lighting, and its stager ends.
    #[test]
    fn a_preview_whose_lighting_never_lands_settles_after_the_wait() {
        let _queues = preview_queues();
        if !gpu_here() {
            return;
        }
        let held = hold_plane_turns();
        let host = still_host("cap");
        let wait = Duration::from_millis(300);
        *host.shared.light_wait.lock().unwrap() = wait;
        let p = candidate(26, 200);
        host.show_still(move || Some(p), 0, true);
        let frames = frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
        assert!(!frames[0].settled && !frames[0].lighting_ready, "the first picture is not the last");
        let first = Instant::now();
        let frames = frames_until(&host, wait + Duration::from_secs(10), |f| f.iter().any(|f| f.settled));
        let settled = frames.iter().find(|f| f.settled).unwrap();
        assert!(!settled.lighting_ready, "settled without its lighting");
        assert!(first.elapsed() >= wait / 2, "settled only after the wait for lighting");
        frames_until(&host, Duration::from_secs(10), |_| stagers_done(&host));
        drop(host);
        drop(held);
    }

    /// **A still world is packed once for its first picture and once more for its sky
    /// plane**, never while it waits for the plane, and not again after.
    #[test]
    fn a_preview_packs_once_more_when_its_sky_plane_lands_and_not_while_waiting() {
        let _queues = preview_queues();
        if !gpu_here() {
            return;
        }
        let held = hold_plane_turns();
        let host = still_host("packs");
        let p = candidate(28, 300);
        host.show_still(move || Some(p), 0, true);
        frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
        assert_eq!(packs(&host), 1, "the first picture's pack");
        std::thread::sleep(RESTAGE_EVERY * 8);
        assert_eq!(packs(&host), 1, "no pack while the plane is still to come");
        drop(held);
        frames_until(&host, Duration::from_secs(30), |f| f.iter().any(|f| f.lighting_ready && f.settled));
        assert_eq!(packs(&host), 2, "one pack took the plane in");
        frames_until(&host, Duration::from_secs(10), |_| stagers_done(&host));
        std::thread::sleep(RESTAGE_EVERY * 4);
        assert_eq!(packs(&host), 2, "and none after");
    }

    /// **A newer still world is never covered by an older one finishing late.** The first
    /// asked is held up opening until the second's picture is up; it then installs nothing,
    /// and the second stays.
    #[test]
    fn an_older_still_world_finishing_late_installs_nothing_over_a_newer_one() {
        let _queues = preview_queues();
        if !gpu_here() {
            return;
        }
        let host = still_host("order");
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let (older, newer) = (candidate(30, 400), candidate(20, 401));
        host.show_still(move || gate.recv().ok().map(|_| older), 0, false);
        host.show_still(move || Some(newer), 1, false);
        let frames = frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
        let (generation, width) = (frames[0].generation, frames[0].width);
        go.send(()).unwrap();
        frames_until(&host, Duration::from_secs(60), |_| stagers_done(&host));
        std::thread::sleep(Duration::from_millis(100));
        let late = frames_until(&host, Duration::from_secs(1), |_| true);
        assert!(
            late.iter().all(|f| (f.generation, f.width) == (generation, width)),
            "the older world's frames came after the newer's: {:?}",
            late.iter().map(|f| (f.generation, f.width)).collect::<Vec<_>>()
        );
        let installed = host.shared.sink.lock().unwrap().as_ref().map(|st| st.generation);
        assert_eq!(installed, Some(generation), "the newer world is still the one installed");
    }

    // ---- GPU memory over preview rounds (a measurement, run by hand) ----

    /// This process's GPU memory in MiB, as `nvidia-smi -q -d PIDS` lists it (graphics
    /// contexts included); None without nvidia-smi.
    fn own_gpu_mib() -> Option<u64> {
        let out = std::process::Command::new("nvidia-smi").args(["-q", "-d", "PIDS"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let pid = std::process::id().to_string();
        let mut mine = false;
        let mut total = 0;
        let mut seen = false;
        for line in text.lines() {
            let Some((k, v)) = line.split_once(':') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if k == "Process ID" {
                mine = v == pid;
            } else if mine && k == "Used GPU Memory" {
                total += v.trim_end_matches("MiB").trim().parse::<u64>().unwrap_or(0);
                seen = true;
                mine = false;
            }
        }
        seen.then_some(total)
    }

    fn report(label: &str) {
        let gpu = super::super::warm::shared_gpu().expect("the shared device");
        let c = gpu.device.get_internal_counters().hal;
        let s = gpu.pipeline_cache_stats();
        eprintln!(
            "PROBE {label:<10} gpu_mib={:?} buf_mem={} tex_mem={} allocs={} buffers={} textures={} views={} bind_groups={} bgl={} pipelines={} layouts={} shaders={} samplers={} encoders={} | cache pipelines={} shader_modules={} layouts={} hits={}",
            own_gpu_mib(),
            c.buffer_memory.read(),
            c.texture_memory.read(),
            c.memory_allocations.read(),
            c.buffers.read(),
            c.textures.read(),
            c.texture_views.read(),
            c.bind_groups.read(),
            c.bind_group_layouts.read(),
            c.render_pipelines.read(),
            c.pipeline_layouts.read(),
            c.shader_modules.read(),
            c.samplers.read(),
            c.command_encoders.read(),
            s.pipelines,
            s.shader_modules,
            s.layouts,
            s.hits,
        );
    }

    /// A still renderer drawing for `screen`.
    fn sized_host(name: &str, screen: (u32, u32)) -> Hosted {
        let dir = std::env::temp_dir().join(format!("cubarium-hosted-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let config = dir.join("still.toml");
        std::fs::write(
            &config,
            "tilt_degrees = 30.0\npx_per_voxel = \"auto\"\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n\n[light]\nsky_fade_s = 0.2\n",
        )
        .unwrap();
        let root = crate::manifest_dir().join("../..");
        let host = Hosted::new(HostedOptions { config, root, screen, fps: 120.0, highlight_mix: 0.4 });
        let _ = std::fs::remove_dir_all(&dir);
        host.expect("a hosted renderer")
    }

    fn world(width: u32, height: u32, mark: u32) -> Prepared {
        let c = cubarium_voxel::Config { width, height, depth: 6, ..Default::default() };
        Prepared {
            world: sheltered(&c, mark),
            flora: Flora::new(cubarium_voxel_flora::FloraConfig::default()),
            fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::default()),
            label: String::new(),
            exec: cubarium_session::SimParams::default(),
        }
    }

    /// **Measurement, not a check.** Rounds of four preview cards (worlds and screens of
    /// varied sizes), each staged to its settled picture, released and dropped as the
    /// picker does; then the live world opened and closed twice. Prints a `PROBE` line per
    /// round: this process's GPU memory, wgpu's internal counters (non-zero only with the
    /// `gpu-counters` feature) and the resident pipeline cache. Run:
    /// `cargo test -p cubarium --features gpu-counters --lib preview_rounds_gpu_memory -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn preview_rounds_gpu_memory() {
        // The device kept across the rounds it measures, and let go once at the end.
        let _device = crate::sink::gpu::GpuShutdownGuard;
        let _queues = preview_queues();
        if !gpu_here() {
            return;
        }
        report("start");
        let widths = [24u32, 40, 64, 32, 96, 48, 128, 28, 80, 56];
        let screens = [(256u32, 128u32), (320, 180), (200, 112), (384, 216), (288, 160)];
        for (round, &w) in widths.iter().enumerate() {
            let hosts: Vec<Hosted> = (0..4)
                .map(|k| {
                    let host = sized_host(&format!("r{round}c{k}"), screens[(round + k) % screens.len()]);
                    *host.shared.light_wait.lock().unwrap() = Duration::from_secs(10);
                    host
                })
                .collect();
            for (k, host) in hosts.iter().enumerate() {
                let p = Arc::new(world(w + 8 * k as u32, 10 + (round as u32 % 3) * 4, 1000 + 10 * round as u32 + k as u32));
                host.show_still(move || Some(p), k, true);
            }
            for host in &hosts {
                frames_until(host, Duration::from_secs(60), |f| f.iter().any(|f| f.settled));
                host.release();
            }
            drop(hosts);
            report(&format!("preview{}", round + 1));
        }
        for round in 0..2 {
            let session = cubarium_session::Session::new(cubarium_session::SessionOptions {
                exec: cubarium_session::SimParams { threads: 2, ..cubarium_session::SimParams::default() },
                ..cubarium_session::SessionOptions::default()
            });
            session.install(world(64 + 32 * round, 14, 2000 + round));
            let host = sized_host(&format!("live{round}"), (480, 270));
            session.set_hook(Some(host.hook()));
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut frames = 0;
            while Instant::now() < deadline && frames < 30 {
                while host.take_frame().is_some() {
                    frames += 1;
                }
                if let Some(e) = host.error() {
                    panic!("the live renderer failed: {e}");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            report(&format!("live{}+", round + 1));
            session.set_hook(None);
            session.close();
            drop(host);
            drop(session);
            report(&format!("live{}-", round + 1));
            eprintln!("PROBE live{} frames={frames}", round + 1);
        }
        let gpu = super::super::warm::shared_gpu().unwrap();
        gpu.device.poll(wgpu::PollType::Poll).unwrap();
        report("polled");
    }
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/pad-1s/fixed_study.rs"));
}

/// APP-LOCKED-ORTHO, the independent pass: a locked side looks down at the fixed view's own
/// elevation. The fixed view lifts the image `rise` px per voxel of depth at `s` px a voxel,
/// so its ray falls `rise / s` voxels per voxel of depth (hand-worked: 1/2 is 26.565°, 1/1 is
/// 45°, 1/3 is 18.435°); the oracle is also that ray as the core's oblique view draws it.
#[cfg(test)]
mod locked_elevation_indep {
    use super::free_cam::{FreeRig, FOV_Y_DEG};
    use super::Projection;
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreView};

    #[test]
    fn a_locked_side_looks_down_the_fixed_views_own_ray() {
        for (s, rise, deg) in [(2u32, 1u32, 26.565_05f32), (4, 4, 45.0), (3, 1, 18.434_95), (8, 3, 20.556_05)] {
            let ov = Projection { s, rise, width: 64, height: 32, depth: 16, raster_w: (64 * s) as u16,
                raster_h: (32 * s + 16 * rise) as u16, base: (32 * s + 16 * rise) as i32, cropped: false };
            let elevation = super::today_elevation(&ov);
            assert!((elevation - deg).abs() < 1e-3, "s {s} rise {rise}: {elevation}, hand-worked {deg}");
            // A free camera turned and tilted elsewhere, locked at that elevation and settled.
            let mut rig = FreeRig::new(CoreCamera::perspective([32.0, 8.0, 8.0], 20.0, 60.0, FOV_Y_DEG, 80.0));
            rig.ease_s = 0.0;
            rig.lock(elevation);
            rig.advance(0.0, 64);
            let size = (640, 360);
            let locked = rig.camera().view(size).forward;
            let fixed = CoreView::oblique(ov.s, ov.rise, ov.base, 0.0, 0.0, 1.0, size).forward;
            for i in 0..3 {
                assert!((locked[i] - fixed[i]).abs() < 1e-4, "s {s} rise {rise}: locked {locked:?}, fixed {fixed:?}");
            }
        }
    }
}

// Event samples preserve individual maxima/quantiles even when several packs land between app frames.
fn meter_event(event: &str, ms: f64, hold_ms: f64) {
    if meter_on() {
        let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        eprintln!("RENDER_METER {}", serde_json::json!({"event":event,"wall_s":wall_s,"ms":ms,"hold_ms":hold_ms}));
    }
}

fn meter_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_FRAME_LOG").is_some())
}

/// PIC-STARVE (measurement): the calling thread's scheduler counters from procfs, read around
/// a picture so a slow one tells working (`run_ns` grows) from waiting for a CPU while runnable
/// (`wait_ns`), from blocking (neither), and says whether it moved cores. Linux only; `None`
/// elsewhere or when procfs is unreadable.
#[derive(Clone, Copy, Debug, Default)]
struct ThreadSched {
    run_ns: u64,
    wait_ns: u64,
    migrations: u64,
    involuntary: u64,
    cpu: u32,
}

fn thread_sched() -> Option<ThreadSched> {
    let ss = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let mut ss = ss.split_whitespace().map(|x| x.parse::<u64>().ok());
    let (run_ns, wait_ns) = (ss.next()??, ss.next()??);
    let sched = std::fs::read_to_string("/proc/thread-self/sched").unwrap_or_default();
    let field = |key: &str| {
        sched.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == key).then(|| v.trim().parse::<u64>().ok()).flatten()
        })
    };
    // `stat`'s 39th field (the CPU it last ran on), counted after the name's closing ')'.
    let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap_or_default();
    let cpu = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(36)?.parse().ok()).unwrap_or(u32::MAX);
    Some(ThreadSched {
        run_ns,
        wait_ns,
        migrations: field("se.nr_migrations").unwrap_or(0),
        involuntary: field("nr_involuntary_switches").unwrap_or(0),
        cpu,
    })
}

/// The meter's fields for a picture between two [`thread_sched`] reads.
fn sched_fields(before: Option<ThreadSched>, after: Option<ThreadSched>) -> serde_json::Value {
    let (Some(b), Some(a)) = (before, after) else { return serde_json::json!({}) };
    serde_json::json!({"thread_cpu_ms": a.run_ns.saturating_sub(b.run_ns) as f64 / 1e6,
        "runq_ms": a.wait_ns.saturating_sub(b.wait_ns) as f64 / 1e6,
        "migrations": a.migrations.saturating_sub(b.migrations), "involuntary": a.involuntary.saturating_sub(b.involuntary),
        "cpu_from": b.cpu, "cpu_to": a.cpu})
}

/// RB-PACK: one pack's event, with its phases ([`crate::sink::gpu::pack_timer`], ms; `#`
/// names are counts) when the laps are on, so the bench reads each window's phase medians.
/// RF-SWITCH 4b: one fed version's encoder as a `RENDER_METER` `encoder` event (the bench's
/// `encoder_ms_*` and `encoder_phases_ms_p50`): its whole ms, the fed preparation's, the
/// encode's laps and the mark walk's, the meshes', and the list's records and bytes.
fn meter_encoder(ms: f64, prepare_ms: f64, feed: FeedTimes, laps: Option<([f64; 3], [f64; super::encode::MARK_LAPS])>, records: u64, bytes: u64) {
    if !meter_on() {
        return;
    }
    let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
    let mut phases = serde_json::Map::new();
    phases.insert("prepare".into(), serde_json::json!(prepare_ms));
    if let Some((l, m)) = laps {
        for (k, v) in ["marks", "instances", "shapes_glow"].into_iter().zip(l) {
            phases.insert(k.into(), serde_json::json!(v));
        }
        for (k, v) in ["marks_stands", "marks_cands", "marks_judge", "marks_apply", "marks_vine_detail"].into_iter().zip(m) {
            phases.insert(k.into(), serde_json::json!(v));
        }
    }
    phases.insert("fine_plants".into(), serde_json::json!(feed.fine_plants_ms));
    phases.insert("meshes".into(), serde_json::json!(feed.meshes_ms));
    eprintln!(
        "RENDER_METER {}",
        serde_json::json!({"event":"encoder","wall_s":wall_s,"ms":ms,"phases":phases,"list_records":records,"list_bytes":bytes})
    );
}

fn meter_pack(ms: f64) {
    if meter_on() {
        let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
        let phases: serde_json::Map<String, serde_json::Value> = crate::sink::gpu::pack_timer::phases()
            .into_iter()
            .map(|(k, v)| (k.to_string(), serde_json::json!(v)))
            .collect();
        eprintln!(
            "RENDER_METER {}",
            serde_json::json!({"event":"pack","wall_s":wall_s,"ms":ms,"hold_ms":0.0,"phases":phases})
        );
    }
}

#[cfg(test)]
#[path = "present_pace_independent.rs"]
mod present_pace_independent;

// DEV-ROWS (independent pass): set-by-name options and the frame cap through a hosted
// renderer with no world (no GPU).
#[cfg(test)]
#[path = "hosted_live_option_indep_tests.rs"]
mod hosted_live_option_indep_tests;

/// PIC-TESTS: the hardware sun's pending flag in both feature sets (no GPU).
#[cfg(test)]
#[path = "hosted_sun_pending_indep_tests.rs"]
mod hosted_sun_pending_indep_tests;

#[cfg(test)]
mod core_wait_tests {
    use super::{CORE_WAIT_AGAIN, CORE_WAIT_NOTE, CoreWait};
    use std::time::{Duration, Instant};

    /// BLANK-START: **a long wait for the render core reaches the app's log with its reason,
    /// at a bounded rate, and its end does too.** A presenter pass every 8 ms for three
    /// minutes of waiting: nothing before 30 s (a warm start says nothing), the first line at
    /// 30 s naming the reason, then one a minute (lines at 30, 90 and 150 s); the core's
    /// arrival then gives one "ready" line, and a second arrival none. A short wait that ends
    /// before 30 s logs nothing at all, and a later wait's clock starts afresh.
    #[test]
    fn a_long_core_wait_is_logged_with_its_reason_at_a_bounded_rate() {
        let t0 = Instant::now();
        let pass = Duration::from_millis(8);
        let mut wait = CoreWait::default();
        let mut lines = Vec::new();
        let passes = (180_000 / 8) as u32;
        for i in 0..passes {
            if let Some(l) = wait.waiting(t0 + pass * i, "they are being compiled") {
                lines.push((pass * i, l));
            }
        }
        let at: Vec<u64> = lines.iter().map(|(t, _)| t.as_secs()).collect();
        assert_eq!(at, vec![30, 90, 150], "lines at {at:?}: {lines:?}");
        assert_eq!(CORE_WAIT_NOTE, Duration::from_secs(30));
        assert_eq!(CORE_WAIT_AGAIN, Duration::from_secs(60));
        assert!(lines.iter().all(|(_, l)| l.contains("they are being compiled")), "the reason is named: {lines:?}");
        assert!(lines[0].1.contains("30 s"), "the first line says how long: {}", lines[0].1);
        let end = t0 + pass * passes;
        let ready = wait.have(end).expect("a told wait's end is logged");
        assert!(ready.contains("ready after 180 s"), "{ready}");
        assert_eq!(wait.have(end), None, "the end is logged once");

        // A short wait, then a long one: the long one's clock starts at its own beginning.
        let t1 = end + Duration::from_secs(5);
        assert_eq!(wait.waiting(t1, "short"), None);
        assert_eq!(wait.waiting(t1 + Duration::from_secs(29), "short"), None);
        assert_eq!(wait.have(t1 + Duration::from_secs(29)), None, "an untold wait ends silently");
        let t2 = t1 + Duration::from_secs(100);
        assert_eq!(wait.waiting(t2, "long"), None, "a new wait starts its own clock");
        assert!(wait.waiting(t2 + Duration::from_secs(30), "long").is_some());
    }
}

#[cfg(test)]
mod fail_log_tests {
    use super::{FAIL_LOG_EVERY, FailLog};
    use std::time::{Duration, Instant};

    /// VRAM-FIT-3: an error every pass for a minute prints its first at once, then at most one
    /// line per interval, and the count of those held back reaches the log.
    #[test]
    fn a_persisting_renderer_error_logs_once_then_at_a_bounded_rate() {
        let mut log = FailLog::default();
        let t0 = Instant::now();
        let pass = Duration::from_millis(8);
        let mut lines = Vec::new();
        for i in 0..7500u32 {
            if let Some(l) = log.note(&format!("submission {i} failed"), t0 + pass * i) {
                lines.push((i, l));
            }
        }
        assert_eq!(lines[0], (0, "submission 0 failed".to_string()), "the first error is printed at once");
        let span = pass * 7500;
        let most = (span.as_secs_f64() / FAIL_LOG_EVERY.as_secs_f64()).ceil() as usize + 1;
        assert!(lines.len() >= 2 && lines.len() <= most, "{} lines over {span:?}: {lines:?}", lines.len());
        assert!(lines[1].1.contains("more renderer errors"), "a later line says how many were held back: {:?}", lines[1]);
    }
}

#[cfg(test)]
mod graphics_tests {
    use super::{CoreWarm, Graphics, GraphicsState};
    use std::time::{Duration, Instant};

    /// LOAD-FAIL: **what the player is told of the render core follows the presenter's
    /// reading.** A world drawn through the core waits while its core is missing or building
    /// (the time counted from the first such pass); a failed build is reported with the
    /// renderer's reason; once the core is built, or for the fixed view, nothing is said and
    /// the clock starts afresh. A renderer with no core at all (not lit: `Failed` with no
    /// recorded build failure) says nothing either.
    #[test]
    fn the_player_is_told_a_failed_build_with_its_reason_and_a_slow_one_with_its_time() {
        let t0 = Instant::now();
        let s = Duration::from_secs(1);
        let mut g = Graphics::default();
        let none = || None::<String>;
        g.observe(t0, true, Some(&CoreWarm::Missing), none);
        assert_eq!((g.state, g.waited_s), (GraphicsState::Building, 0.0));
        g.observe(t0 + s * 40, true, Some(&CoreWarm::Building), none);
        assert_eq!(g.state, GraphicsState::Building);
        assert!((g.waited_s - 40.0).abs() < 1e-3, "40 s waited: {}", g.waited_s);
        assert!(g.reason.is_empty());
        g.observe(t0 + s * 50, true, Some(&CoreWarm::Failed), || Some("shader: bad binding".into()));
        assert_eq!(g.state, GraphicsState::Failed);
        assert_eq!(g.reason, "shader: bad binding");
        assert!((g.waited_s - 50.0).abs() < 1e-3, "the wait keeps counting: {}", g.waited_s);
        // The core built (the free camera's own compile): nothing to say.
        g.observe(t0 + s * 60, true, None, none);
        assert_eq!(g, Graphics::default());
        // The fixed view does not wait on the core, failed or not.
        g.observe(t0 + s * 70, false, Some(&CoreWarm::Failed), || Some("x".into()));
        assert_eq!(g.state, GraphicsState::Idle);
        g.observe(t0 + s * 70, false, Some(&CoreWarm::Building), none);
        assert_eq!(g.state, GraphicsState::Idle);
        // Not the lit tier: `Failed` without a failed build.
        g.observe(t0 + s * 80, true, Some(&CoreWarm::Failed), none);
        assert_eq!(g.state, GraphicsState::Idle);
        // A new wait counts from its own start.
        g.observe(t0 + s * 90, true, Some(&CoreWarm::Building), none);
        g.observe(t0 + s * 95, true, Some(&CoreWarm::Building), none);
        assert!((g.waited_s - 5.0).abs() < 1e-3, "a fresh clock: {}", g.waited_s);
    }
}
