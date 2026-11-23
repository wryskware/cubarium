//! **VH-ISLE's probe**: bodies standing on tiny route-graph components (a node with no
//! neighbours, or two or three joined only to each other), read off a save. Headless;
//! readouts only.
//!
//! `vh_isle_probe census load=DIR` — per ground lineage, the bodies on the ground whose stand
//! node (their own face's node, else `RouteGraph::node_near` within their disc) is in a
//! walking component of 1, 2 or 3 nodes; of those, how many `node_under` reads off the graph
//! (an island), have a walking way on (`way_on`), or a jump (`drop_way`).
//!
//! `vh_isle_probe body load=DIR ids=187[,..] [map=R]` — each body's place on its live graph,
//! its way on and its jump, and (`map=R`) the support layers round it.
//!
//! `vh_isle_probe trace load=DIR SECONDS OUT ids=187 [threads=N]` — step the save, writing
//! `OUT/moves.csv` (a row each tick a traced body's site, state or steer changes) and a body
//! readout at the start (and every `every=` minutes) on stderr, then `OUT/DONE`; `census_end=1`: the census
//! and the ledger's drops and scrambles at the end. `until=X,Y,Z` stops a minute after a traced
//! body first stands on that face.
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{Animal, Fauna, Founder, MobilityMode, RouteGraph, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let mode = pos.first().ok_or("MODE: census | body | trace")?.as_str();
    let ids: Vec<u64> = get("ids=").map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    eprintln!("loaded minute {}", s.minute);
    match mode {
        "census" => {
            let (world, mut fauna) = (s.world, s.fauna);
            census(&world, &mut fauna);
        }
        "body" => {
            let (world, mut fauna) = (s.world, s.fauna);
            let r: i64 = get("map=").and_then(|v| v.parse().ok()).unwrap_or(0);
            for &id in &ids {
                readout(&world, &mut fauna, id, 0);
                if r > 0 {
                    if let Some(a) = fauna.view().animal(id).copied() {
                        map(&world, a.site, r);
                    }
                }
            }
        }
        "trace" => {
            let seconds: u64 = pos.get(1).ok_or("SECONDS")?.parse().map_err(|e| format!("{e}"))?;
            let out = Path::new(pos.get(2).ok_or("OUT")?.as_str());
            std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
            let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
            let hz = u64::from(TICK_HZ);
            let mut moves = std::fs::File::create(out.join("moves.csv")).map_err(|e| e.to_string())?;
            writeln!(moves, "tick,id,x,y,z,px,pz,state,steer,intent,hunt,wound,reserve").map_err(|e| e.to_string())?;
            let mut last: std::collections::BTreeMap<u64, String> = Default::default();
            // `until=X,Y,Z`: stop a minute after the first traced body stands on that face.
            let until: Option<Vec<u32>> = get("until=").map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect());
            let mut stop_at: Option<u64> = None;
            // `every=M`: a body readout every M minutes (0, the default: at the start only).
            let readout_min: u64 = get("every=").and_then(|v| v.parse().ok()).unwrap_or(0);
            for t in 0..=seconds * hz {
                if stop_at.is_some_and(|s| t >= s) {
                    break;
                }
                if t > 0 {
                    sim.step();
                }
                if t == 0 || (readout_min > 0 && t % (readout_min * 60 * hz) == 0) {
                    for &id in &ids {
                        let world = sim.world().clone();
                        readout(&world, sim.fauna_mut(), id, t);
                    }
                }
                let mut hit = None;
                for &id in &ids {
                    let fauna = sim.fauna();
                    let Some(a) = fauna.view().animal(id).copied() else { continue };
                    let steer = fauna.steer_of(id).map_or("-".to_string(), |s| format!("{s:?}"));
                    let menu = cubarium_voxel_fauna::intent::menu_of(a.founder.unwrap_or(Founder::Chorister));
                    let intent = menu.name(usize::from(a.intent.held));
                    let key = format!("{:?} {:?} {steer} {intent} {:?}", a.site, a.state, a.hunt.mode);
                    if last.get(&id) != Some(&key) {
                        writeln!(
                            moves,
                            "{t},{id},{},{},{},{:.3},{:.3},{:?},{steer},{intent},{:?},{:.3},{:.3}",
                            a.site.x, a.site.y, a.site.z, a.pose.x, a.pose.z, a.state, a.hunt.mode, a.wound, a.reserve
                        )
                        .map_err(|e| e.to_string())?;
                        last.insert(id, key);
                        if stop_at.is_none() && until.as_deref() == Some(&[a.site.x, a.site.y, a.site.z][..]) {
                            stop_at = Some(t + 60 * hz);
                            hit = Some(id);
                        }
                    }
                }
                if let Some(id) = hit {
                    let world = sim.world().clone();
                    readout(&world, sim.fauna_mut(), id, t);
                }
            }
            if args.iter().any(|a| a == "census_end=1") {
                let world = sim.world().clone();
                census(&world, sim.fauna_mut());
                let l = &sim.fauna().view().ledger;
                for f in Founder::ALL {
                    let k = f.index();
                    if l.drops_by_founder[k] + l.scrambles_by_founder[k] > 0 {
                        println!("ESCAPES {} drops {} scrambles {}", f.name(), l.drops_by_founder[k], l.scrambles_by_founder[k]);
                    }
                }
            }
            std::fs::write(out.join("DONE"), "done\n").map_err(|e| e.to_string())?;
        }
        "map" => {
            // `vh_isle_probe map load=DIR at=X,Y,Z map=R`: the support layers round a face.
            let v: Vec<u32> = get("at=").ok_or("at=X,Y,Z")?.split(',').filter_map(|v| v.parse().ok()).collect();
            let r: i64 = get("map=").and_then(|v| v.parse().ok()).unwrap_or(8);
            map(&s.world, cubarium_voxel_flora::Site { x: v[0], y: v[1], z: v[2] }, r);
        }
        "heights" => {
            // `vh_isle_probe heights load=DIR x=X0..X1 z=Z0..Z1`: each column's solid layers
            // as runs `lo-hi` (one row per column), for a fixture.
            let rng = |k: &str| -> Result<(i64, i64), String> {
                let t = get(k).ok_or(k.to_string())?;
                let (a, b) = t.split_once("..").ok_or("A..B")?;
                Ok((a.parse().map_err(|e| format!("{e}"))?, b.parse().map_err(|e| format!("{e}"))?))
            };
            let ((x0, x1), (z0, z1)) = (rng("x=")?, rng("z=")?);
            let wv = s.world.view();
            let h = s.world.config().height;
            for z in z0..=z1 {
                for x in x0..=x1 {
                    let mut runs = Vec::new();
                    let mut y = 0u32;
                    while y < h {
                        if wv.is_solid(x, y, z as u32) {
                            let lo = y;
                            while y < h && wv.is_solid(x, y, z as u32) {
                                y += 1;
                            }
                            runs.push(format!("{lo}-{}", y - 1));
                        } else {
                            y += 1;
                        }
                    }
                    println!("H {x} {z} {}", runs.join(" "));
                }
            }
        }
        _ => return Err(format!("unknown mode {mode}")),
    }
    Ok(())
}

