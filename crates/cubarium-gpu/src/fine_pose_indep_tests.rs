//! VEILHOUND-FINE-TESTS (independent pass): the pose driver's new looping clips (run, asleep,
//! upright, a played rest) against the package's requirements, through the driver's public
//! interface only (`with_clips`, `step_states`, `act`, `rows`).
//!
//! The synthetic rig's clips move only bone 1, by a translation (rotation the identity), so a
//! pose reads back plainly from its rows (world voxels of 0.125 m):
//! - `walk` and `run` are clocks: bone 1 goes once round a circle of one voxel's radius in x and
//!   y each cycle (`walk` 1 s, `run` 0.5 s), z 0; the angle round the circle is the gait phase.
//! - `graze`, `nap`, `stand` and `idle` each hold one pose: bone 1 at z +2, -2, +4 and -4
//!   voxels.
//!
//! The rig is 0.5 m long: a body length is 4 world voxels. Every expectation comes from the
//! requirement and these hand-made clips, not from the driver's output.
use crate::fine_pose::{Act, PoseClips, PoseDriver, PoseLook, Seen, States};
use crate::frig::{Clip, Rig, Rows, bending_cylinder};

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
const TAU: f64 = std::f64::consts::TAU;

/// The z (world voxels) bone 1 sits at in each held clip.
const Z_GRAZE: f32 = 2.0;
const Z_NAP: f32 = -2.0;
const Z_STAND: f32 = 4.0;
const Z_IDLE: f32 = -4.0;

fn id16(t: [f32; 3]) -> [f32; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0]
}

/// A two-bone clip at 60 frames a second whose bone 1 sits at `at(s)` (metres) at share `s`
/// of the clip.
fn clip(name: &str, frames: usize, speed_mps: Option<f32>, at: &dyn Fn(f32) -> [f32; 3]) -> Clip {
    Clip {
        name: name.into(),
        fps: 60.0,
        frames,
        looped: true,
        speed_mps,
        matrices: (0..frames).flat_map(|f| [id16([0.0; 3]), id16(at(f as f32 / frames as f32))]).collect(),
    }
}

fn circle(s: f32) -> [f32; 3] {
    let a = std::f32::consts::TAU * s;
    [UNIT * a.sin(), UNIT * a.cos(), 0.0]
}

/// The rig: walk carries it 0.5 m a clip second (a body length, 4 voxels a second), run 1.5 m
/// (12 voxels a second).
fn rig() -> Rig {
    let mut r = bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
    let held = |name: &str, z: f32| clip(name, 4, None, &move |_| [0.0, 0.0, z * UNIT]);
    r.clips = vec![
        clip("walk", 60, Some(0.5), &circle),
        clip("run", 30, Some(1.5), &circle),
        held("graze", Z_GRAZE),
        held("nap", Z_NAP),
        held("stand", Z_STAND),
        held("idle", Z_IDLE),
    ];
    r
}

/// Every new clip named; running from 2 body lengths a second (8 voxels a second).
fn named() -> PoseClips {
    PoseClips {
        walk: "walk".into(),
        eat: "graze".into(),
        rest: Some(("idle".into(), 0.0)),
        run: "run".into(),
        run_min_bl_s: 2.0,
        asleep: "nap".into(),
        upright: "stand".into(),
        ..PoseClips::default()
    }
}

fn look(fade_s: f64) -> PoseLook {
    PoseLook { fade_s, walk_min_bl_s: 0.1, speed_smooth_s: 0.05 }
}

/// Bone 1's translation, world voxels.
fn t1(rows: &[Rows]) -> [f32; 3] {
    [rows[1][0][3], rows[1][1][3], rows[1][2][3]]
}

/// The gait phase a clock pose shows, 0..1.
fn phase(rows: &[Rows]) -> f64 {
    let t = t1(rows);
    (f64::from(t[0]).atan2(f64::from(t[1])) / TAU).rem_euclid(1.0)
}

/// One body: its x (world voxels) and the frame clock; each `step` moves it `v` voxels a second.
struct Body {
    id: u64,
    now: f64,
    x: f32,
}

impl Body {
    fn new(id: u64) -> Body {
        Body { id, now: 0.0, x: 20.0 }
    }

    fn step(&mut self, d: &mut PoseDriver, look: &PoseLook, v: f32, eating: bool, asleep: bool, alert: bool) {
        self.now += FRAME;
        self.x += v * FRAME as f32;
        let mut st = States::default();
        if asleep {
            st.asleep.insert(self.id);
        }
        if alert {
            st.alert.insert(self.id);
        }
        d.step_states(self.now, &[Seen { id: self.id, pos: [self.x, 3.0], eating }], &st, look);
    }
}

