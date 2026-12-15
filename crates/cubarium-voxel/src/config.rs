use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};

use crate::recipe::Landform;

/// **Which of a world's axes wrap** (WRAP-CORE, Wrysk 2026-10-23: "yeah wrap both ways, go
/// with A"; `design/wrap-both-ways-plan-2026-10-23.md` §1.1). `[world] topology`.
///
/// Set explicitly by the preset (a square preset says `torus`, the strips say nothing), never
/// inferred from `width == depth`. A save made before this field existed has none and loads
/// as [`Topology::Ring`], which is what it was; a ring writes no `topology` key at all, so a
/// ring's config, its save and its `params.toml` are byte for byte what they were before.
/// An enum rather than a bool so that a bounded world would be one more variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topology {
    /// `x` wraps; `z` has a front (`z = 0`) and a back (`z = depth - 1`) no-flow wall: the
    /// strip, every world before WRAP-CORE.
    #[default]
    Ring,
    /// `x` and `z` wrap: a square world with no edge anywhere.
    Torus,
}

impl Topology {
    /// Whether this is the ring (serde skips it: a ring's config writes no key).
    pub fn is_ring(&self) -> bool {
        *self == Topology::Ring
    }

    /// Whether `z` wraps.
    pub fn wraps_z(self) -> bool {
        self == Topology::Torus
    }
}

/// The fields of [`Config`] that a config writes only when they are not their default
/// (`skip_serializing_if`), for a save's reader ([`crate::savedoc::from_doc_skipping`]): the
/// default config's own document lacks them, so they are named to be kept.
pub const SKIPPED_FIELDS: &[&str] = &["topology", "raised_lakes", "exposed_rock"];

/// **What steps the free water** (GPU-WATER-D, Wrysk 2026-11-02: "yes do it"),
/// `[world] water_backend = "cpu" | "gpu"`. The GPU is the default (GPU-WATER-DEFAULT, Wrysk
/// 2026-11-02: "turn on the gpu water by default now and if something goes wrong we can adjust
/// then"), and every config and save writes the key, so a document says which it ran: a world
/// saved before the flip has no key and loads as the new default, the GPU. `gpu` runs the tick's substep loop — rain, evaporation, infiltration, fall, the
/// pipes, the local exchange and the spring's share — as compute shaders in `u32` fixed point
/// (`cubarium-water-gpu`), with one readback a tick into the world's own water, which stays the
/// state every reader and every save sees; soil drainage, the table, the outlet and the lake
/// drain stay on the CPU. Where no adapter has what it needs (Vulkan, 12 storage buffers), or the world
/// asks for something it does not run (coarse training water, pipes off), the CPU steps the
/// water and says so once. Numerics, not ecology: both backends run one rule, statistically
/// alike (not bit for bit). The device is never opened by an agent's or labd's run that has
/// not named a card, nor by a test that has not opted in (`cubarium_water_gpu::guard`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaterBackend {
    /// `cubarium_voxel::water`'s own phases on the CPU's threads.
    Cpu,
    /// The GPU's (`cubarium-water-gpu`), falling back to the CPU where it cannot run.
    #[default]
    Gpu,
}

impl WaterBackend {
    /// Whether this is the CPU.
    pub fn is_cpu(&self) -> bool {
        *self == WaterBackend::Cpu
    }
}

/// The shallowest torus [`Config::validate`] accepts, in voxels of depth. Every `z` walk in
/// the world goes through [`cubarium_rules::wrap::Wrap`], whose spans are the whole axis once
/// when a neighbourhood is as wide as the world, so nothing laps itself at any depth; the
/// floor is so that each column's four neighbours are four different columns (a depth of 2
/// makes the `-z` and `+z` neighbour one column) and matches the ring's own floor for its
/// route splice (`cubarium-voxel-fauna`'s `route_splice.rs`, a ring under 4 columns).
/// A structural bound, not a knob.
pub const TORUS_MIN_DEPTH: u32 = 4;

