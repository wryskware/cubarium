//! APP-STALL-2: the plant work kept as stands change instead of redone every frame. The
//! emitter lists are made again only on a frame after a change, and reach the table on that
//! frame; the fading shade's columns follow a leaving stand and go when its fade ends; and a
//! dense revision that staged while a fade began and ended publishes the canopy a feed that
//! never staged has at the same clock.
use super::*;

fn open() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            println!("skipped: no GPU device ({e:#})");
            None
        }
    }
}

const DIMS: (u32, u32, u32) = (64, 32, 64);

/// A trunk 3 tall under a 3 × 3 crown (cells 3..12).
pub(super) fn lib() -> (ShapeLib, u32) {
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let mut cells: Vec<ShapeCell> = (0..3).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: 0 }).collect();
    for dx in -1..=1 {
        for dz in -1..=1 {
            cells.push(ShapeCell { offset: [dx, 3, dz], tag: 0x10, material: 2, rank: 0 });
        }
    }
    let id = lib.push(&cells, 3, None).unwrap();
    (lib, id)
}

/// A settled stand at `(x, z)` shading the columns within 2 of it.
pub(super) fn stand(slot: u32, shape: u32, x: u32, z: u32) -> GpuInstance {
    let look = pack_look(0, 0, false, false);
    let mut r = GpuInstance {
        slot,
        id: split_id(0x5100 + u64::from(slot)),
        anchor: pack_anchor(x, 2, z),
        site: x | z << 16,
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | 1 << SPECIES_SHIFT,
        look: look | look << 8,
        fill: [FULL; 4],
        prev_fill: [FULL; 4],
        ..GpuInstance::default()
    };
    r.discs[0] = pack_disc(3, 512, 2, 4);
    r
}

/// One GPU world frame of the plant work at frame clock `clock`, as `FeedWorld::frame`
/// orders it.
fn frame(gpu: &Gpu, f: &mut LifeFeed, clock: f32) {
    let mut e = gpu.encoder("stall test frame");
    f.expire(clock);
    f.record_expand(gpu, &mut e, None).unwrap();
    f.record_canopy(gpu, &mut e, clock, None).unwrap();
    f.record_plant_bytes(gpu, &mut e).unwrap();
    f.record_emit_table(gpu, &mut e, clock).unwrap();
    gpu.queue.submit([e.finish()]);
}

fn timing() -> LifeTiming {
    // A short shade fade inside a long colour fade: a leaving stand stays alive (and
    // drawn) well after its shade has eased out.
    LifeTiming { fade_s: 0.2, grow_s: 0.05, jitter: 0.0, colour_fade_s: 30.0 }
}

