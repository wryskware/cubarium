//! **MODELS-WORLD (2026-11-27): the colony's buildings as fine voxel models in the world.**
//!
//! The store, the workbench, the hunter's rack, the latrine and the beacon each have several
//! candidate models (`art/buildings/`, round 2: `designs_r2.py`, built by `build_r2.py` into
//! FVX1 files beside a `palette.json`). None of theirs is picked; Wrysk judges them in the game
//! (`design/colony.md`, "Buildings and materials", 2026-11-26: "a lot of them are good"). The grill draws
//! its picked model, the Fieldstone grill (Wrysk 2026-12-08). This module reads them
//! into fine [`Model`]s (static, the fine path's own level chain), says which candidate each
//! subject draws ([`BuildingsConfig`], live from the dev menu) and turns the colony's published
//! standing marks (`colony::marks::StandingMark`) into fine instances and the world cells the
//! models stand in for.
//!
//! **The frame** (`art/buildings/README.md`): the model's voxel (0, 0, 0) begins at the low
//! corner of the air cell over the building's origin face, +y up, the front facing -z. The sim
//! gives no building a facing, so every model stands with its x along the world's +x.
//!
//! **Where the files live**: tracked game files in [`BuildingsConfig::models_dir`]
//! (`assets/building-models` by default). The game only reads them; whoever changes a building
//! design runs `scripts/make-building-models.sh` (the art tool `art/buildings/build_r2.py`,
//! writing into `assets/building-models`) and commits the result with the change.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use cubarium_gpu::fine::{Colour, Fill, Grid, Model, ModelSpec};
use cubarium_gpu::wgpu_backend::render_core::{FineInstance, FinePlace};
use cubarium_voxel_sim::colony::ColonyMarks;
use cubarium_voxel_sim::colony::marks::StandingKind;
use serde::{Deserialize, Serialize};

use crate::present::srgb_linear;

/// The subjects a candidate is picked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Subject {
    Store,
    Workbench,
    Rack,
    Latrine,
    Beacon,
    Grill,
}

impl Subject {
    pub const ALL: [Subject; 6] = [Subject::Store, Subject::Workbench, Subject::Rack, Subject::Latrine, Subject::Beacon, Subject::Grill];

    /// Its name in the settings and the Godot methods.
    pub fn name(self) -> &'static str {
        match self {
            Subject::Store => "store",
            Subject::Workbench => "workbench",
            Subject::Rack => "rack",
            Subject::Latrine => "latrine",
            Subject::Beacon => "beacon",
            Subject::Grill => "grill",
        }
    }

    pub fn from_name(name: &str) -> Option<Subject> {
        Subject::ALL.into_iter().find(|s| s.name() == name)
    }

    /// Its name in `art/buildings/`' `info.json` (`subject`).
    fn art_name(self) -> &'static str {
        match self {
            Subject::Workbench => "bench",
            s => s.name(),
        }
    }

    /// The subject a standing mark draws.
    pub fn of(kind: StandingKind) -> Subject {
        match kind {
            StandingKind::Store => Subject::Store,
            StandingKind::Workbench => Subject::Workbench,
            StandingKind::HuntersRack => Subject::Rack,
            StandingKind::Latrine => Subject::Latrine,
            StandingKind::Beacon => Subject::Beacon,
            StandingKind::Grill => Subject::Grill,
        }
    }
}

/// **`[render.buildings]`**: whether the buildings draw as models, where their files are, which
/// candidate each subject draws, and how long a building eases in over.
///
/// Except for the picked Fieldstone grill, the defaults use the ship tech make of each subject, as
/// Wrysk said the colony starts with what the ship brought ("initial colony storage will be
/// the tech storage containers, but when they build their own its from wood or stone",
/// `design/colony.md`, "Buildings and materials"). Every beacon candidate is ship tech; the first is the default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BuildingsConfig {
    /// Draw the buildings as fine models (false: today's picture, the interim marks and cells).
    pub enabled: bool,
    /// The folder of `.fvx` files, `palette.json` and `info.json` (tracked game files,
    /// `assets/building-models`), from the repository's root when relative.
    pub models_dir: PathBuf,
    /// Each subject's candidate: a model's name in `info.json` (its file without `.fvx`).
    pub store: String,
    pub workbench: String,
    pub rack: String,
    pub latrine: String,
    pub beacon: String,
    pub grill: String,
    /// Seconds a building eases in over when it first appears (a look value: an option).
    pub ease_s: f32,
}

