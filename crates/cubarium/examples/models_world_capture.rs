//! MODELS-WORLD (2026-11-27): **the colony's buildings drawn in the world as fine models**, through
//! the app's own path (the voxel sink's render core and fine pass, fed the colony's published
//! standing marks), headless (never a window), on a saved world with a camp holding all five
//! subjects (store, workbench, hunter's rack, latrine, beacon). None of the candidates is
//! picked; the pictures are for Wrysk to judge.
//!
//! ```text
//! models_world_capture --save DIR --out DIR [--config FILE] [--stills] [--film] [--cost on|off]
//! ```
//!
//! - `--stills`: per make (ship tech, wood, stone; the beacons a, b, c beside them) the camp in
//!   the locked orthographic view and the free camera, normal and plan mode
//!   (`OUT/stills/<make>-<view>-<mode>.png`, 1920 x 1080), and `OUT/stills.txt`.
//! - `--film`: `OUT/switch-zoom.mp4` (real time, 60 fps, x264 yuv444p crf 12): the camp's
//!   candidates switched through the makes in the free camera, then in the locked view a zoom
//!   out and onto the store through its levels.
//! - `--cost on|off`: 20 buildings in view at 3840 x 2160, drawn as models (`on`) or not
//!   (`off`): the median GPU time of each pass over 9 frames, the fine pass's device bytes
//!   (`OUT/cost-<on|off>.txt`).
//!
//! Writes `OUT/device.txt` (which GPU ran) and `OUT/camp.txt` (where each building stands).
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use clap::Parser;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions, hosted::free_cam};
use cubarium::voxel::buildings::{self, BuildingsConfig, Subject};
use cubarium::voxel::{VoxelConfig, project::Projection};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, plan::PlanLook};
use cubarium_voxel::{CellEdit, World};
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::{Sim, SimConfig, colony, edit::At};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value = "config/desktop/terrarium.toml")]
    config: PathBuf,
    #[arg(long)]
    stills: bool,
    #[arg(long)]
    film: bool,
    #[arg(long)]
    cost: Option<String>,
    /// MODELS-SHADOW: the weather drawn instead of the save's (`fixed:PHASE[,CLOUD[,RAIN]]`,
    /// e.g. `fixed:0.36,0.1,clear` for a clear morning sun), as `--weather-preview` elsewhere.
    #[arg(long)]
    weather: Option<cubarium::sink::gpu::weather::WeatherPreview>,
    /// MODELS-SHADOW: the fine models cast their shadow (`on`, the default) or not (`off`).
    #[arg(long, default_value = "on")]
    fine_shadow: String,
}

fn load(save: &Path) -> Result<Sim> {
    let s = cubarium_session::store::load_save(save)?;
    Ok(Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(4), None))
}

fn ground(world: &World, x: u32, z: u32) -> u32 {
    world.view().surface_y(i64::from(x), z).unwrap_or(0)
}

/// A dry, level clearing `w` x `d` cells with few trees: its low corner.
fn clearing(sim: &Sim, w: u32, d: u32) -> Result<[u32; 3]> {
    let v = sim.world().view();
    let c = v.config;
    let flora = sim.flora().view();
    let mut best: Option<(u32, [u32; 3])> = None;
    for z in (8..c.depth.saturating_sub(d + 8)).step_by(4) {
        for x in (8..c.width.saturating_sub(w + 8)).step_by(4) {
            let y = ground(sim.world(), x, z);
            if y + 24 >= c.height {
                continue;
            }
            let mut penalty = 0;
            for dx in (0..=w).step_by(3) {
                for dz in (0..=d).step_by(3) {
                    let (u, q) = (x + dx, z + dz);
                    let top = ground(sim.world(), u, q);
                    penalty += 4 * y.abs_diff(top);
                    if top + 1 < c.height && v.free_at(i64::from(u), top + 1, q) > 0.02 {
                        penalty += 40;
                    }
                }
            }
            if best.is_some_and(|(score, _)| penalty >= score) {
                continue;
            }
            penalty += flora
                .stands
                .iter()
                .filter(|s| s.site.x >= x && s.site.x < x + w && s.site.z >= z && s.site.z < z + d && !matches!(s.species, cubarium_voxel_flora::Species::Springturf))
                .count() as u32
                * 6;
            if best.is_none_or(|(score, _)| penalty < score) {
                best = Some((penalty, [x, y, z]));
            }
        }
    }
    Ok(best.context("no clearing")?.1)
}

