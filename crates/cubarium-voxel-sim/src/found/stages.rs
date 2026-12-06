//! **The founding's stages** (map editor plan §2, `design/map-editor-plan-2026-10-24.md`):
//! dry terrain **T** ([`World::dry`], [`cubarium_voxel::map::load_map`]), water prepared once
//! **W** ([`prepare_water`]), life placed on it **P** ([`place_life`]). New world founding
//! is their composition ([`super::found`], [`super::found_terrain`]); a saved map founds
//! through [`found_map`].
//!
//! A generated world arrives at W already charged and hydrated, because its generator runs
//! [`World::charge_and_hydrate`] itself ([`World::new_reporting`] is [`World::dry`] then that):
//! W picks up after it, and hydrate never runs twice.

use std::path::Path;

use cubarium_voxel::World;
use cubarium_voxel_fauna::Founder;

use super::{FoundedTerrain, LayerConfig, TerrainFounding, TerrainPolicy, TerrainRejection};
use crate::habitat::{self, FoundingWatch, PreRoll};

/// Where a world enters the water stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// Dry terrain: W charges and hydrates it first.
    Dry,
    /// A generated world whose generator already charged and hydrated it.
    Hydrated,
}

/// What W is asked to do beyond the world's own config, which carries every water input a
/// map resolves (aquifer head, atmosphere, the recipe's inventory, raised lakes). Authored
/// water (map editor checkpoint 2) joins these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaterInputs {
    /// The coarse-water fidelity the pre-roll runs at after the settle
    /// ([`World::set_water_every`]); `1` is the live tick.
    pub water_every: u32,
    /// Keep the world half way through a stepped opening shower ([`WaterPrepared::mid_shower`]):
    /// a training landscape's second water. It steps the pre-roll whatever
    /// `[world.founding] water_preroll` says, since a poured shower has no middle.
    pub keep_mid_shower: bool,
}

impl Default for WaterInputs {
    fn default() -> Self {
        Self {
            water_every: 1,
            keep_mid_shower: false,
        }
    }
}

/// **Prepared water** (stage W's result): the pre-roll placement reads, and the revision of
/// the water it was read on ([`World::water_digest`]).
pub struct WaterPrepared {
    /// Every support face and the deepest water it stood under through the pre-roll.
    pub pre: PreRoll,
    /// The world's [`World::water_digest`] when W finished. [`place_life`] on a world whose
    /// water no longer matches it reads its pre-roll off the standing water instead
    /// ([`PreRoll::from_standing`]).
    pub revision: u64,
    /// The world half way through its opening shower, when [`WaterInputs::keep_mid_shower`]
    /// asked for it and the world rained.
    pub mid_shower: Option<World>,
}

/// Why W did not prepare a world's water.
#[derive(Clone, Debug, PartialEq)]
pub enum WaterRefusal {
    /// The world already holds water: W runs on dry terrain only (`hydrate` adds to the
    /// aquifer, so a second call would double the inventory).
    NotDry { held_m3: f64 },
    /// Charging or hydrating the terrain failed (a declaration its geometry refuses).
    Charge(String),
    /// The watcher stopped it.
    Cancelled,
}

