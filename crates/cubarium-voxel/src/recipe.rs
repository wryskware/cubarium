//! What a landscape is made of, in metres: the generation recipe and the choice of
//! generator.
//!
//! A [`Recipe`] holds **generation-only** parameters — wavelengths, relief, persistence,
//! lacunarity, octave counts, layer thicknesses — and names one seed stream per pass.
//! Runtime water and ecology settings stay in [`Config`]; nothing in here is read after
//! the world exists.
//!
//! Every length is a length. Feature size is fixed by the recipe, never by `width` or
//! `voxel_m`: doubling the width adds landforms of the same size, halving `voxel_m`
//! resolves the same landforms more finely, and octaves finer than
//! [`Recipe::min_feature_voxels`] voxels are dropped rather than aliased onto the grid.
//!
//! The named streams are why a pass can be retuned on its own. Each one is xored into
//! [`Config::seed`], so moving the ridged noise leaves the broad relief, the rocky mask
//! and the strata exactly where they were.

use serde::{Deserialize, Serialize};

use crate::Config;
use std::f64::consts::TAU;

use crate::noise::{Ladder, fbm, resolved_octaves, ridged, ring_cells, ring_noise, smoothstep};

/// Which generator builds the terrain.
///
/// [`Landform::Ridge`] is the original feature-guided generator — one broad ridge, one
/// receiving basin, a weak correlated wobble — and stays the default, so every fixture
/// and harness that never mentions a landform keeps the world it had.
// A `Recipe` is a couple of hundred bytes beside a unit variant. It lives in `Config`,
// which is cloned once per world and never in a hot loop, so the size is not worth an
// indirection that every generator call would then have to follow.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Landform {
    /// The original generator. Unchanged, down to the byte.
    #[default]
    Ridge,
    /// Staged periodic relief in physical units: broad multi-octave relief, ridged noise
    /// warped into rocky regions, and restrained fine detail, voxelised through the same
    /// layering and camera pass.
    Staged(Recipe),
    /// The designed terrarium: a ring of tree and tower built up from parts
    /// ([`crate::terrarium`]).
    Terrarium(crate::terrarium::Terrarium),
    /// Periodic landform graph and shared erosion/basin/habitat pipeline.
    Planned(crate::terrain_plan::Settings),
}

impl Landform {
    /// The water a landscape states for itself, if it states any.
    pub fn water(&self) -> Option<&Water> {
        match self {
            Landform::Ridge => None,
            Landform::Staged(r) => Some(&r.water),
            Landform::Terrarium(t) => Some(&t.water),
            Landform::Planned(p) => Some(&p.water),
        }
    }
}

/// The shape numbers of the original [`Landform::Ridge`] generator: one broad ridge, one
/// receiving basin, the climb to the back, soil from slope and deposition, a rock body
/// with hard strata and soil pockets (`[world.ridge]`). Lengths are in **voxels** and
/// heights are shares of the world's height, because that generator was authored on the
/// grid, not in metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RidgeShape {
    /// Surface height at the front, as a share of the world's height.
    pub front_fraction: f64,
    /// The ridge's amplitude, as a share of the world's height, and its least, voxels.
    pub ridge_amp_fraction: f64,
    pub ridge_amp_min: f64,
    /// The second harmonic's amplitude, as a share of the world's height.
    pub second_amp_fraction: f64,
    /// How far the back stands above the front, as a share of the world's height.
    pub climb_fraction: f64,
    /// The receiving basin's floor lies this many ridge amplitudes under the front.
    pub basin_depth: f64,
    /// Relief below the basin floor keeps this share of its depth: the basin flattens.
    pub basin_keep: f64,
    /// The weak correlated wobble: how many sine terms, the first harmonic and the step
    /// between harmonics around the ring, the first term's amplitude (voxels) and how
    /// fast it falls off per term, and the range of the terms' frequencies in depth.
    pub wobble_terms: u32,
    pub wobble_first_harmonic: u32,
    pub wobble_harmonic_step: u32,
    pub wobble_amp: f64,
    pub wobble_amp_falloff: f64,
    pub wobble_depth_freq: [f64; 2],
    /// Soil depth, voxels: `soil_slope x (1 - slope / soil_slope_cap) + soil_deposit x
    /// deposition + soil_base`, rounded and capped at `soil_max_rows`.
    pub soil_slope: f64,
    pub soil_slope_cap: f64,
    pub soil_deposit: f64,
    pub soil_base: f64,
    pub soil_max_rows: f64,
    /// The rock body under the soil: thickness and its swing around the ring, voxels.
    pub rock_thick: f64,
    pub rock_thick_swing: f64,
    /// The hard strata: how far they warp around the ring (voxels), the thickness of
    /// one layer (voxels) and how many layers apart the hard ones are.
    pub strata_warp: f64,
    pub strata_thickness: f64,
    pub strata_period: u32,
    /// Soil pockets inside the rock: how many, their centre's height range (voxels from
    /// `pocket_cy_min` up to the share `pocket_height_fraction` of the world's height, at
    /// least `pocket_cy_floor`) and their radii ranges, voxels.
    pub pockets: u32,
    pub pocket_cy_min: f64,
    pub pocket_height_fraction: f64,
    pub pocket_cy_floor: f64,
    pub pocket_rx: [f64; 2],
    pub pocket_ry: [f64; 2],
    pub pocket_rz: [f64; 2],
}

impl Default for RidgeShape {
    fn default() -> RidgeShape {
        RidgeShape {
            front_fraction: 0.30,
            ridge_amp_fraction: 0.17,
            ridge_amp_min: 1.0,
            second_amp_fraction: 0.05,
            climb_fraction: 0.26,
            basin_depth: 0.72,
            basin_keep: 0.12,
            wobble_terms: 4,
            wobble_first_harmonic: 3,
            wobble_harmonic_step: 2,
            wobble_amp: 0.55,
            wobble_amp_falloff: 0.6,
            wobble_depth_freq: [0.05, 0.22],
            soil_slope: 3.2,
            soil_slope_cap: 1.0,
            soil_deposit: 2.5,
            soil_base: 0.3,
            soil_max_rows: 6.0,
            rock_thick: 6.0,
            rock_thick_swing: 3.0,
            strata_warp: 1.6,
            strata_thickness: 2.0,
            strata_period: 4,
            pockets: 3,
            pocket_cy_min: 2.0,
            pocket_height_fraction: 0.5,
            pocket_cy_floor: 3.0,
            pocket_rx: [2.0, 5.0],
            pocket_ry: [1.5, 3.0],
            pocket_rz: [1.5, 4.0],
        }
    }
}

/// One deterministic stream per generation pass. Distinct constants, xored into the
/// world seed: retuning one pass does not reshuffle the others.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Streams {
    /// Broad multi-octave relief.
    pub relief: u64,
    /// Ridged noise in the rocky regions.
    pub ridge: u64,
    /// The domain warp applied to the ridged noise.
    pub warp: u64,
    /// Which stretches of the ring are rocky.
    pub rocky: u64,
    /// The rock hardness field: strata warp and the slow regional variation.
    pub hardness: u64,
    /// The soil pockets.
    pub material: u64,
}

impl Default for Streams {
    fn default() -> Streams {
        Streams {
            relief: 0x_5354_4147_5F52_454C,
            ridge: 0x_5354_4147_5F52_4447,
            warp: 0x_5354_4147_5F57_5250,
            rocky: 0x_5354_4147_5F52_4B59,
            hardness: 0x_5354_4147_5F48_5244,
            material: 0x_5354_4147_5F4D_4154,
        }
    }
}

/// The erosion budget. Geological time is [`Erosion::iterations`], never ticks: it is a
/// work budget for a solver, not a duration anything in the world experiences.
///
/// The model water each iteration rains, routes and discards is a modelling tool. It is
/// never the live world's inventory; slice 3 fills the basins from the water budget.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Erosion {
    /// How many iterations the solver runs. `0` is the identity.
    pub iterations: u32,
    /// Model rain per sample column per iteration.
    pub rain: f64,
    /// Sediment one unit of discharge carries per unit of slope. This and `rain` set the
    /// scale together; only their product means anything.
    pub capacity: f64,
    /// Fraction of the carrying deficit taken off the bed each iteration.
    pub erode: f64,
    /// Fraction of the excess load dropped each iteration.
    pub deposit: f64,
    /// How much slower hardness `1` bedrock yields than loose sediment.
    pub bedrock_resistance: f64,
    /// Deepest one iteration may cut at a column whose bed is **soft** — hardness at or
    /// below `hollows.soft_hardness` — in metres.
    ///
    /// This pair is what makes the landscape layered rather than merely rough. A single
    /// cap would let a channel lower everything it runs over at the same rate, and a
    /// hard band over a soft one would never become a bank. Five to one, and the soft
    /// rock under a cap goes while the cap stays: knickpoints, rocky shoulders, steps
    /// with something to undercut.
    pub max_cut_soft_m: f64,
    /// The same, at a column whose bed is hard. Also the stability limit the single cap
    /// used to be: without it a steep column cuts through the floor in one pass.
    pub max_cut_hard_m: f64,
    /// Tangent of the angle of repose for loose sediment.
    pub repose: f64,
    /// Relaxation sweeps of the repose rule per iteration.
    pub repose_sweeps: u32,
}

impl Default for Erosion {
    fn default() -> Erosion {
        Erosion::DEFAULT
    }
}

