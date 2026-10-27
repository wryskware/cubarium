//! **How far a load has got** (LOAD-PROGRESS, Wrysk 2026-10-25: "is there any way to
//! accurately or semi-accurately show loading progress?"). A load on the session's thread
//! has two parts a reader can follow without waiting on anything:
//! 1. **reading the save**: the bytes of the save's files read, of their total;
//! 2. **rebuilding the world**: a fixed list of steps ([`REBUILD_STEPS`]), step k of n.
//!
//! The loop writes plain atomics at chunk and step boundaries, so following a load never
//! slows it; [`LoadMeter::progress`] reads them. Each finished load leaves how long each
//! part took ([`LoadProgress::read_s`], [`LoadProgress::rebuild_s`]), which a presentation
//! keeps per world size to weight its bar the next time.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

/// The rebuild's steps, in the order a load takes them: decoding the terrain, the plants and
/// the animals (colonists included), putting the living world back together, readying the
/// simulation (its pools, water and colony), and building the first view.
pub const REBUILD_STEPS: [&str; 6] = ["terrain", "plants", "animals", "living world", "simulation", "first view"];

/// One of [`REBUILD_STEPS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum RebuildStep {
    Terrain = 0,
    Plants = 1,
    Animals = 2,
    LivingWorld = 3,
    Simulation = 4,
    FirstView = 5,
}

/// A read of a load's progress ([`crate::Status::load`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LoadProgress {
    /// The part under way: `"read"`, `"rebuild"`, or `""` when no load is under way.
    pub part: String,
    /// While reading: bytes read and the save's total. While rebuilding: the steps finished
    /// and [`REBUILD_STEPS`]' length.
    pub done: u64,
    pub total: u64,
    /// While rebuilding, the step under way ([`REBUILD_STEPS`]); else `""`.
    pub step: String,
    /// `[width, height, depth]` of the world being loaded (from its `meta.json`, then the
    /// decoded terrain), or of the world installed last; zeros before either is known.
    pub size: [u32; 3],
    /// Loads finished so far; the times below are the latest one's.
    pub loads: u64,
    /// Seconds the latest finished load spent reading the save and rebuilding the world.
    pub read_s: f64,
    pub rebuild_s: f64,
    /// Bytes the latest finished load read.
    pub bytes: u64,
}

const NONE: u8 = 0;
const READ: u8 = 1;
const REBUILD: u8 = 2;

/// The loop's side of [`LoadProgress`]: atomics written by the one thread that loads.
#[derive(Debug)]
pub struct LoadMeter {
    base: Instant,
    part: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
    step: AtomicU8,
    size: [AtomicU32; 3],
    /// Nanoseconds since `base` when the load began and when its rebuild began.
    began_ns: AtomicU64,
    rebuild_ns: AtomicU64,
    loads: AtomicU64,
    read_s_bits: AtomicU64,
    rebuild_s_bits: AtomicU64,
    bytes: AtomicU64,
    /// Every reading after each change, for tests to see the order of a load.
    #[cfg(test)]
    pub(crate) trace: std::sync::Mutex<Vec<LoadProgress>>,
}

impl Default for LoadMeter {
    fn default() -> Self {
        LoadMeter {
            base: Instant::now(),
            part: AtomicU8::new(NONE),
            done: AtomicU64::new(0),
            total: AtomicU64::new(0),
            step: AtomicU8::new(0),
            size: Default::default(),
            began_ns: AtomicU64::new(0),
            rebuild_ns: AtomicU64::new(0),
            loads: AtomicU64::new(0),
            read_s_bits: AtomicU64::new(0),
            rebuild_s_bits: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            #[cfg(test)]
            trace: Default::default(),
        }
    }
}

impl LoadMeter {
    #[cfg(test)]
    fn traced(&self) {
        let p = self.progress();
        self.trace.lock().unwrap().push(p);
    }
    #[cfg(not(test))]
    fn traced(&self) {}

    fn now_ns(&self) -> u64 {
        self.base.elapsed().as_nanos() as u64
    }

