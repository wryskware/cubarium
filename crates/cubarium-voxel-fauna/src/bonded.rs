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
//! - **The den** ([`dens`], the serial upkeep, every tick, from the tick's state before any
//!   write; BONDS-DENS, Wrysk 2026-12-05). A den is **active** while a body of its lineage
//!   whose den it is is a dependent young or a carrier with at most `den_term_share` of its
//!   gestation left. A hound knows the den each body it is tied to holds now (as conception
//!   reads its mate's), and whether that den is active. A grown hound, in this order:
//!   1. **The mate rule** ([`den_move`]): its living mate holds a different den and is the one
//!      that stays: a mate with a den against none; else an active den against one that is
//!      not; else the older den ([`Held::older_than`]: the lower age stamp, then the lower
//!      site). It adopts the mate's den. Of two mates exactly one stays, so they never trade.
//!   2. **The litter rule**: a hound whose pair has its own litter (it or its mate carries, or
//!      it cares for a dependent young) keeps its den, and so does one whose den is active.
//!      Otherwise it adopts the active den of the packmate (a tie at `group_level`) it is most
//!      strongly tied to among those holding one (then the lower id); with none, the den of
//!      the packmate it is most strongly tied to among those holding an **older** den than its
//!      own. A move to an older den only, so no chain of followers cycles, and a pack whose
//!      packmates all hold inactive dens ends on one den. Two carrying pairs keep two dens.
//!   A move goes only to a den dry and on the walking component the hound stands on.
//!   A dependent (or a grown body with no den) asleep within `rest_radius_m` of its partner
//!   (mate, else strongest tie) while within `den_radius_m` of that partner's den adopts it.
//!   Sleeping within `rest_radius_m` of its own den keeps it; a den not slept at for
//!   `den_forget_days` is forgotten. An adopted den keeps its age stamp.
//!   **A pair that breeds apart** ([`ready_apart`], BONDS-SECOND, Wrysk 2026-12-05) is the
//!   exception to both rules: a mated pair, neither mate with a litter of its own, ready to
//!   conceive but for its den (the mate met within `mate_recent_days`, both past
//!   `litter_interval_s` since their last litters, both inside their breeding season) and
//!   both mates **in abundance** ([`abundant`]), while a packmate of either holds a den with
//!   another pair's brood ([`other_brood`]). The litter rule does not pull it, and in the mate
//!   rule a mate on a den holding another pair's brood yields to one on a den that does not
//!   (then the yield above). Its lower id founds its own den ([`crate::pack::renew_dens`]
//!   step 3) while its den holds another pair's brood. When it lapses before it conceives,
//!   the rules above take it back; once it carries, its own litter keeps its den.
//! - **Abundance** ([`track_abundance`], the serial upkeep, every tick): a grown hound's tick is
//!   abundant while its reserve is at or above `abundance_reserve_fraction` of its cap and it
//!   is not hungry ([`crate::pack::hungry`]); it is in abundance when at least
//!   `abundance_share` of its last `abundance_days` was ([`crate::SurplusWindow`], the
//!   conception hold's reading). Its own body only; a pair reads its two mates'.
//! - **Conception** ([`pair_ready`]): only a carrier with a living mate met within
//!   `mate_recent_days`, sharing its den, the better fed of the two (the lower id on a tie),
//!   whose den holds no other gestation and no dependent young ([`brood_at`]); while another
//!   pair's brood is in its pack ([`other_brood`]), only with both mates in abundance.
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

/// A den as a body holds it: the face and its age stamp ([`crate::places::Memory::den_since`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) site: Site,
    pub(crate) since: u64,
}

impl Held {
    /// The older of two dens: the lower age stamp, then the lower site.
    fn older_than(self, o: Held) -> bool {
        (self.since, self.site) < (o.since, o.site)
    }
}

/// Body `id`'s den with its age stamp, as its place memory holds it.
fn held(fauna: &crate::live::See<'_>, id: u64) -> Option<Held> {
    let m = fauna.side.place_memory().get(&id)?;
    m.den.map(|site| Held { site, since: m.den_since })
}

