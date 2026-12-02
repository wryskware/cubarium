//! `cam_collide_capture` (CAM-COLLIDE): **before and after pictures of the free camera's
//! clearance on a saved world**, headless, through the hosted app's own controls, and the
//! clearance's cost on the presenter's frame path.
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example cam_collide_capture -- \
//!     --save DIR --out DIR [--width 1280] [--height 720] [--settle 40] [--only time]
//! ```
//!
//! - `time`: no device. The world's solid cells as the app's pick map; a free rig driven through
//!   a pan into the tallest cliff, an orbit tilted down and a far move, each frame's advance timed
//!   with the clearance (`Collide::Clear`) and without it (`Collide::Off`): `OUT/time.json`.
//! - The pictures: for each of `pan` (the focus moved at its level into the tallest cliff),
//!   `orbit` (an orbit drag tilted down about a far pivot) and `wheel` (the wheel aimed at a
//!   plant, many notches), the settled picture before (the merged camera: APP-FRAME's lift, the
//!   wheel on terrain alone) and after: `OUT/<case>-<before|after>.png`, and for the mock-ups
//!   `OUT/marker-orbit.png` / `OUT/marker-wheel.png` (mid-gesture) with the anchor's pixel in
//!   `OUT/cases.json` with each drawn camera and whether its eye is inside the terrain.
#[path = "hosted_capture/live.rs"]
mod live;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use cubarium::sink::gpu::voxel::hosted::free_cam::{self, Collide, FreeRig, Wraps};
use cubarium::sink::gpu::voxel::hosted::{HostedFrame, PickMap};
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
use cubarium_voxel::World;
use live::Live;
use serde_json::json;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value_t = 1280)]
    width: u32,
    #[arg(long, default_value_t = 720)]
    height: u32,
    #[arg(long, default_value_t = 40.0)]
    settle: f64,
    #[arg(long, default_value = "config/desktop/terrarium-wide.toml")]
    config: PathBuf,
    /// Only these parts (`time`, `pan`, `orbit`, `wheel`).
    #[arg(long, value_delimiter = ',')]
    only: Vec<String>,
}

const LIFT: Collide = Collide::Lift { margin: 1.0 };

/// The top of every column (0: empty), `x + z * width`.
struct Tops {
    w: i32,
    d: i32,
    h: i32,
    top: Vec<u16>,
    solid: Vec<u64>,
}

impl Tops {
    fn of(world: &World) -> Tops {
        let c = world.config();
        let (w, h, d) = (c.width as i32, c.height as i32, c.depth as i32);
        let solid = PickMap::solid_bits(world);
        let mut top = vec![0u16; (w * d) as usize];
        for z in 0..d {
            for x in 0..w {
                let t = (0..h).rev().find(|&y| bit(&solid, ((y * d + z) * w + x) as usize)).map_or(0, |y| y + 1);
                top[(x + z * w) as usize] = t as u16;
            }
        }
        Tops { w, d, h, top, solid }
    }

    fn at(&self, x: i32, z: i32) -> i32 {
        i32::from(self.top[(x.rem_euclid(self.w) + z.rem_euclid(self.d) * self.w) as usize])
    }

    fn solid(&self, p: [f32; 3]) -> bool {
        let (x, y, z) = (p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
        y < 0 || (y < self.h && bit(&self.solid, ((y * self.d + z.rem_euclid(self.d)) * self.w + x.rem_euclid(self.w)) as usize))
    }

    /// The tallest cliff: a column at least 12 over the one 14 voxels out in a cardinal
    /// direction with flat ground before that; its face column, the direction toward it from
    /// the low side, and the two heights.
    fn cliff(&self) -> ((i32, i32), (i32, i32), i32, i32) {
        let mut best = ((0, 0), (1, 0), 0, 0);
        let mut drop = 0;
        for z in (8..self.d - 8).step_by(3) {
            for x in (8..self.w - 8).step_by(3) {
                let hi = self.at(x, z);
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let lo = self.at(x - 14 * dx, z - 14 * dz);
                    let flat = (2..=14).all(|k| (self.at(x - k * dx, z - k * dz) - lo).abs() <= 2);
                    // A body of rock, not a spire or an overhang: solid at the eye's height (9 over
                    // the low ground) for 24 voxels in from the face.
                    let body = (0..24).all(|k| self.solid([(x + k * dx) as f32 + 0.5, (lo + 9) as f32 + 0.5, (z + k * dz) as f32 + 0.5]));
                    if flat && body && hi - lo > drop && hi - lo <= 40 {
                        drop = hi - lo;
                        best = ((x, z), (dx, dz), hi, lo);
                    }
                }
            }
        }
        best
    }
}

