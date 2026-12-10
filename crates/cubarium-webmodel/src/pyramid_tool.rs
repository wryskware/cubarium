//! **The food pyramid tool's readers** (`examples/pyramid.rs`): the census window, the
//! pooled vitals, the ground a census's production is rescaled to and the founding counts
//! against land. The arithmetic they feed is [`crate::pyramid`]; the example only prints.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use cubarium_voxel_fauna::{BirthMode, Food, Founder, Founding};
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::params::Params;

/// A CSV table by column name. A quoted cell (the census's water-ledger JSON, with commas
/// and doubled quotes inside) is one cell, so the columns after it read as well.
struct Table {
    cols: BTreeMap<String, usize>,
    rows: Vec<Vec<String>>,
    /// The first column asked for that the table lacks.
    missing: RefCell<Option<String>>,
}

impl Table {
    fn read(path: &Path) -> Result<Table, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Table::parse(&text))
    }
    fn parse(text: &str) -> Table {
        let mut lines = text.lines();
        let head = split_csv(lines.next().unwrap_or_default());
        let cols = head.into_iter().enumerate().map(|(i, c)| (c, i)).collect();
        let rows = lines.map(split_csv).collect();
        Table { cols, rows, missing: RefCell::new(None) }
    }
    /// A number from `row`; 0 when the cell does not parse. A column the table lacks reads
    /// 0 and is reported by [`Table::check`].
    fn get(&self, row: &[String], col: &str) -> f64 {
        let Some(&i) = self.cols.get(col) else {
            self.missing.borrow_mut().get_or_insert_with(|| col.to_string());
            return 0.0;
        };
        row.get(i).and_then(|s| s.parse().ok()).unwrap_or(0.0)
    }
    fn text<'a>(&self, row: &'a [String], col: &str) -> &'a str {
        self.cols.get(col).and_then(|&i| row.get(i)).map_or("", String::as_str)
    }
    /// Optional numeric read: `None` when the table lacks `col` or the cell is blank, without
    /// flagging `self.missing` (used for columns absent in older CSVs or undefined at 0 bodies).
    fn opt_num(&self, row: &[String], col: &str) -> Option<f64> {
        let &i = self.cols.get(col)?;
        let s = row.get(i)?.trim();
        if s.is_empty() { None } else { s.parse().ok() }
    }
    fn check(&self) -> Result<(), String> {
        match self.missing.borrow().as_ref() {
            Some(c) => Err(format!("no column {c}")),
            None => Ok(()),
        }
    }
}

/// One CSV line's cells: a cell in double quotes may hold commas, and `""` inside it is one
/// quote.
fn split_csv(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut cell)),
            _ => cell.push(c),
        }
    }
    out.push(cell);
    out
}

/// The foods the levels are drawn on.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    LeafLow,
    LeafTall,
    LeafAll,
    Fruit,
    Nectar,
    Litter,
    Caps,
    Film,
    Hunter,
}

impl Level {
    pub const PLANT: [Level; 8] =
        [Level::LeafLow, Level::LeafTall, Level::LeafAll, Level::Fruit, Level::Nectar, Level::Litter, Level::Caps, Level::Film];
    pub fn name(self) -> &'static str {
        match self {
            Level::LeafLow => "leaf, low band",
            Level::LeafTall => "leaf, tall band",
            Level::LeafAll => "leaf, all hosts",
            Level::Fruit => "fruit",
            Level::Nectar => "nectar",
            Level::Litter => "litter (leaf fall)",
            Level::Caps => "glowcap caps",
            Level::Film => "glassfilm",
            Level::Hunter => "prey",
        }
    }
    pub fn food(self) -> Food {
        match self {
            Level::LeafLow | Level::LeafTall | Level::LeafAll => Food::Foliage,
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
/// the mouth band). `None` for the colony's castes.
pub fn level_of(f: Founder) -> Option<Level> {
    Some(match f {
        Founder::Browser => Level::LeafLow,
        Founder::Loftstrider => Level::LeafTall,
        Founder::Bellwing => Level::Nectar,
        Founder::Seedporter => Level::Fruit,
        Founder::Capgnawer => Level::Caps,
        Founder::Blind => Level::Litter,
        Founder::RippleSnail => Level::Film,
        Founder::Rimling => Level::LeafAll,
        Founder::Lanternjaw | Founder::Chorister | Founder::Skewgaze => Level::Hunter,
        Founder::Colony | Founder::Colonist => return None,
    })
}

/// The dry support area of a world with no census: its footprint, m².
pub fn footprint_m2(p: &Params) -> f64 {
    let w = &p.world;
    f64::from(w.width) * f64::from(w.depth) * w.voxel_m * w.voxel_m
}

/// One lineage's measured rates, pooled over the vitals files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VitalsRate {
    /// Running cost (upkeep + motor) per adult-equivalent body-second, kg: spend over
    /// body-seconds weighted by size (`body / body_max`).
    pub spend_per_body_s: f64,
    /// Awake body-seconds over body-seconds.
    pub awake: f64,
    /// Body-seconds pooled.
    pub body_s: f64,
}

/// Measured running cost and awake share by lineage, pooled by body-time over the vitals
/// files (`vitals.csv`) from `from_min` on. A lineage with no body-time is left out.
pub fn read_vitals<P: AsRef<Path>>(paths: &[P], from_min: f64) -> Result<BTreeMap<String, VitalsRate>, String> {
    // lineage -> [spend, body-seconds x size, awake body-seconds, body-seconds]
    let mut acc: BTreeMap<String, [f64; 4]> = BTreeMap::new();
    for p in paths {
        let t = Table::read(p.as_ref())?;
        for row in &t.rows {
            if t.get(row, "minute") < from_min {
                t.check()?;
                continue;
            }
            let e = acc.entry(t.text(row, "lineage").to_string()).or_default();
            e[0] += t.get(row, "upkeep_organic") + t.get(row, "motor_organic");
            e[1] += t.get(row, "body_s") * t.get(row, "size_mean");
            e[2] += t.get(row, "awake_body_s");
            e[3] += t.get(row, "body_s");
            t.check()?;
        }
    }
    Ok(acc
        .into_iter()
        .filter(|(_, e)| e[1] > 0.0 && e[3] > 0.0)
        .map(|(k, e)| (k, VitalsRate { spend_per_body_s: e[0] / e[1], awake: e[2] / e[3], body_s: e[3] }))
        .collect())
}

/// Count and dry kg flowing to an eater per second of the census window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CatchRate {
    pub heads_per_s: f64,
    pub organic_per_s: f64,
}

pub const RIMLING_EATERS: [&str; 5] = ["seedporter", "colony", "browser", "skewgaze", "lanternjaw"];

/// Life stocks at the window's end and rates across the window.
#[derive(Clone, Debug, PartialEq)]
pub struct RimlingWindow {
    pub eggs: f64,
    pub young: f64,
    pub landed: f64,
    pub flying: f64,
    /// Dry kg of leaf eaten per second, in stand, vine and field order.
    pub leaf_per_s: [f64; 3],
    pub emergence: CatchRate,
    pub catches: [CatchRate; RIMLING_EATERS.len()],
    pub skewgaze_pairs: f64,
    pub skewgaze_grounds: f64,
    pub skewgaze_nests: f64,
    pub skewgaze_chicks: f64,
    pub skewgaze_deliveries: CatchRate,
}

