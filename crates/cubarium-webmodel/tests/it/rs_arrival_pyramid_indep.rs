//! **RS-ARRIVAL-TESTS (independent pass): the pyramid tool reads the rimling and the
//! skewgaze** (`cubarium_webmodel::pyramid_tool::read_census`). Requirement:
//! `/build/scratch/RS-ARRIVAL/brief.md` "Deliver" 4: rimling leaf eaten by host class, stocks
//! by stage, catches by eater, skewgaze pairs, nests, chicks and deliveries, and vine leaf
//! counted once on both the production and the consumption side. A three-row census made by
//! hand; every expected figure is worked below from its rows. Files go under
//! `CARGO_TARGET_TMPDIR`.

use std::path::PathBuf;

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::params::Params;
use cubarium_webmodel::pyramid_tool::{level_of, read_census, CatchRate, Level, RIMLING_EATERS};

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

const BAND: (f64, f64) = (0.6, 0.3);

/// Columns the reader needs that this test leaves at zero.
fn zero_columns() -> Vec<String> {
    let mut cols: Vec<String> = ["fixed_in", "fruit_set_floor", "fruit_set_visited", "bloomcrown_in_flower", "lanternberry_in_flower", "vine_faces", "gc_foliage", "lake_m2"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    for s in [Species::Bloomcrown, Species::Lanternberry, Species::Vaulttree] {
        cols.push(format!("{}_fruit_made", s.name()));
        cols.push(format!("{}_fruit_set", s.name()));
    }
    cols
}

/// Writes a census of `columns` (name, value at minutes 0, 30 and 60) plus the zero columns.
fn write(name: &str, columns: &[(String, [f64; 3])]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("rs-arrival-pyramid-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut all: Vec<(String, [f64; 3])> = vec![
        ("sim_min".into(), [0.0, 30.0, 60.0]),
        ("voxel_m".into(), [0.25; 3]),
        ("support_sites".into(), [400.0; 3]),
        ("floor_area_m2".into(), [25.0; 3]),
    ];
    all.extend(columns.iter().cloned());
    all.extend(zero_columns().into_iter().map(|c| (c, [0.0; 3])));
    let mut text = all.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(",") + "\n";
    for row in 0..3 {
        text += &(all.iter().map(|c| c.1[row].to_string()).collect::<Vec<_>>().join(",") + "\n");
    }
    let p = dir.join("census.csv");
    std::fs::write(&p, text).unwrap();
    p
}

fn col(name: &str, v: [f64; 3]) -> (String, [f64; 3]) {
    (name.to_string(), v)
}

/// The window is minutes 30 to 60 (1,800 s); the row at minute 0 holds wild values a reader
/// must not use. Rates are the 30-to-60 growth over 1,800 s; stocks are the minute-60 row.
///
/// Leaf (cumulative, kg): all leaf built 10 → 46 (0.02/s), of which vine 2 → 11 (0.005/s);
/// all leaf eaten 4 → 22 (0.01/s), of which vine 1 → 4.6 (0.002/s); standing foliage
/// 20 → 23.6 (0.002/s). Vine counted once:
/// - all-host leaf (the rimling's level) is 0.02/s, not 0.025;
/// - the low and tall bands are the stand and field leaf, 0.015/s × 0.6 and × 0.3;
/// - leaf fall is stand and field leaf less stand and field eaten less the standing change:
///   0.015 − 0.008 − 0.002 = 0.005/s (0.003 if the vine's eating were left in, 0.010 if the
///   vine's leaf were left in the production).
///
/// Rimlings: leaf eaten on stands 1 → 1.9, vines 0.5 → 0.68, field 0 → 0.36 (0.0005,
/// 0.0001, 0.0002 per s); stocks at minute 60 eggs 120, young 37.5, landed 14, flying 6
/// (minute 30: 300, 10, 0, 50); emerged 100 → 280 heads (0.1/s) and 0.04 → 0.112 kg
/// (4e-5/s). Catches, heads over the window, each eater its own: seedporter 18, colony 36,
/// browser 9, skewgaze 54, lanternjaw 3.6, at 0.4 g a head. Skewgaze at minute 60: pairs 2,
/// grounds 2, nests 1, chicks 3 (minute 30: 1, 0, 0, 0); deliveries 10 → 46 (0.02/s),
/// 0.004 → 0.0184 kg (8e-6/s).
#[test]
fn the_pyramid_reads_rimling_stocks_catches_skewgaze_nests_and_counts_vine_leaf_once() {
    let mut cols = vec![
        col("leaf_produced", [900.0, 10.0, 46.0]),
        col("vine_leaf_produced", [700.0, 2.0, 11.0]),
        col("leaf_eaten", [800.0, 4.0, 22.0]),
        col("vine_leaf_eaten", [600.0, 1.0, 4.6]),
        col("standing_foliage", [500.0, 20.0, 23.6]),
        col("rimling_eggs", [999.0, 300.0, 120.0]),
        col("rimling_young", [999.0, 10.0, 37.5]),
        col("rimling_landed", [999.0, 0.0, 14.0]),
        col("rimling_flying", [999.0, 50.0, 6.0]),
        col("rimling_emerged", [0.0, 100.0, 280.0]),
        col("rimling_emerged_organic", [0.0, 0.04, 0.112]),
        col("rimling_leaf_eaten", [0.0, 1.5, 2.94]),
        col("rimling_leaf_stand", [0.0, 1.0, 1.9]),
        col("rimling_leaf_vine", [0.0, 0.5, 0.68]),
        col("rimling_leaf_field", [0.0, 0.0, 0.36]),
        col("skewgaze_pairs", [9.0, 1.0, 2.0]),
        col("skewgaze_grounds", [9.0, 0.0, 2.0]),
        col("skewgaze_nests", [9.0, 0.0, 1.0]),
        col("skewgaze_chicks", [9.0, 0.0, 3.0]),
        col("skewgaze_deliveries", [0.0, 10.0, 46.0]),
        col("skewgaze_delivered_organic", [0.0, 0.004, 0.0184]),
    ];
    let caught = [18.0, 36.0, 9.0, 54.0, 3.6];
    for (eater, n) in RIMLING_EATERS.into_iter().zip(caught) {
        cols.push(col(&format!("rimling_caught_{eater}"), [0.0, 5.0, 5.0 + n]));
        cols.push(col(&format!("rimling_caught_{eater}_organic"), [0.0, 0.002, 0.002 + 0.0004 * n]));
    }
    let path = write("window", &cols);
    let c = read_census(&path, Some(30.0), Some(60.0), &Params::defaults(), BAND).expect("the census reads");
    assert_eq!(c.window, (30.0, 60.0));

    // Vine leaf once, production and consumption.
    assert!(close(c.per_s[&Level::LeafAll], 0.02), "{:?}", c.per_s);
    assert!(close(c.per_s[&Level::LeafLow], 0.015 * 0.6), "{:?}", c.per_s);
    assert!(close(c.per_s[&Level::LeafTall], 0.015 * 0.3), "{:?}", c.per_s);
    assert!(close(c.per_s[&Level::Litter], 0.005), "leaf fall: {:?}", c.per_s);
    assert!(close(c.leaf_eaten_per_s, 0.01) && close(c.vine_eaten_per_s, 0.002) && close(c.vine_leaf_per_s, 0.005), "{c:?}");

    let r = c.rimlings.as_ref().expect("a census with rimling columns has a rimling window");
    let leaf = r.leaf_per_s;
    assert!(close(leaf[0], 0.0005) && close(leaf[1], 0.0001) && close(leaf[2], 0.0002), "stand, vine, field: {leaf:?}");
    assert_eq!((r.eggs, r.young, r.landed, r.flying), (120.0, 37.5, 14.0, 6.0), "stocks at the window's end");
    assert!(close(r.emergence.heads_per_s, 0.1) && close(r.emergence.organic_per_s, 4e-5), "{:?}", r.emergence);
    for ((eater, n), got) in RIMLING_EATERS.into_iter().zip(caught).zip(r.catches) {
        let want = CatchRate { heads_per_s: n / 1800.0, organic_per_s: 0.0004 * n / 1800.0 };
        assert!(close(got.heads_per_s, want.heads_per_s) && close(got.organic_per_s, want.organic_per_s), "{eater}: {got:?}, by hand {want:?}");
    }
    assert_eq!((r.skewgaze_pairs, r.skewgaze_grounds, r.skewgaze_nests, r.skewgaze_chicks), (2.0, 2.0, 1.0, 3.0));
    assert!(close(r.skewgaze_deliveries.heads_per_s, 0.02) && close(r.skewgaze_deliveries.organic_per_s, 8e-6), "{:?}", r.skewgaze_deliveries);

    // The rimling eats leaf on every host; the skewgaze is a hunter.
    assert_eq!(level_of(Founder::Rimling), Some(Level::LeafAll));
    assert_eq!(level_of(Founder::Skewgaze), Some(Level::Hunter));
}

/// A census from before the rimling: no vine or rimling columns. It still reads; the vine
/// counts as none (the bands split all of the leaf) and there is no rimling window.
#[test]
fn an_older_census_without_vine_or_rimling_columns_still_reads() {
    let cols = vec![
        col("leaf_produced", [0.0, 10.0, 46.0]),
        col("leaf_eaten", [0.0, 4.0, 22.0]),
        col("standing_foliage", [0.0, 20.0, 23.6]),
    ];
    let path = write("old", &cols);
    let c = read_census(&path, Some(30.0), Some(60.0), &Params::defaults(), BAND).expect("an older census reads");
    assert!(c.rimlings.is_none());
    assert!(close(c.per_s[&Level::LeafAll], 0.02) && close(c.per_s[&Level::LeafLow], 0.02 * 0.6), "{:?}", c.per_s);
    // 0.02 − 0.01 − 0.002.
    assert!(close(c.per_s[&Level::Litter], 0.008), "{:?}", c.per_s);
}
