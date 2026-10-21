//! Tick-owned emitter history; weights are analytic in unwrapped simulation time.
//! Every feed is opt-in and off until Wrysk selects its look (render-particles §3/P2); the colony
//! kinds (COLONY-FX, P3) draw candidates whose values are `[particles.colony]`.
use cubarium_gpu::particles::{Class, Emitter, EmitterId, Kind, Packet, PathId, Schedule};
use cubarium_voxel::{TICK_HZ, VoxelView};
use cubarium_voxel_fauna::FaunaView;
use cubarium_voxel_flora::FloraView;
use serde::{Deserialize, Serialize};

mod colony;
pub use colony::ColonyFx;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticleConfig {
    pub on: bool,
    /// Maximum retained presenter descriptors; the renderer owns its instance budget.
    pub max: usize,
    /// Soft intersection depth in world voxels (consumed by the particle core).
    pub soft_vox: f32,
    /// Maximum screen radius in pixels (consumed by the particle core).
    pub max_px: f32,
    pub puff: bool,
    pub swarm: bool,
    pub trail: bool,
    pub mist: bool,
    pub mote: bool,
    /// Sim seconds an event's weight takes to rise and to fall (the renderer's budget for events
    /// eases over the same): an event lives about a second, so `emit_fade_s`'s 2 s would keep it
    /// dim for all its life. Its particles fade in and out by age, so a short ease never pops.
    pub event_fade_s: f32,
    /// The colony kinds' candidate values (COLONY-FX); none chosen yet.
    pub colony: colony::ColonyFx,
}
impl ParticleConfig {
    /// The renderer's knobs for these switches: the pass on with `on`, each kind drawn with its
    /// switch (every one off by default), the budget, the soft depth and the radius cap.
    pub fn look(&self) -> cubarium_gpu::wgpu_backend::render_core::particles::ParticleLook {
        use cubarium_gpu::wgpu_backend::render_core::particles::{ParticleLook, kind_index};
        let mut look = ParticleLook {
            on: self.on,
            max: self.max.min(u32::MAX as usize) as u32,
            soft_vox: self.soft_vox,
            max_px: self.max_px,
            event_fade_s: Some(self.event_fade_s),
            ..ParticleLook::default()
        };
        for (kind, on) in [
            (Kind::Puff, self.puff),
            (Kind::Swarm, self.swarm),
            (Kind::Trail, self.trail),
            (Kind::Mist, self.mist),
            (Kind::Mote, self.mote),
        ] {
            look.kinds[kind_index(kind)] = on;
        }
        look
    }
}

