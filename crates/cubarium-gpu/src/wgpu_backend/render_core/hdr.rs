//! **HDR-OUTPUT**: display output format and HDR tone-mapping parameters for [`super::RenderCore`].
//!
//! Plain game: the core already computes linear Rec.709 scene radiance in `Rgba16Float`. When HDR
//! output is off (the default), the resolve writes `Rgba8UnormSrgb` with main's `toneMap`
//! unchanged. When HDR output is on, the resolve writes display-referred linear Rec.709 into
//! `Rgba16Float` where `1.0` is SDR reference white (`paper_white_nits`) and highlights roll
//! smoothly toward `peak_linear = peak_nits / paper_white_nits` (the exact convention Godot 4.7's
//! `use_hdr_2d` linear 2D buffer and `COLOR_SPACE_REC709_LINEAR` swapchain blit expect):
//! - Real light (`[light] model = "real"`): keeps the linear part below `tone_start` identical to
//!   SDR (scaled to paper white nits on display) and bends brighter values toward `peak_linear`
//!   using real light's own shoulder shape and `tone_desaturate`.
//! - Lean light (`[light] model = "lean"`): keeps values up to paper white (`1.0`) identical to
//!   SDR and rolls highlights above `1.0` toward `peak_linear` without desaturation.

use crate::weather::LightModel;

/// Default SDR reference white ("paper white") luminance, nits (cd/m²).
pub const DEFAULT_PAPER_WHITE_NITS: f32 = 200.0;
/// Default HDR peak display luminance, nits (cd/m²).
pub const DEFAULT_PEAK_NITS: f32 = 1000.0;

/// Render-core HDR display output settings (off by default).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HdrOutput {
    /// Draw and hand off `Rgba16Float` linear HDR frames instead of `Rgba8UnormSrgb` SDR frames.
    pub enabled: bool,
    /// SDR reference white ("paper white") luminance in nits (cd/m²).
    pub paper_white_nits: f32,
    /// Peak display luminance in nits (cd/m²).
    pub peak_nits: f32,
}

impl HdrOutput {
    /// Disabled (SDR `Rgba8UnormSrgb`, bit-for-bit identical to the pre-HDR path).
    pub const OFF: Self = Self {
        enabled: false,
        paper_white_nits: DEFAULT_PAPER_WHITE_NITS,
        peak_nits: DEFAULT_PEAK_NITS,
    };

    /// Enabled with the given paper white and peak nits.
    pub const fn new(paper_white_nits: f32, peak_nits: f32) -> Self {
        Self { enabled: true, paper_white_nits, peak_nits }
    }

    /// Output render-target format for the resolve pass.
    pub const fn target_format(self) -> wgpu::TextureFormat {
        if self.enabled {
            wgpu::TextureFormat::Rgba16Float
        } else {
            wgpu::TextureFormat::Rgba8UnormSrgb
        }
    }

    /// Bytes per pixel of the resolved output texture.
    pub const fn bytes_per_pixel(self) -> u32 {
        if self.enabled { 8 } else { 4 }
    }

    /// Clamped paper white luminance in nits (always positive and finite).
    pub fn safe_paper_white_nits(self) -> f32 {
        if self.paper_white_nits.is_finite() {
            self.paper_white_nits.max(1.0)
        } else {
            DEFAULT_PAPER_WHITE_NITS
        }
    }

    /// Clamped peak luminance in nits (always at least `safe_paper_white_nits()`).
    pub fn safe_peak_nits(self) -> f32 {
        let pw = self.safe_paper_white_nits();
        if self.peak_nits.is_finite() {
            self.peak_nits.max(pw)
        } else {
            DEFAULT_PEAK_NITS.max(pw)
        }
    }

    /// Maximum linear display value relative to paper white (`peak_nits / paper_white_nits`,
    /// clamped to `>= 1.0`). Matches Godot 4.7's `Window.get_output_max_linear_value()` units.
    pub fn peak_linear(self) -> f32 {
        let pw = self.safe_paper_white_nits();
        let peak = self.safe_peak_nits();
        (peak / pw).max(1.0)
    }

