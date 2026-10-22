//! **COLONIST-BODY's probe** (`design/colony-sim-roadmap-2026-10-19.md` §5 P0, "colonist body
//! spike"): `voxel_census … colonists=SPEC.toml [colonists_out=FILE]` places colonists with the
//! god tool (`Sim::spawn_colonist`: grown, full, members of the placeholder colony) on dry land
//! near the lake at one minute, then follows each of them:
//! - **alive**, and when it died **of what** (the colonist lineage's departure causes that
//!   moved in the tick it left: `starved`, `drowned`, `killed_by_veilhound`, …);
//! - **energy**: its body, reserve (and the reserve as a share of what its body carries),
//!   energy and wound;
//! - **what it ate**: per food (fruit, carrion), the raw organic its stomach took in (the sum
//!   of each tick's rise in that stomach pool: a bite less that tick's digestion, a few parts
//!   in ten thousand low); the lineage's exact books (`eaten_by_founder_food`) are in the
//!   summary;
//! - **sleep hours**: its ticks asleep;
//! - **flights**: each flight its vigilance began (a new `flee_tick` while fleeing), and the
//!   lineage of the threat it fled.
//!
//! The spec:
//!
//! ```toml
//! seed = 1          # the placement's own stream
//! at_min = 30       # absolute sim minute (after founding)
//! count = 6
//! min_m = 0.5       # dry land at least this far from the lake's open water...
//! max_m = 6.0       # ...and within this of it
//! spacing_m = 1.0   # colonists at least this far apart
//! arrive_reserve = 1.0  # COLONY-QUICKS: the reserve's share of its cap at placement (default full)
//! arrive_stomach = 1.0  # ...and the stomach's share of its capacity (default full; 0 = a hungry
//!                       # arrival, a quick's fixture: `Sim::spawn_colonist_arriving`)
//! ```
//!
//! `colonists_out=FILE` (default `colonists.csv`) gets one row per colonist per minute from the
//! placement on; the run's end writes `FILE.summary.txt` beside it (and the same lines on
//! stderr, prefixed `colonists:`). A resumed staged run re-finds the colonists by lineage and
//! restarts their tallies at the resume minute (the rows before it are kept).

use cubarium_voxel_fauna::{Departure, Food, Founder, State};
use cubarium_voxel_sim::Sim;
use cubarium_voxel_sim::edit::At;
use serde::Deserialize;
use std::io::Write;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(default)]
    pub seed: u64,
    pub at_min: u64,
    pub count: usize,
    #[serde(default = "half")]
    pub min_m: f64,
    #[serde(default = "six")]
    pub max_m: f64,
    #[serde(default = "one")]
    pub spacing_m: f64,
    /// The reserve's share of its cap at placement, `0..=1` (default 1: the god tool's full).
    #[serde(default = "one")]
    pub arrive_reserve: f64,
    /// The stomach's share of its capacity at placement, `0..=1` (default 1).
    #[serde(default = "one")]
    pub arrive_stomach: f64,
}

fn half() -> f64 {
    0.5
}
fn six() -> f64 {
    6.0
}
fn one() -> f64 {
    1.0
}

/// One colonist's tallies.
#[derive(Clone, Debug, Default)]
struct Tally {
    id: u64,
    placed_min: u64,
    alive: bool,
    died_min: Option<f64>,
    cause: String,
    /// Last seen stomach pools (fruit, carrion) and the cumulative intake.
    last_fruit: f64,
    last_carrion: f64,
    ate_fruit: f64,
    ate_carrion: f64,
    asleep_ticks: u64,
    flights: u64,
    /// Flights by the fled threat's lineage (index by `Founder::index`), and unknown.
    fled_from: [u64; Founder::COUNT],
    fled_unknown: u64,
    last_flee_tick: u64,
    fleeing: bool,
    /// The last-seen state, for its row and its obituary.
    body: f64,
    reserve: f64,
    reserve_frac: f64,
    energy: f64,
    wound: f64,
    x_m: f64,
    z_m: f64,
    state: &'static str,
}

