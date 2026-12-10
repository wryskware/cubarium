//! **CAM-COLLIDE: the eye's clearance** (Wrysk, 2026-12-02, after playing the merged camera:
//! "its possible to move the camera into mountains or mesas; theres no ground collision. (or
//! with water although im fine with that)"; "you can mess around with orbiting and get the
//! camera lower to the ground but just plain zooming doesnt do that").
//!
//! One rule for every way the free camera moves: the drawn perspective eye stays outside the
//! terrain by [`EYE_CLEARANCE`] voxels. Precisely, the open box of half-size `half` round the
//! eye overlaps no blocking cell: a solid cell (water is not solid) at or under the slicer's
//! cut, or anything under level 0 (the ground under the world). The box is the clearance in
//! every direction at once: over flat ground the eye is at least `half` above it, beside a cliff
//! at least `half` out from it, and never nearer than `half` to any cell (box distance: the
//! straight-line distance is at least as far). x and z are on any lap; the terrain wraps them.
//!
//! - [`Clearance::rise`]: the lowest height at or over a point where the eye is clear (straight
//!   up through anything in the way).
//! - [`Clearance::sweep`]: move the eye from a clear point toward another along x, then z, then
//!   y, each stopped where the box would first touch terrain; a blocked sideways move climbs
//!   instead (the camera goes up a wall it is pushed into, never through it).
//! - [`Clearance::reach`]: how far the eye can travel along a straight line (the wheel's ray)
//!   before the box touches terrain.
//!
//! The rig ([`super::FreeRig`]) uses these so the drawn camera never shows the inside of the
//! ground and never jumps: see [`super::Collide::Clear`].
#![forbid(unsafe_code)]

use cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN;

/// **CAM-COLLIDE: the eye's clearance from the terrain, voxels** (0.5 m): the wheel's closest
/// zoom from the ground it aims at, and now the nearest the eye comes to terrain by any
/// gesture. One number for the wheel, an orbit and a pan alike (R2), kept at the wheel's bound.
pub const EYE_CLEARANCE: f32 = ZOOM_MIN;

/// A box that overlaps a cell by less than this does not count as touching it, voxels (so a
/// box stopped flush against a face is clear despite rounding).
const TOUCH: f32 = 1e-3;

/// What the eye cannot enter: the world's terrain cells.
pub trait EyeTerrain {
    /// Whether any cell of `lo..=hi` (inclusive cell coordinates; x and z on any lap, y within
    /// `0..height`) is terrain that blocks the eye: solid, not water.
    fn any_solid(&self, lo: [i32; 3], hi: [i32; 3]) -> bool;
}

/// A terrain given by its column tops (`ground(x, z)`: the top of column `(x, z)`, voxels;
/// `None`, empty): every cell under a column's top is solid. For hand-built worlds.
pub struct Columns<F>(pub F);

impl<F: Fn(i32, i32) -> Option<f32>> EyeTerrain for Columns<F> {
    fn any_solid(&self, lo: [i32; 3], hi: [i32; 3]) -> bool {
        (lo[2]..=hi[2]).any(|z| (lo[0]..=hi[0]).any(|x| (self.0)(x, z).is_some_and(|g| g > lo[1] as f32)))
    }
}

/// The rule over one terrain: the box half-size across (x and z) and up (y), and the slicer's
/// visible top (levels at or above `top` are hidden and do not block).
#[derive(Clone, Copy)]
pub struct Clearance<'a> {
    pub terrain: Option<&'a dyn EyeTerrain>,
    pub across: f32,
    pub up: f32,
    pub top: i32,
}

impl<'a> Clearance<'a> {
    /// The rule at clearance `half` in every direction, levels from `top` up hidden.
    pub fn new(terrain: Option<&'a dyn EyeTerrain>, half: f32, top: i32) -> Self {
        Self { terrain, across: half, up: half, top }
    }

