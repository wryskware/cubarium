//! Fine latticevine uses the mesh primary's visibility and depth targets. Each brick-level
//! holds packed quads once, regardless of how many visible laps or fade layers reference it.
use super::RenderCore;
use crate::Gpu;
use crate::wgpu_backend::mesh_core::VineUploadPlan;
use std::sync::Arc;

pub type Faces = Arc<Vec<[u32; 2]>>;
pub type Ranges = Arc<Vec<std::ops::Range<u32>>>;
pub struct CopyDraw {
    /// Surviving source faces while holding a stale, single-layer brick.
    pub ranges: Option<Ranges>,
    pub origin: [i32; 3],
    pub lap: (i32, i32),
    /// None denotes the plain mark. B takes a fraction of samples as its fade advances.
    pub layers: [Option<Faces>; 2],
    pub weight_b: f32,
    /// VINE-PREP: the sides of its quads it draws ([`Sides`]; bit `k` for side `k`):
    /// [`ALL_SIDES`], or only those that can face the eye.
    pub sides: u8,
}

/// VINE-PREP: every side of a vine brick's quads.
pub const ALL_SIDES: u8 = 0x3f;
/// The edge of a vine brick, voxels (64 packed eighths).
const BRICK: f32 = 8.0;
/// What a side test gives up for rounding, voxels: a side within this of facing the eye is
/// drawn. Every face of a side lies an eighth of a voxel or more inside the brick.
const SIDE_SLACK: f32 = 1.0 / 16.0;

/// VINE-PREP: **the sides of a vine brick's quads that can face the eye.** A packed quad's
/// side `k` (`(word >> 18) & 7`: -z, +y, +z, -x, +x, -y, as `mesh_raster.wgsl`'s `msNormal`)
/// is its outward normal; the vine raster culls back faces, so a quad whose plane the eye is
/// behind draws nothing, and a side every face of which is so may be left out of the draw
/// with the picture unchanged. Faces of side +x lie on planes `origin.x + (0, 8]`, of side
/// -x on `origin.x + [0, 8)`, and so on: a perspective eye at `x <= origin.x` sees no +x face
/// of the brick, one at `x >= origin.x + 8` no -x face; a parallel camera sees a side's faces
/// when it looks against the side's normal. The horizon's bend lowers every point by a law of
/// its distance from `bend.at`: a vertical face stays in its plane (exact), a horizontal one
/// tilts by at most the law's slope over the brick, which the y test allows for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sides {
    /// The eye (perspective), or the direction the camera looks (parallel).
    eye: [f32; 3],
    perspective: bool,
    bend: super::horizon::Bend,
    /// VINE-ASIDE: the sides an eye anywhere within `pad.0` voxels of this one (perspective),
    /// or a camera turned by up to `pad.1` radians (parallel), could see: a pick made ahead of
    /// the pictures that draw it ([`Self::padded`]). Zero: exactly this eye's.
    pad: (f32, f32),
}

impl Sides {
    pub fn of(view: &super::CoreView) -> Self {
        let m = &view.view_proj;
        // A parallel camera's clip w does not change with the point (`w` row `0, 0, 0, 1`).
        let w = [m[0][3], m[1][3], m[2][3]];
        let perspective = w.iter().map(|v| v * v).sum::<f32>() > 1e-12;
        Self { eye: if perspective { view.eye } else { view.forward }, perspective, bend: view.bend, pad: (0.0, 0.0) }
    }

    /// VINE-ASIDE: also the sides an eye up to `travel` voxels away, or a parallel camera
    /// turned by up to `turn` radians (its unit direction's components move by at most that),
    /// can see: a superset of every such eye's sides. A side facing away is rejected again by
    /// the raster's back-face cull, so the extra sides draw nothing.
    pub fn padded(self, travel: f32, turn: f32) -> Self {
        Self { pad: (travel.max(0.0), turn.max(0.0)), ..self }
    }

    /// Every side of every brick (a parallel camera looking along no axis).
    pub fn every() -> Self {
        Self { eye: [0.0; 3], perspective: false, bend: Default::default(), pad: (0.0, 0.0) }
    }