/// Everything a world is generated and stepped from. Physical units: metres and
/// seconds; volumes in cubic metres. Depth is a free choice; the full world is deep.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Voxels along the strip. `x` wraps: `x = width` is `x = 0`.
    pub width: u32,
    /// Voxels of vertical extent. `y = 0` sits on the impermeable foundation.
    pub height: u32,
    /// Voxels into the habitat. On a ring ([`Topology::Ring`]) front (`z = 0`) and back are
    /// no-flow walls; on a torus `z` wraps like `x` (`z = depth` is `z = 0`).
    pub depth: u32,
    /// **Which axes wrap**: [`Topology`], `[world] topology = "ring" | "torus"`. Ring, the
    /// default, is written by no config or save (`skip_serializing_if`), so every ring reads
    /// and writes exactly as before the field existed.
    #[serde(skip_serializing_if = "Topology::is_ring")]
    pub topology: Topology,
    /// Edge length of one voxel in metres.
    pub voxel_m: f64,
    /// Flat map surface height in metres above the foundation (rounded down to a voxel boundary).
    pub flat_ground_m: f64,
    /// Seed for every deterministic stream (landform, soil, water events).
    pub seed: u64,
    /// Seed for the landform's final weak correlated wobble alone. Zero — the default —
    /// draws it from the one `seed` stream exactly as before; any other value draws the
    /// wobble from its own stream while the main stream advances identically, so the
    /// ridge phase, the strata warp and the soil pockets do not move. That is what makes
    /// the terrain-coupling experiment possible: re-draw the noise, keep the landform.
    pub noise_seed: u64,
    /// Prescribed rain onto exposed top surfaces, metres of water per second.
    pub rain_m_per_s: f64,
    /// Prescribed evaporation from exposed free-water surfaces, metres per second.
    pub evaporation_m_per_s: f64,
    /// Water substeps per tick for the free-water solver.
    pub water_substeps: u32,
    /// **Soil buckets** (WATER-TABLE (b), [`crate::soil`]): rows in the top layer of every
    /// soil run. The second layer has as many again; each deeper one is
    /// [`Config::soil_layer_growth`] times the one above. Numerics, not ecology: how finely
    /// the pore water near a run's top is kept, which is what the wet band after a shower and
    /// the shallow roots read.
    pub soil_layer_first_rows: u32,
    /// Each soil layer below the second is this many times as deep as the one above it.
    pub soil_layer_growth: f64,
    /// Layers per soil run; the last takes every row below the others.
    pub soil_layer_max: u32,
    /// Spring conductance from the aquifer into the spring cell, square metres per
    /// second: `Q = spring_k_m2_per_s * max(head - h_spring, 0)`.
    pub spring_k_m2_per_s: f64,
    /// Fraction of the world footprint the aquifer store occupies, used to turn its
    /// volume into a head in metres above `y = 0`.
    ///
    /// It must be at least soil's own pore capacity (0.35) for the water table to hold:
    /// a metre of head is `footprint * aquifer_porosity` cubic metres, and if that is
    /// less than one row of saturated soil holds, the aquifer collapses while trying to
    /// fill the ground it is supposed to be holding up. Not tuned; a consistency floor.
    pub aquifer_porosity: f64,
    /// Level of the water table at creation, in metres above `y = 0`. The aquifer is
    /// charged to the volume whose head is this, and that water is counted in
    /// `Ledger::initial_stored` like any other water the world starts with.
    ///
    /// Zero, the default, is a dry aquifer and the behaviour every world had before the
    /// water table existed. Set it to a little above the basin floor and the basin's
    /// soil is saturated from below and seeps a pond, while ground above the level
    /// drains to its field capacity as usual.
    pub initial_aquifer_head_m: f64,
    /// Free water an open outlet exports, cubic metres per second.
    pub outlet_m3_per_s: f64,
    /// Whether the world runs a **closed** water budget: evaporation, transpiration and
    /// the outlet's export are deposited into [`crate::World::atmosphere_m3`] instead of
    /// leaving the world, and rain falls only as the weather model's events drawn back out of that store.
    /// Nothing but [`crate::Ledger::displaced_out`] leaves a closed world.
    ///
    /// False — the default — is the **open** flow-through budget every world had before:
    /// prescribed rain every tick from nowhere, evaporation and the outlet to nowhere.
    /// The flora study harness and every water fixture run on it, unchanged.
    pub closed_water_budget: bool,
    /// Water aloft at creation, cubic metres. A closed world with a dry atmosphere and a
    /// dry outlet cell has nothing to rain with; this is the water the cycle
    /// begins holding. Counted in [`crate::Ledger::initial_atmosphere`], never in
    /// `initial_stored`. Ignored under the open budget.
    pub initial_atmosphere_m3: f64,
    /// The day clock: `[world.day]` (`crate::weather::DayClock`).
    pub day: crate::weather::DayClock,
    /// The climate: `[world.climate]`, a named preset with per-key overrides
    /// (`crate::weather::Climate`). Under the closed budget it decides when and how it
    /// rains; under the open budget it still sets the temperature.
    pub climate: crate::weather::Climate,
    /// The year as the planetoid's orbit: `[world.year]` (`crate::year::YearSky`), the
    /// sun's tilt and distance seasons and how much of them life sees.
    pub year: crate::year::YearSky,
    /// **Ecological clock/production scaling** (`[world.ecology]`): animal metabolic clock ratio
    /// (`k_metab_over_day`) and world primary-production multiplier (`p_world`), combined with
    /// [`Config::day`] and [`Config::climate`] into [`crate::weather::EcologyClocks`].
    pub ecology: crate::weather::EcologyScale,
    /// Closed budget: water returned from the atmosphere store as a **stream at the spring
    /// cell**, cubic metres per second, while the store stands above RH
    /// `Climate::stream_floor_rh` (WX1b). The river that leaves at
    /// the outlet re-enters upstream. Zero — the default — is rain only. Ignored under the
    /// open budget.
    pub reentry_m3_per_s: f64,
    /// Where that stream draws from: the atmosphere store (false, the default), or the
    /// **aquifer** (true) — groundwater emerging at the spring, which leaves the weather
    /// alone. From the aquifer it runs under either budget while the water table stands
    /// above [`Config::reentry_floor_head_m`].
    pub reentry_from_aquifer: bool,
    /// The water table, metres above `y = 0`, at which the aquifer-fed stream stops.
    pub reentry_floor_head_m: f64,
    /// A lake joined to the aquifer through its floor at the world's lake drain: cubic
    /// metres per second per metre its surface stands above the water table, passing down
    /// while the lake stands higher and up while the table does. Zero, the default, is no
    /// drain.
    pub lake_drain_m2_per_s: f64,
    /// **The Core** (CORE-SEASON): `[world.core]`, the reservoir and pump between the
    /// aquifer and an aquifer-fed spring.
    pub core: Core,
    /// Largest change in one cell's `free` fraction that a single equalization substep
    /// may apply, so a filling region can be watched travelling. Zero (the default)
    /// disables the cap and a region settles to its level in one substep.
    pub free_transfer_cap: f64,
    /// **The free-water deadband** (SLEEPING-WATER-R2), cells of head: a horizontal offer
    /// and the virtual pipes' head drive require a head difference larger than this.
    /// At 0.125 m cells the default is 12.5 micrometres of head. It makes level water an
    /// exact fixed point (without it a lake relaxes forever, trading slivers of 1e-6 cells
    /// across every face), so settled water can sleep without changing anything; a lake
    /// stays level to within this per column. Zero is the old rule. Applied the same with
    /// sleeping on or off.
    pub free_flow_deadband: f64,
    /// **Film retention over rock** (WATER-FILM, Wrysk 2026-10-19: "surface tension would
    /// never allow this"), metres: free water a cell standing on rock or bedrock keeps
    /// against horizontal flow. A film at or under it stays put (it still falls, evaporates,
    /// infiltrates and is drunk); over it only the excess spreads, so a level film is an
    /// exact fixed point (`cubarium_rules::water::Params::retain`). 2 mm: the middle of
    /// depression storage on impervious surfaces, 1.3–2.5 mm (ASCE 1992 via the SWMM
    /// Reference Manual vol. I, EPA/600/R-15/162A), and the deepest stationary puddle on a
    /// level, partly wetting surface, 2·l_c·sin(θ/2) with l_c ≈ 2.7 mm: 2.1 mm at θ = 45°
    /// (de Gennes, Brochard-Wyart & Quéré 2004, ch. 2). Zero is the rule before it.
    pub film_retention_rock_m: f64,
    /// **Film retention over soil**, metres: the same over soil. 4 mm: the middle of
    /// depression storage on pervious ground, lawns and grass 2.5–5.1 mm, pasture 5.1 mm
    /// (the same ASCE table): rough ground's microrelief holds more than a smooth slab.
    pub film_retention_soil_m: f64,
    /// **The held film** (FILM-HOLD, PIPES-SLEEP 2026-10-20), metres: over open sky, water
    /// standing above its retention by no more than this does not conduct; the face it would
    /// run through stops dead. Under Manning friction a film running off a lip thins as a power
    /// law and never reaches the retention, so without a hold every wetted slope trickles (and
    /// stays awake) for ever. This is the contact line pinning: a film this thin over a wetted,
    /// rough surface does not advance (contact-angle hysteresis, de Gennes, Brochard-Wyart &
    /// Quéré 2004, ch. 3). 0.5 mm, a quarter of the rock retention, so a drained slope keeps at
    /// most that over its dead storage: a working value, not a measurement. On PIPES-TESTS-2's
    /// stepped slope (0.125 m cells) 0.5 mm puts 18 of its 20 wet columns to sleep a minute
    /// after the feed stops; 0.3 mm puts 5, 0.2 mm 1, as the slope still trickles from the top.
    /// Zero is the rule before it.
    pub film_hold_m: f64,
    /// **Sleeping water columns** (SLEEPING-WATER): `[world.water_sleep]`. Settled water is
    /// skipped by the fall and the exchange until something changes it.
    pub water_sleep: WaterSleep,
    /// **Virtual pipes** (PIPES, Wrysk 2026-10-20): `[world.pipes]`, the law that moves water
    /// standing open to the sky between neighbouring columns (`cubarium_rules::water::pipes`,
    /// `design/water-pipes-2026-10-20.md`).
    pub pipes: Pipes,
    /// The fill a cell must hold for the water above it to count as **standing** on it:
    /// [`crate::VoxelView::standing_depth_m`]'s one threshold, a fraction of a cell. Half a
    /// cell: a pool's cells sit 0.87–0.96 full, a shower's falling column a third or less.
    pub standing_support_fill: f64,
    /// **The soil's holding angle**, degrees from level (VINE-SLOPE, Wrysk 2026-12-14): soil
    /// and litter hold on ground whose real slope ([`crate::VoxelView::ground_slope_deg`],
    /// the voxel ground blurred over a few voxels) is gentler than this, and slide off
    /// steeper ground ([`crate::VoxelView::soil_holds`]). A gentle slope's one-voxel risers
    /// are soil ground, a wall is not: the latticevine takes only faces where soil cannot
    /// hold. 45: a working value near the angle of repose of loose soil and gravel
    /// (about 30 to 45), set where a one-to-one stair of one-voxel steps still reads as too
    /// steep for soil. 0 or less: soil holds nowhere (every face is the vine's, the rule
    /// before it).
    pub soil_hold_deg: f64,
    /// The weir at an open outlet's sill: the fraction of a brim-full sill cell it passes
    /// in one tick, falling off as the head over the crest to the power of one and a half.
    /// A full cell empties in about twenty ticks at the default; a cell a tenth full passes
    /// a trickle, not a siphon. A share of the cell, so it means the same on any voxel
    /// size. [`Config::outlet_m3_per_s`] stays the ceiling.
    pub outlet_weir_per_tick: f64,
    /// **The slow water clock** (WATER-CPU, 2026-11-02): drainage, the water table and
    /// lake floor seepage run on one water step in this many, each covering that many
    /// steps' time at the same per-second rates. Lake floor seepage has its own phase.
    /// Pore space can fill between drain runs, so incoming water can pond before the
    /// next drain frees room. 20 at 20 ticks a second is once a second; 1 runs them every
    /// water step. The sill weir passes inflow on every water step.
    pub slow_water_every: u32,
    /// **Which processor steps the free water**: [`WaterBackend`], `[world] water_backend =
    /// "cpu" | "gpu"`. The GPU by default; always written.
    pub water_backend: WaterBackend,
    /// The original ridge generator's shape numbers: `[world.ridge]`.
    pub ridge: crate::recipe::RidgeShape,
    /// Where the spring is placed, as a share of the ring along from the lowest ground
    /// (an eighth), and as a share of the depth (mid-depth), for every generator that
    /// names no spring of its own.
    pub spring_offset_fraction: f64,
    pub spring_depth_fraction: f64,
    /// What rock and soil hold and how fast they pass water: `[world.materials]`.
    pub materials: crate::material::Materials,
    /// How a fresh world's rock is wetted: `[world.rock_founding]`
    /// ([`crate::hydrate::RockFounding`], ROCK-FOUNDING).
    pub rock_founding: crate::hydrate::RockFounding,
    /// How a fresh world's water reaches the state its founders are placed on:
    /// `[world.founding]` ([`crate::poured::Founding`], FOUNDING-FAST-B): poured from the
    /// geometry (the default) or stepped through the opening shower and the lake's rest.
    pub founding: crate::poured::Founding,
    /// **The map editor's water tools** (`[world.map_editor]`, map editor checkpoint 2):
    /// session settings a map carries in its resolved config. A map's `map.json` leaves the
    /// default out (`crate::map::save_map`), so a checkpoint 1a reader still reads it.
    pub map_editor: MapEditor,
    /// **Lakes standing above the water table** (`[[world.raised_lakes]]`, RAISED-LAKES): each
    /// founded full to its own level and kept by its bed and its feed ([`crate::raised`]).
    /// Written by a generator ([`crate::World::declare_raised_lake`]) or a hand-built world's
    /// TOML; none (the default) is written by no config or save, so every world without one
    /// reads and writes exactly as before the field existed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub raised_lakes: Vec<crate::raised::RaisedLake>,
    /// **Bare rock a new world's terrain shows** (`[world.exposed_rock]`, ROCK-TERRAIN):
    /// crests, cliff-top ledges, scree at cliff feet and outcrops, each an amount `0..=1`
    /// laid over whatever the generator built ([`crate::exposed_rock`]). None (the
    /// default) is written by no config or save, and leaves every generator's terrain
    /// exactly as it was before the field existed.
    #[serde(skip_serializing_if = "crate::exposed_rock::ExposedRock::is_none")]
    pub exposed_rock: crate::exposed_rock::ExposedRock,
    /// Which generator builds the terrain, and — for
    /// [`crate::Landform::Staged`] — the recipe it builds from, in metres.
    ///
    /// [`crate::Landform::Ridge`], the default, is the original generator, byte for
    /// byte: a config that never mentions a landform gets the world it always had.
    pub landform: Landform,
}

