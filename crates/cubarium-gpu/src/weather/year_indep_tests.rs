//! YEAR-SUN, the independent test pass: the drawn sun's disc (requirement 9). Present
//! whenever the drawn sun is above the horizon in any season (a 1-degree winter noon to a
//! 90-degree summer one), absent when it is wholly below, its angular size in proportion
//! to the distance season's size, and none at all with `[light] sun_disc = 0`.

use super::{at, params};
use crate::voxel::VoxelParams;
use crate::weather::{look, Eased, NOON_ELEVATION_DEG, SUN_DISC_DEG};

/// A clear sky at day `phase` in a season of noon height `noon_deg`, size `size` and light
/// `size^2` (light as size squared, requirement 3): the clock's elevation curve scaled to
/// the season's noon, as the simulation's sine is.
fn season(phase: f32, noon_deg: f32, size: f32) -> Eased {
    let e = at(phase, 0.0);
    Eased {
        sun_elevation: e.sun_elevation * noon_deg / NOON_ELEVATION_DEG,
        noon_elevation: noon_deg.to_radians(),
        sun_size: size,
        sun_brightness: size * size,
        ..e
    }
}

#[test]
fn the_disc_shows_while_the_sun_is_up_in_any_season_sized_by_distance_and_never_at_gain_zero() {
    let on = VoxelParams { sun_disc: 1.0, ..params() };
    let off = VoxelParams { sun_disc: 0.0, ..params() };
    let (mut up, mut down) = (0, 0);
    for noon in [1.0, 20.0, 70.0, 90.0] {
        // Sizes from the far end of an e = 0.9 orbit to past its near end.
        for size in [0.25, 1.0, 4.4] {
            let radius = SUN_DISC_DEG.to_radians() * size;
            for i in 0..1_000 {
                let phase = i as f32 / 1_000.0;
                let e = season(phase, noon, size);
                let l = look(&e, &on);
                let at = format!("noon {noon}, size {size}, phase {phase}");
                if e.sun_elevation > 0.0 {
                    up += 1;
                    assert!((l.sun_disc[3] / radius - 1.0).abs() < 1e-5, "disc radius {} against {radius} at {at}", l.sun_disc[3]);
                    assert!(l.sun_disc[1] > 0.0 && l.sun_disc_light > 0.0, "the disc of a risen sun is missing at {at}: {l:?}");
                }
                // Wholly below with margin: the drawn path scales the clock's elevation by the
                // configured sun's height over 70 degrees (54.7 / 70 here), never by under a half.
                if e.sun_elevation < -2.0 * radius {
                    down += 1;
                    assert_eq!((l.sun_disc, l.sun_disc_light), ([0.0; 4], 0.0), "a disc below the horizon at {at}");
                }
                let none = look(&e, &off);
                assert_eq!((none.sun_disc, none.sun_disc_light), ([0.0; 4], 0.0), "sun_disc = 0 drew a disc at {at}");
            }
        }
    }
    // Both branches ran many times.
    assert!(up > 3_000 && down > 1_000, "{up} up, {down} down");
}