impl Erosion {
    /// The budget the `default` and `wide` presets run.
    pub const DEFAULT: Erosion = Erosion {
        iterations: 100,
        rain: 1.0,
        capacity: 0.0025,
        erode: 0.5,
        deposit: 0.4,
        bedrock_resistance: 6.0,
        max_cut_soft_m: 0.25,
        max_cut_hard_m: 0.05,
        repose: 0.8,
        repose_sweeps: 2,
    };

    /// The `small` preset's budget.
    ///
    /// Half the cell size, so less cut per iteration — and less again than that: at the
    /// 0.15 m the cell size alone would ask for, incision left the front rough enough
    /// that the skyline pass had to lower 7.8 % of the ring's columns, over the 5 % the
    /// diorama is allowed. The bound is the bound; the cap came down instead.
    pub const SMALL: Erosion = Erosion {
        max_cut_soft_m: 0.05,
        max_cut_hard_m: 0.01,
        ..Erosion::DEFAULT
    };

    /// No erosion at all: the identity.
    pub const NONE: Erosion = Erosion {
        iterations: 0,
        ..Erosion::DEFAULT
    };
}

/// Local shelf masses and the elevations available to them.
///
/// Broad periodic lobes occupy different horizontal extents. Most end locally; one
/// carries compact pools and rills from the spring down to the lake. This keeps readable
/// floors and drops without imposing equal-depth bands across the ring.
///
/// `count = 0` is the landform without any of it, exactly, so a recipe that says nothing
/// about shelves gets the ring it always had.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tiers {
    /// How many shelf elevations are available. `0` is the original relief.
    pub count: u32,
    /// Height of one riser, metres. Worth making a whole [`Recipe::strata_m`]: then the
    /// benches and the terraces agree about where the rock changes, and a riser is one
    /// stratum's face rather than a cut across two.
    pub rise_m: f64,
    /// Typical spacing and edge wavelength of shelf masses, metres around the ring.
    pub edge_wavelength_m: f64,
    /// How far that edge wanders, in metres of depth. A straight edge across the strip
    /// reads as a wall; this is what makes it a shoreline.
    pub edge_warp_m: f64,
    /// How much of the recipe's relief survives on shelf floors, `0..=1`.
    pub flat: f64,
    /// Radius of an elevated shelf pool around the ring, metres.
    pub pool_radius_m: f64,
    /// Radius of the **lake** on the lowest ground, metres. The lake is the largest water on the
    /// ring and the one the camera reads in section, so it is not a pool: it runs to the
    /// front cut and it is this much wider than the pools that feed it.
    pub lake_radius_m: f64,
    /// How deep a pool's bowl is cut below its own rim, metres.
    pub pool_depth_m: f64,
    /// Width of the spillway notch in a pool's front rim, metres.
    pub notch_width_m: f64,
    /// How far back from a shelf's front edge the bowl starts, metres: the lip the
    /// notch is cut into.
    pub front_setback_m: f64,
    /// How far out from the lake its **wet shore** reaches, metres. Tier-0 ground this
    /// close to the lake is cut down to a soil bank that rises from just above the
    /// waterline ([`Tiers::shore_slope`]), so the water table under the lake has ground
    /// near enough to it to wet. Zero, the default, is no shore: the lake cut into the
    /// ground as it stands. Package SW, for `small`.
    pub shore_m: f64,
    /// The shore's rise, metres per metre out from the water.
    pub shore_slope: f64,
    /// Width of the shore's **dry lip**, metres: next to the water its soil starts at the
    /// waterline instead of under it, wide enough that a root box on the lake's bed
    /// reaches no soil, so the wettest ground a founder is offered is the bank and not
    /// the shallows a shower floods.
    pub shore_lip_m: f64,
    /// A shelf mass's spacing around the ring, as a share of `edge_wavelength_m`: the
    /// ring holds `circumference / (edge_wavelength_m x this)` masses (at least two).
    pub mass_spacing_share: f64,
    /// How far a mass is jittered from its even spacing, as a share of the spacing, either
    /// way.
    pub mass_jitter: f64,
    /// How much narrower each higher elevation of a mass is: a fraction of the radius
    /// lost per elevation.
    pub mass_taper: f64,
    /// A mass's half-width at its lowest elevation, as a share of `edge_wavelength_m`.
    pub mass_radius_share: f64,
    /// The least a mass's half-width may be, in `pool_radius_m`: wide enough to hold a
    /// pool and its bank.
    pub mass_min_pool_radii: f64,
    /// A shelf's front edge, as shares of the ring's depth: `front_base + front_step x k`
    /// at elevation `k`, pushed back by `front_bow` of the depth at the mass's ends.
    pub front_base: f64,
    pub front_step: f64,
    pub front_bow: f64,
    /// A shelf's back edge, as shares of the depth: `back_base + back_step x k`, pulled in
    /// by `back_edge_share` of the edge noise and by `back_bow` of the depth at the mass's
    /// ends. (The route mass reaches the back wall.)
    pub back_base: f64,
    pub back_step: f64,
    pub back_edge_share: f64,
    pub back_bow: f64,
    /// How deep the bowl of an upper pool is cut, in voxels of water over its rock bed.
    pub pool_bowl_rows: u32,
    /// How much a pool's bowl tapers away from its notch: the depth of the bowl's far
    /// corners, as a share of its length.
    pub pool_taper: f64,
    /// The lake's beach, in rings of voxels: each ring in from the edge sits one voxel
    /// deeper, up to this many.
    pub lake_beach_rows: u32,
    /// The steepest step a ramp through a riser may have, metres: the bound a body can
    /// walk, which sets how many rows of depth the rise is spread over.
    pub ramp_step_m: f64,
    /// Rows of soil under the waterline the wet shore lays, in voxels.
    pub shore_soil_rows: u32,
}

impl Default for Tiers {
    fn default() -> Tiers {
        Tiers::NONE
    }
}

impl Tiers {
    /// No terracing: the landform before terraces existed.
    pub const NONE: Tiers = Tiers {
        count: 0,
        rise_m: 2.0,
        edge_wavelength_m: 16.0,
        edge_warp_m: 0.6,
        flat: 0.4,
        pool_radius_m: 1.0,
        lake_radius_m: 3.6,
        pool_depth_m: 0.75,
        notch_width_m: 0.5,
        front_setback_m: 0.25,
        shore_m: 0.0,
        shore_slope: 0.25,
        shore_lip_m: 0.0,
        mass_spacing_share: 0.9,
        mass_jitter: 0.18,
        mass_taper: 0.11,
        mass_radius_share: 0.34,
        mass_min_pool_radii: 2.2,
        front_base: 0.08,
        front_step: 0.17,
        front_bow: 0.09,
        back_base: 0.57,
        back_step: 0.09,
        back_edge_share: 0.5,
        back_bow: 0.12,
        pool_bowl_rows: 2,
        pool_taper: 0.35,
        lake_beach_rows: 2,
        ramp_step_m: 0.5,
        shore_soil_rows: 4,
    };

    /// `default` and `wide`: four elevations, each one 2 m stratum apart.
    pub const TERRACES: Tiers = Tiers {
        count: 4,
        ..Tiers::NONE
    };

    /// `small`: three levels on a 1.4 m stratum, and everything else at the half scale
    /// its 0.125 m voxel asks for.
    pub const SMALL: Tiers = Tiers {
        count: 3,
        rise_m: 1.4,
        edge_wavelength_m: 7.0,
        edge_warp_m: 0.3,
        pool_radius_m: 0.5,
        lake_radius_m: 2.4,
        pool_depth_m: 0.375,
        notch_width_m: 0.25,
        front_setback_m: 0.125,
        // Package SW: three metres of shore rising a voxel per half metre, so the bank
        // stands one to five voxels over the waterline for its first two metres. At seed
        // 1 the columns an umbrellafrond may establish on at seeding go from 0.4 % to
        // 21.5 % and a velvetpad's from 0.2 % to 5.9 %; the other four judged seeds were
        // already there and stay there (21.3-25.5 % and 4.2-7.1 %).
        shore_m: 3.0,
        shore_slope: 0.25,
        // Three cells: an umbrellafrond's root box on `small` reaches two either side.
        shore_lip_m: 0.375,
        ..Tiers::NONE
    };

    /// Whether local shelf composition is enabled.
    pub fn any(&self) -> bool {
        self.count > 0
    }

    /// The lift of the highest shelf elevation, metres.
    pub fn lift_m(&self) -> f64 {
        if self.count > 0 {
            (self.count - 1) as f64 * self.rise_m
        } else {
            0.0
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        for (name, v) in [
            ("rise_m", self.rise_m),
            ("edge_wavelength_m", self.edge_wavelength_m),
            ("pool_radius_m", self.pool_radius_m),
            ("lake_radius_m", self.lake_radius_m),
            ("pool_depth_m", self.pool_depth_m),
        ] {
            anyhow::ensure!(
                v.is_finite() && v > 0.0,
                "tiers.{name} must be positive and finite, not {v}"
            );
        }
        for (name, v) in [
            ("edge_warp_m", self.edge_warp_m),
            ("flat", self.flat),
            ("notch_width_m", self.notch_width_m),
            ("front_setback_m", self.front_setback_m),
            ("shore_m", self.shore_m),
            ("shore_slope", self.shore_slope),
            ("shore_lip_m", self.shore_lip_m),
        ] {
            anyhow::ensure!(
                v.is_finite() && v >= 0.0,
                "tiers.{name} must be finite and not negative, not {v}"
            );
        }
        Ok(())
    }
}

/// Structural benches: where a hard stratum outcrops in a rocky region, the bedrock
/// surface follows the top of the band instead of the smooth relief.
///
/// Cliffs come from geology, not from the solver. Slice 2c measured what an erosion
/// model can do here — 0.34 m of incision over a whole ring in a hundred iterations, and
/// a surface step the angle of repose caps at less than a voxel — and the answer was
/// nothing. A stratum that outcrops is a ledge because it is harder than what is under
/// it, not because water wore a step into it, and that is a fact about the rock the
/// generator already has.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Benches {
    /// How far the bedrock surface is pulled onto the band top under it, `0..=1`,
    /// weighted by the rocky mask. `0` is the smooth relief slice 1 made; `1` makes the
    /// rocky ground a staircase of band tops, with faces one [`Recipe::strata_m`] tall.
    pub strength: f64,
    /// How much of the rocky mask's own edge is given over to ramping the pull in,
    /// metres. A bench has to end in a ramp, not in a wall dropped across the strip;
    /// this is what keeps the ring walkable where a rocky region stops.
    pub ramp_m: f64,
}

