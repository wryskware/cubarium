//! FINE-SKIN-APP (2026-10-24): **a rigged fine animal's pose from what the sim says it does**,
//! for any drawing of a rigged model (Arm SKIN's bending voxels or Arm LIVE's re-voxelised
//! mesh): each body's skinning rows ([`crate::frig::Rows`], model frame, world voxels)
//! this frame.
//!
//! - **What it does**: moving (its drawn ground speed, smoothed, above a threshold in body
//!   lengths a second) walks; otherwise eating grazes; otherwise it stands at rest (the rig's
//!   rest pose: every row the identity).
//! - **Clip time on the frame clock**: the walk clip advances at the body's drawn ground speed
//!   over the clip's own (`speed_mps`, a body length a second when the rig gives none), so its
//!   feet keep pace with the ground; the graze clip at its own rate, from its start each bout.
//!   Each body keeps its walk's phase (seeded from its id, so a herd is out of step).
//! - **Nothing pops**: a change of clip cross-fades from the pose it had (the blend it was in,
//!   when one was still fading) to the new clip's, over the look's fade, on the frame clock.
//! - **Landing** (BELLWING-PERCH, [`PerchClips`]): a species with a landing clip plays it
//!   forward as it comes to rest and backward before it does anything else, so its landed pose
//!   (folded, settled on what it stands on) is reached and left by the clip's own path, not a
//!   blend of two far poses; once landed it may play a slow looped clip.
#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::frig::{IDENTITY, Rig, Rows};

/// What a body's pose shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Rest,
    Walk,
    Graze,
}

/// The driver's knobs (`[render.fine]`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PoseLook {
    /// Seconds a change of clip cross-fades over.
    pub fade_s: f64,
    /// Body lengths a second of drawn ground speed above which it walks (it stops below half).
    pub walk_min_bl_s: f64,
    /// Seconds the drawn ground speed is smoothed over.
    pub speed_smooth_s: f64,
}

/// SHREDDER-APP: which of a rig's clips each act plays, and the walk clip's rate (a species'
/// `[render.fine.rigs.<lineage>]` entry).
#[derive(Clone, Debug, PartialEq)]
pub struct PoseClips {
    /// Moving plays this clip (missing from the rig: it rests).
    pub walk: String,
    /// Eating plays this clip (missing: it rests).
    pub eat: String,
    /// At rest it holds this clip's pose at this time (seconds); `None`, or a clip the rig
    /// lacks: the rig's rest pose (every row the identity).
    pub rest: Option<(String, f64)>,
    /// The walk clip's rate is this times the drawn ground speed over the clip's own, held
    /// within `walk_rate_min ..= walk_rate_max` times the clip's own rate while it walks.
    pub walk_rate: f64,
    pub walk_rate_min: f64,
    pub walk_rate_max: f64,
    /// BELLWING-PERCH: how it comes to rest; `None`: it holds `rest` (the look before).
    pub perch: Option<PerchClips>,
}

/// BELLWING-PERCH: **a landing** in place of the held rest pose.
/// - `land`, a clip from the pose the body flies or walks in (its start) to its landed pose
///   (its end), is played forward over `land_s` seconds when the body comes to rest, and
///   backward over the same time before it walks, flies or eats again.
/// - `idle`, a looped clip whose first frame is `land`'s last, plays once it has landed, one
///   loop every so many seconds (each body from its own phase when first seen landed).
/// - A body hanging under a roof ([`PoseDriver::step_aloft`]'s `hanging`) is lowered or raised
///   as it lands so that the top of its root bone's own voxels meets the roof.
#[derive(Clone, Debug, PartialEq)]
pub struct PerchClips {
    pub land: String,
    pub land_s: f64,
    pub idle: Option<(String, f64)>,
}

impl Default for PoseClips {
    /// FINE-SKIN-APP's: `walk`, `graze`, the rig's rest pose, the feet keeping pace.
    fn default() -> Self {
        PoseClips { walk: "walk".into(), eat: "graze".into(), rest: None, walk_rate: 1.0, walk_rate_min: 0.0, walk_rate_max: f64::INFINITY, perch: None }
    }
}

/// One body this frame: where it is drawn (world voxels, x and z) and whether the sim has it
/// eating.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub id: u64,
    pub pos: [f32; 2],
    pub eating: bool,
}

#[derive(Clone, Debug)]
struct Track {
    act: Act,
    /// The act's clip time (seconds); the walk's phase is kept apart, across bouts.
    t: f64,
    walk_t: f64,
    /// The pose it fades from, and when the fade began (frame clock).
    from: Option<(Vec<Rows>, f64)>,
    last: [f32; 2],
    /// Drawn ground speed, world voxels a second, smoothed.
    speed: f64,
    /// BELLWING-PERCH: how far through its landing it is (0 not begun, 1 landed), the landed
    /// loop's clip time, and how far up its landed pose is moved to hang from a roof (world
    /// voxels).
    land: f64,
    idle_t: f64,
    lift: f32,
}

