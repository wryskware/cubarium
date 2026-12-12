//! RF-LIFE checkpoint 4: the render core's plant pass under `FEED_LIFE` draws the GPU
//! expansion ([`crate::wgpu_backend::life_feed::LifeDraw`]): its cells where the instances
//! stand, in their colour-table rows, and a plant pixel's surface output names the instance
//! slot it shows (picks, plan §2.4).
#![forbid(unsafe_code)]

use super::*;
use crate::plants::PlantMotion;
use crate::wgpu_backend::life_feed::{
    BIT_ALIVE, FULL, GpuInstance, KeyLayout, LifeFeed, LifeTiming, LifeWind, ShapeCell, ShapeLib, pack_anchor,
    pack_look, plant_pick_slot, split_id,
};

/// A trunk `h` tall, then a 3 × 3 crown layer over it.
fn shape(h: i32) -> Vec<ShapeCell> {
    let mut v: Vec<ShapeCell> = (0..h).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: 0 }).collect();
    for dx in -1..=1 {
        for dz in -1..=1 {
            v.push(ShapeCell { offset: [dx, h, dz], tag: 0x10, material: 2, rank: 0 });
        }
    }
    v
}

pub(super) fn instance(slot: u32, shape: u32, at: (u32, u32, u32)) -> GpuInstance {
    let look = pack_look(0, 0, false, false);
    GpuInstance {
        slot,
        id: split_id(0xABC0 + u64::from(slot)),
        anchor: pack_anchor(at.0, at.1, at.2),
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | 1 << crate::wgpu_backend::life_feed::SPECIES_SHIFT,
        look: look | look << 8,
        fill: [FULL; 4],
        prev_fill: [FULL; 4],
        ..GpuInstance::default()
    }
}

/// A local edit and a cold installation must agree on coverage, timing, colours and
/// every brick's claims, including the losing stand's restored motion.
#[test]
fn sparse_stand_update_matches_a_fresh_install() {
    let Some(rig) = rig() else { return };
    let gpu = &rig.gpu;
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let short = lib.push(&shape(2), 2, None).unwrap();
    let tall = lib.push(&shape(4), 4, None).unwrap();
    let mut extra = shape(4);
    extra.push(ShapeCell { offset: [2, 4, 0], tag: 0x10, material: 2, rank: 0 });
    let one_more = lib.push(&extra, 4, None).unwrap();
    let stem_cells = [ShapeCell { offset: [0, 0, 0], tag: 0, material: 1, rank: 0 }];
    let stem = lib.push(&stem_cells, 1, None).unwrap();
    let sprouted = lib.push(&[stem_cells[0], ShapeCell { offset: [1, 0, 0], ..stem_cells[0] }], 1, None).unwrap();
    let make = || LifeFeed::new(gpu,(64,32,64),true,&lib).unwrap();
    let record_into = |feed: &mut LifeFeed, dirty: Option<&wgpu::Buffer>| {
        let mut e = gpu.encoder("local plant edit");
        feed.record_expand(gpu,&mut e,dirty).unwrap();
        feed.record_plant_bytes(gpu,&mut e).unwrap();
        gpu.queue.submit([e.finish()]);
    };
    let record = |feed: &mut LifeFeed| record_into(feed, None);
    let mut a = instance(3,short,(0,0,0));
    let mut b = instance(4,tall,(0,0,0));
    b.site = 1;
    let far = instance(8,tall,(32,0,32));
    let mut f = make();
    f.upsert(&[a,b,far]);
    record(&mut f);
    let compare = |f: &LifeFeed, records: &[GpuInstance]| {
        let mut fresh = make();
        fresh.upsert(records);
        record(&mut fresh);
        let normal = |mut r: crate::wgpu_backend::life_feed::LifeRead| {
            // An incremental directory retains empty trailing slots after a removal.
            r.offsets.resize(f.out().slots as usize + 1, r.cells.len() as u32);
            for w in r.bin_offsets.windows(2) {
                r.bin_cells[w[0] as usize..w[1] as usize].sort_unstable();
            }
            r
        };
        assert_eq!(normal(f.read(gpu).unwrap()), normal(fresh.read(gpu).unwrap()));
    };
    a.shape = tall;
    a.prev_shape = tall;
    f.upsert(&[a]);
    record(&mut f);
    assert_eq!(f.last_plant_update().geometry_slots,1);
    assert_eq!(f.last_plant_update().claim_pages, [0, 7, 224, 231]);
    compare(&f,&[a,b,far]);
    let count = f.read(gpu).unwrap().cells.len();
    a.shape = one_more;
    a.prev_shape = one_more;
    f.upsert(&[a]);
    record(&mut f);
    assert_eq!(f.read(gpu).unwrap().cells.len(), count + 1);
    assert_eq!(f.last_plant_update().geometry_slots, 1);
    assert_eq!(f.last_plant_update().claim_pages, [0, 7, 224, 231]);
    compare(&f, &[a, b, far]);
    a.look = 0x0101;
    f.upsert(&[a]);
    record(&mut f);
    assert_eq!(f.last_plant_update().geometry_slots,0);
    assert_eq!(f.last_plant_update().appearance_slots,1);
    compare(&f,&[a,b,far]);
    let picking = f.out().picks;
    f.remove(&[4]);
    record(&mut f);
    compare(&f,&[a,far]);
    a.shape = short;
    a.prev_shape = short;
    f.upsert(&[a]);
    record(&mut f);
    compare(&f,&[a,far]);
    record(&mut f);
    assert_eq!(f.last_plant_update().geometry_slots,0);
    assert!(f.last_plant_update().claim_pages.is_empty());
    let replacement = GpuInstance { id: split_id(17), ..b };
    f.upsert(&[replacement]);
    record(&mut f);
    assert_eq!(picking.stand(4),Some(b.stand_id()));
    assert_eq!(f.out().picks.stand(4),Some(17));
    // Freeze three changed slots, then enqueue a fourth edit between submissions.
    // The first two draws still see the old data and slot identities.
    let published = f.out().revision;
    let before = f.read(gpu).unwrap();
    let mut moved = far;
    moved.anchor = pack_anchor(10, 0, 18);
    let mut coloured = replacement;
    coloured.look = 0x0202;
    a.shape = tall;
    a.prev_shape = tall;
    let dirty = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("published plant pages"), size: 32, mapped_at_creation: false,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
    });
    f.set_revision_budget(1);
    f.upsert(&[a, coloured, moved]);
    record_into(&mut f, Some(&dirty));
    assert_eq!(f.out().revision, published);
    assert_eq!(f.read(gpu).unwrap(), before);
    f.remove(&[8]); // belongs to the revision after the frozen one
    record_into(&mut f, Some(&dirty));
    assert_eq!(f.out().revision, published);
    assert_eq!(f.read(gpu).unwrap(), before);
    // FRAME-TAILS: the third batch plans the last slot; the publish is the next frame's
    // first step (and its only one), so the front holds through the last batch too.
    record_into(&mut f, Some(&dirty));
    assert_eq!(f.out().revision, published);
    assert_eq!(f.read(gpu).unwrap(), before);
    record_into(&mut f, Some(&dirty));
    assert!(crate::wgpu_backend::life_feed::read_words(gpu, &dirty, 32).unwrap().iter().any(|&w| w != 0));
    assert_eq!(f.out().revision, published + 1);
    assert_eq!(f.last_plant_update().geometry_slots, 2);
    assert_eq!(f.last_plant_update().appearance_slots, 1);
    compare(&f, &[a, coloured, moved]);
    record(&mut f);
    compare(&f, &[a, coloured]);
    // Both models live entirely in brick 0. Only the new cell at x=7 reaches
    // brick 1 with its outline halo. A third stand shares the crowded source page.
    let mut crowd = make();
    let mut changed = instance(1, stem, (6, 3, 3));
    let neighbour = instance(2, stem, (8, 3, 3));
    let rival = GpuInstance { site: 1, ..instance(3, stem, (6, 3, 3)) };
    crowd.upsert(&[changed, neighbour, rival]);
    record(&mut crowd);
    changed.shape = sprouted;
    changed.prev_shape = sprouted;
    crowd.upsert(&[changed]);
    record(&mut crowd);
    assert_eq!(crowd.last_plant_update().geometry_slots, 1);
    assert_eq!(crowd.last_plant_update().claim_pages, [0, 1]);
    compare(&crowd, &[changed, neighbour, rival]);
    rig.no_errors();
}

/// Two stands drawn from above through the expansion: every plant pixel names one of their
/// slots and lies over that stand's own columns, both stands show, and the pixels take the
/// rows' colours (the trunks' and crowns' rows are green, the floor is not).
#[test]
fn the_plant_pass_draws_the_expansion_and_its_pixels_name_their_slots() {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p) else { return };
    rig.load(&Scene::empty().floor());
    let mut core = rig.core();
    assert!(core.feeds_life(), "the core's plant pass is built with FEED_LIFE");
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let sapling = lib.push(&shape(1), 1, None).unwrap();
    let stands = [(2u32, (12u32, 2u32, 10u32)), (7, (26, 2, 13))];
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    feed.upsert(&stands.iter().map(|&(s, at)| instance(s, tree, at)).collect::<Vec<_>>());
    let mut encoder = rig.gpu.encoder("life feed core test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let keys: std::collections::BTreeSet<u32> = feed.read(&rig.gpu).unwrap().keys.into_iter().collect();
    let green = VoxelStyle::new([0.1, 0.8, 0.15], [0.1, 0.8, 0.15], [0.1, 0.8, 0.15]);
    feed.colour_rows(&keys.iter().map(|&k| (k, green)).collect::<Vec<_>>());
    let wind = LifeWind { breeze: crate::plants::Breeze { period_s: 0.0, ..Default::default() }, seconds: 0.0, rain: [0.0; 3] };
    let mut encoder = rig.gpu.encoder("life feed core test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let draw = feed.record_draw(&rig.gpu, &mut encoder, 0.0, &wind, &[1.0; 20]).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    core.set_life_draw(Some(draw));
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC);
    let look = CoreLook { life: true, water: false, ..plain() };
    let shot = rig.shot(&mut core, &view, look);
    rig.no_errors();
    let mut seen = std::collections::BTreeMap::new();
    let (mut plant_rgb, mut floor_rgb) = ([0.0f64; 3], [0.0f64; 3]);
    for (i, s) in shot.surface.iter().enumerate() {
        let px = &shot.rgba[i * 4..i * 4 + 3];
        match plant_pick_slot(*s) {
            Some(slot) => {
                let &(_, at) = stands.iter().find(|st| st.0 == slot).unwrap_or_else(|| panic!("pixel {i} names slot {slot}"));
                let (x, z) = (s[0] & 0xFFF, s[0] >> 21);
                assert!(x.abs_diff(at.0) <= 1 && z.abs_diff(at.2) <= 1, "pixel {i}: cell ({x}, {z}) is not slot {slot}'s");
                *seen.entry(slot).or_insert(0) += 1;
                for c in 0..3 {
                    plant_rgb[c] += f64::from(px[c]);
                }
            }
            None => {
                assert_ne!(kind(*s), 2, "pixel {i}: a plant pixel without a slot");
                for c in 0..3 {
                    floor_rgb[c] += f64::from(px[c]);
                }
            }
        }
    }
    assert_eq!(seen.len(), 2, "both stands show: {seen:?}");
    assert!(seen.values().all(|&n| n >= 4), "each covers pixels: {seen:?}");
    assert!(plant_rgb[1] > 2.0 * plant_rgb[0] && plant_rgb[1] > 2.0 * plant_rgb[2], "plant pixels are the row's green: {plant_rgb:?}");
    assert!(floor_rgb[1] < 2.0 * floor_rgb[0], "the floor is not: {floor_rgb:?}");

    // Submit a real texel probe, reuse its slot, then retire the older pick.
    let i = shot.surface.iter().position(|&s| plant_pick_slot(s) == Some(2)).unwrap() as u32;
    let mut probe = crate::wgpu_backend::TexelProbe::new(&rig.gpu, 1);
    let mut encoder = rig.gpu.encoder("pending stand pick");
    assert!(probe.record(&mut encoder, core.surface_texture().unwrap(),
        (i % PIC.0, i / PIC.0), feed.out().picks));
    rig.gpu.queue.submit([encoder.finish()]);
    probe.arm();
    let prior = feed.record(2);
    feed.upsert(&[GpuInstance { id: split_id(42), ..prior }]);
    let mut encoder = rig.gpu.encoder("reuse a picked slot");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let submission = rig.gpu.queue.submit([encoder.finish()]);
    rig.gpu.wait(Some(submission), std::time::Duration::from_secs(10)).unwrap();
    assert_eq!(probe.poll(&rig.gpu, |picks, bytes| {
        let pixel: [u32; 4] = bytemuck::pod_read_unaligned(bytes);
        let slot = plant_pick_slot(pixel).unwrap();
        assert_eq!(picks.stand(slot), Some(prior.stand_id()));
        assert_eq!(feed.out().picks.stand(slot), Some(42));
    }).unwrap(), 1);
    // Render the incremental shrink beside a full installation of the same records.
    let changed = GpuInstance { shape: sapling, prev_shape: sapling, ..feed.record(2) };
    feed.upsert(&[changed]);
    let mut cold = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    cold.upsert(&[changed, feed.record(7)]);
    cold.colour_rows(&keys.iter().map(|&k| (k, green)).collect::<Vec<_>>());
    let mut pictures = Vec::new();
    for source in [&mut feed, &mut cold] {
        let mut encoder = rig.gpu.encoder("incremental and full plant pictures");
        source.record_expand(&rig.gpu, &mut encoder, None).unwrap();
        source.record_plant_bytes(&rig.gpu, &mut encoder).unwrap();
        let draw = source.record_draw(&rig.gpu, &mut encoder, 0.0, &wind, &[1.0; 20]).unwrap();
        rig.gpu.queue.submit([encoder.finish()]);
        core.set_life_draw(Some(draw));
        pictures.push(rig.shot(&mut core, &view, look));
    }
    assert!(pictures[0].surface == pictures[1].surface);
    assert!(pictures[0].rgba.iter().zip(&pictures[1].rgba).all(|(a, b)| a.abs_diff(*b) <= 1));
    rig.no_errors();
}

