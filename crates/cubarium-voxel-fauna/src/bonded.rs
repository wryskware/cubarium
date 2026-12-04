//! **The bonded group's rules** (BONDS stage 1, the bond plan of 2026-12-04 §2; the owner's
//! "Bonded groups review" decisions in `design/direction.md`): what a body of a lineage with a
//! social table ([`crate::Social`], the Veilhound) does with its bonds, its den and its mate.
//! Nothing here stores a pack; every rule reads one body's own bonds, kin and den.
//!
//! - **Mate choice** ([`pair_up`], the serial upkeep, every `pair_check_s` per body): an
//!   unpaired grown body ranks the companions it knows at `pair_level` or above that are grown
//!   and unpaired: lowest relatedness, then strongest tie, then lowest id. A parent and its own
//!   young never pair (decision, 2026-12-04); a close relative (`kin_close_r` or above) is
//!   taken only once it has been an unpaired adult for `kin_patience_days`. When its first
//!   choice ranks it first too (read from the tick's state before any pairing), the pairing
//!   claim ([`crate::bonds::on_pair`]) writes both mate slots, in body order, so the first of
//!   two conflicting pairings wins whatever the thread count.
//! - **The den** ([`dens`], the serial upkeep): a body asleep within `rest_radius_m` of its
//!   mate (or, unpaired or dependent, of its strongest tie) while within `den_radius_m` of that
//!   partner's den adopts the partner's den. Sleeping within `rest_radius_m` of its own den
//!   keeps it; a den not slept at for `den_forget_days` is forgotten.
//! - **Conception** ([`pair_ready`]): only a carrier with a living mate met within
//!   `mate_recent_days`, sharing its den, the better fed of the two (the lower id on a tie),
//!   whose den holds no other gestation and no dependent young ([`brood_at`]).
//! - **Deaths** ([`forget_dead`]): the dead are forgotten by every survivor's table, so a
//!   widowed mate is free to pair again (decision 3); the litter already born keeps its
//!   carers' care ties by its own slots.
//! - **An orphan** ([`orphan`]): a dependent that has met no carer for `orphan_days`.

use cubarium_voxel::DT;
use cubarium_voxel_flora::Site;

use crate::Animal;
use crate::bonds::{BondKind, Rules};
use crate::kin::{Kin, relatedness};

/// Body `a`'s pedigree as recorded, or a founder's (related to no one) when none is.
fn kin_of(fauna: &crate::live::See<'_>, a: u64) -> Kin {
    fauna.side.kin().get(&a).copied().unwrap_or(Kin::founder(a))
}

/// Whether bodies `a` and `b` are parent and young by their pedigrees.
fn parent_and_young(a: u64, ka: &Kin, b: u64, kb: &Kin) -> bool {
    ka.parents.contains(&b) || kb.parents.contains(&a)
}

/// Seconds body `a` has been grown: its age past its lineage's independence (a founder's whole
/// age).
fn grown_s(fauna: &crate::live::See<'_>, a: &Animal) -> f64 {
    let age = a.age_ticks as f64 * DT;
    let founded = a.mother.is_none_or(crate::is_founding_mother);
    let indep = a.founder.and_then(|f| fauna.config.founder(f).pack).map_or(0.0, |p| p.independence_age_s);
    if founded { age } else { age - indep }
}

