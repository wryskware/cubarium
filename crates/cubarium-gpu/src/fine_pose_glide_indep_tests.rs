//! GLIDE-TESTS (independent pass): SKEWGAZE-GLIDE's glide in the air against the package's
//! requirement, through the driver's public interface only (`with_clips`, `step_states`,
//! `showing`, `rows`).
//!
//! The synthetic rig is the bending cylinder (0.5 m long: a body length is 4 world voxels of
//! 0.125 m) with hand-set clips turning bone 1 about the joint's +z axis:
//! - `beat` (the walk: the wing beat), 30 frames, 0.5 s, looped: 0.6 sin(2 pi w) about 0;
//! - `glide`, 120 frames, 2 s, looped: 1.2 + 0.1 sin(2 pi w), wings held well away from the
//!   beat's poses;
//! - `eat`, 60 frames, looped: -1.0 + 0.1 sin(2 pi w);
//! - `land`, 25 frames, once: the root sinks 0.05 m and bone 1 turns to 0.9, evenly.
//!
//! The lines used: sink and climb 0.5 m/s (4 world voxels a second), level from 2 body lengths
//! a second (8 world voxels a second), a level glide of 1 s and a burst of 0.5 s. Each case's
//! speeds sit well clear of a line or of its four-fifths hold, so the drawn speed's smoothing
//! (`speed_smooth_s` 0.05 s: 99% of a change within 15 frames) never decides a case; frames
//! inside a settle allowance after a change of speed are not judged.
use crate::fine_pose::{Act, PerchClips, PoseClips, PoseDriver, PoseLook, Seen, States};
use crate::frig::{Clip, IDENTITY, Rig, Rows, bending_cylinder, turn_about_z};
use std::collections::{HashMap, HashSet};

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
const LOOK: PoseLook = PoseLook { fade_s: 0.2, walk_min_bl_s: 0.1, speed_smooth_s: 0.05 };
const PIVOT: [f32; 3] = [0.25, 0.06, 0.0];
/// Frames after a change of speed before a case is judged (the smoothing's settle).
const SETTLE: usize = 15;
/// The glide clip's length (seconds) and the beat's.
const GLIDE_S: f64 = 2.0;
const BEAT_S: f64 = 0.5;

fn clip(name: &str, frames: usize, looped: bool, m: &dyn Fn(f32) -> [[f32; 16]; 2]) -> Clip {
    let n = if looped { frames } else { frames - 1 } as f32;
    Clip { name: name.into(), fps: 60.0, frames, looped, speed_mps: None, matrices: (0..frames).flat_map(|f| m(f as f32 / n)).collect() }
}

fn bend(angle: f32) -> [[f32; 16]; 2] {
    let id: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    [id, turn_about_z(angle, PIVOT)]
}

fn rig() -> Rig {
    let tau = std::f32::consts::TAU;
    let mut rig = bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
    rig.clips.push(clip("beat", 30, true, &|w| bend(0.6 * (tau * w).sin())));
    rig.clips.push(clip("glide", 120, true, &|w| bend(1.2 + 0.1 * (tau * w).sin())));
    rig.clips.push(clip("eat", 60, true, &|w| bend(-1.0 + 0.1 * (tau * w).sin())));
    let sunk = |y: f32| -> [f32; 16] { [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -y, 0.0, 1.0] };
    rig.clips.push(clip("land", 25, false, &|w| {
        let mut b = turn_about_z(0.9 * w, PIVOT);
        b[13] -= 0.05 * w;
        [sunk(0.05 * w), b]
    }));
    rig
}

/// The beat at its own rate whatever the pace (`walk_rate_min` = `walk_rate_max` = 1).
fn clips() -> PoseClips {
    PoseClips {
        walk: "beat".into(),
        eat: "eat".into(),
        walk_rate_min: 1.0,
        walk_rate_max: 1.0,
        glide: "glide".into(),
        glide_sink_m_s: 0.5,
        glide_climb_m_s: 0.5,
        glide_min_bl_s: 2.0,
        glide_level_s: 1.0,
        glide_burst_s: 0.5,
        ..PoseClips::default()
    }
}

/// The world voxels a second of each line (a body length is 4 voxels).
const SINK_VOX: f32 = 0.5 / UNIT;
const LEVEL_VOX: f32 = 2.0 * 4.0;

