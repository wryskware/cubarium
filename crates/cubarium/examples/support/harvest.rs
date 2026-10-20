//! **HARVEST-PROBE** (`design/colony-sim-roadmap-2026-10-19.md` §5 P0; budget
//! `design/7_Research/harvest-budget-2026-10-19.md`): a scripted harvester for
//! `voxel_census … harvest=SPEC.toml`. Once per simulated minute, before that minute's row,
//! it takes what each active `[[take]]` asks for with the existing edit and withdrawal ops,
//! and books every amount as an **export**:
//! - `fell`: whole stands of one plant species, largest wood first (`Edit::remove_plant`,
//!   booked `removed_*_out` by the plant layer); stands per hour;
//! - `fruit`: the fruit on lanternberry stands and latticevine faces (and vaulttree nuts when
//!   listed), richest first (`Flora::take_stand_fruit` / `take_fruit`, re-booked from
//!   `consumed_*` to `removed_*` by `Flora::book_export`); organic units per hour;
//! - `dead_wood`: the ground's dead wood, richest site first (`Flora::take_dead_wood`, then
//!   `book_export`); organic units per hour;
//! - `hunt`: bodies of one lineage, adults first at random (`Edit::remove_animal`, booked
//!   `removed_*_out` by the animal layer, no carcass); bodies per hour;
//! - `aquifer`: water pumped out of the aquifer store (`Command::ChargeAquifer`, negative:
//!   booked in the water ledger's signed `user_in`); cubic metres per hour.
//!
//! The spec (absolute sim minutes; a take is active on `from_min <= minute < to_min`):
//!
//! ```toml
//! seed = 1                    # the picks' own random stream
//! [[take]]
//! name = "hunt"               # column prefix
//! kind = "hunt"               # fell | fruit | dead_wood | hunt | aquifer
//! lineage = "frondgrazer"     # hunt: a lineage name ("veilhound" works)
//! rate_per_h = 2.5
//! from_min = 380
//! to_min = 440
//! # species = "vaulttree"     # fell (default vaulttree)
//! # sources = ["lanternberry", "vine"]   # fruit (default); "vaulttree" adds the nuts
//! # max_total = 4             # stop after this much in all (any kind)
//! # adults_only = true        # hunt (default): only adults while any are left
//! # home_x_m = 20.0           # only within radius_m of this ring x (metres), wrapped
//! # radius_m = 15.0
//! ```
//!
//! Discrete kinds keep a fractional backlog and take a whole stand or body when it reaches
//! one; continuous kinds ask the minute's due amount and record any shortfall (`_short`)
//! without carrying it, so an empty stock never builds a debt.
//!
//! `harvest_out=FILE` (default `harvest.csv` in the working directory) gets one row per
//! minute: each take's count, organic and mineral this minute and its shortfall, then the
//! stocks the census rows lack. A resumed staged run keeps the rows up to its start minute
//! and appends.

use cubarium_voxel::Command as WorldCommand;
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_flora::{Species as Plant, SpurPhase};
use cubarium_voxel_sim::Sim;
use serde::Deserialize;
use std::io::Write;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Fell,
    Fruit,
    DeadWood,
    Hunt,
    Aquifer,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Take {
    pub name: String,
    pub kind: Kind,
    pub rate_per_h: f64,
    pub from_min: f64,
    pub to_min: f64,
    #[serde(default)]
    pub species: Option<String>,
    #[serde(default)]
    pub lineage: Option<String>,
    #[serde(default)]
    pub sources: Option<Vec<String>>,
    #[serde(default)]
    pub max_total: Option<f64>,
    #[serde(default = "yes")]
    pub adults_only: bool,
    #[serde(default)]
    pub home_x_m: Option<f64>,
    #[serde(default)]
    pub radius_m: Option<f64>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(default)]
    pub seed: u64,
    #[serde(rename = "take", default)]
    pub takes: Vec<Take>,
}

/// One take's resolved target and running state.
struct Active {
    take: Take,
    plant: Plant,
    founder: Option<Founder>,
    sources: Vec<String>,
    due: f64,
    total: f64,
}

/// What one take did in one minute.
#[derive(Clone, Copy, Default)]
struct Minute {
    n: f64,
    organic: f64,
    mineral: f64,
    short: f64,
}

pub struct Harvester {
    seed: u64,
    takes: Vec<Active>,
    out: std::fs::File,
}

fn plant_named(s: &str) -> Option<Plant> {
    Plant::ALL.into_iter().find(|p| p.name() == s)
}

