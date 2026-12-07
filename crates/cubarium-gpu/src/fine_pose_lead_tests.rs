//! VEILHOUND-CLIPS: leads into and out of a state's loop, the display and the howl, through
//! the driver's public interface (`with_clips`, `step_states`, `act`, `showing`, `rows`).
//!
//! The synthetic rig is the bending cylinder (bone 1 turns about the joint's +z axis) with
//! clips whose bone-1 angle is hand-set: standing is 0; `lie` turns it from 0 to `NAP` over
//! half a second (31 frames at 60 fps, once) and `getup` back; `nap` loops about `NAP`
//! (starting there); `rear` turns 0 to `STAND`, `drop` back, `stand` loops about `STAND`
//! (starting there); `threat` loops from `THREAT` (not `rear`'s end); `call` loops a second.
//! Each loop swings `SWING` either side, so a loop entered anywhere but its start, or a jump
//! between two clips, moves the angle by far more than a frame's share of any clip.

use super::*;

const UNIT: f32 = 0.125;
const FRAME: f64 = 1.0 / 60.0;
const NAP: f32 = 1.0;
const STAND: f32 = -0.8;
const THREAT: f32 = -1.1;
const CALL: f32 = 0.4;
const SWING: f32 = 0.5;
const PIVOT: [f32; 3] = [0.25, 0.06, 0.0];
const LOOK: PoseLook = PoseLook { fade_s: 0.2, walk_min_bl_s: 0.1, speed_smooth_s: 0.05 };

fn clip(name: &str, frames: usize, looped: bool, angle: impl Fn(f32) -> f32) -> crate::frig::Clip {
    let id: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    // A one-shot's share runs 0..=1 over its frames; a loop's 0..1 (its last frame leads back).
    let n = if looped { frames as f32 } else { (frames - 1) as f32 };
    let matrices = (0..frames).flat_map(|f| [id, crate::frig::turn_about_z(angle(f as f32 / n), PIVOT)]).collect();
    crate::frig::Clip { name: name.into(), fps: 60.0, frames, looped, speed_mps: None, matrices }
}

fn swing(at: f32) -> impl Fn(f32) -> f32 {
    move |w| at + SWING * (std::f32::consts::TAU * w).sin()
}

fn rig() -> Rig {
    let mut rig = crate::frig::bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05);
    rig.clips.push(clip("idle", 60, true, |_| 0.0));
    rig.clips.push(clip("lie", 31, false, |w| NAP * w));
    rig.clips.push(clip("getup", 31, false, |w| NAP * (1.0 - w)));
    rig.clips.push(clip("nap", 60, true, swing(NAP)));
    rig.clips.push(clip("rear", 31, false, |w| STAND * w));
    rig.clips.push(clip("drop", 31, false, |w| STAND * (1.0 - w)));
    rig.clips.push(clip("stand", 60, true, swing(STAND)));
    rig.clips.push(clip("threat", 60, true, swing(THREAT)));
    rig.clips.push(clip("call", 60, true, swing(CALL)));
    rig
}

fn lead(state: &str, into: &str, out: &str) -> LeadClips {
    LeadClips { state: state.into(), into: into.into(), out: out.into() }
}

/// Every clip named, no leads.
fn plain() -> PoseClips {
    PoseClips {
        rest: Some(("idle".into(), 0.0)),
        rest_plays: true,
        asleep: "nap".into(),
        upright: "stand".into(),
        display: "threat".into(),
        howl: "call".into(),
        ..PoseClips::default()
    }
}

/// [`plain`] with the leads: asleep through `lie`/`getup`, upright and display through
/// `rear`/`drop`.
fn led() -> PoseClips {
    PoseClips { leads: vec![lead("nap", "lie", "getup"), lead("stand", "rear", "drop"), lead("threat", "rear", "drop")], ..plain() }
}

/// What body 7 does over some frames.
#[derive(Clone, Copy, Default)]
struct Doing {
    v: f32,
    eating: bool,
    asleep: bool,
    alert: bool,
    display: bool,
    calling: bool,
}

