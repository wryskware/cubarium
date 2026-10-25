//! **The world's topology as arithmetic** (WRAP-CORE, `design/wrap-both-ways-plan-2026-10-23.md`
//! §1.2). Every world wraps in `x`; a **ring** (the strip) has a front (`z = 0`) and a back
//! (`z = depth - 1`) wall, and a **torus** (a square world, Wrysk 2026-10-23: "yeah wrap both
//! ways, go with A") wraps in `z` as well. Every layer asks these types where a column's
//! neighbour is, how far apart two places are, and which columns a neighbourhood covers, so
//! that no layer open-codes a `z` wall again.
//!
//! - [`Wrap`]: cells. A column step, a signed shortest delta, a column's four neighbours, a
//!   neighbourhood as a [`Span`] per axis.
//! - [`WrapM`]: metres, what a `ring_m: f64` parameter is today, with a `z` twin.
//! - [`Span`]: a canonical interval on one axis, which may cross a wrapping axis's seam and is
//!   still one interval.
//! - [`Region`]: a box of columns and rows whose `x` and `z` are spans.
//!
//! **Conventions** (each one is the ring's own, so a ring computes what it computed before):
//! - A shortest delta on a wrapping axis lies in `(-n/2, n/2]`: at exactly half the period it
//!   is the positive one, as `fauna/pose.rs`'s `wrapped_delta` has it. On a bounded axis it is
//!   `to - from`.
//! - A period of 0 in [`WrapM`] means the axis does not wrap.
//! - A span never laps itself: a neighbourhood as wide as the axis or wider is the whole axis
//!   once ([`Wrap::x_span`], [`Wrap::z_span`]), so nothing walks a column twice however small
//!   the world.
//!
//! Plain `Copy` data, no allocation, no `std`: the crate's restricted style.

use core::ops::Range;

/// No neighbour: past a ring's `z` wall ([`Wrap::neighbours4`]). The water rules' own
/// [`crate::water::NONE`] is this value.
pub const NONE: usize = usize::MAX;

/// **A world's extent in columns and which of its axes wrap.** `x` always wraps; `z` wraps on
/// a torus (`wrap_z`) and has two walls on a ring. A column is `z * width + x`, the world's
/// own index order. `width` and `depth` are at least 1 (`Config::validate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Wrap {
    pub width: u32,
    pub depth: u32,
    pub wrap_z: bool,
}

/// Fold a signed difference onto a period `n`: the representative in `(-n/2, n/2]`.
#[inline]
fn fold(d: i64, n: u32) -> i64 {
    let n = i64::from(n);
    let m = d.rem_euclid(n);
    if 2 * m > n { m - n } else { m }
}

/// Wrap `v` onto `0..n` without a division when it is already there, which it nearly always
/// is.
#[inline]
fn wrap_axis(v: i64, n: u32) -> u32 {
    let n64 = i64::from(n);
    if (0..n64).contains(&v) { v as u32 } else { v.rem_euclid(n64) as u32 }
}

impl Wrap {
    /// A ring: `x` wraps, `z` has its walls.
    pub const fn ring(width: u32, depth: u32) -> Wrap {
        Wrap { width, depth, wrap_z: false }
    }

    /// A torus: `x` and `z` wrap.
    pub const fn torus(width: u32, depth: u32) -> Wrap {
        Wrap { width, depth, wrap_z: true }
    }

    /// Columns in the world: `width * depth`.
    #[inline]
    pub const fn columns(self) -> usize {
        self.width as usize * self.depth as usize
    }

    /// `x` onto the ring, `0..width`. Always wraps.
    #[inline]
    pub fn x(self, x: i64) -> u32 {
        wrap_axis(x, self.width)
    }

    /// `z` onto the world: wrapped on a torus; on a ring itself inside `0..depth` and `None`
    /// outside it (past a wall).
    #[inline]
    pub fn z(self, z: i64) -> Option<u32> {
        let d = i64::from(self.depth);
        if (0..d).contains(&z) {
            Some(z as u32)
        } else if self.wrap_z {
            Some(z.rem_euclid(d) as u32)
        } else {
            None
        }
    }

