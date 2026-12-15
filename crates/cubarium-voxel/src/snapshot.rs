//! Save/load: the world's **state** written by field name behind a schema tag, and its
//! **config** beside it as a named-field document ([`crate::savedoc`]).
//!
//! The envelope is a map `{schema, config, world}` in named MessagePack
//! ([`crate::statecodec`], as the plant, animal and colony layers are): every struct a map
//! keyed by field name, every enum variant by name. The bulk arrays stay compact binary
//! entries inside it: `material` one code byte per cell, `free` and the pipes' discharges
//! little-endian `f64`s, the soil's per-column and per-run arrays
//! ([`crate::statecodec::compact`]). So the tolerance rules of [`crate::statecodec`] hold for
//! the world too: a field added to `State` (or to anything it holds by name: the weather,
//! the ledger, the soil) with `#[serde(default)]` loads an older save at its default, a field
//! removed is ignored, an **unknown field in a save is ignored** (never
//! `deny_unknown_fields`), a renamed one reads through `#[serde(alias)]`. A change to a compact
//! array's element type, or to what a saved field means, is a bump.
//!
//! The config is read over [`Config::default`]: a knob the save lacks takes its default, one
//! this build does not know is dropped with a note.
//!
//! **Converters** (Wrysk's save rule: saves back to 0.1 keep loading): [`READS`] lists every
//! schema this build reads. Schema 29, the last positional (`postcard`) world, reads through
//! [`v29`]; the schemas before it were refused before WORLD-SAVE and still are. A converter's
//! layout is frozen: `v29` mirrors the schema-29 state field for field, and reuses the
//! positional derives of the types it holds (`Soil`, `Slot`, `Weather`, `Ledger`, `Material`).
//! The test `a_schema_29_save_made_before_world_save_loads_as_the_same_world` loads a save the
//! schema-29 writer made; if a change to one of those types breaks it, freeze that type's
//! schema-29 layout inside `v29` rather than changing the fixture.

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::{Config, Ledger, Material, World};

/// Bumped to 2 for the plant boundary (`Ledger::transpiration_out`,
/// `World::terrain_version`) and to 3 for the water table
/// (`Config::initial_aquifer_head_m`, which sits inside the serialized world), and to 4
/// for the closed water budget (`World::atmosphere_m3`, `World::shower_left_m3`, the four
/// new `Ledger` terms and its shower count, and the `Config` switch with its two shower
/// knobs), and to 5 for the terrain generation recipe (`Config::landform`, which carries
/// a whole `Recipe` inside the serialized world), and to 6 for erosion and the hardness
/// field (the `Recipe` gained its `erosion` and `hollows` sections and its hardness
/// parameters, and lost the slope-derived soil the staged generator no longer uses).
/// and to 7 for carved hollows (the `Recipe`'s `hollows` section grew from an empty
/// marker into the shape the carve reads), and to 8 for layer-aware incision (the
/// `Erosion` section's single per-iteration cap became a pair, chosen by the hardness of
/// the bed being cut), and to 9 for structural benches (the `Recipe` gained its
/// `benches` section), and to 10 for the water inventory (`Recipe.water`), and to 11 for
/// the closed cycle the recipe turns on (five more `Water` fields), and to 12 for the
/// shower schedule (`World::next_shower_tick`, and the interval pair in both `Config` and
/// `Water`), and to 13 for the lake's recipe fields, and to **14** for
/// `Ledger::reentry_in`, the closed cycle's second return path — a stream at the spring
/// cell, and to **16** for the lake's wet shore (`Tiers::shore_m`, `shore_slope` and
/// `shore_lip_m`, package SW), and to **18** for the weather model (WX1: `World::weather`
/// replaces the shower allowance and schedule; `Config` gains `day` and `climate` and
/// loses the four shower knobs; `Ledger::showers` is `rain_events`), and to **19** for WX1b (`Water` and `Config`
/// lose `reentry_floor_fraction`: the stream's floor is RH 0.5), and to **20** for R2-world (every ecological number a knob: `Config` gains `materials`, `standing_support_fill`, `outlet_weir_per_tick` and `Climate` / `DayClock` / `Water` gain the numbers that were consts), and to **21** for the scenario maps' seed gate (`Water::{min_stream_m, min_halls, min_groves}`), and to **22** for the dry season (`Climate` gains `dry_season` and its four knobs). Postcard is not self-describing, so a new field is
/// a new format: earlier tags are refused, never migrated.
///
/// **23: SAVE-EXTENSIBLE** — the config moved out of the positional state into a named-field
/// document beside it.
///
/// **24: WATER-TABLE (a)** — `World::sat_rows`, the rows the water table holds saturated by
/// rule, joined the state.
///
///
/// **25: WATER-TABLE (b)** — the per-voxel pore store became soil buckets per (column, soil
/// run, layer) (`World::soil`, which also carries the saturated rows `World::sat_rows` held).
///
/// **26: CORE-SEASON** — the cloud store (`World::cloud_m3`), the Core's reservoir
/// (`World::reservoir_m3`), their ledger terms, and the weather's season warmth and cloud
/// rain joined the state.
///
/// **27: PIPES** — `World::pipe_flow`, the virtual pipes' face discharges (and the speed the
/// next exchange's Courant bound reads), joined the state.
///
/// **28: MAT-BUILT** — two built materials, `Material::StoneWall` (4) and `Material::Door` (5), and
/// the passage class (a door's own) that counts as a flip in the terrain change record.
///
/// **29: WALL-MATERIALS** — two more built walls, `Material::TimberWall` (6) and
/// `Material::EarthWall` (7); the stone wall keeps code 4 (renamed `StoneWall`, its name now
/// `stone_wall`). A saved material byte means something new. No conversion: pre-0.1 saves
/// start fresh.
///
/// **30: WORLD-SAVE** — the state written by field name (named MessagePack,
/// [`crate::statecodec`]), its bulk arrays compact binary entries. Nothing saved means
/// anything new: schema-29 saves load through [`v29`].
///
/// **What needs a bump** (Wrysk, 2026-10-08, and the save rule since): a change to what a
/// saved field or knob *means*, or one the tolerance rules in the module header cannot read
/// (a compact array's element type, a field retyped). **What does not:** a field of state
/// added with a default, removed or renamed; a config knob added, removed or retuning (the
/// document carries names, so an older save takes the new knob's default). WRAP-CORE's
/// `topology` (2026-10-23) is such a knob: a save without it is a ring, which every save
/// before it was, and a ring writes no `topology` key. A bump adds the schema it leaves to
/// [`READS`] with a converter.
pub const SCHEMA: u32 = 30;

