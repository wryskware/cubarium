//! FINE-RIG **Arm LIVE** (live voxelising; Wrysk's idea of 2026-10-10, `design/backlog.md`
//! §16), the CPU side (no device): a rigged model ([`crate::frig`]) posed by its bones' rows
//! (the same rows Arm SKIN bends its voxels by, [`crate::fine_pose`]) is skinned and
//! voxelised afresh onto a world-axis-aligned lattice at its level's voxel: upright cubes, so
//! it moves voxel by voxel. A triangle sets every voxel its surface touches (the box/triangle
//! separating-axis test), so a closed mesh gives a closed shell.
//!
//! The GPU does the same every frame inside the fine pass
//! (`wgpu_backend::render_core::fine_live`, `shaders/rcore_fine_live_cs.wgsl`); these functions
//! are its reference, and the tests here check the rule.
//!
//! Units: the rows map the model frame in **world voxels** (rest metres over the world voxel,
//! `unit_m`) to the posed model frame (`frig::Clip::rows_at`'s), and a [`Place`] puts the model
//! frame in the world (its anchor and axes, as the fine pass places an instance).
#![forbid(unsafe_code)]

use crate::frig::{IDENTITY, Mesh, Rig, Rows};

/// An axis-aligned box: low and high corners.
pub type Aabb = ([f32; 3], [f32; 3]);

const EMPTY: Aabb = ([f32::MAX; 3], [f32::MIN; 3]);

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn grow(b: &mut Aabb, p: [f32; 3]) {
    for k in 0..3 {
        b.0[k] = b.0[k].min(p[k]);
        b.1[k] = b.1[k].max(p[k]);
    }
}

fn corners(b: &Aabb) -> [[f32; 3]; 8] {
    std::array::from_fn(|i| [0, 1, 2].map(|k| if (i >> k) & 1 == 0 { b.0[k] } else { b.1[k] }))
}

fn apply(r: &Rows, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| r[i][0] * p[0] + r[i][1] * p[1] + r[i][2] * p[2] + r[i][3])
}

/// Where an instance stands: its anchor (world voxels) and the model frame's x, y and z axes in
/// the world (the fine pass's entry axes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub pos: [f32; 3],
    pub axes: [[f32; 3]; 3],
}

impl Place {
    /// Upright, heading `heading` radians from +z toward +x (the fine pass's `FinePlace::Free`).
    pub fn upright(pos: [f32; 3], heading: f32) -> Place {
        let fwd = [heading.sin(), 0.0, heading.cos()];
        let up = [0.0, 1.0, 0.0];
        Place { pos, axes: [fwd, up, cross(fwd, up)] }
    }

    /// Model-frame point `q` (world voxels) in the world.
    pub fn world(&self, q: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|r| self.pos[r] + self.axes[0][r] * q[0] + self.axes[1][r] * q[1] + self.axes[2][r] * q[2])
    }
}

/// Bone `j`'s rows, the identity when `rows` has none for it (the rest pose).
fn row(rows: &[Rows], j: u8) -> &Rows {
    rows.get(usize::from(j)).unwrap_or(&IDENTITY)
}

/// Vertex `v`'s skinning rows: the weighted sum of its joints' (weights over their sum). The
/// GPU's `liveSkin` takes the same sums in the same order.
pub fn blend(mesh: &Mesh, v: usize, rows: &[Rows]) -> Rows {
    let w = mesh.weights[v];
    let sum: f32 = w.iter().map(|&x| f32::from(x)).sum();
    let mut m = [[0.0f32; 4]; 3];
    for k in 0..4 {
        if w[k] == 0 {
            continue;
        }
        let s = f32::from(w[k]) / sum;
        let r = row(rows, mesh.joints[v][k]);
        for i in 0..3 {
            for q in 0..4 {
                m[i][q] += s * r[i][q];
            }
        }
    }
    m
}

/// `mesh`'s vertices posed by `rows` (model frame, world voxels of `unit_m` metres).
pub fn skin(mesh: &Mesh, rows: &[Rows], unit_m: f32) -> Vec<[f32; 3]> {
    (0..mesh.positions.len()).map(|v| apply(&blend(mesh, v, rows), mesh.positions[v].map(|x| x / unit_m))).collect()
}

/// **A pose's conservative bound** (model frame, world voxels): each bone's rest box
/// ([`Rig::bone_boxes`], metres) carried by its rows. A skinned vertex is a convex blend of
/// points each inside one of its bones' carried boxes, so it stays inside their union.
pub fn pose_bound(boxes_m: &[Aabb], rows: &[Rows], unit_m: f32) -> Aabb {
    let mut b = EMPTY;
    for (k, bx) in boxes_m.iter().enumerate() {
        if bx.0[0] > bx.1[0] {
            continue;
        }
        let r = rows.get(k).unwrap_or(&IDENTITY);
        for c in corners(bx) {
            grow(&mut b, apply(r, c.map(|x| x / unit_m)));
        }
    }
    b
}

