//! DIG-PATH-TESTS: the free camera's frames after terrain and water edits on DIG-PATH's patch
//! path (`free_cam.rs`: the packs' terrain changes handed to the core with the upload; the
//! slicer sky fan recast where they reach).
//!
//! Contract: a dig the change record lists is patched, never packed whole, and the core is told
//! its boxes: the slicer's sky fan is recast in part (fewer cells than the whole cut); an edit of
//! water alone tells the core nothing moved in the terrain and recasts no cell; after each, the
//! frame handed over is a fresh renderer's frame of the edited world. Oracles: a new sink's
//! synchronous frame of the same world and view; the cut's cell count worked from the world's
//! size and the cut. A child of `hosted_frame_tests` (its sink and world fixtures).
#![forbid(unsafe_code)]

use super::*;

/// **A dig recasts part of the slicer's fan; a pour of water after it recasts none; both frames
/// are a fresh renderer's.** The terrain world 48 wide, cut at level 4 (rows 0..5 cast: 48 x 5 x
/// 16 = 3840 cells), on the app's mesh primary. First two cells dug from the plateau's top under
/// the cut (its cone, about 10 cells round them at the floor, is far from the whole ring): the
/// pack patches it; the core is told boxes (`terrain` (1, n));
/// the fan's last rebuild is partial and casts fewer than the 3840 cells. Then water poured on the
/// floor: the core is told nothing moved in the terrain (`terrain` (0, 0)) and the fan's last
/// rebuild is still the dig's (a whole recast would cast all 3840). Submitting either edit's frame
/// makes no blocking GPU wait (`Gpu::waits`, which every mesh-core wait goes through). Rejects a dig packed whole or
/// told to the core as unknown, a water edit that recasts the fan, a frame path that waits, and a frame that is not a fresh
/// renderer's.
#[test]
fn a_dig_recasts_part_of_the_sky_fan_and_water_recasts_none() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 16, ..Config::default() };
    let look = CoreLook { primary: cubarium_gpu::wgpu_backend::render_core::MESH_4X, ..look() };
    let view = CoreView { slice: Some(4), ..CoreCamera::perspective([12.0, 3.0, 8.0], 60.0, 35.0, free_cam::FOV_Y_DEG, 26.0).view(SIZE) };
    let whole_cut = u64::from(c.width * 5 * c.depth);
    let Some(mut sink) = lit_sink(&c) else { return };
    let mut world = terrain(&c);
    stage(&mut sink, &world);
    let mut flight = FreeFlight::<()>::default();
    let mut frames = Vec::new();
    assert!(sink.free_submit(&mut flight, &view, look, SIZE, true, ()).unwrap().submitted);
    sink.free_poll(&mut flight, true, |_, rows, _, _| frames.push(grab(rows))).unwrap();

    let dig = |world: &mut World| {
        set(world, 6, 4, 9, Material::Air);
        set(world, 7, 4, 9, Material::Air);
    };
    let pour = |world: &mut World| {
        let full = c.voxel_volume() * 2.0;
        for (x, z) in [(26u32, 4u32), (27, 4), (12, 3)] {
            world.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: full });
        }
    };
    let mut dug_state = None;
    for (what, edit, terrain) in [("dig", &dig as &dyn Fn(&mut World), true), ("pour", &pour, false)] {
        edit(&mut world);
        // The edit's own pack (`stage` packs again until the sky plane is in, and its later
        // packs see nothing move).
        let (flora, fauna) = bare();
        assert!(sink.stage_world(&world, &flora, &fauna), "{what}: the edit's pack was not staged");
        let t = sink.last_terrain_pack();
        assert_eq!((t.moved, t.patched), (terrain, terrain), "{what}: the edit's pack {t:?}");
        stage(&mut sink, &world);
        let waits = sink.gpu.waits();
        let sub = sink.free_submit(&mut flight, &view, look, SIZE, true, ()).unwrap();
        let waited = sink.gpu.waits() - waits;
        assert_eq!(waited, 0, "{what}: submitting the edit's frame (patch, sky recast, remesh) blocked on the GPU {waited} times");
        assert!(sub.submitted && sub.uploaded, "{what}: the edit's frame was not submitted with its upload");
        sink.free_poll(&mut flight, true, |_, rows, _, _| frames.push(grab(rows))).unwrap();
        let (_, (cells, partial)) = sink.free_core_state().expect("a free frame was drawn");
        if terrain {
            assert!(sub.terrain.0 == 1 && sub.terrain.1 >= 1, "{what}: the core was told {:?}, not the dig's boxes", sub.terrain);
            assert!(partial >= 1 && cells > 0 && cells < whole_cut, "{what}: the fan's last rebuild cast {cells} of {whole_cut} cells ({partial} partial so far)");
            dug_state = Some((cells, partial));
        } else {
            assert_eq!(sub.terrain, (0, 0), "{what}: water alone was told to the core as terrain");
            assert_eq!(Some((cells, partial)), dug_state, "{what}: water alone recast the sky fan");
        }
        let Some(mut fresh) = lit_sink(&c) else { return };
        stage(&mut fresh, &world);
        let want = fresh.free_frame(&view, look, SIZE, true).unwrap().rgba;
        let off = differing(frames.last().unwrap(), &want);
        assert_eq!(off, 0, "{what}: the frame after the edit differs from a fresh renderer's in {off} px");
        let shown = differing(&frames[frames.len() - 2], &want);
        assert!(shown > 0, "{what}: the edit shows nowhere in view");
    }
}
