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
}
