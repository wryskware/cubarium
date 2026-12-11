//! SKEWGAZE-GLIDE: the glide in the air, through the driver's public interface (`with_clips`,
//! `step_states`, `act`, `showing`, `rows`).
//!
//! The synthetic rig is the bending cylinder (0.5 m long: 4 world voxels of 0.125 m; its
//! `walk` the beat) with a `glide` clip holding bone 1 at `GLIDE` and a one-shot `perch`.
//! Lines: sink 0.45 m/s (3.6 voxels a second), climb 0.45 m/s, level from 2 body lengths a
//! second (8 voxels a second), a level glide of 1.2 s and a burst of 0.6 s.

use super::*;

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
const GLIDE: f32 = 0.9;
const PIVOT: [f32; 3] = [0.25, 0.06, 0.0];
const LOOK: PoseLook = PoseLook { fade_s: 0.2, walk_min_bl_s: 0.1, speed_smooth_s: 0.05 };
const ID: u64 = 7;

fn clip(name: &str, frames: usize, looped: bool, angle: impl Fn(f32) -> f32) -> crate::frig::Clip {
    let id: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let n = if looped { frames as f32 } else { (frames - 1) as f32 };
    let matrices = (0..frames).flat_map(|f| [id, crate::frig::turn_about_z(angle(f as f32 / n), PIVOT)]).collect();
    crate::frig::Clip { name: name.into(), fps: 60.0, frames, looped, speed_mps: None, matrices }
}

fn rig() -> Rig {
    let mut rig = crate::frig::bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
    rig.clips.push(clip("glide", 30, true, |_| GLIDE));
    rig.clips.push(clip("perch", 19, false, |w| -0.7 * w));
    rig
}

fn clips() -> PoseClips {
    PoseClips {
        walk_rate_min: 1.0,
        walk_rate_max: 1.0,
        glide: "glide".into(),
        glide_sink_m_s: 0.45,
        glide_climb_m_s: 0.45,
        glide_min_bl_s: 2.0,
        glide_level_s: 1.2,
        glide_burst_s: 0.6,
        ..PoseClips::default()
    }
}

/// One body in the air, moved `v` = (ground, up) world voxels a second each frame.
struct Bird {
    now: f64,
    pos: [f32; 3],
}

impl Bird {
    fn new() -> Bird {
        Bird { now: 0.0, pos: [10.0, 20.0, 3.0] }
    }

    /// `frames` frames at `v`, in the air or not; the acts it showed.
    fn fly(&mut self, d: &mut PoseDriver, frames: usize, v: [f32; 2], air: bool) -> Vec<Act> {
        (0..frames)
            .map(|_| {
                self.now += FRAME;
                self.pos[0] += v[0] * FRAME as f32;
                self.pos[1] += v[1] * FRAME as f32;
                let st = States {
                    flying: if air { [ID].into() } else { Default::default() },
                    height: [(ID, self.pos[1])].into(),
                    ..States::default()
                };
                d.step_states(self.now, &[Seen { id: ID, pos: [self.pos[0], self.pos[2]], eating: false }], &st, &LOOK);
                d.act(ID).unwrap().0
            })
            .collect()
    }
}

fn driver(c: &PoseClips) -> PoseDriver {
    PoseDriver::with_clips(&rig(), UNIT, [None, None], c)
}

/// The first frame from which every later act in `acts` is `act`.
fn settles(acts: &[Act], act: Act) -> Option<usize> {
    let k = acts.iter().rposition(|a| *a != act).map_or(0, |k| k + 1);
    (k < acts.len()).then_some(k)
}

#[test]
fn it_glides_coming_down_and_beats_climbing_or_hovering() {
    let mut d = driver(&clips());
    let mut b = Bird::new();
    // Hovering: it beats.
    assert!(b.fly(&mut d, 60, [0.0, 0.0], true).iter().all(|a| *a == Act::Walk));
    // Coming down at 0.6 m/s (4.8 voxels a second), slowly along: it glides.
    let down = b.fly(&mut d, 60, [1.0, -4.8], true);
    assert!(settles(&down, Act::Glide).is_some_and(|k| k < 20), "{down:?}");
    assert_eq!(d.showing(ID).unwrap().clip, Some("glide"));
    // Climbing at 0.6 m/s: it beats.
    let up = b.fly(&mut d, 60, [1.0, 4.8], true);
    assert!(settles(&up, Act::Walk).is_some_and(|k| k < 20), "{up:?}");
    // Coming down a little (0.2 m/s), slowly: level and slow, it beats.
    assert!(b.fly(&mut d, 60, [1.0, -1.6], true)[30..].iter().all(|a| *a == Act::Walk));
}

