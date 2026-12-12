use std::collections::VecDeque;

use cubarium_voxel::{Config, Material, Topology, World};
use cubarium_voxel_flora::Site;
use rustc_hash::FxHashSet;

use crate::maps::drinking::{DrinkField, DrinkRoute, DrinkWork, WaterCell, drink_source};
use crate::{Command, Fauna, FaunaConfig, Founder, RouteGraph, StartingStores};

use super::{GRAZER, V, material, water};

const W: u32 = 24;
const D: u32 = 16;
const MIN: f64 = 0.03125;
const SHALLOW: f64 = 0.0625;

fn world(topology: Topology, ground: impl Fn(u32, u32) -> u32) -> World {
    let mut w = World::empty(Config { width: W, depth: D, height: 20, voxel_m: V, topology, ..Config::default() });
    for x in 0..W {
        for z in 0..D {
            for y in 1..=ground(x, z) {
                material(&mut w, [x, y, z], Material::Rock);
            }
        }
    }
    w
}

fn flat(topology: Topology) -> World {
    world(topology, |_, _| 1)
}

fn config() -> FaunaConfig {
    let mut c = super::config();
    c.maps.min_drink_depth_m = MIN;
    c.maps.drink_work_per_tick = 4096;
    c.teachers.route_water_every_s = 0.0;
    c
}

