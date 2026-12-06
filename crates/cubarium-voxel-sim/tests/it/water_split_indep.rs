//! Independent tests for WATER-SPLIT (Map Editor checkpoint 1b), written from
//! `design/map-editor-plan-2026-10-24.md` §2 (stages T, W, P and their mechanism checks), §6
//! ("New world loading a map") and §11's 1b list, not from the implementation.
//!
//! What they protect, beyond the implementer's own checks:
//! - W runs on dry terrain only: a world that is wet only a little, or whose aquifer alone is
//!   charged, is refused by name and left as it was.
//! - P adds and removes no water and no rain when it places animals as well as plants, on a
//!   stepped pre-roll and on water that moved since W.
//! - The prepared-water revision notices a small change in where water stands.
//! - A map whose founders cannot live is refused by name (the lineage named), never founded
//!   silently; a corrupt or missing map is refused at load, before water, and nothing is
//!   written to the map or beside it.
//! - Founding a saved map agrees with founding the same generated terrain through
//!   `found_terrain` (same terrain, same water inventory, same outcome, the same founders).
//!
//! Small staged rings (32 × 24 × 4 at 0.25 m), explicit test settings, no pinned hashes.

use std::path::{Path, PathBuf};

use cubarium_voxel::{Command, Config, Landform, Material, Recipe, WaterPreroll, World};
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::found::{
    self, LayerConfig, MapRefusal, Population, TerrainFounding, WaterInputs, WaterRefusal,
};
use cubarium_voxel_sim::params::Params;

/// A short staged ring. The lake bars are zeroed so the terrain gates do not decide these
/// tests; a one-second opening so a stepped pre-roll stays short.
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

/// Layers whose founding table is not shrunk to nothing on a tiny ring.
fn full_scale_layers(cfg: &Config) -> LayerConfig {
    let mut layers = LayerConfig::new(&Params::defaults(), cfg.voxel_m);
    layers.fauna.founding.reference_land_m2 = 0.0;
    layers.fauna.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
    layers
}

fn counts(of: &[(Founder, usize)]) -> [usize; Founder::COUNT] {
    let mut c = [0; Founder::COUNT];
    for &(f, n) in of {
        c[f.index()] = n;
    }
    c
}

/// Every water store a world keeps: total, free, pore, aquifer, atmosphere, cloud.
fn stores(world: &World) -> [f64; 6] {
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

/// Equal to rounding: P moves no water at all, so only float noise in the summing may differ.
fn assert_same_water(a: [f64; 6], b: [f64; 6], what: &str) {
    let tol = 1e-9 * a[0].abs().max(1.0);
    for (k, (x, y)) in a.iter().zip(&b).enumerate() {
        assert!(
            x.is_finite() && y.is_finite(),
            "{what}: store {k} is not finite"
        );
        assert!((x - y).abs() <= tol, "{what}: store {k} was {x}, now {y}");
    }
}

/// A scratch directory owned by one test, removed when it ends (even on a failure).
struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Self {
        let p =
            std::env::temp_dir().join(format!("water-split-indep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Scratch(p)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `root`, recursively, with its bytes and modification time.
fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            let m = e.metadata().unwrap();
            if m.is_dir() {
                out.push((e.path(), Vec::new(), m.modified().unwrap()));
                stack.push(e.path());
            } else {
                out.push((
                    e.path(),
                    std::fs::read(e.path()).unwrap(),
                    m.modified().unwrap(),
                ));
            }
        }
    }
    out.sort();
    out
}

fn save(dir: &Path, name: &str, world: &World) {
    let meta = cubarium_voxel::map::MapMeta::new(name, world);
    cubarium_voxel::map::save_map(dir, world, &meta, Some(b"thumb".as_slice()), None).unwrap();
}

fn refusal_name(r: &MapRefusal) -> &'static str {
    match r {
        MapRefusal::Load(_) => "Load",
        MapRefusal::Water(_) => "Water",
        #[allow(unreachable_patterns)]
        _ => "other",
    }
}

