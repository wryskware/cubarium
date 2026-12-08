//! **Saves**: the layered snapshot (`world-N.voxel`, `flora-N.bin`, `fauna-N.bin`) that
//! `cubarium voxel --load DIR` resumes and a session loads, a small `meta.json` beside it
//! that a save-slot list reads without loading the world, and the two ways of reading a
//! directory back:
//! - [`resume`]: the ambient display's `--load`, which discards a directory of stale
//!   snapshots and founds afresh (the panel must never crash-loop on an old format);
//! - [`load_save`]: a session's load, which refuses a save from another version with a
//!   plain error and never discards anything.
//!
//! A save of a schema this build has no reader for is never read into it. The world layer
//! reads its older schema 29 through a converter ([`cubarium_voxel::snapshot::READS`]).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use cubarium_observatory::query::{self, Schemas};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use serde::{Deserialize, Serialize};

use crate::load_meter::{LoadMeter, RebuildStep};

/// The metadata file beside a save.
pub const META_FILE: &str = "meta.json";
/// [`SaveMeta::format`]: the metadata file's own layout.
pub const META_FORMAT: u32 = 1;

/// Parse the tick from a snapshot filename like `world-1730.voxel`.
pub fn parse_voxel_tick(name: &str) -> Option<u64> {
    let name = name.strip_prefix("world-")?;
    let name = name.strip_suffix(".voxel")?;
    name.parse().ok()
}

