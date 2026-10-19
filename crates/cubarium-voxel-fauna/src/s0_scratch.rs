//! **PATH-S0 scratch equality harness (temporary; the S0 test pass may replace it).**
//!
//! Re-implements the pre-S0 index-based rules (component ids as node indices, x extents
//! unwrapped along the DFS, ties by node index) and checks, on seeded fixture worlds and
//! every lineage's walking and founding graphs plus derived (water-masked) graphs, that the
//! canonical rules answer identically over random probes; and that a build from a permuted
//! node order gives the identical canonical graph. Prints counts.

use rustc_hash::FxHashMap;

use super::*;
use crate::{Activity, FaunaConfig, Founder};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

fn set(world: &mut World, x: u32, y: u32, z: u32, material: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material });
}

/// Rolling ground, raised shelves, a pond basin, walls, ledges and isolated mesas: narrow and
/// ring-spanning components, steps, climbs and water.
fn world(seed: u64, w: u32, d: u32) -> World {
    let h = 40;
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66);
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: 0.125, seed, ..VoxelConfig::default() });
    let mut top = vec![3u32; (w * d) as usize];
    for t in top.iter_mut() {
        *t = 3 + u32::from(rng.below(4) == 0);
    }
    for _ in 0..4 {
        let (sx, sz, rise) = (rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32, 1 + rng.below(8) as u32);
        let (sw, sd) = (3 + rng.below(14) as u32, 3 + rng.below(10) as u32);
        for z in sz..(sz + sd).min(d) {
            for x in sx..sx + sw {
                top[(z * w + x % w) as usize] += rise;
            }
        }
    }
    let (px, pz) = (rng.below(u64::from(w)) as u32, 2 + rng.below(u64::from(d - 12)) as u32);
    for z in pz..pz + 8 {
        for x in px..px + 10 {
            top[(z * w + x % w) as usize] = 1;
        }
    }
    for z in 0..d {
        for x in 0..w {
            for y in 0..=top[(z * w + x) as usize] {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    let wx = rng.below(u64::from(w)) as u32;
    for z in 0..d / 2 + rng.below(u64::from(d / 3)) as u32 {
        for y in 1..12 {
            set(&mut world, wx, y, z, Material::Rock);
        }
    }
    let (lx, lz) = (rng.below(u64::from(w)) as u32, rng.below(u64::from(d - 6)) as u32);
    for z in lz..lz + 5 {
        for x in lx..lx + 6 {
            set(&mut world, x % w, 14, z, Material::Rock);
        }
    }
    // Some water in the basin.
    for z in pz + 1..pz + 7 {
        for x in px + 1..px + 9 {
            let cell = 0.125f64.powi(3);
            world.apply(WorldCommand::AddWater { x: i64::from(x % w), y: 2, z, volume_m3: cell });
            if x < px + 5 {
                world.apply(WorldCommand::AddWater { x: i64::from(x % w), y: 3, z, volume_m3: 0.5 * cell });
            }
        }
    }
    world
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c
}

/// Pre-S0 `from_raw`: ids are first-node indices, x unwrapped along the DFS.
fn old_components(g: &RouteGraph) -> (Vec<usize>, FxHashMap<usize, (u32, u32)>, FxHashMap<usize, usize>) {
    let w = i64::from(g.width);
    let n = g.faces.len();
    let mut comp = vec![usize::MAX; n];
    let mut ux = vec![0i64; n];
    let mut ext = FxHashMap::default();
    let mut sizes = FxHashMap::default();
    let mut stack = Vec::new();
    for s0 in 0..n {
        if comp[s0] != usize::MAX {
            continue;
        }
        comp[s0] = s0;
        ux[s0] = i64::from(g.faces[s0].x);
        let (mut x0, mut x1, mut z0, mut z1) = (ux[s0], ux[s0], g.faces[s0].z, g.faces[s0].z);
        let mut size = 1;
        stack.push(s0);
        while let Some(i) = stack.pop() {
            for &j in &g.adj[i] {
                if comp[j] == usize::MAX {
                    comp[j] = s0;
                    let dd = (i64::from(g.faces[j].x) - i64::from(g.faces[i].x)).rem_euclid(w);
                    ux[j] = ux[i] + if dd > w / 2 { dd - w } else { dd };
                    (x0, x1) = (x0.min(ux[j]), x1.max(ux[j]));
                    (z0, z1) = (z0.min(g.faces[j].z), z1.max(g.faces[j].z));
                    size += 1;
                    stack.push(j);
                }
            }
        }
        ext.insert(s0, (u32::try_from(x1 - x0).unwrap_or(u32::MAX), z1 - z0));
        sizes.insert(s0, size);
    }
    (comp, ext, sizes)
}

fn old_island(g: &RouteGraph, comp: &[usize], ext: &FxHashMap<usize, (u32, u32)>, i: usize, side: u32) -> bool {
    if u64::from(side) * 2 > u64::from(g.width) {
        return g.island_walk(i, side);
    }
    let (ex, ez) = ext[&comp[i]];
    ex < side && ez < side
}

fn old_next_toward(g: &RouteGraph, field: &FxHashMap<usize, u32>, i: usize) -> Option<usize> {
    let d = *field.get(&i)?;
    g.adj[i].iter().filter_map(|&j| field.get(&j).map(|&dj| (dj, j))).filter(|&(dj, _)| dj < d).min().map(|(_, j)| j)
}

fn old_node_near_where(g: &RouteGraph, site: Site, (x, z): (f64, f64), radius: u32, keep: impl Fn(Site) -> bool) -> Option<usize> {
    if let Some(i) = g.face(site).filter(|&i| keep(g.faces[i])) {
        return Some(i);
    }
    let ring = f64::from(g.width) * g.voxel_m;
    let (r, climb) = (i64::from(radius), i64::from(g.climb));
    let mut best: Option<(f64, usize)> = None;
    for dz in -r..=r {
        let nz = i64::from(site.z) + dz;
        if nz < 0 || nz >= i64::from(g.depth) {
            continue;
        }
        for dx in -r..=r {
            let nx = (i64::from(site.x) + dx).rem_euclid(i64::from(g.width)) as u32;
            for dy in -climb..=climb {
                let ny = i64::from(site.y) + dy;
                if ny < 0 {
                    continue;
                }
                let Some(j) = g.face(Site { x: nx, y: ny as u32, z: nz as u32 }).filter(|&j| keep(g.faces[j])) else { continue };
                let (cx, cz) = g.centre(j);
                let (ddx, ddz) = crate::pose::wrapped_delta(x, z, cx, cz, ring);
                let d = ddx * ddx + ddz * ddz;
                if best.is_none_or(|(b, bj)| d < b || (d == b && j < bj)) {
                    best = Some((d, j));
                }
            }
        }
    }
    best.map(|(_, j)| j)
}

fn old_path(g: &RouteGraph, from: usize, goal: usize, max_steps: u32, comp: &[usize]) -> Option<Vec<usize>> {
    if comp[from] != comp[goal] {
        return None;
    }
    let w = i64::from(g.width);
    let gg = g.faces[goal];
    let h = |i: usize| -> u32 {
        let f = g.faces[i];
        let dx = (i64::from(f.x) - i64::from(gg.x)).rem_euclid(w);
        (dx.min(w - dx) + (i64::from(f.z) - i64::from(gg.z)).abs()) as u32
    };
    if h(from) > max_steps {
        return None;
    }
    let mut best: FxHashMap<usize, (u32, usize)> = FxHashMap::default();
    let mut open = std::collections::BinaryHeap::new();
    best.insert(from, (0, from));
    open.push(std::cmp::Reverse((h(from), 0u32, from)));
    while let Some(std::cmp::Reverse((_, d, i))) = open.pop() {
        if best.get(&i).is_some_and(|&(b, _)| b < d) {
            continue;
        }
        if i == goal {
            let mut out = vec![goal];
            let mut k = goal;
            while k != from {
                k = best[&k].1;
                out.push(k);
            }
            out.reverse();
            return Some(out);
        }
        for &j in &g.adj[i] {
            let dj = d + 1;
            if dj + h(j) > max_steps || best.get(&j).is_some_and(|&(b, _)| b <= dj) {
                continue;
            }
            best.insert(j, (dj, i));
            open.push(std::cmp::Reverse((dj + h(j), dj, j)));
        }
    }
    None
}

#[derive(Default, Debug)]
struct Tally {
    graphs: usize,
    nodes: usize,
    components: usize,
    wide: usize,
    island: usize,
    next_toward: usize,
    near: usize,
    path: usize,
    path_found: usize,
    pick: usize,
    ties_seen: usize,
    permuted: usize,
    rows_resorted: usize,
    climb_entries: usize,
}

fn compare(g: &RouteGraph, rng: &mut Rng, t: &mut Tally, label: &str) {
    t.graphs += 1;
    let n = g.faces.len();
    t.nodes += n;
    if n == 0 {
        return;
    }
    // Premise: keys strictly increase with the index.
    assert!(g.faces.windows(2).all(|p| site_key(p[0]) < site_key(p[1])), "{label}: key order");
    // Ids, sizes, extents, island, component_of.
    let (oc, oe, os) = old_components(g);
    for i in 0..n {
        assert_eq!(g.components[i], ComponentId::of_lowest(g.faces[oc[i]]), "{label}: id of {i}");
        assert_eq!(g.component_len(i), os[&oc[i]], "{label}: size of {i}");
        assert_eq!(g.component_of(g.faces[i]), Some(ComponentId::of_lowest(g.faces[oc[i]])));
    }
    for (&k, &(ex, ez)) in &oe {
        let id = ComponentId::of_lowest(g.faces[k]);
        let (nx, nz) = g.extents[&id];
        assert_eq!(nz, ez, "{label}: z extent");
        if nx == EXTENT_WIDE {
            t.wide += 1;
            assert!(u64::from(ex) * 2 >= u64::from(g.width), "{label}: wide {ex} on {}", g.width);
        } else {
            assert_eq!(nx, ex, "{label}: x extent of {id}");
        }
    }
    t.components += oe.len();
    assert_eq!(oe.len(), g.sizes.len());
    // Order of ids (BTreeMap consumers): ids sort as old ids.
    let mut olds: Vec<usize> = oe.keys().copied().collect();
    olds.sort_unstable();
    let news: Vec<ComponentId> = olds.iter().map(|&k| ComponentId::of_lowest(g.faces[k])).collect();
    assert!(news.windows(2).all(|p| p[0] < p[1]), "{label}: id order");
    for _ in 0..400 {
        let i = rng.below(n as u64) as usize;
        let side = 1 + rng.below(u64::from(g.width / 2)) as u32;
        assert_eq!(g.island(i, side), old_island(g, &oc, &oe, i, side), "{label}: island {i} {side}");
        t.island += 1;
    }
    // next_toward over random fields.
    for _ in 0..30 {
        let goal = rng.below(n as u64) as usize;
        let bound = if rng.below(3) == 0 { u32::MAX } else { 1 + rng.below(40) as u32 };
        let field = g.distances(goal, bound);
        for &i in field.keys() {
            let a = g.next_toward(&field, i);
            let b = old_next_toward(g, &field, i);
            assert_eq!(a, b, "{label}: next_toward {i}");
            t.next_toward += 1;
            // Ties among equals (more than one neighbour one nearer).
            if let Some(&d) = field.get(&i) {
                if g.adj[i].iter().filter(|j| field.get(j) == Some(&(d.wrapping_sub(1)))).count() > 1 {
                    t.ties_seen += 1;
                }
            }
        }
        // The hunter's explore pick: field keys sorted by key vs by index.
        let mut by_index: Vec<usize> = field.keys().copied().collect();
        let mut by_key = by_index.clone();
        by_index.sort_unstable();
        by_key.sort_unstable_by_key(|&j| g.node_key(j));
        assert_eq!(by_index, by_key, "{label}: explore pick order");
        // hunt.rs goal/catch picks: min over (dist bucket, field d, key, j) vs (.., j).
        let mut cands: Vec<(u32, u32, usize)> = field.iter().map(|(&j, &d)| ((rng.below(3)) as u32, d % 4, j)).collect();
        cands.sort_unstable_by_key(|c| c.2);
        let a = cands.iter().map(|&(p, d, j)| (p, d, g.node_key(j), j)).min().map(|c| c.3);
        let b = cands.iter().copied().min().map(|c| c.2);
        assert_eq!(a, b, "{label}: min by key");
        t.pick += 1;
    }
    // node_near_where over random probe points.
    let (w, dd) = (g.width, g.depth);
    for _ in 0..600 {
        let base = g.faces[rng.below(n as u64) as usize];
        let site = Site {
            x: (base.x + rng.below(7) as u32 + w - 3) % w,
            y: (base.y + rng.below(5) as u32).saturating_sub(2),
            z: (base.z + rng.below(7) as u32).saturating_sub(3).min(dd - 1),
        };
        // Probe at the centre (ties are common there) or at a random offset.
        let (cx, cz) = ((f64::from(site.x) + 0.5) * g.voxel_m, (f64::from(site.z) + 0.5) * g.voxel_m);
        let xz = if rng.below(2) == 0 { (cx, cz) } else { (cx + (rng.below(9) as f64 - 4.0) * 0.03, cz + (rng.below(9) as f64 - 4.0) * 0.03) };
        let radius = rng.below(5) as u32;
        let parity = rng.below(2) as u32;
        assert_eq!(g.node_near(site, xz, radius), old_node_near_where(g, site, xz, radius, |_| true), "{label}: node_near {site:?}");
        assert_eq!(
            g.node_near_where(site, xz, radius, |f| f.y % 2 == parity),
            old_node_near_where(g, site, xz, radius, |f| f.y % 2 == parity),
            "{label}: node_near_where {site:?}"
        );
        t.near += 2;
    }
    // path.
    for _ in 0..80 {
        let a = rng.below(n as u64) as usize;
        let b = if rng.below(2) == 0 {
            let f = g.distances(a, 30);
            let ks: Vec<usize> = f.keys().copied().collect();
            ks[rng.below(ks.len() as u64) as usize]
        } else {
            rng.below(n as u64) as usize
        };
        let bound = if rng.below(4) == 0 { u32::MAX } else { 5 + rng.below(60) as u32 };
        let p = g.path(a, b, bound);
        assert_eq!(p, old_path(g, a, b, bound, &oc), "{label}: path {a} {b}");
        t.path += 1;
        t.path_found += usize::from(p.is_some());
    }
}

/// A build of `raw` with its nodes numbered by a random permutation: the same canonical
/// graph, and rows re-sorted by [`row_entry_key`] are today's rows.
fn permuted(raw: &RawGraph, base: &RouteGraph, rng: &mut Rng, t: &mut Tally, label: &str) {
    let n = raw.faces.len();
    if n < 2 {
        return;
    }
    let mut perm: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        perm.swap(i, rng.below(i as u64 + 1) as usize);
    }
    // perm[i] = new index of old node i.
    let mut faces = vec![Site { x: 0, y: 0, z: 0 }; n];
    for i in 0..n {
        faces[perm[i]] = raw.faces[i];
    }
    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        let mut row: Vec<usize> = raw.adj[i].iter().map(|&j| perm[j]).collect();
        // Scramble the row too.
        for k in (1..row.len()).rev() {
            row.swap(k, rng.below(k as u64 + 1) as usize);
        }
        rows[perm[i]] = row;
    }
    let map: FxHashMap<Site, usize> = faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
    let p = RouteGraph::from_raw(RawGraph {
        faces: faces.clone(),
        index: NodeIndex { map: std::sync::Arc::new(map), remap: None },
        adj: Csr::from_lists(rows.clone()),
        lines: None,
        climb: raw.climb,
        width: raw.width,
        depth: raw.depth,
        voxel_m: raw.voxel_m,
    });
    assert!(p.differs_from(base).is_some(), "{label}: differs_from is order-sensitive");
    for (i, f) in base.faces.iter().enumerate() {
        let k = base.components[i];
        assert_eq!(p.component_of(*f), Some(k), "{label}: permuted id at {f:?}");
        assert_eq!(p.sizes[&k], base.sizes[&k]);
        assert_eq!(p.extents[&k], base.extents[&k], "{label}: permuted extent of {k}");
    }
    assert_eq!(p.sizes.len(), base.sizes.len());
    // Canonical rows: renumber in key order, re-sort each row by (band, row_entry_key).
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_unstable_by_key(|&i| site_key(faces[i]));
    let mut back = vec![0usize; n];
    for (new, &old) in order.iter().enumerate() {
        back[old] = new;
    }
    let climb = raw.climb;
    let w = raw.width;
    let is_step = |a: Site, b: Site| {
        let adj_x = a.z == b.z && (b.x == (a.x + 1) % w || a.x == (b.x + 1) % w);
        let adj_z = a.x == b.x && a.z.abs_diff(b.z) == 1;
        (adj_x || adj_z) && a.y.abs_diff(b.y) <= climb
    };
    for (new, &old) in order.iter().enumerate() {
        let me = faces[old];
        let mut row: Vec<usize> = rows[old].iter().map(|&j| back[j]).collect();
        let fs = &base.faces;
        t.climb_entries += row.iter().filter(|&&j| !is_step(me, fs[j])).count();
        row.sort_by_key(|&j| {
            let step = is_step(me, fs[j]);
            (!step, row_entry_key(me, fs[j], w, !step))
        });
        if row.as_slice() != &raw.adj[new] {
            t.rows_resorted += 1;
        }
    }
    t.permuted += 1;
}

