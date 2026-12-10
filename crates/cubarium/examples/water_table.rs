//! **WATER-TABLE** (2026-12-08): how deep below the ground the water table lies across a saved
//! world, and how far it falls through the next dry season. Measurement tooling, never gameplay.
//!
//! ```text
//! cargo run --release -p cubarium --example water_table -- load=SAVE_DIR out=DIR
//!     [run=0|1] [threads=8] [sample_game_min=15] [extra_days=1] [max_days=16]
//! ```
//!
//! The save is read as the app's Load reads it (`prepare_loaded`) into a `Sim` built as the
//! session installs one (`create::ready_sim`, play speed 1, the exec's water fidelity), the same
//! path as `world5_run`. The water backend is the world's (`world.water_backend`, GPU by
//! default, which opens only where `CUBARIUM_GPU` names a card under an agent or labd).
//!
//! **The table**: the aquifer is one number (`World::aquifer_m3`); its head is
//! `Config::aquifer_head_m`, flat world-wide (`cubarium_voxel::water::water_table`).
//!
//! **The ground surface** of a column: the top face of its topmost natural solid cell (bedrock,
//! rock or soil; built walls, doors and dirt piles are skipped as not ground). **Standing water**
//! on it: `VoxelView::standing_depth_m` over that cell; a column with at least 5 cm of it is a
//! water column (a lake or stream), not land. Depth to water = ground - head.
//!
//! Writes into `out`: `start.png` and `start.json` (the bands at the save's tick); with `run=1`
//! `table.csv` (a row every `sample_game_min` game minutes), `deepest.png` and `deepest.json`
//! (the bands at the run's lowest head), and `run-summary.md`. The run ends one dry season's end
//! plus `extra_days` world days after it starts, or at `max_days` world days.
//!
//! `fauna=empty` loads the save's world and plants with no animals (a save whose fauna schema
//! this build does not read); the run log says so.
//!
//! `world=FILE` in place of `load=` reads only the world layer (`World::load`) and writes `start.*`.
//!
//! `outlines=0.3,0.6,1.0` (LAKE-OUTLINES) writes `outlines.png` and `outlines.json` instead: where
//! the lake's shore would stand if its surface fell by each drop, geometry only (see the mode's
//! comment below). With `load=` it reads the save's world and plants (no animals, nothing stepped);
//! if the plants cannot be read, or with `world=`, it goes on without the plant counts.

use std::collections::BinaryHeap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use cubarium_observatory::query;
use cubarium_session::{SimParams, create, prepare_loaded};
use cubarium_voxel::{DT, Material, TICK_HZ, Topology, World};
use cubarium_voxel_fauna::{Fauna, Founder};
use cubarium_voxel_flora::{Flora, Species};
use cubarium_voxel_sim::Sim;
use cubarium_voxel_sim::found::LayerConfig;
use serde_json::json;

const STANDING_M: f32 = 0.05;
/// Near-water radii (m): the brief's ~20 m, and 5 m (on a 64 m map every land column is within 20 m).
const NEAR_WATER_M: f64 = 20.0;
const NEAR_SHORE_M: f64 = 5.0;
const WELLS_M: [f64; 4] = [0.5, 1.0, 2.0, 3.0];

fn arg<'a>(args: &'a [String], k: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix(k))
}
fn num<T: std::str::FromStr>(args: &[String], k: &str, default: T) -> T {
    arg(args, k).map_or(default, |s| s.parse().unwrap_or_else(|_| panic!("bad {k}{s}")))
}

fn load(dir: &Path, threads: usize, empty_fauna: bool) -> Sim {
    let exec = SimParams { threads, ..SimParams::default() };
    let (world, flora, fauna) = if empty_fauna {
        load_without_fauna(&exec, dir)
    } else {
        let p = prepare_loaded(&exec, dir).unwrap_or_else(|e| panic!("load {}: {e}", dir.display()));
        (p.world, p.flora, p.fauna)
    };
    let mut sim = create::ready_sim(world, flora, fauna, exec.sim_config());
    sim.flora_mut().apply_play_speed(1.0);
    create::set_water_every(&mut sim, exec.water_every);
    sim
}

/// `fauna=empty`: the save's own world and plant layers, read as `store::load_save` reads them,
/// and an empty animal layer in place of the saved one (a save whose fauna schema this build no
/// longer reads). Installed through `create::populate` as `prepare_loaded` installs a save.
/// Animals' drinking is negligible against the aquifer, so the table's course is the world's.
fn load_without_fauna(exec: &SimParams, dir: &Path) -> (World, Flora, Fauna) {
    let (tick, _) = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let p = e.ok()?.path();
            Some((cubarium_session::store::parse_voxel_tick(p.file_name()?.to_str()?)?, p))
        })
        .max_by_key(|(t, _)| *t)
        .expect("no world-N.voxel in the save");
    let (flora_file, _) = cubarium_session::store::layer_files(dir, tick);
    let world_file = dir.join(format!("world-{tick}.voxel"));
    let read = |p: &Path| {
        let b = std::fs::read(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
        cubarium_voxel::savefile::decompress(&b).expect("decompress").into_owned()
    };
    let world = World::load(&read(&world_file)).expect("World::load");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read(&flora_file), &world).expect("flora decode");
    let p = exec.resolve_sets(&[]).expect("params");
    let (_, fauna) = LayerConfig::new(&p, world.config().voxel_m).layers();
    let recipes = cubarium_session::founders::founder_recipes(&[], &[]).expect("recipes");
    let how = create::Populate { recipes: &recipes, introductions: &[], empty: true, founder_counts: [0; Founder::COUNT], no_egg_bank: false };
    let out = create::populate(world, true, Some(create::StartLayers::Restored(flora, fauna)), &p, &how).expect("populate");
    println!("LOAD fauna=empty: world tick {tick} and its plants from the save, no animals (their drinking is negligible against the aquifer)");
    out
}

/// Per column (index `z * width + x`): ground top face (m; NaN with no natural solid), standing
/// water depth (m), and the material of the cell at the table's top saturated row.
struct Cols {
    w: usize,
    d: usize,
    ground: Vec<f32>,
    standing: Vec<f32>,
    at_table: Vec<Material>,
}

fn natural(m: Material) -> bool {
    matches!(m, Material::Bedrock | Material::Rock | Material::Soil)
}

fn read_cols(world: &World, head_m: f64) -> Cols {
    let c = world.config();
    let v = world.view();
    let (w, d, h) = (c.width as usize, c.depth as usize, c.height);
    let vm = c.voxel_m;
    // The top saturated row: the highest y whose centre is at or below the head.
    let table_row = ((head_m / vm) - 0.5).floor();
    let mut cols = Cols { w, d, ground: vec![f32::NAN; w * d], standing: vec![0.0; w * d], at_table: vec![Material::Air; w * d] };
    for z in 0..d as u32 {
        for x in 0..w as u32 {
            let i = z as usize * w + x as usize;
            let top = (0..h).rev().find(|&y| natural(v.material_at(x as i64, y, z)));
            if let Some(y) = top {
                cols.ground[i] = ((y + 1) as f64 * vm) as f32;
                cols.standing[i] = v.standing_depth_m(x as i64, y, z) as f32;
            }
            if table_row >= 0.0 && (table_row as u32) < h {
                cols.at_table[i] = v.material_at(x as i64, table_row as u32, z);
            }
        }
    }
    cols
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Band {
    Lake,
    AtSurface,
    Lt05,
    To1,
    To2,
    To4,
    Over4,
    NoGround,
}
const BANDS: [Band; 6] = [Band::AtSurface, Band::Lt05, Band::To1, Band::To2, Band::To4, Band::Over4];

impl Band {
    fn of(ground: f32, standing: f32, head: f64) -> Band {
        if ground.is_nan() {
            return Band::NoGround;
        }
        if standing >= STANDING_M {
            return Band::Lake;
        }
        let d = ground as f64 - head;
        if d <= 0.0 {
            Band::AtSurface
        } else if d < 0.5 {
            Band::Lt05
        } else if d < 1.0 {
            Band::To1
        } else if d < 2.0 {
            Band::To2
        } else if d < 4.0 {
            Band::To4
        } else {
            Band::Over4
        }
    }
    fn label(self) -> &'static str {
        match self {
            Band::Lake => "standing water (lake, stream)",
            Band::AtSurface => "table at or above the ground",
            Band::Lt05 => "under 0.5 m",
            Band::To1 => "0.5 - 1 m",
            Band::To2 => "1 - 2 m",
            Band::To4 => "2 - 4 m",
            Band::Over4 => "over 4 m",
            Band::NoGround => "no ground",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Band::Lake => "standing_water",
            Band::AtSurface => "at_or_above_surface",
            Band::Lt05 => "lt_0.5m",
            Band::To1 => "0.5_1m",
            Band::To2 => "1_2m",
            Band::To4 => "2_4m",
            Band::Over4 => "gt_4m",
            Band::NoGround => "no_ground",
        }
    }
    fn color(self) -> [u8; 3] {
        match self {
            Band::Lake => [30, 90, 200],
            Band::AtSurface => [70, 200, 235],
            Band::Lt05 => [90, 205, 130],
            Band::To1 => [190, 225, 90],
            Band::To2 => [250, 200, 70],
            Band::To4 => [240, 125, 55],
            Band::Over4 => [175, 45, 75],
            Band::NoGround => [0, 0, 0],
        }
    }
}

/// Octile distance (m) from every column to the nearest water column; x wraps, z on a torus.
fn water_distance(cols: &Cols, vm: f64, torus: bool) -> Vec<f64> {
    let (w, d) = (cols.w, cols.d);
    let mut dist = vec![f64::INFINITY; w * d];
    #[derive(PartialEq)]
    struct N(f64, usize);
    impl Eq for N {}
    impl PartialOrd for N {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for N {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            o.0.total_cmp(&self.0)
        }
    }
    let mut heap = BinaryHeap::new();
    for i in 0..w * d {
        if !cols.ground[i].is_nan() && cols.standing[i] >= STANDING_M {
            dist[i] = 0.0;
            heap.push(N(0.0, i));
        }
    }
    let cap = NEAR_WATER_M * 2.0;
    while let Some(N(dd, i)) = heap.pop() {
        if dd > dist[i] || dd > cap {
            continue;
        }
        let (x, z) = ((i % w) as i64, (i / w) as i64);
        for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (-1, 1), (1, -1), (1, 1)] {
            let nx = (x + dx).rem_euclid(w as i64);
            let mut nz = z + dz;
            if torus {
                nz = nz.rem_euclid(d as i64);
            } else if nz < 0 || nz >= d as i64 {
                continue;
            }
            let j = nz as usize * w + nx as usize;
            let step = if dx != 0 && dz != 0 { std::f64::consts::SQRT_2 } else { 1.0 } * vm;
            if dd + step < dist[j] {
                dist[j] = dd + step;
                heap.push(N(dd + step, j));
            }
        }
    }
    dist
}

