//! First-frame work, published independently of the renderer's long-held locks.
use std::sync::atomic::{AtomicU64, Ordering};

/// A cheap, coherent snapshot for loading UI. Units are approximate stage costs,
/// not a count of shader modules. No world yet is the all-zero, not-ready state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WarmProgress {
    pub done: u32,
    pub total: u32,
    pub phase: &'static str,
    pub ready: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Models,
    Terrain,
    Plants,
    World,
    Core,
    SunMap,
    Frame,
}

// Relative costs from a cold 512 torus on the 5090 (runs/warm-progress-2026-10-25, seconds):
// terrain 4, plants 13, world 1, core 61, first frame 14. The core reservation is discharged
// immediately for a fixed view. Still worlds likewise skip All. Neither hardware sun nor LIVE
// is required: they have first-frame fallbacks.
const STAGES: &[(Stage, u32, &str)] = &[
    (Stage::Models, 1, "animals"),
    (Stage::Terrain, 4, "terrain"),
    (Stage::Plants, 13, "plants"),
    (Stage::World, 1, "world"),
    (Stage::Core, 61, "view"),
    (Stage::SunMap, 1, "sun shadows"),
    (Stage::Frame, 14, "first frame"),
];
const COMPLETE: u64 = (1 << STAGES.len()) - 1;
const ACTIVE: u64 = 1 << STAGES.len();
const EPOCH: u64 = 1 << 8;
const LOW: u64 = EPOCH - 1;

#[derive(Clone, Copy)]
pub(super) struct Ticket(u64);

#[derive(Default)]
pub(super) struct Progress(AtomicU64);

impl Progress {
    pub(super) fn begin(&self) -> Ticket {
        let old = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |s| {
                Some((s & !LOW).wrapping_add(EPOCH) | ACTIVE)
            })
            .unwrap();
        Ticket((old & !LOW).wrapping_add(EPOCH))
    }

    pub(super) fn complete(&self, ticket: Ticket, stage: Stage) {
        self.add(ticket, 1 << stage as u32);
    }

    pub(super) fn finish(&self, ticket: Ticket) {
        self.add(ticket, COMPLETE);
    }

    fn add(&self, ticket: Ticket, bits: u64) {
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |s| {
                (s & !LOW == ticket.0 && s & ACTIVE != 0).then_some(s | bits)
            });
    }

    pub(super) fn snapshot(&self) -> WarmProgress {
        let state = self.0.load(Ordering::Acquire);
        if state & ACTIVE == 0 {
            return WarmProgress::default();
        }
        let mut p = WarmProgress {
            ready: state & COMPLETE == COMPLETE,
            ..Default::default()
        };
        for &(stage, weight, label) in STAGES {
            p.total += weight;
            if state & (1 << stage as u32) != 0 {
                p.done += weight;
            } else if p.phase.is_empty() {
                p.phase = label;
            }
        }
        p
    }
}

/// WARM-PROGRESS-TESTS: the independent contract checks.
#[cfg(test)]
#[path = "warm_progress_indep_tests.rs"]
mod indep_tests;

#[cfg(test)]
mod tests {
    use super::super::{Hosted, HostedOptions};
    use super::*;

    fn host() -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        Hosted::new(HostedOptions {
            config: root.join("config/desktop/terrarium-512.toml"),
            root: root.into(),
            screen: (160, 90),
            fps: 10.0,
            highlight_mix: 0.4,
        })
        .unwrap()
        .into()
    }

    #[test]
    fn warm_progress_public_snapshot_is_monotonic_and_ready_only_at_the_first_frame() {
        let h = host(); // No world and no device: the presenter has nothing to draw.
        // The UI must stay responsive even while a renderer owns its sink lock.
        let _held = h.shared.sink.lock().unwrap();
        assert_eq!(h.warm_progress(), WarmProgress::default());
        let ticket = h.shared.warm_progress.begin();
        let mut before = h.warm_progress();
        for &stage in &[
            Stage::Terrain,
            Stage::Models,
            Stage::World,
            Stage::Plants,
            Stage::Core,
            Stage::Core,
        ] {
            h.shared.warm_progress.complete(ticket, stage);
            let now = h.warm_progress();
            assert!(now.done >= before.done && now.done < now.total);
            assert_eq!(now.total, before.total);
            assert!(!now.ready && !now.phase.is_empty());
            before = now;
        }
        h.shared.warm_progress.finish(ticket);
        let now = h.warm_progress();
        assert!(now.ready && now.done == now.total && now.phase.is_empty());
    }

    #[test]
    fn warm_progress_new_install_resets_and_rejects_old_world_completions() {
        let h = host();
        let old = h.shared.warm_progress.begin();
        h.shared.warm_progress.finish(old);
        let new = h.shared.warm_progress.begin();
        let reset = h.warm_progress();
        assert_eq!(reset.done, 0);
        assert!(reset.total > 0 && !reset.ready);
        h.shared.warm_progress.finish(old);
        h.shared.warm_progress.complete(old, Stage::Core);
        assert_eq!(h.warm_progress(), reset);
        h.shared.warm_progress.finish(new);
        assert!(h.warm_progress().ready);
    }

    #[test]
    fn warm_progress_concurrent_snapshots_remain_coherent() {
        let p = Progress::default();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..1000 {
                    let ticket = p.begin();
                    for &(stage, _, _) in STAGES {
                        p.complete(ticket, stage);
                    }
                }
            });
            for _ in 0..1000 {
                let s = p.snapshot();
                assert!(s.done <= s.total);
                if s.total > 0 {
                    assert_eq!(s.done == s.total, s.ready);
                }
            }
        });
    }
}
