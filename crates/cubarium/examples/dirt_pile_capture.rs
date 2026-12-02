//! DIRT-PILE look check (2026-10-25): **a covered dirt pile beside a store** on a small flat
//! world, drawn headless (never a window) by the free camera's render core. The pile is the
//! colony's own: a colonist digs a patch of soil with its store beside it and a small marked
//! dump open; the dump fills first (uncovered: plain soil), then the colony places its pile
//! beside the store and heaps the rest on it at the pile knobs' slope. The cover's colour is a
//! **placeholder** (`present::PILE_COVER_SRGB`, flat, no pattern); the look is Wrysk's.
//!
//! `dirt_pile_capture OUT [W H]` writes `OUT/panels/<view>.png` (W x H, default 960 x 540) and
//! `OUT/panels.txt` (each panel's name and caption) and prints the pile's record;
//! `art/gen/runs/dirt-pile-2026-10-25/tools/sheet.py` lays them out with labels.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, SunPath};
use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_sim::colony;
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

/// The ground's top row: bedrock at 0, rock below, two rows of soil on top.
const GROUND: u32 = 4;
const V: f64 = 0.125;

fn world(c: &Config) -> World {
    let mut world = World::empty(c.clone());
    let mut edits = Vec::new();
    for z in 0..c.depth {
        for x in 0..c.width {
            edits.push(CellEdit { x: i64::from(x), y: 0, z, material: Material::Bedrock });
            for y in 1..=GROUND {
                edits.push(CellEdit { x: i64::from(x), y, z, material: if y + 1 >= GROUND { Material::Soil } else { Material::Rock } });
            }
        }
    }
    world.apply_batch(&edits);
    world
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    let Some(out) = a.first().map(PathBuf::from) else {
        bail!("dirt_pile_capture OUT [W H]");
    };
    let size = match (a.get(1), a.get(2)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (960u32, 540u32),
    };
    std::fs::create_dir_all(out.join("panels"))?;
    let c = Config {
        width: 64,
        height: 24,
        depth: 48,
        voxel_m: V,
        rain_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..Config::default()
    };
    // Quick work so the picture is minutes of sim, not hours; the pile's own knobs as shipped.
    let mut fc = FaunaConfig::default();
    let s = &mut fc.settlement;
    s.edit_period_s = 0.05;
    s.dig.dig_soil_s = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.load_cells = 8;
    s.pile.take_s = 0.05;
    let pile = s.pile;
    let mut sim = Sim::new(world(&c), Flora::new(FloraConfig::default()), Fauna::new(fc), SimConfig { threads: 4, overlap: false, water_every: 1 }, None);
    let id = sim.spawn_colonist(At::Face { x: 40, y: GROUND, z: 24 }, 0.0).map_err(anyhow::Error::msg)?;
    let store_col = (22u32, 24u32);
    colony::place_store(sim.fauna_mut(), [(f64::from(store_col.0) + 0.5) * V, f64::from(GROUND + 1) * V, (f64::from(store_col.1) + 0.5) * V], V, 1000.0).map_err(anyhow::Error::msg)?;
    // A small dump (uncovered: dumped soil is plain soil) and a patch of soil to dig, two cells
    // deep (240 cells: the dump's 9, the rest heaped on the pile).
    let dump: Vec<[u32; 3]> = (0..3).flat_map(|z| (0..3).map(move |x| [44 + x, GROUND + 1, 36 + z])).collect();
    colony::jobs::dig::designate_dump(sim.fauna_mut(), dump).map_err(anyhow::Error::msg)?;
    let digs: Vec<[u32; 3]> = (0..2).flat_map(|d| (0..12).flat_map(move |z| (0..10).map(move |x| [44 + x, GROUND - d, 8 + z]))).collect();
    colony::jobs::dig::designate_dig(sim.fauna_mut(), digs.clone()).map_err(anyhow::Error::msg)?;
    let start = Instant::now();
    let mut ticks = 0u64;
    loop {
        sim.step();
        ticks += 1;
        let dug = digs.iter().all(|&q| sim.world().view().material_at(i64::from(q[0]), q[1], q[2]) == Material::Air);
        let idle = colony::colonist(sim.fauna(), id).is_some_and(|(_, j, c, _)| j.kind == colony::JobKind::Idle && c.load.is_none());
        if dug && idle {
            break;
        }
        if start.elapsed() > Duration::from_secs(600) {
            bail!("the patch was not dug out in 10 minutes ({ticks} ticks)");
        }
    }
    let state = colony::state(sim.fauna());
    let Some(p) = state.piles.list.first().cloned() else { bail!("no pile was placed") };
    let piled = state.buildings.get(p.building).map_or(0, |b| b.cells.len());
    let loose: u32 = state.items.0.iter().filter_map(|i| i.stock.stock.cell_count()).filter(|(m, _)| *m == Material::Soil).map(|(_, n)| n).sum();
    let report = format!(
        "ticks {ticks}; piles {}; first pile {} at corner {:?}, {} x {} cells, rise {}, {piled}/{} cells piled; loose soil {loose} cells; store at column {:?}; knobs {:?}\n",
        state.piles.list.len(),
        p.id,
        p.origin,
        p.cols,
        p.cols,
        p.rise,
        p.capacity(),
        store_col,
        pile
    );
    eprint!("{report}");
    std::fs::write(out.join("report.txt"), &report)?;

    let mut cfg = VoxelConfig { px_per_voxel: 4, textures: false, vine_tiles: false, lighting: Lighting::Lit, ..VoxelConfig::default() };
    cfg.sim.world = c.clone();
    cfg.light.volumetric = false;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c)?;
    let mut sink = VoxelGpuSink::new(&cfg, proj, VoxelGpuSinkOptions { target: GpuTargetKind::Headless, ..VoxelGpuSinkOptions::default() })?;
    let (w, f, fa) = sim.layers();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if sink.stage_world(w, f, fa) && !sink.light_pending() {
            break;
        }
        if Instant::now() > deadline {
            bail!("the scene and its sky plane were never staged");
        }
        sink.wait_sky(Duration::from_millis(20));
    }
    sink.set_clock(0, 0.0);
    let look = CoreLook { sun: SunPath::March, ..CoreLook::four_samples() };
    let centre = [f64::from(p.origin[0]) + f64::from(p.cols) / 2.0, f64::from(p.origin[1]) + 1.0, f64::from(p.origin[2]) + f64::from(p.cols) / 2.0];
    let mid = [(centre[0] + 46.0) / 2.0, centre[1], (centre[2] + 24.0) / 2.0];
    let views: [(&str, [f64; 3], f32, f32, f32, &str); 3] = [
        ("near", centre, 30.0, 30.0, 34.0, "the covered pile, near (store at its side)"),
        ("above", centre, 10.0, 62.0, 34.0, "the covered pile from above: the heap's steps"),
        ("wide", mid, 25.0, 38.0, 70.0, "pile (covered), dump (uncovered soil), dug patch"),
    ];
    let mut list = String::new();
    for (name, focus, yaw, pitch, across, caption) in views {
        let cam = CoreCamera::framing([focus[0] as f32, focus[1] as f32, focus[2] as f32], yaw, pitch, free_cam::FOV_Y_DEG, across, size);
        let frame = sink.free_frame(&cam.view(size), look, size, true)?;
        let file = format!("{name}.png");
        cubarium_gpu::target::write_png(&out.join("panels").join(&file), size.0, size.1, &frame.rgba).with_context(|| file.clone())?;
        list.push_str(&format!("{file}\t{caption}\n"));
        eprintln!("{file}: {caption}");
    }
    std::fs::write(out.join("panels.txt"), list)?;
    Ok(())
}
