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

/// FEED-PACE: **an unchanged world runs no stage of the GPU world, and a change runs what it
/// reaches.** Once the load, its sky bake and the scrub's lap are done, frames over an
/// unchanged world with the clock standing record no work in any stage (`FeedWorld::last`,
/// `stage_runs`). A water record's version then scatters, composes and resolves its bricks
/// (the volume is the image's), scrubs one lap and stops, and never runs the roof; a
/// material record's version runs the roof too, and its volume is the image's.
#[test]
fn an_unchanged_world_runs_no_stage_and_a_change_runs_what_it_reaches() {
    let mut r = Rig::new(&cubarium_voxel::Config { width: 64, depth: 32, ..config(Topology::Ring) });
    let Some(mut sink) = loaded(&mut r) else { return };
    let quiet = |sink: &VoxelGpuSink<Offscreen>| feed(sink).last.ran == [false; super::FEED_PASS_NAMES.len()];
    // Settle: the load's compose, the sky's whole bake and the scrub's lap after the load.
    let mut frames = 0;
    loop {
        sink.feed_frame(false).expect("a frame");
        if quiet(&sink) {
            break;
        }
        frames += 1;
        assert!(frames < 256, "the GPU world never settles: {:?}", feed(&sink).last);
    }
    let settled = feed(&sink).stage_runs;
    for _ in 0..8 {
        sink.feed_frame(false).expect("an unchanged frame");
    }
    assert_eq!(feed(&sink).stage_runs, settled, "a stage ran over an unchanged world");

    let (w, h) = (r.world.config().width, r.world.config().height);
    let cell = |x: u32, y: u32, z: u32| (z * h + y) * w + x;

    // A water record: no material moved, so no roof.
    let wet = [cell(3, 9, 2), cell(4, 9, 2), cell(40, 10, 20)];
    let mut e = super::super::encode::Encoded { tick: 1, shapes_from: feed(&sink).shapes_held(), ..Default::default() };
    e.fields.water = super::super::feed::Lane { cells: wet.to_vec(), vals: vec![200; wet.len()], whole: false };
    let mut want = r.image().clone();
    for &c in &wet {
        want.water[c as usize] = 200;
    }
    sink.stage_lists(Box::new(e));
    let roof = flip_and_settle(&mut sink, &want, &r.world.config().materials, "water");
    assert!(!roof, "a water record ran the roof");

    // A material record: the roof follows it.
    let solid = want.material.iter().copied().find(|&m| m != 0).expect("some ground");
    let built = cell(10, h - 2, 5);
    assert_eq!(want.material[built as usize], 0, "the built cell is air");
    let mut e = super::super::encode::Encoded { tick: 2, shapes_from: feed(&sink).shapes_held(), ..Default::default() };
    e.material = super::super::feed::Lane { cells: vec![built], vals: vec![solid], whole: false };
    want.material[built as usize] = solid;
    sink.stage_lists(Box::new(e));
    let roof = flip_and_settle(&mut sink, &want, &r.world.config().materials, "material");
    assert!(roof, "a material record did not run the roof");
}

/// FEED-PACE: the flip of a staged version: it scatters, composes and resolves, the lanes and
/// the volume are `want`'s, and frames after it settle within a scrub lap. Whether the flip
/// ran the roof.
fn flip_and_settle(sink: &mut VoxelGpuSink<Offscreen>, want: &FeedImage, materials: &cubarium_voxel::material::Materials, what: &str) -> bool {
    sink.feed_frame(true).expect("the flip");
    let flip = feed(sink).last;
    assert!(flip.ran[0] && flip.compose && flip.resolve, "{what}: the flip did not scatter, compose and resolve: {flip:?}");
    assert_lanes(sink, want, what);
    assert_volume(sink, want, materials, what);
    let mut tail = 0;
    while feed(sink).last.ran != [false; super::FEED_PASS_NAMES.len()] {
        sink.feed_frame(false).expect("a frame after the flip");
        assert!(!feed(sink).last.roof, "{what}: the roof ran again after the flip");
        tail += 1;
        assert!(tail <= 8, "{what}: frames after the flip still run stages: {:?}", feed(sink).last);
    }
    flip.roof
}