#[test]
fn s0_scratch_canonical_rules_answer_as_the_index_rules() {
    let cfg = config();
    let mut t = Tally::default();
    let mut rng = Rng(0xC0FFEE);
    for seed in 1..=8u64 {
        for (w, d) in [(56u32, 30u32), (37, 24), (96, 40)] {
            let world = world(seed, w, d);
            let view = world.view();
            for f in Founder::ALL {
                let phys = cfg.founder(f);
                let label = format!("seed {seed} {w}x{d} {f:?}");
                let walk = cfg.walking_graph(&view, phys);
                compare(&walk, &mut rng, &mut t, &format!("{label} walking"));
                let found = RouteGraph::for_founder(&view, phys, cfg.founding.clearance_margin_m);
                compare(&found, &mut rng, &mut t, &format!("{label} founding"));
                let raw = RouteGraph::raw(&view, phys, cfg.route_clearance_m, cfg.route_line_clearance_m, phys.wade_depth_m(&phys.adult_body()));
                permuted(&raw, &walk, &mut rng, &mut t, &label);
                // A derived graph: the terrain graph less a random tenth of its nodes.
                let terrain = cfg.walking_terrain(&view, phys);
                let keep: Vec<bool> = (0..terrain.len()).map(|_| rng.below(10) != 0).collect();
                let derived = terrain.graph(&keep);
                compare(&derived, &mut rng, &mut t, &format!("{label} derived"));
            }
        }
    }
    eprintln!("S0 SCRATCH {t:?}");
    assert_eq!(t.rows_resorted, 0, "rows re-sorted by row_entry_key differ from today's");
}

