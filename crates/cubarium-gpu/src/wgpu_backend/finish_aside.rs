//! FINISH-ASIDE: **a picture's command encoders finished on helper threads.** In wgpu an
//! encoder only stores its commands while they are recorded; `finish()` does the work
//! (validation, usage tracking, barriers, the backend's calls). It is CPU work on data the
//! encoder owns, so the free camera hands a finished stretch of its recording to a helper
//! ([`FinishAside::finish`]) and records on; the picture thread joins the helper's command
//! buffer ([`Finishing::join`]) just before its submit and submits everything itself, in the
//! order and the one `queue.submit` call of today. Helpers only call `finish()`.
//!
//! Faults: wgpu's error scopes are the calling thread's, and a pass's validation errors are
//! raised in `finish()`. So a helper opens its own [`FaultScope`] around each finish and hands
//! back what it caught with the buffer; the picture thread takes it as a fault of its own
//! scope ([`GpuFault::first_of`]). Nothing a helper raises reaches the device's uncaptured
//! handler.
//!
//! No stall: a helper holds an encoder only for its finish (a [`Finishing`] dropped unjoined
//! waits for it), every wait is bounded by that finish, a panic in a finish is handed back
//! and raised on the picture thread as it would have been there, and with the helpers gone
//! (never started, or stopped) [`FinishAside::finish`] finishes on the calling thread.
#![forbid(unsafe_code)]

use super::memory::{FaultScope, GpuFault};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

/// The helpers a picture uses: its finishes overlap in pairs at most (the upload and the
/// feed's first part; the core's two first parts).
pub const HELPERS: usize = 2;

/// The helpers' thread name.
pub const THREAD_NAME: &str = "cubarium-finish";

/// Most helper finishes one [`FinishMeter`] keeps the durations of.
pub const METERED: usize = 6;

/// Whether the free camera finishes aside: on unless `CUBARIUM_FINISH_ASIDE=0` (today's path,
/// every finish on the picture thread, for timing the two against each other).
pub fn switched_on() -> bool {
    std::env::var("CUBARIUM_FINISH_ASIDE").map_or(true, |v| v.trim() != "0")
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Job {
    encoder: wgpu::CommandEncoder,
    reply: mpsc::SyncSender<Reply>,
}

struct Reply {
    done: std::thread::Result<(wgpu::CommandBuffer, Option<GpuFault>)>,
    us: u32,
}

struct Helpers {
    jobs: Mutex<Option<mpsc::Sender<Job>>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Helpers {
    /// Close the queue (jobs already in it are finished first) and join every helper.
    fn stop(&self) {
        drop(lock(&self.jobs).take());
        let threads = std::mem::take(&mut *lock(&self.threads));
        for t in threads {
            let _ = t.join();
        }
    }
}

impl Drop for Helpers {
    fn drop(&mut self) {
        self.stop();
    }
}

/// **The helper threads that finish encoders** (a cheap handle; the last one dropped stops
/// and joins them). Spawned from the calling thread, whose CPUs they keep.
#[derive(Clone)]
pub struct FinishAside(Arc<Helpers>);

impl FinishAside {
    /// `threads` helpers finishing `device`'s encoders. A helper that cannot be started is
    /// left out (none: every finish stays on the caller's thread).
    pub fn spawn(device: &wgpu::Device, threads: usize) -> FinishAside {
        let (tx, rx) = mpsc::channel::<Job>();
        let rx = Arc::new(Mutex::new(rx));
        let mut handles = Vec::new();
        for _ in 0..threads {
            let (rx, device) = (rx.clone(), device.clone());
            match std::thread::Builder::new().name(THREAD_NAME.into()).spawn(move || helper(&device, &rx)) {
                Ok(h) => handles.push(h),
                Err(e) => eprintln!("cubarium: a finish helper could not be started ({e}); finishing on the picture thread"),
            }
        }
        let jobs = (!handles.is_empty()).then_some(tx);
        FinishAside(Arc::new(Helpers { jobs: Mutex::new(jobs), threads: Mutex::new(handles) }))
    }

    /// Hand `encoder` to a helper to finish; with none there, finish it here (its errors then
    /// go to this thread's scopes, as an inline finish's do).
    pub fn finish(&self, encoder: wgpu::CommandEncoder) -> Finishing {
        let (reply, answer) = mpsc::sync_channel(1);
        let sent = match lock(&self.0.jobs).as_ref() {
            Some(tx) => tx.send(Job { encoder, reply }).map_err(|e| e.0.encoder),
            None => Err(encoder),
        };
        match sent {
            Ok(()) => Finishing(Some(Inner::Aside(answer))),
            Err(encoder) => Finishing::here(encoder),
        }
    }

    /// Stop the helpers and join them (the jobs already handed over are finished first);
    /// later finishes are the caller's own. Every handle's helpers: they are shared.
    pub fn stop(&self) {
        self.0.stop();
    }

    /// Helpers running (0 once stopped).
    pub fn helpers(&self) -> usize {
        lock(&self.0.threads).iter().filter(|t| !t.is_finished()).count()
    }
}

fn helper(device: &wgpu::Device, jobs: &Mutex<mpsc::Receiver<Job>>) {
    loop {
        // One helper waits on the queue at a time; the lock is let go with the job in hand.
        let job = lock(jobs).recv();
        let Ok(Job { encoder, reply }) = job else { return };
        let at = Instant::now();
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let scope = FaultScope::open(device);
            let commands = encoder.finish();
            (commands, scope.end())
        }));
        let us = u32::try_from(at.elapsed().as_micros()).unwrap_or(u32::MAX);
        // A picture that gave up waiting has dropped its end: the buffer goes with the reply.
        let _ = reply.send(Reply { done, us });
    }
}

