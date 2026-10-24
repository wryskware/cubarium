//! Authored terrain directories. Geometry is authoritative; provenance never regenerates it.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Config, Material, World, config::Topology};

pub const FORMAT: u32 = 1;
const ENCODING: &str = "zstd-u8-v1";
const AXIS_ORDER: &str = "(y*depth+z)*width+x";
/// Reader resource limit, not a terrain tuning parameter (128 Mi cells).
pub const MAX_TERRAIN_CELLS: usize = 128 * 1024 * 1024;
const MAX_META_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Provenance {
    pub generator: Option<String>,
    pub seed: Option<u64>,
    pub config_path: Option<String>,
    pub config_hash: Option<String>,
}

/// Geometry declarations are retained separately from generation provenance.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Declarations {
    pub outlet: Option<(u32, u32, u32)>,
    pub outlet_open: bool,
    pub spring: Option<(u32, u32, u32)>,
    pub lake_drain: Vec<(u32, u32, u32)>,
    pub lake_datum_y: Option<u32>,
}

impl Declarations {
    fn of(world: &World) -> Self {
        Self {
            outlet: world.outlet_cell,
            outlet_open: world.outlet_open,
            spring: world.spring_cell,
            lake_drain: world.lake_drain.clone(),
            lake_datum_y: world.lake_datum_y,
        }
    }

    fn validate(&self, c: &Config) -> Result<()> {
        for (name, cells) in [
            ("outlet", self.outlet.as_slice()),
            ("spring", self.spring.as_slice()),
            ("lake_drain", self.lake_drain.as_slice()),
        ] {
            for &(x, y, z) in cells {
                ensure!(
                    x < c.width && y < c.height && z < c.depth,
                    "declaration {name} coordinate ({x}, {y}, {z}) is outside map dimensions"
                );
            }
        }
        ensure!(
            self.lake_datum_y.is_none_or(|y| y < c.height),
            "declaration lake_datum_y is outside map height"
        );
        Ok(())
    }
}

/// Named map fields. The resolved config carries material properties, climate,
/// water inputs and raised-lake declarations; it needs no external config path.
/// Water/population intent are reserved and must be empty in checkpoint 1a.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapMeta {
    pub format: u32,
    pub name: String,
    #[serde(default)]
    pub required_capabilities: Vec<String>,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub voxel_m: f64,
    pub topology: Topology,
    pub material_encoding: String,
    pub axis_order: String,
    pub resolved_config: Config,
    #[serde(default)]
    pub declarations: Declarations,
    #[serde(default)]
    pub provenance: Provenance,
    #[serde(default)]
    pub water_intent: Option<serde_json::Value>,
    #[serde(default)]
    pub population_intent: Option<serde_json::Value>,
    /// SHA-256 of the exact compressed terrain.bin bytes.
    pub terrain_bin_digest: String,
    /// T revision: SHA-256 of shape fields and the compressed terrain.bin bytes.
    pub terrain_digest: String,
    #[serde(default)]
    pub water_digest: Option<String>,
    #[serde(default)]
    pub population_digest: Option<String>,
}

/// Small listing record; obtaining it opens only map.json.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapInfo {
    pub format: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub voxel_m: f64,
    pub topology: Topology,
    pub provenance: Provenance,
    pub terrain_digest: String,
}

impl MapMeta {
    /// Metadata template. save_map fills shape, resolved inputs and content digests
    /// from the supplied world, so edits cannot accidentally save stale identity.
    pub fn new(name: impl Into<String>, world: &World) -> Self {
        let c = world.config();
        Self {
            format: FORMAT,
            name: name.into(),
            required_capabilities: vec![ENCODING.into()],
            width: c.width,
            height: c.height,
            depth: c.depth,
            voxel_m: c.voxel_m,
            topology: c.topology,
            material_encoding: ENCODING.into(),
            axis_order: AXIS_ORDER.into(),
            resolved_config: c.clone(),
            declarations: Declarations::of(world),
            provenance: Provenance {
                seed: Some(c.seed),
                ..Provenance::default()
            },
            water_intent: None,
            population_intent: None,
            terrain_bin_digest: String::new(),
            terrain_digest: String::new(),
            water_digest: None,
            population_digest: None,
        }
    }