impl Default for BuildingsConfig {
    fn default() -> Self {
        BuildingsConfig {
            enabled: true,
            models_dir: "assets/building-models".into(),
            store: "store-tech-a".into(),
            workbench: "bench-tech-a".into(),
            rack: "rack-tech-a".into(),
            latrine: "latrine-tech-a".into(),
            beacon: "beacon-a".into(),
            grill: "grill-stone-a".into(),
            ease_s: 0.6,
        }
    }
}

impl BuildingsConfig {
    /// The candidate `subject` draws.
    pub fn candidate(&self, subject: Subject) -> &str {
        match subject {
            Subject::Store => &self.store,
            Subject::Workbench => &self.workbench,
            Subject::Rack => &self.rack,
            Subject::Latrine => &self.latrine,
            Subject::Beacon => &self.beacon,
            Subject::Grill => &self.grill,
        }
    }

    pub fn set_candidate(&mut self, subject: Subject, name: &str) {
        let slot = match subject {
            Subject::Store => &mut self.store,
            Subject::Workbench => &mut self.workbench,
            Subject::Rack => &mut self.rack,
            Subject::Latrine => &mut self.latrine,
            Subject::Beacon => &mut self.beacon,
            Subject::Grill => &mut self.grill,
        };
        *slot = name.to_string();
    }
}

/// A material name's colour: `palette.json`'s `srgb` (`#RRGGBB`) in linear light, glowing in
/// its own colour where `glows`.
pub type Palette = HashMap<String, Colour>;

/// `palette.json` (`art/buildings/finelib.py`'s `write_palette`).
pub fn read_palette(path: &Path) -> Result<Palette> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    let v: serde_json::Value = serde_json::from_str(&text).with_context(|| path.display().to_string())?;
    let table = v.as_object().with_context(|| format!("{}: not a table of materials", path.display()))?;
    let mut out = Palette::new();
    for (name, e) in table {
        let hex = e.get("srgb").and_then(|h| h.as_str()).with_context(|| format!("{}: {name} has no srgb", path.display()))?;
        let rgb = u32::from_str_radix(hex.trim_start_matches('#'), 16).with_context(|| format!("{}: {name}'s srgb {hex}", path.display()))?;
        let base = srgb_linear(rgb);
        let glows = e.get("glows").and_then(|g| g.as_bool()).unwrap_or(false);
        out.insert(name.clone(), Colour { base, emit: glows.then_some(base) });
    }
    Ok(out)
}

/// **A building model from its `.fvx`**: static (no bones), its anchor the frame's (voxel 0's
/// low corner at the model's origin), one model unit a world voxel of `world_voxel_m` metres,
/// the level chain the fine path makes (`log2(per_world) + 1` levels by its downsampling and
/// ball rule), each material's colour from `palette`.
pub fn read_model(path: &Path, name: &str, palette: &Palette, world_voxel_m: f64) -> Result<Model> {
    let f = super::fine::read_fvx(path)?;
    ensure!(f.bones.is_empty(), "{}: a building model has no bones", path.display());
    let per = f.per_world();
    ensure!(per.is_power_of_two() && per <= 128, "{}: {per} voxels a world voxel is not a power of two up to 128", path.display());
    ensure!(world_voxel_m.is_finite() && world_voxel_m > 0.0, "a building model needs a positive world voxel size");
    ensure!(!f.cells.is_empty(), "{}: no voxels", path.display());
    let colours: Vec<Colour> = f
        .materials()
        .iter()
        .map(|m| palette.get(m).copied().with_context(|| format!("{}: material {m:?} has no colour in palette.json", path.display())))
        .collect::<Result<_>>()?;
    for c in &f.cells {
        ensure!(usize::from(c.material()) < colours.len(), "{}: a cell names material {} of {}", path.display(), c.material(), colours.len());
    }
    let spec = ModelSpec {
        name: name.into(),
        finest: 1.0 / f32::from(per),
        anchor: [0.0; 3],
        levels: (u32::from(per).ilog2() + 1) as usize,
        fill: Fill::Ball,
        rigged: false,
    };
    let grid = Grid::from_cells(f.cells.iter().map(|c| (c.p(), u16::from(c.material()), 0u8)));
    let mut m = Model::build(&spec, grid, colours).map_err(anyhow::Error::msg)?;
    // The file's voxel against the world's (the desktop world's 0.125 m cell: 1).
    let scale = f.voxel_m * f32::from(per) / world_voxel_m as f32;
    if (scale - 1.0).abs() > 1e-6 {
        m.finest *= scale;
        m.centre = m.centre.map(|x| x * scale);
        m.radius *= scale;
        m.top *= scale;
        for level in &mut m.levels {
            level.size *= scale;
            level.origin = level.origin.map(|x| x * scale);
        }
    }
    Ok(m)
}