fn plant_room_grove(s: u32, samples: u32) -> Option<(Rig, RenderCore)> {
    let p = VoxelParams { s, plants: Some(PlantMotion { supersample: samples, feed_life: true, ..PlantMotion::default() }), ..params() };
    let mut rig = rig_with_params(p)?;
    rig.load(&Scene::empty().floor());
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let mut stands = Vec::new();
    for x in (1..W - 1).step_by(3) {
        for z in (1..D - 1).step_by(3) {
            stands.push(instance(stands.len() as u32, tree, (x, 2, z)));
        }
    }
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    feed.upsert(&stands);
    let mut encoder = rig.gpu.encoder("plant room fixture");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let keys: std::collections::BTreeSet<u32> = feed.read(&rig.gpu).unwrap().keys.into_iter().collect();
    let green = VoxelStyle::new([0.1, 0.8, 0.15], [0.2, 0.6, 0.1], [0.1, 0.8, 0.15]);
    feed.colour_rows(&keys.iter().map(|&k| (k, green)).collect::<Vec<_>>());
    let wind = LifeWind { breeze: crate::plants::Breeze { period_s: 0.0, ..Default::default() }, seconds: 0.0, rain: [0.0; 3] };
    let mut encoder = rig.gpu.encoder("plant room fixture");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let draw = feed.record_draw(&rig.gpu, &mut encoder, 0.0, &wind, &[1.0; 20]).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let mut core = rig.core();
    core.set_life_draw(Some(draw));
    Some((rig, core))
}

fn plant_job_allocations(gpu: &Gpu) -> std::sync::Arc<std::sync::Mutex<Vec<u64>>> {
    use std::sync::{Arc, Mutex};
    let allocations = Arc::new(Mutex::new(Vec::new()));
    let seen = allocations.clone();
    gpu.set_fail_hook(Some(Arc::new(move |_, label, bytes| {
        if label == "core plant jobs" { seen.lock().unwrap().push(bytes); }
        false
    })));
    allocations
}

/// RF-ROOM-FIT: a smaller job pool keeps the same supersampled plant picture.
#[test]
fn halved_plant_job_room_allocates_less_and_draws_the_same_picture() {
    let samples = 2;
    let Some((rig, mut core)) = plant_room_grove(8, samples) else { return };
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC);
    let look = CoreLook { life: true, water: false, ..plain() };
    let allocations = plant_job_allocations(&rig.gpu);
    let full = rig.shot(&mut core, &view, look);
    let room = u64::from(samples * samples);
    core.set_plant_job_room(Some(room / 2));
    let half = rig.shot(&mut core, &view, look);
    core.set_plant_job_room(None);
    let restored = rig.shot(&mut core, &view, look);
    rig.gpu.set_fail_hook(None);
    let px = u64::from(PIC.0) * u64::from(PIC.1);
    // The WGSL job pool has a 16-byte head and 16-byte jobs.
    assert_eq!(*allocations.lock().unwrap(), vec![16 + 16 * px * room, 16 + 16 * px * (room / 2), 16 + 16 * px * room]);
    assert_eq!(core.plant_supersample(), (samples, samples));
    assert!(full.surface.iter().any(|s| plant_pick_slot(*s).is_some()), "fixture shows plants");
    assert_eq!(full.surface, half.surface);
    assert!(full.rgba.iter().zip(&half.rgba).all(|(a, b)| a.abs_diff(*b) <= 2), "halved room changes colour by more than 2/255");
    assert_eq!(full.rgba, restored.rgba);
    eprintln!("plant room comparison ran on {}", rig.gpu.name);
    rig.no_errors();
}

/// Pan from the edge into the canopy. At 16 texels per voxel, 20 voxels span
/// 320 texels across 256 sample rows, so the four samples can all need jobs.
#[test]
fn plant_job_room_grows_without_changing_the_picture() {
    use crate::wgpu_backend::mesh_core::ShadeCap;
    const SIZE: (u32, u32) = (192, 128);
    let Some((rig, mut core)) = plant_room_grove(16, 2) else { return };
    core.set_shade_cap(ShadeCap::OFF);
    core.set_counting(&rig.gpu, true);
    let allocations = plant_job_allocations(&rig.gpu);
    let bytes = || *allocations.lock().unwrap().last().expect("plant job allocation");
    let shot = |core: &mut RenderCore, z| {
        let view = CoreCamera::orthographic([20.0, 3.0, z], 0.0, 90.0, 20.0).view(SIZE);
        let look = CoreLook { life: true, water: false, ..plain() };
        let (rgba, _) = core.render(&rig.gpu, &rig.r, &view, look, SIZE).unwrap();
        let surface = core.read_surface(&rig.gpu).unwrap();
        (Shot { rgba, surface }, core.work_counts(&rig.gpu).unwrap())
    };
    let (edge, sparse) = shot(&mut core, 32.0);
    let initial = bytes();
    assert!(sparse.plant_jobs_listed > 0 && sparse.plant_self_lit == 0);
    let (first, demand) = shot(&mut core, 12.0);
    assert_eq!(bytes(), initial, "the sparse view already grew the pool");
    assert!(demand.plant_jobs_listed > 65_536, "dense fixture listed only {} jobs", demand.plant_jobs_listed);
    assert!(demand.plant_self_lit > 0, "first dense picture must light overflow directly");

    // Each render waits for submission. Give the asynchronous count a bounded
    // number of frames to reach the allocator, checking every picture it drew.
    let mut canopy = vec![first];
    let mut overflow = demand.plant_self_lit;
    for _ in 0..4 {
        let (picture, work) = shot(&mut core, 12.0);
        canopy.push(picture);
        assert_eq!(work.plant_jobs_listed, demand.plant_jobs_listed);
        assert_eq!(work.plant_suns, demand.plant_suns);
        overflow = work.plant_self_lit;
        if overflow == 0 { break; }
    }
    assert_eq!(overflow, 0, "the grown pool still left work for the direct shade");
    let grown = bytes();
    let (back, back_work) = shot(&mut core, 32.0);
    core.set_plant_job_room(Some(4));
    let (full_edge, edge_work) = shot(&mut core, 32.0);
    let (full_canopy, full) = shot(&mut core, 12.0);
    rig.gpu.set_fail_hook(None);
    assert_eq!(bytes(), 16 + 16 * 4 * u64::from(SIZE.0 * SIZE.1), "pinned full room");
    assert!(initial < grown && grown <= bytes(), "requested bytes: {:?}", allocations.lock().unwrap());
    assert_eq!(sparse.plant_suns, edge_work.plant_suns);
    assert_eq!(back_work.plant_suns, edge_work.plant_suns);
    assert_eq!(full.plant_self_lit, 0);
    assert_eq!(full.plant_jobs_listed, demand.plant_jobs_listed);
    assert_eq!(full.plant_suns, demand.plant_suns);
    let same = |picture: &Shot, reference: &Shot| {
        assert!(reference.surface.iter().enumerate().any(|(i, &s)| {
            let rgb = &reference.rgba[4 * i..4 * i + 3];
            plant_pick_slot(s).is_some() && rgb[1] > rgb[0] && rgb[1] > rgb[2]
        }), "the grove must show pickable green plants");
        for (i, (a, b)) in picture.surface.iter().zip(&reference.surface).enumerate() {
            assert_eq!(a[..2], b[..2], "plant cell or slot changed at pixel {i}");
        }
        // Allow two sRGB steps for the split path's packed light.
        assert!(picture.rgba.iter().zip(&reference.rgba).all(|(a, b)| a.abs_diff(*b) <= 2));
    };
    same(&edge, &full_edge);
    same(&back, &full_edge);
    for picture in &canopy { same(picture, &full_canopy); }
    rig.no_errors();
}

/// RF-W5-COLOUR: a cell past the 2^21st of the expansion is shaded as itself. World 5's
/// expansion holds 2.63M cells (a voxel's claim losers included), and the visibility sample
/// kept 21 bits of the cell's index: past 2^21 - 2 it wrapped, and the shade lit and coloured
/// another cell. Here 1,093 slab stands buried in the floor (2,098,560 cells, never drawn)
/// come first, then a tree whose cells all lie past 2^21: its pixels name its slot and take
/// its green row, never the buried slabs' red.
#[test]
fn a_cell_past_two_to_the_21_shades_as_itself() {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p) else { return };
    rig.load(&Scene::empty().floor());
    let mut core = rig.core();
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    // The floor's two layers, the whole world wide: 1,920 cells inside solid ground.
    let mut slab = Vec::new();
    for dy in 0..2 {
        for dz in 0..D as i32 {
            for dx in 0..W as i32 {
                slab.push(ShapeCell { offset: [dx, dy, dz], tag: 0x10, material: 4, rank: 0 });
            }
        }
    }
    let slab_shape = lib.push(&slab, 1, None).unwrap();
    let fillers = ((1u32 << 21) + 64).div_ceil(slab.len() as u32);
    let mut records: Vec<GpuInstance> = (0..fillers)
        .map(|s| {
            let mut r = instance(s, slab_shape, (0, 0, 0));
            r.bits = BIT_ALIVE | 2 << crate::wgpu_backend::life_feed::SPECIES_SHIFT;
            r
        })
        .collect();
    let tree_slot = fillers;
    records.push(instance(tree_slot, tree, (12, 2, 10)));
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    feed.upsert(&records);
    let mut encoder = rig.gpu.encoder("life feed core test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let read = feed.read(&rig.gpu).unwrap();
    let first_tree_cell = read.offsets[tree_slot as usize];
    assert!(first_tree_cell >= 1 << 21, "the tree's cells lie past 2^21: from {first_tree_cell}");
    let green = VoxelStyle::new([0.1, 0.8, 0.15], [0.1, 0.8, 0.15], [0.1, 0.8, 0.15]);
    let red = VoxelStyle::new([0.9, 0.1, 0.1], [0.9, 0.1, 0.1], [0.9, 0.1, 0.1]);
    let mut rows = std::collections::BTreeMap::new();
    for (c, &k) in read.cells.iter().zip(&read.keys) {
        let row = if c[1] & 0x7FFFF == tree_slot { green } else { red };
        assert_eq!(*rows.entry(k).or_insert(row), row, "the tree and the slabs share no key");
    }
    feed.colour_rows(&rows.into_iter().collect::<Vec<_>>());
    let wind = LifeWind { breeze: crate::plants::Breeze { period_s: 0.0, ..Default::default() }, seconds: 0.0, rain: [0.0; 3] };
    let mut encoder = rig.gpu.encoder("life feed core test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let draw = feed.record_draw(&rig.gpu, &mut encoder, 0.0, &wind, &[1.0; 20]).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    core.set_life_draw(Some(draw));
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC);
    let look = CoreLook { life: true, water: false, ..plain() };
    let shot = rig.shot(&mut core, &view, look);
    rig.no_errors();
    let (mut tree_px, mut other) = (0, Vec::new());
    let mut rgb = [0.0f64; 3];
    for (i, s) in shot.surface.iter().enumerate() {
        match plant_pick_slot(*s) {
            Some(slot) if slot == tree_slot => {
                tree_px += 1;
                for c in 0..3 {
                    rgb[c] += f64::from(shot.rgba[i * 4 + c]);
                }
            }
            Some(slot) => other.push((i, slot)),
            None => {}
        }
    }
    assert!(other.is_empty(), "plant pixels name only the tree's slot: {:?}", &other[..other.len().min(4)]);
    assert!(tree_px >= 4, "the tree shows: {tree_px} pixels");
    assert!(rgb[1] > 2.0 * rgb[0] && rgb[1] > 2.0 * rgb[2], "its pixels take its green row: {rgb:?}");
}

