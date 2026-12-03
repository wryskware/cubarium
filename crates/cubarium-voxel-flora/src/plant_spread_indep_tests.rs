//! **PLANT-SPREAD, independent pass: the change list's epochs.** A spread step closes an
//! epoch of the change list each tick instead of beginning it afresh, and the list must stay
//! bounded (memory) without losing what a recent reader needs. Checked against hand-worked
//! expectations: entries listed before later epochs come back moved by those epochs'
//! splices; the composed splices of several epochs are their composition; the oldest epochs
//! go first and the newest stay. No buffer size is pinned: each test grows the log until it
//! is seen to drop something.

use super::*;

fn site(i: usize) -> Site {
    Site { x: (i % 997) as u32, y: (i / 997 % 7) as u32, z: (i / 6979) as u32 }
}

/// **Many epochs: the oldest are dropped, a suffix of readers is kept, and each kept reader
/// gets exactly what was listed after it, moved by every later epoch.** A stand list of 10
/// that gains an entry at its front each epoch (every kept entry moves up one). Epoch `e`
/// lists stand `e mod len`, ground site `e`, face slot `e`, then closes. A reader taken at
/// epoch `e`'s start that is still served gets the stands listed in `e..` (each moved up by
/// the epochs that closed after it was listed), the sites and slots in order, and splices
/// that move every one of its entries up by the epochs since.
#[test]
fn a_long_log_drops_its_oldest_epochs_and_serves_the_newest_readers_exactly() {
    const N: usize = 200;
    let mut t = Touched::default();
    let mut len = 10usize;
    let mut cursors = Vec::new();
    let mut listed = Vec::new();
    for e in 0..N {
        cursors.push(t.cursor());
        let i = e % len;
        t.stand(i);
        t.ground(site(e));
        t.face(e);
        listed.push(i);
        len += 1;
        t.epoch(Splices::inserting(len, &[0]), Splices::inserting(len, &[0]), false);
    }
    let served: Vec<bool> = cursors.iter().map(|&c| t.since(c).is_some()).collect();
    let first = served.iter().position(|&s| s).expect("the newest reader is served");
    assert!(first > 0, "two hundred epochs are not all kept: the log is bounded");
    assert!(served[first..].iter().all(|&s| s), "the readers served are the newest ones: {served:?}");
    for e in first..N {
        let since = t.since(cursors[e]).expect("served");
        let want: Vec<u32> = (e..N).map(|j| (listed[j] + (N - j)) as u32).collect();
        assert_eq!(since.stands.as_ref(), want.as_slice(), "reader of epoch {e}: the stands, moved by the epochs after each");
        let sites: Vec<Site> = (e..N).map(site).collect();
        assert_eq!(since.ground, sites.as_slice(), "reader of epoch {e}: the ground sites in order");
        let faces: Vec<u32> = (e..N).map(|j| j as u32).collect();
        assert_eq!(since.faces, faces.as_slice(), "reader of epoch {e}: the face slots in order");
        let sp = since.splices.expect("epochs closed since");
        assert_eq!((sp.from_len as usize, sp.to_len as usize), (10 + e, 10 + N), "reader of epoch {e}: the lists' lengths");
        for i in 0..(10 + e) as u32 {
            assert_eq!(sp.map(i), Some(i + (N - e) as u32), "reader of epoch {e}: entry {i} moved up by the epochs since");
        }
        assert!(!since.ground_all);
    }
    // The newest reader, taken now, has nothing to read.
    let now = t.since(t.cursor()).expect("the end of the log");
    assert!(now.is_empty(), "nothing listed after the end");
}

/// **A log that fills with entries drops its oldest epochs and keeps the newest, without
/// beginning afresh.** Epochs of 30 000 ground sites each (a spread step lists its slice's
/// ground every tick) are added until the first epoch's reader is no longer served; then the
/// newest epoch's reader is served exactly its own entries, and a reader taken in the middle
/// of the open epoch exactly what followed it.
#[test]
fn a_full_log_keeps_the_newest_epochs_entries_exactly() {
    const PER: usize = 30_000;
    let mut t = Touched::default();
    let oldest = t.cursor();
    let mut starts = Vec::new();
    let mut e = 0;
    while t.since(oldest).is_some() {
        assert!(e < 64, "the log never dropped its oldest epoch: it is unbounded");
        starts.push(t.cursor());
        for i in 0..PER {
            t.ground(site(e * PER + i));
        }
        t.epoch(Splices::identity(0), Splices::identity(0), e % 2 == 1);
        e += 1;
    }
    assert!(e >= 2, "fixture: the log held at least one epoch before dropping");
    let last = starts[e - 1];
    let since = t.since(last).expect("the newest epoch's reader is served: the log did not begin afresh");
    let want: Vec<Site> = (0..PER).map(|i| site((e - 1) * PER + i)).collect();
    assert_eq!(since.ground, want.as_slice(), "the newest epoch's entries, all and in order");
    assert_eq!(since.ground_all, (e - 1) % 2 == 1, "the newest epoch's own ground_all");
    // A reader in the middle of the open epoch.
    for i in 0..10 {
        t.ground(site(1_000_000 + i));
    }
    let mid = t.cursor();
    t.stand(3);
    t.ground(site(2_000_000));
    let since = t.since(mid).expect("served");
    assert_eq!(since.ground, &[site(2_000_000)][..]);
    assert_eq!(since.stands.as_ref(), &[3][..]);
    assert!(since.splices.is_none(), "no epoch closed after it");
}
