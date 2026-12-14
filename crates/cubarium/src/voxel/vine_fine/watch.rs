//! VINE-PICK: **how far the camera may move before a box's place in the picture can change**,
//! so the vine pick tests again only the boxes whose turn has come.
//!
//! Between two poses a fixed point's displacement in the camera's frame is bounded by
//! rotating about the original eye, then translating to the new eye. Thus total travel
//! plus total turn (radians) times the initial reach bounds every move since a test,
//! even when the camera moves further away. The frustum planes are fixed in this frame.
//! The same bound holds for a corner's distance from a plane and, scaled by the w row's
//! length, for its view depth. Ground haze follows the eye alone. A test whose margin is
//! `m` voxels therefore holds until that bound has added up to `m`. Boxes wait in buckets by
//! their distance from the eye (a power of two), each bucket with its own odometer of the bound
//! for that distance. Keep each bucket together and check it once its first box is due. A
//! changed projection, picture size, level aim, cutaway, bend law or haze makes the caller
//! test everything again ([`Pose::same_projection`]).
use cubarium_gpu::{
    fine::LodLook,
    wgpu_backend::{
        mesh_core::{haze_margin, haze_reach, in_view, in_view_of},
        render_core::{CoreView, camera::NEAR, horizon::Bend},
    },
};

/// What every margin gives up for rounding (voxels, and per voxel of distance from the eye):
/// the tests themselves run in `f32`, and the projection may wobble within [`SAME`].
const SAFE: f64 = 0.05;
const SAFE_PER_VOXEL: f64 = 1e-4;
/// How far the projection's planes, seen from the camera, may drift from those of the last
/// whole test and still count as the same: normals (unitless), offsets (voxels), and the
/// pixel scale (relative). Within these the margins above cover the drift.
const SAME: (f64, f64, f64) = (2e-5, 0.02, 1e-5);
/// The far plane's own: `z <= w` is the difference of two nearly equal `f32` rows, so it
/// wobbles from one frame's matrix to the next (a fraction of a voxel at a reach past a
/// thousand) though the camera only moved. Its normal (unitless) and its offset (voxels, and
/// per voxel of the offset); its margins give up twice that ([`Pose::view_margin`]).
const SAME_FAR: (f64, f64, f64) = (2e-3, 0.5, 2e-3);
/// The least view depth (clip w) at which a brick's centre keeps a level margin: below it the
/// level is tested again at every move. `px_per_voxel` gives a point at a view depth of 1e-6 or
/// less no pixels (its level then the plain one, whatever it was), so every level's margin also
/// ends before the centre's depth can fall to this, well above that cutoff and its rounding.
const NEAR_W: f64 = 1e-3;
/// The far plane's index among [`Pose::planes`].
const FAR: usize = 5;
/// Buckets a half power of two of distance apart, up to 2^24 voxels.
const BUCKETS: usize = 48;

type D3 = [f64; 3];

fn dot(a: D3, b: D3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: D3) -> f64 {
    dot(a, a).sqrt()
}
fn d3(a: [f32; 3]) -> D3 {
    a.map(f64::from)
}

/// The camera as the pick's bounds see it: the eye, an orthonormal frame turning with it, the
/// frustum planes (normalised, inside where `n . p + d >= 0`), the clip w row, and what of the
/// projection must stay for a move to count as rigid.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pose {
    eye: D3,
    bend: Bend,
    frame: [D3; 3],
    planes: [[f64; 4]; 6],
    /// Upper bound on the sum of absolute terms of any clip coordinate at
    /// distance r: clip_base + clip_scale * r. The errors convert that bound
    /// to voxels for the first five planes and the far plane respectively.
    clip_base: f64,
    clip_scale: f64,
    clip_error: [f64; 2],
    w_row: [f64; 4],
    w_len: f64,
    /// The planes and the w row in the camera's frame (`n . axes`, the eye's signed distance),
    /// and the pixel scale (a voxel's pixels times its view depth).
    local: [[f64; 4]; 7],
    px_scale: f64,
}