    /// The sides of the brick at `origin` that can face the eye.
    pub fn of_brick(&self, origin: [i32; 3]) -> u8 {
        let lo = origin.map(|v| v as f32);
        let hi = lo.map(|v| v + BRICK);
        // Bits: -z 0, +y 1, +z 2, -x 3, +x 4, -y 5; (axis, the negative side's bit, the positive's).
        const AXES: [(usize, u8, u8); 3] = [(0, 3, 4), (1, 5, 1), (2, 0, 2)];
        let mut sides = 0;
        if !self.perspective {
            for (a, neg, pos) in AXES {
                let d = self.eye[a];
                // The camera looks along `d`: a +a face faces it when `d < 0`.
                if d < 1e-6 + self.pad.1 { sides |= 1 << pos; }
                if d > -1e-6 - self.pad.1 { sides |= 1 << neg; }
            }
            // Under a bend a horizontal face tilts: both of them while it lowers anything.
            if !self.bend.is_flat() { sides |= 1 << 1 | 1 << 5; }
            return sides;
        }
        // How far up and down a horizontal face's plane may seem to move for the eye: the
        // most the bend lowers the brick, and its steepest slope over it times the eye's
        // farthest distance across from the brick.
        let (mut low, mut high) = (0.0f32, 0.0f32);
        if !self.bend.is_flat() {
            let [ax, az] = self.bend.at;
            let gap = |v: f32, l: f32, h: f32| if v < l { l - v } else if v > h { v - h } else { 0.0 };
            let far = |v: f32, l: f32, h: f32| (v - l).abs().max((v - h).abs());
            let near_d = gap(ax, lo[0], hi[0]).hypot(gap(az, lo[2], hi[2]));
            let far_d = far(ax, lo[0], hi[0]).hypot(far(az, lo[2], hi[2]));
            let across = far(self.eye[0], lo[0], hi[0]).hypot(far(self.eye[2], lo[2], hi[2]));
            let slope = 2.0 * self.bend.k * (far_d - self.bend.flat).max(0.0);
            // Half again on the slope: a quad's plane through its corners on the bent surface.
            let tilt = 1.5 * slope * across;
            low = self.bend.drop(far_d) + tilt;
            high = tilt - self.bend.drop(near_d);
        }
        for (a, neg, pos) in AXES {
            let e = self.eye[a];
            let (l, h) = if a == 1 { (lo[a] - low, hi[a] + high) } else { (lo[a], hi[a]) };
            if e > l - SIDE_SLACK - self.pad.0 { sides |= 1 << pos; }
            if e < h + SIDE_SLACK + self.pad.0 { sides |= 1 << neg; }
        }
        sides
    }
}

/// VINE-PREP: where each side's quads start in a packed mesh baked grouped by side (side `k`
/// is `at[k]..at[k + 1]`); `None` for a mesh that is not so grouped (drawn whole).
pub fn side_bounds(faces: &[[u32; 2]]) -> Option<[u32; 7]> {
    let side = |f: &[u32; 2]| (f[0] >> 18) & 7;
    if !faces.is_sorted_by_key(side) || faces.last().is_some_and(|f| side(f) > 5) {
        return None;
    }
    let mut at = [0; 7];
    for (k, a) in at.iter_mut().enumerate() {
        *a = faces.partition_point(|f| side(f) < k as u32) as u32;
    }
    Some(at)
}

/// VINE-PREP: **the runs of a mesh a copy draws**: each of its kept `ranges` (the whole mesh
/// of `len` quads when `None`), cut to the sides in `sides` (one run for each stretch of
/// adjacent sides). A mesh not grouped by side (`bounds` `None`) is drawn whole.
pub fn side_runs(bounds: Option<&[u32; 7]>, len: u32, ranges: Option<&[std::ops::Range<u32>]>, sides: u8, mut out: impl FnMut(std::ops::Range<u32>)) {
    let whole = [0..len];
    let ranges = ranges.unwrap_or(&whole);
    let Some(at) = bounds.filter(|_| sides & ALL_SIDES != ALL_SIDES) else {
        for r in ranges.iter().filter(|r| r.end > r.start) { out(r.clone()); }
        return;
    };
    for r in ranges {
        let mut k = 0;
        while k < 6 {
            if sides & (1 << k) == 0 { k += 1; continue; }
            let first = k;
            while k < 6 && sides & (1 << k) != 0 { k += 1; }
            let (s, e) = (r.start.max(at[first]), r.end.min(at[k]));
            if e > s { out(s..e); }
        }
    }
}

