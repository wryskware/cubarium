//! TESTS-CLIPS (independent pass): VEILHOUND-CLIPS' leads, display and howl, and the
//! bellwing's landing under the shared mechanism, against the package's requirements through
//! the driver's public interface only (`with_clips`, `step_states`, `showing`, `rows`,
//! `landed_top`).
//!
//! The synthetic rig is the bending cylinder (bone 1 turns about the joint's +z axis) with
//! hand-set clips. Unlike the implementer's rig, the lead-out is NOT the lead-in played back:
//! - `lie` (31 frames, 0.5 s, once) turns bone 1 from 0 (standing) to `NAP` evenly; `getup`
//!   (61 frames, 1 s, once) goes from `NAP` back to 0 along another path, `BULGE sin(pi w)`
//!   off the straight line, so getting up half way is not lying down half way.
//! - `rear` (31 frames, 0.5 s) turns 0 to `STAND`; `drop` (46 frames, 0.75 s) goes back with
//!   `DIP sin(pi w)` off the line.
//! - `nap`, `stand`, `threat` and `call` loop (1 s) `SWING` either side of `NAP`, `STAND`,
//!   `THREAT` and `CALL`, each starting at its centre; `idle` holds 0.
//! - `nap` starts where `lie` ends and `getup` starts; `stand` where `rear` ends and `drop`
//!   starts; `threat` does not (its join is a fade).
//!
//! Continuity oracles are computed from the clips themselves (never from the driver's output):
//! `step_max`, the largest change of any row entry between two neighbouring frames of any clip;
//! `widest`, the largest spread of any row entry over every pose of every clip. A frame that is
//! not fading (nor the one before) may move a row entry by at most `step_max`; any frame by at
//! most `step_max` plus a fade's share of `widest` (the smoothstep weight moves at most 1.5
//! times its frame share).
use crate::fine_pose::{Act, LeadClips, PerchClips, PoseClips, PoseDriver, PoseLook, Seen, States};
use crate::frig::{Clip, IDENTITY, Rig, Rows, bending_cylinder, turn_about_z};
use std::collections::{HashMap, HashSet};

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
const LOOK: PoseLook = PoseLook { fade_s: 0.2, walk_min_bl_s: 0.1, speed_smooth_s: 0.05 };
const FADE_FRAMES: usize = 12;
const PIVOT: [f32; 3] = [0.25, 0.06, 0.0];
const NAP: f32 = 1.0;
const STAND: f32 = -0.8;
const THREAT: f32 = -1.1;
const CALL: f32 = 0.4;
const SWING: f32 = 0.3;
const BULGE: f32 = 0.8;
const DIP: f32 = 0.6;
/// The walking pace used: 2 world voxels a second, half a body length (the rig is 4 voxels
/// long), five times `walk_min_bl_s`.
const PACE: f32 = 2.0;

fn clip(name: &str, frames: usize, looped: bool, angle: &dyn Fn(f32) -> f32) -> Clip {
    let n = if looped { frames } else { frames - 1 } as f32;
    let id: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let matrices = (0..frames).flat_map(|f| [id, turn_about_z(angle(f as f32 / n), PIVOT)]).collect();
    Clip { name: name.into(), fps: 60.0, frames, looped, speed_mps: None, matrices }
}

fn swing(at: f32) -> impl Fn(f32) -> f32 {
    move |w| at + SWING * (std::f32::consts::TAU * w).sin()
}

fn rig() -> Rig {
    let mut rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
    let pi = std::f32::consts::PI;
    rig.clips.push(clip("idle", 60, true, &|_| 0.0));
    rig.clips.push(clip("lie", 31, false, &|w| NAP * w));
    rig.clips.push(clip("getup", 61, false, &|w| NAP * (1.0 - w) + BULGE * (pi * w).sin()));
    rig.clips.push(clip("nap", 60, true, &swing(NAP)));
    rig.clips.push(clip("rear", 31, false, &|w| STAND * w));
    rig.clips.push(clip("drop", 46, false, &|w| STAND * (1.0 - w) + DIP * (pi * w).sin()));
    rig.clips.push(clip("stand", 60, true, &swing(STAND)));
    rig.clips.push(clip("threat", 60, true, &swing(THREAT)));
    rig.clips.push(clip("call", 60, true, &swing(CALL)));
    rig
}

fn lead(state: &str, into: &str, out: &str) -> LeadClips {
    LeadClips { state: state.into(), into: into.into(), out: out.into() }
}

/// Every state clip named; the walk at its own rate whatever the pace.
fn plain(howl_loops: u32) -> PoseClips {
    PoseClips {
        rest: Some(("idle".into(), 0.0)),
        rest_plays: true,
        walk_rate_min: 1.0,
        walk_rate_max: 1.0,
        asleep: "nap".into(),
        upright: "stand".into(),
        display: "threat".into(),
        howl: "call".into(),
        howl_loops,
        ..PoseClips::default()
    }
}

