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

/// The lit config [`lit_sink`] makes its sink from (a detail zoom builds its renderer from it).
fn lit_cfg(c: &Config) -> VoxelConfig {
    let mut cfg = VoxelConfig {
        px_per_voxel: 4,
        textures: false,
        vine_tiles: false,
        lighting: Lighting::Lit,
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        ..VoxelConfig::default()
    };
    cfg.light.volumetric = false;
    cfg
}

/// **RB-UNTANGLE-2 (Astra P1.1): a detail zoom on a split sink draws what main's zoom draws.**
/// The terrain world, staged; one sink split (its packer the presenter's one-cell twin) and a
/// dig adopted from a prepared packet; another packing for itself (main's path) staged with
/// the same edited world. Both zoom to 8 px a voxel (a new renderer replaces the old,
/// `projected_renderer`, nothing packed in between: a paused world). The split sink's new
/// renderer holds the old store's planes (roof, sky, canopy, glow) byte for byte, and its
/// fixed frame equals main's zoomed frame. Then a second dig is prepared and adopted onto the
/// new renderer and both frames match again. Rejects a replacement that panics on the twin's
/// one-cell planes, draws blank or stale planes, styles, poses or plants, or refuses the next
/// packet.
#[test]
fn a_detail_zoom_on_a_split_sink_draws_what_mains_zoom_draws() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 16, ..Config::default() };
    let Some(mut sink) = lit_sink(&c) else { return };
    let Some(mut main) = lit_sink(&c) else { return };
    let mut world = terrain(&c);
    stage(&mut sink, &world);
    let (flora, fauna) = bare();
    let mut side = sink.split_pack_side(1);
    let handover = Handover::default();
    handover.reset(1, (c.width, c.height, c.depth));
    let mut copier = SnapshotCopier::new(1);
    let mut snap = PackSnapshot::default();
    let mut adopt_edit = |world: &World, sink: &mut VoxelGpuSink<Offscreen>, side: &mut super::super::super::prepared::PackSide| {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            copier.fill(&world.view(), flora.view(), fauna.view(), &mut snap);
            snap.generation = 1;
            if let Prep::Ready(p) = side.prepare(&mut snap, PrepCtx::default()) {
                let pending = p.feed.light_pending;
                handover.publish(p);
                if !pending {
                    break;
                }
            }
            assert!(Instant::now() < deadline, "the edit's sky plane never landed");
            side.wait_sky(Duration::from_millis(20));
        }
        let adopted = sink.split().expect("a split sink").adopted;
        let p = handover.take(1, adopted).expect("a packet on the presenter's base");
        assert!(sink.adopt(p).is_ok(), "the packet was refused");
    };
    // The fixed view's frame, read back as the hosted presenter reads it.
    let fixed = |s: &mut VoxelGpuSink<Offscreen>| {
        let mut ring = cubarium_gpu::target::readback::ReadbackRing::new(&s.gpu, s.renderer.raster_size(), 1).expect("a ring");
        assert!(ring.submit_source(&s.gpu, &mut s.renderer, (), 0).expect("a fixed frame"), "the frame was not submitted");
        let mut out = Vec::new();
        ring.drain_source(&s.gpu, &mut s.renderer, |_, rgba| out = rgba.to_vec()).expect("the frame read back");
        assert!(!out.is_empty(), "no frame read back");
        out
    };
    set(&mut world, 6, 4, 9, Material::Air);
    adopt_edit(&world, &mut sink, &mut side);
    stage(&mut main, &world);

    let cfg = lit_cfg(&c);
    let proj = Projection::new(cfg.tilt_degrees, 8, cfg.raster_height, &c).unwrap();
    let before: Vec<Vec<u8>> = {
        let st = sink.renderer_parts().1.stored().expect("a staged store");
        vec![st.roof.to_vec(), st.sky.to_vec(), st.canopy.to_vec(), st.glow.to_vec()]
    };
    for s in [&mut sink, &mut main] {
        let next = s.projected_renderer(&cfg, proj).expect("a zoomed renderer");
        s.replace_renderer(next);
    }
    let after: Vec<Vec<u8>> = {
        let st = sink.renderer_parts().1.stored().expect("the new store");
        vec![st.roof.to_vec(), st.sky.to_vec(), st.canopy.to_vec(), st.glow.to_vec()]
    };
    for (k, name) in ["roof", "sky", "canopy", "glow"].into_iter().enumerate() {
        assert!(before[k] == after[k], "the zoomed renderer's {name} plane is not the old store's");
    }
    assert!(before[1].iter().any(|&b| b != 0), "the sky plane is blank: the check is vacuous");
    let (a, b) = (fixed(&mut sink), fixed(&mut main));
    assert_eq!(a.len(), b.len());
    let off = differing(&a, &b);
    assert_eq!(off, 0, "the split sink's zoomed frame differs from main's in {off} px");

    set(&mut world, 30, 2, 2, Material::Air);
    adopt_edit(&world, &mut sink, &mut side);
    stage(&mut main, &world);
    let (a2, b2) = (fixed(&mut sink), fixed(&mut main));
    let off = differing(&a2, &b2);
    assert_eq!(off, 0, "after the next packet the frames differ in {off} px");
    assert!(differing(&a, &a2) > 0, "the second dig shows nowhere: the check is vacuous");
}

