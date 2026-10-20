//! **RC-GODOT: the app's free camera** (Wrysk, 2026-10-19, roadmap §8 Q9: a Timberborn-style
//! camera in our own renderer). The hosted renderer ([`super::Hosted`]) draws the world
//! through the render core (`cubarium_gpu::wgpu_backend::render_core`) instead of the slab
//! walk while it is on; today's view stays the default.
//!
//! - [`FreeRig`]: the camera the app steers (orbit, tilt, zoom, pan, the max visible level)
//!   and the one drawn, which eases toward it on the frame clock.
//! - [`today_framing`]: the free camera that starts where today's view is looking.
//! - [`VoxelGpuSink::free_frame`]: one free-camera frame, the volume kept current by an
//!   upload-only walk frame ([`cubarium_gpu::voxel::VoxelRenderer::set_upload_only`]).
//! - [`SurfaceHit`]: the render core's surface texel under the cursor, decoded (picking).
#![forbid(unsafe_code)]

use std::time::Instant;

use anyhow::Result;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, CoreView, Projection};

use super::super::{SinkTarget, VoxelGpuSink};

/// The free camera's vertical field of view, degrees: the FREE-CAM study's (study choice).
pub const FOV_Y_DEG: f32 = 35.0;
/// How long the drawn camera takes to close most of the way to the asked one, seconds
/// (study choice; today's view eases its pan over 0.12 s and its zoom over 0.10 s).
pub const EASE_S: f32 = 0.10;

/// The camera the app steers (`target`) and the one drawn (`current`), easing toward it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeRig {
    pub target: CoreCamera,
    pub current: CoreCamera,
    /// Seconds to close `1 - 1/e` of the way; 0 snaps.
    pub ease_s: f32,
}

impl FreeRig {
    pub fn new(camera: CoreCamera) -> Self {
        Self { target: camera, current: camera, ease_s: EASE_S }
    }

    /// Turn by `dyaw` and tilt by `dpitch` degrees (the core camera holds the tilt in range).
    pub fn orbit(&mut self, dyaw: f32, dpitch: f32) {
        self.target.orbit(dyaw, dpitch);
    }

    /// Zoom by `factor` (under 1 moves in) toward the focus.
    pub fn zoom_by(&mut self, factor: f32) {
        self.target.zoom_by(factor);
    }

    /// A drag of `(dx, dy)` pixels on a `size` picture: the ground at the focus follows the
    /// cursor.
    pub fn pan_pixels(&mut self, dx: f32, dy: f32, size: (u32, u32)) {
        self.target.pan_pixels(dx, dy, size);
    }

    /// Move the focus `right` and `forward` picture heights (at the focus) over the ground,
    /// as the camera faces: the keys' and the screen edge's pan.
    pub fn pan_views(&mut self, right: f32, forward: f32) {
        let h = self.target.picture_height();
        self.target.pan(right * h, forward * h);
    }

    /// Hide everything above `level` (`None`: show all), at once on both cameras.
    pub fn set_slice(&mut self, level: Option<i32>) {
        self.target.set_slice(level);
        self.current.set_slice(level);
    }

    /// Move the asked focus to `focus` (following an animal): x is taken the short way round
    /// a ring `width` voxels wide.
    pub fn look_at(&mut self, focus: [f32; 3], width: u32) {
        let w = width.max(1) as f32;
        let dx = focus[0] - self.target.focus[0];
        let dx = dx - w * (dx / w).round();
        self.target.focus = [self.target.focus[0] + dx, focus[1], focus[2]];
    }

