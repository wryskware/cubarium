//! REMAINS-DRAW captures (2026-12-03): dead bodies fading with decay (`[render.remains]`,
//! `crates/cubarium/src/voxel/remains_look.rs`), drawn headless (never a window) by the free
//! camera, for the owner to judge the fade and the shrink. REMAINS-MODEL: a dead body is its
//! lineage's own model lying on its side (`crates/cubarium/src/voxel/remains_model.rs`).
//!
//! `remains_look_capture OUT CONFIG sheets|film|all [W H]` (a panel is W x H, 480 x 320 by
//! default; the film's sides 640 x 400).
//!
//! - `sheets`: `OUT/panels/<sheet>-<row>-<col>.png` and `OUT/panels.txt` (one line a panel:
//!   file, sheet, row label, column label). Sheet `a` (fade only, the defaults) and `b`
//!   (fade and shrink to 0.7): rows the frondgrazer, the Veilhound, the lanternjaw, the
//!   bellwing, the loftstrider and the littershredder, by day; columns the living animal
//!   standing where the body lies (for comparison), then its grown dead body at decay 0,
//!   0.25, 0.5, 0.75 and 1 (what the body holds untouched: being eaten changes nothing in the
//!   drawing). Sheet `c`: a frondgrazer body at the five decays at dusk; by day in a clearing
//!   of a turf meadow with a live frondgrazer and a live Veilhound by; and the same in
//!   unbroken turf. `art/gen/tools/remains_look_sheet.py OUT DEST` lays the panels out.
//! - `film`: `OUT/model-fade.mp4`, real time at 60 fps (x264 yuv444p crf 12): a frondgrazer
//!   body from decay 0 to 1 over 8 s (held 1 s at each end), fade only on the left, fade and
//!   shrink on the right.
//!
//! Every frame renders the staged world three times (the free camera's history settles) and
//! keeps the last. `OUT/DONE` at the end.

use std::f64::consts::FRAC_PI_2;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::remains_look::RemainsLook;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreView};
use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_fauna::{Animal, Command as FaunaCommand, Fauna, FaunaView, Founder, MobilityMode, Remains, StartingStores};
use cubarium_voxel_flora::{Flora, PlantStage, Site, Species};


/// The soil's top row: bedrock at 0, soil 1..=GROUND.
const GROUND: u32 = 4;
const YAW: f32 = 25.0;
const PITCH: f32 = 34.0;
const DAY: &str = "fixed:0.42,0.15";
const DUSK: &str = "fixed:0.77,0.15";
const DECAYS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
/// The sheets' rows: a lineage and its name on the sheet.
const ROWS: [(Founder, &str); 6] = [
    (Founder::Browser, "frondgrazer"),
    (Founder::Chorister, "Veilhound"),
    (Founder::Lanternjaw, "lanternjaw"),
    (Founder::Bellwing, "bellwing"),
    (Founder::Loftstrider, "loftstrider"),
    (Founder::Blind, "littershredder"),
];
/// Columns apart a body's place is from the next one's.
const SPACING: u32 = 64;
const FPS: u32 = 60;
const FONT: &str = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf";
const BAND: u32 = 64;

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("remains_look_capture OUT CONFIG sheets|film|all [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let mut cfg = cubarium::voxel::load_config(Path::new(&a[1]))?;
    let size: (u32, u32) = match (a.get(3), a.get(4)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (480, 320),
    };
    cfg.lighting = Lighting::Lit;
    cfg.light.volumetric = false;
    // Live animals appear at once (no birth fade-in on a still scene).
    cfg.figures.fade_s = 0.0;
    std::fs::create_dir_all(out.join("panels"))?;
    let t0 = Instant::now();
    match a[2].as_str() {
        "sheets" => sheets(&cfg, &out, size)?,
        "film" => film(&cfg, &out)?,
        "all" => {
            sheets(&cfg, &out, size)?;
            film(&cfg, &out)?;
        }
        m => bail!("unknown mode {m}"),
    }
    eprintln!("done in {:.1} s", t0.elapsed().as_secs_f64());
    std::fs::write(out.join("DONE"), "remains look captures written\n")?;
    Ok(())
}

