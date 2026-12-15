//! SENSOR-VIEW fixture: finds where plants could hide a Veilhound in a saved world, and with
//! `--place` puts one standing in the thickest reed bed and one in the thickest lanternberry
//! patch, then writes the world as a new save. CPU only.
//!
//! ```text
//! sensor_scene --save DIR [--place --out DIR] [--place-ground --out DIR --ids FILE]
//! ```
//! Prints each Veilhound (position, what stands within 2 m of it, remains within 4 m), then the
//! five thickest beds of each species: 1 m squares ranked by the foliage of that species within
//! 1.5 m, on open ground.
//!
//! SENSOR-LOOKS (`--place-ground`, look question 3): puts one Veilhound where a rise of terrain
//! hides it from a camera as the stills take it (`hosted_capture --sensor-ground`: 7 m out, 2.5
//! m above the ground under the eye, one of eight yaws) with no plant near it or across the
//! far half of the line, and one where terrain hides it and plants stand round it too; on open
//! ground (no terrain over its head), the near half of the line clear as the stills ask. Writes
//! the world as a new save and the two ids, `ID,ID`, to `--ids`.
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use cubarium_voxel_fauna::{BodySpec, Founder};
use cubarium_voxel_flora::Species;
use cubarium_voxel_sim::{Sim, SimConfig, edit::At};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    place: bool,
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long)]
    place_ground: bool,
    #[arg(long)]
    ids: Option<PathBuf>,
}

/// The stills' camera (`hosted_capture`'s `sensor::camera`): how far out, how far up, the
/// animal's middle above its feet, the yaws (voxels, degrees).
const OUT_VOXELS: f32 = 56.0;
const UP_VOXELS: f32 = 20.0;
const MIDDLE_VOXELS: f32 = 2.4;
const YAWS: [f32; 8] = [0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0];
const TALL: [Species; 3] = [Species::Vaulttree, Species::Umbrellafrond, Species::Bloomcrown];

/// A place for a Veilhound behind terrain: its column, the yaw, how many of its three heights
/// (feet, middle, back) terrain hides, and the plants (not ground cover) within 6 voxels of it.
#[derive(Clone, Copy, Debug)]
struct Behind {
    x: i64,
    z: u32,
    yaw: f32,
    hidden: u32,
    plants: usize,
}