impl Pose {
    /// The pose of `view` drawn at `size`; `None` when it has no usable frame (the caller then
    /// tests everything every frame).
    pub(super) fn of(view: &CoreView, size: (u32, u32)) -> Option<Pose> {
        let m = &view.view_proj;
        let row = |r: usize| [f64::from(m[0][r]), f64::from(m[1][r]), f64::from(m[2][r]), f64::from(m[3][r])];
        let rows = [row(0), row(1), row(2), row(3)];
        let xyz = |r: [f64; 4]| [r[0], r[1], r[2]];
        let comb = |a: [f64; 4], b: [f64; 4], k: f64| [a[0] + k * b[0], a[1] + k * b[1], a[2] + k * b[2], a[3] + k * b[3]];
        // `in_view`'s six tests: x >= -w, x <= w, y >= -w, y <= w, z >= 0, z <= w.
        let raw = [
            comb(rows[3], rows[0], 1.0),
            comb(rows[3], rows[0], -1.0),
            comb(rows[3], rows[1], 1.0),
            comb(rows[3], rows[1], -1.0),
            rows[2],
            comb(rows[3], rows[2], -1.0),
        ];
        let mut planes = [[0.0; 4]; 6];
        let lengths = raw.map(|r| len(xyz(r)));
        for (i, l) in lengths.into_iter().enumerate() {
            if !(l > 1e-12) || !l.is_finite() {
                return None;
            }
            planes[i] = raw[i].map(|v| v / l);
        }
        let w_row = rows[3];
        let w_len = len(xyz(w_row));
        let forward = if w_len > 1e-9 { xyz(w_row).map(|v| v / w_len) } else {
            let f = d3(view.forward);
            let l = len(f);
            if !(l > 1e-9) { return None; }
            f.map(|v| v / l)
        };
        let r0 = xyz(rows[0]);
        let k = dot(r0, forward);
        let right = [r0[0] - k * forward[0], r0[1] - k * forward[1], r0[2] - k * forward[2]];
        let rl = len(right);
        if !(rl > 1e-9) {
            return None;
        }
        let right = right.map(|v| v / rl);
        let up = [
            forward[1] * right[2] - forward[2] * right[1],
            forward[2] * right[0] - forward[0] * right[2],
            forward[0] * right[1] - forward[1] * right[0],
        ];
        let eye = d3(view.eye);
        // |row.xyz| (|eye| + reach) + |row.w| bounds even the absolute
        // products before cancellation. Each term passes through at most
        // one f32 multiply and three adds in camera::transform. Allow eight
        // epsilons for the two rows together and f64 plane arithmetic.
        // Keep the tiny w-z normal separate or it dominates every test.
        let clip_scale = rows.iter().map(|r| len(xyz(*r))).fold(0.0, f64::max);
        let offset = rows.iter().map(|r| r[3].abs()).fold(0.0, f64::max);
        let clip_base = (clip_scale * len(eye) + offset).max(1.0);
        let shortest = lengths[..FAR].iter().copied().fold(f64::INFINITY, f64::min);
        let clip_error = [shortest, lengths[FAR]].map(|l| 8.0 * f64::from(f32::EPSILON) / l);
        let frame = [right, up, forward];
        let mut local = [[0.0; 4]; 7];
        for (l, p) in local.iter_mut().zip(planes.iter().chain(std::iter::once(&w_row))) {
            let n = xyz(*p);
            *l = [dot(n, right), dot(n, up), dot(n, forward), dot(n, eye) + p[3]];
        }
        // A voxel's pixels times its view depth as `px_per_voxel` measures them: its side step
        // (level, square to the forward axis) moves clip x and y by the rows' dot products and
        // leaves w as it is, so the pixels are the same for every point at one depth. Worked
        // out here in f64 (`px_per_voxel` differences two nearby f32 points). Not a number when
        // the side step is not square to the w row (the depth would change along it).
        let f = d3(view.forward);
        let side = [-f[2], 0.0, f[0]];
        let sl = len(side);
        let px_scale = if sl > 1e-9 {
            let side = side.map(|v| v / sl);
            let (sx, sy) = (dot(xyz(rows[0]), side), dot(xyz(rows[1]), side));
            let skew = dot(xyz(w_row), side).abs();
            let scale = 0.5 * ((sx * f64::from(size.0)).powi(2) + (sy * f64::from(size.1)).powi(2)).sqrt();
            if skew <= 1e-6 * w_len.max(1e-9) { scale } else { f64::NAN }
        } else {
            f64::NAN
        };
        Some(Pose { eye, bend: view.bend, frame, planes, clip_base, clip_scale, clip_error, w_row, w_len, local, px_scale })
    }

