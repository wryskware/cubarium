//! **The food pyramid tool's readers** (`examples/pyramid.rs`): the census window, the
//! pooled vitals, the ground a census's production is rescaled to and the founding counts
//! against land. The arithmetic they feed is [`crate::pyramid`]; the example only prints.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use cubarium_voxel_fauna::{BirthMode, Food, Founder, Founding};
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::params::Params;

/// A CSV table by column name. The census's water-ledger column holds JSON with commas,
/// so a row is only read up to that column; every column used here comes before it.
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
        let head: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
        let cut = head.iter().position(|c| *c == "water_ledger_json").unwrap_or(head.len());
        let cols = head[..cut].iter().enumerate().map(|(i, c)| ((*c).to_string(), i)).collect();
        let rows = lines.map(|l| l.split(',').take(cut).map(str::to_string).collect()).collect();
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
    fn check(&self) -> Result<(), String> {
        match self.missing.borrow().as_ref() {
            Some(c) => Err(format!("no column {c}")),
            None => Ok(()),
        }
    }
}

/// The foods the levels are drawn on.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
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
    pub const PLANT: [Level; 7] =
        [Level::LeafLow, Level::LeafTall, Level::Fruit, Level::Nectar, Level::Litter, Level::Caps, Level::Film];
    pub fn name(self) -> &'static str {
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
    pub fn food(self) -> Food {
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
        Founder::Lanternjaw | Founder::Chorister => Level::Hunter,
        // RS-SEAMS: the rimling and the skewgaze join the pyramid with their arrival package.
        Founder::Colony | Founder::Colonist | Founder::Rimling | Founder::Skewgaze => return None,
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
    /// Standing glowcap caps, kg, mean over the window's rows.
    pub caps_standing_kg: f64,
    /// The census minutes of the rows the window starts and ends on.
    pub window: (f64, f64),
    /// Leaf eaten by every animal, and by bellwing larvae alone, kg per second.
    pub leaf_eaten_per_s: f64,
    pub larva_leaf_per_s: f64,
    /// Living bodies of each lineage at the window's end (`founders_<lineage>`), by index.
    pub alive: [f64; Founder::COUNT],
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
    let caps_standing = mean("gc_foliage");
    let caps = caps_standing * flora.glowcap.senescence;
    per_s.insert(Level::Caps, caps);
    basis.insert(Level::Caps, format!(
        "census standing caps {:.1} kg x config glowcap senescence {:.3e}/s (turnover at steady state)",
        caps_standing, flora.glowcap.senescence));
    // Film: the lake area at the film's best logistic yield, growth x capacity / 4 while lit.
    let lake = mean("lake_m2");
    let film_m2_s = flora.film_growth_per_s * flora.film_capacity_per_m2 / 4.0 * clocks.daylight;
    per_s.insert(Level::Film, lake * film_m2_s);
    basis.insert(Level::Film, format!(
        "census lake {lake:.0} m2 x config film growth x capacity / 4 x daylight (best logistic yield; land film left out)"));
    let support = t.get(b, "support_sites") * voxel * voxel;
    let prod = Production {
        per_s,
        basis,
        fixed_per_s: d("fixed_in"),
        leaf_per_s: leaf,
        land_m2: support,
        floor_m2: t.get(b, "floor_area_m2"),
        lake_m2: lake,
        caps_standing_kg: caps_standing,
        window: (m0, m1),
        leaf_eaten_per_s: d("leaf_eaten"),
        larva_leaf_per_s: d("larva_leaf_eaten"),
        alive: Founder::ALL.map(|f| t.cols.get(&format!("founders_{}", f.name())).map_or(0.0, |_| t.get(b, &format!("founders_{}", f.name())))),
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
        _ => (scaled, if ph.founding_per_world { "per world".into() } else { format!("{count} x land {land_scale:.2}") }),
    }
}