/// **Sleeping water columns** (SLEEPING-WATER, Wrysk 2026-10-18: "camera decides drawing
/// only"; `cubarium_rules::water::sleep`). A wet column at rest — no stirring exchange
/// flow (still faces may carry water) and no unsettled fall — for `rest_substeps` in a row is
/// skipped by the fall and the exchange until something changes it: water proposed into it,
/// a neighbour moving so that it would propose, rain, infiltration, a seep, a drink, a terrain
/// edit. Stirring water runs at full rate everywhere; nothing here depends on the camera.
/// Numerics, not ecology, but not exact: a sleeper keeps the water it fell asleep on within
/// these tolerances, so the water differs slightly from a run with sleep off (conservation
/// stays exact). External changes wake isolated sleepers past `eps`; sleeping pools share
/// their changes and use `pool_wake_cells` for local departures from the mean; still faces
/// (`still_head_cells`, `still_speed_m_per_s`) carry water without waking anyone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WaterSleep {
    /// Enabled by default (Wrysk, 2026-10-28: "just use it anyway"). At-rest columns
    /// sleep, including through-flow lakes with still faces and sleeping pools. Off,
    /// every column runs every substep. The queued wide-world A/B remains a later read.
    pub enabled: bool,
    /// Cells of water: how far changes from outside the exchange and the fall (rain,
    /// infiltration, seeps, the lake drain, a drink; uniform evaporation over a level lake
    /// excepted) may move an isolated sleeper's total before it wakes. Pool members share such
    /// changes instead and wake by [`WaterSleep::pool_wake_cells`].
    pub eps: f64,
    /// Substeps in a row a column must stay at rest before it sleeps.
    pub rest_substeps: u32,
    /// **Still water** (LAKE-SLEEP), cells of head: a sky-open face whose surfaces differ by no
    /// more than this, carrying water no faster than [`WaterSleep::still_speed_m_per_s`], is
    /// still. The default is 0.05 mm on 0.125 m voxels. For a sleeper, the head and speed
    /// limits are multiplied by [`WaterSleep::wake_factor`]. Water crossing a still face can
    /// leave a lake at rest as it carries inflow to its floor drain. With both limits zero,
    /// every face that moves water stirs, the rule before LAKE-SLEEP.
    pub still_head_cells: f64,
    /// Metres per second, depth-averaged: the fastest a still face carries water.
    pub still_speed_m_per_s: f64,
    /// How many times the still head and speed a face must pass to wake a sleeper (at least
    /// 1). Without it a column on the edge of still sleeps and wakes every few substeps, and
    /// each wake restarts its faces' flow and stirs its neighbours (measured on the wide
    /// world: factor 1, 17 % of the lake's column-substeps asleep and every lake column
    /// flipping ten times a 100 ticks; factor 2, 78 % and about once).
    pub wake_factor: f64,
    /// **Sleeping pools** (LAKE-SLEEP), cells of water: asleep sky-open columns joined over
    /// submerged faces form a pool, and every change that reaches a pool's columns between
    /// substeps (evaporation, seepage, the lake drain, rain, water across a still face) is
    /// shared over the pool, so it rises and falls as one body and stays as level as it fell
    /// asleep. A member whose own change differs from its pool's mean by more than this (a
    /// pour, a dig, a big drink) wakes and keeps its change; so does one the share would take
    /// down to its retention and held film. Zero: no pools, the rule before LAKE-SLEEP.
    pub pool_wake_cells: f64,
}

