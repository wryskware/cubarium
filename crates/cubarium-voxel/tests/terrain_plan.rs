use cubarium_rules::wrap::Wrap;
use cubarium_voxel::terrain_plan::{
    self as plan, BasinIntent, Curve, MacroPlan, Node, NodeKind, Settings, basins, fields,
};
use cubarium_voxel::{Config, Erosion, Landform, Material, Topology, World};

fn fixture() -> (Config, Settings) {
    let c = Config {
        width: 48,
        depth: 48,
        height: 40,
        voxel_m: 0.125,
        topology: Topology::Torus,
        ..Config::default()
    };
    let mut s = Settings::default();
    s.random_translation = false;
    s.coarse_cell_m = 0.25;
    s.erosion = Erosion::NONE;
    s.tidy_passes = 0;
    s.fields.broad_m = 0.0;
    s.fields.ridged_m = 0.0;
    s.fields.warp_m = 0.0;
    s.fields.mantle_m = 0.125;
    s.plan = MacroPlan {
        origin_m: [0.0, 0.0],
        base_m: 1.5,
        nodes: vec![
            Node {
                kind: NodeKind::Peak,
                position_m: [3.0, 4.0],
                radius_m: 1.75,
                relief_m: 1.0,
            },
            Node {
                kind: NodeKind::Basin,
                position_m: [3.0, 1.5],
                radius_m: 1.5,
                relief_m: -1.0,
            },
        ],
        curves: vec![],
        basins: vec![BasinIntent {
            position_m: [3.0, 1.5],
            level_m: 1.125,
            principal: true,
        }],
        frames: vec![],
        spring_m: [3.0, 3.0],
    };
    s.water.min_halls = 0;
    s.water.min_groves = 0;
    s.water.min_stream_m = 0.0;
    s.water.min_tier_pools = 0;
    s.water.min_lake_m2 = 0.0;
    (c, s)
}

/// Count same-sign transverse curvature runs over the whole basin neighbourhood,
/// including dry ground and both banks. The stencil spans one geological sample:
/// subcell interpolation must not hide a coarse-grid groove. A second difference
/// greater than one voxel rejects a resolved crease without counting ordinary
/// one-voxel terrace risers. These scales come from the grid, not measured output.
fn basin_crease_runs(c: &Config, s: &Settings, surface: &[i32], basin: &Node) -> [usize; 4] {
    let wrap = c.wrap();
    let at = |x, z| {
        let (x, z) = wrap.col(x, z).unwrap();
        (z * c.width + x) as usize
    };
    let support = (s.coarse_cell_m / c.voxel_m).round() as i64;
    let threshold_m = c.voxel_m;
    [(1, 0), (0, 1), (1, 1), (1, -1)].map(|(dx, dz)| {
        let curvature: Vec<i32> = (0..surface.len())
            .map(|i| {
                let (x, z) = ((i % c.width as usize) as i64, (i / c.width as usize) as i64);
                let delta = c.wrap_m().delta(
                    (
                        basin.position_m[0] + s.plan.origin_m[0],
                        basin.position_m[1] + s.plan.origin_m[1],
                    ),
                    ((x as f64 + 0.5) * c.voxel_m, (z as f64 + 0.5) * c.voxel_m),
                );
                if delta.0.hypot(delta.1) > basin.radius_m {
                    return 0;
                }
                let second = surface[at(x - dz * support, z + dx * support)] - 2 * surface[i]
                    + surface[at(x + dz * support, z - dx * support)];
                if second.abs() as f64 * c.voxel_m > threshold_m {
                    second.signum()
                } else {
                    0
                }
            })
            .collect();
        let mut longest = 0;
        for i in 0..surface.len() {
            if curvature[i] == 0 {
                continue;
            }
            let (x, z) = ((i % c.width as usize) as i64, (i / c.width as usize) as i64);
            // Walk from every candidate, bounded by the torus extent. This also
            // catches an unbroken line winding around the entire domain.
            let mut run = 0;
            for step in 0..c.width.max(c.depth) as i64 {
                if curvature[at(x + step * dx, z + step * dz)] != curvature[i] {
                    break;
                }
                run += 1;
            }
            longest = longest.max(run);
        }
        longest
    })
}

