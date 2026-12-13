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
    let mut deadline = Deadline::after(within);
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        let pick = host.free_pick();
        if ok(&pick) {
            return;
        }
        assert!(!deadline.passed(), "not within {within:?} (the core's compile not counted): {what}; the pick published is {:?}", pick.map(|p| (p.at, p.hit.is_some())));
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The hosted free camera over [`terrain`], hovered at `at` until a pick with a hit arrives.
fn hovered(name: &str, at: (u32, u32)) -> Option<TestHost> {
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
    let mut deadline = Deadline::after(within);
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while host.take_frame().is_some() {}
        let pick = host.free_pick();
        if let Some(p) = pick.filter(|p| p.at == at && ok(p)) {
            return p;
        }
        assert!(!deadline.passed(), "not within {within:?} (the core's compile not counted): {what}; the pick published is {pick:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// PICK-STAND's world: a soil floor with a mature vaulttree and an awake browser well apart,
/// installed live through the hook (RF-SWITCH 4a: the render feed's path, plants as instances,
/// picks by slot, figures from the encoder's lists), seen through the hosted free camera.
struct StandScene {
    host: TestHost,
    stand: u64,
    animal: u64,
    root_y: u32,
    /// The stand's highest crown cell, read off its instance in the presenter's image of the
    /// lists (so above its root).
    crown: (u32, u32, u32),
}

fn stand_scene(name: &str) -> Option<StandScene> {
    use cubarium_voxel_flora::{PlantStage, Site, Species};
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return None;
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
    // RF-SWITCH 4a: a live world through the hook, as the app installs one: the GPU world
    // and its instances draw it, and the picks go by slot (the render feed's path).
    let host = host(name);
    let mut hook = host.hook();
    hook.installed(&world, &flora, &fauna, cubarium_session::HookClock { tick: world.tick(), stepped: 0, speed: 1.0, paused: true });
    host.set_free(true);
    until(&host, Duration::from_secs(60), "the first frame", || host.take_frame().map(|_| ()));
    host.free_edit_look(|l| l.sun = SunPath::March);
    assert!(host.shared.sink.lock().unwrap().as_ref().is_some_and(|st| st.sink.feeds()), "fixture: the live world is on the GPU world");

    let width = c.width as i32;
    let crown = until(&host, Duration::from_secs(30), "the stand's instance in the presenter's image", || {
        let guard = host.shared.sink.lock().ok()?;
        let img = &guard.as_ref()?.sink.split()?.feed_image;
        let r = img.instances.values().find(|r| r.stand_id() == stand && r.alive())?;
        let shape = img.shapes.get(r.shape as usize)?;
        let a = r.anchor;
        let (ax, ay, az) = ((a & 4095) as i32, (a >> 12 & 1023) as i32, (a >> 22) as i32);
        shape
            .cells
            .iter()
            .filter(|k| matches!(crate::voxel::model::Tag::from_byte(k.tag), Some(crate::voxel::model::Tag::Foliage(_) | crate::voxel::model::Tag::Accent)))
            .map(|k| {
                let (dx, dz) = crate::voxel::model::turn((r.bits & 3) as u8, k.offset[0], k.offset[2]);
                ((ax + dx).rem_euclid(width) as u32, (ay + k.offset[1]) as u32, (az + dz) as u32)
            })
            .max_by_key(|&(x, y, z)| (y, std::cmp::Reverse((x, z))))
    });
    assert!(crown.1 > root.y + 2, "fixture: the crown cell {crown:?} stands well above the root {root:?}");
    Some(StandScene { host, stand, animal, root_y: root.y, crown })
}

/// The centre of voxel `(x, y, z)`.
fn centre((x, y, z): (u32, u32, u32)) -> [f32; 3] {
    [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5]
}

/// Point `p`'s pixel in the newest shown frame, once the camera has settled where it was
/// asked ([`settled`]). Aiming off the shown camera before then aims at a frame from before
/// the camera moved: two equal reads of it prove nothing while no frame came between them (a
/// starved presenter: the suite's tests run at idle priority on a loaded machine).
fn aim(host: &Hosted, p: [f32; 3], what: &str) -> (u32, u32) {
    settled(host, what);
    let s = until(host, Duration::from_secs(30), what, || {
        while host.take_frame().is_some() {}
        host.free_world_screen(p).filter(|s| s.0 >= 0.0 && s.1 >= 0.0 && s.0 < SIZE.0 as f32 && s.1 < SIZE.1 as f32)
    });
    (s.0 as u32, s.1 as u32)
}

/// **PICK-STAND: what the pointer is over is what the pick names.** [`stand_scene`]'s world.
/// (1) The pointer at the projected centre of the stand's highest crown cell: the pick is a
/// plant cell (kind 2) above the root and its `stand` is that stand's id, with no animal.
/// (2) The pointer at `free_animal_screen(id)`: the pick's `animal` is the browser's id and
/// its `stand` none. (3) The pointer on bare floor: neither. Rejects a pick that carries no
/// stand id (the crown unpickable: the bug the live loop found), one that names the stand
/// only at its root, and a visible animal that does not pick.
///
/// REVIEW-RENDER-FIX: each aim waits for the camera to settle ([`aim`]). It used to aim once
/// two reads of the shown camera 20 ms apart agreed; at idle priority on a loaded machine no
/// frame came between them, so it aimed through the camera from before the focus moved (focus
/// (24, 20, 8), the crown's pixel (28, 26)), and the pick there, sky in the settled picture
/// (the crown at (48, 32)), was right and never named the stand.
#[test]
fn pick_stand_a_crown_pixel_picks_its_stand_and_an_animal_pixel_its_animal() {
    crown_and_body_picks(None);
}

#[test]
fn temporal_crown_and_animal_pick_through_the_hosted_pointer() {
    crown_and_body_picks(Some(1.0));
}

#[test]
fn temporal_upscaled_crown_and_animal_pick_through_the_hosted_pointer() {
    crown_and_body_picks(Some(2.0));
}

#[test]
fn temporal_quality_crown_and_animal_pick_through_the_hosted_pointer() {
    crown_and_body_picks(Some(1.5));
}

/// FSR-PORT (the fsr-spike trial's pick test): Smooth at 50 % resolved by FSR picks the crown's
/// stand, the animal's body and the ground under the hosted pointer as the game's resolve does.
#[test]
fn fsr_performance_picks_the_crown_body_and_ground_through_the_hosted_pointer() {
    crown_and_body_picks_through(Some((cubarium_voxel::registry::Antialiasing::Smooth, 2.0)),
        cubarium_voxel::registry::SmoothResolve::Fsr);
}

/// AA-SETTINGS (independent pass): the render scale applies under Four samples and Off too,
/// brought up by the bilinear pass. A click on a plant or an animal at 67 % (or Off at 50 %)
/// must land on the same thing as at 100 %. Rejects a pick read through the picture's grid
/// on the smaller scene (a texel off by the ratio: sky or floor instead of the crown), or a
/// pick that keeps the 100 % mapping while the scene is drawn scaled.
#[test]
fn four_samples_two_thirds_crown_and_animal_pick_through_the_hosted_pointer() {
    crown_and_body_picks_under(Some((cubarium_voxel::registry::Antialiasing::FourSamples, 1.5)));
}

#[test]
fn off_half_crown_and_animal_pick_through_the_hosted_pointer() {
    crown_and_body_picks_under(Some((cubarium_voxel::registry::Antialiasing::Off, 2.0)));
}

fn crown_and_body_picks(ratio: Option<f32>) {
    crown_and_body_picks_under(ratio.map(|r| (cubarium_voxel::registry::Antialiasing::Smooth, r)));
}

fn crown_and_body_picks_under(sampling: Option<(cubarium_voxel::registry::Antialiasing, f32)>) {
    crown_and_body_picks_through(sampling, cubarium_voxel::registry::SmoothResolve::Own);
}

fn crown_and_body_picks_through(sampling: Option<(cubarium_voxel::registry::Antialiasing, f32)>,
    resolve: cubarium_voxel::registry::SmoothResolve) {
    let _queues = preview_queues();
    let Some(StandScene { host, stand, animal, root_y, crown }) = stand_scene("pick-stand") else { return };
    if let Some((mode, ratio)) = sampling {
        host.set_antialiasing(mode);
        host.set_render_ratio(ratio);
    }
    host.set_smooth_resolve(resolve);
    host.free_set_focus(centre(crown));
    let px = aim(&host, centre(crown), "the crown on screen");
    host.free_set_pointer(Some(px), 0.0);
    let p = pick_at(&host, px, Duration::from_secs(30), "a pick of the crown naming its stand", |p| p.stand == Some(stand));
    let hit = p.hit.expect("the crown pick has a surface");
    assert_eq!(hit.kind, 2, "the crown pick is a stamped plant cell: {p:?}");
    assert!(hit.cell[1] > root_y + 1, "the pick named the stand above its root: {p:?}");
    assert_eq!(p.animal, None, "{p:?}");
    if let Some((mode, ratio)) = sampling.filter(|s| s.1 > 1.0) {
        // The fixture: the pick was read from a scene drawn smaller than the picture.
        let guard = host.shared.sink.lock().unwrap();
        let st = guard.as_ref().expect("a world staged");
        let (surface, _) = st.sink.core.as_ref().expect("the render core drew").0.surface_texel((0, 0)).unwrap();
        assert!(surface.width() < SIZE.0 && surface.height() < SIZE.1,
            "{mode:?} at ratio {ratio}: the scene was drawn at {} x {}, not scaled", surface.width(), surface.height());
    }

    // The browser, where `free_animal_screen` puts it (the world is paused: it stays).
    host.free_set_focus([34.5, 2.5, 8.5]);
    settled(&host, "the camera on the browser");
    let at = until(&host, Duration::from_secs(30), "the browser on screen", || {
        while host.take_frame().is_some() {}
        host.free_animal_screen(animal).filter(|s| s.0 >= 0.0 && s.1 >= 0.0 && s.0 < SIZE.0 as f32 && s.1 < SIZE.1 as f32)
    });
    let px = (at.0 as u32, at.1 as u32);
    host.free_set_pointer(Some(px), 0.0);
    let p = pick_at(&host, px, Duration::from_secs(30), "a pick at free_animal_screen naming the browser", |p| p.animal == Some(animal));
    assert_eq!(p.stand, None, "{p:?}");

    // Bare floor between them: neither.
    let px = aim(&host, [40.5, 2.0, 4.5], "the bare floor on screen");
    host.free_set_pointer(Some(px), 0.0);
    let p = pick_at(&host, px, Duration::from_secs(30), "a pick of the bare floor", |p| p.hit.is_some());
    assert_eq!((p.stand, p.animal, p.hit.map(|h| h.kind)), (None, None, Some(1)), "{p:?}");
    host.set_free(false);
}

/// **A pick describes the picture now on screen, with the pointer held still.** The camera
/// settles on the crown and the crown's pixel P is read; the camera moves to the floor (P now
/// over something else: checked, the fixture) and the pointer is set on P; then the camera
/// comes back to the crown, the pointer never moving. Once settled, the pick at P must name
/// the stand again. Rejects a pick read only when the pointer moves (or only on its first
/// frame): what the pointer was over before the camera moved would stay published.
#[test]
fn a_still_pointer_picks_what_the_camera_brings_under_it() {
    let _queues = preview_queues();
    let Some(StandScene { host, stand, crown, .. }) = stand_scene("pick-still") else { return };
    host.free_set_focus(centre(crown));
    let px = aim(&host, centre(crown), "the crown on screen");
    host.free_set_focus([40.5, 2.0, 4.5]);
    settled(&host, "the camera on the floor");
    host.free_set_pointer(Some(px), 0.0);
    let away = pick_at(&host, px, Duration::from_secs(30), "a pick at the crown's old pixel, the camera away", |_| true);
    assert_ne!(away.stand, Some(stand), "fixture: with the camera on the floor, {px:?} is not over the stand: {away:?}");
    host.free_set_focus(centre(crown));
    settled(&host, "the camera back on the crown");
    pick_at(&host, px, Duration::from_secs(30), "the still pointer's pick naming the stand the camera brought under it", |p| p.stand == Some(stand));
    host.set_free(false);
}

/// Draw frames until the free camera's shown frame has landed on the asked camera (focus,
/// yaw and zoom; the drawn tilt may be lifted clear of the ground) and holds still (the same
/// camera for 300 ms), bounded; that camera and picture size. A quiet gap alone is not
/// enough: a frame stalled past 300 ms mid-ease (the hardware sun compiling beside a cold
/// render core) would hand back a camera still on its way.
fn settled(host: &Hosted, what: &str) -> (CoreCamera, (u32, u32)) {
    let mut deadline = Deadline::after(Duration::from_secs(30));
    let (mut last, mut since) = (None, Instant::now());
    let landed = |c: &CoreCamera| {
        host.free_camera().is_some_and(|t| {
            (0..3).all(|i| (t.focus[i] - c.focus[i]).abs() < 1e-3)
                && ((t.yaw_deg - c.yaw_deg + 540.0).rem_euclid(360.0) - 180.0).abs() < 1e-3
                && (t.zoom / c.zoom - 1.0).abs() < 1e-4
        })
    };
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
            && landed(&s.0)
        {
            return s;
        }
        assert!(!deadline.passed(), "the camera never settled (the core's compile not counted): {what}");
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
/// (about 14 px a voxel) through the hosted free camera, the pick radius the app's 5 px. For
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
    // The fixture looks over a wall from close by: the camera as it was when this was written
    // (the lift), not the eye's clearance (CAM-COLLIDE), which would hold it up off the wall.
    host.free_set_collide(free_cam::Collide::Lift { margin: 1.0 });
    host.free_edit_look(|l| l.sun = SunPath::March);
    let drawn = until(&host, Duration::from_secs(30), "the three figures drawn", || {
        let f = host.shared.figures.lock().ok()?.clone()?;
        let ids: Vec<u64> = f.figures.iter().map(|f| f.id).collect();
        [a, b, hidden].iter().all(|id| ids.contains(id)).then_some(ids)
    });
    assert_eq!(drawn.len(), 3, "fixture: just the three browsers drawn: {drawn:?}");
    // At 14 px a voxel the coarse body reaches past the old anchor test, with floor still in view.
    let cam = until(&host, Duration::from_secs(30), "the free camera framed", || host.free_camera());
    let want = SIZE.1 as f32 / (2.0 * 14.0 * (free_cam::FOV_Y_DEG.to_radians() * 0.5).tan());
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

// --- FIGURE-PICK-TESTS: independent checks ---------------------------------------------------
//
// Oracles: the animals' own poses in the sim (where they stand, how far from the camera), the
// render core's surface output read whole (which pixels a figure covers and at what depth),
// points projected through the shown camera, and the posed cells of a figure's model. Never
// the pick's own answer.

/// A soil floor (bedrock at y 0, soil at y 1) and, if given, a rock wall `(x, z, top y)`.
fn indep_world(c: &Config, wall: Option<(std::ops::RangeInclusive<u32>, std::ops::RangeInclusive<u32>, u32)>) -> World {
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    if let Some((xs, zs, top)) = wall {
        for x in xs {
            for y in 2..=top {
                for z in zs.clone() {
                    set(&mut world, x, y, z, Material::Rock);
                }
            }
        }
    }
    world
}

/// An awake browser on the soil at column `(x, z)`, facing +x (across the camera's view);
/// its id and, from its pose in the sim, the cell it stands in (x on the ring) and its place
/// in voxels.
fn indep_browser(fauna: &mut cubarium_voxel_fauna::Fauna, world: &World, flora: &Flora, c: &Config, x: u32, z: u32) -> (u64, [u32; 3], [f32; 3]) {
    use cubarium_voxel_fauna::{BodySpec, Founder, Placed, Spot};
    let spec = BodySpec { heading_rad: std::f64::consts::FRAC_PI_2, ..Default::default() };
    let id = match fauna.place_body(world, flora, Founder::Browser, Spot::Face(cubarium_voxel_flora::Site { x, y: 1, z }), spec) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: a browser at ({x}, {z}): {other:?}"),
    };
    let a = fauna.animals().iter().find(|a| a.id == id).expect("fixture: the browser placed");
    let v = c.voxel_m;
    let p = [a.pose.x / v, a.pose.y_m / v, a.pose.z / v];
    let cell = [(p[0].floor() as i64).rem_euclid(i64::from(c.width)) as u32, (p[1] + 1e-6).floor() as u32, p[2].floor() as u32];
    (id, cell, p.map(|x| x as f32))
}

/// Stage `world` with `fauna` on a hosted free camera (sun at March), until every one of
/// `ids` is drawn as a figure.
fn indep_host(name: &str, world: World, flora: Flora, fauna: cubarium_voxel_fauna::Fauna, ids: &[u64]) -> TestHost {
    let host = host(name);
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "the first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    host.free_edit_look(|l| l.sun = SunPath::March);
    until(&host, Duration::from_secs(30), "every browser drawn as a figure", || {
        let f = host.shared.figures.lock().ok()?.clone()?;
        ids.iter().all(|id| f.figures.iter().any(|p| p.id == *id)).then_some(())
    });
    // The free camera frames only once the render core's pipelines are ready, and a key no
    // earlier test warmed (the torus's own) compiles cold: 43 s and 89 s on the 5090. Wait on
    // the store's own state, bounded, then the framing.
    until(&host, Duration::from_secs(240), "the render core's pipelines ready", || {
        let guard = host.shared.sink.lock().ok()?;
        let st = guard.as_ref()?;
        let stage = stage_of(st.sink.renderer.world_layout(), &st.sink.renderer.params());
        assert_ne!(stage, "failed", "the render core's pipelines failed to build");
        (stage == "ready").then_some(())
    });
    until(&host, Duration::from_secs(30), "the free camera framed", || host.free_camera());
    host
}

/// Look at `p` from about `px` picture pixels a voxel; the shown camera, its size and the
/// pixels a voxel measures at `p` (two points a voxel apart projected).
fn indep_look(host: &Hosted, p: [f32; 3], px: f32, what: &str) -> (CoreCamera, (u32, u32), f32) {
    let cam = host.free_camera().expect("the free camera framed");
    let want = SIZE.1 as f32 / (2.0 * px * (free_cam::FOV_Y_DEG.to_radians() * 0.5).tan());
    host.free_zoom(want / cam.zoom);
    host.free_set_focus(p);
    let (cam, size) = settled(host, what);
    let a = host.free_world_screen(p).expect("the focus on screen");
    let b = host.free_world_screen([p[0] + 1.0, p[1], p[2]]).expect("the focus on screen");
    (cam, size, ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt())
}

/// View depth of `p` (voxels, on the ring lap nearest the focus) through `cam`.
fn indep_depth(cam: &CoreCamera, size: (u32, u32), width: u32, p: [f32; 3]) -> f32 {
    let w = width as f32;
    let dx = p[0] - cam.focus[0];
    let p = [cam.focus[0] + dx - w * (dx / w).round(), p[1], p[2]];
    let (view, eye) = (cam.view(size), cam.eye());
    (0..3).map(|i| (p[i] - eye[i]) * view.forward[i]).sum()
}

/// **FIGURE-PICK-TESTS (requirements 4, 5): a pick names the figure its own frame drew at the
/// pixel, and reports the cell the animal stands in, x wrapped on the ring.** Three browsers on
/// a 64-wide floor, the first (A) alone on screen at about 8 px a voxel; the pointer on an
/// interior pixel of its body (the surface output's kind 3, others well off screen) picks A
/// as the app runs. Then, the renderer held, the presenter's own passes probe a second interior
/// pixel while the frames' kept figure lists are changed as moving animals change them: in
/// the probed frame's own list A stands a whole ring lap to the west (the same place: the
/// track keeps an animal walking over the seam continuous), and a newer frame's list (kept
/// last, and the newest drawn) has every index naming another animal. The pick must name A at
/// the cell its pose in the sim stands in. Rejects a pick matched to the newest frame's figures
/// (an index from an older frame naming a different animal), a hit cell left as the raw index
/// or not wrapped at the seam (x a lap out, or clamped).
#[test]
fn figure_pick_indep_a_pick_names_its_own_frames_figure_at_the_wrapped_cell_it_stands_in() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 64, height: 32, depth: 16, ..Config::default() };
    let world = indep_world(&c, None);
    let (flora, mut fauna) = bare();
    let placed: Vec<_> = [(8, 6), (30, 6), (50, 6)].iter().map(|&(x, z)| indep_browser(&mut fauna, &world, &flora, &c, x, z)).collect();
    let ids: Vec<u64> = placed.iter().map(|p| p.0).collect();
    let (a, a_cell, a_at) = placed[0];
    let host = indep_host("figure-pick-indep-frame", world, flora, fauna, &ids);
    let (_, size, vpx) = indep_look(&host, [a_at[0], a_at[1] + 0.5, a_at[2]], 8.0, "on browser A");
    assert!((6.0..=11.0).contains(&vpx), "fixture: about 8 px a voxel, {vpx}");
    for &(id, _, p) in &placed[1..] {
        if let Some(o) = host.free_world_screen([p[0], p[1] + 0.5, p[2]]) {
            assert!(o.0 < -40.0 || o.0 > size.0 as f32 + 40.0 || o.1 < -40.0 || o.1 > size.1 as f32 + 40.0, "fixture: browser {id} well off screen ({o:?})");
        }
    }
    let s = surface(&host);
    let (w, h) = (size.0 as i32, size.1 as i32);
    let covered = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && kind_of(s[(y * w + x) as usize]) == 3;
    let interior: Vec<(u32, u32)> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| (-1..=1).all(|dy| (-1..=1).all(|dx| covered(x + dx, y + dy))))
        .map(|(x, y)| (x as u32, y as u32))
        .collect();
    assert!(interior.len() >= 2, "fixture: browser A covers interior pixels ({} found)", interior.len());
    let (p0, p1) = (interior[0], interior[interior.len() - 1]);
    let radius = 5.0;
    host.free_set_pointer(Some(p0), radius);
    let pick = pick_at(&host, p0, Duration::from_secs(30), "browser A's body", |p| p.animal.is_some());
    assert_eq!((pick.animal, pick.hit.map(|h| (h.kind, h.cell))), (Some(a), Some((3, a_cell))), "A's body as the app runs: {pick:?}");

    // The renderer held: the presenter's own passes probe p1, the kept lists changed.
    let pick = {
        let mut guard = host.shared.sink.lock().unwrap();
        let st = guard.as_mut().expect("a world staged");
        let mut out = Vec::new();
        host.shared.free_deliver(st, true, &mut out).unwrap();
        *host.shared.free_pick.lock().unwrap() = None;
        host.free_set_pointer(Some(p1), radius);
        let mut passes = 0;
        while st.free_picked != Some(Some((p1.0, p1.1, radius))) {
            host.shared.present_free(st, &mut out).unwrap();
            passes += 1;
            assert!(passes < 20, "the presenter never probed p1 (free_picked {:?})", st.free_picked);
            if st.free_picked != Some(Some((p1.0, p1.1, radius))) {
                // Not taken this pass (no probe slot free): let the GPU finish, hand over.
                let _ = st.sink.gpu.wait(None, Duration::from_millis(200));
                host.shared.free_deliver(st, true, &mut out).unwrap();
            }
        }
        let kept = st.free_figures.clone();
        let newest = host.shared.figures.lock().unwrap().clone();
        let lap = c.width as f32;
        for entry in st.free_figures.iter_mut() {
            let mut f = (*entry.1).clone();
            for p in f.figures.iter_mut().filter(|p| p.id == a) {
                p.pos[0] -= lap;
            }
            entry.1 = Arc::new(f);
        }
        let mut other = (*kept.back().expect("the frames' figures kept").1).clone();
        other.figures.rotate_left(1);
        assert!(other.figures.iter().zip(&kept.back().unwrap().1.figures).all(|(o, k)| o.id != k.id), "fixture: every index names another animal");
        st.free_figures.push_back((u64::MAX, Arc::new(other.clone())));
        *host.shared.figures.lock().unwrap() = Some(Arc::new(other));
        let deadline = Instant::now() + Duration::from_secs(10);
        let pick = loop {
            let _ = st.sink.gpu.wait(None, Duration::from_millis(200));
            host.shared.free_deliver(st, true, &mut out).unwrap();
            if let Some(p) = host.free_pick().filter(|p| p.at == p1) {
                break p;
            }
            assert!(Instant::now() < deadline, "no pick handed over for p1");
            std::thread::sleep(Duration::from_millis(2));
        };
        st.free_figures = kept;
        *host.shared.figures.lock().unwrap() = newest;
        pick
    };
    assert_eq!(pick.animal, Some(a), "the pick named another frame's figure: {pick:?}");
    assert_eq!(pick.hit.map(|h| (h.kind, h.cell)), Some((3, a_cell)), "a figure, at the cell A stands in, x on the ring: {pick:?}");
    host.set_free(false);
}