const STILL: Doing = Doing { v: 0.0, eating: false, asleep: false, alert: false, display: false, calling: false };

/// Body 7 under a driver: the frame clock and its place.
struct Body {
    now: f64,
    x: f32,
}

/// One frame's record: act, clip, time into it, bone 1's angle.
#[derive(Clone, Debug)]
struct Frame {
    act: Act,
    clip: Option<String>,
    at: f64,
    angle: f32,
    fading: bool,
}

impl Body {
    fn new() -> Body {
        Body { now: 0.0, x: 10.0 }
    }

    fn run(&mut self, d: &mut PoseDriver, frames: usize, doing: Doing) -> Vec<Frame> {
        let mut st = States::default();
        for (on, set) in [(doing.asleep, &mut st.asleep), (doing.alert, &mut st.alert), (doing.display, &mut st.display), (doing.calling, &mut st.calling)] {
            if on {
                set.insert(7);
            }
        }
        (0..frames)
            .map(|_| {
                self.now += FRAME;
                self.x += doing.v * FRAME as f32;
                d.step_states(self.now, &[Seen { id: 7, pos: [self.x, 3.0], eating: doing.eating }], &st, &LOOK);
                let s = d.showing(7).unwrap();
                let r = d.rows(7, &LOOK).unwrap();
                Frame { act: s.act, clip: s.clip.map(str::to_string), at: s.at_s, angle: r[1][1][0].atan2(r[1][0][0]), fading: s.fading }
            })
            .collect()
    }
}

/// The largest change of bone 1's angle from one frame to the next.
fn worst_step(frames: &[Frame]) -> f32 {
    frames.windows(2).map(|w| (w[1].angle - w[0].angle).abs()).fold(0.0, f32::max)
}

/// The clips shown, in order, each once per run of frames.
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

/// No frame moves bone 1 by more than this: the fastest clip here (a loop's swing, 0.5 rad at
/// 2 pi a second: about 0.052 rad a frame; a lead's 1 rad over half a second: 0.033) plus a
/// fade's share of the widest gap it fades across (about 1.9 rad over 12 frames: 0.16).
/// A jump between two poses of different clips (0.8 rad and more) is far above it.
const SMOOTH: f32 = 0.25;

#[test]
fn falling_asleep_and_waking_play_the_leads_in_order_and_land_on_each_loops_first_pose() {
    let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &led());
    let mut b = Body::new();
    let mut frames = b.run(&mut d, 30, STILL);
    frames.extend(b.run(&mut d, 120, Doing { asleep: true, ..STILL }));
    frames.extend(b.run(&mut d, 90, STILL));
    assert_eq!(clips_in_order(&frames), ["idle", "lie", "nap", "getup", "idle"]);
    // The lead-in from its start, forward; the loop from its first frame; the lead-out from
    // its start, forward.
    let first = |name: &str| frames.iter().position(|f| f.clip.as_deref() == Some(name)).unwrap();
    for name in ["lie", "nap", "getup"] {
        assert!(frames[first(name)].at <= 1.5 * FRAME, "{name} began at {} s", frames[first(name)].at);
    }
    let lie: Vec<f64> = frames.iter().filter(|f| f.clip.as_deref() == Some("lie")).map(|f| f.at).collect();
    assert!(lie.windows(2).all(|w| w[1] > w[0]) && *lie.last().unwrap() > 0.45, "lie-down ran forward to its end: {lie:?}");
    assert!(frames[first("nap")..first("getup")].iter().all(|f| f.act == Act::Asleep));
    let stood = first("getup") + frames[first("getup")..].iter().position(|f| f.clip.as_deref() == Some("idle")).unwrap();
    assert!(frames[first("getup")..stood].iter().all(|f| f.act == Act::Asleep), "getting up is still the sleep's posture");
    // The lead-out runs its whole length before the rest clip (half a second).
    assert!(stood - first("getup") >= 29, "get-up played {} frames", stood - first("getup"));
    let worst = worst_step(&frames);
    assert!(worst < SMOOTH, "a frame jumped {worst} rad");
    // Lying and standing are far apart: the leads carried the whole way.
    assert!((frames[first("getup") - 1].angle - NAP).abs() < SWING + 0.05 && frames.last().unwrap().angle.abs() < 0.01);
}