/// SENSOR-LOOKS: the best place behind terrain with no plant near (`plants` false), or with
/// the most plants round it on the camera's side (`plants` true), at least 160 voxels (20 m)
/// from each of `away` (out of the other stills' pictures).
fn behind_terrain(sim: &Sim, plants: bool, away: &[(f64, f64)]) -> Option<Behind> {
    let view = sim.world().view();
    let (w, h, d) = (i64::from(view.config.width), view.config.height, view.config.depth);
    // The column tops (the highest blocking cell, -1 for none).
    let top: Vec<i32> = (0..d).flat_map(|z| (0..w).map(move |x| (x, z)))
        .map(|(x, z)| view.surface_y(x, z).map_or(-1, |y| y as i32)).collect();
    let top_at = |x: f32, z: f32| -> i32 {
        let (x, z) = ((x.floor() as i64).rem_euclid(w), z.floor() as i64);
        if z < 0 || z >= i64::from(d) { -1 } else { top[(z * w + x) as usize] }
    };
    let flora = sim.flora().view();
    let stands: Vec<(Species, [f32; 2], bool)> = flora.stands.iter()
        .filter(|s| !flora.config.species(s.species).ground_cover)
        .map(|s| (s.species, [s.site.x as f32 + 0.5, s.site.z as f32 + 0.5], TALL.contains(&s.species))).collect();
    let mut best: Option<(Behind, f32)> = None;
    for z in (24..d.saturating_sub(24)).step_by(2) {
        for x in (0..w).step_by(2) {
            let ground = top_at(x as f32, z as f32);
            if ground < 0 || ground as u32 + 8 >= h {
                continue;
            }
            let (fx, fz) = (x as f32 + 0.5, z as f32 + 0.5);
            if away.iter().any(|&(ax, az)| (ax as f32 - fx).hypot(az as f32 - fz) < 160.0) {
                continue;
            }
            let feet = ground as f32 + 1.0;
            // Open ground: nothing solid over its head, no water over its feet.
            if cubarium::voxel::sensor_view::roofed([fx, feet, fz], h, |lo, hi| (lo[1]..=hi[1]).any(|y| view.material_at(i64::from(lo[0]), y as u32, lo[2] as u32).is_solid()))
                || view.water_depth_m(x, ground as u32, z) > 0.0 {
                continue;
            }
            let near: Vec<&(Species, [f32; 2], bool)> = stands.iter().filter(|s| (s.1[0] - fx).hypot(s.1[1] - fz) < 6.0).collect();
            if !plants && !near.is_empty() {
                continue;
            }
            for yaw in YAWS {
                let (sn, cs) = yaw.to_radians().sin_cos();
                let eye_xz = [fx - OUT_VOXELS * sn, fz - OUT_VOXELS * cs];
                let eg = top_at(eye_xz[0], eye_xz[1]);
                let eye = [eye_xz[0], if eg >= 0 { eg as f32 + 1.0 } else { feet } + UP_VOXELS, eye_xz[1]];
                let along = |to: [f32; 3], t: f32| -> [f32; 3] { std::array::from_fn(|k| eye[k] + t * (to[k] - eye[k])) };
                let focus = [fx, feet + MIDDLE_VOXELS, fz];
                // The near half clear of terrain and of tall plants' stands (the stills' rule).
                let near_clear = (1..=100).all(|k| {
                    let p = along(focus, 0.5 * k as f32 / 100.0);
                    p[1] >= top_at(p[0], p[2]) as f32 + 1.0
                }) && !stands.iter().any(|s| s.2 && (s.1[0] - eye[0]).hypot(s.1[1] - eye[2]) < 12.0);
                if !near_clear {
                    continue;
                }
                // Terrain across the far half to each of its heights.
                let hidden = [0.6, MIDDLE_VOXELS, 4.2].into_iter().filter(|&up| {
                    let to = [fx, feet + up, fz];
                    (50..98).any(|k| {
                        let p = along(to, k as f32 / 100.0);
                        p[1] < top_at(p[0], p[2]) as f32 + 1.0
                    })
                }).count() as u32;
                if hidden < 2 {
                    continue;
                }
                // No plant across the far half (within 3 voxels of the line), for the first.
                let across = stands.iter().filter(|s| (50..100).any(|k| {
                    let p = along(focus, k as f32 / 100.0);
                    (s.1[0] - p[0]).hypot(s.1[1] - p[2]) < 3.0
                })).count();
                if !plants && across > 0 {
                    continue;
                }
                // The camera's side: plants nearer the eye than the hound.
                let facing = near.iter().filter(|s| (s.1[0] - eye[0]).hypot(s.1[1] - eye[2]) < (fx - eye[0]).hypot(fz - eye[2])).count();
                if plants && facing < 3 {
                    continue;
                }
                let score = hidden as f32 * 100.0 + if plants { facing as f32 } else { -(across as f32) };
                if best.as_ref().is_none_or(|b| score > b.1) {
                    best = Some((Behind { x, z, yaw, hidden, plants: near.len() }, score));
                }
            }
        }
    }
    best.map(|b| b.0)
}

/// Foliage of `species` within `r` voxels of `(x, z)`, and the number of its stands there.
fn foliage_near(sim: &Sim, species: Species, x: f64, z: f64, r: f64) -> (f64, usize) {
    let flora = sim.flora().view();
    let mut sum = 0.0;
    let mut n = 0;
    for s in flora.stands.iter().filter(|s| s.species == species) {
        let (dx, dz) = (f64::from(s.site.x) + 0.5 - x, f64::from(s.site.z) + 0.5 - z);
        if dx * dx + dz * dz <= r * r {
            sum += s.foliage;
            n += 1;
        }
    }
    (sum, n)
}