/// The presenter can move a luminous animal and zoom without a new world packet or
/// a clock step. Read the actual renderer texture, since the feed's own buffer survives a zoom.
#[test]
fn paused_glow_follows_animal_edits_and_a_new_renderer() {
    use cubarium_gpu::voxel::GLOW_CELL;
    use cubarium_gpu::wgpu_backend::headless::read_texture;

    let mut r = Rig::new(&config(Topology::Ring));
    let Some(mut sink) = loaded(&mut r) else { return };
    sink.feed_world.as_mut().unwrap().life.set_glow(super::GlowParams { gain: 1.0, reach: 0 });

    // Only the source cell gets light. Both sites are in the first z slice.
    let sites = [[8_u32, 4, 1], [24, 4, 1]];
    let reds = |sink: &VoxelGpuSink<Offscreen>| {
        let texture = sink.renderer.glow_texture();
        let slice = read_texture(&sink.gpu, texture).unwrap();
        sites.map(|[x, y, _]| slice[(4 * (y / GLOW_CELL * texture.width() + x / GLOW_CELL)) as usize])
    };
    for (site, expected) in sites.into_iter().zip([[255_u8, 0], [0, 255]]) {
        sink.feed_world.as_mut().unwrap().animal_emitters = std::sync::Arc::from([(site, [1.0, 0.0, 0.0])]);
        sink.feed_frame(false).unwrap();
        assert_eq!(reds(&sink), expected, "paused animal at {site:?}");
    }

    let mut cfg = r.cfg().clone();
    cfg.px_per_voxel = 8;
    cfg.textures = false;
    cfg.vine_tiles = false;
    cfg.light.volumetric = false;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world).unwrap();
    let next = sink.projected_renderer(&cfg, proj).unwrap();
    sink.replace_renderer(next);
    for _ in 0..64 {
        if !sink.feed_withholds() { break; }
        sink.feed_frame(false).unwrap();
    }
    assert!(!sink.feed_withholds(), "the zoom never finished");
    assert_eq!(reds(&sink), [0, 255], "the first picture after zoom lost the animal's glow");

    sink.feed_world.as_mut().unwrap().animal_emitters = Default::default();
    sink.feed_frame(false).unwrap();
    assert_eq!(reds(&sink), [0, 0], "the removed animal still lights the garden");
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

