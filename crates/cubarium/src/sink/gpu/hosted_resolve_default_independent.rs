//! RESOLVE-TESTS: the independent pass over the sampling choices ("Smooth" at a render scale,
//! or "4 samples") as the hosted presenter applies them, and their meeting with the video
//! memory fit. Expectations come from the requirements, never from the code's output:
//! - the fit chooses the OUTPUT size (`FIT_SCALES` of the asked size, documented ladder); the
//!   render scale applies to whatever the fit allows: scene = round(output / ratio) per axis
//!   (round to nearest: 1707 = round(2560 / 1.5)), under "4 samples" too (AA-SETTINGS,
//!   2026-12-13: the render scale is its own setting; it was ignored under "4 samples");
//! - the fit's notice follows the fit's step, never the sampling choice;
//! - a step down is earned by a fault: no picture shrinks without one;
//! - a change of output size restarts the resolve's history: the first frame after it is the
//!   cold frame at that size.
//! Sizes are chosen so no division lands on a tie (x.5), so the expectations hold whichever
//! way a tie is rounded. Paused, synchronous presenter: no waits, no sleeps.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::wgpu_backend::memory::GpuFault;
use cubarium_voxel::registry::Antialiasing::{FourSamples, Off, Smooth};
use free_cam::{FitNotice, FitSchedule, FreeFit};
use std::sync::atomic::AtomicBool;

/// A presenter driven by hand (as `paused`) with this config's `[render.fit]` and the free
/// camera at `size`.
fn manual_configured(name: &str, fields: &str, size: (u32, u32)) -> TestHost {
    let h = host_configured(name, fields);
    h.shared.shutdown();
    h.shared.quit.store(false, Ordering::SeqCst);
    h.shared.lane.lock().quit = false;
    h.set_free(true);
    h.free_set_sync(true);
    h.free_set_size(size);
    h
}

/// One presented frame: (the picture's size, the scene target's size).
fn drawn(h: &Hosted, st: &mut SinkState, when: &str) -> ((u32, u32), (u32, u32)) {
    let f = step(h, st).unwrap_or_else(|| panic!("{when}: no frame"));
    let (surface, _) = st.sink.core.as_ref().unwrap().0.surface_texel((0, 0)).unwrap();
    ((f.width, f.height), (surface.width(), surface.height()))
}

/// **A fit step earned at "4 samples" is no smaller picture once "Smooth" is chosen.** The
/// presenter hands the fit single-sample plants under the resolve (hosted.rs `present_free`:
/// `plant_samples` is 1 when the look is temporal) and the configured supersample (2 by
/// default, `PlantMotion::supersample`) at four samples. Short of memory at four samples, the
/// fit earns step 1 (the plants' job room halved: the full picture, notice "full") or step 2
/// (plants without supersampling: the full picture, notice "lower quality"). The player then
/// chooses Smooth, which needs far less memory (a 1 / 1.5 scene, one sample). No new fault
/// came, so no step down is earned: the picture stays the asked size and the notice never
/// becomes "lower resolution".
/// Defect caught: the fit treating the now-pointless plant steps as failing and stepping DOWN
/// past them to a 3/4 picture with the "lower resolution" notice, until a retry much later.
#[test]
fn a_plant_step_earned_at_four_samples_is_no_smaller_picture_once_smooth() {
    let t0 = Instant::now();
    let asked = (2560, 1440);
    let fault = GpuFault::OutOfMemory("RESOLVE-TESTS allocation".into());
    for earned in [1usize, 2] {
        let mut fit = FreeFit::default();
        // One strike a step; retries and forgetting never due within the test.
        fit.set_schedule(FitSchedule { strikes: 1, retry_s: 1e6, retry_max_s: 1e6, forget_s: 1e6, room_margin: 1.0 });
        for _ in 0..earned {
            let s = fit.plan(asked, 2, t0, |_| true).expect("four samples draws");
            fit.failed(s.size, &fault, t0, String::new);
        }
        let s = fit.plan(asked, 2, t0, |_| true).expect("four samples draws");
        assert_eq!(s.size, asked, "fixture: step {earned} at four samples draws the full picture");
        fit.drew(t0);
        assert_eq!(fit.step(), earned, "fixture: the step earned");
        let s = fit.plan(asked, 1, t0, |_| true).expect("smooth draws something");
        assert_eq!(s.size, asked, "earned step {earned} at four samples, then Smooth with no new fault: the picture shrank (fit step {})", fit.step());
        assert!(matches!(fit.notice(), FitNotice::Full | FitNotice::LowerQuality),
            "earned step {earned}, then Smooth: the notice became {:?}", fit.notice());
    }
}