/// The camp's subjects and where each stands from the clearing's corner (x, z), cells.
const CAMP: [(Subject, u32, u32); 5] = [
    (Subject::Store, 2, 3),
    (Subject::Workbench, 16, 3),
    (Subject::Rack, 29, 4),
    (Subject::Latrine, 6, 16),
    (Subject::Beacon, 20, 17),
];
const CAMP_W: u32 = 36;
const CAMP_D: u32 = 26;

/// Place one building or beacon of `subject` on the floor face under column (x, z): built,
/// a rack's and a latrine's timber cells set in the world as the sim builds them.
fn place(sim: &mut Sim, subject: Subject, x: u32, z: u32) -> Result<u64> {
    let y = ground(sim.world(), x, z);
    let origin = [x, y, z];
    let kind = match subject {
        Subject::Store => colony::BuildingKind::Store,
        Subject::Workbench => colony::BuildingKind::Workbench,
        Subject::Rack => colony::BuildingKind::HuntersRack,
        Subject::Latrine => colony::BuildingKind::Latrine,
        Subject::Grill => colony::BuildingKind::Grill,
        Subject::Beacon => {
            let terms = colony::beacons::Terms { kind: colony::query::BrushKind::Fell, at: origin, radius: 4.0, crew: Some(1), until: None, dots: None };
            let id = colony::beacons::place(sim.fauna_mut(), terms, true).map_err(anyhow::Error::msg)?;
            let tick = sim.world().tick();
            let mut state = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
            state.beacons.get_mut(id).context("the beacon")?.arrived = Some(tick);
            return Ok(id);
        }
    };
    let mut bp = colony::blueprints::plan(sim.fauna().config(), kind, origin, &sim.world().view());
    let mut edits = Vec::new();
    for c in &mut bp.cells {
        c.built = true;
        edits.push(CellEdit { x: c.cell[0].into(), y: c.cell[1], z: c.cell[2], material: c.material });
    }
    sim.world_mut().apply_batch(&edits);
    colony::place_building(sim.fauna_mut(), bp.kind, bp.origin, bp.cells, 10.0).map_err(anyhow::Error::msg)
}

fn marks(sim: &Sim) -> colony::ColonyMarks {
    colony::marks::of(sim.fauna().ecs(), &sim.world().view())
}

struct Stage {
    sink: VoxelGpuSink,
    cfg: VoxelConfig,
    /// The presenter clock the fine pass's fades run on.
    clock: Instant,
}

impl Stage {
    fn new(cfg: &VoxelConfig, sim: &Sim, device: &mut String, args: &Args) -> Result<Stage> {
        let projection = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
        let mut sink = VoxelGpuSink::new(cfg, projection, VoxelGpuSinkOptions { models: cubarium::voxel::load_models(cfg), ..Default::default() })?;
        *device = sink.renderer_parts().0.name.clone();
        ensure!(device.contains("RTX 5090"), "unexpected adapter {device}");
        eprintln!("rendering on {device}");
        ensure!(sink.stage_world(sim.world(), sim.flora(), sim.fauna()), "first pack refused");
        if sink.light_pending() {
            ensure!(sink.wait_sky(Duration::from_secs(100)), "sky did not arrive");
            ensure!(sink.stage_world(sim.world(), sim.flora(), sim.fauna()), "sky pack refused");
        }
        // MODELS-SHADOW: a fixed weather (a clear sun, no rain) in place of the save's, and the
        // fine models' shadow on or off.
        sink.set_weather_preview(args.weather);
        sink.set_fine_shadows(match args.fine_shadow.as_str() {
            "on" => true,
            "off" => false,
            other => anyhow::bail!("--fine-shadow on|off, not {other}"),
        });
        sink.set_clock(sim.world().tick(), 0.0);
        // The save's weather (rain) hides the models' detail: no particles in these pictures.
        sink.set_particles(cubarium::voxel::effects::ParticleLevel::Off.config(&cfg.particles));
        let clock = Instant::now() + Duration::from_secs(5);
        sink.set_presenter_clock(Some(clock));
        sink.render()?;
        let m = marks(sim);
        sink.set_colony_plan_marks(&m, &[]);
        sink.set_standing(buildings::standing(&m));
        ensure!(sink.wait_buildings(Duration::from_secs(120)), "the building models did not load: {:?}", sink.buildings_library().1);
        Ok(Stage { sink, cfg: cfg.clone(), clock })
    }

