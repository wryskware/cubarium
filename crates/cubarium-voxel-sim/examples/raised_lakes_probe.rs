//! **RAISED-LAKES' probe**: lakes standing above the water table on small fixture worlds,
//! founded both ways and then run live.
//!
//! Each case is a hand-built world under a real config's climate (`config=`, the terrarium's by
//! default) at 0.125 m cells: a ring 24 m round, 4 m deep and 8 m tall with low ground at 1 m
//! under a water table at 1.25 m, and above it
//!
//! - `rock`: a 1 m rock bowl in a 5 m plateau;
//! - `soil`: the same bowl with the plateau's top three rows (its floor's too) soil;
//! - `chain`: two bowls on two terraces (upper floor 5 m, lower 3 m), each spilling through a
//!   notch in its rim: the upper over the terrace edge into the lower, the lower to the low
//!   ground;
//! - `spring`: `chain` with the world's spring (the Core's pump) in the upper bowl;
//! - `soil-declared`: `soil` with the bowl declared as a sealed raised lake;
//! - `declared`: `spring` with both bowls declared as sealed raised lakes: what a generator
//!   gets from [`cubarium_voxel::RaisedLake`];
//! - `fed`: `chain` declared, no world spring, the upper lake with a feed of its own.
//!
//! For each: `init=share` charges the world with `hydrate` as it stands (perched bowls take a
//! catchment share), `init=dry` with the bowls plugged during `hydrate` (the planned maps'
//! secondary bowls, which start dry); then the founding (`habitat::pre_roll_watched`, direct or
//! simulate), then `minutes=` live minutes of the world's water alone. Variants: `base`, `noevap`
//! (no evaporation), `lined` (the bowls' floor row bedrock: no seepage). Every minute, per bowl,
//! its water and level, and the world's stores and ledger.
//!
//! `raised_lakes_probe [config=FILE.toml] [set=KEY=VALUE ...] [seed=1] [threads=4] [minutes=30]
//! [cases=rock,soil,soil-declared,chain,spring,declared,fed] [arms=direct,simulate] [inits=share,dry]
//! [variants=base,noevap,lined]`
use cubarium_voxel::{Command, Config, Material, WaterPreroll, World};
use cubarium_voxel_sim::habitat::{self, FoundingWatch};

struct Quiet;
impl FoundingWatch for Quiet {}

const W: u32 = 192;
const H: u32 = 64;
const D: u32 = 32;
const LOW: u32 = 8;
const TABLE_M: f64 = 1.25;
/// The `fed` case's upper-lake feed, m3/s: about the terrarium stream's base flow.
const FEED: f64 = 2e-4;

/// A bowl: columns `x0..x1` × `z0..z1`, floor row (top solid) `floor`, rim row `rim`, and a
/// notch `nx0..nx1` × `14..18` at row `notch` (top solid) from the bowl's side to the drop.
#[derive(Clone, Copy)]
struct Bowl {
    name: &'static str,
    x: (u32, u32),
    z: (u32, u32),
    floor: u32,
    notch: Option<((u32, u32), u32)>,
}

impl Bowl {
    fn holds(&self, x: u32, z: u32) -> bool {
        (self.x.0..self.x.1).contains(&x) && (self.z.0..self.z.1).contains(&z)
    }
    fn in_notch(&self, x: u32, z: u32) -> Option<u32> {
        self.notch.and_then(|((a, b), row)| ((a..b).contains(&x) && (14..18).contains(&z)).then_some(row))
    }
}

struct Case {
    name: &'static str,
    /// Ground (top solid row) for column (x, z), bowls aside.
    ground: fn(u32, u32) -> u32,
    bowls: Vec<Bowl>,
    soil_rows: u32,
    spring: Option<(u32, u32, u32)>,
    declare: bool,
    /// The upper lake's own feed when declared, m3/s.
    feed: f64,
}

fn plateau(x: u32, _z: u32) -> u32 {
    if (64..160).contains(&x) { 40 } else { LOW }
}
fn terraces(x: u32, _z: u32) -> u32 {
    if (52..100).contains(&x) {
        32
    } else if (100..160).contains(&x) {
        48
    } else {
        LOW
    }
}

fn cases() -> Vec<Case> {
    let single = Bowl { name: "bowl", x: (88, 136), z: (6, 26), floor: 32, notch: None };
    let upper = Bowl { name: "upper", x: (112, 148), z: (6, 26), floor: 40, notch: Some(((100, 112), 46)) };
    let lower = Bowl { name: "lower", x: (60, 100), z: (6, 26), floor: 24, notch: Some(((52, 60), 30)) };
    let spring = Some((140, 41, 16));
    vec![
        Case { name: "rock", ground: plateau, bowls: vec![single], soil_rows: 0, spring: None, declare: false, feed: 0.0 },
        Case { name: "soil", ground: plateau, bowls: vec![single], soil_rows: 3, spring: None, declare: false, feed: 0.0 },
        Case { name: "soil-declared", ground: plateau, bowls: vec![single], soil_rows: 3, spring: None, declare: true, feed: 0.0 },
        Case { name: "chain", ground: terraces, bowls: vec![upper, lower], soil_rows: 0, spring: None, declare: false, feed: 0.0 },
        Case { name: "spring", ground: terraces, bowls: vec![upper, lower], soil_rows: 0, spring, declare: false, feed: 0.0 },
        Case { name: "declared", ground: terraces, bowls: vec![upper, lower], soil_rows: 0, spring, declare: true, feed: 0.0 },
        Case { name: "fed", ground: terraces, bowls: vec![upper, lower], soil_rows: 0, spring: None, declare: true, feed: FEED },
    ]
}

