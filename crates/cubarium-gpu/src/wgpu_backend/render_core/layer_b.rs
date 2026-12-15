//! Shared animal-layer rect planner (LAYER-B-RECT and VRAM-LAYER-A, 2026-10-25).
//! Originally LAYER-B-RECT: the animals' layer B (a cross-fade's second tile, `life.rs`)
//! covers only the screen rect of the figures cross-fading this frame, not the whole picture.
//!
//! - **The rect.** Each B tile's cells lie in spheres worked from its own frame record (its
//!   model sphere, widened by the pose's settle and breath, carried by each of its bones and
//!   its axes), on every lap it is drawn; each sphere's cube projects to a screen box, and the
//!   union, rounded out to whole pixels with [`PAD_PX`] of slack for the CPU's projection
//!   against the GPU's, is the rect. It is worked afresh every frame, so a figure that moves
//!   during its fade is covered wherever it is. A box behind the eye gives the whole screen.
//! - **The layer.** B is drawn with the rect's origin as a viewport offset and read by the
//!   composite at that offset; outside it no pixel had a B fragment, so the composite reads no
//!   B there (as a cleared layer reads). It is kept and reused while the rect fits; a larger
//!   rect grows it by [`GROW`] (rounded to [`ALIGN`], each axis only up), after
//!   [`QUIET_FRAMES`] frames it shrinks to fit the largest need since (a 1 x 1 placeholder
//!   with none). A wide herd can fill the width and still need only a strip of rows.
//!   Once both axes need the whole screen, the remaining projections can be skipped.
#![forbid(unsafe_code)]

use super::CoreView;
use super::camera::transform;
use crate::figures::FigureTile;

/// Pixels of slack round each projected box (the CPU's projection against the GPU's).
pub(super) const PAD_PX: f32 = 2.0;
/// The layer's allocation rounds up to this many pixels an axis.
pub(super) const ALIGN: u32 = 32;
/// A rect the layer cannot hold grows it to this much more each way (hysteresis).
pub(super) const GROW: f32 = 1.25;
/// Frames after which the layer shrinks to fit the largest need since (none: 1 x 1).
pub(super) const QUIET_FRAMES: u32 = 240;

/// What an animal layer must cover this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Need {
    /// No fragment can reach the screen.
    None,
    /// Pixels `x0..x1`, `y0..y1`.
    Rect([u32; 4]),
    /// The whole screen.
    Full,
}

impl Need {
    pub(super) fn extent(self, screen: (u32, u32)) -> Option<(u32, u32)> {
        match self {
            Self::None => None,
            Self::Full => Some(screen),
            Self::Rect([x0, y0, x1, y1]) => Some((x1 - x0, y1 - y0)),
        }
    }

    /// The least need holding both (SENSOR-RECT).
    pub(super) fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Full, _) | (_, Self::Full) => Self::Full,
            (Self::None, n) | (n, Self::None) => n,
            (Self::Rect(a), Self::Rect(b)) => Self::Rect([a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]),
        }
    }
}

/// A bit per screen tile. The mesh shader reads one word only at a visible vine.
pub(crate) struct FigureTiles {
    pub words: [u32; 4096],
    tile_size: [u32; 2],
}

impl FigureTiles {
    pub fn new((w, h): (u32, u32)) -> Self {
        Self { words: [0; 4096], tile_size: [w.div_ceil(512), h.div_ceil(256)] }
    }

    pub(super) fn add(&mut self, need: Need) {
        match need {
            Need::None => (),
            Need::Full => self.words.fill(u32::MAX),
            Need::Rect([x0, y0, x1, y1]) => {
                let [w, h] = self.tile_size;
                let (left, right) = (x0 / w, (x1 - 1) / w);
                for word in left / 32..=right / 32 {
                    let lo = left.saturating_sub(word * 32);
                    let hi = (right - word * 32).min(31);
                    let bits = (u32::MAX << lo) & (u32::MAX >> (31 - hi));
                    for row in y0 / h..=(y1 - 1) / h {
                        self.words[(16 * row + word) as usize] |= bits;
                    }
                }
            }
        }
    }
}

