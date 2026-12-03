//! **PATROL-FROZEN, independent tests** (SIM-SCOPE A-3).
//!
//! The law: for any world, the saved state after N ticks is bit-identical whether each due
//! lanternjaw's patrol is decided on the frozen view in the parallel pass or through the live
//! layer in the serial lane (the old path), and at every thread count. The reference is the
//! old path itself, forced by the test switch `patrol_switch::LIVE` (the decision goes through
//! `Own::with_live`, bails, and the serial lane decides it after every other body's writes),
//! never the frozen path's own output.
//!
//! The worlds are small and every event is explicit: several lanternjaws competing for one
//! carcass, one litter patch and one prey; two on one column (the lure's face sky asked twice
//! in one tick); a carcass that appears, and one moved, over five ticks in a row (so one lands
//! on a decision tick: the cadence is five ticks); rocks laid on the patches over five ticks; a
//! save and load; a world rebuilt (a new terrain identity, every route cache stale) and a world
//! cloned; the face-sky cache cleared mid-run. By night (lures lit, the face sky read) and by
//! day, and with a Veilhound pack beside them (`tactics::patrol_engages` is shared).
//!
//! `patrol_switch` is process-global: run under nextest (one test per process).

use std::sync::atomic::Ordering;

use super::patrol_switch::{BAILED_IN_PATROL, FROZEN_KEPT, LIVE};
use crate::step::predation_fixture::*;
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, HuntConfig, HuntMode, PackMember, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};

const LJ: Founder = Founder::Lanternjaw;
const VH: Founder = Founder::Chorister;
const TICKS: u64 = 60;

fn config(veilhounds: bool) -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    // Explicit: the patrol on, no exploring draw, the route rule on, the meal first.
    c.hunt = HuntConfig { patrol: true, patrol_explore: 0.0, reachable_only: true, meal_first: true, ..HuntConfig::default() };
    if veilhounds {
        let mut p = c.founders[VH.index()].pack.expect("the Veilhound is a pack lineage");
        p.tactics.enabled = true;
        p.pack_size = 2;
        c.founders[VH.index()].pack = Some(p);
    }
    c
}

fn site(x_m: f64, z_m: f64) -> Site {
    Site { x: (x_m / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z_m / VOXEL_M).floor() as u32 }
}

fn litter_at(flora: &mut Flora, x_m: f64, z_m: f64) {
    let s = site(x_m, z_m);
    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert!(flora.deposit(
            Site { x: s.x + dx, y: SURFACE_Y, z: s.z + dz },
            Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.02, energy: 2.0 },
        ));
    }
}

fn carcass_at(fauna: &mut Fauna, s: Site) {
    // REMAINS: a dead body lying there, as a death leaves it.
    fauna.lay_remains(s, Founder::Blind, 0.5, 0.0, VOXEL_M).expect("a body is laid");
}

fn heuristic(fauna: &mut Fauna, id: u64, founder: Founder) {
    let teachers = fauna.config.teachers;
    fauna.controllers.set(id, crate::controller::heuristic(founder, teachers));
}

fn hunter_at(fauna: &mut Fauna, world: &World, x: f64, z: f64, heading: f64, stores: StartingStores) -> u64 {
    let id = introduce(fauna, world, LJ, stores);
    place(fauna, id, x, z, heading);
    heuristic(fauna, id, LJ);
    id
}

