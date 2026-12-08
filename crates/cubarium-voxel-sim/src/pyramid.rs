//! **The food pyramid's arithmetic** (`cubarium-webmodel` `examples/pyramid.rs`, and the arrival rule, [`crate::arrival`]): what a world's yearly food
//! supports at each level. Plain functions of explicit numbers, so every printed figure can
//! name what it came from and a test can check it by hand.
//!
//! Units: organic units are kg dry (ECO-C1, `1 org = 1 kg`); a "year" is the biological year
//! (`world.climate.bio_year_days` world days). Every rate here is per year unless named.
//!
//! - Level 1, a plant-eater: [`swallowed_need`] per body (its spend plus the young it
//!   makes, over the yield of its food), [`removal_need`] when its bites spill, and
//!   [`bodies_supported`] by a share of its food's yearly production.
//! - Level 2, a hunter: the prey's yearly yield ([`prey_yield`]: young born per adult and
//!   grown to a carcass), the hunters a share of it supports ([`bodies_supported`]), the
//!   herd a group of hunters needs ([`herd_for_hunters`]), the spend a herd allows
//!   ([`affordable_spend`]) and the time a herd needs to regrow what a visit took
//!   ([`recovery_hours`]).

/// Dry kg from photosynthetic stands and field patches, plus separately booked vine leaf.
pub fn all_leaf(
    by_species: &[f64; cubarium_voxel_flora::Species::COUNT],
    vine: f64,
    config: &cubarium_voxel_flora::FloraConfig,
) -> f64 {
    use cubarium_voxel_flora::{Species, Trophic};
    Species::ALL.into_iter()
        .filter(|&s| config.species(s).trophic == Trophic::Photo)
        .map(|s| by_species[s.index()])
        .sum::<f64>() + vine
}

/// Annualize the increase in a cumulative counter. An empty interval has no flow.
pub fn annual_flow(from: f64, to: f64, seconds: f64, year_s: f64) -> f64 {
    if seconds > 0.0 { (to - from).max(0.0) * year_s / seconds } else { 0.0 }
}

/// Dry kg of leaf per year for a cohort that replaces itself at the budgeted survival rate.
pub fn rimling_leaf_need(heads: f64, year_days: f64, cfg: &cubarium_voxel_fauna::ArrivalConfig) -> f64 {
    heads * cfg.rimling_emergence_share * year_days / cfg.rimling_generation_days * cfg.rimling_leaf_per_emergence
}

/// A skewgaze pair's yearly rimling demand, dry kg swallowed by adults and their chicks.
pub fn skewgaze_pair_need(config: &cubarium_voxel_fauna::FaunaConfig, year_s: f64) -> f64 {
    use cubarium_voxel_fauna::{Food, Founder};
    let cfg = &config.founding.arrival;
    let bird = &config.skewgaze;
    let young = if bird.brood_interval_s > 0.0 {
        bird.clutch() as f64 * year_s / bird.brood_interval_s
    } else {
        0.0
    };
    swallowed_need(
        2.0 * cfg.skewgaze_spend_kg_yr * cfg.skewgaze_rimling_share,
        young * cfg.skewgaze_fledgling_kg,
        config.founder(Founder::Skewgaze).yield_for(Food::Larva),
    )
}

/// **Young per adult per year**, the greatest the reproduction settings allow: a seasonal
/// lineage (`litters_per_year > 0`) has that many litters of `per_event` young; any other
/// breeds once per `cycle_s` (pregnancy, refractory interval and the surplus hold back to
/// back). `breeders_share` is the share of adults that breed (one breeder in a pack of
/// four is 0.25; 1 for a lineage in which every adult breeds).
pub fn young_per_adult_year(
    year_s: f64,
    litters_per_year: u32,
    per_event: f64,
    cycle_s: f64,
    breeders_share: f64,
) -> f64 {
    let per_breeder = if litters_per_year > 0 {
        f64::from(litters_per_year) * per_event
    } else if cycle_s > 0.0 {
        year_s / cycle_s * per_event
    } else {
        0.0
    };
    per_breeder * breeders_share
}

/// **What one body must swallow in a year**: its running costs (`spend`, upkeep and
/// movement) plus what it puts into young (`young_cost`), over the share of a swallowed
/// unit of its food that it keeps (`food_yield`).
pub fn swallowed_need(spend: f64, young_cost: f64, food_yield: f64) -> f64 {
    if food_yield > 0.0 { (spend + young_cost) / food_yield } else { f64::INFINITY }
}

