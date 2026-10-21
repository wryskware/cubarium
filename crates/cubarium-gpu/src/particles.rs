//! The free camera's particles (RENDER-FX-PLAN, `design/render-particles-2026-10-21.md` §3):
//! the emitter records a presenter hands the renderer each frame. Particles hold no state:
//! each one is a pure function of its emitter and the frame clock, worked out in the vertex
//! shader (`shaders/rcore_particles.wgsl`). The renderer owns the slot allocation, the
//! budget trim and the LOD collapse; the presenter owns each emitter's existence, place,
//! time and eased weight.

/// What an emitter draws: its motion law and its look table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The lightning bolt (slice P1): a box over the strike's bounds. The renderer makes
    /// this emitter itself from `Weather.last_strike`; a presenter never sends one.
    Bolt,
    /// A test and timing kind no default draws: specks wandering in a small box.
    Probe,
    /// A burst from a point (the deterred bite).
    Puff,
    /// A drift along an arc from `origin` to `to` (the bud swarm).
    Swarm,
    /// Specks running along a polyline (colony worker trails).
    Trail,
    /// A plume at a point (spray at the foot of falls).
    Mist,
    /// A slow wander in a box (glow motes).
    Mote,
}

/// The budget's trim order: over the soft cap, the lowest class fades first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    /// One sim event: a puff, a swarm, the bolt. Trimmed last.
    Event,
    /// Continuous along a path or at a place: trails, mist.
    Stream,
    /// Atmosphere: motes. Trimmed first.
    Ambient,
}

impl Kind {
    /// The kind's budget class (§2.8).
    pub fn class(self) -> Class {
        match self {
            Kind::Bolt | Kind::Puff | Kind::Swarm | Kind::Probe => Class::Event,
            Kind::Trail | Kind::Mist => Class::Stream,
            Kind::Mote => Class::Ambient,
        }
    }
}

/// One emitter, as the presenter sends it each frame ([`crate::VoxelRenderer::set_particles`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Emitter {
    pub kind: Kind,
    /// A hash of the event's identity (tick, colony and biter ids, a strike's seed): the
    /// same event draws the same particles on every replay.
    pub seed: u32,
    /// Sim seconds.
    pub start_s: f64,
    /// Sim seconds; `f64::INFINITY` while live.
    pub end_s: f64,
    /// 0..1, eased by the presenter on the frame clock. Multiplies every particle's alpha.
    pub weight: f32,
    /// World voxels, unwrapped (`x` may pass the ring's width).
    pub origin: [f32; 3],
    /// A swarm's target, a puff's direction.
    pub to: [f32; 3],
    /// Into the polyline buffer (trails).
    pub path: std::ops::Range<u32>,
    /// Slots asked for.
    pub count: u16,
    pub size_vox: f32,
    /// An index into the kind's look table.
    pub tone: u8,
}
