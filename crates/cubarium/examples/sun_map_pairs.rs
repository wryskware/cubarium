//! SUN-MAP-JOIN (2026-11-30): the world sun map off and on, the same frame, for Wrysk's look
//! decision (STEP4-SCOPE section 6, question 1), and its counts. Headless (never a window).
//! Built only with `--features rtx`.
//!
//! `sun_map_pairs OUT CONFIG SAVE [W H]`
//!
//! Views of the save on the app's whole look (`free_cam::app_look()`; the hardware sun where
//! the device has ray queries): `near` (40 voxels across), `far` (the world across) and
//! `low-sun` (the near view under a sun 12 degrees up). Per view:
//! - the switch off: four frames, then one counted;
//! - the switch on: frames until the map holds its whole window (`sun_map_settled`), then
//!   one counted at rest (the map's tiles rebuilt that frame, by cause: zero at rest);
//! - one edit: the column under the view's focus marked changed (`update_tiles`, as a dig
//!   is) and one counted frame (the tiles that edit rebuilt);
//! - the pictures: pixels that differ between off and on, and the largest channel step.
//!
//! Counts, no timings. Writes `OUT/<view>-off.png`, `OUT/<view>-on.png`, `OUT/counts.txt`.
//! `SUN_PAIRS_VIEWS=near,far` draws only the views named.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, RenderCore, SkyLook, SunPath, TerrainChange, TileBox, WorkCounts};
use cubarium_voxel_sim::{Sim, SimConfig};

const FOV: f32 = 35.0;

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

fn reads(c: &WorkCounts) -> String {
    let r = c.sun_map_read;
    let pass = |name: &str, asks: u32, mapped: u32| {
        let share = if asks > 0 { 100.0 * f64::from(mapped) / f64::from(asks) } else { 0.0 };
        format!("{name} {mapped} of {asks} answered by the map ({share:.1} %), {} rays cast", asks - mapped)
    };
    format!(
        "{}; {}; {}",
        pass("terrain first pass", r.shade_asks, r.shade_mapped),
        pass("terrain second pass", r.extra_asks, r.extra_mapped),
        pass("plants", r.plant_asks, r.plant_mapped)
    )
}

