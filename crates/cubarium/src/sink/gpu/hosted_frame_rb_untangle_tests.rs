//! GPU-only: labd's 5090 lane. Lit worlds with the sky never baked avoid sky-worker readiness
//! loops (the render core draws only the lit tier).
#![forbid(unsafe_code)]
use super::super::super::prepared::{Handover, Prep, PrepCtx};
use super::super::super::snapshot::{PackSnapshot, SnapshotCopier};
use super::*;
use std::sync::mpsc;

fn unbaked_sink(c: &Config) -> VoxelGpuSink<Offscreen> {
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
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, c).unwrap();
    VoxelGpuSink::offscreen_with(
        &cfg,
        proj,
        None,
        OffscreenOptions {
            sky: super::super::super::SkyBake::Never,
            ..Default::default()
        },
    )
    .expect("the required labd GPU device")
}

#[test]
fn rb_first_adopted_frame_equals_the_locked_pack_after_skips_and_give_back() {
    let c = Config {
        width: 32,
        height: 12,
        depth: 16,
        ..Config::default()
    };
    for primary in [
        cubarium_gpu::wgpu_backend::render_core::MESH_4X,
        cubarium_gpu::wgpu_backend::render_core::Primary::Ray,
    ] {
        let look = CoreLook { primary, ..look() };
        let view = CoreCamera::perspective([15.0, 3.0, 8.0], 55.0, 45.0, free_cam::FOV_Y_DEG, 26.0)
            .view(SIZE);
        let (flora, fauna) = bare();
        let mut world = terrain(&c);
        let mut sink = unbaked_sink(&c);
        let mut copier = SnapshotCopier::new(1);
        let mut snap = PackSnapshot::default();
        copier.fill(&world.view(), flora.view(), fauna.view(), &mut snap);
        snap.generation = 1;
        assert!(sink.stage_snapshot(&mut snap));
        sink.set_clock(0, 0.0);
        let mut flight = FreeFlight::<()>::default();
        let mut initial = Vec::new();
        assert!(
            sink.free_submit(&mut flight, &view, look, SIZE, true, ())
                .unwrap()
                .submitted
        );
        sink.free_poll(&mut flight, true, |_, rows, _, _| initial.push(grab(rows)))
            .unwrap();
        let before = initial.pop().expect("the baseline frame");
        let mut side = sink.split_pack_side(1);
        let handover = Handover::default();
        handover.reset(1, (c.width, c.height, c.depth));
        for (i, (x, y, z, material)) in [
            (6, 4, 9, Material::Air),
            (15, 3, 8, Material::Rock),
            (16, 3, 8, Material::Rock),
        ]
        .into_iter()
        .enumerate()
        {
            set(&mut world, x, y, z, material);
            copier.fill(&world.view(), flora.view(), fauna.view(), &mut snap);
            let Prep::Ready(p) = side.prepare(&mut snap, PrepCtx::default()) else {
                panic!("flat fixture waited for lighting");
            };
            // Exercise the slot's real publication/return race as well as skipped packs.
            if i == 1 {
                let refused = handover.take(1, 0).unwrap();
                handover.publish(p);
                handover.give_back(refused);
            } else {
                handover.publish(p);
            }
        }
        let p = handover
            .take(1, 0)
            .expect("all skipped edits, on base zero");
        assert!(sink.adopt(p).is_ok());
        let sub = sink
            .free_submit(&mut flight, &view, look, SIZE, true, ())
            .unwrap();
        assert!(
            sub.submitted && sub.uploaded,
            "adoption did not reach its first frame"
        );
        if matches!(
            primary,
            cubarium_gpu::wgpu_backend::render_core::Primary::Mesh { .. }
        ) {
            assert!(
                !sub.mesh_all && sub.remesh.map_or(0, |r| r.chunks) == 0,
                "presenter reclassified or meshed"
            );
            assert!(
                sub.installed.is_some_and(|r| r.chunks > 0),
                "pack-made meshes were not installed"
            );
        }
        let mut after = Vec::new();
        sink.free_poll(&mut flight, true, |_, rows, _, _| after.push(grab(rows)))
            .unwrap();
        assert_eq!(after.len(), 1);
        let mut locked = unbaked_sink(&c);
        assert!(locked.stage_world(&world, &flora, &fauna));
        locked.set_clock(0, 0.0);
        let reference = locked.free_frame(&view, look, SIZE, true).unwrap().rgba;
        assert!(
            differing(&before, &reference) > 0,
            "fixture's skipped edits were invisible"
        );
        assert_eq!(
            differing(&after[0], &reference),
            0,
            "{primary:?}: first adopted frame differs from locked pack"
        );
        // Enough water-only bricks to promote the texel upload to whole. That must
        // still leave every mesh class alone, even though the upload is no longer tiled.
        for z in [0, 8] {
            for x in [0, 8, 16, 24] {
                world.apply(Command::AddWater {
                    x,
                    y: 10,
                    z,
                    volume_m3: c.voxel_volume(),
                });
            }
        }
        copier.fill(&world.view(), flora.view(), fauna.view(), &mut snap);
        let Prep::Ready(water) = side.prepare(&mut snap, PrepCtx::default()) else {
            panic!("flat water pack waited for lighting");
        };
        assert!(
            water.carried.full,
            "fixture must promote its water upload to whole"
        );
        assert_eq!(
            water.shape,
            super::super::super::prepared::CoreShape::Nothing
        );
        handover.publish(water);
        let base = sink.split().unwrap().adopted;
        assert!(sink.adopt(handover.take(1, base).unwrap()).is_ok());
        let sub = sink
            .free_submit(&mut flight, &view, look, SIZE, true, ())
            .unwrap();
        assert!(sub.submitted && sub.uploaded);
        assert!(!sub.mesh_all, "whole water upload reclassified the world");
        assert_eq!(
            (
                sub.shape_tiles,
                sub.installed.map_or(0, |r| r.chunks),
                sub.remesh.map_or(0, |r| r.chunks)
            ),
            (0, 0, 0)
        );
        let mut wet = Vec::new();
        sink.free_poll(&mut flight, true, |_, rows, _, _| wet.push(grab(rows)))
            .unwrap();
        assert_eq!(wet.len(), 1);
        let mut water_locked = unbaked_sink(&c);
        assert!(water_locked.stage_world(&world, &flora, &fauna));
        water_locked.set_clock(0, 0.0);
        let reference = water_locked
            .free_frame(&view, look, SIZE, true)
            .unwrap()
            .rgba;
        assert_eq!(
            differing(&wet[0], &reference),
            0,
            "whole water upload changed the picture"
        );
    }
}

