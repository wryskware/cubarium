//! **World 5 run** (BONDS-WORLD5, 2026-12-06): found the owner's World 5 landform fresh, the way
//! the app's New world picker does on this branch, run its ecology headless and keep the world
//! as a save the app loads.
//!
//! ```text
//! cargo run --release -p cubarium --example world5_run -- out=DIR [minutes=M | days=D]
//!     [census_min=2] [save_min=60] [max_wall_min=0] [threads=12] [check_load=1] [load=DIR]
//!     [config=config/desktop/terrarium-512.toml] [terrain=terrain-stack] [size=512,256,512]
//!     [seed=12185371085759828398] [log=PATH] [stop_at=LINEAGE:N]
//!     [water_backend=cpu|gpu] [set=PATH=VALUE ...] [keep_at=M1,M2,...]
//! ```
//!
//! `stop_at=bellwing:1000` ends the run at the first census with more than N of that lineage
//! alive (BELLWING-LIFE's old arm: the point is made). Every census carries an `eco` block
//! (bellwings by age, deaths by cause; lanternberry flowers, visits and fruit set; seedporters
//! and tree-guard colonies with what they ate; each lineage's share of body-ticks).
//!
//! **Founding** (no `load=`): the app's own path, driven headless. The picker
//! (`game/ui/new_world.gd` `spec()`, `generate()`, `_pick()`) sends the `w512` size's config
//! (`game/data/catalog.json`: `config/desktop/terrarium-512.toml`), the stacked masses'
//! terrain and size (`terrain-stack`, 512 x 256 x 512) and the typed seed; no climate (the
//! size's own, `tropical_jungle`) and no water level (the slider is hidden for a planned
//! landform). The shell then calls `Session::generate_candidates` and `Session::promote_into`
//! (`game/main.gd` `found_candidate`), which draw the terrain candidate
//! (`founding::terrain_candidate`) and found it (`founding::found_picked`). This tool makes the
//! same `Session` calls with one candidate at the given seed (candidate 0 takes `spec.seed`),
//! paused, and writes the founded world with `Session::save_blocking` (the app's save writer,
//! `store::save_whole`) into `out`.
//!
//! **Running**: the save is read back through `prepare_loaded` (what the app's Load runs) into a
//! `Sim` built as the session installs one (`create::ready_sim`, play speed 1, the exec's water
//! fidelity), stepped unpaced. A census every `census_min` world minutes (summary and lake lines on
//! stdout, and the whole census as a JSON line in `log`, default `out/../census.jsonl`); a save
//! into `out` every `save_min` world minutes (older snapshots pruned, so `out` holds one) and at
//! the end. SIGTERM or SIGINT ends the run at the next tick and still writes the save; so does
//! `max_wall_min` of stepping. With `check_load=1` the final save is read back again and its
//! census compared with the census taken just before it was written.
//! `minutes` is elapsed time from the starting save. `keep_at` names absolute world minutes
//! since tick 0, with full saves in `out/keep-<minute>/` that are never pruned.
//! Overrides are applied to the loaded layers before the first tick.
//!
//! Census columns (text line): `day`, world `min`, `tick`; per lineage `name=alive/adults/
//! juveniles/pups/eggs`; Veilhounds: packs, pairs, loners and strays by the odour read-out
//! (`social::groups`, the packs holding a Veilhound), dens (distinct dens of living hounds),
//! the ledger's marks laid, pairings, meetings, yields, chases, draws, fights, litters, pups
//! born, and deaths by cause; plants: stands (and ground cover faces) per kind; the arrival
//! roster: each lineage on it `pending` or `arrived@minute`.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cubarium_observatory::query;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams, WorldSpec, create, prepare_loaded, store};
use cubarium_voxel::profile::{self, Phase};
use cubarium_voxel::{DT, TICK_HZ, WaterBackend, registry};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{Departure, Founder};
use cubarium_voxel_flora::{DeathCause, Site, Species as Plant};
use cubarium_voxel_sim::{Sim, params::Params, saved};
use serde_json::{Value, json};

/// World 5's terrain seed (its save's `meta.json`).
const WORLD5_SEED: u64 = 12185371085759828398;
const VH: Founder = Founder::Chorister;
const TICKS_PER_MIN: u64 = 60 * TICK_HZ as u64;
// The same wet-column cutoff as water_table's drawdown measurement.
const STANDING_M: f64 = 0.05_f32 as f64;

fn arg<'a>(args: &'a [String], k: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix(k))
}

fn num<T: std::str::FromStr>(args: &[String], k: &str, default: T) -> T {
    arg(args, k).map_or(default, |s| s.parse().unwrap_or_else(|_| panic!("bad {k}{s}")))
}

