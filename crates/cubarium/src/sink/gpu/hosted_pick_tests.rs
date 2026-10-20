//! ASTRA-RENDER-TESTS-1: independent checks of ASTRA-RENDER-FIX-1's D4, the free camera's
//! cursor pick read in its frame's own submission (`free_cam.rs`: `FreeFlight::set_probe`,
//! `free_submit`, `free_probe`, `free_picks`; `hosted.rs`: `present_free`, `free_deliver`).
//! Oracle: the tools' synchronous read (`free_surface_at`) after a synchronous frame of the
//! same view. A child of the frame tests, for their fixtures; pictures 96 x 64.
#![forbid(unsafe_code)]

use super::*;
use free_cam::ProbeAt;

/// **A pick is handed over with its own frame and never before, even once its texel is read
/// back; the pointer moving between two frames in flight gives each frame its own pick.**
/// Frame 0 probes P0 through camera 0, frame 1 (pointer moved, camera turned) P1 through
/// camera 1; the GPU is made to finish both (the probes are mapped) and no pick is handed over
/// until the frames are; then exactly (0, camera 0, P0, its reference texel) and (1, camera 1,
/// P1, its reference). Frame 2 probes a sky pixel (the pointer off the world): read back but
/// its frame not handed over, its pick waits (frame 1, the newest handed over, does not carry
/// it), then comes with no hit. A probe outside the picture is not taken and its frame still
/// goes. Rejects picks handed over as soon as read, a hand-over test off by one frame, a pick
/// carrying the newest pointer or camera instead of its frame's, and an off-picture probe that
/// breaks the frame or hands over a pick.
#[test]
fn a_pick_waits_for_its_own_frame_and_each_frame_in_flight_keeps_its_own_pointer() {
    let _queues = preview_queues();
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let Some(mut sink) = lit_sink(&c) else { return };
    let world = terrain(&c);
    stage(&mut sink, &world);
    let cams: Vec<CoreCamera> = [20.0f32, 160.0, 90.0]
        .iter()
        .map(|&yaw| CoreCamera::perspective([16.0, 3.0, 8.0], yaw, 35.0, free_cam::FOV_Y_DEG, 30.0))
        .collect();
    let (p0, p1) = ((48u32, 40u32), (30u32, 50u32));
    // References: each camera's texels through the synchronous path, and a sky pixel of
    // camera 2 found by scanning its top rows.
    let mut refs = Vec::new();
    for (i, cam) in cams.iter().enumerate() {
        sink.free_frame(&cam.view(SIZE), look(), SIZE, i == 0).unwrap();
        refs.push((sink.free_surface_at(p0.0, p0.1).unwrap(), sink.free_surface_at(p1.0, p1.1).unwrap()));
    }
    let sky = (0..SIZE.1 / 3)
        .flat_map(|y| (0..SIZE.0).step_by(7).map(move |x| (x, y)))
        .find(|&(x, y)| sink.free_surface_at(x, y).unwrap().is_none())
        .expect("the fixture: camera 2 sees sky in its top third");
    assert!(refs[0].0.is_some() && refs[1].1.is_some() && refs[0].0 != refs[1].1, "the fixture: P0 and P1 meet different terrain ({refs:?})");

    let mut flight = FreeFlight::<usize>::default();
    let mut picks = Vec::new();
    flight.set_probe(Some(ProbeAt { at: p0, radius: 0.0, cam: cams[0], size: SIZE }));
    let sub = sink.free_submit(&mut flight, &cams[0].view(SIZE), look(), SIZE, false, 0).unwrap();
    assert!(sub.submitted && sub.probed, "frame 0: {sub:?}");
    // The pointer moves to P1 and the camera turns while frame 0 is in flight.
    flight.set_probe(Some(ProbeAt { at: p1, radius: 0.0, cam: cams[1], size: SIZE }));
    let sub = sink.free_submit(&mut flight, &cams[1].view(SIZE), look(), SIZE, false, 1).unwrap();
    assert!(sub.submitted && sub.probed, "frame 1: {sub:?}");
    sink.gpu.wait(None, Duration::from_secs(10)).unwrap();
    sink.free_picks(&mut flight, |tag, p, hit| picks.push((tag, p, hit))).unwrap();
    assert!(picks.is_empty(), "picks handed over before any frame was, though read back: {picks:?}");

    let mut shown = Vec::new();
    sink.free_poll(&mut flight, true, |m, _, _, _| shown.push(m)).unwrap();
    assert_eq!(shown, vec![0, 1]);
    sink.free_picks(&mut flight, |tag, p, hit| picks.push((tag, p, hit))).unwrap();
    let expect0 = (0u64, ProbeAt { at: p0, radius: 0.0, cam: cams[0], size: SIZE }, refs[0].0);
    let expect1 = (1u64, ProbeAt { at: p1, radius: 0.0, cam: cams[1], size: SIZE }, refs[1].1);
    assert_eq!(picks, vec![expect0, expect1], "each frame's pick: its own tag, camera, pointer and texel");

    // Frames 0 and 1 handed over, frame 2 (its probe on the sky: the pointer off the world)
    // read back but not handed over: its pick waits; then it comes, with no hit.
    flight.set_probe(Some(ProbeAt { at: sky, radius: 0.0, cam: cams[2], size: SIZE }));
    let sub = sink.free_submit(&mut flight, &cams[2].view(SIZE), look(), SIZE, false, 2).unwrap();
    assert!(sub.submitted && sub.probed, "frame 2: {sub:?}");
    sink.gpu.wait(None, Duration::from_secs(10)).unwrap();
    let mut late = Vec::new();
    sink.free_picks(&mut flight, |tag, p, hit| late.push((tag, p.at, hit))).unwrap();
    assert!(late.is_empty(), "frame 2's pick handed over with frame 1 (the newest handed over), ahead of its own: {late:?}");
    sink.free_poll(&mut flight, true, |m, _, _, _| shown.push(m)).unwrap();
    sink.free_picks(&mut flight, |tag, p, hit| late.push((tag, p.at, hit))).unwrap();
    assert_eq!(late, vec![(2u64, sky, None)], "the sky probe hands over no hit, with its frame");

    // Outside the picture: not taken, the frame still goes, nothing handed over.
    flight.set_probe(Some(ProbeAt { at: (SIZE.0, 5), radius: 0.0, cam: cams[1], size: SIZE }));
    let sub = sink.free_submit(&mut flight, &cams[1].view(SIZE), look(), SIZE, false, 3).unwrap();
    assert!(sub.submitted && !sub.probed, "frame 3, its probe outside the picture: {sub:?}");
    assert!(!sink.free_probe(&mut flight, ProbeAt { at: (3, SIZE.1), radius: 0.0, cam: cams[1], size: SIZE }).unwrap(), "a probe below the picture was taken");
    sink.free_poll(&mut flight, true, |m, _, _, _| shown.push(m)).unwrap();
    assert_eq!(shown, vec![0, 1, 2, 3], "the frames with probes off the world or picture were not all handed over");
    late.clear();
    sink.free_picks(&mut flight, |tag, p, hit| late.push((tag, p.at, hit))).unwrap();
    assert!(late.is_empty(), "an off-picture probe handed a pick over: {late:?}");
}