/// A [`PerchClips`] found in a rig.
#[derive(Clone, Debug)]
struct Perch {
    land: usize,
    land_s: f64,
    /// The landed loop and its clip seconds a second.
    idle: Option<(usize, f64)>,
    /// The top of the root bone's own voxels in the landed pose (world voxels above the origin).
    top: f32,
}

/// The poses of every rigged body, frame to frame.
pub struct PoseDriver {
    bones: usize,
    unit_m: f32,
    walk: Option<usize>,
    graze: Option<usize>,
    clips: Vec<crate::frig::Clip>,
    /// Body length, world voxels.
    length: f64,
    /// World voxels a second of walk clip carries the body.
    walk_speed: f64,
    /// The pose held at rest.
    rest: Vec<Rows>,
    perch: Option<Perch>,
    /// The box of the vertices the root bone alone moves (world voxels, rest pose).
    root_box: [[f32; 3]; 2],
    /// The walk clip's rate: (scale, least, most), see [`PoseClips`].
    walk_rate: (f64, f64, f64),
    /// The ring's width and, when it wraps, depth (world voxels): a step across a seam is short.
    wrap: [Option<f32>; 2],
    tracks: HashMap<u64, Track>,
    now: Option<f64>,
}

fn lerp_rows(a: &[Rows], b: &[Rows], w: f32) -> Vec<Rows> {
    a.iter().zip(b).map(|(x, y)| std::array::from_fn(|r| std::array::from_fn(|c| x[r][c] + (y[r][c] - x[r][c]) * w))).collect()
}

/// A walk phase in [0, 1) from an id (splitmix).
fn smooth(w: f64) -> f64 {
    let w = w.clamp(0.0, 1.0);
    w * w * (3.0 - 2.0 * w)
}

/// A non-looped clip's time at its last frame (seconds).
fn end_s(c: &crate::frig::Clip) -> f64 {
    c.frames.saturating_sub(1) as f64 / f64::from(c.fps.max(1e-6))
}

/// The box of the vertices of `rig`'s finest mesh that its root bone (the first without a
/// parent) alone moves, in model units of `unit_m` metres.
fn root_box(rig: &Rig, unit_m: f32) -> [[f32; 3]; 2] {
    let root = rig.bones.iter().position(|b| b.parent < 0).unwrap_or(0) as u8;
    let mut b = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    if let Some(m) = rig.meshes.first() {
        for (v, p) in m.positions.iter().enumerate() {
            if m.joints[v][0] == root && m.weights[v][0] == 255 {
                for k in 0..3 {
                    b[0][k] = b[0][k].min(p[k] / unit_m);
                    b[1][k] = b[1][k].max(p[k] / unit_m);
                }
            }
        }
    }
    if b[0][0] > b[1][0] { [[0.0; 3]; 2] } else { b }
}

fn phase_of(id: u64) -> f64 {
    let mut z = id.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
}

impl PoseDriver {
    /// For `rig`'s clips `walk` and `graze` (either may be missing: that act then rests), its
    /// model units `unit_m` metres (the world voxel), on a ring `wrap` = (width, wrapping depth).
    pub fn new(rig: &Rig, unit_m: f32, wrap: [Option<f32>; 2]) -> PoseDriver {
        PoseDriver::with_clips(rig, unit_m, wrap, &PoseClips::default())
    }

    /// SHREDDER-APP: as [`PoseDriver::new`], with the clips and walk rate `clips` names.
    pub fn with_clips(rig: &Rig, unit_m: f32, wrap: [Option<f32>; 2], clips: &PoseClips) -> PoseDriver {
        let walk = rig.clips.iter().position(|c| c.name == clips.walk);
        let length = f64::from(rig.length_m / unit_m);
        let walk_speed = walk.and_then(|k| rig.clips[k].speed_mps).map_or(length, |v| f64::from(v / unit_m));
        let bones = rig.bones.len();
        let rest = match &clips.rest {
            Some((name, at)) => rig.clip(name).map(|c| c.rows_at(*at, bones, unit_m)),
            None => None,
        };
        let mut d = PoseDriver {
            bones,
            unit_m,
            walk,
            graze: rig.clips.iter().position(|c| c.name == clips.eat),
            clips: rig.clips.clone(),
            length,
            walk_speed,
            rest: rest.unwrap_or_else(|| vec![IDENTITY; bones]),
            perch: None,
            root_box: root_box(rig, unit_m),
            walk_rate: (clips.walk_rate, clips.walk_rate_min, clips.walk_rate_max),
            wrap,
            tracks: HashMap::new(),
            now: None,
        };
        // A landing naming a clip the rig lacks is none (`set_perch` says so to who asks).
        let _ = d.set_perch(clips.perch.as_ref());
        d
    }

