//! **VH-ISLE**: a body cut off from its route graph gets back on. The probe case: run
//! 1028-115028 s2, hound 187 walked three layers down along the world's depth edge onto a
//! node with no neighbours (419, 47, 94) and never walked back up; by m411 it was starving
//! there, every walk refused.
//!
//! The scene is that ground: the solid tops of columns x 405..=436, z 80..=95 of the s2 m391
//! save (one solid run per column there, from the floor up), a world 32 columns round and 16
//! deep, so the pocket is at (14, 47, 14) with the depth edge two columns on, as it was. The
//! fixture checks what makes it the case (a node of its own, an island, cornered); every
//! bound comes from the config (the drop wait, the controller period, the cruise, the yaw
//! cap). No default, ratio or verdict is asserted.
//!
//! A child of `step` beside the predation files, sharing their fixture.

use super::glider::OffGraph;
use super::off_graph_exit;
use super::predation_fixture::{animal, animal_mut, drive, hunting_config, introduce};
use crate::controller::{Actions, Controller, Layer, Response};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, MobilityMode, RouteGraph, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, TICK_HZ, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use std::f64::consts::PI;

const V: f64 = 0.125;
const CH: Founder = Founder::Chorister;
/// Starving: the emergency latch's reserve (VH-BOLD's).
const STARVING: StartingStores = StartingStores { body: 1.0, reserve: 0.02 };

/// The solid tops, `TOPS[z][x]`: s2 m391's columns x 405..=436, z 80..=95.
const TOPS: [[u32; 32]; 16] = [
    [44, 43, 43, 43, 37, 36, 35, 34, 34, 33, 32, 31, 31, 30, 30, 29, 28, 28, 28, 27, 27, 27, 27, 26, 26, 27, 28, 29, 35, 35, 35, 35],
    [44, 43, 43, 43, 38, 37, 36, 35, 34, 33, 33, 32, 31, 31, 30, 29, 29, 29, 29, 28, 28, 28, 27, 27, 27, 28, 35, 35, 40, 40, 40, 40],
    [50, 50, 49, 48, 45, 37, 36, 36, 35, 34, 33, 32, 32, 31, 30, 30, 29, 29, 29, 28, 28, 28, 28, 28, 28, 37, 41, 41, 42, 42, 42, 42],
    [51, 51, 50, 48, 45, 38, 37, 36, 36, 35, 34, 33, 32, 32, 31, 30, 30, 30, 29, 29, 29, 29, 29, 29, 38, 42, 43, 43, 43, 43, 43, 43],
    [52, 51, 50, 48, 45, 39, 38, 37, 36, 36, 35, 34, 33, 32, 32, 31, 30, 30, 30, 30, 30, 30, 30, 40, 42, 43, 44, 44, 44, 44, 44, 44],
    [52, 51, 51, 49, 47, 43, 39, 38, 37, 36, 35, 35, 34, 33, 32, 32, 31, 31, 31, 31, 31, 31, 31, 40, 42, 43, 44, 44, 45, 45, 45, 45],
    [53, 52, 51, 50, 48, 44, 40, 39, 38, 37, 36, 35, 35, 34, 33, 32, 32, 31, 31, 31, 31, 32, 39, 42, 44, 44, 45, 45, 46, 46, 46, 46],
    [53, 52, 51, 50, 48, 45, 41, 41, 41, 38, 36, 35, 35, 34, 33, 33, 32, 32, 32, 32, 32, 33, 39, 42, 44, 44, 45, 46, 47, 47, 47, 47],
    [53, 52, 51, 50, 48, 46, 46, 47, 48, 48, 44, 36, 35, 35, 34, 34, 33, 33, 33, 33, 33, 34, 39, 42, 44, 44, 45, 46, 47, 48, 57, 57],
    [54, 54, 53, 53, 52, 51, 51, 52, 53, 53, 52, 49, 36, 35, 35, 34, 34, 34, 34, 34, 34, 40, 43, 44, 44, 45, 46, 47, 48, 58, 63, 63],
    [55, 55, 55, 55, 54, 54, 54, 54, 54, 54, 53, 51, 44, 36, 36, 35, 34, 34, 34, 35, 35, 40, 43, 44, 45, 46, 47, 47, 62, 64, 65, 65],
    [56, 56, 56, 55, 55, 55, 55, 55, 55, 54, 53, 52, 49, 44, 36, 36, 35, 35, 35, 36, 42, 43, 44, 45, 46, 47, 47, 58, 64, 65, 66, 66],
    [57, 57, 56, 56, 56, 56, 56, 56, 55, 55, 54, 53, 51, 47, 41, 37, 36, 36, 36, 37, 42, 43, 45, 45, 46, 47, 50, 58, 64, 65, 66, 67],
    [58, 57, 57, 57, 57, 57, 57, 56, 56, 55, 54, 53, 52, 49, 44, 38, 37, 37, 37, 43, 44, 45, 45, 46, 47, 48, 58, 64, 66, 66, 67, 67],
    [59, 58, 58, 58, 58, 58, 57, 57, 56, 55, 55, 54, 52, 50, 47, 43, 38, 38, 38, 43, 44, 45, 46, 47, 48, 49, 58, 64, 66, 67, 67, 68],
    [59, 59, 59, 59, 59, 58, 58, 57, 56, 56, 55, 54, 53, 51, 49, 45, 41, 39, 39, 43, 44, 45, 46, 47, 48, 49, 58, 64, 66, 67, 67, 68],
];