    /// Whether `self` has the projection of `of` (the same planes and pixel scale seen from
    /// the camera, within [`SAME`]): then the move between them is rigid.
    pub(super) fn same_projection(&self, of: &Pose) -> bool {
        if self.bend.k != of.bend.k || self.bend.flat != of.bend.flat {
            return false;
        }
        let (normals, offsets, scale) = SAME;
        let (far_normals, far_offsets, far_per) = SAME_FAR;
        self.local.iter().zip(&of.local).enumerate().all(|(j, (a, b))| {
            let (n, o) = if j == FAR { (far_normals, far_offsets + far_per * b[3].abs()) } else { (normals, offsets) };
            (0..3).all(|i| (a[i] - b[i]).abs() <= n) && (a[3] - b[3]).abs() <= o
        }) && (self.px_scale - of.px_scale).abs() <= scale * of.px_scale.abs().max(1e-12)
    }

    /// Travel bounds both the eye and the focus the curved horizon follows.
    pub(super) fn step(&self, from: &Pose) -> (f64, f64) {
        let e = [self.eye[0] - from.eye[0], self.eye[1] - from.eye[1], self.eye[2] - from.eye[2]];
        // |R - I| (Frobenius) = 2 sqrt 2 sin(turn / 2), and R - I = (B' - B) B^T.
        let mut f2 = 0.0;
        for (a, b) in self.frame.iter().zip(&from.frame) {
            for i in 0..3 {
                f2 += (a[i] - b[i]).powi(2);
            }
        }
        let s = (f2.sqrt() / (2.0 * std::f64::consts::SQRT_2)).min(1.0);
        let mut travel = len(e);
        if !self.bend.is_flat() {
            let [x, z] = self.bend.at.map(f64::from);
            let [u, v] = from.bend.at.map(f64::from);
            travel = travel.max((x - u).hypot(z - v));
        }
        (travel, 2.0 * s.asin())
    }

    /// The farthest corner of `lo .. hi` from the eye.
    pub(super) fn reach(&self, lo: [f32; 3], hi: [f32; 3]) -> f64 {
        let far = |a: usize| (f64::from(lo[a]) - self.eye[a]).abs().max((f64::from(hi[a]) - self.eye[a]).abs());
        (far(0).powi(2) + far(1).powi(2) + far(2).powi(2)).sqrt()
    }

    /// The frustum test and its margin for `lo .. hi`: in view, how far the nearest plane would have
    /// to come before every corner is outside it; out of view, how far the planes that leave
    /// every corner outside must move before each has a corner inside.
    fn view_margin(&self, lo: [f32; 3], hi: [f32; 3], reach: f64, corners: impl FnOnce() -> bool) -> (bool, f64) {
        // A plane's maximum over the box is at its support corner. Keep the
        // same dot product there, including the order of the additions.
        let (lo, hi) = (d3(lo), d3(hi));
        let most = self.planes.map(|p| {
            let c = |i: usize| if p[i] < 0.0 { lo[i] } else { hi[i] };
            p[0] * c(0) + p[1] * c(1) + p[2] * c(2) + p[3]
        });
        let nearest = most[..FAR].iter().copied().fold(f64::INFINITY, f64::min);
        let far = most[FAR];
        // A positive maximum proves at least one corner inside that plane,
        // a negative one excludes all eight. Defer to in_view wherever f32
        // rounding could reverse either sign, including possible overflow.
        let bound = self.clip_base + self.clip_scale * reach;
        let [error, far_error] = self.clip_error.map(|e| e * bound);
        let seen = if bound < 0.5 * f64::from(f32::MAX) && nearest.abs() > error && far.abs() > far_error {
            nearest > 0.0 && far > 0.0
        } else {
            corners()
        };
        let (far_normals, far_offsets, far_per) = SAME_FAR;
        let far_slop = 2.0 * (far_normals * reach + far_offsets + far_per * self.local[FAR][3].abs());
        let margin = if seen { nearest.min(far - far_slop) } else { (-nearest).max(-far - far_slop) };
        (seen, margin.max(0.0))
    }