/// The body's stand node on `g`: its own face's node, else the nearest within its disc.
fn stand(g: &RouteGraph, a: &Animal, own: u32) -> Option<usize> {
    g.face(a.site).or_else(|| g.node_near(a.site, (a.pose.x, a.pose.z), own))
}

fn census(world: &cubarium_voxel::World, fauna: &mut Fauna) {
    let wv = world.view();
    let v = world.config().voxel_m;
    let tc = fauna.config().teachers;
    for f in Founder::ALL {
        let bodies: Vec<Animal> = fauna
            .view()
            .animals
            .iter()
            .filter(|a| a.founder == Some(f) && a.mobility.mode == MobilityMode::Ground && a.mobility.climb.is_none())
            .copied()
            .collect();
        let phys = *fauna.config().founder(f);
        if bodies.is_empty() || phys.flight.is_some() || f == Founder::Colony {
            continue;
        }
        let g = fauna.probe_routes(&wv, f);
        let (mut tiny, mut by_len, mut island, mut way, mut jump, mut off, mut scramble) = (Vec::new(), [0usize; 4], 0, 0, 0, 0, 0);
        for a in &bodies {
            let body = phys.body_at(a.body);
            let r = body.footprint_radius();
            let own = (r / v).ceil().max(0.0) as u32;
            let (headroom, step, wade) = (body.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&body));
            let xz = (a.pose.x, a.pose.z);
            let under = g.node_under(&wv, a.site, xz, r, headroom, step, wade, own);
            if under.is_none() {
                off += 1;
            }
            let Some(i) = stand(&g, a, own) else { continue };
            let len = g.component_len(i);
            if !(1..=3).contains(&len) {
                continue;
            }
            by_len[len] += 1;
            tiny.push(a.id);
            if under.is_none() {
                island += 1;
            }
            let cols = (tc.way_on_m / v).ceil() as u32;
            if g.way_on(&wv, a.site, xz, r, headroom, step, wade, own, cols).is_some() {
                way += 1;
            }
            let reach = cubarium_voxel_fauna::step_voxels(phys.drop.reach_m(&phys, &body), v);
            if reach > step.down && g.drop_way(&wv, a.site, xz, r, headroom, step, reach, wade, own, cols).is_some() {
                jump += 1;
            } else if under.is_none() && g.scramble_way(&wv, a.site, xz, headroom, step, own).is_some() {
                scramble += 1;
            }
        }
        println!(
            "CENSUS {} ground {} off_graph(node_under none) {} tiny {} (len1 {} len2 {} len3 {}) of_tiny: island {} way_on {} drop {} scramble(no drop) {} ids {:?}",
            f.name(),
            bodies.len(),
            off,
            tiny.len(),
            by_len[1],
            by_len[2],
            by_len[3],
            island,
            way,
            jump,
            scramble,
            tiny
        );
    }
}

