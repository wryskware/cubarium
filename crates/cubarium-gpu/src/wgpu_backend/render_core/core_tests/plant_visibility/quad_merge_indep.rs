//! QUAD-MERGE-TESTS (independent pass over QUAD-MERGE): **a grown plant's fine model drawn from
//! merged quads looks the same as each voxel face drawn alone.**
//!
//! Requirement (Wrysk, 2026-12-08: "merging faces into larger quads ... same look, faster
//! frames"): runs of coplanar adjacent faces become one quad, and every pixel a plant covers
//! still names the face the per-face drawing names there.
//!
//! - `quad_merge_indep_cpu_*` (no device): a level's quads tile its faces exactly once, each a
//!   rectangle of one direction laid along the shader's own `FV_U` / `FV_V` (read from
//!   `rcore_fine.wgsl`, not from `fine.rs`), one key, one block, a side quad at one height, at
//!   most 32 a side, and greedy (no two quads that could be one along U, or along V for a top).
//! - The device tests (skip without an adapter) compare a frame drawn from the merged model
//!   with the same frame drawn from the same faces with the quads dropped (the faces in the
//!   same order, so a sample's face index means the same face in both arms), at every quarter
//!   turn, two levels, the hand-over dither and an entry mid-change; and after the model arena
//!   grows, shrinks (moving the plant's ranges) and has the model put in place again.
//!
//! Oracle for a sample pair that differs (the plant layer is 2 x 2 samples a pixel):
//! - same entry, face and crease cell, depth apart by at most [`DEPTH_TOL`]: float noise;
//! - the two faces touch (their closed squares meet), or one face's crease cells are
//!   neighbours, or one arm has no fine sample there: a sample middle within float error of an
//!   edge both drawings share, which the rasteriser's edge rule and the quad's interpolated
//!   `floor` may give to different sides. Their count is bounded by [`EDGE_SHARE`];
//! - two faces that do not touch, at depths apart, at a sway crack's edge ([`crack_edge`]): the
//!   nearer face's own samples within a sample in the drawing that misses it, the sample in that
//!   face's top or bottom crease row; counted among the edge samples too;
//! - anything else (another entry, a face not touching the right one off a crack's edge, a
//!   deeper gap) fails.
//! And a pixel whose colour or pick differs must hold a differing sample (the plant shade reads
//! a pixel's own samples, `rcore_plant.wgsl`'s `plantGroups`).
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Level, Model, ModelSpec, quad_parts, word_face, word_voxel};
use crate::wgpu_backend::render_core::fine::{MorphState, PlantMorph, PlantTiming, MORPH_STATES};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

const FINE_WGSL: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/shaders/rcore_fine.wgsl"));

/// The shader's per-face vectors `const NAME = array(vec3(..), ..)` (six of them).
fn shader_vectors(name: &str) -> [[i64; 3]; 6] {
    let line = FINE_WGSL.lines().find(|l| l.starts_with(&format!("const {name} = array("))).unwrap_or_else(|| panic!("rcore_fine.wgsl lacks {name}"));
    let nums: Vec<i64> = line
        .replace("vec3", "")
        .split(|c: char| !(c.is_ascii_digit() || c == '-' || c == '.'))
        .filter(|s| !s.is_empty() && s.chars().any(|c| c.is_ascii_digit()))
        .map(|s| s.parse::<f64>().expect("a number") as i64)
        .collect();
    assert_eq!(nums.len(), 18, "{name}: six vec3s");
    std::array::from_fn(|f| [nums[3 * f], nums[3 * f + 1], nums[3 * f + 2]])
}

/// xorshift64*, so every generated case replays from its seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + self.below((hi - lo) as u64) as i32
    }
}

