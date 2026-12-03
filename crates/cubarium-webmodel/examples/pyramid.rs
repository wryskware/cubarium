//! **PYRAMID**: what a world of a given size can carry at each level (plants, plant-eaters,
//! hunters), and the founding roster against it. No simulation is run.
//!
//! ```text
//! pyramid config=FILE [set=PATH=VALUE ...] [census=FILE [from=MIN] [to=MIN]]
//!         [vitals=FILE ...] [vitals_from=MIN] [land=M2] [band_low=F] [band_tall=F]
//!         [edible=F] [carcass_reserve=F] [effort=F]
//! ```
//!
//! - `config=FILE` and `set=`: resolved as the simulation resolves them
//!   (`Params::resolve_over` the code defaults, through [`config::load`]).
//! - `census=FILE`: a `voxel_census` table. The code cannot give a grown world's
//!   production without a run, so the plant figures are measured over `from`..`to`
//!   (minutes; default the file's last hour) and rescaled to this preset's land area when
//!   the census is of another world size. Without a census only the code's design ceiling
//!   is printed and no capacity can be computed.
//! - `vitals=FILE` (any number, pooled): a vitals table (`vitals.csv`); each lineage's
//!   measured running cost per adult-equivalent body and its awake share, from
//!   `vitals_from` (minutes, default 0) on. Without it the cost is the config's at the
//!   world's daylight share awake and `effort` (default 0.3, eco_lint's) of cruise motor.
//! - `land=M2`: the dry support area to use (default: the census's support faces, scaled by
//!   footprint when the census is of another size; else the footprint).
//! - `band_low`, `band_tall`: the shares of leaf built inside the frondgrazer's and the
//!   loftstrider's mouth bands. The census has no band split; the defaults are the measured
//!   terrarium four-hour split in design/7_Research/grazer-budget-2026-12-03.md (33.10 and
//!   13.19 of 51.44 kg/h).
//! - `edible`: share of a carcass a hunter eats (no parameter: the sim turns the whole
//!   corpse into carrion; default 1).
//! - `carcass_reserve`: share of the reserve cap a killed body carries (default 0.5).
//!
//! The arithmetic is [`cubarium_webmodel::pyramid`]; this file reads the inputs and prints.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cubarium_voxel_fauna::{BirthMode, Food, Founder, Founding};
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::params::Params;
use cubarium_webmodel::fauna::{config, laws};
use cubarium_webmodel::lint::{display_founder, AuditReport};
use cubarium_webmodel::pyramid as py;

fn arg(args: &[String], k: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(k).map(str::to_string))
}

fn args_all(args: &[String], k: &str) -> Vec<String> {
    args.iter().filter_map(|a| a.strip_prefix(k).map(str::to_string)).collect()
}

fn num_arg(args: &[String], k: &str, default: f64) -> f64 {
    arg(args, k).map_or(default, |s| s.parse().unwrap_or_else(|_| die(&format!("{k}{s}: not a number"))))
}

fn die(msg: &str) -> ! {
    eprintln!("pyramid: {msg}");
    std::process::exit(1);
}

/// A CSV table by column name. The census's water-ledger column holds JSON with commas,
/// so a row is only read up to that column; every column used here comes before it.
struct Table {
    cols: BTreeMap<String, usize>,
    rows: Vec<Vec<String>>,
}

impl Table {
    fn read(path: &Path) -> Table {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| die(&format!("{}: {e}", path.display())));
        let mut lines = text.lines();
        let head: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
        let cut = head.iter().position(|c| *c == "water_ledger_json").unwrap_or(head.len());
        let cols = head[..cut].iter().enumerate().map(|(i, c)| ((*c).to_string(), i)).collect();
        let rows = lines.map(|l| l.split(',').take(cut).map(str::to_string).collect()).collect();
        Table { cols, rows }
    }
    fn get(&self, row: &[String], col: &str) -> f64 {
        let i = *self.cols.get(col).unwrap_or_else(|| die(&format!("no column {col}")));
        row.get(i).and_then(|s| s.parse().ok()).unwrap_or(0.0)
    }
    fn text<'a>(&self, row: &'a [String], col: &str) -> &'a str {
        self.cols.get(col).and_then(|&i| row.get(i)).map_or("", String::as_str)
    }
}

