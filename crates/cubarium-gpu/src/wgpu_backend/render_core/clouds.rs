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

/// Cell looks: the cells a DDA over cells `cell` (x, y, z) voxels a side visits along span
/// `[t0, t1]` of ray `o + t d` before the cap (`clCells`, with nothing in the cells to stop it:
/// the most it can take).
pub fn cell_steps(o: [f32; 3], d: [f32; 3], t0: f32, t1: f32, cell: [f32; 3]) -> u32 {
    let p = |t: f32, i: usize| ((o[i] + d[i] * t) / cell[i]).floor();
    // Cells crossed along each axis, plus the first.
    let crossed: f32 = (0..3).map(|i| (p(t1, i) - p(t0, i)).abs()).sum();
    ((crossed as u32) + 1).min(CELL_STEPS)
}

/// The march's work over every pixel of `view` at `size`: how many pixels skip it (their ray
/// never meets the slab before the surface or the draw distance), and the samples the rest
/// take. `surface_t` gives each pixel's ray length to what it hit (`f32::INFINITY` for sky);
/// `reach` is the draw distance (ground distance from the eye, 0 none).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MarchCounts {
    pub pixels: u64,
    pub skipped: u64,
    pub soft_samples: u64,
    pub soft_max: u32,
    pub cells: u64,
    pub cells_max: u32,
}

pub fn march_counts(view: &CoreView, size: (u32, u32), clouds: &Clouds, height: u32, reach: f32,
    surface_t: &dyn Fn(u32, u32) -> f32) -> MarchCounts {
    let (lo, hi) = clouds.slab(height);
    let mut n = MarchCounts::default();
    let cell = clouds.cell.max(1.0);
    for py in 0..size.1 {
        for px in 0..size.0 {
            n.pixels += 1;
            let (o, d) = view.rays.at([px as f32 + 0.5, py as f32 + 0.5]);
            let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-12);
            let d = [d[0] / l, d[1] / l, d[2] / l];
            let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
            let reach_t = if reach > 0.0 && flat > 1e-6 { reach / flat } else { f32::INFINITY };
            let Some((t0, t1)) = slab_span(o, d, lo, hi, surface_t(px, py).min(reach_t)) else {
                n.skipped += 1;
                continue;
            };
            let s = soft_steps(t1 - t0, hi - lo);
            n.soft_samples += u64::from(s);
            n.soft_max = n.soft_max.max(s);
            let c = cell_steps(o, d, t0, t1, [cell; 3]);
            n.cells += u64::from(c);
            n.cells_max = n.cells_max.max(c);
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
        assert_eq!(cell_steps([4.0, 296.0, 4.0], [0.0, -1.0, 0.0], 0.5, 47.5, [8.0; 3]), 6);
        assert_eq!(cell_steps([0.0, 300.0, 0.0], [1.0, 0.0, 0.0], 0.0, 1e6, [8.0; 3]), CELL_STEPS);
    }

    /// The march's work at three World 5 cameras (512 x 256 x 512, the clouds' reach): the
    /// opening view looks down below the slab (every pixel skips it), a level look runs
    /// through it toward the horizon, and the view zoomed far out looks down through it. The
    /// counts are printed for the return; the checks are the mechanism's: a pixel that skips
    /// takes nothing, and no ray takes more than the caps.
    #[test]
    fn counts_at_the_world_5_cameras() {
        let size = (320u32, 180u32);
        let clouds = Clouds { look: CloudLook::Soft, ..Clouds::SKY };
        let ground = |cam: &CoreCamera| {
            // The ground as a plane at the focus's height: a ray's length to it.
            let view = cam.view(size);
            let y = cam.focus[1];
            move |px: u32, py: u32| {
                let (o, d) = view.rays.at([px as f32 + 0.5, py as f32 + 0.5]);
                let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if d[1] < -1e-6 { (y - o[1]) / (d[1] / l) } else { f32::INFINITY }
            }
        };
        let start = CoreCamera::perspective([256.0, 63.0, 386.0], 0.0, 26.565, 35.0, 27.84);
        for (name, cam) in [
            ("opening", start),
            ("level", CoreCamera { pitch_deg: -10.0, ..start }),
            ("far", CoreCamera { zoom: 600.0, ..start }),
        ] {
            let n = march_counts(&cam.view(size), size, &clouds, 256, clouds.reach * 512.0, &ground(&cam));
            let marched = (n.pixels - n.skipped).max(1);
            eprintln!(
                "{name}: {} of {} pixels skip the march; the rest take {:.1} soft samples (max {}) or {:.1} cells (max {})",
                n.skipped, n.pixels, n.soft_samples as f64 / marched as f64, n.soft_max,
                n.cells as f64 / marched as f64, n.cells_max
            );
            assert!(n.soft_max <= SOFT_STEPS && n.cells_max <= CELL_STEPS);
            if name == "opening" {
                assert_eq!(n.skipped, n.pixels, "the opening view sees no sky: nothing marched");
            } else {
                assert!(n.skipped < n.pixels, "{name}: some rays cross the slab");
            }
        }
    }
}
