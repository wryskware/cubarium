//! FINE-RIG trial: the engine's form of a rigged, animated model (**FRIG1**), as an artist's
//! glTF comes out of the Blender export (`art/gen/tools/rig_demo.py`), so no glTF parser is
//! needed here. A folder holds:
//!
//! - `rig.json`: `{ "format": "FRIG1", "units": "m", "length_m", "bones": [{ "name", "parent" }],
//!   "meshes": [{ "name", "vertices", "triangles", "file" }], "clips": [{ "name", "fps",
//!   "frames", "loop", "file" }] }` (the full mesh first, then decimated ones), and optionally
//!   `"vertex_stride"` (32 when absent);
//! - mesh files, little-endian: per vertex `vertex_stride` bytes, of which the first 24 are
//!   position f32 x 3 (rest pose, metres; +x head, +y up, feet on y = 0, centred in z), colour
//!   u8 x 4 (sRGB), joints u8 x 4, weights u8 x 4 (unorm, sum 255); then triangles u32 x 3;
//! - clip files: `frames x bones x 16` f32, column-major **skinning** matrices (pose world times
//!   inverse rest world), the body moving in place.
//!
//! [`write`] writes the same form (the tests' synthetic rigs, [`bending_cylinder`]).
#![forbid(unsafe_code)]

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub struct Bone {
    pub name: String,
    /// Its parent's index, or -1.
    pub parent: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mesh {
    pub name: String,
    /// Rest pose, metres, model space.
    pub positions: Vec<[f32; 3]>,
    /// sRGB.
    pub colours: Vec<[u8; 4]>,
    pub joints: Vec<[u8; 4]>,
    /// Unorm, summing to 255.
    pub weights: Vec<[u8; 4]>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub fps: f32,
    pub frames: usize,
    pub looped: bool,
    /// The ground speed its feet plant at (`"speed_mps"`, a walk's), when the rig gives it.
    pub speed_mps: Option<f32>,
    /// `frames x bones` column-major 4 x 4 skinning matrices (metres).
    pub matrices: Vec<[f32; 16]>,
}

/// Three rows `[m0, m1, m2, t]` of an affine map: the fine pass's bone rows (`fineBones`).
pub type Rows = [[f32; 4]; 3];

/// The identity's rows.
pub const IDENTITY: Rows = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

impl Clip {
    /// Its length in seconds (a looped clip's last frame leads back to its first).
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.fps.max(1e-6))
    }

    /// The bones' rows at `t` seconds, linear between frames (wrapping when looped, held at
    /// the ends when not), with translations divided by `unit_m` (metres a model unit).
    pub fn rows_at(&self, t: f64, bones: usize, unit_m: f32) -> Vec<Rows> {
        if self.frames == 0 || bones == 0 {
            return vec![IDENTITY; bones];
        }
        let f = t * f64::from(self.fps);
        let n = self.frames as f64;
        let (a, b, s) = if self.looped {
            let f = f.rem_euclid(n);
            let a = f.floor() as usize % self.frames;
            (a, (a + 1) % self.frames, (f - f.floor()) as f32)
        } else {
            let f = f.clamp(0.0, n - 1.0);
            let a = f.floor() as usize;
            (a, (a + 1).min(self.frames - 1), (f - f.floor()) as f32)
        };
        (0..bones)
            .map(|k| {
                let (ma, mb) = (&self.matrices[a * bones + k], &self.matrices[b * bones + k]);
                let m: [f32; 16] = std::array::from_fn(|i| ma[i] + (mb[i] - ma[i]) * s);
                rows_of(&m, unit_m)
            })
            .collect()
    }
}

