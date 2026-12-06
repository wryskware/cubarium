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
//! - **VEILHOUND-FINE: more looping clips**, each used only when the rig's entry names it
//!   ([`PoseClips`]): asleep plays its sleep; moving above a speed runs; still and alert stands
//!   upright; at rest it may play its rest clip rather than hold one pose. The order: asleep,
//!   then moving (run or walk), eating, alert, rest. A body's states ride in [`States`].
#![forbid(unsafe_code)]

use std::collections::HashMap;

use crate::frig::{IDENTITY, Rig, Rows};

/// What a body's pose shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Rest,
    Walk,
    Graze,
    /// VEILHOUND-FINE: moving above the run speed.
    Run,
    /// Asleep (the sim's `Asleep`).
    Asleep,
    /// Still, awake and alert.
    Upright,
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
    /// VEILHOUND-FINE: at rest it plays `rest`'s clip looping from its start each bout, in
    /// place of holding it at its time.
    pub rest_plays: bool,
    /// Moving faster than `run_min_bl_s` body lengths a second plays this clip (walking again
    /// below [`RUN_HOLD`] of it), at the walk's rate rule over its own speed. Empty, or a clip
    /// the rig lacks: not used.
    pub run: String,
    pub run_min_bl_s: f64,
    /// Asleep plays this clip (empty or missing: it rests).
    pub asleep: String,
    /// Still, awake and alert plays this clip (empty or missing: it rests).
    pub upright: String,
}

/// A running body walks again below this share of the run speed (so a pace at the line does
/// not flicker between the two).
pub const RUN_HOLD: f64 = 0.8;

impl Default for PoseClips {
    /// FINE-SKIN-APP's: `walk`, `graze`, the rig's rest pose, the feet keeping pace; none of
    /// VEILHOUND-FINE's clips.
    fn default() -> Self {
        PoseClips {
            walk: "walk".into(),
            eat: "graze".into(),
            rest: None,
            walk_rate: 1.0,
            walk_rate_min: 0.0,
            walk_rate_max: f64::INFINITY,
            rest_plays: false,
            run: String::new(),
            run_min_bl_s: f64::INFINITY,
            asleep: String::new(),
            upright: String::new(),
        }
    }
}

