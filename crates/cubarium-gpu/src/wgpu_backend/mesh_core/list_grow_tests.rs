//! MESH-EXTRA-2D-TESTS: the laws of `mesh_shade.wgsl`'s `msDispatchGrow`, the increment a
//! list's indirect head takes as the list grows from `before` to `after` workgroups.
//!
//! Contract (MESH-EXTRA-2D): every list entry is processed exactly once at any list length,
//! and short lists dispatch exactly as before. The head starts at (0, 0, 1); each reservation
//! adds `msDispatchGrow(before, after)` to (x, y) independently of the others, so whatever
//! order the reservations take their places in and whatever order their additions land in,
//! the sum over any split of 0 -> n workgroups must be rows of 4096: x = min(n, 4096),
//! y = ceil(n / 4096). Below one row it must be the old one-dimensional dispatch (x grew by
//! one a workgroup, y stayed 1): x = n, y = 1 once n > 0.
//!
//! WGSL has no CPU interpreter here, so `grow` and `list_index` are word-for-word mirrors of
//! the shader's functions in wrapping u32 arithmetic (WGSL's u32 semantics); the first test
//! fails if the shader's text stops matching them. The oracles are the laws above, worked by
//! hand, never the mirrors' own output. The index coverage of a given grid is
//! `list_probe.rs`'s test; these check that the grid the shader *builds* is that grid.
#![forbid(unsafe_code)]

use super::SHADE;

/// MESH-EXTRA-2D's row: workgroups a row of the dispatch (the contract's layout).
const ROW: u32 = 4096;
const LANES: u32 = 64;
/// wgpu's dimension limit the old one-dimensional dispatch ran into.
const DIM_LIMIT: u32 = 65_535;

/// `msDispatchGrow`, mirrored.
fn grow(before: u32, after: u32) -> (u32, u32) {
    (
        after.min(ROW).wrapping_sub(before.min(ROW)),
        (after.wrapping_add(ROW).wrapping_sub(1) / ROW).wrapping_sub(before.wrapping_add(ROW).wrapping_sub(1) / ROW),
    )
}

/// `msListIndex`, mirrored.
fn list_index(gx: u32, gy: u32) -> u32 {
    gy.wrapping_mul(ROW * 64).wrapping_add(gx)
}

