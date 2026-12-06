//! `vh_meat` (BONDS-MEAT diagnosis): **where a Veilhound's kill goes.** CPU only; no window,
//! no GPU. A readout, not a rule: nothing here is read by the simulation.
//!
//! ```text
//! vh_meat found seed=N [config=FILE] [minutes=240] [threads=T] [every=10] [set=P=V ...]
//! vh_meat load=DIR    [config=FILE] [minutes=20]  [threads=T] [every=10] [set=P=V ...]
//! vh_meat scene       [config=FILE] [minutes=30]  [threads=T] [every=5] [size=4] [prey=6] [prey_m=13] [reserve=0.3]
//!                     [pups=0] [pup_age=0] [pup_reserve=born] [width_m=40]
//!                     [carry=-1] [carry_young=3] [carry_reserve=0.6]
//! ```
//!
//! `found` founds the config's world (as `hunter_study found` does) and runs it; `load`
//! continues a save; `scene` (bonds only) founds one group on bare soil with `prey`
//! frondgrazers `prey_m` from its den (on a ring `width_m` round, so a point is at most half of
//! it from the den), the hounds at `reserve` of a full reserve; with `pups`,
//! the first grown hound that can pay whelps that many at the den (paid at a full reserve, then
//! set back to `reserve`), aged `pup_age` of the lineage's independence age, each pup's reserve
//! at `pup_reserve` of its cap when given. With `carry` at 0 or more (BONDS-STAY), the first
//! grown hound carries a litter of `carry_young` with that share of its gestation already paid
//! (the escrow set by hand, matter introduced), its reserve at `carry_reserve` of its cap; a
//! `C,` line every `every` minutes follows it (reserve, stomach, instalments, label, den
//! distance, the carrier feedings booked), and a `CS,` line sums it at the end.
//!
//! Every tick it follows each dead body a Veilhound killed in the window (its remains record,
//! by the dead animal's id) and books what leaves it: rot (from the record's `rot`), bites
//! (the record's loss less rot, split over the bodies near it whose stomach rose that tick,
//! by how much it rose), any move of the record (`drag_m`: BONDS-EAT, none is expected), and
//! what the record still held when it
//! ended (shed to the ground's carrion) or at the window's end. Each bite share is classed by
//! the eater: `killer`, `packmate` (a grown hound of the killer's group at the bite), `pup`
//! (a dependent hound), `hound` (any other Veilhound), or the eater's lineage (a scavenger).
//! Per hound it books its gross stomach rise (every source), what it took from tracked kills,
//! its path, its asleep/awake/moving ticks, ticks hungry (eating latch on), ticks hungry while
//! a kill of its group was still edible and it was more than `near_m` from it, and (bonds)
//! the tactic's held labels.
//!
//! Lines: `M,` progress every `every` minutes; at the end `K,` one per kill, `H,` one per hound,
//! `L,` the Veilhound's ledger over the window. A pup's `gross_stomach_rise` less its
//! `from_kills` is what was regurgitated to it (a pup's stomach has no other source);
//! `provision_received` is the reserve fallback, which goes to its reserve.
//!
//! BONDS-OWED: a `D,` line the tick a Veilhound leaves the roster, with its state the tick
//! before (age, lifespan, reserve, stomach, wound, place, den distance, held label) and the
//! cause: the cause on its remains record if one was laid (every death lays one:
//! `step/act.rs` `lay_remains`), else the Veilhound departure counters of the ledger that
//! moved that tick (`removed` has no record: a lost support face, `step/begin.rs`, or a
//! removal command), else `no_cause_recorded`. A `DL,` line at the end sums the ledger's
//! Veilhound departures over the window by cause.

use std::collections::BTreeMap;
use std::path::Path;

use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_fauna::{Animal, Departure, Fauna, FaunaLedger, Founder, State, TICK_HZ};
use cubarium_voxel_flora::{Flora, Site};
use cubarium_voxel_sim::params::{Layers, Params};
use cubarium_voxel_sim::{Sim, SimConfig};

const VH: Founder = Founder::Chorister;
/// A body within this of a dead body whose stomach rose is a candidate eater of it.
const EAT_M: f64 = 2.0;
/// A hungry hound farther than this from its group's edible kill is "away from the meat".
const NEAR_M: f64 = 3.0;
/// A hound whose stomach has not risen for this long is not eating.
const IDLE_S: f64 = 5.0;

/// The branch's own reading of groups, dens and dependents (bonds: the bonds read-out).
mod branch {
    use super::*;
    pub const NAME: &str = "bonds";
    pub fn groups(f: &Fauna) -> BTreeMap<u64, u64> {
        let out = cubarium_voxel_fauna::social::groups(f);
        let mut m = BTreeMap::new();
        for g in &out.groups {
            for &id in g.grown.iter().chain(g.dependants.iter()) {
                m.insert(id, g.label);
            }
        }
        m
    }
    pub fn dependent(f: &Fauna, a: &Animal) -> bool {
        cubarium_voxel_fauna::social::dependent(f.config(), a)
    }
    pub fn den(f: &Fauna, a: &Animal) -> Option<Site> {
        f.den_of(a.id)
    }
    pub fn held(f: &Fauna, id: u64) -> &'static str {
        f.hound_held(id).unwrap_or("-")
    }
    pub fn carrier_fed(f: &Fauna) -> f64 {
        f.view().ledger.carrier_fed_organic
    }
}

