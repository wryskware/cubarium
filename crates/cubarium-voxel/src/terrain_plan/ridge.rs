//! P3: finite winding spines, offset shoulders, saddles and two receiving hollows.
//! Only authors the shared graph; no raster, water or finished-volume edits.
use super::{BasinIntent, Curve, MacroPlan, Node, NodeKind, Streams};
use crate::Config;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RidgeRecipe {
    /// Shared lowland elevation above the floor, m.
    pub base_m: f64,
    /// Placement cell edge, m. Larger worlds add spines at this physical spacing.
    pub cell_m: f64,
    /// Finite crest length and control-point spacing, m.
    pub crest_length_m: f64,
    /// Maximum distance between crest controls, m.
    pub control_spacing_m: f64,
    /// Crest uplift and compact cross-section support, m.
    pub relief_m: f64,
    /// Compact crest cross-section support, m.
    pub crest_width_m: f64,
    /// Spine orientation, radians in the x/z plane.
    pub yaw_rad: f64,
    /// Transverse crest wander amplitude and wavelength, m.
    pub wander_m: f64,
    /// Wavelength of the transverse crest wander, m.
    pub wavelength_m: f64,
    /// Compact shoulder widths on the negative and positive flanks, m.
    pub flank_width_m: [f64; 2],
    /// Shoulder offsets from the crest and uplift, m, by flank.
    pub flank_offset_m: [f64; 2],
    /// Shoulder uplift on each flank, m.
    pub flank_relief_m: [f64; 2],
    /// Saddle spacing, radius and downward relief, m.
    pub saddle_spacing_m: f64,
    /// Compact support of each lowered saddle, m.
    pub saddle_radius_m: f64,
    /// Downward saddle relief, m.
    pub saddle_depth_m: f64,
    /// Spur spacing, transverse length by flank, support and uplift, m.
    pub spur_spacing_m: f64,
    /// Transverse spur length on each flank, m.
    pub spur_length_m: [f64; 2],
    /// Compact spur support, m.
    pub spur_width_m: f64,
    /// Spur uplift, m.
    pub spur_relief_m: f64,
    /// Fractional irregularity in feature spacing, shoulder supports and spur lengths.
    pub irregularity: f64,
    /// Tributary head distance from crest, support and incision, m.
    pub tributary_head_m: f64,
    /// Compact tributary cross-section support, m.
    pub tributary_width_m: f64,
    /// Tributary incision below the uncut slope, m.
    pub tributary_depth_m: f64,
    /// Tributary mouth spread along the basin, m.
    pub mouth_spread_m: f64,
    /// Two bowl offsets in the along/across spine frame, m.
    pub basin_offset_m: [[f64; 2]; 2],
    /// Compact bowl supports, depths and desired water planes, m.
    pub basin_radius_m: [f64; 2],
    /// Depth of each receiving hollow below lowland, m.
    pub basin_depth_m: [f64; 2],
    /// Desired finite water surface of each hollow, m above the floor.
    pub basin_level_m: [f64; 2],
    /// Spring position in the along/across spine frame, m.
    pub spring_offset_m: [f64; 2],
}
impl Default for RidgeRecipe {
    fn default() -> Self {
        Self {
            base_m: 2.5,
            cell_m: 64.0,
            crest_length_m: 36.0,
            control_spacing_m: 3.0,
            relief_m: 4.0,
            crest_width_m: 5.5,
            yaw_rad: 0.3,
            wander_m: 3.0,
            wavelength_m: 28.0,
            flank_width_m: [8.0, 14.0],
            flank_offset_m: [2.0, 4.0],
            flank_relief_m: [2.0, 2.5],
            saddle_spacing_m: 12.0,
            saddle_radius_m: 4.0,
            saddle_depth_m: 2.0,
            spur_spacing_m: 10.0,
            spur_length_m: [7.0, 11.0],
            spur_width_m: 4.0,
            spur_relief_m: 1.0,
            irregularity: 0.3,
            tributary_head_m: 3.0,
            tributary_width_m: 2.0,
            tributary_depth_m: 0.5,
            mouth_spread_m: 4.0,
            basin_offset_m: [[-9.0, -17.0], [10.0, 19.0]],
            basin_radius_m: [10.0, 8.0],
            basin_depth_m: [1.75, 1.5],
            basin_level_m: [1.75, 1.875],
            spring_offset_m: [-8.0, -9.0],
        }
    }
}
impl RidgeRecipe {
    pub(crate) fn validate(&self, c: &Config) -> anyhow::Result<()> {
        use anyhow::ensure;
        let cells = (c.width as f64 * c.voxel_m / self.cell_m).floor().max(1.0)
            * (c.depth as f64 * c.voxel_m / self.cell_m).floor().max(1.0);
        ensure!(
            cells <= 256.0,
            "ridge placement exceeds bounded feature budget"
        );
        for spacing in [
            self.control_spacing_m,
            self.saddle_spacing_m,
            self.spur_spacing_m,
        ] {
            ensure!(
                self.crest_length_m / spacing <= 256.0,
                "ridge spacing exceeds bounded feature budget"
            );
        }
        Ok(())
    }
    /// Lay out independent physical-size spines; only the first bowl is aquifer-connected.
    pub fn layout(&self, c: &Config, streams: &Streams) -> MacroPlan {
        let mut p = MacroPlan {
            origin_m: [0.0; 2],
            base_m: self.base_m,
            nodes: vec![],
            curves: vec![],
            basins: vec![],
            frames: vec![],
            spring_m: [0.0; 2],
        };
        let extent = [c.width as f64 * c.voxel_m, c.depth as f64 * c.voxel_m];
        // Floor keeps placement cells at least cell_m apart; never stretch a feature.
        let count = extent.map(|m| (m / self.cell_m).floor().max(1.0) as usize);
        for z in 0..count[1] {
            for x in 0..count[0] {
                let id = z * count[0] + x;
                let seed = crate::mix(c.seed ^ streams.layout ^ id as u64);
                let phase = unit(seed) * std::f64::consts::TAU;
                let centre = [
                    (x as f64 + 0.5) * extent[0] / count[0] as f64,
                    (z as f64 + 0.5) * extent[1] / count[1] as f64,
                ];
                let (sin, cos) = self.yaw_rad.sin_cos();
                let place = |along: f64, across: f64| {
                    [
                        centre[0] + along * cos - across * sin,
                        centre[1] + along * sin + across * cos,
                    ]
                };
                let spine = |along: f64| {
                    self.wander_m
                        * (std::f64::consts::TAU * along / self.wavelength_m + phase).sin()
                        + self.control_spacing_m
                            * self.irregularity
                            * (std::f64::consts::TAU * along / self.saddle_spacing_m + phase).sin()
                };
                let curve = |points_m, width_m, relief_m| Curve {
                    points_m,
                    winding: [0, 0],
                    width_m,
                    relief_m,
                };
                let steps = (self.crest_length_m / self.control_spacing_m).ceil() as usize;
                let controls = |offset: f64| {
                    (0..=steps)
                        .map(|i| {
                            let t = self.crest_length_m * (i as f64 / steps as f64 - 0.5);
                            place(
                                t,
                                spine(t)
                                    + offset
                                        * (1.0
                                            + self.irregularity
                                                * (std::f64::consts::TAU * t
                                                    / self.saddle_spacing_m
                                                    + phase
                                                    + offset.signum())
                                                .sin()),
                            )
                        })
                        .collect::<Vec<_>>()
                };
                // A constant-width distance sweep is a generalized cylinder: its
                // inflection band becomes a flat back along each straight chord.
                // Overlapping C2 radial shoulders curve in BOTH surface directions.
                shoulders(
                    &mut p,
                    controls(0.0),
                    NodeKind::Peak,
                    self.crest_width_m,
                    self.relief_m,
                    self.irregularity,
                    phase,
                );
                for side in 0..2 {
                    let sign = if side == 0 { -1.0 } else { 1.0 };
                    shoulders(
                        &mut p,
                        controls(sign * self.flank_offset_m[side]),
                        NodeKind::Shoulder,
                        self.flank_width_m[side],
                        self.flank_relief_m[side],
                        self.irregularity,
                        phase + sign,
                    );
                    let bowl = self.basin_offset_m[side];
                    let position_m = place(bowl[0], bowl[1]);
                    p.nodes.push(Node {
                        kind: NodeKind::Basin,
                        position_m,
                        radius_m: self.basin_radius_m[side],
                        relief_m: -self.basin_depth_m[side],
                    });
                    p.basins.push(BasinIntent {
                        position_m,
                        level_m: self.basin_level_m[side],
                        principal: id == 0 && side == 0,
                    });
                    let n = (self.crest_length_m / self.spur_spacing_m).floor() as usize;
                    for j in 0..n {
                        let u = unit(crate::mix(seed ^ (2 * j + side + 1) as u64));
                        let t = self.crest_length_m * ((j as f64 + 0.5) / n as f64 - 0.5)
                            + (u - 0.5) * self.spur_spacing_m * self.irregularity;
                        let length =
                            self.spur_length_m[side] * (1.0 + (u - 0.5) * self.irregularity);
                        let end = t + (u - 0.5) * self.spur_spacing_m;
                        p.curves.push(curve(
                            curved_course(
                                place(t, spine(t)),
                                place(end, spine(t) + sign * length),
                                self.spur_width_m,
                                phase + sign * u,
                                c.voxel_m,
                                true,
                            ),
                            self.spur_width_m,
                            self.spur_relief_m,
                        ));
                        // Stagger the incisions between spurs; each bends towards its own bowl.
                        let head = t + self.spur_spacing_m * 0.5;
                        let a = [head, spine(head) + sign * self.tributary_head_m];
                        // Join the receiving bank, rather than stacking every cut
                        // at the bowl bottom. The remaining bowl slope descends to storage.
                        let mouth = [bowl[0] + (u - 0.5) * self.mouth_spread_m, bowl[1]];
                        let delta = [a[0] - mouth[0], a[1] - mouth[1]];
                        let distance = delta[0].hypot(delta[1]).max(f64::EPSILON);
                        let reach = (self.basin_radius_m[side] - self.tributary_width_m).max(0.0);
                        let b = [
                            mouth[0] + delta[0] / distance * reach,
                            mouth[1] + delta[1] / distance * reach,
                        ];
                        p.curves.push(curve(
                            curved_course(
                                place(a[0], a[1]),
                                place(b[0], b[1]),
                                self.tributary_width_m,
                                phase + sign * u * std::f64::consts::TAU,
                                c.voxel_m,
                                false,
                            ),
                            self.tributary_width_m,
                            -self.tributary_depth_m,
                        ));
                    }
                }
                let n = (self.crest_length_m / self.saddle_spacing_m).floor() as usize;
                for j in 0..n {
                    let t = self.crest_length_m * ((j as f64 + 0.5) / n as f64 - 0.5);
                    p.nodes.push(Node {
                        kind: NodeKind::Saddle,
                        position_m: place(t, spine(t)),
                        radius_m: self.saddle_radius_m,
                        relief_m: -self.saddle_depth_m,
                    });
                }
                if id == 0 {
                    p.spring_m = place(self.spring_offset_m[0], self.spring_offset_m[1]);
                }
            }
        }
        p
    }
}

