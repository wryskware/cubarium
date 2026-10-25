//! COLONY-FX (RENDER-FX-PLAN slice P3, `design/render-particles-2026-10-21.md` §4–§5 Q1–Q3): the
//! colony kinds' motion laws, worked out on the CPU like every kind since §3's revision (Astra's
//! finding 17), so they need no WGSL of their own: the core's soft-quad pass draws them.
//!
//! - [`Kind::Trail`]: specks running along the emitter's path, half of the slots out from the
//!   anchor, half back to it, a slot crossing the whole path in one period. `to` is the path's
//!   ground stretch, `[from, to, alpha]` in voxels of arc length and the specks' alpha on it
//!   (1 shown, 0 bark and vine only), eased over [`GROUND_EASE_VOX`] at both ends.
//! - [`Kind::Puff`]: one burst from the anchor (a biter's mouth), slowing under drag, rising and
//!   growing as it fades; `to` is unused.
//! - [`Kind::Swarm`]: one cloud drifting from the anchor to `anchor + to` on an arc, gathering at
//!   the start, spreading on the way, settling at the end.
//!
//! Every particle fades in and out by its own age, so nothing pops; the emitter's weight and the
//! renderer's budget multiply it. **The look tables are candidates for Wrysk, not a look**: each
//! kind's `tone` picks a row, and every colony kind stays off until he picks one.
#![forbid(unsafe_code)]

use super::{Particle, cell_hash, smoothstep, unit};
use crate::particles::{Emitter, Kind};

/// Voxels of arc length over which a trail's speck eases to or from its ground alpha.
pub const GROUND_EASE_VOX: f32 = 1.0;

/// A path the book holds: its points (relative to the anchor) and their running arc length.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pts: Vec<[f32; 3]>,
    cum: Vec<f32>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn norm(a: [f32; 3]) -> f32 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit_or(a: [f32; 3], or: [f32; 3]) -> [f32; 3] {
    let n = norm(a);
    if n > 1e-6 { scale(a, 1.0 / n) } else { or }
}

impl Path {
    pub fn new(pts: &[[f32; 3]]) -> Self {
        let mut cum = Vec::with_capacity(pts.len());
        let mut s = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if i > 0 {
                s += norm(sub(*p, pts[i - 1]));
            }
            cum.push(s);
        }
        Self { pts: pts.to_vec(), cum }
    }

    /// Its arc length, voxels.
    pub fn len(&self) -> f32 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    pub fn is_empty(&self) -> bool {
        self.pts.is_empty()
    }

    /// The point at arc length `s` (clamped to the path) and the unit tangent there; `None` for
    /// an empty path.
    pub fn at(&self, s: f32) -> Option<([f32; 3], [f32; 3])> {
        let n = self.pts.len();
        if n == 0 {
            return None;
        }
        if n == 1 {
            return Some((self.pts[0], [0.0, 1.0, 0.0]));
        }
        let s = s.clamp(0.0, self.len());
        // The segment holding s: the last point whose running length is at most s.
        let i = self.cum.partition_point(|&c| c <= s).clamp(1, n - 1) - 1;
        let (a, b) = (self.pts[i], self.pts[i + 1]);
        let seg = self.cum[i + 1] - self.cum[i];
        let t = if seg > 0.0 { (s - self.cum[i]) / seg } else { 0.0 };
        Some((add(a, scale(sub(b, a), t)), unit_or(sub(b, a), [0.0, 1.0, 0.0])))
    }
}

/// A row of a kind's look table: its colour and how it is drawn. `cover` is the opaque share
/// drawn over the scene (0: a light that adds its radiance), `glow` the share sent to the bloom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    /// Linear radiance at full strength.
    pub rgb: [f32; 3],
    pub cover: f32,
    pub glow: f32,
}

/// A trail candidate's look: its tone and how far a speck strays from the path, voxels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrailLook {
    pub name: &'static str,
    pub tone: Tone,
    pub jitter_vox: f32,
}

/// A puff candidate's look: its tone, the burst's speed (voxels a second at birth), the drag's
/// time constant (s), the rise (voxels a second), how much a speck grows over its life (a share
/// of its size) and the shimmer's depth (0 steady, 1 to dark and back) and rate (Hz).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PuffLook {
    pub name: &'static str,
    pub tone: Tone,
    pub burst_vox_s: f32,
    pub drag_s: f32,
    pub rise_vox_s: f32,
    pub grow: f32,
    pub shimmer: f32,
    pub shimmer_hz: f32,
}

