//! FREE-WATER captures (2026-10-23): the app's free-camera look (`free_cam::app_look`: the
//! mesh primary at 4x, the falling-water sheet, the sun traced in hardware) through the
//! render core, headless (never a window), on one saved world, so two builds' pictures can be
//! compared byte for byte and their water passes timed. Built only with `--features rtx`.
//!
//! `free_water_capture OUT CONFIG SAVE [W H]`
//!
//! - SAVE is a state directory (`cubarium_voxel_sim::saved`); when it holds no world, the
//!   world is founded from CONFIG (seed `FWC_SEED`, default 5), stepped `FWC_FOUND_TICKS`
//!   ticks (default 1200, so the water runs) and saved there first: the first arm founds it,
//!   the others load it.
//! - Views: `whole` (the world across, as the free camera's reset frames it), `half` (the
//!   same zoomed in to half), `lake` (a close-up at the deepest water), `low` (the lake from
//!   low). Each drawn at two clock phases (`p0`: the save's tick; `p1`: 7.5 ticks on, the
//!   flow and its foam moved), three frames each with the same history, the last written
//!   lossless to `OUT/frames/<view>-<phase>.png`.
//! - GPU times of each view (median of 5, after 2): `OUT/times.txt`, the water's split
//!   (build, raster, every-pixel shade with the copies, listed pixels' pass) and its counts.
//! - `FWC_CAP=1` (CAP-4K, a report): at `whole` and `half`, RC-LOD's cap at `under_px` 1 (the
//!   default) and 2 against no cap, mean, p99 and max |a - b| of 255 and the times:
//!   `OUT/cap.txt`, `OUT/cap/<view>-{off,u1,u2}.png`.
//!
//! - `FWC_EXTRA=1` (WATER-EXTRA, a report, after the times): per view, one counted frame's
//!   reasons pixels went to the water's extra pass and its work a pixel, then the extra pass
//!   timed with its probes (at once returned, no mirror rays, no full floor shades, neither):
//!   `OUT/extra.txt`.
//!
//! - `FWC_WATERS=today,calm,lake,lively` (WATER-V2): each view's frames and times for each
//!   water in the list (`today`: today's traced water; the others the screen water's presets),
//!   written `OUT/frames/<view>-<phase>-<water>.png` and `time <view> <water>`. Unset, today's
//!   water alone under the old names.
//! - `FWC_MOTION=pan,close,zoom,rain` (WATER-V2, after the times): camera paths over the lake,
//!   `FWC_MOTION_FRAMES` frames each (default 180) at 30 fps on a moving clock (the world
//!   frozen), each water's 4K frames cropped to 1920 x 1080 round the lake into a lossless
//!   `OUT/motion/<path>-<water>.mkv` for the job to compose. `pan`: the default framing,
//!   panned along x; `close`: the waterfall's foot (the lake's shore without one), orbiting;
//!   `zoom`: from close out to the whole world; `rain`: `close` with a shower set on the
//!   renderer (a capture-only override; the world's weather is otherwise its own).
//!
//! The renderer's own switch (`CUBARIUM_WATER_TILES`) comes from the
//! environment. Writes `OUT/DONE` last.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_gpu::wgpu_backend::mesh_core::ShadeCap;
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, RenderCore, SkyLook};
use cubarium_voxel_sim::Sim;

#[path = "support/tlas_capture.rs"]
mod tlas_capture;
#[path = "support/water_motion.rs"]
mod water_motion;
#[path = "support/layer_a_study.rs"]
mod layer_a_study;

const FOV: f32 = 35.0;

