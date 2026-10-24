//! Compose: the elements of each composition cell, in local metres on the torus.
//! Pure layout from the recipe and the layout stream; no field is sampled here.
//!
//! A mass is a broad **plinth** of its lower storeys and a narrower **tower** of the rest,
//! standing toward the lake on it. Both share one set of vertical **joints**: two
//! near-orthogonal fracture sets, the cross set staggered strip by strip as cross joints end
//! on the through-going set. Storeys are decided block by block of that grid, so faces run
//! along joints and turn at their corners rather than following a smooth curve.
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
        let (mut amp, mut wl) = (self.warp_m, self.warp_wavelength_m);
        for o in 0..self.warp_octaves {
            if amp <= 0.0 {
                break;
            }
            let s = self.seed ^ u64::from(o) << 40;
            d[0] += amp * plane.noise(p[0], p[1], wl, s);
            d[1] += amp * plane.noise(p[0], p[1], wl, s ^ 0x9E37_79B9);
            amp *= 0.5;
            wl *= 0.5;
        }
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

/// Two vertical joint sets in a frame turned by `yaw`: the through-going set every
/// `spacing[0]` (wandering by up to `wander` of it), and the cross set every `spacing[1]`
/// within each strip, staggered from strip to strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joints {
    pub yaw: f64,
    pub spacing: [f64; 2],
    /// Wander of each joint's position, fraction of its spacing (under 0.5).
    pub wander: f64,
    pub seed: u64,
}

/// One joint block: its key, its centre and the distances from the query point to its
/// four sides (along -u, +u, -v, +v of the joint frame), all in the frame of the query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub key: [i64; 2],
    /// Centre, relative to the joints' origin, m.
    pub centre: [f64; 2],
    /// Distance to the side toward -u, +u, -v, +v, m.
    pub side: [f64; 4],
    /// Unit vectors of the frame: `u` across the through-going set, `v` along it.
    pub u: [f64; 2],
    pub v: [f64; 2],
    /// The query point in the frame, m.
    pub at: [f64; 2],
}

impl Joints {
    fn line0(&self, i: i64) -> f64 {
        (i as f64 + self.wander * (2.0 * hash01(self.seed, i, 0x4a30) - 1.0)) * self.spacing[0]
    }

    fn line1(&self, strip: i64, j: i64) -> f64 {
        let stagger = hash01(self.seed, strip, 0x5354);
        (j as f64 + stagger + self.wander * (2.0 * hash01(self.seed ^ 0x4a31, strip, j) - 1.0)) * self.spacing[1]
    }