/// **Sampling toggles while the fit steps down and climbs back: every frame's sizes follow the
/// fit, a real change of sampling starts the fit afresh, and the fit ends whole at every
/// choice.** A wall world in the free camera at 104 x 64 (fit ladder by hand: 3/4 is 78 x 48,
/// 1/2 is 52 x 32; scenes at 67 %: 69 x 43, 52 x 32, 35 x 21; at 50 %: 52 x 32, 39 x 24,
/// 26 x 16; no ties). Faults are injected into the fit (strikes 1, waits never due by
/// themselves); a retry is made due by asking the fit's plan at a later instant (time is the
/// plan's input). Allocations themselves never fail here, so every real change of sampling
/// ends at step 0 (the "failing at that moment" branch is the presenter test below).
/// The expectations, by the parent's requirements of 2026-12-02 (R1-R4):
/// - every frame: the picture is the fit's size and the scene that size over the ratio, under
///   Smooth and four samples alike (AA-SETTINGS); the notice is the fit's step's (R4,
///   unchanged from main: full for the full settings and the plants' halved room, lower
///   quality for the plants unsupersampled, lower resolution for a smaller picture);
/// - a real change of sampling (the antialiasing, or the scale under either) starts afresh:
///   the asked picture, notice "full", fit step 0 (R1, R2); a fault after it steps down from
///   step 0 by the ordinary rule, never from what was learned before the change (R1);
/// - AA-SETTINGS moved R2: a scale change under four samples is a real change now (it was
///   none while four samples ignored the scale);
/// - under Smooth a fault from full quality lands on the 3/4 picture and the climb back from
///   3/4 lands on full quality, the plant steps passed over (R3); under four samples they
///   are real steps (R4);
/// - at the end, every choice draws the asked picture with the notice "full" (R1).
/// Defects caught: a scene sized from the asked size rather than the fit's; four samples
/// ignoring the scale; a notice tied to the scale (a scene smaller than the picture read as
/// "lower resolution"); a step learned under one sampling kept under another; a scale change
/// under either choice not treated as a change; failures remembered
/// across a change (the full picture known failing, the change drawing smaller); a plant step
/// drawn or noticed under Smooth.
#[test]
fn sampling_toggles_while_the_fit_steps_down_and_climbs_back_end_whole_at_every_choice() {
    let _queues = preview_queues();
    let out = (104, 64);
    let h = manual_configured("resolve-fit-toggles",
        "\n[render.fit]\nstrikes = 1\nretry_s = 1000000.0\nretry_max_s = 1000000.0\nforget_s = 1000000000.0\nroom_margin = 1.0\n", out);
    let mut st = install(&h, &wall(Topology::Ring, 4));
    let fault = GpuFault::OutOfMemory("RESOLVE-TESTS allocation".into());
    let (three, half) = ((78, 48), (52, 32));
    let (full, lowq, low) = (FitNotice::Full as u8, FitNotice::LowerQuality as u8, FitNotice::LowerResolution as u8);
    let check = |st: &mut SinkState, mode, ratio: f32, picture: (u32, u32), scene: (u32, u32), notice: u8, step: u32, when: &str| {
        h.set_antialiasing(mode);
        h.set_render_ratio(ratio);
        let got = drawn(&h, st, when);
        assert!(h.error().is_none(), "{when}: a renderer error: {:?}", h.error());
        assert_eq!(got, (picture, scene), "{when}: {mode:?} at ratio {ratio}: (picture, scene)");
        let s = h.stats();
        assert_eq!((s.free_fit_notice, s.free_fit_step), (notice, step), "{when}: {mode:?} at ratio {ratio}: (notice, fit step)");
    };
    // A fault on the frame just drawn (allocations short at that moment), charged to the fit.
    let fail = |st: &mut SinkState, at: (u32, u32)| st.free_flight.fit.failed(at, &fault, Instant::now(), String::new);
    // Make one try back up due: the plan asked at a later instant (the next frame draws it).
    let mut later = Instant::now();
    let mut retry = |st: &mut SinkState, plants: u32| {
        later += Duration::from_secs(2_000_000);
        let _ = st.free_flight.fit.plan(out, plants, later, |_| true);
    };
    check(&mut st, Smooth, 1.5, out, (69, 43), full, 0, "no fault yet");

    // R4, no change: a fault under Smooth lands on the 3/4 picture (R3: past the plant steps);
    // the scale divides the fitted size, and the picture stays while nothing changes.
    fail(&mut st, out);
    check(&mut st, Smooth, 1.5, three, (52, 32), low, 3, "first step down under Smooth 67 %");
    check(&mut st, Smooth, 1.5, three, (52, 32), low, 3, "Smooth 67 %, no change: the fitted picture stays");

    // R1: four samples chosen: a real change, afresh at the asked picture; the scale kept
    // divides it (AA-SETTINGS).
    check(&mut st, FourSamples, 1.5, out, (69, 43), full, 0, "four samples chosen while at 3/4");
    // R4 under four samples: the plant steps are real (the full picture, notices full then
    // lower quality), then the 3/4 picture; the scene is the picture over the ratio.
    let plants = st.sink.free_plant_supersample();
    assert!(plants >= 2, "fixture: the plants' configured supersample is {plants}; the plant steps need 2 or more");
    fail(&mut st, out);
    check(&mut st, FourSamples, 1.5, out, (69, 43), full, 1, "four samples 67 %, the plants' room halved");
    fail(&mut st, out);
    check(&mut st, FourSamples, 1.5, out, (69, 43), lowq, 2, "four samples 67 %, the plants unsupersampled");
    fail(&mut st, out);
    check(&mut st, FourSamples, 1.5, three, (52, 32), low, 3, "four samples 67 % at 3/4");
    // R2 (AA-SETTINGS): a scale change under four samples is a real change: afresh.
    check(&mut st, FourSamples, 1.0, out, out, full, 0, "four samples 100 % chosen while at 3/4");
    fail(&mut st, out);
    check(&mut st, FourSamples, 1.0, out, out, full, 1, "four samples 100 %, the plants' room halved");
    fail(&mut st, out);
    check(&mut st, FourSamples, 1.0, out, out, lowq, 2, "four samples 100 %, the plants unsupersampled");
    fail(&mut st, out);
    check(&mut st, FourSamples, 1.0, three, three, low, 3, "four samples 100 % at 3/4");
    fail(&mut st, three);
    check(&mut st, FourSamples, 1.0, half, half, low, 4, "four samples at 1/2");
    retry(&mut st, plants);
    check(&mut st, FourSamples, 1.0, three, three, low, 3, "four samples: the try back up to 3/4");

    // R1: Smooth 50 % chosen: afresh, the asked picture over its 52 x 32 scene, notice full
    // (a scene smaller than the picture is no lower resolution).
    check(&mut st, Smooth, 2.0, out, (52, 32), full, 0, "Smooth 50 % chosen while at 3/4");
    // R1 + R3: a fault now steps down from step 0 by the ordinary rule, to the 3/4 picture.
    fail(&mut st, out);
    check(&mut st, Smooth, 2.0, three, (39, 24), low, 3, "a fault after the change: 3/4 at 50 %");
    fail(&mut st, three);
    check(&mut st, Smooth, 2.0, half, (26, 16), low, 4, "1/2 at 50 %");
    // R1: a scale change under Smooth is a real change: afresh.
    check(&mut st, Smooth, 1.5, out, (69, 43), full, 0, "Smooth 67 % chosen while at 1/2");
    check(&mut st, Smooth, 1.0, out, out, full, 0, "Smooth 100 % chosen");
    // The climb under Smooth (R3): from 1/2 to 3/4, then from 3/4 to full in one move.
    fail(&mut st, out);
    check(&mut st, Smooth, 1.0, three, three, low, 3, "Smooth 100 % at 3/4");
    fail(&mut st, three);
    check(&mut st, Smooth, 1.0, half, half, low, 4, "Smooth 100 % at 1/2");
    retry(&mut st, 1);
    check(&mut st, Smooth, 1.0, three, three, low, 3, "the try back up to 3/4");
    retry(&mut st, 1);
    check(&mut st, Smooth, 1.0, out, out, full, 0, "the try back up to the full picture, past the plant steps");

    // R1: every choice at the end draws the asked picture at full quality.
    for (mode, ratio, scene) in [(Smooth, 1.5, (69, 43)), (Smooth, 2.0, (52, 32)), (FourSamples, 2.0, (52, 32)),
        (FourSamples, 1.0, out), (Off, 1.5, (69, 43)), (Off, 1.0, out), (Smooth, 1.0, out), (Smooth, 1.5, (69, 43))] {
        check(&mut st, mode, ratio, out, scene, full, 0, "back at full quality");
    }
}

