//! SKY-CUT check (2026-10-20), headless (never a window): the slicer's sky fan cast once per
//! cell (`render_core::skycut`) against the per-pixel fan it replaces, on both primaries (the
//! render core's rays and the mesh raster at 4x, as the core's primary and on its own), at the
//! bake-off's b-slice view.
//!
//! `sky_cut_check OUT CONFIG WORLD FX FY FZ [W H]`
//!
//! WORLD is a `cubarium_voxel_sim::saved` world; (FX, FY, FZ) the focus voxel (the bake-off's
//! study focus; the slicer sits four levels under it). Writes `OUT/sky-cut.txt` (pixels that
//! differ, frame times, rebuild times per slicer step and per dig) and `OUT/panels/*.png`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::mesh_core::MeshCore;
use cubarium_gpu::wgpu_backend::render_core::skycut::SkyCut;
use cubarium_gpu::wgpu_backend::render_core::{
    Antialias, CoreCamera, CoreLook, CoreView, DEFAULT_THRESHOLD, EdgeRules, MESH_4X, Primary, RenderCore, StreamLook, SunPath, TileBox,
};
use cubarium_voxel_sim::{Sim, SimConfig};

/// The picture's size: 1920x1080 unless `W H` follow the focus (a small run first).
static SIZE: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();

fn size() -> (u32, u32) {
    *SIZE.get_or_init(|| (1920, 1080))
}
const FOV: f32 = 35.0;
const RUNS: usize = 5;

/// The bake-off's terrain-alone look (both primaries draw it).
const TERRAIN: CoreLook = CoreLook {
    plan: cubarium_gpu::wgpu_backend::render_core::plan::PlanLook::NORMAL,
    primary: Primary::Ray,
    edges: EdgeRules::Fixed,
    stamped: false,
    haze: true,
    aa: Antialias::Adaptive { threshold: DEFAULT_THRESHOLD },
    skip: true,
    life: false,
    water: false,
    water_smooth: false,
    stream: StreamLook::Flat,
    water_screen: None,
    water_weather: None,
    sun: SunPath::March,
    // The cached sun map's knobs at their defaults (these looks march the sun: unused here).
    shadow_growth_steps: 4,
    shadow_index_pages_per_frame: 512,
    shadow_tile_texels: 128,
    shadow_tiles_per_frame: 8,
    shadow_drift_texels: 4.,
    capture_day: None,
    shadow_ground_mask: 20,
    shadow_hold_tiles: true,
    shadow_swap_painted: false,
    figure_sun: cubarium_gpu::wgpu_backend::render_core::FigureSun::March,
    ..CoreLook::defaults()
};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// Pixels whose RGB differ at all, and the largest channel difference.
fn differ(a: &[u8], b: &[u8]) -> (usize, u8) {
    let mut n = 0;
    let mut m = 0u8;
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let d = (0..3).map(|i| p[i].abs_diff(q[i])).max().unwrap();
        n += usize::from(d > 0);
        m = m.max(d);
    }
    (n, m)
}

struct Out {
    dir: PathBuf,
    log: String,
}

impl Out {
    fn note(&mut self, s: String) {
        eprintln!("{s}");
        self.log.push_str(&s);
        self.log.push('\n');
    }
    fn png(&self, name: &str, rgba: &[u8]) -> Result<()> {
        cubarium_gpu::target::write_png(&self.dir.join("panels").join(format!("{name}.png")), size().0, size().1, rgba)
    }
}

/// A primary under test: one picture and its frame time (ms), the cache's rebuild (if any)
/// recorded ahead of it.
trait Draw {
    fn draw(&mut self, sink: &VoxelGpuSink, view: &CoreView) -> Result<(Vec<u8>, f64)>;
}

struct Core<'a>(&'a mut RenderCore, CoreLook);
impl Draw for Core<'_> {
    fn draw(&mut self, sink: &VoxelGpuSink, view: &CoreView) -> Result<(Vec<u8>, f64)> {
        let (gpu, renderer) = sink.renderer_parts();
        self.0.reset_history();
        let (rgba, t) = self.0.render(gpu, renderer, view, self.1, size())?;
        Ok((rgba, t.map_or(f64::NAN, |t| t.frame())))
    }
}

struct Mesh<'a>(&'a mut MeshCore);
impl Draw for Mesh<'_> {
    fn draw(&mut self, sink: &VoxelGpuSink, view: &CoreView) -> Result<(Vec<u8>, f64)> {
        let (gpu, renderer) = sink.renderer_parts();
        self.0.reset_history();
        let (rgba, t) = self.0.render(gpu, renderer, view, TERRAIN, 4, true, size())?;
        Ok((rgba, t.map_or(f64::NAN, |t| t.total())))
    }
}

