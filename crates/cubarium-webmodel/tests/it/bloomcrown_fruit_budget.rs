//! **BLOOMCROWN-FRUIT-TESTS: the model's fruit flow against a hand-worked budget.** The
//! whole-web model's stand law (`flora::stand::grow`, what `flora_model fruit` steps) on a
//! grown bloomcrown, explicit short crop numbers, held full light, 1 s steps, one pollinator
//! visit booked to every flowering (as `flora_model fruit visits=1` books them).
//!
//! The budget, by hand: a cycle is flower 30 s + hang 300 s from the set + rest 100 s ≈ 430 s,
//! so 4,300 s hold 10 crops and 10 falls (the 10th falls ~4,200 s in; one step per cycle of
//! slack either way changes neither count). One visit of 3 sets `0.2 + 0.8 · 1/3 = 7/15` of
//! the 0.05 cap = 0.02333; at 1e-3 a second it is made in ~23 s, far inside the hang, so each
//! crop hangs all of it and all of it falls uneaten. A quarter of each fall is sown, three
//! quarters is litter (senescence is off, so the fallen fruit is the only litter).

use cubarium_voxel_flora::study::{Start, start_stand};
use cubarium_voxel_flora::{CropPhase, FloraConfig, Species};
use cubarium_webmodel::flora::climate::Clock;
use cubarium_webmodel::flora::stand::{self, Site, StandState};

#[test]
fn the_model_stand_law_meets_the_hand_worked_crop_budget() {
    const CAP: f64 = 0.05;
    const SHARE: f64 = 0.25;
    const VISITS: f64 = 1.0;
    let mut fc = FloraConfig::default();
    let b = &mut fc.bloomcrown;
    b.wood_max = 0.6;
    b.propagule_rate = 0.0;
    b.senescence = 0.0;
    b.fruit_per_s = 1e-3;
    b.fruit_cap = CAP;
    b.fruit_drop_s = 300.0;
    b.fruit_rest_s = 100.0;
    b.flower_s = 30.0;
    b.fruit_cost = 2.0;
    b.pollination_floor = 0.2;
    b.pollination_visits = 3.0;
    b.nectar_per_s = 1e-3;
    b.nectar_cap = 0.01;
    b.nectar_between_share = 0.0;
    b.fruit_fall_seed_share = SHARE;
    let sc = fc.species(Species::Bloomcrown);
    let s0 = start_stand(&fc, Species::Bloomcrown, Start::Adult);
    let mut st = StandState { wood: s0.wood, foliage: s0.foliage, reserve: s0.reserve, ..Default::default() };
    let site = Site { light_eff: stand::light_response(sc, 1.0), available: 0.6, saturated: 0.0, mineral: 1.0, darkness: 0.0, substrate_taken: 0.0, substrate_gross: 0.0 };
    let c = Clock { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, dt: 1.0 };
    let (mut crops, mut made, mut fell, mut sown, mut litter, mut visits) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for _ in 0..4_300 {
        if st.crop_phase == CropPhase::Flower {
            st.visits = VISITS;
        }
        let (fl, death) = stand::grow(sc, &mut st, site, c);
        assert!(death.is_none(), "fixture: the stand lives");
        crops += fl.crops_set;
        made += fl.fruit_made;
        fell += fl.fruit_fell;
        sown += fl.sown;
        litter += fl.litter;
        visits += fl.set_visits;
    }
    let set = CAP * (0.2 + 0.8 * VISITS / 3.0);
    assert_eq!(crops, 10.0, "10 crops in 4,300 s of ~430 s cycles");
    assert_eq!(visits, 10.0 * VISITS, "every crop set with its flowering's visit");
    assert!((made - 10.0 * set).abs() <= 1e-9, "each crop makes its set once: {made}, want {}", 10.0 * set);
    assert!((fell - 10.0 * set).abs() <= 1e-9, "every crop fell uneaten, whole: {fell}, want {}", 10.0 * set);
    assert!((sown - SHARE * fell).abs() <= 1e-12, "a quarter of the fall is sown: {sown} of {fell}");
    assert!((litter - (1.0 - SHARE) * fell).abs() <= 1e-12, "the rest of the fall is the litter, no more: {litter} of {fell}");
}
