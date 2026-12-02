//! TURF-WATER: a read-only water budget for the springturf root zone. Changes nothing in the
//! sim; it reads a save, or builds a tiny plot, and prints what it finds.
//!
//! `turf_water budget SAVE`: the save's water and turf constants, and for every green turf
//! stand's root box: its plant-available capacity, the draw on it at full moisture split by
//! who draws (the stand itself, other turf, each other species), and the predicted time from
//! available water 0.37 to the cure line under that draw (the moisture ramps integrated).
//!
//! `turf_water plot SAVE START_HOUR GAME_HOURS FOLIAGE SOIL_ROWS`: a 12 x 12 column turf meadow
//! on soil rows 1..=SOIL_ROWS under the save's materials, flora config and day clock, every soil cell set to
//! available water 0.37, no rain (open budget, so the air cut is 1), one turf stand per
//! column with `FOLIAGE` foliage; stepped per tick with a tally every game tenth-hour:
//! soil water above the wilting point, the ledger's transpiration, the aquifer, free water.
use std::path::PathBuf;

use anyhow::{Context, Result};
use cubarium_session::{SimParams, prepare_loaded};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, Species, SpeciesConfig};
use rustc_hash::FxHashMap;
use serde_json::json;

const START: f64 = 0.37;

fn ramp(a: f64, sc: &SpeciesConfig) -> f64 {
    sc.moisture_at(a)
}

/// Soil cells of a stand's root box, as the plant step builds it (`RootCoords::new`).
fn box_cells(c: &VoxelConfig, view: &cubarium_voxel::VoxelView<'_>, x: u32, y: u32, z: u32, sc: &SpeciesConfig, out: &mut Vec<usize>) {
    out.clear();
    let span = sc.rooting_depth.min(y + 1);
    let wrap = c.wrap();
    for zz in wrap.z_span(z, sc.rooting_radius).iter() {
        for yy in y + 1 - span..=y {
            for x in wrap.x_span(x, sc.rooting_radius).iter() {
                let xx = i64::from(x);
                let i = c.index(xx, yy, zz);
                if view.material[i] == Material::Soil {
                    out.push(i);
                }
            }
        }
    }
}

fn pct(v: &mut [f64], q: usize) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_unstable_by(f64::total_cmp);
    v[(v.len() - 1) * q / 100]
}

