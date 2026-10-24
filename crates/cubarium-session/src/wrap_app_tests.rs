//! WRAP-APP (implementer's checks): the colony's selections on a torus. A designate box and a
//! brush stroke across the z seam take the cells their rolled copies take, rolled back; on a
//! ring the brush's disc stops at the walls as before.

use super::*;
use cubarium_voxel::fixture;

fn torus() -> World {
    fixture::flat(fixture::torus(16, 8, 12), 2)
}

fn rolled_back(cells: &[(u32, u32)], wrap: cubarium_voxel::Wrap, dx: i64, dz: i64) -> Vec<(u32, u32)> {
    let mut v: Vec<_> = cells.iter().map(|&(x, z)| wrap.col(i64::from(x) - dx, i64::from(z) - dz).unwrap()).collect();
    v.sort_unstable();
    v
}

#[test]
fn a_designate_box_across_the_z_seam_takes_its_rolled_copys_cells() {
    use colony::query::{BoxSel, DesignateKind, Layer};
    let world = torus();
    let wrap = world.config().wrap();
    let (a, b) = ([14, 3, 10], [1, 3, 2]);
    let cells = |a: [i64; 3], b: [i64; 3]| -> Vec<(u32, u32)> {
        let mut v: Vec<_> = colony_cells(&world, BoxSel::from_corners(a, b, wrap), Layer::Top, DesignateKind::Dig).unwrap().iter().map(|c| (c[0], c[2])).collect();
        v.sort_unstable();
        v
    };
    let base = cells(a, b);
    assert_eq!(base.len(), 4 * 5, "x 14..1 and z 10..2 the short ways: 4 × 5 columns");
    for (dx, dz) in [(3i64, 4i64), (-7, 11)] {
        let r = cells([a[0] + dx, a[1], a[2] + dz], [b[0] + dx, b[1], b[2] + dz]);
        let canon: Vec<[i64; 3]> = [a, b].map(|p| {
            let (x, z) = wrap.col(p[0] + dx, p[2] + dz).unwrap();
            [i64::from(x), p[1], i64::from(z)]
        }).to_vec();
        assert_eq!(r, cells(canon[0], canon[1]), "the picks canonical or not");
        assert_eq!(rolled_back(&r, wrap, dx, dz), base, "rolled by ({dx}, {dz})");
    }
}

#[test]
fn top_dump_uses_open_cells_above_each_surface_and_other_tools_keep_the_surface() {
    use colony::query::{BoxSel, DesignateKind as K, Layer};
    let world = fixture::terrain(fixture::ring(8, 8, 8), |x, z| 1 + (x + z) % 3);
    let bounds = BoxSel { x: [2, 3], y: [0, 0], z: [2, 3] };
    let dig = colony_cells(&world, bounds, Layer::Top, K::Dig).unwrap();
    let dump = colony_cells(&world, bounds, Layer::Top, K::Dump).unwrap();
    assert_eq!(dump.len(), 9);
    for (&[x, y, z], &surface) in dump.iter().zip(&dig) {
        assert_eq!(surface, [x, world.view().surface_y(i64::from(x), z).unwrap(), z]);
        assert_eq!(y, surface[1] + 1);
        assert!(!world.view().material_at(i64::from(x), y, z).is_solid());
        assert!(world.view().material_at(i64::from(x), surface[1], z).is_solid());
    }
    for kind in [K::Fell, K::Gather, K::Hunt] {
        assert_eq!(colony_cells(&world, bounds, Layer::Top, kind).unwrap(), dig);
    }
    assert_eq!(
        colony_cells(&world, bounds, Layer::Slice, K::Dump).unwrap(),
        colony_cells(&world, bounds, Layer::Slice, K::Dig).unwrap(),
    );
    let mut ceiling = World::empty(fixture::ring(8, 8, 8));
    ceiling.apply(cubarium_voxel::Command::SetMaterial {
        x: 2, y: 7, z: 2, material: cubarium_voxel::Material::Soil,
    });
    let bounds = BoxSel { x: [2, 1], y: [0, 1], z: [2, 1] };
    assert!(colony_cells(&ceiling, bounds, Layer::Top, K::Dump).unwrap().is_empty());
}

#[test]
fn top_dump_across_the_z_seam_resolves_open_cells_on_both_sides() {
    use colony::query::{BoxSel, DesignateKind, Layer};
    let world = fixture::terrain(fixture::torus(8, 8, 8), |_, z| 1 + z % 3);
    let bounds = BoxSel::from_corners([2, 0, 7], [3, 0, 0], world.config().wrap());
    let cells = colony_cells(&world, bounds, Layer::Top, DesignateKind::Dump).unwrap();
    assert_eq!(cells.len(), 4);
    for z in [7, 0] {
        for x in [2, 3] {
            let y = world.view().surface_y(i64::from(x), z).unwrap() + 1;
            assert!(cells.contains(&[x, y, z]));
            assert!(!world.view().material_at(i64::from(x), y, z).is_solid());
        }
    }
}

