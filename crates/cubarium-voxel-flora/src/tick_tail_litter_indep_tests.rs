//! **TICK-TAIL, independent pass: a vine litter batch ends as main's flush ended it.**
//!
//! The reference is main's (d24fd30e2) `flush_litter` written out slowly: sort the batch by
//! site, sum each site's entries in that order, and for each site whose sum is above 0 mark it,
//! open its slot by one sorted `Vec::insert` (booking `initial_mineral` as it opens), then add
//! the litter through the one litter rule and book `vine_litter`. Every float is compared by
//! its bits (through `{:?}` of whole structs, which prints each f64's shortest round-trip form),
//! the ground marks as the ordered list they are. Test settings are explicit; no tuned default
//! is asserted.

use super::*;

/// Main's flush, one site and one insert at a time.
fn reference_flush(config: &FloraConfig, ground: &mut Vec<Ground>, ledger: &mut FloraLedger, litter: &mut Vec<(Site, f64)>) {
    litter.sort_by_key(|e| e.0);
    let mut i = 0;
    while i < litter.len() {
        let site = litter[i].0;
        let mut sum = 0.0;
        while i < litter.len() && litter[i].0 == site {
            sum += litter[i].1;
            i += 1;
        }
        if !(sum > 0.0) {
            continue;
        }
        crate::spread::ground_mark(site);
        let gi = match ground.binary_search_by_key(&site, |g| g.site) {
            Ok(gi) => gi,
            Err(gi) => {
                ledger.seeded_mineral_in += config.initial_mineral;
                ground.insert(gi, Ground::new(site, config.initial_mineral));
                gi
            }
        };
        let e = config.latticevine.energy_density;
        step::add_litter_cap(config.litter_energy_cap, &mut ground[gi], sum, 0.0, e * sum, ledger);
        ledger.vine_litter += sum;
    }
    litter.clear();
}

fn s(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

/// test settings: an `initial_mineral` and energy cap no default pins, so a slot opened with
/// the wrong mineral, or opened twice, shows.
fn config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.initial_mineral = 0.012_3;
    c.litter_energy_cap = 3.7;
    c
}

/// A ledger already carrying flows, so a booking added in another order or twice shows in its
/// float sum.
fn ledger() -> FloraLedger {
    FloraLedger { seeded_mineral_in: 0.1, vine_litter: 0.07, heat_out: 0.013, ..FloraLedger::default() }
}

fn ground_at(sites: impl IntoIterator<Item = Site>) -> Vec<Ground> {
    let mut g: Vec<Ground> = sites
        .into_iter()
        .enumerate()
        .map(|(k, site)| {
            let mut g = Ground::new(site, 0.001 * (k as f64 + 1.0));
            g.litter = 0.03 * (k % 5) as f64;
            g.litter_energy = 0.011 * (k % 3) as f64;
            g
        })
        .collect();
    g.sort_by_key(|g| g.site);
    g.dedup_by_key(|g| g.site);
    g
}

fn marked(f: impl FnOnce()) -> Vec<Site> {
    let listing = crate::spread::GroundListing::begin(true);
    f();
    listing.end()
}

/// Runs both flushes on copies of `ground` and asserts the same ground, ledger and marks.
fn same(what: &str, ground: &[Ground], batch: Vec<(Site, f64)>) -> usize {
    let config = config();
    let (mut g_new, mut l_new, mut b_new) = (ground.to_vec(), ledger(), batch.clone());
    let (mut g_old, mut l_old, mut b_old) = (ground.to_vec(), ledger(), batch);
    let m_new = marked(|| flush_litter(&config, &mut g_new, &mut l_new, &mut b_new));
    let m_old = marked(|| reference_flush(&config, &mut g_old, &mut l_old, &mut b_old));
    assert_eq!(g_new.len(), g_old.len(), "{what}: the ground's slots");
    for (a, b) in g_new.iter().zip(&g_old) {
        assert_eq!(format!("{a:?}"), format!("{b:?}"), "{what}: the slot at {:?}", b.site);
    }
    assert_eq!(format!("{l_new:?}"), format!("{l_old:?}"), "{what}: the ledger");
    assert_eq!(l_new.seeded_mineral_in.to_bits(), l_old.seeded_mineral_in.to_bits(), "{what}: initial_mineral booked");
    assert_eq!(m_new, m_old, "{what}: the ground marks");
    assert!(b_new.is_empty(), "{what}: the batch is consumed");
    g_old.len() - ground.len()
}

