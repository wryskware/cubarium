//! BONDS-PACK-T, the independent pass over "a Veilhound pack is everyone tied together as
//! packmates, however many mated pairs it holds" (Wrysk, 2026-12-05), through
//! [`crate::social::read_out`] with hand-built bond tables and no layer.
//!
//! Every expectation is worked by hand from the owner's statement: a tie counts only when both
//! bodies hold it at packmate level (`group_level`); a mated pair is never split; one body
//! never fuses two packs; two pair-sets tied through two different bodies on each side are one
//! pack; pups are attached, never grown. Knobs are set here (group level 0.625, twelve slots), and
//! every tie is written and read at the same tick so no fade enters. Packs are compared as
//! (pairs, grown, dependants) sets, so the label convention is not pinned. Every read-out is
//! taken over several body orders and must not change (requirement 6).

use crate::Social;
use crate::bonds::{BondKind, Bonds, Rules};
use crate::social::{ReadOut, Seat, read_out};

const NOW: u64 = 0;
/// Packmate level for these tests.
const LEVEL: f64 = 0.625;
/// A tie at packmate level.
const TIED: f64 = 0.8;
/// A tie that is real but under packmate level.
const WEAK: f64 = 0.5;
/// A pup's care ties hold until long after `NOW`.
const CARE_UNTIL: u64 = 1_000_000;

fn rules() -> Rules {
    Rules {
        social: Social {
            bond_slots: 12,
            familiar_level: 0.375,
            group_level: LEVEL,
            bond_drop: 0.0625,
            pair_level: 0.6875,
            half_fade_days: 3.0,
            ..Social::VEILHOUND
        },
        day_s: 100.0,
    }
}

/// One body: id, dependent, recorded mother, table.
struct Body {
    id: u64,
    dependent: bool,
    mother: Option<u64>,
    bonds: Bonds,
}

#[derive(Default)]
struct World {
    bodies: Vec<Body>,
}

impl World {
    fn grown(ids: &[u64]) -> World {
        let mut w = World::default();
        for &id in ids {
            w.bodies.push(Body { id, dependent: false, mother: None, bonds: Bonds::default() });
        }
        w
    }

    fn body(&mut self, id: u64) -> &mut Body {
        self.bodies.iter_mut().find(|b| b.id == id).unwrap_or_else(|| panic!("no body {id}"))
    }

    /// `holder` holds `peer` as `kind` at `s` (one side only).
    fn hold(&mut self, holder: u64, peer: u64, kind: BondKind, s: f64, care_until: u64) {
        let r = rules();
        assert!(self.body(holder).bonds.note(peer, kind, s, NOW, &r, care_until), "{holder} holds {peer}");
    }

    /// A mated pair, tied both ways at `TIED` or more.
    fn mate(&mut self, a: u64, b: u64) {
        self.hold(a, b, BondKind::Mate, 0.9, 0);
        self.hold(b, a, BondKind::Mate, 0.9, 0);
    }

    /// A two-sided companion tie at `s`.
    fn tie(&mut self, a: u64, b: u64, s: f64) {
        self.hold(a, b, BondKind::Companion, s, 0);
        self.hold(b, a, BondKind::Companion, s, 0);
    }

    /// Every two of `ids` tied both ways at `TIED` (kinds already written are kept).
    fn all_tied(&mut self, ids: &[u64]) {
        for (k, &a) in ids.iter().enumerate() {
            for &b in &ids[k + 1..] {
                self.tie(a, b, TIED);
            }
        }
    }

    /// A dependent pup `id` of `mother`, care ties both ways.
    fn pup(&mut self, id: u64, mother: u64) {
        self.bodies.push(Body { id, dependent: true, mother: Some(mother), bonds: Bonds::default() });
        self.hold(id, mother, BondKind::Parent, 1.0, CARE_UNTIL);
        self.hold(mother, id, BondKind::Young, 1.0, CARE_UNTIL);
    }

