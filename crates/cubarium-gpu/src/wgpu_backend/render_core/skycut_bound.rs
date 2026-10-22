//! SKYCUT-TESTS (2026-10-21): independent checks of the sky-cut rebuild's frame bound
//! (`skycut.rs`: `open_costs`, `Stats`, `RowBound`, `plan_frames`).
//!
//! Oracle: a step-for-step f32 replay of the kernel as written in the WGSL (`rcSkyCut`,
//! `rcSkyRay`, `rcSkip`, `rcRcp` in `shaders/rcore.wgsl`, the bricks of `rcore_bricks.wgsl`,
//! the count of `skyCutCount` in `rcore_skycut.wgsl`), not the module's own replay. A cell's
//! loop steps are the iterations of `rcSkyRay`'s loop over its 17 rays, the iteration that
//! returns included. The GPU may contract `p + d * s` into a fused multiply-add and its
//! `cos`/`sin` are only accurate to 2^-11 absolute (WGSL), so the kernel is replayed three
//! ways (plain, fused, and with the fan's azimuths jittered within that error) and the
//! bound must cover the dearest. A cell's steps do not depend on the cut (the cut only picks
//! what `rcSkyRay` returns), so checking every row covers every cut level.
#![forbid(unsafe_code)]

use super::skycut::{CellBox, MAX_STEPS, Region, RowBound, Stats, cell_costs, partial_regions, plan_frames};

pub(super) type World = (u32, u32, u32);

/// A terrain as the GPU holds it: its solid cells (x fastest, then y, then z) and the terrain
/// bit of its 4³ and 16³ bricks (the OR of their cells inside the world).
#[derive(Clone)]
pub(super) struct Terrain {
    pub(super) world: World,
    solid: Vec<bool>,
    b1: Vec<bool>,
    b2: Vec<bool>,
}

impl Terrain {
    pub(super) fn new(world: World, f: impl Fn(u32, u32, u32) -> bool) -> Self {
        let (w, h, d) = world;
        let mut solid = vec![false; (w * h * d) as usize];
        for z in 0..d {
            for y in 0..h {
                for x in 0..w {
                    solid[((z * h + y) * w + x) as usize] = f(x, y, z);
                }
            }
        }
        Self::of(world, solid)
    }

    fn of(world: World, solid: Vec<bool>) -> Self {
        let (w, h, d) = world;
        let (n1, n2) = (Self::dims(world, 2), Self::dims(world, 4));
        let mut b1 = vec![false; (n1.0 * n1.1 * n1.2) as usize];
        let mut b2 = vec![false; (n2.0 * n2.1 * n2.2) as usize];
        for z in 0..d {
            for y in 0..h {
                for x in 0..w {
                    if solid[((z * h + y) * w + x) as usize] {
                        b1[(((z >> 2) * n1.1 + (y >> 2)) * n1.0 + (x >> 2)) as usize] = true;
                        b2[(((z >> 4) * n2.1 + (y >> 4)) * n2.0 + (x >> 4)) as usize] = true;
                    }
                }
            }
        }
        Self { world, solid, b1, b2 }
    }

    fn dims(world: World, shift: u32) -> (u32, u32, u32) {
        let b = 1u32 << shift;
        (world.0.div_ceil(b), world.1.div_ceil(b), world.2.div_ceil(b))
    }

    pub(super) fn solid(&self, x: u32, y: u32, z: u32) -> bool {
        let (w, h, _) = self.world;
        self.solid[((z * h + y) * w + x) as usize]
    }

    /// `at(c)`: x round the ring.
    fn at(&self, c: [i32; 3]) -> bool {
        let x = c[0].rem_euclid(self.world.0 as i32) as u32;
        self.solid(x, c[1] as u32, c[2] as u32)
    }

    /// The terrain bit of the brick (`shift` 2: 4³, `rcB1`; 4: 16³, `rcB2`) holding `c`.
    fn brick(&self, c: [i32; 3], shift: u32) -> bool {
        let wx = c[0].rem_euclid(self.world.0 as i32) as u32;
        let n = Self::dims(self.world, shift);
        let (bx, by, bz) = (wx >> shift, (c[1] as u32) >> shift, (c[2] as u32) >> shift);
        let i = ((bz * n.1 + by) * n.0 + bx) as usize;
        if shift == 2 { self.b1[i] } else { self.b2[i] }
    }