#[test]
fn finished_basin_surface_has_no_long_grid_creases() {
    // A compact smooth bowl fed from a shoulder. Single-receiver erosion turns
    // its radial slopes into 11-cell diagonal grooves on the finished voxels.
    // No seed/default hash is asserted: only the physical straightness bound.
    let (mut c, mut s) = fixture();
    c.width = 128;
    c.depth = 128;
    c.height = 64;
    s.channel_smooth_m = 0.5;
    s.erosion.iterations = 8;
    s.tidy_passes = 2;
    s.plan = MacroPlan {
        origin_m: [0.0, 0.0],
        base_m: 2.5,
        nodes: vec![
            Node {
                kind: NodeKind::Peak,
                position_m: [8.0, 12.0],
                radius_m: 4.0,
                relief_m: 2.0,
            },
            Node {
                kind: NodeKind::Basin,
                position_m: [8.0, 5.0],
                radius_m: 5.0,
                relief_m: -1.75,
            },
        ],
        curves: vec![],
        basins: vec![BasinIntent {
            position_m: [8.0, 5.0],
            level_m: 1.75,
            principal: true,
        }],
        frames: vec![],
        spring_m: [7.0, 9.0],
    };
    // Exactly FIX2's bound, including diagonal raster steps: two smoothing
    // supports resolved on the voxel grid, rather than a limit chosen from runs.
    let limit = (2.0 * s.channel_smooth_m / c.voxel_m).ceil() as usize;
    let made = plan::prepare(&c, &s, &s.plan).unwrap();
    for basin in s.plan.nodes.iter().filter(|n| n.kind == NodeKind::Basin) {
        let runs = basin_crease_runs(&c, &s, &made.volume.surface, basin);
        println!(
            "finished basin crease runs (x,z,diagonals)={runs:?}; limit={limit} cells; second difference > {} m",
            c.voxel_m
        );
        assert!(
            runs.iter().all(|&run| run <= limit),
            "finished basin crease runs {runs:?} exceed {limit} cells"
        );
    }
    assert!(made.sites.iter().all(|site| site.capacity_m3 > 0.0));
    assert!(made.river.windows(2).all(|p| {
        let col = |(x, z): (u32, u32)| (z * c.width + x) as usize;
        made.volume.surface[col(p[1])] <= made.volume.surface[col(p[0])]
    }));
}

#[test]
fn periodic_values_slopes_and_strata_at_both_seams_and_corner() {
    let (c, mut s) = fixture();
    s.fields.broad_m = 0.1;
    s.fields.ridged_m = 0.05;
    s.fields.warp_m = 0.1;
    s.plan.nodes[0].position_m = [0.0, 0.0];
    s.plan.curves.push(Curve {
        points_m: vec![[5.0, 0.5], [0.5, 0.8]],
        winding: [1, 0],
        width_m: 0.5,
        relief_m: 0.3,
    });
    let sampler = fields::Sampler::new(&c, &s.plan, &s);
    let period = 6.0;
    let h = |x, z| sampler.sample([x, z], c.voxel_m).0;
    for (x, z) in [(0.0, 1.1), (2.1, 0.0), (0.0, 0.0), (5.8, 0.3)] {
        for (dx, dz) in [(period, 0.0), (0.0, period), (period, period)] {
            assert!((h(x, z) - h(x + dx, z + dz)).abs() < 1e-10);
            let eps = 1e-4;
            let slope = |x, z| {
                [
                    (h(x + eps, z) - h(x - eps, z)) / (2.0 * eps),
                    (h(x, z + eps) - h(x, z - eps)) / (2.0 * eps),
                ]
            };
            let (a, b) = (slope(x, z), slope(x + dx, z + dz));
            for axis in 0..2 {
                assert!((a[axis] - b[axis]).abs() < 1e-8);
            }
            assert!(
                (sampler.strata([x, z]).hardness(1.25)
                    - sampler.strata([x + dx, z + dz]).hardness(1.25))
                .abs()
                    < 1e-10
            );
        }
    }
}

#[test]
fn translated_fields_materials_routes_and_drain_cross_each_seam() {
    let (c, mut s) = fixture();
    s.plan.frames.push(plan::FeatureFrame {
        origin_m: [3.0, 1.5, 3.2],
        yaw_rad: 0.0,
        size_m: [0.75, 0.375, 1.0],
        opening: plan::Opening::Hall,
    });
    let a = plan::prepare(&c, &s, &s.plan).unwrap();
    assert!(
        a.report.carved_cells > 0,
        "the seam fixture must exercise a cavity"
    );
    for shift in [[25, 0], [0, 37], [25, 37]] {
        let mut p = s.plan.clone();
        p.origin_m = [shift[0] as f64 * c.voxel_m, shift[1] as f64 * c.voxel_m];
        let b = plan::prepare(&c, &s, &p).unwrap();
        for (i, m) in a.volume.material.iter().enumerate() {
            let (x, y, z) = c.coords(i);
            let j = c
                .index_at(x as i64 + shift[0], y, z as i64 + shift[1])
                .unwrap();
            assert_eq!(m, &b.volume.material[j]);
        }
        let shift_col = |(x, z): (u32, u32)| {
            c.wrap()
                .col(x as i64 + shift[0], z as i64 + shift[1])
                .unwrap()
        };
        assert_eq!(
            a.river.iter().copied().map(shift_col).collect::<Vec<_>>(),
            b.river
        );
        let mut expected: Vec<_> = a
            .drain
            .iter()
            .map(|&(x, y, z)| {
                let (x, z) = shift_col((x, z));
                (x, y, z)
            })
            .collect();
        expected.sort_unstable();
        let mut got = b.drain.clone();
        got.sort_unstable();
        assert_eq!(expected, got);
    }
}

