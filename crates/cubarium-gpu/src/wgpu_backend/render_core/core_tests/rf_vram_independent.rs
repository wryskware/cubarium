//! Independent RF-VRAM behaviour checks. Oracles are alternate rendering paths,
//! not saved pictures or tuned defaults. All scenes and clocks are explicit.
#![forbid(unsafe_code)]

use super::super::Primary;
use super::*;
use crate::plants::{PlantMotion, PlantRec, SETTLED, pack_cell};
use crate::wgpu_backend::life_feed::*;

fn setup(feed: bool) -> Option<Rig> {
    let rig = rig_with_params(VoxelParams {
        s: 8,
        plants: Some(PlantMotion {
            feed_life: feed,
            supersample: 4,
            ..Default::default()
        }),
        ..params()
    })?;
    eprintln!("RF-VRAM independent GPU: {:?}", rig.gpu.adapter.get_info());
    Some(rig)
}

fn core(rig: &Rig) -> RenderCore {
    let mut core = rig.core();
    core.set_presentation_seconds(Some(12.0));
    core.set_cull_life(false);
    core
}

fn look() -> CoreLook {
    CoreLook {
        life: true,
        water: false,
        haze: false,
        ..plain()
    }
}

fn view(zoom: f32) -> CoreView {
    CoreCamera::orthographic([20.0, 4.5, 12.0], 0.0, 90.0, zoom).view(PIC)
}

// Two sRGB byte levels allow the float/packed-light roundoff of the split shade.
// Coverage/pick identity is checked separately, so this cannot hide missing pixels.
fn same(a: &Shot, b: &Shot, why: &str) {
    assert_eq!(a.rgba.len(), b.rgba.len());
    let worst = a
        .rgba
        .iter()
        .zip(&b.rgba)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap();
    assert!(
        worst <= 2,
        "{why}: maximum channel error {worst}/255 exceeds 2/255"
    );
    for (i, (a, b)) in a.surface.iter().zip(&b.surface).enumerate() {
        assert_eq!(a[..2], b[..2], "{why}: coverage/pick changed at pixel {i}");
    }
}

fn roof() -> Scene {
    let mut scene = Scene::empty().floor();
    for z in 3..21 {
        for x in 4..36 {
            if !(17..22).contains(&x) {
                scene.solid(x, 12, z, 2);
            }
        }
    }
    // The staged sky must include the roof's occlusion; an all-open plane
    // bypasses cut correction entirely and cannot expose a stale sky binding.
    scene.sky = fan_sky_plane(&scene);
    scene
}

