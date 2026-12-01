//! Compare actual feed frames, with the ordinary inline feed as the frame-by-frame
//! oracle. A second fixture stops the real worker after ownership transfer.
use super::*;
use super::super::{RevisionWorker, plant_budget};
use super::super::super::encode::{self, Encoded, Instance, ShapeCell, ShapeDef};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const A: u32 = 901;
const B: u32 = 902;
const SIZE: (u32, u32) = (96, 80);
const GUARD: Duration = Duration::from_secs(5);

fn stand(slot: u32, x: u32, shape: u32) -> Instance {
    Instance {
        slot, id: [slot, 0], shape, prev_shape: shape,
        anchor: encode::pack_anchor(x, 3, 10), bits: encode::BIT_ALIVE,
        fill: [encode::FULL; 4], prev_fill: [encode::FULL; 4], ..Default::default()
    }
}

fn picture(s: &mut VoxelGpuSink<Offscreen>) -> Vec<u8> {
    let view = CoreCamera::orthographic([24., 3., 12.], 0., 85., 16.).view(SIZE);
    let look = CoreLook { stamped: false, water: false, ..Default::default() };
    s.render_core(&view, look, SIZE, None).unwrap().0
}

fn fixture() -> (VoxelGpuSink<Offscreen>, u32) {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    let mut s = loaded(&mut r).expect("headless GPU required");
    s.set_presenter_clock(Some(s.opened));
    s.set_clock(0, 0.0);
    assert!(s.stage_fed(&r.world.view()));
    let cam = CoreCamera::orthographic([24., 3., 12.], 0., 85., 16.).view(SIZE);
    s.free_frame(&cam, CoreLook::default(), SIZE, true).unwrap();
    let shape = feed(&s).shapes_held();
    let mut cells = Vec::new();
    for x in 0..3 {
        for y in 0..6 {
            for z in 0..3 { cells.push(ShapeCell { offset: [x,y,z], material: 1, ..Default::default() }); }
        }
    }
    s.stage_lists(Box::new(Encoded {
        tick: 1, shapes_from: shape, shapes: vec![ShapeDef { cells, top: 6, fruit: None }],
        upserts: vec![stand(A-1, 5, shape)], ..Default::default()
    }));
    s.feed_frame(true).unwrap();
    s.feed_world.as_mut().unwrap().life.set_revision_budget(1);
    (s, shape)
}

fn births(s: &mut VoxelGpuSink<Offscreen>, shape: u32) {
    s.stage_lists(Box::new(Encoded {
        tick: 2, shapes_from: shape + 1, upserts: vec![stand(A, 17, shape), stand(B, 29, shape)],
        ..Default::default()
    }));
}

fn fronts(s: &VoxelGpuSink<Offscreen>) -> [cubarium_gpu::wgpu_backend::life_feed::GpuInstance; 2] {
    [A, B].map(|slot| feed(s).life().record(slot))
}

struct Gate {
    entered: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
    tick_done: mpsc::Receiver<()>,
}

fn gate(s: &mut VoxelGpuSink<Offscreen>) -> Gate {
    s.split_feed_revisions();
    let w = RevisionWorker::start(s.gpu.clone(), plant_budget(0.)).unwrap();
    let (entered_tx, entered) = mpsc::channel();
    let (release, go) = mpsc::channel();
    let (done, tick_done) = mpsc::channel();
    w.lock().before_steps = Some(Box::new(move || {
        entered_tx.send(()).unwrap();
        // On unwinding the test the sender drops, so the worker can still be joined.
        let _ = go.recv_timeout(GUARD);
    }));
    w.lock().after_steps = Some(done);
    s.feed_world.as_mut().unwrap().revisions = Some(w);
    Gate { entered, release, tick_done }
}