/// **A change of output size at 67 % and 50 % restarts the resolve's history.** The paused
/// wall world; each size's cold frame (the first after a history restart: no previous frame,
/// so the jitter starts at its first phase) is taken first, then frames at another size build
/// history, then the first size again must be exactly its cold frame: no pixel of the other
/// size's history survives. At 67 % the two sizes 94 x 64 and 95 x 65 share one scene, 63 x 43
/// (94 / 1.5 = 62.67, 95 / 1.5 = 63.33, 64 / 1.5 = 42.67, 65 / 1.5 = 43.33: non-whole in both
/// axes, no ties), so only the output size tells them apart (a monitor or DPI handoff of one
/// pixel). Also 101 x 59 (67.33, 39.33: scene 67 x 39). At 50 % 98 x 62 and 96 x 64 (scenes
/// 49 x 31 and 48 x 32). The fixture is shown sensitive: the second frame at a size differs
/// from its cold frame (history matters there).
/// Defects caught: a resolve kept across an output change because its scene size matched
/// (history of the old grid read on the new); a scene rounded other than to nearest.
#[test]
fn an_output_size_change_at_67_and_50_percent_restarts_the_history() {
    let _queues = preview_queues();
    let h = paused();
    let mut st = install(&h, &wall(Topology::Ring, 4));
    h.set_antialiasing(Smooth);
    let frame = |st: &mut SinkState, size: (u32, u32), scene: (u32, u32), when: &str| -> Vec<u8> {
        h.free_set_size(size);
        let f = step(&h, st).unwrap_or_else(|| panic!("{when}: no frame"));
        assert_eq!((f.width, f.height), size, "{when}: the picture");
        let (surface, _) = st.sink.core.as_ref().unwrap().0.surface_texel((0, 0)).unwrap();
        assert_eq!((surface.width(), surface.height()), scene, "{when}: the scene at {size:?}");
        assert!(f.rgba.chunks_exact(4).any(|p| p != &f.rgba[..4]), "{when}: an empty picture");
        f.rgba
    };
    for (ratio, a, scene_a, b, scene_b) in [
        (1.5, (94, 64), (63, 43), (95, 65), (63, 43)),
        // b differs from the last size drawn above, so its first frame is cold too.
        (1.5, (101, 59), (67, 39), (95, 65), (63, 43)),
        (2.0, (98, 62), (49, 31), (96, 64), (48, 32)),
    ] {
        h.set_render_ratio(ratio);
        let cold_b = frame(&mut st, b, scene_b, "cold at b");
        let cold_a = frame(&mut st, a, scene_a, "cold at a");
        let second = frame(&mut st, a, scene_a, "history at a");
        assert_ne!(differing(&second, &cold_a), 0, "fixture at ratio {ratio}: the second frame at {a:?} must differ from its cold frame");
        frame(&mut st, a, scene_a, "more history at a");
        compare(&frame(&mut st, b, scene_b, "back to b"), &cold_b, &format!("ratio {ratio}: {a:?} -> {b:?}"));
        frame(&mut st, b, scene_b, "history at b");
        compare(&frame(&mut st, a, scene_a, "back to a"), &cold_a, &format!("ratio {ratio}: {b:?} -> {a:?}"));
    }
}

