//! Stacked rock masses round a big lake (TERRAIN-STACK, Look 1 of
//! `design/7_Research/terrain-creative-opus-2026-10-23.md`; round 3 follows Astra's "drowned
//! terrace country", `design/7_Research/terrain-creative-astra-2026-10-23.md` §4.1): a
//! Compose → Stack → Weather → Water → Carve pipeline beside [`crate::terrain_plan`].
//!
//! - **Compose** ([`compose`]): per composition cell, in metres: one irregular lake, the
//!   **arms** of a branched lowland leaving it, and broad, overlapping **uplands** round it,
//!   each only a crest height over a soft footprint (low shoulders under the crest floor,
//!   shoulders, a few high accents) and a sheerness (round 4: some uplands stand soft and
//!   rounded, others sheer and blocky); a spire on the tallest. Round 5: one or two
//!   **landmarks** per cell, the uplands with the most room to climb (never a low shoulder,
//!   the arch's gate or the upland round 4's tarn stood on), whose core rises to a summit of
//!   20-24 m over the land round 4 laid; their rims, and every other upland, are unchanged.
//! - **Stack** ([`stack`]): the dry land as one profile rising from the lowland over a
//!   drifting reach to the uplands' crest field, cut into terraces by the terrarium's own law
//!   ([`crate::terrarium::terrace`]: storey height, level offset, tread climb and riser share
//!   drifting over the plane), every field read through a metre-scale warp of the plan. No
//!   voxel-scale detail is designed: the ways up are the risers where the law makes them
//!   steep slopes, and the talus the weathering leaves.
//! - **Weather** ([`erode`]): the shared hydraulic erosion over the ground, hard caprock on
//!   every tread, the layer table's soft beds below: talus aprons, gullies, worn lips.
//! - **Water**: the table by **area share**; a **tarn** dug into a high tread at the edge of
//!   the sheerest face over the lake, its spillway cut through the rim to the lip, and the
//!   channel the fall follows down the treads into the lake; the arch, found on the worn
//!   field, anchored across its whole width.
//! - **Carve** ([`carve`]): voxels only for what the stack cannot hold: soft-bed undercuts
//!   on cliffs, halls in tall risers. Then the shared tidy, unsupported removal and soil. An
//!   arch the finished voxels do not hold whole is moved, then dropped.
//!
//! Water: the lowland's table is today's single-table hydrology (every hollow under it is
//! the table showing, joined to the aquifer through its floor). The tarn is a **raised lake**
//! ([`crate::raised`]) the install declares: sealed, founded full out of the inventory, with
//! its own feed drawn from the aquifer above the stream's floor, which this map lowers by
//! `aquifer_draw_m` under the table so the springs have water to draw; what tops the tarn
//! falls to the lake and returns to the aquifer through the lake's floor.
//! Torus-periodic in both axes. The look is Wrysk's; defaults are a proposal.

pub mod carve;
pub mod compose;
pub mod erode;
pub mod stack;
#[cfg(test)]
mod indep_tests;
#[cfg(test)]
mod tests;

use crate::Config;
use crate::terrain_plan::{BasinIntent, MacroPlan, Streams};
use serde::{Deserialize, Serialize};