    /// Both at once: the column `(x, z)` names, `None` past a ring's wall.
    #[inline]
    pub fn col(self, x: i64, z: i64) -> Option<(u32, u32)> {
        Some((self.x(x), self.z(z)?))
    }

    /// The column `(dx, dz)` away from column `(x, z)`, `None` past a ring's wall.
    #[inline]
    pub fn step(self, x: u32, z: u32, dx: i64, dz: i64) -> Option<(u32, u32)> {
        self.col(i64::from(x) + dx, i64::from(z) + dz)
    }

    /// The shortest signed way from `from` to `to` round the `x` ring, in `(-width/2,
    /// width/2]`; `from` and `to` need not be canonical.
    #[inline]
    pub fn dx(self, from: i64, to: i64) -> i64 {
        fold(to - from, self.width)
    }

    /// The same in `z` on a torus; `to - from` on a ring.
    #[inline]
    pub fn dz(self, from: i64, to: i64) -> i64 {
        if self.wrap_z { fold(to - from, self.depth) } else { to - from }
    }

    /// A column's four horizontal neighbours in the water exchange's face order — `x - 1`,
    /// `x + 1`, `z - 1`, `z + 1` — as columns (`z * width + x`), with [`NONE`] past a ring's
    /// wall. On a torus the last row's `+z` neighbour is row 0, the first row's `-z` the last.
    #[inline]
    pub fn neighbours4(self, col: usize) -> [usize; 4] {
        let w = self.width as usize;
        let plane = self.columns();
        let z = col / w;
        let x = col - z * w;
        [
            if x == 0 { col + w - 1 } else { col - 1 },
            if x + 1 == w { col + 1 - w } else { col + 1 },
            if z > 0 {
                col - w
            } else if self.wrap_z {
                col + plane - w
            } else {
                NONE
            },
            if z + 1 < self.depth as usize {
                col + w
            } else if self.wrap_z {
                col + w - plane
            } else {
                NONE
            },
        ]
    }

    /// The columns within `r` of column `x` along `x`: `x - r ..= x + r`, wrapped, or the
    /// whole ring once when `2r + 1 >= width`.
    #[inline]
    pub fn x_span(self, x: u32, r: u32) -> Span {
        self.x_interval(i64::from(x) - i64::from(r), i64::from(x) + i64::from(r))
    }

    /// The rows within `r` of row `z` (`z < depth`) along `z`: wrapped on a torus (the whole
    /// axis once when `2r + 1 >= depth`), clipped at the walls on a ring.
    #[inline]
    pub fn z_span(self, z: u32, r: u32) -> Span {
        debug_assert!(z < self.depth, "z_span from row {z} of {}", self.depth);
        self.z_interval(i64::from(z) - i64::from(r), i64::from(z) + i64::from(r))
            .expect("a span round a row of the world meets the world")
    }

    /// The columns `lo ..= hi` (unwrapped, `lo <= hi`) along `x`, as one span: wrapped, or
    /// the whole ring once when the interval is as long as the ring or longer.
    #[inline]
    pub fn x_interval(self, lo: i64, hi: i64) -> Span {
        Span::wrapped(lo, hi, self.width)
    }

    /// The rows `lo ..= hi` (unwrapped, `lo <= hi`) along `z`: wrapped as [`Wrap::x_interval`]
    /// on a torus; on a ring clipped to `0..depth`, and `None` when nothing of it is inside.
    #[inline]
    pub fn z_interval(self, lo: i64, hi: i64) -> Option<Span> {
        if self.wrap_z {
            Some(Span::wrapped(lo, hi, self.depth))
        } else {
            Span::clipped(lo, hi, self.depth)
        }
    }