fn driver(clips: &PoseClips) -> PoseDriver {
    PoseDriver::with_clips(&rig(), UNIT, [None, None], clips)
}

/// What body 7 does this frame: ground speed (world voxels a second, along x), vertical speed
/// (up), in the air or not, eating, and whether its height is given.
#[derive(Clone, Copy, Debug)]
struct Go {
    vx: f32,
    vy: f32,
    air: bool,
    eating: bool,
    height: bool,
}

const fn fly(vx: f32, vy: f32) -> Go {
    Go { vx, vy, air: true, eating: false, height: true }
}

#[derive(Clone, Debug)]
struct Frame {
    act: Act,
    clip: Option<String>,
    at: f64,
    lead: Option<f64>,
    fading: bool,
    rows: Vec<Rows>,
}

/// Body 7: the frame clock and its drawn place (x, height).
struct Body {
    now: f64,
    x: f32,
    y: f32,
}

impl Body {
    fn new() -> Body {
        Body { now: 0.0, x: 10.0, y: 40.0 }
    }

    fn step(&mut self, d: &mut PoseDriver, go: Go) -> Frame {
        self.now += FRAME;
        self.x += go.vx * FRAME as f32;
        self.y += go.vy * FRAME as f32;
        let st = States {
            flying: if go.air { HashSet::from([7]) } else { HashSet::new() },
            height: if go.height { HashMap::from([(7, self.y)]) } else { HashMap::new() },
            ..States::default()
        };
        d.step_states(self.now, &[Seen { id: 7, pos: [self.x, 3.0], eating: go.eating }], &st, &LOOK);
        let s = d.showing(7).expect("body 7 is seen");
        Frame { act: s.act, clip: s.clip.map(str::to_string), at: s.at_s, lead: s.lead, fading: s.fading, rows: d.rows(7, &LOOK).unwrap() }
    }

    fn run(&mut self, d: &mut PoseDriver, frames: usize, go: Go) -> Vec<Frame> {
        (0..frames).map(|_| self.step(d, go)).collect()
    }
}

fn gap(a: &[Rows], b: &[Rows]) -> f32 {
    a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
}

fn acts(frames: &[Frame]) -> Vec<(Act, usize)> {
    let mut out: Vec<(Act, usize)> = Vec::new();
    for f in frames {
        match out.last_mut() {
            Some((a, n)) if *a == f.act => *n += 1,
            _ => out.push((f.act, 1)),
        }
    }
    out
}

/// The continuity oracles from the named clips themselves (never the driver's output):
/// `step`, the largest change of a row entry between neighbouring frames of any of them;
/// `widest`, the largest spread of a row entry over all their poses and the rest pose.
fn oracles(rig: &Rig, names: &[&str]) -> (f32, f32) {
    let mut step = 0.0f32;
    let mut lo = [[[f32::INFINITY; 4]; 3]; 2];
    let mut hi = [[[f32::NEG_INFINITY; 4]; 3]; 2];
    let mut poses = vec![vec![IDENTITY; 2]];
    for name in names {
        let c = rig.clip(name).unwrap();
        let p: Vec<Vec<Rows>> = (0..c.frames).map(|f| c.rows_at(f as f64 / f64::from(c.fps), 2, UNIT)).collect();
        for w in p.windows(2) {
            step = step.max(gap(&w[0], &w[1]));
        }
        if c.looped {
            step = step.max(gap(p.last().unwrap(), &p[0]));
        }
        poses.extend(p);
    }
    for p in &poses {
        for b in 0..2 {
            for r in 0..3 {
                for c in 0..4 {
                    lo[b][r][c] = lo[b][r][c].min(p[b][r][c]);
                    hi[b][r][c] = hi[b][r][c].max(p[b][r][c]);
                }
            }
        }
    }
    let widest = (0..2).flat_map(|b| (0..3).flat_map(move |r| (0..4).map(move |c| (b, r, c)))).map(|(b, r, c)| hi[b][r][c] - lo[b][r][c]).fold(0.0, f32::max);
    (step, widest)
}

