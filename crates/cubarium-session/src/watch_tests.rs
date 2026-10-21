//! Independent tests for the patch watch (NOTICES-TESTS): hand-built snapshots and plant
//! sites fed through `WatchBook::patch` (the Godot selection path) and `WatchBook::publish`
//! (the ingest path). Every knob is set explicitly here; expectations come from the intent
//! ("absent for 2 h where it was seen most hours", "stock below a fraction of an hour ago",
//! one notice per event), not from the defaults.
use cubarium_observatory::query::AnimalDetail;
use cubarium_observatory::{Cadence, Controls, Observer, Snapshot};
use cubarium_voxel::World;
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::Flora;
use serde_json::{Value, json};

use crate::watch::{PlantSite, WatchBook, WatchConfig};

pub(crate) const MIN: f64 = 60.0;
pub(crate) const HOUR: f64 = 3600.0;

/// One-minute samples, one-hour comparison, two-hour absence, three-hour ring; "most
/// hours" is strictly more than half of up to three completed hours (at least two).
pub(crate) fn config() -> WatchConfig {
    WatchConfig {
        sample_period_s: MIN,
        retention_s: 3.0 * HOUR,
        comparison_s: HOUR,
        absent_s: 2.0 * HOUR,
        habitual_hours: 3,
        habitual_min_hours: 2,
        habitual_fraction: 0.5,
        stock_fraction: 0.25,
        max_boxes: 8,
    }
}

/// A published snapshot of an empty 8-voxel ring with no bodies; tests add their own.
/// Built once: publishing even an empty world costs milliseconds, and runs publish hundreds.
pub(crate) fn base_snapshot() -> Snapshot {
    static BASE: std::sync::OnceLock<Snapshot> = std::sync::OnceLock::new();
    BASE.get_or_init(build_base).clone()
}

fn build_base() -> Snapshot {
    let world = World::empty(cubarium_voxel::Config {
        width: 8,
        height: 4,
        depth: 2,
        ..Default::default()
    });
    let flora = Flora::new(Default::default());
    let fauna = Fauna::new(FaunaConfig::placeholder());
    let mut observer = Observer::new("watch fixture", Cadence::default());
    let mut s = observer
        .publish(
            &world,
            &flora,
            &fauna,
            Controls {
                speed: 1.0,
                paused: true,
                min_speed: crate::console::MIN_SPEED,
                max_speed: crate::console::MAX_SPEED,
            },
            std::time::Instant::now(),
        )
        .snapshot;
    s.animals.clear();
    s
}

pub(crate) fn animal(id: u64, label: &str, at: [f64; 3]) -> AnimalDetail {
    serde_json::from_value(json!({
        "id": id, "species": label.to_lowercase(), "label": label, "stage": "juvenile",
        "age_s": 0.0, "lifespan_s": 0.0, "body": 1.0, "size": 1.0, "fullness": 1.0,
        "energy": 1.0, "wound": 0.0, "dryness": 0.0, "activity": "walking",
        "x_m": at[0], "y_m": at[1], "z_m": at[2], "heading_rad": 0.0,
        "site": [0, 0, 0], "pack": null, "reserve": 0.0, "mineral": 0.0, "stomach": [],
        "eating": false, "emergency": false, "bout": null, "state": "walking",
        "steer": null, "striking": null, "riding": null, "gestating": false, "given": 0.0,
        "native": true, "den": null, "pup": false
    }))
    .expect("hand-built animal row")
}

pub(crate) fn at(t: f64, animals: Vec<AnimalDetail>) -> Snapshot {
    let mut s = base_snapshot();
    s.clock.sim_elapsed_s = t;
    s.animals = animals;
    s
}

pub(crate) fn plant(x: f64, species: &'static str, organic: f64) -> PlantSite {
    PlantSite {
        at: [x, 0.5, 0.5],
        species,
        pools: [organic, 0.0, 0.0, 0.0, 0.0],
    }
}

fn patch_args(min_x: f64, max_x: f64, label: &str) -> Value {
    json!({"box": {"min": [min_x, 0.0, 0.0], "max": [max_x, 1.0, 1.0]}, "label": label})
}

fn book() -> WatchBook {
    let mut b = WatchBook::default();
    b.configure(config()).unwrap();
    b
}

/// Publishes once a minute over `[from, to]` (whole minutes) and collects every notice
/// with the sim second it came at.
fn run(
    b: &mut WatchBook,
    from: f64,
    to: f64,
    mut scene: impl FnMut(f64) -> (Vec<AnimalDetail>, Vec<PlantSite>),
) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    let mut t = from;
    while t <= to + 1e-9 {
        let (animals, plants) = scene(t);
        for n in b.publish(&at(t, animals), plants) {
            out.push((t, n));
        }
        t += MIN;
    }
    out
}