/// Prune older voxel snapshots in `dir`, keeping the newest `keep` snapshots.
pub fn prune_voxel_snapshots(dir: &Path, keep: usize) {
    let keep = keep.max(1);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut candidates: Vec<(u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if let Some(tick) = parse_voxel_tick(name) {
                candidates.push((tick, p));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let kept: Vec<u64> = candidates.iter().take(keep).map(|c| c.0).collect();
    for (_, old_path) in candidates.into_iter().skip(keep) {
        let _ = std::fs::remove_file(old_path);
    }
    // The layers go with their world: any whose world was pruned (or never landed) goes.
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for p in entries.flatten().map(|e| e.path()) {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let tick = [("flora-", ".bin"), ("fauna-", ".bin"), ("animals-", ".json")]
            .iter()
            .find_map(|(k, ext)| name.strip_prefix(k).and_then(|n| n.strip_suffix(ext)))
            .and_then(|n| n.parse::<u64>().ok());
        if tick.is_some_and(|t| !kept.contains(&t)) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// The plant and animal layers saved beside `world-N.voxel`: each layer's own
/// always-fresh envelope (the same bytes `voxel_census save=` writes as `flora.bin` and
/// `fauna.bin`).
pub fn layer_files(dir: &Path, tick: u64) -> (PathBuf, PathBuf) {
    (
        dir.join(format!("flora-{tick}.bin")),
        dir.join(format!("fauna-{tick}.bin")),
    )
}

/// The animal summary saved beside `world-N.voxel` (`animals-N.json`,
/// [`cubarium_voxel_sim::refound::AnimalSummary`]): read only by a load that re-founds animals
/// this build cannot read.
pub fn summary_file(dir: &Path, tick: u64) -> PathBuf {
    dir.join(format!("animals-{tick}.json"))
}

/// Write `bytes` to `path` through a synced `tmp-` file and a rename: whole or absent.
pub fn write_whole(dir: &Path, path: &Path, bytes: &[u8]) -> bool {
    use std::io::Write;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("snapshot");
    let tmp_file = dir.join(format!("tmp-{name}"));
    let written = std::fs::File::create(&tmp_file).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if written.is_ok() && std::fs::rename(&tmp_file, path).is_ok() {
        true
    } else {
        let _ = std::fs::remove_file(&tmp_file);
        false
    }
}

/// Atomically write a snapshot to `dir` and prune older snapshots.
///
/// The bytes reach the disk before the rename makes them the snapshot: a
/// `world-N.voxel` is replaced whole, and a crash mid-write leaves only a `tmp-` file
/// nothing reads. The containing directory is not synced after rename. The plant and
/// animal layer writes (`flora-N.bin`, `fauna-N.bin`) and the animal summary
/// (`animals-N.json`, [`summary_file`]) are attempted first; their failure does not prevent
/// the world write. `meta.json` is attempted last if the world landed.
///
/// Returns whether the world file landed.
pub fn save_voxel_snapshot(dir: &Path, world: &World, layers: Option<(&Flora, &Fauna)>) -> bool {
    let tick = world.tick();
    if let Some((flora, fauna)) = layers {
        let (flora_file, fauna_file) = layer_files(dir, tick);
        let _ = write_whole(
            dir,
            &flora_file,
            &cubarium_voxel::savefile::compress(&cubarium_voxel_flora::snapshot::encode(flora)),
        ) && write_whole(dir, &fauna_file, &cubarium_voxel::savefile::compress(&fauna.save()));
        let summary = cubarium_voxel_sim::refound::AnimalSummary::of(fauna).to_json();
        let _ = write_whole(dir, &summary_file(dir, tick), &summary);
    }
    let snap_file = dir.join(format!("world-{tick}.voxel"));
    let landed = write_whole(dir, &snap_file, &cubarium_voxel::savefile::compress(&world.save()));
    if landed {
        eprintln!("cubarium voxel: saved snapshot {}", snap_file.display());
        prune_voxel_snapshots(dir, 5);
        if let Some((flora, fauna)) = layers {
            let meta = SaveMeta::of(world, flora, fauna);
            if let Ok(json) = serde_json::to_vec_pretty(&meta) {
                let _ = write_whole(dir, &dir.join(META_FILE), &json);
            }
        }
    }
    landed
}

/// The whole world, plants and animals into `dir`, made if missing, in the layout
/// `--load DIR` resumes, with its `meta.json`. The metadata written, or why not.
pub fn save_whole(dir: &Path, world: &World, flora: &Flora, fauna: &Fauna) -> Result<SaveMeta> {
    std::fs::create_dir_all(dir).with_context(|| format!("save to {}", dir.display()))?;
    save_voxel_snapshot(dir, world, Some((flora, fauna)));
    let tick = world.tick();
    let (flora_file, fauna_file) = layer_files(dir, tick);
    let world_file = dir.join(format!("world-{tick}.voxel"));
    anyhow::ensure!(
        world_file.is_file() && flora_file.is_file() && fauna_file.is_file(),
        "save to {} failed",
        dir.display()
    );
    Ok(read_meta(dir).unwrap_or_else(|_| SaveMeta::of(world, flora, fauna)))
}

/// [`save_whole`], said on stderr: where it went, or why it did not.
pub fn save_whole_world(dir: &Path, world: &World, flora: &Flora, fauna: &Fauna) {
    match save_whole(dir, world, flora, fauna) {
        Ok(_) => eprintln!(
            "cubarium voxel: saved the whole world to {}/ — resume with `--load {}`",
            dir.display(),
            dir.display()
        ),
        Err(e) => eprintln!("cubarium voxel: {e:#}"),
    }
}

/// **What a save-slot list shows** without loading the world: written beside every whole
/// save as `meta.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaveMeta {
    /// [`META_FORMAT`].
    pub format: u32,
    /// The schemas of the three saved layers: a save whose schemas are not this build's
    /// is listed and refused, never loaded.
    pub schema: Schemas,
    pub tick: u64,
    /// The world's day (from 1) and time on its 24-hour dial.
    pub day: i64,
    pub time_of_day: String,
    /// `[width, height, depth]` in voxels, and metres per voxel.
    pub size: [u32; 3],
    pub voxel_m: f64,
    /// The landform kind and the climate preset.
    pub landform: String,
    pub climate: String,
    pub seed: u64,
    /// Living bodies per lineage, and stands per plant species, by code name, in their
    /// fixed orders (zeros included).
    pub animals: Vec<(String, u32)>,
    pub plants: Vec<(String, u32)>,
    /// When it was written, seconds since the Unix epoch.
    pub saved_unix_s: u64,
}

impl SaveMeta {
    /// The metadata of the world in hand.
    pub fn of(world: &World, flora: &Flora, fauna: &Fauna) -> SaveMeta {
        let summary = query::summary(world, "");
        let clock = query::clock(world);
        let pops = query::populations(flora, fauna);
        SaveMeta {
            format: META_FORMAT,
            schema: Schemas::current(),
            tick: world.tick(),
            day: clock.day,
            time_of_day: clock.time_of_day,
            size: [summary.width, summary.height, summary.depth],
            voxel_m: summary.voxel_m,
            landform: summary.landform,
            climate: summary.climate,
            seed: summary.seed,
            animals: pops.animals.iter().map(|a| (a.species.clone(), a.alive)).collect(),
            plants: pops.plants.iter().map(|p| (p.species.clone(), p.stands)).collect(),
            saved_unix_s: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        }
    }

    /// Whether this build can load the save it describes: this build's schemas, or for the
    /// world and the animals one its loaders read ([`cubarium_voxel::snapshot::READS`],
    /// [`cubarium_voxel_fauna::READS`]).
    pub fn loadable(&self) -> bool {
        let now = Schemas::current();
        cubarium_voxel::snapshot::reads(self.schema.world)
            && self.schema.flora == now.flora
            && cubarium_voxel_fauna::reads(self.schema.fauna)
    }

    /// Whether this build loads the save only by re-founding its animals: world and plants
    /// readable, the animal layer a schema it does not read ([`OnAnimals::Refound`]).
    pub fn refounds(&self) -> bool {
        let now = Schemas::current();
        cubarium_voxel::snapshot::reads(self.schema.world)
            && self.schema.flora == now.flora
            && !cubarium_voxel_fauna::reads(self.schema.fauna)
    }
}

/// The `meta.json` of the save in `dir`, read alone.
pub fn read_meta(dir: &Path) -> Result<SaveMeta> {
    let path = dir.join(META_FILE);
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))
}

/// One entry of a save-slot list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotInfo {
    pub path: PathBuf,
    /// The directory's name.
    pub name: String,
    pub meta: Option<SaveMeta>,
    /// Whether [`load_save`] would take it, as far as the metadata says.
    pub loadable: bool,
    /// Why not, in words, when it is not.
    pub problem: Option<String>,
    /// Loadable only with its animals re-founded ([`SaveMeta::refounds`]): the session's load
    /// takes it, putting fresh animals in.
    #[serde(default)]
    pub refound: bool,
}

