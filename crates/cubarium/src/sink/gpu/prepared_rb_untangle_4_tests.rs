//! RB-UNTANGLE-4: Astra's third review, on explicit inputs (CPU).
//!
//! Contract (`prepared.rs`): chunk meshes wait in groups of touching chunks (x round the ring,
//! z round a torus), and grouping a packet's chunks costs a look-up of each chunk's
//! neighbours, never a scan of every waiting chunk; meshes owed whole are asked of the pack
//! the moment they are owed, with no frame needed to take a batch; a plant pick's question is
//! answered only by its own world's side, and an older world's side never consumes a newer
//! world's question; the pack's classes are those the presenter's meshes were made from even
//! when its first pack after the split is a full one. Oracles: groups worked out by a
//! pairwise touch test, classes of the cells from scratch (`Solid::from_cells`).
#![forbid(unsafe_code)]

use super::*;

/// Whether chunks `a` and `b` touch (or are one), x round the ring, z round a torus: the
/// pairwise oracle.
fn touch(a: [u32; 3], b: [u32; 3], n: [u32; 3], wrap_z: bool) -> bool {
    (0..3).all(|k| {
        let d = a[k].abs_diff(b[k]);
        let d = if k == 0 || (k == 2 && wrap_z) { d.min(n[k] - d) } else { d };
        d <= 1
    })
}

