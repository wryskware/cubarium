//! FINE-SKIN-APP, independent contract tests for `fine_pose::PoseDriver` (CPU only).
//!
//! The rig is built here, not taken from the crate's synthetic one, so the clips can be read
//! back exactly from the driver's public rows:
//!
//! - one bone; body length 0.5 m; world voxels 0.125 m, so a body is 4 voxels long;
//! - `walk`: 120 frames at 60 fps (2 s, looped), its translation going once round a circle of
//!   radius 0.125 m (1 voxel) in x-y, so the walk's clip phase is `atan2(ty, tx) / 2pi`; its
//!   `speed_mps` 0.25 m/s = 2 voxels a second, deliberately neither a body length a second
//!   (4 voxels) nor a metre a second, so a rate built on the wrong unit shows;
//! - `graze`: a constant translation of 1 voxel along z, away from every walk pose and the
//!   rest pose (the identity).
//!
//! Every look value is explicit; nothing here reads the shipped defaults.

#![forbid(unsafe_code)]

use cubarium_gpu::fine_pose::{Act, PoseDriver, PoseLook, Seen};
use cubarium_gpu::frig::{Bone, Clip, IDENTITY, Rig, Rows};

const UNIT_M: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
/// Body length in world voxels (0.5 m / 0.125 m).
const LEN_VOX: f32 = 4.0;
/// The walk clip's own ground speed in world voxels a second (0.25 m/s / 0.125 m).
const CLIP_VOX_S: f64 = 2.0;
/// The walk clip's length, seconds.
const CLIP_S: f64 = 2.0;
const ID: u64 = 11;

fn translation(t: [f32; 3]) -> [f32; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0]
}

fn rig() -> Rig {
    let walk_frames = 120;
    let walk = Clip {
        name: "walk".into(),
        fps: 60.0,
        frames: walk_frames,
        looped: true,
        speed_mps: Some(0.25),
        matrices: (0..walk_frames)
            .map(|f| {
                let a = std::f32::consts::TAU * f as f32 / walk_frames as f32;
                translation([0.125 * a.cos(), 0.125 * a.sin(), 0.0])
            })
            .collect(),
    };
    let graze = Clip {
        name: "graze".into(),
        fps: 60.0,
        frames: 30,
        looped: false,
        speed_mps: None,
        matrices: vec![translation([0.0, 0.0, 0.125]); 30],
    };
    Rig { length_m: 0.5, bones: vec![Bone { name: "root".into(), parent: -1 }], meshes: Vec::new(), clips: vec![walk, graze] }
}

/// One body on a frame clock, moving along x.
struct Body {
    d: PoseDriver,
    now: f64,
    x: f32,
    look: PoseLook,
}

impl Body {
    fn new(look: PoseLook) -> Body {
        let mut d = PoseDriver::new(&rig(), UNIT_M, [None, None]);
        d.step(0.0, &[Seen { id: ID, pos: [10.0, 5.0], eating: false }], &look);
        Body { d, now: 0.0, x: 10.0, look }
    }
    /// One frame moving `dx` voxels.
    fn frame_dx(&mut self, dx: f32, eating: bool) {
        self.now += FRAME;
        self.x += dx;
        self.d.step(self.now, &[Seen { id: ID, pos: [self.x, 5.0], eating }], &self.look);
    }
    /// `frames` frames at `v` voxels a second.
    fn run(&mut self, frames: usize, v: f32, eating: bool) {
        for _ in 0..frames {
            self.frame_dx(v * FRAME as f32, eating);
        }
    }
    fn act(&self) -> (Act, bool) {
        self.d.act(ID).expect("the body was seen")
    }
    fn rows(&self) -> Vec<Rows> {
        self.d.rows(ID, &self.look).expect("the body was seen")
    }
}

/// The walk clip's phase (cycles, in [-0.5, 0.5)) read from the rows' translation.
fn walk_phase(rows: &[Rows]) -> f64 {
    f64::from(rows[0][1][3].atan2(rows[0][0][3])) / std::f64::consts::TAU
}