/// A column-major 4 x 4's rows, its translation divided by `unit_m`.
pub fn rows_of(m: &[f32; 16], unit_m: f32) -> Rows {
    let k = 1.0 / unit_m;
    std::array::from_fn(|r| [m[r], m[4 + r], m[8 + r], m[12 + r] * k])
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rig {
    pub length_m: f32,
    pub bones: Vec<Bone>,
    pub meshes: Vec<Mesh>,
    pub clips: Vec<Clip>,
}

impl Rig {
    pub fn clip(&self, name: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.name == name)
    }

    /// SHREDDER-SIZE: **the rig `s` times its size** about its own origin (feet on y = 0 stay
    /// there): every mesh's rest positions, its length, each clip's skinning translations
    /// (a skinning matrix `[R | t]` becomes `S [R | t] S^-1 = [R | s t]`, the bones turning by
    /// the same angles about joints `s` times as far out) and each clip's ground speed, so a
    /// walk's planted feet still keep pace with the ground it now covers.
    pub fn scaled(&self, s: f32) -> Rig {
        let mut rig = self.clone();
        rig.length_m *= s;
        for m in &mut rig.meshes {
            for p in &mut m.positions {
                *p = p.map(|v| v * s);
            }
        }
        for c in &mut rig.clips {
            c.speed_mps = c.speed_mps.map(|v| v * s);
            for m in &mut c.matrices {
                for k in 12..15 {
                    m[k] *= s;
                }
            }
        }
        rig
    }

    /// **Which mesh a voxel of `voxel_m` metres voxelises** (FINE-RIG Arm LIVE): the coarsest
    /// whose mean edge is no longer than [`EDGE_PER_VOXEL`] voxels (a triangle about a voxel
    /// across: the least work for nearly the same voxels; the voxeliser's test is
    /// conservative, so a larger triangle opens no gap), else the finest.
    pub fn mesh_for(&self, voxel_m: f32) -> usize {
        self.mesh_pick(&self.mean_edges(), voxel_m)
    }

    /// Every mesh's [`Mesh::mean_edge`], in order: what [`Self::mesh_pick`] picks by. A walk
    /// over every triangle of every mesh (18 ms a frame for the frondgrazer's 12 bodies when
    /// it ran per job, LIVE-WARM-2), so a caller picking every frame keeps it.
    pub fn mean_edges(&self) -> Vec<f32> {
        self.meshes.iter().map(Mesh::mean_edge).collect()
    }

    /// [`Self::mesh_for`] with the meshes' mean edges known (`edges`, [`Self::mean_edges`]).
    pub fn mesh_pick(&self, edges: &[f32], voxel_m: f32) -> usize {
        let mut pick = 0;
        for (i, m) in self.meshes.iter().enumerate() {
            if edges[i] <= EDGE_PER_VOXEL * voxel_m && m.triangles.len() < self.meshes[pick].triangles.len() {
                pick = i;
            }
        }
        pick
    }

    /// Each bone's rest box (metres, model space) over every mesh's vertices it weighs on;
    /// a bone no vertex weighs on has an empty box (low above high).
    pub fn bone_boxes(&self) -> Vec<([f32; 3], [f32; 3])> {
        let mut boxes = vec![([f32::MAX; 3], [f32::MIN; 3]); self.bones.len()];
        for m in &self.meshes {
            for (v, p) in m.positions.iter().enumerate() {
                for k in 0..4 {
                    if m.weights[v][k] > 0 {
                        let b = &mut boxes[usize::from(m.joints[v][k])];
                        for a in 0..3 {
                            b.0[a] = b.0[a].min(p[a]);
                            b.1[a] = b.1[a].max(p[a]);
                        }
                    }
                }
            }
        }
        boxes
    }
}

/// How long a mesh's mean edge may be, in the voxels it is voxelised at ([`Rig::mesh_for`]).
pub const EDGE_PER_VOXEL: f32 = 1.5;

impl Mesh {
    /// The mean edge length of its triangles, metres (0 with none).
    pub fn mean_edge(&self) -> f32 {
        if self.triangles.is_empty() {
            return 0.0;
        }
        let mut sum = 0.0f64;
        for t in &self.triangles {
            for k in 0..3 {
                let (a, b) = (self.positions[t[k] as usize], self.positions[t[(k + 1) % 3] as usize]);
                sum += f64::from(((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt());
            }
        }
        (sum / (3 * self.triangles.len()) as f64) as f32
    }
}

fn field<'a>(v: &'a Value, k: &str) -> Result<&'a Value> {
    v.get(k).with_context(|| format!("rig.json: no {k:?}"))
}

fn uint(v: &Value, k: &str) -> Result<usize> {
    field(v, k)?.as_u64().map(|n| n as usize).with_context(|| format!("rig.json: {k:?} is not a count"))
}

