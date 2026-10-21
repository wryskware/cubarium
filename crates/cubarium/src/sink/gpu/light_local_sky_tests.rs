//! SKY-BAKE-TESTS: independent checks of SKY-BAKE-LOCAL, the sky plane re-baked only where an
//! edit batch can change it ([`LocalSky`]), and of the [`SkyWorker`] that hands it out.
//!
//! The oracle is the whole bake ([`sky_plane`]) of the same terrain, byte for byte; where a
//! batch restores an earlier terrain, the earlier plane itself. Each edit test first checks that
//! its batch really moves the bytes it is about (so a pass is never vacuous), with the expected
//! direction worked by hand from the fan's geometry (`VoxelView::sky_visibility`: rays start on
//! the face's top, the first sample a quarter cell up, so no face reads the floor row). Tiny
//! worlds; the random batches use fixed seeds and print them. Worker waits poll a channel
//! against a deadline, never a guessed sleep.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::edit_log::{Edit, chunk_of};
use std::time::Instant;

use Material::{Air, Bedrock, Rock, Soil};

fn cfg(width: u32, height: u32, depth: u32) -> Config {
    Config { width, height, depth, ..Config::default() }
}

/// The plane's index of cell `(x, y, z)`: the voxel texture's order, not the world's.
fn texel(c: &Config, x: u32, y: u32, z: u32) -> usize {
    ((z * c.height + y) * c.width + x) as usize
}

fn coords_of_texel(c: &Config, i: usize) -> (usize, usize, usize) {
    let (w, h) = (c.width as usize, c.height as usize);
    (i % w, (i / w) % h, i / (w * h))
}

/// Ground one to four rows deep (bedrock under soil), a roof at row 8 over `x` 12..24 (the `z`
/// edges left open), a cave on the floor under it (`x` 14..18, `z` 3..6, rows 0..3 open, rock
/// ceiling at 3), and a pillar at `(30, 0..=9, 4)`, the highest solid: the open-sky shortcut
/// starts at row 9. Needs `width ≥ 31`, `height ≥ 11`, `depth ≥ 6`.
fn base(c: &Config) -> Vec<Material> {
    let mut m = vec![Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            let g = 1 + (x * 5 + z * 3) % 4;
            for y in 0..g {
                m[c.index(x.into(), y, z)] = if y == 0 { Bedrock } else { Soil };
            }
        }
    }
    for x in 12..24 {
        for z in 1..c.depth - 1 {
            m[c.index(x, 8, z)] = Rock;
        }
    }
    for x in 14..18 {
        for z in 3..6 {
            for y in 0..3 {
                m[c.index(x, y, z)] = Air;
            }
            m[c.index(x, 3, z)] = Rock;
        }
    }
    for y in 0..10 {
        m[c.index(30, y, 4)] = Rock;
    }
    m
}

fn edited(c: &Config, m: &[Material], edits: &[(i64, u32, u32, Material)]) -> Vec<Material> {
    let mut m = m.to_vec();
    for &(x, y, z, v) in edits {
        m[c.index(x, y, z)] = v;
    }
    m
}

fn whole(c: &Config, m: &[Material]) -> Vec<u8> {
    let mut out = vec![0u8; m.len()];
    sky_plane(c, m, 2, &mut out);
    out
}

/// `old`'s plane brought to `new` by a local re-bake; the plan must be local.
fn local(c: &Config, old: &[Material], plane: &[u8], new: &[Material], threads: usize) -> Vec<u8> {
    let plan = LocalSky::plan(c, &solid_bits(old), &solid_bits(new)).expect("this batch should be re-baked locally");
    let mut out = plane.to_vec();
    plan.bake(c, new, threads, &mut out, &AtomicBool::new(false)).expect("not cancelled");
    out
}

/// The cells where two planes differ, as `(x, y, z, got, want)`.
fn differing(c: &Config, got: &[u8], want: &[u8]) -> Vec<(usize, usize, usize, u8, u8)> {
    got.iter()
        .zip(want)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, (a, b))| {
            let (x, y, z) = coords_of_texel(c, i);
            (x, y, z, *a, *b)
        })
        .collect()
}