    /// The terrain with each box (x wrapping round the ring) filled (`true`) or dug.
    pub(super) fn edited(&self, edits: &[(CellBox, bool)]) -> Self {
        let (w, h, d) = self.world;
        let mut solid = self.solid.clone();
        for (b, fill) in edits {
            for z in b.z.start..b.z.end.min(d) {
                for y in b.y.start..b.y.end.min(h) {
                    for x in b.x.clone() {
                        solid[((z * h + y) * w + x % w) as usize] = *fill;
                    }
                }
            }
        }
        Self::of(self.world, solid)
    }

    /// What `skyCutCount` writes: per row `z · h + y` its cells of terrain whose 4³ and 16³
    /// bricks hold terrain, then per 4³ brick row `(zb, yb)` whether any of its bricks does.
    pub(super) fn words(&self) -> Vec<u32> {
        let (w, h, d) = self.world;
        let mut out = Vec::new();
        for z in 0..d {
            for y in 0..h {
                let c = |x: u32| [x as i32, y as i32, z as i32];
                out.push((0..w).filter(|&x| self.at(c(x)) && self.brick(c(x), 2) && self.brick(c(x), 4)).count() as u32);
            }
        }
        for zb in 0..d.div_ceil(4) {
            for yb in 0..h.div_ceil(4) {
                out.push(u32::from((0..w.div_ceil(4)).any(|xb| self.brick([4 * xb as i32, 4 * yb as i32, 4 * zb as i32], 2))));
            }
        }
        out
    }

    /// `rcSkip(o, d, rcp, st, c, B).t`: where the ray leaves the `b`³ brick holding `c` (a
    /// brick at the seam stops at the seam).
    fn skip_t(&self, o: [f32; 3], d: [f32; 3], rcp: [f32; 3], st: [i32; 3], c: [i32; 3], b: i32) -> f32 {
        let w = self.world.0 as i32;
        let wx = c[0].rem_euclid(w);
        let bx = (wx / b) * b;
        let lo = [c[0] - (wx - bx), (c[1] / b) * b, (c[2] / b) * b];
        let hi = [lo[0] + b.min(w - bx), lo[1] + b, lo[2] + b];
        let tb: [f32; 3] = std::array::from_fn(|a| {
            let bound = if st[a] > 0 { hi[a] } else { lo[a] } as f32;
            if d[a].abs() > 1e-7 { (bound - o[a]) * rcp[a] } else { 1e30 }
        });
        tb[0].min(tb[1].min(tb[2]))
    }

    /// `rcSkyRay(p, d)`'s loop iterations.
    fn ray(&self, p: [f32; 3], d: [f32; 3], skip: bool, fused: bool) -> u32 {
        let (h, depth) = (self.world.1 as f32, self.world.2 as f32);
        let st = d.map(|v| if v >= 0.0 { 1 } else { -1 });
        let rcp = d.map(|v| if v.abs() > 1e-7 { 1.0 / v } else { 1e30 });
        let mut k: i32 = 1;
        for i in 0..MAX_STEPS {
            let s = 0.25f32 * k as f32;
            let q: [f32; 3] = std::array::from_fn(|a| if fused { d[a].mul_add(s, p[a]) } else { p[a] + d[a] * s });
            if q[1] >= h || q[2] < 0.0 || q[2] >= depth {
                return i + 1;
            }
            let c = q.map(|v| v.floor() as i32);
            let mut b = 0;
            if skip {
                if !self.brick(c, 4) {
                    b = 16;
                } else if !self.brick(c, 2) {
                    b = 4;
                }
            }
            if b > 0 {
                let t = self.skip_t(p, d, rcp, st, c, b);
                k = (k + 1).max((t * 4.0).ceil() as i32);
                continue;
            }
            if self.at(c) {
                return i + 1;
            }
            k += 1;
        }
        MAX_STEPS
    }

    /// The loop steps `skyCutBuild` takes for cell `(x, y, z)` (`rcSkyCut`'s 17 rays).
    pub(super) fn cell(&self, x: u32, y: u32, z: u32, fan: &Fan, skip: bool) -> u64 {
        let p = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        fan.rays.iter().map(|&r| u64::from(self.ray(p, r, skip, fan.fused))).sum()
    }

