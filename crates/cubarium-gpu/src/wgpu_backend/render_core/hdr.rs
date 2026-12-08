//! **HDR-OUTPUT**: display output format and HDR tone-mapping parameters for [`super::RenderCore`].
//!
//! Plain game: the core already computes linear Rec.709 scene radiance in `Rgba16Float`. When HDR
//! output is off (the default), the resolve writes `Rgba8UnormSrgb` unchanged. When HDR output is
//! on, the resolve writes display-referred linear Rec.709 into `Rgba16Float` where `1.0` is SDR
//! reference white (`paper_white_nits`) and highlights roll smoothly toward `peak_linear =
//! peak_nits / paper_white_nits` (the exact convention Godot 4.7's `use_hdr_2d` linear 2D buffer
//! and `COLOR_SPACE_REC709_LINEAR` swapchain blit expect).

/// Default SDR reference white ("paper white") luminance, nits (cd/m²).
pub const DEFAULT_PAPER_WHITE_NITS: f32 = 200.0;
/// Default HDR peak display luminance, nits (cd/m²).
pub const DEFAULT_PEAK_NITS: f32 = 1000.0;
/// Linear level below which the HDR tone step is an exact 1:1 identity so diffuse colours keep
/// their art-directed brightness and hue without darkening.
pub const SHOULDER_KNEE: f32 = 0.8;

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

    /// Packed uniform block for `shaders/rcore_post.wgsl` (`@group(1) @binding(0) var<uniform> hdr`):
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

/// CPU mirror of `toneHdr` in `shaders/rcore_post.wgsl` for a scalar max-channel intensity `l`:
/// exact 1:1 identity up to `knee = min(SHOULDER_KNEE, peak_linear * SHOULDER_KNEE)`, then a
/// C1-continuous hyperbolic shoulder approaching `peak_linear` with unit slope at `knee`.
pub fn tone_hdr_scalar(l: f32, peak_linear: f32) -> f32 {
    if !l.is_finite() || l <= 0.0 {
        return 0.0;
    }
    let peak = if peak_linear.is_finite() { peak_linear.max(1.0) } else { 1.0 };
    let knee = SHOULDER_KNEE.min(peak * SHOULDER_KNEE);
    if l <= knee {
        return l;
    }
    let headroom = (peak - knee).max(1e-4);
    let d = l - knee;
    knee + headroom * d / (d + headroom)
}

/// CPU mirror of `toneHdr` in `shaders/rcore_post.wgsl`: hue-preserving max-channel shoulder map
/// from linear scene Rec.709 colour to display-referred linear Rec.709 (`1.0` = paper white,
/// bounded by `peak_linear`).
pub fn tone_hdr_rgb(c: [f32; 3], peak_linear: f32) -> [f32; 3] {
    let r = if c[0].is_finite() { c[0].max(0.0) } else { 0.0 };
    let g = if c[1].is_finite() { c[1].max(0.0) } else { 0.0 };
    let b = if c[2].is_finite() { c[2].max(0.0) } else { 0.0 };
    let peak = if peak_linear.is_finite() { peak_linear.max(1.0) } else { 1.0 };
    let l = r.max(g).max(b);
    if l <= 0.0 {
        return [0.0; 3];
    }
    let mapped = tone_hdr_scalar(l, peak);
    let scale = mapped / l;
    [r * scale, g * scale, b * scale]
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn hdr_tone_step_matches_hand_worked_values_under_paper_white_and_peak() {
        // Paper white 200 nits, peak 1000 nits -> peak_linear = 5.0, knee = 0.8, headroom = 4.2.
        let peak_1000 = HdrOutput::new(200.0, 1000.0).peak_linear();
        assert_eq!(peak_1000, 5.0);
        assert_eq!(tone_hdr_scalar(0.0, peak_1000), 0.0);
        assert_eq!(tone_hdr_scalar(0.5, peak_1000), 0.5, "below knee: exact identity");
        assert_eq!(tone_hdr_scalar(0.8, peak_1000), 0.8, "at knee: exact identity");
        // Hand-worked: l = 5.0 -> d = 4.2 = headroom -> 0.8 + 4.2 * (4.2 / 8.4) = 0.8 + 2.1 = 2.9.
        assert!((tone_hdr_scalar(5.0, peak_1000) - 2.9).abs() < 1e-5);
        // Hand-worked: l = 2.0 -> d = 1.2 -> 0.8 + 4.2 * 1.2 / 5.4 = 0.8 + 0.9333333 = 1.7333333.
        assert!((tone_hdr_scalar(2.0, peak_1000) - (0.8 + 4.2 * 1.2 / 5.4)).abs() < 1e-5);
        // Highlights exceed SDR white (1.0) while staying strictly below peak_linear.
        assert!(tone_hdr_scalar(2.0, peak_1000) > 1.0);
        assert!(tone_hdr_scalar(1000.0, peak_1000) < peak_1000);

        // Paper white 200 nits, peak 400 nits -> peak_linear = 2.0, knee = 0.8, headroom = 1.2.
        // Hand-worked: l = 2.0 -> d = 1.2 = headroom -> 0.8 + 0.6 = 1.4.
        let peak_400 = HdrOutput::new(200.0, 400.0).peak_linear();
        assert!((tone_hdr_scalar(2.0, peak_400) - 1.4).abs() < 1e-5);
        assert!(tone_hdr_scalar(2.0, peak_400) < tone_hdr_scalar(2.0, peak_1000));

        // Zero headroom (200/200 -> peak_linear = 1.0): knee = 0.8, headroom = 0.2.
        // Hand-worked: l = 1.0 -> d = 0.2 = headroom -> 0.8 + 0.1 = 0.9.
        let peak_sdr = HdrOutput::new(200.0, 200.0).peak_linear();
        assert!((tone_hdr_scalar(1.0, peak_sdr) - 0.9).abs() < 1e-5);
        assert!(tone_hdr_scalar(100.0, peak_sdr) < 1.0);
    }

    #[test]
    fn hdr_tone_step_is_monotonic_bounded_and_hue_preserving() {
        let peak = HdrOutput::new(200.0, 1000.0).peak_linear();
        let mut prev = -1.0f32;
        for i in 0..=200 {
            let l = (i as f32) * 0.1;
            let m = tone_hdr_scalar(l, peak);
            assert!(m >= prev, "monotonic at {l}: {m} < {prev}");
            assert!(m < peak, "bounded below peak at {l}: {m} >= {peak}");
            prev = m;
        }
        // Coloured highlight (4.0, 2.0, 1.0): ratios 4:2:1 preserved exactly, max channel mapped.
        let out = tone_hdr_rgb([4.0, 2.0, 1.0], peak);
        assert!((out[0] - tone_hdr_scalar(4.0, peak)).abs() < 1e-5);
        assert!((out[1] - out[0] * 0.5).abs() < 1e-5);
        assert!((out[2] - out[0] * 0.25).abs() < 1e-5);
        // Negative / zero channels stay non-negative.
        assert_eq!(tone_hdr_rgb([-1.0, 0.0, -0.5], peak), [0.0, 0.0, 0.0]);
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
