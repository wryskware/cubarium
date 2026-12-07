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
//! - The curve is a view-space bend ([`Bend`]): every rastered vertex drops by
//!   `k max(0, d - flat)^2`, `d` its ground distance from the camera's FOCUS (the ground point
//!   it orbits, never the eye: the eye is far above and behind it, 600 voxels back when
//!   orthographic), `flat` the play area round the focus that stays exactly as today, `k = 1
//!   / (2 R)`, R the small world's radius. So the land the player looks at is never moved and
//!   far copies sink under a curved horizon. Only where things are drawn moves: the sim, the
//!   cells, their light and shadows are untouched, and the surface output still names the
//!   cell drawn (picking).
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
    /// The land fades into the sky behind it over [`Horizon::band_vox`] before the draw
    /// distance.
    Haze,
    /// The ground drops away with distance as on a small world of
    /// [`Horizon::curve_vox`] voxels' radius; a plain cut at the draw distance.
    Curve,
    /// [`Self::Curve`] on a smaller world ([`Horizon::deep_curve_vox`]): the first copy of
    /// the map sinks under the horizon.
    CurveDeep,
    /// [`Self::Curve`] with a thin fade ([`Horizon::limb_vox`]) at the draw distance.
    CurveHaze,
}

/// The horizon's settings (`[light] horizon*`), distances in voxels: the config's metres over
/// the world's voxel size (VIEW-DISTANCE: the view is a fixed distance, never a share of the
/// map, so a larger or smaller map shows the same 96 m before the haze is full).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Horizon {
    pub end: LandEnd,
    /// The draw distance: ground distance from the eye past which nothing is drawn, where the
    /// haze is full.
    pub distance_vox: f32,
    /// [`LandEnd::Haze`]: the fade's width, ending at the draw distance.
    pub band_vox: f32,
    /// [`LandEnd::CurveHaze`]: the thin fade's width, ending at the draw distance.
    pub limb_vox: f32,
    /// [`LandEnd::Curve`] and [`LandEnd::CurveHaze`]: the small world's radius.
    pub curve_vox: f32,
    /// [`LandEnd::CurveDeep`]: the smaller world's radius.
    pub deep_curve_vox: f32,
    /// The curves: the radius round the focus that is never bent (the play area).
    pub flat_vox: f32,
}

impl Default for Horizon {
    fn default() -> Self {
        Self::TODAY
    }
}

impl Horizon {
    /// `Today`, with the knobs' defaults for the other ends, in 0.125 m voxels (the config's
    /// 96, 32, 9.6, 128, 48 and 16 m).
    pub const TODAY: Horizon = Horizon {
        end: LandEnd::Today,
        distance_vox: 768.0,
        band_vox: 256.0,
        limb_vox: 76.8,
        curve_vox: 1024.0,
        deep_curve_vox: 384.0,
        flat_vox: 128.0,
    };

    /// The config's distances in metres (`[light] horizon_distance_m`, `horizon_band_m`,
    /// `horizon_limb_m`, `horizon_curve_m`, `horizon_deep_curve_m`, `horizon_flat_m`) on a world
    /// of `voxel_m` metre voxels.
    pub fn from_metres(end: LandEnd, [distance, band, limb, curve, deep_curve, flat]: [f32; 6], voxel_m: f64) -> Horizon {
        let vox = |m: f32| (f64::from(m) / voxel_m) as f32;
        Horizon {
            end,
            distance_vox: vox(distance),
            band_vox: vox(band),
            limb_vox: vox(limb),
            curve_vox: vox(curve),
            deep_curve_vox: vox(deep_curve),
            flat_vox: vox(flat),
        }
    }

    /// The torus fade's start and full ground distances (voxels from the eye), given
    /// `today`'s (the configured torus haze's, `sky::torus_haze_depths`). Past the full
    /// distance nothing is drawn; a start equal to it is a plain cut. The same on any map.
    pub fn haze_depths(&self, today: (f32, f32)) -> (f32, f32) {
        let full = self.distance_vox.max(0.0);
        let before = |width: f32| (full - width.max(0.0)).max(0.0);
        match self.end {
            LandEnd::Today => today,
            LandEnd::Haze => (before(self.band_vox), full),
            LandEnd::Curve | LandEnd::CurveDeep => (full, full),
            LandEnd::CurveHaze => (before(self.limb_vox), full),
        }
    }