fn text(v: &Value, k: &str) -> Result<String> {
    Ok(field(v, k)?.as_str().with_context(|| format!("rig.json: {k:?} is not text"))?.to_string())
}

fn file_name(dir: &Path, v: &Value) -> Result<std::path::PathBuf> {
    let f = text(v, "file")?;
    ensure!(!f.contains('/') && !f.contains('\\') && f != ".." && !f.is_empty(), "rig.json: file {f:?} is not a plain name");
    Ok(dir.join(f))
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Read a FRIG1 folder.
pub fn read(dir: &Path) -> Result<Rig> {
    let path = dir.join("rig.json");
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).with_context(|| path.display().to_string())?)
        .with_context(|| path.display().to_string())?;
    ensure!(doc.get("format").and_then(Value::as_str) == Some("FRIG1"), "{}: not FRIG1", path.display());
    ensure!(doc.get("units").and_then(Value::as_str) == Some("m"), "{}: units are not metres", path.display());
    let length_m = field(&doc, "length_m")?.as_f64().context("rig.json: length_m")? as f32;
    ensure!(length_m.is_finite() && length_m > 0.0, "rig.json: length_m {length_m}");
    let stride = doc.get("vertex_stride").map_or(Ok(32), |v| v.as_u64().map(|n| n as usize).context("rig.json: vertex_stride"))?;
    ensure!(stride >= 24, "rig.json: vertex_stride {stride} is under the 24 bytes a vertex holds");
    let mut bones = Vec::new();
    for b in field(&doc, "bones")?.as_array().context("rig.json: bones")? {
        let parent = field(b, "parent")?.as_i64().context("rig.json: a bone's parent")?;
        ensure!(parent >= -1 && parent < bones.len() as i64, "rig.json: bone {} has parent {parent}, not an earlier bone", bones.len());
        bones.push(Bone { name: text(b, "name")?, parent: parent as i32 });
    }
    ensure!(!bones.is_empty() && bones.len() <= 256, "rig.json: {} bones (1 to 256)", bones.len());
    let mut meshes = Vec::new();
    for m in field(&doc, "meshes")?.as_array().context("rig.json: meshes")? {
        let (nv, nt) = (uint(m, "vertices")?, uint(m, "triangles")?);
        let file = file_name(dir, m)?;
        let b = std::fs::read(&file).with_context(|| file.display().to_string())?;
        ensure!(b.len() == nv * stride + nt * 12, "{}: {} bytes, not {nv} vertices of {stride} and {nt} triangles", file.display(), b.len());
        let mut mesh = Mesh { name: text(m, "name")?, positions: Vec::with_capacity(nv), colours: Vec::with_capacity(nv), joints: Vec::with_capacity(nv), weights: Vec::with_capacity(nv), triangles: Vec::with_capacity(nt) };
        for i in 0..nv {
            let o = i * stride;
            let p = [f32_at(&b, o), f32_at(&b, o + 4), f32_at(&b, o + 8)];
            ensure!(p.iter().all(|v| v.is_finite()), "{}: vertex {i} is not finite", file.display());
            let quad = |k: usize| [b[o + k], b[o + k + 1], b[o + k + 2], b[o + k + 3]];
            let (j, w) = (quad(16), quad(20));
            for k in 0..4 {
                ensure!(w[k] == 0 || usize::from(j[k]) < bones.len(), "{}: vertex {i} names joint {}", file.display(), j[k]);
            }
            ensure!(w.iter().map(|&x| u32::from(x)).sum::<u32>() > 0, "{}: vertex {i} has no weight", file.display());
            mesh.positions.push(p);
            mesh.colours.push(quad(12));
            mesh.joints.push(j);
            mesh.weights.push(w);
        }
        for t in 0..nt {
            let o = nv * stride + t * 12;
            let tri: [u32; 3] = std::array::from_fn(|k| u32::from_le_bytes([b[o + 4 * k], b[o + 4 * k + 1], b[o + 4 * k + 2], b[o + 4 * k + 3]]));
            ensure!(tri.iter().all(|&v| (v as usize) < nv), "{}: triangle {t} names a vertex past {nv}", file.display());
            mesh.triangles.push(tri);
        }
        meshes.push(mesh);
    }
    ensure!(!meshes.is_empty(), "rig.json: no meshes");
    let mut clips = Vec::new();
    for c in doc.get("clips").and_then(Value::as_array).cloned().unwrap_or_default() {
        let frames = uint(&c, "frames")?;
        let fps = field(&c, "fps")?.as_f64().context("rig.json: a clip's fps")? as f32;
        ensure!(fps.is_finite() && fps > 0.0 && frames > 0, "rig.json: clip with {frames} frames at {fps} fps");
        let file = file_name(dir, &c)?;
        let b = std::fs::read(&file).with_context(|| file.display().to_string())?;
        let n = frames * bones.len();
        ensure!(b.len() == n * 64, "{}: {} bytes, not {frames} frames x {} bones x 64", file.display(), b.len(), bones.len());
        let matrices: Vec<[f32; 16]> = (0..n).map(|i| std::array::from_fn(|k| f32_at(&b, i * 64 + 4 * k))).collect();
        ensure!(matrices.iter().all(|m| m.iter().all(|v| v.is_finite())), "{}: a matrix is not finite", file.display());
        let speed_mps = c.get("speed_mps").and_then(Value::as_f64).map(|v| v as f32);
        ensure!(speed_mps.is_none_or(|v| v.is_finite() && v >= 0.0), "rig.json: clip speed_mps {speed_mps:?}");
        clips.push(Clip { name: text(&c, "name")?, fps, frames, looped: c.get("loop").and_then(Value::as_bool).unwrap_or(true), speed_mps, matrices });
    }
    Ok(Rig { length_m, bones, meshes, clips })
}

