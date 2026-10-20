//! MESH-BAKEOFF's chunk mesher: greedy-merged faces per 16^3 chunk, all six sides, the ring
//! wrapped in x. Geometry only: a face is drawn where a terrain cell meets an open one, and
//! coplanar faces merge whatever their material, because the shading is the render core's,
//! evaluated per fragment from the face-local position (`shaders/mesh_shade.wgsl`), not
//! baked into the vertices. (The Godot crate's mesher merges by colour; this one does not
//! need to, so its quads are far larger.)
//!
//! Open and solid follow the core (`rcore.wgsl`'s `rcSolid`): above the world and outside it
//! in z is open, so the strip's cut front and back are drawn; below the floor counts as
//! solid, so the world's underside (which no camera above it sees) is not.
//!
//! Layout, for the hardware ray-tracing follow-on: a chunk's mesh is `positions`
//! (Float32x3, world voxels, ring lap 0) four a quad, with one face index (`k`, the core's
//! numbering) a vertex beside them, and the shared quad index pattern (0 1 2 0 2 3 + 4q), so
//! a per-chunk BLAS is the chunk's vertex range over that one index buffer.
#![forbid(unsafe_code)]

/// Cells along a chunk's edge.
pub const CHUNK: u32 = 16;

/// The face directions in the core's surface numbering (`rcore.wgsl`: 0 -z front, 1 +y top,
/// 2 +z back, 3 -x, 4 +x, 5 -y bottom).
pub const NORMALS: [[i32; 3]; 6] = [[0, 0, -1], [0, 1, 0], [0, 0, 1], [-1, 0, 0], [1, 0, 0], [0, -1, 0]];

/// Which cells are terrain: one byte a cell, x fastest, then y, then z.
#[derive(Clone)]
pub struct Solid {
    dims: [u32; 3],
    cells: Vec<u8>,
}

impl Solid {
    /// All open.
    pub fn new(dims: [u32; 3]) -> Self {
        Self {
            dims,
            cells: vec![0; (dims[0] * dims[1] * dims[2]) as usize],
        }
    }

    /// From the renderer's voxel volume read back (`rgba8uint` texels, `row_bytes` a row of x,
    /// `dims[1]` rows an image of z): a cell is terrain when its material bits (`r & 3`) are
    /// set (`world.wgsl`'s `solidV`).
    pub fn from_volume(dims: [u32; 3], bytes: &[u8], row_bytes: usize) -> Self {
        let mut s = Self::new(dims);
        s.load_region([0, 0, 0], dims, bytes, row_bytes);
        s
    }

    /// The box at `origin` of `extent` cells from a read back like [`Solid::from_volume`]'s.
    pub fn load_region(&mut self, origin: [u32; 3], extent: [u32; 3], bytes: &[u8], row_bytes: usize) {
        let [w, h, d] = extent.map(|v| v as usize);
        for z in 0..d {
            for y in 0..h {
                let row = &bytes[(z * h + y) * row_bytes..][..w * 4];
                let at = self.index(origin[0], origin[1] + y as u32, origin[2] + z as u32);
                for x in 0..w {
                    self.cells[at + x] = u8::from(row[4 * x] & 3 != 0);
                }
            }
        }
    }

    pub fn dims(&self) -> [u32; 3] {
        self.dims
    }

    fn index(&self, x: u32, y: u32, z: u32) -> usize {
        ((z * self.dims[1] + y) * self.dims[0] + x) as usize
    }

    /// Terrain at cell (x round the ring).
    pub fn get(&self, x: i32, y: i32, z: i32) -> bool {
        let [w, h, d] = self.dims.map(|v| v as i32);
        if y < 0 {
            return true;
        }
        if y >= h || z < 0 || z >= d {
            return false;
        }
        self.cells[self.index(x.rem_euclid(w) as u32, y as u32, z as u32)] != 0
    }

    pub fn set(&mut self, x: u32, y: u32, z: u32, solid: bool) {
        let i = self.index(x % self.dims[0], y, z);
        self.cells[i] = u8::from(solid);
    }

    /// Cells set.
    pub fn count(&self) -> usize {
        self.cells.iter().filter(|&&c| c != 0).count()
    }