/// **FIGURE-PICK-TESTS (requirements 2, 3): where two figures overlap the nearer picks; a
/// figure a few pixels big picks from just off its body, and never from far off it or through
/// a wall.** A 128-wide floor: browser N, and F 4 voxels behind it (from the camera) and 2 to
/// the east; a lone browser L far from them; a rock wall with browser H behind it.
/// Zoomed in (about 8 px a voxel) and looking down at 20° on N and F: the pointer where one of F's
/// posed model cells projects but the surface output shows a figure nearer than F's depth names N;
/// a figure pixel at F's depth names F. Zoomed out (about 1.5 px a voxel) on L, pick radius
/// the app's 5 px: a floor pixel 1–2 px from L's covered pixels (floor behind L) names L; one
/// 5 + 4 voxels' pixels or more from every figure pixel names none; the wall where H's place
/// projects names none. Rejects a nearness pick that ignores the figure texel and depth (F
/// named over N), a lost or over-tight small-target fallback (L missed), one that reaches too
/// far (L named from far off), and one that reaches through the wall.
#[test]
fn figure_pick_indep_the_nearer_figure_picks_and_a_small_one_picks_only_near_and_in_front() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    // Each group well off screen from the others at either zoom (the far one shows about 64
    // voxels across).
    let c = Config { width: 128, height: 32, depth: 20, ..Config::default() };
    let world = indep_world(&c, Some((86..=98, 11..=12, 13)));
    let (flora, mut fauna) = bare();
    let n = indep_browser(&mut fauna, &world, &flora, &c, 50, 4);
    let f = indep_browser(&mut fauna, &world, &flora, &c, 52, 8);
    let l = indep_browser(&mut fauna, &world, &flora, &c, 8, 6);
    let hid = indep_browser(&mut fauna, &world, &flora, &c, 92, 15);
    let all = [n, f, l, hid];
    let host = indep_host("figure-pick-indep-overlap", world, flora, fauna, &all.map(|b| b.0));
    let up = |p: [f32; 3], k: f32| [p[0], p[1] + k, p[2]];
    let radius = 5.0;

    // The shallower pitch puts N in front of F's coarse body while leaving part of F exposed.
    host.free_orbit(0.0, -10.0);
    let mid = [(n.2[0] + f.2[0]) * 0.5, n.2[1] + 0.5, (n.2[2] + f.2[2]) * 0.5];
    let (cam, size, vpx) = indep_look(&host, mid, 8.0, "on N and F");
    assert!((6.0..=11.0).contains(&vpx), "fixture: about 8 px a voxel, {vpx}");
    let (dn, df) = (indep_depth(&cam, size, c.width, up(n.2, 0.5)), indep_depth(&cam, size, c.width, up(f.2, 0.5)));
    assert!(dn < df - 2.5, "fixture: N nearer the camera than F ({dn} vs {df})");
    let split = (dn + df) * 0.5;
    let s = surface(&host);
    let (w, h) = (size.0 as i32, size.1 as i32);
    let texel = |x: i32, y: i32| (x >= 0 && y >= 0 && x < w && y < h).then(|| s[(y * w + x) as usize]);
    let fig_depth = |x: i32, y: i32| texel(x, y).filter(|t| kind_of(*t) == 3).map(|t| f32::from_bits(t[2]));
    let interior = |x: i32, y: i32, near: bool| (-1..=1).all(|dy| (-1..=1).all(|dx| fig_depth(x + dx, y + dy).is_some_and(|d| (d < split - 0.3) == near && (d > split + 0.3) != near)));
    // F's posed model cells (the frame's tile: anchor, axes, each cell half a voxel up).
    let figs = host.shared.figures.lock().unwrap().clone().expect("the figures drawn");
    let pf = figs.figures.iter().find(|p| p.id == f.0).expect("F drawn");
    let f_cells: Vec<[f32; 3]> = figs.voxels[pf.first as usize..(pf.first + pf.count) as usize]
        .iter()
        .map(|v| {
            let o = v.offset().map(f32::from);
            let l = [o[0], o[1] + 0.5, o[2]];
            [0, 1, 2].map(|i| pf.pos[i] + pf.axes[0][i] * l[0] + pf.axes[1][i] * l[1] + pf.axes[2][i] * l[2])
        })
        .collect();
    let behind_n = f_cells
        .iter()
        .filter_map(|&p| {
            let at = host.free_world_screen(p)?;
            let (x, y) = (at.0.floor() as i32, at.1.floor() as i32);
            (interior(x, y, true) && fig_depth(x, y)? < indep_depth(&cam, size, c.width, p) - 1.5).then_some((x as u32, y as u32))
        })
        .next()
        .expect("fixture: a cell of F behind N's drawn body");
    host.free_set_pointer(Some(behind_n), radius);
    let pick = pick_at(&host, behind_n, Duration::from_secs(30), "N drawn over F", |p| p.animal.is_some());
    assert_eq!(pick.animal, Some(n.0), "where N and F overlap, N is nearer: {pick:?}");
    let f_shown = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .find(|&(x, y)| interior(x, y, false))
        .map(|(x, y)| (x as u32, y as u32))
        .expect("fixture: F shows past N");
    host.free_set_pointer(Some(f_shown), radius);
    let pick = pick_at(&host, f_shown, Duration::from_secs(30), "F where it shows", |p| p.animal.is_some());
    assert_eq!(pick.animal, Some(f.0), "F where the surface shows it: {pick:?}");

    // L small, far zoom.
    host.free_orbit(0.0, 10.0);
    let (cam, size, vpx) = indep_look(&host, up(l.2, 0.5), 1.5, "on L, far");
    assert!((1.0..=2.5).contains(&vpx), "fixture: about 1.5 px a voxel, {vpx}");
    let at_l = host.free_world_screen(up(l.2, 0.5)).expect("L on screen");
    let dl = indep_depth(&cam, size, c.width, up(l.2, 0.5));
    let others: Vec<(f32, f32)> = [n, f, hid].iter().filter_map(|b| host.free_world_screen(up(b.2, 0.5))).collect();
    for o in &others {
        assert!(((o.0 - at_l.0).powi(2) + (o.1 - at_l.1).powi(2)).sqrt() > 30.0, "fixture: the others well apart from L on screen ({o:?}, L {at_l:?})");
    }
    let s = surface(&host);
    let (w, h) = (size.0 as i32, size.1 as i32);
    let pixels: Vec<(i32, i32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).collect();
    let figure_px: Vec<(i32, i32)> = pixels.iter().copied().filter(|&(x, y)| kind_of(s[(y * w + x) as usize]) == 3).collect();
    let near_l = |&(x, y): &(i32, i32)| ((x as f32 + 0.5 - at_l.0).powi(2) + (y as f32 + 0.5 - at_l.1).powi(2)).sqrt() < 16.0;
    let body: Vec<(i32, i32)> = figure_px.iter().copied().filter(near_l).collect();
    assert!(!body.is_empty(), "fixture: L covers pixels at the far zoom");
    let gap = |set: &[(i32, i32)], x: i32, y: i32| set.iter().map(|&(bx, by)| (((bx - x).pow(2) + (by - y).pow(2)) as f32).sqrt()).fold(f32::MAX, f32::min);
    let apart = |x: i32, y: i32| others.iter().all(|o| ((x as f32 + 0.5 - o.0).powi(2) + (y as f32 + 0.5 - o.1).powi(2)).sqrt() > 25.0);
    // Floor (or wall) behind L, so L stands in front of the surface there.
    let behind_l: Vec<(i32, i32)> = pixels
        .iter()
        .copied()
        .filter(|&(x, y)| {
            let t = s[(y * w + x) as usize];
            kind_of(t) == 1 && f32::from_bits(t[2]) >= dl + 3.0 && apart(x, y)
        })
        .collect();
    let close = behind_l
        .iter()
        .copied()
        .map(|(x, y)| (gap(&body, x, y), (x, y)))
        .filter(|&(g, _)| (1.0..=2.0).contains(&g))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("fixture: floor behind L just off its body");
    let px = (close.1.0 as u32, close.1.1 as u32);
    host.free_set_pointer(Some(px), radius);
    let pick = pick_at(&host, px, Duration::from_secs(30), "floor just off small L", |p| p.hit.is_some() && p.animal.is_some());
    assert_eq!(pick.animal, Some(l.0), "{} px off L's body: {pick:?}", close.0);
    let lo = radius + 4.0 * vpx + 2.0;
    let far = behind_l
        .iter()
        .copied()
        .map(|(x, y)| (gap(&figure_px, x, y), gap(&body, x, y), (x, y)))
        .filter(|&(g, gl, _)| g >= lo && gl == g && g <= radius + 6.0 * vpx + 4.0)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("fixture: floor behind L, well off it");
    let px = (far.2.0 as u32, far.2.1 as u32);
    host.free_set_pointer(Some(px), radius);
    let pick = pick_at(&host, px, Duration::from_secs(30), "floor well off L", |p| p.hit.is_some());
    assert_eq!((pick.animal, pick.hit.map(|h| h.kind)), (None, Some(1)), "{} px off every figure ({vpx} px a voxel): {pick:?}", far.0);

    // H behind the wall, at the far zoom.
    let (cam, size, _) = indep_look(&host, up(hid.2, 0.5), 1.5, "on H, far");
    for k in [0.5f32, 1.5] {
        let q = up(hid.2, k);
        let at = host.free_world_screen(q).expect("H's place on screen");
        assert!(at.0 >= 0.0 && at.1 >= 0.0 && at.0 < size.0 as f32 && at.1 < size.1 as f32, "fixture: {at:?} in the picture");
        let px = (at.0 as u32, at.1 as u32);
        host.free_set_pointer(Some(px), radius);
        let pick = pick_at(&host, px, Duration::from_secs(30), "the wall in front of H", |p| p.hit.is_some());
        let hit = pick.hit.unwrap();
        let dh = indep_depth(&cam, size, c.width, q);
        assert!(hit.kind == 1 && (11..=12).contains(&hit.cell[2]) && hit.depth < dh - 1.0, "fixture: the wall hides H there (H at depth {dh}): {pick:?}");
        assert_eq!(pick.animal, None, "picked through the wall at the far zoom: {pick:?}");
    }
    host.set_free(false);
}

