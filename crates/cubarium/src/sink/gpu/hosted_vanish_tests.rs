//! EDITOR-VANISH (the owner, 2026-11-30: "yes make them vanish"): in a world that does not
//! run (the Map Editor's, or any paused world), a plant or animal removed leaves the drawn
//! frame and the pick at once, and one added is there at once: no world step, no world time,
//! only frames. A child of the still-pointer pick tests, for [`live_scene`] (a soil floor, a
//! mature vaulttree, an awake browser, installed through the hook paused, the app's render
//! feed path) and the pick fixtures.
//!
//! Each change is posted as the session posts an edit to a paused world: one hook period with
//! `moved` set and `paused` true at the same tick ([`LiveScene::moved`]). Then frames are drawn
//! (bounded by [`FRAMES`] presented frames and a wall-clock bound for a loaded machine) until
//! the pick at the still pointer and the render core's surface output there agree with the
//! world: a removed stand's crown pixel is no plant texel and picks no stand; a removed
//! animal's body pixel is no figure texel and picks no animal; an added one picks.
#![forbid(unsafe_code)]

use super::*;

/// The frames a change may take to reach the picture: the presenter adopts a packet at its
/// next frame and the pick is read in the frame after (a pick waits for its own frame), so a
/// handful; generous for frames that were in flight when the change was posted.
const FRAMES: u32 = 12;

/// Draw frames (no tick, the world paused) until the pick at `at` satisfies `ok` and the
/// surface texel there `kind_ok`; panics after [`FRAMES`] frames once 4 s have passed (a
/// loaded machine draws few frames a second: the bound is frames, the time a floor), or
/// after 15 s whatever was drawn.
fn paused_until(host: &Hosted, at: (u32, u32), what: &str, ok: impl Fn(&FreePick) -> bool, kind_ok: impl Fn(u32) -> bool) -> u32 {
    let start = Instant::now();
    let mut frames = 0u32;
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while host.take_frame().is_some() {
            frames += 1;
        }
        let pick = host.free_pick();
        let (w, h) = SIZE;
        let kind = (at.0 < w && at.1 < h).then(|| kind_of(surface(host)[(at.1 * w + at.0) as usize]));
        if pick.as_ref().is_some_and(|p| p.at == at && ok(p)) && kind.is_some_and(&kind_ok) {
            return frames;
        }
        // A paused presenter draws only when something changed: a change that never reaches
        // it draws no frames at all, so the wall-clock bound ends that case.
        if (frames > FRAMES && start.elapsed() > Duration::from_secs(4)) || start.elapsed() > Duration::from_secs(15) {
            panic!("{what}: not within {frames} frames ({:?}), the world paused; the surface kind there {kind:?} (2 plant, 3 figure, 1 terrain), the pick {pick:?}", start.elapsed());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn vanish_and_appear_while_paused(name: &str, fine: bool) {
    let _queues = preview_queues();
    let Some((host, mut s)) = live_scene(name) else { return };
    host.set_fine_enabled(fine);

    // (1) The stand removed while paused.
    let crown = crown_of(&host, s.stand, 48);
    host.free_set_focus(centre(crown));
    let px = aim(&host, centre(crown), "the crown on screen");
    host.free_set_pointer(Some(px), 0.0);
    pick_at(&host, px, Duration::from_secs(30), "the pick naming the stand", |p| p.stand == Some(s.stand));
    let tick = s.world.tick();
    s.flora.remove_stand(&s.world, s.stand).expect("fixture: the stand removed");
    s.moved();
    let n = paused_until(&host, px, "the removed stand gone from the picture and the pick", |p| p.stand.is_none(), |k| k != 2);
    eprintln!("{name}: the stand left in {n} frames");

    // (2) A stand added while paused, on the same root: it picks at once.
    let root = cubarium_voxel_flora::Site { x: 10, y: 1, z: 8 };
    s.flora.place_plant(&s.world, cubarium_voxel_flora::Species::Vaulttree, root, cubarium_voxel_flora::PlantStage::Mature).expect("fixture: a vaulttree again");
    let again = s.flora.view().stand_at(root).map(|st| st.id).expect("fixture: the new stand");
    s.moved();
    let n = paused_until(&host, px, "the added stand in the picture and the pick", |p| p.stand == Some(again), |k| k == 2);
    eprintln!("{name}: the added stand came in {n} frames");

    // (3) The animal removed while paused.
    let on_animal = [34.5, 2.5, 8.5];
    host.free_set_focus(on_animal);
    settled(&host, "the camera on the browser");
    let apx = until(&host, Duration::from_secs(30), "the browser on screen", || {
        while host.take_frame().is_some() {}
        host.free_animal_screen(s.animal).and_then(|p| inside_px(p))
    });
    host.free_set_pointer(Some(apx), 0.0);
    pick_at(&host, apx, Duration::from_secs(30), "the pick naming the browser", |p| p.animal == Some(s.animal) && p.hit.is_some_and(|h| h.kind == 3));
    s.fauna.remove_body(s.animal).expect("fixture: the browser removed");
    s.moved();
    let n = paused_until(&host, apx, "the removed browser gone from the picture and the pick", |p| p.animal.is_none(), |k| k != 3);
    eprintln!("{name}: the browser left in {n} frames");

    // (4) An animal added while paused where the browser stood: it picks at once.
    let cubarium_voxel_fauna::Placed::Body { id: added, .. } = s
        .fauna
        .place_body(&s.world, &s.flora, cubarium_voxel_fauna::Founder::Browser, cubarium_voxel_fauna::Spot::Face(cubarium_voxel_flora::Site { x: 34, y: 1, z: 8 }), Default::default())
        .expect("fixture: a browser again")
    else {
        panic!("fixture: a body")
    };
    s.moved();
    let n = paused_until(&host, apx, "the added browser in the picture and the pick", |p| p.animal == Some(added), |k| k == 3);
    eprintln!("{name}: the added browser came in {n} frames");
    assert_eq!(s.world.tick(), tick, "fixture: the world never stepped");
    host.set_free(false);
}

fn inside_px(s: (f32, f32)) -> Option<(u32, u32)> {
    (s.0 >= 0.0 && s.1 >= 0.0 && s.0 < SIZE.0 as f32 && s.1 < SIZE.1 as f32).then_some((s.0 as u32, s.1 as u32))
}

#[test]
fn vanish_paused_fine_on_a_removed_plant_and_animal_leave_and_added_ones_come_at_once() {
    vanish_and_appear_while_paused("vanish-fine", true);
}

#[test]
fn vanish_paused_fine_off_a_removed_plant_and_animal_leave_and_added_ones_come_at_once() {
    vanish_and_appear_while_paused("vanish-coarse", false);
}
