//! COVER-MERGE: the ONE octave colour sampler for ground-cover patch variation, shared by the
//! painted grass (`cover_looks_meadow`) and both mosses (`cover_looks_cushions`): wrap-aware
//! value noise in up to three octaves, the same function for every species, each with its own
//! wavelengths, weights and contrast curve. Wavelengths and sample positions are in world voxels.
use super::{mix, unit};

/// How the weighted octave sum (0..1) is turned into the patch value (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Contrast {
    /// Smoothstep: the finer patches survive at either end of a broad drift (the grass).
    Smooth,
    /// Linear stretch about the middle by this gain, clamped (the mosses: 1.7).
    Linear(f32),
}

#[derive(Clone, Copy, Debug)]
pub struct PatchField {
    /// Wavelengths, broad to fine.
    pub scales: [f32; 3],
    /// Relative amplitudes; zero omits an octave.
    pub weights: [f32; 3],
    /// Circumferences; zero denotes an open axis.
    pub periods: [u32; 2],
    pub contrast: Contrast,
}

impl PatchField {
    /// One octave's value noise at `p`, 0..1, on a lattice of about `scale` voxels that closes
    /// exactly around each wrapped axis. `octave` (0..3) picks the lattice's offset and salt.
    pub fn octave(&self, p: [f32; 2], scale: f32, octave: usize) -> f32 {
        let axis = |k: usize| {
            let period = self.periods[k] as f32;
            let count = (period / scale).round().max(1.0);
            let u = if period > 0.0 { p[k].rem_euclid(period) * count / period } else { p[k] / scale };
            let u = u + [[0.17, 0.63], [0.52, 0.21], [0.76, 0.38]][octave][k];
            let n = u.floor() as i32;
            let key = |i: i32| if period > 0.0 { i.rem_euclid(count as i32) } else { i };
            let t = u - u.floor();
            (key(n), key(n + 1), t * t * (3.0 - 2.0 * t))
        };
        let (x0, x1, u) = axis(0);
        let (z0, z1, v) = axis(1);
        let value = |x: i32, z: i32| unit(mix((((x as u32 as u64) << 32) | z as u32 as u64)
            ^ [0x37fe, 0x51cd, 0x9d42][octave]));
        let row = |z| value(x0, z) * (1.0 - u) + value(x1, z) * u;
        row(z0) * (1.0 - v) + row(z1) * v
    }

    /// The patch value at world `(x, z)`, 0..1: the weighted octaves through the contrast curve
    /// (0.5 when every weight is zero).
    pub fn field(&self, x: f32, z: f32) -> f32 {
        let mut sum = 0.0;
        let mut weight = 0.0;
        for (i, (&scale, &amp)) in self.scales.iter().zip(&self.weights).enumerate() {
            if amp > 0.0 {
                sum += amp * self.octave([x, z], scale, i);
                weight += amp;
            }
        }
        if weight <= 0.0 { return 0.5; }
        self.curve(sum / weight)
    }

    fn curve(&self, t: f32) -> f32 {
        match self.contrast {
            Contrast::Smooth => t * t * (3.0 - 2.0 * t),
            Contrast::Linear(gain) => (0.5 + gain * (t - 0.5)).clamp(0.0, 1.0),
        }
    }

    /// VINE-VARY: one octave in three dimensions, 0..1, at world `p` (voxels): x closes on
    /// `periods[0]` and z on `periods[1]` as in [`Self::octave`], y is open. A wall's faces
    /// on different planes and around a corner read one field. `salt` picks an independent
    /// lattice.
    pub fn octave_3d(&self, p: [f32; 3], scale: f32, salt: u64) -> f32 {
        let axis = |k: usize| {
            let period = match k { 0 => self.periods[0], 2 => self.periods[1], _ => 0 } as f32;
            let count = (period / scale).round().max(1.0);
            let u = if period > 0.0 { p[k].rem_euclid(period) * count / period } else { p[k] / scale };
            let n = u.floor() as i32;
            let key = |i: i32| if period > 0.0 { i.rem_euclid(count as i32) } else { i };
            let t = u - u.floor();
            ([key(n), key(n + 1)], t * t * (3.0 - 2.0 * t))
        };
        let (x, u) = axis(0);
        let (y, v) = axis(1);
        let (z, w) = axis(2);
        let layer = y.map(|y| mix((y as u32 as u64) ^ salt.wrapping_mul(0xD6E8_FEB8_6659_FD93)));
        let value = |x: i32, l: u64, z: i32| unit(mix((((x as u32 as u64) << 32) | z as u32 as u64) ^ l));
        let plane = |l: u64| {
            let row = |z| value(x[0], l, z) * (1.0 - u) + value(x[1], l, z) * u;
            row(z[0]) * (1.0 - w) + row(z[1]) * w
        };
        plane(layer[0]) * (1.0 - v) + plane(layer[1]) * v
    }