#[test]
fn the_emitter_lists_are_made_again_only_after_a_change_and_reach_that_frames_table() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    f.upsert(&[stand(1, shape, 10, 10), stand(2, shape, 40, 40)]);
    frame(&gpu, &mut f, 0.0);
    let (jobs, _, cells, _) = f.emit_index_lists();
    assert!(jobs.is_empty() && cells == 0, "settled stands list no emitter jobs");

    // Stand 1 grows a layer (its cells move): listed from the frame that writes it.
    let mut growing = stand(1, shape, 10, 10);
    growing.prev_fill = [FULL / 2, FULL, FULL, FULL];
    growing.t0 = 1.0;
    f.upsert(&[growing]);
    frame(&gpu, &mut f, 1.0);
    let (jobs, edges, cells, buf) = f.emit_index_lists();
    assert_eq!(jobs, [1], "the growing stand reaches the table on the frame it is written");
    assert!(cells > 0 && !edges.is_empty(), "with its cells and its halo's pages");
    let buf = buf.expect("a job buffer");

    // Nothing changes: the same lists and the very same buffer, made once.
    frame(&gpu, &mut f, 1.05);
    let (again, again_edges, again_cells, again_buf) = f.emit_index_lists();
    assert_eq!((again, again_edges.len(), again_cells), (vec![1], edges.len(), cells));
    assert!(again_buf.as_ref() == Some(&buf), "an unchanged frame makes no new job list");

    // A second stand starts moving: both are listed at the next table.
    let mut leaving = stand(2, shape, 40, 40);
    leaving.bits |= BIT_LEAVING;
    leaving.t0 = 1.1;
    f.upsert(&[leaving]);
    frame(&gpu, &mut f, 1.1);
    let (jobs, _, _, buf2) = f.emit_index_lists();
    assert_eq!(jobs, [1, 2]);
    assert!(buf2.as_ref() != Some(&buf), "a changed list is made again");

    // Once both changes land the lists empty (stand 2 is freed, stand 1 settles).
    frame(&gpu, &mut f, 40.0);
    frame(&gpu, &mut f, 40.05);
    let (jobs, edges, cells, _) = f.emit_index_lists();
    assert!(jobs.is_empty() && edges.is_empty() && cells == 0, "{jobs:?}");
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn a_leaving_stands_shade_columns_are_held_while_it_fades_and_go_once_its_fade_ends() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    let r = stand(1, shape, 10, 20);
    f.upsert(&[r, stand(2, shape, 50, 50)]);
    frame(&gpu, &mut f, 0.0);
    frame(&gpu, &mut f, 0.05);
    assert!(f.fade_held_columns().is_empty(), "no stand is leaving");

    f.leave(&[1], 1.0);
    frame(&gpu, &mut f, 1.0);
    frame(&gpu, &mut f, 1.05);
    let mut want = Vec::new();
    for dz in -2i32..=2 {
        for dx in -2i32..=2 {
            if dx * dx + dz * dz <= 4 {
                want.push((10 + dx) as u32 + DIMS.0 * (20 + dz) as u32);
            }
        }
    }
    want.sort_unstable();
    assert_eq!(f.fade_held_columns(), want, "the leaving stand's disc columns, while it fades");

    // Its fade ends at 1.2: the build after one that ran past it lets the columns go.
    frame(&gpu, &mut f, 1.25);
    frame(&gpu, &mut f, 1.3);
    assert!(f.fade_held_columns().is_empty(), "held after the fade: {:?}", f.fade_held_columns());
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn a_dense_revision_that_staged_through_a_whole_fade_publishes_the_shade_a_direct_one_has() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let make = |budget: usize| {
        let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
        f.set_timing(timing());
        f.set_revision_budget(budget);
        f
    };
    // `staged` takes the dense edit one stand a frame; `direct` takes it whole at once.
    let (mut staged, mut direct) = (make(1), make(64));
    let first: Vec<GpuInstance> = (0..4).map(|i| stand(1 + i, shape, 8 + 12 * i, 20)).collect();
    for f in [&mut staged, &mut direct] {
        f.upsert(&first);
        frame(&gpu, f, 0.0);
        frame(&gpu, f, 0.05);
    }
    // Stand 2 leaves at 0.95 (a small edit, taken at once by both): the front's shade eases
    // out over the next frames, so its canopy is built on each (the clock a staging batch
    // resolves its changed columns at moves on with it).
    for f in [&mut staged, &mut direct] {
        f.leave(&[2], 0.95);
        frame(&gpu, f, 0.95);
    }
    // At 1.0 a dense edit: stand 1 leaves from 0.95 (its shade gone by 1.15, while the
    // revision still stages) and three stands arrive.
    let mut clock = 1.0;
    let arriving: Vec<GpuInstance> = (0..3).map(|i| stand(10 + i, shape, 10 + 14 * i, 45)).collect();
    for f in [&mut staged, &mut direct] {
        f.leave(&[1], 0.95);
        f.upsert(&arriving);
    }
    let mut frames = 0;
    loop {
        frame(&gpu, &mut staged, clock);
        frame(&gpu, &mut direct, clock);
        frames += 1;
        if frames > 1 && !staged.staging_revision() {
            break;
        }
        assert!(frames < 40, "the dense revision never published");
        clock += 0.1;
    }
    assert!(frames >= 3 && clock > 1.25, "fixture: the revision staged past the fade ({frames} frames, to {clock})");
    for _ in 0..2 {
        clock += 0.05;
        frame(&gpu, &mut staged, clock);
        frame(&gpu, &mut direct, clock);
    }
    assert_eq!(staged.records.iter().filter(|r| r.alive()).count(), 7, "fixture: the leaving stand is still drawn");
    assert!(staged.read_canopy(&gpu).unwrap() == direct.read_canopy(&gpu).unwrap(),
        "the published canopy differs from the one that never staged");
    assert!(gpu.take_errors().is_empty());
}

