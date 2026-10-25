//! **PATH-S6 in the hunt** (design/pathfinding-plan-2026-10-18.md §9 S6): the lanternjaw's
//! flower-ambush goal and the catch foray's goal read the field's nodes off the columns about
//! the flower (the target) instead of scanning the field. Tested apart from the
//! implementation: a block of rock to the ceiling sits on the flower (target), so its nearest
//! field node lies some columns off; the radius (the strike's reach) is set to exactly that
//! node's distance, worked out here by a scan of the field (the old pick's candidates). At
//! that radius the goal is found and is the old pick's node; a hair under it there is none.
//! Placed on the ring's seam and on a depth edge.

use super::*;
use crate::light::{Beacon, BeaconKind};
use crate::{Activity, Command, FaunaConfig, Pose, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig};

const V: f64 = 0.25;
const W: u32 = 70;
const D: u32 = 16;
const H: u32 = 12;
const SURFACE_Y: u32 = 3;

/// The plain with rock to the ceiling over columns `xs` (round the ring) × rows `zs`.
fn world(xs: &[u32], zs: std::ops::RangeInclusive<u32>) -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: V,
        seed: 6769,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            let top = if xs.contains(&x) && zs.contains(&z) { H - 1 } else { SURFACE_Y };
            for y in 1..=top {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: if y > SURFACE_Y { Material::Rock } else { Material::Soil } });
            }
        }
    }
    world
}

/// The two places: the flower (target) on the seam between rows 7 and 8 under a block over
/// columns 69, 0, 1, 2 (its nearest nodes west, across the seam), and on the depth edge
/// z = 0 under a block over columns 20..24, rows 0..3.
fn places() -> Vec<(Vec<u32>, std::ops::RangeInclusive<u32>, (f64, f64), &'static str)> {
    vec![(vec![W - 1, 0, 1, 2], 6..=9, (0.0, 2.0), "seam"), (vec![20, 21, 22, 23], 0..=2, (21.0 * V + 0.3 * V, 0.0), "depth edge")]
}

fn put(fauna: &mut Fauna, id: u64, col: u32, row: u32) {
    let mut a = fauna.body_mut(id);
    a.site = Site { x: col, y: SURFACE_Y, z: row };
    a.pose.x = (f64::from(col) + 0.5) * V;
    a.pose.z = (f64::from(row) + 0.5) * V;
    a.pose.y_m = crate::surface_m(SURFACE_Y, V);
}

/// Within `radius` of `p` by the field's own metric: the old pick's candidates' distances.
fn dist(g: &RouteGraph, p: (f64, f64), j: usize) -> f64 {
    let (x, z) = g.centre(j);
    let (dx, dz) = crate::pose::wrapped_delta(x, z, p.0, p.1, cubarium_voxel::WrapM::ring(f64::from(W) * V, f64::INFINITY));
    dx.hypot(dz)
}

/// The largest float under positive `d`.
fn under(d: f64) -> f64 {
    f64::from_bits(d.to_bits() - 1)
}

/// Bugs caught: the column read about the flower missing the field node exactly
/// `flower_ambush_m` away (no half column spare), clamping at the seam instead of wrapping,
/// or clipping a depth edge short: the ambush finds no goal, or another one.
#[test]
fn the_ambush_goal_exactly_at_the_radius_is_found_on_the_seam_and_a_depth_edge() {
    for (xs, zs, flower, what) in places() {
        let world = world(&xs, zs);
        let flora = Flora::new(FloraConfig::default());
        let mut c = FaunaConfig::default();
        c.founders[Founder::Lanternjaw.index()].active = Activity::Always;
        c.founders[Founder::Bellwing.index()].senses.light_m = 8.0;
        c.hunt.cue_scan_m = 8.0;
        let mut fauna = Fauna::new(c);
        fauna.set_births_enabled(false);
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: 12, z: 8, founder: Founder::Lanternjaw, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
        let id = fauna.animals().last().unwrap().id;
        put(&mut fauna, id, 12, 8);
        let y_m = crate::surface_m(SURFACE_Y, V);
        let beacon = Beacon { kind: BeaconKind::Flower, x: flower.0, z: flower.1, y_m, sky: 1.0, power: 1.0, moving: false, body: 0 };
        fauna.beacons.fixed(&world.view(), &flora.view(), vec![beacon]);
        let i = fauna.animals().iter().position(|a| a.id == id).unwrap();
        let view = world.view();
        let r = fauna.lane(|cx| route_from(cx, i, &view)).expect("a route field");
        // The old pick's candidates: every field node on the flower's light (all of them here).
        let (dstar, _, _, want) = r
            .field
            .keys()
            .map(|&j| (dist(&r.graph, flower, j), r.field[&j], r.graph.node_key(j), j))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)))
            .expect("a field");
        assert!(dstar > V, "{what}: fixture: the nearest node off the flower's column ({dstar} m)");
        if what == "seam" {
            assert!(r.graph.faces[want].x > W / 2, "{what}: fixture: the nearest node across the seam ({:?})", r.graph.faces[want]);
        }
        let a = fauna.animals()[i];
        let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, flower.0, flower.1, cubarium_voxel::WrapM::ring(f64::from(W) * V, f64::INFINITY));
        assert!(dx.hypot(dz) > 4.0 * dstar, "fixture: the lanternjaw is not beside the flower");
        for (radius, found) in [(dstar, true), (under(dstar), false)] {
            let mut f = fauna.clone();
            f.config_mut().founders[Founder::Lanternjaw.index()].flower_ambush_m = radius;
            let got = f.lane(|cx| flower_ambush(cx, i, &view));
            if found {
                assert!(got.is_some_and(|act| act.forward != 0.0 || act.turn != 0.0), "{what}: radius {radius}: a travel toward the goal");
                assert_eq!(f.animals()[i].hunt.mode, HuntMode::Travel, "{what}");
                assert_eq!(f.animals()[i].hunt.patch, r.graph.centre(want), "{what}: the goal is the old pick's node {:?}", r.graph.faces[want]);
            } else {
                assert_eq!(got, None, "{what}: radius {radius} under the nearest node: no goal");
            }
        }
    }
}