/// The laws a merged level obeys (requirement 7 and the shapes behind 2 and 4), against the
/// faces it had before. A level without quads is taken as one quad a face in its own order.
fn check_level(what: &str, level: &Level, before: &[[u32; 2]], block: i64, min: [i32; 3], key: &dyn Fn([u32; 2]) -> Option<u32>) {
    let (fu, fv) = (shader_vectors("FV_U"), shader_vectors("FV_V"));
    // No gaps, no doubles: the same faces, each once.
    let mut a = before.to_vec();
    let mut b = level.faces.clone();
    a.sort_unstable();
    b.sort_unstable();
    assert_eq!(a, b, "{what}: the merged level holds exactly its faces");
    let quads: Vec<(u32, u32, u32)> = if level.quads.is_empty() {
        assert_eq!(level.faces, before, "{what}: a level left unmerged keeps its faces as they were");
        (0..level.faces.len() as u32).map(|i| (i, 1, 1)).collect()
    } else {
        level.quads.iter().map(|&q| quad_parts(q)).collect()
    };
    let voxel = |i: u32| word_voxel(level.faces[i as usize][0]).map(i64::from);
    let cell = |p: [i64; 3]| [0, 1, 2].map(|x| (i64::from(min[x]) + p[x]).div_euclid(block));
    let mut next = 0u32;
    for &(first, w, h) in &quads {
        assert_eq!(first, next, "{what}: quads tile the faces in order");
        assert!((1..=32).contains(&w) && (1..=32).contains(&h), "{what}: a quad {w} x {h}");
        next += w * h;
        let d = word_face(level.faces[first as usize][0]) as usize;
        let c0 = voxel(first);
        let k0 = key(level.faces[first as usize]);
        for row in 0..h {
            for col in 0..w {
                let i = first + row * w + col;
                let f = level.faces[i as usize];
                assert_eq!(word_face(f[0]) as usize, d, "{what}: a quad's faces share a direction");
                let want = [0, 1, 2].map(|x| c0[x] + i64::from(col) * fu[d][x] + i64::from(row) * fv[d][x]);
                assert_eq!(voxel(i), want, "{what}: face {col}, {row} of a quad at {c0:?} (direction {d}) lies along the shader's U and V");
                if w * h > 1 {
                    assert!(k0.is_some() && key(f) == k0, "{what}: a quad joins faces of one key, never one keyed None");
                }
                assert_eq!(cell(want), cell(c0), "{what}: a quad stays in one block of {block}");
                if d != 2 && d != 3 {
                    assert_eq!(want[1], c0[1], "{what}: a side quad stands at one height");
                }
            }
        }
    }
    assert_eq!(next as usize, level.faces.len(), "{what}: the quads cover every face");
    // Greedy: a quad stops along U (its first row) only at a face it could not take, and a top
    // or bottom quad stops along V only at a row it could not take whole. A quad that starts
    // just past it with the same key in the same block would have been taken.
    let starts: std::collections::HashMap<(usize, [i64; 3]), usize> =
        quads.iter().enumerate().map(|(n, &(first, _, _))| ((word_face(level.faces[first as usize][0]) as usize, voxel(first)), n)).collect();
    for &(first, w, h) in &quads {
        let d = word_face(level.faces[first as usize][0]) as usize;
        let c0 = voxel(first);
        let k0 = key(level.faces[first as usize]);
        if k0.is_none() {
            continue;
        }
        let along_u = [0, 1, 2].map(|x| c0[x] + i64::from(w) * fu[d][x]);
        if let Some(&n) = starts.get(&(d, along_u)) {
            let (bf, _, _) = quads[n];
            let joinable = key(level.faces[bf as usize]) == k0 && cell(along_u) == cell(c0) && w < 32;
            assert!(!joinable, "{what}: the quad at {c0:?} (direction {d}, {w} x {h}) stops where a quad of its key in its block starts");
        }
        if d == 2 || d == 3 {
            let along_v = [0, 1, 2].map(|x| c0[x] + i64::from(h) * fv[d][x]);
            if let Some(&n) = starts.get(&(d, along_v)) {
                let (bf, bw, _) = quads[n];
                let joinable = bw >= w && key(level.faces[bf as usize]) == k0 && cell(along_v) == cell(c0) && h < 32;
                assert!(!joinable, "{what}: the top quad at {c0:?} ({w} x {h}) stops under a row of its key in its block");
            }
        }
    }
}

fn level_of(g: &Grid) -> Level {
    let mut l = Level { size: 1.0, origin: [0.0; 3], dims: g.dims, voxels: 0, faces: g.faces(0.5, false).unwrap(), skin: Vec::new(), quads: Vec::new() };
    l.sort_by_direction();
    l
}

