//! PRESENT-PACE: **a split revision is the revision a local one is**: stepped off the
//! presenter (here: after each frame's submit, into an encoder of its own, as the revision
//! thread does), it publishes on the same frame, in the same order, with the same records
//! and canopy; while it is away the front never moves (no half revision), and inputs that
//! arrive meanwhile wait for the next revision.
use super::stall_tests::{lib, stand};
use super::*;

const DIMS: (u32, u32, u32) = (64, 32, 64);

fn open() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            println!("skipped: no GPU device ({e:#})");
            None
        }
    }
}

fn grid(shape: u32, dx: u32) -> Vec<GpuInstance> {
    (0..40).map(|i| stand(i, shape, 3 + 6 * (i % 10) + dx, 6 + 12 * (i / 10))).collect()
}

fn timing() -> LifeTiming {
    LifeTiming { fade_s: 0.2, grow_s: 0.05, jitter: 0.0, colour_fade_s: 30.0 }
}

/// One GPU world frame of the plant work (as `FeedWorld::frame` orders it). A split feed's
/// revision, `away`: brought back first when its steps planned it; after the submit, a
/// revision forked in this frame is taken, and this frame's steps run in their own
/// submission.
fn frame(gpu: &Gpu, f: &mut LifeFeed, clock: f32, away: &mut Option<(RevisionWork, bool)>) {
    if let Some((_, true)) = away {
        let (work, _) = away.take().unwrap();
        f.bring_back(work);
    }
    let mut e = gpu.encoder("split test frame");
    f.expire(clock);
    f.record_expand(gpu, &mut e, None).unwrap();
    f.record_canopy(gpu, &mut e, clock, None).unwrap();
    f.record_plant_bytes(gpu, &mut e).unwrap();
    f.record_emit_table(gpu, &mut e, clock).unwrap();
    gpu.queue.submit([e.finish()]);
    if let Some(work) = f.take_revision() {
        assert!(away.is_none(), "a second revision away");
        *away = Some((work, false));
    }
    if let Some((work, planned)) = away.as_mut() {
        let mut e = gpu.encoder("split test steps");
        *planned = work.step_frame(gpu, &mut e, f.revision_clock(), None).unwrap();
        gpu.queue.submit([e.finish()]);
    }
}

fn records(f: &LifeFeed) -> Vec<GpuInstance> {
    (0..48).map(|s| f.record(s)).collect()
}

#[test]
fn a_split_revision_publishes_on_the_frame_and_with_the_records_and_canopy_a_local_one_does() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let make = |split: bool| {
        let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
        f.set_timing(timing());
        f.set_revision_budget(4);
        f.set_revision_split(split);
        f.upsert(&grid(shape, 0));
        let mut none = None;
        frame(&gpu, &mut f, 0.0, &mut none);
        assert!(none.is_none(), "fixture: the install publishes whole, never away");
        f
    };
    let (mut local, mut split) = (make(false), make(true));
    let (mut away_l, mut away_s) = (None, None);
    let moved = grid(shape, 1);
    local.upsert(&moved);
    split.upsert(&moved);
    let first = split.out().revision;
    let (mut publishes, mut was_away) = (Vec::new(), 0);
    for k in 1..60 {
        let clock = 0.1 + 0.01 * k as f32;
        let before = split.out().revision;
        let front = records(&split);
        frame(&gpu, &mut local, clock, &mut away_l);
        frame(&gpu, &mut split, clock, &mut away_s);
        assert!(away_l.is_none(), "a local feed hands nothing away");
        assert_eq!(split.out().revision, local.out().revision, "frame {k}: published on another frame");
        assert_eq!(records(&split), records(&local), "frame {k}: the fronts differ");
        assert_eq!(split.staging_revision(), local.staging_revision(), "frame {k}: staging");
        if away_s.is_some() {
            was_away += 1;
            assert!(split.staging_revision() && split.revisions_owed(), "frame {k}: away counts as staging");
        }
        if split.out().revision == before {
            assert_eq!(records(&split), front, "frame {k}: the front moved with no publish (half a revision)");
        } else {
            publishes.push(k);
        }
        if k == 3 {
            // More than a batch moves back while the first revision is away: it waits.
            local.upsert(&grid(shape, 0)[..5]);
            split.upsert(&grid(shape, 0)[..5]);
            assert!(split.revision_away(), "fixture: the first revision is away");
            assert_eq!(records(&split), records(&local), "an input while away lands nowhere yet");
        }
        if publishes.len() == 2 && !split.revisions_owed() {
            break;
        }
    }
    assert_eq!(publishes.len(), 2, "two revisions, in order ({publishes:?})");
    assert_eq!(split.out().revision, first + 2);
    assert!(was_away >= 10, "fixture: the first revision steps over many frames ({was_away})");
    assert_eq!(records(&split), records(&local));
    assert_eq!(split.cell_bound(), local.cell_bound());
    assert!(split.read_canopy(&gpu).unwrap() == local.read_canopy(&gpu).unwrap(), "the published canopy differs");
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn a_revision_is_taken_only_from_its_fork_frame_and_comes_back_to_step_here() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    f.set_revision_budget(4);
    f.upsert(&grid(shape, 0));
    let mut away = None;
    frame(&gpu, &mut f, 0.0, &mut away);
    f.set_revision_split(true);
    f.upsert(&grid(shape, 1));
    let mut e = gpu.encoder("fork");
    f.expire(0.1);
    f.record_expand(&gpu, &mut e, None).unwrap();
    gpu.queue.submit([e.finish()]);
    let work = f.take_revision().expect("forked this frame");
    assert!(f.take_revision().is_none(), "taken once");
    assert!(f.revision_away() && f.staging_revision());
    // Back unplanned (an error on the thread): it steps here from the next frame on, and is
    // not taken again.
    f.bring_back(work);
    assert!(!f.revision_away() && f.staging_revision());
    let mut e = gpu.encoder("local step");
    f.record_expand(&gpu, &mut e, None).unwrap();
    gpu.queue.submit([e.finish()]);
    assert!(f.take_revision().is_none(), "a revision stepped here stays here");
    assert!(gpu.take_errors().is_empty());
}