    /// VINE-VARY: [`Self::field`] in three dimensions ([`Self::octave_3d`]), each octave on
    /// its own lattice from `salt`.
    pub fn field_3d(&self, p: [f32; 3], salt: u64) -> f32 {
        let mut sum = 0.0;
        let mut weight = 0.0;
        for (i, (&scale, &amp)) in self.scales.iter().zip(&self.weights).enumerate() {
            if amp > 0.0 && scale > 0.0 {
                sum += amp * self.octave_3d(p, scale, salt.wrapping_mul(3).wrapping_add(i as u64));
                weight += amp;
            }
        }
        if weight <= 0.0 { return 0.5; }
        self.curve(sum / weight)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(contrast: Contrast, periods: [u32; 2]) -> PatchField {
        PatchField { scales: [12.0, 2.8, 0.6], weights: [0.47, 0.34, 0.19], periods, contrast }
    }

    /// The same octaves under either curve: both stay in 0..1, agree at the middle, and the
    /// smooth curve is the smoothstep of the linear curve's input (gain 1).
    #[test]
    fn one_sampler_two_contrast_curves() {
        let s = field(Contrast::Smooth, [0; 2]);
        let l = field(Contrast::Linear(1.0), [0; 2]);
        for i in 0..400 {
            let (x, z) = (i as f32 * 0.37, i as f32 * 0.91);
            let (a, t) = (s.field(x, z), l.field(x, z));
            assert!((0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&t));
            assert!((a - t * t * (3.0 - 2.0 * t)).abs() < 1e-6);
        }
        let off = PatchField { weights: [0.0; 3], ..s };
        assert_eq!(off.field(3.0, 4.0), 0.5);
    }

    /// Around a wrapped axis the field closes: one circumference over, the same value.
    #[test]
    fn wrapped_axes_close() {
        let f = field(Contrast::Linear(1.7), [512, 384]);
        for i in 0..64 {
            let (x, z) = (i as f32 * 7.3 + 0.25, i as f32 * 5.1 + 0.5);
            assert!((f.field(x, z) - f.field(x + 512.0, z - 384.0)).abs() < 1e-4);
        }
    }

    /// VINE-VARY: the 3D field closes around both wrapped axes, and across the seam it
    /// moves no more than it does between any two points that close together.
    #[test]
    fn the_3d_field_closes_and_is_continuous_across_the_seam() {
        let f = field(Contrast::Linear(1.7), [512, 384]);
        for i in 0..64 {
            let p = [i as f32 * 7.3 + 0.25, i as f32 * 1.7, i as f32 * 5.1 + 0.5];
            let a = f.field_3d(p, 7);
            assert!((a - f.field_3d([p[0] + 512.0, p[1], p[2] - 384.0], 7)).abs() < 1e-4);
        }
        let step = 0.02;
        for i in 0..32 {
            let (y, z) = (i as f32 * 3.1, i as f32 * 11.7);
            // Just below the x seam and just past it, wrapped to 0.
            let gap = (f.field_3d([512.0 - step, y, z], 7) - f.field_3d([0.0, y, z], 7)).abs();
            let inside = (f.field_3d([256.0 - step, y, z], 7) - f.field_3d([256.0, y, z], 7)).abs();
            // An octave of wavelength 0.6 moves at most about step · 1.5 / 0.6 per unit amplitude.
            assert!(gap < 0.15 && inside < 0.15, "seam {gap} inside {inside}");
            let gz = (f.field_3d([y, 5.0, 384.0 - step], 7) - f.field_3d([y, 5.0, 0.0], 7)).abs();
            assert!(gz < 0.15, "z seam {gz}");
        }
        let off = PatchField { weights: [0.0; 3], ..f };
        assert_eq!(off.field_3d([3.0, 4.0, 5.0], 1), 0.5);
    }
}