/// Every world schema this build reads: [`SCHEMA`], and 29 through the converter [`v29`].
pub const READS: [u32; 2] = [29, SCHEMA];

/// Whether this build reads a world saved under `schema` (a save list's check, beside the
/// loader's own).
pub fn reads(schema: u32) -> bool {
    READS.contains(&schema)
}

/// **The world's saved state**, whichever schema it was read from: everything of [`World`]
/// but its config and its caches. Read by name from a schema-30 save; a field added here takes
/// `#[serde(default)]` (and joins [`StateOut`]).
#[derive(Deserialize)]
pub(crate) struct State {
    #[serde(deserialize_with = "raw::de_materials")]
    pub(crate) material: Vec<Material>,
    #[serde(deserialize_with = "raw::de_f64s")]
    pub(crate) free: Vec<f64>,
    #[serde(deserialize_with = "de_soil")]
    pub(crate) soil: crate::soil::Soil,
    pub(crate) aquifer_m3: f64,
    pub(crate) atmosphere_m3: f64,
    pub(crate) cloud_m3: f64,
    pub(crate) reservoir_m3: f64,
    pub(crate) weather: crate::weather::Weather,
    pub(crate) outlet_open: bool,
    pub(crate) tick: u64,
    pub(crate) terrain_version: u64,
    pub(crate) ledger: Ledger,
    #[serde(default)]
    pub(crate) outlet_cell: Option<(u32, u32, u32)>,
    #[serde(default)]
    pub(crate) spring_cell: Option<(u32, u32, u32)>,
    #[serde(default, with = "crate::statecodec::compact")]
    pub(crate) lake_drain: Vec<(u32, u32, u32)>,
    #[serde(default)]
    pub(crate) lake_datum_y: Option<u32>,
    #[serde(deserialize_with = "de_pipes")]
    pub(crate) pipe_flow: crate::water::PipeFlow,
    #[serde(default)]
    wall_clock_s: Option<f64>,
    #[serde(default)]
    pub(crate) terrain_log: crate::edit_log::TerrainLog,
    #[serde(default)]
    sleep: Option<cubarium_rules::water::sleep::History>,
}

/// [`State`] as a save writes it, borrowed from the world.
#[derive(Serialize)]
struct StateOut<'a> {
    #[serde(serialize_with = "raw::ser_materials")]
    material: &'a [Material],
    #[serde(serialize_with = "raw::ser_f64s")]
    free: &'a [f64],
    soil: crate::soil::SavedOut<'a>,
    aquifer_m3: f64,
    atmosphere_m3: f64,
    cloud_m3: f64,
    reservoir_m3: f64,
    weather: &'a crate::weather::Weather,
    outlet_open: bool,
    tick: u64,
    terrain_version: u64,
    ledger: &'a Ledger,
    outlet_cell: Option<(u32, u32, u32)>,
    spring_cell: Option<(u32, u32, u32)>,
    #[serde(with = "crate::statecodec::compact")]
    lake_drain: &'a Vec<(u32, u32, u32)>,
    lake_datum_y: Option<u32>,
    pipe_flow: PipesOut<'a>,
    wall_clock_s: Option<f64>,
    terrain_log: &'a crate::edit_log::TerrainLog,
    sleep: Option<cubarium_rules::water::sleep::History>,
}

impl<'a> StateOut<'a> {
    fn of(w: &'a World) -> StateOut<'a> {
        StateOut {
            material: &w.material,
            free: &w.free,
            soil: w.soil.saved(),
            aquifer_m3: w.aquifer_m3,
            atmosphere_m3: w.atmosphere_m3,
            cloud_m3: w.cloud_m3,
            reservoir_m3: w.reservoir_m3,
            weather: &w.weather,
            outlet_open: w.outlet_open,
            tick: w.tick,
            terrain_version: w.terrain_version,
            ledger: &w.ledger,
            outlet_cell: w.outlet_cell,
            spring_cell: w.spring_cell,
            lake_drain: &w.lake_drain,
            lake_datum_y: w.lake_datum_y,
            wall_clock_s: w.weather.wall_clock_s,
            terrain_log: &w.solid_log,
            sleep: w.sleep_history(),
            pipe_flow: PipesOut { x: &w.pipe_flow.x, z: &w.pipe_flow.z, speed: w.pipe_flow.speed },
        }
    }
}

/// The pipes' face discharges ([`crate::water::PipeFlow`]) by name, the two planes compact.
#[derive(Serialize)]
struct PipesOut<'a> {
    #[serde(serialize_with = "raw::ser_f64s")]
    x: &'a [f64],
    #[serde(serialize_with = "raw::ser_f64s")]
    z: &'a [f64],
    speed: f64,
}

#[derive(Deserialize)]
struct PipesIn {
    #[serde(deserialize_with = "raw::de_f64s")]
    x: Vec<f64>,
    #[serde(deserialize_with = "raw::de_f64s")]
    z: Vec<f64>,
    speed: f64,
}

fn de_pipes<'de, D: serde::Deserializer<'de>>(d: D) -> Result<crate::water::PipeFlow, D::Error> {
    let p = PipesIn::deserialize(d)?;
    Ok(crate::water::PipeFlow::Cpu(crate::water::PipeValues { x: p.x, z: p.z, speed: p.speed }))
}

fn de_soil<'de, D: serde::Deserializer<'de>>(d: D) -> Result<crate::soil::Soil, D::Error> {
    crate::soil::SavedIn::deserialize(d).map(crate::soil::Soil::from_saved)
}

/// The per-cell arrays as one binary entry each, written and read without a serde call per
/// cell: a material as its code byte (`Material as u8`, the code every save has used), an
/// `f64` as its 8 little-endian bytes.
mod raw {
    use serde::de::{Error, Visitor};
    use serde::{Deserializer, Serializer};

    use crate::Material;

    pub(super) fn ser_materials<S: Serializer>(m: &&[Material], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(bytemuck::cast_slice::<Material, u8>(m))
    }

    pub(super) fn ser_f64s<S: Serializer>(v: &&[f64], s: S) -> Result<S::Ok, S::Error> {
        #[cfg(target_endian = "little")]
        {
            s.serialize_bytes(bytemuck::cast_slice::<f64, u8>(v))
        }
        #[cfg(not(target_endian = "little"))]
        {
            let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
            s.serialize_bytes(&bytes)
        }
    }

    struct Materials;