/// Measured thirst and water flows for one drinking lineage across a census window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineageWaterWindow {
    /// Cumulative water credited from swallowed food over the window (end − start), m³.
    pub food_water_m3: f64,
    /// Cumulative free water drunk over the window (end − start), m³.
    pub drunk_m3: f64,
    /// Thirst deaths over the window (end − start), bodies.
    pub thirst_deaths: f64,
    /// Mean shortfall over living bodies across the window, days of need (`None` if none alive).
    pub thirst_mean_days: Option<f64>,
    /// Maximum shortfall over living bodies across the window, days of need (`None` if none alive).
    pub thirst_max_days: Option<f64>,
    /// Mean living bodies with the `drinking` latch set across the window.
    pub drinking_bodies: f64,
    /// Cumulative cured leaf swallowed over the window (end − start), dry kg.
    pub cured_leaf_eaten_kg: f64,
}

/// Measured world and per-lineage water readouts across a census window.
/// `None` on [`Production::water`] when an older CSV lacks the thirst columns (unknown, never 0).
#[derive(Clone, Debug, PartialEq)]
pub struct WaterWindow {
    /// Duration of the census window in world days (`dt_s / day_s`).
    pub window_days: f64,
    /// Mean cured share (0..1) of springturf stands and field cover (`None` if absent or no turf).
    pub springturf_cured_share: Option<f64>,
    /// Mean drinking-lineage bodies within 4 m (3D straight-line) of free water >= 5 mm (`None` if absent).
    pub drinkers_near_water_4m: Option<f64>,
    /// Per-lineage window water readouts (`None` for lineages without thirst columns in the CSV).
    pub lineages: [Option<LineageWaterWindow>; Founder::COUNT],
}

/// Production by food from a census window, kg per second, with each figure's basis.
#[derive(Clone, Debug)]
pub struct Production {
    pub per_s: BTreeMap<Level, f64>,
    pub basis: BTreeMap<Level, String>,
    pub fixed_per_s: f64,
    pub leaf_per_s: f64,
    /// The census world's dry support (support faces), m².
    pub land_m2: f64,
    pub floor_m2: f64,
    pub lake_m2: f64,
    /// Mean lake volume across the window (`lake_m3`, m³); `None` if the CSV lacks `lake_m3`.
    pub lake_m3: Option<f64>,
    /// Standing glowcap caps, kg, mean over the window's rows.
    pub caps_standing_kg: f64,
    /// The census minutes of the rows the window starts and ends on.
    pub window: (f64, f64),
    /// Leaf eaten by every animal across all hosts, kg per second.
    pub leaf_eaten_per_s: f64,
    /// The vine's contribution to the all-host production and consumption above.
    pub vine_leaf_per_s: f64,
    pub vine_eaten_per_s: f64,
    /// Older census files predate these columns.
    pub rimlings: Option<RimlingWindow>,
    /// Living bodies of each lineage at the window's end (`founders_<lineage>`), by index.
    pub alive: [f64; Founder::COUNT],
    /// Time-integrated living body-days (`∫ founders_<lineage> dt / day_s`) over the window.
    pub body_days: [f64; Founder::COUNT],
    /// Time-weighted mean living bodies (`body_days / window_days`) over the window.
    pub mean_alive: [f64; Founder::COUNT],
    /// Thirst and water readouts over the window (`None` on older CSVs without thirst columns).
    pub water: Option<WaterWindow>,
    /// CENSUS-PLUS: each lineage's food swallowed over the window (`ate_<food>_<lineage>`, dry
    /// kg after spill) per living body-second (all ages: the window's body-days), by
    /// [`Food::index`]. `None` for a census without the columns, a lineage with no body-time
    /// in the window, or a window across a reload (the counters restart at a load).
    pub ate_per_body_s: [Option<[f64; Food::COUNT]>; Founder::COUNT],
    /// The bodies the census founded each lineage with, and what the count is: the bodies
    /// that arrived (`arrival_bodies_<lineage>`, eggs for an egg bank) for a lineage on the
    /// arrival roster, else the living bodies and eggs of the census's founding row (minute
    /// 0). `None` when the census has no arrival columns, or the lineage is off the roster
    /// and the census does not start at a founding.
    pub founded: [Option<(f64, String)>; Founder::COUNT],
}

impl Production {
    /// The window as the tool prints it: `minutes 60-120`.
    pub fn window_label(&self) -> String {
        format!("minutes {:.0}-{:.0}", self.window.0, self.window.1)
    }
}

/// Reads a `voxel_census` table over the rows nearest minutes `from`..`to` (default: the
/// file's last hour). `band` is the leaf shares (low, tall) inside the two mouth bands.
pub fn read_census(path: &Path, from: Option<f64>, to: Option<f64>, p: &Params, band: (f64, f64)) -> Result<Production, String> {
    census_from_table(&Table::read(path)?, from, to, p, band)
}

