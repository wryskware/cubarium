//! The render core's camera (Wrysk, 2026-10-19, roadmap §8 Q9: a Timberborn-style camera).
//! Orbit to any yaw, tilt, zoom, pan, perspective or orthographic, and a max-visible-level
//! slicer. World coordinates are voxels: x round the ring, y up, z away from today's camera.
//!
//! A camera becomes a [`CoreView`]: the per-pixel ray as a linear map of the pixel position
//! (what the GPU walks) and the view-projection (what rastered passes and the motion
//! vectors use). Pixel `q` is in pixels, y down, `q = (px + 0.5, py + 0.5)` at a pixel's
//! centre.
#![forbid(unsafe_code)]

use super::horizon::Bend;

/// The lowest and highest tilt, degrees below the horizon. 90 looks straight down.
/// HORIZON: [`CoreCamera::orbit_within`] takes a lower one, down to [`PITCH_FLOOR`] (the app's
/// `[light] camera_pitch_min_deg`); [`PITCH_MIN`] is the limit everywhere else, as before.
pub const PITCH_MIN: f32 = 5.0;
pub const PITCH_MAX: f32 = 90.0;
/// HORIZON: the lowest tilt any setting may ask, degrees below the horizon (30 above it).
pub const PITCH_FLOOR: f32 = -30.0;
/// The nearest and farthest zoom: the eye's distance (perspective) or the picture's height
/// (orthographic), voxels.
pub const ZOOM_MIN: f32 = 4.0;
pub const ZOOM_MAX: f32 = 4096.0;
/// The perspective's near plane, voxels (depth only: rays start at the eye).
pub const NEAR: f32 = 0.25;
/// How far past the focus a ray goes, voxels.
pub const REACH_PAST_FOCUS: f32 = 1200.0;

#[cfg(test)]
#[path = "camera_zoom_tests.rs"]
mod zoom_tests;

#[cfg(test)]
#[path = "camera_orbit_tests.rs"]
mod orbit_tests;

#[cfg(test)]
#[path = "camera_pan_tests.rs"]
mod pan_tests;

pub type Vec3 = [f32; 3];
/// Column-major (`m[c][r]`), as WGSL's `mat4x4<f32>` takes it.
pub type Mat4 = [[f32; 4]; 4];

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: Vec3, k: f32) -> Vec3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn normalize(a: Vec3) -> Vec3 {
    scale(a, 1.0 / dot(a, a).sqrt())
}

/// `m` times the point or direction `v` (w = 1 or 0).
pub fn transform(m: &Mat4, v: Vec3, w: f32) -> [f32; 4] {
    let mut out = [0.0; 4];
    for (r, o) in out.iter_mut().enumerate() {
        *o = m[0][r] * v[0] + m[1][r] * v[1] + m[2][r] * v[2] + m[3][r] * w;
    }
    out
}

/// `m` after a shift of every point by `dx` along x.
pub fn shifted_x(m: &Mat4, dx: f32) -> Mat4 {
    let mut out = *m;
    for r in 0..4 {
        out[3][r] += m[0][r] * dx;
    }
    out
}

/// Forward, right and up of a camera turned `yaw` degrees from today's view (+z) toward
/// +x and looking `pitch` degrees down.
pub fn basis(yaw_deg: f32, pitch_deg: f32) -> (Vec3, Vec3, Vec3) {
    let (y, p) = (yaw_deg.to_radians(), pitch_deg.to_radians());
    let f = [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
    let r = [y.cos(), 0.0, -y.sin()];
    (f, r, cross(f, r))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// `fov_y_deg`: the vertical field of view.
    Perspective { fov_y_deg: f32 },
    Orthographic,
}

/// The orbit camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoreCamera {
    /// The point orbited and zoomed toward, voxels (x need not be on the ring's first lap).
    pub focus: Vec3,
    /// Degrees from today's view direction (+z) toward +x; any value.
    pub yaw_deg: f32,
    /// Degrees below the horizon, held in [PITCH_MIN, PITCH_MAX].
    pub pitch_deg: f32,
    /// Perspective: the eye's distance from the focus. Orthographic: the picture's height.
    /// Voxels, held in [ZOOM_MIN, ZOOM_MAX].
    pub zoom: f32,
    pub projection: Projection,
    /// The max visible level: cells above this y are hidden, and the tops they cut are
    /// drawn as open tops. `None` shows everything.
    pub slice: Option<i32>,
}

impl CoreCamera {
    pub fn perspective(focus: Vec3, yaw_deg: f32, pitch_deg: f32, fov_y_deg: f32, distance: f32) -> Self {
        let mut c = Self {
            focus,
            yaw_deg,
            pitch_deg,
            zoom: distance,
            projection: Projection::Perspective { fov_y_deg },
            slice: None,
        };
        c.orbit(0.0, 0.0);
        c.zoom_by(1.0);
        c
    }

    /// A perspective camera far enough back that `across` voxels span the picture's width
    /// at the focus.
    pub fn framing(focus: Vec3, yaw_deg: f32, pitch_deg: f32, fov_y_deg: f32, across: f32, size: (u32, u32)) -> Self {
        let aspect = size.0 as f32 / size.1 as f32;
        let th = (fov_y_deg.to_radians() * 0.5).tan();
        Self::perspective(focus, yaw_deg, pitch_deg, fov_y_deg, across * 0.5 / (th * aspect))
    }

