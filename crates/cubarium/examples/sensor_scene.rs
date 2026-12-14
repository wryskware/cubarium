//! SENSOR-VIEW fixture: finds where plants could hide a Veilhound in a saved world, and with
//! `--place` puts one standing in the thickest reed bed and one in the thickest lanternberry
//! patch, then writes the world as a new save. CPU only.
//!
//! ```text
//! sensor_scene --save DIR [--place --out DIR]
//! ```
//! Prints each Veilhound (position, what stands within 2 m of it, remains within 4 m), then the
//! five thickest beds of each species: 1 m squares ranked by the foliage of that species within
//! 1.5 m, on open ground.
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
