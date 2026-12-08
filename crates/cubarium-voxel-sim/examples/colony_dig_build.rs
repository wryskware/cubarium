//! **J-DIG-BUILD's quick and flush readout** (colony P1 §3 J-DIG-BUILD, §2.1.4; Astra 20).
//! Measurement and a scripted run, never gameplay.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --example colony_dig_build -- \
//!   mode=quick|cost [config=FILE.toml] [set=PATH=VALUE ...] [seed=1] [threads=4]
//!   [settle_s=20] [arrive_min=180] [minutes=60] [colonists=N] [reps=3] [wall=timber|stone|earth]
//!   [min_den_m=0] (quick: the bank stands at least this far from every pack's den)
//!   [out=DIR] [grown_cache=DIR|off]
//! ```
//!
//! The world is founded as a study founds it (`found`) and run as the display runs it
//! (`Sim::ambient`, live water, overlap on).
//!
//! - `mode=quick`: at sim minute `arrive_min` (default 180, COLONY-QUICKS: colonists arrive on
//!   a grown world, never a just-founded one; by minute ~150–190 on the wide world, seed 1–2,
//!   vine fruit has reached its plateau and the first grown carcasses have made carrion), a **bank**: a shelter's footprint (the shipped
//!   `fauna.settlement.dig.shelter`) where the ground rises above the doorstep's floor, its
//!   inside and doorway designated to dig (three designations), a dump patch nearby (room for all its soil), a store in
//!   front, `colonists` colonists (`Sim::spawn_colonist`; default the landing party knob
//!   `fauna.settlement.landing.party`) round it, and the landing's provisions in the store
//!   (LANDING-PROVISIONS: `Sim::provision_landing`, booked `landed_in`). When the digs are done the
//!   shelter's blueprint is placed on the dug floor, its walls of `wall` (WALL-MATERIALS; the
//!   knob `dig.shelter_wall`, stone, by default). The dug rock or spoil it needs beyond what the
//!   dig brought to the store is **granted** into the store (booked `granted_in`, cells
//!   `cells_granted_in`); the wood a **timber** shelter needs is **felled**: the largest stands
//!   on the colonists' ground, nearest the store first, are designated to fell until their wood
//!   covers it (the haul job brings it in), and only what no stand covers is granted. One
//!   `colony_dig_build:` line a minute (the
//!   dig, the build, the store, the colonists, the flushes, the books); the end prints
//!   PASS/FAIL verdicts.
//! - `mode=cost`: **each flush at the caps** (`flush_max_cells`, `flush_max_chunks`), for four
//!   arms — `dig` (top cells of an 8×8 patch, two layers), `build` (a granted-supply wall of
//!   blueprint cells), `flooded` (soil dumped into dry cells along standing water's shore, and
//!   into the water's own cells, which are refused `Flooded`), `far` (two dig patches half the
//!   ring apart) — twice the caps queued at once, so two flushes land in the window. Per rep a
//!   control window and an edit window of 40 ticks (both on a flush period's phase), as
//!   `terrain_edit_cost` does: each flush's tick ms, the **worst tick** (the largest per-tick
//!   excess of the edit window over the control at the same offset) and the **40-tick
//!   window's** total excess, with the cells and chunks each flush wrote.
//!
//! **The grown-world cache** (QUICK-CKPT, `cubarium_voxel_sim::grown`): `mode=quick` takes
//! its world grown to `arrive_min` (sim minutes after founding, as `voxel_census` counts
//! them) from `ROOT/<config content hash>-seed<seed>-m<arrive_min>/world`, shared with the
//! census quicks (ROOT `grown_cache=DIR`, else `$CUB_GROWN_CACHE`, else the main checkout's
//! `runs/checkpoints/grown`; `grown_cache=off` for none, and none with a `set=`). A miss or a
//! refused entry founds, settles and grows the world here and saves it before the colonists
//! come. The colonists arrive at the first dawn at or after `arrive_min` on the world's day
//! clock (`grown::first_dawn_min`, an `arrival:` line); the colony window is `minutes` from
//! that arrival either way.
//!
//! With `out=DIR` the lines also go to `DIR/report.txt` and `DIR/DONE` is written at the end.

use std::io::Write as _;
use std::time::Instant;

use cubarium_voxel::{Material, World};
use cubarium_voxel_colony::jobs::dig;
use cubarium_voxel_colony::{blueprints, BuildingKind, ColonyState, Held, LotKey, Request, Stock};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, WallMaterial};
use cubarium_voxel_fauna::{Founder, TICK_HZ};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::found::{found, LayerConfig, Seeds};
use cubarium_voxel_sim::grown;
use cubarium_voxel_sim::params::{Layers, Params};
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

struct Out {
    file: Option<std::fs::File>,
}