    /// An orthographic camera whose picture is `height` voxels tall.
    pub fn orthographic(focus: Vec3, yaw_deg: f32, pitch_deg: f32, height: f32) -> Self {
        let mut c = Self {
            focus,
            yaw_deg,
            pitch_deg,
            zoom: height,
            projection: Projection::Orthographic,
            slice: None,
        };
        c.orbit(0.0, 0.0);
        c.zoom_by(1.0);
        c
    }

    /// Turn by `dyaw` (kept in [0, 360)) and tilt by `dpitch` (held in its range), degrees.
    pub fn orbit(&mut self, dyaw: f32, dpitch: f32) {
        self.orbit_within(dyaw, dpitch, PITCH_MIN);
    }

    /// HORIZON: [`Self::orbit`] with the lowest tilt `lowest` (held in [`PITCH_FLOOR`],
    /// [`PITCH_MAX`]) instead of [`PITCH_MIN`]: negative looks above the horizon.
    pub fn orbit_within(&mut self, dyaw: f32, dpitch: f32, lowest: f32) {
        let lowest = lowest.clamp(PITCH_FLOOR, PITCH_MAX);
        self.yaw_deg = (self.yaw_deg + dyaw).rem_euclid(360.0);
        self.pitch_deg = (self.pitch_deg + dpitch).clamp(lowest, PITCH_MAX);
    }

    /// HORIZON: [`Self::orbit_about`] with the lowest tilt `lowest` ([`Self::orbit_within`]).
    pub fn orbit_about_within(&mut self, pivot: Vec3, dyaw: f32, dpitch: f32, lowest: f32) {
        let rel = self.focus_from(pivot);
        self.orbit_within(dyaw, dpitch, lowest);
        self.set_focus_from(pivot, rel);
    }

    /// ORBIT-PIVOT (Wrysk, 2026-11-02: "when you right click, a ray is cast to whatever terrain
    /// youre mouse is on and thats what the camera orbits around"): [`Self::orbit`], with the
    /// whole camera turned rigidly about `pivot` instead of about the focus. The focus moves to
    /// `pivot + R (focus - pivot)`, `R` the turn from the old basis to the new one (the tilt
    /// held in range first, so `R` is the turn actually made); the zoom is kept. `pivot` then
    /// stays on its pixel, in perspective and orthographic alike.
    pub fn orbit_about(&mut self, pivot: Vec3, dyaw: f32, dpitch: f32) {
        let rel = self.focus_from(pivot);
        self.orbit(dyaw, dpitch);
        self.set_focus_from(pivot, rel);
    }

    /// The focus as seen from `pivot` in the camera's own frame: `focus - pivot` along its
    /// right, up and forward.
    pub fn focus_from(&self, pivot: Vec3) -> Vec3 {
        let (f, r, u) = self.basis();
        let d = sub(self.focus, pivot);
        [dot(d, r), dot(d, u), dot(d, f)]
    }

    /// Put the focus at `rel` (right, up, forward in the camera's frame, as
    /// [`Self::focus_from`] gives it) from `pivot`.
    pub fn set_focus_from(&mut self, pivot: Vec3, rel: Vec3) {
        let (f, r, u) = self.basis();
        self.focus = add(pivot, add(add(scale(r, rel[0]), scale(u, rel[1])), scale(f, rel[2])));
    }

