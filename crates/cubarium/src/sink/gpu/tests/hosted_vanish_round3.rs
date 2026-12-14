//! The owner's paused-edit rule on the hosted device. A fresh install of
//! exactly the edited layers is the pixel oracle, with the camera and clock held.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::figure::PlantDraw;
use cubarium_gpu::wgpu_backend::render_core::{Primary, SunPath};
use cubarium_voxel_flora::{Face, FaceDir, SpurPhase, VineSeed};

const SIZE: (u32, u32) = (160, 112);
const TICK: u64 = 20;

fn driver(fine: bool, emission: bool) -> Driver {
    driver_vt(fine, emission, true, true)
}

fn driver_vt(fine: bool, emission: bool, tex: bool, tiles: bool) -> Driver {
    driver_with_plant_draw(fine, emission, tex, tiles, None)
}

fn driver_with_plant_draw(fine: bool, emission: bool, tex: bool, tiles: bool, plants: Option<PlantDraw>) -> Driver {
    driver_configured(fine, emission, tex, tiles, plants, |_| {})
}

fn driver_configured(
    fine: bool,
    emission: bool,
    tex: bool,
    tiles: bool,
    plants: Option<PlantDraw>,
    configure: impl FnOnce(&mut crate::voxel::VoxelConfig),
) -> Driver {
    let manifest = crate::manifest_dir();
    let mut host = crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost::from(Hosted::new(HostedOptions {
        config: manifest.join("voxel.example.toml"),
        root: manifest.join("../.."),
        screen: SIZE,
        fps: 60.0,
        highlight_mix: 0.4,
    }).expect("headless hosted renderer"));
    host.shared.shutdown();
    let shared = Arc::get_mut(&mut host.shared).expect("only the test owns the renderer");
    shared.lane = PackLane::default();
    shared.quit.store(false, Ordering::SeqCst);
    shared.packing.store(true, Ordering::SeqCst);
    let cfg = &mut shared.cfg;
    // The renderer draws solid faces and plain vine cells when the textures are gone, so a
    // tree without them fails these tests on a wrong pixel; say what is missing instead.
    assert!(!(tex || tiles) || cfg.textures_dir.is_dir(),
        "input assets/voxel-textures is missing (looked in {}): the face textures and vine tiles \
         are tracked files, and a tree made without them cannot run this test",
        cfg.textures_dir.display());
    cfg.textures = tex;
    cfg.vine_tiles = tiles;
    cfg.lighting = crate::voxel::Lighting::Lit;
    cfg.light.emission = emission;
    cfg.light.emit_fade_s = 2.0;
    cfg.light.colour_fade_s = 2.0;
    cfg.light.sky_fade_s = 0.0;
    cfg.light.volumetric = false;
    cfg.light.flower_cycle = false;
    cfg.light.flower_nectar_glow = false;
    cfg.light.lantern_flicker = 0.0;
    cfg.light.candle_min = 1.0;
    cfg.plants.jitter = 0.0;
    if let Some(plants) = plants {
        cfg.figures.plants = plants;
        cfg.light.colour_fade_s = 0.0;
    }
    configure(cfg);
    host.set_fine_enabled(fine);
    host.set_free(true);
    host.free_set_size(SIZE);
    host.free_set_look(CoreLook { primary: Primary::Ray, sun: SunPath::March, ..Default::default() });
    let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap());
    let hook = LiveHook {
        shared: host.shared.clone(),
        proj: None,
        owed: false,
        copier: SnapshotCopier::new(host.shared.cfg.pack.pore_sweep),
        feed: crate::sink::gpu::voxel::feed::FieldFeed::new(pool),
        generation: 0,
        fed: false,
        ran: false,
    };
    Driver { host, hook, now: 0.0, check_meshes: false }
}

fn plot(wall: bool) -> Live {
    let mut live = Live::new(Topology::Ring);
    for _ in 0..TICK {
        live.world.advance_tick();
    }
    if wall {
        for x in 6..=24 {
            for y in 3..=7 {
                live.world.apply(Command::SetMaterial { x, y, z: 6, material: Material::Rock });
            }
        }
    }
    live
}

