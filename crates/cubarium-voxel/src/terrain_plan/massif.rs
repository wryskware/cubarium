//! P4: an asymmetric Cartesian uplift cluster, branching valleys and a high spring.
//! Authors only the shared metre-valued graph; finishing and live water stay shared.
use super::{BasinIntent, FeatureFrame, MacroPlan, Node, NodeKind, Opening, Streams};
use crate::Config;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MassifRecipe {
    /// Shared lowland elevation, m above the floor.
    pub base_m: f64,
    /// Placement spacing, m; larger worlds add fixed-size uplift clusters.
    pub cell_m: f64,
    /// Rotation of the local Cartesian graph, radians.
    pub yaw_rad: f64,
    /// Compact support of the common uplift, m, clear of either antipode.
    pub footprint_m: f64,
    /// Broad uplift above the shared lowland, m.
    pub uplift_m: f64,
    /// Three summit offsets from the mass centre, m; these set cluster separation.
    pub summit_offset_m: [[f64; 2]; 3],
    /// Independent compact summit supports, m.
    pub summit_radius_m: [f64; 3],
    /// Independent summit uplifts, m.
    pub summit_relief_m: [f64; 3],
    /// Five unequal shoulder offsets in the local frame, m.
    pub shoulder_offset_m: [[f64; 2]; 5],
    /// Independent shoulder widths (compact radii), m.
    pub shoulder_width_m: [f64; 5],
    /// Independent shoulder uplifts, m.
    pub shoulder_relief_m: [f64; 5],
    /// Seeded Cartesian position jitter for summits, shoulders and valley bends, m.
    pub jitter_m: f64,
    /// Three branching valley courses, each four local Cartesian controls, m.
    pub valley_controls_m: [[[f64; 2]; 4]; 3],
    /// Compact incision radius at the valley head, m.
    pub valley_width_m: f64,
    /// Maximum incision below the uncut slope, m; fades towards each mouth.
    pub incision_m: f64,
    /// Radius of the broad shallow termination, m, clipped within uplift support.
    pub fan_width_m: f64,
    /// Spring shelf position below the summit cluster, local m.
    pub spring_offset_m: [f64; 2],
    /// Target unwarped macro shelf height, m; final spring seats on finished terrain.
    pub spring_height_m: f64,
    /// Compact support of the spring shelf shaping, m.
    pub shelf_width_m: f64,
    /// Foot lake offsets, m; overlapping unequal bowls make a lobed lake.
    pub lake_offset_m: [[f64; 2]; 2],
    /// Compact supports of the two overlapping lake lobes, m.
    pub lake_radius_m: [f64; 2],
    /// Lake lobe depths below the shared lowland, m; control finite storage volume.
    pub lake_depth_m: [f64; 2],
    /// Principal lake's desired finite water plane, m above the floor.
    pub lake_level_m: f64,
    /// Hall mouth relative to the spring, local x/z m.
    pub hall_offset_m: [f64; 2],
    /// Hall floor below the macro spring shelf, m.
    pub hall_drop_m: f64,
    /// Local opening width, height and depth, m.
    pub hall_size_m: [f64; 3],
}
impl Default for MassifRecipe {
    fn default() -> Self {
        Self {
            base_m: 2.5,
            cell_m: 64.0,
            yaw_rad: 0.35,
            footprint_m: 24.0,
            uplift_m: 2.0,
            summit_offset_m: [[-4.0, 1.0], [3.0, 4.0], [1.0, -5.0]],
            summit_radius_m: [10.0, 8.0, 9.0],
            summit_relief_m: [5.0, 3.5, 4.0],
            shoulder_offset_m: [
                [-10.0, 5.0],
                [9.0, 1.0],
                [2.0, 11.0],
                [-5.0, -10.0],
                [8.0, -8.0],
            ],
            shoulder_width_m: [10.0, 11.0, 8.0, 9.0, 8.0],
            shoulder_relief_m: [2.0, 2.5, 2.0, 1.5, 1.5],
            jitter_m: 1.25,
            valley_controls_m: [
                [[-8.0, 6.0], [-10.0, 2.0], [-7.0, -3.0], [-10.0, -13.0]],
                [[8.0, 7.0], [5.0, 4.0], [7.0, -1.0], [3.0, -12.0]],
                [[-1.0, 9.0], [0.0, 6.0], [-3.0, 3.0], [-7.0, -3.0]],
            ],
            valley_width_m: 1.5,
            incision_m: 0.75,
            fan_width_m: 3.0,
            spring_offset_m: [-3.0, -4.0],
            spring_height_m: 5.0,
            shelf_width_m: 3.0,
            lake_offset_m: [[-9.0, -18.0], [-5.0, -19.0]],
            lake_radius_m: [9.0, 6.0],
            lake_depth_m: [1.5, 0.5],
            lake_level_m: 1.75,
            hall_offset_m: [-2.0, -1.0],
            hall_drop_m: 1.25,
            hall_size_m: [2.0, 1.0, 4.0],
        }
    }
}
impl MassifRecipe {
    pub(crate) fn validate(&self, c: &Config) -> anyhow::Result<()> {
        let cells =
            [c.width, c.depth].map(|n| (n as f64 * c.voxel_m / self.cell_m).floor().max(1.0));
        anyhow::ensure!(
            cells[0] * cells[1] <= 256.0,
            "massif placement exceeds bounded feature budget"
        );
        for course in &self.valley_controls_m {
            let length: f64 = course.windows(2).map(|p| distance(p[0], p[1])).sum();
            anyhow::ensure!(
                length / self.valley_width_m <= 256.0,
                "massif valley exceeds bounded sampling budget"
            );
            anyhow::ensure!(
                course
                    .windows(2)
                    .all(|p| distance(p[0], p[1]) > f64::EPSILON),
                "massif valley controls must be distinct"
            );
        }
        Ok(())
    }