/// STEP3-LIGHT-TESTS-3: **the resolved light texture against an independent stamp**, every
/// cell. The oracle is a separate GPU world given the feed's lanes as read back, composed
/// with the published life bins and the renderer's canopy plane (the stamped volume the
/// light readers read before plants left the compose). Call it once the compose owes
/// nothing. Returns the cells unlike the stamp (with the first), and the stamped plant cells
/// per box of `boxes` (`[x0, x1) x [y0, y1) x [z0, z1)`).
fn resolved_against_stamp(sink: &VoxelGpuSink<Offscreen>, materials: &cubarium_voxel::material::Materials,
    boxes: &[[u32; 6]]) -> (usize, Option<String>, Vec<usize>) {
    use cubarium_gpu::wgpu_backend::life_feed::PLANT_ROLE_BASE;
    use cubarium_gpu::wgpu_backend::upload::UploadRing;
    use cubarium_gpu::wgpu_backend::world_feed::{LifeBins, VOLUME_USAGE, WholeSlice, WorldFeed};
    use std::time::Duration;
    let gpu = &sink.gpu;
    let f = feed(sink);
    let dims = f.world().dims();
    let (w, h, d) = dims;
    let n = (w * h * d) as usize;
    let p = sink.renderer.params();
    let (terrain, marks) = f.read_lanes(gpu).expect("read back the lanes");
    let mut oracle = WorldFeed::new(gpu, dims, p.wrap_z, &super::feed_materials(materials)).expect("the oracle world");
    let stamp_vol = gpu.texture("stamped light oracle",
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d }, wgpu::TextureDimension::D3,
        wgpu::TextureFormat::Rgba8Uint, VOLUME_USAGE | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST);
    let mut ring = UploadRing::new(gpu, 8 << 20, 1);
    let mut run = |f: &mut dyn FnMut(&mut wgpu::CommandEncoder, &mut cubarium_gpu::wgpu_backend::upload::Upload<'_>)| {
        let mut e = gpu.encoder("stamped light oracle");
        let mut up = ring.begin(gpu, 0).expect("an upload slot");
        f(&mut e, &mut up);
        up.finish(&mut e);
        let s = gpu.queue.submit([e.finish()]);
        gpu.wait(Some(s), Duration::from_secs(20)).expect("the oracle frame finished");
        ring.reclaim_completed();
    };
    run(&mut |e, up| {
        oracle.upload_whole(gpu, e, up, &[WholeSlice::Terrain { first: 0, words: &terrain }, WholeSlice::Marks { first: 0, words: &marks }]).unwrap();
    });
    let out = f.life().out();
    let bins = LifeBins { offsets: out.bins.offsets.clone(), cells: out.bins.cells.clone(), bricks: out.bins.bricks };
    let canopy = p.lit.then(|| sink.renderer.canopy_texture());
    run(&mut |e, up| {
        oracle.dirty_all(e, up).unwrap();
        let all = oracle.bricks();
        oracle.record_compose(gpu, e, up, &stamp_vol, &bins, canopy, all).unwrap();
    });
    let stamp = oracle.read_volume(gpu, &stamp_vol).expect("read back the stamp");
    // The resolved texture has no copy usage: a probe loads every texel.
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("resolved light probe"),
        source: wgpu::ShaderSource::Wgsl(r#"
@group(0) @binding(0) var t: texture_3d<u32>;
@group(0) @binding(1) var<storage, read_write> o: array<vec4<u32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) g: vec3<u32>) {
    let s = textureDimensions(t);
    if (g.x >= s.x * s.y * s.z) { return; }
    o[g.x] = textureLoad(t, vec3(g.x % s.x, (g.x / s.x) % s.y, g.x / (s.x * s.y)), 0);
}
"#.into()),
    });
    let pipe = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("resolved light probe"), layout: None, module: &module, entry_point: Some("main"),
        compilation_options: Default::default(), cache: None,
    });
    let bytes = (n * 16) as u64;
    let buf = |usage| gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("resolved light probe"), size: bytes, usage, mapped_at_creation: false });
    let probed = buf(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = buf(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("resolved light probe"), layout: &pipe.get_bind_group_layout(0), entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(f.occupancy.resolved()) },
            wgpu::BindGroupEntry { binding: 1, resource: probed.as_entire_binding() },
        ],
    });
    let mut e = gpu.encoder("resolved light probe");
    {
        let mut pass = e.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((n as u32).div_ceil(64), 1, 1);
    }
    e.copy_buffer_to_buffer(&probed, 0, &read, 0, bytes);
    let s = gpu.queue.submit([e.finish()]);
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device.poll(wgpu::PollType::Wait { submission_index: Some(s), timeout: Some(Duration::from_secs(20)) }).expect("the probe finished");
    let got: Vec<u32> = bytemuck::cast_slice(&slice.get_mapped_range().expect("mapped")).to_vec();
    read.unmap();
    let at = |i: usize| (i as u32 % w, i as u32 / w % h, i as u32 / (w * h));
    let bad: Vec<usize> = (0..n).filter(|&i| got[4 * i..4 * i + 4] != stamp[i].0.map(u32::from)[..]).collect();
    let first = bad.first().map(|&i| format!("cell {:?}: resolved {:?}, stamped {:?}", at(i), &got[4 * i..4 * i + 4], stamp[i]));
    let plants = boxes.iter().map(|b| (0..n).filter(|&i| {
        let (x, y, z) = at(i);
        (b[0]..b[1]).contains(&x) && (b[2]..b[3]).contains(&y) && (b[4]..b[5]).contains(&z)
            && stamp[i].0[0] & 3 == 0 && u32::from(stamp[i].0[3]) >= PLANT_ROLE_BASE
    }).count()).collect();
    let errors = gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
    (bad.len(), first, plants)
}