    /// The level test's margin, voxels, for a brick centred at `centre` whose ideal level is
    /// `ideal` and whose drawn level is `level` (not fading): how far the camera may move
    /// before the ideal can leave the band in which `level` stays ([`LodState::update`]: more
    /// than half a level and the hysteresis away). The ideal follows log2 of the view depth, and
    /// jumps to the plain level once the depth reaches `px_per_voxel`'s cutoff: the margin ends
    /// before the depth can fall to [`NEAR_W`], at every level (level 0 has no band below).
    pub(super) fn level_margin(&self, centre: [f32; 3], ideal: f32, level: u8, levels: u8, look: &LodLook) -> f64 {
        if self.w_len <= 1e-9 {
            return f64::INFINITY;
        }
        let w = dot([self.w_row[0], self.w_row[1], self.w_row[2]], d3(centre)) + self.w_row[3];
        band_margin(w, NEAR_W, ideal, level, levels, look) / self.w_len
    }

    /// VINE-GUARD: **the most pixels a voxel any camera within `travel` of this eye could give
    /// the point `centre`**, for a brick a guarded pick sees only through its guard (beside or
    /// behind this camera, where its own projection gives it none): this projection's pixel
    /// scale at the point's distance from the eye less `travel`, floored at the near plane
    /// (a view depth is at most the distance, and the distance from a moved eye at least this
    /// one's less the move). With that distance (voxels) for [`Self::guard_level_margin`].
    /// `None` without a perspective depth (a parallel view's pixels do not follow it).
    pub(super) fn guard_pixels(&self, centre: [f32; 3], travel: f64) -> Option<(f32, f64)> {
        if self.w_len <= 1e-9 || !self.px_scale.is_finite() {
            return None;
        }
        let c = d3(centre);
        let distance = len([c[0] - self.eye[0], c[1] - self.eye[1], c[2] - self.eye[2]]) - travel.max(0.0);
        let near = f64::from(NEAR);
        let depth = distance.max(near);
        Some(((self.px_scale / (self.w_len * depth)) as f32, distance))
    }

    /// VINE-GUARD: [`Self::level_margin`] for a level chosen by [`Self::guard_pixels`]: the
    /// distance from the eye moves by at most the eye's travel (a turn leaves it), and the
    /// ideal follows its log2 down to the near plane, where it stops.
    pub(super) fn guard_level_margin(distance: f64, ideal: f32, level: u8, levels: u8, look: &LodLook) -> f64 {
        band_margin(distance, f64::from(NEAR), ideal, level, levels, look)
    }
}

/// The level test's margin in units of the depth `w` the ideal follows by log2 (a level a
/// power of two of depth): how far `w` may move before the ideal leaves `level`'s band; never
/// down to `floor`, where the pixels stop following the depth.
fn band_margin(w: f64, floor: f64, ideal: f32, level: u8, levels: u8, look: &LodLook) -> f64 {
    let ideal = f64::from(ideal);
    if !(w > floor) || !ideal.is_finite() {
        return 0.0;
    }
    let band = 0.5 + f64::from(look.hysteresis.max(0.0)) - 0.01;
    let last = f64::from(levels.max(1) - 1);
    let level = f64::from(level);
    let below = if level <= 0.0 { f64::INFINITY } else { ideal - (level - band) };
    let above = if level >= last { f64::INFINITY } else { (level + band) - ideal };
    if below <= 0.0 || above <= 0.0 {
        return 0.0;
    }
    // w' = w 2^(ideal' - ideal): down to w 2^-below, up to w 2^above; and never down to
    // the floor, where the pixels (and so the ideal) stop following the depth.
    let band_shrink = if below.is_finite() { w * (1.0 - (-below).exp2()) } else { f64::INFINITY };
    let shrink = band_shrink.min(w - floor);
    let grow = if above.is_finite() { w * (above.exp2() - 1.0) } else { f64::INFINITY };
    shrink.min(grow)
}

/// A box's tests (below the cutaway `top` when given, in the frustum, within the haze) as the
/// pick runs them, with how far the camera may move before the answer can change and the
/// box's farthest corner from the eye.
#[derive(Clone, Copy, Debug)]
pub(super) struct Judged {
    pub visible: bool,
    pub margin: f64,
    pub reach: f64,
}

