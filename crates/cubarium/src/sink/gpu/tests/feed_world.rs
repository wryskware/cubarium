//! RF-SWITCH checkpoint 2: **the presenter's GPU world** ([`FeedWorld`]) driven by hand on a
//! lit offscreen sink. The lists are RF-ENCODE's own ([`Rig`]: the encoder over a scripted
//! world), the oracle its image ([`FeedImage`]); the volume's oracle is the compose's texel
//! rule (`world_feed/compose.rs`'s header) applied to the image. Frames are the sink's own
//! [`VoxelGpuSink::feed_frame`], `carried` saying whether the frame's upload took the waiting
//! pack (the flip). Read-backs wait on the device; no sleeps.
#![forbid(unsafe_code)]

use super::FeedWorld;
use super::super::encode::FeedImage;
use super::super::encode::tests::{Rig, config, script};
use super::super::*;
use cubarium_gpu::voxel::VoxelTexel;
use cubarium_gpu::wgpu_backend::world_feed::FeedMaterial;
use cubarium_voxel::config::Topology;

/// A lit offscreen sink for the rig's world with a GPU world over it, its whole lists staged
/// and loaded; `None` without a device.
fn loaded(r: &mut Rig) -> Option<VoxelGpuSink<Offscreen>> {
    let mut cfg = r.cfg().clone();
    cfg.px_per_voxel = 4;
    cfg.textures = false;
    cfg.vine_tiles = false;
    cfg.light.volumetric = false;
    let c = cfg.sim.world.clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
    let mut sink = match VoxelGpuSink::offscreen_with(&cfg, proj, None, OffscreenOptions::default()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            return None;
        }
    };
    sink.open_feed(&cfg, &c).expect("the GPU world");
    sink.stage_lists(Box::new(r.whole()));
    assert!(sink.feed_withholds(), "a load withholds frames");
    let mut frames = 0;
    while sink.feed_withholds() {
        sink.feed_frame(false).expect("a load frame");
        frames += 1;
        assert!(frames < 64, "the load does not end");
    }
    Some(sink)
}

fn feed(sink: &VoxelGpuSink<Offscreen>) -> &FeedWorld {
    sink.feed_world.as_ref().expect("a GPU world")
}

/// The image's lanes as the GPU holds them: terrain words and mark words, texture order.
fn lanes_of(image: &FeedImage) -> (Vec<u32>, Vec<u32>) {
    let terrain = (0..image.material.len())
        .map(|i| u32::from(image.material[i]) | u32::from(image.water[i]) << 8 | u32::from(image.pore[i]) << 16)
        .collect();
    let mut marks = vec![0u32; image.material.len()];
    for (&c, &w) in &image.marks {
        marks[c as usize] = w;
    }
    (terrain, marks)
}

pub(in super::super) fn assert_lanes(sink: &VoxelGpuSink<Offscreen>, image: &FeedImage, what: &str) {
    let (terrain, marks) = feed(sink).read_lanes(&sink.gpu).expect("read back");
    let (want_t, want_m) = lanes_of(image);
    let bad = terrain.iter().zip(&want_t).filter(|(a, b)| a != b).count();
    assert_eq!(bad, 0, "{what}: {bad} terrain words differ from the image");
    let bad = marks.iter().zip(&want_m).filter(|(a, b)| a != b).count();
    assert_eq!(bad, 0, "{what}: {bad} mark words differ from the image");
}

/// **Picks name the stand of the slot under them** (RF-SWITCH 3): the GPU world's slot table
/// holds each instance of the image with its stand and nothing for a slot the image does
/// not hold.
fn assert_slots(sink: &VoxelGpuSink<Offscreen>, image: &FeedImage, what: &str) {
    let f = feed(sink);
    for (&slot, r) in &image.instances {
        assert_eq!(f.stand_of_slot(slot), Some(r.stand_id()), "{what}: slot {slot}");
        // The fine pass's way back: a live stand's slot.
        assert_eq!(f.slot_of_stand(r.stand_id()), Some(slot), "{what}: stand {} holds slot {slot}", r.stand_id());
    }
    let top = image.instances.keys().max().map_or(0, |m| m + 64);
    for slot in (0..top).filter(|s| !image.instances.contains_key(s)) {
        assert_eq!(f.stand_of_slot(slot), None, "{what}: slot {slot} holds no stand");
    }
}

