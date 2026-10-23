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
    /// Retreat amplitude along and between finite fronts, m.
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
    /// Lateral gully deviation, including mouth-position jitter, m.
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

/// An unwrapped front in the recipe's local plane. Retreat is a field along
/// the front, rather than a translation of a straight, four-chord wall.
struct Front {
    centre_m: f64,
    length_m: f64,
    retreat_m: [f64; 2],
    bow_m: f64,
    meander_m: f64,
}

impl Front {
    fn at(&self, t: f64) -> [f64; 2] {
        let envelope = 4.0 * t * (1.0 - t);
        [
            self.centre_m + (t - 0.5) * self.length_m,
            self.retreat_m[0] * (1.0 - t)
                + self.retreat_m[1] * t
                + envelope * (self.bow_m + self.meander_m * (std::f64::consts::TAU * t).sin()),
        ]
    }

    fn tangent(&self, t: f64) -> [f64; 2] {
        let (s, c) = (std::f64::consts::TAU * t).sin_cos();
        let dz = self.retreat_m[1] - self.retreat_m[0]
            + 4.0 * (1.0 - 2.0 * t) * (self.bow_m + self.meander_m * s)
            + 4.0 * t * (1.0 - t) * self.meander_m * std::f64::consts::TAU * c;
        let length = self.length_m.hypot(dz);
        [self.length_m / length, dz / length]
    }