/// **What one body takes off the plants in a year**: what it swallows over the share of a
/// bite that reaches its mouth (`1 - spill`; the loftstrider drops a quarter of what it strips).
pub fn removal_need(swallowed: f64, spill: f64) -> f64 {
    let kept = 1.0 - spill;
    if kept > 0.0 { swallowed / kept } else { f64::INFINITY }
}

/// **Bodies a food supports**: `share` of its yearly `production` over one body's yearly
/// `need` (both in the same units).
pub fn bodies_supported(production: f64, share: f64, need_per_body: f64) -> f64 {
    if need_per_body > 0.0 { share * production / need_per_body } else { f64::INFINITY }
}

/// **A prey population's yearly yield to hunters**: `n_adults` each making
/// `young_per_adult` young a year, each grown to a `carcass` of which hunters can eat the
/// `edible` share. A ceiling: every young is assumed to grow up.
pub fn prey_yield(n_adults: f64, young_per_adult: f64, carcass: f64, edible: f64) -> f64 {
    n_adults * young_per_adult * carcass * edible
}

/// **The herd that feeds a group of hunters**: `hunters` each needing `need_per_hunter` a
/// year, taking `share` of the herd's [`prey_yield`] per adult.
pub fn herd_for_hunters(
    hunters: f64,
    need_per_hunter: f64,
    share: f64,
    young_per_adult: f64,
    carcass: f64,
    edible: f64,
) -> f64 {
    let per_adult = share * prey_yield(1.0, young_per_adult, carcass, edible);
    if per_adult > 0.0 { hunters * need_per_hunter / per_adult } else { f64::INFINITY }
}

/// **The running cost a prey base allows each hunter**, a year: `share` of the prey's
/// yield, kept at `food_yield`, split over `hunters` (less what each puts into young,
/// `young_cost`). The figure a cheaper hunter would have to come down to.
pub fn affordable_spend(prey_yield: f64, share: f64, hunters: f64, food_yield: f64, young_cost: f64) -> f64 {
    if hunters > 0.0 { share * prey_yield * food_yield / hunters - young_cost } else { f64::INFINITY }
}

/// **Hours a herd needs to regrow what a visit took**: `taken` (kg of carcass) over the
/// herd's yield per hour (`herd` adults, `young_per_adult` a year of `year_h` hours, each
/// grown to `carcass`).
pub fn recovery_hours(taken: f64, herd: f64, young_per_adult: f64, carcass: f64, year_h: f64) -> f64 {
    let per_h = herd * young_per_adult * carcass / year_h;
    if per_h > 0.0 { taken / per_h } else { f64::INFINITY }
}

/// **How far a count exceeds what supports it**: `count / capacity` when that is over 1,
/// else `None` (within capacity).
pub fn excess(count: f64, capacity: f64) -> Option<f64> {
    if count > capacity {
        Some(if capacity > 0.0 { count / capacity } else { f64::INFINITY })
    } else {
        None
    }
}

/// **THIRST-A: one adult body's daily water budget** (per world day), from its daily swallowed
/// dry food ration and [`cubarium_voxel_fauna::wild_thirst::FoodWater`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdultWaterBudget {
    /// Swallowed dry food ration per adult per world day, kg/day.
    pub ration_kg_day: f64,
    /// Adult water need per world day, m³/day (`FounderPhysiology::water_need_m3_per_day`).
    pub need_m3_day: f64,
    /// Adult water need per world day, L/day (`1000 × need_m3_day`).
    pub need_l_day: f64,
    /// Water carried in the daily dry ration on green food, L/day.
    pub food_green_l_day: f64,
    /// Water carried in the daily dry ration when foliage is cured turf, L/day.
    pub food_cured_l_day: f64,
    /// Free water an adult must drink per world day on green food, L/day.
    pub drink_green_l_day: f64,
    /// Free water an adult must drink per world day on cured turf, L/day.
    pub drink_cured_l_day: f64,
}

impl AdultWaterBudget {
    /// Whether this lineage has an active wild water need (`need_m3_day > 0`).
    pub fn drinks(self) -> bool {
        self.need_m3_day > 0.0
    }
    /// Free water an adult must drink per world day on green food, m³/day.
    pub fn drink_green_m3_day(self) -> f64 {
        self.drink_green_l_day / 1000.0
    }
    /// Free water an adult must drink per world day on cured turf, m³/day.
    pub fn drink_cured_m3_day(self) -> f64 {
        self.drink_cured_l_day / 1000.0
    }
}