impl Default for ParticleConfig {
    fn default() -> Self {
        Self {
            on: false,
            max: 1024,
            soft_vox: 0.5,
            max_px: 64.0,
            puff: false,
            swarm: false,
            trail: false,
            mist: false,
            mote: false,
            event_fade_s: 0.25,
            colony: colony::ColonyFx::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Identity {
    Event,
    Trail(u64, cubarium_voxel_fauna::larva::LarvaHost),
}
struct Held {
    emitter: Emitter,
    identity: Identity,
    points: Vec<[f32; 3]>,
    wanted: bool,
    /// A puff that follows its biter's mouth: the mouth at the last two ticks it was seen.
    track: Option<colony::Track>,
    /// When its weight starts to rise: its `start_s`, or for a stream whose specks are already
    /// in flight when it is first seen (births from a period earlier), that first sight.
    shown_s: f64,
}

/// A borrowed complete frame. Paths own no geometry and are sorted by immutable id.
pub struct Frame<'a> {
    generation: u64,
    sim_s: f64,
    emitters: &'a [Emitter],
    paths: Vec<(PathId, &'a [[f32; 3]])>,
}
impl Frame<'_> {
    pub fn packet(&self) -> Packet<'_> {
        Packet {
            generation: self.generation,
            sim_s: self.sim_s,
            emitters: self.emitters,
            paths: &self.paths,
        }
    }
}

pub struct Effects {
    config: ParticleConfig,
    fade_s: f32,
    last_tick: Option<u64>,
    world: Option<u64>,
    // Local epoch derived from snapshot world identity, also changed by a same-world seek.
    generation: u64,
    next_emitter: u64,
    next_path: u32,
    held: Vec<Held>,
    emitters: Vec<Emitter>,
    /// Trail routes by (colony, host), rebuilt only when their ends move.
    routes: colony::Routes,
    /// The world's tick less the fauna layer's at the last observation. Every time here is on
    /// the fauna clock (its events' ticks); the frame clock is the world's, which runs ahead of
    /// it by the ticks the founding settled water before the animals came.
    offset_ticks: i64,
    #[cfg(test)]
    grounds_calls: usize,
}
impl Default for Effects {
    fn default() -> Self {
        Self::new(ParticleConfig::default(), 2.0)
    }
}
impl Effects {
    pub fn new(config: ParticleConfig, fade_s: f32) -> Self {
        Self {
            config,
            fade_s,
            last_tick: None,
            world: None,
            generation: 0,
            next_emitter: 0,
            next_path: 0,
            held: Vec::new(),
            emitters: Vec::new(),
            routes: colony::Routes::default(),
            offset_ticks: 0,
            #[cfg(test)]
            grounds_calls: 0,
        }
    }

    /// Consume a snapshot once, including the entire same-tick event group before moving
    /// the cursor. Ring gaps use only retained events, never inferred missing history.
    /// Loads carry no events; a world change or rewind is a cold start, not a crossfade.
    pub fn observe(
        &mut self,
        world: &VoxelView<'_>,
        flora: FloraView<'_>,
        fauna: FaunaView<'_>,
        world_id: Option<u64>,
    ) {
        if self.last_tick.is_none()
            || self.world != world_id
            || self.last_tick.is_some_and(|t| fauna.tick < t)
        {
            self.held.clear();
            self.emitters.clear();
            self.routes = colony::Routes::default();
            self.last_tick = None;
            self.generation = self.generation.wrapping_add(1);
            self.next_emitter = 0;
            self.next_path = 0;
        }
        self.world = world_id;
        self.offset_ticks = world.tick as i64 - fauna.tick as i64;
        if self.last_tick == Some(fauna.tick) {
            return;
        }
        let previous = self.last_tick;
        let now = fauna.tick as f64 / f64::from(TICK_HZ);
        let fades = self.fades();
        self.held.retain(|h| !expired(&h.emitter, now, fades));
        for h in &mut self.held {
            h.wanted = false;
        }
        if self.config.on {
            colony::observe(self, world, flora, fauna, previous);
        }
        for h in &mut self.held {
            let enabled = self.config.on
                && match h.identity {
                    Identity::Event => match h.emitter.kind {
                        Kind::Puff => self.config.puff,
                        Kind::Swarm => self.config.swarm,
                        _ => false,
                    },
                    Identity::Trail(..) => self.config.trail && h.wanted,
                };
            if !enabled {
                h.emitter.stop_s = Some(h.emitter.stop_s.map_or(now, |s| s.min(now)));
            }
        }
        self.last_tick = Some(fauna.tick);
    }

