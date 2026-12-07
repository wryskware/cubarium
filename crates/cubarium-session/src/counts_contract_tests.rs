use super::CountSeries;
use cubarium_observatory::query::{
    AnimalPopulation, FoodAmount, GroundStocks, Populations, VineCount, WorldClock,
};
use cubarium_observatory::{LifeBook, LifeEvent, What};
use serde_json::{Value, json};

const MINUTES_PER_DAY: u64 = 24 * 60;
const SAMPLE_MINUTES: u64 = 5;

#[test]
fn count_contract_samples_each_five_minute_bucket_at_different_tick_rates() {
    for (day_s, sec_per_tick) in [(8_640, 5), (8_640, 7), (7_200, 11)] {
        let step_s = day_s * SAMPLE_MINUTES / MINUTES_PER_DAY;
        let mut series = CountSeries::new();
        for tick in 0..=8 * step_s / sec_per_tick {
            let sim_s = (tick * sec_per_tick) as f64;
            series.offer(tick, sim_s, day_s as f64, vec![1]);
            // Another publication of the same tick must not add a second sample.
            series.offer(tick, sim_s, day_s as f64, vec![1]);
        }
        let buckets: Vec<_> = series
            .since(None)
            .map(|sample| sample.sim_s as u64 / step_s)
            .collect();
        let last_bucket = (8 * step_s / sec_per_tick) * sec_per_tick / step_s;
        assert_eq!(buckets, (0..=last_bucket).collect::<Vec<_>>(),
            "day length {day_s}s, ticks {sec_per_tick}s apart");
    }
}

#[test]
fn count_contract_evicts_oldest_and_queries_strictly_after_cursor() {
    let samples_in_ten_days = 10 * MINUTES_PER_DAY / SAMPLE_MINUTES;
    let last = samples_in_ten_days + 4;
    let step_s = 20;
    let day_s = step_s * MINUTES_PER_DAY / SAMPLE_MINUTES;
    let mut series = CountSeries::new();
    for index in 0..=last {
        // Tick IDs are deliberately different from sample indices and elapsed seconds.
        series.offer(index * 11, (index * step_s) as f64, day_s as f64, vec![index as u32]);
    }
    let query = series.query(None);
    let retained: Vec<_> = query["samples"].as_array().unwrap().iter()
        .map(|sample| sample["tick"].as_u64().unwrap())
        .collect();
    let first = last + 1 - samples_in_ten_days;
    assert_eq!(retained.len() as u64, samples_in_ten_days);
    assert_eq!(retained.first().copied(), Some(first * 11));
    assert_eq!(retained.last().copied(), Some(last * 11));
    assert!(retained.windows(2).all(|pair| pair[1] - pair[0] == 11));

    let newer = series.query(Some((last - 2) * 11));
    assert_eq!(
        newer["samples"].as_array().unwrap().iter().map(|s| &s["counts"]).collect::<Vec<_>>(),
        vec![&json!([last - 1]), &json!([last])]
    );
    assert_eq!(series.query(Some(last * 11))["samples"], json!([]));
}

fn publication(tick: u64, animals: &[(&str, u32)], series: &mut CountSeries) {
    let counts = animals.iter().map(|&(species, alive)| AnimalPopulation {
        species: species.into(),
        label: species.into(),
        role: String::new(),
        alive,
        adults: alive,
        juveniles: 0,
        pups: 0,
        riders: 0,
        eggs: 0,
        gestating: 0,
        deaths: 0,
        deaths_by_cause: vec![],
    }).collect();
    let day_s = (MINUTES_PER_DAY / SAMPLE_MINUTES) as f64;
    let phase = tick as f64 / day_s;
    series.publish(&WorldClock {
        tick, sim_elapsed_s: tick as f64, mode: "cycle".into(), day_length_s: day_s,
        day: 1, day_start: 0.0, day_phase: phase, hour: phase * 24.0, time_of_day: String::new(),
        sunrise_phase: 0.25, sunset_phase: 0.75, daylight: 0.0, night: true,
        year: None, dry_season: false, year_days: 0.0, season: None,
    }, &Populations {
        social: Default::default(),
        tick, animals: counts, plants: vec![], vines: VineCount { vines: 0, faces: 0 },
        ground: GroundStocks { litter: 0.0, dead_wood: 0.0, carrion: 0.0, film: 0.0 },
    });
}

