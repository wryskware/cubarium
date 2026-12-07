//! **CLOUDS** (Wrysk, 2026-12-06: "include them as actual volumetric objects in the world that
//! are like visible and even obstruct your view if you zoom out far enough ... in like a virtual
//! layer above the actual sim volume"): a look trial of clouds as real volumes in a slab above
//! the map, drawn by the atmosphere pass (`shaders/rcore_clouds.wgsl`, composed into the core's
//! module; `rcore_sky.wgsl`'s `atmos` calls it). Nothing in the sim changes.
//!
//! - **The field** (`clField`): how much cloud stands over each ground column, 0..1, made up
//!   in the shader from noise that loops with the torus and drifts with the painted clouds'
//!   drift, its amount from the weather's cloud cover and storm (`u.cloudK`), so the existing
//!   weather turns it; [`crate::wgpu_backend::voxel::VoxelRenderer::capture_clouds`] holds
//!   the cover and storm at a preset for captures. A later sim-fed coarse grid (thickness per
//!   coarse column) replaces `clField`'s body and nothing else.
//! - **The looks** ([`CloudLook`], Wrysk's call): `Sky` (today's painted clouds, the
//!   default), `Soft` (raymarched volumes), `Blocky` (coarse voxel cells, a DDA), `Decks`
//!   (two thin voxel sheets, the same DDA).
//! - **Where they end** (CLOUDS-R2): over the sky they go on past the land's draw distance to
//!   [`Clouds::reach`] map widths from the eye, fading out over its far half, so from the
//!   ground they carry on down to the horizon: under the curve (`cam.bend`) the slab sinks
//!   with distance and meets the land's own horizon; flat, a far deck fills the last degrees.
//!   In front of land they stop at what the ray met; behind land fading at its draw distance
//!   they are seen through the fade.
//! - **Shadows** on everything drawn, from the same field along the sun: from the smooth
//!   shapes or from the cells ([`ShadowFrom`]), softened out as the cover closes in (an
//!   overcast sky is no gloomier than today's).
//! - **The camera** ([`CloudView`]): `Under` (CLOUDS-R2, Wrysk 2026-12-06: the camera stays
//!   under the layer; [`under_zoom_max`] is the free camera's limit), `Solid`, `ClearView`
//!   (thinned in a cone round the eye's line to the focus), `Off`.
//!
//! The march's step law is mirrored here ([`soft_steps`], [`cell_steps`]) so its cost can be
//! counted per ray on the CPU ([`march_counts`]).
#![forbid(unsafe_code)]

use super::camera::CoreView;
use super::horizon::Bend;

/// How the clouds are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudLook {
    /// The painted clouds in the sky backdrop, as before CLOUDS.
    #[default]
    Sky,
    /// Smooth raymarched volumes.
    Soft,
    /// Coarse voxel cells.
    Blocky,
    /// Two thin voxel sheets.
    Decks,
}

impl CloudLook {
    fn code(self) -> f32 {
        match self {
            Self::Sky => 0.0,
            Self::Soft => 1.0,
            Self::Blocky => 2.0,
            Self::Decks => 3.0,
        }
    }
}

/// How the volumes and the camera get along.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudView {
    /// CLOUDS-R2: the camera stays under the layer (the free camera's zoom and eye stop just
    /// under its floor, [`under_zoom_max`]); the clouds are solid. An orthographic view (whose
    /// rays start far behind the picture) draws only the clouds past its focus.
    #[default]
    Under,
    /// Clouds hide what is behind them, wherever the camera is.
    Solid,
    ClearView,
    Off,
}

impl CloudView {
    fn code(self) -> f32 {
        match self {
            Self::Solid => 0.0,
            Self::ClearView => 1.0,
            Self::Off => 2.0,
            Self::Under => 3.0,
        }
    }
}

/// CLOUDS-R2: what the ground's cloud shadows are cast from, whatever the look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShadowFrom {
    /// The field's smooth shapes (soft edges): the shadow `soft` would cast.
    #[default]
    Smooth,
    /// The look's cells (`blocky`, `decks`; `soft` has none and casts the smooth shadow).
    Cells,
}