impl Default for Benches {
    fn default() -> Benches {
        Benches::NONE
    }
}

impl Benches {
    /// No benching: the smooth relief.
    pub const NONE: Benches = Benches {
        strength: 0.0,
        ramp_m: 2.0,
    };

    /// `default` and `wide`. Full strength: a stratum that outcrops is a ledge, not a
    /// suggestion of one, and a partial pull leaves a face too shallow for the undercut
    /// pass to find. How *many* benches a ring gets is not this — it is how often the
    /// relief crosses a band inside a rocky region, which is a handful.
    pub const ON: Benches = Benches {
        strength: 1.0,
        ramp_m: 2.0,
    };

    /// `small`. Full strength, like the others: a partial pull on a 1.4 m band leaves a
    /// face too short for a grotto to fit under, and a ledge you cannot get under is
    /// just a slope with a step in it.
    pub const SMALL: Benches = Benches {
        strength: 1.0,
        ramp_m: 0.4,
    };

    pub fn validate(&self) -> anyhow::Result<()> {
        for (name, v) in [("strength", self.strength), ("ramp_m", self.ramp_m)] {
            anyhow::ensure!(
                v.is_finite() && v >= 0.0,
                "benches.{name} must be finite and not negative, not {v}"
            );
        }
        Ok(())
    }
}

/// The rock banding of one column: everything about the hardness field that does not
/// depend on height, so a scan up and down a column evaluates the noise once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strata {
    pub(crate) warp_m: f64,
    pub(crate) region: f64,
    pub(crate) soft: f64,
    pub(crate) span: f64,
    pub(crate) strata_m: f64,
    pub(crate) core_m: f64,
    pub(crate) core_blend_m: f64,
    pub(crate) band_share: f64,
}

impl Strata {
    /// Hardness at a height in this column, `0..=1`.
    pub fn hardness(&self, y_m: f64) -> f64 {
        let band = 0.5 - 0.5 * (TAU * (y_m + self.warp_m) / self.strata_m).cos();
        let layered = self.soft
            + self.span * (self.band_share * band + (1.0 - self.band_share) * self.region);
        let core = 1.0 - smoothstep(self.core_m, self.core_m + self.core_blend_m, y_m);
        layered.max(core).clamp(0.0, 1.0)
    }

    /// Top of the highest hard band at or below `y_m`, or `None` where the column has no
    /// hard bands at all — all of it hard, or none of it.
    ///
    /// Solved rather than searched. The banding is one cosine in height and everything
    /// else in the column is constant, so the band edges are an arc-cosine away.
    pub fn hard_band_top_m(&self, y_m: f64, threshold: f64) -> Option<f64> {
        if self.span.is_nan() || self.span <= 0.0 {
            return None;
        }
        // Hard is `band >= t`, with the region's share already taken out.
        let t = ((threshold - self.soft) / self.span - (1.0 - self.band_share) * self.region)
            / self.band_share;
        if !(0.0..1.0).contains(&t) {
            return None;
        }
        let half = (1.0 - 2.0 * t).clamp(-1.0, 1.0).acos() / TAU;
        let top_phase = 1.0 - half;
        let phase = (y_m + self.warp_m) / self.strata_m;
        let k = (phase - top_phase).floor();
        Some(self.strata_m * (k + top_phase) - self.warp_m)
    }
}

/// Carved hollows: undercuts and grottos, galleries with mouths and skylights, and the
/// shelves that fall out of both (`design/caves-and-hollows-plan-2026-09-21.md`).
///
/// Both densities default to zero, so a recipe that says nothing about hollows gets the
/// solid ring it had before they existed. Lengths are lengths, as everywhere here: the
/// same section on a finer grid carves the same grotto out of more voxels.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hollows {
    /// Void a hollow must have above a floor face before anyone can stand under it,
    /// metres. Less than this is drainage, not habitat, and is not listed as a hollow.
    pub clearance_m: f64,
    /// How hard the rock under a cap has to be *not* to be, for the water to have taken
    /// it: at or below this hardness a band is soft enough to notch out or to hold a
    /// gallery.
    pub soft_hardness: f64,

    /// How steep the ground has to fall toward a neighbour for a column to count as a
    /// bank, in metres of drop per metre along.
    pub bank_slope: f64,
    /// Thickness of the hard cap over an undercut, metres.
    pub cap_thickness_m: f64,
    /// How far below a hard bank a neighbour has to be cut for
    /// [`crate::Heightfield::hard_cap`] to flag it. The second source of undercut sites,
    /// beside the hardness geometry.
    pub cap_drop_m: f64,
    /// How far back into the bank the soft band is notched, metres.
    pub undercut_depth_m: f64,
    /// Share of eligible banks that are notched, `0..=1`. Zero carves none.
    ///
    /// High, because the geology is now what limits this: a bank has to carry a hard cap
    /// over a soft band thick enough for a body, with rock cut below the notch floor
    /// beside it, and a ring offers a dozen or so places like that. The patch field
    /// below is there to keep a long bank from becoming one continuous slot, not to be
    /// the thing that decides how many grottos there are.
    pub undercut_density: f64,
    /// Size of the patches the undercuts come in, metres. Without it every eligible
    /// column of a long bank is notched and the result is a slot, not a few grottos.
    pub grotto_wavelength_m: f64,
    /// How strongly hollows are pulled toward the front cut, `0..=1`.
    ///
    /// Zero on a composed shelf ring: the camera check
    /// ([`crate::hollows::fill_invisible`]) rejects unreadable rooms directly.
    pub front_bias: f64,

    /// Share of the soft rock at depth that opens into galleries, `0..=1`. Zero carves
    /// none.
    pub gallery_density: f64,
    /// Size of the galleries, metres.
    pub gallery_wavelength_m: f64,
    /// How far the gallery noise is stretched vertically, `0..1`. Galleries follow the
    /// soft strata, which are a couple of metres thick and tens of metres long; a field
    /// that varies as fast up as along carves bubbles, not passages, and a bubble two
    /// voxels tall is drainage.
    pub gallery_flatten: f64,
    /// How far under the surface a gallery has to start, metres, so it is a passage in
    /// the rock and not a hole in the ground.
    pub gallery_min_depth_m: f64,
    /// How far a mouth may be cut through rock to open a gallery, metres.
    pub mouth_reach_m: f64,
    /// How close a gallery's ceiling has to come to the surface for a skylight instead,
    /// metres. A gallery that gets neither is filled.
    pub skylight_m: f64,

    /// A chamber's half-width, as a share of `grotto_wavelength_m`.
    pub chamber_radius_share: f64,
    /// A chamber's depth into the bank, in `undercut_depth_m`.
    pub chamber_depth_factor: f64,
    /// A chamber's room height, in `clearance_m`.
    pub chamber_room_factor: f64,
    /// The ring length each chamber is asked for, metres: a few legible rooms, not every
    /// mass perforated.
    pub chamber_spacing_m: f64,
    /// Most chambers a ring is given.
    pub chamber_max: u32,
    /// How far a chamber's far wall is rounded in: its depth axis is scaled by this before
    /// the ellipse test.
    pub chamber_taper: f64,
    /// The gallery noise's gate is `gallery_gate - gallery_gate_slope x gallery_density`:
    /// a monotone gate, not a measured quantile — more density, lower bar.
    pub gallery_gate: f64,
    pub gallery_gate_slope: f64,
    /// This section's own seed stream.
    pub stream: u64,
}

impl Default for Hollows {
    fn default() -> Hollows {
        Hollows::NONE
    }
}

impl Hollows {
    /// No hollows at all: the solid ring.
    pub const NONE: Hollows = Hollows {
        clearance_m: 0.75,
        soft_hardness: 0.45,
        bank_slope: 1.2,
        cap_thickness_m: 0.4,
        cap_drop_m: 0.75,
        undercut_depth_m: 0.75,
        undercut_density: 0.0,
        grotto_wavelength_m: 6.0,
        front_bias: 0.5,
        gallery_density: 0.0,
        gallery_wavelength_m: 3.0,
        gallery_flatten: 0.3,
        gallery_min_depth_m: 0.6,
        mouth_reach_m: 1.0,
        skylight_m: 1.0,
        chamber_radius_share: 0.30,
        chamber_depth_factor: 2.5,
        chamber_room_factor: 1.8,
        chamber_spacing_m: 18.0,
        chamber_max: 3,
        chamber_taper: 0.72,
        gallery_gate: 0.6,
        gallery_gate_slope: 1.2,
        stream: 0x_5354_4147_5F48_4C57,
    };