fn max_step(a: &[Rows], b: &[Rows]) -> f32 {
    a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
}

/// The threshold is body lengths a second: with a 0.5 BL/s threshold a steady 0.4 BL/s
/// (1.6 vox/s, 0.2 m/s) rests and 0.6 BL/s (2.4 vox/s, 0.3 m/s) walks. Read as m/s (0.5 m/s =
/// 1 BL/s) the second would rest; read as voxels a second (0.125 BL/s) or as multiples of the
/// clip's speed (0.25 BL/s) the first would walk.
#[test]
fn the_walk_threshold_is_in_body_lengths_a_second() {
    let look = PoseLook { fade_s: 0.2, walk_min_bl_s: 0.5, speed_smooth_s: 0.05 };
    for (bl_s, want) in [(0.4, Act::Rest), (0.6, Act::Walk)] {
        let mut b = Body::new(look);
        // 2 s: forty smoothing times, the smoothed speed is the steady speed.
        b.run(120, bl_s * LEN_VOX, false);
        assert_eq!(b.act().0, want, "steady {bl_s} BL/s against a 0.5 BL/s threshold");
    }
}

/// The walk clip advances at ground speed over the clip's own speed: at 3 and 6 voxels a
/// second (1.5x and 3x the clip's 2 vox/s) half a second of frames moves the clip on
/// 0.75 s and 1.5 s of its 2 s, i.e. 0.375 and 0.75 cycles. A clip at its own rate (0.25 for
/// both), at body lengths a second (twice too slow) or inverted would miss.
#[test]
fn the_walk_clip_runs_at_ground_speed_over_its_own_speed() {
    let look = PoseLook { fade_s: 0.1, walk_min_bl_s: 0.1, speed_smooth_s: 0.02 };
    for v in [3.0f32, 6.0] {
        let mut b = Body::new(look);
        // 1 s: speed settled (50 smoothing times) and the 0.1 s fade into the walk long done.
        b.run(60, v, false);
        assert_eq!(b.act(), (Act::Walk, false), "at {v} vox/s");
        let mut last = walk_phase(&b.rows());
        let mut cycles = 0.0;
        for _ in 0..30 {
            b.run(1, v, false);
            let p = walk_phase(&b.rows());
            // At most 0.0125 cycles a frame here, so the nearest wrap is the right one.
            let mut dp = p - last;
            dp -= dp.round();
            cycles += dp;
            last = p;
        }
        let want = 30.0 * FRAME * f64::from(v) / CLIP_VOX_S / CLIP_S;
        // 2 %: the chord between the clip's 120 frames bends the read-back phase by far less.
        assert!((cycles - want).abs() < 0.02 * want, "at {v} vox/s the clip moved {cycles} cycles in 0.5 s, want {want}");
    }
}

