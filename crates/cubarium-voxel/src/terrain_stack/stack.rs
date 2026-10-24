//! Stack: per column a ground height and up to [`K`] overhanging slabs, built from the
//! composition as 2-D fields; then the area-share table, the spring course and the arch,
//! which read the finished field.
//!
//! Storeys are decided per joint block ([`super::compose::Joints`]): a block stands in a
//! storey when its centre does, so risers run along joints and turn at their corners, and
//! each block's treads carry their own small step and tilt. The lowland is laid as plates
//! (a periodic Voronoi of the plane), each level at its centre's height with a small tilt.
//! Only ramp corridors use the continuous law, so they stay graded.
use super::StackRecipe;
use super::compose::{Block, Composition, Mass, extent, hash01, wrapd};
use crate::{Config, noise::Plane, noise::smoothstep};

/// Slabs a column may carry over its ground.
pub const K: usize = 3;

/// Most storeys a mass may have.
pub const MAX_STOREYS: usize = 8;

/// The torus grid and its local metre frame: column `(x, z)` sits at local
/// `((x + 0.5) v - origin_x, (z + 0.5) v - origin_z)`, folded into `0..extent`.
#[derive(Clone, Copy, Debug)]
pub struct Geo {
    pub w: usize,
    pub d: usize,
    pub v: f64,
    pub extent: [f64; 2],
    pub origin: [f64; 2],
    pub plane: Plane,
}

impl Geo {
    pub fn new(c: &Config, origin: [f64; 2]) -> Geo {
        Geo { w: c.width as usize, d: c.depth as usize, v: c.voxel_m, extent: extent(c), origin, plane: Plane::of(c) }
    }
    pub fn local(&self, col: usize) -> [f64; 2] {
        let (x, z) = (col % self.w, col / self.w);
        [
            ((x as f64 + 0.5) * self.v - self.origin[0]).rem_euclid(self.extent[0]),
            ((z as f64 + 0.5) * self.v - self.origin[1]).rem_euclid(self.extent[1]),
        ]
    }
    /// The column holding local point `q`.
    pub fn col(&self, q: [f64; 2]) -> usize {
        let x = (((q[0] + self.origin[0]) / self.v).floor() as i64).rem_euclid(self.w as i64) as usize;
        let z = (((q[1] + self.origin[1]) / self.v).floor() as i64).rem_euclid(self.d as i64) as usize;
        z * self.w + x
    }
    /// Shortest local displacement from `a` to `b`.
    pub fn delta(&self, a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
        [wrapd(b[0] - a[0], self.extent[0]), wrapd(b[1] - a[1], self.extent[1])]
    }
    pub fn at(&self, a: [f64; 2], u: [f64; 2], t: f64) -> [f64; 2] {
        [(a[0] + u[0] * t).rem_euclid(self.extent[0]), (a[1] + u[1] * t).rem_euclid(self.extent[1])]
    }
}

/// One mass at one point: the stacking law, pure.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Law {
    /// Height the mass stands to here, m; `None` outside its footprint and ramp.
    pub height: Option<f64>,
    /// Storeys fully risen here.
    pub done: usize,
    /// A lip slab `[bottom, top]`, m, where a negative inset overhangs this point.
    pub lip: Option<[f64; 2]>,
}

/// The storey law at one point of one mass.
///
/// `sdf` is the footprint's signed distance (m, negative inside); storey `k` covers
/// `sdf < -A_k` with `A_k` the sum of positive `insets[1..=k]`. A riser rises over a run of
/// `run` metres inside its boundary (zero is sheer). A negative inset keeps the storey flush
/// with the one below, makes its riser sheer, and lays a lip slab of `lip_thickness`
/// reaching `min(-inset, lip_m)` past the boundary.
pub fn stack_law(sdf: f64, base: f64, storeys: &[f64], insets: &[f64], run: f64, lip_m: f64, lip_thickness: f64) -> Law {
    let (mut a, mut h, mut top) = (0.0, base, base);
    let mut law = Law::default();
    for k in 0..storeys.len() {
        if k > 0 {
            a += insets[k].max(0.0);
        }
        let d = -(sdf + a);
        let lip = k > 0 && insets[k] < 0.0;
        let rise = if lip || run <= 1e-9 { f64::from(u8::from(d >= 0.0)) } else { smoothstep(0.0, run, d) };
        top += storeys[k];
        h += storeys[k] * rise;
        if rise >= 1.0 {
            law.done = k + 1;
        }
        if lip && lip_m > 0.0 {
            let reach = (-insets[k]).min(lip_m);
            if d >= -reach && d < 0.0 {
                law.lip = Some([top - lip_thickness, top]);
            }
        }
    }
    if sdf < 0.0 {
        law.height = Some(h);
    }
    law
}

/// Lowland and lake bed as a function of the signed distance to the nearest lake outline.
pub fn lowland(r: &StackRecipe, lake_sdf: f64) -> f64 {
    let shore = r.table_m - r.lake_shelf_m;
    if lake_sdf < 0.0 {
        shore - r.lake_depth_m * smoothstep(0.0, r.lake_deep_reach_m, -lake_sdf)
    } else {
        shore + (r.lake_shelf_m + r.lowland_rise_m) * smoothstep(0.0, r.lowland_reach_m, lake_sdf)
    }
}

/// The finished 2.5-D stack and what later stages need from it.
#[derive(Clone, Debug)]
pub struct Field {
    pub geo: Geo,
    /// Top of the ground under any slab, m (loose material included).
    pub ground: Vec<f64>,
    /// Loose material lying on the rock at the top of the ground, m (erosion's talus).
    pub loose: Vec<f64>,
    /// Up to [`K`] slabs `[bottom, top]` per column, m; `bottom >= top` is empty.
    pub slabs: Vec<[[f64; 2]; K]>,
    /// The mass standing highest at each column (`u16::MAX` for lowland and lake).
    pub mass_of: Vec<u16>,
    /// Storeys fully risen at each column of that mass.
    pub done: Vec<u8>,
    pub spire: Vec<bool>,
    /// No lip, undercut, hall or arch here: ramp corridors (with a margin), the spring
    /// channel, the arch.
    pub protect: Vec<bool>,
    /// The graded ramp corridors themselves (no margin).
    pub ramp: Vec<bool>,
    /// Columns of the spring course, spring first.
    pub course: Vec<usize>,
    /// The spring channel's columns (its full width).
    pub channel: Vec<bool>,
    /// The deepest column of each lake.
    pub lake_columns: Vec<usize>,
    pub top_columns: Vec<Vec<u32>>,
    pub mass_top_m: Vec<f64>,
    /// Ramp bearing of each mass, unit vector.
    pub ramps: Vec<[f64; 2]>,
    pub lip_columns: usize,
    pub rubble_columns: usize,
    pub channel_cut_m3: f64,
}

