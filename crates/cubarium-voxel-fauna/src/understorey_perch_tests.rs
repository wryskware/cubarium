//! **BW-LOOP-2: a perch on an understorey crown holds.** A face may hold two stands, a
//! plant over an understorey plant (`FaceLayer::Under`); a crown-top perch's anchor names
//! the face and the layer's foliage index, not which of the two. From the terrarium-wide
//! library save at m723, bellwings landed on a velvetpad beneath a lanternberry, the
//! velvetpad's layer 0 three cells under the lanternberry's: the hold check read the
//! lanternberry's layer 0, failed every tick, paid a takeoff, and the fed-rest steer set
//! them straight back down on the velvetpad, about 200 times a minute (one at no reserve,
//! not eating).

use super::*;
use cubarium_voxel_flora::FaceLayer;

/// A full-grown lanternberry on `(8, 4)` with a full-grown velvetpad beneath it on the same
/// face (the ground-cover field off, so the velvetpad is a stand), the velvetpad's top
/// layer at another cell than the lanternberry's layer of the same foliage index. Returns
/// the world, the flora, the face, the velvetpad's top and the face's column centre.
fn velvetpad_under_lanternberry() -> (World, Flora, Site, f64, (f64, f64)) {
    let world = plain(20, 24, 8);
    let mut fc = FloraConfig::default();
    fc.groundcover_field = false;
    let mut flora = Flora::new(fc);
    let site = full_stand(&mut flora, &world, Plant::Lanternberry, 8, 4);
    let wood = flora.config().species(Plant::Velvetpad).wood_max;
    assert!(flora.apply(&world, FloraCommand::SeedBeneath { site, species: Plant::Velvetpad, wood }), "fixture: a velvetpad beneath");
    let v = flora.view();
    let leafy = |place| {
        let s = v.stand_in(site, place).expect("fixture: both stands");
        v.profile_layers(s).into_iter().filter(|l| l.foliage_index.is_some() && l.stock > 0.0).collect::<Vec<_>>()
    };
    let (over, under) = (leafy(FaceLayer::Plant), leafy(FaceLayer::Under));
    let top = *under.iter().max_by_key(|l| l.cell).expect("fixture: the velvetpad's foliage");
    let index = top.foliage_index.expect("a foliage layer");
    let same = over.iter().find(|l| l.foliage_index == Some(index)).expect("fixture: the lanternberry has that layer");
    assert_ne!(same.cell, top.cell, "fixture: the lanternberry's layer {index} is at another cell than the velvetpad's");
    let under_top = (top.cell + 1) as f64 * V;
    (world, flora, site, under_top, centre(8, 4))
}

/// **A bellwing on the velvetpad's top stays there unpaid.** Put down a little over the
/// velvetpad, inside the lanternberry's crown, and brought down (lift −1), it perches on the velvetpad's
/// top, anchored on the face. Held there on the same orders for 40 ticks it pays no takeoff
/// and stays perched where it landed (before the fix: its hold read the lanternberry's layer
/// of the same index, failed, and it paid a takeoff every tick back onto the velvetpad).
/// Orders that carry it off still do: up is one paid takeoff.
#[test]
fn a_perch_on_an_understorey_crown_holds_and_costs_no_takeoff() {
    let (world, mut flora, site, top, (x, z)) = velvetpad_under_lanternberry();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let id = aloft(&mut fauna, &world, x, z, top + 0.05, EAST, StartingStores::FULL);
    fly(&mut fauna, id, 0.0, 0.0, -1.0);
    let n = until(&mut fauna, &world, &mut flora, 40, |f| mode(f, id) == MobilityMode::Perched);
    let perched = animal(&fauna, id);
    assert_eq!(perched.mobility.perch.map(|p| p.kind), Some(PerchKind::CrownTop), "landed in {n} ticks");
    assert!(
        matches!(perched.mobility.perch.map(|p| p.anchor), Some(crate::PerchAnchor::Stand { site: s, .. }) if s == site),
        "on the face's crown: {:?}",
        perched.mobility.perch
    );
    assert!((perched.pose.y_m - top).abs() < 1e-9, "on the velvetpad's top {top}: {}", perched.pose.y_m);

    let before = fauna.view().ledger.takeoffs;
    steps(&mut fauna, &world, &mut flora, 40);
    let paid = fauna.view().ledger.takeoffs - before;
    let a = animal(&fauna, id);
    assert_eq!(paid, 0, "perched on the velvetpad it paid {paid} takeoffs in 40 ticks");
    assert_eq!(a.mobility.mode, MobilityMode::Perched, "still perched");
    assert_eq!(a.mobility.perch, perched.mobility.perch, "on the same perch");
    assert!((a.pose.y_m - top).abs() < 1e-9, "where it landed");

    fly(&mut fauna, id, 0.0, 0.0, 1.0);
    steps(&mut fauna, &world, &mut flora, 1);
    assert_eq!(fauna.view().ledger.takeoffs - before, 1, "up: one paid takeoff");
    assert_eq!(mode(&fauna, id), MobilityMode::Fly, "it left");
}

/// **A perch whose crowns are gone still fails.** Both stands cleared from the face, a
/// bellwing that perched on the velvetpad's top is off its perch within a tick, on rest
/// orders (nothing but the failed hold takes it off).
#[test]
fn a_perch_on_a_cleared_face_does_not_hold() {
    let (world, mut flora, _, top, (x, z)) = velvetpad_under_lanternberry();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let id = aloft(&mut fauna, &world, x, z, top + 0.05, EAST, StartingStores::FULL);
    fly(&mut fauna, id, 0.0, 0.0, -1.0);
    until(&mut fauna, &world, &mut flora, 40, |f| mode(f, id) == MobilityMode::Perched);
    assert_eq!(perch_kind(&fauna, id), Some(PerchKind::CrownTop), "fixture: perched on the velvetpad");
    fly(&mut fauna, id, 0.0, 0.0, 0.0);
    assert!(flora.apply(&world, FloraCommand::Clear { x: 8, z: 4 }));
    steps(&mut fauna, &world, &mut flora, 1);
    assert_eq!(mode(&fauna, id), MobilityMode::Fly, "its crown gone, it is off the perch");
}
