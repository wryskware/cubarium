//! VRAM-FIT: the hosted presenter (the app's renderer, on its own thread) when the free
//! camera's allocations fail for a while and then succeed again: end to end through
//! `present_free`, the fit's schedule read from the renderer's config (`[render.fit]`), its
//! stats and the log lines the app takes ([`Hosted::take_fit_notes`]). Failures are injected
//! through the shared device's fail hook, as in `free_fit_tests`. GPU; skips without a device.
#![forbid(unsafe_code)]

use super::*;
use std::sync::atomic::AtomicBool;

/// The hook on the shared device for the test's life (cleared on drop, a failed test too).
struct Hook(Arc<cubarium_gpu::Gpu>);
impl Drop for Hook {
    fn drop(&mut self) {
        self.0.set_fail_hook(None);
    }
}

/// **The picture comes back by itself at full size, with the log the app writes.** A still
/// world in the free camera at 96 x 64, then the view set to 120 x 80 while every core colour
/// image fails: the presenter steps down to drawing nothing (stats: the notice "nothing").
/// The failures stop with nothing else asked (no resize, no camera put away): within the
/// schedule's waits the fit climbs back, frames arrive again, and the last is at the asked
/// 120 x 80 with the fit at full quality. The app's log lines: the first fault naming the
/// allocation, step changes down and up, and "full quality again"; printed for the record.
/// RESOLVE-TESTS-2: the whole seven-step ladder is the "4 samples" path, chosen by name
/// (the default is Smooth since RESOLVE-DEFAULT); the Smooth arm is the next test.
#[test]
fn allocations_failing_for_a_while_end_with_the_full_picture_and_its_log() {
    // Two strikes at each of the seven drawing steps (full, the plants' halved room, the
    // plants unsupersampled, 3/4, 1/2, 1/3, 1/4): 14 faults to reach nothing.
    let Some(run) = ladder_to_nothing_and_back("vram-fit", "antialiasing = 'four_samples'\n", 2) else { return };
    assert!(run.faults >= 2 * 7, "two strikes at each of the seven steps: {} faults", run.faults);
}

/// **RESOLVE-TESTS-2: the same under "Smooth": the plant steps are passed over.** Requirement 3
/// (parent's decision, 2026-12-02): under Smooth the plants are single-sample, so the two
/// plant steps change nothing; they are never a failure, never shown as a notice of their
/// own, and passed over in one move both ways. So nothing is reached after the strikes of the
/// steps that change something: full, 3/4, 1/2, 1/3, 1/4 (five), times the strikes knob, set
/// here to 3 so the count tells the two ladders apart (5 x 3 = 15; with the plant steps
/// charged it would be 7 x 3 = 21). The count is read in the same stats snapshot that first
/// shows "nothing"; a try back up from nothing (0.2 s, doubling to 0.8 s) adds one fault each,
/// so the bound below 21 leaves room for a few if the poll is late, never for the plant steps.
/// No log line and no notice of a plant step, down or back up.
#[test]
fn under_smooth_allocations_failing_for_a_while_pass_over_the_plant_steps_and_end_whole() {
    let strikes = 3;
    let Some(run) = ladder_to_nothing_and_back("vram-fit-smooth", "antialiasing = 'smooth'\ntaa_render_ratio = 1.5\n", strikes) else { return };
    let changing = 5;
    assert!(run.faults >= changing * strikes && run.faults < 7 * strikes,
        "strikes {strikes} at each of the {changing} steps that change the picture under Smooth: {} faults", run.faults);
    let plant = |n: &&String| n.contains("job room") || n.contains("without supersampling");
    let shown: Vec<&String> = run.notes.iter().filter(plant).collect();
    assert!(shown.is_empty(), "a plant step logged under Smooth: {shown:?}");
    assert!(!run.notices.contains(&(free_cam::FitNotice::LowerQuality as u8)), "the plant step's notice shown under Smooth: {:?}", run.notices);
}

/// What [`ladder_to_nothing_and_back`] saw: the faults when "nothing" was first published,
/// the log lines of the episode, and every notice published on the way.
struct Ladder {
    faults: u64,
    notes: Vec<String>,
    notices: Vec<u8>,
}

