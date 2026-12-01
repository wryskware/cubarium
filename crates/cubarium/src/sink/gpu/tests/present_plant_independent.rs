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
        assert_ne!(go.recv_timeout(GUARD), Err(mpsc::RecvTimeoutError::Timeout), "test did not release the worker");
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
    // Directly published endpoints distinguish a whole picture from a mixture,
    // independently of the staged inline path used for frame and record order.
    let (mut direct, _) = fixture();
    direct.feed_world.as_mut().unwrap().life.set_revision_budget(8);
    births(&mut direct, shape);
    let mut saw_growth = false;
    let mut saw_away = false;
    let mut saw_born = false;
    let mut saw_fade = false;
    let mut saw_removed = false;
    for frame in 0..14 {
        for sink in [&mut local, &mut split] {
            if frame == 4 {
                let cells = (0..9).map(|y| ShapeCell { offset: [0,y,0], material: 1, ..Default::default() }).collect();
                let growing = Instance { shape: shape + 1, t0: 0.2, ..stand(A, 17, shape) };
                sink.stage_lists(Box::new(Encoded { tick: 4, shapes_from: shape + 1,
                    shapes: vec![ShapeDef { cells, top: 9, fruit: None }], upserts: vec![growing], ..Default::default() }));
            }
            if frame == 7 {
                let fading = Instance { bits: encode::BIT_ALIVE | encode::BIT_LEAVING, t0: 0.35, ..stand(B, 29, shape) };
                sink.stage_lists(Box::new(Encoded { tick: 7, shapes_from: shape + 2, upserts: vec![fading], ..Default::default() }));
            }
            if frame == 10 {
                sink.stage_lists(Box::new(Encoded { tick: 10, shapes_from: shape + 2, removes: vec![A], ..Default::default() }));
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
            direct.set_clock(frame, 0.);
            direct.feed_frame(true).unwrap();
            assert_eq!(fronts(&direct)[1].id[0], B, "direct endpoint must be fully published");
            let new = picture(&mut direct);
            assert!(got == old || got == new, "mixed revision on frame {frame}");
            assert_eq!(records[0].id[0] == A, records[1].id[0] == B, "one of two births leaked");
            if records[0].id[0] == A {
                saw_born |= want != old;
            } else {
                assert!(got == old, "unpublished births altered the picture on frame {frame}");
            }
        }
        saw_growth |= records[0].shape == shape + 1 && records[0].prev_shape == shape;
        saw_fade |= records[1].bits & encode::BIT_LEAVING != 0;
        saw_removed |= frame >= 10 && records[0].bits & encode::BIT_ALIVE == 0;
    }
    assert!(saw_away && saw_born && saw_growth && saw_fade && saw_removed, "fixture missed a transition");
}

#[test]
fn delayed_revisions_publish_whole_in_order_and_catch_up_within_eight_frames() {
    let (mut local, shape) = fixture();
    let (mut split, _) = fixture();
    let gate = gate(&mut split);
    let snapshot = |s: &mut VoxelGpuSink<Offscreen>| (fronts(s), picture(s));
    let old = snapshot(&mut local);
    let remove_a = |s: &mut VoxelGpuSink<Offscreen>| {
        s.stage_lists(Box::new(Encoded {
            tick: 3, shapes_from: shape + 1, removes: vec![A], ..Default::default()
        }));
    };
    // The inline feed supplies both complete endpoints at the same frozen draw clock.
    births(&mut local, shape);
    local.feed_frame(true).unwrap();
    for _ in 0..8 {
        local.feed_frame(false).unwrap();
        if fronts(&local)[1].id[0] == B { break; }
    }
    let born = snapshot(&mut local);
    assert_eq!(born.0.map(|r| r.id[0]), [A, B]);
    remove_a(&mut local);
    local.feed_frame(true).unwrap();
    let removed = snapshot(&mut local);
    assert_eq!(removed.0[0].bits & encode::BIT_ALIVE, 0);
    assert_eq!(removed.0[1].id[0], B);
    assert!(old.1 != born.1 && born.1 != removed.1 && old.1 != removed.1);

    births(&mut split, shape);
    split.feed_frame(true).unwrap();
    gate.entered.recv_timeout(GUARD).unwrap();
    assert!(snapshot(&mut split) == old);
    remove_a(&mut split);
    for _ in 0..3 {
        split.feed_frame(true).unwrap();
        assert!(snapshot(&mut split) == old, "a held revision changed records or pixels");
    }

    gate.release.send(()).unwrap();
    gate.tick_done.recv_timeout(GUARD).unwrap();
    let states = [old, born, removed];
    let mut last = 0;
    // Two one-slot batches, publication, then the queued removal. Allow eight
    // presenter frames with a worker tick scheduled between successive pictures.
    for frame in 1..=8 {
        split.feed_frame(false).unwrap();
        let observed = snapshot(&mut split);
        let state = states.iter().position(|s| *s == observed)
            .unwrap_or_else(|| panic!("frame {frame} has torn records or pixels"));
        assert!((last..=last+1).contains(&state), "frame {frame}: {last} -> {state}");
        last = state;
        if feed(&split).life().revision_away()
            && feed(&split).revisions.as_ref().unwrap().lock().back.is_none()
        {
            gate.tick_done.recv_timeout(GUARD).unwrap();
        }
    }
    assert_eq!(last, 2, "did not reach the inline sink within eight frames");
}

