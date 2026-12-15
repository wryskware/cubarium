//! STEP4-MEASURE-TESTS: independent checks of the presenter's one counted frame
//! (`Hosted::free_count_next` / `free_take_counts`, `hosted.rs`; `free_set_counting` /
//! `free_work_counts`, `free_cam.rs`).
//!
//! Contract (the package's brief): asking for counts never changes a picture; nothing is
//! counted while nobody asks; a request is answered within a bounded number of frames by one
//! result, taken once; counting is off again after the counted frame; a request across a
//! resize or a load is answered, never left with counting on. Oracles: the same poses drawn
//! by a run that never asks (byte for byte); the work counter's own read-back (FAR-512's
//! `WorkCounter`: its read buffer changes only when a frame is drawn with counting on, so a
//! frame drawn after the counted one leaves it holding the counted frame's numbers, and a
//! presenter that never counted leaves it all zero); and geometry (a view filled with
//! terrain shades more pixels than one half sky). A child of `hosted_frame_tests` (its
//! hosted renderer, world and waits); GPU tests, skipped without a device. Frames are
//! 96 x 64 (64 x 40 after the resize). Every wait is a condition polled against a deadline.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::wgpu_backend::render_core::WorkCounts;

/// The counters the GPU writes (the mesh passes' and the plant passes'); the rest of
/// [`WorkCounts`] (laps, draws, the sun drawn) is the CPU's own and changes every frame.
fn gpu_part(c: &WorkCounts) -> [u32; 24] {
    [
        c.main, c.main_stamped, c.listed, c.shade_suns, c.other, c.other_stamped, c.reused, c.capped_px, c.borrowed,
        c.fallback, c.shaded, c.probes, c.probes_lost, c.probes_reused, c.jobs, c.extra_suns, c.plant_frags,
        c.plant_written, c.plant_pixels, c.plant_samples, c.plant_hidden, c.plant_texels, c.plant_suns, c.plant_shown,
    ]
}

/// What the presenter's work counter holds now (its last counted frame's read-back), read
/// between frames under the renderer's lock.
fn held(host: &Hosted) -> [u32; 24] {
    let guard = host.shared.sink.lock().unwrap();
    let st = guard.as_ref().expect("a world installed");
    gpu_part(&st.sink.free_work_counts().expect("read the counter").expect("a free core"))
}

/// Nothing owed that would draw a frame without a change of camera (the presenter's own
/// redraw conditions, `present_free`), the world lit, and the look drawn the one asked.
/// HOSTED-FLAKES: until the asked look's water pipelines are compiled (off the frame path,
/// `MeshPipelines::select_water`) the presenter draws the look it had (the app's screen
/// water), then redraws with the asked one when they land: a change of the pool's pixels at a
/// moment set by the compile, not by the frames, so one run of poses could be drawn before it
/// and another after.
fn settled(host: &Hosted) -> bool {
    let asked = host.free_look();
    let Ok(guard) = host.shared.sink.lock() else { return false };
    let Some(st) = guard.as_ref() else { return false };
    let s = &st.sink;
    let as_asked = match (st.free_drawn.as_ref().map(|k| k.2), asked) {
        (Some(drawn), Some(asked)) => (drawn.water_screen, drawn.water_weather, drawn.sun) == (asked.water_screen, asked.water_weather, asked.sun),
        _ => false,
    };
    as_asked && !s.mesh_work_pending() && !s.renderer.slicing() && !s.feed_owed() && !s.light_pending() && !s.light_fading() && !s.fine_animating()
}

fn frames(host: &Hosted) -> u64 {
    host.stats().free_frames
}

