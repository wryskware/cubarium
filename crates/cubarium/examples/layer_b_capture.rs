//! LAYER-B-RECT captures (2026-10-25): a frozen saved world drawn headless (never a window)
//! by the render core with the app's look (the march's sun), through a sequence that enters
//! and leaves an animal cross-fade, so the same program on two commits can be compared byte
//! for byte, and the device allocator's report read at every frame.
//!
//! `layer_b_capture OUT CONFIG SAVE [W H]`
//!
//! The frame's own fades are cleared; then one animal (the first in the strip's middle depth)
//! cross-fades into a copy of itself in another animal's palette while it moves, in a view
//! 120 voxels across; then every animal in view fades at once; then a close view (12
//! voxels across) of the one animal fading. Writes `OUT/frames/NN-<step>.png`,
//! `OUT/memory.tsv` (frame, step, bytes allocated, layer A's and layer B's bytes) and
//! `OUT/DONE`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_gpu::figures::FigureFrame;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, RenderCore, SunPath};
use cubarium_voxel_sim::{Sim, SimConfig};

#[path = "support/layer_a_study.rs"]
mod layer_a_study;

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

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("layer_b_capture OUT CONFIG SAVE [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let size: (u32, u32) = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (1920, 1080),
    };
    let text = std::fs::read_to_string(&a[1]).with_context(|| a[1].clone())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse()?).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(out.join("frames"))?;
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(4), None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    stage(&mut sink, &sim)?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let mut look = free_cam::app_look();
    look.sun = SunPath::March;
    {
        let (gpu, renderer) = sink.renderer_parts();
        core.sync_meshes(gpu, renderer, sink.cells())?;
    }
    let mut still = sink.renderer_parts().1.figure_frame().clone();
    for f in &mut still.figures {
        f.b = None;
        f.weight_b = 0.0;
    }
    let (depth, width) = (p.depth as f32, p.width as f32);
    let Some(focus) = still
        .figures
        .iter()
        .position(|f| f.a.pos[2] > 0.3 * depth && f.a.pos[2] < 0.75 * depth)
        .or((!still.figures.is_empty()).then_some(0))
    else {
        bail!("no animals in the saved world");
    };
    let home = still.figures[focus].a;
    let other = still.figures.iter().map(|f| f.a.palette).find(|&k| k != home.palette).unwrap_or(home.palette);
    let mid = CoreCamera::framing([home.pos[0], home.pos[1] + 2.0, home.pos[2]], 25.0, 30.0, 35.0, 120.0, size).view(size);
    let close = CoreCamera::framing([home.pos[0], home.pos[1] + 2.0, home.pos[2]], 25.0, 20.0, 35.0, 12.0, size).view(size);
    // (step, view, frame)
    let fading = |w: f32, shift: f32| -> FigureFrame {
        let mut f = still.clone();
        let g = &mut f.figures[focus];
        g.a.pos[0] += shift;
        let mut b = g.a;
        b.palette = other;
        g.b = Some(b);
        g.weight_b = w;
        f
    };
    let moved = |shift: f32| -> FigureFrame {
        let mut f = still.clone();
        f.figures[focus].a.pos[0] += shift;
        f
    };
    let all_fading = || -> FigureFrame {
        let mut f = still.clone();
        for g in &mut f.figures {
            let mut b = g.a;
            b.palette = other;
            g.b = Some(b);
            g.weight_b = 0.5;
        }
        f
    };
    let mut steps: Vec<(String, &_, FigureFrame)> = vec![("steady".into(), &mid, still.clone())];
    for i in 0..=5 {
        let w = i as f32 / 5.0;
        steps.push((format!("fade-{w:.1}"), &mid, fading(w, 0.75 * i as f32)));
    }
    steps.push(("after".into(), &mid, moved(3.75)));
    steps.push(("all-fading".into(), &mid, all_fading()));
    steps.push(("after-all".into(), &mid, still.clone()));
    steps.push(("close-steady".into(), &close, still.clone()));
    steps.push(("close-fade".into(), &close, fading(0.5, 0.0)));
    steps.push(("close-after".into(), &close, still.clone()));
    // A compact twelve-animal herd, using the save's models and poses, far enough away
    // that its projected union is small. Keep the prior full allocation to exercise shrink.
    // At most 320 voxels tall, and short enough that the herd's copies a lap round the ring
    // (`width` along x, `width cos 25°` across the picture) lie well off screen: on the
    // 288-wide ring a 320-tall view shows three copies, whose union spans the screen.
    let far_h = 320f32.min((width * 25f32.to_radians().cos() - 48.0) * size.1 as f32 / size.0 as f32);
    let far = CoreCamera::orthographic([home.pos[0], home.pos[1] + 2.0, home.pos[2]], 25.0, 60.0, far_h).view(size);
    if std::env::var_os("LAYER_A_SETTLE").is_some() {
        let mut herd = still.clone();
        herd.figures = (0..12).map(|i| {
            let mut f = still.figures[i % still.figures.len()].clone();
            f.id = i as u64 + 1;
            f.a.pos = [home.pos[0] + (i % 4) as f32 * 4.0, home.pos[1], home.pos[2] + (i / 4) as f32 * 4.0];
            f
        }).collect();
        steps.push(("far-herd".into(), &far, herd));
        let mut empty = still.clone();
        empty.figures.clear();
        steps.push(("empty".into(), &far, empty));
        core.set_presentation_seconds(Some(0.0));
    }
    let mut tsv = String::from("frame\tstep\tallocated\tlayer_a\tlayer_b\n");
    for (i, (step, view, frame)) in steps.into_iter().enumerate() {
        sink.renderer_mut().set_figures(frame);
        let (gpu, renderer) = sink.renderer_parts();
        let mut rgba = Vec::new();
        for _ in 0..layer_a_study::frames(1) {
            rgba = core.render(gpu, renderer, view, look, size)?.0;
        }
        layer_a_study::report(gpu, &out, &step)?;
        if step == "far-herd" {
            let visible = core.read_surface(gpu)?.iter().filter(|s| (s[1] >> 11) & 3 == 3).count();
            std::fs::write(out.join("far-herd-visible-pixels.txt"), format!("{visible}\n"))?;
            if visible == 0 {
                bail!("the far herd is not visible");
            }
        }
        cubarium_gpu::target::write_png(&out.join("frames").join(format!("{i:02}-{step}.png")), size.0, size.1, &rgba)?;
        let (allocated, la, lb) = match gpu.memory_report() {
            Some(r) => {
                let sum = |prefix: &str| r.labels.iter().filter(|l| l.label.starts_with(prefix)).map(|l| l.bytes).sum::<u64>();
                (r.allocated, sum("core animals A "), sum("core animals B "))
            }
            None => (0, 0, 0),
        };
        tsv.push_str(&format!("{i}\t{step}\t{allocated}\t{la}\t{lb}\n"));
    }
    std::fs::write(out.join("memory.tsv"), tsv)?;
    std::fs::write(out.join("DONE"), "layer-b captures written\n")?;
    Ok(())
}
