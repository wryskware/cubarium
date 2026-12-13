//! TRACED-PACE (independent pass): the traced sun's acceleration structures follow the world
//! at a cost proportional to what changed, never starve a change, hold exactly the live
//! instances, and come back to the same shadows after tracing is turned off and on.
//!
//! The owner's requirement (2026-12-05): the picture thread does work proportional to what
//! changed; assets stay resident on the GPU and are updated in place. Read here as:
//! - an unchanged world rebuilds no structure (no BLAS, no TLAS slot) at the next picture, nor
//!   does a remesh that changed no faces;
//! - an edit inside one chunk rebuilds its terrain group's BLAS alone and writes only its slots;
//! - a change over more chunks than a picture may build ([`FRAME_BLAS`]) is spread over
//!   pictures, each bounded, and every changed chunk is traced within a few pictures even
//!   while other chunks keep changing (nothing starved);
//! - after adds and removes the structures hold what a from-scratch build of the final world
//!   holds (instance count and traced picture), with no shadow of a removed block left;
//! - off (the stop faces untraced) and on again ends in a fresh build's shadows, an edit made
//!   while off included.
//!
//! Oracles: the march (RTX-APP's reference, on a fresh core: a march frame drops the traced
//! core's structures, so it is never drawn on the core under test) within the 10 pixels the
//! other hardware sun tests allow, and a fresh core's whole build of the final world. Run with
//! `cargo nextest run -p cubarium-gpu --lib --features rtx -E 'test(traced_pace_indep)'`.
#![forbid(unsafe_code)]

mod terrain_seam;

use super::*;
use crate::wgpu_backend::mesh_core::rtx::{FRAME_BLAS, MeshSun, RtxBuild, RtxMode};

/// The modes these tests draw: the full query (stop faces traced) and the plant march.
const FOUR: RtxMode = RtxMode { sun: MeshSun::Hardware, multisampled: true };
const FOUR_PLANT: RtxMode = RtxMode { sun: MeshSun::HardwarePlantMarch, multisampled: true };