fn stamped(rig: &mut Rig, mut scene: Scene) {
    let mut cells = Vec::new();
    for z in 2..22 {
        for x in 4..36 {
            scene.part(x, 4, z, PART_TRUNK);
            cells.push(pack_cell([x, 4, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    rig.key += 1;
    let p = rig.r.params();
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&scene.cells, W, H, D, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&scene.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = VoxelStyle::new([0.75, 0.18, 0.08], [0.75, 0.18, 0.08], [0.75, 0.18, 0.08]);
        let plants = st.plants.expect("plant staging");
        plants.cells = cells;
        plants.plants = vec![PlantRec::default()];
    }));
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("upload");
}

fn fed(rig: &Rig) -> (LifeFeed, LifeDraw) {
    let mut lib = ShapeLib::new(KeyLayout {
        materials: 1,
        bands: 1,
        wilt_levels: 1,
        warm: 0,
        lip_material: 0,
    });
    let cells: Vec<_> = (2..22)
        .flat_map(|z| {
            (4..36).map(move |x| ShapeCell {
                offset: [x - 20, 0, z - 12],
                tag: 0x10,
                material: 0,
                rank: 0,
            })
        })
        .collect();
    let shape = lib.push(&cells, 0, None).expect("shape");
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).expect("feed");
    feed.set_timing(LifeTiming {
        fade_s: 2.0,
        grow_s: 1.0,
        jitter: 0.0,
        colour_fade_s: 1.0,
    });
    feed.colour_rows(
        &(0..120)
            .map(|key| {
                (
                    key,
                    VoxelStyle::new([0.75, 0.18, 0.08], [0.75, 0.18, 0.08], [0.75, 0.18, 0.08]),
                )
            })
            .collect::<Vec<_>>(),
    );
    feed.upsert(&[GpuInstance {
        slot: 0,
        id: split_id(41),
        anchor: pack_anchor(20, 4, 12),
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | BIT_SETTLED | pack_order(4, 0),
        site: 20 | 12 << 16,
        fill: [FULL; 4],
        prev_fill: [FULL; 4],
        accent: FULL,
        prev_accent: FULL,
        t0: 0.0,
        ..Default::default()
    }]);
    let mut enc = rig.gpu.encoder("independent RF-VRAM feed");
    feed.record_expand(&rig.gpu, &mut enc, None)
        .expect("expand");
    let draw = feed
        .record_draw(
            &rig.gpu,
            &mut enc,
            12.0,
            &LifeWind {
                breeze: Default::default(),
                seconds: 0.0,
                rain: [0.0; 3],
            },
            &[1.0],
        )
        .expect("draw");
    rig.gpu.queue.submit([enc.finish()]);
    (feed, draw)
}

#[test]
fn rf_vram_uncut_lazy_picture_equals_warmed_allocation() {
    let Some(mut rig) = setup(false) else { return };
    rig.load(&roof());
    let mut lazy = core(&rig);
    let mut eager = core(&rig);
    let v = view(30.0);
    let cut = CoreView {
        slice: Some(15),
        ..v
    };
    rig.shot(&mut eager, &cut, plain()); // Allocate and bind before the comparison.
    assert!(eager.sky_cut().cells_made());
    let a = rig.shot(&mut lazy, &v, plain());
    assert!(
        !lazy.sky_cut().cells_made(),
        "an uncut frame must retain the stand-in"
    );
    let b = rig.shot(&mut eager, &v, plain());
    same(&a, &b, "uncut lazy/eager");
    rig.no_errors();
}

#[test]
fn rf_vram_first_cut_matches_direct_fan_on_ray_mesh_and_plants() {
    let Some(mut rig) = setup(false) else { return };
    stamped(&mut rig, roof());
    for primary in [Primary::Ray, Primary::Mesh { samples: 1 }] {
        let mut lazy = core(&rig);
        let mut reference = core(&rig);
        reference.sky_cut().set_per_pixel(true);
        let v = view(26.0);
        let cut = CoreView {
            slice: Some(7),
            ..v
        };
        let l = CoreLook { primary, ..look() };
        // Model the eager path: its full buffer and camera binding already exist
        // before rendering. This oracle must not share the lazy rebind under test.
        let (_, world) = rig.r.world_inputs().expect("uploaded world");
        let mut enc = rig.gpu.encoder("RF-VRAM eager direct-fan reference");
        reference
            .sky_cut()
            .ensure(&rig.gpu, &mut enc, world, cut.visible_top(H) as u32, l.skip);
        rig.gpu.queue.submit([enc.finish()]);
        let (cells, generation) = reference.sky_cut().cells();
        reference.cam_group = RenderCore::cam_group_of(
            &rig.gpu,
            &reference.cam_layout,
            &reference.cam_buffer,
            reference.bricks(),
            &cells,
            &reference.fine_sun.buffer,
        );
        reference.sky_cut_gen = generation;
        reference.life.follow_sky_cut(&rig.gpu, &cells, generation);
        let before = rig.shot(&mut lazy, &v, l);
        assert!(!lazy.sky_cut().cells_made());
        let first = rig.shot(&mut lazy, &cut, l);
        let direct = rig.shot(&mut reference, &cut, l);
        assert!(lazy.sky_cut().cells_made());
        assert!(
            first
                .rgba
                .iter()
                .zip(&before.rgba)
                .any(|(a, b)| a.abs_diff(*b) > 16),
            "fixture must expose the roof removal"
        );
        same(&first, &direct, "first cut/direct sky fan");
    }
    rig.no_errors();
}

#[test]
fn rf_vram_completed_multiframe_cut_releases_second_allocation() {
    let Some(mut rig) = setup(false) else { return };
    rig.load(&roof());
    let mut core = core(&rig);
    let v = CoreView {
        slice: Some(15),
        ..view(30.0)
    };
    // The direct-fan mode budgets one step per cell. Exercise the same allocation
    // lifecycle in four shares without depending on terrain-dependent ray costs.
    core.sky_cut().set_per_pixel(true);
    core.sky_cut()
        .set_cell_steps(u64::from(W * D * v.visible_top(H) as u32) / 4);
    let mut saw_back = false;
    for _ in 0..64 {
        rig.shot(&mut core, &v, plain());
        saw_back |= core.sky_cut().holds_second_buffer();
        if core.sky_cut().rebuilds() > 0 {
            break;
        }
    }
    assert!(saw_back, "fixture must exercise the second allocation");
    assert_eq!(core.sky_cut().rebuilds(), 1, "bounded rebuild must finish");
    assert!(
        !core.sky_cut().holds_second_buffer(),
        "completed rebuild retained its back buffer"
    );
    rig.gpu
        .wait(None, std::time::Duration::from_secs(10))
        .expect("retire");
    if let Some(report) = rig.gpu.memory_report() {
        assert_eq!(
            report.bytes_of("core sky cut cells (next)"),
            0,
            "allocator still holds the completed rebuild"
        );
    } else {
        eprintln!("RF-VRAM: allocator unavailable; ownership assertion ran");
    }
    rig.no_errors();
}

fn overflow(feed_life: bool) {
    let Some(mut rig) = setup(feed_life) else {
        return;
    };
    let mut c;
    let _feed;
    if feed_life {
        rig.load(&Scene::empty().floor());
        c = core(&rig);
        let (feed, draw) = fed(&rig);
        _feed = Some(feed);
        c.set_life_draw(Some(draw));
    } else {
        stamped(&mut rig, Scene::empty().floor());
        c = core(&rig);
        _feed = None;
    }
    c.set_counting(&rig.gpu, true);
    let v = view(16.0);
    c.set_plant_job_room(Some(16));
    let roomy = rig.shot(&mut c, &v, look());
    let texels = c.work_counts(&rig.gpu).expect("counts").plant_texels;
    let pixels = PIC.0 * PIC.1;
    assert!(
        texels > pixels,
        "fixture needs more jobs than the tiny pool: {texels}"
    );
    assert!(texels <= pixels * 16, "reference pool must fit all jobs");
    c.set_plant_job_room(Some(1));
    let tiny = rig.shot(&mut c, &v, look());
    eprintln!("RF-VRAM plant jobs: {texels}, constrained room {pixels}");
    same(&roomy, &tiny, "overflow/roomy");
    if feed_life {
        let plant_pixels: Vec<_> = roomy
            .surface
            .iter()
            .enumerate()
            .filter_map(|(i, s)| plant_pick_slot(*s).map(|_| i))
            .collect();
        assert!(
            plant_pixels.len() > (pixels / 4) as usize,
            "fixture needs visible plants"
        );
        for i in plant_pixels {
            assert!(
                plant_pick_slot(tiny.surface[i]).is_some(),
                "plant hole at {i}"
            );
            assert!(
                tiny.rgba[4 * i..4 * i + 3].iter().any(|&v| v > 2),
                "black plant at {i}"
            );
        }
    }
    rig.no_errors();
}

#[test]
fn rf_vram_fed_job_overflow_preserves_every_plant_pixel() {
    overflow(true);
}

#[test]
fn rf_vram_stamped_job_overflow_matches_roomy_shading() {
    overflow(false);
}

#[test]
fn rf_vram_cull_overflow_draws_all_cells_and_matches_unculled_picture() {
    let Some(mut rig) = setup(true) else { return };
    rig.load(&Scene::empty().floor());
    let (_feed, draw) = fed(&rig);
    let mut c = core(&rig);
    c.set_life_draw(Some(draw.clone()));
    c.cap_plant_supersample(Some(1));
    let v = view(320.0);
    let laps = super::super::life::life_laps(&v, (W, H, D), false, 8.0);
    assert!(
        (2..=CULL_LAPS).contains(&laps.len()),
        "fixture laps: {}",
        laps.len()
    );
    let offsets: Vec<_> = laps
        .iter()
        .map(|&(x, _)| [x as f32 * W as f32, 0.0, 0.0])
        .collect();
    let mut cull = LifeCull::new(&rig.gpu);
    let mut enc = rig.gpu.encoder("independent overflow cull");
    let culled = cull
        .record(&rig.gpu, &mut enc, &draw, v.view_proj, &offsets, 0.0, &[])
        .expect("cull")
        .expect("supported laps");
    rig.gpu.queue.submit([enc.finish()]);
    let heads = read_words(&rig.gpu, &culled.list, 4 * laps.len() as u64).expect("heads");
    let n = read_words(&rig.gpu, &draw.args, 16).expect("expanded count")[1];
    assert_eq!(n, 32 * 20, "the hand-built shape must expand every cell");
    assert!(
        u64::from(n) * laps.len() as u64 > (cull.list().size() / 4 - CULL_LAPS as u64),
        "fixture must require more entries than the list holds"
    );
    let args = read_words(&rig.gpu, &culled.args, 16 * laps.len() as u64).expect("draw counts");
    assert!(
        args.chunks_exact(4).all(|a| a[1] == n),
        "overflow must draw all {n} cells per lap: {args:?}"
    );
    assert!(
        heads.iter().all(|&h| h == ALL_CELLS),
        "overflow must bypass the list on every lap: {heads:?}"
    );
    let all = rig.shot(&mut c, &v, look());
    assert!(
        all.surface.iter().any(|s| plant_pick_slot(*s).is_some()),
        "plants must be visible"
    );
    c.set_cull_life(true);
    assert!(
        c.culls_life(&v),
        "exercise overflow inside the cull, not the lap-count bypass"
    );
    let overflow = rig.shot(&mut c, &v, look());
    same(&all, &overflow, "cull overflow/all cells");
    // Give the same cells enough list room by enlarging only their backing
    // capacity. The live count and all cell bytes remain the same.
    let mut roomy = draw.clone();
    roomy.out.cells = rig.gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("RF-VRAM roomy cell capacity"),
        size: (u64::from(n) * laps.len() as u64 * 16).max(draw.out.cells.size()),
        usage: draw.out.cells.usage(),
        mapped_at_creation: false,
    });
    let mut enc = rig.gpu.encoder("RF-VRAM roomy cull reference");
    enc.copy_buffer_to_buffer(
        &draw.out.cells,
        0,
        &roomy.out.cells,
        0,
        draw.out.cells.size(),
    );
    let fits = cull
        .record(&rig.gpu, &mut enc, &roomy, v.view_proj, &offsets, 0.0, &[])
        .expect("roomy cull")
        .expect("supported laps");
    rig.gpu.queue.submit([enc.finish()]);
    let heads = read_words(&rig.gpu, &fits.list, 4 * laps.len() as u64).expect("roomy heads");
    assert!(
        heads.iter().all(|&h| h != ALL_CELLS),
        "reference must fit its list"
    );
    c.set_life_draw(Some(roomy));
    let fits = rig.shot(&mut c, &v, look());
    same(&overflow, &fits, "overflow/fitting list");
    rig.no_errors();
}

