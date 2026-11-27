//! Headless plan-view comparison, with one fixed simulation tick, presenter clock and camera per row.
//! plan_capture --save DIR --out DIR [--config FILE] [--mode normal|a|b|c] [--shade 0..1] [--timing]
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use anyhow::{Context, Result, ensure};
use clap::{Parser, ValueEnum};
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions, hosted::free_cam};
use cubarium::voxel::{VoxelConfig, project::Projection};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, plan::{PlanLook, PlanTreatment}};
use cubarium_voxel::{CellEdit, World};
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::{Sim, SimConfig, colony, edit::At};

#[derive(Parser)]
struct Args {
    #[arg(long)] save: PathBuf,
    #[arg(long)] out: PathBuf,
    #[arg(long, default_value = "config/desktop/terrarium-512.toml")] config: PathBuf,
    #[arg(long)] mode: Option<Mode>,
    /// The solid treatment's share of the volumetric shading (0 to 1). Solid pictures and
    /// timing rows are then named c-shadeNN.
    #[arg(long)] shade: Option<f32>,
    /// Measure four settled modes at 3840x2160 from the same colony camera.
    #[arg(long)] timing: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum Mode { Normal, A, B, C }

impl Mode {
    fn name(self) -> &'static str {
        match self { Self::Normal => "normal", Self::A => "a", Self::B => "b", Self::C => "c" }
    }
    fn look(self, cfg: &VoxelConfig) -> Result<CoreLook> {
        let mut look = free_cam::app_look();
        cfg.water.apply(&mut look)?;
        let treatment = match self {
            Self::Normal => return Ok(look),
            Self::A => PlanTreatment::Minimal,
            Self::B => PlanTreatment::Volumetric,
            Self::C => PlanTreatment::Solid,
        };
        look.plan = PlanLook { amount: 1.0, treatment, style: cfg.plan.style(treatment) };
        Ok(look)
    }
}

fn load(save: &Path) -> Result<Sim> {
    let (world, flora, fauna) = if save.join("meta.json").exists() {
        let s = cubarium_session::store::load_save(save)?;
        (s.world, s.flora, s.fauna)
    } else {
        let s = cubarium_voxel_sim::saved::load(save, &[]).map_err(anyhow::Error::msg)?;
        (s.world, s.flora, s.fauna)
    };
    Ok(Sim::new(world, flora, fauna, SimConfig::with_threads(4), None))
}

fn ground(world: &World, x: u32, z: u32) -> u32 {
    world.view().surface_y(i64::from(x), z).unwrap_or(0)
}

/// A visible large animal, with water and some vertical relief inside the camera footprint.
fn habitat(sim: &Sim) -> Result<[f32; 3]> {
    let v = sim.world().view();
    let c = v.config;
    let mut best = None;
    for a in sim.fauna().view().animals {
        if !matches!(a.founder, Some(Founder::Browser | Founder::Loftstrider)) { continue; }
        let (x, z) = ((a.pose.x / c.voxel_m) as u32, (a.pose.z / c.voxel_m) as u32);
        if x < 24 || x + 24 >= c.width || z < 24 || z + 24 >= c.depth { continue; }
        let y = ground(sim.world(), x, z);
        if (a.pose.y_m / c.voxel_m - f64::from(y)).abs() > 5.0 { continue; }
        let (mut wet, mut lo, mut hi) = (0, y, y);
        for col in (x - 24..=x + 24).step_by(4) {
            for row in (z - 24..=z + 24).step_by(4) {
                let top = ground(sim.world(), col, row);
                if top + 1 < c.height && v.free_at(i64::from(col), top + 1, row) > 0.02 { wet += 1; }
                lo = lo.min(top);
                hi = hi.max(top);
            }
        }
        let score = wet.min(40) * 3 + (hi - lo).min(18);
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, [x as f32 + 0.5, y as f32 + 3.0, z as f32 + 0.5]));
        }
    }
    Ok(best.context("no surface browser or tall browser in the saved habitat")?.1)
}