fn seconds(live: &Live) -> f64 {
    live.world.tick() as f64 / f64::from(cubarium_voxel::TICK_HZ)
}

fn first(d: &mut Driver, live: &Live, camera: CoreCamera) -> Vec<u8> {
    first_with(d, live, camera, |_| {})
}

fn first_with(d: &mut Driver, live: &Live, camera: CoreCamera, configure: impl FnOnce(&mut SinkState)) -> Vec<u8> {
    first_with_feed(d, live, camera, true, configure)
}

fn first_with_feed(d: &mut Driver, live: &Live, camera: CoreCamera, fed: bool, configure: impl FnOnce(&mut SinkState)) -> Vec<u8> {
    let _ = d.host.take_frame();
    d.install(live);
    d.host.shared.pose_worker.lock().unwrap().take();
    assert_eq!(d.hook.fed, fed, "fixture: the installed world's feed mode");
    {
        let mut guard = d.host.shared.sink.lock().unwrap();
        let st = guard.as_mut().unwrap();
        if std::env::var("MESA_VK_DEVICE_SELECT").as_deref() == Ok("10de:2b85!") {
            let info = st.sink.gpu.adapter.get_info();
            assert_eq!((info.vendor, info.device), (0x10de, 0x2b85));
        }
        configure(st);
    }
    d.at(seconds(live));
    // The first non-drawing pass creates the core's build job. Frame the first
    // visible image with the same camera as every comparison in the case.
    d.host.shared.present(false).unwrap();
    if let Some((gpu, layout, params)) = d.host.shared.core_job.lock().unwrap().take() {
        warm::build_core(&gpu, &layout, &params);
    }
    d.host.with_free(|f| {
        f.rig = Some(FreeRig::new(camera));
        f.locked = false;
        f.perspective = matches!(
            camera.projection,
            cubarium_gpu::wgpu_backend::render_core::Projection::Perspective { .. }
        );
        f.collide = Collide::Off;
    });
    picture(d, "first picture of a fresh install")
}

fn picture(d: &Driver, what: &str) -> Vec<u8> {
    let generation = d.hook.generation;
    for _ in 0..12 {
        if let Some(frame) = d.frame() && frame.free && frame.generation == generation {
            assert_eq!((frame.width, frame.height), SIZE);
            assert_eq!(frame.rgba.len(), (SIZE.0 * SIZE.1 * 4) as usize);
            return frame.rgba;
        }
    }
    panic!("{what}: no free picture after twelve presenter calls");
}

fn version(d: &mut Driver, live: &Live, ran: bool, now: f64) -> Vec<u8> {
    d.host.shared.present(false).unwrap();
    let _ = d.host.take_frame();
    let (world, flora, fauna) = (&live.world, &live.flora, &live.fauna);
    d.hook.period(world, flora, fauna, true, HookClock {
        tick: world.tick(), stepped: u64::from(ran), speed: 1.0, paused: !ran,
    });
    d.at(now);
    d.pack_posted();
    picture(d, "picture of the adopted version")
}

fn changed(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(a, b)| a != b).count()
}

fn dump(what: &str, pictures: &[(&str, &[u8])]) {
    let Some(dir) = std::env::var_os("CUBARIUM_VANISH_DUMP") else { return };
    let stem: String = what.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    for (name, rgba) in pictures {
        let path = std::path::Path::new(&dir).join(format!("{stem}-{name}.png"));
        let img = crate::voxel::textures::Image { w: SIZE.0, h: SIZE.1, rgba: rgba.to_vec() };
        crate::voxel::textures::write_png(&path, &img).expect("the picture written");
    }
}

fn same(a: &[u8], b: &[u8], what: &str) {
    let n = changed(a, b);
    if n != 0 {
        dump(what, &[("actual", a), ("reference", b)]);
    }
    assert_eq!(n, 0, "{what}: {n} differing pixels");
}

fn saved(live: &Live) -> (u64, Vec<u8>, Vec<u8>, Vec<u8>) {
    (live.world.tick(), live.world.save(), cubarium_voxel_flora::snapshot::encode(&live.flora), live.fauna.save())
}

