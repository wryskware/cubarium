//! **STILL-REST-4, independent check on a bite at fruit beneath a sward** (the test-author
//! pass, from the brief's requirement 2): what a hand picker eats from a fruiting bloomcrown
//! beneath a springturf comes off that bloomcrown and is booked to the bloomcrown's species,
//! never to the sward above it. A child of `colonist_tests`, sharing its fixtures.

use super::*;
use cubarium_voxel_flora::FaceLayer;

/// **Fruit eaten beneath a sward is the bloomcrown's, in the plant books and on the plant**
/// (requirement 2). A springturf holds the face's top place and hangs no fruit; a fruiting
/// bloomcrown grows beneath it (`FaceLayer::Under`). A hungry colonist beside it eats fruit:
/// what left the bloomcrown is exactly what the fauna books as fruit eaten from bloomcrowns
/// (the flora is not stepped while it eats, so only the bites move the crop), nothing is
/// booked to springturf, and the sward's own crop is untouched.
///
/// Catches: the bite's plant (its books and the seeds it carries) read off the face's top
/// plant — fruit counted as eaten from the sward — and a take from no stand or the wrong one.
#[test]
fn fruit_eaten_beneath_a_sward_comes_off_and_is_booked_to_the_plant_beneath() {
    let mut world = at_hour(12.0, 404);
    let mut fc = FloraConfig::default();
    fc.groundcover_field = false;
    fc.bloomcrown.fruit_per_s = 1e-3;
    // FRUIT-RAIN off: this fixture's root water is not its question.
    fc.bloomcrown.fruit_dry_water = 0.0;
    fc.bloomcrown.fruit_wet_water = 0.0;
    fc.bloomcrown.fruit_cap = 2e-3;
    fc.bloomcrown.fruit_drop_s = 1e9;
    fc.bloomcrown.fruit_mineral_fraction = 0.01;
    fc.bloomcrown.propagule_rate = 0.0;
    fc.bloomcrown.flower_s = 0.0;
    fc.bloomcrown.fruit_rest_s = 0.0;
    let mut flora = Flora::new(fc);
    let (sx, sz) = (12i64, (LANE_Z / VOXEL_M) as u32);
    let turf = flora.config().species(Plant::Springturf).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: sx, z: sz, species: Plant::Springturf, wood: turf }));
    let site = flora.view().stands.iter().find(|s| i64::from(s.site.x) == sx && s.site.z == sz).expect("fixture: the sward").site;
    let wood = 0.23 * flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::SeedBeneath { site, species: Plant::Bloomcrown, wood }), "fixture: the bloomcrown beneath");
    for _ in 0..40 {
        flora.step(&mut world);
    }
    let crop = {
        let v = flora.view();
        let (top, under) = (v.stand_in(site, FaceLayer::Plant).expect("the sward"), v.stand_in(site, FaceLayer::Under).expect("the bloomcrown"));
        assert_eq!((top.species, under.species), (Plant::Springturf, Plant::Bloomcrown), "fixture: the two plants");
        assert_eq!(top.fruit, 0.0, "fixture: the sward hangs none");
        assert!(under.fruit > 0.0, "fixture: the bloomcrown hangs fruit");
        under.fruit
    };
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    colonist(&mut fauna, &world, (sx as f64 - 0.5) * VOXEL_M, EAST, HUNGRY);
    // A few bites, then stop: the crop must not run out (a short tail of eating is enough).
    step_until(&mut fauna, &world, &mut flora, 400, |f| f.ledger.fruit_bites_by_source[0] >= 3);
    let l = &fauna.ledger;
    assert!(l.fruit_bites_by_source[0] >= 1, "it bit the stand's fruit");
    let v = flora.view();
    let left = v.stand_in(site, FaceLayer::Under).expect("the bloomcrown").fruit;
    let off = crop - left;
    assert!(off > 0.0, "the fruit came off the bloomcrown: {crop} -> {left}");
    let booked = l.fruit_eaten_by_plant[Plant::Bloomcrown.index()];
    assert!((booked - off).abs() <= 1e-12 * off.max(1e-9), "what came off the bloomcrown ({off}) is what is booked to bloomcrowns ({booked})");
    assert_eq!(l.fruit_eaten_by_plant[Plant::Springturf.index()], 0.0, "nothing is booked to the sward");
    assert_eq!(v.stand_in(site, FaceLayer::Plant).expect("the sward").fruit, 0.0, "the sward's crop is untouched");
}