/// **Whether body `b` makes its den active** (module note): a dependent young, or a carrier
/// with at most `den_term_share` of its gestation left.
fn makes_active(fauna: &crate::live::See<'_>, b: &Animal) -> bool {
    if crate::social::dependent(&fauna.config, b) {
        return true;
    }
    let (Some(e), Some(r)) = (b.reproduction.escrow, Rules::of_body(&fauna.config, b)) else { return false };
    let g = crate::body::effective_config(&fauna.config, b).reproduction.gestation_ticks();
    g.saturating_sub(e.ticks) as f64 <= r.social.den_term_share * g as f64
}

/// **The active dens** at the tick as `fauna` sees it (module note): `(lineage index, den)` of
/// every body of a pack lineage that makes its den active ([`makes_active`]).
pub(crate) fn active_dens(fauna: &(impl crate::live::AsSee + ?Sized)) -> rustc_hash::FxHashSet<(usize, Site)> {
    let fauna = &fauna.see();
    fauna
        .animals
        .iter()
        .filter(|b| crate::pack::hound(&fauna.config, b) && makes_active(fauna, b))
        .filter_map(|b| Some((b.founder?.index(), crate::pack::den_of(fauna, b.id)?)))
        .collect()
}

/// **Whether body `a`'s pair has a litter of its own** (module note): it or its living mate
/// `mate` carries a gestation, or it holds a care tie to a dependent young still in the world.
fn own_litter(fauna: &crate::live::See<'_>, a: &Animal, r: &Rules, mate: Option<u64>) -> bool {
    let now = fauna.tick;
    let carries = |id: u64| fauna.animal_by_id(id).is_some_and(|b| b.reproduction.escrow.is_some());
    carries(a.id)
        || mate.is_some_and(carries)
        || fauna.side.bonds().get(&a.id).is_some_and(|t| {
            t.live(now, r).any(|b| b.kind == BondKind::Young && b.dependent_care(now) && fauna.animal_by_id(b.peer).is_some_and(|y| crate::social::dependent(&fauna.config, y)))
        })
}

/// **Whether the mate holding `theirs` stays** when body `a` holds `mine` (the mate rule's
/// yield, module note): a mate with no den never stays against one with a den; an active den
/// stays against one that is not; otherwise the older den stays ([`Held::older_than`]). Strict
/// both ways, so of two mates with different dens exactly one stays.
fn mate_stays(theirs: Held, theirs_active: bool, mine: Option<Held>, mine_active: bool) -> bool {
    let Some(mine) = mine else { return true };
    match (theirs_active, mine_active) {
        (true, false) => true,
        (false, true) => false,
        _ => theirs.older_than(mine),
    }
}

/// **Body `a`'s den move** by the mate rule, then the litter rule (module note), read from the
/// tick's state before any write: `Some(den)` to adopt, `None` to keep its own. `active` is
/// [`active_dens`] of the same state. A dependent, or a body of a lineage with no pack and
/// social tables, never moves by these rules.
///
/// `apart`: whether `a`'s pair breeds apart ([`ready_apart`] and [`other_brood`], the same
/// answer for both mates); `broods` is [`broods`] of the same state.
pub(crate) fn den_move(fauna: &crate::live::See<'_>, a: &Animal, active: &rustc_hash::FxHashSet<(usize, Site)>, broods: &Broods, apart: bool) -> Option<Held> {
    if !crate::pack::grown_hound(&fauna.config, a) {
        return None;
    }
    let r = Rules::of_body(&fauna.config, a)?;
    let lineage = a.founder?.index();
    let is_active = |h: Option<Held>| h.is_some_and(|h| active.contains(&(lineage, h.site)));
    let now = fauna.tick;
    let mine = held(fauna, a.id);
    // The mate rule: a mate holding a different den that stays is followed. A pair breeding
    // apart first leaves the den holding another pair's brood.
    let mate = living_mate(fauna, a.id);
    if let Some(theirs) = mate.and_then(|m| held(fauna, m))
        && mine.map(|h| h.site) != Some(theirs.site)
    {
        let pair = [a.id, mate.expect("a mate")];
        let family = |h: Option<Held>| h.is_some_and(|h| foreign_brood(broods, lineage, h.site, pair));
        let stays = match (apart && mine.is_some(), family(Some(theirs)), family(mine)) {
            (true, false, true) => true,
            (true, true, false) => false,
            _ => mate_stays(theirs, is_active(Some(theirs)), mine, is_active(mine)),
        };
        if stays {
            return Some(theirs);
        }
    }
    // The litter rule: a pair with its own litter keeps its den; a body at an active den
    // stays there; a pair breeding apart is not pulled.
    if apart || own_litter(fauna, a, &r, mate) || is_active(mine) {
        return None;
    }
    let t = fauna.side.bonds().get(&a.id)?;
    // (strength, id, den) of the best packmate: the strongest tie, then the lower id.
    let mut best_active: Option<(f64, u64, Held)> = None;
    let mut best_older: Option<(f64, u64, Held)> = None;
    for b in t.live(now, &r) {
        if crate::marks::class_of(&r, now, a.id, Some(t), b.peer) != crate::marks::MarkClass::Packmate {
            continue;
        }
        let Some(o) = fauna.animal_by_id(b.peer) else { continue };
        if o.founder != a.founder {
            continue;
        }
        let Some(h) = held(fauna, o.id) else { continue };
        if mine.is_some_and(|m| m.site == h.site) {
            continue;
        }
        let s = b.read(now, &r);
        let better = |cur: Option<(f64, u64, Held)>| cur.is_none_or(|(cs, cid, _)| s > cs || (s == cs && o.id < cid));
        if active.contains(&(lineage, h.site)) {
            if better(best_active) {
                best_active = Some((s, o.id, h));
            }
        } else if mine.is_none_or(|m| h.older_than(m)) && better(best_older) {
            best_older = Some((s, o.id, h));
        }
    }
    best_active.or(best_older).map(|x| x.2)
}