    /// Move the presenter clock on by `s` seconds (fades run on it).
    fn tick(&mut self, s: f64) {
        self.clock += Duration::from_secs_f64(s);
        self.sink.set_presenter_clock(Some(self.clock));
    }

    fn frame(&mut self, cam: &CoreCamera, look: CoreLook, size: (u32, u32)) -> Result<(Vec<u8>, Option<CoreTimes>)> {
        let view = cam.view(size);
        self.sink.render_core(&view, look, size, None)
    }

    /// A settled still: fades run out first.
    fn still(&mut self, cam: &CoreCamera, look: CoreLook, size: (u32, u32)) -> Result<Vec<u8>> {
        for _ in 0..3 {
            self.frame(cam, look, size)?;
            self.tick(1.0);
        }
        Ok(self.frame(cam, look, size)?.0)
    }

    fn candidates(&mut self, make: usize) {
        let mut c: BuildingsConfig = self.sink.buildings_config().clone();
        let m = ["tech", "wood", "stone"][make];
        c.store = format!("store-{m}-a");
        c.workbench = format!("bench-{m}-a");
        c.rack = format!("rack-{m}-a");
        c.latrine = format!("latrine-{m}-a");
        c.beacon = format!("beacon-{}", ["a", "b", "c"][make]);
        self.sink.set_buildings_config(c);
    }

    fn look(&self, plan: bool) -> Result<CoreLook> {
        let mut look = free_cam::app_look();
        self.cfg.water.apply(&mut look)?;
        if plan {
            let t = self.cfg.plan.treatment;
            look.plan = PlanLook { amount: 1.0, treatment: t, style: self.cfg.plan.style(t) };
        }
        Ok(look)
    }
}

fn locked_cam(focus: [f32; 3], width: f32, elevation: f32) -> CoreCamera {
    let l = free_cam::Locked::nearest(0.0, elevation);
    CoreCamera::orthographic(focus, l.yaw_deg(), l.pitch_deg(), width * 9.0 / 16.0)
}

const COLUMNS: [&str; 8] = ["primary", "water", "plants", "figures", "particles", "bloom", "resolve", "total"];

fn timing(t: &CoreTimes) -> [f64; 8] {
    [t.primary, t.water, t.plants, t.figures, t.particles, t.bloom, t.resolve, t.frame() + t.resolve]
}