/// **WRAP-APP: on a torus a pick across the x seam, the z seam and the corner names the same
/// cell as one from beside it, and the world is free camera only** (the z twin of
/// `figure_pick_indep_a_pick_names_its_own_frames_figure_at_the_wrapped_cell_it_stands_in`). A
/// 64 x 32 x 64 torus floor with a rock pillar on column (0, 0) and a browser at (2, 1). The
/// focus is put beside the pillar's far copies — across x (62, 0.5), across z (0.5, 62), across
/// the corner (62, 62) — and beside it (1, 1); each time the pointer at the pillar top's centre,
/// projected at its copy nearest the focus (`free_world_screen`), picks terrain at cell
/// (0, 6, 0), its top face. Across the corner the pointer at `free_animal_screen` picks the
/// browser, at the cell it stands in (canonical, z on the first lap) when the figure texel is
/// hit. `set_free(false)` leaves the free camera on. Rejects picks or screen positions that
/// take the far lap in z, a figure cell left a lap out in z, and a torus that draws the fixed view.
#[test]
fn wrap_app_picks_across_both_seams_of_a_torus_name_the_same_cell() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 64, height: 32, depth: 64, topology: cubarium_voxel::Topology::Torus, ..Config::default() };
    let world = indep_world(&c, Some((0..=0, 0..=0, 6)));
    let (flora, mut fauna) = bare();
    let (a, a_cell, _) = indep_browser(&mut fauna, &world, &flora, &c, 2, 1);
    let host = indep_host("wrap-app-picks", world, flora, fauna, &[a]);
    assert!(host.free_only(), "a torus world is free camera only");
    host.set_free(false);
    assert!(host.free_on(), "set_free(false) leaves a torus in the free camera");
    let top = [0.5, 7.0, 0.5];
    for (name, focus) in [("beside", [1.0, 7.0, 1.0]), ("across x", [62.0, 7.0, 0.5]), ("across z", [0.5, 7.0, 62.0]), ("across the corner", [62.0, 7.0, 62.0])] {
        let (cam, size, _) = indep_look(&host, focus, 8.0, name);
        assert!((cam.focus[2] - focus[2]).abs() < 0.05, "{name}: the focus held on its lap in z ({:?})", cam.focus);
        let s = host.free_world_screen(top).expect("the pillar's top on screen");
        assert!(s.0 >= 0.0 && s.1 >= 0.0 && s.0 < size.0 as f32 && s.1 < size.1 as f32, "{name}: the near copy on screen {s:?}");
        let at = (s.0 as u32, s.1 as u32);
        host.free_set_pointer(Some(at), 0.0);
        let pick = pick_at(&host, at, Duration::from_secs(30), name, |p| p.hit.is_some());
        assert_eq!(pick.hit.map(|h| (h.kind, h.cell, h.face)), Some((1, [0, 6, 0], 1)), "{name}: the pillar's top: {pick:?}");
        if name == "across the corner" {
            let s = host.free_animal_screen(a).expect("the browser on screen");
            let at = (s.0 as u32, s.1 as u32);
            host.free_set_pointer(Some(at), 5.0);
            let pick = pick_at(&host, at, Duration::from_secs(30), "the browser across the corner", |p| p.animal.is_some());
            assert_eq!(pick.animal, Some(a), "the browser across the corner: {pick:?}");
            if let Some(h) = pick.hit.filter(|h| h.kind == 3) {
                assert_eq!(h.cell, a_cell, "the figure's cell on the first lap: {pick:?}");
            }
        }
    }
    host.set_free(false);
    // WRAP-APP-2: the renderer, then the shared device, before the process ends (this test
    // once passed and then crashed on the way out, in the driver's SPIR-V compiler).
    drop(host);
    crate::sink::gpu::voxel::warm::quiesce();
}