/// **The plant role slots carry their roles** (RF-SWITCH 3): what `cordCell` and the mirror
/// read for a plant cell, whose `a` is `PLANT_ROLE_BASE` + its row's texture role.
#[test]
fn the_plant_role_slots_hold_their_roles() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 16, ..config(Topology::Ring) });
    let Some(sink) = loaded(&mut r) else { return };
    let (styles, curves, _) = feed(&sink).mark_styles();
    use cubarium_gpu::wgpu_backend::life_feed::{PLANT_ROLE_BASE, PLANT_ROLES};
    for role in 0..PLANT_ROLES {
        let s = &styles[(PLANT_ROLE_BASE + role) as usize];
        assert_eq!(s.wood[3], role as f32, "role {role}'s slot");
        assert_eq!((s.crown[3], s.heart[3], s.emit), (0.0, 0.0, [0.0; 4]), "role {role}: no face slot, no emission");
        assert_eq!(curves[(PLANT_ROLE_BASE + role) as usize], 0);
    }
    assert_slots(&sink, r.image(), "loaded");
}

/// The hosted texture contains raw terrain, water and mark bytes, even when
/// a living plant wins the same cell or supplies a mark's displayed shade.
pub(in super::super) fn assert_volume(sink: &VoxelGpuSink<Offscreen>, image: &FeedImage, materials: &cubarium_voxel::material::Materials, what: &str) -> usize {
    let mats = super::feed_materials(materials);
    let got = feed(sink).world().read_volume(&sink.gpu, sink.renderer.volume_texture()).expect("read back");
    let air = mats[0];
    let mut marked = 0;
    for (i, t) in got.iter().enumerate() {
        let (code, water, pore) = (image.material[i], image.water[i], image.pore[i]);
        if code != 0 {
            let m: FeedMaterial = mats[code as usize];
            assert_eq!(*t, VoxelTexel([m.r, water, if m.porous { pore } else { 0 }, m.a]), "{what}: solid cell {i}");
            continue;
        }
        let expected = if let Some(&w) = image.marks.get(&(i as u32)) {
            marked += 1;
            VoxelTexel([air.r | ((w & 0x3F) as u8) << 2, water, (w >> 8) as u8, (w >> 16) as u8])
        } else {
            VoxelTexel([air.r, water, 0, air.a])
        };
        assert_eq!(*t, expected, "{what}: raw air cell {i}");
    }
    marked
}

/// **One version a frame, nothing lost while withheld.** A loaded world's lanes and volume are
/// the image's. Then versions are staged as adoption stages them: frames whose upload carried
/// no pack (withheld, or between versions) apply none of them and the lanes keep the version
/// last shown; the frame that carries the pack applies every version staged, in order, and
/// the lanes and the volume are the newest image. Two versions staged before one flip land
/// together, never one without the other. Rejects lists applied at adoption (a frame shows
/// terrain ahead of its meshes), a withheld frame dropping a staged list, and versions
/// applied out of order.
#[test]
fn a_version_reaches_the_gpu_only_in_the_frame_that_carries_it() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 16, ..config(Topology::Ring) });
    let Some(mut sink) = loaded(&mut r) else { return };
    assert_lanes(&sink, r.image(), "loaded");
    assert_volume(&sink, r.image(), &r.world.config().materials, "loaded");
    let mut marked = 0;
    // RF-ENCODE's script step by step (births, a carcass, digs, showers, deaths), one to three
    // versions a flip.
    let mut step = 0;
    for (t, together) in (0..10).zip([1, 1, 2, 1, 3, 1, 1, 2, 1, 1].iter()) {
        let shown = r.image().clone();
        for k in 0..*together {
            script(&mut r, step);
            step += 1;
            sink.stage_lists(Box::new(r.next_checked(&format!("version {t}.{k}"))));
        }
        for f in 0..3 {
            sink.feed_frame(false).expect("a frame");
            assert_lanes(&sink, &shown, &format!("version {t}: withheld frame {f} shows the version before"));
        }
        let before = feed(&sink).applied;
        sink.feed_frame(true).expect("the flip");
        assert_eq!(feed(&sink).applied - before, *together as u64, "version {t}: the flip applies every version it carried");
        assert!(!sink.feed_withholds());
        assert_lanes(&sink, r.image(), &format!("version {t}: flipped"));
        assert_slots(&sink, r.image(), &format!("version {t}: flipped"));
        // The compose works off what the versions dirtied.
        while feed(&sink).owed_compose() {
            sink.feed_frame(false).expect("a frame");
        }
        marked = marked.max(assert_volume(&sink, r.image(), &r.world.config().materials, &format!("version {t}: composed")));
    }
    assert!(marked > 0, "fixture: marks were drawn");
}