    /// The same world in metres, at `voxel_m` metres a cell.
    #[inline]
    pub fn metres(self, voxel_m: f64) -> WrapM {
        let x_m = f64::from(self.width) * voxel_m;
        let depth_m = f64::from(self.depth) * voxel_m;
        WrapM {
            x_m,
            z_m: if self.wrap_z { depth_m } else { 0.0 },
            depth_m,
        }
    }
}

/// **A world's extent in metres**: what a `ring_m: f64` parameter is today, with a `z` twin.
/// `x_m` and `z_m` are the periods (a period of 0 does not wrap); `depth_m` is the `z` extent
/// a ring's positions must lie inside ([`WrapM::canon`]), equal to `z_m` on a torus. Build it
/// with [`WrapM::ring`], [`WrapM::torus`] or [`Wrap::metres`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WrapM {
    pub x_m: f64,
    pub z_m: f64,
    pub depth_m: f64,
}

/// Compatibility for callers that only know the x period. Such a value describes
/// a ring with no known z bound; world-aware callers should use `Config::wrap_m()`.
impl From<f64> for WrapM {
    fn from(x_m: f64) -> Self {
        Self::ring(x_m, f64::INFINITY)
    }
}

/// Fold a difference onto a period `p` (0: none) exactly as `fauna/pose.rs`'s `wrapped_delta`
/// does in `x`, so a ring's distances are its old ones bit for bit.
#[inline]
fn fold_m(d: f64, p: f64) -> f64 {
    if p > 0.0 && p.is_finite() {
        let m = d.rem_euclid(p);
        if m > 0.5 * p { m - p } else { m }
    } else {
        d
    }
}

/// `v` onto `0..p`: `rem_euclid`, with the one value it can round up to (`p`, from a tiny
/// negative `v`) sent to 0.
#[inline]
fn canon_m(v: f64, p: f64) -> f64 {
    let m = v.rem_euclid(p);
    if m >= p { 0.0 } else { m }
}

impl WrapM {
    /// A ring `x_m` round and `depth_m` deep.
    pub const fn ring(x_m: f64, depth_m: f64) -> WrapM {
        WrapM { x_m, z_m: 0.0, depth_m }
    }

    /// A torus `x_m` round and `z_m` round.
    pub const fn torus(x_m: f64, z_m: f64) -> WrapM {
        WrapM { x_m, z_m, depth_m: z_m }
    }

    /// `to - from` as `(dx, dz)`, each the shortest way round its axis where it wraps.
    #[inline]
    pub fn delta(self, from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
        (fold_m(to.0 - from.0, self.x_m), fold_m(to.1 - from.1, self.z_m))
    }

    /// The squared straight-line distance between `a` and `b` the shortest way round.
    #[inline]
    pub fn dist2(self, a: (f64, f64), b: (f64, f64)) -> f64 {
        let (dx, dz) = self.delta(a, b);
        dx * dx + dz * dz
    }

    /// `(x, z)` onto the first lap: `x` into `0..x_m`, `z` into `0..z_m` where they wrap; a
    /// ring's `z` must already lie in `0..depth_m`, and `None` is a place off its front or
    /// back. `None` for a coordinate that is not finite.
    #[inline]
    pub fn canon(self, x: f64, z: f64) -> Option<(f64, f64)> {
        if !x.is_finite() || !z.is_finite() {
            return None;
        }
        let x = if self.x_m > 0.0 { canon_m(x, self.x_m) } else { x };
        let z = if self.z_m > 0.0 {
            canon_m(z, self.z_m)
        } else if (0.0..self.depth_m).contains(&z) {
            z
        } else {
            return None;
        };
        Some((x, z))
    }
}

/// **A canonical interval on one axis** of length `n`: `start` in `0..n` and `len` in
/// `1..=n`, the values `start, start + 1, …` taken modulo `n`. On a wrapping axis it may cross
/// the seam and is still one interval; one from a bounded axis has `start + len <= n`, and
/// `wraps` says which kind of axis it lies on (it decides [`Span::union`]). The whole axis is
/// always `start = 0, len = n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: u32,
    pub len: u32,
    pub n: u32,
    pub wraps: bool,
}