/// Every pipeline RF-LIFE adds builds and runs without a validation error: the plant pass
/// with `FEED_LIFE` off and on, and the feed's kernels (scatter, capture, count, scans,
/// write, the canopy, the plant bytes, the glow, the emitter table, the slot planes). The
/// eidolon 3070 compile job runs this.
#[test]
fn every_life_pipeline_builds() {
    for feed_life in [false, true] {
        let p = VoxelParams {
            s: 8,
            plants: Some(PlantMotion { feed_life, ..PlantMotion::default() }),
            ..params()
        };
        let Some(mut rig) = rig_with_params(p) else { return };
        rig.load(&Scene::empty().floor());
        let core = rig.core();
        assert_eq!(core.feeds_life(), feed_life);
        rig.no_errors();
        println!("life pipelines: the plant pass with FEED_LIFE {feed_life} built");
    }
    let Some(rig) = rig() else { return };
    let gpu = &rig.gpu;
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let mut feed = LifeFeed::new(gpu, (W, H, D), false, &lib).unwrap();
    let full = instance(1, tree, (12, 2, 10));
    let mut thin = full;
    thin.fill[0] = crate::wgpu_backend::life_feed::fill_q24(0.3);
    let run = |feed: &mut LifeFeed, clock: f32| {
        let mut encoder = gpu.encoder("life pipelines");
        feed.record_expand(gpu, &mut encoder, None).unwrap();
        feed.record_canopy(gpu, &mut encoder, clock, None).unwrap();
        feed.record_plant_bytes(gpu, &mut encoder).unwrap();
        feed.record_glow(gpu, &mut encoder, clock, &[1.0; 20]).unwrap();
        feed.record_emit_table(gpu, &mut encoder, clock).unwrap();
        let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: f64::from(clock), rain: [0.0; 3] };
        feed.record_draw(gpu, &mut encoder, clock, &wind, &[1.0; 20]).unwrap();
        gpu.queue.submit([encoder.finish()]);
    };
    feed.upsert(&[full]);
    run(&mut feed, 0.0);
    feed.upsert(&[GpuInstance { prev_fill: full.fill, t0: 1.0, ..thin }]);
    run(&mut feed, 1.2);
    // A retarget mid-change: the capture kernel runs.
    feed.upsert(&[GpuInstance { prev_fill: thin.fill, t0: 1.4, ..full }]);
    run(&mut feed, 1.4);
    assert_eq!(feed.captured(), 1, "the capture ran");
    rig.no_errors();
    println!("life pipelines: the feed's kernels built and ran");
}

/// The forest still (RF-LIFE's done check, for the parent to look at; not a pass/fail
/// test): a small grove of hand-built trees drawn by the render core through the GPU
/// expansion with `FEED_LIFE` on, and the same grove stamped into the volume and drawn by
/// today's plant pass (its cell list, the style slots). Writes `feed.png` and `stamped.png`
/// into `$FOREST_STILL_DIR` (default `target/forest-still`).
#[test]
#[ignore = "a still for review: run by name"]
fn forest_still() {
    const SIZE: (u32, u32) = (960, 600);
    let dir = std::path::PathBuf::from(std::env::var("FOREST_STILL_DIR").unwrap_or_else(|_| "target/forest-still".into()));
    std::fs::create_dir_all(&dir).unwrap();
    // Two tree shapes: a trunk, two thinned crown layers and a heart, and a low bush.
    let tall = {
        let mut v: Vec<ShapeCell> = (0..5).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: (dy * 9000) as u16 }).collect();
        for (layer, dy, r) in [(0u8, 5, 2i32), (1, 6, 2), (2, 7, 1)] {
            for dx in -r..=r {
                for dz in -r..=r {
                    if dx * dx + dz * dz <= r * r + 1 {
                        v.push(ShapeCell { offset: [dx, dy, dz], tag: 0x10 | layer, material: 2 + layer, rank: (dy * 9000) as u16 });
                    }
                }
            }
        }
        v.push(ShapeCell { offset: [0, 8, 0], tag: 0x30, material: 5, rank: 65535 });
        v
    };
    let bush = {
        let mut v = Vec::new();
        for dx in -1..=1i32 {
            for dz in -1..=1i32 {
                for dy in 0..2 {
                    v.push(ShapeCell { offset: [dx, dy, dz], tag: 0x10 | dy as u8, material: 2, rank: (dy * 30000) as u16 });
                }
            }
        }
        v
    };
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let (tall, bush) = (lib.push(&tall, 8, None).unwrap(), lib.push(&bush, 1, None).unwrap());
    let stands: Vec<GpuInstance> = [(6, 6, tall, 0.8), (14, 9, tall, 1.0), (22, 5, bush, 1.0), (27, 12, tall, 0.6), (34, 7, bush, 0.7), (9, 15, bush, 1.0), (19, 16, tall, 0.9), (31, 18, tall, 1.0)]
        .iter()
        .enumerate()
        .map(|(i, &(x, z, shape, fill))| {
            let mut r = instance(i as u32, shape, (x, 2, z));
            r.bits |= (i as u32) & 3;
            r.fill = [crate::wgpu_backend::life_feed::fill_q24(fill), crate::wgpu_backend::life_feed::fill_q24(fill), FULL, FULL];
            r.prev_fill = r.fill;
            r
        })
        .collect();
    let row_of = |key: u32| {
        let h = key.wrapping_mul(0x9E37_79B1) >> 24;
        let t = h as f32 / 255.0;
        VoxelStyle::new([0.32, 0.20, 0.12], [0.12 + 0.1 * t, 0.42 + 0.2 * t, 0.16], [0.75, 0.35, 0.55])
    };
    let views = [CoreCamera::perspective([20.0, 5.0, 11.0], 25.0, 35.0, 35.0, 34.0).view(SIZE)];
    let look = CoreLook { life: true, water: false, ..plain() };
    let mut scene: Option<(Scene, Vec<VoxelStyle>, Vec<[u32; 4]>)> = None;
    for feed_life in [true, false] {
        let p = VoxelParams { s: 8, plants: Some(PlantMotion { supersample: 2, feed_life, ..PlantMotion::default() }), ..params() };
        let Some(mut rig) = rig_with_params(p.clone()) else { return };
        let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
        feed.upsert(&stands);
        let mut encoder = rig.gpu.encoder("forest still");
        feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
        rig.gpu.queue.submit([encoder.finish()]);
        let out = feed.read(&rig.gpu).unwrap();
        // The stamped grove from the expansion itself: each cell's part and glyph, a style
        // slot a key, and today's plant list.
        let (sc, styles, cells) = scene.get_or_insert_with(|| {
            let mut sc = Scene::empty().floor();
            let mut slots: std::collections::BTreeMap<u32, u8> = std::collections::BTreeMap::new();
            let mut styles = vec![VoxelStyle::default(); 256];
            let mut cells = Vec::new();
            for (c, &key) in out.cells.iter().zip(&out.keys) {
                let n = slots.len() as u8 + 1;
                let slot = *slots.entry(key).or_insert(n);
                styles[slot as usize] = row_of(key);
                let (x, y, z) = (c[0] & 4095, (c[0] >> 12) & 1023, c[0] >> 22);
                let r6 = (c[3] >> 24) & 63;
                sc.cells[idx(x, y, z)] = VoxelTexel::pack_glyph(0, (r6 & 7) as u8, (r6 >> 3) as u8, 0.0, true, 1.0, slot);
                cells.push([c[0], c[1], c[2], c[3] & !(63 << 24)]);
            }
            (sc, styles, cells)
        });
        rig.key += 1;
        let (sc, styles, cells) = (sc.clone(), styles.clone(), cells.clone());
        assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(&sc.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.copy_from_slice(&sc.sky);
            st.canopy.fill(0);
            st.glow.fill(0);
            st.styles.copy_from_slice(&styles[..st.styles.len()]);
            if let Some(list) = st.plants {
                list.cells = cells.clone();
                list.plants = vec![crate::plants::PlantRec::default(); stands.len() + 1];
            }
        }));
        rig.r.force_look_for_test(crate::weather::noon(&p));
        rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
        let mut core = rig.core();
        if feed_life {
            feed.colour_rows(&out.keys.iter().map(|&k| (k, row_of(k))).collect::<Vec<_>>());
            let wind = LifeWind { breeze: crate::plants::Breeze { period_s: 0.0, ..Default::default() }, seconds: 0.0, rain: [0.0; 3] };
            let mut encoder = rig.gpu.encoder("forest still");
            feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
            let draw = feed.record_draw(&rig.gpu, &mut encoder, 0.0, &wind, &[1.0; 20]).unwrap();
            rig.gpu.queue.submit([encoder.finish()]);
            core.set_life_draw(Some(draw));
        }
        for (i, view) in views.iter().enumerate() {
            let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, SIZE).expect("core frame");
            let name = format!("{}-{i}.png", if feed_life { "feed" } else { "stamped" });
            crate::target::write_png(&dir.join(&name), SIZE.0, SIZE.1, &rgba).unwrap();
            println!("forest still: {}", dir.join(name).display());
        }
        rig.no_errors();
    }
}

