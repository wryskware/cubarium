//! Step the actual present_free path on a paused host, including the switch
//! back to the app look, a resize and a fixed-strip submission on its device.
use super::*;

#[test]
fn cached_free_camera_and_strip_survive_resize_and_switch_back() {
    use cubarium_gpu::target::readback::ReadbackRing;
    let _queues = preview_queues();
    let (c, mut world, mut sink) = fixture();
    // Save the flat world before the wall exists, then load it over the
    // wall's map at the same dimensions using the app's save reader.
    let save = std::env::temp_dir().join(format!("shadow-map-flat-{}", std::process::id()));
    let (flora, fauna) = bare();
    cubarium_session::store::save_whole(&save, &world, &flora, &fauna).unwrap();
    for z in 6..10 {
        for y in 2..9 {
            set(&mut world, 4, y, z, Material::Rock);
        }
    }
    assert!(sink.stage_world(&world, &flora, &fauna));
    let strip = |sink: &mut VoxelGpuSink<Offscreen>| {
        let mut flight = ReadbackRing::new(&sink.gpu, sink.renderer.raster_size(), 1).unwrap();
        assert!(flight.submit_source(&sink.gpu, &mut sink.renderer, (), 0).unwrap());
        let mut pixels = Vec::new();
        flight.drain_source_rows(&sink.gpu, &mut sink.renderer, |_, rows| pixels = grab(rows)).unwrap();
        assert!(!pixels.is_empty());
        pixels
    };
    let fixed = strip(&mut sink);
    let host = manual_host("shadow-map");
    host.set_free(true);
    host.free_set_sync(true);
    let ticket = host.shared.warm_progress.begin();
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    host.shared.install(sink, proj, true, ticket).unwrap();
    let mut state = host.shared.sink.lock().unwrap().take().unwrap();
    let cam = CoreCamera::orthographic([5., 2., 8.], 0., 89., 12.);
    let off = free_cam::traced_four_samples();
    let on = CoreLook { sun: SunPath::Cached { include_ground: false, filtered: true }, shadow_tiles_per_frame: 1, ..off };
    let draw = |st: &mut SinkState, size, look| {
        host.free_set_size(size);
        host.with_free(|f| {
            f.rig = Some(FreeRig::new(cam));
            f.locked = false;
            f.collide = Collide::Off;
            f.look = look;
        });
        let mut frames = Vec::new();
        host.shared.present_free(st, &mut frames).unwrap();
        let last = frames.pop().expect("synchronous hosted frame");
        assert_eq!((last.width, last.height), size);
        assert_eq!(last.capture_view.unwrap().1, look.sun);
        assert_eq!(last.rgba.len(), (size.0 * size.1 * 4) as usize);
        let hit = st.sink.free_surface_at(size.0 / 2, size.1 / 2).unwrap().expect("centre terrain pick");
        (last.rgba, hit)
    };
    let before = draw(&mut state, SIZE, off);
    let cached = draw(&mut state, SIZE, on);
    assert_eq!(before.1, cached.1, "sun changed the picked surface");
    assert!(before.0 != cached.0, "fixture must exercise a visible shadow difference");
    let _small = draw(&mut state, (64, 48), on);
    assert!(strip(&mut state.sink) == fixed, "free camera wrote into the fixed strip");
    let after = draw(&mut state, SIZE, off);
    assert!(before == after, "frozen off frame or pick changed across the two views and resize");

    let _wall = draw(&mut state, SIZE, on);
    *host.shared.sink.lock().unwrap() = Some(state);
    let loaded = cubarium_session::store::load_save(&save).unwrap();
    let (_, _, mut replacement) = fixture();
    assert!(replacement.stage_world(&loaded.world, &loaded.flora, &loaded.fauna));
    host.shared.install(replacement, proj, true, host.shared.warm_progress.begin()).unwrap();
    let mut state = host.shared.sink.lock().unwrap().take().unwrap();
    let clear = draw(&mut state, SIZE, on);
    let unshadowed = CoreLook { sun: SunPath::Raster { coarse: true, terrain_ray: false, small: false, draw_only: true }, ..on };
    // Every upward ray from the top of this flat, empty world meets open
    // sky. Force the sun visible at all receivers as the independent control.
    let lit = draw(&mut state, SIZE, unshadowed);
    assert!(clear == lit, "the loaded flat floor has a caster-less shadow or wrong pick");
    std::fs::remove_dir_all(save).unwrap();
}