impl Field {
    /// Lay a slab over a column: merged into the ground when it rests on it, into an
    /// overlapping slab, or into a free slot; with none free the gap under the lowest closes.
    pub fn add_slab(&mut self, col: usize, bottom: f64, top: f64) {
        let v = self.geo.v;
        if top <= bottom {
            return;
        }
        if bottom <= self.ground[col] + 2.0 * v {
            if top > self.ground[col] {
                self.ground[col] = top;
                self.loose[col] = 0.0;
            }
            return;
        }
        let s = &mut self.slabs[col];
        for slot in s.iter_mut() {
            if slot[1] > slot[0] && bottom <= slot[1] + v && top >= slot[0] - v {
                *slot = [slot[0].min(bottom), slot[1].max(top)];
                return;
            }
        }
        if let Some(slot) = s.iter_mut().find(|q| q[1] <= q[0]) {
            *slot = [bottom, top];
            return;
        }
        let low = (0..K).min_by(|&a, &b| s[a][0].total_cmp(&s[b][0])).unwrap();
        let fill = s[low][1].max(top);
        s[low] = [0.0, 0.0];
        self.ground[col] = self.ground[col].max(fill);
        self.loose[col] = 0.0;
    }

    /// Highest solid of a column, m.
    pub fn top(&self, col: usize) -> f64 {
        self.slabs[col].iter().filter(|q| q[1] > q[0]).map(|q| q[1]).fold(self.ground[col], f64::max)
    }
}

/// Map rows of `out` in parallel when the crate's `parallel` feature is on.
pub(crate) fn par_rows<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync + Send) {
    #[cfg(feature = "parallel")]
    {
        use rayon::prelude::*;
        out.par_chunks_mut(width).enumerate().for_each(|(z, row)| f(z, row));
    }
    #[cfg(not(feature = "parallel"))]
    {
        out.chunks_mut(width).enumerate().for_each(|(z, row)| f(z, row));
    }
}

#[derive(Clone, Copy, Default)]
struct Cell {
    ground: f64,
    lip: [f64; 2],
    mass: u16,
    done: u8,
    spire: bool,
    corridor: bool,
    ramp: bool,
    rubble: bool,
    lake: u8,
}

/// Signed distance to the nearest lake outline and that lake's index.
fn nearest_lake(comp: &Composition, g: &Geo, p: [f64; 2]) -> (f64, usize) {
    comp.lakes
        .iter()
        .enumerate()
        .map(|(k, l)| (l.blob.sdf(g.plane, g.extent, p), k))
        .fold((f64::INFINITY, 0), |a, b| if b.0 < a.0 { b } else { a })
}

/// The lowland plate holding `p`: a periodic Voronoi of jittered lattice points about
/// `plate_m` apart. Returns the plate's point (local m) and its lattice key.
pub fn plate(r: &StackRecipe, g: &Geo, seed: u64, p: [f64; 2]) -> ([f64; 2], [i64; 2]) {
    let n = [0, 1].map(|a| (g.extent[a] / r.plate_m).round().max(1.0));
    let cs = [g.extent[0] / n[0], g.extent[1] / n[1]];
    let (ix, iz) = ((p[0] / cs[0]).floor() as i64, (p[1] / cs[1]).floor() as i64);
    let mut best = (f64::INFINITY, [0.0; 2], [0i64; 2]);
    for dz in -1..=1 {
        for dx in -1..=1 {
            let (i, j) = (ix + dx, iz + dz);
            let key = [i.rem_euclid(n[0] as i64), j.rem_euclid(n[1] as i64)];
            let jx = r.plate_jitter * (hash01(seed, key[0], key[1]) - 0.5);
            let jz = r.plate_jitter * (hash01(seed ^ 0x504c, key[0], key[1]) - 0.5);
            let q = [(i as f64 + 0.5 + jx) * cs[0], (j as f64 + 0.5 + jz) * cs[1]];
            let dd = (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2);
            if dd < best.0 {
                best = (dd, [q[0].rem_euclid(g.extent[0]), q[1].rem_euclid(g.extent[1])], key);
            }
        }
    }
    (best.1, best.2)
}

/// Lowland height at `p` from its plate (level at the plate point's height, tilted a
/// little), the lake distance at the plate point, and that lake's index.
fn lowland_at(r: &StackRecipe, comp: &Composition, g: &Geo, p: [f64; 2]) -> (f64, f64, usize) {
    let (c, key) = plate(r, g, comp.lowland_seed, p);
    let (sdf, lake) = nearest_lake(comp, g, c);
    let s = comp.lowland_seed;
    let relief = r.lowland_relief_m * (2.0 * hash01(s ^ 0x52, key[0], key[1]) - 1.0)
        + r.lowland_swell_m * g.plane.noise(c[0], c[1], r.lowland_swell_wavelength_m, s ^ 0x5357) * smoothstep(0.0, r.lowland_reach_m, sdf);
    let tilt = [0x54, 0x55].map(|k| r.tread_tilt * (2.0 * hash01(s ^ k, key[0], key[1]) - 1.0));
    let d = g.delta(c, p);
    (lowland(r, sdf) + relief + tilt[0] * d[0] + tilt[1] * d[1], sdf, lake)
}

/// Storey heights, insets and riser run of one mass sampled at one point.
#[derive(Clone, Copy)]
struct MassFields {
    storeys: [f64; MAX_STOREYS],
    insets: [f64; MAX_STOREYS],
    run: f64,
}

/// The mass's fields at local point `fp`; with a joint block `key`, each tread also takes
/// that block's own step.
fn mass_fields(r: &StackRecipe, g: &Geo, m: &Mass, fp: [f64; 2], key: Option<[i64; 2]>) -> MassFields {
    let mut f = MassFields { storeys: [0.0; MAX_STOREYS], insets: [0.0; MAX_STOREYS], run: 0.0 };
    for k in 0..m.storeys.len() {
        let s = m.seed ^ ((k as u64 + 1) << 20);
        let step = key.map_or(0.0, |b| r.tread_step_m * (2.0 * hash01(s ^ 0x5354, b[0], b[1]) - 1.0));
        f.storeys[k] = (m.storeys[k] * (1.0 + r.storey_drift * g.plane.noise(fp[0], fp[1], r.storey_drift_wavelength_m, s ^ 1))
            + step)
            .max(2.0 * g.v);
        if k > 0 && k != m.plinth {
            f.insets[k] = m.insets[k] + r.inset_swing_m * g.plane.noise(fp[0], fp[1], r.inset_wavelength_m, s ^ 2);
        }
    }
    let u = 0.5 + 0.5 * g.plane.noise(fp[0], fp[1], r.riser_wavelength_m, m.seed ^ 0x51).clamp(-1.0, 1.0);
    f.run = r.riser_run_m[0] + (r.riser_run_m[1] - r.riser_run_m[0]) * u;
    f
}

