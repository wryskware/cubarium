//! PRESENT-PACE: **when the hosted presenter begins a picture, and what it waits for
//! between passes** (`hosted.rs`'s `presenter_main`).
//!
//! The frame cap is a **minimum spacing between picture starts**: a picture may begin once
//! a period has passed since the last one began (today's 60 a second stays the cap). A pass
//! whose picture was refused for want of room (both frames in flight, or no handoff slot
//! free) stays due: the picture begins as soon as room comes (the oldest frame finishes on
//! the GPU, or the bell rings for a slot), not a whole period later on a fixed grid.
//!
//! Every wait is bounded: by the next start a period after the last, or by one period from
//! now while a picture is due and cannot begin. Nothing polls: the presenter sleeps in the
//! GPU's wait for its oldest frame, or on the bell, until one of them or the deadline. A
//! frame the GPU reported finished that is still the oldest in flight (not yet handed back)
//! is not waited on again: the presenter then waits on the bell to the deadline, so a frame
//! that never hands back cannot make it spin.
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

/// What a due pass did with its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Try {
    /// A picture began (its frame was submitted, or its uploads went up and the frame was
    /// withheld, or it faulted): the next may begin a period after this pass began.
    Began,
    /// A handoff slot is unavailable. Its owner rings the bell on release.
    Refused,
    /// A flight position is unavailable. Retiring the oldest frame makes room.
    FlightFull,
    /// Nothing to draw (the picture would not change), or nothing to draw with: it stays
    /// due, and the next pass looks again within a period.
    Idle,
}

/// What the presenter waits for after a pass, and until when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The oldest frame in flight (its tag) finishing on the GPU, or `until`.
    Frame { tag: u64, until: Instant },
    /// The bell (a handoff slot free, a shutdown), or `until`.
    Bell { until: Instant },
}

impl Wait {
    pub fn until(self) -> Instant {
        match self {
            Wait::Frame { until, .. } | Wait::Bell { until } => until,
        }
    }
}

/// **The pacing law** (module header): one per presenter.
#[derive(Clone, Debug)]
pub struct Pace {
    period: Duration,
    /// When the last picture began.
    last: Option<Instant>,
    /// The frame the GPU last reported finished while it was the oldest in flight.
    finished: Option<u64>,
    camera: Option<(u64, bool)>,
}

impl Pace {
    /// A pace of at most one picture start every `period`.
    pub fn new(period: Duration) -> Pace {
        Pace { period, last: None, finished: None, camera: None }
    }

    /// The period of `fps` pictures a second (clamped to 1..=1000).
    pub fn of_fps(fps: f64) -> Pace {
        Pace::new(Duration::from_secs_f64(1.0 / fps.clamp(1.0, 1000.0)))
    }

    /// DEV-ROWS: at most `fps` pictures a second from now on (clamped as [`Self::of_fps`]),
    /// the last start kept.
    pub fn set_fps(&mut self, fps: f64) {
        self.period = Duration::from_secs_f64(1.0 / fps.clamp(1.0, 1000.0));
    }

    /// Whether a picture may begin at `now`: a period has passed since the last began.
    pub fn due(&self, now: Instant) -> bool {
        self.last.is_none_or(|l| now.saturating_duration_since(l) >= self.period)
    }

    /// A due pass begun at `at` did `t`.
    pub fn tried(&mut self, at: Instant, t: Try) {
        if t == Try::Began {
            self.last = Some(at);
        }
    }

    /// The GPU reported frame `tag` finished (a [`Wait::Frame`] ended by it).
    pub fn finished(&mut self, tag: u64) {
        self.finished = Some(tag);
    }

    /// Each world and each of its two cameras owns a separate sequence of tags.
    pub fn set_camera(&mut self, camera: Option<(u64, bool)>) {
        if self.camera != camera {
            self.finished = None;
            self.camera = camera;
        }
    }

    /// What to wait for after a pass ending at `now`: `tried`, what the pass did with its
    /// picture (`None`: it was not due); `oldest`, the tag of the oldest frame in flight.
    pub fn wait(&mut self, now: Instant, tried: Option<Try>, oldest: Option<u64>) -> Wait {
        if self.finished != oldest {
            self.finished = None;
        }
        let until = match tried {
            // Still due: the cap as the timeout, woken sooner by room coming.
            Some(Try::Refused | Try::FlightFull | Try::Idle) => now + self.period,
            // The next start: a period after the last (now, if that has passed; before any
            // start, a period from now).
            Some(Try::Began) | None => self.last.map_or(now + self.period, |l| (l + self.period).max(now)),
        };
        match oldest {
            Some(tag) if self.finished != Some(tag) && tried != Some(Try::Refused) => Wait::Frame { tag, until },
            _ => Wait::Bell { until },
        }
    }
}

#[cfg(test)]
#[path = "pace_tests.rs"]
mod tests;

// FRAME-CAP (independent pass): the cap's spacing, and a cap changed while running.
#[cfg(test)]
#[path = "pace_indep_tests.rs"]
mod indep_tests;