/// Every save directory directly under `root`, newest metadata first, read without
/// loading any world. A save of another version is listed, marked not loadable.
pub fn list_saves(root: &Path) -> Vec<SlotInfo> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dir in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let has_world = std::fs::read_dir(&dir).is_ok_and(|mut it| {
            it.any(|e| e.is_ok_and(|e| parse_voxel_tick(&e.file_name().to_string_lossy()).is_some()))
        });
        let no_world = || (!has_world).then(|| "no world file".to_string());
        let (meta, loadable, problem, refound) = match read_meta(&dir) {
            Ok(meta) if meta.loadable() => (Some(meta), has_world, no_world(), false),
            Ok(meta) if meta.refounds() => (Some(meta), has_world, no_world(), true),
            Ok(meta) => {
                let p = other_version(&meta.schema);
                (Some(meta), false, Some(p), false)
            }
            Err(_) if has_world => (None, false, Some("no metadata (saved by an older build)".to_string()), false),
            Err(_) => continue,
        };
        out.push(SlotInfo { path: dir, name, meta, loadable, problem, refound });
    }
    out.sort_by(|a, b| {
        let t = |s: &SlotInfo| s.meta.as_ref().map_or(0, |m| m.saved_unix_s);
        t(b).cmp(&t(a)).then_with(|| a.name.cmp(&b.name))
    });
    out
}

fn other_version(found: &Schemas) -> String {
    let now = Schemas::current();
    format!(
        "made by another version of Cubarium (schemas world {} flora {} fauna {}; this build \
         reads {} {} {}); it can't be loaded",
        found.world, found.flora, found.fauna, now.world, now.flora, now.fauna
    )
}

