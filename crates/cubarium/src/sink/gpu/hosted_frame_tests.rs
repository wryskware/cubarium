//! FRAME-TESTS (RENDER-TESTS-B): independent checks of APP-FRAME, the free camera's frame
//! handoff (`free_cam.rs`: `FreeFlight`, `free_submit`, `free_poll`; `hosted.rs`:
//! `present_free`), its dirty-brick wiring into the render core, the eye kept above the
//! terrain, and the core pipelines' claim given up at shutdown (`warm::release_core`).
//! Oracles: the synchronous path (`free_frame`, the app's fallback) drawing the same view;
//! a fresh sink drawing the edited world from scratch; the terrain's column tops read off the
//! world by hand; the store's own states. GPU tests need a device; most skip without one.
//! Viewer-control pictures are 256 x 128, the rest at most 96 x 64. Waits poll a condition
//! against a deadline (the hosted presenter runs on its
//! own thread), never a guessed sleep.
#![forbid(unsafe_code)]

use super::super::super::light::preview_queues;
use super::super::warm::warm_tests::stage_of;
use super::*;
use crate::voxel::Lighting;
use cubarium_gpu::wgpu_backend::render_core::{CoreView, SunPath};
use cubarium_voxel::{Command, Config, Material};
use cubarium_voxel_fauna::FaunaConfig;
use cubarium_voxel_flora::FloraConfig;
use free_cam::FREE_RING;

const SIZE: (u32, u32) = (96, 64);

/// DIG-PATH-TESTS: frames after digs and pours on the patch path.
#[path = "hosted_frame_dig_path_tests.rs"]
mod dig_path;

/// RB-UNTANGLE: frames after packets prepared off the presenter and adopted.
#[path = "hosted_frame_split_tests.rs"]
mod split;

#[path = "hosted_frame_rb_untangle_tests.rs"]
mod rb_untangle;

#[path = "hosted_frame_rb3_independent_tests.rs"]
mod rb3_gpu;

/// VRAM-FIT: the presenter's fit when allocations fail for a while, end to end.
#[path = "hosted_fit_tests.rs"]
mod fit;

/// STEP4-MEASURE-TESTS: the presenter's one counted frame.
#[path = "hosted_count_tests.rs"]
mod count;

/// TAA-TESTS: the image filter's config switch reaches the free camera.
#[path = "hosted_taa_independent_tests.rs"]
mod taa_independent;

fn bare() -> (Flora, Fauna) {
    (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()))
}

fn set(world: &mut World, x: u32, y: u32, z: u32, material: Material) {
    world.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
}

/// A lit offscreen sink for `c`'s world (the sky plane baked at once, no fade).
fn lit_sink(c: &Config) -> Option<VoxelGpuSink<Offscreen>> {
    let mut cfg = VoxelConfig {
        px_per_voxel: 4,
        textures: false,
        vine_tiles: false,
        lighting: Lighting::Lit,
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        ..VoxelConfig::default()
    };
    cfg.light.volumetric = false;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
    match VoxelGpuSink::offscreen_with(&cfg, proj, None, OffscreenOptions::default()) {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            None
        }
    }
}

/// Stage `world` and its sky plane (staged again until the plane is in), the clock held.
fn stage(sink: &mut VoxelGpuSink<Offscreen>, world: &World) {
    let (flora, fauna) = bare();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let staged = sink.stage_world(world, &flora, &fauna);
        if staged && !sink.light_pending() {
            sink.set_clock(0, 0.0);
            return;
        }
        assert!(Instant::now() < deadline, "the world and its sky plane were never staged");
        sink.wait_sky(Duration::from_millis(20));
    }
}

/// Floor, a stepped rock plateau over the low x, a few pillars and a pool: views from
/// different turns see different pictures.
fn terrain(c: &Config) -> World {
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    for z in 0..c.depth {
        for x in 0..10 {
            for y in 2..2 + (x / 2).min(4) + 1 {
                set(&mut world, x, y, z, Material::Rock);
            }
        }
    }
    for (x, z, h) in [(20u32, 4u32, 7u32), (26, 11, 5), (14, 13, 9), (30, 2, 3)] {
        for y in 2..h {
            set(&mut world, x, y, z, Material::Rock);
        }
    }
    let full = c.voxel_volume() * 2.0;
    for z in 6..10 {
        for x in 16..24 {
            world.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: full });
        }
    }
    world
}

/// The app's look on the march (the hardware sun is RTX-APP's own tests').
fn look() -> CoreLook {
    CoreLook { sun: SunPath::March, ..CoreLook::four_samples() }
}

fn grab(rows: cubarium_gpu::wgpu_backend::ReadbackRows<'_>) -> Vec<u8> {
    let mut b = Vec::new();
    rows.copy_into(&mut b);
    b
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p != q).count()
}

