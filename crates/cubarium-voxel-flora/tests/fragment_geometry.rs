//! Independent marked-set contract for litter fragmentation. No simulation ticks,
//! production distance helpers, indexed-search helpers, or scan oracle are used.
use cubarium_voxel::{Config, Topology, World};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use std::collections::BTreeSet;

fn at(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

fn world(width: u32, height: u32, depth: u32, torus: bool, voxel_m: f64) -> World {
    World::empty(Config {
        width,
        height,
        depth,
        voxel_m,
        topology: if torus {
            Topology::Torus
        } else {
            Topology::Ring
        },
        ..cubarium_voxel::fixture::ring(width, height, depth)
    })
}

// Measure in metres, independently of both production paths. Enumerating the
// neighbouring periodic images avoids reusing the implementation's min/dz rule.
fn distance_squared(w: &World, a: Site, b: Site, torus: bool) -> f64 {
    let cfg = w.config();
    let nearest_image = |delta: i64, period: u32| {
        [-1, 0, 1]
            .into_iter()
            .map(|image| (delta + image * i64::from(period)).pow(2))
            .min()
            .unwrap()
    };
    let dx2 = nearest_image(i64::from(a.x) - i64::from(b.x), cfg.width);
    let dy2 = (i64::from(a.y) - i64::from(b.y)).pow(2);
    let dz = i64::from(a.z) - i64::from(b.z);
    let dz2 = if torus {
        nearest_image(dz, cfg.depth)
    } else {
        dz.pow(2)
    };
    (dx2 + dy2 + dz2) as f64 * cfg.voxel_m.powi(2)
}

fn check(w: &World, torus: bool, sites: &[Site], center: Site, radius_m: f64) {
    const OLD: f64 = 23.0;
    const DURATION: f64 = 11.0;
    let mut sites = sites.to_vec();
    sites.sort_unstable();
    sites.dedup();
    let mut flora = Flora::new(FloraConfig {
        // Public-API setup: mark the first batch with a radius covering the world,
        // then add fresh faces. Check setup explicitly before testing the query.
        litter_fragment_radius_m: 10_000.0,
        litter_fragment_duration_s: OLD,
        ..FloraConfig::default()
    });
    let deposit = |flora: &mut Flora, site| {
        assert!(flora.deposit(
            site,
            Deposit {
                kind: DepositKind::Litter,
                organic: 1.0,
                mineral: 0.0,
                energy: 0.0,
            }
        ));
    };
    for &site in sites.iter().step_by(2) {
        deposit(&mut flora, site);
    }
    flora.fragment_litter_world(&w.view(), center);
    for &site in sites.iter().skip(1).step_by(2) {
        deposit(&mut flora, site);
    }
    let before: Vec<_> = flora
        .view()
        .ground
        .iter()
        .map(|g| (g.site, g.fragmented_s))
        .collect();
    let initial: Vec<_> = sites
        .iter()
        .enumerate()
        .map(|(i, &site)| (site, if i % 2 == 0 { OLD } else { 0.0 }))
        .collect();
    assert_eq!(
        before, initial,
        "fixture must contain the requested sorted faces and timers"
    );
    let mut config = flora.config().clone();
    config.litter_fragment_radius_m = radius_m;
    config.litter_fragment_duration_s = DURATION;
    flora.replace_config(config).unwrap();

    let expected: Vec<_> = before
        .iter()
        .map(|&(site, previous)| {
            let timer = if distance_squared(w, center, site, torus) <= radius_m.powi(2) {
                DURATION
            } else {
                previous
            };
            (site, timer)
        })
        .collect();
    flora.fragment_litter_world(&w.view(), center);
    let actual: Vec<_> = flora
        .view()
        .ground
        .iter()
        .map(|g| (g.site, g.fragmented_s))
        .collect();
    // Comparing every timer tests both membership and preservation of old marks;
    // it also detects disappearing, reordered, or unexpectedly inserted faces.
    assert_eq!(
        actual,
        expected,
        "center={center:?}, radius_m={radius_m}, torus={torus}, dims=({}, {}, {}), voxel_m={}",
        w.config().width,
        w.config().height,
        w.config().depth,
        w.config().voxel_m
    );
}

#[test]
fn torus_seams_include_both_run_ends() {
    let w = world(12, 6, 10, true, 0.5);
    for x in [0, 11] {
        for z in [0, 9] {
            let center = at(x, 2, z);
            let mut sites = vec![center, at(5, 2, 5)];
            for delta in [-2_i32, -1, 1, 2] {
                sites.push(at((x as i32 + delta).rem_euclid(12) as u32, 2, z));
                sites.push(at(x, 2, (z as i32 + delta).rem_euclid(10) as u32));
            }
            for radius in [0.5, 1.0] {
                check(&w, true, &sites, center, radius);
            }
        }
    }
}

#[test]
fn ring_walls_do_not_wrap_z() {
    let w = world(12, 6, 10, false, 0.5);
    for z in [0, 9] {
        let sites = [
            at(0, 2, 0),
            at(0, 2, 1),
            at(0, 2, 8),
            at(0, 2, 9),
            at(11, 2, z),
            at(1, 2, z),
            at(6, 2, z),
        ];
        check(&w, false, &sites, at(0, 2, z), 0.5);
    }
}

#[test]
fn vertical_limits_preserve_sparse_overhangs() {
    let w = world(16, 9, 16, true, 1.0);
    let sites = [
        at(3, 0, 3),
        at(3, 1, 3),
        at(3, 2, 3),
        at(3, 4, 3),
        at(3, 6, 3),
        at(3, 7, 3),
        at(3, 8, 3),
        at(4, 0, 3),
        at(2, 8, 3),
        at(3, 4, 4),
        at(3, 4, 5),
        at(4, 6, 4),
    ];
    for y in [0, 4, 8] {
        check(&w, true, &sites, at(3, y, 3), 2.0);
    }
}

#[test]
fn radius_is_closed_subcell_and_in_metres() {
    for voxel_m in [0.25, 1.5] {
        let w = world(16, 12, 16, true, voxel_m);
        let center = at(6, 5, 6);
        let sites = [
            center,
            at(7, 5, 6),
            at(6, 6, 6),
            at(6, 5, 7),
            at(8, 5, 6),
            at(6, 7, 6),
            at(6, 5, 8),
            at(7, 6, 7),
            at(9, 9, 6),
            at(11, 5, 6),
            at(12, 5, 6),
        ];
        for cells in [0.0, 0.75, 1.0 - 1e-9, 1.0, 2.0 - 1e-9, 2.0, 5.0 - 1e-9, 5.0] {
            check(&w, true, &sites, center, cells * voxel_m);
        }
    }
}

#[test]
fn narrow_worlds_cover_half_axis_and_fallback() {
    for torus in [false, true] {
        for (width, depth) in [(8, 64), (64, 8)] {
            let w = world(width, 9, depth, torus, 0.25);
            let mut sites = vec![];
            for x in [0, 1, 3, 4, width - 1] {
                for z in [0, 1, 3, 4, depth - 1] {
                    sites.push(at(x, 4, z));
                }
            }
            sites.extend([at(0, 0, 0), at(0, 8, 0)]);
            for center in [at(0, 4, 0), at(width - 1, 4, depth - 1)] {
                // Exactly 2r on the short axis, while the long axis is still local.
                for cells in [4.0 - 1e-9, 4.0, 4.0 + 1e-9, 5.0, 32.0, 65.0] {
                    check(&w, torus, &sites, center, cells * 0.25);
                }
            }
        }
    }
}

#[test]
fn empty_and_single_face_queries() {
    let w = world(10, 6, 12, true, 0.5);
    for radius in [0.0, 0.49, 0.5, 3.0, 7.0] {
        check(&w, true, &[], at(0, 0, 0), radius);
        check(&w, true, &[at(9, 0, 0)], at(0, 0, 0), radius);
        check(&w, true, &[at(9, 0, 0)], at(9, 0, 0), radius);
    }
}

// SplitMix64, fixed seed and bounded cases; no dependency or production RNG.
struct Rng(u64);
impl Rng {
    fn below(&mut self, limit: u32) -> u32 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut v = self.0;
        v = (v ^ (v >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        v = (v ^ (v >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((v ^ (v >> 31)) % u64::from(limit)) as u32
    }
}

#[test]
fn random_small_worlds_match_independent_distance() {
    let mut rng = Rng(0x6e12_4b39_85d0_a7cf);
    for case in 0..192 {
        let width = 6 + rng.below(35);
        let depth = 6 + rng.below(35);
        let height = 3 + rng.below(8);
        let torus = rng.below(2) == 0;
        let voxel_m = [0.125, 0.5, 1.25][rng.below(3) as usize];
        let w = world(width, height, depth, torus, voxel_m);
        let center = at(rng.below(width), rng.below(height), rng.below(depth));
        let mut sites = BTreeSet::new();
        for _ in 0..rng.below(81) {
            sites.insert(at(rng.below(width), rng.below(height), rng.below(depth)));
        }
        // Most clouds also have close witnesses, so small-radius cases exercise
        // positive membership as well as preservation of distant old marks.
        if case % 4 != 0 {
            sites.extend([
                center,
                at((center.x + 1) % width, center.y, center.z),
                at(center.x, center.y, (center.z + 1) % depth),
            ]);
        }
        let half = f64::from(width.min(depth)) / 2.0;
        let cells = match case % 8 {
            0 => 0.0,
            1 => 0.9,
            2 => 1.0,
            3 => half - 1e-9,
            4 => half,
            5 => half + 1e-9,
            _ => f64::from(rng.below(4 * width.max(depth))) / 4.0,
        };
        check(
            &w,
            torus,
            &sites.into_iter().collect::<Vec<_>>(),
            center,
            cells * voxel_m,
        );
    }
}