#[test]
fn coarse_erosion_and_local_refinement_conserve_material_volume() {
    let (c, mut s) = fixture();
    s.erosion.iterations = 3;
    let mut f = fields::raster(&c, &s.plan, &s);
    let volume = |f: &cubarium_voxel::generate::Heightfield| {
        (0..f.samples())
            .map(|i| f.surface_m(i) * f.cell_m * f.cell_m)
            .sum::<f64>()
    };
    let before = volume(&f);
    cubarium_voxel::erosion::erode_sheet(&mut f, &s.erosion, 0.4, |_, _, _| 0.5);
    assert!((volume(&f) - before).abs() < 1e-9);
    assert!(f.budget.imbalance_m().abs() < 1e-9);
    let fine = fields::refine(&f, 2);
    assert!((volume(&fine) - volume(&f)).abs() < 1e-9);
    for z in 0..f.depth {
        for x in 0..f.width {
            let mut child = 0.0;
            for dz in 0..2 {
                for dx in 0..2 {
                    child += fine.sediment_m[fine.idx(x * 2 + dx, z * 2 + dz)]
                        * fine.cell_m
                        * fine.cell_m;
                }
            }
            assert!((child - f.sediment_m[f.idx(x, z)] * f.cell_m * f.cell_m).abs() < 1e-12);
        }
    }
}

#[test]
fn communicating_basins_record_spill_merge_and_finite_storage() {
    let wrap = Wrap::torus(8, 4);
    let mut h = vec![4.0; 32];
    h[9] = 0.0;
    h[10] = 1.0;
    h[11] = 2.0;
    h[12] = 1.5;
    h[13] = 0.5;
    let tree = basins::analyze(&h, wrap, 1.0);
    let (a, b) = (tree.labels[9], tree.labels[13]);
    assert_ne!(a, b);
    assert_eq!(tree.basins[a].parent, tree.basins[b].parent);
    assert_eq!(tree.basins[a].spill_m, 2.0);
    let low = tree.retain(a, 0.25, 4.0);
    assert_eq!(low.overflow_m3, 0.0);
    assert!((low.level_m - 0.25).abs() < 1e-12);
    let capacity = tree.volume_m3(a, 2.0);
    let filled = tree.retain(a, capacity + 0.5, 4.0);
    assert!((filled.overflow_m3 - 0.5).abs() < 1e-12);
    assert_eq!(filled.merge_into, tree.basins[a].parent);
    let merged = tree.basins[a].parent.unwrap();
    assert!(
        (tree.volume_m3(merged, 2.0) - tree.volume_m3(a, 2.0) - tree.volume_m3(b, 2.0)).abs()
            < 1e-12
    );
}

#[test]
fn voxel_flood_catches_a_cave_leak_and_a_late_sill_cut() {
    let c = Config {
        width: 8,
        depth: 8,
        height: 8,
        voxel_m: 1.0,
        topology: Topology::Torus,
        ..Config::default()
    };
    let mut v = cubarium_voxel::generate::Volume {
        config: c.clone(),
        material: vec![Material::Rock; c.cells()],
        surface: vec![5; 64],
    };
    let mut mask = vec![false; 64];
    mask[3 * 8 + 3] = true;
    v.surface[27] = 1;
    for y in 2..8 {
        v.material[c.index(3, y, 3)] = Material::Air;
    }
    plan::finish::audit_containment(&v, &mask, 4).unwrap();
    v.material[c.index(4, 2, 3)] = Material::Air;
    assert!(plan::finish::audit_containment(&v, &mask, 4).is_err());
    v.material[c.index(4, 2, 3)] = Material::Rock;
    v.material[c.index(4, 3, 3)] = Material::Air;
    assert!(plan::finish::audit_containment(&v, &mask, 4).is_err());
}

#[test]
fn tiny_founding_has_a_closed_walk_water_and_a_closed_ledger() {
    let (mut c, s) = fixture();
    let ready = plan::prepare(&c, &s, &s.layout(&c)).unwrap();
    let static_routes = ready.walk_routes(0.5);
    c.landform = Landform::Planned(s);
    let mut w = World::new(c);
    assert!(cubarium_voxel::walk::around_the_torus(&w, 0.5));
    let routes = cubarium_voxel::walk::torus_routes(&w, 0.5);
    assert_eq!(static_routes, routes);
    assert!(routes.iter().any(|r| r.round_x && r.round_z));
    assert!(cubarium_voxel::hydrate::lake(&w).visible_m2 > 0.0);
    w.settle(3);
    assert!(w.view().total_residual().abs() < 1e-8);
}
