//! Checkpoint 1a editor lifecycle. Workers own expensive generation and file work;
//! the loop commits installations. The small state lock never covers that work.
use super::*;
use cubarium_voxel::map::{self, MapMeta};
use cubarium_voxel_sim::found::{LayerConfig, WaterPrepared};

/// Map editor 2, MAP-LIFE: life on the editor map and the check worker (children of this
/// module, so they reach the editor's operation state).
#[path = "map_checks.rs"]
pub(crate) mod map_checks;
#[path = "map_life.rs"]
pub(crate) mod map_life;

/// The editor map's document. Its world lives in the loop's run, and is read through an
/// [`EditorSnapshot`] at a command point (map editor 2 contract §0: the world moves once
/// water runs, so a copy kept here would go stale).
#[derive(Clone)]
pub(crate) struct Current {
    pub(crate) meta: MapMeta,
    pub(crate) size: String,
}

/// **Session revision counters** (map editor 2 contract §1, §4). They never reset within a
/// session, and every editor install bumps them all. `t`: terrain (blank, generate, load).
/// `w`: any change to water intent. `water`: the water epoch (Add water, Rebuild, hose,
/// drain, spring, outlet, every water install; never a tick). `p`: population (MAP-LIFE).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Revisions {
    pub t: u64,
    pub w: u64,
    pub p: u64,
    pub water: u64,
}

impl Revisions {
    /// An install: everything the world was derived from may have changed.
    pub(crate) fn bump_all(&mut self) {
        self.t += 1;
        self.w += 1;
        self.p += 1;
        self.water += 1;
    }

    #[allow(dead_code)] // map editor 2 seam: used by MAP-LIFE and the rest of MAP-WATER
    pub(crate) fn value(&self) -> Value {
        json!({"t": self.t, "w": self.w, "p": self.p, "water": self.water})
    }
}

/// **The editor world as it stood at one command point** ([`ToSim::EditorSnapshot`]): what
/// save, the checks and Populate read. Taken by the loop, never while another is building
/// (the loop builds it synchronously at its command point).
#[allow(dead_code)] // map editor 2 seam: used by MAP-LIFE and the rest of MAP-WATER
pub(crate) struct EditorSnapshot {
    pub(crate) world: World,
    pub(crate) flora: Flora,
    pub(crate) fauna: Fauna,
    pub(crate) meta: MapMeta,
    pub(crate) revisions: Revisions,
    pub(crate) prepared: Option<Arc<WaterPrepared>>,
    pub(crate) tick: u64,
}

/// Whether the editor's water was running before an operation paused it
/// ([`Editor::pause_water_for`], [`Editor::restore_run`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)] // map editor 2 seam: used by MAP-LIFE and the rest of MAP-WATER
pub(crate) struct RunWas {
    pub(crate) running: bool,
}

/// Ask the loop for an [`EditorSnapshot`] and wait for it (a worker thread's call; the loop
/// answers at its next command point).
pub(crate) fn take_snapshot(to_sim: &Sender<ToSim>) -> Result<EditorSnapshot, String> {
    let (tx, rx) = mpsc::channel();
    to_sim
        .send(ToSim::EditorSnapshot(tx))
        .map_err(|_| "map_loop_gone: session closed".to_string())?;
    rx.recv()
        .map_err(|_| "map_loop_gone: session closed".to_string())?
}

