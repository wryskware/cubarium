//! Save/load the way [`cubarium_voxel::snapshot`] does it: the plant layer's **state** behind a
//! schema tag, its **config** beside it as a named-field document ([`cubarium_voxel::savedoc`]).
//!
//! **SAVE-FORMAT (schema 46, 2026-10-22)**: the state is written by field name
//! ([`cubarium_voxel::statecodec`]: MessagePack, structs as maps, enum variants by name, the
//! per-species and per-cause arrays as maps by name). A field added loads older saves at its
//! `#[serde(default)]`, a field removed is ignored, a field renamed reads through
//! `#[serde(alias)]`, a new variant or species breaks nothing. **Bump [`SCHEMA`] only when what
//! a saved field means changes** (or a change those rules cannot read: a field retyped, or a
//! change to a [`cubarium_voxel::statecodec::compact`] field's element, which stays positional).
//! Before 0.1 a bump that does not convert says so in its commit (`no conversion: flora schema
//! N refuses N-1 saves`); from 0.1 a converter is required. Saves from before this codec
//! (positional postcard, schemas up to 45) are refused by name, not migrated. A config knob
//! added or dropped since the save is not a new version.

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::{Flora, FloraConfig};
use cubarium_voxel::World;

/// The plant layer's state format.
///
/// **What needs a bump** (SAVE-FORMAT, Wrysk 2026-10-22; module note): a change to what a
/// saved field *means*, or one the named codec cannot read (a field retyped, a field added
/// without a default, a compact field's element changed). **What does not:** a field added with
/// `#[serde(default)]`, removed, or renamed with `#[serde(alias)]`; a new variant or species; any
/// config knob. Before 0.1 a bump without a converter is flagged "no conversion" in its commit;
/// from 0.1 a converter is required.
///
/// Up to 45 the state was positional postcard and every layout change was a bump. Before 39
/// the config sat inside the positional state and every knob was a bump:
// 13: F1 (tests-first stubs) — `Stand::nectar`, `SpeciesConfig::{nectar_per_s, nectar_cap}`.
// 14: F1 — bloomcrown's nectar is made and taken; `SpeciesConfig::nectar_mineral_fraction`.
// 15: F3 (tests-first stubs) — `Stand::fruit`, `SpeciesConfig::{fruit_per_s, fruit_cap,
// fruit_drop_s, fruit_mineral_fraction}`.
// 16: F3 — lanternberry fruit is made, falls and is taken; `Stand::fruit_age_s`.
// 17: merge with main's glowcap dark habitat (main's schema 11).
// 18: glassfilm drying — `FloraConfig::{film_wet_min_depth_m, film_gone_fraction}`.
// 19: roster mechanics — `Ground::vine_seeds` (the latticevine seed bank),
//     `VineConfig::seed_max_age_s`.
// 20: night survival 1b — `SpeciesConfig::{night_bloom_scale, night_floor, night_min_s}`,
//     `FloraLedger::night_spend`; a stand spends its reserve at night.
// 21: the minimal gut's repair 3 — `Vine::mineral`, `VineConfig::mineral_fraction`.
// 22: sparse, staggered flowering — `VineConfig::{spur_share, nectar_per_face_s,
//     fruit_per_face_s}` replace `{spur_window_s, spur_jitter_s, nectar, fruit}`, a bare
//     spur's timer is its random rest, `Cover`'s shower tick goes; `Stand::fruit_rest_s`,
//     `SpeciesConfig::fruit_rest_s`; founders rank walls by lit open area.
// 23: plant succession — `SpeciesConfig::overtop_covers`, `FloraLedger::{overtop_pairs,
//     foliage_built, shed_organic, overtopped_organic, foliage_taken, litter_taken}`.
// 24: springturf spread — `SpeciesConfig::{runners_overtop, wald_mean_m, wald_shape_m,
//     burr_pickup, burr_retention_mean_m, burr_retention_shape, cure_*, cured_srgb}`,
//     `Dispersal::Wald`, `FloraConfig::burr_cap`, `Stand::{cured, dry_s}`,
//     `Flora::{burrs, burr_marks}`, the ledger's runner, death-cause, burr and cure lines.
// 25: the plant clock — `FloraConfig::step_every`, `Flora::since_step`.
// 26: a seedling's reflush answers to its seed's leaf — `SpeciesConfig::seedling_below`.
// 27: a face holds one plant and one fungus (`FaceLayer`) — `Flora::stands` sorted by
//     `(site, place)`, `Ground::sprouting_fungus`.
// 28: the detritus web — `FloraConfig::film_graze_refuge`.
// 29: turf-establish — the canopy gate and runner support: `Stand::support`,
//     `SpeciesConfig::{establish_light_margin, runner_support_s, runner_support_share}`, the
//     ledger's canopy and support lines.
// 30: the capgnawer package — `SpeciesConfig::propagule_cap_share` (spores from caps).
// 31: CONTEST — `Stand::place` (a face's two plants, `FaceLayer::Under`) and the
//     ledger's `recruits`, `escapes`, `under_deaths`.
// 32: DORMANCY — `SpeciesConfig::cure_cover` (curing on the budget); a cured stand's
//     death on its stores is `DeathCause::Drought`.
// 33: SNAIL-FIX — glassfilm on wet ground: `FloraConfig::{film_land_moisture_min,
//     film_land_growth_per_s, film_land_capacity_per_m2}`.
// 34: SNAIL-LAND — the shore band and the wet capacity: `FloraConfig::{film_shore_band_m,
//     film_shore_moisture_min, film_land_capacity_wet_per_m2}`.
// 35: GLOWCAP — demand-bound substrate, required carbon substrate, mycelium grazing,
//     and pool-specific intake/decomposition diagnostics.
// 36: GLOWCAP-2 — the sun on a saprotroph: `SpeciesConfig::{sun_shade_max,
//     sun_cap_loss_per_s, sun_mycelium_loss_per_s}`, `FloraLedger::sun_dried` and
//     `DeathCause::Desiccated`.
// 37: SUN-SHELTER — `SpeciesConfig::sun_dark_shelter`: its dark habitat shelters it from the sun.
// 38: FOLIAGE STATES — `SpeciesConfig::{foliage_state_below, foliage_state_hysteresis}`
//     (presentation knobs carried with the species).
// 39: SAVE-EXTENSIBLE — the config moved out of the positional state into a named-field
//     document beside it.
// 40: FLOWER-FRUIT — `Stand::crop` (the crop's flowering, visits and set), `CoveredFace::visits`,
//     `FloraLedger::{flower_visits, crops_set, fruit_set, fruit_overhead}`; a crop eaten out
//     rests like a fallen one.
// 41: DECAY-GLOWCAP — Ground::fragmented_s; mycelium drying withdraws against its
//     full footprint (wood_max) and exposed tissue does not regrow in daylight.
// 42: NUTS — `FloraLedger::fruit_fell` (uneaten fruit fallen, per species; a state layout
//     change). The vaulttree's nut crop and `SpeciesConfig::{fruit_handling,
//     fruit_seeds_in_gut, fruit_sight_m}` are named config, not bumps.
// 43: GROUNDCOVER-1 — `Flora::field` (the ground-cover field, empty unless
//     `FloraConfig::groundcover_field`), `FloraLedger::{cover_founded, cover_lost,
//     cover_extinct}`.
// 44: GROUNDCOVER-2 — `CoverStock::parcel`, `GroundCover::seeds` (the field species'
//     seed density), `FloraLedger::{cover_removed, cover_runner, cover_seeded,
//     field_seed_decayed}`: a state layout change. No new knobs.
// 45: FLORA-TAKE — FloraLedger::colony_*_{in,out}, separate colony boundary
//     flows (positional state layout). Felling and spoil-seed knobs are named config.
// 46: SAVE-FORMAT — the state written by field name ([`cubarium_voxel::statecodec`]); the
//     per-cell records (`Flora::{ground, sky}`, `GroundCover::{cells, seeds}`) stay compact
//     (positional bytes inside the named envelope: a change to their element types is a bump).
//     The positional saves (45 and before) are refused by name: no conversion.
// 47: REMAINS — `Ground::carcass` removed (a dead body is its remains record on the animal
//     layer): the compact ground record changed. Schema 46 worlds are refused: no conversion.
// 48: ECO-C1 — 1 organic unit = 1 kg dry across every plant species, ground-cover per-m²
//     scaling (Scale::Area on ground-cover per-face stocks), and explicit `productivity_scale`.
//     Schema-47 and earlier worlds carry incompatible pre-kg organic units and are refused
//     cleanly: no dual-version loader code (Wrysk, 2026-12-02).
// 49: PLANT-CLOCK (merged from main, where it was 48) — stand and vine steps require their
//     own timestamps (`Stand::last_step_tick`, `Vine::last_step_tick`). Schema 48 and earlier
//     worlds are refused: no conversion.
// 50: MYC-SWITCH — the glowcap is a mycelium on the ground (`Ground::{myc, net}`, the
//     networks): its stands are no longer founded, germinate or cast spores, so a saved
//     glowcap stand or spore bank means something no step reads. Schema 49 worlds are refused:
//     no conversion (a one-off converter outside the game, `glowcap_convert`, made one copy).
//     MYC-CLEAN, no bump: the glowcap row's stand-only knobs, `Ground::sprouting_fungus` and
//     the ledger's `substrate_uptake`, `substrate_by_pool` and `sun_dried` are gone; a schema
//     50 save holding them loads with them dropped by name.
pub const SCHEMA: u32 = 50;