/// Band fractions over land columns, all and near water; counts of the table's material.
fn stats(cols: &Cols, head: f64, near: &[f64]) -> serde_json::Value {
    let n = cols.w * cols.d;
    let mut all = [0usize; 6];
    let mut nearc = [0usize; 6];
    let mut shorec = [0usize; 6];
    let mut land_shore = 0usize;
    let (mut land, mut land_near, mut lake, mut none) = (0usize, 0usize, 0usize, 0usize);
    let (mut in_soil, mut in_rock, mut in_bed, mut in_other) = (0usize, 0usize, 0usize, 0usize);
    for i in 0..n {
        let b = Band::of(cols.ground[i], cols.standing[i], head);
        match b {
            Band::Lake => lake += 1,
            Band::NoGround => none += 1,
            _ => {
                let k = BANDS.iter().position(|&x| x == b).unwrap();
                all[k] += 1;
                land += 1;
                if near[i] <= NEAR_WATER_M {
                    nearc[k] += 1;
                    land_near += 1;
                }
                if near[i] <= NEAR_SHORE_M {
                    shorec[k] += 1;
                    land_shore += 1;
                }
                if b != Band::AtSurface {
                    match cols.at_table[i] {
                        Material::Soil => in_soil += 1,
                        Material::Rock => in_rock += 1,
                        Material::Bedrock => in_bed += 1,
                        _ => in_other += 1,
                    }
                }
            }
        }
    }
    let frac = |c: &[usize; 6], of: usize| -> serde_json::Map<String, serde_json::Value> {
        BANDS.iter().zip(c).map(|(b, &k)| (b.key().to_string(), json!(k as f64 / of.max(1) as f64))).collect()
    };
    let wells: serde_json::Map<String, serde_json::Value> = WELLS_M
        .iter()
        .map(|&m| {
            let reach = (0..n)
                .filter(|&i| {
                    let b = Band::of(cols.ground[i], cols.standing[i], head);
                    !matches!(b, Band::Lake | Band::NoGround) && (cols.ground[i] as f64 - head) <= m
                })
                .count();
            (format!("{m}"), json!(reach as f64 / land.max(1) as f64))
        })
        .collect();
    let depths: Vec<f64> = (0..n)
        .filter(|&i| !matches!(Band::of(cols.ground[i], cols.standing[i], head), Band::Lake | Band::NoGround))
        .map(|i| cols.ground[i] as f64 - head)
        .collect();
    let mut sorted = depths.clone();
    sorted.sort_by(f64::total_cmp);
    let pct = |p: f64| sorted.get(((sorted.len() as f64 - 1.0) * p).round() as usize).copied().unwrap_or(f64::NAN);
    json!({
        "columns": n, "land_columns": land, "water_columns": lake, "no_ground_columns": none,
        "land_within_20m_of_water": land_near,
        "bands_land": frac(&all, land),
        "bands_land_within_20m_of_water": frac(&nearc, land_near),
        "land_within_5m_of_water": land_shore,
        "bands_land_within_5m_of_water": frac(&shorec, land_shore),
        "well_reaches_water_fraction_of_land": wells,
        "depth_to_water_m_percentiles_land": {"p10": pct(0.1), "p25": pct(0.25), "p50": pct(0.5), "p75": pct(0.75), "p90": pct(0.9), "min": pct(0.0), "max": pct(1.0)},
        "table_cell_material_dry_land": {"soil": in_soil, "rock": in_rock, "bedrock": in_bed, "other": in_other},
    })
}

// ---- image ----
struct Img {
    w: u32,
    h: u32,
    px: Vec<u8>,
}
impl Img {
    fn new(w: u32, h: u32, bg: [u8; 3]) -> Img {
        Img { w, h, px: bg.iter().copied().cycle().take((w * h * 3) as usize).collect() }
    }
    fn rect(&mut self, x: u32, y: u32, w: u32, h: u32, c: [u8; 3]) {
        for yy in y..(y + h).min(self.h) {
            for xx in x..(x + w).min(self.w) {
                let i = ((yy * self.w + xx) * 3) as usize;
                self.px[i..i + 3].copy_from_slice(&c);
            }
        }
    }
    fn text(&mut self, mut x: u32, y: u32, s: &str, scale: u32, c: [u8; 3]) {
        for ch in s.chars() {
            for (row, bits) in glyph(ch.to_ascii_uppercase()).into_iter().enumerate() {
                for col in 0..5 {
                    if bits & (1 << (4 - col)) != 0 {
                        self.rect(x + col * scale, y + row as u32 * scale, scale, scale, c);
                    }
                }
            }
            x += 6 * scale;
        }
    }
    fn save(&self, p: &Path) {
        let f = std::io::BufWriter::new(std::fs::File::create(p).expect("png"));
        let mut e = png::Encoder::new(f, self.w, self.h);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&self.px).unwrap();
    }
}

fn render(cols: &Cols, head: f64, vm: f64, title: &str, sub: &str, st: &serde_json::Value, path: &Path) {
    const S: u32 = 2;
    const M: u32 = 60;
    let bg = [24, 18, 58];
    let ink = [235, 232, 250];
    let (w, d) = (cols.w as u32, cols.d as u32);
    let top = 150;
    let legend_w = 900;
    let mut im = Img::new(M + w * S + M + legend_w, top + d * S + 200, bg);
    im.text(M, 30, title, 5, ink);
    im.text(M, 85, sub, 3, [190, 185, 225]);
    for z in 0..d {
        for x in 0..w {
            let i = (z * w + x) as usize;
            let b = Band::of(cols.ground[i], cols.standing[i], head);
            let mut c = b.color();
            // Light hillshade from the ground's slope, so the land's shape reads.
            if !cols.ground[i].is_nan() {
                let xl = (z * w + (x + w - 1) % w) as usize;
                let zu = (z.saturating_sub(1) * w + x) as usize;
                let gx = cols.ground[i] - cols.ground[xl];
                let gz = cols.ground[i] - cols.ground[zu];
                let s = (1.0 + 2.0 * (gx + gz) as f64).clamp(0.75, 1.2);
                c = c.map(|v| (v as f64 * s).clamp(0.0, 255.0) as u8);
            }
            im.rect(M + x * S, top + z * S, S, S, c);
        }
    }
    // Scale bar: 10 m.
    let bar_m = 10.0;
    let bar_px = (bar_m / vm) as u32 * S;
    let by = top + d * S + 40;
    im.rect(M, by, bar_px, 14, ink);
    im.rect(M, by - 10, 4, 34, ink);
    im.rect(M + bar_px - 4, by - 10, 4, 34, ink);
    im.text(M + bar_px + 20, by - 6, &format!("{bar_m} M   (MAP {:.0} X {:.0} M)", w as f64 * vm, d as f64 * vm), 4, ink);
    // Legend.
    let lx = M + w * S + M;
    im.text(lx, top, "DEPTH FROM GROUND TO WATER TABLE", 3, ink);
    let bands = &st["bands_land"];
    let near = &st["bands_land_within_5m_of_water"];
    im.text(lx + 560, top + 40, "ALL LAND  LAND <5M FROM WATER", 2, [190, 185, 225]);
    let mut y = top + 70;
    for b in [Band::Lake, Band::AtSurface, Band::Lt05, Band::To1, Band::To2, Band::To4, Band::Over4] {
        im.rect(lx, y, 60, 44, b.color());
        im.text(lx + 80, y + 8, b.label(), 3, ink);
        if b != Band::Lake {
            let f = bands[b.key()].as_f64().unwrap_or(0.0) * 100.0;
            let g = near[b.key()].as_f64().unwrap_or(0.0) * 100.0;
            im.text(lx + 560, y + 8, &format!("{f:5.1}% {g:5.1}%"), 3, ink);
        }
        y += 64;
    }
    y += 30;
    im.text(lx, y, &format!("TABLE (HEAD) {head:.3} M ABOVE Y=0"), 3, ink);
    im.text(lx, y + 36, &format!("= {:.2} CELLS OF {vm} M", head / vm), 3, ink);
    im.text(lx, y + 90, "A WELL DUG N M REACHES WATER ON", 3, ink);
    let mut yy = y + 126;
    for m in WELLS_M {
        let f = st["well_reaches_water_fraction_of_land"][format!("{m}")].as_f64().unwrap_or(0.0) * 100.0;
        im.text(lx, yy, &format!("  {m} M: {f:5.1}% OF LAND"), 3, ink);
        yy += 36;
    }
    im.text(lx, yy + 30, "GROUND: TOP OF TOP SOIL/ROCK CELL", 2, [190, 185, 225]);
    im.text(lx, yy + 54, "WATER: STANDING >= 5 CM ON IT", 2, [190, 185, 225]);
    im.save(path);
}

fn glyph(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 15],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        ',' => [0, 0, 0, 0, 4, 4, 8],
        ':' => [0, 12, 12, 0, 12, 12, 0],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '/' => [1, 2, 2, 4, 8, 8, 16],
        '(' => [2, 4, 8, 8, 8, 4, 2],
        ')' => [8, 4, 2, 2, 2, 4, 8],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        '<' => [1, 2, 4, 8, 4, 2, 1],
        '>' => [16, 8, 4, 2, 4, 8, 16],
        '=' => [0, 0, 31, 0, 31, 0, 0],
        '%' => [17, 2, 4, 4, 8, 16, 17],
        ' ' => [0; 7],
        _ => [14, 17, 1, 2, 4, 0, 4],
    }
}

fn season(world: &World) -> (String, u64, f64, f64, f64) {
    let c = world.config();
    let level = c.climate.dry_season_level(&c.day, c.seed, world.tick());
    match query::clock(world).season {
        Some(s) => (s.state, s.cycle, s.days_in, s.days_long, level),
        None => ("off".into(), 0, 0.0, 0.0, level),
    }
}

