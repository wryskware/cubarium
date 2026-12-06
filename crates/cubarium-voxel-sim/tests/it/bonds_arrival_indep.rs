//! **BONDS-T2 (independent pass): where a Veilhound group may be placed, and that its
//! extinction is final** (bond plan of 2026-12-04 §2 "Founding, including mid-game arrival";
//! the owner's "Bonded groups review", plan question 2: nothing re-arrives after the Veilhound
//! dies out).
//!
//! - Founding and arrival never put a den on ground freshly marked by another hound. The
//!   marks are laid by a hound of the fauna layer itself (founded on a den and stepped), not
//!   written by the test; the hound is then removed, so only its marks are left.
//! - With arrival by capacity on, a Veilhound that arrived and then died out never comes back,
//!   with the re-arrival switch off or on, while its supply still carries it.
//!
//! Expectations come from those rules; the worlds, rosters and needs are set by each case.

use cubarium_voxel::{Config, World};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalMode, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, Site};
use cubarium_voxel_sim::{arrival, habitat, scene};

/// The pack hunter (the Veilhound); its code identifier.
const VH: Founder = Founder::Chorister;
const GRAZER: Founder = Founder::Browser;
const BW: Founder = Founder::Bellwing;

/// Every founding count 0, arrival by capacity.
fn empty_roster() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    for f in Founder::ALL {
        cfg.founders[f.index()].founding_count = 0;
    }
    cfg.founding.arrival.mode = ArrivalMode::ByCapacity;
    cfg
}

fn found(cfg: FaunaConfig) -> (World, Flora, Fauna) {
    let mut world = scene::authored(Config { width: 64, height: 24, depth: 6, ..Config::default() });
    let mut flora = Flora::new(Default::default());
    let mut fauna = Fauna::new(cfg);
    habitat::seed(&mut world, &mut flora, &mut fauna);
    (world, flora, fauna)
}

fn hounds(fauna: &Fauna) -> Vec<u64> {
    fauna.view().animals.iter().filter(|a| a.founder == Some(VH)).map(|a| a.id).collect()
}

/// `n` grown bodies of `f` spread over the world (the world refuses some placements).
fn spread(world: &World, fauna: &mut Fauna, f: Founder, n: i64) {
    let depth = world.config().depth;
    for k in 0..n {
        let x = 1 + 2 * (k % 31);
        let z = 1 + (k / 31) as u32 % (depth - 2).max(1);
        fauna.apply(world, Command::IntroduceFounder { x, z, founder: f, stores: StartingStores::FULL, heading_rad: 0.0 });
    }
}

/// The den of the first Veilhound group placed by `place` on a copy of `fauna`, if any.
fn den_placed(world: &World, flora: &Flora, fauna: &Fauna, place: &dyn Fn(&World, &mut Flora, &mut Fauna)) -> Option<Site> {
    let mut fl = flora.clone();
    let mut fa = fauna.clone();
    let before = hounds(&fa);
    place(world, &mut fl, &mut fa);
    let new: Vec<u64> = hounds(&fa).into_iter().filter(|id| !before.contains(id)).collect();
    new.first().and_then(|&id| fa.den_of(id))
}

