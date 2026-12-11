//! RS-DRAW: **the rimling's swarms as dots** in the free camera. A swarm (a pod: one headcount
//! that moves as one, `cubarium_voxel_fauna::pods`) is drawn as a small, stable set of dots round
//! where the presenter puts it this frame ([`Pod::at`], interpolated between the sim's motion
//! steps): no dot is simulated, and none is a body.
//!
//! - **Which dots.** Slot `k` of pod `id` sits at a fixed offset from the pod's centre, a pure
//!   function of `(id, k)` ([`dot_offset`]): in a ball of [`PodLook::flying_spread_vox`] in the
//!   air; settled on a plant whose crown the presenter knows ([`Pod::crown`]), on the crown's
//!   outer leaves (the outer tenth of an ellipsoid of the crown's radius and half height round its
//!   middle); settled elsewhere (a vine face, a ground-cover patch), in a flattened ball of
//!   [`PodLook::settled_spread_vox`] round its landing point. A dot behind foliage is hidden by
//!   it, as the particles are, except that a dot on a crown is drawn on the leaves in front of
//!   it within the crown's radius ([`Instance::reach_vox`]): the plant drawn is the plant
//!   model, wider than the sim's leaf discs the dots are placed on. A pod draws slots `0..n`, so its dots never reshuffle as its count or the
//!   camera changes, and losing a head that takes `n` down by one removes exactly one dot (the
//!   last slot).
//! - **How many** ([`dots_for`]): one a head up to [`PodLook::dots_max`], all of them out to
//!   [`PodLook::full_vox`] from the eye, then fewer in proportion to `full_vox / distance`
//!   (at least one): never more with distance.
//! - **The budget**: its own, [`PodLook::budget`] dots a frame after lap copies, nearest pods
//!   first, so the swarms never take the particles' slots (`particles::ParticleLook::max`) and
//!   the particles never take theirs.
//! - **Drawn** by the particle pass (`shaders/rcore_particles.wgsl`) in the same instanced draw,
//!   sorted back to front with the particles: an opaque disc each of [`PodLook::rgb`] (interim:
//!   the rimling's look is not chosen), its radius [`PodLook::dot_vox`]. The pass draws a dot
//!   under a pixel at least a pixel across with its coverage conserved, so a far dot fades.
#![forbid(unsafe_code)]

use super::camera::{CoreView, transform};
use super::particles::{Instance, Particle, cell_hash, laps_in_view, planes, sphere_in};
use crate::particles::{EmitterId, Pod};

/// RIMLING-SHAPE: how a rimling swarm's pod dot is drawn by `rcore_particles.wgsl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DotShape {
    /// Today's soft cone disc, coverage-conserving below a pixel.
    #[default]
    Disc,
    /// Camera-facing hard-edged opaque square; at least one full pixel.
    Square,
    /// Axis-aligned world cube (`edge = 2 * dot_vox`) with fixed per-face shading; at least one full pixel.
    Cube,
}

impl DotShape {
    /// Shader shape code (`rcore_particles.wgsl` `PInst::shape.x`): 0 disc, 1 square, 2 cube.
    pub const fn code(self) -> u32 {
        match self {
            DotShape::Disc => 0,
            DotShape::Square => 1,
            DotShape::Cube => 2,
        }
    }

    /// World bounding-sphere radius for a dot of half-extent `radius_vox`.
    pub fn bound_vox(self, radius_vox: f32) -> f32 {
        let r = radius_vox.max(0.0);
        match self {
            DotShape::Disc => r,
            DotShape::Square => std::f32::consts::SQRT_2 * r,
            DotShape::Cube => 3.0_f32.sqrt() * r,
        }
    }
}

impl std::str::FromStr for DotShape {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "disc" => Ok(DotShape::Disc),
            "square" => Ok(DotShape::Square),
            "cube" => Ok(DotShape::Cube),
            _ => anyhow::bail!("unknown dot shape {s:?}: expected disc, square or cube"),
        }
    }
}