/// Every number of the stacked-masses map type. Lengths and heights in metres, angles in
/// radians; `[lo, hi]` pairs are seeded ranges or a drifting field's span.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StackRecipe {
    /// Composition cell, m: one lake with its uplands per cell; a larger world holds more
    /// cells of the same physical size.
    pub cell_m: f64,
    /// Nominal water table, m above the floor: the lowland and the terraces' foot are built
    /// round it before the area share sets the real one.
    pub table_m: f64,
    /// Share of the world's area the table floods, 0..1.
    pub water_share: f64,
    /// How far the area-share table may fall below / rise above `table_m`, m.
    pub table_range_m: [f64; 2],
    /// Octaves of every outline's warp (each half the amplitude at half the wavelength).
    pub warp_octaves: u32,
    /// Lake footprint radius range, m.
    pub lake_radius_m: [f64; 2],
    /// Lake footprint aspect range (minor/major axis).
    pub lake_aspect: [f64; 2],
    /// Lobe amplitude of the lake outline, fraction of its radius.
    pub lake_lobes: f64,
    /// Warp amplitude of the lake outline's first octave, m.
    pub lake_warp_m: f64,
    /// Warp wavelength of the lake outline's first octave, m.
    pub lake_warp_wavelength_m: f64,
    /// How far the lake centre may sit from its cell centre, m.
    pub lake_jitter_m: f64,
    /// Bed depth under the nominal table at the shore, m.
    pub lake_shelf_m: f64,
    /// Further bed depth reached in the middle, m.
    pub lake_depth_m: f64,
    /// Distance inside the shore over which the bed deepens, m.
    pub lake_deep_reach_m: f64,
    /// Arms of the branched lowland per cell: valleys leaving the lake between uplands.
    pub arms: u32,
    /// How far an arm runs past its lake's radius, range, m.
    pub arm_length_m: [f64; 2],
    /// Arm width at the lake, range, m.
    pub arm_width_m: [f64; 2],
    /// Arm width at its head, share of its width at the lake.
    pub arm_taper: f64,
    /// Most an arm's axis bends over its length, radians either way.
    pub arm_bend_rad: f64,
    /// Warp amplitude of an arm's banks (first octave), m.
    pub arm_warp_m: f64,
    /// Warp wavelength of an arm's banks (first octave), m.
    pub arm_warp_wavelength_m: f64,
    /// Rise of the lowland away from the lake (the arms climb by it), m.
    pub basin_rise_m: f64,
    /// Distance from the lake over which the lowland rises, m.
    pub basin_reach_m: f64,
    /// Rise of the beach where the land leaves the lowland, m.
    pub beach_rise_m: f64,
    /// Distance over which the beach rises, m.
    pub beach_reach_m: f64,
    /// Gentle relief of the lowland away from the lake, ± m.
    pub lowland_relief_m: f64,
    /// Wavelength of that relief, m.
    pub lowland_relief_wavelength_m: f64,
    /// Uplands per cell, round the lake.
    pub uplands: u32,
    /// Distance of an upland's centre past its lake's radius, range, m.
    pub upland_distance_m: [f64; 2],
    /// Seeded spread of an upland's bearing round the lake, radians.
    pub upland_angle_jitter_rad: f64,
    /// Upland footprint radius range, m.
    pub upland_radius_m: [f64; 2],
    /// Upland footprint aspect range.
    pub upland_aspect: [f64; 2],
    /// Lobe amplitude of an upland footprint, fraction of its radius.
    pub upland_lobes: f64,
    /// Warp amplitude of an upland footprint (first octave), m.
    pub upland_warp_m: f64,
    /// Warp wavelength of an upland footprint (first octave), m.
    pub upland_warp_wavelength_m: f64,
    /// Half-width of an upland footprint's soft edge, m: its crest blends into the crest
    /// floor over twice this.
    pub upland_soft_m: f64,
    /// High accents per cell, drawn among the uplands (never both of the arch's gate).
    pub accents: u32,
    /// Crest of a high accent, range, m above the floor.
    pub accent_crest_m: [f64; 2],
    /// Crest of the other uplands (the shoulders), range, m.
    pub shoulder_crest_m: [f64; 2],
    /// Low shoulders per cell, drawn among the uplands that are neither accents nor the
    /// arch's gate (as many as there are, up to this).
    pub low_shoulders: u32,
    /// Crest of a low shoulder, range, m: under `crest_floor_m` it lowers the crest over its
    /// footprint where no taller upland stands.
    pub low_crest_m: [f64; 2],
    /// Landmark uplands per cell, a seeded range (round 5): this many of the uplands that are
    /// neither low shoulders nor the arch's gate (accents first) stand to `landmark_crest_m`,
    /// drawn per cell and per upland by hash off the layout stream, so every other upland is
    /// as round 4 drew it. A landmark keeps its own sheerness. On by default, so the default
    /// recipe needs a world taller than `landmark_max_m` (the 512² preset is 32 m tall).
    pub landmarks: [u32; 2],
    /// Summit of a landmark, range, m: its core rises until its land meets this cap.
    pub landmark_crest_m: [f64; 2],
    /// Highest a landmark's summit may be drawn, m (it bounds `landmark_crest_m`, and the
    /// world must stand taller). Each landmark caps its core's land at its own summit, the
    /// cap rising from `max_top_m` by its core weight, so land away from every landmark
    /// keeps `max_top_m`.
    pub landmark_max_m: f64,
    /// Depth inside a landmark's outline, m, from where its rise begins to where it is full:
    /// the rim keeps the land round 4 laid (its treads, the tarn's sites), the core stands up.
    pub landmark_core_m: [f64; 2],
    /// The least room a landmark's rise is aimed with, 0..1: its rise is what lifts a
    /// summit's worth of its ground over the summit at the room the profile leaves it (the
    /// share of the climb its core reaches), but never aimed as if under this, which bounds
    /// how steep it stands; a landmark with less room falls short of its summit.
    pub landmark_aim_floor: f64,
    /// The crest between and beyond the uplands, m: the dry land rises at least this far.
    pub crest_floor_m: f64,
    /// Relief of the crest, ± m.
    pub crest_relief_m: f64,
    /// Wavelength of that relief, m.
    pub crest_relief_wavelength_m: f64,
    /// The span the uplands' sheerness is spread over, 0..1: of each cell's masses over the
    /// crest floor the softest takes the first, the sheerest the second, the rest between; a
    /// low shoulder draws its own within it (0 is the soft, rounded country).
    pub sheer_spread: [f64; 2],
    /// Weight of open land (outside every upland footprint) in the blend of sheerness, which
    /// leans it to the soft: against an upland's full footprint weight of 1.
    pub sheer_open_weight: f64,
    /// Storey height on fully sheer land, a multiple of the drifting storey: taller faces.
    pub sheer_storey_scale: f64,
    /// Riser share on fully sheer land, a multiple of the drifting share: steeper risers.
    pub sheer_riser_scale: f64,
    /// Profile reach on fully sheer land, a multiple of the drifting reach: a shorter climb,
    /// the storeys stacked into one sheer face.
    pub sheer_reach_scale: f64,
    /// Caprock depth on fully sheer land, m (`erosion_cap_m` on the soft).
    pub sheer_cap_m: f64,
    /// Hardness of the plain rock on fully sheer land, 0..1 (`erosion_rock_hardness` on the soft).
    pub sheer_rock_hardness: f64,
    /// The span of the profile's reach, m: how far from the lowland the land climbs to its
    /// crest (short is a sheer multi-storey face, long a broad stair of shelves).
    pub reach_m: [f64; 2],
    /// Wavelength of the reach's drift, m.
    pub reach_wavelength_m: f64,
    /// The span of the profile's lead, m: how far out from the lowland's edge the climb
    /// starts (negative stands a face out of the water).
    pub lead_m: [f64; 2],
    /// Wavelength of the lead's drift, m.
    pub lead_wavelength_m: f64,
    /// The profile's shape from foot to crest: 1 is straight, more keeps the low terraces
    /// deep and crowds the high ones.
    pub profile: f64,
    /// The terraces' foot over the nominal table, m.
    pub mass_foot_m: f64,
    /// Storey height, from one terrace to the next: the span it drifts over, m.
    pub storey_m: [f64; 2],
    /// How long a stretch of one storey height is, m.
    pub storey_wavelength_m: f64,
    /// How far the levels drift up and down, in mean storeys either way. Past half a storey
    /// a terrace followed round a mass meets the next one up.
    pub drift: f64,
    /// How long one rise or fall of the drift is, m.
    pub drift_wavelength_m: f64,
    /// How much of a storey a tread climbs across its depth (0 is flat): its span.
    pub tread: [f64; 2],
    /// How much of a storey a riser takes (small is a cliff, large a steep slope): its span.
    pub riser: [f64; 2],
    /// Over one pushes the riser share toward its ends: mostly cliffs, some slopes.
    pub riser_contrast: f64,
    /// How long a stretch of one tread and riser character is, m.
    pub texture_wavelength_m: f64,
    /// Gentle roll on the treads, ± m.
    pub roll_m: f64,
    /// Wavelength of the roll, m.
    pub roll_wavelength_m: f64,
    /// How far the plan's warp moves every field (the risers' and shores' lines), first
    /// octave, m: breaks at the metre scale.
    pub plan_warp_m: f64,
    /// Wavelength of the plan's warp (first octave), m.
    pub plan_warp_wavelength_m: f64,
    /// Octaves of the plan's warp.
    pub plan_warp_octaves: u32,
    /// Least area a terrace level may cover in one patch, m²: a smaller patch (a lone stump or
    /// cone where the profile only just reaches a level) is held on the level below.
    pub min_tread_m2: f64,
    /// Highest the terraced land may stand, m above the floor.
    pub max_top_m: f64,
    /// Spires per cell, on the tallest uplands.
    pub spires: u32,
    /// Spire base radius range, m.
    pub spire_radius_m: [f64; 2],
    /// Spire rise above its upland's crest, range, m.
    pub spire_rise_m: [f64; 2],
    /// Highest a spire may stand, m above the floor.
    pub spire_max_m: f64,
    /// Arch deck thickness at the crown, m.
    pub arch_deck_m: f64,
    /// Arch deck width across the passage under it, m.
    pub arch_width_m: f64,
    /// How far each half-metre block of a deck's side stands in or out, ± m.
    pub arch_edge_rough_m: f64,
    /// Span between abutments, range, m.
    pub arch_span_m: [f64; 2],
    /// Least clear height under the crown, m.
    pub arch_window_m: f64,
    /// How far past the centre line's abutment a lateral line of the deck extends to meet
    /// rock at the deck's level, m; a line that meets none ends on a pier.
    pub arch_skew_m: f64,
    /// Length of a pier where a line meets no face within `arch_skew_m`, m: it stands on the
    /// ground past the centre line's abutment.
    pub arch_pier_m: f64,
    /// Most rock an arch's opening may cut from under its deck, m³.
    pub arch_cut_m3: f64,
    /// Placements kept per cell, best first: an arch the finished voxels do not hold whole
    /// moves to the next before it is dropped.
    pub arch_tries: u32,
    /// Vault exponent of the soffit (2 round, higher flatter).
    pub arch_vault_exponent: f64,
    /// The arch's gate: the angular spacing of a cell's first two uplands round the lake, a
    /// share of the even spacing (the first arm runs out between them).
    pub arch_gate_share: f64,
    /// Halls per cell.
    pub halls: u32,
    /// Hall width, height and depth, m.
    pub hall_size_m: [f64; 3],
    /// Rock kept over a hall's roof, m.
    pub hall_roof_m: f64,
    /// How far a hall floor (and an arch's window floor) must stand above the table, m.
    pub dry_margin_m: f64,
    /// Soft-bed undercut depth into a cliff face, m.
    pub undercut_m: f64,
    /// Rock that must continue above a cut cell, m (keeps gentle slopes whole).
    pub undercut_roof_m: f64,
    /// Lowest undercut, m above the table.
    pub undercut_above_m: f64,
    /// Layer table: period of a soft bed and the hard cap over it, m.
    pub bed_period_m: f64,
    /// Share of each period that is soft bed, 0..1.
    pub soft_bed_share: f64,
    /// Bed dip and wander amplitude, m.
    pub bed_warp_m: f64,
    /// Bed wander wavelength, m.
    pub bed_wavelength_m: f64,
    /// The weathering run over the stack ([`crate::erosion::erode`]).
    pub erosion: crate::recipe::Erosion,
    /// Hardness at or below which the soft cut cap applies, 0..1.
    pub erosion_soft_line: f64,
    /// Loose veneer laid over the ground before weathering, m: it becomes the talus.
    pub erosion_mantle_m: f64,
    /// Caprock: the top of every massif column that is hard, m.
    pub erosion_cap_m: f64,
    /// Hardness of caprock, 0..1.
    pub erosion_cap_hardness: f64,
    /// Hardness of a soft bed under the caprock, 0..1.
    pub erosion_soft_bed_hardness: f64,
    /// Hardness of the rest of the rock, 0..1.
    pub erosion_rock_hardness: f64,
    /// The tarn's bowl radius, m (its outline lobed a fifth either way).
    pub tarn_radius_m: f64,
    /// The bowl's floor under its sill, m.
    pub tarn_depth_m: f64,
    /// The rim's lowest point over the sill, m.
    pub tarn_freeboard_m: f64,
    /// Width of the rim ring that must stand level round the bowl, m.
    pub tarn_rim_m: f64,
    /// Most the rim ring may rise over its lowest point, m (the bowl sits on one tread).
    pub tarn_relief_m: f64,
    /// Least height of the sill over the table, m.
    pub tarn_min_height_m: f64,
    /// Spacing of the candidate tarn sites, m.
    pub tarn_search_m: f64,
    /// Width of the spillway and of the fall's channel, m.
    pub spill_width_m: f64,
    /// Furthest the lip may lie past the rim ring, m (the spillway's length).
    pub spill_max_m: f64,
    /// Furthest the water may lie past the lip along the fall's bearing, m.
    pub fall_reach_m: f64,
    /// Horizontal run the fall's sheerest drop is measured over, m.
    pub fall_sheer_run_m: f64,
    /// Weight of the sheerest drop in a site's score, against the drop from sill to table.
    pub fall_sheer_weight: f64,
    /// Score lost per metre of spillway.
    pub spill_cost: f64,
    /// Score lost per metre from the lip to the water.
    pub fall_run_cost: f64,
    /// The tarn's own feed, m³/s out of the aquifer above the stream's floor
    /// ([`crate::raised::RaisedLake::feed_m3_per_s`]): what tops the tarn falls to the lake.
    pub tarn_feed_m3_per_s: f64,
    /// How far under the table the springs (the tarn's feed, the Core's seep) may draw the
    /// aquifer, m: the stream's floor is set this far under the lake's datum.
    pub aquifer_draw_m: f64,
    /// Depth of the fall's channel below the ground it crosses, m.
    pub channel_depth_m: f64,
    /// Soil over open floors, m; deeper on level ground.
    pub soil_m: f64,
    pub soil_level_m: f64,
    /// Neighbourhood that decides "level ground" for deep soil, m.
    pub soil_level_reach_m: f64,
    /// Bounded tidy sweeps.
    pub tidy_passes: u32,
}