fn assert_plane(c: &Config, got: &[u8], want: &[u8], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: plane length");
    let off = differing(c, got, want);
    assert!(
        off.is_empty(),
        "{what}: {} cells differ from the whole bake; first (x, y, z, local, whole): {:?}",
        off.len(),
        &off[..off.len().min(6)]
    );
}

/// One local step from `(m, plane)`: the batch must move the byte at `probe` from what the
/// old plane held (`moved` checks the pair `(before, after)` of the whole bakes), and the
/// local plane must be the whole bake. Returns the new terrain and its plane.
fn step(
    c: &Config,
    m: &[Material],
    plane: &[u8],
    edits: &[(i64, u32, u32, Material)],
    probe: (u32, u32, u32),
    moved: impl Fn(u8, u8) -> bool,
    threads: usize,
    what: &str,
) -> (Vec<Material>, Vec<u8>) {
    let new = edited(c, m, edits);
    let want = whole(c, &new);
    let at = texel(c, probe.0, probe.1, probe.2);
    assert!(moved(plane[at], want[at]), "{what}: precondition: the batch moves {probe:?} as worked by hand ({} -> {})", plane[at], want[at]);
    let got = local(c, m, plane, &new, threads);
    assert_plane(c, &got, &want, what);
    (new, got)
}

/// **A fill above the world's top, far from any terrain, moves the open-sky shortcut row**
/// (top 9 → 12): the cell two rows under it, at a foot the old top called open sky, now has
/// its zenith blocked. Then **its removal drops the top back**, and the plane is the first
/// plane again. A local bake taking the shortcut against the old top keeps 255 under the fill.
#[test]
fn sky_local_a_fill_above_the_top_far_from_terrain_moves_the_open_sky_row_and_back() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let p0 = whole(&c, &m0);
    let (m1, p1) = step(&c, &m0, &p0, &[(5, 12, 1, Rock)], (5, 10, 1), |a, b| a == 255 && b < 255, 1, "fill above the top");
    let m2 = edited(&c, &m1, &[(5, 12, 1, Air)]);
    assert_eq!(solid_bits(&m2), solid_bits(&m0));
    let p2 = local(&c, &m1, &p1, &m2, 3);
    assert_plane(&c, &p2, &p0, "the fill dug away: the first plane again");
}

/// **Digging the world's top cell away lowers the shortcut row** (pillar 9 → roof 8): the face
/// beside the pillar's top, whose 30° ray hit it, now reads open sky; then the rest of the
/// pillar goes.
#[test]
fn sky_local_digging_the_top_away_lowers_the_open_sky_row() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let p0 = whole(&c, &m0);
    let (m1, p1) = step(&c, &m0, &p0, &[(30, 9, 4, Air)], (31, 9, 4), |a, b| a < 255 && b == 255, 1, "the top cell dug");
    let rest: Vec<_> = (4..9).map(|y| (30, y, 4, Air)).collect();
    step(&c, &m1, &p1, &rest, (31, 6, 4), |a, b| b > a, 4, "the rest of the pillar dug");
}

/// **Edits on the `z` edges and the top row**, where rays leave the world: a fill over `z = 0`
/// (and the top rises to 11), a fill in the last row at `z = depth − 1` (top 13), and ground
/// dug at both edges.
#[test]
fn sky_local_edits_on_the_z_edges_and_the_top_row() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let p0 = whole(&c, &m0);
    let (m1, p1) = step(&c, &m0, &p0, &[(8, 11, 0, Rock), (9, 11, 0, Rock)], (8, 10, 0), |a, b| a == 255 && b < 255, 1, "fill over z = 0");
    let (m2, p2) = step(&c, &m1, &p1, &[(26, 13, 7, Rock)], (26, 12, 7), |a, b| a == 255 && b < 255, 2, "fill in the top row at the last z");
    // Ground two rows deep at (2, 0) (rows 1, 2 soil) and at (36, 7) (row 1 soil).
    step(&c, &m2, &p2, &[(2, 2, 0, Air), (2, 1, 0, Air), (36, 1, 7, Air)], (2, 1, 0), |a, b| a == 0 && b > 0, 3, "ground dug at both z edges");
}

