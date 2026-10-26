//! **Needs from the body** (colony P1 §2.5.1; roadmap §5 P1: needs come from gut, sleep and
//! flight). The colony reads them each boundary and writes nothing back: eating and sleeping
//! stay the body's own rules (§2.5.5), the colony adds only "from the store" and "in the
//! shelter" (J-GATHER's `eat` and `sleep`).
//!
//! - **hunger** from the reserve and the stomach: `1 − (reserve + stomach) / (reserve cap +
//!   stomach capacity)` at the body's size, and at least ½ while its eating latch is on;
//! - **rest**: 1 asleep, else 0 (the body keeps no sleep debt; its rhythm decides when it
//!   sleeps);
//! - **fear**: 1 fleeing, ½ kept awake by a hit, else 0;
//! - LATRINE **the urge to go** ([`urge`], kept in [`crate::Urge`], answered by
//!   `crate::jobs::relieve`): from the body's bowel (`cubarium_voxel_fauna::bowel`), due at its
//!   own threshold or after `latrine.max_hold_days` holding anything.

use cubarium_voxel_fauna::{Animal, FaunaConfig, State};

use cubarium_voxel_fauna::{SettlementConfig, TICK_HZ};

use crate::{Needs, Relief, ReliefKind, Urge};

/// Body `a`'s needs (module note). A body with no lineage needs nothing.
pub fn of(a: &Animal, config: &FaunaConfig, fleeing: bool) -> Needs {
    let Some(f) = a.founder else { return Needs::default() };
    let phys = config.founder(f);
    let full = phys.core.reserve_of(a.body) + phys.gut.capacity(a.body);
    let held = a.reserve.max(0.0) + a.stomach.organic().max(0.0);
    let mut hunger = if full > 0.0 { (1.0 - held / full).clamp(0.0, 1.0) } else { 0.0 };
    if a.eating {
        hunger = hunger.max(0.5);
    }
    let rest = if a.state == State::Asleep { 1.0 } else { 0.0 };
    let fear = if fleeing {
        1.0
    } else if a.alert_ticks > 0 {
        0.5
    } else {
        0.0
    };
    Needs { hunger, rest, fear }
}

/// **Body `a`'s urge to go** (LATRINE) at `tick`, from its bowel and `prev`, its last reading;
/// `day_s` the world day (the day clock's), `relieving` whether its own going job's op is what
/// may have emptied the bowel since (its `Relieve` awaiting a receipt).
///
/// Due when its bowel holds its own threshold ([`cubarium_voxel_fauna::Bowel::threshold`]), or
/// the daily deadline minus its urgency and hold intervals (clamped to when holding began).
/// The deadline is `latrine.max_hold_days` game days after holding began. Its level is the more
/// of the two shares, 1 when due. A bowel held at the last reading and empty now, not by its own going, was an accident (its body's own
/// capacity rule): recorded as its last relief. A lineage that does not hold its waste has none.
pub fn urge(a: &Animal, config: &FaunaConfig, day_s: f64, tick: u64, relieving: bool, prev: Urge) -> Urge {
    let none = Urge { last: prev.last, ..Urge::default() };
    let Some(f) = a.founder else { return none };
    let bowel = config.founder(f).bowel;
    if !bowel.holds {
        return none;
    }
    let held = cubarium_voxel_fauna::bowel::held(a);
    let mut last = prev.last;
    if prev.held && !held && !relieving {
        last = Some(Relief { how: ReliefKind::Accident, tick });
    }
    if !held {
        return Urge { level: 0.0, due_since: None, held, last };
    }
    let threshold = bowel.threshold(a);
    let fill = if threshold > 0.0 { a.bowel.organic.max(0.0) / threshold } else { f64::INFINITY };
    let max_hold = SettlementConfig::ticks(config.settlement.latrine.max_hold_days * day_s, TICK_HZ);
    let since = a.age_ticks.saturating_sub(a.bowel_since);
    let hold = if max_hold > 0 { since as f64 / max_hold as f64 } else { 0.0 };
    let grace = SettlementConfig::ticks(config.settlement.latrine.urgent_after_s + config.settlement.latrine.hold_s, TICK_HZ);
    let due = fill >= 1.0 || daily_stage(a, &config.settlement, day_s, grace);
    let level = if due { 1.0 } else { fill.max(hold).clamp(0.0, 1.0) };
    let due_since = if due { prev.due_since.or(Some(tick)) } else { None };
    Urge { level, due_since, held, last }
}

/// Whether held waste has reached a daily stage, `before` game ticks before its deadline.
/// Saturating subtraction clamps the stage to the start of holding, even for a short day.
pub(crate) fn daily_stage(a: &Animal, knobs: &SettlementConfig, day_s: f64, before: u64) -> bool {
    let deadline = SettlementConfig::ticks(knobs.latrine.max_hold_days * day_s, TICK_HZ);
    cubarium_voxel_fauna::bowel::held(a)
        && deadline > 0
        && a.age_ticks.saturating_sub(a.bowel_since) >= deadline.saturating_sub(before)
}
