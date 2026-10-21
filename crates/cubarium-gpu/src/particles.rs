//! Shared particle feed contract. P2 stores the feed; P1 supplies drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bolt,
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
#[derive(Clone, Debug, PartialEq)]
pub struct Emitter {
    pub kind: Kind,
    pub seed: u32,
    pub start_s: f64,
    pub end_s: f64,
    pub weight: f32,
    pub origin: [f32; 3],
    pub to: [f32; 3],
    pub path: std::ops::Range<u32>,
    pub count: u16,
    pub size_vox: f32,
    pub tone: u8,
}
