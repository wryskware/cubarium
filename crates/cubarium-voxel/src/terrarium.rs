//! The **terrarium**: a designed ring of terraced massifs, built up rather than carved
//! out of relief.
//!
//! Wrysk, 2026-09-22, after `design/handoffs/landscape-generation-rethink-2026-09-22.md`:
//! the concept reference's depth and organic forms, with the terraces and the
//! spaciousness of a fancy cat tree, massed like Kowloon Walled City — a continuous ring
//! with one or two peak spires, busier mids and a densely packed base; mainly open
//! levels, with some chambers; a ring, not a floating island. A separate generator from
//! [`crate::generate`]'s natural relief, not a recipe of it.
//!
//! The **massif** is a designed heightfield. A smooth profile rises from a foot near
//! the glass to a crest at the back wall, tall in some stretches and low in others, and
//! is cut into terraces whose storey height, level offset, tread slope and riser all
//! drift around the ring: a level is never one height all round, a terrace followed
//! round the ring climbs to the next or falls to the last, and a riser is a cliff in one
//! stretch and a ramp in another. One or two needle **spires** rise out of the crest, the
//! first straddling the seam so it frames both edges of the screen. Loose material is
//! laid over it all and [`crate::erosion`] runs: the veneer slides off the risers into
//! talus, channels cut the slopes, soil gathers on the treads.
//!
//! Then the solid work. Two or three **shelves** carry an upper level forward toward the
//! glass, the massif rising on behind them, and a **hall** is opened under each: an open,
//! roofed floor carrying on from the level in front of its mouth, arched across bays
//! between pillars, seen through the glass in section. The first hall has headroom for
//! the tallest trees. One or two **arches** span a saddle along the back wall, a deck from
//! one mass to the next with sky under it.
//!
//! Water: the **lake** is graded into a yard held clear at the massif's foot and stands
//! at the **water level**, which is the water table: the lake is joined to the aquifer
//! through a drain across its floor, so there is no outlet and it rises and falls with the
//! table, and everything open below that line floods with it. The **stream** rises in a
//! pool on a high plateau, the one whose course scores best — how far it falls, how much
//! of it the camera sees, its waterfalls, how far round the ring it runs — and follows a
//! channel cut down to the lake. It is groundwater, the aquifer coming up at the spring,
//! so the weather keeps its own water. The **creek** is cut wide enough to carry it with the
//! water at its banks' top ([`channel_capacity_m3_per_s`]: the virtual pipes' steady law,
//! Manning's over the bed's roughness, so a channel carries by its depth and slope as well as
//! its width), its banks raised as a levee where the ground beside falls away, and a **plunge
//! pool** under a high fall. An **overflow**
//! leaves the pool (or the head of the creek's flattest stretch) over a sill and runs its
//! own low line to the lake: dry at base flow, running when a downpour swells the creek
//! (CREEK, 2026-10-19). The finish applies the
//! two-voxel rule ([`crate::tidy`]), removes anything unsupported and lays soil on every
//! open floor, deep on gentle ground. The report counts **grove sites**: floors with the
//! headroom, crown room and soil the tallest trees need.
//!
//! The camera is [`crate::hollows`]'s: a 30° section through `z = 0`, where a voxel of
//! height hides two of depth. The terracing only ever rises toward the back, a hall is
//! never deeper than one and a half times its height, and an arch stands against the back
//! wall, so floors stay in view by construction rather than by a pass that cuts them down
//! afterwards.
//!
//! **On a torus** (WRAP-TERRAIN, Wrysk 2026-10-23: the scarp, `design/wrap-both-ways-plan-2026-10-23.md`
//! §4.2 option A) the same plan is laid in its own **profile frame**, `z'` from the old glass
//! (`z' = 0`) to the old back wall (`z' = depth - 1`), and the profile's back edge is the
//! **scarp**: the tilt rises to its crest and ends in a cliff whose foot, one row on across
//! the profile's end, is the next lap's lowland at `z' = 0`. The designed parts — massif,
//! spires, shelves, halls, arches, the lake's outline, the creek's course — keep to the frame
//! as they kept to the walls, so nothing designed is laid across the scarp's face. What is not
//! designed runs across it as across any cliff: the noise is periodic in both axes
//! ([`Plane`]), erosion's flow, flood and talus wrap (`Heightfield::wrap_z`), and so do the
//! tidy, the support pass, the soil and the grove count. The finished frame is then rolled by
//! [`scarp_row`] in `z`, so the scarp stands in the middle of the array and the array's own
//! `z` seam runs through the lowland, where nothing is discontinuous. The creek may cross both
//! seams of the array; the camera terms (what the fixed view sees) drop, a torus being free
//! camera only (Wrysk 2026-10-23).

use serde::{Deserialize, Serialize};

use crate::generate::{Budget, Heightfield, LakeDatum, repair_isolated};
use crate::noise::{Plane, ring_cells, ring_noise, smoothstep};
use crate::recipe::{Erosion, Water};
use cubarium_rules::water::pipes;
use crate::{Config, Material, World};

/// What a terrarium is built from, in metres unless said otherwise. Ranges are
/// `[least, most]`, drawn per part from the world's seed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Terrarium {
    /// Ground at the front glass, metres above `y = 0`.
    pub ground_m: f64,
    /// How far the ground climbs from the glass to the back wall.
    pub ground_rise_m: f64,
    /// Gentle relief on the ground, either way.
    pub ground_relief_m: f64,
    /// How steeply the ground climbs away from the lake around the ring, metres per
    /// metre, so everything that lands on it drains to the lake.
    pub ground_fall: f64,
    /// Depth occupied by the original rear massif, metres. Extra depth becomes
    /// foreground lowland; zero uses the whole depth (the small terrarium).
    pub massif_depth_m: f64,
    /// Fall from the massif's ground to the new front plain, metres.
    pub lowland_rise_m: f64,
    /// Height of rolling hills above the new lowland, metres.
    pub lowland_relief_m: f64,
    /// Wavelength of the lowland hills around the ring, metres.
    pub lowland_wavelength_m: f64,
    /// Front share of the added depth kept as plain, dimensionless `0..1`.
    pub lowland_plain_share: f64,
    /// Reach of the transition from lowland into the massif's foot, metres.
    pub lowland_blend_m: f64,
    /// Soil on every open floor.
    pub soil_m: f64,
    /// Loose material laid over the massif before erosion, which moves it.
    pub mantle_m: f64,
    /// The crest's height above the foot, at the back wall: its lowest and tallest
    /// stretches.
    pub crest_m: [f64; 2],
    /// How long a tall or low stretch of crest is.
    pub crest_wavelength_m: f64,
    /// Where the profile leaves the ground, as a share of the depth: negative reaches past
    /// the front glass, so the lower terraces meet it in section.
    pub foot: [f64; 2],
    /// How long a stretch of foot reaching forward or held back is.
    pub foot_wavelength_m: f64,
    /// The profile's shape from foot to crest: `1` is straight, more keeps the low
    /// terraces deep and crowds the high ones at the back.
    pub profile: f64,
    /// Storey height, from one terrace to the next: its range around the ring.
    pub storey_m: [f64; 2],
    /// How long a stretch of one storey height is.
    pub storey_wavelength_m: f64,
    /// How far the levels drift up and down around the ring, in storeys either way.
    /// Past half a storey a terrace followed round the ring meets the next one up.
    pub drift: f64,
    /// How long one rise or fall of the drift is.
    pub drift_wavelength_m: f64,
    /// How much of a storey a tread climbs across its depth: `0` is flat.
    pub tread: [f64; 2],
    /// How much of a storey a riser takes: small is a cliff, large a ramp.
    pub riser: [f64; 2],
    /// How long a stretch of one tread and riser character is.
    pub texture_wavelength_m: f64,
    /// Gentle roll on the treads, either way.
    pub roll_m: f64,
    pub roll_wavelength_m: f64,
    /// Hardness of the massif's rock for erosion, `0..=1`.
    pub hardness: f64,
    /// The erosion run over the designed terrain.
    pub erosion: Erosion,
    /// Thickness of the rock left over a hall.
    pub slab_m: f64,
    /// The ring length, metres, that the per-ring counts (spires, shelves, arches), the
    /// lake's length and the spires' spacing are written for. A longer or shorter ring
    /// scales them by its circumference over this, so the features keep their density;
    /// zero takes them as written whatever the ring.
    pub ring_m: f64,
    /// How many shelves reach out toward the glass over a hall: an upper level carried
    /// forward over an open, roofed floor, seen through the glass in section.
    pub shelves: [u32; 2],
    /// A shelf's length around the ring.
    pub shelf_m: [f64; 2],
    /// Headroom in a hall. The first takes the most: a grove floor for the tallest trees.
    pub hall_m: [f64; 2],
    /// Where a shelf's edge stands, as a share of the depth from the glass.
    pub shelf_front: [f64; 2],
    /// The widest a hall spans without a pillar.
    pub hall_span_m: f64,
    /// Width of a pillar in a hall.
    pub pillar_m: [f64; 2],
    /// How many arches span a saddle along the back wall, sky under them.
    pub arches: [u32; 2],
    /// An arch's span, abutment to abutment.
    pub arch_span_m: [f64; 2],
    /// Thickness of an arch's deck at its crown.
    pub arch_m: f64,
    /// How far an arch's deck reaches from the back wall toward the glass.
    pub arch_depth_m: [f64; 2],
    /// The least clear height under an arch's crown.
    pub arch_window_m: f64,
    /// What a grove site for the tallest trees needs: clear headroom, room for a crown
    /// of this radius from half that height up, and soil this deep. Level floors that
    /// wide gather soil that deep. Measured, not forced.
    pub grove_headroom_m: f64,
    pub grove_radius_m: f64,
    pub grove_soil_m: f64,
    /// How many spires rise from the crest. The first straddles the seam.
    pub spires: [u32; 2],
    /// Top of a spire.
    pub spire_top_m: [f64; 2],
    /// A spire's radius near its foot.
    pub spire_radius_m: [f64; 2],
    /// Radius of every rounded edge.
    pub edge_m: f64,
    /// How far a gentle warp of the plan moves the terraces' edges.
    pub warp_m: f64,
    /// Wavelength of the warp.
    pub warp_wavelength_m: f64,
    /// Length of the lake around the ring.
    pub lake_m: [f64; 2],
    /// Depth of the lake's middle below the ground.
    pub lake_depth_m: f64,
    /// The lake's outline in plan. Its middle line wanders across the ring by up to
    /// `lake_meander_m` (metres, either way) and its half-width swells and narrows by up to
    /// `lake_width_waver` (a share of half its length), both over `lake_wavelength_m`
    /// (metres) from the glass to the back; the shore itself wavers by up to
    /// `lake_shore_m` (metres) over `lake_shore_wavelength_m` (metres). Through an added
    /// lowland the lake opens into a bay: its half-width grows by up to `lake_bay` (a
    /// share) halfway between the glass and the massif. The bed's depth follows the
    /// distance to the shore.
    pub lake_meander_m: f64,
    pub lake_width_waver: f64,
    /// The outline's mean half-width, as a share of half the lake's drawn length: a
    /// little over one makes up for the water its rounded shore and end give back.
    pub lake_width_share: f64,
    pub lake_wavelength_m: f64,
    pub lake_shore_m: f64,
    pub lake_shore_wavelength_m: f64,
    pub lake_bay: f64,
    /// The banks: ground beside the lake is graded down toward the water, climbing
    /// `lake_bank_slope` voxels per voxel away from the shore, out to `lake_bank_m`
    /// (metres) from it.
    pub lake_bank_slope: f64,
    pub lake_bank_m: f64,
    /// The marsh round the lake, graded from the water's surface, not from the ground, so
    /// it stays at a reed's depths however high the water stands. Inside the shore a
    /// **shelf** `lake_shelf_m` (metres) wide: its bed lies one voxel under the water at the
    /// shore and falls evenly to `lake_shelf_depth_m` (metres under the water) at its
    /// lakeward edge, where the bed drops to the lake's own depth. Outside the shore **wet
    /// flats** `lake_flat_m` (metres) wide, graded down to the water's surface (soaked, no
    /// standing water) before the bank climbs. Zero widths leave no shelf or no flats.
    pub lake_shelf_m: f64,
    pub lake_shelf_depth_m: f64,
    pub lake_flat_m: f64,
    /// The lake's size as one generation scalar, dimensionless: `1` is the lake as written.
    /// It multiplies the lake's length round the ring (`lake_m`, and with it its width),
    /// its bay (`lake_bay`), its meander (`lake_meander_m`), its depth (`lake_depth_m`, held
    /// short of the bedrock floor) and its marsh (`lake_shelf_m`, `lake_flat_m`). It does
    /// not raise `water_level_m`: that is the world's water table, which soaks every soil
    /// below it and floods every hollow, not a shape of the lake.
    pub lake_scale: f64,
    /// How far from its back end, metres, the lake starts to shoal: the end rounds off
    /// short of the massif's foot.
    pub lake_end_m: f64,
    /// Keep the lake's whole reach, its graded banks included, clear of the ring's seam
    /// (column 0), so a flat screen that cuts the ring there shows one lake, not a half at
    /// each edge. Off by default: the lake goes where the crest picks it, seam or not.
    pub lake_clear_of_seam: bool,
    /// Where the water stands, above the ground the lake is graded into. It is the water
    /// table: the lake is joined to the aquifer through a drain in its floor and rises and
    /// falls with it, and everything open below this line floods with the lake. Soil below
    /// it is saturated, so a grove wants its roots above it.
    pub water_level_m: f64,
    /// How deep the yard held clear for the lake is, as a share of the depth.
    pub yard: f64,
    /// A pool's radius around the ring.
    pub pool_m: [f64; 2],
    /// A pool's depth.
    pub pool_depth_m: f64,
    /// The stream's bed: how wide its trough is bank to bank and how deep under the
    /// ground it runs, graded into the worn heightfield with even banks.
    pub stream_width_m: f64,
    pub stream_depth_m: f64,
    /// **The creek sized from its flow** (CREEK, 2026-10-19; under the pipes, CREEK-PIPES
    /// 2026-10-21). A channel in this world's water carries, per column of its width, the
    /// virtual pipes' steady discharge: Manning's `h^(5/3) √S / n` over the bed's roughness,
    /// held back by the momentum damping where it is deep ([`channel_capacity_m3_per_s`]). The
    /// flood bed is sized to carry the stream at `1 + storm_stream_gain · creek_flood_share` of
    /// its base rate (the downpour swell, the rest left to the overflow) with the water at its
    /// banks' top (`creek_freeboard_m` over the thalweg, so `creek_freeboard_m −
    /// creek_thalweg_m` over the flood bed's edge), over the flattest `creek_slope_window_m` of
    /// its course, never assuming a slope under `creek_slope_floor` voxels per column,
    /// `stream_width_m` at the least and `creek_width_max_m` at the most.
    pub creek_flood_share: f64,
    pub creek_slope_window_m: f64,
    pub creek_slope_floor: f64,
    pub creek_width_max_m: f64,
    /// Metres of flat bed cut below the overflow inlet to the lowest reach in that span,
    /// giving its backwater room to reach a whole-voxel crest within the width limits.
    /// Zero retains the unaligned section; a fixed-width section retains its old grade.
    pub creek_inlet_apron_m: f64,
    /// The creek's section: the low-water thalweg sits `creek_thalweg_m` under the edge of
    /// the flood bed; the banks climb over `creek_bank_m` from there to stand at least
    /// `creek_freeboard_m` over the bed on both sides, raised as a **levee** where the
    /// ground beside falls away: its outer face spreads `levee_run` columns per voxel it
    /// stands, and it stands at most `levee_max_m` over the ground (more is a cliff beside
    /// a fall, left alone).
    pub creek_thalweg_m: f64,
    pub creek_bank_m: f64,
    pub creek_freeboard_m: f64,
    pub levee_run: f64,
    pub levee_max_m: f64,
    /// **Plunge pools**: a fall at least `plunge_fall_m` high gets a bowl at its foot,
    /// `plunge_m` round and `plunge_depth_m` deep, so the water it drops lands in a pool
    /// rather than splashing out over the floor.
    pub plunge_fall_m: f64,
    pub plunge_m: f64,
    pub plunge_depth_m: f64,
    /// **The overflow**: a second channel from the creek to the lake that runs only when the
    /// creek exceeds its design-flood water level at the inlet — the plunge pool under the
    /// highest fall, or else the head of the creek's flattest stretch within
    /// `overflow_inlet_share` of its course, where a swell backs up first. Its trough is
    /// `overflow_width_m` wide and `overflow_depth_m` deep; its route keeps at least
    /// `overflow_clear_m` from the creek and pays `overflow_near_cost` per column nearer.
    /// `overflow = false` cuts none.
    pub overflow: bool,
    /// Extra metres above the design flood's surface at the inlet (worked up from the lake by
    /// the pipes' steady law) before spilling, rounded upward to the next voxel boundary. Zero
    /// uses the design flood alone.
    #[serde(alias = "overflow_sill_m")]
    pub overflow_margin_m: f64,
    pub overflow_inlet_share: [f64; 2],
    pub overflow_width_m: f64,
    pub overflow_depth_m: f64,
    pub overflow_clear_m: f64,
    pub overflow_near_cost: f64,
    /// **The other way round**: with `overflow_other_way` the overflow leaves its inlet on
    /// the side away from the creek's run to the lake and goes round the ring the other way,
    /// to the lake's far shore (or the nearest lake that way). It never enters the arc of
    /// the ring the creek runs down below the inlet (and `overflow_clear_m` past it) and,
    /// past the inlet's collar, never comes within `overflow_clear_m` of the creek. Where
    /// that way is blocked, or longer than `overflow_far_max` times the creek's own course
    /// below the inlet, it falls back to the route beside the creek
    /// ([`TerrariumReport::overflow_fallback`] says why).
    pub overflow_other_way: bool,
    pub overflow_far_max: f64,
    /// How the parts are drawn: the numbers `build` once hard-coded. Wavelength of the
    /// ground's gentle relief, metres.
    pub ground_relief_wavelength_m: f64,
    /// The contrast of the crest's and the riser's fields (1: plain; above 1 pushes them
    /// toward their ends).
    pub crest_contrast: f64,
    pub riser_contrast: f64,
    /// A spire's shape: how much its depth axis is squashed, how many radii its flared
    /// foot reaches, the exponent of its tip, how far apart two stand (a share of the
    /// ring), how many radii it keeps clear of the lake, and how many radii it stands in
    /// from the back wall.
    pub spire_squash: f64,
    pub spire_flare: f64,
    pub spire_tip_exponent: f64,
    pub spire_spacing_share: f64,
    pub spire_lake_clearance: f64,
    pub spire_back_radii: f64,
    /// The lake is placed among this share of the ring's columns whose crest is nearest
    /// middling, and the yard cleared in front of it blends back over this many voxels
    /// beyond the lake's half-length.
    pub lake_pick_share: f64,
    pub yard_blend_voxels: u32,
    /// Shelves: the gap between two and the clearance from the lake, metres; the most a
    /// shelf's top tilts per column, voxels; the reach over which the massif blends up to
    /// a shelf, metres; how much of a storey the massif rises on behind it; the extra
    /// headroom the first hall is given over the grove's, metres; how much a shelf rises
    /// toward the back per voxel of depth; and the exponent of its rounded tongue.
    pub shelf_gap_m: f64,
    pub shelf_lake_clear_m: f64,
    pub shelf_tilt: f64,
    pub shelf_blend_m: f64,
    pub shelf_storey_share: f64,
    pub first_hall_extra_m: f64,
    pub shelf_rise: f64,
    pub shelf_edge_exponent: f64,
    /// The hardness below which the erosion run treats rock as soft (`0..=1`).
    pub erosion_soft_hardness: f64,
    /// Halls: how much of the headroom a bay's arch takes, how many voxels a wall flares
    /// into the floor, how deep a hall goes in headrooms, how much its floor rises per
    /// voxel of depth, and how much of the headroom the back wall rounds over.
    pub hall_arch_share: f64,
    pub hall_foot_flare: f64,
    pub hall_depth_factor: f64,
    pub hall_floor_rise: f64,
    pub hall_back_round: f64,
    /// Arches: the gap between two, metres; the range of a vault's exponent (round, flat
    /// or pointed); the range a deck humps or sags by, voxels; the waver of the underside
    /// and of the deck's widening, voxels; and how much the deck widens into its
    /// abutments, voxels.
    pub arch_gap_m: f64,
    pub arch_vault_exponent: [f64; 2],
    pub arch_hump: [f64; 2],
    pub arch_waver: f64,
    pub arch_widen: f64,
    pub arch_widen_waver: f64,
    /// The river: what a route pays per voxel it climbs, per voxel it drops over a lip,
    /// and per voxel the ground beside it falls away; what a spring scores per visible
    /// column and loses per voxel climbed; how much its bed falls per column (voxels); and
    /// the columns between its extra one-voxel falls.
    pub river_climb_cost: f64,
    pub river_fall_cost: f64,
    pub river_side_cost: f64,
    pub river_visible_weight: f64,
    pub river_climb_weight: f64,
    pub river_bed_slope: f64,
    pub river_drop_every: u32,
    /// The water it starts with and the weather after, as a staged recipe states it.
    pub water: Water,
}

impl Default for Terrarium {
    fn default() -> Terrarium {
        Terrarium::SMALL
    }
}

impl Terrarium {
    /// The panel's ring: 160 x 72 x 24 at 0.125 m, 20 m around, 9 m tall, 3 m deep.
    pub const SMALL: Terrarium = Terrarium {
        ground_m: 1.0,
        ground_rise_m: 0.25,
        ground_relief_m: 0.0625,
        ground_fall: 0.08,
        massif_depth_m: 0.0,
        lowland_rise_m: 0.25,
        lowland_relief_m: 0.25,
        lowland_wavelength_m: 4.0,
        lowland_plain_share: 0.3,
        lowland_blend_m: 1.25,
        soil_m: 0.25,
        mantle_m: 0.25,
        crest_m: [1.5, 6.5],
        crest_wavelength_m: 6.0,
        foot: [-0.3, 0.3],
        foot_wavelength_m: 5.0,
        profile: 1.0,
        storey_m: [2.0, 2.75],
        storey_wavelength_m: 8.0,
        drift: 0.6,
        drift_wavelength_m: 8.0,
        tread: [0.0, 0.2],
        riser: [0.02, 0.3],
        texture_wavelength_m: 5.0,
        roll_m: 0.125,
        roll_wavelength_m: 2.5,
        hardness: 0.6,
        erosion: Erosion::SMALL,
        slab_m: 0.75,
        ring_m: 20.0,
        shelves: [2, 3],
        shelf_m: [3.0, 6.0],
        hall_m: [1.5, 2.75],
        shelf_front: [0.0, 0.15],
        hall_span_m: 3.0,
        pillar_m: [0.75, 1.25],
        arches: [1, 2],
        arch_span_m: [2.0, 6.0],
        arch_m: 0.5,
        arch_depth_m: [0.75, 1.0],
        arch_window_m: 0.5,
        grove_headroom_m: 4.0,
        grove_radius_m: 1.0,
        grove_soil_m: 0.75,
        spires: [1, 2],
        spire_top_m: [7.25, 8.0],
        spire_radius_m: [0.5, 0.75],
        edge_m: 0.25,
        warp_m: 0.375,
        warp_wavelength_m: 3.0,
        lake_m: [3.0, 4.5],
        water_level_m: 0.25,
        lake_depth_m: 0.375,
        lake_meander_m: 0.25,
        lake_width_waver: 0.2,
        lake_width_share: 1.1,
        lake_wavelength_m: 2.5,
        lake_shore_m: 0.125,
        lake_shore_wavelength_m: 0.75,
        lake_bay: 0.5,
        lake_bank_slope: 0.5,
        lake_bank_m: 0.5,
        lake_shelf_m: 0.5,
        lake_shelf_depth_m: 0.25,
        lake_flat_m: 0.25,
        lake_scale: 1.0,
        lake_end_m: 0.25,
        lake_clear_of_seam: false,
        yard: 0.35,
        pool_m: [0.5, 0.875],
        pool_depth_m: 0.25,
        stream_width_m: 0.75,
        stream_depth_m: 0.25,
        creek_flood_share: 0.5,
        creek_slope_window_m: 3.0,
        creek_slope_floor: 0.05,
        creek_width_max_m: 0.75,
        creek_inlet_apron_m: 2.0,
        creek_thalweg_m: 0.125,
        creek_bank_m: 0.25,
        creek_freeboard_m: 0.375,
        levee_run: 1.5,
        levee_max_m: 0.375,
        plunge_fall_m: 1.0,
        plunge_m: 0.375,
        plunge_depth_m: 0.25,
        overflow: true,
        overflow_margin_m: 0.0,
        overflow_inlet_share: [0.15, 0.75],
        overflow_width_m: 0.5,
        overflow_depth_m: 0.25,
        overflow_clear_m: 1.0,
        overflow_near_cost: 4.0,
        overflow_other_way: true,
        overflow_far_max: 3.0,
        ground_relief_wavelength_m: 3.0,
        crest_contrast: 1.6,
        riser_contrast: 1.3,
        spire_squash: 0.85,
        spire_flare: 1.6,
        spire_tip_exponent: 0.7,
        spire_spacing_share: 0.25,
        spire_lake_clearance: 4.0,
        spire_back_radii: 1.6,
        lake_pick_share: 0.125,
        yard_blend_voxels: 8,
        shelf_gap_m: 1.0,
        shelf_lake_clear_m: 1.0,
        shelf_tilt: 0.1,
        shelf_blend_m: 1.5,
        shelf_storey_share: 0.75,
        first_hall_extra_m: 0.5,
        shelf_rise: 0.08,
        shelf_edge_exponent: 1.5,
        erosion_soft_hardness: 0.45,
        hall_arch_share: 0.35,
        hall_foot_flare: 3.0,
        hall_depth_factor: 1.5,
        hall_floor_rise: 0.1,
        hall_back_round: 0.4,
        arch_gap_m: 1.0,
        arch_vault_exponent: [1.7, 2.8],
        arch_hump: [-1.0, 2.5],
        arch_waver: 1.5,
        arch_widen: 2.0,
        arch_widen_waver: 1.2,
        river_climb_cost: 30.0,
        river_fall_cost: 1.0,
        river_side_cost: 6.0,
        river_visible_weight: 0.3,
        river_climb_weight: 3.0,
        river_bed_slope: 0.2,
        river_drop_every: 5,
        water: Water {
            // The stream no longer returns the sky's water, so the rain must; the climate
            // decides when (`[world.climate]`). A small sky: the level is set by the
            // ground, not by what is aloft.
            // Evaporation well under the rain rate, so a shower reaches the ground rather
            // than lifting straight back off the films it wets. It no longer has to power
            // the stream, only the weather.
            evaporation_m_per_s: 1.0e-5,
            atmosphere_fraction: 0.02,
            // Groundwater now, so its size is for the eye and costs the weather nothing.
            reentry_m3_per_s: 1.6e-3,
            reentry_from_aquifer: true,
            lake_drain_m2_per_s: 0.2,
            min_lake_m2: 2.0,
            lake_depth_m: 0.375,
            ..Water::SMALL
        },
    };

    /// The desktop ring: 256 x 128 x 48 at 0.125 m, 32 m around, 16 m tall, 6 m deep.
    pub const DESK: Terrarium = Terrarium {
        ground_m: 1.25,
        ground_rise_m: 0.5,
        ground_relief_m: 0.0625,
        ground_fall: 0.06,
        massif_depth_m: 6.0,
        lowland_rise_m: 0.5,
        lowland_relief_m: 0.375,
        lowland_wavelength_m: 5.0,
        lowland_plain_share: 0.3,
        lowland_blend_m: 1.25,
        soil_m: 0.25,
        mantle_m: 0.375,
        crest_m: [2.5, 12.5],
        crest_wavelength_m: 9.0,
        foot: [-0.25, 0.3],
        foot_wavelength_m: 7.0,
        profile: 1.0,
        storey_m: [2.75, 3.5],
        storey_wavelength_m: 10.0,
        drift: 0.6,
        drift_wavelength_m: 10.0,
        tread: [0.0, 0.2],
        riser: [0.02, 0.3],
        texture_wavelength_m: 7.0,
        roll_m: 0.25,
        roll_wavelength_m: 3.5,
        hardness: 0.6,
        erosion: Erosion::DEFAULT,
        slab_m: 1.0,
        ring_m: 32.0,
        shelves: [3, 4],
        shelf_m: [4.0, 8.0],
        hall_m: [2.0, 3.5],
        shelf_front: [0.0, 0.2],
        hall_span_m: 4.0,
        pillar_m: [1.0, 1.5],
        arches: [1, 2],
        arch_span_m: [3.0, 9.0],
        arch_m: 0.75,
        arch_depth_m: [1.0, 1.5],
        arch_window_m: 0.75,
        grove_headroom_m: 4.0,
        grove_radius_m: 1.0,
        grove_soil_m: 0.75,
        spires: [1, 2],
        spire_top_m: [13.0, 14.5],
        spire_radius_m: [0.75, 1.1],
        edge_m: 0.375,
        warp_m: 0.5,
        warp_wavelength_m: 4.0,
        lake_m: [4.0, 6.0],
        water_level_m: 0.375,
        lake_depth_m: 0.5,
        lake_meander_m: 0.375,
        lake_width_waver: 0.2,
        lake_width_share: 1.1,
        lake_wavelength_m: 3.5,
        lake_shore_m: 0.25,
        lake_shore_wavelength_m: 1.25,
        lake_bay: 0.5,
        lake_bank_slope: 0.5,
        lake_bank_m: 0.75,
        // The swamp margin (Wrysk 2026-10-07, "did your lake change wipe out the shallow
        // swamp areas?"): a metre of reed shelf down to 0.375 m (the siphonreed stands in
        // 0.1-0.5 m) and half a metre of wet flat.
        lake_shelf_m: 1.0,
        lake_shelf_depth_m: 0.375,
        lake_flat_m: 0.5,
        lake_scale: 1.0,
        lake_end_m: 0.25,
        lake_clear_of_seam: false,
        yard: 0.32,
        pool_m: [0.75, 1.25],
        pool_depth_m: 0.375,
        // The least the creek's flood bed is cut, bank foot to bank foot: its flow sizes it
        // from here (`creek_flood_share`; CREEK, 2026-10-19, was a 1 m V).
        stream_width_m: 0.375,
        // Three voxels under the ground (was two): the creek's banks stand over the
        // downpour's backwater, not a voxel over the base flow (CREEK, 2026-10-19).
        stream_depth_m: 0.375,
        creek_flood_share: 0.5,
        creek_slope_window_m: 4.0,
        creek_slope_floor: 0.05,
        creek_width_max_m: 1.0,
        creek_inlet_apron_m: 2.0,
        creek_thalweg_m: 0.125,
        creek_bank_m: 0.25,
        creek_freeboard_m: 0.375,
        levee_run: 1.5,
        levee_max_m: 0.375,
        plunge_fall_m: 1.0,
        plunge_m: 0.5,
        plunge_depth_m: 0.25,
        overflow: true,
        overflow_margin_m: 0.0,
        overflow_inlet_share: [0.15, 0.75],
        overflow_width_m: 0.625,
        overflow_depth_m: 0.25,
        overflow_clear_m: 1.25,
        overflow_near_cost: 4.0,
        overflow_other_way: true,
        overflow_far_max: 3.0,
        ground_relief_wavelength_m: 3.0,
        crest_contrast: 1.6,
        riser_contrast: 1.3,
        spire_squash: 0.85,
        spire_flare: 1.6,
        spire_tip_exponent: 0.7,
        spire_spacing_share: 0.25,
        spire_lake_clearance: 4.0,
        spire_back_radii: 1.6,
        lake_pick_share: 0.125,
        yard_blend_voxels: 8,
        shelf_gap_m: 1.0,
        shelf_lake_clear_m: 1.0,
        shelf_tilt: 0.1,
        shelf_blend_m: 1.5,
        shelf_storey_share: 0.75,
        first_hall_extra_m: 0.5,
        shelf_rise: 0.08,
        shelf_edge_exponent: 1.5,
        erosion_soft_hardness: 0.45,
        hall_arch_share: 0.35,
        hall_foot_flare: 3.0,
        hall_depth_factor: 1.5,
        hall_floor_rise: 0.1,
        hall_back_round: 0.4,
        arch_gap_m: 1.0,
        arch_vault_exponent: [1.7, 2.8],
        arch_hump: [-1.0, 2.5],
        arch_waver: 1.5,
        arch_widen: 2.0,
        arch_widen_waver: 1.2,
        river_climb_cost: 30.0,
        river_fall_cost: 1.0,
        river_side_cost: 6.0,
        river_visible_weight: 0.3,
        river_climb_weight: 3.0,
        river_bed_slope: 0.2,
        river_drop_every: 5,
        water: Water {
            // The stream no longer returns the sky's water, so the rain must; the climate
            // decides when (`[world.climate]`). A small sky: the level is set by the
            // ground, not by what is aloft.
            // Evaporation well under the rain rate, so a shower reaches the ground rather
            // than lifting straight back off the films it wets. It no longer has to power
            // the stream, only the weather.
            evaporation_m_per_s: 1.0e-5,
            atmosphere_fraction: 0.02,
            // Groundwater now, so its size is for the eye and costs the weather nothing.
            reentry_m3_per_s: 8.0e-3,
            reentry_from_aquifer: true,
            lake_drain_m2_per_s: 0.8,
            min_lake_m2: 3.0,
            lake_depth_m: 0.5,
            ..Water::DEFAULT
        },
    };