    /// Zoom by `factor` (under 1 moves in), held in its range.
    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
    }

    /// Put the perspective focus on the middle ray at its measured ground distance.
    /// The distance can transiently be outside the wheel limits: clamping it here
    /// would move the eye before the first frame of the zoom.
    pub fn refocus(&mut self, distance: f32) {
        self.focus = add(self.focus, scale(self.basis().0, distance - self.zoom));
        self.zoom = distance;
    }

    /// Frame the opening view (yaw zero, looking along +z) with at most one lap
    /// at every visible level. Horizontal sections of the frustum are widest and
    /// longest at y=0; a ring also ends at its back wall.
    pub fn frame_one_lap(&mut self, size: (u32, u32), width: u32, depth: u32, wrap_z: bool) {
        let Projection::Perspective { fov_y_deg } = self.projection else { return };
        let half_y = (0.5 * fov_y_deg.to_radians()).tan();
        let half_x = half_y * size.0.max(1) as f32 / size.1.max(1) as f32;
        let (s, c) = self.pitch_deg.to_radians().sin_cos();
        let down = s - half_y * c;
        let max_depth = width as f32 / (2.0 * half_x);
        // At the top row, view depth to the floor is eye_y / down.
        let floor_limit = (max_depth * down - self.focus[1]) / s;
        let limit = if wrap_z {
            // Difference of the top and bottom rows' forward ground slopes.
            let eye_height = depth as f32 * down * (s + half_y * c) / (2.0 * half_y);
            floor_limit.min((eye_height - self.focus[1]) / s)
        } else {
            // The farthest point can be no deeper than (z=depth, y=0).
            let wall_limit = max_depth - (depth as f32 - self.focus[2]) * c - self.focus[1] * s;
            floor_limit.max(wall_limit)
        };
        self.zoom = self.zoom.min(limit.max(ZOOM_MIN));
    }

    /// Torus app zoom ceiling. Low views retain horizon reach; a smoothstep in pitch
    /// blends to a fixed ceiling safe for every pitch at or above `steep_pitch_deg`.
    /// The bound includes the frame corners on ground y=0, measured from the eye's
    /// ground projection (the haze origin). Elevated terrain is closer to the eye.
    /// Keep this separate from the renderer's absolute bounds: diagnostic cameras can
    /// still exercise the complete frustum. Apply to the rig's goal, then ease it.
    pub fn torus_zoom_max(&self, size: (u32, u32), world_width: f32, haze_start_worlds: f32,
        low_pitch_deg: f32, steep_pitch_deg: f32, haze_fraction: f32) -> f32 {
        let low = low_pitch_deg.clamp(PITCH_MIN, PITCH_MAX - 0.001);
        let steep = steep_pitch_deg.clamp(low + 0.001, PITCH_MAX);
        let t = ((self.pitch_deg - low) / (steep - low)).clamp(0.0, 1.0);
        if t == 0.0 {
            return ZOOM_MAX;
        }
        let aspect = size.0.max(1) as f32 / size.1.max(1) as f32;
        let (s, c) = steep.to_radians().sin_cos();
        let radius = world_width.max(0.0) * haze_start_worlds.max(0.0) * haze_fraction.clamp(0.0, 1.0);
        let height = self.focus[1].max(0.0);
        let ceiling = match self.projection {
            Projection::Perspective { fov_y_deg } => {
                let th = (fov_y_deg.to_radians() * 0.5).tan();
                // All steep rays point down only when the upper edge is below horizon.
                // horizontal/down is largest at the upper corners and decreases with pitch.
                let down = s - th * c;
                if down <= 0.0 { ZOOM_MIN } else {
                    let slope = ((th * aspect).powi(2) + (c + th * s).powi(2)).sqrt() / down;
                    // eye height <= focus height + zoom, conservative throughout steep range.
                    radius / slope - height
                }
            }
            Projection::Orthographic => {
                // The parallel eye is 600 voxels back. Its projected offset from the
                // ground-centred frame shrinks with pitch, as does the corner radius.
                let offset = 600.0 * c + height * c / s;
                (radius - offset) / (0.5 * (aspect * aspect + 1.0 / (s * s)).sqrt())
            }
        }.clamp(ZOOM_MIN, ZOOM_MAX);
        ZOOM_MAX + (ceiling - ZOOM_MAX) * (t * t * (3.0 - 2.0 * t))
    }

    /// Clamp only the requested camera; the free rig eases the drawn camera on its clock.
    pub fn clamp_torus_zoom(&mut self, size: (u32, u32), world_width: f32, haze_start_worlds: f32,
        low_pitch_deg: f32, steep_pitch_deg: f32, haze_fraction: f32) {
        self.zoom = self.zoom.clamp(ZOOM_MIN, self.torus_zoom_max(size, world_width,
            haze_start_worlds, low_pitch_deg, steep_pitch_deg, haze_fraction));
    }

    /// Move the focus over the ground: `right` and `forward` voxels as the camera faces.
    pub fn pan(&mut self, right: f32, forward: f32) {
        let y = self.yaw_deg.to_radians();
        self.focus[0] += right * y.cos() + forward * y.sin();
        self.focus[2] += -right * y.sin() + forward * y.cos();
    }

    /// A drag of `(dx, dy)` pixels on a `size` picture: the ground at the focus follows the
    /// cursor.
    pub fn pan_pixels(&mut self, dx: f32, dy: f32, size: (u32, u32)) {
        let per_px = self.picture_height() / size.1 as f32;
        // HORIZON: level or looking up, a drag pans as at today's lowest tilt.
        let tilt = self.pitch_deg.max(PITCH_MIN).to_radians().sin().max(0.05);
        self.pan(-dx * per_px, dy * per_px / tilt);
    }

    /// Hide everything above level `level` (a y), or show all (`None`).
    pub fn set_slice(&mut self, level: Option<i32>) {
        self.slice = level;
    }

    /// Keep the focus on the ring's first lap, `width` voxels round: the shift applied to x.
    pub fn wrap(&mut self, width: u32) -> f32 {
        let w = width as f32;
        let shift = (self.focus[0] / w).floor() * w;
        self.focus[0] -= shift;
        shift
    }

    /// [`Self::wrap`]'s twin in z on a torus `depth` voxels round (WRAP-APP): keep the focus on
    /// the first lap in z too, as the torus's laps expect (`mesh_core::laps_2d`); the shift
    /// applied to z. Never called on a ring, whose z has walls.
    pub fn wrap_depth(&mut self, depth: u32) -> f32 {
        let d = depth.max(1) as f32;
        let shift = (self.focus[2] / d).floor() * d;
        self.focus[2] -= shift;
        shift
    }

    /// The picture's height at the focus, voxels.
    pub fn picture_height(&self) -> f32 {
        self.picture_height_at(self.zoom)
    }

    /// CAM: the picture's height `depth` voxels in front of the eye (along its forward), voxels:
    /// what a picture height of motion is for something that far away. Orthographic, the same
    /// at every depth (its height).
    pub fn picture_height_at(&self, depth: f32) -> f32 {
        match self.projection {
            Projection::Perspective { fov_y_deg } => 2.0 * depth * (fov_y_deg.to_radians() * 0.5).tan(),
            Projection::Orthographic => self.zoom,
        }
    }

    /// CAM (Wrysk, 2026-12-01: "panning should feel 1:1 with the mouse movement at all zoom
    /// levels"): move the focus over the level (its height, the turn, tilt and zoom kept) so
    /// that world point `p` is on the ray through picture point `q` (pixels, y down) of a `size`
    /// picture: `p` lands under `q`. The camera moves rigidly, so the ray's direction is the
    /// same before and after and only its start moves: it must come to `p`'s level ahead of it,
    /// within twice the view's reach (room for a point the picture draws at its far edge to go
    /// on along it; nearer the horizon a pixel is worth ever more ground). Returns whether it
    /// moved; `false` leaves the camera as it was (the ray runs level, or in perspective away
    /// from `p`'s level or too far: at or past the horizon).
    pub fn hold_under(&mut self, p: Vec3, q: [f32; 2], size: (u32, u32)) -> bool {
        let rays = self.view(size).rays;
        let (o, d) = rays.at(q);
        if d[1].abs() < 1e-6 {
            return false;
        }
        let t = (p[1] - o[1]) / d[1];
        // Parallel rays land a point on its pixel from either side of the plane they start
        // from: only a perspective ray has an ahead and a horizon.
        let parallel = self.projection == Projection::Orthographic;
        if !(parallel || (t > 0.0 && t <= 2.0 * rays.reach)) {
            return false;
        }
        // The ray must start at `p - t d`: the whole camera moves by that less where it starts.
        let (mx, mz) = (p[0] - d[0] * t - o[0], p[2] - d[2] * t - o[2]);
        if !(mx.is_finite() && mz.is_finite()) {
            return false;
        }
        self.focus[0] += mx;
        self.focus[2] += mz;
        true
    }

    /// HORIZON: [`Self::hold_under`] under a bend of `shape`'s strength (`k`, `flat`; it is
    /// measured from this camera's focus, which moves with the camera): world point `p` is
    /// DRAWN under `q` after the move. The bend moves with the focus, so in the camera's own
    /// frame the land is fixed and slides under it: the ray through `q` must meet `p`'s level
    /// as drawn now (lowered by the drop, [`Bend::ray_meets_level`]), and the camera moves by
    /// what puts `p` at that crossing. Flat, exactly [`Self::hold_under`].
    pub fn hold_under_bent(&mut self, p: Vec3, q: [f32; 2], size: (u32, u32), shape: Bend) -> bool {
        if shape.is_flat() {
            return self.hold_under(p, q, size);
        }
        let rays = self.view(size).rays;
        let (o, d) = rays.at(q);
        let bend = shape.centred([self.focus[0], self.focus[2]]);
        let parallel = self.projection == Projection::Orthographic;
        let from = if parallel { -2.0 * rays.reach } else { 0.0 };
        let Some(t) = bend.ray_meets_level(o, d, p[1], from, 2.0 * rays.reach) else { return false };
        let (mx, mz) = (p[0] - (o[0] + d[0] * t), p[2] - (o[2] + d[2] * t));
        if !(mx.is_finite() && mz.is_finite()) {
            return false;
        }
        self.focus[0] += mx;
        self.focus[2] += mz;
        true
    }

    /// HORIZON: the world point whose level is `level` drawn under picture point `q` (the ray
    /// meets that level as `bend` draws it, within the view's reach), as [`Self::level_point`]
    /// does when flat.
    pub fn level_point_bent(&self, q: [f32; 2], size: (u32, u32), level: f32, bend: Bend) -> Option<Vec3> {
        if bend.is_flat() {
            return self.level_point(q, size, level);
        }
        let rays = self.view(size).rays;
        let (o, d) = rays.at(q);
        let t = bend.ray_meets_level(o, d, level, 0.0, rays.reach)?;
        (t > 0.0).then(|| bend.unbent(add(o, scale(d, t))))
    }

    /// CAM: where the ray through picture point `q` of a `size` picture meets the level
    /// `y = level` ahead of it, within the view's reach (`None`: it does not).
    pub fn level_point(&self, q: [f32; 2], size: (u32, u32), level: f32) -> Option<Vec3> {
        let rays = self.view(size).rays;
        let (o, d) = rays.at(q);
        if d[1].abs() < 1e-6 {
            return None;
        }
        let t = (level - o[1]) / d[1];
        (t > 0.0 && t <= rays.reach).then(|| add(o, scale(d, t)))
    }

    /// CAM: the ray through picture point `q` of a `size` picture (start, unit direction) and
    /// how far it reaches, voxels.
    pub fn ray(&self, q: [f32; 2], size: (u32, u32)) -> (Vec3, Vec3, f32) {
        let rays = self.view(size).rays;
        let (o, d) = rays.at(q);
        (o, d, rays.reach)
    }

    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        basis(self.yaw_deg, self.pitch_deg)
    }

    /// The perspective eye; for an orthographic camera, the centre of the plane its rays
    /// start from (well clear of the world).
    pub fn eye(&self) -> Vec3 {
        let (f, _, _) = self.basis();
        let back = match self.projection {
            Projection::Perspective { .. } => self.zoom,
            Projection::Orthographic => 600.0,
        };
        add(self.focus, scale(f, -back))
    }

    /// The view at `size` pixels.
    pub fn view(&self, size: (u32, u32)) -> CoreView {
        let (f, r, u) = self.basis();
        let (w, h) = (size.0 as f32, size.1 as f32);
        let aspect = w / h;
        let eye = self.eye();
        let mut view = match self.projection {
            Projection::Perspective { fov_y_deg } => {
                let th = (fov_y_deg.to_radians() * 0.5).tan();
                let reach = self.zoom + REACH_PAST_FOCUS;
                let rays = RayMap {
                    origin: eye,
                    origin_x: [0.0; 3],
                    origin_y: [0.0; 3],
                    dir: add(add(f, scale(r, -th * aspect)), scale(u, th)),
                    dir_x: scale(r, 2.0 * th * aspect / w),
                    dir_y: scale(u, -2.0 * th / h),
                    reach,
                };
                // clip = (r.(P-E) / (th aspect), u.(P-E) / th, A z + B, z), z = f.(P-E).
                let (a, b) = (reach / (reach - NEAR), -reach * NEAR / (reach - NEAR));
                let sx = 1.0 / (th * aspect);
                let sy = 1.0 / th;
                let rows = [scale(r, sx), scale(u, sy), scale(f, a), f];
                let consts = [-sx * dot(r, eye), -sy * dot(u, eye), -a * dot(f, eye) + b, -dot(f, eye)];
                CoreView {
                    rays,
                    eye,
                    forward: f,
                    view_proj: from_rows(rows, consts),
                    slice: self.slice,
                    haze_full: 0.0,
                    camera_focus_depth: None,
                    bend: Bend::default(),
                }
            }
            Projection::Orthographic => {
                let half_h = self.zoom * 0.5;
                let half_w = half_h * aspect;
                let origin = add(add(eye, scale(r, -half_w)), scale(u, half_h));
                let rays = RayMap {
                    origin,
                    origin_x: scale(r, 2.0 * half_w / w),
                    origin_y: scale(u, -2.0 * half_h / h),
                    dir: f,
                    dir_x: [0.0; 3],
                    dir_y: [0.0; 3],
                    reach: 600.0 + REACH_PAST_FOCUS,
                };
                CoreView::parallel(rays, self.slice, size)
            }
        };
        view.camera_focus_depth = Some(super::sky::focus_depth(self));
        // HORIZON: a bend is measured from the ground point the camera orbits.
        view.bend.at = [self.focus[0], self.focus[2]];
        view
    }
}

