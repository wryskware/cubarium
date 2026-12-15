//! SENSOR (`--sensor-animals ID,...`): stills of the drone's sensor view, stage 1. For each
//! animal named (by its fauna id), the sensor chooses that animal alone, and a first-person
//! perspective camera (the core's field of view) 20 voxels above the ground and 56 voxels out
//! looks at it from eight yaws. A yaw is rejected where the eye is within 1.5 m of a stand of
//! vaulttree, umbrellafrond or bloomcrown, or where terrain or such a stand's trunk crosses the
//! first half of the line from the eye to the animal (each yaw's verdict is printed); if none
//! passes, 40, 48, 64 and 72 voxels out are tried in turn. Of the yaws that pass, the one whose
//! frame records the most hidden pixels of the animal is kept, and drawn four ways: today's
//! picture and Wrysk's B made tight with each of the three edges (`render_core::sensor::SensorEdge`).
//! `OUT/sensor/<name>-<id>-tight-{normal,fade,rim,scan}.png` and `OUT/sensor/sensor.json` (every
//! yaw's counts, the kept one, the bytes held and the passes added).
//!
//! The light is held at the save's day at noon through the capture switches (as `--light-sheet`
//! does), so the world is not run forward to daylight and the animals stay where the save put
//! them.

use super::*;
use cubarium_gpu::wgpu_backend::render_core::sensor::{SensorAnimals, SensorCounts, SensorEdge, SensorShow};
use cubarium::sink::gpu::voxel::hosted::free_cam::FOV_Y_DEG;

/// How far out the eye is, voxels: 7 m, then 5 to 9 m where no yaw passes at 7.
const OUT_VOXELS: [f32; 5] = [56.0, 40.0, 48.0, 64.0, 72.0];
const UP_VOXELS: f32 = 20.0;
/// The animal's middle above its feet, voxels (a Veilhound stands about 0.6 m).
const MIDDLE_VOXELS: f32 = 2.4;
const YAWS: [f32; 8] = [0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0];
/// The tall plants whose stands the eye keeps 1.5 m (12 voxels) from, and whose trunks may not
/// cross the near half of the line of sight (a trunk taken as 3 voxels round its site).
const TALL: [Species; 3] = [Species::Vaulttree, Species::Umbrellafrond, Species::Bloomcrown];
const TALL_CLEAR_VOXELS: f32 = 12.0;
const TRUNK_VOXELS: f32 = 3.0;