    /// BELLWING-PERCH: how its bodies come to rest from now on (`None`: the held rest pose).
    /// Every body starts afresh (one seen landed is landed already). `Err`: a clip the rig
    /// lacks or a time that is not positive; the driver then keeps the held rest pose.
    pub fn set_perch(&mut self, perch: Option<&PerchClips>) -> Result<(), String> {
        self.perch = None;
        self.tracks.clear();
        let Some(p) = perch else { return Ok(()) };
        let find = |name: &str| self.clips.iter().position(|c| c.name == name).ok_or_else(|| format!("the rig has no clip {name:?}"));
        let land = find(&p.land)?;
        if !(p.land_s.is_finite() && p.land_s > 0.0) {
            return Err(format!("a landing of {} s", p.land_s));
        }
        let idle = match &p.idle {
            Some((name, period)) => {
                if !(period.is_finite() && *period > 0.0) {
                    return Err(format!("a landed loop of {period} s"));
                }
                let k = find(name)?;
                Some((k, self.clips[k].seconds() / period))
            }
            None => None,
        };
        let root = self.clips[land].rows_at(end_s(&self.clips[land]), self.bones, self.unit_m);
        let top = match root.first() {
            Some(r) => (0..8usize)
                .map(|c| {
                    let q: [f32; 3] = std::array::from_fn(|k| self.root_box[(c >> k) & 1][k]);
                    r[1][0] * q[0] + r[1][1] * q[1] + r[1][2] * q[2] + r[1][3]
                })
                .fold(f32::NEG_INFINITY, f32::max),
            None => 0.0,
        };
        self.perch = Some(Perch { land, land_s: p.land_s, idle, top });
        Ok(())
    }

    /// The top of the root bone's own voxels in the landed pose (world voxels above the rig's
    /// origin); `None` without a landing.
    pub fn landed_top(&self) -> Option<f32> {
        self.perch.as_ref().map(|p| p.top)
    }

    /// Forget every body (each starts afresh, at rest).
    pub fn reset(&mut self) {
        self.tracks.clear();
        self.now = None;
    }

    pub fn bones(&self) -> usize {
        self.bones
    }

