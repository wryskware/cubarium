//! **HORIZON** (Wrysk, 2026-12-05: "the camera doesnt let you rotate high enough to see the
//! sky, and the infinite repeating makes it lag if you do look that far in the distance";
//! then "lets do A, the horizon"): on a torus the map's copies stop at a draw distance from
//! the eye, and how the land ends there is one setting ([`LandEnd`]), Wrysk's look call.
//!
//! - The draw distance rides on the torus haze's machinery (`sky::torus_haze_depths`): its
//!   full-haze distance is where rays stop (`rcore.wgsl`'s `rcGroundExit`), whole laps are
//!   dropped (`mesh_core::haze_reach`) and every drawn pixel (terrain, plants, animals,
//!   water, particles, their bloom light) has become the sky behind it (`rcore_sky.wgsl`'s
//!   `atmos`). [`Horizon::haze_depths`] moves that distance and its fade.
//! - The curve is a view-space bend: every rastered vertex drops by `k d^2` (d its ground
//!   distance from the eye, `k = 1 / (2 R)`, R the small world's radius), as on a world R
//!   voxels round, so far copies sink under a curved horizon. Only where things are drawn
//!   moves: the sim, the cells, their light and shadows are untouched, and the surface
//!   output still names the cell drawn (picking).
//!
//! Rings are never touched: their back wall ends the land.
#![forbid(unsafe_code)]

/// How the land ends at the draw distance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LandEnd {
    /// The picture before HORIZON: the torus haze as configured (`[light] torus_haze_*`), no
    /// bend.
    #[default]
    Today,
    /// The land fades into the sky behind it over [`Horizon::band_worlds`] before the draw
    /// distance.
    Haze,
    /// The ground drops away with distance as on a small world of
    /// [`Horizon::curve_worlds`] map widths' radius; a plain cut at the draw distance.
    Curve,
    /// [`Self::Curve`] on a smaller world ([`Horizon::deep_curve_worlds`]): the first copy of
    /// the map sinks under the horizon.
    CurveDeep,
    /// [`Self::Curve`] with a thin fade ([`Horizon::limb_worlds`]) at the draw distance.
    CurveHaze,
}

/// The horizon's settings (`[light] horizon*`), distances in map widths (the larger side).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Horizon {
    pub end: LandEnd,
    /// The draw distance: ground distance from the eye past which nothing is drawn.
    pub distance_worlds: f32,
    /// [`LandEnd::Haze`]: the fade's width, ending at the draw distance.
    pub band_worlds: f32,
    /// [`LandEnd::CurveHaze`]: the thin fade's width, ending at the draw distance.
    pub limb_worlds: f32,
    /// [`LandEnd::Curve`] and [`LandEnd::CurveHaze`]: the small world's radius.
    pub curve_worlds: f32,
    /// [`LandEnd::CurveDeep`]: the smaller world's radius.
    pub deep_curve_worlds: f32,
}

impl Default for Horizon {
    fn default() -> Self {
        Self::TODAY
    }
}

impl Horizon {
    /// `Today`, with the knobs' defaults for the other ends.
    pub const TODAY: Horizon = Horizon {
        end: LandEnd::Today,
        distance_worlds: 1.5,
        band_worlds: 0.5,
        limb_worlds: 0.15,
        curve_worlds: 2.0,
        deep_curve_worlds: 0.75,
    };

    /// The torus fade's start and full ground distances (voxels from the eye) on a torus
    /// `side` voxels across (its larger side), given `today`'s (the configured torus haze's,
    /// `sky::torus_haze_depths`). Past the full distance nothing is drawn; a start equal to
    /// it is a plain cut.
    pub fn haze_depths(&self, side: f32, today: (f32, f32)) -> (f32, f32) {
        let full = (self.distance_worlds * side).max(0.0);
        let before = |worlds: f32| (full - worlds.max(0.0) * side).max(0.0);
        match self.end {
            LandEnd::Today => today,
            LandEnd::Haze => (before(self.band_worlds), full),
            LandEnd::Curve | LandEnd::CurveDeep => (full, full),
            LandEnd::CurveHaze => (before(self.limb_worlds), full),
        }
    }

