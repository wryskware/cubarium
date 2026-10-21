//! PARTICLE-CORE (RENDER-FX-PLAN slice P1, `design/render-particles-2026-10-21.md` §3): the free
//! camera's particles. Three parts:
//!
//! - [`ParticleBook`], held by the [`VoxelRenderer`]: the presenter's packets turned into admitted,
//!   retiring and pending emitters. An emitter left out of a packet **retires**: its births stop at
//!   that packet's `sim_s` and its descriptor and path stay until its last particle's life ends. The
//!   renderer's **budget multiplier** starts at 0 when an emitter is admitted and eases linearly over
//!   [`ParticleLook::fade_s`] of sim time to 1 or 0 (a finite end), so a pause holds it; an emitter
//!   eased out to 0 is unadmitted. Trimming never changes `count` or a slot's phase.
//! - [`evaluate`]: every admitted emitter's particles worked out on the CPU from (seed, slot, age in
//!   sim seconds), one copy per lap of the ring the emitter's `bound_vox` can reach, culled to the
//!   view, capped at [`ParticleLook::max`] submitted instances (lowest priority dropped), and sorted
//!   back to front with ties broken by (id, slot, lap).
//! - [`CoreParticles`]: one instanced draw of soft quads (`shaders/rcore_particles.wgsl`) between
//!   `atmos` and the bloom, over `lit` and `bloom_src`, with one premultiplied-over blend.
//!
//! **Visibility, and its error (Astra's finding 9).** A fragment is tested against the front depth
//! `min(bitcast(surface.z), water entry depth)` (both linear view depth along the camera's axis) at
//! its pixel and at its four edge neighbours, weighted 1/2 and 1/8 each, each tap the soft test
//! `clamp((front - z) / soft_vox, 0, 1)`. Inside a surface this is the plain soft test. At a
//! silhouette the resolved surface is one representative sample, not the nearest; the cross spreads
//! the decision over about a pixel each way, so a particle beside a thin foreground edge is up to
//! half hidden (over-occlusion) in the pixel next to it, and one behind it shows through by up to the
//! same share in the edge pixel itself. Sub-pixel foliage that never won its pixel's surface hides
//! nothing. Particles under water are hidden, also behind falling sheets that are see-through.
#![forbid(unsafe_code)]

use std::collections::HashMap;

use super::camera::{CoreView, Mat4};
use crate::particles::{Class, Emitter, EmitterId, Kind, Packet, PathId, Schedule};

/// The drawing knobs (`[particles]`, §2.11). Presentation only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleLook {
    /// The particle pass at all.
    pub on: bool,
    /// Submitted instances at most (after lap copies); base slots are admitted up to it too.
    pub max: u32,
    /// The share of `max` under which emitters are admitted and kept; over it the lowest
    /// priority fade out.
    pub soft_share: f32,
    /// Sim seconds the budget multiplier takes from 0 to 1 (0: at once). `emit_fade_s`'s 2 s.
    pub fade_s: f32,
    /// Voxels in front of the scene over which a particle fades out.
    pub soft_vox: f32,
    /// The largest drawn radius, pixels.
    pub max_px: f32,
    /// Perspective only: view depth (voxels) under which a particle fades out, from half of it.
    pub near_vox: f32,
    /// Voxels below an active slicer cut over which a particle fades out.
    pub cut_band_vox: f32,
    /// Per kind, whether it is drawn ([`kind_index`]); every kind off until Wrysk picks a look.
    pub kinds: [bool; KINDS],
}

pub const KINDS: usize = 6;

pub fn kind_index(k: Kind) -> usize {
    match k {
        Kind::Probe => 0,
        Kind::Puff => 1,
        Kind::Swarm => 2,
        Kind::Trail => 3,
        Kind::Mist => 4,
        Kind::Mote => 5,
    }
}

impl Default for ParticleLook {
    fn default() -> Self {
        Self {
            on: true,
            max: 1024,
            soft_share: 0.8,
            fade_s: 2.0,
            soft_vox: 0.5,
            max_px: 64.0,
            near_vox: 2.0,
            cut_band_vox: 1.0,
            kinds: [false; KINDS],
        }
    }
}