    /// Ease the drawn camera `dt` seconds toward the asked one, both kept on the ring's first
    /// lap (`width` voxels). Returns whether the drawn camera moved.
    pub fn advance(&mut self, dt: f32, width: u32) -> bool {
        let before = self.current;
        let k = if self.ease_s <= 0.0 { 1.0 } else { 1.0 - (-dt.max(0.0) / self.ease_s).exp() };
        let (t, c) = (&self.target, &mut self.current);
        for i in 0..3 {
            c.focus[i] += (t.focus[i] - c.focus[i]) * k;
        }
        let dyaw = (t.yaw_deg - c.yaw_deg + 540.0).rem_euclid(360.0) - 180.0;
        c.yaw_deg = (c.yaw_deg + dyaw * k).rem_euclid(360.0);
        c.pitch_deg += (t.pitch_deg - c.pitch_deg) * k;
        c.zoom = (c.zoom.ln() + (t.zoom.ln() - c.zoom.ln()) * k).exp();
        c.projection = t.projection;
        c.slice = t.slice;
        // Close enough to land: under a hundredth of a voxel or degree, and of the zoom.
        let near = (0..3).all(|i| (t.focus[i] - c.focus[i]).abs() < 0.01)
            && dyaw.abs() * (1.0 - k) < 0.01
            && (t.pitch_deg - c.pitch_deg).abs() < 0.01
            && (t.zoom / c.zoom - 1.0).abs() < 1e-4;
        if near {
            *c = *t;
        }
        let moved = self.current != before;
        // The drawn focus stays on the first lap and the asked one moves with it, so the
        // ease never runs the long way round.
        let shift = self.current.wrap(width);
        self.target.focus[0] -= shift;
        moved
    }

    /// Draw in perspective (the FREE-CAM study's, at [`FOV_Y_DEG`]) or orthographic, the
    /// picture at the focus kept the same height.
    pub fn set_perspective(&mut self, perspective: bool) {
        for c in [&mut self.target, &mut self.current] {
            let h = c.picture_height();
            let th = (FOV_Y_DEG.to_radians() * 0.5).tan();
            match (c.projection, perspective) {
                (Projection::Orthographic, true) => {
                    c.projection = Projection::Perspective { fov_y_deg: FOV_Y_DEG };
                    c.zoom = h / (2.0 * th);
                }
                (Projection::Perspective { .. }, false) => {
                    c.projection = Projection::Orthographic;
                    c.zoom = h;
                }
                _ => {}
            }
            c.zoom_by(1.0);
        }
    }

    /// The camera drawn.
    pub fn camera(&self) -> CoreCamera {
        self.current
    }
}

/// The next max visible level from `slice` by `steps` (positive shows more), in a world
/// whose highest solid level is `top`: a first step down from showing everything cuts the
/// highest solid level, and stepping up past it shows everything again.
pub fn step_slice(slice: Option<i32>, steps: i32, top: i32) -> Option<i32> {
    // A cut above the top (set directly, or the world's top fell) steps from the top.
    let from = slice.unwrap_or(top).min(top);
    let next = from + steps;
    if next >= top { None } else { Some(next.max(0)) }
}

/// The free camera that starts where today's view looks: at the ground under the middle of
/// the picture (`centre`, baseline raster pixels of a renderer at `s` px a voxel, `rise` a
/// voxel of depth, rows from `base`), turned as today's camera (yaw 0), tilted `tilt_deg`,
/// with `across` voxels across a `size` picture at the focus. `ground_z` is the depth at
/// which today's ray through the middle meets the terrain (`None`: the strip's middle,
/// `depth / 2`).
#[allow(clippy::too_many_arguments)]
pub fn today_framing(
    s: u32,
    rise: u32,
    base: i32,
    centre: [f32; 2],
    ground_z: Option<f32>,
    depth: u32,
    tilt_deg: f32,
    across: f32,
    size: (u32, u32),
) -> CoreCamera {
    let s_f = s.max(1) as f32;
    let x = centre[0] / s_f;
    let y0 = (base as f32 - centre[1]) / s_f;
    let z = ground_z.filter(|z| z.is_finite()).unwrap_or(depth as f32 * 0.5);
    let focus = [x, (y0 - rise as f32 / s_f * z).max(0.0), z];
    CoreCamera::framing(focus, 0.0, tilt_deg, FOV_Y_DEG, across.max(1.0), size)
}

/// The render core's surface texel (`shaders/rcore.wgsl` documents it), decoded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceHit {
    /// The cell, voxels (x on the ring's first lap).
    pub cell: [u32; 3],
    /// 0 −z front, 1 +y top, 2 +z back, 3 −x, 4 +x, 5 −y bottom.
    pub face: u32,
    /// 1 terrain, 2 a stamped plant or animal cell.
    pub kind: u32,
    pub material: u32,
    /// View depth, voxels.
    pub depth: f32,
}

