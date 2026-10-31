//! RB-UNTANGLE-5: Astra's fourth review's fixes, on the GPU (labd; no windows). A child of
//! the independent RB-UNTANGLE-3 tests (`hosted_frame_rb3_independent_tests.rs`): their flat
//! fixture, camera, prepared packets and stopped host.
//!
//! - P1: the free camera's first meshes wait for the volume they are made against: opened
//!   while a newer volume is going up in slices, no frame (and no core) until the volume holds
//!   the version the CPU cells hold; the first frame is then the newest world, whole.
//! - P2: a world switch leaves no pick of the old world: one an old presenter pass publishes
//!   while the install waits for the sink's lock is cleared in the swap; a stand looked up at
//!   once comes only from the pack side of the pick's own world.
//! - The paused allocation failure: a staged mesh with no room in the pool (the pool held at
//!   its limit by a check seam, [`RenderCore::hold_mesh_pool_at_limit`]) recovers through
//!   whole meshes the pack thread makes with no snapshot, and the picture is the dug world.
#![forbid(unsafe_code)]

use super::*;
use std::sync::atomic::Ordering;

/// Let the device finish what was submitted (an upload-only frame's slot frees on it).
fn settle(sink: &VoxelGpuSink<Offscreen>) {
    let _ = sink.gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(10)) });
}

/// One fixed-view frame (the walk), read back: it carries whatever the waiting pack lets it.
fn fixed_frame(sink: &mut VoxelGpuSink<Offscreen>) {
    let mut ring = cubarium_gpu::target::readback::ReadbackRing::new(&sink.gpu, sink.renderer.raster_size(), 1).expect("a ring");
    assert!(ring.submit_source(&sink.gpu, &mut sink.renderer, (), 0).expect("a fixed frame"));
    ring.drain_source(&sink.gpu, &mut sink.renderer, |_, _| {}).expect("the fixed frame read back");
}

/// **P1: the first free entry while a newer volume slices waits for it.** The flat world is
/// shown whole by the fixed view (no core yet). The sink splits; a dig and water over every
/// column (a whole-volume packet) are adopted and go up in slices of three planes, the fixed
/// view carrying the first. The free view then opens for the first time: every frame while
/// the pack still waits is withheld, makes no core and still carries the next slice; the first
/// frame drawn is exactly a fresh renderer's frame of the newest world. Rejects first meshes
/// made from the newest cells over the older volume (a frame drawn, or a core made, before
/// the last slice), or uploads stalled while withheld.
#[test]
fn rb3_gpu_first_free_entry_waits_while_a_newer_volume_slices() {
    let _queues = preview_queues();
    let (c, mut world, mut sink) = fixture();
    fixed_frame(&mut sink);
    assert!(sink.renderer.front_complete() && !sink.core_built(), "fixture: the fixed view shows the world, no core yet");
    let mut side = sink.split_pack_side(1);
    prepared(&mut side, &world);
    sink.renderer.set_slice_bytes(u64::from(c.width * c.height) * 4 * 3);
    set(&mut world, 4, 1, 8, Material::Air);
    set(&mut world, 5, 1, 8, Material::Air);
    for z in 0..c.depth {
        for x in 0..c.width {
            world.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: c.voxel_volume() });
        }
    }
    adopt(&mut sink, &mut side, &world);
    assert!(sink.renderer.slicing(), "fixture: the newer volume is not sliced");
    fixed_frame(&mut sink);
    let (mut last, depth) = sink.renderer.slicing_progress();
    assert!(sink.renderer.slicing() && last > 0, "fixture: the fixed view carried no slice ({last} of {depth})");
    let (_, _, mut fresh) = fixture();
    assert!(fresh.stage_world(&world, &bare().0, &bare().1));
    let want = fresh.free_frame(&camera().view(SIZE), mesh_look(), SIZE, true).unwrap().rgba;

    let mut flight = FreeFlight::default();
    let mut withheld = 0;
    for n in 0..40 {
        let sub = sink.free_submit(&mut flight, &camera().view(SIZE), mesh_look(), SIZE, true, ()).unwrap();
        if sink.renderer.waiting_carried().is_some() {
            assert!(sub.withheld && !sub.submitted, "frame {n}: drawn before the volume held the CPU cells' version");
            assert!(!sink.core_built(), "frame {n}: the core's first meshes were made ahead of its volume");
            let (at, _) = sink.renderer.slicing_progress();
            assert!(at > last, "frame {n}: the uploads stopped while frames were withheld (at {at})");
            last = at;
            withheld += 1;
            settle(&sink);
            continue;
        }
        assert!(sub.submitted && sink.core_built(), "frame {n}: the volume is whole and no frame was drawn");
        let mut pixels = vec![];
        sink.free_poll(&mut flight, true, |_, rows, _, _| pixels = grab(rows)).unwrap();
        assert!(withheld >= 1, "fixture: the free view opened after the last slice");
        assert!(pixels == want, "the first free frame is not the newest world whole ({} px differ)", differing(&pixels, &want));
        return;
    }
    panic!("the newer volume never completed (at {last} of {depth})");
}

