//! SHRED-EAT: [`Flora::fragment_litter_world`] finds the faces in reach by binary search in
//! the site-sorted ground instead of walking every face. Old path against new on the same
//! inputs: the same faces are marked fragmented, and nothing else changes.

use crate::{Flora, FloraConfig, Ground, Site};
use cubarium_voxel::{Config as VoxelConfig, Topology, World};

/// A small deterministic stream (splitmix64), so the fixtures need no RNG crate.
struct Mix(u64);
impl Mix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n)) as u32
    }
}

fn world(width: u32, depth: u32, height: u32, voxel_m: f64, topology: Topology) -> World {
    World::empty(VoxelConfig { width, height, depth, voxel_m, seed: 7, topology, ..VoxelConfig::default() })
}

/// Faces at random columns and heights, several per column in places, sorted and unique as
/// the layer keeps them, with distinct marker durations so a stray write would show.
fn flora(world: &World, faces: usize, radius_m: f64, mix: &mut Mix) -> Flora {
    let c = world.config();
    let mut config = FloraConfig::for_voxel_size(c.voxel_m);
    config.litter_fragment_radius_m = radius_m;
    config.litter_fragment_duration_s = 9.0;
    let mut flora = Flora::new(config);
    let mut sites: Vec<Site> = (0..faces)
        .map(|_| Site { x: mix.below(c.width), y: mix.below(c.height), z: mix.below(c.depth) })
        .collect();
    sites.sort();
    sites.dedup();
    flora.ground = sites
        .into_iter()
        .enumerate()
        .map(|(k, s)| {
            let mut g = Ground::new(s, 0.0);
            g.fragmented_s = (k % 3) as f64;
            g
        })
        .collect();
    flora
}

fn marks(flora: &Flora) -> Vec<(Site, f64)> {
    flora.ground.iter().map(|g| (g.site, g.fragmented_s)).collect()
}

/// For each fixture: every listed bite site (seams, corners, the floor, random) gives the
/// scan's marks under the indexed path.
fn agree(world: &World, faces: usize, radii_m: &[f64], extra: usize, seed: u64) {
    let c = world.config();
    let view = world.view();
    let mut mix = Mix(seed);
    let (w, d, h) = (c.width, c.depth, c.height);
    let mut bites = vec![
        Site { x: 0, y: 0, z: 0 },
        Site { x: w - 1, y: h - 1, z: d - 1 },
        Site { x: 0, y: 1, z: d - 1 },
        Site { x: w - 1, y: 2, z: 0 },
        Site { x: w / 2, y: h / 2, z: d / 2 },
        Site { x: 1, y: 0, z: 1 },
    ];
    for _ in 0..extra {
        bites.push(Site { x: mix.below(w), y: mix.below(h), z: mix.below(d) });
    }
    let mut marked = 0;
    for &radius_m in radii_m {
        let base = flora(world, faces, radius_m, &mut Mix(seed ^ radius_m.to_bits()));
        for &site in &bites {
            let (mut old, mut new) = (base.clone(), base.clone());
            old.fragment_litter_scan(&view, site);
            new.fragment_litter_world(&view, site);
            let (o, n) = (marks(&old), marks(&new));
            assert_eq!(o, n, "radius {radius_m} m at {site:?} on {:?} {w}x{d}", c.topology);
            marked += o.iter().filter(|(_, s)| *s == 9.0).count();
        }
    }
    // Not vacuous: the reaches did mark faces.
    assert!(marked > 0);
}

#[test]
fn indexed_fragmentation_marks_the_faces_the_full_scan_marks_on_a_torus() {
    let w = world(16, 12, 8, 0.25, Topology::Torus);
    // Fractional, integer-exact and sub-cell reaches; a radius of half the world or more
    // takes the full-scan fallback and must agree too.
    agree(&w, 900, &[0.5, 0.75, 1.0, 0.1, 0.0, 1.3, 1.49, 2.0, 5.0], 40, 11);
}

#[test]
fn indexed_fragmentation_marks_the_faces_the_full_scan_marks_on_a_ring() {
    let w = world(16, 10, 8, 0.25, Topology::Ring);
    agree(&w, 700, &[0.5, 0.75, 1.0, 0.1, 1.24, 1.26, 3.0], 40, 23);
}

#[test]
fn indexed_fragmentation_counts_a_mark_only_inside_the_reach_on_a_dense_patch() {
    // Every face of a 9 x 9 x 9 box on a torus: a 1-cell reach about an interior site marks
    // exactly the site and its six axis neighbours (a hand count), and nothing beyond.
    let world = world(9, 9, 9, 1.0, Topology::Torus);
    let mut config = FloraConfig::for_voxel_size(1.0);
    config.litter_fragment_radius_m = 1.0;
    config.litter_fragment_duration_s = 5.0;
    let mut flora = Flora::new(config);
    let mut sites = Vec::new();
    for x in 0..9 {
        for y in 0..9 {
            for z in 0..9 {
                sites.push(Site { x, y, z });
            }
        }
    }
    flora.ground = sites.into_iter().map(|s| Ground::new(s, 0.0)).collect();
    // On the seam corner: x and z neighbours wrap, y = 0 has only its upper neighbour.
    let at = Site { x: 0, y: 0, z: 8 };
    flora.fragment_litter_world(&world.view(), at);
    let mut marked: Vec<Site> = flora.ground.iter().filter(|g| g.fragmented_s == 5.0).map(|g| g.site).collect();
    marked.sort();
    let mut want = vec![
        at,
        Site { x: 1, y: 0, z: 8 },
        Site { x: 8, y: 0, z: 8 },
        Site { x: 0, y: 1, z: 8 },
        Site { x: 0, y: 0, z: 0 },
        Site { x: 0, y: 0, z: 7 },
    ];
    want.sort();
    assert_eq!(marked, want);
}
