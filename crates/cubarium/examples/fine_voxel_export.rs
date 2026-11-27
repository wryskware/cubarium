//! `fine_voxel_export` (BUILD-MODELS-2, 2026-11-26): a fine voxel model's **finest level** as
//! binary glTF (`.glb`), to turn round in Blender. `voxel_export` beside this reads baked `.cvm`
//! libraries only; this reads the fine path's `.fvx` with a palette file.
//!
//! ```text
//! fine_voxel_export MODELS OUT NAME...
//! ```
//!
//! - `MODELS`: a folder of `<name>.fvx` (FVX1) and `palette.json` (each material name's `srgb`
//!   and whether it `glows`), as `art/buildings/build_r2.py` writes.
//! - Writes `OUT/<name>.glb`: metres, y up, the model's anchor at the origin. The model's z
//!   (away from the viewer of its front) is glTF `-z`, as `voxel_export` maps it. Only faces
//!   with no neighbouring voxel are drawn, and coplanar faces of one colour are merged into
//!   rectangles, so a file stays small. Colours are `COLOR_0` (linear) on one matte material;
//!   each light colour is its own primitive whose material's `emissiveFactor` is that colour.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use cubarium::present::srgb_linear;
use serde_json::{Value, json};

struct Fvx {
    voxel_m: f32,
    materials: Vec<String>,
    cells: Vec<([i32; 3], u8)>,
}

fn read(path: &Path) -> Result<Fvx> {
    let b = std::fs::read(path).with_context(|| path.display().to_string())?;
    ensure!(b.get(..4) == Some(b"FVX1"), "{}: not FVX1", path.display());
    let voxel_m = f32::from_le_bytes(b[5..9].try_into()?);
    let mut at = 11usize;
    let n_mat = usize::from(b[at]);
    at += 1;
    let mut materials = Vec::new();
    for _ in 0..n_mat {
        let n = usize::from(b[at]);
        materials.push(String::from_utf8(b[at + 1..at + 1 + n].to_vec())?);
        at += 1 + n;
    }
    let n_bones = usize::from(b[at]);
    at += 1;
    for _ in 0..n_bones {
        at += 2 + usize::from(b[at]);
    }
    let n = u32::from_le_bytes(b[at..at + 4].try_into()?) as usize;
    at += 4;
    ensure!(b.len() == at + 9 * n, "{}: {} cells do not fill the file", path.display(), n);
    let cells = (0..n)
        .map(|k| {
            let o = at + 9 * k;
            let v = |i: usize| i32::from(i16::from_le_bytes([b[o + 2 * i], b[o + 2 * i + 1]]));
            ([v(0), v(1), v(2)], b[o + 6])
        })
        .collect();
    Ok(Fvx { voxel_m, materials, cells })
}

/// One primitive: its quads' corners, normals and colours.
#[derive(Default)]
struct Prim {
    pos: Vec<[f32; 3]>,
    normal: Vec<[f32; 3]>,
    colour: Vec<[f32; 3]>,
    index: Vec<u32>,
    emissive: Option<[f32; 3]>,
}