    fn delta(&self, a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|k| {
            let d = b[k] - a[k];
            match self.wrap[k] {
                Some(w) if w > 0.0 => d - w * (d / w).round(),
                _ => d,
            }
        })
    }

    /// The pose of `tr`'s act, with no fade.
    fn clip_rows(&self, tr: &Track) -> Vec<Rows> {
        let (clip, t) = match tr.act {
            Act::Rest => match &self.perch {
                Some(p) => {
                    let mut rows = match p.idle {
                        Some((k, _)) if tr.land >= 1.0 => self.clips[k].rows_at(tr.idle_t, self.bones, self.unit_m),
                        _ => self.clips[p.land].rows_at(tr.land * end_s(&self.clips[p.land]), self.bones, self.unit_m),
                    };
                    let lift = tr.lift * smooth(tr.land) as f32;
                    if lift != 0.0 {
                        for r in &mut rows {
                            r[1][3] += lift;
                        }
                    }
                    return rows;
                }
                None => (None, 0.0),
            },
            Act::Walk => (self.walk, tr.walk_t),
            Act::Graze => (self.graze, tr.t),
        };
        match clip {
            Some(k) => self.clips[k].rows_at(t, self.bones, self.unit_m),
            None => self.rest.clone(),
        }
    }

    fn track_rows(&self, tr: &Track, now: f64, look: &PoseLook) -> Vec<Rows> {
        let to = self.clip_rows(tr);
        match &tr.from {
            Some((from, at)) => {
                let w = ((now - at) / look.fade_s.max(1e-6)).clamp(0.0, 1.0) as f32;
                lerp_rows(from, &to, w)
            }
            None => to,
        }
    }

    /// The bodies `seen` this frame at frame clock `now` (seconds); bodies not seen are
    /// forgotten.
    pub fn step(&mut self, now: f64, seen: &[Seen], look: &PoseLook) {
        self.step_flying(now, seen, &std::collections::HashSet::new(), look);
    }

    /// BELLWING-LOOK: as [`PoseDriver::step`], the bodies in `flying` (in powered flight: the
    /// bellwing's `Fly`) in the air: one plays the walk clip (its wing beat) whether it moves or
    /// holds still, and the eat clip while it eats; never the rest pose.
    pub fn step_flying(&mut self, now: f64, seen: &[Seen], flying: &std::collections::HashSet<u64>, look: &PoseLook) {
        self.step_aloft(now, seen, flying, &HashMap::new(), look);
    }

    /// BELLWING-PERCH: as [`PoseDriver::step_flying`], the bodies in `hanging` at rest under a
    /// roof, each with the roof's height above its anchor (metres): with a landing
    /// ([`PerchClips`]) its landed pose is moved so the top of its root bone's voxels meets
    /// the roof; without one nothing changes.
    pub fn step_aloft(&mut self, now: f64, seen: &[Seen], flying: &std::collections::HashSet<u64>, hanging: &HashMap<u64, f32>, look: &PoseLook) {
        let dt = self.now.map_or(0.0, |t| (now - t).max(0.0));
        self.now = Some(now);
        let keep: std::collections::HashSet<u64> = seen.iter().map(|s| s.id).collect();
        self.tracks.retain(|id, _| keep.contains(id));
        let smooth = if dt > 0.0 { 1.0 - (-dt / look.speed_smooth_s.max(1e-6)).exp() } else { 0.0 };
        let walk_period = self.walk.map_or(1.0, |k| self.clips[k].seconds());
        for s in seen {
            let flies = flying.contains(&s.id);
            let Some(mut tr) = self.tracks.remove(&s.id) else {
                let act = if s.eating && (!flies || self.graze.is_some()) {
                    Act::Graze
                } else if flies && self.walk.is_some() {
                    Act::Walk
                } else {
                    Act::Rest
                };
                // Seen first at rest, it has landed already (no fold plays for a body coming
                // into view), its landed loop from its own phase.
                let (land, idle_t, lift) = match &self.perch {
                    Some(p) if act == Act::Rest => (
                        1.0,
                        p.idle.map_or(0.0, |(k, _)| phase_of(s.id ^ 0x5bd1_e995) * self.clips[k].seconds()),
                        hanging.get(&s.id).map_or(0.0, |h| h / self.unit_m - p.top),
                    ),
                    _ => (0.0, 0.0, 0.0),
                };
                self.tracks.insert(s.id, Track { act, t: 0.0, walk_t: phase_of(s.id) * walk_period, from: None, last: s.pos, speed: 0.0, land, idle_t, lift });
                continue;
            };
            let d = self.delta(tr.last, s.pos);
            tr.last = s.pos;
            let dist = f64::from(d[0].hypot(d[1]));
            // A jump of more than a body length in one frame is a placement, not a step.
            if dt > 0.0 && dist <= self.length {
                tr.speed += (dist / dt - tr.speed) * smooth;
            }
            let bl_s = tr.speed / self.length.max(1e-6);
            let walking = if tr.act == Act::Walk { bl_s > 0.5 * look.walk_min_bl_s } else { bl_s > look.walk_min_bl_s };
            let act = if flies && s.eating && self.graze.is_some() {
                Act::Graze
            } else if (walking || flies) && self.walk.is_some() {
                Act::Walk
            } else if s.eating && self.graze.is_some() {
                Act::Graze
            } else {
                Act::Rest
            };
            // BELLWING-PERCH: at rest its landing runs on (then its landed loop); anything
            // else waits for the landing to run back to its start.
            let mut act = act;
            let mut left_loop = None;
            if let Some(p) = &self.perch {
                let step = dt / p.land_s;
                if act == Act::Rest {
                    tr.lift = hanging.get(&s.id).map_or(0.0, |h| h / self.unit_m - p.top);
                    if tr.land >= 1.0 {
                        tr.idle_t += dt * p.idle.map_or(0.0, |(_, rate)| rate);
                    } else {
                        tr.land = (tr.land + step).min(1.0);
                        if tr.land >= 1.0 {
                            tr.idle_t = 0.0;
                        }
                    }
                } else if tr.land > 0.0 {
                    if tr.land >= 1.0 && p.idle.is_some() && tr.act == Act::Rest {
                        // Out of the landed loop wherever it was: faded to the landing's path.
                        left_loop = Some(self.track_rows(&tr, now, look));
                    }
                    tr.land = (tr.land - step).max(0.0);
                    if tr.land > 0.0 && tr.act == Act::Rest {
                        act = Act::Rest;
                    } else {
                        tr.land = 0.0;
                    }
                }
            }
            tr.t += dt;
            tr.walk_t += dt * self.walk_clip_rate(tr.speed, act == Act::Walk);
            if let Some(from) = left_loop {
                tr.from = Some((from, now));
            }
            if act != tr.act {
                let from = self.track_rows(&tr, now, look);
                tr.from = Some((from, now));
                tr.act = act;
                tr.t = 0.0;
            } else if tr.from.as_ref().is_some_and(|(_, at)| now - at >= look.fade_s) {
                tr.from = None;
            }
            self.tracks.insert(s.id, tr);
        }
    }

    /// The walk clip's rate (clip seconds a second) at drawn ground speed `speed` (world
    /// voxels a second): the scale times the speed over the clip's own, held within its bounds
    /// while `walking`.
    pub fn walk_clip_rate(&self, speed: f64, walking: bool) -> f64 {
        let (scale, least, most) = self.walk_rate;
        let rate = scale * speed / self.walk_speed.max(1e-6);
        if walking { rate.clamp(least, most.max(least)) } else { rate }
    }

    /// Body `id`'s drawn ground speed, smoothed (world voxels a second; `None`: not seen).
    pub fn speed(&self, id: u64) -> Option<f64> {
        self.tracks.get(&id).map(|t| t.speed)
    }

    /// Body `id`'s skinning rows this frame (`None`: not seen).
    pub fn rows(&self, id: u64, look: &PoseLook) -> Option<Vec<Rows>> {
        let tr = self.tracks.get(&id)?;
        Some(self.track_rows(tr, self.now.unwrap_or(0.0), look))
    }

    /// What body `id` shows, and whether it is still fading into it.
    pub fn act(&self, id: u64) -> Option<(Act, bool)> {
        self.tracks.get(&id).map(|t| (t.act, t.from.is_some()))
    }

    /// Whether any body's pose changes from frame to frame (walking, grazing or fading): a
    /// still camera must keep redrawing.
    pub fn animating(&self) -> bool {
        let looped = self.perch.as_ref().is_some_and(|p| p.idle.is_some());
        self.tracks.values().any(|t| t.act != Act::Rest || t.from.is_some() || (self.perch.is_some() && (t.land < 1.0 || looped)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frig::bending_cylinder;

    /// The synthetic rig: 0.5 m long, its walk clip carrying it 0.5 m a clip second; world
    /// voxels of 0.125 m (a body 4 voxels long).
    fn driver() -> PoseDriver {
        PoseDriver::new(&bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05), 0.125, [None, None])
    }

    const LOOK: PoseLook = PoseLook { fade_s: 0.5, walk_min_bl_s: 0.1, speed_smooth_s: 0.05 };
    const FRAME: f64 = 1.0 / 60.0;

    /// `frames` frames of one body moving `v` voxels a second along x, eating or not.
    fn run(d: &mut PoseDriver, frames: usize, v: f32, eating: bool, from: &mut (f64, f32)) {
        for _ in 0..frames {
            from.0 += FRAME;
            from.1 += v * FRAME as f32;
            d.step(from.0, &[Seen { id: 7, pos: [from.1, 3.0], eating }], &LOOK);
        }
    }

    #[test]
    fn a_moving_body_walks_an_eating_one_grazes_and_a_still_one_rests() {
        let mut d = driver();
        let mut at = (0.0, 10.0);
        run(&mut d, 60, 0.0, false, &mut at);
        assert_eq!(d.act(7), Some((Act::Rest, false)));
        // Half a body length a second.
        run(&mut d, 60, 2.0, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Walk);
        // Moving and eating: it walks.
        run(&mut d, 60, 2.0, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Walk);
        run(&mut d, 60, 0.0, true, &mut at);
        assert_eq!(d.act(7), Some((Act::Graze, false)));
        run(&mut d, 60, 0.0, false, &mut at);
        assert_eq!(d.act(7), Some((Act::Rest, false)));
    }

    /// BELLWING-LOOK: a body in the air beats (walks) even holding still, and feeds while it
    /// eats; landed, the same body rests.
    #[test]
    fn a_flying_body_plays_its_walk_still_and_its_eat_while_eating() {
        let mut d = driver();
        let flying: std::collections::HashSet<u64> = [7].into();
        let mut now = 0.0;
        let mut step = |d: &mut PoseDriver, frames: usize, eating: bool, air: bool| {
            for _ in 0..frames {
                now += FRAME;
                let none = std::collections::HashSet::new();
                d.step_flying(now, &[Seen { id: 7, pos: [10.0, 3.0], eating }], if air { &flying } else { &none }, &LOOK);
            }
        };
        step(&mut d, 1, false, true);
        assert_eq!(d.act(7).unwrap().0, Act::Walk, "a new flying body beats at once");
        step(&mut d, 60, false, true);
        assert_eq!(d.act(7), Some((Act::Walk, false)));
        step(&mut d, 60, true, true);
        assert_eq!(d.act(7), Some((Act::Graze, false)));
        step(&mut d, 60, false, false);
        assert_eq!(d.act(7), Some((Act::Rest, false)));
    }

    #[test]
    fn the_walk_keeps_pace_with_the_ground_and_a_change_of_clip_never_pops() {
        let mut d = driver();
        let mut at = (0.0, 10.0);
        run(&mut d, 30, 4.0, false, &mut at);
        let t0 = d.tracks[&7].walk_t;
        // At the clip's own speed (0.5 m/s: 4 voxels a second) for 1 s, a clip second passes
        // (the speed already settled: its smoothing is a 20th of that).
        run(&mut d, 60, 4.0, false, &mut at);
        let dt = d.tracks[&7].walk_t - t0;
        assert!((dt - 1.0).abs() < 0.02, "{dt}");
        // Stop: every frame's rows within a small step of the last frame's, through the fade.
        let mut last = d.rows(7, &LOOK).unwrap();
        let mut worst = 0.0f32;
        for _ in 0..60 {
            run(&mut d, 1, 0.0, true, &mut at);
            let rows = d.rows(7, &LOOK).unwrap();
            for (a, b) in last.iter().zip(&rows) {
                for r in 0..3 {
                    for c in 0..4 {
                        worst = worst.max((a[r][c] - b[r][c]).abs());
                    }
                }
            }
            last = rows;
        }
        assert_eq!(d.act(7).unwrap().0, Act::Graze);
        // The bend rotates by up to 1.2 rad; a frame of a 0.5 s fade moves a row entry by at
        // most about 1/30 of the gap between poses, never the whole of it.
        assert!(worst < 0.2, "a row jumped {worst} in one frame");
    }

    #[test]
    fn a_body_not_seen_is_forgotten_and_one_placed_far_does_not_walk() {
        let mut d = driver();
        d.step(0.0, &[Seen { id: 1, pos: [0.0, 0.0], eating: false }], &LOOK);
        d.step(FRAME, &[Seen { id: 1, pos: [40.0, 0.0], eating: false }], &LOOK);
        assert_eq!(d.act(1).unwrap().0, Act::Rest);
        d.step(2.0 * FRAME, &[], &LOOK);
        assert!(d.act(1).is_none() && !d.animating());
    }

    /// SHREDDER-APP: the walk clip's rate is the scale times the speed over the clip's own,
    /// held within its bounds while walking (hand-picked numbers: the synthetic rig's walk
    /// carries it 4 world voxels a clip second); a named rest clip is held at rest.
    #[test]
    fn the_walk_rate_is_scaled_and_bounded_and_rest_holds_its_clip() {
        let rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
        let clips = PoseClips { walk_rate: 0.5, walk_rate_min: 0.75, walk_rate_max: 2.0, rest: Some(("graze".into(), 0.1)), ..PoseClips::default() };
        let d = PoseDriver::with_clips(&rig, 0.125, [None, None], &clips);
        let own = d.walk_speed;
        for (speed, walking, want) in [(own, true, 0.75), (4.0 * own, true, 2.0), (3.0 * own, true, 1.5), (own, false, 0.5), (0.0, false, 0.0)] {
            assert!((d.walk_clip_rate(speed, walking) - want).abs() < 1e-9, "speed {speed} walking {walking}: {}", d.walk_clip_rate(speed, walking));
        }
        let mut d = d;
        d.step(0.0, &[Seen { id: 1, pos: [0.0, 0.0], eating: false }], &LOOK);
        d.step(FRAME, &[Seen { id: 1, pos: [0.0, 0.0], eating: false }], &LOOK);
        assert_eq!(d.act(1).unwrap().0, Act::Rest);
        assert_eq!(d.rows(1, &LOOK).unwrap(), rig.clip("graze").unwrap().rows_at(0.1, rig.bones.len(), 0.125), "rest holds the rest clip's pose");
    }

    // ---- BELLWING-PERCH: landings ---------------------------------------------------------

    const UNIT: f32 = 0.125;
    /// The synthetic landing: the root sinks this far (metres) while the tip turns `TURN`.
    const SINK_M: f32 = 0.05;
    const TURN: f32 = 1.4;
    const DRIFT: f32 = 0.2;
    const LAND_S: f64 = 0.4;

    fn turn_z(angle: f32, pivot: [f32; 3], down: f32) -> [f32; 16] {
        let (s, c) = angle.sin_cos();
        let t = [pivot[0] - (c * pivot[0] - s * pivot[1]), pivot[1] - (s * pivot[0] + c * pivot[1]) - down, 0.0];
        [c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0]
    }

    /// The synthetic rig (radius 0.06 m, 0.5 m long) with a landing: `land`, 13 frames, not
    /// looped: the root sinks `SINK_M` and the tip turns `TURN` about the joint, both evenly;
    /// `drift`, 60 frames, looped: sunk, the tip at `TURN + DRIFT sin`.
    fn landing_rig() -> Rig {
        let mut rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
        let pivot = [0.25, 0.06, 0.0];
        let land = (0..13).flat_map(|f| {
            let w = f as f32 / 12.0;
            [turn_z(0.0, pivot, SINK_M * w), turn_z(TURN * w, pivot, SINK_M * w)]
        }).collect();
        rig.clips.push(crate::frig::Clip { name: "land".into(), fps: 60.0, frames: 13, looped: false, speed_mps: None, matrices: land });
        let drift = (0..60).flat_map(|f| {
            let a = TURN + DRIFT * (std::f32::consts::TAU * f as f32 / 60.0).sin();
            [turn_z(0.0, pivot, SINK_M), turn_z(a, pivot, SINK_M)]
        }).collect();
        rig.clips.push(crate::frig::Clip { name: "drift".into(), fps: 60.0, frames: 60, looped: true, speed_mps: None, matrices: drift });
        rig
    }

    /// A flyer's clips (its beat at its own rate whether it moves or not), landing by `perch`.
    fn flyer(rig: &Rig, perch: Option<PerchClips>) -> PoseDriver {
        PoseDriver::with_clips(rig, UNIT, [None, None], &PoseClips { walk_rate_min: 1.0, walk_rate_max: 1.0, perch, ..PoseClips::default() })
    }

    fn folded() -> Option<PerchClips> {
        Some(PerchClips { land: "land".into(), land_s: LAND_S, idle: None })
    }

    fn drifting(period: f64) -> Option<PerchClips> {
        Some(PerchClips { land: "land".into(), land_s: LAND_S, idle: Some(("drift".into(), period)) })
    }

    /// `frames` frames of body 7 holding still, flying or landed (hanging under a roof `hang`
    /// metres over its anchor when given); every frame's rows.
    fn hold(d: &mut PoseDriver, now: &mut f64, frames: usize, air: bool, hang: Option<f32>) -> Vec<Vec<Rows>> {
        let flying: std::collections::HashSet<u64> = if air { [7].into() } else { Default::default() };
        let hanging: HashMap<u64, f32> = hang.map(|h| (7, h)).into_iter().collect();
        (0..frames).map(|_| {
            *now += FRAME;
            d.step_aloft(*now, &[Seen { id: 7, pos: [10.0, 3.0], eating: false }], &flying, &hanging, &LOOK);
            d.rows(7, &LOOK).unwrap()
        }).collect()
    }

    fn gap(a: &[Rows], b: &[Rows]) -> f32 {
        a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
    }

    fn land_end(rig: &Rig) -> Vec<Rows> {
        rig.clip("land").unwrap().rows_at(12.0 / 60.0, 2, UNIT)
    }

    /// A flying body is the same whatever the landing: frame for frame its rows are those of a
    /// driver with none. And without a landing a landed body holds the rest pose, still.
    #[test]
    fn a_flying_body_is_unchanged_by_the_landing_and_no_landing_holds_the_rest_pose() {
        let rig = landing_rig();
        let (mut plain, mut fold, mut drift) = (flyer(&rig, None), flyer(&rig, folded()), flyer(&rig, drifting(2.0)));
        let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
        let want = hold(&mut plain, &mut a, 90, true, None);
        assert_eq!(hold(&mut fold, &mut b, 90, true, None), want);
        assert_eq!(hold(&mut drift, &mut c, 90, true, None), want);
        assert!(gap(&want[10], &want[25]) > 0.05, "the beat moves");
        let landed = hold(&mut plain, &mut a, 90, false, None);
        assert!(landed[40..].iter().all(|r| *r == vec![IDENTITY; 2]), "no landing: the rest pose, still");
    }

    /// Landed with no loop, the body ends on the landing clip's last frame and stays there;
    /// with a loop it moves on over the loop's period (half a period on it is elsewhere, a
    /// whole one on it is back) and the driver says it is animating.
    #[test]
    fn a_landed_body_holds_the_landings_end_or_drifts_over_its_period() {
        let rig = landing_rig();
        let end = land_end(&rig);
        let mut d = flyer(&rig, folded());
        let mut now = 0.0;
        hold(&mut d, &mut now, 30, true, None);
        let rows = hold(&mut d, &mut now, 120, false, None);
        assert!(gap(&rows[119], &end) < 1e-5, "it ends on the landing's last frame");
        assert!(gap(&rows[60], &rows[119]) < 1e-6 && !d.animating(), "and holds it");
        assert!(gap(&end, &[IDENTITY; 2]) > 0.3, "which is not the flying pose");
        // The loop: period 2 s (the clip's own second played at half rate).
        let mut d = flyer(&rig, drifting(2.0));
        let mut now = 0.0;
        hold(&mut d, &mut now, 30, true, None);
        let rows = hold(&mut d, &mut now, 60 + 240, false, None);
        // Landed and drifting by frame 60: a whole period (120 frames) on it is back, and over
        // that period the tip swings DRIFT either side of the landing's end (TURN).
        assert!(gap(&rows[60], &rows[180]) < 1e-3, "a period on: {}", gap(&rows[60], &rows[180]));
        let turned: Vec<f32> = rows[60..180].iter().map(|r| r[1][1][0].atan2(r[1][0][0])).collect();
        let (lo, hi) = turned.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &a| (lo.min(a), hi.max(a)));
        assert!((lo - (TURN - DRIFT)).abs() < 0.02 && (hi - (TURN + DRIFT)).abs() < 0.02, "the tip swung {lo} to {hi}");
        assert!(gap(&rows[60], &rows[120]) > 0.05, "half a period on it is elsewhere");
        assert!(d.animating(), "a still camera keeps redrawing a drifting body");
    }

    /// Landing and taking off never jump: no frame moves a row further than the landing clip's
    /// own motion in that frame's share of the landing time, plus the cross-fade's share of
    /// the gap between the poses it fades between, plus the beat's own step. The whole gap
    /// between flying and landed is many times that.
    #[test]
    fn landing_and_take_off_move_by_a_frames_share_and_never_jump() {
        let rig = landing_rig();
        let end = land_end(&rig);
        let (walk, land) = (rig.clip("walk").unwrap(), rig.clip("land").unwrap());
        let frames = |c: &crate::frig::Clip| (0..c.frames).map(|f| c.rows_at(f as f64 / 60.0, 2, UNIT)).collect::<Vec<_>>();
        let (wf, lf) = (frames(walk), frames(land));
        // The landing's own motion over the whole clip, as if at its fastest all the way.
        let land_rate = lf.windows(2).map(|w| gap(&w[0], &w[1])).fold(0.0, f32::max) * 12.0;
        let beat_step = wf.windows(2).map(|w| gap(&w[0], &w[1])).fold(0.0, f32::max);
        // The fades are between a flying pose and the landing's first frames, or (out of the
        // loop) between two landed poses: never further apart than any beat frame is from the
        // flying pose, or two loop frames are.
        let fade_gap = wf.iter().map(|w| gap(w, &lf[0])).fold(0.0, f32::max).max(2.0 * DRIFT);
        let bound = land_rate * (FRAME / LAND_S) as f32 + fade_gap * (FRAME / LOOK.fade_s) as f32 + beat_step;
        let whole = gap(&end, &[IDENTITY; 2]);
        assert!(bound < whole / 4.0, "the bound {bound} is a small part of the gap {whole}");
        for perch in [folded(), drifting(2.0)] {
            let mut d = flyer(&rig, perch.clone());
            let mut now = 0.0;
            let mut rows = hold(&mut d, &mut now, 40, true, None);
            rows.extend(hold(&mut d, &mut now, 97, false, None));
            rows.extend(hold(&mut d, &mut now, 80, true, None));
            // A landing cut short by a take-off, and a take-off cut short by a landing.
            rows.extend(hold(&mut d, &mut now, 9, false, None));
            rows.extend(hold(&mut d, &mut now, 5, true, None));
            rows.extend(hold(&mut d, &mut now, 60, false, None));
            let worst = rows.windows(2).map(|w| gap(&w[0], &w[1])).fold(0.0, f32::max);
            assert!(worst <= bound * 1.05, "{perch:?}: a frame moved {worst}, more than {bound}");
            assert!(gap(&rows[136], &rows[0]) > 0.3 && gap(rows.last().unwrap(), &rows[0]) > 0.3, "it landed");
            // In the air again it beats as a body that never landed does.
            assert_eq!(d.act(7).unwrap().0, Act::Rest);
            let up = hold(&mut d, &mut now, 80, true, None);
            assert_eq!(d.act(7), Some((Act::Walk, false)));
            assert!(wf.iter().any(|w| gap(w, up.last().unwrap()) < 0.05), "back in the beat");
        }
    }

    /// A body first seen landed is landed already (no fold plays as it comes into view). One
    /// hanging under a roof is moved, as it lands, so the top of the root's own voxels meets
    /// the roof: the cylinder's root half is 0.12 m tall, sunk 0.05 m by the landing, so its
    /// top is 0.07 m up (0.56 voxels); a roof 0.03 m up lowers every bone 0.04 m (0.32
    /// voxels), one at 0.10 m raises them 0.03 m. A flying body is not moved.
    #[test]
    fn a_body_seen_landed_is_landed_and_a_hanging_one_meets_its_roof() {
        let rig = landing_rig();
        let end = land_end(&rig);
        let mut d = flyer(&rig, folded());
        assert!((d.landed_top().unwrap() - 0.56).abs() < 1e-4, "{:?}", d.landed_top());
        let mut now = 0.0;
        let first = hold(&mut d, &mut now, 1, false, None);
        assert!(gap(&first[0], &end) < 1e-6);
        for (roof, lift) in [(0.03f32, -0.32f32), (0.10, 0.24)] {
            let mut d = flyer(&rig, folded());
            let mut now = 0.0;
            let air = hold(&mut d, &mut now, 30, true, Some(roof));
            assert!(air.iter().all(|r| r[0] == IDENTITY), "flying: the root where it is");
            let rows = hold(&mut d, &mut now, 90, false, Some(roof));
            let got = rows.last().unwrap();
            for k in 0..2 {
                let mut want = end[k];
                want[1][3] += lift;
                assert!(gap(&got[k..k + 1], &[want]) < 1e-4, "roof {roof}: bone {k} {:?} for {want:?}", got[k]);
            }
        }
    }

    /// A landing that names a clip the rig lacks, or a time that is not positive, is refused
    /// by name and leaves the held rest pose.
    #[test]
    fn a_landing_the_rig_cannot_play_is_refused() {
        let rig = landing_rig();
        let mut d = flyer(&rig, None);
        let err = d.set_perch(Some(&PerchClips { land: "no-such".into(), land_s: 0.4, idle: None })).unwrap_err();
        assert!(err.contains("no-such"), "{err}");
        assert!(d.set_perch(Some(&PerchClips { land: "land".into(), land_s: 0.4, idle: Some(("nor-this".into(), 2.0)) })).unwrap_err().contains("nor-this"));
        assert!(d.set_perch(Some(&PerchClips { land: "land".into(), land_s: 0.0, idle: None })).is_err());
        assert!(d.set_perch(Some(&PerchClips { land: "land".into(), land_s: 0.4, idle: Some(("drift".into(), 0.0)) })).is_err());
        let mut now = 0.0;
        let rows = hold(&mut d, &mut now, 60, false, None);
        assert_eq!(rows[59], vec![IDENTITY; 2]);
        assert!(d.set_perch(folded().as_ref()).is_ok() && d.landed_top().is_some());
    }
}
