//! **SPELL-DRY-END, independent tests**: a dry season that has taken the sky ends the running
//! spell (DRY-AIR follow-up, card 20261211-rv2zb; `design/weather-and-year.md`, "Rain comes in
//! spells").
//!
//! The rules under test, as the brief states them:
//! - in a dry season (level above 0), once the sky stands under `spell_floor_m`, a running spell
//!   (rainy day or storm front) ends on that step, a fair stretch begins there and the spell's
//!   overcast goes;
//! - in the wet season (level 0) a spell with the sky at or under the floor runs on;
//! - while the Core's draw target is still above the floor a running spell keeps raining;
//! - no rain falls in the dry season's heart, and the water books stay closed.
//!
//! The main test goes through the real draw ([`crate::water::core_draw`], run by the water step)
//! on a closed world with the Core on, the stream fed from the aquifer and a spring cell, as the
//! dry season's level rises over its lead. Every expectation is the knobs' arithmetic: the draw's
//! target is `1 − level · (1 − dry_season_rh)` of the mean-temperature capacity, so it falls
//! under the floor once the level passes `(1 − floor) / (1 − dry_season_rh)`.

use super::*;
use crate::{Config, World};

const N: u32 = 4;
const H: u32 = 6;
const DAY_S: f64 = 720.0;
const DAY: u64 = (DAY_S as u64) * TICK_HZ as u64;
/// A game hour: a 24th of the day.
const HOUR: u64 = DAY / 24;
const FLOOR: f64 = 0.5;
const DRY_RH: f64 = 0.2;
const TAU_S: f64 = 10.0;
/// In-world water (the aquifer store) that the sky's capacity is a share of. Small enough that
/// the rain a spell can make (under half the sky) stands well inside this world's 0.625 m of air.
const AQUIFER_M3: f64 = 5.0;

/// Everything still but the spell machine and the dry season: no drift, fronts, valve, trend,
/// hazards of their own, soil drying or evaporation. The dry season: wet until day 0.5, a lead
/// to day 1, the heart from day 1 to 1.5, every 4 days, no lag or jitter. Fair stretches are
/// an hour (wet-season hours), so in the heart the machine is soon looking for its next spell.
fn climate(cloud_stage: bool) -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.wet_trend_sd = 0.0;
    c.rh_max = 1e9;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
    }
    c.cloud_stage = cloud_stage;
    c.cloud_condense_min = 1.0;
    c.cloud_evaporate_min = 2.0;
    c.spells = true;
    c.spell_floor_m = FLOOR;
    c.spell_full_m = FLOOR;
    c.spell_overcast = 0.95;
    c.spell_fair_min_h = 1.0;
    c.spell_fair_max_h = 1.0;
    c.dry_season = true;
    c.dry_season_every_days = 4.0;
    c.dry_season_len_days = 0.5;
    c.dry_season_phase_days = 1.0;
    c.dry_season_lead_days = 0.5;
    c.dry_season_lag_days = 0.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_rain = 0.3;
    c.dry_season_rh = DRY_RH;
    c.dry_air_draw_s = TAU_S;
    c.dry_soil_evaporation_m_per_s = 0.0;
    // The season's warmth eases in with the level, as in the game: it raises what the air holds
    // (the floor's basis) over the lead. Any warmth above 0 does; 4 degrees is the input here.
    c.dry_season_warm_c = 4.0;
    c.dry_season_warm_min = 6.0;
    c
}

/// A closed 4 x 4 world of 0.125 m cells on the 12-minute day: the Core on, the stream fed from
/// the aquifer, a spring cell, no stream flow, spring, outlet or evaporation (so nothing but the
/// spell's rain and the Core's draw moves the sky). `sky_share` of what the air holds at the
/// mean temperature is put in the sky and booked as founding; the clock is set to `tick`.
fn world(c: Climate, tick: u64, sky_share: f64) -> World {
    let mut config = Config {
        width: N,
        depth: N,
        height: H,
        voxel_m: 0.125,
        seed: 7,
        rain_m_per_s: 5e-3,
        evaporation_m_per_s: 0.0,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.0,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        reentry_from_aquifer: true,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        day: DayClock { mode: DayMode::Cycle, length_min: DAY_S / 60.0, ..DayClock::default() },
        climate: c,
        ..Config::default()
    };
    config.core.enabled = true;
    let mut w = World::empty(config);
    w.spring_cell = Some((0, H - 1, 0));
    w.tick = tick;
    w.aquifer_m3 = AQUIFER_M3;
    w.ledger.initial_stored = w.view().stored_m3();
    // The capacity is a share of all the water, the sky's own included: solve for the vapour.
    let s = c.capacity_share * (c.cc_per_c * w.weather.season_c).exp();
    let vapour = sky_share * s * w.ledger.initial_stored / (1.0 - sky_share * s);
    w.atmosphere_m3 = vapour;
    w.ledger.initial_atmosphere = vapour;
    assert!((sky_fraction(&w) - sky_share).abs() < 1e-12, "fixture: the sky holds its share");
    books_close(&w, "fixture");
    w
}

