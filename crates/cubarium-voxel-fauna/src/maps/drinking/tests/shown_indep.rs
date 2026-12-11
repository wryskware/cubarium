//! Independent tests of THIRST-SHOWN: readers see the last complete drinking field while a
//! repair or rebuild runs behind it, and `drinking_field_updating` says one is running.
//! Expectations come from the contract, hand-worked walks and a fresh breadth-first search;
//! nothing here calls the production builder or repair to get an expected answer.

use std::collections::VecDeque;

use cubarium_voxel::water_journal::JOURNAL_VERSIONS;
use cubarium_voxel::{Config, Material, Topology, World};
use cubarium_voxel_flora::Site;
use rustc_hash::FxHashSet;

use crate::maps::drinking::{DrinkField, DrinkRoute, DrinkWork, WaterCell};
use crate::{Command, Fauna, FaunaConfig, Founder, RouteGraph, StartingStores};

use super::{GRAZER, V, material, water};

const W: u32 = 24;
const D: u32 = 16;
const MIN: f64 = 0.03125;
const SHALLOW: f64 = 0.0625;
/// Small enough that every pass on this 24 x 16 floor spans several ticks.
const BUDGET: usize = 11;
/// A bound on ticks for any one pass here (a few work items per face, at BUDGET per tick).
const MAX_TICKS: u32 = 4 * W * D;

fn flat() -> World {
    let mut w = World::empty(Config { width: W, depth: D, height: 20, voxel_m: V, topology: Topology::Ring, ..Config::default() });
    for x in 0..W {
        for z in 0..D {
            material(&mut w, [x, 1, z], Material::Rock);
        }
    }
    w
}

fn config() -> FaunaConfig {
    let mut c = super::config();
    c.maps.min_drink_depth_m = MIN;
    c.maps.drink_work_per_tick = BUDGET;
    c.teachers.route_water_every_s = 0.0;
    c
}

