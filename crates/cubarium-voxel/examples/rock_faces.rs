//! **Where a world's rock shows** (ROCK-TERRAIN read-out): for a config's world at a seed,
//! today's terrain and each `[world.exposed_rock]` arm, the support faces (a solid with void
//! above, as plants stand on them) of the natural ground, counted by support material, by
//! standing water, by the soil under them, by open sky, and the dry bare rock in the open;
//! and what each arm changed against today's cells. Founds the world (generator and the
//! water poured in) and runs nothing. Development read-out only.
//!
//! `cargo run --release -p cubarium-voxel --example rock_faces -- <config.toml> <seed> [arm]...`
//! An arm is `today` or `field=amount[,field=amount]` over `crests`, `ledges`, `scree` and
//! `outcrops`; with none given, today and each field at 0.5 and 1. The first arm is what
//! the others' changed cells are counted against.
//!
//! `rock_faces --saves <save dir>...`: the same counts for saved worlds (a session save's
//! newest `world-<tick>.voxel`), each against the first, and the `[world.exposed_rock]` its
//! config carries.
//!
//! - **support**: `rock` is rock or bedrock, `soil` is soil.
//! - **wet**: free water stands on the face (`water_depth_m > 0`) once the world is founded.
//! - **soil depth**: the run of soil from the face down: `bare` none (a rock face), `thin`
//!   0.25 m or less, `deep` more.
//! - **open**: the face's sky visibility is at least 0.6 (as the stonecushion's diagnosis
//!   read it).
//! - **dry bare rock open**: a rock face with no standing water and open sky (13 on the
//!   terrarium, seed 1, at minute 1 of the stonecushion's diagnosis).
//! - **thin box**: dry, open faces whose 5 x 5 x 4 root box (the stonecushion's at 0.125 m:
//!   radius 2, depth 4, the face's own cell down) is at most 0.3 soil.

use cubarium_voxel::exposed_rock::ExposedRock;
use cubarium_voxel::{Material, World};

fn arm(spec: &str) -> ExposedRock {
    let mut s = ExposedRock::default();
    if spec == "today" {
        return s;
    }
    for part in spec.split(',') {
        let (k, v) = part.split_once('=').expect("an arm is field=amount[,field=amount]");
        let v: f64 = v.parse().expect("an amount");
        match k {
            "crests" => s.crests = v,
            "ledges" => s.ledges = v,
            "scree" => s.scree = v,
            "outcrops" => s.outcrops = v,
            _ => panic!("no exposed_rock field {k}"),
        }
    }
    s
}

/// A session save's world: its newest `world-<tick>.voxel`, decompressed and loaded.
fn saved(dir: &std::path::Path) -> World {
    let newest = std::fs::read_dir(dir)
        .expect("a save directory")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| Some((n.strip_prefix("world-")?.strip_suffix(".voxel")?.parse::<u64>().ok()?, n)))
        .max()
        .expect("a world-<tick>.voxel")
        .1;
    let bytes = std::fs::read(dir.join(newest)).expect("the world file");
    let bytes = cubarium_voxel::savefile::decompress(&bytes).expect("a readable world file").into_owned();
    World::load(&bytes).expect("a world")
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--saves") {
        args.next();
        let mut today: Option<Vec<Material>> = None;
        header();
        for dir in args {
            let world = saved(std::path::Path::new(&dir));
            println!("# {dir}: tick {} exposed_rock {:?}", world.tick(), world.config().exposed_rock);
            count(&dir, &world, &mut today);
        }
        return;
    }
    let path = args.next().expect("a config file");
    let seed: u64 = args.next().expect("a seed").parse().expect("a seed");
    let mut arms: Vec<String> = args.collect();
    if arms.is_empty() {
        arms = ["today", "crests=0.5", "crests=1", "ledges=0.5", "ledges=1", "scree=0.5", "scree=1", "outcrops=0.5", "outcrops=1"]
            .map(String::from)
            .to_vec();
    }
    let mut base = cubarium_voxel::world_config_from_file(std::path::Path::new(&path)).expect("the config's [world]");
    base.seed = seed;
    println!("config {path} seed {seed} size {}x{}x{} voxel {} m", base.width, base.height, base.depth, base.voxel_m);
    header();
    let mut today: Option<Vec<Material>> = None;
    for spec in &arms {
        let mut c = base.clone();
        c.exposed_rock = arm(spec);
        let t0 = std::time::Instant::now();
        let world = World::new(c);
        count(spec, &world, &mut today);
        println!("{:<26} ({:.1} s)", "", t0.elapsed().as_secs_f64());
    }
}

fn header() {
    println!(
        "{:<26} {:>7} {:>6} {:>7} {:>8} {:>8} {:>6} {:>6} {:>6} {:>7} {:>9} {:>8} {:>9} {:>8} {:>7}",
        "arm", "faces", "rock", "soil", "rock_wet", "soil_wet", "bare", "thin", "deep", "open", "dry_rock", "DRY_ROCK", "thin_box", "soil>rck", "raised"
    );
    println!("{:<26} {:>7} {:>6} {:>7} {:>8} {:>8} {:>6} {:>6} {:>6} {:>7} {:>9} {:>8} {:>9} {:>8} {:>7}", "", "", "", "", "", "", "", "", "", "", "(any sky)", "(open)", "", "cells", "cells");
}