fn snapshot(sim: &Sim, out: &Path, tag: &str, title: &str) -> (serde_json::Value, f64) {
    snapshot_world(sim.world(), &format!("{:?}", sim.water_backend().ran), out, tag, title)
}

fn snapshot_world(world: &World, gpu_ran: &str, out: &Path, tag: &str, title: &str) -> (serde_json::Value, f64) {
    let c = world.config();
    let head = c.aquifer_head_m(world.view().aquifer_m3);
    let at = Instant::now();
    let cols = read_cols(world, head);
    let near = water_distance(&cols, c.voxel_m, c.topology == Topology::Torus);
    let st = stats(&cols, head, &near);
    let clock = query::clock(world);
    let (state, cycle, days_in, days_long, level) = season(world);
    let first_dry = c.climate.first_dry_season_day(&c.day, c.seed);
    let v = json!({
        "tag": tag, "tick": world.tick(), "day": clock.day, "time_of_day": clock.time_of_day,
        "world_days_elapsed": world.tick() as f64 * DT / c.day.day_s(), "day_length_s": c.day.day_s(),
        "season": {"state": state, "cycle": cycle, "days_in": days_in, "days_long": days_long, "dry_level": level,
                   "first_dry_season_world_day": first_dry,
                   "dry_every_days": c.climate.dry_season_every_days, "dry_len_days": c.climate.dry_season_len_days},
        "aquifer_m3": world.view().aquifer_m3, "head_m": head, "head_cells": head / c.voxel_m,
        "aquifer_porosity": c.aquifer_porosity, "voxel_m": c.voxel_m,
        "size": [c.width, c.height, c.depth], "topology": format!("{:?}", c.topology),
        "water_backend_config": format!("{:?}", c.water_backend), "gpu_ran_last_tick": gpu_ran,
        "stats": st,
    });
    std::fs::write(out.join(format!("{tag}.json")), serde_json::to_string_pretty(&v).unwrap()).unwrap();
    let sub = format!(
        "TICK {} DAY {} {}  SEASON {} {:.2}/{:.2} D  HEAD {:.3} M",
        world.tick(),
        clock.day,
        clock.time_of_day,
        v["season"]["state"].as_str().unwrap_or("").replace('_', " "),
        days_in,
        days_long,
        head
    );
    render(&cols, head, c.voxel_m, title, &sub, &v["stats"], &out.join(format!("{tag}.png")));
    println!("SNAPSHOT {tag} head={head:.4} m in {:.1}s", at.elapsed().as_secs_f64());
    (v, head)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if arg(&args, "drawdown=").is_some_and(|v| v == "1") {
        drawdown_main(&args);
        return;
    }
    let out = PathBuf::from(arg(&args, "out=").expect("out=DIR"));
    if let Some(list) = arg(&args, "outlines=") {
        let drops: Vec<f64> = list.split(',').map(|s| s.parse().unwrap_or_else(|_| panic!("bad drop {s}"))).collect();
        assert!(!drops.is_empty() && drops.windows(2).all(|p| p[0] < p[1]), "outlines= wants rising drops");
        std::fs::create_dir_all(&out).unwrap();
        if let Some(f) = arg(&args, "world=") {
            let world = World::load(&std::fs::read(f).expect("read world file")).expect("World::load");
            println!("OUTLINES world layer only ({f}): no plant counts");
            outlines(&world, None, &drops, &out, "world layer only");
        } else {
            let save = PathBuf::from(arg(&args, "load=").expect("load=SAVE_DIR or world=FILE"));
            let (world, flora) = load_world_and_plants(&save);
            let source = match &flora {
                Ok(_) => "save world and plants".to_string(),
                Err(e) => {
                    println!("OUTLINES plants could not be read ({e}); going on with the world layer only");
                    format!("save world only; plants unreadable: {e}")
                }
            };
            outlines(&world, flora.as_ref().ok(), &drops, &out, &source);
        }
        return;
    }
    // `world=FILE`: the world layer alone (`World::load` of a save's `world-TICK.voxel`), no
    // flora, fauna or stepping: the table and the bands at the save's tick only.
    if let Some(f) = arg(&args, "world=") {
        std::fs::create_dir_all(&out).unwrap();
        let world = World::load(&std::fs::read(f).expect("read world file")).expect("World::load");
        snapshot_world(&world, "not stepped", &out, "start", "WATER TABLE DEPTH - WORLD 6 KEPT, AT THE SAVE");
        return;
    }
    let save = PathBuf::from(arg(&args, "load=").expect("load=SAVE_DIR"));
    let run = arg(&args, "run=").is_some_and(|v| v == "1");
    let threads: usize = num(&args, "threads=", 8);
    let sample_game_min: f64 = num(&args, "sample_game_min=", 15.0);
    let extra_days: f64 = num(&args, "extra_days=", 1.0);
    let max_days: f64 = num(&args, "max_days=", 16.0);
    std::fs::create_dir_all(&out).unwrap();
    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    cubarium_voxel::water::prepare_pool(threads);
    println!("RUN threads={threads} CUBARIUM_WATER_GPU={:?} CUBARIUM_GPU={:?}", std::env::var("CUBARIUM_WATER_GPU").ok(), std::env::var("CUBARIUM_GPU").ok());
    let at = Instant::now();
    let empty_fauna = arg(&args, "fauna=").is_some_and(|v| v == "empty");
    let mut sim = load(&save, threads, empty_fauna);
    println!("LOAD {} in {:.1}s", save.display(), at.elapsed().as_secs_f64());
    let (start, start_head) = snapshot(&sim, &out, "start", "WATER TABLE DEPTH - WORLD 6 KEPT, AT THE SAVE");
    if !run {
        return;
    }
    let c = sim.world().config().clone();
    let day_s = c.day.day_s();
    let tick_s = 1.0 / f64::from(TICK_HZ);
    let sample = ((sample_game_min / (24.0 * 60.0) * day_s) / tick_s).round().max(1.0) as u64;
    let day_ticks = (day_s / tick_s).round() as u64;
    let start_tick = sim.world().tick();
    let max_tick = start_tick + (max_days * day_ticks as f64) as u64;
    let mut csv = std::io::BufWriter::new(std::fs::File::create(out.join("table.csv")).unwrap());
    writeln!(csv, "tick,world_days,day,time_of_day,season,cycle,days_in,dry_level,in_dry,aquifer_m3,head_m,head_cells,lake_area_m2,lake_surface_mean_m,lake_depth_max_m,gpu_ran,wall_s").unwrap();
    let row = |sim: &Sim, csv: &mut std::io::BufWriter<std::fs::File>, wall: f64| {
        let w = sim.world();
        let k = query::clock(w);
        let (state, cycle, days_in, _, level) = season(w);
        let head = c.aquifer_head_m(w.view().aquifer_m3);
        // The lake (every standing-water column): its area, its mean surface height, its deepest.
        let cols = read_cols(w, head);
        let (mut n, mut surf, mut deep) = (0usize, 0.0f64, 0.0f32);
        for i in 0..cols.w * cols.d {
            if !cols.ground[i].is_nan() && cols.standing[i] >= STANDING_M {
                n += 1;
                surf += (cols.ground[i] + cols.standing[i]) as f64;
                deep = deep.max(cols.standing[i]);
            }
        }
        writeln!(
            csv,
            "{},{:.4},{},{},{},{},{:.4},{:.4},{},{:.3},{:.5},{:.3},{:.2},{:.4},{:.3},{:?},{:.0}",
            w.tick(),
            w.tick() as f64 * DT / day_s,
            k.day,
            k.time_of_day,
            state,
            cycle,
            days_in,
            level,
            w.in_dry_season() as u8,
            w.view().aquifer_m3,
            head,
            head / c.voxel_m,
            n as f64 * c.voxel_m * c.voxel_m,
            if n > 0 { surf / n as f64 } else { f64::NAN },
            deep,
            sim.water_backend().ran,
            wall
        )
        .unwrap();
        csv.flush().unwrap();
        head
    };
    row(&sim, &mut csv, 0.0);
    let began = Instant::now();
    let (mut saw_dry, mut end_at) = (sim.world().in_dry_season(), None::<u64>);
    let mut min_head = start_head;
    let mut deepest: Option<(serde_json::Value, f64)> = None;
    let mut snap_head = f64::INFINITY;
    let mut dry_spans: Vec<(u64, u64)> = Vec::new();
    let mut dry_from = saw_dry.then_some(start_tick);
    let (mut next_sample, mut samples) = (start_tick + sample, 0u64);
    let tick_before = sim.world().tick();
    sim.step();
    println!("STEP advances {} ticks; a sample every {sample} ticks", sim.world().tick() - tick_before);
    while sim.world().tick() < max_tick && end_at.is_none_or(|e| sim.world().tick() < e) {
        sim.step();
        let tick = sim.world().tick();
        let dry = sim.world().in_dry_season();
        if dry && dry_from.is_none() {
            dry_from = Some(tick);
            saw_dry = true;
            println!("DRY starts tick={tick} day={:.3}", tick as f64 * DT / day_s);
        }
        if !dry {
            if let Some(f) = dry_from.take() {
                dry_spans.push((f, tick));
                println!("DRY ends tick={tick} day={:.3}", tick as f64 * DT / day_s);
                if saw_dry && end_at.is_none() {
                    end_at = Some(tick + (extra_days * day_ticks as f64) as u64);
                }
            }
        }
        // `step` may advance several ticks: sample at the first tick past each mark.
        if tick >= next_sample {
            next_sample += sample * ((tick - next_sample) / sample + 1);
            samples += 1;
            let head = row(&sim, &mut csv, began.elapsed().as_secs_f64());
            if head < min_head {
                min_head = head;
            }
            // A new low by a centimetre or more: retake the deepest map (terrain moves little).
            if head < snap_head - 0.01 {
                snap_head = head;
                deepest = Some(snapshot(&sim, &out, "deepest", "WATER TABLE DEPTH - WORLD 6 KEPT, DEEPEST POINT OF THE RUN"));
            }
            if samples % 8 == 0 {
                println!("T tick={tick} day={:.3} head={head:.4} dry={dry} wall={:.0}s", tick as f64 * DT / day_s, began.elapsed().as_secs_f64());
            }
        }
    }
    if let Some(f) = dry_from {
        dry_spans.push((f, sim.world().tick()));
    }
    row(&sim, &mut csv, began.elapsed().as_secs_f64());
    let end_head = c.aquifer_head_m(sim.world().view().aquifer_m3);
    let mut md = String::new();
    md.push_str("\n## The run through the dry season (written by the job)\n\n");
    md.push_str(&format!(
        "Ran from tick {start_tick} to {} ({:.2} world days, {:.0} s wall). Dry season spans (ticks): {:?}. Ended because: {}.\n\n",
        sim.world().tick(),
        (sim.world().tick() - start_tick) as f64 / day_ticks as f64,
        began.elapsed().as_secs_f64(),
        dry_spans,
        if end_at.is_some() { "a dry season ended and the extra day ran" } else { "max_days reached (no dry season ended)" }
    ));
    md.push_str(&format!(
        "Head: start {start_head:.3} m, lowest sampled {min_head:.3} m (fall {:.3} m = {:.1} cells), end {end_head:.3} m. CSV: table.csv.\n\n",
        start_head - min_head,
        (start_head - min_head) / c.voxel_m
    ));
    let wells = |v: &serde_json::Value, m: f64| v["stats"]["well_reaches_water_fraction_of_land"][format!("{m}")].as_f64().unwrap_or(f64::NAN) * 100.0;
    md.push_str("A well dug N m reaches water on this share of the land (standing-water columns excluded):\n\n| N | at the save | at the deepest point (all year) |\n| --- | --- | --- |\n");
    for m in WELLS_M {
        let deep = deepest.as_ref().map_or(f64::NAN, |(v, _)| wells(v, m));
        md.push_str(&format!("| {m} m | {:.1} % | {:.1} % |\n", wells(&start, m), deep));
    }
    md.push_str("\nThe deepest-point bands are in deepest.json and deepest.png");
    md.push_str(if deepest.is_some() { ".\n" } else { " (not written: the head never fell a centimetre below the start).\n" });
    std::fs::write(out.join("run-summary.md"), md).unwrap();
    println!("END tick={} head={end_head:.4} min={min_head:.4}", sim.world().tick());
}