/// Without a pose (no usable camera frame) the margin is zero: tested again every frame.
pub(super) fn judge(view: &CoreView, pose: Option<&Pose>, lo: [f32; 3], hi: [f32; 3], top: Option<i32>) -> Judged {
    if top.is_some_and(|t| lo[1] >= t as f32) {
        return Judged { visible: false, margin: f64::INFINITY, reach: 0.0 };
    }
    let Some(pose) = pose else {
        let visible = in_view_of(view, lo, hi) && haze_reach(view, lo, hi);
        return Judged { visible, margin: 0.0, reach: 0.0 };
    };
    let (blo, distance) = view.bent_lower_corner(lo, hi);
    let reach = pose.reach(blo, hi);
    let (framed, mut frustum) = pose.view_margin(blo, hi, reach, || in_view(&view.view_proj, blo, hi));
    if !view.bend.is_flat() {
        // A focus shift of d moves the bottom of the box by at most
        // k d (2 e + d), e its initial excess beyond the flat area. Since
        // d <= the motion bound <= margin, price even the quadratic term.
        let e = f64::from((distance - view.bend.flat).max(0.0));
        frustum /= 1.0 + f64::from(view.bend.k) * (2.0 * e + frustum);
    }
    let (clear, haze) = haze_margin(view, lo, hi);
    // Every failing test must turn before the box can show.
    let margin = match (framed, clear) {
        (true, true) => frustum.min(haze),
        (false, true) => frustum,
        (true, false) => haze,
        (false, false) => frustum.max(haze),
    };
    Judged { visible: framed && clear, margin, reach }
}

/// What a margin keeps once rounding is allowed for, voxels.
pub(super) fn usable(margin: f64, reach: f64) -> f64 {
    (margin - SAFE - SAFE_PER_VOXEL * reach).max(0.0)
}

struct Bucket {
    odometer: f64,
    first: f64,
    waiting: Vec<(f64, u32, u32)>,
}

impl Default for Bucket {
    fn default() -> Self {
        Self { odometer: 0.0, first: f64::INFINITY, waiting: Vec::new() }
    }
}

/// Boxes waiting for their turn to be tested again: each `(id, ticket)` in the bucket of its
/// distance from the eye, due once that bucket's odometer has passed its margin.
#[derive(Default)]
pub(super) struct Schedule {
    buckets: Vec<Bucket>,
    held: usize,
}

impl Schedule {
    fn bucket(reach: f64) -> usize {
        ((2.0 * reach.max(1.0).log2()).ceil() as usize).min(BUCKETS - 1)
    }

    /// Box `(id, ticket)` at `reach` from the eye, due after `margin` voxels of movement (no
    /// turn comes for an infinite margin: no rigid move changes its answer).
    pub(super) fn put(&mut self, id: u32, ticket: u32, reach: f64, margin: f64) {
        if margin.is_infinite() {
            return;
        }
        if self.buckets.is_empty() {
            self.buckets.resize_with(BUCKETS, Default::default);
        }
        let b = &mut self.buckets[Self::bucket(reach)];
        let at = b.odometer + margin;
        b.first = b.first.min(at);
        b.waiting.push((at, id, ticket));
        self.held += 1;
    }

    /// The turn acts on each box's reach when it was tested, bounded by its bucket.
    pub(super) fn advance(&mut self, travel: f64, turn: f64) {
        if travel == 0.0 && turn == 0.0 {
            return;
        }
        for (i, b) in self.buckets.iter_mut().enumerate() {
            b.odometer += travel + (i as f64 * 0.5).exp2() * turn;
        }
    }

    /// The boxes whose turn has come, taken off the schedule (stale tickets among them).
    pub(super) fn due(&mut self, out: &mut Vec<(u32, u32)>) {
        let start = out.len();
        for b in &mut self.buckets {
            // A turn can wake thousands of boxes together. They only need
            // grouping by parent depth at the caller, never by due time.
            if b.odometer <= b.first { continue; }
            let mut first = f64::INFINITY;
            b.waiting.retain(|&(at, id, ticket)| {
                // A zero margin waits for the next move.
                if at < b.odometer {
                    out.push((id, ticket));
                    false
                } else {
                    first = first.min(at);
                    true
                }
            });
            b.first = first;
        }
        self.held -= out.len() - start;
    }