pub struct Colonists {
    spec: Spec,
    out: std::fs::File,
    out_path: String,
    placed: bool,
    tallies: Vec<Tally>,
    /// The colonist lineage's deaths by cause at the last tick.
    deaths: Vec<u64>,
    /// The lineage's eaten books at the placement.
    eaten0: [f64; Food::COUNT],
}

fn state_name(s: State) -> &'static str {
    match s {
        State::Cropping => "cropping",
        State::Walking => "walking",
        State::Resting => "resting",
        State::Climbing => "climbing",
        State::Asleep => "asleep",
    }
}

/// SplitMix64, the placement's stream.
fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const HEADER: &str = "minute,id,alive,cause,x_m,z_m,state,body,reserve,reserve_frac,energy,wound,stomach_fruit,stomach_carrion,ate_fruit,ate_carrion,asleep_h,fleeing,flights,flights_veilhound,flights_lanternjaw,flights_other";

impl Colonists {
    /// `colonists=FILE` [`colonists_out=FILE`]; `None` without `colonists=`. A bad spec panics
    /// before the run starts. `resumed` keeps the rows up to `start_minute`.
    pub fn from_args(args: &[String], start_minute: u64, resumed: bool) -> Option<Colonists> {
        let path = args.iter().find_map(|a| a.strip_prefix("colonists="))?;
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("colonists={path}: {e}"));
        let spec: Spec = toml::from_str(&text).unwrap_or_else(|e| panic!("colonists={path}: {e}"));
        assert!(spec.count > 0, "colonists={path}: count must be at least one");
        assert!(spec.min_m >= 0.0 && spec.max_m > spec.min_m, "colonists={path}: needs 0 <= min_m < max_m");
        assert!(
            [spec.arrive_reserve, spec.arrive_stomach].iter().all(|f| (0.0..=1.0).contains(f)),
            "colonists={path}: arrive_reserve and arrive_stomach are shares within 0..=1"
        );
        let out_path = args.iter().find_map(|a| a.strip_prefix("colonists_out=")).unwrap_or("colonists.csv").to_string();
        let kept = if resumed {
            std::fs::read_to_string(&out_path)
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
        let mut out = std::fs::File::create(&out_path).unwrap_or_else(|e| panic!("colonists_out={out_path}: {e}"));
        write!(out, "{HEADER}\n{kept}").expect("colonists header");
        eprintln!(
            "colonists: {} at minute {} from {path} (arriving reserve {:.2}, stomach {:.2}), rows to {out_path}",
            spec.count, spec.at_min, spec.arrive_reserve, spec.arrive_stomach
        );
        Some(Colonists { spec, out, out_path, placed: false, tallies: Vec::new(), deaths: Vec::new(), eaten0: [0.0; Food::COUNT] })
    }

    /// Arrive at `minute` instead of the spec's `at_min` (QUICK-CKPT: a quick's colonists
    /// arrive at the first dawn at or after it, `cubarium_voxel_sim::grown::first_dawn_min`).
    pub fn arrive_at(&mut self, minute: u64) {
        self.spec.at_min = minute;
    }

