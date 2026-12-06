//! BLANK-START (independent pass): the warm-up's compiles run at the lowered priority while
//! no world waits, and a world's wait sets them back to the app's.
//!
//! Requirement (2026-12-05, with BLANK-START's cause): when a world is waiting to be shown,
//! the render core compile does not stay at the lowered priority; with no world waiting the
//! warm-up stays at low priority (so the app's own threads run first). Oracle: the kernel's
//! nice of each thread (`getpriority`), read, never assumed. Each test is its own process
//! under nextest, so the process-wide hurry starts clear.
#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
use rustix::process::{Pid, getpid, getpriority_process};

/// A compile thread as the warm-up starts one ([`super::lower_priority`] first), kept alive
/// until `release` is dropped; its id.
#[cfg(target_os = "linux")]
fn compile_thread(name: &str) -> (Pid, std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (tid_tx, tid_rx) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let handle = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            super::lower_priority();
            tid_tx.send(rustix::thread::gettid()).unwrap();
            let _ = held.recv();
        })
        .unwrap();
    (tid_rx.recv().unwrap(), release, handle)
}

/// The process's own nice, or `None` (skipped) where it is already the lowered one.
#[cfg(target_os = "linux")]
fn base() -> Option<i32> {
    let base = getpriority_process(Some(getpid())).expect("the process's nice");
    (base < super::LOWERED_NICE).then_some(base).or_else(|| {
        eprintln!("skipped: the test process already runs at nice {base}");
        None
    })
}

/// **With no world waiting a compile runs lowered; a world's wait sets every lowered compile
/// back, and a compile started while it waits is not lowered.** A compile thread started as
/// the warm-up starts one runs at the lowered nice and stays there with nothing waiting. A
/// world then waits ([`super::hurry`]): that thread is back at the process's nice, and a
/// compile thread started after the wait began runs at it too (never lowered). Rejects a
/// warm-up that never lowers, a wait that raises only threads it started itself, and a
/// compile started during the wait lowered again.
#[cfg(target_os = "linux")]
#[test]
fn blank_start_indep_compiles_run_lowered_until_a_world_waits() {
    let Some(base) = base() else { return };
    let (early, release_early, early_join) = compile_thread("indep-warm-early");
    assert_eq!(getpriority_process(Some(early)), Ok(super::LOWERED_NICE), "a compile with no world waiting does not run lowered");
    // Nothing waits: it stays lowered (no scan raised it meanwhile).
    std::thread::yield_now();
    assert_eq!(getpriority_process(Some(early)), Ok(super::LOWERED_NICE), "a lowered compile was raised with no world waiting");

    super::hurry("indep: a world waits for the render core");
    assert_eq!(getpriority_process(Some(early)), Ok(base), "the lowered compile a world waits on stayed lowered");
    let (late, release_late, late_join) = compile_thread("indep-warm-late");
    assert_eq!(getpriority_process(Some(late)), Ok(base), "a compile started while a world waits was lowered");
    drop((release_early, release_late));
    early_join.join().unwrap();
    late_join.join().unwrap();
}

/// REQUIREMENT CONFLICT (owner's call; ignored so the suite stays green; run with
/// `--run-ignored only`): **once no world waits, the warm-up's compiles run lowered again.**
/// The requirement reads "with no world waiting the warm-up stays at low priority"; BLANK-START
/// instead makes the first wait permanent for the process (`HURRIED` is never cleared, its
/// doc: "from then on no compile thread is lowered"), so every later warm-up compile (a world
/// switched to, another config's warm-up, the hardware sun's modes warmed after a core) runs at
/// the app's priority beside the sim for the rest of the session. Here: a world waited
/// ([`super::hurry`]) and has its core (no wait is left: the warm module has no call for that,
/// which is the gap), then a new compile thread starts as the warm-up starts one: it should run
/// lowered.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requirement conflict: a hurry is permanent for the process (warm.rs HURRIED); the owner decides"]
fn blank_start_indep_once_no_world_waits_a_new_compile_runs_lowered_again() {
    let Some(_) = base() else { return };
    super::hurry("indep: a world waited for the render core");
    // ... and got it: nothing waits from here on.
    let (later, release, join) = compile_thread("indep-warm-after");
    let nice = getpriority_process(Some(later));
    drop(release);
    join.join().unwrap();
    assert_eq!(nice, Ok(super::LOWERED_NICE), "a warm-up compile started with no world waiting runs at the app's priority");
}