/// Compact masses, normalized for overlap rather than increasing the configured
/// uplift when controls are made denser. Width variation warps the cross-profile;
/// there is no extruded straight crest or constant-offset shoulder edge.
fn shoulders(
    plan: &mut MacroPlan,
    points: Vec<[f64; 2]>,
    kind: NodeKind,
    width: f64,
    relief: f64,
    irregularity: f64,
    phase: f64,
) {
    let radii: Vec<_> = (0..points.len())
        .map(|i| width * (1.0 + irregularity * (phase + i as f64).sin()).max(f64::EPSILON))
        .collect();
    for (i, &position_m) in points.iter().enumerate() {
        let overlap: f64 = points
            .iter()
            .zip(&radii)
            .map(|(q, radius)| {
                let r = (q[0] - position_m[0]).hypot(q[1] - position_m[1]) / radius;
                (1.0 - r).max(0.0).powi(4) * (1.0 + 4.0 * r)
            })
            .sum();
        plan.nodes.push(Node {
            kind,
            position_m,
            radius_m: radii[i],
            relief_m: relief / overlap,
        });
    }
}

/// Smooth meanders in a local chord frame, pinned at the head and receiving bank.
/// Curvature is resolved to subvoxel chord error; adding an intermediate point
/// on a straight spur (or leaving two long tributary chords) cannot do this.
fn curved_course(
    a: [f64; 2],
    b: [f64; 2],
    width: f64,
    phase: f64,
    cell: f64,
    bow_short_spur: bool,
) -> Vec<[f64; 2]> {
    let delta = [b[0] - a[0], b[1] - a[1]];
    let length = delta[0].hypot(delta[1]);
    if length <= f64::EPSILON {
        return vec![a, b];
    }
    // Bend at the same physical scale as the cross-profile, seated at both ends.
    let bend = width.max(cell).min(length / std::f64::consts::PI);
    // A short spur cannot fit a full width-scale meander. Give it one bow,
    // with seeded handedness: a partial oscillation can cancel the seating
    // envelope and leave a ruled spur. A circular bow also keeps curvature at
    // the ends, where a sine bow flattens. Long courses retain width-scale turns.
    let short = bow_short_spur && length / bend <= std::f64::consts::TAU;
    let radius = length * length / (8.0 * bend) + bend * 0.5;
    // Keep the mean bend's side from the meander. Tributaries retain their
    // alternating turns down to the receiving bank.
    let handedness = (length / (2.0 * bend) + phase).sin().signum();
    let step = (cell * bend).sqrt() * 0.5;
    let steps = (length / step).ceil().clamp(2.0, 256.0) as usize;
    (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            let offset = if short {
                let along = length * (t - 0.5);
                handedness * ((radius * radius - along * along).max(0.0).sqrt() - (radius - bend))
            } else {
                bend * (std::f64::consts::PI * t).sin() * (length * t / bend + phase).sin()
            };
            [
                a[0] + t * delta[0] - offset * delta[1] / length,
                a[1] + t * delta[1] + offset * delta[0] / length,
            ]
        })
        .collect()
}
fn unit(seed: u64) -> f64 {
    (seed >> 11) as f64 / ((1u64 << 53) as f64)
}