/// VINE-PREP: the quads [`side_runs`] draws.
pub fn side_quads(bounds: Option<&[u32; 7]>, len: u32, ranges: Option<&[std::ops::Range<u32>]>, sides: u8) -> u64 {
    let mut n = 0;
    side_runs(bounds, len, ranges, sides, |r| n += u64::from(r.end - r.start));
    n
}

/// VINE-PICK: one vine copy changed since the last set: set anew (or kept, when it comes
/// again the same), or taken away from its origin.
pub enum CopyChange {
    Set(CopyDraw),
    Gone([i32; 3]),
}

impl RenderCore {
    /// Count dominant vine picks after plants, figures and water. The probe changes only
    /// an unused vine texel coordinate and restores normal drawing even on readback failure.
    pub fn visible_vine_pixels(
        &mut self, gpu: &Gpu, renderer: &crate::VoxelRenderer,
        view: &super::CoreView, look: super::CoreLook, size: (u32, u32),
    ) -> anyhow::Result<usize> {
        let before = self.read_surface(gpu)?;
        self.mesh.as_mut().ok_or_else(|| anyhow::anyhow!("vine probe requires a mesh"))?.probe_vine_surface = true;
        let result = (|| {
            self.reset_history();
            for _ in 0..look.temporal.map_or(1, |settings| 2 * settings.phases()) {
                self.render(gpu, renderer, view, look, size)?;
            }
            let after = self.read_surface(gpu)?;
            anyhow::ensure!(after.len() == before.len(), "vine probe size changed");
            let mut visible = 0;
            for (a, b) in before.iter().zip(after) {
                if a[1] != b[1] {
                    anyhow::ensure!(a[0] == b[0] && a[2] == b[2] && a[1] ^ b[1] == 1 << 10,
                        "the frozen vine probe changed another surface");
                    visible += 1;
                }
            }
            Ok(visible)
        })();
        self.mesh.as_mut().unwrap().probe_vine_surface = false;
        result
    }

    /// Apply the mesh primary's full-haze cutoff before selecting visible vine copies.
    pub fn vine_view(&self, view: &super::CoreView, look: super::CoreLook) -> super::CoreView {
        super::CoreView {
            haze_full: super::haze_cull_depth(
                look,
                self.cull_haze_laps && self.sky_look.on,
                self.haze_full(&look),
            ),
            bend: self.bend(look.horizon, view.bend.at),
            ..*view
        }
    }

    pub fn submitted_vine_cells(&self) -> [[u64; 16]; 3] {
        self.mesh.as_ref().map_or([[0; 16]; 3], |m| m.submitted_vine_cells())
    }

    /// Lend the vine mesh records to CPU selection while preparing other models.
    /// Before any further vine work, apply the plan or forget the vines on failure.
    pub fn plan_vine_uploads(&mut self, cap: u32) -> Option<VineUploadPlan> {
        self.mesh.as_mut().map(|mesh| mesh.plan_vine_uploads(cap as usize))
    }

    /// Restore the records and issue the selected writes in the vine fault scope.
    /// If the core lost its meshes in the meantime, discard the stale selection.
    #[must_use]
    pub fn apply_vine_uploads(&mut self, gpu: &Gpu, plan: VineUploadPlan) -> bool {
        self.mesh.as_mut().is_some_and(|mesh| mesh.apply_vine_uploads(gpu, plan))
    }

    pub fn begin_vine_uploads(&mut self, cap: u32) {
        if let Some(m) = &mut self.mesh { m.begin_vine_uploads(cap as usize); }
    }
    pub fn upload_vine(&mut self, gpu: &Gpu, faces: &Faces, budget: usize) -> (bool, usize) {
        self.mesh.as_mut().map_or((false, 0), |mesh| mesh.upload_vine(gpu, faces, budget))
    }