    impl Visitor<'_> for Materials {
        type Value = Vec<Material>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("one material code byte per cell")
        }
        fn visit_bytes<E: Error>(self, b: &[u8]) -> Result<Vec<Material>, E> {
            let mut by_code = [None; 256];
            for m in Material::ALL {
                by_code[m as usize] = Some(m);
            }
            b.iter()
                .enumerate()
                .map(|(i, &c)| {
                    by_code[usize::from(c)]
                        .ok_or_else(|| E::custom(format!("material[{i}] has code {c}, which no material has")))
                })
                .collect()
        }
    }

    pub(super) fn de_materials<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Material>, D::Error> {
        d.deserialize_bytes(Materials)
    }

    struct F64s;

    impl Visitor<'_> for F64s {
        type Value = Vec<f64>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("little-endian f64s")
        }
        fn visit_bytes<E: Error>(self, b: &[u8]) -> Result<Vec<f64>, E> {
            if b.len() % 8 != 0 {
                return Err(E::custom(format!("{} bytes is not a whole number of f64s", b.len())));
            }
            Ok(b.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().expect("8 bytes"))).collect())
        }
    }

    pub(super) fn de_f64s<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<f64>, D::Error> {
        d.deserialize_bytes(F64s)
    }
}

/// **The converter from schema 29**, the last positional world (`postcard`, before
/// WORLD-SAVE): its state field for field in its order, frozen. Do not edit it to follow
/// `State`; a type it reuses that changes its positional layout gets its schema-29 copy here.
pub mod v29 {
    use serde::{Deserialize, Serialize};

    use crate::weather::{EventRecord, Front, RainMode, Strike, Sun, Weather, WeatherCounts};
    use crate::{Ledger, Material, World};

    pub const SCHEMA: u32 = 29;

    /// `Weather` as schema 29 wrote it, field for field in its order: before RAIN-SPELLS' spell
    /// machine (`Weather::spell`, which a converted save takes at its default). The skipped
    /// fields (the injected wall clock, the held year) were never written. A map's `water.bin`
    /// at its schema 1 wrote `Weather` the same way (`crate::map`).
    #[derive(Serialize, Deserialize)]
    pub(crate) struct WeatherV29 {
        sun: Sun,
        temp_c: f64,
        drift_c: f64,
        front: Option<Front>,
        rain_cool_c: f64,
        smooth_c: f64,
        cooling_c_per_h: f64,
        mode: RainMode,
        event: Option<EventRecord>,
        gap_until: u64,
        last_end: Option<u64>,
        fog: f64,
        last_strike: Option<Strike>,
        next_strike: u64,
        last_finished: Option<EventRecord>,
        swell: f64,
        stream_m3_s: f64,
        season_c: f64,
        cloud_mode: RainMode,
        cloud_rain_m_s: f64,
        counts: WeatherCounts,
    }

    impl From<WeatherV29> for Weather {
        fn from(v: WeatherV29) -> Weather {
            Weather {
                sun: v.sun,
                temp_c: v.temp_c,
                drift_c: v.drift_c,
                front: v.front,
                rain_cool_c: v.rain_cool_c,
                smooth_c: v.smooth_c,
                cooling_c_per_h: v.cooling_c_per_h,
                mode: v.mode,
                event: v.event,
                gap_until: v.gap_until,
                last_end: v.last_end,
                fog: v.fog,
                last_strike: v.last_strike,
                next_strike: v.next_strike,
                last_finished: v.last_finished,
                swell: v.swell,
                stream_m3_s: v.stream_m3_s,
                season_c: v.season_c,
                cloud_mode: v.cloud_mode,
                cloud_rain_m_s: v.cloud_rain_m_s,
                counts: v.counts,
                spell: Default::default(),
                wall_clock_s: None,
                year_hold: None,
            }
        }
    }

    impl From<&Weather> for WeatherV29 {
        fn from(w: &Weather) -> WeatherV29 {
            WeatherV29 {
                sun: w.sun,
                temp_c: w.temp_c,
                drift_c: w.drift_c,
                front: w.front,
                rain_cool_c: w.rain_cool_c,
                smooth_c: w.smooth_c,
                cooling_c_per_h: w.cooling_c_per_h,
                mode: w.mode,
                event: w.event,
                gap_until: w.gap_until,
                last_end: w.last_end,
                fog: w.fog,
                last_strike: w.last_strike,
                next_strike: w.next_strike,
                last_finished: w.last_finished,
                swell: w.swell,
                stream_m3_s: w.stream_m3_s,
                season_c: w.season_c,
                cloud_mode: w.cloud_mode,
                cloud_rain_m_s: w.cloud_rain_m_s,
                counts: w.counts,
            }
        }
    }

    /// `Ledger` as schema 29 wrote it, field for field in its order: before DRY-SOIL's
    /// `Ledger::soil_evaporation_out`, DRY-AIR's `Ledger::core_drawn` and WET-BREAK's
    /// `Ledger::core_returned` (a converted save reads 0 for all three). A map's `water.bin` at its
    /// schemas 1 and 2 wrote `Ledger` the same way (`crate::map`).
    #[derive(Serialize, Deserialize)]
    pub(crate) struct LedgerV29 {
        rain_in: f64,
        user_in: f64,
        evaporation_out: f64,
        outlet_out: f64,
        transpiration_out: f64,
        displaced_out: f64,
        initial_stored: f64,
        atmosphere_in: f64,
        atmosphere_out: f64,
        user_atmosphere_in: f64,
        initial_atmosphere: f64,
        rain_events: u64,
        reentry_in: f64,
        condensed: f64,
        cloud_evaporated: f64,
        cloud_rain: f64,
        core_seep: f64,
        core_pumped: f64,
    }

    impl From<LedgerV29> for Ledger {
        fn from(v: LedgerV29) -> Ledger {
            Ledger {
                rain_in: v.rain_in,
                user_in: v.user_in,
                evaporation_out: v.evaporation_out,
                outlet_out: v.outlet_out,
                transpiration_out: v.transpiration_out,
                displaced_out: v.displaced_out,
                initial_stored: v.initial_stored,
                atmosphere_in: v.atmosphere_in,
                atmosphere_out: v.atmosphere_out,
                user_atmosphere_in: v.user_atmosphere_in,
                initial_atmosphere: v.initial_atmosphere,
                rain_events: v.rain_events,
                reentry_in: v.reentry_in,
                condensed: v.condensed,
                cloud_evaporated: v.cloud_evaporated,
                cloud_rain: v.cloud_rain,
                core_seep: v.core_seep,
                core_pumped: v.core_pumped,
                soil_evaporation_out: 0.0,
                core_drawn: 0.0,
                core_returned: 0.0,
            }
        }
    }

