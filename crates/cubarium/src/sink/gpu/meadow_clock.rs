//! WIND-PAUSE: the meadow wind's clock. Real seconds the world has run: it holds while the
//! world is paused and goes on from the held value when it runs again, at the same pace at
//! every game speed (it is not the tick clock). A world opened paused starts it at zero, so a
//! paused world draws the same grass whether it was installed fresh or edited.
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub(crate) struct MeadowClock {
    /// Seconds counted up to `since` (or in all, while held).
    held: f64,
    /// When it last started running; `None` while held.
    since: Option<Instant>,
}

impl MeadowClock {
    /// A clock at zero at `now`, running or held.
    pub(crate) fn start(running: bool, now: Instant) -> Self {
        Self { held: 0.0, since: running.then_some(now) }
    }

    /// The world runs or stops at `now`. Running again, the clock goes on from the value it
    /// held; stopped, it holds the value it reached.
    pub(crate) fn set_running(&mut self, running: bool, now: Instant) {
        match (running, self.since) {
            (true, None) => self.since = Some(now),
            (false, Some(_)) => {
                self.held = self.at(now);
                self.since = None;
            }
            _ => {}
        }
    }

    /// Its seconds at `now`.
    pub(crate) fn at(&self, now: Instant) -> f64 {
        self.held + self.since.map_or(0.0, |s| now.saturating_duration_since(s).as_secs_f64())
    }
}

#[cfg(test)]
mod tests {
    use super::MeadowClock;
    use std::time::{Duration, Instant};

    fn s(x: f64) -> Duration {
        Duration::from_secs_f64(x)
    }

    #[test]
    fn a_world_opened_paused_holds_at_zero() {
        let t0 = Instant::now();
        let mut c = MeadowClock::start(false, t0);
        assert_eq!(c.at(t0), 0.0);
        assert_eq!(c.at(t0 + s(30.0)), 0.0);
        c.set_running(false, t0 + s(40.0));
        assert_eq!(c.at(t0 + s(50.0)), 0.0);
    }

    #[test]
    fn it_holds_across_a_pause_and_resumes_from_the_held_value() {
        let t0 = Instant::now();
        let mut c = MeadowClock::start(true, t0);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(close(c.at(t0 + s(2.0)), 2.0));
        // Paused at 3 s: it reads 3 s for as long as the pause lasts.
        c.set_running(false, t0 + s(3.0));
        assert!(close(c.at(t0 + s(3.0)), 3.0));
        assert!(close(c.at(t0 + s(100.0)), 3.0));
        // Repeated pause reports change nothing.
        c.set_running(false, t0 + s(50.0));
        assert!(close(c.at(t0 + s(60.0)), 3.0));
        // Unpaused at 100 s: no jump, then on at real pace.
        c.set_running(true, t0 + s(100.0));
        assert!(close(c.at(t0 + s(100.0)), 3.0));
        assert!(close(c.at(t0 + s(101.5)), 4.5));
        // Repeated run reports do not restart it.
        c.set_running(true, t0 + s(101.5));
        assert!(close(c.at(t0 + s(102.0)), 5.0));
    }

    /// Nothing in the clock knows the game speed: the same real seconds give the same reading
    /// whatever speed the world runs at, so 1x, 2x and 3x blow alike.
    #[test]
    fn it_advances_with_real_time_while_running() {
        let t0 = Instant::now();
        let mut c = MeadowClock::start(false, t0);
        c.set_running(true, t0 + s(1.0));
        for dt in [0.0, 0.25, 1.0, 7.5] {
            assert!((c.at(t0 + s(1.0 + dt)) - dt).abs() < 1e-6, "{dt} s of running");
        }
        // A reading before the clock started never runs it backwards.
        assert_eq!(c.at(t0), 0.0);
    }
}