/// Nothing pops: through rest -> walk -> graze -> walk -> rest, each change made while the
/// last fade is still running (15 frames into a 30-frame fade), no row entry moves more in a
/// frame than one frame of fade across the widest gap between any two poses (2 voxels: the
/// walk circle's diameter; 2/30) plus a frame of the walk's own motion at that speed
/// (2pi x 1 voxel x 1.6 / 2 / 2 / 60 = 0.042): 0.109, bound 0.12. A switch that jumps moves
/// a whole gap (about 1); one that fades from the old clip's pure pose instead of the blend it
/// was showing jumps by roughly half a gap. The last fade ends exactly on the rest pose.
#[test]
fn a_change_of_clip_mid_fade_never_jumps_and_the_fade_ends_on_the_new_pose() {
    let look = PoseLook { fade_s: 0.5, walk_min_bl_s: 0.25, speed_smooth_s: 0.02 };
    let mut b = Body::new(look);
    b.run(30, 0.0, false);
    // The gap a jump would show: the walk circle is a voxel from rest, graze a voxel from rest.
    let walk_pose = rig().clips[0].rows_at(0.0, 1, UNIT_M);
    let graze_pose = rig().clips[1].rows_at(0.0, 1, UNIT_M);
    assert!(max_step(&walk_pose, &[IDENTITY]) > 0.9 && max_step(&graze_pose, &walk_pose) > 0.9);
    let mut last = b.rows();
    let mut last_act = b.act();
    let (mut worst, mut changes_mid_fade, mut acts) = (0.0f32, 0, vec![last_act.0]);
    // 0.4 BL/s walking (1.6 vox/s), standing to eat, walking, standing idle.
    for (frames, v, eating) in [(15, 1.6, false), (15, 0.0, true), (15, 1.6, true), (90, 0.0, false)] {
        for _ in 0..frames {
            b.run(1, v, eating);
            let (act, fading) = b.act();
            if act != last_act.0 {
                acts.push(act);
                if last_act.1 {
                    changes_mid_fade += 1;
                }
            }
            let rows = b.rows();
            worst = worst.max(max_step(&last, &rows));
            last = rows;
            last_act = (act, fading);
        }
    }
    assert_eq!(acts, [Act::Rest, Act::Walk, Act::Graze, Act::Walk, Act::Rest], "the scenario's acts");
    assert!(changes_mid_fade >= 3, "only {changes_mid_fade} changes landed mid-fade: the test lost its point");
    assert!(worst < 0.12, "a row entry jumped {worst} voxels in one frame");
    assert_eq!(b.act(), (Act::Rest, false), "90 frames after the stop the 30-frame fade is over");
    assert!(max_step(&b.rows(), &[IDENTITY]) < 1e-6, "the fade ended off the rest pose: {:?}", b.rows());
}

/// No flicker at the threshold (1 BL/s = 4 vox/s, speed smoothed over 0.25 s, 60 fps):
/// - resting at a steady 0.7x threshold, one frame moving at 2x does not start a walk;
/// - walking at 1.5x, one frame held still (no movement) does not stop it;
/// - a sim stepping every third frame (20 Hz under a 60 Hz frame) at a mean of 2x walks on
///   every frame once started, and at a mean of 0.5x never walks.
///
/// These hold from the smoothing alone (hand-worked: the spike lifts the smoothed speed to
/// 0.78x, the held frame drops it to 1.40x, the 20 Hz ripple stays within 1.87x..2.1x and
/// under 0.53x), so they do not depend on any hysteresis margin.
#[test]
fn a_single_noisy_frame_or_a_stepping_sim_does_not_flicker_the_clip() {
    let thr = 4.0f32;
    let look = PoseLook { fade_s: 0.3, walk_min_bl_s: 1.0, speed_smooth_s: 0.25 };

    let mut b = Body::new(look);
    b.run(180, 0.7 * thr, false);
    assert_eq!(b.act().0, Act::Rest);
    b.run(1, 2.0 * thr, false);
    for k in 0..60 {
        b.run(1, 0.7 * thr, false);
        assert_eq!(b.act().0, Act::Rest, "frame {k} after one fast frame");
    }

    let mut b = Body::new(look);
    b.run(180, 1.5 * thr, false);
    assert_eq!(b.act().0, Act::Walk);
    b.run(1, 0.0, false);
    assert_eq!(b.act().0, Act::Walk, "one held frame stopped the walk");
    for k in 0..60 {
        b.run(1, 1.5 * thr, false);
        assert_eq!(b.act().0, Act::Walk, "frame {k} after one held frame");
    }

    for (mean, walks) in [(2.0 * thr, true), (0.5 * thr, false)] {
        let mut b = Body::new(look);
        let step = mean * 3.0 * FRAME as f32;
        let frame = |b: &mut Body, k: usize| b.frame_dx(if k % 3 == 0 { step } else { 0.0 }, false);
        for k in 0..120 {
            frame(&mut b, k);
            if !walks {
                assert_eq!(b.act().0, Act::Rest, "a 20 Hz sim at {mean} vox/s mean walked at frame {k}");
            }
        }
        for k in 120..360 {
            frame(&mut b, k);
            let want = if walks { Act::Walk } else { Act::Rest };
            assert_eq!(b.act().0, want, "a 20 Hz sim at {mean} vox/s mean, frame {k}");
        }
    }
}
