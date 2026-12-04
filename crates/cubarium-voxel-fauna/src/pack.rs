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

use cubarium_voxel::{DT, TICK_HZ, VoxelView};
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

/// The ticks of a call ([`Pack::call_s`]).
fn call_ticks(t: &Pack) -> u32 {
    (t.call_s * f64::from(TICK_HZ)).round().max(0.0) as u32
}

/// Set a member's call (the target changed, or it struck).
pub(crate) fn call(fauna: &mut crate::live::Cx<'_>, i: usize) {
    let Some(t) = table(fauna, &fauna.animals[i]) else {
        return;
    };
    if let Some(m) = fauna.animals[i].pack.as_mut() {
        m.calling_ticks = call_ticks(&t);
    }
}

/// **The pack seam** (Brief R3): the physical size a striker's window is measured against —
/// its own, plus every adult (not a pup) of its own pack within `pack_radius_m` of it. A
/// body outside a pack is measured against its own size alone.
pub(crate) fn window_body(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, ring: cubarium_voxel::WrapM) -> f64 {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let size_of = |o: &Animal| o.founder.map_or(o.body, |f| fauna.config.founder(f).size(o.body));
    let (Some(m), Some(t)) = (a.pack, table(fauna, a)) else {
        return size_of(a);
    };
    if m.pup {
        return size_of(a);
    }
    fauna
        .animals
        .iter()
        .filter(|o| {
            o.id == a.id
                || participates(o, m.pack)
                    && distance(a, o.pose.x, o.pose.z, ring) <= t.pack_radius_m
        })
        .map(size_of)
        .sum()
}

/// **A hunt participant** (repair 3 item 5): an adult of pack `pack` that is awake and
/// wants food or is in an emergency. The one set the driver and flankers are picked from
/// and the body window sums (within `pack_radius_m`).
pub(crate) fn participates(o: &Animal, pack: u64) -> bool {
    o.pack.is_some_and(|om| om.pack == pack && !om.pup)
        && o.state != crate::State::Asleep
        && (o.eating || o.emergency)
}

/// After maintenance: calls count down, pups come of age, succession, empty packs dropped,
/// and provisioning at the den.
pub(crate) fn upkeep(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>) {
    if fauna.packs().is_empty() && fauna.animals.iter().all(|a| a.pack.is_none()) {
        return;
    }
    // Calls count down; a pup at its independence age joins the pack.
    for i in 0..fauna.animals.len() {
        let t = table(fauna, &fauna.animals[i]);
        let (mut core, animals) = fauna.split();
        let a = &mut animals[i];
        let Some(m) = a.pack.as_mut() else { continue };
        m.calling_ticks = m.calling_ticks.saturating_sub(1);
        if m.pup && t.is_some_and(|t| a.age_ticks as f64 * DT >= t.independence_age_s) {
            m.pup = false;
            core.ledger_mut().pups_independent += 1;
            if let (Some(r), Some(f)) = (core.census_readout_mut(), a.founder) {
                r.independent[f.index()] += 1;
            }
        }
    }
    succession(fauna);
    // BONDS stage 1: mate choice, then the dens beside partners.
    crate::bonded::pair_up(fauna);
    crate::bonded::dens(fauna, view);
    provision(fauna, view);
    // VH-TACTICS: the dead's tactical memories go at the barrier, with their entities (ECS-S7b).
}

/// **Succession**: a breeder that is gone (or no adult of the pack) gives way to the oldest
/// adult left, the lowest id on a tie. A pack with no member left is dropped. Run every tick
/// by [`upkeep`], and at once by a world edit that takes a member out (`crate::edit`).
pub(crate) fn succession(fauna: &mut crate::live::Cx<'_>) {
    let ids: Vec<u64> = fauna.packs().iter().map(|p| p.id).collect();
    for id in ids {
        let mut members = 0usize;
        let mut breeder_ok = false;
        let mut oldest: Option<(u64, u64)> = None;
        let breeder = fauna.pack(id).and_then(|p| p.breeder);
        for a in &fauna.animals {
            let Some(m) = a.pack.filter(|m| m.pack == id) else {
                continue;
            };
            members += 1;
            if m.pup {
                continue;
            }
            if Some(a.id) == breeder {
                breeder_ok = true;
            }
            let older = oldest.is_none_or(|(age, oid)| {
                a.age_ticks > age || (a.age_ticks == age && a.id < oid)
            });
            if older {
                oldest = Some((a.age_ticks, a.id));
            }
        }
        if members == 0 {
            fauna.packs_mut().retain(|p| p.id != id);
            continue;
        }
        if !breeder_ok {
            if let Some(p) = fauna.pack_mut(id) {
                p.breeder = oldest.map(|(_, oid)| oid);
            }
        }
    }
}