impl Out {
    fn line(&mut self, s: &str) {
        println!("{s}");
        if let Some(f) = self.file.as_mut() {
            let _ = writeln!(f, "{s}");
        }
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: f64| get(key).map_or(Ok(d), |v| v.parse::<f64>().map_err(|e| format!("{key}{e}")));
    let file = get("config=").unwrap_or("config/desktop/terrarium-wide.toml");
    let doc: toml::Table = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = Params::resolve(&Layers { file: Some(doc), sets, ..Layers::default() })?;
    let seed = num("seed=", 1.0)? as u64;
    let threads = num("threads=", 4.0)? as usize;
    cubarium_voxel::set_thread_override(threads);
    let dir = get("out=").map(std::path::PathBuf::from);
    if let Some(d) = &dir {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let mut out = Out { file: dir.as_ref().map(|d| std::fs::File::create(d.join("report.txt"))).transpose().map_err(|e| e.to_string())? };
    let t0 = Instant::now();
    let mode = get("mode=").unwrap_or("quick");
    let arrive_min = num("arrive_min=", 180.0)? as u64;
    // QUICK-CKPT: the grown world from the cache (module doc), or none and why.
    let cache = match (mode, get("grown_cache=")) {
        ("quick", Some("off")) => Err("grown_cache=off".to_string()),
        ("quick", _) if args.iter().any(|a| a.starts_with("set=")) => Err("set= shapes the world".to_string()),
        ("quick", dir) => dir
            .map(std::path::PathBuf::from)
            .or_else(|| grown::default_root(std::path::Path::new(file)))
            .ok_or_else(|| format!("{file} is in no repository; give grown_cache=DIR"))
            .and_then(|root| Ok(grown::Cache::new(root, &std::fs::read(file).map_err(|e| format!("{file}: {e}"))?, seed, arrive_min))),
        _ => Err(format!("mode={mode}")),
    };
    let mut grow: Option<(grown::Cache, Option<String>)> = None;
    let mut loaded = None;
    match cache {
        Err(why) => println!("grown world: cache off ({why})"),
        Ok(cache) => match cache.lookup(&[]) {
            grown::Lookup::Loaded(s) => {
                println!("grown world: loaded {} (minute {})", cache.path().display(), s.minute);
                loaded = Some(Sim::ambient(s.world, s.flora, s.fauna, SimConfig::with_threads(threads)));
            }
            grown::Lookup::Missing => {
                println!("grown world: none at {}; growing it to minute {arrive_min}", cache.path().display());
                grow = Some((cache, None));
            }
            grown::Lookup::Refused(why) => {
                println!("grown world: refused ({why}); regrowing to minute {arrive_min}");
                grow = Some((cache, Some(why)));
            }
        },
    }
    let grown_already = loaded.is_some();
    // The founding's tick: the minutes to `arrive_min` count from here, as the census counts them.
    let (mut sim, founded_tick) = match loaded {
        Some(sim) => (sim, None),
        None => {
            let f = found(&p.world, &LayerConfig::new(&p, p.world.voxel_m), p.fauna.founder_counts(), Seeds::from(seed), false);
            let mut sim = Sim::ambient(f.world, f.flora, f.fauna, SimConfig::with_threads(threads));
            let founded = sim.world().tick();
            let settle = (num("settle_s=", 20.0)? * f64::from(TICK_HZ)) as u64;
            for _ in 0..settle {
                sim.step();
            }
            (sim, Some(founded))
        }
    };
    let c = sim.world().config().clone();
    out.line(&format!(
        "== {file} seed {seed}: {}x{}x{} at {} m; {} in {:.1} s; {threads} threads; {} plants, {} animals",
        c.width,
        c.height,
        c.depth,
        c.voxel_m,
        if grown_already { "loaded grown" } else { "founded and settled" },
        t0.elapsed().as_secs_f64(),
        sim.flora().view().stands.len(),
        sim.fauna().view().animals.len()
    ));
    let r = match mode {
        "quick" => {
            let wall = match get("wall=") {
                Some(w) => WallMaterial::from_name(w).ok_or(format!("no wall material {w} (timber, stone, earth)"))?,
                None => sim.fauna().config().settlement.dig.shelter_wall,
            };
            let party = num("colonists=", f64::from(sim.landing_party()))? as u32;
            quick(&mut sim, &mut out, founded_tick, grow, arrive_min, num("minutes=", 60.0)? as u64, party, wall, num("min_den_m=", 0.0)?)
        }
        "cost" => cost(&mut sim, &mut out, num("reps=", 3.0)? as usize),
        m => Err(format!("no mode {m}")),
    };
    if let Some(d) = &dir {
        let _ = std::fs::write(d.join(if r.is_ok() { "DONE" } else { "FAILED" }), format!("{r:?}\n"));
    }
    r
}

// ------------------------------------------------------------------ shared

/// The top support face of column `(x, z)` with dry air over it.
fn top(w: &World, x: i64, z: u32) -> Option<u32> {
    let v = w.view();
    let c = w.config();
    let s = cubarium_voxel_flora::highest_support(&v, x, z)?;
    (s.y + 1 < c.height && v.free_at(i64::from(s.x), s.y + 1, s.z) <= 0.0).then_some(s.y)
}

fn wrap(w: &World, x: i64) -> u32 {
    x.rem_euclid(i64::from(w.config().width)) as u32
}

fn state(sim: &Sim) -> ColonyState {
    cubarium_voxel_colony::state(sim.fauna())
}

// ------------------------------------------------------------------ the quick

/// A bank: a shelter's footprint whose doorstep floor is the lowest ground in it, the rest of
/// it at most headroom above; the most ground above the floor to dig, up to `max_dig` cells.
struct Bank {
    x0: i64,
    z0: u32,
    floor: u32,
    dig: Vec<[u32; 3]>,
    /// The dump patch's rows along z (8 columns each, three cells high): room for every soil
    /// cell of the dig.
    dump_rows: u32,
}

/// Cells high the quick's dump patch is filled.
const DUMP_HIGH: u32 = 3;
/// Columns across the quick's dump patch, and its fewest rows.
const DUMP_ACROSS: u32 = 8;

/// The colonist lineage's walking graph as the world stands, and its largest component: where a
/// colony set down by the quick can walk to everything it is given (COLONY-STALLS: the bank
/// picked on seed 1 sat on a 1985-node shelf 3.6 m above the 35978-node ground its colonists
/// were spawned on, so no dig cell had a standing face they could reach).
struct Walk {
    graph: cubarium_voxel_fauna::RouteGraph,
    largest: Option<cubarium_voxel_fauna::ComponentId>,
}

impl Walk {
    fn of(sim: &Sim) -> Walk {
        let view = sim.world().view();
        let cfg = sim.fauna().config();
        let phys = *cfg.founder(Founder::Colonist);
        let graph = cfg.walking_graph(&cubarium_voxel_fauna::passage_view(&view, Founder::Colonist.passes_doors()), &phys);
        let largest = graph.sizes().into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).map(|(c, _)| c);
        Walk { graph, largest }
    }

    /// Whether column `(x, z)`'s top support face is a node of the largest component.
    fn on(&self, w: &World, x: i64, z: u32) -> bool {
        let Some(y) = top(w, x, z) else { return false };
        self.largest.is_some() && self.graph.component_of(cubarium_voxel_flora::Site { x: wrap(w, x), y, z }) == self.largest
    }
}

fn find_bank(sim: &Sim, max_dig: usize, walk: &Walk, min_den_m: f64) -> Option<Bank> {
    let w = sim.world();
    let c = w.config();
    let ring = f64::from(c.width) * c.voxel_m;
    let near_den = |x0: i64, z0: u32| {
        sim.fauna().animals().iter().filter_map(|a| sim.fauna().den_of(a.id)).any(|den| {
            let dx = (f64::from(den.x) - x0 as f64) * c.voxel_m;
            let dx = dx - ring * (dx / ring).round();
            dx.hypot((f64::from(den.z) - f64::from(z0)) * c.voxel_m) < min_den_m
        })
    };
    let s = sim.fauna().config().settlement.dig.shelter;
    let (ox, oz) = (i64::from(s.inner_x.max(1) + 2), s.inner_z.max(1) + 2);
    let door = blueprints::door_width(sim.fauna().config(), c.voxel_m).min(s.inner_x.max(1));
    let door_x0 = 1 + (s.inner_x.max(1) - door) / 2;
    let mut best: Option<(usize, Bank)> = None;
    for z0 in (12..c.depth.saturating_sub(oz + 16)).step_by(3) {
        for x0 in (0..i64::from(c.width)).step_by(3) {
            if near_den(x0, z0) {
                continue;
            }
            let step_x = x0 + i64::from(door_x0 + door / 2);
            let Some(floor) = top(w, step_x, z0 - 1) else { continue };
            let mut dig = Vec::new();
            let mut ok = true;
            'cols: for dz in 0..oz {
                for dx in 0..ox {
                    let Some(t) = top(w, x0 + dx, z0 + dz) else {
                        ok = false;
                        break 'cols;
                    };
                    if t < floor || t > floor + s.headroom {
                        ok = false;
                        break 'cols;
                    }
                    let inner = dx > 0 && dx < ox - 1 && dz > 0 && dz < oz - 1;
                    let doorway = dz == 0 && dx >= i64::from(door_x0) && dx < i64::from(door_x0 + door);
                    if inner || doorway {
                        for y in floor + 1..=t {
                            dig.push([wrap(w, x0 + dx), y, z0 + dz]);
                        }
                    }
                }
            }
            if !ok || dig.is_empty() || dig.len() > max_dig {
                continue;
            }
            // Its doorstep, its store's floor and its dump patch on the colonists' ground; the
            // dump holds all its spoil (DIG-CLOSE: 192 dump cells for seed 1's 258 soil cells
            // left the dig's last soil with nowhere to go).
            let store_z = z0.saturating_sub(5);
            let soil = dig.iter().filter(|c| w.view().material_at(i64::from(c[0]), c[1], c[2]) == Material::Soil).count() as u32;
            let dump_rows = soil.div_ceil(DUMP_ACROSS * DUMP_HIGH).max(DUMP_ACROSS);
            if z0 + dump_rows >= c.depth {
                continue;
            }
            let dump_ok = (0..dump_rows).all(|dz| (0..i64::from(DUMP_ACROSS)).all(|dx| walk.on(w, x0 + ox + 3 + dx, z0 + dz)));
            if !walk.on(w, step_x, z0 - 1) || !walk.on(w, x0 + ox / 2, store_z) || !dump_ok {
                continue;
            }
            if best.as_ref().is_none_or(|(n, _)| dig.len() > *n) {
                best = Some((dig.len(), Bank { x0, z0, floor, dig, dump_rows }));
            }
        }
    }
    best.map(|(_, b)| b)
}