    fn seats(&self, order: &[usize]) -> Vec<Seat<'_>> {
        order
            .iter()
            .map(|&i| {
                let b = &self.bodies[i];
                Seat { id: b.id, dependent: b.dependent, mother: b.mother, bonds: Some(&b.bonds), rules: rules() }
            })
            .collect()
    }

    /// The read-out, checked to be the same over several body orders (requirement 6) and to
    /// keep the structural laws (`laws`).
    fn read(&self) -> ReadOut {
        let n = self.bodies.len();
        let mut orders: Vec<Vec<usize>> = vec![(0..n).collect(), (0..n).rev().collect()];
        for k in [1, n / 2, n.saturating_sub(1)] {
            orders.push((0..n).map(|i| (i + k) % n.max(1)).collect());
        }
        // Fixed pseudo-random shuffles (Fisher-Yates over a small LCG), seeds named here.
        for seed in [7u64, 1234, 99_991] {
            let mut o: Vec<usize> = (0..n).collect();
            let mut x = seed;
            for i in (1..n).rev() {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                o.swap(i, ((x >> 33) as usize) % (i + 1));
            }
            orders.push(o);
        }
        let first = read_out(&self.seats(&orders[0]), NOW);
        for o in &orders[1..] {
            assert_eq!(read_out(&self.seats(o), NOW), first, "body order {o:?} changes the read-out");
        }
        laws(self, &first);
        first
    }
}

/// The structural laws every read-out keeps: no body in two packs; each pair's two bodies both
/// grown in its pack and nowhere else; dependants never grown; the total pair count the sum.
fn laws(w: &World, out: &ReadOut) {
    let mut seen = std::collections::BTreeSet::new();
    for g in &out.groups {
        for id in g.grown.iter().chain(&g.dependants) {
            assert!(seen.insert(*id), "body {id} in two packs: {out:?}");
        }
        for &(a, b) in &g.pairs {
            assert!(g.grown.contains(&a) && g.grown.contains(&b), "pair ({a}, {b}) split: {out:?}");
        }
        for d in &g.dependants {
            assert!(w.bodies.iter().any(|b| b.id == *d && b.dependent), "{d} is not dependent: {out:?}");
        }
        for id in &g.grown {
            assert!(w.bodies.iter().any(|b| b.id == *id && !b.dependent), "pup {id} counted grown: {out:?}");
        }
    }
    assert_eq!(out.pairs(), out.groups.iter().map(|g| g.pairs.len()).sum::<usize>());
}

type Pack = (Vec<(u64, u64)>, Vec<u64>, Vec<u64>);

/// The packs as (pairs lower id first, grown, dependants), each sorted, the list sorted.
fn packs(out: &ReadOut) -> Vec<Pack> {
    let mut v: Vec<Pack> = out
        .groups
        .iter()
        .map(|g| {
            let mut pairs: Vec<(u64, u64)> = g.pairs.iter().map(|&(a, b)| (a.min(b), a.max(b))).collect();
            pairs.sort_unstable();
            let mut grown = g.grown.clone();
            grown.sort_unstable();
            let mut deps = g.dependants.clone();
            deps.sort_unstable();
            (pairs, grown, deps)
        })
        .collect();
    v.sort();
    v
}

fn pack(pairs: &[(u64, u64)], grown: &[u64], deps: &[u64]) -> Pack {
    (pairs.to_vec(), grown.to_vec(), deps.to_vec())
}

// ------------------------------------------------------------------- 1, 2. one pack, two packs

#[test]
fn a_family_whose_grown_young_paired_at_home_is_one_pack_of_two_pairs() {
    // Parents 1-2; their grown young 3 and 4 paired with each other; all four tied.
    let mut w = World::grown(&[1, 2, 3, 4]);
    w.mate(1, 2);
    w.mate(3, 4);
    w.all_tied(&[1, 2, 3, 4]);
    let out = w.read();
    assert_eq!(packs(&out), vec![pack(&[(1, 2), (3, 4)], &[1, 2, 3, 4], &[])], "{out:?}");
    assert_eq!(out.pairs(), 2);
    assert!(out.loners.is_empty() && out.strays.is_empty(), "{out:?}");
}