/// Put the drawn camera at `cam` (still: asked and drawn the same) and return its frame's
/// picture. The mailbox is emptied and the presenter settled first, so the next frame handed
/// over after `cam` is shown is `cam`'s.
fn frame_at(host: &Hosted, cam: CoreCamera) -> Vec<u8> {
    until(host, Duration::from_secs(60), "the presenter settled", || settled(host).then_some(()));
    while host.take_frame().is_some() {}
    let asked_of = {
        let mut c = host.shared.controls.lock().unwrap();
        c.free.as_mut().expect("the free camera on").rig = Some(FreeRig::new(cam));
        host.shared.generation.load(Ordering::SeqCst)
    };
    // As `until`, saying on a timeout whether a new world's install took the pose back.
    let mut deadline = Deadline::after(Duration::from_secs(30));
    while host.free_shown_camera() != Some(cam) {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        assert!(!deadline.passed(), "not within 30s (the core's compile not counted): the pose's frame shown (world {asked_of} when asked, {} now; the asked camera still the pose: {}; {} free frames)",
            host.shared.generation.load(Ordering::SeqCst), cameras(host).is_some_and(|(_, t)| t == cam), frames(host));
        std::thread::sleep(Duration::from_millis(2));
    }
    until(host, Duration::from_secs(30), "the pose's frame handed over", || host.take_frame()).rgba
}

/// A hosted renderer drawing `world` through the free camera on the app's mesh look (the
/// march sun), the lift off so that a pose is drawn as asked.
fn free_host(name: &str, world: World) -> TestHost {
    let host = host(name);
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    host.free_set_collide(Collide::Off);
    host.free_set_look(look());
    host
}

fn world_size() -> Config {
    Config { width: 48, height: 12, depth: 16, ..Config::default() }
}

/// Straight down, close: every pixel on the terrain.
fn near() -> CoreCamera {
    CoreCamera::orthographic([24.0, 3.0, 8.0], 0.0, 90.0, 6.0)
}

/// Low along the ring from far off: the upper part of the picture sky.
fn far(yaw: f32) -> CoreCamera {
    CoreCamera::perspective([24.0, 2.0, 8.0], yaw, 6.0, free_cam::FOV_Y_DEG, 40.0)
}

fn differing_px(a: &[u8], b: &[u8]) -> usize {
    assert_eq!(a.len(), b.len(), "pictures of different sizes");
    differing(a, b)
}

/// **Only a census count takes the fine lists' census, and it is answered whole.** A census
/// picture makes its fine list afresh and, with the list made on the lister thread, the whole
/// census comes a picture later: so a plain count (`free_count_next`) goes without one and
/// draws its one frame, and a census count (`free_count_census`) is answered by a census that
/// holds the static list. Rejects a census taken by every count (the extra counted frame
/// that shifted every later picture) and a census count answered before its list was whole.
#[test]
fn only_a_census_count_takes_the_fine_census_and_it_is_answered_whole() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let host = free_host("count-census", terrain(&world_size()));
    frame_at(&host, far(200.0));
    let before = frames(&host);
    host.free_count_next();
    frame_at(&host, far(30.0));
    let plain = until(&host, Duration::from_secs(10), "the plain count's counts", || host.free_take_counts());
    assert!(plain.fine_census.is_none(), "a plain count took a fine census");
    until(&host, Duration::from_secs(60), "the presenter settled", || settled(&host).then_some(()));
    assert_eq!(frames(&host) - before, 1, "a plain count drew more than its one frame");
    host.free_count_census();
    frame_at(&host, near());
    let census = until(&host, Duration::from_secs(10), "the census count's counts", || host.free_take_counts());
    assert_eq!(census.fine_census.as_ref().map(|c| c.whole), Some(true), "the census count was answered without a whole census");
    // The census was this count's alone: the next plain count goes without again.
    host.free_count_next();
    frame_at(&host, far(120.0));
    let after = until(&host, Duration::from_secs(10), "the second plain count's counts", || host.free_take_counts());
    assert!(after.fine_census.is_none(), "a plain count after a census count took a fine census");
    host.set_free(false);
}