enum Inner {
    Here(wgpu::CommandBuffer),
    Aside(mpsc::Receiver<Reply>),
}

/// An encoder being finished: on this thread already, or by a helper. Dropped unjoined, it
/// waits for the helper's finish and lets the buffer and any fault go (as an encoder dropped
/// unfinished raises nothing).
pub struct Finishing(Option<Inner>);

/// A joined [`Finishing`]: the command buffer, and what the helper's scope caught (`None` for
/// a finish on the joining thread, whose errors went to that thread's own scopes).
pub struct Finished {
    pub commands: wgpu::CommandBuffer,
    pub fault: Option<GpuFault>,
}

impl Finishing {
    /// `encoder` finished now, on this thread.
    pub fn here(encoder: wgpu::CommandEncoder) -> Finishing {
        Finishing(Some(Inner::Here(encoder.finish())))
    }

    /// Whether a helper finishes it.
    pub fn is_aside(&self) -> bool {
        matches!(self.0, Some(Inner::Aside(_)))
    }

    /// The command buffer, waiting for the helper's finish if it is still under way (counted
    /// into `meter`). A panic in the helper's finish is raised here.
    pub fn join(mut self, meter: &mut FinishMeter) -> Finished {
        match self.0.take().expect("a finishing joined once") {
            Inner::Here(commands) => {
                meter.here += 1;
                Finished { commands, fault: None }
            }
            Inner::Aside(answer) => {
                let at = Instant::now();
                let reply = answer.recv();
                meter.wait_us = meter.wait_us.saturating_add(u32::try_from(at.elapsed().as_micros()).unwrap_or(u32::MAX));
                match reply {
                    Ok(Reply { done: Ok((commands, fault)), us }) => {
                        meter.aside(us);
                        Finished { commands, fault }
                    }
                    Ok(Reply { done: Err(panic), .. }) => std::panic::resume_unwind(panic),
                    // A helper ends only once its queue is closed, after the jobs in it.
                    Err(_) => panic!("a finish helper ended with a picture's encoder"),
                }
            }
        }
    }
}

impl Drop for Finishing {
    fn drop(&mut self) {
        if let Some(Inner::Aside(answer)) = self.0.take() {
            let _ = answer.recv();
        }
    }
}

/// `pieces` joined in order: their buffers, and the first fault the helpers caught (out of
/// memory before validation, as one scope's would be).
pub fn join_all(pieces: impl IntoIterator<Item = Finishing>, meter: &mut FinishMeter) -> (Vec<wgpu::CommandBuffer>, Option<GpuFault>) {
    let mut faults = Vec::new();
    let buffers = pieces
        .into_iter()
        .map(|p| {
            let f = p.join(meter);
            faults.push(f.fault);
            f.commands
        })
        .collect();
    (buffers, GpuFault::first_of(faults))
}

/// **One picture's finishing**: its helpers (`None`: every finish on the picture thread,
/// today's path), its [`FinishMeter`], and the first fault its helpers' finishes raised, in
/// the order joined (for the caller to take with its own scope's, [`GpuFault::first_of`]).
#[derive(Default)]
pub struct PictureFinish {
    pub aside: Option<FinishAside>,
    pub meter: FinishMeter,
    fault: Option<GpuFault>,
}

impl PictureFinish {
    pub fn new(aside: Option<FinishAside>) -> PictureFinish {
        PictureFinish { aside, ..PictureFinish::default() }
    }

    /// `encoder` to a helper, or (no helpers) finished here now.
    pub fn finish(&self, encoder: wgpu::CommandEncoder) -> Finishing {
        match &self.aside {
            Some(a) => a.finish(encoder),
            None => Finishing::here(encoder),
        }
    }

    /// `f`'s buffer, its fault kept.
    pub fn join(&mut self, f: Finishing) -> wgpu::CommandBuffer {
        let joined = f.join(&mut self.meter);
        self.note(joined.fault);
        joined.commands
    }

    /// A fault raised after those kept so far.
    pub fn note(&mut self, fault: Option<GpuFault>) {
        self.fault = GpuFault::first_of([self.fault.take(), fault]);
    }

    /// The faults kept so far (as one scope would hold them), taken.
    pub fn take_fault(&mut self) -> Option<GpuFault> {
        self.fault.take()
    }
}

/// FINISH-ASIDE (the frame log's `free_submit` row): one picture's finishes: how many a helper
/// did and how many the picture thread did, how long the picture thread waited for helpers,
/// and each helper finish's own duration (the first [`METERED`], in submission order).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FinishMeter {
    pub aside: u32,
    pub here: u32,
    pub wait_us: u32,
    pub aside_us: [u32; METERED],
}

impl FinishMeter {
    fn aside(&mut self, us: u32) {
        if let Some(slot) = self.aside_us.get_mut(self.aside as usize) {
            *slot = us;
        }
        self.aside += 1;
    }

    /// An encoder finished on the picture thread outside a [`Finishing`].
    pub fn finished_here(&mut self) {
        self.here += 1;
    }

    /// The helper finishes' durations, us.
    pub fn aside_us(&self) -> &[u32] {
        &self.aside_us[..(self.aside as usize).min(METERED)]
    }
}

#[cfg(test)]
#[path = "finish_aside_tests.rs"]
mod tests;

/// FINISH-ASIDE: the independent test pass.
#[cfg(test)]
#[path = "finish_aside_indep_tests.rs"]
mod indep_tests;
