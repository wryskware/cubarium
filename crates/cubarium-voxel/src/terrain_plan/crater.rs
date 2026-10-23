//! P5: a displaced lobed bowl inside an unequal necklace of compact rim masses.
//! Authors only MacroPlan; shared erosion, protected shells, water and finishing apply.
//! Direction: astra-terrain-generators-2026-10-23 §3 and Art Direction v0.1 §5–6.
use super::{BasinIntent, FeatureFrame, MacroPlan, Node, NodeKind, Opening, Streams};
use crate::Config;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CraterRecipe {
    /// Exterior lowland elevation, m above floor.
    pub base_m: f64,
    /// Physical placement spacing; larger worlds add craters, m.
    pub cell_m: f64,
    /// Major rim radius, m, and minor/major axis ratio.
    pub rim_radius_m: f64,
    pub rim_aspect: f64,
    /// Orientation of major axis and low saddle, radians.
    pub yaw_rad: f64,
    /// Compact rim shoulder support and uplift, m.
    pub rim_width_m: f64,
    pub rim_relief_m: f64,
    /// Maximum spacing of overlapping shoulder controls, m.
    pub control_spacing_m: f64,
    /// Mean arc spacing and extra uplift of unequal peaks, m.
    pub peak_spacing_m: f64,
    pub peak_relief_m: f64,
    /// Fractional variation of radius, width, peak height and spacing.
    pub irregularity: f64,
    /// Major bowl support, minor/major ratio, depth below base and displacement, m.
    pub bowl_radius_m: f64,
    pub bowl_aspect: f64,
    pub bowl_depth_m: f64,
    pub bowl_offset_m: [f64; 2],
    /// Water plane above floor, m; actual spill caps it downstream.
    pub lake_level_m: f64,
    /// Width of the low rim gap along the arc, m. Controls rim continuity.
    pub saddle_width_m: f64,
    /// Compact lip support and uplift above base, m.
    pub saddle_radius_m: f64,
    pub saddle_relief_m: f64,
    /// Shallow inner wet bench support and lowering, m.
    pub marsh_width_m: f64,
    pub marsh_depth_m: f64,
    /// Curved inner tributary support, incision, bend and fraction of rim radius at mouth.
    pub tributary_width_m: f64,
    pub tributary_depth_m: f64,
    pub tributary_bend_m: f64,
    pub tributary_end: f64,
    /// Receiving exterior hollow: offset along major axis, support, depth and finite level, m.
    pub outer_offset_m: f64,
    pub outer_radius_m: f64,
    pub outer_depth_m: f64,
    pub outer_level_m: f64,
    /// Spring along inner slope, as fractions of the rim's local axes.
    pub spring_fraction: [f64; 2],
    /// Hall width/height/depth and floor above lowland, m.
    pub hall_size_m: [f64; 3],
    pub hall_floor_m: f64,
}
impl Default for CraterRecipe {
    fn default() -> Self {
        Self {
            base_m: 3.0,
            cell_m: 64.0,
            rim_radius_m: 17.0,
            rim_aspect: 0.82,
            yaw_rad: 0.37,
            rim_width_m: 9.0,
            rim_relief_m: 3.0,
            control_spacing_m: 2.0,
            peak_spacing_m: 10.0,
            peak_relief_m: 2.5,
            irregularity: 0.32,
            bowl_radius_m: 16.0,
            bowl_aspect: 0.72,
            bowl_depth_m: 1.75,
            bowl_offset_m: [-1.5, 1.0],
            lake_level_m: 2.625,
            saddle_width_m: 14.0,
            saddle_radius_m: 5.0,
            saddle_relief_m: 0.25,
            marsh_width_m: 6.0,
            marsh_depth_m: 0.35,
            tributary_width_m: 1.5,
            tributary_depth_m: 0.5,
            tributary_bend_m: 2.0,
            tributary_end: 0.48,
            outer_offset_m: 27.0,
            outer_radius_m: 7.0,
            outer_depth_m: 1.75,
            outer_level_m: 2.625,
            spring_fraction: [-0.5, -0.45],
            hall_size_m: [3.0, 1.5, 4.0],
            hall_floor_m: 1.0,
        }
    }
}
impl CraterRecipe {
    pub(crate) fn validate(&self, c: &Config) -> anyhow::Result<()> {
        use anyhow::ensure;
        let count =
            [c.width, c.depth].map(|n| (n as f64 * c.voxel_m / self.cell_m).floor().max(1.0));
        ensure!(
            count[0] * count[1] <= 256.0,
            "crater placement exceeds feature budget"
        );
        ensure!(
            self.irregularity < 1.0,
            "crater irregularity must leave positive supports"
        );
        ensure!(
            self.tributary_end > 0.0 && self.tributary_end < 1.0,
            "tributary mouth must lie inside rim"
        );
        ensure!(
            self.saddle_width_m < PI * self.rim_radius_m,
            "low saddle must leave an enclosing rim"
        );
        let longest_course =
            self.rim_radius_m * (1.0 + self.irregularity * 0.5) * (1.0 - self.tributary_end)
                + self.bowl_offset_m[0].hypot(self.bowl_offset_m[1])
                + 2.0 * self.tributary_bend_m;
        ensure!(
            longest_course / self.control_spacing_m <= 256.0,
            "crater tributary exceeds control budget"
        );
        let offset = self.bowl_radius_m * (1.0 - self.bowl_aspect);
        let radius = self.bowl_radius_m * self.bowl_aspect;
        let overlap = 2.0 * kernel(offset / radius) + kernel(offset * self.irregularity / radius);
        ensure!(
            overlap > f64::EPSILON,
            "bowl lobes must overlap their intent"
        );
        for spacing in [self.control_spacing_m, self.peak_spacing_m] {
            ensure!(
                TAU * self.rim_radius_m / spacing <= 256.0,
                "crater spacing exceeds feature budget"
            );
        }
        Ok(())
    }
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
        let count = extent.map(|m| (m / self.cell_m).floor().max(1.0) as usize);
        for z in 0..count[1] {
            for x in 0..count[0] {
                let id = z * count[0] + x;
                let seed = crate::mix(c.seed ^ streams.layout ^ id as u64);
                let phase = unit(seed) * TAU;
                let centre = [
                    (x as f64 + 0.5) * extent[0] / count[0] as f64,
                    (z as f64 + 0.5) * extent[1] / count[1] as f64,
                ];
                let (sin, cos) = self.yaw_rad.sin_cos();
                let place = |q: [f64; 2]| {
                    [
                        centre[0] + q[0] * cos - q[1] * sin,
                        centre[1] + q[0] * sin + q[1] * cos,
                    ]
                };
                let ring = |angle: f64| {
                    let r = self.rim_radius_m
                        * (1.0 + self.irregularity * 0.5 * (2.0 * angle + phase).sin());
                    [r * angle.cos(), r * self.rim_aspect * angle.sin()]
                };
                let continuity = |angle: f64| {
                    let arc = angle.sin().atan2(angle.cos()).abs() * self.rim_radius_m;
                    let t = ((arc - self.saddle_width_m * 0.5) / self.rim_width_m).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                };
                let n = (TAU * self.rim_radius_m / self.control_spacing_m)
                    .ceil()
                    .max(8.0) as usize;
                let masses: Vec<_> = (0..n)
                    .map(|i| {
                        let angle = TAU * i as f64 / n as f64;
                        let q = ring(angle);
                        let width = self.rim_width_m
                            * (1.0 + self.irregularity * (3.0 * angle + phase).sin());
                        (
                            place(q),
                            width,
                            self.rim_relief_m
                                * continuity(angle)
                                * (1.0 + self.irregularity * (angle + phase).cos()),
                        )
                    })
                    .collect();
                normalized(&mut p, &masses, NodeKind::Shoulder);
                let peaks = (TAU * self.rim_radius_m / self.peak_spacing_m)
                    .floor()
                    .max(3.0) as usize;
                for i in 0..peaks {
                    let u = unit(crate::mix(seed ^ (i + 1) as u64));
                    let angle =
                        TAU * (i as f64 + 0.5 + self.irregularity * (u - 0.5)) / peaks as f64;
                    let width = self.rim_width_m * (1.0 + self.irregularity * (2.0 * u - 1.0));
                    p.nodes.push(Node {
                        kind: NodeKind::Peak,
                        position_m: place(ring(angle)),
                        radius_m: width,
                        relief_m: self.peak_relief_m
                            * continuity(angle)
                            * (1.0 + self.irregularity * (angle + phase).sin()),
                    });
                    // Unequally spaced inner courses bend in a local chord frame. The
                    // shared spline is sampled into compact cuts, with a fan at both ends.
                    // No constant-depth sweep can continue beyond the inner rim's support.
                    if continuity(angle) > 0.5 {
                        let head = ring(angle);
                        let end = [
                            head[0] * self.tributary_end + self.bowl_offset_m[0],
                            head[1] * self.tributary_end + self.bowl_offset_m[1],
                        ];
                        let d = [end[0] - head[0], end[1] - head[1]];
                        let length = d[0].hypot(d[1]);
                        let steps = (length / self.control_spacing_m).ceil().max(4.0) as usize;
                        let controls: Vec<_> = (0..=steps)
                            .map(|j| {
                                let t = j as f64 / steps as f64;
                                let bow = self.tributary_bend_m
                                    * (PI * t).sin()
                                    * (TAU * t + phase + angle).sin();
                                place([
                                    head[0] + t * d[0] - bow * d[1] / length,
                                    head[1] + t * d[1] + bow * d[0] / length,
                                ])
                            })
                            .collect();
                        let course = super::channel::smooth(&controls, 1.0, c.voxel_m);
                        // Decimate only for compact-node density; the shared spline resolved
                        // every chord first. Two supports overlap along the entire course.
                        let stride = ((self.tributary_width_m / c.voxel_m) * 2.0)
                            .floor()
                            .max(1.0) as usize;
                        let cuts: Vec<_> = course
                            .iter()
                            .enumerate()
                            .step_by(stride)
                            .map(|(j, &q)| {
                                let t = j as f64 / (course.len() - 1) as f64;
                                (
                                    q,
                                    self.tributary_width_m
                                        * (1.0 + self.irregularity * (PI * t).sin()),
                                    -self.tributary_depth_m * (PI * t).sin().powi(2),
                                )
                            })
                            .collect();
                        normalized(&mut p, &cuts, NodeKind::Saddle);
                    }
                }
                // Three displaced circular supports form an elongated, lobed Cartesian
                // bowl. Normalize at the intent; no angular remap or centre singularity.
                let offset = self.bowl_radius_m * (1.0 - self.bowl_aspect);
                let radius = self.bowl_radius_m * self.bowl_aspect;
                let lobes = [
                    [-offset, 0.0],
                    [offset, 0.0],
                    [0.0, offset * self.irregularity],
                ];
                let norm: f64 = lobes
                    .iter()
                    .map(|q| kernel(q[0].hypot(q[1]) / radius))
                    .sum();
                for q in lobes {
                    p.nodes.push(Node {
                        kind: NodeKind::Basin,
                        position_m: place([
                            q[0] + self.bowl_offset_m[0],
                            q[1] + self.bowl_offset_m[1],
                        ]),
                        radius_m: radius,
                        relief_m: -self.bowl_depth_m / norm,
                    });
                }
                let bowl = place(self.bowl_offset_m);
                p.basins.push(BasinIntent {
                    position_m: bowl,
                    level_m: self.lake_level_m,
                    principal: id == 0,
                });
                p.nodes.push(Node {
                    kind: NodeKind::Basin,
                    position_m: place([
                        self.bowl_offset_m[0] + offset,
                        self.bowl_offset_m[1] - radius * 0.5,
                    ]),
                    radius_m: self.marsh_width_m,
                    relief_m: -self.marsh_depth_m,
                });
                p.nodes.push(Node {
                    kind: NodeKind::Spill,
                    position_m: place(ring(0.0)),
                    radius_m: self.saddle_radius_m,
                    relief_m: self.saddle_relief_m,
                });
                let outer = place([self.outer_offset_m, 0.0]);
                p.nodes.push(Node {
                    kind: NodeKind::Basin,
                    position_m: outer,
                    radius_m: self.outer_radius_m,
                    relief_m: -self.outer_depth_m,
                });
                p.basins.push(BasinIntent {
                    position_m: outer,
                    level_m: self.outer_level_m,
                    principal: false,
                });
                if id == 0 {
                    p.spring_m = place([
                        self.spring_fraction[0] * self.rim_radius_m,
                        self.spring_fraction[1] * self.rim_radius_m * self.rim_aspect,
                    ]);
                }
                let back = place(ring(PI));
                p.frames.push(FeatureFrame {
                    origin_m: [back[0], self.base_m + self.hall_floor_m, back[1]],
                    yaw_rad: PI * 0.5 - self.yaw_rad,
                    size_m: self.hall_size_m,
                    opening: Opening::Hall,
                });
            }
        }
        p
    }
}
fn unit(seed: u64) -> f64 {
    (seed >> 11) as f64 / ((1u64 << 53) as f64)
}
fn kernel(r: f64) -> f64 {
    (1.0 - r).max(0.0).powi(4) * (1.0 + 4.0 * r)
}
/// Normalize the overlapping radial supports so density does not change relief.
fn normalized(p: &mut MacroPlan, masses: &[([f64; 2], f64, f64)], kind: NodeKind) {
    for &(position_m, radius_m, relief) in masses {
        let overlap: f64 = masses
            .iter()
            .map(|(q, radius, _)| {
                kernel((q[0] - position_m[0]).hypot(q[1] - position_m[1]) / radius)
            })
            .sum();
        p.nodes.push(Node {
            kind,
            position_m,
            radius_m,
            relief_m: relief / overlap,
        });
    }
}

