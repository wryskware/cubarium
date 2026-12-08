//! **RS-SEAMS-TESTS (independent pass): the two new lineages are inert in a founded world.**
//! Requirement `/build/scratch/RS-SEAMS/brief.md` "Deliver" 1: neither the rimling nor the
//! skewgaze is founded, arrives or re-arrives by default, and nothing makes a rimling body (a
//! counted lineage: its stocks are counts and pods, placed by a later package). Driven through
//! the app's own parameters and the founding's public entries (`habitat::seed`,
//! `habitat::arrive`) on the small authored scene the arrival tests use.

use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalMode, Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::{habitat, scene};

const NEW: [Founder; 2] = [Founder::Rimling, Founder::Skewgaze];

fn found(cfg: FaunaConfig) -> (World, Flora, Fauna) {
    let mut world = scene::authored(Config { width: 64, height: 24, depth: 6, ..Config::default() });
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(cfg);
    habitat::seed(&mut world, &mut flora, &mut fauna);
    (world, flora, fauna)
}

fn bodies_of(fauna: &Fauna, f: Founder) -> usize {
    fauna.view().animals.iter().filter(|a| a.founder == Some(f)).count()
}

/// **The app's parameters found neither lineage, in either mode.** By capacity (as shipped)
/// neither is on the arrival roster; founding at once, neither has a body or a clutch; the
/// rimling has no pods or soil eggs (its own founding is a later package's). Asked for six
/// rimlings at founding, the founding still makes no rimling body and keeps it off the roster.
#[test]
fn the_app_parameters_found_neither_new_lineage() {
    let shipped = cubarium_voxel_sim::params::Params::defaults().fauna;
    let mut at_once = shipped.clone();
    at_once.founding.arrival.mode = ArrivalMode::AtFounding;
    let mut asked = shipped.clone();
    asked.founders[Founder::Rimling.index()].founding_count = 6;
    let mut asked_at_once = asked.clone();
    asked_at_once.founding.arrival.mode = ArrivalMode::AtFounding;
    for (what, cfg) in [("shipped", shipped), ("at founding", at_once), ("six asked", asked), ("six asked at founding", asked_at_once)] {
        let (_, _, fauna) = found(cfg);
        for f in NEW {
            assert_eq!(fauna.arrivals().of(f).state, ArrivalState::Off, "{what}: {f:?} is on the arrival roster");
            assert_eq!(bodies_of(&fauna, f), 0, "{what}: {f:?} has bodies");
            assert_eq!(fauna.view().clutches.iter().filter(|c| c.lineage == f).count(), 0, "{what}: {f:?} has clutches");
        }
        assert!(fauna.pods().is_empty() && fauna.eggs().is_empty(), "{what}: the rimling's stocks were founded");
    }
}

/// **A rimling arrival places nothing.** Asked to bring 3 rimling units in, the founding's
/// arrival entry brings none: no body, no id spent, the layer's organic matter unchanged.
#[test]
fn a_rimling_arrival_places_no_body() {
    let (world, mut flora, mut fauna) = found(cubarium_voxel_sim::params::Params::defaults().fauna);
    let births = fauna.view().ledger.births;
    let organic = fauna.view().organic();
    assert_eq!(habitat::arrive(&world, &mut flora, &mut fauna, Founder::Rimling, 3), 0);
    assert_eq!(bodies_of(&fauna, Founder::Rimling), 0);
    assert_eq!(fauna.view().ledger.births, births, "an id was spent");
    assert_eq!(fauna.view().organic(), organic, "matter was placed");
}
