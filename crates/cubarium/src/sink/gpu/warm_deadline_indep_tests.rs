//! TEST-WAITS (independent pass): the renderer tests' [`Deadline`] does not count the time
//! this process spends compiling render core pipelines, and still expires for real waiting.
//! No GPU: the compile is stood in by [`compiling`] around a held closure (on this thread,
//! or on another thread held open by a channel), which is what a free camera's inline core
//! compile goes through. The clock is the real one (the type takes no other), so the bounds
//! are a few hundred milliseconds with margins several times any scheduling delay; a busy
//! machine can only make a wait look longer, never a compile shorter. Each test needs a
//! process of its own (nextest): the compile counters are process-wide.
#![forbid(unsafe_code)]

use super::*;

const MS: Duration = Duration::from_millis(1);

/// **Real waiting expires the deadline.** Not passed at once; passed after twice its span
/// with no compile. Rejects a deadline that never expires or one already expired.
#[test]
fn deadline_indep_real_waiting_expires_it() {
    let mut d = Deadline::after(100 * MS);
    assert!(!d.passed(), "passed at once");
    std::thread::sleep(200 * MS);
    assert!(d.passed(), "200 ms of plain waiting and a 100 ms deadline has not passed");
}

/// **A compile run on the waiting thread between two looks is not counted; the waiting
/// after it is.** A 100 ms deadline; a 400 ms compile on this thread (a synchronous sink's
/// first frame compiling its core): not passed, though 4 spans of wall time went by. Then
/// 250 ms of plain waiting: passed. Rejects a deadline that counts the compile (passed after
/// it) and one that stops for good after a compile.
#[test]
fn deadline_indep_a_compile_on_the_waiting_thread_is_not_counted() {
    let mut d = Deadline::after(100 * MS);
    compiling(|| std::thread::sleep(400 * MS));
    assert!(!d.passed(), "a 400 ms compile counted against a 100 ms wait");
    std::thread::sleep(250 * MS);
    assert!(d.passed(), "250 ms of waiting after the compile and a 100 ms deadline has not passed");
}

/// **A compile in progress on another thread stops the clock for as long as it runs, and
/// the clock runs again once it ends.** A compile is held open on a thread; a 100 ms
/// deadline then sees 300 ms pass (looked at twice) without passing. The compile released
/// and joined, a look straight away: not passed (no real waiting yet). Then 300 ms of plain
/// waiting: passed. Rejects a deadline blind to a compile on another thread (the claimed
/// core or LIVE build of a presenter) and one that stays stopped after it ends.
#[test]
fn deadline_indep_a_compile_on_another_thread_stops_the_clock_while_it_runs() {
    let (started_tx, started) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let compile = std::thread::spawn(move || {
        compiling(|| {
            started_tx.send(()).unwrap();
            let _ = held.recv_timeout(Duration::from_secs(30));
        })
    });
    started.recv_timeout(Duration::from_secs(10)).expect("the stand-in compile started");
    assert!(core_building(), "a compile held open is in progress");
    let mut d = Deadline::after(100 * MS);
    std::thread::sleep(150 * MS);
    assert!(!d.passed(), "150 ms of compile counted");
    std::thread::sleep(150 * MS);
    assert!(!d.passed(), "300 ms of compile counted");
    release.send(()).unwrap();
    compile.join().unwrap();
    assert!(!core_building());
    assert!(!d.passed(), "passed with no real waiting since the compile ended");
    std::thread::sleep(300 * MS);
    assert!(d.passed(), "300 ms of waiting after the compile and a 100 ms deadline has not passed");
}