/// The swarms' drawing knobs (the app's `[particles.rimling]`). Presentation only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PodLook {
    /// The swarms are drawn at all.
    pub on: bool,
    /// Dots a pod at most (one a head up to it).
    pub dots_max: u32,
    /// Dots a frame at most, all pods and lap copies together (nearest pods first).
    pub budget: u32,
    /// Voxels from the eye within which a pod draws all its dots; beyond, `full_vox / d` of
    /// them (at least one).
    pub full_vox: f32,
    /// A dot's radius, voxels.
    pub dot_vox: f32,
    /// A flying pod's dots lie in a ball of this radius round its centre, voxels.
    pub flying_spread_vox: f32,
    /// A settled pod's dots lie within this radius of its landing point across, and half of it
    /// up and down, voxels.
    pub settled_spread_vox: f32,
    /// A dot's colour, linear radiance (opaque, unlit, no glow).
    pub rgb: [f32; 3],
    /// A dot's shape (`disc`, `square`, or `cube`).
    pub shape: DotShape,
}

impl Default for PodLook {
    /// Off, so a renderer no presenter has configured draws no swarms.
    fn default() -> Self {
        PodLook {
            on: false,
            dots_max: 24,
            budget: 4096,
            full_vox: 64.0,
            dot_vox: 0.06,
            flying_spread_vox: 2.0,
            settled_spread_vox: 3.0,
            rgb: [0.3; 3],
            shape: DotShape::Disc,
        }
    }
}

/// Screen-space `(centre_px, half_px)` of the billboard quad `rpVert` (`rcore_particles.wgsl`)
/// emits for `inst` through `view` at picture `size` and `max_px` (`ParticleLook::max_px`), or
/// `None` when behind the camera.
pub fn quad_screen_half(inst: &Instance, view: &CoreView, size: (u32, u32), max_px: f32) -> Option<([f32; 2], f32)> {
    let bent = view.bend.bent(inst.p.pos);
    let clip = transform(&view.view_proj, bent, 1.0);
    if clip[3] <= 1e-4 || (inst.shape != DotShape::Disc && inst.p.radius <= 0.0) {
        return None;
    }
    let ndc = [clip[0] / clip[3], clip[1] / clip[3]];
    let (w, h) = (size.0 as f32, size.1 as f32);
    let centre_px = [(ndc[0] * 0.5 + 0.5) * w, (0.5 - ndc[1] * 0.5) * h];
    let r = &view.rays;
    let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let dir_x = len(r.dir_x);
    let perspective = dir_x > 0.0;
    let z = (bent[0] - r.origin[0]) * view.forward[0]
        + (bent[1] - r.origin[1]) * view.forward[1]
        + (bent[2] - r.origin[2]) * view.forward[2];
    let vpp = if perspective { z.max(1e-3) * dir_x } else { len(r.origin_x) };
    let rpx = inst.p.radius / vpp;
    let cap_px = max_px.max(1.0);
    let half = match inst.shape {
        DotShape::Disc => rpx.clamp(1.0, cap_px) + 0.5,
        DotShape::Square => rpx.clamp(0.5, cap_px),
        DotShape::Cube => {
            if rpx <= 0.5 {
                0.5
            } else {
                let h_px = rpx.min(cap_px);
                let h_vox = h_px * vpp;
                let r_px = 1.732_050_8 * h_px;
                let proj = if !perspective {
                    let vp = &view.view_proj;
                    let ax = (vp[0][0].abs() + vp[1][0].abs() + vp[2][0].abs()) * h_vox * 0.5 * w;
                    let ay = (vp[0][1].abs() + vp[1][1].abs() + vp[2][1].abs()) * h_vox * 0.5 * h;
                    r_px.max(ax.max(ay))
                } else {
                    let r_vox = 1.732_050_8 * h_vox;
                    let tx = ndc[0] * (0.5 * w * dir_x);
                    let ty = ndc[1] * (0.5 * h * dir_x);
                    let off_axis = (1.0 + (tx * tx).max(ty * ty)).sqrt();
                    let persp = z / (z - r_vox).max(1e-3);
                    (r_px * off_axis * persp).min(w.max(h))
                };
                proj + 0.5
            }
        }
    };
    Some((centre_px, half))
}

/// Dots pod of `count` heads draws at `dist_vox` from the eye under `look` (module note): one a
/// head up to `dots_max` within `full_vox`, then in proportion to `full_vox / dist_vox`, at
/// least one while it has a head.
pub fn dots_for(count: u32, dist_vox: f32, look: &PodLook) -> u32 {
    let base = count.min(look.dots_max);
    if base == 0 {
        return 0;
    }
    let share = if dist_vox > look.full_vox && dist_vox > 0.0 { (look.full_vox.max(0.0) / dist_vox).clamp(0.0, 1.0) } else { 1.0 };
    ((base as f32 * share).ceil() as u32).clamp(1, base)
}