/// **The `x` seam, both ways**: a fill at `x = 0` darkens a face at `x = width − 1` (its 60°
/// ray toward +x crosses the seam into it), a fill at `x = width − 1` darkens a face at `x = 0`
/// (its ray toward −x), and a box of ground dug across the seam.
#[test]
fn sky_local_edits_across_the_x_seam_both_ways() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let p0 = whole(&c, &m0);
    let (m1, p1) = step(&c, &m0, &p0, &[(0, 11, 4, Rock)], (39, 10, 4), |a, b| a == 255 && b < 255, 1, "fill at x = 0 seen from x = 39");
    let (m2, p2) = step(&c, &m1, &p1, &[(39, 12, 2, Rock)], (0, 11, 2), |a, b| b < a, 3, "fill at x = 39 seen from x = 0");
    let mut dig = Vec::new();
    for x in 38..42i64 {
        for y in 1..4 {
            for z in 2..5 {
                dig.push((x, y, z, Air));
            }
        }
    }
    // (0, 2): ground three deep, so rows 1 and 2 open up.
    step(&c, &m2, &p2, &dig, (0, 1, 2), |a, b| a == 0 && b > 0, 2, "a box dug across the seam");
}

/// **A hole opened in a roof, then closed in a second batch**: under the hole the zenith
/// opens; closed again, the plane re-baked from the holed one is the very first plane.
#[test]
fn sky_local_a_roof_holed_then_closed_returns_the_first_plane() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let p0 = whole(&c, &m0);
    let (m1, p1) = step(&c, &m0, &p0, &[(20, 8, 4, Air), (21, 8, 4, Air)], (20, 7, 4), |a, b| b > a, 1, "the roof holed");
    let m2 = edited(&c, &m1, &[(20, 8, 4, Rock), (21, 8, 4, Rock)]);
    let p2 = local(&c, &m1, &p1, &m2, 4);
    assert_plane(&c, &p2, &p0, "the roof closed: the first plane again");
}

/// **Floor-row cells**: no face reads the floor row (a fan's first sample is a quarter cell
/// above its face's top), so a floor flip changes its own byte and nothing else; a flip in
/// row 1 changes the floor cell under it too (both read face 0). A local bake that leaves a
/// flipped cell itself out of its region, or never visits row 0, fails here.
#[test]
fn sky_local_floor_row_flips_change_their_own_byte_and_row_one_reaches_the_floor() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let p0 = whole(&c, &m0);
    // Ground two deep at (3, 2): bedrock at row 0, soil at row 1.
    let (m1, p1) = step(&c, &m0, &p0, &[(3, 1, 2, Air)], (3, 1, 2), |a, b| a == 0 && b > 0, 1, "row 1 dug: a pit");
    let floor = texel(&c, 3, 0, 2);
    let only_floor = |before: &[u8], after: &[u8], what: &str| {
        let moved: Vec<usize> = before.iter().zip(after).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
        assert_eq!(moved, vec![floor], "{what}: a floor flip moves its own byte alone");
    };
    let (m2, p2) = step(&c, &m1, &p1, &[(3, 0, 2, Air)], (3, 0, 2), |a, b| a == 0 && b > 0, 2, "the pit's floor dug");
    only_floor(&p1, &p2, "the floor dug");
    let (m3, p3) = step(&c, &m2, &p2, &[(3, 0, 2, Bedrock)], (3, 0, 2), |a, b| a > 0 && b == 0, 3, "the floor filled again");
    only_floor(&p2, &p3, "the floor filled");
    let (m4, p4) = step(&c, &m3, &p3, &[(3, 0, 2, Air)], (3, 0, 2), |a, b| a == 0 && b > 0, 1, "the floor dug again");
    // Row 1 filled over the open floor: every ray of face 0 meets it at its first sample.
    step(&c, &m4, &p4, &[(3, 1, 2, Soil)], (3, 0, 2), |a, b| a > 0 && b == 0, 4, "row 1 filled over the open floor");
}

