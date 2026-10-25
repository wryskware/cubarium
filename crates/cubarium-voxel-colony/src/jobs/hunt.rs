//! **Hunt** (J-WOOD-MEAT; colony P1 §2.3.5, §7.6): approach on the route, `Out::Strike` (the
//! strike intent), and at the kill hand on to a `Butcher` designation of the carcass's site.
//!
//! A [`DesignationKind::Hunt`] names one animal. The job never hits it: each tick it is close it
//! **asks** the animal layer's act for a strike (the CONTRACT's strike-intent queue), and the act
//! runs the predators' own strike machine for it — the capsule and line-of-reach test, the
//! windup, the cost at the thrust, the contact against where the prey is then, its guard,
//! armour and dodge on a keyed draw, the recovery — in serial order with the wildlife's
//! strikes (`cubarium_voxel_fauna`'s `step/act.rs`). A kill is the animal layer's like any
//! other: its corpse pools as carrion on its site, its cause `killed_by` the colonist lineage.
//!
//! The job's machine:
//! 1. **`Travel`** (the chase). Far from the prey it follows its route toward the prey's
//!    current block of columns ([`CHASE_BLOCK`]); within `wood_meat.strike_ask_m` it faces the
//!    prey, closes straight to its strike's reach, and asks for a strike every tick (the act
//!    starts one only when the strike can meet the prey, and none while one runs or recovers).
//!    It remembers where it last saw the prey (its job's target: the prey's support face).
//!    It gives up after `wood_meat.hunt_give_up_s` (the designation opens again).
//! 2. **The kill** (the prey gone from the layer): it looks for the carcass round where it last
//!    saw the prey (`wood_meat.carcass_search_cells`; the nearest carcass record whose pool holds
//!    carrion) and asks for the hand-off — a `Butcher` op on that site, which at Commit closes
//!    the hunt and opens a butcher designation there (`jobs::butcher`) — and **`Await`s** it.
//!    Then it is done; whoever is nearest, often the hunter, butchers.

use cubarium_voxel_fauna::{Actions, Animal, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;

use crate::assign::Target;
use crate::boundary::{Frozen, Out, Seat};
use crate::designate::DesignationKind;
use crate::jobs::Phase;
use crate::ops::Request;
use crate::route::{Goal, GoalKey, Travel};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// **The chase's route goal is the prey's block of this many columns square** (x and z), so a
/// moving prey asks for a new route field only when it crosses into another block (a field is a
/// search over the whole graph), not every cell. A route-cache granularity, not a world number.
pub const CHASE_BLOCK: u32 = 4;

/// The hunted animal, for job `me`.
fn prey_of(f: &Frozen<'_>, me: &Seat) -> Option<u64> {
    match f.state.designations.get(me.job.designation?)?.kind {
        DesignationKind::Hunt { animal } => Some(animal),
        _ => None,
    }
}

/// The chase's route goal: the top of the prey's support face, its column snapped to its
/// [`CHASE_BLOCK`].
fn chase_goal(f: &Frozen<'_>, prey: &Animal) -> Goal {
    let w = f.world.config.width;
    let b = CHASE_BLOCK.max(1);
    let site = Site { x: (prey.site.x / b * b) % w.max(1), y: prey.site.y, z: prey.site.z / b * b };
    Goal { key: GoalKey::Site(site), at: crate::jobs::butcher::site_at(site, f.voxel_m), reach_m: f.knobs.reach_m }
}

/// Horizontal (wrapped) distance from `body` to `prey`.
fn apart(f: &Frozen<'_>, body: &Animal, prey: &Animal) -> f64 {
    let (dx, dz) = crate::route::wrapped(body.pose.x, body.pose.z, prey.pose.x, prey.pose.z, f.wrap);
    dx.hypot(dz)
}

/// Where it travels this tick: the prey's block while it is far (a route field); none close
/// (it closes straight) or after the kill.
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    if me.job.phase != Phase::Travel {
        return None;
    }
    let prey = f.view.body(prey_of(f, me)?)?;
    (apart(f, &me.body, prey) > f.knobs.wood_meat.strike_ask_m).then(|| chase_goal(f, prey))
}

/// The actions that face `prey` and close on it to `stop_m` (centre to centre), feed 0.
fn close_on(f: &Frozen<'_>, body: &Animal, prey: &Animal, stop_m: f64, forward: f64) -> Actions {
    let d = apart(f, body, prey);
    match crate::route::steer(body, (prey.pose.x, prey.pose.z), 0.0, f.wrap) {
        Some(mut a) => {
            a.forward = if d > stop_m { a.forward * forward } else { 0.0 };
            a
        }
        None => Actions::REST,
    }
}