    /// Add coherent fixed-size masses. Exactly one foot lake is aquifer connected.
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
                let start = p.nodes.len();
                p.nodes.push(Node {
                    kind: NodeKind::Shoulder,
                    position_m: centre,
                    radius_m: self.footprint_m,
                    relief_m: self.uplift_m,
                });
                for i in 0..self.summit_offset_m.len() {
                    p.nodes.push(Node {
                        kind: NodeKind::Peak,
                        position_m: place(jitter(self.summit_offset_m[i], seed, i, self.jitter_m)),
                        radius_m: self.summit_radius_m[i],
                        relief_m: self.summit_relief_m[i],
                    });
                }
                for i in 0..self.shoulder_offset_m.len() {
                    p.nodes.push(Node {
                        kind: NodeKind::Shoulder,
                        position_m: place(jitter(
                            self.shoulder_offset_m[i],
                            seed,
                            i + self.summit_offset_m.len(),
                            self.jitter_m,
                        )),
                        radius_m: self.shoulder_width_m[i],
                        relief_m: self.shoulder_relief_m[i],
                    });
                }
                // Bound every negative valley support inside a positive compact
                // shoulder: even an infinitesimal tail can voxelize to a slot.
                let uplift = p.nodes[start..].to_vec();
                for course in self.courses(seed).iter() {
                    let length: f64 = course.windows(2).map(|e| distance(e[0], e[1])).sum();
                    let mut arc = 0.0;
                    for edge in course.windows(2) {
                        let step = distance(edge[0], edge[1]);
                        let t = (arc + step * 0.5) / length;
                        arc += step;
                        let q = place([
                            (edge[0][0] + edge[1][0]) * 0.5,
                            (edge[0][1] + edge[1][1]) * 0.5,
                        ]);
                        let clearance = uplift
                            .iter()
                            .map(|n| n.radius_m - distance(n.position_m, q))
                            .fold(0.0_f64, f64::max);
                        let radius = (self.valley_width_m
                            + (self.fan_width_m - self.valley_width_m) * t)
                            .min(clearance);
                        if radius <= f64::EPSILON {
                            continue;
                        }
                        // Kernel line integral = 2r/3; arc quadrature makes the
                        // result independent of control spacing or voxel size.
                        p.nodes.push(Node {
                            kind: NodeKind::Saddle,
                            position_m: q,
                            radius_m: radius,
                            relief_m: -self.incision_m * kernel(t) * step * 1.5 / radius,
                        });
                    }
                }
                let spring = place(self.spring_offset_m);
                let current = self.base_m
                    + p.nodes[start..]
                        .iter()
                        .map(|n| n.relief_m * kernel(distance(n.position_m, spring) / n.radius_m))
                        .sum::<f64>();
                p.nodes.push(Node {
                    kind: NodeKind::Saddle,
                    position_m: spring,
                    radius_m: self.shelf_width_m,
                    relief_m: self.spring_height_m - current,
                });
                for i in 0..self.lake_offset_m.len() {
                    p.nodes.push(Node {
                        kind: NodeKind::Basin,
                        position_m: place(self.lake_offset_m[i]),
                        radius_m: self.lake_radius_m[i],
                        relief_m: -self.lake_depth_m[i],
                    });
                }
                p.basins.push(BasinIntent {
                    position_m: place(self.lake_offset_m[0]),
                    level_m: self.lake_level_m,
                    principal: id == 0,
                });
                let mouth = place([
                    self.spring_offset_m[0] + self.hall_offset_m[0],
                    self.spring_offset_m[1] + self.hall_offset_m[1],
                ]);
                p.frames.push(FeatureFrame {
                    origin_m: [mouth[0], self.spring_height_m - self.hall_drop_m, mouth[1]],
                    yaw_rad: -self.yaw_rad,
                    size_m: self.hall_size_m,
                    opening: Opening::Hall,
                });
                if id == 0 {
                    p.spring_m = spring;
                }
            }
        }
        p
    }

    fn courses(&self, seed: u64) -> Vec<Vec<[f64; 2]>> {
        self.valley_controls_m
            .iter()
            .enumerate()
            .map(|(i, controls)| {
                let mut controls = *controls;
                // Keep authored junction endpoints fixed, perturb the interior bends.
                for (j, q) in controls.iter_mut().enumerate().skip(1).take(2) {
                    *q = jitter(*q, seed.rotate_left(17), i * 4 + j, self.jitter_m);
                }
                super::channel::smooth(&controls, 1.0, self.valley_width_m)
            })
            .collect()
    }
}
fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn kernel(r: f64) -> f64 {
    (1.0 - r).max(0.0).powi(4) * (1.0 + 4.0 * r)
}
fn jitter(mut q: [f64; 2], seed: u64, id: usize, amount: f64) -> [f64; 2] {
    for (axis, v) in q.iter_mut().enumerate() {
        let u = crate::mix(seed ^ (id * 2 + axis) as u64);
        *v += ((u >> 11) as f64 / ((1u64 << 53) as f64) - 0.5) * 2.0 * amount;
    }
    q
}