    /// Tickets no longer live dropped once they outnumber the live ones.
    pub(super) fn tidy(&mut self, live: usize, alive: impl Fn(u32, u32) -> bool) {
        if self.held <= 2 * live + 4096 {
            return;
        }
        self.held = 0;
        for b in &mut self.buckets {
            // An old lower bound can only trigger one earlier scan.
            b.waiting.retain(|&(_, id, ticket)| alive(id, ticket));
            self.held += b.waiting.len();
        }
    }

    pub(super) fn clear(&mut self) {
        self.buckets.clear();
        self.held = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, Projection};

    #[test]
    fn clear_plane_decisions_skip_corners_and_match_the_renderers_box_tests() {
        let size = (2560, 1440);
        for projection in [Projection::Perspective { fov_y_deg: 60. }, Projection::Orthographic] {
            for yaw_deg in [0., 0.63] {
                let mut view = CoreCamera {
                    focus: [256., 128., 256.], yaw_deg, pitch_deg: 0., zoom: 256., projection, slice: None,
                }.view(size);
                view.bend.k = 1. / 4096.;
                view.haze_full = 96.;
                let pose = Pose::of(&view, size).unwrap();
                // Inside, in the haze (including tangency), or well outside
                // the picture, including copies either side of the map.
                for x in [-256., 0., 256., 512., 768.] {
                    for z in (64..192).step_by(8) {
                        let lo = [x, 124., z as f32];
                        let hi = lo.map(|v| v + 8.);
                        let (a, b) = view.bent_box(lo, hi);
                        let judged = judge(&view, Some(&pose), lo, hi, None);
                        assert_eq!(judged.reach, pose.reach(a, b));
                        let (framed, _) = pose.view_margin(a, b, judged.reach, || panic!("unnecessary corner tests at {lo:?}"));
                        assert_eq!(framed, in_view_of(&view, lo, hi));
                        assert_eq!(judged.visible, framed && haze_reach(&view, lo, hi));
                    }
                }
            }
        }
    }

    #[test]
    fn contact_at_clip_precision_uses_the_renderers_corner_result() {
        let size = (64, 64);
        let mut view = CoreCamera::perspective([0., 0., 8.], 0., 0., 60., 8.).view(size);
        // Each low corner lies just outside x <= w, y <= w or z <= w
        // in f64. In f32, 1 + a quarter ulp rounds to 1, still in view.
        for axis in 0..3 {
            view.view_proj = std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1. } else { 0. }));
            view.view_proj[3][axis] = f32::EPSILON * 0.25;
            let pose = Pose::of(&view, size).unwrap();
            let mut lo = [0.; 3];
            lo[axis] = 1.;
            let judged = judge(&view, Some(&pose), lo, lo.map(|v| v + 8.), None);
            assert!(judged.visible);
            assert_eq!(judged.margin, 0.);
        }
    }

    #[test]
    fn vine_checks_wait_for_motion_past_each_margin_even_when_a_batch_is_split() {
        let mut s = Schedule::default();
        let mut out = vec![(99, 9)];
        s.put(1, 1, 4., 1.);
        s.put(2, 1, 4., 0.);
        s.put(1, 2, 4., 0.);
        s.put(3, 1, 8., 1.);
        s.put(4, 1, 8., f64::INFINITY);
        s.due(&mut out);
        assert_eq!(out, [(99, 9)]);
        s.advance(0., 0.25);
        s.due(&mut out);
        out.sort_unstable();
        assert_eq!(out, [(1, 2), (2, 1), (3, 1), (99, 9)]);
        assert_eq!(s.held, 1);
        out.clear();
        s.put(2, 2, 4., 2.);
        s.due(&mut out);
        assert!(out.is_empty());
        s.advance(0.5, 0.);
        s.due(&mut out);
        assert_eq!(out, [(1, 1)]);
        s.advance(2., 0.);
        s.due(&mut out);
        assert_eq!(out, [(1, 1), (2, 2)]);
        assert_eq!(s.held, 0);
    }
}