/// The clouds' settings (`[render] clouds*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clouds {
    pub look: CloudLook,
    /// The slab's floor, voxels above the map's top.
    pub base: f32,
    /// The slab's thickness, voxels.
    pub thickness: f32,
    /// The noise's largest feature, voxels.
    pub size: f32,
    /// A cell's side for the cell looks, voxels.
    pub cell: f32,
    /// How dark a shadow makes the ground at full day (0 none).
    pub shadow: f32,
    /// What the shadows are cast from.
    pub shadow_from: ShadowFrom,
    pub view: CloudView,
    /// [`CloudView::ClearView`]: the cone's radius, a share of the picture's half-height.
    pub clear_share: f32,
    /// The far deck past the clouds' reach (flat land ends only).
    pub far: bool,
    /// How far from the eye clouds are drawn over the sky, map widths (the larger side).
    pub reach: f32,
}

impl Default for Clouds {
    fn default() -> Self {
        Self::SKY
    }
}

/// Soft: at most this many samples a ray (`CL_SOFT_STEPS`).
pub const SOFT_STEPS: u32 = 48;
/// Cell looks: at most this many cells a ray (`CL_CELL_STEPS`).
pub const CELL_STEPS: u32 = 192;

impl Clouds {
    /// Today's painted clouds, with the knobs' defaults for the volumes.
    pub const SKY: Clouds = Clouds {
        look: CloudLook::Sky,
        base: 8.0,
        thickness: 48.0,
        size: 160.0,
        cell: 8.0,
        shadow: 0.5,
        shadow_from: ShadowFrom::Smooth,
        view: CloudView::Under,
        clear_share: 0.6,
        far: true,
        reach: 2.5,
    };

    /// Whether the atmosphere pass draws with the volume pipeline (any look but `Sky`: the
    /// painted clouds go, and `Off` draws no clouds at all, only their shadows if asked).
    pub fn volume(&self) -> bool {
        self.look != CloudLook::Sky
    }

    /// The slab's floor and top, world y, over a map `height` voxels tall.
    pub fn slab(&self, height: u32) -> (f32, f32) {
        let base = height as f32 + self.base.max(0.0);
        (base, base + self.thickness.max(1.0))
    }

    /// `SkyCam`'s cloud rows (`c0`, `c1`, `c2`): the slab, cell and look; the field's size, the
    /// view, the shadow, the far deck; the clear cone, the focus's view depth, the shadow's
    /// source and the reach (map widths).
    pub fn rows(&self, height: u32, focus_depth: f32) -> [f32; 12] {
        let (base, top) = self.slab(height);
        let from = match self.shadow_from {
            ShadowFrom::Smooth => 0.0,
            ShadowFrom::Cells => 1.0,
        };
        [
            base, top, self.cell.max(1.0), self.look.code(),
            self.size.max(1.0), self.view.code(), self.shadow.clamp(0.0, 1.0), f32::from(self.far),
            self.clear_share.max(0.0), focus_depth, from, self.reach.max(0.0),
        ]
    }

    /// CLOUDS-R2: the slab floor (world y) the free camera's eye stays under, when volumes are
    /// drawn and the view is [`CloudView::Under`]; `None`: no limit.
    pub fn eye_limit(&self, height: u32) -> Option<f32> {
        (self.volume() && self.view == CloudView::Under).then(|| self.slab(height).0)
    }
}

/// CLOUDS-R2: how far under the drawn slab floor the eye stays, voxels.
pub const EYE_HEADROOM: f32 = 4.0;