/// A device with ray queries, or `None` (skipped).
fn ray_gpu() -> Option<Gpu> {
    allow_ray_queries(true);
    let opened = Gpu::open();
    allow_ray_queries(false);
    let gpu = match opened {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    if !gpu.ray_queries() {
        eprintln!("skipped: the device has no ray queries");
        return None;
    }
    Some(gpu)
}

/// A core on `rig` with the hardware sun for `modes`, its first build whole in one picture.
fn traced_core(rig: &Rig, modes: &[RtxMode]) -> RenderCore {
    let mut core = rig.core();
    let pipes = RtxPipelines::build_for(&rig.gpu, core.mesh_pipelines(), modes).expect("hardware sun pipelines");
    core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
    core.set_hardware_sun_first_build(0);
    core
}

/// The march's picture of `scene` on a fresh core (the reference).
fn march(rig: &Rig, scene: &Scene, view: &CoreView) -> Shot {
    let mut core = rig.core();
    mesh_shot(rig, &mut core, scene, view, mesh(SunPath::March))
}

/// A fresh core's whole build of `scene` under `look`: its picture and its build.
fn fresh(rig: &Rig, scene: &Scene, view: &CoreView, look: CoreLook, modes: &[RtxMode]) -> (Shot, RtxBuild) {
    let mut core = traced_core(rig, modes);
    let shot = mesh_shot(rig, &mut core, scene, view, look);
    assert!(core.hardware_sun_drawn(), "the fresh core's frame did not trace");
    (shot, core.hardware_sun_build().expect("a build"))
}

/// The last picture's structure sync of `core`.
fn last(core: &RenderCore) -> RtxBuild {
    core.hardware_sun_build().expect("a hardware sun build")
}

/// Nothing rebuilt: no BLAS of either geometry, no TLAS slot, no new TLAS.
fn idle(b: &RtxBuild) -> bool {
    !b.built && b.blas == 0 && b.stop_blas == 0 && b.slots_written == 0 && !b.tlas_recreated
}

/// **An unchanged world rebuilds nothing, and an edit in one chunk rebuilds that chunk
/// alone.** The stoppers' world, traced (full query). Three more pictures of it, from two
/// views, rebuild no structure. A remesh over a tile whose cells did not change rebuilds none
/// either (work follows what changed, not what was looked at). Then one terrain cell dug from
/// the pillar at (6, 2..6, 14), three cells or more from any stop cell and from every chunk
/// border: the next picture makes one terrain BLAS and no stop BLAS, writes at most both
/// geometries' slots of that group's lap copies (`2 x lap pairs`) and fewer slots than the
/// TLAS holds (a whole rewrite writes every one), keeps the instance count, and traces the
/// march's picture. Rejects a sync that rebuilds the TLAS or a BLAS every picture, one keyed
/// on a remesh rather than on changed faces, and a chunk edit that rewrites every slot.
#[test]
fn traced_pace_indep_unchanged_pictures_rebuild_nothing_and_one_dig_rebuilds_one_group() {
    let scene = stoppers();
    let Some(gpu) = ray_gpu() else { return };
    let mut rig = leafy_rig(gpu);
    load_leafy(&mut rig, &scene);
    let mut core = traced_core(&rig, &[FOUR]);
    let all = views();
    let look = mesh(SunPath::Hardware);
    let _ = mesh_shot(&rig, &mut core, &scene, &all[0].1, look);
    let first = last(&core);
    assert!(core.hardware_sun_drawn() && first.built && first.blas >= 2, "the first picture built the structures ({first:?})");

    for (n, (what, view)) in [&all[0], &all[1], &all[0]].into_iter().enumerate() {
        let _ = mesh_shot(&rig, &mut core, &scene, view, look);
        let b = last(&core);
        assert!(core.hardware_sun_drawn(), "unchanged picture {n} ({what}) did not trace");
        assert!(idle(&b), "unchanged picture {n} ({what}) rebuilt structures: {b:?}");
        assert_eq!(b.instances, first.instances, "unchanged picture {n}: the instances changed");
    }

    // A tile over the canopy marked stale with its cells unchanged: remeshed, nothing rebuilt.
    core.update_tiles(&rig.gpu, &[TileBox { x: 18..23, z: 9..14 }]).unwrap();
    let _ = mesh_shot(&rig, &mut core, &scene, &all[0].1, look);
    let b = last(&core);
    assert!(idle(&b), "a remesh that changed no faces rebuilt structures: {b:?}");

    // One terrain cell dug in chunk (0, 0, 0).
    let mut dug = scene.clone();
    dug.cells[idx(6, 5, 14)] = VoxelTexel::default();
    dug.sky[idx(6, 5, 14)] = 255;
    load_leafy(&mut rig, &dug);
    core.update_tiles(&rig.gpu, &[TileBox { x: 6..7, z: 14..15 }]).unwrap();
    let view = &all[0].1;
    let hw = mesh_shot(&rig, &mut core, &dug, view, look);
    let b = last(&core);
    let width = rig.r.params().width as f32;
    let reach = crate::wgpu_backend::mesh_core::rtx::REACH.max(rig.r.params().reflect_cells as f32);
    let pairs = 2 * (reach / width).ceil() as usize + 1;
    assert!(core.hardware_sun_drawn(), "the picture after the dig did not trace");
    assert_eq!((b.blas, b.stop_blas), (1, 0), "one dug terrain cell: one terrain BLAS, no stop BLAS ({b:?})");
    assert!(b.slots_written <= 2 * pairs, "one chunk's edit wrote {} slots, over its {pairs} lap pairs' two geometries ({b:?})", b.slots_written);
    assert!(b.slots_written < b.instances, "one chunk's edit wrote as many slots as a whole rewrite ({b:?})");
    assert_eq!(b.instances, first.instances, "the dug chunk keeps its terrain: the instances changed ({b:?})");
    let d = differing(&hw, &march(&rig, &dug, view));
    assert!(d <= 10, "after the dig the traced picture differs from the march at {d} pixels");
    rig.no_errors();
}

/// A floating 3 x 3 slab of rock at height `y` from (x, z).
fn slab(s: &mut Scene, x: u32, y: u32, z: u32) {
    for dx in 0..3 {
        for dz in 0..3 {
            s.solid(x + dx, y, z + dz, 2);
        }
    }
}

/// **Adds and removes leave exactly the live instances, and no shadow of what went.** The
/// stoppers' world; slabs float in the upper chunk layer (y 16..24). Each shares a terrain
/// group with the floor. Repeat on a world without the floor to give each slab its own
/// instances to add and free. Sequence: slab A added (chunk x 1, upper layer, z 0); A removed (a
/// picture with nothing added, so no add reuses its freed slots); slab B added elsewhere
/// (chunk x 2, z 0); A back; A removed with B kept; B removed and A added in the same picture
/// (the add takes the slots the removal frees). After each
/// picture the instance count equals a fresh core's whole build of the same world, and over
/// seven views the traced pictures are the fresh build's (at most 2 pixels apart a view) and
/// the march's (10). A's shadow is in view (the fixture: the march darkens 20 pixels or more
/// of the same surfaces with A than without). Rejects a freed slot left holding the removed
/// chunk (its shadow stays), an add that never finds a slot, and a count that drifts from the
/// instances actually written.
#[test]
fn traced_pace_indep_adds_and_removes_hold_exactly_the_live_instances() {
    let base = stoppers();
    let Some(gpu) = ray_gpu() else { return };
    let mut rig = leafy_rig(gpu);
    load_leafy(&mut rig, &base);
    let mut core = traced_core(&rig, &[FOUR]);
    let look = mesh(SunPath::Hardware);
    let mut all: Vec<CoreView> = views().into_iter().map(|(_, v)| v).collect();
    all.push(CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 20.0).view(PIC));
    all.push(CoreCamera::perspective([21.0, 2.0, 6.0], 200.0, 20.0, 40.0, 20.0).view(PIC));
    let _ = mesh_shot(&rig, &mut core, &base, &all[0], look);
    let start = last(&core);

    let (a, b) = ((20, 18, 4), (34, 20, 2));
    let with = |base: &Scene, slabs: &[(u32, u32, u32)]| {
        let mut s = base.clone();
        for &(x, y, z) in slabs {
            slab(&mut s, x, y, z);
        }
        s
    };
    let tiles = [TileBox { x: a.0..a.0 + 3, z: a.2..a.2 + 3 }, TileBox { x: b.0..b.0 + 3, z: b.2..b.2 + 3 }];
    let marches = |rig: &Rig, scene: &Scene| {
        let mut m = rig.core();
        all.iter().map(|v| mesh_shot(rig, &mut m, scene, v, mesh(SunPath::March))).collect::<Vec<_>>()
    };
    // The fixture: A's shadow (the same surface, darker) is plain to see in the views.
    // (The march reads the renderer's volume: each world is loaded before its pictures.)
    load_leafy(&mut rig, &with(&base, &[a]));
    let shaded = marches(&rig, &with(&base, &[a]));
    load_leafy(&mut rig, &base);
    let lit = marches(&rig, &base);
    let shadows: usize = lit.iter().zip(&shaded).map(|(l, s)| {
        (0..l.surface.len()).filter(|&p| l.surface[p] == s.surface[p] && step(&l.rgba, &s.rgba, p) > 4).count()
    }).sum();
    assert!(shadows >= 20, "fixture: slab A's shadow darkens only {shadows} pixels of the march's pictures");

    let steps = |base: &Scene| [("A added", with(base, &[a])), ("A removed", base.clone()), ("B added", with(base, &[b])),
        ("A back", with(base, &[a, b])), ("A removed, B kept", with(base, &[b])), ("B removed, A added", with(base, &[a]))];
    let mut counts = vec![start.instances];
    for (what, scene) in steps(&base) {
        load_leafy(&mut rig, &scene);
        core.update_tiles(&rig.gpu, &tiles).unwrap();
        let mut kept = Vec::new();
        for (n, v) in all.iter().enumerate() {
            kept.push(mesh_shot(&rig, &mut core, &scene, v, look));
            assert!(core.hardware_sun_drawn(), "{what}: view {n} did not trace");
            if n == 0 {
                let got = last(&core);
                assert_eq!(got.deferred, 0, "{what}: two chunks' change was deferred ({got:?})");
                counts.push(got.instances);
                assert_eq!(got.instances, start.instances, "{what}: a slab sharing the floor group changed the instance count");
            }
        }
        let mut fresh_core = traced_core(&rig, &[FOUR]);
        let mut whole = None;
        let march_pics = marches(&rig, &scene);
        for (n, (v, (hw, m))) in all.iter().zip(kept.iter().zip(&march_pics)).enumerate() {
            let f = mesh_shot(&rig, &mut fresh_core, &scene, v, look);
            whole.get_or_insert_with(|| last(&fresh_core));
            let d = differing(hw, &f);
            assert!(d <= 2, "{what}: view {n}: the kept structures' picture differs from a fresh build's at {d} pixels");
            let dm = differing(hw, m);
            assert!(dm <= 10, "{what}: view {n}: the kept structures' picture differs from the march at {dm} pixels");
        }
        let whole = whole.expect("a fresh build");
        assert_eq!(*counts.last().unwrap(), whole.instances, "{what}: the kept TLAS holds {} instances, a fresh build {}", counts.last().unwrap(), whole.instances);
    }
    // No floor: A and B occupy two otherwise empty terrain groups. Keep one independent
    // stop BLAS alive throughout, including while the last terrain instance disappears.
    let mut bare = Scene::empty();
    stamp(&mut bare, 30, 2, 8, PART_TRUNK, 0, 0.0);
    load_leafy(&mut rig, &bare);
    core.update_tiles(&rig.gpu, &[TileBox { x: 0..W, z: 0..D }]).unwrap();
    let _ = mesh_shot(&rig, &mut core, &bare, &all[0], look);
    let mut counts = vec![last(&core).instances];
    let mut reference_core = traced_core(&rig, &[FOUR]);
    for (what, scene) in steps(&bare) {
        load_leafy(&mut rig, &scene);
        core.update_tiles(&rig.gpu, &tiles).unwrap();
        let pic = mesh_shot(&rig, &mut core, &scene, &all[0], look);
        reference_core.reset_hardware_sun();
        reference_core.update_tiles(&rig.gpu, &tiles).unwrap();
        let reference = mesh_shot(&rig, &mut reference_core, &scene, &all[0], look);
        assert!(core.hardware_sun_drawn() && reference_core.hardware_sun_drawn(), "{what}: both builds traced");
        let whole = last(&reference_core);
        let got = last(&core);
        assert_eq!(got.instances, whole.instances, "{what}: bare terrain, kept TLAS vs fresh build");
        assert!(differing(&pic, &reference) <= 2, "{what}: bare terrain, kept picture vs fresh build");
        counts.push(got.instances);
    }
    assert_eq!(counts[6], counts[1], "B removed and A added restores A's instances");
    assert!(counts[1] > counts[0] && counts[2] == counts[0] && counts[3] > counts[2] && counts[4] > counts[3] && counts[5] < counts[4],
        "fixture: the slabs' instances do not follow the adds and removes ({counts:?})");
    rig.no_errors();
}