/// What the air holds at the mean temperature plus the season's warmth: the floor's and the
/// draw's common basis.
fn mean_cap(w: &World) -> f64 {
    let c = &w.config.climate;
    c.capacity_m3(w.ledger.expected_total(), c.temperature_c + w.weather.season_c)
}

/// The sky's water (vapour and cloud) as a share of [`mean_cap`].
fn sky_fraction(w: &World) -> f64 {
    (w.atmosphere_m3 + w.cloud_m3) / mean_cap(w)
}

fn level(c: &Climate, w: &World, tick: u64) -> f64 {
    c.dry_season_level(&w.config.day, w.config.seed, tick)
}

/// The draw's target as a share of [`mean_cap`] at `tick`.
fn target_share(c: &Climate, w: &World, tick: u64) -> f64 {
    1.0 - level(c, w, tick).min(1.0) * (1.0 - DRY_RH)
}

fn rained(w: &World) -> f64 {
    w.weather.counts.rain_by_mode_m3.iter().sum()
}

fn spell_running(w: &World) -> bool {
    w.weather.event.is_some_and(|e| e.cause == Cause::Spell)
}

/// Every book closes, to rounding: a part in 1e9 of the world's water.
fn books_close(w: &World, when: &str) {
    let v = w.view();
    let tol = 1e-9 * v.total_water_m3().max(1.0);
    for (name, r) in [
        ("in-world", v.water_residual()),
        ("sky", v.atmosphere_residual()),
        ("cloud", v.cloud_residual()),
        ("reservoir", v.reservoir_residual()),
        ("total", v.total_residual()),
    ] {
        assert!(r.abs() <= tol, "{when}: the {name} books are off by {r:e}");
    }
}

