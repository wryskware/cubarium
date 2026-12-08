//! **CISTERN's headless run**: a landing party builds a stone cistern and fills it by fetching
//! water from a pond, and (CISTERN-2) drinks, the tank's water world water. Measurement, never
//! gameplay.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --example cistern_fill -- [minutes=60] [evap=3e-5] [depth=N] [inner_x=N] [inner_z=N] [out=DIR]
//! ```
//!
//! No rain falls at all (a dry-season stretch, the open budget's prescribed rain at 0); the sun
//! lifts open water at `evap` m/s (default 3e-5, the staged recipe's `evaporation_m_per_s`, the
//! closed cycle's ceiling before humidity scales it down).
//!
//! A small flat world at the game's 0.125 m voxel (soil over rock, live water), a pond of
//! standing water dug into it, the landing party (`fauna.settlement.landing.party`, with its
//! store and provisions, `Sim::land`) and a cistern blueprint of the shipped knobs
//! (`fauna.settlement.cistern`) beside the store. Its stone is **granted** into its cells
//! (`blueprints::grant_supply`, booked `granted_in`: the colonists' digging is not this run's
//! subject); the colonists build its walls, then fetch. One `cistern_fill:` line a sim minute
//! (the walls, the water, the colonists' jobs, the world's water and the books); a summary at the
//! end: the trips, the m³ moved, the world's water before and after, and the books' residuals.
//! With `out=DIR` the lines also go to `DIR/report.txt`, and `DIR/DONE` is written at the end.

use std::io::Write as _;

use cubarium_voxel::{Command, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, blueprints, BuildingKind, JobKind};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
const W: u32 = 96;
const D: u32 = 48;
const H: u32 = 20;
/// The floor face's row: rock below `ROCK`, soil up to `TOP`.
const ROCK: u32 = 2;
const TOP: u32 = 5;

struct Out(Option<std::fs::File>);

impl Out {
    fn line(&mut self, s: &str) {
        println!("{s}");
        if let Some(f) = self.0.as_mut() {
            let _ = writeln!(f, "{s}");
        }
    }
}