impl Default for StackRecipe {
    fn default() -> Self {
        Self {
            cell_m: 64.0,
            table_m: 2.75,
            water_share: 0.2,
            table_range_m: [0.5, 1.25],
            warp_octaves: 3,
            lake_radius_m: [11.0, 14.0],
            lake_aspect: [0.65, 0.9],
            lake_lobes: 0.25,
            lake_warp_m: 2.5,
            lake_warp_wavelength_m: 16.0,
            lake_jitter_m: 3.0,
            lake_shelf_m: 0.4,
            lake_depth_m: 1.4,
            lake_deep_reach_m: 6.0,
            arms: 3,
            arm_length_m: [8.0, 14.0],
            arm_width_m: [5.0, 8.0],
            arm_taper: 0.5,
            arm_bend_rad: 0.6,
            arm_warp_m: 1.5,
            arm_warp_wavelength_m: 10.0,
            basin_rise_m: 0.8,
            basin_reach_m: 18.0,
            beach_rise_m: 0.75,
            beach_reach_m: 3.0,
            lowland_relief_m: 0.15,
            lowland_relief_wavelength_m: 6.0,
            uplands: 6,
            upland_distance_m: [6.0, 16.0],
            upland_angle_jitter_rad: 0.3,
            upland_radius_m: [9.0, 14.0],
            upland_aspect: [0.6, 1.0],
            upland_lobes: 0.25,
            upland_warp_m: 2.5,
            upland_warp_wavelength_m: 14.0,
            upland_soft_m: 6.0,
            accents: 2,
            accent_crest_m: [12.5, 14.5],
            shoulder_crest_m: [8.5, 11.0],
            low_shoulders: 2,
            low_crest_m: [5.0, 6.5],
            landmarks: [1, 2],
            landmark_crest_m: [20.0, 24.0],
            landmark_max_m: 24.5,
            landmark_core_m: [1.5, 6.0],
            landmark_aim_floor: 0.6,
            crest_floor_m: 7.0,
            crest_relief_m: 0.75,
            crest_relief_wavelength_m: 10.0,
            sheer_spread: [0.0, 1.0],
            sheer_open_weight: 0.1,
            sheer_storey_scale: 1.4,
            sheer_riser_scale: 0.3,
            sheer_reach_scale: 0.5,
            sheer_cap_m: 1.25,
            sheer_rock_hardness: 0.85,
            reach_m: [3.0, 10.0],
            reach_wavelength_m: 18.0,
            lead_m: [-1.5, 2.5],
            lead_wavelength_m: 14.0,
            profile: 1.0,
            mass_foot_m: 0.35,
            storey_m: [2.25, 3.25],
            storey_wavelength_m: 12.0,
            drift: 0.6,
            drift_wavelength_m: 12.0,
            tread: [0.0, 0.2],
            riser: [0.02, 0.45],
            riser_contrast: 1.3,
            texture_wavelength_m: 9.0,
            roll_m: 0.125,
            roll_wavelength_m: 3.5,
            plan_warp_m: 0.75,
            plan_warp_wavelength_m: 5.0,
            plan_warp_octaves: 2,
            min_tread_m2: 10.0,
            max_top_m: 14.75,
            spires: 0,
            spire_radius_m: [1.5, 2.25],
            spire_rise_m: [1.5, 2.5],
            spire_max_m: 15.25,
            arch_deck_m: 1.25,
            arch_width_m: 3.0,
            arch_edge_rough_m: 0.25,
            arch_span_m: [4.0, 13.0],
            arch_window_m: 1.5,
            arch_skew_m: 5.0,
            arch_tries: 4,
            arch_pier_m: 1.5,
            arch_cut_m3: 40.0,
            arch_vault_exponent: 2.0,
            arch_gate_share: 0.5,
            halls: 3,
            hall_size_m: [2.0, 1.5, 3.0],
            hall_roof_m: 0.75,
            dry_margin_m: 0.5,
            undercut_m: 0.5,
            undercut_roof_m: 1.0,
            undercut_above_m: 0.5,
            bed_period_m: 3.1,
            soft_bed_share: 0.18,
            bed_warp_m: 0.8,
            bed_wavelength_m: 14.0,
            erosion: crate::recipe::Erosion {
                iterations: 15,
                max_cut_soft_m: 0.03,
                max_cut_hard_m: 0.008,
                ..crate::recipe::Erosion::DEFAULT
            },
            erosion_soft_line: 0.45,
            erosion_mantle_m: 0.25,
            erosion_cap_m: 0.5,
            erosion_cap_hardness: 0.95,
            erosion_soft_bed_hardness: 0.15,
            erosion_rock_hardness: 0.6,
            tarn_radius_m: 1.75,
            tarn_depth_m: 0.75,
            tarn_freeboard_m: 0.25,
            tarn_rim_m: 0.75,
            tarn_relief_m: 1.0,
            tarn_min_height_m: 5.0,
            tarn_search_m: 1.0,
            spill_width_m: 1.5,
            spill_max_m: 3.0,
            fall_reach_m: 24.0,
            fall_sheer_run_m: 1.0,
            fall_sheer_weight: 2.0,
            spill_cost: 1.0,
            fall_run_cost: 0.25,
            tarn_feed_m3_per_s: 2.5e-3,
            aquifer_draw_m: 0.25,
            channel_depth_m: 0.25,
            soil_m: 0.25,
            soil_level_m: 0.5,
            soil_level_reach_m: 0.75,
            tidy_passes: 2,
        }
    }
}

impl StackRecipe {
    /// Composition cells across x and z for this world.
    pub fn cells(&self, c: &Config) -> [usize; 2] {
        [c.width, c.depth].map(|n| ((n as f64 * c.voxel_m / self.cell_m).round() as usize).max(1))
    }