/// Plinth and tower of one mass at one point: the plinth's storeys on `sdf_plinth`, the
/// tower's on `sdf_tower` (held inside the plinth's top storey) standing on them.
fn mass_law(r: &StackRecipe, m: &Mass, f: &MassFields, sdf_plinth: f64, sdf_tower: f64) -> Law {
    let n = m.storeys.len();
    let np = m.plinth.min(n);
    let low = stack_law(sdf_plinth, m.base_m, &f.storeys[..np], &f.insets[..np], f.run, 0.0, r.lip_thickness_m);
    if np == n {
        return low;
    }
    let held: f64 = f.insets[1..np].iter().map(|a| a.max(0.0)).sum();
    let sdf_t = sdf_tower.max(sdf_plinth + held + r.tower_keep_m);
    let base_t = m.base_m + f.storeys[..np].iter().sum::<f64>();
    let high = stack_law(sdf_t, base_t, &f.storeys[np..n], &f.insets[np..n], f.run, 0.0, r.lip_thickness_m);
    let height = match (low.height, high.height) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let done = if low.done == np && high.done > 0 { np + high.done } else { low.done };
    Law { height, done, lip: None }
}

/// The tops of every storey of a mass at a block, from the bottom, m.
fn storey_tops(m: &Mass, f: &MassFields) -> [f64; MAX_STOREYS] {
    let mut out = [0.0; MAX_STOREYS];
    let mut h = m.base_m;
    for k in 0..m.storeys.len() {
        h += f.storeys[k];
        out[k] = h;
    }
    out
}

/// One mass evaluated at one joint block: its law at the block's centre and the fields
/// there.
struct AtBlock {
    law: Law,
    fields: MassFields,
    /// Tread tilt of the block, m per m along `u` and `v` of the frame.
    tilt: [f64; 2],
}

fn at_block(r: &StackRecipe, comp: &Composition, g: &Geo, m: &Mass, b: &Block) -> AtBlock {
    let c = g.at(m.blob.centre, b.centre, 1.0);
    let s = m.joints.seed;
    let jitter = r.block_jitter_m * (2.0 * hash01(s ^ 0x4a49, b.key[0], b.key[1]) - 1.0);
    // A strip of the through-going set may be a bay: drained and opened back from the face.
    let bay = if hash01(s ^ 0x4241, b.key[0], 0) < r.bay_share {
        r.bay_m[0] + (r.bay_m[1] - r.bay_m[0]) * hash01(s ^ 0x4242, b.key[0], 0)
    } else {
        0.0
    };
    let lake = nearest_lake(comp, g, c).0;
    let sp = (m.blob.sdf(g.plane, g.extent, c) + jitter + bay).max(m.margin_m - lake);
    let st = m.tower.sdf(g.plane, g.extent, c) + jitter + bay;
    let fields = mass_fields(r, g, m, c, Some(b.key));
    let law = mass_law(r, m, &fields, sp, st);
    let tilt = [0x54, 0x55].map(|k| r.tread_tilt * (2.0 * hash01(s ^ k, b.key[0], b.key[1]) - 1.0));
    AtBlock { law, fields, tilt }
}

/// One mass's ramp along its bearing, in two flights: from the tower's top down to the
/// plinth's top by the tower's edge, along the plinth, then down to the ground by the
/// plinth's edge. Distances are metres along the bearing from the ramp's start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampPlan {
    /// The start, local m (the tower's centre, or moved back across its top).
    pub from: [f64; 2],
    pub top_m: f64,
    /// The first flight's grade.
    pub upper: f64,
    /// The plinth's top the first flight lands on, m.
    pub landing_m: f64,
    /// Where the second flight leaves the landing, m along, and its grade.
    pub lower_from: f64,
    pub lower: f64,
    /// The ground at its foot, m.
    pub foot_m: f64,
}

impl RampPlan {
    /// Lay out the flights for a tower edge `tower_m` and a plinth edge `plinth_m` out from
    /// the tower's centre: each at `ramp_grade` when it fits; short of room the start moves
    /// back up to `back_m` across the tower's top, and only then a flight steepens, up to
    /// `ramp_grade_max`.
    pub fn new(r: &StackRecipe, top_m: f64, landing_m: f64, foot_m: f64, tower_m: f64, plinth_m: f64, back_m: f64) -> (f64, RampPlan) {
        let landing = landing_m.clamp(foot_m, top_m);
        let (d1, d2) = (top_m - landing, landing - foot_m);
        let need = r.ramp_top_m + d1 / r.ramp_grade;
        let back = (need - tower_m).clamp(0.0, back_m.max(0.0));
        let upper = (d1 / (tower_m + back - r.ramp_top_m).max(0.5)).clamp(r.ramp_grade, r.ramp_grade_max);
        // Along the ramp from its start: where the first flight lands, and the plinth's edge.
        let lands = r.ramp_top_m + d1 / upper;
        let room = (plinth_m + back - lands).max(0.5);
        let lower = (d2 / room).clamp(r.ramp_grade, r.ramp_grade_max);
        let lower_from = plinth_m + back - d2 / lower;
        (back, RampPlan { from: [0.0; 2], top_m, upper, landing_m: landing, lower_from: lower_from.max(lands), lower, foot_m })
    }

    /// The ramp's height `along` metres from its start.
    pub fn height(&self, r: &StackRecipe, along: f64) -> f64 {
        let first = self.top_m - self.upper * (along - r.ramp_top_m).max(0.0);
        let second = self.landing_m - self.lower * (along - self.lower_from).max(0.0);
        first.max(second.min(self.landing_m)).max(self.foot_m.min(second))
    }
}

/// Each mass's ramp bearing: the first of sixteen bearings, nearest its preferred one, whose
/// corridor leaves the footprint onto dry lowland near its foot, clear of the lake and of
/// every other mass. Failing all, the best-scoring.
fn choose_ramps(r: &StackRecipe, comp: &Composition, g: &Geo) -> Vec<[f64; 2]> {
    let dry = r.table_m + 0.1;
    comp.masses
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let rr0 = m.storeys[0] / r.ramp_grade;
            let others = |q: [f64; 2]| {
                comp.masses
                    .iter()
                    .enumerate()
                    .filter(|&(o, _)| o != i)
                    .map(|(_, o)| o.blob.sdf(g.plane, g.extent, q))
                    .fold(f64::INFINITY, f64::min)
            };
            let mut best = (f64::NEG_INFINITY, [m.ramp_bearing.cos(), m.ramp_bearing.sin()]);
            let from = m.tower.centre;
            for j in 0..16i32 {
                let k = if j % 2 == 0 { j / 2 } else { -(j / 2 + 1) };
                let a = m.ramp_bearing + f64::from(k) * std::f64::consts::TAU / 16.0;
                let u = [a.cos(), a.sin()];
                let mut t = 0.0;
                let mut clear = f64::INFINITY;
                let inside = |q: [f64; 2]| m.blob.sdf(g.plane, g.extent, q).max(m.margin_m - nearest_lake(comp, g, q).0) < 0.0;
                while t < 2.0 * m.blob.reach() && inside(g.at(from, u, t)) {
                    clear = clear.min(others(g.at(from, u, t)));
                    t += 0.5;
                }
                let foot = g.at(from, u, t + 0.5 * rr0 + 0.75);
                let (low, lake, _) = lowland_at(r, comp, g, foot);
                let clear = clear.min(others(foot));
                // A gate mass's ramp leaves away from its partner, clear of the arch's gap.
                let gate_ok = m.gate.is_none_or(|o| {
                    let d = g.delta(m.tower.centre, comp.masses[o].tower.centre);
                    (u[0] * d[0] + u[1] * d[1]) / d[0].hypot(d[1]).max(1e-9) < 0.2
                });
                // The ramp runs inside the mass from the tower's top to the plinth's edge.
                let steep = (m.top_m() - low) / (t + r.ramp_back * m.tower.radius - r.ramp_top_m).max(0.5) <= r.ramp_grade_max;
                let ok = lake > 1.0 && clear > 0.5 && low >= m.base_m - 0.4 && low > dry && gate_ok && steep;
                if ok {
                    return u;
                }
                let score = lake.min(3.0) + clear.min(3.0) - 4.0 * (m.base_m - 0.4 - low).max(0.0) - 4.0 * (dry - low).max(0.0)
                    - if gate_ok { 0.0 } else { 2.0 }
                    - if steep { 0.0 } else { 2.0 };
                if score > best.0 {
                    best = (score, u);
                }
            }
            best.1
        })
        .collect()
}

