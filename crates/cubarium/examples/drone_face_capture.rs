//! DRONE-THIRD: the installed drone (`assets/fine-rigs/drone/`) from the front at the
//! third-person view's distance, its face drawn from images through the game's own path
//! (`cubarium::voxel::drone`: the glass's palette rows rewritten). Studio light, four samples,
//! headless, on a labd card.
//!
//!   drone_face_capture OUT [FACE.png ...]
//!
//! Each FACE.png (48 x 34 RGBA8, as the game's `drone_face.gd` saves them) gives `OUT/front-<stem>.png`;
//! `front-marker.png` (a red block in the face's top-left corner, to show which way the image
//! reads) and `front-clear.png` (the glass alone) are always drawn.
#![forbid(unsafe_code)]

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::params_of;
use cubarium::voxel::drone::{self, FACE_H, FACE_W};
use cubarium::voxel::{VoxelConfig, project::Projection};
use cubarium_gpu::{
    palette::srgb_linear,
    voxel::{SLOW_PLANES, VoxelTexel, VoxelTextures, write_upload},
    wgpu_backend::{
        Gpu,
        headless::Headless,
        render_core::{CoreCamera, CoreLook, FineInstance, FinePlace, FineScene, RenderCore, SkyLook, SunPath},
        voxel::VoxelRenderer,
    },
};
use std::path::PathBuf;

const WORLD_M: f32 = 0.125;
const SIZE: (u32, u32) = (720, 480);
/// The free camera's field of view (`free_cam::FOV_Y_DEG`).
const FOV_Y_DEG: f32 = 35.0;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let out = PathBuf::from(args.next().context("drone_face_capture OUT [FACE.png ...]")?);
    std::fs::create_dir_all(&out)?;
    let n = (FACE_W * FACE_H) as usize;
    let mut faces: Vec<(String, Option<Vec<u8>>)> = vec![("clear".into(), None)];
    let mut marker = vec![0u8; n * 4];
    for v in 2..8 {
        for u in 2..10 {
            marker[((v * FACE_W + u) * 4) as usize..][..4].copy_from_slice(&[255, 40, 40, 255]);
        }
    }
    faces.push(("marker".into(), Some(marker)));
    for path in args.map(PathBuf::from) {
        let (w, h, rgba) = cubarium_gpu::target::read_png(&path)?;
        ensure!((w, h) == (FACE_W, FACE_H) && rgba.len() == n * 4, "{}: {w} x {h}, not a {FACE_W} x {FACE_H} RGBA face", path.display());
        faces.push((path.file_stem().context("a face's name")?.to_string_lossy().into_owned(), Some(rgba)));
    }

    let root = cubarium::manifest_dir().join("../..");
    let d = drone::load(&root.join(drone::DIR), WORLD_M)?;
    let selector = std::env::var("MESA_VK_DEVICE_SELECT").context("run as a labd GPU job")?;
    ensure!(selector.ends_with('!') && selector != "10de:2c02!", "a labd off-display device is required");
    let gpu = Gpu::open_with_cache_dir(None)?;
    let mut cfg = VoxelConfig::default();
    (cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth) = (96, 32, 96);
    let proj = Projection::new(cfg.tilt_degrees, 2, cfg.raster_height, &cfg.sim.world)?;
    let mut p = params_of(&cfg, proj, true);
    p.sky = srgb_linear(0xc4c8cf);
    p.sky_horizon = p.sky;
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
    core.set_sky(SkyLook { on: false, ..Default::default() });
    let bones = d.rig.bones.len();
    core.set_fine(&gpu, &renderer, Some(FineScene { models: vec![d.model.clone()], ..Default::default() }))?;
    // The drone faces +z (heading 0); the camera 1.5 m out in front, a little above, looking
    // back at it along the third-person view's boom (12 voxels back, 3.2 up).
    let pos = [48.0, 12.0, 48.0];
    let boom = (12.0f32 * 12.0 + 3.2 * 3.2).sqrt();
    let pitch = (3.2f32 / 12.0).atan().to_degrees();
    let look = CoreLook { haze: false, sun: SunPath::March, ..CoreLook::four_samples() };
    for (name, rgba) in faces {
        let rows = match &rgba {
            Some(rgba) => drone::face_rows(&d.face, rgba).context("face rows")?,
            None => vec![d.face.glass; n],
        };
        core.forget_fine_levels();
        core.set_fine_instances(
            vec![FineInstance { key: 1, model: 0, place: FinePlace::Posed { pos, heading: 0.0, first: 0, count: bones as u32 } }],
            Default::default(),
            None,
        );
        core.set_fine_poses(d.rig.clip(drone::HOVER_CLIP).context("the hover clip")?.rows_at(0.0, bones, WORLD_M));
        ensure!(core.put_fine_colours(&gpu, 0, d.face.first as usize, &rows), "the face's rows did not go up");
        let cam = CoreCamera::perspective(pos, 180.0, pitch, FOV_Y_DEG, boom);
        let (rgba, _) = core.render(&gpu, &renderer, &cam.view(SIZE), look, SIZE)?;
        let stats = core.fine_stats().context("fine pass")?;
        ensure!(stats.instances > 0, "{name}: the drone was not drawn");
        let file = out.join(format!("front-{name}.png"));
        cubarium_gpu::target::write_png(&file, SIZE.0, SIZE.1, &rgba)?;
        println!("SHOT {} (levels drawn {:?})", file.display(), stats.per_level);
    }
    ensure!(gpu.take_errors().is_empty(), "GPU validation errors");
    println!("{} · drone face {FACE_W} x {FACE_H} · first row {} · four samples at 1x · headless studio", gpu.name, d.face.first);
    Ok(())
}