/// A flat world of `n` places along x (soil over bedrock), and with `meadow`, turf on it, kept
/// `clear` cells (along x; half that along z) off each place's middle where the body lies (0:
/// unbroken turf).
fn scene(cfg: &VoxelConfig, n: u32, meadow: bool, clear: i64) -> Result<(World, Flora, Fauna)> {
    let c = Config { width: SPACING * n, height: 28, depth: 48, ..cfg.sim.world.clone() };
    let params = cfg.sim.resolve_sets(&[])?;
    let mut world = World::empty(c.clone());
    let mut edits = Vec::new();
    for z in 0..c.depth {
        for x in 0..c.width {
            edits.push(CellEdit { x: i64::from(x), y: 0, z, material: Material::Bedrock });
            for y in 1..=GROUND {
                edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world.apply_batch(&edits);
    let mut flora = Flora::new(params.flora.clone().rescaled_to(c.voxel_m));
    if meadow {
        let mut placed = 0;
        for z in 4..c.depth - 4 {
            for x in 0..c.width {
                let (dx, dz) = ((x % SPACING) as i64 - i64::from(SPACING / 2), i64::from(z) - 24);
                if dx.abs() <= clear && 2 * dz.abs() <= clear {
                    continue;
                }
                let h = (x.wrapping_mul(2_654_435_761) ^ z.wrapping_mul(40_503)) % 97;
                // Turf, low enough that a body lying among it shows.
                let species = match h {
                    0..=24 => Species::Springturf,
                    _ => continue,
                };
                if flora.place_plant(&world, species, Site { x, y: GROUND, z }, PlantStage::Mature).is_ok() {
                    placed += 1;
                }
            }
        }
        eprintln!("meadow: {placed} plants");
    }
    Ok((world, flora, Fauna::new(params.fauna.clone())))
}

/// The middle of place `i` (x, z), its body's site.
fn place(i: u32) -> Site {
    Site { x: SPACING * i + SPACING / 2, y: GROUND, z: 24 }
}

/// A grown body of `lineage` laid at `site`, along +x.
fn lay(fauna: &mut Fauna, lineage: Founder, site: Site, voxel_m: f64) -> Result<Remains> {
    let organic = fauna.config().founder(lineage).core.body_max;
    let id = fauna.lay_remains(site, lineage, organic, FRAC_PI_2, voxel_m).context("a body")?;
    fauna.view().remains.iter().find(|r| r.id == id).cloned().context("its record")
}

/// `r` at decay fraction `decay`, what it holds untouched (a body at every decay).
fn at_decay(r: &Remains, decay: f64, spent: f64) -> Remains {
    Remains { rot: -(1.0 - decay * (1.0 - spent)).ln(), ..r.clone() }
}

/// A living animal of each body's lineage standing where the body lies, at its size and
/// heading, on the ground, healthy (introduced into `fauna`, then set so).
fn alive(world: &World, fauna: &mut Fauna, bodies: &[Remains], voxel_m: f64) -> Result<Vec<Animal>> {
    let mut out = Vec::new();
    for r in bodies {
        let founder = r.lineage.context("a lineage")?;
        let ok = fauna.apply(world, FaunaCommand::IntroduceFounder { x: i64::from(r.site.x), z: r.site.z, founder, stores: StartingStores::FULL, heading_rad: r.pose.heading_rad });
        ensure!(ok, "a live {founder:?} was refused");
        let mut a = *fauna.view().animals.last().context("introduced")?;
        a.body = r.body;
        a.reserve = a.reserve.max(1.0);
        a.wound = 0.0;
        a.mobility.mode = MobilityMode::Ground;
        a.mobility.climb = None;
        a.pose = cubarium_voxel_fauna::Pose { y_m: f64::from(r.site.y + 1) * voxel_m, ..r.pose };
        a.site = r.site;
        out.push(a);
    }
    Ok(out)
}

fn new_sink(cfg: &VoxelConfig, world: &World, look: RemainsLook, weather: &str) -> Result<VoxelGpuSink> {
    let mut cfg = cfg.clone();
    cfg.sim.world = world.config().clone();
    cfg.render.remains = look;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(&cfg), ..VoxelGpuSinkOptions::default() },
    )?;
    sink.set_weather_preview(Some(weather.parse()?));
    Ok(sink)
}

fn stage(sink: &mut VoxelGpuSink, world: &World, flora: &Flora, fauna: &Fauna, remains: &[Remains]) -> Result<()> {
    stage_with(sink, world, flora, FaunaView { remains, ..fauna.view() })
}

fn stage_with(sink: &mut VoxelGpuSink, world: &World, flora: &Flora, av: FaunaView<'_>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if sink.stage_view(&world.view(), flora.view(), av) && !sink.light_pending() {
            break;
        }
        ensure!(Instant::now() < deadline, "the scene and its sky plane were never staged");
        sink.wait_sky(Duration::from_millis(20));
    }
    sink.set_clock(1000, 0.0);
    Ok(())
}

fn look() -> CoreLook {
    free_cam::traced_four_samples()
}

