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

/// The colony kinds (COLONY-FX, slice P3): trails, puffs, swarms.
pub mod colony;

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
    /// [`Class::Event`] emitters' own `fade_s`, when set (COLONY-FX): an event lives about a
    /// second, so a 2 s ease would keep it dim for all its life. Its particles fade in by age,
    /// so a short ease never pops. `None`: `fade_s`.
    pub event_fade_s: Option<f32>,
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
            event_fade_s: None,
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
    paths: HashMap<PathId, colony::Path>,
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
            self.paths.entry(*id).or_insert_with(|| colony::Path::new(pts));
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
        let mut fresh = vec![false; self.entries.len()];
        for &i in &order {
            let e = &mut self.entries[i];
            if !e.admitted && e.target > 0.0 && held + u64::from(e.e.count) <= u64::from(look.max) {
                e.admitted = true;
                e.budget = 0.0;
                fresh[i] = true;
                held += u64::from(e.e.count);
                changed = true;
            }
        }
        let step_of = |fade_s: f32| if fade_s > 0.0 { (dt / f64::from(fade_s)) as f32 } else { 1.0 };
        let (step, event_step) = (step_of(look.fade_s), step_of(look.event_fade_s.unwrap_or(look.fade_s)));
        for (e, fresh) in self.entries.iter_mut().zip(fresh) {
            // Admitted this frame: at 0 until the next.
            if !e.admitted || fresh {
                continue;
            }
            let step = if e.e.class == Class::Event { event_step } else { step };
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
/// `path` is the emitter's, when it names one the book holds.
pub fn particle(e: &Emitter, k: u32, now: f64, births_end: f64, gain: f32, path: Option<&colony::Path>) -> Option<Particle> {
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
        Kind::Puff | Kind::Swarm | Kind::Trail => colony::particle(e, k, n, b, life, now, path, gain),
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
    /// WRAP-RENDER: the copy's lap in z (0 on a ring).
    pub lap_z: i32,
    /// View depth along the camera's axis from the picture's ray origin, voxels.
    pub depth: f32,
    pub p: Particle,
    /// RS-DRAW: voxels behind the front surface within which it is still drawn, on that
    /// surface (a swarm's dot on the leaves of the crown it sits in); 0 for a particle.
    pub reach_vox: f32,
    /// RIMLING-SHAPE: the dot shape (`Disc` = 0 for every particle; pod dots carry [`super::pod_dots::PodLook::shape`]).
    pub shape: super::pod_dots::DotShape,
}

/// What [`evaluate`] did: base slots (admitted emitters' counts), particles alive, submitted
/// instances (lap copies in view, after the cap) and how many the cap dropped; VIEW-DISTANCE:
/// the (particle, lap) pairs the per-particle loop visited.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub base: u32,
    pub alive: u32,
    pub submitted: u32,
    pub capped: u32,
    pub lap_visits: u32,
}

