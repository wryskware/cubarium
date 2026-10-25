//! Stack: per column a ground height (and slabs, which only arches use) built from the
//! composition as 2-D fields; then the area-share table, the tarn and its fall, the arch and
//! the halls, which read the finished, weathered field.
//!
//! The dry land is one profile (Astra §4.1 steps 1 and 3): from the branched lowland, the
//! lake and its arms, it rises over a drifting reach to the crest the uplands set, and is cut
//! into terraces by the terrarium's own law ([`crate::terrarium::terrace`]): storey height,
//! level offset, tread climb and riser share all drift over the plane, so no level is one
//! height all round, a terrace followed round a mass climbs to the next or falls to the last,
//! and a riser is a cliff in one stretch and a steep slope in another. Every field is sampled
//! through a metre-scale warp of the plan, so risers break at the metre scale; anything finer
//! is left to the weathering (talus, gullies, worn lips).
use super::StackRecipe;
use super::compose::{Composition, extent, hash01, wrapd};
use crate::{Config, noise::Plane, noise::smoothstep};

/// Slabs a column may carry over its ground.
pub const K: usize = 3;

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

/// A drifting field over the plane, the terrarium's `ring_field` in two dimensions: two
/// scales of periodic noise mapped into `range`; a `contrast` over one pushes it toward its
/// ends (so a riser share is mostly a cliff or a slope, seldom between).
pub fn drift_field(plane: Plane, p: [f64; 2], range: [f64; 2], wavelength_m: f64, contrast: f64, seed: u64) -> f64 {
    let n = 0.75 * plane.noise(p[0], p[1], wavelength_m, seed) + 0.25 * plane.noise(p[0], p[1], wavelength_m / 2.5, seed ^ 1);
    let u = (0.5 + 0.5 * (contrast * n).clamp(-1.0, 1.0)).clamp(0.0, 1.0);
    let u = if contrast > 1.0 { u * u * (3.0 - 2.0 * u) } else { u };
    range[0] + (range[1] - range[0]) * u
}

/// The lowland under everything, m: the lake bed inside a lake; elsewhere the shore rising
/// away from the lake over `basin_reach_m` (so the arms climb as they leave it), plus a
/// beach where the land leaves the lowland.
pub fn lowland(r: &StackRecipe, lake_sdf: f64, lowland_sdf: f64) -> f64 {
    let shore = r.table_m - r.lake_shelf_m;
    if lake_sdf < 0.0 {
        shore - r.lake_depth_m * smoothstep(0.0, r.lake_deep_reach_m, -lake_sdf)
    } else {
        shore + r.basin_rise_m * smoothstep(0.0, r.basin_reach_m, lake_sdf) + r.beach_rise_m * smoothstep(0.0, r.beach_reach_m, lowland_sdf)
    }
}

/// The dry land's smooth profile before the terraces, m: from `floor` it rises to `crest`
/// over `reach` metres, starting `lead` metres out from the lowland's edge (a negative lead
/// stands the face out of the water). `profile` shapes the climb (1 straight; more keeps
/// the low terraces deep and crowds the high ones).
pub fn profile(floor: f64, crest: f64, lowland_sdf: f64, lead: f64, reach: f64, shape: f64) -> f64 {
    let t = ((lowland_sdf - lead) / reach.max(1e-9)).clamp(0.0, 1.0);
    floor + (crest - floor).max(0.0) * t.powf(shape)
}

