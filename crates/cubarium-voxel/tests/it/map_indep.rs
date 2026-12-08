//! MAP-CORE-INDEP: independent tests for the Map Editor engine half (checkpoint 1a), from the
//! contract `design/handoffs/map-editor-1a-contract-2026-10-24.md` and the plan's §2 (stage T is
//! dry) and §6 (the map file), through the public `cubarium_voxel::map` API only.
//!
//! - every generator's `World::dry`, and `World::from_terrain`, hold zero water in every store
//!   even when the config asks for an initial aquifer and atmosphere, and a dry closed-budget
//!   world stepped a few ticks is still dry (zero total in a closed budget has nowhere to come from);
//! - save → load returns every cell by coordinate, every material variant, on a non-cubic world,
//!   and `terrain.bin`/the digests follow the contract's byte layout, recomputed here from the
//!   contract text (not from the implementation's digest helper);
//! - each kind of damage is a named refusal (never a panic), loading never writes into the map
//!   directory, and `read_info` keeps answering when only `terrain.bin` is damaged.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use cubarium_voxel::map::{self, MapMeta};
use cubarium_voxel::{Config, Landform, Material, Recipe, Terrarium, Topology, World};
use sha2::{Digest, Sha256};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map-indep-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn map(&self) -> PathBuf {
        self.0.join("map")
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Every store the plan names for stage T (free, pore, aquifer, reservoir, atmosphere, cloud)
/// is exactly zero, and nothing is negative or non-finite.
fn assert_dry(w: &World, what: &str) {
    let v = w.view();
    let c = w.config();
    for i in 0..c.cells() {
        assert_eq!(v.free[i], 0.0, "{what}: free water at cell {i} {:?}", c.coords(i));
        assert_eq!(v.pore(i), 0.0, "{what}: pore water at cell {i} {:?}", c.coords(i));
    }
    assert_eq!(v.aquifer_m3, 0.0, "{what}: aquifer");
    assert_eq!(v.reservoir_m3, 0.0, "{what}: reservoir");
    assert_eq!(v.atmosphere_m3, 0.0, "{what}: atmosphere");
    assert_eq!(v.cloud_m3, 0.0, "{what}: clouds");
    assert_eq!(v.total_water_m3(), 0.0, "{what}: total water");
}

/// A config that, built the normal way, would charge an aquifer and an atmosphere.
fn charged(landform: Landform) -> Config {
    Config {
        landform,
        initial_aquifer_head_m: 2.0,
        initial_atmosphere_m3: 50.0,
        closed_water_budget: true,
        ..Config::default()
    }
}

#[test]
fn every_generator_builds_dry_terrain_and_it_stays_dry_when_stepped() {
    let generators = [
        ("ridge", Landform::Ridge),
        ("staged", Landform::Staged(Recipe::SMALL)),
        ("terrarium", Landform::Terrarium(Terrarium::DESK)),
        // The planned (torus) generator needs a fitted macro plan; not covered here.
    ];
    for (name, landform) in generators {
        // Staged and terrarium state a water inventory that a normal build pours in.
        assert!(name == "ridge" || landform.water().is_some(), "{name}: states its water");
        let config = charged(landform);
        // Contrast: the normal build of this very config does hold water, so "dry" is not vacuous.
        assert!(World::new(config.clone()).view().total_water_m3() > 0.0, "{name}: a normal build is wet");
        let mut dry = World::dry(config.clone()).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        assert_dry(&dry, &format!("World::dry({name})"));
        assert!(
            dry.view().material.iter().any(|&m| m != Material::Air),
            "{name}: the generator ran (terrain is not all air)"
        );
        // The same grid installed without a generator is dry too.
        let grid = dry.view().material.to_vec();
        let installed = World::from_terrain(dry.config().clone(), grid).unwrap();
        assert_dry(&installed, &format!("World::from_terrain({name})"));
        assert_eq!(installed.view().material, dry.view().material, "{name}: grid installed as given");
        // A closed budget holding zero water has no source to draw from.
        for _ in 0..3 {
            dry.step();
        }
        assert_dry(&dry, &format!("World::dry({name}) after 3 closed-budget steps"));
    }
}

/// Every variant, by name: a new variant makes this fail to compile instead of being skipped.
fn code_of(m: Material) -> u8 {
    match m {
        Material::Air => 0,
        Material::Bedrock => 1,
        Material::Rock => 2,
        Material::Soil => 3,
        Material::StoneWall => 4,
        Material::Door => 5,
        Material::TimberWall => 6,
        Material::EarthWall => 7,
        Material::DirtPile => 8,
        Material::Liner => 9,
    }
}
const VARIANTS: [Material; 10] = [
    Material::Air,
    Material::Bedrock,
    Material::Rock,
    Material::Soil,
    Material::StoneWall,
    Material::Door,
    Material::TimberWall,
    Material::EarthWall,
    Material::DirtPile,
    Material::Liner,
];

/// A material per coordinate whose value changes differently along each axis, so any swap of
/// two axes (or of width/depth strides) lands a different material on some cell.
fn expected(x: u32, y: u32, z: u32) -> Material {
    VARIANTS[((x + 2 * y * y + 3 * z + x * z) as usize) % VARIANTS.len()]
}

fn small(topology: Topology) -> Config {
    // Three different extents; width ≠ depth, so the world is not square in plan either.
    Config { width: 11, height: 6, depth: 4, voxel_m: 0.3, topology, ..Config::default() }
}

fn authored(c: &Config) -> World {
    let mut materials = vec![Material::Air; c.cells()];
    for y in 0..c.height {
        for z in 0..c.depth {
            for x in 0..c.width {
                materials[((y * c.depth + z) * c.width + x) as usize] = expected(x, y, z);
            }
        }
    }
    World::from_terrain(c.clone(), materials).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The contract's two digests, from its text: lowercase SHA-256 of the exact compressed bytes,
/// and the T revision over a tag, LE u32 width/height/depth, LE `voxel_m.to_bits()`, the
/// topology byte (ring 0, torus 1) and the same bytes.
fn contract_digests(c: &Config, compressed: &[u8]) -> (String, String) {
    let blob = hex(&Sha256::digest(compressed));
    let mut h = Sha256::new();
    h.update(b"cubarium-map-terrain-v1\0");
    h.update(c.width.to_le_bytes());
    h.update(c.height.to_le_bytes());
    h.update(c.depth.to_le_bytes());
    h.update(c.voxel_m.to_bits().to_le_bytes());
    h.update([match c.topology {
        Topology::Ring => 0u8,
        Topology::Torus => 1u8,
    }]);
    h.update(compressed);
    (blob, hex(&h.finalize()))
}

fn json(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(dir.join("map.json")).unwrap()).unwrap()
}

#[test]
fn save_then_load_returns_every_cell_by_coordinate_and_follows_the_file_layout() {
    for topology in [Topology::Ring, Topology::Torus] {
        let s = Scratch::new();
        let c = small(topology);
        let world = authored(&c);
        map::save_map(s.map(), &world, &MapMeta::new("layout", &world), None, None).unwrap();

        // terrain.bin: one byte per cell in world order, the codes by name.
        let compressed = fs::read(s.map().join("terrain.bin")).unwrap();
        let raw = zstd::stream::decode_all(compressed.as_slice()).unwrap();
        assert_eq!(raw.len(), c.cells(), "{topology:?}: one byte per cell");
        for y in 0..c.height {
            for z in 0..c.depth {
                for x in 0..c.width {
                    let i = ((y * c.depth + z) * c.width + x) as usize;
                    assert_eq!(raw[i], code_of(expected(x, y, z)), "{topology:?}: byte at ({x},{y},{z})");
                }
            }
        }
        let meta = json(&s.map());
        let (blob, terrain) = contract_digests(&c, &compressed);
        assert_eq!(meta["terrain_bin_digest"], blob.as_str(), "{topology:?}: terrain.bin digest");
        assert_eq!(meta["terrain_digest"], terrain.as_str(), "{topology:?}: T revision digest");
        assert_eq!(meta["axis_order"], "(y*depth+z)*width+x");
        assert_eq!(meta["material_encoding"], "zstd-u8-v1");
        assert_eq!((meta["width"].as_u64(), meta["height"].as_u64(), meta["depth"].as_u64()), (Some(11), Some(6), Some(4)));

        let (loaded_meta, loaded) = map::load_map(s.map()).unwrap();
        let lc = loaded.config();
        assert_eq!((lc.width, lc.height, lc.depth, lc.voxel_m, lc.topology), (11, 6, 4, 0.3, topology));
        for y in 0..c.height {
            for z in 0..c.depth {
                for x in 0..c.width {
                    assert_eq!(
                        loaded.view().material_at(x.into(), y, z),
                        expected(x, y, z),
                        "{topology:?}: loaded cell ({x},{y},{z})"
                    );
                }
            }
        }
        for m in VARIANTS {
            assert!(loaded.view().material.contains(&m), "{topology:?}: {m:?} survives the round trip");
        }
        assert_dry(&loaded, "load_map");
        assert_eq!(loaded_meta.terrain_digest, terrain);
    }
}

/// Every file in a directory with its bytes, sorted: what "left intact" compares.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (e.file_name().to_string_lossy().into_owned(), fs::read(e.path()).unwrap_or_default())
        })
        .collect();
    out.sort();
    out
}