/// **P2: a pick an old presenter pass publishes during the install is cleared.** World 1 is
/// installed; while an old pass holds the sink's lock, world 2's install starts (it has taken
/// its generation and waits for the lock; a clear made before the lock gets the chance to
/// run first, bounded at 200 ms). The old pass then publishes its pick and asks its stand,
/// and ends. Once installed, no pick and no question of world 1 is left. Rejects a clear
/// made outside the sink swap (the old pick survives it).
#[test]
fn rb3_gpu_install_clears_a_pick_an_old_pass_publishes_meanwhile() {
    let _queues = preview_queues();
    let (c, _, old_sink) = fixture();
    let h = manual_host("rb5-pick-swap");
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    let first = h.shared.install(old_sink, proj, true, h.shared.warm_progress.begin()).unwrap();
    let (_, _, new_sink) = fixture();
    let ticket = h.shared.warm_progress.begin();
    let serial_before = h.shared.pick_serial.load(Ordering::SeqCst);
    let pass = h.shared.sink.lock().unwrap();
    assert_eq!(pass.as_ref().map(|s| s.generation), Some(first), "fixture: world 1 installed");
    let second = std::thread::scope(|s| {
        let swap = s.spawn(|| h.shared.install(new_sink, proj, true, ticket));
        let deadline = Instant::now() + Duration::from_secs(30);
        while h.shared.generation.load(Ordering::SeqCst) == first {
            assert!(Instant::now() < deadline, "the install never started");
            std::thread::yield_now();
        }
        let grace = Instant::now() + Duration::from_millis(200);
        while h.shared.pick_serial.load(Ordering::SeqCst) == serial_before && Instant::now() < grace {
            std::thread::yield_now();
        }
        let serial = {
            let mut slot = h.shared.free_pick.lock().unwrap();
            *slot = Some(FreePick { at: (1, 1), hit: None, animal: Some(7), stand: None, cam: camera(), size: SIZE, tag: 3 });
            h.shared.pick_serial.fetch_add(1, Ordering::SeqCst) + 1
        };
        h.shared.stand_ask.ask(serial, first, [1, 1, 1]);
        drop(pass);
        swap.join().expect("the install thread").expect("world 2 installed")
    });
    assert!(second > first, "fixture: world 2 is newer");
    assert!(h.free_pick().is_none(), "world 1's pick, published while the install waited, outlived the switch");
    assert!(!h.shared.stand_ask.waiting(), "world 1's stand question outlived the switch");
}

/// **P2: a stand looked up at once comes only from the pick's own world.** A plant stamped in
/// world 1's pack side, idle. Looked up for a pick of world 1: its stand, at once. For a pick
/// of world 2 (the presenter already on the new world, the pack side not yet swapped): not
/// taken from the old side; the question waits, and the old side answering leaves it for
/// world 2's side. A busy side defers too. Rejects the old world's stand on a new world's
/// pick.
#[test]
fn rb3_gpu_a_direct_stand_lookup_defers_across_worlds() {
    use cubarium_voxel_flora::{PlantStage, Site, Species};
    let _queues = preview_queues();
    let (_, world, mut sink) = fixture_with_height(40);
    let (mut flora, fauna) = bare();
    flora.place_plant(&world, Species::Vaulttree, Site { x: 8, y: 1, z: 8 }, PlantStage::Mature).expect("plant fixture");
    assert!(sink.stage_world(&world, &flora, &fauna));
    let side = sink.split_pack_side(1);
    let (cell, stand) = side
        .packer
        .stands
        .cells()
        .find_map(|(x, y, z)| side.stand_at([x, y, z]).map(|id| ([x, y, z], id)))
        .expect("stamped plant");
    let h = manual_host("rb5-stand-now");
    *h.shared.pack_side.lock().unwrap() = Some(side);
    assert_eq!(h.shared.stand_now(1, cell), Some(Some(stand)), "the idle side of the pick's own world did not answer at once");
    assert_eq!(h.shared.stand_now(2, cell), None, "a world 2 pick took world 1's stand at once");
    h.shared.stand_ask.ask(5, 2, cell);
    {
        let guard = h.shared.pack_side.lock().unwrap();
        h.shared.answer_stand(guard.as_ref().unwrap());
        assert_eq!(h.shared.stand_now(1, cell), None, "a busy side was read at once");
    }
    assert!(h.shared.stand_ask.waiting(), "world 1's side consumed world 2's question");
}