/// The top solid row of column (x, z), and whether that column is a bowl's floor.
fn top(case: &Case, x: u32, z: u32) -> (u32, Option<usize>) {
    for (k, b) in case.bowls.iter().enumerate() {
        if b.holds(x, z) {
            return (b.floor, Some(k));
        }
    }
    for b in &case.bowls {
        if let Some(row) = b.in_notch(x, z) {
            return (row, None);
        }
    }
    ((case.ground)(x, z), None)
}

fn material(case: &Case, lined: bool, plugged: bool, x: u32, y: u32, z: u32) -> Material {
    let (g, bowl) = top(case, x, z);
    let rim = (case.ground)(x, z);
    if y > g {
        // A plugged bowl is rock to its rim (hydrate's view of a dry secondary bowl).
        return if plugged && bowl.is_some() && y <= rim { Material::Rock } else { Material::Air };
    }
    if lined && bowl.is_some() && y == g {
        return Material::Bedrock;
    }
    if case.soil_rows > 0 && g > LOW && y + case.soil_rows > g {
        return Material::Soil;
    }
    Material::Rock
}

/// The bowl's cells as the world's basins see them: the basin holding the cell over its floor.
fn bowl_cells(world: &World, b: &Bowl) -> (Vec<usize>, u32) {
    let c = world.config();
    let probe = c.index(i64::from((b.x.0 + b.x.1) / 2), b.floor + 1, (b.z.0 + b.z.1) / 2);
    for basin in cubarium_voxel::hydrate::basins(world) {
        if basin.cells.contains(&probe) {
            return (basin.cells, basin.spill_y);
        }
    }
    (Vec::new(), 0)
}

fn bowl_state(world: &World, cells: &[usize]) -> (f64, f64) {
    let c = world.config();
    let v = world.view();
    let vol: f64 = cells.iter().map(|&i| v.free[i]).sum::<f64>() * c.voxel_volume();
    // The level: the highest row any cell of it is wet in, plus that row's mean fill, metres.
    let mut level = 0.0f64;
    for &i in cells {
        if v.free[i] > 1e-6 {
            let (_, y, _) = c.coords(i);
            level = level.max((f64::from(y) + v.free[i]) * c.voxel_m);
        }
    }
    (vol, level)
}