/// The per-pixel fan against the cache on one primary: pictures, steady times, the rebuild.
fn arm(out: &mut Out, sink: &VoxelGpuSink, cut: &SkyCut, p: &mut dyn Draw, name: &str, view: &CoreView) -> Result<()> {
    let (gpu, _) = sink.renderer_parts();
    let steady = |p: &mut dyn Draw| -> Result<(Vec<u8>, f64)> {
        let mut times = Vec::new();
        let mut last = Vec::new();
        for i in 0..RUNS + 2 {
            let (rgba, t) = p.draw(sink, view)?;
            if i >= 2 {
                times.push(t);
            }
            last = rgba;
        }
        Ok((last, median(times)))
    };
    cut.set_per_pixel(true);
    let (fan, fan_ms) = steady(p)?;
    cut.set_per_pixel(false);
    let before = cut.rebuilds();
    let (first, first_ms) = p.draw(sink, view)?;
    let rebuild = cut.last_rebuild_ms(gpu);
    let rebuilt = cut.rebuilds() - before;
    let (cached, cached_ms) = steady(p)?;
    let (n, m) = differ(&fan, &cached);
    let (n1, _) = differ(&fan, &first);
    out.note(format!(
        "{name}: cached vs per-pixel fan: {n} px differ (max {m}/255; the rebuild frame {n1} px); frame {cached_ms:.2} ms cached vs {fan_ms:.2} ms per-pixel (median of {RUNS}); rebuild frame {first_ms:.2} ms, {rebuilt} rebuild(s), rebuild {} ms GPU",
        rebuild.map_or("n/a".into(), |r| format!("{r:.2}"))
    ));
    out.png(&format!("{name}-per-pixel"), &fan)?;
    out.png(&format!("{name}-cached"), &cached)?;
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 6 {
        bail!("sky_cut_check OUT CONFIG WORLD FX FY FZ");
    }
    let dir = PathBuf::from(&a[0]);
    std::fs::create_dir_all(dir.join("panels"))?;
    let mut out = Out { dir: dir.clone(), log: String::new() };
    let config = PathBuf::from(&a[1]);
    let focus: [f32; 3] = [a[3].parse()?, a[4].parse()?, a[5].parse()?];
    if a.len() >= 8 {
        SIZE.set((a[6].parse()?, a[7].parse()?)).ok();
    }
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let cfg: VoxelConfig = toml::Value::Table(text.parse::<toml::Table>()?).try_into()?;
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let mut vol = VoxelGpuSink::new(
        &cfg,
        Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    loop {
        if !vol.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !vol.light_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    vol.set_clock(sim.world().tick(), 0.0);
    vol.render()?;
    let p = vol.params();
    out.note(format!("world {}x{}x{}, device {}", p.width, p.height, p.depth, vol.renderer_parts().0.name));
    let (mut core, mut mesh) = {
        let (gpu, renderer) = vol.renderer_parts();
        let core = RenderCore::new(gpu, renderer)?;
        let mesh = MeshCore::new(gpu, renderer, core.bricks(), core.sky_cut())?;
        (core, mesh)
    };

    let mut cam = CoreCamera::framing(focus, 35.0, 35.0, FOV, 120.0, size());
    let level = focus[1] as i32 - 4;
    cam.set_slice(Some(level));
    let view = cam.view(size());
    out.note(format!("b-slice: focus {focus:?}, slicer at level {level}"));
    let cut = core.sky_cut().clone();
    arm(&mut out, &vol, &cut, &mut Core(&mut core, TERRAIN), "core-terrain", &view)?;
    arm(&mut out, &vol, &cut, &mut Core(&mut core, CoreLook::default()), "core-all", &view)?;
    // MESH-PRIMARY: the mesh raster as the core's primary (the core's camera block), then
    // the mesh core drawn on its own (its own camera block).
    arm(&mut out, &vol, &cut, &mut Core(&mut core, CoreLook { primary: MESH_4X, ..TERRAIN }), "core-mesh4x-terrain", &view)?;
    arm(&mut out, &vol, &cut, &mut Core(&mut core, CoreLook { primary: MESH_4X, ..CoreLook::default() }), "core-mesh4x-all", &view)?;
    arm(&mut out, &vol, &cut, &mut Mesh(&mut mesh), "mesh4x-terrain", &view)?;

    // Rebuild per slicer step: each new level's first frame rebuilds.
    let (gpu, renderer) = vol.renderer_parts();
    let mut steps = Vec::new();
    for l in (level - 8..=level + 8).step_by(2) {
        cam.set_slice(Some(l));
        core.render(gpu, renderer, &cam.view(size()), TERRAIN, size())?;
        steps.push((l, core.sky_cut().last_rebuild_ms(gpu).unwrap_or(f64::NAN)));
    }
    out.note(format!(
        "rebuild per slicer step (level: ms GPU): {}; median {:.2} ms",
        steps.iter().map(|(l, t)| format!("{l}: {t:.2}")).collect::<Vec<_>>().join(", "),
        median(steps.iter().map(|s| s.1).collect())
    ));
    // A dig under the cut: one dirty 16x16 tile, then the next frame rebuilds.
    cam.set_slice(Some(level));
    let mut digs = Vec::new();
    for i in 0..5u32 {
        let x = focus[0] as u32 + 16 * i;
        let z = (focus[2] as u32).min(p.depth - 16);
        core.update_tiles(gpu, &[TileBox { x: x..x + 16, z: z..z + 16 }])?;
        core.render(gpu, renderer, &cam.view(size()), TERRAIN, size())?;
        digs.push(core.sky_cut().last_rebuild_ms(gpu).unwrap_or(f64::NAN));
    }
    out.note(format!("rebuild after a dirty tile (whole image): median {:.2} ms GPU of {:?}", median(digs.clone()), digs));
    std::fs::write(dir.join("sky-cut.txt"), &out.log)?;
    Ok(())
}
