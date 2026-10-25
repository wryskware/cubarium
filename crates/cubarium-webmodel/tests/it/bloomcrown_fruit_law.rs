//! **BLOOMCROWN-FRUIT in the model's stand law** (`flora::stand`, restating `step.rs` 4.4b–e):
//! a grown bloomcrown on explicit short crop numbers, held at full light. Its fallen crops
//! sow `fruit_fall_seed_share` of themselves (the rest to the litter), the visits it set with
//! are counted, and between flowerings the nectar trickle holds `nectar_between_share` of
//! the cap and no more.

use cubarium_voxel_flora::study::{Start, start_stand};
use cubarium_voxel_flora::{CropPhase, FloraConfig, Species};
use cubarium_webmodel::flora::climate::Clock;
use cubarium_webmodel::flora::stand::{self, Site, StandState};

const CAP: f64 = 0.05;
const NECTAR_CAP: f64 = 0.01;

fn config(seed_share: f64, between: f64) -> FloraConfig {
    let mut c = FloraConfig::default();
    let b = &mut c.bloomcrown;
    b.propagule_rate = 0.0;
    b.fruit_per_s = 1e-3;
    b.fruit_cap = CAP;
    b.fruit_drop_s = 300.0;
    b.fruit_rest_s = 100.0;
    b.flower_s = 30.0;
    b.fruit_cost = 2.0;
    b.pollination_floor = 0.2;
    b.pollination_visits = 3.0;
    b.nectar_per_s = 1e-3;
    b.nectar_cap = NECTAR_CAP;
    b.nectar_between_share = between;
    b.fruit_fall_seed_share = seed_share;
    c
}

#[test]
fn fallen_crops_sow_their_share_and_the_trickle_holds_its_share_between_flowerings() {
    for (share, between) in [(0.0, 0.0), (0.1, 0.25)] {
        let fc = config(share, between);
        let sc = fc.species(Species::Bloomcrown);
        let s0 = start_stand(&fc, Species::Bloomcrown, Start::Adult);
        let mut st = StandState { wood: s0.wood, foliage: s0.foliage, reserve: s0.reserve, ..Default::default() };
        let site = Site { light_eff: stand::light_response(sc, 1.0), available: 0.6, saturated: 0.0, mineral: 1.0, darkness: 0.0, substrate_taken: 0.0, substrate_gross: 0.0 };
        let c = Clock { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, dt: 1.0 };
        let (mut fell, mut sown, mut made, mut crops, mut most_between) = (0.0, 0.0, 0.0, 0.0, 0.0f64);
        for _ in 0..3000 {
            let (fl, death) = stand::grow(sc, &mut st, site, c);
            assert!(death.is_none(), "the fixture stand lives");
            fell += fl.fruit_fell;
            sown += fl.sown;
            made += fl.fruit_made;
            crops += fl.crops_set;
            if st.crop_phase != CropPhase::Flower {
                most_between = most_between.max(st.nectar);
            }
        }
        assert!(crops >= 2.0, "several crops in 3,000 s: {crops}");
        assert!(made > 0.0 && fell > 0.0, "fruit made {made} and fallen {fell}");
        assert!((sown - share * fell).abs() <= 1e-12, "share {share}: sown {sown} of {fell} fallen");
        assert!(most_between <= between * NECTAR_CAP + 1e-15, "between {between}: nectar out of flower {most_between}");
        assert!((most_between - between * NECTAR_CAP).abs() <= 1e-12, "between {between}: the trickle fills its share: {most_between}");
    }
}