fn write_json(dir: &Path, v: &serde_json::Value) {
    fs::write(dir.join("map.json"), serde_json::to_vec(v).unwrap()).unwrap();
}

/// Replace terrain.bin with `raw` compressed, and fix both digests from the contract so that
/// only the content is wrong.
fn reblob(dir: &Path, c: &Config, raw: &[u8]) {
    let compressed = zstd::stream::encode_all(raw, 3).unwrap();
    fs::write(dir.join("terrain.bin"), &compressed).unwrap();
    let (blob, terrain) = contract_digests(c, &compressed);
    let mut v = json(dir);
    v["terrain_bin_digest"] = blob.into();
    v["terrain_digest"] = terrain.into();
    write_json(dir, &v);
}

#[test]
fn damaged_maps_are_named_refusals_and_loading_never_touches_the_directory() {
    let c = small(Topology::Ring);
    let world = authored(&c);
    let n = c.cells();
    let codes: Vec<u8> = (0..n).map(|i| {
        let (x, y, z) = c.coords(i);
        code_of(expected(x, y, z))
    }).collect();
    type Damage = Box<dyn Fn(&Path)>;
    let edit = |f: fn(&mut serde_json::Value)| -> Damage {
        Box::new(move |d: &Path| {
            let mut v = json(d);
            f(&mut v);
            write_json(d, &v);
        })
    };
    let cc = c.clone();
    let short = codes[..n - 1].to_vec();
    let cc2 = c.clone();
    let mut unknown = codes.clone();
    unknown[n / 2] = VARIANTS.len() as u8; // one past the last known code
    // (label, damage, every word the refusal must name, terrain-only damage: read_info still answers)
    let cases: Vec<(&str, Damage, &[&str], bool)> = vec![
        ("map.json is not JSON", Box::new(|d: &Path| fs::write(d.join("map.json"), b"{ not json").unwrap()), &["map.json"], false),
        ("map.json missing", Box::new(|d: &Path| fs::remove_file(d.join("map.json")).unwrap()), &["map.json"], false),
        ("map.json over the metadata cap", Box::new(|d: &Path| {
            let mut bytes = fs::read(d.join("map.json")).unwrap();
            bytes.extend(std::iter::repeat_n(b' ', 17 * 1024 * 1024));
            fs::write(d.join("map.json"), bytes).unwrap();
        }), &["map.json"], false),
        ("terrain.bin missing", Box::new(|d: &Path| fs::remove_file(d.join("terrain.bin")).unwrap()), &["terrain.bin"], true),
        ("terrain.bin cut in half", Box::new(|d: &Path| {
            let b = fs::read(d.join("terrain.bin")).unwrap();
            fs::write(d.join("terrain.bin"), &b[..b.len() / 2]).unwrap();
        }), &["terrain.bin"], true),
        ("terrain.bin garbage", Box::new(|d: &Path| fs::write(d.join("terrain.bin"), [0xAB; 64]).unwrap()), &["terrain.bin"], true),
        ("one cell short, digests consistent", Box::new(move |d: &Path| reblob(d, &cc, &short)), &["terrain.bin", "size"], true),
        ("unknown material code, digests consistent", Box::new(move |d: &Path| reblob(d, &cc2, &unknown)), &["material", "10"], true),
        ("wrong terrain.bin digest", edit(|v| v["terrain_bin_digest"] = hex(&Sha256::digest(b"other")).into()), &["digest"], false),
        ("wrong terrain digest", edit(|v| v["terrain_digest"] = hex(&Sha256::digest(b"other")).into()), &["digest"], false),
        ("unknown capability beside the known one", edit(|v| v["required_capabilities"] = serde_json::json!(["zstd-u8-v1", "water-source-v9"])), &["water-source-v9"], false),
        ("unknown material encoding", edit(|v| v["material_encoding"] = "zstd-u16-v1".into()), &["zstd-u16-v1"], false),
        ("other axis order", edit(|v| v["axis_order"] = "(z*height+y)*width+x".into()), &["(z*height+y)*width+x"], false),
        ("zero width", edit(|v| { v["width"] = 0.into(); v["resolved_config"]["width"] = 0.into(); }), &[], false),
        ("negative voxel size", edit(|v| { v["voxel_m"] = (-0.3).into(); v["resolved_config"]["voxel_m"] = (-0.3).into(); }), &[], false),
    ];
    // Shape fields are read by read_info, so the shape-only cases refuse there too;
    // digest-field edits are metadata a listing need not verify (it never reads terrain).
    for (label, damage, names, terrain_only) in cases {
        let s = Scratch::new();
        map::save_map(s.map(), &world, &MapMeta::new("damaged", &world), Some(b"png"), None).unwrap();
        damage(&s.map());
        let before = snapshot(&s.map());
        let result = std::panic::catch_unwind(|| map::load_map(s.map()).map(|_| ()));
        let err = match result {
            Err(_) => panic!("{label}: load_map panicked instead of refusing"),
            Ok(Ok(())) => panic!("{label}: load_map accepted a damaged map"),
            Ok(Err(e)) => format!("{e:#}"),
        };
        for name in names {
            assert!(err.contains(name), "{label}: refusal names `{name}`: {err}");
        }
        assert_eq!(snapshot(&s.map()), before, "{label}: a refused load changed the map directory");
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1, "{label}: a refused load left a sibling behind");
        if terrain_only {
            let info = map::read_info(s.map()).unwrap_or_else(|e| panic!("{label}: read_info read terrain.bin: {e:#}"));
            assert_eq!((info.name.as_str(), info.width, info.height, info.depth), ("damaged", 11, 6, 4), "{label}");
        }
    }
}
