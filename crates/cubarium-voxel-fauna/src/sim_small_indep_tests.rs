//! **SIM-SMALL, independent tests**: the laws the fauna's new indexes must keep, each
//! against a brute-force scan restated from the requirement (not from the new code).
//!
//! - [`crate::body_bins::BodyBins::around`]: every point within the reach by the wrapped
//!   distance is returned, each once, ascending, and only indices that were binned.
//! - The dormant egg bank (`births::dormant_eggs`): a clutch hears exactly the prey on foot
//!   within `footfall_radius_m` and is held back exactly by an adult of its lineage within
//!   `hatch_suppress_m`, the wrapped distance from its column centre, whichever radius is
//!   the larger.
//! - `births::bearing_host`: a tie on distance goes to the lower id; a host carrying
//!   `parasite_max_per_host` riders (this tick's newborns counted) is skipped.
//! - The tail guard: with no tap and no tail-reading controller, no observation carries the
//!   v3 tail; one tail reader among heuristics still gets its own; the tap encodes every
//!   due body.
//!
//! Mounted in `step` so that `births` and `places` are in reach.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use std::sync::{Arc, Mutex};

use super::{births, places};
use crate::body_bins::BodyBins;
use crate::{Actions, Animal, Attachment, Clutch, Controller, Dormancy, Fauna, FaunaConfig, Founder, Pose, Response, StartingStores};
use cubarium_voxel::{World, WrapM, fixture as world_fixture};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

