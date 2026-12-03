//! **ARRIVAL-TESTS (independent pass): the pyramid tool's readers** (`examples/pyramid.rs`).
//! The census window reader, the pooled vitals, the founding counts against land and the
//! rescaling of production to another ground are written inside the tool, so they are
//! checked at its process boundary: the built example is run on small hand-made files and
//! its printed figures are compared with hand-worked values. The pure arithmetic
//! (`cubarium_voxel_sim::pyramid`) has its own hand tests beside it.
//!
//! The binary is the one `cargo test` / `cargo nextest` builds beside this test
//! (`<target>/<profile>/examples/pyramid`). Files go under `CARGO_TARGET_TMPDIR`.

use std::path::{Path, PathBuf};
use std::process::Command;

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_flora::Species;
use cubarium_webmodel::lint::display_founder;

fn tool() -> PathBuf {
    let exe = std::env::current_exe().expect("the test's own path");
    let profile_dir = exe.parent().and_then(Path::parent).expect("<target>/<profile>/deps/<test>");
    let bin = profile_dir.join("examples").join("pyramid");
    assert!(bin.is_file(), "{} is not built: cargo build -p cubarium-webmodel --example pyramid", bin.display());
    bin
}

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

fn run(args: &[String]) -> String {
    let out = Command::new(tool()).args(args).output().expect("the tool runs");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "pyramid {args:?} failed: {}\n{text}", String::from_utf8_lossy(&out.stderr));
    text
}

/// The number that follows `key` in `text` (first occurrence), up to a space, comma or bracket.
fn after(text: &str, key: &str) -> f64 {
    let rest = &text[text.find(key).unwrap_or_else(|| panic!("no {key:?} in:\n{text}")) + key.len()..];
    let n: String = rest.trim_start().chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
    n.parse().unwrap_or_else(|_| panic!("no number after {key:?}: {rest:.40}"))
}

/// The leaf built an hour rescaled to this ground: the second figure of "(this ground: FIXED
/// and LEAF kg/h)".
fn leaf_here(text: &str) -> f64 {
    let at = text.find("this ground:").unwrap_or_else(|| panic!("no rescaled line:\n{text}"));
    after(&text[at..], " and ")
}

/// Section 2's row for `f`: the columns after the name.
fn row(text: &str, f: Founder) -> Vec<String> {
    let name = display_founder(f);
    let line = text
        .lines()
        .find(|l| l.trim_start().strip_prefix(name).is_some_and(|r| r.starts_with(' ')) && l.contains('('))
        .unwrap_or_else(|| panic!("no row for {name}:\n{text}"));
    line.trim_start()[name.len()..].split_whitespace().map(str::to_string).collect()
}

const FOUND: usize = 14;
const SPEND_MEASURED: usize = 4;
const AWAKE: usize = 2;