/// A swarm candidate's look: its tone, the cloud's radius on the way (voxels; a third of it at
/// the ends), the arc's height over the straight line (voxels) and the churn of a speck in the
/// cloud (Hz).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwarmLook {
    pub name: &'static str,
    pub tone: Tone,
    pub cloud_vox: f32,
    pub arc_vox: f32,
    pub churn_hz: f32,
}

// Candidate colours inside the art direction's relationship (deep indigo masses supporting
// electric cyan, violet and magenta, with selective warm accents): cyan #42C5F8 (the vaulttree
// lobe rim), violet #9B5CFF, magenta #FF4FD8 and a warm amber #FFB347, as linear radiance.
const CYAN: [f32; 3] = [0.054, 0.56, 0.94];
const VIOLET: [f32; 3] = [0.33, 0.107, 1.0];
const MAGENTA: [f32; 3] = [1.0, 0.078, 0.69];
const AMBER: [f32; 3] = [1.0, 0.45, 0.064];

/// Worker trails' candidates (§5 Q1): a row per `tone`.
pub const TRAIL_LOOKS: [TrailLook; 3] = [
    TrailLook { name: "cyan glints", tone: Tone { rgb: CYAN, cover: 0.0, glow: 0.35 }, jitter_vox: 0.12 },
    TrailLook { name: "violet beads", tone: Tone { rgb: VIOLET, cover: 0.85, glow: 0.15 }, jitter_vox: 0.08 },
    TrailLook { name: "amber sparks", tone: Tone { rgb: AMBER, cover: 0.0, glow: 0.6 }, jitter_vox: 0.2 },
];

/// Deterred-bite puffs' candidates (§5 Q2).
pub const PUFF_LOOKS: [PuffLook; 3] = [
    PuffLook { name: "cyan shimmer", tone: Tone { rgb: CYAN, cover: 0.0, glow: 0.5 }, burst_vox_s: 2.0, drag_s: 0.35, rise_vox_s: 0.3, grow: 0.5, shimmer: 0.6, shimmer_hz: 7.0 },
    PuffLook { name: "magenta cloud", tone: Tone { rgb: MAGENTA, cover: 0.5, glow: 0.3 }, burst_vox_s: 1.0, drag_s: 0.8, rise_vox_s: 0.5, grow: 1.5, shimmer: 0.15, shimmer_hz: 3.0 },
    PuffLook { name: "amber flash", tone: Tone { rgb: AMBER, cover: 0.0, glow: 0.8 }, burst_vox_s: 4.0, drag_s: 0.2, rise_vox_s: 0.0, grow: 0.2, shimmer: 0.0, shimmer_hz: 0.0 },
];

/// Bud swarms' candidates (§5 Q3).
pub const SWARM_LOOKS: [SwarmLook; 3] = [
    SwarmLook { name: "cyan cloud", tone: Tone { rgb: CYAN, cover: 0.0, glow: 0.4 }, cloud_vox: 1.5, arc_vox: 6.0, churn_hz: 0.8 },
    SwarmLook { name: "violet drift", tone: Tone { rgb: VIOLET, cover: 0.7, glow: 0.2 }, cloud_vox: 3.0, arc_vox: 12.0, churn_hz: 0.4 },
    SwarmLook { name: "amber knot", tone: Tone { rgb: AMBER, cover: 0.0, glow: 0.7 }, cloud_vox: 0.8, arc_vox: 3.0, churn_hz: 1.5 },
];

fn trail_look(tone: u8) -> &'static TrailLook {
    &TRAIL_LOOKS[usize::from(tone) % TRAIL_LOOKS.len()]
}
fn puff_look(tone: u8) -> &'static PuffLook {
    &PUFF_LOOKS[usize::from(tone) % PUFF_LOOKS.len()]
}
fn swarm_look(tone: u8) -> &'static SwarmLook {
    &SWARM_LOOKS[usize::from(tone) % SWARM_LOOKS.len()]
}

