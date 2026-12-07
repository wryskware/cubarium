//! REVIEW-RENDER-FIX-TESTS A: the free camera's published pick against its law, **the pick
//! names what is under the pointer on the shown frame, however it got there**: the camera
//! moving under a still pointer, the world changing under a still pointer and camera, the
//! pointer leaving the picture. A child of the pick tests, for their fixtures ([`stand_scene`],
//! [`settled`], [`aim`], [`pick_at`]). Every wait is a bounded condition on the published
//! pick or the shown camera.
//!
//! Expectations come from the scene's geometry: the asked camera translated (same yaw, pitch
//! and zoom) far past the world's depth leaves every ray at the pointer in empty space (sky);
//! an animal set down on the floor cell under the pointer covers it; a stand removed, an
//! animal removed and a cell dug away are no longer drawn there.
#![forbid(unsafe_code)]

use super::*;
use cubarium_session::HookClock;

/// The picture holds `(x, y)`.
fn inside(s: (f32, f32)) -> Option<(u32, u32)> {
    (s.0 >= 0.0 && s.1 >= 0.0 && s.0 < SIZE.0 as f32 && s.1 < SIZE.1 as f32).then_some((s.0 as u32, s.1 as u32))
}

/// **The camera moves under a still pointer: on to an animal, off to the sky, and back.**
/// The pointer is set on the browser's pixel with the camera on it; the camera then moves its
/// focus 100 voxels past the world's 16 voxel depth (same turn, tilt and zoom: the picture
/// shows only what lies 100 voxels out, which is nothing) and back. The pick at the still
/// pointer must name the browser, then nothing (no hit, no animal, no stand), then the
/// browser again. Then the pointer leaves the picture: the published pick must not stay the
/// one inside it. Rejects a pick probed only when the pointer moves, and a pick of the frame
/// before the camera moved.
#[test]
fn a_still_pointer_follows_the_camera_on_to_an_animal_off_to_the_sky_and_back() {
    let _queues = preview_queues();
    let Some(StandScene { host, animal, .. }) = stand_scene("pick-still-sky") else { return };
    let on_animal = [34.5, 2.5, 8.5];
    host.free_set_focus(on_animal);
    settled(&host, "the camera on the browser");
    let px = until(&host, Duration::from_secs(30), "the browser on screen", || {
        while host.take_frame().is_some() {}
        host.free_animal_screen(animal).and_then(inside)
    });
    host.free_set_pointer(Some(px), 0.0);
    pick_at(&host, px, Duration::from_secs(30), "the still pointer's pick naming the browser", |p| p.animal == Some(animal));

    let past = [on_animal[0], on_animal[1], on_animal[2] + 100.0];
    host.free_set_focus(past);
    let (cam, _) = settled(&host, "the camera 100 voxels past the world");
    assert!(cam.focus[2] > 100.0, "fixture: the shown focus went past the world: {:?}", cam.focus);
    pick_at(&host, px, Duration::from_secs(30), "the still pointer's pick of the sky the camera brought under it", |p| {
        p.hit.is_none() && p.animal.is_none() && p.stand.is_none()
    });

    host.free_set_focus(on_animal);
    settled(&host, "the camera back on the browser");
    pick_at(&host, px, Duration::from_secs(30), "the still pointer's pick naming the browser again", |p| p.animal == Some(animal));

    // The pointer leaves the picture (to the right of it): no pick of where it was stays.
    let out = (SIZE.0 + 7, 5);
    host.free_set_pointer(Some(out), 0.0);
    host.free_orbit(9.0, 0.0);
    pick_until(&host, Duration::from_secs(30), "the inside pick replaced once the pointer left the picture", |p| {
        p.is_none_or(|p| p.at == out && p.hit.is_none() && p.animal.is_none())
    });
    host.set_free(false);
}

/// The world of [`stand_scene`] (a soil floor, a mature vaulttree rooted at (10, 1, 8), an
/// awake browser at (34, 1, 8)), installed through a hook this test keeps, with the layers,
/// so it can change them while the pointer and the camera hold still (the host beside it).
struct LiveScene {
    hook: Box<dyn cubarium_session::LoopHook>,
    world: World,
    flora: Flora,
    fauna: Fauna,
    stand: u64,
    animal: u64,
}

