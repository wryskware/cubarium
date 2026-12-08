//! ARRIVAL-2: **prey worth a hunter's while** (`Hunter::prey_min_body_ratio`). A prey
//! smaller than the ratio × the hunter's own adult size is not prey for it; the size is
//! structure, as the size window's is, so rescaling a lineage's demand changes nothing.
//! Expectations from the rule and the shipped sizes (body_max over mass_scale: the
//! Veilhound 7.5 / 82 = 0.091, a bellwing 0.003 / 3 = 0.001, a seedporter 0.45 / 38 = 0.012),
//! not from a run.

#[allow(dead_code)]
#[path = "predation_fixture.rs"]
mod fixture;

use crate::size_not_mass_tests::{rescale, scene};
use crate::{FaunaConfig, Founder};
use fixture::{animal, animal_mut};

const VH: Founder = Founder::Chorister;

fn min_ratio(fauna: &mut crate::Fauna, hunter: Founder, ratio: f64) {
    let mut config: FaunaConfig = (*fauna.config).clone();
    config.founders[hunter.index()].hunter.as_mut().expect("a hunter").prey_min_body_ratio = ratio;
    fauna.replace_config(config).expect("a valid config");
}

fn prey(fauna: &crate::Fauna, h: u64, p: u64) -> bool {
    crate::is_prey_of(&fauna.config, &animal(fauna, h), &animal(fauna, p))
}

/// At the shipped 0.05 a grown bellwing (a ninetieth of the hound) is not the Veilhound's
/// prey and a grown seedporter (an eighth) is; with the minimum at 0 the same bellwing is,
/// so the minimum alone kept it off.
#[test]
fn the_veilhound_ignores_a_bellwing_and_takes_a_seedporter() {
    assert_eq!(FaunaConfig::default().founder(VH).hunter.expect("a hunter").prey_min_body_ratio, 0.05);
    let (_, mut fauna, h, bw) = scene(VH, Founder::Bellwing);
    assert!(!prey(&fauna, h, bw), "a bellwing is under 0.05 of the hound's size");
    min_ratio(&mut fauna, VH, 0.0);
    assert!(prey(&fauna, h, bw), "with no minimum the same bellwing is prey");
    let (_, fauna, h, sp) = scene(VH, Founder::Seedporter);
    assert!(prey(&fauna, h, sp), "a grown seedporter is prey");
}

/// The minimum is a share of the hunter's **adult** size, whatever its body now: a hunter at
/// half its adult body, a prey at 0.4 of the hunter's adult size (inside the window, which
/// follows the current body: 0.4 <= 1.0 x 0.5). At a minimum of 0.5 it is not prey (0.4 <
/// 0.5 x adult), at 0.3 it is; and rescaling either lineage's demand by 7 changes neither.
#[test]
fn the_minimum_is_a_share_of_the_adult_size_and_ignores_demand_scales() {
    for (ratio, want) in [(0.5, false), (0.3, true)] {
        for scaled in [VH, Founder::Seedporter] {
            let (_, mut fauna, h, p) = scene(VH, Founder::Seedporter);
            min_ratio(&mut fauna, VH, ratio);
            let (hp, pp) = (*fauna.config.founder(VH), *fauna.config.founder(Founder::Seedporter));
            animal_mut(&mut fauna, h).body = 0.5 * hp.core.body_max;
            // Prey size 0.4 x the hound's adult size, as the prey's own body.
            animal_mut(&mut fauna, p).body = 0.4 * hp.size(hp.core.body_max) * pp.mass_scale;
            assert_eq!(prey(&fauna, h, p), want, "minimum {ratio}");
            rescale(&mut fauna, scaled, 7.0);
            assert_eq!(prey(&fauna, h, p), want, "minimum {ratio}, {scaled:?}'s demand x7");
        }
    }
}