pub(super) fn planes(m: &Mat4) -> [([f32; 3], f32); 6] {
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

pub(super) fn sphere_in(planes: &[([f32; 3], f32); 6], c: [f32; 3], r: f32) -> bool {
    planes.iter().all(|(a, b)| a[0] * c[0] + a[1] * c[1] + a[2] * c[2] + b >= -r)
}

/// VIEW-DISTANCE: the laps `(x lap, z lap)` on which a sphere of radius `r` round `anchor` (its
/// canonical copy) is in view: one more each side of the camera's laps, those whose copy is in
/// the frustum `pl` and, on a torus (`wrap_z`), inside the haze and still a pixel across.
pub(super) fn laps_in_view(view: &CoreView, pl: &[([f32; 3], f32); 6], dims: [f32; 3], wrap_z: bool, anchor: [f32; 3], r: f32) -> Vec<(i32, i32)> {
    let r = r.max(0.0);
    let (w, d) = (dims[0], dims[2]);
    let rect: Vec<(i32, i32)> = if wrap_z {
        let l = super::super::mesh_core::laps_2d(view, dims, true, r);
        let (xs, zs) = ((l.x.start - 1)..(l.x.end + 1), (l.z.start - 1)..(l.z.end + 1));
        zs.flat_map(|kz| xs.clone().map(move |kx| (kx, kz))).collect()
    } else {
        let laps = super::super::mesh_core::laps(view, dims, r);
        ((laps.start - 1)..(laps.end + 1)).map(|lap| (lap, 0)).collect()
    };
    rect.into_iter()
        .filter(|&(lap, lap_z)| {
            let ac = [anchor[0] + lap as f32 * w, anchor[1], anchor[2] + lap_z as f32 * d];
            sphere_in(pl, ac, r)
                && (!wrap_z
                    || super::super::mesh_core::haze_reach(view, ac.map(|v| v - r), ac.map(|v| v + r))
                        && super::super::mesh_core::px_reach(view, ac.map(|v| v - r), ac.map(|v| v + r)))
        })
        .collect()
}

/// The instances' draw order: back to front, ties by (id, slot, lap, z lap).
pub(super) fn back_to_front(out: &mut [Instance]) {
    out.sort_by(|a, b| b.depth.total_cmp(&a.depth).then(a.id.cmp(&b.id)).then(a.slot.cmp(&b.slot)).then(a.lap.cmp(&b.lap)).then(a.lap_z.cmp(&b.lap_z)));
}

/// Every admitted emitter's particles at the book's time, through `view`, in a world `dims`
/// voxels: lap copies in view, at most `look.max` (lowest priority dropped), back to front, ties
/// by (id, slot, lap). Appends to `out` (cleared first).
pub fn evaluate(book: &ParticleBook, view: &CoreView, dims: [f32; 3], out: &mut Vec<Instance>) -> Counts {
    evaluate_in(book, view, dims, false, out)
}

/// [`evaluate`] for a world that wraps in z too (`wrap_z`, a torus, WRAP-RENDER) or not: on a
/// torus the lap copies run both ways ([`super::super::mesh_core::laps_2d`], one more each
/// side as on the ring), each emitter drawn on a lap only while a voxel there is still a pixel
/// across ([`super::super::mesh_core::px_reach`], §3.1's ≥ 1 px rule); ties by (id, slot, lap,
/// z lap).
pub fn evaluate_in(book: &ParticleBook, view: &CoreView, dims: [f32; 3], wrap_z: bool, out: &mut Vec<Instance>) -> Counts {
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
    let d = dims[2];
    for e in order {
        counts.base += u32::from(e.e.count);
        // VIEW-DISTANCE: the emitter's laps kept once, before its particles: those whose copy
        // of its bound is in the frustum and, on a torus, inside the haze and still a pixel
        // across (what each particle used to test again, lap by lap).
        let laps = laps_in_view(view, &pl, dims, wrap_z, e.e.anchor, e.e.bound_vox);
        let births_end = e.births_end();
        let path = e.e.path.and_then(|id| book.paths.get(&id));
        for k in 0..u32::from(e.e.count) {
            let Some(p) = particle(&e.e, k, now, births_end, e.budget, path) else { continue };
            counts.alive += 1;
            for &(lap, lap_z) in &laps {
                counts.lap_visits += 1;
                let (dx, dz) = (lap as f32 * w, lap_z as f32 * d);
                let c = [p.pos[0] + dx, p.pos[1], p.pos[2] + dz];
                if !sphere_in(&pl, c, p.radius) {
                    continue;
                }
                if out.len() as u32 >= look.max {
                    counts.capped += 1;
                    continue;
                }
                out.push(Instance {
                    id: e.e.id,
                    slot: k,
                    lap,
                    lap_z,
                    depth: depth(c),
                    p: Particle { pos: c, ..p },
                    reach_vox: 0.0,
                    shape: super::pod_dots::DotShape::Disc,
                });
            }
        }
    }
    back_to_front(out);
    counts.submitted = out.len() as u32;
    counts
}

// --- the pass -------------------------------------------------------------------------------

use super::super::Gpu;
use super::{entry, float2d, group, layout, sampled, uniform};

/// `rcore_particles.wgsl`'s `PartCam`, bytes.
const CAM_BYTES: u64 = 64 + 5 * 16;
/// `PInst`, bytes.
const INST_BYTES: u64 = 64;

/// The particle pass's WGSL, composed after the core's (`super::source`).
pub fn source() -> anyhow::Result<String> {
    Ok(format!("{}\n{}", super::source()?, include_str!("../../../shaders/rcore_particles.wgsl")))
}

/// The particle pass's pipeline and layouts, compiled with the core's ([`super::CorePipelines`],
/// so the app's warm-up covers it). Cheap to clone.
#[derive(Clone)]
pub(super) struct ParticlePipelines {
    pipeline: wgpu::RenderPipeline,
    cam_layout: wgpu::BindGroupLayout,
    layout: wgpu::BindGroupLayout,
}

impl ParticlePipelines {
    pub(super) fn build(gpu: &Gpu, world_layout: &wgpu::BindGroupLayout, constants: &[(&str, f64)]) -> anyhow::Result<Self> {
        use wgpu::ShaderStages as St;
        let vf = St::VERTEX_FRAGMENT;
        let source = source()?;
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("core particles"),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        let cam_layout = layout(gpu, "core particle camera", &[entry(0, uniform(false), vf)]);
        let layout = layout(gpu, "core particles", &[
            entry(11, sampled(wgpu::TextureSampleType::Uint, wgpu::TextureViewDimension::D2), St::FRAGMENT),
            entry(40, uniform(false), vf),
            entry(41, wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            }, St::VERTEX),
            entry(42, float2d(), St::FRAGMENT),
        ]);
        let pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("core particles"),
            bind_group_layouts: &[Some(world_layout), Some(&cam_layout), Some(&layout)],
            immediate_size: 0,
        });
        let blend = Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba16Float,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        });
        let pipeline = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("core particles"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("rpVert"),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("rpFrag"),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                targets: &[blend.clone(), blend],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: gpu.disk_pipeline_cache(),
        });
        Ok(Self { pipeline, cam_layout, layout })
    }
}