fn from_rows(rows: [Vec3; 4], consts: [f32; 4]) -> Mat4 {
    let mut m = [[0.0; 4]; 4];
    for (ri, (row, k)) in rows.iter().zip(consts).enumerate() {
        for c in 0..3 {
            m[c][ri] = row[c];
        }
        m[3][ri] = k;
    }
    m
}

/// One pixel's ray as a linear map of its position `q`: origin `origin + q.x origin_x +
/// q.y origin_y`, direction `dir + q.x dir_x + q.y dir_y` (unnormalised), voxels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayMap {
    pub origin: Vec3,
    pub origin_x: Vec3,
    pub origin_y: Vec3,
    pub dir: Vec3,
    pub dir_x: Vec3,
    pub dir_y: Vec3,
    /// The longest ray, voxels.
    pub reach: f32,
}

impl RayMap {
    pub fn at(&self, q: [f32; 2]) -> (Vec3, Vec3) {
        let o = add(add(self.origin, scale(self.origin_x, q[0])), scale(self.origin_y, q[1]));
        let d = add(add(self.dir, scale(self.dir_x, q[0])), scale(self.dir_y, q[1]));
        (o, normalize(d))
    }
}

/// What the GPU draws from: the rays, the forward axis (for view depth), the
/// view-projection (wgpu clip space, z 0..1), and the slicer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoreView {
    pub rays: RayMap,
    /// Perspective eye, or the centre of a parallel camera's ray plane.
    pub eye: Vec3,
    pub forward: Vec3,
    pub view_proj: Mat4,
    pub slice: Option<i32>,
    /// Full horizontal distance haze from the eye, voxels; zero leaves lap culling off.
    pub haze_full: f32,
    /// The free camera's eye-to-focus view depth, voxels; used by sky/weather framing.
    /// Parallel views without a camera leave this absent for the strip-based fallback.
    pub camera_focus_depth: Option<f32>,
    /// HORIZON's bend ([`Bend`]): every rastered point is drawn lower by its law, measured
    /// from the camera's focus (a view without a camera: its eye). Flat by default; the render
    /// core sets its strength from `CoreLook::horizon`.
    pub bend: Bend,
}

