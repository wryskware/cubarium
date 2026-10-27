//! Slow per-cell reference, deliberately independent of column/support queries.
use crate::{encounter::RouteWater, flight::OpenAir};
use cubarium_voxel::{Command, Config, Material, Topology, VoxelView, World};
use cubarium_voxel_flora::Site;
use std::collections::{BTreeSet, VecDeque};

fn put(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

fn slow_air(view: &VoxelView<'_>, band: f64) -> BTreeSet<(u32, u32, u32)> {
    let c = view.config;
    let mut eligible = BTreeSet::new();
    for z in 0..c.depth {
        for y in 1..c.height {
            for x in 0..c.width {
                if view.material_at(x.into(), y, z).is_solid() {
                    continue;
                }
                let Some(s) = (0..y)
                    .rev()
                    .find(|&s| view.material_at(x.into(), s, z).is_solid())
                else {
                    continue;
                };
                // Contiguous standing water: a partial cell cannot support another
                // layer unless the fixture's explicit support-fill knob permits it.
                let (mut water, mut below) = (0.0, 1.0);
                for r in s + 1..c.height {
                    let fill = view.free_at(x.into(), r, z);
                    if view.material_at(x.into(), r, z).is_solid()
                        || fill <= 0.0
                        || below < c.standing_support_fill
                    {
                        break;
                    }
                    water += fill;
                    below = fill;
                }
                let base = y as f64 * c.voxel_m;
                let top = (s + 1) as f64 * c.voxel_m;
                if base <= top + band + 1e-9 && base + 1e-9 >= top + water * c.voxel_m {
                    eligible.insert((x, y, z));
                }
            }
        }
    }
    // Breadth-first components; seed ordering is the legacy consumer's z/y/x.
    let mut winner = BTreeSet::new();
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                if !eligible.remove(&(x, y, z)) {
                    continue;
                }
                let mut component = BTreeSet::from([(x, y, z)]);
                let mut queue = VecDeque::from([(x, y, z)]);
                while let Some((a, b, d)) = queue.pop_front() {
                    for (dx, dy, dz) in [
                        (1, 0, 0),
                        (-1, 0, 0),
                        (0, 1, 0),
                        (0, -1, 0),
                        (0, 0, 1),
                        (0, 0, -1),
                    ] {
                        let (ny, nz) = (i64::from(b) + dy, i64::from(d) + dz);
                        if !(0..i64::from(c.height)).contains(&ny) {
                            continue;
                        }
                        if !c.topology.wraps_z() && !(0..i64::from(c.depth)).contains(&nz) {
                            continue;
                        }
                        let p = (
                            (i64::from(a) + dx).rem_euclid(c.width.into()) as u32,
                            ny as u32,
                            nz.rem_euclid(c.depth.into()) as u32,
                        );
                        if eligible.remove(&p) {
                            component.insert(p);
                            queue.push_back(p);
                        }
                    }
                }
                if component.len() >= winner.len() {
                    winner = component;
                }
            }
        }
    }
    winner
}

fn compare_air(w: &World, band: f64) {
    let view = w.view();
    let expected = slow_air(&view, band);
    let actual = OpenAir::build(&view, band);
    for z in 0..view.config.depth {
        for y in 0..=view.config.height {
            for x in 0..view.config.width {
                assert_eq!(
                    actual.cell_is_open(x, y, z),
                    expected.contains(&(x, y, z)),
                    "air ({x},{y},{z}) band={band} {:?}",
                    view.config.topology
                );
                if y < view.config.height {
                    assert_eq!(
                        actual.over_face_is_open(Site { x, y, z }),
                        expected.contains(&(x, y + 1, z))
                    );
                }
            }
        }
    }
}

