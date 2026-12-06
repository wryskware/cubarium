//! NIGHT-LIGHT (2026-12-05): `--night-sheet`, the owner's previews of the night from truly
//! dark to a faint glow. The same four views (all at the game's 45-degree pitch, the app's
//! opening yaw) drawn at each level of the night's sky light ([`LEVELS`]):
//! `OUT/frames/<view>-<level>.png`, and `OUT/night.json` with the views and levels.
//!
//! - `opening`: the camera the world opens with (its distance and projection), moved to
//!   the open-ground patch with the most glowing stands (glowcaps, lanternberries,
//!   bloomcrowns not under a roof) and tilted to 45 degrees.
//! - `far`: the whole landscape, orthographic.
//! - `dark`: close, on dry ground as far from any glowing stand as the world has.
//! - `animals`: close, on the patch with the most animals (left out when there are none).
//!
//! `--night-views opening,far` draws only those (a sheet in parts).
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use cubarium_gpu::weather::{MOON, NIGHT_AMBIENT, NightLight};
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::{Flora, Species};
use serde_json::json;

use crate::live::{Live, Shot};

/// The game's camera pitch for every view.
pub const PITCH_DEG: f32 = 45.0;

/// The violet of a big neighbour world, sRGB.
pub const VIOLET: [u8; 3] = [150, 110, 255];

/// One level: its file name, its label on the sheet, and its sky light.
pub struct Level {
    pub name: &'static str,
    pub label: &'static str,
    pub night: NightLight,
}

fn level(name: &'static str, label: &'static str, direct: f32, ambient: f32, violet: bool) -> Level {
    let colour = violet.then(|| {
        let [r, g, b] = VIOLET;
        cubarium_gpu::palette::srgb_linear(u32::from_be_bytes([0, r, g, b]))
    });
    Level { name, label, night: NightLight { direct: MOON * direct, colour, ambient: NIGHT_AMBIENT * ambient } }
}

/// The levels, darkest first: shares of today's directional light and ambient.
pub fn levels() -> Vec<Level> {
    vec![
        level("no-sky-light", "no sky light", 0.0, 0.0, false),
        level("ambient-quarter", "ambient 1/4, no moon", 0.0, 0.25, false),
        level("ambient-half", "ambient 1/2, no moon", 0.0, 0.5, false),
        level("third", "1/3 of today", 1.0 / 3.0, 1.0 / 3.0, false),
        level("two-thirds", "2/3 of today", 2.0 / 3.0, 2.0 / 3.0, false),
        level("today", "today", 1.0, 1.0, false),
        level("violet-half", "violet, 1/2 of today", 0.5, 0.5, true),
        level("violet", "violet, today's strength", 1.0, 1.0, true),
    ]
}

fn glows(s: Species) -> bool {
    matches!(s, Species::Glowcap | Species::Lanternberry | Species::Bloomcrown)
}