/// **The counted frame, the frame before it and the frame after it are the pictures a run that
/// never asked draws.** One presenter, a paused world, the poses Z (a lead-in so each run's
/// frames have the same predecessor), then A, B, C; three runs: never asking, asking just
/// before B, never asking. Run 3 equals run 1 (the oracle is repeatable), and run 2 equals
/// run 1 at A, B and C byte for byte; the request was answered by B's frame (`main > 0`).
/// Rejects a counted frame drawn differently (counting that writes into the picture, a frame
/// held back or redrawn by the read-back) and a request that disturbs the frames around it.
#[test]
fn counting_leaves_the_counted_frame_and_its_neighbours_as_a_run_that_never_asked() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let host = free_host("count-pictures", terrain(&world_size()));
    let lead = far(200.0);
    let poses = [far(30.0), near(), far(120.0)];
    let run = |ask_before: Option<usize>| -> Vec<Vec<u8>> {
        frame_at(&host, lead);
        (0..poses.len())
            .map(|i| {
                if ask_before == Some(i) {
                    host.free_count_next();
                }
                frame_at(&host, poses[i])
            })
            .collect()
    };
    let first = run(None);
    assert!(differing_px(&first[0], &first[1]) > 100 && differing_px(&first[1], &first[2]) > 100, "the fixture: the poses draw different pictures");
    let asked = run(Some(1));
    let counts = until(&host, Duration::from_secs(10), "the counted frame's counts", || host.free_take_counts());
    assert!(counts.main > 0, "the counted frame shaded no texel: {counts:?}");
    let again = run(None);
    assert_eq!(host.free_take_counts(), None, "counts appeared with nobody asking");
    for (i, what) in ["the frame before", "the counted frame", "the frame after"].iter().enumerate() {
        assert_eq!(differing_px(&again[i], &first[i]), 0, "the oracle: two runs that never asked differ at {what}");
        assert_eq!(differing_px(&asked[i], &first[i]), 0, "{what} differs from the run that never asked");
    }
    host.set_free(false);
}

/// **A request is answered once, within a frame or two, by its own frame's counts, and
/// counting stops after it; nothing is counted while nobody asks; a request across a resize
/// or a load is answered the same way.** On a paused world through the free camera:
/// - before any request, frames drawn: no counts to take, and the work counter never read
///   back a frame (all zero: counting never ran);
/// - asked with the camera still, nothing is drawn; the next pose (straight down, all
///   terrain) is drawn and counted: the counts arrive by the second frame after the request,
///   with `main > 0`, and a second take gives nothing;
/// - the next pose (far, half sky) drawn without asking leaves the counter holding the counted
///   frame's numbers (counting is off: that frame copied nothing out);
/// - asked again, the far pose's own counts arrive: fewer pixels shaded than straight down
///   (half the picture is sky), so not the first result again;
/// - asked, then the picture resized: answered within two frames, and the frame after leaves
///   the counter alone;
/// - asked, then a new world loaded: answered on the new world's frames, and the frame after
///   leaves the counter alone.
/// Rejects counting left on after its frame (or on from the start), counts handed over twice
/// or stale, a request lost or left pending across a resize or a load.
#[test]
fn a_count_request_is_answered_once_and_counting_stops_after_its_frame() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let host = free_host("count-life", terrain(&world_size()));
    frame_at(&host, far(300.0));
    frame_at(&host, far(310.0));
    assert_eq!(host.free_take_counts(), None, "counts before any request");
    assert_eq!(held(&host), [0; 24], "with nobody asking, the work counter read back a frame: counting ran");

    // Asked with the camera still: answered by the next frame drawn.
    host.free_count_next();
    assert_eq!(host.free_take_counts(), None, "counts before the counted frame was drawn");
    let before = frames(&host);
    frame_at(&host, near());
    let close = until(&host, Duration::from_secs(10), "the first request's counts", || host.free_take_counts());
    let took = frames(&host) - before;
    assert!(took <= 2, "the counts came {took} frames after the request");
    assert!(close.main > 0, "the counted frame shaded no texel: {close:?}");
    assert_eq!(host.free_take_counts(), None, "one request handed its counts over twice");

    // Counting is off after the counted frame.
    frame_at(&host, far(20.0));
    assert_eq!(held(&host), gpu_part(&close), "a frame drawn after the counted one counted too");
    assert_eq!(host.free_take_counts(), None, "counts with nobody asking");

    // A second request: the far pose's own counts.
    host.free_count_next();
    frame_at(&host, far(40.0));
    let open = until(&host, Duration::from_secs(10), "the second request's counts", || host.free_take_counts());
    assert!(open.main > 0, "the second counted frame shaded no texel");
    assert!(open.main < close.main, "half sky shades {} pixels, all terrain {}: the second result is not its own frame's", open.main, close.main);
    assert_eq!(host.free_take_counts(), None, "the second request handed its counts over twice");

    // Across a resize.
    host.free_count_next();
    let before = frames(&host);
    host.free_set_size((64, 40));
    let resized = until(&host, Duration::from_secs(30), "the counts across a resize", || host.free_take_counts());
    let took = frames(&host) - before;
    assert!(took <= 2, "across a resize the counts came {took} frames after the request");
    assert!(resized.main > 0 && resized.main < open.main, "the resized frame (64 x 40) shaded {} pixels, the 96 x 64 one {}", resized.main, open.main);
    frame_at(&host, far(60.0));
    assert_eq!(held(&host), gpu_part(&resized), "after the resize's counted frame counting stayed on");

    // Across a load.
    host.free_count_next();
    let mut other = terrain(&world_size());
    for z in 0..16 {
        for x in 30..40 {
            for y in 2..10 {
                set(&mut other, x, y, z, Material::Rock);
            }
        }
    }
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world: other, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    let old_world = host.shared.generation.load(Ordering::SeqCst);
    host.show_still(move || Some(prepared), 1, false);
    let loaded = until(&host, Duration::from_secs(90), "the counts across a load", || host.free_take_counts());
    assert!(loaded.main > 0, "the load's counted frame shaded no texel");
    // HOSTED-FLAKES: the counts may be the old world's last frame's, with the new world still
    // being staged; its install frames the free camera afresh (`install_with_poses`), which
    // would drop a pose asked before it. The poses below are asked of the new world.
    until(&host, Duration::from_secs(90), "the new world's first frame", || host.take_frame().filter(|f| f.generation > old_world));
    frame_at(&host, far(80.0));
    frame_at(&host, far(100.0));
    // RENDER-FAST: the counted frame may be the old world's last one (drawn before the load
    // swapped the sink in) rather than the new world's first: its counter went with the old
    // sink, and the new sink's has never counted (all zero; RENDER-PAR's prof/count2.log, one
    // run in four side by side). Either way counting is off now: two terrain frames drawn
    // with it on would leave the counter holding neither.
    let now = held(&host);
    assert!(now == gpu_part(&loaded) || now == [0; 24], "after the load's counted frame counting stayed on: the counter holds {now:?}, the counted frame {:?}", gpu_part(&loaded));
    assert_eq!(host.free_take_counts(), None, "counts with nobody asking after the load");
    host.set_free(false);
}

