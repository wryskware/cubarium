//! **PATROL-SPREAD: a hunter's memory of its route searches from where it stands** (mounted
//! in `hunt`, beside [`RouteMemo`]): an answer is read back only under the start it was
//! searched from (the same graph `Arc`, start node and steps) and for the same question; a new
//! start drops every answer; each kind keeps its newest [`ROUTE_MEMO_SLOTS`].

use super::*;
use crate::{FaunaConfig, Founder};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

/// A soil plain, 12 by 8 columns.
fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 12,
        height: 6,
        depth: 8,
        voxel_m: 0.25,
        seed: 3,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..8 {
        for x in 0..12 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn graph() -> Arc<RouteGraph> {
    let world = plain();
    let view = world.view();
    let g = RouteGraph::for_founder(&view, FaunaConfig::default().founder(Founder::Seedporter), 0.0);
    assert!((0..g.faces.len()).filter(|&j| g.is_node(j)).count() > 20, "fixture: a walkable plain");
    Arc::new(g)
}

fn start(graph: &Arc<RouteGraph>, from: usize, steps: u32) -> RouteStart {
    RouteStart { graph: graph.clone(), from, steps, food_r: 0 }
}

fn flower(k: u64) -> FlowerAt {
    [k, k + 1, k + 2]
}

const RULE: [u64; 2] = [7, 9];

#[test]
fn an_answer_is_read_back_only_under_its_start_and_for_its_question() {
    let g = graph();
    let twin = Arc::new((*g).clone());
    let here = start(&g, 1, 5);
    let m = RouteMemo::with_pick(None, &here, RULE, flower(1), Some(4));
    let m = RouteMemo::with_meal(Some(&m), &here, vec![3, 8], vec![Some(2), None]);
    let m = RouteMemo::with_pick(Some(&m), &here, RULE, flower(2), None);
    let memo = Some(&m);
    assert_eq!(RouteMemo::pick(memo, &here, RULE, flower(1)), Some(Some(4)));
    assert_eq!(RouteMemo::pick(memo, &here, RULE, flower(2)), Some(None), "a flower with no node in reach is remembered as such");
    assert_eq!(RouteMemo::meal(memo, &here, &[3, 8]), Some(vec![Some(2), None]));
    // Another question.
    assert_eq!(RouteMemo::pick(memo, &here, RULE, flower(3)), None);
    assert_eq!(RouteMemo::pick(memo, &here, [7, 10], flower(1)), None, "another light reach");
    assert_eq!(RouteMemo::pick(memo, &here, [8, 9], flower(1)), None, "another ambush radius");
    assert_eq!(RouteMemo::meal(memo, &here, &[8, 3]), None, "the nodes in another order");
    assert_eq!(RouteMemo::meal(memo, &here, &[3]), None);
    // Another start.
    for (what, other) in [("node", start(&g, 2, 5)), ("steps", start(&g, 1, 6)), ("graph", start(&twin, 1, 5))] {
        assert_eq!(RouteMemo::pick(memo, &other, RULE, flower(1)), None, "another start {what}");
        assert_eq!(RouteMemo::meal(memo, &other, &[3, 8]), None, "another start {what}");
    }
    assert_eq!(RouteMemo::pick(None, &here, RULE, flower(1)), None, "no memory");
}

#[test]
fn a_new_start_drops_every_answer() {
    let g = graph();
    let (a, b) = (start(&g, 1, 5), start(&g, 2, 5));
    let m = RouteMemo::with_pick(None, &a, RULE, flower(1), Some(4));
    let m = RouteMemo::with_meal(Some(&m), &a, vec![3], vec![Some(1)]);
    let m = RouteMemo::with_meal(Some(&m), &b, vec![5], vec![None]);
    assert_eq!(RouteMemo::meal(Some(&m), &b, &[5]), Some(vec![None]));
    assert_eq!(RouteMemo::meal(Some(&m), &b, &[3]), None, "the old start's meal is not carried over");
    assert_eq!(RouteMemo::pick(Some(&m), &b, RULE, flower(1)), None, "the old start's pick is not carried over");
    assert_eq!(RouteMemo::pick(Some(&m), &a, RULE, flower(1)), None, "nor kept under the old start");
    assert!(m.picks.is_empty() && m.meals.len() == 1);
}

#[test]
fn each_kind_keeps_its_newest_answers() {
    let g = graph();
    let here = start(&g, 1, 5);
    let n = ROUTE_MEMO_SLOTS as u64;
    let mut m: Option<RouteMemo> = None;
    for k in 0..n + 2 {
        m = Some(RouteMemo::with_pick(m.as_ref(), &here, RULE, flower(10 * k), Some(k as usize)));
        m = Some(RouteMemo::with_meal(m.as_ref(), &here, vec![k as usize], vec![Some(k as u32)]));
    }
    let memo = m.as_ref();
    assert_eq!(memo.unwrap().picks.len(), ROUTE_MEMO_SLOTS);
    assert_eq!(memo.unwrap().meals.len(), ROUTE_MEMO_SLOTS);
    for k in 0..2 {
        assert_eq!(RouteMemo::pick(memo, &here, RULE, flower(10 * k)), None, "pick {k}: the oldest go first");
        assert_eq!(RouteMemo::meal(memo, &here, &[k as usize]), None, "meal {k}: the oldest go first");
    }
    for k in 2..n + 2 {
        assert_eq!(RouteMemo::pick(memo, &here, RULE, flower(10 * k)), Some(Some(k as usize)));
        assert_eq!(RouteMemo::meal(memo, &here, &[k as usize]), Some(vec![Some(k as u32)]));
    }
    // Asked again, an answer is replaced (not listed twice) and counts as the newest.
    let again = RouteMemo::with_pick(memo, &here, RULE, flower(20), None);
    assert_eq!(again.picks.len(), ROUTE_MEMO_SLOTS);
    assert_eq!(RouteMemo::pick(Some(&again), &here, RULE, flower(20)), Some(None));
    let next = RouteMemo::with_pick(Some(&again), &here, RULE, flower(999), Some(1));
    assert_eq!(RouteMemo::pick(Some(&next), &here, RULE, flower(20)), Some(None), "the answer asked again outlives an older one");
    assert_eq!(RouteMemo::pick(Some(&next), &here, RULE, flower(30)), None, "the oldest went");
}