/// A loftstrider stands in the grove (x 0.5 m) while `here(t)`.
fn grove(here: impl Fn(f64) -> bool) -> impl FnMut(f64) -> (Vec<AnimalDetail>, Vec<PlantSite>) {
    move |t| {
        let a = if here(t) {
            vec![animal(1, "Loftstrider", [0.5, 0.5, 0.5])]
        } else {
            vec![]
        };
        (a, Vec::new())
    }
}

#[test]
fn absence_fires_once_at_two_hours_where_seen_every_hour_and_not_before() {
    let mut b = book();
    b.patch(&patch_args(0.0, 1.0, "east grove"), &at(0.0, vec![]))
        .unwrap();
    // Present every minute for three hours, last seen at 3 h, then gone for 4 h.
    let last = 3.0 * HOUR;
    let notices = run(&mut b, MIN, 7.0 * HOUR, grove(|t| t <= last));
    assert_eq!(
        notices.len(),
        1,
        "one notice for one absence, none repeated: {notices:?}"
    );
    let (t, text) = &notices[0];
    assert!(
        *t > last + 2.0 * HOUR - MIN,
        "fired at 1 h 59 min or earlier: {t}"
    );
    assert!(
        *t <= last + 2.0 * HOUR,
        "late: fired at {t}, absence reached 2 h at {}",
        last + 2.0 * HOUR
    );
    assert!(
        text.contains("Loftstrider") && text.contains("east grove"),
        "{text}"
    );
}

#[test]
fn absence_never_fires_for_a_lineage_seen_in_only_one_hour_of_three() {
    let mut b = book();
    b.patch(&patch_args(0.0, 1.0, "east grove"), &at(0.0, vec![]))
        .unwrap();
    // Seen at 30 min and at 3 h: one of the three hours before its last sighting.
    let seen = |t: f64| (t - 0.5 * HOUR).abs() < 1.0 || (t - 3.0 * HOUR).abs() < 1.0;
    let notices = run(&mut b, MIN, 6.0 * HOUR, grove(seen));
    assert!(
        notices.is_empty(),
        "a rarely seen lineage is not missed: {notices:?}"
    );
}

#[test]
fn absence_refires_only_after_a_return_and_a_second_absence() {
    let mut b = book();
    b.patch(&patch_args(0.0, 1.0, "east grove"), &at(0.0, vec![]))
        .unwrap();
    // Here 0–3 h, gone 3–6 h, back and settled 6–9 h, gone 9–12 h.
    let here = |t: f64| t <= 3.0 * HOUR || (6.0 * HOUR..=9.0 * HOUR).contains(&t);
    let notices = run(&mut b, MIN, 12.0 * HOUR, grove(here));
    let times: Vec<f64> = notices.iter().map(|(t, _)| *t / HOUR).collect();
    assert_eq!(notices.len(), 2, "one per absence, at hours {times:?}");
    assert!(
        (5.0 - 1.0 / 60.0..=5.0).contains(&times[0])
            && (11.0 - 1.0 / 60.0..=11.0).contains(&times[1]),
        "{times:?}"
    );
}

#[test]
fn stock_rule_fires_strictly_below_the_fraction_once_per_drop_and_again_after_it_clears() {
    let mut b = book();
    let start = vec![
        plant(0.25, "vaulttree", 8.0),
        plant(0.75, "springturf", 8.0),
    ];
    b.publish(&at(0.0, vec![]), start);
    b.patch(&patch_args(0.0, 1.0, "east grove"), &at(0.0, vec![]))
        .unwrap();
    // vaulttree: 8 → 1.99 at 1 h (below a quarter), held; recovers its comparison as the
    // low value ages to an hour; then 1.99 → 0.4 at 3 h (below a quarter again).
    // springturf: 8 → exactly 2 at 1 h (a quarter, not below): never.
    let notices = run(&mut b, MIN, 5.0 * HOUR, |t| {
        let tree = if t < HOUR {
            8.0
        } else if t < 3.0 * HOUR {
            1.99
        } else {
            0.4
        };
        let turf = if t < HOUR { 8.0 } else { 2.0 };
        (
            vec![],
            vec![
                plant(0.25, "vaulttree", tree),
                plant(0.75, "springturf", turf),
            ],
        )
    });
    assert!(
        notices.iter().all(|(_, n)| !n.contains("springturf")),
        "exactly a quarter is not below: {notices:?}"
    );
    let tree: Vec<f64> = notices
        .iter()
        .filter(|(_, n)| n.contains("vaulttree"))
        .map(|(t, _)| *t / HOUR)
        .collect();
    assert_eq!(
        tree,
        vec![1.0, 3.0],
        "one notice per drop, at the drop: {notices:?}"
    );
}