pub(crate) fn rows() -> Vec<crate::registry::Row> {
    use crate::registry::{Range, Row};
    let (p, n, a) = (Range::positive(), Range::nonneg(), Range::any());
    [
        ("base_m", "m", p, "shared lowland elevation"),
        ("cell_m", "m", p, "physical spacing of added spines"),
        ("crest_length_m", "m", p, "finite crest length"),
        ("control_spacing_m", "m", p, "maximum spine control spacing"),
        ("relief_m", "m", n, "crest uplift"),
        ("crest_width_m", "m", p, "compact crest support"),
        ("yaw_rad", "radians", a, "spine rotation"),
        ("wander_m", "m", n, "crest transverse wander"),
        ("wavelength_m", "m", p, "crest wander wavelength"),
        ("flank_width_m.*", "m", p, "unequal shoulder supports"),
        ("flank_offset_m.*", "m", n, "shoulder offsets"),
        ("flank_relief_m.*", "m", n, "shoulder uplift"),
        ("saddle_spacing_m", "m", p, "saddle spacing"),
        ("saddle_radius_m", "m", p, "compact saddle support"),
        ("saddle_depth_m", "m", n, "saddle lowering"),
        ("spur_spacing_m", "m", p, "spur spacing"),
        ("spur_length_m.*", "m", p, "spur length by flank"),
        ("spur_width_m", "m", p, "compact spur support"),
        ("spur_relief_m", "m", n, "spur uplift"),
        (
            "irregularity",
            "fraction",
            Range::fraction(),
            "spacing and length irregularity",
        ),
        ("tributary_head_m", "m", p, "tributary head offset"),
        ("tributary_width_m", "m", p, "compact tributary support"),
        ("tributary_depth_m", "m", n, "tributary incision"),
        ("mouth_spread_m", "m", n, "tributary mouth spread"),
        ("basin_offset_m.*.*", "m", a, "bowl offsets in spine frame"),
        ("basin_radius_m.*", "m", p, "compact bowl supports"),
        ("basin_depth_m.*", "m", p, "bowl depths"),
        ("basin_level_m.*", "m", p, "desired finite water planes"),
        (
            "spring_offset_m.*",
            "m",
            a,
            "principal spring in spine frame",
        ),
    ]
    .into_iter()
    .map(|(key, unit, range, what)| {
        Row::new(
            format!("world.landform.planned.ridge.{key}"),
            unit,
            range,
            what,
        )
        .optional()
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain_plan::{Settings, fields, finish::audit_containment, prepare};
    use crate::{Erosion, Landform, Topology, World};

    fn fixture() -> (Config, Settings) {
        let c = Config {
            width: 64,
            depth: 64,
            height: 40,
            voxel_m: 0.125,
            topology: Topology::Torus,
            ..Config::default()
        };
        // Authored miniature, independent of the recipe defaults and visual tuning.
        let r = RidgeRecipe {
            base_m: 1.5,
            cell_m: 8.0,
            crest_length_m: 4.5,
            control_spacing_m: 0.375,
            relief_m: 0.8,
            crest_width_m: 0.6875,
            yaw_rad: 0.0,
            wander_m: 0.0,
            wavelength_m: 3.5,
            flank_width_m: [1.0, 1.75],
            flank_offset_m: [0.25, 0.5],
            flank_relief_m: [0.25, 0.3125],
            saddle_spacing_m: 1.5,
            saddle_radius_m: 0.5,
            saddle_depth_m: 0.5,
            spur_spacing_m: 1.25,
            spur_length_m: [0.875, 1.375],
            spur_width_m: 0.5,
            spur_relief_m: 0.125,
            irregularity: 0.3,
            tributary_head_m: 0.375,
            tributary_width_m: 0.25,
            tributary_depth_m: 0.0625,
            mouth_spread_m: 0.5,
            basin_offset_m: [[-1.125, -2.125], [1.25, 2.375]],
            basin_radius_m: [1.25, 1.0],
            basin_depth_m: [0.75, 0.625],
            basin_level_m: [1.25, 1.25],
            spring_offset_m: [-1.0, -1.125],
        };
        let mut s = Settings {
            ridge: Some(r),
            random_translation: false,
            erosion: Erosion::NONE,
            tidy_passes: 0,
            coarse_cell_m: 0.25,
            channel_width_m: 0.25,
            channel_max_cut_m: 0.5,
            channel_smooth_m: 0.25,
            shell_m: 0.25,
            ..Settings::default()
        };
        s.fields.broad_m = 0.0;
        s.fields.ridged_m = 0.0;
        s.fields.warp_m = 0.0;
        s.fields.mantle_m = 0.125;
        s.water.min_lake_m2 = 0.05;
        s.water.min_stream_m = 0.0;
        s.plan = s.layout(&c);
        (c, s)
    }

    /// Longest subpath fitting a straight line within the unavoidable half-cell
    /// diagonal quantization error. Chords have arbitrary bearings, not just D8.
    fn straight_reach(points: &[[f64; 2]], cell: f64) -> f64 {
        let mut longest = 0.0_f64;
        for a in 0..points.len() {
            for b in a + 1..points.len() {
                let d = [points[b][0] - points[a][0], points[b][1] - points[a][1]];
                let length = d[0].hypot(d[1]);
                if length <= longest {
                    continue;
                }
                let error = points[a..=b]
                    .iter()
                    .map(|q| {
                        ((q[0] - points[a][0]) * d[1] - (q[1] - points[a][1]) * d[0]).abs() / length
                    })
                    .fold(0.0_f64, f64::max);
                if error <= cell * std::f64::consts::FRAC_1_SQRT_2 {
                    longest = length;
                }
            }
        }
        longest
    }

    /// Least-squares local plane, with a maximum (not mean) residual in metres.
    /// A centred square makes the normal equations diagonal, including on seams.
    fn plane_residual(c: &Config, height: &[i32], x: i64, z: i64, radius: i64) -> f64 {
        let at = |dx: i64, dz: i64| {
            let (cx, cz) = c.wrap().col(x + dx, z + dz).unwrap();
            height[(cz * c.width + cx) as usize] as f64 * c.voxel_m
        };
        let mut sum = [0.0; 4];
        let mut square = 0.0;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let h = at(dx, dz);
                sum[0] += h;
                sum[1] += dx as f64 * h;
                sum[2] += dz as f64 * h;
                sum[3] += 1.0;
                square += (dx * dx) as f64;
            }
        }
        let mean = sum[0] / sum[3];
        let slope = [sum[1] / square, sum[2] / square];
        let mut residual = 0.0_f64;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                residual = residual
                    .max((at(dx, dz) - mean - dx as f64 * slope[0] - dz as f64 * slope[1]).abs());
            }
        }
        residual
    }

    #[test]
    fn surface_metrics_detect_ruled_grooves_at_arbitrary_bearings_and_flat_slopes() {
        let cell = 0.125;
        for direction in [[1.0, 0.0], [0.0, 1.0], [1.0, 1.0], [2.0, 1.0], [3.0, 2.0]] {
            let points: Vec<_> = (0..17)
                .map(|i| direction.map(|d| i as f64 * cell * d))
                .collect();
            assert!(straight_reach(&points, cell) >= 16.0 * cell);
        }
        let (c, _) = fixture();
        let plane: Vec<_> = (0..c.depth)
            .flat_map(|z| (0..c.width).map(move |x| 2 * x as i32 + z as i32))
            .collect();
        assert!(plane_residual(&c, &plane, 32, 32, 8) < 1e-12);
    }

    #[test]
    fn finished_ridge_has_no_long_straight_crease_or_shoulder_sized_planar_flank() {
        let (mut c, mut s) = fixture();
        // Authored relief fixture resolves the incisions by three vertical cells;
        // the original miniature's half-cell cuts cannot measure a voxel groove.
        c.height = 64;
        let r = s.ridge.as_mut().unwrap();
        r.relief_m = 2.0;
        r.flank_relief_m = [1.0, 1.25];
        r.spur_relief_m = 0.375;
        r.tributary_depth_m = 0.375;
        r.saddle_depth_m = 0.75;
        r.wander_m = 0.375;
        s.channel_smooth_m = 0.5;
        // Same physical limit as channel::course: two smoothing supports. A
        // plane may not cover one entire compact shoulder (diameter squared).
        let limit = 2.0 * s.channel_smooth_m;
        let r = s.ridge.as_ref().unwrap();
        let patch_radius = (r.flank_width_m[0].min(r.flank_width_m[1]) / c.voxel_m).ceil() as i64;
        for (seed, yaw) in [(1, 0.0), (2, 0.3)] {
            c.seed = seed;
            s.ridge.as_mut().unwrap().yaw_rad = yaw;
            let r = s.ridge.as_ref().unwrap();
            let p = s.layout(&c);
            let finished = prepare(&c, &s, &p).unwrap();
            let mut uncut = p.clone();
            uncut.curves.retain(|curve| curve.relief_m >= 0.0);
            let before = prepare(&c, &s, &uncut).unwrap();
            let incision: Vec<_> = before
                .volume
                .surface
                .iter()
                .zip(&finished.volume.surface)
                .map(|(a, b)| f64::from(a - b) * c.voxel_m)
                .collect();
            let mut no_spurs = p.clone();
            no_spurs.curves.retain(|curve| curve.relief_m < 0.0);
            let before = prepare(&c, &s, &no_spurs).unwrap();
            let uplift: Vec<_> = finished
                .volume
                .surface
                .iter()
                .zip(&before.volume.surface)
                .map(|(a, b)| f64::from(a - b) * c.voxel_m)
                .collect();
            let mut longest = 0.0_f64;
            let mut resolved = 0;
            for (curve_id, curve) in p.curves.iter().enumerate() {
                let signal = if curve.relief_m < 0.0 {
                    &incision
                } else {
                    &uplift
                };
                let mut trace = Vec::new();
                for (i, &q) in curve.points_m.iter().enumerate() {
                    let a = curve.points_m[i.saturating_sub(1)];
                    let b = curve.points_m[(i + 1).min(curve.points_m.len() - 1)];
                    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
                    let normal = [-(b[1] - a[1]) / length, (b[0] - a[0]) / length];
                    let reach = (curve.width_m / c.voxel_m).ceil() as i64;
                    let mut best = None;
                    for offset in -reach..=reach {
                        let q = [
                            q[0] + offset as f64 * c.voxel_m * normal[0],
                            q[1] + offset as f64 * c.voxel_m * normal[1],
                        ];
                        let (x, z) = c
                            .wrap()
                            .col(
                                (q[0] / c.voxel_m).floor() as i64,
                                (q[1] / c.voxel_m).floor() as i64,
                            )
                            .unwrap();
                        let depth = signal[(z * c.width + x) as usize];
                        // Ties use the nearest resolved column, not a side of
                        // the quantized trench. The heights decide its location.
                        if depth >= c.voxel_m
                            && best.as_ref().is_none_or(|&(h, d, _)| {
                                depth > h || (depth == h && offset.abs() < d)
                            })
                        {
                            best = Some((
                                depth,
                                offset.abs(),
                                [
                                    (q[0] / c.voxel_m).floor() * c.voxel_m,
                                    (q[1] / c.voxel_m).floor() * c.voxel_m,
                                ],
                            ));
                        }
                    }
                    if let Some((_, _, point)) = best {
                        resolved += 1;
                        if trace.last() != Some(&point) {
                            trace.push(point);
                        }
                    } else {
                        longest = longest.max(straight_reach(&trace, c.voxel_m));
                        trace.clear();
                    }
                }
                let reach = straight_reach(&trace, c.voxel_m);
                if reach > limit {
                    eprintln!(
                        "seed={seed} curve={curve_id} relief={} reach={reach} authored={:?} trace={trace:?}",
                        curve.relief_m, curve.points_m
                    );
                }
                longest = longest.max(reach);
            }
            assert!(resolved > 0, "fixture must resolve finished tributary cuts");
            assert!(
                longest <= limit,
                "seed={seed} straight crease={longest}m limit={limit}m"
            );
            let mut patches = 0;
            let mut minimum_residual = f64::INFINITY;
            let (sin, cos) = yaw.sin_cos();
            for z in 0..c.depth {
                for x in 0..c.width {
                    let dx = (x as f64 + 0.5 - c.width as f64 * 0.5) * c.voxel_m;
                    let dz = (z as f64 + 0.5 - c.depth as f64 * 0.5) * c.voxel_m;
                    let along = dx * cos + dz * sin;
                    let across = -dx * sin + dz * cos;
                    let h = finished.volume.surface[(z * c.width + x) as usize] as f64 * c.voxel_m;
                    if along.abs() < r.crest_length_m * 0.5
                        && across.abs() > r.crest_width_m
                        && h > r.base_m + r.flank_relief_m[0].min(r.flank_relief_m[1]) * 0.5
                    {
                        patches += 1;
                        let residual = plane_residual(
                            &c,
                            &finished.volume.surface,
                            x as i64,
                            z as i64,
                            patch_radius,
                        );
                        minimum_residual = minimum_residual.min(residual);
                        assert!(
                            residual >= c.voxel_m,
                            "seed={seed} planar flank at ({x},{z}): residual={residual}m < cell={}m",
                            c.voxel_m
                        );
                    }
                }
            }
            assert!(patches > 0, "fixture must contain raised flank patches");
            println!(
                "seed={seed} finished straight_reach_m={longest} limit_m={limit} flank_patches={patches} min_plane_residual_m={minimum_residual} cell_m={}",
                c.voxel_m
            );
        }
    }

    #[test]
    fn ridge_has_unequal_flanks_lowered_saddles_and_two_sided_tributaries() {
        let (c, mut s) = fixture();
        let p = s.layout(&c);
        let sampler = fields::Sampler::new(&c, &p, &s);
        let height = |q| sampler.sample(q, c.voxel_m).0;
        let mut no_saddles = p.clone();
        no_saddles.nodes.retain(|n| n.kind != NodeKind::Saddle);
        let before = fields::Sampler::new(&c, &no_saddles, &s);
        let (sin, cos) = s.ridge.as_ref().unwrap().yaw_rad.sin_cos();
        for saddle in p.nodes.iter().filter(|n| n.kind == NodeKind::Saddle) {
            let [x, z] = saddle.position_m;
            let low = height([x, z]);
            assert!((low - before.sample([x, z], c.voxel_m).0 - saddle.relief_m).abs() < 1e-12);
            // Compact shoulders have individual summits, so the support edge
            // need not be high ground. A pass must sit below adjacent high
            // ground on BOTH sides within its authored support, along the spine.
            let steps = (saddle.radius_m / c.voxel_m).ceil() as usize;
            for sign in [-1.0, 1.0] {
                let high = (1..=steps)
                    .map(|i| {
                        let d = sign * saddle.radius_m * i as f64 / steps as f64;
                        height([x + d * cos, z + d * sin])
                    })
                    .fold(f64::NEG_INFINITY, f64::max);
                assert!(
                    low < high,
                    "saddle at {x},{z}: {low} >= adjacent high {high}"
                );
            }
        }
        let r = s.ridge.as_ref().unwrap();
        for side in 0..2 {
            let sign = if side == 0 { -1.0 } else { 1.0 };
            let valleys: Vec<_> = p
                .curves
                .iter()
                .filter(|k| k.relief_m < 0.0 && (k.points_m[0][1] - 4.0) * sign > 0.0)
                .collect();
            assert!(!valleys.is_empty());
            for valley in valleys {
                let mut uncut = p.clone();
                uncut.curves.retain(|k| k.relief_m >= 0.0);
                let before = fields::Sampler::new(&c, &uncut, &s);
                let q = valley.points_m[0];
                assert!(height(q) < before.sample(q, c.voxel_m).0);
                assert!(height(q) > height(*valley.points_m.last().unwrap()));
            }
        }
        let r = r.clone();
        s.ridge.as_mut().unwrap().spur_relief_m = 0.0;
        s.ridge.as_mut().unwrap().tributary_depth_m = 0.0;
        s.ridge.as_mut().unwrap().saddle_depth_m = 0.0;
        let mut p = s.layout(&c);
        p.nodes
            .retain(|n| matches!(n.kind, NodeKind::Peak | NodeKind::Shoulder));
        let a = fields::Sampler::new(&c, &p, &s);
        let reach = r.flank_width_m[0];
        assert!(
            a.sample([4.0, 4.0 + reach], c.voxel_m).0 > a.sample([4.0, 4.0 - reach], c.voxel_m).0
        );
    }

    #[test]
    fn ridge_periodic_values_slopes_and_geology_cross_both_seams() {
        let (c, s) = fixture();
        let mut p = s.layout(&c);
        p.origin_m = [-p.basins[0].position_m[0], -p.basins[0].position_m[1]];
        let sampler = fields::Sampler::new(&c, &p, &s);
        for q in [[0.0, 0.0], [0.0, 0.3], [0.4, 0.0]] {
            for shift in [[8.0, 0.0], [0.0, 8.0], [8.0, 8.0]] {
                let h = |p| sampler.sample(p, c.voxel_m).0;
                let v = [q[0] + shift[0], q[1] + shift[1]];
                assert!((h(q) - h(v)).abs() < 1e-10);
                for axis in 0..2 {
                    let slope = |mut p: [f64; 2]| {
                        p[axis] += 1e-4;
                        let a = h(p);
                        p[axis] -= 2e-4;
                        (a - h(p)) / 2e-4
                    };
                    assert!((slope(q) - slope(v)).abs() < 1e-8);
                }
                assert!(
                    (sampler.strata(q).hardness(1.0) - sampler.strata(v).hardness(1.0)).abs()
                        < 1e-10
                );
            }
        }
    }

    #[test]
    fn ridge_finished_voxels_basins_spills_and_routes_translate_across_seams() {
        let (c, s) = fixture();
        let p = s.layout(&c);
        let a = prepare(&c, &s, &p).unwrap();
        assert_eq!(a.sites.len(), p.basins.len());
        for site in &a.sites {
            assert!(site.capacity_m3 > 0.0);
            assert!(site.level_y as f64 * c.voxel_m <= a.basins.basins[site.basin].spill_m);
            audit_containment(&a.volume, &site.columns, site.level_y).unwrap();
        }
        let routes = a.walk_routes(0.5);
        assert!(routes.iter().any(|r| r.round_x && r.seam_x && r.seam_z));
        for shift in [[33, 0], [0, 35], [33, 35]] {
            let mut translated = p.clone();
            translated.origin_m = shift.map(|n| n as f64 * c.voxel_m);
            let b = prepare(&c, &s, &translated).unwrap();
            for z in 0..c.depth {
                for x in 0..c.width {
                    for y in 0..c.height {
                        assert_eq!(
                            a.volume.material[c.index(x as i64, y, z)],
                            b.volume.material[c.index(
                                ((x + shift[0]) % c.width) as i64,
                                y,
                                (z + shift[1]) % c.depth
                            )]
                        );
                    }
                }
            }
            for (sa, sb) in a.sites.iter().zip(&b.sites) {
                assert_eq!(sa.level_y, sb.level_y);
                assert!((sa.capacity_m3 - sb.capacity_m3).abs() < 1e-10);
            }
            for (ra, rb) in a.river.iter().zip(&b.river) {
                assert_eq!(
                    ((ra.0 + shift[0]) % c.width, (ra.1 + shift[1]) % c.depth),
                    *rb
                );
            }
            assert_eq!(routes, b.walk_routes(0.5));
        }
    }

    #[test]
    fn ridge_finite_water_survives_short_rest_with_closed_ledger_and_walk_gate() {
        let (mut c, s) = fixture();
        let want = s.water.min_lake_m2;
        c.landform = Landform::Planned(s);
        let mut world = World::new(c);
        world.settle(3);
        assert!(crate::hydrate::lake(&world).visible_m2 >= want);
        assert!(world.view().total_residual().abs() < 1e-8);
        assert!(crate::walk::around_the_torus(&world, 0.5));
    }

    #[test]
    fn ridge_preset_resolves_overrides_and_larger_world_adds_fixed_size_features() {
        let text = "width=512\ndepth=512\nheight=128\nvoxel_m=0.125\ntopology='torus'\n[landform]\npreset='terrain-ridge'\n[landform.ridge]\nrelief_m=3.25\n";
        let mut c = crate::world_config_from_table(text.parse().unwrap()).unwrap();
        let Landform::Planned(ref s) = c.landform else {
            panic!("planned ridge")
        };
        let r = s.ridge.as_ref().unwrap();
        assert_eq!(r.relief_m, 3.25);
        let a = s.layout(&c);
        c.width *= 2;
        c.depth *= 2;
        let b = s.layout(&c);
        assert!(b.curves.len() > a.curves.len());
        assert_eq!(a.curves[0].width_m, b.curves[0].width_m);
        assert_eq!(b.basins.iter().filter(|b| b.principal).count(), 1);
        // All new knobs are ordinary registry leaves.
        crate::registry::world().check(&c).unwrap();
    }
}
