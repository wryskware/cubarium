//! **Needs from the body** (colony P1 §2.5.1; roadmap §5 P1: needs come from gut, sleep and
//! flight). The colony reads them each boundary and writes nothing back: eating and sleeping
//! stay the body's own rules (§2.5.5), the colony adds only "from the store" and "in the
//! shelter" (J-GATHER's `eat` and `sleep`).
//!
//! - **hunger** from the reserve and the stomach: `1 − (reserve + stomach) / (reserve cap +
//!   stomach capacity)` at the body's size, and at least ½ while its eating latch is on;
//! - **rest**: 1 asleep, else 0 (the body keeps no sleep debt; its rhythm decides when it
//!   sleeps);
//! - **fear**: 1 fleeing, ½ kept awake by a hit, else 0.

use cubarium_voxel_fauna::{Animal, FaunaConfig, State};

use crate::Needs;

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