#[derive(Default)]
struct Flushes {
    n: u64,
    cells: u64,
    max_cells: u32,
    max_chunks: u32,
    max_ms: f64,
}

/// `founded_tick`: the founding's world tick when this run grows the world itself (`None`
/// when it came grown from the cache); `grow`: the cache to save it into once grown, and
/// whether the entry there was refused; `wall`: the shelter's wall material (WALL-MATERIALS).
#[allow(clippy::too_many_arguments)]
fn quick(
    sim: &mut Sim,
    out: &mut Out,
    founded_tick: Option<u64>,
    grow: Option<(grown::Cache, Option<String>)>,
    arrive_min: u64,
    minutes: u64,
    colonists: u32,
    wall: WallMaterial,
    min_den_m: f64,
) -> Result<(), String> {
    let per_min = 60 * u64::from(TICK_HZ);
    // The terrarium grows the world first, `arrive_min` minutes from its founding (one line an
    // hour, so a long grow shows progress).
    if let Some(t0) = founded_tick {
        while sim.world().tick() - t0 < arrive_min * per_min {
            sim.step();
            let t = sim.world().tick() - t0;
            if t.is_multiple_of(60 * per_min) {
                out.line(&format!("colony_dig_build: growing: minute {} of {arrive_min}; {} animals", t / per_min, sim.fauna().view().animals.len()));
            }
        }
        if let Some((cache, refused)) = &grow {
            let (w, fl, fa) = sim.layers();
            match cache.store(w, fl, fa, refused.is_some()) {
                Ok(path) => match refused {
                    None => out.line(&format!("grown world: grew and saved {}", path.display())),
                    Some(why) => out.line(&format!("grown world: refused ({why}), regrew; saved {}", path.display())),
                },
                Err(e) => out.line(&format!("grown world: could not save it ({e}); the run goes on")),
            }
        }
    }
    // QUICK-CKPT: the colonists arrive at the first dawn at or after `arrive_min` (a quick at
    // minute 180 arrived at night and slept its window); the sim steps there first.
    let arrive = grown::first_dawn_min(sim.world(), arrive_min, arrive_min);
    out.line(&format!("colony_dig_build: arrival: the first dawn at or after minute {arrive_min} is minute {arrive} (+{} min)", arrive - arrive_min));
    for _ in 0..(arrive - arrive_min) * per_min {
        sim.step();
    }
    let arrived = sim.world().tick();
    let walk = Walk::of(sim);
    grove(sim, out, "arrival");
    let bank = find_bank(sim, 400, &walk, min_den_m).ok_or("no bank found with its doorstep, store and dump on the colonists' largest walking component")?;
    let v = sim.world().config().voxel_m;
    let knobs = sim.fauna().config().settlement;
    let s = knobs.dig.shelter;
    let ox = i64::from(s.inner_x + 2);
    // The dig, in three designations by row; a dump patch beside it; a store in front.
    let rows = bank.dig.len().div_ceil(3);
    let mut digs = Vec::new();
    let mut sorted = bank.dig.clone();
    sorted.sort_by_key(|c| (c[2], c[0], std::cmp::Reverse(c[1])));
    for chunk in sorted.chunks(rows.max(1)) {
        digs.push(dig::designate_dig(sim.fauna_mut(), chunk.to_vec())?);
    }
    let mut dump_cells = Vec::new();
    for dz in 0..bank.dump_rows {
        for dx in 0..i64::from(DUMP_ACROSS) {
            let (x, z) = (bank.x0 + ox + 3 + dx, bank.z0 + dz);
            if let Some(t) = top(sim.world(), x, z) {
                for y in t + 1..=t + DUMP_HIGH {
                    dump_cells.push([wrap(sim.world(), x), y, z]);
                }
            }
        }
    }
    let dump = dig::designate_dump(sim.fauna_mut(), dump_cells.clone())?;
    let step_x = bank.x0 + ox / 2;
    let store_z = bank.z0.saturating_sub(5);
    let store_at = top(sim.world(), step_x, store_z).ok_or("no store floor")?;
    let store_xm = (f64::from(wrap(sim.world(), step_x)) + 0.5) * v;
    let store = cubarium_voxel_colony::place_store(sim.fauna_mut(), [store_xm, f64::from(store_at + 1) * v, (f64::from(store_z) + 0.5) * v], v, 1000.0)?;
    // The colonists on the same ground: the columns before the store, row by row, those whose
    // top face is on the largest component.
    let mut ids = Vec::new();
    let spots: Vec<(i64, u32)> = (0..12u32)
        .flat_map(|row| (0..5i64).map(move |k| (step_x - 6 + 3 * k, store_z.saturating_sub(2 + 3 * row))))
        .filter(|&(x, z)| walk.on(sim.world(), x, z))
        .collect();
    for (x, z) in spots {
        if ids.len() >= colonists as usize {
            break;
        }
        if let Ok(id) = sim.spawn_colonist(At::Column { x, z }, 0.0) {
            ids.push(id);
        }
    }
    // LANDING-PROVISIONS: the party lands with its meals in its store.
    let landed = sim.provision_landing(store, ids.len() as u32)?;
    out.line(&format!("colony_dig_build: provisions: {:.1} org of meat for {} colonists (landed_in)", landed.organic, ids.len()));
    out.line(&format!(
        "colony_dig_build: start minute {arrive}: bank at x {} z {} floor {}: {} cells to dig in {:?}, dump {dump} of {} cells, store {store}, colonists {:?}",
        bank.x0,
        bank.z0,
        bank.floor,
        bank.dig.len(),
        digs,
        dump_cells.len(),
        ids
    ));
    // Where the packs den, from the bank, metres (x wrapped round the ring): a landing beside a
    // den reads differently from one far off.
    let ring = f64::from(sim.world().config().width) * v;
    let dens: Vec<String> = sim
        .fauna()
        .animals()
        .iter()
        .filter_map(|a| sim.fauna().den_of(a.id).map(|den| (a.id, den)))
        .map(|(id, den)| {
            let dx = (f64::from(den.x) - bank.x0 as f64) * v;
            let dx = dx - ring * (dx / ring).round();
            let dz = (f64::from(den.z) - f64::from(bank.z0)) * v;
            format!("hound {id} den {:.1} m", dx.hypot(dz))
        })
        .collect();
    out.line(&format!("colony_dig_build: dens from the bank: {dens:?}"));
    let mut building: Option<u64> = None;
    let mut fl = Flushes::default();
    let mut verdict_dig_done = None;
    let end = arrived + minutes * per_min;
    while sim.world().tick() < end {
        let t = Instant::now();
        sim.step();
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let cp = cubarium_voxel_colony::commit_pass(sim.fauna());
        if cp.flushed && cp.cells > 0 {
            fl.n += 1;
            fl.cells += u64::from(cp.cells);
            fl.max_cells = fl.max_cells.max(cp.cells);
            fl.max_chunks = fl.max_chunks.max(cp.chunks);
            fl.max_ms = fl.max_ms.max(ms);
        }
        if !sim.world().tick().is_multiple_of(per_min) {
            continue;
        }
        let st = state(sim);
        let done = digs.iter().all(|d| st.designations.get(*d).is_some_and(|d| d.status == cubarium_voxel_colony::Status::Done));
        if done && building.is_none() {
            verdict_dig_done = Some(sim.world().tick() / per_min);
            let origin = [wrap(sim.world(), bank.x0), bank.floor, bank.z0];
            let bp = blueprints::plan_with(sim.fauna().config(), BuildingKind::Shelter, origin, &sim.world().view(), wall);
            // What it needs, by lot (its walls' stock, the door's), and what the store holds.
            let mut needs: Vec<(LotKey, f64)> = Vec::new();
            for (key, q) in bp.cells.iter().filter_map(|c| c.need) {
                match needs.iter_mut().find(|(k, _)| *k == key) {
                    Some((_, n)) => *n += q,
                    None => needs.push((key, q)),
                }
            }
            let mut said = Vec::new();
            for (key, need) in needs {
                let have = st.stores.get(store).and_then(|s| s.lot(key)).map_or(0.0, |h| h.stock.qty());
                let mut short = (need - have).max(0.0);
                let mut felled = 0.0;
                if key == LotKey::Bio(cubarium_voxel_colony::BioFood::Wood) && short > 0.0 {
                    // Timber: fell the largest stands on the colonists' ground, nearest first.
                    let frac = sim.flora().config().fell_wood_fraction;
                    let at = st.stores.get(store).map_or([0.0; 3], |s| s.at);
                    let ring = f64::from(sim.world().config().width) * v;
                    let mut stands: Vec<(f64, f64, u64, cubarium_voxel_flora::Site)> = sim
                        .flora()
                        .view()
                        .stands
                        .iter()
                        .filter(|s| s.wood * frac >= 1.0 && walk.on(sim.world(), i64::from(s.site.x), s.site.z))
                        .map(|s| {
                            let dx = ((f64::from(s.site.x) + 0.5) * v - at[0]).rem_euclid(ring);
                            let dx = dx.min(ring - dx);
                            let dz = (f64::from(s.site.z) + 0.5) * v - at[2];
                            (dx.hypot(dz), s.wood * frac, s.id, s.site)
                        })
                        .collect();
                    stands.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
                    let mut fells = Vec::new();
                    for (_, w, id, site) in stands {
                        if felled >= short {
                            break;
                        }
                        fells.push(cubarium_voxel_colony::jobs::fell::designate(sim.fauna_mut(), id, site)?);
                        felled += w;
                    }
                    short = (short - felled).max(0.0);
                    said.push(format!("{} fells designated ({felled:.2} org of wood)", fells.len()));
                }
                if short > 0.0 {
                    let mut cs = sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>();
                    let id = cs.ids.take();
                    let stock = match key {
                        LotKey::Cells(m) => {
                            let m = Material::ALL[m as usize];
                            let n = short.ceil() as u32;
                            cs.ledger.cells_granted_in[m as usize] += u64::from(n);
                            Stock::cells(m, n)
                        }
                        LotKey::Bio(food) => {
                            let t = cubarium_voxel_flora::Taken { organic: short, mineral: 0.0, energy: 0.0 };
                            cs.ledger.grant(t);
                            Stock::bio(food, t)
                        }
                        _ => continue,
                    };
                    let s = cs.stores.get_mut(store).expect("placed");
                    match s.lots.binary_search_by_key(&key, |h| h.stock.key()) {
                        Ok(k) => s.lots[k].stock.merge(stock).expect("one key"),
                        Err(k) => s.lots.insert(k, Held { id, stock }),
                    }
                }
                said.push(format!("{key:?}: {need:.3} needed, {have:.3} in the store, {short:.3} granted"));
            }
            let n = bp.cells.len();
            building = Some(blueprints::place(sim.fauna_mut(), bp)?);
            out.line(&format!("colony_dig_build: minute {} digs done; {} shelter {building:?} placed: {n} cells; {}", sim.world().tick() / per_min, wall.name(), said.join("; ")));
        }
        out.line(&format!("colony_dig_build: minute={} {}", sim.world().tick() / per_min, line(sim, store, building, &ids, &fl)));
    }
    grove(sim, out, "the end");
    let st = state(sim);
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    let removed = sim.fauna().view().ledger.departed_founder(Founder::Colonist, cubarium_voxel_fauna::Departure::Removed);
    let complete = building.and_then(|b| st.buildings.get(b)).is_some_and(|b| b.complete);
    out.line(&format!("colony_dig_build: end {}", line(sim, store, building, &ids, &fl)));
    if let Some(why) = r.out_of(1e-9) {
        out.line(&format!("colony_dig_build: residuals: {why}"));
    }
    for (what, ok) in [
        ("digs done", verdict_dig_done.is_some()),
        ("shelter complete", complete),
        ("no colonist removed", removed == 0),
        ("flush within flush_max_cells", fl.max_cells <= knobs.flush_max_cells),
        ("flush within flush_max_chunks", fl.max_chunks <= knobs.flush_max_chunks),
        ("residuals within 1e-9, cells exact", r.out_of(1e-9).is_none()),
    ] {
        out.line(&format!("colony_dig_build: {} {what}", if ok { "PASS" } else { "FAIL" }));
    }
    Ok(())
}