#[test]
fn publications_within_one_sim_minute_make_one_sample() {
    let mut b = book();
    let args = patch_args(0.0, 1.0, "east grove");
    b.patch(&args, &at(0.0, vec![])).unwrap();
    let here = || vec![animal(1, "Loftstrider", [0.5, 0.5, 0.5])];
    // Fast-forward: five publications land in minute 0 and four in minute 1.
    for t in [5.0, 20.0, 40.0, 59.5, 60.0, 75.0, 90.0, 119.0] {
        b.publish(&at(t, here()), Vec::new());
    }
    let q = b.patch(&args, &at(119.0, here())).unwrap();
    assert_eq!(q["samples"], 2, "{q}");
    assert_eq!(
        q["other_eaters_seen"]["Loftstrider"], 1,
        "the first sample predates the body: {q}"
    );
}

#[test]
fn patch_change_is_null_before_an_hour_then_counts_only_the_box() {
    let mut b = book();
    let args = patch_args(0.0, 1.0, "east grove");
    let plants = |t: f64| {
        let a = if t < HOUR { 4.0 } else { 1.0 };
        // Two stands inside, one just outside the box's far edge.
        vec![
            plant(0.2, "vaulttree", a),
            plant(0.8, "vaulttree", 5.0),
            plant(1.5, "vaulttree", 100.0),
        ]
    };
    let eaters = |t: f64| {
        let mut v = vec![animal(9, "Frondgrazer", [3.0, 0.5, 0.5])]; // elsewhere
        if t == 0.0 {
            v.push(animal(2, "Seedporter", [0.5, 0.5, 0.5])); // only at the start
        }
        if t >= HOUR - 2.0 * MIN {
            v.push(animal(1, "Loftstrider", [0.5, 0.5, 0.5])); // the last few minutes
        }
        v
    };
    b.publish(&at(0.0, eaters(0.0)), plants(0.0));
    b.patch(&args, &at(0.0, eaters(0.0))).unwrap();
    let mut t = MIN;
    while t < HOUR {
        b.publish(&at(t, eaters(t)), plants(t));
        t += MIN;
    }
    let q = b.patch(&args, &at(t - MIN, vec![])).unwrap();
    assert!(
        q["change_1h"].is_null(),
        "59 minutes of history has no hour-old row: {q}"
    );
    for t in [HOUR, HOUR + MIN] {
        b.publish(&at(t, eaters(t)), plants(t));
    }
    let q = b.patch(&args, &at(HOUR + MIN, vec![])).unwrap();
    assert_eq!(
        q["stock_now"]["vaulttree"]["organic"], 6.0,
        "1 + 5 inside, 100 outside: {q}"
    );
    assert_eq!(
        q["change_1h"]["vaulttree"]["organic"], -3.0,
        "6 now against 9 an hour ago: {q}"
    );
    let seen = q["other_eaters_seen"].as_object().unwrap();
    assert_eq!(
        seen.get("Loftstrider").and_then(Value::as_u64),
        Some(4),
        "samples at 58, 59, 60, 61 min: {q}"
    );
    assert!(
        !seen.contains_key("Seedporter"),
        "seen only over an hour ago: {q}"
    );
    assert!(!seen.contains_key("Frondgrazer"), "never in the box: {q}");
}

#[test]
fn adjacent_boxes_split_bodies_and_plants_on_their_shared_edge_without_overlap() {
    let mut b = book();
    let left = patch_args(0.0, 1.0, "left");
    let right = patch_args(1.0, 2.0, "right");
    let snap = at(
        0.0,
        vec![
            animal(1, "Loftstrider", [1.0, 0.5, 0.5]),
            animal(2, "Loftstrider", [0.0, 0.5, 0.5]),
        ],
    );
    b.publish(
        &snap,
        vec![plant(1.0, "vaulttree", 3.0), plant(0.0, "vaulttree", 5.0)],
    );
    let l = b.patch(&left, &snap).unwrap();
    let r = b.patch(&right, &snap).unwrap();
    let count = |q: &Value| q["sightings_now"]["Loftstrider"].as_u64().unwrap_or(0);
    let stock = |q: &Value| {
        q["stock_now"]["vaulttree"]["organic"]
            .as_f64()
            .unwrap_or(0.0)
    };
    assert_eq!(
        count(&l) + count(&r),
        2,
        "each edge body counted once: {l} {r}"
    );
    assert_eq!(
        stock(&l) + stock(&r),
        8.0,
        "each edge stand counted once: {l} {r}"
    );
    // The documented convention: lower bound in, upper bound out, the same for both.
    assert_eq!((count(&l), stock(&l)), (1, 5.0), "{l}");
}

