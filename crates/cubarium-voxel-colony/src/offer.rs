//! **Orders are offers** (ORDERS-SIM-A; Wrysk, 2026-10-22: "agree with 6 completely", priority
//! dots "lets start with A"; `design/colony-orders-brainstorm-2026-10-22.md` "Combined model").
//! The player is the colonists' AI: it advises, it does not own them, so a colonist may decline
//! an order, and the reason is kept.
//!
//! **The rule.** In the serial assignment pass, before an idle colonist takes the job of the
//! nearest order it can reach, it weighs three burdens, each in 0..1, read from its own state:
//! **danger** — the larger of its fear reading (`crate::needs`: ½ alert after a hit, 1 fleeing)
//! and the nearness to the work of the nearest threat its own senses hold (its percept's fresh
//! threat tracks, the flight's own rule: 1 on the work, 0 at `danger_radius_m`); **hunger** — its
//! gut and reserve's reading (`crate::needs`, at least ½ with its eating latch on); **tiredness** —
//! 1 while its lineage's rhythm says its hour to rest is near (the sleep job's own test), else 0.
//! Hunger never weighs against **food work** (LANDING-PROVISIONS: a hunt, a butcher, a fruit
//! gather, a haul of food), the way the hungry eat: it refuses other work only.
//! Each is held against an allowance the order's dots buy: the knob's value at normal dots, plus
//! `allow_per_dot` for each dot above normal (less for each below). Danger's allowance is scaled
//! by the colonist's **bold** score through its lineage's temperament amplitude (`Mul`, the
//! temperament's one effect function), so the bold accept more risk and the shy less. Any burden
//! over its allowance refuses the offer, for the burden furthest over (ties: danger, hunger,
//! tiredness); the colonist then weighs the next nearest order, so a refusal never keeps it from
//! other work, and the order stays open for others. Danger is there because a colonist is a real
//! animal that a Veilhound eats; hunger and tiredness because its body, not the AI, decides when
//! it must eat and rest; temperament because the bold take the far hunt and the shy gather near
//! home. **A hunt weighs its own fight** (HUNT-ODDS, [`crate::quarry`], replacing HUNT-DANGER's
//! fixed danger 1 for a quarry that hunts colonists): its danger is at least the colonist's
//! estimate of the risk it runs per kill, from the strike machine's own quantities — its weapon
//! and body and those of the colonists already on the same fight, against the quarry's and the
//! striking kin it senses beside it. The quarry and those kin then leave the sensed-threat
//! nearness to the estimate (they are the fight, not threats near the work); other threats and
//! fled places count as ever. Nothing here scores or rewards an action: the rule reads the
//! body's state as it is.
//!
//! **Danger that remembers a flight** (FLEE-SITE; Wrysk's "Teo won't cross the ridge. Veilhound
//! scent this morning, and he's shy", `design/colony-orders-brainstorm-2026-10-22.md`). A threat
//! a colonist fled can leave its senses (occluded, behind it, lying still out of sight), and the
//! live capture of 2026-10-22 showed the cost: colonists took butcher orders beside a resting
//! pack, fled, and took them again seconds later, so no order finished. Each colonist now keeps
//! its own memory of the places it fled from ([`crate::Wary`]: the point its flight fled, where
//! it last knew the threat as the flight began, and when the flight ended), noted each boundary
//! from the flight its body actually made. Such a place counts in danger as a threat it senses
//! there would (its nearness to the work), times the memory's freshness: 1 while it flees, down
//! to 0 `fled_memory_s` after the flight ended. The offer is weighed again when the flight ends
//! (a job that yielded to it does not resume blindly: refused, its order opens again with the
//! refusal kept), unless it has a load in hands to deliver. Dots and bold still buy the
//! allowance as before. The memory is the colonist's own: one that did not flee does not know
//! (a colony that tells its people where the danger is, beacons, is a later idea).

use cubarium_voxel_fauna::temperament::{Kind, Sign, effect};
use cubarium_voxel_fauna::{Animal, FaunaConfig, OrderKnobs};

use crate::boundary::{Ctx, Seat};
use crate::designate::{DesignationKind, Refuse};

/// **A colonist's burdens**, each in 0..1 (module note).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Burdens {
    pub danger: f64,
    pub hunger: f64,
    pub tired: f64,
}

/// What seat `seat` carries before any work (its fear, hunger and tiredness), the threats its
/// senses hold, `(id, x, z)` metres, the places it fled from, `(x, z, freshness 0..1)`, and
/// everything it senses (HUNT-ODDS: what it weighs a hunt's fight from).
pub(crate) struct Weigher {
    fear: f64,
    hunger: f64,
    tired: f64,
    threats: Vec<(u64, f64, f64)>,
    fled: Vec<(f64, f64, f64)>,
    pub(crate) sensed: Vec<cubarium_voxel_fauna::perception::Track>,
}

impl Weigher {
    /// Seat `seat`'s state as the pass finds it.
    pub(crate) fn of(f: &Ctx<'_>, seat: &Seat) -> Weigher {
        let needs = crate::needs::of(&seat.body, f.config, seat.fleeing);
        let threats = f.view.threats(f.config, seat.id, f.tick, f.wrap, f.voxel_m);
        let sensed = f.view.sensed(f.config, seat.id, f.tick);
        let tired = if crate::jobs::sleep::wants(f, &seat.body) { 1.0 } else { 0.0 };
        let memory = f.knobs.orders.fled_memory_s * f64::from(cubarium_voxel_fauna::TICK_HZ);
        let fled = if memory > 0.0 {
            seat.wary.fled.iter().map(|p| (p.x, p.z, (1.0 - f.tick.saturating_sub(p.last) as f64 / memory).clamp(0.0, 1.0))).filter(|p| p.2 > 0.0).collect()
        } else {
            Vec::new()
        };
        Weigher { fear: needs.fear, hunger: needs.hunger, tired, threats, fled, sensed }
    }