/// **The grove** (WALL-MATERIALS' budget): the vaulttrees standing, how many grown (at least
/// 0.8 of `wood_max`), their wood and what felling them all would bring the colony
/// (`fell_wood_fraction` of it), and every stand's fellable wood.
fn grove(sim: &Sim, out: &mut Out, when: &str) {
    let fc = sim.flora().config();
    let vt = cubarium_voxel_flora::Species::Vaulttree;
    let wmax = fc.species(vt).wood_max;
    let stands = &sim.flora().view().stands;
    let trees: Vec<f64> = stands.iter().filter(|s| s.species == vt).map(|s| s.wood).collect();
    let grown = trees.iter().filter(|w| **w >= 0.8 * wmax).count();
    let wood: f64 = trees.iter().sum();
    let all: f64 = stands.iter().map(|s| s.wood).sum();
    out.line(&format!(
        "colony_dig_build: grove at {when} (minute {}): {} vaulttrees, {grown} grown (>= 0.8 of wood_max {wmax}), {wood:.2} org of wood, {:.2} fellable; every stand's wood {all:.2} org, {:.2} fellable",
        sim.world().tick() / (60 * u64::from(TICK_HZ)),
        trees.len(),
        wood * fc.fell_wood_fraction,
        all * fc.fell_wood_fraction,
    ));
}

