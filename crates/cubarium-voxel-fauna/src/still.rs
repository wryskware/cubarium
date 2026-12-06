//! Why a body standing still is not failing: the legitimate reasons shared by the
//! observatory's stuck rule and the staged runner's liveness check.

use crate::{Animal, HuntMode, MobilityMode, State, Steer, VigilMode};

/// Why an awake, free body standing still is not failing: the first legitimate reason
/// that holds now, or `None` when it is exposed to the stuck rule. A body is exposed only
/// while it **wants food** (eating or emergency latch on) and holds still for no chosen
/// reason. Asleep bodies (`rest`), riders, hunkered and perched bodies are resting by
/// choice or carried. A sated body (both latches off: digesting, fed rest, den rest, any
/// state) has nowhere it needs to go. A hungry body is excused while it waits in ambush
/// (the patrol's `Wait` with its lure lit), roosts (a glider's rest hour), is retracted
/// or freezes under a threat (its lineage's `Freeze` ground response), is a pack pup
/// held at the den and provisioned there, or is a pack adult its pack tactic holds (the
/// Veilhound's: a carrier with a litter at its den, until its own hunger or a hunt it
/// senses releases it, VH-HOLD; an emergency starts a hunt, so an emergency member is not excused), or, STILL-REST-2, a
/// Veilhound lying up wounded by HOUND-WOUND's rule ([`crate::Fauna::lying_up`]: until it
/// heals, or until VH-MEND's hunger gets it up; a starving hound not lying up has no excuse).
pub fn still_reason(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> Option<&'static str> {
    let fauna = &fauna.see();
    let freezes = a
        .founder
        .is_some_and(|f| fauna.config().founder(f).vigilance.mode == VigilMode::Freeze);
    still_reason_of(fauna.config(), a, fauna.steer_of(a.id), freezes, fauna.lying_up(a.id))
}

/// [`still_reason`] given the body's steer source, whether its lineage freezes, and whether
/// it is lying up wounded ([`crate::Fauna::lying_up`]). BONDS stage 1: `config` tells a pack
/// lineage's dependent young ([`crate::social::dependent`]) from its grown.
pub fn still_reason_of(config: &crate::FaunaConfig, a: &Animal, steer: Option<Steer>, freezes: bool, lying_up: bool) -> Option<&'static str> {
    if a.rest.is_some() || a.state == State::Asleep {
        Some("asleep")
    } else if a.attached.is_some() {
        Some("riding")
    } else if a.hunkered {
        Some("hunkered")
    } else if a.mobility.mode == MobilityMode::Perched {
        Some("perched")
    } else if !(a.eating || a.emergency) {
        Some("sated")
    } else if steer == Some(Steer::Patrol) && a.hunt.mode == HuntMode::Wait {
        Some("ambush")
    } else if steer == Some(Steer::Roost) {
        Some("roost")
    } else if a.mobility.retract_ticks > 0 || (freezes && steer == Some(Steer::Flee)) {
        Some("threat")
    } else if crate::pack::hound(config, a) && crate::social::dependent(config, a) {
        Some("pup")
    } else if crate::pack::hound(config, a) && steer == Some(Steer::Pack) && !a.emergency {
        Some("pack")
    } else if lying_up && crate::pack::hound(config, a) && steer == Some(Steer::Pack) {
        Some("lying up")
    } else {
        None
    }
}

#[cfg(test)]
#[path = "still_lying_up_tests.rs"]
mod lying_up_tests;
