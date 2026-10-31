//! RB-UNTANGLE-TESTS: the free camera's frames once the pack runs off the presenter
//! (`prepared.rs`): the pack thread's state prepares packets ([`PackSide::prepare`]), the
//! presenter adopts them ([`VoxelGpuSink::adopt`]) and draws.
//!
//! Contract: for a fixed world, the frame drawn after adopting the packets of its edits is the
//! frame a renderer that packed the same world under its own lock (main's path: a fresh sink's
//! synchronous pack and frame) draws, pixel for pixel; a packet published over before it was
//! adopted loses nothing; a dig's meshes come made by the pack (the core writes them, no whole
//! reclass), and water poured makes no mesh work at all. Oracle: a fresh sink's synchronous
//! frame of the same world and view. A child of `hosted_frame_tests` (its sink and world
//! fixtures); a GPU test (labd).
#![forbid(unsafe_code)]

use super::super::super::prepared::{Handover, Prep, PrepCtx};
use super::super::super::snapshot::{PackSnapshot, SnapshotCopier};
use super::*;

/// **A world adopted from prepared packets draws what main's locked pack draws.** The terrain
/// world (48 × 12 × 16, lit, the app's mesh primary), staged and split. Then three edits, each
/// prepared off the presenter until its sky plane is in: (1) a dig and a pour prepared and
/// published one after the other before the presenter takes either (the pour's packet absorbs
/// the dig's); (2) a second dig alone; (3) water alone. After each adoption the frame equals a
/// fresh renderer's synchronous frame of the world, and the edit shows (the frame before it
/// differs). The digs' frames write meshes the pack thread made and reclass nothing whole; the
/// water's frame writes no mesh and reclasses nothing. Rejects a lost absorbed edit, a picture
/// unlike main's, a dig that reclasses the whole world or a pour that remeshes.
#[test]
fn an_adopted_world_draws_what_the_locked_pack_drew() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 16, ..Config::default() };
    let look = CoreLook { primary: cubarium_gpu::wgpu_backend::render_core::MESH_4X, ..look() };
    let view = CoreCamera::perspective([12.0, 3.0, 8.0], 60.0, 35.0, free_cam::FOV_Y_DEG, 26.0).view(SIZE);
    let Some(mut sink) = lit_sink(&c) else { return };
    let mut world = terrain(&c);
    stage(&mut sink, &world);
    let (flora, fauna) = bare();
    let mut side = sink.split_pack_side(1);
    let handover = Handover::default();
    handover.reset(1, (c.width, c.height, c.depth));
    let mut copier = SnapshotCopier::new(1);
    let mut snap = PackSnapshot::default();
    let mut flight = FreeFlight::<()>::default();
    let mut frames = Vec::new();
    assert!(sink.free_submit(&mut flight, &view, look, SIZE, true, ()).unwrap().submitted);
    sink.free_poll(&mut flight, true, |_, rows, _, _| frames.push(grab(rows))).unwrap();

    // Prepare `world` until its sky plane is in, publishing every packet.
    let mut prepare = |world: &World, side: &mut super::super::super::prepared::PackSide| {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            copier.fill(&world.view(), flora.view(), fauna.view(), &mut snap);
            snap.generation = 1;
            if let Prep::Ready(p) = side.prepare(&mut snap, PrepCtx::default()) {
                let pending = p.feed.light_pending;
                handover.publish(p);
                if !pending {
                    return;
                }
            }
            assert!(Instant::now() < deadline, "the edit's sky plane never landed");
            side.wait_sky(Duration::from_millis(20));
        }
    };
    let dig = |world: &mut World, x: u32| {
        set(world, x, 4, 9, Material::Air);
        set(world, x + 1, 4, 9, Material::Air);
    };
    let pour = |world: &mut World, x: u32| {
        let full = c.voxel_volume() * 2.0;
        world.apply(Command::AddWater { x: i64::from(x), y: 2, z: 4, volume_m3: full });
        world.apply(Command::AddWater { x: i64::from(x) + 1, y: 2, z: 4, volume_m3: full });
    };
    for (what, terrain_moved) in [("dig, then pour, adopted once", true), ("a second dig", true), ("water alone", false)] {
        match what {
            "dig, then pour, adopted once" => {
                dig(&mut world, 6);
                prepare(&world, &mut side);
                pour(&mut world, 26);
                prepare(&world, &mut side);
            }
            "a second dig" => {
                dig(&mut world, 8);
                prepare(&world, &mut side);
            }
            _ => {
                pour(&mut world, 12);
                prepare(&world, &mut side);
            }
        }
        let adopted = sink.split().expect("a split sink").adopted;
        let p = handover.take(1, adopted).expect("a packet on the presenter's base");
        assert!(sink.adopt(p).is_ok(), "{what}: the packet was refused");
        assert!(!handover.waiting(), "{what}: a packet was left behind");
        let sub = sink.free_submit(&mut flight, &view, look, SIZE, true, ()).unwrap();
        assert!(sub.submitted && sub.uploaded, "{what}: the frame after adoption carried no upload");
        assert!(!sub.mesh_all, "{what}: the core reclassed the whole world");
        let installed = sub.installed.map_or(0, |r| r.chunks);
        let remeshed = sub.remesh.map_or(0, |r| r.chunks);
        if terrain_moved {
            assert!(installed > 0, "{what}: no mesh came from the pack thread");
        } else {
            assert_eq!((installed, remeshed, sub.shape_tiles), (0, 0, 0), "{what}: water made mesh work");
        }
        assert_eq!(remeshed, 0, "{what}: the presenter meshed chunks itself");
        sink.free_poll(&mut flight, true, |_, rows, _, _| frames.push(grab(rows))).unwrap();
        let Some(mut fresh) = lit_sink(&c) else { return };
        stage(&mut fresh, &world);
        let want = fresh.free_frame(&view, look, SIZE, true).unwrap().rgba;
        let off = differing(frames.last().unwrap(), &want);
        assert_eq!(off, 0, "{what}: the adopted frame differs from main's locked pack in {off} px");
        let shown = differing(&frames[frames.len() - 2], &want);
        assert!(shown > 0, "{what}: the edit shows nowhere in view");
    }
}