fn census_from_table(t: &Table, from: Option<f64>, to: Option<f64>, p: &Params, band: (f64, f64)) -> Result<Production, String> {
    let last = t.rows.last().ok_or("empty census")?;
    let t1 = to.unwrap_or_else(|| t.get(last, "sim_min"));
    let t0 = from.unwrap_or(t1 - 60.0);
    let at = |m: f64| {
        t.rows.iter().min_by(|a, b| (t.get(a, "sim_min") - m).abs().total_cmp(&(t.get(b, "sim_min") - m).abs())).unwrap()
    };
    let (a, b) = (at(t0), at(t1));
    let (m0, m1) = (t.get(a, "sim_min"), t.get(b, "sim_min"));
    t.check()?;
    let dt = (m1 - m0) * 60.0;
    if !(dt > 0.0) {
        return Err("census window is empty".into());
    }
    let d = |c: &str| (t.get(b, c) - t.get(a, c)) / dt;
    let window: Vec<&Vec<String>> = t.rows.iter().filter(|r| (m0..=m1).contains(&t.get(r, "sim_min"))).collect();
    let mean = |c: &str| window.iter().map(|r| t.get(r, c)).sum::<f64>() / window.len() as f64;
    let flora = p.flora_for_world();
    let clocks = p.world.ecology_clocks();
    let voxel = t.get(b, "voxel_m");
    let mut per_s = BTreeMap::new();
    let mut basis = BTreeMap::new();
    let leaf = d("leaf_produced");
    let optional = |c: &str| if t.cols.contains_key(c) { d(c) } else { 0.0 };
    let vine_leaf = optional("vine_leaf_produced");
    let vine_eaten = optional("vine_leaf_eaten");
    let stand_field_leaf = leaf - vine_leaf;
    per_s.insert(Level::LeafLow, stand_field_leaf * band.0);
    per_s.insert(Level::LeafTall, stand_field_leaf * band.1);
    per_s.insert(Level::LeafAll, leaf);
    basis.insert(Level::LeafLow, format!("measured stand and field leaf x band_low {:.3}", band.0));
    basis.insert(Level::LeafTall, format!("measured stand and field leaf x band_tall {:.3}", band.1));
    basis.insert(Level::LeafAll, format!("measured stand and field plus vine leaf ({:.1} kg/h vine)", vine_leaf * 3600.0));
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
    let fall = (stand_field_leaf - (d("leaf_eaten") - vine_eaten) - d("standing_foliage")).max(0.0);
    per_s.insert(Level::Litter, fall);
    basis.insert(Level::Litter, "measured stand and field leaf fall: leaf built - leaf eaten - change in standing foliage".into());
    // Caps: the standing caps (mean) turned over at the glowcap's senescence (steady state).
    // The cap mass is `glowcap_caps_kg` (CENSUS-PLUS); an older census has none (its
    // `gc_foliage` is the ground covers' foliage, not caps), and the caps are unknown.
    let (caps_standing, caps_basis) = if t.cols.contains_key("glowcap_caps_kg") {
        let c = mean("glowcap_caps_kg");
        (c, format!(
            "census standing caps (glowcap_caps_kg) {c:.1} kg x config glowcap senescence {:.3e}/s (turnover at steady state)",
            flora.glowcap.senescence))
    } else {
        (f64::NAN, "unknown: this census has no glowcap_caps_kg column (gc_foliage is the ground covers' foliage, not caps)".into())
    };
    per_s.insert(Level::Caps, caps_standing * flora.glowcap.senescence);
    basis.insert(Level::Caps, caps_basis);
    // Film: the lake area at the film's best logistic yield, growth x capacity / 4 while lit.
    let lake = mean("lake_m2");
    let film_m2_s = flora.film_growth_per_s * flora.film_capacity_per_m2 / 4.0 * clocks.daylight;
    per_s.insert(Level::Film, lake * film_m2_s);
    basis.insert(Level::Film, format!(
        "census lake {lake:.0} m2 x config film growth x capacity / 4 x daylight (best logistic yield; land film left out)"));
    let support = t.get(b, "support_sites") * voxel * voxel;
    let window_days = if clocks.day_s > 0.0 { dt / clocks.day_s } else { 0.0 };
    let opt_mean = |col: &str| -> Option<f64> {
        if !t.cols.contains_key(col) {
            return None;
        }
        let (mut sum, mut n) = (0.0, 0usize);
        for r in &window {
            if let Some(v) = t.opt_num(r, col) {
                sum += v;
                n += 1;
            }
        }
        (n > 0).then(|| sum / n as f64)
    };
    let opt_max = |col: &str| -> Option<f64> {
        if !t.cols.contains_key(col) {
            return None;
        }
        window.iter().filter_map(|r| t.opt_num(r, col)).reduce(f64::max)
    };
    let opt_delta = |col: &str| -> Option<f64> {
        Some((t.opt_num(b, col)? - t.opt_num(a, col)?).max(0.0))
    };
    let body_days = Founder::ALL.map(|f| {
        let col = format!("founders_{}", f.name());
        if !t.cols.contains_key(&col) || !(clocks.day_s > 0.0) {
            return 0.0;
        }
        if window.len() < 2 {
            return t.opt_num(b, &col).unwrap_or(0.0) * window_days;
        }
        window
            .windows(2)
            .map(|w| {
                let seg_s = (t.get(w[1], "sim_min") - t.get(w[0], "sim_min")).max(0.0) * 60.0;
                0.5 * (t.opt_num(w[0], &col).unwrap_or(0.0) + t.opt_num(w[1], &col).unwrap_or(0.0)) * seg_s / clocks.day_s
            })
            .sum()
    });
    let mean_alive = body_days.map(|bd| if window_days > 0.0 { bd / window_days } else { 0.0 });
    let lineages_water = Founder::ALL.map(|f| {
        let n = f.name();
        let food_col = format!("water_from_food_m3_{n}");
        let drunk_col = format!("water_drunk_m3_{n}");
        if !t.cols.contains_key(&food_col) || !t.cols.contains_key(&drunk_col) {
            return None;
        }
        Some(LineageWaterWindow {
            food_water_m3: opt_delta(&food_col).unwrap_or(0.0),
            drunk_m3: opt_delta(&drunk_col).unwrap_or(0.0),
            thirst_deaths: opt_delta(&format!("thirst_deaths_{n}")).unwrap_or(0.0),
            thirst_mean_days: opt_mean(&format!("thirst_mean_days_{n}")),
            thirst_max_days: opt_max(&format!("thirst_max_days_{n}")),
            drinking_bodies: opt_mean(&format!("drinking_{n}")).unwrap_or(0.0),
            cured_leaf_eaten_kg: opt_delta(&format!("cured_leaf_eaten_kg_{n}")).unwrap_or(0.0),
        })
    });
    // CENSUS-PLUS: intake per body-second; the counters restart at a load, so a window across
    // a segment boundary has none.
    let same_segment = t.opt_num(a, "segment") == t.opt_num(b, "segment");
    let ate_per_body_s = Founder::ALL.map(|f| {
        let n = f.name();
        let cols = Food::ALL.map(|food| format!("ate_{}_{n}", food.name()));
        let bd_s = body_days[f.index()] * clocks.day_s;
        if !same_segment || !(bd_s > 0.0) || cols.iter().any(|c| !t.cols.contains_key(c)) {
            return None;
        }
        Some(cols.map(|c| (t.get(b, &c) - t.get(a, &c)).max(0.0) / bd_s))
    });
    let first = &t.rows[0];
    let founding_row = t.opt_num(first, "sim_min") == Some(0.0);
    let founded = Founder::ALL.map(|f| {
        let n = f.name();
        let state_col = format!("arrival_{n}");
        if !t.cols.contains_key(&state_col) {
            return None;
        }
        match t.text(last, &state_col) {
            "off" if founding_row => {
                let bodies = t.opt_num(first, &format!("founders_{n}")).unwrap_or(0.0);
                let eggs = t.opt_num(first, &format!("eggs_{n}")).unwrap_or(0.0);
                Some((bodies + eggs, format!("census founding row: {bodies:.0} bodies + {eggs:.0} eggs")))
            }
            "off" => None,
            state => {
                let arrived = t.opt_num(last, &format!("arrival_bodies_{n}")).unwrap_or(0.0);
                Some((arrived, format!("census arrivals ({state}; eggs for an egg bank)")))
            }
        }
    });
    let has_water = t.cols.contains_key("springturf_cured_share")
        || t.cols.contains_key("drinkers_near_water_4m")
        || lineages_water.iter().any(Option::is_some);
    let prod = Production {
        per_s,
        basis,
        fixed_per_s: d("fixed_in"),
        leaf_per_s: leaf,
        land_m2: support,
        floor_m2: t.get(b, "floor_area_m2"),
        lake_m2: lake,
        lake_m3: opt_mean("lake_m3"),
        caps_standing_kg: caps_standing,
        window: (m0, m1),
        leaf_eaten_per_s: d("leaf_eaten"),
        vine_leaf_per_s: vine_leaf,
        vine_eaten_per_s: vine_eaten,
        rimlings: t.cols.contains_key("rimling_eggs").then(|| {
            let end = |col| t.get(b, col);
            let rate = |heads, kg| CatchRate { heads_per_s: d(heads), organic_per_s: d(kg) };
            RimlingWindow {
                eggs: end("rimling_eggs"),
                young: end("rimling_young"),
                landed: end("rimling_landed"),
                flying: end("rimling_flying"),
                leaf_per_s: ["stand", "vine", "field"].map(|host| d(&format!("rimling_leaf_{host}"))),
                emergence: rate("rimling_emerged", "rimling_emerged_organic"),
                catches: RIMLING_EATERS.map(|eater| {
                    let col = format!("rimling_caught_{eater}");
                    CatchRate { heads_per_s: d(&col), organic_per_s: d(&format!("{col}_organic")) }
                }),
                skewgaze_pairs: end("skewgaze_pairs"),
                skewgaze_grounds: end("skewgaze_grounds"),
                skewgaze_nests: end("skewgaze_nests"),
                skewgaze_chicks: end("skewgaze_chicks"),
                skewgaze_deliveries: rate("skewgaze_deliveries", "skewgaze_delivered_organic"),
            }
        }),
        alive: Founder::ALL.map(|f| t.cols.get(&format!("founders_{}", f.name())).map_or(0.0, |_| t.get(b, &format!("founders_{}", f.name())))),
        body_days,
        mean_alive,
        water: has_water.then(|| WaterWindow {
            window_days,
            springturf_cured_share: opt_mean("springturf_cured_share"),
            drinkers_near_water_4m: opt_mean("drinkers_near_water_4m"),
            lineages: lineages_water,
        }),
        ate_per_body_s,
        founded,
    };
    t.check()?;
    Ok(prod)
}