/// RF-SWITCH: **the GPU cull drops only cells wholly off screen, and the picture keeps every
/// plant.** A grove over the whole floor, swaying, seen close up so most of it is off
/// screen. Read back, each lap's list holds every cell part of whose drawn cube (its own tip's
/// sway, full size) can be on screen, and drops some; drawn with the cull and without it, the
/// pictures and the surface outputs are the same (the cull keeps the cells' order).
#[test]
fn the_cull_drops_only_cells_wholly_off_screen_and_the_picture_keeps_every_plant() {
    use crate::wgpu_backend::life_feed::{CULL_LAPS, LifeCull, read_words};
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p) else { return };
    rig.load(&Scene::empty().floor());
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let mut stands = Vec::new();
    for x in (2..W - 2).step_by(4) {
        for z in (2..D - 2).step_by(4) {
            let mut s = instance(stands.len() as u32, tree, (x, 2, z));
            // Swaying hard: the tip moves the crowns about two voxels.
            s.wind = [x as f32, 2.0, z as f32 / 8.0];
            stands.push(s);
        }
    }
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    feed.upsert(&stands);
    let mut encoder = rig.gpu.encoder("cull test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let out = feed.read(&rig.gpu).unwrap();
    let keys: std::collections::BTreeSet<u32> = out.keys.iter().copied().collect();
    let green = VoxelStyle::new([0.1, 0.8, 0.15], [0.2, 0.6, 0.1], [0.1, 0.8, 0.15]);
    feed.colour_rows(&keys.iter().map(|&k| (k, green)).collect::<Vec<_>>());
    let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: 7.25, rain: [0.0; 3] };
    let mut encoder = rig.gpu.encoder("cull test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let draw = feed.record_draw(&rig.gpu, &mut encoder, 30.0, &wind, &[1.0; 20]).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let tips: Vec<f32> = read_words(&rig.gpu, &draw.slots, u64::from(draw.out.slot_cap) * 4)
        .unwrap()
        .into_iter()
        .map(f32::from_bits)
        .collect();
    assert!(tips.iter().any(|t| t.abs() > 0.5), "the grove sways: {tips:?}");
    let view = CoreCamera::perspective([10.0, 3.0, 12.0], 20.0, 25.0, 40.0, 9.0).view(PIC);

    // The lists, read back: three laps (the ring's copies either side).
    let laps = [[0.0f32, 0.0, 0.0], [W as f32, 0.0, 0.0], [-(W as f32), 0.0, 0.0]];
    let mut cull = LifeCull::new(&rig.gpu);
    let mut encoder = rig.gpu.encoder("cull test");
    let culled = cull.record(&rig.gpu, &mut encoder, &draw, view.view_proj, &laps, 0.0, &[]).unwrap().expect("culled");
    rig.gpu.queue.submit([encoder.finish()]);
    let list = read_words(&rig.gpu, &culled.list, culled.list.size()).unwrap();
    let args = read_words(&rig.gpu, &culled.args, culled.args.size()).unwrap();
    // A corner outside a clip plane, as the GPU clips (`mesh_core::in_view`'s planes).
    let outside = |c: [f32; 4]| -> u32 {
        u32::from(c[0] < -c[3])
            | u32::from(c[0] > c[3]) << 1
            | u32::from(c[1] < -c[3]) << 2
            | u32::from(c[1] > c[3]) << 3
            | u32::from(c[2] < 0.0) << 4
            | u32::from(c[2] > c[3]) << 5
    };
    let mut dropped = 0;
    for (j, off) in laps.iter().enumerate() {
        assert_eq!(args[j * 4], 36, "lap {j}: a cell's 36 vertices");
        let n = args[j * 4 + 1] as usize;
        let first = list[j] as usize;
        let listed: Vec<u32> = list[first..first + n].to_vec();
        assert!(listed.windows(2).all(|w| w[0] < w[1]), "lap {j}: the cells' own order");
        let listed: std::collections::BTreeSet<u32> = listed.into_iter().collect();
        for (i, c) in out.cells.iter().enumerate() {
            if listed.contains(&(i as u32)) {
                continue;
            }
            dropped += 1;
            // The cube this cell draws: its centre swayed by its plant's tip times its weight.
            let (x, y, z) = ((c[0] & 4095) as f32, ((c[0] >> 12) & 1023) as f32, (c[0] >> 22) as f32);
            let cx = x + 0.5 + tips[(c[1] & 0x7FFFF) as usize] * (c[1] >> 20) as f32 / 4095.0;
            let mut all = 63u32;
            for k in 0..8 {
                let p = [
                    cx + if k & 1 == 0 { -0.5 } else { 0.5 } + off[0],
                    y + if k & 2 == 0 { 0.0 } else { 1.0 } + off[1],
                    z + if k & 4 == 0 { 0.0 } else { 1.0 } + off[2],
                ];
                all &= outside(super::super::camera::transform(&view.view_proj, p, 1.0));
            }
            assert!(all != 0, "lap {j}: cell {i} at {:?} can be on screen but was culled", (x, y, z));
        }
    }
    assert!(list.len() >= CULL_LAPS, "the head");
    assert!(dropped > out.cells.len(), "the close view culls most of the grove ({dropped} of {} x 3)", out.cells.len());

    // Drawn: with the cull and without it, the same picture.
    let look = CoreLook { life: true, water: false, ..plain() };
    let mut shots = Vec::new();
    for on in [true, false] {
        let mut core = rig.core();
        core.set_cull_life(on);
        core.set_life_draw(Some(draw.clone()));
        core.set_counting(&rig.gpu, true);
        shots.push(rig.shot(&mut core, &view, look));
        let drawn = core.work_counts(&rig.gpu).unwrap().life;
        assert_eq!(drawn.plant_cells as usize, out.cells.len());
        let all = u64::from(drawn.plant_laps) * out.cells.len() as u64;
        if on {
            assert!(drawn.plant_instances > 0 && drawn.plant_instances < all);
            assert_eq!(Some(drawn.plant_instances), core.life.culled_cells(&rig.gpu));
        } else {
            assert_eq!(drawn.plant_instances, all);
        }
    }
    rig.no_errors();
    let plants = shots[1].surface.iter().filter(|s| plant_pick_slot(**s).is_some()).count();
    assert!(plants > 50, "the plants show ({plants} px)");
    assert!(shots[0].surface == shots[1].surface, "the cull changes no pixel's surface");
    assert!(shots[0].rgba == shots[1].rgba, "the cull changes no colour");
}

/// RF-VRAM: **the cull's list has room for every cell once, and laps that see more draw every
/// cell.** A grove over the whole floor seen from far enough out that every cell is on screen:
/// on one lap it is listed; on 16 laps (more cells than the room) no list is written, each
/// lap's head says so and its draw covers every cell. The core's own view of the ring (more
/// cells over its laps than the room) draws the same picture with the cull as without it.
#[test]
fn laps_seeing_more_cells_than_the_list_holds_draw_every_cell() {
    use crate::wgpu_backend::life_feed::{ALL_CELLS, CULL_LAPS, LifeCull, list_room, read_words};
    let p = VoxelParams { s: 8, plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }), ..params() };
    let Some(mut rig) = rig_with_params(p) else { return };
    rig.load(&Scene::empty().floor());
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let mut stands = Vec::new();
    for x in (1..W - 1).step_by(3) {
        for z in (1..D - 1).step_by(3) {
            stands.push(instance(stands.len() as u32, tree, (x, 2, z)));
        }
    }
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    feed.upsert(&stands);
    let mut encoder = rig.gpu.encoder("cull room test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let out = feed.read(&rig.gpu).unwrap();
    let keys: std::collections::BTreeSet<u32> = out.keys.iter().copied().collect();
    let green = VoxelStyle::new([0.1, 0.8, 0.15], [0.2, 0.6, 0.1], [0.1, 0.8, 0.15]);
    feed.colour_rows(&keys.iter().map(|&k| (k, green)).collect::<Vec<_>>());
    let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: 1.0, rain: [0.0; 3] };
    let mut encoder = rig.gpu.encoder("cull room test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let draw = feed.record_draw(&rig.gpu, &mut encoder, 30.0, &wind, &[1.0; 20]).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let cells = out.cells.len();
    let room = list_room((draw.out.cells.size() / 16) as u32);
    assert!(CULL_LAPS as u64 * cells as u64 > room, "fixture: 16 laps of {cells} cells pass the room {room}");
    assert!((cells as u64) < room, "fixture: one lap fits");
    // Far enough out that every cell is on screen.
    let view = CoreCamera::perspective([W as f32 / 2.0, 3.0, D as f32 / 2.0], 20.0, 25.0, 40.0, 80.0).view(PIC);
    let mut cull = LifeCull::new(&rig.gpu);
    let mut culled = |laps: &[[f32; 3]]| -> (Vec<u32>, Vec<u32>) {
        let mut encoder = rig.gpu.encoder("cull room test");
        let c = cull.record(&rig.gpu, &mut encoder, &draw, view.view_proj, laps, 0.0, &[]).unwrap().expect("culled");
        rig.gpu.queue.submit([encoder.finish()]);
        (read_words(&rig.gpu, &c.list, c.list.size()).unwrap(), read_words(&rig.gpu, &c.args, c.args.size()).unwrap())
    };
    let (list, args) = culled(&[[0.0; 3]]);
    assert_ne!(list[0], ALL_CELLS, "one lap fits: a list");
    assert_eq!(args[1] as usize, cells, "fixture: every cell on screen");
    let first = list[0] as usize;
    assert_eq!(list[first..first + cells].to_vec(), (0..cells as u32).collect::<Vec<_>>(), "one lap lists every cell, in order");
    let (list, args) = culled(&[[0.0; 3]; CULL_LAPS]);
    for j in 0..CULL_LAPS {
        assert_eq!(list[j], ALL_CELLS, "lap {j}: past the room, no list");
        assert_eq!(args[j * 4], 36, "lap {j}: a cell's 36 vertices");
        assert_eq!(args[j * 4 + 1] as usize, cells, "lap {j}: every cell drawn");
    }

    // The core's view along the ring, out where several laps see the whole grove: past the
    // room, and the same picture with the cull as without.
    let look = CoreLook { life: true, water: false, ..plain() };
    let laps_of = |v: &CoreView| super::super::life::life_laps(v, (W, H, D), false, 8.0).len();
    let ring = [100.0f32, 200.0, 400.0, 800.0, 1600.0]
        .into_iter()
        .map(|dist| CoreCamera::perspective([W as f32 / 2.0, 3.0, D as f32 / 2.0], 0.0, 30.0, 60.0, dist).view(PIC))
        .find(|v| (2..=CULL_LAPS).contains(&laps_of(v)) && laps_of(v) as u64 * cells as u64 > room)
        .expect("fixture: a view whose laps see more cells than the room");
    let laps = laps_of(&ring);
    let mut shots = Vec::new();
    for on in [true, false] {
        let mut core = rig.core();
        core.set_cull_life(on);
        core.set_life_draw(Some(draw.clone()));
        shots.push(rig.shot(&mut core, &ring, look));
        if on {
            let listed = core.life.culled_cells(&rig.gpu).expect("the cull ran");
            assert_eq!(listed, (laps * cells) as u64, "the core's laps fell back to every cell");
        }
    }
    rig.no_errors();
    let plants = shots[1].surface.iter().filter(|s| plant_pick_slot(**s).is_some()).count();
    assert!(plants > 50, "the plants show ({plants} px)");
    assert!(shots[0].surface == shots[1].surface, "the fallback changes no pixel's surface");
    assert!(shots[0].rgba == shots[1].rgba, "the fallback changes no colour");
}

/// RF-SWITCH 4a: **a plant the fine pass draws is drawn once.** The cull given the slots the
/// fine pass stands in for (a fine bloomcrown's) lists none of their cells on any lap, and
/// every other cell exactly as without them.
#[test]
fn the_cull_lists_no_cell_of_a_slot_the_fine_pass_draws() {
    use crate::wgpu_backend::life_feed::{HiddenPlant, LifeCull, read_words};
    let p = VoxelParams { s: 8, plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }), ..params() };
    let Some(mut rig) = rig_with_params(p) else { return };
    rig.load(&Scene::empty().floor());
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let stands: Vec<_> = (0..4u32).map(|i| instance(i, tree, (4 + 6 * i, 2, D / 2))).collect();
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    feed.upsert(&stands);
    let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: 1.0, rain: [0.0; 3] };
    let mut encoder = rig.gpu.encoder("hidden cull test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let draw = feed.record_draw(&rig.gpu, &mut encoder, 30.0, &wind, &[1.0; 20]).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let out = feed.read(&rig.gpu).unwrap();
    // Far enough out that every cell is on screen.
    let view = CoreCamera::perspective([W as f32 / 2.0, 3.0, D as f32 / 2.0], 20.0, 25.0, 40.0, 80.0).view(PIC);
    let laps = [[0.0f32, 0.0, 0.0]];
    let mut cull = LifeCull::new(&rig.gpu);
    let mut listed = |hidden: &[u32]| -> Vec<u32> {
        let mut encoder = rig.gpu.encoder("hidden cull test");
        let hidden: Vec<HiddenPlant> = hidden.iter().map(|&s| HiddenPlant::everywhere(s)).collect();
        let culled = cull.record(&rig.gpu, &mut encoder, &draw, view.view_proj, &laps, 0.0, &hidden).unwrap().expect("culled");
        rig.gpu.queue.submit([encoder.finish()]);
        let list = read_words(&rig.gpu, &culled.list, culled.list.size()).unwrap();
        let args = read_words(&rig.gpu, &culled.args, culled.args.size()).unwrap();
        let first = list[0] as usize;
        list[first..first + args[1] as usize].to_vec()
    };
    let slot_of = |i: u32| out.cells[i as usize][1] & 0x7FFFF;
    let all = listed(&[]);
    assert_eq!(all.len(), out.cells.len(), "fixture: every cell on screen");
    for hidden in [vec![1u32], vec![0, 3], vec![0, 1, 2, 3]] {
        let got = listed(&hidden);
        let want: Vec<u32> = all.iter().copied().filter(|&i| !hidden.contains(&slot_of(i))).collect();
        assert!(want.len() < all.len(), "fixture: the hidden slots have cells");
        assert_eq!(got, want, "hidden {hidden:?}: exactly the other slots' cells");
    }
    rig.no_errors();
}

