//! **The individual's laws**, one representative body at a time: the sim's own rules,
//! written down with their `file:line` (all in `crates/cubarium-voxel-fauna/src/`), on the
//! sim's own config structs ([`FounderPhysiology`], [`Gut`], [`Reproduction`]) and calling
//! their pure methods wherever the sim has one (`Gut::throughput_factor`, `Gut::capacity`,
//! `Gut::s_start`, `Reproduction::clutch_for`, `full_clutch`, `brood_target`,
//! `package_cost`, `surplus_reserve`, `SpeciesConfig::reserve_of`, `hunt::profitability`).
//!
//! The sim steps these at 20 Hz ([`cubarium_voxel_fauna::DT`]); the model steps them at its
//! own `dt` (seconds). Where a per-tick rule compounds (digestion's `S·DT/τ`), the model takes
//! the exact compound over `dt / DT` ticks, so a 1 s step and twenty sim ticks agree.
//!
//! What is **not** here, because it emerges from behaviour in space: how often a mouth is at
//! food (the functional response), how far a body walks (the motor effort), where a
//! dark-active body spends the day, how crowded a nest site is. Those are fitted
//! ([`super::fits`]).

use cubarium_voxel_fauna::{DT, FaunaConfig, Food, Founder, FounderPhysiology, SpeciesConfig};

/// One body's stocks, in the sim's organic units: structure, reserve, the brood earmarked
/// inside the reserve, and the stomach's raw food per class; the eating and emergency latches.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Body {
    pub body: f64,
    pub reserve: f64,
    /// Absorbed organic without mineral, reserved for running costs.
    pub fuel: f64,
    /// The brood (D1b), held inside the reserve: `brood ≤ reserve` always.
    pub brood: f64,
    pub stomach: [f64; Food::COUNT],
    /// Mineral carried by each pool. Unspecified open-loop pools retain the model's
    /// fully funded assumption; a specified zero is genuinely mineral-free food.
    pub stomach_mineral: [Option<f64>; Food::COUNT],
    /// The absorbed-N pool (N-POOL, the sim's `Animal::n_pool`), mineral units: digested
    /// protein N waiting for carbon, decaying at `n_pool_half_life_s`, held to `n_pool_cap`.
    pub n_pool: f64,
    pub eating: bool,
    pub emergency: bool,
}

impl Body {
    /// Raw food in the stomach, all classes.
    pub fn stomach_total(&self) -> f64 {
        self.stomach.iter().sum()
    }

    /// The organic matter held: structure, reserve, fuel and stomach (what a corpse is).
    pub fn organic(&self) -> f64 {
        self.body + self.reserve + self.fuel + self.stomach_total()
    }

    /// Tissue and recorded gut mineral; fuel contributes none.
    pub fn mineral(&self, n_tissue: f64) -> f64 {
        let gut: f64 = Food::ALL.iter().map(|food| {
            self.stomach_mineral[food.index()].unwrap_or(n_tissue * self.stomach[food.index()])
        }).sum();
        n_tissue * (self.body + self.reserve) + gut + self.n_pool
    }
}

/// What one step moved through a body, organic units: the ledger lines a budget sheet sums.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flows {
    /// Raw food out of the stomach, digested or passed.
    pub digested: f64,
    /// Absorbed into reserve or fuel (the sim's `assimilated_by_founder`).
    pub assimilated: f64,
    /// Out of the gut as dung (to the litter pool).
    pub egested: f64,
    /// Respired at digestion: the absorbed share the room could not take.
    pub digestion_heat: f64,
    /// Basal upkeep respired (`upkeep_by_founder`).
    pub upkeep: f64,
    /// Motor respired (`motor_by_founder`).
    pub motor: f64,
    /// Of upkeep and motor, what came out of the structure (dieback).
    pub from_body: f64,
    /// Reserve built into structure (`growth_by_founder`).
    pub growth: f64,
}