/// **Flips that cancel**: a cell dug and refilled in one batch (no flip at all: the plane is
/// left exactly as it was and no fan is cast), and a dig beside a fill (two flips, the same
/// solid count) re-baked like any other batch.
#[test]
fn sky_local_flips_that_cancel_leave_the_plane_or_bake_like_any_batch() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let p0 = whole(&c, &m0);
    // (6, 5): ground two deep (row 1 soil); (7, 5): three deep (rows 1, 2 soil).
    let refilled = edited(&c, &m0, &[(6, 1, 5, Air), (6, 1, 5, Rock)]);
    assert_eq!(solid_bits(&refilled), solid_bits(&m0));
    if let Some(plan) = LocalSky::plan(&c, &solid_bits(&m0), &solid_bits(&refilled)) {
        let mut out = p0.clone();
        let cast = plan.bake(&c, &refilled, 3, &mut out, &AtomicBool::new(false));
        assert_eq!(cast, Some(0), "no flip, no fan cast again");
        assert_plane(&c, &out, &p0, "dug and refilled");
    }
    // The top cell of (6, 5) dug, the column beside it raised by one.
    step(&c, &m0, &p0, &[(6, 1, 5, Air), (7, 3, 5, Rock)], (6, 1, 5), |a, b| a == 0 && b > 0, 2, "a dig beside a fill");
}

/// **A material change that keeps solidity changes nothing**: soil to rock and bedrock to
/// soil everywhere (far more than an eighth of the cells change material) is no flip; the plane
/// stays byte for byte, through the plan and through the worker.
#[test]
fn sky_local_a_material_change_that_keeps_solidity_changes_no_byte() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let p0 = whole(&c, &m0);
    let m1: Vec<Material> = m0.iter().map(|m| match m {
        Soil => Rock,
        Bedrock => Soil,
        other => *other,
    }).collect();
    assert!(m0.iter().zip(&m1).filter(|(a, b)| a != b).count() * 8 > c.cells(), "precondition: many cells change material");
    if let Some(plan) = LocalSky::plan(&c, &solid_bits(&m0), &solid_bits(&m1)) {
        let mut out = p0.clone();
        assert_eq!(plan.bake(&c, &m1, 2, &mut out, &AtomicBool::new(false)), Some(0), "no flip, no fan cast again");
        assert_plane(&c, &out, &p0, "materials changed, solidity kept");
    }
    let mut worker = SkyWorker::with_threads(2, false);
    worker.submit(0, &c, &m0);
    assert_plane(&c, &next_plane(&mut worker, 0), &p0, "the first plane");
    worker.submit(1, &c, &m1);
    assert_plane(&c, &next_plane(&mut worker, 1), &p0, "materials changed, solidity kept, through the worker");
}

/// A tiny deterministic generator (xorshift64*), so a failing case replays from its seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) % n
    }
}

