//! **MENU-TABS: every species' count over the last ten game days**, for the Populations tab
//! (design/ui/design-language.md, "The Populations tab is a table with a detail panel"), and
//! what happened to each species today.
//!
//! - **The series**: every species' count, one sample every [`STEP_FRACTION`] of a game day
//!   (five game minutes), the newest [`SPAN_DAYS`] game days kept (2880 samples of about 25
//!   counts: a few hundred kB). A count is what the field guide shows: an animal lineage's
//!   adults, juveniles, pups and riders; a plant species' stands; the latticevine's vines.
//!   Species are in the populations' own order (every lineage in `Founder::ALL`, every flora
//!   species, then the latticevine), so a sample never changes shape.
//! - **Today** (the game day of the newest publication): births (`born` events, live births
//!   and hatchings, never introductions), deaths by cause (`died` events, never `removed` or
//!   `dispersed`), kills by prey species and meals by food class, each by the species of the
//!   animal the event is about (read from the life book).
//!
//! Kept in memory only, on the readers' side (the hub), like the 6 h history: a world
//! loaded or replaced starts both again. It is not in the save: the save holds the sim's
//! layers, written on the loop's thread, and this series lives with the readers, so keeping
//! it would mean a new file and a hand-over between the threads, not a plain added field.
//!
//! Served by `Session::query("counts", {since?: tick})`: [`CountSeries::query`].

use std::collections::{BTreeMap, VecDeque};

use cubarium_observatory::query::{Populations, WorldClock};
use cubarium_observatory::{LifeBook, LifeEvent, What};
use serde_json::{Value, json};

/// Game days the series keeps.
pub const SPAN_DAYS: f64 = 10.0;
/// One sample every this much of a game day: five game minutes.
pub const STEP_FRACTION: f64 = 1.0 / 288.0;
/// The latticevine's name in the series (it is the vine cover, not a flora species).
pub const LATTICEVINE: &str = crate::guide::LATTICEVINE;

/// One sample: the tick and simulated seconds it was taken at, and every species' count in
/// [`CountSeries::species`] order.
#[derive(Clone, Debug, PartialEq)]
pub struct CountSample {
    pub tick: u64,
    pub sim_s: f64,
    pub counts: Vec<u32>,
}

/// Today's tallies, by species (`Founder::name`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Today {
    /// The game day they count (from 1); 0 before the first publication.
    pub day: i64,
    pub born: BTreeMap<String, u32>,
    pub died: BTreeMap<String, BTreeMap<String, u32>>,
    pub kills: BTreeMap<String, BTreeMap<String, u32>>,
    /// Organic matter eaten, by food class.
    pub meals: BTreeMap<String, BTreeMap<String, f64>>,
}

/// The clock of the newest publication: what an event's day is read against.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ClockMark {
    tick: u64,
    sim_s: f64,
    day: i64,
    day_phase: f64,
    day_length_s: f64,
}

/// The series and today's tallies.
#[derive(Clone, Debug, Default)]
pub struct CountSeries {
    species: Vec<String>,
    samples: VecDeque<CountSample>,
    clock: Option<ClockMark>,
    today: Today,
}

impl CountSeries {
    pub fn new() -> CountSeries {
        CountSeries::default()
    }