/// The model's open faces as merged rectangles, one primitive for the unlit colours and one a
/// light colour.
fn mesh(f: &Fvx, colours: &[([f32; 3], bool)]) -> Vec<Prim> {
    let mut lo = [i32::MAX; 3];
    let mut hi = [i32::MIN; 3];
    for (p, _) in &f.cells {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    let dims = [0, 1, 2].map(|a| (hi[a] - lo[a] + 1) as usize);
    let at = |p: [usize; 3]| p[0] + dims[0] * (p[1] + dims[1] * p[2]);
    let mut grid = vec![0u8; dims[0] * dims[1] * dims[2]];
    for (p, m) in &f.cells {
        grid[at([0, 1, 2].map(|a| (p[a] - lo[a]) as usize))] = m + 1;
    }
    // primitive 0: every colour that does not glow; then one per glowing material
    let mut prims = vec![Prim::default()];
    let mut prim_of = vec![0usize; colours.len()];
    for (m, (c, glows)) in colours.iter().enumerate() {
        if *glows {
            prim_of[m] = prims.len();
            prims.push(Prim { emissive: Some(*c), ..Prim::default() });
        }
    }
    let s = f.voxel_m;
    for d in 0..3 {
        let (u, v) = ((d + 1) % 3, (d + 2) % 3);
        for side in [false, true] {
            let mut mask = vec![0u8; dims[u] * dims[v]];
            for k in 0..dims[d] {
                for j in 0..dims[v] {
                    for i in 0..dims[u] {
                        let mut p = [0usize; 3];
                        (p[d], p[u], p[v]) = (k, i, j);
                        let m = grid[at(p)];
                        let open = m != 0 && {
                            let edge = if side { k + 1 == dims[d] } else { k == 0 };
                            edge || {
                                let mut q = p;
                                q[d] = if side { k + 1 } else { k - 1 };
                                grid[at(q)] == 0
                            }
                        };
                        mask[i + dims[u] * j] = if open { m } else { 0 };
                    }
                }
                for j in 0..dims[v] {
                    let mut i = 0;
                    while i < dims[u] {
                        let m = mask[i + dims[u] * j];
                        if m == 0 {
                            i += 1;
                            continue;
                        }
                        let mut w = 1;
                        while i + w < dims[u] && mask[i + w + dims[u] * j] == m {
                            w += 1;
                        }
                        let mut h = 1;
                        while j + h < dims[v] && (0..w).all(|x| mask[i + x + dims[u] * (j + h)] == m) {
                            h += 1;
                        }
                        for y in 0..h {
                            for x in 0..w {
                                mask[i + x + dims[u] * (j + y)] = 0;
                            }
                        }
                        let plane = (k + usize::from(side)) as f32;
                        let corner = |x: usize, y: usize| {
                            let mut p = [0f32; 3];
                            (p[d], p[u], p[v]) = (plane, x as f32, y as f32);
                            // metres from the anchor; the model's z is glTF -z
                            let m = [0, 1, 2].map(|a| (p[a] + lo[a] as f32) * s);
                            [m[0], m[1], -m[2]]
                        };
                        let mut n = [0f32; 3];
                        n[d] = if side { 1.0 } else { -1.0 };
                        n[2] = -n[2];
                        let mut quad = [corner(i, j), corner(i + w, j), corner(i + w, j + h), corner(i, j + h)];
                        // counter-clockwise seen from outside
                        let e1 = [0, 1, 2].map(|a| quad[1][a] - quad[0][a]);
                        let e2 = [0, 1, 2].map(|a| quad[3][a] - quad[0][a]);
                        let c = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                        if c[0] * n[0] + c[1] * n[1] + c[2] * n[2] < 0.0 {
                            quad.swap(1, 3);
                        }
                        let material = usize::from(m - 1);
                        let prim = &mut prims[prim_of[material]];
                        let base = prim.pos.len() as u32;
                        prim.pos.extend(quad);
                        prim.normal.extend([n; 4]);
                        prim.colour.extend([colours[material].0; 4]);
                        prim.index.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
                        i += w;
                    }
                }
            }
        }
    }
    prims.retain(|p| !p.index.is_empty());
    prims
}

fn glb(prims: &[Prim], name: &str) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors, mut materials, mut primitives) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut push = |bin: &mut Vec<u8>, bytes: Vec<u8>, target: u32| {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len(), "target": target}));
        bin.extend(bytes);
        views.len() - 1
    };
    let floats = |v: &[[f32; 3]]| v.iter().flatten().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    for p in prims {
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for q in &p.pos {
            for a in 0..3 {
                lo[a] = lo[a].min(q[a]);
                hi[a] = hi[a].max(q[a]);
            }
        }
        let first = accessors.len();
        let view = push(&mut bin, floats(&p.pos), 34962);
        accessors.push(json!({"bufferView": view, "componentType": 5126, "count": p.pos.len(), "type": "VEC3", "min": lo, "max": hi}));
        let view = push(&mut bin, floats(&p.normal), 34962);
        accessors.push(json!({"bufferView": view, "componentType": 5126, "count": p.normal.len(), "type": "VEC3"}));
        let view = push(&mut bin, floats(&p.colour), 34962);
        accessors.push(json!({"bufferView": view, "componentType": 5126, "count": p.colour.len(), "type": "VEC3"}));
        let view = push(&mut bin, p.index.iter().flat_map(|x| x.to_le_bytes()).collect(), 34963);
        accessors.push(json!({"bufferView": view, "componentType": 5125, "count": p.index.len(), "type": "SCALAR"}));
        let mut material = json!({"name": "matte", "pbrMetallicRoughness": {"metallicFactor": 0.0, "roughnessFactor": 1.0}});
        if let Some(e) = p.emissive {
            material["name"] = json!("light");
            material["emissiveFactor"] = json!(e);
        }
        materials.push(material);
        primitives.push(json!({"attributes": {"POSITION": first, "NORMAL": first + 1, "COLOR_0": first + 2}, "indices": first + 3, "material": materials.len() - 1}));
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let doc = json!({
        "asset": {"version": "2.0", "generator": "cubarium fine_voxel_export"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": name}],
        "meshes": [{"name": name, "primitives": primitives}],
        "materials": materials,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut text = doc.to_string().into_bytes();
    while text.len() % 4 != 0 {
        text.push(b' ');
    }
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend(b"glTF");
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("fine_voxel_export MODELS OUT NAME...");
    }
    let (dir, out) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]));
    std::fs::create_dir_all(&out)?;
    let palette: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("palette.json"))?)?;
    for name in &a[2..] {
        let f = read(&dir.join(format!("{name}.fvx")))?;
        let colours: Vec<([f32; 3], bool)> = f
            .materials
            .iter()
            .map(|m| {
                let e = palette.get(m).with_context(|| format!("{name}: material {m} has no colour"))?;
                let hex = e.get("srgb").and_then(Value::as_str).context("srgb")?;
                Ok((srgb_linear(u32::from_str_radix(hex.trim_start_matches('#'), 16)?), e.get("glows").and_then(Value::as_bool).unwrap_or(false)))
            })
            .collect::<Result<_>>()?;
        let prims = mesh(&f, &colours);
        let quads: usize = prims.iter().map(|p| p.index.len() / 6).sum();
        let bytes = glb(&prims, name);
        let path = out.join(format!("{name}.glb"));
        std::fs::write(&path, &bytes)?;
        println!("{}: {} voxels, {} rectangles, {} primitives, {:.1} KiB", path.display(), f.cells.len(), quads, prims.len(), bytes.len() as f64 / 1024.0);
    }
    Ok(())
}