/// FRAME-TAILS: forty stands on a 10 × 4 grid, moved `dx` cells east.
fn grid(shape: u32, dx: u32) -> Vec<GpuInstance> {
    (0..40).map(|i| stand(i, shape, 3 + 6 * (i % 10) + dx, 6 + 12 * (i / 10))).collect()
}

/// What a feed draws, as far as a staged and a direct revision must agree: the records, the
/// cell bound and the emitter lists.
fn drawn(f: &LifeFeed) -> (Vec<GpuInstance>, u64, (Vec<u32>, Vec<[u32; 4]>, u64)) {
    let (jobs, edges, cells, _) = f.emit_index_lists();
    ((0..48).map(|s| f.record(s)).collect(), f.cell_bound(), (jobs, edges, cells))
}

/// **FRAME-TAILS: a revision ten batches long plans at most a batch a frame, the front
/// holds until it publishes, the publish is a frame's only step, and it ends as the edit
/// taken at once does.** Inputs that arrive meanwhile wait: the publishing frame does not
/// fork their revision; the next frame does.
#[test]
fn a_revision_ten_batches_long_plans_a_batch_a_frame_and_publishes_on_a_frame_of_its_own() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let make = |budget: usize| {
        let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
        f.set_timing(timing());
        f.set_revision_budget(budget);
        f.upsert(&grid(shape, 0));
        frame(&gpu, &mut f, 0.0);
        f
    };
    let (mut staged, mut direct) = (make(4), make(1 << 20));
    assert!(!staged.staging_revision(), "fixture: the install publishes whole");
    let moved = grid(shape, 1);
    staged.upsert(&moved);
    direct.upsert(&moved);
    assert_eq!(staged.record(0), grid(shape, 0)[0], "an edit past a batch waits for its revision");
    let published = staged.out().revision;
    let (mut frames, mut late) = (0, false);
    loop {
        let before = staged.stage.as_ref().map(|s| (s.next, s.planned()));
        frame(&gpu, &mut staged, 0.1);
        frames += 1;
        match (&before, staged.stage.as_ref()) {
            (_, Some(s)) => {
                let planned = s.next - before.map_or(0, |b| b.0);
                assert!(planned <= 4, "frame {frames}: {planned} stands planned, more than a batch");
                assert_eq!(staged.out().revision, published, "frame {frames}: the front moved while the revision staged");
                assert_eq!(staged.record(5), grid(shape, 0)[5], "frame {frames}: the front's records moved");
            }
            (Some((_, planned)), None) => {
                assert!(*planned, "frame {frames}: the publishing frame planned stands too");
                break;
            }
            (None, None) => panic!("frame {frames}: the dense edit never staged"),
        }
        if frames == 3 {
            // Five stands move back: more than a batch, so they wait for a revision of their own.
            staged.upsert(&grid(shape, 0)[..5]);
            late = true;
        }
        assert!(frames < 40, "the revision never published");
    }
    assert!(late && frames >= 11, "fixture: forty stands at four a batch, then the publish ({frames} frames)");
    assert_eq!(staged.out().revision, published + 1, "one revision published");
    assert!(!staged.staging_revision() && staged.revisions_owed(), "the publishing frame forked the next revision");
    frame(&gpu, &mut direct, 0.1);
    let (r, bound, lists) = drawn(&staged);
    let (want_r, want_bound, want_lists) = drawn(&direct);
    assert_eq!(r, want_r, "published: the records differ from the edit taken at once");
    assert_eq!(bound, want_bound, "published: the cell bound");
    assert_eq!(lists, want_lists, "published: the emitter lists");
    frame(&gpu, &mut staged, 0.15);
    assert!(staged.staging_revision(), "the waiting edit forks on the frame after the publish");
    assert!(gpu.take_errors().is_empty());
}