fn stage(sink: &mut VoxelGpuSink, sim: &Sim, fraction: f64) -> Result<()> {
    loop {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !sink.light_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    sink.set_clock(sim.world().tick(), fraction);
    sink.render()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.retain(|x| !x.is_nan());
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// Mean and 99th-percentile |a - b| per channel (of 255), and the largest.
fn compare(a: &[u8], b: &[u8]) -> (f64, u8, u8) {
    let mut hist = [0u64; 256];
    let (mut sum, mut n) = (0u64, 0u64);
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        for i in 0..3 {
            let d = p[i].abs_diff(q[i]);
            sum += u64::from(d);
            n += 1;
            hist[d as usize] += 1;
        }
    }
    let mut acc = 0u64;
    let p99 = (0..256).find(|&i| {
        acc += hist[i];
        acc * 100 >= n * 99
    });
    let max = (0..256).rev().find(|&i| hist[i] > 0).unwrap_or(0);
    (sum as f64 / n.max(1) as f64, p99.unwrap_or(255) as u8, max as u8)
}

/// The world as saved in `dir`, or founded from `cfg` and saved there.
fn load_or_found(cfg: &VoxelConfig, dir: &Path) -> Result<Sim> {
    let threads = std::env::var("FWC_THREADS").ok().map(|s| s.parse::<usize>()).transpose()?.unwrap_or(8);
    ensure!(threads > 0, "FWC_THREADS must be positive");
    let mut sim_config = cfg.sim.sim_config();
    sim_config.threads = threads;
    if !(dir.join("world.bin").exists() || dir.join("world.voxel").exists()) {
        let seed = std::env::var("FWC_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(5u64);
        let ticks = std::env::var("FWC_FOUND_TICKS").ok().and_then(|s| s.parse().ok()).unwrap_or(1200u64);
        let params = params_of(cfg, &[])?;
        let founded = found_habitat(&cfg.sim.world, &LayerConfig::new(&params, cfg.sim.world.voxel_m), params.fauna.founder_counts(), Seeds::from(seed), false);
        let (world, flora, fauna) = (founded.world, founded.flora, founded.fauna);
        let mut senses = cubarium_voxel_fauna::Senses::with_cue(fauna.config().cue);
        senses.settle(&world.view(), &flora.view());
        let mut sim = Sim::new(world, flora, fauna, sim_config.clone(), Some(senses));
        for _ in 0..ticks {
            sim.step();
        }
        std::fs::create_dir_all(dir)?;
        let minute = sim.world().tick() / (60 * u64::from(cubarium_voxel_fauna::TICK_HZ));
        cubarium_voxel_sim::saved::save(dir, sim.world(), sim.flora(), sim.fauna(), minute).map_err(anyhow::Error::msg)?;
        eprintln!("founded seed {seed}, {ticks} ticks, saved to {}", dir.display());
    }
    let s = cubarium_voxel_sim::saved::load(dir, &[]).map_err(anyhow::Error::msg)?;
    Ok(Sim::new(s.world, s.flora, s.fauna, sim_config, None))
}

fn times(t: &CoreTimes) -> String {
    format!(
        "frame {:.3} ms: primary {:.3}, water {:.3} (build {:.3}, raster {:.3}, shade {:.3}, extra {:.3}, listed {} px), plants {:.3}, figures {:.3}, sky {:.3}, bloom {:.3}",
        t.frame(),
        t.primary,
        t.water,
        t.water_build,
        t.water_raster - t.water_build,
        t.water - t.water_raster - t.water_extra,
        t.water_extra,
        t.water_listed,
        t.plants,
        t.figures,
        t.atmos,
        t.bloom
    )
}

/// The median GPU times of 5 frames of `view` (after 2).
fn steady(core: &mut RenderCore, sink: &VoxelGpuSink, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Result<(Vec<u8>, CoreTimes)> {
    let (gpu, renderer) = sink.renderer_parts();
    let (mut all, mut last) = (Vec::new(), Vec::new());
    for i in 0..layer_a_study::frames(7) {
        let (rgba, t) = core.render(gpu, renderer, view, look, size)?;
        if let (true, Some(t)) = (i >= 2, t) {
            all.push(t);
        }
        last = rgba;
    }
    let med = |f: &dyn Fn(&CoreTimes) -> f64| median(all.iter().map(f).collect());
    let t = CoreTimes {
        primary: med(&|t| t.primary),
        raster: med(&|t| t.raster),
        shade: med(&|t| t.shade),
        extra: med(&|t| t.extra),
        water: med(&|t| t.water),
        water_raster: med(&|t| t.water_raster),
        water_build: med(&|t| t.water_build),
        water_extra: med(&|t| t.water_extra),
        water_listed: all.first().map_or(0, |t| t.water_listed),
        plants: med(&|t| t.plants),
        figures: med(&|t| t.figures),
        atmos: med(&|t| t.atmos),
        bloom: med(&|t| t.bloom),
        resolve: med(&|t| t.resolve),
        ..CoreTimes::default()
    };
    Ok((last, t))
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("free_water_capture OUT CONFIG SAVE [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let size = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (3840u32, 2160u32),
    };
    let text = std::fs::read_to_string(&a[1]).with_context(|| a[1].clone())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse::<toml::Table>()?).try_into()?;
    // Measurement-only modes keep the ambient config's plant choice intact.
    let wide = std::env::var("FWC_WIDE_MODE").ok();
    ensure!(wide.as_deref().is_none_or(|m| matches!(m, "fixed" | "core")), "FWC_WIDE_MODE must be fixed or core");
    if wide.is_none() {
        cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    }
    std::fs::create_dir_all(out.join("frames"))?;
    let mut log = String::new();
    let mut note = |s: String| {
        eprintln!("{s}");
        log.push_str(&s);
        log.push('\n');
    };
    let t0 = Instant::now();
    let mut sim = load_or_found(&cfg, Path::new(&a[2]))?;
    note(format!("world at tick {} ({:.1} s)", sim.world().tick(), t0.elapsed().as_secs_f64()));
    if cfg.px_per_voxel == cubarium::voxel::PX_AUTO {
        cfg.px_per_voxel = cubarium::voxel::cover_px_per_voxel(cfg.tilt_degrees, cfg.raster_height, &cfg.sim.world, size);
    }
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    // The app's device: ray queries allowed, as the Godot app allows them.
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let mut sink = VoxelGpuSink::new(&cfg, proj, VoxelGpuSinkOptions {
        target: GpuTargetKind::Headless,
        models: cubarium::voxel::load_models(&cfg),
        ..VoxelGpuSinkOptions::default()
    })?;
    if wide.is_some() {
        sink.set_headless_size(size)?;
    }
    stage(&mut sink, &sim, 0.0)?;
    stage(&mut sink, &sim, 0.0)?;
    if wide.as_deref() == Some("fixed") {
        let p = sink.params();
        note(format!("fixed world {}x{}x{}, raster {}x{}, output {}x{}, device {}", p.width, p.height, p.depth, p.raster_w, p.raster_h, size.0, size.1, sink.renderer_parts().0.name));
        let mut samples = Vec::new();
        for i in 0..7 {
            // Advance only the presentation clock so cached re-presents cannot masquerade
            // as redraw timings. Both renderers load precisely the same saved sim state.
            sink.set_clock(sim.world().tick() + i + 1, 0.0);
            let start = Instant::now();
            sink.render()?;
            let wall = start.elapsed().as_secs_f64() * 1000.0;
            let (gpu, renderer) = sink.renderer_parts();
            ensure!(cubarium_gpu::FrameSource::redrew_last(renderer), "fixed timing must draw a fresh frame");
            let split = renderer.gpu_split(gpu).context("fixed GPU timestamps unavailable")?;
            let stage = renderer.stage_gpu_ms(gpu).context("fixed stage timestamps unavailable")?;
            let (walk, plants) = renderer.walk_plant_gpu_ms(gpu).context("fixed walk timestamps unavailable")?;
            if i >= 2 {
                samples.push([split.iter().sum(), walk, plants, stage[0], stage[1], stage[2], split[2], renderer.weather_gpu_ms(gpu).unwrap_or(0.0), wall]);
            }
        }
        let m = |i| median(samples.iter().map(|r| r[i]).collect());
        note(format!("time ambient-fixed: frame {:.3} ms: walk {:.3}, plants {:.3}, sky {:.3}, figures {:.3}, bloom {:.3}, present {:.3}, weather {:.3}; render wall {:.3} ms", m(0), m(1), m(2), m(3), m(4), m(5), m(6), m(7), m(8)));
        std::fs::write(out.join("times.txt"), &log)?;
        std::fs::write(out.join("DONE"), "ambient fixed timing written\n")?;
        return Ok(());
    }
    let p = sink.params();
    let look = cubarium::sink::gpu::voxel::hosted::free_cam::traced_four_samples();
    // WATER-V2: the waters to draw (today's alone, under the old names, unless asked).
    let arms = water_motion::arms("FWC_WATERS")?;
    let named = std::env::var_os("FWC_WATERS").is_some();
    // CORE-3070: `FWC_CORE_PROBE=serial:refine` or `concurrent:refine,primary` (parts as
    // `CorePipelines::probe` takes them) compiles only those parts of the core's pipelines
    // for this world, writes `probe.txt` and stops; `spirv` alone compiles nothing.
    // `FWC_CORE_SPIRV=DIR` first writes the core's entry points' SPIR-V there.
    if let Ok(probe) = std::env::var("FWC_CORE_PROBE") {
        use cubarium_gpu::wgpu_backend::render_core::{CorePipelines, core_spirv};
        let (gpu, renderer) = sink.renderer_parts();
        let rp = renderer.params();
        let spec = CorePipelines::spec_of(&rp);
        let bits: String = spec.iter().map(|&b| if b { '1' } else { '0' }).collect();
        note(format!("core probe {probe}: device {}, spec {bits}, wrap_z {}, plant models {}", gpu.name, rp.wrap_z, CorePipelines::plant_models_of(&rp)));
        if let Some(dir) = std::env::var_os("FWC_CORE_SPIRV") {
            let dir = PathBuf::from(dir);
            std::fs::create_dir_all(&dir)?;
            for (name, words) in core_spirv(spec, rp.wrap_z)? {
                let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                std::fs::write(dir.join(format!("{name}.spv")), bytes)?;
                note(format!("spirv {name}: {} words", words.len()));
            }
        }
        if probe != "spirv" {
            let (order, parts) = probe.split_once(':').context("FWC_CORE_PROBE is ORDER:PARTS")?;
            ensure!(matches!(order, "serial" | "concurrent"), "FWC_CORE_PROBE order must be serial or concurrent");
            let parts: Vec<&str> = parts.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
            note(format!("compiling {parts:?} {order}"));
            for (part, ms) in CorePipelines::probe(gpu, renderer.world_layout(), &rp, &parts, order == "concurrent")? {
                note(format!("compiled {part} in {ms:.0} ms"));
            }
        }
        std::fs::write(out.join("probe.txt"), &log)?;
        std::fs::write(out.join("DONE"), "core probe done\n")?;
        return Ok(());
    }
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        note(format!("world {}x{}x{} (s={}), picture {}x{}, device {} (ray queries {})", p.width, p.height, p.depth, p.s, size.0, size.1, gpu.name, gpu.ray_queries()));
        let mut core = RenderCore::new(gpu, renderer)?;
        // Stills and warm-up redraws hold presentation time; clips drive it per frame.
        core.set_presentation_seconds(Some(0.0));
        core.sync_meshes(gpu, renderer, sink.cells())?;
        if gpu.ray_queries() {
            let pipes = RtxPipelines::build(gpu, core.mesh_pipelines())?;
            core.set_hardware_sun(gpu, pipes)?;
        }
        core
    };

    // The views: the world across from the middle (the reset's framing), half of it, and the
    // lake (its deepest column) close and low.
    let wv = sim.world().view();
    let top_at = |x: u32, z: u32| (0..p.height).rev().find(|&y| wv.material_at(i64::from(x), y, z).is_solid()).map_or(0.0, |y| y as f32 + 1.0);
    let (mut lake, mut deepest) = ((p.width / 2, p.depth / 2, 0.0f32), 0.0f32);
    for z in 0..p.depth {
        for x in 0..p.width {
            let (mut d, mut s) = (0.0f32, 0.0f32);
            for y in 0..p.height {
                let f = wv.free_at(i64::from(x), y, z) as f32;
                if f > 0.0 {
                    d += f;
                    s = y as f32 + f;
                }
            }
            if d > deepest {
                deepest = d;
                lake = (x, z, s);
            }
        }
    }
    note(format!("lake at ({}, {:.1}, {}), {deepest:.1} cells deep", lake.0, lake.2, lake.1));
    let mid = [p.width as f32 * 0.5, top_at(p.width / 2, p.depth / 2), p.depth as f32 * 0.5];
    let lk = [lake.0 as f32 + 0.5, lake.2, lake.1 as f32 + 0.5];
    let cam = |f: [f32; 3], yaw: f32, pitch: f32, across: f32| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    let views = [
        ("whole", cam(mid, 0.0, cfg.tilt_degrees as f32, p.width as f32)),
        ("half", cam(mid, 0.0, cfg.tilt_degrees as f32, p.width as f32 * 0.5)),
        ("lake", cam(lk, 25.0, 25.0, 48.0)),
        ("low", cam([lk[0], lk[1] + 1.5, lk[2]], 200.0, 10.0, 36.0)),
    ];
    let views = if wide.as_deref() == Some("core") {
        let camera = CoreCamera::orthographic(
            [p.width as f32 * 0.5, p.height as f32 * 0.5, p.depth as f32 * 0.5],
            0.0, cfg.tilt_degrees as f32, p.width as f32 * size.1 as f32 / size.0 as f32,
        );
        note(format!("ambient-core locked orthographic side-on: focus {:?}, yaw {}, pitch {}, height {}; unchanged ambient look", camera.focus, camera.yaw_deg, camera.pitch_deg, camera.zoom));
        vec![("ambient-core", camera)]
    } else {
        views.to_vec()
    };
    ensure!(sink.renderer_parts().0.ray_queries() || std::env::var_os("FWC_MARCH").is_some(), "no ray queries on this adapter (FWC_MARCH=1 draws the march)");

    // The pictures: each view at two clock phases, three frames each, the last kept.
    if std::env::var_os("FWC_TIMING_ONLY").is_none() {
        for (phase, fraction, ticks) in [("p0", 0.0, 0u64), ("p1", 0.5, 7u64)] {
            if phase == "p1" && std::env::var_os("TLAS_CAPTURE").is_some() {
                let tile = tlas_capture::dig(&mut sim)?;
                stage(&mut sink, &sim, fraction)?;
                let (gpu, renderer) = sink.renderer_parts();
                core.update_tiles(gpu, std::slice::from_ref(&tile))?;
                core.sync_meshes(gpu, renderer, sink.cells())?;
            }
            let sim_at = sim.world().tick() + ticks;
            sink.set_clock(sim_at, fraction);
            sink.render()?;
            for (name, camera) in &views {
                for (arm, water) in &arms {
                    let look = water_motion::look(look, *water, arm)?;
                    water_motion::weather_arm(&mut sink, &mut core, arm, sim.world().tick())?;
                    core.set_sky(SkyLook::for_camera(camera));
                    let view = camera.view(size);
                    let (gpu, renderer) = sink.renderer_parts();
                    let mut last = Vec::new();
                    for frame in 0..layer_a_study::frames(3) {
                        last = core.render(gpu, renderer, &view, look, size)?.0;
                        if frame == 0 && *name == "whole" && std::env::var_os("TLAS_CAPTURE").is_some() {
                            note(tlas_capture::report(&core, phase == "p1")?);
                            if phase == "p1" {
                                cubarium_gpu::target::write_png(&out.join("frames/whole-partial.png"), size.0, size.1, &last)?;
                            }
                        }
                    }
                    let file = if named { format!("{name}-{phase}-{arm}.png") } else { format!("{name}-{phase}.png") };
                    layer_a_study::report(gpu, &out, file.trim_end_matches(".png"))?;
                    cubarium_gpu::target::write_png(&out.join("frames").join(file), size.0, size.1, &last)?;
                    note(format!("frame {name}-{phase} {arm} (clock {sim_at} + {fraction}), hardware sun {}", core.hardware_sun_drawn()));
                }
            }
        }
    }

    // The times.
    sink.set_clock(sim.world().tick(), 0.0);
    sink.render()?;
    if std::env::var_os("FWC_SKIP_TIMING").is_none() {
        for (name, camera) in &views {
            for (arm, water) in &arms {
                let look = water_motion::look(look, *water, arm)?;
                water_motion::weather_arm(&mut sink, &mut core, arm, sim.world().tick())?;
                core.set_sky(SkyLook::for_camera(camera));
                let (_, t) = steady(&mut core, &sink, &camera.view(size), look, size)?;
                let (q, room) = core.water_quads(sink.renderer_parts().0)?;
                let label = if named { format!("{name} {arm}") } else { name.to_string() };
                note(format!("time {label} (zoom {:.0}): {}; {q} water quads of {room}", camera.zoom, times(&t)));
            }
        }
    }

    // WATER-EXTRA: the extra pass's listing reasons, its work a pixel and its time by probe.
    if std::env::var_os("FWC_EXTRA").is_some() {
        let mut ex = String::new();
        for (name, camera) in &views {
            core.set_sky(SkyLook::for_camera(camera));
            let view = camera.view(size);
            {
                let (gpu, renderer) = sink.renderer_parts();
                core.set_counting(gpu, true);
                core.reset_history();
                core.render(gpu, renderer, &view, look, size)?;
                let c = core.work_counts(gpu)?;
                core.set_counting(gpu, false);
                for line in c.water.extra_report() {
                    ex.push_str(&format!("{name}: {line}\n"));
                }
            }
            for (arm, probe) in [
                ("full", (false, false, false)),
                ("empty", (true, false, false)),
                ("no-mirror", (false, true, false)),
                ("no-floor", (false, false, true)),
                ("no-mirror+floor", (false, true, true)),
                ("full-again", (false, false, false)),
            ] {
                core.set_water_extra_probe(probe.0, probe.1, probe.2);
                let (_, t) = steady(&mut core, &sink, &view, look, size)?;
                ex.push_str(&format!(
                    "{name}: probe {arm}: extra {:.3} ms ({} px), shade {:.3}, water {:.3}, frame {:.3}\n",
                    t.water_extra,
                    t.water_listed,
                    t.water - t.water_raster - t.water_extra,
                    t.water,
                    t.frame()
                ));
            }
            core.set_water_extra_probe(false, false, false);
        }
        eprint!("{ex}");
        std::fs::write(out.join("extra.txt"), &ex)?;
    }

    // CAP-4K: RC-LOD's cap at one pixel and at two against none.
    if std::env::var_os("FWC_CAP").is_some() {
        std::fs::create_dir_all(out.join("cap"))?;
        for (name, camera) in views.iter().filter(|(n, _)| matches!(*n, "whole" | "half")) {
            core.set_sky(SkyLook::for_camera(camera));
            let view = camera.view(size);
            let mut pics = Vec::new();
            for (arm, cap) in [("off", ShadeCap::OFF), ("u1", ShadeCap::default()), ("u2", ShadeCap::default().for_height(size.1))] {
                core.set_shade_cap(cap);
                let (rgba, t) = steady(&mut core, &sink, &view, look, size)?;
                note(format!("cap {name} {arm}: extra {:.3} ms (primary {:.3}), {}", t.extra, t.primary, times(&t)));
                cubarium_gpu::target::write_png(&out.join("cap").join(format!("{name}-{arm}.png")), size.0, size.1, &rgba)?;
                pics.push((arm, rgba));
            }
            for (arm, img) in &pics[1..] {
                let (mean, p99, max) = compare(img, &pics[0].1);
                note(format!("cap {name} {arm} vs off: mean {mean:.3}/255, p99 {p99}, max {max}"));
            }
            let (mean, p99, max) = compare(&pics[2].1, &pics[1].1);
            note(format!("cap {name} u2 vs u1: mean {mean:.3}/255, p99 {p99}, max {max}"));
        }
        core.set_shade_cap(ShadeCap::default().for_height(size.1));
    }
    if std::env::var_os("FWC_WEATHER_SWEEP").is_some() {
        water_motion::weather_sweep(&out, &mut sink, &sim, &mut core, lk, FOV, size)?;
    }
    // WATER-V2: the camera paths, each water's frames cropped round the lake.
    if let Ok(paths) = std::env::var("FWC_MOTION") {
        let frames = std::env::var("FWC_MOTION_FRAMES").ok().and_then(|s| s.parse().ok()).unwrap_or(180u32);
        let scene = water_motion::Scene { lake: lk, mid, tilt: cfg.tilt_degrees as f32, world: (p.width, p.height, p.depth), fov: FOV };
        for path in paths.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let line = water_motion::capture(&out, &mut sink, &sim, &mut core, &scene, &arms, look, size, path, frames)?;
            note(line);
        }
    }
    std::fs::write(out.join("times.txt"), &log)?;
    std::fs::write(out.join("DONE"), "free water capture written\n")?;
    Ok(())
}