/// **The shapes of a batch against the ground**: new sites on an empty ground, all before the
/// first slot, all after the last, interleaved with old ones, an old site repeated, the same new
/// site several times, exactly one and exactly two new sites (the insert path and the smallest
/// merge), and sums of 0, -0, negative and NaN (main opened no slot and booked nothing for any
/// of them: `!(sum > 0.0)`).
#[test]
fn every_batch_shape_ends_as_main_flush_ended_it() {
    let base = ground_at((10..20).step_by(2).map(|x| s(x, 5)));
    let nan = f64::NAN;
    let cases: Vec<(&str, Vec<Ground>, Vec<(Site, f64)>, usize)> = vec![
        ("empty ground", Vec::new(), vec![(s(3, 0), 0.2), (s(1, 0), 0.1), (s(2, 9), 0.3)], 3),
        ("all before the first", base.clone(), vec![(s(1, 1), 0.2), (s(0, 0), 0.4), (s(9, 9), 0.1)], 3),
        ("all after the last", base.clone(), vec![(s(30, 0), 0.2), (s(19, 0), 0.5), (s(25, 1), 0.1)], 3),
        (
            "interleaved, old repeated, a new one thrice",
            base.clone(),
            vec![(s(11, 5), 0.2), (s(12, 5), 0.3), (s(11, 5), 0.1), (s(15, 4), 0.05), (s(12, 5), 0.02), (s(11, 5), 1e-9), (s(17, 6), 0.4), (s(14, 5), 0.6)],
            3,
        ),
        ("one new site", base.clone(), vec![(s(13, 5), 0.2), (s(12, 5), 0.3)], 1),
        ("two new sites", base.clone(), vec![(s(13, 5), 0.2), (s(21, 0), 0.3)], 2),
        (
            "zero, minus zero, negative and NaN sums open nothing",
            base.clone(),
            vec![(s(1, 0), 0.0), (s(2, 0), -0.0), (s(3, 0), -0.2), (s(4, 0), nan), (s(4, 0), 0.5), (s(5, 0), 0.3), (s(5, 0), -0.3), (s(13, 5), 0.2), (s(31, 0), 0.1)],
            2,
        ),
        ("only old sites", base.clone(), vec![(s(10, 5), 0.2), (s(18, 5), 0.3)], 0),
        ("an empty batch", base.clone(), Vec::new(), 0),
    ];
    for (what, ground, batch, opened) in cases {
        assert_eq!(same(what, &ground, batch), opened, "{what}: the slots opened (worked by hand)");
    }
}

/// **A batch of several hundred** deposits over a patch where a quarter of the sites already
/// have ground, in a scrambled order with repeats: the ground, ledger and marks are main's.
#[test]
fn a_batch_of_several_hundred_ends_as_main_flush_ended_it() {
    let mut x: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % n
    };
    let base = ground_at((0..30).flat_map(|i| (0..30).map(move |k| s(i, k))).filter(|g| (g.x * 7 + g.z * 3) % 4 == 0));
    let batch: Vec<(Site, f64)> = (0..700).map(|_| (s(next(32) as u32, next(31) as u32), (next(1000) as f64) * 1.37e-4 + 1e-6)).collect();
    let opened = same("several hundred", &base, batch);
    assert!(opened > 200, "fixture: hundreds of new slots ({opened})");
}