    impl From<&Ledger> for LedgerV29 {
        fn from(l: &Ledger) -> LedgerV29 {
            LedgerV29 {
                rain_in: l.rain_in,
                user_in: l.user_in,
                evaporation_out: l.evaporation_out,
                outlet_out: l.outlet_out,
                transpiration_out: l.transpiration_out,
                displaced_out: l.displaced_out,
                initial_stored: l.initial_stored,
                atmosphere_in: l.atmosphere_in,
                atmosphere_out: l.atmosphere_out,
                user_atmosphere_in: l.user_atmosphere_in,
                initial_atmosphere: l.initial_atmosphere,
                rain_events: l.rain_events,
                reentry_in: l.reentry_in,
                condensed: l.condensed,
                cloud_evaporated: l.cloud_evaporated,
                cloud_rain: l.cloud_rain,
                core_seep: l.core_seep,
                core_pumped: l.core_pumped,
            }
        }
    }

    #[derive(Deserialize)]
    struct Envelope {
        _schema: u32,
        config: Vec<u8>,
        world: Positional,
    }

    /// `World`'s serialized fields as schema 29 wrote them (its `#[derive(Serialize)]` with
    /// the config and the caches skipped).
    #[derive(Deserialize)]
    struct Positional {
        material: Vec<Material>,
        free: Vec<f64>,
        soil: crate::soil::Soil,
        aquifer_m3: f64,
        atmosphere_m3: f64,
        cloud_m3: f64,
        reservoir_m3: f64,
        weather: WeatherV29,
        outlet_open: bool,
        tick: u64,
        terrain_version: u64,
        ledger: LedgerV29,
        outlet_cell: Option<(u32, u32, u32)>,
        spring_cell: Option<(u32, u32, u32)>,
        #[serde(default)]
        lake_drain: Vec<(u32, u32, u32)>,
        #[serde(default)]
        lake_datum_y: Option<u32>,
        /// `PipeFlow { x, z, speed }`.
        pipe_flow: (Vec<f64>, Vec<f64>, f64),
    }

    /// A schema-29 save's config document and state.
    pub(super) fn read(bytes: &[u8]) -> anyhow::Result<(Vec<u8>, super::State)> {
        let env: Envelope = postcard::from_bytes(bytes).map_err(|e| {
            anyhow::anyhow!(
                "the voxel world state does not read as schema {SCHEMA} (a damaged file): {e}"
            )
        })?;
        let p = env.world;
        let (x, z, speed) = p.pipe_flow;
        let state = super::State {
            material: p.material,
            free: p.free,
            soil: p.soil,
            aquifer_m3: p.aquifer_m3,
            atmosphere_m3: p.atmosphere_m3,
            cloud_m3: p.cloud_m3,
            reservoir_m3: p.reservoir_m3,
            weather: p.weather.into(),
            outlet_open: p.outlet_open,
            tick: p.tick,
            terrain_version: p.terrain_version,
            ledger: p.ledger.into(),
            outlet_cell: p.outlet_cell,
            spring_cell: p.spring_cell,
            lake_drain: p.lake_drain,
            lake_datum_y: p.lake_datum_y,
            wall_clock_s: None,
            terrain_log: Default::default(),
            sleep: None,
            pipe_flow: crate::water::PipeFlow::Cpu(crate::water::PipeValues { x, z, speed }),
        };
        Ok((env.config, state))
    }

    #[derive(Serialize)]
    struct EnvelopeOut<'a> {
        schema: u32,
        config: Vec<u8>,
        world: PositionalOut<'a>,
    }

    #[derive(Serialize)]
    struct PositionalOut<'a> {
        material: &'a [Material],
        free: &'a [f64],
        soil: &'a crate::soil::Soil,
        aquifer_m3: f64,
        atmosphere_m3: f64,
        cloud_m3: f64,
        reservoir_m3: f64,
        weather: WeatherV29,
        outlet_open: bool,
        tick: u64,
        terrain_version: u64,
        ledger: LedgerV29,
        outlet_cell: Option<(u32, u32, u32)>,
        spring_cell: Option<(u32, u32, u32)>,
        lake_drain: &'a [(u32, u32, u32)],
        lake_datum_y: Option<u32>,
        pipe_flow: (&'a [f64], &'a [f64], f64),
    }

    /// **For tests only**: `world` as the schema-29 writer wrote it (uncompressed), so a test
    /// in any crate can make a save from before WORLD-SAVE. Nothing ships through it.
    #[doc(hidden)]
    pub fn encode_for_tests(world: &World) -> Vec<u8> {
        postcard::to_stdvec(&EnvelopeOut {
            schema: SCHEMA,
            config: crate::savedoc::to_doc(&world.config),
            world: PositionalOut {
                material: &world.material,
                free: &world.free,
                soil: &world.soil,
                aquifer_m3: world.aquifer_m3,
                atmosphere_m3: world.atmosphere_m3,
                cloud_m3: world.cloud_m3,
                reservoir_m3: world.reservoir_m3,
                weather: (&world.weather).into(),
                outlet_open: world.outlet_open,
                tick: world.tick,
                terrain_version: world.terrain_version,
                ledger: (&world.ledger).into(),
                outlet_cell: world.outlet_cell,
                spring_cell: world.spring_cell,
                lake_drain: &world.lake_drain,
                lake_datum_y: world.lake_datum_y,
                pipe_flow: (&world.pipe_flow.x, &world.pipe_flow.z, world.pipe_flow.speed),
            },
        })
        .expect("a World always serializes")
    }
}

/// The named envelope. `schema` first, so [`crate::statecodec::head`] reads it alone.
#[derive(Serialize)]
struct EnvelopeOut<'a> {
    schema: u32,
    #[serde(with = "serde_bytes")]
    config: Vec<u8>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    explicit_retired: Vec<String>,
    world: StateOut<'a>,
}

#[derive(Deserialize)]
struct EnvelopeIn {
    #[serde(rename = "schema")]
    _schema: u32,
    config: serde_bytes::ByteBuf,
    #[serde(default)]
    explicit_retired: Vec<String>,
    world: State,
}

pub fn encode(world: &World) -> Vec<u8> {
    crate::statecodec::encode(&EnvelopeOut {
        schema: SCHEMA,
        config: crate::savedoc::to_doc(&world.config),
        explicit_retired: crate::savedoc::explicit_retired(&world.config, &Config::default(), crate::registry::world()),
        world: StateOut::of(world),
    })
}