#[test]
fn towers_overhangs_gaps_and_water_match_per_cell_air() {
    for height in [64, 128, 129, 200, 256] {
        for topology in [Topology::Ring, Topology::Torus] {
            let mut w = World::from_terrain(
                Config {
                    width: 4,
                    depth: 4,
                    height,
                    voxel_m: 0.25,
                    standing_support_fill: 0.75,
                    topology,
                    ..Config::default()
                },
                vec![Material::Air; 16 * height as usize],
            )
            .unwrap();
            let level = if height > 129 { 129 } else { height - 5 };
            for z in 0..4 {
                for x in [0, 1, 3] {
                    put(&mut w, x, level, z, Material::Rock);
                }
            }
            for y in level - 2..=level + 3 {
                put(&mut w, 1, y, 1, Material::Rock);
            }
            put(&mut w, 0, level + 3, 1, Material::Rock); // overhang
            put(&mut w, 2, level + 2, 2, Material::Rock); // isolated ledge over gap
            for (y, fill) in [(level + 1, 1.0), (level + 2, 0.5)] {
                w.apply(Command::AddWater {
                    x: 3,
                    y,
                    z: 0,
                    volume_m3: fill * 0.25f64.powi(3),
                });
            }
            for band in [0.0, 0.25, 0.75] {
                compare_air(&w, band);
            }
            put(&mut w, 1, level + 1, 1, Material::Air);
            compare_air(&w, 0.75);
        }
    }
}

#[test]
fn equal_air_components_keep_last_legacy_seed() {
    let mut w = World::from_terrain(
        Config {
            width: 4,
            depth: 2,
            height: 200,
            voxel_m: 0.25,
            ..Config::default()
        },
        vec![Material::Air; 1600],
    )
    .unwrap();
    // Equal components: y-order would favour the higher x=0 ledge, but z/y/x
    // favours the lower ledge in z=1. This also catches x/y/z seed ordering.
    put(&mut w, 0, 150, 0, Material::Rock);
    put(&mut w, 2, 128, 1, Material::Rock);
    compare_air(&w, 0.25);
    let air = OpenAir::build(&w.view(), 0.25);
    assert!(air.cell_is_open(2, 129, 1));
    assert!(!air.cell_is_open(0, 151, 0));
}

fn direct_water(view: &VoxelView<'_>, over: f64, cap: f64) -> Vec<(Site, f64)> {
    let c = view.config;
    let mut out = Vec::new();
    for z in 0..c.depth {
        for x in 0..c.width {
            for y in 0..c.height - 1 {
                if !view.material_at(x.into(), y, z).is_solid()
                    || view.material_at(x.into(), y + 1, z).is_solid()
                {
                    continue;
                }
                let mut depth = 0.0;
                for r in y + 1..c.height {
                    let fill = view.free_at(x.into(), r, z);
                    if view.material_at(x.into(), r, z).is_solid() || fill <= 0.0 {
                        break;
                    }
                    depth += fill;
                    if depth * c.voxel_m > cap {
                        break;
                    }
                }
                if depth * c.voxel_m > over {
                    out.push((Site { x, y, z }, depth * c.voxel_m));
                }
            }
        }
    }
    out
}

#[test]
fn tall_route_water_rows_depths_and_order_match_direct_reads() {
    for height in [64, 128, 129, 200, 256, 257] {
        let mut w = World::empty(Config {
            width: 3,
            depth: 2,
            height,
            voxel_m: 0.25,
            ..Config::default()
        });
        for z in 0..2 {
            for x in 0..3 {
                for y in [2, 124, 127, 130, 198, 253] {
                    if y + 1 >= height {
                        continue;
                    }
                    put(&mut w, x, y, z, Material::Rock);
                    for (dy, fill) in [(1, 0.5), (2, 0.25)] {
                        if y + dy < height {
                            w.apply(Command::AddWater {
                                x,
                                y: y + dy,
                                z,
                                volume_m3: (fill + x as f64 * 0.125) * 0.25f64.powi(3),
                            });
                        }
                    }
                }
            }
        }
        for world in [&w, &World::load(&w.save()).unwrap()] {
            let view = world.view();
            assert!(
                view.wet_solid_masks().is_some(),
                "must exercise masked route reads"
            );
            let mut wet_cells = Vec::new();
            assert!(view.wet_over_solid(&mut wet_cells));
            let expected_cells: Vec<_> = direct_water(&view, 0.0, f64::INFINITY)
                .into_iter()
                .map(|(site, _)| view.config.index(site.x.into(), site.y + 1, site.z))
                .collect();
            assert_eq!(
                wet_cells, expected_cells,
                "wet/support carry and order h{height}"
            );
            let mut route = RouteWater::new(&view);
            for (over, cap) in [(0.0, f64::INFINITY), (0.1, 0.125), (0.25, 0.25)] {
                route.read(&view, over, cap);
                assert_eq!(
                    route.wet_faces(),
                    direct_water(&view, over, cap),
                    "h{height} over={over} cap={cap}"
                );
            }
        }
    }
}