    /// The species, in sample order.
    pub fn species(&self) -> &[String] {
        &self.species
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn today(&self) -> &Today {
        &self.today
    }

    /// Simulated seconds between samples, for a day `day_length_s` long.
    pub fn step_s(day_length_s: f64) -> f64 {
        day_length(day_length_s) * STEP_FRACTION
    }

    /// Samples the series holds: [`SPAN_DAYS`] of them.
    pub fn capacity() -> usize {
        (SPAN_DAYS / STEP_FRACTION).round() as usize
    }

    /// A publication: its clock moves today on, and its populations are sampled if one is due.
    pub fn publish(&mut self, clock: &WorldClock, pops: &Populations) {
        self.set_clock(clock.tick, clock.sim_elapsed_s, clock.day, clock.day_phase, clock.day_length_s);
        let (species, counts) = counts_of(pops);
        if species != self.species {
            // Another world's shape (or the first): start again.
            self.species = species;
            self.samples.clear();
        }
        self.offer(clock.tick, clock.sim_elapsed_s, clock.day_length_s, counts);
    }

    /// The clock now: a later day starts today's tallies again.
    pub fn set_clock(&mut self, tick: u64, sim_s: f64, day: i64, day_phase: f64, day_length_s: f64) {
        self.clock = Some(ClockMark { tick, sim_s, day, day_phase, day_length_s: day_length(day_length_s) });
        if day > self.today.day {
            self.today = Today { day, ..Today::default() };
        }
    }

    /// Add a sample of `counts` taken at `sim_s` if one is due: the first, one a step or more
    /// after the newest, or one from before the newest (a world loaded or replaced: the
    /// series starts again). Returns whether it was taken.
    pub fn offer(&mut self, tick: u64, sim_s: f64, day_length_s: f64, counts: Vec<u32>) -> bool {
        let step = Self::step_s(day_length_s);
        if let Some(last) = self.samples.back() {
            if sim_s < last.sim_s {
                self.samples.clear();
            } else if sim_s - last.sim_s < step - 1e-9 {
                return false;
            }
        }
        self.samples.push_back(CountSample { tick, sim_s, counts });
        while self.samples.len() > Self::capacity() {
            self.samples.pop_front();
        }
        true
    }

    /// The samples after `tick` (all of them for `None`), oldest first.
    pub fn since(&self, tick: Option<u64>) -> impl Iterator<Item = &CountSample> {
        self.samples.iter().filter(move |s| tick.is_none_or(|t| s.tick > t))
    }

    /// The game day an event at `tick` fell on, read against the newest clock; `None` before
    /// the first publication.
    fn day_of(&self, tick: u64) -> Option<i64> {
        let c = self.clock?;
        let per_tick = if c.tick > 0 { c.sim_s / c.tick as f64 } else { cubarium_voxel::DT };
        let dt_s = (tick as f64 - c.tick as f64) * per_tick;
        Some(c.day + (c.day_phase + dt_s / c.day_length_s).floor() as i64)
    }

    /// Tally life events (after the book has filed them, so every animal they name has its
    /// record): each counts for its own day, a later day starting today's tallies again and an
    /// earlier day's event left out.
    pub fn tally(&mut self, events: &[LifeEvent], book: &LifeBook) {
        let species = |id: u64| book.record(id).map(|r| r.species.clone());
        for e in events {
            let Some(day) = self.day_of(e.tick) else { continue };
            if day > self.today.day {
                self.today = Today { day, ..Today::default() };
            }
            if day < self.today.day {
                continue;
            }
            let t = &mut self.today;
            match &e.what {
                What::Born { species: s, how, .. } if how != "introduced" => {
                    *t.born.entry(s.clone()).or_default() += 1;
                }
                What::Died { cause, .. } if cause != "removed" && cause != "dispersed" => {
                    if let Some(s) = species(e.animal) {
                        *t.died.entry(s).or_default().entry(cause.clone()).or_default() += 1;
                    }
                }
                What::Kill { prey, prey_species } => {
                    if let Some(s) = species(e.animal) {
                        let prey = species(*prey).unwrap_or_else(|| prey_species.clone());
                        *t.kills.entry(s).or_default().entry(prey).or_default() += 1;
                    }
                }
                What::Meal { foods, .. } => {
                    if let Some(s) = species(e.animal) {
                        let m = t.meals.entry(s).or_default();
                        for f in foods {
                            *m.entry(f.food.clone()).or_default() += f.organic;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// `query("counts", {since?})`: `{step_s, span_days, species, samples: [{tick, sim_s,
    /// counts}], today: {day, born, died, kills, meals}}`, the samples after tick `since`
    /// (all of them without it).
    pub fn query(&self, since: Option<u64>) -> Value {
        let step_s = self.clock.map_or(Self::step_s(0.0), |c| Self::step_s(c.day_length_s));
        let samples: Vec<Value> =
            self.since(since).map(|s| json!({ "tick": s.tick, "sim_s": s.sim_s, "counts": s.counts })).collect();
        let t = &self.today;
        json!({
            "step_s": step_s,
            "day_length_s": self.clock.map_or(day_length(0.0), |c| c.day_length_s),
            "span_days": SPAN_DAYS,
            "species": self.species,
            "samples": samples,
            "today": { "day": t.day, "born": t.born, "died": t.died, "kills": t.kills, "meals": t.meals },
        })
    }
}

/// A clock's day length, or a 24 h day where it has none.
fn day_length(s: f64) -> f64 {
    if s.is_finite() && s > 0.0 { s } else { 86_400.0 }
}

/// Every species' name and count, in the populations' order (see the module notes).
pub fn counts_of(pops: &Populations) -> (Vec<String>, Vec<u32>) {
    let mut species = Vec::with_capacity(pops.animals.len() + pops.plants.len() + 1);
    let mut counts = Vec::with_capacity(species.capacity());
    for a in &pops.animals {
        species.push(a.species.clone());
        counts.push(a.adults + a.juveniles + a.pups + a.riders);
    }
    for p in &pops.plants {
        species.push(p.species.clone());
        counts.push(p.stands);
    }
    species.push(LATTICEVINE.to_string());
    counts.push(pops.vines.vines);
    (species, counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_observatory::query::FoodAmount;

    fn event(tick: u64, animal: u64, what: What) -> LifeEvent {
        LifeEvent { tick, animal, what }
    }

    fn born(tick: u64, animal: u64, species: &str, how: &str) -> LifeEvent {
        event(tick, animal, What::Born { species: species.into(), how: how.into(), parent: None })
    }

    /// Five game minutes on a 24 h day is 300 s: a sample is taken only a step after the
    /// newest, the series keeps ten days of them, and a time from before the newest starts it
    /// again.
    #[test]
    fn samples_every_step_and_keeps_ten_days() {
        let mut s = CountSeries::new();
        let day = 86_400.0;
        assert_eq!(CountSeries::step_s(day), 300.0);
        assert!(s.offer(0, 0.0, day, vec![1]));
        assert!(!s.offer(1, 299.0, day, vec![2]), "under a step after the newest");
        assert!(s.offer(2, 300.0, day, vec![3]));
        assert_eq!(s.since(None).map(|x| x.counts[0]).collect::<Vec<_>>(), vec![1, 3]);
        assert_eq!(s.since(Some(0)).count(), 1, "since a tick: only the later samples");
        // Eleven days of steps: ten days' worth stay, the oldest gone.
        for i in 2..(11 * 288) {
            s.offer(i as u64 + 1, i as f64 * 300.0, day, vec![i as u32]);
        }
        assert_eq!(s.len(), 2880);
        let first = s.since(None).next().unwrap();
        assert_eq!(first.counts[0], 11 * 288 - 2880, "the newest ten days are kept");
        // A shorter day steps by its own five game minutes.
        assert!((CountSeries::step_s(1200.0) - 1200.0 / 288.0).abs() < 1e-9);
        // Back in time (a load): the series starts again.
        assert!(s.offer(5, 10.0, day, vec![9]));
        assert_eq!(s.len(), 1);
    }

    /// Births, deaths by cause, kills and meals count for the species of the animal named;
    /// introductions, removals and dispersals don't; a later day starts the tallies again and
    /// an event from an earlier day is left out.
    #[test]
    fn tallies_today_by_species() {
        let mut book = LifeBook::default();
        let mut s = CountSeries::new();
        // Day 3 at noon, 20 ticks a second, a 24 h day: tick 1000 is 50 s after it.
        s.set_clock(1000, 50.0, 3, 0.5, 86_400.0);
        let events = vec![
            born(990, 1, "lanternjaw", "live_birth"),
            born(991, 2, "littershredder", "hatched"),
            born(992, 3, "lanternjaw", "introduced"),
            born(993, 4, "chorister", "live_birth"),
            event(995, 4, What::Kill { prey: 2, prey_species: "littershredder".into() }),
            event(995, 2, What::Died { cause: "killed_by_chorister".into(), by: Some(4) }),
            event(996, 1, What::Died { cause: "aged".into(), by: None }),
            event(996, 3, What::Died { cause: "removed".into(), by: None }),
            event(997, 4, What::Meal { bout: "normal".into(), foods: vec![FoodAmount { food: "carrion".into(), organic: 0.5 }], duration_s: 3.0 }),
        ];
        book.apply(&events);
        s.tally(&events, &book);
        let t = s.today();
        assert_eq!(t.day, 3);
        assert_eq!(t.born.get("lanternjaw"), Some(&1), "an introduction is not a birth");
        assert_eq!(t.born.get("littershredder"), Some(&1));
        assert_eq!(t.died["littershredder"].get("killed_by_chorister"), Some(&1));
        assert_eq!(t.died["lanternjaw"].get("aged"), Some(&1));
        assert_eq!(t.died["lanternjaw"].len(), 1, "a removal is not a death");
        assert_eq!(t.kills["chorister"].get("littershredder"), Some(&1));
        assert_eq!(t.meals["chorister"].get("carrion"), Some(&0.5));
        // Half a day plus later (12 h = 864 000 ticks): day 4 starts again.
        let late = 1000 + 864_000 + 20;
        let next = vec![born(late, 5, "lanternjaw", "live_birth")];
        book.apply(&next);
        s.tally(&next, &book);
        assert_eq!(s.today().day, 4);
        assert_eq!(s.today().born.get("lanternjaw"), Some(&1));
        assert!(s.today().died.is_empty());
        // A straggler from day 3 is left out.
        let old = vec![born(1001, 6, "lanternjaw", "live_birth")];
        book.apply(&old);
        s.tally(&old, &book);
        assert_eq!(s.today().born.get("lanternjaw"), Some(&1));
        let q = s.query(None);
        assert_eq!(q["today"]["day"], 4);
        assert_eq!(q["today"]["born"]["lanternjaw"], 1);
    }
}

#[cfg(test)]
#[path = "counts_contract_tests.rs"]
mod contract_tests;
