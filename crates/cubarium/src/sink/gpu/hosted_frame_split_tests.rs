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
    // RB-UNTANGLE-6: each dig takes the two top cells of plateau columns `x`, `x + 1` (rock
    // at y 2..=2 + min(x / 2, 4)), opening a pit this camera looks into. Cells inside the
    // plateau are walled in (or open only to +x, and every ray here runs toward +x): a dig
    // there draws nothing new on any renderer, and a lost edit would pass unseen.
    let dig = |world: &mut World, x: u32| {
        let top = 2 + (x / 2).min(4);
        assert_eq!(top, 2 + ((x + 1) / 2).min(4), "fixture: the dig spans two plateau heights");
        set(world, x, top, 9, Material::Air);
        set(world, x + 1, top, 9, Material::Air);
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
                // Past the plateau's shadow: the ray to x 12 at z 4 crosses x 9 at y ~5.4, under
                // the plateau's top (y 7), so water there is hidden; at x 30 it crosses at y ~11.5.
                pour(&mut world, 30);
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
    publish_world(world, side, handover);
    let adopted = sink.split().expect("a split sink").adopted;
    let p = handover.take(1, adopted).expect("a packet on the presenter's base");
    assert!(sink.adopt(p).is_ok(), "the packet was refused");
}

/// Prepare `world` on `side` until its sky plane is in and publish every packet (the
/// presenter takes none).
fn publish_world(world: &World, side: &mut super::super::super::prepared::PackSide, handover: &Handover) {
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
    let mut flight = FreeFlight::<()>::default();
    let frame = |sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<()>| {
        let sub = sink.free_submit(flight, &view, look, SIZE, true, ()).unwrap();
        assert!(sub.submitted, "no frame submitted");
        let mut out = Vec::new();
        sink.free_poll(flight, true, |_, rows, _, _| out = grab(rows)).unwrap();
        (sub, out)
    };
    // RB-UNTANGLE-4: the world's first volume goes up whole before the slices shrink (a
    // fresh renderer's sliced first volume shows no frame until complete: its own test).
    let (_, before) = frame(&mut sink, &mut flight);
    sink.renderer.set_slice_bytes(u64::from(c.width * c.height) * 4 * 2);
    assert_eq!(sink.renderer.slice_planes(), 2);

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

/// Let the device finish what was submitted (an upload-only frame's slot frees on it).
fn settle(sink: &VoxelGpuSink<Offscreen>) {
    let _ = sink.gpu.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(10)) });
}

/// A free frame of `view` (the upload asked), read back when one was drawn.
fn free_once(sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<()>, view: &CoreView, look: CoreLook) -> (free_cam::FreeSubmit, Option<Vec<u8>>) {
    let sub = sink.free_submit(flight, view, look, SIZE, true, ()).unwrap();
    let mut out = None;
    if sub.submitted {
        sink.free_poll(flight, true, |_, rows, _, _| out = Some(grab(rows))).unwrap();
    }
    settle(sink);
    (sub, out)
}

