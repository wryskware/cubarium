//! **ARRIVAL-TESTS (independent pass): the pyramid tool's readers** (`examples/pyramid.rs`,
//! readers in `cubarium_webmodel::pyramid_tool`). The census window reader, the pooled
//! vitals, the founding counts against land and the rescaling of production to another
//! ground are checked on small hand-made files against hand-worked values. Each figure is
//! compared at the precision the tool prints it ([`printed`]), as when these tests read the
//! tool's output. The pure arithmetic (`cubarium_voxel_sim::pyramid`) has its own hand tests
//! beside it. Files go under `CARGO_TARGET_TMPDIR`.

use std::path::{Path, PathBuf};

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::params::Params;
use cubarium_webmodel::pyramid_tool::{founding_bodies, footprint_m2, ground, read_census, read_vitals, Production};

fn scratch(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pyramid-indep-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("scratch dir");
    d
}

/// A world of `width × 20` voxels of 0.25 m: footprint `width × 20 / 16` m².
fn config(dir: &Path, width: u32) -> PathBuf {
    let p = dir.join("world.toml");
    std::fs::write(&p, format!("[world]\nwidth = {width}\ndepth = 20\nvoxel_m = 0.25\n")).unwrap();
    p
}

fn load(cfg: &Path, sets: &[String]) -> Params {
    cubarium_webmodel::fauna::config::load(cfg, sets).expect("the config loads")
}

/// The leaf shares of the two mouth bands the tool uses by default; the leaf built does not
/// depend on them.
const BAND: (f64, f64) = (33.10 / 51.44, 13.19 / 51.44);

/// `x` as the tool prints it with `decimals` places, read back.
fn printed(x: f64, decimals: usize) -> f64 {
    format!("{x:.decimals$}").parse().unwrap()
}

/// The census window over `from`..`to` on the world of `cfg`.
fn window(c: &Path, cfg: &Path, from: Option<f64>, to: Option<f64>) -> Production {
    read_census(c, from, to, &load(cfg, &[]), BAND).expect("the census reads")
}

/// The leaf built an hour, kg, as the census measured it.
fn leaf_built(c: &Production) -> f64 {
    printed(c.leaf_per_s * 3600.0, 0)
}

/// The leaf built an hour rescaled to the ground the tool draws for (`land=` or the world's
/// own).
fn leaf_here(c: &Production, cfg: &Path, land: Option<f64>) -> f64 {
    let g = ground(Some(c), land, footprint_m2(&load(cfg, &[])));
    printed(c.leaf_per_s * 3600.0 * g.scale, 0)
}

