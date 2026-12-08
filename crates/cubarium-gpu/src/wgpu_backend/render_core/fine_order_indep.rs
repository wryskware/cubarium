//! FINE-TESTS (independent): the fine pass's entry order ([`Cands::order`]) against its
//! documented rule, worked by hand and by a plain reference: past the cap the `cap` nearest
//! candidates are kept, an exact distance tie on the cap's edge going to the earlier candidate;
//! those kept come out by draw key ((model, level, layer B) as a tuple), equal keys in the order
//! they came. No device.
#![forbid(unsafe_code)]

use super::{Cands, EntryGpu};

/// A candidate: its draw key's parts and its squared distance from the eye.
type Cand = ((usize, u8, bool), f32);

fn cands(list: &[Cand]) -> Cands {
    let mut c = Cands::default();
    for (i, &(key, dist)) in list.iter().enumerate() {
        // The entry carries the candidate's arrival index, so what comes out can be traced.
        c.push(key, EntryGpu { pos: [i as f32; 4], ..EntryGpu::default() }, dist);
    }
    c
}

/// The arrival indices `order` puts out, checked to carry their own keys.
fn order(list: &[Cand], cap: usize, near: &mut Vec<(f32, u32)>, out: &mut Vec<(u64, u32)>) -> Vec<u32> {
    let c = cands(list);
    c.order(cap, near, out);
    for &(key, i) in out.iter() {
        assert_eq!(Cands::unpack(key), list[i as usize].0, "candidate {i} came out under another key");
        assert_eq!(c.entry[i as usize].pos[0], i as f32, "candidate {i}'s entry is not its own");
    }
    out.iter().map(|&(_, i)| i).collect()
}

/// The rule written out plainly: nearest first (ties by arrival), the first `cap`, then by key
/// tuple (ties by arrival).
fn reference(list: &[Cand], cap: usize) -> Vec<u32> {
    let mut idx: Vec<u32> = (0..list.len() as u32).collect();
    idx.sort_by(|&a, &b| list[a as usize].1.total_cmp(&list[b as usize].1).then(a.cmp(&b)));
    idx.truncate(cap);
    idx.sort_by_key(|&i| (list[i as usize].0, i));
    idx
}

/// **Past the cap the nearest are kept, whatever order the candidates arrive in.** Twelve
/// candidates at distinct distances 1..=12 (each its own model), cap 5: the five at distances
/// 1..=5 are kept under every arrival order tried (as given, reversed, rotated, interleaved), and
/// come out in model order. Rejects a keep that takes the first or last `cap` in list order, or
/// one whose result depends on where a candidate sat.
#[test]
fn past_the_cap_the_nearest_are_kept_whatever_order_they_arrive_in() {
    // Model m at distance d(m): a scramble so model order is not distance order.
    let dist = [7.0, 2.0, 11.0, 5.0, 1.0, 9.0, 12.0, 3.0, 8.0, 4.0, 10.0, 6.0];
    // The five nearest by hand: distances 1, 2, 3, 4, 5 are models 4, 1, 7, 9, 3.
    let want_models = vec![1usize, 3, 4, 7, 9];
    let base: Vec<usize> = (0..12).collect();
    let mut arrivals: Vec<Vec<usize>> = vec![base.clone(), base.iter().rev().copied().collect()];
    for k in [1, 5, 11] {
        arrivals.push(base.iter().cycle().skip(k).take(12).copied().collect());
    }
    arrivals.push(base.iter().step_by(2).chain(base.iter().skip(1).step_by(2)).copied().collect());
    let (mut near, mut out) = (Vec::new(), Vec::new());
    for arrival in arrivals {
        let list: Vec<Cand> = arrival.iter().map(|&m| ((m, 0, false), dist[m])).collect();
        let kept: Vec<usize> = order(&list, 5, &mut near, &mut out).iter().map(|&i| list[i as usize].0.0).collect();
        assert_eq!(kept, want_models, "arrival {arrival:?}");
    }
}

