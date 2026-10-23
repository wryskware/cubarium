//! **How the vine blooms cut the cover on a saved world** (POLLINATION-3): the connected vine
//! patches (covered faces of one direction in one bloom root cube, joined voxel to voxel,
//! diagonals included), their sizes, and the blooms each patch is cut into.
//!
//! `cargo run --release -p cubarium-voxel-flora --example bloom_patches -- <save dir>`
//! (a directory holding `world.bin` and `flora.bin`; read only). `--steps N` also times `N`
//! plant steps on copies, blooms on and off.

use std::collections::BTreeMap;

use cubarium_voxel::World;
use cubarium_voxel_flora::{Face, FaceDir};
use rustc_hash::{FxHashMap, FxHashSet};

fn main() -> anyhow::Result<()> {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("usage: bloom_patches <save dir>"));
    let read = |n: &str| -> anyhow::Result<Vec<u8>> { Ok(std::fs::read(dir.join(n))?) };
    let world = World::load(&read("world.bin")?)?;
    let mut flora = cubarium_voxel_flora::snapshot::decode_in_world(&read("flora.bin")?, &world)?;
    // Index the layer (a visit to an uncovered face books nothing).
    let probe = Face::new(0, 0, 0, FaceDir::Down);
    assert!(flora.view().cover.face(probe).is_none());
    let t0 = std::time::Instant::now();
    let _ = flora.visit_face(probe);
    let built_ms = t0.elapsed().as_secs_f64() * 1e3;
    let shape = flora.config().vine_bloom_shape();
    let wc = world.config();
    println!("world {}x{}x{} voxel_m {} shape {:?} faces {}", wc.width, wc.height, wc.depth, wc.voxel_m, shape, flora.view().cover.face_count());
    println!("index build (blooms included) {built_ms:.1} ms");
    let steps: Option<usize> = std::env::args().skip_while(|a| a != "--steps").nth(1).map(|n| n.parse().expect("--steps N"));
    if let Some(n) = steps {
        for on in [true, false] {
            let mut f = flora.clone();
            if !on {
                let mut c = f.config().clone();
                c.latticevine.faces_per_bloom = 0.0;
                f.set_config_rebinned(c);
                let _ = f.visit_face(probe);
            }
            let mut w = world.clone();
            let before = f.view().cover.face_count();
            let t = std::time::Instant::now();
            for _ in 0..n {
                f.step(&mut w);
            }
            let ms = t.elapsed().as_secs_f64() * 1e3 / n as f64;
            println!("blooms {}: {n} plant steps {ms:.3} ms/step, faces {before} -> {}", if on { "on" } else { "off" }, f.view().cover.face_count());
        }
    }
    let root = shape.root.max(1);
    let cover = &flora.view().cover;
    let faces: Vec<Face> = cover.iter().map(|c| c.face).collect();
    let set: FxHashSet<Face> = faces.iter().copied().collect();
    let cube = |f: Face| (f.dir as u8, f.x / root, f.y / root, f.z / root);
    // Connected patches: same direction, same root cube, voxels within one step on each axis.
    let mut patch_of: FxHashMap<Face, usize> = FxHashMap::default();
    let mut patches: Vec<Vec<Face>> = Vec::new();
    for &f in &faces {
        if patch_of.contains_key(&f) {
            continue;
        }
        let id = patches.len();
        let mut members = vec![f];
        patch_of.insert(f, id);
        let mut i = 0;
        while i < members.len() {
            let g = members[i];
            i += 1;
            for dx in -1i64..=1 {
                for dy in -1i64..=1 {
                    for dz in -1i64..=1 {
                        let (x, y, z) = (i64::from(g.x) + dx, i64::from(g.y) + dy, i64::from(g.z) + dz);
                        if x < 0 || y < 0 || z < 0 {
                            continue;
                        }
                        let n = Face::new(x as u32, y as u32, z as u32, g.dir);
                        if set.contains(&n) && cube(n) == cube(g) && !patch_of.contains_key(&n) {
                            patch_of.insert(n, id);
                            members.push(n);
                        }
                    }
                }
            }
        }
        patches.push(members);
    }
    let total = faces.len() as f64;
    let mut sizes: Vec<usize> = patches.iter().map(Vec::len).collect();
    sizes.sort_unstable();
    let pct = |p: f64| sizes[((sizes.len() - 1) as f64 * p) as usize];
    println!(
        "patches {} faces/patch mean {:.1} face-weighted mean {:.1} p50 {} p90 {} p99 {} max {}",
        sizes.len(),
        total / sizes.len() as f64,
        sizes.iter().map(|&k| (k * k) as f64).sum::<f64>() / total,
        pct(0.5),
        pct(0.9),
        pct(0.99),
        sizes.last().unwrap()
    );
    // Root cubes: faces per cube.
    let mut per_cube: FxHashMap<(u8, u32, u32, u32), usize> = FxHashMap::default();
    for &f in &faces {
        *per_cube.entry(cube(f)).or_default() += 1;
    }
    let cubes = per_cube.len();
    println!(
        "root cubes (per direction) holding cover {} faces/cube mean {:.1} face-weighted {:.1}",
        cubes,
        total / cubes as f64,
        per_cube.values().map(|&k| (k * k) as f64).sum::<f64>() / total
    );
    // Blooms: current grouping.
    let mut bloom_size: FxHashMap<Face, usize> = FxHashMap::default();
    for &f in &faces {
        *bloom_size.entry(cover.bloom_of(f)).or_default() += 1;
    }
    println!(
        "blooms {} faces/bloom mean {:.2} face-weighted {:.1}",
        bloom_size.len(),
        total / bloom_size.len() as f64,
        bloom_size.values().map(|&k| (k * k) as f64).sum::<f64>() / total
    );
    // By patch size band: faces, blooms touching the patch, ideal blooms.
    let bands: [(usize, usize); 8] = [(1, 1), (2, 4), (5, 9), (10, 19), (20, 29), (30, 59), (60, 119), (120, usize::MAX)];
    let target = shape.target.max(1.0);
    println!("band       patches  faces  share  blooms-in-band  faces/bloom  ideal(faces/bloom)  blooms-shared-with-other-patches");
    for (lo, hi) in bands {
        let ps: Vec<&Vec<Face>> = patches.iter().filter(|p| (lo..=hi).contains(&p.len())).collect();
        if ps.is_empty() {
            continue;
        }
        let n: usize = ps.iter().map(|p| p.len()).sum();
        // Pieces: the patch's faces split by bloom name.
        let mut pieces = 0usize;
        let mut shared = 0usize;
        let mut ideal = 0usize;
        for p in &ps {
            let mut by: BTreeMap<Face, usize> = BTreeMap::new();
            for &f in p.iter() {
                *by.entry(cover.bloom_of(f)).or_default() += 1;
            }
            pieces += by.len();
            shared += by.iter().filter(|(b, k)| bloom_size[b] != **k).count();
            ideal += ((p.len() as f64 / target).round() as usize).max(1);
        }
        let hi_s = if hi == usize::MAX { "+".to_string() } else { hi.to_string() };
        println!(
            "{lo:>4}-{hi_s:<5} {:>8} {:>6} {:>5.1}% {:>15} {:>12.1} {:>19.1} {:>8}",
            ps.len(),
            n,
            100.0 * n as f64 / total,
            pieces,
            n as f64 / pieces as f64,
            n as f64 / ideal as f64,
            shared
        );
    }
    let big: usize = patches.iter().filter(|p| p.len() >= 30).map(Vec::len).sum();
    println!("share of faces in patches >= 30: {:.1}%", 100.0 * big as f64 / total);
    // What a patch-true cut would give: patches < 2T one bloom, bigger ones in round(n/T) pieces.
    let ideal_blooms: usize = patches.iter().map(|p| if (p.len() as f64) < 2.0 * target { 1 } else { (p.len() as f64 / target).round() as usize }).sum();
    println!("patch-true cut: {} blooms, {:.2} faces/bloom", ideal_blooms, total / ideal_blooms as f64);
    Ok(())
}