/// Requirement 1's priority over every mix of moving (still, a walk's half body length a
/// second, a run's three), eating, asleep and alert: asleep beats everything; moving walks or
/// runs and is never upright; else eating grazes; else alert stands upright; else it rests. The
/// settled pose is that clip's own (its z, or on the clock's circle). A still body shows its
/// act from the first frame it is seen.
#[test]
fn every_mix_of_states_picks_its_clip_by_the_required_priority() {
    let l = look(0.25);
    let mut wrong = Vec::new();
    for v in [0.0f32, 2.0, 12.0] {
        for bits in 0..8u8 {
            let (eating, asleep, alert) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let want = if asleep {
                Act::Asleep
            } else if v >= 12.0 {
                Act::Run
            } else if v > 0.0 {
                Act::Walk
            } else if eating {
                Act::Graze
            } else if alert {
                Act::Upright
            } else {
                Act::Rest
            };
            let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &named());
            let mut b = Body::new(7);
            b.step(&mut d, &l, v, eating, asleep, alert);
            if v == 0.0 && d.act(7) != Some((want, false)) {
                wrong.push(format!("v {v} eating {eating} asleep {asleep} alert {alert}: first frame {:?}, want {want:?}", d.act(7)));
            }
            for _ in 0..90 {
                b.step(&mut d, &l, v, eating, asleep, alert);
            }
            let got = d.act(7);
            let t = t1(&d.rows(7, &l).unwrap());
            let pose_ok = match want {
                Act::Asleep => (t[2] - Z_NAP).abs() < 1e-4,
                Act::Graze => (t[2] - Z_GRAZE).abs() < 1e-4,
                Act::Upright => (t[2] - Z_STAND).abs() < 1e-4,
                Act::Rest => (t[2] - Z_IDLE).abs() < 1e-4,
                Act::Walk | Act::Run => t[2].abs() < 1e-4 && ((t[0] * t[0] + t[1] * t[1]).sqrt() - 1.0).abs() < 0.01,
            };
            if got != Some((want, false)) || !pose_ok {
                wrong.push(format!("v {v} eating {eating} asleep {asleep} alert {alert}: {got:?} at {t:?}, want {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Requirement 1's cross-fade: rest, then alert (upright), then asleep. Before each change the
/// pose is the old clip's; for about the fade's length after it, strictly between the two
/// clips' poses and moving toward the new one; after it, the new clip's own.
#[test]
fn a_change_into_upright_and_into_sleep_cross_fades_over_the_fade_time() {
    let fade = 0.25;
    let l = look(fade);
    let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &named());
    let mut b = Body::new(7);
    let z = |d: &PoseDriver| t1(&d.rows(7, &l).unwrap())[2];
    for _ in 0..60 {
        b.step(&mut d, &l, 0.0, false, false, false);
    }
    assert!((z(&d) - Z_IDLE).abs() < 1e-5, "at rest: {}", z(&d));
    for (from, to, asleep, alert) in [(Z_IDLE, Z_STAND, false, true), (Z_STAND, Z_NAP, true, true)] {
        let (lo, hi) = (from.min(to), from.max(to));
        let mut between = 0;
        let mut last = from;
        for f in 0..60 {
            b.step(&mut d, &l, 0.0, false, asleep, alert);
            let now = z(&d);
            let t_since = f as f64 * FRAME;
            if now > lo + 1e-4 && now < hi - 1e-4 {
                between += 1;
                assert!((now - last) * (to - from) >= 0.0, "{from} -> {to}: frame {f} moved away from the new pose ({last} then {now})");
            } else if t_since > fade + 1.5 * FRAME {
                assert!((now - to).abs() < 1e-4, "{from} -> {to}: frame {f} after the fade is {now}, not the new clip's {to}");
            } else {
                assert!((now - from).abs() < 1e-4 || (now - to).abs() < 1e-4, "{from} -> {to}: frame {f} at {now}, outside both poses");
            }
            last = now;
        }
        let frames = fade / FRAME;
        assert!((between as f64 - frames).abs() <= 1.5, "{from} -> {to}: {between} frames between the poses, the fade is {frames}: it snapped or dragged");
        assert!((z(&d) - to).abs() < 1e-5);
    }
}

/// Requirement 2's hysteresis under a jittery pace (each frame's step alternating): after a
/// run, a pace hovering between 0.82 and 0.98 of the run line keeps running with no change at
/// all; a pace hovering round 0.8 of it changes at most once; a walk hovering just over the line
/// changes at most once.
#[test]
fn a_pace_hovering_near_the_run_line_does_not_flicker_between_walk_and_run() {
    let l = look(0.25);
    let line = 8.0f32; // 2 body lengths of 4 voxels a second.
    let changes = |lead: f32, lo: f32, hi: f32| -> (usize, Act) {
        let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &named());
        let mut b = Body::new(7);
        for _ in 0..60 {
            b.step(&mut d, &l, lead, false, false, false);
        }
        let mut was = d.act(7).unwrap().0;
        let mut n = 0;
        for f in 0..180 {
            b.step(&mut d, &l, if f % 2 == 0 { lo * line } else { hi * line }, false, false, false);
            let now = d.act(7).unwrap().0;
            assert!(matches!(now, Act::Walk | Act::Run), "frame {f}: {now:?} while moving");
            n += usize::from(now != was);
            was = now;
        }
        (n, was)
    };
    assert_eq!(changes(12.0, 0.82, 0.98), (0, Act::Run), "running, then under the line but over 0.8 of it");
    let (n, _) = changes(12.0, 0.76, 0.84);
    assert!(n <= 1, "running, then round 0.8 of the line: {n} changes");
    let (n, end) = changes(4.0, 0.95, 1.15);
    assert!(n <= 1, "walking, then round the line: {n} changes, ending {end:?}");
}

/// Bodies of several ids (each its own walk phase) walk, speed up past the run line, and slow
/// back to a walk; `run` and `walk` have different cycles (0.5 s and 1 s). Returns, per id,
/// every frame's act and rows.
fn walk_run_walk(fade_s: f64) -> Vec<Vec<(Act, Vec<Rows>)>> {
    let l = look(fade_s);
    (1..=6u64)
        .map(|id| {
            let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &named());
            let mut b = Body::new(id);
            let mut out = Vec::new();
            for (frames, v) in [(61, 4.0f32), (70, 12.0), (70, 4.0)] {
                for _ in 0..frames {
                    b.step(&mut d, &l, v, false, false, false);
                    out.push((d.act(id).unwrap().0, d.rows(id, &l).unwrap()));
                }
            }
            out
        })
        .collect()
}

/// Requirement 2's gait phase (my reading of a sound requirement): a change between walk and
/// run keeps the share of the stride the feet are at, so the new clip's phase continues
/// forward from the old clip's, by no more than the frames' own advance; never backward, never
/// a jump. With a fade shorter than a frame, the frame before the change shows the walk's (or
/// run's) own phase and the frame after it the new clip's own. Each frame advances at most
/// 0.05 of a cycle here (the walk at 8 voxels a second: 2 cycles a second; the run at 12: 2
/// cycles a second of its 0.5 s), so two frames move it at most 0.1 (0.12 with slack).
#[test]
fn a_change_between_walk_and_run_keeps_the_gait_phase_going_forward() {
    let mut seen = 0;
    for (id, frames) in walk_run_walk(1e-3).iter().enumerate() {
        for k in 1..frames.len() - 1 {
            let (was, now) = (frames[k - 1].0, frames[k].0);
            if was == now || !matches!(was, Act::Walk | Act::Run) || !matches!(now, Act::Walk | Act::Run) {
                continue;
            }
            assert_eq!(frames[k + 1].0, now, "id {}: the act changed again at once", id + 1);
            seen += 1;
            let (before, after) = (phase(&frames[k - 1].1), phase(&frames[k + 1].1));
            let ahead = (after - before).rem_euclid(1.0);
            assert!(ahead <= 0.12, "id {}: {was:?} -> {now:?} at frame {k}: phase {before:.3} then {after:.3} ({ahead:.3} of a cycle on)", id + 1);
        }
    }
    assert_eq!(seen, 12, "each of 6 bodies changes walk -> run -> walk");
}

/// Requirement 1's "nothing snaps" at a walk/run change with the look's fade (0.25 s): no
/// frame's pose moves bone 1 more than a frame of either clock's own motion plus a frame's
/// share of the fade. Bound: the clocks turn at most 0.05 of a cycle a frame round a circle
/// of 1 voxel (0.32 voxels); the fade closes a gap of at most the circle's width (2 voxels) a
/// fifteenth a frame (0.13): 0.45, so 0.5. A cross-fade that starts from a pose the body never
/// showed jumps by up to 2 voxels.
#[test]
#[ignore = "FINDING (VEILHOUND-FINE): at a walk/run change step_states rescales walk_t to the new clip's cycle before it samples the fade's starting pose with the old act, so the fade starts from the old clip at a phase the body never showed (a jump of up to 2 voxels here)"]
fn a_change_between_walk_and_run_never_pops() {
    let mut worst = (0.0f32, 0u64, 0usize, Act::Rest, Act::Rest);
    for (id, frames) in walk_run_walk(0.25).iter().enumerate() {
        for k in 1..frames.len() {
            let (a, b) = (t1(&frames[k - 1].1), t1(&frames[k].1));
            let jump = (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0f32, f32::max);
            if jump > worst.0 {
                worst = (jump, id as u64 + 1, k, frames[k - 1].0, frames[k].0);
            }
        }
    }
    assert!(worst.0 <= 0.5, "bone 1 jumped {:.2} voxels in one frame (id {}, frame {}, {:?} -> {:?})", worst.0, worst.1, worst.2, worst.3, worst.4);
}