impl CoreView {
    /// HORIZON: the box `lo..hi` widened down by the most the bend can lower any point of it
    /// (the drop grows with ground distance from the focus: largest at a corner of its ground
    /// rectangle): what a cull of bent geometry must test. Unchanged when flat.
    pub fn bent_box(&self, lo: Vec3, hi: Vec3) -> (Vec3, Vec3) {
        (self.bent_lower_corner(lo, hi).0, hi)
    }

    /// Lower corner of the conservative box and the distance used for
    /// the drop. A moving view can reuse the distance to bound the next
    /// drop. A flat view never drops and needs no distance.
    #[inline]
    pub fn bent_lower_corner(&self, lo: Vec3, hi: Vec3) -> (Vec3, f32) {
        if self.bend.is_flat() {
            return (lo, 0.0);
        }
        let [ax, az] = self.bend.at;
        let dx = (lo[0] - ax).abs().max((hi[0] - ax).abs());
        let dz = (lo[2] - az).abs().max((hi[2] - az).abs());
        let distance = dx.hypot(dz);
        ([lo[0], lo[1] - self.bend.drop(distance), lo[2]], distance)
    }

    /// HORIZON: **where world point `p` is drawn** under this view's bend: pixel x, pixel y
    /// (y down) and clip depth ([`Self::project`] of [`Bend::bent`]). Every marker, label and
    /// screen-space pick over a world position goes through this, so it sits where the land
    /// under it is drawn.
    pub fn project_drawn(&self, p: Vec3, size: (u32, u32)) -> Option<[f32; 3]> {
        self.project(self.bend.bent(p), size)
    }

