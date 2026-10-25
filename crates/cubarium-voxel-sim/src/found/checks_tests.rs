//! MAP-LIFE's own checks on the check tiers (contract §2): a cancel stops within one check,
//! and the acceptance check says when there is no life to judge. A bare staged ring; no
//! tuned number is asserted.

use std::cell::Cell;

use super::*;
use crate::params::Params;
use cubarium_voxel::{Config, Landform, Recipe};

fn ring() -> World {
    let cfg = Config {
        width: 32,
        height: 24,
        depth: 4,
        voxel_m: 0.25,
        seed: 6,
        landform: Landform::Staged(Recipe::DEFAULT),
        ..Config::default()
    };
    World::dry(cfg).unwrap()
}

/// Stops once `after` checks have started.
struct StopAfter {
    after: usize,
    started: Cell<usize>,
}

impl FoundingWatch for StopAfter {
    fn go_on(&self) -> bool {
        self.started.get() < self.after
    }
}

impl CheckWatch for StopAfter {
    fn check(&self, _name: &str, k: usize, of: usize) {
        assert_eq!(of, BACKGROUND.len());
        assert_eq!(k, self.started.get(), "checks start in order");
        self.started.set(k + 1);
    }
}

#[test]
fn a_cancel_stops_within_one_check_and_keeps_the_rows_posted() {
    let world = ring();
    let layers = LayerConfig::new(&Params::defaults(), world.config().voxel_m);
    let (flora, fauna) = layers.layers();
    let counts = [1; Founder::COUNT];
    for after in 1..BACKGROUND.len() {
        let watch = StopAfter { after, started: Cell::new(0) };
        let mut rows = Vec::new();
        let got = background(&world, &flora, &fauna, &layers, counts, &watch, &mut |r| rows.push(r));
        assert_eq!(got, Err(Cancelled), "stopped after {after}");
        assert_eq!(watch.started.get(), after, "no check starts after the stop");
        assert!(rows.iter().all(|r| BACKGROUND[..after].contains(&r.check.as_str())), "{rows:?}");
        assert!(rows.iter().all(|r| r.tier == Tier::Background));
    }
}

#[test]
fn a_full_run_judges_no_acceptance_without_life() {
    let world = ring();
    let layers = LayerConfig::new(&Params::defaults(), world.config().voxel_m);
    let (flora, fauna) = layers.layers();
    let mut rows = Vec::new();
    background(&world, &flora, &fauna, &layers, [1; Founder::COUNT], &(), &mut |r| rows.push(r)).unwrap();
    let acceptance: Vec<_> = rows.iter().filter(|r| r.check == "acceptance").collect();
    assert_eq!(acceptance.len(), 1, "{rows:?}");
    assert_eq!(acceptance[0].group, Group::Expectations);
}

#[test]
fn quick_on_dry_terrain_finds_no_open_books_and_reads_no_lake() {
    let rows = quick(&ring());
    assert!(rows.iter().all(|r| r.tier == Tier::Quick));
    assert!(!rows.iter().any(|r| r.check == "books" || r.check == "lake_size"), "{rows:?}");
}

#[test]
fn the_timings_round_trip_through_their_registry() {
    let cfg = EditorLifeConfig { checks_debounce_ms: 10, checks_background_debounce_ms: 20, populate_tries: 2, ..EditorLifeConfig::default() };
    registry().check(&cfg).unwrap();
    assert_eq!(registry().dump(&cfg).unwrap().len(), serde_json::to_value(cfg).unwrap().as_object().unwrap().len());
    assert!(registry().check(&EditorLifeConfig { populate_tries: 0, ..cfg }).is_err());
}