#[test]
fn rf_vram_resize_round_trip_returns_to_first_held_bytes() {
    let Some(mut rig) = setup(true) else { return };
    rig.load(&Scene::empty().floor());
    let (_feed, draw) = fed(&rig);
    let mut c = core(&rig);
    c.set_life_draw(Some(draw));
    let mut held = Vec::new();
    for size in [(192, 128), (48, 32), (192, 128)] {
        let v = CoreCamera::orthographic([20.0, 4.5, 12.0], 0.0, 90.0, 26.0).view(size);
        c.render(&rig.gpu, &rig.r, &v, look(), size)
            .expect("resized frame");
        rig.gpu
            .wait(None, std::time::Duration::from_secs(10))
            .expect("retire");
        let Some(report) = rig.gpu.memory_report() else {
            eprintln!("SKIPPED RF-VRAM resize: device allocator report unavailable");
            return;
        };
        held.push(report.allocated);
    }
    // 256 KiB allows allocator alignment/bookkeeping but is much less than one
    // 192x128 target set. Compare allocated bytes, not reserved allocator blocks.
    let slack = 256 * 1024;
    eprintln!("RF-VRAM resize held bytes: {held:?}, slack {slack}");
    assert!(
        held[1] + slack < held[0],
        "shrinking must free the old screen targets"
    );
    assert!(
        held[0].abs_diff(held[2]) <= slack,
        "round trip retained old targets: {held:?}"
    );
    rig.no_errors();
}