    pub(crate) fn validate(&self, c: &Config) -> anyhow::Result<()> {
        use anyhow::ensure;
        ensure!(c.topology.wraps_z(), "stacked masses need a torus");
        let cells = self.cells(c);
        ensure!(cells[0] * cells[1] <= 64, "stacked masses exceed the bounded cell budget");
        let half_world = [c.width, c.depth].map(|n| n as f64 * c.voxel_m * 0.5).into_iter().fold(f64::INFINITY, f64::min);
        for (name, r) in [
            ("lake_radius_m", self.lake_radius_m),
            ("lake_aspect", self.lake_aspect),
            ("arm_length_m", self.arm_length_m),
            ("arm_width_m", self.arm_width_m),
            ("upland_distance_m", self.upland_distance_m),
            ("upland_radius_m", self.upland_radius_m),
            ("upland_aspect", self.upland_aspect),
            ("accent_crest_m", self.accent_crest_m),
            ("shoulder_crest_m", self.shoulder_crest_m),
            ("low_crest_m", self.low_crest_m),
            ("landmark_crest_m", self.landmark_crest_m),
            ("landmark_core_m", self.landmark_core_m),
            ("sheer_spread", self.sheer_spread),
            ("reach_m", self.reach_m),
            ("lead_m", self.lead_m),
            ("storey_m", self.storey_m),
            ("tread", self.tread),
            ("riser", self.riser),
            ("spire_radius_m", self.spire_radius_m),
            ("spire_rise_m", self.spire_rise_m),
            ("arch_span_m", self.arch_span_m),
        ] {
            ensure!(r[0] <= r[1], "stack.{name} must be ordered");
        }
        ensure!((1..=12).contains(&self.uplands), "stack.uplands must be 1..=12");
        ensure!(self.accents <= self.uplands, "more accents than uplands");
        ensure!(self.arms <= self.uplands, "stack.arms must not exceed the uplands (they leave between them)");
        ensure!(self.spires <= self.uplands, "more spires than uplands");
        ensure!(self.low_shoulders <= self.uplands, "more low shoulders than uplands");
        ensure!(self.low_crest_m[0] > 0.0, "stack.low_crest_m must be positive");
        ensure!(self.landmarks[0] <= self.landmarks[1], "stack.landmarks must be ordered");
        ensure!(self.landmarks[1] <= self.uplands, "more landmarks than uplands");
        ensure!(
            self.landmark_core_m[0] >= 0.0 && self.landmark_core_m[0] < self.landmark_core_m[1],
            "stack.landmark_core_m must be non-negative and rising (where the rise begins, then where it is full)"
        );
        ensure!((0.05..=1.0).contains(&self.landmark_aim_floor), "stack.landmark_aim_floor must be in 0.05..=1");
        ensure!(self.sheer_spread[0] >= 0.0 && self.sheer_spread[1] <= 1.0, "stack.sheer_spread must be in 0..=1");
        ensure!(self.sheer_open_weight > 0.0, "stack.sheer_open_weight must be positive");
        ensure!(
            self.sheer_storey_scale > 0.0 && self.sheer_riser_scale > 0.0 && self.sheer_riser_scale * self.riser[1] <= 1.0 && self.sheer_reach_scale > 0.0,
            "stack.sheer_storey_scale, sheer_riser_scale and sheer_reach_scale must be positive (and keep the riser share at most 1)"
        );
        ensure!(self.sheer_cap_m >= 0.0 && (0.0..=1.0).contains(&self.sheer_rock_hardness), "invalid sheer caprock");
        ensure!((0.1..=1.0).contains(&self.arch_gate_share), "stack.arch_gate_share must be in 0.1..=1");
        ensure!((1..=16).contains(&self.arch_tries), "stack.arch_tries must be 1..=16");
        ensure!(self.warp_octaves <= 6 && self.plan_warp_octaves <= 6, "warp octaves must be at most 6");
        ensure!(self.lake_aspect[0] > 0.0 && self.upland_aspect[0] > 0.0, "aspects must be positive");
        ensure!(self.reach_m[0] > 0.0 && self.profile > 0.0 && self.storey_m[0] > 0.0, "the profile needs a reach, a shape and a storey");
        ensure!(self.tread[0] >= 0.0 && self.tread[1] < 1.0, "stack.tread must be in 0..1");
        ensure!(self.riser[0] > 0.0 && self.riser[1] <= 1.0, "stack.riser must be in (0, 1]");
        ensure!((0.0..=1.0).contains(&self.arm_taper), "stack.arm_taper must be in 0..=1");
        let reach = |r: f64, lobes: f64, warp: f64| r * (1.0 + lobes * 1.25) + 2.0 * warp;
        ensure!(
            reach(self.lake_radius_m[1], self.lake_lobes, self.lake_warp_m) < half_world,
            "a lake must end before its antipode"
        );
        ensure!(
            reach(self.upland_radius_m[1], self.upland_lobes, self.upland_warp_m) + self.upland_soft_m < half_world,
            "an upland must end before its antipode"
        );
        ensure!(self.lake_radius_m[1] + self.arm_length_m[1] + 2.0 * self.arm_warp_m < half_world, "an arm must end before its antipode");
        ensure!(self.bed_period_m > 0.0 && (0.0..1.0).contains(&self.soft_bed_share), "invalid layer table");
        let top = self.table_m + self.table_range_m[1] + self.mass_foot_m;
        let ceiling = (c.height as f64 - 3.0) * c.voxel_m;
        ensure!(self.max_top_m > top && self.max_top_m < ceiling, "max_top_m must clear the foot and the world ceiling");
        ensure!(self.spire_max_m < ceiling, "spires must stay under the world ceiling");
        if self.landmarks[1] > 0 {
            ensure!(
                self.crest_floor_m <= self.landmark_crest_m[0] && self.landmark_crest_m[1] <= self.landmark_max_m && self.max_top_m <= self.landmark_max_m,
                "stack.landmark_crest_m must stand over the crest floor and under landmark_max_m (itself at least max_top_m)"
            );
            ensure!(
                self.landmark_max_m < ceiling,
                "landmarks must stay under the world ceiling: landmark_max_m {} m needs [world] height over {} voxels (or landmarks = [0, 0])",
                self.landmark_max_m,
                (self.landmark_max_m / c.voxel_m).ceil() + 3.0
            );
        }
        ensure!(self.table_m - self.lake_shelf_m - self.lake_depth_m - self.lowland_relief_m >= 2.0 * c.voxel_m,
            "the lake bed must stay above the floor");
        ensure!(self.hall_size_m.iter().all(|&v| v > 0.0), "hall size must be positive");
        ensure!(self.tarn_radius_m > 0.0 && self.tarn_depth_m > 0.0 && self.spill_width_m > 0.0 && self.tarn_search_m > 0.0,
            "the tarn needs a radius, a depth, a spillway and a search spacing");
        ensure!(self.tarn_feed_m3_per_s.is_finite() && self.tarn_feed_m3_per_s >= 0.0, "stack.tarn_feed_m3_per_s must be non-negative");
        ensure!(self.aquifer_draw_m >= 0.0, "stack.aquifer_draw_m must be non-negative");
        Ok(())
    }

    /// The minimal shared plan: the translation and one principal basin intent at the
    /// first lake (the table is set later by area share; `level_m` is the nominal table).
    pub fn layout(&self, c: &Config, streams: &Streams) -> MacroPlan {
        let comp = compose::compose(c, self, streams);
        let lake = &comp.lakes[0];
        MacroPlan {
            origin_m: [0.0, 0.0],
            base_m: self.table_m,
            nodes: vec![],
            curves: vec![],
            basins: vec![BasinIntent { position_m: lake.blob.centre, level_m: self.table_m, principal: true }],
            frames: vec![],
            spring_m: comp.uplands[comp.tallest()].blob.centre,
        }
    }
}

/// The tarn as built, for reports and the fall camera.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TarnReport {
    /// The bowl's centre, world m (x, z), and the unit bearing of its spillway and fall.
    pub centre_m: [f64; 2],
    pub toward: [f64; 2],
    /// The sill (the water's surface) and its height over the area-share table, m.
    pub sill_m: f64,
    pub drop_m: f64,
    /// The sheerest drop of the fall over `fall_sheer_run_m`, m.
    pub sheer_m: f64,
    /// The water it holds to its sill on the finished voxels.
    pub area_m2: f64,
    pub volume_m3: f64,
    /// The declared feed, m³/s.
    pub feed_m3_per_s: f64,
}

/// What the stacked pipeline built, for reports and the route readout.
#[derive(Clone, Default)]
pub struct StackReport {
    /// Terrace levels each upland climbs through, from the foot to its top (descriptive).
    pub storeys: Vec<u32>,
    /// Top of each upland, m.
    pub mass_top_m: Vec<f64>,
    /// Each upland's median ground over the columns it owns, m (its body's height, where
    /// the top is its highest column).
    pub mass_median_m: Vec<f64>,
    /// Each upland's designed crest and sheerness (0 soft .. 1 sheer).
    pub crest_m: Vec<f64>,
    pub upland_sheer: Vec<f64>,
    /// Which uplands are landmarks.
    pub landmark: Vec<bool>,
    /// Share of the upland ground (columns some upland stands on) whose blended sheerness is
    /// under 1/3, between, and over 2/3.
    pub sheer_shares: [f64; 3],
    /// Columns on each upland's top tread (spires excluded), for the route readout.
    pub top_columns: Vec<Vec<u32>>,
    /// The area-share water table, m (the water's top row boundary).
    pub table_m: f64,
    /// Share of columns under the table, 0..1.
    pub water_share: f64,
    /// Arches standing whole; placements moved because the finished voxels did not hold
    /// them whole; and cells whose every placement failed.
    pub arches: usize,
    pub arches_moved: usize,
    pub arches_dropped: usize,
    /// Each standing arch: the crown's centre (world m, x and z), the deck's top (m) and the
    /// deck's direction (unit, x and z), for cameras.
    pub arch_sites: Vec<([f64; 2], f64, [f64; 2])>,
    pub halls: usize,
    pub undercut_cells: usize,
    pub spring_drop_m: f64,
    /// The tarn, when a site was found (otherwise the spring rises on the tallest upland).
    pub tarn: Option<TarnReport>,
}