/// Why a save did not load.
#[derive(Debug)]
pub enum LoadError {
    /// The save is a format this build no longer reads (always fresh, never migrate).
    OtherVersion { layer: &'static str, found: u32, expected: u32 },
    /// No save there.
    Missing(String),
    /// Something there, but not a whole save.
    Damaged(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::OtherVersion { layer, found, expected } => write!(
                f,
                "this save's {} {} made by another version of Cubarium ({layer} schema {found}; \
                 this build reads {expected}) and can't be read; start a fresh world",
                layer_words(layer),
                if *layer == "world" { "were" } else { "was" },
            ),
            LoadError::Missing(why) => write!(f, "no save to load: {why}"),
            LoadError::Damaged(why) => write!(f, "the save is damaged: {why}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// A saved layer in a player's words.
fn layer_words(layer: &str) -> &str {
    match layer {
        "world" => "land and water",
        "flora" => "plant layer",
        "fauna" => "animal layer",
        other => other,
    }
}

/// What a load does with an animal layer this build cannot read (another schema, or a head
/// that does not read): refuse the save as another version, or load it with the animals
/// re-founded on a fresh layer of the given config ([`cubarium_voxel_sim::refound`]).
#[derive(Clone, Copy)]
pub enum OnAnimals<'a> {
    Refuse,
    Refound(&'a cubarium_voxel_fauna::FaunaConfig),
}

/// A save read back whole.
pub struct LoadedSave {
    pub world: World,
    pub flora: Flora,
    pub fauna: Fauna,
    pub dir: PathBuf,
    pub world_file: PathBuf,
    /// What a re-founding did, when the animals were re-founded ([`OnAnimals::Refound`]).
    pub refounded: Option<cubarium_voxel_sim::refound::Refounded>,
}

/// The schema at the front of a saved plant or animal layer: a named envelope's, or the tag of
/// a positional save from before SAVE-FORMAT (refused as another version: its tags are all
/// below the named schemas).
fn schema_tag(bytes: &[u8]) -> Option<u32> {
    use cubarium_voxel::statecodec::Head;
    cubarium_voxel::statecodec::head(bytes).map(|h| match h {
        Head::Named(t) | Head::Positional(t) => t,
    })
}

/// The newest `world-N.voxel` in `dir`, by tick.
fn newest_world(dir: &Path) -> Option<(u64, PathBuf)> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            let tick = parse_voxel_tick(p.file_name()?.to_str()?)?;
            p.is_file().then_some((tick, p))
        })
        .max_by_key(|(t, _)| *t)
}

/// **A session's load**: the newest whole save in `dir`. A save from another version is
/// refused with [`LoadError::OtherVersion`]; nothing is discarded, and nothing is migrated.
///
/// A grown-world cache entry ([`is_grown_cache`]) loads too, through the colony quicks' own
/// reader; it is only ever read.
pub fn load_save(dir: &Path) -> std::result::Result<LoadedSave, LoadError> {
    load_save_metered(dir, &LoadMeter::default(), OnAnimals::Refuse)
}

/// [`load_save`], telling `meter` how far it has got (LOAD-PROGRESS): the save's files are
/// read first, in chunks, counting bytes of their total; then the terrain, the plants and
/// the animals are decoded, each a [`RebuildStep`].
///
/// `animals` says what to do with an animal layer this build cannot read. With
/// [`OnAnimals::Refound`] such a save loads its land, water and plants as saved and its
/// animals re-founded ([`cubarium_voxel_sim::refound`]) from `animals-N.json`
/// ([`summary_file`]), else `meta.json`'s counts; the report is in
/// [`LoadedSave::refounded`]. A save whose animal layer is this build's loads the same either
/// way and never opens `animals-N.json`. Nothing is written into `dir`.
pub fn load_save_metered(dir: &Path, meter: &LoadMeter, animals: OnAnimals) -> std::result::Result<LoadedSave, LoadError> {
    if !dir.is_dir() {
        return Err(LoadError::Missing(format!("{} is not a save directory", dir.display())));
    }
    if loads_as_grown(dir) {
        meter.rebuild(RebuildStep::Terrain);
        return load_grown(dir);
    }
    let now = Schemas::current();
    let refound_with = match animals {
        OnAnimals::Refuse => None,
        OnAnimals::Refound(config) => Some(config),
    };
    let meta = read_meta(dir).ok();
    if let Some(meta) = &meta {
        for (layer, found, expected) in [
            ("world", meta.schema.world, now.world),
            ("flora", meta.schema.flora, now.flora),
            ("fauna", meta.schema.fauna, now.fauna),
        ] {
            let read = match layer {
                "world" => cubarium_voxel::snapshot::reads(found),
                "fauna" => cubarium_voxel_fauna::reads(found) || refound_with.is_some(),
                _ => found == expected,
            };
            if !read {
                return Err(LoadError::OtherVersion { layer, found, expected });
            }
        }
    }
    let (tick, world_file) = newest_world(dir)
        .ok_or_else(|| LoadError::Missing(format!("no world-N.voxel in {}", dir.display())))?;
    let (flora_file, fauna_file) = layer_files(dir, tick);
    let layers = flora_file.is_file() && fauna_file.is_file();
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    meter.read_total(size(&world_file) + if layers { size(&flora_file) + size(&fauna_file) } else { 0 });
    let raw_world = read_metered(&world_file, meter)?;
    let raw_layers = if layers { Some((read_metered(&flora_file, meter)?, read_metered(&fauna_file, meter)?)) } else { None };
    // Normalize before inspecting entity schema tags; broken frames are damaged saves.
    let expand = |p: &Path, bytes: Vec<u8>| -> std::result::Result<Vec<u8>, LoadError> {
        match cubarium_voxel::savefile::decompress(&bytes)
            .map_err(|e| LoadError::Damaged(format!("{}: {e:#}", p.display())))?
        {
            std::borrow::Cow::Borrowed(_) => Ok(bytes),
            std::borrow::Cow::Owned(expanded) => Ok(expanded),
        }
    };
    meter.rebuild(RebuildStep::Terrain);
    let bytes = expand(&world_file, raw_world)?;
    let world = match World::load(&bytes) {
        Ok(w) => w,
        Err(e) => {
            return Err(match e.downcast_ref::<cubarium_voxel::SchemaMismatch>() {
                Some(m) => LoadError::OtherVersion { layer: "world", found: m.found, expected: m.expected },
                None => LoadError::Damaged(format!("{}: {e:#}", world_file.display())),
            });
        }
    };
    drop(bytes);
    let c = world.config();
    meter.set_size([c.width, c.height, c.depth]);
    let Some((raw_flora, raw_fauna)) = raw_layers else {
        return Err(LoadError::Damaged(format!(
            "the plants and animals of tick {tick} are missing from {}",
            dir.display()
        )));
    };
    meter.rebuild(RebuildStep::Plants);
    let flora_bytes = expand(&flora_file, raw_flora)?;
    if let Some(t) = schema_tag(&flora_bytes).filter(|t| *t != now.flora) {
        return Err(LoadError::OtherVersion { layer: "flora", found: t, expected: now.flora });
    }
    let fauna_bytes = expand(&fauna_file, raw_fauna)?;
    let fauna_tag = schema_tag(&fauna_bytes);
    // Re-found any head but one this build reads (another named schema, a positional file,
    // none); refuse another schema without the switch, as before. SAVE-103: a schema in
    // `cubarium_voxel_fauna::READS` loads its animals as saved.
    let refound_with = refound_with.filter(|_| !fauna_tag.is_some_and(cubarium_voxel_fauna::reads));
    if refound_with.is_none() {
        if let Some(t) = fauna_tag.filter(|t| !cubarium_voxel_fauna::reads(*t)) {
            return Err(LoadError::OtherVersion { layer: "fauna", found: t, expected: now.fauna });
        }
    }
    let mut flora = cubarium_voxel_flora::snapshot::decode_in_world(&flora_bytes, &world)
        .map_err(|e| LoadError::Damaged(format!("{}: {e:#}", flora_file.display())))?;
    meter.rebuild(RebuildStep::Animals);
    if let Some(config) = refound_with {
        let (fauna, report) = refound_animals(dir, tick, &world, &mut flora, &fauna_bytes, meta.as_ref(), config);
        return Ok(LoadedSave { world, flora, fauna, dir: dir.to_path_buf(), world_file, refounded: Some(report) });
    }
    let fauna = cubarium_voxel_sim::saved::decode_fauna_in_world(&fauna_bytes, &world)
        .map_err(|e| LoadError::Damaged(format!("{}: {e:#}", fauna_file.display())))?;
    Ok(LoadedSave { world, flora, fauna, dir: dir.to_path_buf(), world_file, refounded: None })
}

/// **Re-found the animals** of the save in `dir` at `tick` on a fresh layer of `config`: the
/// counts and places from `animals-N.json` (a missing or unreadable one, said on stderr: none),
/// else from `meta.json`'s counts; the colony read apart from `fauna_bytes` (decompressed).
/// The drivers are put back by the caller, as for any load. Reads only.
fn refound_animals(
    dir: &Path,
    tick: u64,
    world: &World,
    flora: &mut Flora,
    fauna_bytes: &[u8],
    meta: Option<&SaveMeta>,
    config: &cubarium_voxel_fauna::FaunaConfig,
) -> (Fauna, cubarium_voxel_sim::refound::Refounded) {
    use cubarium_voxel_sim::refound::{AnimalSummary, Refounding, refound};
    let path = summary_file(dir, tick);
    let summary = std::fs::read(&path).ok().and_then(|bytes| match AnimalSummary::from_json(&bytes) {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("cubarium: {}: {e}", path.display());
            None
        }
    });
    let counts = meta.map(|m| m.animals.as_slice());
    let plan = Refounding::read(fauna_bytes, summary, counts, world.tick());
    let mut fauna = Fauna::new(config.clone());
    let report = refound(world, flora, &mut fauna, plan);
    (fauna, report)
}