    /// A composed shelf ring: geology limits sites rather than a front-bias gate.
    pub const TERRACED: Hollows = Hollows {
        undercut_density: 0.9,
        front_bias: 0.0,
        ..Hollows::GROTTOS
    };

    /// A handful of grottos on the `default` and `wide` rings.
    pub const GROTTOS: Hollows = Hollows {
        undercut_density: 0.70,
        gallery_density: 0.28,
        ..Hollows::NONE
    };

    /// The `small` ring: half the vertical room, so shallower notches and shorter reach.
    /// The clearance is not halved — a body is the size it is, whatever the voxel is.
    pub const SMALL: Hollows = Hollows {
        cap_thickness_m: 0.25,
        cap_drop_m: 0.5,
        undercut_depth_m: 0.5,
        grotto_wavelength_m: 4.0,
        gallery_wavelength_m: 2.0,
        gallery_min_depth_m: 0.4,
        mouth_reach_m: 0.7,
        skylight_m: 0.7,
        ..Hollows::TERRACED
    };

    /// Whether anything is carved at all.
    pub fn any(&self) -> bool {
        self.undercut_density > 0.0 || self.gallery_density > 0.0
    }

    /// Refuse a section no hollow can be carved from.
    pub fn validate(&self) -> anyhow::Result<()> {
        for (name, v) in [
            ("clearance_m", self.clearance_m),
            ("grotto_wavelength_m", self.grotto_wavelength_m),
            ("gallery_wavelength_m", self.gallery_wavelength_m),
        ] {
            anyhow::ensure!(
                v.is_finite() && v > 0.0,
                "hollows.{name} must be positive and finite, not {v}"
            );
        }
        for (name, v) in [
            ("soft_hardness", self.soft_hardness),
            ("bank_slope", self.bank_slope),
            ("cap_thickness_m", self.cap_thickness_m),
            ("cap_drop_m", self.cap_drop_m),
            ("undercut_depth_m", self.undercut_depth_m),
            ("undercut_density", self.undercut_density),
            ("front_bias", self.front_bias),
            ("gallery_density", self.gallery_density),
            ("gallery_flatten", self.gallery_flatten),
            ("gallery_min_depth_m", self.gallery_min_depth_m),
            ("mouth_reach_m", self.mouth_reach_m),
            ("skylight_m", self.skylight_m),
        ] {
            anyhow::ensure!(
                v.is_finite() && v >= 0.0,
                "hollows.{name} must be finite and not negative, not {v}"
            );
        }
        Ok(())
    }
}

/// The water a fresh world starts with, as one inventory and its split.
///
/// **Inventory first** (`design/terrain-generation-plan-2026-09-21.md` §4.1): the world
/// is charged a single total, `inventory_m` metres of water over its footprint, and the
/// four stores — atmosphere, aquifer, pore and pools — are shares of that one number.
/// Nothing is charged independently to a target of its own, so a world cannot quietly
/// start with more water than its inventory says.
///
/// `inventory_m = 0`, the default, is the dry world every fixture and every `Ridge`
/// config had before: [`crate::hydrate::hydrate`] does nothing at all.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Water {
    /// Total water, metres over the world footprint. Zero is a dry world.
    pub inventory_m: f64,
    /// Share of the inventory held aloft for the cycle, `0..=1`.
    pub atmosphere_fraction: f64,
    /// Water table at creation, metres above `y = 0`. Charged out of the inventory, so
    /// a head the inventory cannot pay for is truncated rather than conjured.
    pub aquifer_head_m: f64,

    /// Whether the world runs the **closed** cycle: route B of
    /// `design/handoffs/voxel-water-cycle-2026-09-20.md` — evaporation, transpiration and
    /// the outlet's export go into the lumped atmosphere store and come back as showers,
    /// and nothing leaves. False keeps the open flow-through budget every fixture has.
    pub closed_cycle: bool,
    /// R₀: the rate a shower falls at, metres per second. The weather's modes rain at
    /// multiples of it (`[world.climate] <mode>.rate_r0`).
    pub rain_m_per_s: f64,
    /// Evaporation from open free-water surfaces at the mean temperature and RH 0.6,
    /// metres per second (`crate::weather::evaporation_scale`).
    pub evaporation_m_per_s: f64,

    /// How deep the ring's **lake** — the lowest open-sky basin — stands before it
    /// overflows into the outlet, metres above its floor. The outlet sits at this level on
    /// the lake's rim (not on its floor), so the lake keeps its level and only surplus
    /// leaves; and no hollow is carved with its floor below it, so nothing hidden can act
    /// as a sump. Zero puts the outlet on the floor, the pre-lake behaviour.
    pub lake_depth_m: f64,
    /// Smallest open-water surface the camera must be able to read, square metres, for a
    /// generated world to be accepted. The host draws another seed below it. Zero accepts
    /// any world.
    pub min_lake_m2: f64,
    /// **River re-entry**, cubic metres per second: under the closed budget the water the
    /// outlet sends aloft comes back not only as showers but as a stream emerging at the
    /// spring cell, drawn from the atmosphere store while it stands above
    /// RH `Climate::stream_floor_rh`. The ring is a slice of a wider world; the river that leaves at the bottom
    /// lake re-enters at the top. Zero is showers only, the 2026-09-20 route B cycle.
    /// Wrysk's decision, 2026-09-21.
    pub reentry_m3_per_s: f64,
    /// How many open-sky pools **above the lake** a generated world must hold water in
    /// to be accepted, beside `min_lake_m2`. Zero asks for none.
    pub min_tier_pools: u32,
    /// The stream at the spring is **groundwater**: [`crate::Config::reentry_from_aquifer`].
    pub reentry_from_aquifer: bool,
    /// The lake is joined to the aquifer through its floor:
    /// [`crate::Config::lake_drain_m2_per_s`]. Zero is no drain.
    pub lake_drain_m2_per_s: f64,
    /// Most of the inventory left after the lake that may go into the water table, `0..=1`.
    /// The table has to reach the lake floor for the lake to hold, and on these rings that
    /// is the largest single charge in the budget; this keeps it from taking the pore and
    /// the other pools with it.
    pub lake_table_share: f64,
    /// How far under its founding water table a ring's aquifer-fed stream may draw it,
    /// metres, when the table stands below the lake (WX1b).
    pub ring_stream_floor_m: f64,
    /// How far above the lowest standing water a body can sit and still be *the lake*,
    /// voxels. The lake's bed is stepped, so its sheet breaks into bodies a voxel or two
    /// apart as it settles; they are one water feature to look at. Anything higher is a
    /// tier's pool.
    pub lake_floor_band: u32,
    /// How full a void cell must be to count as **pool** water rather than runoff, as a
    /// fraction of the cell. Every surface a stream has crossed carries a film of a few
    /// thousandths of a cell, and a film is not a pond.
    pub pool_min_fill: f64,
    /// Visible surface cells a pool needs before the host's seed gate counts it (four is
    /// a quarter of a square metre at 0.25 m: under that a pool is a glint).
    pub min_pool_cells: u32,
    /// Shortest **stream**, spring to lake, metres, a generated terrarium is accepted
    /// with; a seed below it is redrawn like a seed with no lake. Zero asks for none.
    /// Read only by the founding's seed gate (scenario maps, 2026-10-04).
    pub min_stream_m: f64,
    /// Fewest **halls** (roofed floors: the dark habitat) a generated terrarium is
    /// accepted with. Zero asks for none.
    pub min_halls: u32,
    /// Fewest **grove sites** (floors the tallest trees fit on) a generated terrarium is
    /// accepted with. Zero asks for none.
    pub min_groves: u32,
}

impl Default for Water {
    fn default() -> Water {
        Water::DRY
    }
}

impl Water {
    /// No water at all: what a `Ridge` world and every fixture has.
    /// No water at all, and no cycle: what a `Ridge` world and every fixture has. The
    /// five runtime values are [`Config::default`]'s own, so applying this recipe's water
    /// to a config changes nothing.
    pub const DRY: Water = Water {
        inventory_m: 0.0,
        atmosphere_fraction: 0.0,
        aquifer_head_m: 0.0,
        closed_cycle: false,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        lake_depth_m: 0.0,
        min_lake_m2: 0.0,
        reentry_m3_per_s: 0.0,
        min_tier_pools: 0,
        reentry_from_aquifer: false,
        lake_drain_m2_per_s: 0.0,
        lake_table_share: 0.85,
        ring_stream_floor_m: 0.25,
        lake_floor_band: 2,
        pool_min_fill: 0.05,
        min_pool_cells: 4,
        min_stream_m: 0.0,
        min_halls: 0,
        min_groves: 0,
    };