fn bit(v: &[u64], i: usize) -> bool {
    v.get(i / 64).is_some_and(|w| w >> (i % 64) & 1 == 1)
}

fn yaw_of(d: (i32, i32)) -> f32 {
    (d.0 as f32).atan2(d.1 as f32).to_degrees().rem_euclid(360.0)
}

fn png(path: &Path, f: &HostedFrame) -> Result<()> {
    cubarium_gpu::target::write_png(path, f.width, f.height, &f.rgba)
}

fn main() -> Result<()> {
    let args = Args::parse();
    let root = cubarium::manifest_dir().join("../..");
    std::fs::create_dir_all(&args.out)?;
    let want = |p: &str| args.only.is_empty() || args.only.iter().any(|o| o == p);
    let s = cubarium_session::store::load_save(&args.save)?;
    let (world, flora, fauna) = (s.world, s.flora, s.fauna);
    let tops = Tops::of(&world);
    let ((cx, cz), dir, hi, lo) = tops.cliff();
    println!("cliff: face column ({cx}, {cz}), toward {dir:?}, {lo} -> {hi}");
    let size = (args.width, args.height);
    let yaw = yaw_of(dir);
    // Low over the flat ground 30 voxels before the face, looking at it, the eye 9 up.
    let start_focus = [(cx - 30 * dir.0) as f32 + 0.5, lo as f32, (cz - 30 * dir.1) as f32 + 0.5];
    let pan_start = CoreCamera::perspective(start_focus, yaw, 15.0, free_cam::FOV_Y_DEG, 9.0 / 15f32.to_radians().sin());
    // Panned on until the asked eye (9 / tan 15 degrees behind the focus) ends 6 voxels inside
    // the cliff, under its top: the 30 to the face, the eye's distance back, and 6 more.
    let pan_len = 30.0 + 9.0 / 15f32.to_radians().tan() + 6.0;
    let pan_to = [start_focus[0] + pan_len * dir.0 as f32, start_focus[1], start_focus[2] + pan_len * dir.1 as f32];

    if want("time") {
        time(&args, &world, &tops, pan_start, pan_to)?;
    }
    if !(want("pan") || want("orbit") || want("wheel")) {
        return Ok(());
    }
    let mut cases = serde_json::Map::new();
    let mut live = Live::open(&args.config, &root, size, world, flora, fauna, true)?;
    live.pause_at(None, Duration::from_secs(120))?;
    live.first_frame(Duration::from_secs(120))?;
    live.run_for(args.settle)?;
    let frame = Duration::from_secs_f64(1.0 / 60.0);
    let settle = |live: &mut Live| live.settled(Duration::from_secs(2), Duration::from_millis(600), Duration::from_secs(12));
    let inside = |c: &CoreCamera| tops.solid(c.eye());

    if want("pan") {
        for (mode, collide) in [("before", LIFT), ("after", free_cam::COLLIDE)] {
            live.host.free_set_collide(collide);
            live.host.free_place(pan_start);
            settle(&mut live)?;
            // The focus moved at its level, as the movement keys move it, over 2 s.
            for i in 1..=120 {
                let t = i as f32 / 120.0;
                live.host.free_set_focus(std::array::from_fn(|k| start_focus[k] + (pan_to[k] - start_focus[k]) * t));
                live.drain();
                std::thread::sleep(frame);
            }
            let f = settle(&mut live)?;
            png(&args.out.join(format!("pan-{mode}.png")), &f)?;
            let cam = live.host.free_shown_camera().context("shown")?;
            println!("pan {mode}: drawn eye {:?} inside: {} (asked eye {:?})", cam.eye(), inside(&cam), live.host.free_camera().map(|c| c.eye()));
            cases.insert(format!("pan-{mode}"), json!({ "eye": cam.eye(), "inside": inside(&cam), "camera": format!("{cam:?}") }));
        }
    }

    if want("orbit") {
        // Zoomed onto the low ground 14 before the face (looking at it from 10 back), then an
        // orbit drag pressed on the ground far up the picture, tilted down 60 degrees.
        let focus = [(cx - 14 * dir.0) as f32 + 0.5, lo as f32, (cz - 14 * dir.1) as f32 + 0.5];
        let start = CoreCamera::perspective(focus, (yaw + 180.0).rem_euclid(360.0), 65.0, free_cam::FOV_Y_DEG, 10.0);
        let press = (size.0 / 2, size.1 / 5);
        for (mode, collide) in [("before", LIFT), ("after", free_cam::COLLIDE)] {
            live.host.free_set_collide(collide);
            live.host.free_place(start);
            settle(&mut live)?;
            live.host.free_set_pointer(Some(press), 0.0);
            let deadline = Instant::now() + Duration::from_secs(10);
            while live.host.free_pick().is_none_or(|p| p.at != press || p.cam != start) && Instant::now() < deadline {
                live.drain();
                std::thread::sleep(frame);
            }
            let pivot = live.host.free_pick().and_then(|p| p.pivot_for(press)).flatten();
            live.host.free_orbit_begin(Some(press));
            for i in 0..90 {
                live.host.free_orbit_drag(0.0, -60.0 / 90.0);
                live.drain();
                std::thread::sleep(frame);
                if mode == "after" && i == 45
                    && let (Some(f), Some(cam)) = (live.latest.clone(), live.host.free_shown_camera())
                {
                    png(&args.out.join("marker-orbit.png"), &f)?;
                    let at = pivot.and_then(|p| live.host.free_world_screen(p));
                    // The drawn focus (the picture's middle, in the air while the eye is held
                    // up) and the ground under it.
                    let f3 = cam.focus;
                    let g = tops.at(f3[0].floor() as i32, f3[2].floor() as i32) as f32;
                    let focus_at = live.host.free_world_screen(f3);
                    let under = live.host.free_world_screen([f3[0], g, f3[2]]);
                    cases.insert("marker-orbit".into(), json!({ "anchor": at, "pivot": pivot, "focus": f3, "focus_at": focus_at,
                        "ground_under_focus_at": under, "pitch": cam.pitch_deg, "camera": format!("{cam:?}") }));
                }
            }
            live.host.free_orbit_end();
            live.host.free_set_pointer(None, 0.0);
            let f = settle(&mut live)?;
            png(&args.out.join(format!("orbit-{mode}.png")), &f)?;
            let cam = live.host.free_shown_camera().context("shown")?;
            println!("orbit {mode}: pivot {pivot:?}, drawn eye {:?} inside: {}, ground under the eye {}", cam.eye(), inside(&cam),
                tops.at(cam.eye()[0].floor() as i32, cam.eye()[2].floor() as i32));
            cases.insert(format!("orbit-{mode}"), json!({ "eye": cam.eye(), "inside": inside(&cam), "pivot": pivot, "camera": format!("{cam:?}") }));
        }
    }

    if want("wheel") {
        // A look down into the forest: the first place whose middle shows a plant.
        let middle = (size.0 / 2, size.1 / 2);
        live.host.free_set_collide(free_cam::COLLIDE);
        live.host.free_set_pointer(Some(middle), 0.0);
        let mut found = None;
        'search: for step in 0..400 {
            let (gx, gz) = ((37 * step) % (tops.w - 40) + 20, (61 * step) % (tops.d - 40) + 20);
            let cam = CoreCamera::perspective([gx as f32, tops.at(gx, gz) as f32, gz as f32], 20.0, 45.0, free_cam::FOV_Y_DEG, 50.0);
            live.host.free_place(cam);
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                live.drain();
                std::thread::sleep(frame);
                if let Some(p) = live.host.free_pick().filter(|p| p.cam == cam && p.at == middle) {
                    if p.hit.is_some_and(|h| h.kind == 2) {
                        found = Some((cam, p.hit.unwrap().depth));
                        break 'search;
                    }
                    break;
                }
            }
        }
        let (start, depth) = found.context("no plant at the middle of any place tried")?;
        println!("wheel: a plant {depth} in front of the eye at {:?}", start.focus);
        for (mode, sees) in [("before", false), ("after", true)] {
            live.host.free_set_collide(if sees { free_cam::COLLIDE } else { LIFT });
            live.host.free_set_wheel_sees(sees);
            live.host.free_place(start);
            settle(&mut live)?;
            for i in 0..60 {
                live.host.free_wheel_zoom(0.8);
                for _ in 0..4 {
                    live.drain();
                    std::thread::sleep(frame);
                }
                if sees && i == 3
                    && let (Some(f), Some(cam)) = (live.latest.clone(), live.host.free_camera())
                {
                    png(&args.out.join("marker-wheel.png"), &f)?;
                    // The anchor: the ground (or plant) point the wheel zooms toward, the asked focus.
                    let at = live.host.free_world_screen(cam.focus);
                    let g = tops.at(cam.focus[0].floor() as i32, cam.focus[2].floor() as i32) as f32;
                    let under = live.host.free_world_screen([cam.focus[0], g, cam.focus[2]]);
                    cases.insert("marker-wheel".into(), json!({ "anchor": at, "focus": cam.focus, "ground_under_anchor_at": under,
                        "pitch": cam.pitch_deg }));
                }
            }
            let f = settle(&mut live)?;
            png(&args.out.join(format!("wheel-{mode}.png")), &f)?;
            let cam = live.host.free_shown_camera().context("shown")?;
            let eye = cam.eye();
            let plant_from = (0..3).map(|k| (eye[k] - (start.eye()[k] + depth * cam.basis().0[k])).powi(2)).sum::<f32>().sqrt();
            println!("wheel {mode}: drawn eye {eye:?}, {plant_from} from the plant point first seen, zoom {}", cam.zoom);
            cases.insert(format!("wheel-{mode}"), json!({ "eye": eye, "from_plant": plant_from, "zoom": cam.zoom, "camera": format!("{cam:?}") }));
        }
        live.host.free_set_wheel_sees(true);
        live.host.free_set_pointer(None, 0.0);
    }
    std::fs::write(args.out.join("cases.json"), serde_json::to_string_pretty(&serde_json::Value::Object(cases))?)?;
    live.close();
    Ok(())
}

