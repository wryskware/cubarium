//! FSR-ON-TESTS (2026-12-13): the independent pass on "FSR becomes Smooth", as the hosted
//! presenter applies a config. The requirements (the owner's pick):
//! - a config that does not set `[light] smooth_resolve` gives the free camera Smooth frames
//!   resolved by FSR at each of 100, 67 and 50 %, the picture handed over at the window's size;
//! - `smooth_resolve = "own"` still gives the game's own resolve, the same frames as the own
//!   resolve asked for explicitly (here: an unset config switched to the own resolve at run time
//!   before any frame).
//! Expectations come from those requirements; the scene sizes are worked by hand as in
//! `every_antialiasing_choice_draws_at_every_render_scale` (97 x 63: 65 x 42 at 67 %, 49 x 32
//! at 50 %). Paused, synchronous presenter: no waits, no sleeps. These need a device FSR can
//! run on (every card labd hands out has FLOAT32_FILTERABLE).
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::registry::{Antialiasing::Smooth, SmoothResolve::Own};

const OUTPUT: (u32, u32) = (97, 63);

/// What resolved the presenter's last frame, and why FSR was refused (if it was).
fn resolved(st: &SinkState) -> (Option<&'static str>, Option<String>) {
    let core = &st.sink.core.as_ref().expect("a render core").0;
    (core.smooth_resolve_drawn(), core.fsr_refused().map(str::to_string))
}

/// **Requirement 1: unset, Smooth is FSR.** A config with no `smooth_resolve` line, Smooth at
/// each render scale: the look asks for FSR, FSR resolves every frame (and nothing refused it),
/// the frame handed over is the window's 97 x 63 over the hand-worked scene, and not blank.
#[test]
fn a_config_without_smooth_resolve_draws_smooth_with_fsr_at_the_windows_size_at_every_scale() {
    let _queues = preview_queues();
    let h = paused_with("fsr-on-unset", "", 2);
    let mut state = install(&h, &wall(Topology::Ring, 4));
    h.free_set_size(OUTPUT);
    h.set_antialiasing(Smooth);
    for (percent, ratio, scene) in [(100, 1.0, OUTPUT), (67, 1.5, (65, 42)), (50, 2.0, (49, 32))] {
        h.set_render_ratio(ratio);
        let look = h.free_look().unwrap();
        assert!(look.fsr.is_some(), "{percent} %: the look asks for FSR");
        for k in 0..3 {
            let when = format!("{percent} %, frame {k}");
            let frame = step(&h, &mut state).unwrap_or_else(|| panic!("{when}: no frame"));
            assert_eq!((frame.width, frame.height), OUTPUT, "{when}: the window's size");
            assert_eq!(frame.rgba.len(), (OUTPUT.0 * OUTPUT.1 * 4) as usize, "{when}");
            assert!(frame.rgba.chunks_exact(4).any(|p| p != &frame.rgba[..4]), "{when}: an empty picture");
            assert_eq!(resolved(&state), (Some("fsr"), None), "{when}: FSR resolved it");
            let (surface, _) = state.sink.core.as_ref().unwrap().0.surface_texel((0, 0)).unwrap();
            assert_eq!((surface.width(), surface.height()), scene, "{when}: the scene");
        }
    }
    assert!(h.error().is_none(), "a renderer error: {:?}", h.error());
}

/// Four Smooth frames at 67 % of a freshly installed presenter.
fn frames(h: &TestHost, what: &str) -> (Vec<Vec<u8>>, Option<&'static str>) {
    let mut state = install(h, &wall(Topology::Ring, 4));
    h.free_set_size(OUTPUT);
    h.set_antialiasing(Smooth);
    h.set_render_ratio(1.5);
    let shots = (0..4).map(|k| {
        let f = step(h, &mut state).unwrap_or_else(|| panic!("{what}, frame {k}: no frame"));
        assert_eq!((f.width, f.height), OUTPUT, "{what}, frame {k}");
        f.rgba
    }).collect();
    assert!(h.error().is_none(), "{what}: a renderer error: {:?}", h.error());
    (shots, resolved(&state).0)
}

/// **Requirement 2: `smooth_resolve = "own"` is today's own resolve.** Three presenters draw the
/// same world from the same camera: one configured "own", one unset and switched to the own
/// resolve before its first frame, one unset (FSR). The first two must be the same four frames
/// byte for byte, each drawn by the own resolve; the FSR one must differ in some frame (so the
/// comparison would see a config that silently drew FSR).
#[test]
fn smooth_resolve_own_in_a_config_draws_the_own_resolves_frames() {
    let _queues = preview_queues();
    let h = paused_with("fsr-on-own-config", "smooth_resolve = 'own'\n", 2);
    assert!(h.free_look().unwrap().fsr.is_none(), "the config's own resolve");
    let (configured, drawn) = frames(&h, "configured own");
    assert_eq!(drawn, Some("own"), "configured own");
    drop(h);
    let h = paused_with("fsr-on-own-switched", "", 2);
    h.set_smooth_resolve(Own);
    let (switched, drawn) = frames(&h, "switched to own");
    assert_eq!(drawn, Some("own"), "switched to own");
    drop(h);
    let h = paused_with("fsr-on-own-unset", "", 2);
    let (unset, drawn) = frames(&h, "unset");
    assert_eq!(drawn, Some("fsr"), "unset");
    drop(h);
    for (k, (a, b)) in configured.iter().zip(&switched).enumerate() {
        let differing = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p != q).count();
        assert_eq!(differing, 0, "frame {k}: the configured own resolve differs from the own resolve asked for");
    }
    assert!(configured.iter().zip(&unset).any(|(a, b)| a != b), "FSR's frames are the own resolve's: the comparison sees nothing");
}
