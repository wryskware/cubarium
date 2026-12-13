//! FINE-HOLD: a timing probe, never a look. With `CUBARIUM_FINE_HOLD=N` (N of 2 or more), once
//! [`WARM`] pictures have been drawn only one picture in N makes the fine lists (the fine
//! models' instances and poses, the vine frame, the fine pass's prepare); the others draw the
//! last lists again whatever has changed since, so animals, fades and the lists' camera stand
//! still between builds. It shows what a picture costs without that work, which is what
//! building the lists beside the picture thread would leave (FINE-ASIDE's gate). Without the
//! variable every picture builds, as always.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// Pictures drawn in full before any is held: the first ones compile pipelines and fill the
/// books a held picture draws from.
const WARM: u64 = 300;

static PICTURES: AtomicU64 = AtomicU64::new(0);
static HELD: AtomicBool = AtomicBool::new(false);

fn every() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| std::env::var("CUBARIUM_FINE_HOLD").ok().and_then(|v| v.parse().ok()).filter(|n| *n >= 2).unwrap_or(1))
}

/// Whether the probe is on at all.
pub fn on() -> bool {
    every() > 1
}

/// The presenter, once a picture before its fine work: whether this picture holds the last
/// lists (and so skips making new ones).
pub fn begin_picture() -> bool {
    let n = every();
    if n == 1 {
        return false;
    }
    let k = PICTURES.fetch_add(1, Relaxed);
    let held = k >= WARM && k % n != 0;
    HELD.store(held, Relaxed);
    held
}

/// Whether the picture being made holds (the fine pass's prepare asks).
pub fn held() -> bool {
    HELD.load(Relaxed)
}
