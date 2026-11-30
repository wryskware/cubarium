//! WATER-V2 (2026-10-25, `design/water-v2-2026-10-25.md`): the free camera's water drawn from
//! what the frame already holds instead of traced through the voxel world per pixel
//! (`shaders/rcore_water_screen.wgsl`'s `waterScreen`, in place of `waterShade` and
//! `waterExtra`). The low-level default stays traced: with both [`super::CoreLook::water_screen`]
//! and [`super::CoreLook::water_weather`] `None`, it draws today's water.
//!
//! - The mirror is a bounded march over the frame's depth (screen space), fading to the sky
//!   passes' sky where it leaves the picture or runs out; Fresnel sets its share.
//! - Through the water: the colour already drawn behind the surface at a ripple-shifted pixel,
//!   absorbed and tinted along the path to it in today's water colours.
//! - Ripples: a few scrolling noise layers on the frame clock, drifting with the plants' breeze
//!   ([`crate::plants::Breeze`]) and stronger in its gusts. The simulation's water is untouched.
//! - One sun query a pixel; a highlight off the ripples facing the sun.
//!
//! The app defaults to weather-driven interpolation of [`ScreenWater::PRESETS`].
//! `[water.tune]` may override fields on all three anchors.

use serde::{Deserialize, Serialize};

use crate::plants::Breeze;

/// Ripple layers the shader sums (`MWS_LAYERS`): three round ones and the wind's streaks.
pub const LAYERS: usize = 4;
/// Rows of four floats the shade block (`MwCam.ws`) carries for the screen water.
pub(crate) const ROWS: usize = 7 + 4 * LAYERS;

pub mod weather;
pub use weather::{WeatherInputs, WeatherWater};
/// The lattice period in z of a layer on a world that does not wrap in z (voxels): any whole
/// number of cells works there, so long as the drift's offset wraps with it.
const RING_Z_PERIOD: f32 = 1024.0;

/// The screen water's numbers. A look for Wrysk to pick; none of them is decided.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenWater {
    /// The mirror's strength: today's reflection gain (`[light] water_reflect`) times this.
    pub mirror: f32,
    /// The mirror's share looking straight down (Fresnel's F0; today's is 0.02).
    pub mirror_floor: f32,
    /// How far the round ripple layers tilt the surface (a slope), longest layer first.
    pub ripple_tilt: [f32; 3],
    /// Their wavelengths, voxels (rounded so a whole number fits round the world).
    pub ripple_voxels: [f32; 3],
    /// Voxels a second each drifts.
    pub ripple_speed: [f32; 3],
    /// Each one's heading from the breeze's way, degrees.
    pub ripple_heading: [f32; 3],
    /// What a full gust of the breeze adds to the round layers' tilt (times their own).
    pub gust: f32,
    /// The wind's streaks: their tilt at a full gust (0: none), their width across the wind
    /// (voxels), how many times longer they are along it, and how fast they drift with it.
    pub streak_tilt: f32,
    pub streak_voxels: f32,
    pub streak_stretch: f32,
    pub streak_speed: f32,
    /// How far the floor seen through the water shifts, voxels a voxel of path at full tilt,
    /// and the most it may shift (voxels).
    pub refraction: f32,
    pub refraction_max: f32,
    /// How clear the water is: today's absorption divided by this (1: today's).
    pub clarity: f32,
    /// The sun's highlight: today's glint strength (`[light] water_glint`) times this; how
    /// tight its mirror glint is (a specular exponent); and, as today's glints do with the
    /// sun on the camera's side, a highlight on the ripples leaning most toward the sun (an
    /// exponent on how far a ripple leans that way over the steepest a layer leans; 0: none).
    pub sun_glint: f32,
    pub sun_tightness: f32,
    pub sun_facing: f32,
    /// Today's foam and rain rings, times these (1: today's).
    pub foam: f32,
    pub rings: f32,
    /// The mirror's march: at most this many steps, at least this many pixels a step, over at
    /// most `march_reach` voxels; a hit may lie up to `march_thickness` voxels behind what the
    /// frame shows; it fades to the sky over `march_edge_px` pixels at the picture's edge.
    pub march_steps: u32,
    pub march_px: f32,
    pub march_reach: f32,
    pub march_thickness: f32,
    pub march_edge_px: f32,
}