impl LiveScene {
    fn clock(&self) -> HookClock {
        HookClock { tick: self.world.tick(), stepped: 0, speed: 1.0, paused: true }
    }

    /// The layers changed: the loop's next period says so.
    fn moved(&mut self) {
        let clock = self.clock();
        self.hook.period(&self.world, &self.flora, &self.fauna, true, clock);
    }

    /// One tick of a running world (unpaused, at speed 1), as the session's loop posts it.
    fn ran(&mut self) {
        self.world.advance_tick();
        let clock = HookClock { tick: self.world.tick(), stepped: 1, speed: 1.0, paused: false };
        self.hook.period(&self.world, &self.flora, &self.fauna, true, clock);
    }

    /// REVIEW-RENDER-FIX2: the world runs (a tick each period, 20 a second) and frames are
    /// drawn until the published pick at `at` satisfies `ok`, bounded. A plant that goes
    /// leaves the picture over the foliage fade on the frame clock, which a paused world holds
    /// still: paused, the plant stays drawn whole and a pick naming it is right.
    fn pick_running(&mut self, host: &Hosted, at: (u32, u32), within: Duration, what: &str, ok: impl Fn(&FreePick) -> bool) -> FreePick {
        let mut deadline = Deadline::after(within);
        let mut next_tick = Instant::now();
        loop {
            if let Some(e) = host.error() {
                panic!("the renderer failed: {e}");
            }
            if Instant::now() >= next_tick {
                self.ran();
                next_tick += Duration::from_millis(50);
            }
            while host.take_frame().is_some() {}
            let pick = host.free_pick();
            if let Some(p) = pick.filter(|p| p.at == at && ok(p)) {
                return p;
            }
            if deadline.passed() {
                // What the picture holds there (the render core's surface output: kind 2 a
                // plant, 1 terrain, 3 a figure, 0 sky), so a failure says which side is wrong.
                let (w, h) = SIZE;
                let drawn = (at.0 < w && at.1 < h).then(|| kind_of(surface(host)[(at.1 * w + at.0) as usize]));
                panic!("not within {within:?} (the core's compile not counted): {what}; the picture's surface kind there {drawn:?}; the pick published is {pick:?}");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn live_scene(name: &str) -> Option<(TestHost, LiveScene)> {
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
    flora.place_plant(&world, Species::Vaulttree, root, PlantStage::Mature).expect("fixture: the vaulttree");
    let stand = flora.view().stand_at(root).map(|s| s.id).expect("fixture: the stand on its root");
    let cubarium_voxel_fauna::Placed::Body { id: animal, .. } = fauna
        .place_body(&world, &flora, cubarium_voxel_fauna::Founder::Browser, cubarium_voxel_fauna::Spot::Face(Site { x: 34, y: 1, z: 8 }), Default::default())
        .expect("fixture: the browser")
    else {
        panic!("fixture: a body")
    };
    let host = host(name);
    let mut hook = host.hook();
    hook.installed(&world, &flora, &fauna, HookClock { tick: world.tick(), stepped: 0, speed: 1.0, paused: true });
    host.set_free(true);
    until(&host, Duration::from_secs(60), "the first frame", || host.take_frame().map(|_| ()));
    host.free_edit_look(|l| l.sun = SunPath::March);
    Some((host, LiveScene { hook, world, flora, fauna, stand, animal }))
}

/// The stand's highest crown cell, read off its instance in the presenter's image of the lists.
fn crown_of(host: &Hosted, stand: u64, width: i32) -> (u32, u32, u32) {
    until(host, Duration::from_secs(30), "the stand's instance in the presenter's image", || {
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
    })
}

/// **The world changes under a still pointer and a still camera.** (1) The stand under the
/// pointer is removed and the world runs (REVIEW-RENDER-FIX2: a removed plant leaves over
/// its fade on the frame clock, which a paused world holds still): the pick stops naming it. (2) The browser is set down on the bare
/// floor cell under the pointer (an animal walking in): the pick names it. (3) The browser is
/// removed (it dies) and the world runs (REVIEW-RENDER-FIX3: a dead animal fades out on the
/// same frame clock): the pick names no animal and still hits the floor. (4) The floor cell
/// under the pointer is dug away: the pick's surface is no longer that cell. Rejects a pick
/// kept from before the world changed while nothing on screen moved but the world.
#[test]
fn a_still_pointer_picks_what_the_world_puts_under_it() {
    let _queues = preview_queues();
    let Some((host, mut s)) = live_scene("pick-world-moves") else { return };

    // (1) The stand dies.
    let crown = crown_of(&host, s.stand, 48);
    host.free_set_focus(centre(crown));
    let px = aim(&host, centre(crown), "the crown on screen");
    host.free_set_pointer(Some(px), 0.0);
    pick_at(&host, px, Duration::from_secs(30), "the pick naming the stand", |p| p.stand == Some(s.stand));
    s.flora.remove_stand(&s.world, s.stand).expect("fixture: the stand removed");
    s.moved();
    s.pick_running(&host, px, Duration::from_secs(30), "the pick once the stand under it is gone", |p| p.stand.is_none());

    // (2) An animal arrives on the floor cell under the pointer.
    let cell = (22u32, 1u32, 8u32);
    let top = [cell.0 as f32 + 0.5, cell.1 as f32 + 1.0, cell.2 as f32 + 0.5];
    host.free_set_focus(top);
    // The focus projects onto the picture's exact middle, a pixel corner: from far off, the
    // pixel beside that corner also shows the next cell. Come close enough that the cell is
    // several pixels deep, whatever distance the view opened at (CAM-ZOOM moved it).
    if let Some(c) = host.free_camera() {
        host.free_zoom(12.0 / c.zoom);
    }
    let px = aim(&host, top, "the bare floor cell on screen");
    host.free_set_pointer(Some(px), 0.0);
    let floor = pick_at(&host, px, Duration::from_secs(30), "the pick of the bare floor", |p| p.hit.is_some() && p.animal.is_none());
    assert_eq!(floor.hit.map(|h| h.cell), Some([cell.0, cell.1, cell.2]), "fixture: the pointer is on the floor cell: {floor:?}");
    s.fauna
        .move_body(&s.world, s.animal, cubarium_voxel_fauna::Spot::Face(cubarium_voxel_flora::Site { x: cell.0, y: cell.1, z: cell.2 }))
        .expect("fixture: the browser set down on the cell");
    s.moved();
    pick_at(&host, px, Duration::from_secs(30), "the pick naming the browser that came under it", |p| p.animal == Some(s.animal));

    // (3) The animal dies, and the world runs: a dead animal fades out over `[figures]
    // fade_s` on the frame clock (FigureTrack::push marks it gone at the tick's sim time,
    // FigureTrack::frame draws it at 1 - blend(now - gone)), which a paused world holds
    // still, so paused it stays drawn whole and a pick naming it is right.
    s.fauna.remove_body(s.animal).expect("fixture: the browser removed");
    s.moved();
    s.pick_running(&host, px, Duration::from_secs(30), "the pick once the browser under it is gone", |p| p.animal.is_none() && p.hit.is_some());

    // (4) The floor cell is dug away.
    set(&mut s.world, cell.0, cell.1, cell.2, Material::Air);
    s.moved();
    pick_at(&host, px, Duration::from_secs(30), "the pick once its cell is dug away", |p| {
        p.hit.is_none_or(|h| h.cell != [cell.0, cell.1, cell.2])
    });
    host.set_free(false);
}

// EDITOR-VANISH: a removal or an add in a paused world reaches the picture and the pick in frames.
#[path = "hosted_vanish_tests.rs"]
mod vanish;

// EDITOR-VANISH-TESTS: paused edits against fresh installs; a fade under way at the pause.
#[path = "hosted_vanish_independent.rs"]
mod vanish_independent;

// PICK-GROUND: a pick on ground cover (a fine model that follows no figure) is the soil under it.
#[path = "hosted_pick_ground_tests.rs"]
mod pick_ground;
