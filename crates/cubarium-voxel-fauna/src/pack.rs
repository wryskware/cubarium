//! **Packs** (roster R3, `design/handoffs/voxel-roster-2026-10-01.md` Brief R3;
//! predation-and-flight §2.10, §2.14; organism-large-animals §5): the Veilhound's den,
//! breeder, pups, provisioning, territory and its scripted pack tactic, plus the
//! lanternjaw's carcass yield (Fable's decision on the test author's open point).
//!
//! What lives here and where the tick calls it:
//! - [`upkeep`] (after maintenance): calls count down, pups come of age, a dead breeder's
//!   place goes to the oldest adult, empty packs are dropped, and adults at the den
//!   provision a pup there (the hungriest, or with PUP's scramble the strongest beggar).
//! - [`must_walk_home`] (the circadian stage): a pack adult under its heuristic rests and
//!   sleeps at its den when a reachable route fits its current reserve budget.
//! - [`steer`] (the controller stage, for a body whose controller opts in): the tactic —
//!   a pup stays at the den; an adult walks home to rest, drives or flanks a pack target,
//!   gives a chase up, eats the kill, keeps near the breeder, and otherwise hunts alone
//!   as the lanternjaw does; nothing it does paths into another pack's territory.
//! - [`window_body`] (the strike rule): the pack seam — the size window measures prey
//!   against the summed sizes of the striker's adult packmates within `pack_radius_m`.
//! - [`carcass_yield`] (the controller stage, the lanternjaw's heuristic): leave a carcass
//!   to a body that hunts it, walk directly away until it is clear, resume.
//!
//! Distances are a body centre's to a point on the ring, in metres; a den's point is its
//! support face's column centre.

use std::f64::consts::{FRAC_PI_3, FRAC_PI_4, PI, TAU};

use cubarium_voxel::{DT, VoxelView};
use cubarium_voxel_flora::{FloraView, Site};

use crate::controller::Actions;
use crate::perception::{Track, class};
use crate::{Animal, FaunaCore, Pack};
#[cfg(test)]
use crate::Fauna;

/// A den's (or any face's) column centre, metres.
pub fn centre(site: Site, voxel_m: f64) -> (f64, f64) {
    (
        (f64::from(site.x) + 0.5) * voxel_m,
        (f64::from(site.z) + 0.5) * voxel_m,
    )
}

/// The ring delta from `a` to the point and its length.
fn delta(a: &Animal, x: f64, z: f64, ring: cubarium_voxel::WrapM) -> (f64, f64, f64) {
    let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, x, z, ring);
    (dx, dz, (dx * dx + dz * dz).sqrt())
}

fn distance(a: &Animal, x: f64, z: f64, ring: cubarium_voxel::WrapM) -> f64 {
    delta(a, x, z, ring).2
}

/// **Whether `peer` is body `me`'s packmate** (BONDS stage 1): a tie of `me`'s own, not a
/// rival's, at `group_level` or above ([`crate::marks::class_of`]), read at the layer's tick.
/// Never for a body of a lineage with no social table, or for itself.
pub(crate) fn packmate(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, peer: u64) -> bool {
    let fauna = &fauna.see();
    if me == peer {
        return false;
    }
    let Some(a) = fauna.animal_by_id(me) else { return false };
    let Some(r) = crate::bonds::Rules::of_body(&fauna.config, a) else { return false };
    crate::marks::class_of(&r, fauna.tick, me, fauna.side.bonds().get(&me), peer) == crate::marks::MarkClass::Packmate
}

/// **Whether body `a` is of a pack lineage** (one with a [`Pack`] table: the Veilhound).
pub(crate) fn hound(config: &crate::FaunaConfig, a: &Animal) -> bool {
    a.founder.is_some_and(|f| config.founder(f).pack.is_some())
}

/// **Whether body `a` is a grown body of a pack lineage** ([`hound`], not a dependent).
pub(crate) fn grown_hound(config: &crate::FaunaConfig, a: &Animal) -> bool {
    hound(config, a) && !crate::social::dependent(config, a)
}