/// Hound 187's face.
const POCKET: Site = Site { x: 14, y: 47, z: 14 };

// ------------------------------------------------------------------ fixtures

fn ground() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 32,
        height: 80,
        depth: 16,
        voxel_m: V,
        seed: 2,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for (z, row) in TOPS.iter().enumerate() {
        for (x, &top) in row.iter().enumerate() {
            for y in 1..=top {
                w.apply(WorldCommand::SetMaterial { x: x as i64, y, z: z as u32, material: Material::Rock });
            }
        }
    }
    w
}

/// Every lineage awake, a short drop wait; a lone Veilhound on its own tactic, the patrol on
/// (VH-BOLD's case).
fn config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
        c.founders[f.index()].drop.after_s = 1.0;
    }
    c.hunt.patrol = true;
    let pk = c.founders[CH.index()].pack.as_mut().expect("the Veilhound's pack table");
    pk.pack_size = 1;
    pk.tactics.enabled = true;
    c
}

fn centre(s: Site) -> (f64, f64) {
    ((f64::from(s.x) + 0.5) * V, (f64::from(s.z) + 0.5) * V)
}

/// Put body `id` on `site` at `(x, z)`, facing `heading`.
fn put(fauna: &mut Fauna, id: u64, site: Site, (x, z): (f64, f64), heading: f64) {
    let mut a = animal_mut(fauna, id);
    (a.pose.x, a.pose.z, a.pose.heading_rad) = (x, z, heading);
    a.site = site;
    a.pose.y_m = crate::surface_m(site.y, V);
    a.mobility.mode = MobilityMode::Ground;
}

/// A lone Veilhound founded at a den on the trough's floor, then put in the pocket; its id.
fn hound(c: FaunaConfig, world: &World, stores: StartingStores) -> (Fauna, u64) {
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let den = Site { x: 17, y: TOPS[6][17], z: 6 };
    assert!(fauna.apply(world, Command::FoundPack { den, founder: CH, stores, heading_rad: 0.0 }), "fixture: the pack");
    let id = fauna.animals().iter().find(|a| a.founder == Some(CH) && a.pack.is_some_and(|m| !m.pup)).expect("the adult").id;
    put(&mut fauna, id, POCKET, centre(POCKET), 0.5 * PI);
    (fauna, id)
}

/// The time an escape may take once trapped: the wait, a controller period to see it, a half
/// turn at the yaw cap, a voxel at cruise, and two controller periods.
fn escape_bound_s(c: &FaunaConfig) -> f64 {
    let m = c.manifest(CH);
    let period = m.cadence_ticks().max(1) as f64 / f64::from(TICK_HZ);
    c.founder(CH).drop.after_s + period + PI / m.yaw_cap_rad_per_s + 2.0 * V / m.cruise_m_per_s + 2.0 * period
}

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

/// The adult's walking geometry: (radius, headroom, step, wade depth, own columns).
fn geometry(fauna: &Fauna) -> (f64, u32, crate::StepLimits, f64, u32) {
    let p = fauna.config.founder(CH);
    let b = p.adult_body();
    let r = b.footprint_radius();
    (r, b.headroom_voxels(V), p.step_limits(V), p.wade_depth_m(&b), (r / V).ceil() as u32)
}

/// The fixture is the case: the pocket is a node of its own (no neighbour), an island, and a
/// body standing on it is cornered (EDGE-2: no node it walks to, no walking way on, no glide).
fn assert_the_case(fauna: &mut Fauna, world: &World, flora: &Flora, id: u64) -> std::sync::Arc<RouteGraph> {
    let view = world.view();
    let g = fauna.routes(&view, CH);
    let (_, _, _, _, own) = geometry(fauna);
    let i = g.face(POCKET).expect("fixture: the pocket is a node");
    assert_eq!(g.component_len(i), 1, "fixture: a node with no neighbour");
    assert!(g.island(i, RouteGraph::island_side(own)), "fixture: an island");
    let a = animal(fauna, id);
    assert_eq!(fauna.lane(|cx| off_graph_exit(cx, &view, &flora.view(), &a, (0.0, 0.0))), OffGraph::Cornered, "fixture: cornered in the pocket");
    g
}