/// The carcass round `last` (the prey's last-seen support face): the nearest ground entry with a
/// carcass record and carrion, within `cells` columns and twice that in height; ties by site.
fn carcass_near(f: &Frozen<'_>, last: Site, cells: u32) -> Option<Site> {
    let view = f.flora.view();
    let (w, h) = (f.world.config.width, f.world.config.height);
    let wrap = f.world.config.wrap();
    let r = i64::from(cells);
    let mut best: Option<(i64, Site)> = None;
    for dy in -2 * r..=2 * r {
        let y = i64::from(last.y) + dy;
        if y < 0 || y >= i64::from(h) {
            continue;
        }
        for dz in -r..=r {
            // z wraps on a torus; past a ring's wall there is nothing.
            let Some(z) = wrap.z(i64::from(last.z) + dz) else { continue };
            for dx in -r..=r {
                let x = (i64::from(last.x) + dx).rem_euclid(i64::from(w.max(1)));
                let site = Site { x: x as u32, y: y as u32, z };
                let Some(g) = view.ground_at(site) else { continue };
                if g.carcass.is_none() || !(g.carrion > 0.0) {
                    continue;
                }
                let k = dx * dx + dz * dz + dy * dy;
                if best.is_none_or(|(b, s)| (k, site) < (b, s)) {
                    best = Some((k, site));
                }
            }
        }
    }
    best.map(|(_, s)| s)
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let knobs = f.knobs;
    let wm = knobs.wood_meat;
    match job.phase {
        Phase::Travel => {
            let Some(animal) = prey_of(f, me) else {
                out.push(Out::Done);
                return;
            };
            let Some(prey) = f.view.body(animal) else {
                out.push(Out::Hold(Actions::REST));
                // Listed but not free this tick (set aside, a pending spawn): it waits.
                if f.view.bodies().binary_search_by_key(&animal, |a| a.id).is_ok() {
                    return;
                }
                // Gone from the layer: the kill (or another death). The hand-off.
                let last = match job.target {
                    Some(Target::Site(c)) => Some(Site { x: c[0], y: c[1], z: c[2] }),
                    _ => None,
                };
                let Some(last) = last else {
                    out.push(Out::TargetGone);
                    return;
                };
                let Some(site) = carcass_near(f, last, wm.carcass_search_cells) else {
                    out.push(Out::TargetGone);
                    return;
                };
                out.push(Out::Job(job.at(Phase::Await, f.tick)));
                out.push(Out::Request(Request::Butcher { site }));
                return;
            };
            if f.tick.saturating_sub(job.since) > SettlementConfig::ticks(wm.hunt_give_up_s, TICK_HZ) {
                out.push(Out::Hold(Actions::REST));
                out.push(Out::Done);
                return;
            }
            // Where it last saw the prey.
            let seen = Target::Site([prey.site.x, prey.site.y, prey.site.z]);
            let mut next = job;
            if job.target != Some(seen) {
                next.target = Some(seen);
                out.push(Out::Job(next));
            }
            let d = apart(f, body, prey);
            if d <= wm.strike_ask_m {
                // Close: face it, close to the strike's reach, and ask.
                let phys = f.config.founder(body.founder.unwrap_or(cubarium_voxel_fauna::Founder::Colonist));
                let geometry = phys.body_at(body.body);
                let prey_r = cubarium_voxel_fauna::body_of(f.config, prey).map_or(0.0, |b| b.footprint_radius());
                let s = wm.strike;
                let stop = geometry.footprint_radius() + prey_r + geometry.length_m * (s.hand_forward_length_fraction + 0.5 * s.reach_length_fraction);
                out.push(Out::Hold(close_on(f, body, prey, stop, wm.chase_forward)));
                out.push(Out::Strike(animal));
                return;
            }
            let goal = chase_goal(f, prey);
            match f.travel(body, &goal, knobs.reach_m) {
                Travel::Arrived => out.push(Out::Hold(close_on(f, body, prey, 0.0, wm.chase_forward))),
                Travel::Go(mut a) => {
                    a.forward *= wm.chase_forward;
                    out.push(Out::Hold(a));
                }
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    if f.tick.saturating_sub(job.since) > SettlementConfig::ticks(knobs.blocked_after_s, TICK_HZ) {
                        out.push(Out::Done);
                    }
                }
            }
        }
        Phase::Await => {
            out.push(Out::Hold(Actions::REST));
            let Some(op) = job.op else {
                out.push(Out::Done);
                return;
            };
            match f.state.receipts.0.get(&op) {
                None if f.state.ops.0.contains_key(&op) => {}
                None => out.push(Out::Done),
                Some(r) => {
                    out.push(Out::Consume(op));
                    // STATIONS-A: a kill handed on is a hunt's practice.
                    if matches!(r.outcome, crate::ops::Outcome::Committed(_)) {
                        out.push(Out::Practice(crate::stations::Trade::Hunt));
                    }
                    out.push(Out::Done);
                }
            }
        }
        _ => out.push(Out::Done),
    }
}

/// **Dev op: designate animal `animal` for hunting** (tests, the quick; the session's
/// designations are SESSION-COLONY's): its id. Between ticks only.
pub fn designate(fauna: &mut cubarium_voxel_fauna::Fauna, animal: u64) -> Result<u64, String> {
    if target(fauna, animal).is_none() {
        return Err(format!("no animal {animal}"));
    }
    crate::offer(fauna, DesignationKind::Hunt { animal }, None, true)
}

/// The job's live-target check, also used by the brush and its target query.
pub fn target(fauna: &cubarium_voxel_fauna::Fauna, animal: u64) -> Option<&Animal> {
    let animals = fauna.view().animals;
    animals.binary_search_by_key(&animal, |a| a.id).ok().map(|i| &animals[i])
}