    /// Per row `z · h + y`, each cell's dearest steps over `fans`.
    pub(super) fn kernel_rows(&self, fans: &[Fan], skip: bool) -> Vec<Vec<u64>> {
        let (w, h, d) = self.world;
        let mut out = Vec::with_capacity((h * d) as usize);
        for z in 0..d {
            for y in 0..h {
                out.push((0..w).map(|x| fans.iter().map(|f| self.cell(x, y, z, f, skip)).max().unwrap()).collect());
            }
        }
        out
    }
}

/// `rcSkyCut`'s fan as the kernel computes it in f32 (the zenith; per azimuth `a · π/4`, the
/// ray at 60° and at 30° up), and whether `p + d · s` is fused.
pub(super) struct Fan {
    rays: [[f32; 3]; 17],
    fused: bool,
}

impl Fan {
    fn with(fused: bool, jitter: impl Fn(usize) -> [f32; 2]) -> Self {
        let (s, c) = (0.866_025_403_784_438_6f32, 0.5f32);
        let mut rays = [[0.0, 1.0, 0.0]; 17];
        for a in 0..8 {
            let phi = a as f32 * 0.785_398_163_397_448_3f32;
            let j = jitter(a);
            let (hx, hz) = (phi.cos() + j[0], phi.sin() + j[1]);
            rays[1 + 2 * a] = [c * hx, s, c * hz];
            rays[2 + 2 * a] = [s * hx, c, s * hz];
        }
        Self { rays, fused }
    }

    /// Plain and fused, and two jitters of the azimuths within WGSL's `cos`/`sin` error.
    pub(super) fn variants() -> Vec<Fan> {
        let e = 1.0 / 2048.0;
        vec![
            Self::with(false, |_| [0.0; 2]),
            Self::with(true, |_| [0.0; 2]),
            Self::with(false, |a| if a % 2 == 0 { [e, -e] } else { [-e, e] }),
            Self::with(true, |a| if a % 3 == 0 { [-e, -e] } else { [e, e] }),
        ]
    }
}

/// A small xorshift (seeded tests, no crate).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n.max(1)
    }
}

/// Random ground (columns up to half the height), floating blocks and dug caves, x round the
/// ring.
pub(super) fn random_terrain(world: World, seed: u64) -> Terrain {
    let (w, h, d) = world;
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let ground: Vec<u32> = (0..w * d).map(|_| rng.below(h / 2 + 1)).collect();
    let base = Terrain::new(world, |x, y, z| y < ground[(z * w + x) as usize]);
    let mut edits = Vec::new();
    for fill in [true, true, true, false, false] {
        let (x, y, z) = (rng.below(w), rng.below(h), rng.below(d));
        let (sx, sy, sz) = (1 + rng.below(5), 1 + rng.below(4), 1 + rng.below(4));
        edits.push((CellBox { x: x..x + sx, y: y..(y + sy).min(h), z: z..(z + sz).min(d) }, fill));
    }
    base.edited(&edits)
}

/// The hand-built worlds the brief names, and random ones.
fn worlds() -> Vec<(String, Terrain)> {
    let mut v = Vec::new();
    for (seed, world) in [(1u64, (21, 16, 12)), (2, (21, 16, 12)), (3, (13, 20, 9)), (4, (37, 12, 8))] {
        v.push((format!("random seed {seed} {world:?}"), random_terrain(world, seed)));
    }
    v.push(("one brick wide (4, 16, 12)".into(), random_terrain((4, 16, 12), 5)));
    v.push(("narrower than a brick (3, 12, 8)".into(), random_terrain((3, 12, 8), 6)));
    v.push(("terrain only in the top row".into(), Terrain::new((20, 16, 12), |x, y, z| y == 15 && (x * 7 + z * 3) % 5 < 2)));
    // A slab over a column of empty bricks: the floor, then nothing until the slab at 13..16.
    v.push(("floating slab over an empty brick column".into(), Terrain::new((24, 20, 12), |x, y, z| y == 0 || ((13..16).contains(&y) && (4..16).contains(&x) && (2..10).contains(&z)))));
    // Empty 4³ brick rows inside 16³ brick rows that hold terrain (the floor, one cell at 16),
    // on rings where every few cells is the seam: a ray's empty-brick skips are many a brick
    // row, one a brick it crosses round the ring.
    for w in [1u32, 2, 3, 6] {
        v.push((format!("empty brick rows on a ring {w} wide"), Terrain::new((w, 32, 8), |x, y, z| y == 0 || (x == 0 && y == 16 && z == 4))));
    }
    // A pillar by the seam with a ledge reaching round the ring over the floor.
    v.push((
        "overhang across the seam".into(),
        Terrain::new((22, 16, 12), |x, y, z| {
            let pillar = (20..22).contains(&x) && (5..7).contains(&z) && y < 10;
            let ledge = (8..10).contains(&y) && (x >= 16 || x < 4) && (3..9).contains(&z);
            y == 0 || pillar || ledge
        }),
    ));
    v
}