/// **Virtual pipes** (PIPES, Wrysk 2026-10-20: "yes option 1 pipes"): the surface water's
/// law. Every face between two neighbouring columns' sky-open void runs carries a discharge
/// per metre of face, `q` m²/s, that is kept from substep to substep and updated by the
/// local-inertial rule with semi-implicit Manning friction (Bates, Horritt & Fewtrell 2010,
/// *J. Hydrol.* 387, the LISFLOOD-FP "acceleration" solver): water keeps moving, a deeper
/// stream carries more at the same slope, and a lake at rest has no force on it. Water
/// under a roof keeps the local exchange (caves keep the old rule). Numbers, not ecology,
/// except the roughness. `design/water-pipes-2026-10-20.md`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pipes {
    /// The switch. Off, every face is the local exchange's, as before PIPES (and the spring
    /// is delivered once at the end of the tick, into its one column).
    pub enabled: bool,
    /// **Manning roughness over rock and bedrock**, s/m^(1/3): the face's bed is the higher
    /// of its two columns' floors. 0.035: rock cut, smooth and uniform to jagged and
    /// irregular, 0.025–0.045 (Chow 1959, *Open-Channel Hydraulics*, table 5-6), its middle.
    pub manning_rock: f64,
    /// **Manning roughness over soil**, s/m^(1/3). 0.03: an earth channel, clean, winding,
    /// no vegetation, 0.023–0.030 (Chow 1959, table 5-6), and bare soil under overland flow,
    /// 0.010–0.032 (Engman 1986, *J. Irrig. Drain. Eng.* 112(1)), at their top.
    pub manning_soil: f64,
    /// The **Courant number** the hydraulic substep is split to: every exchange takes as many
    /// pipe steps as `dt (|u| + sqrt(g h)) <= cfl · voxel_m` needs, over the fastest face and
    /// the deepest awake column. 0.7, Bates et al. 2010's.
    pub cfl: f64,
    /// The most pipe steps one exchange takes; past it the step is longer than `cfl` asks.
    pub max_steps: u32,
    /// The **flux-centring weight** θ of de Almeida et al. 2012 (*Water Resour. Res.* 48,
    /// W05528): the momentum a face carries in is `θ q + (1 − θ)` times the mean of the two
    /// faces in line with it, a little numerical diffusion that damps the scheme's own
    /// checkerboard in deep, nearly frictionless water. 1 (the default) is Bates et al.'s
    /// unmodified rule: below it, a face whose in-line neighbours carry nothing (a sill, a
    /// stream's first face, the second of two outlets) is held back, and [`Pipes::damping_per_s`]
    /// already settles the checkerboard.
    pub theta: f64,
    /// The largest **Froude number** a face may carry, `|q| <= froude_max · h sqrt(g h)`; zero
    /// is no cap. A cap at 1 would hold every face to critical flow, as a weir does; off, a
    /// steep stream runs supercritical as the friction law lets it.
    pub froude_max: f64,
    /// **Damping of the water's momentum**, per second, beside the bed's friction: `q` relaxes
    /// at this rate as well, so a disturbed lake levels in seconds instead of sloshing for
    /// minutes (Wrysk 2026-10-20: lakes stay level, no wave physics). It is the drag the
    /// Manning term does not give deep, slow water (its rate falls as `h^(-4/3)`). The full
    /// rate holds at a flow depth of [`Pipes::damping_depth_m`] and over, and shrinks in
    /// proportion below it, so shallow water keeps the bed's friction alone: a uniform rate
    /// held a 2 cm film draining off a crest to a fifth of its Manning flow. Zero is Bates et
    /// al.'s rule.
    pub damping_per_s: f64,
    /// The flow depth, m, at which [`Pipes::damping_per_s`] reaches its full rate. Zero
    /// damps every depth at the full rate.
    pub damping_depth_m: f64,
    /// The **spring's pool**: how many columns of the standing water around the spring cell
    /// its delivery is spread over, nearest first, each substep. 1 is the spring column alone.
    pub spring_pool_columns: u32,
    /// **The stopping discharge**, m²/s (PIPES-SLEEP): a face with no head drive (its two
    /// surfaces within [`Config::free_flow_deadband`]) whose discharge has decayed to this or
    /// less stops exactly, so momentum left over after a level is reached does not keep two
    /// columns trading slivers. 1e-6 m²/s: a millimetre per second over a millimetre of
    /// depth, slower than any flow the world shows. Zero leaves only the deadband's stop.
    pub stop_m2_per_s: f64,
}