/// **Provisioning** (Brief R3; the minimal gut's repair 2 item 6): every adult within
/// `den_radius_m` of its den feeds a pup of its pack there, at most
/// `provision_rate_per_s` × its body per second.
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
fn provision(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>) {
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    for g in 0..fauna.animals.len() {
        let giver = fauna.animals[g];
        let (Some(m), Some(t)) = (giver.pack, table(fauna, &giver)) else {
            continue;
        };
        if m.pup || !(t.provision_rate_per_s > 0.0) {
            continue;
        }
        let Some(den) = fauna.pack(m.pack).map(|p| p.den) else {
            continue;
        };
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
        // neither begs.
        let order = |fauna: &crate::live::See<'_>, room: &dyn Fn(&FaunaCore, &Animal) -> f64, sated_too: bool| -> Vec<usize> {
            let lying_up = fauna.side.lying_up();
            let mut ranked: Vec<((u8, f64, f64), usize)> = Vec::new();
            for (k, p) in fauna.animals.iter().enumerate() {
                let pup = p.pack.is_some_and(|pm| pm.pack == m.pack && pm.pup);
                let laid_up = p.id != giver.id && p.eating && p.pack.is_some_and(|pm| pm.pack == m.pack && !pm.pup) && lying_up.get(&p.id).is_some();
                if !(pup || laid_up)
                    || (!sated_too && !p.eating)
                    || distance(p, cx, cz, ring) > t.den_radius_m
                    || !(room(fauna, p) > 0.0)
                {
                    continue;
                }
                if laid_up {
                    // The wounded, hungriest first (lowest reserve fraction, lowest id on a tie).
                    ranked.push(((1, reserve_fraction(fauna, p), 0.0), k));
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
                ranked.push(((if p.eating { 0 } else { 2 }, a, b), k));
            }
            if ranked.iter().any(|((class, _, _), _)| *class < 2) {
                ranked.retain(|((class, _, _), _)| *class < 2);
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
                if let Some(b) = fauna.animals[g].bout.as_mut() {
                    b.kind = b.kind.max(crate::BoutKind::Provisioning);
                }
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
            ration -= given;
            fauna.ledger_mut().provision_given_organic += given;
            if let Some(f) = fauna.animals[g].founder {
                fauna.ledger_mut().provision_by_founder[f.index()] += given;
            }
            fauna.ledger_mut().provision_received_organic += received;
            if !(ration > 0.0) {
                break;
            }
        }
    }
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

/// Whether body `i` wants to sleep now: out of its activity phase and not in an emergency
/// — the circadian stage's own reading for an awake body (the satiated rest went with the
/// minimal gut).
pub(crate) fn wants_rest(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, clock_on: bool, daylight: f64) -> bool {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    if a.founder.is_none() {
        return false;
    }
    crate::step::off_phase(fauna, i, clock_on, daylight) && !a.emergency
}

/// A member under the chase floor (`chase_reserve_floor` of its cap) that neither wants
/// food nor is in an emergency: it stops a chase. Since the minimal gut a hungry member
/// is the reason for the hunt (repair 2 item 7: any adult in an emergency starts one), so
/// a member that wants food or is in an emergency does not count as spent (repair 3
/// item 5). **Deliberately**, a hungry member therefore has no exhaustion stop of its own:
/// only the chase timeout (`chase_give_up_s`) ends its chase; a stamina rule belongs to
/// predator-cadence tuning.
fn spent(fauna: &(impl crate::live::AsSee + ?Sized), b: &Animal, t: &Pack) -> bool {
    let fauna = &fauna.see();
    !b.eating && !b.emergency && reserve_fraction(fauna, b) < t.chase_reserve_floor
}

/// **The pack's hunt start** (repair 2 item 7): at least half its adults want food (the
/// eating latch), or any adult is in an emergency.
fn pack_wants(adults: &[Animal]) -> bool {
    let wanting = adults.iter().filter(|b| b.eating).count();
    !adults.is_empty() && (2 * wanting >= adults.len() || adults.iter().any(|b| b.emergency))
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
    let (Some(m), Some(t), Some(founder)) = (a.pack, table(fauna, a), a.founder) else {
        return false;
    };
    let Some(den) = fauna.pack(m.pack).map(|p| p.den) else {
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
    let Some(path) = fauna.den_paths.get(&m.pack).filter(|p| p.holds(graph, to)) else {
        return false;
    };
    home_node(view, graph, phys, &t, a).is_some_and(|(from, _)| path.field.contains_key(&from))
}

/// VH-TEACH: every pack's den route field ([`Fauna::den_path`]) brought up to its lineage's
/// route graph as last built, before a controller stage's observations read it ([`den_way`]).
/// It never builds or rebuilds a graph (their schedule is the tactic's), and the field it
/// caches is the one [`Fauna::den_path`] would compute for the same graph and den node, so
/// no rule reads anything different.
pub(crate) fn warm_den_paths(fauna: &mut FaunaCore) {
    for k in 0..fauna.packs.len() {
        let (id, lineage, den) = (fauna.packs[k].id, fauna.packs[k].lineage, fauna.packs[k].den);
        let Some(graph) = fauna.pack_routes.get(&lineage.index()).map(|c| c.graph().clone()) else { continue };
        let Some(goal) = graph.face(den) else { continue };
        if fauna.den_paths.get(&id).is_some_and(|p| p.holds(&graph, goal)) {
            continue;
        }
        fauna.route_field(crate::FieldCache::Den, &graph, id, goal, u32::MAX);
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
    let (Some(m), Some(t)) = (a.pack, table(fauna, &a)) else {
        return Home::NoWay;
    };
    if m.pup || fauna.controllers.layer(a.id) != crate::Layer::Heuristic {
        return Home::NoWay;
    }
    let Some(den) = fauna.pack(m.pack).map(|p| p.den) else {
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
    let (_, field) = fauna.den_path(view, founder, m.pack, to);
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

/// **DEN-REACH, a diagnostic**: each pack's grown members as `(pack, member, on its
/// lineage's route graph, in its den's walking component there, a known way home)` — the
/// last [`den_way`]'s answer. Read only, from the route graph and den fields as last built
/// (neither built yet reads off the graph and no way); it changes nothing a run does.
pub fn den_reach_census(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<(u64, u64, bool, bool, bool)> {
    let fauna = &fauna.see();
    let mut out = Vec::new();
    for a in fauna.animals.iter().filter(|a| a.pack.is_some_and(|m| !m.pup)) {
        let m = a.pack.expect("a pack member");
        let Some(rec) = fauna.pack(m.pack) else { continue };
        let graph = fauna.pack_routes.get(&rec.lineage.index()).map(|c| c.graph().clone());
        let node = graph.as_ref().and_then(|g| anchor_node(fauna, g, a, view));
        let with_den = match (&graph, node) {
            (Some(g), Some(n)) => g.face(rec.den).is_some_and(|d| g.components[d] == g.components[n]),
            _ => false,
        };
        out.push((m.pack, a.id, node.is_some(), with_den, den_way(fauna, a, view)));
    }
    out
}

/// **DEN-REACH, a diagnostic**: per pack, one line: its den's component, its pups, and
/// for each walking component holding grown members: the members, the component's faces,
/// and of those within `den_search_m` of its first member (as [`renew_dens`] anchors), how
/// many are dry and how many dry and outside other packs' territories (the candidates).
/// Read only, from the route graph as last built.
pub fn den_reach_components(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<String> {
    let fauna = &fauna.see();
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let mut out = Vec::new();
    for rec in fauna.packs() {
        let Some(t) = fauna.config.founder(rec.lineage).pack else { continue };
        let Some(graph) = fauna.pack_routes.get(&rec.lineage.index()).map(|c| c.graph().clone()) else { continue };
        let phys = *fauna.config.founder(rec.lineage);
        let mut adults: Vec<Animal> = fauna.animals.iter()
            .filter(|a| a.pack.is_some_and(|m| m.pack == rec.id && !m.pup)).copied().collect();
        adults.sort_by_key(|a| (Some(a.id) != rec.breeder, a.id));
        let pups = fauna.animals.iter().filter(|a| a.pack.is_some_and(|m| m.pack == rec.id && m.pup)).count();
        let on: Vec<(Animal, usize)> = adults.iter().filter_map(|a| anchor_node(fauna, &graph, a, view).map(|i| (*a, i))).collect();
        let den_k = graph.face(rec.den).map(|i| graph.components[i]);
        let mut line = format!("pack={} den=({},{},{}) den_k={:?} wet={} pups={pups} on={}",
            rec.id, rec.den.x, rec.den.y, rec.den.z, den_k, flooded(view, &phys, &t, rec.den), on.len());
        let mut ks: Vec<crate::encounter::ComponentId> = Vec::new();
        for (_, n) in &on {
            let k = graph.components[*n];
            if !ks.contains(&k) { ks.push(k); }
        }
        for k in ks {
            let members = on.iter().filter(|(_, n)| graph.components[*n] == k).count();
            let faces = graph.components.iter().filter(|&&c| c == k).count();
            let anchor = on.iter().find(|(_, n)| graph.components[*n] == k).map(|(a, _)| *a).expect("a member");
            let near: Vec<Site> = graph.faces.iter().enumerate()
                .filter(|(i, s)| graph.components[*i] == k
                    && distance(&anchor, centre(**s, v).0, centre(**s, v).1, ring) <= t.den_search_m)
                .map(|(_, s)| *s).collect();
            let dry: Vec<Site> = near.iter().copied().filter(|s| !flooded(view, &phys, &t, *s)).collect();
            let cand = dry.iter().filter(|s| !trespass(fauna, rec.id, centre(**s, v).0, centre(**s, v).1, &t, v, ring)).count();
            line += &format!(" | k={k} members={members} faces={faces} near={} dry={} candidates={cand} anchor=({:.1},{:.1},site y={})",
                near.len(), dry.len(), anchor.pose.x, anchor.pose.z, anchor.site.y);
        }
        out.push(line);
    }
    out
}

/// **DEN-REACH, a diagnostic**: the route-graph faces of each pack's lineage within `cols`
/// columns of its den, one `x,z: y/k ...` entry per column (`k` its walking component; `~`
/// marks a flooded face), and where each grown member stands. Read only.
pub fn den_reach_map(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, cols: u32) -> Vec<String> {
    let fauna = &fauna.see();
    let w = i64::from(view.config.width);
    let mut out = Vec::new();
    for rec in fauna.packs() {
        let Some(t) = fauna.config.founder(rec.lineage).pack else { continue };
        let Some(graph) = fauna.pack_routes.get(&rec.lineage.index()).map(|c| c.graph().clone()) else { continue };
        let phys = *fauna.config.founder(rec.lineage);
        let c = i64::from(cols);
        let mut cells: std::collections::BTreeMap<(i64, i64), Vec<String>> = Default::default();
        for (i, f) in graph.nodes().map(|i| (i, &graph.faces[i])) {
            let dx = (i64::from(f.x) - i64::from(rec.den.x)).rem_euclid(w);
            let dx = if dx > w / 2 { dx - w } else { dx };
            let dz = i64::from(f.z) - i64::from(rec.den.z);
            if dx.abs() > c || dz.abs() > c { continue; }
            let wet = if flooded(view, &phys, &t, *f) { "~" } else { "" };
            cells.entry((dz, dx)).or_default().push(format!("{}/{}{wet}", f.y, graph.components[i]));
        }
        out.push(format!("pack={} den=({},{},{})", rec.id, rec.den.x, rec.den.y, rec.den.z));
        for ((dz, dx), fs) in cells {
            out.push(format!("  x={} z={}: {}", (i64::from(rec.den.x) + dx).rem_euclid(w), i64::from(rec.den.z) + dz, fs.join(" ")));
        }
        for a in fauna.animals.iter().filter(|a| a.pack.is_some_and(|m| m.pack == rec.id && !m.pup)) {
            let n = anchor_node(fauna, &graph, a, view);
            out.push(format!("  member {} site=({},{},{}) pose=({:.2},{:.2}) node_k={:?}", a.id, a.site.x, a.site.y, a.site.z,
                a.pose.x, a.pose.z, n.map(|n| graph.components[n])));
        }
    }
    out
}

/// **DEN-REACH, a diagnostic**: each grown pack member's walking component on its lineage's
/// route graph as last built (`None` off it), with its site, centre and mobility. Read only.
pub fn den_reach_member_components(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<(u64, Option<crate::encounter::ComponentId>, Site, (f64, f64), String)> {
    let fauna = &fauna.see();
    let mut out = Vec::new();
    for a in fauna.animals.iter().filter(|a| a.pack.is_some_and(|m| !m.pup)) {
        let Some(rec) = fauna.pack(a.pack.expect("a member").pack) else { continue };
        let Some(graph) = fauna.pack_routes.get(&rec.lineage.index()).map(|c| c.graph().clone()) else { continue };
        let k = anchor_node(fauna, &graph, a, view).map(|n| graph.components[n]);
        out.push((a.id, k, a.site, (a.pose.x, a.pose.z), format!("{:?}/{:?}", a.mobility, a.state)));
    }
    out
}

/// An unusable den is replaced by a dry site on the pack's current walking range.
///
/// **DEN-REACH**: a den is usable when it is dry and its walking component on the route graph
/// holds at least [`Pack::den_reach_share`] of the pack's grown members on that graph (each
/// by [`anchor_node`]); a den in a pocket only the breeder walks to leaves the rest without a
/// way home ([`must_walk_home`]). An unusable den is re-chosen in the component that holds
/// the most members — but only one that holds more than the den's own, so a pack split evenly
/// keeps its den — on the range of its first member there (the breeder when it is there),
/// the next such component when that one has no site. A share of 0 judges the breeder's
/// reach alone, the rule before DEN-REACH. With every member in one component both rules
/// choose alike. A dry den with the pack's pups in it is kept whatever the share: a litter
/// can't follow a move.
pub(crate) fn renew_dens(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, glowcap: &cubarium_voxel_flora::SpeciesConfig) {
    let records = fauna.packs().to_vec();
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    for rec in records {
        let Some(t) = fauna.config.founder(rec.lineage).pack else { continue };
        let mut adults: Vec<Animal> = fauna.animals.iter()
            .filter(|a| a.pack.is_some_and(|m| m.pack == rec.id && !m.pup)).copied().collect();
        adults.sort_by_key(|a| (Some(a.id) != rec.breeder, a.id));
        let phys = *fauna.config.founder(rec.lineage);
        let wet = flooded(view, &phys, &t, rec.den);
        let graph = fauna.pack_routes(view, rec.lineage);
        // VH-LITTER: the den is where the litter is. A litter with no pup in the den radius
        // gets nothing at the den, so the den goes to it.
        if let Some(den) = litter_den(fauna, view, glowcap, &graph, &rec, &t, &phys) {
            fauna.set_den(rec.id, den, crate::den_quality(view, glowcap, den, &t).choice);
            continue;
        }
        let on_graph = |fauna: &crate::live::Cx<'_>, graph: &crate::encounter::RouteGraph| -> Vec<(Animal, usize)> {
            adults.iter().filter_map(|a| anchor_node(fauna, graph, a, view).map(|i| (*a, i))).collect()
        };
        let on = on_graph(fauna, &graph);
        // With no adult on the graph there is no replacement search to run. The graph is
        // current (ROUTE-GRAPH: it reads this tick's water), so a flooded den needs no
        // rebuild of its own.
        if on.is_empty() { continue; }
        let den_component = if wet { None } else { graph.face(rec.den).map(|i| graph.components[i]) };
        let held_by = |k: crate::encounter::ComponentId| on.iter().filter(|(_, n)| graph.components[*n] == k).count();
        let share = t.den_reach_share;
        let ranked: Vec<crate::encounter::ComponentId> = if share > 0.0 {
            let held = den_component.map_or(0, held_by);
            let need = ((share.min(1.0) * on.len() as f64).ceil() as usize).max(1);
            if den_component.is_some() && held >= need { continue; }
            // A dry den with a litter in it stays: its pups can't follow a move.
            if den_component.is_some() && fauna.animals.iter().any(|a| a.pack.is_some_and(|m| m.pack == rec.id && m.pup)) {
                continue;
            }
            let mut ks: Vec<crate::encounter::ComponentId> = Vec::new();
            for (_, n) in &on {
                let k = graph.components[*n];
                if !ks.contains(&k) && held_by(k) > held { ks.push(k); }
            }
            // Stable: on a tie the component met first (the breeder's) leads.
            ks.sort_by_key(|&k| std::cmp::Reverse(held_by(k)));
            ks
        } else {
            let k = graph.components[on[0].1];
            if den_component == Some(k) { continue; }
            vec![k]
        };
        for k in ranked {
            let Some(&(anchor, _)) = on.iter().find(|(_, n)| graph.components[*n] == k) else { continue };
            // PATH-S6: the faces of `k` within `den_search_m` of the anchor, read off the
            // columns about it, not every face (the pick is a strict order, so the same).
            let pick = |faces: &mut dyn Iterator<Item = Site>| faces
                .filter(|s| !flooded(view, &phys, &t, *s)
                    && distance(&anchor, centre(*s, v).0, centre(*s, v).1, ring) <= t.den_search_m
                    && !trespass(fauna, rec.id, centre(*s, v).0, centre(*s, v).1, &t, v, ring))
                .min_by(|a, b| crate::den_quality(view, glowcap, *a, &t).compare(crate::den_quality(view, glowcap, *b, &t))
                    .then(distance(&anchor, centre(*a, v).0, centre(*a, v).1, ring)
                        .total_cmp(&distance(&anchor, centre(*b, v).0, centre(*b, v).1, ring)))
                    .then(a.cmp(b)));
            let den = pick(&mut graph.nodes_around((anchor.pose.x, anchor.pose.z), t.den_search_m)
                .filter(|&i| graph.components[i] == k).map(|i| graph.faces[i]));
            debug_assert_eq!(den, pick(&mut graph.faces.iter().enumerate().filter(|(i, _)| graph.components[*i] == k).map(|(_, s)| *s)),
                "PATH-S6: the den picked off the columns differs from the scan of every face");
            if let Some(den) = den {
                fauna.set_den(rec.id, den, crate::den_quality(view, glowcap, den, &t).choice);
                break;
            }
        }
    }
}

/// **VH-LITTER, the den follows its litter**: `Some(face)` when pack `rec` has pups and none
/// of them stands within `den_radius_m` of its den, so provisioning there ([`provision`])
/// reaches none. The face is a dry route-graph face outside other packs' territory that holds
/// the most pups within `den_radius_m`, then the best den ([`crate::den_quality`]), then the
/// nearest to a pup, then the lowest site. `None` (the den stays) with a pup at the den, no
/// pups, or no such face. The probe's litter (VH-LITTER, 2026-10-15) was born 17 m from a den
/// that had just moved, across water deeper than a pup wades; its pups stood at the shore and
/// starved while the pack, fed, rested at the den.
fn litter_den(
    fauna: &(impl crate::live::AsSee + ?Sized),
    view: &VoxelView<'_>,
    glowcap: &cubarium_voxel_flora::SpeciesConfig,
    graph: &crate::encounter::RouteGraph,
    rec: &crate::PackRecord,
    t: &Pack,
    phys: &crate::FounderPhysiology,
) -> Option<Site> {
    let fauna = &fauna.see();
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let pups: Vec<&Animal> = fauna.animals.iter().filter(|a| a.pack.is_some_and(|m| m.pack == rec.id && m.pup)).collect();
    let (dx, dz) = centre(rec.den, v);
    if pups.is_empty() || pups.iter().any(|p| distance(p, dx, dz, ring) <= t.den_radius_m) {
        return None;
    }
    // A litter on its way home keeps the den (PIT: a pup away walks home round a pit). Read
    // at the litter cadence (`Pack::route_refresh_s`), not every tick.
    let every = cubarium_voxel::ticks_at_least_one(t.route_refresh_s);
    if fauna.tick % every != 0 || litter_walks_home(view, graph, rec.den, &pups, phys) {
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
            if flooded(view, phys, t, s) || trespass(fauna, rec.id, x, z, t, v, ring) {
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
    let den = pick(&mut near.into_iter().map(|i| graph.faces[i]));
    debug_assert_eq!(den, pick(&mut graph.nodes().map(|i| graph.faces[i])), "PATH-S6: the litter's den picked off the columns differs from the scan of every node");
    den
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

/// [`litter_wade_m`] of pack `pack`'s pups among `fauna`'s bodies.
fn pack_pup_wade_m(fauna: &(impl crate::live::AsSee + ?Sized), pack: u64, phys: &crate::FounderPhysiology) -> Option<f64> {
    let fauna = &fauna.see();
    litter_wade_m(phys, fauna.animals.iter().filter(|a| a.pack.is_some_and(|m| m.pack == pack && m.pup)))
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
fn route_go(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, founder: crate::Founder, (x, z): (f64, f64), ring: cubarium_voxel::WrapM, feed: f64) -> Actions {
    let fauna = &fauna.see();
    let m = fauna.config.manifest(founder);
    let travel = (m.cruise_m_per_s * m.controller_period_s).max(1e-9);
    let (dx, dz, d) = delta(a, x, z, ring);
    let want = dx.atan2(dz);
    let across = angle_to(a.pose.heading_rad, want).sin().abs() * travel;
    let room = fauna.config.founder(founder).pack.map_or(0.0, |t| t.route_swing_voxels) * view.config.voxel_m;
    let swing = if across > 0.0 && room > 0.0 { room / across } else { 1.0 };
    head(a, want, (d / travel).min(swing).min(1.0), feed)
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
    let own = a.pack?.pack;
    let cruise = fauna.config.manifest(founder).cruise_m_per_s;
    let target = strike_node(&graph, o, height, geometry, h, v)?;
    let (graph, field) = fauna.pack_path(view, founder, own, target, reach_steps(t, cruise, v));
    let next = route_point(fauna, founder, &graph, &field, from, a)?;
    Some(route_go(fauna, view, a, founder, next, ring, 1.0))
}

/// **STRIKE-2, leaving the herd**: pack `own`, dropping its target `o` alive while it is
/// armoured (hunkered and not turned over), also shuns, for `shun_s`, its armoured kin within
/// `herd_shun_m` of it — hunkered, not turned over, and more than one member's work to open
/// with the hunkered kin beside each ([`crate::Hunker::members_to_open`]; a soft juvenile is
/// not the herd's armour) — nearest first, as many as the record holds beside the target.
///
/// The probe (STRIKE-2, seed 2 at 6 h, 15 minutes): the pack cycled through two hunkered
/// adults (each with a ringed kin, two members prying where four were needed, eight chases
/// ended late), a third with three or four ringed, and two juveniles and bellwings between
/// them, re-taking each as its shun ran out; 12 of 33 re-targets were on the dropped target's
/// herd. Wolves that cannot break a musk ox ring leave it.
fn leave_herd(fauna: &mut crate::live::Cx<'_>, own: u64, o: &Animal, t: &Pack, ring: cubarium_voxel::WrapM) {
    if !(t.herd_shun_m > 0.0) {
        return;
    }
    let Some(of) = o.founder else { return };
    let phys = fauna.config.founder(of);
    let (hk, adult) = (phys.hunker, phys.core.birth_body);
    let now = fauna.tick;
    let armoured = |b: &Animal| hk.enabled && b.hunkered && fauna.percept(b.id).is_none_or(|p| now >= p.vigil.opened_until);
    if !armoured(o) {
        return;
    }
    let ringed = |b: &Animal| {
        fauna
            .animals
            .iter()
            .filter(|k| k.id != b.id && k.founder == Some(of) && k.hunkered && k.state != crate::State::Asleep && distance(b, k.pose.x, k.pose.z, ring) <= hk.ring_m)
            .count() as u32
    };
    let mut kin: Vec<(f64, u64)> = fauna
        .animals
        .iter()
        .filter(|b| b.id != o.id && b.founder == Some(of) && armoured(b) && hk.members_to_open(b.body, adult, ringed(b)).is_none_or(|n| n > 1))
        .map(|b| (distance(o, b.pose.x, b.pose.z, ring), b.id))
        .filter(|&(d, _)| d <= t.herd_shun_m)
        .collect();
    kin.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let room = fauna.pack(own).map_or(0, |p| p.shunned.len().saturating_sub(1));
    for (_, id) in kin.into_iter().take(room) {
        shun(fauna, own, id, t.shun_s);
    }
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

/// The pursuit's memory, ticks ([`crate::PerceptionConfig::give_up_s`]).
fn give_up_ticks(fauna: &(impl crate::live::AsSee + ?Sized)) -> u64 {
    let fauna = &fauna.see();
    cubarium_voxel::ticks_at_least_one(fauna.config.perception.give_up_s)
}

/// **What the member at `i` knows of its prey** (SENSES-CORE): the prey tracks of its own
/// record, and those of every awake adult packmate standing within its hearing range — the
/// sighting shared by the pack's calls, not pooled across the whole pack (the branch's
/// telepathy). One track per body, the freshest; positions are where it was last sensed.
pub(crate) fn known(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, ring: cubarium_voxel::WrapM) -> Vec<Track> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let prey = |p: &crate::Percept| -> Vec<Track> { p.tracks().iter().filter(|t| t.class == class::PREY).copied().collect() };
    let mut out: Vec<Track> = fauna.percept(a.id).map(prey).unwrap_or_default();
    let Some(m) = a.pack else {
        return out;
    };
    let hearing = a.founder.map_or(0.0, |f| fauna.config.founder(f).senses.hearing_m);
    if !(hearing > 0.0) {
        return out;
    }
    for o in &fauna.animals {
        if o.id == a.id
            || !o.pack.is_some_and(|om| om.pack == m.pack && !om.pup)
            || o.state == crate::State::Asleep
            || distance(a, o.pose.x, o.pose.z, ring) > hearing
        {
            continue;
        }
        let Some(p) = fauna.percept(o.id) else { continue };
        for t in prey(p) {
            match out.iter_mut().find(|k| k.id == t.id) {
                Some(k) if t.tick > k.tick => *k = t,
                Some(_) => {}
                None => out.push(t),
            }
        }
    }
    out
}

/// Whether the member at `i` could take a body it knows of where it was
/// ([`crate::perception::in_reach`]): not climbing, and on the ground or within the jaw
/// band over the support under it — a perched or low-hovering bellwing in reach counts
/// (Wrysk: hunters eat bellwings "grounded or in reach").
pub(crate) fn takeable(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, t: &Track) -> bool {
    let fauna = &fauna.see();
    crate::perception::in_reach(&fauna.config, &fauna.animals[i], t)
}

/// What the member at `i` knows of body `tid` within the pursuit's memory: the freshest of
/// what it and its packmates in hearing sensed, and of its own focus (the last-known point).
fn knows_of(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, tid: u64, ring: cubarium_voxel::WrapM) -> Option<Track> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let mut best = known(fauna, i, ring).into_iter().find(|t| t.id == tid);
    if let Some(f) = fauna.percept(a.id).map(|p| p.focus).filter(|f| f.known && f.id == tid) {
        if best.is_none_or(|b| f.tick > b.tick) {
            best = Some(f);
        }
    }
    best.filter(|t| t.age(fauna.tick) <= give_up_ticks(fauna))
}

// ------------------------------------------------------------------ PACK-TUNE: the prey choice

/// **The pack's prospect on body `o`** (PACK-TUNE, [`crate::Pack`]'s `select_*`), sensed as
/// `t`, with `n` of its members at hand, in [0, 1]: 0 when the member at `i` could not take
/// it there ([`takeable`]) or, for a hunkering lineage, when `n` cannot open it with the kin
/// beside it ([`crate::Hunker::members_to_open`]; it is assumed to clamp down when the pack
/// comes, as a musk ox stands); else the share of their pry left over its resistance, × the
/// kin, awareness, wound and flight factors. Every factor reads the body as it is now.
pub(crate) fn prospect(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, o: &Animal, t: &Track, n: u32, ring: cubarium_voxel::WrapM) -> f64 {
    let fauna = &fauna.see();
    prospect_of(fauna, i, o, t, n, ring, true)
}

/// [`prospect`], with the awareness factor only when `awareness` (CHURN's switch leaves it
/// out on both sides: a hunt alerts its target, and would alert any prey it turned to).
fn prospect_of(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, o: &Animal, t: &Track, n: u32, ring: cubarium_voxel::WrapM, awareness: bool) -> f64 {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let (Some(of), Some(m), Some(pk)) = (o.founder, a.pack, a.founder.and_then(|f| fauna.config.founder(f).pack)) else {
        return 0.0;
    };
    if !takeable(fauna, i, t) {
        return 0.0;
    }
    // A flyer counts only where the strike could take it now (S3's `is_prey_of` rule: in
    // flight, its body inside the member's jaw band over the member's own base), so the
    // `select_airborne_factor` below weighs only a bellwing in reach.
    if let Some(h) = a.founder.and_then(|f| fauna.config.founder(f).active_hunter()) {
        if !crate::predation::flyer_takeable(&fauna.config, a, &h, of, o) {
            return 0.0;
        }
    }
    let near = |r: f64| -> u32 {
        fauna
            .animals
            .iter()
            .filter(|k| k.id != o.id && k.founder == Some(of) && k.state != crate::State::Asleep && distance(o, k.pose.x, k.pose.z, ring) <= r)
            .count() as u32
    };
    let mut p = 1.0;
    let hk = fauna.config.founder(of).hunker;
    let opened = fauna.percept(o.id).is_some_and(|r| fauna.tick < r.vigil.opened_until);
    if hk.enabled && !opened {
        let adult = fauna.config.founder(of).core.birth_body;
        let ringed = near(hk.ring_m);
        match hk.members_to_open(o.body, adult, ringed) {
            Some(need) if need <= n => p *= 1.0 - hk.resist_of(o.body, adult, ringed) / (f64::from(n) * hk.pry_per_member_s),
            _ => return 0.0,
        }
    }
    p *= pk.select_kin_factor.powi(near(pk.select_kin_m).min(pk.select_kin_max) as i32);
    let now = fauna.tick;
    let record = fauna.percept(o.id);
    let aware = fauna
        .animals
        .iter()
        .filter(|b| b.pack.is_some_and(|bm| bm.pack == m.pack && !bm.pup))
        .any(|b| crate::vigil::aware_of(&fauna.config, record, b.id, now));
    if aware && awareness {
        p *= pk.select_aware_factor;
    }
    p *= 1.0 + pk.select_wound_gain * o.wound.max(0.0);
    if o.mobility.mode == crate::MobilityMode::Fly {
        p *= pk.select_airborne_factor;
    }
    p.clamp(0.0, 1.0)
}

/// The members of pack `own` at hand at `(x, z)`: awake adults that take part (or are the
/// member `me`) within `radius`.
fn at_hand(fauna: &(impl crate::live::AsSee + ?Sized), own: u64, me: u64, x: f64, z: f64, radius: f64, ring: cubarium_voxel::WrapM) -> u32 {
    let fauna = &fauna.see();
    fauna
        .animals
        .iter()
        .filter(|b| b.pack.is_some_and(|m| m.pack == own && !m.pup) && (b.id == me || participates(b, own)) && distance(b, x, z, ring) <= radius)
        .count() as u32
}

/// Whether pack `own` shuns body `id` now (PACK-TUNE: dropped alive within `shun_s`).
fn shuns(fauna: &(impl crate::live::AsSee + ?Sized), own: u64, id: u64) -> bool {
    let fauna = &fauna.see();
    fauna.pack(own).is_some_and(|p| p.shunned.iter().any(|&(s, until)| s == id && fauna.tick < until))
}

/// Pack `own` shuns body `id` for `shun_s` (the slot ending soonest is reused).
fn shun(fauna: &mut FaunaCore, own: u64, id: u64, shun_s: f64) {
    let until = fauna.tick + cubarium_voxel::ticks_at_least_one(shun_s);
    if let Some(p) = fauna.pack_mut(own) {
        let k = (0..p.shunned.len()).min_by_key(|&k| if p.shunned[k].0 == id { 0 } else { p.shunned[k].1.max(1) }).unwrap_or(0);
        p.shunned[k] = (id, until);
    }
}

/// Whether any awake adult of pack `own` knows of `tid` within the pursuit's memory.
fn pack_knows(fauna: &(impl crate::live::AsSee + ?Sized), own: u64, tid: u64, ring: cubarium_voxel::WrapM) -> bool {
    let fauna = &fauna.see();
    fauna.animals.iter().enumerate().any(|(k, b)| {
        b.pack.is_some_and(|m| m.pack == own && !m.pup) && b.state != crate::State::Asleep && knows_of(fauna, k, tid, ring).is_some()
    })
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

/// **The pack's leader** (VEILHOUND-DIAG's leading breeder, VEILHOUND-SEARCH's draw): the
/// breeder when it is awake and wants food or is in an emergency, else the lowest-id adult
/// that is.
fn pack_leader(rec: &crate::PackRecord, adults: &[Animal]) -> Option<u64> {
    let hungry = |b: &&Animal| b.state != crate::State::Asleep && (b.eating || b.emergency);
    rec.breeder
        .and_then(|id| adults.iter().find(|b| b.id == id))
        .filter(hungry)
        .or_else(|| adults.iter().filter(hungry).min_by_key(|b| b.id))
        .map(|b| b.id)
}

/// The leader a hungry member of pack `own` follows while its pack is drawn to a prey (a
/// draw recorded, no target, the pack wanting food) — another body. `None` otherwise: the
/// pack keeps main's rule.
fn drawn_leader(fauna: &(impl crate::live::AsSee + ?Sized), own: u64, rec: &crate::PackRecord, adults: &[Animal], me: u64) -> Option<Animal> {
    let fauna = &fauna.see();
    let p = fauna.pack(own)?;
    if (p.drawn.is_none() && !p.drawn_scent) || p.target.is_some() || !pack_wants(adults) {
        return None;
    }
    let l = pack_leader(rec, adults).filter(|&l| l != me)?;
    adults.iter().find(|b| b.id == l).copied()
}

/// **The draw** (VEILHOUND-SEARCH, SENSES-CORE) for the pack's leader at `i`: the nearest
/// prey by route it knows of ([`known`]: its own sensing and its packmates' in hearing) that
/// it takes (in reach, its window, outside every other territory, not the abandoned target)
/// and stands on the leader's route component; the point to head for on the way — straight
/// at where it was last sensed when the line is walkable, else the next node of the route.
/// Recorded as the pack's [`crate::PackRecord::drawn`] (`before` is the draw at its last
/// sample: a new prey counts a draw under each sense that has it). Failing that, a point up
/// its prey's scent ([`scent_step`], [`crate::PackRecord::drawn_scent`], counted under smell
/// when it begins). `None` (and the record cleared) with neither.
#[allow(clippy::too_many_arguments)]
fn draw_step(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    own: u64,
    founder: crate::Founder,
    t: &Pack,
    geometry: &crate::Body,
    h: &crate::Hunter,
    before: Option<u64>,
    before_scent: bool,
) -> Option<(f64, f64)> {
    let a = fauna.animals[i];
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let sensed: Vec<Track> = known(fauna, i, ring).into_iter().filter(|k| takeable(fauna, i, k)).collect();
    let set = |fauna: &mut crate::live::Cx<'_>, drawn: Option<(u64, u8)>, scent: bool| {
        if let Some((id, modes)) = drawn.filter(|d| Some(d.0) != before) {
            for (k, bit) in crate::perception::MODALITIES.iter().enumerate() {
                if modes & bit != 0 {
                    fauna.ledger_mut().pack_draws_by_sense[k] += 1;
                }
            }
            crate::perception::approach(fauna, a.id, id);
        }
        if scent && !before_scent {
            fauna.ledger_mut().pack_draws_by_sense[3] += 1;
        }
        if let Some(p) = fauna.pack_mut(own) {
            p.drawn = drawn.map(|d| d.0);
            p.drawn_scent = scent;
        }
    };
    let by_scent = |fauna: &mut crate::live::Cx<'_>| -> Option<(f64, f64)> {
        let go = scent_step(fauna, i, founder);
        set(fauna, None, go.is_some());
        go
    };
    if sensed.is_empty() {
        return by_scent(fauna);
    }
    let graph = fauna.pack_routes(view, founder);
    let (own_r, prey_r) = node_radii(geometry, h, v);
    let Some(from) = graph.node_near(a.site, (a.pose.x, a.pose.z), own_r) else {
        return by_scent(fauna);
    };
    let abandoned = fauna.pack(own).and_then(|p| p.abandoned);
    let window = window_body(fauna, i, ring);
    let component = graph.components[from];
    let mut goals: Vec<(usize, u64, u8, (f64, f64))> = Vec::new();
    for k in &sensed {
        let Some(o) = fauna.animal_by_id(k.id).copied() else { continue };
        if abandoned == Some(k.id)
            || shuns(fauna, own, k.id)
            || !crate::predation::is_prey_in_window(&fauna.config, &a, &o, window)
            || trespass(fauna, own, k.x, k.z, t, v, ring)
        {
            continue;
        }
        let Some(j) = graph.node_near(k.face(), (k.x, k.z), prey_r) else { continue };
        if graph.components[j] == component {
            goals.push((j, k.id, k.modes, (k.x, k.z)));
        }
    }
    if goals.is_empty() {
        return by_scent(fauna);
    }
    // Route distances from the leader over its whole component — the pack's route field to
    // the leader, which its followers walk on too ([`follow_step`]).
    let (graph, field) = fauna.pack_path(view, founder, own, from, u32::MAX);
    let Some((d, j, id, s, xy)) = goals
        .into_iter()
        .filter_map(|(j, id, s, xy)| field.get(&j).map(|&d| (d, j, id, s, xy)))
        .min_by(|p, q| (p.0, p.2).cmp(&(q.0, q.2)))
    else {
        return by_scent(fauna);
    };
    set(fauna, Some((id, s)), false);
    if d == 0 || graph.walk_line_to(from, (a.pose.x, a.pose.z), xy, j) {
        return Some(xy);
    }
    // Back along the field from the prey's node to the leader's next node.
    let mut k = j;
    while field.get(&k).is_some_and(|&dk| dk > 1) {
        k = graph.next_toward(&field, k)?;
    }
    Some(graph.centre(k))
}

/// **A follower's step** (VEILHOUND-SEARCH) toward the draw's `leader`: straight at it when
/// the line is walkable on the route graph, else the next node of the pack's route field to
/// the leader's node (the field [`draw_step`] builds); straight at it off the graph.
fn follow_step(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, own: u64, founder: crate::Founder, leader: &Animal, geometry: &crate::Body, h: &crate::Hunter) -> ((f64, f64), bool) {
    let a = fauna.animals[i];
    let v = view.config.voxel_m;
    let goal_xy = (leader.pose.x, leader.pose.z);
    let graph = fauna.pack_routes(view, founder);
    let (own_r, _) = node_radii(geometry, h, v);
    let (Some(from), Some(to)) = (
        graph.node_near(a.site, (a.pose.x, a.pose.z), own_r),
        graph.node_near(leader.site, goal_xy, own_r),
    ) else {
        return (goal_xy, false);
    };
    if from == to || graph.walk_line_to(from, (a.pose.x, a.pose.z), goal_xy, to) {
        return (goal_xy, true);
    }
    let (graph, field) = fauna.pack_path(view, founder, own, to, u32::MAX);
    (route_point(fauna, founder, &graph, &field, from, &a).unwrap_or(goal_xy), true)
}

/// Walk to a point; stop (turning to face it) within `stop_m`.
fn go_to(a: &Animal, x: f64, z: f64, ring: cubarium_voxel::WrapM, stop_m: f64, feed: f64) -> Actions {
    let (dx, dz, d) = delta(a, x, z, ring);
    let want = dx.atan2(dz);
    let forward = if d <= stop_m { 0.0 } else { 1.0 };
    head(a, want, forward, feed)
}

/// Whether a point lies inside another live pack's territory.
fn trespass(fauna: &(impl crate::live::AsSee + ?Sized), own: u64, x: f64, z: f64, t: &Pack, voxel_m: f64, ring: cubarium_voxel::WrapM) -> bool {
    let fauna = &fauna.see();
    fauna.packs().iter().filter(|p| p.id != own).any(|p| {
        let (cx, cz) = centre(p.den, voxel_m);
        let (dx, dz) = crate::pose::wrapped_delta(cx, cz, x, z, ring);
        (dx * dx + dz * dz).sqrt() < t.territory_radius_m
    })
}

/// **Territory** (Brief R3): a pack member's held actions never carry it into another
/// pack's `territory_radius_m`. Within that radius plus what it could cover before its
/// next sampling and a strike's lunge, a body facing into the territory stands, turns
/// away and holds no feed (so no lunge carries it in); facing out, it goes as it likes.
fn keep_out(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, own: u64, act: Actions, t: &Pack, guard_m: f64, voxel_m: f64, ring: cubarium_voxel::WrapM) -> Actions {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let (fx, fz) = a.pose.forward();
    for p in fauna.packs().iter().filter(|p| p.id != own) {
        let (cx, cz) = centre(p.den, voxel_m);
        let (dx, dz, d) = delta(a, cx, cz, ring);
        if d >= t.territory_radius_m + guard_m || !(d > 0.0) {
            continue;
        }
        if dx * fx + dz * fz > 0.0 {
            // The den's side: positive cross is to the right (a positive turn faces it).
            let right = fz * dx - fx * dz > 0.0;
            return Actions {
                forward: 0.0,
                turn: if right { -1.0 } else { 1.0 },
                feed: 0.0,
            };
        }
    }
    act
}

/// Work under [`WORK_EPS`] is no progress (a float tolerance).
const WORK_EPS: f64 = 1e-9;

/// **The work done on body `o`** (CHURN, the chase's progress): its wound, plus the pack's pry
/// on it, plus 1 while it is turned over (a pry completed resets to 0 as it opens).
fn work_on(fauna: &(impl crate::live::AsSee + ?Sized), o: &Animal) -> f64 {
    let fauna = &fauna.see();
    let (pry, open) = fauna.percept(o.id).map_or((0.0, false), |p| (p.vigil.pry, fauna.tick < p.vigil.opened_until));
    o.wound.max(0.0) + pry + if open { 1.0 } else { 0.0 }
}

/// The distance from `(x, z)` to the nearest member of pack `own` taking part (or `me`).
fn nearest_member(fauna: &(impl crate::live::AsSee + ?Sized), own: u64, me: u64, x: f64, z: f64, ring: cubarium_voxel::WrapM) -> f64 {
    let fauna = &fauna.see();
    fauna
        .animals
        .iter()
        .filter(|b| b.pack.is_some_and(|m| m.pack == own && !m.pup) && (b.id == me || participates(b, own)))
        .map(|b| distance(b, x, z, ring))
        .fold(f64::INFINITY, f64::min)
}

/// **The choice score** (PACK-TUNE) of body `o`, known as `k`, to the member at `i` with `n`
/// members at hand: prospect × size^`select_body_exp` / (1 + distance / `select_judge_m`),
/// the member's own distance, × the straggler's factor ([`straggler`], HERD-PULL).
#[allow(clippy::too_many_arguments)]
fn score(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, o: &Animal, k: &Track, n: u32, t: &Pack, ring: cubarium_voxel::WrapM) -> f64 {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let d = distance(a, k.x, k.z, ring);
    let size = o.founder.map_or(o.body, |f| fauna.config.founder(f).size(o.body));
    prospect(fauna, i, o, k, n, ring) * size.max(0.0).powf(t.select_body_exp) / (1.0 + d / t.select_judge_m.max(1e-9))
        * straggler(fauna, o, t, ring)
}

/// **The straggler** (HERD-PULL, [`Pack::select_straggler_m`]): 1 + `select_straggler_gain` ×
/// min(d, `select_straggler_m`) / `select_straggler_m`, d the distance from body `o` to the
/// nearest awake body of its lineage (none: the full gain); 1 with either knob 0. The pack
/// singles out the body standing apart from its herd.
fn straggler(fauna: &(impl crate::live::AsSee + ?Sized), o: &Animal, t: &Pack, ring: cubarium_voxel::WrapM) -> f64 {
    let fauna = &fauna.see();
    let (m, gain) = (t.select_straggler_m, t.select_straggler_gain);
    if !(m > 0.0) || !(gain > 0.0) || o.founder.is_none() {
        return 1.0;
    }
    let nearest = fauna
        .animals
        .iter()
        .filter(|k| k.id != o.id && k.founder == o.founder && k.state != crate::State::Asleep)
        .map(|k| distance(o, k.pose.x, k.pose.z, ring))
        .fold(f64::INFINITY, f64::min);
    1.0 + gain * nearest.min(m) / m
}

/// **The switch's worth** (CHURN2) of body `o`, known as `k`, to the pack: prospect ×
/// size^`select_body_exp`, the prospect with the pack's `n` participants (the same count for
/// the target and every other prey, so no member weighs a pair differently from another)
/// and no awareness factor (a hunt alerts its target, and would alert any it turned to). No
/// distance: which prey is nearest a member does not steal a hunt; distance only gates it.
#[allow(clippy::too_many_arguments)]
fn worth(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, o: &Animal, k: &Track, n: u32, t: &Pack, ring: cubarium_voxel::WrapM) -> f64 {
    let fauna = &fauna.see();
    let size = o.founder.map_or(o.body, |f| fauna.config.founder(f).size(o.body));
    prospect_of(fauna, i, o, k, n, ring, false) * size.max(0.0).powf(t.select_body_exp)
}

/// CHURN2: how a [`choose`] weighs its candidates. `Choice` is the hunt start's score; a
/// `Switch` weighs [`worth`] and takes only a prey whose pack distance (its nearest member
/// taking part) is at most `within_m`.
#[derive(Clone, Copy)]
enum Weigh {
    Choice,
    Switch { within_m: f64 },
}

/// A target chosen: its score, id and the senses that had it.
#[derive(Clone, Copy)]
struct Choice {
    score: f64,
    id: u64,
    modes: u8,
}

/// **The prey choice** (PACK-TUNE) of the member at `i` with `n` members at hand: of the
/// prey it knows of (its own record and its packmates' in hearing, [`known`]), where last
/// sensed, takeable there, in its window, outside every other territory, not `exclude`, the
/// pack's abandoned target or a shunned one, with a prospect of at least
/// `select_min_prospect` and a score of at least `floor` (`weigh`: the choice's [`score`], or
/// a switch's [`worth`] gated by the pack's distance, a low prospect then not counted
/// declined): the best it can reach on foot within the chase — on the taker's walking
/// route graph, at most `cruise × chase_give_up_s × route_reach_fraction` away by route
/// (bellwing-finding item 3, bellwing3 item 1: grazers on a cliff top 3 m over the pack drew
/// 74 timed-out chases in seed 1). Also the pack's abandoned target's score as it sees it now
/// (`None` unsensed), CHURN's readout.
#[allow(clippy::too_many_arguments)]
fn choose(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    own: u64,
    founder: crate::Founder,
    t: &Pack,
    geometry: &crate::Body,
    h: &crate::Hunter,
    cruise_m_per_s: f64,
    n: u32,
    ring: cubarium_voxel::WrapM,
    exclude: Option<u64>,
    floor: f64,
    weigh: Weigh,
) -> (Option<Choice>, Option<f64>) {
    let switching = matches!(weigh, Weigh::Switch { .. });
    let weigh_of = |fauna: &crate::live::Cx<'_>, o: &Animal, k: &Track| match weigh {
        Weigh::Choice => score(fauna, i, o, k, n, t, ring),
        Weigh::Switch { .. } => worth(fauna, i, o, k, n, t, ring),
    };
    let a = fauna.animals[i];
    let v = view.config.voxel_m;
    let window = window_body(fauna, i, ring);
    let sensed: Vec<Track> = known(fauna, i, ring).into_iter().filter(|k| takeable(fauna, i, k)).collect();
    let abandoned = fauna.pack(own).and_then(|p| p.abandoned);
    let mut prev_score = None;
    let mut candidates: Vec<(f64, u64, Site, (f64, f64), u8, Track)> = Vec::new();
    for k in &sensed {
        let Some(o) = fauna.animal_by_id(k.id).copied() else { continue };
        if abandoned == Some(o.id) {
            prev_score = Some(weigh_of(fauna, &o, k));
        }
        if o.id == a.id || Some(o.id) == exclude || abandoned == Some(o.id) || shuns(fauna, own, o.id) {
            continue;
        }
        if !crate::predation::is_prey_in_window(&fauna.config, &a, &o, window) || trespass(fauna, own, k.x, k.z, t, v, ring) {
            continue;
        }
        let pr = if switching { prospect_of(fauna, i, &o, k, n, ring, false) } else { prospect(fauna, i, &o, k, n, ring) };
        if pr < t.select_min_prospect || !(pr > 0.0) {
            if !switching {
                fauna.ledger_mut().pack_declined += 1;
            }
            continue;
        }
        if let (Weigh::Switch { within_m }, Some(m)) = (weigh, a.pack) {
            if nearest_member(fauna, m.pack, a.id, k.x, k.z, ring) > within_m {
                continue;
            }
        }
        let s = weigh_of(fauna, &o, k);
        if s >= floor {
            candidates.push((-s, o.id, k.face(), (k.x, k.z), k.modes, *k));
        }
    }
    if candidates.is_empty() {
        return (None, prev_score);
    }
    candidates.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let routes = fauna.pack_routes(view, founder);
    let (own_r, _) = node_radii(geometry, h, v);
    let Some(from) = routes.node_near(a.site, (a.pose.x, a.pose.z), own_r) else {
        return (None, prev_score);
    };
    let steps = reach_steps(t, cruise_m_per_s, v);
    // STRIKE: reached at a node it could strike it from (its jaw band meeting the body): a
    // prey perched or ledged out of every such face is out of reach.
    // PATH-S7: within `steps` of `from` — another component never; the first candidate on
    // `from`'s by a bounded A* that stops at its strike node; any after it on the field from
    // `from`, searched once (the same answers as the field for all).
    let mut field: Option<rustc_hash::FxHashMap<usize, u32>> = None;
    let mut asked = false;
    let best = candidates
        .into_iter()
        .find(|c| strike_node(&routes, &c.5, height_of(fauna, c.1), geometry, h, v).is_some_and(|j| {
            if routes.components[j] != routes.components[from] {
                debug_assert!(!routes.distances_oracle(from, steps).contains_key(&j), "PATH-S7: a strike node on another component is on the field");
                false
            } else if !asked {
                asked = true;
                routes.reaches(from, j, steps)
            } else {
                field.get_or_insert_with(|| routes.distances(from, steps)).contains_key(&j)
            }
        }))
        .map(|c| Choice { score: -c.0, id: c.1, modes: c.4 });
    (best, prev_score)
}

/// **The commitment** of pack `own` to `c`, taken by the member at `i` with `n` members at
/// hand: the target, its chase and progress clocks, the counters by sense (and the draw's when
/// `was_drawn` or the pack's draw stands), the taker's focus and call, and the event (`prev`
/// the target it replaces, scored `prev_score`).
#[allow(clippy::too_many_arguments)]
fn commit(fauna: &mut crate::live::Cx<'_>, i: usize, own: u64, c: Choice, was_drawn: bool, n: u32, prev: Option<u64>, prev_score: Option<f64>, ring: cubarium_voxel::WrapM) {
    let a = fauna.animals[i];
    let now = fauna.tick;
    let (best_m, work) = match fauna.animal_by_id(c.id).copied() {
        Some(o) => (nearest_member(fauna, own, a.id, o.pose.x, o.pose.z, ring), work_on(fauna, &o)),
        None => (f64::INFINITY, 0.0),
    };
    let mut drawn = false;
    if let Some(p) = fauna.pack_mut(own) {
        p.target = Some(c.id);
        p.chase_since_tick = now;
        p.chase_progress_tick = now;
        p.chase_best_m = best_m;
        p.chase_work = work;
        p.abandoned = None;
        drawn = p.drawn.take().is_some() || was_drawn;
    }
    fauna.ledger_mut().pack_chases += 1;
    for (k, bit) in crate::perception::MODALITIES.iter().enumerate() {
        if c.modes & bit != 0 {
            fauna.ledger_mut().pack_chases_by_sense[k] += 1;
        }
    }
    if drawn {
        fauna.ledger_mut().pack_draw_chases += 1;
    }
    crate::perception::approach(fauna, a.id, c.id);
    fauna.side.percepts.entry(a.id).or_default().set_focus(c.id, now);
    fauna.log_pack_event(crate::PackEvent::ChaseStart {
        tick: now,
        pack: own,
        participants: n,
        taker: a.id,
        target: c.id,
        score: c.score,
        prev,
        prev_score,
    });
    call(fauna, i);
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
    // VH-TACTICS: the Veilhound hunts by its own senses; off, the old tactic (the comparison
    // arm).
    let on = fauna.animals[i].founder.and_then(|f| fauna.config.founder(f).pack).is_some_and(|p| p.tactics.enabled);
    let act = if on {
        tactics::tactic(fauna, i, view, fv, clock_on, daylight, held, occupancy)?
    } else {
        tactic(fauna, i, view, fv, clock_on, daylight, held, occupancy)?
    };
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
    let own = a.pack?.pack;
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
        if let Some(o) = fauna.pack(own).and_then(|p| p.target).and_then(|tid| knows_of(fauna, i, tid, ring)) {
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
    let guard = manifest.cruise_m_per_s * manifest.controller_period_s
        + (h.strike_reach_length_fraction + h.jaw_forward_length_fraction) * geometry.length_m;
    let go = route_go(fauna, view, &a, founder, centre(face, v), ring, 0.0);
    Some(keep_out(fauna, i, own, go, &t, guard, v, ring))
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
    let Some(own) = a.pack.map(|m| m.pack) else {
        return (goal, false);
    };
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
    let pup = a.pack.is_some_and(|m| m.pup);
    if !pup {
        if from == to || graph.walk_line_to(from, xz, goal, to) {
            return (goal, true);
        }
        let (graph, field) = fauna.den_path(view, founder, own, to);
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
    let own = a.pack?.pack;
    let phys = *fauna.config.founder(founder);
    let wade = pack_pup_wade_m(fauna, own, &phys)?;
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
    let (graph, field) = fauna.pup_den_path(view, founder, own, to, wade);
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

/// The pack tactic of [`steer`], before [`out_of_pit`].
#[allow(clippy::too_many_arguments)]
fn tactic(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    clock_on: bool,
    daylight: f64,
    held: Actions,
    occupancy: Option<crate::senses::Occ<'_>>,
) -> Option<Actions> {
    let a = fauna.animals[i];
    let m = a.pack?;
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    let t = phys.pack?;
    let h = phys.active_hunter()?;
    let rec = *fauna.pack(m.pack)?;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (dcx, dcz) = centre(rec.den, v);
    let d_den = distance(&a, dcx, dcz, ring);

    // REMAINS: a feast is a dead body, by remains id. It lasts while its record does: organic
    // matter on it, the record standing (ended at `fauna.remains.spent_fraction` of the body).
    // "While it has carrion" never ended — a bite diminishes with the stock
    // (`bite_half_stock`), so eating leaves dust, and a hungry member nibbled it while the pack
    // never hunted again (bellwing-finding item 2). `lies` is the face it lies on now.
    let lies = |fauna: &crate::live::Cx<'_>, c: u64| crate::remains::find(&fauna.remains, c).filter(|r| r.edible()).map(|r| r.site);
    let feast_left = |fauna: &crate::live::Cx<'_>, c: u64| lies(fauna, c).is_some();
    // At the carcass: its mouth reaches the feast's body, read from the body (as the bite
    // is), not from its heuristic's answer — that also stands with `feed` held while it
    // stalks a body close ahead, a packmate included, and read as eating it held a member
    // short of its feast for good (bellwing-finding item 2).
    let geometry = phys.body_at(a.body);
    let at_feast = |fauna: &crate::live::Cx<'_>, c: u64| {
        let cols = crate::body::mouth_columns(view, &a.pose, &geometry);
        crate::remains::find(&fauna.remains, c).is_some_and(|r| r.edible() && crate::body::mouth_reaches(r, i64::from(view.config.width), &cols, a.site.y))
    };
    let eat = Actions { forward: 0.0, turn: 0.0, feed: 1.0 };
    // Short of it, it walks on with no stop distance: a mouth takes a pool at its own
    // standing face, so a carcass on a face a step up is eaten only from that face.

    // A pup: at the pack's carcass when it lies by the den, else at the den.
    if m.pup {
        hint(fauna, a.id, "den");
        if let Some((fc, fs)) = rec.feast.and_then(|c| lies(fauna, c).map(|s| (c, s))) {
            let (fx, fz) = centre(fs, v);
            let (_, _, from_den) = {
                let (dx, dz) = crate::pose::wrapped_delta(dcx, dcz, fx, fz, ring);
                (dx, dz, (dx * dx + dz * dz).sqrt())
            };
            if from_den <= t.den_radius_m && a.eating {
                if at_feast(fauna, fc) {
                    hint(fauna, a.id, "feed");
                    return Some(eat);
                }
                if let Some(to) = pup_way_to(fauna, view, founder, &a, fs) {
                    hint(fauna, a.id, "feed");
                    return Some(route_go(fauna, view, &a, founder, to, ring, 1.0));
                }
            }
        }
        if d_den > 0.5 * t.den_radius_m {
            let (to, routed) = way_home(fauna, view, founder, &a, &geometry, &h, rec.den);
            return Some(if routed { route_go(fauna, view, &a, founder, to, ring, 0.0) } else { go_to(&a, to.0, to.1, ring, 0.0, 0.0) });
        }
        return Some(Actions {
            forward: 0.0,
            turn: held.turn,
            feed: held.feed,
        });
    }

    // SENSES-CORE: the record's tick-rate parts (scent) before the tactic reads it.
    crate::perception::refresh(fauna, i, view, occupancy, crate::perception::Want { scent: true, ..Default::default() });
    let manifest = fauna.config.manifest(founder);
    let guard = manifest.cruise_m_per_s * manifest.controller_period_s
        + (h.strike_reach_length_fraction + h.jaw_forward_length_fraction) * geometry.length_m;
    let own = m.pack;
    let clamp = |fauna: &crate::live::Cx<'_>, act: Actions| keep_out(fauna, i, own, act, &t, guard, v, ring);

    // Out of phase or finished its meal: travel home before resting. An unaffordable
    // or unreachable trip rests in place; emergencies still feed and hunt normally.
    if !a.emergency && (wants_rest(fauna, i, clock_on, daylight) || !a.eating) {
        if must_walk_home(fauna, i, view) {
            let (to, routed) = way_home(fauna, view, founder, &a, &geometry, &h, rec.den);
            if routed {
                hint(fauna, a.id, "den");
                return Some(clamp(fauna, route_go(fauna, view, &a, founder, to, ring, 0.0)));
            }
        }
        hint(fauna, a.id, "rest");
        return Some(Actions::REST);
    }

    // PIT-2, the litter at the den: the breeder carrying a litter (an open gestation) goes
    // home and stays within half the den radius — where its pups stay — until it gives birth,
    // so they are born where they live; not in an emergency. The probe's breeders gave birth
    // where they stood, 5 to 13 m from the den, and their pups walked home across ground they
    // could not cross (off the graph at a bend, or into water deeper than a pup wades) and
    // stood there for good.
    if t.whelp_at_den && rec.breeder == Some(a.id) && a.reproduction.escrow.is_some() && !a.emergency {
        hint(fauna, a.id, "den");
        // FINDINGS-FIX-2: the hold yields to a meal at home — hungry, it eats a carcass (the
        // pack's feast or one it knows of) lying within the den radius, as its pups do, and
        // stays home: no hunting, no carcass beyond the den radius.
        if a.eating {
            let in_den = |s: Site| {
                let (x, z) = centre(s, v);
                let (dx, dz) = crate::pose::wrapped_delta(dcx, dcz, x, z, ring);
                (dx * dx + dz * dz).sqrt() <= t.den_radius_m
            };
            if let Some(fc) = rec.feast.filter(|&c| lies(fauna, c).is_some_and(in_den)) {
                if at_feast(fauna, fc) {
                    hint(fauna, a.id, "feed");
                    return Some(clamp(fauna, eat));
                }
            }
            crate::perception::refresh(fauna, i, view, None, crate::perception::Want { carcasses: true, ..Default::default() });
            let mut sites: Vec<(f64, u64)> = rec
                .feast
                .into_iter()
                .chain(fauna.percept(a.id).map(|p| p.carcass_ids().collect::<Vec<_>>()).unwrap_or_default())
                .filter_map(|c| lies(fauna, c).filter(|&s| in_den(s)).map(|s| {
                    let (x, z) = centre(s, v);
                    (distance(&a, x, z, ring), c)
                }))
                .collect();
            sites.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
            sites.dedup_by_key(|p| p.1);
            for &(_, c) in &sites {
                if fauna.config.hunt.meal_first {
                    if let Some(go) = crate::hunt::meal_step_to(fauna, i, view, c) {
                        return Some(clamp(fauna, go));
                    }
                } else if let Some(s) = lies(fauna, c) {
                    if at_feast(fauna, c) {
                        return Some(clamp(fauna, eat));
                    }
                    let (x, z) = centre(s, v);
                    return Some(clamp(fauna, go_to(&a, x, z, ring, 0.0, 1.0)));
                }
            }
        }
        if d_den > 0.5 * t.den_radius_m {
            let (to, routed) = way_home(fauna, view, founder, &a, &geometry, &h, rec.den);
            let go = if routed { route_go(fauna, view, &a, founder, to, ring, 0.0) } else { go_to(&a, to.0, to.1, ring, 0.0, 0.0) };
            return Some(clamp(fauna, go));
        }
        return Some(Actions::REST);
    }

    let now = fauna.tick;
    if a.eating || a.emergency {
        fauna.ledger_mut().pack_hungry_samples += 1;
    }
    let adults: Vec<Animal> = fauna
        .animals
        .iter()
        .filter(|o| o.pack.is_some_and(|om| om.pack == own && !om.pup))
        .copied()
        .collect();
    // The leader's draw stands only while it keeps drawing: cleared at each of its samples
    // and set again by [`draw_step`] (so a leader that stops at a carcass leads no one).
    if pack_leader(&rec, &adults) == Some(a.id) {
        if let Some(p) = fauna.pack_mut(own) {
            p.drawn = None;
            p.drawn_scent = false;
        }
    }

    // The target: dropped when it is gone (its carcass becomes the pack's), after
    // `chase_give_up_s` without progress, when an adult's reserve is under the floor, when
    // it stands in another pack's territory, when no member has sensed it within the
    // pursuit's memory, or when the test goes badly (the break-off).
    if let Some(tid) = rec.target {
        let target = fauna.animal_by_id(tid).copied();
        let mut keep = false;
        let mut stood = false;
        match target {
            None => {
                // REMAINS: its dead body, by its own id, holding organic matter: a kill.
                let killed = feast_left(fauna, tid);
                if killed {
                    fauna.ledger_mut().pack_chase_kills += 1;
                    if let Some(old) = rec.feast.filter(|&f| f != tid) {
                        let eaten = rec.feast_eaten;
                        fauna.log_pack_event(crate::PackEvent::FeastEnd {
                            tick: now,
                            pack: own,
                            remains: old,
                            eaten,
                            why: crate::FeastEnd::Replaced,
                        });
                    }
                    if let Some(p) = fauna.pack_mut(own) {
                        if p.feast != Some(tid) {
                            p.feast_eaten = 0.0;
                        }
                        p.feast = Some(tid);
                    }
                }
                fauna.log_pack_event(crate::PackEvent::ChaseEnd {
                    tick: now,
                    pack: own,
                    why: if killed { crate::ChaseEnd::Killed } else { crate::ChaseEnd::Gone },
                    target: tid,
                    by: a.id,
                });
            }
            Some(o) => {
                let o_height = crate::body_of(&fauna.config, &o).map_or(0.0, |g| g.height_m);
                // CHURN, the give-up: `chase_give_up_s` without progress — the pack's nearest
                // member closing on the target by `chase_progress_m` past its nearest so far,
                // or work done on it (a wound or a pry gained, or turned over). A pack at a
                // hunkered body it is prying open, or closing on a fleeing one, keeps it.
                let (mut best_m, mut since) = (rec.chase_best_m, rec.chase_progress_tick);
                if let Some(k) = knows_of(fauna, i, tid, ring) {
                    let d = nearest_member(fauna, own, a.id, k.x, k.z, ring);
                    // FINDINGS-FIX-2, the breakaway: a target that leaves contact (the nearest
                    // so far within the close-in or the strike reach, the nearest now past it)
                    // restarts the measure from where it now is, as a chase restarting after a
                    // breakaway, so closing on it again counts.
                    let contact = t.close_in_m.max((h.strike_reach_length_fraction + h.jaw_forward_length_fraction) * geometry.length_m);
                    if best_m <= contact && d > contact {
                        best_m = d;
                    }
                    if d <= best_m - t.chase_progress_m {
                        best_m = d;
                        since = now;
                    }
                }
                let w = work_on(fauna, &o);
                if w > rec.chase_work + WORK_EPS {
                    since = now;
                }
                if let Some(p) = fauna.pack_mut(own) {
                    p.chase_best_m = best_m;
                    p.chase_progress_tick = since;
                    p.chase_work = w;
                }
                let late = now.saturating_sub(since) >= cubarium_voxel::ticks_at_least_one(t.chase_give_up_s);
                let spent = adults.iter().any(|b| spent(fauna, b, &t));
                // SENSES-CORE: the member's own focus follows what it and its packmates in
                // hearing know of the target; the pack gives it up when no awake adult has
                // sensed it within the pursuit's memory.
                if let Some(k) = knows_of(fauna, i, tid, ring) {
                    let p = fauna.side.percepts.entry(a.id).or_default();
                    if !(p.focus.known && p.focus.id == tid && p.focus.tick >= k.tick) {
                        p.focus = k;
                    }
                }
                let lost = !pack_knows(fauna, own, tid, ring);
                let out = knows_of(fauna, i, tid, ring).is_some_and(|k| trespass(fauna, own, k.x, k.z, &t, v, ring));
                // PACK-TUNE, the test: the target as this member knows it, weighed with the
                // members at hand around it; a prospect under `break_off_below` ends it.
                // FINDINGS-FIX: a test goes badly only once it has begun (approach, watch,
                // attack: MacNulty et al. 2007). Until a member is within the strike-test
                // distance (`2 × pack_radius_m`) of the target, the pack is still closing in
                // and is weighed as the commit weighed it: the members at hand around this
                // member (itself and the participants within `pack_radius_m`).
                // STRIKE, the height band: a target no member could strike from any face
                // beside it (perched or ledged out of its jaw band) is out of reach: its
                // prospect is 0, and the test breaks it off.
                // So is one, in a chase stalled `switch_stall_s`, that none of the pack's members
                // taking part can walk to within the chase's reach (`reach_steps`, the choice's
                // own bound): the probe's stuck-short chases had the prey on a ledge 1.5 m up or
                // 4-5 m down a cliff, the members walking straight into the face for the whole
                // give-up.
                let stalled_now = now.saturating_sub(since) >= cubarium_voxel::ticks_at_least_one(t.switch_stall_s);
                let unreachable = !(late || spent || out || lost)
                    && knows_of(fauna, i, tid, ring).is_some_and(|k| {
                        let graph = fauna.pack_routes(view, founder);
                        let Some(goal) = strike_node(&graph, &k, o_height, &geometry, &h, v) else {
                            return true;
                        };
                        if !stalled_now {
                            return false;
                        }
                        let (_, field) = fauna.pack_path(view, founder, own, goal, reach_steps(&t, manifest.cruise_m_per_s, v));
                        !adults.iter().filter(|b| b.id == a.id || participates(b, own)).any(|b| {
                            let (br, _) = node_radii(&phys.body_at(b.body), &h, v);
                            graph.node_near(b.site, (b.pose.x, b.pose.z), br).is_some_and(|j| field.contains_key(&j))
                        })
                    });
                let broke = !(late || spent || out || lost)
                    && (unreachable || knows_of(fauna, i, tid, ring).is_some_and(|k| {
                        let arrived = at_hand(fauna, own, a.id, k.x, k.z, 2.0 * t.pack_radius_m, ring);
                        let n = if arrived > 0 {
                            arrived
                        } else {
                            at_hand(fauna, own, a.id, a.pose.x, a.pose.z, t.pack_radius_m, ring)
                        };
                        prospect(fauna, i, &o, &k, n, ring) < t.break_off_below
                    }));
                if unreachable {
                    fauna.ledger_mut().pack_out_of_reach += 1;
                }
                keep = !(late || spent || out || lost || broke);
                stood = !keep && (late || broke);
                if !keep {
                    let why = if broke {
                        fauna.ledger_mut().pack_break_offs += 1;
                        crate::ChaseEnd::BrokeOff
                    } else if late {
                        crate::ChaseEnd::Late
                    } else if spent {
                        crate::ChaseEnd::Spent
                    } else if lost {
                        fauna.ledger_mut().pack_targets_lost += 1;
                        crate::ChaseEnd::Lost
                    } else {
                        crate::ChaseEnd::Trespass
                    };
                    fauna.log_pack_event(crate::PackEvent::ChaseEnd { tick: now, pack: own, why, target: tid, by: a.id });
                }
            }
        }
        if !keep {
            let alive = target.is_some();
            if let Some(p) = fauna.pack_mut(own) {
                p.target = None;
                if alive {
                    p.abandoned = Some(tid);
                }
            }
            if alive {
                shun(fauna, own, tid, t.shun_s);
                // STRIKE-2: given up late or broken off on an armoured body, the herd too.
                if let Some(o) = target.filter(|_| stood) {
                    leave_herd(fauna, own, &o, &t, ring);
                }
            }
        }
    }

    // CHURN, the commitment; CHURN2, only once stalled: a hungry member in a chase that has
    // gone `switch_stall_s` without progress (the give-up's progress above: no member closing
    // in, no work done on the target) weighs the other prey it knows of against the target
    // by what each is worth and how open it is ([`worth`]: prospect × body, with the pack's
    // participants for every one and no awareness factor), never by which is nearest a
    // member; distance only gates a candidate: no farther from the pack (its nearest member
    // taking part) than the target is. One worth at least `switch_margin` times the target
    // takes the hunt (the old one is not shunned). A pack closing on or working its target
    // never switches (MacNulty et al. 2007: wolves test,
    // then commit and stay on that animal; opportunism belongs to the choice, not to
    // abandoning one). The commit restarts the progress clock, so a pack switches at most
    // once per `switch_stall_s`.
    let stalled = fauna
        .pack(own)
        .is_some_and(|p| p.target.is_some() && now.saturating_sub(p.chase_progress_tick) >= cubarium_voxel::ticks_at_least_one(t.switch_stall_s));
    if stalled && (a.eating || a.emergency) && !adults.iter().any(|b| spent(fauna, b, &t)) {
        if let Some(tid) = fauna.pack(own).and_then(|p| p.target) {
            if let (Some(k), Some(o)) = (knows_of(fauna, i, tid, ring), fauna.animal_by_id(tid).copied()) {
                let n = adults.iter().filter(|b| b.id == a.id || participates(b, own)).count().max(1) as u32;
                let current = worth(fauna, i, &o, &k, n, &t, ring);
                let floor = t.switch_margin * current;
                let within_m = nearest_member(fauna, own, a.id, k.x, k.z, ring);
                if floor.is_finite() {
                    let (better, _) = choose(fauna, i, view, own, founder, &t, &geometry, &h, manifest.cruise_m_per_s, n, ring, Some(tid), floor, Weigh::Switch { within_m });
                    if let Some(c) = better {
                        fauna.ledger_mut().pack_switches += 1;
                        fauna.log_pack_event(crate::PackEvent::ChaseEnd { tick: now, pack: own, why: crate::ChaseEnd::Switched, target: tid, by: a.id });
                        commit(fauna, i, own, c, false, n, Some(tid), Some(current), ring);
                    }
                }
            }
        }
    }

    // The pack's carcass first (repair 3 item 5): while its carcass lasts, a member that wants
    // food eats there, and no new target is taken.
    //
    // With the meal rule ([`crate::HuntConfig::meal_first`]) a member walks to it as the meal
    // step walks to a carcass — along its route graph, given up and remembered fruitless after
    // `patrol_give_up_s` — and a member that cannot reach it, or has given it up, is not held
    // by it: it may hunt (VEILHOUND-DIAG: adults walked straight at a feast on the face below
    // their ledge, which their disc could not step down to, for the whole of a 6-minute probe
    // while the breeder starved, and took no target meanwhile).
    let joins = a.eating || a.emergency;
    let mut feast_usable = false;
    if let Some(fc) = fauna.pack(own).and_then(|p| p.feast) {
        if let Some(fs) = lies(fauna, fc) {
            feast_usable = true;
            if joins {
                hint(fauna, a.id, "feed");
                if at_feast(fauna, fc) {
                    return Some(clamp(fauna, eat));
                }
                if fauna.config.hunt.meal_first {
                    match crate::hunt::meal_step_to(fauna, i, view, fc) {
                        Some(go) => return Some(clamp(fauna, go)),
                        None => feast_usable = false,
                    }
                } else {
                    let (fx, fz) = centre(fs, v);
                    return Some(clamp(fauna, go_to(&a, fx, fz, ring, 0.0, 1.0)));
                }
            }
        } else {
            let eaten = fauna.pack(own).map_or(0.0, |p| p.feast_eaten);
            fauna.log_pack_event(crate::PackEvent::FeastEnd {
                tick: now,
                pack: own,
                remains: fc,
                eaten,
                why: crate::FeastEnd::Emptied,
            });
            if let Some(p) = fauna.pack_mut(own) {
                p.feast = None;
                p.feast_eaten = 0.0;
            }
        }
    }

    // HUNTER-MEAL: between hunts (no target), a member that wants food goes to a usable
    // carcass it can walk to and eats there before the pack takes a new target.
    if joins && fauna.pack(own).and_then(|p| p.target).is_none() {
        if let Some(go) = crate::hunt::meal_step(fauna, i, view) {
            hint(fauna, a.id, "feed");
            return Some(clamp(fauna, go));
        }
    }

    // A new target: a member that is hungry, with every adult above the floor and a packmate within
    // `pack_radius_m` takes the nearest prey it sees ahead (its cone's range) inside the
    // pack's window and outside every other territory. Alone, it hunts as the lanternjaw.
    let current = fauna.pack(own).and_then(|p| p.target);
    // The floor reads as the drop does: no chase begins while any adult is under it (else
    // a spent packmate drops each new target at the next sampling and the pack flips
    // between targets).
    let spent = adults.iter().any(|b| spent(fauna, b, &t));
    // Repair 2 item 7: the pack starts a hunt when at least half its adults want food or
    // any is in an emergency, and a member joins (here: takes the target) only if it
    // wants food or is in an emergency itself.
    if current.is_none() && !feast_usable && joins && pack_wants(&adults) && !spent {
        // A packmate nearby, as before (repair 2 item 7: any adult in an emergency starts
        // a hunt); the participants among them are counted for the measure.
        let near: Vec<&Animal> = adults
            .iter()
            .filter(|b| b.id != a.id && distance(&a, b.pose.x, b.pose.z, ring) <= t.pack_radius_m)
            .collect();
        let mates = near.len();
        let participating = near.iter().filter(|b| participates(b, own)).count();
        if mates > 0 {
            // Only prey it can reach on foot within the chase: on the taker's walking
            // route graph, at most `cruise × chase_give_up_s × route_reach_fraction` away by
            // route (bellwing-finding item 3, bellwing3 item 1: grazers on a cliff top 3 m
            // over the pack drew 74 timed-out chases in seed 1).
            // VEILHOUND-SEARCH, SENSES-CORE: what the member knows of (its own record and its
            // packmates' in hearing, [`known`]), where it was last sensed, takeable there
            // (main's rule was its own 2 m cone ahead).
            // PACK-TUNE, the prey choice: each weighed by its prospect with the members at
            // hand, its meat and its distance; the best first, none under the floor.
            let n = 1 + participating as u32;
            let (best, prev_score) = choose(fauna, i, view, own, founder, &t, &geometry, &h, manifest.cruise_m_per_s, n, ring, None, 0.0, Weigh::Choice);
            if let Some(c) = best {
                let prev = fauna.pack(own).and_then(|p| p.abandoned);
                commit(fauna, i, own, c, rec.drawn.is_some(), n, prev, prev_score, ring);
            }
        }
    }

    // The draw (VEILHOUND-SEARCH): a hungry pack with no target and no usable feast that
    // senses prey it cannot take yet (beyond its chase reach, or with no packmate by the
    // taker) on its route component goes there by route, its leader first ([`draw_step`]);
    // in reach the target choice above takes it.
    let draw_go = if joins
        && !feast_usable
        && !spent
        && pack_wants(&adults)
        && fauna.pack(own).is_some_and(|p| p.target.is_none())
        && pack_leader(&rec, &adults) == Some(a.id)
    {
        draw_step(fauna, i, view, own, founder, &t, &geometry, &h, rec.drawn, rec.drawn_scent)
    } else {
        None
    };
    if draw_go.is_some() {
        fauna.ledger_mut().pack_draw_lead_samples += 1;
    }

    // STRIKE, the last metres ([`close_in`]): close in on its target, on its level, a member
    // steers to its stand-off facing the prey — before the escape below, whose route step
    // walked members beside a prey into a wall toward the next node (CHURN-2: two members 20 s
    // at 0.25 m from a juvenile seedporter).
    if joins {
        if let Some(o) = fauna.pack(own).and_then(|p| p.target).and_then(|tid| knows_of(fauna, i, tid, ring)) {
            if let Some(act) = close_in(fauna, view, founder, &a, &o, &geometry, &h, &t, ring) {
                hint(fauna, a.id, "drive");
                return Some(clamp(fauna, act));
            }
        }
    }

    // Its motor was refused over the last interval (a wall, a ledge, a pocket): its own
    // heuristic's escape backs it off and turns it this sampling — unless it is chasing on
    // a route, whose next step is a move its body fits (bellwing4: the escape held members
    // in `Resting` beside a route; the route's step is the way out).
    let fb = a.founder_state.feedback;
    if fb.attempted_equivalent > 1e-12
        && fb.delivered_equivalent / fb.attempted_equivalent < fauna.config.teachers.motor_refused
    {
        let on_route = fauna
            .pack(own)
            .and_then(|p| p.target)
            .and_then(|tid| knows_of(fauna, i, tid, ring))
            .filter(|o| joins && distance(&a, o.x, o.z, ring) <= 2.0 * t.pack_radius_m)
            .and_then(|o| route_step(fauna, view, founder, own, &t, manifest.cruise_m_per_s, &a, &o, &geometry, &h, (o.x, o.z)));
        if let Some(p) = on_route {
            return Some(clamp(fauna, route_go(fauna, view, &a, founder, p, ring, 1.0)));
        }
        match draw_go {
            Some((nx, nz)) => return Some(clamp(fauna, go_to(&a, nx, nz, ring, 0.0, 1.0))),
            None => return Some(clamp(fauna, held)),
        }
    }

    // The chase: the adult nearest the target drives straight at it; the others go to
    // points `flank_offset_m` either side of it (across the driver's line), alternately
    // by id, and close in once there. Feed is held throughout: a prey in the capsule is
    // struck.
    // SENSES-CORE: at the target's last-known point, as this member knows it.
    if let Some(o) = fauna
        .pack(own)
        .and_then(|p| p.target)
        .and_then(|tid| knows_of(fauna, i, tid, ring))
        .filter(|_| joins)
    {
        let d_target = distance(&a, o.x, o.z, ring);
        if d_target <= 2.0 * t.pack_radius_m {
            // Repair 3 item 5: the driver and the flankers are the participants near the
            // target — awake and wanting food or in an emergency — never a fed adult.
            let hunters: Vec<Animal> = adults
                .iter()
                .filter(|b| {
                    (b.id == a.id || participates(b, own))
                        && distance(b, o.x, o.z, ring) <= 2.0 * t.pack_radius_m
                })
                .copied()
                .collect();
            let mut driver: Option<(f64, u64)> = None;
            for b in &hunters {
                let d = distance(b, o.x, o.z, ring);
                if driver.is_none_or(|(bd, bid)| d < bd || (d == bd && b.id < bid)) {
                    driver = Some((d, b.id));
                }
            }
            let driver_id = driver.map(|(_, id)| id);
            let stop = 0.5 * geometry.length_m;
            // On the route (bellwing3 item 1): a member that cannot walk straight to
            // where it is going goes to the next face on its route to the target's face.
            let routed = |fauna: &mut crate::live::Cx<'_>, gx: f64, gz: f64| -> Option<(f64, f64)> {
                route_step(fauna, view, founder, own, &t, manifest.cruise_m_per_s, &a, &o, &geometry, &h, (gx, gz))
            };
            let act = if driver_id == Some(a.id) {
                match routed(fauna, o.x, o.z) {
                    Some(p) => route_go(fauna, view, &a, founder, p, ring, 1.0),
                    None => go_to(&a, o.x, o.z, ring, stop, 1.0),
                }
            } else if let Some(p) = routed(fauna, o.x, o.z) {
                route_go(fauna, view, &a, founder, p, ring, 1.0)
            } else {
                let rank = hunters
                    .iter()
                    .filter(|b| Some(b.id) != driver_id && b.id < a.id)
                    .count();
                let side = if rank % 2 == 0 { 1.0 } else { -1.0 };
                let d_ref = driver_id
                    .and_then(|id| hunters.iter().find(|b| b.id == id))
                    .copied()
                    .unwrap_or(a);
                let (lx, lz, ld) = delta(&d_ref, o.x, o.z, ring);
                let (ux, uz) = if ld > 0.0 { (lx / ld, lz / ld) } else { a.pose.forward() };
                let (px, pz) = (uz * side, -ux * side);
                let (gx, gz) = (
                    o.x + px * t.flank_offset_m,
                    o.z + pz * t.flank_offset_m,
                );
                if distance(&a, gx, gz, ring) <= 0.5 {
                    go_to(&a, o.x, o.z, ring, stop, 1.0)
                } else {
                    go_to(&a, gx, gz, ring, 0.0, 1.0)
                }
            };
            // S2, the stalk: under the prey's hearing beyond the commit distance, still while
            // it looks up, then the rush.
            let act = match crate::vigil::stalk(fauna, &a, &o, d_target, act.forward) {
                Some(forward) => {
                    hint(fauna, a.id, "stalk");
                    Actions { forward, ..act }
                }
                None => {
                    hint(fauna, a.id, "drive");
                    act
                }
            };
            return Some(clamp(fauna, act));
        }
    }

    // The draw's leader walks to the prey, feed held: a prey met in its capsule is struck.
    if let Some((nx, nz)) = draw_go {
        return Some(clamp(fauna, go_to(&a, nx, nz, ring, 0.0, 1.0)));
    }
    // While its pack is drawn, a hungry member follows the draw's leader.
    let drawn_by = if joins { drawn_leader(fauna, own, &rec, &adults, a.id) } else { None };
    if drawn_by.is_some() {
        fauna.ledger_mut().pack_draw_follow_samples += 1;
    }

    // Together between hunts: an idle adult walks back to within `follow_radius_m` of the
    // breeder (of the draw's leader while the pack is drawn).
    if let Some(b) = drawn_by {
        if distance(&a, b.pose.x, b.pose.z, ring) > t.follow_radius_m {
            let (to, routed) = follow_step(fauna, i, view, own, founder, &b, &geometry, &h);
            let go = if routed { route_go(fauna, view, &a, founder, to, ring, 0.0) } else { go_to(&a, to.0, to.1, ring, 0.0, 0.0) };
            return Some(clamp(fauna, go));
        }
    } else if let Some(b) = rec
        .breeder
        .filter(|&b| b != a.id)
        .and_then(|b| adults.iter().find(|o| o.id == b))
        .copied()
    {
        if distance(&a, b.pose.x, b.pose.z, ring) > t.follow_radius_m {
            return Some(clamp(fauna, go_to(&a, b.pose.x, b.pose.z, ring, 0.0, 0.0)));
        }
    }

    // Its own heuristic: the lanternjaw's ambush, with no lure — but not its hold on a body
    // it does not take (VEILHOUND-DIAG). The ambush stalks and waits on any body in its cone,
    // and a pack keeps its members in one another's cones: a hungry member crept up on a
    // packmate until they stood on one point and waited there, the wait renewed every sample
    // the packmate stayed in sight, so the pack stood still for four hours (the main arm,
    // every seed). Likewise its stop for carrion at its mouth where no carcass stands (a smear
    // the lanternjaw's patrol already passes over). With the world's patrol on
    // ([`crate::HuntConfig::patrol`]), a hungry member with no target whose ambush holds it
    // with feed held (still, or creeping at the stalk) when no prey its pack takes is within
    // its sight ahead, and no carcass is at its mouth, patrols as the lanternjaw does
    // ([`crate::hunt::steer`]): patch to patch along its prey's food.
    if joins && fauna.config.hunt.patrol && fauna.pack(own).and_then(|p| p.target).is_none() && held.feed > 0.0 && held.forward <= fauna.config.teachers.stalk {
        let window = window_body(fauna, i, ring);
        let sight = manifest.cone_range_m;
        let (fx, fz) = a.pose.forward();
        // SENSES-CORE: a prey in its own record, where it was sensed.
        let prey_ahead = fauna.percept(a.id).is_some_and(|p| {
            p.tracks().iter().filter(|k| k.class == class::PREY).any(|k| {
                let (dx, dz, d) = delta(&a, k.x, k.z, ring);
                d <= sight
                    && dx * fx + dz * fz >= 0.0
                    && fauna.animal_by_id(k.id).is_some_and(|o| crate::predation::is_prey_in_window(&fauna.config, &a, o, window))
            })
        });
        if !prey_ahead && !crate::hunt::mouth_on_carcass(&fauna.remains, view, &a, &geometry) {
            // The breeder leads the search: a member keeps within the follow radius of
            // a breeder that wants food too, and the breeder (or a member whose breeder is
            // fed) patrols — so the pack moves together and a member that meets prey has a
            // packmate by it.
            let leader = drawn_by.or_else(|| {
                rec.breeder
                    .filter(|&b| b != a.id)
                    .and_then(|b| adults.iter().find(|o| o.id == b))
                    .filter(|b| b.eating || b.emergency)
                    .copied()
            });
            if let Some(b) = leader {
                return Some(clamp(fauna, go_to(&a, b.pose.x, b.pose.z, ring, t.follow_radius_m, 0.0)));
            }
            if let Some((go, _)) = crate::hunt::steer(fauna, i, view, fv, occupancy) {
                return Some(clamp(fauna, go));
            }
        }
    }
    Some(clamp(fauna, held))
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
#[path = "herding_pack_tests.rs"]
mod herding_pack_tests;

#[cfg(test)]
#[path = "path_s67_pack_tests.rs"]
mod path_s67_pack_tests;

#[cfg(test)]
#[path = "vh_wayhome_tests.rs"]
mod vh_wayhome_tests;
