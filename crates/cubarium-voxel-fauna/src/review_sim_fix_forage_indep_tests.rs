//! REVIEW-SIM-FIX-TESTS (fix 2) through `fauna.colony.forage_m`, mounted in `colony` so that
//! `territories` (what the colony step calls with the knob) is in reach. The rule, restated
//! from its contract: a colony's home host is its own (lowest id); any other host goes to the
//! nearest nest within `forage_m` of its site by `site_distance`, ties to the lower id, or to
//! none. Near zero (1e-9 m, 1 µm, 0.5 mm on a 64 m world: 2^32 bins asked before the fix) it
//! must not panic and must give what a small ordinary reach (1 cm) gives, every other host
//! being at least a cell (0.25 m) from every nest.
use super::*;
use cubarium_voxel::WrapM;

fn stand(k: u64) -> LarvaHost {
    LarvaHost::Stand(k)
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

/// By hand: nests 5 at (10, 10) home 100, 3 at (10, 10) home 101 (two nests on one site), 9 at
/// (200, 40) home 102. Hosts: 100 far away (its home: 5); 200 on site (10, 10) (distance 0 to
/// 5 and 3: the tie to 3); 201 on (200, 40) (distance 0 to 9); 202 on (11, 10), a cell from 5
/// and 3 (none at any reach under a cell); 203 on (255, 40), a cell from 9 across nothing
/// (none); 204 on (0, 10) and nest 6 at (255, 10) home 103: a cell across the x seam (none).
#[test]
fn a_near_zero_forage_reach_gives_what_a_small_ordinary_reach_gives() {
    let v = 0.25;
    for torus in [false, true] {
        let ring = if torus { WrapM::torus(64.0, 64.0) } else { WrapM::ring(64.0, 64.0) };
        let nests = vec![(5, stand(100), site(10, 10)), (3, stand(101), site(10, 10)), (9, stand(102), site(200, 40)), (6, stand(103), site(255, 10))];
        let hosts = vec![
            (stand(100), site(128, 200)),
            (stand(200), site(10, 10)),
            (stand(201), site(200, 40)),
            (stand(202), site(11, 10)),
            (stand(203), site(201, 40)),
            (stand(204), site(0, 10)),
        ];
        let want: BTreeMap<LarvaHost, u64> = [(stand(100), 5), (stand(101), 3), (stand(102), 9), (stand(103), 6), (stand(200), 3), (stand(201), 9)]
            .into_iter()
            .filter(|(k, _)| hosts.iter().any(|h| h.0 == *k))
            .collect();
        let ordinary = territories(&nests, hosts.iter().copied(), &ColonyTable { forage_m: 0.01, ..ColonyTable::default() }, v, ring);
        assert_eq!(ordinary, want, "torus {torus}: 1 cm, by hand");
        for forage_m in [1e-9, 1e-6, 5e-4] {
            let t = ColonyTable { forage_m, ..ColonyTable::default() };
            assert_eq!(territories(&nests, hosts.iter().copied(), &t, v, ring), want, "torus {torus}: forage {forage_m} m");
        }
    }
}
