//! Follow a saved cycle clock in five civil-minute bins with live water cadence.
//! Usage: night_grass SAVE OUT THREADS [baseline]. Set CUBARIUM_TRACE_CURES for
//! exact transition reads on stderr. Each end,TICK closes an interval in that stream.
//! Counts and histograms sum stands and occupied field face-equivalents. Distributions
//! take one sample per stand or species stock; water uses the same establishment probe
//! at each support face.
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use cubarium_session::{create, prepare_loaded, store, view_state, SimParams};
use cubarium_voxel::weather::DayMode;
use cubarium_voxel_flora::{establishment_gates_with_sky, Species};
use cubarium_voxel_sim::Sim;
use serde_json::{json, Value};

#[derive(Default)]
struct Population {
    green: f64,
    cured: f64,
    tissue: [f64; 3],
    water: Vec<f64>,
    dry_green: Vec<f64>,
    age_cured: Vec<f64>,
    wilt_green: [f64; 5],
    film_target: [f64; 9],
    water_bands: [f64; 3],
}

// Nearest lower order statistic, including endpoints. Null for an empty population.
fn distribution(values: &mut [f64]) -> Option<[f64; 7]> {
    if values.is_empty() { return None; }
    values.sort_unstable_by(f64::total_cmp);
    Some([0, 10, 25, 50, 75, 90, 100].map(|q| values[(values.len() - 1) * q / 100]))
}

#[derive(Default)]
struct Counts {
    events: [[u64; 3]; Species::COUNT],
    flux: [f64; 3],
}