// ---- outlines mode (LAKE-OUTLINES, 2026-12-08) ----
//
// `outlines=0.3,0.6,1.0` (with `load=SAVE fauna=empty`, or `world=FILE`): where the lake's shore
// would stand if its surface fell by each drop. Geometry only, nothing is stepped. Today's water
// columns (standing >= 5 cm) form connected bodies (4-neighbours, wrapping both ways); the largest
// is the lake, and its surface is the mean of ground + standing over its columns. At a drop D a
// column of today's lake is still under water when its bed is at least 5 cm below (surface - D);
// among those the largest connected body is the lake at D and the rest are cut-off pools. Today's
// other water (streams, perched ponds) is not lowered: it is drawn and counted as it is.

/// Connected bodies of `mask` (4-neighbours, both axes wrapping). Returns a label per column
/// (`u32::MAX` off the mask) and each body's size.
fn bodies(mask: &[bool], w: usize, d: usize) -> (Vec<u32>, Vec<usize>) {
    let mut lab = vec![u32::MAX; w * d];
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for s in 0..w * d {
        if !mask[s] || lab[s] != u32::MAX {
            continue;
        }
        let id = sizes.len() as u32;
        let mut n = 0usize;
        lab[s] = id;
        stack.push(s);
        while let Some(i) = stack.pop() {
            n += 1;
            let (x, z) = (i % w, i / w);
            for j in [z * w + (x + w - 1) % w, z * w + (x + 1) % w, ((z + d - 1) % d) * w + x, ((z + 1) % d) * w + x] {
                if mask[j] && lab[j] == u32::MAX {
                    lab[j] = id;
                    stack.push(j);
                }
            }
        }
        sizes.push(n);
    }
    (lab, sizes)
}

/// Octile distance (m) from every column to the nearest column of `src`, both axes wrapping.
fn distance_from(src: &[bool], w: usize, d: usize, vm: f64) -> Vec<f64> {
    #[derive(PartialEq)]
    struct N(f64, usize);
    impl Eq for N {}
    impl PartialOrd for N {
        fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for N {
        fn cmp(&self, o: &Self) -> std::cmp::Ordering {
            o.0.total_cmp(&self.0)
        }
    }
    let mut dist = vec![f64::INFINITY; w * d];
    let mut heap = BinaryHeap::new();
    for i in 0..w * d {
        if src[i] {
            dist[i] = 0.0;
            heap.push(N(0.0, i));
        }
    }
    while let Some(N(dd, i)) = heap.pop() {
        if dd > dist[i] {
            continue;
        }
        let (x, z) = ((i % w) as i64, (i / w) as i64);
        for (dx, dz) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (-1, 1), (1, -1), (1, 1)] {
            let j = (z + dz).rem_euclid(d as i64) as usize * w + (x + dx).rem_euclid(w as i64) as usize;
            let step = if dx != 0 && dz != 0 { std::f64::consts::SQRT_2 } else { 1.0 } * vm;
            if dd + step < dist[j] {
                dist[j] = dd + step;
                heap.push(N(dd + step, j));
            }
        }
    }
    dist
}

/// The save's world and, when they can be read, its plants (no animals, nothing installed).
fn load_world_and_plants(dir: &Path) -> (World, Result<Flora, String>) {
    let (tick, _) = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let p = e.ok()?.path();
            Some((cubarium_session::store::parse_voxel_tick(p.file_name()?.to_str()?)?, p))
        })
        .max_by_key(|(t, _)| *t)
        .expect("no world-N.voxel in the save");
    let read = |p: &Path| -> Result<Vec<u8>, String> {
        let b = std::fs::read(p).map_err(|e| format!("read {}: {e}", p.display()))?;
        Ok(cubarium_voxel::savefile::decompress(&b).map_err(|e| format!("decompress {}: {e}", p.display()))?.into_owned())
    };
    let world = World::load(&read(&dir.join(format!("world-{tick}.voxel"))).expect("world")).expect("World::load");
    let (flora_file, _) = cubarium_session::store::layer_files(dir, tick);
    let flora = read(&flora_file).and_then(|b| cubarium_voxel_flora::snapshot::decode_in_world(&b, &world).map_err(|e| format!("{e:#}")));
    (world, flora)
}

/// Of `sites` (columns), how many have a column of `water` on them or among their 8 neighbours.
fn wet_beside(sites: &[usize], water: &[bool], w: usize, d: usize) -> usize {
    sites
        .iter()
        .filter(|&&i| {
            let (x, z) = ((i % w) as i64, (i / w) as i64);
            (-1..=1).any(|dz| (-1..=1).any(|dx| water[(z + dz).rem_euclid(d as i64) as usize * w + (x + dx).rem_euclid(w as i64) as usize]))
        })
        .count()
}