/// The union of screen boxes, in pixels, of a frame's B spheres.
pub(super) struct Cover {
    size: (u32, u32),
    lo: [f32; 2],
    hi: [f32; 2],
    full: bool,
    /// Only layer allocations may stop early. Tile masks need the exact projected bounds.
    layer: Option<Plan>,
}

impl Cover {
    pub(super) fn new(size: (u32, u32)) -> Self {
        Self { size, lo: [f32::INFINITY; 2], hi: [f32::NEG_INFINITY; 2], full: false, layer: None }
    }

    /// PRES-PROF: stop projecting fine models as soon as more boxes cannot affect the plan.
    pub(super) fn layer(size: (u32, u32), plan: Plan) -> Self {
        Self { layer: Some(plan), ..Self::new(size) }
    }

    fn check_full(&mut self) {
        if let Some(plan) = self.layer && let Some(wh) = self.need().extent(self.size) {
            // A full peak keeps this window at the screen size even on its last frame.
            // We still need one visible box: an empty layer must not draw or composite.
            // Otherwise slack only matters on growth or when considering a shrink.
            self.full = plan.peak == Some(self.size)
                || ((plan.alloc == self.size || !plan.fits(wh)) && grown(wh, self.size) == self.size);
        }
    }

    /// Whether more boxes can change [`Cover::need`] no more.
    pub(super) fn is_full(&self) -> bool {
        self.full
    }

    /// Cover the whole screen.
    pub(super) fn full(&mut self) {
        self.full = true;
    }

    /// Cover the sphere at world `c` (voxels) of radius `r`: its cube's corners' screen box
    /// (the cube is convex and, with every corner in front of the eye, its picture lies in
    /// the corners' hull); nothing when the cube lies wholly outside one of the view's side
    /// planes (widened by [`PAD_PX`]) or wholly behind the eye; else the whole screen when
    /// a corner is not in front of the eye.
    ///
    /// VRAM-LAYER-A: the plane test comes first because a box that holds no pixel must not
    /// stretch the union toward it: a wrap copy just past an edge, or one beside the eye,
    /// would otherwise widen the rect across the screen (or to all of it) to reach it.
    pub(super) fn sphere(&mut self, view: &CoreView, c: [f32; 3], r: f32) {
        self.box_bounds(view, c.map(|v| v - r), c.map(|v| v + r));
    }

    pub(super) fn box_bounds(&mut self, view: &CoreView, lo: [f32; 3], hi: [f32; 3]) {
        if self.full { return; }
        if !lo.into_iter().chain(hi).all(f32::is_finite) {
            self.full = true;
            return;
        }
        let corners: [[f32; 4]; 8] = std::array::from_fn(|i| {
            let p = [0, 1, 2].map(|k| if i & (1 << k) == 0 { lo[k] } else { hi[k] });
            transform(&view.view_proj, p, 1.0)
        });
        self.clip_box(corners);
    }