fn edit_case(
    d: &mut Driver,
    mut live: Live,
    camera: CoreCamera,
    edit: impl FnOnce(&mut Live),
    what: &str,
) {
    let base = first(d, &live, camera);
    edit(&mut live);
    let before_draw = saved(&live);
    let edited = version(d, &live, false, seconds(&live));
    assert!(before_draw == saved(&live), "{what}: drawing changed the tick or a saved layer");
    let reference = first(d, &live, camera);
    if changed(&base, &reference) == 0 {
        dump(what, &[("base", &base), ("edited", &edited), ("reference", &reference)]);
    }
    assert!(changed(&base, &reference) > 0, "{what}: the edit must be visible in the fixture");
    same(&edited, &reference, what);
}

fn vine(live: &mut Live, x: u32) -> (u64, Face) {
    let face = Face::new(x, 3, 6, FaceDir::NegZ);
    let id = live.flora.seed_vine(&live.world, VineSeed {
        root: Site { x, y: 2, z: 5 }, first: face, reserve: 20.0, lineage: None,
    }).expect("fixture: seed on the front of the wall");
    (id, face)
}

fn flower(live: &mut Live, face: Face) {
    assert!(live.flora.set_spur(face, SpurPhase::Flower, 0.1), "fixture: open the flower");
}

fn darken(live: &mut Live, face: Face) {
    assert!(live.flora.set_spur(face, SpurPhase::Fruit, 0.1), "fixture: flower turns to fruit");
}

fn ripe(live: &mut Live, x: i64) {
    ripe_with(live, x, FloraConfig::default());
}

/// A ripe bloomcrown at `x` on `cfg`'s plant library ([`ripe`]'s, on another voxel size).
fn ripe_with(live: &mut Live, x: i64, mut cfg: FloraConfig) {
    cfg.founder_wood_fractions = [1.0; 5];
    let sc = cfg.species_mut(Species::Bloomcrown);
    sc.pollination_floor = 1.0;
    sc.flower_s = 0.0;
    sc.fruit_rest_s = 0.0;
    sc.fruit_drop_s = 1.0e9;
    sc.fruit_per_s = sc.fruit_cap.max(1.0e-6) * 10.0;
    let wood = sc.wood_max;
    live.flora = Flora::new(cfg);
    assert!(live.flora.apply(&live.world, PlantCommand::Seed { x, z: 5, species: Species::Bloomcrown, wood }));
    live.flora.stagger_founder_crops(&live.world);
}

fn wall_camera() -> CoreCamera {
    CoreCamera::orthographic([15.5, 4.0, 5.5], 0.0, 22.0, 13.0)
}

fn plant_pixel(d: &Driver, cell: [u32; 3]) -> Option<usize> {
    let guard = d.host.shared.sink.lock().unwrap();
    let sink = &guard.as_ref().unwrap().sink;
    sink.core.as_ref().unwrap().0.read_surface(&sink.gpu).unwrap().into_iter()
        .position(|raw| SurfaceHit::decode(raw).is_some_and(|h| h.kind == 2 && h.cell == cell))
}

fn front_pixel(camera: CoreCamera, cell: [u32; 3]) -> usize {
    let p = camera.view(SIZE).project([cell[0] as f32 + 0.5, cell[1] as f32 + 0.5, cell[2] as f32], SIZE).unwrap();
    p[1] as usize * SIZE.0 as usize + p[0] as usize
}

/// Scope the existing test switch that sends a world down the CPU pack path.
struct CpuVinePack;

impl CpuVinePack {
    fn enter() -> Self {
        NO_FEED.with(|c| c.set(true));
        Self
    }
}

impl Drop for CpuVinePack {
    fn drop(&mut self) {
        NO_FEED.with(|c| c.set(false));
    }
}

