//! `vine_slope_step` (VINE-SLOPE, 2026-12-14): the plant step on a saved world under the
//! soil's holding angle (`world.soil_hold_deg`), counted. A measuring tool: nothing is
//! written back.
//!
//! ```text
//! cargo run --release -p cubarium --example vine_slope_step -- --save DIR --config FILE \
//!     [--hold 0,45] [--steps 4] [--threads 4]
//! ```
//!
//! For each holding angle (0: soil holds nowhere, the rule before VINE-SLOPE), the save is
//! loaded afresh (`cubarium_session::prepare_loaded`), the angle set on the loaded world,
//! and `--steps` whole plant steps run (`Flora::step_with`, the world not stepped). Before
//! the first and after each it prints the covered vine faces (side faces and undersides),
//! the faces lost that step, the layer's organic, mineral and energy residuals, and the
//! step's counts: face eligibility checks, real-slope queries and the cells they read, sky
//! rays. The first step after a load reads the slope of every covered face once; the steps
//! after it read only what the terrain or the spread brings new.

use std::path::PathBuf;

use anyhow::{Context, Result};
use cubarium::voxel::VoxelConfig;
use cubarium_voxel::profile::{self, Count};
use cubarium_voxel_flora::Flora;

fn covered(flora: &Flora) -> (usize, usize) {
    let faces = flora.view().cover.faces();
    let unders = faces.iter().filter(|c| c.face.dir.is_underside()).count();
    (faces.len() - unders, unders)
}

fn residuals(flora: &Flora) -> (f64, f64, f64, f64) {
    let v = flora.view();
    (
        v.organic() - v.ledger.expected_organic(),
        v.mineral() - v.ledger.expected_mineral(),
        v.energy() - v.ledger.expected_energy(),
        v.organic(),
    )
}

fn main() -> Result<()> {
    let mut config = None::<PathBuf>;
    let mut save = None::<PathBuf>;
    let mut holds = vec![0.0f64, 45.0];
    let mut steps = 4usize;
    let mut threads = 4usize;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        match k.as_str() {
            "--config" => config = Some(it.next().context("--config FILE")?.into()),
            "--save" => save = Some(it.next().context("--save DIR")?.into()),
            "--hold" => {
                holds = it.next().context("--hold DEG[,DEG]")?.split(',').map(str::parse).collect::<Result<_, _>>()?
            }
            "--steps" => steps = it.next().context("--steps N")?.parse()?,
            "--threads" => threads = it.next().context("--threads N")?.parse()?,
            _ => anyhow::bail!("unknown argument {k}"),
        }
    }
    let save = save.context("--save DIR")?;
    let config = config.context("--config FILE")?;
    let cfg: VoxelConfig = toml::from_str(&std::fs::read_to_string(&config)?)?;
    let counts = [Count::VineEligible, Count::SlopeQueries, Count::SlopeCells, Count::SkyRays];
    let read = || counts.map(profile::count);
    profile::set_fine(true);

    for hold in holds {
        let t0 = std::time::Instant::now();
        let prepared = cubarium_session::prepare_loaded(&cfg.sim, &save).map_err(anyhow::Error::msg)?;
        let (mut world, mut flora) = (prepared.world, prepared.flora);
        let (was, now) = world
            .set_loaded_knob("world.soil_hold_deg", cubarium_voxel::registry::toml::Value::Float(hold))
            .map_err(anyhow::Error::msg)?;
        println!("== hold {hold} deg (world.soil_hold_deg {was} -> {now}); loaded in {:.1} s", t0.elapsed().as_secs_f64());
        let (s, u) = covered(&flora);
        let (o, n, e, org) = residuals(&flora);
        println!("load: covered side faces {s}, undersides {u}; residuals organic {o:.3e} (of {org:.3e}), mineral {n:.3e}, energy {e:.3e}");
        println!("step  sides  unders  lost  eligibility_checks  slope_queries  slope_cells  sky_rays  ms  resid_organic  resid_mineral  resid_energy");
        for i in 1..=steps {
            let c0 = read();
            let lost0 = flora.view().ledger.vine_faces_lost;
            let t = std::time::Instant::now();
            flora.step_with(&mut world, threads);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            let c1 = read();
            let d: Vec<u64> = c0.iter().zip(c1.iter()).map(|(a, b)| b - a).collect();
            let lost = flora.view().ledger.vine_faces_lost - lost0;
            let (s, u) = covered(&flora);
            let (o, n, e, _) = residuals(&flora);
            println!(
                "{i:>4}  {s}  {u}  {lost}  {}  {}  {}  {}  {ms:.0}  {o:.3e}  {n:.3e}  {e:.3e}",
                d[0], d[1], d[2], d[3]
            );
        }
    }
    Ok(())
}
