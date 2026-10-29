//! **STILL-REST-2, independent (a flyer in the rock)**: written from the package's
//! requirement, not from the implementer's tests. A flyer whose pose overlaps rock is moved to
//! the **nearest** clear pose ([`crate::flight::free_from_rock`]); a flyer clear of the rock is
//! never moved by it, at any height; one with no clear pose within its radius and a voxel
//! stays put, even when a clear pose lies just past that bound.
//!
//! Oracles are hand-found clear poses (checked with [`crate::flight::placement`]) and the
//! stated bound `r + V`; "nearest" allows half a voxel of search-grid slack.

use super::*;

fn dist(p: &Pose, q: &Pose) -> f64 {
    ((p.x - q.x).powi(2) + (p.z - q.z).powi(2) + (p.y_m - q.y_m).powi(2)).sqrt()
}

/// The bellwing's table and a full-grown body.
fn bellwing_bits() -> (FounderPhysiology, Flight, f64) {
    let fauna = Fauna::new(FaunaConfig::default());
    let phys = *fauna.config().founder(BW);
    let flight = bellwing_flight(&fauna);
    (phys, flight, phys.core.body_max)
}

/// **A flyer just inside a rock slab goes to the nearest clear pose**, not merely some clear
/// pose within its bound: a slab one row thick over the whole plain at row 5, the flyer's base
/// 3 cm into it. Clear by hand: under the slab (base at `5 V - h - 1 cm`) and on it (base at
/// `6 V`). It must end no further than the nearer of those.
#[test]
fn a_flyer_just_inside_a_slab_moves_to_the_nearest_clear_pose() {
    let mut world = plain(16, 20, 8);
    rock(&mut world, 0..=15, 5..=5);
    let (phys, flight, body) = bellwing_bits();
    let h = phys.body_at(body).height_m;
    let (x, z) = centre(8, 4);
    let start = Pose { x, z, heading_rad: EAST, y_m: 5.0 * V + 0.03 };
    let view = world.view();
    assert!(crate::flight::placement(&view, &phys, &flight, body, &start).is_none(), "fixture: in the slab");
    let under = Pose { y_m: 5.0 * V - h - 0.01, ..start };
    let on = Pose { y_m: 6.0 * V, ..start };
    assert!(under.y_m > SURFACE, "fixture: room under the slab");
    for p in [&under, &on] {
        assert!(crate::flight::placement(&view, &phys, &flight, body, p).is_some(), "fixture: clear by hand at {p:?}");
    }
    let near = dist(&start, &under).min(dist(&start, &on));
    let mut p = start;
    assert!(crate::flight::free_from_rock(&view, &phys, &flight, body, &mut p), "a flyer in the rock is moved");
    assert!(crate::flight::placement(&view, &phys, &flight, body, &p).is_some(), "to a clear pose: {p:?}");
    let moved = dist(&start, &p);
    assert!(moved <= near + 0.5 * V + 1e-9, "moved {moved:.3} m where {near:.3} m clears it");
}

/// **No clear pose within the bound: it stays, though one lies just past it.** A rock block
/// over the whole plain; the flyer's base inside it so the nearest clear pose, straight up on
/// the block's top, is `r + 1.5 V` away. Rejects a search that reaches further than the
/// body's radius and a voxel.
#[test]
fn a_flyer_with_a_clear_pose_just_past_its_bound_stays_put() {
    let (phys, flight, body) = bellwing_bits();
    let r = 0.5 * flight.span_m;
    let gap = r + 1.5 * V;
    // The block from row 3 to row `top - 1`, tall enough that `gap` down from its top is still
    // more than `r + V` above the soil.
    let top = (((gap + r + V) / V).ceil() as u32 + 4).max(8);
    let mut world = plain(16, top + 8, 8);
    rock(&mut world, 0..=15, 3..=top - 1);
    let (x, z) = centre(8, 4);
    let start = Pose { x, z, heading_rad: EAST, y_m: f64::from(top) * V - gap };
    assert!(start.y_m - (r + V) > 3.0 * V - 1e-9, "fixture: nothing but rock and soil within the bound below");
    let view = world.view();
    let above = Pose { y_m: f64::from(top) * V, ..start };
    assert!(crate::flight::placement(&view, &phys, &flight, body, &above).is_some(), "fixture: clear on the block's top");
    assert!(dist(&start, &above) > r + V, "fixture: past the bound");
    let mut p = start;
    assert!(!crate::flight::free_from_rock(&view, &phys, &flight, body, &mut p), "moved {:.3} m, past its bound {:.3} m", dist(&start, &p), r + V);
    assert_eq!(p, start, "it stays where it is");
}

/// **A clear flyer is never moved, even above its flight band.** Open air half a voxel over
/// `band_max_m` above the plain (as over a drop it has just flown off): no rock touches it, so
/// it is left where it is, though a pose "a flyer may be put at" lies half a voxel down.
#[test]
fn a_clear_flyer_over_its_band_is_not_moved() {
    let world = plain(16, 24, 8);
    let (phys, flight, body) = bellwing_bits();
    let (x, z) = centre(8, 4);
    let high = Pose { x, z, heading_rad: EAST, y_m: SURFACE + flight.band_max_m + 0.5 * V };
    let view = world.view();
    let shape = crate::flight::Shape::of(&phys, &flight, body);
    assert!(!crate::flight::blocked(&view, shape, high.x, high.z, high.y_m), "fixture: no rock touches it");
    assert!(crate::flight::placement(&view, &phys, &flight, body, &Pose { y_m: high.y_m - 0.5 * V, ..high }).is_some(), "fixture: a placeable pose half a voxel down");
    let mut p = high;
    assert!(!crate::flight::free_from_rock(&view, &phys, &flight, body, &mut p), "a clear flyer was moved to {p:?}");
    assert_eq!(p, high);
}
