//! Inspect the installed colonist pair or compare two offline fittings. In a comparison only
//! the display IDs change between shots, keeping each person's tone, position and heading.
use super::*;
use cubarium_voxel::registry::Antialiasing;
use std::f64::consts::PI;

pub(super) fn load(cfg: &mut VoxelConfig, kit: &Path) -> Result<()> {
    let entry = cfg.render.fine.rigs.get_mut("colonist").context("missing colonist entry")?;
    entry.dir = kit.join("A/man");
    entry.bodies = ["A/woman", "B/man", "B/woman"].map(|p| kit.join(p)).into();
    for dir in std::iter::once(&entry.dir).chain(&entry.bodies) {
        for name in ["rig.json", "skin.json"] {
            ensure!(dir.join(name).is_file(), "{} has no {name}", dir.display());
        }
    }
    Ok(())
}

fn arrange(f: &mut Fixture, pair: u32, builds: u32, moving: bool) -> Result<()> {
    let scale = f.sim.world().config().voxel_m;
    let yaw = f64::from(YAW).to_radians();
    let (sin, cos) = yaw.sin_cos();
    let place = |right: f64, back: f64| [
        f64::from(f.centre[0]) * scale + cos * right + sin * back,
        f64::from(f.centre[2]) * scale - sin * right + cos * back,
    ];
    let mut next = f.base.iter().map(|a| a.id).max().unwrap_or(0) + 1;
    for (i, tone) in [2, 1].into_iter().enumerate() {
        let body = f.base.iter_mut().find(|a| a.id == f.cast[i].id).context("missing cast member")?;
        while cubarium::voxel::fine::stand_in(next, builds, 5) != (pair * 2 + i as u32, tone) {
            next += 1;
        }
        body.id = next;
        // The pair walk toward the camera together. In the stills they turn slightly in.
        let turn = if moving { 0.0 } else if i == 0 { -0.38 } else { 0.48 };
        f.cast[i] = Cast {
            id: next, walks: moving, heading: PI + yaw + turn,
            at: if i == 0 { place(-0.29, 0.03) } else { place(0.45, -0.06) },
        };
        next += 1;
    }
    let animal = f.base.iter().rev().find(|a| a.founder == Some(Founder::Browser)).context("missing frondgrazer")?;
    f.cast.truncate(2);
    f.cast.push(Cast { id: animal.id, walks: false, heading: yaw + 1.95, at: place(-1.08, 0.45) });
    Ok(())
}

struct Shot {
    name: &'static str,
    pitch: f32,
    across: f32,
    size: (u32, u32),
    frames: u32,
    half: bool,
}

pub(super) fn capture(sink: &mut VoxelGpuSink<Offscreen>, mut f: Fixture, run: &mut Run, compare: bool, motion: bool) -> Result<()> {
    let pairs: &[&str] = if compare { &["a", "b"] } else { &["installed"] };
    let builds = 2 * pairs.len() as u32;
    let other = [f.cast[2].id, f.cast[3].id];
    f.base.retain(|a| !other.contains(&a.id));
    arrange(&mut f, 0, builds, false)?;
    warm(sink, &f, 0, run)?;
    let film0 = Instant::now();
    let mut clock = 0.0;
    let mut base = 100;
    let mut shots = vec![
        Shot { name: "portrait", pitch: 13., across: 10., size: (1280, 640), frames: 1, half: false },
        Shot { name: "near", pitch: 21., across: 20., size: (1280, 960), frames: 1, half: false },
        Shot { name: "group", pitch: 32., across: 31., size: (960, 720), frames: 1, half: false },
        Shot { name: "map", pitch: PITCH, across: 80., size: (960, 720), frames: 1, half: false },
    ];
    if motion {
        shots.extend([
            Shot { name: "walk", pitch: 32., across: 26., size: (768, 576), frames: 120, half: false },
            Shot { name: "flicker", pitch: PITCH, across: 50., size: (640, 480), frames: 24, half: true },
        ]);
    }
    for shot in &shots {
        let moving = shot.frames > 1;
        let portrait = shot.name == "portrait";
        let mut look = free_cam::app_look();
        let aa = if shot.half { Antialiasing::Smooth } else { Antialiasing::FourSamples };
        cubarium::voxel::LightConfig::default().apply_antialiasing(&mut look, aa, if shot.half { 0.5 } else { 1.0 });
        run.note(format!("{}: pitch {} degrees, {} voxels across, {:?}, {aa:?}, {}%", shot.name, shot.pitch,
            shot.across, shot.size, if shot.half { 50 } else { 100 }));
        for (pair, &name) in pairs.iter().enumerate() {
            arrange(&mut f, pair as u32, builds, moving)?;
            let frames = ticks(&f, if moving { 2.5 } else { STILL_S });
            let out = run.out.join(name);
            std::fs::create_dir_all(&out)?;
            let mut staged = None;
            // Let the target level settle before saving the same instant in each version.
            for i in -24..shot.frames as i32 {
                let dt = if moving { f64::from(i - shot.frames as i32 / 2) / f64::from(FPS) } else { 0.0 };
                let step = (STILL_S + dt) * HZ;
                let k = step.floor() as usize;
                let upload = staged != Some(k);
                if upload {
                    stage(sink, &f, &frames[k], base + k as u64)?;
                    staged = Some(k);
                }
                let mut focus = f.centre;
                let along = (dt * f.cruise / f.sim.world().config().voxel_m) as f32;
                // Centre the head study on the pair. Leave room for the grazer in wider stills.
                let left = if portrait {
                    focus[1] += 3.1;
                    -0.08 / f.sim.world().config().voxel_m as f32
                } else if moving { 0. } else { 2.2 };
                let (sin, cos) = YAW.to_radians().sin_cos();
                focus[0] -= sin * along + cos * left;
                focus[2] -= cos * along - sin * left;
                let view = CoreCamera::framing(focus, YAW, shot.pitch, free_cam::FOV_Y_DEG, shot.across, shot.size).view(shot.size);
                clock += 1.0 / f64::from(FPS);
                sink.set_presenter_clock(Some(film0 + Duration::from_secs_f64(clock)));
                sink.set_clock(base + k as u64, step.fract());
                let frame = sink.free_frame(&view, look, shot.size, upload)?;
                if i < 0 {
                    continue;
                }
                if i == 0 {
                    let picks = levels(sink, &f);
                    run.note(format!("{name}/{}: fine levels (man, woman, frondgrazer) {picks:?}", shot.name));
                    ensure!(picks[0].is_some() && picks[1].is_some(), "missing colonist rig");
                    ensure!(moving || portrait || picks[2].is_some(), "missing frondgrazer");
                }
                let file = if moving { format!("{}-{i:04}.png", shot.name) } else { format!("{}.png", shot.name) };
                cubarium_gpu::target::write_png(&out.join(file), shot.size.0, shot.size.1, &frame.rgba)?;
            }
            base += frames.len() as u64 + 1;
        }
    }
    Ok(())
}