#[test]
fn an_edit_posted_while_away_neither_changes_nor_plans_the_front() {
    let (mut sink, shape) = fixture();
    let before = picture(&mut sink);
    let gate = gate(&mut sink);
    births(&mut sink, shape);
    sink.feed_frame(true).unwrap();
    assert!(feed(&sink).life().revision_away(), "fork published before the worker could step");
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

#[test]
fn revision_worker_returns_the_same_fault_as_the_main_device_path() {
    use cubarium_gpu::wgpu_backend::life_feed::{self, GpuInstance, KeyLayout, LifeFeed, ShapeLib};
    let gpu = std::sync::Arc::new(crate::sink::gpu::open_device().unwrap());
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let shape = lib.push(&[life_feed::ShapeCell { offset: [0,0,0], tag: 0, material: 1, rank: 0 }], 1, None).unwrap();
    let mut life = LifeFeed::new(&gpu, (8, 8, 8), true, &lib).unwrap();
    life.set_revision_budget(1);
    life.set_revision_split(true);
    let record = |slot| GpuInstance {
        id: [slot+1,0], slot, shape, prev_shape: shape, anchor: encode::pack_anchor(slot, 2, 2),
        bits: encode::BIT_ALIVE, fill: [encode::FULL; 4], prev_fill: [encode::FULL; 4], ..Default::default()
    };
    for edits in [vec![record(0)], vec![record(1), record(2)]] {
        life.upsert(&edits);
        let mut enc = gpu.encoder("fork fixture");
        life.record_expand(&gpu, &mut enc, None).unwrap();
        gpu.queue.submit([enc.finish()]);
    }
    let worker = RevisionWorker::start(gpu.clone(), 3.).unwrap();
    let (done, tick_done) = mpsc::channel();
    worker.lock().after_steps = Some(done);
    let lost = gpu.clone();
    worker.lock().before_steps = Some(Box::new(move || lost.fault("revision device loss")));
    worker.hand(Some(life.take_revision().expect("forked edit")), 0.);
    tick_done.recv_timeout(GUARD).unwrap();
    let (_, err) = worker.take_back().expect("faulted revision handed back");
    assert_eq!(err.unwrap_err().to_string(), gpu.poll_now().unwrap_err().to_string());
}

#[test]
fn loss_reported_by_a_callback_inside_a_gpu_wait_reaches_the_presenter() {
    let gpu = std::sync::Arc::new(crate::sink::gpu::open_device().unwrap());
    let submission = gpu.queue.submit([gpu.encoder("frame about to complete").finish()]);
    let lost = gpu.clone();
    gpu.queue.on_submitted_work_done(move || lost.fault("device lost during wait"));
    let deadline = Instant::now() + GUARD;
    let result = gpu.wait_until(submission, deadline);
    // On main the next pass propagates poll_now's error through Shared::fail.
    let surfaced = result.and_then(|_| gpu.poll_now().map(|_| ()));
    assert!(surfaced.unwrap_err().to_string().contains("device lost during wait"));
    assert!(Instant::now() < deadline);
}

/// The teardown caller releases the held plant tick after the world has requested quit.
pub(in crate::sink::gpu::voxel) fn world_with_revision_away()
    -> (VoxelGpuSink<Offscreen>, Projection, impl FnOnce())
{
    let (mut sink, shape) = fixture();
    let c = cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) };
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, 4, cfg.raster_height, &c).unwrap();
    let gate = gate(&mut sink);
    births(&mut sink, shape);
    sink.feed_frame(true).unwrap();
    gate.entered.recv_timeout(GUARD).unwrap();
    let inner = feed(&sink).revisions.as_ref().unwrap().inner.clone();
    (sink, proj, move || {
        let (lock, _) = inner.cv.wait_timeout_while(inner.slot.lock().unwrap(), GUARD, |s| !s.quit).unwrap();
        let quit = lock.quit;
        drop(lock);
        gate.release.send(()).unwrap();
        assert!(quit, "world never requested the worker to quit");
    })
}