pub(crate) fn rows() -> Vec<crate::registry::Row> {
    use crate::registry::{Range, Row};
    let (p, n, a, f) = (
        Range::positive(),
        Range::nonneg(),
        Range::any(),
        Range::fraction(),
    );
    [
        ("base_m", "m", p, "exterior lowland elevation"),
        ("cell_m", "m", p, "physical crater placement spacing"),
        ("rim_radius_m", "m", p, "major rim radius"),
        (
            "rim_aspect",
            "ratio",
            Range::closed(0.1, 1.0),
            "minor/major rim ratio",
        ),
        (
            "yaw_rad",
            "radians",
            a,
            "major axis and overflow orientation",
        ),
        ("rim_width_m", "m", p, "compact rim shoulder support"),
        ("rim_relief_m", "m", n, "rim shoulder uplift"),
        (
            "control_spacing_m",
            "m",
            p,
            "maximum shoulder and curve control spacing",
        ),
        ("peak_spacing_m", "m", p, "mean arc spacing of uneven peaks"),
        ("peak_relief_m", "m", n, "extra peak uplift"),
        (
            "irregularity",
            "fraction",
            f,
            "radius width height and spacing irregularity",
        ),
        ("bowl_radius_m", "m", p, "major bowl support"),
        (
            "bowl_aspect",
            "ratio",
            Range::closed(0.1, 1.0),
            "minor/major bowl ratio",
        ),
        ("bowl_depth_m", "m", p, "bowl depth below base"),
        (
            "bowl_offset_m.*",
            "m",
            a,
            "bowl displacement in crater frame",
        ),
        ("lake_level_m", "m", p, "principal water plane"),
        (
            "saddle_width_m",
            "m",
            p,
            "low gap arc width controlling rim continuity",
        ),
        ("saddle_radius_m", "m", p, "compact spill lip support"),
        ("saddle_relief_m", "m", n, "spill lip uplift"),
        ("marsh_width_m", "m", p, "inner wet bench support"),
        ("marsh_depth_m", "m", n, "inner bench lowering"),
        (
            "tributary_width_m",
            "m",
            p,
            "compact inner incision support",
        ),
        ("tributary_depth_m", "m", n, "inner incision depth"),
        ("tributary_bend_m", "m", p, "inner course meander amplitude"),
        (
            "tributary_end",
            "fraction",
            f,
            "mouth distance as share of rim radius",
        ),
        (
            "outer_offset_m",
            "m",
            p,
            "outer hollow distance along major axis",
        ),
        ("outer_radius_m", "m", p, "exterior finite hollow support"),
        ("outer_depth_m", "m", p, "exterior hollow depth below base"),
        (
            "outer_level_m",
            "m",
            p,
            "finite exterior rain storage plane",
        ),
        (
            "spring_fraction.*",
            "ratio",
            a,
            "spring position in local rim axes",
        ),
        ("hall_size_m.*", "m", p, "hall width height and depth"),
        ("hall_floor_m", "m", n, "hall floor above exterior base"),
    ]
    .into_iter()
    .map(|(key, unit, range, what)| {
        Row::new(
            format!("world.landform.planned.crater.{key}"),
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
    use std::collections::VecDeque;

    fn fixture() -> (Config, Settings) {
        let c = Config {
            width: 64,
            depth: 64,
            height: 48,
            voxel_m: 0.125,
            topology: Topology::Torus,
            ..Config::default()
        };
        // Hand-authored mechanism fixture, independent of visual defaults.
        let r = CraterRecipe {
            base_m: 1.5,
            cell_m: 8.0,
            rim_radius_m: 2.125,
            rim_aspect: 0.82,
            yaw_rad: 0.0,
            rim_width_m: 1.125,
            rim_relief_m: 0.75,
            control_spacing_m: 0.25,
            peak_spacing_m: 1.25,
            peak_relief_m: 0.625,
            irregularity: 0.32,
            bowl_radius_m: 2.0,
            bowl_aspect: 0.72,
            bowl_depth_m: 0.75,
            bowl_offset_m: [-0.1875, 0.125],
            lake_level_m: 1.25,
            saddle_width_m: 1.75,
            saddle_radius_m: 0.625,
            saddle_relief_m: 0.125,
            marsh_width_m: 0.75,
            marsh_depth_m: 0.0625,
            tributary_width_m: 0.25,
            tributary_depth_m: 0.1875,
            tributary_bend_m: 0.375,
            tributary_end: 0.48,
            outer_offset_m: 3.375,
            outer_radius_m: 0.875,
            outer_depth_m: 0.875,
            outer_level_m: 1.25,
            spring_fraction: [-0.5, -0.45],
            hall_size_m: [0.5, 0.25, 0.5],
            hall_floor_m: 0.25,
        };
        let mut s = Settings {
            crater: Some(r),
            random_translation: false,
            erosion: Erosion::NONE,
            tidy_passes: 0,
            coarse_cell_m: 0.25,
            channel_width_m: 0.25,
            channel_max_cut_m: 0.5,
            channel_smooth_m: 0.5,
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
    fn crater_periodic_values_slopes_and_geology_cross_both_seams() {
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
    fn crater_finished_voxels_basins_spills_and_routes_translate_across_seams() {
        let (c, s) = fixture();
        let p = s.layout(&c);
        let a = prepare(&c, &s, &p).unwrap();
        assert_eq!(a.sites.len(), p.basins.len());
        for site in &a.sites {
            assert!(site.capacity_m3 > 0.0);
            // A lobed bowl can merge inner leaves below its enclosing sill.
            for (i, &inside) in site.columns.iter().enumerate() {
                if inside {
                    for j in c.wrap().neighbours4(i) {
                        if !site.columns[j] {
                            assert!(
                                (a.volume.surface[j] + 1) as f64 * c.voxel_m
                                    >= site.level_y as f64 * c.voxel_m
                            );
                        }
                    }
                }
            }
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
    fn crater_finite_water_survives_short_rest_with_closed_ledger_and_walk_gate() {
        let (mut c, s) = fixture();
        let want = s.water.min_lake_m2;
        c.landform = Landform::Planned(s);
        let mut world = World::new(c);
        world.settle(3);
        assert!(crate::hydrate::lake(&world).visible_m2 >= want);
        assert!(world.view().total_residual().abs() < 1e-8);
        assert!(crate::walk::around_the_torus(&world, 0.5));
    }

    fn col(c: &Config, q: [f64; 2]) -> usize {
        let (x, z) = c
            .wrap()
            .col(
                (q[0] / c.voxel_m).floor() as i64,
                (q[1] / c.voxel_m).floor() as i64,
            )
            .unwrap();
        (z * c.width + x) as usize
    }
    fn reach(c: &Config, h: &[f64], start: usize, level: f64) -> Vec<bool> {
        super::super::basins::footprint(h, c.wrap(), start, level)
    }

    #[test]
    fn crater_overflow_begins_at_true_low_sill_and_dry_route_crosses_rim() {
        let (c, s) = fixture();
        let p = s.layout(&c);
        let a = prepare(&c, &s, &p).unwrap();
        let r = s.crater.as_ref().unwrap();
        let height: Vec<_> = a
            .volume
            .surface
            .iter()
            .map(|&y| (y + 1) as f64 * c.voxel_m)
            .collect();
        let inner = col(&c, p.basins[0].position_m);
        let outer = col(&c, p.basins[1].position_m);
        // Find the *actual* minimax saddle on final voxels, independent of the
        // authored spill node or hierarchy's possibly smaller inner sub-basins.
        let mut levels = height.clone();
        levels.sort_by(f64::total_cmp);
        levels.dedup();
        let sill = levels
            .into_iter()
            .find(|&level| reach(&c, &height, inner, level + c.voxel_m)[outer])
            .unwrap();
        assert!(!reach(&c, &height, inner, sill)[outer]);
        assert!(reach(&c, &height, inner, sill + c.voxel_m)[outer]);
        assert!(a.sites[0].level_y as f64 * c.voxel_m <= sill);
        let connected = reach(&c, &height, inner, sill + c.voxel_m);
        let mut crossings = 0;
        for (i, &wet) in connected.iter().enumerate() {
            let q = [
                (i % c.width as usize) as f64 * c.voxel_m + c.voxel_m * 0.5 - 4.0,
                (i / c.width as usize) as f64 * c.voxel_m + c.voxel_m * 0.5 - 4.0,
            ];
            let radial = q[0].hypot(q[1] / r.rim_aspect);
            if wet && (radial - r.rim_radius_m).abs() <= c.voxel_m {
                crossings += 1;
                let arc = (q[1] / r.rim_aspect).atan2(q[0]).abs() * r.rim_radius_m;
                assert!(
                    arc < r.saddle_width_m * 0.5 + r.rim_width_m,
                    "overflow away from notch: {q:?}"
                );
            }
        }
        assert!(crossings > 0);
        // Dry inner bank to dry outer ground through low terrain, with the same
        // 0.5 m climb as founding; underwater columns cannot serve as a route.
        let start = col(&c, [4.0 + r.rim_radius_m * 0.65, 4.0]);
        let mut seen = vec![false; height.len()];
        seen[start] = true;
        let mut queue = VecDeque::from([start]);
        let mut outside = false;
        while let Some(i) = queue.pop_front() {
            let (x, z) = ((i % c.width as usize) as i64, (i / c.width as usize) as i64);
            let dx = (x as f64 + 0.5) * c.voxel_m - 4.0;
            let dz = (z as f64 + 0.5) * c.voxel_m - 4.0;
            outside |= dx.hypot(dz) > r.rim_radius_m + r.rim_width_m * 0.5;
            for (ox, oz) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let (nx, nz) = c.wrap().col(x + ox, z + oz).unwrap();
                let j = (nz * c.width + nx) as usize;
                let dry = !a.sites.iter().any(|site| site.columns[j]);
                if !seen[j] && dry && (height[i] - height[j]).abs() <= 0.5 {
                    seen[j] = true;
                    queue.push_back(j);
                }
            }
        }
        assert!(
            !a.sites[0].columns[start] && outside,
            "no dry passage through low rim"
        );
        let b = &a.basins.basins[a.sites[0].basin];
        let capacity = a.basins.volume_m3(a.sites[0].basin, b.spill_m);
        assert!(b.spill_m.is_finite());
        assert_eq!(
            a.basins
                .retain(a.sites[0].basin, capacity * 0.5, b.spill_m)
                .overflow_m3,
            0.0
        );
        assert!(
            a.basins
                .retain(a.sites[0].basin, capacity + c.voxel_m.powi(3), b.spill_m)
                .overflow_m3
                > 0.0
        );
        println!("finished true_sill_m={sill} dry_rim_route={outside} crossings={crossings}");
    }

    #[test]
    fn crater_rim_is_uneven_bowl_displaced_and_courses_taper_inside_rim() {
        let (c, s) = fixture();
        let p = s.layout(&c);
        let r = s.crater.as_ref().unwrap();
        let peaks: Vec<_> = p
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Peak && n.relief_m > 0.0)
            .collect();
        assert!(
            peaks
                .windows(2)
                .any(|v| (v[0].radius_m - v[1].radius_m).abs() > c.voxel_m)
        );
        assert!(
            peaks
                .windows(2)
                .any(|v| (v[0].relief_m - v[1].relief_m).abs() > c.voxel_m)
        );
        let spacings: Vec<_> = peaks
            .windows(2)
            .map(|v| {
                (v[0].position_m[0] - v[1].position_m[0])
                    .hypot(v[0].position_m[1] - v[1].position_m[1])
            })
            .collect();
        assert!(spacings.windows(2).any(|d| (d[0] - d[1]).abs() > c.voxel_m));
        assert_ne!(p.basins[0].position_m, [4.0, 4.0]);
        assert!(r.bowl_aspect < 1.0);
        let cuts: Vec<_> = p
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Saddle)
            .collect();
        assert!(cuts.iter().any(|n| n.relief_m == 0.0));
        assert!(cuts.iter().any(|n| n.relief_m < -c.voxel_m * 0.25));
        for n in cuts {
            assert!(
                (n.position_m[0] - 4.0).hypot((n.position_m[1] - 4.0) / r.rim_aspect)
                    < r.rim_radius_m * (1.0 + r.irregularity)
            );
        }
    }

    #[test]
    fn crater_finished_surface_has_no_shoulder_sized_plane_or_straight_incised_reach() {
        let (mut c, mut s) = fixture();
        for (seed, yaw) in [(1, 0.0), (2, 0.3)] {
            c.seed = seed;
            s.crater.as_mut().unwrap().yaw_rad = yaw;
            let p = s.layout(&c);
            let r = s.crater.as_ref().unwrap();
            let a = prepare(&c, &s, &p).unwrap();
            let mut uncut = p.clone();
            uncut.nodes.retain(|n| n.kind != NodeKind::Saddle);
            let b = prepare(&c, &s, &uncut).unwrap();
            let signal: Vec<_> = b
                .volume
                .surface
                .iter()
                .zip(&a.volume.surface)
                .map(|(a, b)| (a - b) as f64 * c.voxel_m)
                .collect();
            let mut groups: Vec<Vec<&Node>> = vec![];
            for n in p.nodes.iter().filter(|n| n.kind == NodeKind::Saddle) {
                if n.relief_m == 0.0 {
                    groups.push(vec![]);
                }
                groups.last_mut().unwrap().push(n);
            }
            let mut longest = 0.0_f64;
            let mut resolved = 0;
            for group in groups {
                let mut trace = vec![];
                for (i, n) in group.iter().enumerate() {
                    let a = group[i.saturating_sub(1)].position_m;
                    let b = group[(i + 1).min(group.len() - 1)].position_m;
                    let d = [b[0] - a[0], b[1] - a[1]];
                    let length = d[0].hypot(d[1]);
                    let mut best = None;
                    let reach = (n.radius_m / c.voxel_m).ceil() as i64;
                    for offset in -reach..=reach {
                        let q = [
                            n.position_m[0] - offset as f64 * c.voxel_m * d[1] / length,
                            n.position_m[1] + offset as f64 * c.voxel_m * d[0] / length,
                        ];
                        let j = col(&c, q);
                        let cut = signal[j];
                        if cut >= c.voxel_m
                            && best.is_none_or(|(h, off, _)| {
                                cut > h || (cut == h && offset.abs() < off)
                            })
                        {
                            best = Some((
                                cut,
                                offset.abs(),
                                q.map(|v| (v / c.voxel_m).floor() * c.voxel_m),
                            ));
                        }
                    }
                    if let Some((_, _, q)) = best {
                        resolved += 1;
                        if trace.last() != Some(&q) {
                            trace.push(q);
                        }
                    } else {
                        longest = longest.max(straight_reach(&trace, c.voxel_m));
                        trace.clear();
                    }
                }
                longest = longest.max(straight_reach(&trace, c.voxel_m));
            }
            assert!(resolved > 0, "fixture must resolve finished cuts");
            assert!(
                longest <= 2.0 * s.channel_smooth_m,
                "straight finished crease={longest}"
            );
            let radius = (r.rim_width_m * (1.0 - r.irregularity) / c.voxel_m).ceil() as i64;
            let mut patches = 0;
            for z in (0..c.depth).step_by(2) {
                for x in (0..c.width).step_by(2) {
                    let h = a.volume.surface[(z * c.width + x) as usize] as f64 * c.voxel_m;
                    if h > r.base_m + r.rim_relief_m * 0.5 {
                        patches += 1;
                        assert!(
                            plane_residual(&c, &a.volume.surface, x as i64, z as i64, radius)
                                >= c.voxel_m,
                            "planar rim flank at {x},{z}"
                        );
                    }
                }
            }
            assert!(patches > 0);
            println!(
                "finished straight_reach_m={longest} limit_m={} curved_flank_patches={patches}",
                2.0 * s.channel_smooth_m
            );
        }
    }

    #[test]
    fn crater_preset_overrides_registry_and_fixed_physical_size_on_larger_world() {
        let text = "width=512\ndepth=512\nheight=128\nvoxel_m=0.125\ntopology='torus'\n[landform]\npreset='terrain-crater'\n[landform.crater]\nrim_relief_m=2.75\n";
        let mut c = crate::world_config_from_table(text.parse().unwrap()).unwrap();
        let Landform::Planned(ref s) = c.landform else {
            panic!("planned crater")
        };
        assert_eq!(s.crater.as_ref().unwrap().rim_relief_m, 2.75);
        let a = s.layout(&c);
        c.width *= 2;
        c.depth *= 2;
        let b = s.layout(&c);
        assert!(b.nodes.len() > a.nodes.len());
        assert_eq!(a.nodes[0].radius_m, b.nodes[0].radius_m);
        assert_eq!(b.basins.iter().filter(|b| b.principal).count(), 1);
        crate::registry::world().check(&c).unwrap();
        let mut invalid = s.clone();
        invalid.crater.as_mut().unwrap().control_spacing_m = c.voxel_m * 0.001;
        assert!(invalid.validate(&c).is_err());
        let mut invalid = s.clone();
        invalid.crater.as_mut().unwrap().bowl_aspect = 0.1;
        assert!(invalid.validate(&c).is_err());
        let mut invalid = s.clone();
        invalid.crater.as_mut().unwrap().bowl_offset_m = [1e6, 1e6];
        assert!(invalid.validate(&c).is_err());
    }
}