/// Bugs caught: the column read about the target missing the field node the strike's reach
/// away (to a few ulps: the reach is a product the case cannot always land exactly) (no half column spare), clamping at the seam, or clipping a depth edge: the
/// foray finds no goal.
#[test]
fn the_catch_goal_exactly_at_the_strike_reach_is_found_on_the_seam_and_a_depth_edge() {
    const SP: Founder = Founder::Seedporter;
    const BW: Founder = Founder::Bellwing;
    for (xs, zs, target, what) in places() {
        let world = world(&xs, zs);
        let flora = Flora::new(FloraConfig::default());
        let mut c = FaunaConfig::default();
        c.founders[SP.index()].active = Activity::Always;
        c.founders[SP.index()].catch_foray_m = 5.0;
        c.founders[SP.index()].catch_foray_min = 2.0;
        c.founders[SP.index()].catch_foray_s = 1.0;
        let mut fauna = Fauna::new(c);
        fauna.set_births_enabled(false);
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: 12, z: 8, founder: SP, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
        let sp = fauna.animals().last().unwrap().id;
        put(&mut fauna, sp, 12, 8);
        fauna.try_body_mut(sp).unwrap().eating = true;
        fauna.tick = 10;
        let y_m = crate::surface_m(SURFACE_Y, V);
        let mut tracks = Vec::new();
        for _ in 0..2 {
            // The body itself in open air elsewhere (the block fills the target's column); the
            // foray reads where it was sensed.
            assert!(fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x: 10.0, z: 2.0, heading_rad: 0.0, y_m }, founder: BW, stores: StartingStores::FULL }));
            let bw = fauna.animals().last().unwrap().id;
            tracks.push(crate::Track { known: true, id: bw, lineage: BW.index() as u8, modes: crate::perception::SIGHT, x: target.0, z: target.1, y_m, tick: fauna.tick, ..Default::default() });
        }
        fauna.side_mut(|s| {
            let p = s.percepts.entry(sp).or_default();
            p.n = tracks.len() as u8;
            p.tracks[..tracks.len()].copy_from_slice(&tracks);
        });
        let i = fauna.animals().iter().position(|a| a.id == sp).unwrap();
        let view = world.view();
        let r = fauna.lane(|cx| route_from(cx, i, &view)).expect("a route field");
        // Every field node is on the floor, level with the target (dy = 0).
        let dstar = r.field.keys().map(|&j| dist(&r.graph, target, j)).fold(f64::INFINITY, f64::min);
        assert!(dstar > V && dstar < 5.0, "{what}: fixture: the nearest node off the target's column ({dstar} m)");
        let phys = *fauna.config.founder(SP);
        let len = phys.body_at(fauna.animals()[i].body).length_m;
        // The reach `(jaw + strike) × length` set to the least value the product reaches at
        // or over `dstar` (the node exactly at the reach, to a few ulps), and the greatest
        // under it.
        let reaches: Vec<(f64, f64)> = (-16i64..=16)
            .map(|k| {
                let f = f64::from_bits(((dstar / len).to_bits() as i64 + k) as u64);
                (f, (0.0 + f) * len)
            })
            .collect();
        let at_or_over = *reaches.iter().filter(|(_, r)| *r >= dstar).min_by(|a, b| a.1.total_cmp(&b.1)).expect("a reach at or over");
        let below = *reaches.iter().filter(|(_, r)| *r < dstar).max_by(|a, b| a.1.total_cmp(&b.1)).expect("a reach under");
        assert!(at_or_over.1 - dstar <= 1e-12 * dstar && dstar - below.1 <= 1e-12 * dstar, "{what}: fixture: reaches {at_or_over:?} {below:?} about {dstar}");
        for ((frac, _), found) in [(at_or_over, true), (below, false)] {
            let mut f = fauna.clone();
            let h = f.config_mut().founders[SP.index()].hunter.as_mut().expect("a hunter");
            h.jaw_forward_length_fraction = 0.0;
            h.strike_reach_length_fraction = frac;
            let reach = (h.jaw_forward_length_fraction + h.strike_reach_length_fraction) * len;
            let fv = flora.view();
            let got = f.lane(|cx| catch_foray(cx, i, &view, &fv));
            if found {
                assert!(got.is_some(), "{what}: reach {reach}: a foray toward the node exactly at it");
                assert_eq!(f.animals()[i].hunt.mode, HuntMode::Travel);
                assert_eq!(f.animals()[i].hunt.patch, target);
            } else {
                assert_eq!(got, None, "{what}: reach {reach} under the nearest node: no goal");
            }
        }
    }
}