pub fn build(c: &Config, r: &StackRecipe, comp: &Composition, origin: [f64; 2]) -> Field {
    let g = Geo::new(c, origin);
    let n = g.w * g.d;
    let ramps = choose_ramps(r, comp, &g);
    let ceiling = (c.height as f64 - 3.0) * c.voxel_m;
    let table_max = r.table_m + r.table_range_m[1];
    let half_w = 0.5 * r.ramp_width_m;
    let edge_reach = r.lip_m.max(r.rubble_reach_m);
    // Each ramp: level with the tower's top block at the tower's centre for `ramp_top_m`,
    // then straight down at `ramp_grade` to the lowland, cut into the rock or built out over
    // the ground as it meets them.
    let ramp_top: Vec<f64> = comp
        .masses
        .iter()
        .map(|m| {
            let b = m.joints.block(g.delta(m.blob.centre, m.tower.centre));
            let top = at_block(r, comp, &g, m, &b).law;
            if top.done == m.storeys.len() { top.height.unwrap_or(m.top_m()) } else { m.top_m() }
        })
        .collect();
    // Each ramp in two flights, from the tower's top to the plinth's top and from there to
    // the ground, each cut into the mass it crosses (so it never stands out over the
    // lowland), found on the mass as built: its joint blocks, bays and all.
    let plans: Vec<RampPlan> = comp
        .masses
        .iter()
        .zip(&ramp_top)
        .zip(&ramps)
        .map(|((m, &top), &u)| {
            let at = |t: f64| at_block(r, comp, &g, m, &m.joints.block(g.delta(m.blob.centre, g.at(m.tower.centre, u, t)))).law;
            let mut t = 0.0;
            while t < 2.0 * m.blob.reach() && at(t).done > m.plinth {
                t += 0.25;
            }
            let (tower_m, landing) = (t, at(t).height.unwrap_or(m.base_m));
            while t < 2.0 * m.blob.reach() && at(t).height.is_some() {
                t += 0.25;
            }
            let foot = lowland_at(r, comp, &g, g.at(m.tower.centre, u, t)).0;
            let (back, mut plan) = RampPlan::new(r, top, landing, foot, tower_m, t, r.ramp_back * m.tower.radius);
            plan.from = g.at(m.tower.centre, u, -back);
            plan
        })
        .collect();
    let ramp_reach: Vec<f64> = comp
        .masses
        .iter()
        .zip(&plans)
        .map(|(m, plan)| {
            let d = g.delta(m.blob.centre, plan.from);
            let run = plan.lower_from + (plan.landing_m - r.table_m + r.table_range_m[0]).max(0.0) / plan.lower;
            (m.blob.reach() + edge_reach).max(d[0].hypot(d[1]) + run + half_w + 1.5)
        })
        .collect();
    // Outcrops stand on the lowland at their centre; masses after them in one list.
    let outcrops: Vec<Mass> = comp
        .outcrops
        .iter()
        .map(|o| {
            let mut o = o.clone();
            o.base_m = lowland_at(r, comp, &g, o.blob.centre).0;
            o
        })
        .collect();
    let all: Vec<&Mass> = comp.masses.iter().chain(&outcrops).collect();
    let masses = comp.masses.len();
    let mut cells = vec![Cell::default(); n];
    par_rows(&mut cells, g.w, |z, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let p = g.local(z * g.w + x);
            let (low, lsdf, lake) = lowland_at(r, comp, &g, p);
            let mut cell = Cell { ground: low, mass: u16::MAX, lake: if lsdf < 0.0 { lake as u8 } else { u8::MAX }, ..Cell::default() };
            let mut lip: Option<[f64; 2]> = None;
            let mut rubble = 0.0f64;
            let lake_here = nearest_lake(comp, &g, p).0;
            let mut forced: Option<(f64, usize, usize)> = None;
            for (i, &m) in all.iter().enumerate() {
                let dd = g.delta(m.blob.centre, p);
                let reach = if i < masses { ramp_reach[i] } else { m.blob.reach() + edge_reach };
                if dd[0].hypot(dd[1]) > reach {
                    continue;
                }
                // Outcrops keep off every ramp corridor.
                if i >= masses && cell.corridor {
                    continue;
                }
                // The ramp corridor, from the tower's centre out along its bearing: a straight
                // graded ramp, cut into the mass or built out over the ground.
                let s0 = m.blob.sdf(g.plane, g.extent, p).max(m.margin_m - lake_here);
                let (in_corr, near_corr, ramp_h) = if i < masses {
                    let u = ramps[i];
                    let dt = g.delta(plans[i].from, p);
                    let along = dt[0] * u[0] + dt[1] * u[1];
                    let lat = (dt[0] * u[1] - dt[1] * u[0]).abs();
                    let h = plans[i].height(r, along);
                    (
                        along > 0.0 && lat < half_w && (s0 < 0.0 || h > low),
                        along > -1.0 && lat < half_w + 1.0 && (s0 < 1.0 || h + 1.0 > low),
                        h,
                    )
                } else {
                    (false, false, 0.0)
                };
                cell.corridor |= near_corr;
                cell.ramp |= in_corr;
                let law = if in_corr {
                    let top = ramp_h >= plans[i].top_m - 1e-9;
                    let law = Law { height: Some(ramp_h.max(low)), done: if top { m.storeys.len() } else { 0 }, lip: None };
                    if forced.is_none_or(|q| ramp_h > q.0) {
                        forced = Some((ramp_h.max(low), i, law.done));
                    }
                    law
                } else {
                    // Faces are rough at the voxel scale: the joint lookup is jittered.
                    let q = [
                        dd[0] + r.face_rough_m * g.plane.noise(p[0], p[1], r.face_rough_wavelength_m, m.seed ^ 0x5246),
                        dd[1] + r.face_rough_m * g.plane.noise(p[0], p[1], r.face_rough_wavelength_m, m.seed ^ 0x5247),
                    ];
                    let b = m.joints.block(q);
                    let own = at_block(r, comp, &g, m, &b);
                    let off = [b.side[0] - b.side[1], b.side[2] - b.side[3]].map(|s| 0.5 * s);
                    let roll = own.tilt[0] * off[0] + own.tilt[1] * off[1];
                    let mut law = own.law;
                    if let Some(h) = law.height.as_mut() {
                        *h += roll * law.done as f64 / m.storeys.len().max(1) as f64;
                    }
                    // Across each near side: a higher block lays a lip over this one where
                    // its storey overhangs, and drops rubble at its foot.
                    if !near_corr {
                        let dirs = [[-b.u[0], -b.u[1]], b.u, [-b.v[0], -b.v[1]], b.v];
                        for (e, dir) in dirs.iter().enumerate() {
                            let dist = b.side[e];
                            if dist >= edge_reach {
                                continue;
                            }
                            let across = [q[0] + dir[0] * (dist + 0.05), q[1] + dir[1] * (dist + 0.05)];
                            let nb = m.joints.block(across);
                            if nb.key == b.key {
                                continue;
                            }
                            let other = at_block(r, comp, &g, m, &nb);
                            if other.law.done <= own.law.done {
                                continue;
                            }
                            let tops = storey_tops(m, &other.fields);
                            // The highest overhanging storey within its reach.
                            for k in (own.law.done.max(1)..other.law.done).rev() {
                                let inset = other.fields.insets[k];
                                if k == m.plinth || inset > -r.lip_min_m {
                                    continue;
                                }
                                if dist < (-inset).min(r.lip_m) {
                                    let t = tops[k];
                                    if lip.is_none_or(|q| t > q[1]) {
                                        lip = Some([t - r.lip_thickness_m, t]);
                                    }
                                    break;
                                }
                            }
                            if dist < r.rubble_reach_m {
                                let cell_k = [(b.at[0] / r.rubble_m).floor() as i64, (b.at[1] / r.rubble_m).floor() as i64];
                                let h = hash01(m.joints.seed ^ 0x5255, cell_k[0], cell_k[1]);
                                if h < r.rubble_share * (1.0 - dist / r.rubble_reach_m) {
                                    let size = hash01(m.joints.seed ^ 0x5256, cell_k[0], cell_k[1]);
                                    rubble = rubble.max(r.rubble_height_m[0] + (r.rubble_height_m[1] - r.rubble_height_m[0]) * size);
                                }
                            }
                        }
                    }
                    law
                };
                if let Some(h) = law.height
                    && h > cell.ground
                {
                    cell.ground = h;
                    cell.mass = i as u16;
                    cell.done = law.done as u8;
                }
            }
            // A ramp is cut through whatever else stands on it.
            if let Some((h, i, done)) = forced {
                cell.ground = h;
                cell.mass = i as u16;
                cell.done = done as u8;
            }
            for s in &comp.spires {
                if cell.ramp {
                    break;
                }
                let dd = g.delta(s.centre, p);
                let dist = dd[0].hypot(dd[1]);
                if dist > s.radius * 1.3 {
                    continue;
                }
                let a = dd[1].atan2(dd[0]);
                let rr = dist / (s.radius * (1.0 + 0.18 * (3.0 * a + s.phase).sin() + 0.1 * (5.0 * a + 2.0 * s.phase).sin()));
                if rr < 1.0 && s.top_m > cell.ground {
                    let h = cell.ground + (s.top_m - cell.ground) * (1.0 - rr.powi(3)).max(0.0).powf(0.35);
                    if h > cell.ground {
                        cell.ground = h;
                        cell.spire = true;
                    }
                }
            }
            if rubble > 0.0 && !cell.corridor && !cell.spire {
                cell.ground += rubble;
                cell.rubble = true;
            }
            if let Some(l) = lip
                && !cell.corridor
                && l[0] >= cell.ground + r.lip_clear_m
                && l[0] >= table_max + r.dry_margin_m
            {
                cell.lip = l;
            }
            cell.ground = cell.ground.min(ceiling);
            *out = cell;
        }
    });
    let mut f = Field {
        geo: g,
        ground: cells.iter().map(|q| q.ground).collect(),
        loose: vec![0.0; n],
        slabs: cells.iter().map(|q| [q.lip, [0.0; 2], [0.0; 2]]).collect(),
        mass_of: cells.iter().map(|q| q.mass).collect(),
        done: cells.iter().map(|q| q.done).collect(),
        spire: cells.iter().map(|q| q.spire).collect(),
        protect: cells.iter().map(|q| q.corridor).collect(),
        ramp: cells.iter().map(|q| q.ramp).collect(),
        course: Vec::new(),
        channel: vec![false; n],
        lake_columns: Vec::new(),
        top_columns: vec![Vec::new(); comp.masses.len()],
        mass_top_m: vec![0.0; comp.masses.len()],
        ramps,
        lip_columns: cells.iter().filter(|q| q.lip[1] > q.lip[0]).count(),
        rubble_columns: cells.iter().filter(|q| q.rubble).count(),
        channel_cut_m3: 0.0,
    };
    for (i, q) in cells.iter().enumerate() {
        if usize::from(q.mass) < comp.masses.len() && !q.spire && usize::from(q.done) == comp.masses[q.mass as usize].storeys.len() {
            f.top_columns[q.mass as usize].push(i as u32);
            f.mass_top_m[q.mass as usize] = f.mass_top_m[q.mass as usize].max(q.ground);
        }
    }
    f.lake_columns = (0..comp.lakes.len())
        .map(|k| {
            (0..n)
                .filter(|&i| usize::from(cells[i].lake) == k)
                .min_by(|&a, &b| f.ground[a].total_cmp(&f.ground[b]).then(a.cmp(&b)))
                .unwrap_or_else(|| g.col(comp.lakes[k].blob.centre))
        })
        .collect();
    f
}