/// Peak and current resident memory, MiB (`/proc/self/status`).
fn memory_mb() -> (f64, f64) {
    let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
            .map_or(f64::NAN, |kb| kb / 1024.0)
    };
    (field("VmHWM:"), field("VmRSS:"))
}

fn lineage(name: &str) -> &str {
    if name == VH.name() { "veilhound" } else { name }
}

/// The census as JSON and a text summary. The lake's interval fields go in the run log.
fn census(sim: &Sim) -> (Value, String) {
    let (world, flora, fauna) = sim.layers();
    let pops = query::populations(flora, fauna);
    let clock = query::clock(world);
    let tick = world.tick();
    let minute = tick as f64 * DT / 60.0;
    let day = minute * 60.0 / clock.day_length_s;
    let mut line = format!("CENSUS day={day:.3} min={minute:.2} tick={tick} |");
    for a in &pops.animals {
        line.push_str(&format!(" {}={}/{}/{}/{}/{}", lineage(&a.species), a.alive, a.adults, a.juveniles, a.pups, a.eggs));
    }
    // Veilhounds: the odour read-out's packs holding a hound, and their dens.
    let view = fauna.view();
    let hounds: Vec<u64> = view.animals.iter().filter(|a| a.founder == Some(VH)).map(|a| a.id).collect();
    let is_hound = |id: &u64| hounds.contains(id);
    let read = cubarium_voxel_fauna::social::groups(fauna);
    let packs: Vec<&cubarium_voxel_fauna::social::Group> =
        read.groups.iter().filter(|g| g.grown.iter().chain(g.dependants.iter()).any(is_hound)).collect();
    let pairs: usize = packs.iter().map(|g| g.pairs.len()).sum();
    let loners = read.loners.iter().filter(|id| is_hound(id)).count();
    let strays = read.strays.iter().filter(|id| is_hound(id)).count();
    let dens: BTreeSet<(u32, u32, u32)> =
        hounds.iter().filter_map(|&id| fauna.den_of(id)).map(|s| (s.x, s.y, s.z)).collect();
    let l = &view.ledger;
    let vh_deaths: Vec<(String, u64)> = Departure::ALL
        .iter()
        .filter(|d| d.is_death())
        .map(|&d| (d.name().to_string(), l.departed_founder(VH, d)))
        .filter(|(_, n)| *n > 0)
        .collect();
    let vh_pop = &pops.animals[VH.index()];
    let vh = json!({
        "alive": vh_pop.alive, "pups": vh_pop.pups,
        "packs": packs.len(), "pairs": pairs, "loners": loners, "strays": strays,
        "pack_sizes": packs.iter().map(|g| json!([g.label, g.grown.len(), g.dependants.len()])).collect::<Vec<_>>(),
        "dens": dens.len(),
        "marks_laid": l.marks_laid, "pairings": l.pairings, "dens_taken": l.dens_taken, "dens_forgotten": l.dens_forgotten,
        "meetings": l.meetings, "yields": l.meeting_yields, "chases": l.meeting_chases,
        "draws": l.meeting_draws, "fights": l.meeting_fights,
        "litters": l.litters, "pups_born": l.pups_born, "pups_independent": l.pups_independent,
        "deaths": vh_deaths,
    });
    line.push_str(&format!(
        " | veilhound packs={} pairs={pairs} loners={loners} strays={strays} pups={} dens={} marks={} pairings={} meetings={} yields={} chases={} draws={} fights={} litters={} pups_born={} deaths[{}]",
        packs.len(),
        vh_pop.pups,
        dens.len(),
        l.marks_laid,
        l.pairings,
        l.meetings,
        l.meeting_yields,
        l.meeting_chases,
        l.meeting_draws,
        l.meeting_fights,
        l.litters,
        l.pups_born,
        vh_deaths.iter().map(|(c, n)| format!("{c}={n}")).collect::<Vec<_>>().join(" "),
    ));
    line.push_str(" | deaths");
    for a in &pops.animals {
        if a.deaths > 0 {
            line.push_str(&format!(" {}={}", lineage(&a.species), a.deaths));
        }
    }
    line.push_str(" | plants");
    for p in &pops.plants {
        match p.cover_faces {
            Some(c) => line.push_str(&format!(" {}={}(cover {:.0})", p.species, p.stands, c)),
            None => line.push_str(&format!(" {}={}", p.species, p.stands)),
        }
    }
    // The arrival roster.
    let roster = fauna.arrivals();
    let mut arrivals = Vec::new();
    line.push_str(" | roster");
    for f in Founder::ALL {
        let r = roster.of(f);
        let state = match r.state {
            ArrivalState::Off => continue,
            ArrivalState::Pending => "pending",
            ArrivalState::Arrived => "arrived",
        };
        let at = roster.arrival_minute(f);
        match at {
            Some(m) => line.push_str(&format!(" {}=arrived@{m:.1}", lineage(f.name()))),
            None => line.push_str(&format!(" {}={state}", lineage(f.name()))),
        }
        arrivals.push(json!({
            "lineage": lineage(f.name()), "state": state, "arrived_min": at,
            "arrived_bodies": r.arrived_bodies, "arrived_units": r.arrived_units,
            "group": r.group, "ceiling": r.ceiling, "group_bodies": r.group_bodies,
            "checked_s": r.checked_s, "supply_kg_yr": r.supply_kg_yr, "need_kg_yr": r.need_kg_yr,
            "checks": r.checks, "ready_checks": r.ready_checks, "ready_since_s": r.ready_since_s,
        }));
    }
    let eco = eco(sim);
    line.push_str(&format!(" | eco {}", eco_line(&eco)));
    let lake = lake_census(sim, day, pops.animals[Founder::RippleSnail.index()].alive);
    let value = json!({
        "tick": tick, "minute": minute, "day": day, "clock": clock.time_of_day.clone(),
        "populations": pops, "veilhound": vh, "eco": eco, "lake": lake,
        "roster": { "founded_s": roster.founded_s, "next_check_s": roster.next_check_s, "lineages": arrivals },
    });
    (value, line)
}

