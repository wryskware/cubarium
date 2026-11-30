//! SUN-MAP-EDGES: the world sun map on the CPU, step for step as the shaders do it
//! (`rcore_sunmap_build.wgsl` `smRay`, `rcore.wgsl` `rcSunMap` and `rcSun`), in `f32` as they
//! are, so that the rule "a sure answer is never wrong" can be tried on random worlds without a
//! device. A world here is a grid of cell opacities (0 open, 1 a whole caster, between a cell
//! part way in or out); the shaders' cell rules reduce to that number (`rcOpacity`).
//!
//! What it holds, in the shaders' own words:
//! - [`World::ray`]: `rcSun`'s march from a point in an open cell toward the sun.
//! - [`build`]: one map texel a line through its centre: the depth of the first whole caster,
//!   the fade bit (a part-way cell on the line), and the near bit: within [`reach`] of the line
//!   a cell that stops any sun stands in front of the plane the line lands on (or anywhere,
//!   for a line that lands on nothing).
//! - [`Map::read`]: lit where the nearest texel's line and everything within `reach` of it is
//!   clear in front of its landing plane and the asker's ray is in front of that plane (from
//!   its own cell, or after one or two cells read open); dark where the cell the map points
//!   at on the asker's own line is a whole caster; else unsure.
//! - [`Map::read_four`]: the reader this replaces (four texels agreeing on depth), kept to
//!   show what it got wrong.
#![forbid(unsafe_code)]

pub type V3 = [f32; 3];
pub type I3 = [i32; 3];

pub const SUN_MARCH: i32 = 128;
const MAX_STEPS: usize = 1024;
pub const MISS: u32 = 65535;
const SM_TOL: f32 = 0.0078125;
const SM_BAND: f32 = 0.03125;
const SM_GRAZE: f32 = 0.0523;
/// How far inside its cell (voxels, every axis) the dark answer's witness point must lie.
const SM_IN: f32 = 1.0 / 512.0;
/// Half a map texel, and a little for `f32`.
pub const SM_REACH: f32 = 0.505;
const SM_REACH_F32: f32 = 0.002;

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(v: V3) -> V3 {
    let len = dot(v, v).sqrt();
    v.map(|x| x / len)
}
fn sign(d: V3) -> I3 {
    d.map(|x| if x > 0.0 { 1 } else if x < 0.0 { -1 } else { 0 })
}
fn rcp(d: V3) -> V3 {
    d.map(|x| if x.abs() > 1e-7 { 1.0 / x } else { 1e30 })
}
fn bounds(o: V3, d: V3, rcp: V3, st: I3, c: I3) -> V3 {
    std::array::from_fn(|i| {
        let b = (c[i] + i32::from(st[i] > 0)) as f32;
        if d[i].abs() > 1e-7 { (b - o[i]) * rcp[i] } else { 1e30 }
    })
}
/// The axis the walk steps next: `rcSun`'s order (x, then y, then z on ties).
fn next_axis(b: V3) -> usize {
    if b[0] < b[1] && b[0] < b[2] {
        0
    } else if b[1] < b[2] {
        1
    } else {
        2
    }
}

pub struct World {
    pub w: i32,
    pub h: i32,
    pub d: i32,
    pub wrap_z: bool,
    /// The exclusive shown top (the slicer's cut): cells at or above it are open to the sun.
    pub top: i32,
    pub cells: Vec<f32>,
}

