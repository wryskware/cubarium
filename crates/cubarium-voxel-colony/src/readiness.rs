//! **Is this world ready for colonists?** (SUMMON-READY; Wrysk, 2026-10-22: "once a world is
//! advanced enough, you get the option to summon colonists"; 2026-10-24: "C was the plan" — the
//! summon unlocks once a world passes a readiness check, on any grown or saved world; the meat
//! comes from hunting, not carrion.) A pure read of the three layers, no write.
//!
//! **The rule** (`fauna.settlement.landing.ready`, [`ReadyKnobs`]). For a landing site, the food
//! in reach (within `reach_m`, horizontally, the short way round the world) must feed the party
//! for `days` world days once its provisions are gone — the provisions are not counted:
//! - **the need**: the party's meat for a day, [`crate::provisions_per_colonist`] (the
//!   colonist's awake upkeep over `DayClock::day_s`, at its meat yield, the same sizing as the
//!   landing's provisions) × the party × `days`;
//! - **prey**: `prey_take` of the organic matter ([`Animal::organic`], what a kill pools as
//!   carrion) of every body in reach a colonist may hunt — any other lineage's but one whose
//!   lineage hunts the colonist's (the offer rule's HUNT-DANGER relation: unarmed, a colonist
//!   does not take that work). Carcasses lying about never count (meat from hunting, 10-24);
//! - **fruit**: what the fruit-bearing stands and the latticevine faces in reach hold, times
//!   how often that stock turns over in `days` (the horizon over its hang time:
//!   the species' `fruit_drop_s`, the vine's `latticevine.fruit_s`; at least once). By
//!   Little's law the standing stock over its longest residence is a floor on the rate it sets
//!   at. Counted at the colonist's fruit yield against its meat yield (meat-equivalent);
//! - **ready** while prey ≥ `prey_share` × need, fruit ≥ `fruit_share` × need and prey + fruit ≥
//!   need. Each part that falls short is named with what it holds and what it lacks, in world
//!   days of the party's food.
//!
//! **The site** ([`report`]): the best of a square grid of candidate columns `site_step_m`
//! apart over the world's dry land (a support face with no free water on it, the top solid of
//! its column): the one whose worst part is furthest along (the smallest of have ÷ want over the
//! three), first in scan order on a tie. A summon lands its party there.

use cubarium_voxel::World;
use cubarium_voxel_fauna::{Animal, Fauna, FaunaConfig, Food, Founder, ReadyKnobs};
use cubarium_voxel_flora::Flora;
use serde::{Deserialize, Serialize};

/// A part of the food the check weighs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// Huntable prey in reach.
    Prey,
    /// Fruit in reach.
    Fruit,
    /// Prey and fruit together against the whole need.
    Food,
    /// No dry land to land on.
    Site,
}

/// One part that falls short, in meat-equivalent organic units and in world days of the
/// party's food.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shortfall {
    pub part: Part,
    /// What the reach holds of it.
    pub have: f64,
    /// What the rule asks of it.
    pub want: f64,
    /// `have` in world days of the party's food.
    pub have_days: f64,
    /// `want` in world days of the party's food.
    pub want_days: f64,
}

/// **The readiness report** (module note) at its best site.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Readiness {
    /// Whether a summon may land now.
    pub ready: bool,
    /// The landing point, metres (the site's top face, its column's centre); none without dry
    /// land.
    pub site: Option<[f64; 3]>,
    /// The party the check fed.
    pub party: u32,
    /// The party's meat for one world day, organic units.
    pub per_day: f64,
    /// What the reach must hold: `per_day × days`.
    pub need: f64,
    /// Prey counted (`prey_take` of the standing meat), organic units.
    pub prey: f64,
    /// The standing meat of the huntable bodies in reach, organic units.
    pub prey_standing: f64,
    /// Huntable bodies in reach.
    pub prey_animals: u32,
    /// Fruit counted over the days, meat-equivalent organic units.
    pub fruit: f64,
    /// The fruit hanging in reach now, organic units.
    pub fruit_standing: f64,
    /// `prey + fruit` in world days of the party's food.
    pub days_held: f64,
    /// The reach, metres, and the days asked, as the knobs said.
    pub reach_m: f64,
    pub days: f64,
    /// The parts that fall short (empty when ready).
    pub short: Vec<Shortfall>,
}