/// Prepare `world` on `side` until its sky plane is in, publish every packet, and adopt the
/// merged packet onto `sink` (RB-UNTANGLE-3 tests).
fn adopt_world(world: &World, sink: &mut VoxelGpuSink<Offscreen>, side: &mut super::super::super::prepared::PackSide, handover: &Handover) {
    let (flora, fauna) = bare();
    let mut copier = SnapshotCopier::new(1);
    let mut snap = PackSnapshot::default();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        copier.fill(&world.view(), flora.view(), fauna.view(), &mut snap);
        snap.generation = 1;
        if let Prep::Ready(p) = side.prepare(&mut snap, PrepCtx::default()) {
            let pending = p.feed.light_pending;
            handover.publish(p);
            if !pending {
                break;
            }
        }
        assert!(Instant::now() < deadline, "the edit's sky plane never landed");
        side.wait_sky(Duration::from_millis(20));
    }
    let adopted = sink.split().expect("a split sink").adopted;
    let p = handover.take(1, adopted).expect("a packet on the presenter's base");
    assert!(sink.adopt(p).is_ok(), "the packet was refused");
}

/// **RB-UNTANGLE-3 (Astra P1.3): a whole volume goes up in slices and shows at once.** The
/// terrain world (48 × 12 × 16), split, its slices set to two z planes (eight frames for the
/// volume). Water poured over most columns (past a quarter of the bricks: a whole-volume
/// packet) is adopted. Until the frame carrying the last slice, each free frame carries at
/// most two planes, owes the upload and draws exactly the picture before the pour (the last
/// complete volume); the frame carrying the last slice draws exactly what a fresh renderer
/// draws of the poured world, and nothing new is staged meanwhile. Rejects a whole volume
/// carried in one frame, more than a slice a frame, a half-updated picture, or a flip that
/// never comes.
#[test]
fn a_whole_volume_goes_up_in_slices_and_shows_at_once() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 16, ..Config::default() };
    let look = CoreLook { primary: cubarium_gpu::wgpu_backend::render_core::MESH_4X, ..look() };
    let view = CoreCamera::perspective([24.0, 4.0, 8.0], 60.0, 35.0, free_cam::FOV_Y_DEG, 30.0).view(SIZE);
    let Some(mut sink) = lit_sink(&c) else { return };
    let mut world = terrain(&c);
    stage(&mut sink, &world);
    let mut side = sink.split_pack_side(1);
    let handover = Handover::default();
    handover.reset(1, (c.width, c.height, c.depth));
    sink.renderer.set_slice_bytes(u64::from(c.width * c.height) * 4 * 2);
    assert_eq!(sink.renderer.slice_planes(), 2);
    let mut flight = FreeFlight::<()>::default();
    let frame = |sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<()>| {
        let sub = sink.free_submit(flight, &view, look, SIZE, true, ()).unwrap();
        assert!(sub.submitted, "no frame submitted");
        let mut out = Vec::new();
        sink.free_poll(flight, true, |_, rows, _, _| out = grab(rows)).unwrap();
        (sub, out)
    };
    let (_, before) = frame(&mut sink, &mut flight);

    let full = c.voxel_volume() * 2.0;
    for z in 0..c.depth {
        for x in 10..c.width {
            world.apply(Command::AddWater { x: i64::from(x), y: 6, z, volume_m3: full });
        }
    }
    adopt_world(&world, &mut sink, &mut side, &handover);
    assert!(sink.renderer.waiting_carried().is_some_and(|c| c.full), "fixture: the pour did not make a whole-volume packet");
    assert!(sink.renderer.slicing(), "a whole volume not sliced");
    let Some(mut fresh) = lit_sink(&c) else { return };
    stage(&mut fresh, &world);
    let want = fresh.free_frame(&view, look, SIZE, true).unwrap().rgba;
    assert!(differing(&before, &want) > 0, "fixture: the pour shows nowhere in view");

    let mut last = 0;
    for n in 0..40 {
        assert!(!sink.renderer.can_stage(), "a pack staged over a volume going up");
        let (sub, out) = frame(&mut sink, &mut flight);
        let (at, depth) = sink.renderer.slicing_progress();
        if sink.renderer.slicing() {
            assert!(sub.upload_owed && !sub.uploaded, "frame {n}: a slice frame took the pack");
            assert!(at <= last + 2, "frame {n}: {} planes in one frame", at - last);
            assert_eq!(differing(&out, &before), 0, "frame {n}: a half-updated volume drawn");
            last = at;
            continue;
        }
        assert!(sub.uploaded, "the flip frame carried no upload");
        assert!(last + 2 >= depth, "the flip came before the slices (at {last} of {depth})");
        let off = differing(&out, &want);
        assert_eq!(off, 0, "the flipped frame differs from a fresh renderer's in {off} px");
        return;
    }
    panic!("the volume never flipped (at {last})");
}