struct CensusWindow {
    tick: u64,
    stepping: Duration,
    flora_nanos: u64,
    frond_deaths: [u64; DeathCause::COUNT],
}

impl CensusWindow {
    fn start(sim: &Sim) -> Self {
        let ledger = sim.flora().view().ledger;
        Self {
            tick: sim.world().tick(),
            stepping: Duration::ZERO,
            flora_nanos: profile::nanos(Phase::FloraStep),
            frond_deaths: ledger.deaths_by_cause.map(|by_species| by_species[Plant::Umbrellafrond.index()]),
        }
    }

    fn report(&mut self, sim: &Sim, lake: &mut Value) {
        let next = Self::start(sim);
        let ticks = next.tick - self.tick;
        lake["timing"] = json!({
            "ticks": ticks,
            "tick_ms_mean": (ticks > 0).then(|| self.stepping.as_secs_f64() * 1000.0 / ticks as f64),
            "plant_ms_per_tick": (ticks > 0).then(|| (next.flora_nanos - self.flora_nanos) as f64 / 1e6 / ticks as f64),
        });
        let deaths: serde_json::Map<String, Value> = DeathCause::ALL.into_iter().map(|cause| {
            let i = cause.index();
            (cause.name().to_string(), json!(next.frond_deaths[i] - self.frond_deaths[i]))
        }).collect();
        lake["umbrellafrond"]["deaths"] = Value::Object(deaths);
        *self = next;
    }
}