#[test]
fn two_families_tied_only_under_packmate_level_are_two_packs() {
    // Two families of four as above; between them real ties, but under packmate level.
    let mut w = World::grown(&[1, 2, 3, 4, 5, 6, 7, 8]);
    for f in [[1, 2, 3, 4], [5, 6, 7, 8]] {
        w.mate(f[0], f[1]);
        w.mate(f[2], f[3]);
        w.all_tied(&f);
    }
    w.tie(1, 5, WEAK);
    w.tie(2, 6, WEAK);
    w.tie(3, 7, WEAK);
    w.tie(4, 8, WEAK);
    let out = w.read();
    assert_eq!(
        packs(&out),
        vec![pack(&[(1, 2), (3, 4)], &[1, 2, 3, 4], &[]), pack(&[(5, 6), (7, 8)], &[5, 6, 7, 8], &[])],
        "{out:?}"
    );
    assert_eq!(out.pairs(), 4);
}

// ------------------------------------------------------------------------ 3. one-sided ties

#[test]
fn one_sided_ties_join_nothing_even_through_two_bodies_on_each_side() {
    // Pairs 1-2 and 3-4. 1 holds 3 and 2 holds 4 at full packmate strength, but 3 and 4 hold
    // nothing of them: were these ties two-sided, requirement 5 would make one pack.
    let mut w = World::grown(&[1, 2, 3, 4, 5]);
    w.mate(1, 2);
    w.mate(3, 4);
    w.hold(1, 3, BondKind::Companion, 0.95, 0);
    w.hold(2, 4, BondKind::Companion, 0.95, 0);
    // And 3, 4 hold 1, 2 only weakly: the weaker side is what counts.
    w.hold(3, 1, BondKind::Companion, WEAK, 0);
    w.hold(4, 2, BondKind::Companion, WEAK, 0);
    // 5 holds 1 strongly, one-sided: it joins no pack.
    w.hold(5, 1, BondKind::Companion, 0.95, 0);
    let out = w.read();
    assert_eq!(
        packs(&out),
        vec![pack(&[(1, 2)], &[1, 2], &[]), pack(&[(3, 4)], &[3, 4], &[])],
        "{out:?}"
    );
    assert_eq!(out.loners, vec![5], "a one-sided tie makes no packmate");
}

#[test]
fn a_pair_whose_two_members_are_tied_into_different_packs_stays_whole() {
    // Pairs 1-2 and 3-4; pair 5-6 where 5 is tied to both of 1-2 and 6 to both of 3-4. Each of
    // 5 and 6 is one body tied across, so nothing fuses; the pair 5-6 is never split.
    let mut w = World::grown(&[1, 2, 3, 4, 5, 6]);
    w.mate(1, 2);
    w.mate(3, 4);
    w.mate(5, 6);
    for (a, b) in [(5, 1), (5, 2), (6, 3), (6, 4)] {
        w.tie(a, b, TIED);
    }
    let out = w.read();
    assert_eq!(
        packs(&out),
        vec![pack(&[(1, 2)], &[1, 2], &[]), pack(&[(3, 4)], &[3, 4], &[]), pack(&[(5, 6)], &[5, 6], &[])],
        "{out:?}"
    );
}

// --------------------------------------------------------------- 4. one body fuses nothing

#[test]
fn a_young_hound_settled_away_with_a_new_mate_gives_two_packs() {
    // Parents 1-2; their young 3, still tied to both, paired with 5, which is tied to neither.
    let mut w = World::grown(&[1, 2, 3, 5]);
    w.mate(1, 2);
    w.mate(3, 5);
    w.all_tied(&[1, 2, 3]);
    let out = w.read();
    assert_eq!(packs(&out), vec![pack(&[(1, 2)], &[1, 2], &[]), pack(&[(3, 5)], &[3, 5], &[])], "{out:?}");
    assert_eq!(out.pairs(), 2);
}

#[test]
fn an_unpaired_hound_tied_into_two_packs_joins_the_more_strongly_tied_and_both_remain() {
    // Pairs 1-2 and 3-4, untied to each other; 5 tied to both members of each pair, more
    // strongly to one pack (max and sum agree). Swapping the strengths swaps its pack, so a
    // rule that picks by label or order instead of strength fails one of the two.
    for (to_a, to_b, home) in [(0.7, 0.8, 3u64), (0.8, 0.7, 1u64)] {
        let mut w = World::grown(&[1, 2, 3, 4, 5]);
        w.mate(1, 2);
        w.mate(3, 4);
        w.tie(5, 1, to_a);
        w.tie(5, 2, to_a);
        w.tie(5, 3, to_b);
        w.tie(5, 4, to_b);
        let out = w.read();
        let (a, b): (&[u64], &[u64]) = if home == 1 { (&[1, 2, 5], &[3, 4]) } else { (&[1, 2], &[3, 4, 5]) };
        assert_eq!(
            packs(&out),
            vec![pack(&[(1, 2)], a, &[]), pack(&[(3, 4)], b, &[])],
            "5 tied {to_a} to 1-2 and {to_b} to 3-4: {out:?}"
        );
    }
}

