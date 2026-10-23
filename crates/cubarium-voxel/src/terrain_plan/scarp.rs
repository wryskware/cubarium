//! P2: finite retreating cliff fronts, broad return slopes and an independent foot lake.
//! This module authors graph features only; all geology, carving and water are shared.
//! Direction: design/7_Research/astra-terrain-generators-2026-10-23.md §3.
use super::{BasinIntent, Curve, FeatureFrame, MacroPlan, Node, NodeKind, Opening, Streams};
use crate::{
    Config,
    registry::{Range, Row},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScarpRecipe {
    /// Lowland height above the floor, m.
    pub base_m: f64,
    /// Local centre of the cliff group, x/z m.
    pub anchor_m: [f64; 2],
    /// Rotation of the cliff's tangent from +x, radians; +local z is upland.
    pub yaw_rad: f64,
    /// Number of finite cliff segments, count (bounded to 16).
    pub segments: u32,
    /// Length of each finite front, m.
    pub segment_length_m: f64,
    /// Low saddle gap between finite fronts, m.
    pub segment_gap_m: f64,
    /// Total relief divided between cap and upland, m.
    pub cliff_height_m: f64,
    /// Narrow cliff cap support width, m.
    pub front_width_m: f64,
    /// Broad return slope support width, m.
    pub back_slope_run_m: f64,
    /// Share of cliff relief in the narrow cap, fraction.
    pub cap_share: f64,
    /// Upland curve offset behind the cap, fraction of back_slope_run_m.
    pub back_offset_share: f64,
    /// Bow of each front in plan, m.
    pub curvature_m: f64,
    /// Independent segment retreat amplitude, m.
    pub retreat_m: f64,
    /// Independent segment height variation, fraction of cliff height.
    pub height_variation: f64,
    /// Mean distance between shoulder-cutting gullies, m.
    pub saddle_spacing_m: f64,
    /// Compact support width of a saddle/gully, m.
    pub saddle_width_m: f64,
    /// Maximum gully/saddle incision into the layout, m.
    pub saddle_depth_m: f64,
    /// Gully reach behind the front, m.
    pub gully_run_m: f64,
    /// Lateral gully deviation, m.
    pub gully_meander_m: f64,
    /// Compact support of projecting buttresses, m.
    pub buttress_run_m: f64,
    /// Buttress relief as a fraction of cliff height.
    pub buttress_share: f64,
    /// Compact support of foot fans, m.
    pub fan_radius_m: f64,
    /// Foot fan relief as a fraction of cliff height.
    pub fan_share: f64,
    /// Main basin offset from anchor in the cliff's local plane, m.
    pub lake_offset_m: [f64; 2],
    /// Main lake bowl compact radius, m.
    pub lake_radius_m: f64,
    /// Main lake bowl depth below lowland, m.
    pub lake_depth_m: f64,
    /// Desired water plane above the world floor, m (actual spill caps it).
    pub lake_level_m: f64,
    /// Basin lobe axis relative to world +x, radians, independent of cliff yaw.
    pub lake_yaw_rad: f64,
    /// Lobe displacement along/across the basin axis, m.
    pub lake_lobe_offset_m: [f64; 2],
    /// Lobe compact radius, m.
    pub lake_lobe_radius_m: f64,
    /// Additional lobe depression, m.
    pub lake_lobe_depth_m: f64,
    /// Spring offset from anchor in the cliff's local plane, m.
    pub spring_offset_m: [f64; 2],
    /// Hall width/height/depth, m. Shared finishing protects roofs and lake shells.
    pub hall_size_m: [f64; 3],
    /// Hall floor height above lowland, m.
    pub hall_floor_m: f64,
}

impl Default for ScarpRecipe {
    fn default() -> Self {
        Self {
            base_m: 2.5,
            anchor_m: [32.0, 36.0],
            yaw_rad: 0.12,
            segments: 3,
            segment_length_m: 12.0,
            segment_gap_m: 2.0,
            cliff_height_m: 7.0,
            front_width_m: 3.0,
            back_slope_run_m: 12.0,
            cap_share: 0.55,
            back_offset_share: 0.25,
            curvature_m: 2.5,
            retreat_m: 2.0,
            height_variation: 0.15,
            saddle_spacing_m: 9.0,
            saddle_width_m: 1.5,
            saddle_depth_m: 1.25,
            gully_run_m: 7.0,
            gully_meander_m: 1.5,
            buttress_run_m: 4.0,
            buttress_share: 0.2,
            fan_radius_m: 5.0,
            fan_share: 0.08,
            lake_offset_m: [-4.0, -16.0],
            lake_radius_m: 8.5,
            lake_depth_m: 1.6,
            lake_level_m: 1.75,
            lake_yaw_rad: 0.65,
            lake_lobe_offset_m: [3.5, 1.5],
            lake_lobe_radius_m: 5.0,
            lake_lobe_depth_m: 0.45,
            spring_offset_m: [0.0, -5.0],
            hall_size_m: [3.0, 1.5, 4.0],
            hall_floor_m: 0.5,
        }
    }
}

fn rotate(p: [f64; 2], yaw: f64) -> [f64; 2] {
    let (s, c) = yaw.sin_cos();
    [c * p[0] - s * p[1], s * p[0] + c * p[1]]
}

impl ScarpRecipe {
    pub(crate) fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            (1..=16).contains(&self.segments),
            "scarp needs 1..=16 finite segments"
        );
        anyhow::ensure!(
            self.saddle_spacing_m.is_finite() && self.saddle_spacing_m > 0.0,
            "scarp saddle spacing must be positive and finite"
        );
        let length = self.segments as f64 * self.segment_length_m
            + self.segments.saturating_sub(1) as f64 * self.segment_gap_m;
        anyhow::ensure!(
            length / self.saddle_spacing_m <= 64.0,
            "scarp gully budget exceeds 64; increase saddle_spacing_m"
        );
        anyhow::ensure!(
            self.lake_depth_m + self.lake_lobe_depth_m < self.base_m,
            "scarp lake depths must leave ground above the world floor"
        );
        Ok(())
    }

    /// Authors a compact graph in metres. Layout consumes only the layout stream;
    /// every front ends in a rounded shoulder, and the upland has its own return slope.
    pub fn layout(&self, c: &Config, streams: &Streams) -> MacroPlan {
        self.validate().expect("invalid scarp layout settings");
        let point = |p: [f64; 2]| {
            let q = rotate(p, self.yaw_rad);
            [self.anchor_m[0] + q[0], self.anchor_m[1] + q[1]]
        };
        let mut state = c.seed ^ streams.layout;
        let mut random = || {
            state = crate::mix(state);
            // Pure numeric conversion: deterministic signed, unit-interval samples.
            2.0 * (state >> 11) as f64 / ((1u64 << 53) as f64) - 1.0
        };
        let mut plan = MacroPlan {
            origin_m: [0.0; 2],
            base_m: self.base_m,
            nodes: Vec::new(),
            curves: Vec::new(),
            basins: Vec::new(),
            frames: Vec::new(),
            spring_m: point(self.spring_offset_m),
        };
        let span = self.segments as f64 * self.segment_length_m
            + self.segments.saturating_sub(1) as f64 * self.segment_gap_m;
        for i in 0..self.segments {
            let centre = -0.5 * span
                + 0.5 * self.segment_length_m
                + i as f64 * (self.segment_length_m + self.segment_gap_m);
            let retreat = self.retreat_m * random();
            let height = self.cliff_height_m * (1.0 + self.height_variation * random());
            let bow = self.curvature_m * random();
            // Fixed four-chord approximation of a bounded parabola: no world raster.
            let front: Vec<_> = (0..=4)
                .map(|j| {
                    let t = j as f64 / 4.0;
                    [
                        centre + (t - 0.5) * self.segment_length_m,
                        retreat + bow * 4.0 * t * (1.0 - t),
                    ]
                })
                .collect();
            plan.curves.push(Curve {
                points_m: front.iter().copied().map(point).collect(),
                winding: [0, 0],
                width_m: self.front_width_m,
                relief_m: height * self.cap_share,
            });
            plan.curves.push(Curve {
                points_m: front
                    .iter()
                    .map(|p| point([p[0], p[1] + self.back_slope_run_m * self.back_offset_share]))
                    .collect(),
                winding: [0, 0],
                width_m: self.back_slope_run_m,
                relief_m: height * (1.0 - self.cap_share),
            });
            let u = centre + random() * self.segment_length_m * 0.5;
            for (v, radius, share) in [
                (
                    retreat - self.front_width_m * 0.5,
                    self.buttress_run_m,
                    self.buttress_share,
                ),
                (
                    retreat - self.front_width_m,
                    self.fan_radius_m,
                    self.fan_share,
                ),
            ] {
                plan.nodes.push(Node {
                    kind: NodeKind::Shoulder,
                    position_m: point([u, v]),
                    radius_m: radius,
                    relief_m: height * share,
                });
            }
            let mouth = point([centre, retreat + bow - self.front_width_m * 0.5]);
            plan.frames.push(FeatureFrame {
                origin_m: [mouth[0], self.base_m + self.hall_floor_m, mouth[1]],
                // The shared carver rotates world deltas *into* its local frame.
                yaw_rad: -self.yaw_rad,
                size_m: self.hall_size_m,
                opening: Opening::Hall,
            });
        }
        // Uneven tributaries cross caps and extend into the shoulders, rather than
        // a comb of parallel full-depth cuts. Negative curves remain finite too.
        let gullies = (span / self.saddle_spacing_m).ceil() as u32;
        for i in 0..gullies {
            let u = -span * 0.5 + (i as f64 + 0.5) * span / gullies as f64;
            let drift = random() * self.gully_meander_m;
            plan.curves.push(Curve {
                points_m: vec![
                    point([u + drift, -self.front_width_m]),
                    point([u, self.retreat_m * random()]),
                    point([u - drift, self.gully_run_m]),
                ],
                winding: [0, 0],
                width_m: self.saddle_width_m,
                relief_m: -self.saddle_depth_m,
            });
        }
        // A compact lobed bowl in its own frame. Its outline has no dependency on
        // cliff tangent or any array edge; only its foot-of-cliff location does.
        let lake = point(self.lake_offset_m);
        let lobe = rotate(self.lake_lobe_offset_m, self.lake_yaw_rad);
        for (position_m, radius_m, depth_m) in [
            (lake, self.lake_radius_m, self.lake_depth_m),
            (
                [lake[0] + lobe[0], lake[1] + lobe[1]],
                self.lake_lobe_radius_m,
                self.lake_lobe_depth_m,
            ),
        ] {
            plan.nodes.push(Node {
                kind: NodeKind::Basin,
                position_m,
                radius_m,
                relief_m: -depth_m,
            });
        }
        plan.basins.push(BasinIntent {
            position_m: lake,
            level_m: self.lake_level_m,
            principal: true,
        });
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain_plan::{Settings, fields, finish};
    use crate::{Erosion, Landform, Material, Topology, World};

    fn fixture() -> (Config, Settings) {
        let c = Config {
            width: 64,
            depth: 64,
            height: 32,
            voxel_m: 0.125,
            topology: Topology::Torus,
            ..Config::default()
        };
        // Hand-built eight-metre fixture. All assertions derive from these inputs,
        // never the current 64-metre preset or a seed's measured appearance.
        let recipe = ScarpRecipe {
            base_m: 1.5,
            anchor_m: [4.0, 4.5],
            yaw_rad: 0.2,
            segments: 2,
            segment_length_m: 1.5,
            segment_gap_m: 0.5,
            cliff_height_m: 1.0,
            front_width_m: 0.375,
            back_slope_run_m: 1.5,
            cap_share: 0.5,
            back_offset_share: 0.25,
            curvature_m: 0.25,
            retreat_m: 0.25,
            height_variation: 0.1,
            saddle_spacing_m: 1.25,
            saddle_width_m: 0.25,
            saddle_depth_m: 0.125,
            gully_run_m: 0.875,
            gully_meander_m: 0.125,
            buttress_run_m: 0.5,
            buttress_share: 0.1,
            fan_radius_m: 0.625,
            fan_share: 0.05,
            lake_offset_m: [-0.5, -2.0],
            lake_radius_m: 1.25,
            lake_depth_m: 0.75,
            lake_level_m: 1.25,
            lake_yaw_rad: 0.7,
            lake_lobe_offset_m: [0.5, 0.25],
            lake_lobe_radius_m: 0.875,
            lake_lobe_depth_m: 0.125,
            spring_offset_m: [0.0, -0.625],
            hall_size_m: [0.5, 0.25, 0.625],
            hall_floor_m: 0.125,
        };
        let mut s = Settings {
            scarp: Some(recipe),
            random_translation: false,
            erosion: Erosion::NONE,
            tidy_passes: 0,
            shell_m: 0.125,
            channel_width_m: 0.25,
            channel_max_cut_m: 0.25,
            channel_smooth_m: 0.25,
            channel_depth_m: 0.0,
            ..Settings::default()
        };
        s.fields.warp_m = 0.0;
        s.fields.broad_m = 0.0;
        s.fields.ridged_m = 0.0;
        s.fields.mantle_m = 0.125;
        s.water.min_lake_m2 = 0.125;
        (c, s)
    }

    #[test]
    fn finite_front_has_a_broad_return_and_a_separately_oriented_bowl() {
        let (c, mut s) = fixture();
        let r = s.scarp.as_mut().unwrap();
        r.segments = 1;
        r.yaw_rad = 0.0;
        r.curvature_m = 0.0;
        r.retreat_m = 0.0;
        r.height_variation = 0.0;
        r.buttress_share = 0.0;
        r.fan_share = 0.0;
        r.saddle_depth_m = 0.0;
        let r = r.clone();
        let p = s.layout(&c);
        let sampler = fields::Sampler::new(&c, &p, &s);
        let height = |z| {
            let (b, m, _) = sampler.sample([r.anchor_m[0], z], c.voxel_m);
            b + m
        };
        let front = height(r.anchor_m[1] - r.front_width_m);
        let crest = height(r.anchor_m[1]);
        let back = height(r.anchor_m[1] + r.front_width_m);
        assert!(
            crest > back && back > front,
            "a broad descending flank must remain behind the cap"
        );
        let end = r.anchor_m[1] + r.back_slope_run_m * (1.0 + r.back_offset_share);
        assert!(
            (height(end) - r.base_m).abs() < 1e-12,
            "upland must return to lowland"
        );
        assert_eq!(p.basins.iter().filter(|b| b.principal).count(), 1);
        let bowls: Vec<_> = p
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Basin)
            .collect();
        assert_eq!(bowls.len(), 2);
        let d = [
            bowls[1].position_m[0] - bowls[0].position_m[0],
            bowls[1].position_m[1] - bowls[0].position_m[1],
        ];
        let expected = rotate(r.lake_lobe_offset_m, r.lake_yaw_rad);
        assert!((d[0] - expected[0]).abs() < 1e-12 && (d[1] - expected[1]).abs() < 1e-12);
    }

    #[test]
    fn independent_streams_do_not_move_the_scarp_graph() {
        let (c, s) = fixture();
        let r = s.scarp.as_ref().unwrap();
        let mut other = s.streams;
        other.detail ^= 1;
        other.geology ^= 1;
        other.cavities ^= 1;
        assert_eq!(r.layout(&c, &s.streams), r.layout(&c, &other));
    }

    #[test]
    fn feature_frames_point_from_the_foot_into_the_upland() {
        let (c, s) = fixture();
        let recipe = s.scarp.as_ref().unwrap();
        let plan = s.layout(&c);
        let normal = rotate([0.0, 1.0], recipe.yaw_rad);
        for frame in plan.frames {
            let (sn, cs) = frame.yaw_rad.sin_cos();
            let u = cs * normal[0] - sn * normal[1];
            let t = sn * normal[0] + cs * normal[1];
            assert!(u.abs() < 1e-12 && (t - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn scarp_fields_and_derivatives_repeat_at_x_z_and_corner_seams() {
        let (c, mut s) = fixture();
        s.fields.warp_m = 0.0625;
        s.fields.broad_m = 0.03125;
        s.fields.ridged_m = 0.015625;
        let extent = c.width as f64 * c.voxel_m;
        for shift in [[-4.0, 0.0], [0.0, -4.5], [-4.0, -4.5]] {
            s.plan.origin_m = shift;
            let mut p = s.layout(&c);
            p.origin_m = shift;
            let sampler = fields::Sampler::new(&c, &p, &s);
            for a in [[0.0, 0.0], [0.0, 1.0], [1.0, 0.0]] {
                for image in [[extent, 0.0], [0.0, extent], [extent, extent]] {
                    let b = [a[0] + image[0], a[1] + image[1]];
                    let value = |p| {
                        let (r, m, h) = sampler.sample(p, c.voxel_m);
                        [r, m, h]
                    };
                    for (v, w) in value(a).into_iter().zip(value(b)) {
                        assert!((v - w).abs() < 1e-10);
                    }
                    for axis in 0..2 {
                        let derivative = |mut p: [f64; 2]| {
                            let eps = c.voxel_m * 1e-3;
                            p[axis] += eps;
                            let plus = value(p)[0];
                            p[axis] -= 2.0 * eps;
                            (plus - value(p)[0]) / (2.0 * eps)
                        };
                        assert!((derivative(a) - derivative(b)).abs() < 1e-8);
                    }
                }
            }
        }
    }

    #[test]
    fn seam_translations_preserve_finished_material_cavities_basins_and_routes() {
        let (c, s) = fixture();
        let p = s.layout(&c);
        let base = finish::prepare(&c, &s, &p).unwrap();
        for shift in [[32usize, 0usize], [0, 28], [32, 28]] {
            let mut p = p.clone();
            p.origin_m = [shift[0] as f64 * c.voxel_m, shift[1] as f64 * c.voxel_m];
            let moved = finish::prepare(&c, &s, &p).unwrap();
            for z in 0..c.depth {
                for x in 0..c.width {
                    let mx = (x + shift[0] as u32) % c.width;
                    let mz = (z + shift[1] as u32) % c.depth;
                    for y in 0..c.height {
                        assert_eq!(
                            base.volume.material[c.index(x as i64, y, z)],
                            moved.volume.material[c.index(mx as i64, y, mz)]
                        );
                    }
                    let a = (z * c.width + x) as usize;
                    let b = (mz * c.width + mx) as usize;
                    assert_eq!(base.volume.surface[a], moved.volume.surface[b]);
                    assert_eq!(base.sites[0].columns[a], moved.sites[0].columns[b]);
                }
            }
            assert_eq!(
                moved.spring,
                (
                    (base.spring.0 + shift[0] as u32) % c.width,
                    base.spring.1,
                    (base.spring.2 + shift[1] as u32) % c.depth
                )
            );
            let translated: Vec<_> = base
                .river
                .iter()
                .map(|&(x, z)| {
                    (
                        (x + shift[0] as u32) % c.width,
                        (z + shift[1] as u32) % c.depth,
                    )
                })
                .collect();
            assert_eq!(translated, moved.river);
            assert_eq!(base.report.eroded_m3, moved.report.eroded_m3);
            assert_eq!(base.report.carved_cells, moved.report.carved_cells);
            finish::audit_containment(
                &moved.volume,
                &moved.sites[0].columns,
                moved.sites[0].level_y,
            )
            .unwrap();
        }
    }

    #[test]
    fn finished_scarp_contains_water_below_spill_and_passes_the_short_walk_water_gate() {
        let (mut c, s) = fixture();
        let p = s.layout(&c);
        let ready = finish::prepare(&c, &s, &p).unwrap();
        let site = &ready.sites[0];
        finish::audit_containment(&ready.volume, &site.columns, site.level_y).unwrap();
        assert!(site.capacity_m3 > 0.0);
        assert!(site.level_y as f64 * c.voxel_m <= p.basins[0].level_m);
        // The retained footprint cannot cross any column below its own quantized level.
        for (i, &inside) in site.columns.iter().enumerate() {
            if inside {
                for j in c.wrap().neighbours4(i) {
                    assert!(
                        site.columns[j]
                            || (ready.volume.surface[j] + 1) as f64 * c.voxel_m
                                >= site.level_y as f64 * c.voxel_m
                    );
                }
            }
        }
        let routes = ready.walk_routes(0.5);
        assert!(routes.iter().any(|r| r.round_x && r.seam_x && r.seam_z));
        assert!(routes.iter().any(|r| r.round_z));
        let min_lake = s.water.min_lake_m2;
        c.landform = Landform::Planned(s);
        let mut world = World::new(c);
        // Same bounded 40-tick rest as the ordinary founding water gate.
        world.settle(40);
        assert!(crate::hydrate::lake(&world).visible_m2 >= min_lake);
        assert!(crate::walk::around_the_torus(&world, 0.5));
        let rain = world.config().voxel_volume();
        world.apply(crate::Command::RainPulse { volume_m3: rain });
        world.settle(2);
        assert!(world.view().total_residual().abs() < 1e-8);
        assert!(
            world
                .lake_drain()
                .iter()
                .all(
                    |&(x, y, z)| world.view().material_at(x as i64, y.saturating_sub(1), z)
                        != Material::Air
                )
        );
    }

    #[test]
    fn scarp_numeric_fields_have_registry_rows_and_invalid_work_budgets_are_refused() {
        let (c, mut s) = fixture();
        crate::registry::world()
            .check(&Config {
                landform: Landform::Planned(s.clone()),
                ..c.clone()
            })
            .unwrap();
        s.scarp.as_mut().unwrap().saddle_spacing_m = 0.0;
        assert!(s.validate(&c).is_err());
    }
}

pub(crate) fn rows() -> impl Iterator<Item = Row> {
    let (p, n, f, a) = (
        Range::positive(),
        Range::nonneg(),
        Range::fraction(),
        Range::any(),
    );
    [
        ("base_m", "m", p, "scarp lowland height"),
        ("anchor_m.*", "m", a, "local cliff group centre"),
        ("yaw_rad", "radians", a, "cliff tangent orientation"),
        (
            "segments",
            "count",
            Range::closed(1.0, 16.0),
            "bounded finite front count",
        ),
        ("segment_length_m", "m", p, "finite front length"),
        ("segment_gap_m", "m", n, "gap between cliff segments"),
        ("cliff_height_m", "m", p, "cap and shoulder relief"),
        ("front_width_m", "m", p, "narrow cap support"),
        (
            "back_slope_run_m",
            "m",
            p,
            "broad descending return support",
        ),
        ("cap_share", "fraction", f, "relief in narrow cap"),
        (
            "back_offset_share",
            "fraction",
            f,
            "upland offset relative to return support",
        ),
        ("curvature_m", "m", n, "front bow amplitude"),
        ("retreat_m", "m", n, "segment retreat amplitude"),
        (
            "height_variation",
            "fraction",
            f,
            "segment height variation",
        ),
        ("saddle_spacing_m", "m", p, "mean gully spacing"),
        ("saddle_width_m", "m", p, "gully compact support"),
        ("saddle_depth_m", "m", n, "gully and saddle incision"),
        ("gully_run_m", "m", p, "gully reach behind front"),
        ("gully_meander_m", "m", n, "lateral tributary deviation"),
        ("buttress_run_m", "m", p, "projecting buttress support"),
        ("buttress_share", "fraction", f, "buttress relief share"),
        ("fan_radius_m", "m", p, "depositional foot fan support"),
        ("fan_share", "fraction", f, "foot fan relief share"),
        (
            "lake_offset_m.*",
            "m",
            a,
            "foot basin location in cliff frame",
        ),
        ("lake_radius_m", "m", p, "principal bowl support"),
        ("lake_depth_m", "m", p, "principal bowl depression"),
        ("lake_level_m", "m", p, "desired lake plane capped at spill"),
        (
            "lake_yaw_rad",
            "radians",
            a,
            "independent basin lobe orientation",
        ),
        (
            "lake_lobe_offset_m.*",
            "m",
            a,
            "lobe displacement in basin frame",
        ),
        ("lake_lobe_radius_m", "m", p, "secondary lobe support"),
        (
            "lake_lobe_depth_m",
            "m",
            n,
            "additional basin lobe depression",
        ),
        (
            "spring_offset_m.*",
            "m",
            a,
            "spring position in cliff frame",
        ),
        ("hall_size_m.*", "m", p, "local hall width height depth"),
        ("hall_floor_m", "m", n, "hall floor above lowland"),
    ]
    .into_iter()
    .map(|(key, unit, range, what)| {
        Row::new(
            format!("world.landform.planned.scarp.{key}"),
            unit,
            range,
            what,
        )
        .optional()
    })
}