/// **A capped list and a whole mark list resync on the GPU.** A version whose material lane
/// comes whole (a list past `LIST_CAP`, sent as the encoder's image) replaces the lane, other
/// lanes kept; a whole mark list clears the marks it does not hold. Then ordinary records
/// after them land on the resynced lanes. Rejects a whole lane applied after the records of a
/// later version, a whole mark list that leaves stale marks, and records lost under a resync.
#[test]
fn a_capped_list_and_a_whole_mark_list_resync() {
    let mut r = Rig::new(&config(Topology::Ring));
    for t in 0..6 {
        script(&mut r, t);
    }
    let Some(mut sink) = loaded(&mut r) else { return };
    let n = r.image().material.len();
    // A version with every lane record a resync would send: the material lane whole with a
    // pit dug, the marks whole with half of them gone, then a pore record after it.
    let mut want = r.image().clone();
    let (w, h, _) = (r.world.config().width, r.world.config().height, r.world.config().depth);
    let mut material = want.material.clone();
    for x in 3..7u32 {
        for y in 1..3u32 {
            material[((h + y) * w + x) as usize] = 0;
        }
    }
    let kept: Vec<(u32, u32)> = {
        let mut m: Vec<(u32, u32)> = want.marks.iter().map(|(&c, &w)| (c, w)).collect();
        m.sort_unstable();
        m.into_iter().step_by(2).collect()
    };
    assert!(!kept.is_empty() && kept.len() < want.marks.len(), "fixture: marks to keep and to drop");
    let mut e = super::super::encode::Encoded { tick: 1, epoch: 0.0, ..Default::default() };
    e.material = super::super::feed::Lane { cells: Vec::new(), vals: material.clone(), whole: true };
    e.marks = super::super::encode::MarkList { cells: kept.iter().map(|k| k.0).collect(), words: kept.iter().map(|k| k.1).collect(), whole: true };
    e.shapes_from = feed(&sink).shapes_held();
    want.material = material;
    want.marks = kept.into_iter().collect();
    let pore_cell = (n / 2) as u32;
    let mut later = super::super::encode::Encoded { tick: 2, shapes_from: e.shapes_from, ..Default::default() };
    later.fields.pore = super::super::feed::Lane { cells: vec![pore_cell], vals: vec![77], whole: false };
    want.pore[pore_cell as usize] = 77;
    sink.stage_lists(Box::new(e));
    sink.stage_lists(Box::new(later));
    sink.feed_frame(true).expect("the flip");
    assert_lanes(&sink, &want, "after the resync and a record after it");
    while feed(&sink).owed_compose() {
        sink.feed_frame(false).expect("a frame");
    }
    assert_volume(&sink, &want, &r.world.config().materials, "after the resync");
}