impl std::fmt::Display for WaterRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotDry { held_m3 } => write!(
                f,
                "not dry terrain: the world already holds {held_m3:.3} m³ of water, and water is prepared once, on dry terrain"
            ),
            Self::Charge(why) => write!(f, "the terrain's water could not be charged: {why}"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for WaterRefusal {}

/// Checks a caller runs between W's steps; `None` goes on. The founding loop's structural,
/// feature and lake gates ([`super::LoopGates`]); `()` checks nothing.
pub(crate) trait WaterGates {
    /// On the charged and hydrated world, before anything is stepped.
    fn hydrated(&mut self, _world: &World) -> Option<TerrainRejection> {
        None
    }
    /// After the direct settle (`settled`), or before the stepped pre-roll (`!settled`).
    fn settled(&mut self, _world: &World, _settled: bool) -> Option<TerrainRejection> {
        None
    }
}

impl WaterGates for () {}

/// W's outcome under gates.
pub(crate) enum Prepared {
    Ready(WaterPrepared),
    /// A gate refused the terrain; the world is as far as W had taken it.
    Gated(TerrainRejection),
}

/// Whether W pours its opening shower (`water_preroll = "direct"`) rather than stepping it.
pub(crate) fn direct(world: &World, inputs: &WaterInputs) -> bool {
    world.config().founding.water_preroll == cubarium_voxel::WaterPreroll::Direct
        && !inputs.keep_mid_shower
}

/// Stage W with `gates` between its steps: charge and hydrate (from [`Start::Dry`]), gate,
/// the direct settle (`[world.founding] settle_ticks`), gate, then the opening pour — or,
/// for a stepped pre-roll, the stepped settle, shower, drain, lake rest and stream watch.
pub(crate) fn prepare_gated(
    world: &mut World,
    start: Start,
    inputs: &WaterInputs,
    gates: &mut dyn WaterGates,
    watcher: &dyn FoundingWatch,
) -> Result<Prepared, WaterRefusal> {
    if start == Start::Dry {
        let held_m3 = world.view().total_water_m3();
        if held_m3 != 0.0 {
            return Err(WaterRefusal::NotDry { held_m3 });
        }
        world
            .charge_and_hydrate()
            .map_err(|e| WaterRefusal::Charge(format!("{e:#}")))?;
    }
    if let Some(why) = gates.hydrated(world) {
        return Ok(Prepared::Gated(why));
    }
    let settle = if direct(world, inputs) {
        Some(habitat::settle_direct(world, watcher).ok_or(WaterRefusal::Cancelled)?)
    } else {
        None
    };
    if let Some(why) = gates.settled(world, settle.is_some()) {
        return Ok(Prepared::Gated(why));
    }
    world.set_water_every(inputs.water_every.max(1));
    let mut mid_shower = None;
    let pre = match settle {
        Some(settle) => habitat::pre_roll_poured(world, true, settle, watcher),
        None => habitat::pre_roll_simulated(
            world,
            true,
            inputs.keep_mid_shower.then_some(&mut mid_shower),
            watcher,
        ),
    }
    .ok_or(WaterRefusal::Cancelled)?;
    let revision = world.water_digest();
    Ok(Prepared::Ready(WaterPrepared {
        pre,
        revision,
        mid_shower,
    }))
}

/// **Stage W: prepare a dry world's water once** — charge the aquifer and the atmosphere
/// and `hydrate` the inventory ([`World::charge_and_hydrate`], which fills declared raised
/// lakes itself; nothing here fills them again), the direct settle
/// (`[world.founding] settle_ticks`), and the opening pour; or the stepped pre-roll under
/// `water_preroll = "simulate"` or [`WaterInputs::keep_mid_shower`]. A fresh world's outlet
/// opens for its opening shower as the founding's always has.
///
/// Refuses a world that is not dry ([`WaterRefusal::NotDry`]).
pub fn prepare_water(
    world: &mut World,
    inputs: &WaterInputs,
    watcher: &dyn FoundingWatch,
) -> Result<WaterPrepared, WaterRefusal> {
    match prepare_gated(world, Start::Dry, inputs, &mut (), watcher)? {
        Prepared::Ready(prepared) => Ok(prepared),
        Prepared::Gated(_) => unreachable!("no gate refuses"),
    }
}

/// **Who is placed** by [`place_life`] (map editor plan §4): the founding table, nobody,
/// or a map's authored entries ([`super::intent`]).
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Population {
    /// The founding table: founder counts scaled to the land, placed and judged as New
    /// world founds them.
    #[default]
    Automatic,
    /// No life: the world founds bare.
    None,
    /// Exactly these entries, through the real placement checks; no others are placed
    /// (filling around them is checkpoint 3).
    Authored(Box<super::intent::PopulationIntent>),
    /// Fixed authored entries plus the automatic table filled around them.
    Around(Box<super::intent::PopulationIntent>),
}

impl Population {
    /// The population a map's `population_intent` asks for: its `mode`, its entries for
    /// [`Population::Authored`]. A map without one founds by the table, as before intent
    /// existed. Refused by name when it does not parse or its `P#` does not match.
    pub fn of_map(meta: &cubarium_voxel::map::MapMeta) -> Result<Population, String> {
        let Some(value) = meta.population_intent.as_ref().filter(|v| !v.is_null()) else {
            return Ok(Population::Automatic);
        };
        let intent = super::intent::parse(value)?;
        if let Some(want) = &meta.population_digest {
            if !super::intent::matches_digest(value, &intent, want) {
                let got = super::intent::digest_value(value);
                return Err(format!("population_digest mismatch: the map says {want}, its intent digests to {got}"));
            }
        }
        Ok(match intent.mode {
            super::intent::Mode::None => Population::None,
            super::intent::Mode::Automatic if intent.has_entries() => Population::Around(Box::new(intent)),
            super::intent::Mode::Automatic => Population::Automatic,
            super::intent::Mode::Authored => Population::Authored(Box::new(intent)),
        })
    }
}

/// **Stage P: place life on prepared water.** Up to `tries` placements, each on a clone of
/// `world` with its own placement seed, judged by the acceptance check; no settle, no pour,
/// no rain. A world whose water moved since W ([`WaterPrepared::revision`]) is placed by the
/// water standing on it now ([`PreRoll::from_standing`]). The terrain seed is the world's.
pub fn place_life(
    world: &World,
    prepared: &WaterPrepared,
    population: &Population,
    layers: &LayerConfig,
    founder_counts: [usize; Founder::COUNT],
    tries: usize,
    watcher: &dyn FoundingWatch,
) -> TerrainFounding {
    place_life_judged(
        world,
        prepared,
        population,
        layers,
        founder_counts,
        tries,
        watcher,
        |s: &habitat::Seeded| s.acceptance.accepted,
    )
}

/// [`place_life`] with the verdict `accept` in place of the acceptance check.
///
/// The verdict judges the automatic population only. [`Population::None`] founds the world
/// bare. [`Population::Authored`] places its entries once on a clone of `world`
/// ([`super::intent::apply`]) and is always [`TerrainFounding::Founded`]: authored life is
/// the author's, and the checks flag its problems rather than refuse it (Wrysk's call 1).
/// Its refused entries are listed in [`FoundedTerrain::refused`], and the acceptance check
/// on what was placed is in [`habitat::Seeded::acceptance`].
#[allow(clippy::too_many_arguments)]
pub fn place_life_judged(
    world: &World,
    prepared: &WaterPrepared,
    population: &Population,
    layers: &LayerConfig,
    founder_counts: [usize; Founder::COUNT],
    tries: usize,
    watcher: &dyn FoundingWatch,
    accept: impl Fn(&habitat::Seeded) -> bool,
) -> TerrainFounding {
    let seed = world.config().seed;
    match population {
        Population::Automatic | Population::Around(_) => {}
        Population::None => {
            let (flora, fauna) = layers.layers();
            return TerrainFounding::Founded(Box::new(FoundedTerrain {
                world: world.clone(),
                flora,
                fauna,
                seeded: habitat::Seeded::default(),
                seed,
                placement_seed: seed,
                refused: Vec::new(),
                placed: super::intent::Placed::default(),
            }));
        }
        Population::Authored(intent) => return place_authored(world, intent, layers, watcher),
    }
    let standing;
    let pre = if world.water_digest() == prepared.revision {
        &prepared.pre
    } else {
        standing = PreRoll::from_standing(world);
        &standing
    };
    let clock = habitat::FoundingClock::new(watcher);
    clock.attempt(0, tries.max(1), seed);
    let Some((batch, accepted, rejection, attempts)) = super::place_settled_around(
        world,
        seed,
        layers,
        founder_counts,
        tries,
        pre,
        &clock,
        &accept,
        match population { Population::Around(i) => Some(i.as_ref()), _ => None },
    ) else {
        return TerrainFounding::Cancelled;
    };
    clock.report(seed, attempts);
    outcome(batch, accepted, rejection)
}

/// [`Population::Authored`]'s placement (see [`place_life_judged`]).
fn place_authored(
    world: &World,
    intent: &super::intent::PopulationIntent,
    layers: &LayerConfig,
    watcher: &dyn FoundingWatch,
) -> TerrainFounding {
    let seed = world.config().seed;
    watcher.attempt(0, 1, seed);
    let Ok(applied) = super::intent::apply(world.clone(), layers, intent, watcher) else {
        return TerrainFounding::Cancelled;
    };
    let super::intent::Applied { world, flora, fauna, refused, ids, approximate } = applied;
    let mut seeded = habitat::Seeded {
        stands: flora.view().stands.len(),
        ..habitat::Seeded::default()
    };
    for a in fauna.view().animals {
        if let Some(f) = a.founder {
            seeded.founders[f.index()] += 1;
        }
    }
    seeded.wanted = seeded.founders;
    watcher.accepting();
    seeded.acceptance = habitat::accept(&world, &flora, &fauna, seeded.wanted);
    watcher.judged();
    TerrainFounding::Founded(Box::new(FoundedTerrain {
        world,
        flora,
        fauna,
        seeded,
        seed,
        placement_seed: seed,
        refused: refused.iter().map(|r| format!("{} {}: {}", r.kind, r.id, r.reason)).collect(),
        placed: super::intent::Placed { ids, refused, approximate },
    }))
}

fn outcome(
    batch: FoundedTerrain,
    accepted: bool,
    rejection: Option<TerrainRejection>,
) -> TerrainFounding {
    if accepted {
        return TerrainFounding::Founded(Box::new(batch));
    }
    match rejection {
        Some(why) => TerrainFounding::Rejected(why),
        None => TerrainFounding::Refused(batch.refused),
    }
}

/// What [`found_map`] made of a saved map.
pub struct MapFounding {
    /// The map's document as it was read; the map itself is never written.
    pub meta: cubarium_voxel::map::MapMeta,
    /// Founded on the map's terrain, refused by placement try, or rejected by a terrain check.
    pub outcome: TerrainFounding,
    /// What the founding said loudly (a lake short of the recipe's bar, a refused terrain).
    pub warnings: Vec<String>,
}

/// Why [`found_map`] did not found a world.
#[derive(Clone, Debug, PartialEq)]
pub enum MapRefusal {
    /// The map directory failed to load or validate.
    Load(String),
    /// Its water could not be prepared.
    Water(WaterRefusal),
    /// Its `population_intent` did not parse or match its `P#`.
    Population(String),
}

impl std::fmt::Display for MapRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load(why) => write!(f, "the map could not be loaded: {why}"),
            Self::Water(why) => write!(f, "the map's water could not be prepared: {why}"),
            Self::Population(why) => write!(f, "the map's population could not be read: {why}"),
        }
    }
}