/// How far a puff's specks can reach from its anchor over `life_s`, voxels (its `bound_vox`
/// without the specks' own size).
pub fn puff_reach(tone: u8, life_s: f32) -> f32 {
    let l = puff_look(tone);
    // The fastest speck is 1.5 x the burst; drag caps its run at speed x time constant.
    1.5 * l.burst_vox_s * l.drag_s + l.rise_vox_s * life_s.max(0.0)
}

/// How far a swarm's specks can reach from its anchor, voxels, for a target `to` (relative).
pub fn swarm_reach(tone: u8, to: [f32; 3]) -> f32 {
    let l = swarm_look(tone);
    // The centre stays within |to| + arc; a speck within its spread plus the churn (0.35 x the
    // spread on each axis) of it.
    norm(to) + l.arc_vox + 1.65 * l.cloud_vox
}

/// A trail speck's straying, voxels.
pub fn trail_jitter(tone: u8) -> f32 {
    trail_look(tone).jitter_vox
}

fn shade(tone: &Tone, a: f32, pos: [f32; 3], radius: f32) -> Option<Particle> {
    if !(a > 0.0) {
        return None;
    }
    let share = if tone.cover > 0.0 { tone.cover } else { 1.0 };
    Some(Particle {
        pos,
        radius,
        rgb: tone.rgb.map(|c| c * a * share),
        alpha: a * tone.cover,
        bloom: tone.rgb.map(|c| c * a * tone.glow),
    })
}

/// A unit vector from two uniform numbers.
fn sphere(u: f32, v: f32) -> [f32; 3] {
    let z = 2.0 * u - 1.0;
    let r = (1.0 - z * z).max(0.0).sqrt();
    let phi = std::f32::consts::TAU * v;
    [r * phi.cos(), z, r * phi.sin()]
}

/// The trail speck's alpha on the ground stretch at arc length `s`: 1 off it, `to[2]` on it,
/// eased over [`GROUND_EASE_VOX`] each side of its ends.
pub fn ground_alpha(to: [f32; 3], s: f32) -> f32 {
    let (from, until, alpha) = (to[0], to[1], to[2].clamp(0.0, 1.0));
    if !(until > from) || alpha >= 1.0 {
        return 1.0;
    }
    let e = GROUND_EASE_VOX;
    let inside = smoothstep(from - e, from + e, s) * (1.0 - smoothstep(until - e, until + e, s));
    1.0 - inside * (1.0 - alpha)
}