/// The bytes read per [`LoadMeter::read`]: small enough that a big save's bar moves often,
/// big enough that counting costs nothing.
pub(crate) const READ_CHUNK: usize = 4 << 20;

/// `p`'s bytes, read in [`READ_CHUNK`]s, each counted on `meter`.
pub(crate) fn read_metered(p: &Path, meter: &LoadMeter) -> std::result::Result<Vec<u8>, LoadError> {
    use std::io::Read;
    let damaged = |e: std::io::Error| LoadError::Damaged(format!("{}: {e}", p.display()));
    let mut file = std::fs::File::open(p).map_err(damaged)?;
    let len = file.metadata().map_err(damaged)?.len() as usize;
    let mut buf = vec![0u8; len];
    let mut at = 0;
    while at < len {
        let end = (at + READ_CHUNK).min(len);
        let n = match file.read(&mut buf[at..end]) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(damaged(e)),
        };
        if n == 0 {
            break;
        }
        at += n;
        meter.read(n as u64);
    }
    buf.truncate(at);
    // A file that grew since its length was read: the rest, uncounted.
    file.read_to_end(&mut buf).map_err(damaged)?;
    Ok(buf)
}

/// The grown world's file in a grown-world cache entry (`world.bin`, or an older entry's
/// `world.voxel`).
fn grown_world_file(dir: &Path) -> Option<PathBuf> {
    ["world.bin", "world.voxel"].into_iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// **A grown-world cache entry** (`cubarium_voxel_sim::grown`, the staged runs' layout:
/// `world.bin`, `flora.bin`, `fauna.bin`, `minute`), which the colony quicks grow once and
/// load after: colonists arrive on a live world, so a session can start from one as well.
pub fn is_grown_cache(dir: &Path) -> bool {
    grown_world_file(dir).is_some() && ["flora.bin", "fauna.bin", "minute"].iter().all(|n| dir.join(n).is_file())
}

/// Whether [`load_save`] reads `dir` as a grown-world cache: the cache's files and no save's
/// `world-N.voxel` (a save that also holds cache files is still that save, and its home).
pub fn loads_as_grown(dir: &Path) -> bool {
    newest_world(dir).is_none() && is_grown_cache(dir)
}

/// Read a grown-world cache entry with the quicks' reader ([`cubarium_voxel_sim::saved::load`],
/// no lineage on a saved policy, as they load it). Read-only: nothing is written into `dir`.
/// A load that panics is a damaged save, as the cache's own lookup treats it.
fn load_grown(dir: &Path) -> std::result::Result<LoadedSave, LoadError> {
    let world_file = grown_world_file(dir)
        .ok_or_else(|| LoadError::Missing(format!("no world.bin in {}", dir.display())))?;
    let loaded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cubarium_voxel_sim::saved::load(dir, &[])));
    match loaded {
        Ok(Ok(s)) => Ok(LoadedSave { world: s.world, flora: s.flora, fauna: s.fauna, dir: dir.to_path_buf(), world_file, refounded: None }),
        Ok(Err(why)) => Err(LoadError::Damaged(why)),
        Err(_) => Err(LoadError::Damaged(format!("{}: the load panicked", dir.display()))),
    }
}