/// A small deterministic stream on [0, 1) (splitmix64).
fn stream(seed: u64) -> impl FnMut() -> f64 {
    let mut s = seed;
    move || {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn dist(ring: WrapM, a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dz) = ring.delta(a, b);
    (dx * dx + dz * dz).sqrt()
}

// ---------------------------------------------------------------------------------------
// 1. BodyBins::around
// ---------------------------------------------------------------------------------------

/// Checks one query: strictly ascending (so each once), only binned indices, and every point
/// within `reach` of `q` by `ring`'s wrapped distance present.
fn check_query(bins: &BodyBins, ring: WrapM, points: &[(u32, f64, f64)], q: (f64, f64), reach: f64, what: &str) -> Vec<u32> {
    let mut out = vec![u32::MAX; 3]; // stale contents must be cleared
    bins.around(q.0, q.1, reach, &mut out);
    assert!(out.windows(2).all(|w| w[0] < w[1]), "{what}: not strictly ascending: {out:?}");
    let ids: Vec<u32> = points.iter().map(|p| p.0).collect();
    for k in &out {
        assert!(ids.contains(k), "{what}: index {k} was never binned");
    }
    for &(k, x, z) in points {
        if dist(ring, q, (x, z)) <= reach {
            assert!(out.binary_search(&k).is_ok(), "{what}: point {k} at ({x}, {z}) within {reach} m of {q:?} missed: {out:?}");
        }
    }
    out
}

/// **Hand-placed points on bin edges and seams, at reach zero and over the world**: a 20 m
/// by 12 m world (160 × 96 cells of 0.125 m) on 2 m bins (10 × 6). A point exactly on a bin
/// edge, on the seam at 0 and at the period (the same place), and a hair inside the period
/// is found by a zero-reach query at its own coordinates and by a query on the other side of
/// the seam; a reach larger than the world returns every point.
#[test]
fn sim_small_bins_edges_seams_reach_zero_and_reach_over_the_world() {
    for torus in [false, true] {
        let ring = if torus { WrapM::torus(20.0, 12.0) } else { WrapM::ring(20.0, 12.0) };
        let points: Vec<(u32, f64, f64)> = vec![
            (0, 4.0, 6.0),          // on an x and a z bin edge
            (1, 0.0, 0.0),          // the corner, on both seams
            (2, 20.0, 3.0),         // x at the period: the same column as x = 0
            (3, 20.0 - 1e-12, 4.0), // a hair below the period
            (4, -1e-300, 5.0),      // a hair below zero: rem_euclid rounds it to the period
            (5, 10.0, 12.0 - 1e-12),
            (6, 6.0, 2.0),
            (7, 19.0, 11.0),
        ];
        let bins = BodyBins::build(ring, 2.0, points.iter().copied());
        for &(k, x, z) in &points {
            let out = check_query(&bins, ring, &points, (x, z), 0.0, &format!("torus {torus}: reach 0 at point {k}"));
            assert!(out.contains(&k), "torus {torus}: a zero-reach query at point {k}'s own place");
        }
        // Across the x seam: from x = 19.5 the points at 0 and 20 are 0.5 m away.
        let out = check_query(&bins, ring, &points, (19.5, 0.0), 0.5, &format!("torus {torus}: x seam"));
        assert!(out.contains(&1), "torus {torus}: the corner across the x seam");
        check_query(&bins, ring, &points, (0.25, 3.0), 0.25, &format!("torus {torus}: x seam, the other way"));
        check_query(&bins, ring, &points, (0.0, 4.0), 1e-9, &format!("torus {torus}: a hair below the period"));
        // Across the z seam (a torus only: on a ring 11.75 → 0 is 11.75 m).
        let out = check_query(&bins, ring, &points, (0.0, 11.75), 0.25, &format!("torus {torus}: z seam"));
        if torus {
            assert!(out.contains(&1), "the corner across the z seam on a torus");
        }
        // Reach over the world: everything.
        let mut all = Vec::new();
        bins.around(3.0, 3.0, 50.0, &mut all);
        assert_eq!(all, (0..points.len() as u32).collect::<Vec<_>>(), "torus {torus}: a reach over the world reads every point");
        bins.around(3.0, 3.0, f64::INFINITY, &mut all);
        assert_eq!(all.len(), points.len(), "torus {torus}: an infinite reach reads every point");
    }
}

/// **One bin**: a bin size wider than the world (or not a number) puts every point in one
/// bin, and every query, however small its reach, returns every point once, ascending.
#[test]
fn sim_small_bins_one_bin_returns_every_point() {
    let ring = WrapM::torus(8.0, 6.0);
    let points: Vec<(u32, f64, f64)> = (0..9u32).map(|k| (k * 3 + 1, f64::from(k) * 0.9, f64::from(k % 3) * 2.0)).collect();
    for bin_m in [100.0, f64::NAN, 0.0, -1.0] {
        let bins = BodyBins::build(ring, bin_m, points.iter().copied());
        let mut out = Vec::new();
        bins.around(0.1, 0.1, 0.0, &mut out);
        assert_eq!(out, points.iter().map(|p| p.0).collect::<Vec<_>>(), "bin {bin_m}: one bin holds every point, ascending");
    }
}

/// **The law over random bodies**: on rings and tori whose sides are not whole multiples of
/// the bin, with points snapped half the time onto bin edges and the seams, and queries and
/// reaches likewise (0, one bin, several, the whole world), every query holds every point
/// within its reach, each once, ascending. Bounded: 6 worlds × 3 bin sizes × 300 queries.
#[test]
fn sim_small_bins_random_points_every_neighbour_once_in_order() {
    for (seed, torus, x_m, depth_m) in [(1u64, false, 20.0, 12.0), (2, true, 20.0, 12.0), (3, true, 7.5, 31.0), (4, false, 33.3, 5.0), (5, true, 16.0, 16.0), (6, false, 1.0, 1.0)] {
        let ring = if torus { WrapM::torus(x_m, depth_m) } else { WrapM::ring(x_m, depth_m) };
        let mut r = stream(seed);
        for bin_m in [0.7, 2.0, 3.3] {
            // Snap a coordinate onto a bin edge, the seam or the period, half of the time.
            let snap = |v: f64, period: f64, r: &mut dyn FnMut() -> f64| -> f64 {
                match (r() * 6.0) as u32 {
                    0 => (v / bin_m).round() * bin_m,
                    1 => 0.0,
                    2 => period,
                    _ => v,
                }
            };
            let points: Vec<(u32, f64, f64)> = (0..250u32)
                .map(|k| {
                    let x = snap(r() * x_m, x_m, &mut r);
                    let z = snap(r() * depth_m, depth_m, &mut r).min(if torus { depth_m } else { depth_m - 1e-9 });
                    // Ascending but not dense: indices need not be 0..n.
                    (k * 2 + 5, x, z)
                })
                .collect();
            let bins = BodyBins::build(ring, bin_m, points.iter().copied());
            for i in 0..300 {
                let q = (snap(r() * x_m, x_m, &mut r), snap(r() * depth_m, depth_m, &mut r).min(depth_m - 1e-9));
                let reach = match i % 5 {
                    0 => 0.0,
                    1 => bin_m,
                    2 => r() * 3.0 * bin_m,
                    3 => x_m.max(depth_m),
                    _ => r() * bin_m,
                };
                check_query(&bins, ring, &points, q, reach, &format!("seed {seed} bin {bin_m} query {i}"));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// 2. The dormant egg bank
// ---------------------------------------------------------------------------------------

const START: u64 = 100;

/// A config where a footfall is heard by distance alone (no tremor floor), the hatch is
/// blocked by any adult of the lineage within `hatch_suppress_m`, and a qualified egg
/// hatches on every dusk (with a host or without).
fn egg_knobs(footfall_m: f64, suppress_m: f64) -> FaunaConfig {
    let mut c = FaunaConfig {
        hatch_quest: true,
        hatch_chance_per_dusk: 1.0,
        parasite_attach_radius_m: 0.125,
        ..FaunaConfig::default()
    };
    c.predation.footfall_radius_m = footfall_m;
    c.predation.footfall_tremor_min = 0.0;
    c.predation.hatch_suppress = true;
    c.predation.hatch_suppress_max_adults = 0;
    c.predation.hatch_suppress_m = suppress_m;
    c.predation.egg_upkeep_per_s = 0.0;
    c
}

/// A flat world of 1 m cells, 32 × 32, on a torus or a ring: `x_m` 32 and depth 32.
fn egg_scene(c: FaunaConfig, torus: bool) -> (World, Flora, Fauna) {
    let mut wc = if torus { world_fixture::torus(32, 8, 32) } else { world_fixture::ring(32, 8, 32) };
    wc.voxel_m = 1.0;
    wc.day.mode = cubarium_voxel::weather::DayMode::Off;
    let world = world_fixture::flat(wc, 0);
    let mut fauna = Fauna::new(c);
    fauna.tick = START;
    (world, Flora::new(FloraConfig::default()), fauna)
}

/// A dormant lanternjaw egg at `site`, having heard `heard` distinct prey already (its
/// threshold is 2).
fn egg(f: &mut Fauna, site: Site, serial: u64, heard: usize) {
    let mut d = Dormancy { threshold: 2, viable_until_tick: START + 10_000, heard: [(0, 0); crate::predation::FOOTFALL_SLOTS], serial };
    for i in 0..heard {
        d.hear(1_000_000 + i as u64, f.tick);
    }
    let organic = f.config().founder(Founder::Lanternjaw).core.body_max;
    f.clutches.push(Clutch {
        site,
        count: 1,
        organic,
        mineral: organic * 0.125,
        energy: organic * 4.0,
        laid_tick: START - 1,
        lineage: Founder::Lanternjaw,
        dormancy: Some(d),
        wet_ticks: 0,
        dry_ticks: 0,
        face: None,
        temperament: None,
    });
}

/// A body of `lineage` at `(x, z)` (1 m cells), not yet inserted.
fn make(cx: &mut crate::live::Cx<'_>, lineage: Founder, body: f64, x: f64, z: f64) -> Animal {
    let site = Site { x: x.floor() as u32, y: 0, z: z.floor() as u32 };
    let pose = Pose { x, z, heading_rad: 0.0, ..Pose::at_site(site, 1.0) };
    let life = cx.config.founder(lineage).core.lifespan_median_s;
    births::newborn(
        cx,
        (crate::Species::Frondgrazer, Some(lineage)),
        (site, pose),
        body,
        Taken { organic: 1.5 * body, mineral: body * 0.125, energy: body * 4.0 },
        life,
        None,
    )
}

fn body(f: &mut Fauna, lineage: Founder, body: f64, x: f64, z: f64) -> u64 {
    f.lane(|cx| {
        let a = make(cx, lineage, body, x, z);
        let id = a.id;
        cx.insert(a);
        id
    })
}

/// A ground-going lineage the lanternjaw hunts (from the table, not assumed).
fn prey_lineage(c: &FaunaConfig) -> Founder {
    let h = c.founder(Founder::Lanternjaw).active_hunter().expect("the lanternjaw hunts");
    *Founder::ALL
        .iter()
        .find(|&&f| {
            let p = c.founder(f);
            f != Founder::Lanternjaw && f != Founder::Colony && h.hunts(f) && p.flight.is_none() && p.glider.is_none()
        })
        .expect("a ground prey")
}

/// The bank's tick, `dusk` or not; how many young hatched.
fn bank(f: &mut Fauna, w: &World, flora: &mut Flora, dusk: bool) -> usize {
    f.lane(|cx| {
        let mut young = Vec::new();
        births::dormant_eggs(cx, &w.view(), flora, dusk, &mut young);
        let n = young.len();
        for a in young {
            cx.insert(a);
        }
        n
    })
}

/// The prey ids a clutch has heard.
fn heard(c: &Clutch) -> Vec<u64> {
    let mut v: Vec<u64> = c.dormancy.expect("dormant").heard.iter().filter(|h| h.0 != 0).map(|h| h.0 - 1).collect();
    v.sort_unstable();
    v
}

/// **Footfall across the seams and at the edge of reach**: an egg in column (0, 0) — its
/// centre at (0.5, 0.5) — with `footfall_radius_m` 3 and `hatch_suppress_m` 1. Prey at the
/// wrapped distances, by hand: (30.0, 0.5) is 2.5 m across the x seam (heard); (29.4, 0.5) is
/// 3.1 m (not); (0.5, 3.5) is exactly 3 m (heard: the radius is inclusive); (0.5, 30.0) is
/// 2.5 m across the z seam on a torus (heard) and 29.5 m on a ring (not); (2.5, 2.5) is
/// 2.83 m (heard). A lanternjaw (not prey) at 1 m is not heard.
#[test]
fn sim_small_egg_hears_prey_across_both_seams_and_not_past_reach() {
    for torus in [false, true] {
        let (w, mut flora, mut f) = egg_scene(egg_knobs(3.0, 1.0), torus);
        let prey = prey_lineage(f.config());
        let pb = f.config().founder(prey).core.birth_body;
        let across_x = body(&mut f, prey, pb, 30.0, 0.5);
        let _past = body(&mut f, prey, pb, 29.4, 0.5);
        let at_edge = body(&mut f, prey, pb, 0.5, 3.5);
        let across_z = body(&mut f, prey, pb, 0.5, 30.0);
        let diagonal = body(&mut f, prey, pb, 2.5, 2.5);
        let lj = f.config().founder(Founder::Lanternjaw).core.body_min;
        let _kin = body(&mut f, Founder::Lanternjaw, lj, 1.5, 0.5);
        egg(&mut f, Site { x: 0, y: 0, z: 0 }, 1, 0);
        assert_eq!(bank(&mut f, &w, &mut flora, false), 0, "no hatch off dusk");
        let mut want = vec![across_x, at_edge, diagonal];
        if torus {
            want.push(across_z);
        }
        want.sort_unstable();
        assert_eq!(heard(&f.clutches[0]), want, "torus {torus}: the prey heard");
    }
}

/// **The bank reads the larger of its two radii**: with `hatch_suppress_m` 3 over a
/// `footfall_radius_m` 1, an adult lanternjaw 2.5 m away across the x seam holds a qualified
/// egg at dusk (and a prey 2.5 m away across the z seam is not heard: past the footfall
/// radius); 3.1 m away it does not hold it, and exactly 3 m away it does (inclusive). With
/// the radii the other way round (footfall 3, suppress 1) the adult at 2.5 m does not.
#[test]
fn sim_small_egg_hatch_held_exactly_by_an_adult_within_the_suppress_radius() {
    // (suppress_m, adult x, held?)
    for (suppress, adult_x, held) in [(3.0, 30.0, true), (3.0, 29.4, false), (1.0, 30.0, false), (3.0, 3.5, true)] {
        let (w, mut flora, mut f) = egg_scene(egg_knobs(if suppress > 1.0 { 1.0 } else { 3.0 }, suppress), true);
        let adult = f.config().founder(Founder::Lanternjaw).core.birth_body;
        body(&mut f, Founder::Lanternjaw, adult, adult_x, 0.5);
        let prey = prey_lineage(f.config());
        let pb = f.config().founder(prey).core.birth_body;
        let p = body(&mut f, prey, pb, 0.5, 30.0);
        egg(&mut f, Site { x: 0, y: 0, z: 0 }, 2, 2);
        let n = bank(&mut f, &w, &mut flora, true);
        assert_eq!(n == 0, held, "suppress {suppress} m, adult at x {adult_x}: held {held}");
        assert_eq!(f.clutches.is_empty(), !held);
        if held {
            let heard_p = heard(&f.clutches[0]).contains(&p);
            assert_eq!(heard_p, suppress <= 1.0, "a prey 2.5 m away is heard only within the footfall radius");
        }
    }
}

/// **The bank over random bodies equals the full scan**: on a torus and a ring, 60 bodies (a
/// third adult lanternjaws, the rest prey) anywhere, and 10 eggs at random columns, one bank
/// tick off dusk: each egg has heard exactly the prey within `footfall_radius_m` of its
/// column centre by the wrapped distance. Bounded: 4 seeds × 2 worlds.
#[test]
fn sim_small_egg_bank_equals_a_full_scan_over_random_bodies() {
    let mut pairs = 0;
    let mut seam_pairs = 0;
    for seed in 1..=4u64 {
        for torus in [false, true] {
            let (w, mut flora, mut f) = egg_scene(egg_knobs(3.0, 1.5), torus);
            let ring = w.config().wrap_m();
            let prey = prey_lineage(f.config());
            let pb = f.config().founder(prey).core.birth_body;
            let lj = f.config().founder(Founder::Lanternjaw).core.birth_body;
            let mut r = stream(seed * 31 + u64::from(torus));
            let mut prey_at: Vec<(u64, f64, f64)> = Vec::new();
            for k in 0..60 {
                let (x, z) = (r() * 32.0, r() * 32.0);
                if k % 3 == 0 {
                    body(&mut f, Founder::Lanternjaw, lj, x, z);
                } else {
                    prey_at.push((body(&mut f, prey, pb, x, z), x, z));
                }
            }
            let mut eggs = Vec::new();
            for s in 0..10u64 {
                // Half the eggs on the seams' rows and columns.
                let ex = if s % 2 == 0 { [0, 31][(r() * 2.0) as usize] } else { (r() * 32.0) as u32 };
                let ez = if s % 4 == 0 { [0, 31][(r() * 2.0) as usize] } else { (r() * 32.0) as u32 };
                let site = Site { x: ex, y: 0, z: ez };
                egg(&mut f, site, 10 + s, 0);
                eggs.push(site);
            }
            assert_eq!(bank(&mut f, &w, &mut flora, false), 0);
            assert_eq!(f.clutches.len(), eggs.len());
            for (c, site) in f.clutches.iter().zip(&eggs) {
                assert_eq!(c.site, *site);
                let at = (f64::from(site.x) + 0.5, f64::from(site.z) + 0.5);
                let mut want: Vec<u64> = prey_at.iter().filter(|p| dist(ring, at, (p.1, p.2)) <= 3.0).map(|p| p.0).collect();
                want.sort_unstable();
                assert!(want.len() <= crate::predation::FOOTFALL_SLOTS, "the fixture overfills an egg's memory");
                pairs += want.len();
                seam_pairs += prey_at
                    .iter()
                    .filter(|p| dist(ring, at, (p.1, p.2)) <= 3.0 && ((at.0 - p.1).abs() > 3.0 || (at.1 - p.2).abs() > 3.0))
                    .count();
                assert_eq!(heard(c), want, "seed {seed}, torus {torus}: egg at {site:?}");
            }
        }
    }
    assert!(pairs >= 10 && seam_pairs >= 1, "the random fixture must exercise hearing ({pairs}) and the seams ({seam_pairs})");
}

// ---------------------------------------------------------------------------------------
// 3. bearing_host
// ---------------------------------------------------------------------------------------

fn host_knobs(most: u32) -> FaunaConfig {
    FaunaConfig {
        parasite_max_per_host: most,
        parasite_take_body_per_day: 1.0,
        parasite_host_bear_per_day: 1.0,
        ..FaunaConfig::default()
    }
}

fn find_host(f: &Fauna, newborns: &[Animal], at: (f64, f64), radius: f64, ring: WrapM) -> Option<u64> {
    let rider = f.config().founder(Founder::Lanternjaw).core.body_min;
    births::bearing_host(f, newborns, Founder::Lanternjaw, rider, at, radius, ring).map(|a| a.id)
}

/// **A tie on distance goes to the lower id**, wherever the two lie: two hosts 2 m from the
/// query, the lower id first on one side and then on the other, and once across the x seam.
#[test]
fn sim_small_bearing_host_tie_goes_to_the_lower_id() {
    // (first-made host's place, second-made host's place, query): both 2 m away.
    let cases = [((8.5, 10.5), (12.5, 10.5), (10.5, 10.5)), ((12.5, 10.5), (8.5, 10.5), (10.5, 10.5)), ((30.5, 5.0), (2.5, 5.0), (0.5, 5.0)), ((2.5, 5.0), (30.5, 5.0), (0.5, 5.0))];
    for (a, b, q) in cases {
        let (w, _, mut f) = egg_scene(host_knobs(2), true);
        let host = f.config().founder(Founder::Browser).core.birth_body;
        assert!(crate::host_bears(f.config(), f.config().founder(Founder::Lanternjaw).core.body_min, host));
        let first = body(&mut f, Founder::Browser, host, a.0, a.1);
        let second = body(&mut f, Founder::Browser, host, b.0, b.1);
        assert!(first < second);
        assert_eq!(find_host(&f, &[], q, 3.0, w.config().wrap_m()), Some(first), "hosts at {a:?} and {b:?} from {q:?}");
        // A nearer one still wins over the lower id.
        let nearer = body(&mut f, Founder::Browser, host, q.0 + 1.0, q.1);
        assert_eq!(find_host(&f, &[], q, 3.0, w.config().wrap_m()), Some(nearer));
    }
}

/// **A host at its rider limit is skipped, counting this tick's newborns, and per host**:
/// with `parasite_max_per_host` 2, host A (1 m) carries one rider and one newborn rider —
/// full — so B (2 m, one rider) takes it, not C (3 m, none). Without the newborn A has room
/// and takes it. Riders lie on the query point and are themselves no host.
#[test]
fn sim_small_bearing_host_skips_a_full_host_counting_newborns() {
    let (w, _, mut f) = egg_scene(host_knobs(2), true);
    let ring = w.config().wrap_m();
    let host = f.config().founder(Founder::Browser).core.birth_body;
    let q = (10.5, 10.5);
    let a = body(&mut f, Founder::Browser, host, 11.5, 10.5);
    let b = body(&mut f, Founder::Browser, host, 10.5, 12.5);
    let c = body(&mut f, Founder::Browser, host, 7.5, 10.5);
    let rider = f.config().founder(Founder::Lanternjaw).core.body_min;
    for h in [a, b] {
        let id = body(&mut f, Founder::Lanternjaw, rider, q.0, q.1);
        f.body_mut(id).attached = Some(Attachment { host: h });
    }
    // A host-lineage body riding something else, on the query point: a rider is no host.
    let free_rider = body(&mut f, Founder::Browser, host, q.0, q.1);
    f.body_mut(free_rider).attached = Some(Attachment { host: c + 1_000 });
    let newborn = f.lane(|cx| {
        let mut n = make(cx, Founder::Lanternjaw, rider, q.0, q.1);
        n.attached = Some(Attachment { host: a });
        n
    });
    assert_eq!(find_host(&f, &[], q, 5.0, ring), Some(a), "A has room without the newborn");
    assert_eq!(find_host(&f, &[newborn], q, 5.0, ring), Some(b), "A is full with the newborn; B has room");
    // Two newborns on B as well: C, the only one with room.
    let more = f.lane(|cx| {
        let mut n = make(cx, Founder::Lanternjaw, rider, q.0, q.1);
        n.attached = Some(Attachment { host: b });
        n
    });
    assert_eq!(find_host(&f, &[newborn, more], q, 5.0, ring), Some(c));
    assert_eq!(find_host(&f, &[newborn, more], q, 2.5, ring), None, "C is out of a 2.5 m reach");
}

// ---------------------------------------------------------------------------------------
// 6. The tail guard
// ---------------------------------------------------------------------------------------

type Seen = Arc<Mutex<Vec<Vec<f64>>>>;

/// A controller that keeps every observation it is driven with and declares whether it
/// reads the v3 tail.
struct Rec {
    tail: bool,
    seen: Seen,
}

impl Controller for Rec {
    fn drive(&mut self, observation: &[f64]) -> Response {
        self.seen.lock().expect("seen").push(observation.to_vec());
        Response::Bounded(Actions { forward: 0.0, turn: 0.0, feed: 0.0 })
    }
    fn reset(&mut self) {}
    fn reads_tail(&self) -> bool {
        self.tail
    }
}

fn rec(f: &mut Fauna, id: u64, tail: bool) -> Seen {
    let seen = Seen::default();
    assert!(f.set_controller(id, Box::new(Rec { tail, seen: Arc::clone(&seen) })));
    seen
}

/// The `(sin, cos)` of the day phase in an observation's `SelfV3` block: on the unit circle
/// when the tail was encoded, both zero when it was left out.
fn phase_of(obs: &[f64]) -> (f64, f64) {
    let m = Founder::Blind.manifest();
    assert_eq!(obs.len(), m.inputs());
    let s = m.modules.iter().find(|m| m.name == "SelfV3").expect("a SelfV3 block");
    (obs[s.offset + 5], obs[s.offset + 6])
}

fn encoded(seen: &Seen) -> Vec<bool> {
    seen.lock()
        .expect("seen")
        .iter()
        .map(|o| {
            let (s, c) = phase_of(o);
            if s == 0.0 && c == 0.0 {
                false
            } else {
                assert!((s * s + c * c - 1.0).abs() < 1e-9, "an encoded phase lies on the unit circle: ({s}, {c})");
                true
            }
        })
        .collect()
}

fn blind(f: &mut Fauna, w: &World, x: f64) -> u64 {
    let id = fixture::introduce(f, w, Founder::Blind, StartingStores { body: 1.0, reserve: 0.5 });
    fixture::place(f, id, x, 1.5, fixture::EAST);
    id
}

/// **`any_reads_tail`**: false with no controller and with only non-readers, true as soon
/// as one controller reads the tail (wherever it sits in the table), false again once it is
/// replaced.
#[test]
fn sim_small_tail_guard_any_reads_tail_answers_for_the_whole_table() {
    let w = fixture::clock_off(21);
    let mut f = Fauna::new(fixture::hunting_config());
    let ids: Vec<u64> = (0..3).map(|k| blind(&mut f, &w, 2.0 + 2.0 * f64::from(k))).collect();
    assert!(!f.controllers.any_reads_tail(), "no controller");
    rec(&mut f, ids[0], false);
    rec(&mut f, ids[2], false);
    assert!(!f.controllers.any_reads_tail(), "two non-readers");
    rec(&mut f, ids[1], true);
    assert!(f.controllers.any_reads_tail(), "one reader in the middle of the table");
    rec(&mut f, ids[1], false);
    assert!(!f.controllers.any_reads_tail(), "the reader replaced");
}

/// **One tail reader among non-readers, no tap**: the reader's every observation carries
/// the tail (a phase on the unit circle) and the non-readers' none — the guard opens for
/// one reader and the per-body choice stands. Then **the tap with no reader**: before the tap
/// no body's observation carries the tail, with the tap every one does.
#[test]
fn sim_small_tail_guard_a_reader_or_the_tap_gets_the_tail_and_no_one_else() {
    let w = fixture::clock_off(22);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(fixture::hunting_config());
    let a = blind(&mut f, &w, 2.0);
    let b = blind(&mut f, &w, 5.0);
    let c = blind(&mut f, &w, 8.0);
    let (sa, sb, sc) = (rec(&mut f, a, false), rec(&mut f, b, true), rec(&mut f, c, false));
    for _ in 0..24 {
        f.step(&w, &mut flora);
    }
    let (ea, eb, ec) = (encoded(&sa), encoded(&sb), encoded(&sc));
    assert!(ea.len() >= 2 && eb.len() >= 2 && ec.len() >= 2, "each body sampled: {} {} {}", ea.len(), eb.len(), ec.len());
    assert!(eb.iter().all(|&e| e), "the reader gets its tail every sample: {eb:?}");
    assert!(!ea.iter().any(|&e| e) && !ec.iter().any(|&e| e), "the non-readers get none: {ea:?} {ec:?}");

    // No reader left: nothing encoded untapped, everything encoded tapped.
    let sb = rec(&mut f, b, false);
    sa.lock().expect("seen").clear();
    for _ in 0..12 {
        f.step(&w, &mut flora);
    }
    let untapped: Vec<bool> = encoded(&sa).into_iter().chain(encoded(&sb)).collect();
    assert!(!untapped.is_empty() && !untapped.iter().any(|&e| e), "no reader, no tap: no tail: {untapped:?}");
    sa.lock().expect("seen").clear();
    sb.lock().expect("seen").clear();
    f.start_tap();
    for _ in 0..12 {
        f.step(&w, &mut flora);
    }
    let tapped: Vec<bool> = encoded(&sa).into_iter().chain(encoded(&sb)).collect();
    assert!(!tapped.is_empty() && tapped.iter().all(|&e| e), "the tap encodes every due body: {tapped:?}");
}

/// **Places with one reader among non-readers, no tap**: `places::refresh` queries the
/// reader (its place cache is filled) and not the non-readers.
#[test]
fn sim_small_tail_guard_places_refresh_queries_only_the_reader() {
    let w = fixture::clock_off(23);
    let flora = Flora::new(FloraConfig::default());
    let mut c = fixture::hunting_config();
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    for p in &mut c.founders {
        p.senses.sight_m = 4.0;
        p.senses.sight_night_m = 4.0;
        p.senses.sight_still_fraction = 1.0;
        p.senses.sight_half_angle_deg = 180.0;
        p.senses.still_gain = 1.0;
        p.senses.feeding_sight_fraction = 1.0;
    }
    let mut f = Fauna::new(c);
    assert_eq!(f.config().perception.stagger_ticks(), 1, "every body is due every tick");
    let ids: Vec<u64> = (0..3)
        .map(|k| {
            let id = fixture::introduce(&mut f, &w, Founder::RippleSnail, StartingStores::FULL);
            fixture::place(&mut f, id, 2.125 + f64::from(k), 1.125, 0.0);
            id
        })
        .collect();
    rec(&mut f, ids[0], false);
    rec(&mut f, ids[1], true);
    rec(&mut f, ids[2], false);
    let sky = super::Sky { clock_on: false, daylight: 1.0, life_daylight: 1.0, downpour: false, rain_m_per_s: 0.0 };
    places::refresh_on(&mut f, &w.view(), &flora.view(), &sky);
    let cache = &f.side().place_cache;
    assert!(cache.contains_key(&ids[1]), "the reader is queried");
    assert!(!cache.contains_key(&ids[0]) && !cache.contains_key(&ids[2]), "the non-readers are not");
}
