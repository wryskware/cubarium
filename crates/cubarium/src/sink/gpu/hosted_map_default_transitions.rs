//! Drive the paused presenter's frame boundaries in order. The camera, world
//! clock and daylight are fixed. Each reference starts with a new render core.
use super::*;
use cubarium_voxel::{Topology, registry::SunShadows};
use SunShadows::{Map, Traced};

fn sun(choice: SunShadows) -> SunPath {
    match choice {
        Map => SunPath::Cached { include_ground: false, filtered: true },
        Traced => SunPath::HardwarePlantMarch,
    }
}

fn paused() -> Hosted {
    let h = manual_host("sun-transitions");
    h.set_free(true);
    h.free_set_sync(true);
    h.free_set_size(SIZE);
    h
}

fn install(h: &Hosted, world: &World) -> SinkState {
    let (flora, fauna) = bare();
    let sink = staged_sink(world, &flora, &fauna);
    let layout = sink.renderer.world_layout();
    let p = sink.renderer.params();
    if warm::claim_core(layout, &p) {
        warm::build_core(&sink.gpu, layout, &p);
    }
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, world.config()).unwrap();
    h.shared.install(sink, proj, true, h.shared.warm_progress.begin()).unwrap();
    let focus = [5_f32.min(p.width as f32 / 2.), 2., 7_f32.min(p.depth as f32 / 2.)];
    h.with_free(|f| {
        f.rig = Some(FreeRig::new(CoreCamera::orthographic(focus, 0., 89., 12.)));
        f.locked = false;
        f.collide = Collide::Off;
    });
    h.shared.sink.lock().unwrap().take().unwrap()
}

fn step(h: &Hosted, state: &mut SinkState) -> Option<HostedFrame> {
    let mut frames = Vec::new();
    let outcome = h.shared.present_free(state, &mut frames).unwrap();
    assert!(frames.len() <= 1);
    assert_eq!(outcome == pace::Try::Idle, frames.is_empty(), "paused synchronous host");
    frames.pop()
}

fn picture(h: &Hosted, state: &mut SinkState, choice: SunShadows, size: (u32, u32)) -> Vec<u8> {
    let frame = step(h, state).expect("a changed view must draw");
    assert_eq!(frame.generation, state.generation);
    assert_eq!((frame.width, frame.height), size);
    assert_eq!(frame.capture_view.unwrap().1, sun(choice));
    assert!(frame.rgba.len() == (size.0 * size.1 * 4) as usize);
    assert!(frame.rgba.chunks_exact(4).any(|p| p != &frame.rgba[..4]), "empty control picture");
    // The bare worlds contain no plant pages, particles or moving figures.
    assert!(step(h, state).is_none(), "paused host submitted again without work");
    frame.rgba
}

fn compare(actual: &[u8], expected: &[u8], when: &str) {
    assert_eq!(actual.len(), expected.len());
    let differences = actual.chunks_exact(4).zip(expected.chunks_exact(4)).filter(|(a, b)| a != b).count();
    assert_eq!(differences, 0, "{when}: differing pixels from a fresh start under the same sun");
}

fn wall(topology: Topology, x_wall: u32) -> World {
    let c = Config { width: 32, height: 16, depth: 16, topology, ..Config::default() };
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    for z in 5..11 {
        for y in 2..9 {
            set(&mut world, x_wall, y, z, Material::Rock);
        }
    }
    world
}

fn fresh(world: &World, mode: SunShadows, size: (u32, u32)) -> Vec<u8> {
    let h = paused();
    // Explicit benchmark look; independent of the preference setter and its default.
    h.free_edit_look(|l| {
        l.sun = sun(mode);
        l.shadow_hold_tiles = true;
    });
    h.free_set_size(size);
    let mut state = install(&h, world);
    picture(&h, &mut state, mode, size)
}

#[test]
fn paused_default_resize_and_double_switch_match_fresh_pictures() {
    let _queues = preview_queues();
    let h = paused();
    let world = wall(Topology::Ring, 4);
    let mut state = install(&h, &world);
    assert!(!state.sink.gpu.ray_queries(), "exercise a device opened without ray queries");
    assert_eq!(h.sun_shadows(), Map);
    assert!(h.free_look().unwrap().shadow_hold_tiles);
    let original = picture(&h, &mut state, Map, SIZE);
    compare(&original, &fresh(&world, Map, SIZE), "default");
    for (choice, size) in [(Traced, SIZE), (Traced, (71, 49)), (Map, (71, 49)), (Map, SIZE)] {
        h.set_sun_shadows(choice);
        h.free_set_size(size);
        let pixels = picture(&h, &mut state, choice, size);
        compare(&pixels, &fresh(&world, choice, size), "switch or resize");
        if size == SIZE && choice == Traced {
            assert_ne!(differing(&original, &pixels), 0, "the wall must distinguish the two suns");
        }
    }
    h.set_sun_shadows(Traced);
    h.set_sun_shadows(Map);
    // Either reuse the previous correct frame or submit the final choice once.
    if let Some(frame) = step(&h, &mut state) {
        assert_eq!(frame.capture_view.unwrap().1, sun(Map));
        compare(&frame.rgba, &original, "two choices before one frame");
    }
    assert!(step(&h, &mut state).is_none());
}

#[test]
fn loaded_world_and_editor_map_keep_the_viewers_choice() {
    let _queues = preview_queues();
    let root = crate::manifest_dir().join("..");
    let (_, editor) = cubarium_voxel::map::load_map(root.join("cubarium-session/tests/data/map-9187b737")).unwrap();
    let old = std::fs::read(root.join("cubarium-voxel/src/testdata/world-schema29.voxel")).unwrap();
    let saved = World::load(&cubarium_voxel::savefile::decompress(&old).unwrap()).unwrap();
    let (first, moved, torus) = (wall(Topology::Ring, 4), wall(Topology::Ring, 8), wall(Topology::Torus, 6));
    let hosts = [paused(), paused()];
    for (i, world) in [&first, &moved, &torus, &saved, &editor].into_iter().enumerate() {
        let map = fresh(world, Map, SIZE);
        let traced = fresh(world, Traced, SIZE);
        for (h, before, after, expected, next) in [
            (&hosts[0], Map, Traced, &map, &traced),
            (&hosts[1], Traced, Map, &traced, &map),
        ] {
            h.set_sun_shadows(before);
            let mut state = install(h, world);
            let shown = picture(h, &mut state, before, SIZE);
            compare(&shown, expected, &format!("load {i} under {before:?}"));
            h.set_sun_shadows(after);
            let switched = picture(h, &mut state, after, SIZE);
            compare(&switched, next, &format!("switch after load {i}"));
            *h.shared.sink.lock().unwrap() = Some(state);
        }
    }
}
