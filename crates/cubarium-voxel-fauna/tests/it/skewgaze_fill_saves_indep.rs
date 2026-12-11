//! SKEWGAZE-FILL, the independent pass: **saves follow the new handling time** (WORKING_POLICY
//! "Changing a default: saves follow"). A save written before SKEWGAZE-FILL holds the retired
//! default of `fauna.skewgaze.catch_cooldown_s`, 18 s (the value the brief names); it loads with
//! the current default, read from `FaunaConfig::default()` at run time, never written here. A
//! handling time someone chose that was never a default stays.
//!
//! An old save is today's save with the writer's explicit-retired marker cleared: a build before
//! SKEWGAZE-FILL did not know 18 would be retired (as `cistern_saves_indep` builds one).

use ciborium::Value;
use cubarium_voxel::registry::KnobNumber;
use cubarium_voxel::statecodec;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, registry};

const HANDLING: &str = "fauna.skewgaze.catch_cooldown_s";
/// The default main shipped before SKEWGAZE-FILL (from the brief).
const OLD: f64 = 18.0;

fn saved_before_fill(cfg: FaunaConfig) -> Vec<u8> {
    let mut env: Value = statecodec::decode(&Fauna::new(cfg).save()).expect("a fauna save is a map");
    let Value::Map(m) = &mut env else { panic!("a fauna save is a map") };
    m.retain(|(k, _)| k.as_text() != Some("explicit_retired"));
    statecodec::encode(&env)
}

fn with(handling_s: f64) -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.skewgaze.catch_cooldown_s = handling_s;
    cfg
}

#[test]
fn a_save_holding_the_retired_18_s_handling_time_loads_with_the_current_default() {
    let now = FaunaConfig::default();
    assert!(registry().was_default(HANDLING, KnobNumber::Float(OLD)), "{HANDLING} {OLD} is no retired default");
    assert_ne!(now.skewgaze.catch_cooldown_s, OLD, "the handling time's default moved");
    let back = Fauna::load(&saved_before_fill(with(OLD))).expect("the old save loads");
    assert_eq!(back.config().skewgaze.catch_cooldown_s, now.skewgaze.catch_cooldown_s);
    assert_eq!(*back.config(), now, "only the retired knob moved, and to the current default");
}

#[test]
fn a_save_holding_a_chosen_handling_time_keeps_it() {
    // Never a default of the knob.
    let chosen = 7.0;
    assert!(!registry().was_default(HANDLING, KnobNumber::Float(chosen)));
    let back = Fauna::load(&saved_before_fill(with(chosen))).expect("the save loads");
    assert_eq!(back.config().skewgaze.catch_cooldown_s, chosen);
    assert_eq!(*back.config(), with(chosen), "nothing else moved");
}