impl std::error::Error for MapRefusal {}

/// **Found a world from a saved map** (map editor plan §6, "New world loading a map"): load
/// its dry world ([`cubarium_voxel::map::load_map`]: the map's resolved inputs and
/// declarations), prepare its water once ([`prepare_water`]) and place life on it
/// ([`Population::Automatic`]), keeping the terrain whatever the checks say: a structural
/// refusal is [`TerrainFounding::Rejected`], a short lake a warning, refused placements
/// [`TerrainFounding::Refused`], each by name. The terrain seed is the map's resolved one.
/// Reads the map directory only; nothing in it is written.
pub fn found_map(
    dir: impl AsRef<Path>,
    layers: &LayerConfig,
    founder_counts: [usize; Founder::COUNT],
    tries: usize,
    watcher: &dyn FoundingWatch,
) -> Result<MapFounding, MapRefusal> {
    let dir = dir.as_ref();
    let (meta, world) =
        cubarium_voxel::map::load_map(dir).map_err(|e| MapRefusal::Load(format!("{e:#}")))?;
    if meta.water_intent.is_some() {
        return found_map_water(dir, meta, world, layers, founder_counts, tries, watcher);
    }
    found_loaded_map(meta, world, layers, founder_counts, tries, watcher)
}

/// The warnings an `authored` population's founding says: entries the real checks refused,
/// and the founding extras a re-apply cannot place (map editor 2 contract §6 item 3).
fn population_warnings(outcome: &TerrainFounding, population: &Population) -> Vec<String> {
    let mut warnings = Vec::new();
    if let (TerrainFounding::Founded(f), Population::Authored(intent)) = (outcome, population) {
        if !f.refused.is_empty() {
            warnings.push(format!(
                "cubarium voxel: {} of the map's {} placeable entries were refused: {}",
                f.refused.len(),
                intent.placeable(),
                f.refused.join("; ")
            ));
        }
        if !intent.extras.is_empty() {
            warnings.push(format!(
                "cubarium voxel: the map's life is re-applied approximately: {} founding extras \
                 (logs, litter, film, seed banks, vines, larvae) are not placed",
                intent.extras.len()
            ));
        }
    }
    warnings
}