    /// This frame's vine copies; the table bytes written. VINE-VRAM: `Err` when a larger copy
    /// table could not be made (the vines are then forgotten by the caller).
    pub fn set_vine_draws(&mut self, gpu: &Gpu, copies: Vec<CopyDraw>) -> Result<usize, crate::wgpu_backend::memory::GpuFault> {
        self.mesh.as_mut().map_or(Ok(0), |mesh| mesh.set_vines(gpu, copies))
    }

    /// VINE-PICK: only the vine copies that changed, and the packed meshes no longer wanted;
    /// the table bytes written. `Err` as [`Self::set_vine_draws`].
    pub fn change_vine_draws(&mut self, gpu: &Gpu, changes: Vec<CopyChange>, released: Vec<Faces>) -> Result<usize, crate::wgpu_backend::memory::GpuFault> {
        self.mesh.as_mut().map_or(Ok(0), |mesh| mesh.change_vines(gpu, changes, released))
    }

    /// PRESENTER-LEAN: the vine draw lists the core built afresh, and those it kept because
    /// the same copies came again (counters since the core's meshes were made).
    pub fn vine_builds(&self) -> (u64, u64) {
        self.mesh.as_ref().map_or((0, 0), |m| m.vine_builds())
    }

    /// PIC-VINES: the draw calls the vine pass records now, and the vine buffers (packed
    /// meshes, tables) made since the core's meshes were made.
    pub fn vine_meter(&self) -> (u64, u64, crate::wgpu_backend::mesh_core::VineSetCounts) {
        self.mesh.as_ref().map_or_else(Default::default, |m| m.vine_meter())
    }

    /// VINE-PREP: a picture that set no vine copies: the meter's last set counts cleared
    /// (they were the last set's, shown again on every kept picture).
    pub fn idle_vine_meter(&mut self) {
        if let Some(m) = &mut self.mesh { m.idle_vine_meter(); }
    }

    /// VINE-VRAM: the set of vine allocations the core holds (`None`: no meshes yet). It
    /// changes whenever they are gone: a new core, new meshes, or [`Self::forget_vines`].
    pub fn vine_epoch(&self) -> Option<u64> {
        self.mesh.as_ref().map(|m| m.vine_epoch())
    }

    /// VINE-VRAM: forget every staged and resident vine mesh and this frame's vine draws (a
    /// fault in their allocations or uploads): plain marks draw until they are uploaded again.
    pub fn forget_vines(&mut self) {
        if let Some(m) = &mut self.mesh { m.forget_vines(); }
    }
}

#[cfg(test)]
mod side_tests {
    //! VINE-PREP: the sides a vine copy draws, against each quad's own facing worked out
    //! from its corners as `mesh_raster.wgsl`'s `vsVine` places them.
    use super::*;
    use crate::wgpu_backend::render_core::{CoreCamera, Projection, horizon::Bend};

    /// Packed quads of every side of a few cubes (levels 0 to 2), grouped by side as the bake
    /// groups them (each side's in the cubes' order).
    fn mesh() -> Vec<[u32; 2]> {
        let cubes = [([0u32, 0, 0], 0u32), ([7, 3, 5], 0), ([63, 63, 63], 0), ([16, 8, 40], 1), ([0, 32, 60], 2), ([56, 0, 24], 3)];
        let mut faces = Vec::new();
        for k in 0..6u32 {
            for &(p, level) in &cubes {
                let p = p.map(|v| v & !((1 << level) - 1));
                faces.push([p[0] | p[1] << 6 | p[2] << 12 | k << 18 | level << 21, k]);
            }
        }
        faces
    }

    fn normal(k: u32) -> [f64; 3] {
        [[0., 0., -1.], [0., 1., 0.], [0., 0., 1.], [-1., 0., 0.], [1., 0., 0.], [0., -1., 0.]][k as usize]
    }

