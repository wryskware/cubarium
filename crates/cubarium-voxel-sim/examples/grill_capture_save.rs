//! Build a flat test yard with a finished fieldstone grill and an adult colonist for
//! hosted_capture. Writes the save to DIR/save and the two camera shots to DIR/shots.json.

use std::path::PathBuf;

use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_colony::{self as colony, BuildingKind, blueprints};
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::{Sim, SimConfig, edit::At, saved};

const VOXEL_M: f64 = 0.125;
const SPAN: u32 = 384;
const HEIGHT: u32 = 256;
const GROUND: u32 = 8;

fn main() -> anyhow::Result<()> {
    let out = PathBuf::from(std::env::args_os().nth(1).ok_or_else(|| anyhow::anyhow!("expected an output directory"))?);
    let config = Config { width: SPAN, depth: SPAN, height: HEIGHT, voxel_m: VOXEL_M, ..Config::default() };
    let mut world = World::empty(config);
    // Flat soil over rock, the same ground stack as the cistern fixture.
    for z in 0..SPAN {
        let row: Vec<_> = (1..=GROUND).flat_map(|y| {
            let material = if y <= 4 { Material::Rock } else { Material::Soil };
            (0..SPAN).map(move |x| CellEdit { x: x.into(), y, z, material })
        }).collect();
        world.apply_batch(&row);
    }
    let mut sim = Sim::new(
        world, Flora::new(Default::default()), Fauna::new(Default::default()),
        SimConfig { threads: 1, overlap: false, water_every: 1 }, None,
    );
    let [x, y, z] = [SPAN / 2 - 2, GROUND, SPAN / 2 - 2];
    let origin = [x, y, z];
    let mut bp = blueprints::plan(sim.fauna().config(), BuildingKind::Grill, origin, &sim.world().view());
    let ring: Vec<_> = bp.cells.iter_mut().map(|site| {
        site.built = true;
        let [x, y, z] = site.cell;
        CellEdit { x: x.into(), y, z, material: site.material }
    }).collect();
    sim.world_mut().apply_batch(&ring);
    let grill = colony::place_building(sim.fauna_mut(), bp.kind, bp.origin, bp.cells, 0.0).map_err(anyhow::Error::msg)?;
    let cook = sim.spawn_colonist(At::Face { x: x + 2, y, z: z - 4 }, 0.0).map_err(anyhow::Error::msg)?;
    let marks = colony::marks::of(sim.fauna().ecs(), &sim.world().view());
    anyhow::ensure!(marks.standing.iter().any(|b| b.id == grill && b.built && b.cells.len() == 16), "the grill must be built");
    let save = out.join("save");
    std::fs::create_dir_all(&save)?;
    saved::save(&save, sim.world(), sim.flora(), sim.fauna(), 0).map_err(anyhow::Error::msg)?;
    println!("Built grill {grill} at {origin:?}, colonist {cook} beside it");

    // World 5 opens at 256 voxels of eye distance and a 35° vertical field of view.
    // Keep that zoom and aim the 45° app camera at the grill and colonist.
    let focus = [x as f32 + 2.5, (y + 4) as f32, z as f32 - 0.5];
    let opening = 2.0 * 256.0 * 17.5_f32.to_radians().tan() * 16.0 / 9.0;
    let shots = serde_json::json!({
        "opening": { "focus": focus, "yaw_deg": 45.0, "pitch_deg": 45.0, "across": opening, "perspective": true },
        "close": { "focus": focus, "yaw_deg": 45.0, "pitch_deg": 45.0, "across": 20.0, "perspective": true },
    });
    std::fs::write(out.join("shots.json"), serde_json::to_vec_pretty(&shots)?)?;
    Ok(())
}