#[test]
fn top_dump_accepts_spoil_from_a_digger() {
    use colony::query::{BoxSel, DesignateKind, Layer};
    use cubarium_voxel::{Command, Material};
    use cubarium_voxel_fauna::{Fauna, TICK_HZ};
    use cubarium_voxel_sim::edit::At;
    let mut world = fixture::flat(fixture::ring(12, 12, 12), 2);
    let dig = [7, 2, 5];
    let dump = [5, 3, 7];
    world.apply(Command::SetMaterial { x: 7, y: 2, z: 5, material: Material::Soil });
    let mut fauna = Fauna::new(Default::default());
    let knobs = &mut fauna.config_mut().settlement;
    knobs.edit_period_s = 1.0 / f64::from(TICK_HZ);
    knobs.reach_m = 0.75;
    knobs.dig.dig_soil_s = 0.1;
    knobs.dig.dump_s = 0.05;
    knobs.dig.load_cells = 1;
    knobs.dig.crews = 1;
    let mut sim = Sim::new(
        world,
        cubarium_voxel_flora::Flora::new(Default::default()),
        fauna,
        cubarium_voxel_sim::SimConfig { threads: 1, overlap: false, water_every: 1 },
        None,
    );
    sim.spawn_colonist(At::Face { x: 5, y: 2, z: 5 }, 0.0).unwrap();
    sim.step();
    for (kind, [x, y, z]) in [(DesignateKind::Dump, dump), (DesignateKind::Dig, dig)] {
        let edit = ColonyEdit::Designate {
            kind,
            bounds: BoxSel { x: [i64::from(x), 1], y: [i64::from(y); 2], z: [i64::from(z), 1] },
            layer: Layer::Top,
            face: [0, 1, 0],
            priority: None,
            instant: true,
        };
        assert_eq!(colony_edit(&mut sim, edit).unwrap().1, 1);
    }
    assert!(colony::state(sim.fauna()).stores.0.is_empty(), "only the top dump can take spoil");
    for _ in 0..240 {
        sim.step();
        if sim.world().view().material_at(5, 3, 7) == Material::Soil {
            break;
        }
    }
    assert_eq!(sim.world().view().material_at(7, 2, 5), Material::Air, "the ground was dug");
    assert_eq!(sim.world().view().material_at(5, 3, 7), Material::Soil, "spoil was delivered above ground");
}

#[test]
fn a_brush_stroke_across_the_z_seam_takes_its_rolled_copys_columns() {
    let world = torus();
    let wrap = world.config().wrap();
    let stroke = [[15i64, 3, 11], [0, 3, 0], [1, 3, 0]];
    let base = colony_brush_columns(&world, &stroke, 1.5).unwrap();
    assert!(base.contains(&(0, 11)) && base.contains(&(15, 1)), "the disc reaches over both seams: {base:?}");
    for (dx, dz) in [(5i64, 3i64), (8, 6)] {
        let at: Vec<[i64; 3]> = stroke
            .iter()
            .map(|p| {
                let (x, z) = wrap.col(p[0] + dx, p[2] + dz).unwrap();
                [i64::from(x), p[1], i64::from(z)]
            })
            .collect();
        let r = colony_brush_columns(&world, &at, 1.5).unwrap();
        assert_eq!(rolled_back(&r, wrap, dx, dz), base, "rolled by ({dx}, {dz})");
    }
    // On a ring the same disc stops at z 0.
    let ring = fixture::flat(fixture::ring(16, 8, 12), 2);
    let r = colony_brush_columns(&ring, &[[0, 3, 0]], 1.5).unwrap();
    assert!(r.iter().all(|&(_, z)| z <= 1), "a ring's disc keeps to its walls: {r:?}");
}

/// The picker's `topology` reaches the world's config over the file's; absent, the file's
/// (here the defaults': a ring), and a ring spec serialises as before (no key).
#[test]
fn a_spec_topology_sets_the_worlds() {
    use crate::params::WorldSpec;
    let spec = |t| WorldSpec { size: Some([16, 12, 16]), topology: t, empty: true, ..WorldSpec::default() };
    assert_eq!(spec(Some(cubarium_voxel::Topology::Torus)).sim_params().unwrap().world.topology, cubarium_voxel::Topology::Torus);
    assert_eq!(spec(None).sim_params().unwrap().world.topology, cubarium_voxel::Topology::Ring);
    let text = serde_json::to_value(spec(None)).unwrap();
    assert!(text.get("topology").is_none(), "{text}");
    let back: WorldSpec = serde_json::from_value(serde_json::json!({"size": [16, 12, 16], "topology": "torus"})).unwrap();
    assert_eq!(back.topology, Some(cubarium_voxel::Topology::Torus));
}