/// **The paused allocation failure recovers.** The flat world drawn free (meshes built), split,
/// on a stopped host; the pool is held at its limit (nothing past what it holds, as on a device
/// at its buffer limit). A dig is adopted and the world pauses (no snapshot from here on). The
/// pass staging the dig's meshes finds no room: whole meshes are owed and asked, nothing drawn
/// of mixed versions. The next boundary wakes the idle pack lane with no snapshot; its whole
/// chore makes the meshes; adopted, the next pass installs them, nothing stays owed, and the
/// free view draws exactly a fresh renderer's frame of the dug world. Rejects a no-room drop
/// that strands the meshes until the world changes, or a picture of mixed versions.
#[test]
fn rb3_gpu_paused_no_room_recovers_through_whole_meshes() {
    let _queues = preview_queues();
    let (c, mut world, mut sink) = fixture();
    let mut flight = FreeFlight::default();
    let (_, before) = frame(&mut sink, &mut flight);
    let mut side = sink.split_pack_side(1);
    prepared(&mut side, &world);
    set(&mut world, 2, 1, 8, Material::Air);
    set(&mut world, 3, 1, 8, Material::Air);
    let h = manual_host("rb5-no-room");
    h.shared.handover.reset(1, (c.width, c.height, c.depth));
    let packet = prepared(&mut side, &world);
    h.shared.handover.publish_with(packet, &side.packer.delta.master);
    *h.shared.pack_side.lock().unwrap() = Some(side);
    h.set_free(true);
    h.free_set_size(SIZE);
    h.free_set_sync(true);
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    h.shared.install(sink, proj, true, h.shared.warm_progress.begin()).unwrap();
    let mut state = h.shared.sink.lock().unwrap().take().unwrap();
    h.with_free(|f| {
        f.rig = Some(FreeRig::new(camera()));
        f.locked = false;
        f.look = mesh_look();
    });
    state.sink.set_free_live(true);
    assert!(state.sink.core.as_mut().unwrap().0.hold_mesh_pool_at_limit(), "fixture: no meshes to hold");
    h.shared.adopt_ready(&mut state);
    assert!(state.sink.mesh_work_pending(), "fixture: the dig brought no meshes");
    let asked = state.sink.split().unwrap().whole_asked;

    h.shared.present_free(&mut state, &mut vec![]).unwrap();
    assert!(state.sink.split().unwrap().meshes.owed, "fixture: the held pool found room for the dig's meshes");
    assert!(state.sink.split().unwrap().whole_asked > asked, "no room, and whole meshes were not asked");
    h.shared.adopt_ready(&mut state);
    let mut held = None;
    assert!(h.shared.lane.wait(&mut held, Some(Duration::ZERO)), "the whole request did not wake the idle pack lane");
    assert!(held.is_none(), "fixture: a snapshot was posted (the world is paused)");
    h.shared.whole_chore();
    for n in 0..8 {
        h.shared.adopt_ready(&mut state);
        h.shared.present_free(&mut state, &mut vec![]).unwrap();
        settle(&state.sink);
        if !state.sink.mesh_work_pending() && !state.sink.split().unwrap().meshes.owed {
            break;
        }
        assert!(n < 7, "the whole meshes never went in (paused)");
    }
    let got = state.sink.free_frame(&camera().view(SIZE), mesh_look(), SIZE, false).unwrap().rgba;
    let (_, _, mut fresh) = fixture();
    assert!(fresh.stage_world(&world, &bare().0, &bare().1));
    let want = fresh.free_frame(&camera().view(SIZE), mesh_look(), SIZE, true).unwrap().rgba;
    assert!(differing(&before, &want) > 0, "fixture: the dig shows nowhere in view");
    assert!(got == want, "after the recovery the free view is not the dug world ({} px differ)", differing(&got, &want));
}