/// The dry support area the pyramid is drawn for, and the factor the census's production
/// is multiplied by to reach it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ground {
    pub land_m2: f64,
    pub basis: String,
    /// This ground over the census's land (1 without a census).
    pub scale: f64,
}

/// The ground: `land` when given; else the census's support faces on a world of the census's
/// size, or scaled by footprint over the census floor on another; else the footprint.
pub fn ground(census: Option<&Production>, land: Option<f64>, footprint_m2: f64) -> Ground {
    match (census, land) {
        (_, Some(l)) => Ground { land_m2: l, basis: "given (land=)".into(), scale: census.map_or(1.0, |c| l / c.land_m2) },
        (Some(c), None) if (c.floor_m2 - footprint_m2).abs() < 1.0 => {
            Ground { land_m2: c.land_m2, basis: "the census's support faces (same world size)".into(), scale: 1.0 }
        }
        (Some(c), None) => {
            let l = footprint_m2 * c.land_m2 / c.floor_m2;
            Ground {
                land_m2: l,
                basis: format!("footprint x the census world's support faces over its floor ({:.0} / {:.0} m2)", c.land_m2, c.floor_m2),
                scale: l / c.land_m2,
            }
        }
        (None, None) => Ground { land_m2: footprint_m2, basis: "footprint (no census)".into(), scale: 1.0 },
    }
}

/// eco_lint's reading of a lineage's reproduction settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brood {
    /// Young per birth or clutch; a pack's litter rule (up to `pack.litter_size_max`).
    pub per_event: f64,
    /// Breeders per adult: one per pack.
    pub breeders: f64,
    pub is_egg: bool,
}

pub fn brood(p: &Params, f: Founder) -> Brood {
    let ph = p.fauna.founder(f);
    if f == Founder::Skewgaze {
        return Brood { per_event: p.fauna.skewgaze.clutch() as f64, breeders: 0.5, is_egg: true };
    }
    if let Some(nest) = ph.nest {
        return Brood { per_event: f64::from(nest.brood_well_fed), breeders: 0.5, is_egg: true };
    }
    let r = ph.core.reproduction;
    let is_egg = r.mode == BirthMode::Eggs || f == Founder::Bellwing;
    let (per_event, breeders) = match ph.pack {
        Some(k) => (f64::from(k.litter_size_max), 1.0 / k.pack_size.max(1) as f64),
        None if is_egg => (f64::from(r.clutch_max.max(r.clutch_size).max(1)), 1.0),
        None => (f64::from(r.young_per_birth.max(1)), 1.0),
    };
    Brood { per_event, breeders, is_egg }
}

/// Bodies a lineage is founded with on `land_m2` of ground, scaled as the founding scales
/// (by land over `fauna.founding.reference_land_m2`, rounded, at least one unless none;
/// unscaled when founded per world), with the count's description.
pub fn founding_bodies(p: &Params, f: Founder, land_m2: f64) -> (f64, String) {
    let ph = p.fauna.founder(f);
    let reference = p.fauna.founding.reference_land_m2;
    let land_scale = if reference > 0.0 { land_m2 / reference } else { 1.0 };
    let count = ph.founding_count;
    let scaled = if ph.founding_per_world {
        count as f64
    } else if count == 0 {
        0.0
    } else {
        ((count as f64 * land_scale).round()).max(1.0)
    };
    match ph.founding {
        Founding::Pack => {
            let k = ph.pack.map_or(1, |k| k.pack_size);
            (scaled * k as f64, format!("{scaled:.0} pack(s) of {k}{}", if ph.founding_per_world { ", per world" } else { "" }))
        }
        Founding::Clutches => {
            let per_event = brood(p, f).per_event;
            (scaled * per_event, format!("{scaled:.0} clutches x {per_event:.0} eggs"))
        }
        Founding::Pods => (scaled, "counted eggs and young".into()),
        _ => (scaled, if ph.founding_per_world { "per world".into() } else { format!("{count} x land {land_scale:.2}") }),
    }
}

/// One row of the pyramid's per-lineage daily water budget table (all 11 wild lineages,
/// including rimling and skewgaze).
#[derive(Clone, Debug, PartialEq)]
pub struct LineageWaterRow {
    pub founder: Founder,
    pub food_label: &'static str,
    pub budget: cubarium_voxel_sim::pyramid::AdultWaterBudget,
    pub founding: f64,
}

/// Build the per-lineage daily water budget rows from `p` (and measured `vitals` spend where
/// provided), including `Rimling` and `Skewgaze` in the same table.
pub fn water_rows(
    p: &Params,
    vitals: &BTreeMap<String, VitalsRate>,
    effort: f64,
    land_m2: f64,
) -> Vec<LineageWaterRow> {
    use cubarium_voxel_sim::pyramid as py;
    let clocks = p.world.ecology_clocks();
    let year_s = clocks.bio_year_s;
    let year_days = if clocks.day_s > 0.0 { year_s / clocks.day_s } else { 0.0 };
    let fw = &p.fauna.wild_thirst.food_water;
    let mut out = Vec::new();
    for f in Founder::ALL {
        let Some(level) = level_of(f) else { continue };
        let ph = p.fauna.founder(f);
        let (founding, _) = founding_bodies(p, f, land_m2);
        let (food_label, budget) = match f {
            Founder::Rimling => {
                let ration = if year_days > 0.0 {
                    py::rimling_leaf_need(1.0, year_days, &p.fauna.founding.arrival) / year_days
                } else {
                    0.0
                };
                ("leaf", py::adult_water_budget(ph.water_need_m3_per_day, ration, Food::Foliage, fw))
            }
            Founder::Skewgaze => {
                let spend_yr = vitals
                    .get(f.name())
                    .map_or(p.fauna.founding.arrival.skewgaze_spend_kg_yr, |v| v.spend_per_body_s * year_s);
                let rations = py::skewgaze_daily_rations(&p.fauna, spend_yr, year_days);
                ("prey+fruit", py::adult_water_budget_diet(ph.water_need_m3_per_day, &rations, fw))
            }
            _ => {
                let sc = &ph.core;
                let r = sc.reproduction;
                let body = sc.body_max;
                let food = level.food();
                let (spend_measured, awake) = match vitals.get(f.name()) {
                    Some(v) => (Some(v.spend_per_body_s * year_s), v.awake),
                    None => (None, clocks.daylight),
                };
                let spend_config = (crate::fauna::laws::upkeep_per_s(ph, body, awake)
                    + crate::fauna::laws::motor_per_s(ph, body, awake, effort))
                    * year_s;
                let spend = spend_measured.unwrap_or(spend_config);
                let Brood { per_event, breeders, is_egg } = brood(p, f);
                let pregnancy = if r.mode == BirthMode::Gestation { r.gestation_s } else { 0.0 };
                let cycle = pregnancy + r.birth_interval_s + r.surplus_hold_s;
                let (young, unit) = if let Some(nest) = ph.nest {
                    let broods = if nest.brood_interval_s > 0.0 { year_s / nest.brood_interval_s } else { 0.0 };
                    (per_event * breeders * broods, nest.fledge_fraction * body)
                } else {
                    let young = if r.breeds {
                        py::young_per_adult_year(year_s, r.litters_per_year, per_event, cycle, breeders)
                    } else {
                        0.0
                    };
                    (young, if is_egg { r.egg_organic } else { sc.birth_cost })
                };
                let swallowed_yr = py::swallowed_need(spend, young * unit, ph.yield_for(food));
                let ration = if year_days > 0.0 { swallowed_yr / year_days } else { 0.0 };
                let label = match food {
                    Food::Foliage => "leaf",
                    Food::Fruit => "fruit",
                    Food::Nectar => "nectar",
                    Food::Litter => "litter",
                    Food::CapTissue => "caps",
                    Food::Film => "film",
                    Food::Carrion | Food::Larva => "prey",
                };
                (label, py::adult_water_budget(ph.water_need_m3_per_day, ration, food, fw))
            }
        };
        out.push(LineageWaterRow { founder: f, food_label, budget, founding });
    }
    out
}

