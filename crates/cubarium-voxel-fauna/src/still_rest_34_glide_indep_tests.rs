//! **STILL-REST-4, independent check on a glide coming down through a crown** (the
//! test-author pass, from the brief's requirement 3): a glider descending through the top of
//! a sward that grows beneath a climbable crown does not land on it as if it were the crown.
//! A child of `groundcover_perch_tests`, sharing its fixtures.

use super::*;
use cubarium_voxel_flora::FaceLayer;

/// **A glide comes down through the sward beneath a climbable crown, not onto it**
/// (requirement 3). A full-grown lanternberry (climbable) holds the face's top place and a
/// springturf (too short to climb) grows beneath it. A seedporter gliding a millimetre over
/// the turf's top falls through that height in its next tick and does not end that tick
/// perched there; the control, the same glide a millimetre over a lanternberry layer's top,
/// lands on it. This is the glide's descent (its landing), apart from the at-rest check the
/// implementer's case puts down exactly on the top.
///
/// Catches: the descent's crown read taking the face's top plant for every crown layer over
/// the column, so the climbable lanternberry above lets it land on the turf beneath.
#[test]
fn a_glide_falls_through_the_top_of_the_sward_beneath_a_climbable_crown() {
    let world = plain(16, 8);
    let s = site(8, 4);
    let mut flora = Flora::new(FloraConfig { voxel_m: V, groundcover_field: false, ..FloraConfig::default() });
    let lw = flora.config().species(Plant::Lanternberry).wood_max;
    let tw = flora.config().species(TURF).wood_max;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 8, z: 4, species: Plant::Lanternberry, wood: lw }));
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::SeedBeneath { site: s, species: TURF, wood: tw }), "fixture: the turf beneath");
    let (turf_top, berry_tops) = {
        let fv = flora.view();
        assert_eq!(fv.stand_in(s, FaceLayer::Plant).map(|t| t.species), Some(Plant::Lanternberry), "fixture: the lanternberry on top");
        assert_eq!(fv.stand_in(s, FaceLayer::Under).map(|t| t.species), Some(TURF), "fixture: the turf beneath");
        let view = world.view();
        let all = flight::crown_layers_at(&view, &fv, 8, 4);
        let tops = |place: FaceLayer| -> Vec<f64> {
            all.iter().filter(|(o, _)| matches!(o, CrownOwner::Stand(_, p) if *p == place)).map(|(_, l)| (l.cell + 1) as f64 * V).collect()
        };
        let turf_top = tops(FaceLayer::Under).into_iter().fold(f64::NEG_INFINITY, f64::max);
        (turf_top, tops(FaceLayer::Plant))
    };
    assert!(turf_top.is_finite() && !berry_tops.is_empty(), "fixture: both crowns over the column");
    assert!(berry_tops.iter().all(|&t| (t - turf_top).abs() > 0.01), "fixture: no lanternberry layer tops out at the turf's top {turf_top}: {berry_tops:?}");
    let berry_top = berry_tops.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut fc = FaunaConfig::default();
    let sp = Founder::Seedporter.index();
    fc.founders[sp].glider.as_mut().expect("a glider").glide_min_height_m = 0.0;
    let climb = fc.founders[sp].glider.expect("a glider").climb_min_stand_m;
    let height = |p: Plant, w: f64| flora.view().config.species(p).crown_height_m_at(w);
    assert!(height(Plant::Lanternberry, lw) >= climb && height(TURF, tw) < climb, "fixture: the lanternberry climbable, the turf not");
    let (x, z) = centre(8, 4);
    const OVER: f64 = 1e-3;
    for (top, lands) in [(turf_top, false), (berry_top, true)] {
        let mut fauna = Fauna::new(fc.clone());
        assert!(fauna.apply(
            &world,
            Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: top + OVER }, founder: Founder::Seedporter, stores: StartingStores::FULL },
        ));
        let id = fauna.view().ledger.births - 1;
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![crate::Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]))));
        assert_ne!(animal(&fauna, id).mobility.mode, MobilityMode::Perched, "fixture: put down in the air");
        fauna.step(&world, &mut flora);
        let a = animal(&fauna, id);
        let on_top = a.mobility.mode == MobilityMode::Perched && (a.pose.y_m - top).abs() <= 1e-6;
        if lands {
            assert!(on_top, "the control: a glide just over the lanternberry's top lands on it: {:?} at {}", a.mobility.mode, a.pose.y_m);
        } else {
            assert!(!on_top, "a glide just over the turf's top {top} falls through it, not onto it: {:?} at {}", a.mobility.mode, a.pose.y_m);
            assert!(a.pose.y_m < top, "it came down past the turf's top: at {}", a.pose.y_m);
        }
    }
}