/// **A withheld frame rebuilds nothing whole.** A version of a few water records is staged and
/// held over withheld frames; the frame that flips it composes only the bricks its records
/// touched (with the life bins unchanged and the scrub finding nothing stale), never the
/// world. Rejects a flip that re-sends or recomposes the world (P-23's whole rebuilds).
#[test]
fn a_withheld_frame_rebuilds_nothing_whole() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 64, depth: 32, ..config(Topology::Ring) });
    let Some(mut sink) = loaded(&mut r) else { return };
    // Settle: the load's compose and the scrub's first laps.
    for _ in 0..64 {
        sink.feed_frame(false).expect("a frame");
    }
    let (w, h, _) = (r.world.config().width, r.world.config().height, r.world.config().depth);
    let cells: Vec<u32> = [(3u32, 9u32, 2u32), (4, 9, 2), (40, 10, 20)].iter().map(|&(x, y, z)| (z * h + y) * w + x).collect();
    let mut e = super::super::encode::Encoded { tick: 1, shapes_from: feed(&sink).shapes_held(), ..Default::default() };
    e.fields.water = super::super::feed::Lane { cells: cells.clone(), vals: vec![200; cells.len()], whole: false };
    let mut want = r.image().clone();
    for &c in &cells {
        want.water[c as usize] = 200;
    }
    sink.stage_lists(Box::new(e));
    for _ in 0..5 {
        sink.feed_frame(false).expect("a withheld frame");
    }
    sink.feed_frame(true).expect("the flip");
    let c = feed(&sink).world().read_counters(&sink.gpu).expect("counters");
    assert_eq!(c.composed, 2, "the flip composes the two bricks its records touched ({c:?})");
    assert_lanes(&sink, &want, "flipped");
}

#[test]
fn a_plant_only_edit_lights_receivers_without_terrain_writes_or_mesh_work() {
    use super::super::encode::{self, Encoded, Instance, ShapeCell, ShapeDef};
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, RenderCore};
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    let Some(mut sink) = loaded(&mut r) else { return };
    let size = (96,80);
    let view = CoreCamera::orthographic([24.,3.,12.],0.,85.,16.).view(size);
    let look = CoreLook { stamped: false, life: false, water: false, ..Default::default() };
    assert!(sink.stage_fed(&r.world.view()));
    sink.free_frame(&view,look,size,true).expect("upload the first world uniforms");
    let bare = sink.render_core(&view,look,size,None).unwrap().0;
    let world = feed(&sink).world();
    let raw = world.read_volume(&sink.gpu,sink.renderer.volume_texture()).unwrap();
    let counts = world.read_counters(&sink.gpu).unwrap();
    let (core,_) = sink.core.as_mut().unwrap();
    core.sync_meshes(&sink.gpu,&sink.renderer,&raw).unwrap();
    let before = sink.renderer.upload_totals();
    let shape = feed(&sink).shapes_held();
    let mut parts = Vec::new();
    for x in 0..3 {
        for y in 0..7 {
            for z in 0..3 { parts.push(ShapeCell { offset: [x,y,z], material: 1, ..Default::default() }); }
        }
    }
    let plant = Instance {
        slot: 7, id: [123,0], shape, prev_shape: shape, anchor: encode::pack_anchor(23,3,11),
        bits: encode::BIT_ALIVE, fill: [encode::FULL;4], prev_fill: [encode::FULL;4], ..Default::default()
    };
    sink.stage_lists(Box::new(Encoded {
        tick: 1, shapes_from: shape, shapes: vec![ShapeDef { cells: parts, top: 7, fruit: None }],
        upserts: vec![plant], slots: vec![(7,123)], ..Default::default()
    }));
    sink.feed_frame(true).unwrap();
    let f = feed(&sink);
    let work = f.world().read_counters(&sink.gpu).unwrap();
    assert_eq!((work.seen,work.composed,work.deferred),(0,0,0));
    assert_eq!(work.scrub_fixed_texels, counts.scrub_fixed_texels);
    assert_eq!(raw,f.world().read_volume(&sink.gpu,sink.renderer.volume_texture()).unwrap());
    let pages = f.life().last_plant_update().dirty_pages.len();
    assert!(pages > 0);
    let (core,_) = sink.core.as_mut().unwrap();
    let edit = RenderCore::sync_meshes(core,&sink.gpu,&sink.renderer,&raw).unwrap().unwrap();
    assert_eq!((edit.chunks,edit.quads),(0,0));
    let shaded = sink.render_core(&view,look,size,None).unwrap().0;
    let changed = bare.chunks_exact(4).zip(shaded.chunks_exact(4)).filter(|(a,b)|
        (0..3).any(|i| a[i].saturating_sub(b[i]) > 2)).count();
    assert!(changed > 0, "a plant whose geometry is disabled must still darken its receivers");
    assert_eq!(before,sink.renderer.upload_totals());
    eprintln!("plant edit: {pages} dirty life pages, {changed} darker receiver pixels, {} dirty terrain bricks, {} composed, {} remeshed chunks, 0 terrain upload bytes",work.seen,work.composed,edit.chunks);
}

