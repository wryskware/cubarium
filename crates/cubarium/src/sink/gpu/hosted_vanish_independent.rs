//! EDITOR-VANISH-TESTS (independent pass): an edit to a world that is not running shows at
//! once, on the hosted path with the GPU feed (the app's).
//!
//! The requirement (the owner, 2026-11-30, "yes make them vanish"): in a world that is NOT
//! running, what was removed is gone from the drawn picture and from what a pointer picks,
//! and what was added is there, within a few frames and with no world time passing; a death
//! or removal while the world RUNS still fades; no tick or saved byte moves because
//! something was drawn.
//!
//! **The oracle is a world installed fresh.** "Gone" means the picture's pixels equal those
//! of the same world installed without the thing (so its shadow, its glow and every model it
//! had, far or close, are gone too); "there" means the picture equals the same world
//! installed with it (drawn whole: not mid-grow, not faded); a move means the picture of the
//! world installed with it at its new place (never two, never none). Each reference is drawn
//! by the same host through the same hook, paused at the same tick, from the same camera, so
//! nothing but the edit's path separates the two pictures. The edit is posted as the session
//! posts an edit to a paused world: one hook period, `moved`, paused, at the same tick.
//!
//! A child of the still-pointer pick tests, for [`live_scene`] and the pick fixtures.
#![forbid(unsafe_code)]

use super::*;
use cubarium_session::LoopHook;
use cubarium_voxel_flora::{Face, FaceDir, PlantStage, Site, Species, VineSeed};

/// Frames a change may take to show once posted (the presenter adopts a packet at its next
/// frame; a frame or two may be in flight). A paused presenter draws only when something
/// changed, so the wall-clock floor ends the case where a change never reaches it.
const FRAMES: u32 = 12;

struct Layers {
    world: World,
    flora: Flora,
    fauna: Fauna,
}

/// A soil floor on bedrock, 48 x 40 x 16 (the pick tests' world), open to the sky.
fn floor() -> Layers {
    let c = Config { width: 48, height: 40, depth: 16, soil_hold_deg: 0.0, ..Config::default() };
    let mut world = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
    }
    let (flora, fauna) = bare();
    Layers { world, flora, fauna }
}

/// [`floor`] with a short rock wall across x 6..=14 at z 6, y 2..=5, whose -z face a vine
/// can climb. Only the vine's case has it: two cells from a tree's root the wall hides
/// enough sky that a vaulttree's light gate refuses the site ("too dark to establish").
fn walled() -> Layers {
    let mut l = floor();
    for x in 6..=14 {
        for y in 2..=5 {
            set(&mut l.world, x, y, 6, Material::Rock);
        }
    }
    l
}

fn paused(l: &Layers) -> HookClock {
    HookClock { tick: l.world.tick(), stepped: 0, speed: 1.0, paused: true }
}

/// The three layers as a save writes them (`cubarium_voxel_sim::saved::save`).
fn saved(l: &Layers) -> (u64, Vec<u8>, Vec<u8>, Vec<u8>) {
    (l.world.tick(), l.world.save(), cubarium_voxel_flora::snapshot::encode(&l.flora), l.fauna.save())
}

fn generation(host: &Hosted) -> u64 {
    host.shared.sink.lock().unwrap().as_ref().map(|st| st.generation).expect("a world installed")
}

/// Pixels that differ, their bounding box and the largest channel step, for a failure.
fn diff(a: &[u8], b: &[u8]) -> String {
    let (w, _) = SIZE;
    let mut n = 0;
    let mut bbox = (u32::MAX, u32::MAX, 0u32, 0u32);
    let mut max = 0u8;
    for (i, (p, q)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        if p != q {
            n += 1;
            let (x, y) = (i as u32 % w, i as u32 / w);
            bbox = (bbox.0.min(x), bbox.1.min(y), bbox.2.max(x), bbox.3.max(y));
            max = max.max(p.iter().zip(q).map(|(u, v)| u.abs_diff(*v)).max().unwrap_or(0));
        }
    }
    format!("{n} px differ (box x {}..={}, y {}..={}; largest channel step {max})", bbox.0, bbox.2, bbox.1, bbox.3)
}