fn lake_census(sim: &Sim, day: f64, snails: u32) -> Value {
    let (world, flora, _) = sim.layers();
    let view = world.view();
    let fv = flora.view();
    let cfg = world.config();
    let mut lake_bed = rustc_hash::FxHashSet::default();
    let (mut wet, mut surface_sum) = (0usize, 0.0);
    // Match water_table: the drain cell is over the bed, unless it has filled with ground.
    for &(x, y, z) in world.lake_drain() {
        if y == 0 {
            continue;
        }
        lake_bed.insert(Site { x, y: y - 1, z });
        let bed = if view.material_at(i64::from(x), y, z).is_solid() { y } else { y - 1 };
        let depth = view.standing_depth_m(i64::from(x), bed, z);
        if depth >= STANDING_M {
            wet += 1;
            surface_sum += f64::from(bed + 1) * cfg.voxel_m + depth;
        }
    }

    let reed_rootstock = fv.config.species(Plant::Siphonreed).rootstock_after_s > 0.0;
    let (mut reeds, mut dormant, mut reed_foliage) = (0, 0, 0.0);
    let (mut fronds, mut cured, mut frond_foliage, mut reserve) = (0, 0, 0.0, 0.0);
    let (mut velvet_faces, mut velvet_bed_faces) = (0.0, 0.0);
    for stand in fv.stands {
        match stand.species {
            Plant::Siphonreed => {
                reeds += 1;
                dormant += usize::from(stand.cured && reed_rootstock);
                reed_foliage += stand.foliage;
            }
            Plant::Umbrellafrond => {
                fronds += 1;
                cured += usize::from(stand.cured);
                frond_foliage += stand.foliage;
                reserve += stand.reserve;
            }
            // With the field off, each ground-cover stand occupies one face.
            Plant::Velvetpad => {
                velvet_faces += 1.0;
                if lake_bed.contains(&stand.site) {
                    velvet_bed_faces += 1.0;
                }
            }
            _ => {}
        }
    }
    for cell in fv.field.sorted() {
        if let Some(stock) = cell.stock(Plant::Velvetpad) {
            let faces = stock.cover * f64::from(cell.faces);
            velvet_faces += faces;
            if lake_bed.contains(&cell.site) {
                velvet_bed_faces += faces;
            }
        }
    }

    let (mut film_sites, mut film_biomass) = (0, 0.0);
    let (mut wet_sites, mut wet_biomass) = (0, 0.0);
    let (mut bed_sites, mut bed_biomass) = (0, 0.0);
    for (site, film) in fv.film_sites() {
        film_sites += 1;
        film_biomass += film;
        if view.standing_depth_m(i64::from(site.x), site.y, site.z) > 0.0 {
            wet_sites += 1;
            wet_biomass += film;
        } else if lake_bed.contains(&site) {
            bed_sites += 1;
            bed_biomass += film;
        }
    }
    json!({
        "day": day, "in_dry_season": cfg.climate.in_dry_season(&cfg.day, cfg.seed, world.tick()),
        "surface_m": (wet > 0).then(|| surface_sum / wet as f64), "area_m2": wet as f64 * cfg.cell_area(),
        "head_m": cfg.aquifer_head_m(view.aquifer_m3), "reservoir_m3": world.reservoir_m3(),
        "siphonreed": {"stands": reeds, "green": reeds - dormant, "dormant": dormant, "foliage": reed_foliage},
        "umbrellafrond": {"stands": fronds, "foliage": frond_foliage, "reserve": reserve, "cured": cured},
        "velvetpad": {"cover_faces": velvet_faces, "lake_bed_cover_faces": velvet_bed_faces},
        "glassfilm": {
            "sites": film_sites, "biomass": film_biomass,
            "under_standing_water": {"sites": wet_sites, "biomass": wet_biomass},
            "on_exposed_bed": {"sites": bed_sites, "biomass": bed_biomass},
        },
        "ripple_snail_alive": snails,
    })
}

fn print_lake(lake: &Value) {
    let number = |v: &Value, digits| v.as_f64().map_or_else(|| "-".to_string(), |n| format!("{n:.digits$}"));
    println!(
        "LAKE day={} dry={} surface_m={} area_m2={} head_m={} reservoir_m3={} reed={} green={} dormant={} frond={} cured={} velvet_faces={}/{} film_sites={}/{}/{} snail={} tick_ms={} plant_ms={}",
        number(&lake["day"], 3), lake["in_dry_season"], number(&lake["surface_m"], 3),
        number(&lake["area_m2"], 2), number(&lake["head_m"], 3), number(&lake["reservoir_m3"], 2),
        lake["siphonreed"]["stands"], lake["siphonreed"]["green"], lake["siphonreed"]["dormant"],
        lake["umbrellafrond"]["stands"], lake["umbrellafrond"]["cured"],
        number(&lake["velvetpad"]["lake_bed_cover_faces"], 1), number(&lake["velvetpad"]["cover_faces"], 1),
        lake["glassfilm"]["under_standing_water"]["sites"], lake["glassfilm"]["on_exposed_bed"]["sites"],
        lake["glassfilm"]["sites"], lake["ripple_snail_alive"],
        number(&lake["timing"]["tick_ms_mean"], 2), number(&lake["timing"]["plant_ms_per_tick"], 2),
    );
}

