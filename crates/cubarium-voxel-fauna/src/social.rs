//! **Social read-outs** (BONDS stage 1, the bond plan of 2026-12-04 §2 "Read-out"): who is a
//! dependent young, and which packs the bonds make. Nothing here is stored and no rule reads
//! it: the packs are built on demand from a frozen snapshot of the bodies and their bond
//! tables, for the census and the inspector.
//!
//! **The read-out** ([`groups`]), over the bodies of lineages with a social table. Two bodies
//! are *tied* when the weaker side of their two-sided tie is at `group_level` or above (the
//! higher of their two lineages' levels). A pack is everyone tied together as packmates,
//! however many pairs it holds (Wrysk, 2026-12-05); a mated pair founds no pack by itself:
//! 1. **The mated pairs**: two grown bodies that each name the other as mate and are tied.
//! 2. **The pairs join up**: two sets of pairs are one pack when the ties between them are not
//!    all held by one body (put otherwise: two of those ties share no body). Merged to a fixed
//!    point, which is the same whatever order the merging takes (the test only gains ties as
//!    sets grow). So a family whose grown young have paired at home stays one pack, while one
//!    body tied across (a disperser settled with a new mate it brought, still tied to its
//!    parents; one hound tied into two packs) fuses nothing.
//! 3. **Every other grown body** joins the pack holding its strongest tie to a paired member,
//!    the lower label winning a tie. So one helper with friends in two packs joins one and
//!    cannot fuse them.
//! 4. **The grown left over** group one hop from the best connected: the one with the most
//!    ties among them (the lower id on a tie) and those it is tied to make a pairless pack,
//!    and so on while any such tie is left.
//! 5. **A dependent** joins its carer's pack: the strongest of its care ties whose holder is
//!    in a pack, else its mother's pack.
//! 6. The grown in no pack are loners; a dependent whose carers are in none is a stray.
//!
//! A pack's label is the lowest id among its paired members, or for a pairless pack its
//! lowest id.

use rustc_hash::FxHashMap;

use crate::bonds::{BondKind, Bonds, Rules};
use crate::{Animal, DT, FaunaConfig};

/// **Whether body `a` is a dependent young**: it has a real mother (not a founding one) and is
/// younger than its lineage's `pack.independence_age_s`. A lineage with no pack table has none.
pub fn dependent(config: &FaunaConfig, a: &Animal) -> bool {
    let Some(f) = a.founder else { return false };
    let Some(pack) = config.founder(f).pack else { return false };
    a.mother.is_some_and(|m| !crate::is_founding_mother(m)) && (a.age_ticks as f64 * DT) < pack.independence_age_s
}

/// **The tick dependent young `a` stops being dependent**, seen at tick `now` (a care tie's
/// `care_until`, [`crate::bonds::Bond`]); 0 when it is not dependent.
pub fn care_until(config: &FaunaConfig, a: &Animal, now: u64) -> u64 {
    if !dependent(config, a) {
        return 0;
    }
    let Some(pack) = a.founder.and_then(|f| config.founder(f).pack) else { return 0 };
    let left_s = (pack.independence_age_s - a.age_ticks as f64 * DT).max(0.0);
    now.saturating_add((left_s / DT).ceil() as u64)
}

/// **One pack as the read-out finds it** (module note).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    /// The lowest id among its paired members, or for a pairless group its lowest id.
    pub label: u64,
    /// Its mated pairs, each lower id first, in order; empty for a pairless group.
    pub pairs: Vec<(u64, u64)>,
    /// Its grown members in id order, the pair included.
    pub grown: Vec<u64>,
    /// Its dependent young in id order.
    pub dependants: Vec<u64>,
}

/// **The read-out** (module note): the packs in label order, the loners and the strays.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReadOut {
    pub groups: Vec<Group>,
    /// Grown bodies in no group, id order.
    pub loners: Vec<u64>,
    /// Dependants whose carers are in no group, id order.
    pub strays: Vec<u64>,
}

impl ReadOut {
    /// The label of the group holding `id`.
    pub fn group_of(&self, id: u64) -> Option<u64> {
        self.groups.iter().find(|g| g.grown.contains(&id) || g.dependants.contains(&id)).map(|g| g.label)
    }

