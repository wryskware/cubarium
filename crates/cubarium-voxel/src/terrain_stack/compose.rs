//! Compose: the elements of each composition cell, in local metres on the torus.
//! Pure layout from the recipe and the layout stream; no field is sampled here.
use super::StackRecipe;
use crate::{Config, noise::Plane, terrain_plan::Streams};
use std::f64::consts::TAU;

/// `d` folded to the nearest periodic image, `-period/2..period/2`.
pub fn wrapd(d: f64, period: f64) -> f64 {
    d - period * (d / period).round()
}

/// An irregular periodic outline: a warped, lobed ellipse.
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
    pub warp_m: f64,
    pub warp_wavelength_m: f64,
    pub seed: u64,
}

impl Blob {
    /// Approximate signed distance, m (negative inside), at local point `p` on a torus of
    /// `extent` metres. Distances across the minor axis are stretched by `1 / aspect`.
    pub fn sdf(&self, plane: Plane, extent: [f64; 2], p: [f64; 2]) -> f64 {
        let mut d = [wrapd(p[0] - self.centre[0], extent[0]), wrapd(p[1] - self.centre[1], extent[1])];
        if self.warp_m > 0.0 {
            d[0] += self.warp_m * plane.noise(p[0], p[1], self.warp_wavelength_m, self.seed);
            d[1] += self.warp_m * plane.noise(p[0], p[1], self.warp_wavelength_m, self.seed ^ 0x9E37_79B9);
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
        self.radius * (1.0 + 1.25 * self.lobes) + self.warp_m
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lake {
    pub blob: Blob,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mass {
    pub blob: Blob,
    /// Its lake's index.
    pub lake: usize,
    /// Its composition cell.
    pub cell: usize,
    /// Foot height, m above the floor.
    pub base_m: f64,
    /// Storey heights from the bottom, m.
    pub storeys: Vec<f64>,
    /// Mean step-back of each storey from the one below, m (the first is unused).
    pub insets: Vec<f64>,
    /// Preferred ramp bearing, radians (away from the lake, jittered).
    pub ramp_bearing: f64,
    /// Field stream for this mass's inset, drift, riser and roll noise.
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
    pub spires: Vec<Spire>,
    /// The mass whose top storey carries the spring (the tallest of cell 0).
    pub spring_mass: usize,
    pub cells: usize,
    /// Field stream of the lowland undulation.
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
                seed: crate::mix(field_seed ^ 0x4c41_4b45 ^ k as u64),
            },
        });
        let first = masses.len();
        let ang0 = rng.range([0.0, TAU]);
        let base_m = r.table_m + r.mass_foot_m;
        for i in 0..r.masses {
            let a = ang0 + i as f64 * TAU / r.masses as f64 + rng.range([-1.0, 1.0]) * r.mass_angle_jitter_rad;
            let d = rng.range(r.mass_distance_m);
            let n = rng.int(r.storeys) as usize;
            let mut storeys: Vec<f64> = (0..n).map(|_| rng.range(r.storey_m)).collect();
            let total: f64 = storeys.iter().sum();
            let room = r.max_top_m - base_m;
            if total > room {
                for s in &mut storeys {
                    *s *= room / total;
                }
            }
            let insets = (0..n).map(|j| if j == 0 { 0.0 } else { rng.range(r.inset_m) }).collect();
            masses.push(Mass {
                blob: Blob {
                    centre: [
                        (centre[0] + d * a.cos()).rem_euclid(ext[0]),
                        (centre[1] + d * a.sin()).rem_euclid(ext[1]),
                    ],
                    radius: rng.range(r.mass_radius_m),
                    aspect: rng.range(r.mass_aspect),
                    yaw: rng.range([0.0, TAU]),
                    lobes: r.mass_lobes,
                    phases: rng.phases(),
                    warp_m: r.mass_warp_m,
                    warp_wavelength_m: r.mass_warp_wavelength_m,
                    seed: crate::mix(field_seed ^ 0x4d41_5353 ^ ((k as u64) << 8 | u64::from(i))),
                },
                lake: k,
                cell: k,
                base_m,
                storeys,
                insets,
                ramp_bearing: a + rng.range([-0.6, 0.6]),
                seed: crate::mix(field_seed ^ 0x5354_4f52 ^ ((k as u64) << 8 | u64::from(i))),
            });
        }
        let mut tall: Vec<usize> = (first..masses.len()).collect();
        tall.sort_by(|&a, &b| masses[b].top_m().total_cmp(&masses[a].top_m()).then(a.cmp(&b)));
        for &m in tall.iter().take(r.spires as usize) {
            let mass = &masses[m];
            // Away from the ramp side, inside the top storey's usual reach.
            let bearing = mass.ramp_bearing + std::f64::consts::PI + rng.range([-1.0, 1.0]);
            let off = rng.range([1.0, 2.5]);
            spires.push(Spire {
                centre: [
                    (mass.blob.centre[0] + off * bearing.cos()).rem_euclid(ext[0]),
                    (mass.blob.centre[1] + off * bearing.sin()).rem_euclid(ext[1]),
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
    Composition { lakes, masses, spires, spring_mass, cells: nx * nz, lowland_seed: crate::mix(field_seed ^ 0x4c4f_574c) }
}