    /// The cells the open box round `p` overlaps (by more than [`TOUCH`]), inclusive.
    fn cells(&self, p: [f32; 3]) -> ([i32; 3], [i32; 3]) {
        let h = [self.across, self.up, self.across];
        let lo = std::array::from_fn(|i| (p[i] - h[i] + TOUCH).floor() as i32);
        let hi = std::array::from_fn(|i| (p[i] + h[i] - TOUCH).ceil() as i32 - 1);
        (lo, hi)
    }

    /// Whether any blocking cell is in `lo..=hi`: under level 0 always, a hidden level never.
    fn blocked(&self, lo: [i32; 3], hi: [i32; 3]) -> bool {
        if lo[1] < 0 && hi[1] >= lo[1] {
            return true;
        }
        let top = hi[1].min(self.top - 1);
        if top < lo[1] || hi[0] < lo[0] || hi[2] < lo[2] {
            return false;
        }
        self.terrain.is_some_and(|t| t.any_solid(lo, [hi[0], top, hi[2]]))
    }

    /// Whether the eye at `p` is clear of the terrain.
    pub fn clear(&self, p: [f32; 3]) -> bool {
        let (lo, hi) = self.cells(p);
        !self.blocked(lo, hi)
    }

    /// The lowest height at or above `p`'s at which the eye over `p` is clear.
    pub fn rise(&self, p: [f32; 3]) -> f32 {
        let (lo, hi) = self.cells(p);
        let mut need = p[1];
        let mut level = lo[1];
        // The highest level the box at height `y` overlaps.
        let box_top = |y: f32| (y + self.up - TOUCH).ceil() as i32 - 1;
        loop {
            if level > box_top(need) || level >= self.top.max(0) {
                return need;
            }
            if self.blocked([lo[0], level, lo[2]], [hi[0], level, hi[2]]) {
                need = need.max(level as f32 + 1.0 + self.up);
            }
            level += 1;
        }
    }

    /// Move along axis `a` by `d` from `p` as far as the box stays clear; returns how far it
    /// went. `p` must be clear.
    fn slide(&self, p: &mut [f32; 3], a: usize, d: f32) -> f32 {
        if d == 0.0 || !d.is_finite() {
            return 0.0;
        }
        let half = if a == 1 { self.up } else { self.across };
        let (lo, hi) = self.cells(*p);
        let start = p[a];
        let slab = |s: i32| {
            let (mut l, mut h) = (lo, hi);
            l[a] = s;
            h[a] = s;
            self.blocked(l, h)
        };
        if d > 0.0 {
            let last = (start + d + half - TOUCH).ceil() as i32 - 1;
            for s in hi[a] + 1..=last {
                // Above the world's visible levels nothing blocks.
                if a == 1 && s >= self.top {
                    break;
                }
                if slab(s) {
                    p[a] = (s as f32 - half).max(start);
                    return p[a] - start;
                }
            }
        } else {
            let last = (start + d - half + TOUCH).floor() as i32;
            for s in (last..lo[a]).rev() {
                if slab(s) {
                    p[a] = (s as f32 + 1.0 + half).min(start);
                    return p[a] - start;
                }
            }
        }
        p[a] = start + d;
        d
    }

    /// Move across from `p` toward `to`, one axis and then the other in `order`: where it got
    /// to, how far short of `to` it was stopped, and the height that clears what stopped it
    /// (the eye one voxel on into the wall, lifted clear).
    fn across(&self, mut p: [f32; 3], to: [f32; 3], order: [usize; 2]) -> ([f32; 3], f32, f32) {
        let (mut stopped, mut over) = (0.0, p[1]);
        for a in order {
            let want = to[a] - p[a];
            let short = want - self.slide(&mut p, a, want);
            if short.abs() > 1e-5 {
                stopped += short.abs();
                let mut q = p;
                q[a] += short.signum();
                over = over.max(self.rise(q));
            }
        }
        (p, stopped, over)
    }