/// Every row: the bound for any `n` of its cells is at least the kernel's dearest `n`.
fn assert_bounds(what: &str, b: &RowBound, kernel: &[Vec<u64>]) {
    let (w, h, d) = b.world;
    let mut bad = Vec::new();
    for z in 0..d {
        for y in 0..h {
            let mut cells = kernel[(z * h + y) as usize].clone();
            cells.sort_unstable_by(|a, b| b.cmp(a));
            let mut dearest = 0u64;
            for n in 1..=w {
                dearest += cells[n as usize - 1];
                let got = b.of(y, z, n);
                if got < dearest {
                    bad.push(format!("(y {y}, z {z}) n {n}: bound {got} < kernel {dearest}"));
                    break;
                }
            }
        }
    }
    assert!(bad.is_empty(), "{what}: the bound is under the kernel in {} rows, first {:?}", bad.len(), &bad[..bad.len().min(4)]);
}

fn counted(t: &Terrain) -> Stats {
    Stats::from_words(t.world, &t.words())
}

/// **Never under the kernel**: on every world, with brick skipping on (the counted open costs)
/// and off (the air costs with the counted cheap cells), and without any count (the air costs,
/// every cell open), the bound for any run of a row's cells is at least the kernel's steps.
/// Rejects a skip bound that undercounts empty-brick skips (the seam's short bricks, a skip
/// landing on its own brick's face, 16³ rows), a lit row walked short, and cheap cells counted
/// where a ray goes further.
#[test]
fn the_bound_is_never_under_the_kernel() {
    let fans = Fan::variants();
    for (what, t) in worlds() {
        let world = t.world;
        let mut st = counted(&t);
        let air = cell_costs(world);
        for skip in [true, false] {
            let kernel = t.kernel_rows(&fans, skip);
            let open = if skip { st.open(world).to_vec() } else { air.clone() };
            assert_bounds(&format!("{what}, skip {skip}, counted"), &RowBound { world, open: &open, cheap: Some(&st.cheap) }, &kernel);
            assert_bounds(&format!("{what}, skip {skip}, no count"), &RowBound { world, open: &air, cheap: None }, &kernel);
        }
    }
}

/// Edits in boxes (x wrapping) on a terrain: a dig through a lid, a fill in an empty brick
/// row, a box across the seam (its x past the width), and a mix.
fn edits(t: &Terrain) -> Vec<(&'static str, Vec<(CellBox, bool)>)> {
    let (w, h, d) = t.world;
    let b = |x: std::ops::Range<u32>, y: std::ops::Range<u32>, z: std::ops::Range<u32>| CellBox { x, y: y.start.min(h - 1)..y.end.min(h), z: z.start.min(d - 1)..z.end.min(d) };
    vec![
        ("dig", vec![(b(2..5, h / 2..h / 2 + 3, 1..4), false)]),
        ("fill", vec![(b(w / 2..w / 2 + 1, h - 3..h - 2, d / 2..d / 2 + 2), true)]),
        ("across the seam", vec![(b(w - 2..w + 3, 2..h - 1, 0..3), false), (b(w - 1..w + 2, h - 4..h - 2, d - 3..d), true)]),
        ("mixed", vec![(b(0..w, 1..3, 2..3), false), (b(1..3, h - 2..h, 0..d), true), (b(3..4, 0..h, 3..5), false)]),
    ]
}

/// A terrain with a solid lid over all of it (every lid row's cells all cheap), for digs.
fn lidded() -> Terrain {
    Terrain::new((20, 16, 12), |x, y, z| y == 0 || (9..12).contains(&y) || ((5..7).contains(&x) && (4..6).contains(&z) && y < 9))
}

