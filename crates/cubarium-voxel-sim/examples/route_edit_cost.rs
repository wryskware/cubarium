//! **PATH-S3's check and edit-latency readout** (`design/pathfinding-plan-2026-10-18.md` §3,
//! §9 "S3"): the shared L0 kept current across terrain edits ([`RouteL0`]: chunks patched
//! from the edit log, rebuilt whole as the fallback says) against a fresh build after every
//! update, and what an edit costs.
//!
//! - `mode=check` (loud: a mismatch exits non-zero): scripted edit sequences on a generated
//!   world (dig and fill; a tunnel through the ground; a wall raised across the ring's depth
//!   in steps, splitting the ground, then breached; edits on chunk corners, on the seam and
//!   next to cliffs a climber scales; batches of edits between updates; an overflowed log; a
//!   batch spread past the limit). After every update, per lineage, the terrain graph read
//!   off the patched L0 against a fresh whole L0 build's (`RouteGraph::differs_from`: nodes,
//!   index, rows in order, lines, components, sizes, canonical extents), and every
//!   `oracle=`th update against the monolithic oracle too. `limit=` caps a patch's chunks
//!   (default: no cap, so small worlds patch too; `limit=plan` is a quarter of the chunks).
//! - `mode=latency`: on the world, `reps` times at random columns: dig one voxel, then raise
//!   a wall one voxel thick and `wall=` voxels long (not timed) and breach it (one column of
//!   it removed). Per edit: the patch of one all-lineage L0, of each lineage's own L0, and
//!   each changed lineage's export (its terrain graph read off the L0 and its components),
//!   with a whole all-lineage L0 build and the world's water-face list for scale.
//!
//! `route_edit_cost mode=check|latency [config=FILE.toml[,FILE.toml...]] [set=world.width=512 ...] [seed=1]
//! [settle=20] [threads=8] [limit=plan|N] [oracle=8] [reps=8] [wall=12]`
use cubarium_voxel::{Command, Material, World};
use cubarium_voxel_fauna::{FaunaConfig, Founder, FounderPhysiology, RouteL0, RouteTerrain, RouteUpdate};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = args.iter().find_map(|a| a.strip_prefix("config=")).unwrap_or("config/desktop/terrarium.toml");
    let mut failed = Vec::new();
    for file in list.split(',') {
        if let Err(e) = run(&args, file) {
            println!("FAILED: {e}");
            failed.push(format!("{file}: {e}"));
        }
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

fn run(args: &[String], file: &str) -> Result<(), String> {
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers { file: Some(doc), genome: None, sets })?;
    let (mut config, fauna) = (p.world, p.fauna);
    config.seed = num("seed=", 1)?;
    let threads = num("threads=", 8)? as usize;
    let t0 = std::time::Instant::now();
    let mut world = World::new(config);
    for _ in 0..num("settle=", 20)? {
        world.step_with(threads);
    }
    let c = world.config();
    println!("== {file} seed {}: world {}x{}x{} (W x H x D), built and settled in {:.1} s", c.seed, c.width, c.height, c.depth, t0.elapsed().as_secs_f64());
    let phys = Founder::ALL.iter().map(|&f| *fauna.founder(f)).collect();
    let ctx = Ctx { fauna, threads, phys };
    match get("mode=").unwrap_or("check") {
        "check" => check(&mut world, &ctx, args),
        "latency" => latency(&mut world, &ctx, args),
        m => Err(format!("no mode {m}")),
    }
}

struct Ctx {
    fauna: FaunaConfig,
    threads: usize,
    phys: Vec<FounderPhysiology>,
}

impl Ctx {
    fn refs(&self) -> Vec<&FounderPhysiology> {
        self.phys.iter().collect()
    }

    fn l0(&self, world: &World) -> RouteL0 {
        RouteL0::for_walking(&world.view(), &self.refs(), self.fauna.route_clearance_m, self.fauna.route_line_clearance_m, self.threads)
    }
}

/// A lineage's name in this readout (the pack predator by its name, not its code identifier).
fn label(f: Founder) -> &'static str {
    match f {
        Founder::Chorister => "veilhound",
        f => f.name(),
    }
}

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % n.max(1)
    }
}