/// STEP3-LIGHT-TESTS: **a plant-only move and removal touch no terrain work, and no stale
/// light page survives them** (independent of the insertion test above). A stand darkens
/// its receivers, moves along x (the old receivers lighten, other pixels darken) and is
/// removed (the picture returns to the bare world's, every pixel). Each plant frame
/// composes no terrain brick, leaves the hosted volume byte-identical, remeshes nothing,
/// uploads no terrain bytes and publishes light pages.
#[test]
fn a_plant_move_and_removal_update_light_without_terrain_work_or_stale_pages() {
    use super::super::encode::{self, Encoded, Instance, ShapeCell, ShapeDef};
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, RenderCore};
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    let Some(mut sink) = loaded(&mut r) else { return };
    let size = (96, 80);
    let view = CoreCamera::orthographic([24., 3., 12.], 0., 85., 16.).view(size);
    let look = CoreLook { stamped: false, life: false, water: false, ..Default::default() };
    assert!(sink.stage_fed(&r.world.view()));
    sink.free_frame(&view, look, size, true).expect("upload the first world uniforms");
    let bare = sink.render_core(&view, look, size, None).unwrap().0;
    let raw = feed(&sink).world().read_volume(&sink.gpu, sink.renderer.volume_texture()).unwrap();
    let scrubbed = feed(&sink).world().read_counters(&sink.gpu).unwrap().scrub_fixed_texels;
    let (core, _) = sink.core.as_mut().unwrap();
    core.sync_meshes(&sink.gpu, &sink.renderer, &raw).unwrap();
    let uploads = sink.renderer.upload_totals();
    let shape = feed(&sink).shapes_held();
    let mut parts = Vec::new();
    for x in 0..3 {
        for y in 0..6 {
            for z in 0..3 {
                parts.push(ShapeCell { offset: [x, y, z], material: 1, ..Default::default() });
            }
        }
    }
    let at = |x: u32| Instance {
        slot: 9, id: [321, 0], shape, prev_shape: shape, anchor: encode::pack_anchor(x, 3, 10),
        bits: encode::BIT_ALIVE, fill: [encode::FULL; 4], prev_fill: [encode::FULL; 4], ..Default::default()
    };
    let darker = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4))
        .filter(|(a, b)| (0..3).any(|i| a[i].saturating_sub(b[i]) > 2)).count();
    let plant_frame = |sink: &mut VoxelGpuSink<Offscreen>, e: Encoded, what: &str| -> Vec<u8> {
        eprintln!("plant edit {what}");
        sink.stage_lists(Box::new(e));
        sink.feed_frame(true).unwrap();
        let f = feed(sink);
        let work = f.world().read_counters(&sink.gpu).unwrap();
        assert_eq!((work.seen, work.composed, work.deferred), (0, 0, 0), "{what}: terrain bricks composed");
        assert_eq!(work.scrub_fixed_texels, scrubbed, "{what}: the scrub found plant texels to fix");
        assert!(raw == f.world().read_volume(&sink.gpu, sink.renderer.volume_texture()).unwrap(), "{what}: the hosted volume moved");
        assert!(!f.life().last_plant_update().dirty_pages.is_empty(), "{what}: no light page refreshed");
        let (core, _) = sink.core.as_mut().unwrap();
        let edit = RenderCore::sync_meshes(core, &sink.gpu, &sink.renderer, &raw).unwrap();
        assert!(edit.is_none_or(|e| (e.chunks, e.quads) == (0, 0)), "{what}: terrain remeshed");
        assert_eq!(uploads, sink.renderer.upload_totals(), "{what}: terrain bytes uploaded");
        sink.render_core(&view, look, size, None).unwrap().0
    };
    let first = plant_frame(&mut sink, Encoded {
        tick: 1, shapes_from: shape, shapes: vec![ShapeDef { cells: parts, top: 6, fruit: None }],
        upserts: vec![at(19)], slots: vec![(9, 321)], ..Default::default()
    }, "birth");
    assert!(darker(&bare, &first) > 0, "the stand casts no shade");
    let moved = plant_frame(&mut sink, Encoded { tick: 2, shapes_from: shape + 1, upserts: vec![at(27)], ..Default::default() }, "move");
    assert!(darker(&first, &moved) > 0 && darker(&moved, &first) > 0,
        "a move both lightens the old receivers and darkens new ones: {} and {} pixels",
        darker(&moved, &first), darker(&first, &moved));
    let recoloured = plant_frame(&mut sink, Encoded { tick: 3, shapes_from: shape + 1,
        upserts: vec![Instance { look: 0x0101, ..at(27) }], ..Default::default()
    }, "recolour");
    let update = feed(&sink).life().last_plant_update();
    assert_eq!((update.geometry_slots, update.appearance_slots), (0, 1));
    assert!(darker(&bare, &recoloured) > 0, "the recoloured stand lost its shadow");
    let gone = plant_frame(&mut sink, Encoded { tick: 4, shapes_from: shape + 1, removes: vec![9], ..Default::default() }, "removal");
    let stale = bare.chunks_exact(4).zip(gone.chunks_exact(4))
        .filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 2)).count();
    eprintln!("plant move: {} darker at birth, {} lighter and {} darker after the move, {stale} stale after the removal",
        darker(&bare, &first), darker(&moved, &first), darker(&first, &moved));
    assert_eq!(stale, 0, "after the last stand left, {stale} pixels differ from the bare world");
}

