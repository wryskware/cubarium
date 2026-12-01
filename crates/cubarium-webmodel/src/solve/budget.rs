//! **One species' budget numbers the yardsticks read**, from the sim's own laws on a
//! resolved parameter set: the Food Book's arithmetic (`examples/food_book.rs`), reduced to
//! the lines a yardstick compares with real animals. Every number here is a pure function of
//! the parameters and a measured "typical day" (awake share and motor effort), so one
//! evaluation takes well under a millisecond per species except the growth run.
//!
//! Two rules the webmodel does not carry are mirrored with their source, as the Food Book
//! mirrors them: healing (`step/maintenance.rs` `heal`) and the nursing and provisioning
//! transfer rates (`nurse.rs` `Nursing::nurse_rate_per_s`, `body.rs`
//! `Pack::provision_rate_per_s`, per unit of the giver's body).

use std::collections::BTreeMap;

use cubarium_voxel_fauna::{BirthMode, DT, FaunaConfig, Food, Founder};
use cubarium_voxel_sim::params::Params;

use crate::fauna::{laws, Body};

/// The measured share of time awake and the motor effort while awake (the Food Book's
/// "typical day", `runs.json` `budget_inputs`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Typical {
    pub awake: f64,
    pub effort: f64,
}

/// Mineral per organic unit of each food class, by [`Food::index`]: the registry path the
/// Food Book reads for each (`mineral_path` there), with litter's the starter litter's
/// (an assumption the Food Book records).
pub fn mineral_path(food: Food) -> &'static str {
    match food {
        Food::Foliage => "flora.vaulttree.n_tissue",
        Food::CapTissue => "flora.glowcap.n_tissue",
        Food::Film => "flora.film_n_tissue",
        Food::Carrion => "fauna.founders.frondgrazer.core.n_tissue",
        Food::Larva => "fauna.founders.bellwing.core.n_tissue",
        Food::Nectar => "flora.bloomcrown.nectar_mineral_fraction",
        Food::Fruit => "flora.lanternberry.fruit_mineral_fraction",
        Food::Litter => "fauna.founding.starter_litter_mineral_fraction",
    }
}

/// [`mineral_path`] for every food, read from `p`'s registry dump.
pub fn minerals(p: &Params) -> Result<[f64; Food::COUNT], String> {
    let dump: BTreeMap<String, String> = p.dump()?.into_iter().map(|l| (l.path, l.value)).collect();
    let mut m = [0.0; Food::COUNT];
    for food in Food::ALL {
        let path = mineral_path(food);
        let v = dump.get(path).ok_or_else(|| format!("{path}: not in the registry dump"))?;
        m[food.index()] = v.parse().map_err(|_| format!("{path} = {v}: not a number"))?;
    }
    Ok(m)
}

/// One tick's digestion of a full stomach of `food` into an empty reserve and fuel, per
/// second: (to reserve, to fuel). The Food Book's `full_stomach_tick`.
fn full_stomach(cfg: &FaunaConfig, f: Founder, body: f64, food: Food, mineral: f64) -> (f64, f64) {
    let k = cfg.founder(f).gut.capacity(body);
    let mut b = Body { body, ..Body::default() };
    b.stomach[food.index()] = k;
    b.stomach_mineral[food.index()] = Some(mineral * k);
    laws::digest(cfg, f, &mut b, DT);
    (b.reserve / DT, b.fuel / DT)
}