/// Particle `k` of a colony kind, born at `born` (generation `n`, life `life` s) and seen at
/// `now`, times `gain`; `None` when it shows nothing. `path` is the emitter's (trails need one).
#[allow(clippy::too_many_arguments)]
pub fn particle(e: &Emitter, k: u32, n: i64, born: f64, life: f32, now: f64, path: Option<&Path>, gain: f32) -> Option<Particle> {
    let age_s = (now - born) as f32;
    let age = (age_s / life.max(1e-6)).clamp(0.0, 1.0);
    let h = |salt: i32| unit(cell_hash(e.seed as i32, k as i32, n as i32, salt));
    let w = e.weight.clamp(0.0, 1.0) * gain;
    let size = e.size_vox.max(0.0);
    match e.kind {
        Kind::Trail => {
            let path = path?;
            let len = path.len();
            if !(len > 0.0) {
                return None;
            }
            let look = trail_look(e.tone);
            // Even slots run out from the anchor, odd ones back.
            let s = if k % 2 == 0 { age * len } else { (1.0 - age) * len };
            let (p, t) = path.at(s)?;
            let a = if t[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
            let p1 = unit_or(cross(t, a), [1.0, 0.0, 0.0]);
            let p2 = cross(t, p1);
            let j = look.jitter_vox;
            let off = add(scale(p1, (h(301) * 2.0 - 1.0) * j), scale(p2, (h(302) * 2.0 - 1.0) * j));
            let pos = add(e.anchor, add(p, off));
            let ends = smoothstep(0.0, 0.05, age) * (1.0 - smoothstep(0.95, 1.0, age));
            shade(&look.tone, w * ends * ground_alpha(e.to, s), pos, 0.5 * size)
        }
        Kind::Puff => {
            let look = puff_look(e.tone);
            let mut dir = sphere(h(311), h(312));
            dir[1] = 0.6 * dir[1] + 0.25;
            let dir = unit_or(dir, [0.0, 1.0, 0.0]);
            let speed = look.burst_vox_s * (0.5 + h(313));
            let tau = look.drag_s.max(1e-3);
            let run = speed * tau * (1.0 - (-age_s / tau).exp());
            let pos = add(e.anchor, add(scale(dir, run), [0.0, look.rise_vox_s * age_s, 0.0]));
            let env = smoothstep(0.0, 0.12, age) * (1.0 - smoothstep(0.4, 1.0, age));
            let sh = 1.0 - look.shimmer * 0.5 * (1.0 + (std::f32::consts::TAU * (look.shimmer_hz * age_s + h(314))).sin());
            shade(&look.tone, w * env * sh, pos, 0.5 * size * (1.0 + look.grow * age))
        }
        Kind::Swarm => {
            let look = swarm_look(e.tone);
            // Gather, go, settle: the cloud's centre moves over the middle 80% of the life.
            let m = smoothstep(0.1, 0.9, age);
            let lift = look.arc_vox * 4.0 * m * (1.0 - m);
            let centre = add(e.anchor, add(scale(e.to, m), [0.0, lift, 0.0]));
            let spread = look.cloud_vox * (0.35 + 0.65 * (std::f32::consts::PI * m).sin());
            let r = h(323).cbrt();
            let base = scale(sphere(h(321), h(322)), r * spread);
            let tau = std::f32::consts::TAU;
            let c = 0.35 * spread;
            let churn = [
                c * (tau * (look.churn_hz * age_s + h(324))).sin(),
                c * (tau * (look.churn_hz * 1.3 * age_s + h(325))).sin(),
                c * (tau * (look.churn_hz * 0.8 * age_s + h(326))).sin(),
            ];
            let pos = add(centre, add(base, churn));
            let env = smoothstep(0.0, 0.12, age) * (1.0 - smoothstep(0.85, 1.0, age));
            shade(&look.tone, w * env, pos, 0.5 * size)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::{Class, EmitterId, Schedule};

    fn emitter(kind: Kind, life_s: f32) -> Emitter {
        Emitter {
            id: EmitterId(1),
            kind,
            class: Class::Event,
            seed: 7,
            schedule: Schedule::Once { life_s },
            start_s: 10.0,
            stop_s: None,
            weight: 1.0,
            anchor: [30.0, 8.0, 12.0],
            to: [0.0; 3],
            path: None,
            count: 32,
            size_vox: 0.4,
            bound_vox: 50.0,
            tone: 0,
        }
    }

    fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
        norm(sub(a, b))
    }

    #[test]
    fn a_path_is_walked_by_arc_length_from_end_to_end() {
        // An L: 3 up, then 4 across: 7 long.
        let p = Path::new(&[[0.0, 0.0, 0.0], [0.0, 3.0, 0.0], [4.0, 3.0, 0.0]]);
        assert_eq!(p.len(), 7.0);
        assert_eq!(p.at(0.0).unwrap().0, [0.0, 0.0, 0.0]);
        assert_eq!(p.at(1.5).unwrap(), ([0.0, 1.5, 0.0], [0.0, 1.0, 0.0]));
        assert_eq!(p.at(5.0).unwrap(), ([2.0, 3.0, 0.0], [1.0, 0.0, 0.0]));
        assert_eq!(p.at(99.0).unwrap().0, [4.0, 3.0, 0.0], "clamped at the end");
        assert!(Path::new(&[]).at(0.0).is_none());
    }

    #[test]
    fn trail_specks_run_out_and_back_along_the_path_and_fade_at_its_ends() {
        let path = Path::new(&[[0.0; 3], [0.0, 10.0, 0.0]]);
        let e = Emitter { kind: Kind::Trail, ..emitter(Kind::Trail, 10.0) };
        let jitter = trail_jitter(e.tone);
        // Out (slot 0) at age 0.3 is 3 up; back (slot 1) at age 0.3 is 7 up.
        for (k, want) in [(0, 3.0), (1, 7.0)] {
            let p = particle(&e, k, 0, 10.0, 10.0, 13.0, Some(&path), 1.0).unwrap();
            assert!((p.pos[1] - (e.anchor[1] + want)).abs() < 1e-4, "slot {k}: {:?}", p.pos);
            assert!(dist([p.pos[0], 0.0, p.pos[2]], [e.anchor[0], 0.0, e.anchor[2]]) <= jitter * 1.5);
        }
        // At birth and at the end of its run a speck shows nothing.
        let a0 = particle(&e, 0, 0, 10.0, 10.0, 10.0, Some(&path), 1.0);
        assert!(a0.is_none_or(|p| p.rgb == [0.0; 3]));
        assert!(particle(&e, 0, 0, 10.0, 10.0, 15.0, None, 1.0).is_none(), "a trail needs its path");
    }

    #[test]
    fn a_trail_hidden_on_the_ground_fades_there_and_shows_on_bark() {
        let to = [10.0, 20.0, 0.0];
        assert_eq!(ground_alpha(to, 5.0), 1.0);
        assert_eq!(ground_alpha(to, 15.0), 0.0);
        assert_eq!(ground_alpha(to, 25.0), 1.0);
        let mid = ground_alpha(to, 10.0);
        assert!(mid > 0.0 && mid < 1.0, "eased at the stretch's end: {mid}");
        // Continuous: no step larger than the ease allows over a small move.
        let mut prev = ground_alpha(to, 0.0);
        for i in 1..=300 {
            let a = ground_alpha(to, i as f32 * 0.1);
            assert!((a - prev).abs() < 0.2, "step at {}", i as f32 * 0.1);
            prev = a;
        }
        assert_eq!(ground_alpha([10.0, 20.0, 1.0], 15.0), 1.0, "shown on the ground");
    }

    #[test]
    fn a_puff_stays_within_its_reach_and_fades_in_and_out() {
        let life = 1.5;
        let e = Emitter { kind: Kind::Puff, ..emitter(Kind::Puff, life) };
        let reach = puff_reach(e.tone, life) + 0.5 * e.size_vox * (1.0 + PUFF_LOOKS[0].grow);
        let mut peak: f32 = 0.0;
        for k in 0..32 {
            for i in 0..=30 {
                let now = 10.0 + f64::from(life) * i as f64 / 30.0;
                if let Some(p) = particle(&e, k, 0, 10.0, life, now, None, 1.0) {
                    assert!(dist(p.pos, e.anchor) + p.radius <= reach + 1e-4, "slot {k} at {now}");
                    peak = peak.max(norm(p.bloom));
                    if i == 0 || i == 30 {
                        assert!(norm(p.rgb) < 1e-6, "slot {k} pops at {now}");
                    }
                }
            }
        }
        assert!(peak > 0.0, "it shows");
    }

    #[test]
    fn a_swarm_leaves_its_anchor_and_settles_at_its_target() {
        let life = 8.0;
        let to = [20.0, -2.0, 4.0];
        let e = Emitter { kind: Kind::Swarm, to, ..emitter(Kind::Swarm, life) };
        let target = add(e.anchor, to);
        let cloud = SWARM_LOOKS[0].cloud_vox;
        let mean = |now: f64| {
            let mut s = [0.0; 3];
            for k in 0..64 {
                let p = particle(&e, k, 0, 10.0, life, now, None, 1.0).expect("alive");
                s = add(s, p.pos);
            }
            scale(s, 1.0 / 64.0)
        };
        assert!(dist(mean(10.4), e.anchor) < cloud, "it gathers at the anchor");
        assert!(dist(mean(17.6), target) < cloud, "it settles at the target");
        // Mid-flight the cloud is lifted above the straight line by its arc.
        let mid = mean(14.0);
        let line = add(e.anchor, scale(to, 0.5));
        assert!(mid[1] > line[1] + 0.5 * SWARM_LOOKS[0].arc_vox, "{mid:?} vs {line:?}");
        for k in 0..64 {
            for i in 0..=40 {
                let now = 10.0 + f64::from(life) * i as f64 / 40.0;
                if let Some(p) = particle(&e, k, 0, 10.0, life, now, None, 1.0) {
                    assert!(dist(p.pos, e.anchor) <= swarm_reach(e.tone, to) + 1e-3);
                }
            }
        }
    }

    #[test]
    fn the_same_inputs_give_the_same_particle() {
        for kind in [Kind::Puff, Kind::Swarm] {
            let e = Emitter { to: [5.0, 0.0, 0.0], ..emitter(kind, 3.0) };
            for k in 0..8 {
                assert_eq!(particle(&e, k, 0, 10.0, 3.0, 11.2, None, 0.7), particle(&e, k, 0, 10.0, 3.0, 11.2, None, 0.7));
            }
        }
    }
}