/// The views' shots over `world`, the opening camera `open` (its yaw, distance and
/// projection kept for `opening`), and why each was picked.
pub fn views(world: &World, flora: &Flora, fauna: &Fauna, open: &CoreCamera, size: (u32, u32)) -> (Vec<(String, CoreCamera)>, serde_json::Value) {
    let view = world.view();
    let c = view.config;
    let (w, h, d) = (c.width, c.height, c.depth);
    let yaw = open.yaw_deg;
    let fv = flora.view();
    let lights: Vec<[u32; 3]> = fv.stands.iter().filter(|s| glows(s.species)).map(|s| [s.site.x % w, s.site.y, s.site.z]).collect();
    let open_ground = |p: &[u32; 3]| view.surface_y(i64::from(p[0]), p[2]).is_none_or(|top| top < p[1] + 3);
    let mut out = Vec::new();
    let mut why = serde_json::Map::new();
    let patch = 16u32;
    let mean = |pts: &[[u32; 3]]| {
        let n = pts.len().max(1) as f32;
        let s = pts.iter().fold([0.0f32; 3], |a, p| [a[0] + p[0] as f32, a[1] + p[1] as f32, a[2] + p[2] as f32]);
        [s[0] / n + 0.5, s[1] / n + 0.5, s[2] / n + 0.5]
    };
    // 1. The opening distance over the patch with the most open glowing stands.
    let mut by_patch: BTreeMap<(u32, u32), Vec<[u32; 3]>> = BTreeMap::new();
    for p in lights.iter().filter(|p| open_ground(p)) {
        by_patch.entry((p[0] / patch, p[2] / patch)).or_default().push(*p);
    }
    let glow = by_patch.values().max_by_key(|v| v.len());
    let glow_focus = glow.map_or([w as f32 * 0.5, h as f32 * 0.5, d as f32 * 0.5], |v| {
        let m = mean(v);
        [m[0], m[1] + 1.5, m[2]]
    });
    why.insert("opening".into(), json!({"glowing_stands_in_patch": glow.map_or(0, Vec::len), "focus": glow_focus, "opening_camera": format!("{open:?}")}));
    out.push(("opening".to_string(), CoreCamera { focus: glow_focus, pitch_deg: PITCH_DEG, slice: None, ..*open }));
    // 2. The whole landscape.
    let far = Shot { focus: [w as f32 * 0.5, h as f32 * 0.25, d as f32 * 0.5], yaw_deg: yaw, pitch_deg: PITCH_DEG, across: w.max(d) as f32 * 1.25, perspective: false };
    out.push(("far".to_string(), far.camera(size)));
    // 3. Dry ground as far from any glowing stand as there is (wrapped in x on a torus).
    let torus = matches!(c.topology, cubarium_voxel::config::Topology::Torus);
    let dist2 = |a: [u32; 2], b: &[u32; 3]| {
        let mut dx = (i64::from(a[0]) - i64::from(b[0])).abs();
        if torus {
            dx = dx.min(i64::from(w) - dx);
        }
        let dz = i64::from(a[1]) - i64::from(b[2]);
        dx * dx + dz * dz
    };
    let mut dark: Option<(i64, [f32; 3])> = None;
    for pz in 0..d / patch {
        for px in 0..w / patch {
            let (x, z) = (px * patch + patch / 2, pz * patch + patch / 2);
            let Some(top) = view.surface_y(i64::from(x), z) else { continue };
            if view.water_depth_m(i64::from(x), top, z) > 0.0 {
                continue;
            }
            let near = lights.iter().map(|l| dist2([x, z], l)).min().unwrap_or(i64::MAX);
            if dark.is_none_or(|(best, _)| near > best) {
                dark = Some((near, [x as f32 + 0.5, top as f32 + 1.0, z as f32 + 0.5]));
            }
        }
    }
    if let Some((near, focus)) = dark {
        why.insert("dark".into(), json!({"nearest_glowing_stand_voxels": (near as f64).sqrt(), "focus": focus}));
        out.push(("dark".to_string(), Shot { focus, yaw_deg: yaw, pitch_deg: PITCH_DEG, across: 32.0, perspective: true }.camera(size)));
    }
    // 4. The patch with the most animals.
    let mut herds: BTreeMap<(u32, u32), Vec<[u32; 3]>> = BTreeMap::new();
    for a in fauna.view().animals.iter() {
        let p = [a.site.x % w, a.site.y, a.site.z];
        herds.entry((p[0] / patch, p[2] / patch)).or_default().push(p);
    }
    if let Some(v) = herds.values().max_by_key(|v| v.len()) {
        let focus = mean(v);
        why.insert("animals".into(), json!({"animals_in_patch": v.len(), "focus": focus}));
        out.push(("animals".to_string(), Shot { focus, yaw_deg: yaw, pitch_deg: PITCH_DEG, across: 32.0, perspective: true }.camera(size)));
    }
    (out, serde_json::Value::Object(why))
}

/// Draw every view at every level into `out/frames`.
pub fn sheet(live: &mut Live, out: &Path, open: CoreCamera, only: &[String], wait_s: f64, world: &World, flora: &Flora, fauna: &Fauna) -> Result<()> {
    let (mut views, why) = views(world, flora, fauna, &open, live.size);
    if !only.is_empty() {
        views.retain(|(name, _)| only.contains(name));
    }
    let frames = out.join("frames");
    std::fs::create_dir_all(&frames)?;
    let mut drawn = Vec::new();
    for (name, cam) in &views {
        live.aim(cam)?;
        live.settled(Duration::from_millis(800), Duration::from_millis(500), Duration::from_secs(8))?;
        for l in levels() {
            live.host.set_night_light(l.night)?;
            // The stars twinkle, so frames never stop coming: the newest after `wait_s`.
            let wait = Duration::from_secs_f64(wait_s);
            let f = live.settled(wait, Duration::from_millis(500), wait + Duration::from_millis(500))?;
            let file = format!("{name}-{}.png", l.name);
            cubarium_gpu::target::write_png(&frames.join(&file), f.width, f.height, &f.rgba)?;
            eprintln!("hosted_capture: night {file} tick {}", f.tick);
            drawn.push(json!({"view": name, "level": l.name, "file": file, "tick": f.tick, "shown": format!("{:?}", live.host.free_shown_camera())}));
        }
    }
    let levels: Vec<_> = levels().iter().map(|l| json!({"name": l.name, "label": l.label, "direct": l.night.direct, "ambient": l.night.ambient, "colour": l.night.colour})).collect();
    std::fs::write(out.join("night.json"), serde_json::to_vec_pretty(&json!({
        "views": views.iter().map(|(n, c)| json!({"name": n, "camera": format!("{c:?}")})).collect::<Vec<_>>(),
        "why": why, "levels": levels, "drawn": drawn,
    }))?)?;
    Ok(())
}