/// The groups of `chunks` under the pairwise oracle, each sorted, sorted.
fn oracle_groups(chunks: &[[u32; 3]], n: [u32; 3], wrap_z: bool) -> Vec<Vec<[u32; 3]>> {
    let mut group: Vec<usize> = (0..chunks.len()).collect();
    loop {
        let mut moved = false;
        for a in 0..chunks.len() {
            for b in 0..chunks.len() {
                if touch(chunks[a], chunks[b], n, wrap_z) && group[b] > group[a] {
                    group[b] = group[a];
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
    }
    let mut out: std::collections::BTreeMap<usize, Vec<[u32; 3]>> = Default::default();
    for (k, c) in chunks.iter().enumerate() {
        out.entry(group[k]).or_default().push(*c);
    }
    let mut out: Vec<Vec<[u32; 3]>> = out.into_values().map(|mut g| {
        g.sort();
        g
    }).collect();
    out.sort();
    out
}

fn mesh(tag: usize) -> ChunkMesh {
    quads(tag, 1)
}

/// **Astra P1.3: grouping is linear, and still exact.** Chunks of a 512 × 256 × 512 world
/// (32 × 16 × 32 chunks) arrive over several packets, scattered by a fixed hash so that some
/// touch across the ring's seam, some across z (a torus in one run, a ring in the other) and
/// some bridge earlier groups. The groups waiting equal the pairwise oracle's. Then a whole
/// layer of 16,384 chunks (a 128 × 1 × 128-chunk world) merges as one group in one pass.
/// Rejects a seam split across groups or two far chunks grouped; the layer is Astra's scale
/// (134 million pair tests for a pairwise grouping; no time is pinned).
#[test]
fn grouping_is_linear_and_matches_the_pairwise_oracle() {
    for wrap_z in [false, true] {
        let mut pending = PendingMeshes::default();
        pending.set_grid((512, 256, 512), wrap_z);
        let n = [32, 16, 32];
        let mut all = Vec::new();
        let mut h = 0x9e37_79b9u32;
        for packet in 0..6 {
            let mut meshes = Vec::new();
            for _ in 0..60 {
                h ^= h << 13;
                h ^= h >> 17;
                h ^= h << 5;
                // Bias to the seams: x near 0 or 31, z near 0 or 31.
                let x = [0, 31, 1, 30, h % 32][(h >> 8) as usize % 5];
                let z = [0, 31, (h >> 12) % 32][(h >> 16) as usize % 3];
                let c = [x, (h >> 20) % 4, z];
                if !all.contains(&c) {
                    all.push(c);
                }
                meshes.push((c, mesh(packet)));
            }
            pending.merge(&CoreShape::Nothing, None, meshes, true);
        }
        let mut got: Vec<Vec<[u32; 3]>> = pending.group_chunks().into_iter().map(|mut g| {
            g.sort();
            g
        }).collect();
        got.sort();
        assert_eq!(got, oracle_groups(&all, n, wrap_z), "groups differ from the pairwise oracle (torus {wrap_z})");
        assert_eq!(pending.waiting().0, all.len(), "a chunk counted twice or lost");
    }

    let mut layer = PendingMeshes::default();
    layer.set_grid((128 * 16, 16, 128 * 16), false);
    let mut meshes = Vec::new();
    for z in 0..128 {
        for x in 0..128 {
            meshes.push(([x, 0, z], mesh(1)));
        }
    }
    layer.merge(&CoreShape::Nothing, None, meshes, true);
    assert_eq!(layer.group_chunks().len(), 1, "a connected layer split into groups");
    assert_eq!(layer.waiting(), (16_384, 16_384));
}

/// **Astra P1.2: recovery is asked the moment it is owed.** Meshes dropped for whole ones
/// (the pool had no room while paused: no frame will take a batch) are asked of the pack at
/// once, once; a full pack with no meshes likewise; a second drop before the answer asks no
/// more; whole meshes arriving clear the debt. Rejects a recovery that waits for
/// `take_mesh_batch` (a still camera on a paused world never calls it).
#[test]
fn recovery_is_asked_the_moment_meshes_are_owed() {
    let mut split = Split::default();
    split.meshes.set_grid((32, 16, 16), false);
    split.meshes.merge(&CoreShape::Nothing, None, vec![([0, 0, 0], mesh(1))], true);
    split.meshes.drop_for_whole();
    split.ask_owed();
    assert_eq!(split.whole_asked, 1, "the drop asked nothing of the pack");
    split.ask_owed();
    assert_eq!(split.whole_asked, 1, "asked twice for one debt");
    let cells = vec![[0u8; 4]; 32 * 16 * 16];
    let whole = cubarium_gpu::wgpu_backend::mesh_core::MeshPrep::new([32, 16, 16], false, &cells).whole();
    split.meshes.merge(&CoreShape::Nothing, Some(Box::new(whole)), Vec::new(), true);
    assert!(!split.meshes.owed && split.meshes.pending(), "the whole did not settle the debt");
    split.meshes.merge(&CoreShape::Whole, None, Vec::new(), true);
    split.ask_owed();
    assert_eq!(split.whole_asked, 2, "a full pack with no meshes asked nothing");
}

/// **Astra P2.6: a world switch never loses the new world's plant question.** The new world
/// (2) asks while the old world's pack worker (1) still answers: it leaves the question, and
/// the new world's side answers it. An old world's question left behind is dropped by the new
/// side, unanswered; cleared on install, nothing waits. Rejects the old side consuming (and
/// rejecting) the new world's question for good.
#[test]
fn the_plant_question_survives_a_world_switch() {
    let ask = StandAsk::default();
    let got = Mutex::new(Vec::new());
    let put = |serial: u64, generation: u64, stand: Option<u64>| got.lock().unwrap().push((serial, generation, stand));
    ask.ask(3, 2, [5, 0, 0]);
    assert!(!ask.answer(1, |_| Some(1), put), "the old world's side answered the new world's question");
    assert!(ask.waiting(), "the old world's side consumed the new world's question");
    assert!(ask.answer(2, |c| Some(u64::from(c[0])), put));
    assert_eq!(*got.lock().unwrap(), vec![(3, 2, Some(5))]);
    ask.ask(4, 1, [6, 0, 0]);
    assert!(!ask.answer(2, |_| Some(9), put), "an old world's question answered by the new world");
    assert!(!ask.waiting(), "an old world's question left waiting forever");
    ask.ask(5, 2, [6, 0, 0]);
    ask.clear();
    assert!(!ask.waiting());
    assert_eq!(got.lock().unwrap().len(), 1);
}