/// CLOUDS-R2: **the furthest zoom that keeps perspective camera `cam`'s eye under the cloud
/// layer** whose floor is world y `floor`, drawn under `bend` measured from `cam`'s focus: the
/// eye stays [`EYE_HEADROOM`] under the floor as drawn over it (the curve lowers the slab
/// with the eye's ground distance from the focus, as it lowers the land). The eye is taken at
/// the tilt the app draws it at (no lower than the low-eye floor's
/// [`PITCH_MIN`](super::camera::PITCH_MIN)), so this holds looking level or up too. An
/// orthographic camera, or a focus already under no room, gives the camera's zoom limits
/// ([`ZOOM_MAX`](super::camera::ZOOM_MAX), [`ZOOM_MIN`](super::camera::ZOOM_MIN)).
pub fn under_zoom_max(cam: &super::camera::CoreCamera, floor: f32, bend: &super::horizon::Bend) -> f32 {
    use super::camera::{PITCH_MIN, Projection, ZOOM_MAX, ZOOM_MIN};
    if !matches!(cam.projection, Projection::Perspective { .. }) || !floor.is_finite() {
        return ZOOM_MAX;
    }
    let pitch = cam.pitch_deg.max(PITCH_MIN).to_radians();
    let (rise, run) = (pitch.sin(), pitch.cos());
    let bend = bend.centred([cam.focus[0], cam.focus[2]]);
    // How far the eye at zoom `z` is under the drawn floor less the headroom (positive: clear);
    // it only falls as `z` grows.
    let room = |z: f32| floor - bend.drop(z * run) - EYE_HEADROOM - (cam.focus[1] + z * rise);
    if room(ZOOM_MIN) <= 0.0 {
        return ZOOM_MIN;
    }
    if room(ZOOM_MAX) >= 0.0 {
        return ZOOM_MAX;
    }
    let (mut lo, mut hi) = (ZOOM_MIN, ZOOM_MAX);
    for _ in 0..40 {
        let m = 0.5 * (lo + hi);
        if room(m) >= 0.0 { lo = m } else { hi = m }
    }
    lo
}

/// Where ray `o + t d` is inside the slab `[lo, hi]` (y), from `t` 0, cut at `t_end`.
pub fn slab_span(o: [f32; 3], d: [f32; 3], lo: f32, hi: f32, t_end: f32) -> Option<(f32, f32)> {
    let (t0, t1) = if d[1].abs() < 1e-6 {
        if o[1] < lo || o[1] > hi {
            return None;
        }
        (0.0, f32::INFINITY)
    } else {
        let a = (lo - o[1]) / d[1];
        let b = (hi - o[1]) / d[1];
        (a.min(b).max(0.0), a.max(b))
    };
    let t1 = t1.min(t_end);
    (t1 > t0).then_some((t0, t1))
}

/// Soft: the samples a span `len` voxels long takes in a slab `thickness` thick (`clSoft`).
pub fn soft_steps(len: f32, thickness: f32) -> u32 {
    let step = (thickness / 6.0).max(4.0);
    ((len / step).ceil() as u32).clamp(1, SOFT_STEPS)
}

/// CLOUDS-COST: the halvings that find where a ray crosses a bent level (`CL_HALVINGS`).
pub const HALVINGS: u32 = 16;

fn along(o: [f32; 3], d: [f32; 3], t: f32) -> [f32; 3] {
    [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t]
}

/// CLOUDS-COST: **the world height along drawn ray `o + t d`** under `bend` (`clRayY`): its
/// drawn height lifted by the drop. Along a line the drop is convex in `t`, so the height falls
/// (or not at all) and then only rises.
pub fn ray_height(bend: &Bend, o: [f32; 3], d: [f32; 3], t: f32) -> f32 {
    let p = along(o, d, t);
    p[1] + bend.drop_at(p)
}

/// Its slope in `t` (`clRaySlope`): never falls as `t` grows.
pub fn ray_slope(bend: &Bend, o: [f32; 3], d: [f32; 3], t: f32) -> f32 {
    let rel = [o[0] + d[0] * t - bend.at[0], o[2] + d[2] * t - bend.at[1]];
    let r = rel[0].hypot(rel[1]);
    let mut s = d[1];
    if !bend.is_flat() && r > bend.flat {
        s += 2.0 * bend.k * (1.0 - bend.flat / r) * (rel[0] * d[0] + rel[1] * d[2]);
    }
    s
}

/// The bracket round the one crossing of `level` in `[a, b]`, `a`'s side first (`clCross`).
fn cross(bend: &Bend, o: [f32; 3], d: [f32; 3], a: f32, b: f32, level: f32) -> (f32, f32) {
    let (mut lo, mut hi) = (a, b);
    let under = ray_height(bend, o, d, a) < level;
    for _ in 0..HALVINGS {
        let m = 0.5 * (lo + hi);
        if (ray_height(bend, o, d, m) < level) == under { lo = m } else { hi = m }
    }
    (lo, hi)
}