/// The world each arm starts from, built afresh for each (no state shared between arms).
fn build(hour: f64, veilhounds: bool) -> (World, Flora, Fauna) {
    let world = at_hour(hour, 71);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(veilhounds));
    litter_at(&mut flora, 1.5, LANE_Z);
    litter_at(&mut flora, 9.5, LANE_Z);
    // One carcass between two hungry hunters facing it from either side.
    carcass_at(&mut fauna, site(6.0, LANE_Z));
    let young = StartingStores { body: 0.6, reserve: 0.6 };
    hunter_at(&mut fauna, &world, 5.0, LANE_Z, EAST, HUNTING);
    hunter_at(&mut fauna, &world, 7.0, LANE_Z, WEST, HUNTING);
    // Two on one column: the same patch to choose, the same face sky to ask.
    hunter_at(&mut fauna, &world, 10.6, 2.2, WEST, HUNTING);
    hunter_at(&mut fauna, &world, 10.6, 2.2, WEST, HUNTING);
    // Two young hunters with one small prey between them, in sight of both.
    hunter_at(&mut fauna, &world, 3.2, 0.8, WEST, young);
    hunter_at(&mut fauna, &world, 1.0, 0.8, EAST, young);
    let prey = introduce(&mut fauna, &world, Founder::Browser, StartingStores { body: 0.2, reserve: 1.0 });
    place(&mut fauna, prey, 2.1, 1.0, WEST);
    drive(&mut fauna, prey, 0.3, false);
    let blind = introduce(&mut fauna, &world, Founder::Blind, StartingStores { body: 0.3, reserve: 1.0 });
    place(&mut fauna, blind, 8.5, 2.0, EAST);
    drive(&mut fauna, blind, 0.5, false);
    if veilhounds {
        assert!(fauna.apply(&world, Command::FoundPack { den: site(4.0, 2.4), founder: VH, stores: StartingStores { body: 1.0, reserve: 0.1 }, heading_rad: EAST }), "fixture: the pack is founded");
        let ids: Vec<u64> = fauna.animals().iter().filter(|a| a.founder == Some(VH)).map(|a| a.id).collect();
        assert!(!ids.is_empty(), "fixture: the pack has members");
        for id in ids {
            heuristic(&mut fauna, id, VH);
            assert!(animal(&fauna, id).pack.is_some_and(|m: PackMember| !m.pup), "fixture: an adult member");
        }
    }
    (world, flora, fauna)
}

/// What one tick leaves: the saved bytes and the ledger (its floats by their bits).
#[derive(PartialEq)]
struct Tick {
    save: Vec<u8>,
    ledger: String,
}

fn ledger_bits(fauna: &Fauna) -> String {
    let l = &fauna.ledger;
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    format!("{:?} enc{:?} dec{:?}", l, bits(&l.hunt_encounter_s_by_prey), bits(&l.hunt_declined_s_by_prey))
}

struct Run {
    ticks: Vec<Tick>,
    kept: u64,
    bailed: u64,
    /// The most faces the face-sky cache held after any tick.
    sky_faces: usize,
    end: Fauna,
}

/// One arm: `TICKS` ticks at `threads`, the old path when `live`, with the same events.
fn run(hour: f64, veilhounds: bool, threads: usize, live: bool) -> Run {
    let (mut world, mut flora, mut fauna) = build(hour, veilhounds);
    LIVE.store(live, Ordering::SeqCst);
    let (kept0, bailed0) = (FROZEN_KEPT.load(Ordering::SeqCst), BAILED_IN_PATROL.load(Ordering::SeqCst));
    let mut ticks = Vec::new();
    let mut sky_faces = 0;
    for t in 0..TICKS {
        match t {
            // A carcass appears, a new face each tick for five ticks (one is a decision tick).
            10..=14 => carcass_at(&mut fauna, site(9.0 + 0.25 * (t - 10) as f64, 2.4)),
            // The first carcass moved back and forth (gone from where the last list had it).
            20..=24 => {
                let (a, b) = (site(6.0, LANE_Z), site(6.0, 2.6));
                let (from, to) = if t % 2 == 0 { (a, b) } else { (b, a) };
                // REMAINS: the body is dragged: its record lies on the other face.
                fauna.lane(|cx| {
                    let r = cx.remains.iter_mut().find(|r| r.site == from).unwrap_or_else(|| panic!("fixture: the carcass moved at tick {t}"));
                    r.site = to;
                    r.faces = vec![to];
                    r.pose = crate::Pose { heading_rad: r.pose.heading_rad, ..crate::Pose::at_site(to, VOXEL_M) };
                });
            }
            // Rocks on the far patch's columns, one a tick: the terrain changes under the
            // route graph and the face sky the tick the hunters decide.
            30..=34 => {
                let x = (9.0 / VOXEL_M) as i64 + (t - 30) as i64;
                world.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y + 1, z: (LANE_Z / VOXEL_M) as u32, material: Material::Rock });
            }
            // A save and load.
            38 => fauna = Fauna::load(&fauna.save()).expect("fixture: the save loads"),
            // The world rebuilt as it stands (a new terrain identity: the caches are stale).
            42 => {
                let mut fresh = at_hour(hour, 71);
                for k in 0..5i64 {
                    fresh.apply(WorldCommand::SetMaterial { x: (9.0 / VOXEL_M) as i64 + k, y: SURFACE_Y + 1, z: (LANE_Z / VOXEL_M) as u32, material: Material::Rock });
                }
                world = fresh;
            }
            // A world clone, and the face-sky cache cleared.
            47 => {
                world = world.clone();
                fauna.core_mut().face_sky = (None, Default::default());
            }
            _ => {}
        }
        fauna.step_with(&world, &mut flora, threads);
        sky_faces = sky_faces.max(fauna.face_sky.1.len());
        ticks.push(Tick { save: fauna.save(), ledger: ledger_bits(&fauna) });
    }
    LIVE.store(false, Ordering::SeqCst);
    Run {
        ticks,
        kept: FROZEN_KEPT.load(Ordering::SeqCst) - kept0,
        bailed: BAILED_IN_PATROL.load(Ordering::SeqCst) - bailed0,
        sky_faces,
        end: fauna,
    }
}