/// **Many small batches in turn, each re-baked from the plane before it** (so an error would
/// carry and grow): random digs and fills, with the floor row, the top row, the `z` edges and
/// the seam over-sampled, at 1, 2 and 5 threads. Each plane is the whole bake of its terrain.
/// A batch the plan sends to the whole bake (a cone over the plane) takes the whole plane, as
/// the worker does; most must be local, or the test checks nothing.
#[test]
fn sky_local_many_small_batches_in_turn_stay_the_whole_bake() {
    let c = cfg(40, 14, 8);
    let (w, h, d) = (u64::from(c.width), u64::from(c.height), u64::from(c.depth));
    let (mut steps, mut locals) = (0, 0);
    for seed in [1u64, 2, 3, 4, 5] {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ seed);
        let mut m = base(&c);
        let mut plane = whole(&c, &m);
        for batch in 0..10 {
            let mut edits = Vec::new();
            for _ in 0..1 + rng.below(4) {
                let x = match rng.below(4) {
                    0 => w - 2 + rng.below(4),
                    _ => rng.below(w),
                } as i64;
                let y = match rng.below(8) {
                    0 | 1 => 0,
                    2 => h - 1,
                    _ => rng.below(h),
                } as u32;
                let z = match rng.below(4) {
                    0 => 0,
                    1 => d - 1,
                    _ => rng.below(d),
                } as u32;
                let (sx, sy, sz) = if rng.below(4) == 0 { (2, 2, 2) } else { (1, 1, 1) };
                let now_solid = !m[c.index(x, y, z)].is_solid();
                let v = if rng.below(4) == 0 { [Air, Rock, Soil][rng.below(3) as usize] } else if now_solid { Rock } else { Air };
                for dx in 0..sx {
                    for dy in 0..sy {
                        for dz in 0..sz {
                            if y + dy < c.height && z + dz < c.depth {
                                edits.push((x + dx, y + dy, z + dz, v));
                            }
                        }
                    }
                }
            }
            let new = edited(&c, &m, &edits);
            let want = whole(&c, &new);
            let threads = [1, 2, 5][batch % 3];
            steps += 1;
            match LocalSky::plan(&c, &solid_bits(&m), &solid_bits(&new)) {
                Some(plan) => {
                    locals += 1;
                    let mut got = plane.clone();
                    plan.bake(&c, &new, threads, &mut got, &AtomicBool::new(false)).expect("not cancelled");
                    assert_plane(&c, &got, &want, &format!("seed {seed} batch {batch} at {threads} threads, edits {edits:?}"));
                }
                None => {}
            }
            plane = want;
            m = new;
        }
    }
    assert!(locals * 2 >= steps, "only {locals} of {steps} batches were re-baked locally");
}

/// **More than an eighth of the cells flipped is another terrain**: exactly an eighth (the
/// whole floor row of a 16 × 8 × 4 world: 64 of 512, a cone of no volume since no face reads
/// the floor) is re-baked locally and right; one flip more goes to the whole bake.
#[test]
fn sky_local_plan_takes_exactly_an_eighth_of_the_cells_flipped_and_not_one_more() {
    let c = cfg(16, 8, 4);
    let empty = vec![Air; c.cells()];
    let mut floor = empty.clone();
    for z in 0..c.depth {
        for x in 0..c.width {
            floor[c.index(x.into(), 0, z)] = Bedrock;
        }
    }
    assert_eq!(c.cells(), 512);
    let got = local(&c, &empty, &whole(&c, &empty), &floor, 2);
    assert_plane(&c, &got, &whole(&c, &floor), "exactly an eighth flipped (the floor row)");
    let more = edited(&c, &floor, &[(5, 3, 2, Rock)]);
    assert!(LocalSky::plan(&c, &solid_bits(&empty), &solid_bits(&more)).is_none(), "65 of 512 flipped: the whole bake");
}

