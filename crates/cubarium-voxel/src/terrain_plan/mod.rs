//! Shared periodic terrain pipeline (TERRAIN-P01).
//!
//! Recipe contract for P2–P5: author a [`MacroPlan`] in metres, then call
//! [`prepare`]. Nodes have compact support; curves retain unwrapped control points
//! and explicit winding. A recipe must not rasterize, rotate a tiled image, seed
//! water, or carve a finished world. `origin_m` translates the *entire* recipe,
//! including noise, geology, cavities, basins and spring, without changing its seed.
//! Keep physical feature sizes when enlarging the world; add graph features instead.
//! Exactly one basin intent is principal. Secondary basins have finite storage,
//! no drain, and no common water datum. Frames point their local +z into the rock.
//! `prepare` returns geometry and audits; installation and ordinary founding retain
//! the existing water ledger. Report failure on the requested seed; never redraw here.

pub mod basins;
pub mod crater;
mod channel;
pub mod fields;
pub mod finish;
pub mod massif;
mod rows;
pub mod ridge;
pub mod scarp;

use crate::{Config, Erosion, Water};
pub use finish::{PreparedTerrain, prepare};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Peak,
    Shoulder,
    Saddle,
    Basin,
    Spill,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub kind: NodeKind,
    /// Position in the recipe's local x/z plane, m.
    pub position_m: [f64; 2],
    /// Compact support radius, m; strictly below half either period.
    pub radius_m: f64,
    /// Signed relief above the shared base, m.
    pub relief_m: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    /// Unwrapped local x/z control points, m. Segments must be shorter than half a period.
    pub points_m: Vec<[f64; 2]>,
    /// Endpoint laps in x/z. Added to the last point before sampling.
    pub winding: [i32; 2],
    /// Compact cross-section support radius, m.
    pub width_m: f64,
    /// Signed crest uplift (positive) or valley incision (negative), m.
    pub relief_m: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BasinIntent {
    /// A point inside the intended bowl, local x/z m.
    pub position_m: [f64; 2],
    /// Desired water surface, m above the world floor; capped by its actual spill.
    pub level_m: f64,
    pub principal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    Hall,
    Arch,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FeatureFrame {
    /// Mouth centre x/y/z, m; local +z points into the mass.
    pub origin_m: [f64; 3],
    /// Rotation in the x/z plane, radians.
    pub yaw_rad: f64,
    /// Width, height and depth of the opening, m.
    pub size_m: [f64; 3],
    pub opening: Opening,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MacroPlan {
    /// Translation in x/z metres, also applied to noise and geology.
    pub origin_m: [f64; 2],
    /// Shared lowland elevation, metres above y=0.
    pub base_m: f64,
    pub nodes: Vec<Node>,
    pub curves: Vec<Curve>,
    pub basins: Vec<BasinIntent>,
    pub frames: Vec<FeatureFrame>,
    /// Principal spring's local x/z position, m. Its y is seated on the finished channel.
    pub spring_m: [f64; 2],
}

impl Default for MacroPlan {
    fn default() -> Self {
        Self {
            origin_m: [0.0, 0.0],
            base_m: 2.5,
            nodes: vec![
                Node {
                    kind: NodeKind::Peak,
                    position_m: [23.0, 35.0],
                    radius_m: 15.0,
                    relief_m: 7.0,
                },
                Node {
                    kind: NodeKind::Peak,
                    position_m: [40.0, 39.0],
                    radius_m: 12.0,
                    relief_m: 5.0,
                },
                Node {
                    kind: NodeKind::Saddle,
                    position_m: [32.0, 37.0],
                    radius_m: 8.0,
                    relief_m: 1.0,
                },
                Node {
                    kind: NodeKind::Basin,
                    position_m: [31.0, 18.0],
                    radius_m: 10.0,
                    relief_m: -1.75,
                },
            ],
            curves: vec![],
            basins: vec![BasinIntent {
                position_m: [31.0, 18.0],
                level_m: 1.75,
                principal: true,
            }],
            frames: vec![FeatureFrame {
                origin_m: [23.0, 4.0, 30.0],
                yaw_rad: 0.0,
                size_m: [3.0, 1.5, 5.0],
                opening: Opening::Hall,
            }],
            spring_m: [27.0, 29.0],
        }
    }
}

/// Stable stream salts, independent of feature count in any other stage.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Streams {
    pub layout: u64,
    pub detail: u64,
    pub geology: u64,
    pub cavities: u64,
}
impl Default for Streams {
    fn default() -> Self {
        Self {
            layout: 0x504c414e,
            detail: 0x44455441,
            geology: 0x47454f4c,
            cavities: 0x43415645,
        }
    }
}

/// Shared numerical and material settings. Defaults are a demonstration, not a look choice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub plan: MacroPlan,
    /// Optional P4 Cartesian uplift cluster; downstream processing is shared.
    pub massif: Option<massif::MassifRecipe>,
    /// Optional P3 graph author; lengths are in metres.
    pub ridge: Option<ridge::RidgeRecipe>,
    /// Optional P5 enclosing rim and lake author.
    pub crater: Option<crater::CraterRecipe>,
    /// Optional organic scarp layout; downstream processing is shared.
    pub scarp: Option<scarp::ScarpRecipe>,
    /// Optional stacked rock masses round a big lake: its own Compose → Stack → Water →
    /// Carve pipeline ([`crate::terrain_stack`]); only installation is shared.
    pub stack: Option<crate::terrain_stack::StackRecipe>,
    pub fields: fields::Settings,
    pub erosion: Erosion,
    pub water: Water,
    pub streams: Streams,
    /// Geological sample edge, m; an integer multiple of the voxel edge.
    pub coarse_cell_m: f64,
    /// Roof and basin shell thickness, m.
    pub shell_m: f64,
    /// Channel bed width, m.
    pub channel_width_m: f64,
    /// Maximum deliberate incision at any channel column, m.
    pub channel_max_cut_m: f64,
    /// Descending channel grade, m/m.
    pub channel_grade: f64,
    /// Cost per unit slope away from the steepest local descent, dimensionless.
    pub channel_slope_cost: f64,
    /// Cost per unit ground hardness, dimensionless.
    pub channel_hardness_cost: f64,
    /// Maximum chord deviation when selecting channel smoothing controls, m.
    pub channel_smooth_m: f64,
    /// Desired extra bed incision below the descending terrain envelope, m.
    pub channel_depth_m: f64,
    /// Width/depth scale at the spring and lake, fraction of mid-course size.
    pub channel_end_scale: f64,
    /// Fractional width/depth variation along the course.
    pub channel_variation: f64,
    /// Wavelength of width/depth variation along the course, m.
    pub channel_variation_m: f64,
    /// Bounded tidy sweeps, count.
    pub tidy_passes: u32,
    /// Whether to translate the demonstration graph with the layout stream.
    pub random_translation: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            plan: MacroPlan::default(),
            massif: None,
            ridge: None,
            crater: None,
            scarp: None,
            stack: None,
            fields: fields::Settings::default(),
            erosion: Erosion {
                iterations: 8,
                ..Erosion::DEFAULT
            },
            water: Water {
                min_tier_pools: 0,
                min_groves: 0,
                min_halls: 0,
                ..Water::DEFAULT
            },
            streams: Streams::default(),
            coarse_cell_m: 0.25,
            shell_m: 0.375,
            channel_width_m: 0.75,
            channel_max_cut_m: 1.0,
            channel_grade: 0.01,
            channel_slope_cost: 4.0,
            channel_hardness_cost: 2.0,
            channel_smooth_m: 1.0,
            channel_depth_m: 0.125,
            channel_end_scale: 0.65,
            channel_variation: 0.12,
            channel_variation_m: 3.0,
            tidy_passes: 2,
            random_translation: true,
        }
    }
}
impl Settings {
    /// Resolve only the layout stream. Recipe workers can replace this with their own
    /// `layout(config, streams) -> MacroPlan`; downstream stages consume no layout RNG.
    pub fn layout(&self, c: &Config) -> MacroPlan {
        let recipe = self.crater.as_ref().map(|r| r.layout(c, &self.streams))
            .or_else(|| self.massif.as_ref().map(|r| r.layout(c, &self.streams)))
            .or_else(|| self.ridge.as_ref().map(|r| r.layout(c, &self.streams)))
            .or_else(|| self.scarp.as_ref().map(|r| r.layout(c, &self.streams)))
            .or_else(|| self.stack.as_ref().map(|r| r.layout(c, &self.streams)));
        let authored = recipe.is_some();
        let mut p = recipe.unwrap_or_else(|| self.plan.clone());
        if authored {
            p.origin_m = self.plan.origin_m;
        }
        if self.random_translation {
            for (axis, n) in [c.width, c.depth].into_iter().enumerate() {
                let u = crate::mix(c.seed ^ self.streams.layout ^ axis as u64);
                p.origin_m[axis] += (u % u64::from(n)) as f64 * c.voxel_m;
            }
        }
        p
    }