#[test]
fn vine_cells_core_only_follow_cover_through_pack_and_reload() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    for (fed, tiles) in [(true, true), (true, false), (false, true)] {
        let _cpu = (!fed).then(CpuVinePack::enter);
        // Show CPU stamps directly. The fed cases use the app's plant pass and
        // the volume composed from its instance and mark lists.
        let mut d = driver_with_plant_draw(false, false, false, tiles, (!fed).then_some(PlantDraw::Stamped));
        d.host.set_core_only(true);
        let camera = wall_camera();
        let mut live = plot(true);
        let install = |d: &mut Driver, live: &Live| first_with_feed(d, live, camera, fed, |_| {});
        let bare = install(&mut d, &live);
        assert!(plant_pixel(&d, [10, 3, 5]).is_none());
        let (id, _) = vine(&mut live, 10);
        let seeded = version(&mut d, &live, false, seconds(&live));
        assert!(changed(&bare, &seeded) > 0, "a plain vine appears with tiles={tiles}, fed={fed}");

        let p = plant_pixel(&d, [10, 3, 5]).expect("the seed face draws the cell in front of the wall");
        assert_ne!(&bare[p * 4..p * 4 + 4], &seeded[p * 4..p * 4 + 4]);
        if fed {
            d.host.free_set_pointer(Some((p as u32 % SIZE.0, p as u32 / SIZE.0)), 0.0);
            for _ in 0..3 {
                let _ = d.frame();
            }
            let pick = d.host.free_pick().expect("a pick on the vine");
            assert_eq!(pick.hit.expect("a vine surface").cell, [10, 3, 5]);
            assert_eq!(pick.stand, None);
            d.host.free_set_pointer(None, 0.0);
        }

        let upper = Face::new(10, 4, 6, FaceDir::NegZ);
        assert!(live.flora.cover_face(&live.world, id, upper, 1.0));
        let grown = version(&mut d, &live, false, seconds(&live));
        assert!(changed(&seeded, &grown) > 0, "a newly covered face appears");
        let p = plant_pixel(&d, [10, 4, 5]).expect("growth draws the upper cell") * 4;
        assert_ne!(&seeded[p..p + 4], &grown[p..p + 4], "growth draws the upper cell");
        assert!(live.flora.crop(upper, live.flora.config().latticevine.leaf_mass).is_some());
        let cropped = version(&mut d, &live, false, seconds(&live));
        assert_ne!(&grown[p..p + 4], &cropped[p..p + 4], "leaf loss changes the vine cell");

        let (_, world, flora, fauna) = saved(&live);
        let (world, flora, fauna) = cubarium_voxel_sim::saved::decode(&world, &flora, &fauna, &[]).unwrap();
        live = Live { world, flora, fauna };
        let reloaded = install(&mut d, &live);
        assert_ne!(&seeded[p..p + 4], &reloaded[p..p + 4], "mid-run save reload restores the cropped vine");
        assert!(plant_pixel(&d, [10, 4, 5]).is_some());
        d.host.set_core_only(false);
        d.host.set_free(false);
        assert!(d.host.free_on(), "a staged plain-vine volume stays core-only");

        live.world.apply(Command::SetMaterial { x: 10, y: 2, z: 5, material: Material::Air });
        live.world.advance_tick();
        live.flora.step(&mut live.world);
        assert!(live.flora.view().cover.vines().is_empty(), "loss of root support kills the vine on this tick");
        assert!(live.flora.view().cover.face_draws().next().is_none());
        let dead = version(&mut d, &live, true, seconds(&live));
        assert!(changed(&cropped, &dead) > 0, "the next version drops the dead vine");
        assert_ne!(&reloaded[p..p + 4], &dead[p..p + 4], "the next frame has no vine at the upper face");
        assert!(plant_pixel(&d, [10, 4, 5]).is_none());
        assert!(plant_pixel(&d, [10, 3, 5]).is_none());
        eprintln!("vine cells fed={fed} tiles={tiles}: {} seed, {} growth, {} crop pixels changed",
            changed(&bare, &seeded), changed(&seeded, &grown), changed(&grown, &cropped));
    }
}