impl SurfaceHit {
    /// `None` for sky.
    pub fn decode(t: [u32; 4]) -> Option<Self> {
        let kind = (t[1] >> 11) & 3;
        let face = t[1] & 7;
        if kind == 0 || face == 7 {
            return None;
        }
        Some(Self {
            cell: [t[0] & 0xFFF, (t[0] >> 12) & 0x1FF, t[0] >> 21],
            face,
            kind,
            material: (t[1] >> 13) & 3,
            depth: f32::from_bits(t[2]),
        })
    }
}

/// One free-camera frame.
pub struct FreeFrame {
    /// `size.0 · size.1 · 4` sRGB RGBA bytes.
    pub rgba: Vec<u8>,
    pub size: (u32, u32),
    /// The core's passes, GPU ms.
    pub times: Option<CoreTimes>,
    /// Whether an upload-only walk frame ran first (the world changed).
    pub uploaded: bool,
    /// Wall time on the calling thread: upload, core, read-back, ms.
    pub wall_ms: f64,
}

impl<T: SinkTarget> VoxelGpuSink<T> {
    /// Draw `view` at `size` through the render core: first, when `upload` (the world's
    /// content changed since the last frame drawn here), an upload-only walk frame carries
    /// the newest pack into the volume and is waited for; then the core draws and its sRGB
    /// picture is read back. The walk's raster is left as it was.
    pub fn free_frame(&mut self, view: &CoreView, look: CoreLook, size: (u32, u32), upload: bool) -> Result<FreeFrame> {
        let at = Instant::now();
        let uploaded = upload || self.renderer.world_inputs().is_none();
        if uploaded {
            if let Some(sv) = &mut self.sunvis {
                sv.frame(self.clock_s, self.renderer.params().sun, &mut self.renderer);
            }
            self.renderer.set_upload_only(true);
            let mut encoder = self.gpu.encoder("free camera uploads");
            let recorded = self.renderer.record(&self.gpu, &mut encoder, None);
            self.renderer.set_upload_only(false);
            recorded?;
            let submission = self.gpu.queue.submit([encoder.finish()]);
            self.gpu.device.poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(std::time::Duration::from_secs(10)),
            })?;
            // The walk's raster is now behind the world; an upload-only frame left it marked
            // stale, so the walk's next frame redraws it.
            self.renderer.retire_frame();
        }
        let first = self.core.is_none();
        let (rgba, times) = self.render_core(view, look, size, None)?;
        if first {
            eprintln!("cubarium free camera: first frame (the render core built) in {:.0} ms", at.elapsed().as_secs_f64() * 1e3);
        }
        Ok(FreeFrame { rgba, size, times, uploaded, wall_ms: at.elapsed().as_secs_f64() * 1e3 })
    }

    /// The render core's surface texel at picture pixel `(x, y)` of the last free frame,
    /// decoded (`None`: sky, off the picture, or no free frame drawn yet).
    pub fn free_surface_at(&self, x: u32, y: u32) -> Result<Option<SurfaceHit>> {
        let Some((core, _)) = &self.core else { return Ok(None) };
        Ok(core.read_surface_at(&self.gpu, x, y)?.and_then(SurfaceHit::decode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig() -> FreeRig {
        FreeRig::new(CoreCamera::perspective([100.0, 20.0, 30.0], 0.0, 30.0, FOV_Y_DEG, 80.0))
    }

    #[test]
    fn the_drawn_camera_eases_to_the_asked_one_and_lands() {
        let mut r = rig();
        r.orbit(90.0, 20.0);
        r.zoom_by(0.5);
        r.pan_views(0.25, 0.0);
        assert!(r.advance(1.0 / 60.0, 1000));
        let mid = r.current;
        assert!(mid.yaw_deg > 0.0 && mid.yaw_deg < 90.0, "yaw part way: {}", mid.yaw_deg);
        assert!(mid.zoom < 80.0 && mid.zoom > 40.0, "zoom part way: {}", mid.zoom);
        for _ in 0..240 {
            r.advance(1.0 / 60.0, 1000);
        }
        assert_eq!(r.current, r.target);
        assert!(!r.advance(1.0 / 60.0, 1000), "a landed camera does not move");
    }

    #[test]
    fn yaw_eases_the_short_way_round() {
        let mut r = rig();
        r.orbit(-30.0, 0.0); // asked 330
        r.advance(1.0 / 60.0, 1000);
        assert!(r.current.yaw_deg > 300.0, "turned back through 0, not forward: {}", r.current.yaw_deg);
    }

    #[test]
    fn panning_past_the_seam_keeps_both_cameras_on_the_first_lap_together() {
        let mut r = rig();
        r.ease_s = 0.0;
        r.target.focus[0] = 990.0;
        r.advance(0.0, 1000);
        r.ease_s = EASE_S;
        r.target.pan(20.0, 0.0); // asked 1010: wraps to 10
        r.advance(1.0 / 60.0, 1000);
        for _ in 0..240 {
            r.advance(1.0 / 60.0, 1000);
            assert!((0.0..1000.0).contains(&r.current.focus[0]), "drawn focus on the first lap: {}", r.current.focus[0]);
            let gap = r.target.focus[0] - r.current.focus[0];
            assert!((0.0..=20.0).contains(&gap), "eased forward across the seam, never round: {gap}");
        }
        assert!((r.current.focus[0] - 10.0).abs() < 1e-3, "landed at 10: {}", r.current.focus[0]);
    }

    #[test]
    fn following_takes_the_short_way_round_the_ring() {
        let mut r = rig();
        r.look_at([990.0, 5.0, 40.0], 1000);
        assert_eq!(r.target.focus, [-10.0, 5.0, 40.0]);
    }

    #[test]
    fn switching_projection_keeps_the_picture_height_at_the_focus() {
        let mut r = rig();
        let h = r.target.picture_height();
        r.set_perspective(false);
        assert_eq!(r.target.projection, Projection::Orthographic);
        assert!((r.target.picture_height() - h).abs() < 1e-3);
        r.set_perspective(true);
        assert!((r.target.zoom - 80.0).abs() < 1e-3, "back to the same distance: {}", r.target.zoom);
    }

    #[test]
    fn the_slicer_steps_from_the_highest_solid_level() {
        assert_eq!(step_slice(None, -1, 50), Some(49));
        assert_eq!(step_slice(Some(49), -3, 50), Some(46));
        assert_eq!(step_slice(Some(49), 1, 50), None);
        assert_eq!(step_slice(Some(1), -5, 50), Some(0));
        assert_eq!(step_slice(None, 2, 50), None);
    }

    #[test]
    fn todays_framing_focuses_on_the_ground_under_the_middle() {
        // s 4, rise 2, base 400: the ray through (40, 300) meets the ground at z 10.
        let c = today_framing(4, 2, 400, [40.0, 300.0], Some(10.0), 64, 30.0, 100.0, (1920, 1080));
        assert_eq!(c.focus, [10.0, 25.0 - 0.5 * 10.0, 10.0]);
        assert_eq!(c.yaw_deg, 0.0);
        assert_eq!(c.pitch_deg, 30.0);
        let v = c.view((1920, 1080));
        let p = v.project(c.focus, (1920, 1080)).unwrap();
        assert!((p[0] - 960.0).abs() < 0.5 && (p[1] - 540.0).abs() < 0.5, "focus at the middle: {p:?}");
    }

    #[test]
    fn a_surface_texel_decodes_and_sky_is_none() {
        let cell = 5 | 7 << 12 | 9 << 21;
        let info = 1 | 1 << 11 | 2 << 13;
        let hit = SurfaceHit::decode([cell, info, 12.5f32.to_bits(), 0]).unwrap();
        assert_eq!(hit, SurfaceHit { cell: [5, 7, 9], face: 1, kind: 1, material: 2, depth: 12.5 });
        assert_eq!(SurfaceHit::decode([0, 7, 0, 0]), None);
    }
}
