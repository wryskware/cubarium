//! Independent hosted/adoption tests. Run only on the lab GPU; no windows.
#![forbid(unsafe_code)]
use super::super::super::{
    prepared::{Handover, PackSide, Prep, PrepCtx},
    snapshot::{PackSnapshot, SnapshotCopier},
};
use super::*;
use cubarium_gpu::wgpu_backend::{mesh_core::MeshPrep, render_core::MeshWork};

/// RB-UNTANGLE-5: Astra's fourth review's fixes (this module's fixtures).
#[path = "hosted_frame_rb_untangle_5_tests.rs"]
mod rb_untangle_5;

fn fixture() -> (Config, World, VoxelGpuSink<Offscreen>) {
    fixture_with_height(16)
}

fn fixture_with_height(height: u32) -> (Config, World, VoxelGpuSink<Offscreen>) {
    let c = Config {
        width: 64,
        height,
        depth: 16,
        ..Config::default()
    };
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    let (flora, fauna) = bare();
    let sink = staged_sink(&world, &flora, &fauna);
    (c, world, sink)
}

fn staged_sink(world: &World, flora: &Flora, fauna: &Fauna) -> VoxelGpuSink<Offscreen> {
    let c = world.config();
    // The render core draws only the lit tier; the sky is never baked, so no sky-worker
    // readiness loop gates the frames.
    let mut cfg = VoxelConfig {
        textures: false,
        vine_tiles: false,
        lighting: Lighting::Lit,
        sim: cubarium_session::SimParams {
            world: c.clone(),
            ..Default::default()
        },
        ..VoxelConfig::default()
    };
    cfg.light.volumetric = false;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    let mut sink = VoxelGpuSink::offscreen_with(
        &cfg,
        proj,
        None,
        OffscreenOptions {
            sky: super::super::super::SkyBake::Never,
            ..Default::default()
        },
    )
    .expect("lab GPU required");
    assert!(sink.stage_world(world, flora, fauna));
    sink.set_clock(0, 0.0);
    sink
}

fn camera() -> CoreCamera {
    CoreCamera::perspective([1.0, 2.0, 8.0], 0.0, 35.0, free_cam::FOV_Y_DEG, 20.0)
}

fn mesh_look() -> CoreLook {
    CoreLook {
        primary: cubarium_gpu::wgpu_backend::render_core::MESH_4X,
        ..look()
    }
}

fn prepared(side: &mut PackSide, world: &World) -> Box<super::super::super::prepared::Prepared> {
    let (flora, fauna) = bare();
    let mut snapshot = PackSnapshot::default();
    SnapshotCopier::new(1).fill(&world.view(), flora.view(), fauna.view(), &mut snapshot);
    snapshot.generation = 1;
    match side.prepare(&mut snapshot, PrepCtx::default()) {
        Prep::Ready(p) => p,
        Prep::AwaitingLight => panic!("flat fixture unexpectedly waits for lighting"),
    }
}

fn adopt(sink: &mut VoxelGpuSink<Offscreen>, side: &mut PackSide, world: &World) {
    let h = Handover::default();
    let p = sink.renderer.params();
    h.reset(1, (p.width, p.height, p.depth));
    let packet = prepared(side, world);
    h.publish_with(packet, &side.packer.delta.master);
    let p = h.take(1, 0).unwrap();
    let incoming = p.voxels().as_ptr();
    let outgoing = sink.packer.delta.master.as_ptr();
    let whole = p.carried.full;
    let spent = sink.adopt(p).unwrap_or_else(|_| panic!("packet refused"));
    if whole {
        assert_eq!(
            sink.packer.delta.master.as_ptr(),
            incoming,
            "presenter copied the whole CPU volume"
        );
        assert_eq!(
            spent.voxels().as_ptr(),
            outgoing,
            "old CPU volume was not returned to the pack lane"
        );
    }
}

