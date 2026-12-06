//! **Social read-outs** (BONDS stage 1, the bond plan of 2026-12-04 §2 "Read-out"; BONDS-ODOUR,
//! Wrysk 2026-12-06: "the pack read-out groups by shared odour; breeding pairs still come from
//! the mate memory"): who is a dependent young, and which packs the hounds' odours make.
//! Nothing here is stored and no rule reads it: the packs are built on demand from a frozen
//! snapshot of the bodies, their odours and their mate and care slots, for the census and the
//! inspector.
//!
//! **The read-out** ([`groups`]), over the bodies of lineages with a social table. Two bodies
//! *share the odour* when their pack odours overlap at `odour_match` or above (the higher of
//! their two lineages' lines; [`crate::odour`]), the same test the rules read. A pack is
//! everyone sharing the pack odour, however many pairs it holds (Wrysk, 2026-12-05); a mated
//! pair founds no pack by itself:
//! 1. **The mated pairs**: two grown bodies that each name the other as mate (the mate memory)
//!    and share the odour.
//! 2. **The pairs join up**: two sets of pairs are one pack when the odour matches between them
//!    are not all held by one body (put otherwise: two of those matches share no body). Merged
//!    to a fixed point, which is the same whatever order the merging takes. So a family whose
//!    grown young have paired at home stays one pack, while one body whose blended odour
//!    reaches across fuses nothing.
//! 3. **Every other grown body** joins the pack holding its best odour match with a paired
//!    member, the lower label winning a tie. So one helper matching two packs joins one and
//!    cannot fuse them.
//! 4. **The grown left over** group one hop from the best connected: the one with the most
//!    matches among them (the lower id on a tie) and those it matches make a pairless pack, and
//!    so on while any match is left.
//! 5. **A dependent** joins its carer's pack: the strongest of its care ties whose holder is
//!    in a pack, else its mother's pack.
//! 6. The grown in no pack are loners; a dependent whose carers are in none is a stray.
//!
//! A pack's label is the lowest id among its paired members, or for a pairless pack its
//! lowest id.

use rustc_hash::FxHashMap;

use crate::bonds::{BondKind, Bonds, Rules};
use crate::odour::Odour;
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
/// its pack odour, its bond table and its lineage's rules.
#[derive(Clone, Copy, Debug)]
pub struct Seat<'a> {
    pub id: u64,
    pub dependent: bool,
    pub mother: Option<u64>,
    pub odour: Option<&'a Odour>,
    pub bonds: Option<&'a Bonds>,
    pub rules: Rules,
}