    /// The eye moved from `from` toward `to`: across (x then z, or z then x where that is
    /// stopped less: round a corner rather than into it) as far as it stays clear, then up or
    /// down. A sideways move the terrain stops climbs by as much as it was stopped, no higher
    /// than clears what stopped it or where it was going (and does not go down meanwhile), so a
    /// camera pushed into a wall goes up it and over, never through, and a wall between the eye
    /// and a clear place far beyond it (Home, or an animal followed from afar) is climbed too,
    /// not waited behind. `from` not clear (the terrain or the slicer changed under a still
    /// camera, or the camera was placed there) rises straight to clear first.
    pub fn sweep(&self, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
        let mut p = from;
        if !self.clear(p) {
            p[1] = self.rise(p);
        }
        let (mut at, mut stopped, mut over) = self.across(p, to, [0, 2]);
        if stopped > 1e-5 {
            let other = self.across(p, to, [2, 0]);
            if other.1 < stopped {
                (at, stopped, over) = other;
            }
        }
        let mut p = at;
        let mut dy = to[1] - p[1];
        if stopped > 1e-5 {
            let pass = self.rise([to[0], p[1], to[2]]).max(over) - p[1];
            dy = dy.max(stopped.min(pass)).max(0.0);
        }
        self.slide(&mut p, 1, dy);
        p
    }

    /// How far along the straight line from `from` (clear) in unit direction `d` the eye can go,
    /// at most `len`, before the box would touch terrain.
    pub fn reach(&self, from: [f32; 3], d: [f32; 3], len: f32) -> f32 {
        if !(len > 0.0) || !self.clear(from) {
            return 0.0;
        }
        let most = d.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
        // The box swept from `a` to `b` (its bounding box): clear means every point between is.
        let swept_clear = |a: f32, b: f32| {
            let (p, q) = (at(from, d, a), at(from, d, b));
            let (l0, h0) = self.cells(p);
            let (l1, h1) = self.cells(q);
            let lo = std::array::from_fn(|i| l0[i].min(l1[i]));
            let hi = std::array::from_fn(|i| h0[i].max(h1[i]));
            !self.blocked(lo, hi)
        };
        let far = Clearance { across: self.across + 8.0, up: self.up + 8.0, ..*self };
        let mut t = 0.0f32;
        while t < len {
            // Far from everything, a long step: nothing within 8 more voxels of the box.
            if far.clear(at(from, d, t)) {
                t = (t + 8.0 / most).min(len);
                continue;
            }
            let next = (t + 0.5).min(len);
            if swept_clear(t, next) {
                t = next;
                continue;
            }
            let (mut ok, mut bad) = (t, next);
            for _ in 0..12 {
                let mid = 0.5 * (ok + bad);
                if swept_clear(t, mid) { ok = mid } else { bad = mid }
            }
            return ok;
        }
        len
    }
}

fn at(o: [f32; 3], d: [f32; 3], t: f32) -> [f32; 3] {
    [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t]
}

/// DRONE-FEEL (Wrysk 2026-12-09): the eye at `eye`'s height above the top face of the first
/// terrain cell under it in its own column, voxels (never under 0). The scan starts at the
/// eye's level, held under `top` (the map's height, or the slicer's visible top: a hidden level
/// is not ground), and goes down to level 0. With no terrain, or no solid cell in the column,
/// it is the height above the world's floor (level 0's bottom face).
pub fn height_above(terrain: Option<&dyn EyeTerrain>, eye: [f32; 3], top: i32) -> f32 {
    if !eye.iter().all(|v| v.is_finite()) {
        return 0.0;
    }
    let (x, z) = (eye[0].floor() as i32, eye[2].floor() as i32);
    let start = (eye[1].floor() as i32).min(top - 1);
    let ground = terrain.and_then(|t| (0..=start).rev().find(|&y| t.any_solid([x, y, z], [x, y, z])));
    (eye[1] - ground.map_or(0.0, |y| y as f32 + 1.0)).max(0.0)
}