impl Default for Pipes {
    fn default() -> Pipes {
        Pipes {
            enabled: true,
            manning_rock: 0.035,
            manning_soil: 0.03,
            cfl: 0.7,
            max_steps: 16,
            theta: 1.0,
            froude_max: 0.0,
            damping_per_s: 1.0,
            damping_depth_m: 0.05,
            spring_pool_columns: 9,
            stop_m2_per_s: 1e-6,
        }
    }
}

/// **The Core** (CORE-SEASON, Wrysk 2026-10-19; lore: `design/colony-sim-roadmap-2026-10-19.md`
/// §8): the progenitor machine that pumps the spring. "core pumps from its reservoir.. ground
/// water always flowing into it. the pump shuts down during maintenance or it's self repair
/// cycle". The dry season ([`crate::weather::Climate::dry_season`]) is that maintenance.
///
/// It stands between the aquifer and an **aquifer-fed** stream
/// ([`Config::reentry_from_aquifer`]): groundwater seeps from the aquifer into a lumped
/// reservoir ([`crate::World::reservoir_m3`]) and the pump lifts the stream out of it.
/// - **Wet season:** the pump runs at today's flow, [`Config::reentry_m3_per_s`] swollen by
///   the storm, and the seep refills the reservoir up to its set point, so the stream is the
///   one the spring always had. Above the set point (the season's store coming back) the pump
///   adds the return surge.
/// - **Dry season:** the pump runs at `dry_pump_share` of its flow (none by default); the
///   seep keeps running, up to the reservoir's capacity, and that is the season's draw on the
///   water table (the lake stands on it).
///
/// - **The drawdown** ([`Core::drawdown`], LAKE-DRAWDOWN): the dry season's seep is a steady
///   draw that lowers the table and the lake to a low-water floor, and outside the season the
///   Core returns that store to the aquifer while its pump runs.
///
/// Every rate and volume is in units of the stream's base flow, so one table fits every
/// preset; the drawdown's are in metres of water table a game day, the units of the fall. Off (or a sky-fed or zero stream) is the stream exactly as before. Booked as
/// [`crate::Ledger::core_seep`] and [`crate::Ledger::core_pumped`]: internal to the in-world
/// stores, so the closed identity is untouched and the reservoir has its own.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Core {
    /// The switch.
    pub enabled: bool,
    /// The seep from the aquifer, in multiples of the base flow.
    pub seep_per_pump: f64,
    /// The reservoir's set point, seconds of base flow: the wet season's seep tops it up to
    /// here (the reservoir is founded empty and fills at the seep rate). The storms' buffer.
    pub reservoir_set_s: f64,
    /// The reservoir's capacity, seconds of base flow: the seep stops here.
    pub reservoir_cap_s: f64,
    /// The return surge, in multiples of the base flow, added to the pump outside a season
    /// while the reservoir stands over its set point (full over `surge_band_s` of base flow
    /// above it, in proportion below that).
    pub surge_per_pump: f64,
    pub surge_band_s: f64,
    /// The pump inside a dry season, a share of its wet-season flow (0: the spring stops).
    /// With the drawdown it is also the share the raised lakes' feeds run at in a dry season.
    pub dry_pump_share: f64,
    /// **The dry season's drawdown** (LAKE-DRAWDOWN, Wrysk 2026-12-08;
    /// `design/lake-drawdown-plan-2026-12-08.md`): in a dry season the Core pumps groundwater
    /// into its reservoir at a steady rate, so the water table and the lake standing on it
    /// fall, down to a low-water floor; outside one, while its pump runs, it pushes what it
    /// stored over its set point back into the aquifer at a steady rate, and the lake rises
    /// back through its floor. The raised lakes' feeds pause with the pump. Nothing leaves
    /// the world. Acts only on a world whose lake has a datum ([`crate::World::lake_datum_y`],
    /// the planned maps and map files), the floor's reference; anywhere else, and off, the
    /// Core is the one before it (the season's seep `seep_per_pump` up to `reservoir_cap_s`).
    pub drawdown: bool,
    /// The drawdown's draw, metres of water table a game day: the steady rate the Core takes
    /// groundwater at in a dry season, converted at the table's storage with the lake full
    /// (the aquifer's pore space per metre plus the lake's area at its datum). As the lake
    /// shrinks the same volume lowers the table a little faster (about a sixth faster at
    /// 0.6 m down on the 512 map). 0.24: about 0.6 m in the first 2.5-day dry season.
    pub dry_draw_m_per_day: f64,
    /// The low-water floor, metres under the lake's wet-season level (its datum): the dry
    /// season's draw stops when the table reaches it, so a long dry season falls no further.
    pub low_water_m: f64,
    /// The return, metres of water table a game day, at the same storage as the draw: while
    /// the pump runs outside a dry season the Core pushes its reservoir's water above its set
    /// point back into the aquifer at this rate. 0.3: a 0.6 m fall comes back in two game
    /// days; a wet season too short for the whole store leaves the rest for the next.
    pub return_m_per_day: f64,
    /// How far the lake may stand off the water table while the drawdown moves it, metres:
    /// sizes the lake's floor link ([`Config::lake_drain_m2_per_s`]) at the faster of the
    /// draw and the return. The link runs at the larger of that setting and the lake's area
    /// times the rate over this lag (the lag does not depend on how much of the bed is wet,
    /// as the link is shared over every floor cell). 0.125: within a voxel on the 512 map.
    pub lake_lag_m: f64,
}

