use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};
use cubarium_voxel_colony::{BuildingKind, Geometry, blueprints, cistern_cells, cisterns, place_building};
use cubarium_voxel_fauna::maps::drinking::{DrinkRoute, drink_source};
use cubarium_voxel_fauna::{Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::Site;

#[test]
fn a_real_cistern_footprint_excludes_water_at_both_stages_of_construction() {
    const V: f64 = 0.25;
    const MIN: f64 = 0.03125;
    const GRAZER: Founder = Founder::Browser;
    let origin = [4, 1, 4];
    // A 1×1 interior starts one column inward, over the first course of stone.
    let inside = [5, 3, 5];
    let outside = [11, 3, 5];
    let inside_face = Site { x: 5, y: 2, z: 5 };
    let outside_face = Site { x: 11, y: 2, z: 5 };
    let rim = Site { x: 4, y: 2, z: 5 };
    for complete in [false, true] {
        let mut w = World::empty(Config {
            width: 16, depth: 12, height: 12, voxel_m: V, topology: Topology::Ring, ..Config::default()
        });
        for x in 0..16 {
            for z in 0..12 {
                w.apply(Edit::SetMaterial { x, y: 1, z, material: Material::Rock });
            }
        }
        let mut cfg = FaunaConfig::default();
        cfg.settlement.cistern.inner_x = 1;
        cfg.settlement.cistern.inner_z = 1;
        cfg.settlement.cistern.depth = 2;
        cfg.maps.min_drink_depth_m = MIN;
        cfg.maps.drink_work_per_tick = 4096;
        cfg.route_clearance_m = 0.0;
        cfg.route_line_clearance_m = 0.0;
        let p = &mut cfg.founders[GRAZER.index()];
        p.adult_width_m = V * 0.5;
        p.adult_height_m = V;
        p.adult_length_m = V * 0.5;
        p.mouth_floor_fraction = 0.0;
        p.mouth_ceiling_fraction = 1.0;
        p.mouth_reach_length_fraction = 1.0;
        p.wade_height_fraction = 0.5;
        p.step_up_m = V;
        p.step_down_m = V;
        p.climbs_walls = false;
        let adult = p.adult_body();
        let wade = p.wade_depth_m(&adult);

        let mut plan = blueprints::plan(&cfg, BuildingKind::Cistern, origin, &w.view());
        for c in &mut plan.cells {
            let [x, y, z] = c.cell;
            // The unfinished tank has its stone floor and first wall course in place.
            if complete || y == origin[1] + 1 {
                w.apply(Edit::SetMaterial { x: i64::from(x), y, z, material: c.material });
                c.built = true;
            }
        }
        let outside_support = plan.cells.iter().find(|c| c.cell == [5, 2, 5]).unwrap().material;
        w.apply(Edit::SetMaterial { x: 11, y: 2, z: 5, material: outside_support });
        for [x, y, z] in [inside, outside] {
            w.apply(Edit::AddWater { x: i64::from(x), y, z, volume_m3: 2.0 * MIN * V * V });
        }
        let mut f = Fauna::new(cfg);
        assert!(f.apply(&w, Command::IntroduceFounder {
            x: 9, z: 5, founder: GRAZER, stores: StartingStores::FULL, heading_rad: 0.0,
        }));
        let view = w.view();
        let open = cistern_cells(&f, &view);
        f.warm_drinking_fields(&view, &[GRAZER], &open);
        let field = f.drinking_field(GRAZER).unwrap();
        assert_eq!(field.route(inside_face), Some(DrinkRoute::Drink { cell: inside }), "unprotected control");
        if !complete {
            assert_eq!(field.route(rim), Some(DrinkRoute::Drink { cell: inside }), "open rim control");
        }
        assert_eq!(field.route(outside_face), Some(DrinkRoute::Drink { cell: outside }));

        f.ecs_mut().insert_resource(Geometry::new(w.config()));
        place_building(&mut f, plan.kind, plan.origin, plan.cells, 0.0).unwrap();
        let tanks = cisterns(&f, &view);
        assert_eq!(tanks.len(), 1);
        assert_eq!(tanks[0].complete, complete, "fixture construction state");
        let protected = cistern_cells(&f, &view);
        assert_eq!(protected.len(), 1);
        assert!(protected.contains(&inside));
        f.warm_drinking_fields(&view, &[GRAZER], &protected);
        let field = f.drinking_field(GRAZER).unwrap();
        assert!(field.graph().face(inside_face).is_some(), "interior remains a live walking face");
        for &face in field.graph().faces.iter() {
            assert_ne!(field.route(face), Some(DrinkRoute::Drink { cell: inside }),
                "protected donor leaked to {face:?}, cistern complete={complete}");
        }
        assert_eq!(field.route(outside_face), Some(DrinkRoute::Drink { cell: outside }));
        assert_eq!(drink_source(&view, inside_face, &adult, wade, MIN, &protected), None);
    }
}
