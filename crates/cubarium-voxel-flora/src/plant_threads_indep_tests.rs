//! **PLANT-THREADS-TESTS: independent tests that the threaded plant slice leaves what the
//! serial loops leave.**
//!
//! The law (the package's brief): the plants, litter, ledger and saved bytes after a threaded
//! slice are exactly the serial loops' — at 1, 2 and 8 threads, with the chunk floors at one
//! item and at their real sizes. Every threaded arm here is held to the serial reference
//! ([`crate::step::serial_reference`]), never only to another thread count. Beside that, each
//! fixture's own outcome is worked out by hand from the rules (where a spore lands, which vine
//! roots which sister, who takes a contested bare face) and asserted on the reference, so a
//! reference that went wrong with the threaded code would not pass either.

use cubarium_voxel::{Command as WorldCommand, Material, World};

use crate::plant_threads_worlds::{Snap, big_world, dominant_world, slices_world, snap, tick, trench_world};
use crate::step::with_test_pieces;
use crate::{Face, FaceDir, Flora, Site};

/// How the threaded pieces run: their serial loops, threaded with every chunk floor at one
/// item, or threaded with the real floors.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Serial,
    Floor1,
    Real,
}

fn under<R>(mode: Mode, f: impl FnOnce() -> R) -> R {
    match mode {
        Mode::Serial => with_test_pieces(true, 1, f),
        Mode::Floor1 => with_test_pieces(false, 1, f),
        Mode::Real => f(),
    }
}

const fn at(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

// ======================================================================= whole-step runs

/// What a run does between ticks: save and load the world and the layer after tick
/// `reload`; dig out the voxel at `dig.1` after tick `dig.0`; clone both after tick `clone`
/// and step the clone beside the original from then on.
#[derive(Clone, Copy, Default)]
struct Events {
    reload: Option<u32>,
    dig: Option<(u32, (i64, u32, u32))>,
    clone: Option<u32>,
}

/// A world run `ticks` ticks on `threads` in `mode`: each tick's [`Snap`], the clone's after
/// each of its ticks, and the layer at the end.
fn drive((mut world, mut flora): (World, Flora), planned: bool, threads: usize, mode: Mode, ticks: u32, ev: Events) -> (Flora, Vec<Snap>, Vec<Snap>) {
    let (mut after, mut twin_after) = (Vec::new(), Vec::new());
    under(mode, || {
        let mut twin: Option<(World, Flora)> = None;
        for t in 1..=ticks {
            tick(&mut flora, &mut world, planned, threads);
            after.push(snap(&flora, &world));
            if let Some((tw, tf)) = twin.as_mut() {
                tick(tf, tw, planned, threads);
                twin_after.push(snap(tf, tw));
            }
            if ev.reload == Some(t) {
                world = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&world)).expect("the world loads");
                flora = crate::snapshot::decode_in_world(&crate::snapshot::encode(&flora), &world).expect("the layer loads");
            }
            if let Some((when, (x, y, z))) = ev.dig
                && when == t
            {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Air });
            }
            if ev.clone == Some(t) {
                twin = Some((world.clone(), flora.clone()));
            }
        }
    });
    (flora, after, twin_after)
}

/// `got` equal to `want` after every tick (the twin's from tick `from + 1`).
fn same(label: &str, want: &[Snap], got: &[Snap], from: usize) {
    assert_eq!(got.len() + from, want.len(), "{label}: ticks run");
    for (t, (a, b)) in want[from..].iter().zip(got).enumerate() {
        let t = t + from + 1;
        assert!(a.0 == b.0, "{label}: the plants differ from the serial loops' after tick {t}");
        assert!(a.1 == b.1, "{label}: the world differs from the serial loops' after tick {t}");
        assert!(a.2 == b.2, "{label}: the ledger differs from the serial loops' after tick {t}\n serial {}\n thread {}", a.2, b.2);
    }
}

// ============================================================ the vines' spread: sisters

/// The roots of the vines standing.
fn roots(f: &Flora) -> Vec<Site> {
    f.cover.vines().iter().map(|v| v.root).collect()
}