    /// The bend centred on the ground point `at` (x, z: the camera's focus). Flat (`k` 0) for
    /// `Today` and `Haze`, or without a radius.
    pub fn bend(&self, at: [f32; 2]) -> Bend {
        let radius = match self.end {
            LandEnd::Curve | LandEnd::CurveHaze => self.curve_vox,
            LandEnd::CurveDeep => self.deep_curve_vox,
            LandEnd::Today | LandEnd::Haze => 0.0,
        };
        let k = if radius.is_finite() && radius > 0.0 { 0.5 / radius } else { 0.0 };
        let flat = self.flat_vox.max(0.0);
        Bend { at, k, flat: if flat.is_finite() { flat } else { 0.0 } }
    }
}

/// **The curve's law**: a point whose ground distance from `at` (the camera's focus) is `d`
/// is drawn `k max(0, d - flat)^2` voxels lower; only its height changes. `k` 0 is flat.
/// On a sphere of radius `R = 1 / (2 k)` the ground `e` past the tangent point lies `e^2 /
/// (2R)` below the tangent plane (small `e`): the land is a small world whose top is the play
/// area round the focus.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bend {
    /// The ground point the drop is measured from (x, z), voxels.
    pub at: [f32; 2],
    /// `1 / (2 R)`, voxels^-1; zero: flat.
    pub k: f32,
    /// The radius round `at` that is never lowered, voxels.
    pub flat: f32,
}

impl Bend {
    /// Whether nothing is lowered.
    pub fn is_flat(&self) -> bool {
        !(self.k > 0.0)
    }

    /// How far a point `d` voxels from [`Self::at`] over the ground is drawn lower, voxels.
    pub fn drop(&self, d: f32) -> f32 {
        if self.is_flat() {
            return 0.0;
        }
        let e = (d - self.flat).max(0.0);
        self.k * e * e
    }

    /// How far point `p` is drawn lower, voxels.
    pub fn drop_at(&self, p: [f32; 3]) -> f32 {
        self.drop((p[0] - self.at[0]).hypot(p[2] - self.at[1]))
    }

    /// Where `p` is drawn: lowered by [`Self::drop_at`].
    pub fn bent(&self, p: [f32; 3]) -> [f32; 3] {
        [p[0], p[1] - self.drop_at(p), p[2]]
    }

    /// The shaders' `vec4` (`bend`: at x, at z, k, flat).
    pub fn row(&self) -> [f32; 4] {
        [self.at[0], self.at[1], self.k.max(0.0), self.flat.max(0.0)]
    }

    /// The same bend measured from the ground point `at` (x, z): the bend a camera whose focus
    /// moved there draws with.
    pub fn centred(&self, at: [f32; 2]) -> Bend {
        Bend { at, ..*self }
    }

    /// **The inverse of [`Self::bent`]**: the world point drawn at `q`. The drop depends on x
    /// and z alone, which the bend never moves, so this is exact.
    pub fn unbent(&self, q: [f32; 3]) -> [f32; 3] {
        [q[0], q[1] + self.drop_at(q), q[2]]
    }