    /// Chunks along each axis.
    pub fn chunk_dims(&self) -> [u32; 3] {
        self.dims.map(|v| v.div_ceil(CHUNK))
    }

    /// The chunks (x, y, z in chunks) holding a cell that differs between this and `other`
    /// (the same size).
    pub fn changed_chunks(&self, other: &Solid) -> Vec<[u32; 3]> {
        assert_eq!(self.dims, other.dims, "two worlds of one size");
        let [w, h, _] = self.dims;
        let c = self.chunk_dims();
        let mut hit = vec![false; (c[0] * c[1] * c[2]) as usize];
        for (row, (a, b)) in self.cells.chunks_exact(w as usize).zip(other.cells.chunks_exact(w as usize)).enumerate() {
            if a == b {
                continue;
            }
            let (y, z) = (row as u32 % h, row as u32 / h);
            for x in (0..w).filter(|&x| a[x as usize] != b[x as usize]) {
                hit[(((z / CHUNK) * c[1] + y / CHUNK) * c[0] + x / CHUNK) as usize] = true;
            }
        }
        let mut out = Vec::new();
        for (i, _) in hit.iter().enumerate().filter(|(_, h)| **h) {
            let i = i as u32;
            out.push([i % c[0], (i / c[0]) % c[1], i / (c[0] * c[1])]);
        }
        out
    }
}

/// One chunk's faces: four corners a quad (world voxels, lap 0) and each corner's face k.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChunkMesh {
    pub positions: Vec<[f32; 3]>,
    pub faces: Vec<u32>,
}

impl ChunkMesh {
    pub fn quads(&self) -> usize {
        self.positions.len() / 4
    }

    /// A rectangle of faces of direction `k` on the plane `plane` of axis `a`, spanning
    /// `u0..u1` on axis (a+1)%3 and `v0..v1` on axis (a+2)%3, its corners wound counter-
    /// clockwise seen from outside (right-handed: the corner order's cross product is the
    /// outward normal).
    fn quad(&mut self, k: usize, plane: u32, (u0, u1): (u32, u32), (v0, v1): (u32, u32)) {
        let n = NORMALS[k];
        let a = n.iter().position(|&c| c != 0).unwrap();
        let (ua, va) = ((a + 1) % 3, (a + 2) % 3);
        let at = |u: u32, v: u32| {
            let mut p = [0.0f32; 3];
            p[a] = plane as f32;
            p[ua] = u as f32;
            p[va] = v as f32;
            p
        };
        // e_ua x e_va = +e_a for the cyclic pair, so this order faces +a.
        let mut corners = [at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)];
        if n[a] < 0 {
            corners = [corners[0], corners[3], corners[2], corners[1]];
        }
        self.positions.extend_from_slice(&corners);
        self.faces.extend_from_slice(&[k as u32; 4]);
    }
}

/// Merge the set cells of an `nu` x `nv` mask (row stride `CHUNK`, or `stride`) into
/// rectangles, row by row: each grows along u, then along v while the whole run is set.
/// Calls `emit(u0, u1, v0, v1)` for each and clears the mask.
pub fn greedy(mask: &mut [bool], stride: usize, nu: usize, nv: usize, mut emit: impl FnMut(usize, usize, usize, usize)) {
    for v in 0..nv {
        let mut u = 0;
        while u < nu {
            if !mask[v * stride + u] {
                u += 1;
                continue;
            }
            let mut w = 1;
            while u + w < nu && mask[v * stride + u + w] {
                w += 1;
            }
            let mut h = 1;
            'grow: while v + h < nv {
                for i in 0..w {
                    if !mask[(v + h) * stride + u + i] {
                        break 'grow;
                    }
                }
                h += 1;
            }
            for j in 0..h {
                mask[(v + j) * stride + u..(v + j) * stride + u + w].fill(false);
            }
            emit(u, u + w, v, v + h);
            u += w;
        }
    }
}