/// **A census of ten rows, minutes 0 to 90.** Cumulative leaf built `m²/10` kg at minute `m`
/// (0, 10, 40, 90, 160, …, 810); standing caps `m²/100` kg (0, 1, 4, 9, …, 81); support faces
/// 400 of 0.25 m (25 m² of land) on a floor of `floor_m2`. Everything else zero. The last
/// column is a JSON blob with commas, as the census writes its water ledger.
fn census(dir: &Path, floor_m2: f64) -> PathBuf {
    let stands = [Species::Bloomcrown, Species::Lanternberry, Species::Vaulttree];
    let mut cols: Vec<String> = [
        "sim_min", "voxel_m", "support_sites", "floor_area_m2", "leaf_produced", "glowcap_caps_kg", "fixed_in", "leaf_eaten",
        "larva_leaf_eaten", "standing_foliage", "fruit_set_floor", "fruit_set_visited", "bloomcrown_in_flower",
        "lanternberry_in_flower", "vine_faces", "lake_m2",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for s in stands {
        cols.push(format!("{}_fruit_made", s.name()));
        cols.push(format!("{}_fruit_set", s.name()));
    }
    let zeros = cols.len() - 6;
    cols.push("water_ledger_json".into());
    let mut text = cols.join(",") + "\n";
    for k in 0..10 {
        let m = f64::from(k * 10);
        let mut row = vec![m.to_string(), "0.25".into(), "400".into(), floor_m2.to_string(), (m * m / 10.0).to_string(), (m * m / 100.0).to_string()];
        row.extend(std::iter::repeat_n("0".to_string(), zeros));
        text += &row.join(",");
        text += &format!(",{{\"sky\":{k},\"leaf_produced\":99999,\"core\":[1,2,3]}}\n");
    }
    let p = dir.join("census.csv");
    std::fs::write(&p, text).unwrap();
    p
}

/// **The window reader takes the rows at `from` and `to`**: minutes 10 to 30 built
/// `90 − 10 = 80` kg of leaf in 20 minutes, 240 kg/h, and the standing caps over the window's
/// rows (10, 20, 30) average `(1 + 4 + 9) / 3 = 4.67` kg. Without `from`/`to` the window is
/// the file's last hour, minutes 30 to 90: `(810 − 90)` kg in an hour, 720 kg/h, caps
/// `(9 + 16 + 25 + 36 + 49 + 64 + 81) / 7 = 40` kg. The JSON in the last column, commas and
/// a key named like a column included, changes nothing. Same world size: no rescaling.
#[test]
fn the_census_window_reads_the_rows_from_and_to_and_ignores_the_json_column() {
    let dir = scratch("window");
    let cfg = config(&dir, 40); // footprint 50 m², the census floor: the same world
    let c = census(&dir, 50.0);
    let windowed = window(&c, &cfg, Some(10.0), Some(30.0));
    assert_eq!(windowed.window_label(), "minutes 10-30", "{windowed:?}");
    assert_eq!(leaf_built(&windowed), 240.0, "{windowed:?}");
    assert_eq!(leaf_here(&windowed, &cfg, None), 240.0, "no rescale on the same world");
    assert_eq!(printed(windowed.caps_standing_kg, 1), 4.7, "mean of the window's rows");
    let last_hour = window(&c, &cfg, None, None);
    assert_eq!(last_hour.window_label(), "minutes 30-90", "{last_hour:?}");
    assert_eq!(leaf_built(&last_hour), 720.0, "{last_hour:?}");
    assert_eq!(printed(last_hour.caps_standing_kg, 1), 40.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Production rescales linearly with ground area.** The census world has 25 m² of land.
/// Given `land=50` the window's 240 kg/h of leaf is 480 kg/h on this ground, at `land=75`
/// 720. Without `land=`, a world of twice the census floor (100 m² against 50) has twice its
/// land, 50 m², and again 480 kg/h.
#[test]
fn production_rescales_linearly_with_ground_area() {
    let dir = scratch("rescale");
    let c = census(&dir, 50.0);
    let same = config(&dir, 40);
    for (land, want) in [(50.0, 480.0), (75.0, 720.0), (25.0, 240.0)] {
        let w = window(&c, &same, Some(10.0), Some(30.0));
        assert_eq!(leaf_built(&w), 240.0, "the census's own figure");
        assert_eq!(leaf_here(&w, &same, Some(land)), want, "land={land}: {w:?}");
    }
    let wide_dir = dir.join("wide");
    std::fs::create_dir_all(&wide_dir).unwrap();
    let wide = config(&wide_dir, 80); // footprint 100 m²
    let w = window(&c, &wide, Some(10.0), Some(30.0));
    let g = ground(Some(&w), None, footprint_m2(&load(&wide, &[])));
    assert_eq!(printed(g.land_m2, 0), 50.0, "{g:?}");
    assert_eq!(leaf_here(&w, &wide, None), 480.0, "{w:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Several vitals files pool by body-time.** File A: 3 kg spent over 100 body-seconds at
/// half size, 50 of them awake; file B: 9 kg over 200 body-seconds at full size, all awake;
/// a row before `vitals_from` with a huge spend is left out. Pooled: `12 / (50 + 200) =
/// 0.048` kg per adult-equivalent body-second, awake `250 / 300 = 0.83`. (A mean of the two
/// files' rates would be 0.0525.) The tool prints it a year: `0.048 × year seconds`.
#[test]
fn vitals_files_pool_by_body_time() {
    let dir = scratch("vitals");
    let cfg = config(&dir, 40);
    let name = Founder::Browser.name();
    let head = "minute,lineage,upkeep_organic,motor_organic,body_s,size_mean,awake_body_s\n";
    let a = dir.join("a.csv");
    let b = dir.join("b.csv");
    std::fs::write(&a, format!("{head}2,{name},1000,1000,1,1,0\n10,{name},2,1,100,0.5,50\n")).unwrap();
    std::fs::write(&b, format!("{head}20,{name},6,3,200,1,200\n")).unwrap();
    let vitals = read_vitals(&[&a, &b], 5.0).expect("the vitals read");
    let year_s = load(&cfg, &[]).world.ecology_clocks().bio_year_s;
    // Present in the pooled table is what the tool marks as measured ("m").
    let v = vitals.get(name).unwrap_or_else(|| panic!("no measured rate for {name}: {vitals:?}"));
    let spend = printed(v.spend_per_body_s * year_s, 3);
    assert!((spend - 0.048 * year_s).abs() <= 6e-4, "measured spend {spend} against {} ({v:?})", 0.048 * year_s);
    assert_eq!(format!("{:.2}", v.awake), "0.83", "pooled awake share, measured: {v:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// **Founding counts scale with land as the founding does.** Reference land 100 m². At 250 m²
/// (×2.5): 3 frondgrazers → 7.5 → 8, one litter-eater → 2.5 → 3, none stays none, and the
/// loftstrider family, founded per world, keeps its 2. At 20 m² (×0.2): 3 → 0.6 → 1, 1 → 0.2
/// → at least 1, 12 seedporters → 2.4 → 2, the loftstriders still 2. Each also matches
/// `habitat::scaled_founder_counts` on the same parameters.
#[test]
fn founding_counts_scale_with_land_as_the_founding_does() {
    let dir = scratch("founding");
    let cfg = config(&dir, 40);
    let set = |f: Founder, n: usize| format!("fauna.founders.{}.founding_count={n}", f.name());
    let counts =
        [(Founder::Browser, 3usize), (Founder::Blind, 1), (Founder::Capgnawer, 0), (Founder::Loftstrider, 2), (Founder::Seedporter, 12)];
    let mut sets: Vec<String> = counts.iter().map(|&(f, n)| set(f, n)).collect();
    sets.push("fauna.founding.reference_land_m2=100".into());
    let params = load(&cfg, &sets);
    assert!(params.fauna.founder(Founder::Loftstrider).founding_per_world, "fixture: the loftstrider is founded per world");
    for (land, scale, want) in [(250.0, 2.5, [8usize, 3, 0, 2, 30]), (20.0, 0.2, [1, 1, 0, 2, 2])] {
        let g = ground(None, Some(land), footprint_m2(&params));
        let scaled = cubarium_voxel_sim::habitat::scaled_founder_counts(&params.fauna, params.fauna.founder_counts(), scale);
        for (k, &(f, _)) in counts.iter().enumerate() {
            let (found, note) = founding_bodies(&params, f, g.land_m2);
            assert_eq!(printed(found, 0), want[k] as f64, "{f:?} at land {land}: {found} ({note})");
            assert_eq!(scaled[f.index()], want[k], "{f:?}: the founding's own scaling");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