#[test]
fn without_a_glide_clip_it_beats_the_whole_time() {
    for c in [PoseClips { glide: String::new(), ..clips() }, PoseClips { glide: "no-such".into(), ..clips() }] {
        let mut d = driver(&c);
        let mut b = Bird::new();
        let acts: Vec<Act> = [[0.0, -8.0], [20.0, 0.0], [0.0, 8.0]].iter().flat_map(|v| b.fly(&mut d, 120, *v, true)).collect();
        assert!(acts.iter().all(|a| *a == Act::Walk), "{acts:?}");
    }
}

/// Level at speed: a glide of 1.2 s, a burst of 0.6 s, a glide again, timed from the level
/// glide's start; `glide_level_s` 0 never glides level.
#[test]
fn level_at_speed_it_glides_then_bursts_then_glides() {
    let mut d = driver(&clips());
    let mut b = Bird::new();
    // 3 body lengths a second (12 voxels a second), level.
    let acts = b.fly(&mut d, 240, [12.0, 0.0], true);
    let start = acts.iter().position(|a| *a == Act::Glide).expect("it glides");
    assert!(start < 15, "the glide starts once its smoothed speed is past the line: {start}");
    let runs: Vec<(Act, usize)> = acts[start..].chunk_by(|a, b| a == b).map(|r| (r[0], r.len())).collect();
    // 72 frames of glide, 36 of burst (a frame either way: the frame clock's sums), then a
    // glide again.
    let near = |(a, n): (Act, usize), (b, m): (Act, usize)| a == b && n.abs_diff(m) <= 1;
    assert!(runs.len() >= 3 && near(runs[0], (Act::Glide, 72)) && near(runs[1], (Act::Walk, 36)) && near(runs[2], (Act::Glide, 72)), "{runs:?}");
    let mut d = driver(&PoseClips { glide_level_s: 0.0, ..clips() });
    let mut b = Bird::new();
    assert!(b.fly(&mut d, 240, [12.0, 0.0], true).iter().all(|a| *a == Act::Walk));
}

/// Sinking then levelling out at speed: the glide carries on unbroken, a full level glide
/// from where it levelled.
#[test]
fn a_glide_coming_down_carries_into_the_level_glide() {
    let mut d = driver(&clips());
    let mut b = Bird::new();
    b.fly(&mut d, 30, [12.0, 0.0], true);
    let down = b.fly(&mut d, 120, [12.0, -8.0], true);
    assert!(down[20..].iter().all(|a| *a == Act::Glide), "{down:?}");
    let level = b.fly(&mut d, 120, [12.0, 0.0], true);
    let glide = level.iter().position(|a| *a != Act::Glide).expect("a burst comes");
    // Its sink smooths away over a few frames, then 72 frames level.
    assert!((72..=82).contains(&glide), "{glide}");
}

/// A sink at the line does not flicker: in the glide it stays until below 0.8 of the line.
#[test]
fn a_sink_at_the_line_holds_the_glide() {
    let mut d = driver(&clips());
    let mut b = Bird::new();
    b.fly(&mut d, 60, [1.0, -4.8], true);
    assert_eq!(d.act(ID).unwrap().0, Act::Glide);
    // 0.9 of the line (3.24 voxels a second): it glides on.
    assert!(b.fly(&mut d, 60, [1.0, -3.24], true).iter().all(|a| *a == Act::Glide));
    // 0.7 of it: it beats.
    assert_eq!(b.fly(&mut d, 60, [1.0, -2.52], true).last(), Some(&Act::Walk));
    // Back to 0.9: it beats on (it enters only at the line).
    assert!(b.fly(&mut d, 60, [1.0, -3.24], true).iter().all(|a| *a == Act::Walk));
}