/// The faces of chunk `at` (in chunks).
pub fn mesh_chunk(solid: &Solid, at: [u32; 3]) -> ChunkMesh {
    let dims = solid.dims();
    let o = [at[0] * CHUNK, at[1] * CHUNK, at[2] * CHUNK];
    let size = [0, 1, 2].map(|i| CHUNK.min(dims[i] - o[i]));
    let mut out = ChunkMesh::default();
    // A chunk with no terrain has no faces; one all terrain has faces only on its outer layers.
    let mut count = 0usize;
    for z in o[2]..o[2] + size[2] {
        for y in o[1]..o[1] + size[1] {
            for x in o[0]..o[0] + size[0] {
                count += usize::from(solid.cells[solid.index(x, y, z)]);
            }
        }
    }
    if count == 0 {
        return out;
    }
    let full = count == (size[0] * size[1] * size[2]) as usize;
    let mut mask = [false; (CHUNK * CHUNK) as usize];
    let s = CHUNK as usize;
    for (k, n) in NORMALS.iter().enumerate() {
        let a = n.iter().position(|&c| c != 0).unwrap();
        let (ua, va) = ((a + 1) % 3, (a + 2) % 3);
        let layers: Vec<u32> = if full {
            vec![if n[a] > 0 { size[a] - 1 } else { 0 }]
        } else {
            (0..size[a]).collect()
        };
        for l in layers {
            let mut any = false;
            for v in 0..size[va] {
                for u in 0..size[ua] {
                    let mut c = [0i32; 3];
                    c[a] = (o[a] + l) as i32;
                    c[ua] = (o[ua] + u) as i32;
                    c[va] = (o[va] + v) as i32;
                    let face = solid.get(c[0], c[1], c[2]) && !solid.get(c[0] + n[0], c[1] + n[1], c[2] + n[2]);
                    mask[v as usize * s + u as usize] = face;
                    any |= face;
                }
            }
            if !any {
                continue;
            }
            let plane = o[a] + l + u32::from(n[a] > 0);
            greedy(&mut mask, s, size[ua] as usize, size[va] as usize, |u0, u1, v0, v1| {
                out.quad(k, plane, (o[ua] + u0 as u32, o[ua] + u1 as u32), (o[va] + v0 as u32, o[va] + v1 as u32));
            });
        }
    }
    out
}