/// **For tests only**: `world`'s config and saved state with every cache empty, the water
/// active sets included — a decode before the loader rebuilds them (a reader with no trusted
/// wet set). Nothing ships through it.
#[doc(hidden)]
pub fn cold_copy(world: &World) -> World {
    let w = world.clone();
    let state = State {
        material: (*w.material).clone(),
        free: w.free.to_vec(),
        soil: w.soil,
        aquifer_m3: w.aquifer_m3,
        atmosphere_m3: w.atmosphere_m3,
        cloud_m3: w.cloud_m3,
        reservoir_m3: w.reservoir_m3,
        wall_clock_s: w.weather.wall_clock_s,
        weather: w.weather,
        outlet_open: w.outlet_open,
        tick: w.tick,
        terrain_version: w.terrain_version,
        ledger: w.ledger,
        outlet_cell: w.outlet_cell,
        spring_cell: w.spring_cell,
        lake_drain: w.lake_drain,
        lake_datum_y: w.lake_datum_y,
        terrain_log: Default::default(),
        sleep: None,
        pipe_flow: w.pipe_flow,
    };
    World::from_state(w.config, state)
}

/// A snapshot this build cannot read because the format moved on.
///
/// Its own type, so a caller can tell **stale** from **damaged** without reading the
/// message: a world of a format no converter reads holds nothing that can be recovered,
/// while a truncated or corrupt one is a damaged world and has to be named rather than
/// replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SchemaMismatch {
    /// The schema the file claims.
    pub found: u32,
    /// The schema this build writes (it reads [`READS`]).
    pub expected: u32,
}

impl std::fmt::Display for SchemaMismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "voxel snapshot schema {} is not {}: made by another version of Cubarium whose world \
             state has another layout; start a fresh world",
            self.found, self.expected
        )
    }
}

impl std::error::Error for SchemaMismatch {}

/// Where a saved world's schema stands: a named envelope's `schema` entry, or a positional
/// save's leading tag; `None` for bytes that are neither, which are damage.
///
/// **The rule for a positional tag** (WORLD-SAVE-FIX): every positional world ever written,
/// from schema 1 (`postcard::to_stdvec(&Envelope { schema: 1, .. })`, cd8c1300d) to 29, the
/// last, starts with its schema as a postcard varint, and every one of those tags is below
/// 128, so it is the file's first byte, alone, in `1..=29` (a compressed save's after its
/// zstd frame is undone). Schema 30 and after are named, so no positional save has a tag of
/// 0 or above 29, nor a tag of more than one byte. Bytes outside that rule (a MessagePack
/// map that is not a world, an array, a named save cut short whose leading bytes happen to
/// read as a long varint) cannot be an old save, so they are damage, never another version:
/// telling a player their damaged world is "from another version" would have them start a
/// fresh one instead of recovering it.
fn head(bytes: &[u8]) -> Option<crate::statecodec::Head> {
    use crate::statecodec::Head;
    match crate::statecodec::head(bytes)? {
        Head::Named(t) => Some(Head::Named(t)),
        Head::Positional(v29::SCHEMA) => Some(Head::Positional(v29::SCHEMA)),
        Head::Positional(t) if (1..v29::SCHEMA).contains(&t) && old_shape(t, bytes) => Some(Head::Positional(t)),
        Head::Positional(_) => None,
    }
}

/// Whether `bytes` (old tag `tag` at the front) has what a positional world of that schema
/// held after its tag (REVIEW-SIM-FIX, REVIEW-SIM-FIX4; read at every schema bump in git).
/// Each tag is judged by its own layout: a schema-23 document read as an inline config
/// passes by chance (its `"width"` key reads as a positive f64), so judging 23 to 28 by both
/// would let damage behind a real document pass as old.
///
/// - **schemas 1 to 22** (`cd8c1300d` .. `783676799`, `postcard(Envelope { schema, world })`):
///   the world's first field was its config, whose first four were `width`, `height`, `depth`
///   (u32 varints) and `voxel_m` (a little-endian f64, positive and finite in any world that
///   ran);
/// - **schemas 23 to 28** (`f4f2c2fb9` .. `d912fd085`, `postcard(EnvelopeOut { schema, config,
///   world })`): the config as a length-prefixed CBOR document ([`crate::savedoc::to_doc`]),
///   a map that names `width`, `height` and `depth` as integers (`Config` always wrote them:
///   none is skipped or renamed in any of those schemas), and then, the world's config being
///   `#[serde(skip)]`, its first field `material: Vec<Material>`, whose length prefix is the
///   world's cell count (`World::empty` and the generator make one entry per cell, and
///   `validate_loaded` refuses any other count). Schema 29 has the same layout; it is read
///   whole by [`v29::read`], which tells damage itself.
fn old_shape(tag: u32, bytes: &[u8]) -> bool {
    fn varint(b: &mut &[u8], max_bytes: usize) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..max_bytes {
            let (&x, rest) = b.split_first()?;
            *b = rest;
            v |= u64::from(x & 0x7f) << (7 * i);
            if x < 0x80 {
                return Some(v);
            }
        }
        None
    }
    fn config_head(mut b: &[u8]) -> bool {
        (0..3).all(|_| varint(&mut b, 5).is_some_and(|v| v <= u64::from(u32::MAX)))
            && b.get(..8).and_then(|f| <[u8; 8]>::try_from(f).ok()).map(f64::from_le_bytes).is_some_and(|v| v.is_finite() && v > 0.0)
    }
    /// The cell count a config document names: a CBOR map with integer `width`, `height` and
    /// `depth` that fit a `u32`.
    fn doc_cells(doc: &[u8]) -> Option<u64> {
        use ciborium::Value;
        let Value::Map(m) = ciborium::from_reader::<Value, _>(doc).ok()? else { return None };
        let dim = |key: &str| {
            m.iter().find_map(|(k, v)| match (k, v) {
                (Value::Text(k), Value::Integer(i)) if k == key => u32::try_from(i128::from(*i)).ok().map(u64::from),
                _ => None,
            })
        };
        dim("width")?.checked_mul(dim("height")?)?.checked_mul(dim("depth")?)
    }
    fn doc_then_material(mut b: &[u8]) -> bool {
        let Some(n) = varint(&mut b, 10).and_then(|n| usize::try_from(n).ok()) else { return false };
        let (Some(doc), Some(mut after)) = (b.get(..n), b.get(n..)) else { return false };
        doc_cells(doc).is_some_and(|cells| varint(&mut after, 10) == Some(cells))
    }
    let Some(rest) = bytes.get(1..) else { return false };
    if tag <= 22 { config_head(rest) } else { doc_then_material(rest) }
}

/// The schema of a saved world (named or positional), if it has one.
pub fn schema_tag(bytes: &[u8]) -> Option<u32> {
    use crate::statecodec::Head;
    let bytes = crate::savefile::decompress(bytes).ok()?;
    head(&bytes).map(|(Head::Named(t) | Head::Positional(t))| t)
}