impl Span {
    /// The whole axis of length `n`.
    pub const fn whole(n: u32, wraps: bool) -> Span {
        Span { start: 0, len: n, n, wraps }
    }

    /// `lo ..= hi` on a wrapping axis of length `n` (`lo <= hi`, unwrapped): the whole axis
    /// once when it is `n` long or longer.
    #[inline]
    pub fn wrapped(lo: i64, hi: i64, n: u32) -> Span {
        debug_assert!(lo <= hi, "an interval {lo}..={hi} runs backwards");
        let len = hi - lo + 1;
        if len >= i64::from(n) {
            Span::whole(n, true)
        } else {
            Span { start: wrap_axis(lo, n), len: len as u32, n, wraps: true }
        }
    }

    /// `lo ..= hi` on a bounded axis of length `n`, clipped to `0..n`; `None` when none of it
    /// is inside.
    #[inline]
    pub fn clipped(lo: i64, hi: i64, n: u32) -> Option<Span> {
        let (a, b) = (lo.max(0), hi.min(i64::from(n) - 1));
        (a <= b).then(|| Span { start: a as u32, len: (b - a + 1) as u32, n, wraps: false })
    }

    /// Whether canonical value `v` (in `0..n`) is in it.
    #[inline]
    pub fn contains(self, v: u32) -> bool {
        debug_assert!(v < self.n, "value {v} off an axis of {}", self.n);
        let off = if v >= self.start { v - self.start } else { v + self.n - self.start };
        off < self.len
    }

    /// Whether it shares a value with `other` (the same axis).
    #[inline]
    pub fn overlaps(self, other: Span) -> bool {
        debug_assert_eq!(self.n, other.n, "spans on two axes");
        self.contains(other.start) || other.contains(self.start)
    }

    /// The one span holding exactly the values of both, when they overlap or touch end to
    /// start; `None` when a gap lies between them both ways round (or, on a bounded axis,
    /// between them at all).
    pub fn union(self, other: Span) -> Option<Span> {
        debug_assert_eq!((self.n, self.wraps), (other.n, other.wraps), "spans on two axes");
        let n = self.n;
        if !self.wraps {
            let (a0, a1) = (self.start, self.start + self.len);
            let (b0, b1) = (other.start, other.start + other.len);
            if a1 < b0 || b1 < a0 {
                return None;
            }
            let (lo, hi) = (a0.min(b0), a1.max(b1));
            return Some(Span { start: lo, len: hi - lo, n, wraps: false });
        }
        // Grown from `a`'s start to cover `b`, when `b` starts inside `a` or right after it.
        let from = |a: Span, b: Span| -> Option<u32> {
            let off = if b.start >= a.start { b.start - a.start } else { b.start + n - a.start };
            (off <= a.len).then(|| a.len.max(off + b.len))
        };
        let best = match (from(self, other), from(other, self)) {
            (Some(l), Some(m)) if m < l => Some((other.start, m)),
            (Some(l), _) => Some((self.start, l)),
            (None, Some(m)) => Some((other.start, m)),
            (None, None) => None,
        }?;
        Some(if best.1 >= n { Span::whole(n, true) } else { Span { start: best.0, len: best.1, n, wraps: true } })
    }

    /// Its values as at most two increasing runs: `start..` up to the seam and `0..` after it.
    /// The second is empty unless the span crosses the seam.
    #[inline]
    pub fn runs(self) -> [Range<u32>; 2] {
        let end = self.start + self.len;
        if end <= self.n { [self.start..end, 0..0] } else { [self.start..self.n, 0..end - self.n] }
    }

    /// Its values in order from `start`, each once, canonical.
    #[inline]
    pub fn iter(self) -> impl Iterator<Item = u32> {
        let [a, b] = self.runs();
        a.chain(b)
    }
}

/// **A box of the world that may cross either seam**: columns `x` × `z` (spans) and rows
/// `y.0 ..= y.1` (inclusive, as the colony's drag payload has them). The shape every region in
/// the sim and the app takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Region {
    pub x: Span,
    pub y: (u32, u32),
    pub z: Span,
}