/// **COUNT-LOAD: counting asked before the free core exists counts the frame that makes it.**
/// A new world's sink has no core until its first free frame (`free_submit` makes it), and the
/// presenter asks for counting before that frame (`present_free`): with a request pending
/// across a load, the new world's first frame is the one asked for. Deterministically, without
/// the presenter's timing: a fresh sink with the world staged and no core, counting asked, one
/// frame submitted straight down (all terrain): its counts read back with `main > 0`. Then
/// counting off and a far frame drawn: the counter still holds the counted frame's numbers.
/// Rejects an ask dropped for want of a core (the counter then never reads a frame: all zero,
/// and a presenter waiting on a later frame that a settled world never draws: the request
/// lost), and counting left on after the ask is withdrawn.
#[test]
fn counting_asked_before_the_core_exists_counts_the_frame_that_makes_it() {
    let _queues = preview_queues();
    let Some(mut sink) = lit_sink(&world_size()) else { return };
    stage(&mut sink, &terrain(&world_size()));
    assert!(sink.free_work_counts().unwrap().is_none(), "the fixture: a core before the first free frame");
    sink.free_set_counting(true);
    let mut flight = FreeFlight::<()>::default();
    assert!(sink.free_submit(&mut flight, &near().view(SIZE), look(), SIZE, true, ()).unwrap().submitted, "the first frame refused");
    let first = sink.free_work_counts().unwrap().expect("a core after the first frame");
    assert!(first.main > 0, "the frame that made the core was asked for and not counted: {first:?}");

    sink.free_set_counting(false);
    sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
    assert!(sink.free_submit(&mut flight, &far(20.0).view(SIZE), look(), SIZE, false, ()).unwrap().submitted, "the second frame refused");
    let after = sink.free_work_counts().unwrap().expect("the core");
    assert_eq!(gpu_part(&after), gpu_part(&first), "a frame drawn after counting was switched off counted too");
}