impl Default for Core {
    fn default() -> Core {
        Core {
            enabled: true,
            seep_per_pump: 2.0,
            reservoir_set_s: 1800.0,
            reservoir_cap_s: 21600.0,
            surge_per_pump: 1.5,
            surge_band_s: 300.0,
            dry_pump_share: 0.0,
            drawdown: true,
            dry_draw_m_per_day: 0.24,
            low_water_m: 1.0,
            return_m_per_day: 0.3,
            lake_lag_m: 0.125,
        }
    }
}

impl Default for WaterSleep {
    fn default() -> WaterSleep {
        WaterSleep {
            enabled: true,
            eps: 1e-6,
            rest_substeps: 8,
            still_head_cells: 4e-4,
            still_speed_m_per_s: 1e-3,
            wake_factor: 2.0,
            pool_wake_cells: 1e-2,
        }
    }
}

/// **The map editor's water tools** (`[world.map_editor]`, map editor 2 contract §1, §6
/// item 4): the hose's default rate, which the editor offers a few multiples of, and how
/// often the books are refreshed while the water runs. Execution and authoring settings,
/// never a water rule.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MapEditor {
    /// The hose's default rate, m³ of water per second of pouring.
    pub hose_m3_s: f64,
    /// How often the books (every store and the ledger's residual) are refreshed while the
    /// editor's water runs, milliseconds. They are refreshed after every authoring action
    /// whatever this says.
    pub books_refresh_ms: f64,
    /// How far, metres across the ground from the spot, the hose spreads what the cell under
    /// it cannot hold: into the void cells with room reachable through void from the spot,
    /// lowest first and nearest first within a row (a hollow fills from the bottom). Water
    /// with no room within reach is refused.
    pub hose_reach_m: f64,
}

impl Default for MapEditor {
    fn default() -> Self {
        Self {
            hose_m3_s: 0.05,
            books_refresh_ms: 1000.0,
            hose_reach_m: 2.0,
        }
    }
}

impl MapEditor {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for Config {
    fn default() -> Config {
        Config {
            width: 128,
            height: 48,
            depth: 24,
            topology: Topology::Ring,
            voxel_m: 0.25,
            flat_ground_m: 1.0,
            seed: 1,
            noise_seed: 0,
            rain_m_per_s: 0.0,
            evaporation_m_per_s: 0.0,
            water_substeps: 4,
            soil_layer_first_rows: 1,
            soil_layer_growth: 2.0,
            soil_layer_max: 6,
            spring_k_m2_per_s: 0.02,
            aquifer_porosity: 0.35,
            initial_aquifer_head_m: 0.0,
            outlet_m3_per_s: 0.05,
            closed_water_budget: false,
            initial_atmosphere_m3: 0.0,
            day: crate::weather::DayClock::default(),
            climate: crate::weather::Climate::tropical_jungle(),
            year: crate::year::YearSky::default(),
            ecology: crate::weather::EcologyScale::default(),
            reentry_m3_per_s: 0.0,
            reentry_from_aquifer: false,
            reentry_floor_head_m: 0.0,
            lake_drain_m2_per_s: 0.0,
            core: Core::default(),
            free_transfer_cap: 0.0,
            free_flow_deadband: 1e-4,
            film_retention_rock_m: 0.002,
            film_retention_soil_m: 0.004,
            film_hold_m: 0.0005,
            water_sleep: WaterSleep::default(),
            pipes: Pipes::default(),
            standing_support_fill: 0.5,
            soil_hold_deg: 45.0,
            outlet_weir_per_tick: 0.05,
            slow_water_every: 20,
            water_backend: WaterBackend::Gpu,
            ridge: crate::recipe::RidgeShape::default(),
            spring_offset_fraction: 0.125,
            spring_depth_fraction: 0.5,
            materials: crate::material::Materials::DEFAULT,
            rock_founding: crate::hydrate::RockFounding::default(),
            founding: crate::poured::Founding::default(),
            map_editor: MapEditor::default(),
            raised_lakes: Vec::new(),
            exposed_rock: crate::exposed_rock::ExposedRock::default(),
            landform: Landform::Ridge,
        }
    }
}

impl Config {
    /// A saved custom wilting point still needs a field capacity at least as high.
    pub(crate) fn keep_timber_field_capacity_for_custom_wilting(&mut self, saved: &Self, moved: &mut Vec<crate::savedoc::Moved>) {
        let timber = &mut self.materials.timber_wall;
        let key = "world.materials.timber_wall.field_capacity";
        if timber.field_capacity < timber.wilting_point && moved.iter().any(|m| m.path == key) {
            timber.field_capacity = saved.materials.timber_wall.field_capacity;
            moved.retain(|m| m.path != key);
        }
    }