/// The bracket round the height's lowest point in `[a, b]` (`clLowest`).
fn lowest(bend: &Bend, o: [f32; 3], d: [f32; 3], a: f32, b: f32) -> (f32, f32) {
    let (mut lo, mut hi) = (a, b);
    for _ in 0..HALVINGS {
        let m = 0.5 * (lo + hi);
        if ray_slope(bend, o, d, m) < 0.0 { lo = m } else { hi = m }
    }
    (lo, hi)
}

/// CLOUDS-COST: **the part of span `s` of drawn ray `o + t d` where its world height is
/// within `[y0, y1]`** (`clBand`): from the first such point to the last, never short of
/// either and at most a bracket's width ([`HALVINGS`]) past them; `None` where it never is.
pub fn band_span(bend: &Bend, o: [f32; 3], d: [f32; 3], s: (f32, f32), y0: f32, y1: f32) -> Option<(f32, f32)> {
    let g = |t: f32| ray_height(bend, o, d, t);
    let (g0, g1) = (g(s.0), g(s.1));
    if g0 < y0 && g1 < y0 {
        return None;
    }
    if g0 > y1 && g1 > y1 {
        let m = lowest(bend, o, d, s.0, s.1);
        let floor_at = g(m.0) + ray_slope(bend, o, d, m.0).min(0.0) * (m.1 - m.0);
        if floor_at > y1 {
            return None;
        }
        let mid = 0.5 * (m.0 + m.1);
        return Some(if g(mid) <= y1 {
            (cross(bend, o, d, s.0, mid, y1).0, cross(bend, o, d, mid, s.1, y1).1)
        } else {
            m
        });
    }
    let a = if g0 > y1 {
        cross(bend, o, d, s.0, s.1, y1).0
    } else if g0 < y0 {
        cross(bend, o, d, s.0, s.1, y0).0
    } else {
        s.0
    };
    let b = if g1 > y1 {
        cross(bend, o, d, s.0, s.1, y1).1
    } else if g1 < y0 {
        cross(bend, o, d, s.0, s.1, y0).1
    } else {
        s.1
    };
    Some((a, b))
}

/// The rows of height `h` the world height passes over between `a` and `b`
/// (`clRowsCrossed`): straight, or down to its lowest and back up.
pub fn rows_crossed(bend: &Bend, o: [f32; 3], d: [f32; 3], a: f32, b: f32, h: f32) -> u32 {
    let row = |t: f32| (ray_height(bend, o, d, t) / h).floor() as i64;
    let (ra, rb) = (row(a), row(b));
    let n = if ray_slope(bend, o, d, a) < 0.0 && ray_slope(bend, o, d, b) > 0.0 {
        let m = lowest(bend, o, d, a, b);
        let rm = row(0.5 * (m.0 + m.1));
        (ra - rm).max(0) + (rb - rm).max(0)
    } else {
        (rb - ra).abs()
    };
    n as u32
}

/// Cell looks: the cells a DDA over cells `cell` (x, y, z) voxels a side visits along span
/// `[t0, t1]` of drawn ray `o + t d` under `bend` before the cap (`clCells`, with nothing in
/// the cells to stop it: the most it can take). Its rows follow the world height.
pub fn cell_steps(bend: &Bend, o: [f32; 3], d: [f32; 3], t0: f32, t1: f32, cell: [f32; 3]) -> u32 {
    let p = |t: f32, i: usize| ((o[i] + d[i] * t) / cell[i]).floor();
    // Cells crossed along each axis, plus the first.
    let crossed = (p(t1, 0) - p(t0, 0)).abs() + (p(t1, 2) - p(t0, 2)).abs();
    ((crossed as u32) + rows_crossed(bend, o, d, t0, t1, cell[1]) + 1).min(CELL_STEPS)
}

/// The march's work over every pixel of `view` at `size` (its bend included): how many pixels
/// take no step (their ray never meets the slab before the surface or the draw distance), the
/// samples and cells the rest take, and what they would take marching the whole span `clSpan`
/// gives (the slab's floor lowered by the curve's largest drop out to the reach: the march
/// before CLOUDS-COST). `surface_t` gives each pixel's ray length to what it hit
/// (`f32::INFINITY` for sky); `side` is the map's larger side, voxels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MarchCounts {
    pub pixels: u64,
    pub skipped: u64,
    pub soft_samples: u64,
    pub soft_max: u32,
    pub cells: u64,
    pub cells_max: u32,
    /// The samples and cells over the whole span.
    pub soft_spanned: u64,
    pub cells_spanned: u64,
}