/// **The draw takes the sky from a spell running through the lead, and the heart stays dry.**
///
/// A rainy day (or a storm front whose hard rain spans the lead) starts early in the lead with
/// the sky at 0.9 of the capacity; its drawn end lies past the heart's start. As the level
/// rises the Core's draw pulls the vapour down to `1 − 0.8 · level` of the capacity. Expected:
/// - while that target is above the floor the spell runs, at every tick (rain stops at the
///   floor and the draw at its target, so the sky cannot stand under the floor yet: a spell
///   ending here ended on rounding or on the season alone), and it rains;
/// - it ends once the target has fallen under the floor, within a bound worked from the draw:
///   once the target is at most `floor − δ` (δ = 0.1) the sky's share falls at least as fast as
///   `e^(−t/τ)` towards it (rain only takes more, the season's warmth only raises the capacity,
///   and nothing feeds the sky), so from at most 0.9 it is under the floor within
///   `τ · ln((0.9 − (floor − δ)) / δ)`; with the cloud stage on, the cloud burns off first (two
///   minutes' relaxation at 0.8 of the capacity's deficit), so there the bound is the heart's
///   start, 150 s after the target crosses;
/// - a fair stretch begins on its end tick, with no event, a clear mode, and the storm's end
///   inside its hard rain;
/// - through the heart no event runs and no rain falls, though the fair stretch runs out there,
///   and the overcast is gone;
/// - the books close.
#[test]
fn a_spell_running_through_the_lead_ends_once_the_draw_takes_the_sky_and_the_heart_stays_dry() {
    let rainy = SpellPlan { kind: SpellKind::RainyDay, mode: RainMode::Shower, build_h: 0.0, rain_h: 24.0, clear_h: 0.0 };
    let storm = SpellPlan { kind: SpellKind::StormFront, mode: RainMode::Downpour, build_h: 0.5, rain_h: 24.0, clear_h: 1.0 };
    let (lead_start, heart_start, heart_end) = (DAY / 2, DAY, DAY + DAY / 2);
    for (plan, cloud_stage) in [(rainy, false), (rainy, true), (storm, false)] {
        let what = format!("{:?}, cloud stage {cloud_stage}", plan.kind);
        let c = climate(cloud_stage);
        let mut w = world(c, lead_start + HOUR, 0.9);
        assert!(c.dry_season_warm_c >= 0.0, "fixture: the season's warmth only raises the capacity");
        w.step_with(1);
        assert!(level(&c, &w, w.tick) > 0.0, "{what}: fixture: the lead has begun");
        assert!(target_share(&c, &w, w.tick) > 0.9, "{what}: fixture: the draw is idle at the start");
        start_spell(&mut w, &c, plan);
        let spell = *w.weather().spell();
        assert!(spell.end_tick > heart_start, "{what}: fixture: the drawn end lies past the heart's start");

        // The ticks where the target crosses the floor, and where it is δ under it.
        let delta = 0.1;
        let first = |pred: &dyn Fn(f64) -> bool| (w.tick..heart_start).find(|&t| pred(target_share(&c, &w, t))).expect("in the lead");
        let cross = first(&|s| s < FLOOR);
        let deep = first(&|s| s <= FLOOR - delta);
        let bound = if cloud_stage {
            heart_start
        } else {
            let lag_s = TAU_S * ((0.9 - (FLOOR - delta)) / delta).ln();
            deep + (lag_s * f64::from(TICK_HZ)).ceil() as u64 + 2
        };
        assert!(bound < heart_start + 1 && cross < bound, "{what}: fixture: {cross} < {bound}");

        let mut ended = None;
        let mut rain_at_cross = None;
        let mut rain_at_heart = None;
        let mut sky_at_floor_before_cross = false;
        while w.tick < heart_end {
            let t = w.tick;
            if t == cross {
                rain_at_cross = Some(rained(&w));
            }
            if t == heart_start {
                rain_at_heart = Some(rained(&w));
            }
            w.step_with(1);
            match ended {
                None if spell_running(&w) => {
                    assert!(t < bound, "{what}: still running at tick {t}, past the bound {bound} (target crossed at {cross})");
                    if t < cross && (sky_fraction(&w) - FLOOR).abs() < 1e-6 {
                        sky_at_floor_before_cross = true;
                    }
                }
                None => {
                    assert!(
                        t >= cross,
                        "{what}: ended at tick {t}, before the draw's target fell under the floor at {cross}: \
                         level {:.4}, target {:.4} and sky {:.6} of the capacity, season warmth {:.4} C",
                        level(&c, &w, t),
                        target_share(&c, &w, t),
                        sky_fraction(&w),
                        w.weather.season_c,
                    );
                    let last = *w.weather().last_finished().expect("the spell finished");
                    assert_eq!((last.cause, last.end_tick), (Cause::Spell, t), "{what}: the spell ends on that step");
                    let fair = *w.weather().spell();
                    assert_eq!((fair.kind, fair.start_tick), (SpellKind::Fair, t), "{what}: a fair stretch begins where it ended");
                    assert_eq!(w.weather().mode(), RainMode::Clear, "{what}: no rain once it ended");
                    if plan.kind == SpellKind::StormFront {
                        assert!(spell.hard_from <= t && t < spell.hard_to, "{what}: fixture: ended inside the hard rain");
                    }
                    books_close(&w, &format!("{what}: at the end"));
                    ended = Some(t);
                }
                Some(e) => {
                    assert!(w.weather.event.is_none(), "{what}: an event at tick {t}, after the spell ended at {e}");
                }
            }
            if t >= heart_start {
                assert_eq!(w.weather().mode(), RainMode::Clear, "{what}: rain mode in the heart at tick {t}");
                let cover = f64::from(w.view().weather.cloud_cover);
                assert!(cover < c.spell_overcast - 0.1, "{what}: the overcast is gone in the heart: cover {cover} at tick {t}");
            }
        }
        assert!(ended.is_some(), "{what}: the spell never ended");
        let (at_cross, at_heart) = (rain_at_cross.expect("crossed"), rain_at_heart.expect("heart"));
        assert!(at_cross > 0.0, "{what}: the spell rained while the target was above the floor");
        assert_eq!(rained(&w), at_heart, "{what}: rain fell in the heart");
        if plan.kind == SpellKind::StormFront {
            assert!(sky_at_floor_before_cross, "{what}: fixture: the hard rain took the sky to the floor before the target crossed");
        }
        let fair = *w.weather().spell();
        assert_eq!(fair.kind, SpellKind::Fair, "{what}");
        assert!(fair.end_tick < heart_end, "{what}: fixture: the fair stretch ran out in the heart (end {})", fair.end_tick);
        assert!(w.ledger.core_drawn > 0.0, "{what}: fixture: the Core drew");
        assert!(sky_fraction(&w) < FLOOR, "{what}: the heart's sky stands under the floor");
        books_close(&w, &format!("{what}: after the heart"));
    }
}