/// **The ecology block** (BELLWING-LIFE's run summary; the same on both arms): what the
/// bellwing, the lanternberry, the seedporter and the tree-guard colony did, from the ledgers.
fn eco(sim: &Sim) -> Value {
    use cubarium_voxel_fauna::Food;
    use cubarium_voxel_flora::{CropPhase, Species as Plant};
    let (_, flora, fauna) = sim.layers();
    let fv = flora.view();
    let av = fauna.view();
    let l = &av.ledger;
    let fl = &fv.ledger;
    let bw = Founder::Bellwing;
    let deaths = |f: Founder| -> Value {
        Departure::ALL
            .iter()
            .filter(|d| d.is_death())
            .map(|&d| (d.name().to_string(), l.departed_founder(f, d)))
            .filter(|(_, n)| *n > 0)
            .map(|(c, n)| json!([c, n]))
            .collect()
    };
    let eaten = |f: Founder| -> Value {
        Food::ALL
            .iter()
            .map(|&food| (format!("{food:?}"), l.eaten_by_founder_food[f.index()][food.index()], l.bites_by_founder_food[f.index()][food.index()]))
            .filter(|(_, kg, n)| *kg > 0.0 || *n > 0)
            .map(|(food, kg, n)| json!([food, kg, n]))
            .collect()
    };
    let count = |f: Founder| av.animals.iter().filter(|a| a.founder == Some(f)).count();
    let adults = av.animals.iter().filter(|a| a.founder == Some(bw) && a.body >= fauna.config().founder(bw).core.birth_body).count();
    let lb = Plant::Lanternberry;
    let lantern_flowering = fv.stands.iter().filter(|s| s.species == lb && s.crop.phase == CropPhase::Flower).count();
    let total_ticks: u64 = l.alive_ticks_by_founder.iter().sum();
    let share: Value = Founder::ALL
        .iter()
        .filter(|f| l.alive_ticks_by_founder[f.index()] > 0)
        .map(|f| json!([f.name(), l.alive_ticks_by_founder[f.index()] as f64 / total_ticks.max(1) as f64]))
        .collect();
    json!({
        "bellwing": { "alive": count(bw), "adults": adults, "deaths": deaths(bw), "born": fauna.born_by_founder()[bw.index()],
            "nectar_kg": l.eaten_by_founder_food[bw.index()][Food::Nectar.index()],
            "lure_kills": l.lure_kills[bw.index()] },
        "lanternberry": { "flowering_now": lantern_flowering,
            "crops_set_unvisited_visited": fl.crops_set_by[lb.index()], "fruit_set_unvisited_visited": fl.fruit_set_by[lb.index()],
            "fruit_made": fl.fruit_made[lb.index()], "flower_visits_stands_vines": fl.flower_visits, "sips_by_kind": l.sips_by_kind },
        "seedporter": { "alive": count(Founder::Seedporter), "ate": eaten(Founder::Seedporter), "deaths": deaths(Founder::Seedporter) },
        "colony": { "alive": count(Founder::Colony), "ate": eaten(Founder::Colony), "larvae_eaten": l.larva.eaten_colony,
            "larvae_standing": av.larvae.count_of(bw), "deaths": deaths(Founder::Colony) },
        "body_tick_share": share,
        "nesting": nesting(sim),
    })
}

/// BELLWING-LIFE's own block: the pairs, lone females and seats, floaters by sex, nests, eggs and
/// nestlings, the flowering units and the share under a claim, and the nesting books.
fn nesting(sim: &Sim) -> Value {
    let (world, flora, fauna) = sim.layers();
    let bw = Founder::Bellwing;
    let Some(t) = fauna.config().founder(bw).nest else { return Value::Null };
    let av = fauna.view();
    let c = cubarium_voxel_fauna::nesting::census(&world.view(), &flora.view(), av.animals.iter(), bw, &t);
    let lone_seats = c.lone_females;
    // BELLWING-LIFE-FIX: the free patches the flowers hold beside the claims (what arrival reads).
    let held = cubarium_voxel_fauna::nesting::held_discs(av.animals.iter(), bw);
    let free = cubarium_voxel_fauna::nesting::free_patches(&world.view(), &flora.view(), &t, &held);
    json!({
        "census": c, "lone_male_seats_free": lone_seats, "free_patches": free,
        "claimed_share": if c.units > 0 { c.units_claimed as f64 / c.units as f64 } else { 0.0 },
        "books": av.ledger.nesting,
    })
}

/// The ecology block in a few words for the text line.
fn eco_line(e: &Value) -> String {
    format!(
        "bw={} adults={} lantern_flowering={} lantern_fruit_set={} sp={} colony={}",
        e["bellwing"]["alive"], e["bellwing"]["adults"], e["lanternberry"]["flowering_now"], e["lanternberry"]["fruit_set_unvisited_visited"],
        e["seedporter"]["alive"], e["colony"]["alive"]
    )
}

/// The census's JSON with the float stocks (organic matter, cover) dropped: the counts alone.
fn counts_only(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(plants) = v["populations"]["plants"].as_array_mut() {
        for p in plants {
            if let Some(o) = p.as_object_mut() {
                o.retain(|k, _| k == "species" || k == "stands" || k == "stages");
            }
        }
    }
    if let Some(o) = v["populations"].as_object_mut() {
        o.remove("ground");
    }
    v.as_object_mut().unwrap().remove("lake");
    v
}