impl ParticleLook {
    pub fn draws(&self, k: Kind) -> bool {
        self.kinds[kind_index(k)]
    }
    fn soft_cap(&self) -> u64 {
        (f64::from(self.max) * f64::from(self.soft_share.clamp(0.0, 1.0))).floor() as u64
    }
}

#[derive(Clone, Debug)]
struct Entry {
    e: Emitter,
    /// When the emitter was left out of a packet: its births stop then.
    retired_at: Option<f64>,
    admitted: bool,
    budget: f32,
    target: f32,
}

impl Entry {
    /// Births happen before this (unwrapped sim seconds).
    fn births_end(&self) -> f64 {
        let stop = self.e.stop_s.unwrap_or(f64::INFINITY);
        stop.min(self.retired_at.unwrap_or(f64::INFINITY))
    }
    /// When the last particle's life ends.
    fn end_of_life(&self) -> f64 {
        let end = self.births_end();
        match self.e.schedule {
            Schedule::Once { life_s } => {
                if end <= self.e.start_s { self.e.start_s } else { self.e.start_s + f64::from(life_s.max(0.0)) }
            }
            Schedule::Repeat { life_s, period_s } => {
                if end <= self.e.start_s { self.e.start_s } else { end + f64::from(life_s.min(period_s).max(0.0)) }
            }
        }
    }
    fn live_at(&self, t: f64) -> bool {
        t >= self.e.start_s && t < self.end_of_life()
    }
    /// The keep order: class (events kept longest), then the newest, then the id.
    fn keep_key(&self) -> (Class, std::cmp::Reverse<OrdF64>, EmitterId) {
        (self.e.class, std::cmp::Reverse(OrdF64(self.e.start_s)), self.e.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
struct OrdF64(f64);
impl Eq for OrdF64 {}
impl Ord for OrdF64 {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

/// The renderer's particle state: the presenter's emitters as admitted, retiring and pending,
/// their paths, the last packet's time and the revision ([`ParticleBook::revision`]).
#[derive(Clone, Debug, Default)]
pub struct ParticleBook {
    look: Option<ParticleLook>,
    generation: Option<u64>,
    sim_s: Option<f64>,
    /// Sorted by id.
    entries: Vec<Entry>,
    paths: HashMap<PathId, Vec<[f32; 3]>>,
    revision: u64,
    was_live: bool,
}

impl ParticleBook {
    pub fn look(&self) -> ParticleLook {
        self.look.unwrap_or_default()
    }

    /// New knobs, from the next packet on.
    pub fn set_look(&mut self, look: ParticleLook) {
        if self.look() != look {
            self.look = Some(look);
            self.revision += 1;
        }
    }

    /// Bumps when a drawn particle can have moved; idle when none are live. Repeating a packet
    /// at the same `sim_s` changes nothing.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The last packet's sim seconds.
    pub fn sim_s(&self) -> Option<f64> {
        self.sim_s
    }

    /// Emitters held (admitted, retiring or pending).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Admitted emitters' budget multipliers, by id.
    pub fn budgets(&self) -> Vec<(EmitterId, f32)> {
        self.entries.iter().filter(|e| e.admitted).map(|e| (e.e.id, e.budget)).collect()
    }

    /// Take this frame's packet.
    pub fn take(&mut self, packet: &Packet) {
        let look = self.look();
        let now = packet.sim_s;
        let mut changed = false;
        if self.generation != Some(packet.generation) {
            changed |= !self.entries.is_empty();
            self.entries.clear();
            self.paths.clear();
            self.sim_s = None;
            self.generation = Some(packet.generation);
        }
        let dt = match self.sim_s {
            Some(last) => (now - last).max(0.0),
            None => 0.0,
        };
        changed |= self.sim_s != Some(now);
        self.sim_s = Some(now);

        // Merge the complete set (sorted by id) into the held one.
        let mut incoming: Vec<&Emitter> = packet.emitters.iter().collect();
        incoming.sort_by_key(|e| e.id);
        incoming.dedup_by_key(|e| e.id);
        let mut merged = Vec::with_capacity(self.entries.len().max(incoming.len()));
        let mut old = std::mem::take(&mut self.entries).into_iter().peekable();
        let mut new = incoming.into_iter().peekable();
        loop {
            match (old.peek(), new.peek()) {
                (Some(o), Some(n)) if o.e.id == n.id => {
                    let mut o = old.next().unwrap();
                    let n = new.next().unwrap();
                    changed |= o.e != *n || o.retired_at.is_some();
                    o.e = *n;
                    o.retired_at = None;
                    merged.push(o);
                }
                (Some(o), Some(n)) if o.e.id < n.id => {
                    let mut o = old.next().unwrap();
                    if o.retired_at.is_none() {
                        o.retired_at = Some(now);
                        changed = true;
                    }
                    merged.push(o);
                }
                (Some(_), None) => {
                    let mut o = old.next().unwrap();
                    if o.retired_at.is_none() {
                        o.retired_at = Some(now);
                        changed = true;
                    }
                    merged.push(o);
                }
                (_, Some(_)) => {
                    let n = new.next().unwrap();
                    changed = true;
                    merged.push(Entry { e: *n, retired_at: None, admitted: false, budget: 0.0, target: 0.0 });
                }
                (None, None) => break,
            }
        }
        // Done: past their last particle, or retired before they were ever shown.
        merged.retain(|e| now < e.end_of_life() && (e.admitted || e.retired_at.is_none()));
        self.entries = merged;
        for (id, pts) in packet.paths {
            self.paths.entry(*id).or_insert_with(|| pts.to_vec());
        }
        let used: std::collections::HashSet<PathId> = self.entries.iter().filter_map(|e| e.e.path).collect();
        self.paths.retain(|id, _| used.contains(id));

        // The budget: keep the highest priority under the soft cap; admit pending ones that fit
        // the hard cap beside every held slot (retiring and fading ones keep theirs).
        let mut order: Vec<usize> = (0..self.entries.len()).collect();
        order.sort_by_key(|&i| self.entries[i].keep_key());
        let soft = look.soft_cap();
        let mut kept = 0u64;
        for &i in &order {
            let e = &mut self.entries[i];
            let slots = u64::from(e.e.count);
            let eligible = look.draws(e.e.kind) && e.e.count > 0;
            e.target = if eligible && kept + slots <= soft {
                kept += slots;
                1.0
            } else {
                0.0
            };
        }
        let mut held: u64 = self.entries.iter().filter(|e| e.admitted).map(|e| u64::from(e.e.count)).sum();
        for &i in &order {
            let e = &mut self.entries[i];
            if !e.admitted && e.target > 0.0 && held + u64::from(e.e.count) <= u64::from(look.max) {
                e.admitted = true;
                e.budget = 0.0;
                held += u64::from(e.e.count);
                changed = true;
            }
        }
        let step = if look.fade_s > 0.0 { (dt / f64::from(look.fade_s)) as f32 } else { 1.0 };
        for e in &mut self.entries {
            if !e.admitted {
                continue;
            }
            let b = if e.target > e.budget { (e.budget + step).min(e.target) } else { (e.budget - step).max(e.target) };
            changed |= b != e.budget;
            e.budget = b;
            if e.budget <= 0.0 && e.target <= 0.0 && dt > 0.0 {
                e.admitted = false;
                changed = true;
            }
        }
        let live = self.entries.iter().any(|e| e.admitted && e.budget > 0.0 && e.live_at(now));
        if changed && (live || self.was_live) {
            self.revision += 1;
        }
        self.was_live = live;
    }
}

// --- evaluation -------------------------------------------------------------------------------

/// One particle, worked out: world voxels (unwrapped), its radius, its premultiplied radiance and
/// coverage, and the light it sends the bloom (premultiplied).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub pos: [f32; 3],
    pub radius: f32,
    pub rgb: [f32; 3],
    pub alpha: f32,
    pub bloom: [f32; 3],
}

/// `world.wgsl`'s `cellHash`.
pub fn cell_hash(x: i32, y: i32, z: i32, salt: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ (z as u32).wrapping_mul(0xC2B2_AE3D)
        ^ (salt as u32).wrapping_mul(0x27D4_EB2F);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h
}

fn unit(h: u32) -> f32 {
    (h & 0xFF_FFFF) as f32 / 16_777_216.0
}

/// Slot `k`'s latest birth at `now` for an emitter born from `start_s` with births before
/// `births_end`: (the birth's sim seconds, its generation n), or `None` while the slot has none
/// alive. A repeating slot's phase is from (seed, k) only, so `count` never moves it; a slot shows
/// its latest birth, its life capped at the period.
pub fn birth(e: &Emitter, k: u32, now: f64, births_end: f64) -> Option<(f64, i64, f32)> {
    match e.schedule {
        Schedule::Once { life_s } => {
            let b = e.start_s;
            (b < births_end && now >= b && now - b < f64::from(life_s)).then_some((b, 0, life_s))
        }
        Schedule::Repeat { period_s, life_s } => {
            if period_s <= 0.0 {
                return None;
            }
            let p = f64::from(period_s);
            let phi = f64::from(unit(cell_hash(e.seed as i32, k as i32, 0, 231)));
            let mut n = ((now - e.start_s) / p - phi).floor();
            let last = ((births_end - e.start_s) / p - phi).ceil() - 1.0;
            if last.is_finite() {
                n = n.min(last);
            }
            if n < 0.0 || !n.is_finite() {
                return None;
            }
            let b = e.start_s + (n + phi) * p;
            let life = life_s.min(period_s);
            (now >= b && now - b < f64::from(life)).then_some((b, n as i64, life))
        }
    }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `Kind::Probe`'s look table (tests and timings only): a pale disc drawn over, a warm light added
/// (zero coverage) that feeds the bloom, and a dark opaque disc.
const PROBE_TONES: [([f32; 3], f32, f32); 3] = [([0.85, 0.85, 0.8], 0.8, 0.0), ([1.6, 0.9, 0.35], 0.0, 1.0), ([0.06, 0.06, 0.08], 1.0, 0.0)];

/// Particle `k` of `e` at `now` (births before `births_end`), times `gain`; `None` when dead.
pub fn particle(e: &Emitter, k: u32, now: f64, births_end: f64, gain: f32) -> Option<Particle> {
    let (b, n, life) = birth(e, k, now, births_end)?;
    let age = ((now - b) as f32 / life.max(1e-6)).clamp(0.0, 1.0);
    match e.kind {
        Kind::Probe => {
            let h = |salt: i32| unit(cell_hash(e.seed as i32, k as i32, n as i32, salt));
            let fade = smoothstep(0.0, 0.15, age) * (1.0 - smoothstep(0.7, 1.0, age));
            let a = fade * e.weight.clamp(0.0, 1.0) * gain;
            if a <= 0.0 {
                return None;
            }
            let off = [(h(232) * 2.0 - 1.0) * e.to[0], (h(233) * 2.0 - 1.0) * e.to[1] + 0.5 * e.size_vox * age, (h(234) * 2.0 - 1.0) * e.to[2]];
            let (rgb, cover, glow) = PROBE_TONES[usize::from(e.tone) % PROBE_TONES.len()];
            let pos = [e.anchor[0] + off[0], e.anchor[1] + off[1], e.anchor[2] + off[2]];
            // Premultiplied: a light (no coverage) adds its whole radiance.
            let share = if cover > 0.0 { cover } else { 1.0 };
            Some(Particle {
                pos,
                radius: 0.5 * e.size_vox,
                rgb: rgb.map(|c| c * a * share),
                alpha: a * cover,
                bloom: rgb.map(|c| c * a * glow),
            })
        }
        // Not drawn yet (their slices pick the look).
        _ => None,
    }
}

/// One submitted instance: a particle on a lap of the ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instance {
    pub id: EmitterId,
    pub slot: u32,
    pub lap: i32,
    /// View depth along the camera's axis from the picture's ray origin, voxels.
    pub depth: f32,
    pub p: Particle,
}

/// What [`evaluate`] did: base slots (admitted emitters' counts), particles alive, submitted
/// instances (lap copies in view, after the cap) and how many the cap dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub base: u32,
    pub alive: u32,
    pub submitted: u32,
    pub capped: u32,
}

fn planes(m: &Mat4) -> [([f32; 3], f32); 6] {
    let row = |r: usize| ([m[0][r], m[1][r], m[2][r]], m[3][r]);
    let (x, y, z, w) = (row(0), row(1), row(2), row(3));
    let add = |a: ([f32; 3], f32), b: ([f32; 3], f32), s: f32| ([a.0[0] + s * b.0[0], a.0[1] + s * b.0[1], a.0[2] + s * b.0[2]], a.1 + s * b.1);
    let mut p = [add(w, x, 1.0), add(w, x, -1.0), add(w, y, 1.0), add(w, y, -1.0), z, add(w, z, -1.0)];
    for (a, b) in &mut p {
        let n = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        if n > 0.0 {
            *a = a.map(|v| v / n);
            *b /= n;
        }
    }
    p
}

fn sphere_in(planes: &[([f32; 3], f32); 6], c: [f32; 3], r: f32) -> bool {
    planes.iter().all(|(a, b)| a[0] * c[0] + a[1] * c[1] + a[2] * c[2] + b >= -r)
}

/// Every admitted emitter's particles at the book's time, through `view`, in a world `dims`
/// voxels: lap copies in view, at most `look.max` (lowest priority dropped), back to front, ties
/// by (id, slot, lap). Appends to `out` (cleared first).
pub fn evaluate(book: &ParticleBook, view: &CoreView, dims: [f32; 3], out: &mut Vec<Instance>) -> Counts {
    out.clear();
    let mut counts = Counts::default();
    let look = book.look();
    let Some(now) = book.sim_s else { return counts };
    if !look.on {
        return counts;
    }
    let pl = planes(&view.view_proj);
    let (o, f) = (view.rays.origin, view.forward);
    let depth = |p: [f32; 3]| (p[0] - o[0]) * f[0] + (p[1] - o[1]) * f[1] + (p[2] - o[2]) * f[2];
    let mut order: Vec<&Entry> = book.entries.iter().filter(|e| e.admitted && e.budget > 0.0 && look.draws(e.e.kind)).collect();
    order.sort_by_key(|e| e.keep_key());
    let w = dims[0];
    for e in order {
        counts.base += u32::from(e.e.count);
        let laps = super::super::mesh_core::laps(view, dims, e.e.bound_vox.max(0.0));
        let laps = (laps.start - 1)..(laps.end + 1);
        let births_end = e.births_end();
        for k in 0..u32::from(e.e.count) {
            let Some(p) = particle(&e.e, k, now, births_end, e.budget) else { continue };
            counts.alive += 1;
            for lap in laps.clone() {
                let dx = lap as f32 * w;
                let ac = [e.e.anchor[0] + dx, e.e.anchor[1], e.e.anchor[2]];
                if !sphere_in(&pl, ac, e.e.bound_vox) {
                    continue;
                }
                let c = [p.pos[0] + dx, p.pos[1], p.pos[2]];
                if !sphere_in(&pl, c, p.radius) {
                    continue;
                }
                if out.len() as u32 >= look.max {
                    counts.capped += 1;
                    continue;
                }
                out.push(Instance { id: e.e.id, slot: k, lap, depth: depth(c), p: Particle { pos: c, ..p } });
            }
        }
    }
    out.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.id.cmp(&b.id)).then(a.slot.cmp(&b.slot)).then(a.lap.cmp(&b.lap)));
    counts.submitted = out.len() as u32;
    counts
}
