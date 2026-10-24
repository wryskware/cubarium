//! Stack: per column a ground height and up to [`K`] overhanging slabs, built from the
//! composition as 2-D fields; then the area-share table, the spring course and the arch,
//! which read the finished field.
use super::StackRecipe;
use super::compose::{Composition, Mass, extent, wrapd};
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
/// reaching `min(-inset, lip_m)` past the boundary. `roll` lifts the treads up the stack.
/// Inside a ramp corridor (`ramp = Some(grade)`) every riser is graded instead, centred on
/// its boundary, and no lip forms.
#[allow(clippy::too_many_arguments)]
pub fn stack_law(
    sdf: f64,
    base: f64,
    storeys: &[f64],
    insets: &[f64],
    run: f64,
    roll: f64,
    ramp: Option<f64>,
    lip_m: f64,
    lip_thickness: f64,
) -> Law {
    let n = storeys.len();
    let (mut a, mut h, mut top) = (0.0, base, base);
    let mut law = Law::default();
    let mut any = false;
    for k in 0..n {
        if k > 0 {
            a += insets[k].max(0.0);
        }
        let d = -(sdf + a);
        let lip = ramp.is_none() && k > 0 && insets[k] < 0.0;
        let rise = match ramp {
            Some(grade) => {
                let rr = storeys[k] / grade;
                ((d + 0.5 * rr) / rr).clamp(0.0, 1.0)
            }
            None if lip || run <= 1e-9 => f64::from(u8::from(d >= 0.0)),
            None => smoothstep(0.0, run, d),
        };
        top += storeys[k];
        h += (storeys[k] + roll / n as f64) * rise;
        any |= rise > 0.0;
        if rise >= 1.0 {
            law.done = k + 1;
        }
        if lip && lip_m > 0.0 {
            let reach = (-insets[k]).min(lip_m);
            if d >= -reach && d < 0.0 {
                let t = top + roll * (k + 1) as f64 / n as f64;
                law.lip = Some([t - lip_thickness, t]);
            }
        }
    }
    if sdf < 0.0 || (ramp.is_some() && any) {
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
    /// Top of the ground under any slab, m.
    pub ground: Vec<f64>,
    /// Up to [`K`] slabs `[bottom, top]` per column, m; `bottom >= top` is empty.
    pub slabs: Vec<[[f64; 2]; K]>,
    /// The mass standing highest at each column (`u16::MAX` for lowland and lake).
    pub mass_of: Vec<u16>,
    /// Storeys fully risen at each column of that mass.
    pub done: Vec<u8>,
    pub spire: Vec<bool>,
    /// No lip, undercut, hall or arch here: ramp corridors, the spring channel, the arch.
    pub protect: Vec<bool>,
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
            self.ground[col] = self.ground[col].max(top);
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

fn lowland_at(r: &StackRecipe, comp: &Composition, g: &Geo, p: [f64; 2]) -> (f64, f64, usize) {
    let (sdf, lake) = nearest_lake(comp, g, p);
    let relief = r.lowland_relief_m * g.plane.noise(p[0], p[1], r.lowland_wavelength_m, comp.lowland_seed);
    (lowland(r, sdf) + relief, sdf, lake)
}

struct MassFields {
    storeys: [f64; 6],
    insets: [f64; 6],
    run: f64,
    roll: f64,
}

fn mass_fields(r: &StackRecipe, g: &Geo, m: &Mass, p: [f64; 2]) -> MassFields {
    let mut f = MassFields { storeys: [0.0; 6], insets: [0.0; 6], run: 0.0, roll: 0.0 };
    for k in 0..m.storeys.len() {
        let s = m.seed ^ ((k as u64 + 1) << 20);
        f.storeys[k] = m.storeys[k] * (1.0 + r.storey_drift * g.plane.noise(p[0], p[1], r.storey_drift_wavelength_m, s ^ 1));
        if k > 0 {
            f.insets[k] = m.insets[k] + r.inset_swing_m * g.plane.noise(p[0], p[1], r.inset_wavelength_m, s ^ 2);
        }
    }
    let u = 0.5 + 0.5 * g.plane.noise(p[0], p[1], r.riser_wavelength_m, m.seed ^ 0x51).clamp(-1.0, 1.0);
    f.run = r.riser_run_m[0] + (r.riser_run_m[1] - r.riser_run_m[0]) * u;
    f.roll = r.tread_roll_m * g.plane.noise(p[0], p[1], r.tread_roll_wavelength_m, m.seed ^ 0x52);
    f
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
            for j in 0..16i32 {
                let k = if j % 2 == 0 { j / 2 } else { -(j / 2 + 1) };
                let a = m.ramp_bearing + f64::from(k) * std::f64::consts::TAU / 16.0;
                let u = [a.cos(), a.sin()];
                let mut t = 0.0;
                let mut clear = f64::INFINITY;
                let inside = |q: [f64; 2]| m.blob.sdf(g.plane, g.extent, q).max(r.lake_margin_m - nearest_lake(comp, g, q).0) < 0.0;
                while t < m.blob.reach() && inside(g.at(m.blob.centre, u, t)) {
                    clear = clear.min(others(g.at(m.blob.centre, u, t)));
                    t += 0.5;
                }
                let foot = g.at(m.blob.centre, u, t + 0.5 * rr0 + 0.75);
                let (low, lake, _) = lowland_at(r, comp, g, foot);
                let clear = clear.min(others(foot));
                let ok = lake > 1.0 && clear > 0.5 && low >= m.base_m - 0.4 && low > dry;
                if ok {
                    return u;
                }
                let score = lake.min(3.0) + clear.min(3.0) - 4.0 * (m.base_m - 0.4 - low).max(0.0) - 4.0 * (dry - low).max(0.0);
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
    let ramp_ext = r.storey_m[1] / r.ramp_grade * 0.5 + 1.0;
    let mut cells = vec![Cell::default(); n];
    par_rows(&mut cells, g.w, |z, row| {
        for (x, out) in row.iter_mut().enumerate() {
            let p = g.local(z * g.w + x);
            let (low, lsdf, lake) = lowland_at(r, comp, &g, p);
            let mut cell = Cell { ground: low, mass: u16::MAX, lake: if lsdf < 0.0 { lake as u8 } else { u8::MAX }, ..Cell::default() };
            let mut lip: Option<[f64; 2]> = None;
            for (i, m) in comp.masses.iter().enumerate() {
                let dd = g.delta(m.blob.centre, p);
                if dd[0].hypot(dd[1]) > m.blob.reach() + ramp_ext {
                    continue;
                }
                let s0 = m.blob.sdf(g.plane, g.extent, p).max(r.lake_margin_m - lsdf);
                let u = ramps[i];
                let along = dd[0] * u[0] + dd[1] * u[1];
                let lat = (dd[0] * u[1] - dd[1] * u[0]).abs();
                let in_corr = along > 0.0 && lat < half_w && s0 < ramp_ext;
                let near_corr = along > -1.0 && lat < half_w + 1.0 && s0 < ramp_ext + 1.0;
                cell.corridor |= near_corr;
                if s0 >= 0.0 && !in_corr {
                    continue;
                }
                let f = mass_fields(r, &g, m, p);
                let k = m.storeys.len();
                let law = stack_law(
                    s0,
                    m.base_m,
                    &f.storeys[..k],
                    &f.insets[..k],
                    f.run,
                    f.roll,
                    in_corr.then_some(r.ramp_grade),
                    if near_corr { 0.0 } else { r.lip_m },
                    r.lip_thickness_m,
                );
                if let Some(h) = law.height
                    && h > cell.ground
                {
                    cell.ground = h;
                    cell.mass = i as u16;
                    cell.done = law.done as u8;
                }
                if let Some(l) = law.lip
                    && lip.is_none_or(|q| l[1] > q[1])
                {
                    lip = Some(l);
                }
            }
            for s in &comp.spires {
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
        slabs: cells.iter().map(|q| [q.lip, [0.0; 2], [0.0; 2]]).collect(),
        mass_of: cells.iter().map(|q| q.mass).collect(),
        done: cells.iter().map(|q| q.done).collect(),
        spire: cells.iter().map(|q| q.spire).collect(),
        protect: cells.iter().map(|q| q.corridor).collect(),
        course: Vec::new(),
        channel: vec![false; n],
        lake_columns: Vec::new(),
        top_columns: vec![Vec::new(); comp.masses.len()],
        mass_top_m: vec![0.0; comp.masses.len()],
        ramps,
        lip_columns: cells.iter().filter(|q| q.lip[1] > q.lip[0]).count(),
        channel_cut_m3: 0.0,
    };
    for (i, q) in cells.iter().enumerate() {
        if q.mass != u16::MAX && !q.spire && usize::from(q.done) == comp.masses[q.mass as usize].storeys.len() {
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
                if f.ground[j] > b {
                    f.channel_cut_m3 += (f.ground[j] - b) * g.v * g.v;
                    f.ground[j] = b;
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

/// One thick anchored arch per cell, found on the finished field: a deck between two masses
/// at the lower of their high points, over a window at least `arch_window_m` clear standing
/// on dry ground, its soffit vaulted down into both abutments.
pub fn arch(f: &mut Field, c: &Config, r: &StackRecipe, comp: &Composition, table_m: f64) -> usize {
    let g = f.geo;
    let _ = c;
    let step = 0.5 * g.v;
    let mut made = 0;
    for cell in 0..comp.cells {
        let ids: Vec<usize> = (0..comp.masses.len()).filter(|&i| comp.masses[i].cell == cell).collect();
        // (score, start, u, sa, sb, deck top, clear)
        let mut best: Option<(f64, [f64; 2], [f64; 2], f64, f64, f64, f64)> = None;
        for (ia, &a) in ids.iter().enumerate() {
            for &b in &ids[ia + 1..] {
                let ca = comp.masses[a].blob.centre;
                let ab = g.delta(ca, comp.masses[b].blob.centre);
                let len = ab[0].hypot(ab[1]);
                if len < 2.0 * r.arch_span_m[0] {
                    continue;
                }
                let u = [ab[0] / len, ab[1] / len];
                let nrm = [-u[1], u[0]];
                for off in [-3.0, -1.5, 0.0, 1.5, 3.0] {
                    let start = g.at(ca, nrm, off);
                    let n = (len / step) as usize;
                    let cols: Vec<usize> = (0..=n).map(|k| g.col(g.at(start, u, k as f64 * step))).collect();
                    let hs: Vec<f64> = cols.iter().map(|&q| f.ground[q]).collect();
                    let first = (n as f64 * 0.4) as usize;
                    let last = (n as f64 * 0.6) as usize;
                    let ha = hs[..first].iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let hb = hs[last..].iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    // Decks from the lower of the two high points down, half a metre at a
                    // time: the masses come closest on their lower storeys.
                    let mut top = ha.min(hb);
                    while top >= table_m + r.dry_margin_m + r.arch_window_m + r.arch_deck_m {
                        let level = top;
                        top -= 0.5;
                        let Some(sa) = (0..n / 2).rev().find(|&k| hs[k] >= level) else { continue };
                        let Some(sb) = (n / 2..=n).find(|&k| hs[k] >= level) else { continue };
                        let span = (sb - sa) as f64 * step;
                        if span < r.arch_span_m[0] || span > r.arch_span_m[1] {
                            continue;
                        }
                        let q = (sb - sa) / 4;
                        let valley = hs[sa + q..=sb - q].iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        let clear = level - r.arch_deck_m - valley;
                        if clear < r.arch_window_m || cols[sa..=sb].iter().any(|&q| f.protect[q]) {
                            continue;
                        }
                        // Nothing protected under the deck.
                        let pa = g.at(start, u, sa as f64 * step);
                        if arch_footprint(&g, r, pa, u, span).iter().any(|&(j, _)| f.protect[j]) {
                            continue;
                        }
                        // A generous window, then a high deck, then a short span.
                        let score = clear.min(2.0 * r.arch_window_m) + 0.1 * level - 0.05 * span;
                        if best.is_none_or(|bst| score > bst.0) {
                            best = Some((score, start, u, sa as f64 * step, sb as f64 * step, level, clear));
                        }
                    }
                }
            }
        }
        let Some((_, start, u, ta, tb, top, clear)) = best else { continue };
        let pa = g.at(start, u, ta);
        let p = r.arch_vault_exponent;
        let under0 = top - r.arch_deck_m;
        let drop = (clear - 0.25).max(0.0);
        // Over water the soffit stays `dry_margin_m` above the table.
        let dry = table_m + r.dry_margin_m;
        for (j, vv) in arch_footprint(&g, r, pa, u, tb - ta) {
            let vault = 1.0 - (1.0 - vv.abs().powf(p)).max(0.0).powf(1.0 / p);
            let under = under0 - drop * vault;
            let under = if f.ground[j] < dry { under.max(dry) } else { under };
            f.add_slab(j, under, top);
            f.protect[j] = true;
        }
        made += 1;
    }
    made
}

/// The columns under an arch deck from `pa` along `u` for `len` metres, each with its
/// position `-1..1` along the span; the deck widens into both abutments.
fn arch_footprint(g: &Geo, r: &StackRecipe, pa: [f64; 2], u: [f64; 2], len: f64) -> Vec<(usize, f64)> {
    let mid = g.at(pa, u, 0.5 * len);
    let reach = ((0.5 * len + 0.5 * r.arch_width_m + r.arch_widen_m) / g.v).ceil() as i64;
    let centre = g.col(mid);
    let (cx, cz) = ((centre % g.w) as i64, (centre / g.w) as i64);
    let mut out = Vec::new();
    for dz in -reach..=reach {
        for dx in -reach..=reach {
            let j = ((cz + dz).rem_euclid(g.d as i64) * g.w as i64 + (cx + dx).rem_euclid(g.w as i64)) as usize;
            let rel = g.delta(pa, g.local(j));
            let t = (rel[0] * u[0] + rel[1] * u[1]) / len;
            if !(0.0..=1.0).contains(&t) {
                continue;
            }
            let lat = (rel[0] * u[1] - rel[1] * u[0]).abs();
            let vv = 2.0 * t - 1.0;
            if lat < 0.5 * r.arch_width_m + r.arch_widen_m * vv.powi(4) {
                out.push((j, vv));
            }
        }
    }
    out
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
