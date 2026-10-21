//! Tick-owned emitter history; weights are analytic in unwrapped simulation time.
//! All feeds are opt-in Probes until Wrysk selects their looks (render-particles §3/P2).
use cubarium_gpu::particles::{Emitter, EmitterId, Packet, PathId, Schedule};
use cubarium_voxel::{TICK_HZ, VoxelView};
use cubarium_voxel_fauna::FaunaView;
use cubarium_voxel_flora::FloraView;
use serde::{Deserialize, Serialize};

mod colony;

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
    /// Lifetime of event Probes in simulation seconds; no selected colony look yet.
    pub probe_lifetime_s: f64,
}
impl Default for ParticleConfig {
    fn default() -> Self {
        Self {
            on: false,
            max: 1024,
            soft_vox: 1.0,
            max_px: 64.0,
            puff: false,
            swarm: false,
            trail: false,
            mist: false,
            mote: false,
            probe_lifetime_s: 2.0,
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
            self.last_tick = None;
            self.generation = self.generation.wrapping_add(1);
            self.next_emitter = 0;
            self.next_path = 0;
        }
        self.world = world_id;
        if self.last_tick == Some(fauna.tick) {
            return;
        }
        let previous = self.last_tick;
        let now = fauna.tick as f64 / f64::from(TICK_HZ);
        let fade_s = self.fade_s;
        self.held.retain(|h| !expired(&h.emitter, now, fade_s));
        for h in &mut self.held {
            h.wanted = false;
        }
        if self.config.on {
            colony::observe(self, world, flora, fauna, previous);
        }
        for h in &mut self.held {
            let enabled = self.config.on
                && match h.identity {
                    Identity::Event => {
                        if h.emitter.tone == 0 {
                            self.config.puff
                        } else {
                            self.config.swarm
                        }
                    }
                    Identity::Trail(..) => self.config.trail && h.wanted,
                };
            if !enabled {
                h.emitter.stop_s = Some(h.emitter.stop_s.map_or(now, |s| s.min(now)));
            }
        }
        self.last_tick = Some(fauna.tick);
    }

    fn admit(&mut self, mut emitter: Emitter, identity: Identity, points: Vec<[f32; 3]>) {
        if identity != Identity::Event {
            if let Some(h) = self
                .held
                .iter_mut()
                .find(|h| h.identity == identity && h.emitter.stop_s.is_none())
            {
                if h.emitter.anchor == emitter.anchor
                    && h.emitter.to == emitter.to
                    && h.points == points
                {
                    h.wanted = true;
                    return;
                }
                // A path's points never change under one id. Stop the old stream and
                // allocate a fresh emitter/path; the renderer retains retiring geometry.
                h.emitter.stop_s = Some(emitter.start_s);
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
        });
    }

    /// Build the COMPLETE set at this sim time. No frame delta or accumulated easing:
    /// pauses and different render cadences give identical packets at the same sim_s.
    /// Omission retires an emitter in P1; P2 never sends a delete instruction.
    pub fn frame(&mut self, now: f64) -> Frame<'_> {
        self.emitters.clear();
        let mut paths = Vec::new();
        for h in &self.held {
            if expired(&h.emitter, now, self.fade_s) {
                continue;
            }
            let mut emitter = h.emitter.clone();
            emitter.weight = weight(&emitter, now, self.fade_s);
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

fn rise(start_s: f64, now: f64, fade_s: f32) -> f32 {
    if now <= start_s {
        0.0
    } else if fade_s > 0.0 {
        ((now - start_s) / f64::from(fade_s)).clamp(0.0, 1.0) as f32
    } else {
        1.0
    }
}
fn weight(e: &Emitter, now: f64, fade_s: f32) -> f32 {
    match e.stop_s {
        Some(stop) if now >= stop => {
            rise(e.start_s, stop, fade_s) * (1.0 - rise(stop, now, fade_s))
        }
        _ => rise(e.start_s, now, fade_s),
    }
}
fn expired(e: &Emitter, now: f64, fade_s: f32) -> bool {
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