/// Format the pyramid's water budget section (adult budget across all 11 wild lineages,
/// drinking population draw against lake volume, and census-window measured vs predicted
/// per body-day). Missing columns in older CSVs render as `unknown`, never `0`.
pub fn render_water_section(
    section_num: usize,
    p: &Params,
    rows: &[LineageWaterRow],
    census: Option<&Production>,
) -> String {
    use std::fmt::Write as _;
    use crate::lint::display_founder;
    use cubarium_voxel_sim::pyramid as py;

    let clocks = p.world.ecology_clocks();
    let mut s = String::new();
    let _ = writeln!(
        s,
        "\n## {section_num}. Water budget (world day {:.1} min; fauna.wild_thirst.on = {})",
        clocks.day_s / 60.0,
        p.fauna.wild_thirst.on
    );
    let _ = writeln!(
        s,
        "  {:<15} {:<11} {:>14} {:>13} {:>12} {:>15} {:>15} {:>16} {:>16}  {}",
        "lineage (name)",
        "food (diet)",
        "ration (kg/d)",
        "need (m3/d)",
        "need (L/d)",
        "food.grn (L/d)",
        "food.cur (L/d)",
        "drink.grn (L/d)",
        "drink.cur (L/d)",
        "role (class)"
    );
    for r in rows {
        let b = r.budget;
        let role = if b.drinks() { "drinker" } else { "non-drinker" };
        let _ = writeln!(
            s,
            "  {:<15} {:<11} {:>14.6} {:>13.6} {:>12.5} {:>15.5} {:>15.5} {:>16.5} {:>16.5}  {role}",
            display_founder(r.founder),
            r.food_label,
            b.ration_kg_day,
            b.need_m3_day,
            b.need_l_day,
            b.food_green_l_day,
            b.food_cured_l_day,
            b.drink_green_l_day,
            b.drink_cured_l_day,
        );
    }

    let lake_m3 = census.and_then(|c| c.lake_m3);
    let lake_desc = match (census, lake_m3) {
        (None, _) => "unknown (no census)".to_string(),
        (Some(_), Some(v)) => format!("{v:.4} m3"),
        (Some(_), None) => "unknown (no lake_m3 column)".to_string(),
    };
    let pop_basis = if census.is_some() { "census window mean bodies" } else { "founding bodies" };
    let _ = writeln!(
        s,
        "\n  Drinking population draw per world day against lake volume ({lake_desc}; population: {pop_basis}):"
    );
    let _ = writeln!(
        s,
        "  {:<15} {:>13} {:>16} {:>15} {:>19} {:>16} {:>15} {:>19} {:>18} {:>17} {:>21}",
        "lineage (name)",
        "pop (bodies)",
        "pred.grn (m3/d)",
        "pred.grn (L/d)",
        "pred.grn (%lake/d)",
        "pred.cur (m3/d)",
        "pred.cur (L/d)",
        "pred.cur (%lake/d)",
        "meas.drunk (m3/d)",
        "meas.drunk (L/d)",
        "meas.drunk (%lake/d)"
    );
    let fmt_pct = |share: Option<f64>| share.map_or_else(|| "unknown".to_string(), |x| format!("{:.4}%", x * 100.0));
    let (mut tot_pop, mut tot_grn_m3, mut tot_cur_m3) = (0.0, 0.0, 0.0);
    let mut tot_meas_m3: Option<f64> = census.and_then(|c| c.water.as_ref()).map(|_| 0.0);
    for r in rows.iter().filter(|r| r.budget.drinks()) {
        let bodies = census.map_or(r.founding, |c| c.mean_alive[r.founder.index()]);
        let (grn_m3, grn_sh) = py::population_lake_draw(bodies, r.budget.drink_green_l_day, lake_m3);
        let (cur_m3, cur_sh) = py::population_lake_draw(bodies, r.budget.drink_cured_l_day, lake_m3);
        tot_pop += bodies;
        tot_grn_m3 += grn_m3;
        tot_cur_m3 += cur_m3;
        let meas_day = census
            .and_then(|c| c.water.as_ref())
            .and_then(|w| w.lineages[r.founder.index()].map(|lw| if w.window_days > 0.0 { lw.drunk_m3 / w.window_days } else { 0.0 }));
        tot_meas_m3 = match (tot_meas_m3, meas_day) {
            (Some(acc), Some(m)) => Some(acc + m),
            _ => None,
        };
        let (meas_m3_s, meas_l_s, meas_pct_s) = match meas_day {
            Some(m3) => (
                format!("{m3:.6}"),
                format!("{:.4}", m3 * 1000.0),
                fmt_pct(lake_m3.filter(|&v| v > 0.0).map(|v| m3 / v)),
            ),
            None => ("unknown".into(), "unknown".into(), "unknown".into()),
        };
        let _ = writeln!(
            s,
            "  {:<15} {:>13.2} {:>16.6} {:>15.4} {:>19} {:>16.6} {:>15.4} {:>19} {:>18} {:>17} {:>21}",
            display_founder(r.founder),
            bodies,
            grn_m3,
            grn_m3 * 1000.0,
            fmt_pct(grn_sh),
            cur_m3,
            cur_m3 * 1000.0,
            fmt_pct(cur_sh),
            meas_m3_s,
            meas_l_s,
            meas_pct_s,
        );
    }
    let (tot_meas_m3_s, tot_meas_l_s, tot_meas_pct_s) = match tot_meas_m3 {
        Some(m3) => (
            format!("{m3:.6}"),
            format!("{:.4}", m3 * 1000.0),
            fmt_pct(lake_m3.filter(|&v| v > 0.0).map(|v| m3 / v)),
        ),
        None => ("unknown".into(), "unknown".into(), "unknown".into()),
    };
    let _ = writeln!(
        s,
        "  {:<15} {:>13.2} {:>16.6} {:>15.4} {:>19} {:>16.6} {:>15.4} {:>19} {:>18} {:>17} {:>21}",
        "all drinkers",
        tot_pop,
        tot_grn_m3,
        tot_grn_m3 * 1000.0,
        fmt_pct(lake_m3.filter(|&v| v > 0.0).map(|v| tot_grn_m3 / v)),
        tot_cur_m3,
        tot_cur_m3 * 1000.0,
        fmt_pct(lake_m3.filter(|&v| v > 0.0).map(|v| tot_cur_m3 / v)),
        tot_meas_m3_s,
        tot_meas_l_s,
        tot_meas_pct_s,
    );

    if let Some(c) = census {
        let win_days = if clocks.day_s > 0.0 { (c.window.1 - c.window.0) * 60.0 / clocks.day_s } else { 0.0 };
        let cured_str = c
            .water
            .as_ref()
            .and_then(|w| w.springturf_cured_share)
            .map_or_else(|| "unknown".to_string(), |x| format!("{x:.4}"));
        let near_str = c
            .water
            .as_ref()
            .and_then(|w| w.drinkers_near_water_4m)
            .map_or_else(|| "unknown".to_string(), |x| format!("{x:.2}"));
        let _ = writeln!(
            s,
            "\n  Census window ({}, {win_days:.2} world days): springturf cured share = {cured_str} (ratio), drinkers within 4 m of water >= 5 mm = {near_str} (bodies):",
            c.window_label()
        );
        let _ = writeln!(
            s,
            "  {:<15} {:>14} {:>22} {:>20} {:>28} {:>23} {:>21} {:>29} {:>19} {:>25} {:>15}",
            "lineage (name)",
            "span (body-d)",
            "meas.food (m3/body-d)",
            "meas.food (L/body-d)",
            "pred.food grn/cur (L/body-d)",
            "meas.drunk (m3/body-d)",
            "meas.drunk (L/body-d)",
            "pred.drink grn/cur (L/body-d)",
            "cured (kg/body-d)",
            "shortfall mean/max (days)",
            "deaths (bodies)"
        );
        for r in rows.iter().filter(|r| r.budget.drinks()) {
            let idx = r.founder.index();
            let bd = c.body_days[idx];
            let pred_food = format!("{:.4}/{:.4}", r.budget.food_green_l_day, r.budget.food_cured_l_day);
            let pred_drink = format!("{:.4}/{:.4}", r.budget.drink_green_l_day, r.budget.drink_cured_l_day);
            match c.water.as_ref().and_then(|w| w.lineages[idx]) {
                None => {
                    let _ = writeln!(
                        s,
                        "  {:<15} {:>14.3} {:>22} {:>20} {:>28} {:>23} {:>21} {:>29} {:>19} {:>25} {:>15}",
                        display_founder(r.founder),
                        bd,
                        "unknown",
                        "unknown",
                        pred_food,
                        "unknown",
                        "unknown",
                        pred_drink,
                        "unknown",
                        "unknown",
                        "unknown",
                    );
                }
                Some(lw) => {
                    let fmt_m3 = |v: f64| py::per_body_day(v, bd).map_or_else(|| "-".into(), |x| format!("{x:.6}"));
                    let fmt_l = |v: f64| py::per_body_day(v * 1000.0, bd).map_or_else(|| "-".into(), |x| format!("{x:.4}"));
                    let fmt_kg = |v: f64| py::per_body_day(v, bd).map_or_else(|| "-".into(), |x| format!("{x:.4}"));
                    let short = match (lw.thirst_mean_days, lw.thirst_max_days) {
                        (Some(mn), Some(mx)) => format!("{mn:.3}/{mx:.3}"),
                        _ => "-".into(),
                    };
                    let _ = writeln!(
                        s,
                        "  {:<15} {:>14.3} {:>22} {:>20} {:>28} {:>23} {:>21} {:>29} {:>19} {:>25} {:>15.0}",
                        display_founder(r.founder),
                        bd,
                        fmt_m3(lw.food_water_m3),
                        fmt_l(lw.food_water_m3),
                        pred_food,
                        fmt_m3(lw.drunk_m3),
                        fmt_l(lw.drunk_m3),
                        pred_drink,
                        fmt_kg(lw.cured_leaf_eaten_kg),
                        short,
                        lw.thirst_deaths,
                    );
                }
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_of_rimling_and_skewgaze_census_reads_flows_and_end_stocks() {
        let mut columns = vec![
            ("sim_min".to_string(), 1.0),
            ("voxel_m".into(), 0.25), ("support_sites".into(), 400.0), ("floor_area_m2".into(), 25.0),
            ("leaf_produced".into(), 100.0), ("vine_leaf_produced".into(), 20.0),
            ("leaf_eaten".into(), 16.0), ("vine_leaf_eaten".into(), 3.0), ("standing_foliage".into(), 40.0),
            ("rimling_eggs".into(), 11.0), ("rimling_young".into(), 7.5),
            ("rimling_landed".into(), 2.0), ("rimling_flying".into(), 3.0),
            ("rimling_leaf_stand".into(), 5.0), ("rimling_leaf_vine".into(), 2.0), ("rimling_leaf_field".into(), 1.0),
            ("rimling_emerged".into(), 6.0), ("rimling_emerged_organic".into(), 0.0024),
            ("skewgaze_pairs".into(), 1.0), ("skewgaze_grounds".into(), 1.0),
            ("skewgaze_nests".into(), 1.0), ("skewgaze_chicks".into(), 2.0),
            ("skewgaze_deliveries".into(), 2.0), ("skewgaze_delivered_organic".into(), 0.0008),
        ];
        for (eater, count) in RIMLING_EATERS.into_iter().zip([3.0, 4.0, 0.0, 2.0, 1.0]) {
            columns.push((format!("rimling_caught_{eater}"), count));
            columns.push((format!("rimling_caught_{eater}_organic"), count * 0.0004));
        }
        for name in ["fixed_in", "fruit_set_floor", "fruit_set_visited", "bloomcrown_in_flower",
            "lanternberry_in_flower", "vine_faces", "gc_foliage", "lake_m2"] {
            columns.push((name.into(), 0.0));
        }
        for s in [Species::Bloomcrown, Species::Lanternberry, Species::Vaulttree] {
            columns.push((format!("{}_fruit_made", s.name()), 0.0));
            columns.push((format!("{}_fruit_set", s.name()), 0.0));
        }
        let header = columns.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>().join(",");
        // Six heads emerged in the window, above an earlier bank of six.
        let start = columns.iter().map(|(s, v)| match s.as_str() {
            "voxel_m" | "support_sites" | "floor_area_m2" | "rimling_emerged" | "rimling_emerged_organic" => v.to_string(),
            _ => "0".into(),
        }).collect::<Vec<_>>().join(",");
        let end = columns.iter().map(|(s, v)| {
            let v = if matches!(s.as_str(), "rimling_emerged" | "rimling_emerged_organic") { v * 2.0 } else { *v };
            v.to_string()
        }).collect::<Vec<_>>().join(",");
        let data = Table::parse(&format!("{header}\n{start}\n{end}\n"));
        let p = Params::defaults();
        let c = census_from_table(&data, Some(0.0), Some(1.0), &p, (0.75, 0.25)).unwrap();
        let r = c.rimlings.unwrap();
        assert_eq!((r.eggs, r.young, r.landed, r.flying), (11.0, 7.5, 2.0, 3.0));
        assert_eq!((r.skewgaze_pairs, r.skewgaze_grounds, r.skewgaze_nests, r.skewgaze_chicks), (1.0, 1.0, 1.0, 2.0));
        assert_eq!(c.per_s[&Level::LeafAll], 100.0 / 60.0);
        assert!((c.per_s[&Level::LeafLow] - 1.0).abs() < 1e-12);
        assert_eq!(c.leaf_eaten_per_s, 16.0 / 60.0);
        assert_eq!(c.vine_eaten_per_s, 3.0 / 60.0);
        assert_eq!(r.leaf_per_s, [5.0 / 60.0, 2.0 / 60.0, 1.0 / 60.0]);
        assert_eq!(r.emergence, CatchRate { heads_per_s: 6.0 / 60.0, organic_per_s: 0.0024 / 60.0 });
        assert_eq!(r.catches.map(|c| c.heads_per_s), [3.0, 4.0, 0.0, 2.0, 1.0].map(|n| n / 60.0));
        assert_eq!(r.skewgaze_deliveries, CatchRate { heads_per_s: 2.0 / 60.0, organic_per_s: 0.0008 / 60.0 });
        assert!(c.water.is_none() && c.lake_m3.is_none(), "older CSV without thirst columns reads as unknown");
    }

    /// CENSUS-PLUS: columns after the quoted water-ledger JSON read; caps come from the
    /// glowcap cap mass, not the ground covers' foliage, and are unknown without it; intake is
    /// per living body-second; the founding is the census's arrivals or its founding row.
    #[test]
    fn census_plus_columns_after_the_json_give_caps_intake_and_founding() {
        let p = Params::defaults();
        let day_s = p.world.ecology_clocks().day_s;
        let day_min = day_s / 60.0;
        let fg = Founder::Browser.name();
        let cg = Founder::Capgnawer.name();
        let mut cols: Vec<(String, [String; 2])> = Vec::new();
        let mut num = |name: &str, v: [f64; 2]| cols.push((name.to_string(), v.map(|x| x.to_string())));
        num("sim_min", [0.0, day_min]);
        num("voxel_m", [0.25, 0.25]);
        num("support_sites", [400.0, 400.0]);
        num("floor_area_m2", [25.0, 25.0]);
        for name in ["leaf_produced", "leaf_eaten", "standing_foliage", "fixed_in", "fruit_set_floor", "fruit_set_visited",
            "bloomcrown_in_flower", "lanternberry_in_flower", "vine_faces", "lake_m2", "segment"] {
            num(name, [0.0, 0.0]);
        }
        // Ground covers' foliage, which must not be read as caps.
        num("gc_foliage", [999.0, 999.0]);
        for s in [Species::Bloomcrown, Species::Lanternberry, Species::Vaulttree] {
            num(&format!("{}_fruit_made", s.name()), [0.0, 0.0]);
            num(&format!("{}_fruit_set", s.name()), [0.0, 0.0]);
        }
        // Four frondgrazers all day (4 body-days); founded at minute 0 with 4 bodies and 2 eggs.
        num(&format!("founders_{fg}"), [4.0, 4.0]);
        num(&format!("eggs_{fg}"), [2.0, 0.0]);
        num(&format!("founders_{cg}"), [0.0, 0.0]);
        let mut cols_before = cols.clone();
        cols_before.push(("water_ledger_json".into(), ["\"{\"\"a\"\":1,\"\"b\"\":2}\"".into(), "\"{\"\"a\"\":3}\"".into()]));
        cols = cols_before;
        let mut text = |name: &str, v: [&str; 2]| cols.push((name.to_string(), v.map(str::to_string)));
        text(&format!("arrival_{fg}"), ["off", "off"]);
        text(&format!("arrival_bodies_{fg}"), ["0", "0"]);
        text(&format!("arrival_{cg}"), ["pending", "arrived"]);
        text(&format!("arrival_bodies_{cg}"), ["0", "32"]);
        let mut with_caps = cols.clone();
        for c in [&mut with_caps, &mut cols] {
            for f in [fg, cg] {
                for food in Food::ALL {
                    // 8 kg of leaf over the day for the frondgrazers; nothing else.
                    let end = if f == fg && food == Food::Foliage { "10" } else { "0" };
                    let start = if f == fg && food == Food::Foliage { "2" } else { "0" };
                    c.push((format!("ate_{}_{f}", food.name()), [start.into(), end.into()]));
                }
            }
        }
        with_caps.push(("glowcap_caps_kg".into(), ["10".into(), "30".into()]));
        let csv = |c: &[(String, [String; 2])]| {
            let line = |k: usize| c.iter().map(|x| if k == 2 { x.0.clone() } else { x.1[k].clone() }).collect::<Vec<_>>().join(",");
            format!("{}\n{}\n{}\n", line(2), line(0), line(1))
        };

        let c = census_from_table(&Table::parse(&csv(&with_caps)), Some(0.0), Some(day_min), &p, (0.6, 0.3)).unwrap();
        // Caps: the mean of the two rows' cap mass (20 kg), at the glowcap's senescence.
        assert!(close(c.caps_standing_kg, 20.0));
        assert!(close(c.per_s[&Level::Caps], 20.0 * p.flora_for_world().glowcap.senescence));
        assert!(c.basis[&Level::Caps].contains("glowcap_caps_kg"));
        // Intake: 8 kg over 4 body-days.
        let per_s = c.ate_per_body_s[Founder::Browser.index()].expect("frondgrazer intake");
        assert!(close(per_s[Food::Foliage.index()] * day_s, 2.0));
        assert!(Food::ALL.iter().filter(|f| **f != Food::Foliage).all(|f| per_s[f.index()] == 0.0));
        assert_eq!(c.ate_per_body_s[Founder::Capgnawer.index()], None, "no body-time, no rate");
        // Founding: the founding row for a lineage off the roster, the arrivals for one on it.
        let (n, basis) = c.founded[Founder::Browser.index()].clone().expect("founding row");
        assert_eq!(n, 6.0);
        assert!(basis.contains("founding row"), "{basis}");
        let (n, basis) = c.founded[Founder::Capgnawer.index()].clone().expect("arrivals");
        assert_eq!(n, 32.0);
        assert!(basis.contains("arrivals"), "{basis}");

        // Without the cap column the caps are unknown, not the ground covers' foliage.
        let old = census_from_table(&Table::parse(&csv(&cols)), Some(0.0), Some(day_min), &p, (0.6, 0.3)).unwrap();
        assert!(old.per_s[&Level::Caps].is_nan());
        assert!(old.basis[&Level::Caps].starts_with("unknown"));
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * b.abs().max(1.0)
    }

    /// Hand-work the frondgrazer row directly from `Params`'s own config fields (zero pinned
    /// tuned defaults, checked on defaults and a perturbed config), verify rimling and skewgaze
    /// appear in the same table as non-drinkers, and verify every table header carries units.
    #[test]
    fn water_table_hand_works_frondgrazer_from_config_includes_rimling_skewgaze_and_units() {
        let mut alt = Params::defaults();
        alt.fauna.founders[Founder::Browser.index()].water_need_m3_per_day *= 1.3;
        alt.fauna.wild_thirst.food_water.leaf *= 0.85;
        alt.fauna.wild_thirst.food_water.cured_leaf *= 1.2;

        for p in [Params::defaults(), alt] {
            let clocks = p.world.ecology_clocks();
            let year_s = clocks.bio_year_s;
            let year_days = year_s / clocks.day_s;
            let effort = 0.3;
            let land = footprint_m2(&p);
            let rows = water_rows(&p, &BTreeMap::new(), effort, land);

            // Rimling and skewgaze sit in the same table and come out as non-drinkers.
            for non in [Founder::Rimling, Founder::Skewgaze] {
                let row = rows.iter().find(|r| r.founder == non).expect("present in water table");
                assert!(!row.budget.drinks());
                assert_eq!(row.budget.drink_green_l_day, 0.0);
                assert_eq!(row.budget.drink_cured_l_day, 0.0);
                assert!(row.budget.food_green_l_day > 0.0);
            }

            // Hand-work the frondgrazer row from `p`'s own config numbers.
            let ph = p.fauna.founder(Founder::Browser);
            let sc = &ph.core;
            let r = sc.reproduction;
            let awake = clocks.daylight;
            let upkeep_s = sc.maintenance_per_s * sc.body_max * (awake + (1.0 - awake) * ph.sleep_upkeep);
            let motor_s = ph.motor_respiration_per_s * sc.body_max * awake * effort;
            let spend_yr = (upkeep_s + motor_s) * year_s;
            let per_event = f64::from(r.young_per_birth.max(1));
            let cycle_s = (if r.mode == BirthMode::Gestation { r.gestation_s } else { 0.0 })
                + r.birth_interval_s
                + r.surplus_hold_s;
            let young_yr = if !r.breeds {
                0.0
            } else if r.litters_per_year > 0 {
                f64::from(r.litters_per_year) * per_event
            } else {
                year_s / cycle_s * per_event
            };
            let ration_day = (spend_yr + young_yr * sc.birth_cost) / ph.yield_for(Food::Foliage) / year_days;
            let fw = &p.fauna.wild_thirst.food_water;
            let need_m3 = ph.water_need_m3_per_day;
            let need_l = need_m3 * 1000.0;
            let green_l = ration_day * fw.leaf;
            let cured_l = ration_day * fw.cured_leaf;
            let drink_green_l = (need_l - green_l).max(0.0);
            let drink_cured_l = (need_l - cured_l).max(0.0);

            let fg = rows.iter().find(|r| r.founder == Founder::Browser).expect("frondgrazer row");
            assert!(fg.budget.drinks());
            assert!(close(fg.budget.ration_kg_day, ration_day));
            assert!(close(fg.budget.need_m3_day, need_m3));
            assert!(close(fg.budget.need_l_day, need_l));
            assert!(close(fg.budget.food_green_l_day, green_l));
            assert!(close(fg.budget.food_cured_l_day, cured_l));
            assert!(close(fg.budget.drink_green_l_day, drink_green_l));
            assert!(close(fg.budget.drink_cured_l_day, drink_cured_l));

            let rendered = render_water_section(6, &p, &rows, None);
            let expect_fg_line = format!(
                "{:<15} {:<11} {:>14.6} {:>13.6} {:>12.5} {:>15.5} {:>15.5} {:>16.5} {:>16.5}  drinker",
                crate::lint::display_founder(Founder::Browser),
                "leaf",
                ration_day,
                need_m3,
                need_l,
                green_l,
                cured_l,
                drink_green_l,
                drink_cured_l
            );
            assert!(rendered.contains(&expect_fg_line), "frondgrazer row mismatch:\n{rendered}");
            assert!(rendered.contains("rimling") && rendered.contains("skewgaze"));
            for hdr in rendered.lines().filter(|l| l.trim_start().starts_with("lineage (name)")) {
                for token in hdr.split("  ").map(str::trim).filter(|s| !s.is_empty()) {
                    assert!(token.contains('(') && token.contains(')'), "header missing unit: {token} in {hdr}");
                }
            }
        }
    }

    #[test]
    fn water_window_reads_body_days_lake_draw_and_marks_older_csv_unknown() {
        let p = Params::defaults();
        let day_min = p.world.ecology_clocks().day_s / 60.0;
        let fg_name = Founder::Browser.name();
        let mut base = vec![
            ("sim_min".to_string(), [0.0, day_min]),
            ("voxel_m".into(), [0.25, 0.25]),
            ("support_sites".into(), [400.0, 400.0]),
            ("floor_area_m2".into(), [25.0, 25.0]),
            (format!("founders_{fg_name}"), [10.0, 10.0]),
        ];
        for name in [
            "leaf_produced", "leaf_eaten", "standing_foliage", "fixed_in", "fruit_set_floor",
            "fruit_set_visited", "bloomcrown_in_flower", "lanternberry_in_flower", "vine_faces",
            "gc_foliage", "lake_m2",
        ] {
            base.push((name.into(), [0.0, 0.0]));
        }
        for s in [Species::Bloomcrown, Species::Lanternberry, Species::Vaulttree] {
            base.push((format!("{}_fruit_made", s.name()), [0.0, 0.0]));
            base.push((format!("{}_fruit_set", s.name()), [0.0, 0.0]));
        }
        let make_csv = |cols: &[(String, [f64; 2])]| {
            let h = cols.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(",");
            let r0 = cols.iter().map(|c| c.1[0].to_string()).collect::<Vec<_>>().join(",");
            let r1 = cols.iter().map(|c| c.1[1].to_string()).collect::<Vec<_>>().join(",");
            format!("{h}\n{r0}\n{r1}\n")
        };

        // Older CSV without thirst columns or lake_m3: reads as unknown, never 0.
        let old = census_from_table(&Table::parse(&make_csv(&base)), Some(0.0), Some(day_min), &p, (0.6, 0.3)).unwrap();
        assert!(old.water.is_none() && old.lake_m3.is_none());
        assert!(close(old.body_days[Founder::Browser.index()], 10.0));
        let rows = water_rows(&p, &BTreeMap::new(), 0.3, 25.0);
        let old_txt = render_water_section(6, &p, &rows, Some(&old));
        assert!(old_txt.contains("springturf cured share = unknown"));
        assert!(old_txt.contains("drinkers within 4 m of water >= 5 mm = unknown"));
        for hdr in old_txt.lines().filter(|l| l.trim_start().starts_with("lineage (name)")) {
            for token in hdr.split("  ").map(str::trim).filter(|s| !s.is_empty()) {
                assert!(token.contains('(') && token.contains(')'), "header missing unit: {token} in {hdr}");
            }
        }

        // New CSV over 1 world day with 10 frondgrazers (10 body-days), lake 200 m3:
        // food water 0.01 -> 0.015 m3 (0.005 m3 = 0.5 L/body-d), drunk 0.002 -> 0.012 m3
        // (0.010 m3/d = 0.0050% of lake/d; 1.0 L/body-d), cured leaf 1.0 -> 3.5 kg (0.25 kg/body-d).
        let mut cur = base;
        cur.extend([
            ("lake_m3".into(), [200.0, 200.0]),
            ("springturf_cured_share".into(), [0.4, 0.8]),
            ("drinkers_near_water_4m".into(), [3.0, 7.0]),
            (format!("water_from_food_m3_{fg_name}"), [0.010, 0.015]),
            (format!("water_drunk_m3_{fg_name}"), [0.002, 0.012]),
            (format!("thirst_deaths_{fg_name}"), [1.0, 3.0]),
            (format!("thirst_mean_days_{fg_name}"), [0.2, 0.6]),
            (format!("thirst_max_days_{fg_name}"), [0.5, 1.4]),
            (format!("drinking_{fg_name}"), [2.0, 6.0]),
            (format!("cured_leaf_eaten_kg_{fg_name}"), [1.0, 3.5]),
        ]);
        let new_c = census_from_table(&Table::parse(&make_csv(&cur)), Some(0.0), Some(day_min), &p, (0.6, 0.3)).unwrap();
        assert_eq!(new_c.lake_m3, Some(200.0));
        let w = new_c.water.as_ref().expect("water window present");
        assert!(close(w.window_days, 1.0));
        assert!(close(w.springturf_cured_share.unwrap(), 0.6));
        assert!(close(w.drinkers_near_water_4m.unwrap(), 5.0));
        let bw = w.lineages[Founder::Browser.index()].expect("browser water");
        assert!(close(bw.food_water_m3, 0.005));
        assert!(close(bw.drunk_m3, 0.010));
        assert!(close(bw.thirst_deaths, 2.0));
        assert!(close(bw.thirst_mean_days.unwrap(), 0.4));
        assert!(close(bw.thirst_max_days.unwrap(), 1.4));
        assert!(close(bw.drinking_bodies, 4.0));
        assert!(close(bw.cured_leaf_eaten_kg, 2.5));
        let new_txt = render_water_section(6, &p, &rows, Some(&new_c));
        assert!(new_txt.contains("0.0050%"), "0.010 m3/d over 200 m3 lake is 0.0050%/d:\n{new_txt}");
        assert!(new_txt.contains("0.5000") && new_txt.contains("1.0000") && new_txt.contains("0.2500"), "{new_txt}");
    }
}
