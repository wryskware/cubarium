//! CISTERN-3, the independent pass: **saves follow the new jug and drink** (Wrysk, 2026-12-08:
//! colonists carry water in a 5 L jug and drink about 3 L a game day; WORKING_POLICY "Changing a
//! default: saves follow": "yes existing saves take new defaults"). A save written before
//! CISTERN-3 holds the old defaults of `fauna.settlement.cistern.load_m3` (0.0005 m³) and
//! `fauna.settlement.thirst.drink_m3_per_day` (0.001725 m³), the values the brief names; it loads
//! with the current defaults, read from `FaunaConfig::default()` at run time, never written here.
//! A value someone chose that was never a default stays.
//!
//! An old save is today's save with the writer's explicit-retired marker cleared: a build before
//! CISTERN-3 did not know these values would be retired (as `lj_choice_tests` builds one).

use ciborium::Value;
use cubarium_voxel::registry::KnobNumber;
use cubarium_voxel::statecodec;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, registry};

const LOAD: &str = "fauna.settlement.cistern.load_m3";
const DRINK: &str = "fauna.settlement.thirst.drink_m3_per_day";
/// The defaults main shipped before CISTERN-3 (from the brief).
const OLD_LOAD: f64 = 0.0005;
const OLD_DRINK: f64 = 0.001725;

fn saved_before_cistern_3(cfg: FaunaConfig) -> Vec<u8> {
    let mut env: Value = statecodec::decode(&Fauna::new(cfg).save()).expect("a fauna save is a map");
    let Value::Map(m) = &mut env else { panic!("a fauna save is a map") };
    m.retain(|(k, _)| k.as_text() != Some("explicit_retired"));
    statecodec::encode(&env)
}

fn with(load: f64, drink: f64) -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.settlement.cistern.load_m3 = load;
    cfg.settlement.thirst.drink_m3_per_day = drink;
    cfg
}

#[test]
fn a_save_holding_the_old_jug_and_drink_loads_with_the_current_defaults() {
    let now = FaunaConfig::default();
    assert!(registry().was_default(LOAD, KnobNumber::Float(OLD_LOAD)), "{LOAD} {OLD_LOAD} is no retired default");
    assert!(registry().was_default(DRINK, KnobNumber::Float(OLD_DRINK)), "{DRINK} {OLD_DRINK} is no retired default");
    assert_ne!(now.settlement.cistern.load_m3, OLD_LOAD, "the jug's default moved");
    assert_ne!(now.settlement.thirst.drink_m3_per_day, OLD_DRINK, "the drink's default moved");

    let back = Fauna::load(&saved_before_cistern_3(with(OLD_LOAD, OLD_DRINK))).expect("the old save loads");
    assert_eq!(back.config().settlement.cistern.load_m3, now.settlement.cistern.load_m3);
    assert_eq!(back.config().settlement.thirst.drink_m3_per_day, now.settlement.thirst.drink_m3_per_day);
    assert_eq!(*back.config(), now, "only the retired knobs moved, and to the current defaults");
}

#[test]
fn a_save_holding_a_chosen_jug_and_drink_keeps_them() {
    // Neither value was ever a default of its knob.
    let (load, drink) = (0.0021, 0.0042);
    assert!(!registry().was_default(LOAD, KnobNumber::Float(load)));
    assert!(!registry().was_default(DRINK, KnobNumber::Float(drink)));
    let back = Fauna::load(&saved_before_cistern_3(with(load, drink))).expect("the save loads");
    assert_eq!(back.config().settlement.cistern.load_m3, load);
    assert_eq!(back.config().settlement.thirst.drink_m3_per_day, drink);
}