fn arg<'a>(args: &'a [String], k: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix(k))
}

fn resolve(args: &[String], default: &str) -> Params {
    let path = arg(args, "config=").unwrap_or(default);
    let cfg = cubarium::voxel::load_config(Path::new(path)).unwrap_or_else(|e| panic!("config {path}: {e}"));
    let mut file = toml::Table::new();
    if !cfg.sim.flora.is_empty() {
        file.insert("flora".into(), toml::Value::Table(cfg.sim.flora));
    }
    if !cfg.sim.fauna.is_empty() {
        file.insert("fauna".into(), toml::Value::Table(cfg.sim.fauna));
    }
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=").map(str::to_string)).collect();
    Params::resolve_over(Params { world: cfg.sim.world, ..Params::defaults() }, &Layers { file: Some(file), sets, ..Layers::default() })
        .unwrap_or_else(|e| panic!("the parameter set: {e}"))
}

fn wdelta(fx: f64, fz: f64, tx: f64, tz: f64, ring: f64) -> (f64, f64) {
    let mut dx = (tx - fx).rem_euclid(ring);
    if dx > 0.5 * ring {
        dx -= ring;
    }
    (dx, tz - fz)
}

fn dist(a: (f64, f64), b: (f64, f64), ring: f64) -> f64 {
    let (dx, dz) = wdelta(a.0, a.1, b.0, b.1, ring);
    dx.hypot(dz)
}

fn centre(s: Site, v: f64) -> (f64, f64) {
    ((f64::from(s.x) + 0.5) * v, (f64::from(s.z) + 0.5) * v)
}

#[derive(Default)]
struct Kill {
    minute: f64,
    lineage: String,
    organic0: f64,
    killer: Option<u64>,
    group: Option<u64>,
    killer_den_m: f64,
    mates_at_kill: Vec<f64>,
    last_org: f64,
    last_rot: f64,
    last_pos: (f64, f64),
    rot: f64,
    drag_m: f64,
    eaten: BTreeMap<String, f64>,
    by: BTreeMap<u64, f64>,
    unattributed: f64,
    ended: f64,
    gone_min: Option<f64>,
    first_bite_min: Option<f64>,
    end_den_m: f64,
}

#[derive(Default)]
struct Hound {
    born_min: f64,
    last_min: f64,
    ticks: u64,
    asleep: u64,
    moving: u64,
    path_m: f64,
    last_pos: Option<(f64, f64)>,
    stomach: f64,
    gross: f64,
    from_kills: f64,
    hungry: u64,
    emergency: u64,
    hungry_away: u64,
    hungry_away_m: f64,
    hungry_near_idle: u64,
    blind: u64,
    last_rise: u64,
    target: u64,
    fullness_sum: f64,
    min_fullness: f64,
    labels: BTreeMap<&'static str, u64>,
    pup: bool,
}

struct Ledger {
    swallowed: f64,
    upkeep: f64,
    motor: f64,
    strikes: u64,
    hits: u64,
    carrion: f64,
    given: f64,
    received: f64,
    regurgitated: f64,
    carrier_fed: f64,
}

/// The followed carrier's window (BONDS-STAY).
#[derive(Default)]
struct Carrier {
    id: u64,
    ticks0: u64,
    paid_ticks: u64,
    min_fraction: f64,
    at_den: u64,
    awake: u64,
    ticks: u64,
    labels: BTreeMap<&'static str, u64>,
    feeds0: u64,
    fed0: f64,
    failed0: u64,
    born0: u64,
}

/// A departure's name for the readout (the Veilhound by its name).
fn cause_name(d: Departure) -> &'static str {
    match d {
        Departure::Killed { by } if by == VH => "killed_by_veilhound",
        d => d.name(),
    }
}

/// The ledger's Veilhound departures, by cause, in [`Departure::ALL`] order.
fn vh_departures(l: &FaunaLedger) -> Vec<u64> {
    Departure::ALL.iter().map(|&d| l.departed_founder(VH, d)).collect()
}