#[test]
#[ignore = "DEFECT NOTICES-SEAM: boxes cannot cross the ring seam x = width·voxel_m"]
fn a_box_across_the_ring_seam_sees_both_sides() {
    // DEFECT: `PatchBox::contains` compares raw metres and never wraps x, although the
    // world is a ring (cubarium-voxel: "x along the strip (wraps)") and the snapshot
    // carries width and voxel_m. A selection spanning the seam, written as a contiguous
    // box past the far end, sees only the near side.
    let mut b = book();
    let mut snap = at(0.0, vec![]);
    let ring = f64::from(snap.summary.width) * snap.summary.voxel_m;
    snap.animals = vec![
        animal(1, "Loftstrider", [ring - 0.25, 0.5, 0.5]),
        animal(2, "Loftstrider", [0.25, 0.5, 0.5]),
    ];
    let plants = vec![
        plant(ring - 0.25, "vaulttree", 3.0),
        plant(0.25, "vaulttree", 5.0),
    ];
    b.publish(&snap, plants);
    let q = b
        .patch(&patch_args(ring - 0.5, ring + 0.5, "seam grove"), &snap)
        .unwrap();
    assert_eq!(q["sightings_now"]["Loftstrider"], 2, "{q}");
    assert_eq!(q["stock_now"]["vaulttree"]["organic"], 8.0, "{q}");
}

#[test]
#[ignore = "DEFECT NOTICES-GAP: one skipped sim minute wipes the whole ring and its absence state"]
fn a_skipped_minute_keeps_the_ring_and_the_absence_still_fires() {
    // DEFECT: `Watch::offer` clears rows, sightings and low stocks whenever a sample lands
    // more than one bucket after the last (watch.rs:216-223). A stalled or fast-forwarded
    // publication cadence (no publication inside some sim minute) therefore restarts the
    // three-hour history: here publications come every two sim minutes during the absence
    // and the notice never fires, and the ring holds one row.
    let mut b = book();
    let args = patch_args(0.0, 1.0, "east grove");
    b.patch(&args, &at(0.0, vec![])).unwrap();
    let mut notices = run(&mut b, MIN, 3.0 * HOUR, grove(|_| true));
    let mut t = 3.0 * HOUR + 2.0 * MIN;
    while t <= 5.5 * HOUR {
        notices.extend(
            b.publish(&at(t, vec![]), Vec::new())
                .into_iter()
                .map(|n| (t, n)),
        );
        t += 2.0 * MIN;
    }
    let q = b.patch(&args, &at(t - 2.0 * MIN, vec![])).unwrap();
    assert!(
        q["samples"].as_u64().unwrap() > 1,
        "history kept across skipped minutes: {q}"
    );
    assert_eq!(
        notices.len(),
        1,
        "the 2 h absence still fires once: {notices:?}"
    );
}

#[test]
fn boxes_keep_separate_histories_and_notices() {
    let mut b = book();
    b.patch(&patch_args(0.0, 1.0, "east grove"), &at(0.0, vec![]))
        .unwrap();
    b.patch(&patch_args(4.0, 5.0, "west grove"), &at(0.0, vec![]))
        .unwrap();
    // A loftstrider lives in the east grove until 3 h; a second one stays in the west
    // grove throughout. The west grove's stock collapses at 1 h; the east grove's holds.
    let notices = run(&mut b, MIN, 6.0 * HOUR, |t| {
        let mut a = vec![animal(2, "Loftstrider", [4.5, 0.5, 0.5])];
        if t <= 3.0 * HOUR {
            a.push(animal(1, "Loftstrider", [0.5, 0.5, 0.5]));
        }
        let west = if t < HOUR { 8.0 } else { 1.0 };
        (
            a,
            vec![plant(0.5, "vaulttree", 8.0), plant(4.5, "vaulttree", west)],
        )
    });
    let texts: Vec<&str> = notices.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert_eq!(
        texts
            .iter()
            .filter(|n| n.contains("Loftstrider") && n.contains("east grove"))
            .count(),
        1,
        "{texts:?}"
    );
    assert_eq!(
        texts
            .iter()
            .filter(|n| n.contains("vaulttree") && n.contains("west grove"))
            .count(),
        1,
        "{texts:?}"
    );
}