#[test]
fn count_contract_preserves_fractional_field_faces() {
    use cubarium_observatory::query;
    use cubarium_voxel::{Command, Config, Material, World};
    use cubarium_voxel_fauna::{Fauna, FaunaConfig};
    use cubarium_voxel_flora::{Command as PlantCommand, Flora, FloraConfig, Species};

    let mut world = World::empty(Config { width: 4, height: 4, depth: 4, ..Config::default() });
    world.apply(Command::SetMaterial { x: 1, y: 1, z: 1, material: Material::Soil });
    let mut config = FloraConfig {
        groundcover_field: true,
        groundcover_founder_cover: 0.375,
        groundcover_cover_min: 0.0,
        ..FloraConfig::default()
    };
    let species = Species::Springturf;
    config.species_mut(species).ground_cover = true;
    let wood = config.species(species).wood_max;
    let mut flora = Flora::new(config);
    assert!(flora.apply(&world, PlantCommand::Seed { x: 1, z: 1, species, wood }));
    let fauna = Fauna::new(FaunaConfig::default());
    let mut series = CountSeries::new();
    series.publish(&query::clock(&world), &query::populations(&flora, &fauna));
    let result = series.query(None);
    let index = series.species().iter().position(|s| s == species.name()).unwrap();
    assert_eq!(result["samples"][0]["counts"][index], json!(0.375));
}

fn history_of(query: &Value, species: &str) -> Vec<(u64, Option<u64>)> {
    let index = query["species"].as_array().unwrap().iter().position(|s| s == species).unwrap();
    query["samples"].as_array().unwrap().iter()
        .map(|s| (s["tick"].as_u64().unwrap(), s["counts"][index].as_u64()))
        .collect()
}

#[test]
fn count_contract_keeps_history_across_species_arrival_and_extinction() {
    let mut series = CountSeries::new();
    publication(0, &[("bellwing", 4)], &mut series);
    publication(1, &[("bellwing", 6), ("loftstrider", 3)], &mut series);
    publication(2, &[("bellwing", 5), ("loftstrider", 0)], &mut series);

    let query = series.query(None);
    assert_eq!(
        (history_of(&query, "bellwing"), history_of(&query, "loftstrider")),
        (vec![(0, Some(4)), (1, Some(6)), (2, Some(5))],
         vec![(0, None), (1, Some(3)), (2, Some(0))]),
        "a newcomer has no pre-arrival count and must not erase other species history"
    );
}

fn event(tick: u64, animal: u64, what: What) -> LifeEvent {
    LifeEvent { tick, animal, what }
}

fn born(tick: u64, animal: u64, species: &str, how: &str) -> LifeEvent {
    event(tick, animal, What::Born { species: species.into(), how: how.into(), parent: None })
}

fn died(tick: u64, animal: u64, cause: &str) -> LifeEvent {
    event(tick, animal, What::Died { cause: cause.into(), by: None })
}