/// The most voxels a lattice box holds along an axis (the GPU packs a coordinate in 10 bits).
pub const MAX_LATTICE: u32 = 1023;

/// **One instance's lattice at one level**: the world's grid of `size`-voxel cubes (voxel `i`
/// spans `[i size, (i + 1) size)` on each axis, so every level lines up with the world's own
/// voxels), boxed round a bound, and the map from the model frame to box coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lattice {
    /// The box's first voxel (absolute index at this level).
    pub min: [i32; 3],
    pub dims: [u32; 3],
    /// A voxel's edge, world voxels.
    pub size: f32,
    /// Rows of the affine map model frame (world voxels) -> box coordinates (voxels, the box's
    /// corner at 0).
    pub rows: [[f32; 4]; 3],
}

impl Lattice {
    /// The lattice of voxel `size` round the model-frame bound `bound` placed at `place`, a
    /// voxel of margin each side; `None` past [`MAX_LATTICE`] or for an empty bound.
    pub fn round(bound: &Aabb, place: &Place, size: f32) -> Option<Lattice> {
        if bound.0[0] > bound.1[0] || !(size > 0.0) {
            return None;
        }
        let mut w = EMPTY;
        for c in corners(bound) {
            grow(&mut w, place.world(c));
        }
        let lo = w.0.map(|v| (v / size).floor() as i32 - 1);
        let hi = w.1.map(|v| (v / size).floor() as i32 + 1);
        let dims = [0, 1, 2].map(|k| (hi[k] - lo[k] + 1).max(1) as u32);
        if dims.iter().any(|&d| d > MAX_LATTICE) {
            return None;
        }
        let a = place.axes;
        let k = 1.0 / size;
        let rows = [0, 1, 2].map(|r| [a[0][r] * k, a[1][r] * k, a[2][r] * k, (place.pos[r] - lo[r] as f32 * size) * k]);
        Some(Lattice { min: lo, dims, size, rows })
    }

    /// Model-frame point `q` in box coordinates.
    pub fn local(&self, q: [f32; 3]) -> [f32; 3] {
        self.rows.map(|r| r[0] * q[0] + r[1] * q[1] + r[2] * q[2] + r[3])
    }

    /// The box's first corner in the world (voxels).
    pub fn origin(&self) -> [f32; 3] {
        self.min.map(|v| v as f32 * self.size)
    }

    pub fn len(&self) -> usize {
        self.dims.iter().map(|&d| d as usize).product()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn index(&self, p: [i32; 3]) -> Option<usize> {
        if (0..3).any(|k| p[k] < 0 || p[k] >= self.dims[k] as i32) {
            return None;
        }
        Some(p[0] as usize + self.dims[0] as usize * (p[1] as usize + self.dims[1] as usize * p[2] as usize))
    }
}

/// **Whether a triangle touches the cube of half-edge `h` about the origin** (Akenine-Moller's
/// separating axes: the cube's three, the triangle's normal, the nine edge crosses), touching
/// counted. `liveTriBox` in the GPU's shader is this, line for line.
pub fn tri_box(v0: [f32; 3], v1: [f32; 3], v2: [f32; 3], h: f32) -> bool {
    let v = [v0, v1, v2];
    for k in 0..3 {
        let (lo, hi) = (v0[k].min(v1[k]).min(v2[k]), v0[k].max(v1[k]).max(v2[k]));
        if lo > h || hi < -h {
            return false;
        }
    }
    let e = [sub(v1, v0), sub(v2, v1), sub(v0, v2)];
    let n = cross(e[0], e[1]);
    if dot(n, v0).abs() > h * (n[0].abs() + n[1].abs() + n[2].abs()) {
        return false;
    }
    for edge in e {
        for k in 0..3 {
            let mut axis = [0.0f32; 3];
            axis[k] = 1.0;
            let a = cross(axis, edge);
            let p = v.map(|q| dot(a, q));
            let r = h * (a[0].abs() + a[1].abs() + a[2].abs());
            if p[0].min(p[1]).min(p[2]) > r || p[0].max(p[1]).max(p[2]) < -r {
                return false;
            }
        }
    }
    true
}

/// The most voxels one triangle's box may walk (the GPU's bound too); a larger one is skipped
/// and counted.
pub const MAX_TRI_VOXELS: usize = 1 << 16;

/// **The reference voxeliser**: every voxel of `lat` that one of `tris` (over `pts`, box
/// coordinates) touches, by slot, and the triangles skipped as too large.
pub fn voxelise(lat: &Lattice, pts: &[[f32; 3]], tris: &[[u32; 3]]) -> (Vec<bool>, usize) {
    let mut set = vec![false; lat.len()];
    let mut skipped = 0;
    for t in tris {
        let [a, b, c] = t.map(|i| pts[i as usize]);
        let lo: [i32; 3] = std::array::from_fn(|k| (a[k].min(b[k]).min(c[k]).floor() as i32).max(0));
        let hi: [i32; 3] = std::array::from_fn(|k| (a[k].max(b[k]).max(c[k]).floor() as i32).min(lat.dims[k] as i32 - 1));
        if (0..3).any(|k| hi[k] < lo[k]) {
            continue;
        }
        let n: usize = (0..3).map(|k| (hi[k] - lo[k] + 1) as usize).product();
        if n > MAX_TRI_VOXELS {
            skipped += 1;
            continue;
        }
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let m = [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5];
                    if tri_box(sub(a, m), sub(b, m), sub(c, m), 0.5) {
                        set[lat.index([x, y, z]).unwrap()] = true;
                    }
                }
            }
        }
    }
    (set, skipped)
}