/// **Founding and arrival keep off ground freshly marked by another hound.** A world with
/// grazers to hunt and no Veilhound. Placed on it as it is, the first group's den is `D`. A
/// founded pair on `D` (BONDS-ODOUR2: only a hound with a mate marks) is stepped until it lays
/// its marks there, and is then removed (no den is remembered by any living hound, only the
/// marks remain): placed again, by the founding call and by arrival, the group's den is
/// elsewhere, on a face with no fresh mark.
#[test]
fn founding_and_arrival_do_not_place_a_den_on_freshly_marked_ground() {
    let mut cfg = empty_roster();
    cfg.founders[VH.index()].pack.as_mut().expect("a pack table").pack_size = 2;
    let (world, flora, mut fauna) = found(cfg);
    spread(&world, &mut fauna, GRAZER, 12);
    assert!(fauna.view().animals.iter().any(|a| a.founder == Some(GRAZER)), "fixture: prey stands");
    assert!(hounds(&fauna).is_empty(), "fixture: no Veilhound yet");
    let founding = |w: &World, fl: &mut Flora, fa: &mut Fauna| {
        let _ = habitat::introduce_packs(w, fl, fa, VH, 1);
    };
    let arriving = |w: &World, fl: &mut Flora, fa: &mut Fauna| {
        let _ = habitat::arrive(w, fl, fa, VH, 1);
    };
    let d = den_placed(&world, &flora, &fauna, &founding).expect("fixture: an unmarked world takes a group");
    assert_eq!(den_placed(&world, &flora, &fauna, &arriving), Some(d), "fixture: arrival places the same den on the same world");

    // Marks laid by a hound of the layer, on `d`.
    let mut marked = fauna.clone();
    let mut fl = flora.clone();
    let marker = marked.found_group(&world, d, VH, StartingStores::FULL, 0.0, 2);
    assert_eq!(marker.len(), 2, "fixture: a pair founded on the den");
    let mut laid = false;
    for _ in 0..40 {
        marked.step_with(&world, &mut fl, 1);
        if !marked.fresh_markers_at(VH, d, &world.view()).is_empty() {
            laid = true;
            break;
        }
    }
    assert!(laid, "fixture: the pair marked its den's ground");
    for &m in &marker {
        marked.remove_body(m).expect("the marker is removed");
    }
    assert!(hounds(&marked).is_empty(), "fixture: no living hound remembers a den");
    assert!(!marked.fresh_markers_at(VH, d, &world.view()).is_empty(), "fixture: its marks are still fresh");

    for (how, place) in [("founding", &founding as &dyn Fn(&World, &mut Flora, &mut Fauna)), ("arrival", &arriving)] {
        let den = den_placed(&world, &fl, &marked, place).expect("fixture: the world has unmarked dens left");
        assert_ne!(den, d, "{how}: the freshly marked den is passed over");
        assert!(marked.fresh_markers_at(VH, den, &world.view()).is_empty(), "{how}: the den {den:?} is on unmarked ground");
    }
}

/// The Veilhound alone on the roster (one group, arriving at the first ready check), its need
/// cut a billionfold and its table the bellwing alone; `n` grown bellwings standing.
fn hound_roster(rearrive: bool) -> FaunaConfig {
    let mut cfg = empty_roster();
    cfg.founding.arrival.sustain_days = 0.0;
    cfg.founding.arrival.rearrive = rearrive;
    let vh = &mut cfg.founders[VH.index()];
    vh.founding_count = 1;
    vh.arrival_group = 1;
    vh.core.maintenance_per_s *= 1e-9;
    vh.motor_respiration_per_s *= 1e-9;
    vh.core.reproduction.breeds = false;
    let h = vh.hunter.as_mut().expect("the Veilhound hunts");
    h.prey = [false; Founder::COUNT];
    h.prey[BW.index()] = true;
    h.prey_min_body_ratio = 0.0;
    cfg
}

fn check_now(world: &World, flora: &mut Flora, fauna: &mut Fauna) -> arrival::Checked {
    fauna.arrivals_mut().next_check_s = Some(arrival::now_s(world));
    arrival::check(world, flora, fauna)
}

/// **Extinction is final** (arrival by capacity on): the Veilhound arrives at a ready check;
/// every Veilhound then dies (removed); at three more checks, with the same prey standing and
/// the switch for re-arrival off and on, no Veilhound arrives and none stands.
#[test]
fn a_veilhound_that_died_out_never_arrives_again() {
    for rearrive in [false, true] {
        let (world, mut flora, mut fauna) = found(hound_roster(rearrive));
        assert_eq!(fauna.arrivals().of(VH).state, ArrivalState::Pending, "fixture: the Veilhound waits");
        spread(&world, &mut fauna, BW, 60);
        let first = check_now(&world, &mut flora, &mut fauna);
        let arrived = hounds(&fauna);
        assert!(!arrived.is_empty() && first.arrived.iter().any(|(f, _)| *f == VH), "fixture ({rearrive}): the Veilhound arrives when its prey carries it: {:?}", fauna.arrivals().of(VH));
        for id in arrived {
            fauna.remove_body(id).expect("a hound dies");
        }
        assert!(hounds(&fauna).is_empty(), "fixture: the Veilhound has died out");
        for k in 0..3 {
            let out = check_now(&world, &mut flora, &mut fauna);
            assert!(!out.arrived.iter().any(|(f, _)| *f == VH), "rearrive {rearrive}, check {k}: the Veilhound arrived again");
            assert!(hounds(&fauna).is_empty(), "rearrive {rearrive}, check {k}: a Veilhound stands again");
            assert_ne!(fauna.arrivals().of(VH).state, ArrivalState::Pending, "rearrive {rearrive}, check {k}: back on the pending roster");
        }
    }
}
