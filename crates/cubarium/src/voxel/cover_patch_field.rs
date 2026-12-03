//! Wrap-aware value noise shared by a cover's terrain paint and fine cells.
//! Wavelengths and sample positions are in world voxels.
use super::{mix, unit};

#[derive(Clone, Copy, Debug)]
pub struct PatchField {
    pub scales: [f32; 3],
    pub weights: [f32; 3],
    /// Circumferences; zero denotes an open axis.
    pub periods: [u32; 2],
}

impl PatchField {
    pub(super) fn octave(&self, p: [f32; 2], scale: f32, octave: usize) -> f32 {
        let axis = |k: usize| {
            let period = self.periods[k] as f32;
            let count = (period / scale).round().max(1.0);
            let u = if period > 0.0 {
                p[k].rem_euclid(period) * count / period
            } else {
                p[k] / scale
            };
            let u = u + [[0.17, 0.63], [0.52, 0.21], [0.76, 0.38]][octave][k];
            let n = u.floor() as i32;
            let key = |i: i32| {
                if period > 0.0 {
                    i.rem_euclid(count as i32)
                } else {
                    i
                }
            };
            let t = u - u.floor();
            (key(n), key(n + 1), t * t * (3.0 - 2.0 * t))
        };
        let (x0, x1, u) = axis(0);
        let (z0, z1, v) = axis(1);
        let value = |x: i32, z: i32| {
            unit(mix(
                (((x as u32 as u64) << 32) | z as u32 as u64) ^ [0x37fe, 0x51cd, 0x9d42][octave]
            ))
        };
        let row = |z| value(x0, z) * (1.0 - u) + value(x1, z) * u;
        row(z0) * (1.0 - v) + row(z1) * v
    }

    pub fn field(&self, x: f32, z: f32) -> f32 {
        let mut sum = 0.0;
        let mut weight = 0.0;
        for (i, (&scale, &amp)) in self.scales.iter().zip(&self.weights).enumerate() {
            if amp > 0.0 {
                sum += amp * self.octave([x, z], scale, i);
                weight += amp;
            }
        }
        if weight > 0.0 {
            (0.5 + 1.7 * (sum / weight - 0.5)).clamp(0.0, 1.0)
        } else {
            0.5
        }
    }
}