#[test]
fn count_contract_today_excludes_departures_and_yesterdays_late_batch() {
    let mut book = LifeBook::default();
    let mut series = CountSeries::new();
    // One simulated second per tick and a day boundary at tick 288.
    let midnight = 288;
    let day_s = midnight as f64;
    series.set_clock(midnight - 1, day_s - 1.0, 1, 0.0, day_s);
    let yesterday = [
        born(280, 8, "frondgrazer", "introduced"),
        born(280, 18, "bellwing", "introduced"),
        born(280, 19, "bellwing", "introduced"),
        born(281, 12, "ripple_snail", "introduced"),
        born(281, 15, "bellwing", "hatched"),
        born(282, 16, "frondgrazer", "live_birth"),
        born(282, 17, "frondgrazer", "live_birth"),
        event(282, 8, What::GaveBirth { young: vec![16, 17] }),
        event(283, 19, What::Kill { prey: 12, prey_species: "ripple_snail".into() }),
        died(283, 12, "killed_by_bellwing"),
        died(284, 15, "drowned"),
        died(284, 18, "aged"),
        died(284, 16, "removed"),
        died(285, 17, "dispersed"),
        event(285, 19, What::Meal {
            bout: "normal".into(), duration_s: 2.0,
            foods: vec![
                FoodAmount { food: "nectar".into(), organic: 0.25 },
                FoodAmount { food: "flesh".into(), organic: 0.5 },
            ],
        }),
    ];
    book.apply(&yesterday);
    series.tally(&yesterday, &book);
    assert_eq!(series.query(None)["today"], json!({
        "day": 1, "born": {"bellwing": 1, "frondgrazer": 2},
        "died": {"bellwing": {"drowned": 1, "aged": 1}, "ripple_snail": {"killed_by_bellwing": 1}},
        "kills": {"bellwing": {"ripple_snail": 1}},
        "meals": {"bellwing": {"nectar": 0.25, "flesh": 0.5}},
    }));

    series.set_clock(midnight + 1, day_s + 1.0, 2, 0.0, day_s);
    let empty_today = json!({"day": 2, "born": {}, "died": {}, "kills": {}, "meals": {}});
    assert_eq!(series.query(None)["today"], empty_today, "roll over even before the first event");

    let delayed_batch = [
        born(midnight - 1, 23, "bellwing", "hatched"),
        born(midnight, 24, "bellwing", "hatched"),
    ];
    book.apply(&delayed_batch);
    series.tally(&delayed_batch, &book);
    let mut expected = empty_today;
    expected["born"] = json!({"bellwing": 1});
    assert_eq!(series.query(None)["today"], expected, "midnight birth counts on day two only");
}

/// A publication of a world whose clock is `mode`, as `query::clock` would give it: the day
/// counted from `day_start` by simulated time, the sun at `phase` (which need not follow it),
/// or for `None` where the cycle puts it.
fn clock_publication(series: &mut CountSeries, tick: u64, mode: &str, day_start: f64, day_s: f64, phase: Option<f64>) -> i64 {
    let sim_s = tick as f64 * cubarium_voxel::DT;
    let day = (day_start + sim_s / day_s).floor() as i64 + 1;
    let phase = phase.unwrap_or((day_start + sim_s / day_s).rem_euclid(1.0));
    series.publish(&WorldClock {
        tick, sim_elapsed_s: sim_s, mode: mode.into(), day_length_s: day_s,
        day, day_start, day_phase: phase, hour: phase * 24.0, time_of_day: String::new(),
        sunrise_phase: 0.25, sunset_phase: 0.75, daylight: 1.0, night: false,
        year: None, dry_season: false, year_days: 0.0, season: None,
    }, &Populations {
        social: Default::default(),
        tick, animals: vec![], plants: vec![], vines: VineCount { vines: 0, faces: 0 },
        ground: GroundStocks { litter: 0.0, dead_wood: 0.0, carrion: 0.0, film: 0.0 },
    });
    day
}