impl ScreenWater {
    /// The presets' names, as `[water] look` takes them.
    pub const PRESETS: [&'static str; 3] = ["calm", "lake", "lively"];

    /// Closest to today: a strong mirror, faint ripples.
    pub fn calm() -> Self {
        Self {
            mirror: 1.0,
            mirror_floor: 0.02,
            ripple_tilt: [0.025, 0.015, 0.008],
            ripple_voxels: [7.0, 3.1, 1.3],
            ripple_speed: [0.25, 0.18, 0.12],
            ripple_heading: [0.0, 40.0, -55.0],
            gust: 0.6,
            streak_tilt: 0.0,
            streak_voxels: 2.0,
            streak_stretch: 8.0,
            streak_speed: 0.4,
            refraction: 0.02,
            refraction_max: 0.15,
            clarity: 1.0,
            sun_glint: 1.0,
            sun_tightness: 400.0,
            sun_facing: 8.0,
            foam: 1.0,
            rings: 1.0,
            march_steps: 24,
            march_px: 2.0,
            march_reach: 96.0,
            march_thickness: 3.0,
            march_edge_px: 48.0,
        }
    }

    /// Moderate ripples, Fresnel, clearly see-through near the shore.
    pub fn lake() -> Self {
        Self {
            mirror: 0.9,
            ripple_tilt: [0.06, 0.04, 0.02],
            ripple_voxels: [5.0, 2.3, 1.0],
            ripple_speed: [0.45, 0.3, 0.2],
            gust: 1.0,
            streak_tilt: 0.03,
            refraction: 0.08,
            refraction_max: 0.5,
            clarity: 2.0,
            sun_tightness: 160.0,
            sun_facing: 5.0,
            ..Self::calm()
        }
    }

    /// Stronger wind ripples and streaks.
    pub fn lively() -> Self {
        Self {
            mirror: 0.8,
            ripple_tilt: [0.11, 0.07, 0.04],
            ripple_voxels: [4.0, 1.9, 0.8],
            ripple_speed: [0.8, 0.55, 0.35],
            gust: 1.6,
            streak_tilt: 0.12,
            streak_voxels: 1.5,
            streak_stretch: 10.0,
            streak_speed: 1.2,
            refraction: 0.1,
            refraction_max: 0.6,
            clarity: 1.5,
            sun_glint: 1.3,
            sun_tightness: 90.0,
            sun_facing: 4.0,
            ..Self::calm()
        }
    }

    /// The preset named `name` ([`Self::PRESETS`]).
    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "calm" => Some(Self::calm()),
            "lake" => Some(Self::lake()),
            "lively" => Some(Self::lively()),
            _ => None,
        }
    }

    /// Interpolate continuous knobs; march counts are shared by the three anchors.
    pub fn mix(self, b: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        if t == 0.0 { return self; }
        if t == 1.0 { return b; }
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        Self {
            mirror: lerp(self.mirror, b.mirror),
            mirror_floor: lerp(self.mirror_floor, b.mirror_floor),
            gust: lerp(self.gust, b.gust),
            streak_tilt: lerp(self.streak_tilt, b.streak_tilt),
            streak_voxels: lerp(self.streak_voxels, b.streak_voxels),
            streak_stretch: lerp(self.streak_stretch, b.streak_stretch),
            streak_speed: lerp(self.streak_speed, b.streak_speed),
            refraction: lerp(self.refraction, b.refraction),
            refraction_max: lerp(self.refraction_max, b.refraction_max),
            clarity: lerp(self.clarity, b.clarity),
            sun_glint: lerp(self.sun_glint, b.sun_glint),
            sun_tightness: lerp(self.sun_tightness, b.sun_tightness),
            sun_facing: lerp(self.sun_facing, b.sun_facing),
            foam: lerp(self.foam, b.foam),
            rings: lerp(self.rings, b.rings),
            march_px: lerp(self.march_px, b.march_px),
            march_reach: lerp(self.march_reach, b.march_reach),
            march_thickness: lerp(self.march_thickness, b.march_thickness),
            march_edge_px: lerp(self.march_edge_px, b.march_edge_px),
            ripple_tilt: std::array::from_fn(|i| lerp(self.ripple_tilt[i], b.ripple_tilt[i])),
            ripple_voxels: std::array::from_fn(|i| lerp(self.ripple_voxels[i], b.ripple_voxels[i])),
            ripple_speed: std::array::from_fn(|i| lerp(self.ripple_speed[i], b.ripple_speed[i])),
            ripple_heading: std::array::from_fn(|i| lerp(self.ripple_heading[i], b.ripple_heading[i])),
            march_steps: self.march_steps,
        }
    }

    /// The ripple layers at `frame`: three round, then the streaks.
    pub fn layers(&self, frame: &ScreenFrame) -> [Layer; LAYERS] {
        let sign = if frame.breeze.sweeps < 0 { -1.0 } else { 1.0 };
        let round = |i: usize| {
            let h = self.ripple_heading[i].to_radians();
            let v = [sign * h.cos() * self.ripple_speed[i], h.sin() * self.ripple_speed[i]];
            Layer::new(frame, [self.ripple_voxels[i]; 2], v, self.ripple_tilt[i], false)
        };
        let along = self.streak_voxels * self.streak_stretch.max(1.0);
        let streaks = Layer::new(frame, [along, self.streak_voxels], [sign * self.streak_speed, 0.0], self.streak_tilt, true);
        [round(0), round(1), round(2), streaks]
    }

    /// The rows of the shade block (`MwCam.ws`, `rcore_water_screen.wgsl` names each).
    pub(crate) fn block(&self, frame: &ScreenFrame) -> [[f32; 4]; ROWS] {
        let b = &frame.breeze;
        let period = b.period_s.max(0.0);
        let flutter = if b.flutter_s > 0.0 { (b.flutter.clamp(0.0, 1.0), (frame.seconds / b.flutter_s).rem_euclid(1.0)) } else { (0.0, 0.0) };
        let wave = |phase: f64, depth: f64| 1.0 - depth + depth * 0.5 * (1.0 + (std::f64::consts::TAU * phase).sin());
        let peak = if b.peak_s > 0.0 { wave(frame.seconds / b.peak_s, b.peak_vary.clamp(0.0, 1.0)) } else { 1.0 };
        let rain = (1.0 + b.shower_gain * f64::from(frame.rain[1]) + b.storm_gain * f64::from(frame.rain[2])).max(0.0);
        let at = if period > 0.0 { frame.seconds.rem_euclid(period) } else { 0.0 };
        let mut rows = [[0.0f32; 4]; ROWS];
        rows[0] = [self.mirror, self.mirror_floor, self.refraction, self.clarity.max(1e-3)];
        rows[1] = [self.sun_glint, self.sun_tightness.max(1.0), self.foam, self.rings];
        rows[2] = [self.march_steps.clamp(1, 256) as f32, self.march_reach.max(0.0), self.march_thickness.max(0.0), self.march_edge_px.max(1.0)];
        rows[3] = [self.gust, self.sun_facing.max(0.0), 0.0, (peak * rain) as f32];
        rows[4] = [at as f32, period as f32, b.rise_s.max(0.0) as f32, b.hold_s.max(0.0) as f32];
        rows[5] = [b.fall_s.max(0.0) as f32, b.sweeps as f32, flutter.0 as f32, flutter.1 as f32];
        rows[6] = [b.flutter_waves as f32, self.march_px.max(0.25), self.refraction_max.max(0.0), 0.0];
        for (i, l) in self.layers(frame).iter().enumerate() {
            rows[7 + 2 * i] = [l.size[0], l.size[1], l.offset[0], l.offset[1]];
            rows[8 + 2 * i] = [l.cells[0] as f32, l.cells[1] as f32, l.tilt, if l.streak { 1.0 } else { 0.0 }];
        }
        rows
    }
}