    /// The mated pairs in all the groups.
    pub fn pairs(&self) -> usize {
        self.groups.iter().map(|g| g.pairs.len()).sum()
    }
}

/// **One body as the read-out sees it**: its id, whether it is dependent, its recorded mother,
/// its bond table and its lineage's rules.
#[derive(Clone, Copy, Debug)]
pub struct Seat<'a> {
    pub id: u64,
    pub dependent: bool,
    pub mother: Option<u64>,
    pub bonds: Option<&'a Bonds>,
    pub rules: Rules,
}

/// **The packs of `fauna`** at its tick (module note). O(bodies × slots²); for the census and
/// the inspector, never per tick.
pub fn groups(fauna: &crate::Fauna) -> ReadOut {
    let config = fauna.config();
    let side = fauna.side();
    let seats: Vec<Seat<'_>> = fauna
        .animals()
        .iter()
        .filter_map(|a| {
            Some(Seat {
                id: a.id,
                dependent: dependent(config, a),
                mother: a.mother,
                bonds: side.bonds.get(&a.id),
                rules: Rules::of_body(config, a)?,
            })
        })
        .collect();
    read_out(&seats, fauna.tick)
}

/// The label of the group holding body `id` in `fauna` now ([`groups`]).
pub fn group_of(fauna: &crate::Fauna, id: u64) -> Option<u64> {
    groups(fauna).group_of(id)
}