/// **Stale counts never under-count**: a count of the terrain before an edit in known boxes,
/// with the boxes applied (`Stats::apply`, as the core keeps it until a recount lands; once
/// and over two edits in a row), bounds the kernel on the edited terrain, skip on and off.
/// Rejects a dug cell kept cheap (a lid's row loses only the dug cells' cheapness), a filled
/// brick row left unmarked, and a seam box applied to the wrong cells.
#[test]
fn a_count_with_known_boxes_applied_bounds_the_edited_terrain() {
    let fans = Fan::variants();
    let mut terrains = vec![("lidded".to_string(), lidded()), ("random seed 7".to_string(), random_terrain((21, 16, 12), 7))];
    terrains.push(("random seed 8 (one brick wide)".to_string(), random_terrain((4, 16, 12), 8)));
    for (what, t) in &terrains {
        let world = t.world;
        let mut both = (counted(t), t.clone());
        for (edit, boxes) in edits(t) {
            let after = t.edited(&boxes);
            let mut st = counted(t);
            let cell_boxes: Vec<CellBox> = boxes.iter().map(|(b, _)| b.clone()).collect();
            st.apply(world, &cell_boxes);
            both.0.apply(world, &cell_boxes);
            both.1 = both.1.edited(&boxes);
            for skip in [true, false] {
                let kernel = after.kernel_rows(&fans, skip);
                let open = if skip { st.open(world).to_vec() } else { cell_costs(world) };
                assert_bounds(&format!("{what}, {edit}, skip {skip}"), &RowBound { world, open: &open, cheap: Some(&st.cheap) }, &kernel);
            }
        }
        // Every edit in turn over the one count.
        let kernel = both.1.kernel_rows(&fans, true);
        let open = both.0.open(world).to_vec();
        assert_bounds(&format!("{what}, all edits over one count"), &RowBound { world, open: &open, cheap: Some(&both.0.cheap) }, &kernel);
    }
}

/// Cells per `(x, y, z)` the regions (or a frame's boxes) cover, counted.
fn cover(world: World, boxes: &[Region]) -> Vec<u32> {
    let (w, h, d) = world;
    let mut n = vec![0u32; (w * h * d) as usize];
    for &(o, c) in boxes {
        for z in o[2]..o[2] + c[2] {
            for y in o[1]..o[1] + c[1] {
                for x in o[0]..o[0] + c[0] {
                    n[((z * h + y) * w + x) as usize] += 1;
                }
            }
        }
    }
    n
}

/// Plan `regions` on bound `b` and check: every cell of every region cast exactly once; each
/// frame's bound and its kernel steps at most `max(budget, its dearest single cell)`, and over
/// the budget only as a lone cell; a frame closed only when the next cell could not fit.
fn assert_plan(what: &str, b: &RowBound, kernel: &[Vec<u64>], regions: &[Region], budget: u64) -> usize {
    let world = b.world;
    let (w, h, _) = world;
    let frames = plan_frames(regions, |y, z, n| b.of(y, z, n), budget);
    let all: Vec<Region> = frames.iter().flatten().copied().collect();
    assert!(all.iter().all(|&(o, c)| o[0] + c[0] <= w && c.iter().all(|&n| n > 0)), "{what}: a box out of the world or empty: {all:?}");
    assert!(cover(world, &all) == cover(world, regions), "{what}, budget {budget}: the frames do not cast every region's cells exactly once");
    let dearest_all = (0..world.2).flat_map(|z| (0..h).map(move |y| (y, z))).map(|(y, z)| b.of(y, z, 1)).max().unwrap_or(0);
    for (i, f) in frames.iter().enumerate() {
        assert!(!f.is_empty(), "{what}, budget {budget}: frame {i} is empty");
        let mut bound = 0u64;
        let mut steps = 0u64;
        let mut dearest = 0u64;
        let mut cells = 0u64;
        for &(o, c) in f {
            for z in o[2]..o[2] + c[2] {
                for y in o[1]..o[1] + c[1] {
                    bound += b.of(y, z, c[0]);
                    dearest = dearest.max(b.of(y, z, 1));
                    cells += u64::from(c[0]);
                    steps += (o[0]..o[0] + c[0]).map(|x| kernel[(z * h + y) as usize][x as usize]).sum::<u64>();
                }
            }
        }
        let cap = budget.max(dearest);
        assert!(bound <= cap && steps <= cap, "{what}, budget {budget}: frame {i} spends bound {bound}, kernel {steps}, over {cap}");
        assert!(bound <= budget || cells == 1, "{what}, budget {budget}: frame {i} is over the budget ({bound}) with {cells} cells");
        if i + 1 < frames.len() {
            assert!(bound + dearest_all > budget, "{what}, budget {budget}: frame {i} closed at {bound} with room for any cell ({dearest_all})");
        }
    }
    frames.len()
}