/// **Every subject's candidates**, in `info.json`'s order (`art/buildings/build_r2.py`: the
/// makes of a subject's rows); a folder without one lists its `.fvx` files by name.
pub fn candidates(dir: &Path) -> Result<Vec<(Subject, Vec<String>)>> {
    let mut out: Vec<(Subject, Vec<String>)> = Subject::ALL.iter().map(|&s| (s, Vec::new())).collect();
    let info = dir.join("info.json");
    if info.exists() {
        let text = std::fs::read_to_string(&info).with_context(|| info.display().to_string())?;
        let v: serde_json::Value = serde_json::from_str(&text).with_context(|| info.display().to_string())?;
        let models = v.get("models").and_then(|m| m.as_array()).with_context(|| format!("{}: no models", info.display()))?;
        for m in models {
            let (Some(name), Some(subject)) = (m.get("name").and_then(|n| n.as_str()), m.get("subject").and_then(|s| s.as_str())) else { continue };
            if let Some(slot) = out.iter_mut().find(|(s, _)| s.art_name() == subject) {
                slot.1.push(name.to_string());
            }
        }
    } else {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .with_context(|| dir.display().to_string())?
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".fvx")).map(str::to_string))
            .collect();
        names.sort();
        for n in names {
            if let Some(slot) = out.iter_mut().find(|(s, _)| n.starts_with(&format!("{}-", s.art_name()))) {
                slot.1.push(n);
            }
        }
    }
    Ok(out)
}

/// **The loaded candidates**: every model, each subject's candidates by name with its model's
/// index in `models` (`None`: it did not load, why in `failed`).
#[derive(Clone, Debug, Default)]
pub struct Library {
    pub models: Vec<Model>,
    pub subjects: Vec<(Subject, Vec<(String, Option<usize>)>)>,
    /// Each candidate that did not load, and why.
    pub failed: Vec<(String, String)>,
}

impl Library {
    /// Subject `subject`'s candidates, in order.
    pub fn names(&self, subject: Subject) -> Vec<String> {
        self.subjects.iter().find(|(s, _)| *s == subject).map(|(_, l)| l.iter().map(|(n, _)| n.clone()).collect()).unwrap_or_default()
    }

    /// The model candidate `name` of `subject` draws (`None`: no such candidate, or it did not load).
    pub fn index(&self, subject: Subject, name: &str) -> Option<usize> {
        self.subjects.iter().find(|(s, _)| *s == subject)?.1.iter().find(|(n, _)| n == name)?.1
    }
}

/// **Load every candidate** in `dir` (from `root` when relative) for a world of
/// `world_voxel_m` metres a voxel. A candidate whose file is missing or broken is listed in
/// [`Library::failed`] and draws nothing (its buildings keep today's picture); only a folder
/// with no palette or no candidates at all is an error.
pub fn load(dir: &Path, world_voxel_m: f64) -> Result<Library> {
    let palette = read_palette(&dir.join("palette.json")).with_context(|| format!("the building models in {} (tracked in assets/building-models; scripts/make-building-models.sh remakes them)", dir.display()))?;
    let lists = candidates(dir)?;
    if lists.iter().all(|(_, l)| l.is_empty()) {
        bail!("{}: no building candidates", dir.display());
    }
    // Read and build each candidate's chain on a thread of its own (the largest take a few
    // hundred ms each).
    let jobs: Vec<(Subject, String)> = lists.iter().flat_map(|(s, l)| l.iter().map(move |n| (*s, n.clone()))).collect();
    let built: Vec<Result<Model>> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|(_, name)| {
                let palette = &palette;
                scope.spawn(move || read_model(&dir.join(format!("{name}.fvx")), name, palette, world_voxel_m))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the loader thread panicked")))).collect()
    });
    let mut lib = Library::default();
    let mut by_name: HashMap<String, Option<usize>> = HashMap::new();
    for ((_, name), m) in jobs.iter().zip(built) {
        match m {
            Ok(m) => {
                by_name.insert(name.clone(), Some(lib.models.len()));
                lib.models.push(m);
            }
            Err(e) => {
                by_name.insert(name.clone(), None);
                lib.failed.push((name.clone(), format!("{e:#}")));
            }
        }
    }
    lib.subjects = lists.into_iter().map(|(s, l)| (s, l.into_iter().map(|n| { let i = by_name.get(&n).copied().flatten(); (n, i) }).collect())).collect();
    Ok(lib)
}

