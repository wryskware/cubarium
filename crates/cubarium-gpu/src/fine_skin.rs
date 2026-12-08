//! FINE-RIG trial, **Arm SKIN (bending voxels)**, the CPU side (no device). A rigged model
//! ([`crate::frig`]) becomes a fine level chain ([`crate::fine::Model`]) whose every voxel carries
//! up to four bone weights from the mesh's skin; the fine pass (`shaders/rcore_fine.wgsl`,
//! `fineSkin`) moves each voxel's middle by linear blend skinning every frame, turns its cube by
//! the blend's rotation, and widens its faces where the bones pull apart. [`skin_voxel`] and
//! [`face_corners`] are the shader's sums on the CPU (the tests' reference).
//!
//! - **Voxels from the mesh** ([`voxelise`]): the rest mesh at the finest voxel by today's bake
//!   rule (a voxel set when its middle is within half a voxel of the surface; the inside by a
//!   flood from outside). A surface voxel takes the colour and weights of the nearest point of
//!   the nearest triangle (barycentric over its corners); an inside voxel those of the nearest
//!   surface voxel (a breadth-first spread).
//! - **The lattice** is anchored at the rig's origin (the model frame's 0, feet on y = 0), so
//!   every level's floor is a voxel plane and the levels line up as [`crate::fine`] says.
//! - **The chain**: each coarser voxel's weights are its children's, each child counted by its
//!   cover, summed by bone, the four heaviest kept and renormalised.
//! - **Widening**: a voxel's faces grow in their own plane (never outward, so a silhouette keeps
//!   its place) by `1 + gaps`, where `gaps` is how far, in voxel edges, the voxel's neighbours can
//!   move apart this frame to first order: `sum_k |grad w_k| * |M_k c - c'|` over its bones `k`
//!   (`grad w_k` its weight's gradient over the lattice, stored a byte a bone, `M_k c` where bone
//!   `k` alone would carry its middle and `c'` where the blend does), held under
//!   [`GROW_MAX`]. At rest, and wherever one bone holds a voxel, the bones agree and nothing
//!   grows: the arm at rest draws the rest model exactly.
//! - **Backing faces**: as today's rigid pass keeps the faces between bones, a skinned level
//!   keeps the faces between a skin voxel (depth [`BACKING`]) and a neighbour whose weights
//!   differ, so what a bend still opens shows the voxel under the skin, never the body's inside.
//!   The two-bone test needs both: widening alone or backing alone leaves rays through a 90°
//!   bend that meet no face before the body.
#![forbid(unsafe_code)]

use std::collections::{HashMap, VecDeque};

use anyhow::{Result, ensure};

use crate::fine::{Colour, Fill, Grid, Level, Model, ModelSpec};
use crate::frig::{Mesh, Rig, Rows};

/// The most a face widens: `1 + GROW_MAX` times its edge (`rcore_fine.wgsl`'s `SKIN_GROW_MAX`).
pub const GROW_MAX: f32 = 1.0;

/// A voxel's influences: up to four (bone, weight) pairs, heaviest first, weights summing to 1.
pub type Influences = [(u8, f32); 4];

/// The four heaviest of `(bone, weight)` sums, renormalised.
fn heaviest4(pairs: &mut Vec<(u8, f32)>) -> Influences {
    pairs.sort_by_key(|p| p.0);
    let mut sums: Vec<(u8, f32)> = Vec::new();
    for &(b, w) in pairs.iter() {
        match sums.last_mut() {
            Some(s) if s.0 == b => s.1 += w,
            _ => sums.push((b, w)),
        }
    }
    sums.retain(|s| s.1 > 0.0);
    sums.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    sums.truncate(4);
    let total: f32 = sums.iter().map(|s| s.1).sum();
    let mut out = [(0u8, 0.0f32); 4];
    for (o, s) in out.iter_mut().zip(&sums) {
        *o = (s.0, if total > 0.0 { s.1 / total } else { 0.0 });
    }
    if total <= 0.0 {
        out[0] = (0, 1.0);
    }
    out
}

/// Weights as bytes summing to 255 (largest remainders), in the same order.
pub fn quantise(inf: &Influences) -> [u8; 4] {
    let raw: [f32; 4] = std::array::from_fn(|k| inf[k].1 * 255.0);
    let mut q: [u8; 4] = std::array::from_fn(|k| raw[k].floor().clamp(0.0, 255.0) as u8);
    let left = 255 - q.iter().map(|&x| u32::from(x)).sum::<u32>().min(255);
    let mut order = [0usize, 1, 2, 3];
    order.sort_by(|&a, &b| (raw[b] - raw[b].floor()).total_cmp(&(raw[a] - raw[a].floor())));
    for &k in order.iter().take(left as usize) {
        q[k] = q[k].saturating_add(1);
    }
    q
}

/// A voxel's skin as the pass reads it: joints, weights (bytes summing to 255) and each weight's
/// gradient (`1/255` a voxel edge, held at 255).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkinRecord {
    pub joints: [u8; 4],
    pub weights: [u8; 4],
    pub grads: [u8; 4],
}

impl SkinRecord {
    pub fn pack(&self) -> [u32; 4] {
        [u32::from_le_bytes(self.joints), u32::from_le_bytes(self.weights), u32::from_le_bytes(self.grads), 0]
    }
    pub fn unpack(w: [u32; 4]) -> SkinRecord {
        SkinRecord { joints: w[0].to_le_bytes(), weights: w[1].to_le_bytes(), grads: w[2].to_le_bytes() }
    }
}

// --- the mesh to voxels -------------------------------------------------------------------

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}
fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = len(a).max(1e-20);
    [a[0] / l, a[1] / l, a[2] / l]
}