/// The water's top row boundary by area share: the lowest row `L` that floods at least
/// `water_share` of the columns (a column floods when its ground row is below `L`),
/// clamped to `table_m` minus/plus `table_range_m`.
pub fn table_row(f: &Field, c: &Config, r: &StackRecipe) -> u32 {
    table_row_for(&f.ground, c.voxel_m, r.water_share, [r.table_m - r.table_range_m[0], r.table_m + r.table_range_m[1]])
}

pub fn table_row_for(ground: &[f64], v: f64, share: f64, range_m: [f64; 2]) -> u32 {
    let mut rows: Vec<i64> = ground.iter().map(|&h| (h / v).round() as i64).collect();
    rows.sort_unstable();
    let k = ((share * rows.len() as f64).ceil() as usize).clamp(1, rows.len()) - 1;
    let lo = (range_m[0] / v).floor() as i64;
    let hi = (range_m[1] / v).ceil() as i64;
    (rows[k] + 1).clamp(lo.max(1), hi.max(lo.max(1))) as u32
}

/// The spring course: from the spring mass's top tread, nearest its lake, straight for the
/// lake over every riser, until a metre into the water. Its channel is cut to a bed that
/// never climbs; slabs over it are cleared.
pub fn spring_course(f: &mut Field, c: &Config, r: &StackRecipe, comp: &Composition, table_m: f64) {
    let g = f.geo;
    let m = comp.spring_mass;
    let mass = &comp.masses[m];
    let lake = comp.lakes[mass.lake].blob.centre;
    let top_n = mass.storeys.len() as u8;
    let on_top = |col: usize| usize::from(f.mass_of[col]) == m && f.done[col] == top_n && !f.spire[col];
    // The top-tread column nearest the lake, then `spring_inset_m` back from that edge.
    let dist = |col: usize| {
        let d = g.delta(g.local(col), lake);
        d[0].hypot(d[1])
    };
    let edge = f.top_columns[m]
        .iter()
        .map(|&q| q as usize)
        .min_by(|&a, &b| dist(a).total_cmp(&dist(b)).then(a.cmp(&b)))
        .unwrap_or_else(|| g.col(mass.blob.centre));
    let from = g.local(edge);
    let dd = g.delta(from, lake);
    let len = dd[0].hypot(dd[1]).max(1e-9);
    let u = [dd[0] / len, dd[1] / len];
    let step = 0.5 * g.v;
    let mut back = r.spring_inset_m;
    while back > 0.0 && !on_top(g.col(g.at(from, u, -back))) {
        back -= step;
    }
    let (centre, t0) = (from, -back.max(0.0));
    let wet = |h: f64| (h / g.v).round() * g.v < table_m - 1e-9;
    let mut samples: Vec<usize> = Vec::new();
    let mut t = t0;
    let mut after = None;
    let limit = t0 + g.extent[0].max(g.extent[1]);
    while t < limit {
        let col = g.col(g.at(centre, u, t));
        if samples.last() != Some(&col) {
            samples.push(col);
        }
        if after.is_none() && wet(f.ground[col]) {
            after = Some(t + 1.0);
        }
        if after.is_some_and(|a| t >= a) {
            break;
        }
        t += step;
    }
    // A bed that never climbs, then the channel's width stamped round each sample.
    let mut bed = f64::INFINITY;
    let beds: Vec<f64> = samples
        .iter()
        .map(|&col| {
            bed = bed.min(f.ground[col] - r.channel_depth_m);
            bed
        })
        .collect();
    let reach = (0.5 * r.channel_width_m / g.v).ceil() as i64;
    let half = 0.5 * r.channel_width_m;
    let w = g.w as i64;
    let d = g.d as i64;
    for (&col, &b) in samples.iter().zip(&beds) {
        let (x, z) = ((col % g.w) as i64, (col / g.w) as i64);
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                if ((dx * dx + dz * dz) as f64).sqrt() * g.v > half + 0.5 * g.v {
                    continue;
                }
                let j = ((z + dz).rem_euclid(d) * w + (x + dx).rem_euclid(w)) as usize;
                // The first (highest) sample to reach a column sets its bed: a fall's lip
                // stays where it is rather than being cut back to the pool below.
                if !f.channel[j] && f.ground[j] > b {
                    f.channel_cut_m3 += (f.ground[j] - b) * g.v * g.v;
                    f.ground[j] = b;
                    f.loose[j] = 0.0;
                }
                f.slabs[j] = [[0.0; 2]; K];
                f.protect[j] = true;
                f.channel[j] = true;
            }
        }
    }
    // Stamps of later samples may cut an earlier column deeper: keep the course descending.
    for k in 1..samples.len() {
        let (a, b) = (samples[k - 1], samples[k]);
        if f.ground[b] > f.ground[a] {
            f.channel_cut_m3 += (f.ground[b] - f.ground[a]) * g.v * g.v;
            f.ground[b] = f.ground[a];
        }
    }
    let _ = c;
    f.course = samples;
}

