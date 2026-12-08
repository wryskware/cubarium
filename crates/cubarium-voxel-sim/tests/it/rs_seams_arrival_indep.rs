//! **RS-SEAMS-TESTS (independent pass): the two new lineages in a founded world.**
//! Requirement `/build/scratch/RS-SEAMS/brief.md` "Deliver" 1, as RS-ARRIVAL "Deliver" 3
//! changed it (`/build/scratch/RS-ARRIVAL/brief.md`: both lineages arrive by default): nothing
//! ever makes a rimling body (a counted lineage: its stocks are eggs, young and pods) and the
//! skewgaze is both birds or neither. Driven through the app's own parameters and the
//! founding's public entries (`habitat::seed`, `habitat::arrive`) on the small authored scene
//! the arrival tests use.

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

/// **The app's parameters put both lineages on the roster and never make a rimling body.**
/// RS-ARRIVAL "Deliver" 3 changed the requirement: by capacity (as shipped) both are on the
/// arrival roster, pending, and nothing of either is placed at minute 0. In every mode (by
/// capacity, at founding, six rimlings asked) the rimling never has a body or a clutch, the
/// skewgaze has no clutch and is two birds or none (one bonded pair, both or neither), and in
/// the at-founding modes nobody is on the roster.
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
        let by_capacity = cfg.founding.arrival.mode == ArrivalMode::ByCapacity;
        let (_, _, fauna) = found(cfg);
        for f in NEW {
            let want = if by_capacity { ArrivalState::Pending } else { ArrivalState::Off };
            assert_eq!(fauna.arrivals().of(f).state, want, "{what}: {f:?}'s roster state");
            assert_eq!(fauna.view().clutches.iter().filter(|c| c.lineage == f).count(), 0, "{what}: {f:?} has clutches");
        }
        assert_eq!(bodies_of(&fauna, Founder::Rimling), 0, "{what}: a rimling body was made");
        let birds = bodies_of(&fauna, Founder::Skewgaze);
        assert!(birds == 0 || birds == 2, "{what}: {birds} skewgazes, not a pair or none");
        if by_capacity {
            assert_eq!(birds, 0, "{what}: a skewgaze was placed at minute 0");
            assert!(fauna.pods().is_empty() && fauna.eggs().is_empty(), "{what}: the rimling's stocks were founded at minute 0");
            assert_eq!(fauna.view().rimling_stocks().young, 0.0, "{what}: rimling young were founded at minute 0");
        }
    }
}

/// **A rimling arrival places counted heads, never a body.** Asked to bring 3 rimling heads
/// in (its units are heads), the founding's arrival entry places at most 3 as eggs and young:
/// no body, no id spent, and the layer's organic matter grows by exactly what the ledger
/// records as introduced (the cohorts are paid for).
#[test]
fn a_rimling_arrival_places_no_body() {
    let (world, mut flora, mut fauna) = found(cubarium_voxel_sim::params::Params::defaults().fauna);
    let births = fauna.view().ledger.births;
    let organic = fauna.view().organic();
    let introduced = fauna.view().ledger.introduced_organic_in;
    let before = fauna.view().rimling_stocks();
    let placed = habitat::arrive(&world, &mut flora, &mut fauna, Founder::Rimling, 3);
    assert!(placed > 0 && placed <= 3, "{placed} heads placed for 3 asked (the scene has damp soil under leaf)");
    let after = fauna.view().rimling_stocks();
    let heads = (after.eggs - before.eggs) as f64 + (after.young - before.young);
    assert_eq!(heads, placed as f64, "the heads placed are the eggs and young added");
    assert_eq!(after.adults, before.adults, "no adult pod is placed");
    assert_eq!(bodies_of(&fauna, Founder::Rimling), 0);
    assert_eq!(fauna.view().ledger.births, births, "an id was spent");
    let paid = fauna.view().ledger.introduced_organic_in - introduced;
    assert!((fauna.view().organic() - organic - paid).abs() <= 1e-12 * organic.max(1.0), "matter placed unpaid");
}