fn frame(
    sink: &mut VoxelGpuSink<Offscreen>,
    flight: &mut FreeFlight<()>,
) -> (free_cam::FreeSubmit, Vec<u8>) {
    let sub = sink
        .free_submit(flight, &camera().view(SIZE), mesh_look(), SIZE, true, ())
        .unwrap();
    assert!(sub.submitted);
    let mut pixels = vec![];
    sink.free_poll(flight, true, |_, rows, _, _| pixels = grab(rows))
        .unwrap();
    (sub, pixels)
}

#[test]
fn rb3_gpu_volume_slices_keep_the_complete_picture_until_the_flip() {
    let _queues = preview_queues();
    let (c, mut world, mut sink) = fixture();
    let mut flight = FreeFlight::default();
    let (_, old) = frame(&mut sink, &mut flight);
    let mut side = sink.split_pack_side(1);
    prepared(&mut side, &world);
    let plane_bytes = u64::from(c.width * c.height) * 4;
    sink.renderer.set_slice_bytes(plane_bytes * 3);
    let planes = sink.renderer.slice_planes();
    assert!(
        planes < c.depth,
        "fixture must exceed the exposed slice budget"
    );
    for z in 0..c.depth {
        for x in 0..c.width {
            world.apply(Command::AddWater {
                x: i64::from(x),
                y: 2,
                z,
                volume_m3: c.voxel_volume(),
            });
        }
    }
    adopt(&mut sink, &mut side, &world);
    assert!(sink.renderer.slicing());
    let (_, _, mut fresh) = fixture();
    assert!(fresh.stage_world(&world, &bare().0, &bare().1));
    let want = fresh
        .free_frame(&camera().view(SIZE), mesh_look(), SIZE, true)
        .unwrap()
        .rgba;
    assert_ne!(old, want, "fixture: water must change the picture");
    let frames = c.depth.div_ceil(planes);
    for n in 1..=frames {
        assert!(
            !sink.renderer.can_stage(),
            "a new packet could overwrite an incomplete volume"
        );
        let (sub, pixels) = frame(&mut sink, &mut flight);
        if n < frames {
            assert!(pixels == old, "frame {n}: a partial volume became visible");
            let (done, _) = sink.renderer.slicing_progress();
            assert!(
                done > (n - 1) * planes && done <= n * planes,
                "frame {n}: upload exceeded its exposed budget or stopped"
            );
            assert!(sub.upload_owed && !sub.uploaded);
        } else {
            assert!(
                sub.uploaded && !sink.renderer.slicing(),
                "volume did not flip after all slices"
            );
            assert!(
                pixels == want,
                "flip did not show the complete newest world"
            );
        }
    }
    assert!(frames > 1);
}

#[test]
fn rb3_gpu_busy_upload_keeps_both_seam_meshes_on_the_old_world() {
    let _queues = preview_queues();
    let (c, mut world, mut sink) = fixture();
    let mut flight = FreeFlight::default();
    let (_, old) = frame(&mut sink, &mut flight);
    let mut side = sink.split_pack_side(1);
    prepared(&mut side, &world);
    set(&mut world, 0, 1, 8, Material::Air);
    set(&mut world, c.width - 1, 1, 8, Material::Air);
    adopt(&mut sink, &mut side, &world);
    assert!(sink.mesh_work_pending());
    flight.hold_upload(true);
    let (busy, pixels) = frame(&mut sink, &mut flight);
    assert!(busy.upload_owed && !busy.uploaded);
    assert_eq!(
        busy.installed.map_or(0, |r| r.chunks),
        0,
        "mesh installed ahead of its texels"
    );
    assert_eq!(pixels, old, "busy upload changed the complete picture");
    assert!(sink.mesh_work_pending());
    flight.hold_upload(false);
    let (ready, pixels) = frame(&mut sink, &mut flight);
    assert_eq!(
        ready.installed.map_or(0, |r| r.chunks),
        2,
        "the ring seam did not become visible in one frame"
    );
    assert!(!sink.mesh_work_pending());
    let (_, _, mut fresh) = fixture();
    assert!(fresh.stage_world(&world, &bare().0, &bare().1));
    let want = fresh
        .free_frame(&camera().view(SIZE), mesh_look(), SIZE, true)
        .unwrap()
        .rgba;
    assert_ne!(old, want, "fixture: seam digs must be visible");
    assert_eq!(pixels, want);
}