    /// Packed HDR row for `shaders/rcore_post.wgsl` (`ResolveTone.hdr` at `@group(1) @binding(0)`):
    /// `[paper_white_nits, peak_nits, peak_linear, enabled]`.
    pub fn uniform_params(self) -> [f32; 4] {
        [
            self.safe_paper_white_nits(),
            self.safe_peak_nits(),
            self.peak_linear(),
            if self.enabled { 1.0 } else { 0.0 },
        ]
    }
}

impl Default for HdrOutput {
    fn default() -> Self {
        Self::OFF
    }
}

/// CPU mirror of `toneShoulder` in `shaders/rcore_post.wgsl` for a scalar max-channel intensity `l`:
/// exact 1:1 identity up to `start`, then a C1-continuous Khronos PBR Neutral hyperbolic shoulder
/// approaching `ceiling` (`ceiling - d^2 / (l + d - start)` with `d = ceiling - start`).
pub fn tone_shoulder_scalar(l: f32, start: f32, ceiling: f32) -> f32 {
    if !l.is_finite() || l <= 0.0 {
        return 0.0;
    }
    let ceiling = if ceiling.is_finite() { ceiling.max(1.0) } else { 1.0 };
    let start = if start.is_finite() { start.clamp(0.0, ceiling) } else { 1.0 };
    if l <= start {
        return l;
    }
    let d = (ceiling - start).max(0.0);
    if d <= 1e-5 {
        return ceiling;
    }
    ceiling - d * d / (l + d - start)
}

/// CPU mirror of `toneShoulder` in `shaders/rcore_post.wgsl`: Khronos PBR Neutral shoulder
/// (without toe) mapped to `ceiling` (`1.0` for SDR, `peak_linear` for HDR where `1.0` = paper
/// white). Matches [`crate::weather::real_light::tone`] when `ceiling == 1.0`.
pub fn tone_shoulder_rgb(c: [f32; 3], start: f32, desaturate: f32, ceiling: f32) -> [f32; 3] {
    let x = c.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
    let ceiling = if ceiling.is_finite() { ceiling.max(1.0) } else { 1.0 };
    let start = if start.is_finite() { start.clamp(0.0, ceiling) } else { 1.0 };
    let peak = x[0].max(x[1]).max(x[2]);
    if peak <= start {
        return x;
    }
    let new_peak = tone_shoulder_scalar(peak, start, ceiling);
    let s = new_peak / peak;
    let desat = if desaturate.is_finite() { desaturate.max(0.0) } else { 0.0 };
    let g = 1.0 - 1.0 / (desat * (peak - new_peak) + 1.0);
    x.map(|k| k * s * (1.0 - g) + new_peak * g)
}