    /// Whether quad `word` of the copy at `origin` is front-facing for a perspective eye, as
    /// the rasteriser decides: each of its two triangles, its corners placed as `vsVine` places
    /// them and lowered by `bend`, faces the eye when the eye is on the side its winding
    /// (as the outward normal's, unbent) points to.
    fn faces_eye(word: u32, origin: [i32; 3], eye: [f64; 3], bend: &Bend) -> bool {
        let q = [word & 63, (word >> 6) & 63, (word >> 12) & 63];
        let k = (word >> 18) & 7;
        let n = normal(k);
        let a = if n[0] != 0. { 0 } else if n[1] != 0. { 1 } else { 2 };
        let cube = 1u32 << ((word >> 21) & 3);
        let pos = n[a] > 0.;
        let uv = [[0, 0], [1, 0], [1, 1], [0, 0], [1, 1], [0, 1]];
        let corner = |i: usize| {
            let mut c = q;
            c[a] += if pos { cube } else { 0 };
            c[(a + 1) % 3] += if pos { uv[i][0] } else { uv[i][1] } * cube;
            c[(a + 2) % 3] += if pos { uv[i][1] } else { uv[i][0] } * cube;
            let p: [f64; 3] = std::array::from_fn(|j| f64::from(origin[j]) + f64::from(c[j]) * 0.125);
            let lowered = bend.drop_at(p.map(|v| v as f32)) as f64;
            ([p[0], p[1] - lowered, p[2]], p)
        };
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        (0..2).any(|t| {
            let [(v0, f0), (v1, f1), (v2, f2)] = [corner(3 * t), corner(3 * t + 1), corner(3 * t + 2)];
            // The winding's sense, unbent, against the outward normal.
            let s = dot(cross(sub(f1, f0), sub(f2, f0)), n).signum();
            let m = cross(sub(v1, v0), sub(v2, v0)).map(|v| v * s);
            dot(m, sub(eye, v0)) > 0.0
        })
    }

    fn drawn(faces: &[[u32; 2]], sides: u8) -> Vec<u32> {
        let mut out = Vec::new();
        side_runs(side_bounds(faces).as_ref(), faces.len() as u32, None, sides, |r| out.extend(r));
        out
    }