/// The Veilhound's shape: asleep through `lie`/`getup`; upright and display through
/// `rear`/`drop` (one reared posture); the howl from standing.
fn led(howl_loops: u32) -> PoseClips {
    PoseClips { leads: vec![lead("nap", "lie", "getup"), lead("stand", "rear", "drop"), lead("threat", "rear", "drop")], ..plain(howl_loops) }
}

#[derive(Clone, Copy, Default, Debug)]
struct Doing {
    v: f32,
    eating: bool,
    asleep: bool,
    alert: bool,
    display: bool,
    calling: bool,
}

const STILL: Doing = Doing { v: 0.0, eating: false, asleep: false, alert: false, display: false, calling: false };
const ASLEEP: Doing = Doing { asleep: true, ..STILL };
const ALERT: Doing = Doing { alert: true, ..STILL };

#[derive(Clone, Debug)]
struct Frame {
    act: Act,
    clip: Option<String>,
    at: f64,
    lead: Option<f64>,
    fading: bool,
    rows: Vec<Rows>,
}

impl Frame {
    /// Bone 1's turn (radians), read from its rows.
    fn angle(&self) -> f32 {
        self.rows[1][1][0].atan2(self.rows[1][0][0])
    }
}

/// Body 7 under a driver: the frame clock and its place.
struct Body {
    now: f64,
    x: f32,
}

impl Body {
    fn new() -> Body {
        Body { now: 0.0, x: 10.0 }
    }

    fn step(&mut self, d: &mut PoseDriver, doing: Doing) -> Frame {
        let mut st = States::default();
        for (on, set) in [(doing.asleep, &mut st.asleep), (doing.alert, &mut st.alert), (doing.display, &mut st.display), (doing.calling, &mut st.calling)] {
            if on {
                set.insert(7);
            }
        }
        self.now += FRAME;
        self.x += doing.v * FRAME as f32;
        d.step_states(self.now, &[Seen { id: 7, pos: [self.x, 3.0], eating: doing.eating }], &st, &LOOK);
        let s = d.showing(7).expect("body 7 is seen");
        Frame { act: s.act, clip: s.clip.map(str::to_string), at: s.at_s, lead: s.lead, fading: s.fading, rows: d.rows(7, &LOOK).unwrap() }
    }

    fn run(&mut self, d: &mut PoseDriver, frames: usize, doing: Doing) -> Vec<Frame> {
        (0..frames).map(|_| self.step(d, doing)).collect()
    }
}

fn gap(a: &[Rows], b: &[Rows]) -> f32 {
    a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
}

/// Every frame of every clip of `rig` (the clip's own frames).
fn every_pose(rig: &Rig) -> Vec<(usize, Vec<Vec<Rows>>)> {
    rig.clips.iter().enumerate().map(|(k, c)| (k, (0..c.frames).map(|f| c.rows_at(f as f64 / f64::from(c.fps), rig.bones.len(), UNIT)).collect())).collect()
}

/// The two oracles (module note): (`step_max`, `widest`).
fn oracles(rig: &Rig) -> (f32, f32) {
    let poses = every_pose(rig);
    let mut step = 0.0f32;
    for (k, frames) in &poses {
        for w in frames.windows(2) {
            step = step.max(gap(&w[0], &w[1]));
        }
        if rig.clips[*k].looped {
            step = step.max(gap(frames.last().unwrap(), &frames[0]));
        }
    }
    let mut lo = [[[f32::INFINITY; 4]; 3]; 2];
    let mut hi = [[[f32::NEG_INFINITY; 4]; 3]; 2];
    let held = vec![IDENTITY; 2];
    for (_, frames) in &poses {
        for p in frames.iter().chain(std::iter::once(&held)) {
            for b in 0..2 {
                for r in 0..3 {
                    for c in 0..4 {
                        lo[b][r][c] = lo[b][r][c].min(p[b][r][c]);
                        hi[b][r][c] = hi[b][r][c].max(p[b][r][c]);
                    }
                }
            }
        }
    }
    let widest = (0..2).flat_map(|b| (0..3).flat_map(move |r| (0..4).map(move |c| (b, r, c)))).map(|(b, r, c)| hi[b][r][c] - lo[b][r][c]).fold(0.0, f32::max);
    (step, widest)
}