/// The camera on a body at `site`, `across` world voxels across.
fn camera(site: Site, across: f32, size: (u32, u32)) -> CoreView {
    let focus = [site.x as f32 + 0.5, site.y as f32 + 1.0, site.z as f32 + 0.5];
    CoreCamera::framing(focus, YAW, PITCH, free_cam::FOV_Y_DEG, across, size).view(size)
}

/// A settled frame: the first uploads, the rest let the history settle.
fn shot(sink: &mut VoxelGpuSink, view: &CoreView, size: (u32, u32), upload: bool) -> Result<Vec<u8>> {
    let mut f = sink.free_frame(view, look(), size, upload)?;
    for _ in 0..2 {
        f = sink.free_frame(view, look(), size, false)?;
    }
    Ok(f.rgba)
}

/// World voxels across a panel for a body of `lineage`: about three body lengths, at least 14.
fn across_for(fauna: &Fauna, lineage: Founder, voxel_m: f64) -> f32 {
    let phys = fauna.config().founder(lineage);
    let length = phys.body_at(phys.core.body_max).length_m / voxel_m;
    (3.0 * length as f32).clamp(14.0, 40.0)
}

fn sheets(cfg: &VoxelConfig, out: &Path, size: (u32, u32)) -> Result<()> {
    let mut list = String::new();
    let (world, flora, mut fauna) = scene(cfg, ROWS.len() as u32, false, 0)?;
    let vm = world.config().voxel_m;
    let spent = fauna.config().remains.spent_fraction;
    let bodies: Vec<Remains> = ROWS.iter().enumerate().map(|(i, &(f, _))| lay(&mut fauna, f, place(i as u32), vm)).collect::<Result<_>>()?;
    let living = alive(&world, &mut fauna, &bodies, vm)?;
    let shrink = RemainsLook { shrink: true, ..RemainsLook::default() };
    for (sheet, look) in [("a", RemainsLook::default()), ("b", shrink)] {
        let mut sink = new_sink(cfg, &world, look, DAY)?;
        let mut columns: Vec<(String, Vec<Remains>, &[Animal])> = vec![("alive".into(), Vec::new(), &living[..])];
        columns.extend(DECAYS.iter().map(|&d| (format!("decay {d:.2}"), bodies.iter().map(|r| at_decay(r, d, spent)).collect(), &[][..])));
        for (col, (label, remains, animals)) in columns.iter().enumerate() {
            stage_with(&mut sink, &world, &flora, FaunaView { remains, animals, ..fauna.view() })?;
            for (row, &(lineage, name)) in ROWS.iter().enumerate() {
                let view = camera(place(row as u32), across_for(&fauna, lineage, vm), size);
                let rgba = shot(&mut sink, &view, size, row == 0)?;
                let file = format!("{sheet}-{row}-{col}.png");
                cubarium_gpu::target::write_png(&out.join("panels").join(&file), size.0, size.1, &rgba)?;
                list.push_str(&format!("{file}\t{sheet}\t{name}\t{label}\n"));
            }
            eprintln!("sheet {sheet}: {label}");
        }
    }
    // Sheet c: a frondgrazer body at dusk, and on a meadow among live animals by day.
    let lineage = Founder::Browser;
    {
        let mut sink = new_sink(cfg, &world, RemainsLook::default(), DUSK)?;
        let across = across_for(&fauna, lineage, vm);
        for (col, &d) in DECAYS.iter().enumerate() {
            let remains: Vec<Remains> = bodies.iter().map(|r| at_decay(r, d, spent)).collect();
            stage_with(&mut sink, &world, &flora, FaunaView { remains: &remains, animals: &[], ..fauna.view() })?;
            let rgba = shot(&mut sink, &camera(place(0), across, size), size, true)?;
            let file = format!("c-0-{col}.png");
            cubarium_gpu::target::write_png(&out.join("panels").join(&file), size.0, size.1, &rgba)?;
            list.push_str(&format!("{file}\tc\tfrondgrazer at dusk\tdecay {d:.2}\n"));
        }
        eprintln!("sheet c: dusk");
    }
    for (row, clear, name) in [(1, 7, "frondgrazer in a turf clearing, live animals by"), (2, 0, "the same in unbroken turf")] {
        let (world, flora, mut fauna) = scene(cfg, 1, true, clear)?;
        let (w, _) = (world.config().width, world.config().depth);
        let site = place(0);
        let body = lay(&mut fauna, lineage, site, vm)?;
        let live = [(Founder::Browser, site.x as i64 - 14, site.z - 3, 1.2), (Founder::Chorister, site.x as i64 + 14, site.z + 3, 4.4)];
        for (founder, x, z, heading_rad) in live {
            let ok = fauna.apply(&world, FaunaCommand::IntroduceFounder { x: x.rem_euclid(i64::from(w)), z, founder, stores: StartingStores::FULL, heading_rad });
            ensure!(ok, "a live body was refused");
        }
        let mut sink = new_sink(cfg, &world, RemainsLook::default(), DAY)?;
        for (col, &d) in DECAYS.iter().enumerate() {
            stage(&mut sink, &world, &flora, &fauna, &[at_decay(&body, d, spent)])?;
            let rgba = shot(&mut sink, &camera(site, 48.0, size), size, true)?;
            let file = format!("c-{row}-{col}.png");
            cubarium_gpu::target::write_png(&out.join("panels").join(&file), size.0, size.1, &rgba)?;
            list.push_str(&format!("{file}\tc\t{name}\tdecay {d:.2}\n"));
        }
        eprintln!("sheet c: {name}");
    }
    std::fs::write(out.join("panels.txt"), list)?;
    Ok(())
}