fn budget(save: PathBuf) -> Result<()> {
    let p = prepare_loaded(&SimParams { threads: 4, ..Default::default() }, &save).map_err(anyhow::Error::msg)?;
    let world = &p.world;
    let c = world.config();
    let view = world.view();
    let fc = p.flora.config();
    let m = &c.materials;
    let (wp, fcap, cap) = (m.wilting_point(Material::Soil), m.field_capacity(Material::Soil), m.pore_capacity(Material::Soil));
    let vol = c.voxel_volume();
    let per_cell = (fcap - wp) * cap * vol;
    let at_speed = c.climate.at_speed(&c.day);
    let speed = at_speed.shower.lambda_max_per_h / c.climate.shower.lambda_max_per_h;
    let turf = fc.species(Species::Springturf);
    let air = fc.transpiration_scale_of(&view);
    let day_s = c.day.day_s();
    let hour_s = day_s / 24.0;
    println!("{}", json!({
        "tick": world.tick(), "voxel_m": c.voxel_m, "day_length_min": c.day.length_min, "day_s": day_s,
        "game_hour_s": hour_s, "dt": DT, "weather_speed": speed,
        "closed_water_budget": c.closed_water_budget, "rain_m_per_s_R0": c.rain_m_per_s,
        "evaporation_m_per_s": c.evaporation_m_per_s,
        "soil": {"pore_capacity": cap, "field_capacity": fcap, "wilting_point": wp,
                 "permeability_per_s": m.permeability_per_s(Material::Soil),
                 "available_m3_per_cell_at_1": per_cell},
        "layers": [c.soil_layer_first_rows, c.soil_layer_max], "layer_growth": c.soil_layer_growth,
        "plant_night_factor": c.day.plant_night_factor, "daylight_share": c.day.daylight,
        "air_scale_now": air, "rh_now": world.rh(), "in_dry_season": world.in_dry_season(),
        "year": world.year().map(|y| (y.number, y.phase)),
        "transpiration_vpd_floor": fc.transpiration_vpd_floor, "transpiration_vpd_ref": fc.transpiration_vpd_ref,
        "step_every": fc.step_every, "groundcover_field": fc.groundcover_field,
    }));
    println!("climate {}", serde_json::to_string(&c.climate)?);
    println!("weather_counts {}", serde_json::to_string(&world.weather().counts)?);
    println!("last_finished {}", serde_json::to_string(&world.weather().last_finished())?);
    for sp in Species::ALL {
        let sc = fc.species(sp);
        println!("species {} depth {} radius {} transp {:e} wilt {} full {} cure_water {} resume {} cure_after_s {} alpha {} wood_max {} foliage_kg {} sla {}",
            sp.name(), sc.rooting_depth, sc.rooting_radius, sc.transpiration_m_per_s, sc.wilt_water, sc.full_water,
            sc.cure_water, sc.cure_resume_water, sc.cure_after_s, sc.alpha, sc.wood_max, sc.foliage_kg_per_unit,
            sc.specific_leaf_area_m2_per_kg);
    }
    let fv = p.flora.view();
    anyhow::ensure!(fv.field.cells().is_empty(), "this stand budget needs a stand-based save");
    let (areas, _) = p.flora.transpiring_ground_m2(c);
    if std::env::var_os("TURF_WATER_TIME_AREAS").is_some() {
        // The cost of the ground-area pass the plant step makes once a step.
        let mut ms = Vec::new();
        for _ in 0..20 {
            let t = std::time::Instant::now();
            std::hint::black_box(p.flora.transpiring_ground_m2(c));
            ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        ms.sort_by(f64::total_cmp);
        eprintln!("transpiring_ground_m2 over {} stands: min {:.3} ms, median {:.3} ms, max {:.3} ms",
            areas.len(), ms[0], ms[10], ms[19]);
        let mut ms: Vec<_> = p.flora.time_transpiring_ground_slices(c).into_iter()
            .map(|t| t.as_secs_f64() * 1e3).collect();
        ms.sort_by(f64::total_cmp);
        eprintln!("transpiring_ground_m2 over {} slices: min {:.3} ms, median {:.3} ms, max {:.3} ms",
            ms.len(), ms[0], ms[ms.len() / 2], ms[ms.len() - 1]);
    }
    // Per soil cell: the draw at mu = 1, air = 1 (m3/s), by species: each stand's demand
    // spread evenly over its box (the drink's share is proportional to drinkable water,
    // even over a box of even fill).
    // Index COUNT keeps the dormant cohort visible even when it draws zero.
    let n = Species::COUNT + 1;
    let mut dens: FxHashMap<u32, Vec<f64>> = FxHashMap::default();
    let mut cells = Vec::new();
    let mut foliage = vec![Vec::new(); n];
    let mut stands_n = vec![0usize; n];
    for (s, &area) in fv.stands.iter().zip(&areas) {
        let sc = fc.species(s.species);
        let d = sc.transpiration_m_per_s * area;
        let slot = if s.cured { Species::COUNT } else { s.species.index() };
        stands_n[slot] += 1;
        foliage[slot].push(s.foliage);
        if d <= 0.0 { continue; }
        box_cells(c, &view, s.site.x, s.site.y, s.site.z, sc, &mut cells);
        if cells.is_empty() {
            continue;
        }
        let per = d / cells.len() as f64;
        for &i in &cells {
            dens.entry(i as u32).or_insert_with(|| vec![0.0; n])[slot] += per;
        }
    }
    for k in 0..n {
        let name = if k < Species::COUNT { Species::ALL[k].name() } else { "CURED(all species)" };
        let f = &mut foliage[k];
        let sum: f64 = f.iter().sum();
        println!("green {} stands {} foliage_sum {:.0} p50 {:.3} p90 {:.3}", name, stands_n[k], sum, pct(f, 50), pct(f, 90));
    }
    // Per green turf box.
    let ti = Species::Springturf.index();
    let (mut hours, mut own_s, mut oturf_s, mut other_s, mut caps, mut ncells, mut start_rate) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut by_species = vec![0.0; n];
    let mut own_total = 0.0;
    let mut cap_total = 0.0;
    let mut neighbours = Vec::new();
    for (s, &area) in fv.stands.iter().zip(&areas) {
        if s.species != Species::Springturf || s.cured {
            continue;
        }
        box_cells(c, &view, s.site.x, s.site.y, s.site.z, turf, &mut cells);
        if cells.is_empty() {
            continue;
        }
        let capm3 = cells.len() as f64 * per_cell;
        let mut draw = vec![0.0; n];
        for &i in &cells {
            if let Some(v) = dens.get(&(i as u32)) {
                for k in 0..n {
                    draw[k] += v[k];
                }
            }
        }
        let own = turf.transpiration_m_per_s * area;
        let total: f64 = draw.iter().sum();
        // How many green turf stands share its box: stands whose sites lie within 2r+1.
        neighbours.push((draw[ti] / own.max(1e-30)) as f64);
        own_total += own;
        for k in 0..n {
            by_species[k] += draw[k];
        }
        cap_total += capm3;
        own_s.push(own / total);
        oturf_s.push((draw[ti] - own) / total);
        other_s.push((total - draw[ti]) / total);
        caps.push(capm3);
        ncells.push(cells.len() as f64);
        start_rate.push(total / capm3);
        // dA/dt = -(sum_k draw_k * ramp_k(A)) / cap, A from 0.37 to the cure line, 1 s steps.
        let mut a = START;
        let mut t = 0.0;
        while a > turf.cure_water && t < 30.0 * day_s {
            let mut r = 0.0;
            for sp in Species::ALL {
                let k = sp.index();
                if draw[k] > 0.0 {
                    r += draw[k] * ramp(a, fc.species(sp));
                }
            }
            r += draw[Species::COUNT] * ramp(a, turf);
            if r <= 0.0 {
                t = f64::INFINITY;
                break;
            }
            a -= r / capm3;
            t += 1.0;
        }
        hours.push(t / hour_s);
    }
    // Soil rows under each green turf stand's own site within its rooting depth, and the
    // whole soil run below the site (where a deeper root could reach).
    let mut own_rows = [0usize; 9];
    let mut run_rows: Vec<f64> = Vec::new();
    for s in fv.stands {
        if s.species != Species::Springturf || s.cured {
            continue;
        }
        let (mut rows, mut run, mut in_run) = (0usize, 0u32, true);
        let mut y = i64::from(s.site.y);
        while y >= 0 {
            let soil = view.material[c.index(i64::from(s.site.x), y as u32, s.site.z)] == Material::Soil;
            if in_run && soil {
                run += 1;
            } else {
                in_run = false;
            }
            if soil && i64::from(s.site.y) - y < i64::from(turf.rooting_depth) {
                rows += 1;
            }
            y -= 1;
        }
        own_rows[rows.min(8)] += 1;
        run_rows.push(f64::from(run));
    }
    println!("soil rows in own column within rooting depth {}: {:?}", turf.rooting_depth, own_rows);
    println!("soil run under site, rows: p10 {} p50 {} p90 {}", pct(&mut run_rows, 10), pct(&mut run_rows, 50), pct(&mut run_rows, 90));
    let total_draw: f64 = by_species.iter().sum();
    println!("green_turf_boxes {}", hours.len());
    println!("box_cells p50 {} cap_m3 p50 {:.6}", pct(&mut ncells, 50), pct(&mut caps, 50));
    println!("draw on turf boxes at mu=1 air=1: total {:.4} m3/s; own {:.4}", total_draw, own_total);
    for k in 0..n {
        let name = if k < Species::COUNT { Species::ALL[k].name() } else { "CURED(all species)" };
        if by_species[k] > 0.0 || k == Species::COUNT {
            println!("  from {} {:.4} m3/s share {:.4}", name, by_species[k], by_species[k] / total_draw);
        }
    }
    println!("per-box share own p50 {:.3} other_turf p50 {:.3} other_species p50 {:.3} (p90 {:.3})",
        pct(&mut own_s, 50), pct(&mut oturf_s, 50), pct(&mut other_s, 50), pct(&mut other_s, 90));
    println!("turf-draw / own-draw (overlap factor) p10 {:.2} p50 {:.2} p90 {:.2}", pct(&mut neighbours, 10), pct(&mut neighbours, 50), pct(&mut neighbours, 90));
    println!("initial loss rate, available per s, p50 {:.3e}; per game hour {:.3}", pct(&mut start_rate, 50), pct(&mut start_rate, 50) * hour_s);
    println!("predicted game hours 0.37 -> {} at air=1: p10 {:.3} p50 {:.3} p90 {:.3}", turf.cure_water, pct(&mut hours, 10), pct(&mut hours, 50), pct(&mut hours, 90));
    println!("  at this save's air {:.3}: p50 {:.3}", air, pct(&mut hours, 50) / air.max(1e-9));
    println!("root-zone capacity of green turf boxes {:.3} m3 (overlapping); mm of available water per column per soil row at 1: {:.2}",
        cap_total, per_cell / c.cell_area() * 1000.0);
    Ok(())
}

fn plot(save: PathBuf, start_hour: f64, game_hours: f64, foliage: f64, rows: u32) -> Result<()> {
    let p = prepare_loaded(&SimParams { threads: 1, ..Default::default() }, &save).map_err(anyhow::Error::msg)?;
    let sc = p.world.config();
    let (w, h, d) = (12u32, 10u32, 12u32);
    let mut cfg = VoxelConfig {
        width: w,
        height: h,
        depth: d,
        voxel_m: sc.voxel_m,
        seed: 7,
        rain_m_per_s: 0.0,
        materials: sc.materials,
        soil_layer_first_rows: sc.soil_layer_first_rows,
        soil_layer_growth: sc.soil_layer_growth,
        soil_layer_max: sc.soil_layer_max,
        ..VoxelConfig::default()
    };
    cfg.day = sc.day;
    cfg.day.start_hour = start_hour;
    cfg.closed_water_budget = false;
    let mut world = World::empty(cfg);
    let mats = sc.materials;
    let (wp, fcap, cap) = (mats.wilting_point(Material::Soil), mats.field_capacity(Material::Soil), mats.pore_capacity(Material::Soil));
    let fill = wp + START * (fcap - wp);
    let vol = world.config().voxel_volume();
    for z in 0..d {
        for x in 0..i64::from(w) {
            for y in 1..=rows {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fill * cap * vol });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut fconf: FloraConfig = p.flora.config().clone();
    // A closed plot: no newcomers, so the tally is the turf's own.
    for sp in Species::ALL {
        fconf.species_mut(sp).propagule_rate = 0.0;
    }
    let mut flora = Flora::new(fconf);
    let turf = flora.config().species(Species::Springturf).clone();
    // A founder's foliage is `alpha * wood` (`Flora::founder_stand`).
    let wood = foliage / turf.alpha;
    let mut seeded = 0;
    for z in 0..d {
        for x in 0..i64::from(w) {
            if flora.apply(&world, Command::Seed { x, z, species: Species::Springturf, wood }) {
                seeded += 1;
            }
        }
    }
    let root = turf.rooting_depth.min(rows);
    let above_wp = |world: &World| -> (f64, f64) {
        let v = world.view();
        let (mut m3, mut top4) = (0.0, 0.0);
        for z in 0..d {
            for x in 0..i64::from(w) {
                for y in 1..=rows {
                    let i = v.config.index(x, y, z);
                    let a = (v.pore(i) - wp).max(0.0) * cap * vol;
                    m3 += a;
                    if y + root > rows {
                        top4 += a;
                    }
                }
            }
        }
        (m3, top4 / (f64::from(w * d) * f64::from(root) * (fcap - wp) * cap * vol))
    };
    let hour_s = world.config().day.day_s() / 24.0;
    let ticks = (game_hours * hour_s / DT).round() as u64;
    let every = ((hour_s / 10.0) / DT).round() as u64;
    let (s0, _) = above_wp(&world);
    let l0 = world.view().ledger.transpiration_out;
    let aq0 = world.config().aquifer_volume_for_head(world.aquifer_head_m());
    println!("plot {}x{} columns, soil rows 1..={rows}, seeded {seeded} turf, start {start_hour} h, foliage {foliage}, wood {wood:.4}, game hour {hour_s} s", w, d);
    println!("tick game_h daylight plant_night green cured foliage_sum soil_above_wp_m3 root_rows_available transpired_m3 aquifer_gain_m3 free_m3 unaccounted_m3 median_box_available");
    for k in 0..=ticks {
        if k % every == 0 {
            let fv = flora.view();
            let (green, cured, fol) = fv.stands.iter().fold((0, 0, 0.0), |(g, c, f), s| {
                if s.cured { (g, c + 1, f + s.foliage) } else { (g + 1, c, f + s.foliage) }
            });
            let (s, a) = above_wp(&world);
            let v = world.view();
            let tr = v.ledger.transpiration_out - l0;
            let aq = world.config().aquifer_volume_for_head(world.aquifer_head_m()) - aq0;
            let free: f64 = v.free.iter().sum::<f64>() * vol;
            let mut cells = Vec::new();
            let mut boxes = Vec::new();
            for stand in fv.stands {
                let site = stand.site;
                box_cells(v.config, &v, site.x, site.y, site.z, &turf, &mut cells);
                if !cells.is_empty() {
                    boxes.push(cells.iter().map(|&i| (v.pore(i) - wp) / (fcap - wp)).sum::<f64>() / cells.len() as f64);
                }
            }
            println!("{} {:.2} {:.2} {:.2} {} {} {:.3} {:.6} {:.4} {:.6} {:.6} {:.6} {:.2e} {:.5}",
                k, k as f64 * DT / hour_s, world.life_daylight(), world.plant_night_scale(), green, cured, fol, s, a, tr, aq, free,
                s0 - s - tr - aq - free, pct(&mut boxes, 50));
        }
        if k < ticks {
            world.step();
            flora.step_clocked(&mut world, 1);
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().context("MODE: budget | plot")?;
    let save = PathBuf::from(args.next().context("SAVE")?);
    match mode.as_str() {
        "budget" => budget(save),
        "plot" => {
            let start: f64 = args.next().context("START_HOUR")?.parse()?;
            let hours: f64 = args.next().context("GAME_HOURS")?.parse()?;
            let foliage: f64 = args.next().context("FOLIAGE")?.parse()?;
            let rows: u32 = args.next().context("SOIL_ROWS")?.parse()?;
            plot(save, start, hours, foliage, rows)
        }
        _ => anyhow::bail!("MODE: budget | plot"),
    }
}