    /// The shipped terrariums by `[world.landform] preset` name.
    pub const PRESETS: [(&'static str, Terrarium); 2] = [
        ("terrarium-small", Terrarium::SMALL),
        ("terrarium", Terrarium::DESK),
    ];

    /// A shipped terrarium by name.
    pub fn preset(name: &str) -> Option<Terrarium> {
        Terrarium::PRESETS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, t)| *t)
    }

    /// This terrarium with [`Terrarium::lake_scale`] applied to the lake's own fields and
    /// set back to one: what the build draws from.
    pub fn lake_scaled(&self) -> Terrarium {
        let k = self.lake_scale;
        Terrarium {
            lake_m: [self.lake_m[0] * k, self.lake_m[1] * k],
            lake_depth_m: self.lake_depth_m * k,
            lake_bay: self.lake_bay * k,
            lake_meander_m: self.lake_meander_m * k,
            lake_shelf_m: self.lake_shelf_m * k,
            lake_flat_m: self.lake_flat_m * k,
            lake_scale: 1.0,
            ..*self
        }
    }

    pub fn validate(&self) -> anyhow::Result<()> {
        let ranges = [
            ("crest_m", self.crest_m),
            ("storey_m", self.storey_m),
            ("shelf_m", self.shelf_m),
            ("hall_m", self.hall_m),
            ("pillar_m", self.pillar_m),
            ("arch_span_m", self.arch_span_m),
            ("arch_depth_m", self.arch_depth_m),
            ("spire_top_m", self.spire_top_m),
            ("spire_radius_m", self.spire_radius_m),
            ("lake_m", self.lake_m),
            ("pool_m", self.pool_m),
        ];
        for (name, [lo, hi]) in ranges {
            anyhow::ensure!(
                lo.is_finite() && hi.is_finite() && lo > 0.0 && lo <= hi,
                "terrarium.{name} must be a positive [least, most], not [{lo}, {hi}]"
            );
        }
        for (name, [lo, hi]) in [("tread", self.tread), ("riser", self.riser)] {
            anyhow::ensure!(
                (0.0..=1.0).contains(&lo) && (0.0..=1.0).contains(&hi) && lo <= hi,
                "terrarium.{name} is a [least, most] share of a storey, not [{lo}, {hi}]"
            );
        }
        anyhow::ensure!(
            self.foot[0] <= self.foot[1] && self.foot[1] < 1.0 && self.yard < 1.0,
            "terrarium: foot and yard are shares of the depth, foot [least, most]"
        );
        for (name, v) in [
            ("profile", self.profile),
            ("crest_wavelength_m", self.crest_wavelength_m),
            ("foot_wavelength_m", self.foot_wavelength_m),
            ("storey_wavelength_m", self.storey_wavelength_m),
            ("drift_wavelength_m", self.drift_wavelength_m),
            ("texture_wavelength_m", self.texture_wavelength_m),
            ("roll_wavelength_m", self.roll_wavelength_m),
            ("warp_wavelength_m", self.warp_wavelength_m),
            ("stream_width_m", self.stream_width_m),
            ("stream_depth_m", self.stream_depth_m),
            ("creek_slope_window_m", self.creek_slope_window_m),
            ("creek_slope_floor", self.creek_slope_floor),
            ("creek_width_max_m", self.creek_width_max_m),
            ("creek_inlet_apron_m", self.creek_inlet_apron_m),
            ("creek_bank_m", self.creek_bank_m),
            ("levee_run", self.levee_run),
            ("plunge_fall_m", self.plunge_fall_m),
            ("plunge_m", self.plunge_m),
            ("overflow_width_m", self.overflow_width_m),
            ("overflow_depth_m", self.overflow_depth_m),
            ("overflow_far_max", self.overflow_far_max),
            ("lowland_wavelength_m", self.lowland_wavelength_m),
            ("lowland_blend_m", self.lowland_blend_m),
            ("lake_wavelength_m", self.lake_wavelength_m),
            ("lake_width_share", self.lake_width_share),
            ("lake_shore_wavelength_m", self.lake_shore_wavelength_m),
            ("lake_scale", self.lake_scale),
        ] {
            anyhow::ensure!(v > 0.0 && v.is_finite(), "terrarium.{name} must be positive");
        }
        for (name, v) in [
            ("massif_depth_m", self.massif_depth_m),
            ("lowland_rise_m", self.lowland_rise_m),
            ("lowland_relief_m", self.lowland_relief_m),
            ("lake_meander_m", self.lake_meander_m),
            ("lake_shore_m", self.lake_shore_m),
            ("lake_bay", self.lake_bay),
            ("lake_bank_slope", self.lake_bank_slope),
            ("lake_bank_m", self.lake_bank_m),
            ("lake_shelf_m", self.lake_shelf_m),
            ("lake_shelf_depth_m", self.lake_shelf_depth_m),
            ("lake_flat_m", self.lake_flat_m),
            ("lake_end_m", self.lake_end_m),
            ("ring_m", self.ring_m),
            ("creek_flood_share", self.creek_flood_share),
            ("creek_thalweg_m", self.creek_thalweg_m),
            ("creek_freeboard_m", self.creek_freeboard_m),
            ("levee_max_m", self.levee_max_m),
            ("plunge_depth_m", self.plunge_depth_m),
            ("overflow_margin_m", self.overflow_margin_m),
            ("overflow_clear_m", self.overflow_clear_m),
            ("overflow_near_cost", self.overflow_near_cost),
        ] {
            anyhow::ensure!(
                v >= 0.0 && v.is_finite(),
                "terrarium.{name} must be nonnegative"
            );
        }
        anyhow::ensure!(
            (0.0..=1.0).contains(&self.overflow_inlet_share[0])
                && self.overflow_inlet_share[0] <= self.overflow_inlet_share[1]
                && self.overflow_inlet_share[1] <= 1.0,
            "terrarium.overflow_inlet_share is a [least, most] share of the creek's course"
        );
        anyhow::ensure!(
            (0.0..1.0).contains(&self.lake_width_waver),
            "terrarium.lake_width_waver must be in 0..1"
        );
        anyhow::ensure!(
            (0.0..1.0).contains(&self.lowland_plain_share),
            "terrarium.lowland_plain_share must be in 0..1"
        );
        for (name, [lo, hi]) in [("spires", self.spires), ("shelves", self.shelves), ("arches", self.arches)] {
            anyhow::ensure!(lo <= hi, "terrarium.{name} is [least, most]");
        }
        anyhow::ensure!(
            (0.0..1.0).contains(&self.shelf_front[0]) && self.shelf_front[0] <= self.shelf_front[1] && self.shelf_front[1] < 1.0,
            "terrarium.shelf_front is a [least, most] share of the depth"
        );
        self.water.validate()
    }
}

/// What one terrarium build made. Diagnostics, and the founding's seed gate reads its
/// stream, halls and grove sites (`Water::{min_stream_m, min_halls, min_groves}`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub spires: usize,
    /// Cubic metres of rock and loose material erosion moved.
    pub eroded_m3: u64,
    /// Halls opened under shelves, and the voxels carved out of them.
    pub halls: usize,
    pub carved: usize,
    pub arches: usize,
    /// Grove sites for the tallest trees (headroom, crown room, soil; crowns apart), and
    /// the floor area any one could stand on.
    pub groves: usize,
    pub grove_m2: u32,
    pub pools: usize,
    /// The stream: its length from the spring to the lake, and how far it falls.
    pub river_m: f64,
    pub river_drop_m: f64,
    /// The stream's course, spring first, as `(x, z)` columns.
    pub river: Vec<(u32, u32)>,
    /// The overflow channel's course, from where it leaves the creek to the lake, as
    /// `(x, z)` columns; empty when none was cut.
    pub overflow: Vec<(u32, u32)>,
    /// Why the overflow runs beside the creek rather than the other way round the ring
    /// ([`Terrarium::overflow_other_way`]); `None` when it went the other way or was not
    /// asked to.
    pub overflow_fallback: Option<&'static str>,
    /// The creek's flood bed as sized from its flow, metres bank foot to bank foot, and the
    /// plunge pools cut under its falls.
    pub creek_width_m: f64,
    /// The flattest fall the sizing read along the course, voxels per column.
    pub creek_slope: f64,
    pub plunges: usize,
    /// What the two-voxel rule changed.
    pub tidied: crate::tidy::Thin,
    /// Solid cells with no path to the floor, removed.
    pub unsupported: usize,
    pub lake: LakeDatum,
}

const STREAM: u64 = 0x_5445_5252_4152_4955;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        crate::mix(self.0)
    }
    fn unit(&mut self) -> f64 {
        crate::unit_from_bits(self.next_u64())
    }
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    /// Uniform in `lo..=hi`.
    fn int(&mut self, lo: i64, hi: i64) -> i64 {
        if hi <= lo {
            return lo;
        }
        lo + (self.next_u64() % (hi - lo + 1) as u64) as i64
    }
}

/// What put a cell where it is. Decides what the finish may touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Air,
    /// Void that must stay void: the lake, a bowl's water and the sky over it, a notch.
    Keep,
    Ground,
    Mass,
    /// A bowl's bed and rim, the lake's bed: rock that holds water, never soil.
    Basin,
}

struct Grid {
    w: i64,
    h: i32,
    d: i32,
    /// Whether `z` wraps (a torus). [`Grid::at`] keeps to the profile frame either way, as
    /// the designed parts do; [`Grid::at_wrap`] steps across the frame's end on a torus.
    wrap_z: bool,
    mat: Vec<Material>,
    tag: Vec<Tag>,
}

impl Grid {
    fn new(c: &Config) -> Grid {
        let n = c.cells();
        Grid {
            w: c.width as i64,
            h: c.height as i32,
            d: c.depth as i32,
            wrap_z: c.topology.wraps_z(),
            mat: vec![Material::Air; n],
            tag: vec![Tag::Air; n],
        }
    }
    fn at(&self, x: i64, y: i32, z: i32) -> Option<usize> {
        if y < 0 || y >= self.h || z < 0 || z >= self.d {
            return None;
        }
        let x = x.rem_euclid(self.w);
        Some(((y as i64 * self.d as i64 + z as i64) * self.w + x) as usize)
    }
    /// A row of the frame: itself inside `0..d`, wrapped on a torus, `None` past a ring's wall.
    fn wz(&self, z: i32) -> Option<i32> {
        if (0..self.d).contains(&z) {
            Some(z)
        } else if self.wrap_z {
            Some(z.rem_euclid(self.d))
        } else {
            None
        }
    }
    fn solid(&self, x: i64, y: i32, z: i32) -> bool {
        self.at(x, y, z).is_some_and(|i| self.mat[i].is_solid())
    }

    fn tag(&self, x: i64, y: i32, z: i32) -> Tag {
        self.at(x, y, z).map_or(Tag::Air, |i| self.tag[i])
    }
    /// Void and free to build in.
    fn free(&self, x: i64, y: i32, z: i32) -> bool {
        self.at(x, y, z)
            .is_some_and(|i| !self.mat[i].is_solid() && self.tag[i] != Tag::Keep)
    }
    fn put(&mut self, x: i64, y: i32, z: i32, tag: Tag) {
        if let Some(i) = self.at(x, y, z)
            && self.tag[i] != Tag::Keep
        {
            self.mat[i] = if y < 2 { Material::Bedrock } else { Material::Rock };
            self.tag[i] = tag;
        }
    }
    fn clear(&mut self, x: i64, y: i32, z: i32) {
        if let Some(i) = self.at(x, y, z)
            && self.tag[i] != Tag::Basin
        {
            self.mat[i] = Material::Air;
            if self.tag[i] != Tag::Keep {
                self.tag[i] = Tag::Air;
            }
        }
    }
    fn keep(&mut self, x: i64, y: i32, z: i32) {
        if let Some(i) = self.at(x, y, z) {
            self.mat[i] = Material::Air;
            self.tag[i] = Tag::Keep;
        }
    }
    /// Keep a void cell open; leave a solid one alone.
    fn keep_air(&mut self, x: i64, y: i32, z: i32) {
        if let Some(i) = self.at(x, y, z)
            && !self.mat[i].is_solid()
        {
            self.tag[i] = Tag::Keep;
        }
    }
}

#[derive(Clone, Debug)]
struct Spire {
    /// Its centre column around the ring and its depth.
    cx: f64,
    cz: f64,
    top: f64,
    r: f64,
}

/// **The terrace law**: a smooth profile height `h` cut into terraces of height `storey`
/// over `foot`, the levels offset by `phase`. Across each storey a tread climbs `tread` of
/// it and the riser takes the last `riser` share (small is a cliff, large a ramp). Units
/// are the caller's (voxels here, metres in [`crate::terrain_stack`]). Shared so the stacked
/// map cuts its uplands by the same law the terrarium's massif is cut by.
pub(crate) fn terrace(h: f64, foot: f64, phase: f64, storey: f64, tread: f64, riser: f64) -> f64 {
    let u = (h - foot - phase) / storey;
    let (n, f) = (u.floor(), u - u.floor());
    let step = tread * f + (1.0 - tread) * smoothstep(1.0 - riser, 1.0, f);
    foot + phase + storey * (n + step)
}

/// How far a face recedes at distance `d` from an edge rounded to radius `e`.
pub(crate) fn round_in(e: f64, d: f64) -> f64 {
    if e <= 0.0 || d >= e {
        return 0.0;
    }
    let a = e - d.max(0.0);
    e - (e * e - a * a).max(0.0).sqrt()
}

/// Everything the passes share. Heights and lengths are voxels unless named `_m`.
struct Build<'a> {
    c: &'a Config,
    t: &'a Terrarium,
    g: Grid,
    /// The plane the noise lives on: periodic in `z` too on a torus.
    plane: Plane,
    rng: Rng,
    /// Height the massif rises from.
    foot_y: f64,
    /// Per column around the ring: the profile's crest at the back wall; where its foot
    /// leaves the ground (negative past the glass); the level offset, which drifts so a
    /// terrace climbs and falls around the ring; the local storey height; how much of a
    /// storey a tread climbs; how much of a storey a riser takes (small is a cliff, large
    /// a ramp).
    crest: Vec<f64>,
    foot: Vec<f64>,
    phase: Vec<f64>,
    storey: Vec<f64>,
    tread: Vec<f64>,
    riser: Vec<f64>,
    spires: Vec<Spire>,
    shelves: Vec<Shelf>,
    /// The lake's middle column, which the ground falls toward.
    lake_x: i64,
    /// The ground under everything, per column, voxels.
    base: Vec<f64>,
    /// Top solid row of each column after erosion: the terrain as a heightfield.
    ground: Vec<i32>,
    /// Loose material over each column's bedrock after erosion, voxels.
    loose: Vec<i32>,
    /// Columns graded into the lake.
    lake: Vec<bool>,
    /// Columns an arch's deck stands over.
    arch: Vec<bool>,
    /// The stream's course, spring first, routed and graded into the heightfield after
    /// erosion; and the columns its trough lowered, which no arch is built over.
    course: Vec<(i64, i32)>,
    stream: Vec<bool>,
    /// The overflow's course, from where it leaves the creek to the lake, and the index in
    /// the creek's course it leaves at (the plunge pool's foot, or the head of a flat).
    overflow: Vec<(i64, i32)>,
    inlet: Option<usize>,
    creek_apron: Option<(usize, usize, f64)>,
    creek_width_override: Option<f64>,
    creek_inlet_pool: bool,
    /// The columns the creek's own trough graded, before the overflow's.
    creek: Vec<bool>,
    /// The rows the water fills: everything below this row, open to the sky and joined
    /// to the lake, is under water.
    water_y: i32,
    report: Report,
}

impl<'a> Build<'a> {
    fn new(c: &'a Config, t: &'a Terrarium) -> Self {
        let (w, cells) = (c.width as usize, c.width as usize * c.depth as usize);
        Build {
            c,
            t,
            g: Grid::new(c),
            plane: Plane::of(c),
            rng: Rng::new(c.seed ^ STREAM),
            foot_y: 0.0,
            crest: vec![0.0; w],
            foot: vec![0.0; w],
            phase: vec![0.0; w],
            storey: vec![0.0; w],
            tread: vec![0.0; w],
            riser: vec![0.0; w],
            spires: Vec::new(),
            shelves: Vec::new(),
            lake_x: 0,
            base: vec![0.0; cells],
            ground: vec![0; cells],
            loose: vec![0; cells],
            lake: vec![false; cells],
            water_y: 0,
            arch: vec![false; cells],
            course: Vec::new(),
            stream: vec![false; cells],
            overflow: Vec::new(),
            inlet: None,
            creek_apron: None,
            creek_width_override: None,
            creek_inlet_pool: false,
            creek: Vec::new(),
            report: Report::default(),
        }
    }

    /// Translate the original plan to the back without stretching its terraces.
    fn foreground_depth(&self) -> f64 {
        if self.t.massif_depth_m == 0.0 {
            0.0
        } else {
            (self.g.d as f64 - (self.t.massif_depth_m / self.c.voxel_m).round().max(1.0)).max(0.0)
        }
    }
    fn v(&self, m: f64) -> i32 {
        (m / self.c.voxel_m).round() as i32
    }
    /// This ring's circumference over the one the preset's counts are written for.
    fn ring_scale(&self) -> f64 {
        if self.t.ring_m > 0.0 { self.g.w as f64 * self.c.voxel_m / self.t.ring_m } else { 1.0 }
    }
    /// A per-ring `[least, most]` count scaled to this ring, rounded, and drawn.
    fn count(&mut self, r: [u32; 2]) -> usize {
        let s = self.ring_scale();
        let (lo, hi) = ((r[0] as f64 * s).round() as i64, (r[1] as f64 * s).round() as i64);
        self.rng.int(lo, hi.max(lo)) as usize
    }
    fn draw(&mut self, r: [f64; 2]) -> i32 {
        let (lo, hi) = (self.v(r[0]), self.v(r[1]));
        self.rng.int(lo as i64, hi.max(lo) as i64) as i32
    }
    fn ground_at(&self, x: i64, z: i32) -> i32 {
        let x = x.rem_euclid(self.g.w);
        self.ground[(z.clamp(0, self.g.d - 1) as i64 * self.g.w + x) as usize]
    }
    /// Whether the world is a torus: no fixed view, and seams the creek may cross.
    fn torus(&self) -> bool {
        self.g.wrap_z
    }
    /// A per-column field at a fractional column, linearly between neighbours.
    fn at(field: &[f64], x: f64) -> f64 {
        let n = field.len() as f64;
        let x = (x - 0.5).rem_euclid(n);
        let (i, f) = (x.floor() as usize, x.fract());
        field[i] * (1.0 - f) + field[(i + 1) % field.len()] * f
    }

    /// The designed terrain height at a point of the plan, before erosion: the massif's
    /// profile, rising from its foot to its crest, cut into terraces whose height, spacing,
    /// tread and riser all drift around the ring.
    fn terraced(&self, x: f64, z: f64) -> f64 {
        self.massif(x, z).max(self.shelf_at(x, z))
    }

    /// The highest shelf at a point of the plan, zero off every shelf.
    fn shelf_at(&self, x: f64, z: f64) -> f64 {
        let (w, d) = (self.g.w as f64, self.g.d as f64);
        self.shelves.iter().map(|s| s.height(x, z, w, d)).fold(0.0f64, f64::max)
    }

    /// The designed height without the shelves: the terraced profile and the spires.
    fn massif(&self, x: f64, z: f64) -> f64 {
        let d = self.g.d as f64;
        let (crest, foot) = (Build::at(&self.crest, x), Build::at(&self.foot, x));
        let share = ((z - foot) / (d - foot)).clamp(0.0, 1.0);
        let h = self.foot_y + (crest - self.foot_y) * share.powf(self.t.profile);
        let (phase, storey) = (Build::at(&self.phase, x), Build::at(&self.storey, x).max(4.0));
        let (tread, riser) = (Build::at(&self.tread, x), Build::at(&self.riser, x));
        let terraced = terrace(h, self.foot_y, phase, storey, tread, riser);
        let spire = self
            .spires
            .iter()
            .map(|s| {
                let dx = (x - s.cx).rem_euclid(self.g.w as f64);
                let dx = dx.min(self.g.w as f64 - dx);
                let r = (dx * dx + ((z - s.cz) / self.t.spire_squash).powi(2)).sqrt() / s.r;
                // A needle with a flared foot and a rounded tip.
                if r >= self.t.spire_flare {
                    0.0
                } else {
                    s.top * (1.0 - (r / self.t.spire_flare).powf(self.t.spire_tip_exponent))
                }
            })
            .fold(0.0f64, f64::max);
        terraced.max(spire)
    }

    /// The ground under everything at `(x, z)`, voxels: low at the glass, climbing gently
    /// to the back and away from the lake.
    fn base_at(&self, x: i64, z: i32) -> f64 {
        let (w, d) = (self.g.w, self.g.d);
        let added = self.foreground_depth();
        let rear_z = z as f64 - added;
        let vm = self.c.voxel_m;
        let circ = w as f64 * vm;
        let (xm, zm) = ((x.rem_euclid(w) as f64 + 0.5) * vm, (rear_z + 0.5) * vm);
        let around = (x - self.lake_x)
            .rem_euclid(w)
            .min((self.lake_x - x).rem_euclid(w));
        let relief = self.plane.noise_cells(
            xm,
            zm,
            ring_cells(circ, self.t.ground_relief_wavelength_m),
            self.t.ground_relief_wavelength_m,
            self.c.seed ^ STREAM ^ 0x47,
        );
        let ground = self.t.ground_m / vm
            + self.t.ground_fall * around as f64
            + self.t.ground_rise_m / vm * rear_z.max(0.0) / (d as f64 - added - 1.0).max(1.0)
            + self.t.ground_relief_m / vm * relief.clamp(-1.0, 1.0);
        if rear_z >= 0.0 || added == 0.0 {
            return ground;
        }
        let u = (z as f64 / added).clamp(0.0, 1.0);
        let rise = smoothstep(self.t.lowland_plain_share, 1.0, u);
        // A flat front plain, gentle hills behind it, and no hill at the join. The
        // existing fall around the ring still drains this ground toward the lake.
        let hills = self.plane.noise_cells(
            xm,
            zm,
            ring_cells(circ, self.t.lowland_wavelength_m),
            self.t.lowland_wavelength_m,
            self.c.seed ^ STREAM ^ 0x4c,
        );
        ground - self.t.lowland_rise_m / vm * (1.0 - rise)
            + self.t.lowland_relief_m / vm * (hills.clamp(-1.0, 1.0) + 1.0) / 2.0
                * (std::f64::consts::PI * rise).sin()
    }
}

/// Size on the carved bed, including plunge notches and channel drops. Replaying the
/// deterministic terrain pass applies that width to the banks and the overflow's fence.
fn terrain<'a>(c: &'a Config, t: &'a Terrarium) -> (Build<'a>, Option<(u32, u32, u32)>) {
    fn pass(b: &mut Build) -> Option<(u32, u32, u32)> {
        let _profile = crate::profile::founding::span("terrain_pass");
        let mut stage = crate::profile::founding::span("layout_and_lake_bed");
        let site = layout(b);
        for (x, z, _) in lake_bed(b, &site) {
            b.lake[(z as i64 * b.g.w + x.rem_euclid(b.g.w)) as usize] = true;
        }
        stage.next("heightfield");
        heightfield(b);
        stage.next("lay_lake");
        lay_lake(b, &site);
        stage.next("lay_ground");
        lay_ground(b);
        stage.next("halls");
        halls(b);
        stage.next("arches");
        arches(b);
        stage.next("river");
        let spring = river(b);
        stage.next("finish");
        finish(b);
        spring
    }
    let _profile = crate::profile::founding::span("terrain");
    let mut stage = crate::profile::founding::span("build_allocate");
    let mut b = Build::new(c, t);
    stage.next("passes_and_flood_alignment");
    let mut spring = pass(&mut b);
    for _ in 0..4 {
        let Some(inlet) = b.inlet.filter(|_| b.creek_apron.is_some()) else { break };
        let width = b.report.creek_width_m / c.voxel_m;
        let bed = |k: usize| {
            let (x, z) = b.course[k];
            ((1..b.g.h).find(|&y| !b.g.solid(x, y, z)).unwrap_or(b.g.h) - 1) as f64
        };
        let aligned = aligned_flood_width(&b, &b.course, inlet, width, Material::Soil, bed);
        if (aligned - width).abs() > 1e-9 {
            b = Build::new(c, t);
            b.creek_width_override = Some(aligned);
            spring = pass(&mut b);
        } else { break; }
    }
    (b, spring)
}

/// The array row the profile frame's `z' = 0` lands on, on a torus: the scarp (between the
/// frame's last row and its first) stands half a world from the array's `z` seam, so that
/// seam runs through the lowland like any other row. Zero on a ring, whose frame is the array.
/// A placement, not a knob: on a torus no row is special.
pub fn scarp_row(c: &Config) -> u32 {
    if c.topology.wraps_z() { c.depth / 2 } else { 0 }
}

/// Build the terrarium into `world`: its material, its outlet and its spring.
pub fn build(world: &mut World, t: &Terrarium) -> Report {
    let _profile = crate::profile::founding::span("terrarium");
    let mut stage = crate::profile::founding::span("terrain");
    let c = world.config.clone();
    let t = &t.lake_scaled();
    let (mut b, spring) = terrain(&c, t);

    stage.next("groves_datum_and_drain");
    b.report.spires = b.spires.len();
    let (sites, cells) = groves(&b);
    b.report.groves = sites;
    b.report.grove_m2 = (cells as f64 * c.voxel_m * c.voxel_m).round() as u32;
    let lake = datum(&b);
    b.report.lake = lake;
    // The drain is the lake's whole graded floor: the first void over every lake column.
    let (w, d) = (c.width as i64, c.depth as i32);
    let drain: Vec<(u32, u32, u32)> = (0..(w * d as i64) as usize)
        .filter(|&i| b.lake[i])
        .filter_map(|i| {
            let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
            let y = (0..c.height as i32).find(|&y| !b.g.solid(x, y, z))?;
            Some((x as u32, y as u32, z as u32))
        })
        .collect();
    // From the profile frame to the array: a roll in `z` on a torus, nothing on a ring.
    stage.next("torus_roll_and_install");
    let shift = scarp_row(&c);
    let row = |z: u32| (z + shift) % c.depth;
    let material = if shift == 0 {
        b.g.mat
    } else {
        let plane = c.width as usize * c.depth as usize;
        let mut out = vec![Material::Air; b.g.mat.len()];
        for (i, &m) in b.g.mat.iter().enumerate() {
            let (y, col) = (i / plane, i % plane);
            let (x, z) = (col % c.width as usize, col / c.width as usize);
            out[y * plane + row(z as u32) as usize * c.width as usize + x] = m;
        }
        out
    };
    let drain = drain.into_iter().map(|(x, y, z)| (x, y, row(z))).collect();
    let spring = spring.map(|(x, y, z)| (x, y, row(z)));
    for p in b.report.river.iter_mut().chain(b.report.overflow.iter_mut()) {
        p.1 = row(p.1);
    }
    b.report.lake.rim.1 = row(b.report.lake.rim.1 as u32) as usize;
    world.material = std::sync::Arc::new(material);
    world.lake_drain = drain;
    // No outlet: the lake stands at the water table, joined to the aquifer through a
    // drain in its floor, and the stream at the spring is that aquifer coming up. The
    // hydrate fills everything open below the water row; the datum is the row above it.
    world.outlet_cell = None;
    world.lake_datum_y = Some((b.water_y + 1) as u32);
    world.config.reentry_floor_head_m = (lake.floor_y + 1) as f64 * c.voxel_m;
    // The stream is the only spring: no head-driven seep, which under a table raised to
    // the lake would gush wherever the spring sat below it.
    world.config.spring_k_m2_per_s = 0.0;
    world.spring_cell = spring;
    stage.next("repair_isolated");
    repair_isolated(world);
    b.report
}

// --- layout ------------------------------------------------------------------------------------

struct Site {
    centre: i64,
    /// Half the lake's drawn length around the ring, voxels: its half-width before the
    /// outline wavers.
    half: f64,
    /// The farthest the lake reaches from its centre column, voxels.
    reach: i64,
}

/// A smooth field around the ring between `lo` and `hi`, pushed toward its ends when
/// `contrast` is above one.
fn ring_field(b: &Build, lo: f64, hi: f64, wavelength_m: f64, contrast: f64, stream: u64) -> Vec<f64> {
    let w = b.g.w as usize;
    let vm = b.c.voxel_m;
    let circ = w as f64 * vm;
    let cells = ring_cells(circ, wavelength_m);
    let fine = ring_cells(circ, wavelength_m / 2.5);
    let seed = b.c.seed ^ STREAM ^ stream;
    (0..w)
        .map(|x| {
            let xm = (x as f64 + 0.5) * vm;
            let n = 0.75 * ring_noise(xm, 0.0, circ, cells, seed) + 0.25 * ring_noise(xm, 0.0, circ, fine, seed ^ 1);
            let u = (0.5 + 0.5 * (contrast * n).clamp(-1.0, 1.0)).clamp(0.0, 1.0);
            let u = if contrast > 1.0 { u * u * (3.0 - 2.0 * u) } else { u };
            lo + (hi - lo) * u
        })
        .collect()
}

