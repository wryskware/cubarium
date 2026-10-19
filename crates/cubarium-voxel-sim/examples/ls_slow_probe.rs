//! **LS-SLOW's probe**: load a save, step it, time every tick, and read one body's place on
//! its lineage's walking graph: its footprint, whether it is on the graph
//! ([`RouteGraph::node_under`]), the graph's nodes near it with their components' size and
//! extent, and what [`RouteGraph::way_on`] and [`RouteGraph::drop_way`] return for it, timed.
//! Headless; readouts only. Writes `OUT/ticks.csv` (ms per tick by 10 s), `OUT/body.csv` (the
//! body each second: site, pose, state; with the readout, its way on and drop), `OUT/DONE`;
//! the readout on stderr. The readout builds the graph afresh (about a second on the wide
//! world), so leave it off (`diag=0`, the default: once at the start) for timings.
//!
//! `ls_slow_probe load=DIR SECONDS OUT [id=55] [diag=S] [threads=N] [water_every=N]`
//! (`diag=S`: the graph readout every S seconds as well.)
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{ComponentId, RouteGraph, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let seconds: u64 = pos.first().ok_or("SECONDS")?.parse().map_err(|e| format!("{e}"))?;
    let out = Path::new(pos.get(1).ok_or("OUT")?.as_str());
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let id: u64 = get("id=").unwrap_or("55").parse().map_err(|e| format!("{e}"))?;
    let diag: u64 = get("diag=").unwrap_or("0").parse().map_err(|e| format!("{e}"))?;
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let hz = u64::from(TICK_HZ);
    let mut times = std::fs::File::create(out.join("ticks.csv")).map_err(|e| e.to_string())?;
    writeln!(times, "t_s,ms_mean,ms_max").map_err(|e| e.to_string())?;
    let mut trace = std::fs::File::create(out.join("body.csv")).map_err(|e| e.to_string())?;
    writeln!(trace, "t_s,x,y,z,px,pz,state,on_graph,way_on,drop_land,drop_from").map_err(|e| e.to_string())?;
    read(&sim, id, true, &mut trace, 0)?;
    let mut ms: Vec<f64> = Vec::new();
    for i in 0..seconds * hz {
        let t0 = std::time::Instant::now();
        sim.step();
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        let n = i + 1;
        if n % hz == 0 {
            let t = n / hz;
            read(&sim, id, diag > 0 && t % diag == 0, &mut trace, t)?;
        }
        if n % (10 * hz) == 0 {
            let mean = ms.iter().sum::<f64>() / ms.len() as f64;
            let max = ms.iter().copied().fold(0.0, f64::max);
            writeln!(times, "{},{mean:.2},{max:.2}", n / hz).map_err(|e| e.to_string())?;
            eprintln!("t{} ms/tick {mean:.2} max {max:.2}", n / hz);
            ms.clear();
        }
    }
    std::fs::write(out.join("DONE"), "done\n").map_err(|e| e.to_string())?;
    Ok(())
}

/// Each component's node count and extent in columns (x wrapped about its first node).
fn extents(g: &RouteGraph, width: u32) -> std::collections::HashMap<ComponentId, (usize, i64, i64)> {
    let w = i64::from(width);
    let mut b: std::collections::HashMap<ComponentId, (usize, i64, i64, i64, i64, i64)> = Default::default();
    let mut first: std::collections::HashMap<ComponentId, cubarium_voxel_flora::Site> = Default::default();
    for (i, f) in g.faces.iter().enumerate() {
        let k = g.components[i];
        let o = *first.entry(k).or_insert(*f);
        let dx = (i64::from(f.x) - i64::from(o.x)).rem_euclid(w);
        let dx = if dx > w / 2 { dx - w } else { dx };
        let dz = i64::from(f.z) - i64::from(o.z);
        let e = b.entry(k).or_insert((0, 0, 0, 0, 0, 0));
        e.0 += 1;
        (e.1, e.2, e.3, e.4) = (e.1.min(dx), e.2.max(dx), e.3.min(dz), e.4.max(dz));
    }
    b.into_iter().map(|(k, e)| (k, (e.0, e.2 - e.1 + 1, e.4 - e.3 + 1))).collect()
}