/// **The same through the presenter: a plant step earned at 4 samples, then Smooth.** The
/// app's chain (hosted.rs `present_free` hands the fit the plants' configured supersample at
/// four samples and 1 under the resolve). At 104 x 64 and four samples one fault earns step 1
/// (the full picture, notice "full"); Smooth at 67 % is then chosen with no new fault: the
/// picture stays 104 x 64 over a 69 x 43 scene and the notice is not "lower resolution".
#[test]
fn through_the_presenter_smooth_after_an_earned_plant_step_keeps_the_full_picture() {
    let _queues = preview_queues();
    let out = (104, 64);
    let h = manual_configured("resolve-fit-plants",
        "\n[render.fit]\nstrikes = 1\nretry_s = 1000000.0\nretry_max_s = 1000000.0\nforget_s = 1000000.0\nroom_margin = 1.0\n", out);
    let mut st = install(&h, &wall(Topology::Ring, 4));
    h.set_antialiasing(FourSamples);
    assert_eq!(drawn(&h, &mut st, "four samples"), (out, out));
    let plants = st.sink.free_plant_supersample();
    assert!(plants >= 2, "fixture: the plants' configured supersample is {plants}; the plant steps need 2 or more");
    st.free_flight.fit.failed(out, &GpuFault::OutOfMemory("RESOLVE-TESTS allocation".into()), Instant::now(), String::new);
    assert_eq!(drawn(&h, &mut st, "four samples, step 1"), (out, out));
    assert_eq!(h.stats().free_fit_notice, FitNotice::Full as u8, "fixture: step 1 is the same picture");
    h.set_antialiasing(Smooth);
    h.set_render_ratio(1.5);
    let got = drawn(&h, &mut st, "smooth after step 1");
    let s = h.stats();
    assert_eq!(got, (out, (69, 43)), "Smooth after an earned plant step, no new fault (fit step {})", s.free_fit_step);
    assert_ne!(s.free_fit_notice, FitNotice::LowerResolution as u8, "Smooth after an earned plant step: the notice");
}