/// **Body `id`'s den** (BONDS stage 1): its own, from its place memory ([`crate::Fauna::den_of`]).
pub(crate) fn den_of(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Option<Site> {
    let fauna = &fauna.see();
    fauna.side.place_memory().get(&id).and_then(|m| m.den)
}

/// The pack table of a body's lineage.
fn table(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> Option<Pack> {
    let fauna = &fauna.see();
    fauna.config.founder(a.founder?).pack
}

/// A body's reserve as a fraction of its cap (`reserve_cap · body`).
fn reserve_fraction(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> f64 {
    let fauna = &fauna.see();
    let cap = crate::body::effective_config(&fauna.config, a).reserve_of(a.body);
    if cap > 0.0 { a.reserve / cap } else { 0.0 }
}

/// **Whether grown hound `a` is nursing** (BONDS-STAY, Wrysk 2026-12-05: "she stays and is fed
/// like wolves do"): a mother with a young of her own — a dependent whose mother she is, found
/// through her own care ties ([`crate::bonds::BondKind::Young`]) — still under the travel age
/// ([`tactics::pup_travels`]). A young old enough to travel follows a carer out to a kill, and
/// its mother no longer keeps to the den for it.
pub(crate) fn nursing(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> bool {
    let fauna = &fauna.see();
    let Some(pk) = table(fauna, a).filter(|_| grown_hound(&fauna.config, a)) else {
        return false;
    };
    let Some(ties) = fauna.side.bonds().get(&a.id) else { return false };
    ties.slots().iter().filter(|b| b.kind == crate::bonds::BondKind::Young).any(|b| {
        fauna
            .animal_by_id(b.peer)
            .is_some_and(|y| y.mother == Some(a.id) && crate::social::dependent(&fauna.config, y) && !tactics::pup_travels(&pk, y))
    })
}

/// **Whether hound `a` holds its den** (BONDS-STAY, Wrysk 2026-12-05: "she stays and is fed
/// like wolves do"; PIT-2's `Pack::whelp_at_den`): a grown hound of a lineage whose litters
/// are born at the den, carrying a litter with `pack.tactics.hold_term_share` or less of its
/// gestation left ([`crate::Escrow::ticks`] at or past `(1 − share) ×` its gestation ticks),
/// or nursing ([`nursing`]). Hungry, it does not leave to hunt or patrol: it eats a carcass
/// lying by the den and is fed there by its packmates ([`provision`]); only its emergency
/// takes it out ([`tactics`]).
pub(crate) fn holds_den(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> bool {
    let fauna = &fauna.see();
    let Some(pk) = table(fauna, a).filter(|pk| pk.whelp_at_den && grown_hound(&fauna.config, a)) else {
        return false;
    };
    let near_term = a.reproduction.escrow.is_some_and(|e| {
        let share = pk.tactics.hold_term_share.clamp(0.0, 1.0);
        let n = crate::body::effective_config(&fauna.config, a).reproduction.gestation_ticks();
        share > 0.0 && e.ticks as f64 >= (1.0 - share) * n as f64
    });
    near_term || nursing(fauna, a)
}

/// **The pack seam** (Brief R3; BONDS stage 1: packmates by its own bonds): the physical size
/// a striker's window is measured against — its own, plus every hunt participant
/// ([`participates`]) among its packmates ([`packmate`]) within `pack_radius_m` of it. A
/// dependent, or a body with no packmate near, is measured against its own size alone.
pub(crate) fn window_body(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, ring: cubarium_voxel::WrapM) -> f64 {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let size_of = |o: &Animal| o.founder.map_or(o.body, |f| fauna.config.founder(f).size(o.body));
    let Some(t) = table(fauna, a) else {
        return size_of(a);
    };
    if crate::social::dependent(&fauna.config, a) {
        return size_of(a);
    }
    let (Some(r), Some(bonds)) = (crate::bonds::Rules::of_body(&fauna.config, a), fauna.side.bonds().get(&a.id)) else {
        return size_of(a);
    };
    let now = fauna.tick;
    let mut mates: Vec<u64> = bonds
        .live(now, &r)
        .filter(|b| crate::marks::class_of(&r, now, a.id, Some(bonds), b.peer) == crate::marks::MarkClass::Packmate)
        .map(|b| b.peer)
        .collect();
    mates.sort_unstable();
    size_of(a)
        + mates
            .into_iter()
            .filter_map(|m| fauna.animal_by_id(m))
            .filter(|o| participates(fauna, o) && distance(a, o.pose.x, o.pose.z, ring) <= t.pack_radius_m)
            .map(size_of)
            .sum::<f64>()
}

/// **A hunt participant** (repair 3 item 5): a grown body (not a dependent) that is awake and
/// wants food or is in an emergency. The set the body window sums (within `pack_radius_m`).
pub(crate) fn participates(fauna: &(impl crate::live::AsSee + ?Sized), o: &Animal) -> bool {
    let fauna = &fauna.see();
    !crate::social::dependent(&fauna.config, o) && o.state != crate::State::Asleep && (o.eating || o.emergency)
}

/// **Whether dependent `a` comes of age this tick** (a readout): its age has just reached its
/// lineage's `independence_age_s` and it had a real mother ([`crate::social::dependent`] a
/// tick ago, not now).
pub(crate) fn came_of_age(config: &crate::FaunaConfig, a: &Animal) -> bool {
    let Some(t) = a.founder.and_then(|f| config.founder(f).pack) else { return false };
    a.mother.is_some_and(|m| !crate::is_founding_mother(m))
        && a.age_ticks as f64 * DT >= t.independence_age_s
        && (a.age_ticks.saturating_sub(1) as f64 * DT) < t.independence_age_s
}

/// After maintenance (BONDS stage 1): young coming of age are counted, then mate choice
/// ([`crate::bonded::pair_up`]), the dens beside partners ([`crate::bonded::dens`]) and
/// provisioning at the dens ([`provision`]). Nothing stores a pack: the dead's tactical
/// memories go at the barrier, with their entities (ECS-S7b).
pub(crate) fn upkeep(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>) {
    if !fauna.animals.iter().any(|a| a.founder.is_some_and(|f| fauna.config.founder(f).pack.is_some())) {
        return;
    }
    for i in 0..fauna.animals.len() {
        let a = fauna.animals[i];
        if came_of_age(&fauna.config, &a) {
            fauna.ledger_mut().pups_independent += 1;
            if let (Some(r), Some(f)) = (fauna.census_readout_mut(), a.founder) {
                r.independent[f.index()] += 1;
            }
        }
    }
    crate::bonded::track_abundance(fauna);
    crate::bonded::pair_up(fauna);
    crate::bonded::dens(fauna, view);
    provision(fauna, view);
}

/// **Provisioning** (Brief R3; the minimal gut's repair 2 item 6; BONDS stage 1, by place):
/// every grown body within `den_radius_m` of its own den feeds the dependent young of its
/// lineage there — its own bonded young first, then any other (adoptees: decision 3, pups
/// abandoned or orphaned are taken in) — at most `provision_rate_per_s` × its body per second.
/// Each tick a dependent is fed grows both care ties ([`crate::bonds::on_feed`]).
///
/// 1. **Regurgitation first**: while its stomach holds raw food it passes that, raw, into
///    the stomachs of the pups that **want food** (their eating latch on) with stomach room,
///    the hungriest first (lowest reserve fraction, lowest id on a tie), each capped by its
///    room `K − S`. Every food class moves by the
///    same fraction, so the food keeps its composition and its yield applies once, at the
///    pup's digestion. PUP: the giver feeds itself first — under
///    `regurgitate_reserve_fraction` of its cap it keeps the meal (booked
///    `provision_withheld_ticks`); the reserve fallback's floor does not apply. Booked
///    `regurgitated` (and `pup_regurgitated_surplus` / `_lean` by the giver's condition
///    against `provision_reserve_fraction`).
/// 2. **The reserve fallback**: with an empty stomach, an adult whose reserve is above
///    `provision_reserve_fraction` of its cap passes reserve to the pups with reserve room,
///    the hungriest first, never below the fraction and never more than a pup can take. No
///    eating latch is needed (repair 3 item 6), but VH-PUPS: while any pup with room begs
///    (latch on), a sated one (latch off: fed full and digesting) is passed over; it is fed
///    only when none begs.
///    The pup receives `provision_efficiency` of it — organic matter, mineral and energy
///    alike — and the rest is respired: its organic matter booked respired, its energy as
///    heat, its mineral shed to the giver's gut, as every respiration sheds it.
///
/// VH-PUPS, **one return feeds several pups**: in both, a giver's ration for the tick
/// (`provision_rate_per_s` × its body, and no more than its meal or its reserve above the
/// floor) goes down the order, each pup taking what fits its room and the rest passing to the
/// next. Before, a giver fed one pup a tick: the first in the order kept the whole slot while
/// it had any room, and in the fallback a growing pup always has some (growth drains its
/// reserve each tick), so one pup took every transfer and its littermates none, however much
/// the pack held (GROWTH-STUDY 2026-10-15). Wolf adults feed several pups on each return, and
/// a fed pup stops begging (Mech & Boitani 2003, ch. 2).
///
/// PUP, **the scramble** (`provision_scramble`): in both, the order is the strongest begging
/// pup first — the largest body, then the fullest reserve, then the lowest id — instead of
/// the hungriest, so a short ration feeds the strong and the runt goes without, while an
/// ample one, once the strong are full, reaches every pup that begs.
///
/// VH-MEND, **the wounded fed like a pup** (Wrysk 2026-10-28, "yeah go ahead with C"): a grown
/// packmate lying up with its wound ([`tactics::lies_up`]) within `den_radius_m` that wants
/// food (eating latch on) takes from both paths after the begging pups, the hungriest first,
/// under the same giver floors and the same ration; a sated pup is fed only when neither pups
/// nor the wounded beg. A giver never feeds itself. Packmates feed it as they come home; no
/// one walks home for it.
///
/// BONDS-CARRIER, **the carrier fed like the wounded** (Wrysk 2026-12-04, "packmates should
/// feed the carrier"; the giver's `pack.tactics.feed_carrier`): a grown packmate carrying a
/// litter (an open gestation) within `den_radius_m` that is hungry ([`hungry`]: its eating
/// latch on, or its stomach at or under the line the latch goes on at) is a receiver after
/// the begging pups and, since BONDS-STAY's order below, before the wounded, the hungriest
/// (lowest reserve fraction) first, under the same giver floors and ration. A sated carrier is never fed,
/// nor one whose reserve fraction is not below the giver's.
/// What it takes it pays its instalments from as from its own meals; the instalment rule is
/// unchanged. Booked `carrier_feeds` and `carrier_fed_organic`.
///
/// BONDS-STAY, **the nursing mother fed like the carrier** (Wrysk 2026-12-05: "she stays and is
/// fed like wolves do": near term and while nursing she holds the den and relies on
/// packmates): a mother with young under the travel age ([`nursing`]) is a receiver by the
/// same rule as a carrier (hungry, leaner than the giver, a packmate, at the den, after the
/// begging pups), under the same switch, and her feedings are booked with the carriers'.
///
/// BONDS-STAY, **the order at the den** (Wrysk 2026-12-05, "1, pups then the mother then
/// wounded"; wolves: of regurgitations 81 % go to pups and 14 % to the breeding female): the
/// begging pups first (own young, then adoptees); then the hungry carriers and nursing mothers
/// leaner than the giver, the leanest first; then the wounded lying up, the hungriest first;
/// a sated pup last, only when none of these is fed. Before, the wounded and the carriers
/// shared one rank by leanness.
fn provision(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>) {
    // The rank of a sated pup in the order: after the begging pups (0, 1), the carriers and
    // nursing mothers (2) and the wounded (3).
    const SATED_PUP: u8 = 4;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let now = fauna.tick;
    for g in 0..fauna.animals.len() {
        let giver = fauna.animals[g];
        let Some(t) = table(fauna, &giver) else {
            continue;
        };
        if crate::social::dependent(&fauna.config, &giver) || !(t.provision_rate_per_s > 0.0) {
            continue;
        }
        // BONDS stage 1: by place — the giver's own den, whoever begs there.
        let Some(den) = den_of(fauna, giver.id) else {
            continue;
        };
        let rules = crate::bonds::Rules::of_body(&fauna.config, &giver);
        let (cx, cz) = centre(den, v);
        if distance(&giver, cx, cz, ring) > t.den_radius_m {
            continue;
        }
        let rate = t.provision_rate_per_s * giver.body * DT;
        // VH-PUPS: the pups of its pack at the den with room by `room`, in the order they are
        // fed: the begging ones (eating latch on); a sated one (latch off) only with
        // `sated_too` and only when no pup with room begs.
        // ECS-S8a: the pups as the lane has them.
        // VH-MEND: a grown packmate lying up there that wants food (eating latch on) is fed
        // after the begging pups, by the same paths, floors and ration; a sated pup only when
        // neither begs. BONDS-STAY (Wrysk 2026-12-05, "1, pups then the mother then
        // wounded"): the hungry carriers and nursing mothers come before the wounded.
        let order = |fauna: &crate::live::See<'_>, room: &dyn Fn(&FaunaCore, &Animal) -> f64, sated_too: bool| -> Vec<usize> {
            let lying_up = fauna.side.lying_up();
            let own_young = |p: &Animal| {
                rules.is_some_and(|r| fauna.side.bonds().get(&giver.id).and_then(|b| b.get(p.id, now, &r)).is_some_and(|b| b.kind == crate::bonds::BondKind::Young))
            };
            let mut ranked: Vec<((u8, f64, f64), usize)> = Vec::new();
            for (k, p) in fauna.animals.iter().enumerate() {
                let pup = p.id != giver.id && p.founder == giver.founder && crate::social::dependent(&fauna.config, p);
                let laid_up = p.id != giver.id && p.eating && !pup && packmate(fauna, giver.id, p.id) && lying_up.get(&p.id).is_some();
                // BONDS-CARRIER: a hungry grown packmate carrying a litter, ranked with the wounded;
                // BONDS-STAY: and a nursing mother.
                let carrier = t.tactics.feed_carrier
                    && p.id != giver.id
                    && !pup
                    && (p.reproduction.escrow.is_some() || nursing(fauna, p))
                    && hungry(&fauna.config, p)
                    // Only a carrier leaner than the giver (Wrysk 2026-12-04): a hound never
                    // drains itself for a better-off carrier.
                    && reserve_fraction(fauna, p) < reserve_fraction(fauna, &giver)
                    && packmate(fauna, giver.id, p.id);
                if !(pup || laid_up || carrier)
                    || (!sated_too && !p.eating && !carrier)
                    || distance(p, cx, cz, ring) > t.den_radius_m
                    || !(room(fauna, p) > 0.0)
                {
                    continue;
                }
                if laid_up || carrier {
                    // BONDS-STAY: the carriers and nursing mothers (rank 2), then the wounded
                    // (rank 3); a wounded carrier ranks as a carrier. Each the hungriest first
                    // (lowest reserve fraction, lowest id on a tie).
                    let rank = if carrier { 2 } else { 3 };
                    ranked.push(((rank, reserve_fraction(fauna, p), 0.0), k));
                    continue;
                }
                // PUP, the scramble: the strongest beggar first — the largest body, then the
                // fullest reserve (lowest id on a tie); else the hungriest, the lowest reserve
                // fraction (lowest id on a tie).
                let (a, b) = if t.provision_scramble {
                    let size = p.founder.map_or(p.body, |f| fauna.config.founder(f).size(p.body));
                    (-size, -reserve_fraction(fauna, p))
                } else {
                    (reserve_fraction(fauna, p), 0.0)
                };
                // BONDS stage 1: its own bonded young first, then any other (adoptees).
                let class = match (p.eating, own_young(p)) {
                    (true, true) => 0,
                    (true, false) => 1,
                    (false, _) => SATED_PUP,
                };
                ranked.push(((class, a, b), k));
            }
            if ranked.iter().any(|((class, _, _), _)| *class < SATED_PUP) {
                ranked.retain(|((class, _, _), _)| *class < SATED_PUP);
            }
            // Stable: equal keys keep the layer's order, the lowest id first.
            ranked.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            ranked.into_iter().map(|(_, k)| k).collect()
        };
        let stomach_room = |fauna: &FaunaCore, p: &Animal| -> f64 {
            let gut = p.founder.map(|f| fauna.config.founder(f).gut);
            gut.map_or(0.0, |gut| gut.capacity(p.body) - p.stomach.organic())
        };
        let held = giver.stomach.organic();
        if held > 0.0 {
            let order = order(&fauna.see(), &stomach_room, false);
            if order.is_empty() {
                continue;
            }
            // PUP: the giver's condition. Below `regurgitate_reserve_fraction` of its cap it
            // feeds itself first and keeps the meal.
            let condition = reserve_fraction(fauna, &giver);
            let surplus = condition >= t.provision_reserve_fraction;
            if condition < t.regurgitate_reserve_fraction {
                fauna.ledger_mut().provision_withheld_ticks += 1;
                continue;
            }
            // VH-PUPS: one return feeds several pups. The tick's ration goes down the order,
            // each pup taking what its stomach holds; what one cannot take passes to the next.
            let mut ration = rate.min(held);
            for k in order {
                let held = fauna.animals[g].stomach.organic();
                let amount = ration.min(held).min(stomach_room(fauna, &fauna.animals[k]));
                if !(amount > 0.0) {
                    continue;
                }
                let share = (amount / held).min(1.0);
                let mut moved = cubarium_voxel_flora::Taken::default();
                for food in crate::Food::ALL {
                    let pool = &mut fauna.animals[g].stomach.pools[food.index()];
                    let want = if share >= 1.0 { pool.organic } else { pool.organic * share };
                    let part = crate::step::take_from_pool(pool, want);
                    let to = &mut fauna.animals[k].stomach.pools[food.index()];
                    to.organic += part.organic;
                    to.mineral += part.mineral;
                    to.energy += part.energy;
                    moved.organic += part.organic;
                    moved.mineral += part.mineral;
                    moved.energy += part.energy;
                }
                ration -= moved.organic;
                let giver = fauna.animals[g].founder;
                let l = fauna.ledger_mut();
                if surplus {
                    l.pup_regurgitated_surplus += moved.organic;
                } else {
                    l.pup_regurgitated_lean += moved.organic;
                }
                l.regurgitated.organic += moved.organic;
                l.regurgitated.mineral += moved.mineral;
                l.regurgitated.energy += moved.energy;
                if let Some(f) = giver {
                    l.provision_by_founder[f.index()] += moved.organic;
                }
                if fed_as_carrier(fauna, k) {
                    let l = fauna.ledger_mut();
                    l.carrier_feeds += 1;
                    l.carrier_fed_organic += moved.organic;
                }
                if let Some(b) = fauna.animals[g].bout.as_mut() {
                    b.kind = b.kind.max(crate::BoutKind::Provisioning);
                }
                fed_care(fauna, g, k);
                crate::step::settle_full(fauna, k);
                if !(ration > 0.0) {
                    break;
                }
            }
            continue;
        }
        // The reserve fallback: pup reserve room and the giver's floor; it does not need the
        // pup's eating latch (repair 3 item 6). VH-PUPS: while a pup with room begs, a sated
        // one is passed over, and one return feeds several pups, the ration passing down the
        // order.
        let sc = crate::body::effective_config(&fauna.config, &giver);
        let floor = t.provision_reserve_fraction * sc.reserve_of(giver.body);
        if !(giver.reserve > floor) {
            continue;
        }
        let reserve_room = |fauna: &FaunaCore, p: &Animal| -> f64 {
            crate::body::effective_config(&fauna.config, p).reserve_of(p.body) - p.reserve
        };
        let eff = t.provision_efficiency.clamp(0.0, 1.0);
        if !(eff > 0.0) {
            continue;
        }
        let mut ration = rate.min(giver.reserve - floor);
        for k in order(&fauna.see(), &reserve_room, true) {
            let room = reserve_room(fauna, &fauna.animals[k]);
            let give = ration.min(fauna.animals[g].reserve - floor).min(room / eff);
            if !(give > 0.0) {
                continue;
            }
            let (given, received) = pass_reserve(fauna, g, k, give, eff);
            fed_care(fauna, g, k);
            ration -= given;
            fauna.ledger_mut().provision_given_organic += given;
            if let Some(f) = fauna.animals[g].founder {
                fauna.ledger_mut().provision_by_founder[f.index()] += given;
            }
            fauna.ledger_mut().provision_received_organic += received;
            if fed_as_carrier(fauna, k) {
                let l = fauna.ledger_mut();
                l.carrier_feeds += 1;
                l.carrier_fed_organic += received;
            }
            if !(ration > 0.0) {
                break;
            }
        }
    }
}

/// **A carrier** (BONDS-CARRIER): a grown body with an open gestation (a litter it carries).
fn carrying(config: &crate::FaunaConfig, a: &Animal) -> bool {
    a.reproduction.escrow.is_some() && !crate::social::dependent(config, a)
}

/// **A receiver booked with the carriers** (BONDS-CARRIER, BONDS-STAY): body `k` carrying a
/// litter, or a nursing mother ([`nursing`]).
fn fed_as_carrier(fauna: &crate::live::Cx<'_>, k: usize) -> bool {
    let a = fauna.animals[k];
    carrying(&fauna.config, &a) || nursing(fauna, &a)
}

/// **A tick of feeding** (BONDS stage 1, [`crate::bonds::on_feed`]): giver `g` fed dependent
/// `k` this tick, so both care slots grow as time together; nothing for a grown receiver (a
/// packmate lying up). The provisioning upkeep's serial stage.
fn fed_care(fauna: &mut crate::live::Cx<'_>, g: usize, k: usize) {
    let (giver, young) = (fauna.animals[g], fauna.animals[k]);
    if !crate::social::dependent(&fauna.config, &young) {
        return;
    }
    let Some(r) = crate::bonds::Rules::of_body(&fauna.config, &giver) else { return };
    let (Some(fg), Some(fy)) = (crate::bonds::familiar_after_s(&fauna.config, &giver), crate::bonds::familiar_after_s(&fauna.config, &young)) else {
        return;
    };
    let until = crate::social::care_until(&fauna.config, &young, fauna.tick);
    let now = fauna.tick;
    crate::bonds::on_feed(&mut fauna.side.bonds, &r, now, DT, (giver.id, fg), (young.id, fy), until);
}

/// **The reserve transfer** (the den's reserve fallback, shared with nursing,
/// [`crate::nurse`]): `give` organic out of body `g`'s reserve, which must hold it, with its
/// mineral and energy at the giver's own density; body `k` receives `eff` of it — organic
/// matter, mineral and energy alike — into its reserve, mineral and energy, and the rest is
/// respired: its organic matter booked respired, its energy as heat, its mineral shed to the
/// giver's gut, as every respiration sheds it. Returns the organic given and received; the
/// caller books its own readouts.
pub(crate) fn pass_reserve(fauna: &mut crate::live::Cx<'_>, g: usize, k: usize, give: f64, eff: f64) -> (f64, f64) {
    let taken = crate::step::take_from_reserve(&mut fauna.animals[g], give);
    let lost_organic = taken.organic * (1.0 - eff);
    let lost_mineral = taken.mineral * (1.0 - eff);
    let lost_energy = taken.energy * (1.0 - eff);
    {
        let p = &mut fauna.animals[k];
        p.reserve += taken.organic - lost_organic;
        p.mineral += taken.mineral - lost_mineral;
        p.energy += taken.energy - lost_energy;
    }
    fauna.animals[g].gut.mineral += lost_mineral;
    crate::step::book_provision_loss(fauna.ledger_mut(), lost_organic, lost_energy);
    (taken.organic, taken.organic - lost_organic)
}

/// Whether body `i` wants to sleep now: out of its activity phase, not in an emergency and
/// not a hound kept up by its hunger ([`stays_up`]) — the circadian stage's own reading for
/// an awake body (the satiated rest went with the minimal gut).
pub(crate) fn wants_rest(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, clock_on: bool, daylight: f64) -> bool {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    if a.founder.is_none() {
        return false;
    }
    crate::step::off_phase(fauna, i, clock_on, daylight) && !a.emergency && !stays_up(fauna, view, a)
}

/// **Whether hound `a` stays up (or wakes) out of its hours for food** (BONDS-GORGE, Wrysk
/// 2026-12-05: "gorge then rest like wolves do"): it gets up to look for food ([`searches`]),
/// or its appetite is open ([`hungry`]) and there is food for it — its mouth on a usable
/// carcass ([`crate::hunt::mouth_on_carcass`]) or a meal it knows of
/// ([`crate::pack::tactics::meal_known`]: the carcass its memory holds, one its senses hold,
/// carrion it smells and would follow, a packmate's feast howl) — so a meal is gone to and
/// eaten to full whatever its reserve, and it rests after (BONDS-GORGE-FIX: the reserve line
/// stops a roam to find food, never a walk to food that is there). The circadian stage and
/// [`wants_rest`] read it.
pub(crate) fn stays_up(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal) -> bool {
    let see = fauna.see();
    if searches(&see.config, a) {
        return true;
    }
    let Some(f) = a.founder.filter(|_| hungry(&see.config, a)) else {
        return false;
    };
    let phys = see.config.founder(f);
    crate::hunt::mouth_on_carcass(&see.remains, view, a, &phys.body_at(a.body), phys.dead_left(f)) || tactics::meal_known(&see, view, a)
}

/// **Whether hound `a` gets up to look for food** (BONDS-GORGE, Wrysk 2026-12-05: "gorge then
/// rest like wolves do"; with 2026-12-04's "reserves dont generally correspond to how hungry
/// something is"): a grown hound of a pack lineage in its emergency, or one whose stomach
/// wants food ([`hungry`]) and whose reserve says it is worth getting up for — the reserve
/// less what it holds back (`1 −` [`crate::step::hunger`]) under `pack.tactics.search_reserve`
/// of its cap. Such a hound stays up or wakes out of its hours ([`stays_up`]) and its search
/// patrols ([`crate::pack::tactics`]: BONDS-GORGE-FIX, this alone gates the patrol, not the
/// heuristic's feed); a hungry hound above the line patrols nowhere, and out of its hours
/// rests on its empty stomach unless a meal is there for it ([`stays_up`]).
pub(crate) fn searches(config: &crate::FaunaConfig, a: &Animal) -> bool {
    let Some((f, t)) = a.founder.and_then(|f| config.founder(f).pack.map(|t| (f, t))) else {
        return false;
    };
    if !grown_hound(config, a) {
        return false;
    }
    a.emergency || (hungry(config, a) && 1.0 - crate::step::hunger(a, &config.founder(f).core) < t.tactics.search_reserve)
}

/// **A hungry hound** (BONDS-PATROL, Wrysk 2026-12-04: "reserves dont generally correspond
/// to how hungry something is"): a grown body of a pack lineage whose appetite is open — its
/// eating latch on, or its stomach at or under the line the latch goes on at
/// (`gut.s_start · K`, [`crate::Gut::s_start`]), which a sleeper's latch cannot reach. Its
/// stomach, not its reserve, says it wants food: it eats, may switch its eating latch on out
/// of its hours, is fed at the den as a carrier ([`provision`]) and does not read as abundant
/// ([`crate::bonded`]). Whether it gets up to look for food is [`searches`] (BONDS-GORGE): its
/// reserve decides that. A pup (a dependent) and a body of no pack lineage are never hungry
/// by this rule.
pub(crate) fn hungry(config: &crate::FaunaConfig, a: &Animal) -> bool {
    let Some(f) = a.founder.filter(|_| grown_hound(config, a)) else {
        return false;
    };
    let phys = config.founder(f);
    a.eating || a.stomach.organic() <= phys.gut.s_start(crate::step::hunger(a, &phys.core)) * phys.gut.capacity(a.body)
}

/// The node pack body `a` starts its way home from on `graph`, with the steps to it: its
/// own node (within its disc's radius, no steps), else the entry of a short walk onto the
/// graph (`pit_search_m`, PIT). `None`: off the graph with no way onto it.
fn home_node(view: &VoxelView<'_>, graph: &crate::encounter::RouteGraph, phys: &crate::FounderPhysiology, t: &Pack, a: &Animal) -> Option<(usize, u32)> {
    let v = view.config.voxel_m;
    let geometry = phys.body_at(a.body);
    let h = phys.active_hunter()?;
    let (radius, _) = node_radii(&geometry, &h, v);
    match stand_node(view, graph, phys, a) {
        Some(from) => Some((from, 0)),
        None => {
            let reach = (t.pit_search_m / v).ceil().min(f64::from(u32::MAX)) as u32;
            let (_, entry, steps) = graph.way_on_path(view, a.site, (a.pose.x, a.pose.z),
                geometry.footprint_radius(), geometry.headroom_voxels(v), phys.step_limits(v),
                phys.wade_depth_m(&geometry), radius, reach)?;
            Some((entry, steps))
        }
    }
}

/// VH-TEACH: **whether pack body `a` knows a walking way home** — it is at its den (on the
/// den's level within `rest_radius_m`, where [`must_walk_home`] stops), or its pack's den
/// route field holds the node it starts from ([`home_node`], the field [`must_walk_home`]
/// reads). Its knowledge of the ground it walks, read only: the lineage's route graph as last
/// built and the field [`warm_den_paths`] keeps current; neither built yet reads no way. Not
/// the walk's reserve check: the brain reads its reserve on its own channel. The Veilhound's
/// `Reach.den` sense: the tactic sends a sated hound home only along such a way and rests
/// one with none where it stands, which no other channel told apart.
pub(crate) fn den_way(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, view: &VoxelView<'_>) -> bool {
    let fauna = &fauna.see();
    let (Some(t), Some(founder)) = (table(fauna, a), a.founder) else {
        return false;
    };
    if crate::social::dependent(&fauna.config, a) {
        return false;
    }
    let Some(den) = den_of(fauna, a.id) else {
        return false;
    };
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (cx, cz) = centre(den, v);
    if a.site.y == den.y && distance(a, cx, cz, ring) <= t.rest_radius_m.min(t.den_radius_m) {
        return true;
    }
    let phys = fauna.config.founder(founder);
    let Some(graph) = fauna.pack_routes.get(&founder.index()).map(crate::RouteCache::graph) else { return false };
    let Some(to) = graph.face(den) else { return false };
    let Some(path) = fauna.den_paths.get(&den_key(den)).filter(|p| p.holds(graph, to)) else {
        return false;
    };
    home_node(view, graph, phys, &t, a).is_some_and(|(from, _)| path.field.contains_key(&from))
}

/// VH-TEACH: every den's route field ([`Fauna::den_path`]; BONDS stage 1: every den a grown
/// body of a pack lineage holds) brought up to its lineage's route graph as last built, before
/// a controller stage's observations read it ([`den_way`]). It never builds or rebuilds a graph
/// (their schedule is the tactic's), and the field it caches is the one [`Fauna::den_path`]
/// would compute for the same graph and den node, so no rule reads anything different.
pub(crate) fn warm_den_paths(fauna: &mut crate::live::Cx<'_>) {
    let mut dens: Vec<(crate::Founder, Site)> = fauna
        .animals
        .iter()
        .filter(|a| a.founder.is_some_and(|f| fauna.config.founder(f).pack.is_some()) && !crate::social::dependent(&fauna.config, a))
        .filter_map(|a| Some((a.founder?, den_of(fauna, a.id)?)))
        .collect();
    dens.sort_unstable_by_key(|(f, d)| (f.index(), den_key(*d)));
    dens.dedup();
    for (lineage, den) in dens {
        let Some(graph) = fauna.pack_routes.get(&lineage.index()).map(|c| c.graph().clone()) else { continue };
        let Some(goal) = graph.face(den) else { continue };
        if fauna.den_paths.get(&den_key(den)).is_some_and(|p| p.holds(&graph, goal)) {
            continue;
        }
        fauna.route_field(crate::FieldCache::Den, &graph, den_key(den), goal, u32::MAX);
    }
}

/// Both the circadian gate and the post-meal tactic use this route/reserve decision.
pub(crate) fn must_walk_home(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>) -> bool {
    home_trip(fauna, i, view, true) == Home::Walk
}

/// A grown pack body's trip home ([`home_trip`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Home {
    /// At its den: on the den's level within `rest_radius_m` (capped by `den_radius_m`).
    At,
    /// Off it, with a way home on its route graph (and, budgeted, the reserve for the walk).
    Walk,
    /// No trip: a pup, a brain, no den, no way, a flooded den, or (budgeted) too lean.
    NoWay,
}

/// **The trip home** of grown pack body `i` (its heuristic's): at its den, a walk there, or
/// none. With `budget` the walk is only one its reserve pays for (`home_reserve_share` of the
/// reserve over `wake_hunger`'s line, [`must_walk_home`]); VH-MEND, a hound lying up walks home
/// without it ([`crate::pack::tactics`]'s lie-up): at the den is where its packmates feed it.
pub(crate) fn home_trip(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, budget: bool) -> Home {
    let a = fauna.animals[i];
    let Some(t) = table(fauna, &a) else {
        return Home::NoWay;
    };
    if crate::social::dependent(&fauna.config, &a) || fauna.controllers.layer(a.id) != crate::Layer::Heuristic {
        return Home::NoWay;
    }
    // BONDS stage 1: a hound with no den rests in the field.
    let Some(den) = den_of(fauna, a.id) else {
        return Home::NoWay;
    };
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (cx, cz) = centre(den, v);
    if a.site.y == den.y && distance(&a, cx, cz, ring) <= t.rest_radius_m.min(t.den_radius_m) {
        fauna.animals[i].homing_ticks = 0;
        return Home::At;
    }
    let founder = a.founder.expect("a pack lineage");
    let phys = *fauna.config.founder(founder);
    let geometry = phys.body_at(a.body);
    let graph = fauna.pack_routes(view, founder);
    let Some(to) = graph.face(den) else { return Home::NoWay };
    let Some((from, recovery_steps)) = home_node(view, &graph, &phys, &t, &a) else { return Home::NoWay };
    if flooded(view, &phys, &t, den) {
        return Home::NoWay;
    }
    let (_, field) = fauna.den_path(view, founder, den_key(den), to);
    let Some(&steps) = field.get(&from) else { return Home::NoWay };
    // Include travel inside both end cells, so sharing a route node is not free.
    let offset = if recovery_steps == 0 { distance(&a, graph.centre(from).0, graph.centre(from).1, ring) } else { 0.0 };
    let metres = f64::from(steps.saturating_add(recovery_steps)) * v + offset;
    let cruise = phys.cruise_body_lengths_per_s * geometry.length_m;
    let pregnancy = if a.reproduction.escrow.is_some() { phys.core.reproduction.gestation_upkeep_factor } else { 1.0 };
    let cost = metres / cruise.max(f64::EPSILON) * a.body
        * (phys.core.maintenance_per_s * pregnancy + phys.motor_respiration_per_s);
    let cap = phys.core.reserve_of(a.body);
    let usable = (a.reserve - (1.0 - phys.wake_hunger) * cap).max(0.0);
    if budget && (cost > t.home_reserve_share.clamp(0.0, 1.0) * usable || usable <= 0.0) {
        return Home::NoWay;
    }
    fauna.animals[i].homing_ticks = a.homing_ticks.saturating_add(1);
    Home::Walk
}

/// **DEN-FLOOD**: whether standing water on `site` floods a den of a pack lineage `phys`
/// with table `t`: deeper than [`Pack::den_flood_wade_fraction`] of its adult's wade depth.
pub(crate) fn flooded(view: &VoxelView<'_>, phys: &crate::FounderPhysiology, t: &Pack, site: Site) -> bool {
    let limit = t.den_flood_wade_fraction.max(0.0) * phys.wade_depth_m(&phys.adult_body());
    view.water_depth_m(i64::from(site.x), site.y, site.z) > limit
}

/// **Whether den `d` is usable to grown body `a`** (DEN-FLOOD and its reach): dry, and on the
/// walking component of `graph` that `a` stands on (or `a` stands on no node). The test a den
/// held fails before [`renew_dens`] replaces it, and the one a den must pass to be adopted
/// ([`crate::bonded::dens`]), so an adopted den is never one the next pass replaces.
pub(crate) fn den_usable(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, graph: &crate::encounter::RouteGraph, a: &Animal, d: Site) -> bool {
    let fauna = &fauna.see();
    let Some(f) = a.founder else { return false };
    let phys = fauna.config.founder(f);
    let Some(t) = phys.pack else { return false };
    if flooded(view, phys, &t, d) {
        return false;
    }
    let reach = anchor_node(fauna, graph, a, view).map(|n| graph.components[n]);
    let den_k = graph.face(d).map(|i| graph.components[i]);
    reach.is_none() || den_k == reach
}

/// The node adult `a` is on in `graph`, as the trip home finds it ([`must_walk_home`]):
/// [`stand_node`]. A body lying against a wall stands on a face the disc rule leaves out of
/// the graph; it is still on its range.
fn anchor_node(fauna: &(impl crate::live::AsSee + ?Sized), graph: &crate::encounter::RouteGraph, a: &Animal, view: &VoxelView<'_>) -> Option<usize> {
    let fauna = &fauna.see();
    stand_node(view, graph, fauna.config.founder(a.founder?), a)
}

/// **VH-WAYHOME, the node pack body `a` stands on** in its lineage's `graph`, for every
/// question of its way home (the trip home, its den's reach, its litter's way, the way home
/// itself): [`crate::encounter::RouteGraph::node_under`] for its own body — its own face's
/// node, else the nearest within its disc's radius that its motor walks to — never a node on
/// an island ([`crate::encounter::RouteGraph::island`]). The plain
/// [`crate::encounter::RouteGraph::node_near`] took its own face whenever that was a node:
/// in seed 1's terrarium-wide world both grown Veilhounds and the four pups each stood on a
/// node with no edge (a face its disc stands clear on, no step from it passing), a voxel off
/// the den's own component, so each read a walking component of one face holding no den:
/// no way home, the pups stood for good and a starving hound pressed a wall for two hours.
pub(crate) fn stand_node(view: &VoxelView<'_>, graph: &crate::encounter::RouteGraph, phys: &crate::FounderPhysiology, a: &Animal) -> Option<usize> {
    let v = view.config.voxel_m;
    let g = phys.body_at(a.body);
    let r = g.footprint_radius();
    let cols = if r.is_finite() && v > 0.0 { (r / v).ceil().max(0.0) as u32 } else { 0 };
    graph.node_under(view, a.site, (a.pose.x, a.pose.z), r, g.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&g), cols)
}

/// The grown bodies of pack lineages with a den, as `(body, lineage, den)` in id order (the
/// den diagnostics' and [`renew_dens`]' set).
fn denned(fauna: &crate::live::See<'_>) -> Vec<(Animal, crate::Founder, Site)> {
    fauna
        .animals
        .iter()
        .filter(|a| !crate::social::dependent(&fauna.config, a))
        .filter_map(|a| {
            let f = a.founder?;
            fauna.config.founder(f).pack?;
            Some((*a, f, den_of(fauna, a.id)?))
        })
        .collect()
}

/// **DEN-REACH, a diagnostic**: each grown body with a den as `(group, body, on its lineage's
/// route graph, in its den's walking component there, a known way home)` — the last
/// [`den_way`]'s answer. BONDS stage 1: `group` is its read-out group's label
/// ([`crate::social::groups`]), its own id when it is in none. Read only, from the route graph
/// and den fields as last built (neither built yet reads off the graph and no way); it changes
/// nothing a run does.
pub fn den_reach_census(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<(u64, u64, bool, bool, bool)> {
    let fauna = &fauna.see();
    let groups = read_out_of(fauna);
    let mut out = Vec::new();
    for (a, lineage, den) in denned(fauna) {
        let graph = fauna.pack_routes.get(&lineage.index()).map(|c| c.graph().clone());
        let node = graph.as_ref().and_then(|g| anchor_node(fauna, g, &a, view));
        let with_den = match (&graph, node) {
            (Some(g), Some(n)) => g.face(den).is_some_and(|d| g.components[d] == g.components[n]),
            _ => false,
        };
        out.push((groups.group_of(a.id).unwrap_or(a.id), a.id, node.is_some(), with_den, den_way(fauna, &a, view)));
    }
    out
}

/// **The read-out of `fauna`'s groups** ([`crate::social::read_out`]) from any view of it (a
/// lane's or a frozen one), for the edits and the diagnostics; never per tick.
pub(crate) fn read_out_of(fauna: &(impl crate::live::AsSee + ?Sized)) -> crate::social::ReadOut {
    let fauna = &fauna.see();
    let seats: Vec<crate::social::Seat<'_>> = fauna
        .animals
        .iter()
        .filter_map(|a| {
            Some(crate::social::Seat {
                id: a.id,
                dependent: crate::social::dependent(&fauna.config, a),
                mother: a.mother,
                bonds: fauna.side.bonds().get(&a.id),
                rules: crate::bonds::Rules::of_body(&fauna.config, a)?,
            })
        })
        .collect();
    crate::social::read_out(&seats, fauna.tick)
}

/// The distinct dens of `denned`, each with its holders, in den order.
fn by_den(denned: &[(Animal, crate::Founder, Site)]) -> Vec<(crate::Founder, Site, Vec<Animal>)> {
    let mut out: Vec<(crate::Founder, Site, Vec<Animal>)> = Vec::new();
    for (a, f, d) in denned {
        match out.iter_mut().find(|(g, e, _)| g == f && e == d) {
            Some(x) => x.2.push(*a),
            None => out.push((*f, *d, vec![*a])),
        }
    }
    out.sort_by_key(|(f, d, _)| (f.index(), den_key(*d)));
    out
}

/// **DEN-REACH, a diagnostic**: per den (BONDS stage 1: per den held, not per pack), one line:
/// its component, its dependants, and for each walking component holding grown holders: the
/// holders, the component's faces, and of those within `den_search_m` of its first holder, how
/// many are dry and how many dry and not foreign ground to it (the candidates). Read only,
/// from the route graph as last built.
pub fn den_reach_components(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<String> {
    let fauna = &fauna.see();
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let mut out = Vec::new();
    for (lineage, den, holders) in by_den(&denned(fauna)) {
        let Some(t) = fauna.config.founder(lineage).pack else { continue };
        let Some(graph) = fauna.pack_routes.get(&lineage.index()).map(|c| c.graph().clone()) else { continue };
        let phys = *fauna.config.founder(lineage);
        let pups = crate::bonded::brood_at(fauna, lineage, den).iter().filter(|(b, c)| b != c).count();
        let on: Vec<(Animal, usize)> = holders.iter().filter_map(|a| anchor_node(fauna, &graph, a, view).map(|i| (*a, i))).collect();
        let den_k = graph.face(den).map(|i| graph.components[i]);
        let mut line = format!("den=({},{},{}) den_k={:?} wet={} pups={pups} on={}",
            den.x, den.y, den.z, den_k, flooded(view, &phys, &t, den), on.len());
        let mut ks: Vec<crate::encounter::ComponentId> = Vec::new();
        for (_, n) in &on {
            let k = graph.components[*n];
            if !ks.contains(&k) { ks.push(k); }
        }
        for k in ks {
            let members = on.iter().filter(|(_, n)| graph.components[*n] == k).count();
            let faces = graph.components.iter().filter(|&&c| c == k).count();
            let anchor = on.iter().find(|(_, n)| graph.components[*n] == k).map(|(a, _)| *a).expect("a holder");
            let near: Vec<Site> = graph.faces.iter().enumerate()
                .filter(|(i, s)| graph.components[*i] == k
                    && distance(&anchor, centre(**s, v).0, centre(**s, v).1, ring) <= t.den_search_m)
                .map(|(_, s)| *s).collect();
            let dry: Vec<Site> = near.iter().copied().filter(|s| !flooded(view, &phys, &t, *s)).collect();
            let cand = dry.iter().filter(|s| !foreign_to(fauna, &anchor, **s, view)).count();
            line += &format!(" | k={k} members={members} faces={faces} near={} dry={} candidates={cand} anchor=({:.1},{:.1},site y={})",
                near.len(), dry.len(), anchor.pose.x, anchor.pose.z, anchor.site.y);
        }
        out.push(line);
    }
    out
}

/// **DEN-REACH, a diagnostic**: the route-graph faces of each den's lineage within `cols`
/// columns of it, one `x,z: y/k ...` entry per column (`k` its walking component; `~` marks a
/// flooded face), and where each grown holder stands. Read only.
pub fn den_reach_map(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, cols: u32) -> Vec<String> {
    let fauna = &fauna.see();
    let w = i64::from(view.config.width);
    let mut out = Vec::new();
    for (lineage, den, holders) in by_den(&denned(fauna)) {
        let Some(t) = fauna.config.founder(lineage).pack else { continue };
        let Some(graph) = fauna.pack_routes.get(&lineage.index()).map(|c| c.graph().clone()) else { continue };
        let phys = *fauna.config.founder(lineage);
        let c = i64::from(cols);
        let mut cells: std::collections::BTreeMap<(i64, i64), Vec<String>> = Default::default();
        for (i, f) in graph.nodes().map(|i| (i, &graph.faces[i])) {
            let dx = (i64::from(f.x) - i64::from(den.x)).rem_euclid(w);
            let dx = if dx > w / 2 { dx - w } else { dx };
            let dz = i64::from(f.z) - i64::from(den.z);
            if dx.abs() > c || dz.abs() > c { continue; }
            let wet = if flooded(view, &phys, &t, *f) { "~" } else { "" };
            cells.entry((dz, dx)).or_default().push(format!("{}/{}{wet}", f.y, graph.components[i]));
        }
        out.push(format!("den=({},{},{})", den.x, den.y, den.z));
        for ((dz, dx), fs) in cells {
            out.push(format!("  x={} z={}: {}", (i64::from(den.x) + dx).rem_euclid(w), i64::from(den.z) + dz, fs.join(" ")));
        }
        for a in &holders {
            let n = anchor_node(fauna, &graph, a, view);
            out.push(format!("  member {} site=({},{},{}) pose=({:.2},{:.2}) node_k={:?}", a.id, a.site.x, a.site.y, a.site.z,
                a.pose.x, a.pose.z, n.map(|n| graph.components[n])));
        }
    }
    out
}

/// **DEN-REACH, a diagnostic**: each grown body with a den, its walking component on its
/// lineage's route graph as last built (`None` off it), with its site, centre and mobility.
/// Read only.
pub fn den_reach_member_components(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<(u64, Option<crate::encounter::ComponentId>, Site, (f64, f64), String)> {
    let fauna = &fauna.see();
    let mut out = Vec::new();
    for (a, lineage, _) in denned(fauna) {
        let Some(graph) = fauna.pack_routes.get(&lineage.index()).map(|c| c.graph().clone()) else { continue };
        let k = anchor_node(fauna, &graph, &a, view).map(|n| graph.components[n]);
        out.push((a.id, k, a.site, (a.pose.x, a.pose.z), format!("{:?}/{:?}", a.mobility, a.state)));
    }
    out
}

/// **Whether face `s` is foreign ground to body `a`** (BONDS stage 1, [`crate::marks::Ground`]):
/// fresh marks of others there and none of its own or its packmates', read through its own
/// bonds. Never for a lineage with no social table.
pub(crate) fn foreign_to(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, s: Site, view: &VoxelView<'_>) -> bool {
    foreign_at(fauna, a, centre(s, view.config.voxel_m), view)
}

/// **Whether the point `(x, z)` is foreign ground to body `a`**: [`foreign_to`] read at the mark
/// cell holding the point (BONDS-BATCH3: the patrol's candidate places, which are points).
pub(crate) fn foreign_at(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, (x, z): (f64, f64), view: &VoxelView<'_>) -> bool {
    let fauna = &fauna.see();
    let Some(r) = crate::bonds::Rules::of_body(&fauna.config, a) else { return false };
    let v = view.config.voxel_m;
    let cell = crate::marks::MarkCell::at(x, z, f64::from(view.config.width) * v, r.social.mark_cell_m);
    fauna.marks.classify(&r, cell, fauna.tick, a.id, fauna.side.bonds().get(&a.id)).is_foreign()
}

/// **Whether face `s` is unmarked to the pair `a`, `b`** (BONDS stage 1, a pair settling): no
/// fresh mark there of a body other than the two.
fn unmarked_to_pair(fauna: &crate::live::See<'_>, r: &crate::bonds::Rules, (a, b): (u64, u64), s: Site, view: &VoxelView<'_>) -> bool {
    fresh_markers(&fauna.marks, r, fauna.tick, s, view).all(|m| m == a || m == b)
}

/// **The markers of the fresh marks on face `s`'s cell** at tick `now` (BONDS stage 1): marks
/// whose fade is above `mark_fresh`, in the cell's order. Shared by a pair settling and by
/// founding ([`crate::Fauna::fresh_markers_at`]).
pub(crate) fn fresh_markers<'m>(marks: &'m crate::marks::MarkField, r: &crate::bonds::Rules, now: u64, s: Site, view: &VoxelView<'_>) -> impl Iterator<Item = u64> + 'm {
    let v = view.config.voxel_m;
    let (x, z) = centre(s, v);
    let cell = crate::marks::MarkCell::at(x, z, f64::from(view.config.width) * v, r.social.mark_cell_m);
    let fresh = r.social.mark_fresh;
    marks.read(r, cell, now).filter(move |&(_, fade)| fade > fresh).map(|(m, _)| m.marker)
}

/// **The dens kept usable** (BONDS stage 1, the bond plan §2 "Home and den"; per body, not per
/// pack), for every grown body of a lineage with a social table, in id order:
/// 1. **The den follows the litter** ([`litter_den`]): a carer whose dependent young (its own
///    care ties) all stand outside `den_radius_m` of its den, with no wading way home, moves
///    its den to them.
/// 2. **A den flooded or out of its walking reach** is replaced by the best face
///    ([`crate::den_quality`], then the nearest, then the lowest site) on its walking component
///    within `den_search_m` of it, dry and never on foreign ground ([`foreign_to`]). A dry den
///    with dependants in it stays: a litter can't follow a move.
/// 3. **A pair settles** (checked every `pair_check_s`): a mated pair whose lower id has no
///    den takes the best dry face on unmarked ground (no fresh mark of a body outside the
///    pair) within `den_search_m` of its lower id, which adopts it; its mate follows by the
///    mate rule ([`crate::bonded::dens`]). A pair whose den holds another pair's brood stays
///    (BONDS-DENS, one active den per litter, Wrysk 2026-12-05), unless it **breeds apart**
///    ([`crate::bonded::ready_apart`]: ready to conceive, both mates in abundance): then its
///    lower id founds a den the same way (BONDS-SECOND, Wrysk 2026-12-05).
///
/// Each body writes only its own den, in body order.
pub(crate) fn renew_dens(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, glowcap: &cubarium_voxel_flora::SpeciesConfig) {
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let now = fauna.tick;
    let bodies: Vec<Animal> = fauna
        .animals
        .iter()
        .filter(|a| !crate::social::dependent(&fauna.config, a) && crate::bonds::Rules::of_body(&fauna.config, a).is_some() && table(fauna, a).is_some())
        .copied()
        .collect();
    for a in bodies {
        let lineage = a.founder.expect("a lineage");
        let phys = *fauna.config.founder(lineage);
        let t = phys.pack.expect("a pack table");
        let r = crate::bonds::Rules::of_body(&fauna.config, &a).expect("a social table");
        let den = den_of(fauna, a.id);
        let graph = fauna.pack_routes(view, lineage);
        let best = |fauna: &crate::live::Cx<'_>, ok: &dyn Fn(&crate::live::See<'_>, Site) -> bool| -> Option<Site> {
            let see = crate::live::AsSee::see(fauna);
            let node = anchor_node(&see, &graph, &a, view)?;
            let k = graph.components[node];
            graph
                .nodes_around((a.pose.x, a.pose.z), t.den_search_m)
                .filter(|&i| graph.components[i] == k)
                .map(|i| graph.faces[i])
                .filter(|s| !flooded(view, &phys, &t, *s) && distance(&a, centre(*s, v).0, centre(*s, v).1, ring) <= t.den_search_m && ok(&see, *s))
                .min_by(|x, y| crate::den_quality(view, glowcap, *x, &t).compare(crate::den_quality(view, glowcap, *y, &t))
                    .then(distance(&a, centre(*x, v).0, centre(*x, v).1, ring).total_cmp(&distance(&a, centre(*y, v).0, centre(*y, v).1, ring)))
                    .then(x.cmp(y)))
        };
        let mut moved: Option<Site> = None;
        if let Some(d) = den {
            // 1. The den follows the litter.
            if let Some(to) = litter_den(fauna, view, glowcap, &graph, &a, d, &t, &phys) {
                moved = Some(to);
            } else {
                // 2. Flooded or out of reach.
                let see = crate::live::AsSee::see(fauna);
                let wet = flooded(view, &phys, &t, d);
                let usable = den_usable(&see, view, &graph, &a, d);
                let litter_in = !wet && crate::bonded::brood_at(&see, lineage, d).iter().any(|(b, c)| b != c);
                if !usable && !litter_in {
                    moved = best(fauna, &|see, s| !foreign_to(see, &a, s, view));
                }
            }
        }
        // 3. A pair settles. (BONDS-DENS, 2026-12-05: a pair whose den holds another pair's
        // brood no longer leaves it: one active den per litter, so it stays at the litter's den.
        // BONDS-SECOND, 2026-12-05: unless the pair breeds apart, ready to conceive in real
        // abundance: then it founds its own.)
        let every = cubarium_voxel::ticks_at_least_one(r.social.pair_check_s);
        if moved.is_none() && a.id % every == now % every {
            if let Some(m) = crate::bonded::living_mate(fauna, a.id).filter(|&m| m > a.id) {
                // `None`: it stays. `Some(broods)`: it founds, never on a den holding another
                // pair's brood (`broods` empty for a pair with no den).
                let found = match den {
                    None => Some(crate::bonded::Broods::default()),
                    Some(d) => {
                        let see = crate::live::AsSee::see(fauna);
                        crate::bonded::ready_apart(&see, &a, (view.year(), view.dry_season_clock())).and_then(|_| {
                            let broods = crate::bonded::broods(&see);
                            (crate::bonded::other_brood(&see, &a, m, &broods) && crate::bonded::foreign_brood(&broods, lineage.index(), d, [a.id, m])).then_some(broods)
                        })
                    }
                };
                if let Some(broods) = found {
                    let pair = [a.id, m];
                    moved = best(fauna, &|see, s| unmarked_to_pair(see, &r, (a.id, m), s, view) && !crate::bonded::foreign_brood(&broods, lineage.index(), s, pair));
                }
            }
        }
        if let Some(to) = moved.filter(|&to| Some(to) != den) {
            fauna.side.place_memory.entry(a.id).or_default().set_den(Some(to), now);
            fauna.ledger_mut().dens_taken += 1;
        }
    }
}

/// **VH-LITTER, the den follows its litter** (BONDS stage 1: per carer): `Some(face)` when
/// carer `a`, whose den is `den`, has dependent young (its own care ties) and none of them
/// stands within `den_radius_m` of the den, so provisioning there ([`provision`]) reaches
/// none. The face is a dry route-graph face, not foreign ground to the carer, that holds the
/// most of them within `den_radius_m`, then the best den ([`crate::den_quality`]), then the
/// nearest to one, then the lowest site. `None` (the den stays) with one at the den, none, or
/// no such face. The probe's litter (VH-LITTER, 2026-10-15) was born 17 m from a den that had
/// just moved, across water deeper than a pup wades; its pups stood at the shore and starved
/// while the pack, fed, rested at the den.
#[allow(clippy::too_many_arguments)]
pub(crate) fn litter_den(
    fauna: &(impl crate::live::AsSee + ?Sized),
    view: &VoxelView<'_>,
    glowcap: &cubarium_voxel_flora::SpeciesConfig,
    graph: &crate::encounter::RouteGraph,
    carer: &Animal,
    den: Site,
    t: &Pack,
    phys: &crate::FounderPhysiology,
) -> Option<Site> {
    let fauna = &fauna.see();
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let r = crate::bonds::Rules::of_body(&fauna.config, carer)?;
    let now = fauna.tick;
    let young: Vec<u64> = fauna.side.bonds().get(&carer.id)?
        .live(now, &r)
        .filter(|b| b.kind == crate::bonds::BondKind::Young && b.dependent_care(now))
        .map(|b| b.peer)
        .collect();
    let pups: Vec<&Animal> = young.iter().filter_map(|&y| fauna.animal_by_id(y)).filter(|p| crate::social::dependent(&fauna.config, p)).collect();
    let (dx, dz) = centre(den, v);
    if pups.is_empty() || pups.iter().any(|p| distance(p, dx, dz, ring) <= t.den_radius_m) {
        return None;
    }
    // A litter on its way home keeps the den (PIT: a pup away walks home round a pit). Read
    // at the litter cadence (`Pack::route_refresh_s`), not every tick.
    let every = cubarium_voxel::ticks_at_least_one(t.route_refresh_s);
    if fauna.tick % every != 0 || litter_walks_home(view, graph, den, &pups, phys) {
        return None;
    }
    let pick = |faces: &mut dyn Iterator<Item = Site>| {
        let mut best: Option<(usize, crate::DenQuality, f64, Site)> = None;
        for s in faces {
            let (x, z) = centre(s, v);
            let near = pups.iter().map(|p| distance(p, x, z, ring)).fold(f64::INFINITY, f64::min);
            if !(near <= t.den_radius_m) {
                continue;
            }
            if flooded(view, phys, t, s) || foreign_to(fauna, carer, s, view) {
                continue;
            }
            let held = pups.iter().filter(|p| distance(p, x, z, ring) <= t.den_radius_m).count();
            let q = crate::den_quality(view, glowcap, s, t);
            let better = best.as_ref().is_none_or(|(bh, bq, bn, bs)| {
                held.cmp(bh).reverse().then(q.compare(*bq)).then(near.total_cmp(bn)).then(s.cmp(bs)) == std::cmp::Ordering::Less
            });
            if better {
                best = Some((held, q, near, s));
            }
        }
        best.map(|(_, _, _, s)| s)
    };
    // PATH-S6: only the nodes within `den_radius_m` of a pup, read off the columns about
    // each, each once (the pick is a strict order, so the same as the scan of every node).
    let mut near: Vec<usize> = pups.iter().flat_map(|p| graph.nodes_around((p.pose.x, p.pose.z), t.den_radius_m)).collect();
    near.sort_unstable();
    near.dedup();
    pick(&mut near.into_iter().map(|i| graph.faces[i]))
}

/// VH-LITTER: whether a pup of `pups` has a walking way to `den` on the lineage's route
/// `graph` that keeps out of water deeper than a pup wades. The graph is built for the grown
/// body, which wades twice as deep as a newborn: the probe's pups, routed home across a pond
/// an adult wades, stopped at its shore for good. The litter's shallowest wade decides
/// ([`litter_wade_m`], PUP-HOME: the depth its way home keeps to, so a litter that cannot walk
/// home is the one [`way_home`] stands); a pup off the graph has no way.
fn litter_walks_home(view: &VoxelView<'_>, graph: &crate::encounter::RouteGraph, den: Site, pups: &[&Animal], phys: &crate::FounderPhysiology) -> bool {
    let Some(to) = graph.face(den) else { return false };
    let Some(wade) = litter_wade_m(phys, pups.iter().copied()) else { return false };
    let starts: Vec<usize> = pups.iter().filter_map(|p| stand_node(view, graph, phys, p)).collect();
    if starts.is_empty() {
        return false;
    }
    let field = wading_field(view, graph, to, wade);
    starts.iter().any(|k| field.contains_key(k))
}

/// **PUP-HOME, a litter's wade**: the shallowest water any of `pups` wades, metres; `None`
/// for no pups. One depth per pack, which keeps every pup of it out of water it cannot wade.
pub(crate) fn litter_wade_m<'a>(phys: &crate::FounderPhysiology, pups: impl IntoIterator<Item = &'a Animal>) -> Option<f64> {
    pups.into_iter().map(|p| phys.wade_depth_m(&phys.body_at(p.body))).reduce(f64::min)
}

/// [`litter_wade_m`] of the dependent young of lineage `of` whose den is `den` (BONDS stage 1:
/// the litter of a den, not of a pack).
fn den_pup_wade_m(fauna: &(impl crate::live::AsSee + ?Sized), of: crate::Founder, den: Site, phys: &crate::FounderPhysiology) -> Option<f64> {
    let fauna = &fauna.see();
    litter_wade_m(phys, fauna.animals.iter().filter(|a| a.founder == Some(of) && crate::social::dependent(&fauna.config, a) && den_of(fauna, a.id) == Some(den)))
}

/// **A den's key** for the den route caches ([`crate::Fauna::den_path`],
/// [`crate::Fauna::pup_den_path`]; BONDS stage 1: keyed by the den's face, not a pack id).
pub(crate) fn den_key(den: Site) -> u64 {
    (u64::from(den.x) << 42) | (u64::from(den.y) << 21) | u64::from(den.z)
}

/// Whether node `k`'s face holds water no deeper than `wade_m`.
pub(crate) fn face_wades(view: &VoxelView<'_>, graph: &crate::encounter::RouteGraph, k: usize, wade_m: f64) -> bool {
    let s = graph.faces[k];
    view.water_depth_m(i64::from(s.x), s.y, s.z) <= wade_m
}

/// **PUP-HOME, the field a pup walks home on**: the steps from node `to` over `graph`'s edges
/// ([`crate::encounter::RouteGraph::neighbours`]) through only the faces whose water is no
/// deeper than `wade_m` (the start itself always); a node it does not hold has no such way.
pub(crate) fn wading_field(view: &VoxelView<'_>, graph: &crate::encounter::RouteGraph, to: usize, wade_m: f64) -> rustc_hash::FxHashMap<usize, u32> {
    wading_field_judged(view, graph, to, wade_m, None)
}

/// [`wading_field`], with every node it judged by its water (the goal aside) pushed onto
/// `judged` with whether the water admitted it (a refused node once per look): PATH-S5's
/// record of what the field read ([`crate::Fauna::pup_den_path`]).
pub(crate) fn wading_field_judged(
    view: &VoxelView<'_>,
    graph: &crate::encounter::RouteGraph,
    to: usize,
    wade_m: f64,
    mut judged: Option<&mut Vec<(u32, bool)>>,
) -> rustc_hash::FxHashMap<usize, u32> {
    let mut field = rustc_hash::FxHashMap::default();
    field.insert(to, 0u32);
    let mut queue = std::collections::VecDeque::from([to]);
    while let Some(k) = queue.pop_front() {
        let d = field[&k];
        for j in graph.neighbours(k) {
            if !field.contains_key(&j) {
                let wades = face_wades(view, graph, j, wade_m);
                if let Some(judged) = judged.as_deref_mut() {
                    judged.push((j as u32, wades));
                }
                if wades {
                    field.insert(j, d.saturating_add(1));
                    queue.push_back(j);
                }
            }
        }
    }
    field
}

/// **PUP-HOME, a line a pup wades**: whether the straight line from node `from` at `(x0, z0)`
/// to `(x1, z1)`, walked over `graph` as [`crate::encounter::RouteGraph::walk_line`] walks it
/// (sampled each half voxel; each column it enters reached from the last node by an edge, a
/// diagonal by two), finds in every column only nodes whose water is no deeper than
/// `wade_m`. Every node of the column it could step onto must wade (the body steps onto the
/// support the motor finds, not the one this picks), so it is conservative; the caller asks
/// the graph's own line test as well.
fn line_wades(view: &VoxelView<'_>, graph: &crate::encounter::RouteGraph, from: usize, (x0, z0): (f64, f64), (x1, z1): (f64, f64), wade_m: f64) -> bool {
    let v = graph.voxel_m();
    let width = view.config.width;
    let ring = view.config.wrap_m();
    let (dx, dz) = crate::pose::wrapped_delta(x0, z0, x1, z1, ring);
    let n = (((dx * dx + dz * dz).sqrt() / (0.5 * v)).ceil() as usize).max(1);
    let mut cur = from;
    for k in 1..=n {
        let t = k as f64 / n as f64;
        let (x, z) = (x0 + dx * t, z0 + dz * t);
        let cz = (z / v).floor();
        if !view.config.topology.wraps_z() && !(0.0..f64::from(view.config.depth)).contains(&cz) {
            return false;
        }
        let Some(cz) = view.config.wrap().z(cz as i64) else { return false };
        let cx = ((x / v).floor() as i64).rem_euclid(i64::from(width)) as u32;
        let f = graph.faces[cur];
        if f.x == cx && f.z == cz {
            continue;
        }
        let in_col = |j: &usize| graph.faces[*j].x == cx && graph.faces[*j].z == cz;
        let mut near: Vec<usize> = graph.neighbours(cur).filter(in_col).collect();
        if near.is_empty() {
            near = graph.neighbours(cur).flat_map(|j| graph.neighbours(j)).filter(in_col).collect();
        }
        let Some(&first) = near.first() else { return false };
        if !near.iter().all(|&j| face_wades(view, graph, j, wade_m)) {
            return false;
        }
        cur = first;
    }
    true
}

/// The signed angle from `heading` to `want`, in `(-π, π]`.
fn angle_to(heading: f64, want: f64) -> f64 {
    let d = (want - heading).rem_euclid(TAU);
    if d > PI { d - TAU } else { d }
}

/// Steer toward a heading: turn in place while it is more than 60° off, else walk at
/// `forward` turning toward it (full turn beyond 45°).
fn head(a: &Animal, want: f64, forward: f64, feed: f64) -> Actions {
    let diff = angle_to(a.pose.heading_rad, want);
    Actions {
        forward: if diff.abs() > FRAC_PI_3 { 0.0 } else { forward },
        turn: (diff / FRAC_PI_4).clamp(-1.0, 1.0),
        feed,
    }
}

/// **PIT-2, the pace on a route**: walk at a point of its route (a node it steers at, from
/// [`route_point`]), no further in one controller period than the point — the full pace
/// short of it, slowed to land on it within the period — so that it turns there with the
/// route rather than run on past it off the graph (the probe's pups, at a bend, two or three
/// columns past the node in one period, onto a ledge they could not leave); and while it
/// turns onto the route's next leg, no faster than carries it `Pack::route_swing_voxels`
/// across its line in a period (at the full pace with the turn [`head`] still allows, it
/// swung a column wide).
fn route_go(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, founder: crate::Founder, to: (f64, f64), ring: cubarium_voxel::WrapM, feed: f64) -> Actions {
    route_run(fauna, view, a, founder, to, ring, 1.0, feed)
}

/// **BONDS-PUPFLEE, a run on a route**: [`route_go`] at `top` times its pace (its sprint,
/// [`crate::gait::sprint_forward`]; 1 is the walk): the same landing on the route's point within
/// a controller period and the same swing, measured over the run's travel.
#[allow(clippy::too_many_arguments)]
fn route_run(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, founder: crate::Founder, (x, z): (f64, f64), ring: cubarium_voxel::WrapM, top: f64, feed: f64) -> Actions {
    let fauna = &fauna.see();
    let m = fauna.config.manifest(founder);
    let top = top.max(1.0);
    let travel = (m.cruise_m_per_s * top * m.controller_period_s).max(1e-9);
    let (dx, dz, d) = delta(a, x, z, ring);
    let want = dx.atan2(dz);
    let across = angle_to(a.pose.heading_rad, want).sin().abs() * travel;
    let room = fauna.config.founder(founder).pack.map_or(0.0, |t| t.route_swing_voxels) * view.config.voxel_m;
    let swing = if across > 0.0 && room > 0.0 { room / across } else { 1.0 };
    head(a, want, top * (d / travel).min(swing).min(1.0), feed)
}

/// **PIT-2, the point on a route**: the node of `field`'s route a body at `a` on node `from`
/// steers at ([`crate::encounter::RouteGraph::pursue`]): the farthest within the steps its
/// pace covers in a controller period and one more, to which its line is walkable on the
/// graph; else the next node. `None` at the goal or off the field.
fn route_point(fauna: &(impl crate::live::AsSee + ?Sized), founder: crate::Founder, graph: &crate::encounter::RouteGraph, field: &rustc_hash::FxHashMap<usize, u32>, from: usize, a: &Animal) -> Option<(f64, f64)> {
    let fauna = &fauna.see();
    let m = fauna.config.manifest(founder);
    let v = graph.voxel_m();
    let steps = if v > 0.0 { ((m.cruise_m_per_s * m.controller_period_s) / v).ceil().clamp(0.0, 1e6) as u32 + 1 } else { 1 };
    graph.pursue(field, from, (a.pose.x, a.pose.z), steps).map(|j| graph.centre(j))
}

/// How far from a body's own face its node may be, and how far from a prey's face the
/// node a hunter takes it from, columns: the disc's radius, and the radius plus the
/// strike's reach (a prey is struck from beside it, not stood on).
fn node_radii(geometry: &crate::Body, h: &crate::Hunter, v: f64) -> (u32, u32) {
    let r = geometry.footprint_radius();
    let reach = h.strike_reach_length_fraction * geometry.length_m;
    let cols = |m: f64| if m.is_finite() && v > 0.0 { (m / v).ceil().max(0.0) as u32 } else { 0 };
    (cols(r), cols(r + reach))
}

/// **STRIKE, the height band**: whether a hunter of `geometry` standing on a surface at `s0`
/// meets, with its strike band (`[s0, s0 + strike_height_m]`, the strike
/// capsule's band), a body whose base is at `base` and which is `height` tall.
fn band_meets(geometry: &crate::Body, h: &crate::Hunter, s0: f64, base: f64, height: f64) -> bool {
    base < s0 + h.strike_height_m(geometry) && s0 < base + height
}

/// The height of body `id` as it is now; 0 when it is gone.
fn height_of(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> f64 {
    let fauna = &fauna.see();
    fauna.animal_by_id(id).and_then(|o| crate::body_of(&fauna.config, o)).map_or(0.0, |g| g.height_m)
}

/// **The node a member takes body `o` from** (STRIKE): on its graph within the strike's
/// radius of where it was known ([`node_radii`]), on a face whose jaw band meets its body
/// ([`band_meets`], `height` tall). `None` when there is none: a perched or ledged prey above
/// (or below) every face a member could stand on beside it is out of reach.
fn strike_node(graph: &crate::encounter::RouteGraph, o: &Track, height: f64, geometry: &crate::Body, h: &crate::Hunter, v: f64) -> Option<usize> {
    let (_, prey_r) = node_radii(geometry, h, v);
    graph.node_near_where(o.face(), (o.x, o.z), prey_r, |f| band_meets(geometry, h, crate::surface_m(f.y, v), o.y_m, height))
}

/// **STRIKE, the last metres** for the member `a` at `i` on its target `o` (as it knows it):
/// within `close_in_m` of it, with the prey in its jaw band from where it stands and a
/// straight walk to it on the disc's graph, it leaves its route and its flank point and
/// steers to its **stand-off** — the jaw's reach plus `stand_off_reach_fraction` of the
/// strike's reach from the prey's centre — facing it, as a wolf or a lion ends its approach
/// in reach and facing its prey:
/// - inside its outline (the prey's centre nearer than where a capsule facing it begins,
///   the jaw's reach less both radii) it steps off, straight away from the prey, to the
///   stand-off;
/// - else, not facing it (its centre outside the capsule's half-width), it turns in place,
///   paying the rotation as any turn;
/// - facing it, it walks on to the stand-off, never past it: no step outruns the distance
///   left (`cruise × controller period` is one sampling's walk), and the rush's sprint is the
///   most it asks.
///
/// Feed is held throughout: a prey in the capsule is struck. On another level than its prey
/// (the prey out of its jaw band from where it stands), it goes to a face it would strike it
/// from ([`level_step`]). `None` when the rule does not apply (off, out of range, the target
/// gone, on a wall, out of band with no face to strike it from, or a wall or a ledge between).
#[allow(clippy::too_many_arguments)]
fn close_in(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    founder: crate::Founder,
    a: &Animal,
    o: &Track,
    geometry: &crate::Body,
    h: &crate::Hunter,
    t: &Pack,
    ring: cubarium_voxel::WrapM,
) -> Option<Actions> {
    if !(t.close_in_m > 0.0) {
        return None;
    }
    let (dx, dz, d) = delta(a, o.x, o.z, ring);
    if d > t.close_in_m {
        return None;
    }
    let prey = fauna.animal_by_id(o.id).copied()?;
    let pg = crate::body_of(&fauna.config, &prey)?;
    let v = view.config.voxel_m;
    if a.mobility.climb.is_some() {
        return None;
    }
    if !band_meets(geometry, h, crate::perception::base_m(a, v), o.y_m, pg.height_m) {
        return level_step(fauna, view, founder, a, o, pg.height_m, geometry, h, t, ring);
    }
    let (own_r, _) = node_radii(geometry, h, v);
    let graph = fauna.pack_routes(view, founder);
    if let Some(from) = graph.node_near(a.site, (a.pose.x, a.pose.z), own_r) {
        if !graph.walk_line(from, (a.pose.x, a.pose.z), (o.x, o.z)) {
            return None;
        }
    }
    let manifest = fauna.config.manifest(founder);
    let length = geometry.length_m;
    let jaw = h.jaw_forward_length_fraction * length;
    let reach = h.strike_reach_length_fraction * length;
    let radii = geometry.footprint_radius() + pg.footprint_radius();
    let stand = jaw + t.stand_off_reach_fraction * reach;
    let near = (jaw - radii).max(0.0);
    let step = (manifest.cruise_m_per_s * manifest.controller_period_s).max(1e-9);
    fauna.ledger_mut().pack_close_in_samples += 1;
    if d < near {
        fauna.ledger_mut().pack_step_offs += 1;
        let away = if d > 1e-9 { (-dx).atan2(-dz) } else { a.pose.heading_rad };
        return Some(head(a, away, ((stand - d) / step).min(1.0), 1.0));
    }
    let diff = angle_to(a.pose.heading_rad, dx.atan2(dz));
    let aligned = diff.abs() <= (radii / d.max(radii)).asin();
    let forward = if aligned {
        let most = crate::vigil::stalk(fauna, a, o, d, 1.0).unwrap_or(1.0);
        ((d - stand) / step).clamp(0.0, most.max(0.0))
    } else {
        fauna.ledger_mut().pack_pivots += 1;
        0.0
    };
    Some(Actions {
        forward,
        turn: (diff / FRAC_PI_4).clamp(-1.0, 1.0),
        feed: 1.0,
    })
}

/// **STRIKE-2, the level**: a member within `close_in_m` of its target but on another level
/// (the prey out of its jaw band from where it stands: a grazer on a ledge over it, or below
/// the one it stands on) goes to a face it would strike it from, as a wolf steps up onto the
/// bank its prey stands on: of the faces on its graph within the strike's radius of the prey
/// ([`node_radii`]) whose jaw band meets the prey's body ([`band_meets`]) and which stand
/// between the stand-off and the capsule's far end from the prey (a face it can bite from
/// facing it, not the prey's own), the nearest to it — straight when its graph walks the
/// line, else the next node of the pack's route to the prey's strike node ([`strike_node`]).
/// Feed held. `None` when there is no such face, it stands on it, or it is off its graph.
///
/// The probe (STRIKE-2): of the member samples within 1 m of an unhunkered target that missed
/// the reach test, those with the prey out of the jaw band were 68 % (fresh seed 1, the prey
/// four or more voxels below), 23 % (fresh seed 2) and 79 % (seed 2 at 6 h, three to four
/// up); the chase's stop distance (half its length) held them on the wrong level.
#[allow(clippy::too_many_arguments)]
fn level_step(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    founder: crate::Founder,
    a: &Animal,
    o: &Track,
    height: f64,
    geometry: &crate::Body,
    h: &crate::Hunter,
    t: &Pack,
    ring: cubarium_voxel::WrapM,
) -> Option<Actions> {
    let v = view.config.voxel_m;
    let (own_r, prey_r) = node_radii(geometry, h, v);
    let graph = fauna.pack_routes(view, founder);
    let from = graph.node_near(a.site, (a.pose.x, a.pose.z), own_r)?;
    let jaw = h.jaw_forward_length_fraction * geometry.length_m;
    let reach = h.strike_reach_length_fraction * geometry.length_m;
    let (stand, far) = (jaw + t.stand_off_reach_fraction * reach, jaw + reach);
    let goal = graph.node_near_where(o.face(), (a.pose.x, a.pose.z), prey_r, |f| {
        let (cx, cz) = ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
        let (dx, dz) = crate::pose::wrapped_delta(cx, cz, o.x, o.z, ring);
        let d = (dx * dx + dz * dz).sqrt();
        d >= stand && d <= far && band_meets(geometry, h, crate::surface_m(f.y, v), o.y_m, height)
    })?;
    if goal == from {
        return None;
    }
    let (gx, gz) = graph.centre(goal);
    if graph.walk_line_to(from, (a.pose.x, a.pose.z), (gx, gz), goal) {
        return Some(go_to(a, gx, gz, ring, 0.0, 1.0));
    }
    let cruise = fauna.config.manifest(founder).cruise_m_per_s;
    let target = strike_node(&graph, o, height, geometry, h, v)?;
    let (graph, field) = fauna.pack_path(view, founder, a.id, target, reach_steps(t, cruise, v));
    let next = route_point(fauna, founder, &graph, &field, from, a)?;
    Some(route_go(fauna, view, a, founder, next, ring, 1.0))
}

/// **The next step on the route** (bellwing3 item 1, bellwing4): `None` when the member
/// can walk straight to `goal` on the disc's graph (or is off the graph); else the centre
/// of the next node on its route to the node it would strike the target from — the
/// target where the member last knew it to be (SENSES-CORE).
#[allow(clippy::too_many_arguments)]
fn route_step(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    founder: crate::Founder,
    own: u64,
    t: &Pack,
    cruise_m_per_s: f64,
    a: &Animal,
    o: &Track,
    geometry: &crate::Body,
    h: &crate::Hunter,
    goal: (f64, f64),
) -> Option<(f64, f64)> {
    let v = view.config.voxel_m;
    let (own_r, _) = node_radii(geometry, h, v);
    let graph = fauna.pack_routes(view, founder);
    let from = graph.node_near(a.site, (a.pose.x, a.pose.z), own_r)?;
    // STRIKE: the node it would strike from, on a face whose jaw band meets the prey.
    let target = strike_node(&graph, o, height_of(fauna, o.id), geometry, h, v)?;
    if graph.walk_line_to(from, (a.pose.x, a.pose.z), goal, target) {
        return None;
    }
    let (graph, field) = fauna.pack_path(view, founder, own, target, reach_steps(t, cruise_m_per_s, v));
    route_point(fauna, founder, &graph, &field, from, a)
}

/// A pack's reach on foot in route steps (one voxel each): what it covers in a chase,
/// `cruise × chase_give_up_s`, times `route_reach_fraction`.
fn reach_steps(t: &Pack, cruise_m_per_s: f64, voxel_m: f64) -> u32 {
    let m = cruise_m_per_s * t.chase_give_up_s * t.route_reach_fraction;
    if m.is_finite() && m > 0.0 && voxel_m > 0.0 {
        (m / voxel_m).floor().min(f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

// ------------------------------------------------------------------ the pack's senses

/// Whether the member at `i` could take a body it knows of where it was
/// ([`crate::perception::in_reach`]): not climbing, and on the ground or within the jaw
/// band over the support under it — a perched or low-hovering bellwing in reach counts
/// (Wrysk: hunters eat bellwings "grounded or in reach").
pub(crate) fn takeable(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, t: &Track) -> bool {
    let fauna = &fauna.see();
    crate::perception::in_reach(&fauna.config, &fauna.animals[i], t)
}

/// A point a metre up the strongest scent of its prey the member at `i` smells (its
/// lineage's [`crate::SenseTable::smell_min`] or above, on a channel its prey lay:
/// [`crate::perception::prey_channels`]); `None` with none.
fn scent_step(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, founder: crate::Founder) -> Option<(f64, f64)> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let floor = fauna.config.founder(founder).senses.smell_min;
    if !(floor > 0.0) {
        return None;
    }
    let p = fauna.percept(a.id)?;
    let chans = crate::perception::prey_channels(&fauna.config, founder);
    let best = crate::ScentChannel::ALL
        .into_iter()
        .filter(|c| chans[c.index()])
        .map(|c| p.scent[c.index()])
        .filter(|r| r.level >= floor && (r.gx != 0.0 || r.gz != 0.0) && r.gx.is_finite() && r.gz.is_finite())
        .max_by(|x, y| x.level.total_cmp(&y.level))?;
    let g = (best.gx * best.gx + best.gz * best.gz).sqrt();
    Some((a.pose.x + best.gx / g, a.pose.z + best.gz / g))
}

/// Walk to a point; stop (turning to face it) within `stop_m`.
fn go_to(a: &Animal, x: f64, z: f64, ring: cubarium_voxel::WrapM, stop_m: f64, feed: f64) -> Actions {
    let (dx, dz, d) = delta(a, x, z, ring);
    let want = dx.atan2(dz);
    let forward = if d <= stop_m { 0.0 } else { 1.0 };
    head(a, want, forward, feed)
}

/// **The scripted pack tactic** for body `i` (a pack member whose controller opts in),
/// over the actions its own heuristic just answered (`held`). `None` leaves them as they
/// are (a body with no pack, or no pack table).
pub(crate) fn steer(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    clock_on: bool,
    daylight: f64,
    held: Actions,
    occupancy: Option<crate::senses::Occ<'_>>,
) -> Option<Actions> {
    let id = fauna.animals[i].id;
    fauna.side.pack_hint.remove(&id);
    // VH-TACTICS: the Veilhound hunts by its own senses (BONDS stage 1: the only tactic).
    let act = tactics::tactic(fauna, i, view, fv, clock_on, daylight, held, occupancy)?;
    fauna.side.pack_hint.entry(id).or_insert("search");
    Some(out_of_pit(fauna, i, view, act).unwrap_or(act))
}

/// CONTRACTS: what the tactic's answer was for, as a Veilhound intent name (the label its
/// intent record takes; read by no rule).
fn hint(fauna: &mut crate::live::Cx<'_>, id: u64, intent: &'static str) {
    fauna.side.pack_hint.insert(id, intent);
}

/// **PIT, the way out** for the pack body at `i` whose tactic moves it (a walk, or a turn
/// toward one): off
/// its route graph — no node within its footprint of where it stands — it walks to the first
/// face of the shortest way its own body can step back onto the graph
/// ([`crate::encounter::RouteGraph::way_on`], out to `pit_search_m`), feed held off, rather
/// than straight at its goal: off the graph there is no route, and the straight walk and the
/// refused motor's escape both pressed into the riser (PIT's probe: pups born in a stream
/// channel 15 m from the den stood at one riser for hours). Not while it closes on its target
/// (within `close_in_m`), off the ground, or with no way out in reach (then the tactic's
/// action stands). Territory is kept as the tactic keeps it.
fn out_of_pit(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, act: Actions) -> Option<Actions> {
    // A walk or a turn toward one (a turn in place is how `head` starts every walk whose
    // goal is behind it); a body standing still or eating is left as it is.
    if !(act.forward > 0.0 || act.turn != 0.0) {
        return None;
    }
    let a = fauna.animals[i];
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    let (t, h) = (phys.pack?, phys.active_hunter()?);
    if !(t.pit_search_m > 0.0) || a.mobility.climb.is_some() || a.mobility.mode != crate::MobilityMode::Ground {
        return None;
    }
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    // PIT-2, wedged beside the graph: its motor refused over the last interval (the tactic's
    // own reading, `motor_refused`) on a face that is not a node. Its route reads the node
    // beside it (`node_near`, within its footprint) as where it stands, and steers on from
    // there into a step its own face does not take (the probe's founders, a riser five layers
    // over the face they stood on, wedged an hour on seed 4): it steps onto a node face first,
    // by its own body's way, whatever its tactic (a target close by included).
    let fb = a.founder_state.feedback;
    let refused = fb.attempted_equivalent > 1e-12 && fb.delivered_equivalent / fb.attempted_equivalent < fauna.config.teachers.motor_refused;
    // HELD-STILL: a way out taken from beside the graph is held until it stands on a node
    // face. Its first interval is often a turn in place toward the face (behind it), which its
    // motor delivers in full: read off that interval alone, it was no longer wedged, the
    // tactic's walk pressed it back into the riser and the way out turned it round again —
    // a Veilhound starving in an emergency held so, 30 m from its den, for the whole window.
    let now = fauna.tick;
    let escaping = fauna.side.pit_escape.get(&a.id).is_some_and(|&until| now < until);
    let wedged = refused || escaping;
    if !wedged {
        // Its own target (BONDS stage 1: a hound's own, not a pack's), as it knows it.
        if let Some(o) = tactics::memory(fauna, a.id).target.and_then(|tid| fauna.percept(a.id).and_then(|p| p.track(tid).copied())) {
            if distance(&a, o.x, o.z, ring) <= t.close_in_m {
                return None;
            }
        }
    }
    let geometry = phys.body_at(a.body);
    let (own_r, _) = node_radii(&geometry, &h, v);
    let graph = fauna.pack_routes(view, founder);
    let beside = wedged && graph.face(a.site).is_none();
    if graph.node_near(a.site, (a.pose.x, a.pose.z), own_r).is_some() && !beside {
        fauna.side.pit_escape.remove(&a.id);
        return None;
    }
    let reach = (t.pit_search_m / v).ceil().min(f64::from(u32::MAX)) as u32;
    let Some(face) = graph.way_on(
        view,
        a.site,
        (a.pose.x, a.pose.z),
        geometry.footprint_radius(),
        geometry.headroom_voxels(v),
        phys.step_limits(v),
        phys.wade_depth_m(&geometry),
        if beside { 0 } else { own_r },
        reach,
    ) else {
        fauna.side.pit_escape.remove(&a.id);
        return None;
    };
    let manifest = fauna.config.manifest(founder);
    if beside {
        // Renewed at each controller sample it walks the way out, so it lapses only when the
        // tactic stops walking it (a mechanism span, two periods: not a tunable).
        fauna.side.pit_escape.insert(a.id, now + 2 * manifest.cadence_ticks().max(1));
    }
    Some(route_go(fauna, view, &a, founder, centre(face, v), ring, 0.0))
}

/// **PIT, the way home**: the point a pack body at `a` walks to on its way to its `den` —
/// the den's centre when the straight line is walkable on its route graph (or either end is
/// off the graph: the tactic's own straight walk, [`out_of_pit`] takes a body off it back
/// on), else the point of the pack's route field to the den's node it steers at
/// ([`route_point`], PIT-2); with whether it is on the graph (then walked at the route's pace,
/// [`route_go`]). A pup born metres
/// from the den and an adult going home to rest walked straight at it, down the stair of a
/// trench whose far riser held them.
pub(crate) fn way_home(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, founder: crate::Founder, a: &Animal, geometry: &crate::Body, h: &crate::Hunter, den: Site) -> ((f64, f64), bool) {
    let v = view.config.voxel_m;
    let goal = centre(den, v);
    let (own_r, _) = node_radii(geometry, h, v);
    let graph = fauna.pack_routes(view, founder);
    let Some(to) = graph.face(den) else { return (goal, false) };
    let Some(from) = stand_node(view, &graph, fauna.config.founder(founder), a) else {
        let Some(t) = fauna.config.founder(founder).pack else { return (goal, false) };
        let phys = fauna.config.founder(founder);
        let reach = (t.pit_search_m / v).ceil().min(f64::from(u32::MAX)) as u32;
        return graph.way_on_path(view, a.site, (a.pose.x, a.pose.z), geometry.footprint_radius(),
            geometry.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(geometry), own_r, reach)
            .map_or((goal, false), |(step, _, _)| (centre(step, v), true));
    };
    let xz = (a.pose.x, a.pose.z);
    // PUP-HOME: a pup keeps to the water its litter wades (the graph is the grown body's).
    let pup = crate::social::dependent(&fauna.config, a);
    if !pup {
        if from == to || graph.walk_line_to(from, xz, goal, to) {
            return (goal, true);
        }
        let (graph, field) = fauna.den_path(view, founder, den_key(den), to);
        return match route_point(fauna, founder, &graph, &field, from, a) {
            Some(point) => (point, true),
            None => (goal, false),
        };
    }
    match pup_way_to(fauna, view, founder, a, den) {
        Some(point) => (point, true),
        // No wading way home: it stands where it is, facing as it faces (a point a hair
        // ahead, walked at the route's pace: no step, no turn), never into the water.
        None => {
            let (fx, fz) = a.pose.forward();
            ((xz.0 + STAND_AHEAD_M * fx, xz.1 + STAND_AHEAD_M * fz), true)
        }
    }
}

/// A pup's way to a den or feast, over the litter's shared wading field. No point
/// means it cannot walk there; a feast then yields to its ordinary den behaviour.
fn pup_way_to(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, founder: crate::Founder, a: &Animal, goal: Site) -> Option<(f64, f64)> {
    let den = den_of(fauna, a.id)?;
    let phys = *fauna.config.founder(founder);
    let wade = den_pup_wade_m(fauna, founder, den, &phys)?;
    let graph = fauna.pack_routes(view, founder);
    let to = graph.face(goal)?;
    // The field admits its goal unconditionally, so check the destination itself too.
    if !face_wades(view, &graph, to, wade) {
        return None;
    }
    let from = stand_node(view, &graph, &phys, a)?;
    let goal = centre(goal, view.config.voxel_m);
    let xz = (a.pose.x, a.pose.z);
    if from == to || (graph.walk_line_to(from, xz, goal, to) && line_wades(view, &graph, from, xz, goal, wade)) {
        return Some(goal);
    }
    let (graph, field) = fauna.pup_den_path(view, founder, den_key(den), to, wade);
    pup_route_point(fauna, view, founder, &graph, &field, from, a, wade)
}

/// PUP-HOME: how far ahead of a pup with no wading way home the point it is sent to lies,
/// metres: far enough to give its heading, too near to move it ([`route_go`] walks at the
/// share of its pace a period's travel this is). Not a tunable: a numerical stand-in for zero.
const STAND_AHEAD_M: f64 = 1e-9;

/// **PUP-HOME, the point on a pup's route**: [`route_point`] on its litter's wading field
/// ([`Fauna::pup_den_path`]), with each straight line it steers along also kept to faces it
/// wades ([`line_wades`]). `None` when the field does not hold its node, or at the goal.
#[allow(clippy::too_many_arguments)]
fn pup_route_point(
    fauna: &(impl crate::live::AsSee + ?Sized),
    view: &VoxelView<'_>,
    founder: crate::Founder,
    graph: &crate::encounter::RouteGraph,
    field: &rustc_hash::FxHashMap<usize, u32>,
    from: usize,
    a: &Animal,
    wade_m: f64,
) -> Option<(f64, f64)> {
    let fauna = &fauna.see();
    let m = fauna.config.manifest(founder);
    let v = graph.voxel_m();
    let steps = if v > 0.0 { ((m.cruise_m_per_s * m.controller_period_s) / v).ceil().clamp(0.0, 1e6) as u32 + 1 } else { 1 };
    let xz = (a.pose.x, a.pose.z);
    let mut at = graph.next_toward(field, from)?;
    for _ in 1..steps {
        let Some(j) = graph.next_toward(field, at) else { break };
        let c = graph.centre(j);
        if !graph.walk_line_to(from, xz, c, j) || !line_wades(view, graph, from, xz, c, wade_m) {
            break;
        }
        at = j;
    }
    Some(graph.centre(at))
}

/// **The lanternjaw's carcass yield** (roster R3, Fable): a body under the lanternjaw's
/// heuristic that is eating at a carcass when a body that hunts it — a threat by the
/// existing reading ([`crate::kind_of`]) — comes within `carcass_yield_radius_m` leaves
/// it, walking directly away until none is within `threat_clear_m`, then resumes. `None`
/// when it is not yielding.
pub(crate) fn carcass_yield<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, ring: cubarium_voxel::WrapM, at_carcass: bool) -> Option<Actions> {
    let a = fauna.animal(i);
    let fz = fauna.layer();
    if !a.yielding && !at_carcass {
        return None;
    }
    let cfg = fz.config.predation;
    let mut nearest: Option<(f64, f64, f64)> = None;
    for o in &fz.animals {
        if o.id == a.id {
            continue;
        }
        let (dx, dz, d) = delta(&a, o.pose.x, o.pose.z, ring);
        if d > cfg.threat_clear_m || nearest.is_some_and(|(n, _, _)| d >= n) {
            continue;
        }
        if crate::kind_of(&fz.config, &a, o, d) == crate::BodyKind::Threat {
            nearest = Some((d, dx, dz));
        }
    }
    if !a.yielding {
        match nearest {
            Some((d, _, _)) if d <= cfg.carcass_yield_radius_m => {
                fauna.me_mut(i).yielding = true;
                fauna.defer(|f| f.ledger_mut().carcass_yields += 1);
            }
            _ => return None,
        }
    }
    let Some((_, dx, dz)) = nearest else {
        fauna.me_mut(i).yielding = false;
        return None;
    };
    Some(head(&a, (-dx).atan2(-dz), 1.0, 0.0))
}

#[path = "tactics.rs"]
pub(crate) mod tactics;

#[cfg(test)]
#[path = "pit_tests.rs"]
mod pit_tests;

#[cfg(test)]
#[path = "pit2_tests.rs"]
mod pit2_tests;

#[cfg(test)]
#[path = "testpass2_pack_unit_tests.rs"]
mod testpass2_pack_unit_tests;

#[cfg(test)]
#[path = "held_still_pit_tests.rs"]
mod held_still_pit_tests;

#[cfg(test)]
#[path = "testpass4_pup_unit_tests.rs"]
mod testpass4_pup_unit_tests;


#[cfg(test)]
#[path = "path_s67_pack_tests.rs"]
mod path_s67_pack_tests;

#[cfg(test)]
#[path = "vh_wayhome_tests.rs"]
mod vh_wayhome_tests;