    /// This view drawn under `bend` (measured from wherever `bend.at` says).
    pub fn with_bend(mut self, bend: Bend) -> Self {
        self.bend = bend;
        self
    }
}

impl CoreView {
    /// A view whose rays are parallel (orthographic, or today's oblique projection): the
    /// view-projection is the inverse of `[origin_x | origin_y | dir]`.
    pub fn parallel(rays: RayMap, slice: Option<i32>, size: (u32, u32)) -> Self {
        let d = normalize(rays.dir);
        let rays = RayMap { dir: d, ..rays };
        let (a, b, c) = (rays.origin_x, rays.origin_y, d);
        // Rows of the inverse of the matrix whose columns are a, b, c.
        let det = dot(a, cross(b, c));
        let inv = [scale(cross(b, c), 1.0 / det), scale(cross(c, a), 1.0 / det), scale(cross(a, b), 1.0 / det)];
        let o = rays.origin;
        let (w, h) = (size.0 as f32, size.1 as f32);
        // q.x, q.y and t of point P: inv (P - o). ndc.x = 2 q.x / w - 1, ndc.y = 1 - 2 q.y / h,
        // z = t / reach.
        let rows = [scale(inv[0], 2.0 / w), scale(inv[1], -2.0 / h), scale(inv[2], 1.0 / rays.reach), [0.0; 3]];
        let consts = [
            -2.0 / w * dot(inv[0], o) - 1.0,
            2.0 / h * dot(inv[1], o) + 1.0,
            -dot(inv[2], o) / rays.reach,
            1.0,
        ];
        let eye = add(add(o, scale(a, 0.5 * w)), scale(b, 0.5 * h));
        Self {
            rays,
            eye,
            forward: d,
            view_proj: from_rows(rows, consts),
            slice,
            haze_full: 0.0,
            camera_focus_depth: None,
            bend: Bend { at: [eye[0], eye[2]], ..Bend::default() },
        }
    }

    /// Today's oblique projection (`crate::voxel::slab_hit`), pixel for pixel: picture
    /// pixel q is raster pixel `(x0, y0) + q / zoom` of a renderer at `s` px a voxel and
    /// `rise` px a voxel of depth, its rows from `base`.
    pub fn oblique(s: u32, rise: u32, base: i32, x0: f32, y0: f32, zoom: f32, size: (u32, u32)) -> Self {
        let (s, rise) = (s as f32, rise as f32);
        let rays = RayMap {
            origin: [x0 / s, (base as f32 - y0 + rise) / s, -1.0],
            origin_x: [1.0 / (s * zoom), 0.0, 0.0],
            origin_y: [0.0, -1.0 / (s * zoom), 0.0],
            dir: [0.0, -rise / s, 1.0],
            dir_x: [0.0; 3],
            dir_y: [0.0; 3],
            reach: 4000.0,
        };
        Self::parallel(rays, None, size)
    }

    /// Where world point `p` lands: pixel x, pixel y (y down) and clip depth, or `None`
    /// behind the camera.
    pub fn project(&self, p: Vec3, size: (u32, u32)) -> Option<[f32; 3]> {
        let c = transform(&self.view_proj, p, 1.0);
        if c[3] <= 0.0 {
            return None;
        }
        let n = [c[0] / c[3], c[1] / c[3], c[2] / c[3]];
        Some([(n[0] * 0.5 + 0.5) * size.0 as f32, (0.5 - n[1] * 0.5) * size.1 as f32, n[2]])
    }

    /// The highest visible level plus one in a world `height` tall.
    pub fn visible_top(&self, height: u32) -> i32 {
        visible_top(self.slice, height)
    }
}