/// W refuses terrain that is wet at all: a quarter cell of standing water, or an aquifer
/// charged with nothing standing (`hydrate` adds to the aquifer, so preparing either would
/// add a second inventory). The refusal carries what was held, and nothing moves.
#[test]
fn water_stage_refuses_terrain_that_is_only_partly_wet() {
    // A dry staged ring with a little water poured into one air cell above the ground.
    let mut damp = World::dry(ring(6, WaterPreroll::Direct)).unwrap();
    let (x, z) = (16i64, 2u32);
    let y = (0..24)
        .find(|&y| !damp.view().material_at(x, y, z).is_solid())
        .expect("an air cell in the column");
    let cell = 0.25f64.powi(3);
    let added = damp.apply(Command::AddWater {
        x,
        y,
        z,
        volume_m3: 0.25 * cell,
    });
    assert!(added > 0.0, "fixture: the cell took water");

    // A bedrock bowl with only its aquifer charged: nothing stands on it.
    let mut cfg = cubarium_voxel::fixture::ring(16, 12, 4);
    cfg.initial_aquifer_head_m = 1.0;
    let mut charged = cubarium_voxel::fixture::flat(cfg, 2);
    assert_eq!(charged.pooled_m3(), 0.0, "fixture: no standing water");
    assert!(
        charged.view().aquifer_m3 > 0.0,
        "fixture: the aquifer is charged"
    );

    for (what, world) in [("damp", &mut damp), ("aquifer only", &mut charged)] {
        let (before, tick, digest) = (stores(world), world.tick(), world.water_digest());
        match found::prepare_water(world, &WaterInputs::default(), &()) {
            Err(WaterRefusal::NotDry { held_m3 }) => assert!(
                (held_m3 - before[0]).abs() <= 1e-9 * before[0].max(1e-9),
                "{what}: refusal says {held_m3} m³ held, the world holds {}",
                before[0]
            ),
            Err(other) => panic!("{what}: refused, but not as wet terrain: {other}"),
            Ok(_) => panic!("{what}: wet terrain was prepared again"),
        }
        assert_same_water(before, stores(world), what);
        assert_eq!(world.tick(), tick, "{what}: nothing stepped");
        assert_eq!(world.water_digest(), digest, "{what}: no water moved");
    }
}

/// The revision W hands P must notice a small change in where water stands, or P places on
/// a stale pre-roll as if it were current (plan §2: "nothing stale is presented as current").
#[test]
fn water_revision_notices_a_small_change_in_standing_water() {
    let mut world = World::dry(ring(6, WaterPreroll::Direct)).unwrap();
    let prepared = found::prepare_water(&mut world, &WaterInputs::default(), &()).unwrap();
    assert_eq!(
        world.water_digest(),
        prepared.revision,
        "W's revision is the world's water"
    );
    assert_eq!(
        world.clone().water_digest(),
        prepared.revision,
        "a clone holds the same water"
    );

    let mut moved = world.clone();
    let (x, z) = (5i64, 1u32);
    let y = (0..24)
        .rev()
        .find(|&y| moved.view().material_at(x, y, z).is_solid())
        .map_or(0, |y| y + 1);
    let added = moved.apply(Command::AddWater {
        x,
        y,
        z,
        volume_m3: 1e-3,
    });
    assert!(added > 0.0, "fixture: the cell took water");
    assert_ne!(
        moved.water_digest(),
        prepared.revision,
        "a litre poured in one cell is a change"
    );
}

/// P places plants **and animals** without changing any water store or starting rain, on a
/// stepped pre-roll and on water that moved after W, and leaves the prepared world as it was.
#[test]
fn placing_plants_and_animals_moves_no_water() {
    let cfg = ring(6, WaterPreroll::Simulate);
    let layers = full_scale_layers(&cfg);
    let want = counts(&[(Founder::Blind, 2), (Founder::Browser, 2)]);
    let mut world = World::dry(cfg).unwrap();
    let prepared = found::prepare_water(&mut world, &WaterInputs::default(), &()).unwrap();
    let mut moved = world.clone();
    for _ in 0..20 {
        moved.step();
    }
    for (what, before) in [("prepared", &world), ("moved", &moved)] {
        let (water, tick) = (stores(before), before.tick());
        let ledger = before.view().ledger.clone();
        let TerrainFounding::Founded(f) = found::place_life_judged(
            before,
            &prepared,
            &Population::Automatic,
            &layers,
            want,
            1,
            &(),
            |_| true,
        ) else {
            panic!("{what}: an accepting verdict founds");
        };
        assert!(f.seeded.stands > 0, "{what}: plants were placed");
        assert!(f.seeded.animals() > 0, "{what}: animals were placed");
        assert_same_water(water, stores(&f.world), what);
        let after = f.world.view().ledger.clone();
        assert_eq!(
            after.rain_events, ledger.rain_events,
            "{what}: no rain started"
        );
        assert_eq!(after.rain_in, ledger.rain_in, "{what}: no rain fell");
        assert_eq!(after.user_in, ledger.user_in, "{what}: nothing poured");
        assert_eq!(f.world.tick(), tick, "{what}: nothing stepped");
        assert_same_water(
            water,
            stores(before),
            &format!("{what}: the prepared world"),
        );
    }
}