impl Readiness {
    /// **Why not, in plain words** (empty when ready): the parts that fall short, with what
    /// they hold and what the check asks, in days of the party's food.
    pub fn why(&self) -> String {
        if self.ready {
            return String::new();
        }
        let r = self.reach_m;
        let mut parts = Vec::new();
        for s in &self.short {
            parts.push(match s.part {
                Part::Site => "there is no dry land to land on".to_string(),
                Part::Prey => format!("too little prey to hunt within {r:.0} m ({:.1} of the {:.1} days of food it should give)", s.have_days, s.want_days),
                Part::Fruit => format!("too little fruit within {r:.0} m ({:.2} of the {:.2} days of food it should give)", s.have_days, s.want_days),
                Part::Food => format!("too little food within {r:.0} m ({:.1} of {:.1} days for {} colonists)", s.have_days, s.want_days, self.party),
            });
        }
        let mut text = String::from("Not ready for colonists yet: ");
        text.push_str(&parts.join("; "));
        text.push('.');
        text
    }
}

/// Whether a body of `a`'s lineage is one a colonist may hunt (module note): not a colonist, and
/// not of a lineage that hunts colonists.
pub fn huntable(config: &FaunaConfig, a: &Animal) -> bool {
    let Some(f) = a.founder else { return false };
    f != Founder::Colonist && !config.founder(f).active_hunter().is_some_and(|h| h.hunts(Founder::Colonist))
}

/// A food source at `(x, z)` metres holding `amount` (as the check counts it).
#[derive(Clone, Copy)]
struct Source {
    x: f64,
    z: f64,
    amount: f64,
    standing: f64,
}

/// **The report for a party of `party`** at the best site (module note), with the knobs
/// `fauna.settlement.landing.ready`.
pub fn report(world: &World, flora: &Flora, fauna: &Fauna, party: u32) -> Readiness {
    let sites = candidates(world, fauna.config().settlement.landing.ready.site_step_m);
    best(world, flora, fauna, party, &sites)
}

/// **The report at one site** `at` (metres) for a party of `party`.
pub fn report_at(world: &World, flora: &Flora, fauna: &Fauna, party: u32, at: [f64; 3]) -> Readiness {
    best(world, flora, fauna, party, &[at])
}

/// The candidate landing points (module note): every `step_m` (at least one cell) in x and z,
/// the column's centre on its top solid where that is a dry support face. Metres.
pub fn candidates(world: &World, step_m: f64) -> Vec<[f64; 3]> {
    let c = world.config();
    let v = c.voxel_m;
    let step = if step_m.is_finite() && step_m > 0.0 { ((step_m / v).round() as u32).max(1) } else { 1 };
    let view = world.view();
    let mut out = Vec::new();
    let mut z = step / 2;
    while z < c.depth {
        let mut x = step / 2;
        while x < c.width {
            let xi = i64::from(x);
            if let Some(y) = view.surface_y(xi, z).filter(|&y| view.is_support(xi, y, z) && !(view.water_depth_m(xi, y, z) > 0.0)) {
                out.push([(f64::from(x) + 0.5) * v, f64::from(y + 1) * v, (f64::from(z) + 0.5) * v]);
            }
            x += step;
        }
        z += step;
    }
    out
}