    /// The block holding `q` (m, relative to the joints' origin).
    pub fn block(&self, q: [f64; 2]) -> Block {
        let (s, c) = self.yaw.sin_cos();
        let (u, v) = ([c, s], [-s, c]);
        let a = q[0] * u[0] + q[1] * u[1];
        let b = q[0] * v[0] + q[1] * v[1];
        let mut i = (a / self.spacing[0]).floor() as i64;
        // Wander under half a spacing moves a point at most one strip either way.
        if a < self.line0(i) {
            i -= 1;
        } else if a >= self.line0(i + 1) {
            i += 1;
        }
        let stagger = hash01(self.seed, i, 0x5354);
        let mut j = (b / self.spacing[1] - stagger).floor() as i64;
        if b < self.line1(i, j) {
            j -= 1;
        } else if b >= self.line1(i, j + 1) {
            j += 1;
        }
        let (a0, a1) = (self.line0(i), self.line0(i + 1));
        let (b0, b1) = (self.line1(i, j), self.line1(i, j + 1));
        let (ca, cb) = (0.5 * (a0 + a1), 0.5 * (b0 + b1));
        Block {
            key: [i, j],
            centre: [ca * u[0] + cb * v[0], ca * u[1] + cb * v[1]],
            side: [a - a0, a1 - a, b - b0, b1 - b],
            u,
            v,
            at: [a, b],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lake {
    pub blob: Blob,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mass {
    /// The plinth: the outline of the lower storeys.
    pub blob: Blob,
    /// The tower: the outline of the upper storeys, inside the plinth.
    pub tower: Blob,
    /// Storeys on the plinth; the rest stand on the tower.
    pub plinth: usize,
    pub joints: Joints,
    /// The other mass of its cell's arch gate, if it is one of the pair.
    pub gate: Option<usize>,
    /// Its lake's index.
    pub lake: usize,
    /// How far it keeps back from its lake's outline, m (negative stands into the water as
    /// a headland).
    pub margin_m: f64,
    /// Its composition cell.
    pub cell: usize,
    /// Foot height, m above the floor.
    pub base_m: f64,
    /// Storey heights from the bottom, m.
    pub storeys: Vec<f64>,
    /// Mean step-back of each storey from the one below, m (the first of each footprint is
    /// unused).
    pub insets: Vec<f64>,
    /// Preferred ramp bearing, radians (away from the lake, jittered).
    pub ramp_bearing: f64,
    /// Field stream for this mass's inset, drift, riser and tread noise.
    pub seed: u64,
}

impl Mass {
    pub fn top_m(&self) -> f64 {
        self.base_m + self.storeys.iter().sum::<f64>()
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
    pub masses: Vec<Mass>,
    /// Low jointed blocks scattered over the lowland: one or two storeys, no tower, no ramp.
    pub outcrops: Vec<Mass>,
    pub spires: Vec<Spire>,
    /// The mass whose top storey carries the spring (the tallest of cell 0).
    pub spring_mass: usize,
    pub cells: usize,
    /// Field stream of the lowland plates.
    pub lowland_seed: u64,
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
    fn int(&mut self, r: [u32; 2]) -> u32 {
        r[0] + (self.next() % u64::from(r[1] - r[0] + 1)) as u32
    }
    fn phases(&mut self) -> [f64; 3] {
        [self.range([0.0, TAU]), self.range([0.0, TAU]), self.range([0.0, TAU])]
    }
}

pub fn extent(c: &Config) -> [f64; 2] {
    [c.width as f64 * c.voxel_m, c.depth as f64 * c.voxel_m]
}

pub fn compose(c: &Config, r: &StackRecipe, streams: &Streams) -> Composition {
    let ext = extent(c);
    let [nx, nz] = r.cells(c);
    let cell = [ext[0] / nx as f64, ext[1] / nz as f64];
    let mut rng = Rng(crate::mix(c.seed ^ streams.layout ^ 0x5354_4143_4b00));
    let field_seed = c.seed ^ streams.detail;
    let mut lakes = Vec::new();
    let mut masses: Vec<Mass> = Vec::new();
    let mut spires = Vec::new();
    let mut outcrops = Vec::new();
    for k in 0..nx * nz {
        let (cx, cz) = (k % nx, k / nx);
        let centre = [
            ((cx as f64 + 0.5) * cell[0] + rng.range([-1.0, 1.0]) * r.lake_jitter_m).rem_euclid(ext[0]),
            ((cz as f64 + 0.5) * cell[1] + rng.range([-1.0, 1.0]) * r.lake_jitter_m).rem_euclid(ext[1]),
        ];
        lakes.push(Lake {
            blob: Blob {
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
            },
        });
        let first = masses.len();
        let ang0 = rng.range([0.0, TAU]);
        let base_m = r.table_m + r.mass_foot_m;
        // The arch's gate: the first two masses stand closer than the rest, the others
        // spread evenly round the remainder of the ring.
        let even = TAU / r.masses as f64;
        let gate = if r.masses > 1 { even * r.arch_gate_share } else { even };
        let rest = if r.masses > 1 { (TAU - gate) / (r.masses - 1) as f64 } else { even };
        for i in 0..r.masses {
            let slot = if i == 0 { 0.0 } else { gate + (i - 1) as f64 * rest };
            let jitter = if i < 2 { 0.25 } else { 1.0 } * rng.range([-1.0, 1.0]) * r.mass_angle_jitter_rad;
            let a = ang0 + slot + jitter;
            let d = rng.range(r.mass_distance_m);
            let n = rng.int(r.storeys) as usize;
            let plinth = (rng.int(r.plinth_storeys) as usize).min(n.saturating_sub(1)).max(1);
            let mut storeys: Vec<f64> = (0..n).map(|_| rng.range(r.storey_m)).collect();
            let total: f64 = storeys.iter().sum();
            let room = (r.max_top_m - base_m) * rng.range(r.mass_height_share);
            if total > room {
                for s in &mut storeys {
                    *s *= room / total;
                }
            }
            let mut insets: Vec<f64> = (0..n).map(|j| if j == 0 || j == plinth { 0.0 } else { rng.range(r.inset_m) }).collect();
            let mc = [(centre[0] + d * a.cos()).rem_euclid(ext[0]), (centre[1] + d * a.sin()).rem_euclid(ext[1])];
            let radius = rng.range(r.mass_radius_m);
            let tower_radius = radius * rng.range(r.tower_scale);
            // Every storey keeps a top: the step-backs of each footprint stay within a share
            // of its radius, less the wander.
            for (range, room) in [(1..plinth, radius * r.inset_room), (plinth + 1..n, tower_radius * r.inset_room)] {
                let room = (room - r.inset_swing_m).max(0.0);
                let total: f64 = insets[range.clone()].iter().sum();
                if total > room {
                    for a in &mut insets[range] {
                        *a *= room / total;
                    }
                }
            }
            let seed = crate::mix(field_seed ^ 0x4d41_5353 ^ ((k as u64) << 8 | u64::from(i)));
            // The tower leans toward the lake on its plinth.
            let toward = a + std::f64::consts::PI + rng.range([-0.5, 0.5]);
            let off = r.tower_offset * radius;
            let tower = Blob {
                centre: [(mc[0] + off * toward.cos()).rem_euclid(ext[0]), (mc[1] + off * toward.sin()).rem_euclid(ext[1])],
                radius: tower_radius,
                aspect: rng.range(r.mass_aspect),
                yaw: rng.range([0.0, TAU]),
                lobes: r.mass_lobes,
                phases: rng.phases(),
                warp_m: r.mass_warp_m * 0.5,
                warp_wavelength_m: r.mass_warp_wavelength_m * 0.5,
                warp_octaves: r.warp_octaves,
                seed: seed ^ 0x544f_5745,
            };
            let joints = Joints {
                yaw: rng.range([0.0, TAU]),
                spacing: [rng.range(r.joint_spacing_m), rng.range(r.joint_spacing_m)],
                wander: r.joint_wander,
                seed: seed ^ 0x4a4f_494e,
            };
            masses.push(Mass {
                blob: Blob {
                    centre: mc,
                    radius,
                    aspect: rng.range(r.mass_aspect),
                    yaw: rng.range([0.0, TAU]),
                    lobes: r.mass_lobes,
                    phases: rng.phases(),
                    warp_m: r.mass_warp_m,
                    warp_wavelength_m: r.mass_warp_wavelength_m,
                    warp_octaves: r.warp_octaves,
                    seed,
                },
                tower,
                plinth,
                joints,
                gate: match (i, r.masses > 1) {
                    (0, true) => Some(first + 1),
                    (1, true) => Some(first),
                    _ => None,
                },
                lake: k,
                margin_m: rng.range(r.lake_margin_m),
                cell: k,
                base_m,
                storeys,
                insets,
                ramp_bearing: a + rng.range([-0.6, 0.6]),
                seed: crate::mix(field_seed ^ 0x5354_4f52 ^ ((k as u64) << 8 | u64::from(i))),
            });
        }
        // Outcrops: drawn anywhere in the cell, kept off the lake and its shore.
        for o in 0..r.outcrops {
            let lake_blob = &lakes[k].blob;
            let mut at = None;
            for _ in 0..24 {
                let q = [
                    (cx as f64 * cell[0] + rng.unit() * cell[0]).rem_euclid(ext[0]),
                    (cz as f64 * cell[1] + rng.unit() * cell[1]).rem_euclid(ext[1]),
                ];
                let d = [wrapd(q[0] - lake_blob.centre[0], ext[0]), wrapd(q[1] - lake_blob.centre[1], ext[1])];
                if d[0].hypot(d[1]) > lake_blob.radius + r.outcrop_radius_m[0] {
                    at = Some(q);
                    break;
                }
            }
            let Some(q) = at else { continue };
            let n = rng.int(r.outcrop_storeys) as usize;
            let seed = crate::mix(field_seed ^ 0x4f55_5443 ^ ((k as u64) << 8 | u64::from(o)));
            let radius = rng.range(r.outcrop_radius_m);
            let blob = Blob {
                centre: q,
                radius,
                aspect: rng.range(r.mass_aspect),
                yaw: rng.range([0.0, TAU]),
                lobes: r.mass_lobes,
                phases: rng.phases(),
                warp_m: r.mass_warp_m * 0.25,
                warp_wavelength_m: r.mass_warp_wavelength_m * 0.5,
                warp_octaves: r.warp_octaves,
                seed,
            };
            outcrops.push(Mass {
                tower: blob.clone(),
                blob,
                plinth: n,
                joints: Joints {
                    yaw: rng.range([0.0, TAU]),
                    spacing: [rng.range(r.joint_spacing_m), rng.range(r.joint_spacing_m)],
                    wander: r.joint_wander,
                    seed: seed ^ 0x4a4f_494e,
                },
                gate: None,
                lake: k,
                margin_m: r.lake_margin_m[1].max(0.0),
                cell: k,
                base_m: 0.0,
                storeys: (0..n).map(|_| rng.range(r.outcrop_storey_m)).collect(),
                insets: (0..n).map(|j| if j == 0 { 0.0 } else { rng.range(r.inset_m) }).collect(),
                ramp_bearing: 0.0,
                seed: crate::mix(field_seed ^ 0x4f53_544f ^ ((k as u64) << 8 | u64::from(o))),
            });
        }
        let mut tall: Vec<usize> = (first..masses.len()).collect();
        tall.sort_by(|&a, &b| masses[b].top_m().total_cmp(&masses[a].top_m()).then(a.cmp(&b)));
        for &m in tall.iter().take(r.spires as usize) {
            let mass = &masses[m];
            // Away from the ramp side, inside the tower's usual reach.
            let bearing = mass.ramp_bearing + std::f64::consts::PI + rng.range([-1.0, 1.0]);
            let off = rng.range([0.5, 1.5]);
            spires.push(Spire {
                centre: [
                    (mass.tower.centre[0] + off * bearing.cos()).rem_euclid(ext[0]),
                    (mass.tower.centre[1] + off * bearing.sin()).rem_euclid(ext[1]),
                ],
                radius: rng.range(r.spire_radius_m),
                top_m: (mass.top_m() + rng.range(r.spire_rise_m)).min(r.spire_max_m),
                phase: rng.range([0.0, TAU]),
            });
        }
    }
    let spring_mass = (0..r.masses as usize)
        .max_by(|&a, &b| masses[a].top_m().total_cmp(&masses[b].top_m()).then(b.cmp(&a)))
        .unwrap_or(0);
    Composition { lakes, masses, outcrops, spires, spring_mass, cells: nx * nz, lowland_seed: crate::mix(field_seed ^ 0x4c4f_574c) }
}