/// **Two vines planning one sister site root two sisters, as the serial turns do**
/// ([`trench_world`]): A and B both find (12, 2, 5) first; A's turn roots it, so B's plan is
/// stale and B must search again and root at (9, 2, 5); C roots at (15, 2, 5). Worked by hand
/// on the serial reference, at the first spread check; then every threaded arm equal to it
/// tick by tick, the faces flowering and dropping beads over the trench floor both walls'
/// vines share.
#[test]
fn two_vines_planning_one_sister_site_root_two_sisters_as_the_serial_turns_do() {
    let ticks = 40;
    let (reference, want, _) = drive(trench_world(true), false, 1, Mode::Serial, ticks, Events::default());
    // The first tick with a sister: three at once, where the hand says.
    let (mut world, mut flora) = trench_world(true);
    let before = roots(&flora);
    let mut seen = false;
    with_test_pieces(true, 1, || {
        for _ in 0..ticks {
            tick(&mut flora, &mut world, false, 1);
            if flora.ledger.vine_sisters > 0 {
                let new: Vec<Site> = roots(&flora).into_iter().filter(|r| !before.contains(r)).collect();
                assert_eq!(flora.ledger.vine_sisters, 3, "sisters at the first spread check: {new:?}");
                for site in [at(12, 2, 5), at(9, 2, 5), at(15, 2, 5)] {
                    assert!(new.contains(&site), "no sister rooted on {site:?}: {new:?}");
                }
                seen = true;
                break;
            }
        }
    });
    assert!(seen, "fixture: no sister rooted in {ticks} ticks");
    assert!(reference.ledger.crops_set[0] + reference.ledger.crops_set[1] > 0, "fixture: no flower set fruit");
    assert!(reference.ledger.vine_litter > 0.0, "fixture: no vine litter fell");
    for (mode, threads) in [(Mode::Floor1, 2), (Mode::Floor1, 8), (Mode::Floor1, 1), (Mode::Real, 8)] {
        let (_, got, _) = drive(trench_world(true), false, threads, mode, ticks, Events::default());
        same(&format!("trench, {mode:?} at {threads} threads"), &want, &got, 0);
    }
}

/// **Two vines planning one bare face**: A's cover ends at x 12 and C's begins at x 14 on
/// the same wall, so both plan (13, 3, 4) (sisters priced out). A's turn comes first and
/// takes it; C passes it over. Worked by hand on the reference at the first spread; then the
/// threaded arms equal to it.
#[test]
fn a_bare_face_two_vines_plan_goes_to_the_vine_whose_turn_comes_first() {
    let ticks = 12;
    let (_, want, _) = drive(trench_world(false), false, 1, Mode::Serial, ticks, Events::default());
    let (mut world, mut flora) = trench_world(false);
    let ids: Vec<_> = flora.cover.vines().iter().map(|v| v.id).collect();
    let contested = Face::new(13, 3, 4, FaceDir::PosZ);
    with_test_pieces(true, 1, || {
        for _ in 0..ticks {
            tick(&mut flora, &mut world, false, 1);
            if flora.ledger.vine_faces_spread > 0 {
                break;
            }
        }
    });
    let owner = flora.cover.faces().iter().find(|f| f.face == contested).map(|f| f.owner);
    assert_eq!(owner, Some(ids[0]), "the face both vines planned is A's after the first spread");
    for (mode, threads) in [(Mode::Floor1, 2), (Mode::Floor1, 8), (Mode::Real, 8)] {
        let (_, got, _) = drive(trench_world(false), false, threads, mode, ticks, Events::default());
        same(&format!("bare face, {mode:?} at {threads} threads"), &want, &got, 0);
    }
}

// ============================================================== the whole step, at scale

/// The vines' total `drank_m3` after the big world's first plant step at `transpiration`.
fn big_drink(transpiration: f64) -> f64 {
    let (mut world, mut flora) = big_world();
    flora.config.latticevine.transpiration_m3_per_s = transpiration;
    with_test_pieces(true, 1, || {
        while flora.cover.vines().iter().all(|v| v.drank_m3 == 0.0) && flora.tick < 8 {
            tick(&mut flora, &mut world, false, 1);
        }
    });
    flora.cover.vines().iter().map(|v| v.drank_m3).sum()
}