#[derive(Serialize)]
struct EnvelopeOut<'a> {
    /// First, so [`cubarium_voxel::statecodec::head`] reads it without the rest.
    schema: u32,
    #[serde(with = "cubarium_voxel::statecodec::bytes")]
    config: Vec<u8>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    explicit_retired: Vec<String>,
    flora: &'a Flora,
    /// MYC-FIELD: every face's mycelium, beside the compact ground (whose layout it leaves
    /// unchanged); absent while no face holds any.
    #[serde(with = "cubarium_voxel::statecodec::compact", skip_serializing_if = "Vec::is_empty")]
    mycelium_faces: Vec<crate::mycelium::MycFace>,
}

#[derive(Deserialize)]
struct EnvelopeIn {
    #[serde(rename = "schema")]
    _schema: u32,
    #[serde(with = "cubarium_voxel::statecodec::bytes")]
    config: Vec<u8>,
    #[serde(default)]
    explicit_retired: Vec<String>,
    flora: Flora,
    #[serde(default, with = "cubarium_voxel::statecodec::compact")]
    mycelium_faces: Vec<crate::mycelium::MycFace>,
}

pub fn encode(flora: &Flora) -> Vec<u8> {
    cubarium_voxel::statecodec::encode(&EnvelopeOut {
        schema: SCHEMA,
        explicit_retired: cubarium_voxel::savedoc::explicit_retired(&flora.config, &FloraConfig::default().rescaled_to(flora.config.voxel_m), crate::registry::registry()),
        config: cubarium_voxel::savedoc::to_doc(&flora.config),
        flora,
        mycelium_faces: crate::mycelium::faces_for_save(&flora.ground),
    })
}

