//! FINE-SIZE (independent test pass): the shipped fine rigs' registry entries against their
//! own files and meshes, and the law the frondgrazer's welded meshes rest on.
#![forbid(unsafe_code)]

/// The rig folder a shipped entry names, under `CUBARIUM_RIG_ROOT` or the checkout (as the
/// `tests` module's own helper).
fn real_rig(entry: super::super::FineRig) -> super::super::FineRig {
    let root = std::env::var_os("CUBARIUM_RIG_ROOT").map_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), std::path::PathBuf::from);
    super::super::FineRig { dir: root.join(&entry.dir), ..entry }
}

/// The most a mesh vertex sits off the lattice of `pitch`
/// (model units) through its first vertex, in pitches (0: every vertex on it; 0.5 the most).
fn off_lattice(points: &[[f32; 3]], pitch: f32) -> f32 {
    let o = points[0];
    points
        .iter()
        .flat_map(|p| (0..3).map(move |a| (p[a] - o[a]) / pitch))
        .map(|q| (q - q.round()).abs())
        .fold(0.0, f32::max)
}

/// FINE-SIZE: every rig entry the registry ships names a chain that ends at the world
/// voxel (per_world a power of two, levels = log2(per_world) + 1: what each entry's doc
/// says, "N levels down to the world voxel"), agrees with the `per_world` and `levels` its
/// own rig.json states (young and old folders), and, where the rig states them (made as
/// "stage 1's model, voxel for voxel", `org_rig.py`), its full mesh is cells of exactly
/// the entry's fine voxel: every vertex on the lattice of world voxel / per_world, and not
/// all on the lattice twice as coarse. A registry still at 64 over a mesh of x32 cells
/// (or at 32 over a mesh of x64 cells) draws the body at the wrong detail or wastes it.
/// The world voxel is the 0.125 m the rigs here are made and loaded at.
#[test]
fn every_shipped_rig_entry_agrees_with_its_rig_and_its_mesh_is_cells_of_its_fine_voxel() {
    let config = super::super::FineConfig::default();
    assert!(!config.rigs.is_empty());
    let world_m = 0.125f32;
    let mut lattice_checked = 0;
    for (name, entry) in &config.rigs {
        let entry = real_rig(entry.clone());
        let per = entry.per_world;
        assert!(per.is_power_of_two(), "{name}: per_world {per} is not a power of two");
        assert_eq!(entry.levels, per.ilog2() + 1, "{name}: {} levels from 1/{per} do not end at the world voxel", entry.levels);
        let mut dirs = vec![entry.dir.clone()];
        if !entry.old_dir.as_os_str().is_empty() {
            dirs.push(real_rig(super::super::FineRig { dir: entry.old_dir.clone(), ..entry.clone() }).dir);
        }
        for dir in dirs {
            let doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("rig.json")).unwrap()).unwrap();
            let stated = |k: &str| doc.get(k).and_then(serde_json::Value::as_u64);
            if let Some(p) = stated("per_world") {
                assert_eq!(p, u64::from(per), "{name} ({}): rig.json per_world against the registry's", dir.display());
            }
            if let Some(l) = stated("levels") {
                assert_eq!(l, u64::from(entry.levels), "{name} ({}): rig.json levels against the registry's", dir.display());
            }
            if stated("per_world").is_none() {
                continue;
            }
            let rig = cubarium_gpu::frig::read(&dir).unwrap();
            let pts: Vec<[f32; 3]> = rig.meshes[0].positions.iter().map(|p| p.map(|v| v * entry.scale as f32 / world_m)).collect();
            let fine = 1.0 / per as f32;
            let on = off_lattice(&pts, fine);
            eprintln!("{name} ({}): full mesh off the 1/{per} lattice by at most {on:.4} of a fine voxel", dir.display());
            // A mesh on the wrong lattice is half a pitch off; the generators' own rounding is
            // a few hundredths (printed above).
            assert!(on <= 0.1, "{name} ({}): the full mesh is not cells of 1/{per} of a world voxel (a vertex {on:.3} fine voxels off)", dir.display());
            if per > 1 {
                let coarse = off_lattice(&pts, 2.0 * fine);
                assert!(coarse >= 0.25, "{name} ({}): every vertex is on the 1/{} lattice: the mesh is coarser than per_world {per}", dir.display(), per / 2);
            }
            lattice_checked += 1;
        }
    }
    assert!(lattice_checked >= 1, "no shipped rig states its per_world: the lattice check ran on none");
}

/// A small mesh's attributes: `n` vertices (positions in metres, colours, a pair of joints
/// of 4 bones and its weights), and triangles over them.
type SoupParts = (Vec<([u8; 3], [u8; 3], (u8, u8, u8))>, Vec<(usize, usize, usize)>);

