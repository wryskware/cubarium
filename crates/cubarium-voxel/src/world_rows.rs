//! The world's parameter rows (`world.*`, package R1): [`crate::Config`], its day clock and
//! its climate. Units, grades and provenance from the audit's `parameters.tsv` where it has
//! a row; `placeholder` otherwise. The terrain generators' numbers (`world.landform`,
//! `world.ridge`) have their own rows (`landform_rows.rs`).

use crate::registry::{Range, Row};

fn p(path: &str, unit: &'static str, range: Range, what: &'static str) -> Row {
    Row::new(format!("world.{path}"), unit, range, what)
}

pub(crate) fn rows() -> Vec<Row> {
    let nonneg = Range::nonneg();
    let positive = Range::positive();
    // The climate's keys refused only NaN and negatives (and the rain modes' gains only
    // NaN): an infinite hazard is a fixture's "certain", so infinity stays allowed there.
    let nonneg_inf = Range::nonneg_or_inf();
    let positive_inf = Range::nonneg_or_inf().open_lo();
    let any_inf = Range::any_or_inf();
    let mut rows = vec![
        // The extents and seeds: structural, not ecological.
        p("width", "voxels", Range::at_least(1.0), "voxels along the strip (x wraps)").prov("structural"),
        p("height", "voxels", Range::at_least(1.0), "voxels of vertical extent").prov("structural"),
        p("depth", "voxels", Range::at_least(1.0), "voxels into the habitat").prov("structural"),
        // WRAP-CORE (Wrysk 2026-10-23: "yeah wrap both ways, go with A"): a choice, not a
        // number. A ring writes no key, so the row is optional (no leaf on the default).
        p("topology", "mode (ring, torus)", Range::any(), "which axes wrap: ring (the default, written as no key: x wraps, front and back walls in z) or torus (x and z wrap); square presets say torus")
            .optional()
            .prov("decision"),
        p("voxel_m", "m", positive, "edge length of one voxel").grade("N").prov("decision"),
        p("flat_ground_m", "m", positive, "flat map surface height above the foundation, rounded down to a voxel boundary").prov("placeholder"),
        p("seed", "-", nonneg, "seed for every deterministic stream").prov("structural"),
        p("noise_seed", "-", nonneg, "seed for the landform's final wobble alone (0: from `seed`)")
            .prov("structural"),
        p("water_substeps", "substeps per tick", Range::at_least(1.0), "free-water solver substeps per tick")
            .grade("N")
            .prov("numerics"),
        p("free_transfer_cap", "fraction of a cell per substep", nonneg, "cap on one cell's free-water change per substep (0: none)")
            .grade("N")
            .prov("numerics"),
        p("free_flow_deadband", "cells of head", nonneg, "head difference required for a horizontal free-water offer or virtual-pipe head drive (0: any); 12.5 micrometres at 0.125 m cells with the default; level water is an exact fixed point above zero")
            .grade("N")
            .prov("numerics"),
        p("film_retention_rock_m", "m", nonneg, "free water a cell on rock or bedrock keeps against horizontal flow; only the excess spreads (0: none)")
            .grade("B")
            .prov("measured"),
        p("film_retention_soil_m", "m", nonneg, "free water a cell on soil keeps against horizontal flow; only the excess spreads (0: none)")
            .grade("B")
            .prov("measured"),
        p("film_hold_m", "m", nonneg, "free water over open sky standing above its retention by no more than this does not conduct (surface tension pins the film), so a drained slope comes to rest (0: none)")
            .grade("C")
            .prov("placeholder"),
        p("water_sleep.eps", "cells of water", nonneg, "sleeping water (enabled by default): how far changes from outside the exchange and the fall (rain, seeps, drains, drinks) may move a sleeper's water before it wakes")
            .grade("N")
            .prov("numerics"),
        p("water_sleep.rest_substeps", "substeps", Range::at_least(1.0), "sleeping water: substeps in a row a column stays at rest before it sleeps")
            .grade("N")
            .prov("numerics"),
        p("water_sleep.still_head_cells", "cells of head", nonneg, "sleeping water: a sky-open face is still within this head difference and still_speed_m_per_s; both limits are multiplied by wake_factor for a sleeper (0 with speed 0: every flow stirs)")
            // STILL-TOLERANCE (2026-11-30) moved the default from 1e-4.
            .retired(&[1e-4])
            .grade("N")
            .prov("numerics"),
        p("water_sleep.still_speed_m_per_s", "m/s", nonneg, "sleeping water: the fastest depth-averaged flow a still face carries")
            .grade("N")
            .prov("numerics"),
        p("water_sleep.wake_factor", "x the still thresholds", Range::at_least(1.0), "sleeping water: how many times the still head and speed a face must pass to wake a sleeper (hysteresis)")
            .grade("N")
            .prov("numerics"),
        p("water_sleep.pool_wake_cells", "cells of water", Range::closed(0.0, 0.5), "sleeping water: asleep sky-open columns joined over submerged faces share every change as one pool; a member whose own change differs from the pool's mean by more than this wakes (0: no pools)")
            .grade("N")
            .prov("numerics"),
        p("pipes.manning_rock", "s/m^(1/3)", positive, "virtual pipes: Manning roughness of a face whose bed is rock or bedrock")
            .grade("B")
            .prov("measured"),
        p("pipes.manning_soil", "s/m^(1/3)", positive, "virtual pipes: Manning roughness of a face whose bed is soil")
            .grade("B")
            .prov("measured"),
        p("pipes.cfl", "Courant number", positive, "virtual pipes: the Courant number the hydraulic substep is split to, dt (|u| + sqrt(g h)) <= cfl * voxel_m")
            .grade("N")
            .prov("numerics"),
        p("pipes.max_steps", "steps per substep", Range::at_least(1.0), "virtual pipes: the most pipe steps one hydraulic substep takes")
            .grade("N")
            .prov("numerics"),
        p("pipes.theta", "weight", Range::closed(0.0, 1.0), "virtual pipes: flux-centring weight (1: Bates 2010 unmodified; below it a face's momentum mixes with its in-line neighbours')")
            .grade("N")
            .prov("numerics"),
        p("pipes.froude_max", "Froude number", nonneg, "virtual pipes: the largest Froude number a face carries (0: no cap)")
            .grade("N")
            .prov("numerics"),
        p("pipes.damping_per_s", "1/s", nonneg, "virtual pipes: linear damping of a face's momentum beside friction, so a disturbed lake levels instead of sloshing (0: none); full at pipes.damping_depth_m of flow depth")
            .grade("N")
            .prov("numerics"),
        p("pipes.damping_depth_m", "m", nonneg, "virtual pipes: the flow depth at which the momentum damping reaches its full rate, in proportion below it (0: full at every depth)")
            .grade("N")
            .prov("numerics"),
        p("pipes.spring_pool_columns", "columns", Range::at_least(1.0), "the standing-water columns round the spring its delivery is spread over each substep, nearest first")
            .grade("N")
            .prov("placeholder"),
        p("pipes.stop_m2_per_s", "m²/s", nonneg, "virtual pipes: a face with no head drive (surfaces within free_flow_deadband) whose discharge has decayed to this or less stops exactly (0: the deadband's stop alone)")
            .grade("N")
            .prov("numerics"),
        p("soil_layer_first_rows", "voxel rows", Range::at_least(1.0), "rows in a soil run's top bucket layer (the second has as many again)")
            .grade("N")
            .prov("numerics"),
        p("soil_layer_growth", "ratio", Range::at_least(1.0), "each soil layer below the second is this many times the one above")
            .grade("N")
            .prov("numerics"),
        p("soil_layer_max", "layers", Range::closed(1.0, 8.0), "bucket layers per soil run; the last takes every row below")
            .grade("N")
            .prov("numerics"),
        // Water.
        p("rain_m_per_s", "m/s", nonneg, "R0: prescribed rain onto exposed tops (open budget) and the unit of a mode's rate_r0")
            .search(1e-5, 1e-4)
            .log()
            .grade("A")
            .prov("placeholder"),
        p("evaporation_m_per_s", "m/s", nonneg, "evaporation from exposed free-water surfaces")
            .search(1e-6, 3e-5)
            .log()
            .grade("D")
            .prov("tuned"),
        p("spring_k_m2_per_s", "m2/s", nonneg, "spring conductance from the aquifer: Q = k * max(head - h_spring, 0)")
            .grade("C"),
        p("aquifer_porosity", "fraction of footprint", positive, "aquifer pore space per metre of head (>= soil's 0.35)")
            .grade("B")
            .prov("derived"),
        p("initial_aquifer_head_m", "m above y=0", nonneg, "water table at creation (0: a dry aquifer)")
            .grade("C")
            .prov("tuned"),
        p("outlet_m3_per_s", "m3/s", nonneg, "free water an open outlet exports").grade("C").prov("tuned"),
        p("initial_atmosphere_m3", "m3", nonneg, "water aloft at creation (closed budget)").prov("structural"),
        p("reentry_m3_per_s", "m3/s", nonneg, "closed budget: the stream returned at the spring cell").grade("C").prov("tuned"),
        p("reentry_floor_head_m", "m above y=0", nonneg, "water table at which the aquifer-fed stream stops").prov("structural"),
        p("lake_drain_m2_per_s", "m3/s per m of head", nonneg, "lake floor joined to the aquifer: flow = k * (lake - table)")
            .grade("C")
            .prov("derived"),
        // The Core (CORE-SEASON; its `enabled` switch is a bool, no row). In units of the
        // stream's base flow, `reentry_m3_per_s`.
        p("core.seep_per_pump", "x the base flow", nonneg, "the Core: groundwater seeping from the aquifer into its reservoir; in a dry season, the season's draw on the water table")
            .search(0.5, 4.0)
            .grade("C")
            .prov("budget:CORE-SEASON (a 2 h season draws ~0.25 m off the wide world's table at 2)"),
        p("core.reservoir_set_s", "s of base flow", nonneg, "the Core: the reservoir's set point (the wet season's seep tops it up to here; founded empty); the storms' buffer")
            .search(600.0, 3600.0)
            .grade("C")
            .prov("budget:CORE-SEASON (a 5 min downpour at the swell's 5x draws ~1200 s of base flow)"),
        p("core.reservoir_cap_s", "s of base flow", nonneg, "the Core: the reservoir's capacity; the seep stops here")
            .search(7200.0, 43200.0)
            .grade("C")
            .prov("budget:CORE-SEASON (set point + a 2 h season's seep at 2x with room)"),
        p("core.surge_per_pump", "x the base flow", nonneg, "the Core: the return surge added outside a season while the reservoir stands over its set point")
            .search(0.5, 4.0)
            .grade("C")
            .prov("budget:CORE-SEASON (returns a season's store in ~1 h)"),
        p("core.surge_band_s", "s of base flow", positive, "the Core: the surge is full this far over the set point, in proportion below")
            .grade("N")
            .prov("numerics"),
        p("core.dry_pump_share", "fraction of the wet flow", nonneg, "the Core: the pump inside a dry season (0: the spring stops; a trickle above)")
            .search(0.0, 0.3)
            .grade("C")
            .prov("decision (Wrysk: 'stream could maybe trickle but doesn't have to')"),
        // The drawdown (LAKE-DRAWDOWN), in metres of water table a game day.
        p("core.drawdown", "bool", Range::fraction(), "the Core's drawdown: a dry season draws the table and the lake down to a low-water floor, and the pump's return brings them back (off: the Core before it)")
            .prov("decision (Wrysk 2026-12-08: the lake falls about 0.6 m in the dry season and comes back in about two game days)"),
        p("core.dry_draw_m_per_day", "m of table / game day", nonneg, "the Core's drawdown: its dry-season draw on the water table (and the lake on it), at the table's storage with the lake full")
            .search(0.1, 0.4)
            .grade("C")
            .prov("decision (Wrysk 2026-12-08: about 0.6 m in the first 2.5-day dry season, ~0.24 m a game day)"),
        p("core.low_water_m", "m under the lake's datum", nonneg, "the Core's drawdown: the low-water floor; the dry season's draw stops when the table reaches it")
            .search(0.5, 1.5)
            .grade("C")
            .prov("decision (Wrysk 2026-12-08: a floor near 1 m below the wet-season level)"),
        p("core.return_m_per_day", "m of table / game day", nonneg, "the Core's drawdown: the return of its store over the set point into the aquifer while its pump runs outside a dry season")
            .search(0.15, 0.6)
            .grade("C")
            .prov("decision (Wrysk 2026-12-08: the lake comes back in about two game days)"),
        p("core.lake_lag_m", "m", positive, "the Core's drawdown: how far the lake may stand off the moving table; sizes the lake's floor link (area x rate / lag, at least lake_drain_m2_per_s)")
            .grade("N")
            .prov("budget:LAKE-DRAWDOWN (within a voxel of 0.125 m)"),
        p("spring_offset_fraction", "fraction of the ring", Range::fraction(), "where the spring stands, along the ring from the lowest ground")
            .search(0.05, 0.5)
            .prov("design"),
        p("spring_depth_fraction", "fraction of the depth", Range::fraction(), "where the spring stands in depth (mid-depth)")
            .search(0.2, 0.8)
            .prov("design"),
        p("standing_support_fill", "fraction of a cell", Range::fraction(), "a cell holds the water above it up as standing water at this fill or more")
            .search(0.3, 0.7)
            .prov("placeholder (design/backlog.md section 1 row 84)"),
        p("soil_hold_deg", "degrees from level", Range::closed(0.0, 90.0), "soil holds on ground whose real slope (the voxel ground blurred over a ball of 3 voxels) is gentler than this and slides off steeper ground; the latticevine takes only faces where soil cannot hold (0: soil holds nowhere)")
            .search(30.0, 60.0)
            .grade("C")
            .prov("decision (Wrysk 2026-12-14: the ground knows its real slope; 45 to start)"),
        p("outlet_weir_per_tick", "fraction of a brim-full cell per tick", Range::fraction(), "the outlet weir's share of a brim-full sill cell passed per tick (head^1.5)")
            .search(0.01, 0.2)
            .log()
            .grade("C")
            .prov("tuned:T6 'a weir, not a straw'"),
        p("slow_water_every", "water steps", Range::at_least(1.0), "the slow water clock: drainage, the water table and lake floor seepage each cover this many water steps per run (1: every step)")
            .grade("N")
            .prov("numerics"),
        // GPU-WATER-D: a choice, not a number. GPU-WATER-DEFAULT: gpu by default, always written.
        p("water_backend", "mode (cpu, gpu)", Range::any(), "what steps the free water: gpu (the default: the substep loop as compute shaders in fixed point with one readback a tick; soil drainage, the table and the outlet stay on the CPU; falls back to the CPU where no Vulkan adapter has the 12 storage buffers a stage it binds and where the device is refused: CUBARIUM_WATER_GPU=off, as labd sets off its GPU lanes; an agent's run that names no card in CUBARIUM_GPU; a test without CUBARIUM_WATER_GPU_TESTS=1) or cpu")
            .grade("N")
            .prov("numerics"),
        // The porous materials: the soil's and the rock's pore space and drainage.
        // The day clock.
        p("day.length_min", "min of sim time", positive, "one day and night (cycle); the 'day' the climate counts in")
            .grade("C")
            .prov("decision"),
        p("day.daylight", "fraction of the cycle", Range::closed(0.05, 0.95), "the share of the cycle the sun is up")
            .search(0.4, 0.7)
            .grade("B")
            .prov("decision"),
        p("day.start_hour", "h on the day's 24 h clock", Range::closed(0.0, 24.0).open_hi(), "where a fresh world starts")
            .prov("decision"),
        p("day.latitude", "deg north", Range::closed(-90.0, 90.0), "local clock: the place whose sunrise the day follows")
            .optional()
            .prov("decision"),
        p("day.longitude", "deg east", Range::closed(-180.0, 180.0), "local clock: the place's longitude")
            .optional()
            .prov("decision"),
        p("day.noon_elevation_deg", "deg above the horizon", Range::closed(0.0, 90.0).open_lo(), "the sun's elevation at noon")
            .search(30.0, 85.0)
            .grade("D")
            .prov("physical"),
        p("day.twilight_deg", "deg", Range::closed(0.0, 90.0).open_lo(), "civil twilight: daylight is a smoothstep of the elevation over +/- this")
            .search(3.0, 12.0)
            .prov("physical (civil twilight)"),
        p("day.temperature_peak_fraction", "fraction of the daylight from sunrise", Range::closed(0.0, 1.0).open_lo(), "where in the daylight the temperature and the afternoon convection peak")
            .search(0.5, 0.8)
            .prov("physical"),
        p("day.civil_daylight", "fraction of the day", Range::closed(0.05, 0.95), "the civil clock's daylight (local without a place; a clock that is off), centred on noon")
            .search(0.4, 0.6)
            .prov("decision"),
        p("day.plant_night_factor", "fraction of the daytime rate", Range::fraction(), "plant maintenance and senescence in the dark (1: no night rule)")
            .evolve()
            .prov("decision"),
        // The year as the planetoid's orbit (YEAR-SUN, Wrysk 2026-12-05: tilt and distance,
        // each with its own strength, not in step; real in the sim, effect on life at zero).
        p("year.tilt_strength", "x the swings", Range::closed(0.0, 2.0), "the tilt season's strength: day length and noon height swing over the year (0: none)")
            .search(0.0, 1.5)
            .prov("decision"),
        p("year.tilt_daylight_swing", "fraction of the day", Range::closed(0.0, 0.45), "at tilt strength 1, the share of a day the daylight gains at tilt midsummer and loses at midwinter")
            .search(0.0, 0.2)
            .prov("placeholder (YEAR-SUN: plainly visible, tuned by play)"),
        p("year.tilt_noon_swing_deg", "deg", Range::closed(0.0, 60.0), "at tilt strength 1, how much higher the noon sun stands at tilt midsummer and lower at midwinter")
            .search(0.0, 30.0)
            .prov("placeholder (YEAR-SUN: plainly visible, tuned by play)"),
        p("year.distance_strength", "x the eccentricity", Range::closed(0.0, 2.0), "the distance season's strength: the red sun swells and brightens, then shrinks and dims (0: none)")
            .search(0.0, 1.5)
            .prov("decision"),
        p("year.eccentricity", "-", Range::closed(0.0, 0.45), "at distance strength 1, the orbit's eccentricity: nearest at 1 - e of the mean distance, farthest at 1 + e")
            .search(0.0, 0.3)
            .prov("placeholder (YEAR-SUN: plainly visible, tuned by play)"),
        p("year.precession", "fraction of a year per year", Range::closed(0.0, 0.5), "how far the orbit slips against the tilt season (the counted year, summer to summer) each year (0: in step); the orbit takes 1 / (1 - this) years, the great year 1 / this")
            .search(0.0, 0.5)
            .prov("decision (a fast precession; the amount a placeholder)"),
        p("year.life_effect", "fraction", Range::fraction(), "how much of the tilt season (day length and noon height) the amounts of light and energy see (the plants' day, the plant night rule, the day's temperature curve, the hours a body dries; 0: today's day exactly; 1: the season's); the drawn sun, and the animals' waking, sleeping and hunting by it, always follow the season")
            .prov("decision (effect on life starts at zero)"),
        p("year.distance_light_effect", "fraction", Range::fraction(), "how much of the near sun's light the plants see: plant light is 1 + this x (the season's brightness - 1) of today's (0: today's light all year; 1: the distance season's whole swing); multiplies with the tilt season's day")
            .prov("decision (Wrysk 2026-12-07 'B': light and heat, held at zero until the food web is balanced)"),
        p("year.distance_heat_effect", "fraction", Range::fraction(), "how much of the near sun's heat the land's drying sees: open-water evaporation, plant transpiration and a body's drying by day run at 1 + this x (the season's brightness - 1) of today's rate (0: today's drying all year; 1: the distance season's whole swing)")
            .prov("decision (Wrysk 2026-12-07 'B': light and heat, held at zero until the food web is balanced)"),
        // The climate.
        p("climate.weather_speed", "x nature", positive, "how much faster than nature the weather runs, when fixed (\"auto\" otherwise)")
            .optional()
            .search(1.0, 12.0)
            .log()
            .grade("C")
            .prov("decision"),
        p("climate.temperature_c", "degC", nonneg_inf, "mean air temperature").grade("A").prov("preset"),
        p("climate.diurnal_c", "degC", nonneg_inf, "diurnal swing, +/-").search(2.0, 5.0).grade("A").prov("preset"),
        p("climate.drift_sd_c", "degC", nonneg_inf, "day-to-day drift's standard deviation").grade("B").prov("preset"),
        p("climate.drift_days", "days of nature", nonneg_inf, "the drift's time scale").grade("B").prov("preset"),
        p("climate.fronts_per_day", "per day", nonneg_inf, "cold fronts per day").grade("B").prov("preset"),
        p("climate.front_min_c", "degC", nonneg_inf, "shallowest front").grade("B").prov("preset"),
        p("climate.front_max_c", "degC", nonneg_inf, "deepest front").grade("B").prov("preset"),
        p("climate.front_onset_min", "min of nature", nonneg_inf, "a front's cooling ramp").grade("B").prov("preset"),
        p("climate.front_recovery_days", "days of nature", nonneg_inf, "a front's recovery").grade("B").prov("preset"),
        p("climate.front_window_min", "min of nature", nonneg_inf, "F = 1 this long after a front arrives").grade("B").prov("preset"),
        p("climate.rain_cool_min", "min of nature", nonneg_inf, "rain cooling's time constant").grade("B").prov("preset"),
        p("climate.capacity_share", "fraction of the world's water", positive_inf, "what the air holds at the mean temperature")
            .search(0.01, 0.1)
            .log()
            .grade("A")
            .prov("preset"),
        p("climate.afternoon_width", "fraction of the cycle", nonneg_inf, "the afternoon convection bump's width").grade("A").prov("preset"),
        p("climate.cooling_cap_c_per_h", "degC per sim hour", nonneg_inf, "cap on the cooling rate K").grade("N").prov("numerics"),
        p("climate.dry_gap_min_s", "s", nonneg_inf, "shortest wait after an event before a natural start (0/0: off)")
            .search(0.0, 1800.0)
            .grade("C")
            .prov("decision"),
        p("climate.dry_gap_max_s", "s", nonneg_inf, "longest wait after an event before a natural start")
            .search(0.0, 1800.0)
            .grade("C")
            .prov("decision"),
        // Biological year and Core dry-season cycle (DRY-SEASON -> CORE-SEASON -> ECO-C2).
        p("climate.bio_year_days", "world days", nonneg, "biological year length in world days (0: no year clock); decoupled from the Core dry-season cycle")
            .search(10.0, 120.0)
            .grade("C")
            .prov("decision (Wrysk 2026-12-02: 8 h bio-year = 40 twelve-minute days)"),
        p("climate.rain_draw_s", "s of sim time", positive, "a natural storm start is drawn every this many seconds (each with probability 1 - exp(-hazard * rain_draw_s / 3600))")
            .search(5.0, 60.0)
            .prov("placeholder (WEATHER-TIMING: 10 s = 20 minutes of a 12-minute day; 60 was the old once-a-minute draw)"),
        p("climate.wet_trend_sd", "log units", nonneg, "rainier and drier days: the sd of the seeded log-normal trend on the natural rain hazards and, with spells, the fair stretches' divisor (0: off)")
            .search(0.0, 1.0)
            .grade("C")
            .prov("placeholder (WEATHER-TIMING; Wrysk 2026-12-07: weather trends over day+ scales)"),
        p("climate.wet_trend_days", "world days", positive, "the wetness trend draws a new value this many world days apart and eases between them")
            .search(0.5, 4.0)
            .grade("C")
            .prov("placeholder (WEATHER-TIMING)"),
        // The spell machine (RAIN-SPELLS; its `spells` switch is a bool, no row).
        p("climate.spell_fair_min_h", "game hours", nonneg, "spells: the shortest fair stretch after a spell in the wet season (divided by the natural rain's multiplier)")
            .search(0.0, 24.0)
            .grade("C")
            .prov("placeholder (RAIN-SPELLS; Wrysk 2026-12-10: fair days between rainy days and storm fronts)"),
        p("climate.spell_fair_max_h", "game hours", nonneg, "spells: the longest fair stretch after a spell in the wet season (divided by the natural rain's multiplier)")
            .search(12.0, 96.0)
            .grade("C")
            .prov("placeholder (RAIN-SPELLS)"),
        p("climate.spell_floor_m", "moisture M", nonneg, "spells: a spell's rain never draws the sky's moisture below this, and a spell waits until the sky holds its rain at its least rate above it")
            .search(0.2, 0.8)
            .grade("C")
            .prov("placeholder (RAIN-SPELLS: the downpour's old stop, 0.5)"),
        p("climate.spell_rainy_share", "fraction of spells", Range::fraction(), "spells: the share of the wet season's spells that are rainy days (times the season's rain multiplier); the rest are storm fronts")
            .search(0.2, 0.8)
            .grade("C")
            .prov("placeholder (RAIN-SPELLS)"),
        p("climate.spell_rainy_min_h", "game hours", nonneg, "spells: the shortest rainy day")
            .search(3.0, 12.0)
            .grade("C")
            .prov("decision (Wrysk 2026-12-10: half or the entire day; the brief's 6-24 game hours)"),
        p("climate.spell_rainy_max_h", "game hours", nonneg, "spells: the longest rainy day")
            .search(12.0, 24.0)
            .grade("C")
            .prov("decision (Wrysk 2026-12-10: half or the entire day; the brief's 6-24 game hours)"),
        p("climate.spell_rainy_r0_min", "x R0", nonneg, "spells: a rainy day rains at least this while the sky holds water above the floor")
            .search(0.05, 0.5)
            .prov("placeholder (RAIN-SPELLS)"),
        p("climate.spell_rainy_r0_max", "x R0", nonneg, "spells: a rainy day rains at most this, however much the sky holds")
            .search(0.3, 1.5)
            .prov("placeholder (RAIN-SPELLS)"),
        p("climate.spell_storm_min_h", "game hours", nonneg, "spells: a storm front's shortest hard rain")
            .search(0.25, 1.0)
            .grade("C")
            .prov("decision (Wrysk 2026-12-10: a storm front comes in for an hour)"),
        p("climate.spell_storm_max_h", "game hours", nonneg, "spells: a storm front's longest hard rain")
            .search(1.0, 3.0)
            .grade("C")
            .prov("decision (Wrysk 2026-12-10: a storm front comes in for an hour)"),
        p("climate.spell_storm_edge_h", "game hours", nonneg, "spells: a storm front's clouds roll in over this before its hard rain, and it clears over this after")
            .search(0.25, 2.0)
            .prov("placeholder (RAIN-SPELLS)"),
        p("climate.spell_storm_tail_r0", "x R0", nonneg, "spells: the rain a storm front clears with")
            .search(0.0, 1.0)
            .prov("placeholder (RAIN-SPELLS)"),
        p("climate.spell_overcast", "fraction of the sky", Range::fraction(), "spells: the least cloud cover through a rainy day and a storm's hard rain (visual only)").prov("visual"),
        p("climate.spell_full_m", "moisture M", nonneg, "spells: in the wet season a sky fuller than this brings the next spell sooner, by its water above spell_floor_m over this one's (at or under spell_floor_m: off)")
            .search(0.55, 1.0)
            .prov("placeholder (RAIN-SPELLS; Wrysk 2026-12-10 kqqkt A: spells come sooner when the sky is fuller)"),
        p("climate.dry_season_every_days", "world days", nonneg, "base Core wet+dry reference period in world days (wet_0 = max(every - len, 0); 0: none)")
            .search(3.0, 20.0)
            .grade("C")
            .prov("tuned (ECO-C2 working default; Wrysk 5-10 day first dry window)"),
        p("climate.dry_season_len_days", "world days", nonneg, "cycle-0 dry season length in world days (0: none)")
            .search(0.25, 5.0)
            .grade("C")
            .prov("tuned (ECO-C2 working default)"),
        p("climate.dry_season_phase_days", "world days", nonneg, "world days from founding to the first dry season")
            .search(3.0, 15.0)
            .grade("C")
            .prov("decision (Wrysk 2026-12-02: first dry season 5-10 days in)"),
        p("climate.dry_season_len_step_days", "world days per cycle", nonneg, "additional world days added to each subsequent dry season (0: flat)")
            .search(0.0, 2.0)
            .grade("C")
            .prov("tuned (ECO-C2 working default; Wrysk: dry seasons lengthen over time)"),
        p("climate.dry_season_len_max_days", "world days", nonneg, "upper cap on a progressive dry season's length")
            .search(1.0, 15.0)
            .grade("C")
            .prov("tuned (ECO-C2 working default)"),
        p("climate.dry_season_wet_step_days", "world days per cycle", nonneg, "world days subtracted from each subsequent wet spell (0: flat)")
            .search(0.0, 2.0)
            .grade("C")
            .prov("tuned (ECO-C2 working default; Wrysk: wet seasons shorten over time)"),
        p("climate.dry_season_wet_min_days", "world days", nonneg, "lower floor on a progressive wet spell's length")
            .search(1.0, 10.0)
            .grade("C")
            .prov("tuned (ECO-C2 working default)"),
        p("climate.dry_season_jitter_days", "world days", nonneg, "each dry season starts up to this many world days early or late, a seeded draw per cycle (held under 0.45 of the shortest wet spell and under the first's phase)")
            .search(0.0, 2.0)
            .grade("C")
            .prov("placeholder (WEATHER-TIMING; Wrysk 2026-12-07: the start \"should be somewhat hard to predict\")"),
        p("climate.dry_season_rain", "x the natural hazards", nonneg, "the natural rain hazards' multiplier in the heart of a dry season, eased in over the lead and out over the lag (0: no natural rain); with spells, the fair stretches are divided by it and the rainy days' share multiplied")
            .search(0.0, 1.0)
            .grade("C")
            .prov("placeholder (WEATHER-TIMING: 0.3; 1 from CORE-SEASON, 0.05 DRY-SEASON's)")
            .retired(&[1.0]),
        p("climate.dry_season_lead_days", "world days", nonneg, "the rain hazards ease from the wet level to dry_season_rain over this many world days before a dry season starts (0: a step)")
            .search(0.0, 4.0)
            .grade("C")
            .prov("placeholder (WEATHER-TIMING; Wrysk 2026-12-07: rain comes less often into the dry season, not a switch)"),
        p("climate.dry_season_lag_days", "world days", nonneg, "the rain hazards ease back to the wet level over this many world days after a dry season ends (0: a step)")
            .search(0.0, 3.0)
            .grade("C")
            .prov("placeholder (WEATHER-TIMING)"),
        p("climate.dry_season_warm_c", "degC", Range::any(), "the air runs this much warmer inside a dry season (the Core's cooling is off)")
            .search(0.0, 6.0)
            .grade("C")
            .prov("decision (Wrysk 2026-10-19: warmer, clear skies); a tropical dry season's 2-4 degC"),
        p("climate.dry_season_warm_min", "min of sim time", nonneg, "the season's warmth comes in and goes out over this")
            .search(5.0, 60.0)
            .prov("placeholder"),
        p("climate.dry_soil_evaporation_m_per_s", "m of water/s over a column (0.05/720 = 50 mm a 12-min world day)", nonneg, "the dry season's sun dries exposed topsoil: a dry-surfaced column's soil gives this times the dry season's level, the air's demand and the near sun's heat, out of the water above the wilting point in its upper dry_soil_evaporation_depth_m, into the air (0: off)")
            .search(0.0, 0.1 / 720.0)
            .grade("C")
            .prov("ECO-REBALANCE working default"),
        p("climate.dry_soil_evaporation_depth_m", "m (whole rows)", nonneg, "the dry season's soil evaporation draws from the surface soil run's rows within this depth; a column whose water table reaches into it keeps its water")
            .search(0.125, 1.0)
            .grade("C")
            .prov("ECO-REBALANCE working default"),
        p("climate.dry_season_rh", "RH at the season's mean temperature", Range::fraction(), "the dry season's air: the Core draws the sky's vapour above 1 - level x (1 - this) of what the air holds at the season's mean temperature into its reservoir (desert air, no clouds or showers in the season's heart; 1: off)")
            .search(0.1, 0.5)
            .grade("C")
            .prov("Wrysk 2026-12-11, card 20261211-rv2zb (about 20 %, Arizona)"),
        p("climate.dry_air_draw_s", "s of sim time", nonneg, "the dry season's draw: the vapour over the target relaxes to it over this (0: at once); well under a game hour, so the sky follows the drying land")
            .search(2.0, 30.0)
            .grade("C")
            .prov("ECO-REBALANCE working default"),
        p("climate.wet_break_s", "s of sim time", nonneg, "the wet season's break: once the dry season is over the Core returns the vapour it drew to the sky, what it still owes relaxing to 0 over this (0: at once; never more than its reservoir holds); about two game hours, so the wet season opens with rain or storms")
            .search(10.0, 360.0)
            .grade("C")
            .prov("Wrysk 2026-12-14, card 20261214-s5d48 (placeholder)"),
        p("climate.fog_form_rh", "RH", nonneg_inf, "fog forms at or above (visual only)").prov("visual"),
        p("climate.fog_clear_rh", "RH", nonneg_inf, "fog clears below (visual only)").prov("visual"),
        p("climate.fog_span_rh", "RH", nonneg_inf, "fog density span (visual only)").prov("visual"),
        p("climate.fog_dawn_before", "fraction of the cycle", nonneg_inf, "dawn window before sunrise (visual only)").prov("visual"),
        p("climate.fog_dawn_after", "fraction of the cycle", nonneg_inf, "dawn window after sunrise (visual only)").prov("visual"),
        p("climate.fog_burn_after", "fraction of the cycle", nonneg_inf, "fog burns off this far past sunrise (visual only)").prov("visual"),
        p("climate.fog_cooling_c_per_h", "degC per sim hour", nonneg_inf, "fog forms while the air cools faster (visual only)").prov("visual"),
        p("climate.fog_form_min", "min of nature", nonneg_inf, "fog's forming time (visual only)").prov("visual"),
        p("climate.fog_clear_min", "min of nature", nonneg_inf, "fog's clearing time (visual only)").prov("visual"),
        p("climate.strike_mean_s", "s", nonneg_inf, "mean lightning interval in a downpour (visual only)").prov("visual"),
        p("climate.strike_min_s", "s", nonneg_inf, "shortest lightning interval (visual only)").prov("visual"),
        p("climate.strike_max_s", "s", nonneg_inf, "longest lightning interval (visual only)").prov("visual"),
        p("climate.storm_stream_gain", "x stream flow", nonneg_inf, "stream swell at a downpour's peak (0: off)").grade("C").prov("decision"),
        p("climate.cc_per_c", "per degC", nonneg, "Clausius-Clapeyron: what the air holds grows by this fraction per degC")
            .search(0.05, 0.09)
            .prov("physical"),
        p("climate.rh_max", "RH", positive, "relative humidity never passes this: reaching it starts a forced downpour (the whole sky's RH under the cloud stage: a far safety valve there)")
            .search(1.1, 2.0)
            .grade("D")
            .prov("tuned:WX1"),
        p("climate.evaporation_rh_span", "RH", positive, "evaporation scales with max(0, 1 - RH) / this: the configured rate at RH 1 - span")
            .search(0.2, 0.8)
            .prov("design"),
        p("climate.stream_floor_rh", "RH", nonneg, "the atmosphere-fed stream draws only while the sky stands above this RH")
            .search(0.3, 0.7)
            .prov("tuned:WX1b"),
        p("climate.swell_rise_s", "s", positive, "the stream swell rises toward its target over this while it rains")
            .search(15.0, 120.0)
            .log()
            .prov("decision (Wrysk)"),
        p("climate.swell_fall_s", "s", positive, "the stream swell falls back over this after the rain")
            .search(15.0, 120.0)
            .log()
            .prov("decision (Wrysk)"),
        p("climate.auto_speed_exponent", "exponent", Range::any(), "the auto weather speed is (24 h / cycle length) to this power")
            .search(0.3, 1.0)
            .prov("decision (Wrysk #8)"),
        p("climate.founding_rh", "RH", nonneg, "the relative humidity a closed world's sky is founded at")
            .search(0.3, 0.9)
            .prov("tuned:WX1b"),
        p("climate.cloud_start_rh", "RH", Range::any(), "cloud cover begins at this RH (visual only)").prov("visual"),
        p("climate.cloud_span_rh", "RH", positive, "cloud cover rises from none to full over this much RH (visual only)").prov("visual"),
        p("climate.cloud_floor_drizzle", "fraction of the sky", Range::fraction(), "least cloud cover a drizzle falls from (visual only)").prov("visual"),
        p("climate.cloud_floor_shower", "fraction of the sky", Range::fraction(), "least cloud cover a shower falls from (visual only)").prov("visual"),
        p("climate.cloud_floor_downpour", "fraction of the sky", Range::fraction(), "least cloud cover a downpour falls from (visual only)").prov("visual"),
        // The cloud stage (CORE-SEASON; its `cloud_stage` switch is a bool, no row).
        p("climate.cloud_condense_min", "min of nature", nonneg_inf, "cloud stage: vapour past saturation condenses into the cloud store over this")
            .search(0.25, 5.0)
            .log()
            .prov("physical (saturation adjustment: seconds to minutes)"),
        p("climate.cloud_evaporate_min", "min of nature", nonneg_inf, "cloud stage: cloud evaporates into an unsaturated sky over this (the burn-off)")
            .search(0.5, 10.0)
            .log()
            .prov("physical (saturation adjustment)"),
        p("climate.cloud_rain_min", "min of nature", nonneg_inf, "cloud stage: cloud over the threshold rains out over this (autoconversion)")
            .search(5.0, 60.0)
            .log()
            .grade("C")
            .prov("physical (Kessler 1969: k = 1e-3 /s)"),
        p("climate.cloud_rain_threshold", "fraction of what the air holds at the mean", nonneg, "cloud stage: cloud under this does not rain")
            .search(0.0, 0.1)
            .grade("C")
            .prov("physical (Kessler 1969: 0.5 g/kg against ~20 g/kg saturation)"),
        p("climate.cloud_full_share", "fraction of what the air holds at the mean", positive, "cloud stage: the drawn cover is full at this much cloud (visual only)")
            .search(0.05, 0.3)
            .prov("visual"),
        p("climate.cloud_drizzle_r0", "x R0", nonneg, "cloud stage: the cloud's own rain reads as drizzle at this rate (stops under half)")
            .prov("visual"),
        p("climate.cloud_shower_r0", "x R0", nonneg, "cloud stage: the cloud's own rain reads as a shower at this rate")
            .prov("visual"),
        p("climate.cloud_downpour_r0", "x R0", nonneg, "cloud stage: the cloud's own rain reads as a downpour at this rate")
            .prov("visual"),
        p("climate.opening_min_s", "s", nonneg_inf, "the host's opening rain falls at least this long").grade("N").prov("preset"),
        // Ecological clock/production scaling (ECO-C4a / CLOCK-KNOBS): the two cross-layer
        // derivation inputs beside `world.day.*` and `world.climate.bio_year_days`.
        p("ecology.k_metab_over_day", "K_metab / K_day", positive, "animal metabolic clock ratio over the world day (drives derived fauna upkeep, motor respiration, sleep upkeep, gut throughput, and healing cost)")
            .search(0.5, 4.0)
            .grade("C")
            .prov("decision (ECO-C4a P4: 180x metabolic / 120x day = 1.5)"),
        p("ecology.p_world", "x Earth NPP", positive, "world primary-production multiplier over Earth tropical/subtropical NPP (drives derived plant assimilation, growth, fruit/nectar, glassfilm, and latticevine rates)")
            .search(1.0, 20.0)
            .grade("C")
            .prov("decision (ECO-C4a P4: 6x Earth tropical NPP)"),
    ];
    // ROCK-FOUNDING (2026-10-19): a fresh world's rock moisture (`hydrate::RockFounding`;
    // its `enabled` switch is a bool, which like the world's other switches has no row).
    rows.extend([
        p("rock_founding.residual_fill", "fraction of pore capacity", Range::fraction(), "the fill rock is founded at far from the table, the rain and the spring (default rock's wilting point)")
            .search(0.2, 0.5)
            .prov("placeholder"),
        p("rock_founding.fringe_m", "m", nonneg, "e-folding height of the founding's capillary fringe over the water table (0: none)")
            .search(0.125, 2.0)
            .prov("placeholder"),
        p("rock_founding.rain_depth_m", "m", nonneg, "depth below the sky surface (through porous ground) the founding wets rock to field capacity")
            .search(0.0, 2.0)
            .prov("placeholder"),
        p("rock_founding.spring_reach_m", "m", nonneg, "e-folding distance of the founding's wet halo round the spring (0: none)")
            .search(0.0, 4.0)
            .prov("placeholder"),
    ]);
    // Map editor checkpoint 2: the editor's water tools (`config::MapEditor`).
    rows.extend([
        p("map_editor.hose_m3_s", "m3/s", positive, "the map editor's hose: water poured per second of pouring at its default rate (the editor offers a few multiples of it)")
            .prov("placeholder"),
        p("map_editor.books_refresh_ms", "ms", positive, "the map editor's books (every store and the ledger's residual) are refreshed at most this often while its water runs; always after an authoring action")
            .grade("N")
            .prov("numerics"),
        p("map_editor.hose_reach_m", "m", nonneg, "the map editor's hose spreads what the cell under it cannot hold into the void cells with room within this distance across the ground, lowest first, nearest first within a row; the rest is refused")
            .prov("placeholder"),
    ]);
    // FOUNDING-FAST-B (Wrysk 2026-10-23: "waay too much time spent on water physics"): how a
    // fresh world's water is founded (`poured::Founding`).
    rows.extend([
        p("founding.water_preroll", "mode (direct, simulate)", Range::any(), "how a fresh world's water reaches the state its founders are placed on: direct (poured from the geometry: a short settle, the opening shower poured into the sky-fed perched basins, a static flood map) or simulate (the opening shower, drain, lake rest and stream watch stepped tick for tick)")
            .prov("decision"),
        p("founding.settle_ticks", "ticks", nonneg, "the direct founding's settle before the lake gate reads the world (the gate's own settle in the simulated founding)")
            .grade("N")
            .prov("numerics"),
        p("founding.flood_margin_m", "m", nonneg, "direct founding's flood map: head over a basin's resting level (its spill, or the lake's datum) still counted as under water")
            .search(0.0, 0.3)
            .prov("placeholder"),
        p("founding.stream_flood_m", "m", nonneg, "direct founding's flood map: water stood on every face of the stream's traced course from the spring to the lake")
            .search(0.0, 0.3)
            .prov("placeholder"),
    ]);
    // RAISED-LAKES (Wrysk 2026-10-23: "yah go with A"): lakes above the water table, declared
    // by their generator (`raised::RaisedLake`; its `sealed` switch is a bool, no row). None by
    // default, written as no key, so the rows are optional.
    rows.extend([
        p("raised_lakes.*.at.*", "voxel index", nonneg, "a raised lake's declared cell, x then y then z: a void cell inside its bowl, written by the generator")
            .optional()
            .prov("structural"),
        p("raised_lakes.*.level_y", "row", nonneg, "a raised lake's level: its water stands in the rows below this one, never past its bowl's spill")
            .optional()
            .prov("structural"),
        p("raised_lakes.*.feed_m3_per_s", "m3/s", nonneg, "a raised lake's own spring, out of the aquifer above the stream's floor; what tops the lake runs out over its lip (0: rain and the lakes above feed it)")
            .optional()
            .prov("placeholder"),
    ]);
    // ROCK-TERRAIN (Wrysk 2026-12-05: "yeah add exposed rock to the terrain"): options for
    // where a new world's rock shows, each an amount, none by default and written as no key,
    // so the rows are optional. Where and how much are Wrysk's to pick.
    rows.extend([
        p("exposed_rock.crests", "amount 0..1", Range::closed(0.0, 1.0), "bare crests and summits: ground nothing within 2 m stands more than 0 (a little) to 0.5 m (1) above, itself 1 m (a little) to 0.25 m (1) over the mean ground within 2 m, loses its soil; 0 none")
            .optional()
            .prov("placeholder"),
        p("exposed_rock.ledges", "amount 0..1", Range::closed(0.0, 1.0), "bare cliff-top ledges: ground within one voxel (a little) to 0.375 m (1) of a drop of 1.5 m (a little) to 0.75 m (1) loses its soil; 0 none")
            .optional()
            .prov("placeholder"),
        p("exposed_rock.scree", "amount 0..1", Range::closed(0.0, 1.0), "bare scree at cliff feet: ground within one voxel (a little) to 0.5 m (1) of a wall 1.5 m (a little) to 0.75 m (1) higher loses its soil; 0 none")
            .optional()
            .prov("placeholder"),
        p("exposed_rock.outcrops", "amount 0..1", Range::closed(0.0, 1.0), "rock outcrops: this times a quarter of the open ground, picked by a patchy field favouring rises, loses its soil, a third of it one voxel proud; 0 none")
            .optional()
            .prov("placeholder"),
    ]);
    for (mat, pore, perm, fc, wp, grade, prov) in [
        ("rock", 0.02, 0.001, 0.5, 0.2, "-", "placeholder ('provisional crevice number')"),
        ("soil", 0.35, 0.2, 0.65, 0.28, "-", "derived: a loam (voxel-plant-viability W)"),
    ] {
        let m = |field: &str, unit: &'static str, range: Range, what: &'static str| {
            p(&format!("materials.{mat}.{field}"), unit, range, what).grade(grade).prov(prov)
        };
        let unit_range = Range::closed(0.0, 1.0);
        rows.extend([
            m("pore_capacity", "fraction of voxel volume", unit_range, "the share of a voxel that holds pore water")
                .search(pore * 0.5, (pore * 1.5).min(1.0)),
            m("permeability_per_s", "fraction of pore capacity per s on a 0.25 m cell", nonneg, "how much of the pore capacity moves per second (conductivity = this x pore x 0.25 m)")
                .search(perm / 10.0, perm * 10.0)
                .log(),
            m("field_capacity", "fraction of pore capacity", unit_range, "the share of the pores the material holds against gravity")
                .search((fc - 0.2_f64).max(0.05), (fc + 0.2_f64).min(0.95)),
            m("wilting_point", "fraction of pore capacity", unit_range, "the share of the pores held too tightly for roots to draw")
                .search((wp - 0.15_f64).max(0.02), (wp + 0.15_f64).min(0.9)),
        ]);
    }
    // Colony P1 MAT-BUILT, WALL-MATERIALS: the built materials' water rules (Wrysk's Q3
    // 2026-10-22: timber, stone and earth are all building materials); the door is sealed by
    // default. Not searched: what a wall is made of is his call, not an ecological fit.
    let unit_range = Range::closed(0.0, 1.0);
    let timber = |field: &str, unit: &'static str, range: Range, what: &'static str| {
        p(&format!("materials.timber_wall.{field}"), unit, range, what)
    };
    rows.extend([
        timber("pore_capacity", "fraction of voxel volume", unit_range, "maximum water storage: 1 - 380/1540 = 0.753 by volume, from [Cown (1980), radiata pine sawn timber basic density 380 kg/m³](https://www.scionresearch.com/__data/assets/pdf_file/0006/59208/NZJFS1031980COWN508_520.pdf) and [USDA Wood Handbook ch. 4, cell-wall density 1540 kg/m³](https://research.fs.usda.gov/treesearch/62243)")
            .prov("derived (sawn radiata pine)").retired(&[0.02]),
        timber("permeability_per_s", "fraction of pore capacity per s on a 0.25 m cell", nonneg, "[Booker (1990), Table 3](https://www.scionresearch.com/__data/assets/pdf_file/0005/59936/NZJFS202231BOOKER.pdf#page=7): dried and water-resaturated radiata pine sawmill boards (sample 38), radial flow across a flat-sawn face, k = 1.4 × 10⁻¹⁵ m². K = kρg/μ ≈ 1.37 × 10⁻⁸ m/s for water near 20 °C. K / (0.753 × 0.25 m) ≈ 7.3 × 10⁻⁸ per s")
            .prov("derived (saturated cross-grain flow)").retired(&[0.001]),
        timber("field_capacity", "fraction of pore capacity", unit_range, "gravity-held storage approximated by [USDA Wood Handbook ch. 4](https://research.fs.usda.gov/treesearch/62243) fiber saturation at 30% water by dry mass. At basic density 380 kg/m³ this is 0.30 × 380/1000 = 0.114 by volume, or 0.114/0.753 of pore capacity")
            .prov("derived (fiber saturation)").retired(&[0.5]),
        timber("wilting_point", "fraction of pore capacity", unit_range, "bound moisture reference for seasoned wood, 12% equilibrium moisture by dry mass near 21 °C and 65% relative humidity ([USDA Wood Handbook ch. 4](https://research.fs.usda.gov/treesearch/62243)). On a green-volume basis this is 0.12 × 380/1000 = 0.0456 by volume, or 0.0456/0.753 of pore capacity. Roots cannot draw from built cells")
            .prov("derived (seasoned moisture reference)").retired(&[0.2]),
    ]);
    for (mat, prov) in [
        ("stone_wall", "placeholder (rock's crevice numbers: dressed rock)"),
        ("door", "placeholder (interim: a sealed door, no pore space)"),
        ("earth_wall", "derived (soil rammed to ~1.9 t/m3: pores 0.25, conductivity a tenth of soil's)"),
        ("dirt_pile", "placeholder (DIRT-PILE: a covered heap, sealed: no pore space, rain runs off)"),
        ("liner", "placeholder (CISTERN-3: plastic film over a pit's ground, sealed: no pore space, no flow)"),
    ] {
        let m = |field: &str, unit: &'static str, range: Range, what: &'static str| {
            p(&format!("materials.{mat}.{field}"), unit, range, what).prov(prov)
        };
        rows.extend([
            m("pore_capacity", "fraction of voxel volume", unit_range, "the share of a built cell that holds pore water"),
            m("permeability_per_s", "fraction of pore capacity per s on a 0.25 m cell", nonneg, "how much of the pore capacity moves per second (conductivity = this x pore x 0.25 m)"),
            m("field_capacity", "fraction of pore capacity", unit_range, "the share of the pores the built cell holds against gravity"),
            m("wilting_point", "fraction of pore capacity", unit_range, "the share of the pores held too tightly for roots to draw (no root reaches a built cell)"),
        ]);
    }
    for mode in ["drizzle", "shower", "downpour"] {
        let m = |field: &str, unit: &'static str, range: Range, what: &'static str| {
            p(&format!("climate.{mode}.{field}"), unit, range, what).prov("tuned")
        };
        rows.extend([
            m("lambda_max_per_h", "events per sim hour", nonneg_inf, "ceiling of the event hazard").search(0.5, 5.0).log().grade("C"),
            m("rh50", "RH or moisture M", any_inf, "humidity at which the hazard's logistic is half").search(0.7, 1.3).grade("C"),
            m("width", "RH or moisture M", positive_inf, "the logistic's width").grade("N"),
            m("g_aft", "x afternoon bump", any_inf, "convective boost (1 + g_aft * A)").search(0.5, 30.0).log().grade("C"),
            m("g_cool", "x cooling rate K", any_inf, "hazard boost from cooling air").search(0.0, 2.0).grade("C"),
            m("g_front", "x fresh-front flag", any_inf, "hazard boost in a fresh front").search(0.0, 5.0).grade("C"),
            m("rate_r0", "x R0", nonneg_inf, "the rate it rains at").search(0.05, 4.0).log().grade("A"),
            m("stop_rh", "RH or moisture M", nonneg_inf, "the event ends when its reading falls to this").search(0.3, 0.9).grade("C"),
            m("longest_min", "min of nature", positive_inf, "or when it has rained this long").search(10.0, 120.0).log().grade("B"),
            m("cool_c", "degC", any_inf, "while it rains the air relaxes toward this much cooler").grade("B"),
        ]);
    }
    rows.extend(crate::landform_rows::rows());
    rows.extend(crate::terrain_plan::rows());
    rows
}