    pub fn validate(&self, c: &Config) -> anyhow::Result<()> {
        use anyhow::ensure;
        let table = Config {
            landform: crate::Landform::Planned(self.clone()),
            seed: 0,
            noise_seed: 0,
            ..c.clone()
        };
        crate::registry::world()
            .check(&table)
            .map_err(anyhow::Error::msg)?;
        if let Some(r) = &self.massif { r.validate(c)?; }
        if let Some(r) = &self.ridge { r.validate(c)?; }
        if let Some(r) = &self.crater { r.validate(c)?; }
        if let Some(r) = &self.stack { r.validate(c)?; }
        ensure!(c.height >= 4, "planned terrain needs headroom");
        ensure!(
            self.fields.hardness[0] <= self.fields.hardness[1],
            "hardness endpoints must be ordered"
        );
        ensure!(
            self.erosion.deposit <= 1.0,
            "deposition cannot exceed available load"
        );
        ensure!(c.topology.wraps_z(), "planned terrain requires a torus");
        if let Some(recipe) = &self.scarp {
            recipe.validate()?;
        }
        let plan = self.layout(c);
        let ratio = self.coarse_cell_m / c.voxel_m;
        ensure!(
            ratio >= 1.0 && (ratio - ratio.round()).abs() < 1e-9,
            "coarse_cell_m must be an integer multiple of voxel_m"
        );
        ensure!(
            c.width % ratio as u32 == 0 && c.depth % ratio as u32 == 0,
            "coarse grid must divide both periods"
        );
        ensure!(
            plan.basins.iter().filter(|b| b.principal).count() == 1,
            "exactly one principal basin is required"
        );
        let extent = [
            f64::from(c.width) * c.voxel_m,
            f64::from(c.depth) * c.voxel_m,
        ];
        let half = extent[0].min(extent[1]) * 0.5;
        for n in &plan.nodes {
            ensure!(
                n.radius_m > 0.0 && n.radius_m < half,
                "node support must end before its antipode"
            );
        }
        for curve in &plan.curves {
            ensure!(
                curve.width_m > 0.0 && curve.width_m < half && curve.points_m.len() >= 2,
                "invalid curve support"
            );
            for pair in curve.unwrapped(extent).windows(2) {
                for a in 0..2 {
                    ensure!(
                        (pair[1][a] - pair[0][a]).abs() * 0.5 + curve.width_m < extent[a] * 0.5,
                        "subdivide long or winding curve segments"
                    );
                }
            }
        }
        for f in &plan.frames {
            ensure!(
                f.size_m.iter().all(|&v| v > 0.0) && f.size_m[0].hypot(f.size_m[2]) < half,
                "opening must fit in a local frame"
            );
        }
        self.water.validate()?;
        Ok(())
    }
}
impl Curve {
    pub(crate) fn unwrapped(&self, extent: [f64; 2]) -> Vec<[f64; 2]> {
        let mut p = self.points_m.clone();
        if let Some(last) = p.last_mut() {
            for a in 0..2 {
                last[a] += f64::from(self.winding[a]) * extent[a];
            }
        }
        p
    }
}

pub(crate) use rows::rows;

#[cfg(test)]
mod hydrate_tests;