fn sample(sim: &Sim, previous: &mut Option<Counts>, out: &mut impl Write, phase: &str) -> Result<()> {
    let world = sim.world();
    let view = world.view();
    let fv = sim.flora().view();
    let mut pops: [Population; Species::COUNT] = std::array::from_fn(|_| Population::default());
    let stands = fv.stands.iter().map(|s| {
        (s.site, s.species, s.cured, s.dry_s, s.moisture, [s.foliage, s.wood, s.reserve], 1.0)
    });
    let field = fv.field.sorted().flat_map(|cell| cell.stocks.iter().map(move |s| {
        let faces = s.cover * f64::from(cell.faces);
        (cell.site, s.species, s.cured, s.dry_s, s.moisture, [s.foliage, s.wood, s.reserve], faces)
    }));
    for (site, species, cured, dry_s, moisture, tissue, faces) in stands.chain(field) {
        let sc = fv.config.species(species);
        let p = &mut pops[species.index()];
        if cured {
            p.cured += faces;
            p.age_cured.push(dry_s);
        } else {
            p.green += faces;
            p.dry_green.push(dry_s);
            p.wilt_green[usize::from(view_state::wilt_level(moisture))] += faces;
        }
        for (total, stock) in p.tissue.iter_mut().zip(tissue) { *total += stock; }
        // The root mean is the instantaneous, post-step value. The transition
        // stream separately records the exact pre-withdrawal read used for a cure.
        let sky = if sc.dark_damp > 0.0 {
            view.sky_visibility(i64::from(site.x), site.y, site.z)
        } else { 1.0 };
        let water = establishment_gates_with_sky(&view, site, sc, sky, 0.0, 0.0).mean_water.unwrap_or(0.0);
        p.water.push(water);
        let band = if water < sc.cure_water { 0 } else if water < sc.cure_resume_water { 1 } else { 2 };
        p.water_bands[band] += faces;
        let film = fv.ground_at(site).map_or(0.0, |g| g.film);
        let level = if film > 0.0 { (8.0 * view_state::film_strength(film, fv.config)).round() as usize } else { 0 };
        p.film_target[level] += faces;
    }
    let mut now = Counts::default();
    let mut species = Vec::<Value>::new();
    for sp in Species::ALL {
        let i = sp.index();
        let p = &mut pops[i];
        // One field stock disappearing is one extinction event. Partial area loss
        // does not count as a death, just as losing foliage does not kill a stand.
        let died = fv.ledger.deaths_by_cause.iter().map(|row| row[i]).sum::<u64>()
            + fv.ledger.cover_extinct[i];
        let events = [fv.ledger.cures[i], fv.ledger.cure_wakes[i], died];
        now.events[i] = events;
        let delta = previous.as_ref().map(|last| [0,1,2].map(|k| events[k] - last.events[i][k]));
        species.push(json!({
            "species":sp.name(), "green":p.green, "cured":p.cured, "dead_total":died,
            "cures_wakes_deaths_interval":delta, "foliage_wood_reserve":p.tissue,
            "water":distribution(&mut p.water), "below_cure_between_above_resume":p.water_bands,
            "dry_s_green":distribution(&mut p.dry_green), "dormant_s_cured":distribution(&mut p.age_cured),
            "green_wilt_levels":p.wilt_green, "film_target_levels_at_stands":p.film_target
        }));
    }
    let l = view.ledger;
    now.flux = [l.rain_in, l.evaporation_out, l.transpiration_out];
    let flux = previous.as_ref().map(|last| [0,1,2].map(|k| now.flux[k] - last.flux[k]));
    let row = json!({
        "tick":world.tick(), "hour":24.0 * world.day_phase(), "phase":phase,
        "daylight":world.life_daylight(), "plant_night_scale":world.plant_night_scale(),
        "weather":format!("{:?}",view.weather.mode), "rain_m_per_s":view.weather.rain_m_per_s,
        "rain_evap_transpire_interval_m3":flux, "species":species
    });
    writeln!(out, "{row}")?;
    out.flush()?;
    eprintln!("end,{}", world.tick());
    *previous = Some(now);
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let save = PathBuf::from(args.next().context("SAVE")?);
    let out = PathBuf::from(args.next().context("OUT")?);
    let threads = args.next().context("THREADS")?.to_string_lossy().parse::<usize>()?;
    let baseline = args.next().is_some_and(|s| s == "baseline");
    std::fs::create_dir_all(&out)?;
    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let p = prepare_loaded(&SimParams { threads, ..Default::default() }, &save).map_err(anyhow::Error::msg)?;
    let day = p.world.config().day;
    ensure!(day.mode == DayMode::Cycle, "expected cycle clock");
    let mut sim = create::ready_sim(p.world, p.flora, p.fauna, p.exec.sim_config());
    let mut file = BufWriter::new(std::fs::File::create_new(out.join("samples.jsonl"))?);
    let mut previous = None;
    sample(&sim, &mut previous, &mut file, "start")?;
    if baseline { return Ok(()); }
    let (rise,set) = day.cycle_rise_set();
    let start = sim.world().tick();
    let phase0 = day.cycle_phase(start);
    let ticks_per_day = day.day_s() * f64::from(cubarium_voxel::TICK_HZ);
    let next_tick = |phase: f64| start + ((phase - phase0).rem_euclid(1.0) * ticks_per_day).round() as u64;
    let phases = [(set, "dusk"), (0., "midnight"), (rise - 5.0 / 1440.0, "predawn"), (10.0 / 24.0, "morning")];
    let mut stops = std::collections::BTreeMap::new();
    let finish = next_tick(phases[3].0);
    for slot in 0..288 {
        let tick = next_tick(f64::from(slot) / 288.0);
        if tick > start && tick <= finish { stops.insert(tick, ""); }
    }
    for (phase,name) in phases { stops.insert(next_tick(phase), name); }
    for (tick,name) in stops {
        while sim.world().tick() < tick { sim.step(); }
        sample(&sim, &mut previous, &mut file, name)?;
        if !name.is_empty() {
            let (w,f,a) = sim.layers();
            store::save_whole(&Path::new(&out).join(name), w, f, &a.clone_for_save())?;
        }
    }
    Ok(())
}