/// **Past every real chunk floor, the threaded step is the serial loops' step**
/// ([`big_world`]): chained and overlapped, the real floors at 1, 2 and 8 threads and the
/// floor of one at 8, against the serial reference after every tick. The vines ask more than
/// the soil holds: doubling their transpiration does not come near doubling what they drink
/// (a supply-bound drink), so the settle's shares decide every credit.
#[test]
fn past_every_real_chunk_floor_the_threaded_step_is_the_serial_loops_step() {
    let (one, two) = (big_drink(50.0), big_drink(100.0));
    assert!(one > 0.0 && two < 1.5 * one, "fixture: the vines' drink is not bound by the water: {one} then {two} at twice the transpiration");
    let ticks = 12;
    for planned in [false, true] {
        let label = if planned { "overlapped" } else { "chained" };
        let (reference, want, _) = drive(big_world(), planned, 1, Mode::Serial, ticks, Events::default());
        let l = &reference.ledger;
        assert!(l.vine_faces_spread > 0, "{label}: fixture: no vine spread");
        assert!(l.vine_faces_contested > 0, "{label}: fixture: no face contested");
        assert!(reference.cover.faces().len() >= 2 * 512, "{label}: fixture: the faces fell under two chunks");
        for (mode, threads) in [(Mode::Real, 8), (Mode::Real, 2), (Mode::Real, 1), (Mode::Floor1, 8)] {
            let (_, got, _) = drive(big_world(), planned, threads, mode, ticks, Events::default());
            same(&format!("big world {label}, {mode:?} at {threads} threads"), &want, &got, 0);
        }
    }
}

/// **One vine owning nearly every face, and a vine dug out between slices**
/// ([`dominant_world`]): the faces' runs are one vine and some empty; the poor vines starve,
/// and Q loses its root to a dig in the middle of a clock and dies whole on its slice's step.
/// Whole and in four slices, chained and overlapped, against the serial reference.
#[test]
fn one_vine_owning_nearly_every_face_and_a_vine_dug_out_mid_clock() {
    let ev = Events { dig: Some((11, (10, 2, 5))), ..Events::default() };
    for slices in [1, 4] {
        for planned in [false, true] {
            let label = format!("{slices} slices, {}", if planned { "overlapped" } else { "chained" });
            let (reference, want, _) = drive(dominant_world(slices), planned, 1, Mode::Serial, 32, ev);
            assert!(reference.ledger.vine_deaths >= 1, "{label}: fixture: no vine died");
            assert!(!roots(&reference).contains(&at(10, 2, 5)), "{label}: fixture: the dug vine stands");
            for (mode, threads) in [(Mode::Floor1, 2), (Mode::Floor1, 8)] {
                let (_, got, _) = drive(dominant_world(slices), planned, threads, mode, 32, ev);
                same(&format!("dominant {label}, {mode:?} at {threads} threads"), &want, &got, 0);
            }
        }
    }
}

/// **Slices 40 and 4, with a save and load between slices, a root dug out and a clone
/// stepped beside its original** ([`slices_world`], `E = 40`): the threaded runs, and the
/// clone from the tick it was taken, equal to the serial loops' run with the same reload and
/// dig, after every tick, chained and overlapped.
#[test]
fn sliced_stepping_with_a_reload_a_dig_and_a_clone_is_the_serial_loops_stepping() {
    let ev = Events { reload: Some(70), dig: Some((95, (4, 2, 9))), clone: Some(120) };
    let ticks = 160;
    for slices in [40, 4] {
        for planned in [false, true] {
            let label = format!("{slices} slices, {}", if planned { "overlapped" } else { "chained" });
            let (reference, want, _) = drive(slices_world(slices), planned, 1, Mode::Serial, ticks, Events { clone: None, ..ev });
            let l = &reference.ledger;
            assert!(l.establishments > 0, "{label}: fixture: no birth");
            assert!(l.vine_deaths > 0, "{label}: fixture: no vine died");
            assert!(l.vine_faces_spread > 0, "{label}: fixture: no vine spread");
            assert!(l.crops_set[0] + l.crops_set[1] > 0, "{label}: fixture: no flower set fruit");
            let arms: &[(Mode, usize)] = if slices == 40 { &[(Mode::Floor1, 8), (Mode::Floor1, 2), (Mode::Floor1, 1)] } else { &[(Mode::Floor1, 8), (Mode::Floor1, 2)] };
            for &(mode, threads) in arms {
                let (_, got, twin) = drive(slices_world(slices), planned, threads, mode, ticks, ev);
                let arm = format!("slices {label}, {mode:?} at {threads} threads");
                same(&arm, &want, &got, 0);
                same(&format!("{arm}, the clone"), &want, &twin, 120);
            }
        }
    }
}