/// **The packs of `fauna`** at its tick (module note). O(bodies² × keys²); for the census and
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
                odour: side.odour.get(&a.id),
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
    // `tie`: the odour overlap of two seats; `tied`: they share the pack odour.
    let tie = |a: usize, b: usize| match (seats[a].odour, seats[b].odour) {
        (Some(x), Some(y)) => x.overlap(y),
        _ => 0.0,
    };
    let level = |a: usize, b: usize| seats[a].rules.social.odour_match.max(seats[b].rules.social.odour_match);
    let tied = |a: usize, b: usize| a != b && tie(a, b) > 0.0 && tie(a, b) >= level(a, b);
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

    // 2. The pairs join up: sets of pairs merge while the odour matches between two of them
    // are not all held by one body, to the fixed point.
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

    // 3. The other grown join the pack holding their best odour match with a paired member.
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
        Rules { social: Social { odour_match: 0.6, ..Social::VEILHOUND }, day_s: 720.0 }
    }

    /// Bodies `(id, odour)`, with each `(a, b)` mates both ways.
    struct World {
        odours: FxHashMap<u64, Odour>,
        bonds: FxHashMap<u64, Bonds>,
    }

    fn world(odours: &[(u64, Odour)], mates: &[(u64, u64)], care: &[(u64, u64)]) -> World {
        let r = rules();
        let mut bonds: FxHashMap<u64, Bonds> = odours.iter().map(|&(id, _)| (id, Bonds::default())).collect();
        for &(a, b) in mates {
            bonds.get_mut(&a).unwrap().note(b, BondKind::Mate, 1.0, 0, &r, 0);
            bonds.get_mut(&b).unwrap().note(a, BondKind::Mate, 1.0, 0, &r, 0);
        }
        // (young, carer): care ties.
        for &(y, c) in care {
            bonds.get_mut(&y).unwrap().note(c, BondKind::Parent, 1.0, 0, &r, 1_000_000);
            bonds.get_mut(&c).unwrap().note(y, BondKind::Young, 1.0, 0, &r, 1_000_000);
        }
        World { odours: odours.iter().copied().collect(), bonds }
    }

    fn seats<'a>(w: &'a World, dependants: &[u64]) -> Vec<Seat<'a>> {
        let mut ids: Vec<u64> = w.odours.keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter()
            .map(|id| Seat { id, dependent: dependants.contains(&id), mother: None, odour: w.odours.get(&id), bonds: w.bonds.get(&id), rules: rules() })
            .collect()
    }

    /// The read-out in id order and reversed, checked equal; the id-order one.
    fn both_ways(w: &World, dependants: &[u64]) -> ReadOut {
        let forward = seats(w, dependants);
        let mut back = forward.clone();
        back.reverse();
        let out = read_out(&forward, 0);
        assert_eq!(read_out(&back, 0), out, "the read-out does not depend on body order");
        out
    }

    const A: u64 = 100;
    const B: u64 = 200;

    #[test]
    fn packs_are_read_by_shared_odour_with_pairs_from_the_mate_memory() {
        let (a, b) = (Odour::of_key(A), Odour::of_key(B));
        // Pack A: pair 1-2, helper 3 (no slot for anyone), pup 9 of 1. Pack B: pair 5-6. 4
        // carries a third key: a loner; so is 8, a blend under the line with both.
        let w = world(
            &[(1, a), (2, a), (3, a), (9, a), (5, b), (6, b), (4, Odour::of_key(300)), (8, Odour::from_weights([(A, 0.55), (B, 0.45)]))],
            &[(1, 2), (5, 6)],
            &[(9, 1)],
        );
        let out = both_ways(&w, &[9]);
        assert_eq!(out.groups.len(), 2, "{out:?}");
        assert_eq!(out.groups[0], Group { label: 1, pairs: vec![(1, 2)], grown: vec![1, 2, 3], dependants: vec![9] });
        assert_eq!(out.groups[1], Group { label: 5, pairs: vec![(5, 6)], grown: vec![5, 6], dependants: vec![] });
        assert_eq!(out.loners, vec![4, 8], "a third key, and a blend under the line with both packs");
    }

    #[test]
    fn mates_that_do_not_share_the_odour_are_no_pair_and_grown_without_a_pair_group_by_odour() {
        let (a, b) = (Odour::of_key(A), Odour::of_key(B));
        // 1 and 2 named each other mates but smell of A and B; 3 and 4 share A, 5 shares B.
        let w = world(&[(1, a), (2, b), (3, a), (4, a), (5, b)], &[(1, 2)], &[]);
        let out = both_ways(&w, &[]);
        assert_eq!(out.pairs(), 0, "{out:?}");
        let grown: Vec<Vec<u64>> = out.groups.iter().map(|g| g.grown.clone()).collect();
        assert_eq!(grown, vec![vec![1, 3, 4], vec![2, 5]]);
    }

    #[test]
    fn a_family_whose_young_paired_at_home_is_one_pack_of_two_pairs() {
        let a = Odour::of_key(A);
        let w = world(&[(1, a), (2, a), (3, a), (4, a)], &[(1, 2), (3, 4)], &[]);
        let out = both_ways(&w, &[]);
        assert_eq!(out.groups, vec![Group { label: 1, pairs: vec![(1, 2), (3, 4)], grown: vec![1, 2, 3, 4], dependants: vec![] }]);
    }
}