/// The episode of the two tests above: `light` chooses the sampling, `strikes` the fit's
/// strikes (the waits short so the test runs in seconds). `None`: no device.
fn ladder_to_nothing_and_back(name: &str, light: &str, strikes: u64) -> Option<Ladder> {
    let _queues = preview_queues();
    let Ok(gpu) = warm::shared_gpu() else {
        eprintln!("skipped: no GPU device");
        return None;
    };
    let host = host_configured(name, &format!("{light}\n[render.fit]\nstrikes = {strikes}\nretry_s = 0.2\nretry_max_s = 0.8\nforget_s = 120.0\n"));
    let c = Config { width: 32, height: 12, depth: 24, ..Config::default() };
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world: terrain(&c), flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    until(&host, Duration::from_secs(90), "the first free frame", || host.take_frame().filter(|f| f.free).map(|_| ()));
    // BLANK-START: the render core's own lines (a build begun and finished, a compile set back)
    // arrive in the same queue and are no fault.
    let mut notes: Vec<String> = host.take_fit_notes();
    notes.retain(|n| !n.starts_with("render core") && !n.starts_with("render warm-up"));
    assert!(notes.is_empty(), "notes before any fault: {notes:?}");

    let failing = Arc::new(AtomicBool::new(true));
    let fails = failing.clone();
    gpu.set_fail_hook(Some(Arc::new(move |_: &cubarium_gpu::Gpu, label: &str, _| fails.load(Ordering::SeqCst) && label == "core colour")));
    let _hook = Hook(gpu.clone());
    let asked = (120, 80);
    host.free_set_size(asked);
    let mut notices = vec![];
    let faults = until(&host, Duration::from_secs(30), "the fit stepping down to nothing", || {
        while host.take_frame().is_some() {}
        notes.extend(host.take_fit_notes());
        let s = host.stats();
        notices.push(s.free_fit_notice);
        (s.free_fit_notice == free_cam::FitNotice::Nothing as u8).then_some(s.free_faults)
    });

    failing.store(false, Ordering::SeqCst);
    let stopped = Instant::now();
    let mut sizes = vec![];
    let last = until(&host, Duration::from_secs(30), "the full picture back", || {
        notes.extend(host.take_fit_notes());
        let f = host.take_frame().filter(|f| f.free)?;
        sizes.push((f.width, f.height));
        let s = host.stats();
        notices.push(s.free_fit_notice);
        (s.free_fit_step == 0 && s.free_fit_notice == free_cam::FitNotice::Full as u8 && (f.width, f.height) == asked).then_some(f)
    });
    let back_s = stopped.elapsed().as_secs_f64();
    notes.extend(host.take_fit_notes());
    for n in &notes {
        eprintln!("VRAM-FIT log: {n}");
    }
    eprintln!("VRAM-FIT: {faults} faults; full picture back {back_s:.2} s after the failures stopped; frame sizes on the way {sizes:?}");
    assert_eq!((last.width, last.height), asked);
    assert!(notes.first().is_some_and(|n| n.contains("failed") && n.contains("core colour")), "the first line names the fault and the allocation: {notes:?}");
    assert!(notes.iter().any(|n| n.contains("drawing nothing") || n.contains("nothing (the last picture stays)")), "a line for the step to nothing: {notes:?}");
    assert!(notes.iter().any(|n| n.contains("back up to")), "a line for a step back up: {notes:?}");
    assert!(notes.last().is_some_and(|n| n.contains("full quality again")), "the episode ends with full quality again: {notes:?}");
    assert!(notes.iter().all(|n| !n.contains('\n')), "each entry is one line: {notes:?}");
    assert!(notes.len() < 40,"a few lines an episode, never one a frame: {} lines", notes.len());
    host.set_free(false);
    Some(Ladder { faults, notes, notices })
}

// --- VRAM-FIT-TESTS: the independent pass ---------------------------------------------------

/// The fit's notice the presenter last published.
fn notice(host: &Hosted) -> u8 {
    host.stats().free_fit_notice
}

