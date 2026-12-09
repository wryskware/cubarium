//! **Which gate keeps a ground cover off rock** (STONECUSHION-ROCK read-out): for every
//! support face of a saved world, by its support material, the first establishment gate a
//! seed of each ground cover fails there, in the order support, soil in the root box, the
//! pore-water floor, the saturation ceiling, standing water, sky, an adult's light upkeep;
//! then, for the faces every gate passes, what already holds the face and how far the
//! nearest stand of that species is (seed reach). Read only.
//!
//! `cargo run --release -p cubarium-voxel-flora --example rock_gates -- <save dir>...`
//! (each a directory holding `world.bin` and `flora.bin`, as `voxel_census save=` writes).
use std::collections::BTreeMap;

use cubarium_voxel::{Material, World};
use cubarium_voxel_flora::{FaceLayer, Site, Species, adult_light_cover, establishment_gates};

fn main() -> anyhow::Result<()> {
    for dir in std::env::args().skip(1).map(std::path::PathBuf::from) {
        let read = |n: &str| -> anyhow::Result<Vec<u8>> { Ok(std::fs::read(dir.join(n))?) };
        let world = World::load(&read("world.bin")?)?;
        let flora = cubarium_voxel_flora::snapshot::decode_in_world(&read("flora.bin")?, &world)?;
        let v = world.view();
        let c = v.config;
        let fv = flora.view();
        println!("save {}", dir.display());
        // Every support face that is natural ground.
        let mut sites: Vec<Site> = Vec::new();
        for z in 0..c.depth {
            for x in 0..c.width {
                for y in 0..c.height {
                    if v.is_support(i64::from(x), y, z) && !v.material_at(i64::from(x), y, z).is_built() {
                        sites.push(Site { x, y, z });
                    }
                }
            }
        }
        sites.sort();
        let mat = |s: &Site| match v.material_at(i64::from(s.x), s.y, s.z) {
            Material::Soil => "soil",
            Material::Rock => "rock",
            Material::Bedrock => "bedrock",
            _ => "other",
        };
        let mut by_mat: BTreeMap<&str, u32> = BTreeMap::new();
        for s in &sites {
            *by_mat.entry(mat(s)).or_default() += 1;
        }
        println!("support faces {} by material {:?}", sites.len(), by_mat);
        // `PROBE_COLS="x,z;x,z"`: each column's materials and pore from y 56 to 66, and its stands.
        for col in std::env::var("PROBE_COLS").unwrap_or_default().split(';').filter(|t| !t.is_empty()) {
            let xz: Vec<u32> = col.split(',').filter_map(|t| t.parse().ok()).collect();
            let (x, z) = (xz[0], xz[1]);
            let cells: Vec<String> = (56..67u32)
                .map(|y| {
                    let i = c.index(i64::from(x), y, z);
                    format!("{y}:{:?}/{:.2}/w{:.3}", v.material[i], v.pore(i), v.water_depth_m(i64::from(x), y, z))
                })
                .collect();
            let here: Vec<String> = fv.stands.iter().filter(|t| t.site.x == x && t.site.z == z).map(|t| format!("{}@{}", t.species.name(), t.site.y)).collect();
            println!("  column {x},{z}: {} | {}", cells.join(" "), here.join(" "));
        }
        let sky: Vec<f64> = sites.iter().map(|s| v.sky_visibility(i64::from(s.x), s.y, s.z)).collect();
        // Where the faces are: height band (eighths of the highest support face), standing
        // water on the face, and sky, by material.
        let top = sites.iter().map(|s| s.y).max().unwrap_or(1).max(1);
        let mut band: BTreeMap<(&str, u32), (u32, u32, u32)> = BTreeMap::new();
        for (s, &k) in sites.iter().zip(&sky) {
            let e = band.entry((mat(s), s.y * 8 / (top + 1))).or_default();
            e.0 += 1;
            e.1 += u32::from(v.water_depth_m(i64::from(s.x), s.y, s.z) > 0.0);
            e.2 += u32::from(k >= 0.6);
        }
        println!("faces by (material, height eighth): (faces, with standing water, sky >= 0.6); top y {top}");
        for ((m, b), (n, w, o)) in &band {
            println!("  {m} {b} {n} {w} {o}");
        }
        // Occupant of each face's plant place.
        let occupant = |s: &Site| -> &'static str {
            fv.stands
                .iter()
                .find(|t| t.site == *s && t.place == FaceLayer::Plant)
                .map_or("bare", |t| t.species.name())
        };
        for species in [Species::Stonecushion, Species::Springturf, Species::Velvetpad] {
            // `SC_SHARE`, `SC_SATMAX`, `SC_SATPORE`: the stonecushion's thin-soil gate,
            // saturation ceiling and saturated pore, read over the save's own values.
            let mut own = fv.config.species(species).clone();
            if species == Species::Stonecushion {
                let env = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<f64>().ok());
                if let Some(x) = env("SC_SHARE") {
                    own.establish_soil_share_max = x;
                }
                if let Some(x) = env("SC_SATMAX") {
                    own.establish_saturated_max = x;
                }
                if let Some(x) = env("SC_SATPORE") {
                    own.saturated_pore = x;
                }
            }
            let sc = &own;
            let mine: Vec<Site> = fv.stands.iter().filter(|t| t.species == species).map(|t| t.site).collect();
            // (material, first failing gate) -> faces
            let mut first: BTreeMap<(&str, &str), u32> = BTreeMap::new();
            // Rock faces with soil in the box: (water class, sat class) -> faces
            let mut rock_water: BTreeMap<(&str, &str), u32> = BTreeMap::new();
            // Rock faces: soil voxel count histogram
            let mut rock_soil: BTreeMap<usize, u32> = BTreeMap::new();
            // Passing faces: (material, water class, occupant) -> faces
            let mut pass: BTreeMap<(&str, &str, &str), u32> = BTreeMap::new();
            // Passing faces: (material, reach class) -> faces
            let mut reach: BTreeMap<(&str, &str), u32> = BTreeMap::new();
            // Faces every gate but the water floor passes, with soil in the box: (material,
            // height eighth, tenth of mean available water capped at 12) -> faces. What a
            // germination water ceiling would leave.
            let mut wet_hist: BTreeMap<(&str, u32, u32), u32> = BTreeMap::new();
            // Faces with no standing water on them (dry ground) on rock: first failing gate.
            let mut dry_rock: BTreeMap<&str, u32> = BTreeMap::new();
            // Faces passing all but the water floor, by (material, tenth of the box that is
            // soil): [faces, held by this species, mean water < 0.5, mean water < 1.0, in
            // height eighths 5-7]. How thin the soil is where the gates let a seed start.
            let mut thin: BTreeMap<(&str, u32), [u32; 5]> = BTreeMap::new();
            // Faces passing every gate but standing water: (material, depth class) -> faces.
            let mut pools: BTreeMap<(&str, &str), u32> = BTreeMap::new();
            // The gate's own denominator: the whole box, past the floor and walls included.
            let box_cells = |_: &Site| {
                let side = 2 * sc.rooting_radius + 1;
                side * side * sc.rooting_depth
            };
            for (s, &k) in sites.iter().zip(&sky) {
                let g = establishment_gates(&v, *s, sc);
                let m = mat(s);
                let water = match g.mean_water {
                    None => "none",
                    Some(w) if w < sc.establish_water_min => "below-floor",
                    Some(w) if w < 0.2 => "dry<0.2",
                    Some(w) if w < 1.0 => "mid",
                    Some(_) => "wet>=1",
                };
                if m == "rock" {
                    *rock_soil.entry(g.soil_voxels).or_default() += 1;
                    if g.soil_voxels > 0 {
                        let sat = if g.saturated_fraction <= sc.establish_saturated_max { "aerated" } else { "saturated" };
                        *rock_water.entry((water, sat)).or_default() += 1;
                    }
                }
                let gate = if !g.ground_ok {
                    "built"
                } else if g.soil_voxels == 0 {
                    "no-soil-in-box"
                } else if !g.soil_ok {
                    "thick-soil"
                } else if !g.pore_ok {
                    "pore-floor"
                } else if !g.aeration_ok {
                    "saturation"
                } else if !g.depth_ok {
                    "standing-water"
                } else if !g.light_ok {
                    "sky"
                } else if adult_light_cover(sc, k) < 1.0 {
                    "adult-light"
                } else {
                    "PASS"
                };
                *first.entry((m, gate)).or_default() += 1;
                if g.pore_ok && g.aeration_ok && g.light_ok && g.ground_ok && g.soil_ok && adult_light_cover(sc, k) >= 1.0 {
                    let d = g.water_depth_m;
                    let class = if d <= 0.0 {
                        "0"
                    } else if d <= 0.01 {
                        "<=0.01"
                    } else if d <= 0.02 {
                        "<=0.02"
                    } else if d <= 0.03 {
                        "<=0.03"
                    } else if d <= 0.05 {
                        "<=0.05"
                    } else if d <= 0.1 {
                        "<=0.1"
                    } else {
                        ">0.1"
                    };
                    *pools.entry((m, class)).or_default() += 1;
                }
                if m == "rock" && g.water_depth_m <= sc.drown_depth_m {
                    *dry_rock.entry(gate).or_default() += 1;
                }
                if m == "rock" && species == Species::Stonecushion && s.y * 8 / (top + 1) >= 5 {
                    println!(
                        "  high rock {:?} sky {:.2} pool_m {:.3} soil {} water {:?} sat {:.2} gate {} on {}",
                        s, k, g.water_depth_m, g.soil_voxels, g.mean_water.map(|w| (w * 100.0).round() / 100.0),
                        g.saturated_fraction, gate, occupant(s)
                    );
                }
                if g.soil_voxels > 0
                    && g.aeration_ok
                    && g.depth_ok
                    && g.light_ok
                    && g.ground_ok
                    && g.soil_ok
                    && adult_light_cover(sc, k) >= 1.0
                    && let Some(w) = g.mean_water
                {
                    let tenth = ((w * 10.0).floor() as u32).min(12);
                    let share = (g.soil_voxels as u32 * 10 / box_cells(s).max(1)).min(10);
                    let e = thin.entry((m, share)).or_default();
                    e[0] += 1;
                    e[1] += u32::from(occupant(s) == species.name());
                    e[2] += u32::from(w < 0.5);
                    e[3] += u32::from(w < 1.0);
                    e[4] += u32::from(s.y * 8 / (top + 1) >= 5);
                    *wet_hist.entry((m, s.y * 8 / (top + 1), tenth)).or_default() += 1;
                }
                if gate == "PASS" {
                    *pass.entry((m, water, occupant(s))).or_default() += 1;
                    let d = mine
                        .iter()
                        .map(|t| {
                            let dx = (i64::from(t.x) - i64::from(s.x)).rem_euclid(i64::from(c.width));
                            let dx = dx.min(i64::from(c.width) - dx);
                            let dz = (i64::from(t.z) - i64::from(s.z)).abs();
                            dx.max(dz)
                        })
                        .min()
                        .unwrap_or(i64::MAX);
                    let r = if d <= 1 {
                        "<=1"
                    } else if d <= 3 {
                        "2-3"
                    } else if d <= 8 {
                        "4-8"
                    } else if d <= 24 {
                        "9-24"
                    } else {
                        ">24"
                    };
                    *reach.entry((m, r)).or_default() += 1;
                }
            }
            println!(
                "== {} (water floor {}, sat max {}, sat pore {}, soil share max {}, sky min {}, light_half {})",
                species.name(), sc.establish_water_min, sc.establish_saturated_max, sc.saturated_pore,
                sc.establish_soil_share_max, sc.establish_light_min, sc.light_half
            );
            let passing: u32 = first.iter().filter(|((_, g), _)| *g == "PASS").map(|(_, n)| n).sum();
            let area = c.voxel_m * c.voxel_m;
            println!(
                "passing faces {passing}: a founding on these terms would want {} founders (faces x {area} m2 x founder_per_m2 {}, cap {})",
                (f64::from(passing) * area * sc.founder_per_m2).round().min(f64::from(sc.founder_cap)),
                sc.founder_per_m2, sc.founder_cap
            );
            println!("first failing gate (material gate faces):");
            for ((m, gate), n) in &first {
                println!("  {m} {gate} {n}");
            }
            println!("rock faces by soil voxels in root box: {rock_soil:?}");
            println!("rock faces with soil, by water and saturation: {rock_water:?}");
            println!("passing faces (material water occupant faces):");
            for ((m, w, o), n) in &pass {
                println!("  {m} {w} {o} {n}");
            }
            println!("passing faces by Chebyshev voxels to nearest own stand: {reach:?}");
            println!("faces passing all but the water floor by (material, soil tenths of box): [faces, held by it, water < 0.5, water < 1, height eighths 5-7]; box {} cells", box_cells(&Site { x: 0, y: 100, z: 0 }));
            for ((m, t), row) in &thin {
                println!("  {m} {t} {row:?}");
            }
            println!("faces passing every gate but standing water, by (material, water depth m): {pools:?}");
            println!("rock faces with standing water <= drown_depth_m, first failing gate: {dry_rock:?}");
            println!("faces passing all but the water floor, by (material, height eighth): faces per tenth of mean water 0..11, 12 = 1.2 and over");
            let mut rows: BTreeMap<(&str, u32), [u32; 13]> = BTreeMap::new();
            for ((m, b, t), n) in &wet_hist {
                rows.entry((m, *b)).or_default()[*t as usize] += n;
            }
            for ((m, b), row) in &rows {
                println!("  {m} {b} {row:?}");
            }
        }
    }
    Ok(())
}