pub(crate) struct Editor {
    id: u64,
    cancel: Arc<AtomicBool>,
    committing: bool,
    state: &'static str,
    op: String,
    progress: f64,
    label: String,
    error: Option<String>,
    pub(crate) current: Option<Current>,
    dirty: bool,
    /// Map editor 2: the session's revision counters ([`Revisions`]).
    pub(crate) revisions: Revisions,
    /// Map editor 2: the editor's water ([`crate::session::map_water`]).
    pub(crate) water: super::map_water::EditorWater,
    /// The run parameters the editor map was installed with, so a worker's result can be
    /// installed in its place ([`Loop::install_editor_world`]).
    pub(crate) exec: Option<SimParams>,
    /// Map editor 2 (MAP-LIFE): the population intent and its placement ([`map_life`]).
    pub(crate) life: map_life::EditorLife,
    /// Map editor 2 (MAP-LIFE): the check worker's state and rows ([`map_checks`]).
    pub(crate) checks: map_checks::EditorChecks,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            id: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            committing: false,
            state: "none",
            op: String::new(),
            progress: 0.0,
            label: String::new(),
            error: None,
            current: None,
            dirty: false,
            revisions: Revisions::default(),
            water: Default::default(),
            exec: None,
            life: Default::default(),
            checks: Default::default(),
        }
    }
}

impl Editor {
    pub(super) fn cancel(&mut self) {
        if self.state == "working" && !self.committing {
            self.cancel.store(true, Ordering::SeqCst);
            self.state = "failed";
            self.error = Some("map_cancelled: operation cancelled".into());
            self.label = "Cancelled".into();
        }
    }

    pub(super) fn clear(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        let id = self.id + 1;
        // The counters never reset within a session.
        let mut revisions = self.revisions;
        revisions.bump_all();
        *self = Self {
            id,
            revisions,
            ..Self::default()
        };
    }

    /// Pause the editor's water for `op` (Add water, Rebuild, Populate): while it works,
    /// the loop steps no water and water edits reply `map_busy`. What ran before, for
    /// [`Editor::restore_run`].
    #[allow(dead_code)] // map editor 2 seam: used by MAP-LIFE and the rest of MAP-WATER
    pub(crate) fn pause_water_for(&mut self, op: &str) -> RunWas {
        let was = RunWas {
            running: self.water.running,
        };
        self.water.running = false;
        self.water.busy = Some(op.to_owned());
        was
    }

    /// End the pause [`Editor::pause_water_for`] began, running again if it ran before.
    #[allow(dead_code)] // map editor 2 seam: used by MAP-LIFE and the rest of MAP-WATER
    pub(crate) fn restore_run(&mut self, was: RunWas) {
        self.water.busy = None;
        self.water.running = was.running && self.water.stage.steps();
    }
}

pub(crate) struct EditorInstall {
    prepared: Prepared,
    current: Current,
    dirty: bool,
    id: u64,
    editor: Arc<Mutex<Editor>>,
    reply: Sender<Result<Value, String>>,
}

pub(crate) fn lock(editor: &Mutex<Editor>) -> std::sync::MutexGuard<'_, Editor> {
    editor.lock().unwrap_or_else(|e| e.into_inner())
}

fn summary(c: &Current) -> Value {
    let m = &c.meta;
    json!({"name": m.name, "size": c.size, "width": m.width, "height": m.height,
        "depth": m.depth, "voxel_m": m.voxel_m, "topology": m.topology,
        "provenance": {"generator": m.provenance.generator, "seed": m.provenance.seed}})
}

fn info_value(info: &map::MapInfo) -> Value {
    json!({"name": info.name, "width": info.width, "height": info.height,
        "depth": info.depth, "voxel_m": info.voxel_m, "topology": info.topology,
        "provenance": info.provenance, "format": info.format})
}

