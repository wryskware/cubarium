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
//! The arithmetic is [`cubarium_webmodel::pyramid`] and the readers are
//! [`cubarium_webmodel::pyramid_tool`]; this file takes the arguments and prints.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cubarium_voxel_fauna::{BirthMode, Food, Founder};
use cubarium_voxel_flora::Species;
use cubarium_webmodel::fauna::{config, laws};
use cubarium_webmodel::lint::{display_founder, AuditReport};
use cubarium_webmodel::pyramid as py;
use cubarium_webmodel::pyramid_tool::{self as tool, Level};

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
    /// Where `swallowed` came from: always `estimate` (spend and young over yield). What a
    /// lineage needs is what its body costs, not what it managed to eat: a starving lineage
    /// must not read as needing less. The measured intake is `ate`, printed beside it.
    swallowed_basis: &'static str,
    /// CENSUS-PLUS: the census's measured intake of the main food per living body (all ages) a
    /// year (`ate_*` over the window), where it has one.
    ate: Option<f64>,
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
    let footprint = tool::footprint_m2(&p);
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
        (c.clone(), tool::read_census(Path::new(&c), from, to, &p, band).unwrap_or_else(|e| die(&e)))
    });
    let land_given = arg(&args, "land=").map(|l| l.parse::<f64>().unwrap_or_else(|_| die("land=")));
    let tool::Ground { land_m2: land, basis: land_basis, scale } =
        tool::ground(prod.as_ref().map(|(_, c)| c), land_given, footprint);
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
            "Measured: {path}, {} (its land {:.0} m2, floor {:.0} m2, lake {:.0} m2), scaled x{scale:.3} to this ground.",
            c.window_label(), c.land_m2, c.floor_m2, c.lake_m2
        );
        println!(
            "  Fixed by plants {:.0} kg/h, leaf built {:.0} kg/h (this ground: {:.0} and {:.0} kg/h).",
            c.fixed_per_s * 3600.0, c.leaf_per_s * 3600.0, c.fixed_per_s * 3600.0 * scale, c.leaf_per_s * 3600.0 * scale
        );
        println!(
            "  Eaten by animals {:.1} kg/h of leaf, including {:.3} kg/h of vine leaf.",
            c.leaf_eaten_per_s * 3600.0, c.vine_eaten_per_s * 3600.0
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
    let vitals = tool::read_vitals(&vitals_paths, num_arg(&args, "vitals_from=", 0.0)).unwrap_or_else(|e| die(&e));
    let audit = cubarium_webmodel::lint::audit_params(&p, "pyramid");
    let mut rows: Vec<Lineage> = Vec::new();
    for f in Founder::ALL {
        if matches!(f, Founder::Rimling | Founder::Skewgaze) {
            continue; // Their cohort and pair budgets are below.
        }
        let Some(level) = tool::level_of(f) else { continue };
        let ph = p.fauna.founder(f);
        let sc = &ph.core;
        let r = sc.reproduction;
        let body = sc.body_max;
        let food = if level == Level::Hunter { Food::Carrion } else { level.food() };
        let (spend_measured, awake, awake_basis) = match vitals.get(f.name()) {
            Some(v) => (Some(v.spend_per_body_s * year_s), v.awake, "measured"),
            None => (None, clocks.daylight, "daylight"),
        };
        let spend_config = (laws::upkeep_per_s(ph, body, awake) + laws::motor_per_s(ph, body, awake, effort)) * year_s;
        let spend = spend_measured.unwrap_or(spend_config);
        // Young: eco_lint's reading of the reproduction settings; a pack has one breeder
        // and its litter rule (up to pack.litter_size_max).
        let tool::Brood { per_event, breeders, is_egg } = tool::brood(&p, f);
        let pregnancy = if r.mode == BirthMode::Gestation { r.gestation_s } else { 0.0 };
        let cycle = pregnancy + r.birth_interval_s + r.surplus_hold_s;
        let (young, unit, interval) = if let Some(nest) = ph.nest {
            let broods = if nest.brood_interval_s > 0.0 { year_s / nest.brood_interval_s } else { 0.0 };
            (per_event * breeders * broods, nest.fledge_fraction * body, nest.brood_interval_s)
        } else {
            let young = if r.breeds { py::young_per_adult_year(year_s, r.litters_per_year, per_event, cycle, breeders) } else { 0.0 };
            (young, if is_egg { r.egg_organic } else { sc.birth_cost }, r.birth_interval_s)
        };
        let young_cost = young * unit;
        let food_yield = ph.yield_for(food);
        let swallowed_estimate = py::swallowed_need(spend, young_cost, food_yield);
        // CENSUS-PLUS: the census's measured intake of this food per living body, where it
        // has one (and the lineage ate it in the window).
        let measured = prod
            .as_ref()
            .and_then(|(_, c)| c.ate_per_body_s[f.index()])
            .map(|per_s| per_s[food.index()] * year_s)
            .filter(|y| *y > 0.0);
        // The need stays the body's cost; the measured intake is shown beside it (`ate`).
        let (swallowed, swallowed_basis) = (swallowed_estimate, "estimate");
        let spill = if level == Level::Hunter { 0.0 } else { ph.bite_spill_fraction };
        let removal = py::removal_need(swallowed, spill);
        let first_breed_h = first_breed_hours(&audit, f, food);
        // The founding compared with: the census's own arrivals on a census of this world,
        // else the config's founding on this ground.
        let census_founded = prod
            .as_ref()
            .filter(|(_, c)| (c.floor_m2 - footprint).abs() < 1.0)
            .and_then(|(_, c)| c.founded[f.index()].clone());
        let (founding, founding_note) = match census_founded {
            Some((n, note)) => (n, note),
            None => {
                let (n, note) = tool::founding_bodies(&p, f, land);
                (n, format!("config: {note}"))
            }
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
            swallowed_basis,
            ate: measured,
            removal,
            spill,
            per_event,
            pregnancy_h: if r.mode == BirthMode::Gestation { r.gestation_s / 3600.0 } else { r.incubation_s / 3600.0 },
            interval_h: interval / 3600.0,
            first_breed_h,
            life_h: sc.lifespan_median_s / 3600.0,
            founding,
            founding_note,
            prey,
        });
    }

    println!("\n## 2. Each lineage, per adult body per year ({year_h:.1} h)");
    println!("spend = upkeep + movement (measured from vitals where given, else config at the awake share and effort {effort}); young = greatest young per adult a year (litters x young, one breeder per pack); need = (spend + young x birth package) / yield; ate = the census's measured intake of the main food per living body (all ages) a year, and ate as a share of need; take = need / (1 - bite spill). carcass = body_max + {carcass_reserve} x reserve cap. found: the census's arrivals on a census of this world, else the config's founding (basis in the last column).");
    println!(
        "  {:<15} {:>7} {:>7} {:>6} {:>9} {:>9} {:>6} {:>8} {:>10} {:>8} {:>8} {:>6} {:>6} {:>6} {:>6} {:>7} {:>6}  {}",
        "lineage", "body", "carcass", "awake", "spend.cfg", "spend.mes", "yield", "need", "ate", "take", "young/a", "n/ev", "preg.h", "int.h", "1st.h", "life.h", "found", "founding"
    );
    for l in &rows {
        println!(
            "  {:<15} {:>7.3} {:>7.3} {:>4.2}{} {:>9.3} {:>9} {:>6.2} {:>8.3} {:>8} {} {:>8.3} {:>8.2} {:>6.0} {:>6.2} {:>6.2} {:>6} {:>7.1} {:>6.0}  {} ({} {})",
            display_founder(l.f), l.body_max, l.carcass, l.awake, if l.awake_basis == "measured" { "m" } else { "d" },
            l.spend_config, l.spend_measured.map_or("-".into(), |s| format!("{s:.3}")), l.food_yield, l.swallowed,
            l.ate.map_or("-".into(), |a| format!("{a:.3}")),
            l.ate.map_or("    ".into(), |a| format!("{:>3.0}%", 100.0 * a / l.swallowed.max(1e-12))), l.removal,
            l.young, l.per_event, l.pregnancy_h, l.interval_h,
            l.first_breed_h.map_or("-".into(), |h| format!("{h:.1}")), l.life_h, l.founding, l.founding_note,
            Level::name(l.level), if l.spill > 0.0 { format!("spill {:.2}", l.spill) } else { String::new() }
        );
    }

    if let Some((_, c)) = &prod {
        println!("\n## 2b. Measured intake per living body (all ages) a year, kg dry swallowed, by food (census ate_* over {})", c.window_label());
        let mut head = format!("  {:<15}", "lineage");
        for food in Food::ALL {
            head += &format!(" {:>10}", food.name());
        }
        println!("{head}");
        for f in Founder::ALL {
            let Some(per_s) = c.ate_per_body_s[f.index()] else { continue };
            let mut line = format!("  {:<15}", display_founder(f));
            for food in Food::ALL {
                line += &format!(" {:>10.4}", per_s[food.index()] * year_s);
            }
            println!("{line}");
        }
    }

    let wrows = tool::water_rows(&p, &vitals, effort, land);
    if production.is_empty() {
        print!("{}", tool::render_water_section(3, &p, &wrows, None));
        return;
    }

    println!("\n## Rimling and skewgaze");
    let (_, census) = prod.as_ref().expect("production comes from a census");
    let cfg = &p.fauna.founding.arrival;
    let leaf = production[&Level::LeafAll];
    let supply = leaf * cfg.rimling_take_share;
    let cohort = tool::founding_bodies(&p, Founder::Rimling, land).0
        .min(p.fauna.founder(Founder::Rimling).arrival_group as f64);
    let cohort_need = py::rimling_leaf_need(cohort, year_s / clocks.day_s, cfg);
    println!("  Rimling cohort of {cohort:.0} eggs and young needs {cohort_need:.3} kg leaf/year. Its {:.1}% share of all leaf supplies {supply:.3} kg/year.",
        100.0 * cfg.rimling_take_share);
    if let Some(r) = &census.rimlings {
        let [stand, vine, field] = r.leaf_per_s.map(|rate| rate * 3600.0);
        println!("  Rimling leaf eaten {:.3} kg/h (stands {stand:.3}, vines {vine:.3}, field {field:.3}).", stand + vine + field);
        println!("  Rimling stocks at window end: {:.0} eggs, {:.1} young, {:.0} landed, {:.0} flying.", r.eggs, r.young, r.landed, r.flying);
        for (eater, take) in tool::RIMLING_EATERS.into_iter().zip(r.catches) {
            println!("  {eater} took {:.2} rimlings/h ({:.4} kg/h).", take.heads_per_s * 3600.0, take.organic_per_s * 3600.0);
        }
        let emerged = r.emergence.heads_per_s * year_s * scale;
        let tissue = r.emergence.organic_per_s * year_s * scale;
        let pair_need = py::skewgaze_pair_need(&p.fauna, year_s);
        let pairs = py::bodies_supported(tissue, cfg.hunter_take_share, pair_need);
        println!("  Rimling emergence on this ground: {emerged:.0} heads/year, {tissue:.3} kg/year.");
        println!("  Skewgaze needs {pair_need:.3} kg rimling/year per pair. The hunters' {:.1}% take share feeds {pairs:.2} pairs.", 100.0 * cfg.hunter_take_share);
        println!("  Census at window end: {:.0} skewgaze pairs, {:.0} nest grounds, {:.0} nests, {:.0} chicks. Deliveries {:.2}/h ({:.4} kg/h).",
            r.skewgaze_pairs, r.skewgaze_grounds, r.skewgaze_nests, r.skewgaze_chicks,
            r.skewgaze_deliveries.heads_per_s * 3600.0, r.skewgaze_deliveries.organic_per_s * 3600.0);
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
        // A hunter's need is its row's (measured carrion where the census has it); a plant-eater
        // that also hunts is read as if it lived on prey alone, from its config.
        let (hunter_need, need_basis) = if h.level == Level::Hunter {
            (h.swallowed, h.swallowed_basis)
        } else {
            (py::swallowed_need(h.spend, h.young_cost, p.fauna.founder(h.f).yield_for(Food::Carrion)), "estimate")
        };
        println!(
            "  {} (need {:.2} kg carrion a year each, {need_basis}{}; founding {:.0}, {}):",
            display_founder(h.f), hunter_need,
            if h.level == Level::Hunter { "" } else { ", as if it lived on prey alone" }, h.founding, h.founding_note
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
                if n.is_nan() {
                    parts.push(format!("{} capacity unknown, left out", display_founder(*q)));
                    continue;
                }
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
        let vh_need = vh.swallowed;
        let fg_cap = cap20.get(&Founder::Browser.index()).copied().unwrap_or(0.0);
        println!("\n## 4. The Veilhound on frondgrazers alone (need {vh_need:.2} kg a year each, {}; frondgrazer {:.2} young a year, carcass {:.2} kg)", vh.swallowed_basis, fg.young, fg.carcass);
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
    print!("{}", tool::render_water_section(6, &p, &wrows, prod.as_ref().map(|(_, c)| c)));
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
    if middle.is_nan() {
        return "unknown (no measured supply)".into();
    }
    match py::excess(found, middle) {
        None => "within".into(),
        Some(x) => {
            let over_upper = py::excess(found, upper).map_or(String::new(), |y| format!(", x{y:.1} over even {upper_name}"));
            flags.push((x, format!("{who}: founded {found:.0} against {middle:.1} ({against}){over_upper}")));
            format!("OVER x{x:.1}{over_upper}")
        }
    }
}