/// Found World 5 through the app's session path into `out`; the founding's wall seconds.
fn found(args: &[String], out: &Path) -> f64 {
    let config = PathBuf::from(arg(args, "config=").unwrap_or("config/desktop/terrarium-512.toml"));
    let terrain = arg(args, "terrain=").unwrap_or("terrain-stack").to_string();
    let size: Vec<u32> = arg(args, "size=")
        .unwrap_or("512,256,512")
        .split(',')
        .map(|s| s.parse().expect("size=W,H,D"))
        .collect();
    let seed: u64 = num(args, "seed=", WORLD5_SEED);
    let spec = WorldSpec {
        config: Some(config),
        size: Some([size[0], size[1], size[2]]),
        terrain: Some(terrain),
        seed: Some(seed),
        ..WorldSpec::default()
    };
    println!("FOUND spec {}", serde_json::to_string(&spec).unwrap());
    let session = Session::new(SessionOptions { feed: false, paused: true, ..SessionOptions::default() });
    let began = Instant::now();
    session.generate_candidates_seeded(&spec, &[Some(seed)]).expect("the spec is refused");
    let candidate = loop {
        let c = session.candidates();
        if let Some(c) = c.first().filter(|c| c.state != "generating") {
            break c.clone();
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(candidate.state, "ready", "the terrain candidate: {candidate:?}");
    let drawn_s = began.elapsed().as_secs_f64();
    println!(
        "FOUND terrain drawn in {drawn_s:.1}s seed={:?} terrain_hash={:?} feasible={:?} notes={:?}",
        candidate.seed, candidate.terrain, candidate.feasible, candidate.notes
    );
    session.promote_into(0, None).expect("promote");
    let info = loop {
        let f = session.founding();
        if f.state != "founding" {
            break f;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(info.state, "done", "the founding: {info:?}");
    // As the picker does: done, then wait for the session to install and run the world.
    loop {
        let s = session.status();
        if s.generation > 0 && s.running {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let founded_s = began.elapsed().as_secs_f64();
    println!(
        "FOUND founded in {founded_s:.1}s (terrain {drawn_s:.1}s, placement {:.1}s) attempt={}/{} placement_seed={:?} phases={:?}",
        info.elapsed_s, info.attempt, info.attempts, info.placement_seed, info.told
    );
    let meta = session.save_blocking(out, Duration::from_secs(600)).expect("the founded world's save");
    println!("FOUND saved {} tick={} clock={} at {:.1}s", out.display(), meta.tick, meta.time_of_day, began.elapsed().as_secs_f64());
    drop(session);
    founded_s
}

/// Use the same biological parameter resolution as voxel_census's load= path.
fn apply_sets(p: &mut Prepared, args: &[String]) -> Result<Vec<Value>, String> {
    let mut resolved = Vec::new();
    let mut biology = Vec::new();
    let mut paths = Vec::new();
    for set in args.iter().filter_map(|a| a.strip_prefix("set=")) {
        let (path, value) = registry::parse_set(set).map_err(|e| format!("set={set}: {e}"))?;
        match path.split('.').next() {
            Some("world") => {
                let (old, new) = p.world.set_loaded_knob(&path, value).map_err(|e| format!("{path}: {e}"))?;
                resolved.push(json!({"path": path, "old": old, "value": new}));
            }
            Some("flora" | "fauna") => {
                biology.push(set.to_string());
                paths.push(path);
            }
            _ => return Err(format!("unknown parameter `{path}`")),
        }
    }
    if !biology.is_empty() {
        let context = |e| format!("set={}: {e}", biology.join(", set="));
        let loaded = Params::over_loaded(
            p.world.config().clone(), p.flora.config(), p.fauna.config().clone(), &biology,
        ).map_err(context)?;
        for path in &paths {
            let value = if path.starts_with("flora.") {
                cubarium_voxel_flora::registry().get(&loaded.flora, path)
            } else {
                cubarium_voxel_fauna::registry().get(&loaded.params.fauna, path)
            }.map_err(|e| format!("{path}: {e}"))?;
            resolved.push(json!({"path": path, "value": value}));
        }
        if paths.iter().any(|p| p.starts_with("flora.")) {
            p.flora.replace_config(loaded.flora).map_err(context)?;
        }
        if paths.iter().any(|p| p.starts_with("fauna.")) {
            p.fauna.replace_config(loaded.params.fauna).map_err(context)?;
            saved::restore(&mut p.fauna, &[]).map_err(context)?;
        }
    }
    Ok(resolved)
}

/// Read `dir` as the app's Load does, and build the Sim as the session installs one.
fn load(dir: &Path, threads: usize, args: &[String]) -> (Sim, Vec<Value>) {
    let exec = SimParams { threads, ..SimParams::default() };
    let mut p = prepare_loaded(&exec, dir).unwrap_or_else(|e| panic!("load {}: {e}", dir.display()));
    if let Some(backend) = arg(args, "water_backend=") {
        p.world.set_water_backend(match backend {
            "cpu" => WaterBackend::Cpu,
            "gpu" => WaterBackend::Gpu,
            _ => panic!("water_backend={backend} needs cpu or gpu"),
        });
    }
    let sets = apply_sets(&mut p, args).unwrap_or_else(|e| panic!("{e}"));
    let mut sim = create::ready_sim(p.world, p.flora, p.fauna, exec.sim_config());
    sim.flora_mut().apply_play_speed(1.0);
    create::set_water_every(&mut sim, exec.water_every);
    (sim, sets)
}

fn save(sim: &Sim, out: &Path, prune: bool) {
    let (world, flora, fauna) = sim.layers();
    let at = Instant::now();
    let meta = store::save_whole(out, world, flora, fauna).expect("save");
    if prune {
        store::prune_voxel_snapshots(out, 1);
    }
    println!("SAVE {} tick={} day={} clock={} in {:.1}s", out.display(), meta.tick, meta.day, meta.time_of_day, at.elapsed().as_secs_f64());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(arg(&args, "out=").expect("out=DIR (the save folder)"));
    let threads: usize = num(&args, "threads=", 12);
    let census_min: f64 = num(&args, "census_min=", 2.0);
    let save_min: f64 = num(&args, "save_min=", 60.0);
    let max_wall_min: f64 = num(&args, "max_wall_min=", 0.0);
    let keep: BTreeSet<u64> = arg(&args, "keep_at=").into_iter().flat_map(|s| s.split(',')).map(|s| {
        let minute: u64 = s.parse().unwrap_or_else(|_| panic!("bad keep_at minute: {s}"));
        minute.checked_mul(TICKS_PER_MIN).unwrap_or_else(|| panic!("bad keep_at minute: {s}"))
    }).collect();
    let check_load = arg(&args, "check_load=").is_some_and(|v| v == "1");
    let log_path = arg(&args, "log=").map_or_else(|| out.with_file_name("census.jsonl"), PathBuf::from);
    // Every pool at `threads` from the start: the session's founding builds the first Sim,
    // and the process-global pools keep the size the first one gave them.
    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    cubarium_voxel::water::prepare_pool(threads);

    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, Arc::clone(&stop)).expect("signal handler");
    }
    println!("RUN threads={threads} water_gpu={:?}", std::env::var("CUBARIUM_WATER_GPU").ok());

    let (load_dir, founding_s) = match arg(&args, "load=") {
        Some(dir) => (Path::new(dir), None),
        None => (out.as_path(), Some(found(&args, &out))),
    };
    let load_at = Instant::now();
    let (mut sim, sets) = load(load_dir, threads, &args);
    println!("LOAD {} in {:.1}s backend={:?}", load_dir.display(), load_at.elapsed().as_secs_f64(), sim.world().config().water_backend);
    for set in &sets {
        println!("SET {set}");
    }
    if founding_s.is_none() {
        save(&sim, &out, true);
    }
    let clock = query::clock(sim.world());
    let day_ticks = clock.day_length_s * f64::from(TICK_HZ);
    println!(
        "DAY length {:.1}s = {:.0} ticks ({:.2} world min); mode={} clock={}",
        clock.day_length_s,
        day_ticks,
        clock.day_length_s / 60.0,
        clock.mode,
        clock.time_of_day.clone()
    );
    let minutes: f64 = match arg(&args, "days=") {
        Some(d) => d.parse::<f64>().expect("days=D") * clock.day_length_s / 60.0,
        None => num(&args, "minutes=", 0.0),
    };
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(&log_path).expect("census log");
    let mut window = CensusWindow::start(&sim);
    let (mut first, line) = census(&sim);
    window.report(&sim, &mut first["lake"]);
    println!("{line}");
    print_lake(&first["lake"]);
    writeln!(log, "{}", json!({ "at": "founding", "census": first, "founding_s": founding_s, "sets": sets })).unwrap();
    let (peak, rss) = memory_mb();
    println!("MEM after load: peak {peak:.0} MB, rss {rss:.0} MB");

    let start_tick = sim.world().tick();
    if keep.contains(&start_tick) {
        save(&sim, &out.join(format!("keep-{}", start_tick / TICKS_PER_MIN)), false);
    }
    let end_tick = start_tick + (minutes * 60.0 * f64::from(TICK_HZ)).round() as u64;
    let census_every = ((census_min * 60.0 * f64::from(TICK_HZ)).round() as u64).max(1);
    let save_every = (save_min * 60.0 * f64::from(TICK_HZ)).round() as u64;
    let began = Instant::now();
    let mut stepping = Duration::ZERO;
    let mut last_checks = 0u32;
    let mut why = "length reached";
    let stop_at: Option<(String, usize)> = arg(&args, "stop_at=").map(|s| {
        let (n, c) = s.split_once(':').expect("stop_at=LINEAGE:N");
        (n.to_string(), c.parse().expect("stop_at=LINEAGE:N"))
    });
    while sim.world().tick() < end_tick {
        if stop.load(Ordering::Relaxed) {
            why = "signal";
            break;
        }
        if max_wall_min > 0.0 && began.elapsed().as_secs_f64() >= max_wall_min * 60.0 {
            why = "max_wall_min";
            break;
        }
        let at = Instant::now();
        sim.step();
        let elapsed = at.elapsed();
        stepping += elapsed;
        window.stepping += elapsed;
        let tick = sim.world().tick();
        let done = tick - start_tick;
        if keep.contains(&tick) {
            save(&sim, &out.join(format!("keep-{}", tick / TICKS_PER_MIN)), false);
        }
        // The roster's first check, told when it lands.
        let checks = Founder::ALL.iter().map(|&f| sim.fauna().arrivals().of(f).checks).max().unwrap_or(0);
        if checks != last_checks {
            last_checks = checks;
            let (v, _) = census(&sim);
            println!("ROSTER check {checks} at min {:.2}: {}", tick as f64 * DT / 60.0, v["roster"]);
        }
        if done % census_every == 0 && tick < end_tick {
            let (mut v, line) = census(&sim);
            window.report(&sim, &mut v["lake"]);
            let s = stepping.as_secs_f64();
            let tps = done as f64 / s;
            println!(
                "{line} | speed ticks_per_s={tps:.2} ms_per_tick={:.2} world_min_per_wall_min={:.3} wall_s={:.0}",
                1000.0 / tps,
                tps * DT,
                began.elapsed().as_secs_f64()
            );
            print_lake(&v["lake"]);
            writeln!(log, "{}", json!({ "at": "interval", "census": v, "ticks_per_s": tps, "wall_s": began.elapsed().as_secs_f64() })).unwrap();
            if let Some((name, most)) = &stop_at
                && let Some(f) = Founder::ALL.iter().find(|f| f.name() == name)
                && sim.fauna().view().animals.iter().filter(|a| a.founder == Some(*f)).count() > *most
            {
                why = "stop_at";
                break;
            }
        }
        if save_every > 0 && done % save_every == 0 && tick < end_tick {
            save(&sim, &out, true);
        }
    }
    let (before, line) = census(&sim);
    let mut last = before.clone();
    window.report(&sim, &mut last["lake"]);
    println!("{line}");
    print_lake(&last["lake"]);
    writeln!(log, "{}", json!({ "at": "end", "census": last, "stopped_by": why })).unwrap();
    save(&sim, &out, true);
    let done = sim.world().tick() - start_tick;
    let s = stepping.as_secs_f64();
    let tps = if s > 0.0 { done as f64 / s } else { f64::NAN };
    let (peak, rss) = memory_mb();
    println!(
        "SPEED stopped by {why}: {done} ticks ({:.2} world min) in {s:.1}s stepping, {:.1}s wall: ticks_per_s={tps:.2} ms_per_tick={:.2} world_min_per_wall_min={:.3} threads={threads}; MEM peak {peak:.0} MB rss {rss:.0} MB",
        done as f64 * DT / 60.0,
        began.elapsed().as_secs_f64(),
        1000.0 / tps,
        tps * DT,
    );
    if check_load {
        drop(sim);
        let at = Instant::now();
        let (again, _) = load(&out, threads, &[]);
        let (mut after, line) = census(&again);
        println!("LOADCHECK loaded again in {:.1}s", at.elapsed().as_secs_f64());
        println!("{line}");
        let counts = counts_only(&before) == counts_only(&after);
        let whole = before == after;
        CensusWindow::start(&again).report(&again, &mut after["lake"]);
        print_lake(&after["lake"]);
        println!("LOADCHECK counts_equal={counts} whole_census_equal={whole}");
        if !whole {
            println!("LOADCHECK before {}", counts_only(&before));
            println!("LOADCHECK after  {}", counts_only(&after));
        }
        writeln!(log, "{}", json!({ "at": "reloaded", "census": after, "counts_equal": counts, "whole_equal": whole })).unwrap();
    }
    println!("RUN done");
}