/// The foods the levels are drawn on.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Level {
    LeafLow,
    LeafTall,
    Fruit,
    Nectar,
    Litter,
    Caps,
    Film,
    Hunter,
}

impl Level {
    const PLANT: [Level; 7] =
        [Level::LeafLow, Level::LeafTall, Level::Fruit, Level::Nectar, Level::Litter, Level::Caps, Level::Film];
    fn name(self) -> &'static str {
        match self {
            Level::LeafLow => "leaf, low band",
            Level::LeafTall => "leaf, tall band",
            Level::Fruit => "fruit",
            Level::Nectar => "nectar",
            Level::Litter => "litter (leaf fall)",
            Level::Caps => "glowcap caps",
            Level::Film => "glassfilm",
            Level::Hunter => "prey",
        }
    }
    fn food(self) -> Food {
        match self {
            Level::LeafLow | Level::LeafTall => Food::Foliage,
            Level::Fruit => Food::Fruit,
            Level::Nectar => Food::Nectar,
            Level::Litter => Food::Litter,
            Level::Caps => Food::CapTissue,
            Level::Film => Food::Film,
            Level::Hunter => Food::Carrion,
        }
    }
}

/// The level a lineage lives on: its main food (eco_lint's primary food, with leaf split by
/// the mouth band).
fn level_of(f: Founder) -> Option<Level> {
    Some(match f {
        Founder::Browser => Level::LeafLow,
        Founder::Loftstrider => Level::LeafTall,
        Founder::Bellwing => Level::Nectar,
        Founder::Seedporter => Level::Fruit,
        Founder::Capgnawer => Level::Caps,
        Founder::Blind => Level::Litter,
        Founder::RippleSnail => Level::Film,
        Founder::Lanternjaw | Founder::Chorister => Level::Hunter,
        Founder::Colony | Founder::Colonist => return None,
    })
}

/// One lineage's yearly budget per adult body.
struct Lineage {
    f: Founder,
    level: Level,
    body_max: f64,
    carcass: f64,
    awake: f64,
    awake_basis: &'static str,
    spend_config: f64,
    spend_measured: Option<f64>,
    spend: f64,
    young: f64,
    young_cost: f64,
    food_yield: f64,
    swallowed: f64,
    removal: f64,
    spill: f64,
    per_event: f64,
    pregnancy_h: f64,
    interval_h: f64,
    first_breed_h: Option<f64>,
    life_h: f64,
    founding: f64,
    founding_note: String,
    prey: Vec<Founder>,
}

/// Measured running cost per adult-equivalent body-second (kg per second of one body at
/// full size: spend over body-seconds weighted by size, body / body_max) and the awake
/// share, by lineage, pooled over the vitals files from `from_min` on.
fn read_vitals(paths: &[String], from_min: f64) -> BTreeMap<String, (f64, f64, f64)> {
    // lineage -> [spend, body-seconds x size, awake body-seconds, body-seconds]
    let mut acc: BTreeMap<String, [f64; 4]> = BTreeMap::new();
    for p in paths {
        let t = Table::read(Path::new(p));
        for row in &t.rows {
            if t.get(row, "minute") < from_min {
                continue;
            }
            let e = acc.entry(t.text(row, "lineage").to_string()).or_default();
            e[0] += t.get(row, "upkeep_organic") + t.get(row, "motor_organic");
            e[1] += t.get(row, "body_s") * t.get(row, "size_mean");
            e[2] += t.get(row, "awake_body_s");
            e[3] += t.get(row, "body_s");
        }
    }
    acc.into_iter()
        .filter(|(_, e)| e[1] > 0.0 && e[3] > 0.0)
        .map(|(k, e)| (k, (e[0] / e[1], e[2] / e[3], e[3])))
        .collect()
}

/// Production by food from a census window, kg per second, with each figure's basis.
struct Production {
    per_s: BTreeMap<Level, f64>,
    basis: BTreeMap<Level, String>,
    fixed_per_s: f64,
    leaf_per_s: f64,
    land_m2: f64,
    floor_m2: f64,
    lake_m2: f64,
    window: (f64, f64),
    /// Leaf eaten by every animal, and by bellwing larvae alone, kg per second.
    leaf_eaten_per_s: f64,
    larva_leaf_per_s: f64,
    /// Living bodies of each lineage at the window's end (`founders_<lineage>`), by index.
    alive: [f64; Founder::COUNT],
}