/// Lay out the massif's fields around the ring, its spires, and the lake's place in a
/// yard at its foot.
fn layout(b: &mut Build) -> Site {
    let (w, h, d) = (b.g.w, b.g.h as f64, b.g.d as f64);
    let added = b.foreground_depth();
    let massif_d = d - added;
    let t = b.t;
    b.foot_y = b.v(t.ground_m) as f64;
    let foot_y = b.foot_y;
    let v = |m: f64| m / b.c.voxel_m;
    b.crest = ring_field(b, foot_y + v(t.crest_m[0]), foot_y + v(t.crest_m[1]), t.crest_wavelength_m, t.crest_contrast, 0x43);
    b.foot = ring_field(b, added + t.foot[0] * massif_d, added + t.foot[1] * massif_d, t.foot_wavelength_m, 1.0, 0x46);
    b.storey = ring_field(b, v(t.storey_m[0]), v(t.storey_m[1]), t.storey_wavelength_m, 1.0, 0x53);
    // The offset drifts through more than a storey: a terrace followed round the ring
    // climbs to the next one or falls to the last, which is how the levels connect.
    let drift = (b.storey.iter().sum::<f64>() / b.storey.len() as f64) * t.drift;
    b.phase = ring_field(b, -drift, drift, t.drift_wavelength_m, 1.0, 0x50);
    b.tread = ring_field(b, t.tread[0], t.tread[1], t.texture_wavelength_m, 1.0, 0x54);
    b.riser = ring_field(b, t.riser[0], t.riser[1], t.texture_wavelength_m, t.riser_contrast, 0x52);

    // The lake's place: where the crest is middling, and a yard is cleared in front.
    let (lo, hi) = (foot_y + v(t.crest_m[0]), foot_y + v(t.crest_m[1]));
    let mid = (lo + hi) / 2.0;
    // One lake whatever the ring, its length scaled with the ring: one spring, one
    // stream, one water table. How far its wandering outline can reach from the centre
    // column, for a half-length: the yard and the shelves' clearance stay measured from
    // the drawn half-length, so the massif's plan is the one the rectangular lake had;
    // the shelves' gap keeps them off the shore.
    let ring = b.ring_scale();
    let wobble = v(t.lake_meander_m) + v(t.lake_shore_m) + 1.0;
    let bay = if added > 0.0 { 1.0 + t.lake_bay } else { 1.0 };
    let reach_of = |half: f64| (half * t.lake_width_share * (1.0 + t.lake_width_waver) * bay + wobble).ceil() as i64;
    let mut order: Vec<usize> = (0..w as usize).collect();
    if t.lake_clear_of_seam {
        // The longest lake the range can draw, its banks and the yard's blend: none of it
        // may cross column 0. Too short a ring for that keeps every column.
        let longest = ((t.lake_m[1] * ring / b.c.voxel_m).round() as i64 / 2) as f64;
        let bank = v(t.lake_flat_m + t.lake_bank_m).ceil() as i64;
        let clear = reach_of(longest.max(1.0)) + bank;
        let off: Vec<usize> = order.iter().copied().filter(|&x| (x as i64) >= clear && (x as i64) < w - clear).collect();
        if !off.is_empty() {
            order = off;
        }
    }
    order.sort_by(|&a, &c| (b.crest[a] - mid).abs().total_cmp(&(b.crest[c] - mid).abs()));
    let centre = order[b.rng.int(0, ((order.len() as f64 * t.lake_pick_share) as usize).max(1) as i64 - 1) as usize] as i64;
    let len = b.draw([t.lake_m[0] * ring, t.lake_m[1] * ring]) as i64;
    let half = ((len / 2) as f64).max(1.0);
    let reach = reach_of(half);
    let yard = added + t.yard * massif_d;
    let margin = (len / 2 + i64::from(t.yard_blend_voxels)) as f64;
    for x in 0..w {
        let off = (x - centre).rem_euclid(w).min((centre - x).rem_euclid(w)) as f64;
        let blend = ((off - margin) / margin).clamp(0.0, 1.0);
        let i = x as usize;
        b.foot[i] = b.foot[i].max(yard * (1.0 - blend) + b.foot[i] * blend);
    }

    // Spires: the first on the seam, a second on the tallest stretch of the far half,
    // each needle standing up out of the crest near the back. On a torus no seam is a
    // screen's edge to frame, so the first goes where the others do.
    let count = b.count(t.spires);
    let on_seam = !b.torus();
    let lake_off = |x: i64| (x - centre).rem_euclid(w).min((centre - x).rem_euclid(w));
    for s in 0..count {
        let r = b.draw(t.spire_radius_m) as f64;
        // Clear of the lake and a quarter of the ring from any other spire.
        let far = |x: i64| {
            lake_off(x) as f64 > t.spire_lake_clearance * (r as i64) as f64
                && b.spires.iter().all(|sp| {
                    let o = (x as f64 + 0.5 - sp.cx).rem_euclid(w as f64);
                    o.min(w as f64 - o) > w as f64 * t.spire_spacing_share / ring
                })
        };
        let cx = if s == 0 && on_seam && far(0) {
            0
        } else {
            let Some(cx) = (0..w).filter(|&x| far(x)).max_by(|&a, &c| b.crest[a as usize].total_cmp(&b.crest[c as usize])) else {
                continue;
            };
            cx
        };
        let top = (b.draw(t.spire_top_m) as f64).min(h - 3.0);
        b.spires.push(Spire {
            cx: cx as f64 + 0.5,
            cz: d - t.spire_back_radii * r - 1.0,
            top,
            r,
        });
    }

    // Shelves: the first, over the tallest hall, where the crest stands highest; the rest
    // spread round the ring, clear of the lake and of each other. Each stands a hall and a
    // slab above the level in front of its edge.
    b.lake_x = centre;
    let count = b.count(t.shelves);
    let clear = len / 2 + b.v(t.shelf_lake_clear_m) as i64;
    let gap = b.v(t.shelf_gap_m) as i64;
    let mut taken = vec![(centre - clear, 2 * clear + 1)];
    for k in 0..count {
        let slen = b.draw(t.shelf_m) as i64;
        let fits: Vec<i64> = (0..w).filter(|&x0| taken.iter().all(|&s| apart(s, (x0, slen), gap, w))).collect();
        if fits.is_empty() {
            break;
        }
        let x0 = if k == 0 {
            let crest = |x0: i64| b.crest[(x0 + slen / 2).rem_euclid(w) as usize];
            fits.iter().copied().max_by(|&a, &c| crest(a).total_cmp(&crest(c))).unwrap_or(0)
        } else {
            fits[b.rng.int(0, fits.len() as i64 - 1) as usize]
        };
        // The first hall is a grove floor: headroom for the tallest trees.
        let hall = if k == 0 { b.v(t.hall_m[1].max(t.grove_headroom_m + t.first_hall_extra_m)) } else { b.draw(t.hall_m) };
        let front = added + b.rng.range(t.shelf_front[0], t.shelf_front[1]) * massif_d;
        let zf = (front - 1.0).max(0.0);
        let before = (x0..x0 + slen)
            .map(|x| b.terraced(x as f64 + 0.5, zf + 0.5).max(b.base_at(x, zf as i32)))
            .fold(0.0, f64::max);
        let top = (before + (hall + b.v(t.slab_m) + 1) as f64).min(h - 6.0);
        let tilt = b.rng.range(-t.shelf_tilt, t.shelf_tilt);
        // The massif rises on behind a shelf: it is one level of a stack, not a table.
        let storey = b.storey[(x0 + slen / 2).rem_euclid(w) as usize];
        let reach = b.v(t.shelf_blend_m) as f64;
        for dx in -(reach as i64)..slen + reach as i64 {
            let to_end = if dx < 0 { -dx as f64 } else if dx >= slen { (dx - slen + 1) as f64 } else { 0.0 };
            let blend = 1.0 - smoothstep(0.0, reach, to_end);
            let i = (x0 + dx).rem_euclid(w) as usize;
            let want = (top + t.shelf_storey_share * storey).min(h - 4.0);
            b.crest[i] = b.crest[i].max(b.crest[i] + (want - b.crest[i]).max(0.0) * blend);
        }
        taken.push((x0, slen));
        b.shelves.push(Shelf {
            x0,
            len: slen,
            front,
            hall,
            top,
            tilt,
            rise: t.shelf_rise,
            edge_exponent: t.shelf_edge_exponent,
        });
    }
    Site { centre, half, reach }
}

#[cfg(test)]
mod lowland_tests {
    use super::*;

    fn shape() -> Terrarium {
        Terrarium {
            massif_depth_m: 4.0,
            lowland_rise_m: 0.5,
            lowland_relief_m: 0.25,
            lowland_wavelength_m: 3.0,
            lowland_plain_share: 0.25,
            lowland_blend_m: 1.0,
            ground_relief_m: 0.0,
            shelves: [0, 0],
            spires: [0, 0],
            ..Terrarium::SMALL
        }
    }

    fn config(depth: u32) -> Config {
        Config {
            width: 32,
            height: 48,
            depth,
            voxel_m: 0.5,
            seed: 3,
            ..Config::default()
        }
    }

    #[test]
    fn added_depth_translates_the_rear_plan_and_extends_the_lake() {
        let (short, deep, t) = (config(8), config(16), shape());
        let (mut a, mut b) = (Build::new(&short, &t), Build::new(&deep, &t));
        let (sa, sb) = (layout(&mut a), layout(&mut b));
        let shift = b.foreground_depth();
        assert_eq!(
            shift * deep.voxel_m,
            deep.depth as f64 * deep.voxel_m - t.massif_depth_m
        );
        for x in 0..a.g.w {
            for z in 0..a.g.d {
                let (x, zf) = (x as f64 + 0.5, z as f64 + 0.5);
                assert!((a.terraced(x, zf) - b.terraced(x, zf + shift)).abs() < 1e-10);
            }
            assert!((a.base_at(x, 0) - b.base_at(x, shift as i32)).abs() < 1e-10);
        }
        let bed = lake_bed(&b, &sb);
        assert!(bed.iter().any(|&(_, z, _)| z == 0));
        for (x, z, dep) in lake_bed(&a, &sa) {
            assert!(bed.contains(&(x, z + shift as i32, dep)));
        }
    }

    #[test]
    fn the_plain_falls_by_the_configured_height_and_hills_follow_the_relief_knob() {
        let c = config(24);
        let t = shape();
        let flat = Terrarium {
            lowland_relief_m: 0.0,
            ..t
        };
        let (a, b) = (Build::new(&c, &t), Build::new(&c, &flat));
        let shift = a.foreground_depth() as i32;
        for x in 0..a.g.w {
            assert!(
                (a.base_at(x, shift) - a.base_at(x, 0) - t.lowland_rise_m / c.voxel_m).abs()
                    < 1e-10
            );
            assert_eq!(a.base_at(x, 0), b.base_at(x, 0));
            let relief = a.base_at(x, shift / 2) - b.base_at(x, shift / 2);
            assert!((0.0..=t.lowland_relief_m / c.voxel_m).contains(&relief));
        }
        assert!((0..a.g.w).any(|x| a.base_at(x, shift / 2) > b.base_at(x, shift / 2)));
    }

    /// The lake's rows behind any lowland and short of every column's back end, each as
    /// the first and last column it covers.
    fn rows(b: &Build, site: &Site, from: i32, to: i32) -> Vec<(i32, i64, i64)> {
        let bed = lake_bed(b, site);
        (from..to)
            .filter_map(|z| {
                let xs: Vec<i64> = bed.iter().filter(|p| p.1 == z).map(|p| p.0).collect();
                Some((z, *xs.iter().min()?, *xs.iter().max()?))
            })
            .collect()
    }

    fn still(t: Terrarium) -> Terrarium {
        Terrarium {
            lake_meander_m: 0.0,
            lake_width_waver: 0.0,
            lake_width_share: 1.0,
            lake_shore_m: 0.0,
            lake_bay: 0.0,
            lake_end_m: 0.0,
            ..t
        }
    }

    #[test]
    fn the_lake_outline_wanders_only_by_its_knobs() {
        let c = config(24);
        let still = still(shape());
        let wander = Terrarium {
            lake_meander_m: 1.0,
            lake_shore_m: 0.5,
            lake_width_waver: 0.3,
            lake_wavelength_m: 2.0,
            lake_shore_wavelength_m: 1.0,
            ..still
        };
        for (t, wanders) in [(still, false), (wander, true)] {
            let mut b = Build::new(&c, &t);
            let site = layout(&mut b);
            let back = (site.centre - site.reach..=site.centre + site.reach).map(|x| lake_back(&b, x)).min().unwrap();
            let rows = rows(&b, &site, 0, back);
            assert!(rows.len() > 4);
            let mut spans: Vec<(i64, i64)> = rows.iter().map(|r| (r.1, r.2)).collect();
            spans.dedup();
            assert_eq!(spans.len() > 1, wanders, "{rows:?}");
            // However it wanders, the bed shoals from its middle to its shore.
            for &(z, lo, hi) in &rows {
                let dep = |x: i64| lake_bed(&b, &site).iter().find(|p| p.0 == x && p.1 == z).map_or(0, |p| p.2);
                let deepest = (lo..=hi).map(dep).max().unwrap();
                assert!(dep(lo) <= deepest && dep(hi) <= deepest);
                assert!(dep(lo - 1) == 0 && dep(hi + 1) == 0);
            }
        }
    }

    #[test]
    fn a_lowland_opens_the_lake_into_a_bay() {
        let c = config(24);
        for bay in [0.0, 0.6] {
            let t = Terrarium { lake_bay: bay, ..still(shape()) };
            let mut b = Build::new(&c, &t);
            let site = layout(&mut b);
            let added = b.foreground_depth() as i32;
            let rows = rows(&b, &site, 0, added + 2);
            let width = |r: &(i32, i64, i64)| r.2 - r.1;
            let rear = rows.iter().filter(|r| r.0 >= added).map(width).max().unwrap();
            let front = rows.iter().filter(|r| r.0 < added).map(width).max().unwrap();
            if bay == 0.0 {
                assert_eq!(front, rear);
            } else {
                assert!(front as f64 >= rear as f64 * (1.0 + bay * 0.8), "{front} vs {rear}");
            }
            // Back to its own width at the glass.
            assert!(width(&rows[0]) <= rear + 2);
        }
    }

    #[test]
    fn the_lake_end_rounds_off_short_of_the_foot() {
        let c = config(24);
        for end in [0.0, 1.5] {
            let t = Terrarium { lake_end_m: end, ..still(shape()) };
            let mut b = Build::new(&c, &t);
            let site = layout(&mut b);
            let bed = lake_bed(&b, &site);
            let x = site.centre;
            let back = lake_back(&b, x);
            let dep = |z: i32| bed.iter().find(|p| p.0 == x && p.1 == z).map_or(0, |p| p.2);
            if end == 0.0 {
                assert_eq!(dep(back), dep(back - 3));
            } else {
                assert!(dep(back) < dep(back - (end / c.voxel_m) as i32 - 1));
            }
        }
    }

    /// Lowland ground in front of row `lip`, the shelf's eroded lip on it, the shelf
    /// behind; the cells its hall carved below the lip's top.
    fn hall_under_lip(c: &Config, t: &Terrarium, lip: i32) -> (usize, usize) {
        let mut b = Build::new(c, t);
        let (w, d) = (b.g.w, b.g.d);
        let slab = b.v(t.slab_m).max(2);
        let (low, rim, shelf) = (10, 24, 34);
        for z in 0..d {
            for x in 0..w {
                b.ground[(z as i64 * w + x) as usize] = if z < lip { low } else if z == lip { rim } else { shelf };
            }
        }
        lay_ground(&mut b);
        b.shelves.push(Shelf {
            x0: 2,
            len: 24,
            front: lip as f64,
            hall: 12,
            top: (shelf + slab) as f64,
            tilt: 0.0,
            rise: 0.0,
            edge_exponent: 1.0,
        });
        halls(&mut b);
        let open = |z: i32| (2..26).flat_map(|x| (low + 1..rim).map(move |y| (x, y))).filter(|&(x, y)| !b.g.solid(x, y, z)).count();
        (open(lip), open(lip + 1))
    }

    /// The ground after the lake is graded, laid the way `build` lays it, with the
    /// water's top row and each column's signed distance inside the shore.
    fn graded(c: &Config, t: &Terrarium) -> (Vec<i32>, Vec<bool>, Vec<bool>, i32, Vec<f64>) {
        let mut b = Build::new(c, t);
        let site = layout(&mut b);
        for (x, z, _) in lake_bed(&b, &site) {
            b.lake[(z as i64 * b.g.w + x.rem_euclid(b.g.w)) as usize] = true;
        }
        heightfield(&mut b);
        lay_lake(&mut b, &site);
        let (w, d) = (b.g.w, b.g.d);
        let mut inside = vec![f64::NEG_INFINITY; (w * d as i64) as usize];
        for x in site.centre - site.reach - 8..=site.centre + site.reach + 8 {
            for z in 0..=lake_back(&b, x) {
                inside[(z as i64 * w + x.rem_euclid(w)) as usize] = lake_across(&b, &site, x, z).1;
            }
        }
        (b.ground, b.lake, b.stream, b.water_y - 1, inside)
    }

    #[test]
    fn the_marsh_shelf_lies_under_the_water_at_its_depths_and_the_flats_at_its_surface() {
        let c = Config { width: 64, voxel_m: 0.125, height: 64, ..config(32) };
        let t = Terrarium { lake_shelf_m: 0.75, lake_shelf_depth_m: 0.375, lake_flat_m: 0.375, ..shape() };
        let (shelf_w, shelf_d, flat) = (t.lake_shelf_m / c.voxel_m, (t.lake_shelf_depth_m / c.voxel_m).round() as i32, t.lake_flat_m / c.voxel_m);
        // Graded from the water's surface: the same depths under a low and a high table.
        for level in [t.water_level_m, t.water_level_m + 0.5] {
            let t = Terrarium { water_level_m: level, ..t };
            let (ground, lake, stream, surface, inside) = graded(&c, &t);
            let (mut shelf, mut flats) = (0, 0);
            for i in 0..ground.len() {
                let under = surface - ground[i];
                if lake[i] && !stream[i] && inside[i] > 0.0 && inside[i] < shelf_w {
                    assert!((1..=shelf_d).contains(&under), "level {level}: shelf {under} voxels under at {i}");
                    shelf += 1;
                } else if !lake[i] && inside[i] < 0.0 && -inside[i] <= flat {
                    assert!(under >= 0, "level {level}: a flat stands {} voxels over the water at {i}", -under);
                    flats += 1;
                }
            }
            assert!(shelf > 0 && flats > 0, "level {level}: {shelf} shelf, {flats} flat columns");
        }
        // No shelf and no flats: the bowl runs to the shore as before.
        let bare = Terrarium { lake_shelf_m: 0.0, lake_flat_m: 0.0, ..t };
        let (ground, lake, stream, surface, _) = graded(&c, &bare);
        // Graded from the ground under the table, its shallowest bed lies deeper than the
        // water level itself: no reed depths at all once the table is raised.
        let shallowest = (0..ground.len()).filter(|&i| lake[i] && !stream[i]).map(|i| surface - ground[i]).min().unwrap();
        assert!(shallowest > (bare.water_level_m / c.voxel_m).round() as i32, "the bare bowl's shore is {shallowest} under");
    }

    #[test]
    fn the_lake_bed_never_cuts_into_the_bedrock_rows() {
        let c = Config { width: 64, voxel_m: 0.125, height: 64, ..config(32) };
        let t = Terrarium { lake_depth_m: 20.0, ..shape() };
        let (ground, lake, _, _, _) = graded(&c, &t);
        assert!((0..ground.len()).filter(|&i| lake[i]).all(|i| ground[i] >= 2));
    }

    #[test]
    fn the_lake_scale_multiplies_the_lakes_own_fields_and_not_the_water_table() {
        let t = shape();
        assert_eq!(t.lake_scaled(), t);
        let k = 1.75;
        let s = Terrarium { lake_scale: k, ..t }.lake_scaled();
        assert_eq!(s.lake_m, [t.lake_m[0] * k, t.lake_m[1] * k]);
        assert_eq!(s.lake_depth_m, t.lake_depth_m * k);
        assert_eq!(s.lake_bay, t.lake_bay * k);
        assert_eq!(s.lake_meander_m, t.lake_meander_m * k);
        assert_eq!(s.lake_shelf_m, t.lake_shelf_m * k);
        assert_eq!(s.lake_flat_m, t.lake_flat_m * k);
        assert_eq!(s.lake_scale, 1.0);
        let rest = Terrarium {
            lake_m: t.lake_m,
            lake_depth_m: t.lake_depth_m,
            lake_bay: t.lake_bay,
            lake_meander_m: t.lake_meander_m,
            lake_shelf_m: t.lake_shelf_m,
            lake_flat_m: t.lake_flat_m,
            ..s
        };
        assert_eq!(rest, t, "nothing else moves, the water level included");
        // A larger scale draws a longer lake on the same seed.
        let c = Config { width: 128, ..config(24) };
        let len = |t: &Terrarium| {
            let t = t.lake_scaled();
            let mut b = Build::new(&c, &t);
            let site = layout(&mut b);
            lake_bed(&b, &site).len()
        };
        assert!(len(&Terrarium { lake_scale: 2.0, ..t }) > len(&t));
    }

    #[test]
    fn a_lake_kept_clear_of_the_seam_never_reaches_column_zero() {
        // A ring long enough for the clearance, with a lowland so the bay widens it.
        let t = Terrarium { ring_m: 0.0, lake_clear_of_seam: true, lake_bank_m: 1.0, ..shape() };
        for seed in 1..=40 {
            let c = Config { width: 128, seed, ..config(24) };
            let mut b = Build::new(&c, &t);
            let site = layout(&mut b);
            let w = b.g.w;
            let bank = (t.lake_bank_m / c.voxel_m).ceil() as i64;
            // The banks reach `site.reach + bank` from the centre (`lay_lake`); the bed
            // lies within that.
            assert!(site.centre - site.reach - bank >= 0 && site.centre + site.reach + bank < w, "seed {seed}: centre {} reach {}", site.centre, site.reach);
            assert!(lake_bed(&b, &site).iter().all(|&(x, _, _)| (0..w).contains(&x)), "seed {seed}");
        }
        // A ring too short for any clear column still places its lake.
        let c = Config { width: 16, ..config(24) };
        let mut b = Build::new(&c, &t);
        let site = layout(&mut b);
        assert!(!lake_bed(&b, &site).is_empty());
    }

    #[test]
    fn per_ring_counts_and_the_lake_scale_with_the_circumference() {
        let c = config(24);
        let circ = c.width as f64 * c.voxel_m;
        let r = [2u32, 3];
        for (ring_m, scale) in [(circ, 1.0), (circ / 2.0, 2.0), (circ * 2.0, 0.5), (0.0, 1.0)] {
            let t = Terrarium { ring_m, ..shape() };
            let mut b = Build::new(&c, &t);
            assert_eq!(b.ring_scale(), scale);
            let (lo, hi) = ((r[0] as f64 * scale).round() as usize, (r[1] as f64 * scale).round() as usize);
            let drawn: Vec<usize> = (0..64).map(|_| b.count(r)).collect();
            assert!(drawn.iter().all(|n| (lo..=hi).contains(n)), "{ring_m}: {drawn:?}");
            assert!(drawn.contains(&lo) && drawn.contains(&hi));
        }
    }

    #[test]
    fn a_shelf_face_on_the_lowland_opens_its_hall_onto_the_lowland() {
        let (c, t) = (Config { height: 64, ..config(24) }, shape());
        let added = Build::new(&c, &t).foreground_depth() as i32;
        assert!(added > 4);
        // Its face on the lowland's edge: the lip is cut through and the hall's floor
        // carries on from the lowland.
        let (lip, behind) = hall_under_lip(&c, &t, added);
        assert!(lip > 0 && behind > 0, "{lip} {behind}");
        // Behind the lowland's edge a hall still carries on from the row in front of its
        // mouth, as on a map without a lowland.
        assert_eq!(hall_under_lip(&c, &t, added + 2), (0, 0));
    }
}

// --- the heightfield -----------------------------------------------------------------------------

/// Sample the designed terrain through a gentle warp of the plan, lay loose material on
/// it, and let erosion work: the veneer slides off the risers into talus at their feet,
/// channels cut the ramps, and the treads collect soil.
fn heightfield(b: &mut Build) {
    let (w, d) = (b.g.w, b.g.d);
    let added = b.foreground_depth();
    let vm = b.c.voxel_m;
    let circ = w as f64 * vm;
    let warp = b.t.warp_m / vm;
    let warp_cells = ring_cells(circ, b.t.warp_wavelength_m);
    let roll = b.t.roll_m / vm;
    let roll_cells = ring_cells(circ, b.t.roll_wavelength_m);
    let seed = b.c.seed ^ STREAM;
    let n = (w * d as i64) as usize;
    let mut bedrock = vec![0.0f64; n];
    let mut loose = vec![0.0f64; n];
    for z in 0..d {
        for x in 0..w {
            let (xm, zm) = ((x as f64 + 0.5) * vm, (z as f64 + 0.5 - added) * vm);
            // The ground in front of and under the massif: low, climbing gently to the
            // back and away from the lake.
            let ground = b.base_at(x, z);
            b.base[(z as i64 * w + x) as usize] = ground;
            let wwl = b.t.warp_wavelength_m;
            let px = x as f64 + 0.5 + warp * b.plane.noise_cells(xm, zm, warp_cells, wwl, seed ^ 1);
            let pz = z as f64 + 0.5 + warp * b.plane.noise_cells(xm, zm + 50.0, warp_cells, wwl, seed ^ 3);
            let mut top = b.massif(px, pz);
            let blend = if added == 0.0 {
                1.0
            } else {
                smoothstep(added - b.t.lowland_blend_m / vm, added, z as f64 + 0.5)
            };
            top = ground + (top - ground).max(0.0) * blend;
            // A shelf is not blended into the lowland: its front stands sheer over the
            // ground in front, as the glass cuts it on a map without a lowland, so its
            // hall opens onto that ground rather than behind a ramp up to its top.
            top = top.max(b.shelf_at(px, pz));
            if top > ground + 1.0 {
                top += blend * roll * b.plane.noise_cells(xm, zm, roll_cells, b.t.roll_wavelength_m, seed ^ 0x52);
            }
            let i = (z as i64 * w + x) as usize;
            let surface = top.max(ground) * vm;
            let mantle = b.t.mantle_m.min(surface - 2.0 * vm).max(0.0);
            bedrock[i] = surface - mantle;
            loose[i] = mantle;
        }
    }
    let mut field = Heightfield {
        width: w as usize,
        depth: d as usize,
        cell_m: vm,
        circumference_m: circ,
        wrap_z: b.torus(),
        spill_m: bedrock.iter().zip(&loose).map(|(r, l)| r + l).collect(),
        bedrock_m: bedrock,
        sediment_m: loose,
        hardness: vec![0.0; n],
        discharge: vec![0.0; n],
        hard_cap: vec![false; n],
        pool_rock: vec![i32::MAX; n],
        pool_spill: vec![i32::MIN; n],
        budget: Budget::default(),
    };
    let hardness = b.t.hardness;
    crate::erosion::erode(&mut field, &b.t.erosion, b.t.erosion_soft_hardness, |_, _, _| hardness);
    // The stream is routed over the worn ground and its trough graded into it here, not
    // before: erosion silts a cut trough up and wears its banks down under the bed.
    let mut surf: Vec<f64> = (0..n).map(|i| field.surface_m(i) / vm).collect();
    let mut soft: Vec<f64> = (0..n).map(|i| field.sediment_m[i] / vm).collect();
    if let Some(course) = route(b, &surf) {
        let half = creek_half(b, &surf, &course);
        let mut creek = Section::creek(b, half);
        if b.t.overflow && (b.t.creek_inlet_apron_m / vm).round() >= 1.0 && b.t.creek_width_max_m > b.t.stream_width_m {
            let none = vec![false; n];
            let preview = |b: &Build| {
                let cut = trough(b, &surf, &course, None, &creek, &none);
                surf.iter().zip(cut).map(|(&y, cut)| cut.map_or(y, |to| if to < y { to.floor() } else { to })).collect::<Vec<_>>()
            };
            let top = preview(b);
            if let Some((inlet, pool)) = overflow_inlet(b, &top, &course) {
                let col = |k: usize| (course[k].1 as i64 * b.g.w + course[k].0.rem_euclid(b.g.w)) as usize;
                let notch = top[col(inlet)] - if pool > 0.0 { 1.0 } else { 0.0 };
                let end = (inlet + (b.t.creek_inlet_apron_m / vm).round() as usize).min(course.len());
                let end = (inlet..end).find(|&k| b.lake[col(k)]).unwrap_or(end);
                if end > inlet {
                    // Cut the apron down to its lowest reach. Raising a flat bed across a
                    // fall would require banks higher than the configured levee limit.
                    let floor = (inlet..end).map(|k| top[col(k)]).fold(notch, f64::min).max(2.0);
                    b.inlet = Some(inlet);
                    b.creek_inlet_pool = pool > 0.0;
                    b.creek_apron = Some((inlet, end, floor));
                    let top = preview(b);
                    creek.half = aligned_flood_width(b, &course, inlet, 2.0 * half, Material::Soil,
                        |k| top[col(k)]) / 2.0;
                }
            }
        }
        if let Some(width) = b.creek_width_override { creek.half = width / 2.0; }
        b.report.creek_width_m = 2.0 * creek.half * vm;
        let none = vec![false; n];
        let cut = trough(b, &surf, &course, None, &creek, &none);
        grade(b, &mut surf, &mut soft, cut);
        if b.t.overflow
            && let Some((inlet, path, sill, fallback)) = overflow_route(b, &surf, &course, &creek)
        {
            b.report.overflow_fallback = fallback;
            // Its own trough, never raised over the creek's.
            let avoid = b.stream.clone();
            b.creek = avoid.clone();
            let cut = trough(b, &surf, &path, Some(sill), &Section::overflow(b), &avoid);
            grade(b, &mut surf, &mut soft, cut);
            b.overflow = path;
            b.inlet = Some(inlet);
        }
        b.course = course;
    }
    let h = b.g.h;
    for i in 0..n {
        b.ground[i] = (surf[i].round() as i32).clamp(2, h - 3);
        b.loose[i] = soft[i].round() as i32;
    }
    b.report.eroded_m3 = ((field.budget.removed_bedrock_m + field.budget.removed_sediment_m) * vm * vm).round() as u64;
}

