//! Standalone FRIG1 turntable. Uses the posed instance and fine level chain from org_rig_capture.
#![forbid(unsafe_code)]

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::params_of;
use cubarium::voxel::{VoxelConfig, project::Projection};
use cubarium_gpu::{
    fine::{LodLook, MAX_DIM},
    fine_skin, fine_tint, frig,
    palette::srgb_linear,
    voxel::{SLOW_PLANES, VoxelTexel, VoxelTextures, write_upload},
    wgpu_backend::{
        Gpu,
        headless::Headless,
        render_core::{CoreCamera, CoreLook, FineInstance, FinePlace, FineScene, RenderCore, SkyLook, SunPath},
        voxel::VoxelRenderer,
    },
};
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::PathBuf};

const WORLD_M: f32 = 0.125;
const SIZE: (u32, u32) = (560, 560);

fn main() -> Result<()> {
    let run = PathBuf::from(std::env::args_os().nth(1).context("drone_capture RUN")?);
    let folder = run.join("rig");
    let dest = run.join("views");
    fs::create_dir_all(&dest)?;
    let rig = frig::read(&folder)?;
    let meta: Value = serde_json::from_slice(&fs::read(folder.join("rig.json"))?)?;
    let dimensions: Value = serde_json::from_slice(&fs::read(run.join("dimensions.json"))?)?;
    ensure!(
        dimensions["pose_bound_cells"].as_f64().context("pose bound")? <= f64::from(MAX_DIM),
        "the articulated envelope exceeds MAX_DIM"
    );
    let skin = fs::read_to_string(folder.join("skin.json"))?;
    let tones = fine_tint::skin_rows(&skin)?;
    let swatches: Value = serde_json::from_str(&skin)?;
    let per = meta["per_world"].as_u64().context("per_world")? as u32;
    let n = meta["levels"].as_u64().context("levels")? as usize;
    let mut model = fine_skin::model("drone", &rig, WORLD_M, per, n)?;
    // FRIG1 carries vertex RGB. Resolve the asset's named emitters on the fine palette
    // exactly as a ship-tech palette supplies emission for a static fine model.
    let mut material = vec![String::new(); model.palette.len()];
    for (name, s) in swatches["materials"].as_object().context("materials")? {
        let rgb = u32::from_str_radix(s["srgb"].as_str().context("srgb")?, 16)?;
        let bin = srgb_linear((rgb & 0xfcfcfc) | 0x020202);
        for (k, _) in model.palette.iter().enumerate().filter(|(_, c)| c.base == bin) {
            material[k] = name.clone();
        }
    }
    // Fine skin interpolates vertex colours before quantising. The only
    // multi-colour material is pearl lacquer. Its intermediate greys stay matte
    // in FRIG; its glTF material carries the specular response.
    for role in &mut material {
        if role.is_empty() {
            *role = "porcelain".into();
        }
    }
    // Resolve emission after tinting, so replacing the LEDs with glass also
    // switches their light off. The default palette row is the live blue face.
    let tints = fine_tint::apply(&mut model, &tones)?;
    for s in swatches["materials"].as_object().context("materials")?.values() {
        if s["emissive"] != true {
            continue;
        }
        let rgb = u32::from_str_radix(s["srgb"].as_str().context("srgb")?, 16)?;
        let exact = srgb_linear(rgb);
        let bin = srgb_linear((rgb & 0xfcfcfc) | 0x020202);
        for colour in &mut model.palette {
            if colour.base == bin || colour.base == exact {
                colour.emit = Some(exact);
            }
        }
    }
    let eye = material
        .iter()
        .position(|s| s == "eye")
        .context("missing LED material")?;
    let off = tints.offset([1., 0.]) as usize;
    let blank = model.palette[off + eye];
    let glass = material
        .iter()
        .position(|s| s == "screen")
        .context("missing glass material")?;
    let screen = u32::from_str_radix(swatches["materials"]["screen"]["srgb"].as_str().context("screen")?, 16)?;
    ensure!(
        model.palette[eye].emit.is_some()
            && blank.emit.is_none()
            && blank.base == srgb_linear(screen)
            && blank == model.palette[off + glass],
        "the blank face must replace blue light with continuous glass"
    );
    let mut levels = Vec::new();
    for l in &model.levels {
        ensure!(l.dims.iter().all(|&d| d <= MAX_DIM), "level exceeds MAX_DIM");
        let mut counts = BTreeMap::new();
        let mut signal = BTreeMap::new();
        for f in &l.faces {
            let role = &material[(f[1] & 0xfff) as usize];
            *counts.entry(role).or_insert(0) += 1;
            if role == "cyan" {
                let y = l.origin[1] + (cubarium_gpu::fine::word_voxel(f[0])[1] as f32 + 0.5) * l.size;
                let part = if y < -0.75 {
                    "underside"
                } else if y > 1.2 {
                    "tips"
                } else {
                    "bearings"
                };
                *signal.entry(part).or_insert(0) += 1;
            }
        }
        levels.push(serde_json::json!({"dims":l.dims, "voxel_m":l.size*WORLD_M, "faces_by_colour":counts, "cyan_faces":signal}));
    }
    fs::write(run.join("levels.json"), serde_json::to_string_pretty(&levels)?)?;

    if std::env::args().nth(2).as_deref() == Some("--levels-only") {
        return Ok(());
    }

    let selector = std::env::var("MESA_VK_DEVICE_SELECT").context("run as a labd GPU job")?;
    ensure!(
        selector.ends_with('!') && selector != "10de:2c02!",
        "a labd off-display device is required"
    );
    let gpu = Gpu::open_with_cache_dir(None)?;
    let mut cfg = VoxelConfig::default();
    (cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth) = (96, 32, 96);
    let proj = Projection::new(cfg.tilt_degrees, 2, cfg.raster_height, &cfg.sim.world)?;
    let mut p = params_of(&cfg, proj, true);
    p.sky = srgb_linear(0xc4c8cf);
    p.sky_horizon = p.sky;
    // Turn the turntable diagonally across a ring. No view looks down a line of copies.
    p.wrap_z = false;
    p.day_sky = cubarium_gpu::weather::DaySky::Lilac;
    p.day_sky_brightness = 0.72;
    p.real.model = cubarium_gpu::weather::LightModel::Lean;
    p.ambient_colour = [1.0; 3];
    p.sun_tint = 0.0;
    p.ambient_gain = 0.90;
    p.ambient_floor = 0.32;
    p.ao_strength = 0.16;
    p.light = [1.0; 3];
    p.lit = true;
    p.sun = [0.58, 0.74, -0.34];
    p.sky_gradient = false;
    p.dither = 0.0;
    let mut renderer = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise))?;
    let cells = vec![VoxelTexel::default(); p.voxel_count()];
    ensure!(
        renderer.stage([1; SLOW_PLANES], |s| {
            s.owed.mark_full();
            write_upload(&cells, p.width, p.height, p.depth, s.owed, s.voxels, s.carried);
            s.roof.fill(0);
            s.sky.fill(255);
            s.canopy.fill(0);
            s.glow.fill(0);
            s.glyphs.fill(0);
        }),
        "could not stage the empty scene"
    );
    Headless::new(&gpu, &renderer)?.draw(&gpu, &mut renderer, ())?;
    let mut core = RenderCore::new(&gpu, &renderer)?;
    core.sync_meshes(&gpu, &renderer, &cells)?;
    core.set_sky(SkyLook {
        on: false,
        ..Default::default()
    });
    core.set_fine(
        &gpu,
        &renderer,
        Some(FineScene {
            models: vec![model],
            ..Default::default()
        }),
    )?;
    let pos = [48.0, 12.0, 48.0];
    let focus = [pos[0], pos[1] + 0.25, pos[2]];
    let look = CoreLook {
        haze: false,
        sun: SunPath::March,
        ..CoreLook::four_samples()
    };
    let views = [
        ("pick", -117., 8.),
        ("front", -90., 5.),
        ("side", -177., 5.),
        ("back", 90., 5.),
        ("top", -90., 85.),
    ];
    let mut shots = Vec::new();
    for (name, yaw, pitch) in views {
        shots.push((format!("out-{name}"), "arms_out", yaw, pitch, 0, 0.0));
        if matches!(name, "pick" | "front" | "side") {
            shots.push((format!("rest-{name}"), "rest", yaw, pitch, 0, 0.0));
        }
    }
    for l in 0..n {
        shots.push((format!("level-{l}"), "arms_out", -117., 8., l, 0.0));
    }
    shots.push(("wave".into(), "wave", -117., 8., 0, 0.375));
    for (name, clip, yaw, pitch, level, t) in shots {
        core.forget_fine_levels();
        core.set_fine_instances(
            vec![FineInstance {
                key: 1,
                model: 0,
                place: FinePlace::Posed {
                    pos,
                    heading: 45f32.to_radians(),
                    first: 0,
                    count: rig.bones.len() as u32,
                },
            }],
            LodLook::default(),
            Some(level as u8),
        );
        core.set_fine_poses(
            rig.clip(clip)
                .context("missing clip")?
                .rows_at(t, rig.bones.len(), WORLD_M),
        );
        let cam = CoreCamera::framing(focus, yaw - 45., pitch, 7., 6.9, SIZE);
        let (rgba, _) = core.render(&gpu, &renderer, &cam.view(SIZE), look, SIZE)?;
        ensure!(
            core.fine_stats().context("fine pass")?.per_level[level] > 0,
            "{name} did not draw L{level}"
        );
        cubarium_gpu::target::write_png(&dest.join(format!("{name}.png")), SIZE.0, SIZE.1, &rgba)?;
    }
    ensure!(gpu.take_errors().is_empty(), "GPU validation errors");
    println!("{} · {} levels · four samples at 1x · headless studio", gpu.name, n);
    Ok(())
}