fn set(world: &mut World, x: i64, y: u32, z: u32, m: Material) {
    world.apply(Command::SetMaterial { x, y, z, material: m });
}

/// The top support face's layer of column `(x, z)`.
fn top(world: &World, x: i64, z: u32) -> Option<u32> {
    cubarium_voxel_flora::highest_support(&world.view(), x, z).map(|s| s.y)
}

/// Dig the top support voxel of `(x, z)` (`dig`), or fill the cell over it with rock.
fn dig_or_fill(world: &mut World, x: i64, z: u32, dig: bool) {
    let h = world.config().height;
    if let Some(y) = top(world, x, z) {
        if dig && y > 1 {
            set(world, x, y, z, Material::Air);
        } else if !dig && y + 2 < h {
            set(world, x, y + 1, z, Material::Rock);
        }
    }
}

fn check(world: &mut World, ctx: &Ctx, args: &[String]) -> Result<(), String> {
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let oracle_every = get("oracle=").map_or(Ok(8), str::parse::<u64>).map_err(|e| format!("oracle={e}"))?.max(1);
    let mut kept = ctx.l0(world);
    let limit = match get("limit=") {
        None => usize::MAX,
        Some("plan") => kept.chunk_count() / 4,
        Some(n) => n.parse().map_err(|e| format!("limit={e}"))?,
    };
    let (w, d, h) = (world.config().width, world.config().depth, world.config().height);
    println!("chunks {}, patch limit {}", kept.chunk_count(), if limit == usize::MAX { "none".into() } else { limit.to_string() });
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ world.config().seed);
    let mut updates = 0u64;
    let mut bad = 0usize;
    let (mut locals, mut globals, mut chunks) = (0u64, 0u64, 0u64);
    let mut step = |world: &mut World, kept: &mut RouteL0, what: &str| {
        let t = std::time::Instant::now();
        let u = kept.update_with_limit(&world.view(), 1, limit);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        updates += 1;
        match u {
            RouteUpdate::Local { chunks: n, .. } => {
                locals += 1;
                chunks += n as u64;
            }
            RouteUpdate::Global(_) => globals += 1,
            RouteUpdate::Unchanged => {}
        }
        let view = world.view();
        let fresh = ctx.l0(world);
        let mut verdicts = Vec::new();
        for (k, phys) in ctx.phys.iter().enumerate() {
            let got = kept.terrain(&view, k, phys).whole();
            if let Some(e) = got.differs_from(&fresh.terrain(&view, k, phys).whole()) {
                verdicts.push(format!("{}: vs fresh L0 {e}", label(Founder::ALL[k])));
            }
            if updates % oracle_every == 0
                && let Some(e) = got.differs_from(&RouteTerrain::oracle_for_walking(&view, phys, ctx.fauna.route_clearance_m, ctx.fauna.route_line_clearance_m).whole())
            {
                verdicts.push(format!("{}: vs oracle {e}", label(Founder::ALL[k])));
            }
        }
        let changed = match u {
            RouteUpdate::Local { changed, .. } => format!("{changed:#06x}"),
            _ => "-".into(),
        };
        if verdicts.is_empty() {
            println!("{updates:4} {what:<34} {u:?} {ms:.1} ms changed {changed}: same");
        } else {
            bad += verdicts.len();
            println!("{updates:4} {what:<34} {u:?} {ms:.1} ms: DIFFERS {}", verdicts.join("; "));
        }
    };
    // Columns of interest: chunk corners, the seam, cliffs a climber scales (a drop past 2).
    let corner = |rng: &mut Rng| -> (i64, u32) {
        let (nx, nz) = (w.div_ceil(32), d.div_ceil(32));
        let cx = rng.below(u64::from(nx)) as u32 * 32;
        let cz = (rng.below(u64::from(nz)) as u32 * 32).min(d - 1);
        (i64::from(cx) + rng.below(5) as i64 - 2, (cz + rng.below(5) as u32).saturating_sub(2).min(d - 1))
    };
    let mut cliffs = Vec::new();
    for z in 0..d {
        for x in 0..w {
            let (a, b) = (top(world, i64::from(x), z), top(world, i64::from(x) + 1, z));
            if let (Some(a), Some(b)) = (a, b)
                && a.abs_diff(b) > 2
            {
                cliffs.push((i64::from(x), z));
            }
        }
    }
    println!("cliff columns {}", cliffs.len());
    // 1. Dig and fill: random, corners, seam, cliffs.
    for i in 0..24u64 {
        let (x, z, what) = match i % 4 {
            0 => (rng.below(u64::from(w)) as i64, rng.below(u64::from(d)) as u32, "dig/fill random"),
            1 => {
                let (x, z) = corner(&mut rng);
                (x, z, "dig/fill chunk corner")
            }
            2 => ([0i64, 1, -1, -2][rng.below(4) as usize], rng.below(u64::from(d)) as u32, "dig/fill seam"),
            _ => match cliffs.get(rng.below(cliffs.len() as u64) as usize) {
                Some(&(x, z)) => (x + rng.below(2) as i64, z, "dig/fill by a cliff"),
                None => (rng.below(u64::from(w)) as i64, rng.below(u64::from(d)) as u32, "dig/fill random"),
            },
        };
        dig_or_fill(world, x, z, rng.below(2) == 0);
        step(world, &mut kept, what);
    }
    // 1b. A rock pillar 14 high (past every step, so no disc rests on it) at each distance 1..=14 columns west of a chunk border, east
    //     of which the loftstrider (the widest disc, about 9 columns) has nodes: what a
    //     dirty box too narrow to reach the next chunk gets wrong. Raised, checked, removed.
    let ls = Founder::Loftstrider.index();
    let lsg = kept.terrain(&world.view(), ls, &ctx.phys[ls]).whole();
    let mut picks: Vec<(u32, u32)> = lsg.faces.iter().filter(|f| f.x % 32 == 0 && f.x >= 32 && f.z > 8 && f.z + 8 < d).map(|f| (f.x, f.z)).collect();
    picks.dedup_by_key(|p| p.0);
    for &(bx, bz) in picks.iter().take(3) {
        for dist in 1..=14u32 {
            let x = i64::from(bx) - i64::from(dist);
            let Some(g) = top(world, x, bz) else { continue };
            let ys: Vec<u32> = (g + 1..(g + 15).min(h - 1)).collect();
            for &y in &ys {
                set(world, x, y, bz, Material::Rock);
            }
            step(world, &mut kept, &format!("pillar {dist} west of border x={bx}"));
            for &y in &ys {
                set(world, x, y, bz, Material::Air);
            }
            step(world, &mut kept, "pillar removed");
        }
    }
    // 2. A tunnel 3 high through the ground along x, one slice per update, across a chunk
    //    border.
    let (tz, tx0) = (d / 2, 32i64 - 6);
    if let Some(ground) = top(world, tx0, tz) {
        let y0 = ground.saturating_sub(4).max(1);
        for dx in 0..12i64 {
            for dy in 0..3 {
                if y0 + dy < h {
                    set(world, tx0 + dx, y0 + dy, tz, Material::Air);
                }
            }
            step(world, &mut kept, "tunnel slice");
        }
    }
    // 3. A wall across the depth on the seam's far side, raised column by column (the last
    //    column splits the ground), then breached by one column, then refilled.
    let wx = i64::from(w) - 1;
    let wall_h = 8u32;
    let raise = |world: &mut World, z: u32| {
        if let Some(g) = top(world, wx, z) {
            for y in g + 1..(g + 1 + wall_h).min(h - 1) {
                set(world, wx, y, z, Material::Rock);
            }
        }
    };
    for z in 0..d {
        raise(world, z);
        if z % 6 == 5 || z + 1 == d {
            step(world, &mut kept, "wall raised (split at the end)");
        }
    }
    let bz = d / 3;
    if let Some(g) = top(world, wx, bz) {
        for y in (g.saturating_sub(wall_h - 1)..=g).rev() {
            set(world, wx, y, bz, Material::Air);
        }
        step(world, &mut kept, "wall breached (merge)");
    }
    raise(world, bz);
    step(world, &mut kept, "breach refilled (split)");
    // 4. Batches: several edits between updates.
    for _ in 0..6 {
        for _ in 0..5 {
            let (x, z) = corner(&mut rng);
            dig_or_fill(world, x, z, rng.below(2) == 0);
            let (x, z) = (rng.below(u64::from(w)) as i64, rng.below(u64::from(d)) as u32);
            dig_or_fill(world, x, z, rng.below(2) == 0);
        }
        step(world, &mut kept, "batch of 10 edits");
    }
    // 5. Dig then fill the same voxel between two updates (no net change).
    let (x, z) = corner(&mut rng);
    if let Some(y) = top(world, x, z) {
        set(world, x, y, z, Material::Air);
        set(world, x, y, z, Material::Rock);
        step(world, &mut kept, "dig and refill, one update");
    }
    // 6. An overflowed log: more flips than the ring keeps since the last update.
    let cap = cubarium_voxel::edit_log::SOLID_LOG_CAP;
    let (x, z) = (rng.below(u64::from(w)) as i64, rng.below(u64::from(d)) as u32);
    if let Some(y) = top(world, x, z) {
        for i in 0..=cap {
            set(world, x, y + 1, z, if i % 2 == 0 { Material::Rock } else { Material::Air });
        }
        step(world, &mut kept, "overflowed log (expect Global)");
    }
    // 7. A batch spread over the whole world, under the plan's limit.
    for _ in 0..64 {
        let (x, z) = (rng.below(u64::from(w)) as i64, rng.below(u64::from(d)) as u32);
        dig_or_fill(world, x, z, rng.below(2) == 0);
    }
    let lim = kept.chunk_count() / 4;
    let u = kept.update_with_limit(&world.view(), 1, lim);
    let fresh = ctx.l0(world);
    let view = world.view();
    let same = ctx.phys.iter().enumerate().all(|(k, p)| kept.terrain(&view, k, p).whole().differs_from(&fresh.terrain(&view, k, p).whole()).is_none());
    println!("spread batch of 64 under limit {lim}: {u:?}, {}", if same { "same" } else { "DIFFERS" });
    if !same {
        bad += 1;
    }
    println!("updates {updates}: local {locals} (chunks {chunks}), global {globals}; differences {bad}");
    if bad > 0 {
        return Err(format!("{bad} graphs differ"));
    }
    println!("equality: after every update every lineage's graph equals a fresh build's");
    Ok(())
}

