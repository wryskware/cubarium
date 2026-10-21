//! Shared §3 particle feed contract. P2 stores packets; P1 supplies drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Probe,
    Puff,
    Swarm,
    Trail,
    Mist,
    Mote,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Event,
    Stream,
    Ambient,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EmitterId(pub u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Schedule {
    Once { life_s: f32 },
    Repeat { period_s: f32, life_s: f32 },
}
#[derive(Clone, Debug, PartialEq)]
pub struct Emitter {
    pub id: EmitterId,
    pub kind: Kind,
    pub class: Class,
    pub seed: u32,
    pub schedule: Schedule,
    pub start_s: f64,
    pub stop_s: Option<f64>,
    pub weight: f32,
    pub anchor: [f32; 3],
    pub to: [f32; 3],
    pub path: Option<PathId>,
    pub count: u16,
    pub size_vox: f32,
    pub bound_vox: f32,
    pub tone: u8,
}
pub struct Packet<'a> {
    pub generation: u64,
    pub sim_s: f64,
    pub emitters: &'a [Emitter],
    pub paths: &'a [(PathId, &'a [[f32; 3]])],
}
