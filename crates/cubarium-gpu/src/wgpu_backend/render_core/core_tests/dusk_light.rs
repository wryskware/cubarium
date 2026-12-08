//! DUSK-SHADOWS: the setting sun's light on the game's own path. The world's weather goes in
//! as the app hands it over once a tick (`set_weather`), the frame clock eases toward it and
//! makes the look (`set_clock`), and a walk frame writes the world uniform the render core
//! reads its sun from (`world_sun`). No capture switch is set.
//!
//! Expectation, from the drawn path's definition (`weather::look`): a sun `deg` above the
//! horizon in the simulation stands `deg * noon / 70` up in the drawn sky, `noon` being the
//! configured sun's own height; the light comes from there, with no floor, while it has any
//! strength, so the shadows lengthen as it sinks. GPU tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::FrameClock;
use crate::weather::{Weather, NOON_ELEVATION_DEG};

fn height_deg(v: [f32; 3]) -> f32 {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (v[1] / n).asin().to_degrees()
}

#[test]
fn a_setting_sun_at_10_5_and_2_degrees_lights_the_core_from_its_own_drawn_height() {
    // The disc drawn, so its direction can be read beside the light's.
    let Some(mut rig) = rig_with_params(VoxelParams { sun_disc: 1.0, ..params() }) else { return };
    rig.load(&Scene::empty().floor());
    let sun = rig.r.params().sun;
    let noon_deg = height_deg(sun);
    let mut last: Option<(f32, f32)> = None;
    for (i, deg) in [10.0f32, 5.0, 2.0].into_iter().enumerate() {
        rig.r.set_weather(Weather {
            // The evening side of the day, past the azimuth swing.
            day_phase: 0.82,
            daylight: 0.67,
            sun_elevation: deg.to_radians(),
            noon_elevation: NOON_ELEVATION_DEG.to_radians(),
            ..Weather::CLEAR_NOON
        });
        // Twenty seconds of frames a second apart (the ease takes at most a second a call):
        // the sky's half-second easing has settled.
        for k in 0..20 {
            let t = (20 * i + k + 1) as f32;
            rig.r.set_clock(FrameClock { time: t, step: t, seconds: f64::from(t) });
        }
        rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
        let look = rig.r.look();
        let core_sun = rig.r.world_sun();
        let want = deg * noon_deg / NOON_ELEVATION_DEG;
        let got = height_deg(core_sun);
        assert!((got - want).abs() < 0.05,
            "sun {deg}°: the core's light stands {got:.3}° up, the drawn sun {want:.3}° (noon {noon_deg:.2}°)");
        assert!(look.sun_strength > 0.0, "sun {deg}°: no light");
        let disc = height_deg([look.sun_disc[0], look.sun_disc[1], look.sun_disc[2]]);
        assert!((got - disc).abs() < 0.05, "sun {deg}°: light {got:.3}° up, its disc {disc:.3}°");
        if let Some((h, s)) = last {
            assert!(got < h, "sun {deg}°: the light did not sink ({got:.3}° after {h:.3}°)");
            assert!(look.sun_strength <= s, "sun {deg}°: the light brightened");
        }
        last = Some((got, look.sun_strength));
    }
}