    fn validate(&self) -> Result<usize> {
        ensure!(
            self.format == FORMAT,
            "unsupported map format {}",
            self.format
        );
        for name in &self.required_capabilities {
            ensure!(
                name == ENCODING,
                "unsupported required map capability: {name}"
            );
        }
        ensure!(
            self.material_encoding == ENCODING,
            "unsupported material encoding: {}",
            self.material_encoding
        );
        ensure!(
            self.axis_order == AXIS_ORDER,
            "unsupported axis order: {}",
            self.axis_order
        );
        ensure!(
            self.voxel_m.is_finite() && self.voxel_m > 0.0,
            "voxel_m must be finite and positive"
        );
        let n = terrain_cells(self.width, self.height, self.depth)?;
        let c = &self.resolved_config;
        ensure!(
            (c.width, c.height, c.depth, c.voxel_m, c.topology)
                == (
                    self.width,
                    self.height,
                    self.depth,
                    self.voxel_m,
                    self.topology
                ),
            "map shape differs from resolved_config"
        );
        c.validate().context("map resolved_config")?;
        self.declarations.validate(c)?;
        for (name, value) in [
            ("water_intent", &self.water_intent),
            ("population_intent", &self.population_intent),
        ] {
            ensure!(
                value
                    .as_ref()
                    .is_none_or(|v| v.is_null() || v.as_object().is_some_and(|o| o.is_empty())),
                "unsupported nonempty {name} in map format 1 checkpoint 1a"
            );
        }
        ensure!(
            self.water_digest.is_none() && self.population_digest.is_none(),
            "unsupported water_digest or population_digest in checkpoint 1a"
        );
        Ok(n)
    }

    pub fn info(&self) -> MapInfo {
        MapInfo {
            format: self.format,
            name: self.name.clone(),
            width: self.width,
            height: self.height,
            depth: self.depth,
            voxel_m: self.voxel_m,
            topology: self.topology,
            provenance: self.provenance.clone(),
            terrain_digest: self.terrain_digest.clone(),
        }
    }
}

fn terrain_cells(w: u32, h: u32, d: u32) -> Result<usize> {
    let n = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(d as usize));
    ensure!(w > 0 && h > 0 && d > 0, "map dimensions must be positive");
    let n = n.context("map dimensions overflow")?;
    ensure!(
        n <= MAX_TERRAIN_CELLS,
        "map dimensions exceed reader limit of {MAX_TERRAIN_CELLS} cells"
    );
    Ok(n)
}

/// Flat dry slab: bedrock foundation, rock beneath a single soil surface row,
/// then air. ground_m is the surface boundary in metres, floored to a cell row;
/// None uses Config::flat_ground_m. Topology is retained unchanged.
pub fn flat_blank(config: Config, ground_m: Option<f64>) -> Result<World> {
    config.validate()?;
    let n = terrain_cells(config.width, config.height, config.depth)?;
    let ground_m = ground_m.unwrap_or(config.flat_ground_m);
    ensure!(
        ground_m.is_finite() && ground_m > 0.0,
        "ground_m must be finite and positive"
    );
    let rows = (ground_m / config.voxel_m).floor();
    ensure!(
        rows >= 3.0 && rows < config.height as f64,
        "ground_m needs room for foundation, rock, soil and air within height"
    );
    let mut materials = vec![Material::Air; n];
    for y in 0..rows as u32 {
        let material = if y == 0 {
            Material::Bedrock
        } else if y + 1 == rows as u32 {
            Material::Soil
        } else {
            Material::Rock
        };
        let start = config.index(0, y, 0);
        materials[start..start + config.width as usize * config.depth as usize].fill(material);
    }
    World::from_terrain(config, materials)
}

fn digests(meta: &MapMeta, bytes: &[u8]) -> (String, String) {
    let blob = format!("{:x}", Sha256::digest(bytes));
    let mut h = Sha256::new();
    h.update(b"cubarium-map-terrain-v1\0");
    for dim in [meta.width, meta.height, meta.depth] {
        h.update(dim.to_le_bytes());
    }
    h.update(meta.voxel_m.to_bits().to_le_bytes());
    h.update([match meta.topology {
        Topology::Ring => 0,
        Topology::Torus => 1,
    }]);
    h.update(bytes);
    (blob, format!("{:x}", h.finalize()))
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    ensure!(
        file.metadata()?.len() <= limit,
        "{} exceeds size limit {limit}",
        path.display()
    );
    let mut bytes = Vec::new();
    (&mut file).take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "{} exceeds size limit {limit}",
        path.display()
    );
    Ok(bytes)
}

fn read_meta(dir: &Path) -> Result<MapMeta> {
    let bytes = read_bounded(&dir.join("map.json"), MAX_META_BYTES)?;
    let meta: MapMeta = serde_json::from_slice(&bytes).context("parse map.json")?;
    meta.validate()?;
    Ok(meta)
}

pub fn read_info(dir: impl AsRef<Path>) -> Result<MapInfo> {
    Ok(read_meta(dir.as_ref())?.info())
}