pub fn decode(bytes: &[u8]) -> anyhow::Result<World> {
    use crate::statecodec::Head;
    // A zstd frame that does not decode (cut short, corrupt) is a damaged file: no build wrote
    // a frame it cannot read.
    let decoded = crate::savefile::decompress(bytes)
        .context("a damaged voxel world file: its compression does not decode")?;
    let bytes = decoded.as_ref();
    let (doc, mut state, explicit) = match head(bytes)
        .context("not a voxel world snapshot (a damaged file, or not a world at all)")?
    {
        Head::Named(SCHEMA) => {
            let env: EnvelopeIn = rmp_serde::from_slice(bytes).with_context(|| {
                format!(
                    "the voxel world state does not read as schema {SCHEMA} (a damaged file, or a \
                     build that changed what the state holds without a default or a bump)"
                )
            })?;
            (env.config.into_vec(), env.world, env.explicit_retired)
        }
        Head::Positional(v29::SCHEMA) => {
            let (doc, state) = v29::read(bytes)?;
            (doc, state, Vec::new())
        }
        Head::Named(found) | Head::Positional(found) => {
            return Err(SchemaMismatch { found, expected: SCHEMA }.into());
        }
    };
    let (config, ignored) =
        crate::savedoc::from_doc_skipping(&doc, &Config::default(), crate::config::SKIPPED_FIELDS)
            .context("the voxel world snapshot's config")?;
    crate::savedoc::note_ignored("voxel world", &ignored);
    // A migrated water knob starts awake, like the equivalent live edit.
    let (mut current, mut moved) = crate::savedoc::take_snapshot_defaults(config.clone(), &Config::default(), crate::registry::world(), &explicit)
        .context("the voxel world snapshot's config")?;
    current.keep_timber_field_capacity_for_custom_wilting(&config, &mut moved);
    state.soil.retune_timber(&config, &current, &state.material).context("updating the voxel world's timber water capacity")?;
    crate::savedoc::note_moved("voxel world", &moved);
    anyhow::ensure!(state.terrain_log.valid(state.material.len(), state.terrain_version), "invalid terrain edit history");
    state.weather.wall_clock_s = state.wall_clock_s;
    let history = state.sleep.take();
    let mut world = World::from_state(current, state);
    world
        .validate_loaded()
        .context("invalid voxel world snapshot")?;
    // The water active sets are not serialized — they are a cache of the arrays — so a
    // decoded world builds them before anything can iterate them.
    world.rebuild_active_sets();
    if let Some(history) = history && moved.is_empty() {
        world.restore_sleep_history(history)?;
    }
    Ok(world)
}

#[cfg(test)]
mod tests {
    use crate::{Config, World};

    fn fixture() -> World {
        World::empty(Config {
            width: 4,
            height: 4,
            depth: 1,
            ..Config::default()
        })
    }

    /// A small world with something in every saved field, set by hand (no rule runs), on
    /// `config`'s 6 × 4 × 2 grid.
    pub(super) fn rich_with(config: Config) -> World {
        let mut w = World::empty(config);
        let c = w.config.clone();
        let mat = std::sync::Arc::make_mut(&mut w.material);
        for (x, z) in [(1, 0), (2, 0), (2, 1), (4, 1)] {
            mat[c.index(x, 1, z)] = crate::Material::Soil;
        }
        mat[c.index(1, 2, 0)] = crate::Material::Soil;
        mat[c.index(3, 1, 0)] = crate::Material::Rock;
        mat[c.index(5, 1, 1)] = crate::Material::StoneWall;
        w.soil = crate::soil::Soil::build(&c, &w.material);
        assert!(w.add_pore_at(c.index(1, 2, 0), 1e-4) > 0.0, "the fixture's soil takes water");
        assert!(w.add_pore_at(c.index(4, 1, 1), 3e-5) > 0.0, "the fixture's soil takes water");
        w.free.set(c.index(0, 1, 0), 0.25);
        w.free.set(c.index(3, 2, 1), 0.5 + 1.0 / 3.0);
        w.free.set(c.index(5, 3, 0), 1.0);
        let plane = (c.width * c.depth) as usize;
        w.pipe_flow.x = (0..plane).map(|i| i as f64 * 0.125 - 0.5).collect();
        w.pipe_flow.z = (0..plane).map(|i| -(i as f64) / 7.0).collect();
        w.pipe_flow.speed = 0.75;
        w.aquifer_m3 = 12.5;
        w.cloud_m3 = 0.375;
        w.reservoir_m3 = 2.25;
        w.outlet_open = true;
        w.tick = 123_457;
        w.terrain_version = 9;
        w.outlet_cell = Some((0, 1, 0));
        w.spring_cell = Some((3, 2, 1));
        w.lake_drain = vec![(0, 1, 1), (5, 2, 0)];
        w.lake_datum_y = Some(2);
        w.ledger.rain_in = 1.5;
        w.ledger.outlet_out = 0.25;
        w.ledger.rain_events = 4;
        w.ledger.core_pumped = 0.125;
        let wx = &mut w.weather;
        wx.temp_c = 17.25;
        wx.front = Some(crate::weather::Front { start_tick: 100, depth_c: -2.5 });
        wx.mode = crate::weather::RainMode::Drizzle;
        wx.gap_until = 130_000;
        wx.last_end = Some(99_000);
        wx.fog = 0.125;
        wx.last_strike = Some(crate::weather::Strike { tick: 98_000, x: 2, z: 1, seed: 77 });
        wx.cloud_mode = crate::weather::RainMode::Shower;
        wx.counts.showers = 3;
        wx.counts.rain_by_quarter_m3 = [0.5, 0.0, 0.25, 1.0];
        w.rebuild_active_sets();
        w
    }

    pub(super) fn rich_config() -> Config {
        Config { width: 6, height: 4, depth: 2, ..Config::default() }
    }

    #[test]
    fn a_zero_width_config_is_refused() {
        let mut world = fixture();
        world.config.width = 0;
        let err = World::load(&world.save()).expect_err("a zero-width world is not a world");
        assert!(format!("{err:#}").contains("world.width"), "{err:#}");
    }

    /// The envelope with a hand-made config document in it.
    fn with_doc(world: &World, doc: Vec<u8>) -> Vec<u8> {
        crate::statecodec::encode(&super::EnvelopeOut {
            schema: super::SCHEMA,
            config: doc,
            explicit_retired: Vec::new(),
            world: super::StateOut::of(world),
        })
    }