/// One arch: a thick deck between two towers at a level both reach, over an opening you
/// can see through from one side of the deck to the other.
///
/// Every lateral line of the deck runs from rock at the deck's level on one side to rock at
/// that level on the other (or, where no face stands within `arch_skew_m` of the centre
/// line's abutment, to a pier on the ground `arch_pier_m` past it), so no part of the deck
/// ends in the air. Under the deck the opening is vaulted from the crown down to its floor
/// at both abutments; whatever stood in it (a plinth's edge, rubble, the foot of a fin) is
/// cut away to the floor, and rock over the soffit stays as the deck.
#[derive(Clone, Debug, PartialEq)]
pub struct ArchSite {
    /// The centre line: a start point and its unit direction, local m.
    pub start: [f64; 2],
    pub u: [f64; 2],
    /// The deck's top, m.
    pub top: f64,
    /// The soffit at the crown, m.
    pub crown: f64,
    /// The opening's floor, m: the ground on both open sides at the crown.
    pub floor: f64,
    /// The centre-line span between the faces, `[from, to]` m along `u`.
    pub span: [f64; 2],
    /// Each lateral line across the deck: `(offset, from, to)` m, rock (or pier) to rock.
    pub lines: Vec<(f64, f64, f64)>,
    /// What laying the deck covered: each column and the soffit over it, m.
    pub deck: Vec<(usize, f64)>,
}

impl ArchSite {
    fn line(&self, lat: f64) -> (f64, f64) {
        let k = self
            .lines
            .iter()
            .min_by(|a, b| (a.0 - lat).abs().total_cmp(&(b.0 - lat).abs()))
            .copied()
            .unwrap_or((0.0, self.span[0], self.span[1]));
        (k.1, k.2)
    }

    /// The soffit over a point `t` metres along the centre line: vaulted from the crown
    /// down to a quarter metre over the floor at the abutments; `None` past them, where the
    /// deck stands solid on the ground (rock or pier).
    pub fn soffit(&self, r: &StackRecipe, t: f64) -> Option<f64> {
        let mid = 0.5 * (self.span[0] + self.span[1]);
        let half = 0.5 * (self.span[1] - self.span[0]).max(1e-9);
        let s = ((t - mid) / half).abs();
        if s >= 1.0 {
            return None;
        }
        let p = r.arch_vault_exponent;
        let drop = (self.crown - self.floor - 0.25).max(0.0);
        Some(self.crown - drop * (1.0 - (1.0 - s.powf(p)).max(0.0).powf(1.0 / p)))
    }

    /// Whether the finished voxels hold the whole arch: the deck's top row over every deck
    /// column, the opening clear for `arch_window_m` under the crown, and both ends of every
    /// lateral line standing on the ground (rock or pier solid from the deck to the floor).
    pub fn complete(&self, volume: &crate::generate::Volume, g: &Geo, r: &StackRecipe) -> bool {
        self.audit(volume, g, r).is_ok()
    }