/// A map whose founders cannot be placed is not founded under the real acceptance check,
/// and says why, naming the lineage — not a silently empty or short world. Two ways to fail:
/// a barren map (its soil turned to rock: no plants, so nothing for a browser to eat), and a
/// crowded ask (more littershredders than the ring has cells of land).
#[test]
fn map_whose_founders_cannot_be_placed_is_refused_by_name() {
    let cfg = ring(6, WaterPreroll::Direct);
    let generated = World::dry(cfg.clone()).unwrap();
    let mut materials = Vec::with_capacity((cfg.width * cfg.height * cfg.depth) as usize);
    let v = generated.view();
    let mut soil = 0usize;
    for y in 0..cfg.height {
        for z in 0..cfg.depth {
            for x in 0..cfg.width {
                let m = v.material_at(x as i64, y, z);
                soil += (m == Material::Soil) as usize;
                materials.push(if m == Material::Soil {
                    Material::Rock
                } else {
                    m
                });
            }
        }
    }
    assert!(soil > 0, "fixture: the ring had soil to remove");
    let barren = World::from_terrain(cfg.clone(), materials).unwrap();
    let scratch = Scratch::new("refused");
    let (barren_dir, ring_dir) = (scratch.0.join("barren"), scratch.0.join("ring"));
    save(&barren_dir, "barren", &barren);
    save(&ring_dir, "ring", &generated);

    let land_cells = (cfg.width * cfg.depth) as usize;
    let tries = 2;
    for (what, dir, founder, n) in [
        ("barren", &barren_dir, Founder::Browser, 2),
        ("crowded", &ring_dir, Founder::Blind, 4 * land_cells),
    ] {
        let want = counts(&[(founder, n)]);
        let founded = found::found_map(dir, &full_scale_layers(&cfg), want, tries, &())
            .unwrap_or_else(|e| panic!("{what}: the map loads and its water prepares: {e}"));
        let name = founder.name();
        match founded.outcome {
            TerrainFounding::Refused(why) => {
                assert_eq!(why.len(), tries, "{what}: every try is reported: {why:?}");
                for (k, reason) in why.iter().enumerate() {
                    assert!(
                        reason.contains(name),
                        "{what}: try {k} does not name {name}: {reason:?}"
                    );
                }
            }
            TerrainFounding::Rejected(why) => {
                let why = why.to_string();
                assert!(
                    why.contains(name),
                    "{what}: the rejection does not name {name}: {why:?}"
                )
            }
            TerrainFounding::Founded(f) => panic!(
                "{what}: founded anyway: {} stands, founders {:?}, shortfall {:?}",
                f.seeded.stands, f.seeded.founders, f.seeded.shortfall
            ),
            TerrainFounding::Cancelled => panic!("{what}: nobody cancelled"),
        }
    }
}

