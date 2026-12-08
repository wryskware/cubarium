//! **CISTERN-2: a colonist's thirst** (Wrysk, 2026-12-07: "real water in the tank yeah, and build
//! thirst for colonists"). The body's half: its clock, its weakening and its death. Where and when
//! it drinks are the colony's (`cubarium_voxel_colony::jobs::drink`); the numbers are
//! `fauna.settlement.thirst` ([`crate::ThirstKnobs`]).
//!
//! A colonist's [`Animal::thirst_m3`] rises every tick at the day's need over the world's day
//! ([`tick`], in the deaths pass beside the snail's drying clock, on the body's own record): a
//! plain rate, since the body model keeps no work rate and no body heat to scale it by. A drink
//! takes it down by what was drunk ([`crate::ecs::ColonyLane::drink`]). Past `weak_days` of need it
//! slows ([`speed_factor`], with the wound's slowing in the act); at `lethal_days` it dies
//! ([`lethal`], [`crate::Departure::Desiccation`]).
//!
//! Every other lineage (and an anchored colony body) has no colonist's thirst. THIRST-B: [`tick`],
//! [`lethal`] and [`speed_factor`] send a body that is not a colonist to the wild thirst
//! ([`crate::wild_thirst`]); [`applies`], [`days`] and [`need_m3_per_day`] stay the colonist's.

use crate::{Animal, FaunaConfig, Founder};

/// Whether body `a` grows thirsty: a colonist (not anchored) while thirst is on.
pub fn applies(config: &FaunaConfig, a: &Animal) -> bool {
    config.settlement.thirst.on && a.founder == Some(Founder::Colonist) && !crate::anchored(a)
}

/// The world's day, seconds, for the thirst's rate: the day clock's length (the default 720 s when
/// it reads none).
pub fn day_s(view: &cubarium_voxel::VoxelView<'_>) -> f64 {
    let d = view.config.day.day_s();
    if d > 0.0 && d.is_finite() { d } else { cubarium_voxel::weather::EcologyClocks::DEFAULT.day_s }
}

/// **One tick of thirst** on body `me`'s own record: `drink_m3_per_day / day_s × DT` more short
/// of water. Nothing for a body without thirst.
pub fn tick(config: &FaunaConfig, day_s: f64, me: &mut Animal) {
    if me.founder != Some(Founder::Colonist) {
        return crate::wild_thirst::tick(config, day_s, me);
    }
    if !applies(config, me) {
        return;
    }
    let rate = need_m3_per_day(config) / day_s;
    if rate.is_finite() {
        me.thirst_m3 += rate * cubarium_voxel::DT;
    }
}

/// Body `a`'s thirst in days of need (0 for a body without thirst).
pub fn days(config: &FaunaConfig, a: &Animal) -> f64 {
    if applies(config, a) { config.settlement.thirst.days(a.thirst_m3) } else { 0.0 }
}

/// Whether body `a` has gone so long without water that it dies (`lethal_days` of need short).
pub fn lethal(config: &FaunaConfig, a: &Animal) -> bool {
    if a.founder != Some(Founder::Colonist) {
        return crate::wild_thirst::lethal(config, a);
    }
    applies(config, a) && days(config, a) >= config.settlement.thirst.lethal_days
}

/// The share of its speed body `a`'s thirst leaves it ([`crate::ThirstKnobs::speed_factor`]); 1
/// for a body without thirst.
pub fn speed_factor(config: &FaunaConfig, a: &Animal) -> f64 {
    if a.founder != Some(Founder::Colonist) {
        return crate::wild_thirst::speed_factor(config, a);
    }
    if applies(config, a) { config.settlement.thirst.speed_factor(days(config, a)) } else { 1.0 }
}

/// **What one colonist drinks in a world day, m³** (`thirst.drink_m3_per_day`): the thirst's rate,
/// and the colony's water need (`cubarium_voxel_colony::water_need_m3_per_day`).
pub fn need_m3_per_day(config: &FaunaConfig) -> f64 {
    config.settlement.thirst.drink_m3_per_day.max(0.0)
}