    /// The staged presets' inventory: half a metre of water over the footprint, six per
    /// cent of it aloft (nothing at all under the **open** budget, which has no
    /// atmosphere store), and a metre of water table.
    ///
    /// A metre of head costs `aquifer_porosity` metres of the inventory -- 0.35 -- and
    /// bringing every soil voxel to field capacity costs another 0.08 to 0.09 on these
    /// rings (0.04 before soil retention raised field capacity from 0.25 to 0.65), so this leaves roughly 0.09 m for the pools: on `default` that is 16 m³ in
    /// the basins against the 142 m³ it would take to fill every one of them to its spill.
    /// Ponds in the low ground, not a flooded ring.
    /// **When** and **how** it rains is the climate's business (`[world.climate]`,
    /// `crate::weather`), not the landscape's. The recipe keeps R₀, the rate a shower
    /// falls at: 3.5e-5 m/s (126 mm/h), which the modes scale.
    ///
    /// Evaporation is as high as the rule allows — it must stay below the shower rate,
    /// because `evaporate` runs straight after `rain` and would otherwise lift fresh rain
    /// before it infiltrates. It is also the only engine this crate has, and a weak one:
    /// see the study. Transpiration, which only the live world has, is the other.
    pub const DEFAULT: Water = Water {
        inventory_m: 1.5,
        atmosphere_fraction: 0.08,
        aquifer_head_m: 1.0,
        closed_cycle: true,
        rain_m_per_s: 3.5e-5,
        evaporation_m_per_s: 3.0e-5,
        // Three voxels at 0.25 m. The lake holds the rows **below** the datum — the outlet
        // sits in the datum row, on a rim column whose ground tops out just under it — so
        // this is a two-voxel, half-metre pond. Two voxels of ask leaves one voxel of
        // water, which reads as nothing: measured over eight seeds of `default`, one
        // voxel is a median of 0.8 m² visible and two is 9.8 m².
        //
        // It is not free. No hollow floor may sit under the waterline, so a deeper lake is
        // a drier cave system: `default` goes from 7 habitable hollows over eight seeds to
        // 6, `wide` from 18 to 15. Three voxels is where the water becomes readable for
        // the least of that.
        lake_depth_m: 0.75,
        // **The terraces shrank the lake.** Tier 0's trough is a narrower thing than the
        // broad basin the pre-tier rings had: measured at seed 1, `default`'s open water
        // fell from 8.7 m² to 3.3 and `small`'s from 8.5 to 0.8. The bar follows the
        // landscape rather than rejecting every seed of it — about three quarters of what
        // seed 1 reaches, so a weaker seed still has room. Raising it again is a question
        // for the generator (a real basin on tier 0), not for this number.
        min_lake_m2: 6.0,
        reentry_m3_per_s: 1.0e-3,
        min_tier_pools: 1,
        // **Groundwater** (WX1b), as the terrariums: the stream is the aquifer coming up
        // at the spring, and the lake's floor drain returns it, so the river's loop is
        // underground and the sky carries only evaporation and transpiration. Drawn from
        // the sky, the stream took everything over its floor and no ring rained.
        reentry_from_aquifer: true,
        // A hundred times the stream: 1 L/s passes the floor at a centimetre of head
        // between the lake and the table, so the lake holds its level while it runs.
        lake_drain_m2_per_s: 0.1,
        lake_table_share: 0.85,
        ring_stream_floor_m: 0.25,
        lake_floor_band: 2,
        pool_min_fill: 0.05,
        min_pool_cells: 4,
        min_stream_m: 0.0,
        min_halls: 0,
        min_groves: 0,
    };

    /// What a **hand-built fixture** is charged with: the cycle and the rates, at the
    /// inventory the presets carried before the lake. A preset's inventory is now sized
    /// to lift a whole ring's water table up to its lake floor, and pouring that into the
    /// authored scene's 24 m² floods it — nine stands instead of sixteen, measured. The
    /// fixture has its own authored pool and no lake datum, so it needs none of it.
    pub const AUTHORED: Water = Water {
        inventory_m: 0.5,
        // No lake datum, so no floor to drain: its stream (if any) keeps the sky's.
        reentry_from_aquifer: false,
        lake_drain_m2_per_s: 0.0,
        ..Water::DEFAULT
    };

    pub const SMALL: Water = Water {
        // T2's sweep: the stream's thinnest cell must clear the presenter's water
        // threshold, and a 0.125 m voxel holds an eighth of a 0.25 m one, so an eighth of
        // the rate gives the same fill fraction. Ten times the margin, sky within ±5 %.
        reentry_m3_per_s: 1.2e-4,
        // The drain scales with the stream: a hundred times it.
        lake_drain_m2_per_s: 0.012,
        // Three voxels at 0.125 m: a two-voxel, quarter-metre pond. Deeper reads better —
        // four voxels lifts the median from 5.2 to 7.1 m² — but four is where this ring's
        // grottos start dying: 5 habitable hollows over eight seeds becomes 3, and the
        // seeds with none go from 5 to 6. At three voxels the lake costs **no** hollows at
        // all against the same ring with no lake, so the bar comes down instead of the
        // water going up.
        lake_depth_m: 0.375,
        // 3 m² on a 60 m² ring is a pond twenty voxels across at 4 px each: plainly a
        // water feature on the panel, and six of eight seeds clear it at this depth
        // against three of eight at 6 m². (`small`'s five barren seeds are the preset's
        // own — it has them at every depth, lake or no lake.)
        // 0.8 m² at seed 1 on the terraced ring, against 8.5 before the tiers.
        min_lake_m2: 3.0,
        ..Water::DEFAULT
    };

    /// `wide` is 384 m², twice `default`.
    pub const WIDE: Water = Water {
        // Twice the ring, and its tier-0 trough is wider with it: 6.3 m² at seed 1.
        min_lake_m2: 6.0,
        ..Water::DEFAULT
    };

    pub fn validate(&self) -> anyhow::Result<()> {
        for (name, v) in [
            ("water.inventory_m", self.inventory_m),
            ("water.atmosphere_fraction", self.atmosphere_fraction),
            ("water.aquifer_head_m", self.aquifer_head_m),
            ("water.rain_m_per_s", self.rain_m_per_s),
            ("water.evaporation_m_per_s", self.evaporation_m_per_s),
            ("water.lake_depth_m", self.lake_depth_m),
            ("water.min_lake_m2", self.min_lake_m2),
            ("water.reentry_m3_per_s", self.reentry_m3_per_s),
            ("water.lake_drain_m2_per_s", self.lake_drain_m2_per_s),
        ] {
            anyhow::ensure!(
                v.is_finite() && v >= 0.0,
                "{name} must be finite and not negative, not {v}"
            );
        }
        anyhow::ensure!(
            self.atmosphere_fraction <= 1.0,
            "water.atmosphere_fraction is a share of the inventory, not {}",
            self.atmosphere_fraction
        );
        Ok(())
    }

    /// Write this recipe's runtime water settings onto the config the world will run on.
    ///
    /// **The recipe decides the cycle** (slice 3's decision, applied here): a landscape
    /// states its own water inventory and the weather that keeps it moving, and the host
    /// TOML no longer writes rain, evaporation or a water table beside it. [`Water::DRY`]
    /// holds [`Config::default`]'s own five values, so a `Ridge` world is untouched.
    pub fn cycle_into(&self, c: &mut Config) {
        c.closed_water_budget = self.closed_cycle;
        c.rain_m_per_s = self.rain_m_per_s;
        c.evaporation_m_per_s = self.evaporation_m_per_s;
        c.reentry_m3_per_s = self.reentry_m3_per_s;
        c.reentry_from_aquifer = self.reentry_from_aquifer;
        c.lake_drain_m2_per_s = self.lake_drain_m2_per_s;
    }
}

/// A landscape in metres. [`Recipe::default`] is the `default` preset.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Recipe {
    /// Elevation the front edge is built around, metres above `y = 0`.
    pub base_m: f64,
    /// How much higher the back wall stands than the front. The camera looks slightly
    /// down from the front, so this is what keeps the far terrain readable.
    pub back_rise_m: f64,
    /// Relief below this is compressed rather than cut: a receiving basin with a floor,
    /// not a clipped trough.
    pub basin_floor_m: f64,
    /// Depth anisotropy. The habitat is a few metres deep against tens of metres around,
    /// so features are stretched into `z` by this factor; `1.0` is isotropic.
    pub depth_scale: f64,

    /// Wavelength of the coarsest relief octave, metres. This is the landform size, and
    /// how many fit is `circumference / wavelength`.
    pub relief_wavelength_m: f64,
    /// Amplitude of the whole relief ladder, metres.
    pub relief_m: f64,
    /// Octaves the relief ladder asks for; the resolution limit may drop the finest.
    pub relief_octaves: u32,
    /// Amplitude ratio between successive octaves. Below 0.5 the fine detail is
    /// restrained, which is what a 0.25 m voxel can actually show.
    pub persistence: f64,
    /// Frequency ratio between successive octaves.
    pub lacunarity: f64,

    /// Wavelength of the coarsest ridged octave, metres.
    pub ridge_wavelength_m: f64,
    /// Amplitude of the ridged noise where the rocky mask is full, metres.
    pub ridge_relief_m: f64,
    /// Octaves the ridged ladder asks for.
    pub ridge_octaves: u32,

    /// Wavelength of the field that decides which stretches of ring are rocky, metres.
    pub rocky_wavelength_m: f64,
    /// Roughly what share of the ring the ridged noise reaches, `0..=1`.
    pub rocky_fraction: f64,

    /// Wavelength of the domain warp, metres.
    pub warp_wavelength_m: f64,
    /// How far the domain warp displaces the ridged noise, metres. Modest on purpose:
    /// it is there to bend parallel ridges, not to fold the landscape.
    pub warp_m: f64,

    /// The finest octave the generator will keep, in voxels of wavelength. Two voxels is
    /// the Nyquist limit of the grid the terrain is quantised onto.
    pub min_feature_voxels: f64,

    /// Loose weathered sediment the landscape starts mantled in, metres. Erosion moves
    /// it; it is not added to the relief, the bedrock top sits this far below the
    /// surface. With no erosion at all this is the soil everywhere.
    pub mantle_m: f64,
    /// Deepest sediment a column may carry into the voxels, metres.
    pub soil_max_m: f64,

    /// One soft-to-hard cycle of the strata, metres of height.
    pub strata_m: f64,
    /// How far the strata are warped around the ring, metres.
    pub strata_warp_m: f64,
    /// Hardness of the softest and of the hardest rock, `0..=1`.
    pub hardness_soft: f64,
    pub hardness_hard: f64,
    /// Wavelength of the slow regional variation in hardness, metres: the same band is
    /// not equally hard all the way around.
    pub hardness_region_m: f64,
    /// At or above this hardness the rock voxelises as [`crate::Material::Bedrock`], and
    /// a bank standing over a cut counts as a hard cap.
    pub bedrock_hardness: f64,
    /// Everything below this height is the impermeable core, hardness `1`.
    pub core_m: f64,
    /// How thick the core's upper edge blends into the strata, metres.
    pub core_blend_m: f64,
    /// How much of the strata's hardness is the banding (a cosine in height) and how much
    /// the slow regional variation: `hardness_band_share` and the rest.
    pub hardness_band_share: f64,
    /// The width of the rocky mask's soft edge, in the noise's own units (a smoothstep
    /// from `lo` to `lo + this`).
    pub rocky_edge_width: f64,
    /// How the benches' ramp is read against the rocky mask's wavelength: the ramp is
    /// `bench_ramp_factor x ramp_m / rocky_wavelength_m` of the mask's rise.
    pub bench_ramp_factor: f64,
    /// Relief below `basin_floor_m` keeps this share of its depth below the floor: the
    /// receiving basin's bottom flattens to this fraction.
    pub basin_keep: f64,
    /// The back wall is guaranteed to stand at least this share of `back_rise_m` above the
    /// front, column by column.
    pub min_climb_share: f64,

    /// Soil pockets inside the rock.
    pub pockets: u32,

    /// The erosion budget.
    pub erosion: Erosion,
    /// Local shelf elevations and the pools and rills that chain down them.
    pub tiers: Tiers,
    /// Structural benches: the ledges a hard stratum makes where it outcrops.
    pub benches: Benches,
    /// Carved hollows.
    pub hollows: Hollows,
    /// The water the world starts with.
    pub water: Water,

    /// The per-pass seed streams.
    pub streams: Streams,
}