/// Draw frames until `ok` holds for the published pick, bounded; the pick seen last.
fn pick_until(host: &Hosted, within: Duration, what: &str, ok: impl Fn(&Option<FreePick>) -> bool) {
    let deadline = Instant::now() + within;
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        let pick = host.free_pick();
        if ok(&pick) {
            return;
        }
        assert!(Instant::now() < deadline, "not within {within:?}: {what}; the pick published is {:?}", pick.map(|p| (p.at, p.hit.is_some())));
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The hosted free camera over [`terrain`], hovered at `at` until a pick with a hit arrives.
fn hovered(name: &str, at: (u32, u32)) -> Option<Hosted> {
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return None;
    }
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let world = terrain(&c);
    let host = host(name);
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    host.free_edit_look(|l| l.sun = SunPath::March);
    host.free_set_pointer(Some(at), 2.0);
    pick_until(&host, Duration::from_secs(90), "the first pick with a hit", |p| p.is_some_and(|p| p.at == at && p.hit.is_some()));
    Some(host)
}

/// **The pointer moved outside the picture leaves no pick of where it was.** After a pick
/// with a hit at (48, 32), the pointer goes to (500, 400), outside the 96 x 64 picture; the
/// published pick must become either none or one at (500, 400) with no hit, as the
/// synchronous pick (`free_surface_at`, `None` off the picture) gave before ASTRA D4.
///
/// DEFECT (ASTRA-RENDER-TESTS-1, D4; ignored until fixed): on 351a1052 the old pick (at
/// (48, 32), with its hit) stays published. `TexelProbe::record` refuses a texel off the
/// texture, so `free_submit` reports `probed: false` and `free_probe` returns false; in
/// `present_free` neither publishes anything for the new pointer and `free_picked` never
/// reaches it, so the slot keeps the pick of the old position.
#[test]
#[ignore = "DEFECT: a pointer moved outside the picture keeps the old position's pick published"]
fn defect_a_pointer_moved_outside_the_picture_leaves_no_pick_of_where_it_was() {
    let _queues = preview_queues();
    let Some(host) = hovered("pick-outside", (48, 32)) else { return };
    let out = (500u32, 400u32);
    host.free_set_pointer(Some(out), 2.0);
    host.free_orbit(9.0, 0.0);
    pick_until(&host, Duration::from_secs(10), "the old pick replaced after the pointer left the picture", |p| p.is_none_or(|p| p.at == out && p.hit.is_none()));
    host.set_free(false);
}

/// **The pointer cleared while the camera turns leaves no pick.** After a pick with a hit,
/// the pointer is cleared in the same step as a turn (one controls update, so the presenter's
/// next pass both redraws and sees no pointer); the published pick must become none.
///
/// DEFECT (ASTRA-RENDER-TESTS-1, D4; ignored until fixed; also so before ASTRA-RENDER-FIX-1):
/// on 351a1052 the old pick stays published. `present_free` sets `free_picked = None` after a
/// frame submitted without a probe, so `fs.pointer != st.free_picked` is false and the branch
/// that clears `free_pick` never runs; `free_deliver` publishes nothing with `free_picked`
/// unset either.
#[test]
#[ignore = "DEFECT: clearing the pointer in the same pass as a redraw keeps the old pick published"]
fn defect_the_pointer_cleared_while_the_camera_turns_leaves_no_pick() {
    let _queues = preview_queues();
    let Some(host) = hovered("pick-cleared", (48, 32)) else { return };
    host.with_free(|fs| {
        fs.pointer = None;
        if let Some(r) = fs.rig.as_mut() {
            r.orbit(9.0, 0.0);
        }
    });
    pick_until(&host, Duration::from_secs(10), "no pick once the pointer is cleared", |p| p.is_none());
    host.set_free(false);
}
