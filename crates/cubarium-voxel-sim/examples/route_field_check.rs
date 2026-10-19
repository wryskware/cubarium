//! **PATH-S5's check and count readout** (`design/pathfinding-plan-2026-10-18.md` §3.6, §9
//! "S5"): the route-field caches the heuristics read — hunters' and packs' bounded fields,
//! packs' whole-graph fields, dens' fields and pups' wading fields — asked every tick through a
//! water and terrain sequence on a generated world, with [`Fauna::set_route_field_check`] on:
//! every field a cache serves is recomputed from scratch and compared, and a difference panics
//! (loud: the process exits non-zero).
//!
//! The sequence: a pond poured into the lowest basin (`pour=` ticks), left to settle, a puddle
//! poured a tick on dry ground marching across the far half (`puddle=` ticks), a shower
//! over the whole map, its drying, a drain dug out of the basin (an edit beside the fields
//! kept near the pond), then one column dug a tick far from every field (`far=` ticks) and one
//! beside the near goals (`near=` ticks). Each tick the world steps and each probed lineage
//! asks its fields: per lineage, hunters' fields from goals near the pond, far from it and
//! between (out to `reach=` steps and a third of it), packs' bounded and whole-graph fields, a
//! den's field and three pups' fields (one wade swinging between a fifth and a half of the
//! adult's, one fixed at a third, one at a centimetre, which a puddle tops and a film does not).
//!
//! Per phase and cache it prints the searches run, the fields served on the same graph `Arc`,
//! on another graph whose versions showed them unchanged (of those, renumbered), the searches
//! the keys before PATH-S5 would have run, and the fields checked.
//!
//! `route_field_check [config=FILE.toml] [set=world.width=512 ...] [seed=1] [settle=10]
//! [threads=8] [pour=60] [still=60] [puddle=30] [puddle_cells=4] [shower=20] [dry=120] [drain=30] [far=30] [near=30]
//! [reach=120] [check=1] [lineages=all|probe|NAME,NAME...]`
use cubarium_voxel::{Command, Material, World};
use cubarium_voxel_fauna::{Fauna, FieldStats, Founder, RouteFieldProbe, RouteStats};
use cubarium_voxel_flora::Site;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let file = get("config=").unwrap_or("config/desktop/terrarium.toml");
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers { file: Some(doc), genome: None, sets })?;
    let (mut config, fauna_config) = (p.world, p.fauna);
    config.seed = num("seed=", 1)?;
    let threads = num("threads=", 8)? as usize;
    let reach = num("reach=", 120)? as u32;
    let puddle_cells: f64 = get("puddle_cells=").map_or(Ok(4.0), str::parse).map_err(|e| format!("puddle_cells={e}"))?;
    let t0 = std::time::Instant::now();
    let mut world = World::new(config);
    for _ in 0..num("settle=", 10)? {
        world.step_with(threads);
    }
    let c = world.config().clone();
    println!("== {file} seed {}: world {}x{}x{} (W x H x D), built and settled in {:.1} s", c.seed, c.width, c.height, c.depth, t0.elapsed().as_secs_f64());

    let lineages: Vec<Founder> = match get("lineages=").unwrap_or("probe") {
        "all" => Founder::ALL.to_vec(),
        // The pack predator, the ambush hunter, and the snail, which wades any water, so its
        // graph never changes with the water and only the pups' water test keeps its pup
        // fields current.
        "probe" => vec![Founder::Chorister, Founder::Lanternjaw, Founder::RippleSnail],
        names => Founder::ALL.into_iter().filter(|f| names.split(',').any(|n| n == f.name())).collect(),
    };
    let mut fauna = Fauna::new(fauna_config.clone());
    fauna.set_route_field_check(num("check=", 1)? != 0);

    // The lowest column in the middle half of the map: the pond goes there.
    let (w, d) = (c.width, c.depth);
    let mut low = (u32::MAX, 0u32, 0u32);
    for z in d / 4..(3 * d / 4).max(d / 4 + 1) {
        for x in 0..w {
            if let Some(s) = cubarium_voxel_flora::highest_support(&world.view(), i64::from(x), z)
                && s.y < low.0
            {
                low = (s.y, x, z);
            }
        }
    }
    let (_, px, pz) = low;
    println!("pond at ({px}, {pz}), floor layer {}", low.0);

    // Per lineage, goals on its graph: near the pond, half the ring away, between, and the
    // den (a node near the quarter mark).
    let ring = |a: u32, b: u32| {
        let dx = a.abs_diff(b);
        dx.min(w - dx)
    };
    let mut goals: Vec<(Founder, Vec<Site>)> = Vec::new();
    for &f in &lineages {
        let g = fauna_config.walking_graph(&world.view(), fauna_config.founder(f));
        let near_to = |tx: u32, tz: u32| {
            g.faces.iter().copied().filter(|s| g.face(*s).is_some_and(|i| g.is_node(i))).min_by_key(|s| (ring(s.x, tx) + s.z.abs_diff(tz), s.y, s.x, s.z))
        };
        let picks = [
            near_to((px + 6) % w, pz),
            near_to((px + w / 2) % w, d / 2),
            near_to((px + w / 4) % w, pz),
            near_to((px + 3 * w / 4) % w, d / 3),
        ];
        goals.push((f, picks.into_iter().flatten().collect()));
    }
    let wade_of = |f: Founder| {
        let phys = fauna_config.founder(f);
        phys.wade_depth_m(&phys.adult_body()).max(0.0).min(10.0)
    };

    let cell = c.voxel_m.powi(3);
    let phases = [
        ("pour", num("pour=", 60)?),
        ("still", num("still=", 60)?),
        ("puddle", num("puddle=", 30)?),
        ("shower", num("shower=", 20)?),
        ("dry", num("dry=", 120)?),
        ("drain", num("drain=", 30)?),
        ("far", num("far=", 30)?),
        ("near", num("near=", 30)?),
    ];
    let mut clock = 0u64;
    let mut last = fauna.route_stats();
    let mut asked = 0u64;
    let mut off_graph = 0u64;
    for (name, ticks) in phases {
        if name == "drain" && ticks > 0 {
            // A trench out of the basin, down to its floor, 24 columns east.
            for dx in 0..24u32 {
                let x = (px + dx) % w;
                let top = cubarium_voxel_flora::highest_support(&world.view(), i64::from(x), pz).map_or(0, |s| s.y);
                for y in low.0.max(1)..=top {
                    world.apply(Command::SetMaterial { x: i64::from(x), y, z: pz, material: Material::Air });
                }
            }
        }
        for tick in 0..ticks {
            match name {
                "pour" => {
                    for dz in 0..8u32 {
                        for dx in 0..8u32 {
                            let (x, z) = ((px + dx + w - 4) % w, (pz + dz).saturating_sub(4).min(d - 1));
                            world.apply(Command::AddWater { x: i64::from(x), y: low.0 + 2, z, volume_m3: 0.5 * cell });
                        }
                    }
                }
                "puddle" => {
                    // A puddle a tick on dry ground, marching away from the pond across the
                    // far half: water where the fields' searches judged dry faces.
                    let x = (px + w / 2 + 3 * tick as u32) % w;
                    let z = d / 2;
                    if let Some(s) = cubarium_voxel_flora::highest_support(&world.view(), i64::from(x), z) {
                        world.apply(Command::AddWater { x: i64::from(x), y: s.y + 1, z, volume_m3: puddle_cells * cell });
                    }
                }
                "shower" => {
                    world.apply(Command::RainPulse { volume_m3: 0.002 * f64::from(w * d) * c.voxel_m * c.voxel_m });
                }
                "far" | "near" => {
                    // One column dug a tick: its top support voxel to air (the face drops a
                    // layer), far from every goal or beside the near ones.
                    let (bx, bz) = if name == "far" { ((px + w / 2 + 40) % w, (d * 7 / 8).min(d - 1)) } else { ((px + 8) % w, pz) };
                    let x = (bx + (tick as u32 % 5)) % w;
                    let z = (bz + (tick as u32 / 5) % 3).min(d - 1);
                    if let Some(s) = cubarium_voxel_flora::highest_support(&world.view(), i64::from(x), z)
                        && s.y > 1
                    {
                        world.apply(Command::SetMaterial { x: i64::from(x), y: s.y, z, material: Material::Air });
                    }
                }
                _ => {}
            }
            world.step_with(threads);
            clock += 1;
            fauna.probe_set_tick(clock);
            let view = world.view();
            for (k, (f, picks)) in goals.iter().enumerate() {
                let base = (k as u64) << 16;
                let wade = wade_of(*f);
                let swing = wade * (0.35 + 0.15 * (clock as f64 / 13.0).sin());
                let mut ask = |id: u64, goal: Site, what: RouteFieldProbe| {
                    asked += 1;
                    if fauna.probe_route_field(&view, *f, id, goal, what).is_none() {
                        off_graph += 1;
                    }
                };
                for (j, &g) in picks.iter().enumerate() {
                    ask(base + j as u64, g, RouteFieldProbe::Hunt(reach));
                    ask(base + 16 + j as u64, g, RouteFieldProbe::Hunt((reach / 3).max(1)));
                }
                if let Some(&g) = picks.first() {
                    ask(base + 100, g, RouteFieldProbe::Pack(reach));
                    ask(base + 102, g, RouteFieldProbe::Pup(swing));
                }
                if let Some(&g) = picks.get(1) {
                    ask(base + 101, g, RouteFieldProbe::Pack(u32::MAX));
                    ask(base + 103, g, RouteFieldProbe::Pup(wade / 3.0));
                }
                if let Some(&g) = picks.get(1) {
                    // A wade a puddle tops and a film does not, from where the puddles march.
                    ask(base + 105, g, RouteFieldProbe::Pup(PUDDLE_WADE_M));
                }
                if let Some(&g) = picks.get(3) {
                    ask(base + 104, g, RouteFieldProbe::Den);
                }
            }
        }
        let now = fauna.route_stats();
        report(name, ticks, &last, &now);
        last = now;
    }
    let s = fauna.route_stats();
    println!("total:");
    report("all", clock, &RouteStats::default(), &s);
    println!(
        "asked {asked} fields ({off_graph} with the goal off the graph); terrain builds {} ({:.1} ms), of which versions {:.1} ms; flips {}, re-wettings {}",
        s.terrain_builds,
        s.terrain_s * 1e3,
        s.stamp_s * 1e3,
        s.flips,
        s.derives
    );
    let checked: u64 = [s.hunt_fields, s.pack_fields, s.den_fields, s.pup_fields].iter().map(|f| f.checked).sum();
    let served: u64 = [s.hunt_fields, s.pack_fields, s.den_fields, s.pup_fields].iter().map(|f| f.same + f.kept).sum();
    if checked > 0 {
        println!("check: {checked} of {served} served fields recomputed, every one equal");
    } else {
        println!("check: off ({served} fields served)");
    }
    Ok(())
}

/// The third pup field's wade, metres: under a puddle's depth, over a film's.
const PUDDLE_WADE_M: f64 = 0.01;

fn report(name: &str, ticks: u64, a: &RouteStats, b: &RouteStats) {
    let row = |what: &str, x: &FieldStats, y: &FieldStats| {
        println!(
            "{name:>6} {what:>4}: {ticks} ticks | searches {} ({:.1} ms) | served same {} kept {} (renumbered {}) | searches before PATH-S5 {} | checked {}",
            y.builds - x.builds,
            (y.build_s - x.build_s) * 1e3,
            y.same - x.same,
            y.kept - x.kept,
            y.renumbered - x.renumbered,
            y.old_builds - x.old_builds,
            y.checked - x.checked,
        );
    };
    row("hunt", &a.hunt_fields, &b.hunt_fields);
    row("pack", &a.pack_fields, &b.pack_fields);
    row("den", &a.den_fields, &b.den_fields);
    row("pup", &a.pup_fields, &b.pup_fields);
}