/// Write `rig` as a FRIG1 folder (32-byte vertices, the last 8 zero).
pub fn write(dir: &Path, rig: &Rig) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut meshes = Vec::new();
    for (i, m) in rig.meshes.iter().enumerate() {
        let file = format!("mesh-{i}.bin");
        let mut b = Vec::with_capacity(m.positions.len() * 32 + m.triangles.len() * 12);
        for v in 0..m.positions.len() {
            for x in m.positions[v] {
                b.extend_from_slice(&x.to_le_bytes());
            }
            b.extend_from_slice(&m.colours[v]);
            b.extend_from_slice(&m.joints[v]);
            b.extend_from_slice(&m.weights[v]);
            b.extend_from_slice(&[0; 8]);
        }
        for t in &m.triangles {
            for x in t {
                b.extend_from_slice(&x.to_le_bytes());
            }
        }
        std::fs::write(dir.join(&file), b)?;
        meshes.push(json!({ "name": m.name, "vertices": m.positions.len(), "triangles": m.triangles.len(), "file": file }));
    }
    let mut clips = Vec::new();
    for (i, c) in rig.clips.iter().enumerate() {
        if c.matrices.len() != c.frames * rig.bones.len() {
            bail!("clip {}: {} matrices for {} frames x {} bones", c.name, c.matrices.len(), c.frames, rig.bones.len());
        }
        let file = format!("clip-{i}.bin");
        let b: Vec<u8> = c.matrices.iter().flat_map(|m| m.iter().flat_map(|x| x.to_le_bytes())).collect();
        std::fs::write(dir.join(&file), b)?;
        let mut clip = json!({ "name": c.name, "fps": c.fps, "frames": c.frames, "loop": c.looped, "file": file });
        if let Some(v) = c.speed_mps {
            clip["speed_mps"] = json!(v);
        }
        clips.push(clip);
    }
    let doc = json!({
        "format": "FRIG1", "units": "m", "length_m": rig.length_m, "vertex_stride": 32,
        "bones": rig.bones.iter().map(|b| json!({ "name": b.name, "parent": b.parent })).collect::<Vec<_>>(),
        "meshes": meshes, "clips": clips,
    });
    std::fs::write(dir.join("rig.json"), serde_json::to_string_pretty(&doc)?)?;
    Ok(())
}

/// A column-major rotation by `angle` about +z through `pivot` (metres).
pub fn turn_about_z(angle: f32, pivot: [f32; 3]) -> [f32; 16] {
    let (s, c) = angle.sin_cos();
    // p' = R (p - pivot) + pivot.
    let t = [pivot[0] - (c * pivot[0] - s * pivot[1]), pivot[1] - (s * pivot[0] + c * pivot[1]), 0.0];
    [c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, t[0], t[1], t[2], 1.0]
}