    fn eye_view(eye: [f32; 3], yaw: f32, pitch: f32) -> super::super::CoreView {
        let (y, p) = (yaw.to_radians(), pitch.to_radians());
        let f = [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
        let cam = CoreCamera {
            focus: std::array::from_fn(|i| eye[i] + f[i] * 40.),
            yaw_deg: yaw,
            pitch_deg: pitch,
            zoom: 40.,
            projection: Projection::Perspective { fov_y_deg: 45. },
            slice: None,
        };
        cam.view((320, 180))
    }

    #[test]
    fn every_quad_lies_in_exactly_one_side_run() {
        let faces = mesh();
        let at = side_bounds(&faces).expect("grouped by side");
        assert_eq!((at[0], at[6]), (0, faces.len() as u32));
        for k in 0..6u8 {
            let one = drawn(&faces, 1 << k);
            let by_hand: Vec<u32> = (0..faces.len() as u32).filter(|&i| (faces[i as usize][0] >> 18) & 7 == u32::from(k)).collect();
            assert_eq!(one, by_hand, "side {k}");
        }
        assert_eq!(drawn(&faces, ALL_SIDES), (0..faces.len() as u32).collect::<Vec<_>>());
        // Kept ranges are cut to the sides: side 1's quads 6..12 within 4..9 and 11..20.
        let mut runs = Vec::new();
        side_runs(Some(&at), faces.len() as u32, Some(&[4..9, 11..20]), 1 << 1, |r| runs.push(r));
        assert_eq!(runs, [6..9, 11..12]);
        // Adjacent sides draw as one run.
        let mut runs = Vec::new();
        side_runs(Some(&at), faces.len() as u32, None, 1 << 1 | 1 << 2 | 1 << 4, |r| runs.push(r));
        assert_eq!(runs, [6..18, 24..30]);
        // A mesh not grouped by side is drawn whole whatever the sides.
        let mut mixed = faces.clone();
        mixed.swap(0, 7);
        assert_eq!(side_bounds(&mixed), None);
        assert_eq!(drawn(&mixed, 1 << 3).len(), faces.len());
        assert_eq!(side_quads(None, 10, Some(&[2..5, 7..8]), 0), 4);
    }

    /// A brick seen from each of the eight octants round it (the eye beyond its planes on
    /// every axis) draws exactly the quads that face the eye; an eye beside it (within its
    /// planes on an axis) or inside it draws every quad that faces it, and inside, all.
    #[test]
    fn a_brick_draws_exactly_the_quads_that_can_face_the_eye() {
        let faces = mesh();
        let flat = Bend::default();
        let eye = [100.25f32, 40.5, 70.75];
        let view = eye_view(eye, 30., 40.);
        let sides = Sides::of(&view);
        let e = view.eye.map(f64::from);
        let front = |origin: [i32; 3]| -> Vec<u32> {
            (0..faces.len() as u32).filter(|&i| faces_eye(faces[i as usize][0], origin, e, &flat)).collect()
        };
        let base = view.eye.map(|v| v.floor() as i32);
        for octant in 0..8 {
            let origin: [i32; 3] = std::array::from_fn(|a| if octant >> a & 1 == 1 { base[a] + 3 } else { base[a] - 12 });
            let mask = sides.of_brick(origin);
            assert_eq!(mask.count_ones(), 3, "octant {octant}: one side of each axis");
            assert_eq!(drawn(&faces, mask), front(origin), "octant {octant}");
        }
        // Beside: the eye within the brick's x planes, above and in front of it.
        for origin in [[base[0] - 4, base[1] - 20, base[2] + 5], [base[0] - 2, base[1] - 4, base[2] - 30], [base[0] - 4, base[1] - 4, base[2] - 4]] {
            let d = drawn(&faces, sides.of_brick(origin));
            assert!(front(origin).iter().all(|i| d.contains(i)), "beside {origin:?}: a quad facing the eye is left out");
        }
        assert_eq!(sides.of_brick([base[0] - 4, base[1] - 4, base[2] - 4]), ALL_SIDES, "the eye inside the brick");
    }

    /// Under the horizon's bend every quad that faces the eye (its corners lowered) is drawn,
    /// near the flat middle and far past it, above, below and beside the eye; and the bend
    /// still lets a brick leave sides out.
    #[test]
    fn under_a_bend_every_quad_that_faces_the_eye_is_drawn() {
        let faces = mesh();
        let eye = [300.5f32, 60.25, 300.5];
        let mut view = eye_view(eye, 10., 45.);
        view.bend = Bend { at: [300., 340.], k: 1. / 400., flat: 24. };
        let sides = Sides::of(&view);
        let e = view.eye.map(f64::from);
        let (mut culled, mut bent_only) = (0, 0);
        for dx in [-400, -170, -60, -9, -4, 3, 30, 90, 260] {
            for dz in [-300, -40, -4, 5, 70, 350] {
                for dy in [-90, -62, -30, -4, 0, 20] {
                    let origin = [300 + dx, 60 + dy, 300 + dz];
                    let mask = sides.of_brick(origin);
                    culled += 6 - mask.count_ones();
                    let d = drawn(&faces, mask);
                    for i in 0..faces.len() as u32 {
                        if faces_eye(faces[i as usize][0], origin, e, &view.bend) {
                            bent_only += u32::from(!faces_eye(faces[i as usize][0], origin, e, &Bend::default()));
                            assert!(d.contains(&i), "brick {origin:?}: quad {i} faces the bent eye and is left out (sides {mask:06b})");
                        }
                    }
                }
            }
        }
        assert!(culled > 9 * 6 * 6, "the bend left nearly every side in: {culled}");
        assert!(bent_only > 0, "no quad faces the eye only through the bend: the case is not exercised");
    }

    /// A parallel camera sees a side when it looks against the side's normal.
    #[test]
    fn a_parallel_camera_draws_the_sides_it_looks_against() {
        let mut cam = CoreCamera::orthographic([50., 10., 50.], 30., 40., 60.);
        cam.slice = None;
        let view = cam.view((320, 180));
        let f = view.forward;
        let by_hand = (0..6u32).filter(|&k| {
            let n = normal(k);
            n[0] * f64::from(f[0]) + n[1] * f64::from(f[1]) + n[2] * f64::from(f[2]) < 0.
        }).fold(0u8, |m, k| m | 1 << k);
        assert_eq!(by_hand.count_ones(), 3);
        for origin in [[0, 0, 0], [400, -30, 9], [-77, 120, 512]] {
            assert_eq!(Sides::of(&view).of_brick(origin), by_hand);
        }
    }
}

/// PIC-TESTS: the independent pass on the sides a copy draws (no GPU).
#[cfg(test)]
#[path = "vine_sides_indep_tests.rs"]
mod sides_indep_tests;