    /// Where the ray from `o` along `d` (drawn space: the camera's own ray) first meets the
    /// level `y = level` as drawn (that level lowered by the drop), for `t` in `from..=to`:
    /// the `t`. Flat, the plane's own crossing. Bent, the first sign change of `o.y + t d.y +
    /// drop - level` on a fine walk, refined by halving (the drawn level is a paraboloid past
    /// the play area, so a ray may meet it twice or, past the curved horizon, not at all).
    pub fn ray_meets_level(&self, o: [f32; 3], d: [f32; 3], level: f32, from: f32, to: f32) -> Option<f32> {
        if !(from <= to) || !o.iter().chain(&d).all(|v| v.is_finite()) || !level.is_finite() {
            return None;
        }
        if self.is_flat() {
            if d[1].abs() < 1e-9 {
                return None;
            }
            let t = (level - o[1]) / d[1];
            return (from..=to).contains(&t).then_some(t);
        }
        let f = |t: f32| o[1] + d[1] * t + self.drop_at([o[0] + d[0] * t, 0.0, o[2] + d[2] * t]) - level;
        // A step of at most a voxel and a half of ray: the drawn level bends far less than
        // that over one step, so no crossing goes unseen but a grazing touch.
        let steps = (((to - from) / 1.5).ceil() as usize).clamp(1, 8192);
        let h = (to - from) / steps as f32;
        let (mut a, mut fa) = (from, f(from));
        if fa == 0.0 {
            return Some(from);
        }
        for i in 1..=steps {
            let b = if i == steps { to } else { from + h * i as f32 };
            let fb = f(b);
            if fa.signum() != fb.signum() || fb == 0.0 {
                let (mut lo, mut hi) = (a, b);
                for _ in 0..32 {
                    let m = 0.5 * (lo + hi);
                    if f(m).signum() == fa.signum() { lo = m } else { hi = m }
                }
                return Some(0.5 * (lo + hi));
            }
            (a, fa) = (b, fb);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: (f32, f32) = (640.0, 1152.0);

    #[test]
    fn today_keeps_the_configured_haze_and_stays_flat() {
        let h = Horizon::default();
        assert_eq!(h.end, LandEnd::Today);
        assert_eq!(h.haze_depths(TODAY), TODAY);
        assert_eq!(h.haze_depths((0.0, 0.0)), (0.0, 0.0), "haze off stays off");
        assert!(h.bend([0.0; 2]).is_flat());
    }

    #[test]
    fn every_other_end_stops_the_land_at_the_draw_distance() {
        // 96 m of 0.125 m voxels: 768 voxels.
        for end in [LandEnd::Haze, LandEnd::Curve, LandEnd::CurveDeep, LandEnd::CurveHaze] {
            let h = Horizon { end, ..Horizon::default() };
            let (start, full) = h.haze_depths(TODAY);
            assert_eq!(full, 768.0, "{end:?}");
            assert!(start <= full, "{end:?}");
        }
        let haze = Horizon { end: LandEnd::Haze, ..Horizon::default() };
        assert_eq!(haze.haze_depths(TODAY).0, 512.0, "a half-width band before 768");
        let limb = Horizon { end: LandEnd::CurveHaze, ..Horizon::default() };
        assert!((limb.haze_depths(TODAY).0 - (768.0 - 76.8)).abs() < 1e-3);
        let cut = Horizon { end: LandEnd::Curve, ..Horizon::default() };
        assert_eq!(cut.haze_depths(TODAY), (768.0, 768.0), "a plain cut");
        let wide = Horizon { band_vox: 9.0 * 512.0, ..haze };
        assert_eq!(wide.haze_depths(TODAY).0, 0.0, "a band wider than the distance starts at the eye");
    }

    #[test]
    fn the_bend_is_a_small_world_round_the_focus_beyond_the_play_area() {
        // Radius R = 1024, play area 128 round the focus.
        let focus = [300.0, 40.0];
        let h = Horizon { end: LandEnd::Curve, curve_vox: 1024.0, flat_vox: 128.0, ..Horizon::default() };
        let b = h.bend(focus);
        assert_eq!(b.at, focus, "measured from the focus, never the eye");
        // Nothing within the play area moves; past it, e^2 / (2R) with e the distance past it.
        for d in [0.0, 64.0, 128.0] {
            assert_eq!(b.drop(d), 0.0, "{d} voxels from the focus");
        }
        assert!((b.drop(228.0) - 100.0 * 100.0 / (2.0 * 1024.0)).abs() < 1e-3);
        assert!(b.drop(512.0) < b.drop(768.0), "grows with distance");
        let deep = Horizon { end: LandEnd::CurveDeep, ..h }.bend(focus);
        assert!(deep.drop(512.0) > b.drop(512.0), "the deep curve bends harder");
        assert!(Horizon { end: LandEnd::Haze, ..h }.bend(focus).is_flat());
        assert!(Horizon { curve_vox: 0.0, ..h }.bend(focus).is_flat(), "no radius: flat");
        // Only height changes, and only with ground distance from the focus.
        let near = [focus[0] + 50.0, 7.0, focus[1] - 60.0];
        assert_eq!(b.bent(near), near, "inside the play area");
        let p = b.bent([focus[0] + 228.0, 7.0, focus[1]]);
        assert_eq!((p[0], p[2]), (focus[0] + 228.0, focus[1]));
        assert!((p[1] - (7.0 - b.drop(228.0))).abs() < 1e-4);
        let up = b.bent([focus[0], 90.0, focus[1] + 228.0]);
        assert!((up[1] - (90.0 - b.drop(228.0))).abs() < 1e-4, "the same at any height");
    }

    #[test]
    fn unbent_undoes_the_bend_and_a_ray_finds_the_drawn_level() {
        // R 1024, play area 128 round the focus (0, 0).
        let b = Bend { at: [0.0, 0.0], k: 0.5 / 1024.0, flat: 128.0 };
        for p in [[0.0, 5.0, 0.0], [300.0, 12.0, -40.0], [-700.0, 3.0, 500.0]] {
            let back = b.unbent(b.bent(p));
            assert!((0..3).all(|i| (back[i] - p[i]).abs() < 1e-3), "{p:?} -> {back:?}");
        }
        // A ray from 40 up falling 1 in 4 along +x meets flat level 0 at x 160, 32 past the
        // play area, where the drawn ground has dropped 32^2 / 2048 = 0.5: it meets the drawn
        // ground a little later (x ~ 162), on the drawn level itself.
        let o = [0.0, 40.0, 0.0];
        let unit = |v: [f32; 3]| { let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt(); v.map(|c| c / l) };
        let d = unit([1.0, -0.25, 0.0]);
        let flat = Bend { k: 0.0, ..b }.ray_meets_level(o, d, 0.0, 0.0, 2000.0).unwrap();
        let t = b.ray_meets_level(o, d, 0.0, 0.0, 2000.0).expect("the falling ray meets the drawn ground");
        let q = [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t];
        assert!(t > flat && q[0] > 160.0 && q[0] < 164.0, "later than the flat crossing: x {}", q[0]);
        assert!(b.unbent(q)[1].abs() < 1e-2, "the point found is drawn level 0: {:?}", b.unbent(q));
        // Falling only 1 in 20, the ray would meet flat ground at x 800, but by then the drawn
        // ground is 220 voxels down: past the curved horizon it never meets it.
        assert!(b.ray_meets_level(o, unit([1.0, -0.05, 0.0]), 0.0, 0.0, 2000.0).is_none());
        // Within the play area the bent answer is the flat one.
        let steep = [1.0 / 2f32.sqrt(), -1.0 / 2f32.sqrt(), 0.0];
        let a = b.ray_meets_level(o, steep, 0.0, 0.0, 2000.0).unwrap();
        assert!((a - 40.0 * 2f32.sqrt()).abs() < 1e-2);
        // A level ray from above the ground never meets it on a flat world, but the curve's
        // ground falls away from it too: no crossing.
        assert_eq!(b.ray_meets_level(o, [1.0, 0.0, 0.0], 0.0, 0.0, 2000.0), None);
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
            view.haze_full = h.haze_depths(TODAY).1;
            view.bend = h.bend(view.bend.at);
            let laps = laps_2d(&view, dims, true, 0.0);
            let kept: Vec<_> = laps.in_view(&view, dims, 0.0).collect();
            for &(kx, kz) in &kept {
                let (x0, z0) = (kx as f32 * 512.0, kz as f32 * 512.0);
                assert!(haze_reach(&view, [x0, 0.0, z0], [x0 + 512.0, 256.0, z0 + 512.0]), "{end:?}: lap {kx},{kz} past the distance");
            }
            // Every lap with ground inside the distance and in the frustum is kept.
            let bare = crate::wgpu_backend::render_core::CoreView { haze_full: 0.0, bend: Bend::default(), ..view };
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