/// CPU mirror of `toneHdr` in `shaders/rcore_post.wgsl`: display-referred linear Rec.709
/// (`1.0` = paper white, bounded by `peak_linear`).
/// - [`LightModel::Real`]: uses `tone_start` and `tone_desaturate` mapped to `peak_linear`.
/// - [`LightModel::Lean`]: exact identity up to `1.0` (paper white), hue-preserving rolloff above
///   `1.0` toward `peak_linear`.
pub fn tone_hdr_rgb(
    c: [f32; 3],
    model: LightModel,
    tone_start: f32,
    tone_desaturate: f32,
    peak_linear: f32,
) -> [f32; 3] {
    let ceiling = if peak_linear.is_finite() { peak_linear.max(1.0) } else { 1.0 };
    match model {
        LightModel::Real => {
            let start = if tone_start.is_finite() { tone_start.clamp(0.0, 0.999) } else { 0.0 };
            tone_shoulder_rgb(c, start, tone_desaturate, ceiling)
        }
        LightModel::Lean => tone_shoulder_rgb(c, 1.0, 0.0, ceiling),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weather::real_light;

    #[test]
    fn format_and_bpp_follow_hdr_enabled_flag() {
        let off = HdrOutput::default();
        assert!(!off.enabled);
        assert_eq!(off.target_format(), wgpu::TextureFormat::Rgba8UnormSrgb);
        assert_eq!(off.bytes_per_pixel(), 4);

        let on = HdrOutput::new(200.0, 1000.0);
        assert!(on.enabled);
        assert_eq!(on.target_format(), wgpu::TextureFormat::Rgba16Float);
        assert_eq!(on.bytes_per_pixel(), 8);
    }

    #[test]
    fn peak_linear_computes_display_headroom_and_clamps_invalid_inputs() {
        assert!((HdrOutput::new(200.0, 1000.0).peak_linear() - 5.0).abs() < 1e-6);
        assert!((HdrOutput::new(250.0, 1000.0).peak_linear() - 4.0).abs() < 1e-6);
        assert!((HdrOutput::new(200.0, 400.0).peak_linear() - 2.0).abs() < 1e-6);
        // Peak below or equal to paper white leaves no HDR headroom (1.0 = SDR white).
        assert!((HdrOutput::new(200.0, 150.0).peak_linear() - 1.0).abs() < 1e-6);
        assert!((HdrOutput::new(200.0, 200.0).peak_linear() - 1.0).abs() < 1e-6);
        // Zero / negative / NaN paper white does not divide by zero.
        let bad = HdrOutput::new(0.0, 1000.0);
        assert_eq!(bad.safe_paper_white_nits(), 1.0);
        assert_eq!(bad.peak_linear(), 1000.0);
        let nan = HdrOutput::new(f32::NAN, f32::NAN);
        assert_eq!(nan.safe_paper_white_nits(), DEFAULT_PAPER_WHITE_NITS);
        assert_eq!(nan.safe_peak_nits(), DEFAULT_PEAK_NITS);
    }

    #[test]
    fn sdr_shoulder_matches_real_light_tone_for_fixed_inputs() {
        let (start, desat) = (0.76, 0.15);
        for c in [
            [0.0, 0.0, 0.0],
            [0.2, 0.4, 0.6],
            [0.76, 0.5, 0.1],
            [1.0, 1.0, 1.0],
            [2.5, 1.2, 0.3],
            [10.0, 4.0, 0.5],
        ] {
            let sdr = real_light::tone(c, start, desat);
            let via_shoulder = tone_shoulder_rgb(c, start, desat, 1.0);
            let via_hdr_no_headroom = tone_hdr_rgb(c, LightModel::Real, start, desat, 1.0);
            for ch in 0..3 {
                assert!((via_shoulder[ch] - sdr[ch]).abs() < 1e-6, "input {c:?} ch {ch}: {via_shoulder:?} vs {sdr:?}");
                assert!((via_hdr_no_headroom[ch] - sdr[ch]).abs() < 1e-6, "input {c:?} ch {ch}: {via_hdr_no_headroom:?} vs {sdr:?}");
            }
        }
    }

    #[test]
    fn hdr_tone_step_matches_hand_worked_values_for_real_and_lean_light() {
        // Real light: explicit knobs start = 0.8, desat = 0.2.
        // Paper white 200 nits, peak 1000 nits -> peak_linear = 5.0, d = 4.2.
        let peak_1000 = HdrOutput::new(200.0, 1000.0).peak_linear();
        assert_eq!(peak_1000, 5.0);
        assert_eq!(tone_hdr_rgb([0.0; 3], LightModel::Real, 0.8, 0.2, peak_1000), [0.0; 3]);
        assert_eq!(tone_hdr_rgb([0.5, 0.25, 0.1], LightModel::Real, 0.8, 0.2, peak_1000), [0.5, 0.25, 0.1]);
        assert_eq!(tone_hdr_rgb([0.8, 0.4, 0.2], LightModel::Real, 0.8, 0.2, peak_1000), [0.8, 0.4, 0.2]);
        // Hand-worked grey l = 5.0 -> d = 4.2 -> 5.0 - 4.2^2 / (5.0 + 4.2 - 0.8) = 5.0 - 17.64 / 8.4 = 2.9.
        let grey_5 = tone_hdr_rgb([5.0; 3], LightModel::Real, 0.8, 0.2, peak_1000);
        assert!((grey_5[0] - 2.9).abs() < 1e-5, "{grey_5:?}");
        // Hand-worked grey l = 2.0 -> 5.0 - 4.2^2 / 5.4 = 0.8 + 4.2 * 1.2 / 5.4 = 1.7333333.
        let grey_2 = tone_hdr_rgb([2.0; 3], LightModel::Real, 0.8, 0.2, peak_1000);
        assert!((grey_2[0] - (0.8 + 4.2 * 1.2 / 5.4)).abs() < 1e-5, "{grey_2:?}");
        // Highlights exceed SDR white (1.0) while staying strictly below peak_linear.
        assert!(grey_2[0] > 1.0 && grey_2[0] < peak_1000);
        assert!(tone_hdr_rgb([1000.0; 3], LightModel::Real, 0.8, 0.2, peak_1000)[0] < peak_1000);

        // Paper white 200 nits, peak 400 nits -> peak_linear = 2.0, d = 1.2.
        // Hand-worked grey l = 2.0 -> 2.0 - 1.2^2 / 2.4 = 1.4.
        let peak_400 = HdrOutput::new(200.0, 400.0).peak_linear();
        let grey_2_400 = tone_hdr_rgb([2.0; 3], LightModel::Real, 0.8, 0.2, peak_400);
        assert!((grey_2_400[0] - 1.4).abs() < 1e-5, "{grey_2_400:?}");
        assert!(grey_2_400[0] < grey_2[0]);

        // Lean light: exact identity up to 1.0 (paper white), hue-preserving rolloff above 1.0.
        // peak_linear = 5.0 -> d = 4.0; l = 2.0 -> 1.0 + 4.0 * 1.0 / 5.0 = 1.8; l = 5.0 -> 3.0.
        assert_eq!(tone_hdr_rgb([0.9, 0.5, 0.1], LightModel::Lean, 0.8, 0.2, peak_1000), [0.9, 0.5, 0.1]);
        assert_eq!(tone_hdr_rgb([1.0, 1.0, 1.0], LightModel::Lean, 0.8, 0.2, peak_1000), [1.0, 1.0, 1.0]);
        let lean_2 = tone_hdr_rgb([2.0, 1.0, 0.5], LightModel::Lean, 0.8, 0.2, peak_1000);
        assert!((lean_2[0] - 1.8).abs() < 1e-5, "{lean_2:?}");
        assert!((lean_2[1] - 0.9).abs() < 1e-5, "lean keeps hue ratios: {lean_2:?}");
        assert!((lean_2[2] - 0.45).abs() < 1e-5, "lean keeps hue ratios: {lean_2:?}");
        let lean_5 = tone_hdr_rgb([5.0; 3], LightModel::Lean, 0.8, 0.2, peak_1000);
        assert!((lean_5[0] - 3.0).abs() < 1e-5, "{lean_5:?}");
        // Lean with zero headroom (200/200 -> peak_linear = 1.0): clamps to 1.0 preserving hue.
        let lean_sdr = tone_hdr_rgb([4.0, 2.0, 1.0], LightModel::Lean, 0.8, 0.2, 1.0);
        assert!((lean_sdr[0] - 1.0).abs() < 1e-5 && (lean_sdr[1] - 0.5).abs() < 1e-5 && (lean_sdr[2] - 0.25).abs() < 1e-5);
    }

    #[test]
    fn hdr_on_keeps_under_paper_white_equal_to_sdr_scaled_and_is_monotone_to_peak() {
        let cfg = HdrOutput::new(250.0, 1000.0);
        let pw = cfg.safe_paper_white_nits();
        let peak = cfg.peak_linear(); // 4.0
        let (start, desat) = (0.76, 0.15);

        // Real light: inputs in the SDR linear region (under paper white) match SDR scaled to paper white.
        for c in [[0.0, 0.0, 0.0], [0.15, 0.35, 0.55], [0.75, 0.5, 0.25]] {
            let sdr_nits = real_light::tone(c, start, desat).map(|v| v * pw);
            let hdr_nits = tone_hdr_rgb(c, LightModel::Real, start, desat, peak).map(|v| v * pw);
            for ch in 0..3 {
                assert!((hdr_nits[ch] - sdr_nits[ch]).abs() < 1e-4, "real {c:?} ch {ch}: {hdr_nits:?} vs {sdr_nits:?}");
            }
        }
        // Lean light: inputs up to paper white (1.0) match lean SDR (identity) scaled to paper white.
        for c in [[0.0, 0.0, 0.0], [0.4, 0.8, 0.2], [1.0, 0.7, 0.3]] {
            let sdr_nits = c.map(|v| v * pw);
            let hdr_nits = tone_hdr_rgb(c, LightModel::Lean, start, desat, peak).map(|v| v * pw);
            for ch in 0..3 {
                assert!((hdr_nits[ch] - sdr_nits[ch]).abs() < 1e-4, "lean {c:?} ch {ch}: {hdr_nits:?} vs {sdr_nits:?}");
            }
        }

        // Monotonicity up to peak for both real (with desaturation) and lean light.
        for model in [LightModel::Real, LightModel::Lean] {
            let mut prev = [-1.0f32; 3];
            for i in 0..=200 {
                let s = (i as f32) * 0.1;
                let out = tone_hdr_rgb([s, 0.5 * s, 0.25 * s], model, start, desat, peak);
                for ch in 0..3 {
                    assert!(out[ch] >= prev[ch] - 1e-6, "{model:?} ch {ch} at {s}: {} < {}", out[ch], prev[ch]);
                    assert!(out[ch] < peak, "{model:?} ch {ch} at {s}: {} >= {peak}", out[ch]);
                }
                prev = out;
            }
            // Negative / zero channels stay non-negative.
            assert_eq!(tone_hdr_rgb([-1.0, 0.0, -0.5], model, start, desat, peak), [0.0, 0.0, 0.0]);
        }

        // Real light desaturates compressed highlights toward neutral; lean light preserves exact ratios.
        let real_hi = tone_hdr_rgb([6.0, 3.0, 1.5], LightModel::Real, start, desat, peak);
        let lean_hi = tone_hdr_rgb([6.0, 3.0, 1.5], LightModel::Lean, start, desat, peak);
        assert!(real_hi[0] > real_hi[1] && real_hi[1] > real_hi[2], "real preserves hue order: {real_hi:?}");
        assert!(real_hi[2] / real_hi[0] > 0.25, "real desaturates bright highlights: {real_hi:?}");
        assert!((lean_hi[1] / lean_hi[0] - 0.5).abs() < 1e-5 && (lean_hi[2] / lean_hi[0] - 0.25).abs() < 1e-5,
            "lean keeps exact ratios: {lean_hi:?}");
    }

    #[test]
    fn readback_format_and_stride_match_sdr_and_hdr_texel_widths() {
        use crate::wgpu_backend::{readback_bytes_per_pixel, readback_stride};
        assert_eq!(readback_bytes_per_pixel(wgpu::TextureFormat::Rgba8UnormSrgb).unwrap(), 4);
        assert_eq!(readback_bytes_per_pixel(wgpu::TextureFormat::Rgba8Unorm).unwrap(), 4);
        assert_eq!(readback_bytes_per_pixel(wgpu::TextureFormat::Rgba16Float).unwrap(), 8);
        assert!(readback_bytes_per_pixel(wgpu::TextureFormat::R32Float).is_err());
        // Width 100 px: 400 B -> 512 B (SDR), 800 B -> 1024 B (HDR, 256-byte row alignment).
        assert_eq!(readback_stride(100, 4).unwrap(), 512);
        assert_eq!(readback_stride(100, 8).unwrap(), 1024);
        assert_eq!(readback_stride(64, 4).unwrap(), 256);
        assert_eq!(readback_stride(64, 8).unwrap(), 512);
    }
}