/// The fail hook cleared on drop (a failed test too).
struct Unhook(Arc<cubarium_gpu::Gpu>);
impl Drop for Unhook {
    fn drop(&mut self) {
        self.0.set_fail_hook(None);
    }
}

/// One presenter pass that may fault: never a renderer error; the frame handed over, if any,
/// and the size the fit planned for the pass.
fn pass(h: &Hosted, st: &mut SinkState, when: &str) -> (Option<HostedFrame>, (u32, u32)) {
    let mut frames = Vec::new();
    if let Err(e) = h.shared.present_free(st, &mut frames) {
        panic!("{when}: a renderer error: {e:#}");
    }
    assert!(h.error().is_none(), "{when}: a renderer error: {:?}", h.error());
    assert!(frames.len() <= 1, "{when}: one frame a pass");
    let mut planned = (0, 0);
    h.with_free(|f| planned = f.drawn);
    (frames.pop(), planned)
}

/// **RESOLVE-TESTS-2: through the presenter, a real fault after a fresh start is charged by the
/// ordinary rule, and the fit ends whole with no input.** The parent's R1 (2026-12-02): a change
/// of sampling starts the fit afresh (step 0, failures, strikes and retry schedule cleared); if
/// memory is still short the next frames fault and the fit steps down again by its ordinary
/// rule, a new episode with one first-fault line, never a renderer error. R3: under Smooth the
/// plant steps are passed over both ways and never logged.
/// The wall world at 104 x 64 through `present_free` (paused, synchronous), every core colour
/// image failing through the device's fail hook; strikes 2, waits never due by themselves (a
/// try back up is made due by the plan asked at a later instant: time is the plan's input, no
/// resize, camera or sampling change). Four samples, short: two faults at each of the full
/// settings, the halved plant room and the plants unsupersampled, then the 3/4 picture, which
/// takes one strike (planned sizes by hand: 104 x 64 six times, then 78 x 48). Smooth 67 % is
/// chosen with the failures still on: the frames planned are the full picture twice (afresh:
/// step 0, its strikes from 0), the 3/4 picture twice, each a fault counted in the stats; then
/// the failures stop: the 1/2 picture draws (52 x 32 over a 35 x 21 scene), one try up draws
/// 3/4 (scene 52 x 32), the next draws the full picture over its 69 x 43 scene, notice "full",
/// fit step 0. The log from the change: the fresh start, then one first-fault line naming the
/// 104 x 64 frame at step 1, no plant step, and "full quality again" last.
/// Defects caught: the strike earned at 3/4 before the change carried over (the full picture
/// planned once, not twice); failures learned under four samples kept (the full picture never
/// planned); the episode carried over (no first-fault line); a plant step charged under Smooth.
#[test]
fn through_the_presenter_a_fault_after_a_fresh_start_steps_down_by_the_ordinary_rule_and_ends_whole() {
    let _queues = preview_queues();
    let out = (104, 64);
    let (three, half) = ((78, 48), (52, 32));
    let h = manual_configured("resolve-fit-fresh-fault",
        "\n[render.fit]\nstrikes = 2\nretry_s = 1000000.0\nretry_max_s = 1000000.0\nforget_s = 1000000000.0\nroom_margin = 1.0\n", out);
    h.set_antialiasing(FourSamples);
    let mut st = install(&h, &wall(Topology::Ring, 4));
    assert_eq!(drawn(&h, &mut st, "four samples"), (out, out));
    let plants = st.sink.free_plant_supersample();
    assert!(plants >= 2, "fixture: the plants' configured supersample is {plants}; the plant steps need 2 or more");
    let gpu = st.sink.gpu.clone();
    gpu.take_errors();
    let failing = Arc::new(AtomicBool::new(true));
    let on = failing.clone();
    gpu.set_fail_hook(Some(Arc::new(move |_: &cubarium_gpu::Gpu, label: &str, _| on.load(Ordering::SeqCst) && label == "core colour")));
    let _unhook = Unhook(gpu.clone());
    // The picture's images made again by the next frame (as after a resize), so the hook fires.
    st.sink.core.as_mut().unwrap().0.release_targets();
    st.free_drawn = None;

    let mut planned = vec![];
    for i in 0..7 {
        let (frame, p) = pass(&h, &mut st, "four samples, short");
        assert!(frame.is_none(), "four samples pass {i}: a frame while every colour image fails");
        planned.push(p);
    }
    assert_eq!(planned, [out, out, out, out, out, out, three], "fixture: four samples steps down two strikes a step");
    assert_eq!(h.stats().free_fit_step, 3, "fixture: four samples at the 3/4 picture, one strike there");
    let _ = h.take_fit_notes();
    let faults = h.stats().free_faults;

    h.set_antialiasing(Smooth);
    h.set_render_ratio(1.5);
    let mut planned = vec![];
    for i in 0..4 {
        let (frame, p) = pass(&h, &mut st, "Smooth, still short");
        assert!(frame.is_none(), "Smooth pass {i}: a frame while every colour image fails");
        planned.push(p);
    }
    let mut notes = h.take_fit_notes();
    assert_eq!(planned, [out, out, three, three], "after the change: afresh at full, then two strikes a step past the plant steps: {notes:?}");
    assert_eq!(h.stats().free_faults - faults, 4, "every fault after the change is charged");
    assert_eq!(h.stats().free_fit_step, 4, "two strikes at 3/4: the 1/2 picture next");

    failing.store(false, Ordering::SeqCst);
    let mut later = Instant::now();
    let mut retry = |st: &mut SinkState| {
        later += Duration::from_secs(2_000_000);
        let _ = st.free_flight.fit.plan(out, 1, later, |_| true);
    };
    let low = FitNotice::LowerResolution as u8;
    assert_eq!(drawn(&h, &mut st, "memory freed: 1/2"), (half, (35, 21)));
    assert_eq!((h.stats().free_fit_notice, h.stats().free_fit_step), (low, 4), "at 1/2");
    retry(&mut st);
    assert_eq!(drawn(&h, &mut st, "the try up to 3/4"), (three, (52, 32)));
    assert_eq!((h.stats().free_fit_notice, h.stats().free_fit_step), (low, 3), "at 3/4");
    retry(&mut st);
    assert_eq!(drawn(&h, &mut st, "the try up to full"), (out, (69, 43)), "the climb from 3/4 lands on full quality");
    assert_eq!((h.stats().free_fit_notice, h.stats().free_fit_step), (FitNotice::Full as u8, 0), "whole again");
    notes.extend(h.take_fit_notes());
    for n in &notes {
        eprintln!("RESOLVE-TESTS-2 log: {n}");
    }
    assert!(notes.first().is_some_and(|n| n.contains("starts again at full quality")), "the fresh start is logged first: {notes:?}");
    let first: Vec<&String> = notes.iter().filter(|n| n.contains("free-camera frame at")).collect();
    assert_eq!(first.len(), 1, "one first-fault line for the new episode: {notes:?}");
    assert!(first[0].contains("104x64") && first[0].contains("step 1,"), "the new episode's first fault is the full picture at step 1: {notes:?}");
    assert!(!notes.iter().any(|n| n.contains("job room") || n.contains("without supersampling")), "a plant step under Smooth: {notes:?}");
    assert!(notes.last().is_some_and(|n| n.contains("full quality again")), "the episode ends with full quality again: {notes:?}");
    assert_eq!(gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}
