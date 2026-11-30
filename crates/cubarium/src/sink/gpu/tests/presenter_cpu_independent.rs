//! PRESENTER-CPU-TESTS: the free camera's frame now submits the carried upload and the GPU
//! world's feed together, ahead of the core's draw, which keeps its own fault scope
//! (`free_cam.rs`). What must hold, from the requirement (the picture and the world state are
//! what they were; only the work changed): a version reaches the GPU world in the frame whose
//! upload carries it, whether or not that frame's draw is rejected; it is applied once; the
//! next frame draws; and a quiet free frame makes no buffers or bind groups. The oracle for the
//! world is RF-ENCODE's image of the versions ([`assert_lanes`]); for the draw, the same view
//! drawn before. A child of the feed world's tests for their rig. Sets the device's fail hook
//! for part of its life and clears it on exit (run one a process, as nextest does).
#![forbid(unsafe_code)]

use super::*;
use super::super::super::hosted::free_cam::FreeFlight;
use cubarium_gpu::wgpu_backend::memory::FailHook;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook};
use std::sync::Arc;

/// The fail hook set on the sink's device until dropped.
struct Hook(Arc<cubarium_gpu::Gpu>);
impl Drop for Hook {
    fn drop(&mut self) {
        self.0.set_fail_hook(None);
    }
}

/// Frames until nothing of the world is withheld or owed; bounded.
fn settle(sink: &mut VoxelGpuSink<Offscreen>, what: &str) {
    let mut frames = 0;
    while sink.feed_withholds() || feed(sink).owed_compose() {
        sink.feed_frame(false).expect("a frame");
        frames += 1;
        assert!(frames < 256, "{what}: the feed never settled");
    }
}

/// **A version flips in the free frame whose upload carries it, even when that frame's draw
/// is rejected; it is applied once; and the next frame draws.** A loaded GPU world drawn once through the free
/// camera (the reference picture). Then RF-ENCODE's script makes a version: its lists are
/// staged and the renderer's pack with them (`stage_fed`); the camera is put away so the next
/// frame makes its picture images inside its fault scope, where the core's colour image is
/// made to fail. That frame is rejected (not submitted, faulted), yet the GPU world has
/// applied the version (one more applied, nothing withheld) and its lanes are the version's
/// image. With the failures gone the next frame (same flight) draws, applies nothing more,
/// and the lanes still hold the version; and the version after it flips in the frame whose
/// upload carries it (the rejected frame's upload was submitted: its done flag came, so
/// the next upload is not held as owed). Guards a feed submitted only with the draw (lost with a rejected
/// one), an upload never submitted around a fault (every later upload owed), and a flip
/// applied again on the next frame.
#[test]
fn a_rejected_draw_still_commits_its_frames_feed_once() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    let Some(mut sink) = loaded(&mut r) else { return };
    settle(&mut sink, "loaded");
    let size = (96, 64);
    let view = CoreCamera::orthographic([24., 3., 12.], 0., 85., 16.).view(size);
    let look = CoreLook { stamped: false, water: false, ..Default::default() };
    assert!(sink.stage_fed(&r.world.view()));
    let reference = sink.free_frame(&view, look, size, true).expect("the first free frame").rgba;

    let shown = r.image().clone();
    script(&mut r, 0);
    script(&mut r, 1);
    sink.stage_lists(Box::new(r.next_checked("the version")));
    assert!(lanes_of(&shown) != lanes_of(r.image()), "fixture: the version changes the lanes");
    assert_lanes(&sink, &shown, "fixture: the version waits for the frame that carries it");
    assert!(sink.stage_fed(&r.world.view()), "fixture: the renderer took the version's pack");
    let applied = feed(&sink).applied;

    let mut flight = FreeFlight::<()>::default();
    sink.free_release(&mut flight).unwrap();
    let gpu = sink.gpu.clone();
    gpu.set_fail_hook(Some(Arc::new(|_: &cubarium_gpu::Gpu, label: &str, _| label == "core colour") as FailHook));
    let hook = Hook(gpu);
    let sub = sink.free_submit(&mut flight, &view, look, size, true, ()).expect("a rejected draw is not an error");
    assert!(sub.faulted && !sub.submitted, "fixture: the draw was rejected: {sub:?}");
    // (A faulted frame's report carries no upload flag (`free_fault`): the world says.)
    assert_eq!(feed(&sink).applied, applied + 1, "the rejected frame's feed applied its version");
    assert!(!sink.feed_withholds(), "nothing of the version is withheld after its frame");
    assert_lanes(&sink, r.image(), "after the rejected frame");
    drop(hook);
    sink.gpu.take_errors();

    // The same flight: its upload bookkeeping (the rejected frame's upload must have been
    // submitted, or its done flag never comes and every later upload is owed).
    let sub = sink.free_submit(&mut flight, &view, look, size, false, ()).expect("the next frame");
    assert!(sub.submitted && !sub.faulted, "the next frame draws: {sub:?}");
    let mut drawn = 0;
    sink.free_poll(&mut flight, true, |_, rows, _, _| {
        let mut b = Vec::new();
        rows.copy_into(&mut b);
        drawn = b.len();
    })
    .unwrap();
    assert_eq!(drawn, reference.len(), "drawn whole at its size");
    assert_eq!(feed(&sink).applied, applied + 1, "the next frame applies nothing again");
    assert_lanes(&sink, r.image(), "the frame after");

    script(&mut r, 2);
    sink.stage_lists(Box::new(r.next_checked("the next version")));
    assert!(sink.stage_fed(&r.world.view()), "fixture: the renderer took the next version's pack");
    let sub = sink.free_submit(&mut flight, &view, look, size, true, ()).expect("the next version's frame");
    assert!(sub.submitted && sub.uploaded && !sub.upload_owed, "the next upload is not held behind the rejected frame's: {sub:?}");
    sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
    assert_eq!(feed(&sink).applied, applied + 2, "the next version flips in its own frame");
    assert_lanes(&sink, r.image(), "the next version");

    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new());
}

/// **A quiet free frame makes no buffer or bind group** (the brief's requirement for a truly
/// quiet frame, counted as `hosted.rs`'s meter counts, around the whole submit). A loaded,
/// settled GPU world drawn through the free camera; then six frames with nothing staged and
/// no upload, each waited for before the next (steady state: a frame's staging sources are
/// free again), the last three counted. Guards per-frame churn left anywhere on the quiet
/// path, plants or not.
#[test]
fn a_quiet_free_frame_makes_no_buffer_or_bind_group() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    let Some(mut sink) = loaded(&mut r) else { return };
    settle(&mut sink, "loaded");
    let size = (96, 64);
    let view = CoreCamera::orthographic([24., 3., 12.], 0., 85., 16.).view(size);
    let look = CoreLook { stamped: false, water: false, ..Default::default() };
    assert!(sink.stage_fed(&r.world.view()));
    sink.free_frame(&view, look, size, true).expect("the first free frame");
    let mut flight = FreeFlight::<()>::default();
    let mut quiet = |sink: &mut VoxelGpuSink<Offscreen>| {
        let sub = sink.free_submit(&mut flight, &view, look, size, false, ()).unwrap();
        assert!(sub.submitted, "a quiet frame draws: {sub:?}");
        sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
    };
    for _ in 0..3 {
        quiet(&mut sink);
    }
    let before = sink.gpu.creation_counts();
    for _ in 0..3 {
        quiet(&mut sink);
    }
    let made = sink.gpu.creation_counts();
    assert_eq!((made.buffers - before.buffers, made.bind_groups - before.bind_groups), (0, 0), "three quiet free frames made (buffers, bind groups)");
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new());
}