    /// [`ArchSite::complete`], saying which part is missing.
    pub fn audit(&self, volume: &crate::generate::Volume, g: &Geo, r: &StackRecipe) -> Result<(), String> {
        let c = &volume.config;
        let plane = g.w * g.d;
        let v = g.v;
        let solid = |col: usize, y: i32| y >= 0 && y < c.height as i32 && volume.material[y as usize * plane + col].is_solid();
        let top_row = (self.top / v).round() as i32 - 1;
        let missing = self.deck.iter().filter(|&&(j, _)| !solid(j, top_row)).count();
        if missing * 50 > self.deck.len().max(1) {
            return Err(format!("deck top missing over {missing} of {} columns", self.deck.len()));
        }
        let nrm = [-self.u[1], self.u[0]];
        let mid = 0.5 * (self.span[0] + self.span[1]);
        let window = (r.arch_window_m / v).floor() as i32;
        let crown_row = (self.crown / v).round() as i32;
        for lat in [-0.25 * r.arch_width_m, 0.0, 0.25 * r.arch_width_m] {
            let col = g.col(g.at(g.at(self.start, self.u, mid), nrm, lat));
            if let Some(y) = (crown_row - window..crown_row).find(|&y| solid(col, y)) {
                return Err(format!("opening shut at row {y} under crown row {crown_row} (lat {lat})"));
            }
        }
        // Both ends of every line stand on the ground: the face past the end, or the pier
        // inside it, is rock at the deck's level and at the opening's floor.
        let deck_row = top_row - ((r.arch_deck_m / v) * 0.5).round() as i32;
        let floor_row = (self.floor / v).round() as i32 - 1;
        let grounded = |t: f64, lat: f64| {
            let col = g.col(g.at(g.at(self.start, self.u, t), nrm, lat));
            solid(col, deck_row) && solid(col, floor_row)
        };
        let end = |t: f64, lat: f64| grounded(t - 0.5 * v, lat) || grounded(t + 0.5 * v, lat);
        let ends = self.lines.iter().filter(|&&(lat, a, b)| end(a, lat) && end(b, lat)).count();
        if ends * 10 < self.lines.len() * 9 {
            return Err(format!("{} of {} lines stand on the ground at both ends", ends, self.lines.len()));
        }
        Ok(())
    }
}

/// Arch placements for each cell, best first (at most `arch_tries` per cell, each from a
/// different pair, offset or level band), found on the worn field between two towers: a deck
/// at a level both towers reach on the centre line, `arch_span_m` apart, with open ground
/// on both sides of the deck at the crown at least `arch_window_m` under the soffit, no ramp
/// under the deck (the spring only under its opening), and no more than `arch_cut_m3` cut
/// from the opening.
pub fn find_arches(f: &Field, r: &StackRecipe, comp: &Composition, table_m: f64) -> Vec<Vec<ArchSite>> {
    let g = f.geo;
    let step = 0.5 * g.v;
    let hw = 0.5 * r.arch_width_m;
    let mut out = Vec::new();
    // A ramp may not lie under a deck, nor the spring channel under a pier; a ramp's margin
    // may, and the spring may run under the opening.
    let blocked = |col: usize| f.ramp[col] || f.channel[col];
    for cell in 0..comp.cells {
        let ids: Vec<usize> = (0..comp.masses.len()).filter(|&i| comp.masses[i].cell == cell).collect();
        let mut ranked: Vec<(f64, ArchSite)> = Vec::new();
        for (ia, &a) in ids.iter().enumerate() {
            for &b in &ids[ia + 1..] {
                // Between the towers: they stand clear of the plinths' floor.
                let ca = comp.masses[a].tower.centre;
                let ab = g.delta(ca, comp.masses[b].tower.centre);
                let len = ab[0].hypot(ab[1]);
                if len < 2.0 * r.arch_span_m[0] {
                    continue;
                }
                let u = [ab[0] / len, ab[1] / len];
                let nrm = [-u[1], u[0]];
                for off in [-4.5, -3.0, -1.5, 0.0, 1.5, 3.0, 4.5] {
                    let start = g.at(ca, nrm, off);
                    let n = (len / step) as usize;
                    let h = |t: f64, lat: f64| f.ground[g.col(g.at(g.at(start, u, t), nrm, lat))];
                    let hs: Vec<f64> = (0..=n).map(|k| h(k as f64 * step, 0.0)).collect();
                    let first = (n as f64 * 0.4) as usize;
                    let last = (n as f64 * 0.6) as usize;
                    let ha = hs[..first].iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let hb = hs[last..].iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let mut level = ha.min(hb);
                    while level >= table_m + r.dry_margin_m + r.arch_window_m + r.arch_deck_m {
                        let here = level;
                        level -= 0.25;
                        let level = here;
                        let Some(sa) = (0..n / 2).rev().find(|&k| hs[k] >= level) else { continue };
                        let Some(sb) = (n / 2..=n).find(|&k| hs[k] >= level) else { continue };
                        let (ta, tb) = (sa as f64 * step, sb as f64 * step);
                        let span = tb - ta;
                        if span < r.arch_span_m[0] || span > r.arch_span_m[1] {
                            continue;
                        }
                        let mid = 0.5 * (ta + tb);
                        let crown = level - r.arch_deck_m;
                        // Open on both sides at the crown: the floor the opening passes on.
                        let floor = h(mid, hw + 1.0).max(h(mid, -hw - 1.0)).max(table_m + r.dry_margin_m - 0.25);
                        if crown - floor < r.arch_window_m {
                            continue;
                        }
                        let site = |lines: Vec<(f64, f64, f64)>| ArchSite {
                            start,
                            u,
                            top: level,
                            crown,
                            floor,
                            span: [ta, tb],
                            lines,
                            deck: Vec::new(),
                        };
                        // Every lateral line, from the middle out to rock at the deck's level
                        // near where the centre line meets it, or a pier.
                        let mut lines = Vec::new();
                        let mut cut = 0.0;
                        let mut ok = true;
                        let mut lat = -hw;
                        while lat <= hw + 1e-9 && ok {
                            let mut ends = [ta - r.arch_pier_m, tb + r.arch_pier_m];
                            let mut face = [false; 2];
                            for (e, (sign, abut)) in [(-1.0, ta), (1.0, tb)].into_iter().enumerate() {
                                let reach = (abut - mid).abs() + r.arch_skew_m;
                                let mut t = 0.0;
                                while t <= reach {
                                    if h(mid + sign * t, lat) >= level {
                                        ends[e] = mid + sign * t;
                                        face[e] = true;
                                        break;
                                    }
                                    t += step;
                                }
                            }
                            // A pier stops short of a protected column (a ramp's apron) but
                            // keeps half a metre past its abutment.
                            let protected = |t: f64| blocked(g.col(g.at(g.at(start, u, t), nrm, lat)));
                            if !face[0] {
                                let mut t = ta;
                                while t > ends[0] {
                                    if protected(t) {
                                        ends[0] = t + step;
                                        break;
                                    }
                                    t -= step;
                                }
                                ok &= ends[0] <= ta - 0.5;
                            }
                            if !face[1] {
                                let mut t = tb;
                                while t < ends[1] {
                                    if protected(t) {
                                        ends[1] = t - step;
                                        break;
                                    }
                                    t += step;
                                }
                                ok &= ends[1] >= tb + 0.5;
                            }
                            // Nothing protected between the ends; the opening's cut is counted.
                            let shape = site(Vec::new());
                            let mut t = ends[0];
                            while t <= ends[1] && ok {
                                let col = g.col(g.at(g.at(start, u, t), nrm, lat));
                                // The spring may run under the opening, well below the soffit.
                                let under_ok = shape.soffit(r, t).is_some_and(|under| f.ground[col] < under - 0.5);
                                ok &= !f.ramp[col] && (!f.channel[col] || under_ok);
                                if let Some(under) = shape.soffit(r, t) {
                                    cut += (f.ground[col].min(under) - floor).max(0.0) * step * g.v;
                                }
                                t += step;
                            }
                            lines.push((lat, ends[0], ends[1]));
                            lat += g.v;
                        }
                        if !ok || lines.is_empty() || cut > r.arch_cut_m3 {
                            continue;
                        }
                        // A generous window, then a high deck, then a short span, then less cut.
                        let clear = crown - floor;
                        let score = clear.min(2.0 * r.arch_window_m) + 0.1 * level - 0.05 * span - 0.02 * cut;
                        ranked.push((score, site(lines)));
                    }
                }
            }
        }
        // Distinct placements: a later one must not share the deck's centre within a span.
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut picks: Vec<ArchSite> = Vec::new();
        for (_, site) in ranked {
            if picks.len() >= r.arch_tries as usize {
                break;
            }
            let mid = |s: &ArchSite| g.at(s.start, s.u, 0.5 * (s.span[0] + s.span[1]));
            let far = picks.iter().all(|q| {
                let d = g.delta(mid(q), mid(&site));
                d[0].hypot(d[1]) > 1.0 || (q.top - site.top).abs() > 1.0
            });
            if far {
                picks.push(site);
            }
        }
        out.push(picks);
    }
    out
}

