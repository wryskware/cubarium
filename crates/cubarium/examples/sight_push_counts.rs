//! SIGHT-PUSH counting probe: per tick, how many ground faces change the pile height the
//! animals' sight grid stores, split by cause, and how many stands change the cells their
//! crowns lay. Counts only, from the plant layer's public view after every tick.
//!
//! ```text
//! sight_push_counts save=DIR [threads=8] [warm=20] [ticks=200]
//! ```
//!
//! Ground: a face's stored height in whole cells under three rules, compared tick to tick:
//! - `ceil 80`: the rule before SIGHT-PUSH (80 organic units per m³; a pool blocks every
//!   cell it reaches into, so its cells are the ceiling of its height);
//! - `floor 80`: the same height in whole voxels only;
//! - `real`: the pile from each stock's dry mass over its own bulk density
//!   ([`cubarium_voxel_flora::FloraConfig::pile_cells`]), in whole voxels.
//!
//! A change's cause is the stock that moved (the one that moved the volume most when several
//! did); an entry that came or went is counted apart. Terrain and water: the grid stores
//! neither (a ray reads them from the world), so only the terrain edits are counted.
//! Stands: each stand's footprint (its layers' rows, integer disc and class), keyed by site
//! and face layer, compared tick to tick.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use cubarium_session::{SimParams, create, prepare_loaded};
use cubarium_voxel::WaterBackend;
use cubarium_voxel_flora::{FaceLayer, FloraConfig, Ground, Site, StandLayer};
use cubarium_voxel_sim::Sim;
use rustc_hash::FxHashMap;

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

/// The cells above its support a face's pile blocks under the old rule: every cell its top
/// reaches into (`pool_run` before SIGHT-PUSH).
fn old_ceil(g: &Ground, v: f64) -> u32 {
    let organic = g.litter + g.carrion + g.dead_wood;
    if organic <= 0.0 {
        return 0;
    }
    let h = organic / (v * v * 80.0);
    let mut n = 0u32;
    while f64::from(n) * v < h && n < 4096 {
        n += 1;
    }
    n
}

fn old_floor(g: &Ground, v: f64) -> u32 {
    let organic = g.litter + g.carrion + g.dead_wood;
    (organic / (v * v * v * 80.0)).floor().min(4096.0) as u32
}

type Footprint = Vec<(i64, i64, i64, u8)>;

fn footprint(layers: &[StandLayer]) -> Footprint {
    layers
        .iter()
        .map(|l| {
            let class = if !l.kind.bears_foliage() { 2 } else if l.edible() > 0.0 { 1 } else { 0 };
            (l.cells.0, l.cells.1, (l.radius_v * l.radius_v).floor() as i64, class)
        })
        .collect()
}

#[derive(Default)]
struct Book {
    ticks: u64,
    by: BTreeMap<String, u64>,
}

