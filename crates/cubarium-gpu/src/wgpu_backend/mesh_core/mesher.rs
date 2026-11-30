//! MESH-BAKEOFF's chunk mesher: greedy-merged faces per 16^3 chunk, all six sides, the ring
//! wrapped in x. Geometry only: a face is drawn where a terrain cell meets an open one, and
//! coplanar faces merge whatever their material, because the shading is the render core's,
//! evaluated per fragment from the face-local position (`shaders/mesh_shade.wgsl`), not
//! baked into the vertices. (The Godot crate's mesher merges by colour; this one does not
//! need to, so its quads are far larger.)
//!
//! Open and solid follow the core (`rcore.wgsl`'s `rcSolid`): above the world and outside it
//! in z is open, so the strip's cut front and back are drawn; below the floor counts as
//! solid, so the world's underside (which no camera above it sees) is not. On a torus
//! (WRAP-RENDER-MESH, [`Solid::with_wrap_z`]) z wraps as x does: the world has no front or back,
//! and a cell at `z = 0` meets the one at `z = d - 1`.
//!
//! MESH-GLYPHS: the volume's stamped plant and animal cells (logs, trunks, crowns, sprouts,
//! interim animals: `rcore.wgsl`'s `drawnCell`) get faces of their own, on every side that
//! does not meet terrain, after the chunk's terrain quads and marked [`GLYPH_FACE`]. Whether a
//! sample of one is drawn (the glyph's holes, the plant pass's dry cells, a soft mark) is the
//! raster's per-sample test (`mesh_raster.wgsl`, `rcGlyphOpaque`), so a ray through a hole
//! meets what lies behind it as the core's walk does: the next stamped cell's face toward it,
//! or terrain's. Each chunk also lists its stamped cells and the ones that may stop the sun
//! (RTX-APP's stop geometry), from the same CPU-side cells.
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

/// A face's `faces` entry carries this bit when it belongs to a stamped cell (the low three
/// bits are the face k).
pub const GLYPH_FACE: u32 = 8;

/// A cell's class bits ([`Solid`]): terrain; a stamped plant or animal cell; one that may
/// stop the sun (a stamped cell of a log, trunk, crown or interim animal).
pub const TERRAIN: u8 = 1;
pub const GLYPH: u8 = 2;
pub const STOP: u8 = 4;

// `crate::voxel`'s part classes, as `world.wgsl` reads them from a texel's r byte.
const TRUNK: u8 = 1;
const CROWN: u8 = 2;
const CROWN_HEART: u8 = 3;
const SPROUT: u8 = 4;
const ANIMAL_INTERIM: u8 = 5;
const LOG: u8 = 6;

/// The class of a voxel texel (`rgba8uint`): terrain when its material bits (`r & 3`) are set
/// (`world.wgsl`'s `solidV`); else stamped when its part (`r >> 2 & 7`) is one the core draws
/// as a glyph (`drawnCell`: a block part or a sprout), and a sun stopper when the part is one
/// `mesh_rtx.wgsl`'s `mrStops` looks at.
pub fn class_of(texel: [u8; 4]) -> u8 {
    let r = texel[0];
    if r & 3 != 0 {
        return TERRAIN;
    }
    match (r >> 2) & 7 {
        SPROUT => GLYPH,
        TRUNK | CROWN | CROWN_HEART | ANIMAL_INTERIM | LOG => GLYPH | STOP,
        _ => 0,
    }
}

/// A cell packed as the core's surface stores it: x | y << 12 | z << 21.
pub fn pack_cell(x: u32, y: u32, z: u32) -> u32 {
    x | (y << 12) | (z << 21)
}

/// Which cells are terrain, stamped or neither ([`class_of`]): one byte a cell, x fastest,
/// then y, then z (the volume's texture order).
#[derive(Clone, PartialEq)]
pub struct Solid {
    dims: [u32; 3],
    cells: Vec<u8>,
    /// MODELS-WORLD: cells (texture-order indices, sorted) read as open whatever their class,
    /// so the meshes leave them out: the cells a drawn building model stands in for.
    hidden: std::sync::Arc<[u32]>,
    /// The world wraps in z too (a torus): z round the world as x, no open front and back.
    wrap_z: bool,
}

impl Solid {
    /// All open.
    pub fn new(dims: [u32; 3]) -> Self {
        Self {
            dims,
            cells: vec![0; (dims[0] * dims[1] * dims[2]) as usize],
            hidden: std::sync::Arc::from([]),
            wrap_z: false,
        }
    }

    /// The same classes on a world that wraps in z too (`true`, a torus) or not.
    pub fn with_wrap_z(mut self, wrap_z: bool) -> Self {
        self.wrap_z = wrap_z;
        self
    }

    /// Whether z wraps (a torus).
    pub fn wrap_z(&self) -> bool {
        self.wrap_z
    }

