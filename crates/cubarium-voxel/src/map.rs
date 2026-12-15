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

pub mod digest;

pub const FORMAT: u32 = 1;
const ENCODING: &str = "zstd-u8-v1";
/// Required capability of a map that carries [`MapMeta::water_intent`].
pub const WATER_INTENT_CAPABILITY: &str = "water-intent-v1";
/// Required capability of a map that carries [`MapMeta::population_intent`] (MAP-LIFE).
pub const POPULATION_INTENT_CAPABILITY: &str = "population-intent-v1";
/// Automatic founding around fixed authored entries.
pub const POPULATION_AROUND_CAPABILITY: &str = "population-around-v1";
/// `water.bin`'s encoding ([`WaterBin::encoding`]).
pub const WATER_BIN_ENCODING: &str = "postcard-zstd-water-v1";
const WATER_BIN: &str = "water.bin";
/// `water.bin`'s content schema ([`WaterState`]): 4 since WET-BREAK added
/// `Ledger::core_returned`; 3 since DRY-SOIL added `Ledger::soil_evaporation_out` and DRY-AIR
/// `Ledger::core_drawn` (one bump for both, on one branch); 2 since RAIN-SPELLS added the spell
/// machine's state to `Weather`. Schema 3 wrote `Ledger` without the return ([`LedgerV3`],
/// [`WaterStateV3`]); schema 2 wrote it as it was before DRY-SOIL
/// ([`crate::snapshot::v29::LedgerV29`], [`WaterStateV2`]); schema 1 wrote `Weather` as it was
/// before that too ([`crate::snapshot::v29::WeatherV29`], [`WaterStateV1`]). All still read.
const WATER_STATE_SCHEMA: u32 = 4;
const WATER_DIGEST_PREFIX: &[u8] = b"cubarium-map-water-v1\0";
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
    /// The declarations a world carries now.
    pub fn of(world: &World) -> Self {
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

/// **Authored water** (map editor 2 contract §4): the editor's hose and drain, net per
/// cell, signed, sorted by cell. Replayed after W by [`apply_authored`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authored {
    /// The sum of every pour, m³.
    pub net_m3: f64,
    pub pours: Vec<Pour>,
}

/// One cell's net authored water, m³ (negative: drained).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pour {
    pub cell: [u32; 3],
    pub m3: f64,
}

impl Authored {
    /// Book `m3` (signed) at `cell`, keeping the pours net per cell and sorted.
    pub fn add(&mut self, cell: [u32; 3], m3: f64) {
        if !m3.is_finite() || m3 == 0.0 {
            return;
        }
        self.net_m3 += m3;
        match self.pours.binary_search_by(|p| p.cell.cmp(&cell)) {
            Ok(k) => {
                self.pours[k].m3 += m3;
                if self.pours[k].m3 == 0.0 {
                    self.pours.remove(k);
                }
            }
            Err(k) => self.pours.insert(k, Pour { cell, m3 }),
        }
    }

    fn validate(&self, c: &Config) -> Result<()> {
        ensure!(self.net_m3.is_finite(), "water_intent: net_m3 is not finite");
        let mut sum = 0.0;
        for (k, p) in self.pours.iter().enumerate() {
            let [x, y, z] = p.cell;
            ensure!(
                x < c.width && y < c.height && z < c.depth,
                "water_intent: pour cell ({x}, {y}, {z}) is outside map dimensions"
            );
            ensure!(p.m3.is_finite(), "water_intent: pour at ({x}, {y}, {z}) is not finite");
            ensure!(
                k == 0 || self.pours[k - 1].cell < p.cell,
                "water_intent: pours are not net per cell and sorted by cell"
            );
            sum += p.m3;
        }
        ensure!(
            (sum - self.net_m3).abs() <= 1e-9 * sum.abs().max(1.0),
            "water_intent: net_m3 {} differs from its pours' sum {sum}",
            self.net_m3
        );
        Ok(())
    }
}

/// **Water intent** (`map.json`'s `water_intent`): whether the map's water was prepared,
/// and the authored water. Every other water input stays in `resolved_config` and
/// `declarations`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaterIntent {
    pub version: u32,
    pub prepared: bool,
    pub authored: Authored,
}

impl Default for WaterIntent {
    fn default() -> Self {
        Self {
            version: 1,
            prepared: false,
            authored: Authored::default(),
        }
    }
}