/// **A cone covering more face slots than the plane has cells goes to the whole bake**: one
/// top-row fill's cone is under the plane's cell count, and is local and right; two in
/// different edit chunks (their boxes counted apart) are over it. The volumes are the cone's
/// own (`SkyCone::volume`), checked as the precondition: by hand, 2793 per box of 4480 cells.
#[test]
fn sky_local_plan_bakes_whole_when_the_cone_exceeds_the_plane() {
    let c = cfg(40, 14, 8);
    let m0 = base(&c);
    let one = edited(&c, &m0, &[(4, 13, 4, Rock)]);
    let two = edited(&c, &one, &[(36, 13, 4, Rock)]);
    let edit = |x: i64| Edit { cell: c.index(x, 13, 4) as u32, was: Air, now: Rock, version: 0 };
    let mut edits = vec![edit(4), edit(36)];
    edits.sort_by_key(|e| chunk_of(&c, e.cell as usize));
    assert_ne!(chunk_of(&c, edits[0].cell as usize), chunk_of(&c, edits[1].cell as usize));
    let (v1, v2) = (SkyCone::of(&c, &edits[..1]).volume(), SkyCone::of(&c, &edits).volume());
    assert!(v1 <= c.cells() && v2 > c.cells(), "precondition: cone volumes {v1} and {v2} against {} cells", c.cells());
    let got = local(&c, &m0, &whole(&c, &m0), &one, 3);
    assert_plane(&c, &got, &whole(&c, &one), "one top-row fill");
    assert!(LocalSky::plan(&c, &solid_bits(&m0), &solid_bits(&two)).is_none(), "the cone over the plane: the whole bake");
}

/// The next plane the worker hands out, which must carry id `id`; bounded.
fn next_plane(worker: &mut SkyWorker, id: u64) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "plane {id} never landed");
        if worker.wait(Duration::from_millis(20))
            && let Some((got, plane)) = worker.poll()
        {
            assert_eq!(got, id, "the plane handed out");
            return plane;
        }
    }
}

/// **Another shape is never re-baked from the last plane**, even with a solidity of the same
/// length: a 16 × 8 × 4 terrain, then the same cells as an 8 × 16 × 4 one (its solid bits
/// identical, so neither "unchanged" nor a diff may be taken), then the first shape again with
/// one flip. Each plane is its own whole bake.
#[test]
fn sky_worker_bakes_whole_after_a_shape_change_of_the_same_cell_count() {
    let (a, b) = (cfg(16, 8, 4), cfg(8, 16, 4));
    let mut m = vec![Air; a.cells()];
    for z in 0..a.depth {
        for x in 0..a.width {
            for y in 0..1 + (x * 3 + z) % 3 {
                m[a.index(x.into(), y, z)] = Soil;
            }
        }
    }
    m[a.index(5, 5, 1)] = Rock;
    let flipped = edited(&a, &m, &[(9, 4, 2, Rock)]);
    assert_ne!(whole(&a, &m), whole(&b, &m), "precondition: the shapes' planes differ");
    // Precondition: the one-flip diff applied to the other shape's plane is wrong.
    let plan = LocalSky::plan(&a, &solid_bits(&m), &solid_bits(&flipped)).expect("a one-flip plan");
    let mut stale = whole(&b, &m);
    plan.bake(&a, &flipped, 1, &mut stale, &AtomicBool::new(false));
    assert_ne!(stale, whole(&a, &flipped), "precondition: a diff across shapes is detectable");
    let mut worker = SkyWorker::with_threads(2, false);
    worker.submit(0, &a, &m);
    assert_plane(&a, &next_plane(&mut worker, 0), &whole(&a, &m), "the first shape");
    worker.submit(1, &b, &m);
    assert_plane(&b, &next_plane(&mut worker, 1), &whole(&b, &m), "the same cells in another shape");
    worker.submit(2, &a, &flipped);
    assert_plane(&a, &next_plane(&mut worker, 2), &whole(&a, &flipped), "the first shape again, one flip");
}