    /// From the renderer's voxel volume read back (`rgba8uint` texels, `row_bytes` a row of x,
    /// `dims[1]` rows an image of z), classed by [`class_of`].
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
                    self.cells[at + x] = class_of([row[4 * x], 0, 0, 0]);
                }
            }
        }
    }

    /// From the CPU-side cells the volume is uploaded from (`cells`: one texel a cell, the
    /// volume's texture order; the sink's pack master), with no GPU read-back.
    pub fn from_cells(dims: [u32; 3], cells: &[[u8; 4]]) -> Self {
        let mut s = Self::new(dims);
        s.reload(cells, None);
        s
    }

    /// Class the cells of `boxes` (origin, extent; x may run past the ring's seam and wraps, z
    /// too on a torus), or of the whole world (`None`), afresh from `cells` (as [`Solid::from_cells`]), and
    /// return the chunks whose meshes that can change: each changed cell's own, and the
    /// neighbours across any chunk border it lies on ([`touching`]), sorted, once each.
    pub fn reload(&mut self, cells: &[[u8; 4]], boxes: Option<&[([u32; 3], [u32; 3])]>) -> Vec<[u32; 3]> {
        let [w, h, d] = self.dims;
        assert_eq!(cells.len(), self.cells.len(), "one texel a cell");
        let c = self.chunk_dims();
        let dims = self.dims;
        // Rows of x (one y and z) to class, and the chunk bits they set.
        let mut hit = vec![false; (c[0] * c[1] * c[2]) as usize];
        let wrap_z = self.wrap_z;
        let mark = |hit: &mut [bool], x: u32, y: u32, z: u32| {
            touching(dims, wrap_z, [x, y, z], |k| hit[((k[2] * c[1] + k[1]) * c[0] + k[0]) as usize] = true);
        };
        match boxes {
            None => {
                // The whole world, a z slab a thread.
                let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
                let per = (d as usize).div_ceil(threads).max(1);
                let plane = (w * h) as usize;
                let parts: Vec<Vec<[u32; 3]>> = std::thread::scope(|s| {
                    let jobs: Vec<_> = self
                        .cells
                        .chunks_mut(per * plane)
                        .zip(cells.chunks(per * plane))
                        .enumerate()
                        .map(|(j, (mine, src))| {
                            s.spawn(move || {
                                let mut changed = Vec::new();
                                for (i, (m, t)) in mine.iter_mut().zip(src).enumerate() {
                                    let v = class_of(*t);
                                    if *m != v {
                                        *m = v;
                                        let i = (j * per * plane + i) as u32;
                                        changed.push([i % w, (i / w) % h, i / (w * h)]);
                                    }
                                }
                                changed
                            })
                        })
                        .collect();
                    jobs.into_iter().map(|j| j.join().expect("class thread")).collect()
                });
                for [x, y, z] in parts.into_iter().flatten() {
                    mark(&mut hit, x, y, z);
                }
            }
            Some(boxes) => {
                for &(o, e) in boxes {
                    // z clipped to the strip; on a torus it may run past the seam and wraps, as x.
                    let zs: Vec<u32> = if wrap_z {
                        (0..e[2].min(d)).map(|dz| (o[2] + dz) % d).collect()
                    } else {
                        (o[2].min(d)..(o[2] + e[2]).min(d)).collect()
                    };
                    let (y0, y1) = (o[1].min(h), (o[1] + e[1]).min(h));
                    let len = e[0].min(w);
                    for z in zs {
                        for y in y0..y1 {
                            for dx in 0..len {
                                let x = (o[0] + dx) % w;
                                let i = self.index(x, y, z);
                                let v = class_of(cells[i]);
                                if self.cells[i] != v {
                                    self.cells[i] = v;
                                    mark(&mut hit, x, y, z);
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (i, _) in hit.iter().enumerate().filter(|(_, h)| **h) {
            let i = i as u32;
            out.push([i % c[0], (i / c[0]) % c[1], i / (c[0] * c[1])]);
        }
        out
    }

    /// RENDER-FEED: every cell's class given (texture order, as [`Solid::from_cells`]
    /// lays them), and the chunks whose meshes that can change, as [`Solid::reload`].
    pub fn set_all(&mut self, classes: Vec<u8>) -> Vec<[u32; 3]> {
        assert_eq!(classes.len(), self.cells.len(), "one class a cell");
        let c = self.chunk_dims();
        let (dims, wrap_z) = (self.dims, self.wrap_z);
        let mut hit = vec![false; (c[0] * c[1] * c[2]) as usize];
        let [w, h, _] = dims;
        for (i, (m, &v)) in self.cells.iter_mut().zip(&classes).enumerate() {
            if *m != v {
                *m = v;
                let i = i as u32;
                touching(dims, wrap_z, [i % w, (i / w) % h, i / (w * h)], |k| hit[((k[2] * c[1] + k[1]) * c[0] + k[0]) as usize] = true);
            }
        }
        Self::hit_chunks(&hit, c)
    }

    /// RENDER-FEED: the classes of `cells` (texture-order indices) set to `class` of each,
    /// and the chunks whose meshes that can change, as [`Solid::reload`].
    pub fn set_cells(&mut self, cells: &[u32], class: impl Fn(u32) -> u8) -> Vec<[u32; 3]> {
        let c = self.chunk_dims();
        let (dims, wrap_z) = (self.dims, self.wrap_z);
        let [w, h, _] = dims;
        let mut hit = vec![false; (c[0] * c[1] * c[2]) as usize];
        for &i in cells {
            let v = class(i);
            let m = &mut self.cells[i as usize];
            if *m != v {
                *m = v;
                touching(dims, wrap_z, [i % w, (i / w) % h, i / (w * h)], |k| hit[((k[2] * c[1] + k[1]) * c[0] + k[0]) as usize] = true);
            }
        }
        Self::hit_chunks(&hit, c)
    }

    fn hit_chunks(hit: &[bool], c: [u32; 3]) -> Vec<[u32; 3]> {
        hit.iter()
            .enumerate()
            .filter(|(_, h)| **h)
            .map(|(i, _)| {
                let i = i as u32;
                [i % c[0], (i / c[0]) % c[1], i / (c[0] * c[1])]
            })
            .collect()
    }

    pub fn dims(&self) -> [u32; 3] {
        self.dims
    }

    fn index(&self, x: u32, y: u32, z: u32) -> usize {
        ((z * self.dims[1] + y) * self.dims[0] + x) as usize
    }

    /// The class bits at cell (x round the ring; z round the world on a torus): below the
    /// floor terrain, above the world and (not a torus) outside it in z nothing.
    pub fn class(&self, x: i32, y: i32, z: i32) -> u8 {
        let [w, h, d] = self.dims.map(|v| v as i32);
        if y < 0 {
            return TERRAIN;
        }
        if y >= h || (!self.wrap_z && (z < 0 || z >= d)) {
            return 0;
        }
        let i = self.index(x.rem_euclid(w) as u32, y as u32, z.rem_euclid(d) as u32);
        if !self.hidden.is_empty() && self.hidden.binary_search(&(i as u32)).is_ok() {
            return 0;
        }
        self.cells[i]
    }

    /// MODELS-WORLD: the cells read as open (texture-order indices, sorted).
    pub fn hidden(&self) -> &std::sync::Arc<[u32]> {
        &self.hidden
    }

    /// MODELS-WORLD: read `cells` (texture-order indices, sorted, once each) as open from now
    /// on, and give the chunks whose meshes that can change: those touching a cell hidden
    /// before or now, not both.
    pub fn set_hidden(&mut self, cells: std::sync::Arc<[u32]>) -> Vec<[u32; 3]> {
        let c = self.chunk_dims();
        let (dims, wrap_z) = (self.dims, self.wrap_z);
        let [w, h, _] = dims;
        let mut hit = vec![false; (c[0] * c[1] * c[2]) as usize];
        let old = std::mem::replace(&mut self.hidden, cells);
        for &i in old.iter().filter(|i| self.hidden.binary_search(i).is_err()).chain(self.hidden.iter().filter(|i| old.binary_search(i).is_err())) {
            touching(dims, wrap_z, [i % w, (i / w) % h, i / (w * h)], |k| hit[((k[2] * c[1] + k[1]) * c[0] + k[0]) as usize] = true);
        }
        Self::hit_chunks(&hit, c)
    }

    /// The chunks touching any hidden cell.
    pub fn hidden_chunks(&self) -> Vec<[u32; 3]> {
        let c = self.chunk_dims();
        let (dims, wrap_z) = (self.dims, self.wrap_z);
        let [w, h, _] = dims;
        let mut hit = vec![false; (c[0] * c[1] * c[2]) as usize];
        for &i in self.hidden.iter() {
            touching(dims, wrap_z, [i % w, (i / w) % h, i / (w * h)], |k| hit[((k[2] * c[1] + k[1]) * c[0] + k[0]) as usize] = true);
        }
        Self::hit_chunks(&hit, c)
    }

    /// Terrain at cell (x round the ring).
    pub fn get(&self, x: i32, y: i32, z: i32) -> bool {
        self.class(x, y, z) & TERRAIN != 0
    }

    /// A stamped cell.
    pub fn glyph(&self, x: i32, y: i32, z: i32) -> bool {
        self.class(x, y, z) & GLYPH != 0
    }

    /// Make a cell terrain or open.
    pub fn set(&mut self, x: u32, y: u32, z: u32, solid: bool) {
        self.set_class(x, y, z, if solid { TERRAIN } else { 0 });
    }

    pub fn set_class(&mut self, x: u32, y: u32, z: u32, class: u8) {
        let i = self.index(x % self.dims[0], y, z);
        self.cells[i] = class;
    }

    /// The cell indices of box `(o, e)` in [`Self::reload`]'s order (x round the ring, z
    /// round a torus, clipped otherwise).
    fn box_indices(&self, (o, e): ([u32; 3], [u32; 3]), mut f: impl FnMut(usize)) {
        let [w, h, d] = self.dims;
        let zs: Vec<u32> = if self.wrap_z { (0..e[2].min(d)).map(|dz| (o[2] + dz) % d).collect() } else { (o[2].min(d)..(o[2] + e[2]).min(d)).collect() };
        let (y0, y1) = (o[1].min(h), (o[1] + e[1]).min(h));
        for z in zs {
            for y in y0..y1 {
                for dx in 0..e[0].min(w) {
                    f(self.index((o[0] + dx) % w, y, z));
                }
            }
        }
    }

    /// RF-SWITCH 4a: chunk `c`'s box (clipped to the world as [`Self::put_box`] clips it).
    pub fn chunk_box(c: [u32; 3]) -> ([u32; 3], [u32; 3]) {
        (c.map(|v| v * CHUNK), [CHUNK; 3])
    }

    /// RF-SWITCH 4a: the classes held in chunk `c`'s box, in [`Self::put_box`]'s order.
    pub fn chunk_classes(&self, c: [u32; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        self.box_indices(Self::chunk_box(c), |i| out.push(self.cells[i]));
        out
    }

    /// RB-UNTANGLE-4: the classes `cells` give box `b`, worked out without taking them in
    /// ([`Self::put_box`] takes them in later, at once).
    pub fn classes_of(&self, cells: &[[u8; 4]], b: ([u32; 3], [u32; 3])) -> Vec<u8> {
        assert_eq!(cells.len(), self.cells.len(), "one texel a cell");
        let mut out = Vec::new();
        self.box_indices(b, |i| out.push(class_of(cells[i])));
        out
    }

    /// RB-UNTANGLE-4: box `b`'s classes set to `classes` ([`Self::classes_of`]).
    pub fn put_box(&mut self, b: ([u32; 3], [u32; 3]), classes: &[u8]) {
        let mut idx = Vec::with_capacity(classes.len());
        self.box_indices(b, |i| idx.push(i));
        for (i, &c) in idx.into_iter().zip(classes) {
            self.cells[i] = c;
        }
    }

    /// Cells set (terrain or stamped).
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

/// One chunk's faces: four corners a quad (world voxels, lap 0) and each corner's face k
/// (| [`GLYPH_FACE`] for a stamped cell's): the terrain's quads first, then the stamped
/// cells' ([`ChunkMesh::glyphs`] of them). And the chunk's stamped cells and sun stoppers
/// ([`pack_cell`]), x fastest, then y, then z.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChunkMesh {
    pub positions: Vec<[f32; 3]>,
    pub faces: Vec<u32>,
    pub glyphs: usize,
    pub glyph_cells: Vec<u32>,
    pub stop_cells: Vec<u32>,
    /// RF-SWITCH 4a: the chunk's classes it was meshed from ([`Solid::chunk_classes`]), carried
    /// with a mesh made from classes given (the render feed's encoder, `MeshPrep::from_classes`):
    /// the receiver takes them in with the mesh, so its classes need no texels. `None` for a
    /// mesh of texels, whose classes come by their own boxes.
    pub classes: Option<Vec<u8>>,
}

impl ChunkMesh {
    /// Every quad, terrain and stamped.
    pub fn quads(&self) -> usize {
        self.positions.len() / 4
    }

    /// The terrain's quads (the first ones).
    pub fn terrain_quads(&self) -> usize {
        self.quads() - self.glyphs
    }

    /// A rectangle of faces of direction `k` on the plane `plane` of axis `a`, spanning
    /// `u0..u1` on axis (a+1)%3 and `v0..v1` on axis (a+2)%3, its corners wound counter-
    /// clockwise seen from outside (right-handed: the corner order's cross product is the
    /// outward normal).
    /// `face` is what its corners store: k, or k | [`GLYPH_FACE`].
    fn quad(&mut self, k: usize, face: u32, plane: u32, (u0, u1): (u32, u32), (v0, v1): (u32, u32)) {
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
        self.faces.extend_from_slice(&[face; 4]);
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

/// The chunks (in chunks) whose meshes a change to `cell` can alter: its own, and the one
/// across each chunk face it lies on (x round the ring; z round the world too on a torus,
/// `wrap_z`), as the faces it can show or hide are its own and its six neighbours'.
pub fn touching(dims: [u32; 3], wrap_z: bool, cell: [u32; 3], mut f: impl FnMut([u32; 3])) {
    let c = dims.map(|v| v.div_ceil(CHUNK));
    let own = cell.map(|v| v / CHUNK);
    f(own);
    for i in 0..3 {
        let (v, k, n) = (cell[i], own[i], c[i]);
        let wraps = i == 0 || (i == 2 && wrap_z);
        let mut other = own;
        if v % CHUNK == 0 && (k > 0 || wraps) && n > 1 {
            other[i] = if k > 0 { k - 1 } else { n - 1 };
            f(other);
        }
        if (v % CHUNK == CHUNK - 1 || v + 1 == dims[i]) && (k + 1 < n || wraps) && n > 1 {
            other[i] = if k + 1 < n { k + 1 } else { 0 };
            f(other);
        }
    }
}

/// The faces of chunk `at` (in chunks): the terrain's where a terrain cell meets a cell that
/// is not, then the stamped cells' where a stamped cell meets one that is not terrain.
pub fn mesh_chunk(solid: &Solid, at: [u32; 3]) -> ChunkMesh {
    let dims = solid.dims();
    let o = [at[0] * CHUNK, at[1] * CHUNK, at[2] * CHUNK];
    let size = [0, 1, 2].map(|i| CHUNK.min(dims[i] - o[i]));
    let mut out = ChunkMesh::default();
    // A chunk with no terrain and nothing stamped has no faces; one all terrain has faces
    // only on its outer layers.
    let (mut terrain, mut stamped) = (0usize, 0usize);
    for z in o[2]..o[2] + size[2] {
        for y in o[1]..o[1] + size[1] {
            for x in o[0]..o[0] + size[0] {
                let c = solid.cells[solid.index(x, y, z)];
                terrain += usize::from(c & TERRAIN != 0);
                if c & GLYPH != 0 {
                    stamped += 1;
                    out.glyph_cells.push(pack_cell(x, y, z));
                    if c & STOP != 0 {
                        out.stop_cells.push(pack_cell(x, y, z));
                    }
                }
            }
        }
    }
    if terrain == 0 && stamped == 0 {
        return out;
    }
    let full = terrain == (size[0] * size[1] * size[2]) as usize;
    let mut mask = [false; (CHUNK * CHUNK) as usize];
    let s = CHUNK as usize;
    for glyph in [false, true] {
        if (glyph && stamped == 0) || (!glyph && terrain == 0) {
            continue;
        }
        let before = out.quads();
        for (k, n) in NORMALS.iter().enumerate() {
            let a = n.iter().position(|&c| c != 0).unwrap();
            let (ua, va) = ((a + 1) % 3, (a + 2) % 3);
            let layers: Vec<u32> = if full && !glyph {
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
                        let own = if glyph { solid.glyph(c[0], c[1], c[2]) } else { solid.get(c[0], c[1], c[2]) };
                        let face = own && !solid.get(c[0] + n[0], c[1] + n[1], c[2] + n[2]);
                        mask[v as usize * s + u as usize] = face;
                        any |= face;
                    }
                }
                if !any {
                    continue;
                }
                let plane = o[a] + l + u32::from(n[a] > 0);
                let face = k as u32 | if glyph { GLYPH_FACE } else { 0 };
                greedy(&mut mask, s, size[ua] as usize, size[va] as usize, |u0, u1, v0, v1| {
                    out.quad(k, face, plane, (o[ua] + u0 as u32, o[ua] + u1 as u32), (o[va] + v0 as u32, o[va] + v1 as u32));
                });
            }
        }
        if glyph {
            out.glyphs = out.quads() - before;
        }
    }
    out
}

/// RTX-APP: the faces round chunk `at`'s sun stoppers (`cells`, its [`ChunkMesh::stop_cells`]):
/// every side of a stopper that does not meet another stopper, greedy-merged, four corners a
/// quad (world voxels, lap 0, wound as [`mesh_chunk`]'s). The hardware sun's second geometry:
/// a ray enters a run of stopping cells through one of these, and the shader walks the run
/// (`mesh_rtx.wgsl`'s `mrRun`), so no face lies between two stoppers. Built from the CPU-side
/// classes alone, a chunk at a time (no GPU classify, no read-back).
pub fn stop_faces(solid: &Solid, at: [u32; 3], cells: &[u32]) -> Vec<[f32; 3]> {
    if cells.is_empty() {
        return Vec::new();
    }
    let dims = solid.dims();
    let o = [at[0] * CHUNK, at[1] * CHUNK, at[2] * CHUNK];
    let size = [0, 1, 2].map(|i| CHUNK.min(dims[i] - o[i]));
    let stop = |c: [i32; 3]| solid.class(c[0], c[1], c[2]) & STOP != 0;
    let s = CHUNK as usize;
    let mut out = ChunkMesh::default();
    let mut layers = vec![[false; (CHUNK * CHUNK) as usize]; CHUNK as usize];
    let mut used = [false; CHUNK as usize];
    for (k, n) in NORMALS.iter().enumerate() {
        let a = n.iter().position(|&c| c != 0).unwrap();
        let (ua, va) = ((a + 1) % 3, (a + 2) % 3);
        for &packed in cells {
            let c = [packed & 0xFFF, (packed >> 12) & 0x1FF, packed >> 21];
            let ci = c.map(|v| v as i32);
            if stop([ci[0] + n[0], ci[1] + n[1], ci[2] + n[2]]) {
                continue;
            }
            let l = (c[a] - o[a]) as usize;
            layers[l][(c[va] - o[va]) as usize * s + (c[ua] - o[ua]) as usize] = true;
            used[l] = true;
        }
        for l in 0..size[a] as usize {
            if !std::mem::take(&mut used[l]) {
                continue;
            }
            let plane = o[a] + l as u32 + u32::from(n[a] > 0);
            greedy(&mut layers[l], s, size[ua] as usize, size[va] as usize, |u0, u1, v0, v1| {
                out.quad(k, k as u32, plane, (o[ua] + u0 as u32, o[ua] + u1 as u32), (o[va] + v0 as u32, o[va] + v1 as u32));
            });
        }
    }
    out.positions
}

/// The slicer's cut tops at visible top `top` (levels `top` and up hidden): a +y face on
/// every terrain or stamped cell of level `top - 1` that has terrain above it, which no chunk
/// mesh holds (the terrain's first, then the stamped cells', as a chunk's). Merged over the
/// whole layer.
pub fn cut_tops(solid: &Solid, top: u32) -> ChunkMesh {
    let [w, h, d] = solid.dims();
    let mut out = ChunkMesh::default();
    if top == 0 || top >= h {
        return out;
    }
    let (y, w_, d_) = (top as i32 - 1, w as usize, d as usize);
    for glyph in [false, true] {
        let before = out.quads();
        // Faces +y: axis 1, u along z ((1+1)%3 = 2), v along x: the mask transposed.
        let mut t = vec![false; w_ * d_];
        let mut any = false;
        for z in 0..d_ {
            for x in 0..w_ {
                let own = if glyph { solid.glyph(x as i32, y, z as i32) } else { solid.get(x as i32, y, z as i32) };
                let f = own && solid.get(x as i32, y + 1, z as i32);
                t[x * d_ + z] = f;
                any |= f;
            }
        }
        if !any {
            continue;
        }
        let face = 1 | if glyph { GLYPH_FACE } else { 0 };
        greedy(&mut t, d_, d_, w_, |u0, u1, v0, v1| {
            out.quad(1, face, top, (u0 as u32, u1 as u32), (v0 as u32, v1 as u32));
        });
        if glyph {
            out.glyphs = out.quads() - before;
        }
    }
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
    fn a_hidden_cell_leaves_the_meshes_and_the_floor_under_it_shows() {
        // A floor row and one cell standing on it, at a chunk's top border (y 15) so the cell
        // above it is in the next chunk.
        let mut s = Solid::new([16, 32, 16]);
        for x in 0..16 {
            for z in 0..16 {
                s.set(x, 14, z, true);
            }
        }
        s.set(4, 15, 4, true);
        let before = mesh_chunk(&s, [0, 0, 0]);
        let mut bare = s.clone();
        bare.set(4, 15, 4, false);
        let without = mesh_chunk(&bare, [0, 0, 0]);
        let index = (4 * 32 + 15) * 16 + 4;
        let mut chunks = s.set_hidden(std::sync::Arc::from([index]));
        chunks.sort();
        assert_eq!(chunks, vec![[0, 0, 0], [0, 1, 0]], "its own chunk and the one across its top");
        assert_eq!(s.class(4, 15, 4), 0, "a hidden cell reads as open");
        let after = mesh_chunk(&s, [0, 0, 0]);
        for k in 0..6 {
            assert_eq!(area(&after, k), area(&without, k), "side {k}: meshed as if the cell were open");
        }
        assert!(area(&before, 0) > area(&after, 0), "the hidden cell's own faces are gone");
        // The same list again changes nothing; clearing it brings the cell back.
        assert!(s.set_hidden(std::sync::Arc::from([index])).is_empty());
        assert_eq!(s.set_hidden(std::sync::Arc::from([])).len(), 2);
        assert_eq!(mesh_chunk(&s, [0, 0, 0]).quads(), before.quads());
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

    /// WRAP-RENDER-MESH: on a torus a cell at z = 0 meets the one at z = d - 1, as x's seam
    /// joins (no faces between the two); on a ring both still face the open front and back.
    #[test]
    fn a_torus_seam_joins_chunks_across_z_and_a_ring_keeps_its_front_and_back() {
        let mut ring = Solid::new([16, 16, 40]);
        ring.set(3, 3, 0, true);
        ring.set(3, 3, 39, true);
        let torus = ring.clone().with_wrap_z(true);
        for (s, seam) in [(&ring, 1.0), (&torus, 0.0)] {
            let (first, last) = (mesh_chunk(s, [0, 0, 0]), mesh_chunk(s, [0, 0, 2]));
            assert_eq!(area(&first, 0), seam, "cell z 0's face toward -z (torus: {})", s.wrap_z());
            assert_eq!(area(&last, 2), seam, "cell z 39's face toward +z (torus: {})", s.wrap_z());
            assert_eq!(area(&first, 2) + area(&last, 0), 2.0, "the faces away from the seam stay");
        }
    }

    #[test]
    fn on_a_torus_a_seam_cell_touches_the_chunk_across_z() {
        let all = |wrap_z, cell| {
            let mut v = Vec::new();
            touching([16, 16, 40], wrap_z, cell, |c| v.push(c));
            v.sort();
            v
        };
        assert_eq!(all(false, [5, 5, 0]), vec![[0, 0, 0]]);
        assert_eq!(all(true, [5, 5, 0]), vec![[0, 0, 0], [0, 0, 2]]);
        // z 39 is the last cell of a part chunk (40 = 2 x 16 + 8): it meets z 0.
        assert_eq!(all(false, [5, 5, 39]), vec![[0, 0, 2]]);
        assert_eq!(all(true, [5, 5, 39]), vec![[0, 0, 0], [0, 0, 2]]);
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

    fn texel(material: u8, part: u8) -> [u8; 4] {
        [material | (part << 2), 0, 0, 0]
    }

    #[test]
    fn texels_class_as_the_core_draws_them() {
        assert_eq!(class_of(texel(2, 0)), TERRAIN);
        assert_eq!(class_of(texel(1, LOG)), TERRAIN, "terrain wins over a part");
        assert_eq!(class_of(texel(0, 0)), 0);
        assert_eq!(class_of(texel(0, SPROUT)), GLYPH);
        for part in [TRUNK, CROWN, CROWN_HEART, ANIMAL_INTERIM, LOG] {
            assert_eq!(class_of(texel(0, part)), GLYPH | STOP, "part {part}");
        }
        assert_eq!(class_of(texel(0, 7)), 0, "a floor mark is not drawn");
    }

    #[test]
    fn a_stamped_cell_on_the_ground_has_its_own_faces_after_the_terrains() {
        let mut s = Solid::new([16, 16, 16]);
        for z in 0..16 {
            for x in 0..16 {
                s.set(x, 0, z, true);
            }
        }
        s.set_class(5, 1, 5, GLYPH | STOP);
        let m = mesh_chunk(&s, [0, 0, 0]);
        // Terrain: the floor's top (whole: the stamped cell is not terrain), front and back.
        assert_eq!(m.terrain_quads(), 3);
        assert_eq!(area(&m, 1), 256.0);
        // Stamped: five faces (none down onto the floor), each marked and after the terrain's.
        assert_eq!(m.glyphs, 5);
        let (t, g) = m.faces.split_at(m.terrain_quads() * 4);
        assert!(t.iter().all(|f| f & GLYPH_FACE == 0));
        assert!(g.iter().all(|f| f & GLYPH_FACE != 0));
        let ks: Vec<u32> = g.chunks_exact(4).map(|f| f[0] & 7).collect();
        assert!(!ks.contains(&5), "no bottom onto terrain");
        assert_eq!(m.glyph_cells, vec![pack_cell(5, 1, 5)]);
        assert_eq!(m.stop_cells, vec![pack_cell(5, 1, 5)]);
    }

    #[test]
    fn stamped_neighbours_face_each_other_both_ways() {
        let mut s = Solid::new([16, 16, 16]);
        s.set_class(3, 4, 3, GLYPH);
        s.set_class(4, 4, 3, GLYPH | STOP);
        let m = mesh_chunk(&s, [0, 0, 0]);
        // A ray through one's hole meets the other's face: the shared plane x = 4 carries a -x
        // and a +x face; every other side of the pair is open.
        let at_seam = |k: u32| {
            m.positions
                .chunks_exact(4)
                .zip(m.faces.chunks_exact(4))
                .filter(|(p, f)| f[0] == (k | GLYPH_FACE) && p.iter().all(|c| c[0] == 4.0))
                .count()
        };
        assert_eq!(at_seam(3), 1);
        assert_eq!(at_seam(4), 1);
        // The pair's outside merges per side (top, bottom, front, back, two ends): 6, and 2 inside.
        assert_eq!(m.glyphs, 8);
        assert_eq!(m.terrain_quads(), 0);
        assert_eq!(m.stop_cells, vec![pack_cell(4, 4, 3)]);
    }

    #[test]
    fn cut_tops_cover_stamped_cells_under_terrain() {
        let mut s = Solid::new([8, 8, 8]);
        s.set_class(2, 2, 2, GLYPH);
        s.set(2, 3, 2, true);
        s.set_class(5, 2, 5, GLYPH);
        let m = cut_tops(&s, 3);
        assert_eq!((m.terrain_quads(), m.glyphs), (0, 1));
        assert!(m.positions.iter().all(|p| p[1] == 3.0));
        assert_eq!(m.faces[0], 1 | GLYPH_FACE);
    }

    #[test]
    fn touching_names_the_neighbours_across_borders_and_the_seam() {
        // A one-chunk ring is its own neighbour: named once.
        let mut one = Vec::new();
        touching([16, 16, 16], false, [0, 0, 0], |c| one.push(c));
        assert_eq!(one, vec![[0, 0, 0]]);
        let all = |dims, cell| {
            let mut v = Vec::new();
            touching(dims, false, cell, |c| v.push(c));
            v.sort();
            v
        };
        assert_eq!(all([64, 32, 32], [5, 5, 5]), vec![[0, 0, 0]]);
        // x = 0 wraps to the last chunk; y = 15 also needs the chunk above (no corner chunk:
        // no face of a neighbour of the cell lies there).
        assert_eq!(all([64, 32, 32], [0, 15, 3]), vec![[0, 0, 0], [0, 1, 0], [3, 0, 0]]);
        // A ring whose width is not a whole number of chunks: its last cell meets cell 0.
        assert_eq!(all([40, 16, 16], [39, 3, 3]), vec![[0, 0, 0], [2, 0, 0]]);
    }

    /// Quads of `positions` (four corners a quad) and their total area.
    fn quads_area(positions: &[[f32; 3]]) -> (usize, f32) {
        let area: f32 = positions
            .chunks_exact(4)
            .map(|p| {
                let e1 = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
                let e2 = [p[3][0] - p[0][0], p[3][1] - p[0][1], p[3][2] - p[0][2]];
                let c = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt()
            })
            .sum();
        (positions.len() / 4, area)
    }

    #[test]
    fn stop_faces_wrap_each_run_of_stoppers_once() {
        let mut s = Solid::new([32, 32, 32]);
        // A lone stopper: its six sides.
        s.set_class(3, 3, 3, GLYPH | STOP);
        let m = mesh_chunk(&s, [0, 0, 0]);
        assert_eq!(quads_area(&stop_faces(&s, [0, 0, 0], &m.stop_cells)), (6, 6.0));
        // Two stoppers side by side: no face between them, the rest merged.
        s.set_class(4, 3, 3, GLYPH | STOP);
        let m = mesh_chunk(&s, [0, 0, 0]);
        assert_eq!(quads_area(&stop_faces(&s, [0, 0, 0], &m.stop_cells)), (6, 10.0));
        // A sprout (stamped, not a stopper) and terrain beside: the stopper's sides toward
        // them are faces still.
        s.set_class(5, 3, 3, GLYPH);
        s.set_class(3, 2, 3, TERRAIN);
        let m = mesh_chunk(&s, [0, 0, 0]);
        assert_eq!(quads_area(&stop_faces(&s, [0, 0, 0], &m.stop_cells)).1, 10.0);
        // Across a chunk border: each chunk faces its own stoppers only, and not the side
        // toward the other's.
        let mut s = Solid::new([32, 32, 32]);
        s.set_class(15, 3, 3, GLYPH | STOP);
        s.set_class(16, 3, 3, GLYPH | STOP);
        let (a, b) = (mesh_chunk(&s, [0, 0, 0]), mesh_chunk(&s, [1, 0, 0]));
        assert_eq!(quads_area(&stop_faces(&s, [0, 0, 0], &a.stop_cells)), (5, 5.0));
        assert_eq!(quads_area(&stop_faces(&s, [1, 0, 0], &b.stop_cells)), (5, 5.0));
        // Round the ring's seam: cell 31 meets cell 0.
        let mut s = Solid::new([32, 32, 32]);
        s.set_class(0, 3, 3, GLYPH | STOP);
        s.set_class(31, 3, 3, GLYPH | STOP);
        let a = mesh_chunk(&s, [0, 0, 0]);
        assert_eq!(quads_area(&stop_faces(&s, [0, 0, 0], &a.stop_cells)), (5, 5.0));
        assert!(stop_faces(&s, [0, 1, 0], &[]).is_empty());
    }

    /// Every chunk's mesh.
    fn meshes(s: &Solid) -> Vec<ChunkMesh> {
        let c = s.chunk_dims();
        let mut out = Vec::new();
        for z in 0..c[2] {
            for y in 0..c[1] {
                for x in 0..c[0] {
                    out.push(mesh_chunk(s, [x, y, z]));
                }
            }
        }
        out
    }

    #[test]
    fn a_reload_names_every_chunk_whose_mesh_changed_and_matches_a_fresh_class() {
        let dims = [40u32, 20, 33];
        let n = (dims[0] * dims[1] * dims[2]) as usize;
        // A floor two cells deep with a few stamped cells on it.
        let mut cells = vec![[0u8; 4]; n];
        let idx = |x: u32, y: u32, z: u32| ((z * dims[1] + y) * dims[0] + x) as usize;
        for z in 0..dims[2] {
            for x in 0..dims[0] {
                cells[idx(x, 0, z)] = texel(1, 0);
                cells[idx(x, 1, z)] = texel(3, 0);
            }
        }
        cells[idx(16, 2, 16)] = texel(0, LOG);
        let mut s = Solid::from_cells(dims, &cells);
        let before = meshes(&s);
        // Edits on chunk borders, across the seam, and a part change that keeps the class.
        let edits = [
            ((0, 1, 15), texel(0, 0)),
            ((39, 2, 0), texel(0, SPROUT)),
            ((16, 2, 16), texel(0, TRUNK)),
            ((15, 2, 16), texel(0, CROWN)),
            ((20, 1, 32), texel(0, 0)),
        ];
        for ((x, y, z), t) in edits {
            cells[idx(x, y, z)] = t;
        }
        let mut whole = s.clone();
        let named = s.reload(&cells, Some(&[([39, 0, 0], [2, 20, 33]), ([15, 0, 15], [2, 20, 2]), ([20, 0, 32], [1, 20, 1])]));
        assert!(s == Solid::from_cells(dims, &cells), "the boxes reload what changed");
        assert_eq!(whole.reload(&cells, None), named, "the whole world's reload names the same chunks");
        let after = meshes(&s);
        let c = s.chunk_dims();
        for (i, (a, b)) in before.iter().zip(&after).enumerate() {
            let i = i as u32;
            let at = [i % c[0], (i / c[0]) % c[1], i / (c[0] * c[1])];
            if a != b {
                assert!(named.contains(&at), "chunk {at:?} changed but was not named");
            }
        }
        // A part change that keeps the class (the shader reads the part) names nothing.
        cells[idx(16, 2, 16)] = texel(0, LOG);
        assert!(s.reload(&cells, Some(&[([16, 2, 16], [1, 1, 1])])).is_empty());
    }
}

impl Solid {
    /// Visit retained CPU containers; GPU/driver allocations are excluded.
    pub fn cpu_heap_bytes(&self, path: &str, visit: &mut crate::memory::Visitor<'_>) {
        crate::memory::vec(visit, &format!("{path}.cells"), &self.cells);
    }
}