/// **The synthetic rig**: a two-bone cylinder of `radius` along +x from x = 0 to `2 * half`
/// (metres), resting on y = 0 and centred in z, `around` vertices a ring and a ring every
/// `step`; bone 0 (the root) holds the first half and bone 1 the second, blended linearly over
/// `blend` either side of the joint (x = `half`). Its clips turn bone 1 about the joint's axis
/// (+z, through the cylinder's middle): `walk` from 0 up to `bend` and back over 1 s (looped),
/// `graze` to `-bend` over 4 s (once). Colours: red on bone 0's side, blue on bone 1's.
pub fn bending_cylinder(radius: f32, half: f32, blend: f32, bend: f32, around: usize, step: f32) -> Rig {
    let rings = (2.0 * half / step).round().max(2.0) as usize;
    let mut m = Mesh { name: "full".into(), positions: Vec::new(), colours: Vec::new(), joints: Vec::new(), weights: Vec::new(), triangles: Vec::new() };
    let weight_of = |x: f32| -> u8 {
        let s = ((x - (half - blend)) / (2.0 * blend).max(1e-6)).clamp(0.0, 1.0);
        (s * 255.0).round() as u8
    };
    let vertex = |m: &mut Mesh, p: [f32; 3]| -> u32 {
        let w1 = weight_of(p[0]);
        m.positions.push(p);
        m.colours.push(if p[0] < half { [220, 40, 40, 255] } else { [40, 60, 220, 255] });
        m.joints.push([0, 1, 0, 0]);
        m.weights.push([255 - w1, w1, 0, 0]);
        (m.positions.len() - 1) as u32
    };
    let ring = |i: usize, k: usize| -> [f32; 3] {
        let a = std::f32::consts::TAU * k as f32 / around as f32;
        [2.0 * half * i as f32 / rings as f32, radius + radius * a.sin(), radius * a.cos()]
    };
    let mut ids = vec![vec![0u32; around]; rings + 1];
    for (i, row) in ids.iter_mut().enumerate() {
        for (k, id) in row.iter_mut().enumerate() {
            *id = vertex(&mut m, ring(i, k));
        }
    }
    for i in 0..rings {
        for k in 0..around {
            let (a, b, c, d) = (ids[i][k], ids[i][(k + 1) % around], ids[i + 1][k], ids[i + 1][(k + 1) % around]);
            m.triangles.push([a, c, b]);
            m.triangles.push([b, c, d]);
        }
    }
    for (i, end) in [(0usize, 0.0f32), (rings, 2.0 * half)] {
        let centre = vertex(&mut m, [end, radius, 0.0]);
        for k in 0..around {
            let (a, b) = (ids[i][k], ids[i][(k + 1) % around]);
            m.triangles.push(if i == 0 { [centre, a, b] } else { [centre, b, a] });
        }
    }
    let pivot = [half, radius, 0.0];
    let clip = |name: &str, frames: usize, looped: bool, angle: &dyn Fn(f32) -> f32| Clip {
        name: name.into(),
        fps: 60.0,
        frames,
        looped,
        speed_mps: None,
        matrices: (0..frames)
            .flat_map(|f| {
                let s = f as f32 / frames as f32;
                [rows_identity(), turn_about_z(angle(s), pivot)]
            })
            .collect(),
    };
    let mut walk = clip("walk", 60, true, &|s| bend * 0.5 * (1.0 - (std::f32::consts::TAU * s).cos()));
    walk.speed_mps = Some(2.0 * half);
    let graze = clip("graze", 240, false, &|s| -bend * (std::f32::consts::PI * s).sin());
    Rig {
        length_m: 2.0 * half,
        bones: vec![Bone { name: "root".into(), parent: -1 }, Bone { name: "tip".into(), parent: 0 }],
        meshes: vec![m],
        clips: vec![walk, graze],
    }
}