fn line(sim: &Sim, store: u64, building: Option<u64>, ids: &[u64], fl: &Flushes) -> String {
    let st = state(sim);
    let l = st.ledger;
    let alive = ids.iter().filter(|id| sim.fauna().view().animals.iter().any(|a| a.id == **id)).count();
    let stone: u32 = st.stores.get(store).map_or(0, |s| s.lots.iter().filter_map(|h| h.stock.cell_count()).filter(|(m, _)| *m == Material::Rock).map(|(_, n)| n).sum());
    let spoil: u32 = st.stores.get(store).map_or(0, |s| s.lots.iter().filter_map(|h| h.stock.cell_count()).filter(|(m, _)| *m == Material::Soil).map(|(_, n)| n).sum());
    let wood: f64 = st.stores.get(store).and_then(|s| s.lot(LotKey::Bio(cubarium_voxel_colony::BioFood::Wood))).map_or(0.0, |h| h.stock.qty());
    let meat: f64 = st.stores.get(store).and_then(|s| s.lot(LotKey::Bio(cubarium_voxel_colony::BioFood::Meat))).map_or(0.0, |h| h.stock.qty());
    let hungry = ids.iter().filter(|id| sim.fauna().view().animal(**id).is_some_and(|a| a.eating)).count();
    let (built, cells) = building.and_then(|b| st.buildings.get(b)).map_or((0, 0), |b| (b.cells.iter().filter(|c| c.built).count(), b.cells.len()));
    // WALL-MATERIALS: its walls' wear (built cells), how many wore out (unbuilt, worn or air
    // again after being built), and whether it is raining.
    let (wear_mean, wear_max) = building.and_then(|b| st.buildings.get(b)).map_or((0.0, 0.0), |b| {
        let w: Vec<f64> = b.cells.iter().filter(|c| c.built && c.material.is_wall()).map(|c| c.wear).collect();
        (w.iter().sum::<f64>() / (w.len().max(1) as f64), w.iter().copied().fold(0.0, f64::max))
    });
    let worn_out: u64 = l.cells_unbuilt.iter().sum();
    let raining = sim.world().view().is_raining();
    let loose_spoil: u32 = st.items.0.iter().filter_map(|i| i.stock.stock.cell_count()).filter(|(m, _)| *m == Material::Soil).map(|(_, n)| n).sum();
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    let worst = |a: [f64; 3]| a.iter().map(|x| x.abs()).fold(0.0, f64::max);
    let mut jobs = std::collections::BTreeMap::<&str, u32>::new();
    let mut blocked = std::collections::BTreeMap::<&str, u32>::new();
    let mut open_reasons = std::collections::BTreeMap::<&str, u64>::new();
    for d in st.designations.list.iter().filter(|d| d.status == cubarium_voxel_colony::Status::Open) {
        for (why, count) in cubarium_voxel_colony::Blocked::ALL.iter().zip(d.reasons) {
            if count > 0 { *open_reasons.entry(why.name()).or_default() += u64::from(count); }
        }
    }
    let mut idle_gates = Vec::new();
    for id in ids {
        if let Some((_, j, _, needs)) = cubarium_voxel_colony::colonist(sim.fauna(), *id) {
            *jobs.entry(j.kind.name()).or_default() += 1;
            if let Some(b) = j.blocked {
                *blocked.entry(b.name()).or_default() += 1;
            }
            if j.kind == cubarium_voxel_colony::JobKind::Idle
                && let Some(a) = sim.fauna().view().animal(*id)
            {
                idle_gates.push((*id, a.state, a.eating, needs.fear));
            }
        }
    }
    let deaths = &sim.fauna().view().ledger;
    let colonist_deaths: Vec<String> = cubarium_voxel_fauna::Departure::ALL
        .iter()
        .filter_map(|c| {
            let n = deaths.departed_founder(Founder::Colonist, *c);
            (n > 0).then(|| format!("{c:?}={n}"))
        })
        .collect();
    format!(
        "alive={alive}/{} dug_rock={} dug_soil={} to_world={} built={built}/{cells} wear_mean={wear_mean:.5} wear_max={wear_max:.5} worn_out={worn_out} raining={raining} store_stone={stone} store_spoil={spoil} store_wood={wood:.3} store_meat={meat:.3} hungry={hungry} landed={:.1} eaten={:.1} loose_items={} loose_spoil={loose_spoil} backlog={} \
         flushes={} flushed_cells={} max_flush_cells={} max_flush_chunks={} max_flush_tick_ms={:.1} colony_res={:.2e} from_flora={:.2e} to_flora={:.2e} cells_off={} \
         colonist_deaths={colonist_deaths:?} jobs={jobs:?} blocked={blocked:?} open_reasons={open_reasons:?} idle_gates(id,state,eating,fear)={idle_gates:?} assignment={:?} routes={:?}",
        ids.len(),
        l.cells_from_world[Material::Rock as usize],
        l.cells_from_world[Material::Soil as usize],
        l.cells_to_world.iter().sum::<u64>(),
        l.landed_in.organic,
        l.eaten_out.organic,
        st.items.0.len(),
        st.pending.queue.len(),
        fl.n,
        fl.cells,
        fl.max_cells,
        fl.max_chunks,
        fl.max_ms,
        worst(r.colony),
        worst(r.from_flora),
        worst(r.to_flora),
        r.colony_cells,
        cubarium_voxel_colony::pass(sim.fauna()),
        cubarium_voxel_colony::route_counters(sim.fauna()),
    )
}

