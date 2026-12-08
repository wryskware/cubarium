//! The free camera's particles (RENDER-FX-PLAN, `design/render-particles-2026-10-21.md` §3, revised
//! after Astra's review): the packet a presenter hands the renderer each frame. Particles hold no
//! state: each one is a pure function of its emitter, its slot and its age in sim seconds,
//! evaluated on the CPU into quad instances the render core draws.
//!
//! **Who owns what (§3.2).** The presenter owns which emitters exist, their ids, schedules, times,
//! anchor, path and ecological `weight`. The renderer owns admission, the budget and retirement: an
//! emitter left out of a packet stops its births at that packet's `sim_s` and its particles finish
//! their life; the renderer's own budget multiplier starts at 0 on admission and eases with a finite
//! end; trimming never changes `count` or a surviving slot's phase.

/// What an emitter draws: its motion law and its look table. The lightning bolt is not one: it
/// stays in `atmos` (`shaders/rcore_sky.wgsl` `skBolt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A test and timing kind no default draws: specks wandering in a box.
    Probe,
    /// A burst from a point (the deterred bite).
    Puff,
    /// A drift along an arc from the anchor to `to` (the bud swarm).
    Swarm,
    /// Specks running along a path (colony worker trails).
    Trail,
    /// A plume at a point (spray at the foot of falls).
    Mist,
    /// A slow wander in a box (glow motes).
    Mote,
}

/// The budget's classes. Trimmed first: `Ambient`, then `Stream`, then `Event`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    Event,
    Stream,
    Ambient,
}

/// Presenter-assigned, stable for the emitter's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EmitterId(pub u64);

/// A path's points never change under one id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathId(pub u32);

/// When an emitter's slots are born.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Schedule {
    /// One cohort born at `start_s`.
    Once { life_s: f32 },
    /// Slot k is reborn every period, its phase from (seed, k) only.
    Repeat { period_s: f32, life_s: f32 },
}

/// One emitter, as the presenter sends it in every packet while it exists.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emitter {
    pub id: EmitterId,
    pub kind: Kind,
    pub class: Class,
    /// Look randomness only, never identity.
    pub seed: u32,
    pub schedule: Schedule,
    /// Unwrapped sim seconds: births begin.
    pub start_s: f64,
    /// Births stop; particles alive then finish their life. `None` while emitting.
    pub stop_s: Option<f64>,
    /// The presenter's ecological weight 0..1, analytic in sim time.
    pub weight: f32,
    /// World voxels (x along the ring, y up, z depth), canonical lap `0 <= x < W`.
    pub anchor: [f32; 3],
    /// Per kind, relative to the anchor: a swarm's target point, a puff's direction.
    pub to: [f32; 3],
    /// Trails: points relative to the anchor, continuous across `x = W`.
    pub path: Option<PathId>,
    /// Slots asked for; slot k's phase and seed depend on (seed, k) only.
    pub count: u16,
    pub size_vox: f32,
    /// A conservative radius round the anchor: path, motion and particle support.
    pub bound_vox: f32,
    /// An index into the kind's look table.
    pub tone: u8,
}

/// Everything the presenter says about the particles this frame.
#[derive(Clone, Copy, Debug)]
pub struct Packet<'a> {
    /// Changes on load, world switch or seek: the renderer clears everything.
    pub generation: u64,
    /// Unwrapped sim seconds this frame (held while paused).
    pub sim_s: f64,
    /// The complete set, sorted by id.
    pub emitters: &'a [Emitter],
    /// Every path an emitter in the set references.
    pub paths: &'a [(PathId, &'a [[f32; 3]])],
}

/// RS-DRAW: **one rimling swarm** (a pod: a group of tiny insects with one headcount) as the
/// presenter hands it the renderer each frame. A pod is never a body: the render core draws it
/// as a small, stable set of dots round `at` (`render_core::pod_dots`), on its own budget beside
/// the particles'.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pod {
    /// The sim's pod id (stable for the pod's life; ids never repeat).
    pub id: u64,
    /// Where it is drawn this frame, world voxels (x along the ring, y up, z depth), canonical
    /// lap `0 <= x < W`: the presenter's interpolation between the pod's last two motion steps.
    pub at: [f32; 3],
    /// Whole heads (0 draws nothing).
    pub count: u32,
    /// In the air (its dots in a ball round `at`) or settled on a host plant (spread over the
    /// host round its landing point).
    pub flying: bool,
    /// Settled on a plant whose leafy crown the presenter knows: `at` is the crown's middle and
    /// this its horizontal radius and half its height, voxels; the dots sit on the crown's
    /// outer leaves. `None`: settled dots in a ball of the look's settled spread round `at`.
    pub crown: Option<[f32; 2]>,
}