fn first_difference(a: &Run, b: &Run) -> Option<(usize, &'static str)> {
    a.ticks.iter().zip(&b.ticks).enumerate().find_map(|(t, (x, y))| {
        if x.ledger != y.ledger {
            Some((t, "ledger"))
        } else if x.save != y.save {
            Some((t, "saved state"))
        } else {
            None
        }
    })
}

/// The law on one scene: the old serial path at one thread is the reference; the frozen path
/// at 1, 2 and 8 threads equals it tick by tick, decides every patrol on the frozen view
/// (none kept by the reference, none bailed inside the patrol by the frozen arms).
fn law(hour: f64, veilhounds: bool) -> Run {
    let serial = run(hour, veilhounds, 1, true);
    assert_eq!(serial.kept, 0, "the reference arm decided a patrol on the frozen view (the switch does not force the old path)");
    let l = &serial.end.ledger;
    assert!(l.hunt_chosen > 0, "fixture: a patch was chosen");
    assert!(l.hunt_travel_samples > 0, "fixture: a hunter walked to a patch");
    assert!(l.hunt_engaged_samples > 0, "fixture: a hunter engaged prey");
    assert!(l.hunt_meal_eat_samples + l.hunt_meal_walk_samples > 0, "fixture: a hunter went for the carcass");
    for threads in [1, 2, 8] {
        let frozen = run(hour, veilhounds, threads, false);
        assert!(frozen.kept > 0, "{threads} threads: no patrol was decided on the frozen view");
        assert_eq!(frozen.bailed, 0, "{threads} threads: a patrol bailed to the serial lane in a warmed stage");
        if let Some((t, what)) = first_difference(&serial, &frozen) {
            panic!("hour {hour}, Veilhounds {veilhounds}, {threads} threads: the {what} differs from the serial path's after tick {t}");
        }
    }
    serial
}

/// By night: lures lit, so the lure's face sky is read (and cached by claim on the frozen
/// view: the frozen arm's cache must hold faces at the end, or the branch never ran).
#[test]
fn patrols_decided_on_the_frozen_view_leave_the_serial_paths_world_by_night() {
    law(0.0, false);
    let frozen = run(0.0, false, 2, false);
    assert!(frozen.sky_faces > 0, "fixture: the lure's face sky was read on the frozen view");
}

/// By day: the lure dark, the daylight branches.
#[test]
fn patrols_decided_on_the_frozen_view_leave_the_serial_paths_world_by_day() {
    law(12.0, false);
}

/// With a Veilhound pack hunting beside the lanternjaws (its patrol shares `hunt::steer` and
/// `patrol_engages`, and its pack tactic still runs in the serial lane): the same law, and the
/// hounds' own patrol ran (their hunt memory left idle at some point is the patrol's write).
#[test]
fn a_veilhound_pack_beside_frozen_patrols_decides_as_on_the_serial_path() {
    let serial = law(12.0, true);
    let hounds: Vec<_> = serial.end.animals().iter().filter(|a| a.founder == Some(VH)).collect();
    assert!(!hounds.is_empty(), "fixture: hounds alive at the end");
    assert!(
        serial.end.ledger.hunt_chosen > 0 && hounds.iter().any(|a| a.hunt.mode != HuntMode::Idle || a.hunt.samples > 0 || a.hunt.patch != (0.0, 0.0)),
        "fixture: a hound patrolled (its hunt memory is untouched)"
    );
}
