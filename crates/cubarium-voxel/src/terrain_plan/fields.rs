//! Periodic compact graph fitting, metre-valued geology and conservative refinement.
use super::MacroPlan;
use crate::{
    Config,
    generate::{Budget, Heightfield},
    noise::{Ladder, Plane},
    recipe::Strata,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Broad octave wavelength, m.
    pub wavelength_m: f64,
    /// Broad relief amplitude, m.
    pub broad_m: f64,
    /// Ridged detail amplitude, m.
    pub ridged_m: f64,
    /// Fixed octave budget, count.
    pub octaves: u32,
    /// Successive amplitude ratio, dimensionless.
    pub persistence: f64,
    /// Successive frequency ratio, dimensionless (periods rounded to integer lattices).
    pub lacunarity: f64,
    /// Two-component warp amplitude, m.
    pub warp_m: f64,
    /// Warp wavelength, m.
    pub warp_wavelength_m: f64,
    /// Initial weathered sediment, m; subsequently transported by erosion.
    pub mantle_m: f64,
    /// Soft/hard rock hardness, dimensionless.
    pub hardness: [f64; 2],
    /// Bedrock material threshold, dimensionless.
    pub bedrock_hardness: f64,
    /// Soft-to-hard vertical band period, m.
    pub strata_m: f64,
    /// Periodic vertical band displacement, m.
    pub strata_warp_m: f64,
    /// Regional geology wavelength, m.
    pub geology_wavelength_m: f64,
    /// Share of hardness due to vertical bands, dimensionless.
    pub band_share: f64,
    /// Impermeable core height and blend thickness, m.
    pub core_m: f64,
    pub core_blend_m: f64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            wavelength_m: 16.0,
            broad_m: 0.15,
            ridged_m: 0.08,
            octaves: 3,
            persistence: 0.4,
            lacunarity: 2.0,
            warp_m: 0.6,
            warp_wavelength_m: 20.0,
            mantle_m: 0.25,
            hardness: [0.25, 0.95],
            bedrock_hardness: 0.7,
            strata_m: 2.0,
            strata_warp_m: 0.4,
            geology_wavelength_m: 18.0,
            band_share: 0.72,
            core_m: 0.25,
            core_blend_m: 0.25,
        }
    }
}

/// Wendland C2 compact kernel. Both value and slope vanish before minimum-image ambiguity.
fn kernel(r: f64) -> f64 {
    let u = (1.0 - r).max(0.0);
    u.powi(4) * (1.0 + 4.0 * r)
}

pub struct Sampler<'a> {
    pub plan: &'a MacroPlan,
    pub settings: &'a Settings,
    pub config: &'a Config,
    pub detail_seed: u64,
    pub geology_seed: u64,
    curves: Vec<Vec<[f64; 2]>>,
}
impl<'a> Sampler<'a> {
    pub fn new(c: &'a Config, p: &'a MacroPlan, s: &'a super::Settings) -> Self {
        Self {
            plan: p,
            settings: &s.fields,
            config: c,
            detail_seed: c.seed ^ s.streams.detail,
            geology_seed: c.seed ^ s.streams.geology,
            curves: p
                .curves
                .iter()
                .map(|k| k.unwrapped([c.width as f64 * c.voxel_m, c.depth as f64 * c.voxel_m]))
                .collect(),
        }
    }
    fn local(&self, p: [f64; 2]) -> [f64; 2] {
        [p[0] - self.plan.origin_m[0], p[1] - self.plan.origin_m[1]]
    }
    /// Periodic strata evaluated once per column, using the staged generator's band law.
    pub fn strata(&self, p: [f64; 2]) -> Strata {
        let p = self.local(p);
        let s = self.settings;
        let plane = Plane::of(self.config);
        Strata {
            warp_m: s.strata_warp_m
                * plane.noise(p[0], p[1], s.geology_wavelength_m, self.geology_seed),
            region: (0.5
                + 0.5
                    * plane.noise(
                        p[0],
                        p[1],
                        s.geology_wavelength_m,
                        self.geology_seed.rotate_left(13),
                    ))
            .clamp(0.0, 1.0),
            soft: s.hardness[0],
            span: s.hardness[1] - s.hardness[0],
            strata_m: s.strata_m,
            core_m: s.core_m,
            core_blend_m: s.core_blend_m,
            band_share: s.band_share,
        }
    }
    pub fn sample(&self, p: [f64; 2], cell_m: f64) -> (f64, f64, f64) {
        let p0 = p;
        let p = self.local(p);
        let s = self.settings;
        let plane = Plane::of(self.config);
        let wrap = self.config.wrap_m();
        let warped = [
            p[0] + s.warp_m * plane.noise(p[0], p[1], s.warp_wavelength_m, self.detail_seed),
            p[1] + s.warp_m
                * plane.noise(
                    p[0],
                    p[1],
                    s.warp_wavelength_m,
                    self.detail_seed.rotate_left(17),
                ),
        ];
        let mut surface = self.plan.base_m;
        for n in &self.plan.nodes {
            let delta = wrap.delta((n.position_m[0], n.position_m[1]), (warped[0], warped[1]));
            surface += n.relief_m * kernel(delta.0.hypot(delta.1) / n.radius_m);
        }
        for (c, points) in self.plan.curves.iter().zip(&self.curves) {
            let mut distance = f64::INFINITY;
            for pair in points.windows(2) {
                let a = pair[0];
                let b = pair[1];
                // Unwrap the sample near this segment, not each endpoint independently.
                let mid = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5);
                let dp = wrap.delta(mid, (warped[0], warped[1]));
                let q = [mid.0 + dp.0 - a[0], mid.1 + dp.1 - a[1]];
                let v = [b[0] - a[0], b[1] - a[1]];
                let t = ((q[0] * v[0] + q[1] * v[1])
                    / (v[0] * v[0] + v[1] * v[1]).max(f64::EPSILON))
                .clamp(0.0, 1.0);
                distance = distance.min((q[0] - t * v[0]).hypot(q[1] - t * v[1]));
            }
            surface += c.relief_m * kernel(distance / c.width_m);
        }
        let ladder = Ladder {
            wavelength_m: s.wavelength_m,
            octaves: s.octaves,
            persistence: s.persistence,
            lacunarity: s.lacunarity,
        };
        surface += s.broad_m
            * plane.fbm(
                warped[0],
                warped[1],
                &ladder,
                2.0 * cell_m,
                self.detail_seed.rotate_left(29),
            );
        surface += s.ridged_m
            * plane.ridged(
                warped[0],
                warped[1],
                &ladder,
                2.0 * cell_m,
                self.detail_seed.rotate_left(41),
            );
        let rock = surface - s.mantle_m;
        (rock, s.mantle_m, self.strata(p0).hardness(rock))
    }
}

