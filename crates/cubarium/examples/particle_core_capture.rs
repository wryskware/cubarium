//! PARTICLE-CORE timings (2026-10-21): the free camera's particle pass with synthetic Probe
//! emitters, headless (never a window). The app's primary (Mesh{4}, the march's sun), life, water
//! and the sky passes on. Per view, three arms interleaved over 7 frames (the first 2 settle, the
//! median of 5 kept): no particles, 1,024 and 8,192 Probe slots (64 a emitter, around the focus,
//! `[particles] max` the same). Per arm: the frame and the particle pass's GPU time, base and
//! submitted instances, the CPU's preparation and upload.
//!
//! `particle_core_capture OUT CONFIG SAVE wide|w512 [W H]`
//!
//! Views: `wide`: b-three-quarter, d-overview, e-far (MESH-PRIMARY's cameras at the strip's
//! middle); `w512`: w512-far (FAR-512's). Writes `OUT/panels/<view>-<arm>.png`, `OUT/labels.tsv`,
//! `OUT/particles.txt`, `OUT/DONE`.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::particles::{Class, Emitter, EmitterId, Kind, Packet, Schedule};
use cubarium_gpu::wgpu_backend::render_core::particles::{ParticleLook, kind_index};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, MESH_4X, RenderCore, SkyLook};
use cubarium_voxel_sim::{Sim, SimConfig};

const FOV: f32 = 35.0;
const SIM_S: f64 = 100.0;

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

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// `slots` Probe slots, 64 an emitter, scattered over a box `spread` voxels round `focus`.
fn emitters(focus: [f32; 3], spread: f32, slots: u32, w: f32) -> Vec<Emitter> {
    let n = slots / 64;
    (0..n)
        .map(|i| {
            let h = |s: u32| (i.wrapping_mul(0x9E37_79B9) ^ s.wrapping_mul(0x85EB_CA77)).wrapping_mul(0x2C1B_3C6D) >> 8;
            let u = |s: u32| (h(s) & 0xFFFF) as f32 / 65536.0 * 2.0 - 1.0;
            Emitter {
                id: EmitterId(u64::from(i)),
                kind: Kind::Probe,
                class: Class::Event,
                seed: i,
                schedule: Schedule::Repeat { period_s: 2.0, life_s: 2.0 },
                start_s: 0.0,
                stop_s: None,
                weight: 1.0,
                anchor: [(focus[0] + u(1) * spread).rem_euclid(w), focus[1] + 2.0 + 4.0 * u(2).abs(), focus[2] + u(3) * spread * 0.4],
                to: [4.0, 2.0, 4.0],
                path: None,
                count: 64,
                size_vox: 0.6,
                bound_vox: 7.0,
                tone: (i % 2) as u8,
            }
        })
        .collect()
}

struct Arm {
    name: &'static str,
    slots: u32,
}