#[test]
fn vine_cells_core_only_yield_the_cell_to_a_stand() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver_vt(false, false, false, true);
    d.host.set_core_only(true);
    let mut live = plot(false);
    let camera = wall_camera();
    let bare = first(&mut d, &live, camera);
    ripe(&mut live, 10);
    let plant = first(&mut d, &live, camera);
    assert!(changed(&bare, &plant) > 0);
    let depth = live.world.config().depth;
    let ([x, y, z], stand, _) = d.expanded().into_iter()
        .find(|&([_, _, z], _, scale)| z + 1 < depth && scale > 0.0)
        .expect("the feed draws cells of the live stand");
    live.world.apply(Command::SetMaterial { x: x.into(), y, z: z + 1, material: Material::Rock });
    let plant = first(&mut d, &live, camera);
    live.flora.seed_vine(&live.world, VineSeed {
        root: Site { x, y, z: z + 1 }, first: Face::new(x, y, z + 1, FaceDir::NegZ), reserve: 20.0, lineage: None,
    }).expect("a vine on the face behind the stand");
    let blocked = version(&mut d, &live, false, seconds(&live));
    let p = front_pixel(camera, [x, y, z]) * 4;
    assert_eq!(&plant[p..p + 4], &blocked[p..p + 4], "the vine behind the stand leaves its pixel alone");
    assert!(plant_pixel(&d, [x, y, z]).is_none(), "the resolved volume hides the blocked vine glyph");
    assert!(d.expanded().iter().any(|&(cell, id, scale)| cell == [x, y, z] && id == stand && scale > 0.0));
}

#[test]
fn vine_cells_shared_sink_keeps_the_fixed_tiles_and_free_picture() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let _cpu = CpuVinePack::enter();
    let mut d = driver_vt(false, false, false, true);
    let mut live = plot(true);
    let camera = wall_camera();
    let mut shared = |live: &Live| {
        d.host.set_free(true);
        let free = first_with_feed(&mut d, live, camera, false, |_| {});
        assert!(plant_pixel(&d, [10, 3, 5]).is_none(), "the shared free camera skips tile marks");
        d.host.set_free(false);
        let fixed = (0..12).find_map(|_| d.frame().filter(|fr| !fr.free && fr.generation == d.hook.generation))
            .expect("a shared sink also draws a fixed frame");
        (free, fixed)
    };
    vine(&mut live, 10);
    let (free, fixed) = shared(&live);
    if let Some(dir) = std::env::var_os("CUBARIUM_VANISH_DUMP") {
        let dir = std::path::Path::new(&dir);
        std::fs::write(dir.join("shared-free.rgba"), &free).unwrap();
        std::fs::write(dir.join("shared-fixed.rgba"), &fixed.rgba).unwrap();
    }
    live.flora.clear_vines_at(Site { x: 10, y: 2, z: 5 });
    let (_, bare_fixed) = shared(&live);
    assert_eq!((fixed.width, fixed.height), (bare_fixed.width, bare_fixed.height));
    assert!(changed(&bare_fixed.rgba, &fixed.rgba) > 0, "the fixed view still draws the vine as tiles");
}

#[test]
fn vanish_device_still_vine_tiles_match_fresh_install() {
    let _queues = crate::sink::gpu::light::preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    // The vine as the free camera draws it: plain cells. With its tile layer on (`textures`
    // or `vine_tiles`) this hosted free camera draws no vine at all (a fresh install with the
    // vine and one without are the same picture, EDITOR-VANISH-FIX4), so no edit to it could
    // show; the tile cross-fade's still rule is held by the encoder's own test.
    let mut d = driver_vt(false, false, false, false);
    let camera = wall_camera();

    let mut live = plot(true);
    let (id, face) = vine(&mut live, 10);
    let upper = Face::new(10, 4, 6, FaceDir::NegZ);
    edit_case(&mut d, live, camera, |l| {
        assert!(l.flora.cover_face(&l.world, id, upper, 1.0));
    }, "paused face gained (including changed neighbour tile)");

    let mut live = plot(true);
    vine(&mut live, 10);
    edit_case(&mut d, live, camera, |l| {
        l.flora.clear_sites(&l.world, &[Site { x: 10, y: 2, z: 5 }]);
    }, "paused face lost");

    // A face's leaf turned to flower is not drawn in plain cells (nor, without emission, any
    // other way here): the flower's paused glow is the flowers' test's, and the tile's change
    // at once on a still version is the encoder's (`vanish_encoder_vine_tile_changes_at_once_..`).
    let _ = face;
}