    /// Its burdens for work at `at` (metres), with threats counted within `radius_m` of it the
    /// short way round the world `wrap`; `hunt` when the work is a hunt weighed by its fight
    /// ([`quarry`]): the fight's bodies leave the sensed threats, its danger joins.
    pub(crate) fn at(&self, at: [f64; 3], radius_m: f64, wrap: cubarium_voxel::WrapM, hunt: Option<&crate::quarry::Hunt>) -> Burdens {
        let nearness = |x: f64, z: f64| {
            let (dx, dz) = crate::route::wrapped(at[0], at[2], x, z, wrap);
            (1.0 - dx.hypot(dz) / radius_m).clamp(0.0, 1.0)
        };
        let fight = |id: u64| hunt.is_some_and(|h| h.bodies.binary_search(&id).is_ok());
        let near = if radius_m > 0.0 {
            let sensed = self.threats.iter().filter(|t| !fight(t.0)).map(|&(_, x, z)| nearness(x, z)).fold(0.0, f64::max);
            // FLEE-SITE: a place it fled from, as near, faded by the memory's freshness.
            self.fled.iter().map(|&(x, z, fresh)| fresh * nearness(x, z)).fold(sensed, f64::max)
        } else {
            0.0
        };
        // Even harmless quarry can be too large to finish before the hunt gives up.
        let odds = hunt.map_or(0.0, |h| if h.odds.odds == 0.0 { 1.0 } else { h.odds.danger });
        Burdens { danger: self.fear.max(near).max(odds), hunger: self.hunger, tired: self.tired }
    }
}

/// **HUNT-ODDS**: order `kind` for seat `seat`, with work at `at`, weighed by its fight when it
/// is a hunt ([`crate::quarry::hunt`], from what `w`'s senses hold); `None` for other work.
pub(crate) fn quarry(f: &Ctx<'_>, state: &crate::ColonyState, seat: &Seat, kind: &DesignationKind, w: &Weigher, at: [f64; 3]) -> Option<crate::quarry::Hunt> {
    crate::quarry::hunt(f, state, seat, kind, &w.sensed, at)
}

/// [`quarry`] with `mates` in the party too (HUNT-PARTY: a mustering party's other seats).
pub(crate) fn quarry_with(f: &Ctx<'_>, state: &crate::ColonyState, seat: &Seat, kind: &DesignationKind, w: &Weigher, at: [f64; 3], mates: &[crate::quarry::Hunter]) -> Option<crate::quarry::Hunt> {
    crate::quarry::hunt_with(f, state, seat, kind, &w.sensed, at, mates)
}

/// **FLEE-SITE: a flight's end weighs the order again** (module note): for colonist `me`, whose
/// job yielded to a flight that is now over, the burden its order is refused for, if any — its
/// order's work place weighed as an offer at the order's dots, with the places it fled from in
/// its memory. `None` with no order, with the order gone or its place unknown, or with a load in
/// its hands (it finishes the delivery: the leg ahead is the store, not the work).
pub(crate) fn reweigh(f: &crate::boundary::Frozen<'_>, me: &Seat) -> Option<Refuse> {
    if me.carry.load.is_some() {
        return None;
    }
    let d = f.state.designations.get(me.job.designation?)?;
    let goal = crate::assign::designation_goal(f.cx, f.state, &d.kind)?;
    let orders = f.knobs.orders;
    let w = Weigher::of(f.cx, me);
    let hunt = quarry(f.cx, f.state, me, &d.kind, &w, goal.at);
    let mut b = w.at(goal.at, orders.danger_radius_m, f.wrap, hunt.as_ref());
    // LANDING-PROVISIONS: hunger never refuses food work.
    if crate::assign::feeds(f.cx, f.state, f.routes, &d.kind, me) {
        b.hunger = 0.0;
    }
    weigh(&orders, f.config, &me.body, d.priority, b)
}

/// **The rule** (module note): `None` when body `body` takes an offer of `dots` with burdens
/// `b`, else the burden furthest over its allowance.
pub fn weigh(knobs: &OrderKnobs, config: &FaunaConfig, body: &Animal, dots: u8, b: Burdens) -> Option<Refuse> {
    let amplitude = body.founder.map_or(0.0, |f| config.founder(f).temperament.amplitude.bold);
    let danger = effect(knobs.allowance(knobs.danger_allow, dots), Kind::Mul, amplitude, Sign::Up, body.temperament.bold);
    let over = [
        (Refuse::Danger, b.danger - danger),
        (Refuse::Hunger, b.hunger - knobs.allowance(knobs.hunger_allow, dots)),
        (Refuse::Tired, b.tired - knobs.allowance(knobs.tired_allow, dots)),
    ];
    let mut worst: Option<(Refuse, f64)> = None;
    for (why, by) in over {
        if by > 0.0 && worst.is_none_or(|(_, w)| by > w) {
            worst = Some((why, by));
        }
    }
    worst.map(|(why, _)| why)
}