// ------------------------------------------------------------------ the flush readout

/// Step one tick; its wall milliseconds.
fn tick(sim: &mut Sim) -> f64 {
    let t = Instant::now();
    sim.step();
    t.elapsed().as_secs_f64() * 1e3
}

/// Step until the next tick is a flush period's phase (the next flush may run on it).
fn align(sim: &mut Sim, period: u64) {
    while !(sim.world().tick() + 1).is_multiple_of(period) {
        sim.step();
    }
}

/// The ops of one arm, queued (twice the caps): job-less, from the dev op.
fn queue(sim: &mut Sim, arm: &str, rng: &mut u64, caps: u32) -> Result<(u32, u32), String> {
    let c = sim.world().config().clone();
    let v = c.voxel_m;
    let mut next = || {
        *rng ^= *rng << 13;
        *rng ^= *rng >> 7;
        *rng ^= *rng << 17;
        *rng
    };
    let (mut ops, mut refusable) = (0u32, 0u32);
    let want = 2 * caps;
    match arm {
        "dig" | "far" => {
            let patches: Vec<i64> = if arm == "far" {
                let x = (next() % u64::from(c.width)) as i64;
                vec![x, x + i64::from(c.width / 2)]
            } else {
                vec![(next() % u64::from(c.width)) as i64]
            };
            let per = want / patches.len() as u32;
            for x0 in patches {
                let z0 = 16 + (next() % u64::from(c.depth.saturating_sub(40).max(1))) as u32;
                let mut n = 0;
                'p: for layer in 0..8 {
                    for dz in 0..8u32 {
                        for dx in 0..8i64 {
                            if n >= per {
                                break 'p;
                            }
                            let Some(t) = top(sim.world(), x0 + dx, z0 + dz) else { continue };
                            let y = t.saturating_sub(layer);
                            let cell = [wrap(sim.world(), x0 + dx), y, z0 + dz];
                            let m = sim.world().view().material_at(i64::from(cell[0]), y, cell[2]);
                            if !m.is_solid() || m == Material::Bedrock {
                                continue;
                            }
                            dig::request_op(sim.fauna_mut(), Request::Dig { cell }, None, [0.0; 3])?;
                            n += 1;
                        }
                    }
                }
                ops += n;
            }
        }
        "build" => {
            let x0 = (next() % u64::from(c.width)) as i64;
            let z0 = 16 + (next() % u64::from(c.depth.saturating_sub(40).max(1))) as u32;
            let dig = sim.fauna().config().settlement.dig;
            let wall = BuildCost { stock: BuildStock::Stone, qty: blueprints::wall_cost(&dig, WallMaterial::Stone, c.voxel_m) };
            let mut cells = Vec::new();
            // A random local patch can be entirely underwater on the wide map.
            // Search all columns once, starting at that patch, for dry support.
            'b: for dz in 0..c.depth {
                for dx in 0..i64::from(c.width) {
                    if cells.len() as u32 >= want {
                        break 'b;
                    }
                    let z = (z0 + dz) % c.depth;
                    let Some(t) = top(sim.world(), x0 + dx, z) else { continue };
                    cells.push(cubarium_voxel_colony::SiteCell {
                        cell: [wrap(sim.world(), x0 + dx), t + 1, z],
                        material: Material::StoneWall,
                        need: (wall.qty > 0.0).then(|| (blueprints::lot_key(wall), wall.qty)),
                        stock: None,
                        built: false,
                        wear: 0.0,
                        worn: false,
                    });
                }
            }
            cells.sort_by_key(|c| c.cell);
            let list: Vec<[u32; 3]> = cells.iter().map(|c| c.cell).collect();
            let origin = *list.first().ok_or("build cost arm: no dry support cells in this world")?;
            let bp = blueprints::Blueprint { kind: BuildingKind::Workbench, origin, cells, at: [0.0; 3], dig: Vec::new() };
            let b = blueprints::place(sim.fauna_mut(), bp)?;
            blueprints::grant_supply(sim.fauna_mut(), b)?;
            for cell in list {
                dig::request_op(sim.fauna_mut(), Request::Build { cell, material: Material::StoneWall, blueprint: b }, None, [0.0; 3])?;
                ops += 1;
            }
        }
        "flooded" => {
            // Shore cells: dry air over a support face beside a column holding standing water,
            // and the wet cells themselves (refused Flooded).
            let view_cells: Vec<([u32; 3], bool)> = {
                let w = sim.world();
                let view = w.view();
                let mut out = Vec::new();
                let start = (next() % u64::from(c.width)) as i64;
                'f: for k in 0..i64::from(c.width) {
                    let x = start + k;
                    for z in 8..c.depth - 8 {
                        if out.len() as u32 >= want {
                            break 'f;
                        }
                        let Some(s) = cubarium_voxel_flora::highest_support(&view, x, z) else { continue };
                        let y = s.y + 1;
                        if y >= c.height {
                            continue;
                        }
                        let wet = view.free_at(x, y, z) > 0.0;
                        let shore = !wet && [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dz)| {
                            let zz = i64::from(z) + dz;
                            zz >= 0 && (zz as u32) < c.depth && view.free_at(x + dx, y, zz as u32) > 0.0
                        });
                        if shore || (wet && out.iter().filter(|(_, w)| *w).count() < 8) {
                            out.push(([wrap(w, x), y, z], wet));
                        }
                    }
                }
                out
            };
            for (cell, wet) in view_cells {
                let at = [(f64::from(cell[0]) + 0.5) * v, f64::from(cell[1]) * v, (f64::from(cell[2]) + 0.5) * v];
                let stock = Stock::cells(Material::Soil, 1);
                {
                    let mut cs = sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>();
                    cs.ledger.cells_granted_in[Material::Soil as usize] += 1;
                }
                let id = sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>().ids.take();
                dig::request_op(sim.fauna_mut(), Request::Dump { cell }, Some(Held { id, stock }), at)?;
                ops += 1;
                refusable += u32::from(wet);
            }
        }
        a => return Err(format!("no arm {a}")),
    }
    if ops == 0 { return Err(format!("{arm} cost arm: no eligible cells; no measurement taken")); }
    Ok((ops, refusable))
}