/// A missing, half-missing or corrupt map is refused at load (before any water work), by
/// name, and nothing is written into the map's directory or beside it.
#[test]
fn broken_maps_are_refused_at_load_and_nothing_is_written() {
    let cfg = ring(6, WaterPreroll::Direct);
    let layers = full_scale_layers(&cfg);
    let scratch = Scratch::new("broken");
    let dry = World::dry(cfg).unwrap();

    // Missing: the directory does not exist and must not be created.
    let missing = scratch.0.join("missing");
    match found::found_map(&missing, &layers, [0; Founder::COUNT], 1, &()) {
        Err(r @ MapRefusal::Load(_)) => assert!(!r.to_string().is_empty()),
        Err(other) => panic!("missing map refused as {} : {other}", refusal_name(&other)),
        Ok(_) => panic!("a missing map was founded"),
    }
    assert!(
        !missing.exists(),
        "found_map created the missing map's directory"
    );

    // Corrupt terrain: one byte of terrain.bin flipped; and no map.json at all.
    let corrupt = scratch.0.join("corrupt");
    save(&corrupt, "corrupt", &dry);
    let bin = corrupt.join("terrain.bin");
    let mut bytes = std::fs::read(&bin).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x5a;
    std::fs::write(&bin, bytes).unwrap();
    let headless = scratch.0.join("headless");
    save(&headless, "headless", &dry);
    std::fs::remove_file(headless.join("map.json")).unwrap();

    for (what, dir, names) in [
        ("corrupt", &corrupt, "terrain"),
        ("headless", &headless, "map.json"),
    ] {
        let before = tree(&scratch.0);
        match found::found_map(dir, &layers, [0; Founder::COUNT], 1, &()) {
            Err(MapRefusal::Load(msg)) => {
                assert!(
                    msg.contains(names),
                    "{what}: the refusal does not name {names}: {msg}"
                )
            }
            Err(other) => panic!("{what}: refused as {}: {other}", refusal_name(&other)),
            Ok(_) => panic!("{what}: a broken map was founded"),
        }
        assert_eq!(
            before,
            tree(&scratch.0),
            "{what}: files under the maps root changed"
        );
    }
}

/// Founding a saved map agrees with founding the same generated terrain through today's
/// picked-terrain entry (`found_terrain`): the same terrain, the same water inventory within
/// rounding (one recipe hydrated on one terrain), the same outcome, and the same founders.
#[test]
fn a_saved_map_founds_like_its_generated_terrain() {
    let cfg = ring(6, WaterPreroll::Direct);
    let layers = full_scale_layers(&cfg);
    let want = counts(&[(Founder::Blind, 2)]);
    let tries = 3;

    let generated = World::new(cfg.clone());
    let terrain = generated.terrain_hash();
    let today = found::found_terrain(generated, cfg.seed, &layers, want, tries, &());

    let scratch = Scratch::new("equiv");
    let dir = scratch.0.join("ring");
    save(&dir, "ring", &World::dry(cfg.clone()).unwrap());
    let from_map = found::found_map(&dir, &layers, want, tries, &())
        .unwrap_or_else(|e| panic!("the map founds: {e}"))
        .outcome;

    let a = match today {
        TerrainFounding::Founded(a) => a,
        other => panic!(
            "fixture: today's founding must found, got {}",
            outcome_name(&other)
        ),
    };
    let b = match from_map {
        TerrainFounding::Founded(b) => b,
        other => panic!(
            "today's founding founded, the map's did not: {}",
            outcome_name(&other)
        ),
    };
    assert_eq!(
        a.world.terrain_hash(),
        terrain,
        "today's founding kept its terrain"
    );
    assert_eq!(
        b.world.terrain_hash(),
        terrain,
        "the map founded on the same terrain"
    );
    let (wa, wb) = (stores(&a.world)[0], stores(&b.world)[0]);
    assert!(wa > 0.0 && wa.is_finite(), "today's world holds water");
    assert!(
        (wa - wb).abs() <= 1e-6 * wa,
        "water inventory: generated {wa} m³, map {wb} m³"
    );
    assert_eq!(
        a.seed, b.seed,
        "the map's terrain seed is the generated one"
    );
    assert_eq!(
        a.placement_seed, b.placement_seed,
        "accepted on the same try"
    );
    assert!(
        a.seeded.animals() > 0,
        "fixture: today's founding placed animals"
    );
    assert_eq!(
        a.seeded.founders, b.seeded.founders,
        "the same founders placed"
    );
    assert_eq!(a.seeded.shortfall, b.seeded.shortfall, "the same shortfall");
    let (sa, sb) = (a.seeded.stands as f64, b.seeded.stands as f64);
    assert!(sa > 0.0, "fixture: today's founding placed plants");
    assert!(
        (sa - sb).abs() <= 0.1 * sa,
        "stands: generated {sa}, map {sb}"
    );
}

fn outcome_name(t: &TerrainFounding) -> String {
    match t {
        TerrainFounding::Founded(_) => "Founded".into(),
        TerrainFounding::Refused(why) => format!("Refused({why:?})"),
        TerrainFounding::Rejected(why) => format!("Rejected({why})"),
        TerrainFounding::Cancelled => "Cancelled".into(),
    }
}