fn beds(sim: &Sim, species: Species) -> Vec<(f64, usize, u32, u32)> {
    let c = sim.world().config().clone();
    let flora = sim.flora().view();
    // Bin the stands by 1 m square first, so the scan is quick on a 512 world.
    let cell = 8u32;
    let (w, d) = (c.width.div_ceil(cell), c.depth.div_ceil(cell));
    let mut bins = vec![(0.0f64, 0usize); (w * d) as usize];
    for s in flora.stands.iter().filter(|s| s.species == species) {
        let b = &mut bins[((s.site.z / cell) * w + s.site.x / cell) as usize];
        b.0 += s.foliage;
        b.1 += 1;
    }
    let mut out = Vec::new();
    for bz in 1..d.saturating_sub(1) {
        for bx in 1..w.saturating_sub(1) {
            let (mut f, mut n) = (0.0, 0);
            for (ox, oz) in [(0i32, 0i32), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                let b = bins[((bz as i32 + oz) as u32 * w + (bx as i32 + ox) as u32) as usize];
                f += b.0;
                n += b.1;
            }
            if n >= 4 {
                out.push((f, n, bx * cell + cell / 2, bz * cell + cell / 2));
            }
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Keep beds at least 6 m apart.
    let mut kept: Vec<(f64, usize, u32, u32)> = Vec::new();
    for b in out {
        if kept.iter().all(|k| (f64::from(k.2) - f64::from(b.2)).hypot(f64::from(k.3) - f64::from(b.3)) > 48.0) {
            kept.push(b);
        }
        if kept.len() == 5 {
            break;
        }
    }
    kept
}

fn main() -> Result<()> {
    let args = Args::parse();
    let s = cubarium_session::store::load_save(&args.save).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let mut sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(4), None);
    let vm = sim.world().config().voxel_m;
    println!("tick {} voxel_m {vm}", sim.world().tick());
    let hounds: Vec<_> = sim.fauna().view().animals.iter()
        .filter(|a| a.founder == Some(Founder::Chorister))
        .map(|a| (a.id, a.pose.x / vm, a.pose.y_m / vm, a.pose.z / vm, format!("{:?}", a.founder_state).chars().take(160).collect::<String>()))
        .collect();
    for (id, x, y, z, state) in &hounds {
        let reed = foliage_near(&sim, Species::Siphonreed, *x, *z, 16.0);
        let berry = foliage_near(&sim, Species::Lanternberry, *x, *z, 16.0);
        println!("veilhound {id} at voxel ({x:.1}, {y:.1}, {z:.1}): reed {:.1} in {} stands, lanternberry {:.1} in {} stands; {state}",
            reed.0, reed.1, berry.0, berry.1);
        for r in sim.fauna().view().remains {
            let (dx, dz) = (r.pose.x / vm - x, r.pose.z / vm - z);
            if dx.hypot(dz) < 32.0 {
                println!("  remains {} {:?} body {:.2} at {:.1} m, died tick {}", r.id, r.lineage, r.body, dx.hypot(dz) * vm, r.died_tick);
            }
        }
    }
    if args.place_ground {
        let out = args.out.context("--place-ground needs --out")?;
        let ids_file = args.ids.context("--place-ground needs --ids")?;
        let mut away: Vec<(f64, f64)> = hounds.iter().map(|h| (h.1, h.3)).collect();
        let mut ids = Vec::new();
        for plants in [false, true] {
            let b = behind_terrain(&sim, plants, &away).with_context(|| format!("no place behind terrain (plants {plants})"))?;
            println!("behind terrain{}: column ({}, {}), yaw {}, {} of 3 heights hidden, {} plants within 6 voxels",
                if plants { " and plants" } else { "" }, b.x, b.z, b.yaw, b.hidden, b.plants);
            let placed = sim.edit(|e| e.place_animal(Founder::Chorister, At::Column { x: b.x, z: b.z }, BodySpec::default()))
                .map_err(anyhow::Error::msg)?;
            println!("placed a veilhound at column ({}, {}): {placed:?}", b.x, b.z);
            let cubarium_voxel_fauna::Placed::Body { id, .. } = placed else { anyhow::bail!("placed no body") };
            ids.push(id);
            away.push((b.x as f64 + 0.5, f64::from(b.z) + 0.5));
        }
        let meta = cubarium_session::store::save_whole(&out, sim.world(), sim.flora(), sim.fauna())?;
        ensure!(meta.tick == sim.world().tick(), "saved tick");
        for name in ["camera.json", "ai.json"] {
            let from = args.save.join(name);
            if from.is_file() {
                std::fs::copy(&from, out.join(name))?;
            }
        }
        std::fs::write(&ids_file, ids.iter().map(u64::to_string).collect::<Vec<_>>().join(","))?;
        println!("saved to {}; ids {ids:?}", out.display());
        return Ok(());
    }
    let mut sites = Vec::new();
    for species in [Species::Siphonreed, Species::Lanternberry] {
        let found = beds(&sim, species);
        for (f, n, x, z) in &found {
            let y = sim.world().view().surface_y(i64::from(*x), *z).unwrap_or(0);
            println!("{species:?} bed at voxel ({x}, {y}, {z}): foliage {f:.1} in {n} stands");
        }
        let (_, _, x, z) = *found.first().with_context(|| format!("no {species:?} bed"))?;
        sites.push((species, x, z));
    }
    if args.place {
        let out = args.out.context("--place needs --out")?;
        for (species, x, z) in sites {
            let placed = sim.edit(|e| e.place_animal(Founder::Chorister, At::Column { x: i64::from(x), z }, BodySpec::default()))
                .map_err(anyhow::Error::msg)?;
            println!("placed a veilhound in the {species:?} bed at column ({x}, {z}): {placed:?}");
        }
        let meta = cubarium_session::store::save_whole(&out, sim.world(), sim.flora(), sim.fauna())?;
        ensure!(meta.tick == sim.world().tick(), "saved tick");
        // The app's save also carries its camera and shell files; copy what the source has.
        for name in ["camera.json", "ai.json"] {
            let from = args.save.join(name);
            if from.is_file() {
                std::fs::copy(&from, out.join(name))?;
            }
        }
        println!("saved to {}", out.display());
    }
    Ok(())
}
