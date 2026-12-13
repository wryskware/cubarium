use super::*;
use crate::{Command, FaunaConfig, StartingStores};
use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};

mod independent;
mod recheck_indep_tests;
mod shown_indep;

const V: f64 = 0.25;
const GRAZER: Founder = Founder::Browser;

fn empty(topology: Topology) -> World {
    World::empty(Config { width: 24, depth: 24, height: 20, voxel_m: V, topology, ..Config::default() })
}

fn floor(topology: Topology) -> World {
    let mut w = empty(topology);
    for z in 0..24 {
        for x in 0..24 {
            material(&mut w, [x, 1, z], Material::Rock);
        }
    }
    w
}

fn material(w: &mut World, [x, y, z]: WaterCell, material: Material) {
    w.apply(Edit::SetMaterial { x: i64::from(x), y, z, material });
}

fn water(w: &mut World, [x, y, z]: WaterCell, depth: f64) {
    let volume_m3 = depth.abs() * V * V;
    let x = i64::from(x);
    w.apply(if depth > 0.0 {
        Edit::AddWater { x, y, z, volume_m3 }
    } else {
        Edit::RemoveWater { x, y, z, volume_m3 }
    });
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[GRAZER.index()];
    p.adult_width_m = V;
    p.adult_height_m = V;
    p.adult_length_m = V;
    p.mouth_reach_length_fraction = 0.5;
    p.mouth_floor_fraction = 0.0;
    p.mouth_ceiling_fraction = 2.0;
    p.step_up_m = V;
    p.step_down_m = V;
    p.climbs_walls = false;
    p.wade_height_fraction = 0.5;
    c.route_clearance_m = 0.0;
    c.route_line_clearance_m = 0.0;
    c
}