impl std::ops::AddAssign for Flows {
    fn add_assign(&mut self, o: Flows) {
        self.digested += o.digested;
        self.assimilated += o.assimilated;
        self.egested += o.egested;
        self.digestion_heat += o.digestion_heat;
        self.upkeep += o.upkeep;
        self.motor += o.motor;
        self.from_body += o.from_body;
        self.growth += o.growth;
    }
}

impl Flows {
    /// Every line times `k`: a cohort's flows from one body's.
    pub fn scaled(self, k: f64) -> Flows {
        Flows {
            digested: self.digested * k,
            assimilated: self.assimilated * k,
            egested: self.egested * k,
            digestion_heat: self.digestion_heat * k,
            upkeep: self.upkeep * k,
            motor: self.motor * k,
            from_body: self.from_body * k,
            growth: self.growth * k,
        }
    }
}

/// **Hunger**, 0 full to 1 empty: reserve above the overlapping brood and young growth
/// buffer, short of `reserve_cap · body` (`step/maintenance.rs`, `hunger`). The growth
/// buffer does not sate a body below both `birth_body` and `body_max`.
pub fn hunger(sc: &SpeciesConfig, b: &Body) -> f64 {
    let cap = sc.reserve_of(b.body);
    if !(cap > 0.0) {
        return 0.0;
    }
    let mut held = b.brood.min(b.reserve).max(0.0);
    if sc.holds_growth_floor(b.body) {
        held = held.max(sc.growth_reserve_floor.clamp(0.0, 1.0) * cap);
    }
    let fed = b.reserve - held.min(b.reserve);
    (1.0 - fed / cap).clamp(0.0, 1.0)
}

/// **The emergency latch** (`step.rs:613-618`): on at `wake_hunger`, held until hunger is
/// below `emergency_clear_hunger`.
pub fn emergency(phys: &FounderPhysiology, b: &Body) -> bool {
    let h = hunger(&phys.core, b);
    if b.emergency { h >= phys.emergency_clear_hunger } else { h >= phys.wake_hunger }
}

/// **The eating latch goes on** (`step.rs:692-704`): awake on phase or in an emergency, and
/// the stomach at or under `s_start(hunger) · K`.
pub fn wants_food(phys: &FounderPhysiology, b: &Body) -> bool {
    let h = hunger(&phys.core, b);
    b.stomach_total() <= phys.gut.s_start(h) * phys.gut.capacity(b.body)
}

/// **The full event** (`step.rs:731-751`): the latch goes off at `full_tolerance · K`.
pub fn full(phys: &FounderPhysiology, b: &Body) -> bool {
    b.stomach_total() >= phys.gut.full_tolerance * phys.gut.capacity(b.body)
}

/// **Respiration out of a body** (`step.rs:355-390` with `withdraw`, `step.rs:398-431`): the
/// fuel first, then reserve and structure; the brood pays its share `brood_share` of what the
/// reserve paid (D1b). Returns (paid, of which from the structure).
pub fn respire(sc: &SpeciesConfig, b: &mut Body, want: f64) -> (f64, f64) {
    if !(want > 0.0) {
        return (0.0, 0.0);
    }
    let from_fuel = want.min(b.fuel.max(0.0));
    let from_reserve = (want - from_fuel).min(b.reserve.max(0.0));
    let from_body = (want - from_fuel - from_reserve).min(b.body.max(0.0));
    b.fuel -= from_fuel;
    b.reserve -= from_reserve;
    b.body -= from_body;
    if b.brood > 0.0 {
        b.brood = (b.brood - sc.reproduction.brood_share * from_reserve).max(0.0);
    }
    b.brood = b.brood.min(b.reserve.max(0.0));
    (from_fuel + from_reserve + from_body, from_body)
}