#[test]
fn map_default_setting_and_config_select_the_bench_look() {
    use cubarium_voxel::registry::SunShadows;
    let cfg: VoxelConfig = toml::from_str("").unwrap();
    let default = free_cam::app_look();
    assert_eq!(default.sun, SunPath::Cached { include_ground: false, filtered: true });
    assert!(default.shadow_hold_tiles && cfg.light.shadow_hold_tiles);
    assert_eq!(free_cam::sun_path(cfg.light.sun_shadows), default.sun);
    let explicit: VoxelConfig = toml::from_str("[light]\nsun_shadows = 'traced'").unwrap();
    assert_eq!(explicit.light.sun_shadows, SunShadows::Traced);
    assert_eq!(free_cam::sun_path(explicit.light.sun_shadows), SunPath::HardwarePlantMarch);
    assert!(toml::from_str::<VoxelConfig>("[light]\nsun_shadows = 'unknown'").is_err());
}

#[test]
fn map_default_live_setting_changes_shadow_edges_and_then_idles() {
    use cubarium_voxel::registry::SunShadows;
    let _queues = preview_queues();
    let (c, mut world, mut sink) = fixture();
    for z in 6..10 {
        for y in 2..9 { set(&mut world, 4, y, z, Material::Rock); }
    }
    assert!(sink.stage_world(&world, &bare().0, &bare().1));
    let host = manual_host("map-default-live");
    host.set_free(true);
    host.free_set_size(SIZE);
    host.free_set_sync(true);
    let cfg = VoxelConfig::default();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, 0, &c).unwrap();
    host.shared.install(sink, proj, true, host.shared.warm_progress.begin()).unwrap();
    host.with_free(|f| {
        f.rig = Some(FreeRig::new(CoreCamera::orthographic([5., 2., 8.], 0., 89., 12.)));
        f.locked = false;
        f.collide = Collide::Off;
    });
    let mut state = host.shared.sink.lock().unwrap().take().unwrap();
    let frame = |st: &mut SinkState| {
        let mut frames = Vec::new();
        host.shared.present_free(st, &mut frames).unwrap();
        frames.pop().expect("a changed sun submits a frame").rgba
    };
    let map = frame(&mut state);
    assert_eq!(host.sun_shadows(), SunShadows::Map);
    let n = state.sink.frames;
    for _ in 0..3 {
        assert_eq!(host.shared.present_free(&mut state, &mut Vec::new()).unwrap(), pace::Try::Idle);
    }
    assert_eq!(state.sink.frames, n);
    host.set_sun_shadows(SunShadows::Traced);
    let traced = frame(&mut state);
    host.set_sun_shadows(SunShadows::Map);
    assert_eq!(map.as_slice(), frame(&mut state).as_slice(), "the map returns on the same camera");
    // Locate a shadow boundary using an independent lit control. One neighbour
    // is darkened by the wall in the traced picture and the other is in sun.
    host.free_edit_look(|l| l.sun = SunPath::Raster { terrain_ray: false, coarse: true, small: false, draw_only: true });
    let lit = frame(&mut state);
    let pixel = |i: usize| 4*i..4*i+3;
    let darker = |i: usize| traced[pixel(i)].iter().zip(&lit[pixel(i)]).any(|(a,b)| a < b);
    let differs = |i: usize| map[pixel(i)] != traced[pixel(i)];
    assert!((0..map.len()/4).any(|i| (i % SIZE.0 as usize) + 1 < SIZE.0 as usize
        && darker(i) != darker(i+1) && (differs(i) || differs(i+1))), "sun settings must differ at a shadow edge");
}
