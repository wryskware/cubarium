//! SENSOR (`--sensor-animals ID,...`): stills of the drone's sensor view, stage 1. For each
//! animal named (by its fauna id), the sensor chooses that animal alone, and a first-person
//! perspective camera (the core's field of view) 20 voxels above the ground and 56 voxels out
//! looks at it from eight yaws. A yaw is rejected where the eye is within 1.5 m of a stand of
//! vaulttree, umbrellafrond or bloomcrown, or where terrain or such a stand's trunk crosses the
//! first half of the line from the eye to the animal (each yaw's verdict is printed); if none
//! passes, 40, 48, 64 and 72 voxels out are tried in turn. Of the yaws that pass, the one whose
//! frame records the most hidden pixels of the animal is kept, and drawn four ways: today's
//! picture and Wrysk's B made tight, its edge Wrysk's Scan.
//! `OUT/sensor/<name>-<id>-tight-{normal,fade,rim,scan}.png` and `OUT/sensor/sensor.json` (every
//! yaw's counts, the kept one, the bytes held and the passes added).
//!
//! The light is held at the save's day at noon through the capture switches (as `--light-sheet`
//! does), so the world is not run forward to daylight and the animals stay where the save put
//! them.
//!
//! SENSOR stage 2: the stills are today's picture and the sensor's (`<name>-<id>-stage2-scan.png`,
//! Wrysk's Scan edge); `--sensor-yaws` tries only those
//! yaws (the earlier stills' kept one, for the same camera). `--sensor-pan ID,...`: for each, a
//! 3-second real-time clip under Smooth (the app's default antialiasing) of the camera sliding
//! sideways past the animal at 2 m/s with the sensor on, stepped 1/60 s a frame
//! (`<name>-<id>-stage2-pan.mp4`), to show the patch leaves no trail. SENSOR-RECT: the slide is
//! one of the stills' cameras whose every frame's eye keeps clear of terrain, trunks and
//! crowns (and no tall crown crosses the near half of its line of sight), the one that finds
//! the animal hidden most ([`pan_path`]); `sensor.json` holds each frame's counts.

use super::*;
use cubarium_gpu::wgpu_backend::render_core::sensor::{SensorAnimals, SensorCounts, SensorPalette, SensorShow, SensorStyle};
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