impl std::fmt::Debug for StackReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StackReport")
            .field("storeys", &self.storeys)
            .field("mass_top_m", &self.mass_top_m)
            .field("mass_median_m", &self.mass_median_m)
            .field("crest_m", &self.crest_m)
            .field("upland_sheer", &self.upland_sheer)
            .field("landmark", &self.landmark)
            .field("sheer_shares", &self.sheer_shares)
            .field("top_columns", &self.top_columns.iter().map(Vec::len).collect::<Vec<_>>())
            .field("table_m", &self.table_m)
            .field("water_share", &self.water_share)
            .field("arches", &self.arches)
            .field("arches_moved", &self.arches_moved)
            .field("arches_dropped", &self.arches_dropped)
            .field("arch_sites", &self.arch_sites)
            .field("halls", &self.halls)
            .field("undercut_cells", &self.undercut_cells)
            .field("spring_drop_m", &self.spring_drop_m)
            .field("tarn", &self.tarn)
            .finish()
    }
}

impl StackReport {
    /// The spread of upland heights and sheerness, for the readout lines: each upland's
    /// median ground, top and sheerness, and the soft / mid / sheer shares of the upland
    /// ground.
    pub fn spread(&self) -> String {
        let per: Vec<String> = (0..self.mass_top_m.len())
            .map(|i| {
                let (m, s) = (self.mass_median_m.get(i).copied().unwrap_or(0.0), self.upland_sheer.get(i).copied().unwrap_or(0.0));
                let mark = if self.landmark.get(i).copied().unwrap_or(false) { "*" } else { "" };
                format!("{m:.1}/{:.1}@{s:.2}{mark}", self.mass_top_m[i])
            })
            .collect();
        let [a, b, c] = self.sheer_shares.map(|v| v * 100.0);
        format!("uplands median/top m @sheer (*landmark): {} | ground soft/mid/sheer {a:.0}/{b:.0}/{c:.0}%", per.join(" "))
    }

    /// Whether each upland's top tread is in the largest component of the step graph at
    /// `step_m`, on the finished voxels: a readout (not every top needs a way up).
    pub fn mass_routes(&self, volume: &crate::generate::Volume, step_m: f64) -> Vec<bool> {
        let c = &volume.config;
        let plane = (c.width * c.depth) as usize;
        let mut faces = Vec::new();
        for z in 0..c.depth {
            for x in 0..c.width {
                let col = (z * c.width + x) as usize;
                for y in 0..c.height - 1 {
                    let j = y as usize * plane + col;
                    if volume.material[j].is_solid() && !volume.material[j + plane].is_solid() {
                        faces.push((x, y, z));
                    }
                }
            }
        }
        let ids = crate::walk::components_on(&faces, c.wrap(), crate::walk::climb_voxels(step_m, c.voxel_m), &[]);
        let mut sizes = rustc_hash::FxHashMap::default();
        for &id in &ids {
            *sizes.entry(id).or_insert(0usize) += 1;
        }
        let Some(main) = sizes.into_iter().max_by_key(|&(id, n)| (n, std::cmp::Reverse(id))).map(|(id, _)| id) else {
            return vec![false; self.top_columns.len()];
        };
        let mut top_main = vec![false; plane];
        for (&(x, y, z), &id) in faces.iter().zip(&ids) {
            let col = (z * c.width + x) as usize;
            if id == main && volume.surface[col] == y as i32 {
                top_main[col] = true;
            }
        }
        self.top_columns
            .iter()
            .map(|cols| cols.iter().any(|&i| top_main[i as usize]))
            .collect()
    }
}

/// Descriptive readouts printed on every sheet (not gates). `surface_m` is each column's
/// top surface, `wet` whether it holds standing water.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Readouts {
    /// Share within ±0.25 m of the commonest height (0.25 m bins).
    pub flat: f64,
    /// Share standing above 6 m.
    pub above_6m: f64,
    /// Share steeper than 63° (slope over 2 by central differences).
    pub cliff: f64,
    /// Share under water.
    pub water: f64,
    /// Connected water bodies (4-neighbour, wrapped) of at least `min_cells` columns.
    pub water_bodies: usize,
}

impl std::fmt::Display for Readouts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "flat {:.0}% | above 6 m {:.0}% | cliff {:.0}% | water {:.0}% | water bodies {}",
            self.flat * 100.0,
            self.above_6m * 100.0,
            self.cliff * 100.0,
            self.water * 100.0,
            self.water_bodies
        )
    }
}