/// [`found_map`] on a map already read, with no water intent: its population branch. The
/// map's `mode` ([`Population::of_map`]) picks it: `automatic` (or no intent) founds by the
/// table through the founding loop's gates, as New world does; `none` and `authored` prepare
/// the water and place nothing, or exactly the entries ([`place_life`]), with refused entries
/// and an approximate re-apply said as warnings.
fn found_loaded_map(
    meta: cubarium_voxel::map::MapMeta,
    world: World,
    layers: &LayerConfig,
    founder_counts: [usize; Founder::COUNT],
    tries: usize,
    watcher: &dyn FoundingWatch,
) -> Result<MapFounding, MapRefusal> {
    let population = Population::of_map(&meta).map_err(MapRefusal::Population)?;
    if !matches!(population, Population::Automatic) {
        let mut world = world;
        let prepared = match prepare_water(&mut world, &WaterInputs::default(), watcher) {
            Ok(prepared) => prepared,
            Err(WaterRefusal::Cancelled) => {
                return Ok(MapFounding { meta, outcome: TerrainFounding::Cancelled, warnings: Vec::new() });
            }
            Err(why) => return Err(MapRefusal::Water(why)),
        };
        let outcome = place_life(&world, &prepared, &population, layers, founder_counts, tries, watcher);
        let warnings = population_warnings(&outcome, &population);
        for w in &warnings {
            eprintln!("{w}");
        }
        return Ok(MapFounding { meta, outcome, warnings });
    }
    let seed = world.config().seed;
    let mut map = Some(world);
    let made = super::founding_loop_from(
        Start::Dry,
        || (map.take().expect("a map never redraws"), seed, None),
        layers,
        founder_counts,
        tries,
        watcher,
        &|s: &habitat::Seeded| s.acceptance.accepted,
        TerrainPolicy::Stop,
        false,
        1,
    );
    match made {
        Ok(made) => Ok(MapFounding {
            meta,
            outcome: outcome(made.batch, made.accepted, made.rejection),
            warnings: made.warnings,
        }),
        Err(WaterRefusal::Cancelled) => Ok(MapFounding {
            meta,
            outcome: TerrainFounding::Cancelled,
            warnings: Vec::new(),
        }),
        Err(why) => Err(MapRefusal::Water(why)),
    }
}