/// What a species' budget gives the yardsticks, adult unless named otherwise. `None` where
/// the line does not apply (no nursing, no free-living growth).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeciesBudget {
    /// The adult's gut ceiling on each diet food over its awake upkeep
    /// (`laws::gut_ceiling_per_s` / `laws::upkeep_per_s` awake): the Food Book's
    /// `headroom_rest`. `None` off the diet.
    pub scope: [Option<f64>; Food::COUNT],
    /// The largest of [`SpeciesBudget::scope`].
    pub scope_best: Option<f64>,
    /// A full reserve over the typical day's upkeep and motor, in game days
    /// (`fauna.life.ecological_day_s`).
    pub fast_days: f64,
    /// A full reserve over body + reserve + fuel (the Food Book's fat share).
    pub fat_share: f64,
    /// The assimilation yield of each diet food (`yield_by_food`); `None` off the diet.
    pub yields: [Option<f64>; Food::COUNT],
    /// The adult's best reserve gain at a full stomach, per second (the Food Book's
    /// `best_reserve_gain`): what it can earn above the typical day's costs.
    pub best_reserve_gain: f64,
    /// The typical day's upkeep and motor, per second (the adult's non-breeding need).
    pub costs: f64,
    /// Nursing: `1 + milk / costs` (her intake while nursing over her non-breeding intake)
    /// and `milk / best_reserve_gain` (the transfer over what she can earn).
    pub lactation_scope: Option<f64>,
    pub lactation_over_gain: Option<f64>,
    /// Provisioning (a pack adult feeding a pup), the same two lines.
    pub provision_scope: Option<f64>,
    pub provision_over_gain: Option<f64>,
    /// Healing at full speed over the awake upkeep: the raise over resting metabolism.
    pub heal_raise: f64,
    /// Organic a half wound costs to heal, as a share of the body.
    pub heal_half_wound: f64,
    /// Hours from birth to adult size with the stomach always full of its best food at birth
    /// size, over the median life in hours. `None` for a lineage with no free-living growth
    /// (the bellwing's larva); infinite for one that is not adult within
    /// [`GROWTH_LIMIT_LIVES`] median lives (or starves on a full stomach).
    pub growth_over_life: Option<f64>,
    pub hours_to_adult: Option<f64>,
}

impl SpeciesBudget {
    /// A metric by its spec name, with the food it is read on where it takes one.
    pub fn metric(&self, name: &str, food: Option<Food>) -> Result<Option<f64>, String> {
        let per_food = |v: &[Option<f64>; Food::COUNT]| food.map(|f| v[f.index()]).ok_or_else(|| format!("metric `{name}` needs a food"));
        Ok(match name {
            "scope" => match food {
                Some(f) => self.scope[f.index()],
                None => self.scope_best,
            },
            "fast_days" => Some(self.fast_days),
            "fat_share" => Some(self.fat_share),
            "yield" => per_food(&self.yields)?,
            "lactation_scope" => self.lactation_scope,
            "lactation_over_gain" => self.lactation_over_gain,
            "provision_scope" => self.provision_scope,
            "provision_over_gain" => self.provision_over_gain,
            "heal_raise" => Some(self.heal_raise),
            "heal_half_wound" => Some(self.heal_half_wound),
            "growth_over_life" => self.growth_over_life,
            _ => return Err(format!("unknown static metric `{name}`")),
        })
    }
}

/// How many median lives the growth run steps before calling a lineage "never adult" (every
/// yardstick on it sits far below one life).
pub const GROWTH_LIMIT_LIVES: f64 = 1.5;

/// The static metric names [`SpeciesBudget::metric`] answers.
pub const STATIC_METRICS: [&str; 11] = [
    "scope", "fast_days", "fat_share", "yield", "lactation_scope", "lactation_over_gain", "provision_scope", "provision_over_gain", "heal_raise",
    "heal_half_wound", "growth_over_life",
];

/// **Hours from a newborn to `body_max`** with the stomach held full of `food` and the sim's
/// order stepped (upkeep and motor, digestion, growth: `step/begin.rs`) at `dt` seconds: the
/// Food Book's `growth_hours` `gut_limited`, at a coarser step (the stomach is refilled each
/// step, so a step of `dt` digests `1 − e^{−dt/τ}` of it; at 5 s against digestion times of
/// minutes this is within a few per cent of the 1 s run, tested). Stops at `limit_h`.
pub fn hours_to_adult(cfg: &FaunaConfig, f: Founder, food: Food, mineral: f64, t: Typical, dt: f64, limit_h: f64) -> Option<f64> {
    let ph = cfg.founder(f);
    let sc = &ph.core;
    let r = sc.reproduction;
    let package = if r.mode == BirthMode::Gestation { sc.birth_cost } else { r.egg_organic };
    let mut b = Body { body: sc.body_min, reserve: (package - sc.body_min).max(0.0), ..Body::default() };
    let adult = 0.999 * sc.body_max;
    let limit_s = limit_h * 3600.0;
    let mut t_s = 0.0;
    while t_s < limit_s {
        let before = b.body;
        let k = ph.gut.capacity(b.body);
        b.stomach = [0.0; Food::COUNT];
        b.stomach_mineral = [None; Food::COUNT];
        b.stomach[food.index()] = k;
        b.stomach_mineral[food.index()] = Some(mineral * k);
        let want = (laws::upkeep_per_s(ph, b.body, t.awake) + laws::motor_per_s(ph, b.body, t.awake, t.effort)) * dt;
        laws::respire(sc, &mut b, want);
        laws::digest(cfg, f, &mut b, dt);
        laws::grow(sc, &mut b, dt);
        t_s += dt;
        if b.body < sc.body_min {
            return None;
        }
        if b.body >= adult {
            let cross = t_s - dt + dt * (adult - before) / (b.body - before);
            return Some(cross / 3600.0);
        }
    }
    None
}