// -------------------------------------------------------------- 5. two bodies on each side

#[test]
fn pair_sets_tied_through_two_bodies_on_each_side_are_one_pack_and_through_one_body_are_not() {
    // Pairs 1-2 and 3-4. Cross ties named by the case.
    let case = |cross: &[(u64, u64)]| {
        let mut w = World::grown(&[1, 2, 3, 4]);
        w.mate(1, 2);
        w.mate(3, 4);
        for &(a, b) in cross {
            w.tie(a, b, TIED);
        }
        packs(&w.read())
    };
    let one = vec![pack(&[(1, 2), (3, 4)], &[1, 2, 3, 4], &[])];
    let two = vec![pack(&[(1, 2)], &[1, 2], &[]), pack(&[(3, 4)], &[3, 4], &[])];
    assert_eq!(case(&[(1, 3), (2, 4)]), one, "1-3 and 2-4: two bodies each side");
    assert_eq!(case(&[(1, 4), (2, 3)]), one, "1-4 and 2-3: two bodies each side");
    assert_eq!(case(&[(1, 3), (1, 4)]), two, "every tie held by 1");
    assert_eq!(case(&[(1, 3), (2, 3)]), two, "every tie held by 3");
    assert_eq!(case(&[(1, 3)]), two, "a single tie");
}

#[test]
fn pair_sets_join_to_the_fixed_point_whatever_the_order() {
    // Pairs A 1-2, B 3-4, C 5-6, D 7-8. A-B tied through 1-3 and 2-4, B-C through 3-5 and
    // 4-6: one pack of three pairs. D holds one tie into A (7-1) and one into C (8-5): one body
    // each side against A or C alone, but two different bodies on each side against the pack
    // A-B-C, so D belongs too. A, C hold no tie between them.
    let mut w = World::grown(&[1, 2, 3, 4, 5, 6, 7, 8]);
    for (a, b) in [(1, 2), (3, 4), (5, 6), (7, 8)] {
        w.mate(a, b);
    }
    for (a, b) in [(1, 3), (2, 4), (3, 5), (4, 6), (7, 1), (8, 5)] {
        w.tie(a, b, TIED);
    }
    let out = w.read();
    assert_eq!(
        packs(&out),
        vec![pack(&[(1, 2), (3, 4), (5, 6), (7, 8)], &[1, 2, 3, 4, 5, 6, 7, 8], &[])],
        "{out:?}"
    );
}

// ------------------------------------------------------------------------- 7. dependants

#[test]
fn pups_attach_to_a_pack_are_never_grown_and_the_pair_count_sums_over_packs() {
    // Family 1-2 with grown young paired 3-4, all four tied; pups 9, 10 of mother 1. A second
    // pack 5-6 with pup 11 of mother 6. Pup 9 is also tied both ways at packmate strength to 5
    // and 6, and pup 10 to 9: a pup's ties neither make it grown nor fuse packs.
    let mut w = World::grown(&[1, 2, 3, 4, 5, 6]);
    w.mate(1, 2);
    w.mate(3, 4);
    w.all_tied(&[1, 2, 3, 4]);
    w.mate(5, 6);
    w.pup(9, 1);
    w.pup(10, 1);
    w.pup(11, 6);
    w.tie(9, 5, 0.9);
    w.tie(9, 6, 0.9);
    w.tie(9, 10, 0.9);
    let out = w.read();
    assert_eq!(
        packs(&out),
        vec![pack(&[(1, 2), (3, 4)], &[1, 2, 3, 4], &[9, 10]), pack(&[(5, 6)], &[5, 6], &[11])],
        "{out:?}"
    );
    assert_eq!(out.pairs(), 3, "two pairs in one pack plus one in the other");
    assert!(out.loners.is_empty() && out.strays.is_empty(), "{out:?}");
}