impl Default for Recipe {
    fn default() -> Recipe {
        Recipe::DEFAULT
    }
}

impl Recipe {
    /// The `default` ring: 128 x 48 x 24 at 0.25 m, 32 m around, 12 m of headroom.
    /// Six resolved octaves from 16 m down to 0.5 m; two broad landforms.
    pub const DEFAULT: Recipe = Recipe {
        base_m: 3.0,
        back_rise_m: 3.1,
        basin_floor_m: 1.3,
        depth_scale: 0.5,
        relief_wavelength_m: 16.0,
        relief_m: 2.5,
        relief_octaves: 6,
        persistence: 0.5,
        lacunarity: 2.0,
        ridge_wavelength_m: 8.0,
        ridge_relief_m: 1.4,
        ridge_octaves: 3,
        rocky_wavelength_m: 21.0,
        rocky_fraction: 0.45,
        warp_wavelength_m: 18.0,
        warp_m: 1.6,
        min_feature_voxels: 2.0,
        mantle_m: 0.25,
        soil_max_m: 1.5,
        strata_m: 2.0,
        strata_warp_m: 0.4,
        hardness_soft: 0.25,
        hardness_hard: 0.95,
        hardness_region_m: 18.0,
        bedrock_hardness: 0.7,
        core_m: 2.0,
        core_blend_m: 0.5,
        hardness_band_share: 0.72,
        rocky_edge_width: 0.5,
        bench_ramp_factor: 4.0,
        basin_keep: 0.12,
        min_climb_share: 0.5,
        pockets: 3,
        erosion: Erosion::DEFAULT,
        tiers: Tiers::NONE,
        benches: Benches::ON,
        hollows: Hollows::GROTTOS,
        water: Water::DEFAULT,
        streams: Streams {
            relief: 0x_5354_4147_5F52_454C,
            ridge: 0x_5354_4147_5F52_4447,
            warp: 0x_5354_4147_5F57_5250,
            rocky: 0x_5354_4147_5F52_4B59,
            hardness: 0x_5354_4147_5F48_5244,
            material: 0x_5354_4147_5F4D_4154,
        },
    };

    /// The composed shelf ring `default` and `wide` are built on.
    ///
    /// [`Recipe::DEFAULT`] itself is left alone: it is the landform
    /// the crate had before there were levels, it is what a hand-written recipe gets,
    /// and `tiers.count = 0` has to keep reproducing it exactly. This is that recipe
    /// with local shelf elevations switched on and a raised base for their relief.
    pub const TERRACED: Recipe = Recipe {
        base_m: 4.0,
        back_rise_m: 1.2,
        tiers: Tiers::TERRACES,
        hollows: Hollows::TERRACED,
        ..Recipe::DEFAULT
    };

    /// The `small` ring the Tachyon panel runs: 160 x 48 x 24 at 0.125 m, 20 m around,
    /// 6 m tall and 3 m deep, drawn at 4 px per voxel on a 640 x 360 raster.
    ///
    /// Designed from that picture rather than scaled down from `default`. Two broad
    /// landforms around the ring and three rocky regions across them, so there are
    /// benched, grotto-bearing headlands with soil valleys between. Bands of 1.4 m,
    /// which is what a grotto needs: eleven voxels of face for a two-voxel cap over
    /// seven of soft rock with the shared 0.75 m of clearance under it. The fields
    /// barely vary with depth, so a rocky region is a stripe across the whole strip and
    /// its benches are terraces the camera looks along.
    ///
    /// Measured at seeds 1, 7 and 77: 4 to 11 undercuts, 25 to 26 bench faces, a closed
    /// basin with its spill above its floor on every seed, a fifth to a third of the
    /// columns bare rock, the skyline pass under 4.5 %, and every ring walkable.
    pub const SMALL: Recipe = Recipe {
        // 0.375 m of floor and 5.375 m of ceiling is five metres of room, and the bench
        // pull spends up to one band of it, so the smooth relief lives in the top three
        // and a half and the benches cut down into the rest.
        base_m: 2.6,
        back_rise_m: 1.0,
        basin_floor_m: 0.9,
        // Three metres of habitat against twenty around: the fields barely change with
        // depth, so a rocky region is a stripe across the whole strip and its benches
        // are terraces the camera looks along, not patches that step down behind what
        // is in front of them.
        depth_scale: 0.2,
        relief_wavelength_m: 10.0,
        relief_m: 1.7,
        relief_octaves: 5,
        ridge_wavelength_m: 5.0,
        ridge_relief_m: 0.55,
        // Three rocky regions around twenty metres, with soft ground between them.
        rocky_wavelength_m: 7.0,
        rocky_fraction: 0.65,
        warp_wavelength_m: 11.0,
        warp_m: 0.9,
        mantle_m: 0.26,
        soil_max_m: 0.9,
        // A grotto needs a cap of 2 voxels over 7 of soft rock and a neighbour cut below
        // its floor: nine voxels of face, 1.125 m. A 1.4 m band gives eleven.
        strata_m: 1.4,
        strata_warp_m: 0.25,
        // Four cells of regional variation around twenty metres, not two: on a ring
        // this short a slower field is one value per seed, and a seed whose value sat
        // low had no hard bands anywhere and so no ledges at all.
        hardness_region_m: 5.0,
        // A thin cap over a thick soft band. At 0.125 m a grotto wants two voxels of
        // bedrock over seven of rock, and the default's threshold makes the hard part of
        // a 1.4 m band four voxels thick -- a roof so deep the notch never starts.
        bedrock_hardness: 0.78,
        core_m: 0.8,
        erosion: Erosion::SMALL,
        tiers: Tiers::SMALL,
        benches: Benches::SMALL,
        hollows: Hollows::SMALL,
        water: Water::SMALL,
        ..Recipe::DEFAULT
    };

    /// The `wide` ring: 256 x 48 x 24 at 0.25 m, 64 m around. The same landform sizes as
    /// `default` in a ring twice as long, so it holds twice the geography rather than
    /// the same hill stretched.
    pub const WIDE: Recipe = Recipe {
        relief_m: 2.7,
        rocky_fraction: 0.4,
        water: Water::WIDE,
        ..Recipe::TERRACED
    };