    /// A load was asked for: it reads from nothing yet (none of an earlier load's counts
    /// show through while it waits its turn on the loop).
    pub fn queue(&self) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.part.store(READ, Ordering::Release);
    }

    /// The load begins reading, of a world `size` (zeros if its metadata doesn't say).
    pub fn begin(&self, size: Option<[u32; 3]>) {
        if let Some(s) = size {
            self.set_size(s);
        }
        self.done.store(0, Ordering::Relaxed);
        self.total.store(0, Ordering::Relaxed);
        self.began_ns.store(self.now_ns(), Ordering::Relaxed);
        self.part.store(READ, Ordering::Release);
        self.traced();
    }

    pub fn set_size(&self, size: [u32; 3]) {
        for (a, v) in self.size.iter().zip(size) {
            a.store(v, Ordering::Relaxed);
        }
    }

    /// The save's files hold `total` bytes in all.
    pub fn read_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.traced();
    }

    /// `n` more bytes were read.
    pub fn read(&self, n: u64) {
        if self.part.load(Ordering::Relaxed) == READ {
            self.done.fetch_add(n, Ordering::Relaxed);
            self.traced();
        }
    }

    /// The rebuild has reached `step`: the steps before it are finished. Outside a load
    /// (a founded world's install takes the same path) it does nothing.
    pub fn rebuild(&self, step: RebuildStep) {
        match self.part.load(Ordering::Acquire) {
            READ => {
                self.bytes.store(self.done.load(Ordering::Relaxed), Ordering::Relaxed);
                self.rebuild_ns.store(self.now_ns(), Ordering::Relaxed);
            }
            REBUILD => {}
            _ => return,
        }
        self.step.store(step as u8, Ordering::Relaxed);
        self.done.store(step as u64, Ordering::Relaxed);
        self.total.store(REBUILD_STEPS.len() as u64, Ordering::Relaxed);
        self.part.store(REBUILD, Ordering::Release);
        self.traced();
    }

    /// The world is installed: the load's part times are kept, and no load is under way.
    pub fn finish(&self) {
        let now = self.now_ns();
        let began = self.began_ns.load(Ordering::Relaxed);
        // A load that never reached its rebuild (it cannot finish without one) counts it as empty.
        let rebuild = if self.part.load(Ordering::Acquire) == REBUILD { self.rebuild_ns.load(Ordering::Relaxed) } else { now };
        let s = |ns: u64| ns as f64 / 1e9;
        self.read_s_bits.store(s(rebuild.saturating_sub(began)).to_bits(), Ordering::Relaxed);
        self.rebuild_s_bits.store(s(now.saturating_sub(rebuild)).to_bits(), Ordering::Relaxed);
        self.done.store(REBUILD_STEPS.len() as u64, Ordering::Relaxed);
        self.loads.fetch_add(1, Ordering::Relaxed);
        self.part.store(NONE, Ordering::Release);
        self.traced();
    }

    /// The load failed: no load is under way, and the latest finished load's times stand.
    pub fn fail(&self) {
        self.part.store(NONE, Ordering::Release);
    }

    pub fn progress(&self) -> LoadProgress {
        let part = self.part.load(Ordering::Acquire);
        let step = self.step.load(Ordering::Relaxed) as usize;
        LoadProgress {
            part: match part {
                READ => "read",
                REBUILD => "rebuild",
                _ => "",
            }
            .into(),
            done: if part == NONE { 0 } else { self.done.load(Ordering::Relaxed) },
            total: if part == NONE { 0 } else { self.total.load(Ordering::Relaxed) },
            step: if part == REBUILD { REBUILD_STEPS.get(step).copied().unwrap_or("").into() } else { String::new() },
            size: std::array::from_fn(|i| self.size[i].load(Ordering::Relaxed)),
            loads: self.loads.load(Ordering::Relaxed),
            read_s: f64::from_bits(self.read_s_bits.load(Ordering::Relaxed)),
            rebuild_s: f64::from_bits(self.rebuild_s_bits.load(Ordering::Relaxed)),
            bytes: self.bytes.load(Ordering::Relaxed),
        }
    }
}