fn outlines(world: &World, flora: Option<&Flora>, drops: &[f64], out: &Path, source: &str) {
    let c = world.config();
    let vm = c.voxel_m;
    let cell_m2 = vm * vm;
    let head = c.aquifer_head_m(world.view().aquifer_m3);
    let cols = read_cols(world, head);
    let (w, d) = (cols.w, cols.d);
    let n = w * d;
    let water: Vec<bool> = (0..n).map(|i| !cols.ground[i].is_nan() && cols.standing[i] >= STANDING_M).collect();
    let (lab, sizes) = bodies(&water, w, d);
    let lake_id = (0..sizes.len()).max_by_key(|&k| sizes[k]).expect("no standing water in the world") as u32;
    let lake: Vec<bool> = lab.iter().map(|&l| l == lake_id).collect();
    let other: Vec<bool> = (0..n).map(|i| water[i] && !lake[i]).collect();
    let lake_n = sizes[lake_id as usize];
    let surface = (0..n).filter(|&i| lake[i]).map(|i| (cols.ground[i] + cols.standing[i]) as f64).sum::<f64>() / lake_n as f64;
    let all_n = water.iter().filter(|&&b| b).count();
    let surface_all = (0..n).filter(|&i| water[i]).map(|i| (cols.ground[i] + cols.standing[i]) as f64).sum::<f64>() / all_n.max(1) as f64;
    let today_vol: f64 = (0..n).filter(|&i| lake[i]).map(|i| cols.standing[i] as f64 * cell_m2).sum();
    let today_deep = (0..n).filter(|&i| lake[i]).map(|i| cols.standing[i]).fold(0.0f32, f32::max) as f64;
    // Today's shoreline: lake columns with a 4-neighbour outside the lake (islands' shores too).
    let shore: Vec<usize> = (0..n)
        .filter(|&i| {
            let (x, z) = (i % w, i / w);
            lake[i] && [z * w + (x + w - 1) % w, z * w + (x + 1) % w, ((z + d - 1) % d) * w + x, ((z + 1) % d) * w + x].iter().any(|&j| !lake[j])
        })
        .collect();
    // Plants: siphonreed stands and glassfilm sites (film > 0), as columns.
    let col_of = |x: u32, z: u32| z as usize * w + x as usize;
    let plants = flora.map(|f| {
        let v = f.view();
        let reeds: Vec<usize> = v.stands.iter().filter(|s| s.species == Species::Siphonreed).map(|s| col_of(s.site.x, s.site.z)).collect();
        let films: Vec<usize> = v.ground.iter().filter(|g| g.film > 0.0).map(|g| col_of(g.site.x, g.site.z)).collect();
        (reeds, films)
    });
    let plant_json = |water_at: &[bool]| -> serde_json::Value {
        match &plants {
            Some((r, f)) => {
                let (rw, fw) = (wet_beside(r, water_at, w, d), wet_beside(f, water_at, w, d));
                json!({"siphonreed_stands": r.len(), "siphonreed_with_water": rw, "siphonreed_without_water": r.len() - rw,
                       "glassfilm_sites": f.len(), "glassfilm_with_water": fw, "glassfilm_without_water": f.len() - fw})
            }
            None => serde_json::Value::Null,
        }
    };
    let today_plants = plant_json(&water);
    // Per drop: which columns are still wet, the lake and the pools.
    let mut wet_at: Vec<Vec<bool>> = Vec::new(); // remaining water of today's lake at each drop
    let mut lake_at: Vec<Vec<bool>> = Vec::new();
    let mut levels = Vec::new();
    for &dr in drops {
        let level = surface - dr;
        let wet: Vec<bool> = (0..n).map(|i| lake[i] && (cols.ground[i] as f64) <= level - STANDING_M as f64).collect();
        let (bl, bs) = bodies(&wet, w, d);
        let big = (0..bs.len()).max_by_key(|&k| bs[k]).map(|k| k as u32);
        let lk: Vec<bool> = bl.iter().map(|&l| big.is_some_and(|b| l == b)).collect();
        let wet_n = wet.iter().filter(|&&b| b).count();
        let lake_cols = lk.iter().filter(|&&b| b).count();
        let pools = bs.len().saturating_sub(1);
        let pool_cols = wet_n - lake_cols;
        let vol: f64 = (0..n).filter(|&i| wet[i]).map(|i| (level - cols.ground[i] as f64) * cell_m2).sum();
        let lake_vol: f64 = (0..n).filter(|&i| lk[i]).map(|i| (level - cols.ground[i] as f64) * cell_m2).sum();
        let deep = (0..n).filter(|&i| wet[i]).map(|i| level - cols.ground[i] as f64).fold(0.0, f64::max);
        let dist = distance_from(&lk, w, d, vm);
        let mut moves: Vec<f64> = shore.iter().map(|&i| dist[i]).collect();
        moves.sort_by(f64::total_cmp);
        let med = moves.get(moves.len() / 2).copied().unwrap_or(f64::NAN);
        let max = moves.last().copied().unwrap_or(f64::NAN);
        let remaining: Vec<bool> = (0..n).map(|i| wet[i] || other[i]).collect();
        levels.push(json!({
            "drop_m": dr, "level_m": level,
            "water_area_m2": wet_n as f64 * cell_m2, "share_of_today_area": wet_n as f64 / lake_n as f64,
            "lake_area_m2": lake_cols as f64 * cell_m2, "water_volume_m3": vol, "lake_volume_m3": lake_vol,
            "deepest_m": deep, "cut_off_pools": pools, "cut_off_pool_area_m2": pool_cols as f64 * cell_m2,
            "shore_moves_inward_m": {"median": med, "max": max},
            "plants": plant_json(&remaining),
        }));
        wet_at.push(wet);
        lake_at.push(lk);
    }
    let clock = query::clock(world);
    let v = json!({
        "source": source, "tick": world.tick(), "day": clock.day, "time_of_day": clock.time_of_day,
        "voxel_m": vm, "size": [c.width, c.height, c.depth], "topology": format!("{:?}", c.topology),
        "head_m": head,
        "rule": "today's lake = largest 4-connected body (wrapping) of columns with standing >= 0.05 m; surface = mean ground+standing over it; at drop D a lake column stays wet when ground <= surface - D - 0.05; the largest wet body is the lake, the rest cut-off pools; other water today is not lowered; plants count as with water when their column or one of its 8 neighbours holds water",
        "today": {
            "lake_surface_m": surface, "mean_surface_all_water_columns_m": surface_all,
            "lake_area_m2": lake_n as f64 * cell_m2, "lake_volume_m3": today_vol, "lake_deepest_m": today_deep,
            "lake_columns_not_wet_even_at_drop_0": (0..n).filter(|&i| lake[i] && (cols.ground[i] as f64) > surface - STANDING_M as f64).count(),
            "other_water_bodies": sizes.len() - 1, "other_water_area_m2": (all_n - lake_n) as f64 * cell_m2,
            "shoreline_columns": shore.len(),
            "plants": today_plants,
        },
        "plants_loaded": plants.is_some(),
        "levels": levels,
    });
    std::fs::write(out.join("outlines.json"), serde_json::to_string_pretty(&v).unwrap()).unwrap();
    render_outlines(&cols, &lake, &other, &wet_at, &lake_at, drops, vm, &v, &out.join("outlines.png"));
    println!("OUTLINES surface={surface:.3} (all water {surface_all:.3}) head={head:.3} lake={:.0} m2 -> {}", lake_n as f64 * cell_m2, out.display());
}

const EXPOSED: [[u8; 3]; 4] = [[240, 210, 70], [235, 130, 45], [200, 45, 60], [150, 30, 120]];

#[allow(clippy::too_many_arguments)]
fn render_outlines(cols: &Cols, lake: &[bool], other: &[bool], wet_at: &[Vec<bool>], lake_at: &[Vec<bool>], drops: &[f64], vm: f64, v: &serde_json::Value, path: &Path) {
    const S: u32 = 2;
    const M: u32 = 60;
    let bg = [24, 18, 58];
    let ink = [235, 232, 250];
    let dim = [190, 185, 225];
    let (w, d) = (cols.w as u32, cols.d as u32);
    let (wu, du) = (cols.w, cols.d);
    let top = 150;
    let legend_w = 1240;
    let mut im = Img::new(M + w * S + M + legend_w, top + d * S + 200, bg);
    let last = drops.len() - 1;
    let lake_c = [30, 90, 200];
    let pool_c = [90, 235, 225];
    let other_c = [70, 120, 135];
    let shore_c = [255, 255, 255];
    let t = &v["today"];
    im.text(M, 30, "WHERE THE LAKE SHORE STANDS IF THE LAKE FALLS - WORLD 6 KEPT", 4, ink);
    im.text(
        M,
        85,
        &format!("TICK {} DAY {} {}  LAKE SURFACE {:.3} M  TABLE HEAD {:.3} M  GEOMETRY ONLY", v["tick"], v["day"], v["time_of_day"].as_str().unwrap_or(""), t["lake_surface_m"].as_f64().unwrap_or(0.0), v["head_m"].as_f64().unwrap_or(0.0)),
        3,
        dim,
    );
    for z in 0..d {
        for x in 0..w {
            let i = (z * w + x) as usize;
            let g = cols.ground[i];
            let mut c = if g.is_nan() {
                [0, 0, 0]
            } else if lake[i] {
                if wet_at[last][i] {
                    if lake_at[last][i] { lake_c } else { pool_c }
                } else {
                    // The first drop that leaves it dry.
                    let k = (0..drops.len()).find(|&k| !wet_at[k][i]).unwrap_or(last);
                    EXPOSED[k.min(EXPOSED.len() - 1)]
                }
            } else if other[i] {
                other_c
            } else {
                // Muted ground: grey, a little lighter with height.
                let h = ((g as f64 - 2.0) / 6.0).clamp(0.0, 1.0);
                let l = (85.0 + 50.0 * h) as u8;
                [l, l, l.saturating_add(6)]
            };
            if !g.is_nan() {
                let xl = (z * w + (x + w - 1) % w) as usize;
                let zu = (z.saturating_sub(1) * w + x) as usize;
                let s = (1.0 + 2.0 * ((g - cols.ground[xl]) + (g - cols.ground[zu])) as f64).clamp(0.8, 1.15);
                c = c.map(|v| (v as f64 * s).clamp(0.0, 255.0) as u8);
            }
            // Today's shoreline: land columns 4-beside today's lake.
            let (xu, zz) = (x as usize, z as usize);
            if !lake[i] && [zz * wu + (xu + wu - 1) % wu, zz * wu + (xu + 1) % wu, ((zz + du - 1) % du) * wu + xu, ((zz + 1) % du) * wu + xu].iter().any(|&j| lake[j]) {
                c = shore_c;
            }
            im.rect(M + x * S, top + z * S, S, S, c);
        }
    }
    let bar_m = 10.0;
    let bar_px = (bar_m / vm) as u32 * S;
    let by = top + d * S + 40;
    im.rect(M, by, bar_px, 14, ink);
    im.rect(M, by - 10, 4, 34, ink);
    im.rect(M + bar_px - 4, by - 10, 4, 34, ink);
    im.text(M + bar_px + 20, by - 6, &format!("{bar_m} M   (MAP {:.0} X {:.0} M)", w as f64 * vm, d as f64 * vm), 4, ink);
    // Legend: the colours.
    let lx = M + w * S + M;
    let mut y = top;
    im.text(lx, y, "IF THE LAKE SURFACE FALLS BY", 3, ink);
    y += 44;
    let fmt = |x: f64| format!("{x}");
    let mut keys: Vec<([u8; 3], String)> = vec![(lake_c, format!("LAKE LEFT AT {} M", fmt(drops[last]))), (pool_c, format!("CUT-OFF POOLS AT {} M", fmt(drops[last])))];
    for (k, &dr) in drops.iter().enumerate() {
        let from = if k == 0 { "TODAY".to_string() } else { format!("{} M", fmt(drops[k - 1])) };
        keys.push((EXPOSED[k.min(EXPOSED.len() - 1)], format!("BED EXPOSED: {from} TO {} M", fmt(dr))));
    }
    keys.push((shore_c, "TODAYS SHORELINE".into()));
    keys.push((other_c, "OTHER WATER TODAY (NOT LOWERED)".into()));
    for (c, s) in keys {
        im.rect(lx, y, 50, 34, c);
        im.text(lx + 70, y + 6, &s, 3, ink);
        y += 46;
    }
    // Legend: the numbers, one row per level.
    y += 20;
    let hdr = format!("{:>6} {:>7} {:>5} {:>7} {:>5} {:>13} {:>11}", "DROP", "WATER", "OF", "VOLUME", "DEEP", "CUT-OFF POOLS", "SHORE MOVES");
    let hdr2 = format!("{:>6} {:>7} {:>5} {:>7} {:>5} {:>13} {:>11}", "M", "M2", "TODAY", "M3", "M", "N       M2", "MED/MAX M");
    im.text(lx, y, &hdr, 3, dim);
    im.text(lx, y + 28, &hdr2, 3, dim);
    y += 66;
    let row_today = format!(
        "{:>6} {:>7.0} {:>5} {:>7.0} {:>5.2} {:>13} {:>11}",
        "TODAY",
        t["lake_area_m2"].as_f64().unwrap_or(0.0),
        "100%",
        t["lake_volume_m3"].as_f64().unwrap_or(0.0),
        t["lake_deepest_m"].as_f64().unwrap_or(0.0),
        "-",
        "-"
    );
    im.text(lx, y, &row_today, 3, ink);
    y += 34;
    for l in v["levels"].as_array().unwrap() {
        let f = |k: &str| l[k].as_f64().unwrap_or(f64::NAN);
        let row = format!(
            "{:>6} {:>7.0} {:>4.0}% {:>7.0} {:>5.2} {:>4} {:>8.0} {:>4.1}/{:<4.1}",
            fmt(f("drop_m")),
            f("water_area_m2"),
            f("share_of_today_area") * 100.0,
            f("water_volume_m3"),
            f("deepest_m"),
            l["cut_off_pools"],
            f("cut_off_pool_area_m2"),
            l["shore_moves_inward_m"]["median"].as_f64().unwrap_or(f64::NAN),
            l["shore_moves_inward_m"]["max"].as_f64().unwrap_or(f64::NAN),
        );
        im.text(lx, y, &row, 3, ink);
        y += 34;
    }
    im.text(lx, y + 4, "WATER AND VOLUME INCLUDE THE CUT-OFF POOLS. SHORE MOVES: FROM", 2, dim);
    im.text(lx, y + 26, "TODAYS SHORELINE TO THE NEAREST WATER STILL IN THE LAKE.", 2, dim);
    y += 70;
    // Legend: the plants.
    if v["plants_loaded"].as_bool() == Some(true) {
        im.text(lx, y, "LEFT WITHOUT STANDING WATER ON OR BESIDE THEM", 3, ink);
        y += 40;
        let tp = &t["plants"];
        im.text(lx, y, &format!("{:>6} {:>22} {:>22}", "DROP M", "SIPHONREED STANDS", "GLASSFILM SITES"), 2, dim);
        y += 26;
        let cell = |p: &serde_json::Value, k: &str, n: &str| format!("{} OF {}", p[k], p[n]);
        im.text(lx, y, &format!("{:>6} {:>22} {:>22}", "TODAY", cell(tp, "siphonreed_without_water", "siphonreed_stands"), cell(tp, "glassfilm_without_water", "glassfilm_sites")), 2, ink);
        y += 26;
        for l in v["levels"].as_array().unwrap() {
            let p = &l["plants"];
            im.text(lx, y, &format!("{:>6} {:>22} {:>22}", fmt(l["drop_m"].as_f64().unwrap_or(0.0)), cell(p, "siphonreed_without_water", "siphonreed_stands"), cell(p, "glassfilm_without_water", "glassfilm_sites")), 2, ink);
            y += 26;
        }
    } else {
        im.text(lx, y, "PLANTS NOT LOADED: NO PLANT COUNTS", 3, ink);
        y += 26;
    }
    im.text(lx, y + 24, "GROUND: TOP OF TOP SOIL/ROCK CELL. WATER: STANDING >= 5 CM.", 2, dim);
    im.text(lx, y + 48, "STILL WET AT DROP D: BED >= 5 CM BELOW (SURFACE - D).", 2, dim);
    im.save(path);
}