/// **Requirement 7 (and the shapes of 2 and 4), over generated small models**: unions of a few
/// boxes with holes, off the blocks' grid (min from -6 to 5), blocks of 1 to 64, keys all one,
/// or two keys and `None` by a hash of the face. Every level's quads tile its faces exactly
/// once as the laws above say. Rejects a merge that drops or doubles a face, lays a quad
/// against the shader's U or V, lets a side quad span two heights, crosses a block or a key,
/// overflows 32, or stops (or never starts) merging where it could go on.
#[test]
fn quad_merge_indep_cpu_quads_tile_a_level_as_greedy_rectangles_of_mergeable_faces() {
    let mut merged_any = 0usize;
    for seed in 0..160u64 {
        let mut rng = Rng::new(seed);
        let min = [rng.range(-6, 6), rng.range(-6, 6), rng.range(-6, 6)];
        let mut cells = std::collections::BTreeSet::new();
        for _ in 0..1 + rng.below(3) {
            let lo = [0, 1, 2].map(|_| rng.range(0, 5));
            let hi = lo.map(|v| v + rng.range(1, 7));
            for x in lo[0]..hi[0] {
                for y in lo[1]..hi[1] {
                    for z in lo[2]..hi[2] {
                        if rng.below(10) != 0 {
                            cells.insert([min[0] + x, min[1] + y, min[2] + z]);
                        }
                    }
                }
            }
        }
        if cells.is_empty() {
            continue;
        }
        let g = Grid::from_cells(cells.iter().map(|&p| (p, 0u16, 0u8)));
        let block = [1i64, 2, 3, 4, 5, 8, 64][rng.below(7) as usize];
        let salt = rng.next();
        let mode = rng.below(3);
        let key = move |f: [u32; 2]| -> Option<u32> {
            if mode == 0 {
                return Some(0);
            }
            let h = (u64::from(f[0]) ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
            match h % 6 {
                0 => None,
                1 | 2 => Some(1),
                _ => Some(0),
            }
        };
        let mut l = level_of(&g);
        let before = l.faces.clone();
        l.merge_quads(block as u32, g.min, key);
        merged_any += usize::from(!l.quads.is_empty());
        check_level(&format!("seed {seed} (block {block}, min {:?}, keys {mode})", g.min), &l, &before, block, g.min, &key);
    }
    assert!(merged_any > 80, "the generated models merge ({merged_any} of 160)");
    // A run longer than a quad's widest: a 40-voxel bar's top, bottom and long sides each split
    // into the fewest quads a 32-wide limit allows, two.
    let g = Grid::from_cells((0..40).map(|x| ([x, 0, 0], 0u16, 0u8)));
    let mut l = level_of(&g);
    let before = l.faces.clone();
    l.merge_quads(64, g.min, |_| Some(0));
    check_level("a 40-voxel bar", &l, &before, 64, g.min, &|_| Some(0));
    for d in [2u32, 3, 4, 5] {
        let n = l.quads.iter().filter(|&&q| word_face(l.faces[quad_parts(q).0 as usize][0]) == d).count();
        assert_eq!(n, 2, "a 40-voxel bar's direction {d} is two quads");
    }
}

/// **Requirement 2, worked**: a wall 4 wide and 3 tall (and one deep) merges each long side
/// into three quads, one a height, never one 4 x 3; its top and bottom (one row) into one each.
#[test]
fn quad_merge_indep_cpu_a_wall_merges_its_sides_one_row_a_height() {
    let g = Grid::from_cells((0..4).flat_map(|x| (0..3).map(move |y| ([x, y, 0], 0u16, 0u8))));
    let mut l = level_of(&g);
    let before = l.faces.clone();
    l.merge_quads(16, g.min, |_| Some(0));
    check_level("a 4 x 3 wall", &l, &before, 16, g.min, &|_| Some(0));
    let spans = |d: u32| -> Vec<(u32, u32)> {
        let mut v: Vec<_> = l.quads.iter().map(|&q| quad_parts(q)).filter(|&(f, _, _)| word_face(l.faces[f as usize][0]) == d).map(|(_, w, h)| (w, h)).collect();
        v.sort_unstable();
        v
    };
    for d in [4, 5] {
        assert_eq!(spans(d), [(4, 1), (4, 1), (4, 1)], "the wall's side {d}: a row of four a height");
    }
    for d in [0, 1] {
        assert_eq!(spans(d), [(1, 1), (1, 1), (1, 1)], "the wall's end {d}: one face a height");
    }
    assert_eq!(spans(2), [(4, 1)]);
    assert_eq!(spans(3), [(4, 1)]);
}

// --- on the device ---------------------------------------------------------------------------

/// Finest voxel (world voxels): 8 a world voxel, so a level-0 quad spans up to 8.
const FINEST: f32 = 0.125;
const ANCHOR: [f32; 3] = [-0.5, 0.0, -0.5];
/// Depth noise allowed for a sample of the same face: a sixteenth of the finest voxel. No two
/// surfaces of the fixture lie nearer than a finest voxel along a ray (but at the edges they
/// share), so noise under this cannot reorder them; a quad laid a voxel off is 16 times past it.
const DEPTH_TOL: f32 = FINEST / 16.0;
/// Samples at shared edges (see the module doc) allowed to differ, of the fine samples: 1 %.
/// A face here spans about three samples; a sample middle lands within float error (well
/// under 1e-3 of a sample) of an edge for a few in ten thousand. A whole row or column of a
/// quad named wrong is a third of that quad's samples, far past it.
const EDGE_SHARE: f64 = 0.01;

/// Which of a change's states hold a voxel, by its middle (finest voxels from the anchor): a
/// trunk column at half the plant's height on one side arrives (states 1 on), the other side's
/// leaves (state 0 alone); the rest stays (every state).
fn mask_at(p: [f32; 3]) -> u32 {
    let mid = (10.0..14.0).contains(&p[1]);
    if mid && p[0] > 5.0 && p[0] < 6.0 {
        0b1110
    } else if mid && p[0] > 2.0 && p[0] < 3.0 {
        0b0001
    } else {
        0xF
    }
}

/// The plants' merge rule for this fixture: a face merges when every state holds its voxel
/// (as `fine_plants::merge_key` requires), regardless of its colour, so that a sample naming
/// the wrong face of its quad shows the wrong colour.
fn whole(f: [u32; 2]) -> Option<u32> {
    (f[1] >> 28 == 0xF).then_some(0)
}

/// A tree of finest voxels, centred on its root cell's middle: a trunk 0.5 x 2 x 0.5 world
/// voxels and over it a crown 2 x 1 x 2, a checker of two colours; the trunk's middle partly
/// arriving and partly leaving ([`mask_at`]). Three levels; each level's faces merged into
/// quads within world voxels (`8 >> k` voxels a block, counted from the anchor) by [`whole`].
/// The palette: two rows a colour tuple (stride 2, one a model state).
fn tree() -> Model {
    let mut cells = Vec::new();
    for y in 0..16 {
        for x in 2..6 {
            for z in 2..6 {
                cells.push(([x, y, z], 0u16, 0u8));
            }
        }
    }
    for y in 16..24 {
        for x in -4..12 {
            for z in -4..12 {
                cells.push(([x, y, z], 1 + ((x + y + z) & 1) as u16, 0u8));
            }
        }
    }
    let rows = [[0.45, 0.3, 0.15], [0.6, 0.4, 0.2], [0.2, 0.75, 0.3], [0.3, 0.85, 0.4], [0.8, 0.3, 0.6], [0.9, 0.4, 0.7]];
    let mut m = Model::build(
        &ModelSpec { name: "quad-merge-indep tree".into(), finest: FINEST, anchor: ANCHOR, levels: 3, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        rows.iter().map(|&base| Colour { base, emit: None }).collect(),
    )
    .unwrap();
    for (k, l) in m.levels.iter_mut().enumerate() {
        let min = [0, 1, 2].map(|a| ((l.origin[a] - ANCHOR[a]) / l.size).round() as i32);
        let scale = (1u32 << k) as f32;
        for f in &mut l.faces {
            let c = word_voxel(f[0]);
            let mid = [0, 1, 2].map(|a| (min[a] as f32 + c[a] as f32 + 0.5) * scale);
            f[1] = (f[1] & 0x0FFF_FFFF) | mask_at(mid) << 28;
        }
        let before = l.faces.clone();
        l.merge_quads(8 >> k, min, whole);
        check_level(&format!("fixture level {k}"), l, &before, i64::from(8u32 >> k), min, &whole);
    }
    m
}

/// `m` with every level's quads dropped: the same faces in the same order, each drawn alone.
fn faces_alone(m: &Model) -> Model {
    let mut m = m.clone();
    for l in &mut m.levels {
        l.quads.clear();
    }
    m
}

fn empty(k: usize) -> Model {
    Model { name: format!("quad-merge-indep slot {k}"), finest: 1.0, rigged: false, levels: Default::default(), palette: Vec::new(), centre: [0.0; 3], radius: 0.0, top: 0.0 }
}

/// `m`^3 lone cubes two voxels apart: nothing merges; about 12 MB of faces at 64.
fn lattice(m: i32) -> Model {
    let cells = (0..m).flat_map(|x| (0..m).flat_map(move |y| (0..m).map(move |z| ([2 * x, 2 * y, 2 * z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: format!("quad-merge-indep lattice {m}"), finest: 1.0, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.3, 0.2, 0.4], emit: None }],
    )
    .unwrap()
}

fn state(model_state: u8, since: f32, weight: f32) -> MorphState {
    MorphState { look: 0, weight, model_state, fill: [0; 4], since }
}

/// A morph of the tree's two-state palette: standing in model state `s`, or (`change`) mid-way
/// from state 0 to state 1 under [`change_timing`].
fn morph(s: u8, change: bool, handover: f32) -> PlantMorph {
    let mut states = [MorphState::default(); MORPH_STATES];
    let count = if change {
        states[0] = state(0, 1.0e6, 0.5);
        states[1] = state(1, 1.0, 0.5);
        2
    } else {
        states[0] = state(s, 1.0e6, 1.0);
        1
    };
    PlantMorph { states, count, stride: 2, thins: false, id: 0x51A7, top: 3.0, radius: 1.5, glow: 1.0, haze: 1.0, handover, rev: 0 }
}

/// No jitter, a one-second window and grow: one second into the change a voxel at half the
/// plant's height (rank 0.5) is half grown in or half shrunk out.
fn change_timing() -> PlantTiming {
    PlantTiming { window: 1.0, grow_s: 1.0, jitter: 0.0, centre_out: false, glow_fade_s: 0.0 }
}

const ROOT: [f32; 3] = [20.0, 4.0, 10.0];

fn grown(model: usize, quarter: u8, morph: PlantMorph) -> FineInstance {
    FineInstance { key: 0x0A1D, model, place: FinePlace::Grown { root: ROOT, quarter, plant: Some(0), exponent: 1.0, top: 3.0, morph } }
}

/// One sample's two words.
fn words(samples: &[u8], i: usize) -> (u32, u32) {
    let w = |k: usize| u32::from_le_bytes(samples[8 * i + 4 * k..8 * i + 4 * k + 4].try_into().unwrap());
    (w(0), w(1))
}

/// A fine plant sample's entry, face (in its level) and crease cell (`finePlantSample`).
fn fine_sample(s: (u32, u32)) -> Option<(u32, u32, u32)> {
    let kind = s.0 & 7;
    if kind < 6 {
        return None;
    }
    let face = (kind - 6) | ((s.0 >> 3) & 255) << 1 | ((s.0 >> 11) & 1023) << 9;
    let entry = (s.0 >> 21) | (s.1 & 7) << 11;
    Some((entry, face, (s.1 >> 3) & 15))
}

fn depth(s: (u32, u32)) -> f32 {
    f32::from_bits(s.1 & !127)
}

/// Whether two faces' closed unit squares meet (a shared edge or corner), from the shader's
/// own face frames.
fn touch(a: [u32; 2], b: [u32; 2]) -> bool {
    let (fo, fu, fv) = (shader_vectors("FV_O"), shader_vectors("FV_U"), shader_vectors("FV_V"));
    let square = |f: [u32; 2]| {
        let d = word_face(f[0]) as usize;
        let c = word_voxel(f[0]).map(i64::from);
        let lo: [i64; 3] = std::array::from_fn(|x| c[x] + fo[d][x] + fu[d][x].min(0) + fv[d][x].min(0));
        let hi: [i64; 3] = std::array::from_fn(|x| lo[x] + fu[d][x].abs() + fv[d][x].abs());
        (lo, hi)
    };
    let ((alo, ahi), (blo, bhi)) = (square(a), square(b));
    (0..3).all(|x| ahi[x] >= blo[x] && bhi[x] >= alo[x])
}

/// Counts from comparing a merged frame with its faces-alone frame.
#[derive(Debug, Default)]
struct Diff {
    fine: usize,
    edge: usize,
    depth_only: usize,
    worst_depth: f32,
    /// Of `edge`: samples at a crack's edge naming faces that do not touch ([`crack_edge`]).
    crack: usize,
}

/// Whether frame sample `i` has, within `reach` samples (a square), another sample for which
/// `pred` holds.
fn near_by(frame: &Frame, i: usize, reach: i32, pred: &dyn Fn(Option<(u32, u32, u32)>) -> bool) -> bool {
    let (w, h) = (2 * PIC.0 as i32, 2 * PIC.1 as i32);
    let (x, y) = (i as i32 % w, i as i32 / w);
    (-reach..=reach).any(|dy| {
        (-reach..=reach).any(|dx| {
            let (nx, ny) = (x + dx, y + dy);
            (dx, dy) != (0, 0) && (0..w).contains(&nx) && (0..h).contains(&ny) && pred(fine_sample(words(&frame.samples, (nx + ny * w) as usize)))
        })
    })
}

/// **A sway crack's edge** (QUAD-MERGE-TESTS-2). A grown plant's voxel moves along the world's
/// +x by `tip * (h / top)^exponent` at its middle height `h` (`fineCornerOf`); the fixture's
/// tip 3, top 3 and exponent 1 move each row of a side face one voxel of its level (an eighth
/// of a world voxel at level 0, about three samples here) past the row under it. So between a
/// side face's rows the drawing has a crack (the step's tread is an inner face, never drawn),
/// through which a ray reaches a face that does not touch either row (the trunk under the
/// crown). The crack is a real gap drawn the same in both arms (the same corners); only a
/// sample within the rasteriser's vertex snap (1/256 pixel, well under a sample) of the crack's
/// edge can fall on either side of it, and its quad edge is one long edge where the faces alone
/// have one edge a face. Such a sample at `i`, faces `near` (the nearer, in frame `with`) and the
/// deeper one in frame `without`, must:
/// - lie at two depths more than [`DEPTH_TOL`] apart (a ray through or not through a gap; a
///   face named wrong in its own plane is at the same depth);
/// - lie on a row edge: `near` a side face (not a top or bottom), the sample in its top or
///   bottom crease row (a quarter of its height from the edge);
/// - have `near`'s own samples within `reach` samples in `without` (its edge passes next to the
///   sample in the drawing that misses it), and a sample not on `near` within a sample in `with`
///   (the sample is at `near`'s outline there too).
///
/// A quad laid off by a voxel, too large or too small leaves a region (three samples a voxel),
/// whose inner samples fail the third rule; the count stays under [`EDGE_SHARE`] as well. The
/// same rule holds at sway 0 for the crown's bottom row over the trunk (a silhouette is the
/// edge of a gap that never closes).
fn crack_edge(with: &Frame, without: &Frame, i: usize, near: (u32, u32, u32), near_depth: f32, far_depth: f32, level: &Level, reach: i32) -> Result<(), String> {
    let (entry, face, crease) = near;
    let on_near = |s: Option<(u32, u32, u32)>| matches!(s, Some((e, f, _)) if e == entry && f == face);
    let word = level.faces[face as usize][0];
    let gap = far_depth - near_depth;
    let side = !matches!(word_face(word), 2 | 3);
    let row_edge = matches!(crease >> 2, 0 | 3);
    let beside = near_by(without, i, reach, &on_near);
    let outline = near_by(with, i, 1, &|s| !on_near(s));
    if gap > DEPTH_TOL && side && row_edge && beside && outline {
        Ok(())
    } else {
        Err(format!(
            "not a crack's edge: depths {near_depth} and {far_depth}, the near face a side {side}, crease row {} (an edge row {row_edge}), its samples within {reach} in the other drawing {beside}, its outline here {outline}",
            crease >> 2
        ))
    }
}

/// **The comparison**: `merged` against `alone` (the oracle), the drawn level `level` (its
/// faces as both arms hold them); `reach` for [`crack_edge`]. Panics on a difference past the
/// oracle's allowances.
fn same_as_alone(what: &str, merged: &Frame, alone: &Frame, level: &Level, reach: i32) -> Diff {
    let mut d = Diff::default();
    let n = alone.samples.len() / 8;
    let mut differs = vec![false; n];
    for i in 0..n {
        let (p, q) = (words(&merged.samples, i), words(&alone.samples, i));
        d.fine += usize::from(fine_sample(q).is_some());
        if p == q {
            continue;
        }
        differs[i] = true;
        let at = (i as u32 % (2 * PIC.0), i as u32 / (2 * PIC.0));
        match (fine_sample(p), fine_sample(q)) {
            (Some((ea, fa, ca)), Some((eb, fb, cb))) => {
                assert_eq!(ea, eb, "{what}: sample {at:?} names entry {ea} merged, {eb} alone");
                let (a, b) = (level.faces.get(fa as usize), level.faces.get(fb as usize));
                let (Some(&a), Some(&b)) = (a, b) else { panic!("{what}: sample {at:?} names face {fa} merged, {fb} alone, of {}", level.faces.len()) };
                if fa != fb {
                    if !touch(a, b) {
                        let (dp, dq) = (depth(p), depth(q));
                        let crack = if dp < dq { crack_edge(merged, alone, i, (ea, fa, ca), dp, dq, level, reach) } else { crack_edge(alone, merged, i, (eb, fb, cb), dq, dp, level, reach) };
                        let faces = format!("sample {at:?} names face {fa} ({:?} dir {}, depth {dp}) merged, {fb} ({:?} dir {}, depth {dq}) alone", word_voxel(a[0]), word_face(a[0]), word_voxel(b[0]), word_face(b[0]));
                        if let Err(why) = crack {
                            panic!("{what}: {faces}: not neighbours, and {why}");
                        }
                        eprintln!("{what}: a crack's edge: {faces}");
                        d.crack += 1;
                    }
                    d.edge += 1;
                } else if ca != cb {
                    let (du, dv) = ((ca & 3).abs_diff(cb & 3), (ca >> 2).abs_diff(cb >> 2));
                    assert!(du <= 1 && dv <= 1, "{what}: sample {at:?} on face {fa} lies in crease cell {ca} merged, {cb} alone");
                    d.edge += 1;
                } else {
                    let gap = (depth(p) - depth(q)).abs();
                    assert!(gap <= DEPTH_TOL, "{what}: sample {at:?} on face {fa} lies {gap} voxels deeper merged than alone");
                    d.depth_only += 1;
                    d.worst_depth = d.worst_depth.max(gap);
                }
            }
            // One arm has a fine sample and the other not (the silhouette), or the coarse
            // cells behind differ where the fine plant's edge passes: a shared edge.
            _ => d.edge += 1,
        }
    }
    assert!(d.fine > 800, "{what}: fixture: the fine plant fills the layer ({} samples)", d.fine);
    assert!((d.edge as f64) <= EDGE_SHARE * d.fine as f64, "{what}: {} of {} samples differ at edges ({d:?})", d.edge, d.fine);
    for y in 0..PIC.1 {
        for x in 0..PIC.0 {
            let px = (x + y * PIC.0) as usize;
            let colour = merged.image.rgba[4 * px..4 * px + 4] != alone.image.rgba[4 * px..4 * px + 4];
            let pick = merged.image.surface[px] != alone.image.surface[px];
            if colour || pick {
                let own = (0..2).flat_map(|j| (0..2).map(move |i| ((2 * y + j) * 2 * PIC.0 + 2 * x + i) as usize)).any(|s| differs[s]);
                assert!(own, "{what}: pixel ({x}, {y}) differs (colour {colour}, pick {pick}) with all its samples the same");
            }
        }
    }
    d
}

/// Sets the scene and draws a frame: models `models`, the plant from `model` at `level`.
fn shot(audit: &mut Audit, models: Vec<Model>, instance: FineInstance, level: u8, timing: Option<PlantTiming>, view: &CoreView) -> (Frame, u64) {
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(FineScene { models, instances: vec![instance], level: Some(level), ..Default::default() })).unwrap();
    if let Some(t) = timing {
        audit.core.set_fine_plant_timing(t);
    }
    redraw(audit, view)
}

fn redraw(audit: &mut Audit, view: &CoreView) -> (Frame, u64) {
    let f = audit.frame(view);
    let st = audit.core.fine_stats().expect("a fine pass");
    assert_eq!(st.plants_drawn, 1, "the plant is drawn fine ({st:?})");
    (f, st.plant_faces)
}

/// **Requirement 5: every quarter turn, both merged levels, the hand-over dither and an entry
/// mid-change draw as each face alone**, on a plant swaying 3 voxels (requirement 2 under
/// sway) and again standing still (sway 0: no cracks between rows, see [`crack_edge`]; the
/// log's `crack` counts of the two runs side by side). Each case two frames, merged and faces
/// alone ([`same_as_alone`]); each case also checks the quads are what was drawn (fewer
/// records). The dither case checks the dither is at work (fewer fine samples than at a whole
/// hand-over); the change case that a change's half-grown voxels are in the picture. Rejects a
/// quad path that turns a quad's extent or its face lookup with the instance's quarter
/// otherwise than a face's, drops the dither share or the grow scale for quads, or misreads a
/// level's quads.
#[test]
fn quad_merge_indep_every_quarter_turn_level_hand_over_and_mid_change_draw_as_faces_alone() {
    let merged = tree();
    let alone = faces_alone(&merged);
    assert!(merged.levels[0].quads.len() * 3 < merged.levels[0].faces.len(), "fixture: level 0 merges");
    assert!(merged.levels[1].quads.len() < merged.levels[1].faces.len(), "fixture: level 1 merges");
    let moving: Vec<bool> = merged.levels[0].faces.iter().map(|f| f[1] >> 28 != 0xF).collect();
    assert!(moving.iter().any(|&m| m), "fixture: a change's voxels at level 0");
    // (label, level, quarter, yaw, pitch, morph, timing)
    let still = |s| morph(s, false, 1.0);
    let cases = [
        ("quarter 0", 0u8, 0u8, 33.7f32, 28.4f32, still(1), None),
        ("quarter 1", 0, 1, -51.3, 36.1, still(1), None),
        ("quarter 2", 0, 2, 118.9, 22.7, still(0), None),
        ("quarter 3", 0, 3, -147.2, 41.9, still(0), None),
        ("level 1, quarter 1", 1, 1, 71.6, 31.3, still(1), None),
        ("level 1, quarter 3", 1, 3, -12.4, 18.8, still(0), None),
        // The same view as "quarter 2", handed over half way.
        ("hand-over dither, quarter 2", 0, 2, 118.9, 22.7, morph(0, false, 0.5), None),
        // Seen from opposite sides: the arriving column faces one, the leaving one the other.
        ("mid-change, from one side", 0, 3, 203.6, 26.2, morph(0, true, 1.0), Some(change_timing())),
        ("mid-change, from the other", 0, 3, 23.6, 26.2, morph(0, true, 1.0), Some(change_timing())),
    ];
    for tip in [3.0f32, 0.0] {
        let Some(mut audit) = Audit::new() else { return };
        audit.publish(&[stand(wood([20, 4, 10]), tip)]);
        let mut whole_fine = None;
        let mut changing = 0usize;
        for (label, level, quarter, yaw, pitch, m, timing) in cases {
            let what = format!("sway {tip}, {label}, level {level}");
            let view = perspective([20.5, 6.0, 10.5], yaw, pitch, 5.0);
            let (a, qa) = shot(&mut audit, vec![merged.clone()], grown(0, quarter, m), level, timing, &view);
            let (b, qb) = shot(&mut audit, vec![alone.clone()], grown(0, quarter, m), level, timing, &view);
            assert!(qa < qb, "{what}: the quads are drawn ({qa} records merged, {qb} alone)");
            let l = &merged.levels[usize::from(level)];
            // The dither keeps about half the samples, so a face's nearest kept sample across
            // a crack's edge may be two away.
            let reach = if m.handover < 1.0 { 2 } else { 1 };
            let d = same_as_alone(&what, &a, &b, l, reach);
            if label == "quarter 2" {
                whole_fine = Some(d.fine);
            }
            if label.starts_with("hand-over") {
                let w = whole_fine.expect("the whole hand-over case first") as f64;
                assert!((d.fine as f64) < 0.75 * w && (d.fine as f64) > 0.25 * w, "{what}: the dither draws about half the fine samples ({} of {w})", d.fine);
            }
            if timing.is_some() {
                changing += (0..b.samples.len() / 8).filter_map(|i| fine_sample(words(&b.samples, i))).filter(|&(_, f, _)| moving.get(f as usize).copied().unwrap_or(false)).count();
            }
            eprintln!("{what}: {qa} vs {qb} records; {d:?}");
        }
        assert!(changing > 0, "fixture: the change's half-grown voxels show in the mid-change frames (sway {tip})");
        audit.finish();
    }
}

/// One leaf mesh, three stands. Each fine voxel grows from its own centre. Shrinking
/// the merged top as a unit covers the same area but fills the gaps between centres.
#[test]
fn quad_merge_indep_thinning_one_copy_keeps_its_voxel_centres_and_its_neighbours() {
    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[19, 20, 21].map(|x| stand(wood([x, 4, 10]), 0.0)));
    let view = CoreCamera::orthographic([20.5, 6.0, 10.5], 0.0, 90.0, 4.0).view(PIC);
    let mut leaf = Model::build(
        &ModelSpec { name: "leaf".into(), finest: 0.25, anchor: ANCHOR, levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..4).flat_map(|x| (0..4).map(move |z| ([x, 8, z], 0, 0)))),
        vec![Colour { base: [0.2, 0.7, 0.3], emit: None }],
    ).unwrap();
    let level = &mut leaf.levels[0];
    for f in &mut level.faces {
        f[1] |= (0xF << 28) | (1 << 12); // Every model state, foliage layer 1.
    }
    level.merge_quads(4, [0, 8, 0], whole);
    assert!(level.quads.iter().any(|&q| {
        let (first, w, h) = quad_parts(q);
        word_face(level.faces[first as usize][0]) == 3 && (w, h) == (4, 4)
    }), "fixture needs one merged top");

    // One model state throughout. With no delay and a one-second ease, 0.5 s
    // leaves half the edge length in either direction, including full -> empty -> full.
    let standing = |fill| PlantMorph { thins: true, top: leaf.top, ..PlantMorph::standing(0, [fill, 0, 0, 0]) };
    let (full, gone) = (standing(1 << 24), standing(0));
    let mut leaving = full;
    leaving.count = 2;
    leaving.states[0].weight = 0.5;
    leaving.states[1] = state(0, 0.5, 0.5);
    let mut back = leaving;
    back.count = 3;
    back.states[0].weight = 0.0;
    back.states[1].since = 1.5;
    back.states[2] = MorphState { since: 0.5, weight: 0.5, ..full.states[0] };
    let steps = [
        ([full, leaving, full], [4u32, 2, 4]),
        ([leaving, gone, full], [2, 0, 4]),
        ([gone, back, full], [0, 2, 4]),
        ([back, full, full], [2, 4, 4]),
    ];
    let mut draw = |model| {
        let scene = FineScene { models: vec![model], ..Default::default() };
        audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene)).unwrap();
        audit.core.set_fine_plant_timing(PlantTiming { window: 0.0, ..change_timing() });
        steps.map(|(copies, _)| {
            let list = copies.into_iter().enumerate().map(|(i, mut morph)| {
                morph.id = i as u64 + 1;
                let root = [19.0 + i as f32, 4.0, 10.0];
                FineInstance { key: morph.id, model: 0, place: FinePlace::Grown {
                    root, quarter: 0, plant: Some(i as u32), exponent: 1.0, top: morph.top, morph,
                } }
            }).collect();
            audit.core.set_fine_instances(list, Default::default(), Some(0));
            (audit.frame(&view), audit.core.fine_stats().unwrap().plant_faces)
        })
    };
    let raw = draw(faces_alone(&leaf));
    let merged = draw(leaf);
    for ((_, edges), ((want, faces), (got, records))) in steps.into_iter().zip(raw.into_iter().zip(merged)) {
        // 16 pixels per world voxel. Each top is 4x4 pixels, or its central
        // 2x2 halfway through. All edges lie between pixels, avoiding raster ties.
        for (i, edge) in edges.into_iter().enumerate() {
            let inside = |p: u32| (2 - edge / 2..2 + edge / 2).contains(&(p % 4));
            for y in 0..16 {
                for x in 0..16 {
                    let (u, v) = (PIC.0 / 2 - 24 + 16 * i as u32 + x, PIC.1 / 2 - 8 + y);
                    let expected = (inside(x) && inside(y)).then_some(i as u32);
                    let pick = want.pick_at(u, v);
                    assert_eq!(pick, expected, "raw {edges:?}, pixel ({u}, {v})");
                    assert_eq!(got.pick_at(u, v), pick, "merged {edges:?}, pixel ({u}, {v})");
                }
            }
        }
        assert!(records < faces, "{edges:?}: settled neighbours should still merge ({records} vs {faces})");
    }
    audit.finish();
}

