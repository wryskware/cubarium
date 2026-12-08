//! **NUTS: checking trees for food it cannot see** (Wrysk 2026-10-12: "somehow seedporters
//! should know to liek \"check\" trees and stuff cuz they wont be able to see larvae or nuts
//! from the ground in a tall vaulttree"; `design/larva-nuts-plan-2026-10-12.md`).
//!
//! A hungry grounded glider on its heuristic that sees no food walks to a nearby **host**, a
//! plant that may hold food it cannot see from where it is ([`may_hold_hidden_food`]), climbs
//! into its crown and looks (the glider's walk, `step::glider`). This module holds the parts
//! that are not the walk:
//!
//! - **the host test**, one predicate, [`may_hold_hidden_food`], and what a host holds,
//!   [`hidden_food`]: a crowned vaulttree (nuts, larvae or both) or a latticevine with leaves
//!   (larvae; ECO-INT). A vine check walks to its nearest leafy face, as a fruit walk does,
//!   and looks from there;
//! - **the memory** ([`TreeChecks`], saved per body): each host it looked into, when, and
//!   whether it held food then, kept while perched in the crown so a tree it eats out is
//!   remembered empty. It does not check a remembered-empty host again until the memory
//!   lapses (`Glider::check_memory_s`) and goes first to one remembered holding food
//!   ([`order`]): the trap-lining of tamarins and marmosets, coarse. **SP-CHURN**: the memory
//!   is bounded by that time alone; it was also capped at 16 hosts, and a body crossing a
//!   field of small latticevines (a look at each leafy face its mouth passes) forgot the hosts
//!   it had checked within seconds and walked back to check them again;
//! - **the readout** ([`CheckTally`]).
//!
//! The rule shapes no reward and enters no observation: a brain sees only what it sees.

use serde::{Deserialize, Serialize};

use crate::larva::LarvaHost;
use crate::{Food, FounderPhysiology, MobilityMode, Perch, PerchAnchor};
use cubarium_voxel_flora::{CoveredFace, FloraView, Stand, Vine};

/// One host a body looked into: its key (a stand or a vine, never confused: ECO-INT), the
/// tick it last looked, and whether it held food then.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Checked {
    pub host: LarvaHost,
    pub tick: u64,
    pub held_food: bool,
}

/// **A body's tree-check memory** (saved): the hosts it looked into within its memory
/// (`Glider::check_memory_s`; older looks are forgotten, [`prune`]), the host its check walk is taking it to and the tick it set out, the
/// host whose crown it is in, and how many checks it has made.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TreeChecks {
    pub seen: Vec<Checked>,
    pub aim: Option<LarvaHost>,
    pub aim_since: u64,
    pub here: Option<LarvaHost>,
    pub checks: u64,
}

/// **The tree checks' readout** per world (session state): check walks set out on (a new
/// host aimed at), of those the ones that replaced an aim not reached, arrivals in a host
/// crown (any), arrivals at the host a check walk aimed at, those that found food, and the
/// bodies that made a first check.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CheckTally {
    pub walks: u64,
    pub switches: u64,
    pub visits: u64,
    pub checks: u64,
    pub found: u64,
    pub checkers: u64,
    /// SP-PROTEIN: check walks given up past their walking bound ([`walk_bound`]).
    pub give_ups: u64,
}

/// **SP-PROTEIN: a check walk under way** (saved with the body: LOAD-EQUAL): the last tick
/// the walk steered toward its aim, and the ticks of walking it has spent on that aim.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CheckWalk {
    pub last: u64,
    pub walked: u64,
}

/// **SP-PROTEIN: a check walk's walking bound**, ticks, for body `a`: `check_walk_factor` ×
/// the longest route a reflex walk takes to a host at the edge of its search
/// (`teachers.route_detour` × `check_search_m`), at its own cruise (its lineage's body
/// lengths per second × its own length). A walk that has spent this long walking toward its
/// aim without arriving is given up; one not walked for this long has lapsed, and the next
/// walk to the same host starts afresh. `None` without a glider, a search or a pace.
pub(crate) fn walk_bound(fauna: &(impl crate::live::AsSee + ?Sized), a: &crate::Animal) -> Option<u64> {
    let fauna = &fauna.see();
    let phys = fauna.config.founder(a.founder?);
    let glider = crate::temperament::Dials::of(&fauna.config, a).glider(&phys.glider?);
    let length = crate::body_of(&fauna.config, a)?.length_m;
    let cruise = phys.cruise_body_lengths_per_s * length;
    let route = fauna.config.teachers.route_detour.max(1.0) * glider.check_search_m;
    let s = glider.check_walk_factor * route / cruise;
    (s > 0.0 && s.is_finite()).then(|| cubarium_voxel::ticks_at_least_one(s))
}