fn grazer(c: FaunaConfig, w: &World, at: Site) -> Fauna {
    let mut f = Fauna::new(c);
    assert!(f.apply(w, Command::IntroduceFounder {
        x: i64::from(at.x), z: at.z, founder: GRAZER, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    f
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

fn check_bfs(field: &DrinkField, sources: &[(Site, WaterCell)]) {
    let graph = field.graph();
    let mut expected = vec![None; graph.faces.len()];
    let mut queue = VecDeque::new();
    for &(face, cell) in sources {
        let i = graph.face(face).expect("source is a live face");
        expected[i] = Some(0);
        queue.push_back(i);
        assert_eq!(field.route(face), Some(DrinkRoute::Drink { cell }));
    }
    while let Some(i) = queue.pop_front() {
        for j in graph.row(i) {
            if expected[j].is_none() {
                expected[j] = Some(expected[i].unwrap() + 1);
                queue.push_back(j);
            }
        }
    }
    for (i, &face) in graph.faces.iter().enumerate() {
        assert_eq!(field.distance(face), expected[i], "{face:?}");
        match field.route(face) {
            Some(DrinkRoute::Walk { steps, next }) => {
                assert_eq!(field.distance(next), Some(steps - 1));
                assert!(graph.row(i).any(|j| graph.faces[j] == next));
            }
            None => assert_eq!(expected[i], None),
            Some(DrinkRoute::Drink { .. }) => assert_eq!(expected[i], Some(0)),
        }
    }
}

fn warm(f: &mut Fauna, w: &World, protected: &FxHashSet<WaterCell>) -> DrinkWork {
    let budget = f.config.maps.drink_work_per_tick;
    let mut total = DrinkWork::default();
    for _ in 0..2000 {
        let work = f.warm_drinking_fields(&w.view(), &[GRAZER], protected);
        assert!(work.work_items <= budget);
        total.builds += work.builds;
        total.repairs += work.repairs;
        total.rechecked += work.rechecked;
        total.relaxed += work.relaxed;
        total.work_items += work.work_items;
        if f.drinking_field(GRAZER).is_some() && !f.drinking_field_updating(GRAZER) {
            return total;
        }
    }
    panic!("the drinking field never finished");
}

fn sources(x: u32, z: u32) -> [(Site, WaterCell); 5] {
    [site(x, z), site(x - 1, z), site(x + 1, z), site(x, z - 1), site(x, z + 1)]
        .map(|face| (face, [x, 2, z]))
}

#[test]
fn warming_a_bank_preserves_saved_state_before_and_after_walkers_prepare_routes() {
    let mut w = floor(Topology::Ring);
    let mut f = grazer(config(), &w, site(9, 9));
    let cell = [10, 2, 9];
    water(&mut w, cell, 0.0625);
    for prepared in [false, true] {
        if prepared {
            f.prepare_routes(&w.view(), 1);
            w.advance_tick();
        }
        let before = f.save();
        warm(&mut f, &w, &FxHashSet::default());
        assert_eq!(f.drinking_field(GRAZER).unwrap().route(site(9, 9)), Some(DrinkRoute::Drink { cell }));
        assert!(f.save() == before, "warming changed saved fauna with prepared routes = {prepared}");
    }
}

#[test]
fn stale_walkers_share_a_private_patch_with_live_water_and_per_lineage_doors() {
    // Four chunks allow a local patch. Put the edit well inside the first one.
    let side = crate::route_l0::CHUNK + 1;
    let mut w = World::empty(Config { width: side, depth: side, height: 20, voxel_m: V, ..Config::default() });
    for z in 0..side {
        for x in 0..side {
            material(&mut w, [x, 1, z], Material::Rock);
        }
    }
    let mut c = config();
    c.founders[Founder::Colonist.index()] = c.founders[GRAZER.index()];
    c.maps.drink_work_per_tick = 8 * (side * side) as usize;
    let mut f = grazer(c, &w, site(9, 9));
    assert!(f.apply(&w, Command::IntroduceFounder {
        x: 16, z: 9, founder: Founder::Colonist, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    // The first request sees doors as open. Its patch must still close them to grazers.
    let founders = [Founder::Colonist, GRAZER];
    f.maps.drinking.first = founders[0].index();
    let mut fresh = f.clone();
    let old = founders.map(|who| f.probe_routes(&w.view(), who));
    w.advance_tick();
    material(&mut w, [11, 1, 12], Material::Air);
    material(&mut w, [12, 2, 12], Material::Door);
    water(&mut w, [14, 2, 12], V);
    water(&mut w, [24, 2, 12], V);
    let view = w.view();
    let before = f.save();
    let patch = OnceCell::new();
    for who in founders {
        let bank = f.drinking_terrain(who, &view, &patch).unwrap();
        let mut keep = Vec::new();
        bank.shape.wadeable(&crate::passage_view(&view, who.passes_doors()), &mut keep);
        let repaired = bank.repair_labels(&keep).expect("a small dig repairs labels locally");
        assert_eq!(repaired.differs_from(&bank.shape.graph(&keep)), None);
        assert_eq!(repaired.face(site(24, 12)), None, "new deep water outside the dig");
    }
    assert_eq!(patch.get().unwrap().as_ref().unwrap().key(), view.solid_cache_key());
    let protected = FxHashSet::default();
    let work = f.warm_drinking_fields(&view, &founders, &protected);
    assert_eq!(work.builds, 2);
    assert_eq!(work, fresh.warm_drinking_fields(&view, &founders, &protected));
    for (who, old) in founders.into_iter().zip(old) {
        let field = f.drinking_field(who).unwrap();
        let expected = fresh.drinking_field(who).unwrap();
        assert!(Arc::ptr_eq(&old, &f.pack_routes[&who.index()].graph));
        assert!(!Arc::ptr_eq(&old, &field.graph));
        assert!(field.graph.same_shape(expected.graph()));
        assert_eq!(field.graph.differs_from(expected.graph()), None);
        assert_eq!(field.graph.face(site(12, 12)).is_some(), who.passes_doors());
        assert_eq!(field.graph.face(site(14, 12)), None);
        assert_eq!(field.distances, expected.distances);
        assert_eq!(field.sources, expected.sources);
    }
    assert_eq!(f.warm_drinking_fields(&view, &founders, &protected), DrinkWork::default());
    assert!(f.save() == before, "private patch changed movement history");
}

#[test]
fn an_edit_over_the_patch_limit_uses_fresh_terrain() {
    let mut w = floor(Topology::Ring);
    let mut f = grazer(config(), &w, site(9, 9));
    f.probe_routes(&w.view(), GRAZER);
    material(&mut w, [10, 2, 9], Material::Rock);
    let patch = OnceCell::new();
    assert!(f.drinking_terrain(GRAZER, &w.view(), &patch).is_none());
    assert!(matches!(patch.get(), Some(None)));
    assert_eq!(warm(&mut f, &w, &FxHashSet::default()).builds, 1);
    let fresh = f.config.walking_graph(&w.view(), f.config.founder(GRAZER));
    assert_eq!(f.drinking_field(GRAZER).unwrap().graph.differs_from(&fresh), None);
}

#[test]
fn a_single_puddle_needs_five_full_checks_but_still_charges_the_entire_brick() {
    let mut w = floor(Topology::Ring);
    let c = config();
    let p = c.founder(GRAZER);
    let adult = p.adult_body();
    let reach = Reach::new(&adult, p.wade_depth_m(&adult), c.maps.min_drink_depth_m, V);
    let protected = FxHashSet::default();
    let view = w.view();
    let graph = Arc::new(c.walking_graph(&view, p));
    let mut entry = Entry::build(graph, view.solid_cache_key(), view.free_water_key(), reach);
    entry.advance(&view, &protected, usize::MAX, &mut DrinkWork::default());

    water(&mut w, [10, 2, 10], c.maps.min_drink_depth_m * 4.0);
    let view = w.view();
    let (wet, _) = view.wet_solid_masks().unwrap();
    let faces = &entry.field.bricks[&(1, 0, 1)];
    let n = faces.len();
    assert_eq!(n, (BRICK * BRICK) as usize);
    assert_eq!(faces.iter().filter(|&&i| !dry_face(&view, wet, entry.field.graph.faces[i])).count(), 5);
    entry.refresh(&view, view.free_water_key(), &mut DrinkWork::default());

    // The same rows without trusted masks must take the direct path.
    let mut direct = VoxelView::of_terrain(view.config, view.material, view.ledger);
    direct.free = view.free;
    for current in [view, direct] {
        let mut run = entry.clone();
        let mut work = DrinkWork::default();
        run.advance(&current, &protected, n, &mut work);
        assert_eq!((work.rechecked, work.work_items, work.repairs), (n, n, 0));
        run.advance(&current, &protected, n + 1, &mut work);
        assert_eq!((work.rechecked, work.work_items, work.repairs), (n, n + 1, 0));
        run.advance(&current, &protected, usize::MAX, &mut work);
        assert_eq!(work.repairs, 1);
        check_bfs(&run.field, &sources(10, 10));
    }
}

#[test]
fn dry_check_keeps_all_three_neighbour_rows_across_mask_words() {
    let mut w = World::empty(Config { width: 5, depth: 5, height: 140, voxel_m: V, ..Config::default() });
    for y in [125, 126, 127, 128, 132] {
        let face = Site { x: 2, y, z: 2 };
        for dy in 0..=2 {
            let cell = [3, y + dy, 2];
            water(&mut w, cell, V / 4.0);
            let view = w.view();
            assert!(!dry_face(&view, view.wet_solid_masks().unwrap().0, face), "{cell:?}");
            water(&mut w, cell, -V / 4.0);
        }
    }
}

#[test]
fn pond_appears_grows_shrinks_and_vanishes_with_bounded_repairs() {
    let mut w = floor(Topology::Ring);
    let mut c = config();
    c.maps.drink_work_per_tick = 17;
    let mut f = grazer(c, &w, site(9, 9));
    let protected = FxHashSet::default();
    assert_eq!(warm(&mut f, &w, &protected).builds, 1);
    check_bfs(f.drinking_field(GRAZER).unwrap(), &[]);
    let depth = f.config.maps.min_drink_depth_m * 4.0;

    water(&mut w, [10, 2, 10], depth);
    let appeared = warm(&mut f, &w, &protected);
    assert_eq!((appeared.builds, appeared.repairs), (0, 1));
    assert_eq!(appeared.rechecked, (BRICK * BRICK) as usize);
    assert_eq!(appeared.relaxed, f.drinking_field(GRAZER).unwrap().graph.node_count());
    check_bfs(f.drinking_field(GRAZER).unwrap(), &sources(10, 10));

    water(&mut w, [11, 2, 10], depth);
    assert_eq!(warm(&mut f, &w, &protected).repairs, 1);
    let both: Vec<_> = sources(10, 10).into_iter().filter(|(face, _)| *face != site(11, 10))
        .chain(sources(11, 10).into_iter().filter(|(face, _)| *face != site(10, 10)))
        .collect();
    check_bfs(f.drinking_field(GRAZER).unwrap(), &both);

    water(&mut w, [10, 2, 10], -depth);
    assert_eq!(warm(&mut f, &w, &protected).repairs, 1);
    check_bfs(f.drinking_field(GRAZER).unwrap(), &sources(11, 10));
    assert_eq!(warm(&mut f, &w, &protected), DrinkWork::default());

    water(&mut w, [11, 2, 10], -depth);
    assert_eq!(warm(&mut f, &w, &protected).repairs, 1);
    check_bfs(f.drinking_field(GRAZER).unwrap(), &[]);
}

#[test]
fn walking_around_a_cliff_costs_more_than_the_distance_across_it() {
    let mut w = floor(Topology::Ring);
    for z in 0..9 {
        for y in 2..=4 {
            material(&mut w, [6, y, z], Material::Rock);
        }
    }
    let mut f = grazer(config(), &w, site(4, 2));
    water(&mut w, [8, 2, 2], f.config.maps.min_drink_depth_m * 4.0);
    warm(&mut f, &w, &FxHashSet::default());
    let field = f.drinking_field(GRAZER).unwrap();
    check_bfs(field, &sources(8, 2));
    assert!(field.distance(site(4, 2)).unwrap() > 10);
}

#[test]
fn waders_reach_water_from_the_shallow_and_non_waders_stay_on_the_bank() {
    let mut w = floor(Topology::Ring);
    let c = config();
    let depth = c.maps.min_drink_depth_m * 4.0;
    water(&mut w, [10, 2, 10], depth);
    let wader = c.founder(GRAZER);
    let adult = wader.adult_body();
    let protected = FxHashSet::default();
    let mut work = DrinkWork::default();
    let mut caches = DrinkingFields::default();
    let view = w.view();
    for (i, wade) in [wader.wade_depth_m(&adult), 0.0].into_iter().enumerate() {
        let graph = c.walking_graph(&view, wader);
        let graph = if i == 0 { graph } else {
            let shallow = graph.face(site(10, 10)).unwrap();
            graph.rewet(&[(shallow as u32, true)]).0
        };
        let reach = Reach::new(&adult, wade, c.maps.min_drink_depth_m, V);
        caches.warm_one(i, &view, Arc::new(graph), view.solid_cache_key(), view.free_water_key(), reach, 10_000, &mut work);
    }
    let wader = &caches.fields[0].as_ref().unwrap().field;
    let dry = &caches.fields[1].as_ref().unwrap().field;
    check_bfs(wader, &sources(10, 10));
    check_bfs(dry, &sources(10, 10)[1..]);
    assert_eq!(dry.route(site(10, 10)), None);
    assert_eq!(drink_source(&view, site(10, 10), &adult, 0.0, c.maps.min_drink_depth_m, &protected), None);
}

#[test]
fn removing_the_only_path_rebuilds_the_field() {
    let mut w = empty(Topology::Ring);
    // The bedrock below the elevated strip is more than one step from it.
    for z in 3..=10 {
        for y in 1..=3 {
            material(&mut w, [10, y, z], Material::Rock);
        }
    }
    let start = Site { x: 10, y: 3, z: 3 };
    let mut f = grazer(config(), &w, start);
    water(&mut w, [10, 4, 10], f.config.maps.min_drink_depth_m * 4.0);
    let protected = FxHashSet::default();
    warm(&mut f, &w, &protected);
    assert_eq!(f.drinking_field(GRAZER).unwrap().distance(start), Some(6));
    for y in 1..=3 {
        material(&mut w, [10, y, 5], Material::Air);
    }
    assert_eq!(warm(&mut f, &w, &protected).builds, 1);
    assert_eq!(f.drinking_field(GRAZER).unwrap().distance(start), None);
}

#[test]
fn tank_water_rain_film_and_roofed_water_are_not_sources() {
    let mut w = floor(Topology::Ring);
    let mut f = grazer(config(), &w, site(9, 9));
    let min = f.config.maps.min_drink_depth_m;
    let tank = [10, 2, 10];
    water(&mut w, tank, min * 4.0);
    water(&mut w, [14, 2, 10], min * 0.5);
    water(&mut w, [17, 2, 10], min * 4.0);
    material(&mut w, [17, 4, 10], Material::Rock);
    let protected = FxHashSet::from_iter([tank]);
    warm(&mut f, &w, &protected);
    check_bfs(f.drinking_field(GRAZER).unwrap(), &[]);
    assert_eq!(warm(&mut f, &w, &FxHashSet::default()).builds, 1);
    check_bfs(f.drinking_field(GRAZER).unwrap(), &sources(10, 10));
}

#[test]
fn water_journal_and_walking_cross_the_torus_seam() {
    let mut w = floor(Topology::Torus);
    let mut f = grazer(config(), &w, site(10, 22));
    let protected = FxHashSet::default();
    warm(&mut f, &w, &protected);
    let cell = [10, 2, 0];
    water(&mut w, cell, f.config.maps.min_drink_depth_m * 4.0);
    assert_eq!(warm(&mut f, &w, &protected).repairs, 1);
    let field = f.drinking_field(GRAZER).unwrap();
    assert_eq!(field.route(site(10, 23)), Some(DrinkRoute::Drink { cell }));
    assert_eq!(field.route(site(10, 22)), Some(DrinkRoute::Walk { steps: 1, next: site(10, 23) }));
}

#[test]
fn lost_water_history_rebuilds_and_dropping_the_last_body_drops_the_field() {
    let mut w = floor(Topology::Ring);
    let mut f = grazer(config(), &w, site(9, 9));
    let protected = FxHashSet::default();
    assert_eq!(f.warm_drinking_fields(&w.view(), &[Founder::RippleSnail], &protected), DrinkWork::default());
    warm(&mut f, &w, &protected);
    let depth = f.config.maps.min_drink_depth_m * 4.0;
    for i in 0..=cubarium_voxel::water_journal::JOURNAL_VERSIONS {
        water(&mut w, [10, 2, 10], if i % 2 == 0 { depth } else { -depth });
        let _ = w.free_water_key();
    }
    assert_eq!(warm(&mut f, &w, &protected).builds, 1);
    check_bfs(f.drinking_field(GRAZER).unwrap(), &sources(10, 10));
    let mut loaded = Fauna::load(&f.save()).unwrap();
    assert!(loaded.drinking_field(GRAZER).is_none());
    assert_eq!(warm(&mut loaded, &w, &protected).builds, 1);
    check_bfs(loaded.drinking_field(GRAZER).unwrap(), &sources(10, 10));

    let id = f.animals()[0].id;
    f.remove_body(id).unwrap();
    assert_eq!(f.warm_drinking_fields(&w.view(), &[GRAZER], &protected), DrinkWork::default());
    assert!(f.drinking_field(GRAZER).is_none());
}

#[test]
fn a_sliced_build_catches_water_changed_after_its_face_was_read() {
    let mut w = floor(Topology::Ring);
    let mut c = config();
    c.maps.drink_work_per_tick = 23;
    let mut f = grazer(c, &w, site(9, 9));
    let protected = FxHashSet::default();
    let depth = f.config.maps.min_drink_depth_m * 4.0;
    let first = f.warm_drinking_fields(&w.view(), &[GRAZER], &protected);
    assert_eq!(first.builds, 1);
    assert!(f.drinking_field(GRAZER).is_none());
    // This wet voxel was already read for its own face at the beginning of the build.
    water(&mut w, [0, 2, 0], depth);
    warm(&mut f, &w, &protected);
    warm(&mut f, &w, &protected);
    assert_eq!(f.drinking_field(GRAZER).unwrap().route(site(0, 0)), Some(DrinkRoute::Drink { cell: [0, 2, 0] }));
}

#[test]
fn overlapping_bricks_charge_both_visits_and_keep_banks_above_and_below_water() {
    let mut w = World::empty(Config {
        width: 16, depth: 12, height: 140, voxel_m: V, topology: Topology::Ring, ..Config::default()
    });
    // Four steps in the second wet-mask word. Both water bricks cover all four faces.
    let steps = [(2, 134), (3, 135), (4, 134), (5, 135)].map(|(z, y)| Site { x: 10, y, z });
    for face in steps {
        for y in 1..=face.y {
            material(&mut w, [face.x, y, face.z], Material::Rock);
        }
    }
    let mut c = config();
    c.maps.min_drink_depth_m = V / 4.0;
    c.maps.drink_work_per_tick = 3;
    let mut f = grazer(c, &w, steps[1]);
    let protected = FxHashSet::default();
    warm(&mut f, &w, &protected);

    let low = [10, 135, 2];
    let high = [10, 136, 5];
    water(&mut w, low, V / 4.0);
    water(&mut w, high, V / 4.0);
    // Four faces and an end per brick. Slice two crosses the boundary and
    // slice three is entirely duplicates, leaving the last end still due.
    for rechecked in [3, 1, 0] {
        let work = f.warm_drinking_fields(&w.view(), &[GRAZER], &protected);
        assert_eq!((work.work_items, work.rechecked, work.repairs), (3, rechecked, 0));
        assert!(f.drinking_field_updating(GRAZER));
    }
    let rest = warm(&mut f, &w, &protected);
    assert_eq!((rest.builds, rest.rechecked, rest.repairs), (0, 0, 1));
    // The middle two steps have only a neighbour at y and y+2 respectively.
    check_bfs(f.drinking_field(GRAZER).unwrap(), &[
        (steps[0], low), (steps[1], low), (steps[2], high), (steps[3], high),
    ]);
}