/// **Basal upkeep wanted**, organic units per second (`step.rs:878-898`):
/// `maintenance_per_s · body`, times `sleep_upkeep` asleep. `awake` is the share of the step
/// the body is awake (the mean field's awake fraction).
pub fn upkeep_per_s(phys: &FounderPhysiology, body: f64, awake: f64) -> f64 {
    phys.core.maintenance_per_s * body * (awake + (1.0 - awake) * phys.sleep_upkeep)
}

/// **Motor respiration wanted**, organic units per second (`step.rs:1564-1579`):
/// `motor_respiration_per_s · body · (equivalent displacement / cruise)`; `effort` is that
/// last ratio averaged over awake time (fitted: how much an awake body walks).
pub fn motor_per_s(phys: &FounderPhysiology, body: f64, awake: f64, effort: f64) -> f64 {
    phys.motor_respiration_per_s * body * awake * effort
}

/// The share of a stomach pool digested over `dt` seconds at time constant `tau`: the sim
/// takes `S · DT / τ` each tick (`step.rs:843`), so over `dt / DT` ticks
/// `1 − (1 − DT/τ)^(dt/DT)`.
pub fn digested_share(tau: f64, dt: f64) -> f64 {
    if !(tau > 0.0) {
        return 1.0;
    }
    let per_tick = (DT / tau).min(1.0);
    1.0 - (1.0 - per_tick).powf(dt / DT)
}

/// **Digestion and assimilation** over `dt` (`step.rs` `digest`, `assimilate_food`,
/// `n_pool_step`): each class's pool empties at `S/τ`, `τ` shortened for a small body by the
/// gut's mass exponent (`Gut::throughput_factor`) and lengthened for juvenile lanternjaw
/// carrion (`FaunaConfig::digestion_food_factor`); the classes' yields are scaled together to
/// the reserve's room `reserve_cap · body − reserve`; what the yield does not absorb is dung;
/// a mature body earmarks `brood_share` of what was placed as its brood, up to
/// `Reproduction::brood_target`.
///
/// N-POOL: a class's digestible protein N (`protein_digestibility` × its mineral) joins the
/// absorbed-N pool, and the reserve takes absorbed matter as far as the pool's N funds it;
/// the unfunded absorption fills mineral-free fuel to `fuel_cap · body` and only overflow
/// heats digestion. N left in the pool builds with the fuel's carbon where the reserve has
/// room, then decays at `n_pool_half_life_s` and is held to `n_pool_cap · n_tissue · body`
/// (the lost N leaves the body). Fully funded open-loop inputs may omit their mineral amount
/// (taken as `n_tissue` per unit).
pub fn digest(config: &FaunaConfig, founder: Founder, b: &mut Body, dt: f64) -> Flows {
    let phys = config.founder(founder);
    let sc = &phys.core;
    let mut f = Flows::default();
    if b.stomach_total() > 0.0 {
        let speed = phys.gut.throughput_factor(b.body, sc.body_max);
        let room = (sc.reserve_of(b.body) - b.reserve).max(0.0);
        let mut raw = [0.0f64; Food::COUNT];
        let mut yields = 0.0;
        let mut spare = 0.0;
        let mut funded = [0.0; Food::COUNT];
        let mut n_share = [0.0; Food::COUNT];
        for food in Food::ALL {
            let p = b.stomach[food.index()];
            if !(p > 0.0) {
                continue;
            }
            let rate = speed * config.digestion_food_factor(founder, b.body, food);
            if rate <= 0.0 {
                continue;
            }
            let tau = phys.gut.digestion_s[food.index()] / rate;
            raw[food.index()] = p * digested_share(tau, dt);
            let mineral = b.stomach_mineral[food.index()].unwrap_or(sc.n_tissue * p);
            n_share[food.index()] = phys.digestibility_for(food).clamp(0.0, 1.0) * mineral / p;
            let mineral_share = if sc.n_tissue > 0.0 {
                n_share[food.index()] / sc.n_tissue
            } else {
                f64::INFINITY
            };
            let y = phys.yield_for(food).clamp(0.0, 1.0);
            funded[food.index()] = y.min(mineral_share.max(0.0));
            yields += raw[food.index()] * funded[food.index()];
            if funded[food.index()] > 0.0 {
                spare += raw[food.index()] * (y - funded[food.index()]);
            }
        }
        yields += spare.min(pool_tissue(sc, b.n_pool));
        let scale = if yields > room && yields > 0.0 { room / yields } else { 1.0 };
        for food in Food::ALL {
            // A pool with no mineral-funded share does not compete for reserve room.
            // The sim passes its full gut throughput to fuel or digestion overflow.
            let pool_scale = if funded[food.index()] > 0.0 { scale } else { 1.0 };
            let d = raw[food.index()] * pool_scale;
            if !(d > 0.0) {
                continue;
            }
            let before = b.stomach[food.index()];
            b.stomach[food.index()] = (before - d).max(0.0);
            if let Some(mineral) = &mut b.stomach_mineral[food.index()] {
                *mineral *= (1.0 - d / before).max(0.0);
            }
            b.n_pool += n_share[food.index()] * d;
            let y = phys.yield_for(food).clamp(0.0, 1.0);
            let absorbed = y * d;
            let tissue = absorbed.min(pool_tissue(sc, b.n_pool));
            let placed = tissue.min((sc.reserve_of(b.body) - b.reserve).max(0.0));
            let fuel = ((absorbed - tissue).max(0.0)).min((sc.fuel_cap * b.body - b.fuel).max(0.0));
            b.reserve += placed;
            b.n_pool = (b.n_pool - sc.n_tissue * placed).max(0.0);
            b.fuel += fuel;
            earmark_brood(sc, b, placed);
            f.digested += d;
            f.assimilated += placed + fuel;
            f.digestion_heat += absorbed - placed - fuel;
            f.egested += (1.0 - y) * d;
        }
    }
    n_pool(sc, b, dt);
    f
}