/// The shader's text of `name`'s body, whitespace removed.
fn shader_fn(name: &str) -> String {
    let start = SHADE.find(&format!("fn {name}(")).unwrap_or_else(|| panic!("mesh_shade.wgsl has no fn {name}"));
    let body = &SHADE[start..];
    let end = body.find("\n}").expect("function end");
    body[..end].chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn the_mirrors_match_the_shaders_functions_and_row() {
    assert!(SHADE.contains(&format!("const MS_X_ROW = {ROW}u;")), "mesh_shade.wgsl's MS_X_ROW is not {ROW}: update this mirror");
    assert_eq!(
        shader_fn("msDispatchGrow"),
        "fnmsDispatchGrow(before:u32,after:u32)->vec2<u32>{returnvec2(min(after,MS_X_ROW)-min(before,MS_X_ROW),(after+MS_X_ROW-1u)/MS_X_ROW-(before+MS_X_ROW-1u)/MS_X_ROW);",
        "msDispatchGrow changed: update `grow` here to match it"
    );
    assert_eq!(
        shader_fn("msListIndex"),
        "fnmsListIndex(gid:vec3<u32>)->u32{returngid.y*(MS_X_ROW*64u)+gid.x;",
        "msListIndex changed: update `list_index` here to match it"
    );
}

/// The head after `steps` (each a reservation's (before, after) in workgroups) land in the
/// order given, from MESH-EXTRA-2D's start (0, 0); each step's increment is also checked
/// never to exceed its own growth (a wrapped, "negative" increment would).
fn land(steps: impl IntoIterator<Item = (u32, u32)>) -> (u32, u32) {
    let (mut x, mut y) = (0u32, 0u32);
    for (before, after) in steps {
        let (dx, dy) = grow(before, after);
        assert!(dx <= after - before && dy <= after - before, "grow({before}, {after}) = ({dx}, {dy}): more than the {} groups added", after - before);
        x = x.wrapping_add(dx);
        y = y.wrapping_add(dy);
    }
    (x, y)
}

/// Rows of `ROW` workgroups for `n`: the contract's grid, worked by hand.
fn rows(n: u32) -> (u32, u32) {
    (n.min(ROW), n.div_ceil(ROW))
}

/// **Hand-worked heads at the row and dimension boundaries**, built the way `shade` builds
/// them (one reservation a workgroup, as its 64th-entry thread reaches it). Rejects a row
/// counted one early or late, a y that starts or stays at 1 (an empty list running a row,
/// a short list two), and an x that keeps growing past a row (the old 65,535 overflow).
#[test]
fn shade_one_group_at_a_time_builds_rows_at_the_boundaries() {
    for (n, want) in [
        (0, (0, 0)),
        (1, (1, 1)),
        (4095, (4095, 1)),
        (4096, (4096, 1)),
        (4097, (4096, 2)),
        (8192, (4096, 2)),
        (8193, (4096, 3)),
        (DIM_LIMIT, (4096, 16)),
        (DIM_LIMIT + 1, (4096, 16)),
        (16 * 4096 + 1, (4096, 17)),
    ] {
        assert_eq!(land((0..n).map(|w| (w, w + 1))), want, "{n} workgroups");
    }
}

/// The groups a list of `entries` needs, as `extraPlan` counts a reservation's ends.
fn groups(entries: u32) -> u32 {
    entries.div_ceil(LANES)
}

/// `count` entries split at the sorted `cuts` into consecutive reservations (as `extraPlan`'s
/// atomicAdds hand them out), each as its (before, after) workgroups; then shuffled by `seed`
/// (their additions landing out of order).
fn split(count: u32, mut cuts: Vec<u32>, seed: u64) -> Vec<(u32, u32)> {
    cuts.iter_mut().for_each(|c| *c %= count + 1);
    cuts.sort_unstable();
    let mut ends = vec![0];
    ends.extend(cuts);
    ends.push(count);
    let mut steps: Vec<_> = ends.windows(2).map(|e| (groups(e[0]), groups(e[1]))).collect();
    let mut s = seed | 1;
    for i in (1..steps.len()).rev() {
        s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        steps.swap(i, ((s >> 33) % (i as u64 + 1)) as usize);
    }
    steps
}

/// A small LCG (Knuth's MMIX constants): the cases are replayable from the case number.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 32) as u32
    }
}

/// **Any split of 0 -> n, in any landing order, telescopes to rows of 4096**, and below one
/// row to the old 1-D dispatch. 512 generated lists up to 20M entries (312,500 workgroups,
/// ~5x past the old 65,535 limit; half of them under 300,000 entries, around the first rows),
/// each split into up to 64 reservations of any size, including empty ones and ones within
/// one workgroup, landing in a shuffled order. Rejects an increment that depends on where the
/// head stood (order-dependent), a y grown per reservation instead of per row, and any short
/// list whose grid differs from (n, 1, 1).
#[test]
fn any_split_in_any_order_telescopes_to_rows() {
    for case in 0..512u64 {
        let mut r = Lcg(case.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5EED);
        let count = if case % 2 == 0 { r.next() % 300_001 } else { r.next() % 20_000_001 };
        let cuts: Vec<u32> = (0..r.next() % 65).map(|_| r.next()).collect();
        let seed = u64::from(r.next()) << 32 | u64::from(r.next());
        let at = format!("case {case}: {count} entries, {} cuts", cuts.len());
        let n = groups(count);
        let (x, y) = land(split(count, cuts, seed));
        assert_eq!((x, y), rows(n), "{at} = {n} workgroups");
        if n <= ROW {
            assert_eq!((x, y), (n, u32::from(n > 0)), "{at}: a short list's grid is the old one");
        }
        assert!(x <= DIM_LIMIT && y <= DIM_LIMIT, "{at}: grid ({x}, {y}) past the dimension limit");
        // That grid with `msListIndex` reaches each entry once: indices are distinct as
        // `gx < x * 64 <= ROW * 64`, and they run unbroken from 0 past `count` when there is
        // more than one row (then x = ROW) or one row wide enough.
        let reach = if y > 1 { list_index(0, y - 1) + x * LANES } else { x * LANES };
        assert!(x <= ROW && reach >= count && (y <= 1 || x == ROW), "{at}: grid ({x}, {y}) misses entries");
        // No row is wasted: the last row starts below `count`.
        if y > 0 {
            assert!(list_index(0, y - 1) < count, "{at}: row {} is empty", y - 1);
        }
    }
}