/// **The read-out over `seats`** at tick `now` (module note); `seats` in any order.
pub fn read_out(seats: &[Seat<'_>], now: u64) -> ReadOut {
    let mut order: Vec<usize> = (0..seats.len()).collect();
    order.sort_unstable_by_key(|&i| seats[i].id);
    let at: FxHashMap<u64, usize> = order.iter().map(|&i| (seats[i].id, i)).collect();
    let one = |holder: usize, peer: u64| seats[holder].bonds.map_or(0.0, |t| t.strength(peer, now, &seats[holder].rules));
    let tie = |a: usize, b: usize| one(a, seats[b].id).min(one(b, seats[a].id));
    let level = |a: usize, b: usize| seats[a].rules.social.group_level.max(seats[b].rules.social.group_level);
    let tied = |a: usize, b: usize| a != b && tie(a, b) >= level(a, b);
    let mut out = ReadOut::default();
    // Group index of each seat.
    let mut placed: Vec<Option<usize>> = vec![None; seats.len()];

    // 1. The mated pairs, as seat indices lower id first, in id order.
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut paired = vec![false; seats.len()];
    for &i in &order {
        let s = &seats[i];
        if s.dependent || paired[i] {
            continue;
        }
        let Some(m) = s.bonds.and_then(|t| t.mate(now, &s.rules)) else { continue };
        let Some(&j) = at.get(&m) else { continue };
        if j == i || seats[j].dependent || paired[j] {
            continue;
        }
        let mutual = seats[j].bonds.and_then(|t| t.mate(now, &seats[j].rules)) == Some(s.id);
        if mutual && tied(i, j) {
            paired[i] = true;
            paired[j] = true;
            pairs.push(if s.id < m { (i, j) } else { (j, i) });
        }
    }

    // 2. The pairs join up: sets of pairs merge while the ties between two of them are not all
    // held by one body, to the fixed point.
    let mut sets: Vec<Vec<usize>> = pairs.iter().map(|&(a, b)| vec![a, b]).collect();
    let joined = |x: &[usize], y: &[usize]| {
        let cross: Vec<(usize, usize)> = x.iter().flat_map(|&a| y.iter().map(move |&b| (a, b))).filter(|&(a, b)| tied(a, b)).collect();
        let Some(&(a, b)) = cross.first() else { return false };
        !cross.iter().all(|&(c, _)| c == a) && !cross.iter().all(|&(_, d)| d == b)
    };
    'merge: loop {
        for x in 0..sets.len() {
            for y in x + 1..sets.len() {
                if joined(&sets[x], &sets[y]) {
                    let moved = sets.swap_remove(y);
                    sets[x].extend(moved);
                    continue 'merge;
                }
            }
        }
        break;
    }
    for set in &mut sets {
        set.sort_unstable_by_key(|&i| seats[i].id);
        let g = out.groups.len();
        let mut group = Group { label: seats[set[0]].id, ..Group::default() };
        for &i in set.iter() {
            placed[i] = Some(g);
            group.grown.push(seats[i].id);
        }
        group.pairs = pairs.iter().filter(|(a, _)| placed[*a] == Some(g)).map(|&(a, b)| (seats[a].id, seats[b].id)).collect();
        out.groups.push(group);
    }

    // 3. The other grown join the pack holding their strongest tie to a paired member.
    let packs = out.groups.len();
    let members: Vec<Vec<usize>> = (0..packs).map(|g| out.groups[g].grown.iter().map(|id| at[id]).collect()).collect();
    for &i in &order {
        if seats[i].dependent || placed[i].is_some() {
            continue;
        }
        let mut best: Option<(f64, u64, usize)> = None;
        for (g, m) in members.iter().enumerate() {
            let Some(t) = m.iter().filter(|&&j| tied(i, j)).map(|&j| tie(i, j)).max_by(f64::total_cmp) else { continue };
            let label = out.groups[g].label;
            if best.is_none_or(|(bt, bl, _)| t > bt || (t == bt && label < bl)) {
                best = Some((t, label, g));
            }
        }
        if let Some((_, _, g)) = best {
            placed[i] = Some(g);
            out.groups[g].grown.push(seats[i].id);
        }
    }

    // 4. The grown left over, one hop from the best connected.
    loop {
        let left: Vec<usize> = order.iter().copied().filter(|&i| !seats[i].dependent && placed[i].is_none()).collect();
        let edges = |i: usize| left.iter().filter(|&&j| tied(i, j)).count();
        let Some(hub) = left.iter().copied().filter(|&i| edges(i) > 0).max_by(|&a, &b| edges(a).cmp(&edges(b)).then(seats[b].id.cmp(&seats[a].id)))
        else {
            break;
        };
        let g = out.groups.len();
        let mut grown: Vec<u64> = vec![seats[hub].id];
        placed[hub] = Some(g);
        for &j in &left {
            if tied(hub, j) {
                placed[j] = Some(g);
                grown.push(seats[j].id);
            }
        }
        grown.sort_unstable();
        out.groups.push(Group { label: grown[0], pairs: Vec::new(), grown, dependants: Vec::new() });
    }

    // 5. The dependants join their carer's group.
    for &i in &order {
        let s = &seats[i];
        if !s.dependent {
            continue;
        }
        let carer = s.bonds.and_then(|t| {
            t.live(now, &s.rules)
                .filter(|b| b.kind == BondKind::Parent)
                .filter_map(|b| Some((b.read(now, &s.rules), b.peer, placed[*at.get(&b.peer)?]?)))
                .max_by(|x, y| x.0.total_cmp(&y.0).then(y.1.cmp(&x.1)))
                .map(|(_, _, g)| g)
        });
        let mother = || s.mother.and_then(|m| at.get(&m)).and_then(|&j| placed[j]);
        match carer.or_else(mother) {
            Some(g) => {
                placed[i] = Some(g);
                out.groups[g].dependants.push(s.id);
            }
            None => out.strays.push(s.id),
        }
    }

    // 6. The loners.
    out.loners = order.iter().copied().filter(|&i| !seats[i].dependent && placed[i].is_none()).map(|i| seats[i].id).collect();
    for g in &mut out.groups {
        g.grown.sort_unstable();
        g.dependants.sort_unstable();
    }
    out.groups.sort_by_key(|g| g.label);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Social;

    fn rules() -> Rules {
        Rules { social: Social::VEILHOUND, day_s: 720.0 }
    }

    /// Bond tables for `ids`, with each `(a, b, kind_a, kind_b, strength)` written both ways.
    fn tables(ids: &[u64], ties: &[(u64, u64, BondKind, BondKind, f64)]) -> FxHashMap<u64, Bonds> {
        let r = rules();
        let mut t: FxHashMap<u64, Bonds> = ids.iter().map(|&id| (id, Bonds::default())).collect();
        for &(a, b, ka, kb, s) in ties {
            t.get_mut(&a).unwrap().note(b, ka, s, 0, &r, 0);
            t.get_mut(&b).unwrap().note(a, kb, s, 0, &r, 0);
        }
        t
    }

    fn seats<'a>(t: &'a FxHashMap<u64, Bonds>, dependants: &[u64]) -> Vec<Seat<'a>> {
        let mut ids: Vec<u64> = t.keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter()
            .map(|id| Seat { id, dependent: dependants.contains(&id), mother: None, bonds: t.get(&id), rules: rules() })
            .collect()
    }

    #[test]
    fn two_pairs_and_a_helper_tied_to_both_make_two_packs_and_a_loner_stays_out() {
        use BondKind::*;
        // Pairs 1-2 and 5-6; helper 3 is tied to 2 (0.9) and to 5 (0.7); 4 knows 3 a little.
        let t = tables(
            &[1, 2, 3, 4, 5, 6],
            &[
                (1, 2, Mate, Mate, 1.0),
                (5, 6, Mate, Mate, 1.0),
                (3, 2, Companion, Companion, 0.9),
                (3, 5, Companion, Companion, 0.7),
                (4, 3, Companion, Companion, 0.3),
            ],
        );
        let out = read_out(&seats(&t, &[]), 0);
        assert_eq!(out.groups.len(), 2, "{out:?}");
        assert_eq!(out.groups[0], Group { label: 1, pairs: vec![(1, 2)], grown: vec![1, 2, 3], dependants: vec![] });
        assert_eq!(out.groups[1], Group { label: 5, pairs: vec![(5, 6)], grown: vec![5, 6], dependants: vec![] });
        assert_eq!(out.loners, vec![4]);
        assert_eq!(out.pairs(), 2);
    }

    #[test]
    fn a_one_sided_tie_is_no_edge_and_dependants_follow_their_carer() {
        use BondKind::*;
        let r = rules();
        let mut t = tables(&[1, 2, 3, 9], &[(1, 2, Mate, Mate, 1.0), (9, 1, Parent, Young, 1.0)]);
        // 3 holds 1 strongly; 1 never noticed 3.
        t.get_mut(&3).unwrap().note(1, Companion, 1.0, 0, &r, 0);
        let out = read_out(&seats(&t, &[9]), 0);
        assert_eq!(out.groups.len(), 1);
        assert_eq!(out.groups[0].grown, vec![1, 2]);
        assert_eq!(out.groups[0].dependants, vec![9]);
        assert_eq!(out.loners, vec![3]);
        assert_eq!(out.group_of(9), Some(1));
    }

    #[test]
    fn grown_without_a_pair_group_round_the_best_connected() {
        use BondKind::*;
        // 10 is tied to 11, 12 and 13; 13 also to 14 (two hops from 10).
        let t = tables(
            &[10, 11, 12, 13, 14],
            &[
                (10, 11, Companion, Companion, 0.8),
                (10, 12, Companion, Companion, 0.8),
                (10, 13, Companion, Companion, 0.8),
                (13, 14, Companion, Companion, 0.8),
            ],
        );
        let out = read_out(&seats(&t, &[]), 0);
        assert_eq!(out.groups[0], Group { label: 10, pairs: vec![], grown: vec![10, 11, 12, 13], dependants: vec![] });
        assert_eq!(out.loners, vec![14]);
    }

    /// The read-out of `t` in id order and reversed, checked equal; the id-order one.
    fn both_ways(t: &FxHashMap<u64, Bonds>, dependants: &[u64]) -> ReadOut {
        let forward = seats(t, dependants);
        let mut back = forward.clone();
        back.reverse();
        let out = read_out(&forward, 0);
        assert_eq!(read_out(&back, 0), out, "the read-out does not depend on body order");
        out
    }

    #[test]
    fn a_family_whose_helpers_paired_at_home_is_one_pack_of_two_pairs() {
        use BondKind::*;
        // Parents 1-2; their grown young 3-4 have paired; all four tied; 9 is a pup of 1.
        let t = tables(
            &[1, 2, 3, 4, 9],
            &[
                (1, 2, Mate, Mate, 0.8),
                (3, 4, Mate, Mate, 0.8),
                (3, 1, Parent, Young, 0.8),
                (3, 2, Parent, Young, 0.8),
                (4, 1, Parent, Young, 0.8),
                (4, 2, Parent, Young, 0.8),
                (9, 1, Parent, Young, 0.9),
            ],
        );
        let out = both_ways(&t, &[9]);
        assert_eq!(out.groups, vec![Group { label: 1, pairs: vec![(1, 2), (3, 4)], grown: vec![1, 2, 3, 4], dependants: vec![9] }]);
        assert_eq!(out.pairs(), 2);
    }

    #[test]
    fn a_disperser_with_a_new_mate_still_tied_to_its_parents_is_its_own_pack() {
        use BondKind::*;
        // Parents 1-2 with helper 5 at home; their young 3 settled with 7, who knows none of
        // them; 3 still holds both parents and, more weakly, its sibling.
        let t = tables(
            &[1, 2, 3, 5, 7],
            &[
                (1, 2, Mate, Mate, 0.8),
                (3, 7, Mate, Mate, 0.8),
                (3, 1, Parent, Young, 0.9),
                (3, 2, Parent, Young, 0.9),
                (3, 5, Companion, Companion, 0.6),
                (5, 1, Parent, Young, 0.8),
                (5, 2, Parent, Young, 0.8),
            ],
        );
        let out = both_ways(&t, &[]);
        assert_eq!(
            out.groups,
            vec![
                Group { label: 1, pairs: vec![(1, 2)], grown: vec![1, 2, 5], dependants: vec![] },
                Group { label: 3, pairs: vec![(3, 7)], grown: vec![3, 7], dependants: vec![] },
            ]
        );
    }

    #[test]
    fn one_hound_tied_into_two_packs_fuses_neither_alone_or_paired() {
        use BondKind::*;
        // Packs 1-2 and 5-6, untied to each other; 3 is tied to all four.
        let base = [
            (1, 2, Mate, Mate, 0.8),
            (5, 6, Mate, Mate, 0.8),
            (3, 1, Companion, Companion, 0.7),
            (3, 2, Companion, Companion, 0.7),
            (3, 5, Companion, Companion, 0.9),
            (3, 6, Companion, Companion, 0.9),
        ];
        let out = both_ways(&tables(&[1, 2, 3, 5, 6], &base), &[]);
        assert_eq!(out.groups.len(), 2, "{out:?}");
        assert_eq!(out.groups[0].grown, vec![1, 2]);
        assert_eq!(out.groups[1].grown, vec![3, 5, 6], "it joins its stronger ties");
        // 3 paired with 8, who knows nobody else: three packs.
        let mut ties = base.to_vec();
        ties.push((3, 8, Mate, Mate, 0.8));
        let out = both_ways(&tables(&[1, 2, 3, 5, 6, 8], &ties), &[]);
        let grown: Vec<Vec<u64>> = out.groups.iter().map(|g| g.grown.clone()).collect();
        assert_eq!(grown, vec![vec![1, 2], vec![3, 8], vec![5, 6]]);
    }

    #[test]
    fn pairs_tied_through_two_bodies_join_and_chain() {
        use BondKind::*;
        // Pairs 1-2, 3-4, 5-6: 3 tied to 1 and 4 to 2; 5 tied to 3 and 6 to 4. No tie between
        // 1-2 and 5-6, yet each link is held by two bodies, so all three are one pack.
        let t = tables(
            &[1, 2, 3, 4, 5, 6],
            &[
                (1, 2, Mate, Mate, 0.8),
                (3, 4, Mate, Mate, 0.8),
                (5, 6, Mate, Mate, 0.8),
                (3, 1, Companion, Companion, 0.7),
                (4, 2, Companion, Companion, 0.7),
                (5, 3, Companion, Companion, 0.7),
                (6, 4, Companion, Companion, 0.7),
            ],
        );
        let out = both_ways(&t, &[]);
        assert_eq!(out.groups.len(), 1, "{out:?}");
        assert_eq!(out.groups[0].pairs, vec![(1, 2), (3, 4), (5, 6)]);
    }
}