pub fn march_counts(view: &CoreView, size: (u32, u32), clouds: &Clouds, height: u32, side: f32,
    surface_t: &dyn Fn(u32, u32) -> f32) -> MarchCounts {
    let bend = view.bend;
    let (lo, hi) = clouds.slab(height);
    let reach = clouds.reach.max(0.0) * side;
    let mut n = MarchCounts::default();
    let cell = clouds.cell.max(1.0);
    let rows = ((lo / cell).floor(), (hi / cell).floor());
    for py in 0..size.1 {
        for px in 0..size.0 {
            n.pixels += 1;
            let (o, d) = view.rays.at([px as f32 + 0.5, py as f32 + 0.5]);
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-12);
            let d = [d[0] / l, d[1] / l, d[2] / l];
            let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
            let reach_t = if reach > 0.0 && flat > 1e-6 { reach / flat } else { f32::INFINITY };
            // `clSpan`: the floor lowered by the curve's largest drop within the reach.
            let eye_r = (o[0] - bend.at[0]).hypot(o[2] - bend.at[1]);
            let floor = lo - bend.drop(eye_r + reach);
            let Some((t0, t1)) = slab_span(o, d, floor, hi, surface_t(px, py).min(reach_t)) else {
                n.skipped += 1;
                continue;
            };
            let t1 = t1.min(t0 + 4.0 * side);
            // Soft: the same samples, only those in the slab.
            let steps = soft_steps(t1 - t0, hi - lo);
            n.soft_spanned += u64::from(steps);
            let dt = (t1 - t0) / steps as f32;
            let j = (52.982_918_9 * (0.067_110_56 * px as f32 + 0.005_837_15 * py as f32).fract()).fract();
            let soft = band_span(&bend, o, d, (t0, t1), lo - 1.0, hi + 1.0).map_or(0, |(a, b)| {
                let i0 = (((a - t0) / dt - j).floor() as i64).max(0);
                let i1 = (((b - t0) / dt - j).ceil() as i64 + 1).min(i64::from(steps));
                (i1 - i0).max(0) as u32
            });
            n.soft_samples += u64::from(soft);
            n.soft_max = n.soft_max.max(soft);
            // Cells: the walk from the x, z cell where it reaches the rows that can hold cloud.
            n.cells_spanned += u64::from(cell_steps(&bend, o, d, t0, t1, [cell; 3]));
            let band = band_span(&bend, o, d, (t0, t1), rows.0 * cell - 1.0, (rows.1 + 1.0) * cell + 1.0);
            let cells = band.map_or(0, |(a, b)| {
                let (mut from, mut first) = (t0, 0);
                if a > t0 {
                    let pb = along(o, d, a);
                    let enter = |i: usize| {
                        let c = (pb[i] / cell).floor() + if d[i] >= 0.0 { 0.0 } else { 1.0 };
                        if d[i].abs() < 1e-9 { f32::NEG_INFINITY } else { (c * cell - o[i]) / d[i] }
                    };
                    let tj = enter(0).max(enter(2));
                    if tj > t0 {
                        first = cell_steps(&bend, o, d, t0, tj, [cell; 3]) - 1;
                        from = tj;
                    }
                }
                cell_steps(&bend, o, d, from, b.min(t1), [cell; 3]).min(CELL_STEPS.saturating_sub(first))
            });
            n.cells += u64::from(cells);
            n.cells_max = n.cells_max.max(cells);
            if soft == 0 && cells == 0 {
                n.skipped += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::render_core::camera::CoreCamera;

    #[test]
    fn a_ray_meets_the_slab_only_between_its_planes_and_before_its_end() {
        // Straight up from below: in at 100, out at 148.
        assert_eq!(slab_span([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 100.0, 148.0, f32::INFINITY), Some((100.0, 148.0)));
        // Cut by what it hits first.
        assert_eq!(slab_span([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 100.0, 148.0, 120.0), Some((100.0, 120.0)));
        assert_eq!(slab_span([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 100.0, 148.0, 90.0), None);
        // Down from below never meets it; level beside it never; level inside runs on.
        assert_eq!(slab_span([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], 100.0, 148.0, f32::INFINITY), None);
        assert_eq!(slab_span([0.0, 50.0, 0.0], [1.0, 0.0, 0.0], 100.0, 148.0, f32::INFINITY), None);
        assert_eq!(slab_span([0.0, 120.0, 0.0], [1.0, 0.0, 0.0], 100.0, 148.0, 64.0), Some((0.0, 64.0)));
        // From inside, going down: from the eye to the floor.
        assert_eq!(slab_span([0.0, 120.0, 0.0], [0.0, -1.0, 0.0], 100.0, 148.0, f32::INFINITY), Some((0.0, 20.0)));
    }

    /// CLOUDS-R2: at the zoom [`under_zoom_max`] gives, the eye is the headroom under the
    /// layer's floor as drawn over it, flat or bent, looking down or up; any further out it
    /// would be closer. Orthographic cameras are not held.
    #[test]
    fn the_zoom_stop_holds_the_eye_under_the_drawn_floor() {
        use crate::wgpu_backend::render_core::camera::{PITCH_MIN, Projection};
        use crate::wgpu_backend::render_core::horizon::Bend;
        let floor = 264.0;
        let flat = Bend::default();
        let bent = Bend { at: [0.0, 0.0], k: 1.0 / 2048.0, flat: 128.0 };
        for pitch in [26.565, 60.0, 89.0, 0.0, -10.0] {
            for bend in [flat, bent] {
                let cam = CoreCamera { pitch_deg: pitch, ..CoreCamera::perspective([256.0, 63.0, 386.0], 0.0, 30.0, 35.0, 30.0) };
                let z = under_zoom_max(&cam, floor, &bend);
                // The eye as the app draws it: no lower than the low-eye floor's tilt.
                let eye_at = |zoom: f32| {
                    let c = CoreCamera { zoom, pitch_deg: pitch.max(PITCH_MIN), ..cam };
                    let e = c.eye();
                    let drop = bend.centred([cam.focus[0], cam.focus[2]]).drop_at(e);
                    floor - drop - e[1]
                };
                assert!((eye_at(z) - EYE_HEADROOM).abs() < 0.05, "pitch {pitch}: {} under the floor at zoom {z}", eye_at(z));
                assert!(eye_at(z * 1.05) < EYE_HEADROOM, "pitch {pitch}: further out is closer");
            }
        }
        // The curve lowers the layer away from the focus: bent, the stop comes sooner.
        let cam = CoreCamera::perspective([256.0, 63.0, 386.0], 0.0, 26.565, 35.0, 30.0);
        assert!(under_zoom_max(&cam, floor, &bent) < under_zoom_max(&cam, floor, &flat));
        let ortho = CoreCamera { projection: Projection::Orthographic, ..cam };
        assert_eq!(under_zoom_max(&ortho, floor, &flat), crate::wgpu_backend::render_core::camera::ZOOM_MAX);
        // Only drawn volumes under the "under" view stop the camera.
        let under = Clouds { look: CloudLook::Blocky, ..Clouds::SKY };
        assert_eq!(under.eye_limit(256), Some(under.slab(256).0));
        assert_eq!(Clouds::SKY.eye_limit(256), None, "the painted sky stops nothing");
        assert_eq!(Clouds { view: CloudView::Solid, ..under }.eye_limit(256), None);
    }

    #[test]
    fn the_march_is_capped_and_never_skips_a_slab_it_crosses() {
        assert_eq!(soft_steps(0.5, 48.0), 1, "a sliver still takes a sample");
        assert_eq!(soft_steps(48.0, 48.0), 6, "straight through: six samples");
        assert_eq!(soft_steps(1e6, 48.0), SOFT_STEPS, "a grazing ray stops at the cap");
        // Straight down from a cell's roof through 48 voxels of 8-voxel cells: six cells.
        let flat = Bend::default();
        assert_eq!(cell_steps(&flat, [4.0, 296.0, 4.0], [0.0, -1.0, 0.0], 0.5, 47.5, [8.0; 3]), 6);
        assert_eq!(cell_steps(&flat, [0.0, 300.0, 0.0], [1.0, 0.0, 0.0], 0.0, 1e6, [8.0; 3]), CELL_STEPS);
        // Bent, a level ray's world height climbs: rows are crossed as it rises (k 1/2048, no
        // flat: 512 voxels out it is 128 higher, sixteen 8-voxel rows).
        let bent = Bend { at: [0.0, 0.0], k: 1.0 / 2048.0, flat: 0.0 };
        assert_eq!(rows_crossed(&bent, [0.0, 4.0, 0.0], [1.0, 0.0, 0.0], 0.0, 512.0, 8.0), 16);
        // Falling then climbing back: rows down to the lowest and up again. From y 100 at
        // slope -1/4 the height 100 - t/4 + t^2/2048 is lowest at t 256 (68), back at 100 at
        // t 512: rows 12 down to 8 and back up to 12.
        assert_eq!(rows_crossed(&bent, [0.0, 100.0, 0.0], unit([4.0, -1.0, 0.0]), 0.0, 512.0 * 17f32.sqrt() / 4.0, 8.0), 8);
    }

    fn unit(v: [f32; 3]) -> [f32; 3] {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    }

    /// CLOUDS-COST: the part of a ray within a band of world height, against a fine walk of the
    /// height (every 1/16 voxel): it holds every point the walk finds in the band, ends within
    /// a quarter voxel of the first and last of them, and is `None` only when there are none.
    /// Flat, bent (the curve-haze bend of a 512 map: k 1/2048, flat 128) and bent with the
    /// focus off the ray's foot; eyes under, in and over the band, looking down, level and up.
    #[test]
    fn a_ray_meets_the_bent_band_exactly_where_its_world_height_is_in_it() {
        let (y0, y1) = (264.0, 312.0);
        let bends = [
            Bend::default(),
            Bend { at: [0.0, 0.0], k: 1.0 / 2048.0, flat: 128.0 },
            Bend { at: [300.0, -200.0], k: 1.0 / 2048.0, flat: 128.0 },
        ];
        let eyes = [[20.0, 240.0, 10.0], [20.0, 290.0, 10.0], [20.0, 330.0, 10.0], [20.0, 75.0, 10.0]];
        let dirs = [[1.0, -0.4, 0.2], [1.0, -0.05, 0.3], [1.0, 0.0, 0.0], [1.0, 0.03, -0.2], [0.2, 1.0, 0.1], [-1.0, -0.12, 0.5],
            [0.0, -1.0, 0.0], [1.0, -0.6, 0.0]];
        let mut met = 0;
        for bend in &bends {
            for &o in &eyes {
                for &d in &dirs {
                    let d = unit(d);
                    let s = (0.0, 1600.0);
                    let (mut first, mut last) = (None, None);
                    let steps = 16 * 1600;
                    for i in 0..=steps {
                        let t = s.1 * i as f32 / steps as f32;
                        let g = ray_height(bend, o, d, t);
                        if (y0..=y1).contains(&g) {
                            first.get_or_insert(t);
                            last = Some(t);
                        }
                    }
                    let got = band_span(bend, o, d, s, y0, y1);
                    match (first, last, got) {
                        (Some(f), Some(l), Some((a, b))) => {
                            met += 1;
                            assert!(a <= f && f - a < 0.25, "{bend:?} {o:?} {d:?}: starts at {a}, the walk's first is {f}");
                            assert!(b >= l && b - l < 0.25, "{bend:?} {o:?} {d:?}: ends at {b}, the walk's last is {l}");
                        }
                        (None, None, None) => {}
                        (None, None, Some((a, b))) => assert!(b - a < 0.25, "{bend:?} {o:?} {d:?}: only a graze may be kept: {a}..{b}"),
                        other => panic!("{bend:?} {o:?} {d:?}: {other:?}"),
                    }
                }
            }
        }
        assert!(met > 20, "most of these rays meet the band: {met}");
        // Hand-worked: flat, straight up from 0 into 100..148, cut at 120.
        let (a, b) = band_span(&Bend::default(), [0.0; 3], [0.0, 1.0, 0.0], (0.0, 120.0), 100.0, 148.0).unwrap();
        assert!((a - 100.0).abs() < 0.01 && b == 120.0, "{a}..{b}");
        // The crossing is where the horizon's own solve puts the bent level.
        let bend = bends[1];
        let (o, d) = ([20.0, 240.0, 10.0], unit([1.0, 0.0, 0.0]));
        let t = bend.ray_meets_level(o, d, y0, 0.0, 1600.0).expect("a level ray climbs into the band");
        let (a, _) = band_span(&bend, o, d, (0.0, 1600.0), y0, y1).unwrap();
        assert!(a <= t && t - a < 0.25, "{a} against {t}");
    }

    /// The march's work at three World 5 cameras (512 x 256 x 512, the clouds' reach) under the
    /// curve-haze horizon's bend: the opening view looks down below the slab, so no pixel takes
    /// a step (before CLOUDS-COST every one walked from the eye to the ground: the span's floor
    /// is lowered by the curve's largest drop out to the reach, below the eye); a level look
    /// runs through it toward the horizon; zoomed out to the app's stop under the layer it
    /// looks down at land under it, and zoomed further it looks down through it. The counts are
    /// printed for the return; the checks are the mechanism's.
    #[test]
    fn counts_at_the_world_5_cameras() {
        use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
        let size = (320u32, 180u32);
        let start = CoreCamera::perspective([256.0, 63.0, 386.0], 0.0, 26.565, 35.0, 27.84);
        let horizon = Horizon { end: LandEnd::CurveHaze, ..Horizon::TODAY };
        for look in [CloudLook::Soft, CloudLook::Blocky] {
            let clouds = Clouds { look, ..Clouds::SKY };
            // The furthest zoom the app allows under the layer (the measured far view).
            let under = under_zoom_max(&start, clouds.slab(256).0, &horizon.bend(512.0, [0.0; 2]));
            for (name, cam) in [
                ("opening", start),
                ("level", CoreCamera { pitch_deg: -10.0, ..start }),
                ("far under", CoreCamera { zoom: under, ..start }),
                ("far over", CoreCamera { zoom: 600.0, ..start }),
            ] {
                let mut view = cam.view(size);
                view.bend = horizon.bend(512.0, [cam.focus[0], cam.focus[2]]);
                assert!(!view.bend.is_flat());
                // The ground: the level at the focus's height as the bend draws it, met by rays
                // that fall (the eye looking up from below it sees sky).
                let (rays, bend, y) = (view.rays, view.bend, cam.focus[1]);
                let ground = move |px: u32, py: u32| {
                    let (o, d) = rays.at([px as f32 + 0.5, py as f32 + 0.5]);
                    let d = unit(d);
                    let hit = if d[1] < -1e-6 { bend.ray_meets_level(o, d, y, 0.0, 4096.0) } else { None };
                    hit.unwrap_or(f32::INFINITY)
                };
                let n = march_counts(&view, size, &clouds, 256, 512.0, &ground);
                let marched = (n.pixels - n.skipped).max(1);
                eprintln!(
                    "{look:?} {name}: {} of {} pixels take no step; the rest take {:.1} soft samples (max {}) or {:.1} cells (max {}); \
                     over the whole span {:.1} samples and {:.1} cells a pixel",
                    n.skipped, n.pixels, n.soft_samples as f64 / marched as f64, n.soft_max,
                    n.cells as f64 / marched as f64, n.cells_max,
                    n.soft_spanned as f64 / n.pixels as f64, n.cells_spanned as f64 / n.pixels as f64
                );
                assert!(n.soft_max <= SOFT_STEPS && n.cells_max <= CELL_STEPS);
                assert!(n.soft_samples <= n.soft_spanned && n.cells <= n.cells_spanned, "{name}: the bounds only cut");
                if name == "opening" {
                    assert_eq!(n.skipped, n.pixels, "the opening view is under the layer looking down: nothing marched");
                    assert_eq!((n.soft_samples, n.cells), (0, 0));
                    assert!(n.cells_spanned > 0, "the whole span is walked through empty air");
                } else {
                    assert!(n.skipped < n.pixels, "{name}: some rays cross the slab");
                }
            }
        }
    }
}