#[test]
fn a_body_first_seen_in_a_state_is_in_it_at_once() {
    for (doing, clip, act) in [(Doing { asleep: true, ..STILL }, "nap", Act::Asleep), (Doing { alert: true, ..STILL }, "stand", Act::Upright), (Doing { display: true, ..STILL }, "threat", Act::Display)] {
        let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &led());
        let frames = Body::new().run(&mut d, 2, doing);
        assert_eq!(frames[0].act, act);
        assert_eq!(frames[0].clip.as_deref(), Some(clip), "first seen {act:?}");
        assert_eq!(d.showing(7).unwrap().lead, Some(1.0));
    }
}

/// Moving cuts a lead short at once (the sim moves the body whether the picture is ready or
/// not): a body waking into a walk, or getting up mid-way into a walk, walks within a few
/// frames of moving (the speed's smoothing), not after the half-second lead; and never jumps.
#[test]
fn moving_during_a_lead_is_never_held_up() {
    let walk = Doing { v: 2.0, ..STILL };
    for (asleep_frames, label) in [(120, "out of the loop"), (10, "mid lie-down"), (200, "mid get-up")] {
        let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &led());
        let mut b = Body::new();
        let mut frames = b.run(&mut d, 20, STILL);
        frames.extend(b.run(&mut d, asleep_frames.min(120), Doing { asleep: true, ..STILL }));
        if asleep_frames > 120 {
            // Awake and still for 10 frames: get-up under way.
            frames.extend(b.run(&mut d, 10, STILL));
            assert_eq!(frames.last().unwrap().clip.as_deref(), Some("getup"), "{label}");
        }
        let moved = frames.len();
        frames.extend(b.run(&mut d, 30, walk));
        let walked = frames[moved..].iter().position(|f| f.act == Act::Walk).unwrap_or(usize::MAX);
        assert!(walked <= 4, "{label}: walked {walked} frames after it moved");
        assert!(frames[moved + walked..].iter().all(|f| f.act == Act::Walk && f.clip.as_deref() == Some("walk")), "{label}");
        let worst = worst_step(&frames);
        assert!(worst < SMOOTH, "{label}: a frame jumped {worst} rad");
    }
}

/// A change that keeps the body still, mid-lead, reverses the clip it plays from where it is:
/// woken 10 frames into lying down, the lie-down runs back to its start; asleep again 10
/// frames into getting up, the get-up runs back and the loop starts from its first frame.
#[test]
fn a_still_change_mid_lead_runs_the_playing_clip_back() {
    let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &led());
    let mut b = Body::new();
    b.run(&mut d, 20, STILL);
    let mut frames = b.run(&mut d, 10, Doing { asleep: true, ..STILL });
    let woke = frames.len();
    frames.extend(b.run(&mut d, 40, STILL));
    assert_eq!(clips_in_order(&frames), ["lie", "idle"], "woken mid lie-down: no get-up");
    let back: Vec<f64> = frames[woke..].iter().take_while(|f| f.clip.as_deref() == Some("lie")).map(|f| f.at).collect();
    assert!(back.len() >= 8 && back.windows(2).all(|w| w[1] < w[0]), "the lie-down ran back: {back:?}");
    assert!(frames[woke..].iter().take(back.len()).all(|f| f.act == Act::Asleep));
    // Asleep, settled; awake 10 frames; asleep again.
    frames = b.run(&mut d, 120, Doing { asleep: true, ..STILL });
    frames.extend(b.run(&mut d, 10, STILL));
    let slept = frames.len();
    frames.extend(b.run(&mut d, 40, Doing { asleep: true, ..STILL }));
    assert_eq!(clips_in_order(&frames[slept - 10..]), ["getup", "nap"]);
    let back: Vec<f64> = frames[slept..].iter().take_while(|f| f.clip.as_deref() == Some("getup")).map(|f| f.at).collect();
    assert!(back.windows(2).all(|w| w[1] < w[0]), "the get-up ran back: {back:?}");
    let nap = frames[slept..].iter().find(|f| f.clip.as_deref() == Some("nap")).unwrap();
    assert!(nap.at <= 1.5 * FRAME, "the loop from its start: {}", nap.at);
    assert!(worst_step(&frames) < SMOOTH);
}