fn film(cfg: &VoxelConfig, out: &Path) -> Result<()> {
    let size = (640u32, 400u32);
    let lineage = Founder::Browser;
    let (world, flora, mut fauna) = scene(cfg, 1, false, 0)?;
    let vm = world.config().voxel_m;
    let spent = fauna.config().remains.spent_fraction;
    let whole = lay(&mut fauna, lineage, place(0), vm)?;
    let across = across_for(&fauna, lineage, vm);
    let mut fade = new_sink(cfg, &world, RemainsLook::default(), DAY)?;
    let mut shrink = new_sink(cfg, &world, RemainsLook { shrink: true, ..RemainsLook::default() }, DAY)?;
    let dir = out.join("film");
    std::fs::create_dir_all(&dir)?;
    let sides = [(dir.join("fade.mkv"), "fade only (defaults)"), (dir.join("shrink.mkv"), "fade + shrink to 0.7")];
    let mut pipes: Vec<_> = sides.iter().map(|(p, _)| pipe(p, size)).collect::<Result<_>>()?;
    let (hold, run) = (1.0, 8.0);
    let frames = ((2.0 * hold + run) * f64::from(FPS)) as usize;
    let mut last = None;
    for k in 0..frames {
        let t = k as f64 / f64::from(FPS);
        let d = ((t - hold) / run).clamp(0.0, 1.0);
        // Restage only when the drawn decay step moves.
        let step = (d * cubarium::voxel::remains_look::FADE_LEVELS).round() as i64;
        let upload = last != Some(step);
        if upload {
            let remains = vec![at_decay(&whole, d, spent)];
            stage(&mut fade, &world, &flora, &fauna, &remains)?;
            stage(&mut shrink, &world, &flora, &fauna, &remains)?;
            last = Some(step);
        }
        let frames = [
            shot(&mut fade, &camera(place(0), across, size), size, upload)?,
            shot(&mut shrink, &camera(place(0), across, size), size, upload)?,
        ];
        for (p, rgba) in pipes.iter_mut().zip(&frames) {
            let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            p.stdin.as_mut().context("closed")?.write_all(&rgb)?;
        }
    }
    for mut p in pipes {
        drop(p.stdin.take());
        ensure!(p.wait()?.success(), "ffmpeg failed");
    }
    // Side by side, each under its label and the running decay in a header band.
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-loglevel", "error"]);
    let mut graph = String::new();
    for (i, (p, label)) in sides.iter().enumerate() {
        cmd.arg("-i").arg(p);
        let file = dir.join(format!("label-{i}.txt"));
        std::fs::write(&file, format!("{label}   decay %{{eif:clip((t-{hold})/{run},0,1)*100:d}}/100"))?;
        graph.push_str(&format!(
            "[{i}:v]pad=iw+8:ih+{BAND}:4:{BAND}:color=0x0c0a1c,drawtext=fontfile={FONT}:textfile={}:fontcolor=white:fontsize=24:x=16:y=20[c{i}];",
            file.display()
        ));
    }
    graph.push_str(&(0..sides.len()).map(|i| format!("[c{i}]")).collect::<String>());
    graph.push_str(&format!("hstack=inputs={}[v]", sides.len()));
    let ok = cmd
        .args(["-filter_complex", &graph, "-map", "[v]", "-c:v", "libx264", "-crf", "12", "-pix_fmt", "yuv444p", "-r", &FPS.to_string()])
        .arg(out.join("model-fade.mp4"))
        .status()?
        .success();
    ensure!(ok, "ffmpeg compose failed");
    Ok(())
}

/// A lossless ffmpeg pipe of raw RGB frames at `size`.
fn pipe(path: &Path, size: (u32, u32)) -> Result<std::process::Child> {
    Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", size.0, size.1), "-r", &FPS.to_string(), "-i", "-"])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-qp", "0", "-pix_fmt", "yuv444p"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .context("ffmpeg")
}