/// **Off and on again ends in the same shadows.** The stoppers' world under the full query
/// (stop faces traced), then the plant march with the plants' hardware shade off (no pass
/// traces the stop faces, so the structures need not hold them), then the full query again:
/// the picture is the first one. Then off again, the stamped cells edited while off (a
/// canopy cell gone, a trunk cell added, the sprout turned to a log), on again: the picture is
/// a fresh build's of the edited world (2 pixels) and the march's (10). A further unchanged
/// picture rebuilds nothing. Rejects stop faces dropped while off and never made again, an
/// edit made while off lost to the stop faces, and a mode switch that churns every picture.
#[test]
fn traced_pace_indep_tracing_off_and_on_again_ends_in_the_same_shadows() {
    let a = stoppers();
    let Some(gpu) = ray_gpu() else { return };
    let mut rig = leafy_rig(gpu);
    load_leafy(&mut rig, &a);
    let mut core = traced_core(&rig, &[FOUR, FOUR_PLANT]);
    let (_, view) = &views()[0];
    let (on, off) = (mesh(SunPath::Hardware), mesh(SunPath::HardwarePlantMarch));
    let first = mesh_shot(&rig, &mut core, &a, view, on);
    let b0 = last(&core);
    assert!(core.hardware_sun_drawn() && b0.stop_blas > 0, "fixture: the full query built stop faces ({b0:?})");

    let switch_off = |core: &mut RenderCore, scene: &Scene| {
        core.set_plant_hardware_sun(false);
        let _ = mesh_shot(&rig, core, scene, view, off);
        assert!(core.hardware_sun_drawn(), "the plant march did not trace");
        let _ = mesh_shot(&rig, core, scene, view, off);
        let b = last(core);
        assert!(idle(&b), "a second picture while off rebuilt structures: {b:?}");
    };
    switch_off(&mut core, &a);
    core.set_plant_hardware_sun(true);
    let again = mesh_shot(&rig, &mut core, &a, view, on);
    assert!(core.hardware_sun_drawn(), "on again: did not trace");
    let d = differing(&again, &first);
    assert!(d <= 2, "off and on again with nothing edited: the picture differs from the first at {d} pixels");

    // Off, the stamped cells edited, on again.
    switch_off(&mut core, &a);
    let mut b = a.clone();
    b.cells[idx(21, 7, 12)] = VoxelTexel::default();
    stamp(&mut b, 22, 2, 12, PART_TRUNK, 0, 0.0);
    stamp(&mut b, 24, 2, 9, PART_LOG, 0, 0.0);
    load_leafy(&mut rig, &b);
    core.update_tiles(&rig.gpu, &[TileBox { x: 20..26, z: 8..14 }]).unwrap();
    let _ = mesh_shot(&rig, &mut core, &b, view, off);
    core.set_plant_hardware_sun(true);
    let edited = mesh_shot(&rig, &mut core, &b, view, on);
    assert!(core.hardware_sun_drawn(), "on again after the edit: did not trace");
    let (fresh_pic, whole) = fresh(&rig, &b, view, on, &[FOUR, FOUR_PLANT]);
    assert_eq!(last(&core).instances, whole.instances, "on again: the instances differ from a fresh build's");
    let d = differing(&edited, &fresh_pic);
    assert!(d <= 2, "on again after an edit made while off: the picture differs from a fresh build's at {d} pixels");
    let m = differing(&edited, &march(&rig, &b, view));
    assert!(m <= 10, "on again after an edit made while off: the picture differs from the march at {m} pixels");
    let moved = differing(&fresh_pic, &first);
    assert!(moved >= 5, "fixture: the stamped edit changes only {moved} pixels of the view");
    let _ = mesh_shot(&rig, &mut core, &b, view, on);
    assert!(idle(&last(&core)), "an unchanged picture after on again rebuilt structures: {:?}", last(&core));
    rig.no_errors();
}

