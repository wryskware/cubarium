//! **VH-ISLE, independent contracts** (written from the brief's requirements, not from the
//! package's own tests): a ground body cornered on a part of its route graph it cannot walk
//! out of gets back onto a bigger part, by the drop's jump first, else by a scramble onto
//! the nearest node off the island in the eight columns round it, within its step; a body
//! on its graph never does; a stale jump plan is dropped while the trapped clock runs on;
//! the new ledger field loads from older saves.
//!
//! The grounds are hand-built at 0.25 m voxels: a plain (face layer `BASE`) and a
//! one-column pillar on it. The one-way step is made with the lineage's own step knobs: it
//! steps down two layers but up only one (`step_down_m = 2 V`, `step_up_m = V`). Its route
//! graph joins faces only within its step both ways (one layer), and the walk model EDGE-2
//! and DROP read (`body::motor_walk`) refuses the two-layer step down off the pillar (past
//! the riser its disc is judged from the lower layer, where the pillar is a wall). So a body
//! on a pillar two layers high stands on a node of its own, EDGE-2 Cornered, with the plain
//! in every neighbouring column within its step and refused. Each body is held still by its
//! controller, so what moves it is the rule under test. The heuristic-driven body leaves by a booked scramble
//! (`colonist_step_original_pillar` also drives the walking motor alone). Each test checks the
//! fixture facts it relies on before its law; no default, tuned number or hash is asserted.