    /// Refuse a recipe no landscape can be built from. [`Config::validate`] calls this
    /// for a staged config; nothing past it divides by a wavelength or a spacing again.
    pub fn validate(&self) -> anyhow::Result<()> {
        for (name, v) in [
            ("relief_wavelength_m", self.relief_wavelength_m),
            ("ridge_wavelength_m", self.ridge_wavelength_m),
            ("rocky_wavelength_m", self.rocky_wavelength_m),
            ("warp_wavelength_m", self.warp_wavelength_m),
            ("strata_m", self.strata_m),
            ("mantle_m", self.mantle_m),
            ("hardness_region_m", self.hardness_region_m),
            ("depth_scale", self.depth_scale),
            ("min_feature_voxels", self.min_feature_voxels),
            ("relief_m", self.relief_m),
            ("persistence", self.persistence),
        ] {
            anyhow::ensure!(
                v.is_finite() && v > 0.0,
                "{name} must be positive and finite, not {v}"
            );
        }
        for (name, v) in [
            ("base_m", self.base_m),
            ("back_rise_m", self.back_rise_m),
            ("basin_floor_m", self.basin_floor_m),
            ("ridge_relief_m", self.ridge_relief_m),
            ("rocky_fraction", self.rocky_fraction),
            ("warp_m", self.warp_m),
            ("soil_max_m", self.soil_max_m),
            ("strata_warp_m", self.strata_warp_m),
            ("core_m", self.core_m),
            ("hardness_soft", self.hardness_soft),
            ("hardness_hard", self.hardness_hard),
            ("bedrock_hardness", self.bedrock_hardness),
            ("erosion.rain", self.erosion.rain),
            ("erosion.capacity", self.erosion.capacity),
            ("erosion.erode", self.erosion.erode),
            ("erosion.deposit", self.erosion.deposit),
            (
                "erosion.bedrock_resistance",
                self.erosion.bedrock_resistance,
            ),
            ("erosion.max_cut_soft_m", self.erosion.max_cut_soft_m),
            ("erosion.max_cut_hard_m", self.erosion.max_cut_hard_m),
            ("erosion.repose", self.erosion.repose),
        ] {
            anyhow::ensure!(
                v.is_finite() && v >= 0.0,
                "{name} must be finite and not negative, not {v}"
            );
        }
        self.tiers.validate()?;
        self.benches.validate()?;
        self.hollows.validate()?;
        self.water.validate()?;
        anyhow::ensure!(
            self.lacunarity.is_finite() && self.lacunarity > 1.0,
            "lacunarity steps the frequency up, so it must exceed 1, not {}",
            self.lacunarity
        );
        Ok(())
    }

    /// The relief ladder.
    pub fn relief_ladder(&self) -> Ladder {
        Ladder {
            wavelength_m: self.relief_wavelength_m,
            octaves: self.relief_octaves,
            persistence: self.persistence,
            lacunarity: self.lacunarity,
        }
    }

    /// The ridged ladder.
    pub fn ridge_ladder(&self) -> Ladder {
        Ladder {
            wavelength_m: self.ridge_wavelength_m,
            octaves: self.ridge_octaves,
            persistence: self.persistence,
            lacunarity: self.lacunarity,
        }
    }

    /// The finest wavelength this voxel size can carry, metres.
    pub fn min_wavelength_m(&self, voxel_m: f64) -> f64 {
        self.min_feature_voxels * voxel_m
    }

    /// Relief octaves that survive the resolution limit at this voxel size. The number
    /// the recipe *asks* for is [`Recipe::relief_octaves`]; this is what it gets.
    pub fn resolved_octaves(&self, voxel_m: f64) -> u32 {
        resolved_octaves(&self.relief_ladder(), self.min_wavelength_m(voxel_m))
    }

    /// Relief above [`Recipe::base_m`] at one point of the ring, metres. Exactly periodic
    /// in `x_m` at `circumference_m`, including the domain warp: two coordinates one lap
    /// apart return the same float, not two nearly-equal ones. Knows nothing about the
    /// voxel grid except the resolution limit.
    pub fn relief_m_at(
        &self,
        x_m: f64,
        z_m: f64,
        circumference_m: f64,
        voxel_m: f64,
        seed: u64,
    ) -> f64 {
        let min_wl = self.min_wavelength_m(voxel_m);
        // Reduce to the ring's canonical representative *before* the warp: a warp offset
        // added to `x` and to `x + circumference` rounds differently at the two
        // magnitudes, and one ulp of difference is a seam. Reduced first, two coordinates
        // one lap apart are the same float and everything after them is identical.
        let x_m = if circumference_m > 0.0 {
            x_m.rem_euclid(circumference_m)
        } else {
            x_m
        };
        let zs = z_m * self.depth_scale;
        let s = self.streams;

        let broad = self.relief_m
            * fbm(
                x_m,
                zs,
                circumference_m,
                &self.relief_ladder(),
                min_wl,
                seed ^ s.relief,
            );

        // The rocky regions: a slow field, thresholded softly so ridges fade in.
        let mask = self.rocky_mask_at(x_m, z_m, circumference_m, seed);
        if mask <= 0.0 {
            return broad;
        }

        // A modest periodic domain warp, so the ridges are not parallel and obviously
        // sinusoidal. Both offsets are periodic fields, so the warped field still is.
        let warp_cells = ring_cells(circumference_m, self.warp_wavelength_m);
        let wx = self.warp_m * ring_noise(x_m, zs, circumference_m, warp_cells, seed ^ s.warp);
        let wz = self.warp_m
            * ring_noise(
                x_m + 137.0,
                zs + 61.0,
                circumference_m,
                warp_cells,
                seed ^ s.warp.rotate_left(17),
            );
        let crest = ridged(
            x_m + wx,
            zs + wz,
            circumference_m,
            &self.ridge_ladder(),
            min_wl,
            seed ^ s.ridge,
        );
        broad + mask * self.ridge_relief_m * crest
    }
}

impl Recipe {
    /// How hard the rock is at one point of the world, `0..=1`.
    ///
    /// A field of `(x, y, z)` in metres, not a per-column formula: the erosion solver
    /// reads it at the bedrock surface, the voxeliser turns it into
    /// [`crate::Material::Bedrock`] or [`crate::Material::Rock`], and slice 2b's
    /// galleries will follow the same layers the picture shows. Periodic in `x`.
    ///
    /// Strata are one soft-to-hard cycle every [`Recipe::strata_m`] of height, warped
    /// around the ring so they are not flat, modulated slowly so the same band is not
    /// equally hard everywhere, and overridden by the impermeable core below
    /// [`Recipe::core_m`].
    pub fn hardness_at(
        &self,
        x_m: f64,
        y_m: f64,
        z_m: f64,
        circumference_m: f64,
        seed: u64,
    ) -> f64 {
        self.strata_at(x_m, z_m, circumference_m, seed)
            .hardness(y_m)
    }

    /// The rock banding of one column, evaluated once for a whole scan up or down it.
    pub fn strata_at(&self, x_m: f64, z_m: f64, circumference_m: f64, seed: u64) -> Strata {
        let x_m = self.on_the_ring(x_m, circumference_m);
        let zs = z_m * self.depth_scale;
        let s = self.streams;
        let warp_m = self.strata_warp_m
            * ring_noise(
                x_m,
                zs,
                circumference_m,
                ring_cells(circumference_m, self.warp_wavelength_m),
                seed ^ s.hardness,
            );
        let region = (0.5
            + 0.5
                * ring_noise(
                    x_m,
                    zs,
                    circumference_m,
                    ring_cells(circumference_m, self.hardness_region_m),
                    seed ^ s.hardness.rotate_left(13),
                ))
        .clamp(0.0, 1.0);
        Strata {
            warp_m,
            region,
            soft: self.hardness_soft,
            span: self.hardness_hard - self.hardness_soft,
            strata_m: self.strata_m.max(1e-9),
            core_m: self.core_m,
            core_blend_m: self.core_blend_m,
            band_share: self.hardness_band_share,
        }
    }

    /// How rocky this point of the ring is, `0..=1`: the field the ridged noise and the
    /// benches are both weighted by.
    pub fn rocky_mask_at(&self, x_m: f64, z_m: f64, circumference_m: f64, seed: u64) -> f64 {
        let x_m = self.on_the_ring(x_m, circumference_m);
        let zs = z_m * self.depth_scale;
        let at = ring_noise(
            x_m,
            zs,
            circumference_m,
            ring_cells(circumference_m, self.rocky_wavelength_m),
            seed ^ self.streams.rocky,
        );
        let lo = 1.0 - 2.0 * self.rocky_fraction.clamp(0.0, 1.0);
        smoothstep(lo, lo + self.rocky_edge_width, at)
    }

    /// Where the bench pull puts the bedrock surface: on the top of the hard band under
    /// it, as far as [`Benches::strength`] and the rocky mask ask for.
    ///
    /// The pull is downward, onto the band top **at or below** the smooth surface, which
    /// is what makes the face point at the camera: the ground falls toward the front, so
    /// the step down onto the next band top falls that way too, and the flat of a bench
    /// is its band's own top. Soft ground, and the mask's own edge, are left alone, so a
    /// bench ramps out instead of ending in a wall.
    pub fn benched_m(
        &self,
        x_m: f64,
        z_m: f64,
        raw_m: f64,
        circumference_m: f64,
        seed: u64,
    ) -> f64 {
        let b = self.benches;
        if b.strength <= 0.0 {
            return raw_m;
        }
        let mask = self.rocky_mask_at(x_m, z_m, circumference_m, seed);
        // `ramp_m` is a length; the mask is a field with a wavelength. A quarter of that
        // wavelength is about the distance its smoothstep takes to rise, so this is the
        // share of the rise given over to the ramp.
        let edge = (self.bench_ramp_factor * b.ramp_m / self.rocky_wavelength_m.max(1e-9)).clamp(0.05, 1.0);
        let pull = b.strength.clamp(0.0, 1.0) * smoothstep(0.0, edge, mask);
        if pull <= 0.0 {
            return raw_m;
        }
        match self
            .strata_at(x_m, z_m, circumference_m, seed)
            .hard_band_top_m(raw_m, self.bedrock_hardness)
        {
            Some(top) => raw_m + (top - raw_m) * pull,
            None => raw_m,
        }
    }

    /// The ring's canonical representative of a metre coordinate.
    fn on_the_ring(&self, x_m: f64, circumference_m: f64) -> f64 {
        if circumference_m > 0.0 {
            x_m.rem_euclid(circumference_m)
        } else {
            x_m
        }
    }
}