/// The six face directions in the fine pass's order (-x, +x, -y, +y, -z, +z).
pub const FACE_N: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];

/// How many faces of `set`'s voxels are open (their neighbour not set).
pub fn open_faces(lat: &Lattice, set: &[bool]) -> usize {
    let mut n = 0;
    for z in 0..lat.dims[2] as i32 {
        for y in 0..lat.dims[1] as i32 {
            for x in 0..lat.dims[0] as i32 {
                if !set[lat.index([x, y, z]).unwrap()] {
                    continue;
                }
                n += FACE_N.iter().filter(|d| !lat.index([x + d[0], y + d[1], z + d[2]]).is_some_and(|j| set[j])).count();
            }
        }
    }
    n
}

/// **A pose voxelised**: mesh `mesh` of `rig` posed by `rows` (world voxels of `unit_m`
/// metres), placed at `place`, on the lattice of voxel `size` round the pose's bound
/// ([`pose_bound`] of `boxes_m`, [`Rig::bone_boxes`]): the lattice and its voxels.
pub fn voxelise_pose(rig: &Rig, boxes_m: &[Aabb], mesh: usize, rows: &[Rows], unit_m: f32, place: &Place, size: f32) -> Option<(Lattice, Vec<bool>)> {
    let lat = Lattice::round(&pose_bound(boxes_m, rows, unit_m), place, size)?;
    let m = &rig.meshes[mesh];
    let pts: Vec<[f32; 3]> = skin(m, rows, unit_m).into_iter().map(|q| lat.local(q)).collect();
    Some((lat, voxelise(&lat, &pts, &m.triangles).0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frig::bending_cylinder;

    // The unit rig: a 1 m tube of radius 0.1 m bending 90 degrees at its middle (main's
    // `frig::bending_cylinder`), a world voxel of 0.125 m, voxelised at an eighth of one
    // (15.6 mm): about 64 voxels long and 13 across.
    const UNIT: f32 = 0.125;
    const SIZE: f32 = 0.125;
    const R: f32 = 0.1;
    const HALF: f32 = 0.5;
    const BLEND: f32 = 0.06;

    fn rig() -> Rig {
        bending_cylinder(R, HALF, BLEND, std::f32::consts::FRAC_PI_2, 48, 1.0 / 64.0)
    }
    /// Heading +x: the model's +x is the world's.
    fn place() -> Place {
        Place::upright([10.3, 2.0, 7.7], std::f32::consts::FRAC_PI_2)
    }
    /// The walk clip's rows at `t` (0 at rest; 0.5 s bent the whole 90 degrees).
    fn rows(rig: &Rig, t: f64) -> Vec<Rows> {
        rig.clip("walk").unwrap().rows_at(t, rig.bones.len(), UNIT)
    }
    /// A model point in metres, in the world.
    fn world_m(p: &Place, q: [f32; 3]) -> [f32; 3] {
        p.world(q.map(|v| v / UNIT))
    }

    #[test]
    fn every_posed_vertex_lies_inside_the_pose_bound() {
        let rig = rig();
        let boxes = rig.bone_boxes();
        for t in [0.0, 0.2, 0.5, 0.8] {
            let r = rows(&rig, t);
            let (lo, hi) = pose_bound(&boxes, &r, UNIT);
            for q in skin(&rig.meshes[0], &r, UNIT) {
                assert!((0..3).all(|k| q[k] >= lo[k] - 1e-4 && q[k] <= hi[k] + 1e-4), "t {t}: {q:?} outside {lo:?}..{hi:?}");
            }
        }
    }

    #[test]
    fn a_triangle_touches_the_cubes_its_surface_passes_and_no_other() {
        let t = |z: f32| ([-5.0, -5.0, z], [5.0, -5.0, z], [0.0, 5.0, z]);
        let (a, b, c) = t(0.3);
        assert!(tri_box(a, b, c, 0.5));
        let (a, b, c) = t(0.6);
        assert!(!tri_box(a, b, c, 0.5));
        // The plane x + y + z = 1.6 passes the cube's (0.5, 0.5, 0.5) corner by 0.1.
        assert!(!tri_box([1.6, 0.0, 0.0], [0.0, 1.6, 0.0], [0.0, 0.0, 1.6], 0.5));
        assert!(tri_box([1.4, 0.0, 0.0], [0.0, 1.4, 0.0], [0.0, 0.0, 1.4], 0.5));
        // A sliver along an edge's diagonal, inside every axis-aligned slab but outside the cube.
        assert!(!tri_box([0.9, 0.2, 0.0], [0.2, 0.9, 0.0], [0.9, 0.2, 0.01], 0.5));
    }

    /// Empty voxels reached from the box's outside through empty face neighbours.
    fn outside(lat: &Lattice, set: &[bool]) -> Vec<bool> {
        let mut seen = vec![false; set.len()];
        let mut stack = Vec::new();
        let d = lat.dims.map(|v| v as i32);
        for z in 0..d[2] {
            for y in 0..d[1] {
                for x in 0..d[0] {
                    let edge = x == 0 || y == 0 || z == 0 || x == d[0] - 1 || y == d[1] - 1 || z == d[2] - 1;
                    let i = lat.index([x, y, z]).unwrap();
                    if edge && !set[i] && !seen[i] {
                        seen[i] = true;
                        stack.push([x, y, z]);
                    }
                }
            }
        }
        while let Some(p) = stack.pop() {
            for n in FACE_N {
                let q = [p[0] + n[0], p[1] + n[1], p[2] + n[2]];
                if let Some(j) = lat.index(q)
                    && !set[j]
                    && !seen[j]
                {
                    seen[j] = true;
                    stack.push(q);
                }
            }
        }
        seen
    }

    /// The set voxels' 26-connected groups.
    fn components(lat: &Lattice, set: &[bool]) -> usize {
        let mut seen = vec![false; set.len()];
        let (d, dd) = (lat.dims[0] as usize, lat.dims[0] as usize * lat.dims[1] as usize);
        let mut groups = 0;
        for start in 0..set.len() {
            if !set[start] || seen[start] {
                continue;
            }
            groups += 1;
            seen[start] = true;
            let mut stack = vec![[(start % d) as i32, ((start / d) % lat.dims[1] as usize) as i32, (start / dd) as i32]];
            while let Some(p) = stack.pop() {
                for dz in -1..=1 {
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let q = [p[0] + dx, p[1] + dy, p[2] + dz];
                            if let Some(j) = lat.index(q)
                                && set[j]
                                && !seen[j]
                            {
                                seen[j] = true;
                                stack.push(q);
                            }
                        }
                    }
                }
            }
        }
        groups
    }

    fn seg_dist(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> f32 {
        let ab = sub(b, a);
        let t = (dot(sub(p, a), ab) / dot(ab, ab)).clamp(0.0, 1.0);
        let d = sub(p, [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t]);
        dot(d, d).sqrt()
    }

    #[test]
    fn a_two_bone_cylinder_bent_90_degrees_has_no_gap_through_the_bend_and_no_torn_voxel() {
        let rig = rig();
        let boxes = rig.bone_boxes();
        let p = place();
        let (lat, set) = voxelise_pose(&rig, &boxes, 0, &rows(&rig, 0.5), UNIT, &p, SIZE).unwrap();
        // The posed bones in the world: the root along +x to the joint, the tip from the joint
        // straight up (90 degrees about +z).
        let j = [HALF, R, 0.0];
        let root = (world_m(&p, [0.0, R, 0.0]), world_m(&p, j));
        let tip = (world_m(&p, j), world_m(&p, [HALF, R + HALF, 0.0]));
        // No gap: the tube's inside (points on either bone's axis, away from the ends) is closed
        // off from the box's outside by the voxels.
        let out = outside(&lat, &set);
        for (a, b) in [root, tip] {
            for k in 1..10 {
                let s = 0.1 + 0.8 * k as f32 / 10.0;
                let w = [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * s);
                let q = [0, 1, 2].map(|i| ((w[i] - lat.origin()[i]) / SIZE).floor() as i32);
                let i = lat.index(q).unwrap();
                assert!(!set[i] && !out[i], "the inside at {w:?} is open to the outside");
            }
        }
        // No torn voxel: one group, and every voxel within a voxel of the tube round a bone.
        assert_eq!(components(&lat, &set), 1);
        let reach = R / UNIT + SIZE * 3f32.sqrt();
        let (d, dd) = (lat.dims[0] as usize, lat.dims[0] as usize * lat.dims[1] as usize);
        for (i, &on) in set.iter().enumerate() {
            if !on {
                continue;
            }
            let c = [(i % d) as f32, ((i / d) % lat.dims[1] as usize) as f32, (i / dd) as f32];
            let w = [0, 1, 2].map(|k| lat.origin()[k] + (c[k] + 0.5) * SIZE);
            let near = seg_dist(w, root.0, root.1).min(seg_dist(w, tip.0, tip.1));
            assert!(near <= reach, "a voxel at {w:?} is {near} from both bones (reach {reach})");
        }
    }

    #[test]
    fn at_rest_the_arm_draws_the_rest_model() {
        // The walk clip at 0 is the rest pose (and no rows at all is too): its voxels are the rest
        // mesh's own, voxelised straight from the rest positions on the same lattice.
        let rig = rig();
        let boxes = rig.bone_boxes();
        let p = place();
        let (lat, posed) = voxelise_pose(&rig, &boxes, 0, &rows(&rig, 0.0), UNIT, &p, SIZE).unwrap();
        let (lat2, unposed) = voxelise_pose(&rig, &boxes, 0, &[], UNIT, &p, SIZE).unwrap();
        assert_eq!((lat, &posed), (lat2, &unposed));
        let m = &rig.meshes[0];
        let rest: Vec<[f32; 3]> = m.positions.iter().map(|q| lat.local(q.map(|v| v / UNIT))).collect();
        let (direct, skipped) = voxelise(&lat, &rest, &m.triangles);
        assert_eq!(skipped, 0);
        assert_eq!(posed, direct);
        assert!(posed.iter().filter(|&&s| s).count() > 1000);
        for q in rest {
            assert!(posed[lat.index(q.map(|v| v.floor() as i32)).unwrap()], "a rest vertex's voxel is not drawn");
        }
    }

    #[test]
    fn a_clip_frame_moves_what_its_bones_move_and_nothing_else() {
        // Bent, the root's part (short of the joint's blend) keeps its voxels; the tip's leave
        // where they stood. One lattice for both poses (round both bounds).
        let rig = rig();
        let boxes = rig.bone_boxes();
        let p = place();
        let (r0, r1) = (rows(&rig, 0.0), rows(&rig, 0.5));
        let (b0, b1) = (pose_bound(&boxes, &r0, UNIT), pose_bound(&boxes, &r1, UNIT));
        let mut bound = b0;
        grow(&mut bound, b1.0);
        grow(&mut bound, b1.1);
        let lat = Lattice::round(&bound, &p, SIZE).unwrap();
        let m = &rig.meshes[0];
        let at = |r: &[Rows]| {
            let pts: Vec<[f32; 3]> = skin(m, r, UNIT).into_iter().map(|q| lat.local(q)).collect();
            voxelise(&lat, &pts, &m.triangles).0
        };
        let (rest, bent) = (at(&r0), at(&r1));
        let root_end = world_m(&p, [HALF - BLEND, 0.0, 0.0])[0] - 2.0 * SIZE;
        let tip_start = world_m(&p, [HALF + BLEND, 0.0, 0.0])[0] + 2.0 * SIZE;
        let column = |i: usize| lat.origin()[0] + (i % lat.dims[0] as usize) as f32 * SIZE;
        let (mut kept, mut moved, mut tip_rest) = (0, 0, 0);
        for i in 0..lat.len() {
            let (x0, x1) = (column(i), column(i) + SIZE);
            if x1 < root_end {
                assert_eq!(rest[i], bent[i], "a root voxel at x {x0} changed");
                kept += usize::from(rest[i]);
            } else if x0 > tip_start && rest[i] {
                tip_rest += 1;
                moved += usize::from(!bent[i]);
            }
        }
        assert!(kept > 500, "{kept} root voxels compared");
        assert!(moved * 10 > tip_rest * 9, "{moved} of {tip_rest} tip voxels left their place");
    }
}