/// A plant as the check finds it: a stand, or a latticevine at one of its covered faces.
#[derive(Clone, Copy, Debug)]
pub enum Host<'a> {
    Stand(&'a Stand),
    Vine(&'a Vine, &'a CoveredFace),
}

impl Host<'_> {
    /// The key it is remembered by: a stand's id and a vine's id live in separate spaces.
    pub fn key(&self) -> LarvaHost {
        match self {
            Host::Stand(s) => LarvaHost::Stand(s.id),
            Host::Vine(v, _) => LarvaHost::Vine(v.id),
        }
    }
}

/// Whether an eater with physiology `eater` looks for larvae: it eats them and some lineage lays
/// them. RS-RIMLING: a counted lineage (the rimling, whose young hatch from the soil rather than
/// being laid by a body) counts only while the field holds young, so a world whose roster has
/// the rimling but none of its young sends no eater checking plants for them.
pub(crate) fn seeks_larvae(fauna: &(impl crate::live::AsSee + ?Sized), eater: &FounderPhysiology) -> bool {
    let fauna = &fauna.see();
    eater.eating_diet().eats(Food::Larva)
        && fauna.config.founders.iter().any(|p| p.larva.is_some() && (!p.counted() || !fauna.larvae.is_empty()))
}

/// **The host test** (one predicate): whether `host` is a plant that may hold food `eater`
/// cannot see from afar. A crowned stand (`profile_stage >= 1`, the crop's own gate) of a
/// species that bears fruit seen only from close by
/// ([`cubarium_voxel_flora::SpeciesConfig::fruit_sight_m`]: the vaulttree's nuts); and, for
/// an eater that seeks larvae, a larva host ([`crate::larva::may_hold_hidden_larvae`]: a
/// stand some larva table hosts (RS-RIMLING: any leafy stand for the rimling's), a latticevine
/// at a leafy face). A vaulttree counts for its nuts, its larvae or both. Whether it holds any is not read: that is what a check finds out.
pub fn may_hold_hidden_food(fauna: &(impl crate::live::AsSee + ?Sized), fv: &FloraView<'_>, eater: &FounderPhysiology, host: Host<'_>) -> bool {
    let fauna = &fauna.see();
    let nuts = match host {
        Host::Stand(stand) => {
            let sc = fv.config.species(stand.species);
            sc.fruit_per_s > 0.0 && sc.fruit_sight_m > 0.0 && stand.profile_stage >= 1
        }
        Host::Vine(..) => false,
    };
    nuts || seeks_larvae(fauna, eater) && crate::larva::may_hold_hidden_larvae(&fauna.config, fv, host)
}

/// **What a host holds** for a body that looks: a stand's hanging fruit, and the hatched
/// larvae it would see on a stand or a vine ([`crate::larva::visible`]).
pub fn hidden_food(fauna: &(impl crate::live::AsSee + ?Sized), _fv: &FloraView<'_>, host: Host<'_>) -> bool {
    let fauna = &fauna.see();
    let fruit = matches!(host, Host::Stand(s) if s.fruit > 0.0);
    fruit || crate::larva::visible(fauna, host.key()).is_some()
}

/// What body `id` remembers of `host` within `memory` ticks of `now` (one host; the check reads
/// them all at once, [`recall_all_own`]).
#[cfg(test)]
pub(crate) fn recall(fauna: &(impl crate::live::AsSee + ?Sized), id: u64, host: LarvaHost, now: u64, memory: u64) -> Option<Checked> {
    let fauna = &fauna.see();
    fauna
        .side.tree_checks()
        .get(&id)?
        .seen
        .iter()
        .find(|c| c.host == host && now.saturating_sub(c.tick) < memory)
        .copied()
}