/// Daily water budget for an adult eating `ration_kg_day` dry kg of `food` per world day.
pub fn adult_water_budget(
    need_m3_day: f64,
    ration_kg_day: f64,
    food: cubarium_voxel_fauna::Food,
    food_water: &cubarium_voxel_fauna::wild_thirst::FoodWater,
) -> AdultWaterBudget {
    adult_water_budget_diet(need_m3_day, &[(food, ration_kg_day)], food_water)
}

/// Daily water budget for an adult eating a mixed daily dry ration `(food, kg_per_day)`.
pub fn adult_water_budget_diet(
    need_m3_day: f64,
    rations: &[(cubarium_voxel_fauna::Food, f64)],
    food_water: &cubarium_voxel_fauna::wild_thirst::FoodWater,
) -> AdultWaterBudget {
    let need_m3_day = need_m3_day.max(0.0);
    let need_l_day = need_m3_day * 1000.0;
    let mut ration_kg_day = 0.0;
    let mut food_green_l_day = 0.0;
    let mut food_cured_l_day = 0.0;
    for &(food, kg_day) in rations {
        let kg = kg_day.max(0.0);
        ration_kg_day += kg;
        food_green_l_day += kg * food_water.l_per_kg(food, false).max(0.0);
        food_cured_l_day += kg * food_water.l_per_kg(food, true).max(0.0);
    }
    AdultWaterBudget {
        ration_kg_day,
        need_m3_day,
        need_l_day,
        food_green_l_day,
        food_cured_l_day,
        drink_green_l_day: (need_l_day - food_green_l_day).max(0.0),
        drink_cured_l_day: (need_l_day - food_cured_l_day).max(0.0),
    }
}

/// An adult skewgaze's daily swallowed dry rations (`Food::Larva` and `Food::Fruit`, kg/day)
/// from its yearly adult spend (bill cargo carried to chicks credits the chicks, not the parent).
pub fn skewgaze_daily_rations(
    config: &cubarium_voxel_fauna::FaunaConfig,
    spend_kg_yr: f64,
    year_days: f64,
) -> [(cubarium_voxel_fauna::Food, f64); 2] {
    use cubarium_voxel_fauna::{Food, Founder};
    let ph = config.founder(Founder::Skewgaze);
    let share = config.founding.arrival.skewgaze_rimling_share.clamp(0.0, 1.0);
    let spend_day = if year_days > 0.0 { spend_kg_yr.max(0.0) / year_days } else { 0.0 };
    [
        (Food::Larva, swallowed_need(spend_day * share, 0.0, ph.yield_for(Food::Larva))),
        (Food::Fruit, swallowed_need(spend_day * (1.0 - share), 0.0, ph.yield_for(Food::Fruit))),
    ]
}

/// A population's drinking draw per world day, m³/day (`bodies × drink_l_per_body_day / 1000`),
/// and its daily share of `lake_m3` (`draw_m3_day / lake_m3` when `lake_m3` is known and `> 0`).
pub fn population_lake_draw(
    bodies: f64,
    drink_l_per_body_day: f64,
    lake_m3: Option<f64>,
) -> (f64, Option<f64>) {
    let draw_m3_day = bodies.max(0.0) * drink_l_per_body_day.max(0.0) / 1000.0;
    let share_per_day = lake_m3.filter(|&v| v > 0.0).map(|v| draw_m3_day / v);
    (draw_m3_day, share_per_day)
}