#[test]
fn every_rendered_frame_matches_the_inline_revision_at_the_same_clock() {
    let (mut local, shape) = fixture();
    let (mut split, shape2) = fixture();
    assert_eq!(shape, shape2);
    split.split_feed_revisions();
    let old = picture(&mut local);
    assert!(picture(&mut split) == old, "different fixture pictures before splitting");
    births(&mut local, shape);
    births(&mut split, shape);
    let mut saw_away = false;
    let mut saw_born = false;
    let mut saw_fade = false;
    let mut saw_removed = false;
    for frame in 0..12 {
        for sink in [&mut local, &mut split] {
            if frame == 4 {
                let fading = Instance { bits: encode::BIT_ALIVE | encode::BIT_LEAVING, t0: 0.2, ..stand(B, 29, shape) };
                sink.stage_lists(Box::new(Encoded { tick: 4, shapes_from: shape + 1, upserts: vec![fading], ..Default::default() }));
            }
            if frame == 8 {
                sink.stage_lists(Box::new(Encoded { tick: 8, shapes_from: shape + 1, removes: vec![A], ..Default::default() }));
            }
            sink.set_clock(frame, 0.);
            sink.feed_frame(true).unwrap();
        }
        saw_away |= feed(&split).life().revision_away();
        let want = picture(&mut local);
        let got = picture(&mut split);
        assert_eq!(got.len(), want.len());
        let different = got.chunks_exact(4).zip(want.chunks_exact(4)).filter(|(a,b)| a != b).count();
        let records = fronts(&local);
        assert_eq!(fronts(&split), records, "frame {frame}, {different} pixels differ");
        assert_eq!(feed(&split).life().out().revision, feed(&local).life().out().revision, "frame {frame}");
        assert_eq!(different, 0, "frame {frame}");
        if frame < 4 {
            assert_eq!(records[0].id[0] == A, records[1].id[0] == B, "one of two births leaked");
            if records[0].id[0] == A {
                saw_born |= want != old;
            } else {
                assert!(got == old, "unpublished births altered the picture on frame {frame}");
            }
        }
        saw_fade |= records[1].bits & encode::BIT_LEAVING != 0;
        saw_removed |= frame >= 8 && records[0].bits & encode::BIT_ALIVE == 0;
    }
    assert!(saw_away && saw_born && saw_fade && saw_removed, "fixture missed a transition");
}

#[test]
fn a_delayed_first_step_cannot_change_the_frame_of_publication() {
    let (mut local, shape) = fixture();
    let (mut split, _) = fixture();
    let gate = gate(&mut split);
    births(&mut local, shape);
    births(&mut split, shape);
    local.feed_frame(true).unwrap();
    split.feed_frame(true).unwrap();
    gate.entered.recv_timeout(GUARD).unwrap();
    // A valid interleaving: the next presenter pass wins the CPU before the worker.
    // A tiny local revision can finish on its fork frame and publish on the next.
    let mut published = false;
    for frame in 1..=4 {
        local.feed_frame(false).unwrap();
        split.feed_frame(false).unwrap();
        let reference = fronts(&local);
        assert_eq!(fronts(&split), reference, "frame {frame} after the fork, worker has not stepped");
        if reference[0].id[0] == A { published = true; break; }
    }
    gate.release.send(()).unwrap();
    assert!(published, "inline oracle did not publish the two-slot edit");
}

#[test]
fn an_edit_posted_while_away_neither_changes_nor_plans_the_front() {
    let (mut sink, shape) = fixture();
    let before = picture(&mut sink);
    let gate = gate(&mut sink);
    births(&mut sink, shape);
    sink.feed_frame(true).unwrap();
    gate.entered.recv_timeout(GUARD).unwrap();
    sink.stage_lists(Box::new(Encoded { tick: 3, shapes_from: shape + 1, removes: vec![A-1], ..Default::default() }));
    let rev = feed(&sink).life().out().revision;
    sink.feed_frame(true).unwrap();
    assert_eq!(feed(&sink).life().record(A-1).id[0], A-1, "queued removal became visible");
    assert_eq!(feed(&sink).life().out().revision, rev, "front planned while worker held its back");
    assert!(picture(&mut sink) == before, "part of an unpublished edit was drawn");
    gate.release.send(()).unwrap();
    gate.tick_done.recv_timeout(GUARD).unwrap();
}

#[test]
fn dropping_a_world_while_the_revision_is_away_finishes_after_its_current_step() {
    let (mut sink, shape) = fixture();
    let gate = gate(&mut sink);
    births(&mut sink, shape);
    sink.feed_frame(true).unwrap();
    gate.entered.recv_timeout(GUARD).unwrap();
    let world = sink.feed_world.take().unwrap();
    let inner = world.revisions.as_ref().unwrap().inner.clone();
    let (done, dropped) = mpsc::channel();
    std::thread::spawn(move || { drop(world); done.send(()).unwrap(); });
    let quit = inner.cv.wait_timeout_while(inner.slot.lock().unwrap(), GUARD, |s| !s.quit).unwrap();
    assert!(quit.0.quit);
    drop(quit);
    gate.release.send(()).unwrap();
    dropped.recv_timeout(GUARD).expect("drop requested another presenter tick");
}

#[test]
fn faulted_device_wait_reports_the_original_reason_by_the_deadline() {
    let gpu = crate::sink::gpu::open_device().unwrap();
    let submission = gpu.queue.submit([gpu.encoder("test submission").finish()]);
    gpu.fault("synthetic loss");
    let expected = gpu.poll_now().unwrap_err().to_string();
    let deadline = Instant::now() + GUARD;
    assert_eq!(gpu.wait_until(submission, deadline).unwrap_err().to_string(), expected);
    assert!(Instant::now() < deadline);
}