fn best(world: &World, flora: &Flora, fauna: &Fauna, party: u32, sites: &[[f64; 3]]) -> Readiness {
    let config = fauna.config();
    let k: ReadyKnobs = config.settlement.landing.ready;
    let c = world.config();
    let v = c.voxel_m;
    let day_s = c.day.day_s();
    let days = k.days.max(0.0);
    let per_day = crate::provisions_per_colonist(config, day_s) * f64::from(party);
    let need = per_day * days;
    let take = k.prey_take.clamp(0.0, 1.0);
    let prey: Vec<Source> = fauna
        .view()
        .animals
        .iter()
        .filter(|a| huntable(config, a))
        .map(|a| {
            let m = a.organic().max(0.0);
            Source { x: a.pose.x, z: a.pose.z, amount: take * m, standing: m }
        })
        .collect();
    // Fruit at the colonist's fruit yield over its meat yield.
    let phys = config.founder(Founder::Colonist);
    let (y_meat, y_fruit) = (phys.yield_by_food[Food::Carrion.index()], phys.yield_by_food[Food::Fruit.index()]);
    let worth = if y_meat > 0.0 { (y_fruit / y_meat).max(0.0) } else { 0.0 };
    let horizon_s = days * day_s;
    let turns = |hang_s: f64| if hang_s > 0.0 { (horizon_s / hang_s).max(1.0) } else { 1.0 };
    let fc = flora.config();
    let fv = flora.view();
    let mut fruit: Vec<Source> = fv
        .stands
        .iter()
        .filter(|s| s.fruit > 0.0)
        .map(|s| Source {
            x: (f64::from(s.site.x) + 0.5) * v,
            z: (f64::from(s.site.z) + 0.5) * v,
            amount: s.fruit * worth * turns(fc.species(s.species).fruit_drop_s),
            standing: s.fruit,
        })
        .collect();
    let vine_turns = turns(fc.latticevine.fruit_s);
    fruit.extend(fv.cover.iter().filter(|f| f.fruit > 0.0).map(|f| Source {
        x: (f64::from(f.face.x) + 0.5) * v,
        z: (f64::from(f.face.z) + 0.5) * v,
        amount: f.fruit * worth * vine_turns,
        standing: f.fruit,
    }));
    let wrap = c.wrap_m();
    let reach = k.reach_m.max(0.0);
    let sum = |src: &[Source], at: [f64; 3]| -> (f64, f64, u32) {
        let mut out = (0.0, 0.0, 0);
        for s in src {
            let (dx, dz) = wrap.delta((at[0], at[2]), (s.x, s.z));
            if dx.hypot(dz) <= reach {
                out.0 += s.amount;
                out.1 += s.standing;
                out.2 += 1;
            }
        }
        out
    };
    let wants = [(Part::Prey, k.prey_share.clamp(0.0, 1.0) * need), (Part::Fruit, k.fruit_share.clamp(0.0, 1.0) * need), (Part::Food, need)];
    let ratio = |have: f64, want: f64| if want > 0.0 { have / want } else { f64::INFINITY };
    let mut chosen: Option<(f64, Readiness)> = None;
    for &at in sites {
        let (p, p_standing, p_n) = sum(&prey, at);
        let (f, f_standing, _) = sum(&fruit, at);
        let haves = [p, f, p + f];
        let score = wants.iter().zip(haves).map(|(&(_, want), have)| ratio(have, want)).fold(f64::INFINITY, f64::min);
        if chosen.as_ref().is_some_and(|(s, _)| *s >= score) {
            continue;
        }
        let in_days = |x: f64| if per_day > 0.0 { x / per_day } else { 0.0 };
        let short: Vec<Shortfall> = wants
            .iter()
            .zip(haves)
            .filter(|&(&(_, want), have)| have < want)
            .map(|(&(part, want), have)| Shortfall { part, have, want, have_days: in_days(have), want_days: in_days(want) })
            .collect();
        let r = Readiness {
            ready: short.is_empty(),
            site: Some(at),
            party,
            per_day,
            need,
            prey: p,
            prey_standing: p_standing,
            prey_animals: p_n,
            fruit: f,
            fruit_standing: f_standing,
            days_held: in_days(p + f),
            reach_m: reach,
            days,
            short,
        };
        chosen = Some((score, r));
    }
    chosen.map(|(_, r)| r).unwrap_or(Readiness {
        ready: false,
        site: None,
        party,
        per_day,
        need,
        prey: 0.0,
        prey_standing: 0.0,
        prey_animals: 0,
        fruit: 0.0,
        fruit_standing: 0.0,
        days_held: 0.0,
        reach_m: reach,
        days,
        short: vec![Shortfall { part: Part::Site, have: 0.0, want: 0.0, have_days: 0.0, want_days: 0.0 }],
    })
}
