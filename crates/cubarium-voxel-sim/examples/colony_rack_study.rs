//! **STATIONS-A's study**: a hunter's rack on a grown world, no painted orders. Measurement only,
//! never gameplay.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --example colony_rack_study -- \
//!   [config=FILE.toml] [seed=1] [threads=4] [arrive_min=180] [minutes=240] [colonists=N]
//!   [out=DIR] [grown_cache=DIR] [cache_day=N] [dawn=no]
//! ```
//!
//! The world is the grown-world cache's (`cubarium_voxel_sim::grown`, as `colony_dig_build`'s
//! quick takes it; a miss founds and grows it to `arrive_min`, and saves it). At the first dawn
//! at or after `arrive_min`, a landing: `colonists` colonists (default the landing party knob) on
//! the first dry column from the world's middle outward where one can stand, their store there
//! with the landing's provisions (`Sim::provision_landing`), and a complete hunter's rack two
//! columns off (a dev placement: no blueprint to wait on). Then `minutes` of sim time with no
//! order painted: the only hunts are the rack's.
//!
//! One `rack:` line a sim minute (the stores' meat, the dial, open, the post's holder and kit, the
//! rack's books: hunts, kills, quarries refused by burden, searches with no quarry; colonists
//! standing and their jobs), a `post:` line whenever the post's holder changes (who took it and
//! why, who left and why), and an end summary. HUNT-ODDS: the summary also gives the rack's hunts
//! by quarry lineage, its refusals by lineage and burden (distinct quarries), the colonists'
//! kills by lineage and the colonists killed, by killer. With `out=DIR`, `DIR/report.txt`, and
//! `DIR/DONE` (or `DIR/FAILED`) at the end.
use std::io::Write as _;
use std::time::Instant;

use cubarium_voxel::World;
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::TICK_HZ;
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::found::{found, LayerConfig, Seeds};
use cubarium_voxel_sim::grown;
use cubarium_voxel_sim::params::{Layers, Params};
use cubarium_voxel_sim::{Sim, SimConfig};

/// A lineage's name in the report (the pack predator by its name, not its code identifier).
fn label(f: cubarium_voxel_fauna::Founder) -> &'static str {
    match f {
        cubarium_voxel_fauna::Founder::Chorister => "veilhound",
        f => f.name(),
    }
}

/// `{name: n}` for the non-zero counts of `per` (indexed by lineage).
fn by_lineage(per: impl Fn(cubarium_voxel_fauna::Founder) -> u64) -> String {
    let parts: Vec<String> = cubarium_voxel_fauna::Founder::ALL.iter().filter_map(|&f| Some(per(f)).filter(|&n| n > 0).map(|n| format!("{}: {n}", label(f)))).collect();
    format!("{{{}}}", parts.join(", "))
}

struct Out {
    file: Option<std::fs::File>,
}

impl Out {
    fn line(&mut self, s: &str) {
        println!("{s}");
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{s}");
            let _ = f.flush();
        }
    }
}