/// A flat walk by a stand with a clear sightline for the *whole* track. The closest
/// flat ground can be in a pit, hiding the cast even if their fine picks are live.
pub(super) fn clearing(world: &World, flora: FloraView<'_>, run: &mut Run) -> Option<[i64; 2]> {
    use cubarium_voxel_flora::Species;
    let c = world.config();
    let v = world.view();
    let (w, d) = (i64::from(c.width), i64::from(c.depth));
    let cell = |x: i64, z: i64| (z.rem_euclid(d) * w + x.rem_euclid(w)) as usize;
    let mut ground = vec![-1i32; (w * d) as usize];
    let mut open = vec![false; ground.len()];
    for z in 0..c.depth {
        for x in 0..w {
            if let Some(y) = v.surface_y(x, z) {
                let i = cell(x, i64::from(z));
                ground[i] = y as i32;
                open[i] = y + 10 < c.height && v.free_at(x, y + 1, z) <= 0.0;
            }
        }
    }
    let mut cover = vec![0; ground.len()];
    for plant in flora.stands {
        let i = cell(plant.site.x.into(), plant.site.z.into());
        cover[i] = match plant.species {
            Species::Vaulttree => 4,
            Species::Bloomcrown | Species::Umbrellafrond | Species::Lanternberry | Species::Siphonreed => 2,
            _ => 1,
        };
    }
    let (sin, cos) = YAW.to_radians().sin_cos();
    let mut best = None;
    let mut high = i32::MIN;
    // Coordinates in the horizontal camera basis, in world voxels. Keep the
    // foreground below the lowest (21 degree) sightline, with clearance for leaves.
    for z in (15..d-15).step_by(3) {
        'point: for x in (15..w-15).step_by(3) {
            let origin = cell(x, z);
            if !open[origin] { continue; }
            let g = ground[origin];
            let mut score = 0;
            for dz in -14..=14 {
                for dx in -14..=14 {
                    let r = dx as f32 * cos - dz as f32 * sin;
                    let b = dx as f32 * sin + dz as f32 * cos;
                    if r.abs() > 6.5 || b.abs() > 11.5 { continue; }
                    let i = cell(x+dx, z+dz);
                    let step = (ground[i] - g).abs();
                    if !open[i] || step > 1 || cover[i] >= 2 { continue 'point; }
                    score -= step;
                }
            }
            for back in -69..=28 {
                for right in -18..=18 {
                    let (r, b) = (right as f32, back as f32);
                    let i = cell(x + (r*cos+b*sin).round() as i64, z + (b*cos-r*sin).round() as i64);
                    let rise = ground[i] - g;
                    if back < 0 && r.abs() < 12. {
                        if rise > 2 + (-back-10).max(0)/3 || (back > -35 && cover[i] >= 2) {
                            continue 'point;
                        }
                    }
                    if back > 6 && rise.abs() < 5 && cover[i] != 0 {
                        score += 2 * cover[i] + i32::from(back < 17);
                    }
                }
            }
            if score > high {
                best = Some([x, z]);
                high = score;
            }
        }
    }
    run.note(format!("field clearing {best:?} (score {high})"));
    best
}