/// Asleep to upright goes through standing: get-up, then rise, then the upright loop; never a
/// fade between lying and rearing.
#[test]
fn asleep_to_upright_and_back_goes_through_standing() {
    let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &led());
    let mut b = Body::new();
    b.run(&mut d, 20, STILL);
    b.run(&mut d, 120, Doing { asleep: true, ..STILL });
    let mut frames = b.run(&mut d, 120, Doing { alert: true, ..STILL });
    frames.extend(b.run(&mut d, 120, Doing { asleep: true, ..STILL }));
    assert_eq!(clips_in_order(&frames), ["getup", "rear", "stand", "drop", "lie", "nap"]);
    // Between the two leads it stands (bone 1 near 0).
    let stood = frames.windows(2).find(|w| w[0].clip.as_deref() == Some("getup") && w[1].clip.as_deref() == Some("rear")).unwrap();
    assert!(stood[0].angle.abs() < 0.05 && stood[1].angle.abs() < 0.05, "{stood:?}");
    assert!(worst_step(&frames) < SMOOTH);
}

/// Upright and display share their leads: one reared posture. Upright to display and back is
/// a fade (no settle and rise between); display from standing rises first, then fades into
/// its loop (`threat` does not start where `rear` ends).
#[test]
fn upright_and_display_are_one_posture_and_display_rises_from_standing() {
    let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &led());
    let mut b = Body::new();
    b.run(&mut d, 20, STILL);
    let mut frames = b.run(&mut d, 90, Doing { alert: true, ..STILL });
    let at = frames.len();
    frames.extend(b.run(&mut d, 60, Doing { alert: true, display: true, ..STILL }));
    frames.extend(b.run(&mut d, 60, Doing { alert: true, ..STILL }));
    assert_eq!(clips_in_order(&frames), ["rear", "stand", "threat", "stand"]);
    assert!(frames[at].act == Act::Display && frames[at].fading, "into the display by a fade");
    // From standing: the rise, then the display's loop through a fade.
    let mut frames = b.run(&mut d, 60, STILL);
    let at = frames.len();
    frames.extend(b.run(&mut d, 90, Doing { display: true, ..STILL }));
    assert_eq!(clips_in_order(&frames[at - 1..]), ["idle", "rear", "threat"]);
    let joined = frames[at..].iter().position(|f| f.clip.as_deref() == Some("threat")).unwrap();
    assert!(frames[at + joined].fading, "the join fades: rear's end is not threat's first pose");
    assert!(frames[at..].iter().all(|f| f.act == Act::Display));
    assert!(worst_step(&frames) < SMOOTH);
}