/// Grade the lake into the yard: deepest along its wandering middle line, shelving to
/// a marsh at its shore, from the glass back toward the massif's foot, and the ground
/// beside it graded down to wet flats at the water and banks climbing away. Nothing may
/// be built over it.
fn lay_lake(b: &mut Build, site: &Site) {
    let w = b.g.w;
    let bed = lake_bed(b, site);
    // Graded from one flat reference, the lowest ground it is cut into, so the ground's
    // own relief leaves no bumps in its bed. Not the stream's trough: that runs under it.
    let reference = bed
        .iter()
        .filter(|&&(x, z, _)| !b.stream[(z as i64 * w + x.rem_euclid(w)) as usize])
        .map(|&(x, z, _)| b.ground_at(x, z))
        .min()
        .unwrap_or(0);
    b.water_y = reference + 1 + b.v(b.t.water_level_m);
    // The water's top row: ground at this row is soaked with none standing on it.
    let surface = b.water_y - 1;
    let shelf_w = b.t.lake_shelf_m / b.c.voxel_m;
    let shelf_d = b.t.lake_shelf_depth_m / b.c.voxel_m;
    for &(x, z, dep) in &bed {
        let i = (z as i64 * w + x.rem_euclid(w)) as usize;
        // The bed under the water's surface, voxels: the lake's own depth, graded from the
        // reference and held a voxel over the bedrock rows (`y < 2`).
        let mut floor = (reference - dep).max(2);
        let (_, inside) = lake_across(b, site, x, z);
        if shelf_w > 0.0 && inside < shelf_w {
            // The marsh shelf: one voxel under the water at the shore, falling evenly to
            // the shelf's depth at its lakeward edge, never deeper than the lake itself.
            let under = (1.0 + (shelf_d - 1.0).max(0.0) * inside / shelf_w).round() as i32;
            floor = floor.max(surface - under.max(1));
            if !b.stream[i] {
                b.ground[i] = floor;
            }
        }
        b.ground[i] = b.ground[i].min(floor);
        b.lake[i] = true;
        let top = b.ground[i];
        for y in top + 1..b.g.h {
            b.g.keep(x, y, z);
        }
    }
    // Beside the shore: wet flats at the water's surface, then banks climbing away.
    let flat = b.t.lake_flat_m / b.c.voxel_m;
    let bank = b.t.lake_bank_m / b.c.voxel_m;
    if flat + bank <= 0.0 {
        return;
    }
    let reach = site.reach + (flat + bank).ceil() as i64;
    for x in site.centre - reach..=site.centre + reach {
        for z in 0..=lake_back(b, x) {
            let i = (z as i64 * w + x.rem_euclid(w)) as usize;
            if b.lake[i] {
                continue;
            }
            let (_, inside) = lake_across(b, site, x, z);
            let out = (-inside).max(0.0);
            if out > flat + bank {
                continue;
            }
            let cap = surface + (b.t.lake_bank_slope * (out - flat).max(0.0)).round() as i32;
            b.ground[i] = b.ground[i].min(cap);
        }
    }
}

/// The lake's last row back from the glass at column `x`: short of the massif's foot.
fn lake_back(b: &Build, x: i64) -> i32 {
    let reach = b.v(b.t.warp_m) + 2;
    (Build::at(&b.foot, x as f64 + 0.5).floor() as i32 - reach)
        .clamp((2 + b.foreground_depth() as i32).min(b.g.d - 4), b.g.d - 4)
}

/// Where column `x` (unwrapped, near the lake's centre) stands across the lake at row
/// `z`: its offset from the lake's wandering middle line as a share of the local
/// half-width (inside the shore while below one either way), and how far inside the shore
/// it stands, voxels (negative outside it).
/// Behind any added lowland the outline is drawn in the rear plan's own coordinates, so
/// it is the same lake at every depth; through the lowland it opens into a bay, widest
/// halfway between the glass and the massif, back to its own width at both.
fn lake_across(b: &Build, site: &Site, x: i64, z: i32) -> (f64, f64) {
    let t = b.t;
    let (w, vm) = (b.g.w, b.c.voxel_m);
    let circ = w as f64 * vm;
    let added = b.foreground_depth();
    let seed = b.c.seed ^ STREAM ^ 0x4c41_4b45;
    let zm = (z as f64 + 0.5 - added) * vm;
    let cxm = (site.centre.rem_euclid(w) as f64 + 0.5) * vm;
    let along = ring_cells(circ, t.lake_wavelength_m);
    let lwl = t.lake_wavelength_m;
    let wander = t.lake_meander_m / vm * b.plane.noise_cells(cxm, zm, along, lwl, seed).clamp(-1.0, 1.0);
    let swell = t.lake_width_waver * b.plane.noise_cells(cxm, zm, along, lwl, seed ^ 1).clamp(-1.0, 1.0);
    let mut hw = site.half * t.lake_width_share * (1.0 + swell);
    if added > 0.0 && (z as f64) < added {
        let s = ((z as f64 + 0.5) / added).clamp(0.0, 1.0);
        hw *= 1.0 + t.lake_bay * (std::f64::consts::PI * s).sin();
    }
    let xm = (x.rem_euclid(w) as f64 + 0.5) * vm;
    let shore = t.lake_shore_m / vm
        * b.plane
            .noise_cells(xm, zm, ring_cells(circ, t.lake_shore_wavelength_m), t.lake_shore_wavelength_m, seed ^ 2)
            .clamp(-1.0, 1.0);
    let hw = hw.max(1.0);
    let u = ((x - site.centre) as f64 - wander + shore) / hw;
    // Its back end rounds off short of the massif's foot instead of stopping on a line.
    let end = t.lake_end_m / vm;
    if end <= 0.0 {
        return (u, (1.0 - u.abs()) * hw);
    }
    let into = lake_back(b, x) as f64 + 0.5 - z as f64 + shore;
    let e = (1.0 - into / end).max(0.0);
    let f = (u * u + e * e).sqrt();
    // The distance to the shore, `f = 1`: the distance over the gradient of `f` (across
    // the lake `(1 - |u|) · hw`; in the rounded end, where `e` changes over `end` voxels
    // rather than `hw`, that much shorter), and never more than the rows left to the back.
    let slope = ((u / hw).powi(2) + (e / end).powi(2)).sqrt();
    let dist = if slope > 1e-9 { (1.0 - f) * f / slope } else { f64::INFINITY };
    let dist = if f < 1.0 { dist.min(into) } else { dist };
    (f.copysign(u), dist)
}

/// The lake's columns and how deep each is graded: deepest along its middle line,
/// shelving to nothing at its shore (the marsh shelf, laid in [`lay_lake`], out to it), from the glass back to the massif's foot. Known from
/// the layout alone, so the stream can be routed to it before erosion.
fn lake_bed(b: &Build, site: &Site) -> Vec<(i64, i32, i32)> {
    let depth = b.v(b.t.lake_depth_m).max(2) as f64;
    let shelf = b.t.lake_shelf_m / b.c.voxel_m;
    let mut bed = Vec::new();
    for x in site.centre - site.reach..=site.centre + site.reach {
        for z in 0..=lake_back(b, x) {
            let (u, inside) = lake_across(b, site, x, z);
            let dep = (depth * (1.0 - u * u)).round() as i32;
            // The marsh shelf reaches the shore itself, where the bowl rounds to nothing.
            if dep >= 1 || (inside > 0.0 && inside < shelf) {
                bed.push((x, z, dep.max(0)));
            }
        }
    }
    bed
}

/// Lay the heightfield as voxels: rock, with the loose material erosion left on top as
/// soil, and the lake's bed as rock that holds water.
fn lay_ground(b: &mut Build) {
    let (w, d) = (b.g.w, b.g.d);
    for z in 0..d {
        for x in 0..w {
            let i = (z as i64 * w + x) as usize;
            let (top, loose, lake) = (b.ground[i], b.loose[i], b.lake[i]);
            for y in 0..=top {
                let Some(j) = b.g.at(x, y, z) else { continue };
                let (mat, tag) = if y < 2 {
                    (Material::Bedrock, Tag::Ground)
                } else if lake && y > top - 2 {
                    (Material::Rock, Tag::Basin)
                } else if y > top - loose {
                    (Material::Soil, Tag::Ground)
                } else {
                    (Material::Rock, Tag::Ground)
                };
                b.g.mat[j] = mat;
                b.g.tag[j] = tag;
            }
        }
    }
}

// --- shelves, halls and arches -------------------------------------------------------------------

/// A shelf: an upper level carried forward toward the glass, a hall under it.
#[derive(Clone, Debug)]
struct Shelf {
    /// Its first column around the ring and its length, columns.
    x0: i64,
    len: i64,
    /// Where its edge stands from the glass across its middle, voxels.
    front: f64,
    /// Headroom in its hall, voxels, the height of its top at its middle, and how much
    /// the top climbs per column around the ring.
    hall: i32,
    top: f64,
    tilt: f64,
    /// How much it rises toward the back per voxel of depth, and the exponent of its
    /// rounded tongue.
    rise: f64,
    edge_exponent: f64,
}

impl Shelf {
    /// How far column `x` is into the shelf, `None` outside it.
    fn into(&self, x: f64, w: f64) -> Option<f64> {
        let dx = (x - self.x0 as f64).rem_euclid(w);
        (dx < self.len as f64).then_some(dx)
    }
    /// Where the shelf's edge stands at column `x`: at its front across the middle,
    /// curving back to the wall at its ends, so in plan it is a rounded tongue.
    fn edge(&self, x: f64, w: f64, d: f64) -> Option<f64> {
        let dx = self.into(x, w)?;
        let to_end = dx.min(self.len as f64 - dx);
        let r = (self.len as f64 / 4.0).clamp(1.0, 10.0);
        let u = smoothstep(0.0, r, to_end);
        Some(self.front + (d - self.front) * (1.0 - u).powf(self.edge_exponent))
    }
    /// The shelf's height at a point of the plan, zero off it: level, rising a little to
    /// the back.
    fn height(&self, x: f64, z: f64, w: f64, d: f64) -> f64 {
        match self.edge(x, w, d) {
            Some(edge) if z >= edge => {
                let dx = self.into(x, w).unwrap_or(0.0) - self.len as f64 / 2.0;
                self.top + self.tilt * dx + self.rise * (z - edge)
            }
            _ => 0.0,
        }
    }
}

/// Whether two stretches of the ring, `(start, length)`, stand at least `gap` apart.
fn apart(a: (i64, i64), b: (i64, i64), gap: i64, w: i64) -> bool {
    (b.0 - a.0).rem_euclid(w) >= a.1 + gap && (a.0 - b.0).rem_euclid(w) >= b.1 + gap
}

/// Open a hall under every shelf: from the level in front of its mouth, back no deeper
/// than the camera sees, under the shelf less a slab, arched across bays between
/// pillars, the back wall rounding into the ceiling.
fn halls(b: &mut Build) {
    let (w, d) = (b.g.w, b.g.d);
    let added = b.foreground_depth();
    let slab = b.v(b.t.slab_m).max(2);
    let span = (b.v(b.t.hall_span_m).max(8)) as i64;
    let shelves = b.shelves.clone();
    let surf = b.ground.clone();
    let at = |x: i64, z: i32| surf[(z.clamp(0, d - 1) as i64 * w + x.rem_euclid(w)) as usize];
    let mut carved = 0usize;
    let mut halls = 0usize;
    for s in &shelves {
        // Flanks at both ends bear the shelf; pillars split what lies between into bays.
        let flank = (b.v(b.t.pillar_m[0]) * 2 / 3) as i64;
        let open = s.len - 2 * flank;
        if open < 8 {
            continue;
        }
        let bays = ((open + span - 1) / span).max(1);
        let pillar = if bays > 1 { b.draw(b.t.pillar_m) as i64 } else { 0 };
        let bay = (open - pillar * (bays - 1)) as f64 / bays as f64;
        let hall = s.hall as f64;
        let before = carved;
        for dx in 0..open {
            let x = s.x0 + flank + dx;
            let u = dx as f64 + 0.5;
            let k = (u / (bay + pillar as f64)).floor();
            let into = u - k * (bay + pillar as f64);
            if into > bay {
                continue;
            }
            // The mouth: the first row back from the glass where the shelf stands, and
            // the level in front of it, which the hall's floor carries on from.
            let Some(mouth) = (0..d).find(|&z| at(x, z) >= s.top as i32 - slab) else {
                continue;
            };
            // Where a shelf reaches the front of the massif's plan, the glass cuts it
            // sheer on a map without a lowland and its hall opens at the glass. In front
            // of an added lowland the same face stands free and erosion rounds its lip,
            // so the row in front of the mouth stands most of the way up the face. Walk
            // down the face onto the lowland, a few rows at most: the hall's floor
            // carries on from its foot and the lip over it is cut through, leaving the
            // shelf's edge as its lintel. Behind the lowland's edge nothing changes.
            let mut lip = mouth;
            if mouth > 0 {
                lip -= 1;
                let most = (b.v(b.t.warp_m) + 2).max(1);
                while lip > 0
                    && mouth - lip < most
                    && ((lip - 1) as f64) < added
                    && at(x, lip - 1) < at(x, lip) - 1
                {
                    lip -= 1;
                }
            }
            let floor = if mouth > 0 { at(x, lip) } else { b.base[x.rem_euclid(w) as usize].round() as i32 };
            let start = if mouth > 0 { lip + 1 } else { 0 };
            // A hall stands above the water: its floor is dry ground, not a flooded bowl.
            let floor = floor.max(b.water_y);
            let arch = (hall * b.t.hall_arch_share).min(bay / 2.0);
            let to_side = into.min(bay - into);
            let head = hall - round_in(arch, to_side);
            // Every wall flares into the floor.
            let foot = round_in(b.t.hall_foot_flare, to_side).round() as i32;
            let deep = ((b.t.hall_depth_factor * head) as i32).min(d - 4 - mouth);
            for z in start..mouth + deep {
                let fl = floor + ((z - start) as f64 * b.t.hall_floor_rise) as i32;
                let to_back = (mouth + deep - z) as f64 - 0.5;
                let ceil = (floor as f64 + head - round_in(head * b.t.hall_back_round, to_back)) as i32;
                let ceil = ceil.min(at(x, z) - slab);
                for y in fl + 1 + foot..=ceil {
                    if b.g.solid(x, y, z) && b.g.tag(x, y, z) == Tag::Ground {
                        b.g.clear(x, y, z);
                        carved += 1;
                    }
                }
            }
        }
        if carved > before {
            halls += 1;
        }
    }
    b.report.halls = halls;
    b.report.carved = carved;
}

/// Span a saddle along the back wall with an arch: a deck from one mass to the next,
/// its underside vaulted, sky under it. Sitting against the wall, it hides no floor.
fn arches(b: &mut Build) {
    let (w, d) = (b.g.w, b.g.d);
    let t = b.t;
    let count = b.count(t.arches);
    let deck = b.v(t.arch_m).max(3);
    let window = b.v(t.arch_window_m).max(4);
    let (smin, smax) = (b.v(t.arch_span_m[0]).max(6) as i64, b.v(t.arch_span_m[1]) as i64);
    let (bmin, bmax) = (b.v(t.arch_depth_m[0]).max(3), b.v(t.arch_depth_m[1]));
    let bmax = bmax.max(bmin).min(d / 2);
    // On a torus leave a full deck's reach of massif behind the arch: the old back
    // wall is now the scarp's face, and must not carry the arch's window.
    let rear = if b.torus() { d - bmax } else { d };
    if b.torus() && (bmax < bmin || rear < bmax + (t.arch_widen + t.arch_widen_waver).ceil() as i32) {
        return; // The complete deck, including its widened abutments, cannot fit inland.
    }
    // Each column's highest ground within the deck's reach, in its placement band.
    let back: Vec<i32> = (0..w)
        .map(|x| (rear - bmax..rear).map(|z| b.ground_at(x, z)).max().unwrap_or(0))
        .collect();
    let sky = |x: i64| back[x.rem_euclid(w) as usize];
    // No deck over the stream's trough, whose feet would dam it, nor over the lake, which
    // must stand open to the sky.
    let stream: Vec<bool> = (0..w)
        .map(|x| {
            (rear - bmax..rear).any(|z| {
                let i = (z as i64 * w + x) as usize;
                b.stream[i] || b.lake[i]
            })
        })
        .collect();
    // Every saddle an arch could span: both abutments solid masses at least as high as
    // the deck, the window under the middle of it at least `window` clear.
    let mut spans: Vec<(i64, i64, i32, i32)> = Vec::new();
    for xa in 0..w {
        for len in smin..=smax.max(smin) {
            let xb = xa + len;
            let top = sky(xa).min(sky(xb)) - 1;
            if sky(xa - 1) < top || sky(xb + 1) < top || (xa..=xb).any(|x| stream[x.rem_euclid(w) as usize]) {
                continue;
            }
            // The middle half of the span must clear the window; toward the abutments
            // the underside comes down to meet whatever stands there.
            let valley = (xa + len / 4..=xb - len / 4).map(sky).max().unwrap_or(top);
            let clear = top - deck - valley;
            if clear >= window {
                spans.push((xa, len, top, clear));
            }
        }
    }
    let mut made: Vec<(i64, i64)> = Vec::new();
    let gap = b.v(t.arch_gap_m) as i64;
    for _ in 0..count {
        let open: Vec<&(i64, i64, i32, i32)> = spans
            .iter()
            .filter(|s| made.iter().all(|&m| apart(m, (s.0, s.1 + 1), gap, w)))
            .collect();
        if open.is_empty() {
            break;
        }
        // Prefer a generous window, not the deepest gorge.
        let best = open.iter().map(|s| s.3.min(3 * window)).max().unwrap_or(0);
        let good: Vec<&&(i64, i64, i32, i32)> = open.iter().filter(|s| s.3.min(3 * window) >= best - 2).collect();
        let &&(xa, len, top, clear) = good[b.rng.int(0, good.len() as i64 - 1) as usize];
        let reach = b.rng.int(bmin as i64, bmax as i64) as i32;
        let under = (top - deck) as f64;
        // No two arches alike: a round, flat or pointed vault, a deck that humps or sags,
        // a gentle waver on every edge, in steps two columns wide.
        let p = b.rng.range(t.arch_vault_exponent[0], t.arch_vault_exponent[1]);
        let hump = b.rng.range(t.arch_hump[0], t.arch_hump[1]);
        let phase: [f64; 3] = [b.rng.range(0.0, 6.3), b.rng.range(0.0, 6.3), b.rng.range(0.0, 6.3)];
        let waver = |x: i64, k: usize| {
            let u = (x & !1) as f64 / 7.0;
            (u + phase[k]).sin() * 0.6 + (2.3 * u + phase[(k + 1) % 3]).sin() * 0.4
        };
        for x in xa..=xa + len {
            let v = 2.0 * (x - xa) as f64 / len as f64 - 1.0;
            let vault = 1.0 - (1.0 - v.abs().powf(p)).max(0.0).powf(1.0 / p);
            let underside = under - clear as f64 * vault + t.arch_waver * waver(x, 0);
            let top = top + (hump * (1.0 - v * v) + waver(x, 1)).round() as i32;
            // The deck widens into its abutments.
            let deep = reach + (t.arch_widen * v.abs().powi(4) + t.arch_widen_waver * waver(x, 2)).round() as i32;
            for z in rear - deep..rear {
                let ground = b.ground_at(x, z);
                let lo = (underside.round() as i32).max(ground + 1);
                // Its front top edge chamfered.
                let hi = top - i32::from(z == rear - deep);
                for y in lo..=hi {
                    if b.g.free(x, y, z) {
                        b.g.put(x, y, z, Tag::Mass);
                    }
                }
                b.arch[(z as i64 * w + x.rem_euclid(w)) as usize] = true;
            }
        }
        made.push((xa, len + 1));
    }
    b.report.arches = made.len();
}

// --- the river ----------------------------------------------------------------------------------

/// What one candidate spring's stream would be: the columns it runs through to the
/// water, and how it scores.
struct Course {
    path: Vec<(i64, i32)>,
    score: f64,
}

/// Where the stream rises and how it runs to the lake, over the worn ground `top` (voxels,
/// per column). Every column is given its cheapest way down to the
/// lake — downhill or level costs its length, climbing costs a notch cut through — never
/// across the ring's seam, which is the screen's edge. Every high, level plateau is scored
/// as a spring by the stream it would feed: how far it falls and how much of it the camera
/// sees. The best one's course, spring first.
fn route(b: &Build, top: &[f64]) -> Option<Vec<(i64, i32)>> {
    let _profile = crate::profile::founding::span("route");
    let (w, h, d) = (b.g.w, b.g.h as f64, b.g.d);
    let n = (w * d as i64) as usize;
    let col = |x: i64, z: i32| (z.clamp(0, d - 1) as i64 * w + x.rem_euclid(w)) as usize;
    let water = |i: usize| b.lake[i];
    // Seen from the camera: nothing in front rises into the ray from the column's top. A
    // torus has no fixed view, so nothing is scored for it there.
    let torus = b.torus();
    let seen = |x: i64, z: i32| -> bool {
        if torus {
            return false;
        }
        let (mut ry, mut rz) = (top[col(x, z)] + 1.01, z as f64 + 0.5);
        while rz >= 0.0 && ry < h {
            if top[col(x, rz as i32)] + 1.0 > ry {
                return false;
            }
            rz -= 0.25;
            ry += 0.125;
        }
        true
    };
    // Cheapest way down from every column, searched out from the water.
    // A voxel dropped over a lip costs about a column: the stream takes a ramp down where
    // there is one, and a fall only to save a long way round.
    let (climb_cost, fall_cost, side_cost) = (b.t.river_climb_cost, b.t.river_fall_cost, b.t.river_side_cost);
    let mut cost = vec![f64::INFINITY; n];
    let mut next = vec![usize::MAX; n];
    let mut heap = std::collections::BinaryHeap::new();
    for i in 0..n {
        if water(i) {
            cost[i] = 0.0;
            heap.push(std::cmp::Reverse((0u64, i)));
        }
    }
    let steps = [(1i64, 0i32, 1.0), (-1, 0, 1.0), (0, 1, 1.0), (0, -1, 1.0), (1, 1, 1.4), (1, -1, 1.4), (-1, 1, 1.4), (-1, -1, 1.4)];
    while let Some(std::cmp::Reverse((c, i))) = heap.pop() {
        let c = c as f64 / 1000.0;
        if c > cost[i] {
            continue;
        }
        let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
        for &(dx, dz, len) in &steps {
            // On a torus the `x` seam is no screen's edge, and the course crosses it.
            let (ax, az) = (if torus { (x + dx).rem_euclid(w) } else { x + dx }, z + dz);
            // Not off the back or the glass (the scarp's frame on a torus), and not round the
            // seam.
            if az < 0 || az >= d || ax < 0 || ax >= w {
                continue;
            }
            let a = col(ax, az);
            if water(a) {
                continue;
            }
            // Water at `a` runs into `i`: its length, a little for every voxel it drops so
            // it follows a ramp where there is one, and a notch cut for every voxel it climbs.
            let climb = (top[i] - top[a]).max(0.0);
            let fall = (top[a] - top[i] - 1.0).max(0.0);
            // And whatever the ground either side of it falls away more than the trough's
            // bank holds: water runs down the hill, not along it.
            let side: f64 = [(dz as i64, -dx as i32), (-dz as i64, dx as i32)]
                .iter()
                .filter(|&&(_, sz)| (0..d).contains(&(az + sz)))
                .map(|&(sx, sz)| (top[a] - 1.0 - top[col(ax + sx, az + sz)]).max(0.0))
                .sum();
            let ca = c + len + fall_cost * fall + climb_cost * climb + side_cost * side;
            if ca < cost[a] {
                cost[a] = ca;
                next[a] = i;
                heap.push(std::cmp::Reverse(((ca * 1000.0) as u64, a)));
            }
        }
    }
    // Springs: level plateaus in the upper half of the height over the water, room for a
    // pool. The water stands `water_level_m` over the lowest ground the lake is cut into.
    let highest = top.iter().copied().fold(0.0, f64::max);
    let low = (0..n).filter(|&i| water(i)).map(|i| top[i]).fold(f64::INFINITY, f64::min);
    let water_y = low + 1.0 + b.v(b.t.water_level_m) as f64;
    let lowest_spring = water_y + (highest - water_y) / 2.0;
    let level = |x: i64, z: i32, tol: f64| {
        (-3..=3).all(|dx| {
            (-2..=2).all(|dz| {
                let zz = z + dz;
                (1..d - 1).contains(&zz) && (top[col(x + dx, zz)] - top[col(x, z)]).abs() <= tol
            })
        })
    };
    // Its pool stays clear of the seam.
    let margin = b.v(b.t.pool_m[1]) as i64 + 3;
    // The levellest ground there is: worn ground may have no plateau flat to a voxel.
    let tol = [1.0, 2.0, 3.0]
        .into_iter()
        .find(|&tol| {
            (0..n).any(|i| {
                let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
                top[i] >= lowest_spring && cost[i].is_finite() && level(x, z, tol)
            })
        })
        .unwrap_or(3.0);
    let mut best: Option<Course> = None;
    for i in 0..n {
        let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
        if top[i] < lowest_spring || !cost[i].is_finite() || water(i) || !level(x, z, tol) {
            continue;
        }
        if !torus && (x < margin || x >= w - margin) {
            continue;
        }
        let mut path = vec![(x, z)];
        let mut j = i;
        while !water(j) && next[j] != usize::MAX {
            j = next[j];
            path.push((j as i64 % w, (j as i64 / w) as i32));
        }
        let drop = top[i] - water_y;
        let visible = path.iter().filter(|&&(x, z)| seen(x, z)).count() as f64;
        let climb: f64 = path
            .windows(2)
            .map(|p| (top[col(p[1].0, p[1].1)] - top[col(p[0].0, p[0].1)]).max(0.0))
            .sum();
        // No reward for distance: the long way round to the lake reads as the wrong way.
        let score = drop + b.t.river_visible_weight * visible - b.t.river_climb_weight * climb;
        if best.as_ref().is_none_or(|c| score > c.score) {
            best = Some(Course { path, score });
        }
    }
    best.map(|c| c.path)
}

/// **What a channel carries** under the virtual pipes, m³/s: `width` columns of water standing
/// `depth_m` deep on a bed of `bed` (soil, or anything else: rock) that falls `slope` voxels
/// per column, in steady uniform flow.
///
/// Every face across the flow carries the pipes' steady discharge per metre of face
/// ([`cubarium_rules::water::pipes::steady`]): Manning's `h^(5/3) √S / n` over the depth that
/// conducts (the water over its retention), held back by the momentum damping where the water
/// is deep, with `n`, the retention, the damping and the held film all the world's
/// (`Config::pipes`, `film_retention_*_m`, `film_hold_m`). So a channel carries by its depth
/// as well as its width and slope: twice the depth carries more than twice the flow (2^(5/3),
/// some three times, where friction alone holds it).
/// One column of width is one face, `voxel_m` across. No substep or water fidelity enters it.
pub fn channel_capacity_m3_per_s(width: f64, slope: f64, depth_m: f64, bed: Material, c: &Config) -> f64 {
    let p = crate::water::pipe_params(c);
    let m = usize::from(bed == Material::Soil);
    let conducting = depth_m - p.retain[m] * c.voxel_m;
    width * c.voxel_m * cubarium_rules::water::pipes::steady(conducting, slope, p.manning[m], &p)
}

/// The columns of width that carry `flow_m3_per_s` at `depth_m` down a bed falling `slope`
/// voxels per column: [`channel_capacity_m3_per_s`] turned round (it is linear in width).
pub fn channel_width_for(flow_m3_per_s: f64, slope: f64, depth_m: f64, bed: Material, c: &Config) -> f64 {
    flow_m3_per_s / channel_capacity_m3_per_s(1.0, slope.max(1e-6), depth_m, bed, c).max(1e-12)
}

/// The flattest fall of the bed along `course` over any `window` columns, voxels per column,
/// a voxel at most per step: the stretch that limits what the creek carries.
fn flattest_slope(b: &Build, top: &[f64], course: &[(i64, i32)], window: usize) -> f64 {
    let w = b.g.w;
    let col = |x: i64, z: i32| (z as i64 * w + x.rem_euclid(w)) as usize;
    let steps: Vec<(f64, f64)> = course
        .windows(2)
        .map(|p| {
            let len = if p[0].0 != p[1].0 && p[0].1 != p[1].1 { 1.4 } else { 1.0 };
            let drop = (top[col(p[0].0, p[0].1)] - top[col(p[1].0, p[1].1)]).clamp(0.0, 1.0);
            (drop, len)
        })
        .collect();
    if steps.len() <= window {
        let (d, l) = steps.iter().fold((0.0, 0.0), |(d, l), s| (d + s.0, l + s.1));
        return if l > 0.0 { d / l } else { 0.0 };
    }
    steps
        .windows(window)
        .map(|s| {
            let (d, l) = s.iter().fold((0.0, 0.0), |(d, l), s| (d + s.0, l + s.1));
            d / l
        })
        .fold(f64::INFINITY, f64::min)
}

/// Half the creek's flood bed, columns: wide enough to carry the stream's design flow
/// ([`Terrarium::creek_flood_share`] of the downpour swell over its base rate) down its
/// flattest stretch with the water at the banks' top ([`Section::bankfull`]), over the soil
/// the finish lays on every open floor, between `stream_width_m` and `creek_width_max_m`.
fn creek_half(b: &mut Build, top: &[f64], course: &[(i64, i32)]) -> f64 {
    let vm = b.c.voxel_m;
    let window = (b.t.creek_slope_window_m / vm).round().max(1.0) as usize;
    let slope = flattest_slope(b, top, course, window).max(b.t.creek_slope_floor);
    b.report.creek_slope = slope;
    let design = creek_design_flow(b);
    let bankfull = Section::creek(b, 1.0).bankfull() * vm;
    let width = channel_width_for(design, slope, bankfull, Material::Soil, b.c);
    let (lo, hi) = (b.t.stream_width_m / vm, (b.t.creek_width_max_m / vm).max(b.t.stream_width_m / vm));
    (width.clamp(lo, hi) / 2.0).max(1.0)
}

/// The flow the flood bed is sized for, shared by its width and the overflow's sill.
fn creek_design_flow(b: &Build) -> f64 {
    b.t.water.reentry_m3_per_s.max(b.c.reentry_m3_per_s)
        * (1.0 + b.c.climate.storm_stream_gain * b.t.creek_flood_share)
}

/// The design flood's surface at the inlet, as the row the overflow's sill tops out at.
///
/// Work upstream from the lake, face by face, with the pipes' own steady law
/// ([`cubarium_rules::water::pipes::steady`]): each reach's surface is the one at which its
/// `width` faces carry the design flow ([`creek_design_flow`]) to the reach below, over the
/// face's sill (the higher of the two floors), with the slope from the two surfaces and the
/// depth over the sill. At a fall the reach below stands under the sill, so the surface is the
/// brink's; on a flat each reach stands a little over the next, the backwater; out of a plunge
/// bowl (`bed` gives its outlet's floor, or a deeper one) the water rises over the outlet's
/// sill. `bed(k)` is the top solid row under the course at `k` and `bed_mat` its material. The
/// sill opens above this surface plus the optional margin, rounded up to the next whole voxel,
/// so a whole-voxel sill cannot open below the design flood.
fn flood_sill(b: &Build, course: &[(i64, i32)], inlet: usize, width: f64, bed_mat: Material, bed: impl Fn(usize) -> f64) -> i32 {
    let surface = flood_surface(b, course, inlet, width, bed_mat, bed);
    ((surface + b.t.overflow_margin_m / b.c.voxel_m - 1e-9).ceil() as i32 - 1).clamp(2, b.g.h - 3)
}

/// Choose the flood bed's width so the inlet's design surface plus its margin lands at a
/// whole-voxel crest. The steady surface decreases with width: invert it between the
/// configured width limits, retaining enough capacity for the bankfull design flow.
/// If no whole crest is reachable, use the limit with least extra rounding headroom.
fn aligned_flood_width(b: &Build, course: &[(i64, i32)], inlet: usize, width: f64, bed_mat: Material, bed: impl Fn(usize) -> f64) -> f64 {
    let vm = b.c.voxel_m;
    let margin = b.t.overflow_margin_m / vm;
    let bankfull = Section::creek(b, 1.0).bankfull() * vm;
    let needed = channel_width_for(creek_design_flow(b), b.report.creek_slope.max(b.t.creek_slope_floor), bankfull, bed_mat, b.c);
    let hi = (b.t.creek_width_max_m / vm).max(b.t.stream_width_m / vm).max(2.0);
    let lo = (b.t.stream_width_m / vm).max(needed.min(width)).max(2.0).min(hi);
    let surface = |w| flood_surface(b, course, inlet, w, bed_mat, &bed) + margin;
    let (high, low) = (surface(lo), surface(hi));
    // Prefer the crest nearest the original section, but never above the bankfull limit.
    let target = surface(width.clamp(lo, hi)).ceil().min(high.floor());
    if target < low || target <= bed(inlet) + 1.0 + margin {
        let gap = |eta: f64| eta.ceil() - eta;
        return if gap(high) <= gap(low) { lo } else { hi };
    }
    let (mut left, mut right) = (lo, hi);
    for _ in 0..64 {
        let mid = 0.5 * (left + right);
        if surface(mid) > target { left = mid } else { right = mid }
    }
    right
}