fn unit(h: u32) -> f32 {
    (h & 0xFF_FFFF) as f32 / 16_777_216.0
}

/// Slot `k` of pod `id`'s offset from its centre, voxels: uniform in the unit ball, scaled by
/// the flying spread; settled on a known crown (`crown`: radius, half height), in the outer
/// tenth of that ellipsoid; settled otherwise, by the settled spread across and half of it
/// vertically.
pub fn dot_offset(id: u64, k: u32, flying: bool, crown: Option<[f32; 2]>, look: &PodLook) -> [f32; 3] {
    let (lo, hi) = (id as u32 as i32, (id >> 32) as u32 as i32);
    let h = |salt: i32| unit(cell_hash(lo, hi, k as i32, salt));
    // A direction from two uniforms, a radius by the cube root: uniform in the ball.
    let y = 2.0 * h(901) - 1.0;
    let phi = std::f32::consts::TAU * h(902);
    let ring = (1.0 - y * y).max(0.0).sqrt();
    let r = h(903).cbrt();
    let d = [ring * phi.cos() * r, y * r, ring * phi.sin() * r];
    if flying {
        d.map(|v| v * look.flying_spread_vox)
    } else if let Some([across, half]) = crown {
        // On the crown's surface, the outer tenth inward: its outer leaves.
        let s = 0.9 + 0.1 * h(904);
        [ring * phi.cos() * s * across, y * s * half, ring * phi.sin() * s * across]
    } else {
        let s = look.settled_spread_vox;
        [d[0] * s, d[1] * 0.5 * s, d[2] * s]
    }
}

/// The swarms the renderer holds: the last list a presenter handed it and the knobs.
#[derive(Clone, Debug, Default)]
pub struct PodBook {
    look: PodLook,
    pods: Vec<Pod>,
    revision: u64,
}

impl PodBook {
    pub fn look(&self) -> PodLook {
        self.look
    }

    pub fn set_look(&mut self, look: PodLook) {
        if self.look != look {
            self.look = look;
            self.revision += 1;
        }
    }

    /// This frame's pods (any order; held sorted by id). A list unchanged changes nothing.
    pub fn take(&mut self, pods: &[Pod]) {
        let mut sorted = pods.to_vec();
        sorted.sort_by_key(|p| p.id);
        if sorted != self.pods {
            self.pods = sorted;
            self.revision += 1;
        }
    }

    pub fn pods(&self) -> &[Pod] {
        &self.pods
    }

    /// Bumps when a drawn dot can have moved.
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

/// What [`evaluate_pods`] did: pods in view, the dots their counts and distance asked for
/// (before laps), the instances submitted (lap copies in view) and those the budget dropped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PodCounts {
    pub pods: u32,
    pub asked: u32,
    pub submitted: u32,
    pub capped: u32,
}

/// The id a pod's dots carry among the particles' instances (the high bit set: never an
/// emitter's, which count up from 0).
pub fn instance_id(pod: u64) -> EmitterId {
    EmitterId(pod | (1 << 63))
}