pub(crate) fn rows() -> Vec<crate::registry::Row> {
    use crate::registry::{Range, Row};
    let (p, n, a) = (Range::positive(), Range::nonneg(), Range::any());
    [
        ("base_m", "m", p, "shared lowland elevation"),
        ("cell_m", "m", p, "physical cluster placement spacing"),
        ("yaw_rad", "radians", a, "Cartesian cluster orientation"),
        ("footprint_m", "m", p, "compact common uplift support"),
        ("uplift_m", "m", n, "common uplift"),
        (
            "summit_offset_m.*.*",
            "m",
            a,
            "summit cluster separation and positions",
        ),
        ("summit_radius_m.*", "m", p, "compact summit supports"),
        ("summit_relief_m.*", "m", n, "summit uplifts"),
        (
            "shoulder_offset_m.*.*",
            "m",
            a,
            "unequal shoulder positions",
        ),
        (
            "shoulder_width_m.*",
            "m",
            p,
            "unequal compact shoulder supports",
        ),
        ("shoulder_relief_m.*", "m", n, "shoulder uplifts"),
        ("jitter_m", "m", n, "seeded Cartesian position variation"),
        (
            "valley_controls_m.*.*.*",
            "m",
            a,
            "branching valley controls",
        ),
        ("valley_width_m", "m", p, "valley head incision radius"),
        ("incision_m", "m", n, "maximum tapered valley incision"),
        ("fan_width_m", "m", p, "broad shallow valley mouth support"),
        ("spring_offset_m.*", "m", a, "spring shelf position"),
        ("spring_height_m", "m", p, "target unwarped shelf elevation"),
        ("shelf_width_m", "m", p, "spring shelf shaping support"),
        (
            "lake_offset_m.*.*",
            "m",
            a,
            "off-centre lake lobe positions",
        ),
        ("lake_radius_m.*", "m", p, "lake lobe supports"),
        (
            "lake_depth_m.*",
            "m",
            p,
            "lake depths controlling storage volume",
        ),
        ("lake_level_m", "m", p, "principal finite water plane"),
        (
            "hall_offset_m.*",
            "m",
            a,
            "sheltered opening relative to spring",
        ),
        ("hall_drop_m", "m", n, "hall floor below spring shelf"),
        ("hall_size_m.*", "m", p, "hall width height and depth"),
    ]
    .into_iter()
    .map(|(key, unit, range, what)| {
        Row::new(
            format!("world.landform.planned.massif.{key}"),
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
        // Authored miniature in metres, independent of preset values.
        let r = MassifRecipe {
            base_m: 1.25,
            cell_m: 8.0,
            yaw_rad: 0.0,
            footprint_m: 3.0,
            uplift_m: 0.5,
            summit_offset_m: [[-0.5, 0.125], [0.375, 0.5], [0.125, -0.625]],
            summit_radius_m: [1.25, 1.0, 1.125],
            summit_relief_m: [1.0, 0.6, 0.8],
            shoulder_offset_m: [
                [-1.25, 0.625],
                [1.125, 0.125],
                [0.25, 1.375],
                [-0.625, -1.25],
                [1.0, -1.0],
            ],
            shoulder_width_m: [1.25, 1.375, 1.0, 1.125, 1.0],
            shoulder_relief_m: [0.5, 0.625, 0.5, 0.375, 0.375],
            jitter_m: 0.125,
            valley_controls_m: [
                [
                    [-1.0, 0.75],
                    [-1.25, 0.25],
                    [-0.875, -0.375],
                    [-1.25, -1.625],
                ],
                [[1.0, 0.875], [0.625, 0.5], [0.875, -0.125], [0.375, -1.5]],
                [
                    [-0.125, 1.125],
                    [0.0, 0.75],
                    [-0.375, 0.375],
                    [-0.875, -0.375],
                ],
            ],
            valley_width_m: 0.25,
            incision_m: 0.375,
            fan_width_m: 0.375,
            spring_offset_m: [-0.375, -0.5],
            spring_height_m: 1.875,
            shelf_width_m: 0.375,
            lake_offset_m: [[-1.125, -2.25], [-0.625, -2.375]],
            lake_radius_m: [1.125, 0.75],
            lake_depth_m: [0.625, 0.25],
            lake_level_m: 1.0,
            hall_offset_m: [-0.25, -0.125],
            hall_drop_m: 0.375,
            hall_size_m: [0.25, 0.25, 0.5],
        };
        let mut s = Settings {
            massif: Some(r),
            random_translation: false,
            erosion: Erosion::NONE,
            tidy_passes: 0,
            coarse_cell_m: c.voxel_m,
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
        (c, s)
    }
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

    fn surface_at(v: &crate::generate::Volume, p: [f64; 2]) -> f64 {
        let c = &v.config;
        let (x, z) = c
            .wrap()
            .col(
                (p[0] / c.voxel_m).floor() as i64,
                (p[1] / c.voxel_m).floor() as i64,
            )
            .unwrap();
        (v.surface[(z * c.width + x) as usize] + 1) as f64 * c.voxel_m
    }

    fn straight_incision(
        v: &crate::generate::Volume,
        limit_m: f64,
        bank_m: f64,
        lake: &[bool],
    ) -> Option<([f64; 2], [f64; 2])> {
        let cell = v.config.voxel_m;
        let reach = (limit_m / cell).ceil() as i32 + 2;
        for dz in -reach..=reach {
            for dx in 0..=reach {
                if dx == 0 && dz <= 0 {
                    continue;
                }
                let length = (dx as f64).hypot(dz as f64) * cell;
                if length <= limit_m || length > limit_m + cell {
                    continue;
                }
                let delta = [dx as f64 * cell, dz as f64 * cell];
                let normal = [-delta[1] / length, delta[0] / length];
                let steps = (length / (cell * 0.5)).ceil() as usize;
                for z in 0..v.config.depth {
                    for x in 0..v.config.width {
                        let a = [(x as f64 + 0.5) * cell, (z as f64 + 0.5) * cell];
                        let incised = (0..=steps).all(|j| {
                            let t = j as f64 / steps as f64;
                            let p = [a[0] + t * delta[0], a[1] + t * delta[1]];
                            let (cx, cz) = v
                                .config
                                .wrap()
                                .col((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64)
                                .unwrap();
                            // A lobed receiving lake is a storage bowl, not an
                            // incised slot. Only its audited wet footprint is exempt.
                            if lake[(cz * v.config.width + cx) as usize] {
                                return false;
                            }
                            let h = surface_at(v, p);
                            [-1.0, 1.0].into_iter().all(|side| {
                                surface_at(
                                    v,
                                    [
                                        p[0] + side * bank_m * normal[0],
                                        p[1] + side * bank_m * normal[1],
                                    ],
                                ) >= h + cell
                            })
                        });
                        if incised {
                            return Some((a, [a[0] + delta[0], a[1] + delta[1]]));
                        }
                    }
                }
            }
        }
        None
    }

    #[test]
    fn finished_surface_detectors_reject_oblique_slots_and_planar_flanks() {
        let (c, s) = fixture();
        let mut volume = prepare(&c, &s, &s.layout(&c)).unwrap().volume;
        // Hand-built continuous stripes, including oblique and seam bearings;
        // the detector sees finished columns, with no authored centreline.
        let limit = 2.0 * s.channel_smooth_m;
        let dry = vec![false; volume.surface.len()];
        for direction in [[1.0_f64, 0.0], [0.0, 1.0], [1.0, 2.0], [3.0, -5.0]] {
            volume.surface.fill(16);
            let length = direction[0].hypot(direction[1]);
            let u = [direction[0] / length, direction[1] / length];
            for z in 0..c.depth {
                for x in 0..c.width {
                    let d = c.wrap_m().delta(
                        (0.0, 0.0),
                        ((x as f64 + 0.5) * c.voxel_m, (z as f64 + 0.5) * c.voxel_m),
                    );
                    if (d.0 * u[0] + d.1 * u[1]).abs() < limit
                        && (-d.0 * u[1] + d.1 * u[0]).abs() < c.voxel_m
                    {
                        volume.surface[(z * c.width + x) as usize] -= 2;
                    }
                }
            }
            assert!(
                straight_incision(&volume, limit, 3.0 * c.voxel_m, &dry).is_some(),
                "missed slot along {direction:?}"
            );
        }
        volume.surface.fill(16);
        assert!(straight_incision(&volume, limit, 3.0 * c.voxel_m, &dry).is_none());
        let plane: Vec<_> = (0..c.depth)
            .flat_map(|z| (0..c.width).map(move |x| 2 * x as i32 + z as i32))
            .collect();
        assert!(plane_residual(&c, &plane, 32, 32, 8) < 1e-12);
    }

    #[test]
    fn finished_massif_has_no_straight_slots_planar_shoulders_or_unsupported_cuts() {
        for (seed, yaw) in [(1, 0.0), (2, 0.6)] {
            let (mut c, mut s) = fixture();
            c.seed = seed;
            s.massif.as_mut().unwrap().yaw_rad = yaw;
            let r = s.massif.as_ref().unwrap();
            let p = s.layout(&c);
            let made = prepare(&c, &s, &p).unwrap();
            let limit = 2.0 * s.channel_smooth_m;
            for bank in 1..=(r.fan_width_m / c.voxel_m).ceil() as usize {
                let slot = straight_incision(
                    &made.volume,
                    limit,
                    bank as f64 * c.voxel_m,
                    &made.sites[0].columns,
                );
                assert!(
                    slot.is_none(),
                    "straight finished slot: seed={seed} bank={bank} slot={slot:?}"
                );
            }
            let radius = (r
                .shoulder_width_m
                .iter()
                .copied()
                .fold(f64::INFINITY, f64::min)
                / c.voxel_m)
                .ceil() as i64;
            let mut patches = 0;
            for z in 0..c.depth {
                for x in 0..c.width {
                    let h =
                        (made.volume.surface[(z * c.width + x) as usize] + 1) as f64 * c.voxel_m;
                    if h > r.base_m + r.uplift_m {
                        assert!(
                            plane_residual(&c, &made.volume.surface, x as i64, z as i64, radius)
                                >= c.voxel_m,
                            "planar shoulder seed={seed} x={x} z={z}"
                        );
                        patches += 1;
                    }
                }
            }
            assert!(patches > 0);
            let mut uplift = p.clone();
            uplift.nodes.retain(|n| n.relief_m > 0.0);
            let mut cut = p.clone();
            cut.nodes.retain(|n| n.kind != NodeKind::Basin);
            let a = fields::Sampler::new(&c, &uplift, &s);
            let b = fields::Sampler::new(&c, &cut, &s);
            let mut flats = 0;
            for z in 0..c.depth {
                for x in 0..c.width {
                    let q = [(x as f64 + 0.5) * c.voxel_m, (z as f64 + 0.5) * c.voxel_m];
                    if (a.sample(q, c.voxel_m).0 + s.fields.mantle_m - r.base_m).abs() < 1e-12 {
                        assert!(
                            (a.sample(q, c.voxel_m).0 - b.sample(q, c.voxel_m).0).abs() < 1e-12,
                            "incision outside uplift at {q:?}"
                        );
                        flats += 1;
                    }
                }
            }
            assert!(flats > 0);
            println!(
                "massif seed={seed} no straight incision > {limit}m; curved shoulder patches={patches}; unsupported plain columns={flats}"
            );
        }
    }

    #[test]
    fn finished_massif_is_neither_a_cone_nor_repeated_radial_wedges() {
        let (c, s) = fixture();
        let p = s.layout(&c);
        let made = prepare(&c, &s, &p).unwrap();
        // Compare actual voxel profiles with every rotation corresponding to
        // 2..6 repeated wedges; a cone also fails every one of these checks.
        for repeats in 2..=6 {
            let mut mismatch = 0.0_f64;
            for radius in [0.5, 1.0, 1.5] {
                for i in 0..48 {
                    let angle = std::f64::consts::TAU * i as f64 / 48.0;
                    let h = |theta: f64| {
                        surface_at(
                            &made.volume,
                            [4.0 + radius * theta.cos(), 4.0 + radius * theta.sin()],
                        )
                    };
                    mismatch = mismatch
                        .max((h(angle) - h(angle + std::f64::consts::TAU / repeats as f64)).abs());
                }
            }
            assert!(mismatch > c.voxel_m, "repeated {repeats}-way radial wedges");
        }
        // Local Cartesian fields remain regular through the centre: no angle
        // denominator, pole column copying, or shrinking channel cross-section.
        let sample = fields::Sampler::new(&c, &p, &s);
        for q in [[4.0, 4.0], [4.0 + 1e-6, 4.0], [4.0, 4.0 - 1e-6]] {
            let h = sample.sample(q, c.voxel_m).0;
            assert!(h.is_finite());
            assert!((h - sample.sample([4.0, 4.0], c.voxel_m).0).abs() < 1e-4);
        }
        let seed = crate::mix(c.seed ^ s.streams.layout);
        let courses = s.massif.as_ref().unwrap().courses(seed);
        let mut spacings = Vec::new();
        for (i, course) in courses.iter().enumerate() {
            let a = course[0];
            let b = *course.last().unwrap();
            let d = [b[0] - a[0], b[1] - a[1]];
            let error = course
                .iter()
                .map(|q| ((q[0] - a[0]) * d[1] - (q[1] - a[1]) * d[0]).abs() / distance(a, b))
                .fold(0.0_f64, f64::max);
            assert!(error > c.voxel_m, "unbent valley {i}");
            for other in &courses[..i] {
                spacings.push(distance(a, other[0]));
            }
        }
        let lo = spacings.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = spacings.iter().copied().fold(0.0_f64, f64::max);
        assert!(hi - lo > c.voxel_m, "periodically spaced valley heads");
    }

    #[test]
    fn high_spring_reaches_contained_foot_lake_on_final_voxels() {
        let (c, s) = fixture();
        let p = s.layout(&c);
        let made = prepare(&c, &s, &p).unwrap();
        let site = &made.sites[0];
        assert!(
            made.spring.1 > site.level_y,
            "spring must be above the foot lake"
        );
        assert!(site.capacity_m3 > 0.0);
        audit_containment(&made.volume, &site.columns, site.level_y).unwrap();
        assert!(site.level_y as f64 * c.voxel_m <= made.basins.basins[site.basin].spill_m);
        assert_eq!(made.river[0], (made.spring.0, made.spring.2));
        let last = *made.river.last().unwrap();
        assert!(site.columns[(last.1 * c.width + last.0) as usize]);
        for pair in made.river.windows(2) {
            let h = |q: (u32, u32)| made.volume.surface[(q.1 * c.width + q.0) as usize];
            assert!(
                h(pair[1]) <= h(pair[0]),
                "finished river ascends at {pair:?}"
            );
        }
        println!(
            "high spring_y={} foot_lake_y={} route_columns={} capacity_m3={}",
            made.spring.1,
            site.level_y,
            made.river.len(),
            site.capacity_m3
        );
    }
    #[test]
    fn massif_periodic_values_slopes_and_geology_cross_both_seams() {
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
    fn massif_finished_voxels_basins_spills_and_routes_translate_across_seams() {
        let (c, s) = fixture();
        let p = s.layout(&c);
        let a = prepare(&c, &s, &p).unwrap();
        assert_eq!(a.sites.len(), p.basins.len());
        assert!(
            a.report.carved_cells > 0,
            "seam fixture must exercise a real cavity"
        );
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
    fn massif_finite_water_survives_short_rest_with_closed_ledger_and_walk_gate() {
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
    fn massif_preset_overrides_and_area_growth_preserve_physical_features() {
        let text = "width=512\ndepth=512\nheight=128\nvoxel_m=0.125\ntopology='torus'\n[landform]\npreset='terrain-massif'\n[landform.massif]\nuplift_m=1.5\n";
        let mut c = crate::world_config_from_table(text.parse().unwrap()).unwrap();
        let Landform::Planned(ref s) = c.landform else {
            panic!("planned massif")
        };
        assert_eq!(s.massif.as_ref().unwrap().uplift_m, 1.5);
        let a = s.layout(&c);
        c.width *= 2;
        c.depth *= 2;
        let b = s.layout(&c);
        assert!(b.nodes.len() > a.nodes.len());
        assert_eq!(a.nodes[0].radius_m, b.nodes[0].radius_m);
        assert_eq!(b.basins.iter().filter(|b| b.principal).count(), 1);
        crate::registry::world().check(&c).unwrap();
    }
}