/// **RB-UNTANGLE-4: a staged version's texels, classes and meshes show in one frame, never
/// apart; newer packets wait meanwhile.** The terrain world on a split sink, the free camera
/// drawing (its core meshed), a frame writing one quad of meshes at most. A dig across the
/// ring's three chunks is adopted: every frame until its meshes are written holds its pack
/// (no upload, nothing installed) and draws exactly the picture before the dig; the frame
/// that writes the last mesh carries the texels up, flips the meshes and draws exactly what a
/// fresh renderer draws of the dug world. While it is staged, two newer digs are published:
/// the presenter adopts neither (the second absorbs the first in the slot); once flipped, the
/// merged packet is adopted and shows whole the same way. Rejects a frame of new texels over
/// old meshes (or old texels under new meshes), a version shown in pieces, or a newer packet
/// adopted over a version still staged.
#[test]
fn a_staged_version_shows_whole_in_one_frame() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 16, ..Config::default() };
    let look = CoreLook { primary: cubarium_gpu::wgpu_backend::render_core::MESH_4X, ..look() };
    let view = CoreCamera::perspective([24.0, 4.0, 8.0], 70.0, 40.0, free_cam::FOV_Y_DEG, 40.0).view(SIZE);
    let Some(mut sink) = lit_sink(&c) else { return };
    let mut world = terrain(&c);
    stage(&mut sink, &world);
    let mut side = sink.split_pack_side(1);
    let handover = Handover::default();
    handover.reset(1, (c.width, c.height, c.depth));
    let mut flight = FreeFlight::<()>::default();
    let (_, before) = free_once(&mut sink, &mut flight, &view, look);
    let mut before = before.expect("the first frame");
    assert!(sink.core_has_meshes(), "fixture: the core has no meshes");
    sink.set_free_live(true);
    sink.set_install_budget(1);

    let mut show = |world: &mut World, sink: &mut VoxelGpuSink<Offscreen>, side: &mut super::super::super::prepared::PackSide, edits: &dyn Fn(&mut World), newer: bool| {
        edits(world);
        adopt_world(world, sink, side, &handover);
        let Some(mut fresh) = lit_sink(&c) else { return None };
        stage(&mut fresh, world);
        let want = fresh.free_frame(&view, look, SIZE, true).unwrap().rgba;
        assert!(differing(&before, &want) > 0, "fixture: the edit shows nowhere in view");
        let mut held = 0;
        for n in 0..200 {
            if newer && n == 0 {
                let mut w2 = world.clone();
                set(&mut w2, 33, 1, 9, Material::Air);
                publish_world(&w2, side, &handover);
                set(&mut w2, 34, 1, 9, Material::Air);
                publish_world(&w2, side, &handover);
                assert!(handover.waiting(), "fixture: no newer packet waits");
            }
            let (sub, out) = free_once(sink, &mut flight, &view, look);
            let out = out.expect("a frame drawn");
            if sub.held {
                held += 1;
                assert!(!sub.uploaded && sub.installed.is_none(), "frame {n}: a held version showed a part");
                assert!(!sink.may_adopt(), "frame {n}: a newer packet may be adopted over a staged version");
                assert_eq!(differing(&out, &before), 0, "frame {n}: the picture moved before the version flipped");
                continue;
            }
            assert!(sub.uploaded && sub.installed.is_some_and(|r| r.chunks > 0), "frame {n}: texels and meshes went apart");
            let off = differing(&out, &want);
            assert_eq!(off, 0, "frame {n}: the flipped frame differs from a fresh renderer's in {off} px");
            assert!(!sink.mesh_work_pending(), "work left after the flip");
            before = out;
            return Some(held);
        }
        panic!("the version never flipped");
    };
    let dig = |w: &mut World| {
        // The soil (y 1) in each of the ring's three chunks, open to the sky.
        for x in [12, 13, 28, 29, 40, 41] {
            set(w, x, 1, 9, Material::Air);
        }
    };
    let Some(held) = show(&mut world, &mut sink, &mut side, &dig, true) else { return };
    assert!(held >= 2, "fixture: the version went up in one frame ({held} held)");
    assert!(handover.waiting() && sink.may_adopt(), "the newer packet was lost or still barred");
    let newer = |w: &mut World| {
        set(w, 33, 1, 9, Material::Air);
        set(w, 34, 1, 9, Material::Air);
    };
    show(&mut world, &mut sink, &mut side, &newer, false);
}