/// What the particle pass did last frame: the counts, and the CPU's preparation and upload, ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ParticleStats {
    pub counts: Counts,
    /// RS-DRAW: the rimling's swarms, drawn in the same pass on their own budget.
    pub pods: super::pod_dots::PodCounts,
    pub prep_ms: f64,
    pub upload_ms: f64,
    pub upload_bytes: u64,
}

/// The core's particle pass: its buffers and groups, and the instances' scratch.
pub(super) struct CoreParticles {
    pipes: ParticlePipelines,
    cam_buffer: wgpu::Buffer,
    cam_group: wgpu::BindGroup,
    inst: Option<(wgpu::Buffer, u64)>,
    group: Option<(u64, u64, wgpu::BindGroup)>,
    scratch: Vec<Instance>,
    bytes: Vec<u8>,
    pub(super) stats: ParticleStats,
    /// WRAP-RENDER: the world wraps in z too ([`evaluate_in`]).
    wrap_z: bool,
}

/// The images the pass reads and draws into, and their allocation ([`super::Targets::generation`]).
pub(super) struct ParticleTargets<'a> {
    pub jitter: [f32; 2],
    pub lit: &'a wgpu::TextureView,
    pub bloom_src: &'a wgpu::TextureView,
    pub surface: &'a wgpu::TextureView,
    pub water: &'a wgpu::TextureView,
    pub generation: u64,
}

impl CoreParticles {
    /// FREE-CAM-OOM: forget the group over the core's targets (made again on the next draw).
    pub(super) fn release_targets(&mut self) {
        self.group = None;
    }

