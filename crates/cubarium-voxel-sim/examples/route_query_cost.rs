//! **PATH-S6/S7's check and cost probe** (`design/pathfinding-plan-2026-10-18.md` §9 "S6",
//! "S7"): on a generated world, per probed lineage (the lanternjaw, the Veilhound), random
//! probes of the route queries the heuristics make, each answered the new way and the way
//! before PATH-S6/S7 (the oracles), compared, and timed:
//! - `field`: bounded route distances ([`cubarium_voxel_fauna::RouteGraph::distances`] against
//!   [`cubarium_voxel_fauna::RouteGraph::distances_oracle`]) out to the lineage's reach (the lanternjaw's patrol
//!   reach, the Veilhound's chase reach), and every tenth probe over the whole graph;
//! - `path`: the bounded A* route to a random node and to one near the start
//!   ([`cubarium_voxel_fauna::RouteGraph::path`] against [`cubarium_voxel_fauna::RouteGraph::path_oracle`]);
//! - `reaches`: whether a node near the start lies within reach ([`cubarium_voxel_fauna::RouteGraph::reaches`]
//!   against the oracle's field);
//! - `ambush` (lanternjaw): `flower_ambush`'s query — the start's field and the field's
//!   nearest node to a flower within `flower_ambush_m` — against the field scanned whole;
//! - `choose` (Veilhound): pack `choose`'s query — three candidates' strike nodes, the first
//!   within reach — by component, A* and then field, against the oracle's field;
//! - `den` / `litter` (Veilhound): `renew_dens`' faces of a component within `den_search_m`
//!   of an anchor and `litter_den`'s nodes within `den_radius_m` of three pups, read off the
//!   columns about them ([`cubarium_voxel_fauna::RouteGraph::nodes_around`]) against the scan of every face;
//! - `around`: the nodes whose centre lies within a random radius of a random point (seam
//!   and depth edges included), by the columns against the scan.
//!
//! Any difference panics (loud: the process exits non-zero). Per lineage and query it prints
//! the probes, the mean milliseconds the old and the new way, and the ratio.
//!
//! `route_query_cost [config=FILE.toml] [set=world.width=512 ...] [seed=1] [settle=10] [threads=8] [probes=200]`
use cubarium_voxel::World;
use cubarium_voxel_fauna::Founder;
use std::time::Instant;

/// SplitMix64: the probes' deterministic draws.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Per query: probes, old seconds, new seconds.
#[derive(Default, Clone, Copy)]
struct Tally {
    n: u64,
    old: f64,
    new: f64,
}