/// **RB-UNTANGLE-4 (Astra P2.4): a fresh renderer shows nothing until its volume is whole.**
/// The terrain world staged on a split sink and its slices set to two planes before any frame
/// (the first install, sliced): every free frame is withheld (no frame drawn, no core made)
/// until the volume is complete, then the first frame drawn equals a fresh renderer's. Then a
/// detail zoom with two-plane slices on the new renderer: its frames are withheld likewise
/// until its volume is complete, and the core reads the new renderer's volume. Rejects a
/// frame of a half-uploaded (or empty) volume, on install or after a zoom.
#[test]
fn a_fresh_renderer_shows_nothing_until_its_volume_is_whole() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 16, ..Config::default() };
    let look = CoreLook { primary: cubarium_gpu::wgpu_backend::render_core::MESH_4X, ..look() };
    let view = CoreCamera::perspective([24.0, 4.0, 8.0], 60.0, 35.0, free_cam::FOV_Y_DEG, 30.0).view(SIZE);
    let Some(mut sink) = lit_sink(&c) else { return };
    let world = terrain(&c);
    stage(&mut sink, &world);
    let _side = sink.split_pack_side(1);
    sink.renderer.set_slice_bytes(u64::from(c.width * c.height) * 4 * 2);
    let Some(mut fresh) = lit_sink(&c) else { return };
    stage(&mut fresh, &world);
    let want = fresh.free_frame(&view, look, SIZE, true).unwrap().rgba;
    let mut flight = FreeFlight::<()>::default();
    let mut withheld = 0;
    let first = loop {
        let (sub, out) = free_once(&mut sink, &mut flight, &view, look);
        if !sink.renderer.front_complete() {
            assert!(sub.withheld && !sub.submitted && !sink.core_built(), "a frame of an incomplete volume was drawn");
            withheld += 1;
            assert!(withheld < 40, "the volume never completed");
            continue;
        }
        if let Some(out) = out {
            break out;
        }
    };
    assert!(withheld >= 2, "fixture: the first volume went up in one frame");
    assert_eq!(differing(&first, &want), 0, "the first frame shown is not the whole world");

    let cfg = lit_cfg(&c);
    let proj = Projection::new(cfg.tilt_degrees, 8, cfg.raster_height, &c).unwrap();
    let mut next = sink.projected_renderer(&cfg, proj).expect("a zoomed renderer");
    next.set_slice_bytes(u64::from(c.width * c.height) * 4 * 2);
    sink.replace_renderer(next);
    assert!(!sink.renderer.front_complete());
    assert!(sink.core.as_ref().is_some_and(|(core, _)| core.bound_volume_is(&sink.renderer)), "the core still reads the destroyed renderer's volume");
    let mut withheld = 0;
    loop {
        let (sub, out) = free_once(&mut sink, &mut flight, &view, look);
        if !sink.renderer.front_complete() {
            assert!(sub.withheld && !sub.submitted, "a zoomed frame of an incomplete volume was drawn");
            withheld += 1;
            assert!(withheld < 40, "the zoomed volume never completed");
            continue;
        }
        if out.is_some() {
            break;
        }
    }
    assert!(withheld >= 1, "fixture: the zoomed volume went up in one frame");
}

/// **RB-UNTANGLE-4 (pre-split, Astra): free → zoom → free draws the new renderer's volume.**
/// A split sink draws a free frame (its core built), zooms (a new renderer), and draws free
/// frames again: they equal a sink packing for itself that zoomed the same way first; then a
/// dig is adopted and both draw it alike. Rejects a core whose bricks are built from the
/// destroyed renderer's volume.
#[test]
fn a_zoom_between_free_frames_rebinds_the_core() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 16, ..Config::default() };
    let look = CoreLook { primary: cubarium_gpu::wgpu_backend::render_core::MESH_4X, ..look() };
    let view = CoreCamera::perspective([12.0, 3.0, 8.0], 60.0, 35.0, free_cam::FOV_Y_DEG, 26.0).view(SIZE);
    let Some(mut sink) = lit_sink(&c) else { return };
    let Some(mut main) = lit_sink(&c) else { return };
    let mut world = terrain(&c);
    stage(&mut sink, &world);
    stage(&mut main, &world);
    let mut side = sink.split_pack_side(1);
    let handover = Handover::default();
    handover.reset(1, (c.width, c.height, c.depth));
    let mut flight = FreeFlight::<()>::default();
    assert!(free_once(&mut sink, &mut flight, &view, look).1.is_some());
    assert!(sink.core_built(), "fixture: no core before the zoom");
    let cfg = lit_cfg(&c);
    let proj = Projection::new(cfg.tilt_degrees, 8, cfg.raster_height, &c).unwrap();
    for s in [&mut sink, &mut main] {
        let next = s.projected_renderer(&cfg, proj).expect("a zoomed renderer");
        s.replace_renderer(next);
    }
    let a = loop {
        if let (_, Some(out)) = free_once(&mut sink, &mut flight, &view, look) {
            break out;
        }
    };
    let b = main.free_frame(&view, look, SIZE, true).unwrap().rgba;
    let off = differing(&a, &b);
    assert_eq!(off, 0, "after the zoom the free frames differ in {off} px");
    // RB-UNTANGLE-6: the plateau's top cells at x 6..7 (rock at y 2..=5), a pit this camera
    // looks into. The cells below them are walled in by rock and draw nothing new on any
    // renderer.
    set(&mut world, 6, 5, 9, Material::Air);
    set(&mut world, 7, 5, 9, Material::Air);
    adopt_world(&world, &mut sink, &mut side, &handover);
    stage(&mut main, &world);
    // A fresh renderer of the dug world, zoomed the same way, shows the dig: an a2 equal to
    // a below is a lost edit, never an unseen one.
    let Some(mut fresh) = lit_sink(&c) else { return };
    stage(&mut fresh, &world);
    let next = fresh.projected_renderer(&cfg, proj).expect("a zoomed renderer");
    fresh.replace_renderer(next);
    let want = fresh.free_frame(&view, look, SIZE, true).unwrap().rgba;
    assert!(differing(&a, &want) > 0, "fixture: the dig shows nowhere in a fresh renderer's zoomed frame");
    let a2 = loop {
        if let (_, Some(out)) = free_once(&mut sink, &mut flight, &view, look) {
            break out;
        }
    };
    let b2 = main.free_frame(&view, look, SIZE, true).unwrap().rgba;
    let off = differing(&a2, &b2);
    assert_eq!(off, 0, "after the dig the free frames differ in {off} px");
    assert!(differing(&a, &a2) > 0, "fixture: the dig shows nowhere");
}

