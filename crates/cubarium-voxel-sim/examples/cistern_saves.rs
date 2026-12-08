//! **CISTERN-2's picture saves** (CISTERN-4: at the game's voxel; CISTERN-3: the lined pit): a
//! flat world at the game's 0.125 m voxel (the fine models are baked for it) with a pond and a
//! built cistern of the shipped knobs beside it (a lined pit dug into the ground under a stone kerb
//! and a timber lid with one open draw hatch, `fauna.settlement.cistern`), saved twice: the pit
//! half full and full (its water the world's own free water in its inside's cells), seen through
//! the hatch. For the hosted renderer's headless capture (`hosted_capture --save DIR`), which draws
//! the tank's water with the world's water renderer. Measurement tooling, never gameplay.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --example cistern_saves -- out=DIR
//! ```
//!
//! Writes `DIR/half` and `DIR/full` (state directories, `cubarium_voxel_sim::saved`) and
//! `DIR/shots.json` for `hosted_capture --camera-file`, both perspective at the app's opening
//! angles (45 degrees of pitch, 45 of yaw, `game/world/world_view.gd` `MAP_PITCH`, `MAP_YAW`) on
//! the tank (CISTERN-3: on its draw hatch; a third, `hatch`, looks nearly straight down it): `opening`, at the app's opening zoom for World 5 (a 512 x 512 map opens with the eye
//! `max(1.5 h, 512 / 2)` = 256 voxels from its focus, 35 degrees of view: 287 voxels across a
//! 16:9 picture at the focus; the capture keeps the eye under the clouds as the app does), and
//! `close`, the tank and its rim filling the picture. The world is World 5's height (256 voxels,
//! so the cloud layer sits where it does over the game's map) and wide enough (384 x 384 voxels,
//! 48 m) to fill the opening shot.

use cubarium_voxel::{Command, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, blueprints, BuildingKind};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig, saved};

const V: f64 = 0.125;
const W: u32 = 384;
const D: u32 = 384;
/// World 5's height: the cloud layer, which caps how far out the camera zooms, sits where it
/// sits over the game's map.
const H: u32 = 256;
const ROCK: u32 = 4;
const TOP: u32 = 8;
/// The app's opening eye distance for World 5 (voxels) and the free camera's field of view.
const OPENING_EYE: f32 = 256.0;
const FOV_Y_DEG: f32 = 35.0;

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
    let origin = [188, TOP, 188];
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
        // The pond, 16 x 16 columns (2 m) two cells deep, beside the tank.
        for z in 184..200 {
            for x in 198..214 {
                for y in TOP - 1..=TOP {
                    world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
                    world.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: V * V * V });
                }
            }
        }
        let config = FaunaConfig::default();
        let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
        let bp = blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin, &sim.world().view());
        for c in &bp.dig {
            sim.world_mut().apply(Command::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
        }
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
        println!("cistern_saves: {name}: pit {:.4}/{:.4} m3, {} cells (liner, kerb, lid), {} dug", w.m3, w.capacity_m3, bp.cells.len(), bp.dig.len());
        let dir = out.join(name);
        std::fs::create_dir_all(&dir)?;
        saved::save(&dir, sim.world(), sim.flora(), sim.fauna(), 0).map_err(anyhow::Error::msg)?;
    }
    // The draw hatch's top: the water is seen through it.
    let k = FaunaConfig::default().settlement;
    let inner = (k.cistern.inner_x, k.cistern.inner_z);
    let hatch = blueprints::cistern_hatch(&k, origin, &VoxelConfig { width: W, height: H, depth: D, voxel_m: V, ..VoxelConfig::default() }).ok_or_else(|| anyhow::anyhow!("no hatch"))?;
    let focus = [hatch[0] as f32 + 0.5, hatch[1] as f32 + 1.0, hatch[2] as f32 + 0.5];
    let opening = 2.0 * OPENING_EYE * (0.5 * FOV_Y_DEG).to_radians().tan() * 16.0 / 9.0;
    let close = 4.0 * (inner.0.max(inner.1) + 2) as f32;
    let shots = serde_json::json!({
        "opening": { "focus": focus, "yaw_deg": 45.0, "pitch_deg": 45.0, "across": opening, "perspective": true },
        "close": { "focus": focus, "yaw_deg": 45.0, "pitch_deg": 45.0, "across": close, "perspective": true },
        // CISTERN-3: straight down the one-cell hatch (at 45 degrees a 12.5 cm hole shows its
        // water only a cell down), closer still.
        "hatch": { "focus": focus, "yaw_deg": 45.0, "pitch_deg": 80.0, "across": 0.5 * close, "perspective": true },
    });
    std::fs::write(out.join("shots.json"), serde_json::to_string_pretty(&shots)?)?;
    Ok(())
}