/// Lay one arch: every column between the ends of its lateral line takes the deck. Under
/// the opening the ground is cut to the floor below the soffit and the rock from the soffit
/// up (to the deck's top or the old ground, the higher) is the deck; past the abutments the
/// deck stands solid on the ground. Every column is protected; the site records them.
pub fn lay_arch(f: &mut Field, r: &StackRecipe, site: &mut ArchSite, table_m: f64) {
    let g = f.geo;
    let hw = 0.5 * r.arch_width_m;
    let nrm = [-site.u[1], site.u[0]];
    let mid = g.at(site.start, site.u, 0.5 * (site.span[0] + site.span[1]));
    let far = site.lines.iter().map(|l| (l.1 - site.span[0]).abs().max((l.2 - site.span[1]).abs())).fold(0.0, f64::max);
    let reach = ((0.5 * (site.span[1] - site.span[0]) + far + hw + r.arch_edge_rough_m.abs() + 1.0) / g.v).ceil() as i64;
    let centre = g.col(mid);
    let (cx, cz) = ((centre % g.w) as i64, (centre / g.w) as i64);
    let dry = table_m + r.dry_margin_m;
    let mut deck = Vec::new();
    for dz in -reach..=reach {
        for dx in -reach..=reach {
            let j = ((cz + dz).rem_euclid(g.d as i64) * g.w as i64 + (cx + dx).rem_euclid(g.w as i64)) as usize;
            let rel = g.delta(site.start, g.local(j));
            let t = rel[0] * site.u[0] + rel[1] * site.u[1];
            let lat = rel[0] * nrm[0] + rel[1] * nrm[1];
            // The deck's sides are broken rock, not a ruled edge: each half-metre block of a
            // side stands in or out by up to `arch_edge_rough_m`.
            let block = (t / 0.5).floor() as i64;
            let side = if lat < 0.0 { 0x4c } else { 0x52 };
            let edge = hw + r.arch_edge_rough_m * (2.0 * hash01(0x4152_4348 ^ side, block, (site.top * 8.0) as i64) - 1.0);
            if lat.abs() > edge + 0.5 * g.v {
                continue;
            }
            let (a, b) = site.line(lat);
            if t < a - g.v || t > b + g.v {
                continue;
            }
            let old = f.ground[j];
            let under = match site.soffit(r, t) {
                Some(under) => {
                    let under = if old < dry { under.max(dry) } else { under };
                    if old > under {
                        // The opening is cut to its floor; the rock over the soffit stays.
                        f.ground[j] = site.floor.min(old);
                        f.loose[j] = 0.0;
                    }
                    f.add_slab(j, under, site.top.max(old));
                    under
                }
                // Past an abutment on its own line the deck stands on the ground.
                None => {
                    f.add_slab(j, old, site.top);
                    old
                }
            };
            f.protect[j] = true;
            deck.push((j, under));
        }
    }
    site.deck = deck;
}

/// A hall mouth in a tall riser: the foot point outside, the unit vector into the rock,
/// and the floor (the foot's ground), local m.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hall {
    pub mouth: [f64; 2],
    pub into: [f64; 2],
    pub floor_m: f64,
}

/// Up to `halls` per cell, one per mass, tallest masses first: the first riser met walking
/// out from the centre that drops at least the hall's height plus its roof within half a
/// metre, onto dry ground, with rock over the whole hall and nothing protected in it.
pub fn hall_sites(f: &Field, c: &Config, r: &StackRecipe, comp: &Composition, table_m: f64) -> Vec<Hall> {
    let g = f.geo;
    let _ = c;
    let [hw, hh, hd] = r.hall_size_m;
    let need = hh + r.hall_roof_m;
    let mut out = Vec::new();
    for cell in 0..comp.cells {
        let mut ids: Vec<usize> = (0..comp.masses.len()).filter(|&i| comp.masses[i].cell == cell).collect();
        ids.sort_by(|&a, &b| comp.masses[b].top_m().total_cmp(&comp.masses[a].top_m()).then(a.cmp(&b)));
        let mut made = 0;
        for &m in &ids {
            if made >= r.halls {
                break;
            }
            let mass = &comp.masses[m];
            let ramp = f.ramps[m];
            'bearing: for j in 0..24 {
                let a = mass.ramp_bearing + 0.5 + j as f64 * std::f64::consts::TAU / 24.0;
                let u = [a.cos(), a.sin()];
                if u[0] * ramp[0] + u[1] * ramp[1] > 0.8 {
                    continue;
                }
                let h = |t: f64| f.ground[g.col(g.at(mass.blob.centre, u, t))];
                let mut t = 0.0;
                while t < mass.blob.reach() {
                    if h(t) - h(t + 0.5) >= need {
                        let foot = t + 0.5;
                        let floor = h(foot);
                        if floor < table_m + r.dry_margin_m || h(foot + 0.5) > floor + 0.25 {
                            continue 'bearing;
                        }
                        let mouth = g.at(mass.blob.centre, u, foot);
                        let into = [-u[0], -u[1]];
                        let nrm = [-into[1], into[0]];
                        let steps = (hd / 0.25).ceil() as usize;
                        for k in 0..=steps {
                            let depth = 0.75 + (hd - 0.75).max(0.0) * k as f64 / steps as f64;
                            for lat in [-0.5 * hw, 0.0, 0.5 * hw] {
                                let q = g.at(g.at(mouth, into, depth), nrm, lat);
                                let col = g.col(q);
                                if f.protect[col] || f.ground[col] < floor + need || f.slabs[col].iter().any(|s| s[1] > s[0]) {
                                    continue 'bearing;
                                }
                            }
                        }
                        out.push(Hall { mouth, into, floor_m: floor });
                        made += 1;
                        break 'bearing;
                    }
                    t += 0.25;
                }
            }
        }
    }
    out
}