/// **The check's order** over `cands` (`(distance, host, …)`, nearest first): a host
/// remembered empty within the memory is dropped; of the rest, the host it is already
/// walking to (`aim`) comes first, so a walk is not given up for another tree that drew
/// level on the way; then those remembered holding food, then the unchecked (or forgotten),
/// each nearest first. `recall` answers what the body remembers of a host.
pub(crate) fn order<H: Copy + PartialEq, T: Copy>(cands: &[(f64, H, T)], aim: Option<H>, recall: impl Fn(H) -> Option<Checked>) -> Vec<(f64, H, T)> {
    let mut fed = Vec::new();
    let mut fresh = Vec::new();
    for &c in cands {
        match recall(c.1) {
            Some(k) if k.held_food => fed.push(c),
            Some(_) => {}
            None => fresh.push(c),
        }
    }
    fed.extend(fresh);
    if let Some(k) = aim.and_then(|h| fed.iter().position(|c| c.1 == h)) {
        let c = fed.remove(k);
        fed.insert(0, c);
    }
    fed
}

/// The host body `id`'s check walk is taking it to, if any.
#[cfg(test)]
pub(crate) fn aim_of(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Option<LarvaHost> {
    let fauna = &fauna.see();
    fauna.side.tree_checks().get(&id)?.aim
}


/// [`aim_of_own`] for the deciding body ([`crate::own`]).
pub(crate) fn aim_of_own(o: &crate::own::Own<'_>) -> Option<LarvaHost> {
    crate::own::side_get!(o, tree_checks)?.aim
}

/// [`recall_all_own`] for the deciding body ([`crate::own`]).
pub(crate) fn recall_all_own(o: &crate::own::Own<'_>, now: u64, memory: u64) -> rustc_hash::FxHashMap<LarvaHost, Checked> {
    crate::own::side_get!(o, tree_checks)
        .map(|m| m.seen.iter().filter(|c| now.saturating_sub(c.tick) < memory).map(|c| (c.host, *c)).collect())
        .unwrap_or_default()
}

/// [`aim_own`] for the deciding body ([`crate::own`]).
pub(crate) fn aim_own(o: &mut crate::own::Own<'_>, host: LarvaHost, bound: u64) {
    use crate::own::side;
    let now = o.tick;
    let lapsed = side!(o, check_walks).get().is_none_or(|w| now.saturating_sub(w.last) > bound);
    let m = side!(o, tree_checks).entry();
    if m.aim != Some(host) || lapsed {
        let switch = u64::from(m.aim.is_some_and(|h| h != host) && !lapsed);
        m.aim = Some(host);
        m.aim_since = now;
        o.claim(move |f| {
            f.check_tally.switches += switch;
            f.check_tally.walks += 1;
        });
        side!(o, check_walks).insert(CheckWalk { last: now, walked: 0 });
    } else if let Some(w) = side!(o, check_walks).get_mut() {
        w.walked += now.saturating_sub(w.last);
        w.last = now;
    }
}

/// [`give_up_if_overdue_own`] for the deciding body ([`crate::own`]).
pub(crate) fn give_up_if_overdue_own(o: &mut crate::own::Own<'_>, bound: u64) -> bool {
    use crate::own::side;
    let Some(host) = aim_of_own(o) else { return false };
    if side!(o, check_walks).get().is_none_or(|w| w.walked < bound) {
        return false;
    }
    if let Some(m) = side!(o, tree_checks).get_mut() {
        m.aim = None;
    }
    side!(o, check_walks).delete();
    o.claim(|f| f.check_tally.give_ups += 1);
    let now = o.tick;
    let m = side!(o, tree_checks).entry();
    match m.seen.iter_mut().find(|c| c.host == host) {
        Some(c) => {
            c.tick = now;
            c.held_food = false;
        }
        None => m.seen.push(Checked { host, tick: now, held_food: false }),
    }
    true
}


/// **The look** (each tick of a glider's act): on a host it remembers whether the host holds
/// food now; the first look since it got onto the host is a visit, and a check when its check
/// walk aimed there. On a stand host it is perched in the crown, or climbing the stem with the
/// crown's food in its mouth's reach; on a vine host its mouth reaches a leafy face of that
/// vine (where it would bite the vine's larvae, [`crate::step::glider_larva_in_reach`]). Off
/// every host it is on none. Nothing is kept while the check is off (`check_search_m` 0).
pub(crate) fn note(fauna: &mut crate::live::Cx<'_>, i: usize, view: &cubarium_voxel::VoxelView<'_>, fv: &FloraView<'_>) {
    // ECS-S8a: the body as the lane has it; the rest is the core's (larvae, side state, tallies).
    let a = fauna.animals[i];
    let Some(founder) = a.founder else { return };
    let phys = *fauna.config.founder(founder);
    let Some(glider) = phys.glider else { return };
    if !(glider.check_search_m > 0.0) {
        return;
    }
    prune(fauna);
    let stand = match (a.mobility.mode, a.mobility.perch) {
        (MobilityMode::Perched | MobilityMode::Climb, Some(Perch { anchor: PerchAnchor::Stand { site, .. }, .. })) => {
            fv.stand_at(site).filter(|s| may_hold_hidden_food(fauna, fv, &phys, Host::Stand(s)))
        }
        _ => None,
    };
    let host = match stand {
        // On the stem below the crown's food it cannot look yet.
        Some(s) => {
            let looks = a.mobility.mode == MobilityMode::Perched
                || crate::step::glider_fruit_in_reach(view, fv, &a, &phys).is_some_and(|(b, _)| b == crate::Bloom::Stand(s.site))
                || crate::step::glider_larva_in_reach(fauna, view, fv, &a, &phys).is_some_and(|(h, _)| h == LarvaHost::Stand(s.id));
            if !looks {
                return;
            }
            Some(Host::Stand(s))
        }
        None if a.mobility.mode != MobilityMode::Glide && seeks_larvae(fauna, &phys) => {
            crate::step::leafy_vine_in_reach(view, fv, &a, &phys).filter(|&h| may_hold_hidden_food(fauna, fv, &phys, h))
        }
        None => None,
    };
    let Some(host) = host else {
        if let Some(m) = fauna.side.tree_checks.get_mut(&a.id) {
            m.here = None;
        }
        return;
    };
    let food = hidden_food(fauna, fv, host);
    let key = host.key();
    let (core, _, side) = fauna.parts();
    let tally = &mut core.check_tally;
    let m = side.tree_checks.entry(a.id).or_default();
    if m.here != Some(key) {
        m.here = Some(key);
        tally.visits += 1;
        if m.aim == Some(key) {
            m.aim = None;
            side.check_walks.remove(&a.id);
            tally.checks += 1;
            tally.found += u64::from(food);
            if m.checks == 0 {
                tally.checkers += 1;
            }
            m.checks += 1;
        }
    }
    remember(fauna, a.id, key, food);
}

/// Body `id` remembers now that `host` held food (`food`) or not: its entry is refreshed, or
/// a new one is added. **SP-CHURN**: no slot is taken from an older look; looks older than
/// the memory go in [`prune`].
pub(crate) fn remember(fauna: &mut crate::live::Cx<'_>, id: u64, host: LarvaHost, food: bool) {
    let now = fauna.tick;
    let m = fauna.side.tree_checks.entry(id).or_default();
    match m.seen.iter_mut().find(|c| c.host == host) {
        Some(c) => {
            c.tick = now;
            c.held_food = food;
        }
        None => m.seen.push(Checked { host, tick: now, held_food: food }),
    }
}

/// (**SP-CHURN**) Each living body forgets the looks older than its memory
/// (`Glider::check_memory_s`, as [`recall_all_own`] reads it), at most once a tick and every 256
/// ticks. (The dead's memories go at the barrier, with their entities: ECS-S7a.)
pub(crate) fn prune(fauna: &mut crate::live::Cx<'_>) {
    let now = fauna.tick;
    if now % 256 != 0 || fauna.check_pruned == Some(now) || fauna.side.tree_checks.is_empty() {
        return;
    }
    fauna.check_pruned = Some(now);
    let config = &fauna.config;
    let memory: rustc_hash::FxHashMap<u64, Option<u64>> = fauna
        .animals
        .iter()
        .map(|a| {
            let g = a.founder.and_then(|f| config.founder(f).glider);
            (a.id, g.map(|g| cubarium_voxel::ticks_at_least_one(g.check_memory_s.max(0.0))))
        })
        .collect();
    fauna.side.tree_checks.retain(|id, m| {
        if let Some(Some(ticks)) = memory.get(id) {
            m.seen.retain(|c| now.saturating_sub(c.tick) < *ticks);
        }
        true
    });
}

crate::memory::owner!(TreeChecks { vectors [seen] maps [] fields [] });