/// **RB-UNTANGLE-4 (Astra P1.3): bricks past a quarter wait, never a volume copied here.**
/// The terrain world (24 bricks: a quarter is 6) on a split sink. Water poured in four
/// bricks is adopted and not yet uploaded; a second packet pouring in four other bricks would
/// push what the images lack past a quarter: it is refused (handed back), the waiting pack is
/// untouched. A frame carries the first up; then the second is adopted, as bricks. Rejects
/// an adoption that sends the whole volume out of the presenter's texels.
#[test]
fn dense_bricks_wait_instead_of_a_presenter_volume_copy() {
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
    let mut flight = FreeFlight::<()>::default();
    assert!(free_once(&mut sink, &mut flight, &view, look).1.is_some());
    let pour = |w: &mut World, cols: &[(u32, u32)]| {
        for &(x, z) in cols {
            w.apply(Command::AddWater { x: i64::from(x), y: 6, z, volume_m3: c.voxel_volume() });
        }
    };
    pour(&mut world, &[(2, 2), (12, 2), (26, 2), (34, 2)]);
    adopt_world(&world, &mut sink, &mut side, &handover);
    let first = sink.renderer.waiting_carried().cloned().expect("the first pour waits");
    assert!(!first.full && first.bricks.len() <= 6, "fixture: the first pour is not a few bricks ({:?})", first.bricks.len());
    pour(&mut world, &[(42, 2), (2, 12), (12, 12), (26, 12)]);
    publish_world(&world, &mut side, &handover);
    let adopted = sink.split().unwrap().adopted;
    let p = handover.take(1, adopted).expect("the second pour");
    assert!(!p.carried.full && sink.renderer.bricks_would_go_whole(p.carried.bricks.len()), "fixture: the two pours stay under a quarter");
    match sink.adopt(p) {
        Ok(_) => panic!("bricks past a quarter adopted: the presenter copied the volume"),
        Err(super::super::super::prepared::Refused::NoBuffer(p)) => handover.give_back(p),
        Err(_) => panic!("refused for another reason"),
    }
    assert_eq!(sink.renderer.waiting_carried(), Some(&first), "the refusal touched the waiting pack");
    let (sub, _) = free_once(&mut sink, &mut flight, &view, look);
    assert!(sub.uploaded, "the first pour did not go up");
    let adopted = sink.split().unwrap().adopted;
    let p = handover.take(1, adopted).expect("the second pour, handed back");
    assert!(sink.adopt(p).is_ok(), "the second pour refused with nothing waiting");
    assert!(sink.renderer.waiting_carried().is_some_and(|c| !c.full), "the second pour went whole");
}
