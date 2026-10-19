//! **LS-MESA's probe**: found a world (or load a save), save the founding, and trace one
//! body from its first tick: its site on the founding's graph and on the walking graph
//! (on a node, its component's size, whether that is an island, [`RouteGraph::node_under`]),
//! then every tick its site, pose and state change. Headless; readouts only.
//!
//! `ls_mesa_probe params=FILE|load=DIR SECONDS OUT [seed=1] [id=55] [threads=N]`
//! - `params=FILE`: found seed `seed` on that resolved parameter set (a run's `params.toml`)
//!   as the census founds a config arm, and save the founded layers to `OUT/m0`.
//! - Writes `OUT/moves.csv` (a row each tick the body's site or state changes), `OUT/DONE`;
//!   the graph readouts on stderr (at the start and each simulated minute).
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{RouteGraph, TICK_HZ};
use cubarium_voxel_sim::params::{Layers, Params};
use cubarium_voxel_sim::{LayerConfig, Seeds, Sim, SimConfig};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let seconds: u64 = pos.first().ok_or("SECONDS")?.parse().map_err(|e| format!("{e}"))?;
    let out = Path::new(pos.get(1).ok_or("OUT")?.as_str());
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let id: u64 = get("id=").unwrap_or("55").parse().map_err(|e| format!("{e}"))?;
    let (world, flora, fauna) = if let Some(dir) = get("load=") {
        let s = cubarium_voxel_sim::saved::load(Path::new(dir), &[])?;
        (s.world, s.flora, s.fauna)
    } else {
        let file = get("params=").ok_or("params= or load= required")?;
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
        let p = Params::resolve(&Layers { file: Some(doc), genome: None, sets: vec![] })?;
        let seed: u64 = get("seed=").unwrap_or("1").parse().map_err(|e| format!("{e}"))?;
        let f = cubarium_voxel_sim::found::found_with_water_every(
            &p.world,
            &LayerConfig::new(&p, p.world.voxel_m),
            p.fauna.founder_counts(),
            Seeds::from(seed),
            false,
            SimConfig::experiment().water_every,
        );
        eprintln!("founded seed {} accepted {} founders {:?}", f.seed, f.accepted, f.seeded.founders);
        let mut fauna = f.fauna;
        cubarium_voxel_sim::saved::restore(&mut fauna, &[])?;
        cubarium_voxel_sim::saved::save(&out.join("m0"), &f.world, &f.flora, &fauna, 0)?;
        (f.world, f.flora, fauna)
    };
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
    if let Some(&b) = sim.fauna().view().animal(id) {
        let same: Vec<u64> = sim.fauna().view().animals.iter().filter(|a| a.founder == b.founder).map(|a| a.id).collect();
        eprintln!("{:?} bodies: {same:?}", b.founder);
    }
    let hz = u64::from(TICK_HZ);
    let mut moves = std::fs::File::create(out.join("moves.csv")).map_err(|e| e.to_string())?;
    writeln!(moves, "tick,x,y,z,px,pz,state,walk_node,walk_comp,walk_comp_len,walk_island").map_err(|e| e.to_string())?;
    if let Some(m) = get("map=") {
        map(&sim, m)?;
    }
    let mut g = readout(&sim, id, 0);
    let mut last = None;
    for t in 0..=seconds * hz {
        if t > 0 {
            sim.step();
            if t % (60 * hz) == 0 {
                g = readout(&sim, id, t);
            }
        }
        let fauna = sim.fauna();
        let Some(a) = fauna.view().animal(id).copied() else { break };
        let key = (a.site, format!("{:?}", a.state));
        if last.as_ref() != Some(&key) {
            let (node, comp, len, island) = match g.as_ref().and_then(|(g, side)| g.face(a.site).map(|i| (g, side, i))) {
                Some((g, side, i)) => (true, g.components[i].to_string(), g.component_len(i), g.island(i, *side)),
                None => (false, "-".to_string(), 0, false),
            };
            writeln!(
                moves,
                "{t},{},{},{},{:.3},{:.3},{:?},{node},{comp},{len},{island}",
                a.site.x, a.site.y, a.site.z, a.pose.x, a.pose.z, a.state
            )
            .map_err(|e| e.to_string())?;
            last = Some(key);
        }
    }
    std::fs::write(out.join("DONE"), "done\n").map_err(|e| e.to_string())?;
    Ok(())
}

/// The body's place on the founding's graph and on the walking graph; the walking graph
/// and its island side back, for the per-tick rows.
fn readout(sim: &Sim, id: u64, tick: u64) -> Option<(RouteGraph, u32)> {
    let fauna = sim.fauna();
    let a = fauna.view().animal(id).copied()?;
    let founder = a.founder?;
    let cfg = fauna.config();
    let phys = *cfg.founder(founder);
    let wv = sim.world().view();
    let v = sim.world().config().voxel_m;
    let body = phys.body_at(a.body);
    let r = body.footprint_radius();
    let own = (r / v).ceil().max(0.0) as u32;
    let side = RouteGraph::island_side(own);
    let (headroom, step, wade) = (body.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&body));
    let xz = (a.pose.x, a.pose.z);
    eprintln!(
        "T {tick} id {id} {founder:?} site {:?} pose ({:.3},{:.3}) state {:?} body {:.1} r {r:.3} own {own} side {side} step {step:?}",
        a.site, a.pose.x, a.pose.z, a.state, a.body
    );
    let founding = RouteGraph::for_founder(&wv, &phys, cfg.founding.clearance_margin_m);
    let walking = cfg.walking_graph(&wv, &phys);
    let bare = RouteGraph::for_walking(&wv, &phys, 0.0, 0.0);
    for (name, g) in [("founding", &founding), ("walking", &walking), ("bare", &bare)] {
        let face = g.face(a.site);
        let under = g.node_under(&wv, a.site, xz, r, headroom, step, wade, own);
        let near = g.node_near(a.site, xz, own);
        let desc = |i: Option<usize>| {
            i.map_or("-".to_string(), |i| {
                format!("{:?} comp {} len {} island {}", g.faces[i], g.components[i], g.component_len(i), g.island(i, side))
            })
        };
        eprintln!("  {name}: nodes {} face {} | under {} | near {}", g.faces.len(), desc(face), desc(under), desc(near));
    }
    Some((walking, side))
}

/// `map=X0:X1:Z0:Z1:Y`: each column's highest support face at or under layer `Y + 12`, as
/// its layer minus `Y` (rows z, columns x; `##` none within 40 layers).
fn map(sim: &Sim, m: &str) -> Result<(), String> {
    let v: Vec<i64> = m.split(':').map(|s| s.parse().map_err(|e| format!("map=: {e}"))).collect::<Result<_, _>>()?;
    let [x0, x1, z0, z1, y0] = v[..] else { return Err("map=X0:X1:Z0:Z1:Y".into()) };
    let wv = sim.world().view();
    eprint!("MAP z\\x");
    for x in x0..=x1 {
        eprint!("{:>4}", x);
    }
    eprintln!();
    for z in z0..=z1 {
        eprint!("MAP {z:>4} ");
        for x in x0..=x1 {
            let top = (0..=52).map(|d| y0 + 12 - d).find(|&y| y >= 0 && wv.is_support(x, y as u32, z as u32));
            match top {
                Some(y) => eprint!("{:>4}", y - y0),
                None => eprint!("  ##"),
            }
        }
        eprintln!();
    }
    Ok(())
}