use super::{DropPlan, DropRule, OffGraph, Trapped, off_graph_exit, reflex};
use crate::controller::{Actions, Controller, Layer, Response};
use crate::{Activity, Animal, Fauna, FaunaConfig, FaunaLedger, Founder, MobilityMode, RouteGraph, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WC, Config, DT, Material, TICK_HZ, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use std::f64::consts::PI;

const V: f64 = 0.25;
const SP: Founder = Founder::Seedporter;
/// The plain's face layer.
const BASE: u32 = 4;
/// The pillar's column.
const PX: u32 = 8;
const PZ: u32 = 6;

// ------------------------------------------------------------------ fixtures

fn fill(w: &mut World, xs: std::ops::RangeInclusive<i64>, zs: std::ops::RangeInclusive<u32>, ys: std::ops::RangeInclusive<u32>, m: Material) {
    for z in zs {
        for x in xs.clone() {
            for y in ys.clone() {
                w.apply(WC::SetMaterial { x, y, z, material: m });
            }
        }
    }
}

/// A plain 16 x 12 with its face at `BASE`, and a one-column pillar at (PX, PZ) whose face
/// is `top`.
fn pillar(top: u32) -> World {
    let mut w = World::empty(Config {
        width: 16,
        depth: 12,
        height: 12,
        voxel_m: V,
        day: DayClock { mode: DayMode::Off, ..Default::default() },
        ..Default::default()
    });
    fill(&mut w, 0..=15, 0..=11, 1..=BASE, Material::Rock);
    fill(&mut w, i64::from(PX)..=i64::from(PX), PZ..=PZ, BASE + 1..=top, Material::Rock);
    w
}

fn top_of(top: u32) -> Site {
    Site { x: PX, y: top, z: PZ }
}

/// A seedporter shaped for the grounds: disc radius 0.4 voxel (inside one column at its
/// centre), one voxel of headroom, a step of one layer up and two down, no glide, no swim, a
/// short drop wait, and a jump of `max_m` (0: a lineage that never jumps).
fn config(max_m: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[SP.index()];
    p.active = Activity::Always;
    p.glider = None;
    p.adult_length_m = 0.3;
    p.adult_width_m = 0.2;
    p.adult_height_m = 0.2;
    p.step_up_m = V;
    p.step_down_m = 2.0 * V;
    p.drop = DropRule { after_s: 4.0 * DT, max_m, wound_per_m: 0.4, water_max_m: 0.0 };
    p.wade.swim_out = false;
    c.predation.wound_heal_per_s = 0.0;
    c.teachers.route_refresh_s = 20.0 * DT;
    c.teachers.way_on_m = 2.0;
    c
}

fn fauna(c: FaunaConfig) -> Fauna {
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    f
}

/// An adult seedporter on `site`'s centre, facing `heading`; its index.
fn adult(f: &mut Fauna, w: &World, site: Site, heading: f64) -> usize {
    assert!(f.apply(w, crate::Command::IntroduceFounder { x: 1, z: 1, founder: SP, stores: StartingStores::FULL, heading_rad: heading }));
    let i = f.animals().len() - 1;
    let id = f.animals()[i].id;
    let mut a = f.body_mut(id);
    a.site = site;
    a.pose.x = (f64::from(site.x) + 0.5) * V;
    a.pose.z = (f64::from(site.z) + 0.5) * V;
    a.pose.y_m = crate::surface_m(site.y, V);
    a.pose.heading_rad = heading;
    a.mobility.mode = MobilityMode::Ground;
    drop(a);
    f.controllers.set(id, Box::new(Still));
    i
}

/// A heuristic that holds the body still: whatever moves it is the reflex under test.
struct Still;

impl Controller for Still {
    fn drive(&mut self, _observation: &[f64]) -> Response {
        Response::Bounded(Actions { forward: 0.0, turn: 0.0, feed: 0.0 })
    }
    fn reset(&mut self) {}
    fn layer(&self) -> Layer {
        Layer::Heuristic
    }
}

fn exit(f: &mut Fauna, w: &World, flora: &Flora, i: usize) -> OffGraph {
    let a = f.animals()[i];
    let view = w.view();
    f.lane(|cx| off_graph_exit(cx, &view, &flora.view(), &a, (0.0, 0.0)))
}

/// The adult's (headroom, step, own columns).
fn geometry(f: &Fauna) -> (u32, crate::StepLimits, u32) {
    let p = f.config.founder(SP);
    let b = p.adult_body();
    (b.headroom_voxels(V), p.step_limits(V), (b.footprint_radius() / V).ceil() as u32)
}

/// The fixture is the case: the body at `i` stands on a node of its own (an island) and is
/// cornered (EDGE-2).
fn assert_cornered_on_island(f: &mut Fauna, w: &World, flora: &Flora, i: usize) {
    let (_, step, own) = geometry(f);
    assert_eq!((step.up, step.down), (1, 2), "fixture: a step of one layer up, two down");
    let site = f.animals()[i].site;
    let g = f.routes(&w.view(), SP);
    let j = g.face(site).expect("fixture: the pillar's top is a node");
    assert!(g.island(j, RouteGraph::island_side(own)), "fixture: an island");
    assert_eq!(exit(f, w, flora, i), OffGraph::Cornered, "fixture: cornered on {site:?}");
}

fn due(f: &Fauna) -> u64 {
    (f.config.founder(SP).drop.after_s / DT).round() as u64
}

/// The time an escape may take once trapped: the wait, a controller period to see it, a
/// half turn at the yaw cap, a voxel at cruise, and two more periods.
fn escape_bound_s(c: &FaunaConfig) -> f64 {
    let m = c.manifest(SP);
    let period = m.cadence_ticks().max(1) as f64 / f64::from(TICK_HZ);
    c.founder(SP).drop.after_s + period + PI / m.yaw_cap_rad_per_s + V / m.cruise_m_per_s + 2.0 * period
}

/// Step until the body leaves `from` (bounded by `bound_s`); the body then, or `None`.
fn step_until_off(f: &mut Fauna, w: &World, flora: &mut Flora, id: u64, from: Site, bound_s: f64) -> Option<Animal> {
    for _ in 0..(bound_s / DT).ceil() as usize {
        f.step_with(w, flora, 1);
        let a = *f.animals().iter().find(|a| a.id == id).expect("the body lives");
        if a.site != from {
            return Some(a);
        }
    }
    None
}

fn is_jump(plan: &DropPlan, step: crate::StepLimits) -> bool {
    plan.land.y + step.down < plan.from.y
}

// ------------------------------------------------------------------ the scramble

/// **Requirement 3, the scramble, for a lineage that jumps and one that never jumps.** On a
/// pillar two layers over the plain (no jump: every neighbouring column has its face within
/// the step, and past it lies the same plain), the cornered body steps within the escape
/// bound onto a node off the island in a column beside its own (not its own, at most one
/// column away on each axis), within its step of the pillar's layer, and is on its graph
/// there. One scramble is booked to its lineage, no drop, no drop metres or drop wound, and
/// its wound is unchanged. Without VH-ISLE neither body had a way out.
#[test]
fn vh_isle_indep_a_cornered_body_with_no_jump_scrambles_onto_its_graph_beside_it() {
    for max_m in [2.0, 0.0] {
        let w = pillar(BASE + 2);
        let mut flora = Flora::new(FloraConfig::default());
        let c = config(max_m);
        let mut f = fauna(c.clone());
        let p = top_of(BASE + 2);
        let i = adult(&mut f, &w, p, 0.0);
        let id = f.animals()[i].id;
        assert_cornered_on_island(&mut f, &w, &flora, i);
        let (_, step, own) = geometry(&f);
        let r = f.config.founder(SP).adult_body().footprint_radius();
        let reach = crate::body::step_voxels(2.0, V);
        assert!(f.routes(&w.view(), SP).drop_way(&w.view(), p, ((f64::from(PX) + 0.5) * V, (f64::from(PZ) + 0.5) * V), r, 1, step, reach, 0.0, own, 8).is_none(), "fixture: no jump on offer, even at a reach of 2 m");
        let wound = f.animals()[i].wound;
        let bound = escape_bound_s(&c);
        let a = step_until_off(&mut f, &w, &mut flora, id, p, bound).unwrap_or_else(|| panic!("max_m {max_m}: it leaves the pillar within {bound:.2} s"));
        let (dx, dz) = (a.site.x.abs_diff(PX), a.site.z.abs_diff(PZ));
        assert!(dx <= 1 && dz <= 1 && (dx, dz) != (0, 0), "max_m {max_m}: a column beside its own ({:?})", a.site);
        assert!(a.site.y + step.down >= p.y && a.site.y <= p.y + step.up, "max_m {max_m}: within its step ({:?})", a.site);
        let g = f.routes(&w.view(), SP);
        let j = g.face(a.site).unwrap_or_else(|| panic!("max_m {max_m}: on a node ({:?})", a.site));
        assert!(!g.island(j, RouteGraph::island_side(own)), "max_m {max_m}: a node off an island");
        let k = f.animals().iter().position(|b| b.id == id).expect("the body");
        assert_eq!(exit(&mut f, &w, &flora, k), OffGraph::On, "max_m {max_m}: on its graph after");
        let l = &f.ledger;
        assert_eq!(l.scrambles_by_founder[SP.index()], 1, "max_m {max_m}: one scramble booked to its lineage");
        assert_eq!(l.scrambles_by_founder.iter().sum::<u64>(), 1, "max_m {max_m}: to its lineage only");
        assert_eq!((l.drops_by_founder[SP.index()], l.drop_m_by_founder[SP.index()], l.drop_wound_by_founder[SP.index()]), (0, 0.0, 0.0), "max_m {max_m}: no drop booked");
        assert_eq!(a.wound, wound, "max_m {max_m}: no wound");
    }
}

/// **Requirement 3, the scramble's reach: one column and its step.** On a pillar three
/// layers over the plain (past its step down) with, two columns off, a ridge one layer under
/// the pillar's top (within its step, its own long part of the graph, off an island), a
/// lineage that never jumps has no scramble: the scramble finds none, and the cornered body
/// holds there past three escape bounds with nothing booked.
#[test]
fn vh_isle_indep_a_scramble_reaches_no_further_than_one_column_and_its_step() {
    let mut w = pillar(BASE + 3);
    fill(&mut w, i64::from(PX) + 2..=i64::from(PX) + 2, 0..=11, BASE + 1..=BASE + 2, Material::Rock);
    let mut flora = Flora::new(FloraConfig::default());
    let c = config(0.0);
    let mut f = fauna(c.clone());
    let p = top_of(BASE + 3);
    let i = adult(&mut f, &w, p, 0.0);
    let id = f.animals()[i].id;
    let g = f.routes(&w.view(), SP);
    let (headroom, step, own) = geometry(&f);
    let ridge = g.face(Site { x: PX + 2, y: BASE + 2, z: PZ }).expect("fixture: the ridge is a node");
    assert!(!g.island(ridge, RouteGraph::island_side(own)) && BASE + 2 + step.down >= p.y, "fixture: the ridge is off an island, within the step");
    assert!(g.face(Site { x: PX + 1, y: BASE, z: PZ }).is_some() && BASE + step.down < p.y, "fixture: the plain beside it is past the step");
    assert_cornered_on_island(&mut f, &w, &flora, i);
    let xz = ((f64::from(PX) + 0.5) * V, (f64::from(PZ) + 0.5) * V);
    assert_eq!(g.scramble_way(&w.view(), p, xz, headroom, step, own), None, "no scramble two columns off or past the step");
    for _ in 0..(3.0 * escape_bound_s(&c) / DT).ceil() as usize {
        f.step_with(&w, &mut flora, 1);
    }
    let a = *f.animals().iter().find(|a| a.id == id).expect("the body");
    assert_eq!(a.site, p, "it stays on the pillar");
    assert_eq!((f.ledger.scrambles_by_founder[SP.index()], f.ledger.drops_by_founder[SP.index()]), (0, 0), "nothing booked");
}

// ------------------------------------------------------------------ the jump first

/// **Requirement 3, the jump over a step its motor refuses, tried first.** The pillar two
/// layers over the plain, and one column east of it (past the plain's column beside the
/// pillar) low ground at layer 1, its own big part of the graph. The plain's face beside the
/// pillar is within the step under it and refused by the motor; past it is a jump within
/// reach onto the low ground. A scramble is on offer too. The cornered body's plan is the
/// jump, and within the escape bound it lands on the low ground: one drop booked, no
/// scramble. Without the refused step as an edge there was no jump (and it would scramble
/// back onto the plain); with the scramble tried first it would scramble.
#[test]
fn vh_isle_indep_the_jump_over_a_refused_step_is_taken_before_a_scramble() {
    let mut w = pillar(BASE + 2);
    let low = i64::from(PX) + 2..=i64::from(PX) + 5;
    fill(&mut w, low.clone(), 0..=11, 2..=BASE, Material::Air);
    let mut flora = Flora::new(FloraConfig::default());
    let c = config(2.0);
    let mut f = fauna(c.clone());
    let p = top_of(BASE + 2);
    let i = adult(&mut f, &w, p, 0.0);
    let id = f.animals()[i].id;
    let (headroom, step, own) = geometry(&f);
    assert!(BASE + step.down >= p.y, "fixture: the plain beside the pillar is within its step");
    assert_cornered_on_island(&mut f, &w, &flora, i);
    let g = f.routes(&w.view(), SP);
    let xz = ((f64::from(PX) + 0.5) * V, (f64::from(PZ) + 0.5) * V);
    assert!(g.scramble_way(&w.view(), p, xz, headroom, step, own).is_some(), "fixture: a scramble is on offer");
    // The jump, read from the plan the reflex makes once the wait is up.
    assert!(reflex(&mut f, i, &w.view(), &flora.view()).is_none(), "the wait starts");
    f.tick = due(&f);
    assert!(reflex(&mut f, i, &w.view(), &flora.view()).is_some(), "past the wait it goes");
    let plan = f.side().drop_plans[&id];
    assert!(is_jump(&plan, step), "the plan is a jump past its step ({plan:?})");
    assert!(low.contains(&i64::from(plan.land.x)) && plan.land.y == 1, "onto the low ground ({plan:?})");
    // And it is taken.
    let a = step_until_off(&mut f, &w, &mut flora, id, p, escape_bound_s(&c)).expect("it leaves the pillar within the escape bound");
    assert!(low.contains(&i64::from(a.site.x)) && a.site.y == 1, "it lands on the low ground ({:?})", a.site);
    assert_eq!((f.ledger.drops_by_founder[SP.index()], f.ledger.scrambles_by_founder[SP.index()]), (1, 0), "one drop, no scramble");
}

// ------------------------------------------------------------------ on its graph

/// **Requirement 4: a body on its graph never jumps or scrambles.** An adult on the plain
/// beside the pillar (a scramble geometry would find nodes all round it), held past the
/// wait: the reflex asks nothing and plans nothing, and over three escape bounds nothing is
/// booked.
#[test]
fn vh_isle_indep_a_body_on_its_graph_never_scrambles() {
    let w = pillar(BASE + 2);
    let mut flora = Flora::new(FloraConfig::default());
    let c = config(2.0);
    let mut f = fauna(c.clone());
    let on = Site { x: PX - 1, y: BASE, z: PZ };
    let i = adult(&mut f, &w, on, 0.0);
    let id = f.animals()[i].id;
    assert_eq!(exit(&mut f, &w, &flora, i), OffGraph::On, "fixture: on its graph");
    let (headroom, step, own) = geometry(&f);
    let xz = ((f64::from(on.x) + 0.5) * V, (f64::from(on.z) + 0.5) * V);
    assert!(f.routes(&w.view(), SP).scramble_way(&w.view(), on, xz, headroom, step, own).is_some(), "fixture: nodes beside it a scramble would take");
    assert!(reflex(&mut f, i, &w.view(), &flora.view()).is_none());
    f.tick = due(&f);
    assert!(reflex(&mut f, i, &w.view(), &flora.view()).is_none(), "no escape on its graph");
    assert!(!f.side().drop_plans.contains_key(&id), "no plan");
    for _ in 0..(3.0 * escape_bound_s(&c) / DT).ceil() as usize {
        f.step_with(&w, &mut flora, 1);
    }
    assert_eq!((f.ledger.scrambles_by_founder[SP.index()], f.ledger.drops_by_founder[SP.index()]), (0, 0), "nothing booked");
}

// ------------------------------------------------------------------ a stale plan

/// **Requirement 5: a jump plan made stale is dropped, and the trapped clock runs on.** The
/// cornered body on the pillar with its clock started and a jump plan pending; its lineage
/// then stops jumping (`drop.max_m` to 0). Inside the wait the reflex drops the plan and
/// keeps the clock (its start unchanged); once the wait is up it plans the scramble.
#[test]
fn vh_isle_indep_a_stale_jump_plan_is_dropped_and_the_clock_runs_on() {
    let w = pillar(BASE + 2);
    let flora = Flora::new(FloraConfig::default());
    let mut f = fauna(config(2.0));
    let p = top_of(BASE + 2);
    let i = adult(&mut f, &w, p, 0.0);
    let id = f.animals()[i].id;
    assert_cornered_on_island(&mut f, &w, &flora, i);
    let (_, step, _) = geometry(&f);
    assert!(reflex(&mut f, i, &w.view(), &flora.view()).is_none(), "the wait starts");
    let since: Trapped = f.side().trapped[&id];
    assert!(since.cornered, "fixture: the clock runs");
    let stale = DropPlan { from: p, land: Site { x: PX + 1, y: 1, z: PZ }, edge: Site { x: PX + 1, y: p.y, z: PZ }, at: 0 };
    assert!(is_jump(&stale, step), "fixture: the pending plan is a jump");
    f.side_mut(|s| {
        s.drop_plans.insert(id, stale);
    });
    f.config_mut().founders[SP.index()].drop.max_m = 0.0;
    f.tick = 1;
    assert!(due(&f) > 1, "fixture: still inside the wait");
    assert!(reflex(&mut f, i, &w.view(), &flora.view()).is_none(), "inside the wait");
    assert!(f.side().drop_plans.get(&id).is_none_or(|q| !is_jump(q, step)), "the stale jump is dropped");
    assert_eq!(f.side().trapped.get(&id).map(|t| t.since), Some(since.since), "the clock keeps its start");
    f.tick = since.since + due(&f);
    assert!(reflex(&mut f, i, &w.view(), &flora.view()).is_some(), "past the wait it goes");
    let plan = f.side().drop_plans[&id];
    assert!(!is_jump(&plan, step) && plan.from == p, "the plan is the scramble ({plan:?})");
}

// ------------------------------------------------------------------ the save

/// **Requirement 6: the ledger loads from an older save** (one saved before the field
/// existed) with `scrambles_by_founder` at zero and the rest as saved; a save that has it
/// reads it by lineage name.
#[test]
fn vh_isle_indep_an_older_ledger_loads_with_no_scrambles() {
    let mut l = FaunaLedger::default();
    l.drops_by_founder[SP.index()] = 3;
    l.drop_m_by_founder[SP.index()] = 1.5;
    let mut old = serde_json::to_value(l).expect("the ledger serializes");
    let had = old.as_object_mut().expect("a map by field name").remove("scrambles_by_founder");
    assert!(had.is_some(), "fixture: the field is saved by its name");
    let back: FaunaLedger = cubarium_voxel::statecodec::decode(&cubarium_voxel::statecodec::encode(&old)).expect("an older save loads");
    assert_eq!(back.scrambles_by_founder, [0; Founder::COUNT], "no scrambles in an older save");
    assert_eq!((back.drops_by_founder, back.drop_m_by_founder), (l.drops_by_founder, l.drop_m_by_founder), "the rest as saved");

    let mut now = serde_json::to_value(FaunaLedger::default()).expect("the ledger serializes");
    let mut by_name = serde_json::Map::new();
    by_name.insert(SP.name().to_string(), serde_json::json!(2));
    now["scrambles_by_founder"] = serde_json::Value::Object(by_name);
    let back: FaunaLedger = cubarium_voxel::statecodec::decode(&cubarium_voxel::statecodec::encode(&now)).expect("a save with it loads");
    let mut want = [0u64; Founder::COUNT];
    want[SP.index()] = 2;
    assert_eq!(back.scrambles_by_founder, want, "read by lineage name");
}


/// Isolate walking from the island escape on the pillar that prompted the report.
#[test]
fn colonist_step_original_pillar() {
    let world = pillar(BASE + 2);
    let c = config(0.0);
    let mut f = fauna(c.clone());
    let mut flora = Flora::new(FloraConfig::default());
    let site = top_of(BASE + 2);
    let i = adult(&mut f, &world, site, 0.0);
    let a = f.animals()[i];
    let p = c.founder(SP);
    let body = p.body_at(a.body);
    let r = body.footprint_radius();
    let step = p.step_limits(V);
    let wade = p.wade_depth_m(&body);
    let manifest = c.body_manifest(SP, a.body);
    let start = (a.pose.x, a.pose.z);
    let dest = (start.0, start.1 + V);
    let mut pose = a.pose;
    let mut y = site.y;
    let held = Actions { forward: 1.0, turn: 0.0, feed: 0.0 };
    let view = world.view();
    for _ in 0..(2.0 * V / (manifest.cruise_m_per_s * DT)).ceil() as usize {
        crate::body::resolve_motion(&view, &mut pose, &mut y, &manifest, &body, wade, step, c.life.wall_friction, held);
    }
    let walk = |end| crate::body::motor_walk(&view, start, end, site.y, r, wade, body.headroom_voxels(V), step, p.walk_gait(c.life.wall_friction));
    assert_eq!((y, walk(dest), walk((pose.x, pose.z))), (site.y, None, Some(site.y)));
    assert!(f.set_controller(a.id, crate::controller::heuristic(SP, c.teachers)));
    let after = step_until_off(&mut f, &world, &mut flora, a.id, site, escape_bound_s(&c)).expect("leaves the pillar");
    assert_eq!(after.site.y, BASE);
    assert_eq!(f.ledger.ledges_down_by_founder[SP.index()], 0);
    assert_eq!(f.ledger.drops_by_founder[SP.index()], 0);
    assert_eq!(f.ledger.scrambles_by_founder[SP.index()], 1);
}