/// The mesh of `parts` with its vertices shared as given, every vertex some triangle's
/// (unreferenced ones dropped: one would widen the mesh's box), and the same triangles
/// each with three vertices of its own, in the same order.
fn welded_and_unwelded(parts: &SoupParts) -> (cubarium_gpu::frig::Mesh, cubarium_gpu::frig::Mesh) {
    let (verts, tris) = parts;
    let n = verts.len();
    let tris: Vec<[usize; 3]> = tris.iter().map(|&(a, b, c)| [a % n, b % n, c % n]).collect();
    let mut used: Vec<usize> = tris.iter().flatten().copied().collect();
    used.sort_unstable();
    used.dedup();
    let new_index = |v: usize| used.binary_search(&v).unwrap() as u32;
    // 1/32 of a 0.125 m world voxel a step: off the 1/8 lattice the test voxelises at.
    let step = 0.125f32 / 32.0;
    let mut welded = cubarium_gpu::frig::Mesh { name: "welded".into(), positions: vec![], colours: vec![], joints: vec![], weights: vec![], triangles: vec![] };
    for &v in &used {
        let (p, c, (j0, j1, w)) = verts[v];
        welded.positions.push(p.map(|x| f32::from(x) * step));
        welded.colours.push([c[0], c[1], c[2], 255]);
        welded.joints.push([j0 % 4, j1 % 4, 0, 0]);
        welded.weights.push([w, 255 - w, 0, 0]);
    }
    welded.triangles = tris.iter().map(|t| t.map(new_index)).collect();
    let mut soup = cubarium_gpu::frig::Mesh { name: "unwelded".into(), ..welded.clone() };
    soup.positions.clear();
    soup.colours.clear();
    soup.joints.clear();
    soup.weights.clear();
    soup.triangles.clear();
    for t in &welded.triangles {
        let mut own = [0u32; 3];
        for (k, &v) in t.iter().enumerate() {
            let v = v as usize;
            own[k] = soup.positions.len() as u32;
            soup.positions.push(welded.positions[v]);
            soup.colours.push(welded.colours[v]);
            soup.joints.push(welded.joints[v]);
            soup.weights.push(welded.weights[v]);
        }
        soup.triangles.push(own);
    }
    (welded, soup)
}

/// FINE-SIZE (the frondgrazer's welded meshes, claimed lossless): sharing a mesh's
/// vertices between its triangles changes nothing the engine builds from it. A small
/// random mesh and the same triangles each with three vertices of their own make the same
/// skinned chain (every level's cells, colours, bones and weights, its palette and box:
/// `Model` equal) and pose to the same triangle corners. The law holds only for meshes
/// whose every vertex some triangle uses (the box reads every vertex); the generator keeps
/// to that, as the shipped weld does.
#[test]
fn sharing_a_meshs_vertices_changes_neither_its_skinned_chain_nor_its_posed_triangles() {
    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngSeed, TestRunner};
    let mut runner = TestRunner::new(Config { cases: 24, rng_seed: RngSeed::Fixed(0x46_53_5a_45), failure_persistence: None, ..Config::default() });
    let vertex = (any::<[u8; 3]>().prop_map(|p| p.map(|x| x % 24)), any::<[u8; 3]>(), (0u8..4, 0u8..4, any::<u8>()));
    let parts = (prop::collection::vec(vertex, 3..9), prop::collection::vec((0usize..9, 0usize..9, 0usize..9), 1..10));
    let bones: Vec<cubarium_gpu::frig::Bone> = (0..4).map(|i| cubarium_gpu::frig::Bone { name: format!("b{i}"), parent: i - 1 }).collect();
    let pose: Vec<cubarium_gpu::frig::Rows> = (0..4)
        .map(|i| {
            let (s, c) = (0.3 * i as f32).sin_cos();
            [[c, -s, 0.0, 0.1 * i as f32], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, -0.05 * i as f32]]
        })
        .collect();
    // How many cases shared a vertex and built a chain: the law is not tested on meshes the
    // generator never shares, nor on two identical errors alone.
    let shared_and_built = std::cell::Cell::new(0);
    runner
        .run(&parts, |parts| {
            let (welded, soup) = welded_and_unwelded(&parts);
            let rig = |m: cubarium_gpu::frig::Mesh| cubarium_gpu::frig::Rig { length_m: 0.125, bones: bones.clone(), meshes: vec![m], clips: vec![] };
            let (a, b) = (rig(welded.clone()), rig(soup.clone()));
            let chain = |r: &cubarium_gpu::frig::Rig| cubarium_gpu::fine_skin::model_sized("m", r, 0.125, 8, 4, true).map_err(|e| e.to_string());
            let (ca, cb) = (chain(&a), chain(&b));
            if ca.is_ok() && welded.positions.len() < soup.positions.len() {
                shared_and_built.set(shared_and_built.get() + 1);
            }
            prop_assert_eq!(ca, cb);
            let corners = |m: &cubarium_gpu::frig::Mesh| -> Vec<[f32; 3]> {
                let at = cubarium_gpu::fine_live::skin(m, &pose, 0.125);
                m.triangles.iter().flat_map(|t| t.map(|v| at[v as usize])).collect()
            };
            prop_assert_eq!(corners(&welded), corners(&soup));
            Ok(())
        })
        .unwrap();
    assert!(shared_and_built.get() >= 12, "only {} of 24 cases shared a vertex and built a chain", shared_and_built.get());
}
