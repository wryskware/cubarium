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
pub const SM_TOL: f32 = 0.0078125;
pub const SM_BAND: f32 = 0.03125;
const SM_GRAZE: f32 = 0.0523;
/// How far inside its cell (voxels, every axis) the dark answer's witness point must lie.
pub const SM_IN: f32 = 1.0 / 512.0;
/// Half a map texel, and a little for `f32`.
pub const SM_REACH: f32 = 0.505;
pub const SM_REACH_F32: f32 = 0.002;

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
    /// Which 4^3 and 16^3 bricks hold a cell that stops any sun (the brick images), made when
    /// first asked for and dropped by [`World::set`].
    masks: std::cell::OnceCell<[Vec<bool>; 2]>,
}

impl World {
    pub fn new(w: i32, h: i32, d: i32, wrap_z: bool) -> Self {
        Self { w, h, d, wrap_z, top: h, cells: vec![0.0; (w * h * d) as usize], masks: Default::default() }
    }
    fn index(&self, c: I3) -> usize {
        let z = if self.wrap_z { c[2].rem_euclid(self.d) } else { c[2] };
        ((z * self.h + c[1]) * self.w + c[0].rem_euclid(self.w)) as usize
    }
    pub fn set(&mut self, c: I3, opacity: f32) {
        let i = self.index(c);
        self.cells[i] = opacity;
        self.masks = Default::default();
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
    /// A brick's mask: whether any cell of the `b`^3 brick (4 or 16) holding `c` stops any
    /// sun, the cut not looked at (the brick images know nothing of it).
    fn brick(&self, c: I3, b: i32) -> bool {
        let masks = self.masks.get_or_init(|| {
            [4, 16].map(|b| {
                let n = [(self.w + b - 1) / b, (self.h + b - 1) / b, (self.d + b - 1) / b];
                let mut mask = vec![false; (n[0] * n[1] * n[2]) as usize];
                for z in 0..self.d {
                    for y in 0..self.h {
                        for x in 0..self.w {
                            if self.cells[((z * self.h + y) * self.w + x) as usize] > 0.0 {
                                mask[((z / b * n[1] + y / b) * n[0] + x / b) as usize] = true;
                            }
                        }
                    }
                }
                mask
            })
        });
        let n = [(self.w + b - 1) / b, (self.h + b - 1) / b];
        let z = if self.wrap_z { c[2].rem_euclid(self.d) } else { c[2] };
        masks[usize::from(b == 16)][((z / b * n[1] + c[1] / b) * n[0] + c[0].rem_euclid(self.w) / b) as usize]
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
    /// The frame `sun_map::Window::at` gives: `side` texels each way at `pitch` a voxel, round
    /// `focus`, snapped to an eighth of its span as the window is, under the shown top `top`.
    /// Its texel edges lie where the device's do: on whole voxels along U and V, so under a
    /// sun along an axis they lie on the cells' own faces.
    pub fn fit(sun: V3, focus: V3, pitch: f32, side: u32, top: i32) -> Self {
        let sun = unit(sun);
        let u = if sun[0] == 0.0 && sun[2] == 0.0 { [1., 0., 0.] } else { unit(cross(sun, [0., 1., 0.])) };
        let v = cross(sun, u);
        let span = side as f32 / pitch;
        let snap = span / 8.0;
        let lo = |axis: V3| (dot(focus, axis) / snap).round() * snap - 0.5 * span;
        let (a, b) = (lo(u), lo(v));
        let far = (top as f32 + 1.0 - b * v[1] - (span * v[1]).min(0.0)) / sun[1];
        let origin: V3 = std::array::from_fn(|i| a * u[i] + b * v[i] + far * sun[i]);
        let depth_unit = (top as f32 + 2.0 + span * v[1].abs()) / (sun[1] * 65534.0);
        Self { sun, u, v, origin, pitch, depth_unit, side: [side, side] }
    }
}

/// The rules that answer more, each one idea of SUN-MAP-SHARE, so that the share each wins
/// can be counted on the same worlds. [`Rules::NOW`] is what the shaders do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// The builder: a cell stands in a texel's square only where its own shadow (its
    /// projection along the sun) meets the square, not wherever its box of reach does.
    pub square: bool,
    /// The builder and the reader: a texel whose square holds casters in front of its
    /// landing plane, none of them level with or sunward of the landing cell along one other
    /// axis, says so (`Texel::pair`), and its reader calls lit a ray that starts level with or
    /// sunward of the landing cell along that axis too (an inner corner of the ground). The
    /// device then keeps two bits a texel ([`Texel::code`]) and no fade bit: a part-way cell
    /// on a line only stops its texel calling light, and a shadow's witness needs no clear line.
    pub corners: bool,
    /// The reader: an asker whose own cell is a whole caster is shadowed (the ray's first
    /// read).
    pub own: bool,
}
impl Rules {
    /// The reader and builder of 5fad0fe43 (SUN-MAP-EDGES).
    pub const FIRST: Rules = Rules { square: false, corners: false, own: false };
    pub const NOW: Rules = Rules { square: true, corners: true, own: true };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Texel {
    pub depth: u32,
    /// A cell part way in or out lies on the line before its first whole caster.
    pub fade: bool,
    /// A cell that stops any sun stands in the texel's square in front of the plane its line
    /// lands on (anywhere, for a line that lands on nothing).
    pub near: bool,
    /// Whether no such cell is level with or sunward of the landing cell along the first and
    /// along the second of the two axes other than the landing plane's (both true where
    /// `near` is clear).
    pub pair: [bool; 2],
}
impl Texel {
    /// The two bits the device keeps beside the depth: 0 the square is clear in front of the
    /// landing plane, 1 clear in front of it level with or sunward of the landing cell along
    /// the first other axis, 2 along the second, 3 nothing is known clear (or the line fades).
    pub fn code(self) -> u32 {
        if self.fade {
            3
        } else if !self.near {
            0
        } else if self.pair[0] {
            1
        } else if self.pair[1] {
            2
        } else {
            3
        }
    }
    /// The texel the device's depth and two bits stand for.
    pub fn of_code(depth: u32, code: u32) -> Self {
        Self { depth, fade: false, near: code != 0, pair: [code <= 1, code == 0 || code == 2] }
    }
}

/// How far round a texel's line its builder looks: `rw` (voxels, along each world axis) as
/// far as a line through the texel's own square can lie from the one through its centre (half
/// a texel along U and along V), so that the nearest texel's line is within it of any asker's;
/// and the square itself (`half` its side, voxels) on the map's own axes.
#[derive(Clone, Copy, Debug)]
pub struct Reach {
    pub rw: V3,
    u: V3,
    v: V3,
    half: f32,
    pub rules: Rules,
}
pub fn reach(frame: &Frame) -> Reach {
    reach_by(frame, Rules::NOW)
}
pub fn reach_by(frame: &Frame, rules: Rules) -> Reach {
    let rw = std::array::from_fn(|a| SM_REACH / frame.pitch * (frame.u[a].abs() + frame.v[a].abs()) + SM_REACH_F32);
    Reach { rw, u: frame.u, v: frame.v, half: SM_REACH / frame.pitch + SM_REACH_F32, rules }
}
impl Reach {
    /// The reach `k` times as long.
    pub fn scaled(mut self, k: f32) -> Self {
        self.rw = self.rw.map(|r| k * r);
        self.half *= k;
        self
    }
    /// `smInSquare`: whether cell `n`'s shadow along the sun meets the square round the line
    /// through `q`: along U and along V the cell's centre is within half the cell's extent
    /// and half the square's side of the line.
    fn holds(&self, n: I3, q: V3) -> bool {
        if !self.rules.square {
            return true;
        }
        let rel: V3 = std::array::from_fn(|a| n[a] as f32 + 0.5 - q[a]);
        let wide = |e: V3| 0.5 * (e[0].abs() + e[1].abs() + e[2].abs()) + self.half;
        dot(rel, self.u).abs() <= wide(self.u) && dot(rel, self.v).abs() <= wide(self.v)
    }
}

/// `smDrop`: the sets of axes (bit `s` of `seen`: the set `s`) with axis `a` taken out of each.
fn drop_axis(seen: u32, a: usize) -> u32 {
    let keep = [0x55, 0x33, 0x0f][a];
    (seen & keep) | ((seen >> (1 << a)) & keep)
}
/// The sets of axes that do not hold axis `a`.
const WITHOUT: [u32; 3] = [0x55, 0x33, 0x0f];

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
pub fn line(world: &World, o: V3, d: V3, depth_unit: f32, reach: &Reach, skip: bool) -> Texel {
    let rw = reach.rw;
    let rules = reach.rules;
    let moves: [bool; 3] = std::array::from_fn(|a| d[a].abs() > 1e-7);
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
    let mut never = rw.iter().any(|&r| r >= 1.0);
    let (mut depth, mut fade) = (MISS, false);
    // The cells within reach that stop any sun, as sets of axes: bit `s` of `seen` says one
    // was found that is ahead of `held` (further from the sun; off it, on an axis the line
    // keeps its place on) along just the axes of set `s`, and level with or sunward of it
    // along the others. `held` is the cell the line is in, and from its landing on the cell
    // it landed from: as the line steps along an axis, a cell that was ahead on it is level.
    let mut seen = 0u32;
    let mut held = c;
    let (mut hit_axis, mut t_stop) = (0, 0.0);
    let mut known = [i32::MIN; 3];
    while t < leave && c[1] >= -1 && (world.wrap_z || (c[2] >= -1 && c[2] <= world.d)) {
        let inside = c[1] >= 0 && c[1] < top && !world.off_z(c[2]);
        let looking = depth == MISS || t < t_stop;
        if skip && inside && depth == MISS {
            let brick = [c[0].rem_euclid(world.w) >> 2, c[1] >> 2, if world.wrap_z { c[2].rem_euclid(world.d) } else { c[2] } >> 2];
            if brick != known {
                let mut size = 0;
                if !world.brick(c, 16) && (never || walk.clear(c, 16, t)) {
                    size = 16;
                } else if !world.brick(c, 4) && (never || walk.clear(c, 4, t)) {
                    size = 4;
                }
                if size != 0 {
                    // rcSkip: to the cell past the brick, where the line leaves it.
                    let (lo, hi) = brick_box(world, c, size);
                    let tb: V3 = std::array::from_fn(|a| if d[a].abs() > 1e-7 { ((if st[a] > 0 { hi[a] } else { lo[a] }) as f32 - o[a]) * inv[a] } else { 1e30 });
                    axis = next_axis(tb);
                    t = tb[axis];
                    // Never behind `c`, and `c`'s along an axis the line does not move on.
                    let mut n: I3 = std::array::from_fn(|a| {
                        let f = ((o[a] + d[a] * t).floor() as i32).clamp(lo[a], hi[a] - 1);
                        if !moves[a] { c[a] } else if st[a] > 0 { f.max(c[a]) } else { f.min(c[a]) }
                    });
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
        if depth == MISS {
            // The sets follow the line to this cell, or at a landing to the one before it.
            let mut at = c;
            if op >= 1.0 {
                at[axis] -= st[axis];
            }
            for a in 0..3 {
                if at[a] != held[a] {
                    seen = drop_axis(seen, a);
                }
            }
            held = at;
            if op >= 1.0 {
                let units = (t / depth_unit).round();
                // A depth past the range would be read as another: never sure.
                if units > 65534.0 {
                    never = true;
                }
                depth = units.clamp(0.0, 65534.0) as u32;
                hit_axis = axis;
                t_stop = t + w[axis];
            } else if op > 0.0 {
                fade = true;
                // The device keeps no fade bit: the line's own part-way cell is one found
                // level with the line on every axis.
                if rules.corners {
                    never = true;
                }
            }
        }
        if looking && !never {
            // The cells within reach of the line while it is in `c`, but the one it came from
            // and the one it goes to (each looked at as the line's own).
            let behind: V3 = std::array::from_fn(|a| b[a] - inv[a].abs());
            let s = sides(o, d, st, c, [c[0] + 1, c[1] + 1, c[2] + 1], b, behind, rw, w);
            let q: V3 = std::array::from_fn(|a| o[a] + t * d[a]);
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
                if world.opacity(n) > 0.0 && reach.holds(n, q) {
                    let mut ahead = 0;
                    for a in 0..3 {
                        if if moves[a] { (n[a] - held[a]) * st[a] > 0 } else { n[a] != held[a] } {
                            ahead |= 1 << a;
                        }
                    }
                    seen |= 1 << ahead;
                    // One level with the line on every axis: nothing is clear.
                    if rules.corners && ahead == 0 {
                        never = true;
                    }
                }
            }
        }
        // Past the first whole caster nothing more is asked of the line once it has gone its
        // reach beyond the plane it landed on.
        if depth != MISS && next >= t_stop {
            break;
        }
        c[exit] += st[exit];
        // Each cell's bounds afresh from its own planes: a bound stepped by adding the same
        // number drifts the same way every step (up to half a unit in the last place of a `t`
        // that starts thousands of voxels up the sun), and with it the line the walk follows.
        b = bounds(o, d, inv, st, c);
        t = next;
        axis = exit;
    }
    let mut out = Texel { depth, fade, near: true, pair: [false; 2] };
    if never {
        return out;
    }
    if depth == MISS {
        out.near = seen != 0;
    } else {
        // In front of the landing plane: not ahead of the cell landed from along its axis.
        let front = seen & WITHOUT[hit_axis];
        let other = [[1, 2], [0, 2], [0, 1]][hit_axis];
        out.near = front != 0;
        out.pair = [front & WITHOUT[other[0]] == 0, front & WITHOUT[other[1]] == 0];
    }
    if !out.near {
        out.pair = [true; 2];
    }
    out
}

pub struct Map {
    pub frame: Frame,
    pub texels: Vec<Texel>,
    /// The rules its texels were built by, and are read by.
    pub rules: Rules,
}

pub fn build(world: &World, frame: Frame, skip: bool) -> Map {
    build_reach(world, frame, skip, reach(&frame))
}

pub fn build_reach(world: &World, frame: Frame, skip: bool, reach: Reach) -> Map {
    let d = frame.sun.map(|x| -x);
    let mut texels = Vec::with_capacity((frame.side[0] * frame.side[1]) as usize);
    for y in 0..frame.side[1] {
        for x in 0..frame.side[0] {
            texels.push(line(world, frame.start([x, y]), d, frame.depth_unit, &reach, skip));
        }
    }
    Map { frame, texels, rules: reach.rules }
}

impl Frame {
    /// How many lattice planes the point texel `q`'s line reaches at `depth` lies on, as the
    /// reader tells it (within the depth's rounding and its `f32` allowance). On two or
    /// three (a cell's edge or corner) two walks of the line may enter the caster through
    /// either face, and their codes then speak of different landing planes; the reader asks
    /// a ray to be in front of them all.
    pub fn lands_on(&self, q: [u32; 2], depth: u32) -> usize {
        let o = self.start(q);
        let back = depth as f32 * self.depth_unit;
        (0..3)
            .filter(|&a| {
                let h = o[a] - back * self.sun[a];
                (h - h.round()).abs() <= (0.5 * self.depth_unit + SM_TOL) * self.sun[a].abs() + 0.002
            })
            .count()
    }
    /// Where texel `q`'s line starts on the sun-side plane (`sunMapBuild`'s `origin`).
    pub fn start(&self, q: [u32; 2]) -> V3 {
        let (a, b) = ((q[0] as f32 + 0.5) / self.pitch, (q[1] as f32 + 0.5) / self.pitch);
        std::array::from_fn(|i| self.origin[i] + a * self.u[i] + b * self.v[i])
    }
}

/// A map whose texels are built as they are asked for and kept: a window of the device's
/// size (4096 texels a side) over a small world, read at a few thousand points.
pub struct Lazy<'a> {
    pub world: &'a World,
    pub frame: Frame,
    pub skip: bool,
    pub rules: Rules,
    kept: std::cell::RefCell<std::collections::HashMap<[i32; 2], Texel>>,
}

impl<'a> Lazy<'a> {
    pub fn new(world: &'a World, frame: Frame, skip: bool, rules: Rules) -> Self {
        Self { world, frame, skip, rules, kept: Default::default() }
    }
    pub fn at(&self, q: [i32; 2]) -> Texel {
        *self.kept.borrow_mut().entry(q).or_insert_with(|| {
            let f = &self.frame;
            line(self.world, f.start([q[0] as u32, q[1] as u32]), f.sun.map(|x| -x), f.depth_unit, &reach_by(f, self.rules), self.skip)
        })
    }
    pub fn read(&self, p: V3, cell: I3) -> Read {
        read_at(&self.frame, &|q| self.at(q), self.world, p, cell, self.rules)
    }
    pub fn built(&self) -> usize {
        self.kept.borrow().len()
    }
}

/// What the reader said (1 lit, 0 shadowed, -1 unsure) and, for the counts, why it did not
/// say lit (`lit`, one of the `L_*`) and why it did not say shadowed (`dark`, the `D_*` of
/// the depths it tried, added).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read {
    pub said: i32,
    pub lit: u8,
    pub dark: u8,
}
/// The point is outside the window or not in its cell, or its cell is off the world.
pub const L_OUT: u8 = 1;
/// The nearest texel's line crosses a part-way cell.
pub const L_FADE: u8 = 2;
/// The nearest texel's near bit: a cell that stops any sun stands in its square in front of
/// the plane its line lands on.
pub const L_NEAR: u8 = 3;
/// The ray is not in front of the nearest texel's landing plane within its first three cells.
pub const L_BEHIND: u8 = 4;
/// The nearest texel's depth lies on no lattice plane.
pub const L_PLANE: u8 = 5;
/// One of the four texels' lines crosses a part-way cell.
pub const D_FADE: u8 = 1;
/// A depth tried put the witness past the ray's reach.
pub const D_REACH: u8 = 2;
/// A depth tried put the witness at or behind the asker.
pub const D_CLOSE: u8 = 4;
/// A witness lay within `SM_IN` of its cell's faces.
pub const D_EDGE: u8 = 8;
/// A witness's cell was read and is open.
pub const D_OPEN: u8 = 16;
/// A witness's cell was read and is part way in or out.
pub const D_PART: u8 = 32;

impl Map {
    fn at(&self, q: [i32; 2]) -> Texel {
        self.texels[(q[1] as u32 * self.frame.side[0] + q[0] as u32) as usize]
    }