/// The key space of the buildings' fine instances (the animals take their ids, the plants
/// `1 << 63 | stand`).
pub const KEY: u64 = 1 << 62;

/// **One standing building or beacon to draw**: its mark's id, its subject, the model frame's
/// anchor in world voxels (the low corner of the air cell over its origin face), and the
/// world cells it built.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub id: u64,
    pub subject: Subject,
    pub anchor: [f32; 3],
    pub cells: Vec<[u32; 3]>,
}

/// The built buildings and beacons of `marks` (one not built keeps today's picture: its
/// ghosts, its interim mark).
pub fn standing(marks: &ColonyMarks) -> Vec<Standing> {
    marks
        .standing
        .iter()
        .filter(|m| m.built)
        .map(|m| Standing {
            id: m.id,
            subject: Subject::of(m.kind),
            anchor: [m.origin[0] as f32, (m.origin[1] + 1) as f32, m.origin[2] as f32],
            cells: m.cells.clone(),
        })
        .collect()
}

/// **The buildings' fine instances and the cells they stand in for**: each standing building
/// whose subject's candidate loaded, as candidate `model + offset` (the library's models after
/// `offset` others in the fine scene), its key [`KEY`] `| id` (so a switch of candidate
/// cross-fades on the same key), its x along the world's +x; and the world cells of those
/// drawn. A building whose candidate did not load draws nothing and keeps its cells.
pub fn instances(list: &[Standing], lib: &Library, config: &BuildingsConfig, offset: usize) -> (Vec<FineInstance>, Vec<[u32; 3]>) {
    let mut out = Vec::new();
    let mut hidden = Vec::new();
    if !config.enabled {
        return (out, hidden);
    }
    for s in list {
        let Some(model) = lib.index(s.subject, config.candidate(s.subject)) else { continue };
        out.push(FineInstance {
            key: KEY | s.id,
            model: offset + model,
            place: FinePlace::Building { pos: s.anchor, heading: std::f32::consts::FRAC_PI_2 },
        });
        hidden.extend_from_slice(&s.cells);
    }
    (out, hidden)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel_sim::colony::marks::StandingMark;

    #[test]
    fn subject_names_round_trip_and_candidates_can_be_selected() {
        let c = BuildingsConfig::default();
        for s in Subject::ALL {
            assert_eq!(Subject::from_name(s.name()), Some(s));
        }
        assert_eq!(c.candidate(Subject::Store), "store-tech-a");
        let mut c2 = c.clone();
        c2.set_candidate(Subject::Latrine, "latrine-wood-b");
        assert_eq!(c2.candidate(Subject::Latrine), "latrine-wood-b");
        assert_eq!(c2.candidate(Subject::Store), c.candidate(Subject::Store));
    }

    #[test]
    fn an_old_config_draws_the_fieldstone_grill_over_only_the_saved_ring() {
        let config: BuildingsConfig = toml::from_str("store = \"store-wood-a\"").unwrap();
        assert_eq!(config.candidate(Subject::Grill), "grill-stone-a");
        let dir = crate::manifest_dir().join("../..").join(&config.models_dir);
        let lib = load(&dir, 0.125).unwrap();
        let grill = lib.index(Subject::Grill, "grill-stone-a").unwrap();
        let cells: Vec<_> = (3..6).flat_map(|x| {
            (7..10).filter(move |&z| (x, z) != (4, 8)).map(move |z| [x, 6, z])
        }).collect();
        let mark = StandingMark { id: 4, kind: StandingKind::Grill, origin: [3, 5, 7], built: true, cells: cells.clone() };
        let marks = ColonyMarks { standing: vec![mark], ..ColonyMarks::default() };
        let (drawn, hidden) = instances(&standing(&marks), &lib, &config, 0);
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].model, grill);
        assert!(matches!(drawn[0].place, FinePlace::Building { pos: [3.0, 6.0, 7.0], .. }));
        assert_eq!(hidden, cells);
    }

    #[test]
    fn only_built_marks_stand_on_the_air_cell_over_their_origin() {
        let marks = ColonyMarks {
            standing: vec![
                StandingMark { id: 4, kind: StandingKind::HuntersRack, origin: [3, 5, 7], built: true, cells: vec![[3, 6, 8]] },
                StandingMark { id: 5, kind: StandingKind::Store, origin: [1, 2, 3], built: false, cells: Vec::new() },
            ],
            ..ColonyMarks::default()
        };
        let list = standing(&marks);
        assert_eq!(list, vec![Standing { id: 4, subject: Subject::Rack, anchor: [3.0, 6.0, 7.0], cells: vec![[3, 6, 8]] }]);
    }
}