/// **The asynchronous ring hands frames over in the order submitted, each whole and of its
/// own view, as the synchronous fallback draws it.** Five views (pairwise different pictures)
/// drawn by `free_frame` give the references (drawn twice, the same: the oracle is
/// deterministic). Then through one flight: two frames submitted with nothing polled are both
/// taken and a third is refused (a ring of two: frame N maps while N+1 draws), and its meta
/// is never handed over; the rest go in as the ring frees, polled without waiting, then
/// drained. The frames handed over are 0, 1, 2, 3, 4 in that order, each byte-equal to its own
/// view's reference. A new picture size with frames of the old one in flight drops those and
/// hands over only the new size's, whole. Rejects a ring that reorders, repeats or skips
/// frames, hands over a frame read before its draw finished (torn) or the slot's previous
/// frame (stale), or one of the old size after a resize.
#[test]
fn free_frames_arrive_in_order_whole_and_as_the_sync_path_draws_them() {
    let _queues = preview_queues();
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let Some(mut sink) = lit_sink(&c) else { return };
    let world = terrain(&c);
    stage(&mut sink, &world);
    let views: Vec<CoreView> = [0.0f32, 70.0, 140.0, 210.0, 280.0]
        .iter()
        .map(|&yaw| CoreCamera::perspective([16.0, 3.0, 8.0], yaw, 35.0, free_cam::FOV_Y_DEG, 30.0).view(SIZE))
        .collect();
    let refs: Vec<Vec<u8>> = views.iter().enumerate().map(|(i, v)| sink.free_frame(v, look(), SIZE, i == 0).unwrap().rgba).collect();
    for (i, r) in refs.iter().enumerate() {
        assert_eq!(r.len(), (SIZE.0 * SIZE.1 * 4) as usize);
        for j in 0..i {
            assert!(differing(r, &refs[j]) > 200, "views {j} and {i} draw nearly the same picture: the fixture cannot tell frames apart");
        }
    }
    assert_eq!(sink.free_frame(&views[0], look(), SIZE, false).unwrap().rgba, refs[0], "the same view drawn twice differs");

    let mut flight = FreeFlight::<usize>::default();
    let mut got: Vec<(usize, Vec<u8>)> = Vec::new();
    for (i, view) in views.iter().enumerate().take(FREE_RING) {
        assert!(sink.free_submit(&mut flight, view, look(), SIZE, false, i).unwrap().submitted, "frame {i} refused with room in the ring");
    }
    assert_eq!(flight.in_flight(), FREE_RING);
    let refused = sink.free_submit(&mut flight, &views[FREE_RING], look(), SIZE, false, 99).unwrap();
    assert!(!refused.submitted, "a frame taken while {FREE_RING} are in flight unread");
    let mut next = FREE_RING;
    while next < views.len() {
        sink.free_poll(&mut flight, false, |m, rows, _, _| got.push((m, grab(rows)))).unwrap();
        if sink.free_submit(&mut flight, &views[next], look(), SIZE, false, next).unwrap().submitted {
            next += 1;
        } else {
            sink.free_poll(&mut flight, true, |m, rows, _, _| got.push((m, grab(rows)))).unwrap();
        }
    }
    sink.free_poll(&mut flight, true, |m, rows, _, _| got.push((m, grab(rows)))).unwrap();
    assert_eq!(flight.in_flight(), 0, "frames left in flight after the drain");
    let order: Vec<usize> = got.iter().map(|g| g.0).collect();
    assert_eq!(order, (0..views.len()).collect::<Vec<_>>(), "the order frames were handed over in");
    for (i, rgba) in &got {
        assert_eq!(rgba.len(), refs[*i].len(), "frame {i} is not whole");
        let like: Vec<usize> = (0..refs.len()).filter(|&j| refs[j] == *rgba).collect();
        assert!(*rgba == refs[*i], "frame {i} differs from its own view's synchronous frame in {} px (equal to the references of {like:?})", differing(rgba, &refs[*i]));
    }

    // A resize with frames in flight.
    let small = (64u32, 48u32);
    let small_view = CoreCamera::perspective([16.0, 3.0, 8.0], 0.0, 35.0, free_cam::FOV_Y_DEG, 30.0).view(small);
    let small_ref = sink.free_frame(&small_view, look(), small, false).unwrap().rgba;
    let mut flight = FreeFlight::<usize>::default();
    for (i, view) in views.iter().enumerate().take(FREE_RING) {
        assert!(sink.free_submit(&mut flight, view, look(), SIZE, false, i).unwrap().submitted);
    }
    assert!(sink.free_submit(&mut flight, &small_view, look(), small, false, 7).unwrap().submitted, "the new size's frame is taken at once");
    let mut after = Vec::new();
    sink.free_poll(&mut flight, true, |m, rows, _, _| after.push((m, grab(rows)))).unwrap();
    let metas: Vec<usize> = after.iter().map(|a| a.0).collect();
    assert_eq!(metas, vec![7], "after the resize only the new size's frame is handed over");
    assert!(after[0].1 == small_ref, "the new size's frame differs from its synchronous frame");
}

/// **An edit reaches the next asynchronous frame, as a fresh renderer draws the edited
/// world**, with the slicer cut (its per-cell sky fan) and the water's surfaces in view. First
/// water poured onto the dry floor and the pool topped up (a change the pack carries as 8^3
/// bricks): the next frame's upload patches the core's bricks under them (some tiles, not a
/// whole rebuild). Then a rock dropped into the pool, a cell dug from the plateau under the
/// cut and one built on it. After each, the frame handed over is byte-equal to a new sink's
/// synchronous frame of the edited world, and the edit shows (the frame before differs from
/// it); on the app's mesh primary and the ray reference. Rejects the patch not reaching the
/// picture, the meshes, the slicer's fan or the water's quads kept from before the edit, and
/// an edit visible only a frame later.
#[test]
fn an_edit_reaches_the_next_async_frame_as_a_fresh_renderer_draws_it() {
    let _queues = preview_queues();
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let full = c.voxel_volume() * 2.0;
    let pour = |world: &mut World| {
        for (x, z) in [(26u32, 12u32), (27, 12), (26, 13), (12, 3)] {
            world.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: full });
        }
        for x in 17..20 {
            world.apply(Command::AddWater { x: i64::from(x), y: 3, z: 7, volume_m3: full });
        }
    };
    let dig = |world: &mut World| {
        set(world, 19, 2, 8, Material::Rock);
        set(world, 6, 5, 9, Material::Air);
        set(world, 6, 4, 9, Material::Air);
        set(world, 3, 4, 3, Material::Rock);
    };
    let edits: [(&str, &dyn Fn(&mut World), bool); 2] = [("water", &pour, true), ("terrain", &dig, false)];
    for primary in [cubarium_gpu::wgpu_backend::render_core::MESH_4X, cubarium_gpu::wgpu_backend::render_core::Primary::Ray] {
        let look = CoreLook { primary, ..look() };
        let Some(mut sink) = lit_sink(&c) else { return };
        let mut world = terrain(&c);
        stage(&mut sink, &world);
        // One cut for every view, so nothing but the edit makes the water's quads rebuild.
        let views: Vec<CoreView> = [([4.0f32, 3.0, 8.0], 0.0f32, 50.0f32, 26.0f32), ([12.0, 3.0, 8.0], 60.0, 35.0, 26.0), ([21.0, 2.0, 9.0], 20.0, 40.0, 18.0)]
            .iter()
            .map(|&(f, yaw, pitch, d)| CoreView { slice: Some(4), ..CoreCamera::perspective(f, yaw, pitch, free_cam::FOV_Y_DEG, d).view(SIZE) })
            .collect();
        let mut flight = FreeFlight::<usize>::default();
        let mut shown = Vec::new();
        for (i, v) in views.iter().enumerate() {
            assert!(sink.free_submit(&mut flight, v, look, SIZE, i == 0, i).unwrap().submitted);
            sink.free_poll(&mut flight, true, |_, rows, _, _| shown.push(grab(rows))).unwrap();
        }
        for (what, edit, patched) in edits {
            edit(&mut world);
            stage(&mut sink, &world);
            let mut after = Vec::new();
            for (i, v) in views.iter().enumerate() {
                let sub = sink.free_submit(&mut flight, v, look, SIZE, i == 0, i).unwrap();
                assert!(sub.submitted);
                if i == 0 {
                    assert!(sub.uploaded, "{primary:?} {what}: the edit was not uploaded");
                    if patched {
                        assert!(matches!(sub.tiles, Some(n) if n > 0), "{primary:?} {what}: the edit rebuilt {:?} tiles, not a patch under the carried bricks", sub.tiles);
                    }
                }
                sink.free_poll(&mut flight, true, |_, rows, _, _| after.push(grab(rows))).unwrap();
            }
            let Some(mut fresh) = lit_sink(&c) else { return };
            stage(&mut fresh, &world);
            let mut seen = 0;
            for (i, v) in views.iter().enumerate() {
                let want = fresh.free_frame(v, look, SIZE, i == 0).unwrap().rgba;
                seen += differing(&shown[i], &want);
                let off = differing(&after[i], &want);
                assert_eq!(off, 0, "{primary:?} {what} view {i}: the frame after the edit differs from a fresh renderer's in {off} px");
            }
            assert!(seen > 20, "{primary:?} {what}: the edit shows in only {seen} px of the views");
            shown = after;
        }
    }
}