/// The largest walking component's node count.
fn largest(g: &RouteGraph) -> usize {
    g.sizes().values().copied().max().unwrap_or(0)
}

// ------------------------------------------------------------------ the law

/// **A body cornered on a node cut off from its graph, its graph's main part below it past a
/// step its motor refuses, jumps down onto that main part.** Within the escape bound it
/// leaves the pocket by one jump (a drop booked, its layer under the pocket's past its step),
/// and stands where it is on its graph (EDGE-2 `On`), on the largest component there is.
/// Without the change its next column (four layers under it, a face its disc does not stand
/// on) was no edge, so there was no jump and it stood there for good.
#[test]
fn vh_isle_a_body_cut_off_above_its_graph_jumps_down_onto_its_main_part() {
    let world = ground();
    let mut flora = Flora::new(FloraConfig::default());
    let c = config();
    let (mut fauna, id) = hound(c.clone(), &world, StartingStores::FULL);
    let t = fauna.config.teachers;
    fauna.controllers.set(id, crate::controller::heuristic(CH, t));
    let g = assert_the_case(&mut fauna, &world, &flora, id);
    let step = fauna.config.founder(CH).step_limits(V);
    let bound = escape_bound_s(&c);
    let mut left = None;
    for _ in 0..ticks(bound) {
        fauna.step_with(&world, &mut flora, 1);
        let a = animal(&fauna, id);
        if a.site != POCKET {
            left = Some(a);
            break;
        }
    }
    let a = left.unwrap_or_else(|| panic!("it leaves the pocket within {bound:.2} s"));
    assert!(a.site.y + step.down < POCKET.y, "a jump down past its step ({:?})", a.site);
    assert_eq!(fauna.view().ledger.drops_by_founder[CH.index()], 1, "one drop booked");
    let view = world.view();
    assert_eq!(fauna.lane(|cx| off_graph_exit(cx, &view, &flora.view(), &a, (0.0, 0.0))), OffGraph::On, "where it lands it is on its graph ({:?})", a.site);
    let (r, headroom, step, wade, own) = geometry(&fauna);
    let on = g.node_under(&view, a.site, (a.pose.x, a.pose.z), r, headroom, step, wade, own).expect("a node under it");
    assert_eq!(g.component_len(on), largest(&g), "on its graph's main part");
}

/// **A cornered body with no jump scrambles onto the node beside it.** The same pocket for a
/// Veilhound that never jumps (its drop reach cut to nothing): within the escape bound it
/// stands on a node of its graph off an island, within its step of the pocket's layer in a
/// column beside the pocket's, EDGE-2 `On` there; one scramble booked, no drop, no wound.
/// Without the change a lineage that never jumps had no way out and stood there for good.
#[test]
fn vh_isle_a_cornered_body_with_no_jump_scrambles_onto_the_node_beside_it() {
    let world = ground();
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = config();
    c.founders[CH.index()].drop.max_m = 0.0;
    let (mut fauna, id) = hound(c.clone(), &world, StartingStores::FULL);
    let t = fauna.config.teachers;
    fauna.controllers.set(id, crate::controller::heuristic(CH, t));
    let g = assert_the_case(&mut fauna, &world, &flora, id);
    let wound = animal(&fauna, id).wound;
    let bound = escape_bound_s(&c);
    let mut left = None;
    for _ in 0..ticks(bound) {
        fauna.step_with(&world, &mut flora, 1);
        let a = animal(&fauna, id);
        if a.site != POCKET {
            left = Some(a);
            break;
        }
    }
    let a = left.unwrap_or_else(|| panic!("it leaves the pocket within {bound:.2} s"));
    let (_, _, step, _, own) = geometry(&fauna);
    let beside = |p: u32, q: u32| p.abs_diff(q) <= 1;
    assert!(beside(a.site.x, POCKET.x) && beside(a.site.z, POCKET.z), "a column beside the pocket's ({:?})", a.site);
    assert!(a.site.y + step.down >= POCKET.y && a.site.y <= POCKET.y + step.up, "within its step ({:?})", a.site);
    let j = g.face(a.site).expect("on a node");
    assert!(!g.island(j, RouteGraph::island_side(own)), "a node off an island");
    let view = world.view();
    assert_eq!(fauna.lane(|cx| off_graph_exit(cx, &view, &flora.view(), &a, (0.0, 0.0))), OffGraph::On, "on its graph ({:?})", a.site);
    let l = &fauna.view().ledger;
    assert_eq!((l.scrambles_by_founder[CH.index()], l.drops_by_founder[CH.index()]), (1, 0), "one scramble, no drop");
    assert_eq!(animal(&fauna, id).wound, wound, "no wound");
}