/// A frame not fading (nor the one before) moves a row entry by at most one clip step; a
/// fading one by at most that plus a fade's share of the widest spread (the smoothstep weight
/// moves at most 1.5 times its frame share; the driver's fade is no steeper than that).
fn continuous(frames: &[Frame], (step, widest): (f32, f32)) -> Result<(), String> {
    let faded = step + 1.5 * widest * (FRAME / LOOK.fade_s) as f32;
    for (i, w) in frames.windows(2).enumerate() {
        let g = gap(&w[0].rows, &w[1].rows);
        let still = !w[0].fading && !w[1].fading;
        let bound = if still { step * 1.01 + 1e-5 } else { faded };
        if g > bound {
            return Err(format!("frame {}: moved {g} (bound {bound}) {:?} {:?} -> {:?} {:?}", i + 1, w[0].act, w[0].clip, w[1].act, w[1].clip));
        }
    }
    Ok(())
}

/// Requirement, the lines: in the air it glides sinking at or above the sink line (hovering
/// or not), beats climbing at or above the climb line (however fast), and level glides at or
/// above `glide_min_bl_s` body lengths a second, else beats; on the ground nothing glides.
/// The units are the requirement's: heights in world voxels (0.125 m), lines in metres a
/// second and body lengths a second, so a speed over a line only when misread (3 voxels a
/// second is 0.375 m/s; 6 voxels a second is 1.5 lengths a second) does not glide. Gliding,
/// the pose is the glide clip's at the time shown, and that time runs at the clip's own rate
/// (1 s a second) while the beat would run at 3 or 0.25 times its own (its rate here follows
/// the pace within 0.25..4).
#[test]
fn in_the_air_it_glides_sinking_or_level_at_speed_and_beats_climbing_or_slow() {
    let paced = PoseClips { walk_rate_min: 0.25, walk_rate_max: 4.0, ..clips() };
    let ground = |vx: f32, vy: f32| Go { air: false, ..fly(vx, vy) };
    let cases: [(&str, Go, Act, &str); 9] = [
        ("sinking 1.5 x the line, hovering", fly(0.0, -1.5 * SINK_VOX), Act::Glide, "glide"),
        ("sinking 0.375 m/s (3 voxels/s), hovering", fly(0.0, -3.0), Act::Walk, "beat"),
        ("climbing 1.5 x the line, fast", fly(1.5 * LEVEL_VOX, 1.5 * SINK_VOX), Act::Walk, "beat"),
        ("climbing 0.375 m/s, fast", fly(1.5 * LEVEL_VOX, 3.0), Act::Glide, "glide"),
        ("level at 1.5 x the speed line", fly(1.5 * LEVEL_VOX, 0.0), Act::Glide, "glide"),
        ("level at 1.5 lengths/s (6 voxels/s)", fly(6.0, 0.0), Act::Walk, "beat"),
        ("level, slow", fly(1.0, 0.0), Act::Walk, "beat"),
        ("on the ground, fast and sinking", ground(1.5 * LEVEL_VOX, -1.5 * SINK_VOX), Act::Walk, "beat"),
        ("on the ground, still and sinking", ground(0.0, -1.5 * SINK_VOX), Act::Rest, ""),
    ];
    let glide = rig().clip("glide").unwrap().clone();
    let mut wrong = Vec::new();
    for (what, go, want, want_clip) in cases {
        let mut d = driver(&paced);
        // Judged before the level glide's 1 s could end.
        let frames = Body::new().run(&mut d, 55, go);
        let judged = &frames[SETTLE..];
        if let Some(f) = judged.iter().find(|f| f.act != want || f.clip.as_deref().unwrap_or("") != want_clip) {
            wrong.push(format!("{what}: {:?} {:?}, want {want:?} {want_clip:?} ({:?})", f.act, f.clip, acts(&frames)));
            continue;
        }
        if want == Act::Glide {
            for w in judged.windows(2) {
                let ran = (w[1].at - w[0].at).rem_euclid(GLIDE_S);
                if (ran - FRAME).abs() > 1e-6 {
                    wrong.push(format!("{what}: the glide clip ran {ran} s in a frame, want {FRAME}"));
                    break;
                }
            }
            if let Some(f) = judged.iter().find(|f| !f.fading) {
                let own = glide.rows_at(f.at, 2, UNIT);
                if gap(&f.rows, &own) > 1e-5 {
                    wrong.push(format!("{what}: gliding, the pose is not the glide clip's at {} s", f.at));
                }
            } else {
                wrong.push(format!("{what}: still fading after {} frames", judged.len() + SETTLE));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cases wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Requirement, the level glide: level and fast it glides `glide_level_s` (1 s, 60 frames)
/// from the level glide's start, then beats `glide_burst_s` (0.5 s, 30 frames), then glides
/// again, over and over (each run within 2 frames). With `glide_level_s` 0 it never glides
/// level, yet still glides sinking.
#[test]
fn a_level_glide_lasts_its_seconds_then_beats_its_burst_then_glides_again() {
    let mut d = driver(&clips());
    let frames = Body::new().run(&mut d, 300, fly(1.5 * LEVEL_VOX, 0.0));
    let runs = acts(&frames);
    assert!(runs.len() >= 6 && runs[0].0 == Act::Walk && runs[0].1 < 10, "fixture: a few frames of beat before its speed is read: {runs:?}");
    let want = [(Act::Glide, 60), (Act::Walk, 30), (Act::Glide, 60), (Act::Walk, 30), (Act::Glide, 60)];
    for (k, (act, n)) in want.iter().enumerate() {
        let (got, len) = runs[k + 1];
        assert!(got == *act && len.abs_diff(*n) <= 2, "run {}: {got:?} for {len} frames, want {act:?} for about {n}: {runs:?}", k + 1);
    }

    let mut d = driver(&PoseClips { glide_level_s: 0.0, ..clips() });
    let mut b = Body::new();
    let level = b.run(&mut d, 180, fly(1.5 * LEVEL_VOX, 0.0));
    assert!(level.iter().all(|f| f.act == Act::Walk), "glide_level_s 0: it glided level: {:?}", acts(&level));
    let sink = b.run(&mut d, 60, fly(1.5 * LEVEL_VOX, -1.5 * SINK_VOX));
    assert!(sink[SETTLE..].iter().all(|f| f.act == Act::Glide), "glide_level_s 0: sinking, it does not glide: {:?}", acts(&sink));
}

/// Requirement (the decision): a body that sinks for longer than a level glide and its burst
/// (2.2 s, at speed) glides the whole way down (no burst while sinking), and once level gets
/// a full `glide_level_s` of level glide from there: the time spent sinking does not count.
/// It glides on for 60 frames after levelling out, plus the few the smoothed sink takes to
/// fall under its hold (about 3), then beats its burst (about 30).
#[test]
fn a_body_that_sinks_then_levels_out_gets_a_full_level_glide() {
    let mut d = driver(&clips());
    let mut b = Body::new();
    let down = b.run(&mut d, 132, fly(1.5 * LEVEL_VOX, -2.0 * SINK_VOX));
    assert!(down[SETTLE..].iter().all(|f| f.act == Act::Glide), "sinking at speed, it did not glide all the way: {:?}", acts(&down));
    let level = b.run(&mut d, 120, fly(1.5 * LEVEL_VOX, 0.0));
    let runs = acts(&level);
    assert!(runs.len() >= 2 && runs[0].0 == Act::Glide && (58..=68).contains(&runs[0].1), "levelled out: glided {:?}, want about 63 frames: {runs:?}", runs[0]);
    assert!(runs[1].0 == Act::Walk && runs[1].1.abs_diff(30) <= 3, "then the burst: {runs:?}");
}

/// Requirement, the hold: each line is left only past `RUN_HOLD` (0.8) of it, so a speed at
/// 0.9 of a line keeps what the body was doing (a glide stays a glide; a beat stays a beat)
/// and one at 0.7 of it changes. Sink and speed lines are left below 0.8 of them; the climb's
/// (which makes it beat) below 0.8 of it too. The level glide is set long here (10 s) so its
/// burst does not intrude.
#[test]
fn each_line_is_left_only_below_four_fifths_of_it() {
    let long = PoseClips { glide_level_s: 10.0, ..clips() };
    let all = |fs: &[Frame], a: Act| fs.iter().all(|f| f.act == a);
    let mut wrong = Vec::new();

    // Sink, hovering (too slow to glide level).
    let mut d = driver(&long);
    let mut b = Body::new();
    let entered = b.run(&mut d, 30, fly(0.0, -1.5 * SINK_VOX));
    let held = b.run(&mut d, 60, fly(0.0, -0.9 * SINK_VOX));
    let left = b.run(&mut d, 30, fly(0.0, -0.7 * SINK_VOX));
    if !all(&entered[SETTLE..], Act::Glide) || !all(&held, Act::Glide) || !all(&left[SETTLE..], Act::Walk) {
        wrong.push(format!("sink 1.5 / 0.9 / 0.7 of the line: {:?} / {:?} / {:?}, want glide / glide / beat", acts(&entered), acts(&held), acts(&left)));
    }
    let mut d = driver(&long);
    let fresh = Body::new().run(&mut d, 60, fly(0.0, -0.9 * SINK_VOX));
    if !all(&fresh, Act::Walk) {
        wrong.push(format!("sink 0.9 of the line from the start: {:?}, want beat", acts(&fresh)));
    }

    // Ground speed, level.
    let mut d = driver(&long);
    let mut b = Body::new();
    let entered = b.run(&mut d, 30, fly(1.5 * LEVEL_VOX, 0.0));
    let held = b.run(&mut d, 30, fly(0.9 * LEVEL_VOX, 0.0));
    let left = b.run(&mut d, 30, fly(0.7 * LEVEL_VOX, 0.0));
    if !all(&entered[SETTLE..], Act::Glide) || !all(&held, Act::Glide) || !all(&left[SETTLE..], Act::Walk) {
        wrong.push(format!("level 1.5 / 0.9 / 0.7 of the speed line: {:?} / {:?} / {:?}, want glide / glide / beat", acts(&entered), acts(&held), acts(&left)));
    }
    let mut d = driver(&long);
    let fresh = Body::new().run(&mut d, 60, fly(0.9 * LEVEL_VOX, 0.0));
    if !all(&fresh, Act::Walk) {
        wrong.push(format!("level 0.9 of the speed line from the start: {:?}, want beat", acts(&fresh)));
    }

    // Climb, at speed (the climb line is in m/s as the sink's: 4 voxels a second).
    let mut d = driver(&long);
    let mut b = Body::new();
    let entered = b.run(&mut d, 30, fly(1.5 * LEVEL_VOX, 1.5 * SINK_VOX));
    let held = b.run(&mut d, 30, fly(1.5 * LEVEL_VOX, 0.9 * SINK_VOX));
    let left = b.run(&mut d, 30, fly(1.5 * LEVEL_VOX, 0.7 * SINK_VOX));
    if !all(&entered[SETTLE..], Act::Walk) || !all(&held, Act::Walk) || !all(&left[SETTLE..], Act::Glide) {
        wrong.push(format!("climb 1.5 / 0.9 / 0.7 of the line at speed: {:?} / {:?} / {:?}, want beat / beat / glide", acts(&entered), acts(&held), acts(&left)));
    }
    let mut d = driver(&long);
    let fresh = Body::new().run(&mut d, 60, fly(1.5 * LEVEL_VOX, 0.9 * SINK_VOX));
    if !all(&fresh[SETTLE..], Act::Glide) {
        wrong.push(format!("climb 0.9 of the line at speed from the start: {:?}, want glide", acts(&fresh)));
    }
    assert!(wrong.is_empty(), "{} cases wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// Requirement: eating in the air plays the eat clip over gliding, sinking or level at speed.
#[test]
fn eating_in_the_air_plays_the_eat_clip_over_the_glide() {
    for (what, go) in [("sinking", fly(0.0, -1.5 * SINK_VOX)), ("level at speed", fly(1.5 * LEVEL_VOX, 0.0))] {
        let mut d = driver(&clips());
        let frames = Body::new().run(&mut d, 50, Go { eating: true, ..go });
        assert!(
            frames[SETTLE..].iter().all(|f| f.act == Act::Graze && f.clip.as_deref() == Some("eat")),
            "eating in the air, {what}: {:?}",
            acts(&frames)
        );
    }
}

/// Requirement: the vertical speed is read from the given height alone. A sinking body whose
/// height stops being given has no vertical speed from that frame (hovering, it beats; it
/// does not glide on a speed it last had). A jump of more than a body length (4 voxels) in one
/// frame is a placement, not a sink: a hovering body dropped 4.5 voxels keeps beating; one
/// dropped 3.5 voxels in a frame (210 voxels a second) has sunk, and glides.
#[test]
fn the_vertical_speed_comes_from_the_given_height_and_a_placement_is_not_a_sink() {
    let mut d = driver(&clips());
    let mut b = Body::new();
    let sinking = b.run(&mut d, 30, fly(0.0, -1.5 * SINK_VOX));
    assert!(sinking[SETTLE..].iter().all(|f| f.act == Act::Glide), "fixture: sinking, it glides: {:?}", acts(&sinking));
    let unknown = b.run(&mut d, 60, Go { height: false, ..fly(0.0, -1.5 * SINK_VOX) });
    assert!(unknown[2..].iter().all(|f| f.act == Act::Walk), "no height given: it still glides: {:?}", acts(&unknown));

    for (drop, glides) in [(4.5f32, false), (3.5, true)] {
        let mut d = driver(&clips());
        let mut b = Body::new();
        let steady = b.run(&mut d, 30, fly(0.0, 0.0));
        assert!(steady.iter().all(|f| f.act == Act::Walk), "fixture: hovering, it beats");
        b.y -= drop;
        let after = b.run(&mut d, 30, fly(0.0, 0.0));
        let glided = after.iter().any(|f| f.act == Act::Glide);
        assert_eq!(glided, glides, "dropped {drop} voxels in one frame (a body length is 4): {:?}", acts(&after));
    }
}

/// Requirement: changes between the beat and the glide cross-fade: over a flight that changes
/// between them many times (hovering, sinking, level glides and bursts, climbing, sinking
/// again) no frame moves a row entry by more than the continuity oracles allow, each change
/// starts a fade, and the glide and the beat really differ (a snap between them would break
/// the bound).
#[test]
fn changes_between_the_beat_and_the_glide_cross_fade_without_a_jump() {
    let r = rig();
    let or = oracles(&r, &["beat", "glide"]);
    let mut d = driver(&clips());
    let mut b = Body::new();
    let mut frames = b.run(&mut d, 30, fly(1.0, 0.0));
    frames.extend(b.run(&mut d, 60, fly(1.0, -1.5 * SINK_VOX)));
    frames.extend(b.run(&mut d, 200, fly(1.5 * LEVEL_VOX, 0.0)));
    frames.extend(b.run(&mut d, 40, fly(1.5 * LEVEL_VOX, 1.5 * SINK_VOX)));
    frames.extend(b.run(&mut d, 40, fly(1.0, -1.5 * SINK_VOX)));
    let changes: Vec<usize> = (1..frames.len()).filter(|&i| frames[i].act != frames[i - 1].act).collect();
    assert!(changes.len() >= 6, "fixture: changes between beat and glide: {:?}", acts(&frames));
    for &i in &changes {
        assert!(frames[i].fading, "frame {i}: {:?} -> {:?} with no fade", frames[i - 1].act, frames[i].act);
    }
    let apart = gap(&r.clip("beat").unwrap().rows_at(0.0, 2, UNIT), &r.clip("glide").unwrap().rows_at(0.0, 2, UNIT));
    let bound = or.0 + 1.5 * or.1 * (FRAME / LOOK.fade_s) as f32;
    assert!(apart > bound, "fixture: a snap from beat to glide ({apart}) would break the bound ({bound})");
    if let Err(e) = continuous(&frames, or) {
        panic!("{e}");
    }
}

/// Requirement: a gliding body coming to rest (a `PerchClips` landing) lands as a flapping one
/// does: at rest it plays the landing clip, its lead running 0 to 1 over `land_s` frame for
/// frame as a body that was beating, its pose fading in from the glide with no jump, and
/// landed it holds the landing's end exactly as the flapping one does.
#[test]
fn a_gliding_body_coming_to_rest_lands_as_a_flapping_one_does() {
    let r = rig();
    let perch = PoseClips { perch: Some(PerchClips { land: "land".into(), land_s: 0.4, idle: None }), ..clips() };
    let still = Go { air: false, ..fly(0.0, 0.0) };
    let mut landings = Vec::new();
    for (what, sink) in [("gliding", -1.5 * SINK_VOX), ("beating", 0.0)] {
        let mut d = driver(&perch);
        let mut b = Body::new();
        let mut frames = b.run(&mut d, 60, fly(0.0, sink));
        let want = if sink < 0.0 { Act::Glide } else { Act::Walk };
        assert_eq!(frames.last().unwrap().act, want, "fixture: {what} before it lands");
        let down = b.run(&mut d, 40, still);
        assert!(down.iter().all(|f| f.act == Act::Rest && f.clip.as_deref() == Some("land")), "{what}, landing: {:?}", acts(&down));
        assert!(down[0].fading, "{what}: the landing does not fade in");
        frames.extend(down.iter().cloned());
        if let Err(e) = continuous(&frames, oracles(&r, &["beat", "glide", "land"])) {
            panic!("{what}, coming to rest: {e}");
        }
        landings.push(down);
    }
    let (glided, flapped) = (&landings[0], &landings[1]);
    for (i, (g, f)) in glided.iter().zip(flapped).enumerate() {
        assert!(g.lead.is_some_and(|l| (l - f.lead.unwrap()).abs() < 1e-9), "landing frame {i}: lead {:?} gliding, {:?} beating", g.lead, f.lead);
    }
    assert!(glided[0].lead.unwrap() < 0.1 && glided[30].lead == Some(1.0), "the landing runs 0 to 1 over 0.4 s: {:?} .. {:?}", glided[0].lead, glided[30].lead);
    assert!(gap(&glided[39].rows, &flapped[39].rows) < 1e-6, "landed from a glide, it does not hold the landing's end");
}

/// Requirement: a rig whose entry names no glide clip, or one the rig lacks, beats in the air
/// exactly as before: over a flight that would glide (sinking, level at speed for 3 s,
/// climbing, eating aloft, then at rest), every frame's rows are bit for bit those of a driver
/// built without the glide's fields and given no heights (the look before heights existed),
/// and in the air it shows only the beat (or the eat clip, eating).
#[test]
fn without_a_glide_clip_the_air_is_the_beat_exactly_as_before() {
    let before = PoseClips { walk: "beat".into(), eat: "eat".into(), walk_rate_min: 1.0, walk_rate_max: 1.0, ..PoseClips::default() };
    let plan: [(usize, Go); 6] = [
        (30, fly(1.0, 0.0)),
        (60, fly(1.0, -1.5 * SINK_VOX)),
        (180, fly(1.5 * LEVEL_VOX, 0.0)),
        (30, fly(1.5 * LEVEL_VOX, 1.5 * SINK_VOX)),
        (30, Go { eating: true, ..fly(0.0, -1.5 * SINK_VOX) }),
        (30, Go { air: false, ..fly(0.0, 0.0) }),
    ];
    let flight = |clips: &PoseClips, heights: bool| -> Vec<Frame> {
        let mut d = driver(clips);
        let mut b = Body::new();
        plan.iter().flat_map(|&(n, go)| b.run(&mut d, n, Go { height: heights, ..go })).collect()
    };
    let base = flight(&before, false);
    let air = 30 + 60 + 180 + 30 + 30;
    assert!(
        base[..air].iter().all(|f| (f.act == Act::Walk && f.clip.as_deref() == Some("beat")) || (f.act == Act::Graze && f.clip.as_deref() == Some("eat"))),
        "before: {:?}",
        acts(&base)
    );
    for (what, glide) in [("no glide named", ""), ("a glide the rig lacks", "soar")] {
        let got = flight(&PoseClips { glide: glide.into(), ..clips() }, true);
        for (i, (g, w)) in got.iter().zip(&base).enumerate() {
            assert!(g.act == w.act && g.rows == w.rows, "{what}: frame {i} is {:?} {:?}, before {:?} {:?}", g.act, g.clip, w.act, w.clip);
        }
    }
}

/// Requirement: the beat's phase keeps running while it glides, so beating again does not
/// restart it (in step with every other bird). With the beat at its own rate (1 s a second),
/// the beat's time when it beats again is its time when it stopped plus the seconds between,
/// modulo the beat's 0.5 s: neither held over the glide nor restarted.
#[test]
fn the_beat_keeps_its_phase_while_it_glides() {
    let mut d = driver(&clips());
    let mut b = Body::new();
    let mut frames = b.run(&mut d, 30, fly(1.0, 0.0));
    frames.extend(b.run(&mut d, 47, fly(1.0, -1.5 * SINK_VOX)));
    frames.extend(b.run(&mut d, 40, fly(1.0, 1.5 * SINK_VOX)));
    let stop = frames.iter().position(|f| f.act == Act::Glide).expect("fixture: it glides") - 1;
    let again = stop + 1 + frames[stop + 1..].iter().position(|f| f.act == Act::Walk).expect("fixture: it beats again");
    assert!(again - stop > 35, "fixture: a glide of {} frames", again - stop);
    assert_eq!(frames[again].clip.as_deref(), Some("beat"));
    let between = (again - stop) as f64 * FRAME;
    let off = (frames[again].at - frames[stop].at - between).rem_euclid(BEAT_S);
    assert!(off.min(BEAT_S - off) < 1e-6, "the beat's time went {} -> {} over {between} s of glide: {off} s out of phase", frames[stop].at, frames[again].at);
}