/// NEAREST-COPY: **a plant drawn fine on one copy keeps its coarse cells on every other.** The
/// cull over three laps of the ring, two slots hidden on one copy each (one stand across the
/// seam, its crown's far cells stored at the ring's other end): each lap lists exactly the
/// cells it lists with nothing hidden, but for those `HiddenPlant::hides` leaves out on that
/// lap; a hidden slot keeps its cells on the laps it is not drawn fine on.
#[test]
fn the_cull_leaves_a_plant_out_on_its_fine_copy_alone() {
    use crate::wgpu_backend::life_feed::{CULL_LAPS, HiddenPlant, LifeCull, read_words};
    let p = VoxelParams { s: 8, plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }), ..params() };
    let Some(mut rig) = rig_with_params(p) else { return };
    rig.load(&Scene::empty().floor());
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let stands: Vec<_> = [0u32, 10, 20, 30].iter().enumerate().map(|(i, &x)| instance(i as u32, tree, (x, 2, D / 2))).collect();
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    feed.upsert(&stands);
    let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: 1.0, rain: [0.0; 3] };
    let mut encoder = rig.gpu.encoder("copy cull test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let draw = feed.record_draw(&rig.gpu, &mut encoder, 30.0, &wind, &[1.0; 20]).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let out = feed.read(&rig.gpu).unwrap();
    let wf = W as f32;
    let view = CoreCamera::perspective([wf / 2.0, 3.0, D as f32 / 2.0], 0.0, 60.0, 60.0, 160.0).view(PIC);
    let laps = [[-wf, 0.0, 0.0], [0.0, 0.0, 0.0], [wf, 0.0, 0.0]];
    let mut cull = LifeCull::new(&rig.gpu);
    cull.set_ring(wf, 0.0);
    let mut listed = |hidden: &[HiddenPlant]| -> Vec<Vec<u32>> {
        let mut encoder = rig.gpu.encoder("copy cull test");
        let culled = cull.record(&rig.gpu, &mut encoder, &draw, view.view_proj, &laps, 0.0, hidden).unwrap().expect("culled");
        rig.gpu.queue.submit([encoder.finish()]);
        let list = read_words(&rig.gpu, &culled.list, culled.list.size()).unwrap();
        let args = read_words(&rig.gpu, &culled.args, culled.args.size()).unwrap();
        assert!(laps.len() <= CULL_LAPS);
        (0..laps.len()).map(|j| {
            let first = list[j] as usize;
            list[first..first + args[4 * j + 1] as usize].to_vec()
        }).collect()
    };
    let cell_of = |i: u32| {
        let c = out.cells[i as usize];
        (c[1] & 0x7FFFF, [c[0] & 4095, c[0] >> 22])
    };
    let all = listed(&[]);
    // Slot 0 (rooted at x 0, its crown across the seam) drawn fine on the lap after; slot 2 on
    // the middle lap.
    let hidden = [HiddenPlant { slot: 0, at: Some([0.5 + wf, 12.5]) }, HiddenPlant { slot: 2, at: Some([20.5, 12.5]) }];
    let got = listed(&hidden);
    for (j, lap) in laps.iter().enumerate() {
        let want: Vec<u32> = all[j].iter().copied().filter(|&i| {
            let (slot, cell) = cell_of(i);
            !hidden.iter().any(|h| h.slot == slot && h.hides(cell, [lap[0], lap[2]], [wf, 0.0]))
        }).collect();
        assert_eq!(got[j], want, "lap {j}: exactly its cells but those of its own fine copies");
    }
    let on = |lists: &Vec<Vec<u32>>, j: usize, slot: u32| lists[j].iter().filter(|&&i| cell_of(i).0 == slot).count();
    assert!(on(&all, 2, 0) > 0 && on(&all, 1, 2) > 0, "fixture: both fine copies' laps list their cells");
    assert!(all[1].iter().any(|&i| cell_of(i).0 == 0 && cell_of(i).1[0] > W / 2), "fixture: slot 0's crown is stored across the seam");
    // On the middle lap slot 0's own copy (x 0 and 1) is a far copy: drawn coarse; its cells
    // stored across the seam (x near W) there are the fine copy's crown: left out.
    let seam = |lists: &Vec<Vec<u32>>, far: bool| lists[1].iter().filter(|&&i| cell_of(i).0 == 0 && (cell_of(i).1[0] > W / 2) == far).count();
    assert!(seam(&got, false) > 0 && seam(&got, false) == seam(&all, false), "slot 0's far copy keeps its coarse cells");
    assert_eq!(seam(&got, true), 0, "the fine copy's crown across the seam is left out");
    assert!(on(&got, 0, 2) > 0 || on(&got, 2, 2) > 0, "slot 2 keeps its coarse cells on its other laps");
    assert!(got.iter().map(Vec::len).sum::<usize>() < all.iter().map(Vec::len).sum::<usize>(), "something is left out");
    rig.no_errors();
}

/// RF-SWITCH 4b: **where the plant pass will not cull, the core says so**, so the host leaves
/// the fine plants to it (drawn once, by the plant pass): the cull off, or a view seeing more
/// laps than the cull lists. A near view with the cull on culls; a core not fed life never
/// does.
#[test]
fn culls_life_holds_only_where_the_cull_runs() {
    use crate::wgpu_backend::life_feed::CULL_LAPS;
    let p = VoxelParams { s: 8, plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }), ..params() };
    let Some(mut rig) = rig_with_params(p) else { return };
    rig.load(&Scene::empty().floor());
    let near = CoreCamera::perspective([W as f32 / 2.0, 3.0, D as f32 / 2.0], 20.0, 25.0, 40.0, 80.0).view(PIC);
    let mut core = rig.core();
    assert!(core.feeds_life(), "fixture: FEED_LIFE");
    let laps = |v: &CoreView| super::super::life::life_laps(v, (W, H, D), false, 8.0).len();
    assert!((1..=CULL_LAPS).contains(&laps(&near)), "fixture: the near view sees {} laps", laps(&near));
    assert!(core.culls_life(&near), "the cull runs for a near view");
    // Far out over the ring, looking along it: more laps than the cull lists.
    let mut far = None;
    for dist in [400.0f32, 1600.0, 6400.0, 25600.0] {
        let v = CoreCamera::perspective([W as f32 / 2.0, 3.0, D as f32 / 2.0], 0.0, 30.0, 60.0, dist).view(PIC);
        if laps(&v) > CULL_LAPS {
            far = Some(v);
            break;
        }
    }
    let far = far.expect("fixture: a view seeing more laps than the cull lists");
    assert!(!core.culls_life(&far), "past {CULL_LAPS} laps the plant pass draws every cell");
    core.set_cull_life(false);
    assert!(!core.culls_life(&near), "the cull off: every cell drawn");
    let plain = VoxelParams { plants: Some(PlantMotion { supersample: 2, feed_life: false, ..PlantMotion::default() }), ..params() };
    if let Some(mut rig) = rig_with_params(plain) {
        rig.load(&Scene::empty().floor());
        assert!(!rig.core().culls_life(&near), "a core not fed life never culls the expansion");
    }
}