/// Move `d` by a periodic multi-octave warp sampled at `p`.
fn warp(d: &mut [f64; 2], plane: Plane, p: [f64; 2], amp: f64, wavelength: f64, octaves: u32, seed: u64) {
    let (mut amp, mut wl) = (amp, wavelength);
    for o in 0..octaves {
        if amp <= 0.0 {
            break;
        }
        let s = seed ^ u64::from(o) << 40;
        d[0] += amp * plane.noise(p[0], p[1], wl, s);
        d[1] += amp * plane.noise(p[0], p[1], wl, s ^ 0x9E37_79B9);
        amp *= 0.5;
        wl *= 0.5;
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
    /// The upland whose massif stands at each column (`u16::MAX` on the lowland).
    pub mass_of: Vec<u16>,
    /// How sheer the land stands at each column, 0..1 (the uplands' sheerness blended by
    /// their footprints; 0 is the soft country): the weathering's caprock reads it.
    pub sheer: Vec<f64>,
    pub spire: Vec<bool>,
    /// No undercut, hall or arch here: the tarn, its spillway and the fall's channel, the arch.
    pub protect: Vec<bool>,
    /// Columns of the water course, the spillway's head first.
    pub course: Vec<usize>,
    /// The tarn and the course's columns (the course at its full width).
    pub channel: Vec<bool>,
    /// The deepest column of each lake.
    pub lake_columns: Vec<usize>,
    /// Each upland's top tread (within half a metre of its highest ground, spires excluded).
    pub top_columns: Vec<Vec<u32>>,
    pub mass_top_m: Vec<f64>,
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

/// One column of the stack before its final height: the lowland under it, the smooth
/// profile and the terrace law's fields there.
#[derive(Clone, Copy, Default)]
pub(super) struct Cell {
    pub(super) q: [f64; 2],
    pub(super) floor: f64,
    pub(super) h: f64,
    pub(super) phase: f64,
    pub(super) storey: f64,
    pub(super) tread: f64,
    pub(super) riser: f64,
    pub(super) roll: f64,
    pub(super) sheer: f64,
    /// The cap on the land here: `max_top_m`, rising toward a landmark's summit by its core
    /// weight (the highest of them).
    pub(super) cap: f64,
    pub(super) mass: u16,
    pub(super) lake: u8,
}

impl Cell {
    /// The terrace level the column has reached: the storeys it has fully climbed, plus one
    /// once it is on the riser to the next.
    pub(super) fn level(&self, foot: f64) -> i64 {
        let u = (self.h - foot - self.phase) / self.storey;
        let n = u.floor();
        n as i64 + i64::from(u - n > 1.0 - self.riser)
    }
}

/// **Small patches join the level round them.** Where the smooth profile only just pokes into
/// a level over a small patch, the terrace law makes a lone stump or cone, and where it only
/// just dips under one, a pit: things a monotone profile (the terrarium's, rising to its back
/// wall) never meets. From the highest level down, every connected patch (wrapped,
/// four-neighbour) of columns at or over a level covering less than `min_area` columns is
/// held under that level's riser; then from the lowest level up, every such patch under a
/// level is raised onto it. The lowland is one great patch under every level, so it stays.
/// Returns the columns moved.
pub(super) fn even_patches(cells: &mut [Cell], w: usize, d: usize, foot: f64, min_area: usize) -> usize {
    let n = cells.len();
    let top = cells.iter().map(|c| c.level(foot)).max().unwrap_or(0);
    let bottom = cells.iter().map(|c| c.level(foot)).min().unwrap_or(0);
    let mut moved = 0;
    let mut seen = vec![false; n];
    let mut patch = Vec::new();
    let mut stack = Vec::new();
    // `over`: patches at or over `level` (stumps) or under it (pits).
    let mut pass = |cells: &mut [Cell], level: i64, over: bool| {
        let inside = |c: &Cell| (c.level(foot) >= level) == over;
        seen.iter_mut().for_each(|s| *s = false);
        for start in 0..n {
            if seen[start] || !inside(&cells[start]) {
                continue;
            }
            patch.clear();
            seen[start] = true;
            stack.push(start);
            while let Some(i) = stack.pop() {
                patch.push(i);
                let (x, z) = (i % w, i / w);
                for j in [z * w + (x + 1) % w, z * w + (x + w - 1) % w, ((z + 1) % d) * w + x, ((z + d - 1) % d) * w + x] {
                    if !seen[j] && inside(&cells[j]) {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
            if patch.len() < min_area {
                for &i in &patch {
                    let c = &mut cells[i];
                    // A stump goes under the riser up to `level` (the tread below); a pit
                    // comes up onto the tread of `level`.
                    if over {
                        c.h = c.h.min(foot + c.phase + c.storey * (level as f64 - c.riser) - 1e-6);
                    } else {
                        c.h = c.h.max(foot + c.phase + c.storey * level as f64 + 1e-6);
                    }
                }
                moved += patch.len();
            }
        }
    };
    for level in (bottom + 1..=top).rev() {
        pass(cells, level, true);
    }
    for level in bottom + 1..=top {
        pass(cells, level, false);
    }
    moved
}

pub fn build(c: &Config, r: &StackRecipe, comp: &Composition, origin: [f64; 2]) -> Field {
    let g = Geo::new(c, origin);
    let n = g.w * g.d;
    let plane = g.plane;
    let ceiling = (c.height as f64 - 3.0) * c.voxel_m;
    let foot = r.table_m + r.mass_foot_m;
    let s = comp.field_seed;
    // The level offset drifts through `drift` of a mean storey either way: past half a
    // storey a terrace followed round a mass meets the next one up.
    let drift = 0.5 * (r.storey_m[0] + r.storey_m[1]) * r.drift;
    let mut cells = vec![Cell::default(); n];
    par_rows(&mut cells, g.w, |z, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let p = g.local(z * g.w + x);
            // Every field is read at `q`, the plan warped at the metre scale.
            let mut d = [0.0; 2];
            warp(&mut d, plane, p, r.plan_warp_m, r.plan_warp_wavelength_m, r.plan_warp_octaves, s ^ 0x5750);
            let q = [(p[0] + d[0]).rem_euclid(g.extent[0]), (p[1] + d[1]).rem_euclid(g.extent[1])];
            let (s_lake, lake) = comp
                .lakes
                .iter()
                .enumerate()
                .map(|(k, l)| (l.blob.sdf(plane, g.extent, q), k))
                .fold((f64::INFINITY, 0), |a, b| if b.0 < a.0 { b } else { a });
            let s_arm = comp.arms.iter().map(|a| a.sdf(plane, g.extent, q)).fold(f64::INFINITY, f64::min);
            let s_low = s_lake.min(s_arm);
            let mut floor = lowland(r, s_lake, s_low);
            if s_lake >= 0.0 {
                floor += r.lowland_relief_m
                    * plane.noise(q[0], q[1], r.lowland_relief_wavelength_m, s ^ 0x4c52)
                    * smoothstep(0.0, r.beach_reach_m, s_lake);
            }
            // The crest the uplands set: the highest of them here, the crest floor between.
            // A low shoulder (crest under the floor) pulls the crest down over its footprint
            // as far as no taller upland stands there. Sheerness is the uplands' own,
            // blended by footprint weight; open land between them leans to the soft.
            let mut crest = r.crest_floor_m;
            let mut best = (0.0f64, u16::MAX);
            let (mut w_tall, mut pull) = (0.0f64, 0.0f64);
            let (mut sheer_w, mut weight) = (0.0f64, 0.0f64);
            let mut cap = r.max_top_m;
            for (i, up) in comp.uplands.iter().enumerate() {
                let dd = g.delta(up.blob.centre, q);
                if dd[0].hypot(dd[1]) > up.blob.reach() + r.upland_soft_m {
                    continue;
                }
                let sdf = up.blob.sdf(plane, g.extent, q);
                let w = 1.0 - smoothstep(-r.upland_soft_m, r.upland_soft_m, sdf);
                // A landmark's core rises over the crest round 4 drew; its rim stays.
                let core = up.core_weight(r, sdf);
                if up.crest_m >= r.crest_floor_m || up.landmark {
                    crest = crest.max(r.crest_floor_m + (up.crest_m - r.crest_floor_m).max(0.0) * w + up.rise_m * core);
                    w_tall = w_tall.max(w);
                } else {
                    pull = pull.max((r.crest_floor_m - up.crest_m) * w);
                }
                if up.landmark {
                    cap = cap.max(r.max_top_m + (up.summit_m - r.max_top_m) * core);
                }
                sheer_w += w * up.sheer;
                weight += w;
                if w > best.0 {
                    best = (w, i as u16);
                }
            }
            crest -= pull * (1.0 - w_tall);
            crest += r.crest_relief_m * plane.noise(q[0], q[1], r.crest_relief_wavelength_m, s ^ 0x4352);
            let sheer = (sheer_w / (weight + r.sheer_open_weight).max(1e-9)).clamp(0.0, 1.0);
            let lerp = |at_sheer: f64| 1.0 + (at_sheer - 1.0) * sheer;
            let reach = drift_field(plane, q, r.reach_m, r.reach_wavelength_m, 1.0, s ^ 0x5245) * lerp(r.sheer_reach_scale);
            let lead = drift_field(plane, q, r.lead_m, r.lead_wavelength_m, 1.0, s ^ 0x4c45);
            // The terrarium's terrace law's four fields, drifting over the plane.
            *out = Cell {
                q,
                floor,
                h: profile(floor, crest, s_low, lead, reach, r.profile),
                phase: drift_field(plane, q, [-drift, drift], r.drift_wavelength_m, 1.0, s ^ 0x50),
                storey: (drift_field(plane, q, r.storey_m, r.storey_wavelength_m, 1.0, s ^ 0x53) * lerp(r.sheer_storey_scale))
                    .max(4.0 * g.v),
                tread: drift_field(plane, q, r.tread, r.texture_wavelength_m, 1.0, s ^ 0x54),
                riser: drift_field(plane, q, r.riser, r.texture_wavelength_m, r.riser_contrast, s ^ 0x52) * lerp(r.sheer_riser_scale),
                roll: r.roll_m * plane.noise(q[0], q[1], r.roll_wavelength_m, s ^ 0x524f),
                sheer,
                cap,
                mass: best.1,
                lake: if s_lake < 0.0 { lake as u8 } else { u8::MAX },
            };
        }
    });
    let min_area = (r.min_tread_m2 / (g.v * g.v)).ceil() as usize;
    even_patches(&mut cells, g.w, g.d, foot, min_area);
    let mut ground = vec![0.0; n];
    let mut mass_of = vec![u16::MAX; n];
    let mut spire = vec![false; n];
    for (i, cell) in cells.iter().enumerate() {
        let mut top = crate::terrarium::terrace(cell.h, foot, cell.phase, cell.storey, cell.tread, cell.riser);
        if top > cell.floor + g.v {
            top += cell.roll;
        }
        if top > cell.floor + 0.25 {
            mass_of[i] = cell.mass;
        }
        let mut h = top.max(cell.floor).min(cell.cap);
        for sp in &comp.spires {
            let dd = g.delta(sp.centre, cell.q);
            let dist = dd[0].hypot(dd[1]);
            if dist > sp.radius * 1.3 {
                continue;
            }
            let a = dd[1].atan2(dd[0]);
            let rr = dist / (sp.radius * (1.0 + 0.18 * (3.0 * a + sp.phase).sin() + 0.1 * (5.0 * a + 2.0 * sp.phase).sin()));
            if rr < 1.0 && sp.top_m > h {
                let up = h + (sp.top_m - h) * (1.0 - rr.powi(3)).max(0.0).powf(0.35);
                if up > h {
                    h = up;
                    spire[i] = true;
                }
            }
        }
        ground[i] = h.min(ceiling);
    }
    let ups = comp.uplands.len();
    let mut f = Field {
        geo: g,
        ground,
        loose: vec![0.0; n],
        slabs: vec![[[0.0; 2]; K]; n],
        mass_of,
        sheer: cells.iter().map(|c| c.sheer).collect(),
        spire,
        protect: vec![false; n],
        course: Vec::new(),
        channel: vec![false; n],
        lake_columns: Vec::new(),
        top_columns: vec![Vec::new(); ups],
        mass_top_m: vec![0.0; ups],
        channel_cut_m3: 0.0,
    };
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

/// Each upland's top: its highest ground (spires excluded) and the columns within half a
/// metre of it, for the route readout. Read from the finished (weathered) field.
pub fn upland_tops(f: &mut Field) {
    let ups = f.mass_top_m.len();
    let mut top = vec![f64::NEG_INFINITY; ups];
    for i in 0..f.ground.len() {
        let m = usize::from(f.mass_of[i]);
        if m < ups && !f.spire[i] {
            top[m] = top[m].max(f.ground[i]);
        }
    }
    let mut cols = vec![Vec::new(); ups];
    for i in 0..f.ground.len() {
        let m = usize::from(f.mass_of[i]);
        if m < ups && !f.spire[i] && f.ground[i] >= top[m] - 0.5 {
            cols[m].push(i as u32);
        }
    }
    f.mass_top_m = top.into_iter().map(|t| t.max(0.0)).collect();
    f.top_columns = cols;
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

/// The tarn on an upland's tread and the fall it spills over: a bowl dug into a tread near
/// its edge and a spillway cut through its rim to the lip, its bed the tarn's sill. Water the
/// tarn takes in (its own feed, the spring, the rain) tops the sill, runs to the lip and
/// falls down the face; a channel carries it on over the treads below into the lake.
#[derive(Clone, Debug, PartialEq)]
pub struct Tarn {
    /// Centre, local m, and the unit bearing toward the fall.
    pub centre: [f64; 2],
    pub u: [f64; 2],
    /// Nominal bowl radius, m (the outline is lobed round it, up to a fifth either way).
    pub radius: f64,
    pub phase: [f64; 2],
    /// The bowl's floor and the sill (the spillway's bed: the water's surface), m.
    pub floor_m: f64,
    pub sill_m: f64,
    /// The lip, m along `u` from the centre: where the ground first falls away under the sill.
    pub lip_t: f64,
    /// The sill over the area-share table, and the largest drop over `fall_sheer_run_m`
    /// along the fall, m.
    pub drop_m: f64,
    pub sheer_m: f64,
}

impl Tarn {
    /// Most the lobed outline reaches past the nominal radius, as a share of it.
    pub const LOBES: f64 = 0.2;

    /// The bowl's outline radius on bearing `a`, m.
    pub fn radius_at(&self, a: f64) -> f64 {
        self.radius * (1.0 + 0.12 * (3.0 * a + self.phase[0]).sin() + 0.08 * (5.0 * a + self.phase[1]).sin())
    }

    /// The bowl's ground at `rel` m from the centre, inside its outline: the floor in the
    /// middle, rising to the rim's height at the outline. `None` outside.
    pub fn bowl(&self, r: &StackRecipe, rel: [f64; 2]) -> Option<f64> {
        let rho = rel[0].hypot(rel[1]) / self.radius_at(rel[1].atan2(rel[0]));
        (rho < 1.0).then(|| self.floor_m + (self.sill_m + r.tarn_freeboard_m - self.floor_m) * smoothstep(0.55, 1.0, rho))
    }
}

/// The best tarn site on the weathered field, if any. Candidates every `tarn_search_m` on
/// the massif at least `tarn_min_height_m` over the table; the rim ring (from the outline's
/// furthest reach out `tarn_rim_m`) must stand within `tarn_relief_m` of level, and the sill
/// is its lowest point less the freeboard. On each of sixteen bearings the lip must come
/// within `spill_max_m` past the ring, and from it the ground must fall to the water within
/// `fall_reach_m`, never back up to the sill. The score: the drop from sill to table, plus
/// `fall_sheer_weight` times the sheerest drop, less `spill_cost` per metre of spillway and
/// `fall_run_cost` per metre from lip to water. No site is on an upland `barred` names
/// (indexed by upland; the landmarks, so the tarn stays where round 4 put it).
pub fn find_tarn(f: &Field, r: &StackRecipe, table_m: f64, barred: &[bool]) -> Option<Tarn> {
    use std::f64::consts::TAU;
    let g = f.geo;
    let v = g.v;
    let wet = |h: f64| (h / v).round() * v < table_m - 1e-9;
    let at = |p: [f64; 2]| f.ground[g.col(p)];
    let step = ((r.tarn_search_m / v).round() as usize).max(1);
    let outer = r.tarn_radius_m * (1.0 + Tarn::LOBES);
    let ring: Vec<[f64; 2]> = (0..48)
        .flat_map(|k| {
            let a = k as f64 * TAU / 48.0;
            [0.0, 0.5, 1.0].map(move |s| {
                let rr = outer + s * r.tarn_rim_m;
                [rr * a.cos(), rr * a.sin()]
            })
        })
        .collect();
    let run = ((r.fall_sheer_run_m / v).round() as usize).max(1);
    let mut best: Option<(f64, Tarn)> = None;
    for z in (0..g.d).step_by(step) {
        for x in (0..g.w).step_by(step) {
            let col = z * g.w + x;
            if f.spire[col]
                || f.mass_of[col] == u16::MAX
                || barred.get(usize::from(f.mass_of[col])).copied().unwrap_or(false)
                || f.ground[col] < table_m + r.tarn_min_height_m
            {
                continue;
            }
            let c = g.local(col);
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for o in &ring {
                let h = at([c[0] + o[0], c[1] + o[1]]);
                lo = lo.min(h);
                hi = hi.max(h);
            }
            if hi - lo > r.tarn_relief_m {
                continue;
            }
            let sill = lo - r.tarn_freeboard_m;
            if sill < table_m + r.tarn_min_height_m {
                continue;
            }
            for k in 0..16 {
                let a = k as f64 * TAU / 16.0;
                let u = [a.cos(), a.sin()];
                let mut t = outer + r.tarn_rim_m;
                let mut lip = None;
                while t <= outer + r.tarn_rim_m + r.spill_max_m {
                    if at(g.at(c, u, t)) < sill - 0.25 {
                        lip = Some(t);
                        break;
                    }
                    t += v;
                }
                let Some(lip) = lip else { continue };
                let mut hs = vec![sill];
                let (mut ok, mut reached) = (true, false);
                while t <= lip + r.fall_reach_m {
                    let h = at(g.at(c, u, t));
                    if h > sill - 0.25 {
                        ok = false;
                        break;
                    }
                    hs.push(h);
                    if wet(h) {
                        reached = true;
                        break;
                    }
                    t += v;
                }
                if !ok || !reached {
                    continue;
                }
                let sheer = (0..hs.len()).map(|j| hs[j] - hs[(j + run).min(hs.len() - 1)]).fold(0.0, f64::max);
                let score = (sill - table_m) + r.fall_sheer_weight * sheer - r.spill_cost * (lip - outer) - r.fall_run_cost * (t - lip);
                if best.as_ref().is_none_or(|b| score > b.0) {
                    let phase = [crate::mix(col as u64 ^ 0x5441) as f64 / u64::MAX as f64 * TAU, crate::mix(col as u64 ^ 0x524e) as f64 / u64::MAX as f64 * TAU];
                    best = Some((
                        score,
                        Tarn {
                            centre: c,
                            u,
                            radius: r.tarn_radius_m,
                            phase,
                            floor_m: sill - r.tarn_depth_m,
                            sill_m: sill,
                            lip_t: lip,
                            drop_m: sill - table_m,
                            sheer_m: sheer,
                        },
                    ));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// Dig the tarn and its spillway into the field: the bowl to its profile, the spillway (as
/// wide as `spill_width_m`) from the centre to the lip down to the sill. Every column it
/// touches keeps a rock bed and is protected; the spillway's columns, head first, start the
/// course.
pub fn lay_tarn(f: &mut Field, r: &StackRecipe, t: &Tarn) {
    let g = f.geo;
    let v = g.v;
    let reach = ((t.lip_t + r.spill_width_m + 1.0) / v).ceil() as i64;
    let centre = g.col(t.centre);
    let (cx, cz) = ((centre % g.w) as i64, (centre / g.w) as i64);
    let half = 0.5 * r.spill_width_m;
    for dz in -reach..=reach {
        for dx in -reach..=reach {
            let j = ((cz + dz).rem_euclid(g.d as i64) * g.w as i64 + (cx + dx).rem_euclid(g.w as i64)) as usize;
            let rel = g.delta(t.centre, g.local(j));
            let along = rel[0] * t.u[0] + rel[1] * t.u[1];
            let lat = (rel[0] * t.u[1] - rel[1] * t.u[0]).abs();
            let mut cut = t.bowl(r, rel);
            if (0.0..=t.lip_t - 0.5 * v).contains(&along) && lat <= half {
                cut = Some(cut.map_or(t.sill_m, |h| h.min(t.sill_m)));
            }
            if let Some(h) = cut {
                if f.ground[j] > h {
                    f.channel_cut_m3 += (f.ground[j] - h) * v * v;
                    f.ground[j] = h;
                }
                f.loose[j] = 0.0;
                f.slabs[j] = [[0.0; 2]; K];
                f.protect[j] = true;
                f.channel[j] = true;
            }
        }
    }
    // The course starts at the spillway's head on the outline and runs to the lip.
    let head = t.radius_at(t.u[1].atan2(t.u[0]));
    let mut s = head;
    while s < t.lip_t - 0.5 * v {
        let col = g.col(g.at(t.centre, t.u, s));
        if f.course.last() != Some(&col) {
            f.course.push(col);
        }
        s += 0.5 * v;
    }
}

/// The course from `t0` metres along `u` from `from` until a metre into the water, its
/// channel `spill_width_m` wide and cut `channel_depth_m` into the ground to a bed that never
/// climbs from `bed0`; slabs over it are cleared. Appended to the field's course.
pub fn fall_course(f: &mut Field, r: &StackRecipe, from: [f64; 2], u: [f64; 2], t0: f64, bed0: f64, table_m: f64) {
    let g = f.geo;
    let step = 0.5 * g.v;
    let wet = |h: f64| (h / g.v).round() * g.v < table_m - 1e-9;
    let mut samples: Vec<usize> = Vec::new();
    let mut t = t0;
    let mut after = None;
    let limit = t0 + g.extent[0].max(g.extent[1]);
    while t < limit {
        let col = g.col(g.at(from, u, t));
        if samples.last() != Some(&col) && f.course.last() != Some(&col) {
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
    let mut bed = bed0;
    let beds: Vec<f64> = samples
        .iter()
        .map(|&col| {
            bed = bed.min(f.ground[col] - r.channel_depth_m);
            bed
        })
        .collect();
    let half = 0.5 * r.spill_width_m;
    let reach = (half / g.v).ceil() as i64;
    let (w, d) = (g.w as i64, g.d as i64);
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
    let mut prev = f.course.last().copied();
    for &col in &samples {
        if let Some(a) = prev
            && f.ground[col] > f.ground[a]
        {
            f.channel_cut_m3 += (f.ground[col] - f.ground[a]) * g.v * g.v;
            f.ground[col] = f.ground[a];
        }
        prev = Some(col);
    }
    f.course.extend(samples);
}

/// One arch: a thick deck between two uplands at a level both reach, over an opening you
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
/// different pair, offset or level band), found on the worn field between two uplands: a deck
/// at a level both reach on the line between their centres, `arch_span_m` apart, with open ground
/// on both sides of the deck at the crown at least `arch_window_m` under the soffit, no tarn
/// or water course under the deck (the course only under its opening), and no more than
/// `arch_cut_m3` cut from the opening.
pub fn find_arches(f: &Field, r: &StackRecipe, comp: &Composition, table_m: f64) -> Vec<Vec<ArchSite>> {
    let g = f.geo;
    let step = 0.5 * g.v;
    let hw = 0.5 * r.arch_width_m;
    let mut out = Vec::new();
    // The tarn and its course may not lie under a pier; the course may run under the opening.
    let blocked = |col: usize| f.channel[col];
    for cell in 0..comp.cells {
        let ids: Vec<usize> = (0..comp.uplands.len()).filter(|&i| comp.uplands[i].cell == cell).collect();
        let mut ranked: Vec<(f64, ArchSite)> = Vec::new();
        for (ia, &a) in ids.iter().enumerate() {
            for &b in &ids[ia + 1..] {
                // Between the uplands' centres, across the lowland or saddle between them.
                let ca = comp.uplands[a].blob.centre;
                let ab = g.delta(ca, comp.uplands[b].blob.centre);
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
                            // A pier stops short of the tarn or its course but keeps half a
                            // metre past its abutment.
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
                                ok &= !f.channel[col] || under_ok;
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

/// Up to `halls` per cell, one per upland, tallest first: the first riser met walking out
/// from its centre that drops at least the hall's height plus its roof within half a
/// metre, onto dry ground, with rock over the whole hall and nothing protected in it.
pub fn hall_sites(f: &Field, c: &Config, r: &StackRecipe, comp: &Composition, table_m: f64) -> Vec<Hall> {
    let g = f.geo;
    let _ = c;
    let [hw, hh, hd] = r.hall_size_m;
    let need = hh + r.hall_roof_m;
    let mut out = Vec::new();
    for cell in 0..comp.cells {
        let mut ids: Vec<usize> = (0..comp.uplands.len()).filter(|&i| comp.uplands[i].cell == cell).collect();
        ids.sort_by(|&a, &b| comp.uplands[b].crest_m.total_cmp(&comp.uplands[a].crest_m).then(a.cmp(&b)));
        let mut made = 0;
        for &m in &ids {
            if made >= r.halls {
                break;
            }
            let mass = &comp.uplands[m];
            let start = mass.blob.yaw;
            'bearing: for j in 0..24 {
                let a = start + j as f64 * std::f64::consts::TAU / 24.0;
                let u = [a.cos(), a.sin()];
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
