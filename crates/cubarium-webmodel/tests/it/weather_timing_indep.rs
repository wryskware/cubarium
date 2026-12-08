//! **TEST-PASS (independent), WEATHER-TIMING**: the web model's fauna read the dry season on
//! the world's own shifted schedule (each dry season's start shifted by a draw on the world's
//! seed), so a pack's breeding season in the web model opens and shuts on the ticks the world
//! itself says. Expectations: the world's reading of the same climate, day and seed.

use cubarium_voxel::weather::{DayClock, DrySeasonClock};
use cubarium_voxel::DT;
use cubarium_voxel_sim::params::Params;
use cubarium_webmodel::fauna::{FaunaModel, Fits};

fn dry(c: DrySeasonClock) -> bool {
    matches!(c, DrySeasonClock::Cycle(x) if x.in_dry)
}

/// **The web model's dry-season clock is the world's, tick for tick, for the world's seed.**
/// A seed whose first dry season starts well off its unshifted day (and off seed 0's) is read
/// across the start and across three seasons by the model and by the climate the world reads
/// (`World::dry_season_clock` is `Climate::dry_season_clock` on the world's day, seed and
/// tick); they agree on every tick sampled.
#[test]
fn the_web_models_dry_season_clock_is_the_worlds_for_its_seed() {
    let mut p = Params::defaults();
    p.world.day = DayClock { length_min: 12.0, ..p.world.day };
    let c = &mut p.world.climate;
    c.dry_season = true;
    c.dry_season_phase_days = 3.0;
    c.dry_season_every_days = 4.0;
    c.dry_season_len_days = 1.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 1.0;
    let (day, climate) = (p.world.day, p.world.climate);
    let first = |seed: u64| climate.first_dry_season_day(&day, seed).unwrap();
    let seed = (1..10_000u64)
        .find(|&s| (first(s) - 3.0).abs() > 0.3 && (first(s) - first(0)).abs() > 0.3)
        .expect("a seed shifted well off the day and off seed 0");
    p.world.seed = seed;
    let mut m = FaunaModel::new(&p, Fits::unfitted(), 1.0);

    let tick_of = |d: f64| (d * day.day_s() / DT).round() as u64;
    let open = tick_of(first(seed));
    let mut ticks: Vec<u64> = (0..600).map(|i| i * tick_of(15.0) / 600).collect();
    for centre in [open, tick_of(3.0), tick_of(first(0))] {
        ticks.extend(centre.saturating_sub(3)..centre + 3);
    }
    let mut flips = 0;
    let mut last = false;
    for t in ticks {
        m.t_s = t as f64 * DT;
        let (model, world) = (m.dry_season_clock(), climate.dry_season_clock(&day, seed, t));
        assert_eq!(model, world, "tick {t}: the web model reads {model:?}, the world {world:?}");
        flips += usize::from(dry(world) != last);
        last = dry(world);
    }
    assert!(flips >= 4, "fixture: the sampled ticks cross the seasons ({flips} changes)");
}