/// **FRAME-TAILS: a queue longer than a replay step is written over several frames, never
/// more than a step a frame**, and the revision still publishes what the edit taken at once
/// has. Removals of slots that hold nothing count as writes and change nothing.
#[test]
fn a_queue_past_a_replay_step_is_written_over_frames_a_step_at_most_a_frame() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    f.set_revision_budget(4);
    f.upsert(&grid(shape, 0));
    frame(&gpu, &mut f, 0.0);
    let empty: Vec<u32> = (1000..1000 + 2 * revision::REPLAY_CAP as u32 + 100).collect();
    f.remove(&empty);
    f.upsert(&grid(shape, 1)[..6]);
    let written = |f: &LifeFeed| f.stage.as_ref().map(|s| (s.olds.is_some(), s.at, s.queue.len()));
    frame(&gpu, &mut f, 0.1);
    assert_eq!(written(&f), Some((false, revision::REPLAY_CAP, 3)), "the first frame writes one step");
    frame(&gpu, &mut f, 0.1);
    assert_eq!(written(&f), Some((false, 2 * revision::REPLAY_CAP, 3)), "the second frame writes one more");
    frame(&gpu, &mut f, 0.1);
    assert!(written(&f).is_some_and(|w| w.0), "the third frame writes the rest");
    for _ in 0..8 {
        frame(&gpu, &mut f, 0.1);
    }
    assert!(!f.staging_revision(), "the revision never published");
    assert_eq!(f.record(3), grid(shape, 1)[3], "the queued move published");
    assert!(gpu.take_errors().is_empty());
}

/// **FRAME-TAILS: expiries queued back to back are one**, at the later clock; one at an
/// earlier clock than the queued one is queued after it.
#[test]
fn back_to_back_queued_expiries_are_one_at_the_later_clock() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    f.set_revision_budget(4);
    f.upsert(&grid(shape, 0));
    frame(&gpu, &mut f, 0.0);
    f.upsert(&grid(shape, 1));
    let clocks = |f: &LifeFeed| f.queued.iter().filter_map(|op| match op { revision::Input::Expire(t) => Some(*t), _ => None }).collect::<Vec<_>>();
    f.expire(0.2);
    f.expire(0.3);
    assert_eq!(clocks(&f), [0.3]);
    f.expire(0.25);
    assert_eq!(clocks(&f), [0.3, 0.25]);
    f.upsert(&grid(shape, 0)[..1]);
    f.expire(0.4);
    assert_eq!(clocks(&f), [0.3, 0.25, 0.4]);
}

/// **FRAME-TAILS: with a frame budget of nothing, a frame does its first step alone**: the
/// fork, the replay, each batch and the publish each take a frame.
#[test]
fn a_frame_budget_of_nothing_does_one_step_a_frame() {
    let Some(gpu) = open() else { return };
    let (lib, shape) = lib();
    let mut f = LifeFeed::new(&gpu, DIMS, true, &lib).unwrap();
    f.set_timing(timing());
    f.set_revision_budget(8);
    f.set_revision_frame_budget(Some(0.0));
    f.upsert(&grid(shape, 0));
    frame(&gpu, &mut f, 0.0);
    f.upsert(&grid(shape, 1));
    let state = |f: &LifeFeed| f.stage.as_ref().map(|s| (s.olds.is_some(), s.next));
    let mut seen = Vec::new();
    for _ in 0..12 {
        frame(&gpu, &mut f, 0.1);
        seen.push(state(&f));
    }
    let want: Vec<Option<(bool, usize)>> = [Some((false, 0)), Some((true, 0))].into_iter()
        .chain((1..=5).map(|b| Some((true, 8 * b)))).chain(std::iter::repeat_n(None, 5)).collect();
    assert_eq!(seen, want, "fork, replay, five batches of eight, publish: a frame each");
    assert_eq!(f.record(7), grid(shape, 1)[7]);
}

#[path = "plant_stall_independent.rs"]
mod independent;

#[path = "free_thread_independent.rs"]
mod free_thread;

#[path = "frame_tails_independent.rs"]
mod frame_tails;