fn at(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

fn introduce(f: &mut Fauna, w: &World, site: Site) {
    assert!(f.apply(w, Command::IntroduceFounder {
        x: i64::from(site.x), z: site.z, founder: GRAZER, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    assert_eq!(f.animals().last().unwrap().site, site, "fixture spawn");
}

fn warm_with(f: &mut Fauna, w: &World, protected: &FxHashSet<WaterCell>) -> DrinkWork {
    let tick = f.tick() + 1;
    f.probe_set_tick(tick);
    let work = f.warm_drinking_fields(&w.view(), &[GRAZER], protected);
    assert!(work.work_items <= BUDGET, "work {work:?} over the per-tick budget");
    work
}

fn warm(f: &mut Fauna, w: &World) -> DrinkWork {
    warm_with(f, w, &FxHashSet::default())
}

/// Warm until the first pass shows; every tick before it shows nothing and says it is updating.
fn first_pass(f: &mut Fauna, w: &World, protected: &FxHashSet<WaterCell>, label: &str) -> u32 {
    for tick in 0..MAX_TICKS {
        warm_with(f, w, protected);
        if f.drinking_field(GRAZER).is_some() {
            assert!(!f.drinking_field_updating(GRAZER), "{label}: the first field shows only once complete");
            return tick;
        }
        assert!(f.drinking_field_updating(GRAZER), "{label}: no field yet, so a pass must be running (tick {tick})");
    }
    panic!("{label}: the first pass never completed");
}

/// Everything a reader can see in a field: its faces and the route and distance at each.
#[derive(Debug, PartialEq)]
struct Seen {
    faces: Vec<Site>,
    routes: Vec<(Option<DrinkRoute>, Option<u32>)>,
}

fn seen(field: &DrinkField) -> Seen {
    let faces = field.graph().faces.to_vec();
    let routes = faces.iter().map(|&face| (field.route(face), field.distance(face))).collect();
    Seen { faces, routes }
}

/// Warm until the pass behind the shown field completes. On every tick before that, the
/// shown field must be exactly `before`. Returns (ticks spent updating, builds started).
fn ride_out(f: &mut Fauna, w: &World, before: &Seen, label: &str) -> (u32, usize) {
    let mut builds = 0;
    for tick in 0..MAX_TICKS {
        builds += warm(f, w).builds;
        let field = f.drinking_field(GRAZER)
            .unwrap_or_else(|| panic!("{label}: no field shown on tick {tick}"));
        if !f.drinking_field_updating(GRAZER) {
            return (tick, builds);
        }
        assert!(seen(field) == *before, "{label}: tick {tick} shows something other than the last complete field");
    }
    panic!("{label}: the pass never completed");
}

fn level_sources(ponds: &[WaterCell]) -> Vec<(Site, WaterCell)> {
    ponds.iter().flat_map(|&cell @ [x, y, z]| {
        [(x, z), (x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)].map(|(x, z)| (at(x, y - 1, z), cell))
    }).collect()
}

fn search(graph: &RouteGraph, start: usize, goals: &[usize]) -> Option<u32> {
    let mut seen = vec![false; graph.faces.len()];
    let mut queue = VecDeque::from([(start, 0)]);
    seen[start] = true;
    while let Some((face, steps)) = queue.pop_front() {
        if goals.contains(&face) {
            return Some(steps);
        }
        for next in graph.neighbours(face) {
            if !seen[next] {
                seen[next] = true;
                queue.push_back((next, steps + 1));
            }
        }
    }
    None
}

/// Every face's route agrees with a fresh forward search to the given banks.
fn check_routes(field: &DrinkField, sources: &[(Site, WaterCell)], label: &str) {
    let graph = field.graph();
    let goals: Vec<_> = sources.iter().map(|(face, _)| graph.face(*face).expect("live source")).collect();
    let expected: Vec<_> = (0..graph.faces.len())
        .map(|i| if graph.is_node(i) { search(graph, i, &goals) } else { None })
        .collect();
    for (i, &site) in graph.faces.iter().enumerate() {
        assert_eq!(field.distance(site), expected[i], "{label}, distance at {site:?}");
        match (expected[i], field.route(site)) {
            (None, None) => {}
            (Some(0), Some(DrinkRoute::Drink { cell })) => {
                assert!(sources.contains(&(site, cell)), "{label}, wrong donor {cell:?} at {site:?}");
            }
            (Some(distance), Some(DrinkRoute::Walk { steps, next })) if distance > 0 => {
                assert_eq!(steps, distance, "{label}, walk length at {site:?}");
                let next = graph.face(next).expect("next step is a live face");
                assert!(graph.neighbours(i).any(|j| j == next), "{label}, skipped an edge at {site:?}");
                assert_eq!(expected[next], Some(distance - 1), "{label}, wrong turn at {site:?}");
            }
            (distance, route) => panic!("{label}, at {site:?}: oracle distance {distance:?}, route {route:?}"),
        }
    }
}

const START: Site = Site { x: 3, y: 1, z: 4 };
/// Two steps east of START: START -> (4,1,4) -> bank (5,1,4).
const NEAR: WaterCell = [6, 2, 4];
/// Across the x seam: (3,4) west to (19,10) is 8 + 6 = 14 steps, and (18,9) is 9 + 5.
const FAR: WaterCell = [18, 2, 10];

/// A grazer at START with the near pond, its first field complete and shown.
fn settled() -> (Fauna, World) {
    let mut w = flat();
    let mut f = Fauna::new(config());
    introduce(&mut f, &w, START);
    water(&mut w, NEAR, SHALLOW);
    first_pass(&mut f, &w, &FxHashSet::default(), "settled");
    let field = f.drinking_field(GRAZER).unwrap();
    assert_eq!(field.distance(START), Some(2), "fixture: hand-worked walk to the near pond");
    check_routes(field, &level_sources(&[NEAR]), "settled");
    (f, w)
}

#[test]
fn first_pass_shows_nothing_then_a_complete_field_and_the_flag_tracks_it() {
    let mut w = flat();
    let mut f = Fauna::new(config());
    assert!(f.drinking_field(GRAZER).is_none());
    assert!(!f.drinking_field_updating(GRAZER), "no entry yet");
    introduce(&mut f, &w, START);
    water(&mut w, NEAR, SHALLOW);
    let ticks = first_pass(&mut f, &w, &FxHashSet::default(), "first pass");
    assert!(ticks >= 2, "fixture: the first pass must span several ticks, took {ticks}");
    check_routes(f.drinking_field(GRAZER).unwrap(), &level_sources(&[NEAR]), "first pass");
    // A lineage with no body here has no entry, so nothing shown and nothing updating.
    assert!(f.drinking_field(Founder::Loftstrider).is_none());
    assert!(!f.drinking_field_updating(Founder::Loftstrider));
    // Nothing changed: the flag stays down and the same field stays shown.
    let before = seen(f.drinking_field(GRAZER).unwrap());
    assert_eq!(warm(&mut f, &w), DrinkWork::default(), "still water costs no field work");
    assert!(!f.drinking_field_updating(GRAZER), "the flag is not stuck");
    assert!(seen(f.drinking_field(GRAZER).unwrap()) == before);
}

#[test]
fn a_sliced_water_repair_shows_every_old_route_until_the_new_field_is_complete() {
    let (mut f, mut w) = settled();
    let before = seen(f.drinking_field(GRAZER).unwrap());
    water(&mut w, NEAR, -SHALLOW);
    water(&mut w, FAR, SHALLOW);
    let (ticks, builds) = ride_out(&mut f, &w, &before, "water repair");
    assert_eq!(builds, 0, "a sparse water edit repairs, it does not rebuild");
    assert!(ticks >= 2, "fixture: the repair must span several ticks, took {ticks}");
    // The new field is shown at once, not the old one kept forever.
    let field = f.drinking_field(GRAZER).unwrap();
    assert_eq!(field.distance(START), Some(14), "hand-worked walk across the seam to the far pond");
    check_routes(field, &level_sources(&[FAR]), "after the repair");
    assert_eq!(warm(&mut f, &w), DrinkWork::default());
    assert!(!f.drinking_field_updating(GRAZER));
}

#[test]
fn a_wall_built_mid_repair_keeps_the_last_complete_field_through_the_rebuild() {
    let (mut f, mut w) = settled();
    let before = seen(f.drinking_field(GRAZER).unwrap());
    // Start a water repair, and leave it part-done.
    water(&mut w, FAR, SHALLOW);
    for tick in 0..2 {
        assert_eq!(warm(&mut f, &w).builds, 0);
        assert!(f.drinking_field_updating(GRAZER), "fixture: the repair is still running on tick {tick}");
        assert!(seen(f.drinking_field(GRAZER).unwrap()) == before, "repair tick {tick} shows the old field");
    }
    // A ridge too tall to step onto, between START and the near pond, open past z = 7.
    for z in 0..=7 {
        for y in 2..=4 {
            material(&mut w, [4, y, z], Material::Rock);
        }
    }
    // The part-done repair is dropped for a rebuild; readers keep the pre-repair field,
    // whose graph still has the face (4,1,4) the ridge now covers.
    let (ticks, builds) = ride_out(&mut f, &w, &before, "terrain rebuild");
    assert_eq!(builds, 1, "a solid change rebuilds the field once");
    assert!(ticks >= 2, "fixture: the rebuild must span several ticks, took {ticks}");
    let field = f.drinking_field(GRAZER).unwrap();
    assert!(field.graph().face(at(4, 1, 4)).is_none(), "the shown field is the one on the new terrain");
    // Up four rows to z = 8, two columns east, four rows back down to the bank.
    assert_eq!(field.distance(START), Some(10), "hand-worked detour around the ridge");
    check_routes(field, &level_sources(&[NEAR, FAR]), "after the rebuild");
}

#[test]
fn a_dense_water_change_rebuilds_behind_the_old_field() {
    let (mut f, mut w) = settled();
    let before = seen(f.drinking_field(GRAZER).unwrap());
    water(&mut w, NEAR, -SHALLOW);
    let _ = w.free_water_key();
    // More versions than the water journal keeps, ending with the far pond full: the
    // field cannot be repaired from the journal and must be rebuilt.
    for i in 0..=JOURNAL_VERSIONS {
        water(&mut w, FAR, if i % 2 == 0 { SHALLOW } else { -SHALLOW });
        let _ = w.free_water_key();
    }
    let (ticks, builds) = ride_out(&mut f, &w, &before, "dense water rebuild");
    assert_eq!(builds, 1, "fixture: lost water history forces one rebuild");
    assert!(ticks >= 2, "fixture: the rebuild must span several ticks, took {ticks}");
    let field = f.drinking_field(GRAZER).unwrap();
    assert_eq!(field.distance(START), Some(14));
    check_routes(field, &level_sources(&[FAR]), "after the dense rebuild");
}

#[test]
fn losing_the_drinker_or_changing_the_cisterns_drops_the_shown_field() {
    let (mut f, mut w) = settled();
    // Mid-repair, the only drinker goes: nothing is shown and nothing is updating.
    water(&mut w, FAR, SHALLOW);
    warm(&mut f, &w);
    assert!(f.drinking_field_updating(GRAZER), "fixture: the repair is running");
    let id = f.animals()[0].id;
    f.remove_body(id).unwrap();
    assert_eq!(warm(&mut f, &w), DrinkWork::default());
    assert!(f.drinking_field(GRAZER).is_none(), "no living drinker, no field");
    assert!(!f.drinking_field_updating(GRAZER));

    // A new drinker waits for a whole first pass again, then sees both ponds.
    introduce(&mut f, &w, START);
    first_pass(&mut f, &w, &FxHashSet::default(), "new drinker");
    check_routes(f.drinking_field(GRAZER).unwrap(), &level_sources(&[NEAR, FAR]), "new drinker");

    // Making the near pond a cistern drops the field until a pass without it completes.
    let cistern = FxHashSet::from_iter([NEAR]);
    first_pass(&mut f, &w, &cistern, "new cisterns");
    let field = f.drinking_field(GRAZER).unwrap();
    check_routes(field, &level_sources(&[FAR]), "the cistern is not a bank");
    assert_eq!(field.distance(START), Some(14));
}