fn options() -> [(SensorShow, SensorEdge, &'static str); 4] {
    [(SensorShow::Off, SensorEdge::Fade, "tight-normal"), (SensorShow::Patch, SensorEdge::Fade, "tight-fade"),
     (SensorShow::Patch, SensorEdge::Rim, "tight-rim"), (SensorShow::Patch, SensorEdge::Scan, "tight-scan")]
}

/// The chosen animal's hidden pixels in the record.
fn chosen_hidden(n: &SensorCounts, id: u64) -> u32 {
    n.slots.iter().filter(|s| s.animal == id).map(|s| s.hidden_pixels).sum()
}

/// The camera at `yaw` (degrees from +z toward +x) looking at `focus` from `out` voxels out and
/// `UP_VOXELS` above the ground under the eye, and its eye (world voxels).
fn camera(world: &World, focus: [f32; 3], yaw: f32, out: f32) -> (CoreCamera, [f32; 3]) {
    let (s, c) = yaw.to_radians().sin_cos();
    let eye = [focus[0] - out * s, focus[2] - out * c];
    let view = world.view();
    let (w, d) = (i64::from(view.config.width), view.config.depth);
    let ground = view.surface_y((eye[0].floor() as i64).rem_euclid(w), (eye[1].floor().max(0.0) as u32).min(d - 1))
        .map_or(focus[1] - MIDDLE_VOXELS, |y| y as f32 + 1.0);
    let rise = ground + UP_VOXELS - focus[1];
    (CoreCamera::perspective(focus, yaw, rise.atan2(out).to_degrees(), FOV_Y_DEG, out.hypot(rise)), [eye[0], ground + UP_VOXELS, eye[1]])
}

/// Why the drone may not stand at `eye` to look at `focus` (`None`: it may): a tall plant's
/// stand within 1.5 m of the eye, or terrain or a tall plant's trunk across the near half of
/// the line of sight.
fn rejected(world: &World, flora: &Flora, eye: [f32; 3], focus: [f32; 3]) -> Option<String> {
    let view = world.view();
    let (w, h, d) = (i64::from(view.config.width), view.config.height, view.config.depth);
    let tall: Vec<(Species, [f32; 3])> = flora.view().stands.into_iter().filter(|s| TALL.contains(&s.species))
        .map(|s| (s.species, [s.site.x as f32 + 0.5, s.site.y as f32 + 1.0, s.site.z as f32 + 0.5])).collect();
    let flat = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).hypot(a[2] - b[2]);
    if let Some((species, at)) = tall.iter().find(|(_, at)| flat(*at, eye) < TALL_CLEAR_VOXELS) {
        return Some(format!("eye {:.1} m from a {species:?} stand", flat(*at, eye) * 0.125));
    }
    let steps = 200;
    for k in 1..=steps {
        let t = 0.5 * k as f32 / steps as f32;
        let p: [f32; 3] = std::array::from_fn(|a| eye[a] + t * (focus[a] - eye[a]));
        let (x, y, z) = (p[0].floor() as i64, p[1].floor(), p[2].floor());
        if y >= 0.0 && (y as u32) < h && z >= 0.0 && (z as u32) < d
            && view.material_at(x.rem_euclid(w), y as u32, z as u32).blocks(false)
        {
            return Some(format!("terrain across the line at {:.0} % of the way", 100.0 * t));
        }
        if let Some((species, _)) = tall.iter().find(|(_, at)| p[1] >= at[1] - 1.0 && flat(*at, p) < TRUNK_VOXELS) {
            return Some(format!("a {species:?} trunk across the line at {:.0} % of the way", 100.0 * t));
        }
    }
    None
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

/// Draw `cam` with the sensor showing `show` with `edge` (three frames, the last kept) and its
/// counts.
fn draw(live: &Live, cam: CoreCamera, size: (u32, u32), show: SensorShow, edge: SensorEdge, id: u64) -> Result<(Vec<u8>, Option<SensorCounts>)> {
    live.host.with_frozen_free_view(cam, size, |gpu, r, core, mut look| {
        look.sensor.show = show;
        look.sensor.edge = edge;
        look.sensor.animals = SensorAnimals::of(&[id]);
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
    let (world, flora, fauna) = live.copy_world(Duration::from_secs(30))?;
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
        let mut verdicts = Vec::new();
        for out in OUT_VOXELS {
            for yaw in YAWS {
                let (cam, eye) = camera(&world, focus, yaw, out);
                if let Some(why) = rejected(&world, &flora, eye, focus) {
                    eprintln!("hosted_capture: sensor {name} {id} {:.1} m yaw {yaw}: rejected: {why}", out * 0.125);
                    verdicts.push(json!({"out_m": out * 0.125, "yaw": yaw, "rejected": why}));
                    continue;
                }
                aim(live, cam, &format!("{name} {id} yaw {yaw}"))?;
                let (_, n) = draw(live, cam, size, SensorShow::Patch, SensorEdge::Fade, id)?;
                let n = n.context("no counts")?;
                let hidden = chosen_hidden(&n, id);
                eprintln!("hosted_capture: sensor {name} {id} {:.1} m yaw {yaw}: passes, {hidden} hidden pixels of the animal; {} hidden, {} visible in all",
                    out * 0.125, n.hidden_pixels, n.visible_pixels);
                verdicts.push(json!({"out_m": out * 0.125, "yaw": yaw, "hidden_pixels": hidden, "counts": n}));
                yaws.push((yaw, cam, hidden, n));
            }
            if !yaws.is_empty() {
                break;
            }
        }
        if yaws.is_empty() {
            eprintln!("hosted_capture: sensor {name} {id}: no yaw passes at 5 to 9 m; the 7 m yaw with the most hidden pixels is kept");
            for yaw in YAWS {
                let (cam, _) = camera(&world, focus, yaw, OUT_VOXELS[0]);
                aim(live, cam, &format!("{name} {id} yaw {yaw} (none passed)"))?;
                let (_, n) = draw(live, cam, size, SensorShow::Patch, SensorEdge::Fade, id)?;
                let n = n.context("no counts")?;
                yaws.push((yaw, cam, chosen_hidden(&n, id), n));
            }
        }
        let (yaw, cam, hidden, _) = yaws.iter().max_by_key(|y| y.2).cloned().context("no yaw")?;
        aim(live, cam, &format!("{name} {id} kept yaw {yaw}"))?;
        let mut drawn = serde_json::Map::new();
        for (show, edge, label) in options() {
            let (rgba, n) = draw(live, cam, size, show, edge, id)?;
            cubarium_gpu::target::write_png(&dir.join(format!("{name}-{id}-{label}.png")), size.0, size.1, &rgba)?;
            drawn.insert(label.to_owned(), json!(n));
        }
        record.push(json!({
            "id": id, "name": name, "focus": focus, "kept_yaw": yaw, "kept_hidden_pixels": hidden,
            "camera": {"yaw": cam.yaw_deg, "pitch": cam.pitch_deg, "distance": cam.zoom, "fov_y": FOV_Y_DEG},
            "yaws": verdicts,
            "drawn": drawn,
        }));
    }
    std::fs::write(dir.join("sensor.json"), serde_json::to_vec_pretty(&json!({
        "size": [size.0, size.1], "tick": world.tick(), "animals": record,
    }))?)?;
    Ok(())
}
