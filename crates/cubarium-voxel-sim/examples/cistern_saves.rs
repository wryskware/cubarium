//! **CISTERN-2's picture saves**: a small flat world at the game's 0.25 m voxel with a pond and a
//! built stone cistern beside it, saved twice: the tank half full and full (its water the world's
//! own free water in its inside's cells). For the hosted renderer's headless capture
//! (`hosted_capture --save DIR`), which draws the tank's water with the world's water renderer.
//! Measurement tooling, never gameplay.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --example cistern_saves -- out=DIR
//! ```
//!
//! Writes `DIR/half` and `DIR/full` (state directories, `cubarium_voxel_sim::saved`) and
//! `DIR/shots.json`: a `tank` shot (perspective, the game's 45 degrees of pitch, the tank and the
//! pond in frame) for `hosted_capture --camera-file`.

use cubarium_voxel::{Command, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, blueprints, BuildingKind};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig, saved};

const V: f64 = 0.25;
const W: u32 = 64;
const D: u32 = 64;
const H: u32 = 24;
const ROCK: u32 = 4;
const TOP: u32 = 8;

fn main() -> anyhow::Result<()> {
    let mut out: Option<std::path::PathBuf> = None;
    for a in std::env::args().skip(1) {
        match a.split_once('=') {
            Some(("out", v)) => out = Some(v.into()),
            _ => anyhow::bail!("unknown argument {a}"),
        }
    }
    let out = out.ok_or_else(|| anyhow::anyhow!("out=DIR"))?;
    std::fs::create_dir_all(&out)?;
    let origin = [30, TOP, 30];
    for (name, share) in [("half", 0.5), ("full", 1.0)] {
        let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, ..VoxelConfig::default() });
        for z in 0..D {
            for x in 0..W {
                for y in 1..=TOP {
                    let material = if y <= ROCK { Material::Rock } else { Material::Soil };
                    world.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
                }
            }
        }
        // The pond, 8 x 8 columns two cells deep, beside the tank.
        for z in 26..34 {
            for x in 40..48 {
                for y in TOP - 1..=TOP {
                    world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
                    world.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: V * V * V });
                }
            }
        }
        let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
        let bp = blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin, &sim.world().view());
        for c in &bp.cells {
            sim.world_mut().apply(Command::SetMaterial { x: i64::from(c.cell[0]), y: c.cell[1], z: c.cell[2], material: c.material });
        }
        colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, origin, Vec::new(), 0.0).map_err(anyhow::Error::msg)?;
        let k = sim.fauna().config().settlement;
        let inside = blueprints::cistern_inside(&k, origin, &sim.world().config());
        let want = share * blueprints::cistern_capacity_m3(&k, V);
        let mut left = want;
        for c in inside {
            if !(left > 0.0) {
                break;
            }
            left -= sim.world_mut().apply(Command::AddWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: left.min(V * V * V) });
        }
        let w = colony::cisterns(sim.fauna(), &sim.world().view())[0];
        println!("cistern_saves: {name}: tank {:.4}/{:.4} m3, {} stone cells", w.m3, w.capacity_m3, bp.cells.len());
        let dir = out.join(name);
        std::fs::create_dir_all(&dir)?;
        saved::save(&dir, sim.world(), sim.flora(), sim.fauna(), 0).map_err(anyhow::Error::msg)?;
    }
    let c = FaunaConfig::default().settlement.cistern;
    let focus = [origin[0] as f32 + 0.5 * (c.inner_x + 2) as f32 + 4.0, TOP as f32 + 2.0, origin[2] as f32 + 0.5 * (c.inner_z + 2) as f32];
    let shots = serde_json::json!({ "tank": { "focus": focus, "yaw_deg": 30.0, "pitch_deg": 45.0, "across": 24.0, "perspective": true } });
    std::fs::write(out.join("shots.json"), serde_json::to_string_pretty(&shots)?)?;
    Ok(())
}