/// **Species `f`'s budget** on `p`. `growth_dt` is the growth run's step (s).
pub fn species_budget(p: &Params, f: Founder, t: Typical, minerals: &[f64; Food::COUNT], growth_dt: f64) -> SpeciesBudget {
    let ph = p.fauna.founder(f);
    let sc = &ph.core;
    let body = sc.body_max;
    let day = p.fauna.life.ecological_day_s;
    let cap = sc.reserve_of(body);
    let up_awake = laws::upkeep_per_s(ph, body, 1.0);
    let costs = laws::upkeep_per_s(ph, body, t.awake) + laws::motor_per_s(ph, body, t.awake, t.effort);
    let mut out = SpeciesBudget { costs, ..SpeciesBudget::default() };
    let mut best_gain = f64::NEG_INFINITY;
    let mut scope_best: Option<f64> = None;
    for food in ph.diet.foods() {
        let k = food.index();
        let ceiling = laws::gut_ceiling_per_s(&p.fauna, f, body, food);
        let s = ceiling / up_awake;
        out.scope[k] = Some(s);
        scope_best = Some(scope_best.map_or(s, |b: f64| b.max(s)));
        out.yields[k] = Some(ph.yield_for(food));
        let (to_reserve, to_fuel) = full_stomach(&p.fauna, f, body, food, minerals[k]);
        best_gain = best_gain.max(to_reserve - (costs - to_fuel).max(0.0));
    }
    out.scope_best = scope_best;
    out.best_reserve_gain = best_gain;
    out.fast_days = cap / costs / day;
    out.fat_share = cap / (body + cap + sc.fuel_cap * body);
    if ph.nursing.on() {
        let milk = ph.nursing.nurse_rate_per_s * body;
        out.lactation_scope = Some(1.0 + milk / costs);
        out.lactation_over_gain = Some(milk / best_gain);
    }
    if let Some(k) = ph.pack {
        let give = k.provision_rate_per_s * body;
        out.provision_scope = Some(1.0 + give / costs);
        out.provision_over_gain = Some(give / best_gain);
    }
    // CARE-COSTS: a lineage's own `heal_cost` override, else the shared one (the sim's rule).
    let pred = &p.fauna.predation;
    let heal_cost = ph.heal_cost.unwrap_or(pred.heal_cost);
    out.heal_raise = heal_cost * body * pred.wound_heal_per_s / up_awake;
    out.heal_half_wound = 0.5 * heal_cost;
    if ph.larva.is_none() && sc.lifespan_median_s > 0.0 {
        // The food growth is judged on: the best reserve gain at birth size (the Food Book's).
        let b0 = sc.body_min;
        let c0 = laws::upkeep_per_s(ph, b0, t.awake) + laws::motor_per_s(ph, b0, t.awake, t.effort);
        let grow_food = ph
            .diet
            .foods()
            .map(|food| {
                let (r, fu) = full_stomach(&p.fauna, f, b0, food, minerals[food.index()]);
                (food, r - (c0 - fu).max(0.0))
            })
            .fold(None, |acc: Option<(Food, f64)>, x| match acc {
                Some(a) if a.1 >= x.1 => Some(a),
                _ => Some(x),
            });
        if let Some((food, _)) = grow_food {
            let life_h = sc.lifespan_median_s / 3600.0;
            out.hours_to_adult = hours_to_adult(&p.fauna, f, food, minerals[food.index()], t, growth_dt, GROWTH_LIMIT_LIVES * life_h);
            // Not adult within the run (or starved): infinitely slow for the yardstick.
            out.growth_over_life = Some(out.hours_to_adult.map_or(f64::INFINITY, |h| h / life_h));
        }
    }
    out
}