    /// Admit `emitter`, its weight rising from `shown_s` (at or after its `start_s`).
    fn admit_tracked(
        &mut self,
        mut emitter: Emitter,
        identity: Identity,
        points: Vec<[f32; 3]>,
        track: Option<colony::Track>,
        shown_s: f64,
    ) {
        if identity != Identity::Event {
            if let Some(h) = self
                .held
                .iter_mut()
                .find(|h| h.identity == identity && h.emitter.stop_s.is_none())
            {
                let (a, b) = (&h.emitter, &emitter);
                if a.anchor == b.anchor
                    && a.to == b.to
                    && a.kind == b.kind
                    && a.count == b.count
                    && a.size_vox == b.size_vox
                    && a.tone == b.tone
                    && a.schedule == b.schedule
                    && h.points == points
                {
                    h.wanted = true;
                    return;
                }
                // A path's points never change under one id. Stop the old stream and
                // allocate a fresh emitter/path; the renderer retains retiring geometry.
                h.emitter.stop_s = Some(shown_s);
            }
        }
        // Deny new records at the memory bound. The renderer owns fading/budget retirement.
        if self.held.len() >= self.config.max {
            return;
        }
        emitter.id = EmitterId(self.next_emitter);
        self.next_emitter += 1;
        if !points.is_empty() {
            emitter.path = Some(PathId(self.next_path));
            self.next_path += 1;
        }
        self.held.push(Held {
            emitter,
            identity,
            points,
            wanted: true,
            track,
            shown_s: shown_s.max(emitter.start_s),
        });
    }

    /// The fades by class: events their own, streams and ambient the glow ease's.
    fn fades(&self) -> Fades {
        Fades {
            stream: self.fade_s,
            event: self.config.event_fade_s,
        }
    }

    /// Build the COMPLETE set at this sim time. No frame delta or accumulated easing:
    /// pauses and different render cadences give identical packets at the same sim_s.
    /// Omission retires an emitter in P1; P2 never sends a delete instruction.
    /// [`Effects::frame`] at `world_s`, unwrapped seconds on the **world's** clock (what the
    /// sink's frame clock counts), turned to the fauna clock its emitters are timed on.
    pub fn frame_world(&mut self, world_s: f64) -> Frame<'_> {
        let now = world_s - self.offset_ticks as f64 / f64::from(TICK_HZ);
        self.frame(now)
    }

    /// The packet at `now`, unwrapped seconds on the fauna clock (`FaunaView::tick` ÷ `TICK_HZ`).
    pub fn frame(&mut self, now: f64) -> Frame<'_> {
        self.emitters.clear();
        let mut paths = Vec::new();
        let fades = self.fades();
        for h in &self.held {
            if expired(&h.emitter, now, fades) {
                continue;
            }
            let mut emitter = h.emitter;
            emitter.weight = weight(&emitter, h.shown_s, now, fades.of(emitter.class));
            if let Some(track) = &h.track {
                emitter.anchor = track.at(now);
            }
            if let Some(id) = emitter.path {
                paths.push((id, h.points.as_slice()));
            }
            self.emitters.push(emitter);
        }
        // Monotonic ids and stable retain preserve order without a per-frame sort.
        Frame {
            generation: self.generation,
            sim_s: now,
            emitters: &self.emitters,
            paths,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Fades {
    stream: f32,
    event: f32,
}
impl Fades {
    fn of(self, class: Class) -> f32 {
        if class == Class::Event { self.event } else { self.stream }
    }
}

fn rise(start_s: f64, now: f64, fade_s: f32) -> f32 {
    if now <= start_s {
        0.0
    } else if fade_s > 0.0 {
        ((now - start_s) / f64::from(fade_s)).clamp(0.0, 1.0) as f32
    } else {
        1.0
    }
}
fn weight(e: &Emitter, shown_s: f64, now: f64, fade_s: f32) -> f32 {
    match e.stop_s {
        Some(stop) if now >= stop => {
            rise(shown_s, stop, fade_s) * (1.0 - rise(stop, now, fade_s))
        }
        _ => rise(shown_s, now, fade_s),
    }
}
fn expired(e: &Emitter, now: f64, fades: Fades) -> bool {
    let fade_s = fades.of(e.class);
    match e.schedule {
        Schedule::Once { life_s } => now >= e.start_s + f64::from(life_s),
        Schedule::Repeat { .. } => e
            .stop_s
            .is_some_and(|s| now >= s + f64::from(fade_s.max(0.0))),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod indep_tests;