    fn offset(&self, t: f64, along_m: f64, across_m: f64) -> [f64; 2] {
        let p = self.at(t);
        let u = self.tangent(t);
        [
            p[0] + along_m * u[0] - across_m * u[1],
            p[1] + along_m * u[1] + across_m * u[0],
        ]
    }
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
            // The counter step avoids the finalizer's absorbing zero when a
            // world seed happens to equal the layout stream salt.
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let bits = crate::mix(state);
            // Pure numeric conversion: deterministic signed, unit-interval samples.
            2.0 * (bits >> 11) as f64 / ((1u64 << 53) as f64) - 1.0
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
        let mut fronts = Vec::new();
        for i in 0..self.segments {
            let centre = -0.5 * span
                + 0.5 * self.segment_length_m
                + i as f64 * (self.segment_length_m + self.segment_gap_m);
            let retreat = [self.retreat_m * random(), self.retreat_m * random()];
            let height = self.cliff_height_m * (1.0 + self.height_variation * random());
            let bend = random();
            // A configured bow must not disappear for a seed near zero. The two
            // retreat endpoints also give each segment its own overall heading.
            let front = Front {
                centre_m: centre,
                length_m: self.segment_length_m,
                retreat_m: retreat,
                bow_m: self.curvature_m
                    * if bend < 0.0 { -1.0 } else { 1.0 }
                    * (1.0 + bend.abs())
                    * 0.5,
                meander_m: self.retreat_m * random(),
            };
            // Sample curves at the geological grid's scale, not four long ruled
            // chords. This is graph sampling only; finishing still owns the raster.
            let steps = (self.segment_length_m / (2.0 * c.voxel_m))
                .ceil()
                .clamp(4.0, 128.0) as usize;
            let samples: Vec<_> = (0..=steps)
                .map(|j| {
                    let t = j as f64 / steps as f64;
                    front.at(t)
                })
                .collect();
            plan.curves.push(Curve {
                points_m: samples.iter().copied().map(point).collect(),
                winding: [0, 0],
                width_m: self.front_width_m,
                relief_m: height * self.cap_share,
            });
            // Share the upland relief between overlapping supports at the cap
            // and behind it. A single displaced copy left a second parallel
            // crest and a continuous trough where the narrow cap faded out.
            let phase = random() * std::f64::consts::PI;
            for back in [false, true] {
                plan.curves.push(Curve {
                    points_m: (0..=steps)
                        .map(|j| {
                            let t = j as f64 / steps as f64;
                            let offset = if back {
                                self.back_offset_share
                                    * (self.back_slope_run_m
                                        + self.retreat_m
                                            * (std::f64::consts::TAU * t + phase).sin())
                            } else {
                                0.0
                            };
                            point(front.offset(t, 0.0, offset))
                        })
                        .collect(),
                    winding: [0, 0],
                    width_m: self.back_slope_run_m,
                    relief_m: height * (1.0 - self.cap_share) * 0.5,
                });
            }
            let t = (1.0 + random()) * 0.5;
            for (offset, radius, share) in [
                (
                    -self.front_width_m * 0.5,
                    self.buttress_run_m,
                    self.buttress_share,
                ),
                (-self.front_width_m, self.fan_radius_m, self.fan_share),
            ] {
                plan.nodes.push(Node {
                    kind: NodeKind::Shoulder,
                    position_m: point(front.offset(t, 0.0, offset)),
                    radius_m: radius,
                    relief_m: height * share,
                });
            }
            let mouth = point(front.offset(0.5, 0.0, -self.front_width_m * 0.5));
            let tangent = front.tangent(0.5);
            plan.frames.push(FeatureFrame {
                origin_m: [mouth[0], self.base_m + self.hall_floor_m, mouth[1]],
                // The shared carver rotates world deltas *into* its local frame.
                yaw_rad: -(self.yaw_rad + tangent[1].atan2(tangent[0])),
                size_m: self.hall_size_m,
                opening: Opening::Hall,
            });
            fronts.push(front);
        }
        // Uneven tributaries cross caps and extend into the shoulders. Incision
        // tapers with the landform support: a reach is not a full-depth trench
        // continued beyond the broad return onto the lowland.
        let gullies = (span / self.saddle_spacing_m).ceil() as u32;
        for i in 0..gullies {
            let spacing = span / gullies as f64;
            // Stratified jitter preserves a finite work budget and order while
            // moving the mouths themselves, not just their remote endpoints.
            let u = -span * 0.5
                + (i as f64 + 0.5) * spacing
                + random() * self.gully_meander_m.min(spacing * 0.5);
            let front = fronts
                .iter()
                .min_by(|a, b| (a.centre_m - u).abs().total_cmp(&(b.centre_m - u).abs()))
                .unwrap();
            let t = ((u - front.centre_m) / front.length_m + 0.5).clamp(0.0, 1.0);
            let drift = random() * self.gully_meander_m;
            let reach = random();
            // Some tributaries breach the whole shoulder; the others stop on
            // the upland. Their slant, reach and bend are independent draws.
            let support = self.back_slope_run_m * (1.0 + self.back_offset_share);
            let run = if reach > 0.0 {
                support
            } else {
                (self.gully_run_m * (1.0 + reach * 0.5)).min(support)
            };
            let controls = [
                front.offset(t, drift, -self.front_width_m),
                front.at(t),
                front.offset(t, -drift, run * 0.5),
                front.offset(t, self.gully_meander_m * random(), run),
            ];
            // Eight graph samples per narrowest support, matching the shared
            // smoother's quadrature scale; voxel refinement adds no new nodes.
            let course = super::channel::smooth(&controls, 1.0, self.saddle_width_m);
            let cap = front.at(t);
            let tangent = front.tangent(t);
            // Integrate compact kernels along the shared C1 course. Per-support
            // width and incision allow a broad, shallow termination, which a
            // constant-width/depth Curve cannot express. For the shared kernel,
            // integral(-radius..radius) = 2*radius/3, hence the 3/2 normalization.
            for edge in course.windows(2) {
                let length = (edge[1][0] - edge[0][0]).hypot(edge[1][1] - edge[0][1]);
                let q = [
                    (edge[0][0] + edge[1][0]) * 0.5,
                    (edge[0][1] + edge[1][1]) * 0.5,
                ];
                let across = -(q[0] - cap[0]) * tangent[1] + (q[1] - cap[1]) * tangent[0];
                let fraction = if across < 0.0 {
                    -across / self.front_width_m
                } else {
                    across / run
                }
                .clamp(0.0, 1.0);
                let fade = (1.0 - fraction).powi(4) * (1.0 + 4.0 * fraction);
                let width = self.saddle_width_m
                    + (self.fan_radius_m.max(self.saddle_width_m) - self.saddle_width_m) * fraction;
                let position_m = point(q);
                // A compact incision support must fit inside at least one
                // uplifting support. Even a tiny negative tail on a perfectly
                // level plain can quantize to a one-voxel slot.
                let clearance = plan
                    .curves
                    .iter()
                    .filter(|curve| curve.relief_m > 0.0)
                    .flat_map(|curve| {
                        curve.points_m.windows(2).map(move |edge| {
                            let d = [edge[1][0] - edge[0][0], edge[1][1] - edge[0][1]];
                            let q = [position_m[0] - edge[0][0], position_m[1] - edge[0][1]];
                            let t = ((q[0] * d[0] + q[1] * d[1])
                                / (d[0] * d[0] + d[1] * d[1]).max(f64::EPSILON))
                            .clamp(0.0, 1.0);
                            curve.width_m - (q[0] - t * d[0]).hypot(q[1] - t * d[1])
                        })
                    })
                    .fold(0.0, f64::max);
                let width = width.min(clearance);
                if width <= f64::EPSILON {
                    continue;
                }
                plan.nodes.push(Node {
                    kind: NodeKind::Saddle,
                    position_m,
                    radius_m: width,
                    relief_m: -self.saddle_depth_m * fade * length * 1.5 / width,
                });
            }
            plan.nodes.push(Node {
                kind: NodeKind::Shoulder,
                position_m: point(controls[0]),
                radius_m: self.fan_radius_m,
                relief_m: self.cliff_height_m * self.fan_share,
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
        for (frame, curves) in plan.frames.iter().zip(plan.curves.chunks(3)) {
            let cap = &curves[0].points_m;
            let middle = cap[cap.len() / 2];
            let normal = [
                (middle[0] - frame.origin_m[0]) / (recipe.front_width_m * 0.5),
                (middle[1] - frame.origin_m[2]) / (recipe.front_width_m * 0.5),
            ];
            let (sn, cs) = frame.yaw_rad.sin_cos();
            let u = cs * normal[0] - sn * normal[1];
            let t = sn * normal[0] + cs * normal[1];
            assert!(u.abs() < 1e-12 && (t - 1.0).abs() < 1e-12);
        }
    }

    fn shape_fixture(seed: u64, yaw: f64) -> (Config, Settings) {
        let (mut c, mut s) = fixture();
        c.width = 96;
        c.depth = 96;
        c.height = 40;
        c.seed = seed;
        s.coarse_cell_m = c.voxel_m;
        s.channel_smooth_m = 1.0;
        let r = s.scarp.as_mut().unwrap();
        r.anchor_m = [6.0, 7.0];
        r.segments = 1;
        r.segment_length_m = 6.0;
        r.yaw_rad = yaw;
        r.cliff_height_m = 1.5;
        r.curvature_m = 1.0;
        r.retreat_m = 0.5;
        r.back_slope_run_m = 2.0;
        r.saddle_spacing_m = 1.0;
        r.gully_meander_m = 0.375;
        r.saddle_width_m = 0.25;
        r.saddle_depth_m = 0.5;
        r.lake_offset_m = [-0.5, -3.5];
        r.spring_offset_m = [-2.0, -3.0];
        (c, s)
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

    /// Find the crest cells behind the steep face on the *finished* surface.
    /// The graph only locates a search corridor; it does not supply the trace.
    fn top_edge(v: &crate::generate::Volume, cap: &Curve) -> Vec<[f64; 2]> {
        let cell = v.config.voxel_m;
        let mut trace = Vec::new();
        for triple in cap.points_m.windows(3) {
            let p = triple[1];
            let d = [triple[2][0] - triple[0][0], triple[2][1] - triple[0][1]];
            let len = d[0].hypot(d[1]);
            let n = [-d[1] / len, d[0] / len];
            let steps = (cap.width_m / cell).ceil() as i32;
            let mut peak = f64::NEG_INFINITY;
            let mut at = p;
            // Start at the lowland side, keeping the first (frontmost) crest
            // cell on a quantized plateau, rather than its arbitrary far edge.
            for j in -steps..=steps {
                let q = [p[0] + n[0] * j as f64 * cell, p[1] + n[1] * j as f64 * cell];
                let h = surface_at(v, q);
                if h > peak {
                    peak = h;
                    at = [
                        (q[0] / cell).floor() * cell + cell * 0.5,
                        (q[1] / cell).floor() * cell + cell * 0.5,
                    ];
                }
            }
            if trace.last() != Some(&at) {
                trace.push(at);
            }
        }
        trace
    }

    fn chord_error(trace: &[[f64; 2]]) -> f64 {
        let a = trace[0];
        let b = trace[trace.len() - 1];
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = d[0].hypot(d[1]).max(f64::EPSILON);
        trace
            .iter()
            .map(|p| ((p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]).abs() / len)
            .fold(0.0, f64::max)
    }

    fn longest_straight(trace: &[[f64; 2]], tolerance_m: f64) -> f64 {
        let mut longest = 0.0_f64;
        for first in 0..trace.len() {
            for last in first + 1..trace.len() {
                let part = &trace[first..=last];
                if chord_error(part) <= tolerance_m {
                    // All directions, including oblique lines and non-unit
                    // lattice slopes; this is not an x/z-only run counter.
                    longest = longest.max(
                        (part[part.len() - 1][0] - part[0][0])
                            .hypot(part[part.len() - 1][1] - part[0][1]),
                    );
                }
            }
        }
        longest
    }

    /// Search the entire finished torus, including flats, without using graph
    /// locations. Endpoints on a one-cell annulus resolve every bearing to one
    /// voxel over the shared straight-run limit, including non-unit grid slopes.
    fn straight_incision(
        v: &crate::generate::Volume,
        limit_m: f64,
        bank_m: f64,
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
    fn finished_surface_has_no_long_straight_incision_on_slopes_or_plain() {
        for (seed, yaw) in [(1, 0.0), (2, 0.7)] {
            let (c, s) = shape_fixture(seed, yaw);
            let p = s.layout(&c);
            let ready = finish::prepare(&c, &s, &p).unwrap();
            let limit = 2.0 * s.channel_smooth_m;
            // Also check the continuous graph outside uplift support. A tiny
            // subtraction here may quantize to a slot despite a shallow profile.
            let mut cut = p.clone();
            cut.nodes.retain(|n| n.kind != NodeKind::Basin);
            let mut uncut = cut.clone();
            uncut.nodes.retain(|n| n.kind != NodeKind::Saddle);
            let cut_sampler = fields::Sampler::new(&c, &cut, &s);
            let uncut_sampler = fields::Sampler::new(&c, &uncut, &s);
            let height = |sampler: &fields::Sampler<'_>, q| {
                let (rock, mantle, _) = sampler.sample(q, c.voxel_m);
                rock + mantle
            };
            let mut flats = 0;
            for z in 0..c.depth {
                for x in 0..c.width {
                    let q = [(x as f64 + 0.5) * c.voxel_m, (z as f64 + 0.5) * c.voxel_m];
                    let before = height(&uncut_sampler, q);
                    if (before - p.base_m).abs() < 1e-12 {
                        flats += 1;
                        assert!(
                            (height(&cut_sampler, q) - before).abs() < 1e-12,
                            "gully cuts unsupported plain at {q:?}"
                        );
                    }
                }
            }
            assert!(flats > 0, "fixture must include the unsupported plain");
            // Check narrow cuts and wider tapered reaches, with bank scales
            // derived from the requested gully/fan supports and voxel size.
            let banks = (s.scarp.as_ref().unwrap().fan_radius_m / c.voxel_m).ceil() as usize;
            for bank in 1..=banks {
                let slot = straight_incision(&ready.volume, limit, bank as f64 * c.voxel_m);
                assert!(
                    slot.is_none(),
                    "seed={seed} yaw={yaw} straight incision {slot:?}, limit={limit} m bank_cells={bank}"
                );
            }
            println!(
                "scarp whole surface seed={seed} yaw={yaw}: no straight incision > {limit:.3} m"
            );
        }
    }

    #[test]
    fn whole_surface_detector_rejects_slots_on_plain_at_oblique_and_seam_bearings() {
        let (c, s) = shape_fixture(1, 0.0);
        let mut v = finish::prepare(&c, &s, &s.layout(&c)).unwrap().volume;
        let limit = 2.0 * s.channel_smooth_m;
        for direction in [[1.0_f64, 0.0], [0.0, 1.0], [1.0, 2.0], [3.0, -5.0]] {
            v.surface.fill(12);
            let length = direction[0].hypot(direction[1]);
            let u = [direction[0] / length, direction[1] / length];
            for z in 0..c.depth {
                for x in 0..c.width {
                    // Put the incision across x/z seams, away from the scarp;
                    // the detector gets only the finished surface, no centreline.
                    let d = c.wrap_m().delta(
                        (0.0, 0.0),
                        ((x as f64 + 0.5) * c.voxel_m, (z as f64 + 0.5) * c.voxel_m),
                    );
                    let along = d.0 * u[0] + d.1 * u[1];
                    let across = -d.0 * u[1] + d.1 * u[0];
                    if along.abs() < limit && across.abs() < c.voxel_m {
                        v.surface[(z * c.width + x) as usize] -= 2;
                    }
                }
            }
            assert!(
                straight_incision(&v, limit, 3.0 * c.voxel_m).is_some(),
                "missed plain slot along {direction:?}"
            );
        }
        v.surface.fill(12);
        assert!(straight_incision(&v, limit, 3.0 * c.voxel_m).is_none());
    }

    #[test]
    fn finished_top_edge_turns_at_resolved_scale_in_any_direction() {
        for (seed, yaw) in [(1, 0.0), (2, 0.7)] {
            let (c, mut s) = shape_fixture(seed, yaw);
            // Isolate the front mechanism from tributary notches. Otherwise a
            // perfectly straight wall could pass because the comb interrupted it.
            s.scarp.as_mut().unwrap().saddle_depth_m = 0.0;
            let p = s.layout(&c);
            let ready = finish::prepare(&c, &s, &p).unwrap();
            let trace = top_edge(&ready.volume, &p.curves[0]);
            assert!(trace.len() > 2);
            let longest = longest_straight(&trace, f64::EPSILON);
            let bend = chord_error(&trace);
            // Reuse the shared channel limit: two smoothing supports. A bend
            // must also span two voxels, so subvoxel curvature cannot pass.
            let limit = 2.0 * s.channel_smooth_m;
            assert!(
                longest <= limit,
                "seed={seed} yaw={yaw} straight_m={longest} limit_m={limit}"
            );
            assert!(bend >= 2.0 * c.voxel_m, "unresolved curvature: {bend} m");
            println!(
                "scarp top edge seed={seed} yaw={yaw}: longest_straight_m={longest:.3} limit_m={limit:.3} bend_m={bend:.3}"
            );
        }
        // A ruled oblique wall must fail the same detector; rotating the old
        // defect is not sufficient. These are fixture cells, not world hashes.
        let straight: Vec<_> = (0..32)
            .map(|i| [i as f64 * 0.125, i as f64 * 0.25])
            .collect();
        assert!(longest_straight(&straight, 0.0625) > 2.0);
        assert_eq!(chord_error(&straight), 0.0);
    }

    #[test]
    fn finished_gully_mouths_have_nonperiodic_spacing() {
        for (seed, yaw) in [(1, 0.0), (2, 0.7)] {
            let (c, mut s) = shape_fixture(seed, yaw);
            // Isolate mouth placement from front curvature: an equal-spacing
            // comb must fail even when another stage would bend the cliff.
            let r = s.scarp.as_mut().unwrap();
            r.curvature_m = 0.0;
            r.retreat_m = 0.0;
            let p = s.layout(&c);
            let cut = finish::prepare(&c, &s, &p).unwrap();
            let mut uncut = s.clone();
            uncut.scarp.as_mut().unwrap().saddle_depth_m = 0.0;
            let uncut = finish::prepare(&c, &uncut, &uncut.layout(&c)).unwrap();
            let cap = &p.curves[0].points_m;
            let mut along = 0.0;
            let mut mouths = Vec::new();
            let mut cluster = Vec::new();
            for pair in cap.windows(2) {
                let length = (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
                // Resolve every voxel of a mouth even when the graph samples
                // are two voxels apart or the front is oblique to the grid.
                let steps = (length / (c.voxel_m * 0.5)).ceil() as usize;
                for j in 1..=steps {
                    let t = j as f64 / steps as f64;
                    let q = [
                        pair[0][0] + t * (pair[1][0] - pair[0][0]),
                        pair[0][1] + t * (pair[1][1] - pair[0][1]),
                    ];
                    along += length / steps as f64;
                    if surface_at(&uncut.volume, q) - surface_at(&cut.volume, q) >= c.voxel_m {
                        cluster.push(along);
                    } else if !cluster.is_empty() {
                        mouths.push(cluster.iter().sum::<f64>() / cluster.len() as f64);
                        cluster.clear();
                    }
                }
            }
            if !cluster.is_empty() {
                mouths.push(cluster.iter().sum::<f64>() / cluster.len() as f64);
            }
            assert!(
                mouths.len() >= 3,
                "need three resolved mouth cuts: {mouths:?}"
            );
            let gaps: Vec<_> = mouths.windows(2).map(|p| p[1] - p[0]).collect();
            let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
            let cv = (gaps.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / gaps.len() as f64)
                .sqrt()
                / mean;
            // Irregularity must exceed a voxel of spacing, relative to the
            // requested mean. This rejects periodic teeth plus raster roundoff.
            let bound = c.voxel_m / s.scarp.as_ref().unwrap().saddle_spacing_m;
            assert!(
                cv > bound,
                "seed={seed} yaw={yaw} gap_cv={cv} bound={bound} mouths={mouths:?}"
            );
            println!(
                "scarp gully mouths seed={seed} yaw={yaw}: count={} gap_cv={cv:.3} bound={bound:.3}",
                mouths.len()
            );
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
