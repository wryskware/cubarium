//! **SMALLS live config (independent pass): the animals' held beacons under a running fauna
//! step.** The requirement: after `scent.nectar_full` changes on a running world the beacons
//! are rebuilt before any animal reads them, a read in the same plant tick as the change and
//! the parallel frozen-view path included; and the fix must not rebuild when nothing changed.
//!
//! Observed through the fauna step itself (not a direct `refresh_clocked` call), on the spread
//! plant scene with flyers that read the beacons, at one and at three threads. The beacons'
//! own read counters (`listed + whole + full`: every refresh that did not return early counts
//! one of them) are the observation of "a rebuild".

use super::*;
use crate::{Command, FaunaConfig, Founder, StartingStores};

/// Every refresh that did work: a listed read, a whole live read or a full build.
fn reads(b: &Beacons) -> u64 {
    b.listed + b.whole + b.full
}

/// Bellwings along the plain in front of the wall, on their heuristic.
fn flyers(world: &World) -> crate::Fauna {
    let mut fauna = crate::Fauna::new(FaunaConfig::default());
    let teachers = fauna.config.teachers;
    for k in 0..6u32 {
        let (x, z) = (4 + 3 * k, (k * 5 + 2) % D);
        if fauna.apply(world, Command::IntroduceFounder { x: i64::from(x), z, founder: Founder::Bellwing, stores: StartingStores::HUNGRY, heading_rad: 0.0 }) {
            let id = fauna.animals().last().unwrap().id;
            fauna.set_controller(id, crate::heuristic(Founder::Bellwing, teachers));
        }
    }
    assert!(fauna.animals().len() >= 4, "fixture: the flyers stand ({})", fauna.animals().len());
    fauna
}

/// **An unchanged config reads the beacons at most once per read stamp; a changed
/// `nectar_full` in the same plant tick rebuilds them exactly once, to the new numbers.**
/// Phase 1 (60 ticks, the plants stepping, config untouched): the refreshes that did work are
/// at most the distinct (plant tick, terrain, crowns) stamps the steps saw, so a no-op check
/// that misses (a fix that rebuilds whenever it is asked) fails here; at least one read
/// happened (non-vacuous). Phase 2: `nectar_full` quadrupled, then four fauna steps with the
/// world stepping and the plants NOT stepping (the plant tick and every stamp held, asserted):
/// the first step does exactly one refresh (none = the stale cache of the defect) and the list
/// it read is, bit for bit, a fresh build under the new value from the plants as that step
/// read them, and differs from one under the old (non-vacuous); the next three do none (a
/// rebuild per read fails). At three threads the flyers decide on the frozen view.
#[test]
fn the_fauna_step_rebuilds_the_beacons_once_for_a_nectar_change_and_never_for_no_change() {
    for threads in [1usize, 3] {
        let (mut world, mut flora, faces, flowering, glowcaps) = spread_scene(21, 4);
        let mut fauna = flyers(&world);
        let mut rng = Rng(21);
        let start = reads(&fauna.beacons);
        let mut stamps = std::collections::BTreeSet::new();
        for tick in 0..60 {
            if tick % 3 == 0 {
                withdraw(&mut rng, &mut flora, &faces, &flowering, &glowcaps);
            }
            world.step();
            flora.step_clocked(&mut world, 1);
            stamps.insert(Beacons::read_stamp(&world.view(), &flora.view()));
            fauna.step_with(&world, &mut flora, threads);
            stamps.insert(Beacons::read_stamp(&world.view(), &flora.view()));
        }
        let worked = reads(&fauna.beacons) - start;
        assert!(worked >= 1, "{threads} threads: non-vacuous: the flyers read the beacons");
        assert!(
            worked <= stamps.len() as u64,
            "{threads} threads: {worked} refreshes did work over {} distinct read stamps under an unchanged config",
            stamps.len()
        );

        let old = fauna.config.scent.nectar_full;
        let new = old * 4.0;
        fauna.config_mut().scent.nectar_full = new;
        let held = Beacons::read_stamp(&world.view(), &flora.view());
        let before = reads(&fauna.beacons);
        world.step();
        // The plants as the step's reads see them (the flyers' sips land after their reads).
        let at_read = flora.clone();
        fauna.step_with(&world, &mut flora, threads);
        assert_eq!(reads(&fauna.beacons) - before, 1, "{threads} threads: refreshes that did work in the first step after the change");
        {
            let (view, fv) = (world.view(), at_read.view());
            let fresh = |nf: f64| {
                let mut b = Beacons::default();
                b.refresh_clocked(&view, &fv, nf, true);
                b.list.iter().map(bits).collect::<Vec<_>>()
            };
            let got = fauna.beacons.list.iter().map(bits).collect::<Vec<_>>();
            assert!(got == fresh(new), "{threads} threads: the beacons read after the change are not a fresh build under the new nectar_full");
            assert!(fresh(new) != fresh(old), "non-vacuous: the new nectar_full builds other beacons");
        }
        for t in 0..3 {
            world.step();
            fauna.step_with(&world, &mut flora, threads);
            assert_eq!(Beacons::read_stamp(&world.view(), &flora.view()), held, "fixture: {threads} threads, step {t}: the plant tick holds");
        }
        assert_eq!(reads(&fauna.beacons) - before, 1, "{threads} threads: refreshes that did work after one nectar_full change in one plant tick");
    }
}