fn options() -> [(SensorShow, &'static str); 2] {
    [(SensorShow::Off, "stage2-normal"), (SensorShow::Patch, "stage2-scan")]
}

/// The pan: seconds, frames a second, and the camera's sideways speed (voxels a second: 2 m/s).
const PAN_S: f32 = 3.0;
const PAN_FPS: u32 = 60;
const PAN_VOXELS_S: f32 = 16.0;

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

/// SENSOR-RECT: a plant's crown as the pan keeps clear of it: a cylinder round its site, of
/// its crown's radius times 1.25 plus 2 voxels, from its foot to 2 voxels over its crown's
/// height (the sim's crown, widened for the drawn model's leaves).
struct Crown {
    species: Species,
    at: [f32; 2],
    radius: f32,
    foot: f32,
    top: f32,
}

impl Crown {
    fn holds(&self, p: [f32; 3]) -> bool {
        (p[0] - self.at[0]).hypot(p[2] - self.at[1]) < self.radius && p[1] >= self.foot && p[1] <= self.top
    }
}

/// The crowns of every stand that is not ground cover within `near` voxels (flat) of `focus`.
fn crowns(flora: &Flora, vm: f64, focus: [f32; 3], near: f32) -> Vec<Crown> {
    let view = flora.view();
    view.stands.into_iter().filter_map(|st| {
        let sc = view.config.species(st.species);
        let at = [st.site.x as f32 + 0.5, st.site.z as f32 + 0.5];
        if sc.ground_cover || (at[0] - focus[0]).hypot(at[1] - focus[2]) > near {
            return None;
        }
        let foot = st.site.y as f32 + 1.0;
        Some(Crown { species: st.species, at, radius: 1.25 * sc.crown_radius(st.wood, vm) as f32 + 2.0, foot,
            top: foot + sc.crown_height(st.wood, vm) as f32 + 2.0 })
    }).collect()
}

/// Why the drone may not stand at `eye` during the pan (`None`: it may): the stills' rule
/// ([`rejected`]), the eye inside any plant's crown or within 2 voxels of the ground under it,
/// or a tall plant's crown across the near half of the line of sight.
fn pan_rejected(world: &World, flora: &Flora, crowns: &[Crown], eye: [f32; 3], focus: [f32; 3]) -> Option<String> {
    if let Some(why) = rejected(world, flora, eye, focus) {
        return Some(why);
    }
    if let Some(c) = crowns.iter().find(|c| c.holds(eye)) {
        return Some(format!("eye inside a {:?} crown", c.species));
    }
    let view = world.view();
    let (w, d) = (i64::from(view.config.width), view.config.depth);
    if let Some(y) = view.surface_y((eye[0].floor() as i64).rem_euclid(w), (eye[2].floor().max(0.0) as u32).min(d - 1))
        && eye[1] < y as f32 + 3.0
    {
        return Some("eye within 2 voxels of the ground".to_owned());
    }
    let steps = 200;
    for k in 1..=steps {
        let t = 0.5 * k as f32 / steps as f32;
        let p: [f32; 3] = std::array::from_fn(|a| eye[a] + t * (focus[a] - eye[a]));
        if let Some(c) = crowns.iter().find(|c| TALL.contains(&c.species) && c.holds(p)) {
            return Some(format!("a {:?} crown across the line at {:.0} % of the way", c.species, 100.0 * t));
        }
    }
    None
}

/// The pan's camera `i` of `frames` from the camera `cam`: slid sideways (across its view,
/// level), evenly, from `half` voxels to one side to `half` to the other.
fn pan_camera(cam: CoreCamera, i: u32, frames: u32, half: f32) -> CoreCamera {
    let (s, c) = cam.yaw_deg.to_radians().sin_cos();
    let right = [c, 0.0, -s];
    let along = -half + 2.0 * half * i as f32 / (frames - 1).max(1) as f32;
    CoreCamera { focus: std::array::from_fn(|k| cam.focus[k] + right[k] * along), ..cam }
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

/// Draw `cam` with the sensor showing `show` (three frames, the last kept) and its
/// counts.
fn draw(live: &Live, cam: CoreCamera, size: (u32, u32), show: SensorShow, id: u64) -> Result<(Vec<u8>, Option<SensorCounts>)> {
    draw_styled(live, cam, size, show, SensorAnimals::of(&[id]), |_| {})
}

/// [`draw`] for the animals `chosen`, the patch's style changed by `edit` (SENSOR-LOOKS).
fn draw_styled(live: &Live, cam: CoreCamera, size: (u32, u32), show: SensorShow, chosen: SensorAnimals,
    edit: impl FnOnce(&mut SensorStyle)) -> Result<(Vec<u8>, Option<SensorCounts>)> {
    live.host.with_frozen_free_view(cam, size, |gpu, r, core, mut look| {
        edit(&mut look.sensor.patch);
        look.sensor.show = show;
        look.sensor.animals = chosen;
        look.sensor.dt = f32::INFINITY;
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
    let yaws_tried: Vec<f32> = if args.sensor_yaws.is_empty() { YAWS.to_vec() } else { args.sensor_yaws.clone() };
    let mut record = Vec::new();
    let mut kept = std::collections::BTreeMap::new();
    let mut ids = args.sensor_animals.clone();
    ids.extend(args.sensor_pan.iter().filter(|id| !args.sensor_animals.contains(id)));
    for &id in &ids {
        let a = fauna.view().animals.iter().find(|a| a.id == id).with_context(|| format!("no animal {id} in the save"))?;
        let name = a.founder.map_or("animal".to_owned(), |f| match f {
            cubarium_voxel_fauna::Founder::Chorister => "veilhound".to_owned(),
            other => format!("{other:?}").to_lowercase(),
        });
        let focus = [(a.pose.x / vm) as f32, (a.pose.y_m / vm) as f32 + MIDDLE_VOXELS, (a.pose.z / vm) as f32];
        let mut yaws = Vec::new();
        let mut verdicts = Vec::new();
        for out in OUT_VOXELS {
            for &yaw in &yaws_tried {
                let (cam, eye) = camera(&world, focus, yaw, out);
                if let Some(why) = rejected(&world, &flora, eye, focus) {
                    eprintln!("hosted_capture: sensor {name} {id} {:.1} m yaw {yaw}: rejected: {why}", out * 0.125);
                    verdicts.push(json!({"out_m": out * 0.125, "yaw": yaw, "rejected": why}));
                    continue;
                }
                aim(live, cam, &format!("{name} {id} yaw {yaw}"))?;
                let (_, n) = draw(live, cam, size, SensorShow::Patch, id)?;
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
            for &yaw in &yaws_tried {
                let (cam, _) = camera(&world, focus, yaw, OUT_VOXELS[0]);
                aim(live, cam, &format!("{name} {id} yaw {yaw} (none passed)"))?;
                let (_, n) = draw(live, cam, size, SensorShow::Patch, id)?;
                let n = n.context("no counts")?;
                yaws.push((yaw, cam, chosen_hidden(&n, id), n));
            }
        }
        let (yaw, cam, hidden, _) = yaws.iter().max_by_key(|y| y.2).cloned().context("no yaw")?;
        kept.insert(id, (name.clone(), cam, focus));
        if !args.sensor_animals.contains(&id) {
            continue;
        }
        aim(live, cam, &format!("{name} {id} kept yaw {yaw}"))?;
        let mut drawn = serde_json::Map::new();
        for (show, label) in options() {
            let (rgba, n) = draw(live, cam, size, show, id)?;
            cubarium_gpu::target::write_png(&dir.join(format!("{name}-{id}-{label}.png")), size.0, size.1, &rgba)?;
            drawn.insert(label.to_owned(), json!(n));
        }
        // SENSOR-LOOKS (question 5): the patch in each palette.
        for (palette, label) in [(SensorPalette::Cyber, "palette-cyber"), (SensorPalette::Player, "palette-player")]
            .into_iter().filter(|_| args.sensor_palettes) {
            let (rgba, n) = draw_styled(live, cam, size, SensorShow::Patch, SensorAnimals::of(&[id]), |s| s.palette = palette)?;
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
    let mut pans = Vec::new();
    for &id in &args.sensor_pan {
        let (name, cam, focus) = kept.get(&id).cloned().context("no kept camera for the pan")?;
        let (cam, path) = pan_path(live, &world, &flora, vm, &name, id, focus, cam, &YAWS, size)?;
        let mut p = pan(live, &dir, &name, id, cam, size)?;
        p["path"] = path;
        pans.push(p);
    }
    std::fs::write(dir.join("sensor.json"), serde_json::to_vec_pretty(&json!({
        "size": [size.0, size.1], "tick": world.tick(), "animals": record, "pans": pans,
    }))?)?;
    Ok(())
}

/// SENSOR-RECT: the pan's camera: of the stills' cameras (all eight yaws whatever
/// `--sensor-yaws` keeps for the stills, 7 m out, then 5 to 9 m), those whose whole slide keeps clear ([`pan_rejected`] at each of its frames' eyes);
/// of those (at most 6, the stills' kept camera first), the one whose start, middle and end
/// frames find the animal hidden most often, then with the most hidden pixels. `kept`, the
/// stills' camera, when none is clear (said, and recorded).
#[allow(clippy::too_many_arguments)]
fn pan_path(live: &mut Live, world: &World, flora: &Flora, vm: f64, name: &str, id: u64, focus: [f32; 3], kept: CoreCamera,
    yaws: &[f32], size: (u32, u32)) -> Result<(CoreCamera, serde_json::Value)> {
    let frames = (PAN_S * PAN_FPS as f32) as u32;
    let half = 0.5 * PAN_S * PAN_VOXELS_S;
    let crowns = crowns(flora, vm, focus, 160.0);
    let mut clear = Vec::new();
    let mut verdicts = Vec::new();
    let mut tried: Vec<(f32, f32)> = Vec::new();
    let kept_at = OUT_VOXELS.into_iter().flat_map(|out| yaws.iter().map(move |&y| (y, out)))
        .find(|&(y, out)| (y - kept.yaw_deg).abs() < 1e-3 && (camera(world, focus, y, out).0.zoom - kept.zoom).abs() < 1e-3);
    tried.extend(kept_at);
    tried.extend(OUT_VOXELS.into_iter().flat_map(|out| yaws.iter().map(move |&y| (y, out))).filter(|c| Some(*c) != kept_at));
    for (yaw, out) in tried {
        let (cam, eye) = camera(world, focus, yaw, out);
        let shift = |e: [f32; 3], c: CoreCamera| { let d: [f32; 3] = std::array::from_fn(|k| c.focus[k] - cam.focus[k]); std::array::from_fn(|k| e[k] + d[k]) };
        let why = (0..frames).find_map(|i| {
            let c = pan_camera(cam, i, frames, half);
            pan_rejected(world, flora, &crowns, shift(eye, c), c.focus).map(|w| format!("frame {i}: {w}"))
        });
        eprintln!("hosted_capture: sensor pan {name} {id} {:.1} m yaw {yaw}: {}", out * 0.125, why.as_deref().unwrap_or("clear"));
        verdicts.push(json!({"out_m": out * 0.125, "yaw": yaw, "rejected": why}));
        if why.is_none() {
            clear.push((yaw, out, cam));
            if clear.len() >= 6 {
                break;
            }
        }
    }
    if clear.is_empty() {
        eprintln!("hosted_capture: sensor pan {name} {id}: no clear slide; the stills' camera is kept");
        return Ok((kept, json!({"clear": false, "tried": verdicts})));
    }
    let mut best: Option<(u32, u64, f32, f32, CoreCamera)> = None;
    let mut sampled = Vec::new();
    for (yaw, out, cam) in clear {
        let mut seen = 0u32;
        let mut pixels = 0u64;
        for i in [0, frames / 2, frames - 1] {
            let c = pan_camera(cam, i, frames, half);
            aim(live, c, &format!("{name} {id} pan sample"))?;
            let (_, n) = draw(live, c, size, SensorShow::Patch, id)?;
            let hidden = chosen_hidden(&n.context("no counts")?, id);
            seen += u32::from(hidden > 0);
            pixels += u64::from(hidden);
        }
        eprintln!("hosted_capture: sensor pan {name} {id} {:.1} m yaw {yaw}: hidden at {seen} of 3 samples, {pixels} pixels", out * 0.125);
        sampled.push(json!({"out_m": out * 0.125, "yaw": yaw, "hidden_samples": seen, "hidden_pixels": pixels}));
        if best.as_ref().is_none_or(|b| (seen, pixels) > (b.0, b.1)) {
            best = Some((seen, pixels, yaw, out, cam));
        }
    }
    let (_, _, yaw, out, cam) = best.context("no pan")?;
    Ok((cam, json!({"clear": true, "yaw": yaw, "out_m": out * 0.125, "tried": verdicts, "sampled": sampled})))
}

/// The camera `cam` slid sideways (across its view, level) past animal `id` at
/// [`PAN_VOXELS_S`], from as far to one side to as far to the other over [`PAN_S`], drawn each
/// 1/60 s under Smooth with the sensor on (eased on that clock), as a real-time MP4; and each
/// frame's sensor counts (the patch's pixels, the passes).
fn pan(live: &mut Live, dir: &Path, name: &str, id: u64, cam: CoreCamera, size: (u32, u32)) -> Result<serde_json::Value> {
    live.host.set_antialiasing(cubarium_voxel::registry::Antialiasing::Smooth);
    aim(live, cam, &format!("{name} {id} pan"))?;
    let frames = (PAN_S * PAN_FPS as f32) as u32;
    let half = 0.5 * PAN_S * PAN_VOXELS_S;
    let path = dir.join(format!("{name}-{id}-stage2-pan.mp4"));
    let counts = live.host.with_frozen_free_view(cam, size, |gpu, r, core, mut look| {
        anyhow::ensure!(look.temporal.is_some(), "the pan wants Smooth");
        look.sensor.show = SensorShow::Patch;
        look.sensor.animals = SensorAnimals::of(&[id]);
        look.sensor.dt = 1.0 / PAN_FPS as f32;
        let mut counts = Vec::new();
        movie(&path, size, frames, |i| {
            let c = pan_camera(cam, i, frames, half);
            let rgba = core.render(gpu, r, &c.view(size), look, size)?.0;
            counts.push(core.sensor_counts(gpu)?);
            Ok(rgba)
        })?;
        Ok(counts)
    })?;
    live.host.set_antialiasing(cubarium_voxel::registry::Antialiasing::FourSamples);
    eprintln!("hosted_capture: sensor {name} {id} pan: {} frames to {}", counts.len(), path.display());
    Ok(json!({"id": id, "name": name, "file": path.file_name().map(|f| f.to_string_lossy().into_owned()),
        "frames": counts.len(), "patch_pixels": counts.iter().map(|n| n.patch_pixels).collect::<Vec<_>>(),
        "drawn": counts.iter().filter(|n| n.drawn).count(), "last": counts.last(),
        // SENSOR-RECT: each frame's rect, the chosen animal's recorded and planned boxes, its
        // reach, hidden pixels and fragments, and whether its cubes and a fine model drew.
        "rect_pixels": counts.iter().map(|n| n.rect_pixels).collect::<Vec<_>>(),
        "frames_detail": counts.iter().map(|n| json!({"rect": n.rect_pixels, "patch": n.patch_pixels, "drawn": n.drawn,
            "armed": n.armed, "slot": n.slots.iter().find(|s| s.animal == id)})).collect::<Vec<_>>(),
        "hidden_frames": counts.iter().filter(|n| chosen_hidden(n, id) > 0).count()}))
}

/// `frames` pictures of `size` from `get`, piped to x264 at 60 a second (as WORKING_REFERENCE's
/// films: yuv444p, crf 12).
fn movie(path: &Path, size: (u32, u32), frames: u32, mut get: impl FnMut(u32) -> Result<Vec<u8>>) -> Result<()> {
    use std::io::Write;
    let mut child = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", size.0, size.1),
            "-r", &PAN_FPS.to_string(), "-i", "-", "-c:v", "libx264", "-threads", "4", "-preset", "slow", "-crf", "12",
            "-pix_fmt", "yuv444p", "-movflags", "+faststart"])
        .arg(path).stdin(std::process::Stdio::piped()).spawn().context("ffmpeg")?;
    let mut pipe = child.stdin.take().context("encoder stdin")?;
    let sent: Result<()> = (0..frames).try_for_each(|i| { pipe.write_all(&get(i)?)?; Ok(()) });
    drop(pipe);
    let status = child.wait()?;
    sent?;
    anyhow::ensure!(status.success(), "encoding {} failed", path.display());
    Ok(())
}

fn spread(v: &mut [f64]) -> serde_json::Value {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v.get(((v.len() as f64 - 1.0) * q).round() as usize).copied();
    json!({"median": at(0.5), "p10": at(0.1), "p90": at(0.9)})
}

/// SENSOR stage 2's timing (`--sensor-cost ID,...`): each animal's camera as the stills take it
/// (`--sensor-yaws` to fix the yaw), the sensor choosing by the app's interim rule from that
/// camera's eye; the camera with the most chosen animals hidden is kept and timed under the
/// run's antialiasing at the run's size: sensor off, on, off, each `--cost-warm` frames then
/// `--cost-frames` timed. Reports each arm's whole frame and every lap (the core's GPU
/// timestamps, [`STAMP_LAPS`]; SENSOR-TRIM: the sensor's own passes in `sensor_arm`,
/// `sensor_field` and `sensor_composite`, its record inside the animal passes' laps, the marks'
/// reads in `temporal`), and each lap's on less the mean of the two offs (`extra`, ms, the
/// laps that moved by 0.005 ms or more); and the on arm's counts.
pub fn cost(args: &Args, live: &mut Live, out: &Path, cfg: &cubarium_voxel::Config) -> Result<()> {
    use cubarium::sink::gpu::voxel::hosted::{free_cam::Wraps, sensor_choice};
    use cubarium_gpu::wgpu_backend::render_core::STAMP_LAPS;
    let dir = out.join("sensor");
    std::fs::create_dir_all(&dir)?;
    let (world, _flora, fauna) = live.copy_world(Duration::from_secs(30))?;
    let vm = cfg.voxel_m;
    let years = world.year().map_or(0.25, |y| y.number as f64 + y.phase);
    let (day, year) = year::switches(&cfg.day, &cfg.year.season_at(&cfg.day, years), 0.5);
    live.host.free_edit_look(|look| {
        look.capture_day = Some(day);
        look.capture_year = Some(year);
    });
    let view = world.view();
    let wraps = Wraps::of(view.config.width, view.config.depth, view.config.topology.wraps_z());
    let sensor = cubarium::voxel::sensor_view::SensorConfig::default();
    let animals: Vec<(u64, [f32; 3])> = fauna.view().animals.iter()
        .map(|a| (a.id, [(a.pose.x / vm) as f32, (a.pose.y_m / vm) as f32, (a.pose.z / vm) as f32])).collect();
    let size = live.size;
    let yaws: Vec<f32> = if args.sensor_yaws.is_empty() { YAWS.to_vec() } else { args.sensor_yaws.clone() };
    let mut best: Option<(usize, CoreCamera, Vec<u64>, u64)> = None;
    let mut tried = Vec::new();
    for &id in &args.sensor_cost {
        let a = animals.iter().find(|a| a.0 == id).with_context(|| format!("no animal {id} in the save"))?;
        let focus = [a.1[0], a.1[1] + MIDDLE_VOXELS, a.1[2]];
        for &yaw in &yaws {
            let (cam, _) = camera(&world, focus, yaw, OUT_VOXELS[0]);
            let chosen = sensor_choice(Some(id), cam.eye(), &animals, Some(sensor.range_m / vm as f32), sensor.most, wraps);
            aim(live, cam, &format!("cost {id} yaw {yaw}"))?;
            let n = live.host.with_frozen_free_view(cam, size, |gpu, r, core, mut look| {
                look.sensor.show = SensorShow::Patch;
                look.sensor.animals = SensorAnimals::of(&chosen);
                look.sensor.dt = f32::INFINITY;
                for _ in 0..3 {
                    core.render(gpu, r, &cam.view(size), look, size)?;
                }
                core.sensor_counts(gpu)
            })?;
            let hidden = n.slots.iter().filter(|s| s.hidden_pixels > 0).count();
            eprintln!("hosted_capture: sensor cost {id} yaw {yaw}: {} chosen, {hidden} hidden, {} rect pixels", chosen.len(), n.rect_pixels);
            tried.push(json!({"animal": id, "yaw": yaw, "chosen": chosen.len(), "hidden": hidden, "counts": n}));
            if best.as_ref().is_none_or(|b| hidden > b.0) {
                best = Some((hidden, cam, chosen, id));
            }
        }
    }
    let (hidden, cam, chosen, id) = best.context("no camera")?;
    if hidden < 3 {
        eprintln!("hosted_capture: sensor cost: the best camera has only {hidden} chosen animals hidden (asked for 3)");
    }
    aim(live, cam, &format!("cost {id} kept"))?;
    let (warm, frames) = (args.cost_warm, args.cost_frames.max(1));
    let arms = live.host.with_frozen_free_view(cam, size, |gpu, r, core, look| {
        anyhow::ensure!(core.render(gpu, r, &cam.view(size), look, size)?.1.is_some(), "no GPU timestamps on this device");
        let mut arms = Vec::new();
        for (name, on) in [("off", false), ("on", true), ("off-again", false)] {
            let mut look = look;
            if on {
                look.sensor.show = SensorShow::Patch;
                look.sensor.animals = SensorAnimals::of(&chosen);
                look.sensor.dt = 1.0 / 60.0;
            }
            for _ in 0..warm {
                core.render(gpu, r, &cam.view(size), look, size)?;
            }
            let mut pass: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
            for _ in 0..frames {
                if let Some(t) = core.render(gpu, r, &cam.view(size), look, size)?.1 {
                    pass.entry("frame").or_default().push(t.frame());
                    for (k, l) in STAMP_LAPS.iter().enumerate() {
                        pass.entry(l).or_default().push(t.laps[k]);
                    }
                }
            }
            let counts = if on { Some(core.sensor_counts(gpu)?) } else { None };
            let passes: std::collections::BTreeMap<&str, serde_json::Value> = pass.iter_mut().map(|(k, v)| (*k, spread(v))).collect();
            arms.push(json!({"arm": name, "frames": pass.get("frame").map_or(0, Vec::len), "passes": passes, "counts": counts}));
        }
        // SENSOR-TRIM: each lap's on less the mean of the two offs, the laps that moved.
        let median = |arm: &serde_json::Value, l: &str| arm["passes"][l]["median"].as_f64();
        let extra: serde_json::Map<String, serde_json::Value> = std::iter::once("frame").chain(STAMP_LAPS.iter().copied())
            .filter_map(|l| {
                let d = median(&arms[1], l)? - 0.5 * (median(&arms[0], l)? + median(&arms[2], l)?);
                (l == "frame" || d.abs() >= 0.005).then(|| (l.to_owned(), json!((d * 1e4).round() / 1e4)))
            }).collect();
        eprintln!("hosted_capture: sensor cost: on less off by lap (ms): {}", serde_json::Value::Object(extra.clone()));
        Ok(json!({"adapter": gpu.name, "temporal": look.temporal.map(|t| t.render_ratio), "fsr": look.fsr.is_some(), "arms": arms, "extra": extra}))
    })?;
    std::fs::write(dir.join("sensor-cost.json"), serde_json::to_vec_pretty(&json!({
        "size": [size.0, size.1], "tick": world.tick(), "kept": {"animal": id, "camera": {"yaw": cam.yaw_deg, "pitch": cam.pitch_deg,
        "distance": cam.zoom, "focus": cam.focus}, "chosen": chosen, "hidden": hidden}, "tried": tried, "timed": arms,
    }))?)?;
    Ok(())
}

/// SENSOR-TRIM (`--sensor-which ID,...`): pictures for "which animals get a patch", one camera
/// drawn as each option would choose: A the animal picked on the drone screen alone; B the
/// interim rule (the picked one, then every other within the range of the eye, nearest first,
/// 16 in all: [`sensor_choice`]); C every animal the plants hide in view at any range (16 at
/// most, nearest first). The camera is the stills' (7 m out, 2.5 m up) round one of the named
/// animals at one of the yaws (`--sensor-yaws`, else all eight) the stills' rule lets the eye
/// stand at; of those, the first that shows the picked animal hidden, another hidden within the
/// range (B differs from A) and one hidden beyond it (C differs from B), else the one closest
/// to that. Which animals in view the plants hide is found by drawing: the animals whose
/// middle lands in the picture, nearest first, chosen 15 at a time beside the picked one (at
/// most 60), each with hidden pixels in the record is hidden. Drawn under the run's
/// antialiasing with the patches wholly in: `<name>-<id>-which-{normal,a,b,c}.png` and
/// `which.json` (every camera tried, the lists with their distances, each picture's counts).
pub fn which(args: &Args, live: &mut Live, out: &Path, cfg: &cubarium_voxel::Config) -> Result<()> {
    use cubarium::sink::gpu::voxel::hosted::{free_cam::Wraps, sensor_choice};
    const BATCH: usize = 15;
    const BATCHES: usize = 4;
    const STILL_FRAMES: u32 = 16;
    let dir = out.join("sensor");
    std::fs::create_dir_all(&dir)?;
    let (world, flora, fauna) = live.copy_world(Duration::from_secs(30))?;
    let vm = cfg.voxel_m;
    let years = world.year().map_or(0.25, |y| y.number as f64 + y.phase);
    let (day, year) = year::switches(&cfg.day, &cfg.year.season_at(&cfg.day, years), 0.5);
    live.host.free_edit_look(|look| {
        look.capture_day = Some(day);
        look.capture_year = Some(year);
    });
    let view = world.view();
    let wraps = Wraps::of(view.config.width, view.config.depth, view.config.topology.wraps_z());
    let sensor = cubarium::voxel::sensor_view::SensorConfig::default();
    let range = sensor.range_m / vm as f32;
    let animals: Vec<(u64, [f32; 3])> = fauna.view().animals.iter()
        .map(|a| (a.id, [(a.pose.x / vm) as f32, (a.pose.y_m / vm) as f32, (a.pose.z / vm) as f32])).collect();
    let size = live.size;
    let yaws: Vec<f32> = if args.sensor_yaws.is_empty() { YAWS.to_vec() } else { args.sensor_yaws.clone() };
    // The sensor's counts for `cam` with `ids` chosen (three frames, the patches wholly in).
    let probe = |live: &Live, cam: CoreCamera, ids: &[u64]| live.host.with_frozen_free_view(cam, size, |gpu, r, core, mut look| {
        look.sensor.show = SensorShow::Patch;
        look.sensor.animals = SensorAnimals::of(ids);
        look.sensor.dt = f32::INFINITY;
        for _ in 0..3 {
            core.render(gpu, r, &cam.view(size), look, size)?;
        }
        core.sensor_counts(gpu)
    });
    struct Found { id: u64, name: String, yaw: f32, cam: CoreCamera, b: Vec<u64>, c: Vec<u64>, dist: std::collections::BTreeMap<u64, f32>,
        picked_hidden: u32, b_others: usize, c_beyond: usize }
    let mut best: Option<((bool, usize, usize, u32), Found)> = None;
    let mut tried = Vec::new();
    for &id in &args.sensor_which {
        let a = fauna.view().animals.iter().find(|a| a.id == id).with_context(|| format!("no animal {id} in the save"))?;
        let name = a.founder.map_or("animal".to_owned(), |f| match f {
            cubarium_voxel_fauna::Founder::Chorister => "veilhound".to_owned(),
            other => format!("{other:?}").to_lowercase(),
        });
        let focus = [(a.pose.x / vm) as f32, (a.pose.y_m / vm) as f32 + MIDDLE_VOXELS, (a.pose.z / vm) as f32];
        // 7 m out, then 5 to 9 m where no yaw passes at 7 (as the stills).
        let mut passed_at: Option<f32> = None;
        for (out, yaw) in OUT_VOXELS.into_iter().flat_map(|out| yaws.iter().map(move |&y| (out, y))) {
            if passed_at.is_some_and(|at| at != out) {
                break;
            }
            let (cam, eye) = camera(&world, focus, yaw, out);
            if let Some(why) = rejected(&world, &flora, eye, focus) {
                eprintln!("hosted_capture: sensor which {name} {id} {:.1} m yaw {yaw}: rejected: {why}", out * 0.125);
                tried.push(json!({"animal": id, "out_m": out * 0.125, "yaw": yaw, "rejected": why}));
                continue;
            }
            passed_at = Some(out);
            aim(live, cam, &format!("which {name} {id} yaw {yaw}"))?;
            let eye = cam.eye();
            let shown = cam.view(size);
            let metres = |pos: [f32; 3]| {
                let (dx, dz) = wraps.short(eye, pos);
                (dx.hypot(pos[1] - eye[1]).hypot(dz)) * vm as f32
            };
            let dist: std::collections::BTreeMap<u64, f32> = animals.iter().map(|&(a, pos)| (a, metres(pos))).collect();
            let b = sensor_choice(Some(id), eye, &animals, Some(range), sensor.most, wraps);
            // The others whose middle lands in the picture (a tenth's margin), nearest first.
            let mut in_view: Vec<(f32, u64)> = animals.iter().filter(|a| a.0 != id).filter_map(|&(a, pos)| {
                let (dx, dz) = wraps.short(eye, pos);
                let p = [eye[0] + dx, pos[1] + MIDDLE_VOXELS, eye[2] + dz];
                let [x, y, _] = shown.project_drawn(p, size)?;
                let (w, h) = (size.0 as f32, size.1 as f32);
                (x > -0.1 * w && x < 1.1 * w && y > -0.1 * h && y < 1.1 * h).then_some((dist[&a], a))
            }).collect();
            in_view.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            let mut hidden: Vec<(f32, u64)> = Vec::new();
            let mut picked_hidden = 0;
            for batch in in_view.chunks(BATCH).take(BATCHES) {
                let ids: Vec<u64> = std::iter::once(id).chain(batch.iter().map(|x| x.1)).collect();
                let n = probe(live, cam, &ids)?;
                for s in n.slots.iter().filter(|s| s.hidden_pixels > 0) {
                    if s.animal == id { picked_hidden = picked_hidden.max(s.hidden_pixels); } else { hidden.push((dist[&s.animal], s.animal)); }
                }
            }
            if in_view.is_empty() {
                picked_hidden = chosen_hidden(&probe(live, cam, &[id])?, id);
            }
            hidden.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            let mut c: Vec<(f32, u64)> = hidden.clone();
            if picked_hidden > 0 { c.push((dist[&id], id)); }
            c.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            let c: Vec<u64> = c.into_iter().map(|x| x.1).take(sensor.most).collect();
            let b_others = b.iter().filter(|&&a| a != id && hidden.iter().any(|h| h.1 == a)).count();
            let c_beyond = c.iter().filter(|&&a| dist[&a] > sensor.range_m).count();
            eprintln!("hosted_capture: sensor which {name} {id} yaw {yaw}: {} in view, {} hidden; picked {picked_hidden} hidden px; B hides {b_others} others, C {c_beyond} beyond {} m",
                in_view.len(), hidden.len(), sensor.range_m);
            tried.push(json!({"animal": id, "out_m": out * 0.125, "yaw": yaw, "in_view": in_view.len(), "probed": in_view.len().min(BATCH * BATCHES),
                "hidden": hidden.iter().map(|h| json!({"animal": h.1, "m": h.0})).collect::<Vec<_>>(),
                "picked_hidden_pixels": picked_hidden, "b_hidden_others": b_others, "c_beyond": c_beyond}));
            let score = (picked_hidden > 0 && b_others > 0 && c_beyond > 0, b_others.min(c_beyond), b_others + c_beyond, picked_hidden);
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, Found { id, name: name.clone(), yaw, cam, b, c, dist, picked_hidden, b_others, c_beyond }));
            }
        }
    }
    let (score, f) = best.context("no camera the eye may stand at")?;
    if !score.0 {
        eprintln!("hosted_capture: sensor which: no camera shows the picked animal hidden, another hidden within {} m and one beyond; the closest is kept ({} {} yaw {})",
            sensor.range_m, f.name, f.id, f.yaw);
    }
    aim(live, f.cam, &format!("which {} {} kept yaw {}", f.name, f.id, f.yaw))?;
    let options: [(&str, SensorShow, Vec<u64>); 4] = [
        ("normal", SensorShow::Off, Vec::new()),
        ("a", SensorShow::Patch, vec![f.id]),
        ("b", SensorShow::Patch, f.b.clone()),
        ("c", SensorShow::Patch, f.c.clone()),
    ];
    let mut drawn = serde_json::Map::new();
    for (label, show, ids) in options {
        let (rgba, n) = live.host.with_frozen_free_view(f.cam, size, |gpu, r, core, mut look| {
            look.sensor.show = show;
            look.sensor.animals = SensorAnimals::of(&ids);
            look.sensor.dt = f32::INFINITY;
            let mut rgba = Vec::new();
            for _ in 0..STILL_FRAMES {
                rgba = core.render(gpu, r, &f.cam.view(size), look, size)?.0;
            }
            let n = if show == SensorShow::Off { None } else { Some(core.sensor_counts(gpu)?) };
            Ok((rgba, n))
        })?;
        cubarium_gpu::target::write_png(&dir.join(format!("{}-{}-which-{label}.png", f.name, f.id)), size.0, size.1, &rgba)?;
        let list: Vec<serde_json::Value> = ids.iter().map(|a| json!({"animal": a, "m": (f.dist[a] * 100.0).round() / 100.0,
            "hidden_pixels": n.as_ref().map_or(0, |n| chosen_hidden(n, *a))})).collect();
        let patches = n.as_ref().map_or(0, |n| n.slots.iter().filter(|s| s.reach > 0.0).count());
        eprintln!("hosted_capture: sensor which {label}: {} chosen, {patches} patches, {} patch pixels", ids.len(), n.as_ref().map_or(0, |n| n.patch_pixels));
        drawn.insert(label.to_owned(), json!({"chosen": list, "patches": patches, "counts": n}));
    }
    std::fs::write(dir.join("which.json"), serde_json::to_vec_pretty(&json!({
        "size": [size.0, size.1], "tick": world.tick(), "range_m": sensor.range_m,
        "kept": {"animal": f.id, "yaw": f.yaw, "camera": {"yaw": f.cam.yaw_deg, "pitch": f.cam.pitch_deg, "distance": f.cam.zoom, "focus": f.cam.focus},
            "differs": score.0, "picked_hidden_pixels": f.picked_hidden, "b_hidden_others": f.b_others, "c_beyond": f.c_beyond},
        "drawn": drawn, "tried": tried,
    }))?)?;
    Ok(())
}

/// SENSOR-LOOKS (`--sensor-ground ID,...`, look question 3): for each animal, the stills'
/// camera (7 m out, 2.5 m up, then 5 to 9 m) at the yaw (of all eight, whatever
/// `--sensor-yaws` says) the stills' rule lets the eye stand at
/// where terrain hides the most of it (its hidden pixels with `through_ground` on less those
/// with it off), drawn with the switch off and on (`<name>-<id>-ground-{off,on}.png`); whether
/// terrain stands over its head (`roofed`, from the world's terrain, as the app decides it:
/// then on draws as off); and that camera timed off, on, off (`--cost-warm`, `--cost-frames`
/// a arm; the frame and the animal passes' laps). `sensor/ground.json`.
pub fn ground(args: &Args, live: &mut Live, out: &Path, cfg: &cubarium_voxel::Config) -> Result<()> {
    use cubarium::voxel::sensor_view::roofed;
    use cubarium_gpu::wgpu_backend::render_core::STAMP_LAPS;
    const STILL_FRAMES: u32 = 16;
    let dir = out.join("sensor");
    std::fs::create_dir_all(&dir)?;
    let (world, flora, fauna) = live.copy_world(Duration::from_secs(30))?;
    let vm = cfg.voxel_m;
    let years = world.year().map_or(0.25, |y| y.number as f64 + y.phase);
    let (day, year) = year::switches(&cfg.day, &cfg.year.season_at(&cfg.day, years), 0.5);
    live.host.free_edit_look(|look| {
        look.capture_day = Some(day);
        look.capture_year = Some(year);
    });
    let view = world.view();
    let (w, h, d) = (i64::from(view.config.width), view.config.height, view.config.depth);
    let solid = |lo: [i32; 3], hi: [i32; 3]| (lo[2]..=hi[2]).any(|z| (lo[1]..=hi[1]).any(|y| (lo[0]..=hi[0]).any(|x|
        y >= 0 && (y as u32) < h && z >= 0 && (z as u32) < d && view.material_at(i64::from(x).rem_euclid(w), y as u32, z as u32).is_solid())));
    let size = live.size;
    // Every yaw (`--sensor-yaws` is the other stills' kept yaw, run alongside).
    let yaws = YAWS;
    let mut record = Vec::new();
    for &id in &args.sensor_ground {
        let a = fauna.view().animals.iter().find(|a| a.id == id).with_context(|| format!("no animal {id} in the save"))?;
        let name = a.founder.map_or("animal".to_owned(), |f| match f {
            cubarium_voxel_fauna::Founder::Chorister => "veilhound".to_owned(),
            other => format!("{other:?}").to_lowercase(),
        });
        let feet = [(a.pose.x / vm) as f32, (a.pose.y_m / vm) as f32, (a.pose.z / vm) as f32];
        let focus = [feet[0], feet[1] + MIDDLE_VOXELS, feet[2]];
        let roof = roofed(feet, h, solid);
        let chosen = SensorAnimals::of(&[id]).roofed_where(|_| roof);
        let mut best: Option<(i64, f32, CoreCamera, u32, u32)> = None;
        let mut tried = Vec::new();
        let mut passed_at: Option<f32> = None;
        for (out, yaw) in OUT_VOXELS.into_iter().flat_map(|out| yaws.iter().map(move |&y| (out, y))) {
            if passed_at.is_some_and(|at| at != out) {
                break;
            }
            let (cam, eye) = camera(&world, focus, yaw, out);
            if let Some(why) = rejected(&world, &flora, eye, focus) {
                tried.push(json!({"out_m": out * 0.125, "yaw": yaw, "rejected": why}));
                continue;
            }
            passed_at = Some(out);
            aim(live, cam, &format!("ground {name} {id} yaw {yaw}"))?;
            let hidden = |on: bool| -> Result<u32> {
                let (_, n) = draw_styled(live, cam, size, SensorShow::Patch, chosen, |s| s.through_ground = on)?;
                Ok(chosen_hidden(&n.context("no counts")?, id))
            };
            let (off, on) = (hidden(false)?, hidden(true)?);
            eprintln!("hosted_capture: sensor ground {name} {id} {:.1} m yaw {yaw}: hidden {off} px by plants, {on} px with through_ground", out * 0.125);
            tried.push(json!({"out_m": out * 0.125, "yaw": yaw, "hidden_off": off, "hidden_on": on}));
            let score = i64::from(on) - i64::from(off);
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, yaw, cam, off, on));
            }
        }
        let (score, yaw, cam, off, on) = best.with_context(|| format!("no yaw the eye may stand at round {id}"))?;
        if score <= 0 {
            eprintln!("hosted_capture: sensor ground {name} {id}: terrain hides it at no yaw (kept yaw {yaw})");
        }
        aim(live, cam, &format!("ground {name} {id} kept yaw {yaw}"))?;
        let mut drawn = serde_json::Map::new();
        for (on, label) in [(false, "ground-off"), (true, "ground-on")] {
            let (rgba, n) = live.host.with_frozen_free_view(cam, size, |gpu, r, core, mut look| {
                look.sensor.patch.through_ground = on;
                look.sensor.show = SensorShow::Patch;
                look.sensor.animals = chosen;
                look.sensor.dt = f32::INFINITY;
                let mut rgba = Vec::new();
                for _ in 0..STILL_FRAMES {
                    rgba = core.render(gpu, r, &cam.view(size), look, size)?.0;
                }
                Ok((rgba, core.sensor_counts(gpu)?))
            })?;
            cubarium_gpu::target::write_png(&dir.join(format!("{name}-{id}-{label}.png")), size.0, size.1, &rgba)?;
            drawn.insert(label.to_owned(), json!(n));
        }
        // The cost: off, on, off at this camera, the frame and each lap that moved.
        let (warm, frames) = (args.cost_warm, args.cost_frames.max(1));
        let timed = live.host.with_frozen_free_view(cam, size, |gpu, r, core, look| {
            let mut arms = Vec::new();
            for (arm, on) in [("off", false), ("on", true), ("off-again", false)] {
                let mut look = look;
                look.sensor.patch.through_ground = on;
                look.sensor.show = SensorShow::Patch;
                look.sensor.animals = chosen;
                look.sensor.dt = 1.0 / 60.0;
                for _ in 0..warm {
                    core.render(gpu, r, &cam.view(size), look, size)?;
                }
                let mut pass: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
                for _ in 0..frames {
                    if let Some(t) = core.render(gpu, r, &cam.view(size), look, size)?.1 {
                        pass.entry("frame").or_default().push(t.frame());
                        for (k, l) in STAMP_LAPS.iter().enumerate() {
                            pass.entry(l).or_default().push(t.laps[k]);
                        }
                    }
                }
                let passes: std::collections::BTreeMap<&str, serde_json::Value> = pass.iter_mut().map(|(k, v)| (*k, spread(v))).collect();
                arms.push(json!({"arm": arm, "passes": passes, "counts": core.sensor_counts(gpu)?}));
            }
            let median = |arm: &serde_json::Value, l: &str| arm["passes"][l]["median"].as_f64();
            let extra: serde_json::Map<String, serde_json::Value> = std::iter::once("frame").chain(STAMP_LAPS.iter().copied())
                .filter_map(|l| {
                    let d = median(&arms[1], l)? - 0.5 * (median(&arms[0], l)? + median(&arms[2], l)?);
                    (l == "frame" || d.abs() >= 0.005).then(|| (l.to_owned(), json!((d * 1e4).round() / 1e4)))
                }).collect();
            eprintln!("hosted_capture: sensor ground {id}: through_ground on less off by lap (ms): {}", serde_json::Value::Object(extra.clone()));
            Ok(json!({"adapter": gpu.name, "arms": arms, "extra": extra}))
        })?;
        record.push(json!({"id": id, "name": name, "feet": feet, "roofed": roof, "kept_yaw": yaw, "hidden_off": off, "hidden_on": on,
            "camera": {"yaw": cam.yaw_deg, "pitch": cam.pitch_deg, "distance": cam.zoom, "fov_y": FOV_Y_DEG},
            "tried": tried, "drawn": drawn, "timed": timed}));
    }
    std::fs::write(dir.join("ground.json"), serde_json::to_vec_pretty(&json!({
        "size": [size.0, size.1], "tick": world.tick(), "animals": record,
    }))?)?;
    Ok(())
}