/// **The draw's target, not the sky alone, ends a spell; and it does so on the first tick the
/// target is under the floor.** A sky under the floor (0.9 of it, set by hand) through the last
/// game hours before the draw's target crosses the floor, partway through the lead: a rainy day
/// and a storm front in its hard rain run on under their overcast while the level is above 0 but
/// the target over the floor, and end on the step of the first tick whose target is under it, the
/// storm inside its hard rain. (Rejects a gate on the sky alone, on the level alone, on the
/// `dry_season` switch, on the heart only, or one tick off.) Restated by the parent after this
/// pass found the level-alone rule ending spells early in the lead.
#[test]
fn a_spell_over_a_sky_under_the_floor_runs_until_the_draws_target_is_under_it_and_ends_on_that_tick() {
    let c = climate(false);
    let probe = world(c, 0, 0.0);
    let first_under = (0..DAY).find(|&t| target_share(&c, &probe, t) < FLOOR).expect("the target crosses the floor in the lead");
    assert!(first_under > DAY / 2 && target_share(&c, &probe, first_under - 1) >= FLOOR, "fixture: target over the floor until {first_under}");
    assert!(level(&c, &probe, first_under - 3 * HOUR / 2) > 0.0, "fixture: the spell starts inside the lead");
    let rainy = SpellPlan { kind: SpellKind::RainyDay, mode: RainMode::Shower, build_h: 0.0, rain_h: 12.0, clear_h: 0.0 };
    let storm = SpellPlan { kind: SpellKind::StormFront, mode: RainMode::Downpour, build_h: 1.0, rain_h: 1.0, clear_h: 1.0 };
    for plan in [rainy, storm] {
        let what = format!("{:?}", plan.kind);
        let mut w = world(c, first_under - 3 * HOUR / 2 - 1, FLOOR * 0.9);
        w.step_with(1);
        start_spell(&mut w, &c, plan);
        let spell = *w.weather().spell();
        assert!(spell.end_tick > first_under + 1, "{what}: fixture: drawn past the crossing");
        if plan.kind == SpellKind::StormFront {
            assert!(spell.hard_from < first_under && first_under < spell.hard_to, "{what}: fixture: hard rain at the crossing");
        }
        while w.tick < first_under {
            let t = w.tick;
            w.step_with(1);
            assert!(sky_fraction(&w) < FLOOR, "{what}: fixture: the sky stays under the floor");
            assert!(spell_running(&w), "{what}: the spell ended at tick {t}, with the target over the floor");
            assert_eq!(w.weather().spell().kind, plan.kind);
            let cover = f64::from(w.view().weather.cloud_cover);
            let want = spell.overcast(&c, w.tick);
            assert!(cover >= want - 1e-6, "{what}: the spell keeps its overcast: {cover} under {want} at tick {t}");
        }
        assert!(w.weather().spell().overcast(&c, w.tick) > 0.9, "{what}: fixture: under full overcast at the crossing");
        w.step_with(1);
        assert!(w.weather.event.is_none(), "{what}: still running after the target crossed the floor");
        let last = *w.weather().last_finished().expect("finished");
        assert_eq!((last.cause, last.end_tick), (Cause::Spell, first_under), "{what}: ends on the tick the target crossed the floor");
        let fair = *w.weather().spell();
        assert_eq!((fair.kind, fair.start_tick), (SpellKind::Fair, first_under), "{what}: a fair stretch begins there");
        assert_eq!(w.weather().mode(), RainMode::Clear, "{what}");
        books_close(&w, &what);
    }
}