fn cost(sim: &mut Sim, out: &mut Out, reps: usize) -> Result<(), String> {
    let knobs = sim.fauna().config().settlement;
    let period = knobs.edit_period_ticks(TICK_HZ);
    const WINDOW: usize = 40;
    let mut rng = 0x9E37_79B9_7F4A_7C15u64 | 1;
    out.line(&format!(
        "# caps: flush_max_cells {} flush_max_chunks {}; period {period} ticks; window {WINDOW} ticks; reps {reps}; ops queued = 2 x the cell cap",
        knobs.flush_max_cells, knobs.flush_max_chunks
    ));
    out.line("arm | rep | ops (refusable) | flushes: cells/chunks @ tick ms | worst tick excess ms | window excess ms | control tick mean ms");
    for arm in ["dig", "build", "flooded", "far"] {
        let (mut worst_all, mut window_all) = (0.0f64, 0.0f64);
        for rep in 0..reps {
            align(sim, period);
            let control: Vec<f64> = (0..WINDOW).map(|_| tick(sim)).collect();
            align(sim, period);
            let (ops, refusable) = queue(sim, arm, &mut rng, knobs.flush_max_cells)?;
            let mut edit = Vec::with_capacity(WINDOW);
            let mut flushes = Vec::new();
            for _ in 0..WINDOW {
                let ms = tick(sim);
                let cp = cubarium_voxel_colony::commit_pass(sim.fauna());
                if cp.flushed {
                    flushes.push(format!("{}/{} @ {ms:.1}", cp.cells, cp.chunks));
                }
                edit.push(ms);
            }
            let worst = edit.iter().zip(&control).map(|(e, c)| e - c).fold(0.0f64, f64::max);
            let excess: f64 = edit.iter().zip(&control).map(|(e, c)| e - c).sum();
            let mean = control.iter().sum::<f64>() / control.len() as f64;
            worst_all = worst_all.max(worst);
            window_all += excess / reps as f64;
            out.line(&format!("{arm} | {rep} | {ops} ({refusable}) | {} | {worst:.1} | {excess:.1} | {mean:.2}", flushes.join(", ")));
            // Drain what is left before the next rep.
            for _ in 0..(4 * period) {
                sim.step();
            }
        }
        out.line(&format!("{arm} | all | worst tick excess {worst_all:.1} ms | mean window excess {window_all:.1} ms"));
    }
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    out.line(&format!("# residuals: {}", r.out_of(1e-9).unwrap_or_else(|| "within 1e-9, cells exact".into())));
    Ok(())
}