fn introduce(f: &mut Fauna, w: &World, founder: Founder, site: Site) {
    assert!(f.apply(w, Command::IntroduceFounder {
        x: i64::from(site.x), z: site.z, founder, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    assert_eq!(f.animals().last().unwrap().site, site, "fixture spawn");
}

fn warm(f: &mut Fauna, w: &World, founders: &[Founder]) -> DrinkWork {
    let tick = f.tick() + 1;
    f.probe_set_tick(tick);
    f.warm_drinking_fields(&w.view(), founders, &FxHashSet::default())
}

fn finish_initial_field(f: &mut Fauna, w: &World, budget: usize) {
    for _ in 0..W * D {
        assert!(warm(f, w, &[GRAZER]).work_items <= budget);
        if f.drinking_field(GRAZER).is_some() && !f.drinking_field_updating(GRAZER) {
            return;
        }
    }
    panic!("initial field did not finish");
}

fn at(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

// Sources for the explicitly flat, wadeable part of these fixtures. Keep all valid donors
// at a shared bank, since the contract allows either cell when both are in reach.
fn level_sources(ponds: &[WaterCell]) -> Vec<(Site, WaterCell)> {
    ponds.iter().flat_map(|&cell @ [x, y, z]| {
        [(x, z), (x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)]
            .map(|(x, z)| (at(x, y - 1, z), cell))
    }).collect()
}

// A fresh forward search from each face. This never calls the production field builder,
// repair, source predicate, or any graph distance helper.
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

fn check_routes(field: &DrinkField, sources: &[(Site, WaterCell)], label: &str) {
    let graph = field.graph();
    let goals: Vec<_> = sources.iter().map(|(face, _)| graph.face(*face).expect("live source")).collect();
    let expected: Vec<_> = (0..graph.faces.len()).map(|i| {
        if graph.is_node(i) { search(graph, i, &goals) } else { None }
    }).collect();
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

#[test]
fn growing_and_drying_shores_match_forward_search_on_every_face() {
    // The terrace is too high to step onto from the lower floor. Both shores straddle
    // a water-journal brick edge, with several bank faces shared by the two water cells.
    for (mut w, y) in [
        (flat(Topology::Ring), 1),
        (world(Topology::Torus, |x, z| if (4..=11).contains(&x) && (4..=10).contains(&z) { 4 } else { 1 }), 4),
    ] {
        let mut f = Fauna::new(config());
        introduce(&mut f, &w, GRAZER, at(5, y, 6));
        let left = [7, y + 1, 7];
        let right = [8, y + 1, 7];
        let stages: [(&str, Option<(WaterCell, f64)>, &[WaterCell]); 5] = [
            ("dry", None, &[]),
            ("appeared", Some((left, SHALLOW)), &[left]),
            ("grown", Some((right, SHALLOW)), &[left, right]),
            ("shrunken", Some((left, -SHALLOW)), &[right]),
            ("gone", Some((right, -SHALLOW)), &[]),
        ];
        for (label, edit, ponds) in stages {
            if let Some((cell, depth)) = edit {
                water(&mut w, cell, depth);
            }
            let work = warm(&mut f, &w, &[GRAZER]);
            if edit.is_some() {
                assert_eq!((work.builds, work.repairs), (0, 1), "{label}: shore-only edit");
            }
            let field = f.drinking_field(GRAZER).expect(label);
            check_routes(field, &level_sources(ponds), label);
            if y == 4 && !ponds.is_empty() {
                assert_eq!(field.route(at(7, 1, 3)), None, "the lower floor cannot reach the terrace");
            }
        }
    }
}

#[test]
fn a_nearer_pond_loses_until_the_shorter_walk_dries_up() {
    let mut w = flat(Topology::Ring);
    for z in 0..=7 {
        for y in 2..=6 {
            material(&mut w, [10, y, z], Material::Rock);
        }
    }
    let start = at(9, 1, 2);
    let across = [12, 2, 2];
    let this_side = [4, 2, 2];
    let mut f = Fauna::new(config());
    introduce(&mut f, &w, GRAZER, start);
    water(&mut w, across, SHALLOW);
    water(&mut w, this_side, SHALLOW);
    warm(&mut f, &w, &[GRAZER]);
    assert_eq!(f.drinking_field(GRAZER).unwrap().route(start),
        Some(DrinkRoute::Walk { steps: 4, next: at(8, 1, 2) }));
    water(&mut w, this_side, -SHALLOW);
    warm(&mut f, &w, &[GRAZER]);
    let field = f.drinking_field(GRAZER).unwrap();
    // Six rows to the opening, two columns past the ridge, six rows back to the bank.
    assert_eq!(field.route(start), Some(DrinkRoute::Walk { steps: 14, next: at(9, 1, 3) }));
    check_routes(field, &level_sources(&[across]), "cliff detour");
}

#[test]
fn replacing_route_clearance_closes_the_only_gap_to_the_pond() {
    // A ridge circles the ring with a single one-cell opening.
    let mut w = world(Topology::Ring, |x, z| if z == 7 && x != 9 { 4 } else { 1 });
    let start = at(9, 1, 4);
    let pond = [9, 2, 11];
    water(&mut w, pond, SHALLOW);
    let mut c = config();
    let mut f = Fauna::new(c.clone());
    introduce(&mut f, &w, GRAZER, start);
    warm(&mut f, &w, &[GRAZER]);
    assert_eq!(f.drinking_field(GRAZER).unwrap().distance(start), Some(6));

    // Only the walking clearance changes. Mouth reach, terrain and water stay fixed.
    c.route_clearance_m = V;
    let mut fresh = Fauna::new(c.clone());
    introduce(&mut fresh, &w, GRAZER, start);
    f.replace_config(c).unwrap();
    for (label, fauna) in [("fresh", &mut fresh), ("replaced", &mut f)] {
        warm(fauna, &w, &[GRAZER]);
        let field = fauna.drinking_field(GRAZER).unwrap();
        assert_eq!(field.route(at(9, 1, 10)), Some(DrinkRoute::Drink { cell: pond }));
        assert_eq!(field.route(start), None, "{label}");
    }
}

#[test]
fn flooding_the_only_path_masks_it_for_one_lineage_and_keeps_the_deep_bank() {
    const DRY: Founder = Founder::Loftstrider;
    let mut w = world(Topology::Ring, |x, z| if (4..=12).contains(&x) && z == 5 { 3 } else { 0 });
    let mut c = config();
    // Isolate wading from all other geometric differences between these lineages.
    c.founders[DRY.index()] = c.founders[GRAZER.index()];
    c.founders[DRY.index()].wade_height_fraction = 0.0;
    let mut f = Fauna::new(c);
    let start = at(4, 3, 5);
    let gate = at(7, 3, 5);
    let bank = at(10, 3, 5);
    let lake = [11, 4, 5];
    let founders = [GRAZER, DRY];
    for founder in founders {
        introduce(&mut f, &w, founder, start);
    }
    water(&mut w, lake, 0.1875);
    warm(&mut f, &w, &founders);
    for founder in founders {
        let field = f.drinking_field(founder).unwrap();
        assert_eq!(field.distance(start), Some(6));
        assert_eq!(field.route(bank), Some(DrinkRoute::Drink { cell: lake }));
        assert!(field.graph().face(at(11, 3, 5)).is_none(), "deep water is off the walking graph");
        assert_eq!(field.route(at(11, 3, 5)), None);
    }
    // The film is too thin to drink. It changes only the dry-footed lineage's graph.
    let cell = [gate.x, gate.y + 1, gate.z];
    water(&mut w, cell, MIN / 2.0);
    assert_eq!(warm(&mut f, &w, &founders).builds, 1);
    assert_eq!(f.drinking_field(GRAZER).unwrap().distance(start), Some(6));
    let dry = f.drinking_field(DRY).unwrap();
    assert!(dry.graph().face(gate).is_none(), "the entire crossing is under water");
    assert_eq!(dry.route(start), None);
    assert_eq!(dry.route(bank), Some(DrinkRoute::Drink { cell: lake }));
    water(&mut w, cell, SHALLOW - MIN / 2.0);
    warm(&mut f, &w, &founders);
    assert_eq!(f.drinking_field(GRAZER).unwrap().route(gate), Some(DrinkRoute::Drink { cell }));
    assert_eq!(f.drinking_field(DRY).unwrap().route(gate), None);
    assert_eq!(warm(&mut f, &w, &founders), DrinkWork::default(), "still water costs no field work");
}

#[test]
fn water_straddles_the_configured_drink_threshold_and_a_live_sip_rechecks_it() {
    let mut w = flat(Topology::Ring);
    let bank = at(8, 1, 6);
    let cell = [9, 2, 6];
    let delta = 0.00390625;
    let mut f = Fauna::new(config());
    introduce(&mut f, &w, GRAZER, bank);
    water(&mut w, cell, MIN - delta);
    warm(&mut f, &w, &[GRAZER]);
    assert_eq!(f.drinking_field(GRAZER).unwrap().route(bank), None);
    water(&mut w, cell, 2.0 * delta);
    warm(&mut f, &w, &[GRAZER]);
    assert_eq!(f.drinking_field(GRAZER).unwrap().route(bank), Some(DrinkRoute::Drink { cell }));

    let p = f.config().founder(GRAZER);
    let adult = p.adult_body();
    let sip = |w: &World| drink_source(&w.view(), bank, &adult, p.wade_depth_m(&adult), MIN, &FxHashSet::default());
    assert_eq!(sip(&w), Some(cell));
    water(&mut w, cell, -2.0 * delta);
    assert_eq!(sip(&w), None, "reject the stale donor before using the map again");
    warm(&mut f, &w, &[GRAZER]);
    assert_eq!(f.drinking_field(GRAZER).unwrap().route(bank), None);
}

#[test]
fn a_new_pond_across_the_torus_corner_beats_the_existing_bank() {
    let mut w = flat(Topology::Torus);
    let start = at(W - 1, 1, D - 1);
    let mut f = Fauna::new(config());
    introduce(&mut f, &w, GRAZER, start);
    water(&mut w, [W - 4, 2, D - 1], SHALLOW);
    warm(&mut f, &w, &[GRAZER]);
    assert_eq!(f.drinking_field(GRAZER).unwrap().distance(start), Some(2));

    let pond = [0, 2, 0];
    water(&mut w, pond, SHALLOW);
    warm(&mut f, &w, &[GRAZER]);
    let field = f.drinking_field(GRAZER).unwrap();
    let seam_banks = [at(W - 1, 1, 0), at(0, 1, D - 1)];
    for bank in seam_banks {
        assert_eq!(field.route(bank), Some(DrinkRoute::Drink { cell: pond }));
    }
    let Some(DrinkRoute::Walk { steps: 1, next }) = field.route(start) else {
        panic!("the corner face should be one step from a seam bank");
    };
    assert!(seam_banks.contains(&next));
}

#[test]
fn sliced_repair_shows_the_old_field_until_all_routes_match_a_fresh_search() {
    let mut w = flat(Topology::Torus);
    let start = at(3, 1, 4);
    let old_pond = [4, 2, 4];
    let survivor = [16, 2, 10];
    let new_pond = [5, 2, 5];
    let mut c = config();
    let budget = 11;
    c.maps.drink_work_per_tick = budget;
    let mut f = Fauna::new(c);
    introduce(&mut f, &w, GRAZER, start);
    water(&mut w, old_pond, SHALLOW);
    water(&mut w, survivor, SHALLOW);
    finish_initial_field(&mut f, &w, budget);
    assert_eq!(f.drinking_field(GRAZER).unwrap().route(start),
        Some(DrinkRoute::Drink { cell: old_pond }));

    water(&mut w, old_pond, -SHALLOW);
    water(&mut w, new_pond, SHALLOW);
    let mut hidden_relaxations = 0;
    for tick in 0..W * D {
        let work = warm(&mut f, &w, &[GRAZER]);
        assert_eq!(work.builds, 0, "water-only edit on tick {tick}");
        assert!(work.work_items <= budget, "work {work:?} on tick {tick}");
        // THIRST-SHOWN: the last complete field stays shown while the repair runs behind it.
        let field = f.drinking_field(GRAZER).expect("the last complete field stays shown");
        if !f.drinking_field_updating(GRAZER) {
            assert!(hidden_relaxations > 1, "distance repair itself should span several ticks");
            check_routes(field, &level_sources(&[survivor, new_pond]), "completed mixed repair");
            return;
        }
        assert_eq!(field.route(start), Some(DrinkRoute::Drink { cell: old_pond }),
            "the old field is shown on tick {tick} while the repair runs");
        hidden_relaxations += usize::from(work.relaxed > 0);
    }
    panic!("the sliced repair never completed");
}

#[test]
fn a_pond_drained_mid_repair_is_never_published_as_a_donor() {
    let mut w = flat(Topology::Ring);
    let bank = at(6, 1, 6);
    let pond = [7, 2, 6];
    let budget = 11;
    let mut c = config();
    c.maps.drink_work_per_tick = budget;
    let mut f = Fauna::new(c);
    introduce(&mut f, &w, GRAZER, bank);
    finish_initial_field(&mut f, &w, budget);

    water(&mut w, pond, SHALLOW);
    let repairing = (0..W * D).any(|_| {
        let work = warm(&mut f, &w, &[GRAZER]);
        assert!(f.drinking_field_updating(GRAZER), "fixture: repair must still be running");
        assert_eq!(f.drinking_field(GRAZER).and_then(|field| field.route(bank)), None,
            "the old field, before the pond, is shown");
        work.relaxed > 0
    });
    assert!(repairing, "fixture: pond must already have been read");
    water(&mut w, pond, -SHALLOW);
    for _ in 0..W * D {
        warm(&mut f, &w, &[GRAZER]);
        let field = f.drinking_field(GRAZER).expect("a complete field stays shown");
        assert_eq!(field.route(bank), None, "no shown field has the drained pond as a donor");
        if !f.drinking_field_updating(GRAZER) {
            return;
        }
    }
    panic!("field did not finish after the pond drained");
}

#[test]
fn a_repair_publishes_while_water_keeps_changing() {
    let mut w = flat(Topology::Ring);
    let pond = [6, 2, 6];
    let budget = 11;
    let mut c = config();
    c.maps.drink_work_per_tick = budget;
    let mut f = Fauna::new(c);
    introduce(&mut f, &w, GRAZER, at(5, 1, 6));
    finish_initial_field(&mut f, &w, budget);

    water(&mut w, pond, SHALLOW);
    assert!(warm(&mut f, &w, &[GRAZER]).work_items <= budget);
    assert!(f.drinking_field_updating(GRAZER), "fixture: the repair spans ticks");
    let mut key = w.free_water_key();
    for tick in 0..W * D {
        // This puddle changes the journal every tick and stays below drinking depth.
        let depth = if tick % 2 == 0 { MIN / 2.0 } else { -MIN / 2.0 };
        water(&mut w, [18, 2, 10], depth);
        let next_key = w.free_water_key();
        assert_ne!(next_key, key, "fixture: a fresh water edit on tick {tick}");
        key = next_key;

        let work = warm(&mut f, &w, &[GRAZER]);
        assert_eq!(work.builds, 0, "sparse edit on tick {tick}");
        assert!(work.work_items <= budget, "work {work:?} on tick {tick}");
        if !f.drinking_field_updating(GRAZER) {
            let field = f.drinking_field(GRAZER).expect("a complete field");
            check_routes(field, &level_sources(&[pond]), "published during water edits");
            return;
        }
    }
    panic!("ongoing water edits kept the repair from completing");
}

#[test]
fn the_loftstrider_can_sip_when_the_surface_reaches_its_mouth_in_wadeable_water() {
    let c = config();
    let loft = Founder::Loftstrider;
    let phys = c.founders[loft.index()];
    let body = phys.adult_body();
    let wade = phys.wade_depth_m(&body);
    // A shallow shelf is below the browsing mouth. Higher water reaches it while wading.
    let low = SHALLOW;
    let in_reach = (body.mouth_floor_m + wade.min(body.mouth_ceiling_m)) / 2.0;
    assert!(MIN <= low && low < body.mouth_floor_m);
    assert!(body.mouth_floor_m <= in_reach && in_reach <= wade);
    let mut w = flat(Topology::Ring);
    let shore = at(10, 1, 8);
    let wading = at(11, 1, 8);
    let mut f = Fauna::new(c);
    introduce(&mut f, &w, loft, shore);
    for (level, face, label) in [(low, shore, "ordinary shelf"), (in_reach, wading, "surface at the mouth")] {
        // The bottom is level across this flooded shelf and its dry shore, so the
        // water depth equals the height of the surface above the feet.
        for x in 11..=19 {
            for z in 3..=12 {
                for layer in 0..(level / V).ceil() as u32 {
                    let cell = [x, 2 + layer, z];
                    let depth = (level - f64::from(layer) * V).min(V);
                    let old = w.view().free_at(i64::from(x), cell[1], z) * V;
                    if depth > old {
                        water(&mut w, cell, depth - old);
                    }
                }
            }
        }
        warm(&mut f, &w, &[loft]);
        let field = f.drinking_field(loft).expect(label);
        let surface_cell = [wading.x, wading.y + (level / V).ceil() as u32, wading.z];
        assert_eq!(field.route(face), Some(DrinkRoute::Drink { cell: surface_cell }), "{label}");
    }
}

#[test]
fn ripple_snail_keeps_mains_wrapped_choice_and_equal_walk_tie_break() {
    let mut w = flat(Topology::Ring);
    let snail = Founder::RippleSnail;
    let mut c = config();
    c.maps.water_fields = true;
    c.maps.water_film_every_s = 2.0;
    c.teachers.route_detour = 1.0;
    let p = &mut c.founders[snail.index()];
    p.adult_width_m = V;
    p.adult_height_m = V;
    p.adult_length_m = V;
    p.step_up_m = V;
    p.step_down_m = V;
    p.climbs_walls = false;
    p.aquatic = true;
    p.water_margin_m = 0.0;
    let am = p.amphibious.as_mut().unwrap();
    am.on_land = true;
    am.water_search_m = 2.0;
    am.roam_search_m = 2.0;
    let mut f = Fauna::new(c);
    let start = at(0, 1, 6);
    introduce(&mut f, &w, snail, start);
    let id = f.animals()[0].id;
    {
        let mut a = f.body_mut(id);
        a.mobility.ashore = true;
        a.mobility.mode = crate::MobilityMode::Ground;
    }
    let plants = crate::reflex_test_support::plants();
    let west = at(W - 2, 1, 6);
    let east = at(2, 1, 6);
    water(&mut w, [4, 2, 6], SHALLOW);
    water(&mut w, [west.x, 2, west.z], SHALLOW);
    // Main's water facts select standing water at margin zero. Its field walks two
    // wrapped edges west versus four east. At a tie, it takes x=1 before x=W-1
    // because its descent uses the lowest (y, x, z) key among equal next steps.
    for (tick, expected) in [(0, west), (1, east)] {
        if tick == 1 {
            water(&mut w, [east.x, 2, east.z], SHALLOW);
        }
        f.probe_set_tick(tick);
        crate::maps::water::warm(f.core_mut(), &w.view(), &plants.view());
        let goal = f.lane(|lane| crate::step::to_water(lane, 0, &w.view(), &plants.view()));
        assert_eq!(goal.and_then(|(_, key)| key), Some(crate::FaunaCore::walk_key_face(expected)));
    }
}

#[test]
fn two_digs_across_the_torus_seam_open_a_bank_before_walkers_catch_up() {
    // Eight chunks leave room for a local patch on both sides of the z seam.
    // The raised path is three steps above bedrock, with a two-high lip at each end.
    let depth = crate::route_l0::CHUNK + 1;
    let mut w = World::empty(Config {
        width: 3 * crate::route_l0::CHUNK + 1, depth, height: 20, voxel_m: V,
        topology: Topology::Torus, ..Config::default()
    });
    let x = 12;
    for z in (depth - 3..depth).chain(0..=4) {
        let top = if z == depth - 1 || z == 0 { 5 } else { 3 };
        for y in 1..=top {
            material(&mut w, [x, y, z], Material::Rock);
        }
    }
    let start = at(x, 3, depth - 3);
    let pond = [x, 4, 4];
    water(&mut w, pond, SHALLOW);
    let walkers = [GRAZER, Founder::Loftstrider];
    let mut c = config();
    c.founders[walkers[1].index()] = c.founders[GRAZER.index()];
    c.teachers.route_water_every_s = 1.0;
    let period = cubarium_voxel::ticks_at_least_one(c.teachers.route_water_every_s);
    let budget = 256;
    c.maps.drink_work_per_tick = budget;
    let mut f = Fauna::new(c);
    introduce(&mut f, &w, GRAZER, start);
    finish_initial_field(&mut f, &w, budget);
    let mut fresh = f.clone(); // No movement terrain to patch.
    f.probe_warm_routes(&w.view(), &walkers);
    let mut control = f.clone(); // Same movement history, no drinking updates.
    let old = f.drinking_field(GRAZER).unwrap().graph.clone();
    assert_eq!(f.drinking_field(GRAZER).unwrap().route(start), None);

    // Interrupt the first sliced rebuild with the second dig. Both must be
    // accounted for from the original movement graph, still two lips behind.
    for slice in 0..64 {
        if slice < 2 {
            w.advance_tick();
            let z = [depth - 1, 0][slice];
            for y in 4..=5 {
                material(&mut w, [x, y, z], Material::Air);
            }
        }
        let work = warm(&mut f, &w, &[GRAZER]);
        assert_eq!(work, warm(&mut fresh, &w, &[GRAZER]));
        assert!(work.work_items <= budget);
        assert_eq!(work.builds, usize::from(slice < 2));
        let field = f.drinking_field(GRAZER).unwrap();
        if !f.drinking_field_updating(GRAZER) {
            assert!(slice > 1);
            break;
        }
        assert!(std::sync::Arc::ptr_eq(&field.graph, &old));
        assert_eq!(field.route(start), None);
    }
    assert!(!f.drinking_field_updating(GRAZER));
    let field = f.drinking_field(GRAZER).unwrap();
    let expected = fresh.drinking_field(GRAZER).unwrap();
    assert_eq!(field.graph().differs_from(expected.graph()), None);
    assert_eq!(field.distances, expected.distances);
    assert_eq!(field.sources, expected.sources);
    assert_eq!(field.route(start), Some(DrinkRoute::Walk { steps: 6, next: at(x, 3, depth - 2) }));
    assert_eq!(field.route(at(x, 3, 3)), Some(DrinkRoute::Drink { cell: pond }));
    control.probe_set_tick(f.tick());
    assert!(f.save() == control.save(), "the digs changed saved movement history early");

    // Let movement see the digs, then flood one new step. On the next water
    // read only the first walker should notice, the other one tick later.
    for arm in [&mut f, &mut control] {
        arm.probe_warm_routes(&w.view(), &walkers);
        assert_eq!(arm.route_stats().l0_patch_chunks, 2);
    }
    water(&mut w, [x, 4, 0], V);
    let due = f.tick() + period;
    for tick in [due, due + 1] {
        f.probe_set_tick(tick);
        control.probe_set_tick(tick);
        for who in walkers {
            let graph = f.probe_routes(&w.view(), who);
            assert_eq!(graph.differs_from(&control.probe_routes(&w.view(), who)), None);
            assert_eq!(graph.face(at(x, 3, 0)).is_none(), who == GRAZER || tick > due);
        }
        assert!(f.save() == control.save(), "movement diverged on tick {tick}");
    }
}

#[test]
fn drinking_after_a_submerged_raise_uses_the_renumbered_graph_for_the_next_dig() {
    // Four chunks permit a local edit. The raised path has a two-high lip
    // between the grazer and the only bank. The pond is two cells deep.
    let side = crate::route_l0::CHUNK + 1;
    let mut w = World::empty(Config { width: side, depth: side, height: 20, voxel_m: V, ..Config::default() });
    for x in 9..=20 {
        let top = match x { 14 => 5, 20 => 2, _ => 3 };
        for y in 1..=top {
            material(&mut w, [x, y, 12], Material::Rock);
        }
    }
    let pond = [20, 4, 12];
    water(&mut w, [20, 3, 12], V);
    water(&mut w, pond, V);
    let start = at(9, 3, 12);
    let bank = at(19, 3, 12);
    let mut f = Fauna::new(config());
    introduce(&mut f, &w, GRAZER, start);
    let mut fresh = f.clone();
    let old = f.probe_routes(&w.view(), GRAZER);

    // Movement keeps its public graph because the new pond floor is still
    // submerged. Moving the floor up to path level renumbers the dry path.
    w.advance_tick();
    material(&mut w, [20, 3, 12], Material::Rock);
    f.probe_set_tick(1);
    assert!(std::sync::Arc::ptr_eq(&old, &f.probe_routes(&w.view(), GRAZER)));
    let twin = f.pack_routes[&GRAZER.index()].shaped.as_ref().expect("renumbered terrain");
    assert_ne!(old.face(bank), twin.face(bank));
    assert_eq!(twin.face(at(20, 3, 12)), None);

    // Only drinking sees the open path. Require a local repair, since a
    // whole export would also give the right answer with a broken splice.
    w.advance_tick();
    for y in 4..=5 {
        material(&mut w, [14, y, 12], Material::Air);
    }
    let view = w.view();
    let terrain = f.drinking_terrain(GRAZER, &view, &std::cell::OnceCell::new()).unwrap();
    let (from, _) = terrain.splice.as_ref().expect("local dig");
    assert!(std::ptr::eq(*from, twin.as_ref()));
    let mut keep = Vec::new();
    terrain.shape.wadeable(&view, &mut keep);
    let repaired = terrain.repair_labels(&keep).expect("local label repair");

    warm(&mut f, &w, &[GRAZER]);
    warm(&mut fresh, &w, &[GRAZER]);
    let field = f.drinking_field(GRAZER).unwrap();
    let expected = fresh.drinking_field(GRAZER).unwrap();
    assert_eq!(repaired.differs_from(expected.graph()), None);
    assert_eq!(field.graph().differs_from(expected.graph()), None);
    assert_eq!(field.sources, expected.sources);
    assert_eq!(field.distances, expected.distances);
    assert_eq!(field.route(bank), Some(DrinkRoute::Drink { cell: pond }));
    assert_eq!(field.distance(start), Some(10));
    assert_eq!(field.route(at(20, 3, 12)), None);
}