/// Unrounded inlet surface in voxels, using exactly the same law as the sill.
fn flood_surface(b: &Build, course: &[(i64, i32)], inlet: usize, width: f64, bed_mat: Material, bed: impl Fn(usize) -> f64) -> f64 {
    let p = crate::water::pipe_params(b.c);
    let m = usize::from(bed_mat == Material::Soil);
    let (n, retain, vm) = (p.manning[m], p.retain[m], b.c.voxel_m);
    // The design flow per metre of face.
    let q = creek_design_flow(b) / (width.max(1.0) * vm);
    // The surface (cells) at which one face from a column floored at `floor` carries `q` to
    // a reach below standing at `down` over a floor at `floor_down` (`None`: the lake).
    let surface_for = |floor: f64, down: Option<(f64, f64)>, lake: f64, len: f64| -> f64 {
        let (sill, below, off_own_floor) = match down {
            None => (floor, lake.max(floor), true),
            Some((fd, eta)) => {
                let sill = floor.max(fd);
                (sill, eta.max(sill), floor >= fd)
            }
        };
        let keep = if off_own_floor { retain } else { 0.0 };
        let carried = |eta: f64| pipes::steady((eta - sill - keep) * vm, (eta - below) / len, n, &p);
        let lo = below.max(sill);
        if !(q > 0.0) {
            return lo.max(floor);
        }
        let mut hi = lo + 1.0;
        while carried(hi) < q && hi - lo < f64::from(b.g.h) {
            hi = lo + 2.0 * (hi - lo);
        }
        let mut lo = lo;
        for _ in 0..64 {
            let mid = 0.5 * (lo + hi);
            if carried(mid) < q { lo = mid } else { hi = mid }
        }
        hi.max(floor)
    };
    let lake_surface = b.water_y as f64;
    let mut surface = lake_surface;
    let mut down: Option<(f64, f64)> = None;
    for k in (inlet..course.len()).rev() {
        let (x, z) = course[k];
        if b.lake[(z as i64 * b.g.w + x.rem_euclid(b.g.w)) as usize] {
            surface = lake_surface;
            down = None;
            continue;
        }
        let len = course.get(k + 1).map_or(1.0, |&(nx, nz)| if nx != x && nz != z { 1.4 } else { 1.0 });
        let floor = bed(k) + 1.0;
        surface = surface_for(floor, down, lake_surface, len);
        down = Some((floor, surface));
    }
    surface
}

/// A channel's cross-section, voxels: the bed `depth` under the course's ground; a flood bed
/// `half` columns either side of the thalweg, rising `thalweg` across it; banks climbing
/// over `bank` columns to stand `freeboard` over the bed.
struct Section {
    depth: f64,
    half: f64,
    thalweg: f64,
    bank: f64,
    freeboard: f64,
}

impl Section {
    fn creek(b: &Build, half: f64) -> Section {
        let vm = b.c.voxel_m;
        let depth = b.t.stream_depth_m / vm;
        Section {
            depth,
            half,
            thalweg: b.t.creek_thalweg_m / vm,
            bank: (b.t.creek_bank_m / vm).max(1.0),
            freeboard: (b.t.creek_freeboard_m / vm).max(depth),
        }
    }
    fn overflow(b: &Build) -> Section {
        let vm = b.c.voxel_m;
        let depth = b.t.overflow_depth_m / vm;
        Section {
            depth,
            half: (b.t.overflow_width_m / vm / 2.0).max(1.0),
            thalweg: b.t.creek_thalweg_m / vm,
            bank: (b.t.creek_bank_m / vm).max(1.0),
            freeboard: (b.t.creek_freeboard_m / vm).max(depth),
        }
    }
    /// The **bankfull depth**, voxels: how deep the water stands over the edge of the flood bed
    /// when it reaches the banks' top, `freeboard` over the thalweg. Deeper, it spreads up the
    /// banks and out; the thalweg's extra depth down the middle is left as margin (a bed graded
    /// down to whole voxels stands its water deeper at the foot of each step than on its mean
    /// slope).
    fn bankfull(&self) -> f64 {
        (self.freeboard - self.thalweg).max(0.0)
    }
    /// How far over the bed the ground is graded `r` columns from the thalweg: the flood
    /// bed, then the bank, then (raising only) the levee's outer face.
    fn rise(&self, r: f64, levee_run: f64) -> f64 {
        if r <= self.half {
            self.thalweg * r / self.half
        } else if r <= self.half + self.bank {
            self.thalweg + (self.freeboard - self.thalweg) * (r - self.half) / self.bank
        } else {
            self.freeboard - (r - self.half - self.bank) / levee_run
        }
    }
}

/// Lower (or raise) the heightfield to a trough's grade, and mark its columns as the
/// stream's: no arch stands on them.
///
/// A cut is taken down to the whole voxel under its grade, not rounded: a bank rounded up
/// beside a sill, or a bed rounded up over the one below it, is a dam.
fn grade(b: &mut Build, surf: &mut [f64], soft: &mut [f64], cut: Vec<Option<f64>>) {
    for (i, to) in cut.into_iter().enumerate() {
        let Some(mut to) = to else { continue };
        if to < surf[i] {
            to = to.floor();
            soft[i] = (soft[i] - (surf[i] - to)).max(0.0);
        }
        surf[i] = to;
        b.stream[i] = true;
    }
}

/// The trough a channel runs in, as the height each column is graded to (voxels), `None`
/// where it is left alone. The bed runs `s.depth` under the ground, falling a little on the
/// flat so the water moves but never more than a voxel deeper than that, from `start` (the
/// overflow's sill) if given; across it the section ([`Section::rise`]) is cut where the
/// ground stands over it and raised as a **levee** where the ground beside falls away, by
/// at most `levee_max_m` and never on an `avoid` column. Past the levee the ground is left
/// as it stands: a cliff beside the stream stays a cliff.
fn trough(b: &Build, top: &[f64], course: &[(i64, i32)], start: Option<f64>, s: &Section, avoid: &[bool]) -> Vec<Option<f64>> {
    let _profile = crate::profile::founding::span("trough");
    let (w, d) = (b.g.w, b.g.d);
    let col = |x: i64, z: i32| (z as i64 * w + x.rem_euclid(w)) as usize;
    let slope = b.t.river_bed_slope;
    let (levee_run, levee_max) = (b.t.levee_run, b.t.levee_max_m / b.c.voxel_m);
    let mut bed = Vec::with_capacity(course.len());
    for (k, &(x, z)) in course.iter().enumerate() {
        let under = top[col(x, z)] - s.depth;
        bed.push(match (k, start) {
            (0, Some(sill)) => sill,
            (0, None) => under,
            _ => {
                let (px, pz) = course[k - 1];
                let len = if px != x && pz != z { 1.4 } else { 1.0 };
                under.min(bed[k - 1] - slope * len).max(under - 1.0)
            }
        });
    }
    if start.is_none() && let Some((inlet, end, floor)) = b.creek_apron {
        for y in &mut bed[inlet..end] { *y = floor; }
    }
    let cut_reach = s.half + s.bank;
    let reach = cut_reach + s.freeboard * levee_run;
    let mut cut = vec![None; (w * d as i64) as usize];
    for z in 0..d {
        for x in 0..w {
            let i = col(x, z);
            if b.lake[i] {
                continue;
            }
            // Banks stand on the nearest reach of the bed: where the course falls steeply
            // the bed further down must not pull its banks down into a wide chute.
            let near = course
                .iter()
                .zip(&bed)
                .map(|(&(cx, cz), &y)| {
                    let dx = (x - cx).rem_euclid(w).min((cx - x).rem_euclid(w)) as f64;
                    let dz = (z - cz) as f64;
                    ((dx * dx + dz * dz).sqrt(), y)
                })
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            let Some((r, y)) = near.filter(|&(r, _)| r <= reach) else { continue };
            let to = y + s.rise(r, levee_run);
            let cuts = r <= cut_reach && to < top[i];
            let raises = to > top[i] && (r > s.half || r == 0.0) && to - top[i] <= levee_max && !avoid[i];
            if cuts || raises {
                cut[i] = Some(to);
            }
        }
    }
    cut
}

/// The overflow as routed: the inlet (an index into the creek's course), its course, its
/// sill's height (voxels) and, when it fell back to the route beside the creek, why.
type Overflow = (usize, Vec<(i64, i32)>, f64, Option<&'static str>);

/// The overflow's inlet and plunge-pool radius, shared by section sizing and routing.
fn overflow_inlet(b: &Build, top: &[f64], course: &[(i64, i32)]) -> Option<(usize, f64)> {
    if course.len() < 8 { return None; }
    let vm = b.c.voxel_m;
    let ground = |k: usize| top[(course[k].1 as i64 * b.g.w + course[k].0.rem_euclid(b.g.w)) as usize];
    if let Some(inlet) = b.inlet {
        let pool = if b.creek_inlet_pool {
            b.v(b.t.plunge_m).max(2) as f64
        } else { 0.0 };
        return Some((inlet, pool));
    }
    let fall_min = b.t.plunge_fall_m / vm;
    let highest = (1..course.len())
        .map(|k| (k, ground(k - 1) - ground(k)))
        .filter(|&(_, f)| f >= fall_min)
        .max_by(|a, b| a.1.total_cmp(&b.1));
    let result = match highest {
        Some((k, _)) => (k, b.v(b.t.plunge_m).max(2) as f64),
        None => {
            let window = (b.t.creek_slope_window_m / vm).round().max(1.0) as usize;
            let (lo, hi) = (
                (b.t.overflow_inlet_share[0] * course.len() as f64) as usize,
                ((b.t.overflow_inlet_share[1] * course.len() as f64) as usize).min(course.len() - 1),
            );
            let k = (lo.max(1)..=hi)
                .map(|k| (k, ground(k) - ground((k + window).min(course.len() - 1))))
                .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))?
                .0;
            (k, 0.0)
        }
    };
    Some(result)
}

/// Where the overflow leaves the creek and how it runs to the lake: `(inlet, course, sill)`,
/// the inlet an index into the creek's course, the course from the first column past the
/// creek's flood bed (or the plunge pool) to the lake, and the sill's height (voxels).
///
/// The inlet is the foot of the creek's highest fall when that fall earns a plunge pool —
/// the pool is where a swell lands and rises — and otherwise the head of the flattest
/// stretch within [`Terrarium::overflow_inlet_share`] of the course, where the backwater
/// stands deepest. The route is the creek's own search run again with the creek fenced off
/// and a cost for every column nearer it than `overflow_clear_m`, so the overflow follows
/// its own low line rather than shadowing the creek.
fn overflow_route(b: &Build, top: &[f64], course: &[(i64, i32)], creek: &Section) -> Option<Overflow> {
    let _profile = crate::profile::founding::span("overflow_route");
    let (w, d) = (b.g.w, b.g.d);
    let n = (w * d as i64) as usize;
    let vm = b.c.voxel_m;
    let col = |x: i64, z: i32| (z.clamp(0, d - 1) as i64 * w + x.rem_euclid(w)) as usize;
    if course.len() < 8 {
        return None;
    }
    let ground = |k: usize| top[col(course[k].0, course[k].1)];
    let (inlet, pool) = overflow_inlet(b, top, course)?;
    let (ix, iz) = course[inlet];
    // The sill, over the bed the creek runs at there (its pool's notch, a row under the
    // brim, when the inlet is a plunge pool).
    let notch = if pool > 0.0 { ground(inlet) - 1.0 } else { ground(inlet) };
    let sill = flood_sill(b, course, inlet, 2.0 * creek.half, Material::Soil, |k| if k == inlet { notch } else { ground(k) }) as f64;
    // Distance from the creek, columns.
    let dist: Vec<f64> = (0..n)
        .map(|i| {
            let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
            course
                .iter()
                .map(|&(cx, cz)| {
                    let dx = (x - cx).rem_euclid(w).min((cx - x).rem_euclid(w)) as f64;
                    let dz = (z - cz) as f64;
                    dx * dx + dz * dz
                })
                .fold(f64::INFINITY, f64::min)
                .sqrt()
        })
        .collect();
    let from_inlet = |x: i64, z: i32| {
        let dx = (x - ix).rem_euclid(w).min((ix - x).rem_euclid(w)) as f64;
        let dz = (z - iz) as f64;
        (dx * dx + dz * dz).sqrt()
    };
    // The fence: the creek, its banks and a column more, and the pool with its rim.
    let fence = creek.half + creek.bank + 1.0;
    let fenced = |i: usize| {
        let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
        dist[i] <= fence || (pool > 0.0 && from_inlet(x, z) <= pool + 2.0)
    };
    let clear = b.t.overflow_clear_m / vm;
    let (climb_cost, fall_cost, side_cost) = (b.t.river_climb_cost, b.t.river_fall_cost, b.t.river_side_cost);
    // How far from the inlet the start may lie, and the collar round the inlet past which the
    // way round keeps its full clearance from the creek.
    let reach = if pool > 0.0 { pool + 2.0 } else { fence } + 3.0;
    let collar = reach + clear;
    // Which way the creek runs round the ring below the inlet (+1 or -1 in x, 0 if it ends
    // where it left), and how far round it reaches, columns.
    let (way, span) = {
        let (mut u, mut lo, mut hi) = (0i64, 0i64, 0i64);
        for k in inlet + 1..course.len() {
            let o = (course[k].0 - course[k - 1].0).rem_euclid(w);
            u += if o > w / 2 { o - w } else { o };
            (lo, hi) = (lo.min(u), hi.max(u));
        }
        (u.signum(), if u > 0 { hi } else { -lo })
    };
    let arc = span + clear.ceil() as i64;
    let below = (course.len() - inlet) as f64;
    let depth = b.t.overflow_depth_m / vm;
    // The route to a lake from the inlet: with `other`, shut out of the creek's arc below
    // the inlet and, past the collar, out of its clearance.
    let search = |other: bool| -> Option<Vec<(i64, i32)>> {
        let shut = |i: usize| {
            if !other {
                return false;
            }
            let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
            let o = (way * (x - ix)).rem_euclid(w);
            (1..=arc).contains(&o) || (dist[i] < clear && from_inlet(x, z) > collar)
        };
        let mut cost = vec![f64::INFINITY; n];
        let mut next = vec![usize::MAX; n];
        let mut heap = std::collections::BinaryHeap::new();
        for (i, c) in cost.iter_mut().enumerate() {
            if b.lake[i] {
                *c = 0.0;
                heap.push(std::cmp::Reverse((0u64, i)));
            }
        }
        let steps = [(1i64, 0i32, 1.0), (-1, 0, 1.0), (0, 1, 1.0), (0, -1, 1.0), (1, 1, 1.4), (1, -1, 1.4), (-1, 1, 1.4), (-1, -1, 1.4)];
        while let Some(std::cmp::Reverse((c, i))) = heap.pop() {
            let c = c as f64 / 1000.0;
            if c > cost[i] {
                continue;
            }
            let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
            for &(dx, dz, len) in &steps {
                // The way round crosses the ring's seam; the route beside the creek, as it
                // always has, does not.
                let (ax, az) = (if other || b.torus() { (x + dx).rem_euclid(w) } else { x + dx }, z + dz);
                if az < 0 || az >= d || ax < 0 || ax >= w {
                    continue;
                }
                let a = col(ax, az);
                if b.lake[a] || fenced(a) || shut(a) {
                    continue;
                }
                let climb = (top[i] - top[a]).max(0.0);
                let fall = (top[a] - top[i] - 1.0).max(0.0);
                let side: f64 = [(dz as i64, -dx as i32), (-dz as i64, dx as i32)]
                    .iter()
                    .filter(|&&(_, sz)| (0..d).contains(&(az + sz)))
                    .map(|&(sx, sz)| (top[a] - 1.0 - top[col(ax + sx, az + sz)]).max(0.0))
                    .sum();
                let near = b.t.overflow_near_cost * (clear - dist[a]).max(0.0);
                let ca = c + len + fall_cost * fall + climb_cost * climb + side_cost * side + near;
                if ca < cost[a] {
                    cost[a] = ca;
                    next[a] = i;
                    heap.push(std::cmp::Reverse(((ca * 1000.0) as u64, a)));
                }
            }
        }
        // Where it starts: just past the fence beside the inlet, the cheapest way on, paying
        // for any notch it must cut through ground standing over the sill.
        let r = reach.ceil() as i64;
        let start = (-r..=r)
            .flat_map(|dx| (-r as i32..=r as i32).map(move |dz| (ix + dx, iz + dz)))
            .filter(|&(x, z)| (0..d).contains(&z) && from_inlet(x, z) <= reach)
            .map(|(x, z)| (x.rem_euclid(w), z))
            .filter(|&(x, z)| cost[col(x, z)].is_finite() && !shut(col(x, z)))
            .map(|(x, z)| {
                let i = col(x, z);
                (i, cost[i] + climb_cost * (top[i] - depth - sill).max(0.0) + from_inlet(x, z))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))?
            .0;
        let (sx, sz) = (start as i64 % w, (start as i64 / w) as i32);
        // The spillway: a straight cut from the inlet out to the start, from the first column
        // past the creek's flood bed (or the pool's bowl).
        let mut path: Vec<(i64, i32)> = Vec::new();
        let (ddx, ddz) = {
            let o = (sx - ix).rem_euclid(w);
            (if o > w / 2 { o - w } else { o }, sz - iz)
        };
        let steps_n = ddx.abs().max(ddz.abs() as i64).max(1);
        let inside = if pool > 0.0 { pool } else { creek.half };
        for t in 1..steps_n {
            let x = ix + (ddx as f64 * t as f64 / steps_n as f64).round() as i64;
            let z = iz + (ddz as f64 * t as f64 / steps_n as f64).round() as i32;
            let (x, z) = (x.rem_euclid(w), z);
            let past = dist[col(x, z)] > creek.half && (pool == 0.0 || from_inlet(x, z) > inside);
            if past && path.last() != Some(&(x, z)) {
                path.push((x, z));
            }
        }
        let mut j = start;
        path.push((sx, sz));
        while !b.lake[j] && next[j] != usize::MAX {
            j = next[j];
            path.push((j as i64 % w, (j as i64 / w) as i32));
        }
        if !b.lake[j] || path.len() < 3 {
            return None;
        }
        Some(path)
    };
    if !b.t.overflow_other_way {
        return Some((inlet, search(false)?, sill, None));
    }
    let why = if way == 0 {
        "the creek ends where it left the inlet, round the ring"
    } else if arc >= w - 1 {
        "the creek runs most of the way round the ring"
    } else {
        match search(true) {
            Some(path) if path.len() as f64 <= b.t.overflow_far_max * below => return Some((inlet, path, sill, None)),
            Some(_) => "the other way round is longer than overflow_far_max",
            None => "the other way round reaches no lake",
        }
    };
    Some((inlet, search(false)?, sill, Some(why)))
}

/// The stream in voxels, along the graded course: a pool at the spring, the creek's bed made
/// sure after rounding to whole voxels with a plunge pool under every fall that earns one,
/// and the overflow from its sill (see [`channel`]).
fn river(b: &mut Build) -> Option<(u32, u32, u32)> {
    let (w, h) = (b.g.w, b.g.h);
    let path = std::mem::take(&mut b.course);
    let &(sx, sz) = path.first()?;
    let top = |g: &Grid, x: i64, z: i32| (0..h).rev().find(|&y| g.solid(x, y, z)).unwrap_or(0);
    let ys = top(&b.g, sx, sz);
    b.report.river_m = path.len() as f64 * b.c.voxel_m;
    b.report.river_drop_m = (ys - b.water_y) as f64 * b.c.voxel_m;
    b.report.river = path.iter().map(|&(x, z)| (x.rem_euclid(w) as u32, z as u32)).collect();

    // The spring's pool, in the head of the trough.
    let dep = b.v(b.t.pool_depth_m).max(2);
    let rx = b.draw(b.t.pool_m).max(3);
    carve_pool(b, sx, ys, sz, rx, 2, dep);
    b.report.pools += 1;
    let spring = Some((sx.rem_euclid(w) as u32, (ys - 1) as u32, sz as u32));

    // It leaves the pool a row under the brim, so the pool's way out is the stream.
    let inlet = b.inlet;
    let notch = channel(b, &path, 1, ys - 1, Some((sx, sz, rx)), true, inlet, &[]);
    // Pool carving must not eat back through the apron that controls the inlet's
    // backwater. Preserve its open outlet beyond the inlet pool's own bowl.
    if let Some((start, end, floor)) = b.creek_apron {
        let (ix, iz) = path[start];
        let radius = b.v(b.t.plunge_m).max(2) as f64;
        for &(x, z) in &path[start + 1..end] {
            let dx = (x - ix).rem_euclid(w).min((ix - x).rem_euclid(w)) as f64;
            if b.lake[(z as i64 * w + x.rem_euclid(w)) as usize]
                || dx.hypot((z - iz) as f64) <= radius { continue; }
            let bed = floor.floor() as i32;
            let old = (1..h).find(|&y| !b.g.solid(x, y, z)).unwrap_or(h) - 1;
            for y in old.min(bed)..=bed {
                if let Some(j) = b.g.at(x, y, z) { b.g.tag[j] = Tag::Air; }
                b.g.put(x, y, z, Tag::Basin);
            }
            for y in bed + 1..h { b.g.keep(x, y, z); }
        }
    }
    let overflow = std::mem::take(&mut b.overflow);
    if notch.is_some() && !overflow.is_empty()
    {
        let k = inlet.expect("an overflow has a creek inlet");
        let width = b.report.creek_width_m / b.c.voxel_m;
        let sill = flood_sill(b, &path, k, width, Material::Soil, |j| {
            let (x, z) = path[j];
            ((1..h).find(|&y| !b.g.solid(x, y, z)).unwrap_or(h) - 1) as f64
        });
        // No lip of its own walls it off from the creek it spills from.
        let creek = std::mem::take(&mut b.creek);
        channel(b, &overflow, 0, sill, None, false, None, &creek);
        hold_sill(b, &path, k, &overflow, sill);
        b.report.overflow = overflow.iter().map(|&(x, z)| (x.rem_euclid(w) as u32, z as u32)).collect();
    }
    b.course = path;
    b.overflow = overflow;
    spring
}

/// A low saddle around the spillway, across the creek bank, the gap and the overflow's
/// first stretch. Raising just its centre leaves a route round either side. Keep the
/// flood bed and plunge bowl open; bring their outside boundary only up to the sill.
/// The overflow drops away once past that collar, with no long flat bench to throttle
/// it. A narrow approach through higher ground opens at exactly the sill.
fn hold_sill(b: &mut Build, creek: &[(i64, i32)], inlet: usize, overflow: &[(i64, i32)], sill: i32) {
    let (w, h, d) = (b.g.w, b.g.h, b.g.d);
    let centre = creek[inlet];
    let distance = |a: (i64, i32), c: (i64, i32)| {
        let dx = (a.0 - c.0).rem_euclid(w).min((c.0 - a.0).rem_euclid(w)) as f64;
        (dx * dx + ((a.1 - c.1) as f64).powi(2)).sqrt()
    };
    let half = b.report.creek_width_m / (2.0 * b.c.voxel_m);
    let pool = if inlet > 0 {
        let top = |p: (i64, i32)| (0..h).rev().find(|&y| b.g.solid(p.0, y, p.1)).unwrap_or(0);
        top(creek[inlet - 1]) - top(centre) >= b.v(b.t.plunge_fall_m).max(2)
    } else { false };
    let bowl = if pool { b.v(b.t.plunge_m).max(2) as f64 } else { 0.0 };
    let reach = distance(centre, overflow[0]) + (b.t.overflow_width_m / 2.0 + 2.0 * b.t.creek_bank_m) / b.c.voxel_m + 1.0;
    let from_creek = |p| creek.iter().map(|&c| distance(p, c)).fold(f64::INFINITY, f64::min);
    // Every face-connected path leaving the flood bed crosses this one-column collar.
    // Keep the overflow beyond it descending: a broad level bench throttles the spill.
    let boundary = |p| from_creek(p) <= half + 1.0 || (bowl > 0.0 && distance(p, centre) <= bowl + 1.0);
    for z in 0..d {
        for x in 0..w {
            let p = (x, z);
            let i = (z as i64 * w + x) as usize;
            if b.lake[i] || distance(p, centre) > reach || distance(p, centre) <= bowl
                || from_creek(p) <= half || !boundary(p) {
                continue;
            }
            let floor = (1..h).find(|&y| !b.g.solid(x, y, z)).unwrap_or(h) - 1;
            for y in floor + 1..=sill {
                // The overflow pass kept its water rows open. This saddle replaces
                // those rows with supported ground before opening the spillway above.
                if let Some(j) = b.g.at(x, y, z) { b.g.tag[j] = Tag::Air; }
                b.g.put(x, y, z, Tag::Basin);
            }
        }
    }
    // Restore the nominal sill even if an earlier creek/pool pass kept a void under
    // it. A saddle must have a solid foundation, and its course must not rise partway
    // across the raised ground. Keep the full water run above it open against tidy.
    let last = overflow.iter().rposition(|&p| {
        !b.lake[(p.1 as i64 * w + p.0.rem_euclid(w)) as usize] && distance(p, centre) <= reach && boundary(p)
    }).unwrap_or(0);
    for &(x, z) in &overflow[..=last] {
        let floor = (1..h).find(|&y| !b.g.solid(x, y, z)).unwrap_or(h) - 1;
        for y in floor.min(sill)..=sill {
            if let Some(j) = b.g.at(x, y, z) { b.g.tag[j] = Tag::Air; }
            b.g.put(x, y, z, Tag::Basin);
        }
        for y in sill + 1..h { b.g.keep(x, y, z); }
    }
    // Face-connected approach: lower a high bank too, otherwise the nominal sill can
    // be hidden behind it. Stop at the first overflow column; never cut the creek bed.
    let end = overflow[0];
    let dx = (end.0 - centre.0 + w / 2).rem_euclid(w) - w / 2;
    let dz = end.1 - centre.1;
    let steps = dx.abs().max(dz.abs() as i64).max(1);
    let mut prev = centre;
    for k in 1..=steps {
        let p = ((centre.0 + (dx as f64 * k as f64 / steps as f64).round() as i64).rem_euclid(w),
            centre.1 + (dz as f64 * k as f64 / steps as f64).round() as i32);
        for (x, z) in [p, (p.0, prev.1)] {
            for y in sill + 1..h {
                if b.g.solid(x, y, z) { b.g.keep(x, y, z); }
            }
            // Preserve the open approach against tidy, including empty cells.
            b.g.keep(x, sill + 1, z);
            b.g.keep(x, sill + 2, z);
        }
        prev = p;
    }
}

/// One channel's bed in voxels along `path` from index `first`, starting at row `bed0`: it
/// never rises and still falls a voxel every few columns, cutting no more than a voxel under
/// the ground to do it, with a lip wherever the bank beside it rounded down under the water.
/// A start standing under `bed0` is built up to it (the overflow's sill). Columns inside
/// `pool` (centre and radius around the ring; two across) are its bowl, not its bed. With
/// `plunge`, a fall of at least `plunge_fall_m` gets a plunge pool at its foot and the bed
/// leaves it a row under the brim. No lip is built on an `unlipped` column. Returns the bed
/// at index `mark`.
#[allow(clippy::too_many_arguments)]
fn channel(
    b: &mut Build,
    path: &[(i64, i32)],
    first: usize,
    bed0: i32,
    pool: Option<(i64, i32, i32)>,
    plunge: bool,
    mark: Option<usize>,
    unlipped: &[bool],
) -> Option<i32> {
    let _profile = crate::profile::founding::span("channel");
    let (w, h, d) = (b.g.w, b.g.h, b.g.d);
    let col = |x: i64, z: i32| (z as i64 * w + x.rem_euclid(w)) as usize;
    let top = |g: &Grid, x: i64, z: i32| (0..h).rev().find(|&y| g.solid(x, y, z)).unwrap_or(0);
    let fall_min = b.v(b.t.plunge_fall_m).max(2);
    let (pr, pdep) = (b.v(b.t.plunge_m).max(2), b.v(b.t.plunge_depth_m).max(1));
    let rim = b.v(b.t.creek_freeboard_m).max(1);
    // Bowls to step over: the spring's (two across), then each plunge pool (round).
    let mut bowls: Vec<(i64, i32, f64, f64)> = pool.map(|(x, z, r)| (x, z, r as f64, 2.0)).into_iter().collect();
    let mut bed = bed0;
    let mut marked = None;
    for k in first..path.len() {
        let (px, pz) = if k == 0 { path[0] } else { path[k - 1] };
        let (x, z) = path[k];
        if b.lake[col(x, z)] {
            // Into the lake: keep the last fall open.
            let mut y = bed;
            while y > 0 && !b.g.solid(x, y, z) {
                b.g.keep_air(x, y, z);
                y -= 1;
            }
            break;
        }
        // Still in a bowl: its floor is not the stream's bed.
        let in_bowl = bowls.iter().any(|&(cx, cz, rx, rz)| {
            let dx = (x - cx).rem_euclid(w).min((cx - x).rem_euclid(w)) as f64;
            let (u, v) = (dx / rx, (z - cz) as f64 / rz);
            u * u + v * v <= 1.0
        });
        if in_bowl && !(plunge && mark == Some(k) && b.creek_inlet_pool) {
            if mark == Some(k) {
                marked = Some(bed);
            }
            continue;
        }
        let mut here = top(&b.g, x, z);
        let inlet_pool = plunge && mark == Some(k) && b.creek_inlet_pool;
        if inlet_pool && let Some((_, _, floor)) = b.creek_apron {
            here = floor.floor() as i32 + 1;
        }
        if k == 0 && here < bed {
            // The overflow's sill where the ground beside the creek stands under it.
            for y in here + 1..=bed {
                b.g.put(x, y, z, Tag::Basin);
            }
            here = bed;
        }
        let lip = bed;
        let apron = if plunge { b.creek_apron.filter(|&(start, end, _)| (start..end).contains(&k)) } else { None };
        bed = apron.map_or(bed.min(here), |(_, _, floor)| floor.floor() as i32);
        if apron.is_some() && here < bed {
            for y in here + 1..=bed { b.g.put(x, y, z, Tag::Basin); }
            here = bed;
        }
        if apron.is_none() && k % b.t.river_drop_every as usize == 0 && k > 0 {
            bed = (bed - 1).max(here - 1).min(bed);
        }
        // Water only passes between cells that share a face: a diagonal step also cuts
        // the corner cell between the two, or the channel leaks at every one.
        let corner = (x != px && z != pz).then_some((x, pz));
        for (cx, cz) in [Some((x, z)), corner].into_iter().flatten() {
            if !(0..d).contains(&cz) {
                continue;
            }
            // The water's own rows are kept open even where the bed is the ground as it
            // stands: the tidy fills any one-wide slot, and the bottom of a V is one.
            let t = top(&b.g, cx, cz);
            for y in bed + 1..=t.max(bed + 2) {
                b.g.keep(cx, y, cz);
            }
            b.g.put(cx, bed, cz, Tag::Basin);
        }
        // Where the ground beside the bed dips a voxel or two under the water, a lip:
        // erosion wore the bank down there. A deeper drop is a fall the route chose.
        let along = |cx: i64, cz: i32| {
            path[k.saturating_sub(2)..(k + 3).min(path.len())].iter().any(|&(ox, oz)| ox == cx && oz == cz)
                || corner == Some((cx, cz))
        };
        for (sx, sz) in [(1i64, 0i32), (-1, 0), (0, 1), (0, -1)] {
            let (nx, nz) = (x + sx, z + sz);
            if !(0..d).contains(&nz) || along(nx, nz) || b.lake[col(nx, nz)] || unlipped.get(col(nx, nz)) == Some(&true) {
                continue;
            }
            let t = top(&b.g, nx, nz);
            if t <= bed && t >= bed - 1 {
                for y in t + 1..=bed + 1 {
                    b.g.put(nx, y, nz, Tag::Basin);
                }
            }
        }
        // A fall, open from the lip down.
        for y in here + 1..=lip {
            b.g.keep_air(x, y, z);
        }
        // A plunge pool under a fall that earns one: the water it drops lands in a bowl,
        // rimmed to stand the creek's freeboard over its notch, and leaves a row under
        // the brim.
        if plunge && k > first && (lip - here >= fall_min || inlet_pool) {
            carve_plunge(b, x, here, z, pr, pdep, here - 1 + rim);
            bowls.push((x, z, pr as f64, pr as f64));
            b.report.plunges += 1;
            bed = here - 1;
        }
        if mark == Some(k) {
            marked = Some(bed);
        }
    }
    marked
}