/// Planes waiting in the previews' queue, the one baking (or held) included.
fn turns_queued() -> usize {
    PLANE_TURNS.queue.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// **Edits that arrive while a plane is in progress fold into the next plane, never mix**: a
/// preview worker's first (whole) bake is held behind the previews' turn; meanwhile edit A,
/// then edit B (A plus a second dig far away) are submitted. The next plane after the first is
/// B's whole bake, A is never handed out (a newer job supersedes one still waiting), and every
/// plane equals its own terrain's whole bake. Re-baking B's diff from A onto the first plane
/// (the diff against the dropped job, not the plane) would leave A's dig unlit: checked to be
/// detectable first.
#[test]
fn sky_worker_folds_edits_queued_during_a_bake_into_the_newest_terrains_plane() {
    let _queues = preview_queues();
    let c = cfg(34, 12, 6);
    let t0 = base(&c);
    let mut a_dig = Vec::new();
    let mut b_dig = Vec::new();
    for x in 4..6 {
        for z in 1..3 {
            a_dig.extend((1..4).map(|y| (x, y, z, Air)));
            b_dig.extend((1..4).map(|y| (x + 22, y, z + 2, Air)));
        }
    }
    let ta = edited(&c, &t0, &a_dig);
    let tb = edited(&c, &ta, &b_dig);
    let wrong_plan = LocalSky::plan(&c, &solid_bits(&ta), &solid_bits(&tb)).expect("a local plan");
    let mut mixed = whole(&c, &t0);
    wrong_plan.bake(&c, &tb, 1, &mut mixed, &AtomicBool::new(false));
    assert_ne!(mixed, whole(&c, &tb), "precondition: a plane mixing two terrains is detectable");
    let terrains = [&t0, &ta, &tb];

    let turn = hold_plane_turns();
    let mut worker = SkyWorker::with_threads(2, true);
    worker.submit(0, &c, &t0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while turns_queued() < 2 {
        assert!(Instant::now() < deadline, "the worker never queued its first bake behind the held turn");
        std::thread::yield_now();
    }
    worker.submit(1, &c, &ta);
    worker.submit(2, &c, &tb);
    drop(turn);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut seen = Vec::new();
    loop {
        assert!(Instant::now() < deadline, "the newest plane never landed (seen {seen:?})");
        if worker.wait(Duration::from_millis(20))
            && let Some((id, plane)) = worker.poll()
        {
            assert_ne!(id, 1, "edit A, superseded while waiting, was handed out");
            assert_plane(&c, &plane, &whole(&c, terrains[id as usize]), &format!("plane {id}"));
            seen.push(id);
            if id == 2 {
                break;
            }
        }
    }
}

/// **Only whole bakes enter the plane cache**: a live worker's first plane (whole) is kept for
/// its terrain, its next one (re-baked locally after a dig) is not; a fresh renderer of the dug
/// terrain bakes it whole, and that plane is then kept.
#[test]
fn sky_worker_keeps_whole_bakes_in_the_plane_cache_and_never_a_local_one() {
    let c = cfg(36, 11, 6);
    let t0 = base(&c);
    let t1 = edited(&c, &t0, &[(5, 1, 2, Air), (5, 2, 2, Air)]);
    assert!(LocalSky::plan(&c, &solid_bits(&t0), &solid_bits(&t1)).is_some(), "precondition: the dig is local");
    let dims = dims_of(&c);
    assert!(known_plane(dims, &solid_bits(&t0)).is_none() && known_plane(dims, &solid_bits(&t1)).is_none(), "a shape no other bake used");
    {
        let mut live = SkyWorker::with_threads(2, false);
        live.submit(0, &c, &t0);
        assert_plane(&c, &next_plane(&mut live, 0), &whole(&c, &t0), "the first plane");
        live.submit(1, &c, &t1);
        assert_plane(&c, &next_plane(&mut live, 1), &whole(&c, &t1), "the dug plane");
    }
    let kept = known_plane(dims, &solid_bits(&t0)).expect("the whole bake is kept");
    assert_plane(&c, &kept, &whole(&c, &t0), "the kept whole plane");
    assert!(known_plane(dims, &solid_bits(&t1)).is_none(), "a locally re-baked plane was put in the cache");
    let mut fresh = SkyWorker::with_threads(2, false);
    fresh.submit(0, &c, &t1);
    assert_plane(&c, &next_plane(&mut fresh, 0), &whole(&c, &t1), "a fresh renderer's plane");
    let kept = known_plane(dims, &solid_bits(&t1)).expect("the fresh renderer's whole bake is kept");
    assert_plane(&c, &kept, &whole(&c, &t1), "the kept fresh plane");
}