/// GPU time (ms, by timestamps around the commands; wall time where the device has none
/// inside encoders) of what `f` records.
fn timed<R>(gpu: &Gpu, f: impl FnOnce(&mut wgpu::CommandEncoder) -> R) -> (f64, R) {
    let stamps = gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    let mut encoder = gpu.encoder("life bench");
    let qs = stamps.then(|| gpu.device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("life bench"), ty: wgpu::QueryType::Timestamp, count: 2 }));
    if let Some(q) = &qs {
        encoder.write_timestamp(q, 0);
    }
    let start = std::time::Instant::now();
    let r = f(&mut encoder);
    let read = qs.as_ref().map(|q| {
        encoder.write_timestamp(q, 1);
        let usage = |u| gpu.buffer(&wgpu::BufferDescriptor { label: Some("life bench"), size: 16, usage: u, mapped_at_creation: false });
        let resolve = usage(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
        let read = usage(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        encoder.resolve_query_set(q, 0..2, &resolve, 0);
        encoder.copy_buffer_to_buffer(&resolve, 0, &read, 0, 16);
        read
    });
    let submission = gpu.queue.submit([encoder.finish()]);
    let Some(read) = read else {
        gpu.wait(Some(submission), std::time::Duration::from_secs(60)).expect("the frame finished");
        return (start.elapsed().as_secs_f64() * 1e3, r);
    };
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.wait(Some(submission), std::time::Duration::from_secs(60)).expect("the frame finished");
    let t: Vec<u64> = bytemuck::cast_slice(&slice.get_mapped_range().expect("mapped")).to_vec();
    (t[1].saturating_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6, r)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// RF-LIFE's timestamps at World 5's scale (render-feed plan §9, RF-LIFE's done check),
/// synthetic, no save: 149,387 stands on a 512 × 256 × 512 world (90 % two-cell sprouts,
/// 10 % 29-cell trees with a canopy disc, 5 % of rows emitting), about 700,000 cells. The
/// median of `LIFE_BENCH_REPS` (default 5) of: a whole expansion; one after 1 % of the slots
/// change; the canopy; the plant bytes; the glow; the emitter table; the slot planes; and the
/// render core's plant pass at 3840 × 2160 with `FEED_LIFE` (`CoreTimes::plants`). Lines start
/// `life-bench:`. Run on the timing GPU alone:
/// `cargo nextest run -p cubarium-gpu --lib --run-ignored only --no-capture -E 'test(life_timestamps)'`.
#[test]
#[ignore = "a timing bench: run on the timing GPU alone"]
fn life_timestamps() {
    use crate::wgpu_backend::life_feed::{GlowParams, fill_q24};
    let reps: usize = std::env::var("LIFE_BENCH_REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let p = bench_params(true);
    let Some(mut rig) = rig_with_params(p.clone()) else { return };
    bench_ground(&mut rig, &p, |_, _| {});
    let gpu = &rig.gpu;
    let (lib, stands) = bench_stands();
    let gains: Vec<f32> = (0..20).map(|i| 0.5 + 0.03 * i as f32).collect();
    let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: 12.0, rain: [0.0; 3] };
    let mut times: std::collections::BTreeMap<String, Vec<f64>> = Default::default();
    let mut core = rig.core();
    let view = bench_view();
    let look = CoreLook { life: true, water: false, ..Default::default() };
    for rep in 0..reps {
        let mut feed = LifeFeed::new(gpu, DIMS, true, &lib).unwrap();
        feed.set_glow(GlowParams { gain: 1.0, reach: 6 });
        feed.upsert(&stands);
        let (ms, _) = timed(gpu, |e| feed.record_expand(gpu, e, None).unwrap());
        times.entry("expand (whole, 149,387 records)".into()).or_default().push(ms);
        if rep == 0 {
            let out = feed.read(gpu).unwrap();
            let cells_drawn = out.cells.len();
            let keys: std::collections::BTreeSet<u32> = out.keys.into_iter().collect();
            let rows: Vec<(u32, VoxelStyle)> = keys
                .iter()
                .map(|&k| (k, VoxelStyle::new([0.3, 0.2, 0.1], [0.2, 0.5, 0.2], [0.6, 0.3, 0.5]).with_emit((mix(k) % 20 == 0).then_some([0.8, 0.5, 0.2]))))
                .collect();
            feed.colour_rows(&rows);
            println!("life-bench: {} stands, {} cells, {} keys, device {}", STANDS, cells_drawn, keys.len(), gpu.name);
        } else {
            feed.colour_rows(&[]);
        }
        let changed: Vec<GpuInstance> = stands
            .iter()
            .step_by(100)
            .map(|s| GpuInstance { fill: [fill_q24(0.5), FULL, FULL, FULL], prev_fill: s.fill, t0: 10.0, ..*s })
            .collect();
        feed.upsert(&changed);
        let clock = 10.5;
        let (ms, _) = timed(gpu, |e| feed.record_expand(gpu, e, None).unwrap());
        times.entry("expand after 1 % change".into()).or_default().push(ms);
        let (ms, _) = timed(gpu, |e| feed.record_canopy(gpu, e, clock, None).unwrap());
        times.entry("canopy".into()).or_default().push(ms);
        let (ms, _) = timed(gpu, |e| feed.record_plant_bytes(gpu, e).unwrap());
        times.entry("plant bytes".into()).or_default().push(ms);
        // RF-OUTLINE: the crown edges over the claimed world alone (the plant bytes above
        // include them).
        let (ms, _) = timed(gpu, |e| feed.record_crown_edges(gpu, e));
        times.entry("crown edges (of the plant bytes)".into()).or_default().push(ms);
        let (ms, _) = timed(gpu, |e| feed.record_glow(gpu, e, clock, &gains).unwrap());
        times.entry("glow".into()).or_default().push(ms);
        let (ms, _) = timed(gpu, |e| feed.record_emit_table(gpu, e, clock).unwrap());
        times.entry("emitter table".into()).or_default().push(ms);
        let (ms, draw) = timed(gpu, |e| feed.record_draw(gpu, e, clock, &wind, &gains).unwrap());
        times.entry("slot planes and draw count".into()).or_default().push(ms);
        core.set_life_draw(Some(draw));
        // RF-SWITCH: the GPU cull on (the app's), then off (every cell on every lap).
        for (cull, key, frame) in [
            (true, "plant pass 3840x2160 (CoreTimes::plants)", "core frame 3840x2160"),
            (false, "plant pass 3840x2160 without the cull", "core frame 3840x2160 without the cull"),
        ] {
            core.set_cull_life(cull);
            for _ in 0..3 {
                let (_, t) = core.render(gpu, &rig.r, &view, look, SIZE).expect("core frame");
                if let Some(t) = t {
                    times.entry(key.into()).or_default().push(t.plants);
                    if cull {
                        plant_split(&mut times, "plant pass 3840x2160", &t);
                    }
                    times.entry(if cull { "plant visibility pass (of the plant pass)" } else { "plant visibility pass without the cull" }.into()).or_default().push(t.plant_vis);
                    times.entry(frame.into()).or_default().push(t.frame());
                }
            }
        }
        core.set_cull_life(true);
        // RF-PLANT-COST: the split shade's room before it (one job a pixel).
        core.set_plant_job_room(Some(1));
        for _ in 0..3 {
            let (_, t) = core.render(gpu, &rig.r, &view, look, SIZE).expect("core frame");
            if let Some(t) = t {
                times.entry("plant pass 3840x2160, room 1 (before RF-PLANT-COST)".into()).or_default().push(t.plants);
                times.entry("core frame 3840x2160, room 1 (before RF-PLANT-COST)".into()).or_default().push(t.frame());
            }
        }
        core.set_plant_job_room(None);
        if rep == 0 {
            plant_work(gpu, &mut core, &rig.r, &view, look, "life-bench plain look");
        }
        rig.no_errors();
    }
    for (k, v) in times {
        println!("life-bench: {k}: {:.3} ms (median of {})", median(v.clone()), v.len());
    }
}


const DIMS: (u32, u32, u32) = (512, 256, 512);
const STANDS: u32 = 149_387;
const GROUND: u32 = 60;
const SIZE: (u32, u32) = (3840, 2160);

/// The benches' renderer: World 5's size, plants supersampled 2x, `FEED_LIFE` or not.
fn bench_params(feed_life: bool) -> VoxelParams {
    VoxelParams {
        width: DIMS.0,
        height: DIMS.1,
        depth: DIMS.2,
        s: 8,
        raster_w: 1024,
        raster_h: 512,
        base: 400,
        plants: Some(PlantMotion { supersample: 2, feed_life, ..PlantMotion::default() }),
        ..params()
    }
}

/// The benches' view: in the forest, at 3840 x 2160.
fn bench_view() -> CoreView {
    CoreCamera::perspective([256.0, GROUND as f32 + 4.0, 256.0], 20.0, 30.0, 35.0, 160.0).view(SIZE)
}

/// RF-PLANT-COST: the sun bench's views: the bench's own (no name), then the app's usual
/// ones over the same forest: the locked orthographic view's pitch (33.7 degrees, `free_cam`)
/// near (80 voxels tall) and far (400, the app's framing of a world this size), and a low
/// free angle into the crowns.
#[cfg(feature = "rtx")]
fn bench_views() -> Vec<(Option<&'static str>, CoreView)> {
    let focus = [256.0, GROUND as f32 + 4.0, 256.0];
    vec![
        (None, bench_view()),
        (Some("near ortho over the forest"), CoreCamera::orthographic(focus, 0.0, 33.7, 80.0).view(SIZE)),
        (Some("far ortho"), CoreCamera::orthographic([256.0, GROUND as f32, 256.0], 0.0, 33.7, 400.0).view(SIZE)),
        (Some("low free angle"), CoreCamera::perspective([256.0, GROUND as f32 + 6.0, 256.0], 20.0, 8.0, 50.0, 40.0).view(SIZE)),
    ]
}

/// The benches' ground (solid below `GROUND`), with `more` writing other texels (cells, sky)
/// before it is staged and a walk frame uploads it.
fn bench_ground(rig: &mut Rig, p: &VoxelParams, more: impl FnOnce(&mut [VoxelTexel], &mut [u8])) {
    let n = (DIMS.0 * DIMS.1 * DIMS.2) as usize;
    let mut cells = vec![VoxelTexel::default(); n];
    let mut sky = vec![255u8; n];
    for z in 0..DIMS.2 {
        for y in 0..GROUND {
            for x in 0..DIMS.0 {
                let i = VoxelStaging::index(DIMS.0, DIMS.1, x, y, z);
                cells[i] = VoxelTexel::pack(if y + 1 == GROUND { 3 } else { 2 }, 0, 0.0, true, 0.0, 0);
                sky[i] = 0;
            }
        }
    }
    more(&mut cells, &mut sky);
    rig.key += 1;
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&cells, DIMS.0, DIMS.1, DIMS.2, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&sky);
        st.canopy.fill(0);
        st.glow.fill(0);
    }));
    drop((cells, sky));
    rig.r.force_look_for_test(crate::weather::noon(p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// The benches' stands: 149,387 on the ground, 90 % two-cell sprouts and 10 % 29-cell trees
/// with a canopy disc, 5 % emitting, each swaying, and the shapes they draw.
fn bench_stands() -> (ShapeLib, Vec<GpuInstance>) {
    use crate::wgpu_backend::life_feed::pack_disc;
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let sprout = lib.push(&[ShapeCell { offset: [0, 0, 0], tag: 0, material: 1, rank: 0 }, ShapeCell { offset: [0, 1, 0], tag: 0x10, material: 2, rank: 30000 }], 1, None).unwrap();
    let tree = {
        let mut v: Vec<ShapeCell> = (0..4).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0, material: 1, rank: (dy * 10000) as u16 }).collect();
        for dx in -2..=2 {
            for dz in -2..=2 {
                v.push(ShapeCell { offset: [dx, 4, dz], tag: 0x10, material: 2, rank: 50000 });
            }
        }
        lib.push(&v, 4, None).unwrap()
    };
    let stands = (0..STANDS)
        .map(|i| {
            let r = mix(i);
            let big = r % 10 == 0;
            let mut s = instance(i, if big { tree } else { sprout }, (r % DIMS.0, GROUND, (r >> 9) % DIMS.2));
            s.id = split_id(u64::from(i) + 1);
            s.bits |= (r >> 20) & 3;
            s.wind = [(r % DIMS.0) as f32, if big { 1.0 } else { 0.3 }, (r >> 24) as f32 / 64.0];
            s.emit = u32::from(r % 20 == 0) * (1 + (r >> 26) % 16);
            s.site = (r % DIMS.0) | ((r >> 9) % DIMS.2) << 16;
            if big {
                s.discs[0] = pack_disc(GROUND as u16 + 4, 512, 3, 9);
            }
            s
        })
        .collect();
    (lib, stands)
}

fn mix(i: u32) -> u32 {
    let x = (i ^ 0x5bd1_e995).wrapping_mul(0x9E37_79B1).rotate_left(13);
    x ^ x >> 15
}

/// RF-SWITCH: **today's plant pass** (the stamped list, without `FEED_LIFE`) on
/// [`life_timestamps`]' scene and view, for its old-against-new line: the same stands,
/// expanded once, stamped into the volume and listed as today's pack lists them, up to
/// today's cap (`MAX_PLANT_CELLS`, 262,144 of about 700,000 cells: what today's app draws of
/// a world this size), with PLANT-CULL's blocks. The median of `LIFE_BENCH_REPS` x 3 frames.
/// Lines start `life-bench:`.
#[test]
#[ignore = "a timing bench: run on the timing GPU alone"]
fn life_timestamps_stamped() {
    let reps: usize = std::env::var("LIFE_BENCH_REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let p = bench_params(false);
    let Some(mut rig) = rig_with_params(p.clone()) else { return };
    let (lib, stands) = bench_stands();
    let out = {
        let mut feed = LifeFeed::new(&rig.gpu, DIMS, true, &lib).unwrap();
        feed.upsert(&stands);
        let mut encoder = rig.gpu.encoder("stamped bench");
        feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
        rig.gpu.queue.submit([encoder.finish()]);
        feed.read(&rig.gpu).unwrap()
    };
    let total = out.cells.len();
    let take = total.min(crate::plants::MAX_PLANT_CELLS);
    // Each key a style slot (1..=254) in one of a few greens.
    let slot_of = |key: u32| (key % 254 + 1) as u8;
    let mut styles = vec![VoxelStyle::default(); 256];
    for (i, s) in styles.iter_mut().enumerate().skip(1) {
        let t = (i % 7) as f32 / 7.0;
        *s = VoxelStyle::new([0.3, 0.2, 0.1], [0.15 + 0.1 * t, 0.45 + 0.2 * t, 0.18], [0.6, 0.3, 0.5]);
    }
    let mut list = Vec::with_capacity(take);
    bench_ground(&mut rig, &p, |cells, _| {
        for (c, &key) in out.cells.iter().zip(&out.keys).take(take) {
            let (x, y, z) = (c[0] & 4095, (c[0] >> 12) & 1023, c[0] >> 22);
            let r6 = (c[3] >> 24) & 63;
            cells[VoxelStaging::index(DIMS.0, DIMS.1, x, y, z)] =
                VoxelTexel::pack_glyph(0, (r6 & 7) as u8, (r6 >> 3) as u8, 0.0, true, 1.0, slot_of(key));
            list.push([c[0], c[1], c[2], c[3] & !(63 << 24)]);
        }
    });
    // A cell's plant index is its slot (the expansion's): the records go by slot.
    let plants: Vec<crate::plants::PlantRec> =
        stands.iter().map(|s| crate::plants::PlantRec { x: s.wind[0], amp: s.wind[1], lag: s.wind[2] }).collect();
    rig.key += 1;
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.styles.copy_from_slice(&styles[..st.styles.len()]);
        if let Some(l) = st.plants {
            l.cells = list.clone();
            l.plants = plants.clone();
        }
    }));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    println!("life-bench: stamped: {take} of {total} cells listed (today's cap), device {}", rig.gpu.name);
    let mut core = rig.core();
    let view = bench_view();
    let look = CoreLook { life: true, water: false, ..Default::default() };
    let mut times: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
    for _ in 0..reps {
        for _ in 0..3 {
            let (_, t) = core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame");
            if let Some(t) = t {
                times.entry("today's plant pass 3840x2160 (stamped, CoreTimes::plants)").or_default().push(t.plants);
                times.entry("today's plant visibility pass (stamped)").or_default().push(t.plant_vis);
                times.entry("today's core frame 3840x2160 (stamped)").or_default().push(t.frame());
            }
        }
        rig.no_errors();
    }
    let drew = core.life.last_draws;
    println!("life-bench: stamped draws: {} cells, {} laps, {} instances drawn", drew.plant_cells, drew.plant_laps, drew.plant_instances);
    for (k, v) in times {
        println!("life-bench: {k}: {:.3} ms (median of {})", median(v.clone()), v.len());
    }
}