/// The barycentric weights of the point of triangle `abc` nearest `p` (Ericson's regions).
fn closest_bary(p: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> [f32; 3] {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return [1.0 - v, v, 0.0];
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return [1.0 - w, 0.0, w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - w, w];
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    [1.0 - v - w, v, w]
}

/// One voxel of the finest level from the mesh: its sRGB colour and influences.
#[derive(Clone, Copy, Debug)]
pub struct MeshVoxel {
    pub p: [i32; 3],
    pub srgb: [u8; 3],
    pub inf: Influences,
}

/// **The rest mesh at voxel edge `size`** (model units; the mesh's metres over `unit_m`), the
/// lattice anchored at the model frame's 0: every voxel set, with its colour and weights.
pub fn voxelise(mesh: &Mesh, unit_m: f32, size: f32) -> Result<Vec<MeshVoxel>> {
    ensure!(size > 0.0 && unit_m > 0.0 && !mesh.triangles.is_empty(), "voxelise: size {size}, unit {unit_m}, {} triangles", mesh.triangles.len());
    let pos: Vec<[f32; 3]> = mesh.positions.iter().map(|p| p.map(|v| v / unit_m)).collect();
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &pos {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    // One empty voxel of room round the shape, so the outside floods round it.
    let min: [i32; 3] = std::array::from_fn(|a| (lo[a] / size - 0.5).floor() as i32 - 1);
    let max: [i32; 3] = std::array::from_fn(|a| (hi[a] / size + 0.5).floor() as i32 + 1);
    let dims: [usize; 3] = std::array::from_fn(|a| (max[a] - min[a] + 1) as usize);
    let n = dims[0] * dims[1] * dims[2];
    ensure!(n <= 64 << 20, "voxelise: a {dims:?} box is too big");
    let idx = |p: [i32; 3]| ((p[0] - min[0]) as usize) + dims[0] * (((p[1] - min[1]) as usize) + dims[1] * ((p[2] - min[2]) as usize));
    let mut best = vec![f32::INFINITY; n];
    let mut hit = vec![(u32::MAX, [0f32; 3]); n];
    let r2 = 0.25 * size * size;
    for (t, tri) in mesh.triangles.iter().enumerate() {
        let [a, b, c] = tri.map(|v| pos[v as usize]);
        let i0: [i32; 3] = std::array::from_fn(|k| ((a[k].min(b[k]).min(c[k])) / size - 0.5).floor() as i32);
        let i1: [i32; 3] = std::array::from_fn(|k| ((a[k].max(b[k]).max(c[k])) / size - 0.5).ceil() as i32);
        for z in i0[2]..=i1[2] {
            for y in i0[1]..=i1[1] {
                for x in i0[0]..=i1[0] {
                    let m = [(x as f32 + 0.5) * size, (y as f32 + 0.5) * size, (z as f32 + 0.5) * size];
                    let w = closest_bary(m, a, b, c);
                    let q = [0, 1, 2].map(|k| w[0] * a[k] + w[1] * b[k] + w[2] * c[k]);
                    let d = sub(m, q);
                    let d2 = dot(d, d);
                    let i = idx([x, y, z]);
                    if d2 <= r2 && d2 < best[i] {
                        best[i] = d2;
                        hit[i] = (t as u32, w);
                    }
                }
            }
        }
    }
    // Outside: a flood from the box's corner through cells the surface did not set.
    let at = |i: usize| -> [i32; 3] { [min[0] + (i % dims[0]) as i32, min[1] + ((i / dims[0]) % dims[1]) as i32, min[2] + (i / (dims[0] * dims[1])) as i32] };
    let inside_box = |p: [i32; 3]| (0..3).all(|a| p[a] >= min[a] && p[a] <= max[a]);
    const N6: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];
    let mut outside = vec![false; n];
    let mut queue = VecDeque::from([0usize]);
    outside[0] = true;
    while let Some(i) = queue.pop_front() {
        let p = at(i);
        for d in N6 {
            let q = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
            if inside_box(q) {
                let j = idx(q);
                if !outside[j] && hit[j].0 == u32::MAX {
                    outside[j] = true;
                    queue.push_back(j);
                }
            }
        }
    }
    // Surface voxels from their triangle; the inside spread from them.
    let mut attr: Vec<Option<([u8; 3], Influences)>> = vec![None; n];
    let mut queue = VecDeque::new();
    let mut pairs = Vec::with_capacity(12);
    for i in 0..n {
        let (t, w) = hit[i];
        if t == u32::MAX {
            continue;
        }
        let tri = mesh.triangles[t as usize];
        let mut rgb = [0f32; 3];
        pairs.clear();
        for (k, &v) in tri.iter().enumerate() {
            let v = v as usize;
            for c in 0..3 {
                rgb[c] += w[k] * f32::from(mesh.colours[v][c]);
            }
            for j in 0..4 {
                pairs.push((mesh.joints[v][j], w[k] * f32::from(mesh.weights[v][j])));
            }
        }
        attr[i] = Some((rgb.map(|c| c.round().clamp(0.0, 255.0) as u8), heaviest4(&mut pairs)));
        queue.push_back(i);
    }
    while let Some(i) = queue.pop_front() {
        let p = at(i);
        let a = attr[i];
        for d in N6 {
            let q = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
            if inside_box(q) {
                let j = idx(q);
                if !outside[j] && attr[j].is_none() {
                    attr[j] = a;
                    queue.push_back(j);
                }
            }
        }
    }
    Ok((0..n).filter_map(|i| attr[i].map(|(srgb, inf)| MeshVoxel { p: at(i), srgb, inf })).collect())
}

/// The palette and each voxel's entry: sRGB at `bits` a channel, the most bits (from 6) whose
/// distinct colours fit a face word's 4096.
fn palette(voxels: &[MeshVoxel]) -> (Vec<Colour>, Vec<u16>) {
    for bits in (1..=6u32).rev() {
        let key = |c: [u8; 3]| c.map(|v| u32::from(v) >> (8 - bits));
        let mut index: HashMap<[u32; 3], u16> = HashMap::new();
        let mut list = Vec::new();
        let mut ids = Vec::with_capacity(voxels.len());
        let mut fits = true;
        for v in voxels {
            let k = key(v.srgb);
            let id = match index.get(&k) {
                Some(&id) => id,
                None => {
                    if list.len() >= crate::fine::MAX_COLOURS {
                        fits = false;
                        break;
                    }
                    // The bin's middle.
                    let mid = k.map(|q| ((q << (8 - bits)) + ((1 << (8 - bits)) >> 1)).min(255));
                    list.push(Colour { base: crate::palette::srgb_linear(mid[0] << 16 | mid[1] << 8 | mid[2]), emit: None });
                    index.insert(k, (list.len() - 1) as u16);
                    (list.len() - 1) as u16
                }
            };
            ids.push(id);
        }
        if fits {
            return (list, ids);
        }
    }
    unreachable!("8 colours always fit")
}

/// Each slot's influences one level coarser: the children's, by cover.
fn downsample_weights(fine: &Grid, inf: &[Influences], coarse: &Grid) -> Vec<Influences> {
    let mut pairs = Vec::with_capacity(32);
    (0..coarse.cover.len())
        .map(|j| {
            let c = coarse.voxel(j);
            pairs.clear();
            for k in 0..8 {
                let p = [2 * c[0] + (k & 1), 2 * c[1] + ((k >> 1) & 1), 2 * c[2] + ((k >> 2) & 1)];
                if let Some(i) = fine.index(p)
                    && fine.cover[i] > 0.0
                {
                    pairs.extend(inf[i].iter().map(|&(b, w)| (b, w * fine.cover[i])));
                }
            }
            heaviest4(&mut pairs)
        })
        .collect()
}

/// Each drawn slot's record: its joints and weights, and each weight's gradient over the drawn
/// lattice (central where both neighbours are drawn, one-sided where one is).
fn records(grid: &Grid, inf: &[Influences], drawn: &[bool]) -> Vec<SkinRecord> {
    let weight = |slot: usize, bone: u8| -> f32 { inf[slot].iter().find(|p| p.0 == bone && p.1 > 0.0).map_or(0.0, |p| p.1) };
    (0..grid.cover.len())
        .map(|i| {
            if !drawn[i] {
                return SkinRecord::default();
            }
            let p = grid.voxel(i);
            let w = quantise(&inf[i]);
            let mut r = SkinRecord { joints: inf[i].map(|p| p.0), weights: w, grads: [0; 4] };
            for k in 0..4 {
                if w[k] == 0 {
                    r.joints[k] = 0;
                    continue;
                }
                let b = inf[i][k].0;
                let mut g2 = 0.0f32;
                for a in 0..3 {
                    let mut q = p;
                    q[a] -= 1;
                    let lo = grid.index(q).filter(|&j| drawn[j]);
                    q[a] += 2;
                    let hi = grid.index(q).filter(|&j| drawn[j]);
                    let d = match (lo, hi) {
                        (Some(l), Some(h)) => 0.5 * (weight(h, b) - weight(l, b)),
                        (Some(l), None) => weight(i, b) - weight(l, b),
                        (None, Some(h)) => weight(h, b) - weight(i, b),
                        (None, None) => 0.0,
                    };
                    g2 += d * d;
                }
                r.grads[k] = (g2.sqrt() * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            r
        })
        .collect()
}

/// **The skinned chain of `rig`'s full mesh**: model units are `unit_m` metres (the world
/// voxel), the finest voxel `1 / per_world` of one, `levels` levels (the last at
/// `2^(levels - 1) / per_world`), each drawn by the ball rule within the mesh's own box
/// ([`model_from_voxels_in`]).
pub fn model(name: &str, rig: &Rig, unit_m: f32, per_world: u32, levels: usize) -> Result<Model> {
    model_sized(name, rig, unit_m, per_world, levels, true)
}

/// [`model`], or with `true_size` false the ball rule alone (each level rounds the body's
/// extent up, the lattice at the model frame's 0: the chain before SIZE-TRUE).
pub fn model_sized(name: &str, rig: &Rig, unit_m: f32, per_world: u32, levels: usize, true_size: bool) -> Result<Model> {
    let mesh = rig.meshes.first().ok_or_else(|| anyhow::anyhow!("{name}: no mesh"))?;
    let finest = 1.0 / per_world as f32;
    let voxels = voxelise(mesh, unit_m, finest)?;
    ensure!(!voxels.is_empty(), "{name}: no voxels");
    model_from_voxels_in(name, &voxels, finest, levels, true_size.then(|| mesh_box(mesh, unit_m, finest)))
}

/// SIZE-TRUE: the rest mesh's box in finest voxels of `finest` model units (the mesh's metres
/// over `unit_m`), as [`voxelise`] lays them: its lowest and highest point on each axis.
pub fn mesh_box(mesh: &Mesh, unit_m: f32, finest: f32) -> ([f64; 3], [f64; 3]) {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &mesh.positions {
        for a in 0..3 {
            let v = f64::from(p[a]) / f64::from(unit_m) / f64::from(finest);
            lo[a] = lo[a].min(v);
            hi[a] = hi[a].max(v);
        }
    }
    (lo, hi)
}

/// **SIZE-TRUE: where the chain's lattice starts along one axis** (x or z), in finest voxels:
/// 0, or half the coarsest level's voxel (`coarsest` finest voxels, a power of two), so that
/// the body's extent `lo..hi` (finest voxels) rounded to the nearest whole coarsest voxels, n
/// of them, is centred as nearly as the lattice allows: its middle on a voxel's middle when n
/// is odd, on a boundary when n is even (a tie keeps 0). Half the coarsest voxel is a whole
/// number of every finer level's voxels, so the finer levels draw the same voxels either way.
pub fn true_phase(lo: f64, hi: f64, coarsest: i32) -> i32 {
    if coarsest < 2 || !(hi > lo) {
        return 0;
    }
    let c = f64::from(coarsest);
    let n = (((hi - lo) / c).round() as i64).max(1);
    let mid = 0.5 * (lo + hi);
    // Distance from the middle to the nearest point that the lattice at `phase` puts it on.
    let off = |phase: f64| {
        let target = if n % 2 == 1 { phase + 0.5 * c } else { phase };
        let d = (mid - target).rem_euclid(c);
        d.min(c - d)
    };
    if off(0.5 * c) < off(0.0) { coarsest / 2 } else { 0 }
}

/// SIZE-TRUE: the chain's lattice for a body whose box is `lo..hi` (finest voxels, the model
/// frame's 0 at 0) and `levels` levels: its start in finest voxels ([`true_phase`] along x and
/// z, 0 up), and the box on that lattice (a voxel `p` is at `p - phase` on it).
fn lattice(lo: [f64; 3], hi: [f64; 3], levels: usize) -> ([i32; 3], [f64; 3], [f64; 3]) {
    let coarsest = 1i32 << levels.clamp(1, 31).saturating_sub(1);
    let phase = [true_phase(lo[0], hi[0], coarsest), 0, true_phase(lo[2], hi[2], coarsest)];
    (phase, std::array::from_fn(|a| lo[a] - f64::from(phase[a])), std::array::from_fn(|a| hi[a] - f64::from(phase[a])))
}

/// [`model_from_voxels_in`] within the voxels' own box.
pub fn model_from_voxels(name: &str, voxels: &[MeshVoxel], finest: f32, levels: usize) -> Result<Model> {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for v in voxels {
        for a in 0..3 {
            lo[a] = lo[a].min(f64::from(v.p[a]));
            hi[a] = hi[a].max(f64::from(v.p[a]) + 1.0);
        }
    }
    model_from_voxels_in(name, voxels, finest, levels, Some((lo, hi)))
}

/// [`model`] from voxels already made, the body's box `body` (finest voxels, [`mesh_box`]);
/// none: the ball rule alone, the lattice at 0 ([`model_sized`]'s `true_size` false).
///
/// **SIZE-TRUE** (Wrysk 2026-11-30: "lets keep the display representative of the actual
/// simulation"): the ball rule alone draws a voxel whose middle is within half its edge of
/// the body, so every level rounds the body's extent *up*, by up to a voxel at each end; at
/// the world-voxel level of the 3-voxel littershredder that was 4. So a level draws only
/// voxels whose middle lies within the body's box, which rounds each extent to the nearest
/// whole voxels; and the lattice starts at [`true_phase`] along x and z (y keeps the rig's
/// ground, its frame's 0), so the coarsest level's whole voxels sit centred on the body.
pub fn model_from_voxels_in(name: &str, voxels: &[MeshVoxel], finest: f32, levels: usize, body: Option<([f64; 3], [f64; 3])>) -> Result<Model> {
    let (phase, bounds) = match body {
        Some((lo, hi)) => {
            let (phase, lo, hi) = lattice(lo, hi, levels);
            (phase, Some((lo, hi)))
        }
        None => ([0; 3], None),
    };
    let at = |p: [i32; 3]| -> [i32; 3] { std::array::from_fn(|a| p[a] - phase[a]) };
    let (pal, ids) = palette(voxels);
    let grid0 = Grid::from_cells(voxels.iter().zip(&ids).map(|(v, &c)| (at(v.p), c, 0u8)));
    let mut inf = vec![[(0u8, 0.0f32); 4]; grid0.cover.len()];
    for v in voxels {
        inf[grid0.index(at(v.p)).expect("its own box")] = v.inf;
    }
    let anchor = phase.map(|p| p as f32 * finest);
    let spec = ModelSpec { name: name.into(), finest, anchor, levels, fill: Fill::Ball, rigged: false };
    let mut m = Model::build(&spec, grid0.clone(), pal).map_err(anyhow::Error::msg)?;
    let mut grid = grid0.clone();
    for k in 0..levels {
        if k > 0 {
            let coarse = grid.downsample();
            inf = downsample_weights(&grid, &inf, &coarse);
            grid = coarse;
        }
        let mut drawn = grid.ball(&grid0, k as u32);
        if let Some((lo, hi)) = bounds {
            for (d, w) in drawn.iter_mut().zip(grid.within(k as u32, lo, hi)) {
                *d &= w;
            }
        }
        m.levels[k].voxels = drawn.iter().filter(|&&d| d).count();
        let recs = records(&grid, &inf, &drawn);
        let depth = depths(&grid, &drawn);
        let (faces, slots) = grid
            .faces_keeping(&drawn, |i, j| depth[i].min(depth[j]) <= BACKING && apart(&recs[i], &recs[j]))
            .map_err(anyhow::Error::msg)?;
        m.levels[k].faces = faces;
        m.levels[k].skin = slots.iter().map(|&s| recs[s as usize].pack()).collect();
        m.levels[k].sort_by_direction();
    }
    Ok(m)
}

/// Whether two neighbours' weights differ by [`APART`] or more (summed over their bones, in
/// 1/255): the face between them is kept, so a bend that pulls them apart shows the voxel
/// behind, not the inside of the body (as today's rigid pass keeps faces between bones).
fn apart(a: &SkinRecord, b: &SkinRecord) -> bool {
    let w = |r: &SkinRecord, bone: u8| -> i32 { (0..4).filter(|&k| r.joints[k] == bone && r.weights[k] > 0).map(|k| i32::from(r.weights[k])).sum() };
    let mut bones: Vec<u8> = (0..4).filter(|&k| a.weights[k] > 0).map(|k| a.joints[k]).chain((0..4).filter(|&k| b.weights[k] > 0).map(|k| b.joints[k])).collect();
    bones.sort_unstable();
    bones.dedup();
    bones.iter().map(|&bone| (w(a, bone) - w(b, bone)).abs()).sum::<i32>() >= APART
}

/// The weight difference (1/255, summed over bones) past which a face between neighbours stays.
pub const APART: i32 = 1;

/// How deep (voxels, the skin's own 1) faces between neighbours whose weights differ are kept:
/// a crack a bend opens shows the voxels just under the skin, and deeper ones cost faces only.
pub const BACKING: u16 = 1;

/// Each drawn slot's depth: 1 beside an undrawn voxel (or the box's edge), then one more a
/// step inward (6-neighbours).
fn depths(grid: &Grid, drawn: &[bool]) -> Vec<u16> {
    const N6: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];
    let mut depth = vec![u16::MAX; drawn.len()];
    let mut queue = VecDeque::new();
    for i in 0..drawn.len() {
        if !drawn[i] {
            continue;
        }
        let p = grid.voxel(i);
        let open = N6.iter().any(|d| grid.index([p[0] + d[0], p[1] + d[1], p[2] + d[2]]).is_none_or(|j| !drawn[j]));
        if open {
            depth[i] = 1;
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        let p = grid.voxel(i);
        for d in N6 {
            if let Some(j) = grid.index([p[0] + d[0], p[1] + d[1], p[2] + d[2]])
                && drawn[j]
                && depth[j] == u16::MAX
            {
                depth[j] = depth[i] + 1;
                queue.push_back(j);
            }
        }
    }
    depth
}

// --- the pass's sums on the CPU -----------------------------------------------------------

/// The fine pass's face tables (`rcore_fine.wgsl`'s `FV_*`).
pub const FV_O: [[f32; 3]; 6] = [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 1.0]];
pub const FV_U: [[f32; 3]; 6] = [[0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]];
pub const FV_V: [[f32; 3]; 6] = [[0.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
pub const FV_N: [[f32; 3]; 6] = [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]];

fn apply(r: &Rows, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| r[i][0] * p[0] + r[i][1] * p[1] + r[i][2] * p[2] + r[i][3])
}

/// A skinned voxel: its middle, its cube's axes (columns of the blend's rotation) and how much
/// its faces widen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skinned {
    pub centre: [f32; 3],
    pub axes: [[f32; 3]; 3],
    pub grow: f32,
}

/// **One voxel skinned** by `bones` (model-frame rows): middle `c`, edge `size` (model units).
pub fn skin_voxel(bones: &[Rows], rec: &SkinRecord, c: [f32; 3], size: f32) -> Skinned {
    let mut b = [[0f32; 4]; 3];
    for k in 0..4 {
        let w = f32::from(rec.weights[k]) / 255.0;
        if w <= 0.0 {
            continue;
        }
        let m = &bones[usize::from(rec.joints[k])];
        for r in 0..3 {
            for q in 0..4 {
                b[r][q] += w * m[r][q];
            }
        }
    }
    let centre = apply(&b, c);
    let mut gaps = 0.0f32;
    for k in 0..4 {
        if rec.weights[k] > 0 && rec.grads[k] > 0 {
            gaps += f32::from(rec.grads[k]) / 255.0 * len(sub(apply(&bones[usize::from(rec.joints[k])], c), centre));
        }
    }
    let grow = 1.0 + (gaps / size).clamp(0.0, GROW_MAX);
    let x = norm([b[0][0], b[1][0], b[2][0]]);
    let y0 = [b[0][1], b[1][1], b[2][1]];
    let d = dot(y0, x);
    let y = norm([y0[0] - d * x[0], y0[1] - d * x[1], y0[2] - d * x[2]]);
    Skinned { centre, axes: [x, y, cross(x, y)], grow }
}

/// **A level's face `i` skinned**: its four corners (model frame, in the shader's corner
/// order (0,0), (1,0), (1,1), (0,1) of its U and V) and its normal. `bones` empty: at rest
/// (unskinned, as the pass draws an instance with no bones).
pub fn face_corners(level: &Level, i: usize, bones: &[Rows]) -> ([[f32; 3]; 4], [f32; 3]) {
    let w = level.faces[i];
    let f = crate::fine::word_face(w[0]) as usize;
    let c = crate::fine::word_voxel(w[0]).map(|v| v as f32);
    let s = level.size;
    let rest = |ab: [f32; 2]| -> [f32; 3] { std::array::from_fn(|k| level.origin[k] + (c[k] + FV_O[f][k] + ab[0] * FV_U[f][k] + ab[1] * FV_V[f][k]) * s) };
    let abs = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    if bones.is_empty() || level.skin.is_empty() {
        return (abs.map(rest), FV_N[f]);
    }
    let rec = SkinRecord::unpack(level.skin[i]);
    let mid: [f32; 3] = std::array::from_fn(|k| level.origin[k] + (c[k] + 0.5) * s);
    let sk = skin_voxel(bones, &rec, mid, s);
    let n = FV_N[f];
    let turn = |v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| sk.axes[0][k] * v[0] + sk.axes[1][k] * v[1] + sk.axes[2][k] * v[2]) };
    let corners = abs.map(|ab| {
        let off: [f32; 3] = std::array::from_fn(|k| (FV_O[f][k] + ab[0] * FV_U[f][k] + ab[1] * FV_V[f][k] - 0.5) * s);
        let along = dot(off, n);
        let o: [f32; 3] = std::array::from_fn(|k| n[k] * along + sk.grow * (off[k] - n[k] * along));
        let t = turn(o);
        [sk.centre[0] + t[0], sk.centre[1] + t[1], sk.centre[2] + t[2]]
    });
    (corners, turn(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frig::{IDENTITY, bending_cylinder, rows_of, turn_about_z};

    /// The tests' cylinder: radius 60 mm, two 250 mm halves blended over 60 mm either side of
    /// the joint, at 15.6 mm voxels (8 a world voxel of 125 mm): about 4 voxels of radius.
    const UNIT: f32 = 0.125;
    const PER: u32 = 8;
    const R: f32 = 0.06;
    const HALF: f32 = 0.25;

    fn cylinder(levels: usize) -> (Rig, Model) {
        let rig = bending_cylinder(R, HALF, 0.06, std::f32::consts::FRAC_PI_2, 48, 0.01);
        let m = model("cylinder", &rig, UNIT, PER, levels).unwrap();
        (rig, m)
    }

    fn mid(level: &Level, i: usize) -> [f32; 3] {
        let w = level.faces[i][0];
        let c = crate::fine::word_voxel(w).map(|v| v as f32);
        std::array::from_fn(|k| level.origin[k] + (c[k] + 0.5) * level.size)
    }

    /// Every drawn voxel of a level (its middle and skin), one per voxel.
    fn voxels(level: &Level) -> Vec<([f32; 3], SkinRecord)> {
        let mut seen = std::collections::HashSet::new();
        (0..level.faces.len())
            .filter(|&i| seen.insert(level.faces[i][0] & crate::fine::VOXEL_MASK))
            .map(|i| (mid(level, i), SkinRecord::unpack(level.skin[i])))
            .collect()
    }

    /// The inside voxels too: the level's box re-voxelised is not at hand, so take each voxel
    /// of the finest voxels' chain through `model_from_voxels`' own rule: every slot the ball
    /// rule draws within the body's box (SIZE-TRUE). Here: rebuild the grid and records the way
    /// the model does.
    fn all_voxels(rig: &Rig, level: usize, levels: usize) -> Vec<([f32; 3], SkinRecord, f32)> {
        let finest = 1.0 / PER as f32;
        let mut vox = voxelise(&rig.meshes[0], UNIT, finest).unwrap();
        // The lattice of the chain of `levels` levels under test (SIZE-TRUE: `lattice`).
        let body = mesh_box(&rig.meshes[0], UNIT, finest);
        let (phase, lo, hi) = lattice(body.0, body.1, levels);
        for v in &mut vox {
            v.p = std::array::from_fn(|a| v.p[a] - phase[a]);
        }
        let (_, ids) = palette(&vox);
        let grid0 = Grid::from_cells(vox.iter().zip(&ids).map(|(v, &c)| (v.p, c, 0u8)));
        let mut inf = vec![[(0u8, 0.0f32); 4]; grid0.cover.len()];
        for v in &vox {
            inf[grid0.index(v.p).unwrap()] = v.inf;
        }
        let mut grid = grid0.clone();
        for _ in 0..level {
            let coarse = grid.downsample();
            inf = downsample_weights(&grid, &inf, &coarse);
            grid = coarse;
        }
        let within = grid.within(level as u32, lo, hi);
        let drawn: Vec<bool> = grid.ball(&grid0, level as u32).iter().zip(&within).map(|(&b, &w)| b && w).collect();
        let recs = records(&grid, &inf, &drawn);
        let size = finest * (1 << level) as f32;
        (0..grid.cover.len())
            .filter(|&i| drawn[i])
            .map(|i| {
                let p = grid.voxel(i);
                (std::array::from_fn(|a| (p[a] as f32 + 0.5) * size + phase[a] as f32 * finest), recs[i], size)
            })
            .collect()
    }

    /// The bend: bone 1 turned `angle` about the joint's axis (model units).
    fn bent(angle: f32) -> Vec<Rows> {
        let pivot = [HALF / UNIT, R / UNIT, 0.0];
        vec![IDENTITY, rows_of(&turn_about_z(angle, pivot.map(|v| v * UNIT)), UNIT)]
    }

    fn ray_tri(o: [f32; 3], d: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Option<f32> {
        let (e1, e2) = (sub(b, a), sub(c, a));
        let p = cross(d, e2);
        let det = dot(e1, p);
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let s = sub(o, a);
        let u = dot(s, p) * inv;
        if !(-1e-4..=1.0 + 1e-4).contains(&u) {
            return None;
        }
        let q = cross(s, e1);
        let v = dot(d, q) * inv;
        if v < -1e-4 || u + v > 1.0 + 1e-4 {
            return None;
        }
        Some(dot(e2, q) * inv)
    }

    /// Rays along `dir` through a square of `half_w` round `at`, every `step`: those that pass
    /// within `r` of a surface voxel's middle before they meet any front face (what the pass
    /// draws there is not the body's skin: a gap). Back faces are culled as the pass culls them;
    /// inside voxels have no faces and are not asked for.
    fn holes(quads: &[([[f32; 3]; 4], [f32; 3])], mids: &[[f32; 3]], dir: [f32; 3], at: [f32; 3], half_w: f32, step: f32, r: f32) -> Vec<[f32; 3]> {
        let d = norm(dir);
        let u = norm(cross(d, if d[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] }));
        let v = cross(d, u);
        let n = (2.0 * half_w / step) as i32;
        // Bin the quads and the middles over the plane, a cell a step.
        let cell = |p: [f32; 3]| -> (i32, i32) {
            let q = sub(p, at);
            (((dot(q, u) + half_w) / step).floor() as i32, ((dot(q, v) + half_w) / step).floor() as i32)
        };
        let mut qbins: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (k, (c, nrm)) in quads.iter().enumerate() {
            if dot(*nrm, d) >= 0.0 {
                continue;
            }
            let cells: Vec<(i32, i32)> = c.iter().map(|&p| cell(p)).collect();
            let (x0, x1) = (cells.iter().map(|c| c.0).min().unwrap(), cells.iter().map(|c| c.0).max().unwrap());
            let (y0, y1) = (cells.iter().map(|c| c.1).min().unwrap(), cells.iter().map(|c| c.1).max().unwrap());
            for x in x0 - 1..=x1 + 1 {
                for y in y0 - 1..=y1 + 1 {
                    qbins.entry((x, y)).or_default().push(k);
                }
            }
        }
        let reach = (r / step).ceil() as i32 + 1;
        let mut mbins: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
        for (k, &m) in mids.iter().enumerate() {
            let (x, y) = cell(m);
            for dx in -reach..=reach {
                for dy in -reach..=reach {
                    mbins.entry((x + dx, y + dy)).or_default().push(k);
                }
            }
        }
        let mut out = Vec::new();
        for i in 0..n {
            for j in 0..n {
                let (a, b) = (-half_w + (i as f32 + 0.5) * step, -half_w + (j as f32 + 0.5) * step);
                let o0 = [0, 1, 2].map(|k| at[k] + a * u[k] + b * v[k]);
                let o = [0, 1, 2].map(|k| o0[k] - 20.0 * d[k]);
                let key = cell(o0);
                // The first surface voxel the ray passes through the middle of.
                let first = mbins.get(&key).into_iter().flatten().filter_map(|&k| {
                    let q = sub(mids[k], o);
                    let t = dot(q, d);
                    let off = sub(q, [d[0] * t, d[1] * t, d[2] * t]);
                    (len(off) <= r).then_some(t)
                }).min_by(f32::total_cmp);
                let Some(first) = first else { continue };
                // The first front face it meets.
                let front = qbins.get(&key).into_iter().flatten().flat_map(|&k| {
                    let c = &quads[k].0;
                    [ray_tri(o, d, c[0], c[1], c[2]), ray_tri(o, d, c[0], c[2], c[3])]
                }).flatten().min_by(f32::total_cmp).unwrap_or(f32::INFINITY);
                if first < front - 0.1 * r {
                    out.push(o0);
                }
            }
        }
        out
    }

    #[test]
    fn a_two_bone_cylinder_bent_90_degrees_opens_no_gap_and_tears_nothing() {
        let (rig, m) = cylinder(2);
        let bones = bent(std::f32::consts::FRAC_PI_2);
        let joint = [HALF / UNIT, R / UNIT, 0.0];
        for (k, level) in m.levels.iter().enumerate() {
            let s = level.size;
            let quads: Vec<_> = (0..level.faces.len()).map(|i| face_corners(level, i, &bones)).collect();
            let inner = all_voxels(&rig, k, m.levels.len());
            assert_eq!(inner.len(), level.voxels, "level {k}: the reference voxels are the level's");
            let mids: Vec<[f32; 3]> = inner.iter().map(|(c, rec, s)| skin_voxel(&bones, rec, *c, *s).centre).collect();
            let skin: Vec<[f32; 3]> = voxels(level).iter().map(|(c, rec)| skin_voxel(&bones, rec, *c, s).centre).collect();
            // Through the bend from every side: the side (across the bend's plane), above and
            // below it, along each arm and two diagonals.
            for dir in [[0.0, 0.0, -1.0], [0.0, -1.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [1.0, -1.0, 0.0], [-1.0, -1.0, -1.0], [1.0, 1.0, -1.0]] {
                let h = holes(&quads, &skin, dir, joint, 3.0 * R / UNIT, s / 3.0, 0.45 * s);
                assert!(h.is_empty(), "level {k}, looking along {dir:?}: {} rays see into the bend, e.g. at {:?}", h.len(), &h[..h.len().min(3)]);
            }
            // No voxel torn from both bones: each middle near bone 0's arm or bone 1's turned one.
            let tip = [joint[0], joint[1] + HALF / UNIT, 0.0];
            let seg = |p: [f32; 3], a: [f32; 3], b: [f32; 3]| {
                let ab = sub(b, a);
                let t = (dot(sub(p, a), ab) / dot(ab, ab)).clamp(0.0, 1.0);
                len(sub(p, [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t]))
            };
            let reach = R / UNIT + s;
            for (p, (c, _, _)) in mids.iter().zip(&inner) {
                let d = seg(*p, [0.0, joint[1], 0.0], joint).min(seg(*p, joint, tip));
                assert!(d <= reach, "level {k}: the voxel from {c:?} is {d} from both bones (reach {reach})");
            }
        }
    }

    #[test]
    fn at_rest_the_arm_draws_the_rest_model() {
        let (rig, m) = cylinder(3);
        // The walk clip's first frame is the rest pose; skinning by it changes no corner.
        let rest = rig.clip("walk").unwrap().rows_at(0.0, rig.bones.len(), UNIT);
        for level in &m.levels {
            assert_eq!(level.skin.len(), level.faces.len());
            for i in 0..level.faces.len() {
                let (a, na) = face_corners(level, i, &[]);
                let (b, nb) = face_corners(level, i, &rest);
                for (p, q) in a.iter().zip(&b) {
                    assert!(len(sub(*p, *q)) < 1e-4, "face {i}: {p:?} -> {q:?}");
                }
                assert!(len(sub(na, nb)) < 1e-5);
            }
        }
    }

    #[test]
    fn a_clip_frame_moves_what_its_bones_move_and_nothing_else() {
        let (rig, m) = cylinder(1);
        let dir = std::env::temp_dir().join(format!("fine-skin-clip-{}", std::process::id()));
        crate::frig::write(&dir, &rig).unwrap();
        let read = crate::frig::read(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        // The graze clip's middle frame turns bone 1 by -90 degrees; bone 0 stays.
        let graze = read.clip("graze").unwrap();
        let rows = graze.rows_at(graze.seconds() * 0.5, read.bones.len(), UNIT);
        let level = &m.levels[0];
        let (mut still, mut moved) = (0, 0);
        for (c, rec) in voxels(level) {
            let sk = skin_voxel(&rows, &rec, c, level.size);
            let on_tip: u32 = (0..4).filter(|&k| rec.joints[k] == 1).map(|k| u32::from(rec.weights[k])).sum();
            if on_tip == 0 {
                assert!(len(sub(sk.centre, c)) < 1e-5, "a voxel on bone 0 alone moved: {c:?} -> {:?}", sk.centre);
                assert_eq!(sk.grow, 1.0);
                still += 1;
            } else {
                // Where the blend of its bones carries it, which bone 1's turn makes elsewhere.
                let w1 = on_tip as f32 / 255.0;
                let p1 = apply(&rows[1], c);
                let want: [f32; 3] = std::array::from_fn(|k| (1.0 - w1) * c[k] + w1 * p1[k]);
                assert!(len(sub(sk.centre, want)) < 1e-3, "{c:?}: {:?} vs {want:?}", sk.centre);
                assert!(len(sub(sk.centre, c)) > 1e-3, "a voxel on bone 1 stayed: {c:?}");
                moved += 1;
            }
        }
        assert!(still > 0 && moved > 0, "{still} still, {moved} moved");
    }

    /// SIZE-TRUE, hand-worked: the lattice moves by half the coarsest voxel only when that
    /// centres the body's rounded extent better (an odd count on a voxel's middle, an even
    /// one on a boundary); a tie, or a chain of one level, keeps 0.
    #[test]
    fn the_lattice_starts_where_the_rounded_body_sits_centred() {
        // 3 coarsest voxels of 64 centred on 0: middles at 0 need the lattice moved by 32.
        assert_eq!(true_phase(-96.0, 96.0, 64), 32);
        // 2 centred on 0: a boundary at 0 is the lattice as it is.
        assert_eq!(true_phase(-64.0, 64.0, 64), 0);
        // 3 from 0 to 192: the middle 96 is already a voxel's middle.
        assert_eq!(true_phase(0.0, 192.0, 64), 0);
        // 3.03 voxels (194 / 64) round to 3: centred on 0, moved.
        assert_eq!(true_phase(-97.0, 97.0, 64), 32);
        // A half-voxel body rounds to one; its middle 0.5 is as far from either: a tie keeps 0.
        assert_eq!(true_phase(0.0, 1.0, 2), 0);
        // One level: the coarsest is the finest, never moved by half a finest voxel.
        assert_eq!(true_phase(-6.0, 6.0, 1), 0);
    }

    /// SIZE-TRUE, hand-worked: a solid bar 3 world voxels long, 1 tall and 1 wide (12 x 4 x 4
    /// finest voxels of 1/4, x -6..6 and z -2..2 round the origin, y 0..4) is 3 x 1 x 1 at the
    /// world-voxel level (the ball rule alone draws it 4 long and 2 wide there: the voxel
    /// middles at x -6 and 6, z -2 and 2, are each within half a voxel of the bar), and its
    /// own size at every finer level.
    #[test]
    fn a_bar_three_voxels_long_is_three_at_every_level() {
        let one = [(0u8, 1.0f32), (0, 0.0), (0, 0.0), (0, 0.0)];
        let mut vox = Vec::new();
        for x in -6..6 {
            for y in 0..4 {
                for z in -2..2 {
                    vox.push(MeshVoxel { p: [x, y, z], srgb: [200, 10, 10], inf: one });
                }
            }
        }
        let m = model_from_voxels("bar", &vox, 0.25, 3).unwrap();
        for (k, level) in m.levels.iter().enumerate() {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for i in 0..level.faces.len() {
                for c in face_corners(level, i, &[]).0 {
                    for a in 0..3 {
                        lo[a] = lo[a].min(c[a]);
                        hi[a] = hi[a].max(c[a]);
                    }
                }
            }
            assert_eq!((lo, hi), ([-1.5, 0.0, -0.5], [1.5, 1.0, 0.5]), "level {k} (voxel {})", level.size);
        }
        assert_eq!(m.levels.iter().map(|l| l.voxels).collect::<Vec<_>>(), [192, 24, 3], "every voxel of the bar, at every level");
        // `true_size` false (no box): the ball rule alone, the world-voxel level 4 long (the
        // middles at x -1.5 and 1.5 lie on the bar's ends).
        let old = model_from_voxels_in("bar", &vox, 0.25, 3, None).unwrap();
        let last = old.levels.last().unwrap();
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..last.faces.len() {
            for c in face_corners(last, i, &[]).0 {
                lo = lo.min(c[0]);
                hi = hi.max(c[0]);
            }
        }
        assert_eq!((lo, hi), (-2.0, 2.0), "the ball rule alone rounds the bar up");
    }

    /// SIZE-TRUE, hand-worked: a bar 6 world voxels long and 1 square (24 x 4 x 4 finest
    /// voxels of 1/4, x 2..26, y and z 0..4) in a chain of 4 levels (the coarsest 2 world
    /// voxels: 3 across its length, a tie for the lattice, which stays) is 6 long at every
    /// level, though at level 2 (1 world voxel) it sits half a voxel off the lattice (a rule
    /// keeping every voxel whose middle is within the bar, ends included, draws 7 there), and
    /// at level 3 the voxel it is half of (0.5 rounds up to 1: never nothing).
    #[test]
    fn a_bar_half_a_voxel_off_the_lattice_keeps_its_length_and_never_vanishes() {
        let one = [(0u8, 1.0f32), (0, 0.0), (0, 0.0), (0, 0.0)];
        let mut vox = Vec::new();
        for x in 2..26 {
            for y in 0..4 {
                for z in 0..4 {
                    vox.push(MeshVoxel { p: [x, y, z], srgb: [200, 10, 10], inf: one });
                }
            }
        }
        let m = model_from_voxels("bar", &vox, 0.25, 4).unwrap();
        let mut boxes = Vec::new();
        for level in &m.levels {
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for i in 0..level.faces.len() {
                for c in face_corners(level, i, &[]).0 {
                    for a in 0..3 {
                        lo[a] = lo[a].min(c[a]);
                        hi[a] = hi[a].max(c[a]);
                    }
                }
            }
            boxes.push((lo, hi));
        }
        assert_eq!(
            boxes,
            [
                ([0.5, 0.0, 0.0], [6.5, 1.0, 1.0]),
                ([0.5, 0.0, 0.0], [6.5, 1.0, 1.0]),
                // x 0.5..6.5 in whole world voxels: middle 3.5 rounds up to the voxels 1..7.
                ([1.0, 0.0, 0.0], [7.0, 1.0, 1.0]),
                ([0.0, 0.0, 0.0], [6.0, 2.0, 2.0]),
            ]
        );
    }

    #[test]
    fn a_coarse_voxel_takes_its_childrens_weights_renormalised() {
        // Two children on bone 3 (weight 1) and two on bones 3 and 5 half and half: 3/4 and 1/4.
        let v = |p: [i32; 3], inf: Influences| MeshVoxel { p, srgb: [200, 10, 10], inf };
        let one = [(3, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)];
        let mix = [(3, 0.5), (5, 0.5), (0, 0.0), (0, 0.0)];
        let vox = [v([0, 0, 0], one), v([1, 0, 0], one), v([0, 1, 0], mix), v([1, 1, 0], mix)];
        let m = model_from_voxels("t", &vox, 0.5, 2).unwrap();
        let rec = SkinRecord::unpack(m.levels[1].skin[0]);
        assert_eq!(rec.joints[..2], [3, 5]);
        assert_eq!(rec.weights.iter().map(|&w| u32::from(w)).sum::<u32>(), 255);
        assert!((i32::from(rec.weights[0]) - 191).abs() <= 1 && (i32::from(rec.weights[1]) - 64).abs() <= 1, "{:?}", rec.weights);
    }

    #[test]
    fn voxelising_a_closed_mesh_fills_its_inside_and_keeps_its_weights() {
        let (rig, _) = cylinder(1);
        let vox = voxelise(&rig.meshes[0], UNIT, 1.0 / PER as f32).unwrap();
        let s = 1.0 / PER as f32;
        // The axis's voxels, deep inside, are set; their weights blend toward bone 1 along x.
        let at = |x: f32| vox.iter().find(|v| (v.p[0] as f32 + 0.5) * s > x && v.p[1] == ((R / UNIT) / s) as i32 && v.p[2] == 0).copied();
        let (a, b) = (at(0.1 / UNIT).expect("inside, bone 0's half"), at(0.4 / UNIT).expect("inside, bone 1's half"));
        assert_eq!(a.inf[0], (0, 1.0));
        assert_eq!(b.inf[0], (1, 1.0));
        assert_eq!(a.srgb, [220, 40, 40]);
        // The volume: a cylinder of 60 mm by 500 mm in voxels of 15.6 mm, at least the shape's
        // and at most the shape grown by the half voxel the bake rule takes in.
        let vol = |r: f32, l: f32| std::f32::consts::PI * r * r * l / (s * UNIT).powi(3);
        let h = 0.5 * s * UNIT;
        let got = vox.len() as f32;
        assert!(got >= 0.95 * vol(R, 2.0 * HALF) && got <= 1.05 * vol(R + h, 2.0 * HALF + 2.0 * h), "{got} voxels");
    }
}