fn main() -> Result<()> {
    let _shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    ensure!(std::env::var("MESA_VK_DEVICE_SELECT").as_deref() == Ok("10de:2b85!"), "select only the 5090: MESA_VK_DEVICE_SELECT='10de:2b85!'");
    let mut cfg = cubarium::voxel::load_config(&args.config)?;
    std::fs::create_dir_all(&args.out)?;
    let mut sim = load(&args.save)?;
    cfg.sim.world = sim.world().config().clone();
    let projection = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let elevation = (projection.rise as f32).atan2(projection.s as f32).to_degrees();
    let mut device = String::new();

    if let Some(arm) = &args.cost {
        let on = match arm.as_str() {
            "on" => true,
            "off" => false,
            other => anyhow::bail!("--cost on|off, not {other}"),
        };
        // 20 buildings, four of each subject, in a 5 x 4 grid 12 cells apart.
        let site = clearing(&sim, 60, 48)?;
        let mut placed = String::new();
        for k in 0..20u32 {
            let subject = Subject::ALL[(k % 5) as usize];
            let (x, z) = (site[0] + 2 + 12 * (k % 5), site[2] + 2 + 12 * (k / 5));
            let id = place(&mut sim, subject, x, z)?;
            placed.push_str(&format!("{id}\t{}\t{x}\t{z}\n", subject.name()));
        }
        if !on {
            cfg.render.buildings.enabled = false;
        }
        let mut st = Stage::new(&cfg, &sim, &mut device, &args)?;
        let size = (3840, 2160);
        let focus = [site[0] as f32 + 30.0, site[1] as f32 + 3.0, site[2] as f32 + 22.0];
        let cam = CoreCamera::framing(focus, 29.0, 34.0, 35.0, 72.0, size);
        let look = st.look(false)?;
        for _ in 0..4 {
            st.frame(&cam, look, size)?;
            st.tick(1.0);
        }
        let mut samples = Vec::new();
        for _ in 0..9 {
            let (_, t) = st.frame(&cam, look, size)?;
            samples.push(timing(&t.context("GPU timestamps unavailable")?));
        }
        let stats = st.sink.fine_stats();
        let bytes = st.sink.fine_buffer_bytes();
        let mut out = format!("# device={device}, buildings drawn as models: {on}, fine shadows: {}, weather {:?}, size=3840x2160, warm-up 4, samples 9 (median), ms\n", args.fine_shadow, args.weather);
        out.push_str(&format!("{}\n", COLUMNS.join("\t")));
        let med: Vec<String> = (0..COLUMNS.len())
            .map(|i| {
                let mut v: Vec<f64> = samples.iter().map(|s| s[i]).collect();
                v.sort_by(f64::total_cmp);
                format!("{:.4}", v[v.len() / 2])
            })
            .collect();
        out.push_str(&med.join("\t"));
        out.push('\n');
        out.push_str(&format!("fine pass: {stats:?}\nfine pass device bytes: {bytes:?}\nbuildings:\n{placed}"));
        std::fs::write(args.out.join(format!("cost-{arm}-shadow-{}.txt", args.fine_shadow)), &out)?;
        std::fs::write(args.out.join("device.txt"), format!("{device}\n"))?;
        print!("{out}");
        return Ok(());
    }

    let site = clearing(&sim, CAMP_W, CAMP_D)?;
    let mut camp = format!("# saved world {}, tick {}, clearing corner {site:?}\n", args.save.display(), sim.world().tick());
    for (subject, dx, dz) in CAMP {
        let id = place(&mut sim, subject, site[0] + dx, site[2] + dz)?;
        camp.push_str(&format!("{} {id} at column ({}, {})\n", subject.name(), site[0] + dx, site[2] + dz));
    }
    for (dx, dz) in [(12, 10), (24, 12)] {
        sim.edit(|e| e.place_animal(Founder::Colonist, At::Column { x: i64::from(site[0] + dx), z: site[2] + dz }, Default::default())).map_err(anyhow::Error::msg)?;
    }
    std::fs::write(args.out.join("camp.txt"), &camp)?;
    eprint!("{camp}");
    let mut st = Stage::new(&cfg, &sim, &mut device, &args)?;
    std::fs::write(args.out.join("device.txt"), format!("{device}\n"))?;
    let focus = [site[0] as f32 + CAMP_W as f32 * 0.5, site[1] as f32 + 2.0, site[2] as f32 + CAMP_D as f32 * 0.5];

    if args.stills {
        let size = (1920, 1080);
        std::fs::create_dir_all(args.out.join("stills"))?;
        let mut notes = String::new();
        for make in 0..3 {
            st.candidates(make);
            for (view, cam) in [("locked", locked_cam(focus, 46.0, elevation)), ("free", CoreCamera::framing(focus, 29.0, 34.0, 35.0, 46.0, size))] {
                for plan in [false, true] {
                    let look = st.look(plan)?;
                    let px = st.still(&cam, look, size)?;
                    let name = format!("{}-{view}-{}.png", ["tech", "wood", "stone"][make], if plan { "plan" } else { "normal" });
                    let path = args.out.join("stills").join(&name);
                    cubarium_gpu::target::write_png(&path, size.0, size.1, &px)?;
                    let s = st.sink.fine_stats().unwrap_or_default();
                    notes.push_str(&format!("{name}\tinstances {}\tlevels {:?}\tfaces {}\n", s.instances, &s.per_level[..5], s.faces));
                    eprintln!("wrote {}", path.display());
                }
            }
        }
        std::fs::write(args.out.join("stills.txt"), notes)?;
    }

    if args.film {
        let size = (1280, 720);
        let fps = 60.0;
        st.candidates(0);
        let look = st.look(false)?;
        let path = args.out.join("switch-zoom.mp4");
        let mut child = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", size.0, size.1), "-r", "60", "-i", "-"])
            .args(["-c:v", "libx264", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p"])
            .arg(&path)
            .stdin(Stdio::piped())
            .spawn()
            .context("ffmpeg")?;
        let mut stdin = child.stdin.take().context("ffmpeg stdin")?;
        let store = [site[0] as f32 + CAMP[0].1 as f32 + 4.5, site[1] as f32 + 3.0, site[2] as f32 + CAMP[0].2 as f32 + 2.0];
        // (seconds, across in voxels, focus): the camp, far out, the store close, then out again.
        let keys: [(f32, f32, [f32; 3]); 7] = [
            (0.0, 46.0, focus), (5.0, 46.0, focus), (6.5, 220.0, focus), (7.5, 220.0, focus),
            (10.5, 5.0, store), (11.5, 5.0, store), (13.0, 40.0, store),
        ];
        let frames = (keys[keys.len() - 1].0 * fps) as u32;
        let mut log = String::new();
        let mut fading = 0;
        for n in 0..frames {
            let t = n as f32 / fps;
            // The switches: wood at 1 s, stone at 2.5 s, back to ship tech at 4 s.
            for (at, make) in [(1.0, 1), (2.5, 2), (4.0, 0)] {
                if (t - at).abs() < 0.5 / fps {
                    st.candidates(make);
                    log.push_str(&format!("{t:.2} s: make {make}\n"));
                }
            }
            let k = keys.windows(2).position(|w| t < w[1].0).unwrap_or(keys.len() - 2);
            let (a, b) = (keys[k], keys[k + 1]);
            let u = ((t - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
            let e = u * u * (3.0 - 2.0 * u);
            let across = (a.1.ln() + (b.1.ln() - a.1.ln()) * e).exp();
            let f = [0, 1, 2].map(|i| a.2[i] + (b.2[i] - a.2[i]) * e);
            // The switches in the free camera; the zoom in the locked view (orthographic: a
            // perspective camera pulled far out is walled in by the ring's own terrain).
            let cam = if t < keys[1].0 { CoreCamera::framing(f, 29.0, 30.0, 35.0, across, size) } else { locked_cam(f, across, elevation) };
            let (px, _) = st.frame(&cam, look, size)?;
            st.tick(1.0 / f64::from(fps));
            let rgb: Vec<u8> = px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            stdin.write_all(&rgb)?;
            if let Some(s) = st.sink.fine_stats() {
                fading += u32::from(s.fading > 0);
                if n % 30 == 0 {
                    log.push_str(&format!("{t:.2} s: across {across:.1}, levels {:?}, fading {}\n", &s.per_level[..5], s.fading));
                }
            }
        }
        drop(stdin);
        ensure!(child.wait()?.success(), "ffmpeg failed");
        log.push_str(&format!("{frames} frames at 60 fps; frames with a fade {fading}\n"));
        std::fs::write(args.out.join("film.txt"), &log)?;
        eprintln!("wrote {}", path.display());
    }
    Ok(())
}