/// A shipped landscape: the recipe and the ring it was written for.
///
/// The extents belong to [`Config`], not to the recipe — the same recipe on a wider ring
/// is more geography, which is the point — but a preset that names no ring is not a
/// landscape anyone can look at, so each one carries the one it was tuned on.
#[derive(Clone, Copy, Debug)]
pub struct Preset {
    /// `small`, `default` or `wide`.
    pub name: &'static str,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub voxel_m: f64,
    pub recipe: Recipe,
}

/// Every shipped preset, in size order.
pub const PRESETS: [Preset; 3] = [
    Preset {
        name: "small",
        width: 160,
        height: 72,
        depth: 24,
        voxel_m: 0.125,
        recipe: Recipe::SMALL,
    },
    Preset {
        name: "default",
        width: 128,
        height: 72,
        depth: 24,
        voxel_m: 0.25,
        recipe: Recipe::TERRACED,
    },
    Preset {
        name: "wide",
        width: 256,
        height: 72,
        depth: 24,
        voxel_m: 0.25,
        recipe: Recipe::WIDE,
    },
];

impl Preset {
    /// A shipped preset by name.
    pub fn find(name: &str) -> Option<&'static Preset> {
        PRESETS.iter().find(|p| p.name == name)
    }

    /// The ring this preset was written for, on its own recipe.
    pub fn config(&self) -> Config {
        Config {
            width: self.width,
            height: self.height,
            depth: self.depth,
            voxel_m: self.voxel_m,
            landform: Landform::Staged(self.recipe),
            ..Config::default()
        }
    }

    /// Circumference in metres.
    pub fn circumference_m(&self) -> f64 {
        self.width as f64 * self.voxel_m
    }
}

#[cfg(test)]
mod tests {

    /// A lake cannot be a negative depth, and a world cannot be asked for a negative
    /// area of visible water.
    #[test]
    fn the_lake_fields_must_be_real_lengths() {
        let with = |depth, area| Water {
            lake_depth_m: depth,
            min_lake_m2: area,
            ..Water::DEFAULT
        };
        with(0.5, 6.0).validate().expect("the shipped numbers");
        with(0.0, 0.0)
            .validate()
            .expect("no lake asked for is valid");
        assert!(with(-0.5, 6.0).validate().is_err(), "a negative lake depth");
        assert!(with(0.5, -1.0).validate().is_err(), "a negative lake area");
        assert!(
            with(f64::NAN, 6.0).validate().is_err(),
            "a depth that is not a number"
        );
    }

    /// The recipe decides the weather, so every number it holds has to arrive on the
    /// config the world runs on.
    #[test]
    fn a_recipes_water_writes_the_whole_cycle_onto_the_config() {
        let w = Water {
            closed_cycle: true,
            rain_m_per_s: 3e-5,
            evaporation_m_per_s: 1e-5,
            ..Water::DRY
        };
        let mut c = Config::default();
        w.cycle_into(&mut c);
        assert!(c.closed_water_budget);
        assert_eq!(c.rain_m_per_s, 3e-5);
        assert_eq!(c.evaporation_m_per_s, 1e-5);

        // And the dry recipe leaves a config exactly as it found it.
        let mut untouched = Config::default();
        Water::DRY.cycle_into(&mut untouched);
        assert_eq!(untouched, Config::default());
    }
    use super::*;

    /// The vertical budget: nothing a preset can build reaches the clamps, or the
    /// landscape would be a plateau and the metre-for-metre invariance would be a lie.
    #[test]
    fn every_preset_fits_between_the_floor_and_the_sky() {
        for p in PRESETS {
            let r = p.recipe;
            let head_m = (p.height as f64 - 5.0) * p.voxel_m;
            let floor_m = 3.0 * p.voxel_m;
            // Inside a terrace only `flat` of the relief survives, and the staircase
            // adds its whole lift on top.
            let swing = if r.tiers.any() {
                r.tiers.flat * (r.relief_m + r.ridge_relief_m)
            } else {
                r.relief_m + r.ridge_relief_m
            };
            let high = r.base_m + swing + r.back_rise_m + r.tiers.lift_m();
            let deep = r.base_m - swing;
            let low = r.basin_floor_m - (r.basin_floor_m - deep).max(0.0) * 0.12;
            assert!(
                high < head_m,
                "{}: {high:.2} m reaches the {head_m:.2} m ceiling",
                p.name
            );
            assert!(
                low > floor_m,
                "{}: {low:.2} m reaches the {floor_m:.2} m floor",
                p.name
            );
        }
    }

    /// A recipe whose rocky mask is everywhere or nowhere, so a bench test can choose
    /// which side of it to stand on.
    fn benched_recipe(rocky: bool, strength: f64) -> Recipe {
        Recipe {
            rocky_fraction: if rocky { 1.0 } else { 0.0 },
            benches: Benches {
                strength,
                ramp_m: 0.01,
            },
            ..Recipe::DEFAULT
        }
    }

    /// A ramp of relief across one band thickness comes out of the bench pull as two
    /// flats on two band tops with one face between them; the same ramp in soft ground
    /// comes out as it went in.
    #[test]
    fn a_ramp_across_a_band_becomes_two_benches_and_a_face() {
        let (circ, seed) = (32.0, 5u64);
        let rocky = benched_recipe(true, 1.0);
        let strata = rocky.strata_at(4.0, 1.5, circ, seed);
        // Stand on a band top and walk down one whole band thickness.
        let top = strata
            .hard_band_top_m(6.0, rocky.bedrock_hardness)
            .expect("this column has hard bands");
        // Half open at the bottom: the sample exactly one band down stands on the next
        // band top, and that is a third flat, not a second face.
        let samples: Vec<f64> = (0..40)
            .map(|i| top - rocky.strata_m * i as f64 / 40.0)
            .collect();

        let benched: Vec<f64> = samples
            .iter()
            .map(|&raw| rocky.benched_m(4.0, 1.5, raw, circ, seed))
            .collect();
        let mut flats: Vec<f64> = benched.clone();
        flats.sort_by(f64::total_cmp);
        flats.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        assert_eq!(flats.len(), 2, "two band tops, not {flats:?}");
        let face = flats[1] - flats[0];
        assert!(
            face >= rocky.strata_m * 0.98,
            "the face is {face:.3} m, less than the {:.3} m band it should be",
            rocky.strata_m
        );
        assert!(
            benched
                .iter()
                .all(|b| flats.iter().any(|f| (f - b).abs() < 1e-9)),
            "the bench is flat between its faces"
        );

        let soft = benched_recipe(false, 1.0);
        for &raw in &samples {
            let out = soft.benched_m(4.0, 1.5, raw, circ, seed);
            assert!(
                (out - raw).abs() < 1e-12,
                "soft ground was benched: {raw:.3} -> {out:.3}"
            );
        }
    }

    /// A bench ends in a ramp, not in a wall.
    ///
    /// Out at the edge of a rocky region the pull has already faded to less than a
    /// voxel, so the benched ground meets the smooth ground there without a step — while
    /// inside the region the same recipe is stepping by whole bands. A hard switch at
    /// the mask's threshold would pass the second of those and fail the first.
    #[test]
    fn a_bench_ramps_out_where_the_rocky_mask_does() {
        let p = Preset::find("default").unwrap();
        let (r, circ, vm) = (p.recipe, p.circumference_m(), p.voxel_m);
        let edge = (4.0 * r.benches.ramp_m / r.rocky_wavelength_m).clamp(0.05, 1.0);
        let mut biggest_inside = 0.0f64;
        for seed in [1u64, 7, 77] {
            for z in [0usize, 11, 23] {
                let z_m = (z as f64 + 0.5) * vm;
                for x in 0..p.width as usize {
                    let x_m = (x as f64 + 0.5) * vm;
                    // A raw surface that does not itself step, so what is measured is
                    // the pull and nothing else.
                    let raw = 5.0 + 0.4 * (x as f64 * 0.11).sin();
                    let pull = (r.benched_m(x_m, z_m, raw, circ, seed) - raw).abs();
                    let mask = r.rocky_mask_at(x_m, z_m, circ, seed);
                    if mask <= edge * 0.2 {
                        assert!(
                            pull <= vm,
                            "seed {seed} z {z} x {x}: {pull:.3} m of bench at the mask's \
                             edge, more than one {vm:.3} m voxel"
                        );
                    }
                    if mask >= 0.9 {
                        biggest_inside = biggest_inside.max(pull);
                    }
                }
            }
        }
        assert!(
            biggest_inside >= r.strata_m * 0.5,
            "nothing is being benched anywhere: the biggest pull inside a rocky region \
             is {biggest_inside:.3} m"
        );
    }

    /// A staged config survives a snapshot round trip: its landform through postcard, which
    /// is not self-describing, so the enum has to be externally tagged, not internally tagged;
    /// and the whole config through the save's named-field document, which is how a save
    /// carries it (WRAP-CORE: a config skips its default `topology`, which only a
    /// self-describing format can read back).
    #[test]
    fn a_staged_config_round_trips_through_postcard() {
        for p in PRESETS {
            let c = p.config();
            let bytes = postcard::to_stdvec(&c.landform).unwrap();
            let back: Landform = postcard::from_bytes(&bytes).unwrap();
            assert_eq!(c.landform, back, "{}", p.name);
            let doc = crate::savedoc::to_doc(&c);
            let (back, ignored) =
                crate::savedoc::from_doc_skipping(&doc, &Config::default(), crate::config::SKIPPED_FIELDS).unwrap();
            assert!(ignored.is_empty(), "{}: {ignored:?}", p.name);
            assert_eq!(c, back, "{}", p.name);
        }
    }
}