/// SplitMix64: the picks' deterministic stream, keyed by (seed, minute, take, draw).
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Harvester {
    /// `harvest=FILE` [`harvest_out=FILE`]; `None` without `harvest=`. A bad spec panics
    /// before the run starts. `start_minute` is the run's first row; `resumed` keeps the
    /// file's rows up to it.
    pub fn from_args(args: &[String], start_minute: u64, resumed: bool) -> Option<Harvester> {
        let path = args.iter().find_map(|a| a.strip_prefix("harvest="))?;
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("harvest={path}: {e}"));
        let spec: Spec = toml::from_str(&text).unwrap_or_else(|e| panic!("harvest={path}: {e}"));
        let mut takes = Vec::new();
        for t in spec.takes {
            assert!(t.rate_per_h.is_finite() && t.rate_per_h >= 0.0, "take {}: rate_per_h", t.name);
            assert!(t.to_min > t.from_min, "take {}: to_min must exceed from_min", t.name);
            let plant = match &t.species {
                Some(s) => plant_named(s).unwrap_or_else(|| panic!("take {}: no plant {s:?}", t.name)),
                None => Plant::Vaulttree,
            };
            let founder = match (t.kind, &t.lineage) {
                (Kind::Hunt, Some(l)) => Some(
                    cubarium_voxel_sim::edit::lineage_named(l).unwrap_or_else(|| panic!("take {}: no lineage {l:?}", t.name)),
                ),
                (Kind::Hunt, None) => panic!("take {}: hunt needs lineage", t.name),
                _ => None,
            };
            let sources = t.sources.clone().unwrap_or_else(|| vec!["lanternberry".into(), "vine".into()]);
            for s in &sources {
                assert!(s == "vine" || plant_named(s).is_some(), "take {}: no fruit source {s:?}", t.name);
            }
            takes.push(Active { take: t, plant, founder, sources, due: 0.0, total: 0.0 });
        }
        let out_path = args.iter().find_map(|a| a.strip_prefix("harvest_out=")).unwrap_or("harvest.csv");
        let mut header = String::from("minute");
        for a in &takes {
            let n = &a.take.name;
            header.push_str(&format!(",{n}_n,{n}_organic,{n}_mineral,{n}_short"));
        }
        header.push_str(",vt_n,vt_wood,vt_foliage,lantern_fruit,vine_fruit,nuts,dead_wood,litter,ground_mineral");
        header.push_str(",stand_mineral,glowcap_n,glowcap_foliage");
        for f in LINEAGES {
            header.push_str(&format!(",n_{0},adults_{0},body_{0}", f.name()));
        }
        header.push_str(",flora_removed_organic,flora_removed_mineral,fauna_removed_organic,fauna_removed_mineral");
        header.push_str(",aquifer_m3,flora_res,fauna_res");
        let kept = if resumed {
            std::fs::read_to_string(out_path)
                .ok()
                .map(|t| {
                    t.lines()
                        .skip(1)
                        .filter(|l| l.split(',').next().and_then(|m| m.parse::<u64>().ok()).is_some_and(|m| m <= start_minute))
                        .map(|l| format!("{l}\n"))
                        .collect::<String>()
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut out = std::fs::File::create(out_path).unwrap_or_else(|e| panic!("harvest_out={out_path}: {e}"));
        write!(out, "{header}\n{kept}").expect("harvest header");
        eprintln!("harvest: {} take(s) from {path}, rows to {out_path}", takes.len());
        Some(Harvester { seed: spec.seed, takes, out })
    }

    /// The start row (no takes), so a reader has the stocks before the first harvest.
    pub fn start(&mut self, sim: &Sim, minute: u64) {
        let none = vec![Minute::default(); self.takes.len()];
        self.row(sim, minute, &none);
    }

    /// Take this minute's harvest and write its row.
    pub fn minute(&mut self, sim: &mut Sim, minute: u64) {
        let mut done = vec![Minute::default(); self.takes.len()];
        for k in 0..self.takes.len() {
            let a = &mut self.takes[k];
            let m = minute as f64;
            if m < a.take.from_min || m >= a.take.to_min {
                continue;
            }
            let mut want = a.take.rate_per_h / 60.0;
            if let Some(cap) = a.take.max_total {
                want = want.min((cap - a.total - a.due).max(0.0));
            }
            let key = mix(self.seed ^ mix(minute ^ mix(k as u64)));
            let before = removed(sim);
            let (n, short) = match a.take.kind {
                Kind::Fell | Kind::Hunt => {
                    a.due += want;
                    let mut n = 0.0;
                    while a.due >= 1.0 {
                        let took = if a.take.kind == Kind::Fell {
                            fell_one(sim, a)
                        } else {
                            hunt_one(sim, a, mix(key ^ n as u64))
                        };
                        if !took {
                            break;
                        }
                        a.due -= 1.0;
                        n += 1.0;
                    }
                    let short = if a.due >= 1.0 { std::mem::replace(&mut a.due, 0.0) } else { 0.0 };
                    (n, short)
                }
                Kind::Fruit | Kind::DeadWood => {
                    let got = if a.take.kind == Kind::Fruit { take_fruit(sim, a, want) } else { take_dead_wood(sim, a, want) };
                    (got, (want - got).max(0.0))
                }
                Kind::Aquifer => {
                    let got = -sim.world_mut().apply(WorldCommand::ChargeAquifer { volume_m3: -want });
                    (got, (want - got).max(0.0))
                }
            };
            let after = removed(sim);
            a.total += n;
            done[k] = Minute { n, organic: after.0 - before.0, mineral: after.1 - before.1, short };
        }
        self.row(sim, minute, &done);
    }

    fn row(&mut self, sim: &Sim, minute: u64, done: &[Minute]) {
        let f = sim.flora().view();
        let a = sim.fauna().view();
        let mut row = vec![minute.to_string()];
        for d in done {
            row.push(format!("{}", d.n));
            row.push(format!("{:.6}", d.organic));
            row.push(format!("{:.6}", d.mineral));
            row.push(format!("{:.6}", d.short));
        }
        let vt = f.stands.iter().filter(|s| s.species == Plant::Vaulttree);
        let (mut vn, mut vw, mut vf, mut nuts) = (0usize, 0.0, 0.0, 0.0);
        for s in vt {
            vn += 1;
            vw += s.wood;
            vf += s.foliage;
            nuts += s.fruit;
        }
        let lantern: f64 = f.stands.iter().filter(|s| s.species == Plant::Lanternberry).map(|s| s.fruit).sum();
        let vine: f64 = f.cover.faces().iter().filter(|c| c.spur == SpurPhase::Fruit).map(|c| c.fruit).sum();
        let dead: f64 = f.ground.iter().map(|g| g.dead_wood).sum();
        let litter: f64 = f.ground.iter().map(|g| g.litter).sum();
        let gmin: f64 = f.ground.iter().map(|g| g.mineral).sum();
        let smin: f64 = f.stands.iter().map(|s| s.mineral).sum();
        let gc = f.stands.iter().filter(|s| s.species == Plant::Glowcap);
        let (gn, gf) = gc.fold((0usize, 0.0), |(n, p), s| (n + 1, p + s.foliage));
        row.extend([vn.to_string(), format!("{vw:.4}"), format!("{vf:.4}"), format!("{lantern:.6}"), format!("{vine:.6}")]);
        row.extend([format!("{nuts:.6}"), format!("{dead:.4}"), format!("{litter:.4}"), format!("{gmin:.4}")]);
        row.extend([format!("{smin:.4}"), gn.to_string(), format!("{gf:.4}")]);
        for l in LINEAGES {
            let (mut n, mut adults, mut body) = (0usize, 0usize, 0.0);
            for b in a.animals.iter().filter(|b| b.founder == Some(l)) {
                n += 1;
                body += b.body;
                if cubarium_observatory::query::stage_of(a.config, b) == cubarium_observatory::query::LifeStage::Adult {
                    adults += 1;
                }
            }
            row.extend([n.to_string(), adults.to_string(), format!("{:.4}", if n > 0 { body / n as f64 } else { 0.0 })]);
        }
        row.extend([
            format!("{:.6}", f.ledger.removed_organic_out),
            format!("{:.6}", f.ledger.removed_mineral_out),
            format!("{:.6}", a.ledger.removed_organic_out),
            format!("{:.6}", a.ledger.removed_mineral_out),
        ]);
        let rel = |have: f64, want: f64| (have - want) / want.abs().max(1.0);
        row.push(format!("{:.4}", sim.world().view().aquifer_m3));
        row.push(format!("{:.3e}", rel(f.organic(), f.ledger.expected_organic())));
        row.push(format!("{:.3e}", rel(a.organic(), a.ledger.expected_organic())));
        writeln!(self.out, "{}", row.join(",")).expect("harvest row");
    }
}

/// The lineages whose numbers the rows carry.
const LINEAGES: [Founder; 7] = [
    Founder::Browser,
    Founder::Loftstrider,
    Founder::Seedporter,
    Founder::Chorister,
    Founder::Capgnawer,
    Founder::Blind,
    Founder::Bellwing,
];

/// Both layers' cumulative exports, organic and mineral.
fn removed(sim: &Sim) -> (f64, f64) {
    let f = sim.flora().view();
    let a = sim.fauna().view();
    (
        f.ledger.removed_organic_out + a.ledger.removed_organic_out,
        f.ledger.removed_mineral_out + a.ledger.removed_mineral_out,
    )
}

/// Whether ring position `x_m` lies within the take's radius of its home (always, without one).
fn near(a: &Active, x_m: f64, ring_m: f64) -> bool {
    match (a.take.home_x_m, a.take.radius_m) {
        (Some(h), Some(r)) => {
            let d = (x_m - h).rem_euclid(ring_m);
            d.min(ring_m - d) <= r
        }
        _ => true,
    }
}

fn ring(sim: &Sim) -> (f64, f64) {
    let c = sim.world().config();
    (c.voxel_m, c.voxel_m * f64::from(c.width))
}

/// Fell the largest-wood stand of the take's species; `false` when none is left.
fn fell_one(sim: &mut Sim, a: &Active) -> bool {
    let (vm, ring_m) = ring(sim);
    let pick = sim
        .flora()
        .view()
        .stands
        .iter()
        .filter(|s| s.species == a.plant && near(a, (f64::from(s.site.x) + 0.5) * vm, ring_m))
        .max_by(|p, q| p.wood.total_cmp(&q.wood).then(q.id.cmp(&p.id)))
        .map(|s| s.id);
    match pick {
        Some(id) => sim.edit(|e| e.remove_plant(id)).is_ok(),
        None => false,
    }
}

/// Remove one body of the take's lineage, an adult at random while any is left (or any body
/// when `adults_only` is off); `false` when none is left.
fn hunt_one(sim: &mut Sim, a: &Active, key: u64) -> bool {
    let (_, ring_m) = ring(sim);
    let v = sim.fauna().view();
    let mut ids: Vec<(bool, u64)> = v
        .animals
        .iter()
        .filter(|b| b.founder == a.founder && near(a, b.pose.x, ring_m))
        .map(|b| (cubarium_observatory::query::stage_of(v.config, b) == cubarium_observatory::query::LifeStage::Adult, b.id))
        .collect();
    if a.take.adults_only && ids.iter().any(|(adult, _)| *adult) {
        ids.retain(|(adult, _)| *adult);
    }
    if ids.is_empty() {
        return false;
    }
    ids.sort_unstable_by_key(|(_, id)| *id);
    let id = ids[(key % ids.len() as u64) as usize].1;
    sim.edit(|e| e.remove_animal(id)).is_ok()
}

/// Take up to `want` of fruit, richest holder first; what was taken.
fn take_fruit(sim: &mut Sim, a: &Active, want: f64) -> f64 {
    if !(want > 0.0) {
        return 0.0;
    }
    let (vm, ring_m) = ring(sim);
    enum At {
        Stand(cubarium_voxel_flora::Site),
        Vine(cubarium_voxel_flora::Face),
    }
    let mut holders: Vec<(f64, At)> = Vec::new();
    {
        let f = sim.flora().view();
        for s in f.stands.iter() {
            if s.fruit > 0.0
                && a.sources.iter().any(|n| n == s.species.name())
                && near(a, (f64::from(s.site.x) + 0.5) * vm, ring_m)
            {
                holders.push((s.fruit, At::Stand(s.site)));
            }
        }
        if a.sources.iter().any(|n| n == "vine") {
            for c in f.cover.faces() {
                if c.spur == SpurPhase::Fruit && c.fruit > 0.0 && near(a, (f64::from(c.face.x) + 0.5) * vm, ring_m) {
                    holders.push((c.fruit, At::Vine(c.face)));
                }
            }
        }
    }
    holders.sort_by(|p, q| q.0.total_cmp(&p.0));
    let mut got = 0.0;
    let flora = sim.flora_mut();
    for (_, at) in holders {
        let left = want - got;
        if left <= 0.0 {
            break;
        }
        let t = match at {
            At::Stand(site) => flora.take_stand_fruit(site, left),
            At::Vine(face) => flora.take_fruit(face, left),
        };
        if let Some(t) = t {
            got += t.organic;
            flora.book_export(t);
        }
    }
    got
}

/// Take up to `want` of dead wood, richest site first; what was taken.
fn take_dead_wood(sim: &mut Sim, a: &Active, want: f64) -> f64 {
    if !(want > 0.0) {
        return 0.0;
    }
    let (vm, ring_m) = ring(sim);
    let mut sites: Vec<(f64, cubarium_voxel_flora::Site)> = sim
        .flora()
        .view()
        .ground
        .iter()
        .filter(|g| g.dead_wood > 0.0 && near(a, (f64::from(g.site.x) + 0.5) * vm, ring_m))
        .map(|g| (g.dead_wood, g.site))
        .collect();
    sites.sort_by(|p, q| q.0.total_cmp(&p.0));
    let mut got = 0.0;
    let flora = sim.flora_mut();
    for (_, site) in sites {
        let left = want - got;
        if left <= 0.0 {
            break;
        }
        if let Some(t) = flora.take_dead_wood(site, left) {
            got += t.organic;
            flora.book_export(t);
        }
    }
    got
}