pub fn readouts(surface_m: &[f64], wet: &[bool], wrap: cubarium_rules::wrap::Wrap, cell_m: f64, min_cells: usize) -> Readouts {
    let n = surface_m.len();
    assert_eq!(n, wet.len());
    if n == 0 {
        return Readouts::default();
    }
    let bin = |h: f64| (h / 0.25).floor().max(0.0) as usize;
    let mut hist = vec![0usize; surface_m.iter().map(|&h| bin(h)).max().unwrap_or(0) + 1];
    for &h in surface_m {
        hist[bin(h)] += 1;
    }
    let mode = (hist.iter().enumerate().max_by_key(|&(i, &k)| (k, std::cmp::Reverse(i))).unwrap().0 as f64 + 0.5) * 0.25;
    let flat = surface_m.iter().filter(|&&h| (h - mode).abs() <= 0.25).count();
    let above = surface_m.iter().filter(|&&h| h > 6.0).count();
    let mut cliff = 0usize;
    for i in 0..n {
        let [w, e, s, nn] = [0, 1, 2, 3].map(|k| wrap.neighbours4(i)[k]);
        let gx = (surface_m[e] - surface_m[w]) / (2.0 * cell_m);
        let gz = (surface_m[nn] - surface_m[s]) / (2.0 * cell_m);
        cliff += usize::from(gx.hypot(gz) > 2.0);
    }
    let water = wet.iter().filter(|&&v| v).count();
    let mut seen = vec![false; n];
    let mut bodies = 0;
    let mut stack = Vec::new();
    for start in 0..n {
        if !wet[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut size = 0usize;
        while let Some(i) = stack.pop() {
            size += 1;
            for j in wrap.neighbours4(i) {
                if wet[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        bodies += usize::from(size >= min_cells.max(1));
    }
    let n = n as f64;
    Readouts { flat: flat as f64 / n, above_6m: above as f64 / n, cliff: cliff as f64 / n, water: water as f64 / n, water_bodies: bodies }
}


/// Run the stages. `p` carries only the translation (and the basin intent for the shared
/// tools); geometry is built from the recipe.
pub fn prepare(
    c: &Config,
    s: &crate::terrain_plan::Settings,
    r: &StackRecipe,
    p: &MacroPlan,
) -> anyhow::Result<crate::terrain_plan::PreparedTerrain> {
    use crate::terrain_plan::finish::{BasinSite, PreparedTerrain, Report};
    use std::time::Instant;
    r.validate(c)?;
    let mut report = Report::default();
    let mut clock = Instant::now();
    let mut mark = |report: &mut Report, name: &'static str| {
        report.stages_s.push((name, clock.elapsed().as_secs_f64()));
        clock = Instant::now();
    };
    let origin = c.wrap_m().canon(p.origin_m[0], p.origin_m[1]).unwrap_or((0.0, 0.0));
    let geology = s.streams.geology ^ c.seed;
    // Landmarks spare the upland the tarn would take without them (round 4's), and the tarn
    // is never sited on a landmark, so the tarn and its fall stay where they were: the map is
    // stacked and weathered once without the landmarks to find that upland.
    let spare: Vec<usize> = if r.landmarks[1] > 0 {
        let plain = StackRecipe { landmarks: [0, 0], ..r.clone() };
        let comp = compose::compose(c, &plain, &s.streams);
        let mut field = stack::build(c, &plain, &comp, [origin.0, origin.1]);
        erode::weather(&mut field, &plain, geology);
        let table_m = stack::table_row(&field, c, &plain) as f64 * c.voxel_m;
        stack::find_tarn(&field, &plain, table_m, &[])
            .map(|t| usize::from(field.mass_of[field.geo.col(t.centre)]))
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    mark(&mut report, "spare");
    let comp = compose::compose_sparing(c, r, &s.streams, &spare);
    mark(&mut report, "compose");
    let mut field = stack::build(c, r, &comp, [origin.0, origin.1]);
    mark(&mut report, "stack");
    let eroded = erode::weather(&mut field, r, geology);
    stack::upland_tops(&mut field);
    mark(&mut report, "weather");
    let level_y = stack::table_row(&field, c, r);
    let table_m = level_y as f64 * c.voxel_m;
    let g = field.geo;
    // The tarn and its fall; failing a site, the spring rises on the tallest upland's top
    // and runs straight for its lake.
    let landmarks: Vec<bool> = comp.uplands.iter().map(|u| u.landmark).collect();
    let tarn = stack::find_tarn(&field, r, table_m, &landmarks);
    match &tarn {
        Some(t) => {
            stack::lay_tarn(&mut field, r, t);
            stack::fall_course(&mut field, r, t.centre, t.u, t.lip_t, t.sill_m, table_m);
        }
        None => {
            let m = comp.tallest();
            let lake = comp.lakes[comp.uplands[m].cell].blob.centre;
            let dist = |col: usize| {
                let d = g.delta(g.local(col), lake);
                d[0].hypot(d[1])
            };
            let from = field.top_columns[m]
                .iter()
                .map(|&q| q as usize)
                .min_by(|&a, &b| dist(a).total_cmp(&dist(b)).then(a.cmp(&b)))
                .unwrap_or_else(|| g.col(comp.uplands[m].blob.centre));
            let at = g.local(from);
            let d = g.delta(at, lake);
            let len = d[0].hypot(d[1]).max(1e-9);
            let bed0 = field.ground[from];
            stack::fall_course(&mut field, r, at, [d[0] / len, d[1] / len], 0.0, bed0, table_m);
        }
    }
    mark(&mut report, "tarn");
    let unarched = field.clone();
    // Each cell's arch placements, best first. A placement is laid extended out to rock
    // (or a pier) on every line; one the finished voxels do not hold whole is moved to the
    // cell's next placement and the carve runs again. Dropping is the last resort.
    let candidates = stack::find_arches(&field, r, &comp, table_m);
    let mut pick = vec![0usize; candidates.len()];
    let lay = |field: &mut stack::Field, pick: &[usize]| -> Vec<(usize, stack::ArchSite)> {
        let mut laid = Vec::new();
        for (cell, &k) in pick.iter().enumerate() {
            if let Some(site) = candidates[cell].get(k) {
                let mut site = site.clone();
                stack::lay_arch(field, r, &mut site, table_m);
                laid.push((cell, site));
            }
        }
        laid
    };
    let mut sites = lay(&mut field, &pick);
    let frames = stack::hall_sites(&field, c, r, &comp, table_m);
    mark(&mut report, "water_features");
    let mut carved = carve::carve(c, r, &field, &frames, table_m, geology);
    let found = sites.len();
    let mut moved = 0;
    for _ in 0..r.arch_tries {
        let broken: Vec<usize> = sites.iter().filter(|(_, s)| s.audit(&carved.volume, &field.geo, r).is_err()).map(|&(cell, _)| cell).collect();
        if broken.is_empty() {
            break;
        }
        for cell in broken {
            pick[cell] += 1;
            moved += 1;
        }
        field = unarched.clone();
        sites = lay(&mut field, &pick);
        let frames = stack::hall_sites(&field, c, r, &comp, table_m);
        carved = carve::carve(c, r, &field, &frames, table_m, geology);
    }
    let standing: Vec<&stack::ArchSite> = sites.iter().map(|(_, s)| s).filter(|s| s.complete(&carved.volume, &field.geo, r)).collect();
    let arches = standing.len();
    let arch_sites = standing
        .iter()
        .map(|s| {
            let p = g.at(s.start, s.u, 0.5 * (s.span[0] + s.span[1]));
            ([0, 1].map(|k| (p[k] + g.origin[k]).rem_euclid(g.extent[k])), s.top, s.u)
        })
        .collect();
    mark(&mut report, "carve_finish");
    let volume = carved.volume;
    let w = c.width as usize;
    let plane = field.ground.len();
    // The ground under any lip or deck: the top of each column's run up from the floor.
    // Water stands on it, under overhangs too.
    let ground_row: Vec<i32> = (0..plane)
        .map(|i| {
            (1..c.height as usize).find(|&y| !volume.material[y * plane + i].is_solid()).map_or(c.height as i32 - 1, |y| y as i32 - 1)
        })
        .collect();
    let wet: Vec<bool> = (0..plane).map(|i| ground_row[i] + 1 < level_y as i32).collect();
    let final_surface: Vec<f64> = volume.surface.iter().map(|&y| (y + 1) as f64 * c.voxel_m).collect();
    let basins = crate::terrain_plan::basins::analyze_at(&final_surface, c.wrap(), c.voxel_m, [0, 0]);
    crate::terrain_plan::finish::audit_containment(&volume, &wet, level_y)?;
    let lake_col = field.lake_columns[0];
    anyhow::ensure!(wet[lake_col], "the principal lake stands dry at the area-share table");
    let drain: Vec<(u32, u32, u32)> =
        (0..plane).filter(|&i| wet[i]).map(|i| ((i % w) as u32, (ground_row[i] + 1) as u32, (i / w) as u32)).collect();
    let course = &field.course;
    anyhow::ensure!(!course.is_empty(), "no water course");
    // The bed, not a deck over it, nor a cavity under it: the highest solid at or below the
    // designed bed.
    let bed = |i: usize| {
        let designed = ((field.ground[i] / c.voxel_m).round() as i32 - 1).clamp(0, c.height as i32 - 1);
        (0..=designed).rev().find(|&y| volume.material[y as usize * plane + i].is_solid()).unwrap_or(0)
    };
    let first = course[0];
    anyhow::ensure!(course.windows(2).all(|q| bed(q[1]) <= bed(q[0])), "finished water course climbs");
    anyhow::ensure!(wet[*course.last().unwrap()], "the water course misses the lake");
    let xyz = |i: usize, y: i32| ((i % w) as u32, y as u32, (i / w) as u32);
    // The tarn: a raised lake from its centre's floor to the spillway's bed, checked on the
    // finished voxels (the water it would hold stays inside the bowl).
    let (spring, raised, tarn_report) = match &tarn {
        Some(t) => {
            let centre = g.col(t.centre);
            let at = xyz(centre, bed(centre) + 1);
            let level = (bed(first) + 1) as u32;
            let (cells, columns) = tarn_water(&volume, at, level, |col| t.bowl(r, g.delta(t.centre, g.local(col))).is_some())?;
            let lake = crate::raised::RaisedLake { at: [at.0, at.1, at.2], level_y: level, sealed: true, feed_m3_per_s: r.tarn_feed_m3_per_s };
            let centre_m = [0, 1].map(|k| (t.centre[k] + g.origin[k]).rem_euclid(g.extent[k]));
            let rep = TarnReport {
                centre_m,
                toward: t.u,
                sill_m: level as f64 * c.voxel_m,
                drop_m: (level as f64 - level_y as f64) * c.voxel_m,
                sheer_m: t.sheer_m,
                area_m2: columns as f64 * c.cell_area(),
                volume_m3: cells as f64 * c.voxel_volume(),
                feed_m3_per_s: r.tarn_feed_m3_per_s,
            };
            (at, vec![lake], Some(rep))
        }
        None => (xyz(first, bed(first) + 1), Vec::new(), None),
    };
    let capacity_m3: f64 =
        (0..plane).filter(|&i| wet[i]).map(|i| (level_y as i32 - ground_row[i] - 1) as f64 * c.voxel_m * c.cell_area()).sum();
    let sites = vec![BasinSite { intent: 0, basin: basins.labels[lake_col], level_y, capacity_m3, columns: wet.clone() }];
    let river = course.iter().map(|&i| ((i % w) as u32, (i / w) as u32)).collect();
    let foot = r.table_m + r.mass_foot_m;
    let storey = 0.5 * (r.storey_m[0] + r.storey_m[1]);
    report.carved_cells = carved.carved;
    report.unsupported_cells = carved.unsupported;
    report.tidied = carved.tidied;
    report.channel_cut_m3 = field.channel_cut_m3;
    report.eroded_m3 = eroded.removed_m3;
    report.deposited_m3 = eroded.deposited_m3;
    report.erosion_residual_m3 = eroded.removed_m3 - eroded.deposited_m3 - eroded.in_transport_m3;
    report.stack = Some(StackReport {
        storeys: field.mass_top_m.iter().map(|&h| 1 + ((h - foot) / storey).floor().max(0.0) as u32).collect(),
        mass_top_m: field.mass_top_m.clone(),
        mass_median_m: (0..comp.uplands.len())
            .map(|m| {
                let mut h: Vec<f64> = (0..plane).filter(|&i| usize::from(field.mass_of[i]) == m).map(|i| field.ground[i]).collect();
                h.sort_by(f64::total_cmp);
                h.get(h.len() / 2).copied().unwrap_or(0.0)
            })
            .collect(),
        crest_m: comp.uplands.iter().map(|u| u.top_crest_m()).collect(),
        upland_sheer: comp.uplands.iter().map(|u| u.sheer).collect(),
        landmark: comp.uplands.iter().map(|u| u.landmark).collect(),
        sheer_shares: {
            let on: Vec<f64> = (0..plane).filter(|&i| field.mass_of[i] != u16::MAX).map(|i| field.sheer[i]).collect();
            let k = on.len().max(1) as f64;
            let share = |f: &dyn Fn(f64) -> bool| on.iter().filter(|&&s| f(s)).count() as f64 / k;
            [share(&|s| s < 1.0 / 3.0), share(&|s| (1.0 / 3.0..=2.0 / 3.0).contains(&s)), share(&|s| s > 2.0 / 3.0)]
        },
        top_columns: field.top_columns.clone(),
        table_m,
        water_share: wet.iter().filter(|&&v| v).count() as f64 / plane as f64,
        arches,
        arches_moved: moved,
        arches_dropped: found.saturating_sub(arches),
        arch_sites,
        halls: carved.halls,
        undercut_cells: carved.undercut,
        spring_drop_m: (bed(first) - bed(*course.last().unwrap())) as f64 * c.voxel_m,
        tarn: tarn_report,
    });
    mark(&mut report, "audit");
    Ok(PreparedTerrain { volume, basins, sites, spring, drain, lake_datum_y: level_y + 1, river, report, raised })
}

/// The water a bowl holds on the finished voxels: every void cell joined face to face to
/// `at` below row `level`. Refused if it reaches a column `inside` does not own (the bowl
/// would leak). The cells and the columns they stand in.
fn tarn_water(
    volume: &crate::generate::Volume,
    at: (u32, u32, u32),
    level: u32,
    inside: impl Fn(usize) -> bool,
) -> anyhow::Result<(usize, usize)> {
    let c = &volume.config;
    let (w, d) = (c.width as usize, c.depth as usize);
    let plane = w * d;
    let start = at.1 as usize * plane + at.2 as usize * w + at.0 as usize;
    anyhow::ensure!(at.1 < level && !volume.material[start].is_solid(), "the tarn's floor cell is not open under its level");
    let mut seen = rustc_hash::FxHashSet::default();
    let mut columns = rustc_hash::FxHashSet::default();
    let mut stack = vec![start];
    seen.insert(start);
    while let Some(i) = stack.pop() {
        let (y, col) = (i / plane, i % plane);
        anyhow::ensure!(inside(col), "the tarn leaks at column ({}, {}) row {y}", col % w, col / w);
        columns.insert(col);
        let (x, z) = (col % w, col / w);
        let mut next = vec![
            y * plane + z * w + (x + 1) % w,
            y * plane + z * w + (x + w - 1) % w,
            y * plane + ((z + 1) % d) * w + x,
            y * plane + ((z + d - 1) % d) * w + x,
        ];
        if y > 0 {
            next.push(i - plane);
        }
        if y + 1 < level as usize {
            next.push(i + plane);
        }
        for j in next {
            if !volume.material[j].is_solid() && seen.insert(j) {
                stack.push(j);
            }
        }
    }
    Ok((seen.len(), columns.len()))
}

pub(crate) fn rows() -> Vec<crate::registry::Row> {
    use crate::registry::{Range, Row};
    let (p, n, f, a) = (Range::positive(), Range::nonneg(), Range::fraction(), Range::any());
    [
        ("cell_m", "m", p, "composition cell: one lake and its uplands"),
        ("table_m", "m", p, "nominal water table the lowland is built round"),
        ("water_share", "fraction", f, "share of the area the table floods"),
        ("table_range_m.*", "m", n, "how far the area-share table may fall / rise"),
        ("warp_octaves", "count", Range::closed(0.0, 6.0), "octaves of every outline's warp"),
        ("lake_radius_m.*", "m", p, "lake footprint radius range"),
        ("lake_aspect.*", "ratio", p, "lake footprint aspect range"),
        ("lake_lobes", "fraction", n, "lake outline lobe amplitude"),
        ("lake_warp_m", "m", n, "lake outline warp amplitude (first octave)"),
        ("lake_warp_wavelength_m", "m", p, "lake outline warp wavelength (first octave)"),
        ("lake_jitter_m", "m", n, "lake centre offset from its cell centre"),
        ("lake_shelf_m", "m", n, "bed depth under the nominal table at the shore"),
        ("lake_depth_m", "m", n, "further bed depth in the middle"),
        ("lake_deep_reach_m", "m", p, "distance inside the shore over which the bed deepens"),
        ("arms", "count", Range::closed(0.0, 12.0), "arms of the branched lowland per cell"),
        ("arm_length_m.*", "m", n, "how far an arm runs past its lake's radius, range"),
        ("arm_width_m.*", "m", p, "arm width at the lake, range"),
        ("arm_taper", "fraction", f, "arm width at its head, share of its width at the lake"),
        ("arm_bend_rad", "radians", n, "most an arm's axis bends over its length"),
        ("arm_warp_m", "m", n, "arm bank warp amplitude (first octave)"),
        ("arm_warp_wavelength_m", "m", p, "arm bank warp wavelength (first octave)"),
        ("basin_rise_m", "m", n, "rise of the lowland away from the lake (the arms climb)"),
        ("basin_reach_m", "m", p, "distance from the lake over which the lowland rises"),
        ("beach_rise_m", "m", n, "rise of the beach where the land leaves the lowland"),
        ("beach_reach_m", "m", p, "distance over which the beach rises"),
        ("lowland_relief_m", "m", n, "gentle lowland relief away from the lake"),
        ("lowland_relief_wavelength_m", "m", p, "lowland relief wavelength"),
        ("uplands", "count", Range::closed(1.0, 12.0), "uplands per cell round the lake"),
        ("upland_distance_m.*", "m", n, "upland centre distance past its lake's radius, range"),
        ("upland_angle_jitter_rad", "radians", n, "spread of an upland's bearing round the lake"),
        ("upland_radius_m.*", "m", p, "upland footprint radius range"),
        ("upland_aspect.*", "ratio", p, "upland footprint aspect range"),
        ("upland_lobes", "fraction", n, "upland outline lobe amplitude"),
        ("upland_warp_m", "m", n, "upland outline warp amplitude (first octave)"),
        ("upland_warp_wavelength_m", "m", p, "upland outline warp wavelength (first octave)"),
        ("upland_soft_m", "m", n, "half-width of an upland footprint's soft edge"),
        ("accents", "count", Range::closed(0.0, 12.0), "high accents per cell among the uplands"),
        ("accent_crest_m.*", "m", p, "crest of a high accent, range"),
        ("shoulder_crest_m.*", "m", p, "crest of the other uplands, range"),
        ("low_shoulders", "count", Range::closed(0.0, 12.0), "low shoulders per cell (not accents, not the arch's gate)"),
        ("low_crest_m.*", "m", p, "crest of a low shoulder, range (under the crest floor it lowers the crest)"),
        ("landmarks.*", "count", Range::closed(0.0, 12.0), "landmark uplands per cell, seeded range (most room first; never a low shoulder, the arch's gate or the tarn's upland)"),
        ("landmark_crest_m.*", "m", p, "summit of a landmark upland, range (its core's land is capped there)"),
        ("landmark_core_m.*", "m", n, "depth inside a landmark's outline where its rise begins / is full"),
        ("landmark_aim_floor", "fraction", Range::closed(0.05, 1.0), "least room a landmark's rise is aimed with (bounds its steepness)"),
        ("landmark_max_m", "m", p, "highest a landmark's summit may be drawn (bounds landmark_crest_m; the world must stand taller)"),
        ("crest_floor_m", "m", p, "crest between and beyond the uplands"),
        ("crest_relief_m", "m", n, "crest relief"),
        ("crest_relief_wavelength_m", "m", p, "crest relief wavelength"),
        ("sheer_spread.*", "fraction", f, "span of the uplands' sheerness: each cell's softest mass to its sheerest (low shoulders draw within it)"),
        ("sheer_open_weight", "ratio", p, "weight of open land in the sheerness blend (leans it soft)"),
        ("sheer_storey_scale", "ratio", p, "storey height multiple on fully sheer land"),
        ("sheer_riser_scale", "ratio", p, "riser share multiple on fully sheer land"),
        ("sheer_reach_scale", "ratio", p, "profile reach multiple on fully sheer land"),
        ("sheer_cap_m", "m", n, "caprock depth on fully sheer land"),
        ("sheer_rock_hardness", "fraction", f, "plain rock hardness on fully sheer land"),
        ("reach_m.*", "m", p, "span of the profile's reach from the lowland to the crest"),
        ("reach_wavelength_m", "m", p, "reach drift wavelength"),
        ("lead_m.*", "m", a, "span of the profile's lead out from the lowland's edge (negative: a face out of the water)"),
        ("lead_wavelength_m", "m", p, "lead drift wavelength"),
        ("profile", "ratio", p, "profile shape from foot to crest (1 straight)"),
        ("mass_foot_m", "m", a, "terraces' foot over the nominal table"),
        ("storey_m.*", "m", p, "storey height span (terrarium terrace law)"),
        ("storey_wavelength_m", "m", p, "storey height drift wavelength"),
        ("drift", "storeys", n, "level offset drift, in mean storeys either way"),
        ("drift_wavelength_m", "m", p, "level offset drift wavelength"),
        ("tread.*", "fraction", f, "share of a storey a tread climbs, span"),
        ("riser.*", "fraction", f, "share of a storey a riser takes (small cliff, large slope), span"),
        ("riser_contrast", "ratio", p, "pushes the riser share toward its ends"),
        ("texture_wavelength_m", "m", p, "tread and riser drift wavelength"),
        ("roll_m", "m", n, "gentle roll on the treads"),
        ("roll_wavelength_m", "m", p, "tread roll wavelength"),
        ("plan_warp_m", "m", n, "metre-scale warp of the plan every field is read through (first octave)"),
        ("plan_warp_wavelength_m", "m", p, "plan warp wavelength (first octave)"),
        ("plan_warp_octaves", "count", Range::closed(0.0, 6.0), "plan warp octaves"),
        ("min_tread_m2", "m2", n, "least area of one patch of a terrace level (smaller patches drop a level)"),
        ("max_top_m", "m", p, "highest terraced land"),
        ("spires", "count", Range::closed(0.0, 12.0), "spires per cell on the tallest uplands"),
        ("spire_radius_m.*", "m", p, "spire base radius range"),
        ("spire_rise_m.*", "m", n, "spire rise above its upland's crest, range"),
        ("spire_max_m", "m", p, "highest spire top"),
        ("arch_deck_m", "m", p, "arch deck thickness at the crown"),
        ("arch_width_m", "m", p, "arch deck width across its passage"),
        ("arch_edge_rough_m", "m", n, "how far a deck side's blocks stand in or out"),
        ("arch_span_m.*", "m", p, "arch span range"),
        ("arch_window_m", "m", p, "least clear height under the crown"),
        ("arch_skew_m", "m", n, "furthest a lateral abutment may lie from the centre line's"),
        ("arch_pier_m", "m", n, "pier length where a deck line meets no face"),
        ("arch_cut_m3", "m3", n, "most rock an arch's opening may cut"),
        ("arch_tries", "count", Range::closed(1.0, 16.0), "arch placements kept per cell"),
        ("arch_vault_exponent", "ratio", Range::at_least(1.0), "soffit vault exponent"),
        ("arch_gate_share", "fraction", Range::closed(0.1, 1.0), "angular spacing of the arch's two uplands, share of the even spacing"),
        ("halls", "count", Range::closed(0.0, 16.0), "halls per cell"),
        ("hall_size_m.*", "m", p, "hall width height depth"),
        ("hall_roof_m", "m", n, "rock over a hall roof"),
        ("dry_margin_m", "m", n, "hall floor and arch window floor above the table"),
        ("undercut_m", "m", n, "soft-bed undercut depth"),
        ("undercut_roof_m", "m", n, "rock continuing above a cut cell"),
        ("undercut_above_m", "m", n, "lowest undercut above the table"),
        ("bed_period_m", "m", p, "layer table period"),
        ("soft_bed_share", "fraction", f, "soft share of each layer period"),
        ("bed_warp_m", "m", n, "bed dip and wander amplitude"),
        ("bed_wavelength_m", "m", p, "bed wander wavelength"),
        ("erosion.iterations", "iterations", Range::closed(0.0, 400.0), "weathering iterations"),
        ("erosion.rain", "m per iteration", n, "model rain per column per iteration"),
        ("erosion.capacity", "ratio", n, "sediment carried per unit discharge and slope"),
        ("erosion.erode", "fraction", f, "share of the carrying deficit taken per iteration"),
        ("erosion.deposit", "fraction", f, "share of the excess load dropped per iteration"),
        ("erosion.bedrock_resistance", "ratio", n, "how much slower hard bedrock yields"),
        ("erosion.max_cut_soft_m", "m per iteration", n, "deepest cut per iteration in soft rock"),
        ("erosion.max_cut_hard_m", "m per iteration", n, "deepest cut per iteration in hard rock"),
        ("erosion.repose", "m/m", p, "tangent of the talus angle of repose"),
        ("erosion.repose_sweeps", "sweeps", Range::closed(0.0, 16.0), "repose sweeps per iteration"),
        ("erosion_soft_line", "fraction", f, "hardness at or below which the soft cut cap applies"),
        ("erosion_mantle_m", "m", n, "loose veneer laid before weathering"),
        ("erosion_cap_m", "m", n, "hard caprock at the top of every massif column"),
        ("erosion_cap_hardness", "fraction", f, "caprock hardness"),
        ("erosion_soft_bed_hardness", "fraction", f, "soft bed hardness"),
        ("erosion_rock_hardness", "fraction", f, "hardness of the other rock"),
        ("tarn_radius_m", "m", p, "tarn bowl radius"),
        ("tarn_depth_m", "m", p, "tarn floor under its sill"),
        ("tarn_freeboard_m", "m", n, "the rim's lowest point over the tarn's sill"),
        ("tarn_rim_m", "m", n, "width of the level rim ring round the tarn"),
        ("tarn_relief_m", "m", n, "most the tarn's rim ring may rise over its lowest point"),
        ("tarn_min_height_m", "m", n, "least height of the tarn's sill over the table"),
        ("tarn_search_m", "m", p, "spacing of candidate tarn sites"),
        ("spill_width_m", "m", p, "width of the tarn's spillway and the fall's channel"),
        ("spill_max_m", "m", n, "furthest the lip may lie past the tarn's rim ring"),
        ("fall_reach_m", "m", p, "furthest the water may lie past the lip"),
        ("fall_sheer_run_m", "m", p, "horizontal run the fall's sheerest drop is measured over"),
        ("fall_sheer_weight", "ratio", n, "weight of the sheerest drop in a tarn site's score"),
        ("spill_cost", "per m", n, "tarn site score lost per metre of spillway"),
        ("fall_run_cost", "per m", n, "tarn site score lost per metre from lip to water"),
        ("tarn_feed_m3_per_s", "m3/s", n, "the tarn's own feed out of the aquifer; what tops it falls to the lake"),
        ("aquifer_draw_m", "m", n, "how far under the table the springs may draw the aquifer"),
        ("channel_depth_m", "m", n, "fall channel depth"),
        ("soil_m", "m", n, "soil over open floors"),
        ("soil_level_m", "m", n, "soil over level floors"),
        ("soil_level_reach_m", "m", p, "neighbourhood deciding level ground"),
        ("tidy_passes", "sweeps", Range::closed(0.0, 32.0), "bounded final cleanup"),
    ]
    .into_iter()
    .map(|(key, unit, range, what)| Row::new(format!("world.landform.planned.stack.{key}"), unit, range, what).optional())
    .collect()
}