    pub(super) fn new(gpu: &Gpu, pipes: &ParticlePipelines, core_cam: &wgpu::Buffer, wrap_z: bool) -> Self {
        let cam_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core particle camera"),
            size: CAM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cam_group = group(gpu, "core particle camera", &pipes.cam_layout, &[(0, core_cam.as_entire_binding())]);
        Self { pipes: pipes.clone(), cam_buffer, cam_group, inst: None, group: None, scratch: Vec::new(), bytes: Vec::new(), stats: ParticleStats::default(), wrap_z }
    }

    /// Work out the book's particles through `view` and draw them over the sky pass's picture.
    /// Records nothing when none are submitted: the picture is then the sky pass's, exactly.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        world: &wgpu::BindGroup,
        book: &ParticleBook,
        pods: &super::pod_dots::PodBook,
        view: &CoreView,
        size: (u32, u32),
        dims: [f32; 3],
        out: ParticleTargets<'_>,
    ) {
        let t0 = std::time::Instant::now();
        let mut scratch = std::mem::take(&mut self.scratch);
        let counts = evaluate_in(book, view, dims, self.wrap_z, &mut scratch);
        // RS-DRAW: the swarms' dots after the particles (their own budget), all back to front.
        let had = scratch.len();
        let pod_counts = super::pod_dots::evaluate_pods(pods, view, dims, self.wrap_z, &mut scratch);
        if scratch.len() > had {
            back_to_front(&mut scratch);
        }
        let prep_ms = t0.elapsed().as_secs_f64() * 1e3;
        self.stats = ParticleStats { counts, pods: pod_counts, prep_ms, ..ParticleStats::default() };
        if scratch.is_empty() {
            self.scratch = scratch;
            return;
        }
        let t1 = std::time::Instant::now();
        let n = scratch.len() as u64;
        if self.inst.as_ref().is_none_or(|(_, cap)| *cap < n) {
            let cap = n.next_power_of_two().max(256);
            let buffer = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("core particle instances"),
                size: cap * INST_BYTES,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.inst = Some((buffer, cap));
            self.group = None;
        }
        let (inst, cap) = self.inst.as_ref().unwrap();
        self.bytes.clear();
        for i in &scratch {
            let p = &i.p;
            for x in [p.pos[0], p.pos[1], p.pos[2], p.radius, p.rgb[0], p.rgb[1], p.rgb[2], p.alpha, p.bloom[0], p.bloom[1], p.bloom[2], i.reach_vox] {
                self.bytes.extend_from_slice(&x.to_le_bytes());
            }
            for u in [i.shape.code(), 0u32, 0, 0] {
                self.bytes.extend_from_slice(&u.to_le_bytes());
            }
        }
        gpu.queue.write_buffer(inst, 0, &self.bytes);
        let look = book.look();
        let mut cam = cam_block(view, size, &look, dims[1] as u32);
        cam[31] = out.jitter[0];
        cam[35] = out.jitter[1];
        gpu.queue.write_buffer(&self.cam_buffer, 0, bytemuck::cast_slice(&cam));
        self.stats.upload_ms = t1.elapsed().as_secs_f64() * 1e3;
        self.stats.upload_bytes = self.bytes.len() as u64 + CAM_BYTES;
        if self.group.as_ref().is_none_or(|(g, c, _)| *g != out.generation || c != cap) {
            let g = group(gpu, "core particles", &self.pipes.layout, &[
                (11, wgpu::BindingResource::TextureView(out.surface)),
                (40, self.cam_buffer.as_entire_binding()),
                (41, inst.as_entire_binding()),
                (42, wgpu::BindingResource::TextureView(out.water)),
            ]);
            self.group = Some((out.generation, *cap, g));
        }
        let attach = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("core particles"),
                color_attachments: &[attach(out.lit), attach(out.bloom_src)],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipes.pipeline);
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, &self.cam_group, &[]);
            pass.set_bind_group(2, &self.group.as_ref().unwrap().2, &[]);
            pass.draw(0..6, 0..n as u32);
        }
        self.scratch = scratch;
    }
}