/// Find a dry, level clearing away from the habitat camera. Count trunks near the building.
fn clearing(sim: &Sim, away: [f32; 3]) -> Result<[u32; 3]> {
    let v = sim.world().view();
    let c = v.config;
    let flora = sim.flora().view();
    let mut best = None;
    for z in (16..c.depth.saturating_sub(24)).step_by(6) {
        for x in (16..c.width.saturating_sub(24)).step_by(6) {
            let distance = (x as f32 - away[0]).hypot(z as f32 - away[2]);
            if !(60.0..140.0).contains(&distance) { continue; }
            let y = ground(sim.world(), x, z);
            if y + 20 >= c.height { continue; }
            let mut penalty = 0;
            for dx in [0, 4, 8] {
                for dz in [0, 4, 8] {
                    let (u, w) = (x + dx, z + dz);
                    let top = ground(sim.world(), u, w);
                    penalty += y.abs_diff(top);
                    if top + 1 < c.height && v.free_at(i64::from(u), top + 1, w) > 0.02 { penalty += 30; }
                }
            }
            if best.is_some_and(|(score, _)| penalty >= score) { continue; }
            penalty += flora.stands.iter().filter(|s| s.site.x.abs_diff(x + 4) < 10 && s.site.z.abs_diff(z + 4) < 10
                && !matches!(s.species, cubarium_voxel_flora::Species::Springturf)).count() as u32 * 3;
            if best.is_none_or(|(score, _)| penalty < score) { best = Some((penalty, [x, y, z])); }
        }
    }
    Ok(best.context("no shelter site")?.1)
}

fn colony_scene(sim: &mut Sim, at: [u32; 3]) -> Result<(colony::ColonyMarks, [u32; 3], [f32; 3])> {
    let [x, y, z] = at;
    let mut bp = colony::blueprints::plan(sim.fauna().config(), colony::BuildingKind::Shelter, at, &sim.world().view());
    let mut foundation = Vec::new();
    for c in &mut bp.cells {
        if c.cell[1] <= y + 3 {
            c.built = true;
            foundation.push(CellEdit { x: c.cell[0].into(), y: c.cell[1], z: c.cell[2], material: c.material });
        }
    }
    ensure!(!foundation.is_empty(), "empty foundation");
    sim.world_mut().apply_batch(&foundation);
    colony::place_building(sim.fauna_mut(), bp.kind, bp.origin, bp.cells, 0.0).map_err(anyhow::Error::msg)?;
    let mut digs = Vec::new();
    for dx in 1..7 {
        for dz in 0..3 {
            let (u, w) = (x - 6 + dx, z - 8 + dz);
            digs.push([u, ground(sim.world(), u, w), w]);
        }
    }
    let highlight = digs[0];
    colony::offer(sim.fauna_mut(), colony::DesignationKind::Dig { cells: digs }, None, true).map_err(anyhow::Error::msg)?;
    for (dx, dz) in [(3, 4), (9, 3)] {
        sim.edit(|e| e.place_animal(Founder::Colonist, At::Column { x: i64::from(x + dx), z: z - dz }, Default::default()))
            .map_err(anyhow::Error::msg)?;
    }
    let marks = colony::marks::of(&colony::state(sim.fauna()), &sim.fauna().config().settlement.units, sim.world().config().voxel_m);
    ensure!(!marks.ghosts.is_empty() && !marks.designations.is_empty(), "missing colony marks");
    eprintln!("shelter at {at:?}, {} built cells, {} ghosts, two colonists, highlighted dig {highlight:?}", foundation.len(), marks.ghosts.len());
    Ok((marks, highlight, [x as f32 + 4.0, y as f32 + 4.0, z as f32]))
}

// Nested measurements are included for diagnosis. Total is the median whole frame, including resolve.
const COLUMNS: [&str; 25] = [
    "primary", "raster", "shade", "extra", "extra_plan", "extra_jobs", "motion",
    "water", "water_raster", "water_build", "water_extra", "flag", "refine",
    "plants", "plant_vis", "plant_cull", "plant_plan", "plant_jobs", "plant_shade",
    "figures", "particles", "atmos_or_model", "bloom", "resolve", "total",
];

fn timing(t: CoreTimes) -> [f64; COLUMNS.len()] {
    [t.primary, t.raster, t.shade, t.extra, t.extra_plan, t.extra_jobs,
     t.primary - t.raster - t.shade - t.extra, t.water, t.water_raster, t.water_build, t.water_extra,
     t.flag, t.refine, t.plants, t.plant_vis, t.plant_cull, t.plant_plan, t.plant_jobs, t.plant_shade,
     t.figures, t.particles, t.atmos, t.bloom, t.resolve, t.frame() + t.resolve]
}