    /// `rcSunMap`: 1 lit, 0 shadowed, -1 unsure, for point `p` in or on open cell `cell`.
    pub fn read(&self, world: &World, p: V3, cell: I3) -> i32 {
        self.read_why(world, p, cell).said
    }
    pub fn read_why(&self, world: &World, p: V3, cell: I3) -> Read {
        read_at(&self.frame, &|q| self.at(q), world, p, cell, self.rules)
    }
}

/// `rcSunMap` on frame `f` whose texel `q` is `at(q)`.
pub fn read_at(f: &Frame, at: &dyn Fn([i32; 2]) -> Texel, world: &World, p: V3, cell: I3, rules: Rules) -> Read {
    let rel: V3 = std::array::from_fn(|i| p[i] - f.origin[i]);
    let t = [dot(rel, f.u) * f.pitch - 0.5, dot(rel, f.v) * f.pitch - 0.5];
    let i0 = [t[0].floor(), t[1].floor()];
    let in_cell = (0..3).all(|a| (p[a] - (cell[a] as f32 + 0.5)).abs() <= 0.5 + 1e-3);
    // SUN-MAP-FIX2: an ask from a cell off the world (under it, or past a strip's end) is the
    // ray's: its march stops at once there (dark under the world, lit past an end), which no
    // texel speaks of, while the map's witness would read the world's cell beside it.
    let on_world = cell[1] >= 0 && !world.off_z(cell[2]);
    if !(in_cell && on_world && i0[0] >= 0.0 && i0[1] >= 0.0 && i0[0] + 1.0 < f.side[0] as f32 && i0[1] + 1.0 < f.side[1] as f32) {
        return Read { said: -1, lit: L_OUT, dark: 0 };
    }
    let fr = [t[0] - i0[0], t[1] - i0[1]];
    let dp = -dot(rel, f.sun);
    let unit = f.depth_unit;
    let i0 = [i0[0] as i32, i0[1] as i32];
    let near = [i0[0] + i32::from(fr[0] >= 0.5), i0[1] + i32::from(fr[1] >= 0.5)];
    // Lit: the nearest texel's line, and all within reach of it, clear in front of the
    // plane it lands on (or, by its code, in front of it level with or sunward of the
    // landing cell along one other axis), and the ray in that clear space from its own cell
    // on, or from the next or the one after with the cells before it open.
    let tx = at(near);
    let code = if rules.corners { tx.code() } else if tx.fade || tx.near { 3 } else { 0 };
    let mut lit = if tx.fade { L_FADE } else { L_NEAR };
    if code != 3 {
        if tx.depth == MISS {
            return Read { said: 1, lit: 0, dark: 0 };
        }
        let (du, dv) = ((near[0] as f32 - t[0]) / f.pitch, (near[1] as f32 - t[1]) / f.pitch);
        let back = dp - tx.depth as f32 * unit;
        let h: V3 = std::array::from_fn(|a| p[a] + du * f.u[a] + dv * f.v[a] + back * f.sun[a]);
        let m = h.map(f32::round);
        let on: [bool; 3] = std::array::from_fn(|a| (h[a] - m[a]).abs() <= (0.5 * unit + SM_TOL) * f.sun[a].abs() + 0.002);
        let front = |c: I3| (0..3).all(|a| !on[a] || if f.sun[a] > 0.0 { c[a] >= m[a] as i32 } else { c[a] < m[a] as i32 });
        let ons = on.iter().filter(|&&x| x).count();
        // The other axis the code names, and the landing cell's place on it: known where the
        // depth lies on one lattice plane alone (the landing plane's axis is then that one).
        let mut usable = ons > 0;
        let mut level = (0, 0, 0.0);
        if code != 0 {
            let hit = on.iter().position(|&x| x).unwrap_or(0);
            let axis = [[1, 2], [0, 2], [0, 1]][hit][code as usize - 1];
            usable = ons == 1 && f.sun[hit].abs() > 1e-7;
            level = (axis, h[axis].floor() as i32, f.sun[axis]);
        }
        let beside = |c: I3| {
            let (a, g, s) = level;
            code == 0 || if s.abs() > 1e-7 { if s > 0.0 { c[a] >= g } else { c[a] <= g } } else { c[a] == g }
        };
        lit = if code != 0 { L_NEAR } else { L_PLANE };
        if usable {
            lit = if code != 0 { L_NEAR } else { L_BEHIND };
            let st = sign(f.sun);
            let r = rcp(f.sun);
            let mut c = cell;
            let mut t_max = bounds(p, f.sun, r, st, cell);
            for i in 0..3 {
                if front(c) && beside(c) {
                    return Read { said: 1, lit: 0, dark: 0 };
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
    // Dark: the asker's own cell a whole caster (the ray's first read), or
    if rules.own && world.opacity(cell) >= 1.0 {
        return Read { said: 0, lit, dark: 0 };
    }
    // Dark: a whole caster on the asker's own line, where the map says one is.
    // a whole caster on the asker's own line, where the map says one is.
    let quad = [at(i0), at([i0[0] + 1, i0[1]]), at([i0[0], i0[1] + 1]), at([i0[0] + 1, i0[1] + 1])];
    if !rules.corners && quad.iter().any(|q| q.fade) {
        return Read { said: -1, lit, dark: D_FADE };
    }
    let reach = SUN_MARCH as f32 / (f.sun[0].abs() + f.sun[1].abs() + f.sun[2].abs()) - 2.0;
    let depth = |q: &Texel| if q.depth == MISS { -1.0 } else { q.depth as f32 * unit };
    let raws = quad.each_ref().map(depth);
    let mut tried: Vec<I3> = Vec::new();
    let mut dark = 0;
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
            dark |= if tau > SM_IN { D_REACH } else { D_CLOSE };
            continue;
        }
        let at: V3 = std::array::from_fn(|a| p[a] + tau * f.sun[a]);
        let c: I3 = at.map(|x| x.floor() as i32);
        if !(0..3).all(|a| (at[a] - c[a] as f32).min(c[a] as f32 + 1.0 - at[a]) >= SM_IN) {
            dark |= D_EDGE;
            continue;
        }
        if tried.contains(&c) {
            continue;
        }
        tried.push(c);
        let op = world.opacity(c);
        if op >= 1.0 {
            return Read { said: 0, lit, dark: 0 };
        }
        dark |= if op > 0.0 { D_PART } else { D_OPEN };
    }
    Read { said: -1, lit, dark }
}

impl Map {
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
pub(crate) mod tests {
    use super::*;

    pub(crate) struct Rng(pub u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        pub(crate) fn below(&mut self, n: u32) -> i32 {
            (self.next() % u64::from(n)) as i32
        }
        pub(crate) fn real(&mut self) -> f32 {
            (self.next() >> 40) as f32 / (1u64 << 24) as f32
        }
        fn one_in(&mut self, n: u32) -> bool {
            self.below(n) == 0
        }
    }

    /// A sun asker: a point, the cell it is in or on (the cell `rcSun`'s ray leaves from),
    /// and what asks: a terrain face turned to the sun (`rcLit`'s asks: the share that
    /// counts), any other face, or a point in the air (a figure, the water, a fine model).
    pub(crate) struct Ask {
        pub p: V3,
        pub cell: I3,
        pub n: V3,
        pub class: usize,
    }
    pub(crate) const FACING: usize = 0;
    pub(crate) const AWAY: usize = 1;
    pub(crate) const AIR: usize = 2;
    /// A face of a cell that stops sun whose own cell (the one the ray leaves from) stops
    /// sun too: a plant's face inside its crown.
    pub(crate) const INSIDE: usize = 3;
    pub(crate) const CLASSES: [&str; 4] = ["faces turned to the sun", "faces turned away", "points in the air", "faces inside a caster"];

    /// Every ask of `world` under `sun`: the texel centres (`s` a cell edge) of every face of
    /// a cell that stops any sun (the cell across the face open, or one face in eight where
    /// it stops sun too), and in the open cells beside them points in the air: anywhere, and
    /// on the cell's own faces, edges and corners.
    pub(crate) fn asks(world: &World, s: i32, sun: V3, rng: &mut Rng) -> Vec<Ask> {
        let mut out = Vec::new();
        for z in 0..world.d {
            for y in 0..world.top {
                for x in 0..world.w {
                    let own = world.opacity([x, y, z]);
                    if own <= 0.0 {
                        continue;
                    }
                    for (axis, dir) in [(0, 1), (0, -1), (1, 1), (1, -1), (2, 1), (2, -1)] {
                        // A face asked from the cell across it, under the world or past a
                        // strip's end too (SUN-MAP-FIX2: the map leaves those to the ray).
                        let mut open = [x, y, z];
                        open[axis] += dir;
                        let across = world.opacity(open);
                        if across >= 1.0 && own >= 1.0 {
                            continue;
                        }
                        if across > 0.0 && !rng.one_in(4) {
                            continue;
                        }
                        let mut n = [0.0; 3];
                        n[axis] = dir as f32;
                        let class = if across > 0.0 { INSIDE } else if dot(n, sun) > 0.0 { FACING } else { AWAY };
                        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                        for i in 0..s {
                            for j in 0..s {
                                let mut p = [x as f32, y as f32, z as f32];
                                p[axis] += if dir > 0 { 1.0 } else { 0.0 };
                                p[a] += (i as f32 + 0.5) / s as f32;
                                p[b] += (j as f32 + 0.5) / s as f32;
                                out.push(Ask { p, cell: open, n, class });
                            }
                        }
                        if across > 0.0 {
                            continue;
                        }
                        if rng.one_in(4) {
                            let p: V3 = std::array::from_fn(|a| open[a] as f32 + 0.05 + 0.9 * rng.real());
                            out.push(Ask { p, cell: open, n: [0.0; 3], class: AIR });
                        }
                        if rng.one_in(8) {
                            // On the cell's own lattice: each coordinate at its low face, its
                            // middle or its high face.
                            let p: V3 = std::array::from_fn(|a| open[a] as f32 + 0.5 * rng.below(3) as f32);
                            out.push(Ask { p, cell: open, n: [0.0; 3], class: AIR });
                        }
                    }
                }
            }
        }
        out
    }

    fn floor(world: &mut World, height: i32) {
        for z in 0..world.d {
            for x in 0..world.w {
                for y in 0..height {
                    world.set([x, y, z], 1.0);
                }
            }
        }
    }
    fn put(world: &mut World, c: I3, opacity: f32) {
        if c[1] >= 0 && c[1] < world.h && (world.wrap_z || (c[2] >= 0 && c[2] < world.d)) {
            world.set(c, opacity);
        }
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

    pub(crate) const KINDS: [&str; 9] = ["stepped ground, pillars, slabs, crowns", "thin walls with gaps and overhangs", "stairs", "rows of pillars", "a lattice of single cells", "canopies with part-way cells", "a roof with one-cell holes", "terraces a cell high", "one cube on a floor"];

    /// World `kind` of [`KINDS`]: the shapes a reader of four texels, or of one, could get
    /// wrong (light and shadow narrower than a texel, corners, casters a cell thick, cells
    /// part way in).
    pub(crate) fn world_of(kind: usize, rng: &mut Rng, w: i32, h: i32, d: i32, wrap_z: bool) -> World {
        let mut world = World::new(w, h, d, wrap_z);
        let base = 1 + rng.below(2);
        match kind {
            0 => return random_world(rng, w, h, d, wrap_z),
            1 => {
                // Walls a cell thick along x and along z, a cell in six missing (one-cell
                // gaps and windows), some with a slab out from the top (an overhang).
                floor(&mut world, base);
                for _ in 0..2 + rng.below(3) {
                    let along_x = rng.one_in(2);
                    let at = rng.below(if along_x { d } else { w } as u32);
                    let top = base + 2 + rng.below((h - base - 2).max(1) as u32);
                    let over = rng.below(3);
                    for i in 0..if along_x { w } else { d } {
                        for y in base..top.min(h) {
                            if !rng.one_in(6) {
                                put(&mut world, if along_x { [i, y, at] } else { [at, y, i] }, 1.0);
                            }
                        }
                        for k in 1..=over {
                            put(&mut world, if along_x { [i, top - 1, at + k] } else { [at + k, top - 1, i] }, 1.0);
                        }
                    }
                }
            }
            2 => {
                // Stairs up along x, along z or along both, a run of one to three cells a step.
                let (run, way) = (1 + rng.below(3), rng.below(4));
                for z in 0..d {
                    for x in 0..w {
                        let along = match way {
                            0 => x,
                            1 => z,
                            2 => x + z,
                            _ => (w - 1 - x).min(x) + z,
                        };
                        let top = (base + along / run % (h - base - 1).max(1)).min(h - 1);
                        for y in 0..top {
                            world.set([x, y, z], 1.0);
                        }
                    }
                }
            }
            3 => {
                // Pillars a cell wide in rows two to four cells apart (in line with a sun
                // along an axis), or scattered; some carry a slab.
                floor(&mut world, base);
                let (gap, scattered) = (2 + rng.below(3), rng.one_in(3));
                for z in 0..d {
                    for x in 0..w {
                        let here = if scattered { rng.one_in(9) } else { x % gap == 0 && z % gap == 0 && !rng.one_in(5) };
                        if !here {
                            continue;
                        }
                        let top = base + 1 + rng.below((h - base - 1).max(1) as u32);
                        for y in base..top.min(h) {
                            world.set([x, y, z], 1.0);
                        }
                        if rng.one_in(4) {
                            for (dx, dz) in [(1, 0), (0, 1), (1, 1), (-1, 0)] {
                                put(&mut world, [x + dx, top - 1, z + dz], 1.0);
                            }
                        }
                    }
                }
            }
            4 => {
                // Single cells on every other place, in blocks: the most edges a volume holds.
                floor(&mut world, base);
                for _ in 0..3 {
                    let (x0, y0, z0) = (rng.below(w as u32), base + rng.below(3), rng.below(d as u32));
                    let phase = rng.below(2);
                    for z in z0..(z0 + 5).min(d) {
                        for y in y0..(y0 + 4).min(h) {
                            for x in x0..x0 + 6 {
                                if (x + y + z) % 2 == phase {
                                    world.set([x, y, z], if rng.one_in(12) { 0.25 + 0.5 * rng.real() } else { 1.0 });
                                }
                            }
                        }
                    }
                }
            }
            5 => {
                // Trunks under balls of cells, half of them whole, a tenth part way in.
                floor(&mut world, base);
                for _ in 0..1 + w * d / 60 {
                    let (x, z) = (rng.below(w as u32), rng.below(d as u32));
                    let top = (base + 2 + rng.below(4)).min(h - 1);
                    for y in base..top {
                        world.set([x, y, z], 1.0);
                    }
                    let r = 1 + rng.below(3);
                    for dz in -r..=r {
                        for dy in -r..=r {
                            for dx in -r..=r {
                                if dx * dx + dy * dy + dz * dz > r * r + 1 {
                                    continue;
                                }
                                let roll = rng.below(10);
                                if roll < 6 {
                                    put(&mut world, [x + dx, top + dy, z + dz], if roll == 0 { 0.2 + 0.7 * rng.real() } else { 1.0 });
                                }
                            }
                        }
                    }
                }
            }
            6 => {
                // A roof one or two cells thick over the floor, with holes a cell wide: shafts
                // of light a cell across, and a cell-wide slot.
                floor(&mut world, base);
                let (at, thick) = ((base + 3 + rng.below(3)).min(h - 2), 1 + rng.below(2));
                let slot = rng.below(d as u32);
                for z in 0..d {
                    for x in 0..w {
                        if rng.one_in(7) || z == slot {
                            continue;
                        }
                        for y in at..(at + thick).min(h) {
                            world.set([x, y, z], 1.0);
                        }
                    }
                }
            }
            7 => {
                // Terraces: ground that steps a cell up or down every few cells, both ways (the
                // inner corners of a hillside).
                let mut level = base + 2;
                let across: Vec<i32> = (0..d).map(|_| rng.below(3) - 1).collect();
                for x in 0..w {
                    if rng.one_in(3) {
                        level = (level + rng.below(3) - 1).clamp(1, h - 3);
                    }
                    let mut here = level;
                    for z in 0..d {
                        if z % 3 == 0 {
                            here = (here + across[z as usize]).clamp(1, h - 2);
                        }
                        for y in 0..here {
                            world.set([x, y, z], 1.0);
                        }
                    }
                }
            }
            _ => {
                floor(&mut world, base);
                put(&mut world, [rng.below(w as u32), base + 1 + rng.below(3), rng.below(d as u32)], 1.0);
            }
        }
        world
    }

    /// A sun from 2 to 88 degrees up: any way round, along an axis, a hair off an axis, along
    /// a diagonal of the cells (rays through the cells' own edges), and straight down.
    pub(crate) fn sun_of(rng: &mut Rng) -> V3 {
        let ups = [2.0, 3.0, 5.0, 8.0, 12.0, 13.5, 20.0, 30.0, 38.4, 42.4, 45.0, 55.0, 70.0, 80.0, 88.0];
        let up: f32 = if rng.one_in(2) { ups[rng.below(15) as usize] } else { 2.0 + 86.0 * rng.real() };
        let quarter = 90.0 * rng.below(4) as f32;
        let round: f32 = match rng.below(8) {
            0 => quarter,
            1 => quarter + [0.01, -0.01, 0.5, -0.5][rng.below(4) as usize],
            2 => quarter + 45.0,
            3 => quarter + [26.565_05, 63.434_95][rng.below(2) as usize],
            _ => 360.0 * rng.real(),
        };
        let (up, round) = (up.to_radians(), round.to_radians());
        match rng.below(24) {
            0 => [0.0, 1.0, 0.0],
            1 => [1.0, 1.0, 0.0],
            2 => [-1.0, 1.0, 1.0],
            3 => [1.0, 2.0, -1.0],
            4 => [0.0, 1.0, -2.0],
            _ => [up.cos() * round.cos(), up.sin(), up.cos() * round.sin()],
        }
    }

    pub(crate) const WHY: [&str; 13] = [
        "lit: the nearest texel's near bit is set",
        "lit: the ray is behind the plane the nearest texel lands on",
        "lit: the nearest texel's line crosses a part-way cell",
        "lit: the nearest texel's depth is on no lattice plane",
        "dark: one of the four texels' lines crosses a part-way cell",
        "dark: the caster the map sees is past the ray's reach",
        "dark: the cell the map points at is open (the ray's caster is another)",
        "dark: the cell the map points at is part way in",
        "dark: the witness is within 1/512 of its cell's faces",
        "dark: the caster is nearer than the witness's band",
        "dark: none of the four texels has a depth",
        "part light (a part-way cell on the ray: never the map's to answer)",
        "outside the window, or the point is not in its cell",
    ];

    /// Why the reader was unsure of an ask the ray gives `ray`.
    pub(crate) fn why(r: Read, ray: f32) -> usize {
        if r.lit == L_OUT {
            12
        } else if ray >= 1.0 {
            match r.lit {
                L_NEAR => 0,
                L_BEHIND => 1,
                L_FADE => 2,
                _ => 3,
            }
        } else if ray > 0.0 {
            11
        } else if r.dark & D_FADE != 0 {
            4
        } else if r.dark & D_PART != 0 {
            7
        } else if r.dark & D_OPEN != 0 {
            6
        } else if r.dark & D_REACH != 0 {
            5
        } else if r.dark & D_EDGE != 0 {
            8
        } else if r.dark & D_CLOSE != 0 {
            9
        } else {
            10
        }
    }

    #[derive(Default, Debug, Clone)]
    pub(crate) struct Tally {
        pub asks: u64,
        pub answered: u64,
        pub wrong_dark: u64,
        pub wrong_lit: u64,
        pub why: [u64; 13],
        pub wrong: Vec<String>,
    }
    impl Tally {
        pub(crate) fn take(&mut self, r: Read, ray: f32, what: &dyn Fn() -> String) {
            self.asks += 1;
            if r.said >= 0 {
                self.answered += 1;
                if r.said as f32 != ray {
                    if r.said == 0 {
                        self.wrong_dark += 1;
                    } else {
                        self.wrong_lit += 1;
                    }
                    if self.wrong.len() < 6 {
                        self.wrong.push(what());
                    }
                }
            } else {
                self.why[why(r, ray)] += 1;
            }
        }
        pub(crate) fn add(&mut self, o: &Tally) {
            self.asks += o.asks;
            self.answered += o.answered;
            self.wrong_dark += o.wrong_dark;
            self.wrong_lit += o.wrong_lit;
            for i in 0..13 {
                self.why[i] += o.why[i];
            }
            for w in &o.wrong {
                if self.wrong.len() < 6 {
                    self.wrong.push(w.clone());
                }
            }
        }
        pub(crate) fn wrongs(&self) -> u64 {
            self.wrong_dark + self.wrong_lit
        }
        pub(crate) fn line(&self) -> String {
            let share = |n: u64| 100.0 * n as f64 / self.asks.max(1) as f64;
            let mut s = format!("{} asks, {} answered ({:.1} %), wrong {} dark and {} lit", self.asks, self.answered, share(self.answered), self.wrong_dark, self.wrong_lit);
            for (i, n) in self.why.iter().enumerate() {
                if *n > 0 {
                    s.push_str(&format!("\n      {:5.1} % {}", share(*n), WHY[i]));
                }
            }
            s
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

    /// Whether texel `a` is unlike the texel a walk of every cell builds: a depth within one
    /// unit of it (or the deeper of the two marked near: a caster the line clips by less than
    /// `f32` tells), the same fade bit, and, where the line lands on one lattice plane alone
    /// (`planes`, [`Frame::lands_on`]), no more called clear than at a reach 2 % shorter
    /// (`less`) and no less than at one 2 % longer (`more`).
    pub(crate) fn unlike(a: &Texel, less: &Texel, more: &Texel, planes: usize) -> bool {
        if a.depth.abs_diff(less.depth) > 1 {
            return !(if a.depth > less.depth { a.near } else { less.near });
        }
        let clear = |t: &Texel| [!t.near, t.pair[0], t.pair[1]];
        let (a_clear, less_clear, more_clear) = (clear(a), clear(less), clear(more));
        a.fade != less.fade || (planes == 1 && (0..3).any(|i| (a_clear[i] && !less_clear[i]) || (more_clear[i] && !a_clear[i])))
    }

    /// The texels of `map` unlike the cell walk's at 0.98 and 1.02 of its reach ([`unlike`]).
    fn unlike_the_cell_walk<'a>(world: &World, map: &'a Map) -> Vec<(usize, &'a Texel, Texel, Texel)> {
        let (frame, rw) = (map.frame, reach_by(&map.frame, map.rules));
        let (less, more) = (build_reach(world, frame, false, rw.scaled(0.98)), build_reach(world, frame, false, rw.scaled(1.02)));
        (0..map.texels.len())
            .filter(|&i| {
                let q = [i as u32 % frame.side[0], i as u32 / frame.side[0]];
                unlike(&map.texels[i], &less.texels[i], &more.texels[i], frame.lands_on(q, less.texels[i].depth))
            })
            .map(|i| (i, &map.texels[i], less.texels[i], more.texels[i]))
            .collect()
    }

    /// Whether the device's texel `dev` (its depth and its code: [`Texel::of_code`]) is unlike
    /// the model's: a depth within one unit (or the deeper of the two not clear in front of
    /// its plane) and, where the line lands on one lattice plane alone (`planes`,
    /// [`Frame::lands_on`]), no more called clear than the model does at a reach 2 % shorter
    /// (`less`), and, where the model at a reach 2 % longer (`more`) calls anything clear,
    /// something called clear too (all in front of the plane where the model does).
    pub(crate) fn unlike_coded(dev: &Texel, less: &Texel, more: &Texel, planes: usize) -> bool {
        if dev.depth.abs_diff(less.depth) > 1 {
            return !(if dev.depth > less.depth { dev.near } else { less.near });
        }
        let clear = |t: &Texel| [!t.near && !t.fade, t.pair[0] && !t.fade, t.pair[1] && !t.fade];
        let (ours, theirs) = (clear(dev), clear(less));
        planes == 1 && ((0..3).any(|i| ours[i] && !theirs[i]) || (more.code() == 0 && dev.code() != 0) || (more.code() != 3 && dev.code() == 3))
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
            let up = (8.0 + 70.0 * rng.real()).to_radians();
            let about = (360.0 * rng.real()).to_radians();
            let sun = match rng.below(6) {
                0 => [0.0, 1.0, 0.0],
                1 => [up.cos(), up.sin(), 0.0],
                _ => [up.cos() * about.cos(), up.sin(), up.cos() * about.sin()],
            };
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
                let differ = unlike_the_cell_walk(&world, &map);
                assert!(differ.is_empty(), "round {round}: the brick-skipping walk built {} texels unlike the cell walk, the first {:?}", differ.len(), &differ[..differ.len().min(3)]);
            }
            for a in asks(&world, 4, frame.sun, &mut rng) {
                let ray = world.ray(a.p, a.cell, frame.sun);
                let said = map.read_why(&world, a.p, a.cell);
                total.take(said, ray, &|| String::new());
                assert!(said.said < 0 || said.said as f32 == ray, "round {round} (sun {sun:?}, pitch {pitch}): the map says {} at {:?} in {:?}, the ray {ray}", said.said, a.p, a.cell);
                if a.class == FACING || a.class == AWAY {
                    let four = map.read_four(a.p, a.n);
                    old.take(Read { said: four, lit: 0, dark: 0 }, ray, &|| String::new());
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
        assert!(total.asks > 20_000 && total.answered * 2 > total.asks, "the map answers under half the asks: {}", total.line());
    }

    /// The same on larger worlds, more of them, to sixteen texels a voxel, with the four-texel
    /// reader's tally beside it (what it answered, and what it got wrong each way).
    #[test]
    #[ignore = "study: run by name"]
    fn study_a_sure_answer_equals_the_ray_on_larger_worlds() {
        let (total, old) = sweep(0x5eed_cafe_f00d, 36, [(40, 24, 24), (32, 16, 32), (48, 20, 16)], [1.0, 2.0, 4.0, 8.0, 16.0, 8.0], 4);
        eprintln!("this reader: {}\nthe four-texel reader on the faces: {}", total.line(), old.line());
        assert_eq!((total.wrong_dark, total.wrong_lit), (0, 0));
    }

    pub(crate) const FRAMES: [&str; 6] = ["texel edges off the cells' faces", "the window's own fit", "the window's fit, another lap", "a window over part of the world", "a window far up the sun (f32)", "a coarse depth unit"];

    /// One round's world, sun, frame and asks, drawn from `rng`: world `kind` of [`KINDS`]
    /// (`w` x `h` x `d`), frame `frames` of [`FRAMES`].
    pub(crate) struct Round {
        pub world: World,
        pub frame: Frame,
        pub asks: Vec<Ask>,
        pub what: String,
    }
    pub(crate) fn round_of(rng: &mut Rng, kind: usize, frames: usize, (w, h, d): (i32, i32, i32), sun: Option<V3>) -> Round {
        let wrap_z = rng.one_in(3);
        let mut world = world_of(kind, rng, w, h, d, wrap_z);
        if rng.one_in(5) {
            world.top = h / 2 + rng.below((h / 2) as u32);
        }
        let sun = unit(sun.unwrap_or_else(|| sun_of(rng)));
        let s = [4, 4, 2, 8][rng.below(4) as usize];
        // The texels the frame may hold bound its pitch (the build walks every one).
        let mut pitch = [1.0, 2.0, 4.0, 8.0, 8.0, 4.0, 16.0, 2.0, 0.5][rng.below(9) as usize];
        let across = |pitch: f32| ((w + d) as f32 + h as f32 / sun[1].max(0.05)) * pitch;
        while pitch > 1.0 && across(pitch) > 700.0 {
            pitch *= 0.5;
        }
        // The laps the asks stand in: the world's own, or one far along the ring (and the
        // torus), where a coordinate has fewer bits to spare.
        let mut lap = [0, 0, 0];
        let middle = [0.5 * w as f32, 0.5 * world.top as f32, 0.5 * d as f32];
        let side = (across(pitch) as u32).next_power_of_two().clamp(32, 1024);
        let mut frame = match frames {
            0 => Frame::covering(&world, sun, pitch),
            1 => Frame::fit(sun, std::array::from_fn(|a| middle[a] + rng.below(5) as f32 - 2.0), pitch, side, world.top),
            2 => {
                lap = [w * [1, -1, 37, 120][rng.below(4) as usize], 0, if wrap_z { d * [1, -2, 50][rng.below(3) as usize] } else { 0 }];
                Frame::fit(sun, std::array::from_fn(|a| middle[a] + lap[a] as f32), pitch, side, world.top)
            }
            3 => {
                let (x0, z0) = (rng.below(w as u32 / 2) as f32, rng.below(d as u32 / 2) as f32);
                Frame::over(&world, sun, pitch, [x0, z0], [x0 + 0.4 * w as f32, z0 + 0.4 * d as f32])
            }
            _ => Frame::covering(&world, sun, pitch),
        };
        if frames == 4 {
            // The device's window starts thousands of voxels up the sun (`far`, under a low
            // sun over a wide window): the same lines from further off, the depth unit longer.
            let far = [600.0, 2500.0, 6000.0][rng.below(3) as usize];
            frame.origin = std::array::from_fn(|a| frame.origin[a] + far * frame.sun[a]);
            frame.depth_unit += far / 65534.0;
        }
        if frames == 5 {
            frame.depth_unit *= [4.0, 16.0, 40.0][rng.below(3) as usize];
        }
        let mut asks = asks(&world, s, sun, rng);
        for a in &mut asks {
            for i in 0..3 {
                a.p[i] += lap[i] as f32;
                a.cell[i] += lap[i];
            }
        }
        let what = format!("{} ({w}x{h}x{d}{}, top {}), {}, sun {sun:?}, pitch {pitch}, lap {lap:?}", KINDS[kind], if wrap_z { ", a torus" } else { "" }, world.top, FRAMES[frames]);
        Round { world, frame, asks, what }
    }

    /// Rounds of every world kind and frame kind: each ask read from the built map and held
    /// against the ray. Returns the tally of every ask and, by class, of the asks.
    pub(crate) fn search(seed: u64, rounds: usize, sizes: &[(i32, i32, i32)], rules: Rules) -> (Tally, [Tally; 4], [Tally; 9]) {
        let mut rng = Rng(seed);
        let (mut all, mut classes, mut kinds) = (Tally::default(), <[Tally; 4]>::default(), <[Tally; 9]>::default());
        for round in 0..rounds {
            let (kind, frames) = (round % KINDS.len(), (round / KINDS.len() + round) % FRAMES.len());
            let r = round_of(&mut rng, kind, frames, sizes[round % sizes.len()], None);
            let map = build_reach(&r.world, r.frame, true, reach_by(&r.frame, rules));
            if round % 5 == 0 {
                // The walk that skips empty bricks builds what the walk of every cell does.
                let differ = unlike_the_cell_walk(&r.world, &map);
                assert!(differ.is_empty(), "round {round}: {}: the brick-skipping walk built {} texels unlike the cell walk, the first (texel, it, the cell walk at 0.98 and 1.02 of the reach): {:?}", r.what, differ.len(), &differ[..differ.len().min(3)]);
            }
            let mut here = Tally::default();
            for a in &r.asks {
                let ray = r.world.ray(a.p, a.cell, r.frame.sun);
                let said = map.read_why(&r.world, a.p, a.cell);
                let what = || format!("round {round}: {}: the map says {} at {:?} in {:?}, the ray {ray}", r.what, said.said, a.p, a.cell);
                here.take(said, ray, &what);
                classes[a.class].take(said, ray, &what);
            }
            all.add(&here);
            kinds[kind].add(&here);
        }
        (all, classes, kinds)
    }

    fn report(all: &Tally, classes: &[Tally; 4], kinds: &[Tally; 9]) {
        eprintln!("all: {}", all.line());
        for (name, t) in CLASSES.iter().zip(classes) {
            eprintln!("  {name}: {}", t.line());
        }
        for (name, t) in KINDS.iter().zip(kinds) {
            eprintln!("  {name}: {} asks, {} answered, {} wrong", t.asks, t.answered, t.wrongs());
        }
        for w in &all.wrong {
            eprintln!("WRONG: {w}");
        }
    }

    /// **A sure answer equals the ray, on the shapes that could break it**: every world kind
    /// ([`KINDS`]) under every frame kind ([`FRAMES`]), suns from 2 to 88 degrees up, any way
    /// round and along the cells' axes and diagonals, half a texel to sixteen a voxel, faces
    /// turned to the sun and away, points in the air and on the cells' own faces, edges and
    /// corners, asks from inside a caster, rings and tori and other laps, a slicer's cut.
    /// Small worlds, so that it stays a test.
    #[test]
    fn a_sure_answer_equals_the_ray_on_the_shapes_that_could_break_it() {
        let (all, classes, kinds) = search(0x0dd_ba11, 54, &[(14, 9, 10), (12, 8, 12), (16, 10, 8)], Rules::NOW);
        report(&all, &classes, &kinds);
        assert_eq!(all.wrongs(), 0, "{:?}", all.wrong);
        assert!(all.asks > 50_000 && classes.iter().all(|c| c.asks > 500) && kinds.iter().all(|k| k.answered > 0), "fixture: a class or a kind of world went unasked");
    }

    fn env(name: &str, or: u64) -> u64 {
        std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or)
    }
    /// The rules `SUN_MAP_RULES` names, a comma between sets: `first` (5fad0fe43's), `now`
    /// (the shaders', the default), or ideas joined by `+` on the first (`square`, `corners`,
    /// `own`: `corners+square`).
    fn rules_of_env() -> Vec<(String, Rules)> {
        let named = |name: &str| match name {
            "first" => Rules::FIRST,
            "now" => Rules::NOW,
            ideas => Rules { square: ideas.contains("square"), corners: ideas.contains("corners"), own: ideas.contains("own") },
        };
        std::env::var("SUN_MAP_RULES").unwrap_or_else(|_| "now".into()).split(',').map(|n| (n.to_string(), named(n))).collect()
    }

    /// The search at length: `SUN_MAP_SEARCH` rounds (default 540) under each of the rules
    /// `SUN_MAP_RULES` names, shared out over `SUN_MAP_THREADS` threads (default 4), thread
    /// `i` from seed `SUN_MAP_SEED` + `i`.
    #[test]
    #[ignore = "study: run by name"]
    fn study_the_search_at_length() {
        let (seed, rounds, threads) = (env("SUN_MAP_SEED", 0x5ea_5ca1e), env("SUN_MAP_SEARCH", 540), env("SUN_MAP_THREADS", 4).max(1));
        let mut wrong = 0;
        for (name, rules) in rules_of_env() {
            let parts: Vec<_> = std::thread::scope(|s| {
                let runs: Vec<_> = (0..threads).map(|i| s.spawn(move || search(seed + i, (rounds / threads) as usize, &[(24, 12, 16), (20, 14, 20), (28, 10, 12), (16, 16, 16)], rules))).collect();
                runs.into_iter().map(|run| run.join().expect("a thread of the search")).collect()
            });
            let (mut all, mut classes, mut kinds) = (Tally::default(), <[Tally; 4]>::default(), <[Tally; 9]>::default());
            for (a, c, k) in &parts {
                all.add(a);
                classes.iter_mut().zip(c).for_each(|(sum, t)| sum.add(t));
                kinds.iter_mut().zip(k).for_each(|(sum, t)| sum.add(t));
            }
            eprintln!("rules {name}:");
            report(&all, &classes, &kinds);
            wrong += all.wrongs();
        }
        assert_eq!(wrong, 0);
    }

    /// A window of the device's size over World 5's size: 4096 texels a side at `pitch` a
    /// voxel under the shown top 256, round a focus `lap` laps along a ring 32 cells round
    /// (the world's cells repeat: the map's lines, depths and `f32` are the device's). The
    /// texels are built as they are asked for.
    pub(crate) fn device_scale(rng: &mut Rng, kind: usize, sun: V3, pitch: f32, lap: i32, rules: Rules) -> (Tally, [Tally; 4], usize) {
        let (w, d) = (32, 32);
        let low = world_of(kind, rng, w, 24, d, true);
        let mut world = World::new(w, 256, d, true);
        for z in 0..d {
            for y in 0..24 {
                for x in 0..w {
                    world.set([x, y, z], low.opacity([x, y, z]));
                }
            }
        }
        let sun = unit(sun);
        let shift = [lap * w, 0, lap * d];
        let focus = [16.0 + shift[0] as f32, 12.0, 16.0 + shift[2] as f32];
        let frame = Frame::fit(sun, focus, pitch, 4096, 256);
        let map = Lazy::new(&world, frame, true, rules);
        let (mut all, mut classes) = (Tally::default(), <[Tally; 4]>::default());
        for a in asks(&world, 4, sun, rng) {
            if !rng.one_in(6) {
                continue;
            }
            let p: V3 = std::array::from_fn(|i| a.p[i] + shift[i] as f32);
            let cell: I3 = std::array::from_fn(|i| a.cell[i] + shift[i]);
            let ray = world.ray(p, cell, sun);
            let said = map.read(p, cell);
            let what = || format!("{} at the device's scale, sun {sun:?}, pitch {pitch}, lap {lap}: the map says {} at {p:?} in {cell:?}, the ray {ray}", KINDS[kind], said.said);
            all.take(said, ray, &what);
            classes[a.class].take(said, ray, &what);
        }
        (all, classes, map.built())
    }

    /// The device's suns of the World 5 finding (38.4, 42.4 and 13.5 degrees up) and lower
    /// ones, at the device's scale, laps 0 and 4 (the far side of a 2048-cell stretch), under
    /// each of the rules `SUN_MAP_RULES` names: the same worlds and asks for each.
    #[test]
    #[ignore = "study: run by name"]
    fn study_the_device_scale() {
        let mut wrong = 0;
        for (name, rules) in rules_of_env() {
            let mut rng = Rng(0xd0_0dad);
            let (mut total, mut facing) = (Tally::default(), Tally::default());
            for (sun, pitch) in [([-0.4013063, 0.62125605, -0.67304844], 8.0), ([0.6987402, 0.23414724, -0.6759713], 8.0), ([-0.5044966, 0.6740986, -0.53951293], 4.0), ([0.9, 0.105, 0.42], 8.0), ([0.7, 0.05, -0.71], 4.0), ([1.0, 0.0349, 0.0], 8.0)] {
                let (mut here, mut here_facing) = (Tally::default(), Tally::default());
                for kind in [0, 2, 5, 7] {
                    let (all, classes, _) = device_scale(&mut rng, kind, sun, pitch, [0, 4][kind % 2], rules);
                    here.add(&all);
                    here_facing.add(&classes[FACING]);
                }
                eprintln!("rules {name}, {:.1} degrees up, pitch {pitch}: {}\n    turned to the sun: {}", unit(sun)[1].asin().to_degrees(), here.line(), here_facing.line());
                total.add(&here);
                facing.add(&here_facing);
            }
            eprintln!("rules {name}, all suns: {}\n    turned to the sun: {}", total.line(), facing.line());
            for w in &total.wrong {
                eprintln!("WRONG: {w}");
            }
            wrong += total.wrongs();
        }
        assert_eq!(wrong, 0);
    }
}