/// Every pod's dots through `view` in a world `dims` voxels (wrapping in z with `wrap_z`), at
/// most `look.budget` instances, nearest pods first; appended to `out` unsorted.
pub fn evaluate_pods(book: &PodBook, view: &CoreView, dims: [f32; 3], wrap_z: bool, out: &mut Vec<Instance>) -> PodCounts {
    let mut counts = PodCounts::default();
    let look = book.look;
    if !look.on || look.budget == 0 {
        return counts;
    }
    let pl = planes(&view.view_proj);
    let (o, f) = (view.rays.origin, view.forward);
    let depth = |p: [f32; 3]| (p[0] - o[0]) * f[0] + (p[1] - o[1]) * f[1] + (p[2] - o[2]) * f[2];
    let eye = view.eye;
    let dist = |p: [f32; 3]| ((p[0] - eye[0]).powi(2) + (p[1] - eye[1]).powi(2) + (p[2] - eye[2]).powi(2)).sqrt();
    let (w, d) = (dims[0], dims[2]);
    // Each pod in view: its laps in view, its nearest copy's distance and its dots.
    let mut seen: Vec<(f32, &Pod, Vec<(i32, i32)>, u32, f32)> = Vec::new();
    for p in &book.pods {
        if p.count == 0 {
            continue;
        }
        // A dot on a crown is drawn on the leaves in front of it within the crown's radius
        // (the drawn crown is the plant model's, wider than the sim's leaf discs it sits on).
        let reach = match (p.flying, p.crown) {
            (false, Some([across, _])) => across,
            _ => 0.0,
        };
        let spread = match (p.flying, p.crown) {
            (true, _) => look.flying_spread_vox,
            (false, Some([across, half])) => across.max(half),
            (false, None) => look.settled_spread_vox,
        };
        let dot_bound = look.shape.bound_vox(look.dot_vox);
        let r = spread.max(0.0) + dot_bound;
        let laps = laps_in_view(view, &pl, dims, wrap_z, p.at, r);
        let Some(near) = laps.iter().map(|&(lx, lz)| dist([p.at[0] + lx as f32 * w, p.at[1], p.at[2] + lz as f32 * d])).min_by(f32::total_cmp) else { continue };
        let n = dots_for(p.count, near, &look);
        counts.pods += 1;
        counts.asked += n;
        seen.push((near, p, laps, n, reach));
    }
    seen.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
    let dot_bound = look.shape.bound_vox(look.dot_vox);
    let mut left = look.budget;
    for (_, p, laps, n, reach) in seen {
        for k in 0..n {
            let off = dot_offset(p.id, k, p.flying, p.crown, &look);
            for &(lx, lz) in &laps {
                let c = [p.at[0] + off[0] + lx as f32 * w, p.at[1] + off[1], p.at[2] + off[2] + lz as f32 * d];
                if !sphere_in(&pl, c, dot_bound) {
                    continue;
                }
                if left == 0 {
                    counts.capped += 1;
                    continue;
                }
                left -= 1;
                counts.submitted += 1;
                out.push(Instance {
                    id: instance_id(p.id),
                    slot: k,
                    lap: lx,
                    lap_z: lz,
                    depth: depth(c),
                    p: Particle { pos: c, radius: look.dot_vox, rgb: look.rgb, alpha: 1.0, bloom: [0.0; 3] },
                    reach_vox: reach,
                    shape: look.shape,
                });
            }
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> PodLook {
        PodLook { on: true, dots_max: 20, budget: 1000, full_vox: 50.0, ..PodLook::default() }
    }

    #[test]
    fn a_near_pod_draws_a_dot_a_head_up_to_its_cap() {
        let l = look();
        for count in [1, 7, 19, 20] {
            assert_eq!(dots_for(count, 10.0, &l), count);
        }
        assert_eq!(dots_for(500, 10.0, &l), 20);
        assert_eq!(dots_for(0, 10.0, &l), 0);
    }

    #[test]
    fn dots_thin_with_distance_and_never_rise() {
        let l = look();
        // Twice the full distance: half of them (20 -> 10); four times: a quarter.
        assert_eq!(dots_for(20, 100.0, &l), 10);
        assert_eq!(dots_for(20, 200.0, &l), 5);
        for count in [1, 3, 12, 20, 300] {
            let mut last = u32::MAX;
            for i in 0..400 {
                let n = dots_for(count, i as f32 * 2.5, &l);
                assert!(n <= last && n >= 1, "{count} heads at {}: {n} after {last}", i as f32 * 2.5);
                last = n;
            }
        }
    }

    #[test]
    fn a_slots_place_depends_on_the_pod_and_the_slot_alone() {
        let l = look();
        let a = dot_offset(41, 3, true, None, &l);
        assert_eq!(a, dot_offset(41, 3, true, None, &l));
        assert_ne!(a, dot_offset(42, 3, true, None, &l));
        assert_ne!(a, dot_offset(41, 4, true, None, &l));
        for k in 0..200 {
            let f = dot_offset(7, k, true, None, &l);
            assert!(f.iter().map(|v| v * v).sum::<f32>().sqrt() <= l.flying_spread_vox + 1e-4);
            let s = dot_offset(7, k, false, None, &l);
            assert!(s[1].abs() <= 0.5 * l.settled_spread_vox + 1e-4);
            // On a crown 4 across and 1.5 half high: between 0.9 and 1 of its ellipsoid.
            let c = dot_offset(7, k, false, Some([4.0, 1.5]), &l);
            let e = ((c[0] / 4.0).powi(2) + (c[1] / 1.5).powi(2) + (c[2] / 4.0).powi(2)).sqrt();
            assert!((0.9 - 1e-4..=1.0 + 1e-4).contains(&e), "{c:?}: {e}");
        }
    }
}