// ---- drawdown mode (LAKE-WATER, 2026-12-08) ----
//
// `drawdown=1 load=SAVE out=DIR [arms=drawdown,off] [threads=8] [sample_game_min=15]
// [extra_days=3] [max_days=12]`: the save's **world layer only** (no plants, no animals: empty
// layers, so the tick is the water's), stepped from the save's tick through the next dry season,
// then `extra_days` world days, once per arm, one after the other in this process so the tick
// times compare. `drawdown` is the world as it loads (the Core's drawdown at its defaults);
// `off` sets `world.core.drawdown = false` (the Core before it). Every `sample_game_min` game
// minutes a row in `<arm>.csv`: the lake (the world's lake-floor columns with 5 cm or more of
// standing water: their area and mean surface), the table, the reservoir, the aquifer, all
// water and the ledger's closure, the sleeping water's awake columns (CPU water only: the GPU
// has no sleep), and the window's tick time (mean and p95 of `Sim::step`, per tick). Pictures
// (drawdown arm): `lake-start.png`, `lake-lowest.png`, `lake-end.png`, and `levels.png` (both
// arms against game time); `summary.json`. RAIN-SPELLS (2026-12-10) adds the weather to each row:
// the rain since the start, the evaporation and transpiration into the sky since the start (mm
// over the footprint), the sky's moisture `M`, the drawn cloud cover and the rain mode.

/// The lake as the world names it: its floor columns (`World::lake_drain`) with standing water.
struct Lake {
    wet: Vec<bool>,
    n: usize,
    surface_m: f64,
}

fn lake_now(world: &World) -> Lake {
    let c = world.config();
    let v = world.view();
    let mut wet = vec![false; c.width as usize * c.depth as usize];
    let (mut n, mut sum) = (0usize, 0.0f64);
    for &(x, y, z) in world.lake_drain() {
        if y == 0 {
            continue;
        }
        // The drain cell is the void over the bed: the bed is the cell under it, unless the
        // ground has risen into the drain cell (then that cell is the bed).
        let bed = if v.material_at(x as i64, y, z).is_solid() { y } else { y - 1 };
        let s = v.standing_depth_m(x as i64, bed, z);
        if s >= f64::from(STANDING_M) {
            wet[z as usize * c.width as usize + x as usize] = true;
            n += 1;
            sum += (bed + 1) as f64 * c.voxel_m + s;
        }
    }
    Lake { wet, n, surface_m: if n > 0 { sum / n as f64 } else { f64::NAN } }
}

fn load_world_only(dir: &Path) -> (World, u64) {
    let (tick, _) = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let p = e.ok()?.path();
            Some((cubarium_session::store::parse_voxel_tick(p.file_name()?.to_str()?)?, p))
        })
        .max_by_key(|(t, _)| *t)
        .expect("no world-N.voxel in the save");
    let b = std::fs::read(dir.join(format!("world-{tick}.voxel"))).expect("read world");
    let world = World::load(&cubarium_voxel::savefile::decompress(&b).expect("decompress")).expect("World::load");
    (world, tick)
}

fn water_only_sim(world: World, threads: usize) -> Sim {
    let exec = SimParams { threads, ..SimParams::default() };
    let p = exec.resolve_sets(&[]).expect("params");
    let recipes = cubarium_session::founders::founder_recipes(&[], &[]).expect("recipes");
    let how = create::Populate { recipes: &recipes, introductions: &[], empty: true, founder_counts: [0; Founder::COUNT], no_egg_bank: false };
    let (world, flora, fauna) = create::populate(world, true, None, &p, &how).expect("populate");
    let mut sim = create::ready_sim(world, flora, fauna, exec.sim_config());
    sim.flora_mut().apply_play_speed(1.0);
    create::set_water_every(&mut sim, exec.water_every);
    sim
}

#[derive(Clone, serde::Serialize)]
struct Sample {
    tick: u64,
    days: f64,
    season: String,
    in_dry: bool,
    lake_surface_m: f64,
    head_m: f64,
    lake_area_m2: f64,
    lake_share: f64,
    reservoir_m3: f64,
    aquifer_m3: f64,
    total_m3: f64,
    residual_m3: f64,
    reservoir_residual_m3: f64,
    awake_cols: f64,
    tick_ms_mean: f64,
    tick_ms_p95: f64,
    ticks_timed: usize,
    rain_mm: f64,
    evap_mm: f64,
    transp_mm: f64,
    moisture: f64,
    cloud_cover: f64,
    mode: String,
}

fn render_lake(cols: &Cols, start: &[bool], now: &[bool], vm: f64, title: &str, sub: &str, path: &Path) {
    const S: u32 = 2;
    const M: u32 = 60;
    let bg = [24, 18, 58];
    let ink = [235, 232, 250];
    let (w, d) = (cols.w as u32, cols.d as u32);
    let (wu, du) = (cols.w, cols.d);
    let top = 150;
    let legend_w = 700;
    let mut im = Img::new(M + w * S + M + legend_w, top + d * S + 120, bg);
    im.text(M, 30, title, 4, ink);
    im.text(M, 85, sub, 3, [190, 185, 225]);
    let lake_c = [30, 90, 200];
    let bed_c = [235, 175, 70];
    let shore_c = [255, 255, 255];
    let other_c = [70, 120, 135];
    for z in 0..d {
        for x in 0..w {
            let i = (z * w + x) as usize;
            let g = cols.ground[i];
            let mut c = if g.is_nan() {
                [0, 0, 0]
            } else if now[i] {
                lake_c
            } else if start[i] {
                bed_c
            } else if cols.standing[i] >= STANDING_M {
                other_c
            } else {
                let h = ((g as f64 - 2.0) / 6.0).clamp(0.0, 1.0);
                let l = (85.0 + 50.0 * h) as u8;
                [l, l, l.saturating_add(6)]
            };
            if !g.is_nan() {
                let xl = (z * w + (x + w - 1) % w) as usize;
                let zu = (z.saturating_sub(1) * w + x) as usize;
                let s = (1.0 + 2.0 * ((g - cols.ground[xl]) + (g - cols.ground[zu])) as f64).clamp(0.8, 1.15);
                c = c.map(|v| (v as f64 * s).clamp(0.0, 255.0) as u8);
            }
            let (xu, zz) = (x as usize, z as usize);
            if !start[i] && [zz * wu + (xu + wu - 1) % wu, zz * wu + (xu + 1) % wu, ((zz + du - 1) % du) * wu + xu, ((zz + 1) % du) * wu + xu].iter().any(|&j| start[j]) {
                c = shore_c;
            }
            im.rect(M + x * S, top + z * S, S, S, c);
        }
    }
    let bar_px = (10.0 / vm) as u32 * S;
    let by = top + d * S + 40;
    im.rect(M, by, bar_px, 14, ink);
    im.text(M + bar_px + 20, by - 6, &format!("10 M   (MAP {:.0} X {:.0} M)", w as f64 * vm, d as f64 * vm), 4, ink);
    let lx = M + w * S + M;
    let mut y = top;
    for (c, s) in [(lake_c, "LAKE NOW (>= 5 CM)"), (bed_c, "BARE BED (LAKE AT THE START)"), (shore_c, "SHORE AT THE START"), (other_c, "OTHER WATER (STREAM, TARN)")] {
        im.rect(lx, y, 50, 34, c);
        im.text(lx + 70, y + 6, s, 3, ink);
        y += 50;
    }
    im.save(path);
}