/// The slicer's cut tops at visible top `top` (levels `top` and up hidden): a +y face on
/// every terrain cell of level `top - 1` that has terrain above it, which no chunk mesh
/// holds. Merged over the whole layer.
pub fn cut_tops(solid: &Solid, top: u32) -> ChunkMesh {
    let [w, h, d] = solid.dims();
    let mut out = ChunkMesh::default();
    if top == 0 || top >= h {
        return out;
    }
    let (y, w_, d_) = (top as i32 - 1, w as usize, d as usize);
    let mut mask = vec![false; w_ * d_];
    for z in 0..d_ {
        for x in 0..w_ {
            mask[z * w_ + x] = solid.get(x as i32, y, z as i32) && solid.get(x as i32, y + 1, z as i32);
        }
    }
    // Faces +y: axis 1, u along z ((1+1)%3 = 2), v along x. Walk the mask transposed.
    let mut t = vec![false; w_ * d_];
    for z in 0..d_ {
        for x in 0..w_ {
            t[x * d_ + z] = mask[z * w_ + x];
        }
    }
    greedy(&mut t, d_, d_, w_, |u0, u1, v0, v1| {
        out.quad(1, top, (u0 as u32, u1 as u32), (v0 as u32, v1 as u32));
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(m: &ChunkMesh, k: u32) -> f32 {
        m.positions
            .chunks_exact(4)
            .zip(m.faces.chunks_exact(4))
            .filter(|(_, f)| f[0] == k)
            .map(|(p, _)| {
                let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
                let e2 = [p[3][0] - p[0][0], p[3][1] - p[0][1], p[3][2] - p[0][2]];
                let c = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                // The winding: the corner order's cross product is the outward normal.
                let n = NORMALS[k as usize];
                c[0] * n[0] as f32 + c[1] * n[1] as f32 + c[2] * n[2] as f32
            })
            .sum()
    }

    #[test]
    fn changed_chunks_names_the_chunks_holding_changed_cells() {
        let a = Solid::new([40, 20, 33]);
        let mut b = a.clone();
        assert!(a.changed_chunks(&b).is_empty());
        b.set(17, 3, 32, true);
        b.set(39, 19, 0, true);
        let mut got = a.changed_chunks(&b);
        got.sort();
        assert_eq!(got, vec![[1, 0, 2], [2, 1, 0]]);
    }

    #[test]
    fn a_lone_block_has_six_faces_facing_out() {
        let mut s = Solid::new([16, 16, 16]);
        for (x, y, z) in [(4, 2, 4), (5, 2, 4), (4, 2, 5), (5, 2, 5)] {
            s.set(x, y, z, true);
        }
        let m = mesh_chunk(&s, [0, 0, 0]);
        // A 2x1x2 block off the floor: four sides, a top and a bottom, one merged quad each.
        assert_eq!(m.quads(), 6);
        for k in 0..6 {
            let want = if k == 1 || k == 5 { 4.0 } else { 2.0 };
            assert_eq!(area(&m, k), want, "face {k}");
        }
    }

    #[test]
    fn the_floor_has_no_underside_and_a_flat_layer_is_one_quad() {
        let mut s = Solid::new([16, 4, 16]);
        for z in 0..16 {
            for x in 0..16 {
                s.set(x, 0, z, true);
            }
        }
        let m = mesh_chunk(&s, [0, 0, 0]);
        assert_eq!(area(&m, 1), 256.0);
        assert_eq!(area(&m, 5), 0.0);
        // x wraps: no -x / +x faces on a ring one chunk round; z is open at both cuts.
        assert_eq!(area(&m, 3) + area(&m, 4), 0.0);
        assert_eq!(area(&m, 0), 16.0);
        assert_eq!(area(&m, 2), 16.0);
        assert_eq!(m.quads(), 3);
    }

    #[test]
    fn the_ring_seam_joins_chunks_across_x() {
        let mut s = Solid::new([32, 16, 16]);
        s.set(0, 3, 3, true);
        s.set(31, 3, 3, true);
        let first = mesh_chunk(&s, [0, 0, 0]);
        let last = mesh_chunk(&s, [1, 0, 0]);
        assert_eq!(area(&first, 3), 0.0, "cell 0's -x neighbour is cell 31 across the seam");
        assert_eq!(area(&last, 4), 0.0);
        assert_eq!(area(&first, 4) + area(&last, 3), 2.0);
    }

    #[test]
    fn a_full_chunk_meshes_only_what_meets_air() {
        let mut s = Solid::new([16, 32, 16]);
        for z in 0..16 {
            for y in 0..16 {
                for x in 0..16 {
                    s.set(x, y, z, true);
                }
            }
        }
        let m = mesh_chunk(&s, [0, 0, 0]);
        assert_eq!(area(&m, 1), 256.0);
        assert_eq!(area(&m, 0) + area(&m, 2), 512.0);
        assert_eq!(m.quads(), 3);
        assert!(mesh_chunk(&s, [0, 1, 0]).positions.is_empty());
    }

    #[test]
    fn cut_tops_cover_terrain_under_terrain() {
        let mut s = Solid::new([8, 8, 8]);
        for y in 0..4 {
            s.set(2, y, 2, true);
        }
        s.set(5, 2, 5, true);
        let m = cut_tops(&s, 3);
        assert_eq!(m.quads(), 1);
        assert!(m.positions.iter().all(|p| p[1] == 3.0));
        assert_eq!(area(&m, 1), 1.0);
    }

    #[test]
    fn greedy_covers_every_set_cell_once() {
        let pattern = [0b1110_0111u8, 0b1110_0110, 0b0000_0110, 0b1111_1111];
        let mut mask: Vec<bool> = pattern.iter().flat_map(|r| (0..8).map(move |i| r >> i & 1 == 1)).collect();
        let want = mask.clone();
        let mut got = vec![0u8; 32];
        greedy(&mut mask, 8, 8, 4, |u0, u1, v0, v1| {
            for v in v0..v1 {
                for u in u0..u1 {
                    got[v * 8 + u] += 1;
                }
            }
        });
        for (g, w) in got.iter().zip(&want) {
            assert_eq!(*g, u8::from(*w));
        }
    }
}