/// **Every frame within budget**: whole rebuilds under cuts at 1, mid and height − 1, partial
/// rebuilds of digs (one across the seam), and two overlapping boxes, at budgets from one step
/// (a cell a frame) to the whole rebuild (one frame), on the counted bound, on a count kept
/// over an edit (the edited terrain's kernel) and with no count. Rejects a frame over the
/// budget, a cell dropped or cast twice, a frame closed early, and a plan that ignores the
/// bound's length dependence.
#[test]
fn a_planned_rebuild_casts_every_cell_once_within_the_budget() {
    let fans = [Fan::variants().swap_remove(0)];
    let t = random_terrain((21, 16, 12), 9);
    let world = t.world;
    let (w, h, d) = world;
    let boxes = edits(&t)[2].1.clone();
    let after = t.edited(&boxes);
    let mut kept = counted(&t);
    kept.apply(world, &boxes.iter().map(|(b, _)| b.clone()).collect::<Vec<_>>());
    let mut fresh = counted(&t);
    let air = cell_costs(world);
    let kernel = t.kernel_rows(&fans, true);
    let kernel_after = after.kernel_rows(&fans, true);
    let (fresh_open, kept_open) = (fresh.open(world).to_vec(), kept.open(world).to_vec());
    let bounds = [
        ("counted", RowBound { world, open: &fresh_open, cheap: Some(&fresh.cheap) }, &kernel),
        ("kept over an edit", RowBound { world, open: &kept_open, cheap: Some(&kept.cheap) }, &kernel_after),
        ("no count", RowBound { world, open: &air, cheap: None }, &kernel_after),
    ];
    let digs = [CellBox { x: 3..6, y: 4..7, z: 2..4 }];
    let seam = [CellBox { x: w - 1..w + 2, y: 2..5, z: 5..7 }];
    let mut cases: Vec<(String, Vec<Region>)> = [1, h / 2, h - 1].iter().map(|&top| (format!("whole, cut at {top}"), vec![([0, 0, 0], [w, top, d])])).collect();
    cases.push(("partial, a dig".into(), partial_regions(&digs, world, h - 1)));
    cases.push(("partial, across the seam".into(), partial_regions(&seam, world, h / 2)));
    cases.push(("overlapping boxes".into(), vec![([2, 0, 1], [9, 5, 4]), ([5, 3, 0], [16, 4, 7])]));
    for (bw, b, k) in &bounds {
        for (what, regions) in &cases {
            assert!(!regions.is_empty(), "{what}: no regions");
            let total: u64 = regions.iter().map(|&(o, c)| (o[2]..o[2] + c[2]).flat_map(|z| (o[1]..o[1] + c[1]).map(move |y| (y, z))).map(|(y, z)| b.of(y, z, c[0])).sum::<u64>()).sum();
            for budget in [1, CHEAP_UNIT, total / 7 + 1, total / 2 + 1, total, 2 * total] {
                let n = assert_plan(&format!("{bw}, {what}"), b, k, regions, budget);
                if budget >= total {
                    assert_eq!(n, 1, "{bw}, {what}: budget {budget} over the total {total} took {n} frames");
                }
            }
        }
    }
}

/// A budget between one cell's cost and two (a run's length matters).
const CHEAP_UNIT: u64 = 200;

/// The replay itself, worked by hand on an empty 8x16x8 world (bricks all empty): the zenith
/// from a cell's floor at `y` walks `4 (16 - y)` quarter steps to the top without skipping,
/// and with skipping jumps the empty 16³ brick to the top in one skip and leaves on the next
/// sample (2); from inside a solid cell every ray stops at its first sample (17 a cell).
#[test]
fn the_replay_takes_the_hand_worked_steps() {
    let empty = Terrain::new((8, 16, 8), |_, _, _| false);
    for y in [0u32, 5, 15] {
        let p = [3.5, y as f32, 3.5];
        assert_eq!(empty.ray(p, [0.0, 1.0, 0.0], false, false), 4 * (16 - y), "zenith from y {y}, no skip");
        assert_eq!(empty.ray(p, [0.0, 1.0, 0.0], true, false), 2, "zenith from y {y}, skip");
    }
    let full = Terrain::new((8, 16, 8), |_, _, _| true);
    for f in Fan::variants() {
        assert_eq!(full.cell(2, 3, 4, &f, true), 17);
    }
}