// Stop the empty hosts presenter so each test explicitly drives its frame boundaries.
// This keeps the production present_free/adopt_ready/whole_chore paths under test without
// scheduling assertions. No world, device or pack thread exists at shutdown.
fn manual_host(name: &str) -> TestHost {
    let h = host(name);
    h.shared.shutdown();
    h.shared.quit.store(false, Ordering::SeqCst);
    h.shared.lane.lock().quit = false;
    h
}

/// Observe the app mailbox at the point each new picture is offered for copying.
/// Declining the copy gives us a real GPU readback without a second Vulkan device.
#[test]
fn hosted_handoff_posts_the_previous_view_before_the_next_submit() {
    use cubarium_gpu::handoff::{FrameHandoff, HandedCopy, SlotTicket};

    struct Readback {
        shared: Weak<Shared>,
        posts: Mutex<Vec<u64>>,
    }
    impl FrameHandoff for Readback {
        fn has_room(&self, _: (u32, u32)) -> bool { true }
        fn begin(&self, _: &cubarium_gpu::Gpu, _: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
            let posted = self.shared.upgrade().unwrap().mailbox.counts().0;
            self.posts.lock().unwrap().push(posted);
            None
        }
        fn also_read_back(&self) -> bool { true }
    }

    let _queues = preview_queues();
    let (c, _, sink) = fixture();
    let h = manual_host("early-handoff");
    h.set_free(true);
    h.free_set_size(SIZE);
    h.free_set_look(look());
    h.free_set_collide(Collide::Off);
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    h.shared.install(sink, proj, true, h.shared.warm_progress.begin()).unwrap();
    let mut state = h.shared.sink.lock().unwrap().take().unwrap();
    let observer = Arc::new(Readback { shared: Arc::downgrade(&h.shared), posts: Mutex::default() });
    state.free_flight.set_handoff(Some(observer.clone()));

    let draw = |state: &mut SinkState, out: &mut Vec<HostedFrame>, x, at, sync| {
        let mut cam = camera();
        cam.focus[0] = x;
        h.with_free(|f| {
            f.rig = Some(FreeRig::new(cam));
            f.locked = false;
        });
        h.free_set_pointer(Some(at), 0.0);
        h.free_set_sync(sync);
        h.shared.present_free(state, out).unwrap();
        cameras(&h).unwrap().0
    };

    let mut out = Vec::new();
    let at = (48, 32);
    let first = draw(&mut state, &mut out, 8.0, at, false);
    let (tag, submission) = state.free_flight.oldest().unwrap();
    state.sink.gpu.wait(Some(submission), Duration::from_secs(10)).unwrap();
    assert!(h.take_frame().is_none() && h.free_pick().is_none());

    // No normal presenter poll between draws. The first picture must already be
    // available when the second reaches the handoff, even though the cursor moved.
    let waits = state.sink.gpu.waits();
    let second = draw(&mut state, &mut out, 24.0, (52, 32), false);
    assert_eq!(state.sink.gpu.waits(), waits);
    assert_eq!(*observer.posts.lock().unwrap(), [0, 1]);
    assert!(out.is_empty());
    let frame = h.take_frame().unwrap();
    assert_eq!(frame.capture_view.unwrap().0, first);
    assert_eq!(frame.rgba.len(), (SIZE.0 * SIZE.1 * 4) as usize);
    assert_eq!(h.free_shown_camera(), Some(first));
    let pick = h.free_pick().unwrap();
    assert_eq!((pick.tag, pick.cam, pick.at), (tag, first, at));
    assert!(pick.hit.is_some());

    // A synchronous pass owns both the ready predecessor and its own picture.
    let (_, submission) = state.free_flight.oldest().unwrap();
    state.sink.gpu.wait(Some(submission), Duration::from_secs(10)).unwrap();
    let third = draw(&mut state, &mut out, 40.0, (56, 32), true);
    assert_eq!(*observer.posts.lock().unwrap(), [0, 1, 1]);
    assert_eq!(out.iter().map(|f| f.capture_view.unwrap().0).collect::<Vec<_>>(), [second, third]);
    assert_eq!(state.free_flight.in_flight(), 0);
    assert_eq!(h.shared.mailbox.counts(), (1, 0));
}