fn ledger(f: &Fauna) -> Ledger {
    let l = &f.view().ledger;
    let k = VH.index();
    Ledger {
        swallowed: l.swallowed_by_founder[k],
        upkeep: l.upkeep_by_founder[k],
        motor: l.motor_by_founder[k],
        strikes: l.strikes_by_founder[k],
        hits: l.hits_by_founder[k],
        carrion: l.eaten_carrion_by_founder[k],
        given: l.provision_given_organic,
        received: l.provision_received_organic,
        regurgitated: l.regurgitated.organic,
        carrier_fed: branch::carrier_fed(f),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    cubarium_voxel_sim::experiment_args(&args);
    let mode = args.get(1).map(String::as_str).unwrap_or("");
    let mut carrier = None;
    let (sim, minutes, every) = match mode {
        "found" => {
            let params = resolve(&args, "config/desktop/terrarium-wide.toml");
            let seed: u64 = arg(&args, "seed=").map_or(1, |s| s.parse().unwrap());
            let wc = params.world.clone();
            let founded = cubarium::voxel::found(
                &wc,
                &cubarium::voxel::LayerConfig::new(&params, wc.voxel_m),
                params.fauna.founder_counts(),
                cubarium::voxel::Seeds::from(seed),
                false,
            );
            eprintln!("founded seed {} ({})", founded.seed, if founded.accepted { "accepted" } else { "NOT accepted" });
            (Sim::ambient(founded.world, founded.flora, founded.fauna, SimConfig::experiment()), 240.0, 10.0)
        }
        "load" | "" if arg(&args, "load=").is_some() => {
            let params = resolve(&args, "config/desktop/terrarium-wide.toml");
            let dir = Path::new(arg(&args, "load=").unwrap());
            let s = cubarium_voxel_sim::saved::load(dir, &[]).unwrap_or_else(|e| panic!("load: {e}"));
            let (world, mut flora, mut fauna) = (s.world, s.flora, s.fauna);
            flora.replace_config(params.flora_for_world()).expect("plant config");
            fauna.replace_config(params.fauna.clone()).expect("animal config");
            cubarium_voxel_sim::saved::restore(&mut fauna, &[]).expect("heuristics");
            (Sim::ambient(world, flora, fauna, SimConfig::experiment()), 20.0, 10.0)
        }
        "scene" => {
            let (sim, c) = scene(&args);
            carrier = c;
            (sim, 30.0, 5.0)
        }
        _ => panic!("usage: vh_meat found seed=N | load=DIR | scene  [config=FILE] [minutes=M] [threads=T] [every=E]"),
    };
    let minutes: f64 = arg(&args, "minutes=").map_or(minutes, |m| m.parse().unwrap());
    let every: f64 = arg(&args, "every=").map_or(every, |m| m.parse().unwrap());
    let trace_s: f64 = arg(&args, "trace_s=").map_or(0.0, |m| m.parse().unwrap());
    run(sim, minutes, every, trace_s, carrier);
}

/// One bonded group on bare soil with `prey` frondgrazers `prey_m` from its den (bonds).
fn scene(args: &[String]) -> (Sim, Option<u64>) {
    let params = resolve(args, "config/desktop/terrarium.toml");
    let size: usize = arg(args, "size=").map_or(4, |s| s.parse().unwrap());
    let prey: usize = arg(args, "prey=").map_or(6, |s| s.parse().unwrap());
    let prey_m: f64 = arg(args, "prey_m=").map_or(13.0, |s| s.parse().unwrap());
    let reserve: f64 = arg(args, "reserve=").map_or(0.3, |s| s.parse().unwrap());
    let pups: u32 = arg(args, "pups=").map_or(0, |s| s.parse().unwrap());
    let pup_age: f64 = arg(args, "pup_age=").map_or(0.0, |s| s.parse().unwrap());
    let pup_reserve: Option<f64> = arg(args, "pup_reserve=").map(|s| s.parse().unwrap());
    let width_m: f64 = arg(args, "width_m=").map_or(40.0, |s| s.parse().unwrap());
    let carry: f64 = arg(args, "carry=").map_or(-1.0, |s| s.parse().unwrap());
    let carry_young: u32 = arg(args, "carry_young=").map_or(3, |s| s.parse().unwrap());
    let carry_reserve: f64 = arg(args, "carry_reserve=").map_or(0.6, |s| s.parse().unwrap());
    let base = params.world.clone();
    let v = base.voxel_m;
    let (width, depth) = (((width_m / v).ceil() as u32).max(64), ((20.0 / v).ceil() as u32).max(16));
    let c = Config { width, height: 28, depth, ..base };
    let mut world = World::empty(c);
    let ground = 4u32;
    let mut edits = Vec::new();
    for z in 0..depth {
        for x in 0..width {
            edits.push(CellEdit { x: i64::from(x), y: 0, z, material: Material::Bedrock });
            for y in 1..=ground {
                edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world.apply_batch(&edits);
    let flora = Flora::new(params.flora_for_world());
    let mut fauna = Fauna::new(params.fauna.clone());
    let den = Site { x: width / 4, y: ground, z: depth / 2 };
    let stores = cubarium_voxel_fauna::StartingStores { body: 1.0, reserve };
    let founded = fauna.found_group(&world, den, VH, stores, 0.0, size);
    assert!(!founded.is_empty(), "the group could not be founded at {den:?}");
    let mut litter = Vec::new();
    if pups > 0 {
        for &mother in &founded {
            fauna.set_reserve_fraction(mother, 1.0);
            let born = fauna.whelp(&world.view(), mother, pups);
            fauna.set_reserve_fraction(mother, reserve);
            if let Ok(ids) = born {
                let independence = params.fauna.founder(VH).pack.map_or(0.0, |p| p.independence_age_s);
                let age = (pup_age.max(0.0) * independence * f64::from(TICK_HZ)) as u64;
                for &p in &ids {
                    fauna.body_mut(p).age_ticks = age;
                    if let Some(r) = pup_reserve {
                        fauna.set_reserve_fraction(p, r);
                    }
                }
                litter = ids;
                break;
            }
        }
        assert!(!litter.is_empty(), "no grown hound could whelp at {den:?}");
    }
    // BONDS-STAY: the first grown hound carries a litter with `carry` of its gestation paid.
    let mut carrier = None;
    if carry >= 0.0 {
        let id = founded[0];
        let core = params.fauna.founder(VH).core;
        let n = core.reproduction.gestation_ticks();
        let paid = ((carry.min(1.0) * n as f64) as u64).min(n.saturating_sub(1));
        let organic = core.reproduction.package_cost(&core) * f64::from(carry_young.max(1)) * (paid as f64 / n as f64);
        fauna.set_reserve_fraction(id, carry_reserve);
        let mut a = fauna.body_mut(id);
        let held = (a.body + a.reserve).max(1e-300);
        let (mineral, energy) = (a.mineral * organic / held, a.energy * organic / held);
        a.reproduction.escrow = Some(cubarium_voxel_fauna::Escrow { organic, mineral, energy, ticks: paid, young: carry_young, sire: None });
        drop(a);
        carrier = Some(id);
        println!("scene: carrier {id} with {carry_young} young, {paid} of {n} instalments paid ({organic:.4} organic), reserve {carry_reserve} of its cap");
    }
    let mut placed = Vec::new();
    for k in 0..prey {
        let dz = (k as f64 - (prey as f64 - 1.0) / 2.0) * 1.2;
        let x = (f64::from(den.x) * v + prey_m) / v;
        let z = (f64::from(den.z) * v + dz) / v;
        let site = Site { x: x as u32, y: ground, z: (z.max(1.0) as u32).min(depth - 2) };
        let spec = cubarium_voxel_fauna::BodySpec {
            stage: cubarium_voxel_fauna::BodyStage::Adult,
            fullness: Some(1.0),
            stomach: None,
            group: Default::default(),
            heading_rad: 0.0,
            age: Default::default(),
            juvenile_body: None,
        };
        match fauna.place_body(&world, &flora, Founder::Browser, cubarium_voxel_fauna::Spot::Face(site), spec) {
            Ok(p) => placed.push(format!("{p:?}")),
            Err(e) => eprintln!("prey {k} at {site:?}: {e}"),
        }
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    println!("scene: group {founded:?} at den {den:?}, reserve {reserve}; pups {litter:?} aged {pup_age} of independence; prey {placed:?} at {prey_m} m; {width}x{depth} cells at {v} m");
    (Sim::ambient(world, flora, fauna, SimConfig::experiment()), carrier)
}

fn run(mut sim: Sim, minutes: f64, every: f64, trace_s: f64, carrier: Option<u64>) {
    let hz = u64::from(TICK_HZ);
    let total = (minutes * 60.0 * hz as f64).round() as u64;
    let every_t = ((every * 60.0 * hz as f64).round() as u64).max(1);
    let trace_t = (trace_s * hz as f64).round() as u64;
    let v = sim.world().config().voxel_m;
    let ring = f64::from(sim.world().config().width) * v;
    let t0 = sim.fauna().view().tick;
    let min_of = |t: u64| t as f64 / (60.0 * hz as f64);
    let l0 = ledger(sim.fauna());
    let mut kills: BTreeMap<u64, Kill> = BTreeMap::new();
    let mut hounds: BTreeMap<u64, Hound> = BTreeMap::new();
    let mut targets: BTreeMap<u64, Option<u64>> = BTreeMap::new();
    let mut marks: BTreeMap<u64, Vec<(u64, u64)>> = BTreeMap::new();
    let mut fruitless_counts = (0u64, 0u64);
    let p = *sim.fauna().config().founder(VH);
    println!("vh_meat,{},start_tick={t0},minutes={minutes},ring_m={ring:.1}", branch::NAME);
    println!("D,minute,tick,id,pup,age_min,lifespan_min,age_of_lifespan,reserve,reserve_fraction,stomach_of_K,wound,x,z,den_m,label,state,cause,cause_source");
    // BONDS-OWED: each hound as last seen (the body, its held label, its den distance).
    let mut seen: BTreeMap<u64, (Animal, &'static str, f64, bool)> = BTreeMap::new();
    let deps0 = vh_departures(&sim.fauna().view().ledger);
    let mut deps = deps0.clone();
    let mut follow = carrier.map(|id| {
        let l = &sim.fauna().view().ledger;
        let ticks0 = sim.fauna().view().animals.iter().find(|a| a.id == id).and_then(|a| a.reproduction.escrow).map_or(0, |e| e.ticks);
        println!("C,minute,id,reserve_fraction,reserve,stomach,escrow_ticks,escrow_organic,label,state,den_m,carrier_feeds,carrier_fed_organic,gestations_failed,born");
        Carrier { id, ticks0, min_fraction: 1.0, feeds0: l.carrier_feeds, fed0: l.carrier_fed_organic, failed0: l.gestations_failed, born0: l.born, ..Carrier::default() }
    });
    for step in 1..=total {
        // Stomachs of every body near a live tracked kill, before the tick.
        let pre: Vec<(u64, u64, f64)> = {
            let view = sim.fauna().view();
            let live: Vec<(u64, (f64, f64))> = kills.iter().filter(|(_, k)| k.gone_min.is_none()).map(|(&c, k)| (c, k.last_pos)).collect();
            if live.is_empty() {
                Vec::new()
            } else {
                view.animals
                    .iter()
                    .filter_map(|a| {
                        let (d, c) = live.iter().map(|&(c, at)| (dist((a.pose.x, a.pose.z), at, ring), c)).min_by(|x, y| x.0.total_cmp(&y.0))?;
                        (d <= EAT_M).then_some((a.id, c, a.stomach.organic()))
                    })
                    .collect()
            }
        };
        sim.step();
        let fa = sim.fauna();
        let view = fa.view();
        let now = view.tick;
        let minute = min_of(now - t0);
        let by_id = |id: u64| view.animals.binary_search_by_key(&id, |a| a.id).ok().map(|j| &view.animals[j]);
        let mut groups: Option<BTreeMap<u64, u64>> = None;
        // BONDS-OWED: the hounds that left the roster this tick, and why.
        {
            let now_deps = vh_departures(&view.ledger);
            let moved: Vec<&'static str> =
                Departure::ALL.iter().zip(now_deps.iter().zip(&deps)).filter(|(_, (n, o))| n > o).map(|(&d, (n, o))| if n - o > 1 { "several" } else { cause_name(d) }).collect();
            let gone: Vec<u64> = seen.keys().copied().filter(|&id| by_id(id).is_none()).collect();
            for id in gone {
                let (a, label, den_m, pup) = seen.remove(&id).expect("seen");
                let (cause, source) = match view.remains.iter().find(|r| r.id == id) {
                    Some(r) => (cause_name(r.cause).to_string(), format!("remains_record_died_tick={}", r.died_tick)),
                    None if !moved.is_empty() => (moved.join("+"), "ledger_counter_no_record".to_string()),
                    None => ("no_cause_recorded".to_string(), "none".to_string()),
                };
                let tick_min = |t: u64| t as f64 / (60.0 * hz as f64);
                let cap = p.core.reserve_of(a.body).max(1e-300);
                println!(
                    "D,{minute:.2},{now},{id},{pup},{:.1},{:.1},{:.3},{:.4},{:.3},{:.3},{:.3},{:.1},{:.1},{den_m:.1},{label},{:?},{cause},{source}",
                    tick_min(a.age_ticks),
                    tick_min(a.lifespan_ticks),
                    if a.lifespan_ticks > 0 { a.age_ticks as f64 / a.lifespan_ticks as f64 } else { f64::NAN },
                    a.reserve,
                    a.reserve / cap,
                    a.stomach.organic() / p.gut.capacity(a.body).max(1e-300),
                    a.wound,
                    a.pose.x,
                    a.pose.z,
                    a.state,
                );
            }
            deps = now_deps;
        }
        // New kills.
        for r in view.remains.iter() {
            if r.cause != (Departure::Killed { by: VH }) || kills.contains_key(&r.id) || r.died_tick <= t0 {
                continue;
            }
            let at = (r.pose.x, r.pose.z);
            let killer = targets
                .iter()
                .filter(|(_, t)| **t == Some(r.id))
                .filter_map(|(&h, _)| by_id(h).map(|a| (dist((a.pose.x, a.pose.z), at, ring), h)))
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .map(|(_, h)| h);
            let g = groups.get_or_insert_with(|| branch::groups(fa));
            let group = killer.and_then(|h| g.get(&h).copied());
            let killer_den_m = killer.and_then(by_id).and_then(|a| branch::den(fa, a)).map_or(f64::NAN, |d| dist(centre(d, v), at, ring));
            let mates_at_kill = view
                .animals
                .iter()
                .filter(|a| a.founder == Some(VH) && Some(a.id) != killer && group.is_some() && g.get(&a.id).copied() == group && !branch::dependent(fa, a))
                .map(|a| dist((a.pose.x, a.pose.z), at, ring))
                .collect();
            kills.insert(
                r.id,
                Kill {
                    minute,
                    lineage: r.lineage.map_or("none".into(), |f| format!("{f:?}")),
                    organic0: r.at_death.organic,
                    killer,
                    group,
                    killer_den_m,
                    mates_at_kill,
                    last_org: r.at_death.organic,
                    last_rot: r.rot,
                    last_pos: at,
                    ..Kill::default()
                },
            );
        }
        // What left each tracked kill this tick.
        for (&c, k) in kills.iter_mut().filter(|(_, k)| k.gone_min.is_none()) {
            let rec = view.remains.iter().find(|r| r.id == c);
            let eaters: Vec<(u64, f64)> = pre
                .iter()
                .filter(|&&(_, kc, _)| kc == c)
                .filter_map(|&(id, _, s0)| by_id(id).map(|a| (id, a.stomach.organic() - s0)))
                .filter(|&(_, ds)| ds > 1e-12)
                .collect();
            let rise: f64 = eaters.iter().map(|e| e.1).sum();
            let (eaten, gone) = match rec {
                Some(r) => {
                    let drot = (r.rot - k.last_rot).max(0.0);
                    let keep = (-drot).exp();
                    let before_rot = if keep > 0.0 { r.held.organic / keep } else { k.last_org };
                    let decay = (before_rot - r.held.organic).max(0.0);
                    let eaten = (k.last_org - before_rot).max(0.0);
                    k.rot += decay;
                    let pos = (r.pose.x, r.pose.z);
                    k.drag_m += dist(k.last_pos, pos, ring);
                    k.last_pos = pos;
                    k.last_org = r.held.organic;
                    k.last_rot = r.rot;
                    (eaten, false)
                }
                None => (rise.min(k.last_org), true),
            };
            if eaten > 1e-12 {
                k.first_bite_min.get_or_insert(minute);
                if rise > 0.0 {
                    let g = groups.get_or_insert_with(|| branch::groups(fa));
                    for &(id, ds) in &eaters {
                        let share = eaten * ds / rise;
                        let a = by_id(id).expect("an eater is alive");
                        let class = if Some(id) == k.killer {
                            "killer".to_string()
                        } else if a.founder == Some(VH) {
                            if branch::dependent(fa, a) {
                                "pup".into()
                            } else if k.group.is_some() && g.get(&id).copied() == k.group {
                                "packmate".into()
                            } else {
                                "hound".into()
                            }
                        } else {
                            a.founder.map_or("none".into(), |f| format!("{f:?}"))
                        };
                        *k.eaten.entry(class).or_default() += share;
                        *k.by.entry(id).or_default() += share;
                        if let Some(h) = hounds.get_mut(&id) {
                            h.from_kills += share;
                        }
                    }
                } else {
                    k.unattributed += eaten;
                }
            }
            if gone {
                k.ended = (k.last_org - eaten).max(0.0);
                k.last_org = 0.0;
                k.gone_min = Some(minute);
                k.end_den_m = k.killer.and_then(by_id).and_then(|a| branch::den(fa, a)).map_or(f64::NAN, |d| dist(centre(d, v), k.last_pos, ring));
            }
        }
        // Trace: each new fruitless mark a hound makes, with the ledger's counters that moved.
        if trace_t > 0 {
            let l = &view.ledger;
            let now_counts = (l.carrion_trail_give_ups, l.hunt_fruitless);
            for a in view.animals.iter().filter(|a| a.founder == Some(VH)) {
                let cur: Vec<(u64, u64)> = a.hunt.fruitless.iter().map(|f| (f.until_tick, (f.x * 1000.0) as u64 * 100_000 + (f.z * 1000.0) as u64)).collect();
                let old = marks.insert(a.id, cur.clone()).unwrap_or_default();
                for f in a.hunt.fruitless.iter().filter(|f| f.until_tick > now && !old.iter().any(|o| o.0 == f.until_tick)) {
                    println!(
                        "F,{minute:.2},{},({:.1},{:.1}),label={},hunt={:?},trail_give_ups+{},hunt_fruitless+{}",
                        a.id,
                        f.x,
                        f.z,
                        branch::held(fa, a.id),
                        a.hunt.mode,
                        now_counts.0 - fruitless_counts.0,
                        now_counts.1 - fruitless_counts.1
                    );
                }
            }
            fruitless_counts = now_counts;
        }
        // Each hound.
        let cap_of = |a: &Animal| p.core.reserve_of(a.body).max(1e-300);
        for a in view.animals.iter().filter(|a| a.founder == Some(VH)) {
            let h = hounds.entry(a.id).or_insert_with(|| Hound { born_min: minute, stomach: a.stomach.organic(), min_fullness: 1.0, ..Hound::default() });
            h.last_min = minute;
            h.ticks += 1;
            h.pup = branch::dependent(fa, a);
            let s = a.stomach.organic();
            if s > h.stomach {
                h.gross += s - h.stomach;
                h.last_rise = now;
            }
            h.stomach = s;
            let pos = (a.pose.x, a.pose.z);
            if let Some(lp) = h.last_pos {
                let d = dist(lp, pos, ring);
                h.path_m += d;
                if d > 1e-4 {
                    h.moving += 1;
                }
            }
            h.last_pos = Some(pos);
            if a.state == State::Asleep {
                h.asleep += 1;
            }
            let f = (a.reserve / cap_of(a)).clamp(0.0, 1.0);
            h.fullness_sum += f;
            h.min_fullness = h.min_fullness.min(f);
            if a.emergency {
                h.emergency += 1;
            }
            let mem = fa.hound(a.id);
            if mem.is_some_and(|m| m.target.is_some()) {
                h.target += 1;
            }
            if a.state != State::Asleep {
                *h.labels.entry(branch::held(fa, a.id)).or_default() += 1;
            }
            if trace_t > 0 && step % trace_t == 0 {
                let k = p.gut.capacity(a.body).max(1e-300);
                let den_m = branch::den(fa, a).map_or(f64::NAN, |d| dist(centre(d, v), pos, ring));
                let kn = kills
                    .iter()
                    .filter(|(_, k)| k.gone_min.is_none())
                    .map(|(c, k)| {
                        let fr = a.hunt.fruitless.iter().any(|f| f.until_tick > now && dist((f.x, f.z), k.last_pos, ring) <= 1.0);
                        format!("{c}:{:.1}m:{:.2}{}", dist(pos, k.last_pos, ring), k.last_org, if fr { ":FRUITLESS" } else { "" })
                    })
                    .collect::<Vec<_>>()
                    .join("/");
                println!(
                    "T,{minute:.2},{},{:?},eating={},emerg={},stomach/K={:.3},fullness={f:.3},escrow={},label={},target={:?},carcass={:?},den_m={den_m:.1},at=({:.1},{:.1}),hunt={:?}/{},kills={kn}",
                    a.id,
                    a.state,
                    a.eating,
                    a.emergency,
                    a.stomach.organic() / k,
                    a.reproduction.escrow.is_some(),
                    branch::held(fa, a.id),
                    mem.and_then(|m| m.target),
                    mem.and_then(|m| m.carcass),
                    pos.0,
                    pos.1,
                    a.hunt.mode,
                    a.hunt.samples
                );
            }
            seen.insert(a.id, (*a, branch::held(fa, a.id), branch::den(fa, a).map_or(f64::NAN, |d| dist(centre(d, v), pos, ring)), h.pup));
            if a.eating && !h.pup {
                h.hungry += 1;
                // Its group's nearest edible kill.
                let g = groups.get_or_insert_with(|| branch::groups(fa));
                let mine = g.get(&a.id).copied();
                let near = kills
                    .values()
                    .filter(|k| k.gone_min.is_none() && k.last_org > 0.0 && (k.killer == Some(a.id) || (mine.is_some() && k.group == mine)))
                    .map(|k| dist(pos, k.last_pos, ring))
                    .min_by(f64::total_cmp);
                if let Some(d) = near.filter(|&d| d > NEAR_M) {
                    h.hungry_away += 1;
                    h.hungry_away_m += d;
                }
                // Near its group's edible kill and not eating (no stomach rise for `IDLE_S`):
                // and is that kill on a place its hunt memory holds fruitless (the meal step's
                // own exclusion)?
                if now.saturating_sub(h.last_rise) > (IDLE_S * hz as f64) as u64 {
                    let near_kills: Vec<(f64, f64)> = kills
                        .values()
                        .filter(|k| k.gone_min.is_none() && k.last_org > 0.0 && (k.killer == Some(a.id) || (mine.is_some() && k.group == mine)))
                        .filter(|k| dist(pos, k.last_pos, ring) <= NEAR_M)
                        .map(|k| k.last_pos)
                        .collect();
                    if !near_kills.is_empty() {
                        h.hungry_near_idle += 1;
                        if near_kills.iter().all(|&kp| a.hunt.fruitless.iter().any(|f| f.until_tick > now && dist((f.x, f.z), kp, ring) <= 1.0)) {
                            h.blind += 1;
                        }
                    }
                }
            }
        }
        targets = view.animals.iter().filter(|a| a.founder == Some(VH)).map(|a| (a.id, fa.hound(a.id).and_then(|m| m.target))).collect();
        if let Some(c) = follow.as_mut() {
            if let Some(a) = by_id(c.id) {
                let fr = a.reserve / cap_of(a);
                c.min_fraction = c.min_fraction.min(fr);
                c.ticks += 1;
                if let Some(e) = a.reproduction.escrow {
                    c.paid_ticks = e.ticks.saturating_sub(c.ticks0);
                }
                let den_m = branch::den(fa, a).map_or(f64::NAN, |d| dist(centre(d, v), (a.pose.x, a.pose.z), ring));
                if den_m <= p.pack.map_or(0.0, |k| k.den_radius_m) {
                    c.at_den += 1;
                }
                if a.state != State::Asleep {
                    c.awake += 1;
                    *c.labels.entry(branch::held(fa, a.id)).or_default() += 1;
                }
                if step % every_t == 0 || step == total {
                    let l = &view.ledger;
                    let e = a.reproduction.escrow;
                    println!(
                        "C,{minute:.1},{},{fr:.3},{:.4},{:.4},{},{:.4},{},{:?},{den_m:.1},{},{:.4},{},{}",
                        a.id,
                        a.reserve,
                        a.stomach.organic(),
                        e.map_or("-".into(), |e| e.ticks.to_string()),
                        e.map_or(0.0, |e| e.organic),
                        branch::held(fa, a.id),
                        a.state,
                        l.carrier_feeds - c.feeds0,
                        l.carrier_fed_organic - c.fed0,
                        l.gestations_failed - c.failed0,
                        l.born - c.born0,
                    );
                }
            }
        }
        if step % every_t == 0 || step == total {
            let l = ledger(fa);
            let alive = view.animals.iter().filter(|a| a.founder == Some(VH)).count();
            let edible: f64 = kills.values().filter(|k| k.gone_min.is_none()).map(|k| k.last_org).sum();
            println!(
                "M,{minute:.1},hounds={alive},kills={},edible_kill_organic={edible:.3},vh_carrion={:.3},vh_swallowed={:.3},vh_upkeep={:.3},vh_motor={:.3},strikes={},hits={}",
                kills.len(),
                l.carrion - l0.carrion,
                l.swallowed - l0.swallowed,
                l.upkeep - l0.upkeep,
                l.motor - l0.motor,
                l.strikes - l0.strikes,
                l.hits - l0.hits
            );
        }
    }
    // The window's end: what the live kills still hold.
    for k in kills.values_mut().filter(|k| k.gone_min.is_none()) {
        k.end_den_m = k.killer.and_then(|h| sim.fauna().view().animals.iter().find(|a| a.id == h).copied()).and_then(|a| branch::den(sim.fauna(), &a)).map_or(f64::NAN, |d| dist(centre(d, v), k.last_pos, ring));
    }
    println!("K,victim,minute,lineage,organic0,killer,group,killer_den_m,mates_at_kill_m,first_bite_min,gone_min,drag_m,end_den_m,end_x,end_z,rot,ended_to_ground,left_at_end,unattributed,eaten_by_class,eaten_by_id");
    for (c, k) in &kills {
        let fmt = |m: &BTreeMap<String, f64>| m.iter().map(|(k, v)| format!("{k}={v:.4}")).collect::<Vec<_>>().join(";");
        println!(
            "K,{c},{:.1},{},{:.4},{},{},{:.1},{},{},{},{:.1},{:.1},{:.1},{:.1},{:.4},{:.4},{:.4},{:.4},{},{}",
            k.minute,
            k.lineage,
            k.organic0,
            k.killer.map_or("-".into(), |h| h.to_string()),
            k.group.map_or("-".into(), |g| g.to_string()),
            k.killer_den_m,
            k.mates_at_kill.iter().map(|d| format!("{d:.1}")).collect::<Vec<_>>().join(";"),
            k.first_bite_min.map_or("-".into(), |m| format!("{m:.1}")),
            k.gone_min.map_or("-".into(), |m| format!("{m:.1}")),
            k.drag_m,
            k.end_den_m,
            k.last_pos.0,
            k.last_pos.1,
            k.rot,
            k.ended,
            if k.gone_min.is_none() { k.last_org } else { 0.0 },
            k.unattributed,
            fmt(&k.eaten),
            k.by.iter().map(|(id, v)| format!("{id}={v:.4}")).collect::<Vec<_>>().join(";"),
        );
    }
    println!("H,id,pup,first_min,last_min,hours,asleep_share,moving_share,path_m,gross_stomach_rise,from_kills,hungry_share,emergency_share,hungry_away_share_of_hungry,hungry_away_mean_m,hungry_near_idle_share_of_hungry,blind_share_of_hungry,target_share,fullness_mean,min_fullness,awake_labels");
    for (id, h) in &hounds {
        let t = h.ticks.max(1) as f64;
        let awake = h.ticks.saturating_sub(h.asleep).max(1) as f64;
        let labels = h.labels.iter().map(|(k, n)| format!("{k}={:.3}", *n as f64 / awake)).collect::<Vec<_>>().join(";");
        println!(
            "H,{id},{},{:.1},{:.1},{:.2},{:.3},{:.3},{:.0},{:.4},{:.4},{:.3},{:.3},{:.3},{:.1},{:.3},{:.3},{:.3},{:.3},{:.3},{labels}",
            h.pup,
            h.born_min,
            h.last_min,
            t / (3600.0 * hz as f64),
            h.asleep as f64 / t,
            h.moving as f64 / t,
            h.path_m,
            h.gross,
            h.from_kills,
            h.hungry as f64 / t,
            h.emergency as f64 / t,
            h.hungry_away as f64 / (h.hungry.max(1) as f64),
            if h.hungry_away > 0 { h.hungry_away_m / h.hungry_away as f64 } else { 0.0 },
            h.hungry_near_idle as f64 / (h.hungry.max(1) as f64),
            h.blind as f64 / (h.hungry.max(1) as f64),
            h.target as f64 / t,
            h.fullness_sum / t,
            h.min_fullness,
        );
    }
    if let Some(c) = &follow {
        let l = &sim.fauna().view().ledger;
        let awake = c.awake.max(1) as f64;
        let labels = c.labels.iter().map(|(k, n)| format!("{k}={:.3}", *n as f64 / awake)).collect::<Vec<_>>().join(";");
        println!(
            "CS,id={},instalments_paid={},min_reserve_fraction={:.3},at_den_share={:.3},carrier_feeds={},carrier_fed_organic={:.4},gestations_failed={},born={},awake_labels={labels}",
            c.id,
            c.paid_ticks,
            c.min_fraction,
            c.at_den as f64 / c.ticks.max(1) as f64,
            l.carrier_feeds - c.feeds0,
            l.carrier_fed_organic - c.fed0,
            l.gestations_failed - c.failed0,
            l.born - c.born0,
        );
    }
    let now_deps = vh_departures(&sim.fauna().view().ledger);
    let dl: Vec<String> = Departure::ALL.iter().zip(now_deps.iter().zip(&deps0)).filter(|(_, (n, o))| n > o).map(|(&d, (n, o))| format!("{}={}", cause_name(d), n - o)).collect();
    println!("DL,{}", if dl.is_empty() { "none".to_string() } else { dl.join(",") });
    let l = ledger(sim.fauna());
    println!(
        "L,swallowed={:.4},carrion={:.4},upkeep={:.4},motor={:.4},strikes={},hits={},provision_given={:.4},provision_received={:.4},regurgitated={:.4},carrier_fed={:.4}",
        l.swallowed - l0.swallowed,
        l.carrion - l0.carrion,
        l.upkeep - l0.upkeep,
        l.motor - l0.motor,
        l.strikes - l0.strikes,
        l.hits - l0.hits,
        l.given - l0.given,
        l.received - l0.received,
        l.regurgitated - l0.regurgitated,
        l.carrier_fed - l0.carrier_fed,
    );
}
