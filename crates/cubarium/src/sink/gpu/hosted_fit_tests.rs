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
#[test]
fn allocations_failing_for_a_while_end_with_the_full_picture_and_its_log() {
    let _queues = preview_queues();
    let Ok(gpu) = warm::shared_gpu() else {
        eprintln!("skipped: no GPU device");
        return;
    };
    // Two strikes as configured by default; short waits so the test runs in seconds.
    let host = host_configured("vram-fit", "\n[render.fit]\nstrikes = 2\nretry_s = 0.2\nretry_max_s = 0.8\nforget_s = 120.0\n");
    let c = Config { width: 32, height: 12, depth: 24, ..Config::default() };
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world: terrain(&c), flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    until(&host, Duration::from_secs(90), "the first free frame", || host.take_frame().filter(|f| f.free).map(|_| ()));
    let mut notes: Vec<String> = host.take_fit_notes();
    assert!(notes.is_empty(), "notes before any fault: {notes:?}");

    let failing = Arc::new(AtomicBool::new(true));
    let fails = failing.clone();
    gpu.set_fail_hook(Some(Arc::new(move |_: &cubarium_gpu::Gpu, label: &str, _| fails.load(Ordering::SeqCst) && label == "core colour")));
    let _hook = Hook(gpu.clone());
    let asked = (120, 80);
    host.free_set_size(asked);
    until(&host, Duration::from_secs(30), "the fit stepping down to nothing", || {
        while host.take_frame().is_some() {}
        notes.extend(host.take_fit_notes());
        (host.stats().free_fit_notice == free_cam::FitNotice::Nothing as u8).then_some(())
    });
    let faults = host.stats().free_faults;
    assert!(faults >= 2 * 7, "two strikes at each of the seven steps: {faults} faults");

    failing.store(false, Ordering::SeqCst);
    let stopped = Instant::now();
    let mut sizes = vec![];
    let last = until(&host, Duration::from_secs(30), "the full picture back", || {
        notes.extend(host.take_fit_notes());
        let f = host.take_frame().filter(|f| f.free)?;
        sizes.push((f.width, f.height));
        let s = host.stats();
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
}