/// HORIZON: [`first_solid`] for the camera's ray drawn under `bend`: how far along the drawn
/// ray it first meets a solid cell as drawn (flat, exactly [`first_solid`]).
pub fn first_solid_bent(o: Vec3, d: Vec3, reach: f32, height: u32, bend: Bend, solid: impl Fn(i32, i32, i32) -> bool) -> (Option<f32>, u32) {
    if bend.is_flat() {
        return first_solid(o, d, reach, height, solid);
    }
    // HORIZON: the camera's straight ray, drawn under `bend`, is a curve through the world's
    // cells (each of its points unbent, `Bend::unbent`). Walked as chords of 8 voxels of ray:
    // the curve's sag over one is k 4^2 voxels (under a tenth of a voxel for any radius over
    // 80 voxels), so each chord's cell walk is the curve's. Returns the distance along the
    // drawn ray, so the point is `o + d t` as drawn.
    const CHORD: f32 = 8.0;
    let at = |t: f32| bend.unbent(add(o, scale(d, t)));
    let mut visited = 0;
    let mut t0 = 0.0f32;
    while t0 < reach {
        let t1 = (t0 + CHORD).min(reach);
        let (a, b) = (at(t0), at(t1));
        let v = sub(b, a);
        let len = dot(v, v).sqrt();
        if len > 1e-6 {
            let (hit, n) = first_solid(a, scale(v, 1.0 / len), len, height, &solid);
            visited += n;
            if let Some(s) = hit {
                return (Some(t0 + (t1 - t0) * (s / len)), visited);
            }
        }
        t0 = t1;
    }
    (None, visited)
}