/// STEP3-LIGHT-TESTS-2: one run of the loading case. Two stands are born in one revision;
/// with `in_flight` the life feed publishes it in batches of one stand, so it is still
/// being staged when a whole reload of the same world and the same two stands starts, and
/// it publishes during the load's first frames (lanes going up in small slices). Without
/// `in_flight` it publishes in the flip that carries it, before the reload. Returns the
/// bare picture, the picture once the reload has ended, and the load's frame count.
fn plant_revision_across_a_load(in_flight: bool) -> Option<(Vec<u8>, Vec<u8>, u32)> {
    use super::super::encode::{self, Encoded, Instance, ShapeCell, ShapeDef};
    use super::TEST_LOAD_SLICE;
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook};
    use std::sync::atomic::Ordering;
    TEST_LOAD_SLICE.store(0, Ordering::Relaxed);
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    let mut sink = loaded(&mut r)?;
    let size = (96, 80);
    let view = CoreCamera::orthographic([24., 3., 12.], 0., 85., 16.).view(size);
    let look = CoreLook { stamped: false, life: false, water: false, ..Default::default() };
    assert!(sink.stage_fed(&r.world.view()));
    sink.free_frame(&view, look, size, true).expect("upload the first world uniforms");
    let bare = sink.render_core(&view, look, size, None).unwrap().0;
    let shape = feed(&sink).shapes_held();
    let mut cells = Vec::new();
    for x in 0..3 {
        for y in 0..6 {
            for z in 0..3 {
                cells.push(ShapeCell { offset: [x, y, z], material: 1, ..Default::default() });
            }
        }
    }
    let def = ShapeDef { cells, top: 6, fruit: None };
    let stand = |slot: u32, id: u32, x: u32, shape: u32| Instance {
        slot, id: [id, 0], shape, prev_shape: shape, anchor: encode::pack_anchor(x, 3, 10),
        bits: encode::BIT_ALIVE, fill: [encode::FULL; 4], prev_fill: [encode::FULL; 4], ..Default::default()
    };
    let (sa, sb, sc) = (900, 901, 902);
    // A first stand, published whole as an installation's (a feed with no published stand
    // publishes whatever its size), so the next revision can be dense.
    sink.stage_lists(Box::new(Encoded {
        tick: 1, shapes_from: shape, shapes: vec![def.clone()],
        upserts: vec![stand(sc, 323, 4, shape)], slots: vec![(sc, 323)], ..Default::default()
    }));
    sink.feed_frame(true).unwrap();
    assert!(!feed(&sink).life().staging_revision());
    if in_flight {
        sink.feed_world.as_mut().unwrap().life.set_revision_budget(1);
    }
    sink.stage_lists(Box::new(Encoded {
        tick: 2, shapes_from: shape + 1,
        upserts: vec![stand(sa, 321, 17, shape), stand(sb, 322, 29, shape)], slots: vec![(sa, 321), (sb, 322)],
        ..Default::default()
    }));
    sink.feed_frame(true).unwrap();
    assert_eq!(feed(&sink).life().staging_revision(), in_flight, "fixture: the birth revision is staged only in flight");
    // The reload: the world's whole packet with the same shape and the same two stands.
    let mut w = r.whole();
    assert_eq!(w.shapes.len() as u32, shape, "fixture: the reload gives the stands' shape the same id");
    w.shapes.push(def);
    w.upserts.extend([stand(sa, 321, 17, shape), stand(sb, 322, 29, shape), stand(sc, 323, 4, shape)]);
    w.slots.extend([(sa, 321), (sb, 322), (sc, 323)]);
    TEST_LOAD_SLICE.store(1024, Ordering::Relaxed);
    sink.stage_lists(Box::new(w));
    sink.feed_frame(false).unwrap();
    assert!(sink.feed_withholds(), "fixture: the load is still going after its first frame");
    assert!(!feed(&sink).life().staging_revision(), "fixture: the birth revision published during the load");
    let mut frames = 1;
    while sink.feed_withholds() {
        sink.feed_frame(false).expect("a load frame");
        frames += 1;
        assert!(frames < 512, "the reload does not end");
    }
    TEST_LOAD_SLICE.store(0, Ordering::Relaxed);
    while feed(&sink).owed_compose() {
        sink.feed_frame(false).expect("a compose frame");
    }
    assert!(sink.stage_fed(&r.world.view()));
    sink.free_frame(&view, look, size, true).expect("upload the reloaded world uniforms");
    let after = sink.render_core(&view, look, size, None).unwrap().0;
    Some((bare, after, frames))
}