fn readout(world: &cubarium_voxel::World, fauna: &mut Fauna, id: u64, tick: u64) {
    let Some(a) = fauna.view().animal(id).copied() else {
        eprintln!("T {tick} id {id} gone");
        return;
    };
    let Some(founder) = a.founder else { return };
    let wv = world.view();
    let v = world.config().voxel_m;
    let phys = *fauna.config().founder(founder);
    let tc = fauna.config().teachers;
    let friction = fauna.config().life.wall_friction;
    let body = phys.body_at(a.body);
    let r = body.footprint_radius();
    let own = (r / v).ceil().max(0.0) as u32;
    let side = RouteGraph::island_side(own);
    let (headroom, step, wade) = (body.headroom_voxels(v), phys.step_limits(v), phys.wade_depth_m(&body));
    let xz = (a.pose.x, a.pose.z);
    let g = fauna.probe_routes(&wv, founder);
    let desc = |i: Option<usize>| {
        i.map_or("-".to_string(), |i| format!("{:?} len {} island {} nbrs {}", g.faces[i], g.component_len(i), g.island(i, side), g.neighbours(i).count()))
    };
    let cols = (tc.way_on_m / v).ceil() as u32;
    let reach = cubarium_voxel_fauna::step_voxels(phys.drop.reach_m(&phys, &body), v);
    let way = g.way_on_path(&wv, a.site, xz, r, headroom, step, wade, own, cols);
    let jump = g.drop_way(&wv, a.site, xz, r, headroom, step, reach, wade, own, cols);
    let scr = g.scramble_way(&wv, a.site, xz, headroom, step, own);
    eprintln!(
        "T {tick} id {id} {} site {:?} pose ({:.3},{:.3}) state {:?} hunt {:?} mob {:?} body {:.1} r {r:.3} own {own} side {side} step {step:?} reach {reach} way_on_cols {cols} reserve {:.2} wound {:.3}",
        founder.name(), a.site, a.pose.x, a.pose.z, a.state, a.hunt.mode, a.mobility.mode, a.body, a.reserve, a.wound
    );
    eprintln!(
        "  face {} | near {} | under {} | way_on {:?} | drop {:?} | scramble {:?}",
        desc(g.face(a.site)),
        desc(g.node_near(a.site, xz, own)),
        desc(g.node_under(&wv, a.site, xz, r, headroom, step, wade, own)),
        way.map(|(f, e, s)| (f, g.faces[e], g.component_len(e), s)),
        jump.map(|d| (d.from, d.land)),
        scr.map(|d| (d.land, g.face(d.land).map_or(0, |j| g.component_len(j))))
    );
    // The nearest nodes off islands, by distance from its centre, out to 5 m.
    let ring = world.config().wrap_m();
    let mut near: Vec<(f64, usize)> = g
        .nodes_around(xz, 5.0)
        .filter(|&i| !g.island(i, side))
        .map(|i| {
            let (dx, dz) = ring.delta(xz, g.centre(i));
            ((dx * dx + dz * dz).sqrt(), i)
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut by_comp: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (d, i) in near {
        if seen.insert(g.components[i]) && by_comp.len() < 4 {
            by_comp.push(format!("{:?} d {d:.2} m dy {} len {}", g.faces[i], i64::from(g.faces[i].y) - i64::from(a.site.y), g.component_len(i)));
        }
    }
    eprintln!("  nearest off-island nodes (one per component): {}", by_comp.join(" ; "));
    // The motor's first sub-step (a quarter voxel) along 16 headings from where it stands:
    // `+` taken, `.` refused; and whether its pose is clear now.
    let mut dirs = String::new();
    let mut clear_now = false;
    for k in 0..16 {
        let h = f64::from(k) * std::f64::consts::TAU / 16.0;
        let (ok, clear) = cubarium_voxel_fauna::motor_probe(&wv, a.pose.x, a.pose.z, (h.sin(), h.cos()), a.site.y, 0.25 * v, &body, wade, step);
        dirs.push(if ok { '+' } else { '.' });
        clear_now = clear;
    }
    // The motor's walk between its face and each neighbouring column's support face within
    // its step (centre to centre), each way: `in` from there to here, `out` from here there.
    let ring_w = f64::from(world.config().width) * v;
    let c = |f: cubarium_voxel_flora::Site| ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
    for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
        let (nx, nz) = (i64::from(a.site.x) + dx, i64::from(a.site.z) + dz);
        if nz < 0 || nz >= i64::from(world.config().depth) {
            continue;
        }
        let Some(ny) = wv.nearest_support(nx, nz as u32, a.site.y, step.down, step.up) else {
            eprintln!("  nbr ({dx},{dz}): no support within step");
            continue;
        };
        let n = cubarium_voxel_flora::Site { x: nx.rem_euclid(i64::from(world.config().width)) as u32, y: ny, z: nz as u32 };
        let (pn, ph) = (c(n), c(a.site));
        let pn = if (pn.0 - ph.0).abs() > ring_w / 2.0 { (pn.0 - ring_w * (pn.0 - ph.0).signum(), pn.1) } else { pn };
        let inn = cubarium_voxel_fauna::motor_walk_probe(&wv, pn, ph, ny, r, wade, headroom, step, &phys, friction);
        let out = cubarium_voxel_fauna::motor_walk_probe(&wv, ph, pn, a.site.y, r, wade, headroom, step, &phys, friction);
        let out_pose = cubarium_voxel_fauna::motor_walk_probe(&wv, xz, pn, a.site.y, r, wade, headroom, step, &phys, friction);
        eprintln!(
            "  nbr ({dx},{dz}) {n:?} node {} len {} | in {inn:?} out {out:?} out_from_pose {out_pose:?} | clear there {}",
            g.face(n).is_some(),
            g.face(n).map_or(0, |i| g.component_len(i)),
            cubarium_voxel_fauna::disc_clear_on_face(&wv, &body, n, step)
        );
    }
    eprintln!("  motor sub-steps by heading (0 = +z, clockwise to +x at 4): {dirs} pose_clear {clear_now}");
}

/// The support layers round `site`, as each column's highest support face within 12 layers
/// above it and 40 below, minus `site.y` (`##`: none); `@` marks the body's column.
fn map(world: &cubarium_voxel::World, site: cubarium_voxel_flora::Site, r: i64) {
    let wv = world.view();
    let (w, d) = (i64::from(world.config().width), i64::from(world.config().depth));
    eprint!("MAP z\\x");
    for dx in -r..=r {
        eprint!("{:>4}", (i64::from(site.x) + dx).rem_euclid(w));
    }
    eprintln!();
    for dz in -r..=r {
        let z = i64::from(site.z) + dz;
        eprint!("MAP {z:>4} ");
        for dx in -r..=r {
            let x = (i64::from(site.x) + dx).rem_euclid(w);
            if z < 0 || z >= d {
                eprint!("  ||");
                continue;
            }
            let top = (0..=52).map(|k| i64::from(site.y) + 12 - k).find(|&y| y >= 0 && wv.is_support(x, y as u32, z as u32));
            let mark = if dx == 0 && dz == 0 { "@" } else { " " };
            match top {
                Some(y) => eprint!("{mark}{:>3}", y - i64::from(site.y)),
                None => eprint!("{mark} ##"),
            }
        }
        eprintln!();
    }
}