impl Region {
    /// Whether canonical cell `(x, y, z)` is in it.
    #[inline]
    pub fn contains(self, x: u32, y: u32, z: u32) -> bool {
        (self.y.0..=self.y.1).contains(&y) && self.x.contains(x) && self.z.contains(z)
    }

    /// Whether column `(x, z)` is under it, whatever the row.
    #[inline]
    pub fn holds_col(self, x: u32, z: u32) -> bool {
        self.x.contains(x) && self.z.contains(z)
    }

    /// Whether it shares a cell with `other`.
    #[inline]
    pub fn overlaps(self, other: Region) -> bool {
        self.y.0 <= other.y.1 && other.y.0 <= self.y.1 && self.x.overlaps(other.x) && self.z.overlaps(other.z)
    }

    /// Columns under it: `x.len * z.len`.
    #[inline]
    pub fn columns(self) -> usize {
        self.x.len as usize * self.z.len as usize
    }

    /// Every column `(x, z)` under it once, canonical, `z` outer: at most two runs per axis,
    /// so at most four rectangles.
    #[inline]
    pub fn for_each_col(self, mut f: impl FnMut(u32, u32)) {
        for zr in self.z.runs() {
            for z in zr {
                for xr in self.x.runs() {
                    for x in xr {
                        f(x, z);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic stream for the sweeps (no `rand` in this crate).
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 33
        }
        fn range(&mut self, lo: i64, hi: i64) -> i64 {
            lo + (self.next() % (hi - lo + 1) as u64) as i64
        }
    }

    const SIZES: [u32; 7] = [1, 2, 3, 4, 7, 8, 33];

    /// The delta laws on both kinds of axis, every pair of a few lap's worth of values.
    #[test]
    fn deltas_are_shortest_antisymmetric_and_land_on_the_target() {
        for &n in &SIZES {
            for wrap_z in [false, true] {
                let w = Wrap { width: n, depth: n, wrap_z };
                for a in -2 * i64::from(n)..3 * i64::from(n) {
                    for b in -2 * i64::from(n)..3 * i64::from(n) {
                        let dx = w.dx(a, b);
                        assert!(2 * dx.abs() <= i64::from(n), "|dx({a}, {b})| = {dx} past half of {n}");
                        assert_eq!(w.x(a + dx), w.x(b), "x({a} + dx) lands on x({b}), n {n}");
                        if 2 * dx != i64::from(n) {
                            assert_eq!(w.dx(b, a), -dx, "dx is antisymmetric off the half period, n {n}");
                        }
                        let dz = w.dz(a, b);
                        if wrap_z {
                            assert!(2 * dz.abs() <= i64::from(n));
                            assert_eq!(w.z(a + dz), w.z(b));
                            if 2 * dz != i64::from(n) {
                                assert_eq!(w.dz(b, a), -dz);
                            }
                        } else {
                            assert_eq!(dz, b - a, "a ring's dz is to - from");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn z_is_the_identity_inside_a_ring_and_none_past_its_walls() {
        let w = Wrap::ring(5, 6);
        for z in -10i64..16 {
            assert_eq!(w.z(z), (0..6).contains(&z).then_some(z as u32));
        }
        let t = Wrap::torus(5, 6);
        for z in -10i64..16 {
            assert_eq!(t.z(z), Some(z.rem_euclid(6) as u32));
        }
        assert_eq!(w.col(-1, 2), Some((4, 2)));
        assert_eq!(w.step(0, 5, -1, 1), None);
        assert_eq!(t.step(0, 5, -1, 1), Some((4, 0)));
    }

    /// Each neighbour is the column one step away, and the ring's walls are `NONE`.
    #[test]
    fn neighbours4_are_the_unit_steps() {
        for &(wd, d) in &[(1u32, 1u32), (3, 1), (1, 4), (4, 4), (5, 3), (8, 6)] {
            for wrap_z in [false, true] {
                let w = Wrap { width: wd, depth: d, wrap_z };
                for z in 0..d {
                    for x in 0..wd {
                        let col = (z * wd + x) as usize;
                        let got = w.neighbours4(col);
                        for (k, (dx, dz)) in [(-1, 0), (1, 0), (0, -1), (0, 1)].into_iter().enumerate() {
                            let want = w.step(x, z, dx, dz).map_or(NONE, |(a, b)| (b * wd + a) as usize);
                            assert_eq!(got[k], want, "{wd}x{d} wrap_z {wrap_z} col ({x}, {z}) face {k}");
                        }
                    }
                }
            }
        }
    }

    /// A span visits each value once, in order from its start, and holds exactly the values
    /// a brute-force walk of the interval names (each once however long the interval).
    #[test]
    fn spans_visit_each_value_once_and_hold_what_they_visit() {
        let mut rng = Lcg(7);
        for &n in &SIZES {
            for wrap_z in [false, true] {
                let w = Wrap { width: n, depth: n, wrap_z };
                for _ in 0..200 {
                    let lo = rng.range(-3 * i64::from(n), 3 * i64::from(n));
                    let hi = lo + rng.range(0, 3 * i64::from(n));
                    let mut want = [false; 64];
                    for v in lo..=hi {
                        if let Some(c) = w.z(v) {
                            want[c as usize] = true;
                        }
                    }
                    let Some(s) = w.z_interval(lo, hi) else {
                        assert!(!want.iter().any(|&b| b), "a ring interval {lo}..={hi} inside 0..{n} came back empty");
                        continue;
                    };
                    let seen: [u32; 64] = {
                        let mut seen = [0u32; 64];
                        for v in s.iter() {
                            seen[v as usize] += 1;
                        }
                        seen
                    };
                    for v in 0..n {
                        assert!(seen[v as usize] <= 1, "{v} visited twice in {s:?}");
                        assert_eq!(seen[v as usize] == 1, want[v as usize], "{v} in {lo}..={hi} on {n}, wrap {wrap_z}: {s:?}");
                        assert_eq!(s.contains(v), want[v as usize]);
                    }
                    assert_eq!(s.iter().next(), Some(s.start));
                    assert_eq!(s.iter().count() as u32, s.len);
                    assert!(s.start < n && s.len >= 1 && s.len <= n);
                    if !wrap_z {
                        assert!(s.start + s.len <= n, "a bounded span crosses no seam");
                    }
                }
            }
        }
    }

    #[test]
    fn a_neighbourhood_wider_than_the_axis_is_the_whole_axis_once() {
        let t = Wrap::torus(8, 5);
        assert_eq!(t.z_span(1, 2), Span::whole(5, true));
        assert_eq!(t.z_span(1, 9), Span::whole(5, true));
        assert_eq!(t.z_span(0, 1), Span { start: 4, len: 3, n: 5, wraps: true });
        assert_eq!(t.x_span(7, 3), Span { start: 4, len: 7, n: 8, wraps: true });
        assert_eq!(t.x_span(7, 4), Span::whole(8, true));
        let r = Wrap::ring(8, 5);
        assert_eq!(r.z_span(0, 1), Span { start: 0, len: 2, n: 5, wraps: false });
        assert_eq!(r.z_span(4, 9), Span::whole(5, false));
    }

    /// Overlap and union against brute force over every pair of small spans.
    #[test]
    fn overlap_and_union_agree_with_the_sets() {
        for n in 1u32..=7 {
            for wraps in [false, true] {
                let mut all = Vec::new();
                for start in 0..n {
                    for len in 1..=n {
                        if wraps || start + len <= n {
                            let s = Span { start, len, n, wraps };
                            if len == n && start != 0 {
                                continue;
                            }
                            all.push(s);
                        }
                    }
                }
                let set = |s: Span| {
                    let mut m = 0u32;
                    for v in s.iter() {
                        m |= 1 << v;
                    }
                    m
                };
                for &a in &all {
                    for &b in &all {
                        let (ma, mb) = (set(a), set(b));
                        assert_eq!(a.overlaps(b), ma & mb != 0, "{a:?} {b:?}");
                        let u = ma | mb;
                        let one = all.iter().any(|&s| set(s) == u);
                        match a.union(b) {
                            Some(s) => assert_eq!(set(s), u, "union of {a:?} {b:?} is {s:?}"),
                            None => assert!(!one, "{a:?} ∪ {b:?} is one span but union said none"),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_region_across_both_seams_is_four_rectangles_of_the_same_columns() {
        let t = Wrap::torus(10, 8);
        let r = Region { x: t.x_interval(8, 11), y: (2, 5), z: t.z_interval(-2, 1).unwrap() };
        let mut cols = Vec::new();
        r.for_each_col(|x, z| cols.push((x, z)));
        assert_eq!(cols.len(), r.columns());
        assert_eq!(cols.len(), 16);
        for &(x, z) in &cols {
            assert!([8, 9, 0, 1].contains(&x) && [6, 7, 0, 1].contains(&z));
            assert!(r.contains(x, 3, z) && !r.contains(x, 6, z));
        }
        let other = Region { x: t.x_interval(1, 3), y: (5, 9), z: t.z_interval(1, 1).unwrap() };
        assert!(r.overlaps(other));
        let apart = Region { y: (6, 9), ..other };
        assert!(!r.overlaps(apart));
    }

    /// The metre twin: shortest, antisymmetric off half a period, a ring's `x` exactly the old
    /// `wrapped_delta`, `z` passed through on a ring, and `canon` the first lap.
    #[test]
    fn metre_deltas_follow_the_cell_laws() {
        let mut rng = Lcg(11);
        let ring = WrapM::ring(10.0, 3.0);
        let torus = WrapM::torus(10.0, 6.0);
        for _ in 0..2000 {
            let a = (rng.range(-3000, 3000) as f64 * 0.0137, rng.range(-3000, 3000) as f64 * 0.0091);
            let b = (rng.range(-3000, 3000) as f64 * 0.0137, rng.range(-3000, 3000) as f64 * 0.0091);
            let (dx, dz) = ring.delta(a, b);
            // `fauna/pose.rs`'s `wrapped_delta`, the ring's rule.
            let mut old = b.0 - a.0;
            old = old.rem_euclid(10.0);
            if old > 5.0 {
                old -= 10.0;
            }
            assert_eq!(dx.to_bits(), old.to_bits());
            assert_eq!(dz.to_bits(), (b.1 - a.1).to_bits());
            let (tx, tz) = torus.delta(a, b);
            assert!(tx.abs() <= 5.0 && tz.abs() <= 3.0);
            let (bx, bz) = torus.delta(b, a);
            if tx.abs() < 5.0 - 1e-9 {
                assert!((bx + tx).abs() < 1e-9);
            }
            if tz.abs() < 3.0 - 1e-9 {
                assert!((bz + tz).abs() < 1e-9);
            }
            assert!((torus.dist2(a, b) - (tx * tx + tz * tz)).abs() < 1e-12);
            let (cx, cz) = torus.canon(a.0, a.1).unwrap();
            assert!((0.0..10.0).contains(&cx) && (0.0..6.0).contains(&cz));
        }
        assert_eq!(ring.canon(-0.5, 1.0), Some((9.5, 1.0)));
        assert_eq!(ring.canon(1.0, 3.0), None);
        assert_eq!(ring.canon(1.0, -0.1), None);
        assert_eq!(torus.canon(1.0, -1e-300), Some((1.0, 0.0)));
        assert_eq!(torus.canon(f64::NAN, 1.0), None);
        assert_eq!(Wrap::torus(4, 8).metres(0.5), WrapM::torus(2.0, 4.0));
        assert_eq!(Wrap::ring(4, 8).metres(0.5), WrapM::ring(2.0, 4.0));
    }
}