// Independent plant-pass checks use geometric ownership and paired frames, without a
// golden screenshot or an expectation copied from the current renderer's colours.
pub(super) fn rf_life_test_draw(
    rig: &Rig,
    at: (u32, u32, u32),
    slot: u32,
) -> (LifeFeed, crate::wgpu_backend::life_feed::LifeDraw) {
    let mut lib = ShapeLib::new(KeyLayout {
        materials: 8,
        bands: 4,
        wilt_levels: 5,
        warm: 7,
        lip_material: 6,
    });
    let shape = lib
        .push(
            &[ShapeCell {
                offset: [0, 0, 0],
                tag: 0x10,
                material: 2,
                rank: 0,
            }],
            0,
            None,
        )
        .unwrap();
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.upsert(&[instance(slot, shape, at)]);
    let mut enc = rig.gpu.encoder("independent plant render setup");
    feed.record_expand(&rig.gpu, &mut enc, None).unwrap();
    rig.gpu.queue.submit([enc.finish()]);
    let out = feed.read(&rig.gpu).unwrap();
    assert_eq!(out.cells.len(), 1);
    feed.colour_rows(&[(
        out.keys[0],
        VoxelStyle::new([0.2, 0.7, 0.15], [0.2, 0.7, 0.15], [0.2, 0.7, 0.15]),
    )]);
    let mut enc = rig.gpu.encoder("independent plant render setup");
    feed.record_expand(&rig.gpu, &mut enc, None).unwrap();
    let draw = feed
        .record_draw(
            &rig.gpu,
            &mut enc,
            30.0,
            &LifeWind {
                breeze: crate::plants::Breeze {
                    period_s: 0.0,
                    ..Default::default()
                },
                seconds: 0.0,
                rain: [0.0; 3],
            },
            &[1.0],
        )
        .unwrap();
    rig.gpu.queue.submit([enc.finish()]);
    (feed, draw)
}

#[test]
fn rf_life_wet_pick_names_its_stand() {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion {
            feed_life: true,
            supersample: 2,
            ..Default::default()
        }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p) else {
        return;
    };
    println!("rf_life: GPU executing wet plant pass and pick reference");
    let at = (20, 3, 12);
    let mut scene = Scene::empty().floor();
    scene.cells[idx(at.0, at.1, at.2)] = VoxelTexel::pack(0, 2, 1.0, false, 0.0, 1);
    rig.load(&scene);
    let mut core = rig.core();
    assert!(core.feeds_life());
    let (_feed, draw) = rf_life_test_draw(&rig, at, 37);
    core.set_life_draw(Some(draw));
    let view = CoreCamera::orthographic([20.5, 3.5, 12.5], 0.0, 90.0, 10.0).view(PIC);
    // With life off FEED_LIFE's walk must pass this wet plant cell. This distinguishes
    // drawing the instance from merely seeing the old volume's wet plant texel.
    let hidden = rig.shot(
        &mut core,
        &view,
        CoreLook {
            life: false,
            water: false,
            ..plain()
        },
    );
    let drawn = rig.shot(
        &mut core,
        &view,
        CoreLook {
            life: true,
            water: false,
            ..plain()
        },
    );
    let mut found = 0;
    for (i, surface) in drawn.surface.iter().copied().enumerate() {
        if kind(surface) != 2 {
            continue;
        }
        found += 1;
        assert_eq!(plant_pick_slot(surface), Some(37), "wet pixel {i}");
        assert_eq!(
            (
                surface[0] & 4095,
                (surface[0] >> 12) & 511,
                surface[0] >> 21
            ),
            at
        );
        assert_ne!(
            plant_pick_slot(hidden.surface[i]),
            Some(37),
            "wet plant pick came from the pass"
        );
    }
    assert!(found >= 4, "wet plant pass covers pixels: {found}");
    rig.no_errors();
}

#[test]
fn rf_life_disabled_feed_preserves_stamped_pass() {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion {
            feed_life: false,
            supersample: 2,
            ..Default::default()
        }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p) else {
        return;
    };
    println!("rf_life: GPU executing FEED_LIFE-off isolation");
    let mut scene = Scene::empty().floor();
    for x in 16..19 {
        for z in 10..13 {
            scene.part(x, 3, z, 2);
        }
    }
    rig.load(&scene);
    rig.key += 1;
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        let list = st.plants.expect("legacy plant list");
        list.cells = (16..19)
            .flat_map(|x| {
                (10..13).map(move |z| {
                    crate::plants::pack_cell([x, 3, z], 0, 0.0, false, crate::plants::SETTLED, 0)
                })
            })
            .collect();
        list.plants = vec![crate::plants::PlantRec::default()];
    }));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
    let mut core = rig.core();
    assert!(!core.feeds_life());
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 20.0).view(PIC);
    let look = CoreLook {
        life: true,
        water: false,
        ..plain()
    };
    let before = rig.shot(&mut core, &view, look);
    assert!(
        before.surface.iter().any(|&s| kind(s) == 2),
        "stamped baseline shows plants"
    );
    // Deliberately contradictory input elsewhere must be completely inert when the
    // specialization is off, including the surface/pick words.
    let (_feed, draw) = rf_life_test_draw(&rig, (25, 3, 15), 73);
    core.set_life_draw(Some(draw));
    let after = rig.shot(&mut core, &view, look);
    assert_eq!(before.surface, after.surface);
    assert_eq!(before.rgba, after.rgba);
    core.set_life_draw(None);
    let cleared = rig.shot(&mut core, &view, look);
    assert_eq!(before.surface, cleared.surface);
    assert_eq!(before.rgba, cleared.rgba);
    rig.no_errors();
}

/// RF-PLANT-COST: the plant pass's parts (`CoreTimes::plant_*`) into `times` under `name`.
fn plant_split(times: &mut std::collections::BTreeMap<String, Vec<f64>>, name: &str, t: &crate::wgpu_backend::render_core::CoreTimes) {
    for (part, ms) in [
        ("cull", t.plant_cull),
        ("visibility (no cull)", t.plant_vis - t.plant_cull),
        ("shade plan", t.plant_plan),
        ("shade jobs (texels lit: sun, AO, sky)", t.plant_jobs),
        ("full-screen shade", t.plant_shade),
    ] {
        times.entry(format!("{name}: plant pass / {part}")).or_default().push(ms);
    }
}

/// RF-PLANT-COST: one counted frame of `look`: the plant cells drawn (the GPU cull's list, or
/// the stamped pass's instances), the visibility fragments, the shade's pixels, distinct
/// texels and sun queries. Lines start `sun-bench:`. `LIFE_BENCH_COUNTS=0` skips it (a
/// counted 4K forest frame takes tens of seconds: every visibility fragment counts atomically).
fn plant_work(gpu: &Gpu, core: &mut RenderCore, r: &VoxelRenderer, view: &CoreView, look: CoreLook, name: &str) {
    if std::env::var("LIFE_BENCH_COUNTS").is_ok_and(|v| v == "0") {
        return;
    }
    core.set_counting(gpu, true);
    let _ = core.render(gpu, r, view, look, SIZE).expect("counted frame");
    let w = core.work_counts(gpu).expect("work counts");
    let drawn = core.life.culled_cells(gpu).unwrap_or(core.life.last_draws.plant_instances);
    core.set_counting(gpu, false);
    println!(
        "sun-bench: {name}: counts: {drawn} cells drawn ({} laps), {} vis fragments ({} written), {} plant pixels, {} samples ({} hidden), {} texels lit, {} sun queries, {} pixels shown",
        w.life.plant_laps, w.plant_frags, w.plant_written, w.plant_pixels, w.plant_samples, w.plant_hidden, w.plant_texels, w.plant_suns, w.plant_shown
    );
}