/// The beat keeps its phase across a glide: beating again, it is where a body that beat the
/// whole time would be.
#[test]
fn the_beat_runs_on_through_a_glide() {
    let mut glider = driver(&clips());
    let mut beater = driver(&PoseClips { glide: String::new(), ..clips() });
    let (mut a, mut b) = (Bird::new(), Bird::new());
    for (v, n) in [([0.0, 0.0], 30), ([1.0, -8.0], 90), ([0.0, 0.0], 60)] {
        a.fly(&mut glider, n, v, true);
        b.fly(&mut beater, n, v, true);
    }
    let (g, w) = (glider.showing(ID).unwrap(), beater.showing(ID).unwrap());
    assert_eq!((g.act, w.act), (Act::Walk, Act::Walk));
    assert!((g.at_s - w.at_s).abs() < 1e-9, "{} vs {}", g.at_s, w.at_s);
}

/// Walk and glide cross-fade: no row jumps by more than a frame's share of the change.
#[test]
fn beat_and_glide_cross_fade() {
    let mut d = driver(&clips());
    let mut b = Bird::new();
    let mut last = None::<Vec<Rows>>;
    let mut worst = 0.0f32;
    for v in [[0.0, 0.0], [1.0, -8.0], [1.0, 8.0], [1.0, -8.0]] {
        for _ in 0..60 {
            b.fly(&mut d, 1, v, true);
            let rows = d.rows(ID, &LOOK).unwrap();
            if let Some(l) = &last {
                worst = worst.max(rows_gap(l, &rows));
            }
            last = Some(rows);
        }
    }
    // The beat itself moves bone 1 by up to 1.2 rad over its clip second (a 60th a frame); a
    // jump to the glide would be most of 0.9 rad's chord.
    assert!(worst < 0.12, "a row jumped {worst} in one frame");
}

/// A gliding body coming to rest lands as a beating one does: it fades from the glide into
/// the landing, which runs on to its end.
#[test]
fn a_gliding_body_lands() {
    let mut d = driver(&clips());
    d.set_perch(Some(&PerchClips { land: "perch".into(), land_s: 0.3, idle: None })).unwrap();
    let mut b = Bird::new();
    // Straight down (moving along, it would walk once down, beating or gliding alike).
    b.fly(&mut d, 60, [0.0, -8.0], true);
    assert_eq!(d.act(ID).unwrap().0, Act::Glide);
    b.fly(&mut d, 1, [0.0, 0.0], false);
    let s = d.showing(ID).unwrap();
    assert_eq!((s.act, s.clip, s.fading), (Act::Rest, Some("perch"), true));
    assert!(s.lead.is_some_and(|l| l > 0.0 && l < 0.1), "{s:?}");
    b.fly(&mut d, 30, [0.0, 0.0], false);
    let s = d.showing(ID).unwrap();
    assert_eq!((s.act, s.lead, s.fading), (Act::Rest, Some(1.0), false));
    // Taking off sinking, it waits for the landing to run back, then glides.
    let off = b.fly(&mut d, 60, [0.0, -8.0], true);
    assert!(off[..10].iter().all(|a| *a == Act::Rest), "{off:?}");
    assert_eq!(off.last(), Some(&Act::Glide));
}

/// A body whose height is not given has no vertical speed, and a jump of more than a body
/// length in one frame is a placement: neither glides it.
#[test]
fn no_height_or_a_placement_is_no_sink() {
    let mut d = driver(&clips());
    let mut now = 0.0;
    for k in 0..60 {
        now += FRAME;
        let st = States { flying: [ID].into(), ..States::default() };
        d.step_states(now, &[Seen { id: ID, pos: [10.0, 3.0], eating: false }], &st, &LOOK);
        let _ = k;
    }
    assert_eq!(d.act(ID).unwrap().0, Act::Walk);
    // Dropped 10 voxels in one frame (a body is 4), every few frames.
    let mut h = 50.0f32;
    for k in 0..60 {
        now += FRAME;
        if k % 5 == 0 {
            h -= 10.0;
        }
        let st = States { flying: [ID].into(), height: [(ID, h)].into(), ..States::default() };
        d.step_states(now, &[Seen { id: ID, pos: [10.0, 3.0], eating: false }], &st, &LOOK);
        assert_eq!(d.act(ID).unwrap().0, Act::Walk, "frame {k}");
    }
}