/// **WRAP-APP-2: a renderer dropped right after its first frame, with its render core's
/// pipelines being compiled, joins that compile, and the shared device then goes in order**
/// (`warm::quiesce`), so the process exits cleanly: the test's own process ending without a
/// signal is the check (nextest reports a SIGSEGV on the way out as a failure). A 48 x 32 x
/// 48 torus, a size no other test draws. The free camera is asked for at the first frame, so
/// the presenter claims the core build; the drop comes as soon as the store holds the key
/// (building, or built when the disk cache makes it quick). After the drop no build of the
/// key is in flight, and after `quiesce` the store holds nothing of it. Rejects a drop that
/// leaves the core's build running (the store still `building`) and a quiesce that keeps
/// the built pipelines (and so the device).
#[test]
fn wrap_app_teardown_a_renderer_dropped_while_its_core_compiles_lets_the_process_exit() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 48, height: 32, depth: 48, topology: cubarium_voxel::Topology::Torus, ..Config::default() };
    let world = indep_world(&c, Some((0..=0, 0..=0, 6)));
    let (flora, fauna) = bare();
    let host = bare_host("wrap-app-teardown");
    let prepared = Arc::new(Prepared { world, flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "the first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    let (layout, params) = until(&host, Duration::from_secs(30), "the render core's build claimed", || {
        let guard = host.shared.sink.lock().ok()?;
        let st = guard.as_ref()?;
        let (layout, params) = (st.sink.renderer.world_layout().clone(), st.sink.renderer.params());
        (stage_of(&layout, &params) != "missing").then_some((layout, params))
    });
    let at = Instant::now();
    drop(host);
    let stage = stage_of(&layout, &params);
    assert!(stage == "ready" || stage == "failed", "the drop left the core's build {stage} ({:?} to drop)", at.elapsed());
    crate::sink::gpu::voxel::warm::quiesce();
    assert_eq!(stage_of(&layout, &params), "missing", "quiesce kept the core's pipelines");
}