// --- the eye kept above the terrain ---------------------------------------------------------------

/// **A hosted renderer that lets the shared device go when the test is done with it**
/// (PICK-EXIT). Dropping a [`Hosted`] joins its own threads and frees its renderer, but the
/// process's shared device ([`warm::shared_gpu`]) stays open, and NVIDIA's driver goes on
/// compiling pipelines a hosted thread asked for, on threads of its own: a test process that
/// then returned crashed in `exit` under that compile (2026-12-01, the core dumps: a driver
/// thread named after the hosted thread that started it, in `libnvidia-gpucomp` (SIGABRT,
/// "free(): chunks in smallbin corrupted") or `libnvidia-glvkspirv` (SIGSEGV), while the main
/// thread ran `exit`'s teardown in `libEGL_nvidia`). A test has no `main` to bind
/// [`crate::sink::gpu::GpuShutdownGuard`] in, so its renderer carries the guard: the last of
/// these alive in the process, when dropped (at the test's end, or as a failed test unwinds),
/// drops its renderer and then quiesces ([`warm::quiesce`]): warm-ups and saves joined, the
/// stores cleared and the shared device dropped once idle, which ends the driver's work on it
/// before the process ends. Derefs to the [`Hosted`].
pub(crate) struct TestHost {
    host: Option<Hosted>,
}

/// The [`TestHost`]s alive in this process: the device goes with the last.
static TEST_HOSTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl From<Hosted> for TestHost {
    fn from(host: Hosted) -> TestHost {
        TEST_HOSTS.fetch_add(1, Ordering::SeqCst);
        TestHost { host: Some(host) }
    }
}

impl std::ops::Deref for TestHost {
    type Target = Hosted;
    fn deref(&self) -> &Hosted {
        self.host.as_ref().expect("a test host is alive until dropped")
    }
}

impl std::ops::DerefMut for TestHost {
    fn deref_mut(&mut self) -> &mut Hosted {
        self.host.as_mut().expect("a test host is alive until dropped")
    }
}

impl Drop for TestHost {
    fn drop(&mut self) {
        // The renderer first: its threads joined and its own handle on the device let go.
        drop(self.host.take());
        if TEST_HOSTS.fetch_sub(1, Ordering::SeqCst) == 1 {
            warm::quiesce();
        }
    }
}

/// **PICK-EXIT: the shared device goes with the last test host, and not before.** Two test
/// hosts, B drawing a still world (so its renderer holds the shared device too). Dropping A
/// leaves the shared device as it was (B still draws on it); dropping B lets it go: nothing
/// holds it any more. Rejects a host that quiesces on every drop (the shared device replaced
/// while B is alive) and one that never lets it go (the process ending with it open, the
/// exit crash). One test a process (nextest): the count is the process's.
#[test]
fn test_host_the_shared_device_goes_with_the_last_test_host() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let a = host("device-a");
    let b = host("device-b");
    let c = Config { width: 16, height: 8, depth: 16, ..Config::default() };
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world: terrain(&c), flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    b.show_still(move || Some(prepared), 0, false);
    until(&b, Duration::from_secs(60), "B's first frame", || b.take_frame().map(|_| ()));
    let device = Arc::downgrade(&warm::shared_gpu().expect("the shared device"));
    drop(a);
    {
        let now = warm::shared_gpu().expect("the shared device");
        assert!(device.upgrade().is_some_and(|d| Arc::ptr_eq(&d, &now)), "dropping A, with B alive, let the shared device go");
    }
    drop(b);
    assert!(device.upgrade().is_none(), "the last test host dropped, and the shared device is still held");
}

/// A hosted renderer on a small lit presentation config of its own, that lets the shared
/// device go when dropped ([`TestHost`]).
pub(super) fn host(name: &str) -> TestHost {
    host_configured(name, "antialiasing = 'four_samples'")
}

fn host_configured(name: &str, light_fields: &str) -> TestHost {
    TestHost::from(make_host(name, light_fields))
}

/// [`host`] without the device's release, for a test that looks at what a renderer's drop
/// leaves before it lets the device go itself.
pub(super) fn bare_host(name: &str) -> Hosted {
    make_host(name, "")
}