/// A line plot: `panels` of (title, unit, series of (label, colour, points)), x in game days,
/// the dry season spans shaded.
#[allow(clippy::type_complexity)]
fn render_plot(panels: &[(&str, Vec<(String, [u8; 3], Vec<(f64, f64)>)>)], dry: &[(f64, f64)], title: &str, path: &Path) {
    let (pw, ph, m, gap) = (1800u32, 420u32, 140u32, 90u32);
    let top = 110;
    let h = top + panels.len() as u32 * (ph + gap) + 40;
    let mut im = Img::new(pw + 2 * m + 520, h, [24, 18, 58]);
    let ink = [235, 232, 250];
    let dim = [150, 145, 190];
    im.text(m, 30, title, 4, ink);
    let all: Vec<f64> = panels.iter().flat_map(|(_, s)| s.iter().flat_map(|(_, _, p)| p.iter().map(|q| q.0))).collect();
    let (x0, x1) = (all.iter().copied().fold(f64::INFINITY, f64::min), all.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    for (k, (name, series)) in panels.iter().enumerate() {
        let py = top + k as u32 * (ph + gap) + 30;
        let ys: Vec<f64> = series.iter().flat_map(|(_, _, p)| p.iter().map(|q| q.1)).filter(|v| v.is_finite()).collect();
        let (mut y0, mut y1) = (ys.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max));
        if !(y1 > y0) {
            y0 -= 0.5;
            y1 += 0.5;
        }
        let pad = (y1 - y0) * 0.05;
        let (y0, y1) = (y0 - pad, y1 + pad);
        let px = |x: f64| m + ((x - x0) / (x1 - x0).max(1e-9) * f64::from(pw)) as u32;
        let pyf = |y: f64| py + ph - (((y - y0) / (y1 - y0)) * f64::from(ph)).clamp(0.0, f64::from(ph)) as u32;
        for &(a, b) in dry {
            let (a, b) = (px(a.max(x0)), px(b.min(x1)));
            if b > a {
                im.rect(a, py, b - a, ph, [52, 40, 40]);
            }
        }
        im.rect(m, py, pw, 2, dim);
        im.rect(m, py + ph, pw, 2, dim);
        im.rect(m, py, 2, ph, dim);
        im.text(m, py - 34, name, 3, ink);
        for t in 0..=4 {
            let v = y0 + (y1 - y0) * f64::from(t) / 4.0;
            let yy = pyf(v);
            im.rect(m - 10, yy, 10, 2, dim);
            im.text(4, yy.saturating_sub(8), &format!("{v:9.3}"), 2, dim);
        }
        let mut d = x0.ceil();
        while d <= x1 {
            im.rect(px(d), py + ph, 2, 10, dim);
            im.text(px(d).saturating_sub(10), py + ph + 16, &format!("{d:.0}"), 2, dim);
            d += 1.0;
        }
        for (j, (label, c, pts)) in series.iter().enumerate() {
            for p in pts.windows(2) {
                if !(p[0].1.is_finite() && p[1].1.is_finite()) {
                    continue;
                }
                let (ax, ay, bx, by) = (px(p[0].0) as i64, pyf(p[0].1) as i64, px(p[1].0) as i64, pyf(p[1].1) as i64);
                let n = (bx - ax).abs().max((by - ay).abs()).max(1);
                for s in 0..=n {
                    let x = ax + (bx - ax) * s / n;
                    let y = ay + (by - ay) * s / n;
                    im.rect(x as u32, y as u32, 3, 3, *c);
                }
            }
            im.rect(m + pw + 30, py + 20 + j as u32 * 40, 40, 6, *c);
            im.text(m + pw + 80, py + 12 + j as u32 * 40, label, 2, ink);
        }
    }
    im.text(m, h - 30, "GAME DAYS SINCE THE WORLD BEGAN. SHADED: DRY SEASON.", 2, dim);
    im.save(path);
}

fn p95(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() as f64 - 1.0) * 0.95).round() as usize]
}