/// A call (the body entering `calling`) plays one howl: the howl clip `howl_loops` times from
/// its start, then what it did before, however long the signal stays on. A moving caller walks
/// and an eating one grazes (the call is then over: no howl once it stops); display beats it,
/// it beats upright. Upright, it settles before it howls.
#[test]
fn a_call_plays_one_howl_where_nothing_above_it_wins() {
    for loops in [1u32, 2] {
        let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &PoseClips { howl_loops: loops, ..led() });
        let mut b = Body::new();
        b.run(&mut d, 20, STILL);
        let frames = b.run(&mut d, 60 * loops as usize + 30, Doing { calling: true, ..STILL });
        let howled = frames.iter().filter(|f| f.act == Act::Howl).count();
        assert!((howled as i64 - 60 * i64::from(loops)).abs() <= 1, "{loops} loops: howled {howled} frames");
        assert_eq!(frames[0].clip.as_deref(), Some("call"));
        assert_eq!(frames.last().unwrap().act, Act::Rest, "the signal held on is one call");
    }
    let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &led());
    let mut b = Body::new();
    b.run(&mut d, 20, STILL);
    for (doing, want) in [(Doing { v: 2.0, ..STILL }, Act::Walk), (Doing { eating: true, ..STILL }, Act::Graze), (Doing { display: true, ..STILL }, Act::Display)] {
        let frames = b.run(&mut d, 20, Doing { calling: true, ..doing });
        assert!(frames.iter().all(|f| f.act != Act::Howl), "calling while {want:?}");
        // Stopped (the call long since over): no howl.
        let after = b.run(&mut d, 90, Doing { v: 0.0, eating: false, display: false, ..STILL });
        assert!(after.iter().all(|f| f.act != Act::Howl), "after {want:?}");
    }
    // Upright and calling: it settles, then howls, then rises again.
    b.run(&mut d, 90, Doing { alert: true, ..STILL });
    let frames = b.run(&mut d, 200, Doing { alert: true, calling: true, ..STILL });
    assert_eq!(clips_in_order(&frames), ["drop", "call", "rear", "stand"]);
    assert!(worst_step(&frames) < SMOOTH);
}

/// The display plays from its signal alone: displaying and still, `threat`; not displaying,
/// the upright clip (alert) or rest.
#[test]
fn display_picks_its_clip_from_its_signal() {
    for clips in [plain(), led()] {
        let mut d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &clips);
        let mut b = Body::new();
        b.run(&mut d, 20, STILL);
        let shown = b.run(&mut d, 90, Doing { display: true, ..STILL });
        assert_eq!((shown.last().unwrap().act, shown.last().unwrap().clip.as_deref()), (Act::Display, Some("threat")));
        let alert = b.run(&mut d, 90, Doing { alert: true, ..STILL });
        assert_eq!(alert.last().unwrap().clip.as_deref(), Some("stand"));
        let moving = b.run(&mut d, 30, Doing { v: 2.0, display: true, ..STILL });
        assert_eq!(moving.last().unwrap().act, Act::Walk, "a displaying body that moves walks");
    }
}

/// The empty new fields change nothing: with no display, howl or leads named (or leads naming
/// clips the rig lacks), a body marked displaying and calling throughout shows, frame for
/// frame, what an unmarked body under a driver without the fields shows.
#[test]
fn the_empty_new_fields_change_nothing() {
    let rig = rig();
    let before = PoseClips { rest: Some(("idle".into(), 0.0)), rest_plays: true, asleep: "nap".into(), upright: "stand".into(), ..PoseClips::default() };
    let missing = PoseClips { leads: vec![lead("nap", "no-lie", "getup"), lead("stand", "rear", "no-drop"), lead("no-state", "lie", "getup")], ..before.clone() };
    for clips in [before.clone(), missing] {
        let mut old = PoseDriver::with_clips(&rig, UNIT, [None, None], &before);
        let mut new = PoseDriver::with_clips(&rig, UNIT, [None, None], &clips);
        let (mut a, mut b) = (Body::new(), Body::new());
        for doing in [STILL, Doing { asleep: true, ..STILL }, Doing { alert: true, ..STILL }, Doing { v: 2.0, ..STILL }, Doing { eating: true, ..STILL }, STILL] {
            let want = a.run(&mut old, 50, doing);
            let got = b.run(&mut new, 50, Doing { display: true, calling: true, ..doing });
            for (w, g) in want.iter().zip(&got) {
                assert_eq!((w.act, &w.clip, w.angle), (g.act, &g.clip, g.angle));
            }
        }
    }
}

#[test]
fn the_signal_names_are_kept_for_the_caller() {
    // VEILHOUND-DISPLAY: the display's signal is the sim's meeting display, not a name list:
    // only the call names are kept.
    let clips = PoseClips { howl_when: vec!["regroup_howl".into()], ..PoseClips::default() };
    let d = PoseDriver::with_clips(&rig(), UNIT, [None, None], &clips);
    assert_eq!(d.howl_when(), &["regroup_howl".to_string()][..]);
}