fn make_host(name: &str, light_fields: &str) -> Hosted {
    let dir = std::env::temp_dir().join(format!("cubarium-frame-tests-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("still.toml");
    std::fs::write(
        &config,
        format!("tilt_degrees = 30.0\npx_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n\n[light]\nsky_fade_s = 0.0\nvolumetric = false\n{light_fields}"),
    )
    .unwrap();
    let root = crate::manifest_dir().join("../..");
    let host = Hosted::new(HostedOptions { config, root, screen: (96, 64), fps: 120.0, highlight_mix: 0.4 });
    let _ = std::fs::remove_dir_all(&dir);
    host.expect("a hosted renderer")
}

/// The most a wait adds to its own bound for the render core's pipeline compile. With a cold
/// driver cache that compile alone took 42 s on an idle RTX 5090 and 93-134 s inside the full
/// render suite (RTX 5090 and 3080 Ti, 2026-12-04/05), against 3 s warm.
const CORE_COMPILE_ALLOWANCE: Duration = Duration::from_secs(300);

/// A wait's deadline whose clock stops while this process compiles the render core's
/// pipelines (`warm::core_building`): a wait bounds the renderer's own delivery, and the
/// driver's compile, which a cold cache under load stretches past any fixed first-frame bound,
/// gets at most [`CORE_COMPILE_ALLOWANCE`] on top.
struct Deadline {
    at: Instant,
    cap: Instant,
    last: Instant,
}

impl Deadline {
    fn after(within: Duration) -> Self {
        let now = Instant::now();
        Deadline { at: now + within, cap: now + within + CORE_COMPILE_ALLOWANCE, last: now }
    }

    fn passed(&mut self) -> bool {
        let now = Instant::now();
        if super::super::warm::core_building() {
            self.at = (self.at + (now - self.last)).min(self.cap);
        }
        self.last = now;
        now >= self.at
    }
}

/// Poll `probe` until it gives `Some` (bounded by `within`, not counting the render core's
/// compile: [`Deadline`]), failing on a renderer error.
fn until<T>(host: &Hosted, within: Duration, what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let mut deadline = Deadline::after(within);
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        if let Some(t) = probe() {
            return t;
        }
        assert!(!deadline.passed(), "not within {within:?} (the core's compile not counted): {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The drawn and the asked free camera.
fn cameras(host: &Hosted) -> Option<(CoreCamera, CoreCamera)> {
    let c = host.shared.controls.lock().ok()?;
    let rig = c.free.as_ref()?.rig?;
    Some((rig.current, rig.target))
}

/// **With the lift on, the drawn eye stays a margin above the terrain under it; off, it goes
/// where the camera puts it.** A world whose near half (z 0..16) is a plateau topping out at
/// y 12 (the rest floor at y 2), and an asked camera low over it (focus on the floor at
/// (24, 2, 30), 22 back at 5°: its eye at y 3.9 inside the plateau). With `Lift { margin: 1 }`
/// the presenter draws it tilted up just far enough that the eye clears 13 (sin p = 11 / 22,
/// p = 30°, the eye then over z 11 of the plateau), never lower on any poll, the asked tilt
/// kept at 5°; with the lift off the drawn camera comes down to the asked one, its eye back
/// inside the plateau. The terrain's tops are this test's own, not the pick map's. Rejects
/// the presenter's terrain lookup off by an axis or a column, the lift ignored in the app, and
/// a switch that does not turn it off.
#[test]
fn the_lift_keeps_the_drawn_eye_above_the_terrain_and_off_lets_it_in() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 48, height: 16, depth: 40, ..Config::default() };
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
            if z < 16 {
                for y in 2..12 {
                    set(&mut world, x, y, z, Material::Rock);
                }
            }
        }
    }
    let top = |_x: i32, z: i32| if (0..16).contains(&z) { 12.0f32 } else { 2.0 };
    let host = host("lift");
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    host.free_set_collide(Collide::Lift { margin: 1.0 });
    let asked = CoreCamera::perspective([24.0, 2.0, 30.0], 0.0, 5.0, free_cam::FOV_Y_DEG, 22.0);
    assert!(asked.eye()[1] < 12.0 && asked.eye()[2] < 16.0, "the fixture: the asked eye is inside the plateau ({:?})", asked.eye());
    {
        let mut c = host.shared.controls.lock().unwrap();
        c.free.as_mut().unwrap().rig = Some(FreeRig::new(asked));
    }
    let want = (11.0f32 / 22.0).asin().to_degrees();
    let mut seen = Vec::new();
    let landed = until(&host, Duration::from_secs(90), "the drawn camera landing lifted", || {
        while host.take_frame().is_some() {}
        let (cur, target) = cameras(&host)?;
        if cur == asked {
            return None; // not advanced yet (the core may still be compiling)
        }
        seen.push((cur.pitch_deg, cur.eye(), target.pitch_deg));
        ((cur.pitch_deg - want).abs() < 0.05).then_some((cur, target))
    });
    for &(pitch, eye, target) in &seen {
        let (x, z) = (eye[0].floor() as i32, eye[2].floor() as i32);
        let ground = (-1..=1).flat_map(|dz| (-1..=1).map(move |dx| top(x + dx, z + dz))).fold(f32::MIN, f32::max);
        assert!(eye[1] >= ground + 1.0 - 1e-2, "drawn at pitch {pitch} the eye {eye:?} is under the terrain's {ground} + 1");
        assert_eq!(target, 5.0, "the asked tilt changed");
    }
    assert_eq!(landed.1.pitch_deg, 5.0, "the asked tilt is kept");
    assert!(landed.0.eye()[1] < 13.5, "lifted further than needed: {:?}", landed.0.eye());

    host.free_set_collide(Collide::Off);
    let down = until(&host, Duration::from_secs(30), "the drawn camera coming down with the lift off", || {
        while host.take_frame().is_some() {}
        let (cur, target) = cameras(&host)?;
        (cur == target).then_some(cur)
    });
    assert_eq!(down.pitch_deg, 5.0);
    assert!(down.eye()[1] < 12.0, "with the lift off the eye goes where the camera puts it: {:?}", down.eye());
    host.set_free(false);
}

// --- the core pipelines' claim given up ---------------------------------------------------------------

/// **Giving up a claim frees that key alone, and a later renderer claims and builds it
/// afresh.** On a still world's renderer (which claims no core itself): two claims, the
/// world's own key and its plants-as-models twin; releasing the first leaves it unclaimed
/// (`missing`) and the twin still building; the first is claimed again, built, ready, and a
/// render core made from the ready pipelines draws; a release after the build leaves the
/// pipelines ready. Rejects a release that drops every claim or none, one that drops built
/// pipelines, and a key left `building` for ever.
#[test]
fn release_core_frees_only_its_own_claim_and_the_core_is_built_afresh() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let host = host("release");
    let c = Config { width: 24, height: 10, depth: 6, ..Config::default() };
    let world = super::super::fast_preview_tests::sheltered(&c, 705);
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    let guard = host.shared.sink.lock().unwrap();
    let st = guard.as_ref().expect("a world installed");
    let (gpu, layout, params) = (st.sink.gpu.clone(), st.sink.renderer.world_layout().clone(), st.sink.renderer.params());
    let twin = cubarium_gpu::voxel::VoxelParams {
        plants: if params.plants.is_some() { None } else { Some(cubarium_gpu::plants::PlantMotion::default()) },
        ..params.clone()
    };
    assert_eq!(stage_of(&layout, &params), "missing", "a still world before V claims no core");
    assert!(warm::claim_core(&layout, &params));
    assert!(warm::claim_core(&layout, &twin), "the twin is a key of its own");
    warm::release_core(&layout, &params);
    assert_eq!(stage_of(&layout, &params), "missing", "the released claim");
    assert_eq!(stage_of(&layout, &twin), "building", "the other claim");
    assert!(warm::claim_core(&layout, &params), "a later renderer claims the released key afresh");
    warm::build_core(&gpu, &layout, &params);
    assert_eq!(stage_of(&layout, &params), "ready");
    warm::release_core(&layout, &params);
    assert_eq!(stage_of(&layout, &params), "ready", "a release after the build drops the built pipelines");
    let CoreWarm::Ready(pipes) = warm::core_for(&st.sink.renderer) else { panic!("the renderer is not handed the ready pipelines") };
    let mut core = cubarium_gpu::wgpu_backend::render_core::RenderCore::with_pipelines(&gpu, &st.sink.renderer, &pipes).expect("a core from the rebuilt pipelines");
    let view = CoreCamera::perspective([12.0, 2.0, 3.0], 0.0, 40.0, free_cam::FOV_Y_DEG, 14.0).view(SIZE);
    let (rgba, _) = core.render(&gpu, &st.sink.renderer, &view, CoreLook::default(), SIZE).expect("a frame");
    assert!(rgba.chunks_exact(4).any(|p| p != &rgba[0..4]), "the rebuilt core draws nothing");
    warm::release_core(&layout, &twin);
    assert_eq!(stage_of(&layout, &twin), "missing");
    drop(guard);
}