/// **ANIMAL-PICK: an animal installed live picks from its body and from just off it.** A
/// browser on a soil floor installed through the hook as the app installs a world (`feed`: the
/// render feed's path, figures drawn with the encoder's lists' models; else the CPU pack;
/// `fine`: the fine pass on, as the app's default), seen through the hosted free camera, the
/// app's 5 px radius. The published pick list's figures have their model cells in its voxels.
/// Zoomed in (about 8 px a voxel): the body pixel farthest from the anchor (the surface
/// output's figure texel) names the browser as a figure; floor 1–2 px off the body and past
/// the anchor's own reach names it. Zoomed out (about 1.5 px a voxel): floor 1–2 px off the
/// body names it. Rejects a pick list whose voxels are another model store's (a fed world's
/// figures are drawn with the lists' models, not the packer's): its figures have no cells, so
/// the radius search reaches only the anchor and a click just off the body names nobody.
fn animal_pick_off_the_body_picks_a_live_installed_animal(feed: bool, fine: bool) {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let c = Config { width: 64, height: 32, depth: 16, ..Config::default() };
    let world = indep_world(&c, None);
    let (flora, mut fauna) = bare();
    let (id, _, at) = indep_browser(&mut fauna, &world, &flora, &c, 20, 8);
    let host = host(if feed { "animal-pick-fed" } else { "animal-pick-packed" });
    host.set_fine_enabled(fine);
    let mut hook = host.hook();
    NO_FEED.with(|f| f.set(!feed));
    let clock = cubarium_session::HookClock { tick: world.tick(), stepped: 0, speed: 1.0, paused: true };
    hook.installed(&world, &flora, &fauna, clock);
    NO_FEED.with(|f| f.set(false));
    // The first period posts the install's tick (a fed install's fine lists come with it).
    if feed {
        hook.period(&world, &flora, &fauna, false, clock);
    }
    host.set_free(true);
    until(&host, Duration::from_secs(60), "the first frame", || host.take_frame().map(|_| ()));
    host.free_edit_look(|l| l.sun = SunPath::March);
    assert_eq!(host.shared.sink.lock().unwrap().as_ref().is_some_and(|st| st.sink.feeds()), feed, "fixture: the world on the GPU world or not");
    let figs = until(&host, Duration::from_secs(30), "the browser drawn as a figure", || {
        let f = host.shared.figures.lock().ok()?.clone()?;
        f.figures.iter().any(|p| p.id == id).then_some(f)
    });
    until(&host, Duration::from_secs(240), "the render core's pipelines ready", || {
        let guard = host.shared.sink.lock().ok()?;
        let st = guard.as_ref()?;
        (stage_of(st.sink.renderer.world_layout(), &st.sink.renderer.params()) == "ready").then_some(())
    });
    until(&host, Duration::from_secs(30), "the free camera framed", || host.free_camera());
    for p in &figs.figures {
        let end = (p.first + p.count) as usize;
        assert!(p.count > 0 && end <= figs.voxels.len(), "figure {} names cells {}..{end} of {} voxels in its pick list", p.id, p.first, figs.voxels.len());
    }
    let up = [at[0], at[1] + 0.5, at[2]];
    // Near: a pixel inside the drawn body (the figure texel), the one farthest from the anchor.
    let (_, size, vpx) = indep_look(&host, up, 8.0, "on the browser, near");
    assert!((6.0..=11.0).contains(&vpx), "fixture: about 8 px a voxel, {vpx}");
    let anchor_s = host.free_world_screen(up).expect("the browser on screen");
    let s = surface(&host);
    let (w, h) = (size.0 as i32, size.1 as i32);
    let covered = |x: i32, y: i32| x >= 0 && y >= 0 && x < w && y < h && kind_of(s[(y * w + x) as usize]) == 3;
    let (d, (x, y)) = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| (-1..=1).all(|dy| (-1..=1).all(|dx| covered(x + dx, y + dy))))
        .map(|(x, y)| (((x as f32 + 0.5 - anchor_s.0).powi(2) + (y as f32 + 0.5 - anchor_s.1).powi(2)).sqrt(), (x, y)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .expect("fixture: the browser covers interior pixels");
    // The anchor's own reach is the radius and half a voxel's pixels.
    assert!(d > 5.0 + 0.5 * vpx + 2.0, "fixture: a body pixel {d} px from the anchor, past the anchor's reach");
    if fine {
        let g = host.shared.sink.lock().unwrap();
        let st = g.as_ref().unwrap();
        assert!(st.sink.packer.fine_animals.iter().any(|a| a.id == id), "fixture: the browser is a fine animal ({:?})", st.sink.packer.fine_animals);
    }
    let px = (x as u32, y as u32);
    host.free_set_pointer(Some(px), 5.0);
    let pick = pick_at(&host, px, Duration::from_secs(10), "a pick of the browser's body", |p| p.hit.is_some());
    assert_eq!((pick.animal, pick.hit.map(|h| h.kind)), (Some(id), Some(3)), "a body pixel {d} px from the anchor: {pick:?}");
    // Floor 1–2 px off the drawn body, past the anchor's reach: only the model's cells reach it.
    let body: Vec<(i32, i32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| covered(x, y)).collect();
    let gap = |x: i32, y: i32| body.iter().map(|&(bx, by)| (((bx - x).pow(2) + (by - y).pow(2)) as f32).sqrt()).fold(f32::MAX, f32::min);
    let from_anchor = |x: i32, y: i32| ((x as f32 + 0.5 - anchor_s.0).powi(2) + (y as f32 + 0.5 - anchor_s.1).powi(2)).sqrt();
    let (g, (x, y)) = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| kind_of(s[(y * w + x) as usize]) == 1 && from_anchor(x, y) > 5.0 + 0.5 * vpx + 2.0)
        .map(|(x, y)| (gap(x, y), (x, y)))
        .filter(|&(g, _)| (1.0..=2.0).contains(&g))
        .max_by(|a, b| from_anchor(a.1.0, a.1.1).total_cmp(&from_anchor(b.1.0, b.1.1)))
        .expect("fixture: floor just off the body, away from the anchor");
    let px = (x as u32, y as u32);
    host.free_set_pointer(Some(px), 5.0);
    let pick = pick_at(&host, px, Duration::from_secs(10), "a pick of the floor beside the body", |p| p.hit.is_some());
    assert_eq!(pick.animal, Some(id), "floor {g} px off the body, {} px from the anchor: {pick:?}", from_anchor(x, y));
    // Far: floor just off the drawn body.
    let (cam, size, vpx) = indep_look(&host, up, 1.5, "on the browser, far");
    assert!((1.0..=2.5).contains(&vpx), "fixture: about 1.5 px a voxel, {vpx}");
    let at_s = host.free_world_screen(up).expect("the browser on screen");
    let depth = indep_depth(&cam, size, c.width, up);
    let s = surface(&host);
    let (w, h) = (size.0 as i32, size.1 as i32);
    let pixels: Vec<(i32, i32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).collect();
    let body: Vec<(i32, i32)> = pixels
        .iter()
        .copied()
        .filter(|&(x, y)| kind_of(s[(y * w + x) as usize]) == 3 && ((x as f32 + 0.5 - at_s.0).powi(2) + (y as f32 + 0.5 - at_s.1).powi(2)).sqrt() < 16.0)
        .collect();
    assert!(!body.is_empty(), "fixture: the browser covers pixels at the far zoom");
    let gap = |x: i32, y: i32| body.iter().map(|&(bx, by)| (((bx - x).pow(2) + (by - y).pow(2)) as f32).sqrt()).fold(f32::MAX, f32::min);
    let (g, (x, y)) = pixels
        .iter()
        .copied()
        .filter(|&(x, y)| {
            let t = s[(y * w + x) as usize];
            kind_of(t) == 1 && f32::from_bits(t[2]) >= depth + 3.0
        })
        .map(|(x, y)| (gap(x, y), (x, y)))
        .filter(|&(g, _)| (1.0..=2.0).contains(&g))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("fixture: floor behind the browser just off its body");
    let px = (x as u32, y as u32);
    host.free_set_pointer(Some(px), 5.0);
    let pick = pick_at(&host, px, Duration::from_secs(10), "a pick of the floor beside the browser", |p| p.hit.is_some());
    assert_eq!(pick.animal, Some(id), "{g} px off the browser's body: {pick:?}");
    host.set_free(false);
}

#[test]
fn animal_pick_fed_off_the_body_picks_a_live_installed_animal() {
    animal_pick_off_the_body_picks_a_live_installed_animal(true, false);
}

#[test]
fn animal_pick_fed_fine_off_the_body_picks_a_live_installed_animal() {
    animal_pick_off_the_body_picks_a_live_installed_animal(true, true);
}

#[test]
fn animal_pick_packed_off_the_body_picks_a_live_installed_animal() {
    animal_pick_off_the_body_picks_a_live_installed_animal(false, false);
}

#[path = "hosted_pick_still_independent.rs"]
mod still_independent;