    /// A named save with its `world` map edited by `f`, as a build with another set of state
    /// fields would have written it. (The envelope goes through a generic value and back:
    /// MessagePack read as `ciborium::Value` keeps maps, names, numbers and binary entries.)
    fn edited_state(bytes: &[u8], f: impl FnOnce(&mut Vec<(ciborium::Value, ciborium::Value)>)) -> Vec<u8> {
        use ciborium::Value;
        let mut env: Value = rmp_serde::from_slice(bytes).unwrap();
        let Value::Map(top) = &mut env else { panic!("the envelope is a map") };
        let (_, Value::Map(state)) =
            top.iter_mut().find(|(k, _)| k.as_text() == Some("world")).expect("a world entry")
        else {
            panic!("the state is a map")
        };
        f(state);
        crate::statecodec::encode(&env)
    }

    fn drop_key(m: &mut Vec<(ciborium::Value, ciborium::Value)>, key: &str) {
        let before = m.len();
        m.retain(|(k, _)| k.as_text() != Some(key));
        assert_eq!(m.len() + 1, before, "the save had `{key}`");
    }

    /// The tolerance rule itself: a save made before a defaulted field existed (here, before
    /// `lake_drain` and `lake_datum_y`, which have defaults) loads with the defaults and
    /// everything else as saved.
    #[test]
    fn a_save_without_a_defaulted_state_field_loads_at_its_default() {
        let world = rich_with(rich_config());
        assert!(!world.lake_drain.is_empty() && world.lake_datum_y.is_some(), "the fixture has both");
        let older = edited_state(&world.save(), |m| {
            drop_key(m, "lake_drain");
            drop_key(m, "lake_datum_y");
        });
        let back = World::load(&older).expect("a save without the defaulted fields loads");
        assert_eq!((back.lake_drain.clone(), back.lake_datum_y), (Vec::new(), None));
        let mut expected = world;
        expected.lake_drain.clear();
        expected.lake_datum_y = None;
        assert_eq!(back, expected);
    }

    /// A field without a default is never invented: a save lacking the tick is damaged.
    #[test]
    fn a_save_without_a_required_state_field_is_refused_as_damaged() {
        let world = rich_with(rich_config());
        let bad = edited_state(&world.save(), |m| drop_key(m, "tick"));
        let err = World::load(&bad).expect_err("no tick");
        assert!(err.downcast_ref::<super::SchemaMismatch>().is_none(), "damage, not a version: {err:#}");
        assert!(format!("{err:#}").contains("does not read as schema"), "{err:#}");
    }

    /// A field this build does not know (a newer build's, or one removed since) is ignored, as
    /// the plant, animal and colony layers ignore theirs; in the state and inside a struct it
    /// holds by name (the weather).
    #[test]
    fn an_unknown_state_field_is_ignored() {
        let world = rich_with(rich_config());
        let newer = edited_state(&world.save(), |m| {
            m.push(("a_field_from_another_build".into(), ciborium::Value::Bytes(vec![1, 2, 3])));
            let (_, ciborium::Value::Map(wx)) =
                m.iter_mut().find(|(k, _)| k.as_text() == Some("weather")).unwrap()
            else {
                panic!("the weather is a map")
            };
            wx.push(("hail_m".into(), 0.5.into()));
        });
        assert_eq!(World::load(&newer).expect("unknown fields are ignored"), world);
    }

    /// Every saved field of a populated world comes back, and the state is written by name.
    #[test]
    fn a_named_round_trip_keeps_every_state_field() {
        let world = rich_with(rich_config());
        let bytes = world.save();
        assert_eq!(crate::statecodec::head(&bytes), Some(crate::statecodec::Head::Named(super::SCHEMA)));
        assert_eq!(super::schema_tag(&bytes), Some(super::SCHEMA));
        assert_eq!(World::load(&bytes).unwrap(), world);
        assert_eq!(World::load(&crate::savefile::compress(&bytes)).unwrap(), world);
    }

    /// **Today's live worlds**: a save the schema-29 writer made (before WORLD-SAVE, kept as
    /// `testdata/world-schema29.voxel`, of [`rich_with`]'s world) loads through the converter
    /// as the same world. If this fails after a change to a type the schema-29 state holds by
    /// its positional derive (`Weather`, `Ledger`, `Soil`, `Slot`, `Material`, ...), freeze that
    /// type's schema-29 layout in `v29`; never regenerate the file.
    #[test]
    fn a_schema_29_save_made_before_world_save_loads_as_the_same_world() {
        let bytes: &[u8] = include_bytes!("testdata/world-schema29.voxel");
        assert_eq!(super::schema_tag(bytes), Some(29));
        let back = World::load(bytes).expect("a schema-29 save loads");
        assert_eq!(back, rich_with(back.config.clone()));
        // And it saves on as the current schema, to the same world.
        let again = back.save();
        assert_eq!(super::schema_tag(&again), Some(super::SCHEMA));
        assert_eq!(World::load(&again).unwrap(), back);
    }

    /// The converter reads what the schema-29 layout holds for any world, not only the
    /// fixture's: a populated world and a fresh one through the test writer.
    #[test]
    fn a_positional_schema_29_save_converts_to_the_same_world() {
        for world in [rich_with(rich_config()), fixture()] {
            let old = super::v29::encode_for_tests(&world);
            assert_eq!(crate::statecodec::head(&old), Some(crate::statecodec::Head::Positional(29)));
            assert_eq!(World::load(&old).expect("schema 29 converts"), world);
        }
        assert!(super::reads(29) && super::reads(super::SCHEMA) && !super::reads(28));
    }

    /// A positional save of a schema no converter reads (1 to 28) is another version, as it
    /// always was. (A tag of more than one byte, such as 1030, was never written: every
    /// positional schema was below 128, so such bytes are damage; see `head`.)
    #[test]
    fn an_older_positional_save_refuses_as_another_version() {
        let world = fixture();
        let v29 = super::v29::encode_for_tests(&world);
        for tag in [28u32, 5, 1] {
            let mut old = postcard::to_stdvec(&tag).unwrap();
            old.extend_from_slice(&v29[1..]);
            let err = World::load(&old).expect_err("no converter");
            let m = err.downcast_ref::<super::SchemaMismatch>().expect("another version");
            assert_eq!((m.found, m.expected), (tag, super::SCHEMA));
        }
    }

