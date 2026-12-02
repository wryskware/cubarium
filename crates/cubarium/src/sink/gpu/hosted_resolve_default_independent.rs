//! RESOLVE-TESTS: the independent pass over the sampling choices ("Smooth" at a render scale,
//! or "4 samples") as the hosted presenter applies them, and their meeting with the video
//! memory fit. Expectations come from the requirements, never from the code's output:
//! - the fit chooses the OUTPUT size (`FIT_SCALES` of the asked size, documented ladder); the
//!   render scale applies to whatever the fit allows: scene = round(output / ratio) per axis
//!   (round to nearest: 1707 = round(2560 / 1.5)); "4 samples" ignores the scale;
//! - the fit's notice follows the fit's step, never the sampling choice;
//! - a step down is earned by a fault: no picture shrinks without one;
//! - a change of output size restarts the resolve's history: the first frame after it is the
//!   cold frame at that size.
//! Sizes are chosen so no division lands on a tie (x.5), so the expectations hold whichever
//! way a tie is rounded. Paused, synchronous presenter: no waits, no sleeps.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::wgpu_backend::memory::GpuFault;
use cubarium_voxel::registry::Antialiasing::{FourSamples, Smooth};
use free_cam::{FitNotice, FitSchedule, FreeFit};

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
/// fit, and the fit ends whole at every choice.** A wall world in the free camera at 104 x 64
/// (fit ladder by hand: 3/4 is 78 x 48, 1/2 is 52 x 32; scenes at 67 %: 69 x 43, 52 x 32,
/// 35 x 21; at 50 %: 52 x 32, 39 x 24, 26 x 16; no ties). Faults are injected into the fit
/// (strikes 1, waits never due by themselves); a retry is made due by asking the fit's plan at
/// a later instant (time is the plan's input). Each frame: the picture is the fit's size, the
/// scene is that size over the chosen ratio (four samples: the size itself), the notice is the
/// fit's step's, and the presenter raises no error. At the end the fit is back at step 0 and
/// every choice draws the asked picture with the notice "full".
/// Defects caught: a scene sized from the asked size rather than the fit's; four samples
/// drawing at the scale; a notice tied to the scale (a scene smaller than the picture read as
/// "lower resolution"); a sampling change that resets or confuses the fit's climb.
#[test]
fn sampling_toggles_while_the_fit_steps_down_and_climbs_back_end_whole_at_every_choice() {
    let _queues = preview_queues();
    let out = (104, 64);
    let h = manual_configured("resolve-fit-toggles",
        "\n[render.fit]\nstrikes = 1\nretry_s = 1000000.0\nretry_max_s = 1000000.0\nforget_s = 1000000.0\nroom_margin = 1.0\n", out);
    let mut st = install(&h, &wall(Topology::Ring, 4));
    let fault = GpuFault::OutOfMemory("RESOLVE-TESTS allocation".into());
    let (three, half) = ((78, 48), (52, 32));
    let low = FitNotice::LowerResolution as u8;
    let check = |st: &mut SinkState, mode, ratio: f32, picture: (u32, u32), scene: (u32, u32), notice: u8, when: &str| {
        h.set_antialiasing(mode);
        h.set_render_ratio(ratio);
        let got = drawn(&h, st, when);
        assert_eq!(got, (picture, scene), "{when}: {mode:?} at ratio {ratio}: (picture, scene)");
        assert_eq!(h.stats().free_fit_notice, notice, "{when}: {mode:?} at ratio {ratio}: the notice");
    };
    let full = FitNotice::Full as u8;
    check(&mut st, Smooth, 1.5, out, (69, 43), full, "no fault yet");

    // A fault under Smooth (single-sample plants): the first step down is the 3/4 picture.
    st.free_flight.fit.failed(out, &fault, Instant::now(), String::new);
    check(&mut st, Smooth, 1.5, three, (52, 32), low, "first step down");
    check(&mut st, FourSamples, 1.5, three, three, low, "four samples at 3/4");
    check(&mut st, FourSamples, 2.0, three, three, low, "four samples ignores the scale");
    check(&mut st, Smooth, 2.0, three, (39, 24), low, "smooth 50 % at 3/4");
    check(&mut st, Smooth, 1.0, three, three, low, "smooth 100 % at 3/4");

    st.free_flight.fit.failed(three, &fault, Instant::now(), String::new);
    check(&mut st, Smooth, 1.5, half, (35, 21), low, "second step down");
    check(&mut st, Smooth, 2.0, half, (26, 16), low, "smooth 50 % at 1/2");

    // A retry due: one step back up (3/4), then toggles while there.
    let later = Instant::now() + Duration::from_secs(4_000_000);
    let _ = st.free_flight.fit.plan(out, 1, later, |_| true);
    check(&mut st, Smooth, 2.0, three, (39, 24), low, "the try back up to 3/4");
    check(&mut st, FourSamples, 2.0, three, three, low, "four samples after the climb to 3/4");
    check(&mut st, Smooth, 1.5, three, (52, 32), low, "smooth 67 % after the climb to 3/4");

    // The next retry due: back to the asked picture (single-sample plants: no plant steps).
    let later = Instant::now() + Duration::from_secs(8_000_000);
    let _ = st.free_flight.fit.plan(out, 1, later, |_| true);
    // The notice is published again once the frame is submitted: the step that frame reached.
    check(&mut st, Smooth, 1.5, out, (69, 43), full, "the try back up to the full picture");
    for (mode, ratio, scene) in [(Smooth, 1.0, out), (Smooth, 2.0, (52, 32)), (FourSamples, 2.0, out),
        (FourSamples, 1.0, out), (Smooth, 1.5, (69, 43))] {
        check(&mut st, mode, ratio, out, scene, full, "back at full quality");
    }
    assert_eq!(h.stats().free_fit_step, 0, "the fit ends at full quality");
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