/// **An exact distance tie on the cap's edge keeps the earlier candidate.** Distances
/// 1, 3, 3, 3, 5 (in arrival order), all one key: cap 2 keeps candidates 0 and 1 (the first of
/// the three at 3), cap 3 keeps 0, 1, 2, cap 4 keeps 0..=3; the farthest (4) is never kept
/// under 5. Rejects a select that leaves whichever tied candidate it happened to leave.
#[test]
fn a_distance_tie_on_the_caps_edge_keeps_the_earlier_candidate() {
    let list: Vec<Cand> = [1.0, 3.0, 3.0, 3.0, 5.0].iter().map(|&d| ((0, 0, false), d)).collect();
    let (mut near, mut out) = (Vec::new(), Vec::new());
    assert_eq!(order(&list, 2, &mut near, &mut out), [0, 1]);
    assert_eq!(order(&list, 3, &mut near, &mut out), [0, 1, 2]);
    assert_eq!(order(&list, 4, &mut near, &mut out), [0, 1, 2, 3]);
    // The tie at the far end of the list: the nearest candidate arrives last.
    let late: Vec<Cand> = [3.0, 3.0, 3.0, 1.0].iter().map(|&d| ((0, 0, false), d)).collect();
    assert_eq!(order(&late, 2, &mut near, &mut out), [0, 3], "the nearest (3) and the first at 3 (0), by arrival");
}

/// **Cap 0 keeps nothing; a cap at or above the count keeps every candidate**, by key tuple
/// (model, then level, then layer B last), equal keys in arrival order. Worked by hand.
#[test]
fn cap_zero_keeps_nothing_and_a_cap_at_or_over_the_count_keeps_all_by_key() {
    // Arrival: 0 (1,0,true) 1 (0,2,false) 2 (1,0,false) 3 (0,2,false) 4 (0,0,true) 5 (1,0,true)
    let list: Vec<Cand> = vec![
        ((1, 0, true), 4.0),
        ((0, 2, false), 9.0),
        ((1, 0, false), 1.0),
        ((0, 2, false), 2.0),
        ((0, 0, true), 7.0),
        ((1, 0, true), 3.0),
    ];
    // By key: (0,0,true)=4; (0,2,false)=1,3; (1,0,false)=2; (1,0,true)=0,5.
    let all = [4, 1, 3, 2, 0, 5];
    let (mut near, mut out) = (Vec::new(), Vec::new());
    assert!(order(&list, 0, &mut near, &mut out).is_empty(), "cap 0");
    for cap in [6, 7, 1 << 19] {
        assert_eq!(order(&list, cap, &mut near, &mut out), all, "cap {cap}");
    }
    // Cap 3 keeps distances 1, 2, 3 (candidates 2, 3, 5), by key.
    assert_eq!(order(&list, 3, &mut near, &mut out), [3, 2, 5]);
    assert!(order(&[], 4, &mut near, &mut out).is_empty(), "no candidates");
}

/// **The order equals the plain rule on varied lists**, scratch reused between calls (a dirty
/// scratch from a longer list must not leak in). 400 lists from a fixed LCG: up to 40
/// candidates, distances from five values (ties everywhere), keys from 3 models x 3 levels x
/// layer B, caps from 0 to past the count. The seed and case are in each message.
#[test]
fn the_order_matches_the_plain_rule_on_varied_lists() {
    const SEED: u64 = 0x5EED_F1E0;
    let mut s = SEED;
    let mut next = |n: u64| {
        s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (s >> 33) % n
    };
    let (mut near, mut out) = (Vec::new(), Vec::new());
    for case in 0..400 {
        let n = next(41) as usize;
        let list: Vec<Cand> = (0..n)
            .map(|_| {
                let key = (next(3) as usize, next(3) as u8, next(2) == 1);
                (key, [0.0, 0.5, 2.25, 2.25, 81.0][next(5) as usize])
            })
            .collect();
        let cap = next(n as u64 + 4) as usize;
        assert_eq!(order(&list, cap, &mut near, &mut out), reference(&list, cap), "seed {SEED:#x} case {case}: cap {cap}, {list:?}");
    }
}