fn read(sim: &Sim, id: u64, full: bool, trace: &mut std::fs::File, t: u64) -> Result<(), String> {
    let fauna = sim.fauna();
    let Some(a) = fauna.view().animal(id).copied() else {
        return Ok(());
    };
    let Some(founder) = a.founder else { return Ok(()) };
    let cfg = fauna.config();
    let phys = *cfg.founder(founder);
    if !full {
        writeln!(trace, "{t},{},{},{},{:.3},{:.3},{:?},,,,", a.site.x, a.site.y, a.site.z, a.pose.x, a.pose.z, a.state).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let wv = sim.world().view();
    let wc = sim.world().config();
    let v = wc.voxel_m;
    let t0 = std::time::Instant::now();
    let g = cfg.walking_graph(&wv, &phys);
    let build_ms = t0.elapsed().as_secs_f64() * 1e3;
    let body = phys.body_at(a.body);
    let r = body.footprint_radius();
    let own = (r / v).ceil().max(0.0) as u32;
    let (headroom, step, wade) = (body.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&body));
    let tc = cfg.teachers;
    let cols = if tc.way_on_m.is_finite() && tc.way_on_m > 0.0 { (tc.way_on_m / v).ceil() as u32 } else { 0 };
    let xz = (a.pose.x, a.pose.z);
    let t1 = std::time::Instant::now();
    let under = g.node_under(&wv, a.site, xz, r, headroom, step, wade, own);
    let under_ms = t1.elapsed().as_secs_f64() * 1e3;
    let t2 = std::time::Instant::now();
    let way = if under.is_none() { g.way_on_path(&wv, a.site, xz, r, headroom, step, wade, own, cols) } else { None };
    let way_ms = t2.elapsed().as_secs_f64() * 1e3;
    let reach = phys.drop.reach_m(&phys, &body);
    let reach_v = cubarium_voxel_fauna::step_voxels(reach, v);
    let t3 = std::time::Instant::now();
    let drop = if under.is_none() && way.is_none() {
        g.drop_way(&wv, a.site, xz, r, headroom, step, reach_v, wade, own, cols)
    } else {
        None
    };
    let drop_ms = t3.elapsed().as_secs_f64() * 1e3;
    writeln!(
        trace,
        "{t},{},{},{},{:.3},{:.3},{:?},{},{},{},{}",
        a.site.x,
        a.site.y,
        a.site.z,
        a.pose.x,
        a.pose.z,
        a.state,
        under.is_some(),
        way.map_or("-".into(), |w| format!("{}:{}:{} entry {} steps {}", w.0.x, w.0.y, w.0.z, w.1, w.2)),
        drop.map_or("-".into(), |d| format!("{}:{}:{}", d.land.x, d.land.y, d.land.z)),
        drop.map_or("-".into(), |d| format!("{}:{}:{}", d.from.x, d.from.y, d.from.z)),
    )
    .map_err(|e| e.to_string())?;
    let ext = extents(&g, wc.width);
    let side = RouteGraph::island_side(own);
    eprintln!(
        "BODY t {t} id {id} {founder:?} site {:?} pose ({:.3},{:.3}) state {:?} body {:.3} r {r:.3} m own {own} cols side {side} cols way_on cols {cols} headroom {headroom} step {step:?} wade {wade:.3} reach {reach_v}",
        a.site, a.pose.x, a.pose.z, a.state, a.body
    );
    eprintln!(
        "GRAPH nodes {} components {} build {build_ms:.0} ms; node_under {under:?} ({under_ms:.1} ms); node_near {:?}; way_on {way:?} ({way_ms:.1} ms); drop {:?} ({drop_ms:.1} ms)",
        g.faces.len(),
        ext.len(),
        g.node_near(a.site, xz, own),
        drop.map(|d| (d.land, d.from))
    );
    // The nodes within `own` columns and the step of its layer, with their components.
    let mut near: std::collections::BTreeMap<ComponentId, (usize, i64, i64, usize)> = Default::default();
    for (i, f) in g.faces.iter().enumerate() {
        let dx = {
            let d = (i64::from(f.x) - i64::from(a.site.x)).rem_euclid(i64::from(wc.width));
            d.min(i64::from(wc.width) - d)
        };
        let dz = (i64::from(f.z) - i64::from(a.site.z)).abs();
        let dy = (i64::from(f.y) - i64::from(a.site.y)).abs();
        if dx <= i64::from(cols) && dz <= i64::from(cols) && dy <= 6 {
            let k = g.components[i];
            let (n, ex, ez) = ext[&k];
            let e = near.entry(k).or_insert((n, ex, ez, 0));
            e.3 += 1;
        }
    }
    for (k, (n, ex, ez, here)) in &near {
        eprintln!(
            "  COMPONENT {k} (its lowest face) nodes {n} extent {ex}x{ez} cols, {here} within {cols} cols / 6 layers; island for side {side}: {}",
            *ex <= i64::from(side) - 1 && *ez <= i64::from(side) - 1
        );
    }
    Ok(())
}