/// REV-TABS 13: an event's day is the simulated day of its tick, the same day count the
/// published day number uses, whatever the sun shows: noon with the clock off, the wall
/// clock's hour in local mode, the cycle's own phase in cycle mode. A birth on the tick before
/// the first midnight, delivered after it, is yesterday's; one on the midnight tick is today's.
#[test]
fn count_contract_event_day_follows_its_tick_in_every_clock_mode() {
    let day_s = 1200.0;
    let ticks_per_day = (day_s / cubarium_voxel::DT).round() as u64;
    // (mode, the day count's start, the sun's phase: noon when off, the wall clock's when local)
    for (mode, day_start, phase) in
        [("off", 0.0, Some(0.5)), ("local", 0.0, Some(0.9)), ("local", 0.0, Some(0.05)), ("cycle", 0.25, None)]
    {
        let midnight = ((1.0 - day_start) * ticks_per_day as f64).round() as u64;
        let mut book = LifeBook::default();
        let mut series = CountSeries::new();
        let day = clock_publication(&mut series, midnight + 1, mode, day_start, day_s, phase);
        assert_eq!(day, 2, "{mode}: the publication is on day two");
        let batch = [born(midnight - 1, 1, "bellwing", "hatched"), born(midnight, 2, "bellwing", "hatched")];
        book.apply(&batch);
        series.tally(&batch, &book);
        assert_eq!(series.query(None)["today"]["day"], 2, "{mode}");
        assert_eq!(series.query(None)["today"]["born"], json!({"bellwing": 1}),
            "{mode} (sun at {phase:?}): yesterday's birth left out, the midnight one counted");

        // Before midnight, with the sun anywhere: an event after midnight starts day two.
        let mut book = LifeBook::default();
        let mut series = CountSeries::new();
        let day = clock_publication(&mut series, midnight - 10, mode, day_start, day_s, phase);
        assert_eq!(day, 1, "{mode}");
        let batch = [born(midnight - 5, 3, "bellwing", "hatched"), born(midnight + 5, 4, "bellwing", "hatched")];
        book.apply(&batch);
        series.tally(&batch, &book);
        assert_eq!(series.query(None)["today"]["day"], 2, "{mode} (sun at {phase:?}): the later birth starts day two");
        assert_eq!(series.query(None)["today"]["born"], json!({"bellwing": 1}), "{mode}");
    }
}

/// REV-TABS 11: the series read in pages, each page after the newest `sim_s` the last one
/// gave, is the whole series once, in order, even where a jump filled many steps that share
/// one publication's tick (a tick cursor would skip the rest of them); `more` is set on every
/// page but the last, and `newest_s` is the newest sample's time.
#[test]
fn count_contract_pages_read_the_whole_series_once() {
    let day_s = 288.0; // one simulated second a step
    let mut series = CountSeries::new();
    for t in 0..40u64 {
        series.offer(t, t as f64, day_s, vec![t as u32]);
    }
    // A jump of 100 steps in one publication: 100 samples carrying tick 40.
    series.offer(40, 139.0, day_s, vec![139]);
    let whole = series.query(None)["samples"].as_array().unwrap().clone();
    assert_eq!(whole.len(), 140);

    let mut read: Vec<Value> = vec![];
    let mut cursor: Option<f64> = None;
    let mut pages = 0;
    loop {
        let page = series.page(None, cursor, Some(16));
        let samples = page["samples"].as_array().unwrap();
        assert!(samples.len() <= 16, "a page holds at most its limit");
        pages += 1;
        read.extend(samples.iter().cloned());
        assert_eq!(page["newest_s"], json!(139.0));
        if !page["more"].as_bool().unwrap() {
            break;
        }
        cursor = samples.last().and_then(|s| s["sim_s"].as_f64());
        assert!(pages < 100, "the pages end");
    }
    assert_eq!(read, whole, "the pages together are the series, each sample once");
    assert_eq!(pages, 140usize.div_ceil(16));
    assert_eq!(series.page(None, Some(139.0), Some(16))["samples"], json!([]), "nothing after the newest");
    assert_eq!(series.page(None, Some(139.0), Some(16))["more"], json!(false));
    assert_eq!(CountSeries::new().page(None, None, Some(16))["newest_s"], Value::Null);
}