/// STEP3-LIGHT-TESTS-2: **a plant revision published while the world is still loading
/// still reaches its light pages.** While a load's lanes go up the frame publishes the
/// life feed's revision but not its light pages (feed_world.rs, `lanes_up`). A revision in
/// flight when the load started must still shade its receivers once the load ends: the
/// picture is the one reached when the same revision published before the load, every
/// pixel within a small tolerance, and the stands visibly darken the bare world. Rejects
/// light pages refreshed from the newest frame's dirty list alone, which loses a revision
/// published on a frame that records no pages.
#[test]
fn a_plant_revision_published_during_a_load_still_shades_once_it_ends() {
    let Some((bare, want, _)) = plant_revision_across_a_load(false) else { return };
    let Some((_, got, frames)) = plant_revision_across_a_load(true) else { return };
    let darker = |a: &[u8], b: &[u8]| a.chunks_exact(4).zip(b.chunks_exact(4))
        .filter(|(a, b)| (0..3).any(|i| a[i].saturating_sub(b[i]) > 2)).count();
    let shaded = darker(&bare, &want);
    assert!(shaded > 0, "fixture: the two stands shade nothing when published before the load");
    let differ = want.chunks_exact(4).zip(got.chunks_exact(4))
        .filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > 2)).count();
    eprintln!("load of {frames} frames: {shaded} pixels shaded by the stands published before it, {} by the stands published during it, {differ} pixels differ",
        darker(&bare, &got));
    assert_eq!(differ, 0, "a revision published during the load: {differ} pixels differ from the same revision published before it");
}
