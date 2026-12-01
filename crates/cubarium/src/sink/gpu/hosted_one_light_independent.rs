//! The first frame the hosted presenter hands over after a resize or install.
//! Drive the presenter's normal submit and delivery synchronously at frame boundaries.
#![forbid(unsafe_code)]
use super::*;
use cubarium_gpu::wgpu_backend::render_core::Primary;
use cubarium_session::store::{load_save, save_whole};

fn new_sink(c: &Config, w: &World) -> (VoxelGpuSink<Offscreen>, Projection) {
    let mut cfg = VoxelConfig {
        px_per_voxel: 4, lighting: Lighting::Lit, textures: false, vine_tiles: false,
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        ..Default::default()
    };
    cfg.light.shade_cap_texels = 1;
    cfg.light.one_light_full_px = 0.8;
    cfg.light.volumetric = false;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, c).unwrap();
    let mut sink = VoxelGpuSink::offscreen_with(&cfg, proj, None, OffscreenOptions {
        sky: super::super::super::super::SkyBake::Never, ..Default::default()
    }).expect("lit headless sink");
    let (f, a) = bare();
    assert!(sink.stage_world(w, &f, &a));
    sink.set_clock(0, 0.0);
    (sink, proj)
}

#[test]
fn first_hosted_frame_after_resize_replacement_and_save_load() {
    let _queues = preview_queues();
    let c = Config { width: 48, height: 12, depth: 24, ..Config::default() };
    let ground = terrain(&c);
    let mut wall = ground.clone();
    for x in 0..c.width {
        for y in 2..7 { set(&mut wall, x, y, 12, Material::Rock); }
    }
    let dir = std::env::temp_dir().join(format!("one-light-save-{}", std::process::id()));
    let (f, a) = bare();
    save_whole(&dir, &wall, &f, &a).expect("write the wall world");
    let h = manual_host("one-light");
    h.set_core_only(true);
    h.set_free(true);
    h.free_set_collide(Collide::Off);
    let mut first_wall = None;
    for world_index in 0..3 {
        let loaded;
        let (installed, expected) = match world_index {
            0 => (&wall, &wall),
            1 => (&ground, &ground),
            _ => {
                loaded = load_save(&dir).expect("decode the saved wall").world;
                (&loaded, &wall)
            }
        };
        let (sink, proj) = new_sink(&c, installed);
        let ticket = h.shared.warm_progress.begin();
        let generation = h.shared.install(sink, proj, true, ticket).unwrap();
        let (mut oracle, _) = new_sink(&c, expected);
        let mut guard = h.shared.sink.lock().unwrap();
        let state = guard.as_mut().unwrap();
        let mut mixed = 0;
        for samples in [1, 4, 8] {
            for (size, px) in [((55, 39), 0.5), ((33, 25), 0.9), ((55, 39), 0.72)] {
                let cam = CoreCamera::orthographic([21.03125, 3.0, 12.046875], 90.0, 90.0,
                    size.1 as f32 / (oracle.renderer.params().s as f32 * px));
                let look = CoreLook { primary: Primary::Mesh { samples }, water: false,
                    life: false, haze: false, ..look() };
                h.free_set_size(size);
                h.free_set_look(look);
                h.with_free(|fs| { fs.rig = Some(FreeRig::new(cam)); fs.locked = false; });
                h.free_count_next();
                let mut frames = Vec::new();
                h.shared.present_free(state, &mut frames).unwrap();
                h.shared.free_deliver(state, true, &mut frames).unwrap();
                assert_eq!(frames.len(), 1, "first handoff of generation {generation}");
                let frame = &frames[0];
                assert_eq!((frame.generation, frame.width, frame.height), (generation, size.0, size.1));
                let counts = h.free_take_counts().expect("counts from the delivered frame");
                if samples == 1 {
                    assert_eq!((counts.listed, counts.one_light_blend, counts.one_light_mixed), (0, 0, 0));
                } else if px < 0.8 {
                    assert!(counts.one_light_pixels > 0);
                    mixed += counts.one_light_mixed;
                } else {
                    assert!(counts.one_light_blend > 0);
                }
                // The oracle knows only the expected world. Discard its screen buffers
                // before each submission, including the exchange inputs.
                if let Some((core, _)) = &mut oracle.core { core.release_targets(); }
                let want = oracle.free_frame(&cam.view(size), look, size, true).unwrap();
                assert!(frame.rgba == want.rgba, "{samples}x {size:?}, world {world_index}: {} differing pixels",
                    differing(&frame.rgba, &want.rgba));
                let picks = |s: &VoxelGpuSink<Offscreen>| s.core.as_ref().unwrap().0.read_surface(&s.gpu).unwrap();
                assert!(picks(&state.sink) == picks(&oracle));
                if samples == 4 && px == 0.5 {
                    match world_index {
                        0 => first_wall = Some(frame.rgba.clone()),
                        1 => assert!(first_wall.as_ref().unwrap() != &frame.rgba, "replacement must change the scene"),
                        _ => assert!(first_wall.as_ref().unwrap() == &frame.rgba, "load must restore the wall"),
                    }
                }
            }
        }
        assert!(mixed > 0, "no exchange on world {world_index}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}