    /// Refuse a config no world can be built from: every number outside its row's range
    /// in the parameter registry ([`crate::registry::world`]: zero dimensions, a voxel size
    /// or porosity that is not positive, a negative rate, no water substep, a daylight
    /// share outside 0.05..=0.95, ...), and the cross-field rules below — a cell count
    /// that does not fit a `usize`, a range whose low end is above its high end.
    ///
    /// [`crate::World::new`] and [`crate::World::empty`] panic on a failure — building a
    /// world from nonsense is a programming error — and [`crate::World::load`] returns
    /// it, because a snapshot is input. Everything past this point may divide by a
    /// dimension and index with [`Config::index`] without checking again.
    pub fn validate(&self) -> anyhow::Result<()> {
        // Seeds are any u64 and TOML's integers stop at i64::MAX; their row is [0, inf),
        // which every u64 is in.
        let mut table = self.clone();
        table.seed = 0;
        table.noise_seed = 0;
        crate::registry::world()
            .check(&table)
            .map_err(anyhow::Error::msg)?;
        (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|n| n.checked_mul(self.depth as usize))
            .with_context(|| {
                format!(
                    "{}x{}x{} voxels overflows a cell count",
                    self.width, self.height, self.depth
                )
            })?;
        for (k, lake) in self.raised_lakes.iter().enumerate() {
            let [x, y, z] = lake.at;
            ensure!(
                x < self.width && y < self.height && z < self.depth,
                "world.raised_lakes[{k}].at ({x}, {y}, {z}) is outside a {}x{}x{} world",
                self.width,
                self.height,
                self.depth
            );
        }
        if self.topology == Topology::Torus {
            ensure!(
                self.depth >= TORUS_MIN_DEPTH,
                "world.topology = \"torus\" needs a depth of at least {TORUS_MIN_DEPTH} voxels, not {}",
                self.depth
            );
        }
        for (name, m) in [
            ("rock", &self.materials.rock),
            ("soil", &self.materials.soil),
            ("stone_wall", &self.materials.stone_wall),
            ("door", &self.materials.door),
            ("timber_wall", &self.materials.timber_wall),
            ("earth_wall", &self.materials.earth_wall),
            ("dirt_pile", &self.materials.dirt_pile),
            ("liner", &self.materials.liner),
        ] {
            ensure!(
                m.wilting_point <= m.field_capacity,
                "world.materials.{name}.wilting_point {} is above its field_capacity {}",
                m.wilting_point,
                m.field_capacity
            );
        }
        let c = &self.climate;
        ensure!(
            c.dry_gap_min_s <= c.dry_gap_max_s,
            "world.climate.dry_gap_min_s cannot be longer than dry_gap_max_s: {} > {}",
            c.dry_gap_min_s,
            c.dry_gap_max_s
        );
        ensure!(
            c.front_min_c <= c.front_max_c,
            "world.climate.front_min_c {} is above front_max_c {}",
            c.front_min_c,
            c.front_max_c
        );
        ensure!(
            c.strike_min_s <= c.strike_max_s,
            "world.climate.strike_min_s {} is above strike_max_s {}",
            c.strike_min_s,
            c.strike_max_s
        );
        if let Landform::Staged(recipe) = &self.landform {
            recipe.validate().context("the staged landform recipe")?;
        }
        if let Landform::Planned(p) = &self.landform {
            p.validate(self).context("the planned landform")?;
        }
        if let Landform::Terrarium(t) = &self.landform {
            t.validate().context("the terrarium landform")?;
        }
        Ok(())
    }

    /// Build this world's [`crate::weather::EcologyClocks`] from its day clock, climate, and
    /// `[world.ecology]` scaling inputs.
    pub fn ecology_clocks(&self) -> crate::weather::EcologyClocks {
        crate::weather::EcologyClocks::from_world(
            &self.day,
            &self.climate,
            self.ecology.k_metab_over_day,
            self.ecology.p_world,
        )
    }

    /// Number of voxels. Valid configs cannot overflow it; see [`Config::validate`].
    pub fn cells(&self) -> usize {
        self.width as usize * self.height as usize * self.depth as usize
    }

    /// The world's topology in columns ([`cubarium_rules::wrap::Wrap`]): what every layer
    /// steps, measures and spans with.
    #[inline]
    pub fn wrap(&self) -> cubarium_rules::wrap::Wrap {
        cubarium_rules::wrap::Wrap {
            width: self.width,
            depth: self.depth,
            wrap_z: self.topology.wraps_z(),
        }
    }

    /// The same in metres ([`cubarium_rules::wrap::WrapM`]): the `x` circumference
    /// `width · voxel_m` (what a `ring_m` is), and the `z` one on a torus.
    #[inline]
    pub fn wrap_m(&self) -> cubarium_rules::wrap::WrapM {
        self.wrap().metres(self.voxel_m)
    }