/// Install `l` paused through the hook (as the session does on a load) and return the
/// picture once it stops changing (lit, and no new frame for half a second) with the camera
/// it was drawn from. A new world is framed afresh from what it holds (`today_camera`), so a
/// world with a tree and one without are framed differently: the camera is therefore set
/// whole, `cam` (snapped, no easing) or else the first framing looked at `focus`, and every
/// picture of one case is drawn from the same camera.
fn install(host: &Hosted, hook: &mut Box<dyn LoopHook>, l: &Layers, focus: [f32; 3], cam: Option<CoreCamera>, what: &str) -> (Vec<u8>, CoreCamera) {
    hook.installed(&l.world, &l.flora, &l.fauna, paused(l));
    let g = generation(host);
    // As the pick fixtures do after an install: the free camera, the March sun.
    host.set_free(true);
    host.free_edit_look(|l| l.sun = SunPath::March);
    // The install dropped the old rig; the presenter frames the new world at its next frame.
    until(host, Duration::from_secs(60), &format!("{what}: the new world framed"), || {
        while host.take_frame().is_some() {}
        host.free_camera().map(|_| ())
    });
    let cam = match cam {
        Some(cam) => cam,
        None => {
            host.free_set_focus(focus);
            host.free_camera().expect("the rig just framed")
        }
    };
    host.with_rig(|r, _| {
        r.target = cam;
        r.current = cam;
    });
    let landed = |c: &CoreCamera| {
        (0..3).all(|i| (cam.focus[i] - c.focus[i]).abs() < 1e-3)
            && ((cam.yaw_deg - c.yaw_deg + 540.0).rem_euclid(360.0) - 180.0).abs() < 1e-3
            && (cam.pitch_deg - c.pitch_deg).abs() < 1e-3
            && (cam.zoom / c.zoom - 1.0).abs() < 1e-4
    };
    let start = Instant::now();
    let (mut last, mut since, mut seen): (Option<HostedFrame>, Instant, u32) = (None, Instant::now(), 0);
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while let Some(f) = host.take_frame() {
            seen += 1;
            if f.generation == g && f.free {
                last = Some(f);
                since = Instant::now();
            }
        }
        let shown = *host.shared.free_shown.lock().unwrap();
        if let Some(f) = &last
            && f.lighting_ready
            && shown.is_some_and(|s| landed(&s.0))
            && since.elapsed() > Duration::from_millis(500)
        {
            return (f.rgba.clone(), cam);
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{what}: the installed picture never settled ({seen} frames taken; the newest of this world: {:?})",
            last.as_ref().map(|f| (f.generation, f.free, f.lighting_ready))
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Frames (no tick, the world paused) until the newest picture equals `want`: the frames it
/// took, or (after [`FRAMES`] frames once 4 s have passed, or 20 s whatever was drawn) the
/// frames seen and the newest picture.
fn until_picture(host: &Hosted, g: u64, from: &[u8], want: &[u8]) -> Result<u32, (u32, Duration, Vec<u8>)> {
    let start = Instant::now();
    let mut frames = 0u32;
    let mut last = from.to_vec();
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while let Some(f) = host.take_frame() {
            if f.generation == g && f.free {
                frames += 1;
                last = f.rgba;
            }
        }
        if last == want {
            return Ok(frames);
        }
        if (frames > FRAMES && start.elapsed() > Duration::from_secs(4)) || start.elapsed() > Duration::from_secs(20) {
            return Err((frames, start.elapsed(), last));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// With `CUBARIUM_VANISH_DUMP=<dir>`, a failing case's pictures as PNGs there.
fn dump(what: &str, pictures: &[(&str, &[u8])]) {
    let Some(dir) = std::env::var_os("CUBARIUM_VANISH_DUMP") else { return };
    let stem: String = what.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    for (name, rgba) in pictures {
        let path = std::path::Path::new(&dir).join(format!("{stem}-{name}.png"));
        let img = crate::voxel::textures::Image { w: SIZE.0, h: SIZE.1, rgba: rgba.to_vec() };
        crate::voxel::textures::write_png(&path, &img).expect("the picture written");
    }
}

/// **One paused edit against its fresh-install reference.** `reference()` installed gives
/// the picture the edit must reach; `base()` installed is where it starts (it must differ:
/// the thing is in view); `edit` is applied to the base's layers and posted paused; within
/// the bound the picture equals the reference. The world never steps, its layers save to the
/// same bytes after the frames as before them, and as the same edit made with no renderer.
/// On a failure the reference is installed a second time, so the message says whether the
/// renderer itself draws the same install differently (noise) or only the edit's path does.
fn case(host: &Hosted, hook: &mut Box<dyn LoopHook>, what: &str, focus: [f32; 3], base: &dyn Fn() -> Layers, edit: &dyn Fn(&mut Layers), reference: &dyn Fn() -> Layers) {
    let (want, cam) = install(host, hook, &reference(), focus, None, what);
    let mut l = base();
    let (from, _) = install(host, hook, &l, focus, Some(cam), what);
    let g = generation(host);
    assert!(want != from, "fixture, {what}: the edit shows nowhere in view ({})", diff(&from, &want));
    edit(&mut l);
    let bytes = saved(&l);
    hook.period(&l.world, &l.flora, &l.fauna, true, paused(&l));
    match until_picture(host, g, &from, &want) {
        Ok(n) => eprintln!("{what}: the picture of the fresh install in {n} frames"),
        Err((frames, took, last)) => {
            let (again, _) = install(host, hook, &reference(), focus, Some(cam), what);
            dump(what, &[("reference", &want), ("base", &from), ("edited", &last), ("reference-again", &again)]);
            panic!(
                "{what}: not within {frames} frames ({took:?}), the world paused: the newest picture against the reference: {}; \
                 the edited picture against its base: {}; the reference installed again against itself: {}",
                diff(&last, &want), diff(&last, &from), diff(&again, &want)
            );
        }
    }
    assert!(saved(&l) == bytes, "{what}: the layers' saved bytes changed while the edit was drawn");
    let mut twin = base();
    edit(&mut twin);
    assert!(saved(&twin) == bytes, "{what}: the layers save differently from the same edit made with no renderer");
}

fn tree(l: &mut Layers, x: u32, species: Species) -> u64 {
    let root = Site { x, y: 1, z: 8 };
    l.flora.place_plant(&l.world, species, root, PlantStage::Mature).unwrap_or_else(|e| panic!("fixture: a {species:?} at {root:?}: {e}"));
    l.flora.view().stand_at(root).map(|s| s.id).expect("fixture: the stand on its root")
}

fn browser(l: &mut Layers, x: u32) -> u64 {
    let cubarium_voxel_fauna::Placed::Body { id, .. } = l
        .fauna
        .place_body(&l.world, &l.flora, cubarium_voxel_fauna::Founder::Browser, cubarium_voxel_fauna::Spot::Face(Site { x, y: 1, z: 8 }), Default::default())
        .expect("fixture: a browser")
    else {
        panic!("fixture: a body")
    };
    id
}

fn with_tree(species: Species) -> impl Fn() -> Layers {
    move || {
        let mut l = floor();
        tree(&mut l, 10, species);
        l
    }
}

fn opened(name: &str, fine: bool) -> Option<(TestHost, Box<dyn LoopHook>)> {
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return None;
    }
    let host = host(name);
    let hook = host.hook();
    host.set_fine_enabled(fine);
    Some((host, hook))
}

/// A model plant (a mature vaulttree, which casts a shadow on the floor) removed and added
/// while paused, fine models on and off.
#[test]
fn vanish_indep_a_tree_removed_or_added_while_paused_draws_as_the_world_installed_without_or_with_it() {
    let _queues = preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    for fine in [true, false] {
        let Some((host, mut hook)) = opened(&format!("vi-tree-{fine}"), fine) else { return };
        let focus = [10.5, 4.0, 8.5];
        let first = |l: &mut Layers| {
            let id = l.flora.view().stands.first().map(|s| s.id).expect("fixture: the tree");
            l.flora.remove_stand(&l.world, id).expect("fixture: the tree removed");
        };
        case(&host, &mut hook, &format!("fine {fine}: a vaulttree removed"), focus, &with_tree(Species::Vaulttree), &first, &floor);
        case(&host, &mut hook, &format!("fine {fine}: a vaulttree added"), focus, &floor, &|l| {
            tree(l, 10, Species::Vaulttree);
        }, &with_tree(Species::Vaulttree));
        host.set_free(false);
    }
}

/// A mature bloomcrown (a model plant with a far and a close model, fine on) and a patch of
/// springturf ground cover, each removed and added while paused.
#[test]
fn vanish_indep_a_bloomcrown_and_ground_cover_removed_or_added_while_paused_draw_as_fresh_installs() {
    let _queues = preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let Some((host, mut hook)) = opened("vi-small", true) else { return };
    let focus = [10.5, 2.0, 8.5];
    let first = |l: &mut Layers| {
        let id = l.flora.view().stands.first().map(|s| s.id).expect("fixture: the plant");
        l.flora.remove_stand(&l.world, id).expect("fixture: the plant removed");
    };
    case(&host, &mut hook, "a bloomcrown removed", focus, &with_tree(Species::Bloomcrown), &first, &floor);
    case(&host, &mut hook, "a bloomcrown added", focus, &floor, &|l| {
        tree(l, 10, Species::Bloomcrown);
    }, &with_tree(Species::Bloomcrown));

    let sites: Vec<Site> = (9..=11).flat_map(|x| (7..=9).map(move |z| Site { x, y: 1, z })).collect();
    let paint = {
        let sites = sites.clone();
        move |l: &mut Layers| {
            let (done, refused) = l.flora.paint(&l.world, Species::Springturf, &sites, 1.0);
            assert!(!done.is_empty(), "fixture: springturf painted: {refused:?}");
        }
    };
    let covered = {
        let paint = paint.clone();
        move || {
            let mut l = floor();
            paint(&mut l);
            l
        }
    };
    case(&host, &mut hook, "ground cover painted", focus, &floor, &paint, &covered);
    case(&host, &mut hook, "ground cover cleared", focus, &covered, &|l| {
        l.flora.clear_sites(&l.world, &sites);
    }, &floor);
    host.set_free(false);
}

/// A latticevine on the wall's -z face, removed and added while paused (vine tiles as the
/// test host draws them).
#[test]
fn vanish_indep_a_vine_removed_or_added_while_paused_draws_as_fresh_installs() {
    let _queues = preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let Some((host, mut hook)) = opened("vi-vine", true) else { return };
    let root = Site { x: 10, y: 1, z: 5 };
    let seed = move |l: &mut Layers| {
        let s = VineSeed { root, first: Face::new(10, 2, 6, FaceDir::NegZ), reserve: 20.0, lineage: None };
        l.flora.seed_vine(&l.world, s).expect("fixture: a vine roots at the wall's foot");
    };
    let vined = move || {
        let mut l = walled();
        seed(&mut l);
        l
    };
    let focus = [10.5, 3.0, 5.5];
    case(&host, &mut hook, "a vine added", focus, &walled, &seed, &vined);
    case(&host, &mut hook, "a vine removed", focus, &vined, &|l| {
        l.flora.clear_sites(&l.world, &[root]);
    }, &walled);
    host.set_free(false);
}

/// An animal (a browser: its body, its shadow, its glow if any) removed, added and moved
/// while paused, fine models on and off; and a tree moved while paused. A move must draw as
/// the world installed with the thing at its new place: never at both places, never at none.
#[test]
fn vanish_indep_an_animal_removed_added_or_moved_and_a_tree_moved_while_paused_draw_as_fresh_installs() {
    let _queues = preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    for fine in [true, false] {
        let Some((host, mut hook)) = opened(&format!("vi-animal-{fine}"), fine) else { return };
        let focus = [31.5, 2.0, 8.5];
        let at = |x: u32| {
            move || {
                let mut l = floor();
                browser(&mut l, x);
                l
            }
        };
        case(&host, &mut hook, &format!("fine {fine}: a browser removed"), focus, &at(34), &|l| {
            let id = l.fauna.view().animals[0].id;
            l.fauna.remove_body(id).expect("fixture: the browser removed");
        }, &floor);
        case(&host, &mut hook, &format!("fine {fine}: a browser added"), focus, &floor, &|l| {
            browser(l, 34);
        }, &at(34));
        case(&host, &mut hook, &format!("fine {fine}: a browser moved"), focus, &at(34), &|l| {
            let id = l.fauna.view().animals[0].id;
            l.fauna.move_body(&l.world, id, cubarium_voxel_fauna::Spot::Face(Site { x: 29, y: 1, z: 8 })).expect("fixture: the browser moved");
        }, &at(29));
        if fine {
            let at_tree = |x: u32| {
                move || {
                    let mut l = floor();
                    tree(&mut l, x, Species::Vaulttree);
                    l
                }
            };
            case(&host, &mut hook, "a vaulttree moved", [20.5, 4.0, 8.5], &at_tree(16), &|l| {
                let id = l.flora.view().stands[0].id;
                l.flora.move_stand(&l.world, id, Site { x: 24, y: 1, z: 8 }).expect("fixture: the tree moved");
            }, &at_tree(24));
        }
        host.set_free(false);
    }
}

/// The presenter has the newest pose sample of the world's tick (a running tick's sample
/// reached it), bounded.
fn poses_at(host: &Hosted, tick: u64, what: &str) {
    until(host, Duration::from_secs(30), what, || {
        while host.take_frame().is_some() {}
        let guard = host.shared.sink.lock().ok()?;
        guard.as_ref()?.poses.latest.as_ref().filter(|s| s.tick == tick).map(|_| ())
    });
}

/// Every instance of `stand` in the presenter's image of the lists is leaving or gone (its
/// leaving record reached the presenter), bounded.
fn leaving(host: &Hosted, stand: u64, what: &str) {
    until(host, Duration::from_secs(30), what, || {
        while host.take_frame().is_some() {}
        let guard = host.shared.sink.lock().ok()?;
        let img = &guard.as_ref()?.sink.split()?.feed_image;
        (!img.instances.values().any(|r| r.stand_id() == stand && r.alive() && !r.leaving())).then_some(())
    });
}

fn kind_at(host: &Hosted, at: (u32, u32)) -> u32 {
    kind_of(surface(host)[(at.1 * SIZE.0 + at.0) as usize])
}

/// **A fade under way at the pause keeps its state; an editor removal of ANOTHER thing then
/// vanishes.** Two stands (vaulttrees at x 10 and 22) and two browsers (x 34 and 40). Stand
/// A and browser A are removed in a running tick (the world unpaused, a tick stepped), and
/// the world pauses: their fades begin on the frame clock, which the pause then holds. Then
/// the editor removes stand B and browser B while paused. Within the frame bound B's pixel
/// shows no plant (or no figure); and A, mid-fade, is still drawn at its pixel and still
/// picked under a still pointer for well over the bound. Rejects a still post that settles
/// or drops every leaving thing (not only what it changed), and a hook that marks a running
/// change still.
#[test]
fn vanish_indep_a_fade_under_way_at_the_pause_keeps_it_while_an_editor_removal_of_another_vanishes() {
    let _queues = preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let Some((host, mut s)) = live_scene("vi-mixed") else { return };
    let stand_b = {
        let root = Site { x: 22, y: 1, z: 8 };
        s.flora.place_plant(&s.world, Species::Vaulttree, root, PlantStage::Mature).expect("fixture: tree B");
        s.flora.view().stand_at(root).map(|st| st.id).expect("fixture: tree B's stand")
    };
    let browser_b = {
        let cubarium_voxel_fauna::Placed::Body { id, .. } = s
            .fauna
            .place_body(&s.world, &s.flora, cubarium_voxel_fauna::Founder::Browser, cubarium_voxel_fauna::Spot::Face(Site { x: 40, y: 1, z: 8 }), Default::default())
            .expect("fixture: browser B")
        else {
            panic!("fixture: a body")
        };
        id
    };
    s.moved();
    let (stand_a, browser_a) = (s.stand, s.animal);
    let pause = |s: &mut LiveScene| {
        let clock = HookClock { tick: s.world.tick(), stepped: 0, speed: 1.0, paused: true };
        s.hook.period(&s.world, &s.flora, &s.fauna, false, clock);
    };
    let held = |host: &Hosted, at: (u32, u32), what: &str, ok: &dyn Fn(&FreePick) -> bool, kind: u32| {
        let start = Instant::now();
        let mut frames = 0u32;
        while frames <= 2 * FRAMES || start.elapsed() < Duration::from_millis(1500) {
            while host.take_frame().is_some() {
                frames += 1;
            }
            let drawn = kind_at(host, at);
            let pick = host.free_pick();
            assert!(drawn == kind && pick.as_ref().is_none_or(|p| p.at != at || ok(p)), "{what}: gone after {frames} frames ({:?}) though it left while the world ran: kind {drawn}, pick {pick:?}", start.elapsed());
            if start.elapsed() > Duration::from_secs(10) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        frames
    };

    // The stands: A under the pointer, B's crown pixel watched.
    let crown_a = crown_of(&host, stand_a, 48);
    let crown_b = crown_of(&host, stand_b, 48);
    let mid = [(crown_a.0 + crown_b.0) as f32 / 2.0 + 0.5, crown_a.1 as f32, 8.5];
    host.free_set_focus(mid);
    let pa = aim(&host, centre(crown_a), "tree A's crown on screen");
    let pb = aim(&host, centre(crown_b), "tree B's crown on screen");
    assert_ne!(pa, pb, "fixture: two crown pixels");
    host.free_set_pointer(Some(pa), 0.0);
    pick_at(&host, pa, Duration::from_secs(30), "the pick naming tree A", |p| p.stand == Some(stand_a));
    until(&host, Duration::from_secs(30), "tree B drawn at its pixel", || {
        while host.take_frame().is_some() {}
        (kind_at(&host, pb) == 2).then_some(())
    });
    s.flora.remove_stand(&s.world, stand_a).expect("fixture: tree A removed");
    s.ran();
    pause(&mut s);
    leaving(&host, stand_a, "tree A's leaving record at the presenter");
    s.flora.remove_stand(&s.world, stand_b).expect("fixture: tree B removed");
    s.moved();
    let start = Instant::now();
    let mut frames = 0;
    loop {
        while host.take_frame().is_some() {
            frames += 1;
        }
        if kind_at(&host, pb) != 2 {
            break;
        }
        assert!(!((frames > FRAMES && start.elapsed() > Duration::from_secs(4)) || start.elapsed() > Duration::from_secs(15)), "tree B removed while paused: still drawn after {frames} frames ({:?})", start.elapsed());
        std::thread::sleep(Duration::from_millis(2));
    }
    eprintln!("tree B left in {frames} frames");
    let n = held(&host, pa, "tree A, removed while the world ran", &|p| p.stand == Some(stand_a), 2);
    eprintln!("tree A still drawn and picked over {n} frames, paused");

    // The browsers.
    let mid = [37.5, 2.5, 8.5];
    host.free_set_focus(mid);
    settled(&host, "the camera on the browsers");
    let screen = |id: u64, what: &str| {
        until(&host, Duration::from_secs(30), what, || {
            while host.take_frame().is_some() {}
            host.free_animal_screen(id).and_then(|p| (p.0 >= 0.0 && p.1 >= 0.0 && p.0 < SIZE.0 as f32 && p.1 < SIZE.1 as f32).then_some((p.0 as u32, p.1 as u32)))
        })
    };
    let qa = screen(browser_a, "browser A on screen");
    let qb = screen(browser_b, "browser B on screen");
    host.free_set_pointer(Some(qa), 0.0);
    pick_at(&host, qa, Duration::from_secs(30), "the pick naming browser A", |p| p.animal == Some(browser_a) && p.hit.is_some_and(|h| h.kind == 3));
    until(&host, Duration::from_secs(30), "browser B drawn at its pixel", || {
        while host.take_frame().is_some() {}
        (kind_at(&host, qb) == 3).then_some(())
    });
    s.fauna.remove_body(browser_a).expect("fixture: browser A removed");
    s.ran();
    pause(&mut s);
    poses_at(&host, s.world.tick(), "the running tick's poses at the presenter");
    s.fauna.remove_body(browser_b).expect("fixture: browser B removed");
    s.moved();
    let start = Instant::now();
    let mut frames = 0;
    loop {
        while host.take_frame().is_some() {
            frames += 1;
        }
        if kind_at(&host, qb) != 3 {
            break;
        }
        assert!(!((frames > FRAMES && start.elapsed() > Duration::from_secs(4)) || start.elapsed() > Duration::from_secs(15)), "browser B removed while paused: still drawn after {frames} frames ({:?})", start.elapsed());
        std::thread::sleep(Duration::from_millis(2));
    }
    eprintln!("browser B left in {frames} frames");
    let n = held(&host, qa, "browser A, removed while the world ran", &|p| p.animal == Some(browser_a), 3);
    eprintln!("browser A still drawn and picked over {n} frames, paused");
    host.set_free(false);
}

/// A flora whose bloomcrowns placed grown are ripe at full fruit at once: grown to the
/// species' full wood (`founder_wood_fractions` 1), and a crop that sets in full unvisited
/// (`pollination_floor` 1), with no flowering or rest and a fruit time long enough that the
/// founding stagger lands in the fruit's hanging stage with the fruit made
/// (`stagger_founder_crops`, the founding path). Explicit fixture settings, not defaults.
fn ripe_flora() -> Flora {
    let mut cfg = FloraConfig::default();
    cfg.founder_wood_fractions = [1.0; 5];
    let sc = cfg.species_mut(Species::Bloomcrown);
    sc.pollination_floor = 1.0;
    sc.flower_s = 0.0;
    sc.fruit_rest_s = 0.0;
    sc.fruit_drop_s = 1.0e9;
    sc.fruit_per_s = sc.fruit_cap.max(1.0e-6) * 10.0;
    Flora::new(cfg)
}

fn ripe_bloomcrown(l: &mut Layers, x: u32) -> u64 {
    let id = tree(l, x, Species::Bloomcrown);
    l.flora.stagger_founder_crops(&l.world);
    let mut fine = Vec::new();
    crate::sink::gpu::voxel::fine_bloomcrowns(l.flora.view(), &mut fine);
    assert_eq!(fine, vec![id], "fixture: the bloomcrown is ripe at full fruit (the fine pass's rule)");
    id
}

/// [`floor`] with [`ripe_flora`]'s settings.
fn ripe_floor() -> Layers {
    let mut l = floor();
    l.flora = ripe_flora();
    l
}

/// A colonist: its lineage has no model in the library, so it is drawn as the interim block
/// (`figure::glyph_spec`), not as a model figure and not by the fine pass.
fn colonist(l: &mut Layers, x: u32) -> u64 {
    let cubarium_voxel_fauna::Placed::Body { id, .. } = l
        .fauna
        .place_body(&l.world, &l.flora, cubarium_voxel_fauna::Founder::Colonist, cubarium_voxel_fauna::Spot::Face(Site { x, y: 1, z: 8 }), Default::default())
        .expect("fixture: a colonist")
    else {
        panic!("fixture: a body")
    };
    id
}

/// **A RIPE bloomcrown (its close fine model on its far model, its core and bloom
/// glowing) removed and added while paused, fine models on.** Same oracle: the picture
/// equals the world installed fresh without or with it, so neither model nor any glow is
/// left, and what is added is whole: drawn, and lit as a fresh install draws it. Rejects a
/// fine plant list, or an emitter's glow, that only the running path brings up to date.
#[test]
fn vanish_indep_a_ripe_bloomcrown_removed_or_added_while_paused_draws_as_fresh_installs() {
    let _queues = preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let Some((host, mut hook)) = opened("vi-ripe", true) else { return };
    let focus = [10.5, 2.0, 8.5];
    let ripe = || {
        let mut l = ripe_floor();
        ripe_bloomcrown(&mut l, 10);
        l
    };
    case(&host, &mut hook, "a ripe bloomcrown removed", focus, &ripe, &|l| {
        let id = l.flora.view().stands[0].id;
        l.flora.remove_stand(&l.world, id).expect("fixture: the bloomcrown removed");
    }, &ripe_floor);
    case(&host, &mut hook, "a ripe bloomcrown added", focus, &ripe_floor, &|l| {
        ripe_bloomcrown(l, 10);
    }, &ripe);
    host.set_free(false);
}

/// **An animal drawn as the interim block (a colonist with its bodies off: no model in the
/// library, so neither a model figure nor the fine pass) removed and added while paused, fine
/// models on.** Same oracle as the others.
#[test]
fn vanish_indep_an_interim_animal_removed_or_added_while_paused_draws_as_fresh_installs() {
    let _queues = preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends, on a
    // failure too: a device kept past the test crashed or hung its exit in the driver.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    // The colonists' bodies off (on by default since 12-08): with them on, the colonist is a
    // fine-pass body, not the interim block this test is about.
    let host = host_configured("vi-interim", "antialiasing = 'four_samples'\n\n[render.fine]\ncolonist_bodies = false\n");
    let mut hook = host.hook();
    host.set_fine_enabled(true);
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), Config::default().voxel_m).expect("the model library");
    assert!(lib.animal(cubarium_voxel_fauna::Founder::Colonist).is_none(), "fixture: the colonist has no model (it is drawn as the interim block)");
    let focus = [31.5, 2.0, 8.5];
    let with = || {
        let mut l = floor();
        colonist(&mut l, 32);
        l
    };
    case(&host, &mut hook, "an interim animal removed", focus, &with, &|l| {
        let id = l.fauna.view().animals[0].id;
        l.fauna.remove_body(id).expect("fixture: the colonist removed");
    }, &floor);
    case(&host, &mut hook, "an interim animal added", focus, &floor, &|l| {
        colonist(l, 32);
    }, &with);
    // The colonist's sample at the presenter: a figure of the figure pass, and no fine rig to
    // draw it by (BODY-DRAW: every colonist is a fine-pass candidate, drawn fine only when its
    // bodies' rig is loaded, which their switch off keeps out).
    let guard = host.shared.sink.lock().unwrap();
    let st = guard.as_ref().expect("the presenter");
    let s = st.poses.latest.clone().expect("a pose sample at the presenter");
    assert!(s.specs.first().is_some(), "fixture: the colonist's figure in the sample");
    assert!(
        !st.sink.fine_species.iter().any(|(f, _)| *f == cubarium_voxel_fauna::Founder::Colonist),
        "fixture: the fine pass has no colonist rig, so the colonist is not drawn by it"
    );
    drop(guard);
    host.set_free(false);
}

// COVER-PAUSED: the accepted ground cover follows a paused world (these fixtures).
#[path = "hosted_cover_paused_tests.rs"]
mod cover_paused;

/// **Every folder a rig names is found away from the checkout** (the app runs in `game/`, this
/// test in `crates/cubarium`): with fine models on and the shipped rigs, the colonist's two
/// bodies, every Veilhound age stage and the skewgaze's perched rig load, not only each rig's
/// own folder.
#[test]
fn hosted_rigs_load_every_folder_they_name_from_the_checkout_root() {
    use cubarium_voxel_fauna::Founder;
    let _queues = preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let Some((host, mut hook)) = opened("vi-rig-folders", true) else { return };
    let mut l = floor();
    colonist(&mut l, 32);
    install(&host, &mut hook, &l, [31.5, 2.0, 8.5], None, "a colonist");
    let entries = crate::voxel::FineConfig::default().rig_entries();
    let guard = host.shared.sink.lock().unwrap();
    let rigged = &guard.as_ref().expect("the presenter").sink.fine_rigged;
    let colonists: Vec<_> = rigged.iter().filter(|r| r.founder == Founder::Colonist).map(|r| r.body.as_ref().map(|b| (b.index, b.count))).collect();
    assert_eq!(colonists, vec![Some((0, 2)), Some((1, 2))], "both of the colonist's bodies load");
    let stages = entries["chorister"].age_stages.len();
    assert!(stages > 0, "fixture: the Veilhound's entry names age stages");
    let vh = rigged.iter().find(|r| r.founder == Founder::Chorister).expect("the Veilhound's rig loads");
    assert_eq!(vh.stages.len(), stages, "every Veilhound age stage loads");
    assert!(!entries["skewgaze"].perched_dir.as_os_str().is_empty(), "fixture: the skewgaze's entry names a perched rig");
    let sg = rigged.iter().find(|r| r.founder == Founder::Skewgaze).expect("the skewgaze's rig loads");
    assert!(sg.perched.is_some(), "the skewgaze's perched rig loads");
    drop(guard);
    host.set_free(false);
}