/// The top support face of column `(x, z)` with no free water over it.
fn top(w: &World, x: i64, z: u32) -> Option<u32> {
    let v = w.view();
    let c = w.config();
    let s = cubarium_voxel_flora::highest_support(&v, x, z)?;
    (s.y + 1 < c.height && v.free_at(i64::from(s.x), s.y + 1, s.z) <= 0.0).then_some(s.y)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: f64| get(key).map_or(Ok(d), |v| v.parse::<f64>().map_err(|e| format!("{key}{e}")));
    let file = get("config=").unwrap_or("config/desktop/terrarium-wide.toml");
    let doc: toml::Table = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?.parse().map_err(|e| format!("{file}: {e}"))?;
    let p = Params::resolve(&Layers { file: Some(doc), ..Layers::default() })?;
    let seed = num("seed=", 1.0)? as u64;
    let threads = num("threads=", 4.0)? as usize;
    cubarium_voxel::set_thread_override(threads);
    let dir = get("out=").map(std::path::PathBuf::from);
    if let Some(d) = &dir {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let mut out = Out { file: dir.as_ref().map(|d| std::fs::File::create(d.join("report.txt"))).transpose().map_err(|e| e.to_string())? };
    let r = run(&mut out, file, &p, seed, threads, &args);
    out.line(&format!("result: {r:?}"));
    if let Some(d) = &dir {
        let _ = std::fs::write(d.join(if r.is_ok() { "DONE" } else { "FAILED" }), format!("{r:?}\n"));
    }
    r
}

fn run(out: &mut Out, file: &str, p: &Params, seed: u64, threads: usize, args: &[String]) -> Result<(), String> {
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: f64| get(key).map_or(Ok(d), |v| v.parse::<f64>().map_err(|e| format!("{key}{e}")));
    let t0 = Instant::now();
    let arrive_min = num("arrive_min=", 180.0)? as u64;
    let per_min = 60 * u64::from(TICK_HZ);
    let root = get("grown_cache=").map(std::path::PathBuf::from).or_else(|| grown::default_root(std::path::Path::new(file))).ok_or_else(|| format!("{file} is in no repository; give grown_cache=DIR"))?;
    let text = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    // `cache_day=N`: the entry grown on day N (the cache regrows daily; an older grown world is
    // still a grown one).
    let cache = match get("cache_day=") {
        Some(d) => grown::Cache::on_day(root, &text, seed, arrive_min, d.parse().map_err(|e| format!("cache_day={e}"))?),
        None => grown::Cache::new(root, &text, seed, arrive_min),
    };
    let mut sim = match cache.lookup(&[]) {
        grown::Lookup::Loaded(s) => {
            out.line(&format!("grown world: loaded {} (minute {})", cache.path().display(), s.minute));
            Sim::ambient(s.world, s.flora, s.fauna, SimConfig::with_threads(threads))
        }
        other => {
            let refused = matches!(other, grown::Lookup::Refused(_));
            out.line(&format!("grown world: {} at {}; growing it to minute {arrive_min}", if refused { "refused" } else { "none" }, cache.path().display()));
            let f = found(&p.world, &LayerConfig::new(p, p.world.voxel_m), p.fauna.founder_counts(), Seeds::from(seed), false);
            let mut sim = Sim::ambient(f.world, f.flora, f.fauna, SimConfig::with_threads(threads));
            let founded = sim.world().tick();
            while sim.world().tick() - founded < arrive_min * per_min {
                sim.step();
                let t = sim.world().tick() - founded;
                if t.is_multiple_of(30 * per_min) {
                    out.line(&format!("growing: minute {} of {arrive_min}; {} animals", t / per_min, sim.fauna().view().animals.len()));
                }
            }
            let (w, fl, fa) = sim.layers();
            match cache.store(w, fl, fa, refused) {
                Ok(path) => out.line(&format!("grown world: grew and saved {}", path.display())),
                Err(e) => out.line(&format!("grown world: could not save it ({e}); the run goes on")),
            }
            sim
        }
    };
    // The colony's knobs are this build's (the wide config sets none; a cached world's save
    // carries those of the day it grew, e.g. scavenging on before 2026-10-24).
    sim.fauna_mut().config_mut().settlement = cubarium_voxel_fauna::SettlementConfig::default();
    // `dawn=no` (a smoke): land at once, not at the first dawn.
    let arrive = if get("dawn=") == Some("no") { arrive_min } else { grown::first_dawn_min(sim.world(), arrive_min, arrive_min) };
    for _ in 0..(arrive - arrive_min) * per_min {
        sim.step();
    }
    let c = sim.world().config().clone();
    let v = c.voxel_m;
    out.line(&format!("== {file} seed {seed}: {}x{}x{} at {v} m; arrival minute {arrive}; {} plants, {} animals; {:.0} s", c.width, c.height, c.depth, sim.flora().view().stands.len(), sim.fauna().view().animals.len(), t0.elapsed().as_secs_f64()));
    // The landing: the first column from the middle outward where a colonist stands.
    let n = num("colonists=", f64::from(sim.landing_party()))? as u32;
    let (mx, mz) = (i64::from(c.width / 2), c.depth / 2);
    let mut spot = None;
    'find: for r in 0..i64::from(c.width.max(c.depth)) {
        for dz in -r..=r {
            let Ok(z) = u32::try_from(i64::from(mz) + dz) else { continue };
            if z >= c.depth {
                continue;
            }
            for dx in [-r, r] {
                let x = (mx + dx).rem_euclid(i64::from(c.width));
                let (Some(y), Some(ry)) = (top(sim.world(), x, z), top(sim.world(), x + 2, z)) else { continue };
                if let Ok(id) = sim.spawn_colonist(At::Face { x: x as u32, y, z }, 0.0) {
                    spot = Some((x, y, z, ry, id));
                    break 'find;
                }
            }
        }
    }
    let (x, y, z, ry, first) = spot.ok_or("no column where a colonist stands")?;
    let mut ids = vec![first];
    while ids.len() < n as usize {
        match sim.spawn_colonist(At::Face { x: x as u32, y, z }, 0.0) {
            Ok(id) => ids.push(id),
            Err(e) => {
                out.line(&format!("landing: only {} colonists stand there ({e})", ids.len()));
                break;
            }
        }
    }
    let at = [(x as f64 + 0.5) * v, f64::from(y + 1) * v, (f64::from(z) + 0.5) * v];
    let cap = sim.fauna().config().settlement.store_organic;
    let store = colony::place_store(sim.fauna_mut(), at, v, cap)?;
    let landed = sim.provision_landing(store, ids.len() as u32)?;
    let rx = ((x + 2).rem_euclid(i64::from(c.width))) as u32;
    colony::place_building(sim.fauna_mut(), colony::BuildingKind::HuntersRack, [rx, ry, z], Vec::new(), 0.0)?;
    out.line(&format!("landing: colonists {ids:?} at column ({x}, {z}) y {y}; store {store} with {:.2} meat; rack at ({rx}, {ry}, {z})", landed.organic));
    let knobs = sim.fauna().config().settlement;
    out.line(&format!("knobs: rack_keep_days {} posts_per_level {} danger_allow {} danger_radius_m {} day_s {}", knobs.stations.rack_keep_days, knobs.stations.posts_per_level, knobs.orders.danger_allow, knobs.orders.danger_radius_m, c.day.day_s()));
    let minutes = num("minutes=", 240.0)? as u64;
    let start = sim.world().tick();
    let mut last_holder: Option<Option<u64>> = None;
    let mut holders: std::collections::BTreeMap<u64, u64> = Default::default();
    let mut open_min = 0u64;
    let mut meat_min = f64::INFINITY;
    let mut meat_max: f64 = 0.0;
    let mut painted = 0usize;
    // HUNT-ODDS: the rack's hunts by quarry lineage (each station hunt once), and its refusals
    // (each distinct quarry and burden once).
    let mut hunt_seen: std::collections::BTreeSet<u64> = Default::default();
    let mut hunts_by = [0u64; cubarium_voxel_fauna::Founder::COUNT];
    let mut refusal_seen: std::collections::BTreeSet<(u64, u8)> = Default::default();
    let mut refused_by = [[0u64; 3]; cubarium_voxel_fauna::Founder::COUNT];
    for tick in 1..=minutes * per_min {
        sim.step();
        let st = colony::state(sim.fauna());
        {
            let lineage = |id: u64| {
                let animals = sim.fauna().view().animals;
                animals.binary_search_by_key(&id, |a| a.id).ok().and_then(|i| animals[i].founder)
            };
            for d in &st.designations.list {
                if let (Some(_), colony::DesignationKind::Hunt { animal }) = (d.station, &d.kind)
                    && hunt_seen.insert(d.id)
                    && let Some(f) = lineage(*animal)
                {
                    hunts_by[f.index()] += 1;
                }
            }
            for r in st.stations.0.iter().flat_map(|s| s.posts.iter()).flat_map(|p| p.refused.iter()) {
                let why = match r.1 {
                    colony::Refuse::Danger => 0u8,
                    colony::Refuse::Hunger => 1,
                    colony::Refuse::Tired => 2,
                };
                if refusal_seen.insert((r.0, why))
                    && let Some(f) = lineage(r.0)
                {
                    refused_by[f.index()][usize::from(why)] += 1;
                }
            }
        }
        let Some(rack) = st.stations.0.first() else { return Err("the rack is gone".into()) };
        let post = &rack.posts[0];
        if let Some(h) = post.holder {
            *holders.entry(h).or_default() += 1;
        }
        if last_holder != Some(post.holder) {
            let t = (sim.world().tick() - start) as f64 / per_min as f64;
            let pick = post.pick.map(|k| format!("taken by {} ({})", k.by, k.why.name())).unwrap_or_default();
            let left = post.left.map(|l| format!("left by {} ({})", l.by, l.why.name())).unwrap_or_default();
            out.line(&format!("post: t {t:.2} min holder {:?}; {pick}; {left}", post.holder));
            last_holder = Some(post.holder);
        }
        painted = painted.max(st.designations.list.iter().filter(|d| d.station.is_none() && !matches!(d.kind, colony::DesignationKind::Butcher { .. })).count());
        if tick.is_multiple_of(per_min) {
            let m = tick / per_min;
            let meat = colony::stations::meat(&st);
            meat_min = meat_min.min(meat);
            meat_max = meat_max.max(meat);
            let people = colony::colonists(sim.fauna());
            let keep = colony::stations::keep(sim.fauna().config(), rack, people.len(), c.day.day_s());
            if rack.open {
                open_min += 1;
            }
            let jobs: Vec<String> = people.iter().filter_map(|(id, _)| colony::colonist(sim.fauna(), *id).map(|c| format!("{id}:{}/{}", c.1.kind.name(), c.1.phase.name()))).collect();
            let t = rack.tally;
            let kit = match post.kit {
                colony::Kit::Rack => "rack".to_string(),
                colony::Kit::Held(c) => format!("{c}"),
            };
            let practice: Vec<String> = people.iter().filter_map(|(id, _)| colony::practice(sim.fauna(), *id).map(|p| format!("{id}:{}h{}b", p.hunt, p.butcher))).collect();
            out.line(&format!(
                "rack: min {m} meat {meat:.2} keep {keep:.2} open {} holder {:?} kit {kit} hunts {} kills {} refused danger {} hunger {} tired {} no_quarry {} taken {} left {} colonists {} jobs [{}] practice [{}] animals {}",
                rack.open,
                post.holder,
                t.hunts,
                t.kills,
                t.refused_danger,
                t.refused_hunger,
                t.refused_tired,
                t.no_quarry,
                t.taken,
                t.left,
                people.len(),
                jobs.join(" "),
                practice.join(" "),
                sim.fauna().view().animals.len()
            ));
            if m == 5 && people.is_empty() {
                return Err("liveness: no colonist stands at minute 5".into());
            }
        }
    }
    let st = colony::state(sim.fauna());
    let rack = st.stations.0.first().ok_or("the rack is gone")?;
    let t = rack.tally;
    out.line(&format!(
        "summary: minutes {minutes} open_minutes {open_min} meat min {meat_min:.2} max {meat_max:.2} end {:.2}; hunts {} kills {} refused danger {} hunger {} tired {}; no_quarry {}; posts taken {} left {}; holder ticks {holders:?}; painted orders seen {painted}; wall {:.0} s",
        colony::stations::meat(&st),
        t.hunts,
        t.kills,
        t.refused_danger,
        t.refused_hunger,
        t.refused_tired,
        t.no_quarry,
        t.taken,
        t.left,
        t0.elapsed().as_secs_f64()
    ));
    let ledger = sim.fauna().view().ledger;
    let colonist = cubarium_voxel_fauna::Founder::Colonist;
    out.line(&format!(
        "hunt-odds: hunts by quarry {}; refused danger {} hunger {} tired {}; colonist kills {}; colonists killed by {}",
        by_lineage(|f| hunts_by[f.index()]),
        by_lineage(|f| refused_by[f.index()][0]),
        by_lineage(|f| refused_by[f.index()][1]),
        by_lineage(|f| refused_by[f.index()][2]),
        by_lineage(|f| ledger.funnel[colonist.index()][f.index()][cubarium_voxel_fauna::perception::KILLED]),
        by_lineage(|f| ledger.deaths_by_founder_cause[colonist.index()][cubarium_voxel_fauna::Departure::Killed { by: f }.index()]),
    ));
    Ok(())
}