/// [`found_map`]'s water branch, for a map with water intent (map editor 2 contract §1):
/// the map's `water.bin` when it matches the map's `T#` and `W#`
/// ([`cubarium_voxel::map::load_water`]), placed on by the water standing in it; otherwise
/// W ([`prepare_water`]) then the authored water ([`cubarium_voxel::map::apply_authored`]),
/// a withdrawal the aquifer could not cover said as a warning.
fn found_map_water(
    dir: &Path,
    meta: cubarium_voxel::map::MapMeta,
    world: World,
    layers: &LayerConfig,
    founder_counts: [usize; Founder::COUNT],
    tries: usize,
    watcher: &dyn FoundingWatch,
) -> Result<MapFounding, MapRefusal> {
    let population = Population::of_map(&meta).map_err(MapRefusal::Population)?;
    let mut warnings = Vec::new();
    let (world, prepared) = match cubarium_voxel::map::load_water(dir, &meta, &world)
        .map_err(|e| MapRefusal::Load(format!("{e:#}")))?
    {
        Some(wet) => {
            let prepared = WaterPrepared {
                pre: PreRoll::from_standing(&wet),
                revision: wet.water_digest(),
                mid_shower: None,
            };
            (wet, prepared)
        }
        None => {
            let mut world = world;
            let prepared = match prepare_water(&mut world, &WaterInputs::default(), watcher) {
                Ok(p) => p,
                Err(WaterRefusal::Cancelled) => {
                    return Ok(MapFounding {
                        meta,
                        outcome: TerrainFounding::Cancelled,
                        warnings,
                    });
                }
                Err(why) => return Err(MapRefusal::Water(why)),
            };
            if let Some(intent) = &meta.water_intent {
                let applied = cubarium_voxel::map::apply_authored(&mut world, &intent.authored);
                if applied.short_m3 > 0.0 {
                    warnings.push(format!(
                        "cubarium voxel: the map's authored withdrawals were {:.3} m³ more than its aquifer held",
                        applied.short_m3
                    ));
                }
            }
            (world, prepared)
        }
    };
    let outcome = place_life(&world, &prepared, &population, layers, founder_counts, tries, watcher);
    let more = population_warnings(&outcome, &population);
    for w in &more {
        eprintln!("{w}");
    }
    warnings.extend(more);
    Ok(MapFounding {
        meta,
        outcome,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    //! Mechanism checks from the map editor plan §2 and §6, on a short staged ring.
    use super::*;
    use crate::params::Params;
    use cubarium_voxel::{Config, Landform, Recipe, WaterPreroll};

    fn ring(seed: u64, preroll: WaterPreroll) -> Config {
        let mut recipe = Recipe::DEFAULT;
        recipe.water.min_lake_m2 = 0.0;
        recipe.water.min_tier_pools = 0;
        let mut cfg = Config {
            width: 32,
            height: 24,
            depth: 4,
            voxel_m: 0.25,
            seed,
            landform: Landform::Staged(recipe),
            ..Config::default()
        };
        cfg.climate.opening_min_s = 1.0;
        cfg.founding.water_preroll = preroll;
        cfg
    }

    fn layers(cfg: &Config) -> LayerConfig {
        LayerConfig::new(&Params::defaults(), cfg.voxel_m)
    }

    /// Every store, and the books that explain them.
    fn water(world: &World) -> [f64; 6] {
        let v = world.view();
        [
            v.total_water_m3(),
            world.pooled_m3(),
            world.pore_m3(),
            v.aquifer_m3,
            v.atmosphere_m3,
            v.cloud_m3,
        ]
    }

    fn close(a: [f64; 6], b: [f64; 6], what: &str) {
        let tol = 1e-9 * a[0].abs().max(1.0);
        for (k, (x, y)) in a.iter().zip(&b).enumerate() {
            assert!((x - y).abs() <= tol, "{what}: store {k} {x} against {y}");
        }
    }

    #[test]
    fn dry_terrain_holds_no_water() {
        let dry = World::dry(ring(6, WaterPreroll::Direct)).unwrap();
        assert_eq!(water(&dry), [0.0; 6]);
    }

    /// W prepared from one T twice, on two clones, makes the same water.
    #[test]
    fn preparing_one_terrain_twice_gives_the_same_water() {
        for preroll in [WaterPreroll::Direct, WaterPreroll::Simulate] {
            let terrain = World::dry(ring(6, preroll)).unwrap();
            let (mut a, mut b) = (terrain.clone(), terrain.clone());
            let pa =
                prepare_water(&mut a, &WaterInputs::default(), &()).expect("dry terrain prepares");
            let pb =
                prepare_water(&mut b, &WaterInputs::default(), &()).expect("dry terrain prepares");
            assert!(
                water(&a)[0] > 0.0,
                "{preroll:?}: the recipe's inventory arrived"
            );
            close(water(&a), water(&b), &format!("{preroll:?}"));
            assert_eq!(a.tick(), b.tick());
            assert_eq!(pa.pre.sites, pb.pre.sites);
            for (x, y) in pa.pre.wettest.iter().zip(&pb.pre.wettest) {
                assert!(
                    (x - y).abs() <= 1e-9,
                    "{preroll:?}: wettest {x} against {y}"
                );
            }
        }
    }

    #[test]
    fn preparing_refuses_a_world_that_holds_water() {
        let mut wet = World::new(ring(6, WaterPreroll::Direct));
        let before = water(&wet);
        let tick = wet.tick();
        match prepare_water(&mut wet, &WaterInputs::default(), &()) {
            Err(WaterRefusal::NotDry { held_m3 }) => assert!((held_m3 - before[0]).abs() < 1e-9),
            Err(other) => panic!("refused for the wrong reason: {other}"),
            Ok(_) => panic!("a wet world was prepared again"),
        }
        assert_eq!(water(&wet), before, "nothing was added");
        assert_eq!(wet.tick(), tick, "nothing was stepped");
    }

    /// P adds no water and no rain, and steps nothing: on the prepared water, and on water
    /// that moved after W (read off the standing water, never poured again).
    #[test]
    fn placing_life_changes_no_water_and_adds_no_rain() {
        let cfg = ring(6, WaterPreroll::Direct);
        let layers = layers(&cfg);
        let mut world = World::dry(cfg).unwrap();
        let prepared = prepare_water(&mut world, &WaterInputs::default(), &()).unwrap();
        let mut moved = world.clone();
        for _ in 0..30 {
            moved.step();
        }
        assert_ne!(moved.water_digest(), prepared.revision, "the water moved");
        for (what, before) in [("prepared", &world), ("moved", &moved)] {
            let (stores, ledger, tick) =
                (water(before), before.view().ledger.clone(), before.tick());
            let TerrainFounding::Founded(f) = place_life_judged(
                before,
                &prepared,
                &Population::Automatic,
                &layers,
                [0; Founder::COUNT],
                2,
                &(),
                |_: &habitat::Seeded| true,
            ) else {
                panic!("{what}: an accepting verdict founds");
            };
            assert!(f.seeded.stands > 0, "{what}: life was placed");
            close(stores, water(&f.world), what);
            let after = f.world.view().ledger.clone();
            assert_eq!(
                after.rain_events, ledger.rain_events,
                "{what}: no rain started"
            );
            assert_eq!(after.rain_in, ledger.rain_in, "{what}: no rain fell");
            assert_eq!(after.user_in, ledger.user_in, "{what}: nothing poured");
            assert_eq!(f.world.tick(), tick, "{what}: nothing stepped");
            assert_eq!(
                water(before),
                stores,
                "{what}: the prepared world is untouched"
            );
        }
    }

    /// A small, deliberately foodless fixture: no stand founders, no count scaling,
    /// one hand-placed body. No acceptance result depends on a tuned population.
    fn foodless_fill(founder: Founder) -> (World, WaterPrepared, LayerConfig, Population) {
        use super::super::intent::{AnimalAt, AnimalEntry, AnimalStage, Mode, PopulationIntent};
        let cfg = ring(6, WaterPreroll::Direct);
        let mut layers = layers(&cfg);
        for species in cubarium_voxel_flora::Species::ALL {
            layers.flora.species_mut(species).founder_cap = 0;
        }
        layers.fauna.founding.reference_land_m2 = 0.0;
        // ARRIVAL: the fill judges founders placed at founding.
        layers.fauna.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
        let mut world = World::dry(cfg).unwrap();
        let prepared = prepare_water(&mut world, &WaterInputs::default(), &()).unwrap();
        let y = world.view().surface_y(20, 2).unwrap();
        let mut intent = PopulationIntent { mode: Mode::Authored, ..PopulationIntent::default() };
        let id = intent.issue();
        intent.animals.push(AnimalEntry {
            id, lineage: founder.name().into(), stage: AnimalStage::Adult,
            at: AnimalAt::Face([20, y, 2]), heading_rad: 0.0, fullness: None, pack: None,
        });
        (world, prepared, layers, Population::Around(Box::new(intent)))
    }

    #[derive(Default)]
    struct Attempts(std::cell::Cell<usize>);
    impl FoundingWatch for Attempts {
        fn attempt(&self, _: usize, _: usize, _: u64) { self.0.set(self.0.get() + 1); }
    }

    #[test]
    fn fill_foodless_fixed_founder_is_an_expectation_without_retry() {
        let (world, prepared, layers, population) = foodless_fill(Founder::Lanternjaw);
        let watch = Attempts::default();
        let TerrainFounding::Founded(f) = place_life_judged(
            &world, &prepared, &population, &layers, [0; Founder::COUNT], 3, &watch,
            |s| s.fill_acceptance().accepted,
        ) else { panic!("a fixed foodless animal must not refuse the fill"); };
        assert_eq!(watch.0.get(), 1, "retrying cannot move the authored animal");
        assert!(f.placed.refused.is_empty());
        assert!(!f.seeded.acceptance.accepted, "the original founding verdict is retained");
        let rows = &f.seeded.fill_verdict.as_ref().unwrap().expectations;
        assert_eq!(rows.len(), 1);
        let Population::Around(intent) = &population else { unreachable!() };
        assert_eq!(rows[0].subject.as_ref().unwrap().editor_id, Some(intent.animals[0].id));
        assert_eq!(rows[0].group, crate::found::checks::Group::Expectations);
    }

    #[test]
    fn fill_foodless_automatic_founders_still_retry_and_refuse() {
        // Both a different lineage and the fixed animal's own lineage: a blanket
        // exemption for an authored lineage would incorrectly accept the second arm.
        for fixed in [Founder::Lanternjaw, Founder::Browser] {
            let (world, prepared, layers, population) = foodless_fill(fixed);
            let watch = Attempts::default();
            let mut counts = [0; Founder::COUNT];
            counts[Founder::Browser.index()] = if fixed == Founder::Browser { 2 } else { 1 };
            let result = place_life_judged(&world, &prepared, &population, &layers, counts, 3, &watch, |s| {
                assert!(!s.fill_acceptance().accepted, "an unfilled automatic request still fails");
                s.fill_acceptance().accepted
            });
            assert!(matches!(result, TerrainFounding::Refused(_) | TerrainFounding::Rejected(_)));
            assert_eq!(watch.0.get(), 3, "the automatic placement gets its retries");
        }
    }

    #[test]
    fn automatic_and_world_founding_keep_the_whole_verdict() {
        let (world, prepared, layers, population) = foodless_fill(Founder::Lanternjaw);
        let result = place_life(&world, &prepared, &population, &layers, [0; Founder::COUNT], 1, &());
        assert!(matches!(result, TerrainFounding::Refused(_)), "world founding still judges the fixed body");
        for wanted in [0, 1] {
            let mut counts = [0; Founder::COUNT];
            counts[Founder::Browser.index()] = wanted;
            let result = place_life_judged(&world, &prepared, &Population::Automatic, &layers, counts, 1, &(), |s| {
                assert!(s.fill_verdict.is_none());
                assert_eq!(s.fill_acceptance(), &s.acceptance);
                s.acceptance.accepted
            });
            assert_eq!(matches!(result, TerrainFounding::Founded(_)), wanted == 0);
        }
    }

    /// A map whose mode is `none` founds its water and places nothing.
    #[test]
    fn a_map_with_mode_none_places_nothing() {
        let cfg = ring(6, WaterPreroll::Direct);
        let dry = World::dry(cfg.clone()).unwrap();
        let mut meta = cubarium_voxel::map::MapMeta::new("bare", &dry);
        let intent = crate::found::intent::PopulationIntent::default();
        assert_eq!(intent.mode, crate::found::intent::Mode::None);
        meta.population_intent = Some(serde_json::to_value(&intent).unwrap());
        meta.population_digest = Some(crate::found::intent::digest(&intent));
        let founded = found_loaded_map(meta, dry, &layers(&cfg), [1; Founder::COUNT], 2, &())
            .expect("the map founds");
        let TerrainFounding::Founded(f) = founded.outcome else { panic!("a bare map founds") };
        assert!(f.flora.view().stands.is_empty() && f.flora.view().field.is_empty());
        assert!(f.fauna.view().animals.is_empty() && f.fauna.view().clutches.is_empty());
        assert!(f.world.view().total_water_m3() > 0.0, "its water was prepared");
    }

    /// A population digest that does not match its intent is refused by name.
    #[test]
    fn a_map_whose_population_digest_differs_is_refused() {
        let cfg = ring(6, WaterPreroll::Direct);
        let dry = World::dry(cfg.clone()).unwrap();
        let mut meta = cubarium_voxel::map::MapMeta::new("bare", &dry);
        meta.population_intent =
            Some(serde_json::to_value(crate::found::intent::PopulationIntent::default()).unwrap());
        meta.population_digest = Some("0".repeat(64));
        match found_loaded_map(meta, dry, &layers(&cfg), [1; Founder::COUNT], 2, &()) {
            Err(MapRefusal::Population(why)) => assert!(why.contains("population_digest"), "{why}"),
            _ => panic!("a mismatched P# is refused"),
        }
    }

    /// A saved map founds a world on its own terrain, and its files are read, never written.
    #[test]
    fn founding_from_a_saved_map_leaves_the_map_untouched() {
        let cfg = ring(6, WaterPreroll::Direct);
        let dry = World::dry(cfg.clone()).unwrap();
        let root = std::env::temp_dir().join(format!("water-split-map-{}", std::process::id()));
        let dir = root.join("ring");
        let meta = cubarium_voxel::map::MapMeta::new("ring", &dry);
        cubarium_voxel::map::save_map(&dir, &dry, &meta, Some(b"not a png".as_slice()), None).unwrap();
        let listing = |dir: &Path| {
            let mut files: Vec<(String, Vec<u8>, std::time::SystemTime)> = std::fs::read_dir(dir)
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    let m = e.metadata().unwrap();
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        std::fs::read(e.path()).unwrap(),
                        m.modified().unwrap(),
                    )
                })
                .collect();
            files.sort();
            files
        };
        let before = listing(&dir);
        let founded = found_map(&dir, &layers(&cfg), [0; Founder::COUNT], 3, &())
            .expect("the map loads and prepares");
        let after = listing(&dir);
        let root_after: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(before, after, "the map's files are unchanged");
        assert_eq!(
            root_after.len(),
            1,
            "nothing written beside it: {root_after:?}"
        );
        assert_eq!(founded.meta.name, "ring");
        let world = match founded.outcome {
            TerrainFounding::Founded(f) => {
                assert!(f.seeded.stands > 0, "life was placed");
                f.world
            }
            TerrainFounding::Refused(why) => panic!("placement refused on the map: {why:?}"),
            TerrainFounding::Rejected(why) => panic!("terrain rejected: {why}"),
            TerrainFounding::Cancelled => panic!("nobody cancelled"),
        };
        assert_eq!(
            world.terrain_hash(),
            dry.terrain_hash(),
            "founded on the map's terrain"
        );
        assert!(
            world.view().total_water_m3() > 0.0,
            "with its water prepared"
        );
    }
}
