//! MAP-LIFE's own checks on the check rows (contract §2): out-of-date marking, stable ids,
//! the debounces, the single pending request, and a revision change cancelling a background
//! run. The state machine only, with explicit times; no thread.

use std::time::{Duration, Instant};

use super::*;
use cubarium_voxel_sim::found::checks::{CheckRow, Group, Tier};

fn row(check: &str) -> CheckRow {
    CheckRow { tier: Tier::Quick, check: check.into(), group: Group::Errors, message: "m".into(), at: Some([1.0, 2.0, 3.0]), subject: None }
}

fn rev(t: u64) -> Revisions {
    Revisions { t, w: 0, p: 0, water: 0 }
}

fn checks(quick_ms: u64, background_ms: u64) -> EditorChecks {
    let mut c = EditorChecks::default();
    c.config = EditorLifeConfig { checks_debounce_ms: quick_ms, checks_background_debounce_ms: background_ms, populate_tries: 1, ..EditorLifeConfig::default() };
    c
}

#[test]
fn a_revision_bump_marks_rows_out_of_date_and_a_new_run_replaces_them_under_the_same_id() {
    let mut c = checks(0, 0);
    let (run, _) = c.begin(Tier::Quick, rev(1), None);
    c.post(run, row("books"), rev(1), 40);
    c.finish(run, Ok(()), 40);
    let v = c.value(rev(1));
    assert_eq!(v["rows"][0]["current"], true);
    assert_eq!(v["rows"][0]["as_of_tick"], 40);
    assert_eq!(v["rows"][0]["at"], json!([1.0, 2.0, 3.0]));
    let id = v["rows"][0]["id"].clone();
    let bumped = Revisions { p: 1, ..rev(1) };
    let v = c.value(bumped);
    assert_eq!(v["rows"].as_array().unwrap().len(), 1, "an out-of-date row is kept");
    assert_eq!(v["rows"][0]["current"], false, "and never shown as current");
    let (again, _) = c.begin(Tier::Quick, bumped, None);
    c.post(again, row("books"), bumped, 41);
    let v = c.value(bumped);
    assert_eq!(v["rows"].as_array().unwrap().len(), 1, "the new run's row replaced the old");
    assert_eq!(v["rows"][0]["current"], true);
    assert_eq!(v["rows"][0]["id"], id, "the same check keeps its id");
    assert_eq!(c.summary()["errors"], 1);
}

#[test]
fn a_finished_run_with_nothing_to_say_clears_its_tier_but_a_cancelled_one_keeps_what_was_posted() {
    let mut c = checks(0, 0);
    let (run, _) = c.begin(Tier::Background, rev(1), None);
    c.post(run, CheckRow { tier: Tier::Background, ..row("walk_route") }, rev(1), 0);
    c.finish(run, Err(None), 0);
    assert_eq!(c.value(rev(1))["rows"].as_array().unwrap().len(), 1, "rows posted before the cancel stay");
    assert_eq!(c.value(rev(1))["background"]["state"], "cancelled");
    let (run, _) = c.begin(Tier::Background, rev(2), None);
    c.finish(run, Ok(()), 0);
    assert!(c.value(rev(2))["rows"].as_array().unwrap().is_empty());
    // A run that is no longer the editor's posts nothing.
    c.post(run, row("books"), rev(2), 0);
    assert!(c.value(rev(2))["rows"].as_array().unwrap().is_empty());
}

#[test]
fn the_tiers_wait_for_their_debounces_and_run_once_per_revisions() {
    let mut c = checks(250, 1500);
    let t0 = Instant::now();
    let at = |ms| t0 + Duration::from_millis(ms);
    assert_eq!(c.schedule(rev(1), t0), None, "nothing at the change itself");
    assert_eq!(c.schedule(rev(1), at(249)), None);
    assert_eq!(c.schedule(rev(1), at(250)).map(|s| s.0), Some(Tier::Quick));
    let (q, _) = c.begin(Tier::Quick, rev(1), None);
    assert_eq!(c.schedule(rev(1), at(2000)), None, "one run at a time");
    c.finish(q, Ok(()), 0);
    assert_eq!(c.schedule(rev(1), at(1499)), None, "the quick tier ran for these revisions");
    assert_eq!(c.schedule(rev(1), at(1500)).map(|s| s.0), Some(Tier::Background));
    let (b, _) = c.begin(Tier::Background, rev(1), None);
    c.finish(b, Ok(()), 0);
    assert_eq!(c.schedule(rev(1), at(9000)), None, "both tiers ran for these revisions");
    // "Run checks" waits as the single pending request and starts the background tier at once.
    c.manual = Some(77);
    assert_eq!(c.schedule(rev(1), at(9001)), Some((Tier::Background, Some(77))));
    assert_eq!(c.manual, None);
}

#[test]
fn a_revision_change_cancels_a_background_run_in_flight() {
    let mut c = checks(0, 0);
    let t0 = Instant::now();
    c.schedule(rev(1), t0);
    let (_, cancel) = c.begin(Tier::Background, rev(1), None);
    assert_eq!(c.schedule(rev(1), t0), None);
    assert!(!cancel.load(Ordering::SeqCst));
    assert_eq!(c.schedule(rev(2), t0), None, "nothing starts while the run winds down");
    assert!(cancel.load(Ordering::SeqCst), "the change cancelled it");
}
