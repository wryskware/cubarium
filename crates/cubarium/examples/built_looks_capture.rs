//! MAT-BUILT look candidates (colony P1, 2026-10-22): a small test scene with a shelter of
//! built walls, a roof and two doors, drawn headless (never a window) by the free camera's
//! render core for every pairing of the three **interim** wall looks and the three
//! **interim** door looks (`[built] door`). WALL-MATERIALS: the walls are of the three wall
//! materials, each wearing its own candidate (row `wall<i>` is the shelter built of
//! `Material::WALLS[i]`: timber, stone, earth). None of them is decided.
//!
//! `built_looks_capture OUT [W H]` writes `OUT/panels/wall<i>-door<j>.png` (W x H, default
//! 640 x 360) and `OUT/panels.txt` (each panel's look names); `art/gen/tools/built_looks_sheet.py`
//! lays them out with labels into `OUT/wall-looks.png`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{BuiltConfig, Lighting, VoxelConfig};
use cubarium_gpu::voxel::BuiltLook;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, SunPath};
use cubarium_voxel::{CellEdit, Command, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};

/// The ground's top row: bedrock at 0, soil 1..=GROUND.
const GROUND: u32 = 3;

/// The test scene: soil over bedrock, a rock ridge at the back, a shelter (walls one voxel
/// thick and ten high, a roof, a doorway four wide and eight high in the front wall, a second
/// in the right-hand wall), a free-standing wall run beside it and a pool against its left
/// wall. A colonist is 8 voxels tall.
fn scene(c: &Config, wall: Material) -> World {
    let mut world = World::empty(c.clone());
    let mut edits = Vec::new();
    let mut put = |x: u32, y: u32, z: u32, material: Material| edits.push(CellEdit { x: i64::from(x), y, z, material });
    for z in 0..c.depth {
        for x in 0..c.width {
            put(x, 0, z, Material::Bedrock);
            for y in 1..=GROUND {
                put(x, y, z, Material::Soil);
            }
        }
    }
    // The ridge behind.
    for z in c.depth - 5..c.depth {
        for x in 0..c.width {
            let h = 4 + (x * 7 + z * 3) % 5;
            for y in GROUND + 1..GROUND + 1 + h {
                put(x, y, z, Material::Rock);
            }
        }
    }
    // The shelter: x 22..=41, z 10..=23, walls y 4..=13, the roof at y 14.
    let (x0, x1, z0, z1, top) = (22u32, 41u32, 10u32, 23u32, GROUND + 10);
    for x in x0..=x1 {
        for z in z0..=z1 {
            let edge = x == x0 || x == x1 || z == z0 || z == z1;
            if edge {
                for y in GROUND + 1..=top {
                    put(x, y, z, wall);
                }
            }
            put(x, top + 1, z, wall);
        }
    }
    // The front door: x 30..=33 in the wall z = z0, eight high, a lintel above.
    for x in 30..=33 {
        for y in GROUND + 1..=GROUND + 8 {
            put(x, y, z0, Material::Door);
        }
    }
    // The side door: z 15..=18 in the wall x = x1.
    for z in 15..=18 {
        for y in GROUND + 1..=GROUND + 8 {
            put(x1, y, z, Material::Door);
        }
    }
    // A free-standing wall run, six high, with a doorway in it.
    for x in 45..=60 {
        for y in GROUND + 1..=GROUND + 6 {
            put(x, y, 16, if (51..=53).contains(&x) { Material::Door } else { wall });
        }
    }
    world.apply_batch(&edits);
    // A shallow pool against the shelter's left wall: a door or a wall holds it.
    let full = c.voxel_volume();
    for z in 12..=20 {
        for x in 14..=20 {
            world.apply(Command::SetMaterial { x: i64::from(x), y: GROUND, z, material: Material::Air });
            world.apply(Command::AddWater { x: i64::from(x), y: GROUND, z, volume_m3: full * 0.9 });
        }
    }
    world
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    let Some(out) = a.first().map(PathBuf::from) else {
        bail!("built_looks_capture OUT [W H]");
    };
    let size = match (a.get(1), a.get(2)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (640u32, 360u32),
    };
    std::fs::create_dir_all(out.join("panels"))?;
    let c = Config { width: 72, height: 28, depth: 32, ..Config::default() };
    let (flora, fauna) = (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()));
    let look = CoreLook { sun: SunPath::March, ..CoreLook::four_samples() };
    let cam = CoreCamera::framing([34.0, 9.0, 16.0], 25.0, 28.0, free_cam::FOV_Y_DEG, 64.0, size);
    let view = cam.view(size);
    let mut list = String::new();
    for wall in 0..BuiltLook::WALL_LOOKS.len() as u32 {
        let world = scene(&c, Material::WALLS[wall as usize]);
        for door in 0..BuiltLook::DOOR_LOOKS.len() as u32 {
            let mut cfg = VoxelConfig {
                px_per_voxel: 4,
                textures: false,
                vine_tiles: false,
                lighting: Lighting::Lit,
                built: BuiltConfig { door },
                ..VoxelConfig::default()
            };
            cfg.sim.world = c.clone();
            cfg.light.volumetric = false;
            let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c)?;
            let mut sink = VoxelGpuSink::new(&cfg, proj, VoxelGpuSinkOptions { target: GpuTargetKind::Headless, ..VoxelGpuSinkOptions::default() })?;
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                if sink.stage_world(&world, &flora, &fauna) && !sink.light_pending() {
                    break;
                }
                if Instant::now() > deadline {
                    bail!("the scene and its sky plane were never staged");
                }
                sink.wait_sky(Duration::from_millis(20));
            }
            sink.set_clock(0, 0.0);
            let frame = sink.free_frame(&view, look, size, true)?;
            let name = format!("wall{wall}-door{door}.png");
            cubarium_gpu::target::write_png(&out.join("panels").join(&name), size.0, size.1, &frame.rgba).with_context(|| name.clone())?;
            list.push_str(&format!("{name}\t{}\t{}\n", BuiltLook::WALL_LOOKS[wall as usize], BuiltLook::DOOR_LOOKS[door as usize]));
            eprintln!("{name}: {} / {}", BuiltLook::WALL_LOOKS[wall as usize], BuiltLook::DOOR_LOOKS[door as usize]);
        }
    }
    std::fs::write(out.join("panels.txt"), list)?;
    Ok(())
}