fn main() -> anyhow::Result<()> {
    let mut minutes = 60.0f64;
    let mut evap = 3e-5f64;
    let mut depth: Option<u32> = None;
    let mut inner_x: Option<u32> = None;
    let mut inner_z: Option<u32> = None;
    let mut out_dir: Option<std::path::PathBuf> = None;
    for a in std::env::args().skip(1) {
        match a.split_once('=') {
            Some(("minutes", v)) => minutes = v.parse()?,
            Some(("evap", v)) => evap = v.parse()?,
            Some(("depth", v)) => depth = Some(v.parse()?),
            Some(("inner_x", v)) => inner_x = Some(v.parse()?),
            Some(("inner_z", v)) => inner_z = Some(v.parse()?),
            Some(("out", v)) => out_dir = Some(v.into()),
            _ => anyhow::bail!("unknown argument {a}"),
        }
    }
    let mut out = Out(match &out_dir {
        Some(d) => {
            std::fs::create_dir_all(d)?;
            Some(std::fs::File::create(d.join("report.txt"))?)
        }
        None => None,
    });

    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, evaporation_m_per_s: evap, rain_m_per_s: 0.0, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                let material = if y <= ROCK { Material::Rock } else { Material::Soil };
                world.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
            }
        }
    }
    // The pond: 12 x 12 columns, its top two soil cells dug out and filled.
    let cell = V * V * V;
    let mut pond = 0.0;
    for z in 30..42 {
        for x in 60..72 {
            for y in TOP - 1..=TOP {
                world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
                pond += world.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: cell });
            }
        }
    }
    let mut config = FaunaConfig::default();
    if let Some(d) = depth {
        config.settlement.cistern.depth = d;
    }
    if let Some(n) = inner_x {
        config.settlement.cistern.inner_x = n;
    }
    if let Some(n) = inner_z {
        config.settlement.cistern.inner_z = n;
    }
    let k = config.settlement;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 4, overlap: true, water_every: 1 }, None);
    let floor = f64::from(TOP + 1) * V;
    let (_, party) = sim.land([30.0 * V, floor, 24.0 * V], None).map_err(anyhow::Error::msg)?;
    let origin = [36, TOP, 26];
    let bp = blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin, &sim.world().view());
    let wall_cells = bp.cells.len();
    let id = blueprints::place(sim.fauna_mut(), bp).map_err(anyhow::Error::msg)?;
    blueprints::grant_supply(sim.fauna_mut(), id).map_err(anyhow::Error::msg)?;
    let need_day = colony::water_need_m3_per_day(sim.fauna().config(), party);
    let day_s = sim.world().config().day.day_s();
    let inner = f64::from(k.cistern.inner_x * k.cistern.inner_z) * V * V;
    out.line(&format!(
        "cistern_fill: world {W}x{H}x{D} at {V} m, day {day_s} s, pond {pond:.4} m3, party {party}, cistern {wall_cells} stone cells, capacity {:.5} m3, load {} m3, fill {} s, drink {} m3/colonist-day (party {need_day:.5} m3/day), thirst drink/weak/lethal {}/{}/{} days, evaporation {evap} m/s: a full tank's surface {:.4} m2 loses {:.5} m3/day",
        blueprints::cistern_capacity_m3(&k, V),
        k.cistern.load_m3,
        k.cistern.fill_s,
        k.thirst.drink_m3_per_day,
        k.thirst.drink_days,
        k.thirst.weak_days,
        k.thirst.lethal_days,
        inner,
        evap * day_s * inner,
    ));
    let colonists0 = colony::colonists(sim.fauna()).len();
    let water0 = sim.world().view().total_water_m3();
    let user0 = sim.world().view().ledger.user_in;
    let ticks = (minutes * 60.0 * f64::from(TICK_HZ)).round() as u64;
    let (mut built_at, mut full_at) = (None, None);
    let mut pours = 0u32;
    let mut last_m3 = 0.0;
    let mut worst = 0.0f64;
    let mut worst_world = 0.0f64;
    let mut most_thirst = 0.0f64;
    let mut drinks = 0u32;
    let mut last_drunk = 0.0;
    let started = std::time::Instant::now();
    for t in 1..=ticks {
        sim.step();
        let w = colony::cisterns(sim.fauna(), &sim.world().view())[0];
        let drunk = colony::ledger(sim.fauna()).water_drunk_m3;
        if drunk > last_drunk + 1e-15 {
            drinks += 1;
        }
        last_drunk = drunk;
        for a in sim.fauna().animals().iter().filter(|a| a.founder == Some(cubarium_voxel_fauna::Founder::Colonist)) {
            most_thirst = most_thirst.max(k.thirst.days(a.thirst_m3));
        }
        if w.complete && built_at.is_none() {
            built_at = Some(t);
        }
        if colony::ledger(sim.fauna()).water_to_world_m3 > last_m3 + 1e-15 {
            pours += 1;
        }
        last_m3 = colony::ledger(sim.fauna()).water_to_world_m3;
        if full_at.is_none() && w.capacity_m3 - w.m3 < k.cistern.load_m3 {
            full_at = Some(t);
        }
        if t % (60 * u64::from(TICK_HZ)) == 0 || t == ticks {
            let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
            worst = worst.max(r.colony_water.abs());
            worst_world = worst_world.max(r.water.abs());
            let thirsts: Vec<String> = sim.fauna().animals().iter().filter(|a| a.founder == Some(cubarium_voxel_fauna::Founder::Colonist)).map(|a| format!("{:.2}", k.thirst.days(a.thirst_m3))).collect();
            let jobs: Vec<String> = colony::colonists(sim.fauna())
                .iter()
                .filter_map(|(c, _)| colony::colonist(sim.fauna(), *c).map(|x| format!("{}:{}", x.1.kind.name(), x.1.phase.name())))
                .collect();
            let fetching = colony::colonists(sim.fauna()).iter().filter(|(c, _)| colony::colonist(sim.fauna(), *c).is_some_and(|x| x.1.kind == JobKind::Fetch)).count();
            out.line(&format!(
                "cistern_fill: min {:.0} built {} tank {:.5}/{:.5} m3 pours {pours} drawn {:.5} m3 poured {:.5} m3 drinks {drinks} drunk {:.5} m3 thirst(days) [{}] fetching {fetching} jobs [{}] world water {:.5} m3 evaporated {:.5} m3 colony-water residual {:.2e} out-of {:?}",
                t as f64 / f64::from(TICK_HZ) / 60.0,
                w.complete,
                w.m3,
                w.capacity_m3,
                colony::ledger(sim.fauna()).water_from_world_m3,
                colony::ledger(sim.fauna()).water_to_world_m3,
                colony::ledger(sim.fauna()).water_drunk_m3,
                thirsts.join(" "),
                jobs.join(" "),
                sim.world().view().total_water_m3(),
                sim.world().view().ledger.evaporation_out,
                r.colony_water,
                r.out_of(1e-9)
            ));
            // The pond's free water: how much, its fullest cell, the cells holding a full load,
            // and the water reserved inbound to the tank (fetches under way).
            let view = sim.world().view();
            let (mut free, mut fullest, mut loads) = (0.0f64, 0.0f64, 0u32);
            for z in 28..44u32 {
                for x in 58..74u32 {
                    for y in 1..=TOP + 1 {
                        let m3 = view.free_at(i64::from(x), y, z) * cell;
                        free += m3;
                        fullest = fullest.max(m3);
                        if m3 + 1e-12 >= k.cistern.load_m3 {
                            loads += 1;
                        }
                    }
                }
            }
            let state = colony::state(sim.fauna());
            let reserved: f64 = state.reservations.0.values().filter_map(|r| r.cistern.map(|_| r.room)).sum();
            out.line(&format!("cistern_fill: pond free {free:.5} m3 fullest cell {fullest:.6} m3 cells holding a load {loads} reserved inbound {reserved:.5} m3 ({} reservations)", state.reservations.0.len()));
        }
    }
    let w = colony::cisterns(sim.fauna(), &sim.world().view())[0];
    let drawn = colony::ledger(sim.fauna()).water_from_world_m3;
    let held = colony::holdings(sim.fauna(), sim.flora().config()).m3;
    let state = colony::state(sim.fauna());
    let in_stores: f64 = state.stores.0.iter().map(|s| s.held(colony::stock::Measure::M3)).sum();
    let loose: f64 = state.items.0.iter().map(|i| i.stock.stock.m3()).sum();
    let hands: f64 = colony::colonists(sim.fauna()).iter().filter_map(|(c, _)| colony::colonist(sim.fauna(), *c)).filter_map(|x| x.2.load.map(|h| h.stock.m3())).sum();
    out.line(&format!("cistern_fill: water elsewhere: stores {in_stores:.5} m3, loose {loose:.5} m3, in hands {hands:.5} m3"));
    if let Some(b) = state.buildings.get(id) {
        let unbuilt: Vec<String> = b.cells.iter().filter(|c| !c.built).map(|c| format!("{},{},{}", c.cell[0], c.cell[1], c.cell[2])).collect();
        let open: Vec<String> = state.designations.list.iter().filter(|d| matches!(d.kind, colony::DesignationKind::Build { blueprint } if blueprint == id)).map(|d| format!("{}:{:?}:{:?}", d.id, d.status, d.blocked)).collect();
        out.line(&format!("cistern_fill: unbuilt {} [{}] build orders [{}]", unbuilt.len(), unbuilt.join(" "), open.join(" ")));
    }
    for a in sim.fauna().animals().iter().filter(|a| a.founder == Some(cubarium_voxel_fauna::Founder::Colonist)) {
        out.line(&format!("cistern_fill: colonist {} at face {},{},{}", a.id, a.site.x, a.site.y, a.site.z));
    }
    let dead = sim.fauna().view().ledger.departed_founder(cubarium_voxel_fauna::Founder::Colonist, cubarium_voxel_fauna::Departure::Desiccation);
    let view = sim.world().view();
    let min = |t: Option<u64>| t.map_or("never".to_string(), |t| format!("{:.1}", t as f64 / f64::from(TICK_HZ) / 60.0));
    out.line(&format!(
        "cistern_fill: SUMMARY built at min {} full at min {} pours {pours} tank {:.5}/{:.5} m3 drawn {drawn:.5} m3 poured {:.5} m3 drinks {drinks} drunk {:.5} m3 colony holds {held:.5} m3 world water {water0:.5} -> {:.5} m3 (user_in {:+.5} m3, evaporated {:.5} m3, world residual {:.2e}, worst {worst_world:.2e}) worst colony-water residual {worst:.2e} most thirst {most_thirst:.2} days colonists {colonists0} -> {} dead of thirst {dead} wall {:.0} s",
        min(built_at),
        min(full_at),
        w.m3,
        w.capacity_m3,
        colony::ledger(sim.fauna()).water_to_world_m3,
        colony::ledger(sim.fauna()).water_drunk_m3,
        view.total_water_m3(),
        view.ledger.user_in - user0,
        view.ledger.evaporation_out,
        view.water_residual(),
        colony::colonists(sim.fauna()).len(),
        started.elapsed().as_secs_f64()
    ));
    if let Some(d) = &out_dir {
        std::fs::write(d.join("DONE"), "done\n")?;
    }
    Ok(())
}