/// The plant and animal layers saved with `world-N.voxel`, if both are there and load.
/// `None` (said on stderr when the files exist) means the caller seeds afresh.
pub fn load_layers(dir: &Path, tick: u64, world: &World) -> Option<(Flora, Fauna)> {
    let (flora_file, fauna_file) = layer_files(dir, tick);
    if !flora_file.is_file() || !fauna_file.is_file() {
        return None;
    }
    let loaded = std::fs::read(&flora_file)
        .map_err(anyhow::Error::from)
        .and_then(|b| cubarium_voxel_flora::snapshot::decode_in_world(&b, world))
        .and_then(|flora| {
            let fauna = std::fs::read(&fauna_file)
                .map_err(anyhow::Error::from)
                .and_then(|b| cubarium_voxel_sim::saved::decode_fauna_in_world(&b, world))?;
            Ok((flora, fauna))
        });
    match loaded {
        Ok(layers) => Some(layers),
        Err(e) => {
            eprintln!(
                "cubarium voxel: the plants and animals saved at tick {tick} do not load \
                 ({e:#}); seeding afresh"
            );
            None
        }
    }
}

/// A resumed world, its label, whether it was resumed, and its saved plants and animals
/// when they load.
pub type Resumed = (World, String, bool, Option<(Flora, Fauna)>);

/// **The ambient display's `--load PATH`**: resume a world file or a state directory, if
/// there is one to resume; `None` means found a new one. A directory whose every snapshot
/// is of an older format is discarded, loudly, and a fresh world founded; anything else
/// that does not load refuses by name.
pub fn resume(path: &Path) -> Result<Option<Resumed>> {
    if path.is_file() {
        let bytes =
            std::fs::read(path).with_context(|| format!("reading the world {}", path.display()))?;
        let world = World::load(&bytes).with_context(|| format!("loading {}", path.display()))?;
        let label = path.display().to_string();
        eprintln!("cubarium voxel: resumed world from {}", path.display());
        return Ok(Some((world, label, true, None)));
    } else if path.is_dir() {
        let mut candidates: Vec<(u64, std::time::SystemTime, PathBuf)> = Vec::new();
        for entry in std::fs::read_dir(path)
            .with_context(|| format!("reading state directory {}", path.display()))?
        {
            let entry = entry?;
            let p = entry.path();
            if p.is_file() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name.ends_with(".voxel") {
                    let tick = parse_voxel_tick(name).unwrap_or(0);
                    let mtime = entry
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                    candidates.push((tick, mtime, p));
                }
            }
        }
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        if !candidates.is_empty() {
            // A refusal is *stale* when the file is a perfectly good snapshot of a
            // format this build no longer speaks, and *damaged* when it is anything
            // else. Told apart by the error's own type, never by its text.
            let mut stale: Vec<(PathBuf, u32)> = Vec::new();
            for (tick, _, cand_path) in &candidates {
                match std::fs::read(cand_path) {
                    Ok(bytes) => match World::load(&bytes) {
                        Ok(world) => {
                            eprintln!(
                                "cubarium voxel: resuming {} at tick {tick}",
                                cand_path.display()
                            );
                            let label = format!("resumed from {}", cand_path.display());
                            let layers = load_layers(path, *tick, &world);
                            if let Some((flora, fauna)) = &layers {
                                eprintln!(
                                    "cubarium voxel: resumed its plants and animals — \
                                     {} stands, {} latticevines, {} animals",
                                    flora.view().stands.len(),
                                    flora.view().cover.vines().len(),
                                    fauna.view().animals.len(),
                                );
                            }
                            return Ok(Some((world, label, true, layers)));
                        }
                        Err(e) => {
                            eprintln!(
                                "cubarium voxel: skipping corrupt snapshot {}: {e}",
                                cand_path.display()
                            );
                            if let Some(m) = e.downcast_ref::<cubarium_voxel::SchemaMismatch>() {
                                stale.push((cand_path.clone(), m.found));
                            }
                        }
                    },
                    Err(e) => {
                        eprintln!(
                            "cubarium voxel: skipping unreadable snapshot {}: {e}",
                            cand_path.display()
                        );
                    }
                }
            }
            // **Stale is not damaged.** A directory whose every snapshot is simply of
            // an older format holds nothing that can be recovered — the standing rule
            // is fresh, never migrate — and refusing to start leaves the panel showing
            // the last frame it drew until somebody ssh's in. That is exactly what it
            // did: five worlds of schema 13 against a build that speaks 15, and a
            // crash loop (Wrysk, 2026-09-21, who does not want them kept). So they are
            // discarded, loudly, and a fresh world founded. Anything else still
            // refuses by name below.
            if stale.len() == candidates.len() {
                let mut had: Vec<u32> = stale.iter().map(|(_, n)| *n).collect();
                had.sort_unstable();
                had.dedup();
                let names: Vec<String> = had.iter().map(|n| n.to_string()).collect();
                for (p, _) in &stale {
                    std::fs::remove_file(p).with_context(|| {
                        format!("discarding the stale snapshot {}", p.display())
                    })?;
                }
                eprintln!(
                    "cubarium voxel: discarded {} snapshot(s) of schema {} in {}; \
                     founding a fresh world (schema {})",
                    stale.len(),
                    names.join(", "),
                    path.display(),
                    cubarium_voxel::snapshot::SCHEMA,
                );
            } else {
                bail!(
                    "{} snapshot file(s) are present in {} and none of them loaded",
                    candidates.len(),
                    path.display()
                );
            }
        }
        eprintln!(
            "cubarium voxel: no loadable snapshot in {}; creating a new world",
            path.display()
        );
    } else {
        // Path does not exist yet
        if path.extension().is_some() {
            bail!("cannot load world from {}: file not found", path.display());
        } else {
            std::fs::create_dir_all(path)
                .with_context(|| format!("creating state directory {}", path.display()))?;
            eprintln!(
                "cubarium voxel: created state directory {}; creating a new world",
                path.display()
            );
        }
    }
    Ok(None)
}

