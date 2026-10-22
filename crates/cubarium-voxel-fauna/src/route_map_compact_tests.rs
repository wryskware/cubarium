//! FOUND-PEAK: the route map's shared mouth patterns and flat column index answer exactly
//! what the per-face column lists and per-column face lists did. The oracle is the
//! definition itself: a face's columns are [`mouth_columns_from_face`] at that face, and a
//! column's faces are every face whose columns hold it, ascending.

use super::{RouteMap, mouth_columns_from_face};
use crate::{FaunaConfig, Founder};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::Site;

const V: f64 = 0.25;

/// A `width × depth` strip, soil from `y = 1` to `height(x, z)`.
fn terrain(width: u32, height: u32, depth: u32, ground: impl Fn(u32, u32) -> u32) -> World {
    let mut w = World::empty(VoxelConfig { width, height, depth, voxel_m: V, seed: 7, ..VoxelConfig::default() });
    for z in 0..depth {
        for x in 0..width {
            for y in 1..=ground(x, z) {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// Every face's columns against the definition, and every column's faces (in range and
/// off it) against the faces whose columns hold it.
fn check(world: &World, founder: Founder, what: &str) {
    let view = world.view();
    let phys = FaunaConfig::default().founder(founder).clone();
    let body = phys.adult_body();
    let map = RouteMap::for_founder(&view, &phys);
    assert!(!map.faces.is_empty(), "{what}: the fixture gives {founder:?} somewhere to stand");
    let c = view.config;
    let mut want: Vec<Vec<Vec<u32>>> = vec![vec![Vec::new(); c.width as usize]; c.depth as usize];
    for (i, face) in map.faces.iter().enumerate() {
        let cols = mouth_columns_from_face(&view, *face, &body);
        assert_eq!(map.mouth_columns(i), cols, "{what}: {founder:?} face {face:?}'s columns");
        for &(x, z) in &cols {
            want[z as usize][x.rem_euclid(i64::from(c.width)) as usize].push(i as u32);
        }
    }
    for z in 0..c.depth {
        for x in 0..c.width {
            assert_eq!(map.covering(x, z), want[z as usize][x as usize].as_slice(), "{what}: {founder:?} column ({x}, {z})");
            for y in 0..c.height {
                let site = Site { x, y, z };
                let by_def: Vec<usize> = want[z as usize][x as usize]
                    .iter()
                    .map(|&i| i as usize)
                    .filter(|&i| map.faces[i].y == y)
                    .collect();
                assert_eq!(map.faces_reaching_pool(site), by_def, "{what}: {founder:?} pool at {site:?}");
            }
        }
    }
    for (x, z) in [(c.width, 0), (0, c.depth), (c.width + 3, c.depth + 3)] {
        assert!(map.covering(x, z).is_empty(), "{what}: column ({x}, {z}) is off the world");
    }
}

/// Terraces and a pit on a ring wider than the biggest mouth's window: interior faces share
/// patterns, the z edges clip them and the x seam wraps them.
#[test]
fn terraced_ring_matches_the_definition() {
    let world = terrain(56, 26, 40, |x, z| 2 + (x / 9 + z / 13) % 3 + u32::from((20..24).contains(&x) && (14..18).contains(&z)) * 2);
    for founder in [Founder::Loftstrider, Founder::Browser, Founder::Blind] {
        check(&world, founder, "terraced ring");
    }
}

/// A ring narrower than the Loftstrider's mouth window: its columns wrap onto themselves, so
/// the window deduplicates wrapped repeats and some columns fall outside it.
#[test]
fn narrow_ring_matches_the_definition() {
    let world = terrain(9, 26, 30, |x, z| 2 + (x + z) % 2);
    for founder in [Founder::Loftstrider, Founder::Browser] {
        check(&world, founder, "narrow ring");
    }
}
