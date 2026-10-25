//! WRAP-TERRAIN stills (2026-10-23): today's terrarium on a torus, ending in its scarp, drawn
//! headless (never a window) on the free camera's app look, for Wrysk to judge the scarp.
//!
//! `torus_stills OUT CONFIG SEED [W H]`
//!
//! Founds `CONFIG` (a torus preset: `config/desktop/terrarium-512.toml`) at `SEED` and draws:
//! - `overview`: the whole world from above, the scarp across its middle (`scarp_row`);
//! - `scarp`: the scarp's face from the lowland at its foot;
//! - `seam-x`: looking down the `x` seam (column 0), which the renderer already laps;
//! - `seam-z`: looking down the `z` seam, on the world's terrain rolled half a world in `z` so
//!   the seam is in the middle of the array (this branch's renderer does not lap `z` yet,
//!   WRAP-RENDER's package): terrain and water only, no plants or animals.
//!
//! Writes `OUT/<view>.png`, `OUT/labels.tsv` (file, label) and `OUT/stills.txt`.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, RenderCore, SunPath};
use cubarium_voxel_sim::{Sim, SimConfig};

const FOV: f32 = 35.0;

struct View {
    name: &'static str,
    label: String,
    camera: CoreCamera,
}

fn stage(sink: &mut VoxelGpuSink, sim: &Sim) -> Result<()> {
    loop {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !sink.light_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    sink.set_clock(sim.world().tick(), 0.0);
    sink.render()
}

/// Draw `views` of `sim`, each settled over a few frames, into `out`.
fn draw(cfg: &VoxelConfig, sim: &Sim, views: &[View], size: (u32, u32), out: &std::path::Path, log: &mut String) -> Result<()> {
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(
        cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(cfg), ..VoxelGpuSinkOptions::default() },
    )?;
    stage(&mut sink, sim)?;
    stage(&mut sink, sim)?;
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let mut look = free_cam::app_look();
    look.sun = SunPath::March;
    let (gpu, renderer) = sink.renderer_parts();
    core.sync_meshes(gpu, renderer, sink.cells())?;
    log.push_str(&format!("device {}\n", gpu.name));
    for v in views {
        let view = v.camera.view(size);
        let mut rgba = Vec::new();
        for _ in 0..6 {
            rgba = core.render(gpu, renderer, &view, look, size)?.0;
        }
        cubarium_gpu::target::write_png(&out.join(format!("{}.png", v.name)), size.0, size.1, &rgba)?;
        log.push_str(&format!("{}: focus {:?} yaw {} pitch {}\n", v.name, v.camera.focus, v.camera.yaw_deg, v.camera.pitch_deg));
    }
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("torus_stills OUT CONFIG SEED [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let seed: u64 = a[2].parse()?;
    let size = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (1920u32, 1080u32),
    };
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(&out)?;
    let t0 = Instant::now();
    let params = params_of(&cfg, &[])?;
    let founded = found_habitat(
        &cfg.sim.world,
        &LayerConfig::new(&params, cfg.sim.world.voxel_m),
        cubarium_voxel_fauna::FaunaConfig::default().founder_counts(),
        Seeds::from(seed),
        false,
    );
    let mut log = format!("founded {} seed {seed} in {:.1} s\n", config.display(), t0.elapsed().as_secs_f64());
    let world = founded.world;
    let c = world.config().clone();
    if !c.topology.wraps_z() {
        bail!("{} is not a torus", config.display());
    }
    let (w, d) = (c.width as f32, c.depth as f32);
    let s = cubarium_voxel::terrarium::scarp_row(&c) as f32;
    let top = |x: u32, z: u32| world.view().surface_y(i64::from(x), z).unwrap_or(0) as f32;
    // The scarp's crest and foot along its length, for the face's framing height.
    let crest = (0..c.width).map(|x| top(x, s as u32 - 1)).sum::<f32>() / w;
    let foot = (0..c.width).map(|x| top(x, s as u32)).sum::<f32>() / w;
    log.push_str(&format!("scarp at rows {}|{}: mean crest {crest:.0}, mean foot {foot:.0} voxels\n", s - 1.0, s));
    let cam = |f: [f32; 3], yaw: f32, pitch: f32, across: f32| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    // Yaw 0 looks toward +z; the scarp's face looks toward +z (its foot is the next lap's
    // lowland, at the larger rows), so it is seen looking back, near yaw 180.
    let views = [
        View { name: "overview", label: "torus 512x512: overview, the scarp across the middle".into(), camera: cam([w * 0.5, 20.0, d * 0.5], 30.0, 45.0, w.max(d) * 1.1) },
        View { name: "scarp", label: "the scarp from the lowland at its foot".into(), camera: cam([w * 0.5, (crest + foot) * 0.5, s], 200.0, 22.0, 220.0) },
        View { name: "seam-x", label: "looking down the x seam (column 0) from the lowland".into(), camera: cam([0.0, foot + 4.0, s + 40.0], 180.0, 28.0, 180.0) },
    ];
    let sim = Sim::new(world.clone(), founded.flora, founded.fauna, SimConfig::with_threads(8), None);
    draw(&cfg, &sim, &views, size, &out, &mut log)?;
    drop(sim);

    // The z seam, rolled into the middle of the array: terrain and water only.
    let rolled = cubarium_voxel::fixture::rolled(&world, 0, i64::from(c.depth / 2));
    let flora = cubarium_voxel_flora::Flora::new(cubarium_voxel_flora::FloraConfig::default());
    let fauna = cubarium_voxel_fauna::Fauna::new(cubarium_voxel_fauna::FaunaConfig::default());
    let sim = Sim::new(rolled, flora, fauna, SimConfig::with_threads(8), None);
    let seam = [View {
        name: "seam-z",
        label: "looking down the z seam (row 0 | row 511, rolled to the middle): terrain and water only".into(),
        camera: cam([w * 0.5, foot + 4.0, d * 0.5], 90.0, 28.0, 180.0),
    }];
    draw(&cfg, &sim, &seam, size, &out, &mut log)?;

    let labels: String = views.iter().chain(&seam).map(|v| format!("{}.png\t{}\n", v.name, v.label)).collect();
    std::fs::write(out.join("labels.tsv"), labels)?;
    log.push_str(&format!("done in {:.1} s\n", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("stills.txt"), log)?;
    Ok(())
}