// --- ASTRA D4: the pick under the cursor read with its frame ------------------------------------

/// **A free frame's pick is read in the frame's own submission and handed over with it,
/// waiting on nothing.** Two views drawn by the synchronous path give the reference texels at
/// the cursor (`free_surface_at`, the tools' read). Then through one flight, each frame
/// submitted with a probe at the cursor: the submits issue no blocking wait, no pick is handed
/// over before its frame, and after the frames are handed over the picks come in order, each
/// with its own frame's tag and camera and the reference texel of its own view. A pick read
/// between frames (`free_probe`, the pointer moved, nothing redrawn) issues no wait either and
/// reads the last frame's surface there. Rejects a pick of another frame's view, picks ahead
/// of their frames, and a pick that waits for the GPU.
#[test]
fn a_free_frames_pick_is_read_with_it_and_handed_over_with_it_without_waiting() {
    use free_cam::ProbeAt;
    let _queues = preview_queues();
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let Some(mut sink) = lit_sink(&c) else { return };
    let world = terrain(&c);
    stage(&mut sink, &world);
    let cams: Vec<CoreCamera> = [20.0f32, 160.0].iter().map(|&yaw| CoreCamera::perspective([16.0, 3.0, 8.0], yaw, 35.0, free_cam::FOV_Y_DEG, 30.0)).collect();
    let (at, other) = ((48u32, 32u32), (20u32, 50u32));
    let refs: Vec<_> = cams
        .iter()
        .enumerate()
        .map(|(i, cam)| {
            sink.free_frame(&cam.view(SIZE), look(), SIZE, i == 0).unwrap();
            (sink.free_surface_at(at.0, at.1).unwrap(), sink.free_surface_at(other.0, other.1).unwrap())
        })
        .collect();
    assert!(refs[0].0.is_some() && refs[1].0.is_some() && refs[0].0 != refs[1].0, "the fixture: both views meet different terrain at the cursor ({refs:?})");

    let mut flight = FreeFlight::<usize>::default();
    let waits = sink.gpu.waits();
    for (i, cam) in cams.iter().enumerate() {
        flight.set_probe(Some(ProbeAt { at, radius: 0.0, cam: *cam, size: SIZE }));
        let sub = sink.free_submit(&mut flight, &cam.view(SIZE), look(), SIZE, false, i).unwrap();
        assert!(sub.submitted && sub.probed, "frame {i}: {sub:?}");
    }
    let mut picks = Vec::new();
    sink.free_picks(&mut flight, |tag, p, hit| picks.push((tag, p, hit))).unwrap();
    assert!(picks.is_empty(), "picks handed over before their frames: {picks:?}");
    assert_eq!(sink.gpu.waits(), waits, "submitting frames with their picks waited for the GPU");
    sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
    sink.free_picks(&mut flight, |tag, p, hit| picks.push((tag, p, hit))).unwrap();
    assert_eq!(picks.len(), 2, "one pick a frame: {picks:?}");
    for (i, (tag, p, hit)) in picks.iter().enumerate() {
        assert_eq!((*tag, p.cam, p.at), (i as u64, cams[i], at), "pick {i} names another frame");
        assert_eq!(*hit, refs[i].0, "pick {i} is not its own view's texel");
    }

    let waits = sink.gpu.waits();
    assert!(sink.free_probe(&mut flight, ProbeAt { at: other, radius: 0.0, cam: cams[1], size: SIZE }).unwrap());
    assert_eq!(sink.gpu.waits(), waits, "a pick between frames waited for the GPU");
    sink.gpu.wait(None, Duration::from_secs(10)).unwrap();
    let mut between = Vec::new();
    sink.free_picks(&mut flight, |tag, p, hit| between.push((tag, p.at, hit))).unwrap();
    assert_eq!(between, vec![(1, other, refs[1].1)], "the pick between frames reads the last frame's surface");
}

/// **Hovering over the world while the free camera turns waits on no GPU work** through the
/// hosted presenter: after the first pick arrives, ten turns of the camera with the pointer
/// held draw new frames, the pick keeps arriving at the pointer, and the device's blocking
/// waits do not grow. Rejects a presenter that picks synchronously after each frame (ASTRA D4).
#[test]
fn hovering_while_the_free_camera_turns_waits_on_no_gpu_work() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let world = terrain(&c);
    let host = host("hover");
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    host.free_edit_look(|l| l.sun = SunPath::March);
    let at = (48u32, 32u32);
    host.free_set_pointer(Some(at), 2.0);
    until(&host, Duration::from_secs(90), "the first pick", || {
        while host.take_frame().is_some() {}
        host.free_pick().filter(|p| p.hit.is_some())
    });
    let waits = || host.shared.sink.lock().unwrap().as_ref().map(|st| st.sink.gpu.waits()).unwrap();
    let before = waits();
    let mut frames = 0;
    for _ in 0..10 {
        host.free_orbit(9.0, 0.0);
        until(&host, Duration::from_secs(10), "a frame of the turned camera", || host.take_frame());
        frames += 1;
    }
    let after = waits();
    let pick = host.free_pick().expect("the pick under the held pointer");
    assert_eq!(pick.at, at);
    assert_eq!(after - before, 0, "{} blocking GPU waits over {frames} hovered frames", after - before);
    host.set_free(false);
}

// ASTRA-RENDER-TESTS-1: D4 picks paired with their frames (independent pass).
#[path = "hosted_pick_tests.rs"]
mod pick_tests;

// These go through the viewer's public Hosted API, rather than setting the sink
// directly: forwarding the controls is the mechanism under test.
mod figure_controls_indep {
    use super::super::{Hosted, HostedFrame, HostedOptions, StillLighting};
    use crate::voxel::effects::ParticleLevel;
    use crate::voxel::figure::{FigureMotion, Movement};
    use cubarium_session::Prepared;
    use cubarium_voxel::{Command, Config, Material, Topology, World};
    use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
    use cubarium_voxel_flora::{Flora, FloraConfig};
    use std::sync::Arc;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    const FIRST: FigureMotion = FigureMotion {
        movement: Movement::Stepped,
        subpixel: false,
    };

    fn fixture(name: &str, core_only: bool, topology: Topology) -> (crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost, u64) {
        fixture_sampled(name, core_only, topology, "")
    }

    /// [`fixture`] with `light` lines added to its configuration (a sampling choice by name).
    fn fixture_sampled(name: &str, core_only: bool, topology: Topology, light: &str) -> (crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost, u64) {
        fixture_paced(name, core_only, topology, light, 120.0)
    }

