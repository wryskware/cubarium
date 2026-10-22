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
//! Each is held against an allowance the order's dots buy: the knob's value at normal dots, plus
//! `allow_per_dot` for each dot above normal (less for each below). Danger's allowance is scaled
//! by the colonist's **bold** score through its lineage's temperament amplitude (`Mul`, the
//! temperament's one effect function), so the bold accept more risk and the shy less. Any burden
//! over its allowance refuses the offer, for the burden furthest over (ties: danger, hunger,
//! tiredness); the colonist then weighs the next nearest order, so a refusal never keeps it from
//! other work, and the order stays open for others. Danger is there because a colonist is a real
//! animal that a Veilhound eats; hunger and tiredness because its body, not the AI, decides when
//! it must eat and rest; temperament because the bold take the far hunt and the shy gather near
//! home. A hunt whose target's lineage hunts the colonist's (the flight's own relation) puts
//! that threat on the work, danger 1, asleep or awake and sensed or not (HUNT-DANGER): a
//! predator as the quarry is the most dangerous work there is. Nothing here scores or rewards
//! an action: the rule reads the body's state as it is.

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

/// What seat `seat` carries before any work (its fear, hunger and tiredness), and the threats
/// its senses hold, `(x, z)` metres.
pub(crate) struct Weigher {
    fear: f64,
    hunger: f64,
    tired: f64,
    threats: Vec<(f64, f64)>,
}

impl Weigher {
    /// Seat `seat`'s state as the pass finds it.
    pub(crate) fn of(f: &Ctx<'_>, seat: &Seat) -> Weigher {
        let needs = crate::needs::of(&seat.body, f.config, seat.fleeing);
        let threats = f.view.threats(f.config, seat.id, f.tick, f.ring_m, f.voxel_m).into_iter().map(|(_, x, z)| (x, z)).collect();
        let tired = if crate::jobs::sleep::wants(f, &seat.body) { 1.0 } else { 0.0 };
        Weigher { fear: needs.fear, hunger: needs.hunger, tired, threats }
    }

    /// Its burdens for work at `at` (metres), with threats counted within `radius_m` of it on a
    /// ring `ring_m` round; `quarry` when the work's own target is a threat ([`quarry`]).
    pub(crate) fn at(&self, at: [f64; 3], radius_m: f64, ring_m: f64, quarry: bool) -> Burdens {
        let near = if quarry {
            1.0
        } else if radius_m > 0.0 {
            self.threats
                .iter()
                .map(|&(x, z)| {
                    let (dx, dz) = crate::route::wrapped(at[0], at[2], x, z, ring_m);
                    (1.0 - dx.hypot(dz) / radius_m).clamp(0.0, 1.0)
                })
                .fold(0.0, f64::max)
        } else {
            0.0
        };
        Burdens { danger: self.fear.max(near), hunger: self.hunger, tired: self.tired }
    }
}

/// **HUNT-DANGER**: whether order `kind` hunts a body that is a threat to `body` (its lineage
/// hunts the colonist's: [`cubarium_voxel_fauna::perception::threat_to`]), whatever its state.
pub(crate) fn quarry(f: &Ctx<'_>, body: &Animal, kind: &DesignationKind) -> bool {
    let DesignationKind::Hunt { animal } = *kind else { return false };
    f.view.body(animal).is_some_and(|t| cubarium_voxel_fauna::perception::threat_to(f.config, body, t))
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
