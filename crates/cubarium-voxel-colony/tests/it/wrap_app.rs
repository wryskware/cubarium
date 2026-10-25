//! WRAP-APP (implementer's checks; the independent pass is a test-author's): the drag payload's
//! box on a torus. A box dragged across the z seam (and across the corner) is one box, and its
//! columns are its rolled copy's, rolled back; on a ring z never crosses and is `[z0, len]`.

use cubarium_voxel::Wrap;
use cubarium_voxel_colony::query::BoxSel;

const TORUS: Wrap = Wrap::torus(16, 12);
const RING: Wrap = Wrap::ring(16, 12);

fn cols(b: &BoxSel, w: Wrap) -> Vec<(u32, u32)> {
    let mut c = b.columns(w);
    c.sort_unstable();
    c
}

/// Every pair of corners whose box crosses the z seam (or both seams) is one box of the right
/// size, and rolled by `(dx, dz)` the same drag gives the same columns, moved.
#[test]
fn a_box_across_the_z_seam_is_one_box_with_its_rolled_copys_cells() {
    let drags = [([3, 2, 11], [5, 2, 1]), ([15, 2, 10], [1, 2, 1]), ([2, 2, 0], [2, 2, 11]), ([7, 2, 6], [7, 2, 6])];
    for (a, b) in drags {
        let bx = BoxSel::from_corners(a, b, TORUS);
        let r = bx.region(TORUS, 4).expect("a canonical box");
        let n = bx.columns(TORUS).len();
        assert_eq!(n, r.columns(), "{a:?}..{b:?}: each column once");
        // The short way in z: never more than half the axis plus one.
        assert!(bx.z[1] <= i64::from(TORUS.depth) / 2 + 1, "{a:?}..{b:?}: z the short way, {:?}", bx.z);
        for (a2, b2) in [(a, b), (b, a)] {
            assert_eq!(BoxSel::from_corners(a2, b2, TORUS), bx, "either drag direction");
        }
        for (dx, dz) in [(1i64, 1i64), (5, 7), (15, 11), (-3, -6)] {
            let roll = |p: [i64; 3]| [p[0] + dx, p[1], p[2] + dz];
            let rolled = BoxSel::from_corners(roll(a), roll(b), TORUS);
            let mut back: Vec<(u32, u32)> = cols(&rolled, TORUS)
                .into_iter()
                .map(|(x, z)| TORUS.col(i64::from(x) - dx, i64::from(z) - dz).unwrap())
                .collect();
            back.sort_unstable();
            assert_eq!(back, cols(&bx, TORUS), "{a:?}..{b:?} rolled by ({dx}, {dz})");
        }
    }
}

/// On a ring z is the picks' bounds as `[min, len]`, never across; a box past a ring's wall,
/// or a torus z start outside the axis, is refused.
#[test]
fn a_ring_box_keeps_its_z_walls_and_bad_boxes_are_refused() {
    let bx = BoxSel::from_corners([3, 2, 11], [5, 2, 1], RING);
    assert_eq!(bx.z, [1, 11]);
    assert_eq!(bx.columns(RING).len(), 3 * 11);
    let across = BoxSel { x: [3, 2], y: [2, 2], z: [11, 3] };
    assert!(across.region(RING, 4).is_err(), "a ring's z does not cross its back wall");
    assert_eq!(across.region(TORUS, 4).map(|r| r.columns()), Ok(6), "a torus's does");
    assert!(BoxSel { x: [3, 2], y: [2, 2], z: [12, 1] }.region(TORUS, 4).is_err(), "z start past the axis");
    assert!(BoxSel { x: [3, 2], y: [2, 2], z: [0, 13] }.region(TORUS, 4).is_err(), "z longer than the axis");
    assert!(BoxSel { x: [3, 2], y: [2, 2], z: [4, 0] }.validate().is_err(), "an empty z");
}
