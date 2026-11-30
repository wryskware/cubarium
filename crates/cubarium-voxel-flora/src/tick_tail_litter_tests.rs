//! **TICK-TAIL: a batch of vine litter opens its new ground slots in one pass** and ends with
//! the ground, the ledger and the ground marks one deposit at a time gave. The oracle is the
//! loop [`flush_litter`] was: sort, sum per site, [`deposit_litter`] each (each opening its own
//! slot by an insert). Fixture values are labelled; no tuned number is asserted.

use super::*;

/// The flush as it was before TICK-TAIL: each site's deposit opens its own slot.
fn flush_one_at_a_time(config: &FloraConfig, ground: &mut Vec<Ground>, ledger: &mut FloraLedger, litter: &mut Vec<(Site, f64)>) {
    litter.sort_by_key(|e| e.0);
    let mut i = 0;
    while i < litter.len() {
        let site = litter[i].0;
        let mut sum = 0.0;
        while i < litter.len() && litter[i].0 == site {
            sum += litter[i].1;
            i += 1;
        }
        deposit_litter(config, ground, ledger, site, sum);
    }
    litter.clear();
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 3, z }
}

/// The ground marks a call leaves, in order.
fn marked(f: impl FnOnce()) -> Vec<Site> {
    let listing = crate::spread::GroundListing::begin(true);
    f();
    listing.end()
}

#[test]
fn a_batch_opens_its_new_slots_as_one_deposit_at_a_time_did() {
    let config = FloraConfig::default();
    // fixture: an existing ground of every third site of a 40 × 4 strip, each with litter.
    let base: Vec<Ground> = (0..40)
        .flat_map(|x| (0..4).map(move |z| (x, z)))
        .filter(|(x, z)| (x + z) % 3 == 0)
        .map(|(x, z)| {
            let mut g = Ground::new(site(x, z), 0.01 * f64::from(x + 1));
            g.litter = 0.1 * f64::from(z + 1);
            g
        })
        .collect();
    let cases: Vec<Vec<(Site, f64)>> = vec![
        // New sites before, between and after the old ones, repeated sites, a site whose sum
        // is zero and one whose sum is negative (neither opens a slot), and old sites.
        vec![
            (site(0, 1), 0.2), (site(39, 3), 0.1), (site(20, 1), 0.05), (site(0, 1), 0.3),
            (site(5, 0), 0.0), (site(6, 0), -0.1), (site(3, 0), 0.4), (site(41, 0), 0.7), (site(1, 1), 1e-9),
        ],
        // One new site (the insert path), and none.
        vec![(site(1, 0), 0.3), (site(3, 0), 0.2)],
        vec![(site(3, 0), 0.2), (site(0, 0), 0.1)],
        // Every site new: past the end of the ground.
        vec![(site(50, 0), 0.1), (site(51, 2), 0.2), (site(52, 1), 0.3)],
    ];
    for (k, litter) in cases.into_iter().enumerate() {
        let (mut g1, mut l1, mut b1) = (base.clone(), FloraLedger::default(), litter.clone());
        let (mut g2, mut l2, mut b2) = (base.clone(), FloraLedger::default(), litter.clone());
        let m1 = marked(|| flush_litter(&config, &mut g1, &mut l1, &mut b1));
        let m2 = marked(|| flush_one_at_a_time(&config, &mut g2, &mut l2, &mut b2));
        assert_eq!(g1, g2, "case {k}: the ground");
        assert_eq!(l1, l2, "case {k}: the ledger");
        assert_eq!(m1, m2, "case {k}: the ground marks");
        assert!(b1.is_empty() && b2.is_empty());
        assert!(g1.windows(2).all(|w| w[0].site < w[1].site), "case {k}: the ground sorted");
    }
}