#[test]
fn vanish_device_still_bloomcrown_glow_matches_fresh_install() {
    let _queues = crate::sink::gpu::light::preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let camera = CoreCamera::orthographic([15.5, 4.0, 5.5], 0.0, 32.0, 13.0);
    for fine in [false, true] {
        let mut d = driver(fine, true);
        let mut live = plot(false);
        ripe(&mut live, 10);
        let id = live.flora.view().stands[0].id;
        edit_case(&mut d, live, camera, |l| {
            l.flora.remove_stand(&l.world, id).expect("remove the ripe stand");
        }, &format!("fine {fine}: emitter removed"));
        edit_case(&mut d, plot(false), camera, |l| ripe(l, 10), &format!("fine {fine}: emitter added"));
        let mut live = plot(false);
        ripe(&mut live, 10);
        edit_case(&mut d, live, camera, |l| {
            l.flora.remove_stand(&l.world, l.flora.view().stands[0].id).unwrap();
            let wood = l.flora.config().species(Species::Bloomcrown).wood_max;
            assert!(l.flora.apply(&l.world, PlantCommand::Seed { x: 20, z: 5, species: Species::Bloomcrown, wood }));
            l.flora.stagger_founder_crops(&l.world);
        }, &format!("fine {fine}: emitter moved"));
    }
}

#[test]
fn vanish_device_still_vine_flowers_match_fresh_install() {
    let _queues = crate::sink::gpu::light::preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    for fine in [false, true] {
        let mut d = driver(fine, true);
        let mut live = plot(true);
        let (_, a) = vine(&mut live, 10);
        edit_case(&mut d, live, wall_camera(), |l| flower(l, a), "paused flower added");

        let mut live = plot(true);
        let (_, a) = vine(&mut live, 10);
        flower(&mut live, a);
        edit_case(&mut d, live, wall_camera(), |l| darken(l, a), "paused flower removed");

        let mut live = plot(true);
        let (_, a) = vine(&mut live, 10);
        let (_, b) = vine(&mut live, 20);
        flower(&mut live, a);
        edit_case(&mut d, live, wall_camera(), |l| {
            darken(l, a);
            flower(l, b);
        }, "paused flower moved");
    }
}

#[test]
fn vanish_device_ripe_fine_plant_draws_from_the_first_frame() {
    let _queues = crate::sink::gpu::light::preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true, false);
    // The close fine model is the subject: without it the renderer draws the bloomcrown
    // without it, fine on and off are the same picture, and nothing here can be checked
    // (EDITOR-VANISH-FIX5). It is a tracked game file, so a missing one is a failure, not a
    // skip. FINE-PLANTS-9: the fine plants' models (assets/voxel-models/fine, one file a
    // species) are baked for 125 mm voxels, and a world of another size draws its plants
    // coarse: the plot is a 125 mm one, its bloomcrown of that size's plant library.
    let models = d.host.shared.cfg.render.fine.plants_dir.clone();
    assert!(models.join("bloomcrown.fvp").exists(), "no fine bloomcrown models in {} (a tracked game file)", models.display());
    let mut live = plot(false);
    // The plot's ground (`Live::new`'s three layers) on 125 mm voxels, at the plot's tick.
    let mut world = World::empty(cubarium_voxel::Config { voxel_m: 0.125, ..live.world.config().clone() });
    let c = world.config().clone();
    for z in 0..c.depth {
        for x in 0..c.width {
            for (y, material) in [(0, Material::Bedrock), (1, Material::Rock), (2, Material::Soil)] {
                world.apply(Command::SetMaterial { x: x.into(), y, z, material });
            }
        }
    }
    while world.tick() < live.world.tick() {
        world.advance_tick();
    }
    live.world = world;
    ripe_with(&mut live, 10, FloraConfig::for_voxel_size(0.125));
    let cam = CoreCamera::orthographic([10.5, 4.0, 5.5], 0.0, 22.0, 7.0);
    let fresh = first(&mut d, &live, cam);
    let paused = version(&mut d, &live, false, seconds(&live));
    same(&fresh, &paused, "first frame vs paused no-change version");
    // One running tick without a scene change still draws the close fine model. Not as the
    // first frame's picture pixel for pixel: a running version's picture changes with the
    // simulation's time, so two running ticks differ from each other (1,226 px over the
    // plant, fine on), as one does from a fresh install with fine models off (2,070 px) and
    // with no plant at all (890 px, the plot's near edge), while fresh installs of ticks t
    // and t + 2 are the same picture (EDITOR-VANISH-FIX4). What a tick must not change is the
    // model: the close fine one stays.
    live.world.advance_tick();
    let ran = version(&mut d, &live, true, seconds(&live));
    d.host.set_fine_enabled(false);
    // The read-back ring hands a picture over a presenter pass after it was drawn, so one
    // drawn before the switch (fine on) can still be waiting. Drop it, as `version` does, so
    // the picture compared is drawn after the switch.
    d.host.shared.present(false).unwrap();
    let _ = d.host.take_frame();
    let ran_far = picture(&d, "the running tick in the far model only");
    let far = first(&mut d, &live, cam);
    dump("ripe fine plant", &[("first", &fresh), ("ran", &ran), ("ran-far", &ran_far), ("far", &far)]);
    // The fixture first: if the first frame lacked the fine model, the tick's check below
    // could only fail, and say the wrong thing.
    assert!(changed(&far, &fresh) > 0, "fixture: the first frame really used the close fine model");
    assert!(changed(&ran_far, &ran) > 0, "one running tick drew the close fine model");
}