/// `PartCam` for `view` at `size`.
fn cam_block(view: &CoreView, size: (u32, u32), look: &ParticleLook, height: u32) -> [f32; 36] {
    let r = &view.rays;
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let unit = |v: [f32; 3]| {
        let l = len(v).max(1e-12);
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let perspective = len(r.dir_x) > 0.0;
    let (right, down) = if perspective { (unit(r.dir_x), unit(r.dir_y)) } else { (unit(r.origin_x), unit(r.origin_y)) };
    let mut b = [0f32; 36];
    for c in 0..4 {
        for row in 0..4 {
            b[c * 4 + row] = view.view_proj[c][row];
        }
    }
    let top = view.visible_top(height);
    let cut = view.slice.is_some() && top < height as i32;
    b[16..20].copy_from_slice(&[size.0 as f32, size.1 as f32, if perspective { 1.0 } else { 0.0 }, 0.0]);
    b[20..24].copy_from_slice(&[look.soft_vox, look.max_px.max(1.0), look.near_vox, look.cut_band_vox]);
    b[24..28].copy_from_slice(&[if cut { 1.0 } else { 0.0 }, top as f32, len(r.dir_x), len(r.origin_x)]);
    b[28..32].copy_from_slice(&[right[0], right[1], right[2], 0.0]);
    b[32..36].copy_from_slice(&[-down[0], -down[1], -down[2], 0.0]);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(id: u64, schedule: Schedule, count: u16) -> Emitter {
        Emitter {
            id: EmitterId(id),
            kind: Kind::Probe,
            class: Class::Event,
            seed: 11,
            schedule,
            start_s: 0.0,
            stop_s: None,
            weight: 1.0,
            anchor: [5.0, 5.0, 5.0],
            to: [1.0, 1.0, 1.0],
            path: None,
            count,
            size_vox: 1.0,
            bound_vox: 3.0,
            tone: 0,
        }
    }

    fn book(fade_s: f32, max: u32) -> ParticleBook {
        let mut b = ParticleBook::default();
        let mut look = ParticleLook { fade_s, max, ..ParticleLook::default() };
        look.kinds[kind_index(Kind::Probe)] = true;
        b.set_look(look);
        b
    }

    fn send(b: &mut ParticleBook, generation: u64, sim_s: f64, emitters: &[Emitter]) {
        b.take(&Packet { generation, sim_s, emitters, paths: &[] });
    }

    #[test]
    fn an_omitted_emitter_stops_births_and_is_dropped_when_its_last_life_ends() {
        let e = probe(1, Schedule::Repeat { period_s: 1.0, life_s: 0.5 }, 8);
        let mut b = book(0.0, 64);
        send(&mut b, 1, 0.0, &[e]);
        send(&mut b, 1, 3.0, &[]);
        assert_eq!(b.len(), 1, "kept while its particles live");
        let entry = &b.entries[0];
        assert_eq!(entry.births_end(), 3.0);
        for k in 0..8 {
            if let Some((born, _, _)) = birth(&entry.e, k, 3.4, entry.births_end()) {
                assert!(born < 3.0, "slot {k} born at {born}, after its births stopped");
            }
            assert!(birth(&entry.e, k, 3.51, entry.births_end()).is_none(), "slot {k} outlived its life");
        }
        send(&mut b, 1, 3.51, &[]);
        assert!(b.is_empty());
    }

    #[test]
    fn the_budget_starts_at_zero_eases_on_sim_time_and_a_pause_holds_it() {
        let e = probe(1, Schedule::Repeat { period_s: 1.0, life_s: 1.0 }, 4);
        let mut b = book(2.0, 64);
        send(&mut b, 1, 10.0, &[e]);
        assert_eq!(b.budgets(), vec![(EmitterId(1), 0.0)]);
        send(&mut b, 1, 11.0, &[e]);
        assert_eq!(b.budgets(), vec![(EmitterId(1), 0.5)]);
        let rev = b.revision();
        send(&mut b, 1, 11.0, &[e]);
        assert_eq!(b.budgets(), vec![(EmitterId(1), 0.5)], "paused");
        assert_eq!(b.revision(), rev, "an identical packet is idempotent");
        send(&mut b, 1, 13.0, &[e]);
        assert_eq!(b.budgets(), vec![(EmitterId(1), 1.0)]);
        assert!(b.revision() > rev);
    }

    #[test]
    fn over_the_soft_cap_the_lowest_class_fades_out_and_is_unadmitted_at_zero() {
        let mut ambient = probe(1, Schedule::Repeat { period_s: 1.0, life_s: 1.0 }, 6);
        ambient.class = Class::Ambient;
        let event = probe(2, Schedule::Repeat { period_s: 1.0, life_s: 1.0 }, 4);
        // max 10: soft cap 8 slots.
        let mut b = book(1.0, 10);
        send(&mut b, 1, 0.0, &[ambient]);
        send(&mut b, 1, 1.0, &[ambient]);
        assert_eq!(b.budgets(), vec![(EmitterId(1), 1.0)]);
        // The event outranks it; 6 + 4 > 8, and 6 + 4 <= 10 admits the event at once.
        send(&mut b, 1, 1.5, &[ambient, event]);
        assert_eq!(b.budgets(), vec![(EmitterId(1), 0.5), (EmitterId(2), 0.0)]);
        send(&mut b, 1, 2.0, &[ambient, event]);
        assert_eq!(b.budgets(), vec![(EmitterId(2), 0.5)], "unadmitted at 0");
        assert_eq!(b.entries.iter().find(|e| e.e.id == EmitterId(1)).unwrap().e.count, 6, "count unchanged");
    }

    #[test]
    fn a_slots_phase_does_not_depend_on_count() {
        let a = probe(1, Schedule::Repeat { period_s: 2.0, life_s: 1.5 }, 10);
        let b = Emitter { count: 11, ..a };
        for k in 0..10 {
            for t in [0.3, 1.7, 5.25, 9.9] {
                assert_eq!(birth(&a, k, t, f64::INFINITY), birth(&b, k, t, f64::INFINITY), "slot {k} at {t}");
                assert_eq!(particle(&a, k, t, f64::INFINITY, 1.0, None), particle(&b, k, t, f64::INFINITY, 1.0, None));
            }
        }
    }

    #[test]
    fn a_new_generation_clears_everything_and_nothing_live_keeps_the_revision() {
        let e = probe(1, Schedule::Once { life_s: 100.0 }, 4);
        let mut b = book(0.0, 64);
        send(&mut b, 1, 0.0, &[e]);
        send(&mut b, 2, 0.0, &[]);
        assert!(b.is_empty(), "no history after a load");
        let rev = b.revision();
        for t in [1.0, 2.0, 3.0] {
            send(&mut b, 2, t, &[]);
        }
        assert_eq!(b.revision(), rev, "idle when none are live");
    }

    #[test]
    fn evaluation_sorts_back_to_front_and_caps_by_priority() {
        use super::super::camera::CoreCamera;
        let view = CoreCamera::perspective([20.0, 5.0, 12.0], 0.0, 20.0, 40.0, 40.0).view((96, 64));
        let near = Emitter { anchor: [20.0, 5.0, 6.0], to: [0.0; 3], ..probe(1, Schedule::Once { life_s: 10.0 }, 3) };
        let far = Emitter { id: EmitterId(2), anchor: [20.0, 5.0, 20.0], class: Class::Ambient, ..near };
        let mut b = book(0.0, 4);
        send(&mut b, 1, 5.0, &[near, far]);
        send(&mut b, 1, 5.0, &[near, far]);
        // soft cap 3: only the event is kept.
        let mut out = Vec::new();
        let c = evaluate(&b, &view, [40.0, 24.0, 24.0], &mut out);
        assert!(out.iter().all(|i| i.id == EmitterId(1)) && !out.is_empty(), "{c:?}");
        assert!(out.windows(2).all(|w| w[0].depth >= w[1].depth), "back to front");
        assert!(c.submitted <= 4);
    }
}
