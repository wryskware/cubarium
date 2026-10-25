//! Compose: the elements of each composition cell, in local metres on the torus.
//! Pure layout from the recipe and the layout stream; no field is sampled here.
//!
//! Astra's "drowned terrace country" (`design/7_Research/terrain-creative-astra-2026-10-23.md`
//! §4.1, step 1): broad, overlapping **uplands** over most of the dry land, and a **branched
//! lowland** between them, the lake and its **arms**, which holds the water as negative
//! space. An upland is only a crest height over a soft footprint: the stack lays the dry land
//! as one profile rising from the lowland to the crest field and cuts it into terraces by the
//! terrarium's law, so there are no separate objects standing on a plain.
use super::StackRecipe;
use crate::{Config, noise::Plane, terrain_plan::Streams};
use std::f64::consts::TAU;

/// `d` folded to the nearest periodic image, `-period/2..period/2`.
pub fn wrapd(d: f64, period: f64) -> f64 {
    d - period * (d / period).round()
}

/// A uniform hash of `(seed, a, b)` in `0..1`.
pub fn hash01(seed: u64, a: i64, b: i64) -> f64 {
    let h = crate::mix(seed ^ crate::mix((a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (b as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)));
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// An irregular periodic outline: a lobed ellipse under a multi-octave warp.
#[derive(Clone, Debug, PartialEq)]
pub struct Blob {
    /// Centre, local m.
    pub centre: [f64; 2],
    /// Major radius before lobes, m.
    pub radius: f64,
    /// Minor/major axis ratio.
    pub aspect: f64,
    pub yaw: f64,
    /// Lobe amplitude, fraction of the radius.
    pub lobes: f64,
    pub phases: [f64; 3],
    /// Warp amplitude of the first octave, m; each further octave has half the amplitude
    /// at half the wavelength.
    pub warp_m: f64,
    pub warp_wavelength_m: f64,
    pub warp_octaves: u32,
    pub seed: u64,
}

impl Blob {
    /// Approximate signed distance, m (negative inside), at local point `p` on a torus of
    /// `extent` metres. Distances across the minor axis are stretched by `1 / aspect`.
    pub fn sdf(&self, plane: Plane, extent: [f64; 2], p: [f64; 2]) -> f64 {
        let mut d = [wrapd(p[0] - self.centre[0], extent[0]), wrapd(p[1] - self.centre[1], extent[1])];
        warp(&mut d, plane, p, self.warp_m, self.warp_wavelength_m, self.warp_octaves, self.seed);
        let (s, c) = self.yaw.sin_cos();
        let u = c * d[0] + s * d[1];
        let v = (-s * d[0] + c * d[1]) / self.aspect;
        let a = v.atan2(u);
        let lobe = 0.6 * (2.0 * a + self.phases[0]).sin()
            + 0.4 * (3.0 * a + self.phases[1]).sin()
            + 0.25 * (5.0 * a + self.phases[2]).sin();
        u.hypot(v) - self.radius * (1.0 + self.lobes * lobe)
    }

    /// Furthest any point of the outline can lie from the centre, m.
    pub fn reach(&self) -> f64 {
        self.radius * (1.0 + 1.25 * self.lobes) + 2.0 * self.warp_m
    }
}

/// Move displacement `d` by a periodic multi-octave warp sampled at `p`.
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

#[derive(Clone, Debug, PartialEq)]
pub struct Lake {
    pub blob: Blob,
}

/// One arm of the branched lowland: a valley leaving its lake's centre along `bearing`,
/// bending by `bend` radians over its `length`, `width` wide at the lake and `taper` of
/// that at its head, its banks warped.
#[derive(Clone, Debug, PartialEq)]
pub struct Arm {
    pub from: [f64; 2],
    pub bearing: f64,
    pub length: f64,
    pub width: f64,
    pub taper: f64,
    pub bend: f64,
    pub warp_m: f64,
    pub warp_wavelength_m: f64,
    pub warp_octaves: u32,
    pub seed: u64,
}

impl Arm {
    /// Approximate signed distance to the valley, m (negative inside).
    pub fn sdf(&self, plane: Plane, extent: [f64; 2], p: [f64; 2]) -> f64 {
        let mut d = [wrapd(p[0] - self.from[0], extent[0]), wrapd(p[1] - self.from[1], extent[1])];
        warp(&mut d, plane, p, self.warp_m, self.warp_wavelength_m, self.warp_octaves, self.seed);
        let (s, c) = self.bearing.sin_cos();
        let along = c * d[0] + s * d[1];
        let lat = -s * d[0] + c * d[1];
        let len = self.length.max(1e-9);
        let t = along.clamp(0.0, len);
        // The axis bends away from the straight line by `bend` over the length (a parabola).
        let axis = 0.5 * self.bend * t * t / len;
        let half = 0.5 * self.width * (1.0 - (1.0 - self.taper) * t / len);
        let side = (lat - axis).abs() - half;
        if along > len { (along - len).hypot(side.max(0.0)) } else { side }
    }
}

/// A broad upland: a crest height over a soft, irregular footprint. Where several overlap
/// the highest crest wins; outside every footprint the land still rises to the recipe's
/// crest floor, so all the dry land takes part in the massing. A **low shoulder** (crest
/// under the crest floor) lowers the crest over its footprint where no taller upland stands.
#[derive(Clone, Debug, PartialEq)]
pub struct Upland {
    pub blob: Blob,
    /// Crest height, m above the floor.
    pub crest_m: f64,
    /// How sheer and blocky it stands, 0..1: 0 is the soft, rounded country (round 3's
    /// look), 1 steeper risers, taller storeys, a shorter climb and harder caps.
    pub sheer: f64,
    /// A landmark (round 5): its core rises `rise_m` over `crest_m` (the crest round 4
    /// drew), and its land is capped at `summit_m` there, drawn from `landmark_crest_m`.
    pub landmark: bool,
    /// A landmark's rise over its crest, m, full `landmark_core_m[1]` inside its outline
    /// and none within `landmark_core_m[0]` of it (0 for every other upland): enough that
    /// the profile, at the room the landmark has, clears its summit by a tall storey.
    pub rise_m: f64,
    /// A landmark's summit, m: the cap on its core's land, so its top tread stands there
    /// (0 for every other upland).
    pub summit_m: f64,
    /// Its composition cell.
    pub cell: usize,
    /// The other upland of its cell's arch gate (the pair either side of the first arm).
    pub gate: Option<usize>,
}

impl Upland {
    /// Its designed crest, m: a landmark's summit, the drawn crest for the rest.
    pub fn top_crest_m(&self) -> f64 {
        if self.landmark { self.summit_m } else { self.crest_m }
    }

    /// How much of a landmark's rise stands at outline distance `sdf` (negative inside), 0..1.
    pub fn core_weight(&self, r: &StackRecipe, sdf: f64) -> f64 {
        if self.landmark { 1.0 - crate::noise::smoothstep(-r.landmark_core_m[1], -r.landmark_core_m[0], sdf) } else { 0.0 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spire {
    pub centre: [f64; 2],
    pub radius: f64,
    pub top_m: f64,
    pub phase: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Composition {
    pub lakes: Vec<Lake>,
    pub arms: Vec<Arm>,
    pub uplands: Vec<Upland>,
    pub spires: Vec<Spire>,
    pub cells: usize,
    /// Field stream of the terrace law's drifting fields, the profile's reach and lead, and
    /// the crest's relief.
    pub field_seed: u64,
}

impl Composition {
    /// The tallest upland of cell 0 by the crest round 4 drew (a landmark's rise left out,
    /// so the plan's spring and the fallback fall are where they were).
    pub fn tallest(&self) -> usize {
        (0..self.uplands.len())
            .filter(|&i| self.uplands[i].cell == 0)
            .max_by(|&a, &b| self.uplands[a].crest_m.total_cmp(&self.uplands[b].crest_m).then(b.cmp(&a)))
            .unwrap_or(0)
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        crate::mix(self.0)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn range(&mut self, r: [f64; 2]) -> f64 {
        r[0] + (r[1] - r[0]) * self.unit()
    }
    fn phases(&mut self) -> [f64; 3] {
        [self.range([0.0, TAU]), self.range([0.0, TAU]), self.range([0.0, TAU])]
    }
}

pub fn extent(c: &Config) -> [f64; 2] {
    [c.width as f64 * c.voxel_m, c.depth as f64 * c.voxel_m]
}

/// How much of a landmark's rise its land can climb to, 0..1, over a summit's worth of
/// ground: on a 1 m grid over its footprint, its core weight ([`Upland::core_weight`], were
/// it a landmark) times the share of the profile reached at that distance from the lowland
/// (`lakes` and `arms`), taken at the profile's longest lead and reach (scaled by the
/// upland's own sheerness); the value a twice-`min_tread_m2` patch of the best of them
/// holds. The plan's metre-scale warp is left out: an estimate, on the low side, to rank the
/// landmarks and aim their rise by.
fn room(r: &StackRecipe, plane: Plane, ext: [f64; 2], up: &Upland, lakes: &[Lake], arms: &[Arm]) -> f64 {
    let reach = r.reach_m[1] * (1.0 + (r.sheer_reach_scale - 1.0) * up.sheer);
    let lead = r.lead_m[1];
    let steps = (up.blob.reach() + r.upland_soft_m).ceil() as i64;
    let mut vals = Vec::new();
    for a in -steps..=steps {
        for b in -steps..=steps {
            let p = [(up.blob.centre[0] + a as f64).rem_euclid(ext[0]), (up.blob.centre[1] + b as f64).rem_euclid(ext[1])];
            let w = 1.0 - crate::noise::smoothstep(-r.landmark_core_m[1], -r.landmark_core_m[0], up.blob.sdf(plane, ext, p));
            if w <= 0.0 {
                continue;
            }
            let low = lakes
                .iter()
                .map(|l| l.blob.sdf(plane, ext, p))
                .chain(arms.iter().map(|arm| arm.sdf(plane, ext, p)))
                .fold(f64::INFINITY, f64::min);
            vals.push(w * ((low - lead) / reach.max(1e-9)).clamp(0.0, 1.0).powf(r.profile));
        }
    }
    vals.sort_by(|a, b| b.total_cmp(a));
    let rank = (2.0 * r.min_tread_m2).ceil() as usize;
    vals.get(rank.min(vals.len().saturating_sub(1))).copied().unwrap_or(0.0)
}

pub fn compose(c: &Config, r: &StackRecipe, streams: &Streams) -> Composition {
    compose_sparing(c, r, streams, &[])
}

/// [`compose`], with the uplands `spare` (indices into the composition's uplands) never
/// drawn as landmarks: [`super::prepare`] spares the upland round 4's tarn stood on.
pub fn compose_sparing(c: &Config, r: &StackRecipe, streams: &Streams, spare: &[usize]) -> Composition {
    let ext = extent(c);
    let [nx, nz] = r.cells(c);
    let cell = [ext[0] / nx as f64, ext[1] / nz as f64];
    let mut rng = Rng(crate::mix(c.seed ^ streams.layout ^ 0x5354_4143_4b00));
    let field_seed = c.seed ^ streams.detail;
    let mut lakes = Vec::new();
    let mut arms = Vec::new();
    let mut uplands: Vec<Upland> = Vec::new();
    let mut spires = Vec::new();
    for k in 0..nx * nz {
        let (cx, cz) = (k % nx, k / nx);
        let centre = [
            ((cx as f64 + 0.5) * cell[0] + rng.range([-1.0, 1.0]) * r.lake_jitter_m).rem_euclid(ext[0]),
            ((cz as f64 + 0.5) * cell[1] + rng.range([-1.0, 1.0]) * r.lake_jitter_m).rem_euclid(ext[1]),
        ];
        let lake = Blob {
            centre,
            radius: rng.range(r.lake_radius_m),
            aspect: rng.range(r.lake_aspect),
            yaw: rng.range([0.0, TAU]),
            lobes: r.lake_lobes,
            phases: rng.phases(),
            warp_m: r.lake_warp_m,
            warp_wavelength_m: r.lake_warp_wavelength_m,
            warp_octaves: r.warp_octaves,
            seed: crate::mix(field_seed ^ 0x4c41_4b45 ^ k as u64),
        };
        let lake_r = lake.radius;
        lakes.push(Lake { blob: lake });
        // The uplands round the lake: the first two (the arch's gate) closer than the rest,
        // the others spread evenly round the remainder of the ring.
        let first = uplands.len();
        let n = r.uplands.max(1);
        let ang0 = rng.range([0.0, TAU]);
        let even = TAU / n as f64;
        let gate = if n > 1 { even * r.arch_gate_share } else { even };
        let rest = if n > 1 { (TAU - gate) / (n - 1) as f64 } else { even };
        let mut angles = Vec::new();
        // The high accents are drawn among the uplands, never both of the gate.
        let accents: Vec<usize> = {
            let mut order: Vec<usize> = (0..n as usize).collect();
            for i in (1..order.len()).rev() {
                let j = (rng.next() % (i as u64 + 1)) as usize;
                order.swap(i, j);
            }
            let mut picked: Vec<usize> = Vec::new();
            for &i in &order {
                if picked.len() >= r.accents as usize {
                    break;
                }
                if i < 2 && picked.iter().any(|&p| p < 2) {
                    continue;
                }
                picked.push(i);
            }
            picked
        };
        // The low shoulders: drawn by hash (the layout stream is left as it was) among the
        // uplands that are neither accents nor the arch's gate.
        let low: Vec<usize> = {
            let salt = crate::mix(field_seed ^ 0x4c4f_5753);
            let mut free: Vec<usize> = (0..n as usize).filter(|&i| i >= 2 && !accents.contains(&i)).collect();
            free.sort_by(|&a, &b| hash01(salt, k as i64, a as i64).total_cmp(&hash01(salt, k as i64, b as i64)).then(a.cmp(&b)));
            free.truncate(r.low_shoulders as usize);
            free
        };
        // Sheerness per upland: the cell's other uplands (the masses over the crest floor)
        // in a hashed order take evenly spaced ranks pushed toward the ends, so every cell
        // has a mass at `sheer_spread[0]` (the soft country), one at `sheer_spread[1]` and
        // the rest between; a low shoulder draws its own within the spread.
        let sheer: Vec<f64> = {
            let salt = crate::mix(field_seed ^ 0x5348_4552);
            let spread = |t: f64| r.sheer_spread[0] + (r.sheer_spread[1] - r.sheer_spread[0]) * t * t * (3.0 - 2.0 * t);
            let mut order: Vec<usize> = (0..n as usize).filter(|i| !low.contains(i)).collect();
            order.sort_by(|&a, &b| hash01(salt, k as i64, a as i64).total_cmp(&hash01(salt, k as i64, b as i64)).then(a.cmp(&b)));
            let mut out: Vec<f64> = (0..n as usize).map(|i| spread(hash01(salt ^ 0x4c4f, k as i64, i as i64))).collect();
            let m = order.len();
            for (rank, &i) in order.iter().enumerate() {
                out[i] = spread(if m > 1 { rank as f64 / (m - 1) as f64 } else { 0.0 });
            }
            out
        };
        for i in 0..n {
            let slot = if i == 0 { 0.0 } else { gate + (i - 1) as f64 * rest };
            let jitter = if i < 2 { 0.25 } else { 1.0 } * rng.range([-1.0, 1.0]) * r.upland_angle_jitter_rad;
            let a = ang0 + slot + jitter;
            angles.push(a);
            let d = lake_r + rng.range(r.upland_distance_m);
            // One draw whichever the class, so the layout stream (and every lake and arm
            // after it) is the same as before the low shoulders.
            let crest = if accents.contains(&(i as usize)) {
                rng.range(r.accent_crest_m)
            } else if low.contains(&(i as usize)) {
                rng.range(r.low_crest_m)
            } else {
                rng.range(r.shoulder_crest_m)
            };
            let seed = crate::mix(field_seed ^ 0x5550_4c44 ^ ((k as u64) << 8 | u64::from(i)));
            uplands.push(Upland {
                blob: Blob {
                    centre: [(centre[0] + d * a.cos()).rem_euclid(ext[0]), (centre[1] + d * a.sin()).rem_euclid(ext[1])],
                    radius: rng.range(r.upland_radius_m),
                    aspect: rng.range(r.upland_aspect),
                    yaw: rng.range([0.0, TAU]),
                    lobes: r.upland_lobes,
                    phases: rng.phases(),
                    warp_m: r.upland_warp_m,
                    warp_wavelength_m: r.upland_warp_wavelength_m,
                    warp_octaves: r.warp_octaves,
                    seed,
                },
                crest_m: crest.min(r.max_top_m),
                sheer: sheer[i as usize],
                landmark: false,
                rise_m: 0.0,
                summit_m: 0.0,
                cell: k,
                gate: match (i, n > 1) {
                    (0, true) => Some(first + 1),
                    (1, true) => Some(first),
                    _ => None,
                },
            });
        }
        // The arms leave the lake between neighbouring uplands: the first between the gate
        // pair, the rest at the widest remaining gaps.
        let mut gaps: Vec<(f64, f64)> = (0..n as usize)
            .map(|i| {
                let a = angles[i];
                let b = if i + 1 < n as usize { angles[i + 1] } else { angles[0] + TAU };
                (b - a, 0.5 * (a + b))
            })
            .collect();
        let gate_gap = gaps.remove(0);
        gaps.sort_by(|x, y| y.0.total_cmp(&x.0));
        let bearings = std::iter::once(gate_gap.1).chain(gaps.iter().map(|g| g.1)).take(r.arms as usize);
        for (j, b) in bearings.enumerate() {
            arms.push(Arm {
                from: centre,
                bearing: b + rng.range([-0.15, 0.15]),
                length: lake_r + rng.range(r.arm_length_m),
                width: rng.range(r.arm_width_m),
                taper: r.arm_taper,
                bend: rng.range([-1.0, 1.0]) * r.arm_bend_rad,
                warp_m: r.arm_warp_m,
                warp_wavelength_m: r.arm_warp_wavelength_m,
                warp_octaves: r.warp_octaves,
                seed: crate::mix(field_seed ^ 0x4152_4d00 ^ ((k as u64) << 8 | j as u64)),
            });
        }
        // The landmarks: a count drawn per cell within `landmarks`, then that many of the
        // uplands that are neither low shoulders nor the arch's gate (nor spared), those with the most
        // room to climb first (`room`, against the lowland laid so far), each with a hashed
        // summit. By hash and by the layout already drawn, so the layout stream (every lake,
        // arm and other upland) and the sheerness draw are as before.
        if r.landmarks[1] > 0 {
            let salt = crate::mix(field_seed ^ 0x4c41_4e44);
            let span = r.landmarks[1] - r.landmarks[0] + 1;
            let count = r.landmarks[0] + ((hash01(salt, k as i64, -1) * f64::from(span)) as u32).min(span - 1);
            let plane = Plane::of(c);
            let mut free: Vec<(usize, f64)> = (2..n as usize)
                .filter(|i| !low.contains(i) && !spare.contains(&(first + i)))
                .map(|i| (i, room(r, plane, ext, &uplands[first + i], &lakes, &arms)))
                .collect();
            free.sort_by(|a, b| {
                b.1.total_cmp(&a.1)
                    .then(hash01(salt, k as i64, a.0 as i64).total_cmp(&hash01(salt, k as i64, b.0 as i64)))
                    .then(a.0.cmp(&b.0))
            });
            let [lo, hi] = r.landmark_crest_m;
            for &(i, room) in free.iter().take(count as usize) {
                let up = &mut uplands[first + i];
                let summit = (lo + (hi - lo) * hash01(salt ^ 0x4352, k as i64, i as i64)).min(r.landmark_max_m);
                // The crest the profile must aim at for a summit's worth of its ground to clear
                // the summit by a tall storey (the terraces then meet the cap there, not a level
                // under): at the room it has, but never less than `landmark_aim_floor`, which
                // bounds how steep the rise stands (with less room the summit is not reached).
                let storey = r.storey_m[1] * (1.0 + (r.sheer_storey_scale - 1.0) * up.sheer);
                let aim = r.crest_floor_m + (summit + storey - r.crest_floor_m) / room.max(r.landmark_aim_floor);
                up.rise_m = (aim - up.crest_m.max(r.crest_floor_m)).max(0.0);
                up.summit_m = summit;
                up.landmark = true;
            }
        }
        let mut tall: Vec<usize> = (first..uplands.len()).collect();
        tall.sort_by(|&a, &b| uplands[b].crest_m.total_cmp(&uplands[a].crest_m).then(a.cmp(&b)));
        for &m in tall.iter().take(r.spires as usize) {
            let up = &uplands[m];
            let bearing = rng.range([0.0, TAU]);
            let off = rng.range([0.0, 0.35]) * up.blob.radius;
            spires.push(Spire {
                centre: [
                    (up.blob.centre[0] + off * bearing.cos()).rem_euclid(ext[0]),
                    (up.blob.centre[1] + off * bearing.sin()).rem_euclid(ext[1]),
                ],
                radius: rng.range(r.spire_radius_m),
                top_m: (up.crest_m + rng.range(r.spire_rise_m)).min(r.spire_max_m),
                phase: rng.range([0.0, TAU]),
            });
        }
    }
    Composition { lakes, arms, uplands, spires, cells: nx * nz, field_seed: crate::mix(field_seed ^ 0x5445_5252) }
}