    pub(super) fn clip_box(&mut self, corners: [[f32; 4]; 8]) {
        if self.full { return; }
        if !corners.iter().flatten().all(|v| v.is_finite()) {
            self.full = true;
            return;
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        // Clip-space half-spaces, valid behind the eye too: x and y within the screen plus
        // the pad (in NDC), and in front of the eye (no clip z in 0..=w has w <= 0).
        let (kx, ky) = (1.0 + 2.0 * PAD_PX / w, 1.0 + 2.0 * PAD_PX / h);
        let outside = |q: &[f32; 4]| {
            u32::from(q[0] < -kx * q[3])
                | u32::from(q[0] > kx * q[3]) << 1
                | u32::from(q[1] < -ky * q[3]) << 2
                | u32::from(q[1] > ky * q[3]) << 3
                | u32::from(q[3] <= 0.0) << 4
        };
        if corners.iter().fold(0b1_1111, |all, q| all & outside(q)) != 0 {
            return;
        }
        for q in corners {
            if !(q[3] > 0.0) {
                self.full = true;
                return;
            }
            let (x, y) = ((q[0] / q[3] * 0.5 + 0.5) * w, (0.5 - q[1] / q[3] * 0.5) * h);
            if !(x.is_finite() && y.is_finite()) {
                self.full = true;
                return;
            }
            self.lo = [self.lo[0].min(x), self.lo[1].min(y)];
            self.hi = [self.hi[0].max(x), self.hi[1].max(y)];
        }
        self.check_full();
    }

    /// Project once for both the layer rectangle and the union of occupied tiles.
    pub(super) fn figure_sphere(&mut self, view: &CoreView, c: [f32; 3], r: f32, tiles: Option<&mut FigureTiles>) {
        if let Some(tiles) = tiles {
            let mut one = Self::new(self.size);
            one.sphere(view, c, r);
            tiles.add(one.need());
            if self.full { return; }
            self.full |= one.full;
            self.lo = [self.lo[0].min(one.lo[0]), self.lo[1].min(one.lo[1])];
            self.hi = [self.hi[0].max(one.hi[0]), self.hi[1].max(one.hi[1])];
            self.check_full();
        } else {
            self.sphere(view, c, r);
        }
    }

    /// The pixels the boxes cover, rounded out and clamped to the screen.
    pub(super) fn need(&self) -> Need {
        if self.full {
            return Need::Full;
        }
        if self.lo[0] > self.hi[0] {
            return Need::None;
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let x0 = (self.lo[0] - PAD_PX).floor().clamp(0.0, w) as u32;
        let y0 = (self.lo[1] - PAD_PX).floor().clamp(0.0, h) as u32;
        let x1 = (self.hi[0] + PAD_PX).ceil().clamp(0.0, w) as u32;
        let y1 = (self.hi[1] + PAD_PX).ceil().clamp(0.0, h) as u32;
        if x0 >= x1 || y0 >= y1 { Need::None } else { Need::Rect([x0, y0, x1, y1]) }
    }
}

/// An upper bound on how far the linear map `m` (rows or columns alike) stretches a vector:
/// the square root of a Gershgorin bound on `mᵀm`'s largest eigenvalue (1 for a rotation).
pub(super) fn stretch(m: [[f32; 3]; 3]) -> f32 {
    let g = |i: usize, j: usize| (0..3).map(|k| m[k][i] * m[k][j]).sum::<f32>();
    (0..3).map(|i| (0..3).map(|j| g(i, j).abs()).sum::<f32>()).fold(0.0, f32::max).sqrt()
}

/// Spheres (world centre, radius, voxels) holding every cell of tile `t` drawn with its
/// anchor at `base` (on its lap), from `bones` (the frame's): its model sphere widened by the
/// pose's settle and breath (which move a cell along y before its bone), unposed and carried
/// by each of its bones (whichever the pass draws it with), then by its axes.
pub(super) fn tile_spheres(t: &FigureTile, bones: &[[[f32; 4]; 3]], base: [f32; 3], mut each: impl FnMut([f32; 3], f32)) {
    let p = t.pose;
    let r = t.radius + (p[0].abs() + p[1].abs()).max(p[2].abs() + p[3].abs());
    let along = stretch(t.axes);
    let world = |v: [f32; 3]| [0, 1, 2].map(|k| base[k] + t.axes[0][k] * v[0] + t.axes[1][k] * v[1] + t.axes[2][k] * v[2]);
    each(world(t.centre), r * along);
    if let Some((first, n)) = t.bones {
        let (first, end) = (first as usize, (first as usize).saturating_add(n as usize).min(bones.len()));
        for row in bones.get(first..end).unwrap_or(&[]) {
            let c = t.centre;
            let moved = [0, 1, 2].map(|i| row[i][0] * c[0] + row[i][1] * c[1] + row[i][2] * c[2] + row[i][3]);
            let m = [0, 1, 2].map(|i| [row[i][0], row[i][1], row[i][2]]);
            each(world(moved), r * stretch(m) * along);
        }
    }
}

/// An animal layer's allocation over the frames: what it holds and how it grows and shrinks.
#[derive(Clone, Copy, Debug)]
pub(super) struct Plan {
    /// The layer's size, pixels.
    pub(super) alloc: (u32, u32),
    quiet: u32,
    peak: Option<(u32, u32)>,
}

/// Apply the motion allowance and allocation alignment independently on each axis.
fn grown(wh: (u32, u32), screen: (u32, u32)) -> (u32, u32) {
    let up = |v: u32, max: u32| ((v as f32 * GROW).ceil() as u32).next_multiple_of(ALIGN).clamp(1, max);
    (up(wh.0, screen.0), up(wh.1, screen.1))
}

impl Plan {
    /// A 1 x 1 placeholder.
    pub(super) fn new() -> Self {
        Self { alloc: (1, 1), quiet: 0, peak: None }
    }

    fn fits(&self, wh: (u32, u32)) -> bool {
        wh.0 <= self.alloc.0 && wh.1 <= self.alloc.1
    }

    /// This frame's `need` on a `screen`: the size to allocate the layer at, when it changes,
    /// and the screen pixel the layer's texel (0, 0) stands for. An axis the layer spans
    /// whole is drawn at offset 0, as the full-screen layer is.
    pub(super) fn step(&mut self, screen: (u32, u32), need: Need) -> (Option<(u32, u32)>, (u32, u32)) {
        let area = |(w, h): (u32, u32)| f64::from(w) * f64::from(h);
        let want = need.extent(screen);
        if let Some(wh) = want {
            self.peak = Some(self.peak.map_or(wh, |p| (p.0.max(wh.0), p.1.max(wh.1))));
        }
        let mut made = None;
        if let Some(wh) = want && !self.fits(wh) {
            let g = grown(wh, screen);
            self.alloc = (self.alloc.0.max(g.0).min(screen.0), self.alloc.1.max(g.1).min(screen.1));
            self.quiet = 0;
            self.peak = want;
            made = Some(self.alloc);
        } else {
            self.quiet += 1;
            if self.quiet >= QUIET_FRAMES {
                let fit = self.peak.map_or((1, 1), |wh| grown(wh, screen));
                if area(fit) < area(self.alloc) {
                    self.alloc = fit;
                    made = Some(fit);
                }
                self.quiet = 0;
                self.peak = None;
            }
        }
        let origin = match (need, want) {
            (Need::Rect([x0, y0, ..]), Some(_)) => (
                if self.alloc.0 >= screen.0 { 0 } else { x0 },
                if self.alloc.1 >= screen.1 { 0 } else { y0 },
            ),
            _ => (0, 0),
        };
        (made, origin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::render_core::CoreCamera;

    const SCREEN: (u32, u32) = (640, 360);

    fn covers(plan: &Plan, origin: (u32, u32), [x0, y0, x1, y1]: [u32; 4]) -> bool {
        origin.0 <= x0 && origin.1 <= y0 && origin.0 + plan.alloc.0 >= x1 && origin.1 + plan.alloc.1 >= y1
    }

    /// Translation only moves the origin; an empty quiet window eventually frees the layer.
    #[test]
    fn a_moving_herd_reuses_its_allocation_and_empty_frames_release_it_after_quiet() {
        let mut plan = Plan::new();
        let rect = [10, 10, 30, 30];
        assert!(plan.step(SCREEN, Need::Rect(rect)).0.is_some());
        let alloc = plan.alloc;
        for x in 20..40 {
            let rect = [x, 40, x + 20, 60];
            let (made, origin) = plan.step(SCREEN, Need::Rect(rect));
            assert_eq!(made, None, "translation alone must not reallocate");
            assert_eq!(plan.alloc, alloc);
            assert!(covers(&plan, origin, rect));
        }
        for _ in 0..2 * QUIET_FRAMES {
            plan.step(SCREEN, Need::None);
        }
        assert_eq!(plan.alloc, (1, 1));
    }

    /// No fade allocates nothing past the placeholder; a small rect allocates no more than
    /// the screen and holds the rect at its origin; one that fits reuses the layer.
    #[test]
    fn a_small_rect_is_held_at_its_origin_and_reused_while_it_fits() {
        let mut plan = Plan::new();
        assert_eq!(plan.step(SCREEN, Need::None), (None, (0, 0)));
        assert_eq!(plan.alloc, (1, 1));
        let r = [100, 50, 140, 90];
        let (made, origin) = plan.step(SCREEN, Need::Rect(r));
        assert!(made.is_some(), "a rect larger than the placeholder allocates");
        assert!(plan.alloc.0 < SCREEN.0 && plan.alloc.1 < SCREEN.1, "{:?}", plan.alloc);
        assert!(covers(&plan, origin, r), "{:?} at {origin:?} holds {r:?}", plan.alloc);
        let moved = [300, 200, 330, 230];
        let (made, origin) = plan.step(SCREEN, Need::Rect(moved));
        assert_eq!(made, None, "a smaller rect elsewhere reuses the layer");
        assert!(covers(&plan, origin, moved));
    }

    /// A rect that outgrows the layer grows it, never narrowing an axis it already had.
    #[test]
    fn a_larger_rect_grows_the_layer_each_axis_only_up() {
        let mut plan = Plan::new();
        plan.step(SCREEN, Need::Rect([0, 0, 120, 20]));
        let before = plan.alloc;
        let r = [10, 10, 30, 150];
        let (made, origin) = plan.step(SCREEN, Need::Rect(r));
        assert!(made.is_some());
        assert!(plan.alloc.0 >= before.0 && plan.alloc.1 > before.1, "{before:?} -> {:?}", plan.alloc);
        assert!(covers(&plan, origin, r));
    }

    /// A band a third of the screen high (or wide) keeps its short axis and moves freely.
    #[test]
    fn a_broad_strip_only_fills_one_axis() {
        for (screen, rect, moved) in [
            ((2560, 1440), [0, 400, 2560, 880], [0, 960, 2560, 1440]),
            ((1440, 2560), [400, 0, 880, 2560], [960, 0, 1440, 2560]),
        ] {
            let mut plan = Plan::new();
            let (_, origin) = plan.step(screen, Need::Rect(rect));
            assert!(covers(&plan, origin, rect));
            assert_ne!(plan.alloc, screen);
            let (made, origin) = plan.step(screen, Need::Rect(moved));
            assert_eq!(made, None);
            assert!(covers(&plan, origin, moved));
            assert_eq!(plan.step(screen, Need::Full), (Some(screen), (0, 0)));
        }
    }

    /// After a quiet period without the large need (the window it fell in, then one more) the
    /// layer shrinks to fit what was needed since, and to the placeholder when nothing was.
    #[test]
    fn after_the_quiet_frames_the_layer_shrinks_to_what_was_needed() {
        let mut plan = Plan::new();
        plan.step(SCREEN, Need::Full);
        let small = [5, 5, 25, 25];
        let mut shrank = None;
        for i in 0..=2 * QUIET_FRAMES {
            if let (Some(made), origin) = plan.step(SCREEN, Need::Rect(small)) {
                shrank = Some(made);
                assert!(covers(&plan, origin, small), "frame {i}");
            }
        }
        let s = shrank.expect("the layer shrank");
        assert!(s.0 < SCREEN.0 && s.1 < SCREEN.1 && s.0 >= 20 && s.1 >= 20, "{s:?}");
        for _ in 0..=2 * QUIET_FRAMES {
            plan.step(SCREEN, Need::None);
        }
        assert_eq!(plan.alloc, (1, 1));
    }

    /// A sphere in view covers the pixel its centre projects to; behind the eye it covers
    /// the screen; boxes wholly off screen cover nothing.
    #[test]
    fn a_sphere_covers_its_centres_pixel_and_one_behind_the_eye_the_screen() {
        let view = CoreCamera::perspective([20.0, 4.0, 10.0], 30.0, 30.0, 35.0, 30.0).view(SCREEN);
        let c = [21.0, 5.0, 11.0];
        let q = view.project(c, SCREEN).expect("in front");
        let mut cover = Cover::new(SCREEN);
        cover.sphere(&view, c, 1.0);
        let Need::Rect([x0, y0, x1, y1]) = cover.need() else { panic!("{:?}", cover.need()) };
        assert!((x0 as f32) <= q[0] && q[0] <= x1 as f32 && (y0 as f32) <= q[1] && q[1] <= y1 as f32);
        let mut cover = Cover::new(SCREEN);
        cover.sphere(&view, view.eye, 1.0);
        assert_eq!(cover.need(), Need::Full);
        let f = view.forward;
        let side = [f[2], 0.0, -f[0]];
        let n = (side[0] * side[0] + side[2] * side[2]).sqrt();
        let aside = [0, 1, 2].map(|k| view.eye[k] + 20.0 * f[k] + 200.0 * side[k] / n);
        let mut cover = Cover::new(SCREEN);
        cover.sphere(&view, aside, 1.0);
        assert_eq!(cover.need(), Need::None, "in front of the eye, far off to the side");
    }

    /// A wrap copy just past an edge adds no pixel, so it leaves the on-screen rect as it
    /// was; one that reaches onto the screen still widens it.
    #[test]
    fn a_box_wholly_off_screen_does_not_stretch_the_rect() {
        // Straight down, 20 voxels tall: screen up is +z, right is +x, 18 px a voxel.
        let focus = [50.0, 0.0, 50.0];
        let view = CoreCamera::orthographic(focus, 0.0, 90.0, 20.0).view(SCREEN);
        let alone = |extra: &[[f32; 3]]| {
            let mut cover = Cover::new(SCREEN);
            cover.sphere(&view, focus, 1.0);
            for &c in extra {
                cover.sphere(&view, c, 1.0);
            }
            cover.need()
        };
        let base = alone(&[]);
        assert!(matches!(base, Need::Rect(_)), "{base:?}");
        let above_left = [focus[0] - 15.0, 0.0, focus[2] + 12.0];
        let off_right = [focus[0] + 20.0, 0.0, focus[2] - 6.0];
        assert_eq!(alone(&[above_left, off_right]), base, "copies past the edges");
        let Need::Rect([x0, ..]) = alone(&[[focus[0] - 15.0, 0.0, focus[2] + 8.0]]) else { panic!() };
        let Need::Rect([bx0, ..]) = base else { panic!() };
        assert!(x0 < bx0, "an on-screen sphere still widens the rect");
        // A copy level with the eye but far to its side straddles the eye's plane yet
        // shows nowhere; one on the eye still takes the screen.
        let view = CoreCamera::perspective([20.0, 4.0, 10.0], 30.0, 30.0, 35.0, 30.0).view(SCREEN);
        let f = view.forward;
        let n = (f[0] * f[0] + f[2] * f[2]).sqrt();
        let beside = [view.eye[0] + 30.0 * f[2] / n, view.eye[1], view.eye[2] - 30.0 * f[0] / n];
        let mut cover = Cover::new(SCREEN);
        cover.sphere(&view, beside, 1.0);
        assert_eq!(cover.need(), Need::None, "beside the eye");
        cover.sphere(&view, view.eye, 1.0);
        assert_eq!(cover.need(), Need::Full, "on the eye");
    }

    /// PRES-PROF: early termination leaves the allocation and the origin unchanged.
    #[test]
    fn a_layer_cover_stops_only_when_both_axes_fill() {
        // Straight down, 18 px a voxel: a sphere of radius r covers about 36 r px a side.
        let focus = [50.0, 0.0, 50.0];
        let view = CoreCamera::orthographic(focus, 0.0, 90.0, 20.0).view(SCREEN);
        let plan_of = |spheres: &[([f32; 3], f32)], layer: bool| {
            let mut cover = if layer { Cover::layer(SCREEN, Plan::new()) } else { Cover::new(SCREEN) };
            for &(c, r) in spheres {
                cover.sphere(&view, c, r);
            }
            let mut plan = Plan::new();
            (cover.is_full(), plan.step(SCREEN, cover.need()), plan.alloc)
        };
        let small = [(focus, 1.0), ([focus[0] + 2.0, 0.0, focus[2]], 1.0)];
        let (full, ..) = plan_of(&small, true);
        assert!(!full);
        assert_eq!(plan_of(&small, true), plan_of(&small, false));
        // Two spheres span most of the width. A later sphere can still add rows.
        let wide = [([focus[0] - 12.0, 0.0, focus[2]], 4.0), ([focus[0] + 12.0, 0.0, focus[2]], 4.0)];
        let (full, made, alloc) = plan_of(&wide, true);
        assert!(!full && alloc.0 == SCREEN.0 && alloc.1 < SCREEN.1);
        assert_eq!((full, made, alloc), plan_of(&wide, false));
        let spread = [wide[0], wide[1], ([50.0, 0.0, 43.0], 1.5), ([50.0, 0.0, 57.0], 1.5)];
        let (full, made, alloc) = plan_of(&spread, true);
        assert!(full, "both axes fill after growth and alignment");
        let (plain_full, plain_made, plain_alloc) = plan_of(&spread, false);
        assert!(!plain_full);
        assert_eq!((made, alloc), (plain_made, plain_alloc), "the plan is the same");
        assert_eq!(alloc, SCREEN);
    }

    #[test]
    fn growth_slack_does_not_evict_an_allocation_that_still_fits() {
        let mut plan = Plan::new();
        plan.step(SCREEN, Need::Rect([0, 0, 430, 250]));
        let mut cover = Cover::layer(SCREEN, plan);
        // The middle 80% on both axes fits now, but growing it would take the screen.
        cover.clip_box(std::array::from_fn(|i| [
            if i & 1 == 0 { -0.8 } else { 0.8 },
            if i & 2 == 0 { -0.8 } else { 0.8 },
            0.0, 1.0,
        ]));
        let Need::Rect(rect) = cover.need() else { panic!("expected a reusable rectangle") };
        let (made, origin) = plan.step(SCREEN, cover.need());
        assert_eq!(made, None);
        assert!(covers(&plan, origin, rect));
    }

    #[test]
    fn a_full_peak_still_checks_visibility_and_expires_before_the_next_window() {
        let focus = [50.0, 0.0, 50.0];
        let view = CoreCamera::orthographic(focus, 0.0, 90.0, 20.0).view(SCREEN);
        let mut plan = Plan::new();
        plan.step(SCREEN, Need::Full);
        let mut empty = Cover::layer(SCREEN, plan);
        empty.sphere(&view, [100.0, 0.0, 50.0], 1.0);
        assert_eq!(empty.need(), Need::None);
        plan.step(SCREEN, empty.need());
        for i in 1..2 * QUIET_FRAMES {
            let mut cover = Cover::layer(SCREEN, plan);
            cover.sphere(&view, focus, 1.0);
            assert_eq!(cover.is_full(), i < QUIET_FRAMES, "frame {i}");
            let (_, origin) = plan.step(SCREEN, cover.need());
            if let Need::Rect(rect) = cover.need() {
                assert!(covers(&plan, origin, rect));
            }
        }
        assert_ne!(plan.alloc, SCREEN, "the last window only needed the small sphere");
    }

    #[test]
    fn a_full_layer_still_records_each_projected_tile() {
        let focus = [50.0, 0.0, 50.0];
        let view = CoreCamera::orthographic(focus, 0.0, 90.0, 20.0).view(SCREEN);
        let mut plan = Plan::new();
        plan.step(SCREEN, Need::Full);
        let mut cover = Cover::layer(SCREEN, plan);
        let mut tiles = FigureTiles::new(SCREEN);
        let mut expected = FigureTiles::new(SCREEN);
        for c in [focus, [60.0, 0.0, 50.0]] {
            cover.figure_sphere(&view, c, 1.0, Some(&mut tiles));
            assert!(cover.is_full());
            let mut one = Cover::new(SCREEN);
            one.sphere(&view, c, 1.0);
            expected.add(one.need());
        }
        assert_eq!(tiles.words, expected.words);
    }

    /// A rotation does not stretch; a scale by 2 stretches by at most 2 (and at least).
    #[test]
    fn the_stretch_bound_holds_rotations_and_scales() {
        let (s, c) = (0.6f32, 0.8f32);
        assert!((stretch([[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]) - 1.0).abs() < 1e-5);
        let k = stretch([[2.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.5]]);
        assert!((k - 2.0).abs() < 1e-5, "{k}");
    }

    /// A rigged tile's spheres hold its centre carried by each bone, widened by its pose.
    #[test]
    fn a_rigged_tiles_spheres_hold_each_bones_carried_centre() {
        let t = FigureTile {
            first: 0,
            count: 1,
            pos: [0.0; 3],
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            centre: [0.0, 1.0, 0.0],
            radius: 2.0,
            pose: [0.5, 0.25, 0.0, 0.0],
            palette: 0,
            bones: Some((1, 1)),
        };
        let shift = [[[1.0, 0.0, 0.0, 5.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]; 2];
        let mut got = Vec::new();
        tile_spheres(&t, &shift, [10.0, 0.0, 0.0], |c, r| got.push((c, r)));
        assert_eq!(got.len(), 2, "unposed and the one bone");
        assert!(got.iter().any(|&(c, r)| c == [15.0, 1.0, 0.0] && (r - 2.75).abs() < 1e-5), "{got:?}");
        assert!(got.iter().any(|&(c, _)| c == [10.0, 1.0, 0.0]), "{got:?}");
    }
}