/// A plunge pool sunk into the floor at row `ys` around `(x, z)`: a bowl `r` round and `dep`
/// deep, rock-bedded two voxels round, its rim built up to row `rim` where the floor stands
/// lower. A column whose top stands more than a voxel over `ys` — the cliff the water fell
/// from — is neither undercut nor walled.
fn carve_plunge(b: &mut Build, x: i64, ys: i32, cz: i32, r: i32, dep: i32, rim: i32) {
    let h = b.g.h;
    let top = |g: &Grid, x: i64, z: i32| (0..h).rev().find(|&y| g.solid(x, y, z)).unwrap_or(0);
    let (rf, df) = (r as f64, dep as f64);
    let mut cells: Vec<(i64, i32, i32, bool)> = Vec::new();
    for xx in x - r as i64 - 2..=x + r as i64 + 2 {
        for zz in cz - r - 2..=cz + r + 2 {
            if !(0..b.g.d).contains(&zz) || top(&b.g, xx, zz) > ys + 1 {
                continue;
            }
            let i = (zz as i64 * b.g.w + xx.rem_euclid(b.g.w)) as usize;
            // The lake is left alone, and so is a channel's graded trough: the creek leaves
            // the pool across its whole flood bed, and the overflow's sill keeps its height.
            let (lake, graded) = (b.lake[i], b.stream[i]);
            if lake {
                continue;
            }
            let (u, v) = ((xx - x) as f64, (zz - cz) as f64);
            let plan = (u / rf).powi(2) + (v / rf).powi(2);
            let ring = (u / (rf + 2.0)).powi(2) + (v / (rf + 2.0)).powi(2);
            for yy in ys - dep - 2..=rim.max(ys) {
                let s = (ys - yy).max(0) as f64;
                let inner = plan + (s / df).powi(2);
                let outer = ring + (s / (df + 2.0)).powi(2);
                if inner <= 1.0 {
                    cells.push((xx, yy, zz, true));
                } else if outer <= 1.0 && (!graded || b.g.solid(xx, yy, zz)) {
                    cells.push((xx, yy, zz, false));
                }
            }
        }
    }
    for (xx, yy, zz, open) in cells {
        if open {
            b.g.keep(xx, yy, zz);
        } else {
            b.g.put(xx, yy, zz, Tag::Basin);
        }
    }
}

/// A bowl sunk into the floor at row `ys`, rock-bedded two voxels round, with open sky
/// kept over it.
fn carve_pool(b: &mut Build, x: i64, ys: i32, cz: i32, rx: i32, r: i32, dep: i32) {
    let (xf, rf, df) = (rx as f64, r as f64, dep as f64);
    for xx in x - rx as i64 - 2..=x + rx as i64 + 2 {
        for zz in cz - r - 2..=cz + r + 2 {
            for yy in ys - dep - 2..=ys {
                let (u, v, s) = ((xx - x) as f64, (zz - cz) as f64, (ys - yy) as f64);
                let inner = (u / xf).powi(2) + (v / rf).powi(2) + (s / df).powi(2);
                let outer = (u / (xf + 2.0)).powi(2) + (v / (rf + 2.0)).powi(2) + (s / (df + 2.0)).powi(2);
                if inner <= 1.0 {
                    b.g.keep(xx, yy, zz);
                } else if outer <= 1.0 {
                    b.g.put(xx, yy, zz, Tag::Basin);
                }
            }
            let (u, v) = ((xx - x) as f64 / xf, (zz - cz) as f64 / rf);
            if u * u + v * v <= 1.0 {
                for yy in ys + 1..b.g.h {
                    b.g.keep_air(xx, yy, zz);
                }
            }
        }
    }
}

// --- finish ---------------------------------------------------------------------------------------


fn finish(b: &mut Build) {
    let c = b.c;
    let fixed: Vec<bool> = b
        .g
        .tag
        .iter()
        .map(|&t| matches!(t, Tag::Keep | Tag::Basin))
        .collect();
    b.report.tidied = crate::tidy::tidy(c, &mut b.g.mat, &fixed, 32);
    for i in 0..b.g.mat.len() {
        if b.g.mat[i].is_solid() && b.g.tag[i] == Tag::Air {
            b.g.tag[i] = Tag::Mass;
        }
        if !b.g.mat[i].is_solid() && !matches!(b.g.tag[i], Tag::Keep) {
            b.g.tag[i] = Tag::Air;
        }
    }
    b.report.unsupported = unsupported(b);
    soil(b);
}

/// Remove every solid with no face-connected path to the floor. A piece the tidy cut
/// loose, or a pad whose face was cut away behind it, does not hang in the air.
fn unsupported(b: &mut Build) -> usize {
    let _profile = crate::profile::founding::span("unsupported");
    let tags = &mut b.g.tag;
    remove_unsupported(b.c, &mut b.g.mat, |i| tags[i] = Tag::Air)
}

/// Shared face-connected support removal; does not invent surface soil.
pub(crate) fn remove_unsupported(c: &Config, material: &mut [Material], mut on_remove: impl FnMut(usize)) -> usize {
    let n = material.len();
    let mut seen = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    for x in 0..c.width as i64 {
        for z in 0..c.depth {
            let i = c.index(x, 0, z);
            if material[i].is_solid() {
                seen[i] = true;
                stack.push(i);
            }
        }
    }
    while let Some(i) = stack.pop() {
        let (x, y, z) = c.coords(i);
        let (x, y, z) = (x as i64, y as i32, z as i32);
        for (dx, dy, dz) in [(-1, 0, 0), (1, 0, 0), (0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1)] {
            if y + dy >= 0 && y + dy < c.height as i32
                && let Some(j) = c.index_at(x + dx, (y + dy) as u32, i64::from(z + dz))
                && !seen[j]
                && material[j].is_solid()
            {
                seen[j] = true;
                stack.push(j);
            }
        }
    }
    let mut removed = 0;
    for i in 0..n {
        if material[i].is_solid() && !seen[i] {
            material[i] = Material::Air;
            on_remove(i);
            removed += 1;
        }
    }
    removed
}

/// Soil on every open floor: the top `soil_m` of each solid run under open air, except
/// where water is held by rock.
fn soil(b: &mut Build) {
    let shallow = b.v(b.t.soil_m).max(1);
    let deep = b.v(b.t.grove_soil_m).max(shallow);
    let r = b.v(b.t.grove_radius_m).max(1);
    let (w, h, d) = (b.g.w, b.g.h, b.g.d);
    for z in 0..d {
        for x in 0..w {
            for y in (2..h).rev() {
                let Some(i) = b.g.at(x, y, z) else { continue };
                if !b.g.mat[i].is_solid() || b.g.solid(x, y + 1, z) {
                    continue;
                }
                let depth = if level(&b.g, x, y, z, r) { deep } else { shallow };
                for k in 0..depth {
                    let Some(j) = b.g.at(x, y - k, z) else { break };
                    if b.g.mat[j] == Material::Soil {
                        continue;
                    }
                    if b.g.mat[j] != Material::Rock || b.g.tag[j] == Tag::Basin || y - k < 2 {
                        break;
                    }
                    b.g.mat[j] = Material::Soil;
                }
            }
        }
    }
}

/// Whether the floor at `(x, y, z)` is gentle ground that gathers soil: at `r / 2` round
/// it, six of the eight neighbours inside the walls have a floor within two voxels of it.
fn level(g: &Grid, x: i64, y: i32, z: i32, r: i32) -> bool {
    let floor_near = |x: i64, z: i32| (y - 2..=y + 2).any(|yy| g.solid(x, yy, z) && !g.solid(x, yy + 1, z));
    let k = (r / 2).max(1);
    let (mut inside, mut near) = (0, 0);
    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
        let nx = x + (dx * k) as i64;
        let Some(nz) = g.wz(z + dz * k) else { continue };
        inside += 1;
        near += i32::from(floor_near(nx, nz));
    }
    near >= inside - 2
}

/// Grove sites for the tallest trees: soil `grove_soil_m` deep, `grove_headroom_m` clear
/// over it, and no solid within `grove_radius_m` from half that height up, where a crown
/// spreads. Returns the sites, a crown's width apart, and the floor cells any one could
/// stand on.
fn groves(b: &Build) -> (usize, usize) {
    let _profile = crate::profile::founding::span("groves");
    let (w, h, d) = (b.g.w, b.g.h, b.g.d);
    let head = b.v(b.t.grove_headroom_m);
    let r = b.v(b.t.grove_radius_m);
    let soil = b.v(b.t.grove_soil_m);
    let is_soil = |x: i64, y: i32, z: i32| b.g.at(x, y, z).is_some_and(|i| b.g.mat[i] == Material::Soil);
    let mut cells: Vec<(i64, i32)> = Vec::new();
    for z in 0..d {
        for x in 0..w {
            for y in 2..h {
                if !is_soil(x, y, z) || b.g.solid(x, y + 1, z) {
                    continue;
                }
                // Roots need air: at least the upper half of the root depth stands above the
                // water table. (How much saturation a species bears is its own
                // `establish_saturated_max`; this is the measure until the vaulttree has one.)
                if y + head >= h || y - soil / 2 + 1 < b.water_y || !(1..soil).all(|k| is_soil(x, y - k, z)) || (1..=head).any(|k| b.g.solid(x, y + k, z)) {
                    continue;
                }
                let crown = (-r..=r).all(|dz| {
                    (-r..=r).all(|dx| {
                        if dx * dx + dz * dz > r * r {
                            return true;
                        }
                        b.g.wz(z + dz).is_some_and(|zz| (y + head / 2..=y + head).all(|yy| !b.g.solid(x + dx as i64, yy, zz)))
                    })
                });
                if crown {
                    cells.push((x, z));
                }
            }
        }
    }
    let mut sites: Vec<(i64, i32)> = Vec::new();
    for &(x, z) in &cells {
        let far = sites.iter().all(|&(sx, sz)| {
            let o = (x - sx).rem_euclid(w);
            let o = o.min(w - o);
            let dz = if b.torus() { cubarium_rules::wrap::Wrap::torus(w as u32, d as u32).dz(sz as i64, z as i64) } else { (z - sz) as i64 };
            o * o + dz.pow(2) >= (4 * r * r) as i64
        });
        if far {
            sites.push((x, z));
        }
    }
    (sites.len(), cells.len())
}

/// The lake's datum: its lowest floor, where the drain sits, and the row the water
/// stands at. `rim` is the drain's column.
fn datum(b: &Build) -> LakeDatum {
    let (w, d) = (b.g.w, b.g.d);
    let low = (0..(w * d as i64) as usize)
        .filter(|&i| b.lake[i])
        .min_by_key(|&i| {
            let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
            (0..b.g.h).take_while(|&y| b.g.solid(x, y, z)).count()
        });
    let Some(i) = low else {
        return LakeDatum::default();
    };
    let (x, z) = (i as i64 % w, (i as i64 / w) as i32);
    let floor = (0..b.g.h).take_while(|&y| b.g.solid(x, y, z)).count() as i32 - 1;
    LakeDatum {
        floor_y: floor,
        level_y: b.water_y - 1,
        rim: (x as usize, z as usize),
    }
}

/// Floor cells — solid with open air above — and how many of them the camera sees: a ray
/// from each one toward the viewer rises half a voxel per voxel of depth and must leave
/// through the front glass or the sky without entering a solid. The rule the terrarium
/// is built to, measured.
pub fn floor_visibility(world: &World) -> (usize, usize) {
    let c = world.config();
    let solid = |x: i64, y: f64, z: f64| -> bool {
        if y < 0.0 || y >= c.height as f64 || z < 0.0 || z >= c.depth as f64 {
            return false;
        }
        world.material[c.index(x, y as u32, z as u32)].is_solid()
    };
    let (mut seen, mut all) = (0, 0);
    for i in 0..world.material.len() {
        if !world.material[i].is_solid() {
            continue;
        }
        let (x, y, z) = c.coords(i);
        if y + 1 >= c.height || world.material[c.index(x as i64, y + 1, z)].is_solid() {
            continue;
        }
        all += 1;
        let (mut ry, mut rz) = (y as f64 + 1.01, z as f64 + 0.5);
        let mut open = true;
        while rz >= 0.0 && ry < c.height as f64 {
            if solid(x as i64, ry, rz) {
                open = false;
                break;
            }
            rz -= 0.25;
            ry += 0.125;
        }
        if open {
            seen += 1;
        }
    }
    (seen, all)
}

/// **How the terrain steps across the seams and inside them** (WRAP-TERRAIN's seam check,
/// `design/wrap-both-ways-plan-2026-10-23.md` §5.1). Each column's height is its highest solid
/// voxel; a step is the absolute difference between two face-neighbouring columns, voxels. A
/// **line** is every step between two neighbouring columns of rows (along `x`) or of
/// columns (along `z`): the `x` seam is the line from column `width - 1` to column `0`, the `z`
/// seam (a torus only) the line from row `depth - 1` to row `0`, and every other line is inside.
///
/// - `seam_*` is the 99th percentile of the seam line's steps; `inside_*` the 99th percentile of
///   every inside step on that axis together. `seam <= inside` is the plan's check.
/// - `rank_*` is the share of inside lines whose own 99th percentile is at least the seam's:
///   the seam is a line like the others when this is not near zero. A seam line that a
///   designed feature (a shelf's sheer side, a spire) happens to run along is rougher than the
///   pooled figure, which mixes every line, and still ranks among the inside lines; a seam
///   that is a discontinuity ranks above every one of them (`rank = 0`).
///
/// Development diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeamSteps {
    pub seam_x: f64,
    pub inside_x: f64,
    pub rank_x: f64,
    pub seam_z: f64,
    pub inside_z: f64,
    pub rank_z: f64,
}

/// The 99th percentile of `v` (nearest rank), zero when empty.
fn p99(mut v: Vec<i32>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable();
    let k = ((v.len() as f64 * 0.99).ceil() as usize).clamp(1, v.len()) - 1;
    f64::from(v[k])
}

/// [`SeamSteps`] of a world.
pub fn seam_steps(world: &World) -> SeamSteps {
    let c = world.config();
    let (w, d) = (c.width as usize, c.depth as usize);
    let top: Vec<i32> = (0..d)
        .flat_map(|z| (0..w).map(move |x| (x, z)))
        .map(|(x, z)| (0..c.height).rev().find(|&y| world.material[c.index(x as i64, y, z as u32)].is_solid()).map_or(-1, |y| y as i32))
        .collect();
    let at = |x: usize, z: usize| top[z * w + x];
    // Lines along `x`: line `x` is the steps from column `x` to `x + 1`, one per row.
    let lines_x: Vec<Vec<i32>> = (0..w).map(|x| (0..d).map(|z| (at(x, z) - at((x + 1) % w, z)).abs()).collect()).collect();
    // Lines along `z`: line `z` is the steps from row `z` to `z + 1`; the last is the seam,
    // and a ring has none.
    let rows = if c.topology.wraps_z() { d } else { d - 1 };
    let lines_z: Vec<Vec<i32>> = (0..rows).map(|z| (0..w).map(|x| (at(x, z) - at(x, (z + 1) % d)).abs()).collect()).collect();
    let axis = |lines: &[Vec<i32>], seam: Option<usize>| -> (f64, f64, f64) {
        let Some(k) = seam else {
            return (0.0, p99(lines.concat()), 0.0);
        };
        let seam = p99(lines[k].clone());
        let inside: Vec<&Vec<i32>> = lines.iter().enumerate().filter(|&(i, _)| i != k).map(|(_, l)| l).collect();
        let pooled = p99(inside.iter().flat_map(|l| l.iter().copied()).collect());
        let rougher = inside.iter().filter(|l| p99(l.to_vec()) >= seam).count();
        (seam, pooled, rougher as f64 / inside.len().max(1) as f64)
    };
    let (seam_x, inside_x, rank_x) = axis(&lines_x, Some(w - 1));
    let (seam_z, inside_z, rank_z) = axis(&lines_z, c.topology.wraps_z().then_some(d - 1));
    SeamSteps { seam_x, inside_x, rank_x, seam_z, inside_z, rank_z }
}

/// How high the spring's water must stand to reach the lake, rows over the spring cell:
/// water poured at the spring cell falls until something holds it, spreads over what holds
/// it, and fills a hollow it cannot leave until it spills, lowest spill first, stepping to
/// face neighbours wrapped as the world wraps, until it arrives at a cell of the lake's drain
/// (the first open cell over the lake's floor). The answer is the highest row it stood at on
/// the way, less the spring cell's row: `0` when it runs down to the lake, `1` when the
/// spring's pool must brim a row over the spring cell to leave by its notch. `None` when it
/// never arrives, or the world has no spring or no lake. Read off the geometry with no
/// losses and no time: the creek's necessary condition, not the water solver's run.
/// Development diagnostics.
pub fn spring_rise_to_lake(world: &World) -> Option<u32> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let c = world.config();
    let (sx, sy, sz) = world.spring_cell?;
    if world.lake_drain.is_empty() {
        return None;
    }
    let mut lake = vec![false; c.cells()];
    for &(x, y, z) in &world.lake_drain {
        lake[c.index(i64::from(x), y, z)] = true;
    }
    let open = |i: usize| !world.material[i].is_solid();
    let plane = c.width as usize * c.depth as usize;
    let start = c.index(i64::from(sx), sy, sz);
    if !open(start) {
        return None;
    }
    // Lowest first: a pool fills its lowest cell before it rises, and a spill (a cell with
    // open, dry ground under it) lands below and is taken next.
    let (mut seen, mut wet) = (vec![false; c.cells()], vec![false; c.cells()]);
    let mut heap = BinaryHeap::new();
    heap.push(Reverse((sy, start)));
    seen[start] = true;
    let mut highest = sy;
    while let Some(Reverse((y, i))) = heap.pop() {
        highest = highest.max(y);
        if lake[i] {
            return Some(highest - sy);
        }
        // A fall: down the open column to what holds it.
        if y > 0 && open(i - plane) && !wet[i - plane] {
            let mut j = i - plane;
            while c.coords(j).1 > 0 && open(j - plane) && !wet[j - plane] && !lake[j] {
                j -= plane;
            }
            if !seen[j] {
                seen[j] = true;
                heap.push(Reverse((c.coords(j).1, j)));
            }
            continue;
        }
        wet[i] = true;
        let (x, _, z) = c.coords(i);
        let up = (y + 1 < c.height).then(|| i + plane);
        let sides = [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)]
            .map(|(dx, dz)| c.index_at(i64::from(x) + dx, y, i64::from(z) + dz));
        for j in sides.into_iter().chain([up]).flatten() {
            if !seen[j] && open(j) {
                seen[j] = true;
                heap.push(Reverse((c.coords(j).1, j)));
            }
        }
    }
    None
}

/// Whether the spring's water reaches the lake with its pool brimming at most a row over the
/// spring cell ([`spring_rise_to_lake`]): the spring rises in the head of the creek's trough
/// and leaves its pool a row under the brim, so the stream is fed without the pool flooding
/// the plateau.
pub fn spring_reaches_lake(world: &World) -> bool {
    spring_rise_to_lake(world).is_some_and(|rise| rise <= 1)
}

/// CREEK-TESTS (2026-10-19): the creek sized from its flow, its section and levee, plunge
/// pools, and the overflow. Expectations come from the capacity law as the brief states it,
/// geometry worked by hand on tiny fixtures, and the water solver itself; never from a
/// generated world's current numbers.
#[cfg(test)]
mod creek_tests {
    use super::*;

    const VM: f64 = 0.125;

    fn cfg(width: u32, height: u32, depth: u32) -> Config {
        Config {
            width,
            height,
            depth,
            voxel_m: VM,
            seed: 1,
            water_substeps: 4,
            ..Config::default()
        }
    }

    fn col(w: i64, x: i64, z: i32) -> usize {
        (z as i64 * w + x.rem_euclid(w)) as usize
    }

    fn top_row(g: &Grid, x: i64, z: i32) -> i32 {
        (0..g.h).rev().find(|&y| g.solid(x, y, z)).unwrap_or(-1)
    }

    /// The row a channel's water stands on: under its lowest open cell. (The top solid row
    /// can be a deck or a tidied voxel standing over the channel.)
    fn bed_row(g: &Grid, x: i64, z: i32) -> i32 {
        (1..g.h).find(|&y| !g.solid(x, y, z)).unwrap_or(g.h) - 1
    }

    /// Distance between two columns around the ring, columns.
    fn ring_dist(w: i64, a: (i64, i32), b: (i64, i32)) -> f64 {
        let dx = (a.0 - b.0).rem_euclid(w).min((b.0 - a.0).rem_euclid(w)) as f64;
        let dz = (a.1 - b.1) as f64;
        (dx * dx + dz * dz).sqrt()
    }

    fn dist_to(w: i64, course: &[(i64, i32)], p: (i64, i32)) -> f64 {
        course.iter().map(|&c| ring_dist(w, c, p)).fold(f64::INFINITY, f64::min)
    }

    // --- 1. the capacity law -----------------------------------------------------------------

    #[test]
    fn channel_capacity_follows_width_and_slope_and_the_width_for_a_flow_inverts_it() {
        let close = |a: f64, b: f64, tol: f64| (a - b).abs() <= tol * b.abs();
        // Friction alone (no damping, no retention, no held film): Manning per metre of face,
        // q = h^(5/3) √S / n. One column (0.125 m of face), a voxel deep (h = 0.125 m, so
        // h^(5/3) = 2^-5 = 1/32), S = 1/4 (√S = 1/2), rock n = 0.035:
        // 0.125 · (1/32) · (1/2) / 0.035 = 1 / (512 · 0.035) = 0.0558035714... m³/s.
        let bare = Config {
            film_retention_rock_m: 0.0,
            film_retention_soil_m: 0.0,
            film_hold_m: 0.0,
            pipes: crate::config::Pipes { damping_per_s: 0.0, ..Default::default() },
            ..cfg(8, 8, 8)
        };
        assert!(close(channel_capacity_m3_per_s(1.0, 0.25, 0.125, Material::Rock, &bare), 1.0 / (512.0 * 0.035), 1e-12));
        // Soil is smoother (n = 0.03): the same water carries 0.035 / 0.03 times as much.
        assert!(close(
            channel_capacity_m3_per_s(1.0, 0.25, 0.125, Material::Soil, &bare),
            1.0 / (512.0 * 0.03),
            1e-12
        ));
        // Manning's exponents: four times the slope carries twice; twice the depth 2^(5/3).
        let q = channel_capacity_m3_per_s(1.0, 0.25, 0.125, Material::Rock, &bare);
        assert!(close(channel_capacity_m3_per_s(1.0, 1.0, 0.125, Material::Rock, &bare), 2.0 * q, 1e-12));
        assert!(close(channel_capacity_m3_per_s(1.0, 0.25, 0.25, Material::Rock, &bare), 2f64.powf(5.0 / 3.0) * q, 1e-12));
        // With the world's damping (1/s, full from 0.05 m) and rock's 2 mm retention: the
        // conducting depth is h = 0.123 m, h^(7/3) = 0.0075239, friction g n² / h^(7/3) =
        // 9.80665 · 0.001225 / 0.0075239 = 1.59666 /s per m²/s, drive g h S = 9.80665 · 0.123 ·
        // 0.25 = 0.301554; the steady q solves 1.59666 q² + 1 · q = 0.301554, q = 0.222506
        // m²/s, and one column carries 0.125 · 0.222506 = 0.0278132 m³/s: half what friction
        // alone lets through.
        let c = cfg(8, 8, 8);
        assert!(close(channel_capacity_m3_per_s(1.0, 0.25, 0.125, Material::Rock, &c), 0.0278132, 1e-5));
        for vm in [0.125, 0.25] {
            let c = Config { voxel_m: vm, ..cfg(8, 8, 8) };
            for bed in [Material::Rock, Material::Soil] {
                for w in [0.5, 1.0, 3.0, 8.0] {
                    for s in [0.05, 0.125, 0.5, 1.0] {
                        for h in [0.05, 0.125, 0.375] {
                            let q = channel_capacity_m3_per_s(w, s, h, bed, &c);
                            assert!(q.is_finite() && q > 0.0, "{w} {s} {h} {vm}: {q}");
                            let back = channel_width_for(q, s, h, bed, &c);
                            assert!(close(back, w, 1e-12), "width for its own capacity: {back} vs {w}");
                            // Width carries in proportion; slope and depth carry more.
                            assert!(close(channel_capacity_m3_per_s(2.0 * w, s, h, bed, &c), 2.0 * q, 1e-12));
                            assert!(channel_capacity_m3_per_s(w, 2.0 * s, h, bed, &c) > q);
                            assert!(channel_capacity_m3_per_s(w, s, 2.0 * h, bed, &c) > q);
                        }
                    }
                }
            }
        }
        assert_eq!(channel_capacity_m3_per_s(3.0, 0.0, 0.125, Material::Rock, &c), 0.0, "a flat surface carries nothing");
        assert_eq!(channel_capacity_m3_per_s(3.0, 0.25, 0.001, Material::Rock, &c), 0.0, "nor does the retention");
        assert!(channel_width_for(0.01, 0.0, 0.125, Material::Rock, &c).is_finite(), "a flat course still gets a finite width");
    }

    /// The law is the pipes' own: a face already carrying [`pipes::steady`]'s discharge, with
    /// its in-line neighbours carrying the same, is left carrying it by a step of the solver.
    #[test]
    fn the_steady_discharge_is_the_face_laws_fixed_point() {
        let p = crate::water::pipe_params(&cfg(8, 8, 8));
        for (h_cells, s, mat) in [(0.3, 0.05, 0u8), (1.0, 0.125, 1), (2.5, 0.25, 0), (4.0, 0.5, 1)] {
            let keep = p.retain[mat as usize];
            let a = pipes::Side { bed: 10, eta: 10.0 + keep + h_cells, mat };
            let b = pipes::Side { bed: 10, eta: a.eta - s, mat };
            let q = pipes::steady(h_cells * p.voxel_m, s, p.manning[mat as usize], &p);
            assert!(q > 0.0);
            let (next, _) = pipes::face(q, q, a, b, 1e-3, &p);
            assert!((next - q).abs() <= 1e-12 * q, "h {h_cells} s {s}: steady {q}, a step leaves {next}");
        }
    }

    // --- 2. the section on a cross-slope -------------------------------------------------------

    /// Knobs for the section tests, in metres at 0.125 m: bed 3 voxels down, thalweg 1, bank
    /// 2 columns, freeboard 3, a levee at most 3.2 voxels over the ground.
    fn section_knobs() -> Terrarium {
        Terrarium {
            stream_depth_m: 0.375,
            creek_thalweg_m: 0.125,
            creek_bank_m: 0.25,
            creek_freeboard_m: 0.375,
            levee_run: 1.5,
            levee_max_m: 0.4,
            river_bed_slope: 0.2,
            ..Terrarium::SMALL
        }
    }

    const ZC: i32 = 12;

    /// A straight course along x at z = ZC on ground that rises half a voxel a column
    /// uphill (z > ZC) and falls a voxel a column downhill (z < ZC).
    fn cross_slope(c: &Config) -> (Vec<f64>, Vec<(i64, i32)>) {
        let ground = |z: i32| {
            let r = (z - ZC) as f64;
            20.0 + if r >= 0.0 { 0.5 * r } else { r }
        };
        let top = (0..(c.width * c.depth) as usize).map(|i| ground((i / c.width as usize) as i32)).collect();
        (top, (2..=29).map(|x| (x, ZC)).collect())
    }

    #[test]
    fn the_creek_banks_stand_freeboard_over_the_bed_with_a_capped_levee_only_downhill() {
        let (c, t) = (cfg(32, 48, 24), section_knobs());
        let b = Build::new(&c, &t);
        let (top, course) = cross_slope(&c);
        let s = Section::creek(&b, 2.0);
        let cut = trough(&b, &top, &course, None, &s, &vec![false; top.len()]);
        let w = b.g.w;
        // By hand: depth 3, flood bed 2 either side, bank 2 more, freeboard 3, levee cap 3.2.
        let (depth, crest, freeboard, levee_max) = (3.0, 4, 3.0, 3.2);
        // Clear of the course's ends, where the bed is still settling into its fall.
        for x in 8..=23 {
            let at = |z: i32| col(w, x, z);
            let h = |z: i32| cut[at(z)].unwrap_or(top[at(z)]);
            let bed = cut[at(ZC)].expect("the thalweg is cut");
            assert!((top[at(ZC)] - depth - 1.0..=top[at(ZC)] - depth).contains(&bed), "x {x}: bed {bed}");
            assert!(h(ZC + crest) >= bed + freeboard - 1e-9, "x {x}: uphill bank {} over bed {bed}", h(ZC + crest));
            assert!(h(ZC - crest) >= bed + freeboard - 1e-9, "x {x}: downhill bank {} over bed {bed}", h(ZC - crest));
            for z in ZC + 1..c.depth as i32 {
                assert!(h(z) <= top[at(z)] + 1e-9, "x {x} z {z}: raised {} over the uphill ground", h(z) - top[at(z)]);
            }
            for z in 0..ZC {
                assert!(h(z) - top[at(z)] <= levee_max + 1e-9, "x {x} z {z}: a levee {} high", h(z) - top[at(z)]);
            }
            assert!(h(ZC - crest) > top[at(ZC - crest)], "x {x}: no levee where the ground falls away");
            // Five out, the levee's outer face would stand 3 - 1/1.5 over the bed, 3.33 over
            // ground that has fallen five: over the cap, so the ground is left as it stands.
            assert_eq!(cut[at(ZC - 5)], None, "x {x}: a levee past its cap");
        }
    }