    /// Bytes no build wrote as a positional world are damage, not another version: a leading
    /// byte of 0 or of 30..=127 (no positional schema outside 1..=29), and a tag of more than
    /// one byte (every positional schema was below 128).
    #[test]
    fn a_positional_tag_no_build_wrote_is_damage() {
        let v29 = super::v29::encode_for_tests(&fixture());
        for tag in [0u32, 30, 31, 127, 128, 1030] {
            let mut bytes = postcard::to_stdvec(&tag).unwrap();
            bytes.extend_from_slice(&v29[1..]);
            let err = crate::World::load(&bytes).expect_err("not a world");
            assert!(err.downcast_ref::<super::SchemaMismatch>().is_none(), "tag {tag}: {err:#}");
            assert!(format!("{err:#}").contains("damaged"), "tag {tag}: {err:#}");
        }
    }

    /// A pipe array of a length `PipeFlow::ensure` never makes is damage; none at all (pipes
    /// never run) loads.
    #[test]
    fn pipe_discharges_of_a_length_no_world_has_are_damage() {
        let mut w = rich_with(rich_config());
        let plane = w.config.water_grid().plane();
        w.pipe_flow = crate::water::PipeFlow::Cpu(crate::water::PipeValues { x: vec![0.5; plane], z: vec![0.0; plane - 1], speed: 0.0 });
        let err = crate::World::load(&w.save()).expect_err("one column short");
        assert!(format!("{err:#}").contains("invalid"), "{err:#}");
        w.pipe_flow = crate::water::PipeFlow::default();
        crate::World::load(&w.save()).expect("pipes never run");
    }

    /// The bulk arrays are binary entries, not a value per cell: the named save of a world is
    /// no bigger than its positional one by more than the field names (a few hundred bytes).
    #[test]
    fn the_named_save_keeps_the_bulk_arrays_compact() {
        let world = World::empty(Config { width: 64, height: 16, depth: 8, ..Config::default() });
        let named = world.save().len();
        let positional = super::v29::encode_for_tests(&world).len();
        assert!(named < positional + 2048, "named {named} bytes, positional {positional}");
    }

    /// The config document as a CBOR map, edited by `f`.
    fn edited_doc(config: &Config, f: impl FnOnce(&mut Vec<(ciborium::Value, ciborium::Value)>)) -> Vec<u8> {
        let mut v = ciborium::Value::serialized(config).unwrap();
        let ciborium::Value::Map(m) = &mut v else { panic!("a config is a map") };
        f(m);
        let mut doc = Vec::new();
        ciborium::into_writer(&v, &mut doc).unwrap();
        doc
    }

    #[test]
    fn a_round_trip_keeps_every_config_value() {
        let mut world = fixture();
        world.config.seed = u64::MAX - 7;
        world.config.rain_m_per_s = 0.1 + 0.2;
        let back = World::load(&world.save()).expect("its own format");
        assert_eq!(back.config, world.config);
        assert_eq!(back, world);
    }

    /// A save written before a knob existed: the knob takes its default. Every knob of the
    /// shipped world config, one at a time (`savedoc::knobs_a_save_cannot_lack`), and one
    /// through the whole envelope.
    #[test]
    fn a_save_without_a_knob_takes_its_default() {
        let shipped = crate::Preset::find("default").unwrap().config();
        assert_eq!(crate::savedoc::knobs_a_save_cannot_lack(&shipped), Vec::<String>::new());
        assert_eq!(crate::savedoc::knobs_a_save_cannot_lack(&Config::default()), Vec::<String>::new());

        let world = fixture();
        let mut dropped = String::new();
        let doc = edited_doc(&world.config, |m| {
            let (k, _) = m.pop().unwrap();
            dropped = k.as_text().unwrap().to_string();
        });
        let back = World::load(&with_doc(&world, doc)).expect("a save without a knob loads");
        assert_eq!(back.config, world.config, "`{dropped}` took its default");
    }

    #[test]
    fn a_save_with_an_unknown_knob_loads() {
        let world = fixture();
        let doc = edited_doc(&world.config, |m| {
            m.push(("a_knob_from_another_build".into(), 3.5.into()));
        });
        let back = World::load(&with_doc(&world, doc)).expect("an unknown knob is dropped");
        assert_eq!(back.config, world.config);
    }

    /// Another state schema is another version, by type and in words; a state that does not
    /// read under this schema's tag is named as that, never as a bare decode error.
    #[test]
    fn a_state_layout_mismatch_refuses_as_another_version() {
        let world = fixture();
        let bytes = world.save();
        let other = crate::statecodec::retag(&bytes, super::SCHEMA + 1).expect("a named envelope");
        let err = World::load(&other).expect_err("another schema");
        assert!(err.downcast_ref::<super::SchemaMismatch>().is_some(), "{err:#}");
        assert!(format!("{err:#}").contains("another version"), "{err:#}");

        let mut short = bytes.clone();
        short.truncate(bytes.len() / 2);
        let err = format!("{:#}", World::load(&short).expect_err("half a state"));
        assert!(err.contains("does not read as schema"), "{err}");
    }

    #[test]
    fn a_truncated_array_is_refused() {
        let mut world = fixture();
        world.free.replace(world.free[..3].to_vec());
        let err = World::load(&world.save()).expect_err("a short store is not a world");
        assert!(format!("{err:#}").contains("free has 3 entries"), "{err:#}");
    }

    /// `0..=1` is not enough: the fraction has to be one the cell's own material can
    /// hold, or the view reports water the store accounting does not count.
    #[test]
    fn free_water_in_a_solid_is_refused() {
        let mut world = fixture();
        // `y = 0` is the bedrock foundation `World::empty` lays down.
        let i = world.config.index(1, 0, 0);
        world.free.set(i, 1.0);
        let err = World::load(&world.save()).expect_err("bedrock holds no free water");
        assert!(
            format!("{err:#}").contains("holds no free water"),
            "{err:#}"
        );
    }

    /// Pore water lives in the soil buckets, which are built for one terrain: a save whose
    /// buckets do not match its terrain (here, a cell made soil behind the buckets' back) is
    /// refused rather than read as wet or dry ground it does not describe.
    #[test]
    fn soil_buckets_that_do_not_match_the_terrain_are_refused() {
        let mut world = fixture();
        let i = world.config.index(1, 2, 0);
        assert!(
            !world.material[i].is_solid(),
            "the fixture's (1, 2, 0) must be air"
        );
        std::sync::Arc::make_mut(&mut world.material)[i] = crate::Material::Soil;
        let err = World::load(&world.save()).expect_err("the buckets miss the new soil");
        assert!(format!("{err:#}").contains("do not match"), "{err:#}");
    }
}

#[cfg(test)]
#[path = "world_save_indep_tests.rs"]
mod world_save_indep_tests;
#[cfg(test)]
#[path = "review_sim_fix_tests.rs"]
mod review_sim_fix_tests;
