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
}

impl Default for PoseClips {
    /// FINE-SKIN-APP's: `walk`, `graze`, the rig's rest pose, the feet keeping pace.
    fn default() -> Self {
        PoseClips { walk: "walk".into(), eat: "graze".into(), rest: None, walk_rate: 1.0, walk_rate_min: 0.0, walk_rate_max: f64::INFINITY }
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
        PoseDriver {
            bones,
            unit_m,
            walk,
            graze: rig.clips.iter().position(|c| c.name == clips.eat),
            clips: rig.clips.clone(),
            length,
            walk_speed,
            rest: rest.unwrap_or_else(|| vec![IDENTITY; bones]),
            walk_rate: (clips.walk_rate, clips.walk_rate_min, clips.walk_rate_max),
            wrap,
            tracks: HashMap::new(),
            now: None,
        }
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

    fn clip_rows(&self, act: Act, t: f64) -> Vec<Rows> {
        let clip = match act {
            Act::Rest => None,
            Act::Walk => self.walk,
            Act::Graze => self.graze,
        };
        match clip {
            Some(k) => self.clips[k].rows_at(t, self.bones, self.unit_m),
            None => self.rest.clone(),
        }
    }

    fn track_rows(&self, tr: &Track, now: f64, look: &PoseLook) -> Vec<Rows> {
        let to = self.clip_rows(tr.act, if tr.act == Act::Walk { tr.walk_t } else { tr.t });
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
                self.tracks.insert(s.id, Track { act, t: 0.0, walk_t: phase_of(s.id) * walk_period, from: None, last: s.pos, speed: 0.0 });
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
            tr.t += dt;
            tr.walk_t += dt * self.walk_clip_rate(tr.speed, act == Act::Walk);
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
        self.tracks.values().any(|t| t.act != Act::Rest || t.from.is_some())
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
}
