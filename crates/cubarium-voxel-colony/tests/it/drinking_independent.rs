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
    for complete in [false, true] {
        for filled in [false, true] {
            let mut cfg = FaunaConfig::default();
            cfg.settlement.cistern.inner_x = 3;
            cfg.settlement.cistern.inner_z = 3;
            cfg.settlement.cistern.depth = 4;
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

            let ground_y = cfg.settlement.cistern.depth + 1;
            let origin = [2, ground_y, 2];
            let mut w = World::empty(Config {
                width: 18,
                depth: 12,
                height: ground_y + 7,
                voxel_m: V,
                topology: Topology::Ring,
                ..Config::default()
            });
            for y in 1..=ground_y {
                for x in 0..18 {
                    for z in 0..12 {
                        w.apply(Edit::SetMaterial { x, y, z, material: Material::Rock });
                    }
                }
            }

            let mut plan = blueprints::plan(&cfg, BuildingKind::Cistern, origin, &w.view());
            let pit = blueprints::cistern_inside(&cfg.settlement, plan.origin, w.config());
            let hatch = blueprints::cistern_hatch(&cfg.settlement, plan.origin, w.config()).unwrap();
            assert_eq!(plan.dig.len(), pit.len());
            for &[x, y, z] in &plan.dig {
                w.apply(Edit::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
            }
            let floor_y = plan.cells.iter().map(|c| c.cell[1]).min().unwrap();
            for c in &mut plan.cells {
                let [x, y, z] = c.cell;
                // An unfinished pit is dug with its liner floor and first wall course laid,
                // before the upper liner, stone kerb and timber lid are built.
                if complete || y <= floor_y + 1 {
                    w.apply(Edit::SetMaterial { x: i64::from(x), y, z, material: c.material });
                    c.built = true;
                }
            }

            let hatch_col: Vec<_> =
                pit.iter().copied().filter(|c| c[0] == hatch[0] && c[2] == hatch[2]).collect();
            let bottom_inside = *hatch_col.iter().min_by_key(|c| c[1]).unwrap();
            let top_inside = *hatch_col.iter().max_by_key(|c| c[1]).unwrap();
            let liner_floor_cell = [bottom_inside[0], bottom_inside[1] - 1, bottom_inside[2]];
            let outside_support =
                plan.cells.iter().find(|c| c.cell == liner_floor_cell).unwrap().material;
            let inside_face = Site { x: bottom_inside[0], y: liner_floor_cell[1], z: bottom_inside[2] };
            let rim = Site { x: hatch[0], y: plan.origin[1], z: plan.origin[2] };

            let (outside, outside_face) = if filled {
                for &[x, y, z] in &pit {
                    let vol = if y < top_inside[1] { V * V * V } else { 2.0 * MIN * V * V };
                    w.apply(Edit::AddWater { x: i64::from(x), y, z, volume_m3: vol });
                }
                w.apply(Edit::SetMaterial { x: 14, y: ground_y - 1, z: 5, material: outside_support });
                w.apply(Edit::SetMaterial { x: 14, y: ground_y, z: 5, material: Material::Air });
                w.apply(Edit::AddWater { x: 14, y: ground_y, z: 5, volume_m3: 2.0 * MIN * V * V });
                ([14, ground_y, 5], Site { x: 13, y: ground_y, z: 5 })
            } else {
                w.apply(Edit::AddWater {
                    x: i64::from(bottom_inside[0]),
                    y: bottom_inside[1],
                    z: bottom_inside[2],
                    volume_m3: 2.0 * MIN * V * V,
                });
                w.apply(Edit::SetMaterial { x: 14, y: ground_y, z: 5, material: outside_support });
                w.apply(Edit::AddWater {
                    x: 14,
                    y: ground_y + 1,
                    z: 5,
                    volume_m3: 2.0 * MIN * V * V,
                });
                ([14, ground_y + 1, 5], Site { x: 14, y: ground_y, z: 5 })
            };

            let mut f = Fauna::new(cfg);
            assert!(f.apply(&w, Command::IntroduceFounder {
                x: 10, z: 5, founder: GRAZER, stores: StartingStores::FULL, heading_rad: 0.0,
            }));
            let view = w.view();
            let open = cistern_cells(&f, &view);
            f.warm_drinking_fields(&view, &[GRAZER], &open);
            let field = f.drinking_field(GRAZER).unwrap();
            if filled {
                if !complete {
                    assert_eq!(
                        field.route(rim),
                        Some(DrinkRoute::Drink { cell: top_inside }),
                        "open rim control"
                    );
                }
            } else {
                assert_eq!(
                    field.route(inside_face),
                    Some(DrinkRoute::Drink { cell: bottom_inside }),
                    "unprotected control under open hatch, complete={complete}"
                );
            }
            assert_eq!(field.route(outside_face), Some(DrinkRoute::Drink { cell: outside }));

            f.ecs_mut().insert_resource(Geometry::new(w.config()));
            place_building(&mut f, plan.kind, plan.origin, plan.cells, 0.0).unwrap();
            let tanks = cisterns(&f, &view);
            assert_eq!(tanks.len(), 1);
            assert_eq!(tanks[0].complete, complete, "fixture construction state");
            let protected = cistern_cells(&f, &view);
            assert_eq!(protected.len(), pit.len());
            for c in &pit {
                assert!(protected.contains(c));
            }
            f.warm_drinking_fields(&view, &[GRAZER], &protected);
            let field = f.drinking_field(GRAZER).unwrap();
            if !filled {
                assert!(
                    field.graph().face(inside_face).is_some(),
                    "interior under hatch remains a live walking face"
                );
                assert_eq!(drink_source(&view, inside_face, &adult, wade, MIN, &protected), None);
            } else if !complete {
                assert_eq!(drink_source(&view, rim, &adult, wade, MIN, &protected), None);
            }
            for &face in field.graph().faces.iter() {
                if let Some(DrinkRoute::Drink { cell }) = field.route(face) {
                    assert!(
                        !protected.contains(&cell),
                        "protected donor {cell:?} leaked to {face:?}, complete={complete}, filled={filled}"
                    );
                }
            }
            assert_eq!(field.route(outside_face), Some(DrinkRoute::Drink { cell: outside }));
        }
    }
}