    /// The bend's `k` (voxels^-1) on a torus `side` voxels across: a vertex `d` voxels from
    /// the eye over the ground is drawn `k d^2` lower. Zero: flat.
    pub fn bend(&self, side: f32) -> f32 {
        let worlds = match self.end {
            LandEnd::Curve | LandEnd::CurveHaze => self.curve_worlds,
            LandEnd::CurveDeep => self.deep_curve_worlds,
            LandEnd::Today | LandEnd::Haze => return 0.0,
        };
        let radius = worlds * side;
        if radius.is_finite() && radius > 0.0 { 0.5 / radius } else { 0.0 }
    }
}

/// How far `k` drops a point `d` voxels from the eye over the ground, voxels.
pub fn drop(k: f32, d: f32) -> f32 {
    k * d * d
}

/// Where a point is drawn under the bend `k` seen from `eye`: `p` lowered by [`drop`].
pub fn bent(p: [f32; 3], eye: [f32; 3], k: f32) -> [f32; 3] {
    let d2 = (p[0] - eye[0]).powi(2) + (p[2] - eye[2]).powi(2);
    [p[0], p[1] - k * d2, p[2]]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: f32 = 512.0;
    const TODAY: (f32, f32) = (640.0, 1152.0);

    #[test]
    fn today_keeps_the_configured_haze_and_stays_flat() {
        let h = Horizon::default();
        assert_eq!(h.end, LandEnd::Today);
        assert_eq!(h.haze_depths(SIDE, TODAY), TODAY);
        assert_eq!(h.haze_depths(SIDE, (0.0, 0.0)), (0.0, 0.0), "haze off stays off");
        assert_eq!(h.bend(SIDE), 0.0);
    }

    #[test]
    fn every_other_end_stops_the_land_at_the_draw_distance() {
        // 1.5 map widths of a 512 map: 768 voxels.
        for end in [LandEnd::Haze, LandEnd::Curve, LandEnd::CurveDeep, LandEnd::CurveHaze] {
            let h = Horizon { end, ..Horizon::default() };
            let (start, full) = h.haze_depths(SIDE, TODAY);
            assert_eq!(full, 768.0, "{end:?}");
            assert!(start <= full, "{end:?}");
        }
        let haze = Horizon { end: LandEnd::Haze, ..Horizon::default() };
        assert_eq!(haze.haze_depths(SIDE, TODAY).0, 512.0, "a half-width band before 768");
        let limb = Horizon { end: LandEnd::CurveHaze, ..Horizon::default() };
        assert!((limb.haze_depths(SIDE, TODAY).0 - (768.0 - 0.15 * 512.0)).abs() < 1e-3);
        let cut = Horizon { end: LandEnd::Curve, ..Horizon::default() };
        assert_eq!(cut.haze_depths(SIDE, TODAY), (768.0, 768.0), "a plain cut");
        let wide = Horizon { band_worlds: 9.0, ..haze };
        assert_eq!(wide.haze_depths(SIDE, TODAY).0, 0.0, "a band wider than the distance starts at the eye");
    }

    #[test]
    fn the_bend_is_a_small_world_of_the_set_radius() {
        // On a sphere of radius R the ground d away (small d) is d^2 / (2R) below the tangent.
        let h = Horizon { end: LandEnd::Curve, curve_worlds: 2.0, ..Horizon::default() };
        let k = h.bend(SIDE);
        assert!((drop(k, 100.0) - 100.0 * 100.0 / (2.0 * 1024.0)).abs() < 1e-3);
        let deep = Horizon { end: LandEnd::CurveDeep, ..h };
        assert!(deep.bend(SIDE) > k, "the deep curve bends harder");
        assert_eq!(Horizon { end: LandEnd::Haze, ..h }.bend(SIDE), 0.0);
        assert_eq!(Horizon { curve_worlds: 0.0, ..h }.bend(SIDE), 0.0, "no radius: flat");
        // Only height changes, and only with ground distance.
        let eye = [10.0, 50.0, 20.0];
        assert_eq!(bent([10.0, 7.0, 20.0], eye, k), [10.0, 7.0, 20.0]);
        let p = bent([110.0, 7.0, 20.0], eye, k);
        assert_eq!((p[0], p[2]), (110.0, 20.0));
        assert!((p[1] - (7.0 - drop(k, 100.0))).abs() < 1e-4);
    }

    /// The counts the cost is judged by (the report's): a level look over a 512 x 256 x 512
    /// torus from 90 voxels up. Nothing past the draw distance is drawn: every lap kept has
    /// ground within it, a lap wholly past it is dropped, and a ray stops at it.
    #[test]
    fn nothing_past_the_draw_distance_is_drawn_and_the_counts_fall() {
        use crate::wgpu_backend::mesh_core::{haze_reach, laps_2d};
        use crate::wgpu_backend::render_core::camera::{CoreCamera, first_solid};
        let dims = [512.0, 256.0, 512.0];
        let size = (1920, 1080);
        let laps_at = |pitch: f32, end: LandEnd| {
            let h = Horizon { end, ..Horizon::default() };
            let mut cam = CoreCamera::perspective([256.0, 90.0, 256.0], 0.0, 45.0, 35.0, 139.0);
            cam.pitch_deg = pitch;
            let mut view = cam.view(size);
            view.haze_full = h.haze_depths(512.0, TODAY).1;
            view.bend = h.bend(512.0);
            let laps = laps_2d(&view, dims, true, 0.0);
            let kept: Vec<_> = laps.in_view(&view, dims, 0.0).collect();
            for &(kx, kz) in &kept {
                let (x0, z0) = (kx as f32 * 512.0, kz as f32 * 512.0);
                assert!(haze_reach(&view, [x0, 0.0, z0], [x0 + 512.0, 256.0, z0 + 512.0]), "{end:?}: lap {kx},{kz} past the distance");
            }
            // Every lap with ground inside the distance and in the frustum is kept.
            let bare = crate::wgpu_backend::render_core::CoreView { haze_full: 0.0, bend: 0.0, ..view };
            for (kx, kz) in laps_2d(&bare, dims, true, 0.0).in_view(&bare, dims, 0.0) {
                let (x0, z0) = (kx as f32 * 512.0, kz as f32 * 512.0);
                if haze_reach(&view, [x0, 0.0, z0], [x0 + 512.0, 256.0, z0 + 512.0]) {
                    assert!(kept.contains(&(kx, kz)), "{end:?}: lap {kx},{kz} in reach was dropped");
                }
            }
            kept.len()
        };
        let today = laps_at(5.0, LandEnd::Today);
        let haze = laps_at(5.0, LandEnd::Haze);
        let haze_up = laps_at(-10.0, LandEnd::Haze);
        let curve_up = laps_at(-10.0, LandEnd::CurveHaze);
        eprintln!("laps drawn, level look: today {today} (5 deg), haze {haze} (5 deg), haze {haze_up} (-10 deg), curve-haze {curve_up} (-10 deg)");
        assert!(haze <= today && haze_up <= today && curve_up <= today);
        // A level ray over flat ground at 60: cells walked to the cut-off.
        let walked = |reach: f32| first_solid([256.0, 90.0, 256.0], [0.0, 0.0, 1.0], reach, 256, |_, y, _| y < 60).1;
        let (ray_today, ray_haze) = (walked(TODAY.1), walked(768.0));
        eprintln!("cells a level ray walks: today {ray_today}, at 1.5 widths {ray_haze}");
        assert!(ray_haze < ray_today);
    }
}