    /// [`fixture_sampled`] presenting at most `fps` pictures a second.
    fn fixture_paced(name: &str, core_only: bool, topology: Topology, light: &str, fps: f64) -> (crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost, u64) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let config = root.join("target").join(format!(
            "figure-controls-{}-{name}.toml",
            std::process::id()
        ));
        std::fs::write(
            &config,
            format!(r#"tilt_degrees = 30.0
px_per_voxel = 4
lighting = "lit"
textures = false
vine_tiles = false

[light]
sky_fade_s = 0.0
volumetric = false
ao = 0.0
ambient_floor = 1.0
ambient_tint = 0.0
sun = [0.0, 0.0, -1.0]
{light}
[figures]
animals = "models"
movement = "smooth"
subpixel = true
supersample = 1
plants = "stamped"
rig = "off"
"#),
        )
        .unwrap();
        let opened = Hosted::new(HostedOptions {
            config: config.clone(),
            root,
            screen: (256, 128),
            fps,
            highlight_mix: 1.0,
        });
        std::fs::remove_file(config).unwrap();
        let host = crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost::from(opened.expect("headless hosted renderer"));
        host.set_still_lighting(StillLighting::Fast);
        host.set_core_only(core_only);
        host.set_fine_enabled(false);
        host.set_particle_level(ParticleLevel::Off);
        assert_eq!(
            host.figure_motion().1,
            None,
            "nothing drawn before installing a world"
        );
        host.set_figure_motion(FIRST);
        assert_eq!(
            host.figure_motion(),
            (Some(FIRST), None),
            "asking is distinct from drawing"
        );

        let c = Config {
            width: 32,
            height: 8,
            depth: 4,
            topology,
            ..Config::default()
        };
        let mut world = World::empty(c.clone());
        for x in 0..i64::from(c.width) {
            for z in 0..c.depth {
                world.apply(Command::SetMaterial {
                    x,
                    y: 0,
                    z,
                    material: Material::Rock,
                });
            }
        }
        let flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(FaunaConfig::default());
        assert!(fauna.apply(
            &world,
            FaunaCommand::IntroduceFounder {
                x: 8,
                z: 1,
                founder: Founder::Browser,
                stores: StartingStores::FULL,
                heading_rad: 0.0,
            }
        ));
        let id = fauna.view().animals[0].id;
        // Install exactly once and never step or post another snapshot. All later
        // pictures must come from changes to the viewer's controls alone.
        let prepared = Arc::new(Prepared {
            world, flora, fauna, label: String::new(), exec: Default::default(),
        });
        host.show_still(move || Some(prepared), 0, false);
        (host, id)
    }

    fn next_frame(host: &Hosted) -> HostedFrame {
        // A cold driver compiles the core on the first picture (its compile is not counted:
        // `Deadline`). Control changes after that must still deliver promptly, without
        // advancing the world.
        let within = if host.stats().frames == 0 { 90 } else { 10 };
        let mut deadline = super::Deadline::after(Duration::from_secs(within));
        loop {
            assert_eq!(host.error(), None, "the headless renderer failed");
            if let Some(frame) = host.take_frame() {
                assert!(
                    !frame.rgba.is_empty(),
                    "a picture was delivered, not just a settings echo"
                );
                return frame;
            }
            assert!(
                !deadline.passed(),
                "a still view must deliver a frame after a control changes"
            );
            std::thread::park_timeout(Duration::from_millis(2));
        }
    }

    /// The animal controls a frame was drawn with: the highlighted animal and the motion.
    type Drawn = (Option<u64>, Option<FigureMotion>);