#[test]
fn vanish_device_pause_preserves_an_existing_vine_and_glow_ramp() {
    let _queues = crate::sink::gpu::light::preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(false, true);
    let mut live = plot(true);
    let (_, face) = vine(&mut live, 10);
    let camera = CoreCamera::orthographic([10.5, 3.5, 5.5], 0.0, 22.0, 5.0);
    let bare = first(&mut d, &live, camera);
    live.world.advance_tick();
    flower(&mut live, face);
    let start = seconds(&live);
    let _ = version(&mut d, &live, true, start);
    // The world runs on for a second with no scene change and pauses there: the newest
    // version is of the paused tick, and the frame clock stands at it, as in the app (the
    // presenter's clock never runs more than a tick past the newest version it adopted). The
    // ramps begun at `start` are part way. (Holding the clock twenty ticks past the version
    // instead, a state the app cannot reach, any later version redraws the ramps otherwise,
    // still or running alike: EDITOR-VANISH-FIX4.)
    for _ in 0..cubarium_voxel::TICK_HZ / 2 {
        live.world.advance_tick();
    }
    let _ = version(&mut d, &live, true, seconds(&live));
    for _ in 0..cubarium_voxel::TICK_HZ / 2 {
        live.world.advance_tick();
    }
    let mid = seconds(&live);
    let halfway = version(&mut d, &live, true, mid);
    assert!(changed(&halfway, &bare) > 0, "fixture: the running change is visible");
    // Hidden behind the wall and outside the camera. Its edit still causes
    // a new snapshot at the same clock, like a distant paused player edit.
    live.world.apply(Command::SetMaterial { x: 27, y: 3, z: 10, material: Material::Rock });
    let edited = version(&mut d, &live, false, mid);
    same(&edited, &halfway, "an unrelated still version preserves the running transition");
    // A frame drawn before the clock moves may still be on its way: dropped (as `version`
    // does), and the picture drawn again at the new clock.
    d.host.shared.present(false).unwrap();
    let _ = d.host.take_frame();
    d.at(start + 2.0);
    d.host.shared.sink.lock().unwrap().as_mut().unwrap().free_drawn = None;
    let settled = picture(&d, "both running ramps finished");
    assert!(changed(&settled, &halfway) > 0, "fixture: the paused picture was intermediate");
}