    #[test]
    fn a_cut_is_taken_down_to_the_whole_voxel_under_its_grade_and_a_raise_is_not() {
        let (c, t) = (cfg(32, 48, 24), section_knobs());
        let (top, course) = cross_slope(&c);
        let mut b = Build::new(&c, &t);
        let cut = trough(&b, &top, &course, None, &Section::creek(&b, 2.0), &vec![false; top.len()]);
        let (mut surf, mut soft) = (top.clone(), vec![10.0; top.len()]);
        grade(&mut b, &mut surf, &mut soft, cut.clone());
        let mut fractional = 0;
        for i in 0..top.len() {
            match cut[i] {
                Some(to) if to < top[i] => {
                    fractional += usize::from(to.fract() != 0.0);
                    assert_eq!(surf[i], to.floor(), "column {i}: graded {} for a cut to {to}", surf[i]);
                    assert!((soft[i] - (10.0 - (top[i] - surf[i]))).abs() < 1e-9, "the loose cover goes with the cut");
                    assert!(b.stream[i]);
                }
                Some(to) => {
                    assert_eq!(surf[i], to, "a levee is raised to its grade");
                    assert_eq!(soft[i], 10.0);
                    assert!(b.stream[i]);
                }
                None => assert!(surf[i] == top[i] && !b.stream[i]),
            }
        }
        assert!(fractional > 0, "the fixture never cut to a fractional grade");
    }

    // --- 3. the creek's width from its flow ----------------------------------------------------

    /// A straight course falling a quarter voxel a column, an eighth over eight columns.
    fn sized_half(q: f64, share: f64, flat: bool) -> (f64, f64) {
        let c = Config {
            reentry_m3_per_s: q,
            climate: crate::weather::Climate { storm_stream_gain: 4.0, ..Config::default().climate },
            ..cfg(32, 48, 24)
        };
        let t = Terrarium {
            stream_width_m: 0.375,
            creek_width_max_m: 1.0,
            creek_flood_share: share,
            creek_slope_window_m: 0.5,
            creek_slope_floor: 0.05,
            water: Water { reentry_m3_per_s: 0.0, ..Terrarium::SMALL.water },
            ..Terrarium::SMALL
        };
        let mut b = Build::new(&c, &t);
        let course: Vec<(i64, i32)> = (2..=29).map(|x| (x, ZC)).collect();
        let mut top = vec![0.0; (c.width * c.depth) as usize];
        let mut h = 30.0;
        for &(x, z) in &course {
            if !flat && x > 2 {
                h -= if (15..=22).contains(&x) { 0.125 } else { 0.25 };
            }
            top[col(b.g.w, x, z)] = h;
        }
        let half = creek_half(&mut b, &top, &course);
        (half, b.report.creek_slope)
    }

    #[test]
    fn the_creek_widens_with_its_flow_between_its_clamps() {
        // The flattest four columns fall an eighth of a voxel each.
        let (_, slope) = sized_half(0.01, 0.5, false);
        assert_eq!(slope, 0.125);
        // At that slope a column carries what the law gives with the water at the banks'
        // top, two voxels over the flood bed's edge (freeboard 3 over a 1-voxel thalweg), on
        // the soil the finish lays there; the design flow is the base times 1 + 4 x 0.5 = 3.
        // Five columns' worth: half of 5.
        let per_col = channel_capacity_m3_per_s(1.0, 0.125, 2.0 * VM, Material::Soil, &cfg(32, 48, 24));
        let q5 = 5.0 * per_col / 3.0;
        let (half, _) = sized_half(q5, 0.5, false);
        assert!((half - 2.5).abs() < 1e-9, "five columns' flow: half {half}");
        // Without the downpour share the same base needs 5/3 columns: the least, 3, rules.
        assert_eq!(sized_half(q5, 0.0, false).0, 1.5);
        // A trickle gets the least (stream_width_m, 3 columns), a torrent the most (8).
        assert_eq!(sized_half(1e-6, 0.5, false).0, 1.5);
        assert_eq!(sized_half(1.0, 0.5, false).0, 4.0);
        let mut last = 0.0;
        for k in 0..24 {
            let q = 1e-4 * 1.4f64.powi(k);
            let (half, _) = sized_half(q, 0.5, false);
            assert!((1.5..=4.0).contains(&half) && half >= last, "q {q}: half {half} after {last}");
            last = half;
        }
        // A dead-flat course is sized at the slope floor, not divided by zero.
        let (half, slope) = sized_half(q5, 0.5, true);
        assert_eq!(slope, 0.05);
        assert!(half.is_finite() && (1.5..=4.0).contains(&half));
    }

    // --- 4. plunge pools -------------------------------------------------------------------------

    #[test]
    fn a_high_fall_gets_a_rimmed_plunge_pool_without_undercutting_the_cliff() {
        let c = cfg(32, 32, 24);
        // A fall of 4 voxels earns a pool 3 round and 2 deep; the rim stands 3 over the notch.
        let t = Terrarium {
            plunge_fall_m: 0.5,
            plunge_m: 0.375,
            plunge_depth_m: 0.25,
            creek_freeboard_m: 0.375,
            river_drop_every: 5,
            ..Terrarium::SMALL
        };
        let mut b = Build::new(&c, &t);
        // An upper terrace (top row 20) for x < 16, a floor (top row 12) from x = 16: an
        // eight-voxel cliff the course falls over.
        let (upper, ys, foot) = (20, 12, 16i64);
        for z in 0..c.depth as i32 {
            for x in 0..c.width as i64 {
                for y in 0..=(if x < foot { upper } else { ys }) {
                    b.g.put(x, y, z, Tag::Ground);
                }
            }
        }
        let before = b.g.mat.clone();
        let path: Vec<(i64, i32)> = (4..=28).map(|x| (x, ZC)).collect();
        channel(&mut b, &path, 1, upper - 1, None, true, None, &[]);
        assert_eq!(b.report.plunges, 1);
        // The bowl at the foot: open down through the old floor, rock-bedded under it.
        let (pr, dep, rim) = (3, 2, ys - 1 + 3);
        for y in ys - dep..=ys {
            assert!(!b.g.solid(foot, y, ZC), "the pool's centre is solid at row {y}");
        }
        assert!(b.g.solid(foot, ys - dep - 1, ZC), "a bottomless pool");
        for dz in [-(pr - 1), pr - 1] {
            assert!(top_row(&b.g, foot, ZC + dz) < ys, "the pool is not {pr} round across the course");
        }
        // Its rim, just outside the bowl on the floor, stands to the creek's freeboard over
        // the notch it leaves by.
        for dz in [-(pr + 1), pr + 1] {
            assert_eq!(top_row(&b.g, foot, ZC + dz), rim, "rim at dz {dz}");
        }
        let notch = top_row(&b.g, foot + pr as i64 + 1, ZC);
        assert!((ys - 2..ys).contains(&notch), "the creek leaves the pool at row {notch}");
        // The cliff it fell from is neither undercut nor walled: every cell of the terrace
        // beside the course is as it was.
        for x in foot - pr as i64 - 2..foot {
            for z in ZC - pr - 2..=ZC + pr + 2 {
                if z == ZC {
                    continue;
                }
                for y in 0..c.height as i32 {
                    let i = b.g.at(x, y, z).unwrap();
                    assert_eq!(b.g.mat[i], before[i], "the terrace changed at ({x}, {y}, {z})");
                }
            }
        }
    }

    // --- 5. the overflow's route on generated worlds ---------------------------------------------