/// Build-time readout, `S0_WIDE=1` only: per lineage on one wide world, the whole walking
/// build, and the components pass alone, canonical (`from_raw`) against the pre-S0 walk.
#[test]
fn s0_scratch_build_time() {
    if std::env::var("S0_WIDE").is_err() {
        return;
    }
    let cfg = config();
    let world = world(3, 512, 72);
    let view = world.view();
    let reps = 5;
    let (mut tot_build, mut tot_new, mut tot_old) = (0.0, 0.0, 0.0);
    for f in Founder::ALL {
        let phys = cfg.founder(f);
        let t0 = std::time::Instant::now();
        let raw = RouteGraph::raw(&view, phys, cfg.route_clearance_m, cfg.route_line_clearance_m, phys.wade_depth_m(&phys.adult_body()));
        let build = t0.elapsed().as_secs_f64() * 1e3;
        let g = RouteGraph::from_raw(raw.clone());
        let t1 = std::time::Instant::now();
        for _ in 0..reps {
            std::hint::black_box(RouteGraph::from_raw(raw.clone()));
        }
        let new = t1.elapsed().as_secs_f64() * 1e3 / f64::from(reps);
        let t2 = std::time::Instant::now();
        for _ in 0..reps {
            std::hint::black_box(raw.clone());
            std::hint::black_box(old_components(&g));
        }
        let old = t2.elapsed().as_secs_f64() * 1e3 / f64::from(reps);
        (tot_build, tot_new, tot_old) = (tot_build + build, tot_new + new, tot_old + old);
        eprintln!("S0 BUILD {f:?} nodes {} raw {build:.1} ms, components canonical {new:.2} ms vs pre-S0 {old:.2} ms", g.faces.len());
    }
    eprintln!("S0 BUILD total raw {tot_build:.1} ms, components canonical {tot_new:.2} ms vs pre-S0 {tot_old:.2} ms");
}