/// A floor world `n` chunks a side (16 n voxels), two chunk layers tall, a ring.
fn wide(n: u32) -> (VoxelParams, Scene) {
    let (w, h, d) = (16 * n, 32, 16 * n);
    let p = VoxelParams { width: w, height: h, depth: d, raster_w: w * 4, ..params() };
    let len = (w * h * d) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); len], sky: vec![255; len] };
    for z in 0..d {
        for x in 0..w {
            for (y, m) in [(0, 1), (1, 3)] {
                put(&mut s, &p, x, y, z, Some(m));
            }
        }
    }
    (p, s)
}

/// A cell of a [`wide`] world set (`Some` material) or cleared.
fn put(s: &mut Scene, p: &VoxelParams, x: u32, y: u32, z: u32, m: Option<u8>) {
    let i = VoxelStaging::index(p.width, p.height, x, y, z);
    match m {
        Some(m) => {
            s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
            s.sky[i] = 0;
        }
        None => {
            s.cells[i] = VoxelTexel::default();
            s.sky[i] = 255;
        }
    }
}

/// **A change over more chunks than a picture builds is spread, bounded, and starves
/// nothing.** A floor world with more chunks than [`FRAME_BLAS`] (side `n` with `n^2` at
/// least half again the cap). A pillar 4 tall goes up in every chunk at once: the first
/// picture builds at most `FRAME_BLAS` terrain chunks and defers the rest. Then, each picture,
/// a cell toggles in every chunk of the near rows (more chunks than the cap, so the pictures
/// stay loaded); the far row's pillars, deferred at the first picture, must still be traced
/// within 4 pictures: the far view's traced picture equals the march's (its pillars' shadows
/// in view: the fixture). With the edits stopped, the backlog empties within 3 more pictures,
/// each picture's BLASes stay within the cap, the instances equal a fresh build's, both views
/// trace the march's picture, and one more picture rebuilds nothing. Rejects a whole rebuild
/// in one picture, a backlog served lowest chunk first (or newest first) that starves the far
/// row while near chunks keep changing, and a backlog that never drains.
#[test]
fn traced_pace_indep_a_wide_change_is_spread_bounded_and_starves_nothing() {
    let n = ((FRAME_BLAS * 3 / 2) as f64).sqrt().ceil() as u32;
    let (p, flat) = wide(n);
    let Some(gpu) = ray_gpu() else { return };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    let mut rig = Rig { gpu, r, target, key: 0 };
    rig.load(&flat);
    let mut core = traced_core(&rig, &[FOUR]);
    let look = mesh(SunPath::Hardware);
    let side = (16 * n) as f32;
    // The far row (chunk z n-1) from straight above, and the near rows' middle.
    let far = CoreCamera::orthographic([side / 2.0, 2.0, side - 8.0], 0.0, 90.0, 16.0).view(PIC);
    let near = CoreCamera::orthographic([side / 2.0, 2.0, 24.0], 0.0, 90.0, 16.0).view(PIC);
    let _ = mesh_shot(&rig, &mut core, &flat, &far, look);
    assert!(core.hardware_sun_drawn(), "the first picture did not trace");
    let whole_world = [TileBox { x: 0..16 * n, z: 0..16 * n }];

    let mut pillars = flat.clone();
    for cz in 0..n {
        for cx in 0..n {
            for y in 2..6 {
                put(&mut pillars, &p, 16 * cx + 8, y, 16 * cz + 8, Some(2));
            }
        }
    }
    rig.load(&pillars);
    core.update_tiles(&rig.gpu, &whole_world).unwrap();
    let stale = mesh_shot(&rig, &mut core, &pillars, &far, look);
    let b = last(&core);
    // The fixture: the far row is among the chunks this picture left (traced with its old,
    // pillar-free structures, its pillars' shadows missing). Chunks are taken in index order
    // today (z rows last); if that order changes, aim `far` at a row the first picture left.
    let shown = differing(&stale, &march(&rig, &pillars, &far));
    assert!(shown > 10, "fixture: the far row was built at the first picture (only {shown} pixels from the march), so its starving is not tested");
    assert!(b.blas <= FRAME_BLAS, "the first picture of the change built {} terrain BLASes, over the cap {FRAME_BLAS}", b.blas);
    assert!(b.deferred > 0, "fixture: {} changed chunks all built in one picture ({b:?})", n * n);
    assert!(b.terrain_chunks <= FRAME_BLAS && b.blas < b.terrain_chunks, "the floor chunks should be grouped within budget ({b:?})");
    let mut made = b.terrain_chunks;

    // The near rows keep changing: more chunks than the cap, every picture.
    let rows = FRAME_BLAS as u32 / n + 1;
    assert!(rows * n > FRAME_BLAS as u32 && rows < n - 1, "fixture: the near rows ({rows}) hold more chunks than the cap and leave the far row out");
    let near_tiles = [TileBox { x: 0..16 * n, z: 0..16 * rows }];
    let mut world = pillars.clone();
    let mut traced_far = None;
    for frame in 1..=4 {
        for cz in 0..rows {
            for cx in 0..n {
                let on = frame % 2 == 1;
                put(&mut world, &p, 16 * cx + 3, 2, 16 * cz + 3, on.then_some(2));
            }
        }
        rig.load(&world);
        core.update_tiles(&rig.gpu, &near_tiles).unwrap();
        let pic = mesh_shot(&rig, &mut core, &world, &far, look);
        let b = last(&core);
        assert!(b.blas <= FRAME_BLAS, "loaded picture {frame}: {} terrain BLASes, over the cap ({b:?})", b.blas);
        assert!(b.terrain_chunks <= FRAME_BLAS, "loaded picture {frame}: over the chunk budget ({b:?})");
        made += b.terrain_chunks;
        if differing(&pic, &march(&rig, &world, &far)) <= 10 {
            traced_far = Some(frame);
            break;
        }
    }
    assert!(traced_far.is_some(), "the far row's pillars were not traced within 4 pictures while the near rows kept changing (starved)");

    // Edits stop: the backlog drains.
    let mut drained = false;
    for _ in 0..3 {
        let _ = mesh_shot(&rig, &mut core, &world, &far, look);
        let b = last(&core);
        assert!(b.blas <= FRAME_BLAS, "a draining picture built {} terrain BLASes ({b:?})", b.blas);
        assert!(b.terrain_chunks <= FRAME_BLAS, "a draining picture went over the chunk budget ({b:?})");
        made += b.terrain_chunks;
        if b.deferred == 0 {
            drained = true;
            break;
        }
    }
    assert!(drained, "the backlog did not drain in 3 pictures with no edits ({:?})", last(&core));
    assert!(made >= (n * n) as usize, "{made} terrain geometries over the pictures for {} changed chunks", n * n);
    for (what, view) in [("far", &far), ("near", &near)] {
        let pic = mesh_shot(&rig, &mut core, &world, view, look);
        let d = differing(&pic, &march(&rig, &world, view));
        assert!(d <= 10, "{what} view after the backlog drained: the traced picture differs from the march at {d} pixels");
    }
    let (_, whole) = fresh(&rig, &world, &far, look, &[FOUR]);
    assert_eq!(last(&core).instances, whole.instances, "after the backlog: the instances differ from a fresh build's");
    let _ = mesh_shot(&rig, &mut core, &world, &far, look);
    assert!(idle(&last(&core)), "an unchanged picture after the backlog rebuilt structures: {:?}", last(&core));
    rig.no_errors();
}
