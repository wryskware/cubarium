//! Tick-owned particle memory, with weights advanced only by the frame clock.
//! All feeds are opt-in Probes until their looks are selected (render-particles P2).
use cubarium_gpu::particles::Emitter;
use cubarium_voxel::VoxelView;
use cubarium_voxel_fauna::FaunaView;
use cubarium_voxel_flora::FloraView;
use serde::{Deserialize, Serialize};

mod colony;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticleConfig {
    pub on: bool,
    /// Maximum retained emitter records; admission starts at zero weight.
    pub max: usize,
    /// Soft intersection depth in world voxels (consumed by the particle core).
    pub soft_vox: f32,
    /// Maximum screen radius in pixels (consumed by the particle core).
    pub max_px: f32,
    pub bolt: bool,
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
            bolt: false,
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
    retired: bool,
    // An emitter cannot gain weight for frame time preceding its admission.
    admitted_s: f64,
}

pub struct Effects {
    config: ParticleConfig,
    fade_s: f32,
    last_tick: Option<u64>,
    world: Option<u64>,
    frame_s: Option<f64>,
    held: Vec<Held>,
    emitters: Vec<Emitter>,
    path: Vec<[f32; 3]>,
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
            frame_s: None,
            held: Vec::new(),
            emitters: Vec::new(),
            path: Vec::new(),
            #[cfg(test)]
            grounds_calls: 0,
        }
    }

    /// Read each observed tick once. A new world or rewind retires the previous feed;
    /// only still-live events actually present in the new view can be admitted.
    pub fn observe(
        &mut self,
        world: &VoxelView<'_>,
        flora: FloraView<'_>,
        fauna: FaunaView<'_>,
        world_id: Option<u64>,
    ) {
        let reset = self.world != world_id || self.last_tick.is_some_and(|t| fauna.tick < t);
        if reset {
            for h in &mut self.held {
                h.retired = true;
            }
            self.last_tick = None;
        }
        self.world = world_id;
        if self.last_tick == Some(fauna.tick) {
            return;
        }
        let previous = self.last_tick;
        self.last_tick = Some(fauna.tick);
        for h in &mut self.held {
            h.wanted = false;
        }
        if !self.config.on {
            return;
        }
        colony::observe(self, world, flora, fauna, previous);
    }

    fn admit(&mut self, emitter: Emitter, identity: Identity, points: Vec<[f32; 3]>, now: f64) {
        if identity != Identity::Event {
            if let Some(h) = self
                .held
                .iter_mut()
                .find(|h| !h.retired && h.identity == identity)
            {
                // Keep this live stream's time and weight, updating its geometry only.
                h.emitter.origin = emitter.origin;
                h.emitter.to = emitter.to;
                h.points = points;
                h.wanted = true;
                return;
            }
        }
        // Never evict a visible record: deny a new, zero-weight emitter at the bound.
        if self.held.len() >= self.config.max {
            return;
        }
        self.held.push(Held {
            emitter,
            identity,
            points,
            wanted: true,
            retired: false,
            admitted_s: now,
        });
    }

    /// Sim seconds including the frame fraction: pausing holds weights, and rewinding
    /// advances none. Removing or expiring a feed fades it to zero before retirement.
    pub fn frame(&mut self, now: f64) -> (&[Emitter], &[[f32; 3]]) {
        let previous = self.frame_s.replace(now).unwrap_or(now);
        for h in &mut self.held {
            if now < previous {
                h.admitted_s = h.admitted_s.min(now);
            }
            let dt = (now - previous.max(h.admitted_s)).max(0.0) as f32;
            let live = !h.retired
                && self.config.on
                && now < h.emitter.end_s
                && match h.identity {
                    Identity::Event => match h.emitter.tone {
                        0 => self.config.puff,
                        _ => self.config.swarm,
                    },
                    Identity::Trail(..) => self.config.trail && h.wanted,
                };
            let target = if live { 1.0 } else { 0.0 };
            let step = if self.fade_s > 0.0 {
                dt / self.fade_s
            } else if dt > 0.0 {
                1.0
            } else {
                0.0
            };
            h.emitter.weight += (target - h.emitter.weight).clamp(-step, step);
            if !live {
                h.retired = true;
            }
        }
        self.held.retain(|h| !h.retired || h.emitter.weight > 0.0);
        self.emitters.clear();
        self.path.clear();
        for h in &self.held {
            let mut emitter = h.emitter.clone();
            let start = self.path.len() as u32;
            self.path.extend_from_slice(&h.points);
            emitter.path = start..self.path.len() as u32;
            self.emitters.push(emitter);
        }
        (&self.emitters, &self.path)
    }
}

#[cfg(test)]
mod tests;