/// The live mate of body `id` at `now` that is still in the world, if any.
pub(crate) fn living_mate(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Option<u64> {
    let fauna = &fauna.see();
    let a = fauna.animal_by_id(id)?;
    let r = Rules::of_body(&fauna.config, a)?;
    let m = fauna.side.bonds().get(&id)?.mate(fauna.tick, &r)?;
    fauna.animal_by_id(m).map(|_| m)
}

/// **Body `id`'s first choice of mate** now (module note), from the state as `fauna` sees it.
/// `None`: it is not an unpaired grown body of a social lineage, or it knows no candidate.
pub(crate) fn first_choice(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Option<u64> {
    let fauna = &fauna.see();
    let a = fauna.animal_by_id(id)?;
    let r = Rules::of_body(&fauna.config, a)?;
    let now = fauna.tick;
    if crate::social::dependent(&fauna.config, a) {
        return None;
    }
    let t = fauna.side.bonds().get(&id)?;
    if t.mate(now, &r).is_some() {
        return None;
    }
    let s = r.social;
    let ka = kin_of(fauna, id);
    let patient = grown_s(fauna, a) >= s.kin_patience_days * r.day_s;
    let mut best: Option<(f64, f64, u64)> = None;
    for b in t.live(now, &r) {
        if matches!(b.kind, BondKind::Rival { .. }) {
            continue;
        }
        let strength = b.read(now, &r);
        if strength < s.pair_level {
            continue;
        }
        let Some(o) = fauna.animal_by_id(b.peer) else { continue };
        if o.founder != a.founder || crate::social::dependent(&fauna.config, o) {
            continue;
        }
        if fauna.side.bonds().get(&o.id).is_some_and(|ot| ot.mate(now, &r).is_some()) {
            continue;
        }
        let ko = kin_of(fauna, o.id);
        if parent_and_young(id, &ka, o.id, &ko) {
            continue;
        }
        let rel = relatedness(id, &ka, o.id, &ko);
        if rel >= s.kin_close_r && !patient {
            continue;
        }
        let better = best.is_none_or(|(br, bs, bid)| {
            rel.total_cmp(&br).then(bs.total_cmp(&strength)).then(o.id.cmp(&bid)) == std::cmp::Ordering::Less
        });
        if better {
            best = Some((rel, strength, o.id));
        }
    }
    best.map(|b| b.2)
}

/// **Mate choice** (module note): each unpaired grown body whose `pair_check_s` falls on this
/// tick weighs its candidates; the mutual first choices are claimed in body order. Run in the
/// serial upkeep.
pub(crate) fn pair_up(fauna: &mut crate::live::Cx<'_>) {
    let now = fauna.tick;
    let mut claims: Vec<(u64, u64, Rules)> = Vec::new();
    {
        let see = crate::live::AsSee::see(fauna);
        for a in see.animals.iter() {
            let Some(r) = Rules::of_body(&see.config, a) else { continue };
            let every = cubarium_voxel::ticks_at_least_one(r.social.pair_check_s);
            if a.id % every != now % every {
                continue;
            }
            let Some(b) = first_choice(&see, a.id) else { continue };
            if first_choice(&see, b) == Some(a.id) {
                claims.push((a.id, b, r));
            }
        }
    }
    for (a, b, r) in claims {
        if crate::bonds::on_pair(&mut fauna.side.bonds, &r, now, a, b) {
            fauna.ledger_mut().pairings += 1;
        }
    }
}

/// The partner whose den body `a` adopts (module note): its living mate, or (unpaired, or a
/// dependent) the strongest non-rival tie it holds to a living body of its lineage.
fn partner(fauna: &crate::live::See<'_>, a: &Animal, r: &Rules) -> Option<u64> {
    if let Some(m) = living_mate(fauna, a.id) {
        return Some(m);
    }
    let now = fauna.tick;
    fauna
        .side
        .bonds()
        .get(&a.id)?
        .live(now, r)
        .filter(|b| !matches!(b.kind, BondKind::Rival { .. }) && fauna.animal_by_id(b.peer).is_some_and(|o| o.founder == a.founder))
        .map(|b| (b.read(now, r), b.peer))
        .max_by(|x, y| x.0.total_cmp(&y.0).then(y.1.cmp(&x.1)))
        .map(|x| x.1)
}

/// **The dens** (module note): adoption beside a partner, keeping a den slept at, forgetting
/// one not slept at. Run in the serial upkeep, in body order (each body writes only its own
/// place memory).
pub(crate) fn dens(fauna: &mut crate::live::Cx<'_>, view: &cubarium_voxel::VoxelView<'_>) {
    let now = fauna.tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let mut writes: Vec<(u64, Option<Site>, bool)> = Vec::new();
    {
        let see = crate::live::AsSee::see(fauna);
        // Body `a`'s adoption this pass, read from the state before any write: its partner and
        // the partner's den, when it sleeps beside the partner near that den and holds another.
        let adopts = |a: &Animal| -> Option<(u64, Site)> {
            if a.state != crate::State::Asleep {
                return None;
            }
            let r = Rules::of_body(&see.config, a)?;
            let t = a.founder.and_then(|f| see.config.founder(f).pack)?;
            let p = partner(&see, a, &r)?;
            let o = see.animal_by_id(p)?;
            let pd = crate::pack::den_of(&see, p)?;
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
            let (x, z) = crate::pack::centre(pd, v);
            let (ex, ez) = ring.delta((a.pose.x, a.pose.z), (x, z));
            let mine = crate::pack::den_of(&see, a.id);
            ((dx * dx + dz * dz).sqrt() <= t.rest_radius_m && (ex * ex + ez * ez).sqrt() <= t.den_radius_m && mine != Some(pd)).then_some((p, pd))
        };
        for a in see.animals.iter() {
            let Some(r) = Rules::of_body(&see.config, a) else { continue };
            let Some(t) = a.founder.and_then(|f| see.config.founder(f).pack) else { continue };
            let mem = see.side.place_memory().get(&a.id).copied().unwrap_or_default();
            let near = |s: Site, m: f64| {
                let (x, z) = crate::pack::centre(s, v);
                let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
                (dx * dx + dz * dz).sqrt() <= m
            };
            if a.state == crate::State::Asleep {
                // Adoption beside its partner, at the partner's den. Two partners that would
                // each take the other's den in the same pass would only swap them: the lower
                // id keeps its own and the other takes it (as a settling pair's mate follows
                // its lower id).
                let adopt = adopts(a).filter(|&(p, _)| {
                    let mutual = see.animal_by_id(p).and_then(|o| adopts(o)).is_some_and(|(q, d)| q == a.id && mem.den == Some(d));
                    !(mutual && a.id < p)
                });
                if let Some((_, d)) = adopt {
                    writes.push((a.id, Some(d), true));
                    continue;
                }
                if let Some(d) = mem.den.filter(|&d| a.site.y == d.y && near(d, t.rest_radius_m.min(t.den_radius_m))) {
                    writes.push((a.id, Some(d), false));
                    continue;
                }
            }
            let forget = (r.social.den_forget_days * r.day_s / DT) as u64;
            if mem.den.is_some() && now.saturating_sub(mem.den_slept) > forget {
                writes.push((a.id, None, false));
            }
        }
    }
    for (id, den, adopted) in writes {
        let m = fauna.side.place_memory.entry(id).or_default();
        let forgot = den.is_none() && m.den.is_some();
        m.set_den(den, now);
        if adopted {
            fauna.ledger_mut().dens_taken += 1;
        }
        if forgot {
            fauna.ledger_mut().dens_forgotten += 1;
        }
    }
}

/// **The brood at den `den`** at the tick as `fauna` sees it: the bodies of lineage `of` that
/// carry a gestation there (the den is their own) and the dependent young whose den it is,
/// each as `(body, its carrier)`: the carrier itself for a gestation, the young's mother for
/// a dependent.
pub(crate) fn brood_at(fauna: &(impl crate::live::AsSee + ?Sized), of: crate::Founder, den: Site) -> Vec<(u64, u64)> {
    let fauna = &fauna.see();
    fauna
        .animals
        .iter()
        .filter(|b| b.founder == Some(of) && crate::pack::den_of(fauna, b.id) == Some(den))
        .filter_map(|b| {
            if b.reproduction.escrow.is_some() {
                Some((b.id, b.id))
            } else if crate::social::dependent(&fauna.config, b) {
                Some((b.id, b.mother.unwrap_or(b.id)))
            } else {
                None
            }
        })
        .collect()
}

/// Body `a`'s reserve as a fraction of its cap.
fn fed(fauna: &crate::live::See<'_>, a: &Animal) -> f64 {
    let cap = crate::body::effective_config(&fauna.config, a).reserve_of(a.body);
    if cap > 0.0 { a.reserve / cap } else { 0.0 }
}

/// **Whether body `i` may conceive now** (module note), and with which mate: `Some(mate)` for a
/// carrier of a social lineage with a living mate met within `mate_recent_days`, the two
/// sharing a den, it the better fed (the lower id on a tie), and no other gestation or
/// dependent young at that den (one brood per den). `None` otherwise. A lineage with no social
/// table never asks.
pub(crate) fn pair_ready(fauna: &(impl crate::live::AsSee + ?Sized), i: usize) -> Option<u64> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let r = Rules::of_body(&fauna.config, a)?;
    if crate::social::dependent(&fauna.config, a) {
        return None;
    }
    let now = fauna.tick;
    let slot = *fauna.side.bonds().get(&a.id)?.live(now, &r).find(|b| b.kind == BondKind::Mate)?;
    let m = fauna.animal_by_id(slot.peer)?;
    if now.saturating_sub(slot.met) as f64 * DT > r.social.mate_recent_days * r.day_s {
        return None;
    }
    let den = crate::pack::den_of(fauna, a.id)?;
    if crate::pack::den_of(fauna, m.id) != Some(den) {
        return None;
    }
    let (fa, fm) = (fed(fauna, a), fed(fauna, m));
    if fa < fm || (fa == fm && m.id < a.id) {
        return None;
    }
    if brood_at(fauna, a.founder?, den).iter().any(|&(b, _)| b != a.id) {
        return None;
    }
    Some(m.id)
}

/// **The dead forgotten** (module note): every survivor's slot naming one of `dead`. Run in a
/// serial stage, after the dead have left the roster.
pub(crate) fn forget_dead(fauna: &mut crate::live::Cx<'_>, dead: &[u64]) {
    if dead.is_empty() || fauna.side.bonds.is_empty() {
        return;
    }
    let mut holders: Vec<u64> = fauna
        .side
        .bonds
        .iter()
        .filter(|(_, t)| t.slots().iter().any(|b| dead.contains(&b.peer)))
        .map(|(&id, _)| id)
        .collect();
    holders.sort_unstable();
    for id in holders {
        if let Some(t) = fauna.side.bonds.get_mut(&id) {
            for &d in dead {
                t.forget(d);
            }
        }
    }
    for &d in dead {
        fauna.side.bonds.remove(&d);
    }
}

/// **Whether dependent `a` is an orphan** (module note): it has met no carer (a live parent
/// tie) within `orphan_days`. `false` for a grown body or a lineage with no social table.
pub(crate) fn orphan(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> bool {
    let fauna = &fauna.see();
    let Some(r) = Rules::of_body(&fauna.config, a) else { return false };
    if !crate::social::dependent(&fauna.config, a) {
        return false;
    }
    let now = fauna.tick;
    let limit = r.social.orphan_days * r.day_s;
    let carer_met = fauna.side.bonds().get(&a.id).and_then(|t| {
        t.slots().iter().filter(|b| b.kind == BondKind::Parent && fauna.animal_by_id(b.peer).is_some()).map(|b| b.met).max()
    });
    // A newborn has met its carer at birth; with no carer's slot at all, its age is the time.
    let since = carer_met.map_or(a.age_ticks, |m| now.saturating_sub(m)) as f64 * DT;
    since > limit
}