/// Tissue the pool's N funds.
fn pool_tissue(sc: &SpeciesConfig, n_pool: f64) -> f64 {
    if sc.n_tissue > 0.0 { (n_pool / sc.n_tissue).max(0.0) } else { f64::INFINITY }
}

fn earmark_brood(sc: &SpeciesConfig, b: &mut Body, placed: f64) {
    let rule = sc.reproduction;
    if rule.brood_share > 0.0 && b.body >= sc.birth_body {
        let target = rule.brood_target(sc, b.body);
        if b.brood < target {
            b.brood = (b.brood + rule.brood_share * placed).min(target);
        }
    }
}

/// The pool over `dt` (`step.rs` `pair_pool_with_fuel`, `n_pool_step`): its N builds with
/// the fuel's carbon where the reserve has room, then decays and is held to its cap.
fn n_pool(sc: &SpeciesConfig, b: &mut Body, dt: f64) {
    if !(b.n_pool > 0.0) {
        return;
    }
    let room = (sc.reserve_of(b.body) - b.reserve).max(0.0);
    let x = b.fuel.min(pool_tissue(sc, b.n_pool)).min(room).max(0.0);
    if x > 0.0 {
        b.fuel -= x;
        b.reserve += x;
        b.n_pool = (b.n_pool - sc.n_tissue * x).max(0.0);
        earmark_brood(sc, b, x);
    }
    let kept = if sc.n_pool_half_life_s > 0.0 { 0.5f64.powf(dt / sc.n_pool_half_life_s) } else { 0.0 };
    b.n_pool = (b.n_pool * kept).min((sc.n_pool_cap * sc.n_tissue * b.body).max(0.0)).max(0.0);
}

