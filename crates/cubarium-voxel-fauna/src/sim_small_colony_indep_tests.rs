//! **SIM-SMALL, independent tests: colony territories** (mounted in `colony`). The rule, from
//! [`territories`]' contract: a colony's home host is its own (the lowest id of the colonies
//! that call it home); any other host goes to the nearest nest within `forage_m` of its site
//! by [`site_distance`], ties to the lower id, or to none. [`held_by`] gives each colony its
//! hosts in the order the hosts came.

use super::*;
use cubarium_voxel::WrapM;

fn stand(k: u64) -> LarvaHost {
    LarvaHost::Stand(k)
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

/// The full scan, restated: home first, else the least `(distance, id)` within reach.
fn reference(nests: &[(u64, LarvaHost, Site)], hosts: &[(LarvaHost, Site)], forage_m: f64, v: f64, ring: WrapM) -> BTreeMap<LarvaHost, u64> {
    let mut out = BTreeMap::new();
    for &(k, s) in hosts {
        let home = nests.iter().filter(|n| n.1 == k).map(|n| n.0).min();
        let owner = home.or_else(|| {
            let mut best: Option<(f64, u64)> = None;
            for &(id, _, at) in nests {
                let d = site_distance(at, s, v, ring);
                if d <= forage_m && best.is_none_or(|(bd, bid)| d < bd || (d == bd && id < bid)) {
                    best = Some((d, id));
                }
            }
            best.map(|b| b.1)
        });
        if let Some(id) = owner {
            out.insert(k, id);
        }
    }
    out
}

/// **A hand-worked map** on an 8 m world (32 × 32 cells of 0.25 m), `forage_m` 1:
/// nests 10 at x 0 (home stand 1), 4 at x 2 m (home stand 2), 7 at x 7.5 m (home stand 3),
/// all on row 0; and 3 and 12 sharing home stand 11, far away. Hosts, by hand:
/// - stand 1, far from every nest: colony 10's home, so 10;
/// - stand 2 at x 0.25 m, beside nest 10: colony 4's home, so 4 (home before distance);
/// - stand 11: the home of 3 and 12, so 3, the lower id;
/// - stand 5 at x 0.5 m: 10 at 0.5 m, 7 at 1.0 m across the seam, 4 at 1.5 m (out): 10;
/// - stand 6 at x 7.75 m: 10 and 7 both 0.25 m (10 across the x seam): 7, the lower id;
/// - stand 7 at x 1 m: 10 and 4 both exactly 1 m (the reach is inclusive): 4;
/// - stand 8 at (4 m, 1 m): the nearest nest is 2.2 m away: none;
/// - stand 9 at (0, 7.5 m): nest 10 is 0.5 m away across the z seam on a torus (10), 7.5 m
///   on a ring (none).
#[test]
fn sim_small_territories_hand_worked_homes_ties_seams_and_reach() {
    let v = 0.25;
    for torus in [false, true] {
        let ring = if torus { WrapM::torus(8.0, 8.0) } else { WrapM::ring(8.0, 8.0) };
        let nests = vec![
            (10, stand(1), site(0, 0)),
            (4, stand(2), site(8, 0)),
            (7, stand(3), site(30, 0)),
            (12, stand(11), site(16, 26)),
            (3, stand(11), site(16, 24)),
        ];
        let hosts = vec![
            (stand(1), site(16, 16)),
            (stand(2), site(1, 0)),
            (stand(5), site(2, 0)),
            (stand(6), site(31, 0)),
            (stand(7), site(4, 0)),
            (stand(8), site(16, 4)),
            (stand(9), site(0, 30)),
            (stand(11), site(0, 16)),
        ];
        let t = ColonyTable { forage_m: 1.0, ..ColonyTable::default() };
        let got = territories(&nests, hosts.iter().copied(), &t, v, ring);
        let mut want: BTreeMap<LarvaHost, u64> =
            [(stand(1), 10), (stand(2), 4), (stand(11), 3), (stand(5), 10), (stand(6), 7), (stand(7), 4)].into_iter().collect();
        if torus {
            want.insert(stand(9), 10);
        }
        assert_eq!(got, want, "torus {torus}");
        assert_eq!(got, reference(&nests, &hosts, 1.0, v, ring), "torus {torus}: the reference agrees with the hand-worked map");
    }
}

/// **Random nests and hosts equal the full scan**: on rings and tori, 40 nests (ids
/// shuffled, a quarter sharing a home among a small pool so homes collide) and 120 hosts on
/// integer sites (so equal distances are common), reaches from 0 through one cell, several
/// metres and more than the world, and a reach that is not a number. Bounded: 6 seeds × 2
/// worlds × 5 reaches.
#[test]
fn sim_small_territories_random_equal_the_full_scan() {
    let v = 0.25;
    let mut s = 0x5EED_u64;
    let mut next = move |n: u64| {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (s >> 33) % n
    };
    let mut ties = 0;
    for seed in 0..6u64 {
        for torus in [false, true] {
            let (w, d) = (40u32 + seed as u32 * 3, 24u32 + seed as u32 * 5);
            let (x_m, depth_m) = (f64::from(w) * v, f64::from(d) * v);
            let ring = if torus { WrapM::torus(x_m, depth_m) } else { WrapM::ring(x_m, depth_m) };
            let nests: Vec<(u64, LarvaHost, Site)> = (0..40u64)
                .map(|i| {
                    let id = (i * 37 + seed * 11) % 101 + 1;
                    let home = if i % 4 == 0 { stand(500 + next(3)) } else { stand(1000 + i) };
                    (id, home, site(next(u64::from(w)) as u32, next(u64::from(d)) as u32))
                })
                .collect();
            let hosts: Vec<(LarvaHost, Site)> = (0..120u64)
                .map(|i| {
                    // Some hosts are nests' homes (the pool and a few private ones).
                    let k = match i % 10 {
                        0 => stand(500 + next(3)),
                        1 => stand(1000 + next(40)),
                        _ => stand(2000 + i),
                    };
                    (k, site(next(u64::from(w)) as u32, next(u64::from(d)) as u32))
                })
                .collect();
            // Hosts are distinct keys in a map; keep the first of any repeat.
            let mut seen = BTreeSet::new();
            let hosts: Vec<(LarvaHost, Site)> = hosts.into_iter().filter(|h| seen.insert(h.0)).collect();
            for forage_m in [0.0, v, 1.7, 3.0, x_m.max(depth_m) * 2.0] {
                let t = ColonyTable { forage_m, ..ColonyTable::default() };
                let got = territories(&nests, hosts.iter().copied(), &t, v, ring);
                let want = reference(&nests, &hosts, forage_m, v, ring);
                assert_eq!(got, want, "seed {seed}, torus {torus}, forage {forage_m}");
                // Count ties the rule had to break (a host with two nests at its least distance).
                for &(k, s) in &hosts {
                    if nests.iter().any(|n| n.1 == k) {
                        continue;
                    }
                    let mut ds: Vec<f64> = nests.iter().map(|n| site_distance(n.2, s, v, ring)).filter(|&d| d <= forage_m).collect();
                    ds.sort_by(f64::total_cmp);
                    if ds.len() >= 2 && ds[0] == ds[1] {
                        ties += 1;
                    }
                }
            }
            let t = ColonyTable { forage_m: f64::NAN, ..ColonyTable::default() };
            assert_eq!(territories(&nests, hosts.iter().copied(), &t, v, ring), reference(&nests, &hosts, f64::NAN, v, ring), "a reach that is no number");
        }
    }
    assert!(ties >= 5, "the fixture must exercise ties ({ties})");
}

/// **`held_by` keeps the hosts' order**: hosts fed in an order that is not their key order
/// come back per colony in that order, hosts no colony holds are left out, and a colony that
/// holds nothing has no list.
#[test]
fn sim_small_held_by_keeps_host_order() {
    let owner: BTreeMap<LarvaHost, u64> = [(stand(1), 10), (stand(2), 4), (stand(5), 10), (stand(9), 10), (stand(7), 4)].into_iter().collect();
    let order = [stand(9), stand(2), stand(8), stand(5), stand(1), stand(7), LarvaHost::Vine(3)];
    let held = held_by(&owner, order.iter().enumerate().map(|(i, &k)| (k, i)));
    assert_eq!(held.get(&10), Some(&vec![0, 3, 4]), "stand 9, stand 5, stand 1: as they came");
    assert_eq!(held.get(&4), Some(&vec![1, 5]), "stand 2, stand 7");
    assert_eq!(held.len(), 2, "only colonies that hold a host");
    // Equal to every colony's filter of the hosts, in host order (the scan it replaced).
    for id in [10u64, 4, 99] {
        let scan: Vec<usize> = order.iter().enumerate().filter(|(_, k)| owner.get(k) == Some(&id)).map(|(i, _)| i).collect();
        assert_eq!(held.get(&id).cloned().unwrap_or_default(), scan, "colony {id}");
    }
}