/// CAM: how far along the ray from `o` in unit direction `d` it first enters a solid cell of a
/// world `height` voxels tall, within `reach` voxels: a cell walk (Amanatides and Woo), one
/// cell a step. `solid(x, y, z)` names the solid cells (any `x` and `z`: the caller wraps its
/// laps); under level 0 is ground. `None`: nothing within reach. Also returns the cells
/// visited (the work done).
pub fn first_solid(o: Vec3, d: Vec3, reach: f32, height: u32, solid: impl Fn(i32, i32, i32) -> bool) -> (Option<f32>, u32) {
    let top = height as f32;
    // The part of the ray inside the world's levels [0, top].
    let (mut t0, mut t1) = (0.0f32, reach);
    if d[1].abs() < 1e-9 {
        if !(0.0..top).contains(&o[1]) {
            return (None, 0);
        }
    } else {
        let (a, b) = ((0.0 - o[1]) / d[1], (top - o[1]) / d[1]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    if !(t0 <= t1) || !t0.is_finite() {
        return (None, 0);
    }
    // The ray leaves the world's levels downward at t1: the ground under it, if within reach.
    let floor = (d[1] < 0.0 && (o[1] + d[1] * t1) <= 1e-3).then_some(t1);
    let at = |t: f32| add(o, scale(d, t));
    let start = at(t0);
    let mut cell = [0i32; 3];
    let mut step = [0i32; 3];
    let mut next = [f32::INFINITY; 3];
    let mut delta = [f32::INFINITY; 3];
    for i in 0..3 {
        cell[i] = start[i].floor() as i32;
        if i == 1 {
            // Entering at the top or bottom face, the start may round onto the next level.
            cell[1] = cell[1].clamp(0, height.max(1) as i32 - 1);
        }
        if d[i] > 0.0 {
            step[i] = 1;
            delta[i] = 1.0 / d[i];
            next[i] = t0 + ((cell[i] + 1) as f32 - start[i]) / d[i];
        } else if d[i] < 0.0 {
            step[i] = -1;
            delta[i] = -1.0 / d[i];
            next[i] = t0 + (cell[i] as f32 - start[i]) / d[i];
        }
    }
    let mut t = t0;
    let mut visited = 0;
    let most = (3.0 * (t1 - t0) + 8.0).min(1.0e6) as u32;
    while t <= t1 && visited < most {
        visited += 1;
        if (0..height as i32).contains(&cell[1]) && solid(cell[0], cell[1], cell[2]) {
            return (Some(t), visited);
        }
        let i = if next[0] <= next[1] && next[0] <= next[2] { 0 } else if next[1] <= next[2] { 1 } else { 2 };
        t = next[i];
        next[i] += delta[i];
        cell[i] += step[i];
    }
    (floor, visited)
}

/// The slicer: cells at y >= this are hidden. `slice` is the highest visible level.
pub fn visible_top(slice: Option<i32>, height: u32) -> i32 {
    match slice {
        None => height as i32,
        Some(level) => (level + 1).clamp(1, height as i32),
    }
}

/// The distance along ray `(o, d)` (d unit) to its nearest approach to `p`.
#[cfg(test)]
fn along(o: Vec3, d: Vec3, p: Vec3) -> (f32, f32) {
    let t = dot(sub(p, o), d);
    let off = sub(add(o, scale(d, t)), p);
    (t, dot(off, off).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (1920, 1080);

    fn round_trip(view: &CoreView, p: Vec3) {
        let q = view.project(p, SIZE).expect("in front");
        let (o, d) = view.rays.at([q[0], q[1]]);
        let (t, miss) = along(o, d, p);
        assert!(t > 0.0, "point behind the ray's origin: t {t}");
        assert!(miss < 1e-2 * (1.0 + t / 100.0), "ray through the projected pixel misses by {miss}");
        // Clip depth rises with distance.
        let far = view.project(add(p, scale(view.forward, 10.0)), SIZE).unwrap();
        assert!(far[2] > q[2] && q[2] > 0.0 && far[2] < 1.0, "depth {} -> {}", q[2], far[2]);
    }

    #[test]
    fn perspective_rays_pass_through_projected_points() {
        let cam = CoreCamera::perspective([100.0, 40.0, 50.0], 35.0, 35.0, 35.0, 180.0);
        let view = cam.view(SIZE);
        for p in [[100.0, 40.0, 50.0], [80.0, 30.0, 70.0], [130.0, 55.0, 30.0]] {
            round_trip(&view, p);
        }
        // The focus lands mid-picture.
        let q = view.project(cam.focus, SIZE).unwrap();
        assert!((q[0] - 960.0).abs() < 0.05 && (q[1] - 540.0).abs() < 0.05, "{q:?}");
    }

    #[test]
    fn orthographic_and_oblique_rays_pass_through_projected_points() {
        for yaw in [0.0, 90.0, 215.0] {
            let view = CoreCamera::orthographic([300.0, 40.0, 50.0], yaw, 50.0, 90.0).view(SIZE);
            round_trip(&view, [310.0, 30.0, 45.0]);
        }
        let ob = CoreView::oblique(4, 2, 700, 100.0, 50.0, 2.0, SIZE);
        round_trip(&ob, [40.0, 60.0, 30.0]);
    }

    #[test]
    fn oblique_view_lands_on_todays_rows() {
        // Raster pixel (px, py) at slab z shows height (base - z rise - py) / s.
        let (s, rise, base) = (4u32, 2u32, 700i32);
        let view = CoreView::oblique(s, rise, base, 0.0, 0.0, 1.0, SIZE);
        let (z, qx, qy) = (7.0f32, 10.5f32, 300.5f32);
        let p = [qx / s as f32, (base as f32 - z * rise as f32 - qy) / s as f32, z];
        let q = view.project(p, SIZE).unwrap();
        assert!((q[0] - qx).abs() < 1e-3 && (q[1] - qy).abs() < 1e-3, "{q:?}");
    }

    #[test]
    fn orbit_wraps_yaw_and_holds_pitch_and_zoom() {
        let mut cam = CoreCamera::perspective([0.0; 3], 350.0, 30.0, 35.0, 100.0);
        cam.orbit(20.0, 200.0);
        assert!((cam.yaw_deg - 10.0).abs() < 1e-4 && cam.pitch_deg == PITCH_MAX);
        cam.orbit(-30.0, -200.0);
        assert!((cam.yaw_deg - 340.0).abs() < 1e-4 && cam.pitch_deg == PITCH_MIN);
        cam.zoom_by(1e-6);
        assert_eq!(cam.zoom, ZOOM_MIN);
    }

    #[test]
    fn a_drag_moves_the_focus_with_the_cursor() {
        // Looking straight down, a drag right by a picture's width moves the ground under
        // the cursor that far: the focus goes the other way by the picture's width in voxels.
        let mut cam = CoreCamera::orthographic([50.0, 10.0, 50.0], 90.0, 90.0, 54.0);
        cam.pan_pixels(1920.0, 0.0, SIZE);
        let moved = sub(cam.focus, [50.0, 10.0, 50.0]);
        let (_, r, _) = cam.basis();
        assert!((dot(moved, r) + 96.0).abs() < 1e-3, "{moved:?}");
    }

    #[test]
    fn wrapping_the_ring_moves_the_picture_by_whole_laps() {
        let mut cam = CoreCamera::perspective([-30.0, 40.0, 50.0], 120.0, 40.0, 35.0, 150.0);
        let old = cam.view(SIZE);
        let before = old.project([-25.0, 35.0, 52.0], SIZE).unwrap();
        let shift = cam.wrap(640);
        assert_eq!(shift, -640.0);
        assert!((0.0..640.0).contains(&cam.focus[0]));
        let after = cam.view(SIZE).project([615.0, 35.0, 52.0], SIZE).unwrap();
        assert!((before[0] - after[0]).abs() < 1e-2 && (before[1] - after[1]).abs() < 1e-2);
        // The previous view-projection carried across the wrap lands the point where it was.
        let carried = shifted_x(&old.view_proj, shift);
        let c = transform(&carried, [615.0, 35.0, 52.0], 1.0);
        let px = (c[0] / c[3] * 0.5 + 0.5) * SIZE.0 as f32;
        assert!((px - before[0]).abs() < 1e-2, "{px} vs {}", before[0]);
    }

    #[test]
    fn the_slicer_hides_whole_levels_and_keeps_one() {
        assert_eq!(visible_top(None, 128), 128);
        assert_eq!(visible_top(Some(40), 128), 41);
        assert_eq!(visible_top(Some(-5), 128), 1);
        assert_eq!(visible_top(Some(500), 128), 128);
    }
}