/// **The dens** (module note): the mate rule and the litter rule, then adoption beside a
/// partner (a dependent, or a grown body holding no den), keeping a den slept at, forgetting
/// one not slept at. Run in the serial upkeep, in body order (each body writes only its own
/// place memory).
pub(crate) fn dens(fauna: &mut crate::live::Cx<'_>, view: &cubarium_voxel::VoxelView<'_>) {
    let now = fauna.tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    // The walking graphs a move is checked against (an adopted den is never one the next
    // [`crate::pack::renew_dens`] replaces as flooded or out of reach).
    let mut lineages: Vec<crate::Founder> = fauna.animals.iter().filter(|a| crate::pack::grown_hound(&fauna.config, a)).filter_map(|a| a.founder).collect();
    lineages.sort_unstable_by_key(|f| f.index());
    lineages.dedup();
    let graphs: Vec<(crate::Founder, std::sync::Arc<crate::encounter::RouteGraph>)> = lineages.into_iter().map(|f| (f, fauna.pack_routes(view, f))).collect();
    let mut writes: Vec<(u64, Option<(Site, u64)>, bool)> = Vec::new();
    {
        let see = crate::live::AsSee::see(fauna);
        let active = active_dens(&see);
        let broods = broods(&see);
        let season = (view.year(), view.dry_season_clock());
        // Body `a`'s adoption beside its partner this pass, read from the state before any
        // write: its partner and the partner's den, when it sleeps beside the partner near
        // that den and holds another. Only a dependent, or a grown body holding no den: a
        // grown body's den otherwise follows the mate and litter rules.
        let adopts = |a: &Animal| -> Option<(u64, Held)> {
            if a.state != crate::State::Asleep {
                return None;
            }
            let mine = crate::pack::den_of(&see, a.id);
            if mine.is_some() && !crate::social::dependent(&see.config, a) {
                return None;
            }
            let r = Rules::of_body(&see.config, a)?;
            let t = a.founder.and_then(|f| see.config.founder(f).pack)?;
            let p = partner(&see, a, &r)?;
            let o = see.animal_by_id(p)?;
            let pd = held(&see, p)?;
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
            let (x, z) = crate::pack::centre(pd.site, v);
            let (ex, ez) = ring.delta((a.pose.x, a.pose.z), (x, z));
            ((dx * dx + dz * dz).sqrt() <= t.rest_radius_m && (ex * ex + ez * ez).sqrt() <= t.den_radius_m && mine != Some(pd.site)).then_some((p, pd))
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
            // The mate rule and the litter rule, any state, to a den usable to it.
            let usable = |d: Site| graphs.iter().find(|(f, _)| Some(*f) == a.founder).is_some_and(|(_, g)| crate::pack::den_usable(&see, view, g, a, d));
            let apart = ready_apart(&see, a, season).is_some_and(|m| other_brood(&see, a, m, &broods));
            if let Some(h) = den_move(&see, a, &active, &broods, apart).filter(|h| usable(h.site)) {
                writes.push((a.id, Some((h.site, h.since)), true));
                continue;
            }
            if a.state == crate::State::Asleep {
                // Adoption beside its partner, at the partner's den. Two partners that would
                // each take the other's den in the same pass would only swap them: the lower
                // id keeps its own and the other takes it.
                let adopt = adopts(a).filter(|&(p, _)| {
                    let mutual = see.animal_by_id(p).and_then(|o| adopts(o)).is_some_and(|(q, d)| q == a.id && mem.den == Some(d.site));
                    !(mutual && a.id < p)
                });
                if let Some((_, d)) = adopt {
                    writes.push((a.id, Some((d.site, d.since)), true));
                    continue;
                }
                if let Some(d) = mem.den.filter(|&d| a.site.y == d.y && near(d, t.rest_radius_m.min(t.den_radius_m))) {
                    writes.push((a.id, Some((d, mem.den_since)), false));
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
        m.adopt_den(den.map(|d| d.0), den.map_or(0, |d| d.1), now);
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
    // BONDS-SECOND: another pair's brood in the pack, only in abundance.
    if !(abundant(fauna, a) && abundant(fauna, m)) && other_brood(fauna, a, m.id, &broods(fauna)) {
        return None;
    }
    Some(m.id)
}

/// **The broods of a pack lineage's dens** at the tick as `fauna` sees it: each `(lineage
/// index, den)` with the carriers of its brood ([`brood_at`]'s: a carrier for its gestation,
/// a dependent young's mother).
pub(crate) type Broods = rustc_hash::FxHashMap<(usize, Site), Vec<u64>>;

/// [`Broods`] of the state `fauna` sees, in one pass over the roster.
pub(crate) fn broods(fauna: &(impl crate::live::AsSee + ?Sized)) -> Broods {
    let fauna = &fauna.see();
    let mut out = Broods::default();
    for b in fauna.animals.iter().filter(|b| crate::pack::hound(&fauna.config, b)) {
        let carrier = if b.reproduction.escrow.is_some() {
            b.id
        } else if crate::social::dependent(&fauna.config, b) {
            b.mother.unwrap_or(b.id)
        } else {
            continue;
        };
        let (Some(f), Some(d)) = (b.founder, crate::pack::den_of(fauna, b.id)) else { continue };
        out.entry((f.index(), d)).or_default().push(carrier);
    }
    out
}

/// Whether den `den` of lineage `lineage` holds **another pair's brood**: a carrier of its
/// brood that is neither of `pair`.
pub(crate) fn foreign_brood(broods: &Broods, lineage: usize, den: Site, pair: [u64; 2]) -> bool {
    broods.get(&(lineage, den)).is_some_and(|cs| cs.iter().any(|c| !pair.contains(c)))
}

/// **Whether another pair's brood is in the pack of body `a` and its mate `m`** (BONDS-SECOND):
/// a den held by a packmate of either mate (a tie at `group_level` in that mate's own table,
/// as the litter rule reads it) holds a brood whose carrier is neither mate. Both mates read
/// the same answer.
pub(crate) fn other_brood(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, m: u64, broods: &Broods) -> bool {
    let fauna = &fauna.see();
    let (Some(f), Some(r)) = (a.founder, Rules::of_body(&fauna.config, a)) else { return false };
    let now = fauna.tick;
    let pair = [a.id, m];
    pair.iter().any(|&x| {
        let Some(t) = fauna.side.bonds().get(&x) else { return false };
        t.live(now, &r).any(|b| {
            !pair.contains(&b.peer)
                && crate::marks::class_of(&r, now, x, Some(t), b.peer) == crate::marks::MarkClass::Packmate
                && fauna.animal_by_id(b.peer).is_some_and(|o| o.founder == Some(f))
                && crate::pack::den_of(fauna, b.peer).is_some_and(|d| foreign_brood(broods, f.index(), d, pair))
        })
    })
}

/// The tick of abundance for grown body `a` (module note): its reserve at or above
/// `abundance_reserve_fraction` of its cap, and not hungry.
fn abundant_tick(fauna: &crate::live::See<'_>, a: &Animal, r: &Rules) -> bool {
    fed(fauna, a) >= r.social.abundance_reserve_fraction && !crate::pack::hungry(&fauna.config, a)
}

/// The span abundance is read over, ticks (at least one).
fn abundance_hold(r: &Rules) -> u64 {
    cubarium_voxel::ticks_at_least_one(r.social.abundance_days.max(0.0) * r.day_s)
}

/// **Whether body `a` is in abundance** (module note): at least `abundance_share` of its last
/// `abundance_days` abundant, as its own record holds it. Always, with a share of 0; never for
/// a body of a lineage with no social table or with no record yet.
pub(crate) fn abundant(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> bool {
    let fauna = &fauna.see();
    let Some(r) = Rules::of_body(&fauna.config, a) else { return false };
    let share = r.social.abundance_share.clamp(0.0, 1.0);
    if share <= 0.0 {
        return true;
    }
    let hold = abundance_hold(&r);
    fauna.side.abundance().get(&a.id).is_some_and(|w| w.count_for(hold) as f64 >= (share * hold as f64).ceil())
}

/// **Abundance kept** (module note): each grown hound of a social lineage records whether
/// this tick is abundant. Run in the serial upkeep; each body writes only its own record.
pub(crate) fn track_abundance(fauna: &mut crate::live::Cx<'_>) {
    let mut writes: Vec<(u64, crate::SurplusWindow)> = Vec::new();
    {
        let see = crate::live::AsSee::see(fauna);
        for a in see.animals.iter().filter(|a| crate::pack::grown_hound(&see.config, a)) {
            let Some(r) = Rules::of_body(&see.config, a) else { continue };
            let mut w = see.side.abundance().get(&a.id).copied().unwrap_or_default();
            w.tick(abundant_tick(&see, a, &r), abundance_hold(&r));
            writes.push((a.id, w));
        }
    }
    for (id, w) in writes {
        fauna.side.abundance.insert(id, w);
    }
}

/// **Whether body `a`'s pair is ready to breed apart, but for its den** (module note), and its
/// mate: a grown hound with a living grown mate, neither with a litter of its own (no
/// gestation, no dependent young in its care), the mate met within `mate_recent_days` (by
/// either's tie), both past `litter_interval_s` since their last litters and inside their
/// breeding season at `(year, dry)`, and both in abundance ([`abundant`]). The same answer for
/// both mates. Whether another pair's brood is in its pack is [`other_brood`].
pub(crate) fn ready_apart(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, (year, dry): (Option<cubarium_voxel::weather::Year>, cubarium_voxel::weather::DrySeasonClock)) -> Option<u64> {
    let fauna = &fauna.see();
    if !crate::pack::grown_hound(&fauna.config, a) {
        return None;
    }
    let r = Rules::of_body(&fauna.config, a)?;
    let m = fauna.animal_by_id(living_mate(fauna, a.id)?)?;
    if !crate::pack::grown_hound(&fauna.config, m) || !abundant(fauna, a) || !abundant(fauna, m) {
        return None;
    }
    if own_litter(fauna, a, &r, Some(m.id)) || own_litter(fauna, m, &r, Some(a.id)) {
        return None;
    }
    let now = fauna.tick;
    let met = |x: u64, y: u64| fauna.side.bonds().get(&x).and_then(|t| t.live(now, &r).find(|b| b.kind == BondKind::Mate && b.peer == y).map(|b| b.met));
    let last = met(a.id, m.id).max(met(m.id, a.id))?;
    if now.saturating_sub(last) as f64 * DT > r.social.mate_recent_days * r.day_s {
        return None;
    }
    for b in [a, m] {
        let rule = crate::body::effective_config(&fauna.config, b).reproduction;
        if !rule.season_allows_in(year, dry, b.reproduction.season) {
            return None;
        }
        let t = b.founder.and_then(|f| fauna.config.founder(f).pack)?;
        if b.reproduction.last_litter_tick.is_some_and(|last| now.saturating_sub(last) < cubarium_voxel::ticks_at_least_one(t.litter_interval_s)) {
            return None;
        }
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