/// **Growth** over `dt` (`step/maintenance.rs`, `grow`): for a young body
/// ([`SpeciesConfig::holds_growth_floor`]) the rate rises from zero at
/// `growth_reserve_floor` to `growth_max_per_s` at a full reserve; any other body's floor
/// is zero. Structure preserves
/// the overlapping brood and floor, including the capacity it adds, and never exceeds
/// `body_max`. Returns what was built.
pub fn grow(sc: &SpeciesConfig, b: &mut Body, dt: f64) -> f64 {
    b.brood = b.brood.min(b.reserve.max(0.0)).max(0.0);
    let free = b.reserve - b.brood;
    let room = (sc.body_max - b.body).max(0.0);
    if !(room > 0.0) || !(free > 0.0) {
        return 0.0;
    }
    let cap = sc.reserve_of(b.body);
    let fullness = if cap > 0.0 { (b.reserve / cap).min(1.0) } else { 1.0 };
    let floor = if sc.holds_growth_floor(b.body) { sc.growth_reserve_floor } else { 0.0 };
    let rate = if floor < 1.0 {
        ((fullness - floor) / (1.0 - floor)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Paying for structure also carries its larger reserve buffer. The brood and floor
    // overlap, so each independently limits spending rather than being added together.
    let above_floor = ((b.reserve - floor * cap) / (1.0 + floor * sc.reserve_cap)).max(0.0);
    let built = (sc.growth_max_per_s * dt * rate).min(room).min(free).min(above_floor);
    b.reserve -= built;
    b.body += built;
    built
}

/// **The bite the mouth asks for** over `dt` at full effort and food under its nose
/// (`gut_bite`, `step.rs:796-810`): `bite_per_body_s · throughput · body · dt`, never more
/// than reaches the stomach's room `K − S` after a sloppy feeder's spill. The stock's
/// diminishing `E / (E + bite_half_stock)` and the share of time the mouth is at food are
/// the fitted functional response, applied by the caller.
pub fn bite_want(phys: &FounderPhysiology, b: &Body, dt: f64) -> f64 {
    let want = phys.gut.bite_per_body_s * phys.gut.throughput_factor(b.body, phys.core.body_max) * b.body * dt;
    let room = (phys.gut.capacity(b.body) - b.stomach_total()).max(0.0);
    let reaches = (1.0 - phys.bite_spill_fraction.clamp(0.0, 1.0)).max(1e-12);
    want.max(0.0).min(room / reaches)
}

/// **The gut ceiling**: assimilation per second of a body whose stomach is full and whose
/// reserve has room, `yield · k · body · throughput / τ` for one food class. The yardstick a
/// realized intake is measured against. This is the absorbed-energy ceiling: mineral
/// limits its tissue share, while the remaining share can pay running costs from fuel.
pub fn gut_ceiling_per_s(config: &FaunaConfig, founder: Founder, body: f64, food: Food) -> f64 {
    let phys = config.founder(founder);
    let rate = phys.gut.throughput_factor(body, phys.core.body_max)
        * config.digestion_food_factor(founder, body, food);
    gut_ceiling_at_rate(phys, body, food, rate)
}

pub(super) fn gut_ceiling_at_rate(phys: &FounderPhysiology, body: f64, food: Food, rate: f64) -> f64 {
    let tau = phys.gut.digestion_s[food.index()];
    if !(tau > 0.0) {
        return 0.0;
    }
    phys.yield_for(food).clamp(0.0, 1.0) * phys.gut.capacity(body) * rate / tau
}

/// **The wound one strike makes** (`hunt::profitability`, `hunt.rs:218-224`, the wound
/// formula of `apply_hit`, `step.rs:2207-2229`): `min(1, power · S_pred/S_prey · (1 − armour))`.
/// A prey whose share is 1 dies to one hit.
pub fn strike_share(hunter: &FounderPhysiology, hunter_body: f64, prey: &FounderPhysiology, prey_body: f64) -> f64 {
    match hunter.active_hunter() {
        Some(h) => cubarium_voxel_fauna::profitability(&h, hunter.size(hunter_body), prey.size(prey_body), prey.armour),
        None => 0.0,
    }
}

/// Whether a prey of `prey_body` is inside a hunter's size window (`Hunter::prey_max_ratio`,
/// `predation::window_size`): at most `ratio ×` the hunter's own body, a grown prey counting
/// as its `adult_size_window_factor` × its size (LANTERNJAW-LIFE). Inputs are organic
/// bodies; each physiology removes its own demand scale before comparison.
pub fn in_size_window(hunter: &FounderPhysiology, hunter_body: f64, prey: &FounderPhysiology, prey_body: f64) -> bool {
    let size = if prey_body >= prey.core.birth_body {
        prey.size(prey_body) * prey.adult_size_window_factor.max(1.0)
    } else {
        prey.size(prey_body)
    };
    hunter.active_hunter().is_some_and(|h| size <= h.prey_max_ratio * hunter.size(hunter_body))
}

/// **A lifespan draw's survival** at age `age_s` (`draw_lifespan_ticks`, LIFESPAN-SPREAD): the
/// share of a cohort still alive.
///
/// - A newborn's lifespan is a Weibull of shape `lifespan_shape` and median 1 (in medians),
///   truncated to `[lifespan_draw_min ≤ 1, lifespan_draw_max ≥ 1]` with each half of the
///   probability kept whole: `S = 1 − ½ (F − F(lo)) / (½ − F(lo))` below the median,
///   `½ (F(hi) − F) / (F(hi) − ½)` above it.
/// - An arriving founder's remaining span is `(L − m) · U`, `L` length-biased by `L − m`
///   (`m = arriving_age_min`), so `S(t) = E[(L − m − t)⁺] / E[(L − m)⁺]` over the newborn law,
///   integrated on 512 quantile midpoints.
pub fn lifespan_survival(life: &cubarium_voxel_fauna::LifeConfig, median_s: f64, age_s: f64, arriving: bool) -> f64 {
    if !(median_s > 0.0) {
        return 1.0;
    }
    let k = life.lifespan_shape;
    let lo = if life.lifespan_draw_min.is_finite() { life.lifespan_draw_min.clamp(0.0, 1.0) } else { 0.0 };
    let hi = if life.lifespan_draw_max.is_finite() { life.lifespan_draw_max.max(1.0) } else { 1.0 };
    let shaped = k.is_finite() && k > 0.0;
    let ln2 = std::f64::consts::LN_2;
    let cdf = |x: f64| 1.0 - (-ln2 * x.powf(k)).exp();
    let (flo, fhi) = (cdf(lo), cdf(hi));
    // Newborn survival at `x` medians.
    let newborn = |x: f64| -> f64 {
        if !shaped {
            return if x < 1.0 { 1.0 } else { 0.0 };
        }
        if x <= lo {
            1.0
        } else if x >= hi {
            0.0
        } else if x <= 1.0 {
            1.0 - 0.5 * (cdf(x) - flo) / (0.5 - flo).max(1e-300)
        } else {
            0.5 * (fhi - cdf(x)) / (fhi - 0.5).max(1e-300)
        }
    };
    let x = age_s / median_s;
    if !arriving {
        return newborn(x);
    }
    // The newborn law's quantile: invert each half's linear map, then the Weibull.
    let quantile = |q: f64| -> f64 {
        if !shaped {
            return 1.0;
        }
        let p = if q < 0.5 { flo + (0.5 - flo) * q / 0.5 } else { 0.5 + (fhi - 0.5) * (q - 0.5) / 0.5 };
        let v = (-(1.0 - p).ln() / ln2).powf(1.0 / k);
        if v.is_nan() { 1.0 } else { v.clamp(lo, hi) }
    };
    let m = life.arriving_age_min.max(0.0);
    let n = 512;
    let (mut num, mut den) = (0.0, 0.0);
    for i in 0..n {
        let l = quantile((i as f64 + 0.5) / n as f64);
        num += (l - m - x).max(0.0);
        den += (l - m).max(0.0);
    }
    if den > 0.0 { num / den } else if x <= 0.0 { 1.0 } else { 0.0 }
}
