//! Exact disc geometry is the oracle, independent of bucket construction.
use super::*;
use cubarium_voxel::{Config, Topology, World};
use cubarium_voxel_flora::{Flora, FloraConfig};

#[test]
fn fm2_bloom_edges_wrap_and_block_size_preserve_every_hit() {
    let flora = Flora::new(FloraConfig::default());
    for topology in [Topology::Ring, Topology::Torus] {
        let w = World::empty(Config {
            width: 37,
            depth: 19,
            height: 8,
            voxel_m: 0.25,
            topology,
            ..Config::default()
        });
        let view = w.view();
        // Non-divisible dimensions, exact disc edges, zero radius, both seams,
        // empty lists and a disc wider than the world.
        for head in [
            None,
            Some((3, 7, 3, 4.0)),
            Some((0, 0, 3, 4.0)),
            Some((36, 18, 3, 0.0)),
            Some((8, 8, 3, 1600.0)),
        ] {
            let heads: Vec<_> = head.into_iter().collect();
            let scan = Blooms(heads.clone(), None);
            for block_m in [0.25, 1.0, 4.0] {
                let bucketed = Blooms(heads.clone(), BloomBlocks::of(&view, &heads, block_m));
                for y in [2, 3, 4] {
                    for z in 0..19 {
                        for x in 0..37 {
                            let cell = view.config.index(x, y, z);
                            let expected = heads.iter().any(|&(sx, sz, layer, r2)| {
                                let dx = (x - sx).rem_euclid(37).min((sx - x).rem_euclid(37));
                                let dz = if topology == Topology::Torus {
                                    (z as i64 - sz)
                                        .rem_euclid(19)
                                        .min((sz - z as i64).rem_euclid(19))
                                } else {
                                    z as i64 - sz
                                };
                                layer == y as i64 && (dx * dx + dz * dz) as f64 <= r2
                            });
                            for blooms in [&scan, &bucketed] {
                                assert_eq!(
                                    bloom_at_hit(
                                        &view,
                                        &flora.view(),
                                        blooms,
                                        cell,
                                        false,
                                        (0.0, 0.0, 0.0),
                                        (1.0, 0.0, 0.0),
                                        0.0
                                    ),
                                    expected,
                                    "{topology:?}, block {block_m}, head {head:?}, cell ({x}, {y}, {z})"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
