//! SENSOR (`--sensor-animals ID,...`): stills of the drone's sensor view, stage 1. For each
//! animal named (by its fauna id), a first-person perspective camera (the core's field of view)
//! 20 voxels above the ground and 56 voxels out, looking at the animal, at four yaws; the yaw
//! whose frame records the most hidden pixels for that animal (the record's slot whose box holds
//! the picture's centre) is kept, and drawn four ways: today's picture and the three options
//! (`render_core::sensor::SensorShow`). `OUT/sensor/<name>-<id>-{normal,a-animal,b-patch-outlines,
//! c-patch}.png` and `OUT/sensor/sensor.json` (every yaw's counts, the kept one, the bytes held
//! and the passes added).
//!
//! The light is held at the save's day at noon through the capture switches (as `--light-sheet`
//! does), so the world is not run forward to daylight and the animals stay where the save put
//! them.

use super::*;
use cubarium_gpu::wgpu_backend::render_core::sensor::{SensorCounts, SensorShow};
use cubarium::sink::gpu::voxel::hosted::free_cam::FOV_Y_DEG;

const OUT_VOXELS: f32 = 56.0;
const UP_VOXELS: f32 = 20.0;
/// The animal's middle above its feet, voxels (a Veilhound stands about 0.6 m).
const MIDDLE_VOXELS: f32 = 2.4;
const YAWS: [f32; 4] = [0.0, 90.0, 180.0, 270.0];