fn place_lantern(l: &mut Live, x: i64) -> u64 {
    use cubarium_voxel_fauna::{Command as AnimalCommand, Founder, StartingStores, State};
    assert!(l.fauna.apply(&l.world, AnimalCommand::IntroduceFounder {
        x, z: 5, founder: Founder::Lanternjaw, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    let id = l.fauna.view().animals[0].id;
    let mut a = l.fauna.body_mut(id);
    a.founder_state.lure = 1.0;
    a.state = State::Walking;
    id
}

fn lantern_edit(d: &mut Driver, mut live: Live, camera: CoreCamera, edit: impl FnOnce(&mut Live), what: &str) {
    let base = first(d, &live, camera);
    let library = d.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.packer.models.clone();
    let mut producer = animal_poses::Producer::new(&d.host.shared.cfg, live.world.config(), library);
    let initial = producer.initial(live.world.tick(), live.fauna.view());
    if !live.fauna.view().animals.is_empty() {
        assert!(!initial.emitters.is_empty(), "fixture: the Lanternjaw has an active lure");
    }
    edit(&mut live);
    let before = saved(&live);
    producer.publish_test_edit(&d.host.shared.poses, d.hook.generation, live.world.tick(), live.fauna.view());
    for _ in 0..4 {
        d.frame();
    }
    {
        let guard = d.host.shared.sink.lock().unwrap();
        let st = guard.as_ref().unwrap();
        assert_eq!(st.poses.sequence(), 2, "the paused pose edit was applied");
        let emitters = &st.sink.feed_world.as_ref().unwrap().animal_emitters;
        assert_eq!(emitters.is_empty(), live.fauna.view().animals.is_empty(), "the edited roster's lure");
    }
    // Force one readback of the applied pose if the renderer now has no
    // further work on the held clock.
    d.host.shared.sink.lock().unwrap().as_mut().unwrap().free_drawn = None;
    let edited = picture(d, what);
    assert!(before == saved(&live), "drawing the pose changed the saved world");
    let fresh = first(d, &live, camera);
    assert!(changed(&fresh, &base) > 0, "{what}: fixture has a visible change");
    same(&edited, &fresh, what);
}

#[test]
fn vanish_device_still_lanternjaw_lure_matches_fresh_install() {
    let _queues = crate::sink::gpu::light::preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let camera = CoreCamera::orthographic([15.5, 4.0, 5.5], 0.0, 32.0, 13.0);
    for fine in [false, true] {
        let mut d = driver(fine, true);
        lantern_edit(&mut d, plot(false), camera, |l| {
            place_lantern(l, 10);
        }, "paused luminous animal added");

        let mut live = plot(false);
        let id = place_lantern(&mut live, 10);
        lantern_edit(&mut d, live, camera, |l| {
            l.fauna.remove_body(id).unwrap();
        }, "paused luminous animal removed");

        let mut live = plot(false);
        let id = place_lantern(&mut live, 10);
        lantern_edit(&mut d, live, camera, |l| {
            let distance = 8.0 * l.world.config().voxel_m;
            l.fauna.body_mut(id).pose.x += distance;
        }, "paused luminous animal moved");
    }
}

#[test]
fn vanish_device_first_frame_of_nonfine_scene_matches_main_install_inputs() {
    let _queues = crate::sink::gpu::light::preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true, true);
    let mut live = plot(true);
    let (_, face) = vine(&mut live, 8);
    flower(&mut live, face);
    live.seed(19, 2, Species::Vaulttree);
    let cam = CoreCamera::orthographic([15.0, 4.5, 4.0], 0.0, 30.0, 12.0);
    let current = first(&mut d, &live, cam);
    // Main's split_fed called split_with before populating either of these
    // fields. Its fresh Packer supplies None / empty. For this first frame
    // there are no posts, and the fixture has no eligible fine plant or animal.
    let main_inputs = first_with(&mut d, &live, cam, |state| {
        state.sink.packer.fed_plants = None;
        state.sink.packer.fine_bloomcrowns.clear();
    });
    same(&current, &main_inputs, "first-frame terrain, non-fine plant, vine and light");
}


#[path = "vine_cells_independent.rs"]
mod vine_cells_independent;

/// FINE-ASIDE: the fine models' static list made on the lister.
#[path = "fine_aside_tests.rs"]
mod fine_aside_tests;

/// FINE-ASIDE: the independent test pass of the fine models' static list on the lister.
#[path = "fine_aside_indep_tests.rs"]
mod fine_aside_indep_tests;