/// Checks the continuity oracles over `frames`; `Err` names the first frame that breaks one.
fn continuous(frames: &[Frame], (step, widest): (f32, f32)) -> Result<(), String> {
    let faded = step + 1.5 * widest * (FRAME / LOOK.fade_s) as f32;
    for (i, w) in frames.windows(2).enumerate() {
        let g = gap(&w[0].rows, &w[1].rows);
        let still = !w[0].fading && !w[1].fading;
        let bound = if still { step * 1.01 + 1e-5 } else { faded };
        if g > bound {
            return Err(format!("frame {}: moved {g} (bound {bound}, fading {}/{}) {:?} {:?} -> {:?} {:?}", i + 1, w[0].fading, w[1].fading, w[0].act, w[0].clip, w[1].act, w[1].clip));
        }
    }
    Ok(())
}

fn clips_in_order(frames: &[Frame]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in frames {
        let c = f.clip.clone().unwrap_or_default();
        if out.last() != Some(&c) {
            out.push(c);
        }
    }
    out
}

fn driver(clips: &PoseClips) -> PoseDriver {
    PoseDriver::with_clips(&rig(), UNIT, [None, None], clips)
}

/// Requirement 2: a body that starts moving at ANY frame of a lead-in, a lead-out, a state's
/// loop, the display (with its rise) or the howl walks within a few frames (the drawn speed's
/// smoothing: at `PACE` its first frame's smoothed speed is already above `walk_min_bl_s`;
/// 3 allowed), its pose is the walk's alone a fade later (`fade_s`, 12 frames, plus 2 for
/// rounding), it never shows a lead's clip again, and no frame jumps. The interruption point is
/// swept across the whole of each clip (every frame of each lead, every third of each loop). The
/// shows' signals stay on while it moves (moving wins over display, call and alertness); the
/// sleep's goes off (asleep is above moving).
#[test]
fn moving_at_any_frame_of_a_lead_or_a_state_walks_within_the_fade() {
    let or = oracles(&rig());
    let walk = |d: Doing| Doing { v: PACE, asleep: false, ..d };
    // (what, the frames before, the frames swept and what the body does in them, stride)
    let cases: [(&str, Vec<(usize, Doing)>, usize, Doing, usize); 8] = [
        ("lie-down", vec![(20, STILL)], 31, ASLEEP, 1),
        ("asleep loop", vec![(20, STILL), (45, ASLEEP)], 60, ASLEEP, 3),
        ("get-up", vec![(20, STILL), (90, ASLEEP)], 61, STILL, 1),
        ("rise", vec![(20, STILL)], 31, ALERT, 1),
        ("upright loop", vec![(20, STILL), (45, ALERT)], 60, ALERT, 3),
        ("settle", vec![(20, STILL), (90, ALERT)], 46, STILL, 1),
        ("display", vec![(20, STILL)], 60, Doing { display: true, ..STILL }, 1),
        ("howl", vec![(20, STILL)], 60, Doing { calling: true, ..STILL }, 2),
    ];
    let mut wrong = Vec::new();
    for (what, before, len, doing, stride) in cases {
        for k in (0..=len).step_by(stride) {
            let mut d = driver(&led(1));
            let mut b = Body::new();
            let mut frames = Vec::new();
            for (n, doing) in &before {
                frames.extend(b.run(&mut d, *n, *doing));
            }
            frames.extend(b.run(&mut d, k, doing));
            let moved = frames.len();
            frames.extend(b.run(&mut d, 30, walk(doing)));
            let after = &frames[moved..];
            let Some(w) = after.iter().position(|f| f.act == Act::Walk) else {
                wrong.push(format!("{what} at {k}: never walked in 30 frames: {:?}", clips_in_order(after)));
                continue;
            };
            if w > 3 {
                wrong.push(format!("{what} at {k}: walked {w} frames after it moved: {:?}", clips_in_order(after)));
            }
            if !after[w..].iter().all(|f| f.act == Act::Walk && f.clip.as_deref() == Some("walk")) {
                wrong.push(format!("{what} at {k}: left the walk: {:?}", clips_in_order(&after[w..])));
            }
            if after[(w + FADE_FRAMES + 2).min(after.len() - 1)..].iter().any(|f| f.fading) {
                wrong.push(format!("{what} at {k}: still fading {} frames into the walk", FADE_FRAMES + 2));
            }
            if let Err(e) = continuous(&frames, or) {
                wrong.push(format!("{what} at {k}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Requirement 3: a change that keeps the body still, made at any frame of a lead (the first
/// frame to the last), reverses the clip it is playing from where it is: the same clip shows,
/// its time runs back frame by frame, the lead's progress returns the way it came (over about
/// the frames it took going), and then the state it came from shows from its start (the loop
/// from its first frame, or standing). It never swaps to the partner clip (here not the
/// reverse: swapping would jump by up to `BULGE` or `DIP`). After the lead has ended, the change
/// is an ordinary entry: the other lead from its start. No frame jumps.
///
/// Each lead's length in frames (31 frames: 30 frame steps; 61: 60; 46: 45) is where it ends;
/// within two frames of that end either outcome is accepted.
#[test]
fn a_still_change_at_any_frame_of_a_lead_reverses_along_the_clip_it_plays() {
    let or = oracles(&rig());
    // (the state, its signal, lead-in, its steps, lead-out, its steps, the state's loop, standing)
    let postures = [(ASLEEP, "lie", 30usize, "getup", 60usize, "nap"), (ALERT, "rear", 30, "drop", 45, "stand")];
    let mut wrong = Vec::new();
    for (state, into, in_steps, out, out_steps, looped) in postures {
        // Into the state, changed back k frames on: the lead-in runs back to standing.
        for k in 1..=in_steps + 3 {
            let mut d = driver(&led(1));
            let mut b = Body::new();
            b.run(&mut d, 20, STILL);
            let going = b.run(&mut d, k, state);
            let back = b.run(&mut d, in_steps + 30, STILL);
            check_reversal(&format!("{into} cut at {k}"), &going, &back, (into, out, in_steps, false), k, "idle", &mut wrong);
            let mut all = going.clone();
            all.extend(back);
            if let Err(e) = continuous(&all, or) {
                wrong.push(format!("{into} cut at {k}: {e}"));
            }
        }
        // Out of the state, changed back k frames on: the lead-out runs back into the loop.
        for k in 1..=out_steps + 3 {
            let mut d = driver(&led(1));
            let mut b = Body::new();
            b.run(&mut d, 20, STILL);
            b.run(&mut d, 90, state);
            let going = b.run(&mut d, k, STILL);
            let back = b.run(&mut d, out_steps + 30, state);
            check_reversal(&format!("{out} cut at {k}"), &going, &back, (out, into, out_steps, true), k, looped, &mut wrong);
            let mut all = going.clone();
            all.extend(back);
            if let Err(e) = continuous(&all, or) {
                wrong.push(format!("{out} cut at {k}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// `going`: k frames of `clip` from its start; `back`: the frames after the change. Within the
/// clip (k + 2 < steps) it must run back, its progress going up (a lead-out run back toward the
/// loop, `up`) or down (a lead-in run back toward standing); past it (k > steps + 1) the
/// partner plays forward from its start.
fn check_reversal(what: &str, going: &[Frame], back: &[Frame], (clip, partner, steps, up): (&str, &str, usize, bool), k: usize, home: &str, wrong: &mut Vec<String>) {
    let shows = |f: &Frame, c: &str| f.clip.as_deref() == Some(c);
    if k + 2 < steps {
        if !going.iter().all(|f| shows(f, clip)) {
            wrong.push(format!("{what}: going showed {:?}", clips_in_order(going)));
            return;
        }
        let n = back.iter().take_while(|f| shows(f, clip)).count();
        let ran: Vec<f64> = std::iter::once(going.last().unwrap().at).chain(back[..n].iter().map(|f| f.at)).collect();
        if !ran.windows(2).all(|w| w[1] < w[0]) {
            wrong.push(format!("{what}: {clip}'s time did not run back: {ran:?}"));
        }
        if n + 2 < k || n > k + 1 {
            wrong.push(format!("{what}: ran back over {n} frames after {k} going"));
        }
        // Progress: down going out (1 -> 0) or up going in (0 -> 1), and the other way back.
        let leads: Vec<f64> = std::iter::once(going.last().unwrap()).chain(&back[..n]).map(|f| f.lead.unwrap_or(f64::NAN)).collect();
        if !leads.windows(2).all(|w| if up { w[1] > w[0] } else { w[1] < w[0] }) {
            wrong.push(format!("{what}: progress did not return the way it came: {leads:?}"));
        }
        if back[n..].iter().any(|f| shows(f, partner)) {
            wrong.push(format!("{what}: the partner {partner} played: {:?}", clips_in_order(back)));
        }
        match back.get(n) {
            Some(f) if shows(f, home) => {
                if home != "idle" && f.at > 1.5 * FRAME {
                    wrong.push(format!("{what}: {home} began at {} s", f.at));
                }
            }
            f => wrong.push(format!("{what}: after running back showed {:?}, not {home}", f.map(|f| &f.clip))),
        }
    } else if k > steps + 1 {
        let first = back.iter().find(|f| !shows(f, home) && f.clip.as_deref() != Some("idle"));
        if back.iter().any(|f| shows(f, clip)) || first.is_none_or(|f| !shows(f, partner) || f.at > 1.5 * FRAME) {
            wrong.push(format!("{what}: after the lead ended, {:?}", clips_in_order(back)));
        }
    }
}

/// Requirement 3: flip-flopping every frame (still / asleep, asleep / upright, upright /
/// display, from a settled state and from mid-lead) never jumps, keeps the lead's progress in
/// 0..=1, holds a mid-lead body near where it was (each frame's step undone by the next:
/// progress within three frames' share of where it began, the same clip showing), and settles
/// on the first of the pair (also the last flip's) once the flipping stops.
#[test]
fn flip_flopping_every_frame_never_jumps_and_settles() {
    let or = oracles(&rig());
    let displaying = Doing { display: true, ..STILL };
    // (what, before, the pair it flips between, what it settles on, its clip)
    let cases: [(&str, Vec<(usize, Doing)>, [Doing; 2], &str); 5] = [
        ("settled asleep, still/asleep", vec![(20, STILL), (90, ASLEEP)], [STILL, ASLEEP], "idle"),
        ("at rest, asleep/still", vec![(20, STILL)], [ASLEEP, STILL], "nap"),
        ("settled asleep, upright/asleep", vec![(20, STILL), (90, ASLEEP)], [ALERT, ASLEEP], "stand"),
        ("settled upright, display/upright", vec![(20, STILL), (90, ALERT)], [displaying, ALERT], "threat"),
        ("half up, asleep/still", vec![(20, STILL), (90, ASLEEP), (30, STILL)], [ASLEEP, STILL], "nap"),
    ];
    let mut wrong = Vec::new();
    for (what, before, pair, settles) in cases {
        let mut d = driver(&led(1));
        let mut b = Body::new();
        let mut frames = Vec::new();
        for (n, doing) in &before {
            frames.extend(b.run(&mut d, *n, *doing));
        }
        let from = frames.last().unwrap().clone();
        let flips: Vec<Frame> = (0..121).map(|i| b.step(&mut d, pair[i % 2])).collect();
        frames.extend(flips.iter().cloned());
        frames.extend(b.run(&mut d, 150, pair[0]));
        if let Err(e) = continuous(&frames, or) {
            wrong.push(format!("{what}: {e}"));
        }
        if flips.iter().any(|f| f.lead.is_some_and(|l| !(0.0..=1.0).contains(&l))) {
            wrong.push(format!("{what}: a lead's progress left 0..=1"));
        }
        if what.starts_with("half up") {
            // Mid get-up (30 of its 60 steps): each flip undoes the last.
            let l0 = from.lead.unwrap_or(f64::NAN);
            if from.clip.as_deref() != Some("getup") || !flips.iter().all(|f| f.clip.as_deref() == Some("getup") && (f.lead.unwrap_or(f64::NAN) - l0).abs() <= 3.0 / 60.0) {
                wrong.push(format!("{what}: drifted from {l0}: {:?}", flips.iter().map(|f| (f.clip.clone(), f.lead)).collect::<Vec<_>>()));
            }
        }
        let last = frames.last().unwrap();
        if last.clip.as_deref() != Some(settles) || last.fading {
            wrong.push(format!("{what}: settled on {:?} (fading {}), not {settles}", last.clip, last.fading));
        }
    }
    assert!(wrong.is_empty(), "{} cases wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Requirements 4 and 5: between lying and reared the body stands. Wherever the change comes
/// (any frame of lying down, getting up, rising, settling; settled asleep, upright or
/// displaying), the last frame of the old posture and the first of the new show bone 1 at
/// standing (0, within 0.12 rad: two frames of the fastest lead's turn, `getup` and `drop`
/// near their ends, about 0.06 rad a frame; lying is 0.7 rad and more, reared -0.5 and less),
/// and no lying clip plays after a rearing one begins (or the other way). Display
/// to asleep settles first (it is reared).
#[test]
fn lying_and_reared_meet_only_at_standing_wherever_the_change_comes() {
    let or = oracles(&rig());
    let displaying = Doing { display: true, ..STILL };
    let lying = |c: &Option<String>| matches!(c.as_deref(), Some("lie" | "getup" | "nap"));
    let reared = |c: &Option<String>| matches!(c.as_deref(), Some("rear" | "drop" | "stand" | "threat"));
    let mut cases: Vec<(String, Vec<(usize, Doing)>, Doing)> = Vec::new();
    for k in 1..=32 {
        cases.push((format!("lying down {k}, then upright"), vec![(20, STILL), (k, ASLEEP)], ALERT));
        cases.push((format!("rising {k}, then asleep"), vec![(20, STILL), (k, ALERT)], ASLEEP));
        cases.push((format!("rising {k} to display, then asleep"), vec![(20, STILL), (k, displaying)], ASLEEP));
    }
    for k in (1..=62).step_by(3) {
        cases.push((format!("getting up {k}, then upright"), vec![(20, STILL), (90, ASLEEP), (k, STILL)], ALERT));
    }
    for k in (1..=47).step_by(3) {
        cases.push((format!("settling {k}, then asleep"), vec![(20, STILL), (90, ALERT), (k, STILL)], ASLEEP));
    }
    cases.push(("asleep, then upright".into(), vec![(20, STILL), (90, ASLEEP)], ALERT));
    cases.push(("upright, then asleep".into(), vec![(20, STILL), (90, ALERT)], ASLEEP));
    cases.push(("displaying, then asleep".into(), vec![(20, STILL), (90, displaying)], ASLEEP));
    let mut wrong = Vec::new();
    for (what, before, then) in cases {
        let mut d = driver(&led(1));
        let mut b = Body::new();
        let mut frames = Vec::new();
        for (n, doing) in &before {
            frames.extend(b.run(&mut d, *n, *doing));
        }
        let at = frames.len();
        frames.extend(b.run(&mut d, 180, then));
        if let Err(e) = continuous(&frames, or) {
            wrong.push(format!("{what}: {e}"));
        }
        let to_reared = then.alert;
        let (old, new): (&dyn Fn(&Option<String>) -> bool, &dyn Fn(&Option<String>) -> bool) = if to_reared { (&lying, &reared) } else { (&reared, &lying) };
        let after = &frames[at..];
        let Some(first_new) = after.iter().position(|f| new(&f.clip)) else {
            wrong.push(format!("{what}: never reached the new posture: {:?}", clips_in_order(after)));
            continue;
        };
        if after[first_new..].iter().any(|f| old(&f.clip)) {
            wrong.push(format!("{what}: the old posture's clips came back: {:?}", clips_in_order(after)));
        }
        let last_old = frames[..at + first_new].iter().rposition(|f| old(&f.clip));
        for i in last_old.into_iter().chain([at + first_new]) {
            let a = frames[i].angle();
            if a.abs() > 0.12 {
                wrong.push(format!("{what}: frame {i} ({:?} {:?}) at {a} rad, not standing: {:?}", frames[i].act, frames[i].clip, clips_in_order(after)));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Requirement 8: every mix of asleep, moving, eating, displaying, calling and alert settles
/// (90 frames on: the leads, a join fade and the walk's fade are all well over; the howl is
/// four loops, 240 frames, so a calling body is still howling) on the first of the order
/// asleep, moving, eating, display, howl, upright, rest, showing that act's clip, not fading;
/// with and without the leads. A body first seen in the mix (still: its pace is not yet known)
/// is in the first of the order but moving.
#[test]
fn every_mix_of_the_signals_settles_on_the_first_of_the_order() {
    let mut wrong = Vec::new();
    for (label, clips) in [("plain", plain(4)), ("led", led(4))] {
        for m in 0..64u32 {
            let bit = |i: u32| m & (1 << i) != 0;
            let doing = Doing { asleep: bit(0), v: if bit(1) { PACE } else { 0.0 }, eating: bit(2), display: bit(3), calling: bit(4), alert: bit(5) };
            // Wrysk, 2026-12-07: "probably howl first": a call that comes to a standing body with
            // the display is howled before the display. A body first seen already displaying is in
            // its display, where a call is dropped.
            let want = |moving: bool, first_seen: bool| {
                if doing.asleep {
                    (Act::Asleep, "nap")
                } else if moving {
                    (Act::Walk, "walk")
                } else if doing.eating {
                    (Act::Graze, "graze")
                } else if doing.display && (first_seen || !doing.calling) {
                    (Act::Display, "threat")
                } else if doing.calling {
                    (Act::Howl, "call")
                } else if doing.alert {
                    (Act::Upright, "stand")
                } else {
                    (Act::Rest, "idle")
                }
            };
            let mut d = driver(&clips);
            let mut b = Body::new();
            b.run(&mut d, 20, STILL);
            let f = b.run(&mut d, 90, doing).pop().unwrap();
            let (act, clip) = want(bit(1), false);
            if (f.act, f.clip.as_deref(), f.fading) != (act, Some(clip), false) {
                wrong.push(format!("{label} {doing:?}: {:?} {:?} fading {}, want {act:?} {clip}", f.act, f.clip, f.fading));
            }
            if !bit(1) {
                let mut d = driver(&clips);
                let f = Body::new().run(&mut d, 90, doing).pop().unwrap();
                let (act, clip) = want(false, true);
                if (f.act, f.clip.as_deref(), f.fading) != (act, Some(clip), false) {
                    wrong.push(format!("{label} first seen {doing:?}: {:?} {:?} fading {}, want {act:?} {clip}", f.act, f.clip, f.fading));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} mixes wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Requirement 6, the sound rule tested: a call that comes while the body is howling joins that
/// howl (it neither restarts it nor lengthens it); a call after it has ended starts the next.
/// Calls coming every other frame or every fifth, for four seconds: every unbroken run of the
/// howl lasts at most its `howl_loops` loops (60 frames a loop, one frame's rounding), and its
/// clip time only ever runs forward within a run.
#[test]
fn calls_during_a_howl_join_it_and_never_restart_or_stretch_it() {
    let mut wrong = Vec::new();
    for loops in [1u32, 2] {
        for every in [2usize, 5] {
            let mut d = driver(&led(loops));
            let mut b = Body::new();
            b.run(&mut d, 20, STILL);
            let frames: Vec<Frame> = (0..240).map(|i| b.step(&mut d, Doing { calling: i % every == 0, ..STILL })).collect();
            let mut runs: Vec<Vec<&Frame>> = Vec::new();
            let mut was = false;
            for f in &frames {
                let howls = f.act == Act::Howl;
                if howls && !was {
                    runs.push(Vec::new());
                }
                if howls {
                    runs.last_mut().unwrap().push(f);
                }
                was = howls;
            }
            let what = format!("{loops} loops, a call every {every} frames");
            if runs.is_empty() {
                wrong.push(format!("{what}: never howled"));
            }
            for r in &runs {
                if r.len() > 60 * loops as usize + 1 {
                    wrong.push(format!("{what}: a howl of {} frames", r.len()));
                }
                if !r.windows(2).all(|w| w[1].at > w[0].at) {
                    wrong.push(format!("{what}: a howl restarted: {:?}", r.iter().map(|f| f.at).collect::<Vec<_>>()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Requirement 6: a call made while moving, eating or asleep is dropped, not kept: once the
/// body is still, awake and not eating (the call over), no howl plays in the next two minutes.
#[test]
fn a_call_while_moving_eating_or_asleep_is_not_howled_minutes_later() {
    for (what, busy) in [("moving", Doing { v: PACE, ..STILL }), ("eating", Doing { eating: true, ..STILL }), ("asleep", ASLEEP)] {
        let mut d = driver(&led(1));
        let mut b = Body::new();
        b.run(&mut d, 20, STILL);
        // Three calls while busy (each entering the calling set).
        for _ in 0..3 {
            b.run(&mut d, 10, Doing { calling: true, ..busy });
            b.run(&mut d, 10, busy);
        }
        let later = b.run(&mut d, 120 * 60, STILL);
        let howled = later.iter().position(|f| f.act == Act::Howl);
        assert_eq!(howled, None, "a call while {what} howled {:?} s later", howled.map(|i| i as f64 * FRAME));
    }
}

/// Requirement 6: a call arriving on the very frame the body stops (it moves no further that
/// frame, and is still and calling from then on for a controller period's half second) is a
/// still body's call: it howls. The drawn speed's smoothing still reads it as walking for a few
/// frames; the call must not be lost to that lag (it is not a call "while moving": the sim's
/// body had stopped when it called).
#[test]
fn a_call_on_the_frame_the_body_stops_is_howled() {
    let mut d = driver(&led(1));
    let mut b = Body::new();
    b.run(&mut d, 20, STILL);
    let walked = b.run(&mut d, 60, Doing { v: PACE, ..STILL });
    assert_eq!(walked.last().unwrap().act, Act::Walk, "fixture: walking");
    let mut after = b.run(&mut d, 30, Doing { calling: true, ..STILL });
    after.extend(b.run(&mut d, 120, STILL));
    assert!(after.iter().any(|f| f.act == Act::Howl), "no howl: {:?}", clips_in_order(&after));
}

/// A flyer's driver: the bending cylinder with `land` (25 frames, once: the root sinks
/// `SINK_M` and bone 1 turns `TURN`, evenly) and `drift` (60 frames, looped, from `land`'s
/// end); the beat (walk) at its own rate.
const SINK_M: f32 = 0.05;
const TURN: f32 = 0.9;
const LAND_S: f64 = 0.4;

fn landing_rig() -> Rig {
    let mut rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
    let sunk = |y: f32| -> [f32; 16] { [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -y, 0.0, 1.0] };
    let bent = |a: f32, y: f32| -> [f32; 16] {
        let mut m = turn_about_z(a, PIVOT);
        m[13] -= y;
        m
    };
    let land = (0..25).flat_map(|f| {
        let w = f as f32 / 24.0;
        [sunk(SINK_M * w), bent(TURN * w, SINK_M * w)]
    });
    rig.clips.push(Clip { name: "land".into(), fps: 60.0, frames: 25, looped: false, speed_mps: None, matrices: land.collect() });
    let drift = (0..60).flat_map(|f| [sunk(SINK_M), bent(TURN + 0.2 * (std::f32::consts::TAU * f as f32 / 60.0).sin(), SINK_M)]);
    rig.clips.push(Clip { name: "drift".into(), fps: 60.0, frames: 60, looped: true, speed_mps: None, matrices: drift.collect() });
    rig
}

/// Requirement 9 (the bellwing under the shared mechanism), from main's rule (BELLWING-PERCH):
/// the landing is "played forward on coming to rest, and backward before it does anything
/// else", every other act waiting "for the landing to run back to its start", over `land_s`
/// both ways. So a body landed k frames (progress min(k / 24, 1) of a 0.4 s landing) that
/// takes off stays at rest about min(k, 24) frames more, its landing clip's time running back
/// frame by frame from where it was (or, landed into the loop, from the landing's end), then
/// beats; back in the beat its root is where it is (no lift), whether it hung under a roof or
/// not; and no frame jumps (the oracles, with the lift's own share: it is reached as the
/// landing goes, at most 1.5 times its frame share a frame). Swept over every frame of the
/// landing, with and without the landed loop, standing and hanging.
#[test]
fn a_bellwing_landing_cut_short_anywhere_runs_back_along_its_clip() {
    let rig = landing_rig();
    let (step, widest) = oracles(&rig);
    let mut wrong = Vec::new();
    for idle in [None, Some(("drift".to_string(), 2.0))] {
        for roof in [None, Some(0.03f32)] {
            for k in 1..=30usize {
                let clips = PoseClips { walk_rate_min: 1.0, walk_rate_max: 1.0, perch: Some(PerchClips { land: "land".into(), land_s: LAND_S, idle: idle.clone() }), ..PoseClips::default() };
                let mut d = PoseDriver::with_clips(&rig, UNIT, [None, None], &clips);
                let lift = roof.map_or(0.0, |h| h / UNIT - d.landed_top().unwrap());
                let or = (step + lift.abs() * 1.5 * (FRAME / LAND_S) as f32, widest + lift.abs());
                let mut now = 0.0;
                let mut go = |d: &mut PoseDriver, frames: usize, air: bool| -> Vec<Frame> {
                    (0..frames)
                        .map(|_| {
                            now += FRAME;
                            let st = States {
                                flying: if air { HashSet::from([7]) } else { HashSet::new() },
                                hanging: match (air, roof) {
                                    (false, Some(h)) => HashMap::from([(7, h)]),
                                    _ => HashMap::new(),
                                },
                                ..States::default()
                            };
                            d.step_states(now, &[Seen { id: 7, pos: [10.0, 3.0], eating: false }], &st, &LOOK);
                            let s = d.showing(7).unwrap();
                            Frame { act: s.act, clip: s.clip.map(str::to_string), at: s.at_s, lead: s.lead, fading: s.fading, rows: d.rows(7, &LOOK).unwrap() }
                        })
                        .collect()
                };
                let mut frames = go(&mut d, 30, true);
                let landed = go(&mut d, k, false);
                let off = go(&mut d, 60, true);
                let what = format!("idle {:?} roof {roof:?} landed {k}", idle.as_ref().map(|i| &i.0));
                let rest = off.iter().take_while(|f| f.act == Act::Rest).count();
                let want = k.min(24);
                if rest + 2 < want || rest > want + 1 {
                    wrong.push(format!("{what}: held at rest {rest} frames after take-off, want about {want}"));
                }
                let ran: Vec<f64> = off[..rest].iter().map(|f| f.at).collect();
                if !off[..rest].iter().all(|f| f.clip.as_deref() == Some("land")) || !ran.windows(2).all(|w| w[1] < w[0]) {
                    wrong.push(format!("{what}: not the landing run back: {:?} {ran:?}", clips_in_order(&off[..rest])));
                }
                let last = landed.last().unwrap();
                if k < 24 && rest > 0 && !(off[0].at < last.at && off[0].at > last.at - 2.0 * FRAME) {
                    wrong.push(format!("{what}: ran back from {} s, it was at {} s", off[0].at, last.at));
                }
                if off[rest..].iter().any(|f| f.act != Act::Walk) {
                    wrong.push(format!("{what}: after running back {:?}", clips_in_order(&off[rest..])));
                }
                if let Some(f) = off[rest..].iter().find(|f| !f.fading) {
                    if f.rows[0] != IDENTITY {
                        wrong.push(format!("{what}: in the beat its root is moved: {:?}", f.rows[0]));
                    }
                }
                frames.extend(landed);
                frames.extend(off);
                if let Err(e) = continuous(&frames, or) {
                    wrong.push(format!("{what}: {e}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases wrong:\n{}", wrong.len(), wrong.join("\n"));
}