impl World {
    pub fn new(w: i32, h: i32, d: i32, wrap_z: bool) -> Self {
        Self { w, h, d, wrap_z, top: h, cells: vec![0.0; (w * h * d) as usize] }
    }
    fn index(&self, c: I3) -> usize {
        let z = if self.wrap_z { c[2].rem_euclid(self.d) } else { c[2] };
        ((z * self.h + c[1]) * self.w + c[0].rem_euclid(self.w)) as usize
    }
    pub fn set(&mut self, c: I3, opacity: f32) {
        let i = self.index(c);
        self.cells[i] = opacity;
    }
    fn off_z(&self, z: i32) -> bool {
        !self.wrap_z && (z < 0 || z >= self.d)
    }
    /// `rcOpacity`: what share of the sun cell `c` stops; open above the cut and off the world.
    pub fn opacity(&self, c: I3) -> f32 {
        if c[1] < 0 || c[1] >= self.top || self.off_z(c[2]) {
            return 0.0;
        }
        self.cells[self.index(c)]
    }
    /// A brick's mask: whether any cell of the `b`^3 brick holding `c` stops any sun, the cut
    /// not looked at (the brick images know nothing of it).
    fn brick(&self, c: I3, b: i32) -> bool {
        let lo = [c[0].rem_euclid(self.w) / b * b, c[1] / b * b, if self.wrap_z { c[2].rem_euclid(self.d) } else { c[2] } / b * b];
        for z in lo[2]..(lo[2] + b).min(self.d) {
            for y in lo[1]..(lo[1] + b).min(self.h) {
                for x in lo[0]..(lo[0] + b).min(self.w) {
                    if self.cells[self.index([x, y, z])] > 0.0 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// `rcSun`'s march: the share of the sun that reaches `p` on the boundary of (or in) open
    /// cell `cell`, toward `l`.
    pub fn ray(&self, p: V3, cell: I3, l: V3) -> f32 {
        let st = sign(l);
        let r = rcp(l);
        let t_cap = SUN_MARCH as f32 / (l[0].abs() + l[1].abs() + l[2].abs());
        let mut c = cell;
        let mut t = 0.0;
        let mut t_max = bounds(p, l, r, st, cell);
        let mut through = 1.0f32;
        for _ in 0..MAX_STEPS {
            if c[1] >= self.top || self.off_z(c[2]) || t > t_cap {
                break;
            }
            if c[1] < 0 {
                through = 0.0;
                break;
            }
            let op = self.cells[self.index(c)];
            if op >= 1.0 {
                through = 0.0;
                break;
            }
            if op > 0.0 {
                through *= 1.0 - op;
            }
            let a = next_axis(t_max);
            t = t_max[a];
            c[a] += st[a];
            t_max[a] += r[a].abs();
        }
        through
    }
}

/// The map's frame: `sun_map::Window`, fitted here to hold the whole world.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub sun: V3,
    pub u: V3,
    pub v: V3,
    pub origin: V3,
    pub pitch: f32,
    pub depth_unit: f32,
    pub side: [u32; 2],
}

impl Frame {
    pub fn covering(world: &World, sun: V3, pitch: f32) -> Self {
        Self::over(world, sun, pitch, [-2.0, -2.0], [world.w as f32 + 2.0, world.d as f32 + 2.0])
    }
    /// A frame whose lines pass through every point of the world over x and z in `lo..hi`.
    pub fn over(world: &World, sun: V3, pitch: f32, lo_xz: [f32; 2], hi_xz: [f32; 2]) -> Self {
        let sun = unit(sun);
        let u = if sun[0] == 0.0 && sun[2] == 0.0 { [1., 0., 0.] } else { unit(cross(sun, [0., 1., 0.])) };
        let v = cross(sun, u);
        let (mut lo, mut hi) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
        for x in [lo_xz[0], hi_xz[0]] {
            for y in [-1.0, world.top as f32 + 1.0] {
                for z in [lo_xz[1], hi_xz[1]] {
                    for (i, axis) in [u, v].into_iter().enumerate() {
                        let a = dot([x, y, z], axis);
                        lo[i] = lo[i].min(a);
                        hi[i] = hi[i].max(a);
                    }
                }
            }
        }
        // Texel edges off the cell lattice by an odd fraction, as a real window's are.
        let a = lo[0].floor() - 0.137;
        let b = lo[1].floor() - 0.291;
        let side = [(((hi[0] - a) * pitch).ceil() as u32 + 2), (((hi[1] - b) * pitch).ceil() as u32 + 2)];
        let span = side[1] as f32 / pitch;
        let far = (world.top as f32 + 1.0 - b * v[1] - (span * v[1]).min(0.0)) / sun[1];
        let origin: V3 = std::array::from_fn(|i| a * u[i] + b * v[i] + far * sun[i]);
        let depth_unit = (world.top as f32 + 2.0 + span * v[1].abs()) / (sun[1] * 65534.0);
        Self { sun, u, v, origin, pitch, depth_unit, side }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Texel {
    pub depth: u32,
    pub fade: bool,
    pub near: bool,
}

/// How far (voxels, along each world axis) round a texel's line the near bit looks: as far as
/// a line through the texel's own square can lie from the one through its centre (half a
/// texel along U and along V), so that the nearest texel's line is within it of any asker's.
pub fn reach(frame: &Frame) -> V3 {
    std::array::from_fn(|a| SM_REACH / frame.pitch * (frame.u[a].abs() + frame.v[a].abs()) + SM_REACH_F32)
}

/// One axis's two neighbours of a box on the line, and when each is within reach: the offset
/// (cells), and the times from and until which the line is within reach of the plane between.
#[derive(Clone, Copy)]
struct Side {
    off: i32,
    from: f32,
    until: f32,
}

/// For the box `lo..hi` (cells) the line is in: each axis's neighbour ahead and behind, and
/// when the line is within `rw` of the plane to it. `ahead` and `behind` are the times the
/// line crosses the box's planes (`bounds`).
fn sides(o: V3, d: V3, st: I3, lo: I3, hi: I3, ahead: V3, behind: V3, rw: V3, w: V3) -> [[Side; 2]; 3] {
    std::array::from_fn(|a| {
        if d[a].abs() > 1e-7 {
            [Side { off: st[a], from: ahead[a] - w[a], until: f32::INFINITY }, Side { off: -st[a], from: f32::NEG_INFINITY, until: behind[a] + w[a] }]
        } else {
            // The line keeps its place on this axis: a neighbour is within reach always or never.
            let never = Side { off: 0, from: f32::INFINITY, until: f32::NEG_INFINITY };
            let always = |off| Side { off, from: f32::NEG_INFINITY, until: f32::INFINITY };
            [if hi[a] as f32 - o[a] < rw[a] { always(1) } else { never }, if o[a] - (lo[a] as f32) < rw[a] { always(-1) } else { never }]
        }
    })
}

struct Walk<'a> {
    world: &'a World,
    o: V3,
    d: V3,
    inv: V3,
    st: I3,
    rw: V3,
    w: V3,
}

impl Walk<'_> {
    /// `smClear`: no brick the line comes within reach of while it crosses the `b`^3 brick
    /// holding `c` (from `t0`) holds anything, so the brick may be skipped.
    fn clear(&self, c: I3, b: i32, t0: f32) -> bool {
        let wd = self.world;
        let (lo, hi) = brick_box(wd, c, b);
        let ahead: V3 = std::array::from_fn(|a| if self.d[a].abs() > 1e-7 { ((if self.st[a] > 0 { hi[a] } else { lo[a] }) as f32 - self.o[a]) * self.inv[a] } else { 1e30 });
        let behind: V3 = std::array::from_fn(|a| if self.d[a].abs() > 1e-7 { ((if self.st[a] > 0 { lo[a] } else { hi[a] }) as f32 - self.o[a]) * self.inv[a] } else { -1e30 });
        let t1 = ahead[0].min(ahead[1]).min(ahead[2]);
        let s = sides(self.o, self.d, self.st, lo, hi, ahead, behind, self.rw, self.w);
        let mut clear = true;
        for i in 0..27 {
            let pick = [i % 3, i / 3 % 3, i / 9];
            if i == 0 {
                continue;
            }
            let (mut from, mut until) = (t0, t1);
            let mut rep = c;
            for a in 0..3 {
                if pick[a] > 0 {
                    let side = s[a][pick[a] - 1];
                    from = from.max(side.from);
                    until = until.min(side.until);
                    rep[a] = if side.off > 0 { hi[a] } else { lo[a] - 1 };
                }
            }
            if from > until || rep[1] < 0 || rep[1] >= wd.top || wd.off_z(rep[2]) {
                continue;
            }
            if wd.brick(rep, b) {
                clear = false;
            }
        }
        clear
    }
}

/// The `b`^3 brick holding `c`, in `c`'s lap, cut at the ring's seam as `rcSkip` cuts it.
fn brick_box(wd: &World, c: I3, b: i32) -> (I3, I3) {
    let wx = c[0].rem_euclid(wd.w);
    let bx = wx / b * b;
    let mut lo = [c[0] - (wx - bx), c[1].div_euclid(b) * b, c[2].div_euclid(b) * b];
    let mut hi = [lo[0] + b.min(wd.w - bx), lo[1] + b, lo[2] + b];
    if wd.wrap_z {
        let wz = c[2].rem_euclid(wd.d);
        let bz = wz / b * b;
        lo[2] = c[2] - (wz - bz);
        hi[2] = lo[2] + b.min(wd.d - bz);
    }
    (lo, hi)
}

/// `smRay`: the texel whose line starts at `o` on the sun-side plane and runs along `d` (away
/// from the sun). `skip` walks empty bricks at once, as the shader does.
pub fn line(world: &World, o: V3, d: V3, depth_unit: f32, rw: V3, skip: bool) -> Texel {
    let inv = rcp(d);
    let st = sign(d);
    let top = world.top;
    // The walk starts a cell above the cut and ends a cell below the floor (and a cell past
    // each end of a strip), all open: a line within reach of this one may be in the world
    // where this one is not yet, or no longer.
    let mut enter = ((top as f32 + 1.0 - o[1]) / d[1]).max(0.0);
    let mut leave = (-1.0 - o[1]) / d[1];
    let mut axis = 1;
    if !world.wrap_z {
        if d[2].abs() > 1e-7 {
            let z0 = (-1.0 - o[2]) * inv[2];
            let z1 = (world.d as f32 + 1.0 - o[2]) * inv[2];
            if z0.min(z1) > enter {
                enter = z0.min(z1);
                axis = 2;
            }
            leave = leave.min(z0.max(z1));
        } else if o[2] < -1.0 || o[2] >= world.d as f32 + 1.0 {
            leave = enter;
        }
    }
    let start: V3 = std::array::from_fn(|i| o[i] + enter * d[i]);
    let mut c: I3 = std::array::from_fn(|i| if st[i] < 0 { start[i].ceil() as i32 - 1 } else { start[i].floor() as i32 });
    c[1] = c[1].clamp(-1, top);
    if !world.wrap_z {
        c[2] = c[2].clamp(-1, world.d);
    }
    let w: V3 = std::array::from_fn(|a| rw[a] * inv[a].abs());
    let walk = Walk { world, o, d, inv, st, rw, w };
    let mut t = enter;
    let mut b = bounds(o, d, inv, st, c);
    // A reach of a voxel or more looks past a cell's neighbours: no texel is sure.
    let mut out = Texel { depth: MISS, fade: false, near: rw.iter().any(|&r| r >= 1.0) };
    // The least index along each axis (in the line's direction) of a cell within reach that
    // stops any sun, and whether there is one.
    let mut least = [i32::MAX; 3];
    let mut any = false;
    let (mut hit_axis, mut hit_index, mut t_stop) = (0, 0, 0.0);
    let mut known = [i32::MIN; 3];
    while t < leave && c[1] >= -1 && (world.wrap_z || (c[2] >= -1 && c[2] <= world.d)) {
        let inside = c[1] >= 0 && c[1] < top && !world.off_z(c[2]);
        let looking = out.depth == MISS || t < t_stop;
        if skip && inside && out.depth == MISS {
            let brick = [c[0].rem_euclid(world.w) >> 2, c[1] >> 2, if world.wrap_z { c[2].rem_euclid(world.d) } else { c[2] } >> 2];
            if brick != known {
                let mut size = 0;
                if !world.brick(c, 16) && (out.near || walk.clear(c, 16, t)) {
                    size = 16;
                } else if !world.brick(c, 4) && (out.near || walk.clear(c, 4, t)) {
                    size = 4;
                }
                if size != 0 {
                    // rcSkip: to the cell past the brick, where the line leaves it.
                    let (lo, hi) = brick_box(world, c, size);
                    let tb: V3 = std::array::from_fn(|a| if d[a].abs() > 1e-7 { ((if st[a] > 0 { hi[a] } else { lo[a] }) as f32 - o[a]) * inv[a] } else { 1e30 });
                    axis = next_axis(tb);
                    t = tb[axis];
                    let mut n: I3 = std::array::from_fn(|a| ((o[a] + d[a] * t).floor() as i32).clamp(lo[a], hi[a] - 1));
                    n[axis] = if st[axis] > 0 { hi[axis] } else { lo[axis] - 1 };
                    c = n;
                    b = bounds(o, d, inv, st, c);
                    continue;
                }
                known = brick;
            }
        }
        let exit = next_axis(b);
        let next = b[exit];
        let op = if inside { world.opacity(c) } else { 0.0 };
        if op >= 1.0 && out.depth == MISS {
            let units = (t / depth_unit).round();
            // A depth past the range would be read as another: never sure.
            if units > 65534.0 {
                out.near = true;
            }
            out.depth = units.clamp(0.0, 65534.0) as u32;
            hit_axis = axis;
            hit_index = c[axis] * st[axis];
            t_stop = t + w[axis];
        }
        if op > 0.0 && op < 1.0 && out.depth == MISS {
            out.fade = true;
        }
        if looking && !out.near {
            // The cells within reach of the line while it is in `c`, but the one it came from
            // and the one it goes to (each looked at as the line's own).
            let behind: V3 = std::array::from_fn(|a| b[a] - inv[a].abs());
            let s = sides(o, d, st, c, [c[0] + 1, c[1] + 1, c[2] + 1], b, behind, rw, w);
            for i in 1..27 {
                let pick = [i % 3, i / 3 % 3, i / 9];
                let (mut from, mut until) = (t, next);
                let mut n = c;
                let mut alone = 0;
                for a in 0..3 {
                    if pick[a] > 0 {
                        let side = s[a][pick[a] - 1];
                        from = from.max(side.from);
                        until = until.min(side.until);
                        n[a] += side.off;
                        alone += 1;
                    }
                }
                if from > until {
                    continue;
                }
                if alone == 1 && ((pick[axis] == 2 && d[axis].abs() > 1e-7) || (pick[exit] == 1 && d[exit].abs() > 1e-7)) {
                    continue;
                }
                if world.opacity(n) > 0.0 {
                    any = true;
                    for a in 0..3 {
                        least[a] = least[a].min(n[a] * st[a]);
                    }
                }
            }
        }
        // Past the first whole caster nothing more is asked of the line once it has gone its
        // reach beyond the plane it landed on.
        if out.depth != MISS && next >= t_stop {
            break;
        }
        c[exit] += st[exit];
        b[exit] += inv[exit].abs();
        t = next;
        axis = exit;
    }
    if out.depth == MISS {
        out.near |= any;
    } else {
        out.near |= least[hit_axis] < hit_index;
    }
    out
}

pub struct Map {
    pub frame: Frame,
    pub texels: Vec<Texel>,
}

pub fn build(world: &World, frame: Frame, skip: bool) -> Map {
    build_reach(world, frame, skip, reach(&frame))
}

pub fn build_reach(world: &World, frame: Frame, skip: bool, rw: V3) -> Map {
    let d = frame.sun.map(|x| -x);
    let mut texels = Vec::with_capacity((frame.side[0] * frame.side[1]) as usize);
    for y in 0..frame.side[1] {
        for x in 0..frame.side[0] {
            let (a, b) = ((x as f32 + 0.5) / frame.pitch, (y as f32 + 0.5) / frame.pitch);
            let o: V3 = std::array::from_fn(|i| frame.origin[i] + a * frame.u[i] + b * frame.v[i]);
            texels.push(line(world, o, d, frame.depth_unit, rw, skip));
        }
    }
    Map { frame, texels }
}

impl Map {
    fn at(&self, q: [i32; 2]) -> Texel {
        self.texels[(q[1] as u32 * self.frame.side[0] + q[0] as u32) as usize]
    }

    /// `rcSunMap`: 1 lit, 0 shadowed, -1 unsure, for point `p` in or on open cell `cell`.
    pub fn read(&self, world: &World, p: V3, cell: I3) -> i32 {
        let f = &self.frame;
        let rel: V3 = std::array::from_fn(|i| p[i] - f.origin[i]);
        let t = [dot(rel, f.u) * f.pitch - 0.5, dot(rel, f.v) * f.pitch - 0.5];
        let i0 = [t[0].floor(), t[1].floor()];
        let in_cell = (0..3).all(|a| (p[a] - (cell[a] as f32 + 0.5)).abs() <= 0.5 + 1e-3);
        if !(in_cell && i0[0] >= 0.0 && i0[1] >= 0.0 && i0[0] + 1.0 < f.side[0] as f32 && i0[1] + 1.0 < f.side[1] as f32) {
            return -1;
        }
        let fr = [t[0] - i0[0], t[1] - i0[1]];
        let dp = -dot(rel, f.sun);
        let unit = f.depth_unit;
        let i0 = [i0[0] as i32, i0[1] as i32];
        let near = [i0[0] + i32::from(fr[0] >= 0.5), i0[1] + i32::from(fr[1] >= 0.5)];
        // Lit: the nearest texel's line, and all within reach of it, clear in front of the
        // plane it lands on, and the ray in front of that plane from its own cell on, or
        // from the next or the one after with the cells before it open.
        let tx = self.at(near);
        if !tx.fade && !tx.near {
            if tx.depth == MISS {
                return 1;
            }
            let (du, dv) = ((near[0] as f32 - t[0]) / f.pitch, (near[1] as f32 - t[1]) / f.pitch);
            let back = dp - tx.depth as f32 * unit;
            let h: V3 = std::array::from_fn(|a| p[a] + du * f.u[a] + dv * f.v[a] + back * f.sun[a]);
            let m = h.map(f32::round);
            let on: [bool; 3] = std::array::from_fn(|a| (h[a] - m[a]).abs() <= (0.5 * unit + SM_TOL) * f.sun[a].abs() + 0.002);
            let front = |c: I3| (0..3).all(|a| !on[a] || if f.sun[a] > 0.0 { c[a] >= m[a] as i32 } else { c[a] < m[a] as i32 });
            if on.iter().any(|&x| x) {
                let st = sign(f.sun);
                let r = rcp(f.sun);
                let mut c = cell;
                let mut t_max = bounds(p, f.sun, r, st, cell);
                for i in 0..3 {
                    if front(c) {
                        return 1;
                    }
                    if i == 2 || world.opacity(c) > 0.0 {
                        break;
                    }
                    let a = next_axis(t_max);
                    c[a] += st[a];
                    t_max[a] += r[a].abs();
                }
            }
        }
        // Dark: a whole caster on the asker's own line, where the map says one is.
        let quad = [self.at(i0), self.at([i0[0] + 1, i0[1]]), self.at([i0[0], i0[1] + 1]), self.at([i0[0] + 1, i0[1] + 1])];
        if quad.iter().any(|q| q.fade) {
            return -1;
        }
        let reach = SUN_MARCH as f32 / (f.sun[0].abs() + f.sun[1].abs() + f.sun[2].abs()) - 2.0;
        let depth = |q: &Texel| if q.depth == MISS { -1.0 } else { q.depth as f32 * unit };
        let raws = quad.each_ref().map(depth);
        let mut tried: Vec<I3> = Vec::new();
        for j in 0..6 {
            // The four texels blended (one caster's face seen by all four), the nearest
            // alone, then each of the four half a texel deeper.
            let d = match j {
                0 if raws.iter().all(|&c| c >= 0.0) => {
                    let (a, b) = (raws[0] + (raws[1] - raws[0]) * fr[0], raws[2] + (raws[3] - raws[2]) * fr[0]);
                    a + (b - a) * fr[1]
                }
                0 => -1.0,
                1 => depth(&tx),
                _ if raws[j - 2] >= 0.0 => raws[j - 2] + 0.5 / f.pitch,
                _ => -1.0,
            };
            if d < 0.0 {
                continue;
            }
            let tau = dp - d - (0.5 * unit + SM_TOL + SM_BAND);
            if !(tau > SM_IN && tau < reach) {
                continue;
            }
            let at: V3 = std::array::from_fn(|a| p[a] + tau * f.sun[a]);
            let c: I3 = at.map(|x| x.floor() as i32);
            if !(0..3).all(|a| (at[a] - c[a] as f32).min(c[a] as f32 + 1.0 - at[a]) >= SM_IN) || tried.contains(&c) {
                continue;
            }
            tried.push(c);
            if world.opacity(c) >= 1.0 {
                return 0;
            }
        }
        -1
    }

    /// The reader this replaces: the four texels round `p` each compare their depth with the
    /// plane of the face (normal `n`) on their own line, and answer where all four agree.
    pub fn read_four(&self, p: V3, n: V3) -> i32 {
        let f = &self.frame;
        let ns = dot(n, f.sun);
        let k = f.pitch;
        let rel: V3 = std::array::from_fn(|i| p[i] - f.origin[i]);
        let t = [dot(rel, f.u) * k - 0.5, dot(rel, f.v) * k - 0.5];
        let i0 = [t[0].floor(), t[1].floor()];
        if !(ns >= SM_GRAZE && i0[0] >= 0.0 && i0[1] >= 0.0 && i0[0] + 1.0 < f.side[0] as f32 && i0[1] + 1.0 < f.side[1] as f32) {
            return -1;
        }
        let dp = -dot(rel, f.sun);
        let grad = [dot(n, f.u) / (ns * k), dot(n, f.v) / (ns * k)];
        let unit = f.depth_unit;
        let tol = 0.5 * unit + SM_TOL;
        let reach = SUN_MARCH as f32 / (f.sun[0].abs() + f.sun[1].abs() + f.sun[2].abs()) - 2.0 - 2.0 / k;
        let (mut lit, mut dark) = (0, 0);
        for j in 0..4 {
            let q = [i0[0] as i32 + (j & 1), i0[1] as i32 + (j >> 1)];
            let tx = self.at(q);
            if tx.fade {
                continue;
            }
            let s = dp + (q[0] as f32 - t[0]) * grad[0] + (q[1] as f32 - t[1]) * grad[1];
            let c = tx.depth as f32 * unit;
            if tx.depth == MISS || c >= s - tol {
                lit += 1;
            } else if c < s - tol - SM_BAND && dp - c < reach {
                dark += 1;
            }
        }
        if lit == 4 {
            1
        } else if dark == 4 {
            0
        } else {
            -1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u32) -> i32 {
            (self.next() % u64::from(n)) as i32
        }
        fn real(&mut self) -> f32 {
            (self.next() >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    /// A sun asker: a point, the open cell it is in or on, and its face's normal (zero for a
    /// point in the air).
    struct Ask {
        p: V3,
        cell: I3,
        n: V3,
    }

    /// The texel centres (`s` a cell edge) of every face between a whole caster and an open
    /// cell, as the terrain shade asks them, and one point inside each open cell beside a
    /// caster, as a figure or the water asks.
    fn asks(world: &World, s: i32, rng: &mut Rng) -> Vec<Ask> {
        let mut out = Vec::new();
        for z in 0..world.d {
            for y in 0..world.top {
                for x in 0..world.w {
                    if world.opacity([x, y, z]) < 1.0 {
                        continue;
                    }
                    for (axis, dir) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
                        let mut open = [x, y, z];
                        open[axis] += dir;
                        if open[1] < 0 || world.off_z(open[2]) || world.opacity(open) >= 1.0 {
                            continue;
                        }
                        let mut n = [0.0; 3];
                        n[axis] = dir as f32;
                        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                        for i in 0..s {
                            for j in 0..s {
                                let mut p = [x as f32, y as f32, z as f32];
                                p[axis] += if dir > 0 { 1.0 } else { 0.0 };
                                p[a] += (i as f32 + 0.5) / s as f32;
                                p[b] += (j as f32 + 0.5) / s as f32;
                                out.push(Ask { p, cell: open, n });
                            }
                        }
                        if rng.below(4) == 0 {
                            let p: V3 = std::array::from_fn(|a| open[a] as f32 + 0.05 + 0.9 * rng.real());
                            out.push(Ask { p, cell: open, n: [0.0; 3] });
                        }
                    }
                }
            }
        }
        out
    }

    /// Stepped ground, pillars, floating slabs and scattered single cells (crowns), some part
    /// way in.
    fn random_world(rng: &mut Rng, w: i32, h: i32, d: i32, wrap_z: bool) -> World {
        let mut world = World::new(w, h, d, wrap_z);
        let mut height = vec![0i32; (w * d) as usize];
        let mut level = 2 + rng.below(3);
        for z in 0..d {
            for x in 0..w {
                if rng.below(3) == 0 {
                    level = (level + rng.below(3) - 1).clamp(1, h / 3);
                }
                let up = if z > 0 { height[((z - 1) * w + x) as usize] } else { level };
                let here = if rng.below(2) == 0 { level } else { up };
                height[(z * w + x) as usize] = here;
                for y in 0..here {
                    world.set([x, y, z], 1.0);
                }
            }
        }
        for _ in 0..(w * d / 24) {
            let (x, z) = (rng.below(w as u32), rng.below(d as u32));
            let base = height[(z * w + x) as usize];
            match rng.below(3) {
                0 => {
                    for y in base..(base + 2 + rng.below(6)).min(h) {
                        world.set([x, y, z], 1.0);
                    }
                }
                1 => {
                    let y = (base + 2 + rng.below(5)).min(h - 1);
                    for dx in 0..1 + rng.below(3) {
                        for dz in 0..1 + rng.below(3) {
                            world.set([x + dx, y, (z + dz).min(d - 1)], 1.0);
                        }
                    }
                }
                _ => {
                    for _ in 0..6 {
                        let c = [x + rng.below(4), (base + 1 + rng.below(6)).min(h - 1), (z + rng.below(4)).min(d - 1)];
                        world.set(c, if rng.below(8) == 0 { 0.5 } else { 1.0 });
                    }
                }
            }
        }
        world
    }

    fn random_sun(rng: &mut Rng) -> V3 {
        let up = (8.0 + 70.0 * rng.real()).to_radians();
        let round = (360.0 * rng.real()).to_radians();
        match rng.below(6) {
            0 => [0.0, 1.0, 0.0],
            1 => [up.cos(), up.sin(), 0.0],
            _ => [up.cos() * round.cos(), up.sin(), up.cos() * round.sin()],
        }
    }

    #[derive(Default, Debug)]
    struct Tally {
        asks: u32,
        answered: u32,
        wrong_dark: u32,
        wrong_lit: u32,
    }
    impl Tally {
        fn take(&mut self, said: i32, ray: f32) {
            self.asks += 1;
            if said >= 0 {
                self.answered += 1;
                if said as f32 != ray {
                    if said == 0 {
                        self.wrong_dark += 1;
                    } else {
                        self.wrong_lit += 1;
                    }
                }
            }
        }
    }

    /// The slit: a floor (its top at y = 1) and two floating cubes, A at (20, 3, 10) and B at
    /// (23, 5, 12), under a sun along (1, 1, 0.32). A shadow lands 1 in x and 0.32 in z away
    /// from the sun for each voxel of height. A's bottom face (2 above the floor) ends at
    /// z = 11 and lands at z = 11 - 2 * 0.32 = 10.36 over x = 18..19; B's top face (5 above)
    /// begins at z = 12 and lands at z = 12 - 5 * 0.32 = 10.40 over the same x = 18..19: a
    /// strip of light 0.04 voxels wide between the two shadows, a third of a map texel at 8
    /// texels a voxel. The floor's four texel centres at z = 10.375, x = 18.125..18.875 (4
    /// texels a voxel) lie in it; those at z = 10.125 are in A's shadow, at z = 10.625 in B's.
    pub(crate) fn slit() -> (World, V3) {
        let mut world = World::new(48, 12, 24, false);
        for z in 0..24 {
            for x in 0..48 {
                world.set([x, 0, z], 1.0);
            }
        }
        world.set([20, 3, 10], 1.0);
        world.set([23, 5, 12], 1.0);
        (world, unit([1.0, 1.0, 0.32]))
    }

    /// **The smallest world the four-texel reader is wrong on: a strip of light between two
    /// casters' shadows, narrower than a map texel.** The floor texels in the strip are lit
    /// (their own ray passes between the cubes), and the four map texels round each see a
    /// caster in front of the floor: two see A, two see B. Four agreeing texels are right when
    /// they see one cube (a cube's shadow is convex); they are not when they see two. The
    /// four-texel reader called such texels shadowed; this reader never does.
    #[test]
    fn a_strip_of_light_between_two_shadows_is_never_called_shadow() {
        let (world, sun) = slit();
        let (mut in_strip, mut old_dark, mut new_wrong) = (0, 0, 0);
        // The map's texels laid over the strip sixteen ways (a quarter texel apart each way):
        // where no texel centre falls in the strip, all four round a point of it see a cube.
        for lay in 0..16 {
          let mut frame = Frame::over(&world, sun, 8.0, [16.0, 8.0], [22.0, 13.0]);
          let (du, dv) = ((lay % 4) as f32 / 32.0, (lay / 4) as f32 / 32.0);
          frame.origin = std::array::from_fn(|a| frame.origin[a] - du * frame.u[a] - dv * frame.v[a]);
          let map = build(&world, frame, true);
          for i in 0..4 {
            let p = [18.125 + 0.25 * i as f32, 1.0, 10.375];
            let cell = [p[0] as i32, 1, 10];
            // Hand-worked: the strip is lit.
            assert_eq!(world.ray(p, cell, map.frame.sun), 1.0, "fixture: the strip's texel {i} is not lit");
            in_strip += 1;
            old_dark += u32::from(map.read_four(p, [0.0, 1.0, 0.0]) == 0);
            new_wrong += u32::from(map.read(&world, p, cell) == 0);
            // A texel either side, in A's and in B's shadow: dark by the ray, and never lit by
            // the map.
            for z in [10.125, 10.625] {
                let q = [p[0], 1.0, z];
                assert_eq!(world.ray(q, cell, map.frame.sun), 0.0, "fixture: beside the strip at z {z} is not shadowed");
                assert_ne!(map.read(&world, q, cell), 1, "the map calls a shadowed texel lit at {q:?}");
            }
          }
        }
        assert!(old_dark > 0, "fixture: the four-texel reader is right on all {in_strip} texels of the strip");
        assert_eq!(new_wrong, 0, "the reader calls {new_wrong} of the strip's {in_strip} lit texels shadowed");
        eprintln!("the strip's {in_strip} lit texels: the four-texel reader called {old_dark} shadowed, this reader {new_wrong}");
    }

    /// Random worlds asked whole: every face texel's centre and points in the air. Returns
    /// this reader's tally and the four-texel reader's on the faces. The walk that skips empty
    /// bricks is held against the walk of every cell on `compare` rounds in six.
    fn sweep(seed: u64, rounds: usize, sizes: [(i32, i32, i32); 3], pitches: [f32; 6], compare: usize) -> (Tally, Tally) {
        let mut rng = Rng(seed);
        let (mut total, mut old) = (Tally::default(), Tally::default());
        for round in 0..rounds {
            let (w, h, d) = sizes[round % 3];
            let mut world = random_world(&mut rng, w, h, d, round % 4 == 3);
            if round % 5 == 4 {
                world.top = h / 2;
            }
            let sun = random_sun(&mut rng);
            let pitch = pitches[round % 6];
            let frame = Frame::covering(&world, sun, pitch);
            let map = build(&world, frame, true);
            if round % 6 < compare {
                // A skip reaches a cell by one product where the cell walk adds its way there,
                // so a depth may round the other way, a caster the line clips by less than
                // `f32` tells may be passed by one walk and met by the other (the one that
                // passes it has it within reach), and a cell at the very edge of the reach may
                // fall either side: the near bits lie between the cell walk's at a reach 2 %
                // shorter and 2 % longer.
                let rw = reach(&frame);
                let (less, more) = (build_reach(&world, frame, false, rw.map(|r| 0.98 * r)), build_reach(&world, frame, false, rw.map(|r| 1.02 * r)));
                let unlike = |a: &Texel, less: &Texel, more: &Texel| {
                    if a.depth.abs_diff(less.depth) > 1 {
                        return !(if a.depth > less.depth { a.near } else { less.near });
                    }
                    a.fade != less.fade || (less.near && !a.near) || (a.near && !more.near)
                };
                let differ = map.texels.iter().zip(less.texels.iter().zip(&more.texels)).filter(|(a, (less, more))| unlike(a, less, more)).count();
                assert_eq!(differ, 0, "round {round}: the brick-skipping walk built {differ} texels unlike the cell walk");
            }
            for a in asks(&world, 4, &mut rng) {
                let ray = world.ray(a.p, a.cell, frame.sun);
                let said = map.read(&world, a.p, a.cell);
                total.take(said, ray);
                assert!(said < 0 || said as f32 == ray, "round {round} (sun {sun:?}, pitch {pitch}): the map says {said} at {:?} in {:?}, the ray {ray}", a.p, a.cell);
                if dot(a.n, a.n) > 0.0 {
                    old.take(map.read_four(a.p, a.n), ray);
                }
            }
        }
        (total, old)
    }

    /// **A sure answer equals the ray**: random stepped worlds with pillars, floating slabs,
    /// crowns and part-way cells; a random sun (some straight down or along an axis); one to
    /// eight map texels a voxel; rings and tori, one not a whole number of bricks wide; with
    /// and without a slicer's cut. And the walk that skips empty bricks builds the map the
    /// walk of every cell does. Small worlds, so that it stays a test.
    #[test]
    fn a_sure_answer_equals_the_ray_on_random_worlds() {
        let (total, _) = sweep(0x5eed_cafe_f00d, 12, [(20, 10, 12), (16, 12, 16), (24, 8, 8)], [1.0, 2.0, 4.0, 8.0, 4.0, 8.0], 2);
        assert!(total.asks > 20_000 && total.answered * 2 > total.asks, "the map answers under half the asks: {total:?}");
    }

    /// The same on larger worlds, more of them, to sixteen texels a voxel, with the four-texel
    /// reader's tally beside it (what it answered, and what it got wrong each way).
    #[test]
    #[ignore = "study: run by name"]
    fn study_a_sure_answer_equals_the_ray_on_larger_worlds() {
        let (total, old) = sweep(0x5eed_cafe_f00d, 36, [(40, 24, 24), (32, 16, 32), (48, 20, 16)], [1.0, 2.0, 4.0, 8.0, 16.0, 8.0], 4);
        eprintln!("this reader: {total:?}\nthe four-texel reader on the faces: {old:?}");
        assert_eq!((total.wrong_dark, total.wrong_lit), (0, 0));
    }
}