#[test]
fn rb_presenting_and_plant_picking_complete_while_pack_is_held() {
    let c = Config {
        width: 32,
        height: 12,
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
    let (mut flora, fauna) = bare();
    let species = cubarium_voxel_flora::Species::Umbrellafrond;
    let wood = flora.config().species(species).wood_max * 0.5;
    assert!(flora.apply(
        &world,
        cubarium_voxel_flora::Command::Seed {
            x: 16,
            z: 8,
            species,
            wood
        }
    ));
    let mut sink = unbaked_sink(&c);
    assert!(sink.stage_world(&world, &flora, &fauna));
    sink.set_clock(0, 0.0);
    // Find a stamped plant cell directly from the packed texels, then point the camera at it.
    let cells = sink.packer.master();
    let k = cells
        .iter()
        .enumerate()
        .filter(|(_, t)| (t.0[0] >> 2) & 7 != 0)
        .max_by_key(|(i, _)| (*i as u32 / c.width) % c.height)
        .map(|(i, _)| i)
        .expect("fixture stamped a plant");
    let cell = [
        (k as u32) % c.width,
        (k as u32 / c.width) % c.height,
        k as u32 / (c.width * c.height),
    ];
    let cam = CoreCamera::perspective(
        cell.map(|v| v as f32 + 0.5),
        0.0,
        25.0,
        free_cam::FOV_Y_DEG,
        9.0,
    );
    // Build the core synchronously before installing the explicitly driven host.
    // Its usual background presenter is stopped below, so it cannot service a warm job.
    sink.free_frame(&cam.view(SIZE), look(), SIZE, true)
        .unwrap();
    let side = sink.split_pack_side(1);
    let host = host("rb-busy-frame");
    // Drive this test's presenter explicitly; no readiness polls or sleeps.
    host.shared.quit.store(true, Ordering::SeqCst);
    let threads = std::mem::take(&mut *host.shared.threads.lock().unwrap());
    for t in threads {
        t.thread().unpark();
        t.join().unwrap();
    }
    host.shared.quit.store(false, Ordering::SeqCst);
    host.set_core_only(true);
    host.set_free(true);
    host.free_set_sync(true);
    host.free_set_collide(Collide::Off);
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    let ticket = host.shared.warm_progress.begin();
    host.shared.install(sink, proj, true, ticket).unwrap();
    *host.shared.pack_side.lock().unwrap() = Some(side);
    host.shared.handover.reset(1, (c.width, c.height, c.depth));
    {
        let mut controls = host.shared.controls.lock().unwrap();
        let free = controls.free.as_mut().unwrap();
        free.rig = Some(FreeRig::new(cam));
        free.pointer = Some((SIZE.0 / 2, SIZE.1 / 2, 2.0));
    }
    // Warm pipelines and prove the requested pixel exercises the plant-owner lookup.
    host.shared.present(true).unwrap();
    let pick = host
        .free_pick()
        .expect("a pick from the completed synchronous frame");
    assert!(
        pick.hit.is_some_and(|h| h.kind == 2),
        "fixture's centre pixel must hit a plant: {:?}",
        pick.hit
    );
    assert!(pick.stand.is_some(), "idle pack must name the plant stand");
    host.take_frame().expect("warm frame");
    std::thread::scope(|scope| {
        let host = &host;
        let held = host.shared.pack_side.lock().unwrap();
        let (sent, received) = mpsc::sync_channel(1);
        let worker = scope.spawn(move || {
            // A distinct camera guarantees a new frame, rather than only a cursor probe
            // against the cached one. Its focus remains on the same plant voxel.
            host.shared
                .controls
                .lock()
                .unwrap()
                .free
                .as_mut()
                .unwrap()
                .rig = Some(FreeRig::new(CoreCamera {
                yaw_deg: cam.yaw_deg + 1.0,
                ..cam
            }));
            host.free_set_pointer(Some((SIZE.0 / 2, SIZE.1 / 2 + 1)), 2.0);
            host.shared.present(true).unwrap();
            sent.send(host.take_frame()).unwrap();
        });
        let result = received.recv_timeout(Duration::from_secs(2));
        drop(held);
        worker.join().unwrap();
        assert!(
            matches!(result, Ok(Some(_))),
            "presenting or plant picking waited for the pack"
        );
    });
    assert!(
        host.shared.stand_ask.waiting(),
        "busy plant lookup was not deferred"
    );
}