fn latency(world: &mut World, ctx: &Ctx, args: &[String]) -> Result<(), String> {
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let reps = get("reps=").map_or(Ok(8), str::parse::<u64>).map_err(|e| format!("reps={e}"))?.max(1);
    let wall = get("wall=").map_or(Ok(12), str::parse::<u32>).map_err(|e| format!("wall={e}"))?.max(2);
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
    let (w, d, h) = (world.config().width, world.config().depth, world.config().height);
    let n = ctx.phys.len();
    let a = std::time::Instant::now();
    let mut shared = ctx.l0(world);
    let whole_ms = ms(a);
    let a = std::time::Instant::now();
    let _ = ctx.l0_serial(world);
    let whole_serial_ms = ms(a);
    let view = world.view();
    let a = std::time::Instant::now();
    let water = cubarium_voxel_fauna::RouteWater::new(&view);
    let water_ms = ms(a);
    let _ = water;
    let mut singles: Vec<RouteL0> = ctx
        .phys
        .iter()
        .map(|p| RouteL0::for_walking(&view, &[p], ctx.fauna.route_clearance_m, ctx.fauna.route_line_clearance_m, 1))
        .collect();
    let nodes: Vec<usize> = (0..n).map(|k| shared.terrain(&view, k, &ctx.phys[k]).len()).collect();
    println!(
        "chunks {}, whole all-lineage L0 build {whole_ms:.1} ms on {} threads ({whole_serial_ms:.1} ms serial), water face list {water_ms:.1} ms, L0 {:.0} KB",
        shared.chunk_count(),
        ctx.threads,
        shared.bytes() as f64 / 1024.0
    );
    let mut rng = Rng(0xD1B5_4A32_D192_ED03 ^ world.config().seed);
    // Per edit kind: the shared patch, each lineage's own patch, each changed lineage's export.
    #[derive(Default, Clone)]
    struct Tally {
        edits: u64,
        chunks: u64,
        shared_ms: f64,
        single_ms: Vec<f64>,
        export_ms: Vec<f64>,
        exports: Vec<u64>,
    }
    let mut tallies = [Tally { single_ms: vec![0.0; n], export_ms: vec![0.0; n], exports: vec![0; n], ..Tally::default() }, Tally { single_ms: vec![0.0; n], export_ms: vec![0.0; n], exports: vec![0; n], ..Tally::default() }];
    let measure = |world: &mut World, shared: &mut RouteL0, singles: &mut [RouteL0], t: &mut Tally| -> Result<(), String> {
        let view = world.view();
        let a = std::time::Instant::now();
        let u = shared.update_with_limit(&view, 1, usize::MAX);
        t.shared_ms += ms(a);
        let RouteUpdate::Local { chunks, changed } = u else {
            return Err(format!("expected a local patch, got {u:?}"));
        };
        t.edits += 1;
        t.chunks += chunks as u64;
        for (k, s) in singles.iter_mut().enumerate() {
            let a = std::time::Instant::now();
            s.update_with_limit(&view, 1, usize::MAX);
            t.single_ms[k] += ms(a);
            if changed & 1 << k != 0 {
                let a = std::time::Instant::now();
                let g = shared.terrain(&view, k, &ctx.phys[k]).whole();
                t.export_ms[k] += ms(a);
                t.exports[k] += 1;
                std::hint::black_box(g);
            }
        }
        Ok(())
    };
    let pick = |rng: &mut Rng| (rng.below(u64::from(w)) as i64, (rng.below(u64::from(d.saturating_sub(2 * wall).max(1))) as u32 + wall).min(d - 1));
    for _ in 0..reps {
        // Dig one voxel.
        let (x, z) = pick(&mut rng);
        if let Some(y) = top(world, x, z)
            && y > 1
        {
            set(world, x, y, z, Material::Air);
            measure(world, &mut shared, &mut singles, &mut tallies[0])?;
        }
        // A wall one voxel thick, `wall` long in z (raised untimed), then one column of it
        // removed.
        let (x, z0) = pick(&mut rng);
        let z0 = z0.saturating_sub(wall / 2).min(d.saturating_sub(wall));
        let mut cells = Vec::new();
        for z in z0..(z0 + wall).min(d) {
            if let Some(g) = top(world, x, z) {
                for y in g + 1..(g + 7).min(h - 1) {
                    set(world, x, y, z, Material::Rock);
                    if z == z0 + wall / 2 {
                        cells.push((y, z));
                    }
                }
            }
        }
        let view = world.view();
        shared.update_with_limit(&view, 1, usize::MAX);
        for s in &mut singles {
            s.update_with_limit(&view, 1, usize::MAX);
        }
        for &(y, z) in &cells {
            set(world, x, y, z, Material::Air);
        }
        if !cells.is_empty() {
            measure(world, &mut shared, &mut singles, &mut tallies[1])?;
        }
    }
    println!("edit,edits,chunks_per_edit,shared_patch_ms,{}", Founder::ALL.iter().map(|f| format!("{0}_patch_ms,{0}_export_ms", label(*f))).collect::<Vec<_>>().join(","));
    for (name, t) in ["dig one voxel", "breach 1xN wall"].iter().zip(&tallies) {
        let e = t.edits.max(1) as f64;
        let cols: Vec<String> = (0..n).map(|k| format!("{:.2},{:.2}", t.single_ms[k] / e, if t.exports[k] > 0 { t.export_ms[k] / t.exports[k] as f64 } else { 0.0 })).collect();
        println!("{name},{},{:.1},{:.2},{}", t.edits, t.chunks as f64 / e, t.shared_ms / e, cols.join(","));
    }
    println!("terrain nodes per lineage: {}", Founder::ALL.iter().zip(&nodes).map(|(f, n)| format!("{} {n}", label(*f))).collect::<Vec<_>>().join(", "));
    println!("(export: the terrain graph read off the L0 and its components, for each edit that changed the lineage; the live graph's water re-derive and the water face list are not in the patch)");
    Ok(())
}

impl Ctx {
    fn l0_serial(&self, world: &World) -> RouteL0 {
        RouteL0::for_walking(&world.view(), &self.refs(), self.fauna.route_clearance_m, self.fauna.route_line_clearance_m, 1)
    }
}