/// **VRAM-FIT-TESTS: a steady view short of memory for a while comes back whole on its own.**
/// The shape of the session that crashed: one window size the whole time, a world that does
/// not move (a still world, no input during the shortage or after it), memory short for
/// longer than many retries, then free again. The free camera is drawn at 96 x 64, put
/// away (its picture's images freed, the core kept) and put back at the same size while
/// every allocation of the core and the fit's headroom probe fails: the presenter steps down
/// to drawing nothing. The shortage is held 6 s, then ends with nothing else asked.
///
/// Expectations, from the requirement (the schedule given explicitly: retries from 0.02 s,
/// at most 0.1 s apart; remembered failures never expire within the test):
/// - while short: no free frame is handed over (nothing invalid is shown), no renderer
///   error, the notice stays "nothing", the fit keeps trying (each failed try is a fault in
///   the stats: at most 0.1 s apart over 6 s is about 60; at least 10 asked), and no log line
///   is written for a failed try (requirement 5: lines per step change, never per frame);
/// - once memory frees: the full-quality frame at the asked size within 3 s. With the cap
///   honoured that is the 0.1 s wait and seven climbs of 0.02 s plus a frame each, well
///   under a second; a backoff that kept doubling past its cap (0.02 s x 2^n) would have its
///   next try about 10 s after the shortage began, over 4 s after it ended;
/// - the whole episode's log: at most one line for the first fault and one per step change
///   (seven down, seven back up): 15.
///
/// Then a second shortage, and the free camera put away during it: the notice is gone
/// (today's view draws at full quality).
#[test]
fn a_steady_view_short_of_memory_for_a_while_comes_back_whole_on_its_own() {
    let _queues = preview_queues();
    let Ok(gpu) = warm::shared_gpu() else {
        eprintln!("skipped: no GPU device");
        return;
    };
    let host = host_configured("vram-fit-steady", "\n[render.fit]\nstrikes = 2\nretry_s = 0.02\nretry_max_s = 0.1\nforget_s = 1000000.0\nroom_margin = 1.0\n");
    let c = Config { width: 32, height: 12, depth: 24, ..Config::default() };
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world: terrain(&c), flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    let t0 = Instant::now();
    let phase = |what: &str| eprintln!("VRAM-FIT-TESTS phase at {:.2} s: {what}", t0.elapsed().as_secs_f64());
    // The window's size: the free camera starts at the host's screen size each time it is
    // turned on, and no other size is ever asked.
    let asked = (96, 64);
    host.set_free(true);
    until(&host, Duration::from_secs(90), "a free frame at the asked size", || host.take_frame().filter(|f| f.free && (f.width, f.height) == asked).map(|_| ()));
    let put_away = |what: &str| {
        host.set_free(false);
        until(&host, Duration::from_secs(30), what, || host.take_frame().filter(|f| !f.free).map(|_| ()));
    };
    phase("free frame at the asked size drawn");
    put_away("today's view after the free camera was put away");
    let _ = host.take_fit_notes();

    let failing = Arc::new(AtomicBool::new(true));
    let fails = failing.clone();
    gpu.set_fail_hook(Some(Arc::new(move |_: &cubarium_gpu::Gpu, label: &str, _| {
        fails.load(Ordering::SeqCst) && (label.starts_with("core ") || label == "fit headroom probe")
    })));
    let _hook = Hook(gpu.clone());
    host.set_free(true);
    let mut notes: Vec<String> = Vec::new();
    until(&host, Duration::from_secs(30), "the fit stepping down to nothing", || {
        while host.take_frame().is_some() {}
        notes.extend(host.take_fit_notes());
        (notice(&host) == free_cam::FitNotice::Nothing as u8).then_some(())
    });
    phase("down to nothing");
    let faults_at_nothing = host.stats().free_faults;
    let notes_at_nothing = notes.len();
    let held = Instant::now();
    let mut free_frames = 0;
    while held.elapsed() < Duration::from_secs(6) {
        if let Some(e) = host.error() {
            panic!("the renderer failed while memory was short: {e}");
        }
        while let Some(f) = host.take_frame() {
            free_frames += usize::from(f.free);
        }
        notes.extend(host.take_fit_notes());
        assert_eq!(notice(&host), free_cam::FitNotice::Nothing as u8, "the notice left 'nothing' while memory stayed short");
        std::thread::sleep(Duration::from_millis(5));
    }
    let tries = host.stats().free_faults - faults_at_nothing;
    assert_eq!(free_frames, 0, "free frames handed over while every core allocation failed");
    assert!(tries >= 10, "the fit stopped trying while memory stayed short: {tries} failed tries in 6 s");
    // The step down to nothing is published to the stats a moment before its line is queued:
    // that one line may be read during the hold. Any other line there is a failed try's.
    let held_lines: Vec<&String> = notes[notes_at_nothing..].iter().filter(|n| !(n.contains("nothing") && n.contains("from now on"))).collect();
    assert!(held_lines.is_empty(), "failed tries wrote log lines ({tries} tries): {held_lines:?}");

    phase("held; memory freed");
    failing.store(false, Ordering::SeqCst);
    let stopped = Instant::now();
    until(&host, Duration::from_secs(30), "the full picture back", || {
        notes.extend(host.take_fit_notes());
        let f = host.take_frame().filter(|f| f.free)?;
        let s = host.stats();
        (s.free_fit_step == 0 && s.free_fit_notice == free_cam::FitNotice::Full as u8 && (f.width, f.height) == asked).then_some(())
    });
    let back_s = stopped.elapsed().as_secs_f64();
    notes.extend(host.take_fit_notes());
    for n in &notes {
        eprintln!("VRAM-FIT-TESTS log: {n}");
    }
    eprintln!("VRAM-FIT-TESTS: {tries} failed tries while short; full picture back {back_s:.2} s after memory freed");
    assert!(back_s < 3.0, "the full picture came back {back_s:.2} s after memory freed (the longest wait is 0.1 s)");
    assert!(notes.len() <= 1 + 2 * (free_cam::FIT_STEPS - 1), "{} log lines for one episode: {notes:?}", notes.len());

    phase("full picture back");
    // A second shortage, and the free camera put away during it.
    put_away("today's view before the second shortage");
    failing.store(true, Ordering::SeqCst);
    host.set_free(true);
    until(&host, Duration::from_secs(30), "the notice up in the second shortage", || {
        while host.take_frame().is_some() {}
        (notice(&host) != free_cam::FitNotice::Full as u8).then_some(())
    });
    phase("second shortage: notice up");
    host.set_free(false);
    until(&host, Duration::from_secs(10), "the notice gone with the free camera put away", || {
        while host.take_frame().is_some() {}
        (notice(&host) == free_cam::FitNotice::Full as u8).then_some(())
    });
    failing.store(false, Ordering::SeqCst);
}