/// **RB-UNTANGLE-3 (Astra P2.5 and P1.1): meshes never draw before their texels, and drain
/// with no new world.** A dig adopted on a split sink while the free camera's upload slot is
/// busy: the frame owes the upload, installs no mesh, and the mesh work stays owed (the hosted
/// free pass draws again while it is). The slot free, the next frame uploads and installs the
/// pack's meshes, and draws what a fresh renderer draws. Then a second dig whose texels go up
/// through the fixed view: a free frame with no upload of its own (a still camera, no new
/// world version) still installs its meshes, and nothing stays owed. Rejects new geometry over
/// old voxels, or meshes stranded until the world changes again.
#[test]
fn meshes_wait_for_their_texels_and_drain_without_a_new_world() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 16, ..Config::default() };
    let look = CoreLook { primary: cubarium_gpu::wgpu_backend::render_core::MESH_4X, ..look() };
    let view = CoreCamera::perspective([12.0, 3.0, 8.0], 60.0, 35.0, free_cam::FOV_Y_DEG, 26.0).view(SIZE);
    let Some(mut sink) = lit_sink(&c) else { return };
    let mut world = terrain(&c);
    stage(&mut sink, &world);
    let mut side = sink.split_pack_side(1);
    let handover = Handover::default();
    handover.reset(1, (c.width, c.height, c.depth));
    let mut flight = FreeFlight::<()>::default();
    assert!(sink.free_submit(&mut flight, &view, look, SIZE, true, ()).unwrap().submitted);
    sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();

    set(&mut world, 6, 4, 9, Material::Air);
    set(&mut world, 7, 4, 9, Material::Air);
    adopt_world(&world, &mut sink, &mut side, &handover);
    assert!(sink.mesh_work_pending(), "fixture: the dig brought no meshes");
    flight.hold_upload(true);
    let sub = sink.free_submit(&mut flight, &view, look, SIZE, true, ()).unwrap();
    assert!(sub.upload_owed && !sub.uploaded, "fixture: the busy slot took the upload");
    assert!(sub.installed.is_none_or(|r| r.chunks == 0), "meshes installed before their texels went up");
    assert!(sink.mesh_work_pending(), "the meshes were dropped while their texels waited");
    sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
    flight.hold_upload(false);
    let sub = sink.free_submit(&mut flight, &view, look, SIZE, true, ()).unwrap();
    assert!(sub.uploaded && sub.installed.is_some_and(|r| r.chunks > 0), "the upload's frame installed no meshes");
    assert!(!sink.mesh_work_pending(), "mesh work left owed");
    let mut got = Vec::new();
    sink.free_poll(&mut flight, true, |_, rows, _, _| got = grab(rows)).unwrap();
    let Some(mut fresh) = lit_sink(&c) else { return };
    stage(&mut fresh, &world);
    let want = fresh.free_frame(&view, look, SIZE, true).unwrap().rgba;
    let off = differing(&got, &want);
    assert_eq!(off, 0, "the frame differs from a fresh renderer's in {off} px");

    set(&mut world, 8, 4, 9, Material::Air);
    adopt_world(&world, &mut sink, &mut side, &handover);
    let mut ring = cubarium_gpu::target::readback::ReadbackRing::new(&sink.gpu, sink.renderer.raster_size(), 1).expect("a ring");
    assert!(ring.submit_source(&sink.gpu, &mut sink.renderer, (), 0).expect("a fixed frame"));
    ring.drain_source(&sink.gpu, &mut sink.renderer, |_, _| {}).expect("the fixed frame read back");
    assert!(sink.renderer.waiting_carried().is_none(), "fixture: the fixed frame left the pack waiting");
    assert!(sink.mesh_work_pending(), "fixture: the second dig brought no meshes");
    let sub = sink.free_submit(&mut flight, &view, look, SIZE, false, ()).unwrap();
    assert!(sub.installed.is_some_and(|r| r.chunks > 0), "a frame with no new world left the meshes waiting");
    assert!(!sink.mesh_work_pending(), "mesh work left owed");
    sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
}