/// Validate and expand at most the declared number of cells plus one probe byte.
/// The decoder window and compressed input are bounded separately.
pub fn load_map(dir: impl AsRef<Path>) -> Result<(MapMeta, World)> {
    let dir = dir.as_ref();
    let meta = read_meta(dir)?;
    let n = meta.validate()?;
    let bytes = read_bounded(
        &dir.join("terrain.bin"),
        zstd::zstd_safe::compress_bound(n) as u64,
    )?;
    let mut decoder = zstd::stream::read::Decoder::with_buffer(bytes.as_slice())
        .context("open terrain.bin zstd")?;
    decoder
        .window_log_max(27)
        .context("bound terrain.bin window")?;
    let mut raw = Vec::new();
    decoder
        .take(n as u64 + 1)
        .read_to_end(&mut raw)
        .context("decompress terrain.bin")?;
    ensure!(
        raw.len() == n,
        "terrain.bin decompressed size {} differs from declared {n}",
        raw.len()
    );
    let mut materials = Vec::with_capacity(n);
    for code in raw {
        let material = Material::ALL
            .iter()
            .copied()
            .find(|&m| m as u8 == code)
            .with_context(|| format!("unknown terrain material code {code}"))?;
        materials.push(material);
    }
    let (blob, terrain) = digests(&meta, &bytes);
    ensure!(
        blob == meta.terrain_bin_digest,
        "terrain.bin digest mismatch"
    );
    ensure!(
        terrain == meta.terrain_digest,
        "terrain shape digest mismatch"
    );
    let mut world = World::from_terrain(meta.resolved_config.clone(), materials)?;
    let d = &meta.declarations;
    world.outlet_cell = d.outlet;
    world.outlet_open = d.outlet_open;
    world.spring_cell = d.spring;
    world.lake_drain = d.lake_drain.clone();
    world.lake_datum_y = d.lake_datum_y;
    Ok((meta, world))
}

struct OwnedDir(PathBuf);
impl Drop for OwnedDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

/// Stage a complete directory beside the destination, then replace it. A sibling
/// lock serializes writers; failed installs restore the previous map. No water
/// state or derived caches are saved. thumb_png, when present, is copied verbatim.
pub fn save_map(
    dir: impl AsRef<Path>,
    world: &World,
    meta: &MapMeta,
    thumb_png: Option<&[u8]>,
) -> Result<()> {
    let dir = dir.as_ref();
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = dir
        .file_name()
        .context("map directory needs a name")?
        .to_string_lossy();
    fs::create_dir_all(parent)?;
    let lock_path = parent.join(format!(".{name}.map-lock"));
    fs::create_dir(&lock_path).context("map save already in progress (sibling map-lock)")?;
    let _lock = OwnedDir(lock_path);
    if let Ok(entry) = fs::symlink_metadata(dir) {
        ensure!(
            entry.is_dir() && !entry.file_type().is_symlink(),
            "map destination must be a directory, not a symlink or file"
        );
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let stage_path = parent.join(format!(".{name}.stage-{}-{id}", std::process::id()));
    let old_path = parent.join(format!(".{name}.previous-{}-{id}", std::process::id()));
    ensure!(!old_path.exists(), "map replacement path already exists");
    fs::create_dir(&stage_path)?;
    let stage = OwnedDir(stage_path);
    terrain_cells(
        world.config().width,
        world.config().height,
        world.config().depth,
    )?;
    let bytes = crate::savefile::compress(bytemuck::cast_slice(world.view().material));
    let mut saved = MapMeta::new(&meta.name, world);
    saved.format = meta.format;
    saved.required_capabilities = meta.required_capabilities.clone();
    saved.provenance = meta.provenance.clone();
    saved.water_intent = meta.water_intent.clone();
    saved.population_intent = meta.population_intent.clone();
    saved.water_digest = meta.water_digest.clone();
    saved.population_digest = meta.population_digest.clone();
    saved.validate()?;
    (saved.terrain_bin_digest, saved.terrain_digest) = digests(&saved, &bytes);
    let json = serde_json::to_vec_pretty(&saved)?;
    // Also refuse non-finite resolved inputs that JSON would encode as null.
    let _: MapMeta =
        serde_json::from_slice(&json).context("map inputs must be finite JSON values")?;
    ensure!(
        json.len() as u64 <= MAX_META_BYTES,
        "map.json exceeds metadata limit"
    );
    write_synced(&stage.0.join("map.json"), &json)?;
    write_synced(&stage.0.join("terrain.bin"), &bytes)?;
    if let Some(thumb) = thumb_png {
        write_synced(&stage.0.join("thumb.png"), thumb)?;
    }
    File::open(&stage.0)?.sync_all()?;
    let had_old = dir.exists();
    if had_old {
        fs::rename(dir, &old_path).context("stage previous map")?;
    }
    if let Err(err) = fs::rename(&stage.0, dir) {
        if had_old {
            fs::rename(&old_path, dir).context("restore previous map after failed install")?;
        }
        return Err(err).context("install staged map");
    }
    File::open(parent)?.sync_all()?;
    if had_old {
        fs::remove_dir_all(&old_path).context("remove replaced map")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