fn read_census(path: &Path, from: Option<f64>, to: Option<f64>, p: &Params, band: (f64, f64)) -> Production {
    let t = Table::read(path);
    let last = t.rows.last().unwrap_or_else(|| die("empty census"));
    let t1 = to.unwrap_or_else(|| t.get(last, "sim_min"));
    let t0 = from.unwrap_or(t1 - 60.0);
    let at = |m: f64| {
        t.rows.iter().min_by(|a, b| (t.get(a, "sim_min") - m).abs().total_cmp(&(t.get(b, "sim_min") - m).abs())).unwrap()
    };
    let (a, b) = (at(t0), at(t1));
    let (m0, m1) = (t.get(a, "sim_min"), t.get(b, "sim_min"));
    let dt = (m1 - m0) * 60.0;
    if !(dt > 0.0) {
        die("census window is empty");
    }
    let d = |c: &str| (t.get(b, c) - t.get(a, c)) / dt;
    let window: Vec<&Vec<String>> =
        t.rows.iter().filter(|r| (m0..=m1).contains(&t.get(r, "sim_min"))).collect();
    let mean = |c: &str| window.iter().map(|r| t.get(r, c)).sum::<f64>() / window.len() as f64;
    let flora = p.flora_for_world();
    let clocks = p.world.ecology_clocks();
    let voxel = t.get(b, "voxel_m");
    let mut per_s = BTreeMap::new();
    let mut basis = BTreeMap::new();
    let leaf = d("leaf_produced");
    per_s.insert(Level::LeafLow, leaf * band.0);
    per_s.insert(Level::LeafTall, leaf * band.1);
    basis.insert(Level::LeafLow, format!("measured leaf built (census leaf_produced) x band_low {:.3}", band.0));
    basis.insert(Level::LeafTall, format!("measured leaf built x band_tall {:.3}", band.1));
    // Fruit: stands' fruit made, by species, plus the vines' fruit set (the census's set
    // total, stands and vines together, less the stands' set).
    let stands = [Species::Bloomcrown, Species::Lanternberry, Species::Vaulttree];
    let made: f64 = stands.iter().map(|s| d(&format!("{}_fruit_made", s.name()))).sum();
    let stand_set: f64 = stands.iter().map(|s| d(&format!("{}_fruit_set", s.name()))).sum();
    let vine_set = (d("fruit_set_floor") + d("fruit_set_visited") - stand_set).max(0.0);
    per_s.insert(Level::Fruit, made + vine_set);
    basis.insert(Level::Fruit, format!(
        "measured: stands' fruit made {:.1} + vines' fruit set {:.1} kg/h", made * 3600.0, vine_set * 3600.0));
    // Nectar: no census ledger. Stands in flower (mean over the window) at the config's
    // nectar_per_s while the sun is up, plus every covered vine face at its long-run rate.
    let bloom = mean("bloomcrown_in_flower") * flora.species(Species::Bloomcrown).nectar_per_s;
    let lantern = mean("lanternberry_in_flower") * flora.species(Species::Lanternberry).nectar_per_s;
    let vine = mean("vine_faces") * flora.latticevine.nectar_per_face_s;
    per_s.insert(Level::Nectar, (bloom + lantern) * clocks.daylight + vine);
    basis.insert(Level::Nectar, format!(
        "census flowering stands x config nectar_per_s x daylight {:.2} + vine faces x nectar_per_face_s (stands {:.2}, vines {:.2} kg/h)",
        clocks.daylight, (bloom + lantern) * clocks.daylight * 3600.0, vine * 3600.0));
    // Litter: the leaf mass balance, leaf built less leaf eaten less the change in standing
    // foliage (dead wood, roots and whole dead stands are left out).
    let fall = (leaf - d("leaf_eaten") - d("standing_foliage")).max(0.0);
    per_s.insert(Level::Litter, fall);
    basis.insert(Level::Litter, "measured leaf fall: leaf built - leaf eaten - change in standing foliage".into());
    // Caps: the standing caps (mean) turned over at the glowcap's senescence (steady state).
    let caps = mean("gc_foliage") * flora.glowcap.senescence;
    per_s.insert(Level::Caps, caps);
    basis.insert(Level::Caps, format!(
        "census standing caps {:.1} kg x config glowcap senescence {:.3e}/s (turnover at steady state)",
        mean("gc_foliage"), flora.glowcap.senescence));
    // Film: the lake area at the film's best logistic yield, growth x capacity / 4 while lit.
    let lake = mean("lake_m2");
    let film_m2_s = flora.film_growth_per_s * flora.film_capacity_per_m2 / 4.0 * clocks.daylight;
    per_s.insert(Level::Film, lake * film_m2_s);
    basis.insert(Level::Film, format!(
        "census lake {lake:.0} m2 x config film growth x capacity / 4 x daylight (best logistic yield; land film left out)"));
    let support = t.get(b, "support_sites") * voxel * voxel;
    Production {
        per_s,
        basis,
        fixed_per_s: d("fixed_in"),
        leaf_per_s: leaf,
        land_m2: support,
        floor_m2: t.get(b, "floor_area_m2"),
        lake_m2: lake,
        window: (m0, m1),
        leaf_eaten_per_s: d("leaf_eaten"),
        larva_leaf_per_s: d("larva_leaf_eaten"),
        alive: Founder::ALL.map(|f| t.cols.get(&format!("founders_{}", f.name())).map_or(0.0, |_| t.get(b, &format!("founders_{}", f.name())))),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!("usage: pyramid config=FILE [set=PATH=VALUE ...] [census=FILE [from=MIN] [to=MIN]] [vitals=FILE ...] [vitals_from=MIN] [land=M2] [band_low=F] [band_tall=F] [edible=F] [carcass_reserve=F] [effort=F]");
        std::process::exit(2);
    }
    let cfg = arg(&args, "config=").unwrap_or_else(|| die("config=FILE is required"));
    let sets = args_all(&args, "set=");
    let p = config::load(&PathBuf::from(&cfg), &sets).unwrap_or_else(|e| die(&e));
    let clocks = p.world.ecology_clocks();
    let year_s = clocks.bio_year_s;
    let year_h = year_s / 3600.0;
    let w = &p.world;
    let footprint = f64::from(w.width) * f64::from(w.depth) * w.voxel_m * w.voxel_m;
    let band = (num_arg(&args, "band_low=", 33.10 / 51.44), num_arg(&args, "band_tall=", 13.19 / 51.44));
    let edible = num_arg(&args, "edible=", 1.0);
    let carcass_reserve = num_arg(&args, "carcass_reserve=", 0.5);
    let effort = num_arg(&args, "effort=", 0.3);

    println!("=== PYRAMID: {cfg} {} ===", sets.join(" "));
    println!(
        "World {} x {} x {} at {} m: footprint {:.0} m2 ({:.0} m x {:.0} m). Year {:.0} world days = {:.1} h; day {:.0} min, daylight {:.2}; p_world {}.",
        w.width, w.height, w.depth, w.voxel_m, footprint,
        f64::from(w.width) * w.voxel_m, f64::from(w.depth) * w.voxel_m,
        year_s / clocks.day_s, year_h, clocks.day_s / 60.0, clocks.daylight, clocks.p_world
    );

    // ---- Level 0: plants.
    let prod = arg(&args, "census=").map(|c| {
        let from = arg(&args, "from=").map(|s| s.parse().unwrap_or_else(|_| die("from=")));
        let to = arg(&args, "to=").map(|s| s.parse().unwrap_or_else(|_| die("to=")));
        (c.clone(), read_census(Path::new(&c), from, to, &p, band))
    });
    let (land, land_basis, scale) = match (&prod, arg(&args, "land=")) {
        (_, Some(l)) => {
            let l: f64 = l.parse().unwrap_or_else(|_| die("land="));
            let s = prod.as_ref().map_or(1.0, |(_, c)| l / c.land_m2);
            (l, "given (land=)".to_string(), s)
        }
        (Some((_, c)), None) if (c.floor_m2 - footprint).abs() < 1.0 => {
            (c.land_m2, "the census's support faces (same world size)".to_string(), 1.0)
        }
        (Some((_, c)), None) => {
            let l = footprint * c.land_m2 / c.floor_m2;
            (l, format!("footprint x the census world's support faces over its floor ({:.0} / {:.0} m2)", c.land_m2, c.floor_m2), l / c.land_m2)
        }
        (None, None) => (footprint, "footprint (no census)".to_string(), 1.0),
    };
    println!("Ground: {land:.0} m2 of dry support, basis: {land_basis}.");

    println!("\n## 1. Plants");
    println!("Design ceiling (code: flora derive, Earth NPP x p_world {}), kg dry per m2 of a species' cover per year:", clocks.p_world);
    let mut line = String::from(" ");
    for s in Species::ALL {
        if let Some(spec) = cubarium_voxel_flora::derive::photo_spec(s) {
            line += &format!(" {} {:.1}", s.name(), spec.earth_npp_kg_m2_yr * clocks.p_world);
        }
    }
    println!("{line}");
    println!(
        "  Whole ground under springturf at its ceiling: {:.0} kg a year ({:.0} kg/h). Fruit and nectar ceilings are per m2 of crown (bloomcrown {:.1}/{:.2}, lanternberry {:.1}/{:.2}, vaulttree fruit {:.2}).",
        land * 1.5 * clocks.p_world, land * 1.5 * clocks.p_world / year_h,
        0.16 * clocks.p_world, 0.030 * clocks.p_world, 0.22 * clocks.p_world, 0.015 * clocks.p_world, 0.04 * clocks.p_world
    );
    let mut production: BTreeMap<Level, f64> = BTreeMap::new();
    if let Some((path, c)) = &prod {
        println!(
            "Measured: {path}, minutes {:.0}-{:.0} (its land {:.0} m2, floor {:.0} m2, lake {:.0} m2), scaled x{scale:.3} to this ground.",
            c.window.0, c.window.1, c.land_m2, c.floor_m2, c.lake_m2
        );
        println!(
            "  Fixed by plants {:.0} kg/h, leaf built {:.0} kg/h (this ground: {:.0} and {:.0} kg/h).",
            c.fixed_per_s * 3600.0, c.leaf_per_s * 3600.0, c.fixed_per_s * 3600.0 * scale, c.leaf_per_s * 3600.0 * scale
        );
        println!(
            "  Eaten by animals {:.1} kg/h of leaf, of which bellwing larvae {:.1} kg/h (census leaf_eaten, larva_leaf_eaten).",
            c.leaf_eaten_per_s * 3600.0, c.larva_leaf_per_s * 3600.0
        );
        println!("  {:<20} {:>9} {:>11}  basis", "food", "kg/h", "kg/year");
        for l in Level::PLANT {
            let y = c.per_s[&l] * scale * year_s;
            production.insert(l, y);
            println!("  {:<20} {:>9.1} {:>11.0}  {}", l.name(), y / year_h, y, c.basis[&l]);
        }
    } else {
        println!("No census: production by food needs a run (census=FILE).");
    }

    // ---- Level 1 and 2 per lineage.
    let vitals_paths = args_all(&args, "vitals=");
    let vitals = read_vitals(&vitals_paths, num_arg(&args, "vitals_from=", 0.0));
    let land_scale = if p.fauna.founding.reference_land_m2 > 0.0 { land / p.fauna.founding.reference_land_m2 } else { 1.0 };
    let audit = cubarium_webmodel::lint::audit_params(&p, "pyramid");
    let mut rows: Vec<Lineage> = Vec::new();
    for f in Founder::ALL {
        let Some(level) = level_of(f) else { continue };
        let ph = p.fauna.founder(f);
        let sc = &ph.core;
        let r = sc.reproduction;
        let body = sc.body_max;
        let food = if level == Level::Hunter { Food::Carrion } else { level.food() };
        let (spend_measured, awake, awake_basis) = match vitals.get(f.name()) {
            Some(&(per_body_s, awake, _)) => (Some(per_body_s * year_s), awake, "measured"),
            None => (None, clocks.daylight, "daylight"),
        };
        let spend_config = (laws::upkeep_per_s(ph, body, awake) + laws::motor_per_s(ph, body, awake, effort)) * year_s;
        let spend = spend_measured.unwrap_or(spend_config);
        // Young: eco_lint's reading of the reproduction settings; a pack has one breeder
        // and its litter rule (up to pack.litter_size_max).
        let is_egg = r.mode == BirthMode::Eggs || f == Founder::Bellwing;
        let (per_event, breeders) = match ph.pack {
            Some(k) => (f64::from(k.litter_size_max), 1.0 / k.pack_size.max(1) as f64),
            None if is_egg => (f64::from(r.clutch_max.max(r.clutch_size).max(1)), 1.0),
            None => (f64::from(r.young_per_birth.max(1)), 1.0),
        };
        let pregnancy = if r.mode == BirthMode::Gestation { r.gestation_s } else { 0.0 };
        let cycle = pregnancy + r.birth_interval_s + r.surplus_hold_s;
        let young = if r.breeds { py::young_per_adult_year(year_s, r.litters_per_year, per_event, cycle, breeders) } else { 0.0 };
        let unit = if is_egg { r.egg_organic } else { sc.birth_cost };
        let young_cost = young * unit;
        let food_yield = ph.yield_for(food);
        let swallowed = py::swallowed_need(spend, young_cost, food_yield);
        let spill = if level == Level::Hunter { 0.0 } else { ph.bite_spill_fraction };
        let removal = py::removal_need(swallowed, spill);
        let first_breed_h = first_breed_hours(&audit, f, food);
        let count = ph.founding_count;
        let scaled = if ph.founding_per_world { count as f64 } else if count == 0 { 0.0 } else { ((count as f64 * land_scale).round()).max(1.0) };
        let (founding, founding_note) = match ph.founding {
            Founding::Pack => {
                let k = ph.pack.map_or(1, |k| k.pack_size);
                (scaled * k as f64, format!("{scaled:.0} pack(s) of {k}{}", if ph.founding_per_world { ", per world" } else { "" }))
            }
            Founding::Clutches => (scaled * per_event, format!("{scaled:.0} clutches x {per_event:.0} eggs")),
            _ => (scaled, if ph.founding_per_world { "per world".into() } else { format!("{count} x land {land_scale:.2}") }),
        };
        let mut prey: Vec<Founder> = ph.hunter.map_or(Vec::new(), |h| {
            Founder::ALL.into_iter().filter(|q| h.prey[q.index()] && *q != f).collect()
        });
        if ph.catch_bellwings && !prey.contains(&Founder::Bellwing) {
            prey.push(Founder::Bellwing);
        }
        rows.push(Lineage {
            f,
            level,
            body_max: body,
            carcass: body + carcass_reserve * sc.reserve_of(body),
            awake,
            awake_basis,
            spend_config,
            spend_measured,
            spend,
            young,
            young_cost,
            food_yield,
            swallowed,
            removal,
            spill,
            per_event,
            pregnancy_h: if r.mode == BirthMode::Gestation { r.gestation_s / 3600.0 } else { r.incubation_s / 3600.0 },
            interval_h: r.birth_interval_s / 3600.0,
            first_breed_h,
            life_h: sc.lifespan_median_s / 3600.0,
            founding,
            founding_note,
            prey,
        });
    }

    println!("\n## 2. Each lineage, per adult body per year ({year_h:.1} h)");
    println!("spend = upkeep + movement (measured from vitals where given, else config at the awake share and effort {effort}); young = greatest young per adult a year (litters x young, one breeder per pack); need = (spend + young x birth package) / yield; take = need / (1 - bite spill). carcass = body_max + {carcass_reserve} x reserve cap.");
    println!(
        "  {:<15} {:>7} {:>7} {:>6} {:>9} {:>9} {:>6} {:>8} {:>8} {:>8} {:>6} {:>6} {:>6} {:>6} {:>7} {:>6}  {}",
        "lineage", "body", "carcass", "awake", "spend.cfg", "spend.mes", "yield", "need", "take", "young/a", "n/ev", "preg.h", "int.h", "1st.h", "life.h", "found", "founding"
    );
    for l in &rows {
        println!(
            "  {:<15} {:>7.3} {:>7.3} {:>4.2}{} {:>9.3} {:>9} {:>6.2} {:>8.3} {:>8.3} {:>8.2} {:>6.0} {:>6.2} {:>6.2} {:>6} {:>7.1} {:>6.0}  {} ({} {})",
            display_founder(l.f), l.body_max, l.carcass, l.awake, if l.awake_basis == "measured" { "m" } else { "d" },
            l.spend_config, l.spend_measured.map_or("-".into(), |s| format!("{s:.3}")), l.food_yield, l.swallowed, l.removal,
            l.young, l.per_event, l.pregnancy_h, l.interval_h,
            l.first_breed_h.map_or("-".into(), |h| format!("{h:.1}")), l.life_h, l.founding, l.founding_note,
            Level::name(l.level), if l.spill > 0.0 { format!("spill {:.2}", l.spill) } else { String::new() }
        );
    }

    if production.is_empty() {
        return;
    }

    // ---- Level 1: plant-eaters.
    let shares1 = [0.1, 0.2, 0.3];
    let mut cap20: BTreeMap<usize, f64> = BTreeMap::new();
    println!("\n## 3a. Plant-eaters: bodies a food supports if the lineage takes 10/20/30 % of its yearly production (production / take per body)");
    println!("  {:<15} {:<20} {:>10} {:>8} {:>8} {:>8} {:>8} {:>7}  {}", "lineage", "food", "kg/year", "take", "10%", "20%", "30%", "found", "verdict");
    let mut flags: Vec<(f64, String)> = Vec::new();
    for l in rows.iter().filter(|l| l.level != Level::Hunter) {
        let prodn = production[&l.level];
        let k: Vec<f64> = shares1.iter().map(|&s| py::bodies_supported(prodn, s, l.removal)).collect();
        cap20.insert(l.f.index(), k[1]);
        let verdict = verdict(l.founding, k[2], k[1], "30 %", &mut flags, display_founder(l.f), "its food");
        println!(
            "  {:<15} {:<20} {:>10.0} {:>8.3} {:>8.1} {:>8.1} {:>8.1} {:>7.0}  {verdict}",
            display_founder(l.f), l.level.name(), prodn, l.removal, k[0], k[1], k[2], l.founding
        );
    }

    // ---- Level 2: hunters (and the seedporter as a hunter of its prey).
    let shares2 = [0.1, 0.25, 0.5];
    println!("\n## 3b. Hunters: bodies the prey's yearly yield supports if hunters take 10/25/50 % of it");
    println!("prey yield = prey adults x young per adult a year x carcass x edible {edible} (a ceiling: every young grows up). Prey adults at their 20 % capacity (3a) and at founding.");
    let by_f: BTreeMap<usize, &Lineage> = rows.iter().map(|l| (l.f.index(), l)).collect();
    for h in rows.iter().filter(|l| !l.prey.is_empty()) {
        let hunter_need = py::swallowed_need(h.spend, h.young_cost, p.fauna.founder(h.f).yield_for(Food::Carrion));
        println!(
            "  {} (need {:.2} kg carrion a year each{}; founding {:.0}):",
            display_founder(h.f), hunter_need,
            if h.level == Level::Hunter { "" } else { ", as if it lived on prey alone" }, h.founding
        );
        let same_world = prod.as_ref().is_some_and(|(_, c)| (c.floor_m2 - footprint).abs() < 1.0);
        for (tag, basis) in [("prey at capacity", 0), ("prey at founding", 1), ("prey as counted at the census end", 2)] {
            if basis == 2 && !same_world {
                continue;
            }
            let at_cap = basis == 0;
            let mut total = 0.0;
            let mut parts = Vec::new();
            for q in &h.prey {
                let Some(pl) = by_f.get(&q.index()) else { continue };
                let n = match basis {
                    0 => cap20.get(&q.index()).copied().unwrap_or(pl.founding),
                    1 => pl.founding,
                    _ => prod.as_ref().map_or(0.0, |(_, c)| c.alive[q.index()]),
                };
                let y = py::prey_yield(n, pl.young, pl.carcass, edible);
                total += y;
                parts.push(format!("{} {:.0} x {:.2} x {:.3} = {:.0}", display_founder(*q), n, pl.young, pl.carcass, y));
            }
            let k: Vec<f64> = shares2.iter().map(|&s| py::bodies_supported(total, s, hunter_need)).collect();
            println!(
                "    {tag}: yield {total:.0} kg/yr ({}) -> {:.1} / {:.1} / {:.1} hunters",
                parts.join("; "), k[0], k[1], k[2]
            );
            if at_cap || h.level == Level::Hunter {
                let v = verdict(h.founding, k[2], k[1], "50 %", &mut flags, display_founder(h.f), tag);
                println!("      verdict: {v}");
            }
        }
    }

    // ---- The Veilhound's three ways out.
    if let (Some(vh), Some(fg)) = (by_f.get(&Founder::Chorister.index()), by_f.get(&Founder::Browser.index())) {
        let vh_yield = p.fauna.founder(Founder::Chorister).yield_for(Food::Carrion);
        let vh_need = py::swallowed_need(vh.spend, vh.young_cost, vh_yield);
        let fg_cap = cap20.get(&Founder::Browser.index()).copied().unwrap_or(0.0);
        println!("\n## 4. The Veilhound on frondgrazers alone (need {vh_need:.2} kg a year each; frondgrazer {:.2} young a year, carcass {:.2} kg)", fg.young, fg.carcass);
        for pack in [2.0, 4.0] {
            let herds: Vec<String> = shares2.iter()
                .map(|&s| format!("{:.0}", py::herd_for_hunters(pack, vh_need, s, fg.young, fg.carcass, edible)))
                .collect();
            println!("  (a) herd that sustains a pack of {pack:.0} at 10/25/50 % of its yield: {}", herds.join(" / "));
        }
        println!("      the frondgrazers' own 20 % capacity: {fg_cap:.0}; founded: {:.0}; Veilhounds founded: {:.0}", fg.founding, vh.founding);
        let herd = py::herd_for_hunters(vh.founding, vh_need, 0.25, fg.young, fg.carcass, edible);
        if let Some(x) = py::excess(herd, fg_cap) {
            flags.push((x, format!(
                "Veilhound on frondgrazers: {:.0} hounds at 25 % of the herd's yield need a herd of {herd:.0} against the herd's 20 % capacity {fg_cap:.1}",
                vh.founding)));
        }
        for (tag, n) in [("at capacity", fg_cap), ("at founding", fg.founding)] {
            let y = py::prey_yield(n, fg.young, fg.carcass, edible);
            let allowed: Vec<String> = shares2.iter()
                .map(|&s| {
                    let a = py::affordable_spend(y, s, 4.0, vh_yield, vh.young_cost);
                    format!("{a:.1} kg ({:.2}x today)", a / vh.spend)
                })
                .collect();
            println!("  (b) spend a year each a herd {tag} ({n:.0}) allows a pack of 4 at 10/25/50 %: {}; today {:.1} kg", allowed.join(" / "), vh.spend);
        }
        let pack_h = 4.0 * vh_need / year_h;
        println!("  (c) a pack of 4 eats {pack_h:.2} kg an hour while it stays; per hour of visit, the herd needs to regrow it:");
        for herd in [10.0, 20.0, 40.0, 80.0] {
            let rec = py::recovery_hours(pack_h, herd, fg.young, fg.carcass * edible, year_h);
            println!("      herd {herd:.0}: {rec:.2} h of recovery per hour of visit (a one-day visit, {:.1} h: {:.2} h)", clocks.day_s / 3600.0, rec * clocks.day_s / 3600.0);
        }
        if let Some(bw) = by_f.get(&Founder::Bellwing.index()) {
            println!(
                "  On bellwings alone the pack of 4 would need {:.0} bellwings an hour ({:.0} a world day; carcass {:.4} kg).",
                pack_h / (bw.carcass * edible), pack_h / (bw.carcass * edible) * clocks.day_s / 3600.0, bw.carcass
            );
        }
    }

    // ---- The roster against it.
    println!("\n## 5. Over capacity (founding / capacity at the middle share; > 1 breaks the level)");
    flags.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (x, s) in &flags {
        println!("  x{x:.1}  {s}");
    }
    if flags.is_empty() {
        println!("  none");
    }
}

/// Hours from a newborn to breeding size on its main food (eco_lint's full-gut, no-walk
/// growth; `None` when it stalls).
fn first_breed_hours(report: &AuditReport, f: Founder, food: Food) -> Option<f64> {
    let name = display_founder(f);
    report.diets.iter().find(|d| d.lineage == name && d.food == food.name()).and_then(|d| d.hours_to_breed)
}

/// Classify a founding count against capacity at the upper and middle shares, pushing a
/// flag when it is over the middle one.
fn verdict(found: f64, upper: f64, middle: f64, upper_name: &str, flags: &mut Vec<(f64, String)>, who: &str, against: &str) -> String {
    match py::excess(found, middle) {
        None => "within".into(),
        Some(x) => {
            let over_upper = py::excess(found, upper).map_or(String::new(), |y| format!(", x{y:.1} over even {upper_name}"));
            flags.push((x, format!("{who}: founded {found:.0} against {middle:.1} ({against}){over_upper}")));
            format!("OVER x{x:.1}{over_upper}")
        }
    }
}