    /// The first frame drawn with the controls `now`, set after frames drawn with `before`.
    /// Frames are read back asynchronously ([`HostedFrame::motion`]): one still in flight
    /// when a control changed is handed over after the change, so the frames taken ahead of
    /// the one wanted may only be `before`'s. A frame handed over is not one drawn after the
    /// last call; the frame says what it was drawn with.
    fn frame_drawn_with(host: &Hosted, before: Drawn, now: Drawn) -> HostedFrame {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(Instant::now() < deadline, "a frame drawn with {now:?} arrives");
            let frame = next_frame(host);
            let drawn = (frame.highlight, frame.motion);
            if drawn == now {
                return frame;
            }
            assert_eq!(
                drawn, before,
                "a frame taken after a control change is drawn with the controls before it or after"
            );
            host.recycle(frame);
        }
    }

    fn motion_round_trip(name: &str, core_only: bool, topology: Topology) {
        let (host, _) = fixture(name, core_only, topology);
        let core = core_only || topology == Topology::Torus;
        let first = next_frame(&host);
        assert_eq!(first.free, core, "exercise the intended drawing path");
        assert_eq!(first.motion, Some(FIRST), "the first frame uses the viewer's motion");
        assert_eq!(
            host.figure_motion(),
            (Some(FIRST), Some(FIRST)),
            "the first frame uses the viewer's motion"
        );
        let stats = host.stats();
        let mut before = FIRST;
        // Change one field at a time: forwarding just movement or just subpixel
        // cannot satisfy this contract. Expected values come from each request.
        for motion in [
            FigureMotion {
                movement: Movement::Stepped,
                subpixel: true,
            },
            FigureMotion {
                movement: Movement::Smooth,
                subpixel: true,
            },
            FigureMotion {
                movement: Movement::Smooth,
                subpixel: false,
            },
        ] {
            host.set_figure_motion(motion);
            let frame = frame_drawn_with(&host, (None, Some(before)), (None, Some(motion)));
            before = motion;
            assert_eq!(
                host.figure_motion(),
                (Some(motion), Some(motion)),
                "a frame drawn after the change uses {motion:?}"
            );
            assert_eq!(
                (frame.free, frame.generation, frame.tick),
                (core, first.generation, first.tick)
            );
            host.recycle(frame);
        }
        assert_eq!(
            host.stats().snapshots,
            stats.snapshots,
            "no world change caused the redraws"
        );
        assert_eq!(
            host.stats().packs,
            stats.packs,
            "no restaging caused the redraws"
        );
    }

    #[test]
    fn core_only_motion_reaches_drawn_frames_and_redraws_a_still_view() {
        motion_round_trip("core", true, Topology::Ring);
    }

    #[test]
    fn torus_motion_reaches_drawn_frames_without_asking_for_the_core() {
        motion_round_trip("torus", false, Topology::Torus);
    }

    #[test]
    fn fixed_view_motion_still_reaches_drawn_frames() {
        let (host, _) = fixture("fixed", false, Topology::Ring);
        let first = next_frame(&host);
        assert!(!first.free, "exercise the fixed view");
        assert_eq!(first.motion, Some(FIRST));
        assert_eq!(host.figure_motion(), (Some(FIRST), Some(FIRST)));
        let changed = FigureMotion { movement: Movement::Smooth, subpixel: true };
        host.set_figure_motion(changed);
        assert!(!frame_drawn_with(&host, (None, Some(FIRST)), (None, Some(changed))).free);
        assert_eq!(host.figure_motion(), (Some(changed), Some(changed)));
    }

    /// The byte-for-byte arm is the four-sample path's, asked for by name: there a still view
    /// draws one frame for a change and the same picture every time. Under Smooth a still
    /// view keeps resolving; its own requirement is the next test.
    #[test]
    fn core_highlight_reaches_pixels_and_clears_on_a_still_view() {
        let (host, id) = fixture_sampled("highlight", true, Topology::Ring, "antialiasing = \"four_samples\"");
        let plain = next_frame(&host);
        assert!(plain.free, "exercise the core path");
        assert_eq!((plain.highlight, plain.motion), (None, Some(FIRST)));
        let stats = host.stats();
        // A selection outside this world's single animal changes no model data.
        // It still owes a frame: this isolates the highlight in the redraw key
        // from a content-version change caused by brightening a real figure.
        let other = Some(id.checked_add(1).unwrap());
        host.set_highlight(other);
        let absent = frame_drawn_with(&host, (None, Some(FIRST)), (other, Some(FIRST)));
        assert_eq!(absent.rgba, plain.rgba, "an absent animal changes no pixels");
        host.set_highlight(Some(id));
        let highlighted = frame_drawn_with(&host, (other, Some(FIRST)), (Some(id), Some(FIRST)));
        assert_eq!(highlighted.generation, plain.generation);
        assert_eq!(highlighted.tick, plain.tick);
        assert_eq!(
            (highlighted.width, highlighted.height),
            (plain.width, plain.height)
        );
        assert!(
            highlighted
                .rgba
                .chunks_exact(4)
                .zip(plain.rgba.chunks_exact(4))
                .any(|(lit, unlit)| (0..3).any(|c| lit[c] > unlit[c])),
            "highlight_mix = 1 must brighten some animal pixels"
        );
        host.set_highlight(None);
        let cleared = frame_drawn_with(&host, (Some(id), Some(FIRST)), (None, Some(FIRST)));
        assert_eq!(
            cleared.rgba, plain.rgba,
            "clearing restores the same still picture"
        );
        assert_eq!(host.stats().snapshots, stats.snapshots);
        assert_eq!(host.stats().packs, stats.packs);
    }

    /// Code values a converged still picture may move by between frames under Smooth: the
    /// resolve keeps following its jittered samples with a weight of 1/64, which rounds to
    /// one code value now and then on an 8-bit picture. More is a visible change.
    const HOLD: i32 = 2;

    /// Whether the core draws the sun the look asks for (the map's pipelines warm): until it
    /// does it falls back to the march, and the change when they land is a real one.
    fn asked_sun_drawn(host: &Hosted) -> bool {
        let guard = host.shared.sink.lock().unwrap();
        guard.as_ref().and_then(|st| Some((st.sink.core.as_ref()?, st.last_free_look?)))
            .is_some_and(|((core, _), look)| crate::sink::gpu::voxel::sun_allowed(core.ready_look(look)).sun == look.sun)
    }

    fn largest_change(a: &HostedFrame, b: &HostedFrame) -> i32 {
        a.rgba.chunks_exact(4).zip(b.rgba.chunks_exact(4))
            .map(|(p, q)| (0..3).map(|c| (i32::from(p[c]) - i32::from(q[c])).abs()).max().unwrap())
            .max().unwrap_or(0)
    }

    /// Frames drawn with `drawn` until a whole jitter cycle (`cycle` frames) in a row, with the
    /// still lighting, the asked sun and the sun map's tiles in, moves by at most [`HOLD`] (at most `frames` frames): the converged
    /// picture, and how many frames it took.
    fn converged(host: &Hosted, drawn: Drawn, cycle: usize, frames: usize, what: &str) -> (HostedFrame, usize) {
        let mut prev: Option<HostedFrame> = None;
        let mut calm = 0;
        // Frames taken since the asked sun is drawn: the first FREE_RING may still be the
        // fall-back's, drawn before and handed over late.
        let mut sun_for = 0;
        for n in 0..frames {
            let f = next_frame(host);
            sun_for = if asked_sun_drawn(host) { sun_for + 1 } else { 0 };
            if (f.highlight, f.motion) != drawn {
                host.recycle(f);
                continue;
            }
            if let Some(p) = prev.take() {
                // The still lighting lands after the fast first pictures: a real change.
                let owed = host.shadow_map_pending() || sun_for <= super::FREE_RING;
                calm = if f.lighting_ready && !owed && largest_change(&p, &f) <= HOLD { calm + 1 } else { 0 };
                host.recycle(p);
            }
            if calm >= cycle {
                return (f, n);
            }
            prev = Some(f);
        }
        panic!("{what}: the still picture never held for a jitter cycle in {frames} frames");
    }

    /// Frames over which a still picture's slow approach to its rest shrinks under Smooth.
    /// Once a jitter cycle is in, each new sample weighs `confidence / still_frames`, and a
    /// sample's confidence has an expected mass of π/5 · (scene / output)² (`temporal.wgsl`):
    /// the history relaxes toward its rest with a time constant of about still_frames · ratio²
    /// · 5/π frames (229 at 67 %, 407 at 50 %, with 64 still frames); a span is ln 5 of them
    /// (fivefold by that estimate; about threefold measured on this fixture, 17, 6, 3, 2 code
    /// values a span at 67 % and 25, 7, 4, 2 at 50 %).
    fn settle_span(still_frames: f32, ratio: f32) -> usize {
        (5f32.ln() * still_frames * ratio * ratio * 5.0 / std::f32::consts::PI).ceil() as usize
    }

    /// A converged picture drawn with `drawn` ([`converged`]), then pictures `span` frames
    /// apart until two in a row differ by at most [`HOLD`]: what is left of its approach to
    /// rest is then at most HOLD / (q - 1) for a span that shrinks it q-fold (q ≈ 3: about
    /// one code value), so the picture lies within its frame-to-frame wobble and a code value
    /// of the rest. Six spans are allowed; these pictures take four.
    fn settled(host: &Hosted, drawn: Drawn, cycle: usize, span: usize, what: &str) -> HostedFrame {
        let (mut mark, _) = converged(host, drawn, cycle, 40 * cycle, what);
        for _ in 0..6 {
            let mut taken = 0;
            let mut last: Option<HostedFrame> = None;
            while taken < span {
                let f = next_frame(host);
                if (f.highlight, f.motion) != drawn {
                    host.recycle(f);
                    continue;
                }
                taken += 1;
                if let Some(old) = last.replace(f) {
                    host.recycle(old);
                }
            }
            let f = last.expect("a span takes frames");
            let moved = largest_change(&mark, &f);
            host.recycle(std::mem::replace(&mut mark, f));
            if moved <= HOLD {
                return mark;
            }
        }
        panic!("{what}: the still picture still moved by more than {HOLD} code values over a {span}-frame span after six spans");
    }

    /// **RESOLVE-DEFAULT: under Smooth a still view converges and holds, a highlight of an
    /// absent animal changes nothing, and clearing a highlight returns the same picture.** At
    /// 67 % and 50 % on the paused fixture (the world never steps; fine models off): the
    /// picture converges, then moves by at most [`HOLD`] code values a frame for a whole jitter
    /// cycle. Selecting an animal this world does not have moves no pixel by more than a still
    /// frame does, for a whole cycle. Selecting the real animal brightens some pixels;
    /// clearing it, the picture converges and holds again, and once it has settled no pixel is
    /// brighter than the settled picture before the highlight by more than 2 [`HOLD`] (each
    /// settled picture lies within a frame's wobble and a code value of the one rest a still
    /// view has: [`settled`]). Rejects a still view that keeps flickering
    /// (an animal treated as moving on a paused world because the presenter's fine clock runs:
    /// its pixels took their jittered sample alone each frame and its edges changed by up to
    /// 181 code values a frame), a highlight of nothing that restarts the history, a cleared
    /// highlight that leaves edge pixels flickering for good (their learned range shifted by
    /// the highlight fitted neither side of the edge: up to 180 code values a frame, 300
    /// frames on) and one whose brightening stays.
    #[test]
    fn core_highlight_reaches_pixels_and_clears_on_a_still_smooth_view() {
        for (name, ratio) in [("highlight-67", 1.5f32), ("highlight-50", 2.0)] {
            // Paced at the presenter's most: settling takes a few hundred frames.
            let (host, id) = fixture_paced(name, true, Topology::Ring,
                &format!("antialiasing = \"smooth\"\ntaa_render_ratio = {ratio:.1}"), 1000.0);
            let look = host.free_look().expect("the core path");
            let settings = look.temporal.expect("Smooth draws through the resolve");
            assert_eq!(settings.render_ratio, ratio, "{name}: the asked scale");
            let cycle = settings.phases() as usize;
            let span = settle_span(settings.still_frames, ratio);
            let first = next_frame(&host);
            assert!(first.free, "exercise the core path");
            let stats = host.stats();
            let plain_drawn = (None, Some(FIRST));
            let plain = settled(&host, plain_drawn, cycle, span, &format!("{name}, plain"));
            let other = Some(id.checked_add(1).unwrap());
            host.set_highlight(other);
            let mut prev = plain;
            let mut absent = 0;
            while absent < cycle {
                let f = next_frame(&host);
                let moved = largest_change(&prev, &f);
                if (f.highlight, f.motion) == (other, Some(FIRST)) {
                    assert!(moved <= HOLD, "{name}: frame {absent} with an absent animal selected moved by {moved} code values");
                    absent += 1;
                } else {
                    assert_eq!((f.highlight, f.motion), plain_drawn, "{name}: drawn with the controls before or after");
                }
                host.recycle(prev);
                prev = f;
            }
            host.set_highlight(Some(id));
            let highlighted = frame_drawn_with(&host, (other, Some(FIRST)), (Some(id), Some(FIRST)));
            assert!(
                highlighted.rgba.chunks_exact(4).zip(prev.rgba.chunks_exact(4)).any(|(lit, unlit)| (0..3).any(|c| lit[c] > unlit[c])),
                "{name}: highlight_mix = 1 must brighten some animal pixels"
            );
            host.set_highlight(None);
            // The highlighted animal's pixels start afresh when it is cleared and learn their
            // range again: the picture holds again, and once settled no pixel keeps the
            // highlight's brightening. Compared only once both pictures have settled: a still
            // picture approaches its rest over hundreds of frames, from below or above by where
            // its history started (an edge pixel here: 59 before the highlight 166 frames in,
            // 78 just converged after clearing, both 71 some 800 frames in, in a run that
            // highlights and in one that never does), so pictures converged at different
            // stages differ by up to ~20 code values with nothing kept.
            let cleared = settled(&host, plain_drawn, cycle, span, &format!("{name}, cleared"));
            let trace = cleared.rgba.chunks_exact(4).zip(prev.rgba.chunks_exact(4))
                .map(|(now, before)| (0..3).map(|c| i32::from(now[c]) - i32::from(before[c])).max().unwrap())
                .max().unwrap_or(0);
            assert!(trace <= 2 * HOLD, "{name}: a pixel is {trace} code values brighter than before the highlight once it is cleared and settled");
            assert_eq!(host.stats().snapshots, stats.snapshots, "{name}: no world change");
            assert_eq!(host.stats().packs, stats.packs, "{name}: no restaging");
        }
    }
}