/// A named snapshot from before writers identified intentionally retired settings.
#[cfg(test)]
pub(crate) fn encode_before_explicit_settings(flora: &Flora) -> Vec<u8> {
    cubarium_voxel::statecodec::encode(&EnvelopeOut {
        schema: SCHEMA,
        config: cubarium_voxel::savedoc::to_doc(&flora.config),
        explicit_retired: Vec::new(),
        flora,
        mycelium_faces: crate::mycelium::faces_for_save(&flora.ground),
    })
}

/// Read a plant layer back. A payload tagged with another state schema is refused with the
/// tag it carries: start a fresh world. Without a world the reach index is absent;
/// loaders with a world should use [`decode_in_world`].
pub fn decode(bytes: &[u8]) -> anyhow::Result<Flora> {
    decode_with_world(bytes, None)
}

/// Read a plant layer beside its world, rebuilding the derived crown reach index
/// before any reader or simulation tick can query it.
pub fn decode_in_world(bytes: &[u8], world: &World) -> anyhow::Result<Flora> {
    decode_with_world(bytes, Some(world))
}

/// **The decode before LOAD-EQUAL**: [`decode`] with the cover's working indexes left for the
/// plants' first step, so its face lookups take the unindexed path (FIRST-TICK's face map,
/// every flower face its own bloom). No load reads a layer so any more; for the tests of
/// that path.
#[doc(hidden)]
pub fn decode_unindexed(bytes: &[u8]) -> anyhow::Result<Flora> {
    decode_with(bytes, None, &FloraConfig::default(), crate::registry::registry(), false)
}