fn readback_handoff() -> Arc<dyn cubarium_gpu::handoff::FrameHandoff> {
    use cubarium_gpu::handoff::{FrameHandoff, HandedCopy, SlotTicket};

    struct Readback;
    impl FrameHandoff for Readback {
        fn has_room(&self, _: (u32, u32)) -> bool { true }
        fn begin(&self, _: &cubarium_gpu::Gpu, _: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> { None }
        fn also_read_back(&self) -> bool { true }
    }
    Arc::new(Readback)
}

#[test]
fn hosted_handoff_second_check_retires_only_the_previous_picture_and_pick() {
    let _queues = preview_queues();
    let (_, _, mut sink) = fixture();
    let mut flight = FreeFlight::default();
    flight.set_handoff(Some(readback_handoff()));
    let mut cam = camera();
    cam.focus[0] = 8.0;
    let a = free_cam::ProbeAt { at: (48, 32), cam, size: SIZE, radius: 0.0 };
    cam.focus[0] = 24.0;
    let b = free_cam::ProbeAt { at: (52, 32), cam, ..a };
    flight.set_probe(Some(a));
    let first = sink.free_submit(&mut flight, &a.cam.view(SIZE), look(), SIZE, true, a).unwrap();
    assert!(first.submitted && first.probed);
    let (_, submission) = flight.oldest().unwrap();
    sink.gpu.wait(Some(submission), Duration::from_secs(10)).unwrap();

    let timed = sink.gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    let mut frames = Vec::new();
    let mut picks = Vec::new();
    let waits = sink.gpu.waits();
    let mut checks = 0;
    flight.set_probe(Some(b));
    let second = sink.free_submit_with_delivery(&mut flight, &b.cam.view(SIZE), look(), SIZE, false, b, None, |sink, flight| {
        checks += 1;
        if checks == 1 {
            // Hold back the picture at the first check, even on a fast GPU.
            // The ready cursor read must wait for its picture.
            assert_eq!(sink.free_picks(flight, |_, _, _| panic!("early pick"))?, 0);
        } else {
            sink.free_poll(flight, false, |meta, _, times, _| frames.push((meta, times.is_some())))?;
            sink.free_picks(flight, |tag, probe, _| picks.push((tag, probe)))?;
        }
        Ok(())
    }).unwrap();
    assert_eq!(sink.gpu.waits(), waits);
    assert!(second.submitted && second.probed);
    assert_eq!(checks, 2);
    assert_eq!(frames, [(a, timed)]);
    assert_eq!(picks, [(first.tag, a)]);
    assert_eq!(second.tag, first.tag + 1);
    assert_eq!(flight.oldest().unwrap().0, second.tag);

    sink.free_poll(&mut flight, true, |meta, _, times, _| frames.push((meta, times.is_some()))).unwrap();
    sink.free_picks(&mut flight, |tag, probe, _| picks.push((tag, probe))).unwrap();
    assert_eq!(frames, [(a, timed), (b, timed)]);
    assert_eq!(picks, [(first.tag, a), (second.tag, b)]);
    assert_eq!(flight.in_flight(), 0);
}

#[test]
fn hosted_handoff_failed_second_check_keeps_the_predecessor_and_allows_retry() {
    let _queues = preview_queues();
    let (_, _, mut sink) = fixture();
    let mut flight = FreeFlight::default();
    flight.set_handoff(Some(readback_handoff()));
    let view = camera().view(SIZE);
    let first = sink.free_submit(&mut flight, &view, look(), SIZE, true, "first").unwrap();
    assert!(first.submitted);

    // Leave the predecessor pending at the midpoint, then fail delivery after
    // recording. Neither check depends on how fast the GPU really finishes.
    let waits = sink.gpu.waits();
    let mut checks = 0;
    let result = sink.free_submit_with_delivery(&mut flight, &view, look(), SIZE, false, "lost", None, |_, flight| {
        assert_eq!(flight.oldest().unwrap().0, first.tag);
        checks += 1;
        if checks == 2 { anyhow::bail!("failed delivery"); }
        Ok(())
    });
    assert_eq!(result.unwrap_err().to_string(), "failed delivery");
    assert_eq!(sink.gpu.waits(), waits);
    assert_eq!(flight.in_flight(), 1);

    let retry = sink.free_submit(&mut flight, &view, look(), SIZE, false, "retry").unwrap();
    assert!(retry.submitted);
    assert_eq!(retry.tag, first.tag + 1);
    let mut delivered = Vec::new();
    sink.free_poll(&mut flight, true, |meta, _, times, _| delivered.push((meta, times.is_some()))).unwrap();
    assert_eq!(delivered.iter().map(|f| f.0).collect::<Vec<_>>(), ["first", "retry"]);
    assert_eq!(delivered[0].1, delivered[1].1, "the retry inherited a discarded timing slot");
}

#[test]
fn rb3_gpu_paused_host_drains_a_staged_mesh_without_a_new_key() {
    let _queues = preview_queues();
    let (c, _, mut sink) = fixture();
    let _side = sink.split_pack_side(1);
    let h = manual_host("rb3-paused");
    h.set_free(true);
    h.free_set_size(SIZE);
    h.free_set_sync(true);
    let ticket = h.shared.warm_progress.begin();
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    h.shared.install(sink, proj, true, ticket).unwrap();
    let mut state = h.shared.sink.lock().unwrap().take().unwrap();
    h.with_free(|f| {
        f.rig = Some(FreeRig::new(camera()));
        f.locked = false;
        f.look = mesh_look();
    });
    h.shared.present_free(&mut state, &mut vec![]).unwrap();
    assert!(state.free_drawn.is_some());
    let p = state.sink.renderer.params();
    let cells: &[[u8; 4]] = bytemuck::cast_slice(&state.sink.packer.delta.master);
    let whole = MeshPrep::new([p.width, p.height, p.depth], false, cells).whole();
    let installed = state
        .sink
        .core
        .as_mut()
        .unwrap()
        .0
        .install_meshes(
            &state.sink.gpu,
            &state.sink.packer.delta.master,
            MeshWork {
                whole: Some(whole),
                budget: 1,
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
    assert!(
        installed.staging,
        "fixture: staged install must need another frame"
    );
    let key = state.free_drawn;
    let version = state.sink.renderer.content_version();
    h.shared.present_free(&mut state, &mut vec![]).unwrap();
    assert_eq!(state.free_drawn, key, "fixture: camera or look changed");
    assert_eq!(
        state.sink.renderer.content_version(),
        version,
        "fixture: world changed"
    );
    assert!(
        !state.sink.mesh_work_pending(),
        "paused host stranded the staged mesh"
    );
}

#[test]
fn rb3_gpu_paused_whole_request_wakes_and_installs_without_a_snapshot() {
    let _queues = preview_queues();
    let (c, world, mut sink) = fixture();
    let mut flight = FreeFlight::default();
    frame(&mut sink, &mut flight);
    let mut side = sink.split_pack_side(1);
    prepared(&mut side, &world); // Establish the packs classes, with no packet published.
    let h = manual_host("rb3-whole");
    *h.shared.pack_side.lock().unwrap() = Some(side);
    h.shared.handover.reset(1, (64, 16, 16));
    let ticket = h.shared.warm_progress.begin();
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    h.shared.install(sink, proj, true, ticket).unwrap();
    let mut state = h.shared.sink.lock().unwrap().take().unwrap();
    state.sink.split.as_mut().unwrap().meshes.drop_for_whole();
    state.sink.take_mesh_batch(false);
    let count = state.sink.split().unwrap().whole_asked;
    assert!(count > 0, "fixture: whole meshes were not requested");
    h.shared.adopt_ready(&mut state);
    let mut held = None;
    assert!(
        h.shared.lane.wait(&mut held, Some(Duration::ZERO)),
        "whole request did not wake the idle pack lane"
    );
    assert!(held.is_none(), "fixture must have no new snapshot");
    h.shared.whole_chore();
    h.shared.adopt_ready(&mut state);
    assert!(
        state.sink.mesh_work_pending(),
        "whole recovery waited for a new snapshot"
    );
    let sub = state
        .sink
        .free_submit(
            &mut state.free_flight,
            &camera().view(SIZE),
            mesh_look(),
            SIZE,
            false,
            FreeMeta {
                tag: 0,
                frame: HostedFrame::default(),
                cam: camera(),
                size: SIZE,
                look: mesh_look(),
            },
        )
        .unwrap();
    assert!(
        sub.installed.is_some_and(|r| r.chunks > 0),
        "paused whole meshes were not installed"
    );
    h.shared
        .free_deliver(&mut state, true, &mut vec![])
        .unwrap();
    assert!(!state.sink.mesh_work_pending());
    assert_eq!(h.shared.prep_ctx.lock().unwrap().whole_asked, count);
}

#[test]
fn rb3_gpu_stand_reply_checks_pick_identity_and_world_in_the_real_handler() {
    use cubarium_voxel_flora::{PlantStage, Site, Species};
    let _queues = preview_queues();
    let (_, world, mut sink) = fixture_with_height(40);
    let (mut flora, fauna) = bare();
    flora
        .place_plant(
            &world,
            Species::Vaulttree,
            Site { x: 8, y: 1, z: 8 },
            PlantStage::Mature,
        )
        .expect("plant fixture");
    assert!(sink.stage_world(&world, &flora, &fauna));
    let side = sink.split_pack_side(1);
    let (cell, stand) = side
        .packer
        .stands
        .cells()
        .find_map(|(x, y, z)| side.stand_at([x, y, z]).map(|id| ([x, y, z], id)))
        .expect("stamped plant");
    let h = manual_host("rb3-picks");
    let write = |serial, hit| {
        let mut slot = h.shared.free_pick.lock().unwrap();
        *slot = Some(FreePick {
            at: (1, 1),
            hit,
            animal: None,
            stand: None,
            cam: camera(),
            size: SIZE,
            tag: 91,
        });
        h.shared.pick_serial.store(serial, Ordering::SeqCst);
    };
    let plant = Some(SurfaceHit {
        cell,
        face: 1,
        kind: 2,
        material: 4,
        depth: 1.0,
        plant_slot: None,
    });
    write(10, plant);
    h.shared.stand_ask.ask(10, 1, cell);
    h.shared.answer_stand(&side);
    assert_eq!(
        h.free_pick().unwrap().stand,
        Some(stand),
        "the requesting pick lost its answer"
    );
    for (serial, generation, hit) in [(11, 1, plant), (12, 1, None), (10, 2, plant)] {
        h.shared.stand_ask.ask(10, generation, cell);
        write(serial, hit); // New plant probe or sky probe, all sharing the same frame tag.
        h.shared.answer_stand(&side);
        assert_eq!(
            h.free_pick().unwrap().stand,
            None,
            "old plant answer landed on another pick or world"
        );
    }
}

#[test]
fn rb3_gpu_staged_seam_group_flips_every_member_together() {
    use cubarium_gpu::wgpu_backend::mesh_core::{MeshCore, MeshStage};
    let _queues = preview_queues();
    let (c, mut world, mut sink) = fixture();
    frame(&mut sink, &mut FreeFlight::default());
    let core = &sink.core.as_ref().unwrap().0;
    let mut mesh = MeshCore::new(&sink.gpu, &sink.renderer, core.bricks(), core.sky_cut()).unwrap();
    let old = mesh.read_meshes(&sink.gpu).unwrap();
    let mut side = sink.split_pack_side(1);
    prepared(&mut side, &world);
    set(&mut world, 0, 1, 8, Material::Air);
    set(&mut world, c.width - 1, 1, 8, Material::Air);
    let packet = prepared(&mut side, &world);
    let group = packet.meshes().to_vec();
    assert_eq!(group.len(), 2, "fixture must cross the ring seam");
    let budget = group.iter().map(|(_, m)| m.quads() as u64).max().unwrap();
    assert!(group.iter().map(|(_, m)| m.quads() as u64).sum::<u64>() > budget);
    let cells: &[[u8; 4]] = bytemuck::cast_slice(&side.packer.delta.master);
    let want: Vec<_> = MeshPrep::new([c.width, c.height, c.depth], false, cells)
        .whole()
        .meshes
        .into_iter()
        .map(|(_, m)| m)
        .collect();
    assert!(old != want, "fixture: seam meshes must change");
    mesh.reload_classes(cells, &[([0; 3], [c.width, c.height, c.depth])])
        .unwrap();
    mesh.stage(&sink.gpu, MeshStage::Group(group)).unwrap();
    let first = mesh.step_staged(&sink.gpu, budget).unwrap();
    assert!(first.quads <= budget && first.shown.is_none() && !first.no_room);
    assert!(
        mesh.read_meshes(&sink.gpu).unwrap() == old,
        "staged seam became visible before all its members"
    );
    let last = mesh.step_staged(&sink.gpu, budget).unwrap();
    assert!(last.quads <= budget && last.shown.is_some_and(|r| r.chunks == 2));
    assert!(
        mesh.read_meshes(&sink.gpu).unwrap() == want,
        "staged seam did not switch to the complete new meshes"
    );
    assert!(!mesh.staging());
}

#[test]
fn present_wakes_for_a_prepared_snapshot_a_whole_mesh_and_a_camera_switch() {
    let _queues = preview_queues();
    let (c, world, mut sink) = fixture();
    let host = manual_host("present-pack-wake");
    let mut flight = FreeFlight::default();
    frame(&mut sink, &mut flight);
    *host.shared.pack_side.lock().unwrap() = Some(sink.split_pack_side(1));
    host.shared.handover.reset(1, (c.width, c.height, c.depth));
    let (flora, fauna) = bare();
    let mut snap = PackSnapshot::default();
    SnapshotCopier::new(1).fill(&world.view(), flora.view(), fauna.view(), &mut snap);
    snap.generation = 1;
    let bell = &host.shared.bell;
    let before = bell.count();
    host.shared.pack_snapshot(&mut snap, &mut None);
    assert_ne!(bell.count(), before, "new snapshot available");
    {
        // FINE-PLANTS-9: an ask names its world, here the pack side's (the presenter's
        // `adopt_ready` sets both).
        let mut ctx = host.shared.prep_ctx.lock().unwrap();
        ctx.whole_asked += 1;
        ctx.generation = 1;
    }
    let before = bell.count();
    host.shared.whole_chore();
    assert_ne!(bell.count(), before, "requested whole mesh available");
    for mode in [true, false] {
        let before = bell.count();
        host.set_free(mode);
        assert_ne!(bell.count(), before, "camera changed");
        let before = bell.count();
        host.set_free(mode);
        assert_eq!(bell.count(), before, "camera already selected");
    }
}

#[path = "hosted_shadow_map_audit.rs"]
mod hosted_shadow_map_audit;
#[path = "hosted_one_light_independent.rs"]
mod one_light;

#[path = "hosted_map_default_transitions.rs"]
mod hosted_map_default_transitions;
