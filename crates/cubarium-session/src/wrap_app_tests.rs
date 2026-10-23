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
    use colony::query::{BoxSel, Layer};
    let world = torus();
    let wrap = world.config().wrap();
    let (a, b) = ([14, 3, 10], [1, 3, 2]);
    let cells = |a: [i64; 3], b: [i64; 3]| -> Vec<(u32, u32)> {
        let mut v: Vec<_> = colony_cells(&world, BoxSel::from_corners(a, b, wrap), Layer::Top).unwrap().iter().map(|c| (c[0], c[2])).collect();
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