    /// The water rules' grid ([`cubarium_rules::water::Grid`]), with the topology.
    #[inline]
    pub fn water_grid(&self) -> cubarium_rules::water::Grid {
        cubarium_rules::water::Grid {
            width: self.width as usize,
            depth: self.depth as usize,
            height: self.height as usize,
            wrap_z: self.topology.wraps_z(),
        }
    }

    /// Flat index of a voxel. `x` is wrapped; `y` and `z` must be in range. `z` stays a `u32`
    /// so that no caller wraps it by accident: a neighbour step goes through
    /// [`Config::index_at`].
    #[inline]
    pub fn index(&self, x: i64, y: u32, z: u32) -> usize {
        debug_assert!(y < self.height && z < self.depth);
        let x = x.rem_euclid(self.width as i64) as usize;
        (y as usize * self.depth as usize + z as usize) * self.width as usize + x
    }

    /// Flat index of the voxel a step lands on: `x` wrapped, `z` wrapped on a torus, and
    /// `None` past a ring's `z` wall or outside `0..height` in `y`.
    #[inline]
    pub fn index_at(&self, x: i64, y: u32, z: i64) -> Option<usize> {
        if y >= self.height {
            return None;
        }
        let z = self.wrap().z(z)?;
        Some(self.index(x, y, z))
    }

    /// Inverse of [`Config::index`]: `(x, y, z)`.
    #[inline]
    pub fn coords(&self, i: usize) -> (u32, u32, u32) {
        let w = self.width as usize;
        let d = self.depth as usize;
        let x = i % w;
        let rest = i / w;
        let z = rest % d;
        let y = rest / d;
        (x as u32, y as u32, z as u32)
    }

    /// Volume of one voxel in cubic metres.
    pub fn voxel_volume(&self) -> f64 {
        self.voxel_m * self.voxel_m * self.voxel_m
    }

    /// Footprint of one voxel column in square metres.
    pub fn cell_area(&self) -> f64 {
        self.voxel_m * self.voxel_m
    }

    /// Aquifer head in metres above `y = 0` for a given store, from the world footprint
    /// and [`Config::aquifer_porosity`].
    pub fn aquifer_head_m(&self, aquifer_m3: f64) -> f64 {
        aquifer_m3 / self.aquifer_pore_m3()
    }

    /// The aquifer store whose head is `head_m`: the inverse of
    /// [`Config::aquifer_head_m`].
    pub fn aquifer_volume_for_head(&self, head_m: f64) -> f64 {
        self.aquifer_pore_m3() * head_m.max(0.0)
    }

    /// Cubic metres of aquifer pore space per metre of head.
    fn aquifer_pore_m3(&self) -> f64 {
        let area = self.width as f64 * self.depth as f64 * self.cell_area();
        (area * self.aquifer_porosity).max(1e-12)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dry gap is a range, so it has to be one: no negatives, nothing backwards, and
    /// zero to zero is the gap turned off.
    #[test]
    fn the_dry_gap_must_be_a_range() {
        let with = |min, max| {
            let mut c = Config::default();
            c.climate.dry_gap_min_s = min;
            c.climate.dry_gap_max_s = max;
            c
        };
        with(0.0, 0.0).validate().expect("no gap");
        with(300.0, 900.0).validate().expect("five to fifteen minutes");
        with(600.0, 600.0).validate().expect("a fixed gap");

        let err = format!("{:#}", with(900.0, 300.0).validate().unwrap_err());
        assert!(err.contains("cannot be longer"), "{err}");
        assert!(with(-1.0, 300.0).validate().is_err(), "a negative shortest gap");
        assert!(with(300.0, -1.0).validate().is_err(), "a negative longest gap");
        assert!(with(f64::NAN, 300.0).validate().is_err(), "a gap that is not a number");
    }

    /// GPU-WATER-DEFAULT: the GPU is the default, every document names its backend, and a
    /// document from before the flip (no key: it was a CPU world then) reads as the new
    /// default, the GPU, as Wrysk asked for.
    #[test]
    fn the_water_backend_is_gpu_by_default_and_always_written() {
        assert_eq!(Config::default().water_backend, WaterBackend::Gpu);
        let read = |doc: &[u8]| crate::savedoc::from_doc_skipping(doc, &Config::default(), SKIPPED_FIELDS).unwrap().0;
        let names = |doc: &[u8], what: &[u8]| doc.windows(what.len()).any(|w| w == what);
        for backend in [WaterBackend::Gpu, WaterBackend::Cpu] {
            let cfg = Config { water_backend: backend, ..Config::default() };
            let doc = crate::savedoc::to_doc(&cfg);
            assert!(names(&doc, b"water_backend"), "{backend:?}: the save names its backend");
            assert_eq!(read(&doc).water_backend, backend, "{backend:?}: reads back as saved");
            let text = toml::to_string(&cfg).unwrap();
            assert!(text.contains("water_backend"), "{backend:?}: the TOML names its backend");
            assert_eq!(toml::from_str::<Config>(&text).unwrap().water_backend, backend);
        }
        // A document from before the flip: a CPU world's, which wrote no key.
        let mut old: ciborium::Value =
            ciborium::from_reader(&crate::savedoc::to_doc(&Config { water_backend: WaterBackend::Cpu, ..Config::default() })[..])
                .unwrap();
        let ciborium::Value::Map(fields) = &mut old else { panic!("a config is a map") };
        fields.retain(|(k, _)| k.as_text() != Some("water_backend"));
        let mut doc = Vec::new();
        ciborium::into_writer(&old, &mut doc).unwrap();
        assert!(!names(&doc, b"water_backend"));
        assert_eq!(read(&doc).water_backend, WaterBackend::Gpu, "an old save loads as the new default");
        assert_eq!(toml::from_str::<Config>("").unwrap().water_backend, WaterBackend::Gpu, "a config without the key");
    }
}