/// RF-SWITCH 4a: **the app's frame under the render feed's sun against today's**, at World 5's
/// scale on [`life_timestamps`]' scene and view, 3840 x 2160, the app's primary (the mesh at
/// 4x): (1) the feed: `FEED_LIFE`, every expanded cell's part in the volume (as the compose
/// writes them), meshes from the terrain alone (the encoder's classes), the sun
/// [`SunPath::HardwarePlantMarch`]; the same scene with [`SunPath::Hardware`] beside it (no
/// stop geometry: plants cast no shadow, the floor of the cost); (2) today: the stamped list
/// at today's cap, those cells in the volume, meshes classed from the texels (the plants'
/// stop geometry in them), [`SunPath::Hardware`]. The median of `LIFE_BENCH_REPS` (default 5)
/// x 3 frames of each: the core frame, the primary's shade, and the plant pass. Lines start
/// `sun-bench:`. Needs the `rtx` feature and ray queries:
/// `cargo nextest run -p cubarium-gpu --lib --features rtx --run-ignored only --no-capture -E 'test(mesh_sun_timestamps)'`.
#[cfg(feature = "rtx")]
#[test]
#[ignore = "a timing bench: run on the timing GPU alone"]
fn mesh_sun_timestamps() {
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;
    use crate::wgpu_backend::render_core::{MESH_4X, SunPath};
    let reps: usize = std::env::var("LIFE_BENCH_REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let (lib, stands) = bench_stands();
    let mut times: std::collections::BTreeMap<String, Vec<f64>> = Default::default();
    for feed_life in [true, false] {
        crate::wgpu_backend::allow_ray_queries(true);
        let p = bench_params(feed_life);
        let rig = rig_with_params(p.clone());
        crate::wgpu_backend::allow_ray_queries(false);
        let Some(mut rig) = rig else { return };
        if !rig.gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return;
        }
        let gpu_name = rig.gpu.name.clone();
        let mut feed = LifeFeed::new(&rig.gpu, DIMS, true, &lib).unwrap();
        feed.upsert(&stands);
        let mut encoder = rig.gpu.encoder("sun bench");
        feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
        rig.gpu.queue.submit([encoder.finish()]);
        let out = feed.read(&rig.gpu).unwrap();
        let keys: std::collections::BTreeSet<u32> = out.keys.iter().copied().collect();
        // Today's arm lists (and stamps) up to today's cap; the feed's stamps every cell.
        let take = if feed_life { out.cells.len() } else { out.cells.len().min(crate::plants::MAX_PLANT_CELLS) };
        let mut terrain = Vec::new();
        let mut list = Vec::with_capacity(take);
        let mut cells_for_meshes = Vec::new();
        bench_ground(&mut rig, &p, |cells, _| {
            if feed_life {
                terrain = cells.to_vec();
            }
            for (c, &key) in out.cells.iter().zip(&out.keys).take(take) {
                let (x, y, z) = (c[0] & 4095, (c[0] >> 12) & 1023, c[0] >> 22);
                let r6 = (c[3] >> 24) & 63;
                cells[VoxelStaging::index(DIMS.0, DIMS.1, x, y, z)] = VoxelTexel::pack_glyph(0, (r6 & 7) as u8, (r6 >> 3) as u8, 0.0, true, 1.0, (key % 254 + 1) as u8);
                list.push([c[0], c[1], c[2], c[3] & !(63 << 24)]);
            }
            if !feed_life {
                cells_for_meshes = cells.to_vec();
            }
        });
        if feed_life {
            cells_for_meshes = terrain;
        } else {
            let plants: Vec<crate::plants::PlantRec> = stands.iter().map(|s| crate::plants::PlantRec { x: s.wind[0], amp: s.wind[1], lag: s.wind[2] }).collect();
            rig.key += 1;
            assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
                if let Some(l) = st.plants {
                    l.cells = list.clone();
                    l.plants = plants.clone();
                }
            }));
            rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
        }
        drop(list);
        let mut core = rig.core();
        if feed_life {
            let green = VoxelStyle::new([0.3, 0.2, 0.1], [0.2, 0.5, 0.2], [0.6, 0.3, 0.5]);
            feed.colour_rows(&keys.iter().map(|&k| (k, green)).collect::<Vec<_>>());
            let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: 12.0, rain: [0.0; 3] };
            let mut encoder = rig.gpu.encoder("sun bench");
            feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
            let draw = feed.record_draw(&rig.gpu, &mut encoder, 30.0, &wind, &[1.0; 20]).unwrap();
            rig.gpu.queue.submit([encoder.finish()]);
            core.set_life_draw(Some(draw));
        }
        core.sync_meshes(&rig.gpu, &rig.r, &cells_for_meshes).expect("the meshes");
        drop(cells_for_meshes);
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        // RF-PLANT-COST: room 1 is the split shade's job room before it (one job a pixel).
        let arms: &[(SunPath, &str, Option<u64>)] = if feed_life {
            &[
                (SunPath::HardwarePlantMarch, "feed, HardwarePlantMarch, room 1 (before RF-PLANT-COST)", Some(1)),
                (SunPath::HardwarePlantMarch, "feed, HardwarePlantMarch, room 4 (before RF-VRAM)", Some(4)),
                (SunPath::HardwarePlantMarch, "feed, HardwarePlantMarch (the switch)", None),
                (SunPath::Hardware, "feed, Hardware (no plant shadows: the floor)", None),
            ]
        } else {
            &[(SunPath::Hardware, "today, stamped list, Hardware, room 1 (main)", Some(1)), (SunPath::Hardware, "today, stamped list, Hardware", None)]
        };
        println!("sun-bench: {} of {} cells drawn, device {gpu_name}", take, out.cells.len());
        // RF-PLANT-COST: `SUN_BENCH_STILLS=<dir>`: the switch's picture before and after, in the
        // bench's view and near over the forest, and how many pixels differ.
        let stills = std::env::var("SUN_BENCH_STILLS").ok().map(std::path::PathBuf::from).filter(|_| feed_life);
        for (view_name, view) in bench_views() {
            let mut before: Option<Vec<u8>> = None;
            for &(sun, arm, room) in arms {
                core.set_plant_job_room(room);
                let name = &match view_name {
                    None => arm.to_owned(),
                    Some(v) => format!("{arm} @ {v}"),
                };
                let look = CoreLook { primary: MESH_4X, sun, life: true, water: false, ..Default::default() };
                if let Some(dir) = stills.as_ref().filter(|_| sun == SunPath::HardwarePlantMarch && view_name.is_none_or(|v| v.starts_with("near"))) {
                    std::fs::create_dir_all(dir).unwrap();
                    for _ in 0..3 {
                        let _ = core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame");
                    }
                    let (rgba, _) = core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame");
                    let file = format!("{}-{}.png", if room.is_some() { "before" } else { "after" }, view_name.map_or("bench-view", |_| "near-forest"));
                    crate::target::write_png(&dir.join(&file), SIZE.0, SIZE.1, &rgba).unwrap();
                    println!("sun-bench: still {}", dir.join(&file).display());
                    match &before {
                        None => before = Some(rgba),
                        Some(b) => {
                            let px = |v: &[u8]| v.chunks(4).map(|p| [p[0], p[1], p[2]]).collect::<Vec<_>>();
                            let (pb, pa) = (px(b), px(&rgba));
                            let diff = pb.iter().zip(&pa).map(|(x, y)| (0..3).map(|k| x[k].abs_diff(y[k])).max().unwrap()).collect::<Vec<u8>>();
                            let n = |t: u8| diff.iter().filter(|&&d| d > t).count();
                            println!(
                                "sun-bench: stills {}: {} pixels differ, {} by more than 2 levels, max {} levels",
                                view_name.unwrap_or("bench view"),
                                n(0),
                                n(2),
                                diff.iter().max().unwrap()
                            );
                        }
                    }
                }
                // Warm: the structures built, the pipelines bound.
                for _ in 0..3 {
                    let _ = core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame");
                }
                assert!(core.hardware_sun_drawn(), "{name}: the frame traced its sun");
                for _ in 0..reps {
                    for _ in 0..3 {
                        let (_, t) = core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame");
                        if let Some(t) = t {
                            times.entry(format!("{name}: core frame 3840x2160")).or_default().push(t.frame());
                            times.entry(format!("{name}: mesh shade (CoreTimes::shade)")).or_default().push(t.shade);
                            times.entry(format!("{name}: extra pass")).or_default().push(t.extra);
                            times.entry(format!("{name}: plant pass")).or_default().push(t.plants);
                            plant_split(&mut times, name, &t);
                        }
                    }
                }
                let culled = core.life.culled_cells(&rig.gpu);
                println!("sun-bench: {name}: {} cells drawn", culled.unwrap_or(core.life.last_draws.plant_instances));
                plant_work(&rig.gpu, &mut core, &rig.r, &view, look, name);
            }
        }
        core.set_plant_job_room(None);
        rig.no_errors();
    }
    for (k, v) in times {
        println!("sun-bench: {k}: {:.3} ms (median of {})", median(v.clone()), v.len());
    }
}

/// A queued replacement cannot change a submitted pick or an old front's light.
#[test]
fn plant_light_pages_and_pick_slots_publish_with_the_same_dense_revision() {
    use crate::wgpu_backend::life_feed::PlantOccupancy;
    use crate::wgpu_backend::world_feed::WorldFeed;
    let Some(rig) = rig() else { return };
    let gpu = &rig.gpu;
    let dims = (W,H,D);
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let stem = lib.push(&[ShapeCell { offset: [0;3], tag: 0, material: 1, rank: 0 }], 1, None).unwrap();
    let world = WorldFeed::new(gpu, dims, false, &[]).unwrap();
    let mut feed = LifeFeed::new(gpu, dims, false, &lib).unwrap();
    let mut pages = PlantOccupancy::new(gpu, dims);
    let mut publish = |feed: &mut LifeFeed| {
        let mut enc = gpu.encoder("publish matched plant front");
        feed.record_expand(gpu, &mut enc, None).unwrap();
        feed.record_plant_bytes(gpu, &mut enc).unwrap();
        pages.record(gpu, &mut enc, feed, world.marks()).unwrap();
        gpu.queue.submit([enc.finish()]);
        let words = read_raw(gpu, pages.texture(), 8);
        let word = |i: u32| u32::from_le_bytes(words[8*i as usize..8*i as usize+4].try_into().unwrap());
        let present = |x: u32| {
            let directory = word(crate::voxel::brick_of(W,H,x,3,4));
            let base = directory & !511;
            base != 0 && word(base + (x & 7) + 3*8 + 4*64) & (1<<30) != 0
        };
        ([3,12,30,38].map(present),feed.out().picks)
    };
    let a = instance(1,stem,(3,3,4));
    let b = instance(2,stem,(12,3,4));
    feed.upsert(&[a,b]);
    let (old,pick) = publish(&mut feed);
    assert_eq!(old,[true,true,false,false]);
    feed.set_revision_budget(1);
    feed.upsert(&[GpuInstance { anchor: pack_anchor(30,3,4), id: split_id(80), ..a },
                  GpuInstance { anchor: pack_anchor(38,3,4), ..b }]);
    let (building,old_map) = publish(&mut feed);
    assert_eq!(building,old);
    assert_eq!(old_map.stand(1),Some(a.stand_id()));
    // FRAME-TAILS: the second batch plans the last slot; the publish is the next frame's.
    let (planned,planned_map) = publish(&mut feed);
    assert_eq!(planned,old);
    assert_eq!(planned_map.stand(1),Some(a.stand_id()));
    feed.remove(&[2]);
    let (moved,new_map) = publish(&mut feed);
    assert_eq!(moved,[false,false,true,true]);
    assert_eq!(new_map.stand(1),Some(80));
    assert_eq!(new_map.stand(2),Some(b.stand_id()));
    let (removed,latest) = publish(&mut feed);
    assert_eq!(removed,[false,false,true,false]);
    assert_eq!(latest.stand(2),None);
    assert_eq!(pick.stand(1),Some(a.stand_id()));
    rig.no_errors();
}

/// PIC-SHAPES: a library sent in three parts (first whole, then a small shape appended into
/// the buffer's room, then two big shapes past the room, laid out afresh) expands exactly as
/// the same library sent whole: every shape's cells reach the GPU where its head says.
#[test]
fn a_library_grown_in_place_and_past_its_room_expands_as_one_sent_whole() {
    let Some(rig) = rig() else { return };
    let gpu = &rig.gpu;
    let keys = KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 };
    // A 30 x 10 x 30 block: 9000 cells, so two of them pass the first room (16384 cells).
    let block: Vec<ShapeCell> = (-15..15)
        .flat_map(|dx| (0..10).flat_map(move |dy| (-15..15).map(move |dz| ShapeCell { offset: [dx, dy, dz], tag: 0x10, material: 2, rank: 0 })))
        .collect();
    let mut lib = ShapeLib::new(keys);
    let short = lib.push(&shape(2), 2, None).unwrap();
    let first = lib.clone();
    let tall = lib.push(&shape(5), 5, None).unwrap();
    let second = lib.clone();
    let big_a = lib.push(&block, 9, None).unwrap();
    let big_b = lib.push(&block[..8000], 9, None).unwrap();
    // The copies taken before are unchanged by what was pushed after them.
    assert_eq!((first.len(), second.len()), (1, 2));
    let records = [instance(1, short, (2, 0, 2)), instance(2, tall, (10, 0, 10)), instance(3, big_a, (20, 0, 40)), instance(4, big_b, (49, 0, 10))];
    let expand = |f: &mut LifeFeed| {
        f.upsert(&records);
        let mut e = gpu.encoder("grown library");
        f.record_expand(gpu, &mut e, None).unwrap();
        gpu.queue.submit([e.finish()]);
        f.read(gpu).unwrap()
    };
    let mut grown = LifeFeed::new(gpu, (64, 32, 64), true, &first).unwrap();
    grown.set_shapes(gpu, &second).unwrap();
    grown.set_shapes(gpu, &lib).unwrap();
    let mut whole = LifeFeed::new(gpu, (64, 32, 64), true, &lib).unwrap();
    // A brick's bin entries are appended by an atomic (`life_expand.wgsl`'s `gather_page`), so
    // their order within the brick is not fixed (`life_bins.rs`: "RF-LIFE's order within a
    // brick is not fixed"); it differs between two feeds given the same library. Compare each
    // brick's entries as a set; everything else exactly.
    let in_brick_order = |mut r: crate::wgpu_backend::life_feed::LifeRead| {
        for w in r.bin_offsets.windows(2) {
            r.bin_cells[w[0] as usize..w[1] as usize].sort_unstable();
        }
        r
    };
    let (a, b) = (in_brick_order(expand(&mut grown)), in_brick_order(expand(&mut whole)));
    assert_eq!(a.cells.len(), 11 + 14 + 9000 + 8000, "every shape's cells expanded");
    assert_eq!(a, b);
    rig.no_errors();
}
