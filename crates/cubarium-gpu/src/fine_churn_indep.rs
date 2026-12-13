//! COVER-CHURN (independent pass): the faster fine-model walks serve every fine model, not
//! only the ground cover. Hand-worked grids against the rules' own words: a single voxel, a
//! full non-cube box with an odd corner, and boxes whose rows are mostly empty (empty rows at
//! the walls and between); the face walk against "a drawn voxel's side whose neighbour is not
//! drawn", the downsample against "each voxel the mean cover of its eight children", the ball
//! at the finest level against "every set voxel is its own ball".
use super::*;
use std::collections::BTreeSet;

/// The face directions as [`word_face`] documents them: -x, +x, -y, +y, -z, +z.
const DIRS: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];

/// A grid of the voxels `at`, each its own colour (1, 2, ...) and a bone.
fn grid(at: &[[i32; 3]]) -> Grid {
    Grid::from_cells(at.iter().enumerate().map(|(i, &p)| (p, i as u16 + 1, (i % 3) as u8)))
}

fn full_box(min: [i32; 3], dims: [i32; 3]) -> Grid {
    let mut at = Vec::new();
    for z in 0..dims[2] {
        for y in 0..dims[1] {
            for x in 0..dims[0] {
                at.push([min[0] + x, min[1] + y, min[2] + z]);
            }
        }
    }
    Grid::from_cells(at.into_iter().map(|p| (p, 4, 0)))
}

/// The faces by definition: (voxel in the box, direction) for each side of a drawn voxel whose
/// neighbour is not drawn (outside the box is not drawn).
fn faces_by_definition(g: &Grid, drawn: &[bool]) -> BTreeSet<([u32; 3], u32)> {
    let mut out = BTreeSet::new();
    for i in (0..drawn.len()).filter(|&i| drawn[i]) {
        let p = g.voxel(i);
        for (f, d) in DIRS.iter().enumerate() {
            let q = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
            if g.index(q).is_none_or(|j| !drawn[j]) {
                out.insert(([0, 1, 2].map(|a| (p[a] - g.min[a]) as u32), f as u32));
            }
        }
    }
    out
}

fn as_set(faces: &[[u32; 2]]) -> BTreeSet<([u32; 3], u32)> {
    let set: BTreeSet<_> = faces.iter().map(|w| (word_voxel(w[0]), word_face(w[0]))).collect();
    assert_eq!(set.len(), faces.len(), "no face twice");
    set
}

/// Grids whose rows are mostly empty: two opposite corners; a voxel over an empty one (its
/// `-y` side inside the box); and a single voxel at negative odd coordinates.
fn sparse_grids() -> Vec<(&'static str, Grid)> {
    vec![
        ("a single voxel", grid(&[[5, -3, 2]])),
        ("two opposite corners", grid(&[[0, 0, 0], [3, 2, 1]])),
        ("a voxel over an empty one", grid(&[[0, 0, 0], [1, 1, 0]])),
        ("a full 3 x 2 x 4 box", full_box([-1, 4, 7], [3, 2, 4])),
    ]
}

/// **The face walk makes every open side of a drawn voxel once and nothing else**, and with a
/// filter makes exactly those less the refused ones, on rows empty at the walls and between.
#[test]
fn the_face_walk_makes_each_open_side_once_on_sparse_full_and_single_voxel_grids() {
    for (what, g) in sparse_grids() {
        let drawn = g.mask(0.5);
        let want = faces_by_definition(&g, &drawn);
        let count = match what {
            "a single voxel" => 6,
            "two opposite corners" | "a voxel over an empty one" => 12,
            _ => 2 * (3 * 2 + 2 * 4 + 3 * 4),
        };
        assert_eq!(want.len(), count, "{what}: hand count");
        assert_eq!(as_set(&g.faces_of(&drawn, false).expect("faces")), want, "{what}");
        // The contact (-y) faces refused, inside the box and at its wall.
        let some = g.faces_of_where(&drawn, false, |_, f| f != 2).expect("faces");
        let less: BTreeSet<_> = want.iter().copied().filter(|&(_, f)| f != 2).collect();
        assert!(less.len() < want.len(), "{what}: something refused");
        assert_eq!(as_set(&some), less, "{what}: refused faces left out, the rest kept");
    }
}

/// **At the finest level on its own box, the ball rule draws exactly the set voxels.**
#[test]
fn the_finest_ball_is_the_set_voxels_on_sparse_full_and_single_voxel_grids() {
    for (what, g) in sparse_grids() {
        let set: Vec<bool> = g.cover.iter().map(|&c| c > 0.0).collect();
        assert_eq!(g.ball(&g, 0), set, "{what}");
    }
}

/// **The downsample, hand-worked**: each output voxel is the sum of its (up to eight) children's
/// cover over 8, with the heaviest child's colour; the outputs over empty rows stay empty.
#[test]
fn the_downsample_of_single_full_and_sparse_grids_is_the_mean_of_the_children() {
    // One voxel, at odd and at negative odd coordinates: one output, an eighth covered.
    for (p, min) in [([3, 5, -1], [1, 2, -1]), ([-3, -1, -5], [-2, -1, -3])] {
        let d = grid(&[p]).downsample();
        assert_eq!((d.min, d.dims, d.cover.clone(), d.colour.clone(), d.bone.clone()), (min, [1, 1, 1], vec![0.125], vec![1], vec![0]), "{p:?}");
    }
    // A full box x 1..=5, y 0..=1, z 0..=2: the outputs hold x {1}, {2, 3}, {4, 5} by y {0, 1}
    // by z {0, 1}, {2}.
    let d = full_box([1, 0, 0], [5, 2, 3]).downsample();
    assert_eq!((d.min, d.dims), ([0, 0, 0], [3, 1, 2]));
    assert_eq!(d.cover, vec![0.5, 1.0, 1.0, 0.25, 0.5, 0.5]);
    assert_eq!(d.colour, vec![4; 6]);
    // Two opposite corners of an 8 x 4 x 3 box and one voxel in the middle of a far row: three
    // outputs an eighth covered, each with its child's colour; the other thirteen empty.
    let d = grid(&[[0, 0, 0], [7, 3, 2], [4, 0, 2]]).downsample();
    assert_eq!((d.min, d.dims), ([0, 0, 0], [4, 2, 2]));
    let slot = |x: usize, y: usize, z: usize| x + 4 * (y + 2 * z);
    let mut cover = vec![0.0; 16];
    let mut colour = vec![0u16; 16];
    for (s, c) in [(slot(0, 0, 0), 1), (slot(3, 1, 1), 2), (slot(2, 0, 1), 3)] {
        cover[s] = 0.125;
        colour[s] = c;
    }
    assert_eq!((d.cover, d.colour), (cover, colour));
}