/// VEILHOUND-FINE: the states of this frame's bodies beyond moving and eating, by id: in the
/// air (the bellwing's powered flight), asleep, and alert.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct States {
    pub flying: std::collections::HashSet<u64>,
    pub asleep: std::collections::HashSet<u64>,
    pub alert: std::collections::HashSet<u64>,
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
    /// VEILHOUND-FINE: the run, sleep and upright clips, and the rest clip when it plays.
    run: Option<usize>,
    asleep: Option<usize>,
    upright: Option<usize>,
    rest_clip: Option<usize>,
    /// Body lengths a second above which it runs.
    run_min_bl_s: f64,
    clips: Vec<crate::frig::Clip>,
    /// Body length, world voxels.
    length: f64,
    /// World voxels a second of walk clip carries the body.
    walk_speed: f64,
    /// The same of the run clip.
    run_speed: f64,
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
        let find = |name: &str| if name.is_empty() { None } else { rig.clips.iter().position(|c| c.name == name) };
        let walk = rig.clips.iter().position(|c| c.name == clips.walk);
        let run = find(&clips.run);
        let length = f64::from(rig.length_m / unit_m);
        let speed_of = |k: Option<usize>| k.and_then(|k| rig.clips[k].speed_mps).map_or(length, |v| f64::from(v / unit_m));
        let (walk_speed, run_speed) = (speed_of(walk), speed_of(run));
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
            run,
            asleep: find(&clips.asleep),
            upright: find(&clips.upright),
            rest_clip: clips.rest.as_ref().filter(|_| clips.rest_plays).and_then(|(name, _)| find(name)),
            run_min_bl_s: clips.run_min_bl_s,
            clips: rig.clips.clone(),
            length,
            walk_speed,
            run_speed,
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
            Act::Rest => self.rest_clip,
            Act::Walk => self.walk,
            Act::Graze => self.graze,
            Act::Run => self.run,
            Act::Asleep => self.asleep,
            Act::Upright => self.upright,
        };
        match clip {
            Some(k) => self.clips[k].rows_at(t, self.bones, self.unit_m),
            None => self.rest.clone(),
        }
    }

    fn track_rows(&self, tr: &Track, now: f64, look: &PoseLook) -> Vec<Rows> {
        let to = self.clip_rows(tr.act, if matches!(tr.act, Act::Walk | Act::Run) { tr.walk_t } else { tr.t });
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
        self.step_states(now, seen, &States { flying: flying.clone(), ..States::default() }, look);
    }

    /// VEILHOUND-FINE: as [`PoseDriver::step_flying`], with each body's sleep and alertness
    /// too ([`States`]). The act, in order: in the air as `step_flying` says; asleep, its sleep
    /// clip; moving, the run above its speed or the walk; eating, the graze; alert and still,
    /// upright; else rest. An act whose clip the rig lacks (or the entry leaves empty) falls through.
    pub fn step_states(&mut self, now: f64, seen: &[Seen], states: &States, look: &PoseLook) {
        let dt = self.now.map_or(0.0, |t| (now - t).max(0.0));
        self.now = Some(now);
        let keep: std::collections::HashSet<u64> = seen.iter().map(|s| s.id).collect();
        self.tracks.retain(|id, _| keep.contains(id));
        let smooth = if dt > 0.0 { 1.0 - (-dt / look.speed_smooth_s.max(1e-6)).exp() } else { 0.0 };
        for s in seen {
            let flies = states.flying.contains(&s.id);
            let sleeps = !flies && states.asleep.contains(&s.id);
            let asleep = sleeps && self.asleep.is_some();
            // Asleep it is never upright, with a sleep clip or without.
            let alert = !flies && !sleeps && states.alert.contains(&s.id) && self.upright.is_some();
            let Some(mut tr) = self.tracks.remove(&s.id) else {
                let act = if s.eating && (!flies || self.graze.is_some()) && !asleep {
                    Act::Graze
                } else if flies && self.walk.is_some() {
                    Act::Walk
                } else if asleep {
                    Act::Asleep
                } else if alert {
                    Act::Upright
                } else {
                    Act::Rest
                };
                let walk_period = self.walk.map_or(1.0, |k| self.clips[k].seconds());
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
            let moving = matches!(tr.act, Act::Walk | Act::Run);
            let walking = if moving { bl_s > 0.5 * look.walk_min_bl_s } else { bl_s > look.walk_min_bl_s };
            let running = self.run.is_some() && if tr.act == Act::Run { bl_s > RUN_HOLD * self.run_min_bl_s } else { bl_s > self.run_min_bl_s };
            let act = if flies && s.eating && self.graze.is_some() {
                Act::Graze
            } else if flies && self.walk.is_some() {
                Act::Walk
            } else if asleep {
                Act::Asleep
            } else if walking && running {
                Act::Run
            } else if walking && self.walk.is_some() {
                Act::Walk
            } else if s.eating && self.graze.is_some() {
                Act::Graze
            } else if alert && !walking {
                // Moving is never upright, with a walk clip or without.
                Act::Upright
            } else {
                Act::Rest
            };
            tr.t += dt;
            let was = tr.act;
            // A change fades from the pose the body showed last frame: sampled under the old act
            // before the moving clip's time is rescaled or advanced (sampled after a walk/run
            // rescale, it would be the old clip at a phase the body never showed: a pop).
            let from = (act != was).then(|| self.track_rows(&tr, now, look));
            // The moving clip's time runs at its rate; a change between walk and run keeps its
            // share of the cycle.
            if matches!(act, Act::Walk | Act::Run) && matches!(was, Act::Walk | Act::Run) && act != was {
                tr.walk_t *= self.cycle(act) / self.cycle(was);
            }
            tr.walk_t += dt * self.moving_clip_rate(act, tr.speed, matches!(act, Act::Walk | Act::Run));
            if let Some(from) = from {
                tr.from = Some((from, now));
                tr.act = act;
                tr.t = 0.0;
            } else if tr.from.as_ref().is_some_and(|(_, at)| now - at >= look.fade_s) {
                tr.from = None;
            }
            self.tracks.insert(s.id, tr);
        }
    }

    /// Seconds of the moving clip `act` plays (the walk's, or the run's), 1 when it has none.
    fn cycle(&self, act: Act) -> f64 {
        let k = if act == Act::Run { self.run } else { self.walk };
        k.map_or(1.0, |k| self.clips[k].seconds()).max(1e-6)
    }

    /// The rate of the moving clip `act` plays (the run's at its own speed, else the walk's).
    fn moving_clip_rate(&self, act: Act, speed: f64, walking: bool) -> f64 {
        if act == Act::Run {
            let (scale, least, most) = self.walk_rate;
            let rate = scale * speed / self.run_speed.max(1e-6);
            return if walking { rate.clamp(least, most.max(least)) } else { rate };
        }
        self.walk_clip_rate(speed, walking)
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

    /// Whether any body's pose changes from frame to frame (walking, grazing, any clip
    /// playing, a rest clip that plays, or fading): a still camera must keep redrawing.
    pub fn animating(&self) -> bool {
        self.tracks.values().any(|t| t.act != Act::Rest || self.rest_clip.is_some() || t.from.is_some())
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

    /// VEILHOUND-FINE's synthetic rig: the bending cylinder's `walk` (0.5 m a clip second, a
    /// body length: 4 world voxels of 0.125 m) and `graze`, with `run` (the walk bent the other
    /// way, 1.5 m a clip second: 3 body lengths), `nap`, `stand` and `idle` (the walk's frames
    /// re-named, each turned a different amount, so each pose differs).
    fn more_clips() -> crate::frig::Rig {
        let mut rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
        let walk = rig.clip("walk").unwrap().clone();
        let turned = |name: &str, by: f32, speed: Option<f32>| {
            let mut c = walk.clone();
            c.name = name.into();
            c.speed_mps = speed;
            for f in 0..c.frames {
                c.matrices[2 * f + 1] = crate::frig::turn_about_z(by * (1.0 + f as f32 / c.frames as f32), [0.25, 0.06, 0.0]);
            }
            c
        };
        rig.clips.push(turned("run", -0.8, Some(1.5)));
        rig.clips.push(turned("nap", 0.3, None));
        rig.clips.push(turned("stand", 0.6, None));
        rig.clips.push(turned("idle", 0.9, None));
        rig
    }

    fn named() -> PoseClips {
        PoseClips {
            run: "run".into(),
            run_min_bl_s: 2.0,
            asleep: "nap".into(),
            upright: "stand".into(),
            rest: Some(("idle".into(), 0.0)),
            rest_plays: true,
            ..PoseClips::default()
        }
    }

    /// `frames` frames of body 7 moving `v` voxels a second along x, its states as given.
    fn run_states(d: &mut PoseDriver, frames: usize, v: f32, eating: bool, asleep: bool, alert: bool, from: &mut (f64, f32)) {
        let mut st = States::default();
        if asleep {
            st.asleep.insert(7);
        }
        if alert {
            st.alert.insert(7);
        }
        for _ in 0..frames {
            from.0 += FRAME;
            from.1 += v * FRAME as f32;
            d.step_states(from.0, &[Seen { id: 7, pos: [from.1, 3.0], eating }], &st, &LOOK);
        }
    }

    /// Each state plays its named clip: asleep its sleep, fast its run, slow its walk, still
    /// and eating its graze, still and alert upright, still its rest; asleep wins over eating
    /// and alert, moving over eating and alert (speeds in body lengths of 4 voxels a second;
    /// the run from 2, so 12 voxels a second runs and 2 walks).
    #[test]
    fn each_state_plays_its_named_clip_in_the_drivers_order() {
        let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &named());
        let mut at = (0.0, 10.0);
        let act = |d: &PoseDriver| d.act(7).unwrap().0;
        run_states(&mut d, 60, 0.0, false, false, false, &mut at);
        assert_eq!(act(&d), Act::Rest);
        run_states(&mut d, 60, 0.0, true, true, true, &mut at);
        assert_eq!(act(&d), Act::Asleep, "asleep wins over eating and alert");
        run_states(&mut d, 60, 2.0, true, false, true, &mut at);
        assert_eq!(act(&d), Act::Walk, "half a body length a second walks, eating and alert or not");
        run_states(&mut d, 60, 12.0, false, false, true, &mut at);
        assert_eq!(act(&d), Act::Run, "three body lengths a second runs");
        run_states(&mut d, 60, 0.0, true, false, true, &mut at);
        assert_eq!(act(&d), Act::Graze, "still and eating grazes, alert or not");
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        assert_eq!(act(&d), Act::Upright);
        run_states(&mut d, 60, 0.0, false, false, false, &mut at);
        assert_eq!(d.act(7), Some((Act::Rest, false)));
        // Each act's rows are its own clip's: the upright is the `stand` clip's frames.
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        let rig = more_clips();
        assert_eq!(d.rows(7, &LOOK).unwrap(), rig.clip("stand").unwrap().rows_at(d.tracks[&7].t, 2, 0.125));
    }

    /// The run holds down to 0.8 of its speed and walks below; its clip time keeps pace with
    /// the ground at the run clip's own speed (1.5 m/s, 12 voxels a second: a clip second a
    /// second).
    #[test]
    fn the_run_keeps_its_own_pace_and_holds_to_four_fifths_of_its_speed() {
        let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &named());
        let mut at = (0.0, 10.0);
        run_states(&mut d, 60, 12.0, false, false, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Run);
        let t0 = d.tracks[&7].walk_t;
        run_states(&mut d, 60, 12.0, false, false, false, &mut at);
        let dt = d.tracks[&7].walk_t - t0;
        assert!((dt - 1.0).abs() < 0.02, "{dt} run clip seconds in a second at its own pace");
        // 1.7 body lengths a second (6.8 voxels): below the run's 2, above 0.8 of it.
        run_states(&mut d, 60, 6.8, false, false, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Run, "it runs on above 0.8 of the run speed");
        // 1.5 (6 voxels): below 1.6.
        run_states(&mut d, 60, 6.0, false, false, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Walk);
        run_states(&mut d, 60, 6.8, false, false, false, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Walk, "walking, it runs only above the run speed itself");
    }

    /// A clip the entry leaves empty, or names but the rig lacks, is not used: that state
    /// falls through to the next (asleep and alert rest, fast walks).
    #[test]
    fn an_empty_or_missing_clip_falls_through_to_the_next_act() {
        for clips in [PoseClips::default(), PoseClips { run: "gallop".into(), asleep: "doze".into(), upright: "rear".into(), run_min_bl_s: 2.0, ..PoseClips::default() }] {
            let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &clips);
            let mut at = (0.0, 10.0);
            run_states(&mut d, 60, 0.0, false, true, false, &mut at);
            assert_eq!(d.act(7).unwrap().0, Act::Rest, "{clips:?}: asleep");
            run_states(&mut d, 60, 0.0, false, false, true, &mut at);
            assert_eq!(d.act(7).unwrap().0, Act::Rest, "{clips:?}: alert");
            run_states(&mut d, 60, 12.0, false, false, false, &mut at);
            assert_eq!(d.act(7).unwrap().0, Act::Walk, "{clips:?}: fast");
        }
        // An upright clip but no sleep clip: asleep and alert at once rests, never stands.
        let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &PoseClips { upright: "stand".into(), ..PoseClips::default() });
        let mut at = (0.0, 10.0);
        run_states(&mut d, 60, 0.0, false, true, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Rest, "asleep is never upright");
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Upright);
    }

    /// A rig with an upright clip but no walk clip: an alert body that moves rests, never
    /// stands (moving is never upright); stopped, the same body stands.
    #[test]
    fn a_moving_alert_body_without_a_walk_clip_is_never_upright() {
        let clips = PoseClips { walk: "amble".into(), upright: "stand".into(), ..PoseClips::default() };
        let mut d = PoseDriver::with_clips(&more_clips(), 0.125, [None, None], &clips);
        let mut at = (0.0, 10.0);
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Upright);
        run_states(&mut d, 60, 2.0, false, false, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Rest, "moving and alert, with no walk clip");
        run_states(&mut d, 60, 0.0, false, false, true, &mut at);
        assert_eq!(d.act(7).unwrap().0, Act::Upright);
    }

    /// A rest clip that plays changes the pose at rest frame to frame (and keeps a still camera
    /// redrawing); held (the default), the pose is its frame at `rest_at_s`, still.
    #[test]
    fn a_playing_rest_clip_moves_and_a_held_one_does_not() {
        let rig = more_clips();
        for plays in [true, false] {
            let mut d = PoseDriver::with_clips(&rig, 0.125, [None, None], &PoseClips { rest_plays: plays, ..named() });
            let mut at = (0.0, 10.0);
            run_states(&mut d, 30, 0.0, false, false, false, &mut at);
            let a = d.rows(7, &LOOK).unwrap();
            run_states(&mut d, 20, 0.0, false, false, false, &mut at);
            let b = d.rows(7, &LOOK).unwrap();
            assert_eq!(d.act(7), Some((Act::Rest, false)));
            assert_eq!(a != b, plays, "plays {plays}");
            assert_eq!(d.animating(), plays);
            if !plays {
                assert_eq!(a, rig.clip("idle").unwrap().rows_at(0.0, 2, 0.125));
            }
        }
    }

    /// The species before VEILHOUND-FINE (no run, sleep, upright or playing rest named): the
    /// states change nothing. One scripted run, its bodies asleep and alert throughout or never:
    /// the same act and rows every frame.
    #[test]
    fn without_the_new_clips_the_states_change_nothing() {
        let rig = more_clips();
        for clips in [PoseClips::default(), PoseClips { eat: "graze".into(), rest: Some(("graze".into(), 0.1)), walk_rate: 0.28, walk_rate_min: 0.75, walk_rate_max: 2.0, ..PoseClips::default() }] {
            let mut plain = PoseDriver::with_clips(&rig, 0.125, [None, None], &clips);
            let mut marked = PoseDriver::with_clips(&rig, 0.125, [None, None], &clips);
            let all = States { asleep: [7].into(), alert: [7].into(), ..States::default() };
            let (mut now, mut x) = (0.0, 10.0f32);
            for (frames, v, eating) in [(30, 0.0, false), (40, 2.0, false), (40, 12.0, true), (40, 0.0, true), (40, 0.0, false)] {
                for _ in 0..frames {
                    now += FRAME;
                    x += v * FRAME as f32;
                    let seen = [Seen { id: 7, pos: [x, 3.0], eating }];
                    plain.step(now, &seen, &LOOK);
                    marked.step_states(now, &seen, &all, &LOOK);
                    assert_eq!(plain.act(7), marked.act(7));
                    assert_eq!(plain.rows(7, &LOOK), marked.rows(7, &LOOK));
                }
            }
        }
    }
}

/// VEILHOUND-FINE-TESTS: the independent pass's tests of the new clips (public interface only).
#[cfg(test)]
#[path = "fine_pose_indep_tests.rs"]
mod indep_tests;