// Embedded from the very catalog New World reads. Config paths resolve from the
// crate's repository, independent of Godot's current directory.
fn catalog() -> Value {
    serde_json::from_str(include_str!("../../../game/data/catalog.json"))
        .expect("shipped catalog JSON")
}

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Resolve a catalog size, retaining the config's own terrain table when its preset
/// is picked, exactly as New World does. `custom` has no dimensions in the contract.
fn world_spec(size: &str, preset: Option<&str>, seed: Option<u64>) -> Result<WorldSpec, String> {
    let catalog = catalog();
    let entry = catalog["sizes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == size && s["custom"] != true)
        .ok_or_else(|| format!("map_size: unknown fixed catalog size `{size}`"))?;
    let dims: [u32; 3] =
        serde_json::from_value(entry["size"].clone()).map_err(|e| format!("map_size: {e}"))?;
    if let Some(preset) = preset {
        let table = crate::params::preset_table();
        if !table["terrain"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == preset)
        {
            return Err(format!("map_preset: unknown terrain preset `{preset}`"));
        }
    }
    Ok(WorldSpec {
        config: Some(repo().join(entry["config"].as_str().unwrap())),
        size: Some(dims),
        terrain: preset.filter(|p| entry["terrain"] != *p).map(str::to_owned),
        seed,
        empty: true,
        ..WorldSpec::default()
    })
}

fn size_of(meta: &MapMeta) -> String {
    catalog()["sizes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["custom"] != true && s["size"] == json!([meta.width, meta.height, meta.depth]))
        .and_then(|s| s["id"].as_str())
        .unwrap_or("custom")
        .to_owned()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlankSpec {
    size: String,
    kind: String,
    ground_m: Option<f64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerateSpec {
    size: String,
    preset: String,
    seed: u64,
}

enum Work {
    Install(Box<Prepared>),
    Blank(Value),
    Generate(Value),
    Load(PathBuf),
    Save(PathBuf, String, Vec<u8>),
}

pub(crate) struct MapJob {
    pub(crate) id: u64,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) editor: Arc<Mutex<Editor>>,
}

impl MapJob {
    pub(crate) fn progress(&self, progress: f64, label: &str) -> Result<(), String> {
        let mut e = lock(&self.editor);
        if e.id != self.id || self.cancel.load(Ordering::SeqCst) {
            return Err("map_cancelled: operation cancelled".into());
        }
        e.progress = progress;
        e.label = label.into();
        Ok(())
    }

    fn prepare(&self, work: Work) -> Result<(Prepared, Current, bool), String> {
        self.progress(0.05, "Resolving map")?;
        match work {
            Work::Install(prepared) => {
                self.progress(0.8, "Preparing editor view")?;
                let meta = MapMeta::new(&prepared.label, &prepared.world);
                let size = size_of(&meta);
                let current = Current { meta, size };
                Ok((*prepared, current, true))
            }
            Work::Blank(value) => {
                let spec: BlankSpec =
                    serde_json::from_value(value).map_err(|e| format!("map_spec: {e}"))?;
                if spec.kind != "flat" {
                    return Err(format!("map_kind: unknown blank kind `{}`", spec.kind));
                }
                let ws = world_spec(&spec.size, None, None)?;
                let exec = ws.sim_params().map_err(|e| format!("map_spec: {e:#}"))?;
                self.progress(0.2, "Building flat terrain")?;
                let world = map::flat_blank(exec.world.clone(), spec.ground_m)
                    .map_err(|e| format!("map_blank: {e:#}"))?;
                let meta = MapMeta::new("Untitled", &world);
                let mut meta = meta;
                meta.provenance.generator = Some("flat".into());
                self.finish(world, exec, meta, spec.size, true)
            }
            Work::Generate(value) => {
                let spec: GenerateSpec =
                    serde_json::from_value(value).map_err(|e| format!("map_spec: {e}"))?;
                let ws = world_spec(&spec.size, Some(&spec.preset), Some(spec.seed))?;
                let exec = ws.sim_params().map_err(|e| format!("map_spec: {e:#}"))?;
                self.progress(0.2, "Generating dry terrain")?;
                let (prepared, _) = crate::founding::dry_candidate(&exec, &ws, &|| {
                    !self.cancel.load(Ordering::SeqCst)
                })
                .map_err(|e| format!("map_generate: {e}"))?;
                self.progress(0.8, "Preparing editor view")?;
                let mut meta = MapMeta::new("Untitled", &prepared.world);
                meta.provenance.generator = Some(spec.preset);
                let current = Current {
                    meta,
                    size: spec.size,
                };
                Ok((prepared, current, true))
            }
            Work::Load(dir) => {
                absolute(&dir)?;
                self.progress(0.2, "Reading map")?;
                let (meta, world) = map::load_map(dir).map_err(|e| format!("map_load: {e:#}"))?;
                let size = size_of(&meta);
                let exec = SimParams {
                    world: world.config().clone(),
                    ..SimParams::default()
                };
                self.finish(world, exec, meta, size, false)
            }
            Work::Save(..) => unreachable!("save has its own worker branch"),
        }
    }

    fn finish(
        &self,
        world: World,
        exec: SimParams,
        meta: MapMeta,
        size: String,
        dirty: bool,
    ) -> Result<(Prepared, Current, bool), String> {
        self.progress(0.8, "Preparing editor view")?;
        let params = exec
            .resolve_sets(&[])
            .map_err(|e| format!("map_layers: {e:#}"))?;
        let (flora, fauna) = LayerConfig::new(&params, world.config().voxel_m).layers();
        let current = Current { meta, size };
        Ok((
            Prepared {
                world,
                flora,
                fauna,
                label: current.meta.name.clone(),
                exec,
            },
            current,
            dirty,
        ))
    }

    fn save(
        &self,
        to_sim: &Sender<ToSim>,
        dir: &Path,
        name: String,
        thumb: Vec<u8>,
    ) -> Result<Value, String> {
        absolute(dir)?;
        if name.trim().is_empty() {
            return Err("map_name: map name is empty".into());
        }
        let mut current = lock(&self.editor)
            .current
            .clone()
            .ok_or_else(|| "map_none: no editor map is installed".to_string())?;
        current.meta.name = name;
        self.progress(0.1, "Reading the editor world")?;
        let snap = take_snapshot(to_sim)?;
        self.progress(0.2, "Writing map")?;
        // Saving is committed before the staged replace: cancel/close cannot claim a
        // write was cancelled after its directory has already been replaced.
        {
            let mut e = lock(&self.editor);
            if e.id != self.id || self.cancel.load(Ordering::SeqCst) {
                return Err("map_cancelled: operation cancelled".into());
            }
            e.committing = true;
        }
        map::save_map(
            dir,
            &snap.world,
            &current.meta,
            (!thumb.is_empty()).then_some(thumb.as_slice()),
        )
        .map_err(|e| format!("map_save: {e:#}"))?;
        let info = map::read_info(dir).map_err(|e| format!("map_info: {e:#}"))?;
        let mut e = lock(&self.editor);
        if e.id == self.id {
            e.current = Some(current);
            e.dirty = false;
            e.state = "ready";
            e.progress = 1.0;
            e.label = "Saved".into();
        }
        Ok(json!({"ok": true, "info": info_value(&info)}))
    }
}

fn absolute(dir: &Path) -> Result<(), String> {
    if dir.is_absolute() {
        Ok(())
    } else {
        Err("map_path: directory must be absolute".into())
    }
}

impl Session {
    /// Install a prepared editor map using the same atomic command-point path as map
    /// creation/loading. Always paused, preserving declarations and having no home.
    pub fn install_editor(&self, prepared: Prepared) -> u64 {
        self.map_work("install", Work::Install(Box::new(prepared)))
    }

    pub fn map_blank(&self, spec: &Value) -> u64 {
        self.map_work("blank", Work::Blank(spec.clone()))
    }
    pub fn map_generate(&self, spec: &Value) -> u64 {
        self.map_work("generate", Work::Generate(spec.clone()))
    }
    pub fn map_load(&self, dir: &Path) -> u64 {
        self.map_work("load", Work::Load(dir.to_owned()))
    }
    pub fn map_save(&self, dir: &Path, name: &str, thumb_png: &[u8]) -> u64 {
        self.map_work(
            "save",
            Work::Save(dir.to_owned(), name.into(), thumb_png.to_vec()),
        )
    }

    pub fn map_state(&self) -> Value {
        let e = lock(&self.editor);
        json!({"state": e.state, "op": e.op, "progress": e.progress, "label": e.label,
            "error": e.error, "map": e.current.as_ref().map(summary), "dirty": e.dirty,
            "life": map_life::state_value(&e), "checks": e.checks.summary()})
    }

    /// Metadata only: neither this nor map_list opens terrain.bin.
    pub fn map_info(&self, dir: &Path) -> Value {
        match absolute(dir)
            .and_then(|()| map::read_info(dir).map_err(|e| format!("map_info: {e:#}")))
        {
            Ok(info) => info_value(&info),
            Err(error) => json!({"error": error}),
        }
    }

    pub fn map_list(&self, root: &Path) -> Vec<Value> {
        if let Err(error) = absolute(root) {
            return vec![json!({"error": error})];
        }
        let entries = match std::fs::read_dir(root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => return vec![json!({"error": format!("map_list: {e}")})],
        };
        let mut dirs = Vec::new();
        let mut errors = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => match entry.file_type() {
                    Ok(kind) if kind.is_dir() => dirs.push(entry.path()),
                    Ok(_) => (),
                    Err(e) => errors.push(json!({"error": format!("map_list: {e}")})),
                },
                Err(e) => errors.push(json!({"error": format!("map_list: {e}")})),
            }
        }
        dirs.sort();
        let mut out: Vec<_> = dirs
            .iter()
            .map(|dir| {
                let mut info = self.map_info(dir);
                // A bad entry must still be identifiable in the browser.
                if info.get("error").is_some() {
                    info["name"] = json!(dir.file_name().unwrap_or_default().to_string_lossy());
                }
                // The browser loads by directory: a map's name need not match it.
                info["dir"] = json!(dir.to_string_lossy());
                info
            })
            .collect();
        out.extend(errors);
        out
    }

    pub(crate) fn begin_map(&self, op: &str) -> Result<MapJob, String> {
        let mut e = lock(&self.editor);
        if e.state == "working" {
            return Err("map_busy: another map operation is working".into());
        }
        e.id += 1;
        e.cancel = Arc::new(AtomicBool::new(false));
        e.committing = false;
        e.state = "working";
        e.op = op.into();
        e.progress = 0.0;
        e.label = "Starting".into();
        e.error = None;
        Ok(MapJob {
            id: e.id,
            cancel: e.cancel.clone(),
            editor: self.editor.clone(),
        })
    }

    fn map_work(&self, op: &str, work: Work) -> u64 {
        let job = match self.begin_map(op) {
            Ok(job) => job,
            Err(error) => return self.tickets().ready(Err(error)),
        };
        if op != "save" {
            self.cancel_founding();
            if let Ok(c) = self.candidates.lock() {
                c.cancel.store(true, Ordering::SeqCst);
            }
            self.tickets().drop_waiting(Lost::Replaced);
        }
        let (reply, rx) = mpsc::channel();
        let ticket = self.tickets().wait(Source::Map(rx));
        let tx = self.to_sim.clone();
        let busy = Busy::start(&self.workers);
        let editor = job.editor.clone();
        let id = job.id;
        let failed_reply = reply.clone();
        let handle = std::thread::Builder::new()
            .name(format!("cubarium-map-{op}"))
            .spawn(move || {
                let _busy = busy;
                let result = match work {
                    Work::Save(dir, name, thumb) => job.save(&tx, &dir, name, thumb).map(Some),
                    work => job.prepare(work).and_then(|(prepared, current, dirty)| {
                        job.progress(0.9, "Installing editor map")?;
                        tx.send(ToSim::InstallEditor(Box::new(EditorInstall {
                            prepared,
                            current,
                            dirty,
                            id: job.id,
                            editor: job.editor.clone(),
                            reply: reply.clone(),
                        })))
                        .map_err(|_| "map_loop_gone: session closed".to_string())?;
                        Ok(None)
                    }),
                };
                match result {
                    Ok(Some(value)) => {
                        let _ = reply.send(Ok(value));
                    }
                    Ok(None) => (), // installation replies only after the atomic commit
                    Err(error) => {
                        let mut e = lock(&job.editor);
                        if e.id == job.id {
                            e.state = "failed";
                            e.error = Some(error.clone());
                            e.label = "Failed".into();
                        }
                        drop(e);
                        let _ = reply.send(Err(error));
                    }
                }
            });
        match handle {
            Ok(handle) => self.threads.track(handle),
            Err(error) => {
                let error = format!("map_worker: {error}");
                let mut e = lock(&editor);
                if e.id == id {
                    e.state = "failed";
                    e.error = Some(error.clone());
                }
                drop(e);
                let _ = failed_reply.send(Err(error));
            }
        }
        ticket
    }
}

impl Loop {
    pub(super) fn install_editor(&mut self, install: EditorInstall) {
        let EditorInstall {
            prepared,
            current,
            dirty,
            id,
            editor,
            reply,
        } = install;
        {
            let mut e = lock(&editor);
            if e.id != id || e.cancel.load(Ordering::SeqCst) {
                let _ = reply.send(Err("map_cancelled: operation cancelled".into()));
                return;
            }
            e.committing = true;
        }
        let exec = prepared.exec.clone();
        self.install_mode(prepared, 0, None, true);
        let value = summary(&current);
        let mut e = lock(&editor);
        if e.id == id {
            e.exec = Some(exec);
            e.revisions.bump_all();
            e.water = Default::default();
            e.current = Some(current);
            map_life::on_map_install(&mut e, false);
            e.dirty = dirty;
            e.state = "ready";
            e.progress = 1.0;
            e.label = "Ready".into();
            e.error = None;
        }
        drop(e);
        let _ = reply.send(Ok(json!({"ok": true, "map": value})));
    }

    /// **The one way a worker's result replaces the editor world** (Add water, Rebuild,
    /// Populate): installed as an editor map (`install_mode(.., editor = true)`) with the
    /// run parameters the map was installed with. Every install bumps the revisions.
    /// `keep_run` keeps the water's run state (running, speed); otherwise it stops.
    #[allow(dead_code)] // map editor 2 seam: used by MAP-LIFE and the rest of MAP-WATER
    pub(crate) fn install_editor_world(
        &mut self,
        world: World,
        flora: Flora,
        fauna: Fauna,
        keep_run: bool,
    ) {
        let editor = self.shared.editor.clone();
        let (exec, label) = {
            let e = lock(&editor);
            let label = e
                .current
                .as_ref()
                .map_or_else(String::new, |c| c.meta.name.clone());
            (e.exec.clone().unwrap_or_default(), label)
        };
        self.install_mode(
            Prepared {
                world,
                flora,
                fauna,
                label,
                exec,
            },
            0,
            None,
            true,
        );
        let mut e = lock(&editor);
        e.revisions.bump_all();
        if !keep_run {
            e.water.running = false;
        }
    }

    /// [`ToSim::EditorSnapshot`]: the editor world, its layers and its document as they
    /// stand at this command point.
    pub(crate) fn editor_snapshot(&self) -> Result<EditorSnapshot, String> {
        let r = self
            .run
            .as_ref()
            .filter(|r| r.editor)
            .ok_or_else(|| "map_none: no editor map is installed".to_string())?;
        let e = lock(&self.shared.editor);
        let meta = e
            .current
            .as_ref()
            .map(|c| c.meta.clone())
            .ok_or_else(|| "map_none: no editor map is installed".to_string())?;
        let (world, flora, fauna) = r.sim.layers();
        Ok(EditorSnapshot {
            world: world.clone(),
            flora: flora.clone(),
            fauna: fauna.clone(),
            meta,
            revisions: e.revisions,
            prepared: e.water.prepared.clone(),
            tick: world.tick(),
        })
    }
}

#[cfg(test)]
#[path = "map_session_tests.rs"]
mod tests;