fn timed<R>(f: impl FnOnce() -> R) -> (R, f64) {
    let t = Instant::now();
    let r = f();
    (r, t.elapsed().as_secs_f64())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let file = get("config=").unwrap_or("config/desktop/terrarium.toml");
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers { file: Some(doc), genome: None, sets })?;
    let (mut config, fauna) = (p.world, p.fauna);
    config.seed = num("seed=", 1)?;
    let threads = num("threads=", 8)? as usize;
    let probes = num("probes=", 200)? as usize;
    let t0 = Instant::now();
    let mut world = World::new(config);
    for _ in 0..num("settle=", 10)? {
        world.step_with(threads);
    }
    let c = world.config().clone();
    println!("== {file} seed {}: world {}x{}x{} (W x H x D), built and settled in {:.1} s", c.seed, c.width, c.height, c.depth, t0.elapsed().as_secs_f64());
    let view = world.view();
    let v = c.voxel_m;
    let ring = f64::from(c.width) * v;
    let mut draw = Draw(c.seed ^ 0x5eed);

    for (f, label) in [(Founder::Lanternjaw, "lanternjaw"), (Founder::Chorister, "veilhound")] {
        let phys = fauna.founder(f);
        let (g, build_s) = timed(|| fauna.walking_graph(&view, phys));
        let nodes: Vec<usize> = g.nodes().collect();
        if nodes.is_empty() {
            println!("{label}: no nodes");
            continue;
        }
        let cruise = fauna.manifest(f).cruise_m_per_s;
        let steps = |m: f64| if m.is_finite() && m > 0.0 { (m / v).floor().min(f64::from(u32::MAX)) as u32 } else { 0 };
        let reach = match phys.pack {
            Some(t) => steps(cruise * t.chase_give_up_s * t.route_reach_fraction),
            None => steps(cruise * fauna.hunt.patrol_give_up_s),
        };
        println!("{label}: {} nodes, built in {:.0} ms; reach {reach} steps", nodes.len(), build_s * 1e3);
        let names = ["field", "field_whole", "path", "path_near", "reaches", "ambush", "choose", "den", "litter", "around"];
        let mut tally = [Tally::default(); 10];
        let mut sizes = (0usize, 0usize);
        let near_node = |draw: &mut Draw, from: usize, cols: u32| -> usize {
            let s = g.faces[from];
            let near: Vec<usize> = g.nodes_in_square(i64::from(s.x), i64::from(s.z), cols).collect();
            near[draw.below(near.len())]
        };
        let dist_to = |x: f64, z: f64, j: usize| {
            let (cx, cz) = g.centre(j);
            let mut dx = (cx - x).rem_euclid(ring);
            if dx > 0.5 * ring {
                dx -= ring;
            }
            dx.hypot(cz - z)
        };
        for p in 0..probes {
            let from = nodes[draw.below(nodes.len())];
            let (fx, fz) = g.centre(from);

            // field
            let (old, to) = timed(|| g.distances_oracle(from, reach));
            let (new, tn) = timed(|| g.distances(from, reach));
            assert!(old == new, "{label} probe {p}: the field from {from} out to {reach} differs ({} against {} nodes)", new.len(), old.len());
            tally[0] = Tally { n: tally[0].n + 1, old: tally[0].old + to, new: tally[0].new + tn };
            sizes.0 += old.len();
            if p % 10 == 0 {
                let (old, to) = timed(|| g.distances_oracle(from, u32::MAX));
                let (new, tn) = timed(|| g.distances(from, u32::MAX));
                assert!(old == new, "{label} probe {p}: the whole field from {from} differs");
                tally[1] = Tally { n: tally[1].n + 1, old: tally[1].old + to, new: tally[1].new + tn };
                sizes.1 += old.len();
            }

            // path, to anywhere and near
            for (k, goal) in [(2usize, nodes[draw.below(nodes.len())]), (3, near_node(&mut draw, from, reach / 2))] {
                let (old, to) = timed(|| g.path_oracle(from, goal, reach));
                let (new, tn) = timed(|| g.path(from, goal, reach));
                assert!(old == new, "{label} probe {p}: the route from {from} to {goal} within {reach} differs");
                tally[k] = Tally { n: tally[k].n + 1, old: tally[k].old + to, new: tally[k].new + tn };
            }

            // reaches
            let goal = near_node(&mut draw, from, reach);
            let (old, to) = timed(|| g.distances_oracle(from, reach).contains_key(&goal));
            let (new, tn) = timed(|| g.reaches(from, goal, reach));
            assert_eq!(old, new, "{label} probe {p}: whether {goal} lies within {reach} of {from}");
            tally[4] = Tally { n: tally[4].n + 1, old: tally[4].old + to, new: tally[4].new + tn };

            if phys.pack.is_none() {
                // ambush: a flower within the cue scan of the hunter.
                let radius = phys.flower_ambush_m.max(0.25);
                let (a, r) = (draw.unit() * std::f64::consts::TAU, draw.unit() * fauna.hunt.cue_scan_m);
                let (bx, bz) = ((fx + r * a.sin()).rem_euclid(ring), (fz + r * a.cos()).clamp(0.0, f64::from(c.depth) * v));
                let key = |fd: Option<&u32>, j: usize| {
                    let d = dist_to(bx, bz, j);
                    let &fd = fd?;
                    (d <= radius).then_some((d, fd, g.node_key(j), j))
                };
                let best = |a: &(f64, u32, u64, usize), b: &(f64, u32, u64, usize)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2));
                let (old, to) = timed(|| {
                    let field = g.distances_oracle(from, reach);
                    field.keys().filter_map(|&j| key(field.get(&j), j)).min_by(best).map(|x| x.3)
                });
                let (new, tn) = timed(|| {
                    let field = g.distances(from, reach);
                    g.nodes_around((bx, bz), radius).filter_map(|j| key(field.get(&j), j)).min_by(best).map(|x| x.3)
                });
                assert_eq!(old, new, "{label} probe {p}: the ambush node for a flower at ({bx:.2}, {bz:.2})");
                tally[5] = Tally { n: tally[5].n + 1, old: tally[5].old + to, new: tally[5].new + tn };
            }

            if let Some(t) = phys.pack {
                // choose: three candidates' strike nodes, near and far.
                let cands = [near_node(&mut draw, from, reach), near_node(&mut draw, from, 2 * reach), nodes[draw.below(nodes.len())]];
                let (old, to) = timed(|| {
                    let field = g.distances_oracle(from, reach);
                    cands.iter().position(|j| field.contains_key(j))
                });
                let (new, tn) = timed(|| {
                    let mut field = None;
                    let mut asked = false;
                    cands.iter().position(|&j| {
                        if g.components[j] != g.components[from] {
                            false
                        } else if !asked {
                            asked = true;
                            g.reaches(from, j, reach)
                        } else {
                            field.get_or_insert_with(|| g.distances(from, reach)).contains_key(&j)
                        }
                    })
                });
                assert_eq!(old, new, "{label} probe {p}: the candidate chosen");
                tally[6] = Tally { n: tally[6].n + 1, old: tally[6].old + to, new: tally[6].new + tn };

                // den: the faces of the start's component within den_search_m of the anchor.
                let (ax, az) = ((fx + (draw.unit() - 0.5) * v).rem_euclid(ring), fz + (draw.unit() - 0.5) * v);
                let k = g.components[from];
                // As `renew_dens` filters: the component, the den's water, then the distance.
                let limit = t.den_flood_wade_fraction.max(0.0) * phys.wade_depth_m(&phys.adult_body());
                let pick = |it: &mut dyn Iterator<Item = usize>| {
                    it.filter(|&i| g.components[i] == k)
                        .map(|i| g.faces[i])
                        .filter(|s| view.water_depth_m(i64::from(s.x), s.y, s.z) <= limit)
                        .map(|s| (dist_to(ax, az, g.face(s).expect("a node")), s))
                        .filter(|(d, _)| *d <= t.den_search_m)
                        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                        .map(|x| x.1)
                };
                let (old, to) = timed(|| pick(&mut (0..g.faces.len())));
                let (new, tn) = timed(|| pick(&mut g.nodes_around((ax, az), t.den_search_m)));
                assert_eq!(old, new, "{label} probe {p}: the den face about ({ax:.2}, {az:.2})");
                tally[7] = Tally { n: tally[7].n + 1, old: tally[7].old + to, new: tally[7].new + tn };

                // litter: the nodes within den_radius_m of three pups about the start.
                let pups: Vec<(f64, f64)> = (0..3).map(|_| ((fx + (draw.unit() - 0.5) * 8.0).rem_euclid(ring), fz + (draw.unit() - 0.5) * 8.0)).collect();
                let near = |j: usize| pups.iter().map(|&(x, z)| dist_to(x, z, j)).fold(f64::INFINITY, f64::min) <= t.den_radius_m;
                let (mut old, to) = timed(|| g.nodes().filter(|&j| near(j)).collect::<Vec<_>>());
                let (new, tn) = timed(|| {
                    let mut all: Vec<usize> = pups.iter().flat_map(|&q| g.nodes_around(q, t.den_radius_m)).collect();
                    all.sort_unstable();
                    all.dedup();
                    all.retain(|&j| near(j));
                    all
                });
                old.sort_unstable();
                assert_eq!(old, new, "{label} probe {p}: the litter's candidate nodes");
                tally[8] = Tally { n: tally[8].n + 1, old: tally[8].old + to, new: tally[8].new + tn };
            }

            // around: a random point (every fourth on the seam or a depth edge) and radius.
            let x = match p % 4 {
                0 => draw.unit() * v,
                1 => ring - draw.unit() * v,
                _ => draw.unit() * ring,
            };
            let z = match p % 8 {
                2 => draw.unit() * v,
                3 => f64::from(c.depth) * v - draw.unit() * v,
                _ => draw.unit() * f64::from(c.depth) * v,
            };
            let r = draw.unit() * 12.0;
            let (mut old, to) = timed(|| g.nodes().filter(|&j| dist_to(x, z, j) <= r).collect::<Vec<_>>());
            let (mut new, tn) = timed(|| g.nodes_around((x, z), r).filter(|&j| dist_to(x, z, j) <= r).collect::<Vec<_>>());
            old.sort_unstable();
            new.sort_unstable();
            assert_eq!(old, new, "{label} probe {p}: the nodes within {r:.2} m of ({x:.2}, {z:.2})");
            tally[9] = Tally { n: tally[9].n + 1, old: tally[9].old + to, new: tally[9].new + tn };
        }
        println!(
            "{label}: mean field {:.0} nodes (bounded), {:.0} (whole); all answers equal",
            sizes.0 as f64 / probes.max(1) as f64,
            sizes.1 as f64 / tally[1].n.max(1) as f64
        );
        println!("lineage,query,probes,old_ms,new_ms,old_over_new");
        for (name, t) in names.iter().zip(tally) {
            if t.n == 0 {
                continue;
            }
            let (o, n) = (t.old / t.n as f64 * 1e3, t.new / t.n as f64 * 1e3);
            println!("{label},{name},{},{o:.4},{n:.4},{:.1}", t.n, if n > 0.0 { o / n } else { f64::NAN });
        }
    }
    Ok(())
}