/// **Requirement 6: the arena grows, shrinks and takes the model again, and the quads still
/// name the right faces.** Plant slot 2; slots 0 and 1 take two lattices of about 12 MB each
/// (the arena grows), then the merged tree goes in after them; both lattices are emptied (the
/// arena, past half empty and past its 16 MB floor, is made again and the tree's faces and
/// quads move down); both lattices come back (it grows again, the tree in place); the tree's slot takes its faces alone and then the merged tree again (put in
/// place), and the merged tree once more over itself. (Allocation is best fit: with the
/// arena grown exactly round the lattices the tree lands past them, and the shrink packs the
/// models in slot order, so it moves the tree down by a lattice.) After each, levels 0 and 1 draw as the
/// faces alone drawn from a fresh upload. Rejects a shrink or grow that moves a level's faces
/// but not its quads (or by the wrong count: quads are counted in words, two a slot), a put
/// that writes the quads over the next level's faces, and a put that names stale quads.
#[test]
fn quad_merge_indep_a_plant_moved_by_arena_grow_and_shrink_and_put_again_names_its_faces() {
    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[stand(wood([20, 4, 10]), 3.0)]);
    let merged = tree();
    let alone = faces_alone(&merged);
    let still = morph(1, false, 1.0);
    let view = perspective([20.5, 6.0, 10.5], 41.3, 29.6, 5.0);
    let levels = [0u8, 1];
    // The oracle: the faces alone, uploaded whole.
    let mut want = Vec::new();
    for level in levels {
        let (f, faces) = shot(&mut audit, vec![empty(0), empty(1), alone.clone()], grown(2, 1, still), level, None, &view);
        want.push((f, faces));
    }
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(FineScene { models: vec![empty(0), empty(1), empty(2)], instances: vec![grown(2, 1, still)], level: Some(0), ..Default::default() })).unwrap();
    let counts = |audit: &Audit| {
        let f = audit.core.fine.as_ref().expect("a fine pass");
        (f.books.arena_grows, f.books.arena_shrinks)
    };
    let big = lattice(64);
    let check = |audit: &mut Audit, step: &str| {
        for (k, level) in levels.into_iter().enumerate() {
            audit.core.set_fine_instances(vec![grown(2, 1, still)], Default::default(), Some(level));
            let (f, records) = redraw(audit, &view);
            let what = format!("{step}, level {level}");
            assert!(records < want[k].1, "{what}: the quads are drawn ({records} records, {} faces alone)", want[k].1);
            let d = same_as_alone(&what, &f, &want[k].0, &merged.levels[usize::from(level)], 1);
            eprintln!("{what}: {d:?}");
        }
    };
    let start = counts(&audit);
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 0, big.clone()).unwrap(), "lattice into slot 0");
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 1, big.clone()).unwrap(), "lattice into slot 1");
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 2, merged.clone()).unwrap(), "the merged tree into slot 2");
    let grown_once = counts(&audit);
    assert!(grown_once.0 > start.0, "fixture: the arena grew ({start:?} -> {grown_once:?})");
    check(&mut audit, "after the lattices, the tree put past them");
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 0, empty(0)).unwrap());
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 1, empty(1)).unwrap());
    let shrunk = counts(&audit);
    assert!(shrunk.1 > grown_once.1, "fixture: the emptied arena was made again ({grown_once:?} -> {shrunk:?})");
    check(&mut audit, "after the shrink moved the tree down");
    // Both lattices back: past the shrunk arena's room, so it grows (the tree's ranges kept).
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 0, big.clone()).unwrap());
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 1, big.clone()).unwrap());
    let regrown = counts(&audit);
    assert!(regrown.0 > shrunk.0, "fixture: the arena grew again ({shrunk:?} -> {regrown:?})");
    check(&mut audit, "after the arena grew round the tree");
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 2, alone.clone()).unwrap());
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 2, merged.clone()).unwrap());
    check(&mut audit, "after the faces alone and the merged tree again");
    assert!(audit.core.put_fine_model(&audit.rig.gpu, 2, merged.clone()).unwrap());
    check(&mut audit, "after the merged tree over itself");
    audit.finish();
}
