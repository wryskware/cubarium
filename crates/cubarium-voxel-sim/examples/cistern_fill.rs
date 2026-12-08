//! **CISTERN's headless run**: a landing party builds a cistern and fills it by fetching water from
//! a pond, and (CISTERN-2) drinks, the tank's water world water. CISTERN-3: the cistern is a lined
//! pit under a kerb and a lid with a draw hatch; the party digs the pit (its dug rock and spoil go
//! to the store and a dirt pile), lines it, kerbs and covers it, then fills it. `dry=1` (CISTERN-3)
//! drains the pond the tick the pit is full, so from then the pit is the party's only water: the dry
//! spell. Measurement, never gameplay.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --example cistern_fill -- [minutes=60] [evap=3e-5] [depth=N] [inner_x=N] [inner_z=N] [closed=1] [season=wet|dry] [full=1] [dry=1] [pond_depth=2] [out=DIR]
//! ```
//!
//! CISTERN-4, the evaporation measurement: `closed=1` runs the world's own evaporation (the
//! closed water budget: the air's humidity and warmth scale `evap` down or up,
//! `weather::evaporation_scale`, and its rain falls) in place of the open budget's fixed rate;
//! `season=dry` holds the climate in a dry season from the start (`wet`, the default: none).
//! `full=1` builds the tank and fills it at the start, with no fetching and no thirst, so the
//! tank's water changes only by the sky (evaporation out, rain in) and its stone.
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
//! `pond_depth=N` digs the pond N cells deep (default 2), so a big tank has water enough to fill
//! (CISTERN-5). CISTERN-3: every tick the run measures how far below the ground any colonist
//! stands in the cistern's footprint (in its pit; nobody may be trapped, deeper than its step up)
//! and the summary reports the deepest.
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
/// The floor face's row: rock below `ROCK`, soil up to `TOP` (CISTERN-3: deep enough for the pit).
const ROCK: u32 = 4;
const TOP: u32 = 8;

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
    let (mut closed, mut dry, mut full) = (false, false, false);
    let mut pond_depth = 2u32;
    let mut dry_spell = false;
    for a in std::env::args().skip(1) {
        match a.split_once('=') {
            Some(("minutes", v)) => minutes = v.parse()?,
            Some(("evap", v)) => evap = v.parse()?,
            Some(("depth", v)) => depth = Some(v.parse()?),
            Some(("inner_x", v)) => inner_x = Some(v.parse()?),
            Some(("inner_z", v)) => inner_z = Some(v.parse()?),
            Some(("out", v)) => out_dir = Some(v.into()),
            Some(("closed", v)) => closed = v == "1",
            Some(("season", v)) => dry = match v {
                "dry" => true,
                "wet" => false,
                _ => anyhow::bail!("season is wet or dry, not {v}"),
            },
            Some(("full", v)) => full = v == "1",
            Some(("pond_depth", v)) => pond_depth = v.parse()?,
            Some(("dry", v)) => dry_spell = v == "1",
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

    let mut vc = VoxelConfig { width: W, height: H, depth: D, voxel_m: V, evaporation_m_per_s: evap, rain_m_per_s: 0.0, closed_water_budget: closed, ..VoxelConfig::default() };
    if dry {
        let c = &mut vc.climate;
        c.dry_season = true;
        c.dry_season_phase_days = 0.0;
        c.dry_season_len_days = 1e6;
        c.dry_season_len_max_days = 1e6;
        c.dry_season_every_days = 2e6;
    }
    let mut world = World::empty(vc);
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                let material = if y <= ROCK { Material::Rock } else { Material::Soil };
                world.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
            }
        }
    }
    // The pond: 12 x 12 columns, its top `pond_depth` soil cells dug out and filled.
    anyhow::ensure!((1..=TOP - ROCK).contains(&pond_depth), "pond_depth is 1 to {}", TOP - ROCK);
    let cell = V * V * V;
    let mut pond = 0.0;
    for z in 30..42 {
        for x in 60..72 {
            for y in TOP + 1 - pond_depth..=TOP {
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
    if full {
        config.settlement.cistern.load_m3 = 0.0;
        config.settlement.thirst.on = false;
    }
    let k = config.settlement;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 4, overlap: true, water_every: 1 }, None);
    let floor = f64::from(TOP + 1) * V;
    let (_, party) = sim.land([30.0 * V, floor, 24.0 * V], None).map_err(anyhow::Error::msg)?;
    let origin = [36, TOP, 26];
    let bp = blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin, &sim.world().view());
    let wall_cells = bp.cells.len();
    let dug_cells = bp.dig.len();
    let id = if full {
        for c in &bp.dig {
            sim.world_mut().apply(Command::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
        }
        for c in &bp.cells {
            sim.world_mut().apply(Command::SetMaterial { x: i64::from(c.cell[0]), y: c.cell[1], z: c.cell[2], material: c.material });
        }
        let id = colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, origin, Vec::new(), 0.0).map_err(anyhow::Error::msg)?;
        for c in blueprints::cistern_inside(&k, origin, &sim.world().config()) {
            sim.world_mut().apply(Command::AddWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: cell });
        }
        id
    } else {
        let id = blueprints::place(sim.fauna_mut(), bp).map_err(anyhow::Error::msg)?;
        blueprints::grant_supply(sim.fauna_mut(), id).map_err(anyhow::Error::msg)?;
        id
    };
    let need_day = colony::water_need_m3_per_day(sim.fauna().config(), party);
    let day_s = sim.world().config().day.day_s();
    // CISTERN-3: the lid covers all but the hatch: one cell of open water.
    let inner = V * V;
    out.line(&format!(
        "cistern_fill: world {W}x{H}x{D} at {V} m, day {day_s} s, pond {pond:.4} m3, party {party}, cistern {wall_cells} cells (liner, kerb, lid) and {dug_cells} to dig, capacity {:.5} m3 ({:.1} jugs), load {} m3, fill {} s, drink {} m3/colonist-day (party {need_day:.5} m3/day), thirst drink/weak/lethal {}/{}/{} days, evaporation {evap} m/s: the hatch's open water {:.4} m2 loses {:.5} m3/day",
        blueprints::cistern_capacity_m3(&k, V),
        blueprints::cistern_capacity_m3(&k, V) / k.cistern.load_m3.max(1e-12),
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
    // From the first day's end: (the first reading's (s, tank m3), the last's, the scales' sum,
    // their count).
    let mut sky: (Option<(f64, f64)>, Option<(f64, f64)>, f64, u32) = (None, None, 0.0, 0);
    // CISTERN-3: how far below the ground a colonist stands in the cistern's footprint (its pit),
    // metres; the deepest at any tick, and the ticks some colonist was in it.
    let pit_depth = |a: &cubarium_voxel_fauna::Animal| {
        let (x0, z0) = (f64::from(origin[0]) * V, f64::from(origin[2]) * V);
        let (x1, z1) = (x0 + f64::from(k.cistern.inner_x + 2) * V, z0 + f64::from(k.cistern.inner_z + 2) * V);
        let over = a.pose.x > x0 && a.pose.x < x1 && a.pose.z > z0 && a.pose.z < z1;
        if over { (floor - a.pose.y_m).max(0.0) } else { 0.0 }
    };
    let (mut deepest, mut in_pit_ticks) = (0.0f64, 0u64);
    // The dry spell: (its first tick, the pit then, the drinks then), and when the pit ran dry.
    let mut dry_from: Option<(u64, f64, u32)> = None;
    let mut ran_dry: Option<u64> = None;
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
        let depth_now = sim.fauna().animals().iter().filter(|a| a.founder == Some(cubarium_voxel_fauna::Founder::Colonist)).map(pit_depth).fold(0.0f64, f64::max);
        deepest = deepest.max(depth_now);
        in_pit_ticks += u64::from(depth_now > 1e-6);
        if colony::ledger(sim.fauna()).water_to_world_m3 > last_m3 + 1e-15 {
            pours += 1;
        }
        last_m3 = colony::ledger(sim.fauna()).water_to_world_m3;
        if full_at.is_none() && w.complete && w.capacity_m3 - w.m3 < k.cistern.load_m3 {
            full_at = Some(t);
        }
        // CISTERN-3: the dry spell: the pond drained once the pit is full, the pit the only water.
        if dry_spell && dry_from.is_none() && full_at.is_some() {
            for z in 30..42 {
                for x in 60..72 {
                    for y in TOP + 1 - pond_depth..=TOP {
                        sim.world_mut().apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: cell });
                    }
                }
            }
            dry_from = Some((t, w.m3, drinks));
            out.line(&format!("cistern_fill: DRY SPELL from min {:.1}: the pond drained, the pit holds {:.5} m3", t as f64 / f64::from(TICK_HZ) / 60.0, w.m3));
        }
        if dry_from.is_some() && ran_dry.is_none() && w.m3 < 1e-6 {
            ran_dry = Some(t);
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
            // The sky: the air's humidity and warmth, the evaporation scale they give (1 under
            // the open budget), the rain.
            let wx = view.weather;
            let scale = if closed { cubarium_voxel::weather::evaporation_scale(&view.config.climate, f64::from(wx.rh), f64::from(wx.temperature_c)) } else { 1.0 };
            out.line(&format!("cistern_fill: sky rh {:.3} temp {:.1} C evaporation scale {scale:.3} rain {:?} {:.2e} m/s dry season {}", wx.rh, wx.temperature_c, wx.mode, wx.rain_m_per_s, sim.world().in_dry_season()));
            if t as f64 / f64::from(TICK_HZ) >= day_s {
                let at = (t as f64 / f64::from(TICK_HZ), w.m3);
                sky.0.get_or_insert(at);
                sky.1 = Some(at);
                sky.2 += scale;
                sky.3 += 1;
            }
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
        "cistern_fill: SUMMARY built at min {} full at min {} pours {pours} tank {:.5}/{:.5} m3 drawn {drawn:.5} m3 poured {:.5} m3 drinks {drinks} drunk {:.5} m3 colony holds {held:.5} m3 world water {water0:.5} -> {:.5} m3 (user_in {:+.5} m3, evaporated {:.5} m3, world residual {:.2e}, worst {worst_world:.2e}) worst colony-water residual {worst:.2e} most thirst {most_thirst:.2} days colonists {colonists0} -> {} dead of thirst {dead} deepest in the pit {deepest:.3} m ({in_pit_ticks} ticks with a colonist in it) jugs poured {pours} wall {:.0} s",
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
    if let Some((t0, m0, d0)) = dry_from {
        let end = ran_dry.unwrap_or(ticks);
        let days = (end - t0) as f64 / f64::from(TICK_HZ) / day_s;
        out.line(&format!(
            "cistern_fill: DRY SPELL SUMMARY from min {:.1}: pit {m0:.5} -> {:.5} m3 over {days:.2} days ({}), drinks from then {}, the party's need {:.3} l a day, the hatch's evaporation {:.3} l a day at {evap} m/s",
            t0 as f64 / f64::from(TICK_HZ) / 60.0,
            w.m3,
            if ran_dry.is_some() { "ran dry" } else { "still holding at the end" },
            drinks - d0,
            need_day * 1000.0,
            evap * inner * day_s * 1000.0,
        ));
    }
    if let (Some(a), Some(b)) = (sky.0, sky.1)
        && b.0 > a.0
    {
        let days = (b.0 - a.0) / day_s;
        let mean = sky.2 / f64::from(sky.3.max(1));
        out.line(&format!(
            "cistern_fill: SKY over {days:.2} days from the first day's end: tank {:.5} -> {:.5} m3, {:+.3} l a day (net of rain and drinking); mean evaporation scale {mean:.3}: the hatch's open water {inner:.4} m2 at {evap} m/s x {mean:.3} loses {:.3} l a day; the party needs {:.3} l a day",
            a.1,
            b.1,
            (b.1 - a.1) / days * 1000.0,
            evap * mean * inner * day_s * 1000.0,
            need_day * 1000.0,
        ));
    }
    if let Some(d) = &out_dir {
        std::fs::write(d.join("DONE"), "done\n")?;
    }
    Ok(())
}