/// Normalise a window delta by living body-days (`None` when `body_days <= 0`).
pub fn per_body_day(delta: f64, body_days: f64) -> Option<f64> {
    (body_days > 0.0).then(|| delta / body_days)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * b.abs().max(1.0)
    }

    /// A seasonal lineage counts litters, not cycles; a continuous breeder counts cycles in
    /// the year; a pack's one breeder in four spreads its litter over four adults.
    #[test]
    fn young_per_adult_year_by_hand() {
        // 8 h year (28,800 s), one litter of 4, one breeder in 4 adults: 1 young per adult.
        assert!(close(young_per_adult_year(28_800.0, 1, 4.0, 0.0, 0.25), 1.0));
        // A 4-hour cycle of one young each, every adult breeding: 2 a year.
        assert!(close(young_per_adult_year(28_800.0, 0, 1.0, 14_400.0, 1.0), 2.0));
        // A seasonal lineage ignores its cycle.
        assert!(close(young_per_adult_year(28_800.0, 2, 1.0, 100.0, 1.0), 2.0));
        // No season and no cycle: no young.
        assert_eq!(young_per_adult_year(28_800.0, 0, 3.0, 0.0, 1.0), 0.0);
    }

    /// Spend 9 plus young 0.9 at yield 0.45 is 22 swallowed; at a quarter spilled, 29.33 taken.
    #[test]
    fn need_and_removal_by_hand() {
        let s = swallowed_need(9.0, 0.9, 0.45);
        assert!(close(s, 22.0));
        assert!(close(removal_need(s, 0.25), 22.0 / 0.75));
        assert!(close(removal_need(10.0, 0.0), 10.0));
        assert!(swallowed_need(1.0, 0.0, 0.0).is_infinite());
    }

    /// 1,000 kg a year at a 20 % share feeds 200 kg of need: 10 bodies of 20 kg each.
    #[test]
    fn bodies_supported_by_hand() {
        assert!(close(bodies_supported(1_000.0, 0.2, 20.0), 10.0));
        assert!(close(bodies_supported(1_000.0, 0.1, 20.0), 5.0));
    }

    /// A herd of 20 making 2 young a year each, grown to 6 kg, all eaten: 240 kg a year.
    /// Hunters needing 60 kg each at a quarter of it: 1. Four of them need a herd of 80.
    #[test]
    fn hunter_side_by_hand() {
        let y = prey_yield(20.0, 2.0, 6.0, 1.0);
        assert!(close(y, 240.0));
        assert!(close(bodies_supported(y, 0.25, 60.0), 1.0));
        assert!(close(herd_for_hunters(4.0, 60.0, 0.25, 2.0, 6.0, 1.0), 80.0));
        // Half the carcass edible doubles the herd.
        assert!(close(herd_for_hunters(4.0, 60.0, 0.25, 2.0, 6.0, 0.5), 160.0));
        // The herd that feeds them, fed back in, gives back the same hunters.
        let herd = herd_for_hunters(2.0, 60.0, 0.5, 2.0, 6.0, 1.0);
        assert!(close(bodies_supported(prey_yield(herd, 2.0, 6.0, 1.0), 0.5, 60.0), 2.0));
    }

    /// 240 kg a year, a quarter taken, kept at 0.8, over 4 hunters: 12 kg each, less 2 for young.
    #[test]
    fn affordable_spend_by_hand() {
        assert!(close(affordable_spend(240.0, 0.25, 4.0, 0.8, 0.0), 12.0));
        assert!(close(affordable_spend(240.0, 0.25, 4.0, 0.8, 2.0), 10.0));
    }

    /// A herd of 20 at 2 young a year, 6 kg grown, over an 8 h year grows 30 kg an hour;
    /// a visit that took 60 kg needs 2 hours to regrow.
    #[test]
    fn recovery_by_hand() {
        assert!(close(recovery_hours(60.0, 20.0, 2.0, 6.0, 8.0), 2.0));
        assert!(recovery_hours(1.0, 0.0, 2.0, 6.0, 8.0).is_infinite());
    }

    #[test]
    fn excess_only_over_capacity() {
        assert_eq!(excess(10.0, 20.0), None);
        assert_eq!(excess(20.0, 20.0), None);
        assert!(close(excess(30.0, 10.0).unwrap(), 3.0));
        assert!(excess(1.0, 0.0).unwrap().is_infinite());
    }

    /// Hand-work the frondgrazer's daily water budget directly from `Params`'s own config fields
    /// (both defaults and a scaled config, never pinning any tuned default).
    #[test]
    fn frondgrazer_water_budget_by_hand_from_config() {
        use cubarium_voxel_fauna::{BirthMode, Food, Founder};
        let mut alt = crate::params::Params::defaults();
        alt.fauna.founders[Founder::Browser.index()].water_need_m3_per_day *= 1.25;
        alt.fauna.wild_thirst.food_water.leaf *= 0.9;
        alt.fauna.wild_thirst.food_water.cured_leaf *= 1.4;
        for p in [crate::params::Params::defaults(), alt] {
            let clocks = p.world.ecology_clocks();
            let year_s = clocks.bio_year_s;
            let year_days = year_s / clocks.day_s;
            let ph = p.fauna.founder(Founder::Browser);
            let sc = &ph.core;
            let r = sc.reproduction;
            let awake = clocks.daylight;
            let effort = 0.3;
            let upkeep_s = sc.maintenance_per_s * sc.body_max * (awake + (1.0 - awake) * ph.sleep_upkeep);
            let motor_s = ph.motor_respiration_per_s * sc.body_max * awake * effort;
            let spend_yr = (upkeep_s + motor_s) * year_s;
            let per_event = f64::from(r.young_per_birth.max(1));
            let cycle_s = (if r.mode == BirthMode::Gestation { r.gestation_s } else { 0.0 })
                + r.birth_interval_s
                + r.surplus_hold_s;
            let young_yr = if !r.breeds {
                0.0
            } else if r.litters_per_year > 0 {
                f64::from(r.litters_per_year) * per_event
            } else {
                year_s / cycle_s * per_event
            };
            let young_cost_yr = young_yr * sc.birth_cost;
            let ration_yr = (spend_yr + young_cost_yr) / ph.yield_for(Food::Foliage);
            let ration_day = ration_yr / year_days;
            let fw = &p.fauna.wild_thirst.food_water;
            let want_need_m3 = ph.water_need_m3_per_day;
            let want_need_l = want_need_m3 * 1000.0;
            let want_green_l = ration_day * fw.leaf;
            let want_cured_l = ration_day * fw.cured_leaf;
            let want_drink_green_l = (want_need_l - want_green_l).max(0.0);
            let want_drink_cured_l = (want_need_l - want_cured_l).max(0.0);

            let got = adult_water_budget(ph.water_need_m3_per_day, ration_day, Food::Foliage, fw);
            assert!(got.drinks());
            assert!(close(got.ration_kg_day, ration_day));
            assert!(close(got.need_m3_day, want_need_m3));
            assert!(close(got.need_l_day, want_need_l));
            assert!(close(got.food_green_l_day, want_green_l));
            assert!(close(got.food_cured_l_day, want_cured_l));
            assert!(close(got.drink_green_l_day, want_drink_green_l));
            assert!(close(got.drink_cured_l_day, want_drink_cured_l));
            assert!(close(got.drink_cured_m3_day(), want_drink_cured_l / 1000.0));
            assert!(got.drink_cured_l_day > got.drink_green_l_day, "cured straw needs more drinking than green leaf");
        }
    }

    #[test]
    fn rimling_skewgaze_non_drinkers_and_lake_draw_by_hand() {
        use cubarium_voxel_fauna::{Food, Founder};
        let p = crate::params::Params::defaults();
        let clocks = p.world.ecology_clocks();
        let year_days = clocks.bio_year_s / clocks.day_s;
        let fw = &p.fauna.wild_thirst.food_water;

        let rl_ration = rimling_leaf_need(1.0, year_days, &p.fauna.founding.arrival) / year_days;
        let rl = adult_water_budget(p.fauna.founder(Founder::Rimling).water_need_m3_per_day, rl_ration, Food::Foliage, fw);
        assert!(!rl.drinks() && rl.drink_green_l_day == 0.0 && rl.drink_cured_l_day == 0.0);
        assert!(rl.food_green_l_day > rl.food_cured_l_day && rl.food_cured_l_day > 0.0);

        let sg_rations = skewgaze_daily_rations(&p.fauna, p.fauna.founding.arrival.skewgaze_spend_kg_yr, year_days);
        let sg = adult_water_budget_diet(p.fauna.founder(Founder::Skewgaze).water_need_m3_per_day, &sg_rations, fw);
        assert!(!sg.drinks() && sg.drink_green_l_day == 0.0 && sg.drink_cured_l_day == 0.0);
        assert!(close(sg.food_green_l_day, sg.food_cured_l_day), "prey and fruit do not cure");

        let (draw_m3, share) = population_lake_draw(20.0, 1.5, Some(300.0));
        assert!(close(draw_m3, 0.03) && close(share.unwrap(), 0.0001));
        assert_eq!(population_lake_draw(20.0, 1.5, None).1, None);
        assert_eq!(per_body_day(0.015, 10.0), Some(0.0015));
        assert_eq!(per_body_day(0.015, 0.0), None);
    }
}