const ARMS: [Arm; 3] = [Arm { name: "off", slots: 0 }, Arm { name: "p1024", slots: 1024 }, Arm { name: "p8192", slots: 8192 }];

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("particle_core_capture OUT CONFIG SAVE wide|w512 [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let mode = a[3].as_str();
    let size = match (a.get(4), a.get(5)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (1920u32, 1080u32),
    };
    let text = std::fs::read_to_string(&a[1]).with_context(|| a[1].clone())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse::<toml::Table>()?).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(out.join("panels"))?;
    let t0 = Instant::now();
    let mut log = String::new();
    let mut labels = String::new();
    let note = |log: &mut String, s: String| {
        eprintln!("{s}");
        log.push_str(&s);
        log.push('\n');
    };
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(&cfg), ..VoxelGpuSinkOptions::default() },
    )?;
    stage(&mut sink, &sim)?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    let look = CoreLook { primary: MESH_4X, ..CoreLook::default() };
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        let mut core = RenderCore::new(gpu, renderer)?;
        core.sync_meshes(gpu, renderer, sink.cells())?;
        let first = CoreCamera::framing([p.width as f32 * 0.5, 40.0, p.depth as f32 * 0.5], 30.0, 35.0, FOV, 120.0, size).view(size);
        core.render(gpu, renderer, &first, look, size)?;
        core
    };
    note(&mut log, format!("world {}x{}x{}, picture {}x{}, device {}", p.width, p.height, p.depth, size.0, size.1, sink.renderer_parts().0.name));
    let (wf, df) = (p.width as f32, p.depth as f32);
    let cam = |f: [f32; 3], yaw: f32, pitch: f32, across: f32| CoreCamera::framing(f, yaw, pitch, FOV, across, size);
    let focus = [wf * 0.18, 30.0, df * 0.5];
    let views: Vec<(&str, CoreCamera, f32)> = match mode {
        "wide" => vec![
            ("b-three-quarter", cam(focus, 35.0, 35.0, 120.0), 40.0),
            ("d-overview", cam(focus, 20.0, 55.0, 240.0), 80.0),
            ("e-far", cam(focus, 20.0, 45.0, 640.0), 200.0),
        ],
        "w512" => vec![("w512-far", cam([wf * 0.5, 19.0, df * 0.5], 30.0, 40.0, wf.max(df) * 1.1), 200.0)],
        _ => bail!("mode {mode}: wide or w512"),
    };
    for (name, camera, spread) in views {
        let view: CoreView = camera.view(size);
        core.set_sky(SkyLook::for_camera(&camera));
        let f = camera.focus;
        let sets: Vec<Vec<Emitter>> = ARMS.iter().map(|arm| emitters(f, spread, arm.slots, wf)).collect();
        let mut times: Vec<Vec<CoreTimes>> = vec![Vec::new(); ARMS.len()];
        let mut last: Vec<Vec<u8>> = vec![Vec::new(); ARMS.len()];
        for rep in 0..7 {
            for (i, arm) in ARMS.iter().enumerate() {
                let r = sink.renderer_mut();
                // The soft cap (0.8 max) admits every slot asked for.
                let mut pl = ParticleLook { fade_s: 0.0, max: (arm.slots * 5 / 4).max(1), ..ParticleLook::default() };
                pl.kinds[kind_index(Kind::Probe)] = true;
                r.set_particle_look(pl);
                // A generation of its own: the arm's emitters alone, admitted then at full budget.
                for _ in 0..2 {
                    r.set_particles(&Packet { generation: (rep * 10 + i) as u64 + 1, sim_s: SIM_S, emitters: &sets[i], paths: &[] });
                }
                let (gpu, renderer) = sink.renderer_parts();
                core.reset_history();
                let (rgba, t) = core.render(gpu, renderer, &view, look, size)?;
                if let (true, Some(t)) = (rep >= 2, t) {
                    times[i].push(t);
                }
                last[i] = rgba;
            }
        }
        for (i, arm) in ARMS.iter().enumerate() {
            let t = &times[i];
            let med = |f: &dyn Fn(&CoreTimes) -> f64| median(t.iter().map(f).collect());
            let (base, sub) = t.first().map_or((0, 0), |t| (t.particle_base, t.particle_submitted));
            note(
                &mut log,
                format!(
                    "{name} {}: frame {:.2} ms (particles GPU {:.3} ms, sky {:.2}, bloom {:.2}); base {base}, submitted {sub}; CPU prep {:.3} ms, upload {:.3} ms",
                    arm.name,
                    med(&|t| t.frame()),
                    med(&|t| t.particles),
                    med(&|t| t.atmos),
                    med(&|t| t.bloom),
                    med(&|t| t.particle_prep),
                    med(&|t| t.particle_upload),
                ),
            );
            let file = format!("{name}-{}", arm.name);
            labels.push_str(&format!("{file}\t{name}  {}: frame {:.1} ms\n", arm.name, med(&|t| t.frame())));
            cubarium_gpu::target::write_png(&out.join("panels").join(format!("{file}.png")), size.0, size.1, &last[i])?;
        }
        std::fs::write(out.join("particles.txt"), &log)?;
    }
    note(&mut log, format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join("particles.txt"), &log)?;
    std::fs::write(out.join("labels.tsv"), &labels)?;
    std::fs::write(out.join("DONE"), "particle core captures written\n")?;
    Ok(())
}