fn options() -> [(SensorShow, &'static str); 4] {
    [(SensorShow::Off, "normal"), (SensorShow::Animal, "a-animal"),
     (SensorShow::PatchOutlines, "b-patch-outlines"), (SensorShow::Patch, "c-patch")]
}

/// The record's slot for the animal at the picture's centre: its hidden pixels.
fn centred(n: &SensorCounts, size: (u32, u32)) -> u32 {
    let (cx, cy) = (size.0 / 2, size.1 / 2);
    n.slots.iter()
        .filter(|s| s.first[0] <= cx && cx <= s.last[0] && s.first[1] <= cy && cy <= s.last[1])
        .map(|s| s.hidden_pixels).max().unwrap_or(0)
}

/// The camera at `yaw` (degrees from +z toward +x) looking at `focus` from `OUT_VOXELS` out and
/// `UP_VOXELS` above the ground under the eye.
fn camera(world: &World, focus: [f32; 3], yaw: f32) -> CoreCamera {
    let (s, c) = yaw.to_radians().sin_cos();
    let eye = [focus[0] - OUT_VOXELS * s, focus[2] - OUT_VOXELS * c];
    let view = world.view();
    let (w, d) = (i64::from(view.config.width), view.config.depth);
    let ground = view.surface_y((eye[0].floor() as i64).rem_euclid(w), (eye[1].floor().max(0.0) as u32).min(d - 1))
        .map_or(focus[1] - MIDDLE_VOXELS, |y| y as f32 + 1.0);
    let rise = ground + UP_VOXELS - focus[1];
    CoreCamera::perspective(focus, yaw, rise.atan2(OUT_VOXELS).to_degrees(), FOV_Y_DEG, OUT_VOXELS.hypot(rise))
}

/// Aim the live camera at `cam` (so the plant feed and the fine models follow it) and wait for
/// its settled frame with every fine plant arrived.
fn aim(live: &mut Live, cam: CoreCamera, label: &str) -> Result<()> {
    live.host.free_place(cam);
    let start = Instant::now();
    loop {
        live.run_for(0.15)?;
        if live.latest.as_ref().is_some_and(|f| f.capture_view.is_some_and(|(shown, _)| live::close(&shown, &cam, 1e-3))) {
            break;
        }
        if start.elapsed() > Duration::from_secs(30) {
            eprintln!("hosted_capture: {label}: the live camera did not reach the asked one in 30 s; the still is drawn from the asked one");
            break;
        }
    }
    let mut f = live.settled(Duration::from_millis(1500), Duration::from_millis(500), Duration::from_secs(15))?;
    plants_arrived(live, &mut f, label)?;
    Ok(())
}

/// Draw `cam` with the sensor showing `show` (three frames, the last kept) and its counts.
fn draw(live: &Live, cam: CoreCamera, size: (u32, u32), show: SensorShow) -> Result<(Vec<u8>, Option<SensorCounts>)> {
    live.host.with_frozen_free_view(cam, size, |gpu, r, core, mut look| {
        look.sensor.show = show;
        let mut rgba = Vec::new();
        for _ in 0..3 {
            rgba = core.render(gpu, r, &cam.view(size), look, size)?.0;
        }
        let counts = if show == SensorShow::Off { None } else { Some(core.sensor_counts(gpu)?) };
        Ok((rgba, counts))
    })
}

pub fn sheet(args: &Args, live: &mut Live, out: &Path, cfg: &cubarium_voxel::Config) -> Result<()> {
    let dir = out.join("sensor");
    std::fs::create_dir_all(&dir)?;
    let (world, _, fauna) = live.copy_world(Duration::from_secs(30))?;
    let vm = cfg.voxel_m;
    // The day's light, held: the save's season at noon.
    let years = world.year().map_or(0.25, |y| y.number as f64 + y.phase);
    let (day, year) = year::switches(&cfg.day, &cfg.year.season_at(&cfg.day, years), 0.5);
    live.host.free_edit_look(|look| {
        look.capture_day = Some(day);
        look.capture_year = Some(year);
    });
    let size = live.size;
    let mut record = Vec::new();
    for &id in &args.sensor_animals {
        let a = fauna.view().animals.iter().find(|a| a.id == id).with_context(|| format!("no animal {id} in the save"))?;
        let name = a.founder.map_or("animal".to_owned(), |f| match f {
            cubarium_voxel_fauna::Founder::Chorister => "veilhound".to_owned(),
            other => format!("{other:?}").to_lowercase(),
        });
        let focus = [(a.pose.x / vm) as f32, (a.pose.y_m / vm) as f32 + MIDDLE_VOXELS, (a.pose.z / vm) as f32];
        let mut yaws = Vec::new();
        for yaw in YAWS {
            let cam = camera(&world, focus, yaw);
            aim(live, cam, &format!("{name} {id} yaw {yaw}"))?;
            let (_, n) = draw(live, cam, size, SensorShow::Animal)?;
            let n = n.context("no counts")?;
            let hidden = centred(&n, size);
            eprintln!("hosted_capture: sensor {name} {id} yaw {yaw}: {hidden} hidden pixels of the centred animal; {} hidden, {} visible in all, {} animals recorded",
                n.hidden_pixels, n.visible_pixels, n.slots.len());
            yaws.push((yaw, cam, hidden, n));
        }
        let (yaw, cam, hidden, _) = yaws.iter().max_by_key(|y| y.2).cloned().context("no yaw")?;
        aim(live, cam, &format!("{name} {id} kept yaw {yaw}"))?;
        let mut drawn = serde_json::Map::new();
        for (show, label) in options() {
            let (rgba, n) = draw(live, cam, size, show)?;
            cubarium_gpu::target::write_png(&dir.join(format!("{name}-{id}-{label}.png")), size.0, size.1, &rgba)?;
            drawn.insert(label.to_owned(), json!(n));
        }
        record.push(json!({
            "id": id, "name": name, "focus": focus, "kept_yaw": yaw, "kept_hidden_pixels": hidden,
            "camera": {"yaw": cam.yaw_deg, "pitch": cam.pitch_deg, "distance": cam.zoom, "fov_y": FOV_Y_DEG},
            "yaws": yaws.iter().map(|(y, _, h, n)| json!({"yaw": y, "centred_hidden_pixels": h, "counts": n})).collect::<Vec<_>>(),
            "drawn": drawn,
        }));
    }
    std::fs::write(dir.join("sensor.json"), serde_json::to_vec_pretty(&json!({
        "size": [size.0, size.1], "tick": world.tick(), "animals": record,
    }))?)?;
    Ok(())
}