#[cfg(test)]
mod refound_wiring_tests {
    //! LOAD-WIRING: the save list and the load path for a save whose animals this build
    //! cannot read (the animal layer one schema higher), on an empty 8 x 8 x 4 world.
    use super::*;
    use cubarium_voxel_sim::refound::{Refounded, Source};
    use cubarium_voxel_fauna::Founder;

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(label: &str) -> Scratch {
            let p = std::env::temp_dir().join(format!("cubarium-load-wiring-{label}-{}", std::process::id()));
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

    fn saved_empty(dir: &Path) -> World {
        let world = World::empty(cubarium_voxel::Config { width: 8, height: 8, depth: 4, ..Default::default() });
        let flora = Flora::new(cubarium_voxel_flora::FloraConfig::for_voxel_size(world.config().voxel_m));
        let fauna = Fauna::new(Default::default());
        std::fs::create_dir_all(dir).unwrap();
        save_whole(dir, &world, &flora, &fauna).unwrap();
        world
    }

    fn set_meta(dir: &Path, layer: &str, schema: u32) {
        let path = dir.join(META_FILE);
        let mut meta: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        meta["schema"][layer] = serde_json::json!(schema);
        std::fs::write(&path, serde_json::to_vec(&meta).unwrap()).unwrap();
    }

    /// The fauna file and `meta.json` say one schema past this build's.
    fn fauna_one_higher(dir: &Path, tick: u64) {
        let (_, fauna_file) = layer_files(dir, tick);
        let raw = std::fs::read(&fauna_file).unwrap();
        let bytes = cubarium_voxel::savefile::decompress(&raw).unwrap().into_owned();
        let higher = cubarium_voxel::statecodec::retag(&bytes, cubarium_voxel_fauna::SCHEMA + 1).unwrap();
        std::fs::write(&fauna_file, cubarium_voxel::savefile::compress(&higher)).unwrap();
        set_meta(dir, "fauna", cubarium_voxel_fauna::SCHEMA + 1);
    }

    /// Every file in `dir` with its bytes.
    fn folder(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn store_save_list_marks_animals_higher_refound_and_loadable_plants_higher_refused() {
        let s = Scratch::new("list");
        for name in ["same", "fauna", "flora"] {
            saved_empty(&s.0.join(name));
        }
        fauna_one_higher(&s.0.join("fauna"), 0);
        set_meta(&s.0.join("flora"), "flora", cubarium_voxel_flora::snapshot::SCHEMA + 1);
        let listed = list_saves(&s.0);
        let slot = |n: &str| listed.iter().find(|x| x.name == n).unwrap();
        assert!(slot("same").loadable && !slot("same").refound && slot("same").problem.is_none());
        assert!(slot("fauna").loadable && slot("fauna").refound && slot("fauna").problem.is_none(), "{:?}", slot("fauna"));
        assert!(!slot("flora").loadable && !slot("flora").refound && slot("flora").problem.is_some());
        // An older listing without the field still reads.
        let mut v = serde_json::to_value(slot("same")).unwrap();
        v.as_object_mut().unwrap().remove("refound");
        assert!(!serde_json::from_value::<SlotInfo>(v).unwrap().refound);
    }

    #[test]
    fn store_snapshot_writes_the_animal_summary_and_prune_takes_it_with_its_world() {
        let s = Scratch::new("summary");
        saved_empty(&s.0);
        let summary = std::fs::read(summary_file(&s.0, 0)).expect("animals-0.json written");
        assert!(cubarium_voxel_sim::refound::AnimalSummary::from_json(&summary).is_ok());
        for t in 1..=6u64 {
            std::fs::write(s.0.join(format!("world-{t}.voxel")), b"w").unwrap();
            std::fs::write(summary_file(&s.0, t), b"{}").unwrap();
        }
        prune_voxel_snapshots(&s.0, 5);
        for t in 0..=6u64 {
            assert_eq!(summary_file(&s.0, t).is_file(), t >= 2, "animals-{t}.json");
        }
    }

    #[test]
    fn store_load_refounds_animals_higher_only_when_asked_and_writes_nothing() {
        let s = Scratch::new("load");
        let world = saved_empty(&s.0);
        fauna_one_higher(&s.0, 0);
        let before = folder(&s.0);
        match load_save(&s.0) {
            Err(e @ LoadError::OtherVersion { layer: "fauna", .. }) => {
                assert!(e.to_string().contains("animal layer"), "{e}")
            }
            other => panic!("refused as the animal layer: {:?}", other.err()),
        }
        let config = cubarium_voxel_fauna::FaunaConfig::default();
        let loaded = load_save_metered(&s.0, &LoadMeter::default(), OnAnimals::Refound(&config)).expect("re-founds");
        assert!(loaded.world == world);
        let r = loaded.refounded.expect("a report");
        assert_eq!((r.source, r.found_schema), (Source::Summary, Some(cubarium_voxel_fauna::SCHEMA + 1)));
        // Without its summary: counts from meta.json.
        std::fs::remove_file(summary_file(&s.0, 0)).unwrap();
        let before_meta = folder(&s.0);
        let r = load_save_metered(&s.0, &LoadMeter::default(), OnAnimals::Refound(&config)).unwrap().refounded.unwrap();
        assert_eq!(r.source, Source::MetaCounts);
        assert_eq!(folder(&s.0), before_meta, "loading wrote nothing");
        assert_ne!(before, before_meta);
    }

    #[test]
    fn store_load_same_schema_ignores_the_summary_and_plants_higher_refuse_with_the_switch() {
        let s = Scratch::new("same");
        saved_empty(&s.0);
        std::fs::write(summary_file(&s.0, 0), b"not json").unwrap();
        let config = cubarium_voxel_fauna::FaunaConfig::default();
        let a = load_save_metered(&s.0, &LoadMeter::default(), OnAnimals::Refound(&config)).expect("loads");
        assert!(a.refounded.is_none());
        assert_eq!(a.fauna.save(), load_save(&s.0).unwrap().fauna.save());
        set_meta(&s.0, "flora", cubarium_voxel_flora::snapshot::SCHEMA + 1);
        match load_save_metered(&s.0, &LoadMeter::default(), OnAnimals::Refound(&config)) {
            Err(e @ LoadError::OtherVersion { layer: "flora", .. }) => assert!(e.to_string().contains("plant layer"), "{e}"),
            other => panic!("refused as the plants: {:?}", other.err()),
        }
    }

    #[test]
    fn store_load_note_names_lineages_by_player_label() {
        let r = Refounded {
            source: Source::MetaCounts,
            found_schema: Some(103),
            lineages: vec![(Founder::Blind, 80, 80, 0), (Founder::Chorister, 4, 4, 1)],
            skipped: vec!["oldbeast".into()],
            colonists: vec![(419, Some(1203)), (420, Some(1204)), (421, None)],
            landed: 0,
            colony_lost: None,
        };
        let note = crate::load_note(&r);
        assert!(note.contains("80 littershredder, 4 veilhound"), "{note}");
        assert!(!note.to_lowercase().contains("chorister"), "{note}");
        assert!(note.contains("Colonists 419, 420 are now 1203, 1204."), "{note}");
        assert!(note.contains("421"), "{note}");
        assert!(note.contains("left out: oldbeast"), "{note}");
        assert!(note.contains("counts came from its metadata"), "{note}");
        let lost = Refounded { colony_lost: Some("x".into()), landed: 3, colonists: vec![], ..r };
        assert!(crate::load_note(&lost).contains("lost; a landing party of 3 came down."));
    }
}