/// The clearance's cost per frame: the same gestures on two rigs, one with the rule, one
/// without, every advance timed on this thread (what the presenter runs each frame).
fn time(args: &Args, world: &World, tops: &Tops, start: CoreCamera, to: [f32; 3]) -> Result<()> {
    let c = world.config();
    let proj = cubarium::voxel::project::Projection::new(30.0, 2, 0, c)?;
    let map = PickMap::new(&proj, std::sync::Arc::new(PickMap::solid_bits(world)), &[], 0).wrapping_z(c.topology.wraps_z());
    let wraps = Wraps::of(c.width, c.depth, c.topology.wraps_z());
    let ground = |x: i32, z: i32| Some(tops.at(x, z) as f32).filter(|&t| t > 0.0);
    let mut out = serde_json::Map::new();
    for (name, collide) in [("clear", free_cam::COLLIDE), ("off", Collide::Off)] {
        let mut r = FreeRig::new(start);
        let mut ns = Vec::new();
        let step = |r: &mut FreeRig, ns: &mut Vec<u128>| {
            let t = Instant::now();
            r.advance_in(1.0 / 60.0, wraps, collide, ground, Some(&map));
            ns.push(t.elapsed().as_nanos());
        };
        // A pan into the cliff, held there, an orbit tilted down, a far move, held.
        for i in 1..=120 {
            let t = i as f32 / 120.0;
            r.target.focus = std::array::from_fn(|k| start.focus[k] + (to[k] - start.focus[k]) * t);
            step(&mut r, &mut ns);
        }
        for _ in 0..120 {
            step(&mut r, &mut ns);
        }
        for _ in 0..90 {
            r.orbit(2.0, -0.6);
            step(&mut r, &mut ns);
        }
        r.target.focus[0] += 200.0;
        for _ in 0..240 {
            step(&mut r, &mut ns);
        }
        ns.sort_unstable();
        let mean = ns.iter().sum::<u128>() as f64 / ns.len() as f64;
        let p99 = ns[ns.len() * 99 / 100];
        let max = *ns.last().unwrap();
        println!("time {name}: {} frames, mean {:.1} us, p99 {:.1} us, max {:.1} us", ns.len(), mean / 1e3, p99 as f64 / 1e3, max as f64 / 1e3);
        out.insert(name.into(), json!({ "frames": ns.len(), "mean_us": mean / 1e3, "p99_us": p99 as f64 / 1e3, "max_us": max as f64 / 1e3 }));
    }
    std::fs::write(args.out.join("time.json"), serde_json::to_string_pretty(&serde_json::Value::Object(out))?)?;
    Ok(())
}