/// STEP3-LIGHT-TESTS-3: **the resolved light texture is whole after a fade's end, a rebind
/// and a reload of another world**, every cell against the independent stamp
/// ([`resolved_against_stamp`]). Two stands are born; one leaves and its fade ends on a
/// later frame with no list staged: that frame and the fade's first do no terrain work
/// (no brick dirtied or composed, the hosted volume byte-identical, no mesh edit, no upload
/// bytes) and the stand's cells leave the texture. A new renderer takes the world (a zoom)
/// while a plant revision (a birth and the other stand's removal) is published during its
/// load. Then a whole reload of the scripted world after some digs, holding two of the
/// hand-made stands (also born in a revision in flight as it starts) but not the third: the
/// third leaves, the two stay. Rejects a fade's end that waits for a terrain edit, a
/// resolve that loses a revision published during a rebind's load, and a reload that keeps
/// the plants of the world before or misses its own.
#[test]
fn the_resolved_light_texture_is_whole_after_a_fade_a_rebind_and_a_reload() {
    use super::super::encode::{self, Encoded, Instance, ShapeDef};
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, RenderCore};
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(Topology::Ring) });
    let Some(mut sink) = loaded(&mut r) else { return };
    let materials = r.world.config().materials.clone();
    let settle = |sink: &mut VoxelGpuSink<Offscreen>, what: &str| {
        let mut frames = 0;
        while sink.feed_withholds() || feed(sink).owed_compose() {
            sink.feed_frame(false).expect("a frame");
            frames += 1;
            assert!(frames < 256, "{what}: the feed never settled");
        }
    };
    settle(&mut sink, "loaded");
    let (bad, first, _) = resolved_against_stamp(&sink, &materials, &[]);
    assert_eq!(bad, 0, "loaded: {bad} resolved cells unlike the stamp; {first:?}");
    let size = (96, 80);
    let view = CoreCamera::orthographic([24., 3., 12.], 0., 85., 16.).view(size);
    let look = CoreLook { stamped: false, life: false, water: false, ..Default::default() };
    assert!(sink.stage_fed(&r.world.view()));
    sink.free_frame(&view, look, size, true).expect("upload the first world uniforms");
    // The hand-made stands draw a shape the rig's own encoder already sent (the app's one
    // encoder owns the library, so a later whole packet's library grows from the feed's):
    // the smallest with enough cells whose box stays inside its 12-cell x lane and at
    // z in [8, 20), clear of the script's digs, water and seeds (z <= 7 or z = 23).
    let held = feed(&sink).shapes_held();
    assert_eq!(r.image().shapes.len() as u32, held, "fixture: the feed holds the rig's library");
    let bounds = |s: &ShapeDef| {
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for c in &s.cells {
            for k in 0..3 {
                lo[k] = lo[k].min(c.offset[k]);
                hi[k] = hi[k].max(c.offset[k]);
            }
        }
        (lo, hi)
    };
    let (shape, (lo, hi)) = r.image().shapes.iter().enumerate()
        .filter(|(_, s)| s.cells.len() >= 8)
        .map(|(i, s)| (i as u32, bounds(s)))
        .filter(|(_, (lo, hi))| lo[0] >= -5 && hi[0] <= 5 && lo[1] >= 0 && hi[1] <= 20 && lo[2] >= -2 && hi[2] <= 9)
        .min_by_key(|(_, (lo, hi))| (0..3).map(|k| hi[k] - lo[k]).max())
        .expect("fixture: a shape of the rig's library fits a stand's lane");
    let stand = |slot: u32, id: u32, x: u32| Instance {
        slot, id: [id, 0], shape, prev_shape: shape, anchor: encode::pack_anchor(x, 3, 10),
        bits: encode::BIT_ALIVE, fill: [encode::FULL; 4], prev_fill: [encode::FULL; 4], ..Default::default()
    };
    // Each hand-made stand's box: its shape's cells from its anchor.
    let footprint = |x: u32| {
        let at = |base: u32, o: i32| (base as i32 + o) as u32;
        [at(x, lo[0]), at(x, hi[0] + 1), at(3, lo[1]), at(3, hi[1] + 1), at(10, lo[2]), at(10, hi[2] + 1)]
    };
    let (a, b, c) = ((910u32, 411u32, 17u32), (911u32, 412u32, 29u32), (912u32, 413u32, 5u32));
    let boxes = [footprint(a.2), footprint(b.2), footprint(c.2)];
    sink.stage_lists(Box::new(Encoded {
        tick: 1, shapes_from: held,
        upserts: vec![stand(a.0, a.1, a.2), stand(b.0, b.1, b.2)], slots: vec![(a.0, a.1.into()), (b.0, b.1.into())], ..Default::default()
    }));
    sink.feed_frame(true).unwrap();
    settle(&mut sink, "births");
    let (bad, first, plants) = resolved_against_stamp(&sink, &materials, &boxes);
    assert_eq!(bad, 0, "births: {bad} resolved cells unlike the stamp; {first:?}");
    assert!(plants[0] > 0 && plants[1] > 0 && plants[2] == 0, "fixture: stamped stand cells {plants:?}");

    // A's fade: begun by a list, ended by the clock alone. No terrain work on any of it.
    let raw = feed(&sink).world().read_volume(&sink.gpu, sink.renderer.volume_texture()).unwrap();
    let scrubbed = feed(&sink).world().read_counters(&sink.gpu).unwrap().scrub_fixed_texels;
    let (core, _) = sink.core.as_mut().unwrap();
    core.sync_meshes(&sink.gpu, &sink.renderer, &raw).unwrap();
    let uploads = sink.renderer.upload_totals();
    let no_terrain_work = |sink: &mut VoxelGpuSink<Offscreen>, what: &str| {
        let f = feed(sink);
        let work = f.world().read_counters(&sink.gpu).unwrap();
        assert_eq!((work.seen, work.composed, work.deferred), (0, 0, 0), "{what}: terrain bricks dirtied or composed");
        assert_eq!(work.scrub_fixed_texels, scrubbed, "{what}: the scrub found texels to fix");
        assert!(raw == f.world().read_volume(&sink.gpu, sink.renderer.volume_texture()).unwrap(), "{what}: the hosted volume moved");
        let (core, _) = sink.core.as_mut().unwrap();
        let edit = RenderCore::sync_meshes(core, &sink.gpu, &sink.renderer, &raw).unwrap();
        assert!(edit.is_none_or(|e| (e.chunks, e.quads) == (0, 0)), "{what}: terrain remeshed");
        assert_eq!(uploads, sink.renderer.upload_totals(), "{what}: terrain bytes uploaded");
    };
    let fade_s = r.cfg().foliage_fade_s;
    assert!(fade_s > 0.0, "fixture: the config fades foliage over {fade_s} s");
    sink.stage_lists(Box::new(Encoded {
        tick: 2, shapes_from: held,
        upserts: vec![Instance { bits: encode::BIT_ALIVE | encode::BIT_LEAVING, ..stand(a.0, a.1, a.2) }],
        ..Default::default()
    }));
    sink.feed_frame(true).unwrap();
    no_terrain_work(&mut sink, "the fade's first frame");
    let hz = f64::from(cubarium_voxel::TICK_HZ);
    sink.set_clock(((fade_s + 30.0) * hz) as u64, 0.0);
    let mut frames = 0;
    loop {
        sink.feed_frame(false).unwrap();
        no_terrain_work(&mut sink, &format!("fade frame {frames} past its end"));
        frames += 1;
        let (bad, first, plants) = resolved_against_stamp(&sink, &materials, &boxes);
        assert_eq!(bad, 0, "fade frame {frames}: {bad} resolved cells unlike the stamp; {first:?}");
        if plants[0] == 0 {
            assert!(plants[1] > 0, "the fade's end took the other stand too: {plants:?}");
            break;
        }
        assert!(frames < 8, "the faded stand's cells outlived its fade by {frames} frames: {plants:?}");
    }

    // A zoom: a new renderer takes the world; a birth and a removal publish during its load.
    let mut cfg = r.cfg().clone();
    cfg.px_per_voxel = 8;
    cfg.textures = false;
    cfg.vine_tiles = false;
    cfg.light.volumetric = false;
    let world = cfg.sim.world.clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &world).unwrap();
    let next = sink.projected_renderer(&cfg, proj).expect("a zoomed renderer");
    sink.replace_renderer(next);
    sink.stage_lists(Box::new(Encoded {
        tick: 3, shapes_from: held, upserts: vec![stand(c.0, c.1, c.2)], slots: vec![(c.0, c.1.into())],
        removes: vec![b.0], ..Default::default()
    }));
    sink.feed_frame(true).unwrap();
    settle(&mut sink, "the zoom");
    let (bad, first, plants) = resolved_against_stamp(&sink, &materials, &boxes);
    assert_eq!(bad, 0, "after the zoom: {bad} resolved cells unlike the stamp; {first:?}");
    assert!(plants[0] == 0 && plants[1] == 0 && plants[2] > 0, "after the zoom, stamped stand cells {plants:?}");

    // A whole reload of the scripted world after some births, water and digs (all at z <= 7
    // or z = 23, clear of the hand-made stands' boxes). STEP3-LIGHT-TESTS-4: A and B are
    // born again in a revision still in flight (a one-slot revision budget) when the reload
    // starts, and the reload's own lists hold them too; its lanes go up in small slices, so
    // the revision publishes on frames that record no light pages. C, the world before's,
    // is not in the reload. Rejects a reload that keeps C or misses its own A and B. (The
    // reload's own instances dirty A's and B's pages again once its lanes are up, so a lost
    // carry of the mid-load pages is caught by
    // `a_plant_revision_published_during_a_load_still_shades_once_it_ends`, not here; a
    // zoom sends no lanes, so its load never defers pages.)
    use super::TEST_LOAD_SLICE;
    use std::sync::atomic::Ordering;
    for step in 0..8 {
        script(&mut r, step);
    }
    sink.feed_world.as_mut().unwrap().life.set_revision_budget(1);
    sink.stage_lists(Box::new(Encoded {
        tick: 4, shapes_from: held,
        upserts: vec![stand(a.0, a.1, a.2), stand(b.0, b.1, b.2)], slots: vec![(a.0, a.1.into()), (b.0, b.1.into())], ..Default::default()
    }));
    sink.feed_frame(true).unwrap();
    assert!(feed(&sink).life().staging_revision(), "fixture: the rebirth revision is in flight");
    let mut w = r.whole();
    assert!(shape < w.shapes.len() as u32, "fixture: the reload's library holds the stands' shape");
    w.upserts.extend([stand(a.0, a.1, a.2), stand(b.0, b.1, b.2)]);
    w.upserts.sort_by_key(|u| u.slot);
    w.slots.extend([(a.0, a.1.into()), (b.0, b.1.into())]);
    TEST_LOAD_SLICE.store(1024, Ordering::Relaxed);
    sink.stage_lists(Box::new(w));
    sink.feed_frame(false).unwrap();
    assert!(sink.feed_withholds(), "fixture: the reload is still going after its first frame");
    assert!(!feed(&sink).life().staging_revision(), "fixture: the rebirth revision published during the reload");
    sink.feed_world.as_mut().unwrap().life.set_revision_budget(2048);
    let mut frames = 0;
    while sink.feed_withholds() {
        sink.feed_frame(false).unwrap();
        frames += 1;
        assert!(frames < 512, "the reload does not end");
    }
    TEST_LOAD_SLICE.store(0, Ordering::Relaxed);
    settle(&mut sink, "the reload");
    let (bad, first, plants) = resolved_against_stamp(&sink, &materials, &boxes);
    assert_eq!(bad, 0, "after the reload: {bad} resolved cells unlike the stamp; {first:?}");
    assert!(plants[0] > 0 && plants[1] > 0 && plants[2] == 0, "after the reload, stamped stand cells {plants:?} (A, B its own; C the world before's)");
    assert_lanes(&sink, r.image(), "after the reload");
}

#[path = "feed_world_frame_tails.rs"]
mod frame_tails;

/// FEED-STEP: `[light] life_step = "tick"` beside `"picture"` (`feed_step.rs`).
#[path = "feed_step.rs"]
mod feed_step;

/// FEED-STEP-TESTS: the independent pass over `[light] life_step` (`feed_step_indep_tests.rs`).
#[path = "feed_step_indep_tests.rs"]
mod feed_step_indep;

/// FEED-PACE-TESTS: the independent pass over the paced GPU world (`feed_pace_indep.rs`).
#[path = "feed_pace_indep.rs"]
mod pace_indep;

#[path = "presenter_cpu_independent.rs"]
mod presenter_cpu;

/// FINISH-ASIDE: the GPU world's frame with its finishes on helpers.
#[path = "finish_aside_feed.rs"]
mod finish_aside_feed;

#[path = "present_plant_independent.rs"]
pub(in crate::sink::gpu::voxel) mod present_plant_independent;

/// COVER-WIRE-TESTS: the independent pass over the ground-cover feed (`cover_wire_indep.rs`).
#[path = "cover_wire_indep.rs"]
mod cover_wire_indep;