pub fn empty(width: usize, depth: usize, cell_m: f64) -> Heightfield {
    let n = width * depth;
    Heightfield {
        width,
        depth,
        cell_m,
        circumference_m: width as f64 * cell_m,
        wrap_z: true,
        bedrock_m: vec![0.0; n],
        sediment_m: vec![0.0; n],
        hardness: vec![0.0; n],
        discharge: vec![0.0; n],
        spill_m: vec![0.0; n],
        hard_cap: vec![false; n],
        pool_rock: vec![i32::MAX; n],
        pool_spill: vec![i32::MIN; n],
        budget: Budget::default(),
    }
}

pub fn raster(c: &Config, p: &MacroPlan, s: &super::Settings) -> Heightfield {
    let factor = (s.coarse_cell_m / c.voxel_m).round() as usize;
    let mut out = empty(
        c.width as usize / factor,
        c.depth as usize / factor,
        s.coarse_cell_m,
    );
    let sampler = Sampler::new(c, p, s);
    for z in 0..out.depth {
        for x in 0..out.width {
            let i = out.idx(x, z);
            let (b, m, h) = sampler.sample(
                [(x as f64 + 0.5) * out.cell_m, (z as f64 + 0.5) * out.cell_m],
                out.cell_m,
            );
            out.bedrock_m[i] = b;
            out.sediment_m[i] = m;
            out.hardness[i] = h;
        }
    }
    out
}

/// Bilinear bedrock; finite-volume, piecewise-constant sediment prolongation.
/// Each parent's child areas sum to its area, so no global rescale hides local loss.
/// Spill *levels* are not interpolated: hierarchy/routing are recomputed after refinement.
pub fn refine(coarse: &Heightfield, factor: usize) -> Heightfield {
    assert!(factor > 0);
    let mut out = empty(
        coarse.width * factor,
        coarse.depth * factor,
        coarse.cell_m / factor as f64,
    );
    let wrap = cubarium_rules::wrap::Wrap::torus(coarse.width as u32, coarse.depth as u32);
    let at = |x: i64, z: i64| {
        let (x, z) = wrap.col(x, z).unwrap();
        coarse.idx(x as usize, z as usize)
    };
    for z in 0..out.depth {
        for x in 0..out.width {
            let i = out.idx(x, z);
            let parent = coarse.idx(x / factor, z / factor);
            let fx = (x as f64 + 0.5) / factor as f64 - 0.5;
            let fz = (z as f64 + 0.5) / factor as f64 - 0.5;
            let (ix, iz) = (fx.floor() as i64, fz.floor() as i64);
            let (tx, tz) = (fx - fx.floor(), fz - fz.floor());
            out.bedrock_m[i] = (1.0 - tz)
                * ((1.0 - tx) * coarse.bedrock_m[at(ix, iz)]
                    + tx * coarse.bedrock_m[at(ix + 1, iz)])
                + tz * ((1.0 - tx) * coarse.bedrock_m[at(ix, iz + 1)]
                    + tx * coarse.bedrock_m[at(ix + 1, iz + 1)]);
            out.sediment_m[i] = coarse.sediment_m[parent];
            out.hardness[i] = coarse.hardness[parent];
        }
    }
    let area_ratio = (factor * factor) as f64;
    out.budget = Budget {
        removed_bedrock_m: coarse.budget.removed_bedrock_m * area_ratio,
        removed_sediment_m: coarse.budget.removed_sediment_m * area_ratio,
        deposited_m: coarse.budget.deposited_m * area_ratio,
        in_transport_m: coarse.budget.in_transport_m * area_ratio,
    };
    out
}