#[allow(clippy::type_complexity)]
fn drawdown_arm(save: &Path, arm: &str, out: &Path, threads: usize, sample_game_min: f64, extra_days: f64, max_days: f64) -> (Vec<Sample>, Vec<(f64, f64)>, serde_json::Value) {
    let at = Instant::now();
    let (mut world, save_tick) = load_world_only(save);
    if arm == "off" {
        let r = world.set_loaded_knob("world.core.drawdown", cubarium_voxel::registry::toml::Value::Boolean(false));
        println!("ARM off: world.core.drawdown -> {r:?}");
    }
    let link = cubarium_voxel::water::lake_link_m2_per_s(&world);
    let mut sim = water_only_sim(world, threads);
    let c = sim.world().config().clone();
    println!(
        "ARM {arm}: loaded tick {save_tick} in {:.1}s; backend {:?}; core {:?}; lake drain {} m2/s set, link {link} m2/s; lake floor cells {}; datum {:?}",
        at.elapsed().as_secs_f64(),
        c.water_backend,
        c.core,
        c.lake_drain_m2_per_s,
        sim.world().lake_drain().len(),
        sim.world().lake_datum_y(),
    );
    let day_s = c.day.day_s();
    let sample = ((sample_game_min / (24.0 * 60.0) * day_s) * f64::from(TICK_HZ)).round().max(1.0) as u64;
    let day_ticks = (day_s * f64::from(TICK_HZ)).round() as u64;
    let start_tick = sim.world().tick();
    let max_tick = start_tick + (max_days * day_ticks as f64) as u64;
    let start_lake = lake_now(sim.world());
    let mut csv = std::io::BufWriter::new(std::fs::File::create(out.join(format!("{arm}.csv"))).unwrap());
    writeln!(csv, "tick,world_days,season,in_dry,lake_surface_m,head_m,lake_area_m2,lake_share_of_start,reservoir_m3,aquifer_m3,total_water_m3,ledger_residual_m3,reservoir_residual_m3,awake_cols,tick_ms_mean,tick_ms_p95,ticks_timed,gpu_ran,rain_mm,evap_mm,transp_mm,moisture,cloud_cover,mode").unwrap();
    // The weather's columns: mm over the footprint since the start.
    let footprint_m2 = f64::from(c.width) * f64::from(c.depth) * c.cell_area();
    let l0 = sim.world().view().ledger.clone();
    let mm = move |m3: f64| m3 / footprint_m2 * 1000.0;
    let mut rows: Vec<Sample> = Vec::new();
    let mut take = |sim: &Sim, times: &mut Vec<f64>, sleep0: &mut (u64, u64, u64)| -> Sample {
        let w = sim.world();
        let l = lake_now(w);
        let (state, ..) = season(w);
        let st = w.water_sleep_stats();
        let st = (st.substeps, st.wet, st.asleep);
        let subs = st.0.saturating_sub(sleep0.0);
        let awake = if subs > 0 { st.1.saturating_sub(sleep0.1).saturating_sub(st.2.saturating_sub(sleep0.2)) as f64 / subs as f64 } else { f64::NAN };
        *sleep0 = st;
        let mean = if times.is_empty() { f64::NAN } else { times.iter().sum::<f64>() / times.len() as f64 };
        let n = times.len();
        let s = Sample {
            tick: w.tick(),
            days: w.tick() as f64 / f64::from(TICK_HZ) / day_s,
            season: state,
            in_dry: w.in_dry_season(),
            lake_surface_m: l.surface_m,
            head_m: c.aquifer_head_m(w.view().aquifer_m3),
            lake_area_m2: l.n as f64 * c.cell_area(),
            lake_share: l.n as f64 / start_lake.n.max(1) as f64,
            reservoir_m3: w.view().reservoir_m3,
            aquifer_m3: w.view().aquifer_m3,
            total_m3: w.view().total_water_m3(),
            residual_m3: w.view().total_residual(),
            reservoir_residual_m3: w.view().reservoir_residual(),
            awake_cols: awake,
            tick_ms_mean: mean,
            tick_ms_p95: p95(times),
            ticks_timed: n,
            rain_mm: mm(w.view().ledger.rain_in - l0.rain_in),
            evap_mm: mm(w.view().ledger.evaporation_out - l0.evaporation_out),
            transp_mm: mm(w.view().ledger.transpiration_out - l0.transpiration_out),
            moisture: w.moisture(),
            cloud_cover: f64::from(w.view().weather.cloud_cover),
            mode: format!("{:?}", w.weather().mode()),
        };
        times.clear();
        writeln!(
            csv,
            "{},{:.4},{},{},{:.4},{:.4},{:.2},{:.4},{:.3},{:.3},{:.4},{:.3e},{:.3e},{:.0},{:.3},{:.3},{},{:?},{:.3},{:.3},{:.3},{:.4},{:.3},{}",
            s.tick, s.days, s.season, s.in_dry as u8, s.lake_surface_m, s.head_m, s.lake_area_m2, s.lake_share, s.reservoir_m3, s.aquifer_m3, s.total_m3, s.residual_m3, s.reservoir_residual_m3, s.awake_cols, s.tick_ms_mean, s.tick_ms_p95, s.ticks_timed, sim.water_backend().ran,
            s.rain_mm, s.evap_mm, s.transp_mm, s.moisture, s.cloud_cover, s.mode
        )
        .unwrap();
        csv.flush().unwrap();
        s
    };
    let mut times: Vec<f64> = Vec::new();
    let mut sleep0 = {
        let st = sim.world().water_sleep_stats();
        (st.substeps, st.wet, st.asleep)
    };
    rows.push(take(&sim, &mut times, &mut sleep0));
    let pics = arm == "drawdown";
    let cols0 = read_cols(sim.world(), rows[0].head_m);
    let sub = |s: &Sample| format!("TICK {} DAY {:.2} {}  LAKE {:.3} M  TABLE {:.3} M  AREA {:.0}%", s.tick, s.days, s.season.replace('_', " ").to_uppercase(), s.lake_surface_m, s.head_m, s.lake_share * 100.0);
    if pics {
        render_lake(&cols0, &start_lake.wet, &start_lake.wet, c.voxel_m, "THE LAKE AT THE SAVE - WORLD 6 KEPT, WATER ONLY", &sub(&rows[0]), &out.join("lake-start.png"));
    }
    let mut lowest = rows[0].lake_surface_m;
    let mut lowest_pic = lowest;
    let mut dry_spans: Vec<(f64, f64)> = Vec::new();
    let mut dry_from = sim.world().in_dry_season().then(|| rows[0].days);
    let mut end_at: Option<u64> = None;
    let mut next = start_tick + sample;
    let began = Instant::now();
    while sim.world().tick() < max_tick && end_at.is_none_or(|e| sim.world().tick() < e) {
        let t0 = sim.world().tick();
        let at = Instant::now();
        sim.step();
        let ms = at.elapsed().as_secs_f64() * 1e3;
        let tick = sim.world().tick();
        let k = (tick - t0).max(1);
        for _ in 0..k {
            times.push(ms / k as f64);
        }
        let dry = sim.world().in_dry_season();
        let days = tick as f64 / f64::from(TICK_HZ) / day_s;
        if dry && dry_from.is_none() {
            dry_from = Some(days);
            println!("ARM {arm}: DRY starts tick={tick} day={days:.3}");
        }
        if !dry && let Some(f) = dry_from.take() {
            dry_spans.push((f, days));
            println!("ARM {arm}: DRY ends tick={tick} day={days:.3}");
            if end_at.is_none() {
                end_at = Some(tick + (extra_days * day_ticks as f64) as u64);
            }
        }
        if tick >= next {
            next += sample * ((tick - next) / sample + 1);
            let s = take(&sim, &mut times, &mut sleep0);
            if s.lake_surface_m < lowest {
                lowest = s.lake_surface_m;
            }
            if pics && s.lake_surface_m < lowest_pic - 0.01 {
                lowest_pic = s.lake_surface_m;
                let cols = read_cols(sim.world(), s.head_m);
                let now = lake_now(sim.world());
                render_lake(&cols, &start_lake.wet, &now.wet, c.voxel_m, "THE LAKE AT ITS LOWEST - WORLD 6 KEPT, WATER ONLY", &sub(&s), &out.join("lake-lowest.png"));
            }
            if rows.len() % 16 == 0 {
                println!(
                    "ARM {arm}: tick={tick} day={days:.3} dry={dry} lake={:.4} head={:.4} res={:.1} share={:.3} ms={:.2}/{:.2} wall={:.0}s",
                    s.lake_surface_m, s.head_m, s.reservoir_m3, s.lake_share, s.tick_ms_mean, s.tick_ms_p95, began.elapsed().as_secs_f64()
                );
            }
            rows.push(s);
        }
    }
    if let Some(f) = dry_from {
        dry_spans.push((f, sim.world().tick() as f64 / f64::from(TICK_HZ) / day_s));
    }
    let last = take(&sim, &mut times, &mut sleep0);
    rows.push(last.clone());
    if pics {
        let cols = read_cols(sim.world(), last.head_m);
        let now = lake_now(sim.world());
        render_lake(&cols, &start_lake.wet, &now.wet, c.voxel_m, "THE LAKE AFTER THE RETURN - WORLD 6 KEPT, WATER ONLY", &sub(&last), &out.join("lake-end.png"));
    }
    // Per phase: before the dry season, inside it, the two days after, and the rest.
    let phase = |s: &Sample| -> &'static str {
        match dry_spans.first() {
            Some(&(a, _)) if s.days < a => "wet_before",
            Some(&(a, b)) if s.days >= a && s.days < b => "dry",
            Some(&(_, b)) if s.days < b + 2.0 => "return_2_days",
            Some(_) => "after",
            None => "wet_before",
        }
    };
    let mut phases = serde_json::Map::new();
    for ph in ["wet_before", "dry", "return_2_days", "after"] {
        let sel: Vec<&Sample> = rows.iter().filter(|s| s.ticks_timed > 0 && phase(s) == ph).collect();
        let ticks: usize = sel.iter().map(|s| s.ticks_timed).sum();
        let mean = sel.iter().map(|s| s.tick_ms_mean * s.ticks_timed as f64).sum::<f64>() / ticks.max(1) as f64;
        let worst_p95 = sel.iter().map(|s| s.tick_ms_p95).fold(f64::NAN, f64::max);
        let awake = sel.iter().map(|s| s.awake_cols).filter(|v| v.is_finite()).fold(f64::NAN, f64::max);
        phases.insert(ph.into(), json!({"ticks": ticks, "tick_ms_mean": mean, "window_p95_ms_worst": worst_p95, "awake_cols_max": awake}));
    }
    let gap = rows.iter().map(|s| s.lake_surface_m - s.head_m).filter(|v| v.is_finite());
    let (gap_min, gap_max) = gap.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
    let low = rows.iter().min_by(|a, b| a.lake_surface_m.total_cmp(&b.lake_surface_m)).unwrap();
    let back = dry_spans.first().and_then(|&(_, b)| rows.iter().find(|s| s.days >= b && s.lake_surface_m >= rows[0].lake_surface_m - 0.02).map(|s| s.days - b));
    let summary = json!({
        "arm": arm, "save_tick": save_tick, "end_tick": sim.world().tick(), "backend": format!("{:?}", c.water_backend),
        "gpu_ran_last": format!("{:?}", sim.water_backend().ran),
        "core": format!("{:?}", c.core), "lake_drain_m2_per_s_setting": c.lake_drain_m2_per_s, "lake_link_m2_per_s": link,
        "lake_floor_cells": sim.world().lake_drain().len(), "lake_datum_y": sim.world().lake_datum_y(),
        "dry_spans_days": dry_spans,
        "start": {"lake_surface_m": rows[0].lake_surface_m, "head_m": rows[0].head_m, "lake_area_m2": rows[0].lake_area_m2, "reservoir_m3": rows[0].reservoir_m3, "total_m3": rows[0].total_m3},
        "lowest": {"days": low.days, "lake_surface_m": low.lake_surface_m, "head_m": low.head_m, "lake_share": low.lake_share, "reservoir_m3": low.reservoir_m3, "fall_m": rows[0].lake_surface_m - low.lake_surface_m},
        "end": {"days": last.days, "lake_surface_m": last.lake_surface_m, "head_m": last.head_m, "lake_share": last.lake_share, "reservoir_m3": last.reservoir_m3, "total_m3": last.total_m3},
        "days_after_dry_to_within_2cm_of_start": back,
        "lake_minus_table_m": {"min": gap_min, "max": gap_max},
        "ledger_residual_max_abs_m3": rows.iter().map(|s| s.residual_m3.abs()).fold(0.0, f64::max),
        "reservoir_residual_max_abs_m3": rows.iter().map(|s| s.reservoir_residual_m3.abs()).fold(0.0, f64::max),
        "total_water_change_m3": last.total_m3 - rows[0].total_m3,
        "rain_mm": {
            "total": last.rain_mm,
            "before_dry": dry_spans.first().and_then(|&(a, _)| rows.iter().rev().find(|s| s.days <= a)).map(|s| s.rain_mm),
            "in_dry": dry_spans.first().map(|&(a, b)| {
                let at = |d: f64| rows.iter().rev().find(|s| s.days <= d).map_or(0.0, |s| s.rain_mm);
                at(b) - at(a)
            }),
            "evap_mm": last.evap_mm,
            "transp_mm": last.transp_mm,
        },
        "phases": phases,
        "wall_s": began.elapsed().as_secs_f64(),
    });
    println!("ARM {arm} SUMMARY {}", serde_json::to_string(&summary).unwrap());
    (rows, dry_spans, summary)
}

fn drawdown_main(args: &[String]) {
    let out = PathBuf::from(arg(args, "out=").expect("out=DIR"));
    let save = PathBuf::from(arg(args, "load=").expect("load=SAVE_DIR"));
    let threads: usize = num(args, "threads=", 8);
    let sample_game_min: f64 = num(args, "sample_game_min=", 15.0);
    let extra_days: f64 = num(args, "extra_days=", 3.0);
    let max_days: f64 = num(args, "max_days=", 12.0);
    let arms: Vec<String> = arg(args, "arms=").unwrap_or("drawdown,off").split(',').map(String::from).collect();
    std::fs::create_dir_all(&out).unwrap();
    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    cubarium_voxel::water::prepare_pool(threads);
    println!("DRAWDOWN threads={threads} arms={arms:?} CUBARIUM_WATER_GPU={:?} CUBARIUM_GPU={:?}", std::env::var("CUBARIUM_WATER_GPU").ok(), std::env::var("CUBARIUM_GPU").ok());
    let mut runs = Vec::new();
    for arm in &arms {
        runs.push((arm.clone(), drawdown_arm(&save, arm, &out, threads, sample_game_min, extra_days, max_days)));
    }
    let colour = |arm: &str, k: usize| -> [u8; 3] {
        match (arm, k) {
            ("drawdown", 0) => [90, 170, 255],
            ("drawdown", 1) => [120, 235, 160],
            ("drawdown", _) => [255, 200, 80],
            (_, 0) => [120, 120, 170],
            (_, 1) => [110, 150, 120],
            (_, _) => [170, 140, 90],
        }
    };
    let series = |f: &dyn Fn(&Sample) -> f64, k: usize, what: &str| -> Vec<(String, [u8; 3], Vec<(f64, f64)>)> {
        runs.iter().map(|(arm, (rows, _, _))| (format!("{} {what}", arm.to_uppercase()), colour(arm, k), rows.iter().map(|s| (s.days, f(s))).collect())).collect()
    };
    let mut levels = series(&|s| s.lake_surface_m, 0, "LAKE");
    levels.extend(series(&|s| s.head_m, 1, "TABLE"));
    let panels = vec![
        ("LAKE SURFACE AND WATER TABLE (M ABOVE Y=0)", levels),
        ("CORE RESERVOIR (M3)", series(&|s| s.reservoir_m3, 2, "RESERVOIR")),
        ("RAIN SINCE THE START (MM OVER THE MAP)", series(&|s| s.rain_mm, 0, "RAIN")),
        ("TICK TIME, MEAN PER 15 GAME MIN (MS)", series(&|s| s.tick_ms_mean, 0, "MS")),
    ];
    let dry = runs.first().map(|(_, (_, d, _))| d.clone()).unwrap_or_default();
    render_plot(&panels, &dry, "THE LAKE THROUGH A DRY SEASON - WORLD 6 KEPT, WATER ONLY", &out.join("levels.png"));
    let all: serde_json::Map<String, serde_json::Value> = runs.iter().map(|(a, (_, _, s))| (a.clone(), s.clone())).collect();
    std::fs::write(out.join("summary.json"), serde_json::to_string_pretty(&all).unwrap()).unwrap();
    println!("DRAWDOWN done -> {}", out.display());
}