/// `map.json`'s record of `water.bin`, the map's live water. Keyed by `T#` and `W#`: a
/// file whose keys or digest no longer match is ignored ([`load_water`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaterBin {
    pub encoding: String,
    /// SHA-256 of the file.
    pub digest: String,
    pub terrain_digest: String,
    pub water_digest: String,
    pub tick: u64,
}

/// A 1a map wrote `null`, and a hand-made one may hold `{}`: both are no intent.
fn de_water_intent<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<WaterIntent>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    match v {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Object(o)) if o.is_empty() => Ok(None),
        Some(v) => serde_json::from_value(v)
            .map(Some)
            .map_err(|e| serde::de::Error::custom(format!("water_intent: {e}"))),
    }
}

/// Named map fields. The resolved config carries material properties, climate,
/// water inputs and raised-lake declarations; it needs no external config path.
/// Water intent is typed ([`WaterIntent`]); population intent is MAP-LIFE's schema,
/// kept here as JSON.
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
    #[serde(default, deserialize_with = "de_water_intent")]
    pub water_intent: Option<WaterIntent>,
    #[serde(default)]
    pub population_intent: Option<serde_json::Value>,
    /// The map's live water, when it was saved with any ([`save_map`]'s `water`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub water_bin: Option<WaterBin>,
    /// SHA-256 of the exact compressed terrain.bin bytes.
    pub terrain_bin_digest: String,
    /// T revision: SHA-256 of shape fields and the compressed terrain.bin bytes.
    pub terrain_digest: String,
    #[serde(default)]
    pub water_digest: Option<String>,
    #[serde(default)]
    pub population_digest: Option<String>,
    /// Verified document identity and the typed inputs it decoded to. Callers leave this
    /// alone: serde defaults are not edits. Skipped by serde; rebuilt on map load.
    #[serde(skip)]
    #[doc(hidden)]
    pub water_identity: Option<WaterIdentity>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WaterIdentity {
    typed: String,
    stored: String,
    inputs: serde_json::Value,
    timber_before_defaults: Option<crate::MaterialProps>,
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
            water_bin: None,
            terrain_bin_digest: String::new(),
            terrain_digest: String::new(),
            water_digest: None,
            population_digest: None,
            water_identity: None,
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
                [ENCODING, WATER_INTENT_CAPABILITY, POPULATION_INTENT_CAPABILITY, POPULATION_AROUND_CAPABILITY]
                    .contains(&name.as_str()),
                "unsupported required map capability: {name}"
            );
        }
        for (cap, present) in [
            (WATER_INTENT_CAPABILITY, self.water_intent.is_some()),
            (POPULATION_INTENT_CAPABILITY, self.population_intent.is_some()),
        ] {
            ensure!(
                self.required_capabilities.iter().any(|c| c == cap) == present,
                "required capability {cap} must be listed exactly when its intent is present"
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
        if let Some(intent) = &self.water_intent {
            ensure!(
                intent.version == 1,
                "unsupported water_intent version {}",
                intent.version
            );
            intent.authored.validate(c)?;
        }
        ensure!(
            self.water_digest == self.water_key(),
            "water_digest does not match the map's water inputs"
        );
        ensure!(
            self.population_intent.is_some() || self.population_digest.is_none(),
            "population_digest without population_intent"
        );
        if let Some(bin) = &self.water_bin {
            ensure!(
                bin.encoding == WATER_BIN_ENCODING,
                "unsupported water.bin encoding: {}",
                bin.encoding
            );
        }
        Ok(n)
    }

    /// **`W#`**: the stored JSON water inputs, with recursively sorted object keys.
    /// A loaded map keeps its verified identity until its typed inputs really change.
    /// Ticks do not change these inputs.
    pub fn water_key(&self) -> Option<String> {
        let typed = self.typed_water_key()?;
        if let Some(identity) = &self.water_identity
            && identity.typed == typed
        {
            return Some(identity.stored.clone());
        }
        Some(typed)
    }

    fn typed_water_inputs(&self) -> Option<serde_json::Value> {
        let intent = self.water_intent.as_ref()?;
        let mut config = serde_json::to_value(&self.resolved_config).expect("config serialises");
        // Preserve checkpoint 1a readability. This is also the config save_map writes.
        if self.resolved_config.map_editor.is_default() {
            config
                .as_object_mut()
                .expect("config is an object")
                .remove("map_editor");
        }
        Some(serde_json::json!([config, self.declarations, intent]))
    }

    fn typed_water_key(&self) -> Option<String> {
        Some(digest::canonical(
            WATER_DIGEST_PREFIX,
            &self.typed_water_inputs()?,
        ))
    }

    /// Preserve a loaded writer's field set until an edit changes its typed inputs.
    fn water_document_inputs(&self) -> Option<serde_json::Value> {
        let typed = self.typed_water_key()?;
        let mut inputs = match &self.water_identity {
            Some(identity) if identity.typed == typed => identity.inputs.clone(),
            _ => self.typed_water_inputs()?,
        };
        if self.resolved_config.map_editor.is_default() {
            inputs[0].as_object_mut().expect("config is an object").remove("map_editor");
        }
        Some(inputs)
    }

    fn verify_water_document(&mut self, doc: &serde_json::Value) -> Result<()> {
        let Some(intent) = &self.water_intent else {
            return Ok(());
        };
        let raw = serde_json::json!([
            doc["resolved_config"],
            doc.get("declarations")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({})),
            doc["water_intent"]
        ]);
        let want = self
            .water_digest
            .as_deref()
            .context("water_digest missing for water inputs")?;
        let typed = (&self.resolved_config, &self.declarations, intent);
        let mut valid = digest::canonical(WATER_DIGEST_PREFIX, &raw) == want
            || digest::legacy_matches(WATER_DIGEST_PREFIX, &typed, &raw, want);
        if !valid && doc["resolved_config"].get("map_editor").is_none() {
            // Legacy writers hashed this section even when save_map omitted it. Freeze
            // the two historical field sets, so future defaulted fields stay excluded.
            let defaults = crate::config::MapEditor::default();
            let mut legacy = raw.clone();
            legacy[0]["map_editor"] = serde_json::json!({
                "hose_m3_s": defaults.hose_m3_s,
                "books_refresh_ms": defaults.books_refresh_ms
            });
            valid = digest::legacy_matches(WATER_DIGEST_PREFIX, &typed, &legacy, want);
            legacy[0]["map_editor"]["hose_reach_m"] = defaults.hose_reach_m.into();
            valid |= digest::legacy_matches(WATER_DIGEST_PREFIX, &typed, &legacy, want);
        }
        ensure!(valid, "water_digest does not match the map's water inputs");
        self.water_identity = Some(WaterIdentity {
            typed: self.typed_water_key().expect("water intent is present"),
            stored: want.to_owned(),
            inputs: raw,
            timber_before_defaults: None,
        });
        Ok(())
    }

    /// **A map takes new defaults as a save does** (SAVE-DEFAULTS; the owner, 2026-11-30: "yes
    /// editor maps take new defaults too"): every knob of `resolved_config` at a retired
    /// default of its row takes the current one, by the saves' own rule
    /// ([`crate::savedoc::take_new_defaults`] over `Config::default()`, as a world snapshot's
    /// decode reads it); a value that was never a default is the author's and stays. Returns
    /// the knobs moved, in tree order. Every map load calls it ([`load_meta`], [`load_map`]).
    ///
    /// The map stays whole. A knob with retired defaults is one a running world takes changed
    /// ([`crate::World::loaded_knob_admitted`]): never a shape field, a declaration or an input
    /// the editor marks stale, so `T#` is untouched. A verified document keeps its stored `W#`
    /// for its moved inputs, so the `water.bin` keyed by it still loads (its water kept, as a
    /// save's water is kept under its new defaults); the inputs the next [`save_map`] writes are
    /// the document's own, with the moved values changed, and that save keys its `W#` and its
    /// `water.bin` anew. The map's files are not written here.
    pub fn take_new_defaults(&mut self) -> Result<Vec<crate::savedoc::Moved>> {
        let (mut config, mut moved) = crate::savedoc::take_new_defaults(
            self.resolved_config.clone(),
            &Config::default(),
            crate::registry::world(),
        )
        .context("map resolved_config")?;
        config.keep_timber_field_capacity_for_custom_wilting(&self.resolved_config, &mut moved);
        if moved.is_empty() {
            return Ok(moved);
        }
        let was_key = self.typed_water_key();
        let was = self.typed_water_inputs();
        let timber_before = self.resolved_config.materials.timber_wall;
        self.resolved_config = config;
        let now = self.typed_water_inputs();
        if let (Some(identity), Some(was_key), Some(was), Some(now)) =
            (self.water_identity.as_mut(), was_key, was, now)
            && identity.typed == was_key
        {
            // The identity stood for the document's inputs; it now stands for the moved ones.
            if !patch_changed(&mut identity.inputs[0], &was[0], &now[0]) {
                identity.inputs[0] = now[0].clone();
            }
            identity.typed = digest::canonical(WATER_DIGEST_PREFIX, &now);
            if timber_before != self.resolved_config.materials.timber_wall {
                identity.timber_before_defaults.get_or_insert(timber_before);
            }
        }
        Ok(moved)
    }

    fn population_around(&self) -> bool {
        self.population_intent.as_ref().is_some_and(|v| v["mode"] == "automatic" &&
            ["plants", "animals", "dens", "cover", "extras"].iter().any(|k| v[*k].as_array().is_some_and(|a| !a.is_empty())))
    }

    /// Recompute capabilities and `W#`, preserving unrelated required capabilities.
    pub fn refresh_keys(&mut self) {
        self.required_capabilities
            .retain(|c| c != WATER_INTENT_CAPABILITY && c != POPULATION_INTENT_CAPABILITY && c != POPULATION_AROUND_CAPABILITY);
        if self.water_intent.is_some() {
            self.required_capabilities.push(WATER_INTENT_CAPABILITY.into());
        }
        if self.population_intent.is_some() {
            self.required_capabilities
                .push(POPULATION_INTENT_CAPABILITY.into());
        }
        if self.population_around() { self.required_capabilities.push(POPULATION_AROUND_CAPABILITY.into()); }
        self.water_digest = self.water_key();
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

/// Write into `raw` (a document's own JSON) every leaf where the typed `old` and `new`
/// differ, keeping the document's field set; false when `raw` lacks one of those paths.
fn patch_changed(raw: &mut serde_json::Value, old: &serde_json::Value, new: &serde_json::Value) -> bool {
    use serde_json::Value;
    if old == new {
        return true;
    }
    match (old, new) {
        (Value::Object(o), Value::Object(n)) if o.len() == n.len() => n.iter().all(|(k, nv)| {
            o.get(k).is_some_and(|ov| ov == nv || raw.get_mut(k).is_some_and(|r| patch_changed(r, ov, nv)))
        }),
        (Value::Array(o), Value::Array(n)) if o.len() == n.len() => o
            .iter()
            .zip(n)
            .enumerate()
            .all(|(i, (ov, nv))| ov == nv || raw.get_mut(i).is_some_and(|r| patch_changed(r, ov, nv))),
        (Value::Object(_) | Value::Array(_), _) | (_, Value::Object(_) | Value::Array(_)) => false,
        _ => {
            *raw = new.clone();
            true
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
    let doc: serde_json::Value = serde_json::from_slice(&bytes).context("parse map.json")?;
    let mut meta: MapMeta = serde_json::from_value(doc.clone()).context("parse map.json")?;
    meta.verify_water_document(&doc)?;
    meta.validate()?;
    Ok(meta)
}

/// [`read_meta`] with the map's retired defaults taken ([`MapMeta::take_new_defaults`]),
/// each move said on stderr as a save's is, and the document checked whole again.
fn read_current(dir: &Path) -> Result<MapMeta> {
    let mut meta = read_meta(dir)?;
    let moved = meta.take_new_defaults()?;
    if !moved.is_empty() {
        crate::savedoc::note_moved(&format!("map \"{}\"", meta.name), &moved);
        meta.validate().context("the map with its new defaults")?;
    }
    Ok(meta)
}

/// The validated `map.json` alone (no terrain read), with its new defaults.
pub fn load_meta(dir: impl AsRef<Path>) -> Result<MapMeta> {
    read_current(dir.as_ref())
}

/// The listing's record: shape, name, provenance and `T#`, no settings, so the document is
/// read as written.
pub fn read_info(dir: impl AsRef<Path>) -> Result<MapInfo> {
    Ok(read_meta(dir.as_ref())?.info())
}

/// Validate and expand at most the declared number of cells plus one probe byte.
/// The decoder window and compressed input are bounded separately. The world and the
/// returned document carry the map's new defaults ([`MapMeta::take_new_defaults`]).
pub fn load_map(dir: impl AsRef<Path>) -> Result<(MapMeta, World)> {
    let dir = dir.as_ref();
    let meta = read_current(dir)?;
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
/// lock serializes writers; failed installs restore the previous map. thumb_png, when
/// present, is copied verbatim.
///
/// The material comes from `terrain`; the resolved inputs, declarations and intent from
/// `meta` (a stale input lives in the document until Rebuild), validated against the
/// terrain's shape, with the capabilities and `W#` recomputed ([`MapMeta::refresh_keys`]).
/// With `water`, its live water is written to `water.bin`, keyed by `T#` and `W#`; it
/// needs water intent and the terrain's material.
pub fn save_map(
    dir: impl AsRef<Path>,
    terrain: &World,
    meta: &MapMeta,
    thumb_png: Option<&[u8]>,
    water: Option<&World>,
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
    let tc = terrain.config();
    terrain_cells(tc.width, tc.height, tc.depth)?;
    let bytes = crate::savefile::compress(bytemuck::cast_slice(terrain.view().material));
    let mut saved = meta.clone();
    saved.width = tc.width;
    saved.height = tc.height;
    saved.depth = tc.depth;
    saved.voxel_m = tc.voxel_m;
    saved.topology = tc.topology;
    saved.material_encoding = ENCODING.into();
    saved.axis_order = AXIS_ORDER.into();
    saved.water_bin = None;
    // Keep the stored field set when nothing was edited. Upgrade legacy hashes to the
    // canonical algorithm over those exact fields; water.bin below receives the same key.
    saved.water_identity = saved.water_document_inputs().map(|inputs| WaterIdentity {
        typed: saved.typed_water_key().expect("water intent is present"),
        stored: digest::canonical(WATER_DIGEST_PREFIX, &inputs),
        inputs,
        timber_before_defaults: None,
    });
    saved.refresh_keys();
    saved.population_digest = saved.population_intent.as_ref().map(digest::population);
    saved.validate()?;
    (saved.terrain_bin_digest, saved.terrain_digest) = digests(&saved, &bytes);
    let water_bytes = match water {
        Some(wet) => {
            ensure!(
                std::sync::Arc::ptr_eq(&wet.material, &terrain.material)
                    || wet.material == terrain.material,
                "water.bin's world has other terrain than the map"
            );
            let water_digest = saved
                .water_digest
                .clone()
                .context("water.bin needs water intent")?;
            let state = encode_water(wet)?;
            saved.water_bin = Some(WaterBin {
                encoding: WATER_BIN_ENCODING.into(),
                digest: format!("{:x}", Sha256::digest(&state)),
                terrain_digest: saved.terrain_digest.clone(),
                water_digest,
                tick: wet.tick,
            });
            Some(state)
        }
        None => None,
    };
    let mut doc = serde_json::to_value(&saved)?;
    if let Some(identity) = &saved.water_identity {
        doc["resolved_config"] = identity.inputs[0].clone();
        doc["declarations"] = identity.inputs[1].clone();
        doc["water_intent"] = identity.inputs[2].clone();
    }
    // A config section newer than checkpoint 1a is left out at its default, so a 1a reader
    // (whose `Config` refuses unknown fields) still reads a dry, lifeless map. W# was
    // computed over the same omission by water_document_inputs, before water.bin was keyed.
    if saved.resolved_config.map_editor.is_default()
        && let Some(c) = doc.get_mut("resolved_config").and_then(|c| c.as_object_mut())
    {
        c.remove("map_editor");
    }
    let json = serde_json::to_vec_pretty(&doc)?;
    // Also refuse non-finite resolved inputs that JSON would encode as null.
    let _: MapMeta =
        serde_json::from_slice(&json).context("map inputs must be finite JSON values")?;
    ensure!(
        json.len() as u64 <= MAX_META_BYTES,
        "map.json exceeds metadata limit"
    );
    write_synced(&stage.0.join("map.json"), &json)?;
    write_synced(&stage.0.join("terrain.bin"), &bytes)?;
    if let Some(state) = &water_bytes {
        write_synced(&stage.0.join(WATER_BIN), state)?;
    }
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

/// `water.bin`'s content, borrowed for writing.
#[derive(Serialize)]
struct WaterStateRef<'a> {
    schema: u32,
    /// Free water, sparse: `(cell index, fraction of the voxel)`.
    free: Vec<(u32, f64)>,
    soil: &'a crate::soil::Soil,
    pipe_flow: &'a crate::water::PipeFlow,
    aquifer_m3: f64,
    reservoir_m3: f64,
    atmosphere_m3: f64,
    cloud_m3: f64,
    outlet_open: bool,
    weather: &'a crate::weather::Weather,
    ledger: &'a crate::Ledger,
    tick: u64,
}

/// `water.bin`'s content, read back.
#[derive(Deserialize)]
struct WaterState {
    /// Read first, alone, to pick the layout ([`load_water_why`]).
    _schema: u32,
    free: Vec<(u32, f64)>,
    soil: crate::soil::Soil,
    pipe_flow: crate::water::PipeFlow,
    aquifer_m3: f64,
    reservoir_m3: f64,
    atmosphere_m3: f64,
    cloud_m3: f64,
    outlet_open: bool,
    weather: crate::weather::Weather,
    ledger: crate::Ledger,
    tick: u64,
}

/// `Ledger` as `water.bin` schema 3 wrote it, field for field: schema 29's ledger, then
/// DRY-SOIL's soil term and DRY-AIR's draw, before WET-BREAK's `Ledger::core_returned` (read
/// as 0). Postcard writes a struct's fields one after another with no framing, so the nested
/// [`crate::snapshot::v29::LedgerV29`] reads the same bytes as its fields written inline.
#[derive(Deserialize)]
struct LedgerV3 {
    v29: crate::snapshot::v29::LedgerV29,
    soil_evaporation_out: f64,
    core_drawn: f64,
}

impl From<LedgerV3> for crate::Ledger {
    fn from(v: LedgerV3) -> crate::Ledger {
        crate::Ledger { soil_evaporation_out: v.soil_evaporation_out, core_drawn: v.core_drawn, ..crate::Ledger::from(v.v29) }
    }
}

/// `water.bin` at schema 3, read back: [`WaterState`] with the ledger as it was written before
/// WET-BREAK's return ([`LedgerV3`]). Never written now.
#[derive(Deserialize)]
struct WaterStateV3 {
    _schema: u32,
    free: Vec<(u32, f64)>,
    soil: crate::soil::Soil,
    pipe_flow: crate::water::PipeFlow,
    aquifer_m3: f64,
    reservoir_m3: f64,
    atmosphere_m3: f64,
    cloud_m3: f64,
    outlet_open: bool,
    weather: crate::weather::Weather,
    ledger: LedgerV3,
    tick: u64,
}

impl From<WaterStateV3> for WaterState {
    fn from(v: WaterStateV3) -> WaterState {
        WaterState {
            _schema: v._schema,
            free: v.free,
            soil: v.soil,
            pipe_flow: v.pipe_flow,
            aquifer_m3: v.aquifer_m3,
            reservoir_m3: v.reservoir_m3,
            atmosphere_m3: v.atmosphere_m3,
            cloud_m3: v.cloud_m3,
            outlet_open: v.outlet_open,
            weather: v.weather,
            ledger: v.ledger.into(),
            tick: v.tick,
        }
    }
}

/// `water.bin` at schema 1, read back: [`WaterState`] with the weather as it was written before
/// the spell machine (positional, so a field added to `Weather` moves every byte after it).
/// Never written now.
#[derive(Deserialize)]
struct WaterStateV1 {
    _schema: u32,
    free: Vec<(u32, f64)>,
    soil: crate::soil::Soil,
    pipe_flow: crate::water::PipeFlow,
    aquifer_m3: f64,
    reservoir_m3: f64,
    atmosphere_m3: f64,
    cloud_m3: f64,
    outlet_open: bool,
    weather: crate::snapshot::v29::WeatherV29,
    ledger: crate::snapshot::v29::LedgerV29,
    tick: u64,
}

/// `water.bin` at schema 2, read back: [`WaterState`] with the ledger as it was written before
/// DRY-SOIL's soil evaporation term and DRY-AIR's draw (positional, so a field added to `Ledger` moves every byte
/// after it). Never written now.
#[derive(Deserialize)]
struct WaterStateV2 {
    _schema: u32,
    free: Vec<(u32, f64)>,
    soil: crate::soil::Soil,
    pipe_flow: crate::water::PipeFlow,
    aquifer_m3: f64,
    reservoir_m3: f64,
    atmosphere_m3: f64,
    cloud_m3: f64,
    outlet_open: bool,
    weather: crate::weather::Weather,
    ledger: crate::snapshot::v29::LedgerV29,
    tick: u64,
}

impl From<WaterStateV2> for WaterState {
    fn from(v: WaterStateV2) -> WaterState {
        WaterState {
            _schema: v._schema,
            free: v.free,
            soil: v.soil,
            pipe_flow: v.pipe_flow,
            aquifer_m3: v.aquifer_m3,
            reservoir_m3: v.reservoir_m3,
            atmosphere_m3: v.atmosphere_m3,
            cloud_m3: v.cloud_m3,
            outlet_open: v.outlet_open,
            weather: v.weather,
            ledger: v.ledger.into(),
            tick: v.tick,
        }
    }
}

impl From<WaterStateV1> for WaterState {
    fn from(v: WaterStateV1) -> WaterState {
        WaterState {
            _schema: v._schema,
            free: v.free,
            soil: v.soil,
            pipe_flow: v.pipe_flow,
            aquifer_m3: v.aquifer_m3,
            reservoir_m3: v.reservoir_m3,
            atmosphere_m3: v.atmosphere_m3,
            cloud_m3: v.cloud_m3,
            outlet_open: v.outlet_open,
            weather: v.weather.into(),
            ledger: v.ledger.into(),
            tick: v.tick,
        }
    }
}

fn encode_water(w: &World) -> Result<Vec<u8>> {
    let free = w
        .free
        .iter()
        .enumerate()
        .filter(|(_, f)| **f != 0.0)
        .map(|(i, f)| (i as u32, *f))
        .collect();
    let state = WaterStateRef {
        schema: WATER_STATE_SCHEMA,
        free,
        soil: &w.soil,
        pipe_flow: &w.pipe_flow,
        aquifer_m3: w.aquifer_m3,
        reservoir_m3: w.reservoir_m3,
        atmosphere_m3: w.atmosphere_m3,
        cloud_m3: w.cloud_m3,
        outlet_open: w.outlet_open,
        weather: &w.weather,
        ledger: &w.ledger,
        tick: w.tick,
    };
    let raw = postcard::to_stdvec(&state).context("encode water.bin")?;
    Ok(crate::savefile::compress(&raw))
}

/// **The map's live water** (`water.bin`) on `terrain`, the dry world [`load_map`] returned
/// for `meta`. `None` — and W is rebuilt from intent — when the map has no `water.bin`, or
/// its digest, either key (`T#`, `W#`) or its decoding does not match; never an error for
/// those. The reason is the `Err` of [`load_water_why`].
pub fn load_water(dir: impl AsRef<Path>, meta: &MapMeta, terrain: &World) -> Result<Option<World>> {
    Ok(load_water_why(dir, meta, terrain).ok().flatten())
}

/// [`load_water`], with the reason a present `water.bin` was ignored.
pub fn load_water_why(
    dir: impl AsRef<Path>,
    meta: &MapMeta,
    terrain: &World,
) -> Result<Option<World>> {
    let Some(bin) = &meta.water_bin else {
        return Ok(None);
    };
    ensure!(
        bin.encoding == WATER_BIN_ENCODING,
        "water.bin encoding {} is not {WATER_BIN_ENCODING}",
        bin.encoding
    );
    ensure!(
        bin.terrain_digest == meta.terrain_digest,
        "water.bin was saved on other terrain"
    );
    ensure!(
        Some(bin.water_digest.as_str()) == meta.water_key().as_deref(),
        "water.bin was saved for other water inputs"
    );
    let n = terrain.config().cells();
    // Reader resource bounds: a cell's free water and soil are a few words each.
    let limit = (n as u64).saturating_mul(64).saturating_add(64 << 20);
    let bytes = read_bounded(&dir.as_ref().join(WATER_BIN), limit)?;
    ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == bin.digest,
        "water.bin digest mismatch"
    );
    let mut decoder = zstd::stream::read::Decoder::with_buffer(bytes.as_slice())
        .context("open water.bin zstd")?;
    decoder
        .window_log_max(27)
        .context("bound water.bin window")?;
    let mut raw = Vec::new();
    decoder
        .take(limit + 1)
        .read_to_end(&mut raw)
        .context("decompress water.bin")?;
    ensure!(
        raw.len() as u64 <= limit,
        "water.bin exceeds its size limit"
    );
    // The schema is the content's first field: read it, then the content as that schema wrote it.
    let (schema, _) = postcard::take_from_bytes::<u32>(&raw).context("decode water.bin")?;
    let state: WaterState = match schema {
        WATER_STATE_SCHEMA => postcard::from_bytes(&raw).context("decode water.bin")?,
        3 => postcard::from_bytes::<WaterStateV3>(&raw)
            .context("decode water.bin (schema 3)")?
            .into(),
        2 => postcard::from_bytes::<WaterStateV2>(&raw)
            .context("decode water.bin (schema 2)")?
            .into(),
        1 => postcard::from_bytes::<WaterStateV1>(&raw)
            .context("decode water.bin (schema 1)")?
            .into(),
        other => anyhow::bail!("water.bin schema {other}"),
    };
    let mut w = terrain.clone();
    w.free.replace(vec![0.0; n]);
    for (i, f) in state.free {
        let i = i as usize;
        ensure!(
            i < n && f.is_finite() && f > 0.0 && !w.material[i].is_solid(),
            "water.bin holds free water outside the void"
        );
        w.free.set(i, f);
    }
    w.soil = state.soil;
    if let Some(timber) = meta.water_identity.as_ref().and_then(|id| id.timber_before_defaults) {
        let mut before = w.config.clone();
        before.materials.timber_wall = timber;
        w.soil.retune_timber(&before, &w.config, &w.material).context("updating water.bin's timber water capacity")?;
    }
    w.pipe_flow = state.pipe_flow;
    w.aquifer_m3 = state.aquifer_m3;
    w.reservoir_m3 = state.reservoir_m3;
    w.atmosphere_m3 = state.atmosphere_m3;
    w.cloud_m3 = state.cloud_m3;
    w.outlet_open = state.outlet_open;
    w.weather = state.weather;
    w.ledger = state.ledger;
    w.tick = state.tick;
    w.rebuild_active_sets();
    Ok(Some(w))
}

/// What [`apply_authored`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AuthoredApplied {
    /// Positive pours, m³: all of it went in, into its column or the aquifer.
    pub added_m3: f64,
    /// Negative pours the aquifer covered, m³ (positive).
    pub withdrawn_m3: f64,
    /// Withdrawals the aquifer could not cover, m³: a check error.
    pub short_m3: f64,
}

/// **Replay authored water after W.** Each positive pour is an `AddWater` into its cell,
/// continuing up the same column while the cell refuses; whatever is left goes into the
/// aquifer (`ChargeAquifer`). Each negative pour is a `ChargeAquifer` withdrawal, capped by
/// the aquifer; what it could not cover is `short_m3` (positive). The total changes by
/// exactly `net_m3 + short_m3`: the uncovered part of a withdrawal never left.
pub fn apply_authored(world: &mut World, a: &Authored) -> AuthoredApplied {
    let mut out = AuthoredApplied::default();
    let height = world.config.height;
    for p in &a.pours {
        let [x, y, z] = p.cell;
        if p.m3 > 0.0 {
            let mut left = p.m3;
            let mut row = y;
            while left > 0.0 && row < height {
                left -= world.apply(crate::Command::AddWater {
                    x: i64::from(x),
                    y: row,
                    z,
                    volume_m3: left,
                });
                row += 1;
            }
            if left > 0.0 {
                world.apply(crate::Command::ChargeAquifer { volume_m3: left });
            }
            out.added_m3 += p.m3;
        } else if p.m3 < 0.0 {
            let got = -world.apply(crate::Command::ChargeAquifer { volume_m3: p.m3 });
            out.withdrawn_m3 += got;
            out.short_m3 += -p.m3 - got;
        }
    }
    out
}

/// **The dry world Rebuild prepares water on**: `world`'s terrain drained
/// ([`World::drained`]) under the document's water inputs — `resolved_config` and
/// `declarations` — which may have moved since the water was prepared. Refused by name
/// when the document's config does not fit the terrain's shape or a declaration its
/// geometry refuses.
pub fn drained_with(world: &World, meta: &MapMeta) -> Result<World> {
    let c = &meta.resolved_config;
    let wc = world.config();
    ensure!(
        (c.width, c.height, c.depth, c.voxel_m, c.topology)
            == (wc.width, wc.height, wc.depth, wc.voxel_m, wc.topology),
        "map resolved_config shape differs from the terrain"
    );
    c.validate().context("map resolved_config")?;
    meta.declarations.validate(c)?;
    let mut w = world.drained();
    w.config = c.clone();
    let d = &meta.declarations;
    w.outlet_cell = d.outlet;
    w.outlet_open = d.outlet_open;
    w.spring_cell = d.spring;
    w.lake_drain = d.lake_drain.clone();
    w.lake_datum_y = d.lake_datum_y;
    w.soil = crate::soil::Soil::build(&w.config, &w.material);
    w.weather = crate::weather::Weather::fresh(&w.config, 0, None);
    crate::raised::validate_declarations(&mut w)?;
    w.rebuild_active_sets();
    Ok(w)
}

#[cfg(test)]
mod tests;