    /// A resumed or loaded run past the placement: follow the colonists standing (their
    /// tallies start now).
    pub fn adopt(&mut self, sim: &Sim, minute: u64) {
        if minute < self.spec.at_min {
            return;
        }
        self.placed = true;
        let ids: Vec<u64> = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Colonist)).map(|a| a.id).collect();
        self.begin(sim, minute, &ids);
        eprintln!("colonists: adopted {} standing colonists at minute {minute} (tallies restart)", ids.len());
    }

    fn begin(&mut self, sim: &Sim, minute: u64, ids: &[u64]) {
        let view = sim.fauna().view();
        self.deaths = view.ledger.deaths_by_founder_cause[Founder::Colonist.index()].to_vec();
        self.eaten0 = view.ledger.eaten_by_founder_food[Founder::Colonist.index()];
        self.tallies = ids.iter().map(|&id| Tally { id, placed_min: minute, alive: true, ..Tally::default() }).collect();
        self.sample(sim);
    }

    /// **The dry land by the lake** (module note): top support faces with no standing water over
    /// them, at least `min_m` from the lake's nearest open-water column, nearest first, ties by
    /// column. The shore is those within `max_m`; the rest are the fallback ground's.
    fn shore(&self, sim: &Sim) -> Vec<(f64, u32, u32, u32)> {
        let world = sim.world();
        let c = world.config();
        let v = c.voxel_m;
        let ring = f64::from(c.width) * v;
        let lake = cubarium_voxel::hydrate::lake(world);
        let water: Vec<(f64, f64)> = lake
            .surface_cells
            .iter()
            .map(|&i| {
                let (x, _, z) = c.coords(i);
                ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v)
            })
            .collect();
        assert!(!water.is_empty(), "colonists: the world has no lake to place them by");
        let view = world.view();
        let mut out = Vec::new();
        for z in 0..c.depth {
            for x in 0..c.width {
                let Some(s) = cubarium_voxel_flora::highest_support(&view, i64::from(x), z) else { continue };
                if s.y + 1 >= c.height {
                    continue;
                }
                let above = c.index(i64::from(x), s.y + 1, z);
                if view.free[above] > 1e-6 {
                    continue;
                }
                let (cx, cz) = ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v);
                let d = water
                    .iter()
                    .map(|&(wx, wz)| {
                        let dx = (cx - wx).rem_euclid(ring);
                        dx.min(ring - dx).hypot(cz - wz)
                    })
                    .fold(f64::INFINITY, f64::min);
                if d >= self.spec.min_m {
                    out.push((d, x, s.y, z));
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.3).cmp(&(b.1, b.3))));
        out
    }

    /// Place the colonists: shore faces in a seeded order, each at least `spacing_m` from those
    /// placed; a face the god tool refuses is skipped. COLONY-REACH-GATES: all on one walking
    /// component ([`cubarium_voxel_sim::colony_start::choose`]): the largest among the shore's
    /// that fits `count`, else the world's largest, on its dry faces nearest the lake.
    fn place(&mut self, sim: &mut Sim, minute: u64) {
        let all = self.shore(sim);
        let mut faces: Vec<(f64, u32, u32, u32)> = all.iter().copied().filter(|f| f.0 <= self.spec.max_m).collect();
        for i in (1..faces.len()).rev() {
            let j = (mix(self.spec.seed ^ (i as u64).wrapping_mul(0x9E37)) % (i as u64 + 1)) as usize;
            faces.swap(i, j);
        }
        let v = sim.world().config().voxel_m;
        let ring = f64::from(sim.world().config().width) * v;
        let site = |&(_, x, y, z): &(f64, u32, u32, u32)| cubarium_voxel_flora::Site { x, y, z };
        let walk = sim.colonist_walk();
        let near: Vec<_> = faces.iter().map(site).collect();
        let ground = cubarium_voxel_sim::colony_start::choose(&walk, &near, self.spec.count, self.spec.spacing_m, ring);
        let shore_n = faces.len();
        if let Some(g) = ground {
            let pool = if g.near { faces } else { all };
            faces = pool.into_iter().filter(|f| g.holds(&walk, site(f))).collect();
            eprintln!(
                "colonists: the colony's ground: a walking component of {} nodes ({}; largest {})",
                g.size,
                if g.near { "the largest by the shore that fits them" } else { "none by the shore fits them: the world's largest" },
                walk.sizes().values().copied().max().unwrap_or(0)
            );
        }
        drop(walk);
        let mut taken: Vec<(f64, f64)> = Vec::new();
        let mut ids = Vec::new();
        let mut refused = 0usize;
        for &(_, x, y, z) in &faces {
            if ids.len() >= self.spec.count {
                break;
            }
            let (cx, cz) = ((f64::from(x) + 0.5) * v, (f64::from(z) + 0.5) * v);
            if taken.iter().any(|&(tx, tz)| {
                let dx = (cx - tx).rem_euclid(ring);
                dx.min(ring - dx).hypot(cz - tz) < self.spec.spacing_m
            }) {
                continue;
            }
            let heading = (mix(self.spec.seed.wrapping_add(ids.len() as u64)) % 6283) as f64 / 1000.0;
            match sim.spawn_colonist_arriving(At::Face { x, y, z }, heading, self.spec.arrive_reserve, self.spec.arrive_stomach) {
                Ok(id) => {
                    taken.push((cx, cz));
                    ids.push(id);
                }
                Err(_) => refused += 1,
            }
        }
        eprintln!(
            "colonists: placed {} of {} at minute {minute} ({shore_n} shore faces, {} on the ground, {refused} refused): ids {ids:?}",
            ids.len(),
            self.spec.count,
            faces.len()
        );
        self.placed = true;
        self.begin(sim, minute, &ids);
    }

    /// The minute's hook, before its census row: place at `at_min`, then one row per colonist.
    pub fn minute(&mut self, sim: &mut Sim, minute: u64) {
        if !self.placed && minute >= self.spec.at_min {
            self.place(sim, minute);
        }
        if !self.placed {
            return;
        }
        let v = sim.fauna().view();
        for t in &self.tallies {
            let (sf, sc) = v
                .animals
                .binary_search_by_key(&t.id, |a| a.id)
                .ok()
                .map_or((0.0, 0.0), |k| {
                    let p = &v.animals[k].stomach.pools;
                    (p[Food::Fruit.index()].organic, p[Food::Carrion.index()].organic)
                });
            let other: u64 = t.fled_unknown
                + Founder::ALL
                    .iter()
                    .filter(|f| !matches!(f, Founder::Chorister | Founder::Lanternjaw))
                    .map(|f| t.fled_from[f.index()])
                    .sum::<u64>();
            writeln!(
                self.out,
                "{minute},{},{},{},{:.3},{:.3},{},{:.4},{:.4},{:.4},{:.4},{:.4},{:.6},{:.6},{:.4},{:.4},{:.4},{},{},{},{},{}",
                t.id,
                u8::from(t.alive),
                t.cause,
                t.x_m,
                t.z_m,
                t.state,
                t.body,
                t.reserve,
                t.reserve_frac,
                t.energy,
                t.wound,
                sf,
                sc,
                t.ate_fruit,
                t.ate_carrion,
                t.asleep_ticks as f64 / f64::from(cubarium_voxel_fauna::TICK_HZ) / 3600.0,
                u8::from(t.fleeing),
                t.flights,
                t.fled_from[Founder::Chorister.index()],
                t.fled_from[Founder::Lanternjaw.index()],
                other,
            )
            .expect("colonists row");
        }
    }

    /// Every tick: follow each living colonist (cheap: a lookup per colonist).
    pub fn tick(&mut self, sim: &Sim) {
        if self.placed {
            self.sample(sim);
        }
    }

    fn sample(&mut self, sim: &Sim) {
        let fauna = sim.fauna();
        let view = fauna.view();
        let now = view.tick;
        let deaths = &view.ledger.deaths_by_founder_cause[Founder::Colonist.index()];
        let moved: Vec<String> = deaths
            .iter()
            .zip(&self.deaths)
            .enumerate()
            .filter(|(_, (n, o))| n > o)
            .map(|(k, _)| Departure::ALL[k].name().replace("chorister", "veilhound"))
            .collect();
        let tick_min = now as f64 / f64::from(cubarium_voxel_fauna::TICK_HZ) / 60.0;
        for t in self.tallies.iter_mut().filter(|t| t.alive) {
            let Ok(k) = view.animals.binary_search_by_key(&t.id, |a| a.id) else {
                t.alive = false;
                t.died_min = Some(tick_min);
                t.cause = if moved.is_empty() { "left".to_string() } else { moved.join("+") };
                continue;
            };
            let a = &view.animals[k];
            let pools = &a.stomach.pools;
            let (f, c) = (pools[Food::Fruit.index()].organic, pools[Food::Carrion.index()].organic);
            if t.body > 0.0 {
                t.ate_fruit += (f - t.last_fruit).max(0.0);
                t.ate_carrion += (c - t.last_carrion).max(0.0);
            }
            t.last_fruit = f;
            t.last_carrion = c;
            if a.state == State::Asleep {
                t.asleep_ticks += 1;
            }
            let sc = cubarium_voxel_fauna::effective_config(view.config, a);
            t.body = a.body;
            t.reserve = a.reserve;
            t.reserve_frac = if a.body > 0.0 { a.reserve / sc.reserve_of(a.body).max(1e-12) } else { 0.0 };
            t.energy = a.energy;
            t.wound = a.wound;
            t.x_m = a.pose.x;
            t.z_m = a.pose.z;
            t.state = state_name(a.state);
            if let Some(p) = fauna.percept(t.id) {
                let g = &p.vigil;
                if g.fleeing && (!t.fleeing || g.flee_tick != t.last_flee_tick) {
                    t.flights += 1;
                    t.last_flee_tick = g.flee_tick;
                    match view.animals.binary_search_by_key(&g.flee_id, |b| b.id).ok().and_then(|j| view.animals[j].founder) {
                        Some(from) => t.fled_from[from.index()] += 1,
                        None => t.fled_unknown += 1,
                    }
                }
                t.fleeing = g.fleeing;
            }
        }
        self.deaths = deaths.to_vec();
    }

    /// The run's end: one summary line per colonist and the lineage's books, to stderr and to
    /// `FILE.summary.txt`.
    pub fn finish(&mut self, sim: &Sim, minute: u64) {
        if !self.placed {
            eprintln!("colonists: never placed (the run ended at minute {minute}, before {})", self.spec.at_min);
            return;
        }
        let view = sim.fauna().view();
        let eaten = view.ledger.eaten_by_founder_food[Founder::Colonist.index()];
        let mut lines = vec![format!(
            "colonists: minute {minute}; {} placed at {}, {} alive",
            self.tallies.len(),
            self.tallies.first().map_or(self.spec.at_min, |t| t.placed_min),
            self.tallies.iter().filter(|t| t.alive).count()
        )];
        for t in &self.tallies {
            let fled: Vec<String> = Founder::ALL
                .iter()
                .filter(|f| t.fled_from[f.index()] > 0)
                .map(|f| format!("{}x{}", if *f == Founder::Chorister { "veilhound" } else { f.name() }, t.fled_from[f.index()]))
                .chain((t.fled_unknown > 0).then(|| format!("unknown x{}", t.fled_unknown)))
                .collect();
            lines.push(format!(
                "colonists: id {} {} body {:.2} reserve {:.2} ({:.0}% of cap) energy {:.2} wound {:.2}; ate fruit {:.3} carrion {:.3}; asleep {:.2} h; flights {} [{}]",
                t.id,
                if t.alive { "alive".to_string() } else { format!("died m{:.1} {}", t.died_min.unwrap_or(f64::NAN), t.cause) },
                t.body,
                t.reserve,
                100.0 * t.reserve_frac,
                t.energy,
                t.wound,
                t.ate_fruit,
                t.ate_carrion,
                t.asleep_ticks as f64 / f64::from(cubarium_voxel_fauna::TICK_HZ) / 3600.0,
                t.flights,
                fled.join(" "),
            ));
        }
        lines.push(format!(
            "colonists: lineage books since placement: eaten fruit {:.3} carrion {:.3} (raw organic); deaths by cause {}",
            eaten[Food::Fruit.index()] - self.eaten0[Food::Fruit.index()],
            eaten[Food::Carrion.index()] - self.eaten0[Food::Carrion.index()],
            Departure::ALL
                .iter()
                .filter(|d| self.deaths[d.index()] > 0)
                .map(|d| format!("{}={}", d.name().replace("chorister", "veilhound"), self.deaths[d.index()]))
                .collect::<Vec<_>>()
                .join(" ")
        ));
        let mut file = std::fs::File::create(format!("{}.summary.txt", self.out_path)).expect("colonists summary");
        for l in &lines {
            eprintln!("{l}");
            writeln!(file, "{l}").expect("colonists summary line");
        }
    }
}