/// **A census of ten rows, minutes 0 to 90.** Cumulative leaf built `m²/10` kg at minute `m`
/// (0, 10, 40, 90, 160, …, 810); standing caps `m²/100` kg (0, 1, 4, 9, …, 81); support faces
/// 400 of 0.25 m (25 m² of land) on a floor of `floor_m2`. Everything else zero. The last
/// column is a JSON blob with commas, as the census writes its water ledger.
fn census(dir: &Path, floor_m2: f64) -> PathBuf {
    let stands = [Species::Bloomcrown, Species::Lanternberry, Species::Vaulttree];
    let mut cols: Vec<String> = [
        "sim_min", "voxel_m", "support_sites", "floor_area_m2", "leaf_produced", "gc_foliage", "fixed_in", "leaf_eaten",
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
    let base = vec![format!("config={}", cfg.display()), format!("census={}", c.display())];
    let windowed = run(&[base.clone(), vec!["from=10".into(), "to=30".into()]].concat());
    assert!(windowed.contains("minutes 10-30"), "{windowed}");
    assert_eq!(after(&windowed, "leaf built"), 240.0, "{windowed}");
    assert_eq!(leaf_here(&windowed), 240.0, "no rescale on the same world");
    assert_eq!(after(&windowed, "census standing caps"), 4.7, "mean of the window's rows");
    let last_hour = run(&base);
    assert!(last_hour.contains("minutes 30-90"), "{last_hour}");
    assert_eq!(after(&last_hour, "leaf built"), 720.0, "{last_hour}");
    assert_eq!(after(&last_hour, "census standing caps"), 40.0);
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
    let window = |cfg: &Path, extra: &[&str]| {
        let mut a = vec![format!("config={}", cfg.display()), format!("census={}", c.display()), "from=10".into(), "to=30".into()];
        a.extend(extra.iter().map(|s| s.to_string()));
        run(&a)
    };
    let same = config(&dir, 40);
    for (land, want) in [("land=50", 480.0), ("land=75", 720.0), ("land=25", 240.0)] {
        let out = window(&same, &[land]);
        assert_eq!(after(&out, "leaf built"), 240.0, "the census's own figure");
        assert_eq!(leaf_here(&out), want, "{land}: {out}");
    }
    let wide_dir = dir.join("wide");
    std::fs::create_dir_all(&wide_dir).unwrap();
    let wide = config(&wide_dir, 80); // footprint 100 m²
    let out = window(&wide, &[]);
    assert_eq!(after(&out, "Ground:"), 50.0, "{out}");
    assert_eq!(leaf_here(&out), 480.0, "{out}");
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
    let out = run(&[
        format!("config={}", cfg.display()),
        format!("vitals={}", a.display()),
        format!("vitals={}", b.display()),
        "vitals_from=5".into(),
    ]);
    let year_s = cubarium_webmodel::fauna::config::load(&cfg, &[]).unwrap().world.ecology_clocks().bio_year_s;
    let r = row(&out, Founder::Browser);
    let spend: f64 = r[SPEND_MEASURED].parse().unwrap_or_else(|_| panic!("{r:?}"));
    assert!((spend - 0.048 * year_s).abs() <= 6e-4, "measured spend {spend} against {} ({r:?})", 0.048 * year_s);
    assert_eq!(r[AWAKE], "0.83m", "pooled awake share, measured: {r:?}");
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
    let set = |f: Founder, n: usize| format!("set=fauna.founders.{}.founding_count={n}", f.name());
    let counts =
        [(Founder::Browser, 3usize), (Founder::Blind, 1), (Founder::Capgnawer, 0), (Founder::Loftstrider, 2), (Founder::Seedporter, 12)];
    let mut sets: Vec<String> = counts.iter().map(|&(f, n)| set(f, n)).collect();
    sets.push("set=fauna.founding.reference_land_m2=100".into());
    let params = cubarium_webmodel::fauna::config::load(&cfg, &sets.iter().map(|s| s[4..].to_string()).collect::<Vec<_>>()).unwrap();
    assert!(params.fauna.founder(Founder::Loftstrider).founding_per_world, "fixture: the loftstrider is founded per world");
    for (land, scale, want) in [(250.0, 2.5, [8usize, 3, 0, 2, 30]), (20.0, 0.2, [1, 1, 0, 2, 2])] {
        let mut args = vec![format!("config={}", cfg.display()), format!("land={land}")];
        args.extend(sets.iter().cloned());
        let out = run(&args);
        let scaled = cubarium_voxel_sim::habitat::scaled_founder_counts(&params.fauna, params.fauna.founder_counts(), scale);
        for (k, &(f, _)) in counts.iter().enumerate() {
            let found: f64 = row(&out, f)[FOUND].parse().unwrap();
            assert_eq!(found, want[k] as f64, "{f:?} at land {land}: {:?}", row(&out, f));
            assert_eq!(scaled[f.index()], want[k], "{f:?}: the founding's own scaling");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