/// **A body on its graph, however small its part, never scrambles or jumps.** A frondgrazer
/// held still past three escape bounds on a node of its graph's main part, and on one of a
/// smaller part off an island, is on its graph there and books no drop and no scramble.
#[test]
fn vh_isle_a_body_on_its_graph_never_escapes() {
    const FG: Founder = Founder::Browser;
    let world = ground();
    let mut flora = Flora::new(FloraConfig::default());
    let c = config();
    let view = world.view();
    let (main, small) = {
        let mut fauna = Fauna::new(c.clone());
        let g = fauna.routes(&view, FG);
        let own = (fauna.config.founder(FG).adult_body().footprint_radius() / V).ceil() as u32;
        let big = largest(&g);
        let node = |want: &dyn Fn(usize) -> bool| (0..g.faces.len()).find(|&i| g.face(g.faces[i]) == Some(i) && want(i)).map(|i| g.faces[i]);
        let main = node(&|i| g.component_len(i) == big).expect("fixture: the main part");
        let small = node(&|i| g.component_len(i) < big && !g.island(i, RouteGraph::island_side(own))).expect("fixture: a smaller part off an island");
        (main, small)
    };
    for site in [main, small] {
        let mut fauna = Fauna::new(c.clone());
        fauna.set_births_enabled(false);
        let id = introduce(&mut fauna, &world, FG, StartingStores::FULL);
        put(&mut fauna, id, site, centre(site), 0.5 * PI);
        drive(&mut fauna, id, 0.0, false);
        let a = animal(&fauna, id);
        assert_eq!(fauna.lane(|cx| off_graph_exit(cx, &view, &flora.view(), &a, (0.0, 0.0))), OffGraph::On, "fixture: on its graph at {site:?}");
        for _ in 0..ticks(3.0 * escape_bound_s(&c)) {
            fauna.step_with(&world, &mut flora, 1);
        }
        let l = &fauna.view().ledger;
        assert_eq!((l.scrambles_by_founder[FG.index()], l.drops_by_founder[FG.index()]), (0, 0), "no escape from {site:?}");
    }
}

/// The heuristic's wait: still, feed off (VH-BOLD's case).
struct Wait;

impl Controller for Wait {
    fn drive(&mut self, _observation: &[f64]) -> Response {
        Response::Bounded(Actions { forward: 0.0, turn: 0.0, feed: 0.0 })
    }
    fn reset(&mut self) {}
    fn layer(&self) -> Layer {
        Layer::Heuristic
    }
}

/// **Hound 187's case: a starving Veilhound in the pocket, VH-BOLD's patrol on, gets back on
/// its graph and goes on.** Starving (its emergency latch on), its heuristic in the wait, a
/// frondgrazer standing on the trough's floor 1.5 m off: within the escape bound it is out of
/// the pocket and on its graph (EDGE-2 `On`), and within 30 s after it has walked a metre on
/// from where it came down, or taken the grazer as its target. Without the change it stood in
/// the pocket, every walk refused.
#[test]
fn vh_isle_a_starving_hound_in_the_pocket_gets_back_on_and_goes_on() {
    let world = ground();
    let mut flora = Flora::new(FloraConfig::default());
    let c = config();
    let (mut fauna, id) = hound(c.clone(), &world, STARVING);
    fauna.controllers.set(id, Box::new(Wait));
    let prey = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
    let at = Site { x: 17, y: TOPS[2][17], z: 2 };
    put(&mut fauna, prey, at, centre(at), PI);
    drive(&mut fauna, prey, 0.0, false);
    assert_the_case(&mut fauna, &world, &flora, id);
    let bound = escape_bound_s(&c);
    let mut out = None;
    for _ in 0..ticks(bound) {
        fauna.step_with(&world, &mut flora, 1);
        let a = animal(&fauna, id);
        if a.site != POCKET {
            out = Some(a);
            break;
        }
    }
    let a = out.unwrap_or_else(|| panic!("it leaves the pocket within {bound:.2} s"));
    assert!(a.emergency, "fixture: starving");
    let view = world.view();
    assert_eq!(fauna.lane(|cx| off_graph_exit(cx, &view, &flora.view(), &a, (0.0, 0.0))), OffGraph::On, "on its graph ({:?})", a.site);
    let from = (a.pose.x, a.pose.z);
    let ring = world.config().wrap_m();
    let mut went = false;
    for _ in 0..ticks(30.0) {
        fauna.step_with(&world, &mut flora, 1);
        let b = animal(&fauna, id);
        let (dx, dz) = ring.delta(from, (b.pose.x, b.pose.z));
        if (dx * dx + dz * dz).sqrt() >= 1.0 || fauna.packs().first().is_some_and(|p| p.target == Some(prey)) {
            went = true;
            break;
        }
    }
    assert!(went, "out of the pocket it goes on: a metre walked or the grazer its target within 30 s");
}