    struct Built<'a> {
        b: Build<'a>,
        course: Vec<(i64, i32)>,
        inlet: Option<usize>,
        overflow: Vec<(i64, i32)>,
    }

    /// `build`'s passes, keeping what `river` consumes.
    fn pipeline<'a>(c: &'a Config, t: &'a Terrarium) -> Built<'a> {
        let (b, _) = terrain(c, t);
        let (course, inlet, overflow) = (b.course.clone(), b.inlet, b.overflow.clone());
        Built { b, course, inlet, overflow }
    }

    /// Geometry-only readout; no simulation or rendering.
    #[test]
    #[ignore = "study: wide creek shapes, run by name"]
    fn wide_creek_sill_shapes() {
        let mut c = crate::world_config_from_file(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/desktop/terrarium-wide.toml"))).unwrap();
        for seed in 1..=4 {
            if std::env::var("CREEK_SHAPE_SEED").ok().is_some_and(|v| v.parse::<u64>().unwrap() != seed) { continue; }
            c.seed = seed;
            let crate::recipe::Landform::Terrarium(t) = &c.landform else { panic!("terrarium config") };
            let t = t.lake_scaled();
            let old_t = Terrarium { creek_inlet_apron_m: 0.0, ..t.clone() };
            for (label, t) in [("before", &old_t), ("after", &t)] {
                let r = pipeline(&c, t);
                let k = r.inlet.unwrap();
                let width = r.b.report.creek_width_m / c.voxel_m;
                let bed = |j: usize| bed_row(&r.b.g, r.course[j].0, r.course[j].1) as f64;
                let surface = flood_surface(&r.b, &r.course, k, width, Material::Soil, bed);
                let crest = flood_sill(&r.b, &r.course, k, width, Material::Soil, bed) + 1;
                println!("SHAPE seed={seed} arm={label} width_m={:.9} surface_vox={surface:.9} crest_vox={crest} fallback={:?}",
                    width * c.voxel_m, r.b.report.overflow_fallback);
            }
        }
    }

    fn panel(seed: u64) -> Config {
        Config { seed, ..cfg(160, 72, 24) }
    }

    /// The panel ring's shape with the knobs these tests read stated outright. `pool` keeps
    /// the plunge pools; without them the inlet is the head of a flat.
    fn overflow_knobs(pool: bool) -> Terrarium {
        Terrarium {
            stream_depth_m: 0.25,
            creek_bank_m: 0.25,
            creek_freeboard_m: 0.375,
            levee_run: 1.5,
            overflow: true,
            overflow_margin_m: 0.0,
            overflow_inlet_share: [0.15, 0.75],
            plunge_fall_m: if pool { 1.0 } else { 100.0 },
            ..Terrarium::SMALL
        }
    }

    #[test]
    fn the_overflow_leaves_over_its_sill_keeps_clear_of_the_creek_and_ends_in_the_lake() {
        let mut routed = [0; 2];
        for (v, pool) in [false, true].into_iter().enumerate() {
            let t = overflow_knobs(pool);
            for seed in 1..=4 {
                let c = panel(seed);
                let r = pipeline(&c, &t);
                let (w, g) = (r.b.g.w, &r.b.g);
                let path = &r.overflow;
                assert_eq!(r.b.report.overflow.len(), path.len());
                if path.is_empty() {
                    continue;
                }
                routed[v] += 1;
                let tag = format!("seed {seed} pool {pool}");
                let half = r.b.report.creek_width_m / (2.0 * VM);
                let fence = half + 2.0 + 1.0;
                let (last, inner) = path.split_last().unwrap();
                assert!(r.b.lake[col(w, last.0, last.1)], "{tag}: it ends at {last:?}, not in the lake");
                assert!(inner.iter().all(|&(x, z)| !r.b.lake[col(w, x, z)]), "{tag}: it reaches the lake early");
                let dist: Vec<f64> = inner.iter().map(|&p| dist_to(w, &r.course, p)).collect();
                // It starts past the creek's flood bed (with pools, past the pool's bowl).
                assert!(pool || dist.iter().all(|&d| d > half), "{tag}: on the creek's flood bed: {dist:?}");
                let out = dist.iter().position(|&d| d > fence).unwrap_or_else(|| panic!("{tag}: never leaves the fence"));
                assert!(
                    dist[out..].iter().all(|&d| d > fence),
                    "{tag}: back inside the creek's fence ({fence} columns) after leaving it: {dist:?}"
                );
                // It never climbs on its way down.
                let rows: Vec<i32> = inner.iter().map(|&(x, z)| bed_row(g, x, z)).collect();
                assert!(rows.windows(2).all(|p| p[1] <= p[0]), "{tag}: the overflow's bed climbs: {rows:?}");
                if !pool {
                    // The head of a flat inside its share of the course, and the first column
                    // standing above the creek's bed, at its design-flood control.
                    let k = r.inlet.expect("an inlet");
                    let n = r.course.len() as f64;
                    assert!(k >= (0.15 * n) as usize && k <= (0.75 * n) as usize, "{tag}: inlet {k} of {n}");
                    let expected = flood_sill(&r.b, &r.course, k, 2.0 * half, Material::Soil, |j| {
                        let (x, z) = r.course[j];
                        bed_row(g, x, z) as f64
                    });
                    assert_eq!(rows[0], expected, "{tag}: the capacity-law sill");
                }
            }
        }
        assert!(routed.iter().all(|&n| n > 0), "no overflow routed on any seed: {routed:?}");
    }

    #[test]
    fn without_the_overflow_nothing_is_cut_outside_the_creek() {
        let c = panel(1);
        let on = overflow_knobs(true);
        let off = Terrarium { overflow: false, ..on };
        let reach = |r: &Built| {
            let half = r.b.report.creek_width_m / (2.0 * VM);
            // The trough's whole reach: flood bed, bank, and the levee's outer face.
            half + 2.0 + 3.0 * 1.5 + 1.0
        };
        let beyond = |r: &Built| {
            let w = r.b.g.w;
            (0..r.b.stream.len())
                .filter(|&i| r.b.stream[i])
                .filter(|&i| dist_to(w, &r.course, (i as i64 % w, (i as i64 / w) as i32)) > reach(r))
                .count()
        };
        let with = pipeline(&c, &on);
        assert!(!with.overflow.is_empty() && beyond(&with) > 0, "the fixture's overflow cut nothing past the creek");
        let without = pipeline(&c, &off);
        assert!(without.overflow.is_empty() && without.inlet.is_none() && without.b.report.overflow.is_empty());
        assert_eq!(beyond(&without), 0, "a channel cut past the creek with the overflow off");
    }

    // --- 6. the sill holds the creek's water --------------------------------------------------

    /// The lowest row water standing in the creek at `from` must fill to reach an open cell
    /// of any `to` column, through face-connected open cells within `r` columns of `from`
    /// and never through the lake: the hydrostatic spill level, as a minimax path.
    fn spill_row(b: &Build, from: (i64, i32), to: &[(i64, i32)], r: f64) -> i32 {
        let (w, h, d) = (b.g.w, b.g.h, b.g.d);
        let target: std::collections::HashSet<(i64, i32)> = to.iter().map(|&(x, z)| (x.rem_euclid(w), z)).collect();
        let start = (from.0.rem_euclid(w), bed_row(&b.g, from.0, from.1) + 1, from.1);
        let mut done = std::collections::HashSet::new();
        let mut heap = std::collections::BinaryHeap::new();
        heap.push(std::cmp::Reverse((start.1, start)));
        while let Some(std::cmp::Reverse((m, (x, y, z)))) = heap.pop() {
            if !done.insert((x, y, z)) {
                continue;
            }
            if target.contains(&(x, z)) {
                return m;
            }
            for (dx, dy, dz) in [(1i64, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)] {
                let (nx, ny, nz) = ((x + dx).rem_euclid(w), y + dy, z + dz);
                if ny < 1 || ny >= h || nz < 0 || nz >= d || b.g.solid(nx, ny, nz) || b.lake[col(w, nx, nz)] {
                    continue;
                }
                if ring_dist(w, (nx, nz), from) <= r && !done.contains(&(nx, ny, nz)) {
                    heap.push(std::cmp::Reverse((m.max(ny), (nx, ny, nz))));
                }
            }
        }
        i32::MAX
    }

    /// Each generated overflow on the panel ring, seeds 1-4, with and without plunge pools:
    /// the world, the creek's column at the inlet, the overflow's course short of the lake,
    /// its sill row and the search radius round the inlet (out past the overflow's first
    /// column).
    fn each_overflow(mut f: impl FnMut(&str, &Build, (i64, i32), &[(i64, i32)], i32, f64)) -> usize {
        let mut n = 0;
        for pool in [false, true] {
            let t = overflow_knobs(pool);
            for seed in 1..=4 {
                let c = panel(seed);
                let r = pipeline(&c, &t);
                let Some(k) = r.inlet.filter(|_| !r.overflow.is_empty()) else { continue };
                let (w, inlet) = (r.b.g.w, r.course[k]);
                let path = &r.overflow[..r.overflow.len() - 1];
                let sill = bed_row(&r.b.g, path[0].0, path[0].1);
                f(&format!("seed {seed} pool {pool}"), &r.b, inlet, path, sill, ring_dist(w, inlet, path[0]) + 3.0);
                n += 1;
            }
        }
        n
    }

    #[test]
    fn water_over_the_overflows_sill_spills_into_it() {
        // Its first column's water row is the row over the sill: water standing in the creek
        // fills to that row and no higher to reach it, so no lip walls it off.
        let n = each_overflow(|tag, b, inlet, path, sill, r| {
            assert_eq!(spill_row(b, inlet, &path[..1], r), sill + 1, "{tag}: the way over the sill");
        });
        assert!(n > 0);
    }

    /// No path around the sill may open at a lower water level.
    #[test]
    fn water_under_the_overflows_sill_stays_out_of_it() {
        let mut leaks = Vec::new();
        let n = each_overflow(|tag, b, inlet, path, sill, r| {
            let m = spill_row(b, inlet, &path[1..], r);
            if m <= sill {
                leaks.push(format!("{tag}: sill {sill}, the overflow reached at row {m}"));
            }
        });
        assert!(n > 0);
        assert!(leaks.is_empty(), "water under the sill reaches the overflow:\n{}", leaks.join("\n"));
    }

    // --- 7. the law against the water solver ---------------------------------------------------

    /// A trench `width` columns wide cut into a rock block, its bed falling a voxel every
    /// eight columns (slope 1/8) along z, its walls three voxels high, fed `q` m³/s at its
    /// head and emptying over a fall into a sink that takes everything. After `ticks` live
    /// ticks (`water_every` 1): what came in and what reached the sink over the last quarter,
    /// and the water standing anywhere outside the trench (cells).
    fn trench(width: i64, q: f64, ticks: u32) -> (f64, f64, f64) {
        let (w, d, h) = (12u32, 40u32, 20u32);
        let c = Config { width: w, height: h, depth: d, ..cfg(w, h, d) };
        let mut world = World::empty(c.clone());
        let x0 = 4i64;
        let inside = |x: i64| (x0..x0 + width).contains(&x);
        let bed = |z: u32| 4 + z.saturating_sub(2) / 8;
        for z in 2..d {
            for x in 0..w as i64 {
                for y in 1..=bed(z) + if inside(x) { 0 } else { 3 } {
                    std::sync::Arc::make_mut(&mut world.material)[c.index(x, y, z)] = Material::Rock;
                }
            }
        }
        world.rebuild_active_sets();
        let (mut came, mut left_by_sink) = (0.0, 0.0);
        for tick in 0..ticks {
            let mut got = 0.0;
            for x in x0..x0 + width {
                // Into the head's column, stacking upward when it is full, so a trench that
                // cannot carry its inflow backs up and spills rather than refusing it.
                let mut left = q * crate::DT / width as f64;
                for y in bed(d - 1) + 1..h {
                    if left <= 1e-15 {
                        break;
                    }
                    let g = world.apply(crate::Command::AddWater { x, y, z: d - 1, volume_m3: left });
                    left -= g;
                    got += g;
                }
            }
            world.step_with(1);
            let mut sunk = 0.0;
            for z in 0..2 {
                for x in 0..w as i64 {
                    for y in 0..h {
                        let i = c.index(x, y, z);
                        sunk += world.free[i] * c.voxel_volume();
                        world.free.set(i, 0.0);
                    }
                }
            }
            world.rebuild_active_sets();
            if tick >= ticks - ticks / 4 {
                came += got;
                left_by_sink += sunk;
            }
        }
        let outside = (2..d)
            .flat_map(|z| (0..w as i64).filter(|&x| !inside(x)).flat_map(move |x| (0..h).map(move |y| (x, y, z))))
            .map(|(x, y, z)| world.free[c.index(x, y, z)])
            .sum();
        (came, left_by_sink, outside)
    }


    #[test]
    fn a_channel_sized_by_the_law_carries_its_flow_and_a_narrower_one_overtops() {
        let slope = 1.0 / 8.0;
        // Four columns' worth by the law, a voxel and a half deep over the rock: half the
        // three-voxel walls, the rest freeboard for the steps (a bed that falls a whole voxel at
        // a time stands its water deeper at the foot of each step than on its mean slope) and
        // for the trench's head, where the feed arrives at rest and stands up until it moves.
        // The width the law asks for it.
        let c = cfg(12, 20, 40);
        let q = channel_capacity_m3_per_s(4.0, slope, 1.5 * VM, Material::Rock, &c);
        let width = channel_width_for(q, slope, 1.5 * VM, Material::Rock, &c).round() as i64;
        assert_eq!(width, 4);
        let (came, out, outside) = trench(width, q, 2400);
        assert!(out >= 0.98 * came && came > 0.0, "the sized trench passed {out} of {came} m³");
        assert_eq!(outside, 0.0, "the sized trench overtopped its walls");
        // Half as wide, the same flow: each face must carry twice as much, which takes more
        // than half as deep again (h grows as q^(3/5) under friction alone, nearer q itself
        // where the damping holds deep water back): over the three-voxel walls, so it overtops.
        let (_, _, outside) = trench(width / 2, q, 2400);
        assert!(outside > 1.0, "a trench half the width carried twice its capacity ({outside} cells outside)");
    }

    #[test]
    fn the_sill_tracks_design_flow_width_backwater_and_its_margin() {
        // Friction alone, so the profile can be worked by hand: per metre of face q =
        // (h vm)^(5/3) √S / n over rock (n 0.035), vm 0.125.
        let c = Config {
            film_retention_rock_m: 0.0,
            film_retention_soil_m: 0.0,
            film_hold_m: 0.0,
            pipes: crate::config::Pipes { damping_per_s: 0.0, ..Default::default() },
            climate: crate::weather::Climate { storm_stream_gain: 2.0, ..Config::default().climate },
            ..cfg(24, 24, 8)
        };
        // The design flow (base q / 2, swollen by 1 + 2 x 0.5): four columns' worth whose free
        // outfall stands 1.5 voxels deep (across the brink face the slope is that depth over
        // one column).
        let q = channel_capacity_m3_per_s(4.0, 1.5, 1.5 * VM, Material::Rock, &c);
        let t = Terrarium {
            water: crate::recipe::Water { reentry_m3_per_s: q / 2.0, ..Terrarium::SMALL.water },
            creek_flood_share: 0.5,
            overflow_margin_m: 0.0,
            ..Terrarium::SMALL
        };
        let b = Build::new(&c, &t);
        // Eight flat reaches on a bed at row 4 (the water from row 5), the last over a free
        // outfall. Worked upstream (each reach's surface η the one whose depth η − 5 and fall
        // to the next reach carry q, solved by hand to 3 places):
        //   four columns, head to outfall: 8.206 8.086 7.951 7.794 7.605 7.367 7.039 6.500
        //   (the outfall 1.5 over the floor); the head gives sill row 8, the fifth reach row 7;
        //   eight columns (half the q per face): the head at 7.328 (row 7);
        //   twice the flow on four: the head at 9.414 (row 9);
        //   a voxel's margin over 8.206: 9.206 (row 9).
        assert_eq!(flood_sill(&b, &course(), 0, 4.0, Material::Rock, |_| 4.0), 8);
        assert_eq!(flood_sill(&b, &course(), 4, 4.0, Material::Rock, |_| 4.0), 7);
        assert_eq!(flood_sill(&b, &course(), 0, 8.0, Material::Rock, |_| 4.0), 7);
        let margin = Terrarium { overflow_margin_m: VM, ..t };
        let b = Build::new(&c, &margin);
        assert_eq!(flood_sill(&b, &course(), 0, 4.0, Material::Rock, |_| 4.0), 9);
        let more = Terrarium { water: crate::recipe::Water { reentry_m3_per_s: q, ..t.water }, ..t };
        let b = Build::new(&c, &more);
        assert_eq!(flood_sill(&b, &course(), 0, 4.0, Material::Rock, |_| 4.0), 9);
        fn course() -> Vec<(i64, i32)> {
            (2..10).map(|x| (x, 4)).collect()
        }
    }

    #[test]
    fn an_overflow_lip_leaves_the_creek_open_but_holds_on_the_other_bank() {
        let c = cfg(16, 12, 12);
        let t = Terrarium { river_drop_every: 8, ..section_knobs() };
        let mut b = Build::new(&c, &t);
        for z in 0..b.g.d {
            for x in 0..b.g.w {
                for y in 0..=4 { b.g.put(x, y, z, Tag::Mass); }
            }
        }
        let path = [(8, 6), (8, 5), (8, 4)];
        let mut creek = vec![false; (b.g.w * b.g.d as i64) as usize];
        creek[col(b.g.w, 7, 6)] = true;
        channel(&mut b, &path, 0, 4, None, false, None, &creek);
        assert_eq!(top_row(&b.g, 7, 6), 4, "the adjoining creek must stay open");
        assert_eq!(top_row(&b.g, 9, 6), 5, "the other bank needs its lip");
    }

    /// The flood fixture's head has this many columns beyond its original free brink.
    /// The apron moves the inlet upstream while preserving the same feed position.
    const FLOOD_RUN: i32 = 16;

    #[test]
    fn width_alignment_uses_the_steady_surface_and_preserves_the_margin() {
        let c = Config { climate: crate::weather::Climate { storm_stream_gain: 0.0, ..Config::default().climate }, ..cfg(24, 18, 8) };
        let design = channel_capacity_m3_per_s(5.0, 1.5, 1.5 * VM, Material::Rock, &c);
        for margin in [0.0, 0.25 * VM, VM] {
            let t = Terrarium {
                stream_width_m: 2.0 * VM,
                creek_width_max_m: 9.0 * VM,
                creek_freeboard_m: 4.0 * VM,
                creek_thalweg_m: 0.0,
                overflow_margin_m: margin,
                water: Water { reentry_m3_per_s: design, ..Terrarium::SMALL.water },
                ..Terrarium::SMALL
            };
            let mut b = Build::new(&c, &t);
            b.report.creek_slope = 1.5;
            b.lake[col(b.g.w, 6, 2)] = true;
            let course = [(6, 3), (6, 2)];
            let width = aligned_flood_width(&b, &course, 0, 5.0, Material::Rock, |_| 4.0);
            let surface = flood_surface(&b, &course, 0, width, Material::Rock, |_| 4.0);
            let sill = flood_sill(&b, &course, 0, width, Material::Rock, |_| 4.0);
            assert!((surface + margin / VM - f64::from(sill + 1)).abs() < 1e-8);
            assert!((t.stream_width_m..=t.creek_width_max_m).contains(&(width * VM)));
            assert!(channel_capacity_m3_per_s(width, b.report.creek_slope, Section::creek(&b, 1.0).bankfull() * VM, Material::Rock, &c) >= design);
        }
    }

    /// A flat rock apron below the overflow inlet, sized by the production width solver.
    /// The design flow stays the original five-column, 0.75-voxel brink discharge; the
    /// section changes. The inlet is above the apron, with separate drained creek and
    /// overflow lakes. Round the symmetric cross-section to an odd number of whole columns.
    fn flood_fixture() -> (World, Vec<(i64, i32)>, i32, f64) {
        let d = (3 + FLOOD_RUN + 1) as u32;
        let c = cfg(24, 18, d);
        // The flow whose free outfall stands 0.75 voxel deep: across the brink face the
        // slope is that depth over one column.
        let design = channel_capacity_m3_per_s(5.0, 0.75, 0.75 * VM, Material::Rock, &c);
        let mut t = Terrarium {
            water: crate::recipe::Water { reentry_m3_per_s: design / 2.0, ..Terrarium::SMALL.water },
            creek_flood_share: 0.5,
            creek_bank_m: VM,
            stream_width_m: 3.0 * VM,
            creek_width_max_m: 9.0 * VM,
            creek_inlet_apron_m: 9.0 * VM,
            overflow_width_m: 3.0 * VM,
            overflow_margin_m: 0.0,
            plunge_fall_m: 100.0,
            river_drop_every: 8,
            ..Terrarium::SMALL
        };
        let c = Config { climate: crate::weather::Climate { storm_stream_gain: 2.0, ..c.climate }, ..c };
        // Keep the flow specification independent of future defaults.
        t.water.reentry_m3_per_s = design / (1.0 + c.climate.storm_stream_gain * t.creek_flood_share);
        let mut b = Build::new(&c, &t);
        // Head to lake down x 6; the flat apron lies below the inlet.
        let creek: Vec<(i64, i32)> = (0..=3 + FLOOD_RUN).rev().map(|z| (6, z)).collect();
        let inlet_z = (t.creek_inlet_apron_m / VM).round() as i32;
        let inlet = creek.iter().position(|p| p.1 == inlet_z).unwrap();
        b.report.creek_slope = 0.75;
        b.lake[col(b.g.w, 6, 0)] = true;
        let width = (2.0 * ((aligned_flood_width(&b, &creek, inlet, 5.0, Material::Rock, |_| 4.0) - 1.0) / 2.0).round() + 1.0) as i64;
        b.report.creek_width_m = width as f64 * VM;
        let left = 6 - width / 2;
        let right = left + width - 1;
        let overflow: Vec<_> = (right + 1..=16).map(|x| (x, inlet_z)).chain((2..inlet_z).rev().map(|z| (16, z))).collect();
        for z in 0..b.g.d {
            for x in 0..b.g.w {
                let lake = (z == 0 && (left..=right).contains(&x)) || (z <= 2 && x >= 14);
                let y = if lake { 1 }
                    else if (left..=right).contains(&x) { 4 }
                    else if overflow.iter().any(|&p| ring_dist(b.g.w, (x, z), p) <= 1.0) { 3 }
                    else { 13 };
                for yy in 0..=y { b.g.put(x, yy, z, Tag::Mass); }
                b.lake[col(b.g.w, x, z)] = lake;
            }
        }
        let sill = flood_sill(&b, &creek, inlet, width as f64, Material::Rock, |_| 4.0);
        let mut unlipped = vec![false; b.lake.len()];
        for z in 0..b.g.d as i32 {
            for x in left..=right { unlipped[col(b.g.w, x, z)] = true; }
        }
        channel(&mut b, &overflow, 0, sill, None, false, None, &unlipped);
        hold_sill(&mut b, &creek, inlet, &overflow, sill);
        // The junction has one face at the inlet, not another opening into the deeper
        // backwater one reach upstream of the brink.
        for y in sill + 1..b.g.h { b.g.put(right + 1, y, inlet_z + 1, Tag::Mass); }
        let mut world = World::empty(c.clone());
        world.material = std::sync::Arc::new(b.g.mat);
        world.lake_drain = (0..b.g.d).flat_map(|z| (0..b.g.w).map(move |x| (x,z))).filter(|&(x,z)| b.lake[col(b.g.w,x,z)]).map(|(x,z)| (x as u32, 0, z as u32)).collect();
        world.rebuild_active_sets();
        (world, overflow, sill, design)
    }

    /// `multiple` times the design flow into the flood fixture's head, ramped up over the
    /// first 100 ticks (a swell, not a dam break into a dry bed), for 400 live ticks, both
    /// lakes drained every tick. Returns the share of the inflow over the last 100 ticks that
    /// reached the overflow's lake, the water left standing in the overflow short of it (m³)
    /// and the inlet column's surface at the end (cells).
    fn flood_run(fixture: &World, overflow: &[(i64, i32)], design: f64, multiple: f64) -> (f64, f64, f64) {
        let mut w = fixture.clone();
        let c = w.config.clone();
        let head = (3 + FLOOD_RUN) as u32;
        let ticks = 400;
        let (mut spilled, mut supplied) = (0.0, 0.0);
        let open: Vec<i64> = (0..c.width as i64).filter(|&x| !w.material[c.index(x, 5, head)].is_solid()).collect();
        for tick in 0..ticks {
            let ramp = (f64::from(tick + 1) / 100.0).min(1.0);
            for &x in &open {
                let mut left = ramp * design * multiple * crate::DT / open.len() as f64;
                for y in 5..c.height {
                    if left <= 1e-15 { break; }
                    let got = w.apply(crate::Command::AddWater { x, y, z: head, volume_m3: left });
                    left -= got;
                    if tick >= ticks - 100 { supplied += got; }
                }
                assert!(left < 1e-12, "the fixture must accept its entire inflow");
            }
            w.step_with(1);
            for &(x, _, z) in &fixture.lake_drain {
                for y in 0..c.height {
                    let i = c.index(x as i64, y, z);
                    if tick >= ticks - 100 && x >= 14 { spilled += w.free[i] * c.voxel_volume(); }
                    w.free.set(i, 0.0);
                }
            }
            w.rebuild_active_sets();
        }
        let wet: f64 = overflow.iter().filter(|&&(_, z)| z > 2)
            .flat_map(|&(x, z)| (0..c.height).map(move |y| (x, y, z)))
            .map(|(x, y, z)| w.free[c.index(x, y, z as u32)] * c.voxel_volume()).sum();
        let surface = 5.0 + (5..c.height).map(|y| w.free[c.index(6, y, overflow[0].1 as u32)]).sum::<f64>();
        (spilled / supplied, wet, surface)
    }

    #[test]
    fn the_design_flood_stays_in_the_creek() {
        let (fixture, overflow, sill, design) = flood_fixture();
        let (share, wet, surface) = flood_run(&fixture, &overflow, design, 1.0);
        assert!(surface <= (sill + 1) as f64, "the design flood stands at {surface:.3}, over the sill's water row {}", sill + 1);
        assert!(share < 0.01 && wet < 0.01 * design, "design flood: share {share}, overflow {wet} m³, sill {sill}");
    }

    /// The section is sized against the quantized crest, leaving a clear spill at twice
    /// the design flow even when a shallow creek's surface rises less than a voxel.
    #[test]
    fn the_design_flood_stays_in_the_creek_and_twice_it_spills_a_clear_share() {
        let (fixture, overflow, sill, design) = flood_fixture();
        let (share, wet, _) = flood_run(&fixture, &overflow, design, 1.0);
        assert!(share < 0.01 && wet < 0.01 * design, "design flood: share {share}, overflow {wet} m³, sill {sill}");
        let (share, _, surface) = flood_run(&fixture, &overflow, design, 2.0);
        assert!(share > 0.05, "twice the design flood must spill a clear share, got {share} (inlet at {surface:.3}), sill {sill}");
    }

    /// A rock chute `width` columns wide with walls six voxels high, its bed falling a voxel
    /// every eight columns along z (slope 1/8) for 70 columns, fed `q` m³/s at its head
    /// (ramped up over the first 100 ticks) and emptying over a fall into a drained sink, for
    /// 800 live ticks. Returns the share of the last 100 ticks' inflow that reached the sink,
    /// and the mean depth (cells) over two whole bed steps near its head, six steps (48
    /// columns) up from the brink at its foot, whose drawdown has died away there.
    fn chute(width: i64, q: f64) -> (f64, f64) {
        let (w, d, h) = (12u32, 72u32, 24u32);
        let c = cfg(w, h, d);
        let mut world = World::empty(c.clone());
        let x0 = 4i64;
        let inside = |x: i64| (x0..x0 + width).contains(&x);
        let bed = |z: u32| 4 + z.saturating_sub(2) / 8;
        for z in 2..d {
            for x in 0..w as i64 {
                for y in 1..=bed(z) + if inside(x) { 0 } else { 6 } {
                    std::sync::Arc::make_mut(&mut world.material)[c.index(x, y, z)] = Material::Rock;
                }
            }
        }
        world.rebuild_active_sets();
        let ticks = 800;
        let (mut came, mut sunk) = (0.0, 0.0);
        for tick in 0..ticks {
            let ramp = (f64::from(tick + 1) / 100.0).min(1.0);
            for x in x0..x0 + width {
                let mut left = ramp * q * crate::DT / width as f64;
                for y in bed(d - 1) + 1..h {
                    if left <= 1e-15 { break; }
                    let g = world.apply(crate::Command::AddWater { x, y, z: d - 1, volume_m3: left });
                    left -= g;
                    if tick >= ticks - 100 { came += g; }
                }
            }
            world.step_with(1);
            for z in 0..2 {
                for x in 0..w as i64 {
                    for y in 0..h {
                        let i = c.index(x, y, z);
                        if tick >= ticks - 100 { sunk += world.free[i] * c.voxel_volume(); }
                        world.free.set(i, 0.0);
                    }
                }
            }
            world.rebuild_active_sets();
        }
        // The bed steps down at z = 10, 18, ..., 66: z 50..=65 is two whole steps.
        let (mut depth, mut n) = (0.0, 0.0);
        for z in 50..=65u32 {
            for x in x0..x0 + width {
                depth += (bed(z) + 1..h).map(|y| world.free[c.index(x, y, z)]).sum::<f64>();
                n += 1.0;
            }
        }
        (sunk / came, depth / n)
    }

    /// The width the law gives a flow is the width at which the live pipes carry it at the
    /// depth it was sized for, and a narrower channel stands as deep as the law says the
    /// greater flow per face needs.
    #[test]
    fn a_channel_sized_by_the_law_runs_at_the_depth_it_was_sized_for() {
        let c = cfg(12, 24, 72);
        let slope = 1.0 / 8.0;
        // By hand: two voxels (0.25 m) deep over rock, 2 mm of it retained, so 0.248 m
        // conducts; friction g n² / h^(7/3) = 0.31089 (n 0.035), the damping its full 1/s, the
        // drive g h S = 0.30401: 0.31089 q² + q = 0.30401 gives q = 0.279687 m²/s, and four
        // 0.125 m columns carry 0.139844 m³/s.
        let q = 0.139_844;
        let width = channel_width_for(q, slope, 2.0 * VM, Material::Rock, &c);
        assert!((width - 4.0).abs() < 1e-4, "the law's width for four columns' flow: {width}");
        // Tolerance 0.1 voxel: a bed stepping a whole voxel every eight columns stands its
        // water about a voxel deeper at the foot of each step than at the brink of the next;
        // with the flow the same down the step the shallow end runs the steeper surface,
        // which lifts the mean depth over a smooth bed's by a second-order term, some 0.07
        // voxel at the most at these depths.
        let (passed, depth) = chute(4, q);
        assert!(passed > 0.98, "the sized chute is not running steady: it passed {passed} of its inflow");
        assert!((depth - 2.0).abs() < 0.1, "sized for 2 voxels deep, the chute runs {depth:.3} deep");
        // Three columns: each face carries a third more. The law's depth for that, by
        // bisection on the law itself (checked against the hand number above).
        let (mut lo, mut hi) = (2.0, 8.0);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if channel_capacity_m3_per_s(3.0, slope, mid * VM, Material::Rock, &c) < q { lo = mid } else { hi = mid }
        }
        let (passed, depth) = chute(3, q);
        assert!(passed > 0.98, "the narrow chute is not running steady: it passed {passed} of its inflow");
        assert!((depth - hi).abs() < 0.1, "the law wants {hi:.3} voxels on three columns, the chute runs {depth:.3}");
    }

    /// The sill stands on the live design flood: a five-column rock creek falling three
    /// voxels partway down its course, flat above and below the fall, over a free brink into
    /// a drained lake, run to steady at its design flow. At each of four inlets (at the
    /// brink, on the low flat's backwater, at the top of the fall, on the high flat's
    /// backwater) the design surface the sill is built on matches the live water, and the
    /// sill's water row stands at that surface plus the margin, rounded up to a voxel.
    #[test]
    fn the_sill_stands_on_the_live_design_flood_over_a_fall_and_a_flat() {
        let (w, h, d) = (16u32, 18u32, 24u32);
        let c = Config { reentry_m3_per_s: 0.0, ..cfg(w, h, d) };
        // Lake z 0..=2 (bed row 1), the low flat z 3..=12 (bed row 4), the high flat z
        // 13..=23 (bed row 7): course index k is z 23 - k.
        let bed = |z: i32| if z <= 2 { 1 } else if z <= 12 { 4 } else { 7 };
        let design = 0.15;
        let t = Terrarium {
            water: crate::recipe::Water { reentry_m3_per_s: design, ..Terrarium::SMALL.water },
            creek_flood_share: 0.0,
            overflow_margin_m: 0.0,
            ..Terrarium::SMALL
        };
        let course: Vec<(i64, i32)> = (2..d as i32).rev().map(|z| (6, z)).collect();
        let mut b = Build::new(&c, &t);
        for z in 0..=2 {
            for x in 0..b.g.w { b.lake[col(b.g.w, x, z)] = true; }
        }
        let lake = b.lake.clone();
        // The design surface under a sill: the least margin that lifts the sill a row is
        // what the surface stood short of the voxel boundary the sill rounded up to.
        let sill_at = |k: usize, margin_m: f64| {
            let t = Terrarium { overflow_margin_m: margin_m, ..t };
            let mut b = Build::new(&c, &t);
            b.lake = lake.clone();
            flood_sill(&b, &course, k, 5.0, Material::Rock, |j| bed(course[j].1) as f64)
        };
        let design_surface = |k: usize| {
            let row = sill_at(k, 0.0);
            let (mut lo, mut hi) = (0.0, VM);
            assert!(sill_at(k, hi) > row);
            for _ in 0..50 {
                let mid = 0.5 * (lo + hi);
                if sill_at(k, mid) > row { hi = mid } else { lo = mid }
            }
            (row + 1) as f64 - hi / VM
        };
        drop(b);
        // The live run.
        let mut world = World::empty(c.clone());
        for z in 0..d as i32 {
            for x in 0..w as i64 {
                let top = if (4..=8).contains(&x) || z <= 2 { bed(z) } else { 15 };
                for y in 1..=top {
                    std::sync::Arc::make_mut(&mut world.material)[c.index(x, y as u32, z as u32)] = Material::Rock;
                }
            }
        }
        world.rebuild_active_sets();
        for tick in 0..600 {
            let ramp = (f64::from(tick + 1) / 100.0).min(1.0);
            for x in 4..=8 {
                let mut left = ramp * design * crate::DT / 5.0;
                for y in 8..h {
                    if left <= 1e-15 { break; }
                    left -= world.apply(crate::Command::AddWater { x, y, z: d - 1, volume_m3: left });
                }
            }
            world.step_with(1);
            for z in 0..=2 {
                for x in 0..w as i64 {
                    for y in 0..h { world.free.set(c.index(x, y, z), 0.0); }
                }
            }
            world.rebuild_active_sets();
        }
        let live = |z: i32| {
            let floor = (bed(z) + 1) as u32;
            (4..=8i64).map(|x| floor as f64 + (floor..h).map(|y| world.free[c.index(x, y, z as u32)]).sum::<f64>()).sum::<f64>() / 5.0
        };
        // Tolerance: the sill's law is the face update's own fixed point, and a straight
        // rectangular channel fed evenly carries nothing across its width, so the live
        // surface should meet it up to how near steady 600 ticks come; 0.05 voxel (6 mm).
        for (z, what) in [(3, "the lake's brink"), (8, "the low flat"), (13, "the fall's brink"), (18, "the high flat")] {
            let k = (23 - z) as usize;
            let (law, here) = (design_surface(k), live(z));
            assert!((law - here).abs() < 0.05, "{what} (z {z}): the sill's design surface {law:.3}, the live flood {here:.3}");
            // The spill level over a margin: at the surface plus the margin, under a voxel more.
            for margin in [0.0, 0.3] {
                let spill = (sill_at(k, margin * VM) + 1) as f64;
                assert!(
                    spill >= here + margin - 0.05 && spill < here + margin + 1.0 + 0.05,
                    "{what}: margin {margin} voxel, spill level {spill} over a live surface {here:.3}"
                );
            }
        }
        // The backwater is there to be tracked: each flat stands higher upstream.
        assert!(live(8) > live(3) + 0.05 && live(18) > live(13) + 0.05, "no backwater on the flats");
    }

    /// The same isolation with the live water solver, including transient filling.
    #[test]
    fn the_overflow_takes_creek_water_only_once_it_stands_over_the_sill() {
        let (c, t) = (panel(1), overflow_knobs(true));
        let r = pipeline(&c, &t);
        let k = r.inlet.expect("an inlet");
        let path = &r.overflow[1..r.overflow.len() - 1];
        let (ix, iz) = r.course[k];
        let sill = bed_row(&r.b.g, r.overflow[0].0, r.overflow[0].1);
        let bed = bed_row(&r.b.g, ix, iz);
        let mut w = World::empty(c.clone());
        w.material = std::sync::Arc::new(r.b.g.mat.clone());
        w.rebuild_active_sets();
        // Forty times the base stream (1.6 cells a tick): far past anything the creek carries.
        let per_tick = 40.0 * t.water.reentry_m3_per_s * crate::DT;
        let at = |x: i64, y: i32, z: i32| c.index(x, y as u32, z as u32);
        let surface = |w: &World| (bed + 1..c.height as i32).filter(|&y| w.free[at(ix, y, iz)] > 1e-6).map(|y| y as f64 + w.free[at(ix, y, iz)]).fold(0.0, f64::max);
        let in_overflow = |w: &World| -> f64 { path.iter().flat_map(|&(x, z)| (0..c.height as i32).map(move |y| (x, y, z))).map(|(x, y, z)| w.free[at(x, y, z)]).sum() };
        let mut highest: f64 = 0.0;
        for tick in 0..400 {
            let mut left = per_tick;
            for y in bed + 1..c.height as i32 {
                if left <= 1e-15 {
                    break;
                }
                left -= w.apply(crate::Command::AddWater { x: ix, y: y as u32, z: iz as u32, volume_m3: left });
            }
            w.step_with(1);
            highest = highest.max(surface(&w));
            if in_overflow(&w) > 1e-3 {
                assert!(highest >= (sill + 1) as f64, "tick {tick}: the overflow took water with the inlet at {highest:.2}, the sill's water row is {}", sill + 1);
                return;
            }
        }
        panic!("the flood never reached the overflow (inlet at {highest:.2}, sill {sill})");
    }

    // --- 8. the overflow the other way round the ring (Wrysk 2026-10-20) ------------------------
    //
    // Hand-built flat rings fed straight to `overflow_route`. On flat ground with no soft cost
    // near the creek (`overflow_near_cost` 0) the search is pure distance, so only the hard
    // limits keep a route off the creek; every expectation below is the intent's geometry.

    /// The ring's knobs, stated outright: clearance 5 columns, no pools (flat ground has no
    /// fall to earn one), the inlet at the head of the flat in the course's second half, and
    /// `overflow_far_max` out of the way unless a test sets it.
    fn ring_knobs() -> Terrarium {
        Terrarium {
            overflow: true,
            overflow_other_way: true,
            overflow_far_max: 100.0,
            overflow_clear_m: 5.0 * VM,
            overflow_near_cost: 0.0,
            overflow_margin_m: 0.0,
            overflow_inlet_share: [0.5, 0.75],
            plunge_fall_m: 100.0,
            ..Terrarium::SMALL
        }
    }

    const RING_CLEAR: f64 = 5.0;
    /// The creek's section in these fixtures: flood bed 1 column either side, 1-column bank,
    /// so its fence is 1 + 1 + 1 = 3 columns, the start's reach 3 + 3 = 6 and the collar,
    /// reach + clearance, 11 columns from the inlet.
    const RING_COLLAR: f64 = 6.0 + RING_CLEAR;

    struct RingRoute {
        w: i64,
        course: Vec<(i64, i32)>,
        lake: Vec<bool>,
        routed: Option<Overflow>,
    }

    /// A flat ring 64 columns round and `d` deep: a straight creek along row `cz` from x 10
    /// to x 40 (running +x), into a lake across the whole depth at x 41..=48, all turned
    /// `shift` columns round the ring.
    fn ring_route(t: &Terrarium, d: u32, cz: i32, shift: i64) -> RingRoute {
        ring_route_of(t, d, cz, shift, Section { depth: 2.0, half: 1.0, thalweg: 0.0, bank: 1.0, freeboard: 3.0 })
    }

    /// [`ring_route`] for a creek of the given section.
    fn ring_route_of(t: &Terrarium, d: u32, cz: i32, shift: i64, creek: Section) -> RingRoute {
        let c = cfg(64, 24, d);
        let mut b = Build::new(&c, t);
        let w = b.g.w;
        let course: Vec<(i64, i32)> = (10..=40).map(|x| ((x + shift).rem_euclid(w), cz)).collect();
        for z in 0..b.g.d {
            for x in 41..=48 {
                b.lake[col(w, x + shift, z)] = true;
            }
        }
        let top = vec![10.0; (w * b.g.d as i64) as usize];
        let routed = overflow_route(&b, &top, &course, &creek);
        RingRoute { w, course, lake: b.lake.clone(), routed }
    }

    /// Signed run round the ring, columns, from `from` along `path`.
    fn ring_run(w: i64, from: i64, path: &[(i64, i32)]) -> i64 {
        let mut prev = from;
        let mut run = 0;
        for &(x, _) in path {
            let o = (x - prev).rem_euclid(w);
            run += if o > w / 2 { o - w } else { o };
            prev = x;
        }
        run
    }

    /// How far round the ring (+x, the creek's way in these fixtures) `x` lies past the inlet.
    fn ahead(w: i64, ix: i64, x: i64) -> i64 {
        (x - ix).rem_euclid(w)
    }

    #[test]
    fn the_other_way_round_keeps_out_of_the_creeks_arc_and_clear_of_it_past_the_collar() {
        // Shift 0: the overflow's way round crosses the seam. Shift 32: the creek does.
        for shift in [0, 32] {
            let tag = format!("shift {shift}");
            let r = ring_route(&ring_knobs(), 20, 10, shift);
            let (inlet, path, _, why) = r.routed.unwrap_or_else(|| panic!("{tag}: no overflow"));
            assert_eq!(why, None, "{tag}: fell back though the other way is open");
            let w = r.w;
            let (ix, iz) = r.course[inlet];
            let end = ahead(w, ix, r.course.last().unwrap().0);
            assert!(end > 0, "{tag}: the fixture's inlet must lie above the creek's end");
            let (last, inner) = path.split_last().unwrap();
            assert!(r.lake[col(w, last.0, last.1)], "{tag}: ends at {last:?}, not in the lake");
            assert!(inner.iter().all(|&(x, z)| !r.lake[col(w, x, z)]), "{tag}: reaches the lake early");
            for &p in &path {
                let o = ahead(w, ix, p.0);
                assert!(
                    !(1..=end + RING_CLEAR as i64).contains(&o),
                    "{tag}: {p:?} is in the creek's arc below the inlet (+{o}, creek to +{end}): {path:?}"
                );
                if ring_dist(w, (ix, iz), p) > RING_COLLAR {
                    let near = dist_to(w, &r.course, p);
                    assert!(near >= RING_CLEAR - 1e-9, "{tag}: {p:?} past the collar is {near:.2} from the creek: {path:?}");
                }
            }
            // It leaves the other way (-x) and comes to the lake from its far shore.
            let run = ring_run(w, ix, inner);
            assert!(run < -(w / 4), "{tag}: ran {run} columns round, not the other way: {path:?}");
            let o = ahead(w, ix, inner.last().unwrap().0);
            assert!(o > end + RING_CLEAR as i64, "{tag}: met the lake at +{o}, on the creek's side");
        }
    }

    #[test]
    fn the_other_way_round_crosses_the_ring_seam_without_a_gap() {
        let r = ring_route(&ring_knobs(), 20, 10, 0);
        let (_, path, _, why) = r.routed.expect("an overflow");
        assert_eq!(why, None);
        let w = r.w;
        assert!(path.iter().all(|&(x, _)| (0..w).contains(&x)), "columns off the ring: {path:?}");
        for p in path.windows(2) {
            let dx = (p[1].0 - p[0].0).rem_euclid(w).min((p[0].0 - p[1].0).rem_euclid(w));
            let dz = (p[1].1 - p[0].1).abs();
            assert!(dx <= 1 && dz <= 1 && p[0] != p[1], "a gap or a repeat between {:?} and {:?}", p[0], p[1]);
        }
        let seams = path.windows(2).filter(|p| (p[1].0 - p[0].0).abs() == w - 1).count();
        assert_eq!(seams, 1, "the way round from x 25 to the lake's far shore crosses the seam once: {path:?}");
    }

    /// The creek widths the pipes' law sizes (the `stream_width_m` floor, 0.375 m: half 1.5
    /// columns, and a wider 0.625 m) still give an other-way overflow that ends in the lake
    /// with every step to a ring neighbour, crossing the seam once where its way round runs
    /// over it (shift 0) and not at all where the creek's does (shift 32).
    #[test]
    fn at_the_laws_creek_widths_the_other_way_round_crosses_the_seam_without_a_gap() {
        for half in [1.5, 2.5] {
            for (shift, seams_wanted) in [(0, 1), (32, 0)] {
                let tag = format!("half {half} shift {shift}");
                let creek = Section { depth: 2.0, half, thalweg: 0.0, bank: 1.0, freeboard: 3.0 };
                let r = ring_route_of(&ring_knobs(), 20, 10, shift, creek);
                let (inlet, path, _, why) = r.routed.unwrap_or_else(|| panic!("{tag}: no overflow"));
                assert_eq!(why, None, "{tag}: fell back");
                let w = r.w;
                let (last, inner) = path.split_last().unwrap();
                assert!(r.lake[col(w, last.0, last.1)] && inner.iter().all(|&(x, z)| !r.lake[col(w, x, z)]), "{tag}: {path:?}");
                assert!(ring_run(w, r.course[inlet].0, inner) < -(w / 4), "{tag}: not the other way round: {path:?}");
                for p in path.windows(2) {
                    let dx = (p[1].0 - p[0].0).rem_euclid(w).min((p[0].0 - p[1].0).rem_euclid(w));
                    assert!(dx <= 1 && (p[1].1 - p[0].1).abs() <= 1 && p[0] != p[1], "{tag}: a gap between {:?} and {:?}", p[0], p[1]);
                }
                let seams = path.windows(2).filter(|p| (p[1].0 - p[0].0).abs() == w - 1).count();
                assert_eq!(seams, seams_wanted, "{tag}: crossed the seam {seams} times: {path:?}");
                for &p in inner {
                    let near = dist_to(w, &r.course, p);
                    assert!(near > half, "{tag}: {p:?} is on the creek's flood bed ({near:.2} from it)");
                }
            }
        }
    }

    #[test]
    fn a_blocked_other_way_falls_back_to_the_switch_off_route_and_says_why() {
        // Nine rows deep with the creek on row 4: past the collar every row lies within the
        // clearance of the creek above the inlet, so the way round is shut; the route beside
        // the creek still has rows 0 and 8, past its 3-column fence.
        let on = ring_knobs();
        let off = Terrarium { overflow_other_way: false, ..on };
        let (inlet, path, sill, why) = ring_route(&on, 9, 4, 0).routed.expect("the route beside the creek");
        let why = why.expect("a fallback reason");
        assert!(why.contains("no lake"), "the reason given: {why}");
        let (inlet_off, path_off, sill_off, why_off) = ring_route(&off, 9, 4, 0).routed.expect("switch-off route");
        assert_eq!(why_off, None, "with the switch off there is nothing to fall back from");
        assert_eq!((inlet, &path, sill), (inlet_off, &path_off, sill_off));
    }

    #[test]
    fn the_other_way_round_is_taken_only_within_overflow_far_max_of_the_creek() {
        let t = ring_knobs();
        let r = ring_route(&t, 20, 10, 0);
        let (inlet, far, _, why) = r.routed.expect("an overflow");
        assert_eq!(why, None);
        let (l, below) = (far.len() as f64, (r.course.len() - inlet) as f64);
        // Either count of "the creek below the inlet" (with or without the inlet's column):
        // 0.9 x the route's length under the limit falls back, 1.1 x over it does not.
        let short = Terrarium { overflow_far_max: 0.9 * l / below, ..t };
        let (_, path, _, why) = ring_route(&short, 20, 10, 0).routed.expect("the route beside the creek");
        let why = why.expect("a fallback for a route longer than overflow_far_max");
        assert!(why.contains("overflow_far_max"), "the reason given: {why}");
        let off = Terrarium { overflow_other_way: false, ..t };
        assert_eq!(path, ring_route(&off, 20, 10, 0).routed.expect("switch-off route").1);
        let long = Terrarium { overflow_far_max: 1.1 * l / (below - 1.0), ..t };
        let (_, path, _, why) = ring_route(&long, 20, 10, 0).routed.expect("an overflow");
        assert_eq!((why, &path), (None, &far), "within overflow_far_max it goes the other way");
    }

    #[test]
    fn with_the_switch_off_the_overflow_runs_beside_the_creek_as_before() {
        let t = Terrarium { overflow_other_way: false, ..ring_knobs() };
        let r = ring_route(&t, 20, 10, 0);
        let (inlet, path, _, why) = r.routed.expect("an overflow");
        assert_eq!(why, None);
        let w = r.w;
        let ix = r.course[inlet].0;
        // Straight on to the lake the creek runs into: the creek's way round, no seam.
        let (_, inner) = path.split_last().unwrap();
        assert!(ring_run(w, ix, inner) > 0, "the switch-off route left the other way: {path:?}");
        assert!(path.windows(2).all(|p| (p[1].0 - p[0].0).abs() <= 1), "the switch-off route crossed the seam: {path:?}");
    }

    #[test]
    fn a_forced_fallback_on_a_generated_ring_reports_why_and_cuts_the_switch_off_route() {
        // `overflow_far_max` 0: no way round is short enough, so every overflow falls back.
        // (Seed 1 with pools routes one: `the_overflow_takes_creek_water_only_once_...`.)
        let mut routed = 0;
        for seed in [1] {
            let c = panel(seed);
            let forced = Terrarium { overflow_far_max: 0.0, ..overflow_knobs(true) };
            let off = Terrarium { overflow_other_way: false, ..forced };
            let (a, b) = (pipeline(&c, &forced), pipeline(&c, &off));
            assert_eq!(b.b.report.overflow_fallback, None, "seed {seed}: a fallback with the switch off");
            assert_eq!((a.inlet, &a.overflow), (b.inlet, &b.overflow), "seed {seed}: the fallback is not the switch-off route");
            if !a.overflow.is_empty() {
                routed += 1;
                assert!(a.b.report.overflow_fallback.is_some(), "seed {seed}: fell back without saying why");
            }
        }
        assert!(routed > 0, "no overflow routed");
    }

    /// `flood_fixture` turned round: a 32-column ring, the creek at x 12..=16 into its lake,
    /// and the overflow leaving its west bank, running west over the seam and back east to
    /// a lake of its own at x 22..=26: 21 columns, over twice the original's.
    fn flood_fixture_round_the_seam() -> (World, Vec<(i64, i32)>, i32, f64) {
        // Its own free-flow band: this long flat ditch tests the sill's design, and at the
        // shipped 1e-4-cell band its thinnest sheet flow slows (2x spill 1.16% -> 0.93%).
        let c = Config { water_substeps: 1, free_flow_deadband: 1e-6, ..cfg(32, 18, 8) };
        let design = channel_capacity_m3_per_s(5.0, 0.75, 0.75 * VM, Material::Rock, &c);
        let mut t = Terrarium {
            water: crate::recipe::Water { reentry_m3_per_s: design / 2.0, ..Terrarium::SMALL.water },
            creek_flood_share: 0.5,
            creek_bank_m: VM,
            overflow_width_m: 3.0 * VM,
            overflow_margin_m: 0.0,
            plunge_fall_m: 100.0,
            river_drop_every: 8,
            ..Terrarium::SMALL
        };
        let c = Config { climate: crate::weather::Climate { storm_stream_gain: 2.0, ..c.climate }, ..c };
        t.water.reentry_m3_per_s = design / (1.0 + c.climate.storm_stream_gain * t.creek_flood_share);
        let mut b = Build::new(&c, &t);
        let creek = vec![(14, 3), (14, 2)];
        let overflow: Vec<_> = (0..=11).rev().map(|x| (x, 3)).chain((24..=31).rev().map(|x| (x, 3))).chain([(24, 2)]).collect();
        b.report.creek_width_m = 5.0 * VM;
        for z in 0..b.g.d {
            for x in 0..b.g.w {
                let y = if (12..=16).contains(&x) && z <= 3 { 4 }
                    else if overflow.iter().any(|&p| ring_dist(b.g.w, (x, z), p) <= 1.0) { 3 }
                    else { 13 };
                for yy in 0..=y { b.g.put(x, yy, z, Tag::Mass); }
                b.lake[col(b.g.w, x, z)] = z <= 2 && ((12..=16).contains(&x) || (22..=26).contains(&x));
            }
        }
        let sill = flood_sill(&b, &creek, 0, 5.0, Material::Rock, |_| 4.0);
        let mut unlipped = vec![false; b.lake.len()];
        for z in 0..=3 {
            for x in 12..=16 { unlipped[col(b.g.w, x, z)] = true; }
        }
        channel(&mut b, &overflow, 0, sill, None, false, None, &unlipped);
        hold_sill(&mut b, &creek, 0, &overflow, sill);
        let mut world = World::empty(c.clone());
        world.material = std::sync::Arc::new(b.g.mat);
        world.rebuild_active_sets();
        (world, overflow, sill, design)
    }

    #[test]
    fn on_a_long_route_round_the_seam_the_design_flood_stays_in_the_creek_and_twice_it_spills() {
        let (fixture, overflow, sill, design) = flood_fixture_round_the_seam();
        let ticks = 400;
        let run = |multiple: f64| {
            let mut w = fixture.clone();
            let c = w.config.clone();
            let q = design * multiple;
            let (mut spilled, mut supplied) = (0.0, 0.0);
            for tick in 0..ticks {
                for x in 12..=16 {
                    let mut left = q * crate::DT / 5.0;
                    for y in 5..c.height {
                        if left <= 1e-15 { break; }
                        let got = w.apply(crate::Command::AddWater { x, y, z: 3, volume_m3: left });
                        left -= got;
                        if tick >= ticks - 100 { supplied += got; }
                    }
                    assert!(left < 1e-12, "the fixture must accept its entire inflow");
                }
                w.step_with(1);
                for z in 0..=2 {
                    for x in 0..c.width as i64 {
                        let own = (22..=26).contains(&x);
                        if !(12..=16).contains(&x) && !own { continue; }
                        for y in 0..c.height {
                            let i = c.index(x, y, z);
                            if tick >= ticks - 100 && own { spilled += w.free[i] * c.voxel_volume(); }
                            w.free.set(i, 0.0);
                        }
                    }
                }
                w.rebuild_active_sets();
            }
            let wet: f64 = overflow.iter().filter(|&&(_, z)| z > 2)
                .flat_map(|&(x, z)| (0..c.height).map(move |y| (x, y, z)))
                .map(|(x, y, z)| w.free[c.index(x, y, z as u32)] * c.voxel_volume()).sum();
            (spilled / supplied, wet)
        };
        let (share, wet) = run(1.0);
        assert!(share < 0.01 && wet < 0.01 * design, "design flood: share {share}, overflow {wet} m³, sill {sill}");
        // Spilling means more than the 1 % the design flood may lose: water that crossed
        // the seam and reached the overflow's own lake. (This 21-column flat ditch carries
        // a smaller share than the 9-column `flood_fixture`'s, so its 5 % is not the bound.)
        let (share, _) = run(2.0);
        assert!(share > 0.01, "twice the design flood must spill round the seam, got {share}, sill {sill}");
    }
}