fn decode_with_world(bytes: &[u8], world: Option<&World>) -> anyhow::Result<Flora> {
    decode_over(bytes, world, &FloraConfig::default(), crate::registry::registry())
}

/// [`decode_with_world`] over `defaults` (the code defaults at their own cell size) and the
/// retired defaults of `registry`'s rows: a test's way to load a save under a default that
/// has moved.
pub(crate) fn decode_over(
    bytes: &[u8],
    world: Option<&World>,
    defaults: &FloraConfig,
    registry: &cubarium_voxel::registry::Registry,
) -> anyhow::Result<Flora> {
    decode_with(bytes, world, defaults, registry, true)
}

fn decode_with(
    bytes: &[u8],
    world: Option<&World>,
    defaults: &FloraConfig,
    registry: &cubarium_voxel::registry::Registry,
    index: bool,
) -> anyhow::Result<Flora> {
    use cubarium_voxel::statecodec::{Head, head};
    let mut moved_to = None;
    let mycelium_faces: Vec<crate::mycelium::MycFace>;
    let decoded = cubarium_voxel::savefile::decompress(bytes)?;
    let bytes = decoded.as_ref();
    let mut flora = match head(bytes) {
        Some(Head::Named(SCHEMA)) => {
            let env: EnvelopeIn = cubarium_voxel::statecodec::decode(bytes).with_context(|| {
                format!(
                    "the flora state does not read as schema {SCHEMA} (a damaged file, or a build \
                     that changed what the state holds without a default or a bump)"
                )
            })?;
            // The saved config is the one the layer ran, at the world's cell size; a knob
            // the save lacks takes the default at that same cell size.
            let voxel_m = cubarium_voxel::savedoc::field_f64(&env.config, "voxel_m")
                .unwrap_or(defaults.voxel_m);
            let base = defaults.clone().rescaled_to(voxel_m);
            let (config, ignored) = cubarium_voxel::savedoc::from_doc(&env.config, &base)
                .context("the flora snapshot's config")?;
            cubarium_voxel::savedoc::note_ignored("flora", &ignored);
            // SAVE-DEFAULTS: a knob at a retired default takes its current one, applied below
            // as a live change once the layer stands under the config it was saved with.
            let (current, moved) = cubarium_voxel::savedoc::take_snapshot_defaults(config.clone(), &base, registry, &env.explicit_retired)
                .context("the flora snapshot's config")?;
            cubarium_voxel::savedoc::note_moved("flora", &moved);
            if !moved.is_empty() {
                moved_to = Some(current);
            }
            let mut flora = env.flora;
            flora.config = config;
            mycelium_faces = env.mycelium_faces;
            flora
        }
        Some(Head::Named(found)) => bail!(
            "this flora snapshot is schema {found} and this build reads schema {SCHEMA}: made by \
             another version of Cubarium whose plant state means something else; start a fresh world"
        ),
        Some(Head::Positional(tag)) => bail!("{}", cubarium_voxel::statecodec::positional_refusal("flora", tag)),
        None => bail!("not a flora snapshot"),
    };
    flora.config().validate().map_err(|e| {
        anyhow::anyhow!("the saved flora config is not one a plant can live under: {e}")
    })?;
    // The crowns are derived and not saved.
    flora.refresh_crowns(world);
    // MYC-FIELD: the faces' mycelium back on the ground, and the networks' sums rebuilt.
    crate::mycelium::restore(&mut flora, mycelium_faces, world);
    // A moved knob goes in the way a live change does (`Flora::replace_config`): the stands
    // re-binned and the crowns refreshed. The clock applies the request when it advances.
    if let Some(current) = moved_to {
        flora.replace_config(current).map_err(|e| {
            anyhow::anyhow!("the saved flora config at its new defaults is not one a plant can live under: {e}")
        })?;
    }
    // LOAD-EQUAL: the cover's indexes and blooms too, so the first reader sees the blooms a
    // layer never saved shows (not every flower face its own bloom until the plants step).
    if index {
        flora.index_cover_after_load();
    }
    Ok(flora)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_doc(flora: &Flora, doc: Vec<u8>) -> Vec<u8> {
        cubarium_voxel::statecodec::encode(&EnvelopeOut { schema: SCHEMA, explicit_retired: Vec::new(), config: doc, flora, mycelium_faces: Vec::new() })
    }

    fn edited_doc(config: &FloraConfig, f: impl FnOnce(&mut Vec<(ciborium::Value, ciborium::Value)>)) -> Vec<u8> {
        let mut v = ciborium::Value::serialized(config).unwrap();
        let ciborium::Value::Map(m) = &mut v else { panic!("a config is a map") };
        f(m);
        let mut doc = Vec::new();
        ciborium::into_writer(&v, &mut doc).unwrap();
        doc
    }

    #[test]
    fn a_round_trip_keeps_the_layers_and_a_foreign_tag_is_refused() {
        let flora = Flora::new(FloraConfig::default());
        let bytes = encode(&flora);
        let back = decode(&bytes).expect("its own format");
        assert_eq!(back.view().stands.len(), flora.view().stands.len());

        let wrong = cubarium_voxel::statecodec::retag(&bytes, SCHEMA + 1).expect("a named envelope");
        let err = format!("{:#}", decode(&wrong).expect_err("a foreign schema must be refused"));
        assert!(err.contains("another version"), "{err}");

        let err = format!("{:#}", decode(&bytes[..bytes.len() / 2]).expect_err("half a state"));
        assert!(err.contains("does not read as schema"), "{err}");
    }

    /// Every value of a config at a fine cell size comes back, rescaled fields included.
    #[test]
    fn a_round_trip_keeps_every_config_value() {
        let config = FloraConfig::default().rescaled_to(0.125);
        let flora = Flora::new(config.clone());
        assert_eq!(decode(&encode(&flora)).unwrap().config(), &config);
    }

    /// A save written before a knob existed: the knob takes its default **at the save's
    /// cell size**. Every knob of the default config, one at a time, and one through the
    /// whole envelope.
    #[test]
    fn a_save_without_a_knob_takes_its_default() {
        assert_eq!(
            cubarium_voxel::savedoc::knobs_a_save_cannot_lack(&FloraConfig::default()),
            Vec::<String>::new()
        );
        let config = FloraConfig::default().rescaled_to(0.125);
        let flora = Flora::new(config.clone());
        let doc = edited_doc(&config, |m| {
            // A table of a species: drop one of its knobs.
            let (_, species) = m
                .iter_mut()
                .find(|(_, v)| matches!(v, ciborium::Value::Map(_)))
                .expect("a species table");
            let ciborium::Value::Map(knobs) = species else { unreachable!() };
            knobs.pop();
        });
        let back = decode(&with_doc(&flora, doc)).expect("a save without a knob loads");
        assert_eq!(back.config(), &config);
    }

    #[test]
    fn a_save_with_an_unknown_knob_loads() {
        let flora = Flora::new(FloraConfig::default());
        let doc = edited_doc(flora.config(), |m| {
            m.push(("a_knob_from_another_build".into(), 1.into()));
        });
        let back = decode(&with_doc(&flora, doc)).expect("an unknown knob is dropped");
        assert_eq!(back.config(), flora.config());
    }
}