/// SUN-MAP-SHARE: the asks of each pass the map was unsure of, by why and by what the ray
/// then found, as shares of the pass's asks.
fn whys(c: &WorkCounts) -> String {
    use cubarium_gpu::wgpu_backend::render_core::SunMapReads;
    let r = c.sun_map_read;
    let mut s = String::new();
    for (name, asks, why) in [("terrain first pass", r.shade_asks, r.shade_why), ("terrain second pass", r.extra_asks, r.extra_why), ("plants", r.plant_asks, r.plant_why)] {
        if asks == 0 {
            continue;
        }
        s.push_str(&format!("  on: {name}: unsure of {} of {asks}:\n", why.iter().sum::<u32>()));
        for (n, what) in why.iter().zip(SunMapReads::WHY) {
            s.push_str(&format!("    {n:>9} ({:5.2} %) {what}\n", 100.0 * f64::from(*n) / f64::from(asks)));
        }
    }
    s.trim_end().to_string()
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("sun_map_pairs OUT CONFIG SAVE [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let size = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (1920u32, 1080u32),
    };
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(&out)?;
    let mut log = String::new();
    let mut note = |s: String| {
        eprintln!("{s}");
        log.push_str(&s);
        log.push('\n');
    };
    // A sim save (`world.voxel`) or an app save (`hosted_vram`'s rule).
    let dir = Path::new(&a[2]);
    let (world, flora, fauna) = if dir.join("world.voxel").is_file() {
        let s = cubarium_voxel_sim::saved::load(dir, &[]).map_err(anyhow::Error::msg)?;
        (s.world, s.flora, s.fauna)
    } else {
        let s = cubarium_session::store::load_save(dir)?;
        (s.world, s.flora, s.fauna)
    };
    note(format!("loaded {}", a[2]));
    // The save's own world (its size and wrap), as the app adopts it.
    cfg.sim.world = world.config().clone();
    let sim = Sim::new(world, flora, fauna, SimConfig::with_threads(8), None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(&cfg), ..VoxelGpuSinkOptions::default() },
    )?;
    stage(&mut sink, &sim)?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let mut app = free_cam::app_look();
    // `SUN_PAIRS_MARCH=1`: the march's sun everywhere (the map's own cell rules), so the pair
    // shows the map's differences alone, not the hardware ray's against the march's.
    let march = std::env::var_os("SUN_PAIRS_MARCH").as_deref() == Some(std::ffi::OsStr::new("1"));
    {
        let (gpu, renderer) = sink.renderer_parts();
        core.sync_meshes(gpu, renderer, sink.cells())?;
        if gpu.ray_queries() && !march {
            let pipes = RtxPipelines::build(gpu, core.mesh_pipelines())?;
            core.set_hardware_sun(gpu, pipes)?;
        } else {
            app.sun = SunPath::March;
        }
    }
    let (wf, df) = (p.width as f32, p.depth as f32);
    // The focus on the ground at the world's middle column (its highest non-air cell).
    // The near views' focus: the plant stand nearest the world's middle whose ground is dry
    // (a forest floor, not the lake's bed); the world's middle when there is none.
    let wv = sim.world().view();
    let top = |x: u32, z: u32| (0..p.height).rev().find(|&y| wv.material_at(i64::from(x), y, z) != cubarium_voxel::Material::Air).unwrap_or(0);
    let flora = sim.flora().view();
    let (cx, cz) = flora
        .stands
        .iter()
        .map(|s| (s.site.x as u32 % p.width, (s.site.z as u32).min(p.depth - 1)))
        .filter(|&(x, z)| wv.free_at(i64::from(x), top(x, z) + 1, z) == 0.0)
        .min_by_key(|&(x, z)| (i64::from(x) - i64::from(p.width / 2)).pow(2) + (i64::from(z) - i64::from(p.depth / 2)).pow(2))
        .unwrap_or((p.width / 2, p.depth / 2));
    let ground = (0..p.height).rev().find(|&y| wv.material_at(i64::from(cx), y, cz) != cubarium_voxel::Material::Air).unwrap_or(0);
    let centre = [cx as f32 + 0.5, ground as f32 + 1.0, cz as f32 + 0.5];
    let near = CoreCamera::framing(centre, 30.0, 35.0, FOV, 40.0, size);
    let far = CoreCamera::framing(centre, 30.0, 40.0, FOV, wf.max(df) * 1.1, size);
    let low = sink.renderer_parts().1.sun_direction();
    // A high sun for the near and far views: a clear noon 55 degrees up (STEP4-SCOPE's
    // default sun); the low-sun view keeps the save's own. The weather is set on the renderer
    // and the clock jumped well past its ease, so the look takes it at once.
    let tick = sim.world().tick();
    let noon = cubarium_gpu::weather::Weather { sun_elevation: 55f32.to_radians(), ..cubarium_gpu::weather::Weather::CLEAR_NOON };
    note(format!("world {}x{}x{}, picture {}x{}, the near focus at the stand ({cx}, {ground}, {cz}); the save's sun {low:?}", p.width, p.height, p.depth, size.0, size.1));
    let fine_off = core.fine_sun_bytes();
    // `SUN_PAIRS_VIEWS=near,far`: only those views (each keeps its own clock), the counts then
    // in `counts-<views>.txt`.
    let only = std::env::var("SUN_PAIRS_VIEWS").ok();
    for (i, (name, camera, high)) in [("near", &near, true), ("far", &far, true), ("low-sun", &near, false)].into_iter().enumerate() {
        if only.as_ref().is_some_and(|o| !o.split(',').any(|v| v == name)) {
            continue;
        }
        if high {
            sink.renderer_mut().set_weather(noon);
        } else {
            stage(&mut sink, &sim)?;
        }
        sink.set_clock(tick + 20 * 600 * (i as u64 + 1), 0.0);
        sink.render()?;
        core.set_sky(SkyLook::for_camera(camera));
        let v = camera.view(size);
        let (gpu, renderer) = sink.renderer_parts();
        note(format!("{name}: sun {:?} ({:.1} degrees up), sun path {:?}", renderer.sun_direction(), renderer.sun_direction()[1].asin().to_degrees(), app.sun));
        let look_off = CoreLook { sun_map: false, ..app };
        let look_on = CoreLook { sun_map: true, ..app };
        for _ in 0..4 {
            core.render(gpu, renderer, &v, look_off, size)?;
        }
        core.set_counting(gpu, true);
        core.reset_history();
        let (off, _) = core.render(gpu, renderer, &v, look_off, size)?;
        let c = core.work_counts(gpu)?;
        note(format!("  off: sun rays: terrain first pass {}, second pass {}, plants {}; device bytes of rcExtra and the fine sun {}; the hardware sun drawn {}", c.shade_suns, c.extra_suns, c.plant_suns, core.fine_sun_bytes(), core.hardware_sun_drawn()));
        let mut frames = 0;
        while core.sun_map_settled() != Some(true) {
            core.render(gpu, renderer, &v, look_on, size)?;
            frames += 1;
            if frames > 200 {
                bail!("{name}: the map did not settle in 200 frames");
            }
        }
        core.reset_history();
        let (on, _) = core.render(gpu, renderer, &v, look_on, size)?;
        let c = core.work_counts(gpu)?;
        note(format!("  on: settled after {frames} frames; at rest the map rebuilt {:?}", c.sun_map));
        note(format!("  on: sun rays (asks cast): terrain first pass {}, second pass {}, plants {}", c.shade_suns, c.extra_suns, c.plant_suns));
        note(format!("  on: {}", reads(&c)));
        note(whys(&c));
        if let Some([all, hits, first, second, never]) = core.sun_map_texels(gpu)? {
            note(format!("  on: the map's {all} texels: {hits} lines meet a whole caster; clear in front of the landing plane {}, only beside an inner corner {} and {} (first and second other axis), nothing known clear {never}", all - first - second - never, first, second));
        }
        note(format!("  on: device bytes of rcExtra and the fine sun {} (+{} for the world map)", core.fine_sun_bytes(), core.fine_sun_bytes() - fine_off));
        let focus = [camera.focus[0].rem_euclid(wf) as u32, camera.focus[2].rem_euclid(df) as u32];
        core.update_tiles_with(gpu, &[TileBox { x: focus[0]..focus[0] + 1, z: focus[1]..focus[1] + 1 }], TerrainChange::Unknown)?;
        core.render(gpu, renderer, &v, look_on, size)?;
        let c = core.work_counts(gpu)?;
        note(format!("  one edit (the column at {focus:?}): the next frame rebuilt {:?}", c.sun_map));
        core.set_counting(gpu, false);
        let differing = off.chunks_exact(4).zip(on.chunks_exact(4)).filter(|(a, b)| a[..3] != b[..3]).count();
        let largest = off.chunks_exact(4).zip(on.chunks_exact(4)).map(|(a, b)| (0..3).map(|i| a[i].abs_diff(b[i])).max().unwrap()).max().unwrap_or(0);
        note(format!("  pictures: {differing} of {} pixels differ between off and on, largest channel step {largest}", size.0 * size.1));
        cubarium_gpu::target::write_png(&out.join(format!("{name}-off.png")), size.0, size.1, &off)?;
        cubarium_gpu::target::write_png(&out.join(format!("{name}-on.png")), size.0, size.1, &on)?;
        // Back to the off state for the next view's first frames.
        core.render(gpu, renderer, &v, look_off, size)?;
    }
    std::fs::write(out.join(only.map_or("counts.txt".into(), |o| format!("counts-{o}.txt"))), &log)?;
    Ok(())
}