/// One world's row; `today` is the first world's cells, the ones the others are diffed
/// against (set by the first call).
fn count(spec: &str, world: &World, today: &mut Option<Vec<Material>>) {
    {
        let v = world.view();
        let c = v.config;
        let thin_vox = (0.25 / c.voxel_m).round() as u32;
        let (mut faces, mut rock, mut soil, mut rock_wet, mut soil_wet) = (0u32, 0u32, 0u32, 0u32, 0u32);
        let (mut bare, mut thin, mut deep, mut open, mut dry_rock, mut dry_rock_open, mut thin_box) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
        for z in 0..c.depth {
            for x in 0..c.width {
                for y in 0..c.height {
                    let (xi, m) = (i64::from(x), v.material_at(i64::from(x), y, z));
                    if !v.is_support(xi, y, z) || !matches!(m, Material::Rock | Material::Bedrock | Material::Soil) {
                        continue;
                    }
                    faces += 1;
                    let is_rock = m != Material::Soil;
                    let wet = v.water_depth_m(xi, y, z) > 0.0;
                    let sky = v.sky_visibility(xi, y, z) >= 0.6;
                    let run = (0..=y).rev().take_while(|&yy| v.material_at(xi, yy, z) == Material::Soil).count() as u32;
                    if is_rock {
                        rock += 1;
                        rock_wet += u32::from(wet);
                        if !wet {
                            dry_rock += 1;
                            dry_rock_open += u32::from(sky);
                        }
                    } else {
                        soil += 1;
                        soil_wet += u32::from(wet);
                    }
                    match run {
                        0 => bare += 1,
                        r if r <= thin_vox => thin += 1,
                        _ => deep += 1,
                    }
                    open += u32::from(sky);
                    if !wet && sky {
                        let mut s = 0u32;
                        for dz in -2i64..=2 {
                            for dx in -2i64..=2 {
                                for k in 0..4u32 {
                                    if k > y {
                                        break;
                                    }
                                    if let Some(i) = c.index_at(xi + dx, y - k, i64::from(z) + dz)
                                        && v.material[i] == Material::Soil
                                    {
                                        s += 1;
                                    }
                                }
                            }
                        }
                        thin_box += u32::from(f64::from(s) / 100.0 <= 0.3);
                    }
                }
            }
        }
        // `MAP_DIR=DIR`: a plan of the skyline per arm, the front glass at the bottom: soil
        // green, rock grey, rock this arm bared orange (a raised core red), water blue;
        // brighter is higher.
        if let Ok(dir) = std::env::var("MAP_DIR") {
            let k = 3u32;
            let mut im = cubarium_voxel::topo::RgbImage { width: c.width * k, height: c.depth * k, pixels: vec![0; (c.width * k * c.depth * k * 3) as usize] };
            for z in 0..c.depth {
                for x in 0..c.width {
                    let Some(y) = v.surface_y(i64::from(x), z) else { continue };
                    let i = c.index(i64::from(x), y, z);
                    let lit = 0.35 + 0.65 * f64::from(y) / f64::from(c.height);
                    let was = today.as_ref().map(|t| t[i]);
                    let base: [f64; 3] = if v.water_depth_m(i64::from(x), y, z) > 0.0 {
                        [60.0, 110.0, 230.0]
                    } else if v.material[i] == Material::Soil {
                        [90.0, 170.0, 70.0]
                    } else if was.is_some_and(|m| !m.is_solid()) {
                        [255.0, 40.0, 40.0]
                    } else if was == Some(Material::Soil) {
                        [255.0, 150.0, 30.0]
                    } else {
                        [175.0, 170.0, 185.0]
                    };
                    let px = base.map(|b| (b * lit).min(255.0) as u8);
                    for dy in 0..k {
                        for dx in 0..k {
                            let (ix, iy) = (x * k + dx, (c.depth - 1 - z) * k + dy);
                            let o = ((iy * im.width + ix) * 3) as usize;
                            im.pixels[o..o + 3].copy_from_slice(&px);
                        }
                    }
                }
            }
            let name = std::path::Path::new(spec).file_name().map_or(spec.to_string(), |n| n.to_string_lossy().into_owned()).replace([',', '='], "-").replace('.', "p");
            im.save_png(std::path::Path::new(&dir).join(format!("{name}.png"))).expect("the map");
        }
        let (mut to_rock, mut raised) = (0u32, 0u32);
        if let Some(t) = today.as_ref() {
            for (a, b) in t.iter().zip(v.material.iter()) {
                to_rock += u32::from(*a == Material::Soil && *b == Material::Rock);
                raised += u32::from(!a.is_solid() && *b == Material::Rock);
            }
        } else {
            *today = Some(v.material.to_vec());
        }
        println!(
            "{:<26} {:>7} {:>6} {:>7} {:>8} {:>8} {:>6} {:>6} {:>6} {:>7} {:>9} {:>8} {:>9} {:>8} {:>7}",
            spec, faces, rock, soil, rock_wet, soil_wet, bare, thin, deep, open, dry_rock, dry_rock_open, thin_box, to_rock, raised,
        );
    }
}