fn main() -> Result<()> {
    let _shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    ensure!(std::env::var("MESA_VK_DEVICE_SELECT").as_deref() == Ok("10de:2b85!"), "select only the 5090");
    let mut cfg = cubarium::voxel::load_config(&args.config)?;
    if let Some(shade) = args.shade {
        ensure!((0.0..=1.0).contains(&shade), "--shade must be in [0, 1]");
        cfg.plan.solid.volumetric_shading = Some(shade);
    }
    let name = |mode: Mode| match (mode, args.shade) {
        (Mode::C, Some(shade)) => format!("c-shade{:02}", (shade * 100.0).round() as u32),
        _ => mode.name().to_owned(),
    };
    let mut sim = load(&args.save)?;
    cfg.sim.world = sim.world().config().clone();
    let habitat = habitat(&sim)?;
    let site = clearing(&sim, habitat)?;
    let (marks, highlight, camp) = colony_scene(&mut sim, site)?;
    eprintln!("habitat focus {habitat:?}, colony focus {camp:?}, saved tick {}", sim.world().tick());
    let projection = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let locked = free_cam::Locked::nearest(0.0, (projection.rise as f32).atan2(projection.s as f32).to_degrees());
    let mut sink = VoxelGpuSink::new(&cfg, projection, VoxelGpuSinkOptions {
        models: cubarium::voxel::load_models(&cfg), ..Default::default()
    })?;
    let device = sink.renderer_parts().0.name.clone();
    ensure!(device.contains("RTX 5090"), "unexpected adapter {device}");
    eprintln!("rendering on {device}");
    ensure!(sink.stage_world(sim.world(), sim.flora(), sim.fauna()), "first pack refused");
    if sink.light_pending() {
        ensure!(sink.wait_sky(Duration::from_secs(100)), "sky did not arrive");
        ensure!(sink.stage_world(sim.world(), sim.flora(), sim.fauna()), "sky pack refused");
    }
    sink.set_clock(sim.world().tick(), 0.0);
    sink.set_presenter_clock(Some(Instant::now() + Duration::from_secs(5)));
    sink.render()?;
    sink.set_colony_plan_marks(&marks, &[highlight]);
    let size = if args.timing { (3840, 2160) } else { (1920, 1080) };
    let modes = args.mode.map_or_else(|| vec![Mode::Normal, Mode::A, Mode::B, Mode::C], |m| vec![m]);
    std::fs::create_dir_all(&args.out)?;
    let mut timings = format!("# device={device}, save={}, size={}x{}, warmup=2 samples=5, units=ms, sun=march\nmode\t{}\n",
        args.save.display(), size.0, size.1, COLUMNS.join("\t"));
    for (scene, focus, width) in [("habitat", habitat, 82.0), ("colony", camp, 47.0)] {
        // The shelter sits behind a ridge on its south side. The app's locked top view
        // shows the whole blueprint and dig; the habitat uses the locked cardinal side.
        let corner = free_cam::Locked { top: scene == "colony", ..locked };
        for (projection, cam) in [
            ("locked", CoreCamera::orthographic(focus, corner.yaw_deg(), corner.pitch_deg(), width * 9.0 / 16.0)),
            ("free", CoreCamera::framing(focus, 29.0, 34.0, 35.0, width, size)),
        ] {
            if args.timing && (scene != "colony" || projection != "free") { continue; }
            let view = cam.view(size);
            for mode in &modes {
                let look = mode.look(&cfg)?;
                sink.render_core(&view, look, size, None)?;
                let (pixels, _) = sink.render_core(&view, look, size, None)?;
                if !args.timing {
                    let path = args.out.join(format!("{scene}-{projection}-{}.png", name(*mode)));
                    cubarium_gpu::target::write_png(&path, size.0, size.1, &pixels)?;
                    eprintln!("wrote {}", path.display());
                    continue;
                }
                let mut samples = Vec::new();
                for _ in 0..5 {
                    let (_, stamp) = sink.render_core(&view, look, size, None)?;
                    let t = stamp.context("GPU timestamps unavailable")?;
                    samples.push(timing(t));
                }
                let mut row = vec![name(*mode)];
                for i in 0..COLUMNS.len() {
                    let mut values = samples.iter().map(|passes| passes[i]).collect::<Vec<_>>();
                    values.sort_by(f64::total_cmp);
                    row.push(format!("{:.4}", values[2]));
                }
                timings.push_str(&row.join("\t"));
                timings.push('\n');
            }
        }
    }
    if args.timing { std::fs::write(args.out.join("4k.tsv"), timings)?; }
    Ok(())
}