/// What the screen water's frame depends on beyond its numbers.
#[derive(Clone, Copy, Debug)]
pub struct ScreenFrame {
    /// The frame clock, seconds (`FrameClock::seconds`).
    pub seconds: f64,
    /// The plants' breeze: its gusts swell the ripples, its way is theirs.
    pub breeze: Breeze,
    /// How much drizzle, shower and downpour is falling (the breeze's rain gains).
    pub rain: [f32; 3],
    /// The world's width and depth, voxels, and whether it wraps in z (a torus).
    pub world: [u32; 2],
    pub wrap_z: bool,
}

/// One ripple layer's lattice now: cells round the world each way, their size (voxels), and
/// where its drift has carried it (voxels, wrapped to the lattice's period so the pattern
/// is the same and a long run keeps its precision).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub cells: [u32; 2],
    pub size: [f32; 2],
    pub offset: [f32; 2],
    pub tilt: f32,
    pub streak: bool,
}

impl Layer {
    /// A layer of about `voxels` wavelength each way, drifting at `velocity` (voxels a second
    /// along x and z): a whole number of cells round the world in x (and in z on a torus), so
    /// it meets itself at the seams.
    fn new(frame: &ScreenFrame, voxels: [f32; 2], velocity: [f32; 2], tilt: f32, streak: bool) -> Self {
        let whole = |period: f32, want: f32| ((period / want.max(1e-3)).round() as u32).max(1);
        let w = frame.world[0].max(1) as f32;
        let period_z = if frame.wrap_z { frame.world[1].max(1) as f32 } else { RING_Z_PERIOD };
        let cells = [whole(w, voxels[0]), whole(period_z, voxels[1])];
        let size = [w / cells[0] as f32, period_z / cells[1] as f32];
        let wrap = |v: f32, period: f32| (f64::from(v) * frame.seconds).rem_euclid(f64::from(period)) as f32;
        Self { cells, size, offset: [wrap(velocity[0], w), wrap(velocity[1], period_z)], tilt, streak }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seconds: f64, wrap_z: bool) -> ScreenFrame {
        ScreenFrame { seconds, breeze: Breeze::default(), rain: [0.0; 3], world: [512, 384], wrap_z }
    }

