//! SCHEDULE-TESTS: the independent tests of MAPS-SPREAD (the water map re-read a run of
//! faces a tick, and its distances updated from the faces that flipped).
//!
//! The laws, from Wrysk's approval (2026-11-30: "re-phasing the water map and four cue fields
//! across ticks (same rules and period)"):
//! - after every warm, each face's water and wet-bank facts are the world's as of some tick
//!   in the last period `(t - p, t]`, where `p` is the facts' period (the M3 timer capped at
//!   one second, in ticks), whatever warms were skipped;
//! - the distances are a whole search ([`RouteGraph::distances_multi`], an independent
//!   reference: it is the search the map ran whole before MAPS-SPREAD) over the facts the map
//!   holds, never over fresher ones;
//! - the result is the same at 1, 2 and 8 threads and for a clone; a load reads afresh.
//!
//! Nothing here reads the run layout ([`run_faces`], [`run_of_tick`]): the oracle for a
//! face's facts is a whole re-read of the world on each tick of the window, so a run that
//! leaves a face out, or a skipped warm that is not caught up, fails whatever the layout.
use super::*;
use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};

/// An 8 x 8 soil floor at 0.25 m, `y = 1` solid.
fn floor(topology: Topology) -> World {
    let mut w = World::empty(Config { width: 8, depth: 8, height: 12, voxel_m: 0.25, topology, ..Config::default() });
    for x in 0..8 {
        for z in 0..8 {
            w.apply(Edit::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    w
}

fn rock_wall(w: &mut World, x: i64, door_z: Option<u32>) {
    for z in 0..8 {
        if Some(z) == door_z {
            continue;
        }
        for y in 2..9 {
            w.apply(Edit::SetMaterial { x, y, z, material: Material::Rock });
        }
    }
}

/// A small ripple-snail's walking graph of `w`.
fn graph(w: &World) -> RouteGraph {
    let mut c = crate::FaunaConfig::default();
    let p = &mut c.founders[Founder::RippleSnail.index()];
    p.adult_length_m = 0.1;
    p.adult_width_m = 0.1;
    p.adult_height_m = 0.1;
    p.climbs_walls = false;
    c.walking_graph(&w.view(), c.founder(Founder::RippleSnail))
}

fn face_at(g: &RouteGraph, x: u32, z: u32) -> usize {
    g.faces.iter().position(|s| s.x == x && s.z == z).unwrap_or_else(|| panic!("a face at ({x}, {z})"))
}

/// **`redistance` equals a whole search after every single flip and every pair of flips**,
/// exhaustively, from three source sets (none, one, two), at bounds 0, 1, 3 and unbounded,
/// on: a torus floor, a ring floor (walls at its ends), a wall with a door, a stacked floor,
/// a floor cut in two by doorless walls (sources added and removed in a part the other
/// cannot reach), and a wet-masked floor (masked faces flipping, which the whole search
/// ignores). A pair covers an addition and a removal in one update, the last source removed
/// (every distance unreachable) and two sources removed together; each pair is applied in
/// both orders of the flip list, which the contract leaves free ("each once, any order").
#[test]
fn redistance_equals_a_whole_search_for_every_single_and_pair_of_flips() {
    let torus = floor(Topology::Torus);
    let ring = floor(Topology::Ring);
    let mut door = floor(Topology::Torus);
    rock_wall(&mut door, 3, Some(4));
    let mut stack = floor(Topology::Torus);
    for x in 1..7 {
        for z in 1..7 {
            stack.apply(Edit::SetMaterial { x, y: 5, z, material: Material::Rock });
        }
    }
    let mut split = floor(Topology::Torus);
    rock_wall(&mut split, 2, None);
    rock_wall(&mut split, 5, None);
    let mut graphs: Vec<(&str, RouteGraph)> =
        vec![("torus", graph(&torus)), ("ring", graph(&ring)), ("door", graph(&door)), ("stack", graph(&stack)), ("split", graph(&split))];
    // The wet mask: a 2 x 3 block of the torus floor's nodes under deep water.
    let base = graph(&torus);
    let masked: Vec<(u32, bool)> = [(2u32, 2u32), (3, 2), (2, 3), (3, 3), (2, 4), (3, 4)].iter().map(|&(x, z)| (face_at(&base, x, z) as u32, true)).collect();
    let (wet, _) = base.rewet(&masked);
    assert!(masked.iter().all(|&(i, _)| !wet.is_node(i as usize)), "setup: the block is masked");
    graphs.push(("masked", wet));

    // Setup: the split floor really is two parts (x = 3, 4 and x = 6, 7, 0, 1).
    {
        let g = &graphs[4].1;
        let reach = g.distances(face_at(g, 3, 0), u32::MAX);
        assert!(!reach.contains_key(&face_at(g, 0, 0)), "setup: the split floor's parts do not meet");
        assert!(reach.contains_key(&face_at(g, 4, 7)), "setup: a part is connected within");
    }

    let mut checked = 0usize;
    for (name, g) in &graphs {
        let n = g.faces.len();
        let src_a = face_at(g, if *name == "split" { 3 } else { 0 }, 0);
        let src_b = face_at(g, if *name == "split" { 7 } else { 5 }, 5);
        let bases: [Vec<usize>; 3] = [vec![], vec![src_a], vec![src_a, src_b]];
        for bound in [0u32, 1, 3, u32::MAX] {
            for base in &bases {
                let mut on0 = vec![false; n];
                for &i in base {
                    on0[i] = true;
                }
                let sources = |on: &[bool]| on.iter().enumerate().filter_map(|(i, &s)| s.then_some(i)).collect::<Vec<_>>();
                let d0 = g.distances_multi(sources(&on0), bound);
                for i in 0..n {
                    for j in i..n {
                        let mut on = on0.clone();
                        on[i] = !on[i];
                        if j != i {
                            on[j] = !on[j];
                        }
                        let want = g.distances_multi(sources(&on), bound);
                        let orders: Vec<Vec<usize>> = if i == j { vec![vec![i]] } else { vec![vec![i, j], vec![j, i]] };
                        for flipped in orders {
                            let mut d = d0.clone();
                            redistance(g, &mut d, |k| on[k], &flipped, bound);
                            assert!(
                                d == want,
                                "{name}, bound {bound}, sources {base:?}, flipped {flipped:?}: the updated distances differ from a whole search"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    eprintln!("redistance single/pair cases checked={checked}");
}

// ---- The warm, over time ----

const FACT_BITS: u32 = WATER | WET_LAND;

/// A shallow film of water on face `(x, 2, z)` of the flat fixture: water to the map's read
/// (any standing depth), far shallower than a ripple-snail wades, so the walking graph keeps
/// its mask and the map follows the flips without a reset.
fn shallow(w: &World) -> f64 {
    0.02 * w.config().voxel_volume()
}

fn flood(w: &mut World, x: u32, z: u32) {
    let v = shallow(w);
    w.apply(Edit::AddWater { x: i64::from(x), y: 3, z, volume_m3: v });
}

fn drain(w: &mut World, x: u32, z: u32) {
    let v = 4.0 * shallow(w);
    w.apply(Edit::RemoveWater { x: i64::from(x), y: 3, z, volume_m3: v });
}

/// The world's changes, applied before the tick's warm reads it.
fn events(w: &mut World, tick: u64) {
    let all = |w: &mut World, f: fn(&mut World, u32, u32)| {
        for x in 0..25 {
            for z in 0..25 {
                f(w, x, z);
            }
        }
    };
    match tick {
        3 => flood(w, 5, 5),
        8 => {
            // A removal and an addition on neighbouring faces in one read.
            drain(w, 5, 5);
            flood(w, 6, 5);
        }
        // Every face flips (a whole search; a face a run leaves out keeps a stale fact).
        15 => all(w, flood),
        24 => {
            all(w, drain);
            flood(w, 20, 20);
        }
        // Inside skipped warms.
        40 => flood(w, 12, 3),
        60 => drain(w, 20, 20),
        // The last water goes.
        80 => drain(w, 12, 3),
        100 => flood(w, 2, 22),
        120 => flood(w, 17, 9),
        121 => drain(w, 17, 9),
        _ => {}
    }
}

/// Warms skipped (no ripple-snail due): gaps of 2 (29 -> 31), 19 (31 -> 50), 21 (50 -> 71),
/// 20 (71 -> 91) and 21 (91 -> 112) ticks between warms.
fn skipped(tick: u64) -> bool {
    tick == 30 || (32..=49).contains(&tick) || (51..=70).contains(&tick) || (72..=90).contains(&tick) || (92..=111).contains(&tick)
}

/// The distances a whole search gives over `field`'s own facts.
fn searched(field: &WaterField, f: &crate::Fauna) -> (Vec<u16>, Vec<u16>) {
    let phys = *f.config.founder(Founder::RippleSnail);
    let am = phys.amphibious.expect("an amphibian");
    let detour = f.config.teachers.route_detour;
    let of = |bit: u32| field.nodes.iter().enumerate().filter_map(move |(i, n)| (n.facts & bit != 0).then_some(i));
    (
        field.graph.distances_multi(of(WATER), steps(detour, am.water_search_m, field.graph.voxel_m())),
        field.graph.distances_multi(of(WET_LAND), steps(detour, am.roam_search_m, field.graph.voxel_m())),
    )
}

fn assert_distances_are_a_search_of_the_facts(label: &str, tick: u64, f: &crate::Fauna) {
    let field = f.maps.water.0.as_ref().expect("warmed");
    let (water, land) = searched(field, f);
    assert!(field.nodes.iter().map(|n| n.water).eq(water.iter().copied()), "{label} tick {tick}: the water distances are not a whole search of the facts held");
    assert!(field.nodes.iter().map(|n| n.land).eq(land.iter().copied()), "{label} tick {tick}: the bank distances are not a whole search of the facts held");
}

/// Every face's facts are the world's as of some tick in `(tick - period, tick]`.
fn assert_facts_within_a_period(label: &str, tick: u64, period: u64, f: &crate::Fauna, truth: &[(u64, Vec<u32>)]) {
    let field = f.maps.water.0.as_ref().expect("warmed");
    let window: Vec<&Vec<u32>> = truth.iter().filter(|(t, _)| *t + period > tick && *t <= tick).map(|(_, v)| v).collect();
    assert_eq!(window.len() as u64, period.min(tick + 1), "the truth covers the window");
    for (i, node) in field.nodes.iter().enumerate() {
        let got = node.facts & FACT_BITS;
        assert!(
            window.iter().any(|v| v[i] & FACT_BITS == got),
            "{label} tick {tick}: face {i} {:?} holds facts {got:#b}, the world's on none of the last {period} ticks ({:?})",
            field.graph.faces[i],
            window.iter().map(|v| v[i] & FACT_BITS).collect::<Vec<_>>()
        );
    }
}

/// **The water map at every warm: facts no older than one period, distances a whole search
/// of the facts held; the same at 1, 2 and 8 threads, for a clone taken mid-period, and for
/// a layer loaded mid-period.** On the flat fixture, at the facts' period of 10 ticks
/// (`route_water_every_s` 0.5 s) and of 20 (3 s, capped at the one second): single faces
/// flood and drain, an addition and a removal land in one read, every face floods and drains
/// (whole searches), the last water drains, and warms are skipped for 2, 19, 20 and 21 ticks
/// with the world changing inside the gaps; the film's own timer (7 ticks) falls on warms
/// that also owe runs. The truth on each tick is a whole re-read of the world (a layer
/// with no map, warmed).
#[test]
fn the_water_map_holds_facts_within_a_period_and_a_search_of_them_at_every_warm() {
    for every_s in [0.5, 3.0] {
        let mut w = crate::reflex_test_support::flat(Topology::Torus);
        let mut flora = crate::reflex_test_support::plants();
        crate::reflex_test_support::seed_land_film(&mut w, &mut flora);
        let mut a = crate::reflex_test_support::snail(&w, 10, 12);
        let mut cfg = (*a.config).clone();
        cfg.teachers.route_water_every_s = every_s;
        cfg.maps.water_film_every_s = 0.35;
        a.config = Arc::new(cfg);
        let period = cubarium_voxel::ticks_at_least_one(every_s.min(1.0));
        assert_eq!(period, if every_s < 1.0 { 10 } else { 20 }, "setup: the facts' period in ticks");
        let copy = |f: &crate::Fauna| crate::snapshot::decode(&crate::snapshot::encode(f)).expect("the layer loads");
        let mut oracle = copy(&a);
        let (mut b, mut c) = (copy(&a), copy(&a));
        a.pool_threads = 1;
        b.pool_threads = 2;
        c.pool_threads = 8;
        let mut clone: Option<crate::Fauna> = None;
        let mut loaded: Option<crate::Fauna> = None;
        let mut truth: Vec<(u64, Vec<u32>)> = Vec::new();
        let (mut kept_flips, mut stale_seen, mut film_with_runs) = (0, 0, 0);
        let mut last: Option<(Arc<WaterField>, u64)> = None;
        for tick in 0..=140u64 {
            events(&mut w, tick);
            let (view, fv) = (w.view(), flora.view());
            oracle.tick = tick;
            oracle.maps.water.0 = None;
            warm(&mut oracle, &view, &fv);
            let now = oracle.maps.water.0.as_ref().expect("the oracle warmed");
            truth.push((tick, now.nodes.iter().map(|n| n.facts).collect()));
            if tick == 7 {
                clone = Some(a.clone());
            }
            if tick == 13 {
                let l = copy(&a);
                assert!(l.maps.water.0.is_none(), "the map is not saved");
                loaded = Some(l);
            }
            if tick > 0 && skipped(tick) {
                continue;
            }
            let mut layers: Vec<(&str, &mut crate::Fauna)> = vec![("1 thread", &mut a), ("2 threads", &mut b), ("8 threads", &mut c)];
            if let Some(l) = clone.as_mut() {
                layers.push(("clone", l));
            }
            if let Some(l) = loaded.as_mut() {
                layers.push(("loaded", l));
            }
            for (label, f) in layers.iter_mut() {
                let (label, f): (&str, &mut crate::Fauna) = (label, f);
                f.tick = tick;
                warm(f, &view, &fv);
                assert_distances_are_a_search_of_the_facts(label, tick, f);
                assert_facts_within_a_period(label, tick, period, f, &truth);
            }
            let nodes = |f: &crate::Fauna| f.maps.water.0.as_ref().unwrap().nodes.clone();
            let ours = nodes(&a);
            assert!(ours == nodes(&b) && ours == nodes(&c), "tick {tick}: the map differs between 1, 2 and 8 threads");
            if let Some(l) = clone.as_ref() {
                assert!(ours == nodes(l), "tick {tick}: the clone taken on tick 7 follows its own copy of the schedule");
            }
            // Non-vacuity: flips followed without a reset; a fact actually older than the
            // tick (so the window matters); the film read on a warm that owed runs.
            let field = a.maps.water.0.clone().unwrap();
            if let Some((was, at)) = &last {
                let same_graph = Arc::ptr_eq(&was.graph, &field.graph);
                if same_graph && was.nodes.iter().zip(&field.nodes).any(|(p, q)| p.facts & FACT_BITS != q.facts & FACT_BITS) {
                    kept_flips += 1;
                }
                if field.film_at == tick && was.film_at != tick && tick - at > 1 {
                    film_with_runs += 1;
                }
            }
            let latest = &truth.last().unwrap().1;
            if field.nodes.iter().zip(latest).any(|(n, t)| n.facts & FACT_BITS != t & FACT_BITS) {
                stale_seen += 1;
            }
            last = Some((field, tick));
        }
        eprintln!("water map every_s {every_s}: period {period}, warms following flips without a reset {kept_flips}, warms holding an older fact {stale_seen}, film on a catch-up warm {film_with_runs}");
        assert!(kept_flips >= 3, "non-vacuous: the map followed flips without a reset ({kept_flips})");
        assert!(stale_seen >= 3, "non-vacuous: some warms held facts older than the tick ({stale_seen})");
        assert!(film_with_runs >= 1, "non-vacuous: the film's timer fell on a warm that owed several runs");
    }
}

/// Keep the old water and film facts across a load. A material swap leaves
/// the passage graph intact, a dig invalidates it even before the next warm.
#[test]
fn load_equal_held_water_facts_across_edits() {
    for edit in [None, Some(Material::Rock), Some(Material::Air)] {
        let mut w = crate::reflex_test_support::flat(Topology::Torus);
        let mut flora = crate::reflex_test_support::plants();
        crate::reflex_test_support::seed_land_film(&mut w, &mut flora);
        let mut a = crate::reflex_test_support::snail(&w, 10, 12);
        warm(&mut a, &w.view(), &flora.view());
        let site = Site { x: 14, y: 2, z: 12 };
        assert!(flora.take_film(site, 1.0).is_some());
        w.apply(Edit::AddWater { x: 14, y: 3, z: 12, volume_m3: w.config().voxel_volume() });
        if let Some(material) = edit {
            w.apply(Edit::SetMaterial { x: 1, y: 2, z: 0, material });
        }
        let (w2, f2) = crate::reflex_test_support::reload(&w, &flora);
        let mut b = crate::Fauna::load_in_world(&a.save(), &w2).unwrap();
        assert!(a.save() == b.save(), "checkpoint before a warm, {edit:?}");
        for tick in [1, 3, 4, 12, 25] {
            a.tick = tick;
            b.tick = tick;
            warm(&mut a, &w.view(), &flora.view());
            warm(&mut b, &w2.view(), &f2.view());
            let left = a.maps.water.0.as_ref().unwrap();
            let right = b.maps.water.0.as_ref().unwrap();
            assert_eq!((left.read_through, left.film_at), (right.read_through, right.film_at));
            assert!(left.nodes == right.nodes, "held facts and both searches at {tick}, {edit:?}");
        }
    }
}

#[test]
fn load_equal_save_copy_survives_later_edits_to_the_live_world() {
    let mut world = crate::reflex_test_support::flat(Topology::Torus);
    let flora = crate::reflex_test_support::plants();
    let mut fauna = crate::reflex_test_support::snail(&world, 10, 12);
    warm(&mut fauna, &world.view(), &flora.view());
    let bytes = fauna.save();
    let loaded = crate::Fauna::load_in_world(&bytes, &world).unwrap();
    let (live_copy, loaded_copy) = (fauna.clone_for_save(), loaded.clone_for_save());
    world.apply(Edit::SetMaterial { x: 1, y: 2, z: 0, material: Material::Air });
    assert!(fauna.save() != bytes, "edit must invalidate the live water map");
    assert!(live_copy.save() == bytes);
    assert!(loaded_copy.save() == bytes);
    assert!(loaded.clone_for_save().save() == loaded.save(), "already invalid at capture");
}

#[test]
fn load_equal_a_clone_rebinds_its_checkpoint_to_its_own_world() {
    let mut world = crate::reflex_test_support::flat(Topology::Torus);
    let flora = crate::reflex_test_support::plants();
    let mut fauna = crate::reflex_test_support::snail(&world, 10, 12);
    warm(&mut fauna, &world.view(), &flora.view());
    let bytes = fauna.save();
    let mut fork = world.clone();
    let mut copy = fauna.clone();
    copy.prepare_routes(&fork.view(), 1);
    assert!(copy.save() == bytes);

    let dig = Edit::SetMaterial { x: 1, y: 2, z: 0, material: Material::Air };
    fork.apply(dig.clone());
    assert!(copy.save() != bytes, "the bound copy follows its own world's edits");
    assert!(fauna.save() == bytes);

    // Even an edit reverted before binding invalidates a captured checkpoint.
    let mut late = fauna.clone();
    let material = world.view().material_at(1, 2, 0);
    world.apply(dig);
    world.apply(Edit::SetMaterial { x: 1, y: 2, z: 0, material });
    late.prepare_routes(&world.view(), 1);
    assert!(late.save() == fauna.save());
    assert!(late.save() != bytes, "the captured map cannot bind to an edited world");
}