#[test]
fn a_hosted_pick_between_load_and_redraw_reads_the_shown_scaled_frame() {
    let _queues = preview_queues();
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let Some(mut sink) = lit_sink(&c) else { return };
    stage(&mut sink, &terrain(&c));
    let mut look = look();
    let mut cfg = VoxelConfig::default();
    cfg.light.taa_render_ratio = 1.5;
    cfg.light.apply_temporal(&mut look);
    let cam = CoreCamera::orthographic([16., 3., 8.], 15., 65., 16.);
    let mut flight = FreeFlight::default();
    for i in 0..3 {
        assert!(sink.free_submit(&mut flight, &cam.view(SIZE), look, SIZE, i == 0, ()).unwrap().submitted);
        sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
    }
    let core = &sink.core.as_ref().unwrap().0;
    let shown = core.read_surface(&sink.gpu).unwrap();
    let mut texels = std::collections::HashMap::new();
    for (i, words) in shown.iter().enumerate() {
        let at = (i as u32 % SIZE.0, i as u32 / SIZE.0);
        let (_, texel) = core.surface_texel(at).unwrap();
        texels.insert(texel, free_cam::SurfaceHit::decode(*words));
    }
    let (at, expected) = shown.iter().enumerate().find_map(|(i, words)| {
        let at = (i as u32 % SIZE.0, i as u32 / SIZE.0);
        let (surface, _) = core.surface_texel(at)?;
        let centre = |x, s, o| ((x as f32 + 0.5) * s as f32 / o as f32) as u32;
        let unjittered = (centre(at.0, surface.width(), SIZE.0), centre(at.1, surface.height(), SIZE.1));
        let hit = free_cam::SurfaceHit::decode(*words)?;
        (texels.get(&unjittered)? != &Some(hit)).then_some((at, hit))
    }).expect("a visible pick whose unjittered texel answers differently");
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
    let next = sink.projected_renderer(&cfg, proj).unwrap();
    sink.replace_renderer(next);
    assert!(sink.free_probe(&mut flight, free_cam::ProbeAt { at, radius: 0., cam, size: SIZE }).unwrap());
    sink.gpu.wait(None, Duration::from_secs(10)).unwrap();
    let mut answers = Vec::new();
    sink.free_picks(&mut flight, |tag, probe, hit| answers.push((tag, probe.at, hit))).unwrap();
    assert_eq!(answers, vec![(2, at, Some(expected))]);
}

/// LOAD-HOLD: a held world's first picture on the hosted renderer.
#[path = "hosted_load_hold_tests.rs"]
mod load_hold;
