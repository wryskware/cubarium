//! COVER-PAUSED: the accepted ground cover (`[render.meadow] cover_looks`, on by default)
//! follows a paused world. A world opened paused draws its cover at once; a cover stand placed
//! or removed and a field painted while paused reach the picture within the vanish tests'
//! frame bound, and the frame then goes still (no endless redraw).
//!
//! A child of the vanish tests, for their fixtures ([`case`], [`install`], [`floor`]). The
//! oracle where it can hold is theirs, a fresh install of the edited world; where the result
//! holds grass, whose wind runs on the presenter's wall clock, the picture is checked to have
//! changed and the presenter's cover build to hold the edit instead.
#![forbid(unsafe_code)]

use super::*;

/// Mature stands of `species` on the floor at `x` in `xs`, `z` 8.
fn stands(species: Species, xs: std::ops::RangeInclusive<u32>) -> impl Fn() -> Layers {
    move || {
        let mut l = floor();
        place(&mut l, species, xs.clone());
        l
    }
}

fn place(l: &mut Layers, species: Species, xs: std::ops::RangeInclusive<u32>) {
    for x in xs {
        let site = Site { x, y: 1, z: 8 };
        l.flora.place_plant(&l.world, species, site, PlantStage::Mature).unwrap_or_else(|e| panic!("fixture: a {species:?} at {site:?}: {e}"));
    }
}

fn remove_all(l: &mut Layers) {
    let ids: Vec<u64> = l.flora.view().stands.iter().map(|s| s.id).collect();
    assert!(!ids.is_empty(), "fixture: stands to remove");
    for id in ids {
        l.flora.remove_stand(&l.world, id).expect("fixture: a stand removed");
    }
}

/// The presenter's cover: (bricks drawn, cover work still owed).
fn cover_state(host: &Hosted) -> (usize, bool) {
    let guard = host.shared.sink.lock().unwrap();
    let st = guard.as_ref().expect("a world installed");
    (st.sink.cover_scene.instances(0).len(), st.sink.cover_owed())
}

/// **The frame goes still**: within 5 s comes a stretch of 600 ms with no new frame of
/// generation `g` (an endless redraw at any rate above two frames a second never gives one),
/// with no cover work owed at its end.
fn goes_still(host: &Hosted, g: u64, what: &str) {
    let start = Instant::now();
    let (mut since, mut frames) = (Instant::now(), 0u32);
    loop {
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        while let Some(f) = host.take_frame() {
            if f.generation == g {
                frames += 1;
                since = Instant::now();
            }
        }
        if since.elapsed() > Duration::from_millis(600) {
            assert!(!cover_state(host).1, "{what}: still, yet cover work is owed");
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{what}: the frame never went still ({frames} frames in {:?})", start.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A cover stand (springturf, velvetpad, stonecushion) removed while paused draws as the
/// floor installed fresh, and a velvetpad stand placed while paused as the world installed
/// with it (a moss: it stands still in the wind); the frame goes still after each.
#[test]
fn cover_paused_stands_removed_or_placed_while_paused_draw_as_fresh_installs_and_the_frame_goes_still() {
    let _queues = preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let Some((host, mut hook)) = opened("cover-paused-stands", true) else { return };
    let focus = [10.5, 2.0, 8.5];
    for species in [Species::Springturf, Species::Velvetpad, Species::Stonecushion] {
        let what = format!("{species:?} stands removed");
        case(&host, &mut hook, &what, focus, &stands(species, 9..=12), &remove_all, &floor);
        goes_still(&host, generation(&host), &what);
        assert_eq!(cover_state(&host).0, 0, "{what}: no cover brick left drawn");
    }
    let what = "Velvetpad stands placed";
    case(&host, &mut hook, what, focus, &floor, &|l| place(l, Species::Velvetpad, 9..=12), &stands(Species::Velvetpad, 9..=12));
    goes_still(&host, generation(&host), what);
    assert!(cover_state(&host).0 > 0, "{what}: the cover bricks drawn");
    host.set_free(false);
}

/// A world opened paused with painted springturf draws it at once (its picture is not the
/// bare floor's, its bricks are in); springturf painted on the bare floor while paused
/// reaches the picture and the cover build, and the frame goes still; cleared while paused,
/// the picture is the bare floor's installed fresh.
#[test]
fn cover_paused_a_field_opened_or_painted_while_paused_is_drawn_and_the_frame_goes_still() {
    let _queues = preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let Some((host, mut hook)) = opened("cover-paused-field", true) else { return };
    let focus = [10.5, 2.0, 8.5];
    let sites: Vec<Site> = (9..=11).flat_map(|x| (7..=9).map(move |z| Site { x, y: 1, z })).collect();
    let paint = |l: &mut Layers| {
        let (done, refused) = l.flora.paint(&l.world, Species::Springturf, &sites, 1.0);
        assert_eq!(done.len(), sites.len(), "fixture: springturf painted on every site: {refused:?}");
    };

    // Opened paused: the cover is drawn with no tick.
    let (bare, cam) = install(&host, &mut hook, &floor(), focus, None, "the bare floor");
    let mut covered = floor();
    paint(&mut covered);
    let (opened_covered, _) = install(&host, &mut hook, &covered, focus, Some(cam), "the painted floor");
    assert!(opened_covered != bare, "opened paused, the painted springturf is drawn ({})", diff(&opened_covered, &bare));
    assert!(cover_state(&host).0 > 0, "opened paused: the cover bricks are in");
    goes_still(&host, generation(&host), "opened paused");

    // Painted while paused.
    let mut l = floor();
    let (from, _) = install(&host, &mut hook, &l, focus, Some(cam), "the floor to paint");
    let g = generation(&host);
    paint(&mut l);
    hook.period(&l.world, &l.flora, &l.fauna, true, paused(&l));
    let start = Instant::now();
    let mut last = from.clone();
    loop {
        while let Some(f) = host.take_frame() {
            if f.generation == g && f.free {
                last = f.rgba;
            }
        }
        if last != from && cover_state(&host).0 > 0 {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "painted while paused: not drawn in {:?} ({} bricks)", start.elapsed(), cover_state(&host).0);
        std::thread::sleep(Duration::from_millis(2));
    }
    let faces = host.shared.sink.lock().unwrap().as_ref().and_then(|st| st.sink.packer.cover_faces.clone()).expect("the cover faces at the presenter");
    assert_eq!(faces.faces.iter().filter(|f| f.face.species == Species::Springturf).count(), sites.len(), "the presenter's cover faces hold the paint");
    goes_still(&host, g, "painted while paused");

    // Cleared while paused: the bare floor.
    l.flora.clear_sites(&l.world, &sites);
    hook.period(&l.world, &l.flora, &l.fauna, true, paused(&l));
    if let Err((frames, took, newest)) = until_picture(&host, g, &last, &bare) {
        panic!("cleared while paused: not the bare floor within {frames} frames ({took:?}): {}", diff(&newest, &bare));
    }
    goes_still(&host, g, "cleared while paused");
    assert_eq!(cover_state(&host).0, 0, "cleared: no cover brick left drawn");
    host.set_free(false);
}