    #[test]
    fn layers_fit_the_world_whole_and_wrap_their_drift() {
        for wrap_z in [false, true] {
            let f = frame(12_345.678, wrap_z);
            let period_z = if wrap_z { 384.0 } else { RING_Z_PERIOD };
            for l in ScreenWater::lively().layers(&f) {
                assert!((l.cells[0] as f32 * l.size[0] - 512.0).abs() < 1e-3, "{l:?}");
                assert!((l.cells[1] as f32 * l.size[1] - period_z).abs() < 1e-2, "{l:?}");
                assert!((0.0..512.0).contains(&l.offset[0]) && (0.0..period_z).contains(&l.offset[1]), "{l:?}");
            }
        }
    }

    #[test]
    fn a_whole_period_of_drift_lands_where_it_started() {
        let w = ScreenWater { ripple_speed: [2.0, 0.5, 0.25], ripple_heading: [0.0; 3], streak_speed: 4.0, ..ScreenWater::lake() };
        let at = |s: f64| w.layers(&frame(s, true));
        // 512 / 2 = 256 s carries the first layer once round x; it has no z drift.
        let (a, b) = (at(10.0), at(10.0 + 256.0));
        assert!((a[0].offset[0] - b[0].offset[0]).abs() < 1e-2, "{:?} {:?}", a[0], b[0]);
        assert!((a[0].offset[1] - b[0].offset[1]).abs() < 1e-2);
        // The streaks drift along the breeze alone.
        assert_eq!(a[3].offset[1], 0.0);
        assert!(a[3].streak && !a[0].streak);
    }

    #[test]
    fn the_breeze_way_turns_the_drift() {
        let mut f = frame(3.0, false);
        let w = ScreenWater { ripple_heading: [0.0; 3], ..ScreenWater::lake() };
        let east = w.layers(&f)[0].offset[0];
        f.breeze.sweeps = -1;
        let west = w.layers(&f)[0].offset[0];
        // +v t and -v t round the same period.
        assert!(((east + west) - 512.0).abs() < 1e-3 || (east + west).abs() < 1e-3, "{east} {west}");
    }

    #[test]
    fn the_shader_block_has_the_rows_the_host_writes() {
        let pass = include_str!("../../../shaders/rcore_water_pass.wgsl");
        assert!(pass.contains(&format!("ws: array<vec4<f32>, {ROWS}>")), "MwCam.ws is not {ROWS} rows");
        let screen = include_str!("../../../shaders/rcore_water_screen.wgsl");
        assert!(screen.contains(&format!("const MWS_LAYERS = {}u;", 2 * LAYERS)));
        assert!(super::super::super::mesh_core::water::WATER.contains("fn waterScreen("));
    }

    #[test]
    fn presets_are_named_and_differ() {
        for name in ScreenWater::PRESETS {
            assert!(ScreenWater::preset(name).is_some(), "{name}");
        }
        assert!(ScreenWater::preset("today").is_none());
        let [a, b, c] = ScreenWater::PRESETS.map(|n| ScreenWater::preset(n).unwrap());
        assert!(a != b && b != c && a != c);
    }

    #[test]
    fn the_block_carries_the_numbers_it_was_given() {
        let w = ScreenWater { mirror: 0.37, march_steps: 9, ..ScreenWater::calm() };
        let rows = w.block(&frame(1.0, false));
        assert_eq!(rows[0][0], 0.37);
        assert_eq!(rows[2][0], 9.0);
        // Rain makes the breeze stronger, never weaker.
        let mut wet = frame(1.0, false);
        wet.rain = [0.0, 1.0, 1.0];
        assert!(w.block(&wet)[3][3] >= rows[3][3]);
    }
}