/// Water over the bowl's spill in its columns and its notch's (what is on its way out), m3.
fn over_m3(world: &World, b: &Bowl, spill: u32) -> f64 {
    let c = world.config();
    let v = world.view();
    let mut s = 0.0;
    for z in 0..D {
        for x in 0..W {
            if b.holds(x, z) || b.in_notch(x, z).is_some() {
                for y in spill..H {
                    s += v.free_at(i64::from(x), y, z);
                }
            }
        }
    }
    s * c.voxel_volume()
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let list = |key: &str, d: &str| -> Vec<String> { get(key).unwrap_or(d).split(',').map(str::to_string).collect() };
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let threads = num("threads=", 4)? as usize;
    let seed = num("seed=", 1)?;
    let minutes = num("minutes=", 30)?;
    cubarium_voxel::set_thread_override(threads);
    let file = get("config=").unwrap_or("config/desktop/terrarium.toml");
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers {
        file: Some(doc),
        genome: None,
        sets,
    })?;
    let recipe = *p.world.landform.water().ok_or("the config has no water recipe")?;
    let want_cases = list("cases=", "rock,soil,soil-declared,chain,spring,declared,fed");
    let arms = list("arms=", "direct,simulate");
    let inits = list("inits=", "share,dry");
    let variants = list("variants=", "base,noevap,lined");
    let mut cycled = p.world.clone();
    recipe.cycle_into(&mut cycled);
    let pc = &cycled;
    println!(
        "config {file}: voxel_m {} rain_m_per_s {:e} evaporation_m_per_s {:e} reentry_m3_per_s {:e} \
         reentry_from_aquifer {} core {} closed {} opening_min_s {} rock K {:e} soil K {:e}",
        pc.voxel_m,
        pc.rain_m_per_s,
        pc.evaporation_m_per_s,
        pc.reentry_m3_per_s,
        pc.reentry_from_aquifer,
        pc.core.enabled,
        pc.closed_water_budget,
        pc.climate.opening_min_s,
        pc.materials.conductivity_m_per_s(Material::Rock),
        pc.materials.conductivity_m_per_s(Material::Soil),
    );
    println!("case,init,arm,variant,minute,bowl,water_m3,level_m,spill_m,over_m3,raining,rh,evap_out_m3,rain_in_m3,aquifer_m3,pore_m3,free_m3,residual_m3");
    for case in cases().iter().filter(|c| want_cases.iter().any(|w| w == c.name)) {
        for init in &inits {
            for arm in &arms {
                for variant in &variants {
                    run(case, init, arm, variant, pc, &recipe, seed, minutes)?;
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run(
    case: &Case,
    init: &str,
    arm: &str,
    variant: &str,
    base: &Config,
    recipe: &cubarium_voxel::Water,
    seed: u64,
    minutes: u64,
) -> Result<(), String> {
    let t = std::time::Instant::now();
    let mut cfg = base.clone();
    cfg.width = W;
    cfg.height = H;
    cfg.depth = D;
    cfg.voxel_m = 0.125;
    cfg.seed = seed;
    // `hydrate` charges the table (World::empty would charge it again).
    cfg.initial_aquifer_head_m = 0.0;
    recipe.cycle_into(&mut cfg);
    cfg.founding.water_preroll = match arm {
        "direct" => WaterPreroll::Direct,
        "simulate" => WaterPreroll::Simulate,
        other => return Err(format!("arm {other}")),
    };
    if variant == "noevap" {
        cfg.evaporation_m_per_s = 0.0;
    }
    if case.spring.is_some() || case.feed > 0.0 {
        // The terrarium's stream: the pump lifts groundwater to the spring above the table.
        cfg.spring_k_m2_per_s = 0.0;
        cfg.reentry_floor_head_m = 0.5;
        // The fixture's stream at the `fed` case's feed, not the terrarium's 8 L/s.
        cfg.reentry_m3_per_s = FEED;
    }
    let lined = variant == "lined";
    // A declared lake is filled by `hydrate` on either path, so only an undeclared bowl is plugged.
    let plugged = init == "dry" && !case.declare;
    let mut world = cubarium_voxel::fixture::shaped(cfg, |x, y, z| material(case, lined, plugged, x, y, z));
    world.set_spring_cell(case.spring);
    world.set_water_every(1);
    if case.declare {
        for (k, b) in case.bowls.iter().enumerate() {
            let at = [(b.x.0 + b.x.1) / 2, b.floor + 1, (b.z.0 + b.z.1) / 2];
            let feed_m3_per_s = if k == 0 { case.feed } else { 0.0 };
            let e = world
                .declare_raised_lake(cubarium_voxel::RaisedLake { at, level_y: H, sealed: true, feed_m3_per_s })
                .map_err(|e| format!("{}: {e}", b.name))?;
            eprintln!("  declared {}: {} cells, floor {} level {} spill {:?}", b.name, e.cells.len(), e.floor_y, e.level_y, e.spill_y);
        }
    }
    let water = cubarium_voxel::Water { aquifer_head_m: TABLE_M, ..*recipe };
    let h = cubarium_voxel::hydrate::hydrate(&mut world, &water);
    if plugged {
        let c = world.config().clone();
        for z in 0..D {
            for x in 0..W {
                let (g, bowl) = top(case, x, z);
                if bowl.is_some() {
                    for y in g + 1..=(case.ground)(x, z) {
                        world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
                    }
                }
            }
        }
        let _ = c;
    }
    let bowls: Vec<(Vec<usize>, u32)> = case.bowls.iter().map(|b| bowl_cells(&world, b)).collect();
    let line = |world: &World, minute: i64| {
        let c = world.config();
        let v = world.view();
        for (b, (cells, spill)) in case.bowls.iter().zip(&bowls) {
            let (vol, level) = bowl_state(world, cells);
            println!(
                "{},{init},{arm},{variant},{minute},{},{vol:.4},{level:.3},{:.3},{:.4},{},{:.3},{:.4},{:.4},{:.3},{:.3},{:.3},{:.2e}",
                case.name,
                b.name,
                f64::from(*spill) * c.voxel_m,
                over_m3(world, b, *spill),
                v.is_raining() as u8,
                world.rh(),
                v.ledger.evaporation_out,
                v.ledger.rain_in,
                v.aquifer_m3,
                world.pore_m3(),
                v.free.iter().sum::<f64>() * c.voxel_volume(),
                v.total_residual(),
            );
        }
    };
    eprintln!(
        "{} {init} {arm} {variant}: hydrate pooled {:.3} m3 pore {:.3} aquifer {:.3} head {:.3}",
        case.name, h.pooled_m3, h.pore_m3, h.aquifer_m3, h.aquifer_head_m
    );
    line(&world, -2);
    let pre = habitat::pre_roll_watched(&mut world, true, None, &Quiet).ok_or("stopped")?;
    eprintln!("  preroll ticks {} poured {:.3} m3 at tick {}", pre.report.ticks, pre.report.poured_m3, world.tick());
    line(&world, -1);
    line(&world, 0);
    let per_min = 60 * u64::from(cubarium_voxel::TICK_HZ);
    for m in 1..=minutes {
        for _ in 0..per_min {
            world.step();
        }
        line(&world, m as i64);
    }
    eprintln!("  done in {:.1}s", t.elapsed().as_secs_f64());
    Ok(())
}
