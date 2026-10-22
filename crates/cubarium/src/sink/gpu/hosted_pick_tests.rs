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

/// Draw frames until the published pick at `at` satisfies `ok`, bounded; panics with the
/// whole pick seen last.
fn pick_at(host: &Hosted, at: (u32, u32), within: Duration, what: &str, ok: impl Fn(&FreePick) -> bool) -> FreePick {
    let deadline = Instant::now() + within;
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        let pick = host.free_pick();
        if let Some(p) = pick.filter(|p| p.at == at && ok(p)) {
            return p;
        }
        assert!(Instant::now() < deadline, "not within {within:?}: {what}; the pick published is {pick:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// **PICK-STAND: what the pointer is over is what the pick names.** A still world (a soil
/// floor) with a mature vaulttree and an awake browser well apart, seen through the hosted
/// free camera. (1) The pointer at the projected centre of the stand's highest drawn crown
/// cell (read off the packer's own stand grid, so above its root): the pick is a stamped
/// plant cell (kind 2) above the root and its `stand` is that stand's id, with no animal.
/// (2) The pointer at `free_animal_screen(id)`: the pick's `animal` is the browser's id and
/// its `stand` none. (3) The pointer on bare floor: neither. Rejects a pick that carries no
/// stand id (the crown unpickable: the bug the live loop found), one that names the stand
/// only at its root, and a visible animal that does not pick.
#[test]
fn pick_stand_a_crown_pixel_picks_its_stand_and_an_animal_pixel_its_animal() {
    use cubarium_voxel_flora::{PlantStage, Site, Species};
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 48, height: 40, depth: 16, ..Config::default() };
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    let (mut flora, mut fauna) = bare();
    let root = Site { x: 10, y: 1, z: 8 };
    let stand = flora.place_plant(&world, Species::Vaulttree, root, PlantStage::Mature).expect("fixture: the vaulttree");
    let stand = flora.view().stand_at(root).map(|s| s.id).unwrap_or_else(|| panic!("fixture: the stand on its root ({stand:?})"));
    let cubarium_voxel_fauna::Placed::Body { id: animal, .. } = fauna
        .place_body(&world, &flora, cubarium_voxel_fauna::Founder::Browser, cubarium_voxel_fauna::Spot::Face(Site { x: 34, y: 1, z: 8 }), Default::default())
        .expect("fixture: the browser")
    else {
        panic!("fixture: a body")
    };
    let host = host("pick-stand");
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "the first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    host.free_edit_look(|l| l.sun = SunPath::March);

    // The stand's highest drawn crown cell, from the packer's own grid.
    let crown = until(&host, Duration::from_secs(30), "the stand's crown in the packer's grid", || {
        let guard = host.shared.sink.lock().ok()?;
        let stands = &guard.as_ref()?.sink.packer.stands;
        stands
            .cells()
            .filter(|&(x, y, z)| {
                matches!(stands.at(i64::from(x), i64::from(y), z), crate::voxel::stand::Part::Crown { .. })
                    && stands.owner_id(i64::from(x), y, z) == Some(stand)
            })
            .max_by_key(|&(x, y, z)| (y, std::cmp::Reverse((x, z))))
    });
    assert!(crown.1 > root.y + 2, "fixture: the crown cell {crown:?} stands well above the root {root:?}");
    let centre = |(x, y, z): (u32, u32, u32)| [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5];
    host.free_set_focus(centre(crown));
    let screen = |p: [f32; 3]| {
        until(&host, Duration::from_secs(30), "the point on screen", || {
            while host.take_frame().is_some() {}
            host.free_world_screen(p).filter(|s| s.0 >= 0.0 && s.1 >= 0.0 && s.0 < SIZE.0 as f32 && s.1 < SIZE.1 as f32)
        })
    };
    // The focus moves over a few frames; aim once the crown's pixel holds still.
    let mut at = screen(centre(crown));
    for _ in 0..40 {
        let next = screen(centre(crown));
        if (next.0 - at.0).abs() < 0.01 && (next.1 - at.1).abs() < 0.01 {
            break;
        }
        at = next;
        std::thread::sleep(Duration::from_millis(20));
    }
    let px = (at.0 as u32, at.1 as u32);
    host.free_set_pointer(Some(px), 0.0);
    let p = pick_at(&host, px, Duration::from_secs(30), "a pick of the crown naming its stand", |p| p.stand == Some(stand));
    let hit = p.hit.expect("the crown pick has a surface");
    assert_eq!(hit.kind, 2, "the crown pick is a stamped plant cell: {p:?}");
    assert!(hit.cell[1] > root.y + 1, "the pick named the stand above its root: {p:?}");
    assert_eq!(p.animal, None, "{p:?}");

    // The browser, where `free_animal_screen` puts it.
    host.free_set_focus([34.5, 2.5, 8.5]);
    let mut at = (-1.0, -1.0);
    for _ in 0..80 {
        while host.take_frame().is_some() {}
        if let Some(s) = host.free_animal_screen(animal).filter(|s| s.0 >= 0.0 && s.1 >= 0.0 && s.0 < SIZE.0 as f32 && s.1 < SIZE.1 as f32) {
            if (s.0 - at.0).abs() < 0.01 && (s.1 - at.1).abs() < 0.01 {
                break;
            }
            at = s;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(at.0 >= 0.0, "the browser never came on screen (free_animal_screen: {:?})", host.free_animal_screen(animal));
    let px = (at.0 as u32, at.1 as u32);
    host.free_set_pointer(Some(px), 0.0);
    let p = pick_at(&host, px, Duration::from_secs(30), "a pick at free_animal_screen naming the browser", |p| p.animal == Some(animal));
    assert_eq!(p.stand, None, "{p:?}");

    // Bare floor between them: neither.
    let floor = screen([40.5, 2.0, 4.5]);
    let px = (floor.0 as u32, floor.1 as u32);
    host.free_set_pointer(Some(px), 0.0);
    let p = pick_at(&host, px, Duration::from_secs(30), "a pick of the bare floor", |p| p.hit.is_some());
    assert_eq!((p.stand, p.animal, p.hit.map(|h| h.kind)), (None, None, Some(1)), "{p:?}");
    host.set_free(false);
}

/// Draw frames until the free camera's shown frame holds still (the same camera for 300 ms),
/// bounded; that camera and picture size.
fn settled(host: &Hosted, what: &str) -> (CoreCamera, (u32, u32)) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut last, mut since) = (None, Instant::now());
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        let shown = *host.shared.free_shown.lock().unwrap();
        if shown != last {
            (last, since) = (shown, Instant::now());
        } else if let Some(s) = shown
            && since.elapsed() > Duration::from_millis(300)
        {
            return s;
        }
        assert!(Instant::now() < deadline, "the camera never settled: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The render core's whole surface output for the newest free frame (row-major).
fn surface(host: &Hosted) -> Vec<[u32; 4]> {
    let guard = host.shared.sink.lock().unwrap();
    let st = guard.as_ref().expect("a world staged");
    let (core, _) = st.sink.core.as_ref().expect("the render core drew");
    core.read_surface(&st.sink.gpu).expect("the surface read back")
}

fn kind_of(t: [u32; 4]) -> u32 {
    (t[1] >> 11) & 3
}

/// **FIGURE-PICK: a pixel of an animal's drawn body picks it, however far from its anchor;
/// ground beside it and an animal behind terrain do not.** A soil floor with two awake
/// browsers in the open and a third behind a stone wall (from the camera), seen zoomed in
/// (about 8 px a voxel) through the hosted free camera, the pick radius the app's 5 px. For
/// each browser in the open, alone on screen: the oracle is the render core's surface
/// output read whole, where the figure pass marks the pixels an animal covers (kind 3);
/// the pointer goes to such a pixel (all its neighbours covered too) farthest from the
/// browser's anchor and at least `5 + 1.5` voxels' pixels from it (outside the anchor test
/// the pick had), and the pick names that browser, as a figure (kind 3) at the cell it
/// stands in; the pointer on floor 2.5–4 voxels' pixels from the body names no animal. The
/// browser behind the wall: the pointer where its body projects meets the wall and names no
/// animal. Rejects the anchor-distance pick (the body pixel misses), a pick reading
/// another frame's figure list (the two browsers swap), a nearness pick that reaches the
/// floor beside a body or through the wall.
#[test]
fn figure_pick_a_body_pixel_far_from_the_anchor_picks_its_animal_and_terrain_hides_one() {
    use cubarium_voxel_fauna::{Founder, Placed, Spot};
    use cubarium_voxel_flora::Site;
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 48, height: 40, depth: 16, ..Config::default() };
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    // The wall: between the camera (toward −z, above) and the hidden browser.
    for x in 30..=46 {
        for y in 2..=13 {
            for z in 9..=10 {
                set(&mut world, x, y, z, Material::Rock);
            }
        }
    }
    let (flora, mut fauna) = bare();
    let mut place = |x, z| {
        let Placed::Body { id, .. } = fauna.place_body(&world, &flora, Founder::Browser, Spot::Face(Site { x, y: 1, z }), Default::default()).expect("fixture: a browser") else {
            panic!("fixture: a body")
        };
        id
    };
    let (a, b, hidden) = (place(8, 5), place(22, 5), place(38, 13));
    let host = host("figure-pick");
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "the first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    host.free_edit_look(|l| l.sun = SunPath::March);
    let drawn = until(&host, Duration::from_secs(30), "the three figures drawn", || {
        let f = host.shared.figures.lock().ok()?.clone()?;
        let ids: Vec<u64> = f.figures.iter().map(|f| f.id).collect();
        [a, b, hidden].iter().all(|id| ids.contains(id)).then_some(ids)
    });
    assert_eq!(drawn.len(), 3, "fixture: just the three browsers drawn: {drawn:?}");
    // About 8 px a voxel at the focus.
    let cam = until(&host, Duration::from_secs(30), "the free camera framed", || host.free_camera());
    let want = SIZE.1 as f32 / (2.0 * 8.0 * (free_cam::FOV_Y_DEG.to_radians() * 0.5).tan());
    host.free_zoom(want / cam.zoom);
    let anchor = |id: u64| host.shared.animal_world(id).expect("the animal's place");
    let radius = 5.0;
    for (id, other) in [(a, b), (b, a)] {
        let p = anchor(id);
        host.free_set_focus([p[0], p[1] + 0.5, p[2]]);
        let (cam, size) = settled(&host, "on a browser");
        assert_eq!(size, SIZE);
        let at = host.free_animal_screen(id).expect("the browser's anchor on screen");
        if let Some(o) = host.free_animal_screen(other) {
            assert!(o.0 < -40.0 || o.0 > SIZE.0 as f32 + 40.0 || o.1 < -40.0 || o.1 > SIZE.1 as f32 + 40.0, "fixture: the other browser well off screen ({o:?})");
        }
        // The anchor test the pick had: radius + 1.5 voxels' pixels at the anchor's depth.
        let view = cam.view(size);
        let (eye, fwd) = (cam.eye(), view.forward);
        let q = [p[0], p[1] + 0.5, p[2]];
        let depth = (0..3).map(|i| (q[i] - eye[i]) * fwd[i]).sum::<f32>();
        let voxel_px = size.1 as f32 / cam.picture_height() * cam.zoom / depth.max(0.25);
        let s = surface(&host);
        let (w, h) = (size.0 as i32, size.1 as i32);
        let covered = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && kind_of(s[(y * w + x) as usize]) == 3;
        let body: Vec<(i32, i32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| covered(x, y)).collect();
        let far = body
            .iter()
            .copied()
            .filter(|&(x, y)| (-1..=1).all(|dy| (-1..=1).all(|dx| covered(x + dx, y + dy))))
            .map(|(x, y)| (((x as f32 + 0.5 - at.0).powi(2) + (y as f32 + 0.5 - at.1).powi(2)).sqrt(), (x, y)))
            .max_by(|l, r| l.0.total_cmp(&r.0))
            .expect("fixture: the browser covers pixels");
        assert!(
            far.0 > radius + 1.5 * voxel_px,
            "fixture: a body pixel {far:?} beyond the anchor test ({radius} + 1.5 x {voxel_px} px from the anchor at {at:?}; {} body pixels)",
            body.len()
        );
        let px = (far.1.0 as u32, far.1.1 as u32);
        host.free_set_pointer(Some(px), radius);
        let pick = pick_at(&host, px, Duration::from_secs(30), "a body pixel far from the anchor naming its browser", |p| p.animal.is_some());
        assert_eq!(pick.animal, Some(id), "{pick:?}");
        let cell = [p[0].floor().rem_euclid(c.width as f32) as u32, p[1].floor() as u32, p[2].floor() as u32];
        assert_eq!(pick.hit.map(|h| (h.kind, h.cell)), Some((3, cell)), "a figure, at the cell it stands in: {pick:?}");
        assert_eq!(pick.stand, None);

        // Floor beside the body: 2.5 to 4 voxels' pixels from its nearest covered pixel.
        let gap = |x: i32, y: i32| body.iter().map(|&(bx, by)| (((bx - x).pow(2) + (by - y).pow(2)) as f32).sqrt()).fold(f32::MAX, f32::min);
        let beside = (2..h - 2)
            .flat_map(|y| (2..w - 2).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let t = s[(y * w + x) as usize];
                kind_of(t) == 1 && t[1] & 7 == 1
            })
            .map(|(x, y)| ((gap(x, y) - 3.0 * voxel_px).abs(), gap(x, y), (x, y)))
            .filter(|&(_, g, _)| g >= 2.5 * voxel_px && g <= 4.0 * voxel_px)
            .min_by(|l, r| l.0.total_cmp(&r.0))
            .expect("fixture: floor beside the browser");
        let px = (beside.2.0 as u32, beside.2.1 as u32);
        host.free_set_pointer(Some(px), radius);
        let pick = pick_at(&host, px, Duration::from_secs(30), "the floor beside the browser", |p| p.hit.is_some());
        assert_eq!((pick.animal, pick.hit.map(|h| h.kind)), (None, Some(1)), "floor {} px from the body: {pick:?}", beside.1);
    }

    // The browser behind the wall.
    let p = anchor(hidden);
    host.free_set_focus([p[0], p[1] + 0.5, p[2]]);
    let (cam, size) = settled(&host, "on the hidden browser");
    let view = cam.view(size);
    let (eye, fwd) = (cam.eye(), view.forward);
    for up in [0.5f32, 1.5] {
        let q = [p[0], p[1] + up, p[2]];
        let depth = (0..3).map(|i| (q[i] - eye[i]) * fwd[i]).sum::<f32>();
        let at = host.free_world_screen(q).expect("the hidden browser's place on screen");
        assert!(at.0 >= 0.0 && at.1 >= 0.0 && at.0 < size.0 as f32 && at.1 < size.1 as f32, "fixture: {at:?} in the picture");
        let px = (at.0 as u32, at.1 as u32);
        host.free_set_pointer(Some(px), radius);
        let pick = pick_at(&host, px, Duration::from_secs(30), "the wall in front of the hidden browser", |p| p.hit.is_some());
        let hit = pick.hit.unwrap();
        assert!(hit.kind == 1 && (9..=10).contains(&hit.cell[2]) && hit.depth < depth, "fixture: the wall hides the browser there (its depth {depth}): {pick:?}");
        assert_eq!(pick.animal, None, "picked through the wall: {pick:?}");
    }
    host.set_free(false);
}