impl Book {
    fn add(&mut self, k: impl Into<String>, n: u64) {
        *self.by.entry(k.into()).or_default() += n;
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let save = PathBuf::from(arg(&args, "save").expect("save=DIR"));
    let get = |k: &str, d: u64| arg(&args, k).map_or(d, |s| s.parse::<u64>().expect(k));
    let threads = get("threads", 8) as usize;
    let (warm, ticks) = (get("warm", 20), get("ticks", 200));
    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let exec = SimParams { threads, ..SimParams::default() };
    let prepared = prepare_loaded(&exec, &save).map_err(anyhow::Error::msg)?;
    let mut sim: Sim = create::ready_sim(prepared.world, prepared.flora, prepared.fauna, exec.sim_config());
    create::set_water_every(&mut sim, exec.water_every);
    create::open_closed_outlet(&mut sim);
    sim.world_mut().set_water_backend(WaterBackend::Cpu);
    for _ in 0..warm {
        sim.step();
    }
    let v = sim.world().config().voxel_m;
    let config: FloraConfig = sim.flora().config().clone();
    let rules: [(&str, Box<dyn Fn(&Ground) -> u32>); 3] = [
        ("ceil 80", Box::new(move |g| old_ceil(g, v))),
        ("floor 80", Box::new(move |g| old_floor(g, v))),
        ("real", Box::new(move |g| config.pile_cells(g, v))),
    ];
    let snapshot = |sim: &Sim| -> FxHashMap<Site, ([u64; 3], [u32; 3], [f64; 3])> {
        let fv = sim.flora().view();
        fv.ground
            .iter()
            .map(|g| {
                let cells = [rules[0].1(g), rules[1].1(g), rules[2].1(g)];
                (g.site, ([g.litter.to_bits(), g.carrion.to_bits(), g.dead_wood.to_bits()], cells, [g.litter, g.carrion, g.dead_wood]))
            })
            .collect()
    };
    let stands = |sim: &Sim| -> FxHashMap<(Site, FaceLayer), (String, Footprint)> {
        let fv = sim.flora().view();
        let mut buf = Vec::new();
        fv.stands
            .iter()
            .map(|s| {
                buf.clear();
                fv.profile_layers_into(s, &mut buf);
                ((s.site, s.place), (format!("{:?}", s.species), footprint(&buf)))
            })
            .collect()
    };
    // The census of faces at or over one voxel now, by rule and the largest stock there.
    {
        let fv = sim.flora().view();
        for (k, (name, f)) in rules.iter().enumerate() {
            let mut by: BTreeMap<&str, (u64, u32)> = BTreeMap::new();
            for g in fv.ground {
                let n = f(g);
                if n >= 1 {
                    let kind = if g.carrion >= g.litter && g.carrion >= g.dead_wood {
                        "carrion"
                    } else if g.dead_wood >= g.litter {
                        "dead wood"
                    } else {
                        "litter"
                    };
                    let e = by.entry(kind).or_default();
                    e.0 += 1;
                    e.1 = e.1.max(n);
                }
            }
            let _ = k;
            println!("faces with at least one cell, rule {name}: {by:?} (count, tallest cells)");
        }
    }
    let mut ground_prev = snapshot(&sim);
    let mut stands_prev = stands(&sim);
    let mut cursor = sim.flora().view().touch_cursor();
    let mut book = Book::default();
    let mut terrain = sim.world().terrain_version();
    for _ in 0..ticks {
        sim.step();
        book.ticks += 1;
        {
            let fv = sim.flora().view();
            match fv.touched_since(cursor) {
                Some(t) => {
                    book.add("listed: stands (change list)", t.stands.len() as u64);
                    book.add("listed: ground sites (change list)", t.ground.len() as u64);
                    if let Some(sp) = &t.splices {
                        book.add("listed: stands in spliced runs", sp.list().iter().map(|s| u64::from(s.new_len)).sum());
                    }
                    book.add("listed: ground_all epochs", u64::from(t.ground_all));
                    book.add("pushed: stands whose footprint moved (sight list)", t.sight_stands.len() as u64);
                    book.add("pushed: ground faces whose pile crossed a voxel (sight list)", t.sight_ground.len() as u64);
                    if let Some(sp) = &t.sight_splices {
                        book.add("pushed: stands in structural splice runs", sp.list().iter().map(|s| u64::from(s.new_len)).sum());
                    }
                }
                None => book.add("listed: log began afresh (whole read)", 1),
            }
            cursor = fv.touch_cursor();
        }
        let tv = sim.world().terrain_version();
        book.add("terrain: edits (version steps)", tv.wrapping_sub(terrain));
        terrain = tv;
        let now = snapshot(&sim);
        for (site, (bits, cells, stock)) in &now {
            match ground_prev.get(site) {
                None => {
                    for (k, (name, _)) in rules.iter().enumerate() {
                        if cells[k] > 0 {
                            book.add(format!("ground {name}: arrival with a pile"), 1);
                        }
                    }
                }
                Some((pbits, pcells, pstock)) => {
                    if pbits != bits {
                        book.add("ground: entries whose organic stocks moved", 1);
                    }
                    // The kind whose volume moved most under the real rule's densities.
                    let per = [0.0021 / 29.6, 0.05779 / 1045.0, 0.42 / 400.0];
                    let cause = (0..3)
                        .filter(|&i| pbits[i] != bits[i])
                        .max_by(|&a, &b| ((stock[a] - pstock[a]).abs() * per[a]).total_cmp(&((stock[b] - pstock[b]).abs() * per[b])))
                        .map_or("none", |i| ["litter", "carrion", "dead wood"][i]);
                    for (k, (name, _)) in rules.iter().enumerate() {
                        if pcells[k] != cells[k] {
                            book.add(format!("ground {name}: height changed, cause {cause}"), 1);
                        }
                    }
                }
            }
        }
        for (site, (_, cells, _)) in &ground_prev {
            if !now.contains_key(site) {
                for (k, (name, _)) in rules.iter().enumerate() {
                    if cells[k] > 0 {
                        book.add(format!("ground {name}: departure with a pile"), 1);
                    }
                }
            }
        }
        ground_prev = now;
        let snow = stands(&sim);
        for (key, (species, fp)) in &snow {
            let kind = if matches!(species.as_str(), "Springturf" | "Stonecushion" | "Velvetpad") { "ground cover" } else { "other" };
            match stands_prev.get(key) {
                None => book.add(format!("stands {kind}: born"), 1),
                Some((ps, pfp)) => {
                    if ps != species {
                        book.add(format!("stands {kind}: replaced"), 1);
                    } else if pfp != fp {
                        book.add(format!("stands {kind}: footprint changed"), 1);
                    }
                }
            }
        }
        for (key, (species, _)) in &stands_prev {
            if !snow.contains_key(key) {
                let kind = if matches!(species.as_str(), "Springturf" | "Stonecushion" | "Velvetpad") { "ground cover" } else { "other" };
                book.add(format!("stands {kind}: gone"), 1);
            }
        }
        stands_prev = snow;
    }
    println!("{} ticks counted after {warm} warm, threads {threads}", book.ticks);
    for (k, n) in &book.by {
        println!("{k:<60} total {n:>9}  per tick {:>10.2}", *n as f64 / book.ticks as f64);
    }
    {
        let fv = sim.flora().view();
        for (name, f) in &rules {
            let n = fv.ground.iter().filter(|g| f(g) >= 1).count();
            println!("faces with at least one cell at the end, rule {name}: {n}");
        }
    }
    Ok(())
}