fn rows_identity() -> [f32; 16] {
    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("frig-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_written_rig_reads_back_the_same() {
        let rig = bending_cylinder(0.05, 0.2, 0.05, 1.2, 12, 0.02);
        let dir = scratch("roundtrip");
        write(&dir, &rig).unwrap();
        assert_eq!(read(&dir).unwrap(), rig);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_short_file_or_another_format_is_refused() {
        let rig = bending_cylinder(0.05, 0.2, 0.05, 1.2, 8, 0.05);
        let dir = scratch("refuse");
        write(&dir, &rig).unwrap();
        let clip = dir.join("clip-0.bin");
        let b = std::fs::read(&clip).unwrap();
        std::fs::write(&clip, &b[..b.len() - 4]).unwrap();
        assert!(read(&dir).unwrap_err().to_string().contains("clip-0.bin"));
        std::fs::write(&clip, &b).unwrap();
        let json = std::fs::read_to_string(dir.join("rig.json")).unwrap();
        std::fs::write(dir.join("rig.json"), json.replace("FRIG1", "FRIG0")).unwrap();
        assert!(read(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// SHREDDER-SIZE: a rig at `s` times its size poses every vertex at `s` times where the
    /// rig posed it (each clip, each frame: the same shape, bigger about the origin, feet on
    /// y = 0 staying there), and its length and walk speed are `s` times theirs.
    #[test]
    fn a_scaled_rig_poses_each_vertex_at_scale_times_where_it_was() {
        let rig = bending_cylinder(0.05, 0.2, 0.05, 1.2, 8, 0.05);
        let s = 4.0 / 3.0;
        let big = rig.scaled(s);
        assert!((big.length_m - s * rig.length_m).abs() < 1e-6);
        assert!((big.clip("walk").unwrap().speed_mps.unwrap() - s * rig.clip("walk").unwrap().speed_mps.unwrap()).abs() < 1e-6);
        assert_eq!(big.clip("graze").unwrap().speed_mps, None);
        let pose = |r: &Rig, clip: &str, t: f64, v: usize| -> [f32; 3] {
            let rows = r.clip(clip).unwrap().rows_at(t, r.bones.len(), 1.0);
            let (m, p) = (&r.meshes[0], r.meshes[0].positions[v]);
            let mut out = [0.0f32; 3];
            for k in 0..4 {
                let w = f32::from(m.weights[v][k]) / 255.0;
                let b = &rows[usize::from(m.joints[v][k])];
                for i in 0..3 {
                    out[i] += w * (b[i][0] * p[0] + b[i][1] * p[1] + b[i][2] * p[2] + b[i][3]);
                }
            }
            out
        };
        for (clip, t) in [("walk", 0.0), ("walk", 0.3), ("walk", 0.5), ("graze", 2.0)] {
            for v in (0..rig.meshes[0].positions.len()).step_by(7) {
                let (a, b) = (pose(&rig, clip, t, v), pose(&big, clip, t, v));
                for i in 0..3 {
                    assert!((b[i] - s * a[i]).abs() < 1e-5, "{clip} at {t}, vertex {v}: {b:?} vs {s} x {a:?}");
                }
            }
        }
        assert_eq!(rig.scaled(1.0), rig, "a scale of 1 is the rig");
    }

    #[test]
    fn a_clip_samples_between_frames_wraps_when_looped_and_holds_when_not() {
        let m = |x: f32| -> [f32; 16] { std::array::from_fn(|i| if i == 12 { x } else if i % 5 == 0 { 1.0 } else { 0.0 }) };
        let mut c = Clip { name: "c".into(), fps: 10.0, frames: 2, looped: true, speed_mps: None, matrices: vec![m(0.0), m(2.0)] };
        // Half way between frame 0 and 1; then between 1 and (wrapped) 0.
        assert!((c.rows_at(0.05, 1, 1.0)[0][0][3] - 1.0).abs() < 1e-6);
        assert!((c.rows_at(0.15, 1, 1.0)[0][0][3] - 1.0).abs() < 1e-6);
        // Translations in model units.
        assert!((c.rows_at(0.1, 1, 0.5)[0][0][3] - 4.0).abs() < 1e-6);
        c.looped = false;
        assert!((c.rows_at(9.0, 1, 1.0)[0][0][3] - 2.0).abs() < 1e-6);
        assert!((c.rows_at(-1.0, 1, 1.0)[0][0][3]).abs() < 1e-6);
    }
}
