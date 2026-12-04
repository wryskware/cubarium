//! **LOOK-GRASS's specimen**: the ground-cover look candidates of
//! `cubarium::voxel::cover_looks` drawn in the app's own renderer (the hosted path, headless,
//! never a window) on a saved world at frozen cameras, beside today's app picture.
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example cover_look_capture -- \
//!     --save runs/saves/world5-67153 --cameras art/gen/runs/render-relax-2026-12-01/stills/cameras.json \
//!     --out DIR (--today | --looks control,G-A,...) [--rows normal,straw,grazed,edge] [--camera close,mid,far]
//! ```
//!
//! - `--today`: today's app picture, per row: the row's stands installed as they are and
//!   drawn by the app (`today.png`; with `--far-blocks` also `today-F1.png`, FAR-COVER's far
//!   level of the plant cells, plan §3.5 F-1).
//! - `--looks`: the world installed without the candidates' species' stands, and each
//!   candidate's cells drawn as fine models per 8x8-column brick (`<look>.png`): its near
//!   cells (eighths) with the fine pass's own quarter and half levels, then its mid cells
//!   (world voxels), the level chosen per brick by its projected size (the vine's levels).
//!   The control draws today's stand cells the same way. Use `--moss-species velvetpad`
//!   or `--moss-species stonecushion` for matched moss references and candidates.
//! - Several looks drawn together in one arm: `--looks AG-8+AM-4+SC-4-large` (each face by
//!   the look of its species; the ground paint of all of them in one table).
//! - `--moss-plot`: a full-growth moss specimen around the first camera's focus (one species,
//!   `--moss-species`); `--moss-plot-at velvetpad:-14:6,stonecushion:12:-4` places one plot per
//!   species at those column offsets from the focus, beside the save's own cover.
//! - `--hide-seed-marks`: hide ground seed-bank marks in either type of capture.
//!
//! Rows (plan §3.6): `normal` (the save), `straw` (every stand of the species cured as the
//! sim cures one: `cure_shed` of its foliage shed from the top layer down), `grazed` (every
//! foliage layer at its grazing floor) and `edge` (cover falling from 1 to 0 and back across
//! x, period 64 voxels: stands kept where the face's draw is under it; the candidates are
//! given it as cover).
//!
//! Pictures go to `OUT/panels/<camera>/<row>/<arm>.png`, counts to
//! `OUT/counts/<camera>-<row>-<look>.json`.
#![allow(clippy::too_many_arguments)]

#[path = "hosted_capture/live.rs"]
mod live;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use cubarium::present::srgb_linear;
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::cover_looks::{self, Cell, Colours, CoverLook, Env, FaceIn, Level, NO_GROUND, Neighbours};
use cubarium::voxel::stand::{Part, Stands};
use cubarium_gpu::wgpu_backend::render_core::meadow;
use cubarium_gpu::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec, ideal_level};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreView, FineInstance, FinePlace, RenderCore};
use cubarium_voxel::World;
use cubarium_voxel::registry::Antialiasing;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::{Flora, FloraConfig, FloraView, Site, Species, Stand};
use live::Live;
use rustc_hash::FxHashMap;

#[derive(Parser)]
#[command(about = "Ground-cover look candidates in the app's renderer, headless")]
struct Args {
    #[arg(long, default_value = "config/desktop/terrarium-wide.toml")]
    config: PathBuf,
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    cameras: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value_t = 2560)]
    width: u32,
    #[arg(long, default_value_t = 1440)]
    height: u32,
    /// Override the hosted camera's sampling (smooth or four_samples).
    #[arg(long)]
    antialiasing: Option<Antialiasing>,
    /// Scene reduction for smooth sampling, from 1 (native) to 2 (half size).
    #[arg(long, value_parser = render_ratio)]
    render_ratio: Option<f32>,
    /// Today's app picture per row.
    #[arg(long)]
    today: bool,
    /// Suppress seed-bank marks in the disposable flora snapshot used by the specimen.
    #[arg(long)]
    hide_seed_marks: bool,
    /// Hold all candidate bricks at their authored world-voxel level for a still.
    #[arg(long)]
    mid_only: bool,
    /// Reference image height for LOD when a narrower FOV renders a native-pixel crop.
    #[arg(long)]
    lod_rows: Option<u32>,
    /// Scratch root for the film panels.
    #[arg(long, default_value = "/build/scratch/LOOK-GRASS/films")]
    film_dir: PathBuf,
    /// Species to keep in a matched comparison (also determines which stands today's row edits).
    #[arg(long, value_parser = ["velvetpad", "stonecushion"])]
    moss_species: Option<String>,
    /// Draw a full-growth moss specimen on soil or rock around the focus.
    #[arg(long)]
    moss_plot: bool,
    /// COVER-MERGE: moss plots `species:dx:dz` (column offsets from the first camera's focus),
    /// drawn beside the save's own cover of the other looks' species.
    #[arg(long, value_delimiter = ',')]
    moss_plot_at: Vec<String>,
    /// Uncover and drain the rock beneath the soil on the paused stonecushion plot.
    #[arg(long)]
    expose_rock: bool,
    /// SC-4 spacing and plant scale, as a multiple of SC-3 (1.5 or 2 in the presets).
    #[arg(long)]
    rosette_scale: Option<f32>,
    /// Full-stock AM-4 contour breadth (0.57 restores AM-1 normal).
    #[arg(long)]
    hummock_breadth: Option<f32>,
    /// Blue cells per occupied eighth-square at full growth.
    #[arg(long)]
    speckle_density: Option<f32>,
    /// Six hexadecimal sRGB digits.
    #[arg(long)]
    speckle_blue: Option<String>,
    /// Vertical offset in eighths from the top moss cell.
    #[arg(long)]
    speckle_height: Option<i32>,
    /// With `--today`: also today's picture with FAR-COVER's far level on (F-1).
    #[arg(long)]
    far_blocks: bool,
    /// Candidates by name (`cover_looks::all`).
    #[arg(long, value_delimiter = ',')]
    looks: Vec<String>,
    #[arg(long, value_delimiter = ',', default_value = "normal")]
    rows: Vec<String>,
    /// Cameras of `--cameras` to draw (default all).
    #[arg(long, value_delimiter = ',')]
    camera: Vec<String>,
    /// Wind amplitude (painted meadows default to 1; other candidates to 0). The older looks see the app's
    /// breeze (`[plants.wind]`) at its column, at a moment the first camera's focus is in
    /// the middle of a gust.
    #[arg(long)]
    wind: Option<f32>,
    /// GRASS-5: without `--wind`, a painted meadow's strength follows the weather. This sets
    /// the weather's wind (dry packet peaks; `[water.weather]`'s calm, lake and lively anchors
    /// are 0, 0.5 and 1 by default), eased as in the app; without it, the save's own weather.
    #[arg(long)]
    weather_wind: Option<f32>,
    /// GRASS-5: in a film, the weather's wind changes to this halfway through (eased).
    #[arg(long)]
    weather_wind_to: Option<f32>,
    /// GRASS-5: `[render.meadow]` sheen knobs for this run (sheen 0 is off).
    #[arg(long)]
    sheen: Option<f32>,
    #[arg(long)]
    sheen_lift: Option<f32>,
    #[arg(long)]
    sheen_desaturate: Option<f32>,
    /// COVER-MERGE: the sheen's soft ceiling past a unit lean.
    #[arg(long)]
    sheen_ceiling: Option<f32>,
    /// Painted meadow field wavelengths in world voxels, broad to fine.
    #[arg(long, value_delimiter = ',', num_args = 1..=3)]
    meadow_scales: Vec<f32>,
    /// Relative octave weights; zero switches off that band.
    #[arg(long, value_delimiter = ',', num_args = 1..=3)]
    meadow_weights: Vec<f32>,
    /// Place the two reference animals and a mature glowcap around the first camera focus.
    #[arg(long)]
    contrast: bool,
    /// Write the candidate mesh counts for the still cameras without opening a device.
    #[arg(long)]
    counts_only: bool,
    /// Collect seven settled GPU frame timestamps (5090 only).
    #[arg(long)]
    measure_4k: bool,
    /// A film instead of stills: `orbit` (the first camera, 12 degrees a second) or `zoom`
    /// (through the cameras in the order given), or `orbit-zoom` (orbit then pull back), or `wind` (fixed camera). Frames to the scratch films folder.
    #[arg(long)]
    film: Option<String>,
    #[arg(long, default_value_t = 960)]
    film_width: u32,
    #[arg(long, default_value_t = 540)]
    film_height: u32,
    /// The film's length (orbit 7 s, zoom 8 s by default).
    #[arg(long)]
    seconds: Option<f32>,
    /// Columns along an edge of a near brick (fewer instances when larger: the fine pass's
    /// figure slots are shared with the app's animals).
    #[arg(long, default_value_t = 16)]
    near_brick: u32,
}

#[derive(serde::Deserialize, Clone, Copy)]
struct Pose {
    focus: [f32; 3],
    yaw: f32,
    pitch: f32,
    fov: f32,
    zoom: f32,
}

impl Pose {
    fn camera(&self) -> CoreCamera {
        CoreCamera::perspective(self.focus, self.yaw, self.pitch, self.fov, self.zoom)
    }
}

/// Frames drawn before a still is taken, the fine clock stepping so level fades finish.
const STILL_FRAMES: u32 = 24;
/// The edge row's period across x, voxels.
const EDGE_PERIOD: f32 = 64.0;
/// Frames between rebuilds of a windy candidate in a film.
const WIND_STEP: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Normal,
    Straw,
    Grazed,
    Edge,
}

impl Row {
    fn parse(s: &str) -> Result<Row> {
        Ok(match s {
            "normal" => Row::Normal,
            "straw" => Row::Straw,
            "grazed" => Row::Grazed,
            "edge" => Row::Edge,
            _ => bail!("unknown row {s}"),
        })
    }
    fn name(self) -> &'static str {
        match self {
            Row::Normal => "normal",
            Row::Straw => "straw",
            Row::Grazed => "grazed",
            Row::Edge => "edge",
        }
    }
}

/// The edge row's cover at column `x`: 1 over a third of each period, 0 over a third, a
/// ramp between.
fn edge_cover(x: u32) -> f32 {
    let s = (2.0 * std::f32::consts::PI * x as f32 / EDGE_PERIOD).sin();
    (0.5 + 0.75 * s).clamp(0.0, 1.0)
}

/// The face's fixed draw against the edge row's cover (the tufts' own draw).
fn edge_keeps(site: Site) -> bool {
    (cubarium::voxel::tufts::face_draw(site) as f32) < edge_cover(site.x)
}

fn load(dir: &Path) -> Result<(World, Flora, Fauna)> {
    let s = cubarium_session::store::load_save(dir)?;
    Ok((s.world, s.flora, s.fauna))
}

/// A stand cured as the sim cures one (`step::cure`): `cure_shed` of its foliage shed from
/// the top foliage layer down.
fn cure(config: &FloraConfig, s: &mut Stand) {
    if s.cured {
        return;
    }
    let sc = config.species(s.species);
    let mut shed = (sc.cure_shed.clamp(0.0, 1.0) * s.foliage).max(0.0);
    let n = sc.foliage_layer_count(s.wood).min(s.layer_stock.len());
    for i in (0..n).rev() {
        let t = shed.min(s.layer_stock[i]);
        s.layer_stock[i] -= t;
        shed -= t;
    }
    s.foliage = s.layer_stock[..n].iter().sum();
    s.cured = true;
    s.dry_s = 0.0;
}

/// A stand grazed to its floors: every foliage layer at `graze_refuge` of its capacity.
fn graze(config: &FloraConfig, s: &mut Stand) {
    let layers = cubarium_voxel_flora::layers_of(config, s, config.voxel_m);
    for l in &layers {
        if let Some(i) = l.foliage_index {
            s.layer_stock[i] = s.layer_stock[i].min(l.floor);
        }
    }
    let n = config.species(s.species).foliage_layer_count(s.wood).min(s.layer_stock.len());
    s.foliage = s.layer_stock[..n].iter().sum();
}

/// The flora with `stands` in place of its own, through the save's named codec.
fn with_stands(world: &World, flora: &Flora, stands: &[Stand]) -> Result<Flora> {
    let value = ciborium::Value::serialized(&stands.to_vec()).map_err(|e| anyhow::anyhow!("stands as a value: {e}"))?;
    with_flora_field(world, flora, "stands", value)
}

/// Change one field in a scratch copy, preserving the save format and all other stock.
fn with_flora_field(world: &World, flora: &Flora, field: &str, value: ciborium::Value) -> Result<Flora> {
    use ciborium::Value;
    let bytes = cubarium_voxel_flora::snapshot::encode(flora);
    let mut v: Value = cubarium_voxel::statecodec::decode(&bytes)?;
    let map = v.as_map_mut().context("envelope")?;
    let f = map.iter_mut().find(|(k, _)| k.as_text() == Some("flora")).context("no flora")?;
    let fm = f.1.as_map_mut().context("flora map")?;
    let s = fm.iter_mut().find(|(k, _)| k.as_text() == Some(field)).with_context(|| format!("no {field}"))?;
    s.1 = value;
    let bytes = cubarium_voxel::statecodec::encode(&v);
    cubarium_voxel_flora::snapshot::decode_in_world(&bytes, world)
}

/// Clear the seed mark triggers on the capture copy, keeping the seed stock and other marks.
fn without_seed_marks(world: &World, flora: &Flora) -> Result<Flora> {
    let mut ground = flora.view().ground.to_vec();
    for site in &mut ground {
        site.last_landing = None;
        site.sprouting = None;
        site.sprouting_fungus = None;
    }
    let value = ciborium::Value::Bytes(cubarium_voxel::statecodec::compact::encode(&ground));
    with_flora_field(world, flora, "ground", value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coarse_crown_keeps_its_surface_colour_above_dark_sides() {
        let cells = (0..2).flat_map(|x| (0..2).flat_map(move |z| [
            ([-2 + x, 0, 4 + z], 0, 0), ([-2 + x, 1, 4 + z], 1, 0),
        ]));
        let spec = ModelSpec {
            name: "two-layer crown".into(), finest: 0.125, anchor: [0.; 3],
            levels: 2, fill: Fill::Cover(0.5), rigged: false,
        };
        let mut model = Model::build(&spec, Grid::from_cells(cells), vec![
            Colour { base: [0.1; 3], emit: None }, Colour { base: [0.8; 3], emit: None },
        ]).unwrap();
        let before = model.levels[1].faces.clone();
        moss_crown_colours(&mut model);
        assert_eq!(before.len(), 6);
        for (old, new) in before.into_iter().zip(&model.levels[1].faces) {
            assert_eq!(old[0], new[0]);
            if old[0] >> 24 == 3 {
                assert_eq!(new[1], (old[1] & !0xfff) | 1);
            } else {
                assert_eq!(old, *new);
            }
        }
    }

    #[test]
    fn hiding_marks_keeps_the_seed_bank() -> Result<()> {
        let world = World::empty(cubarium_voxel::Config {
            width: 8, height: 8, depth: 8, ..Default::default()
        });
        let mut flora = Flora::new(FloraConfig::default());
        let site = Site { x: 2, y: 1, z: 2 };
        let species = Species::Velvetpad;
        assert!(flora.deposit_seeds(site, species, 1.0, 0.0, 0.0));
        let view = flora.view();
        let ground = view.ground_at(site).unwrap();
        assert_eq!(ground.seed_mark(view.tick, view.config), Some(species));

        let hidden = without_seed_marks(&world, &flora)?;
        let hidden = hidden.view();
        let hidden_ground = hidden.ground_at(site).unwrap();
        assert_eq!(hidden_ground.seed_mark(hidden.tick, hidden.config), None);
        assert_eq!(hidden_ground.seed_organic(species), ground.seed_organic(species));
        assert_eq!(ground.seed_mark(view.tick, view.config), Some(species));
        Ok(())
    }
}

/// The row's flora: the save's, its `species` stands edited as the row says.
fn row_flora(world: &World, flora: &Flora, row: Row, species: &[Species]) -> Result<Flora> {
    let config = flora.config().clone();
    match row {
        Row::Normal => Ok(flora.clone()),
        Row::Edge => {
            let mut f = flora.clone();
            let gone: Vec<_> = flora.view().stands.iter()
                .filter(|s| species.contains(&s.species) && !edge_keeps(s.site))
                .map(|s| (s.site, s.place))
                .collect();
            f.remove_stands(&gone);
            Ok(f)
        }
        Row::Straw | Row::Grazed => {
            let mut stands = flora.view().stands.to_vec();
            for s in stands.iter_mut().filter(|s| species.contains(&s.species)) {
                if row == Row::Straw { cure(&config, s) } else { graze(&config, s) }
            }
            with_stands(world, flora, &stands)
        }
    }
}

/// A linear colour as sRGB `0xRRGGBB`.
fn srgb_hex(c: [f32; 3]) -> u32 {
    let e = |v: f32| -> u32 {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (s * 255.0).round() as u32
    };
    (e(c[0]) << 16) | (e(c[1]) << 8) | e(c[2])
}

/// **The species' drawing colours as the app paints a ground-cover tuft today**
/// (`colours::plant`, the dossier recipe the stamp's model styles come from): its crown the
/// top band of its foliage, its heart that swatch's glint, its wood the springturf's deep
/// violet part (other species: the foliage's shadow at the lowest band), its straw the cured
/// colour of that crown (`colours::cured`). Not `stand.rs`'s `TURF_*` constants: the model
/// path does not paint with them.
fn colours(config: &FloraConfig, species: Species) -> Colours {
    // LOOK-MOSS: the mosses' accepted looks (AM-4, SC-4) were drawn with the stand's own
    // moss colours; the grass with the app's model colours below.
    if matches!(species, Species::Velvetpad | Species::Stonecushion) {
        use cubarium::voxel::stand as st;
        let (wood, crown, heart) = if species == Species::Velvetpad {
            (st::PAD_WOOD_SRGB, st::PAD_CROWN_SRGB, st::PAD_HEART_SRGB)
        } else {
            (st::CUSHION_WOOD_SRGB, st::CUSHION_CROWN_SRGB, st::CUSHION_HEART_SRGB)
        };
        let straw = config.species(species).cured_srgb;
        return Colours { wood, crown, heart, straw: if straw != 0 { straw } else { crown } };
    }
    use cubarium::voxel::colours::{BANDS, cured, plant};
    use cubarium::voxel::model::{Tag, named_index};
    let leaf = |material: u8, band: u8| plant(species, Tag::Foliage(0), material, band, false);
    let top = if species == Species::Springturf { leaf(named_index("p2"), BANDS - 1) } else { leaf(u8::MAX, BANDS - 1) };
    let wood = if species == Species::Springturf { leaf(named_index("violet"), BANDS - 1).body } else { leaf(u8::MAX, 0).shadow };
    let straw = config.species(species).cured_srgb;
    Colours {
        wood,
        crown: top.body,
        heart: top.glint,
        straw: if straw != 0 { cured(species, top, straw).body } else { top.body },
    }
}

/// A stand as the field will hold it on its own face (the conversion's mapping, plan §3.6):
/// cover 1, fill, size, cured, moisture, defence, stripped, parcel.
fn face_of(config: &FloraConfig, s: &Stand) -> FaceIn {
    let sc = config.species(s.species);
    let cap = sc.alpha * s.wood.max(0.0);
    let fill = if cap > 0.0 { (s.foliage / cap).clamp(0.0, 1.0) } else { 0.0 };
    let size = if sc.wood_max > 0.0 { (s.wood / sc.wood_max).clamp(0.0, 1.0) } else { 0.0 };
    let stripped = !cubarium_voxel_flora::layers_of(config, s, config.voxel_m)
        .iter()
        .filter(|l| l.foliage_index.is_some())
        .any(|l| l.edible() > 0.0);
    let w_frac = sc.propagule_split[0];
    let package = if w_frac > 0.0 { f64::from(sc.seed_mass.max(1)) * sc.alive_min / w_frac } else { 0.0 };
    FaceIn {
        site: s.site,
        species: s.species,
        cover: 1.0,
        fill: fill as f32,
        size: size as f32,
        cured: s.cured,
        moisture: s.moisture as f32,
        defence: s.defence as f32,
        stripped,
        parcel: if package > 0.0 { (s.parcel / package) as f32 } else { 0.0 },
        colours: colours(config, s.species),
    }
}

/// The covered faces of `species` for a row, with their neighbours.
struct Faces {
    faces: Vec<FaceIn>,
    /// By column, each support face's `y` and cover.
    columns: FxHashMap<(u32, u32), Vec<(u32, f32)>>,
    width: u32,
    depth: u32,
    wrap_z: bool,
}

impl Faces {
    fn of(flora: FloraView<'_>, species: &[Species], row: Row, width: u32, depth: u32, wrap_z: bool) -> Faces {
        let mut faces: Vec<FaceIn> = flora.stands.iter()
            .filter(|s| species.contains(&s.species))
            .map(|s| face_of(flora.config, s))
            .collect();
        for cell in flora.field.cells() {
            for stock in cell.stocks.iter().filter(|s| species.contains(&s.species) && s.cover > 0.0) {
                let mut stand = cubarium_voxel_flora::groundcover::drawn_stand(flora.config, cell, stock);
                match row { Row::Straw => cure(flora.config, &mut stand), Row::Grazed => graze(flora.config, &mut stand), _ => {} }
                let mut face = face_of(flora.config, &stand);
                face.cover = stock.cover as f32;
                faces.push(face);
            }
        }
        if row == Row::Edge {
            for f in &mut faces {
                f.cover *= edge_cover(f.site.x);
            }
            faces.retain(|f| f.cover > 0.0);
        }
        Self::from_faces(faces, width, depth, wrap_z)
    }

    fn from_faces(faces: Vec<FaceIn>, width: u32, depth: u32, wrap_z: bool) -> Self {
        let mut columns: FxHashMap<(u32, u32), Vec<(u32, f32)>> = FxHashMap::default();
        for f in &faces {
            columns.entry((f.site.x, f.site.z)).or_default().push((f.site.y, f.cover));
        }
        Faces { faces, columns, width, depth, wrap_z }
    }

    fn neighbours(&self, f: &FaceIn) -> Neighbours {
        let mut n = Neighbours { cover: [[0.0; 3]; 3], rise: [[NO_GROUND; 3]; 3] };
        for dz in -1i32..=1 {
            for dx in -1i32..=1 {
                let x = (f.site.x as i32 + dx).rem_euclid(self.width as i32) as u32;
                let mut z = f.site.z as i32 + dz;
                if self.wrap_z {
                    z = z.rem_euclid(self.depth as i32);
                }
                if z < 0 || z >= self.depth as i32 {
                    continue;
                }
                if let Some(col) = self.columns.get(&(x, z as u32))
                    && let Some(&(y, c)) = col.iter().min_by_key(|(y, _)| y.abs_diff(f.site.y))
                {
                    n.cover[(dz + 1) as usize][(dx + 1) as usize] = c;
                    n.rise[(dz + 1) as usize][(dx + 1) as usize] = (y as i64 - f.site.y as i64).clamp(-127, 127) as i8;
                }
            }
        }
        n
    }
}

/// Compare designs with identical stock on the same real ledge. The plot is a capture input only.
fn moss_plot(world: &World, config: &FloraConfig, sp: Species, row: Row, pose: Pose) -> Result<Faces> {
    use cubarium_voxel::Material;
    let c = world.config();
    let view = world.view();
    let mut faces = Vec::new();
    for dz in -8..=8 {
        for dx in -12..=12 {
            let x = (pose.focus[0].floor() as i32 + dx).rem_euclid(c.width as i32) as u32;
            let mut z = pose.focus[2].floor() as i32 + dz;
            if c.topology.wraps_z() { z = z.rem_euclid(c.depth as i32); }
            if !(0..c.depth as i32).contains(&z) { continue; }
            let z = z as u32;
            let Some(y) = view.nearest_support(x.into(), z, pose.focus[1] as u32, 4, 3) else { continue };
            let mat = view.material_at(x.into(),y,z);
            let substrate = match sp {
                Species::Stonecushion => matches!(mat, Material::Rock | Material::Bedrock),
                Species::Velvetpad => mat == Material::Soil,
                _ => false,
            };
            if !substrate || view.water_depth_m(x.into(),y,z) > 0.02 { continue; }
            let r = (dx as f32/11.).powi(2) + (dz as f32/7.).powi(2);
            let edge = if row == Row::Edge { (0.46 - dx as f32/5.5).clamp(0.,1.) } else { 1. };
            let cover = ((1.-r)*4.).clamp(0.,1.) * edge;
            if cover <= 0. { continue; }
            faces.push(FaceIn { site: Site { x,y,z }, species: sp, cover,
                size: 1., fill: if row == Row::Grazed { config.species(sp).graze_refuge as f32 } else { 1. },
                stripped: row == Row::Grazed, cured: row == Row::Straw, moisture: 1.,
                defence: 0., parcel: 0., colours: colours(config, sp) });
        }
    }
    ensure!(!faces.is_empty(), "no exposed substrate for {sp:?} at the plot focus");
    Ok(Faces::from_faces(faces, c.width, c.depth, c.topology.wraps_z()))
}

/// `species:dx:dz` of `--moss-plot-at`.
fn plot_at(p: &str) -> Result<(Species, i32, i32)> {
    let mut it = p.split(':');
    let sp = match it.next() {
        Some("velvetpad") => Species::Velvetpad,
        Some("stonecushion") => Species::Stonecushion,
        _ => bail!("moss plot {p}: velvetpad or stonecushion"),
    };
    let dx = it.next().context("moss plot dx")?.parse()?;
    let dz = it.next().context("moss plot dz")?.parse()?;
    Ok((sp, dx, dz))
}

/// **Today's stand cells** of `species` by the face whose stand placed them (the control's
/// input): the stamp's own rebuild over those stands alone.
fn today_cells(world: &World, flora: &Flora, lib: &cubarium::voxel::model::ModelLibrary, species: &[Species]) -> FxHashMap<Site, Vec<Cell>> {
    let c = world.config();
    let mine: Vec<Stand> = flora.view().stands.iter().filter(|s| species.contains(&s.species)).copied().collect();
    let view = FloraView { stands: &mine, ground: &[], burrs: &[], ..flora.view() };
    let mut stands = Stands::empty(c.width, c.height, c.depth);
    stands.track_owners();
    stands.rebuild_with(&world.view(), view, lib);
    let mut out: FxHashMap<Site, Vec<Cell>> = FxHashMap::default();
    let (w, d) = (c.width as i64, c.depth as i64);
    let wrap_z = c.topology.wraps_z();
    for (x, y, z) in stands.cells() {
        let part = stands.at(i64::from(x), i64::from(y), z);
        let Some(style) = stands.style(part) else { continue };
        let rgb = match part {
            Part::Trunk(_) => style.wood,
            Part::Crown { heart: true, .. } => style.heart,
            Part::Crown { .. } => style.crown,
            _ => continue,
        };
        let Some(k) = stands.owner(i64::from(x), y, z) else { continue };
        let Some(s) = mine.get(k) else { continue };
        let dx = (i64::from(x) - i64::from(s.site.x) + w / 2).rem_euclid(w) - w / 2;
        let mut dz = i64::from(z) - i64::from(s.site.z);
        if wrap_z {
            dz = (dz + d / 2).rem_euclid(d) - d / 2;
        }
        out.entry(s.site).or_default().push(Cell {
            at: [dx as i32, y as i32 - s.site.y as i32 - 1, dz as i32],
            rgb: srgb_hex(rgb),
        });
    }
    out
}

/// Projected pixels of one world voxel at `p` (0 behind the eye), and whether `p` falls in
/// the picture grown by `margin` of its size.
fn project(view: &CoreView, fov_y_deg: f32, height: u32, p: [f32; 3], margin: f32) -> (f32, bool) {
    let d = [p[0] - view.eye[0], p[1] - view.eye[1], p[2] - view.eye[2]];
    let depth = d[0] * view.forward[0] + d[1] * view.forward[1] + d[2] * view.forward[2];
    if depth <= 0.5 {
        return (0.0, false);
    }
    let px = height as f32 / (2.0 * (fov_y_deg.to_radians() * 0.5).tan() * depth);
    let m = view.view_proj;
    let clip: Vec<f32> = (0..4).map(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r]).collect();
    let inside = clip[3] > 0.0 && (0..2).all(|i| (clip[i] / clip[3]).abs() <= 1.0 + margin);
    (px, inside)
}

/// One brick's drawing for one candidate: its model and what it holds.
struct Brick {
    pos: [f32; 3],
    model: Model,
    faces: usize,
    near_cells: usize,
    mid_cells: usize,
    far_cells: usize,
    /// Quads per level, finest first.
    quads: Vec<usize>,
}

/// The palette index of each cell's colour, the palette grown as new colours come.
fn grid_of(cells: &[([i32; 3], u32, u8)], palette: &mut Vec<u32>, index: &mut FxHashMap<u32, u16>) -> Grid {
    Grid::from_cells(cells.iter().map(|&(p, rgb, height)| {
        let i = *index.entry(rgb).or_insert_with(|| {
            palette.push(rgb);
            (palette.len() - 1) as u16
        });
        (p, i, height)
    }))
}

/// When a group of fine cubes becomes one coarse cube, its internal side
/// material usually wins the volume vote. Colour the upward face from the
/// actual upward faces in that volume; retain the darker sides and all geometry.
fn moss_crown_colours(model: &mut Model) {
    let Some((fine, coarser)) = model.levels.split_first_mut() else { return; };
    let index = |word: u32, origin: [i32; 3]| {
        std::array::from_fn(|i| origin[i] + ((word >> (i * 8)) & 255) as i32)
    };
    let origin = fine.origin.map(|v| (v / fine.size).round() as i32);
    for (k, level) in coarser.iter_mut().enumerate() {
        let scale = 1 << (k + 1);
        let mut tops: FxHashMap<[i32; 3], Vec<u16>> = FxHashMap::default();
        for &[word, material] in &fine.faces {
            if word >> 24 == 3 {
                let at: [i32; 3] = index(word, origin);
                tops.entry(at.map(|a| a.div_euclid(scale))).or_default().push((material & 0xfff) as u16);
            }
        }
        let lo = level.origin.map(|v| (v / level.size).round() as i32);
        for [word, material] in &mut level.faces {
            if *word >> 24 != 3 { continue; }
            if let Some(samples) = tops.get_mut(&index(*word, lo)) {
                // The upper median keeps a sunlit fold. A lone speckle normally
                // has too little surface area to recolour the entire coarse cube.
                let mid = samples.len() / 2;
                let (_, palette_index, _) = samples.select_nth_unstable_by_key(mid, |&i| {
                    let [r, g, b] = model.palette[usize::from(i)].base;
                    ((0.2126 * r + 0.7152 * g + 0.0722 * b).to_bits(), i)
                });
                *material = (*material & !0xfff) | u32::from(*palette_index);
            }
        }
    }
}

fn is_moss(species: Species) -> bool {
    matches!(species, Species::Velvetpad | Species::Stonecushion)
}

/// COVER-MERGE: a moss look drawn through the grass's layered levels (eighth, quarter and
/// half voxel, blended by on-screen size), with its coarse occupancy.
fn moss_levels(look: &dyn CoverLook) -> Option<f32> {
    cover_looks::moss::cushions::coarse_occupancy(look.name())
}

/// Whether a look is drawn through the layered levels (the AG-8 meadow and the mosses).
fn layered_look(look: &dyn CoverLook) -> bool {
    look.meadow().is_some_and(|m| m.layered) || moss_levels(look).is_some()
}

/// A group of faces drawn as one fine instance: a 16x16-column brick that may draw near
/// (its faces within 24 rows; 16 rather than the vine's 8 so the instances fit the fine
/// pass's figure slots beside the app's animals), or a 64x64-column block drawn mid only (within 128 rows).
/// Mid-only blocks are larger so the instances fit the fine pass's figure slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Key {
    x: u32,
    z: u32,
    band: u32,
    near: bool,
    quarter: bool,
}

impl Key {
    fn id(&self) -> u64 {
        (u64::from(self.x) << 23) | (u64::from(self.z) << 7) | (u64::from(self.band) << 2) | (u64::from(self.quarter) << 1) | u64::from(self.near)
    }
}

/// Build one candidate's brick over `faces` (all in the brick's columns), `wind` the
/// breeze each face sees.
fn brick(look: &dyn CoverLook, faces: &[(FaceIn, Neighbours)], env: &Env<'_>, wind: &(dyn Fn(Site) -> f32 + Sync), key: Key, world: &World) -> Result<Option<Brick>> {
    if let Some(occupancy) = moss_levels(look) {
        return moss_brick(look, occupancy, faces, env, key, world);
    }
    let view = world.view();
    let c = world.config();
    let mut out = Vec::new();
    let painted = look.meadow().is_some();
    let mut levels: Vec<(i32, Vec<([i32; 3], u32, u8)>)> = Vec::new();
    let layered = look.meadow().filter(|m| m.layered);
    let mut scales = Vec::new();
    if key.near && look.has_near() { scales.push(8); }
    if layered.is_some() {
        if key.quarter { scales.push(4); }
        scales.push(2);
    } else {
        scales.push(1);
    }
    for s in scales {
        let mut cells = Vec::new();
        for (f, nb) in faces {
            out.clear();
            let env = Env { wind: wind(f.site), ..*env };
            if let Some(m) = layered.filter(|_| s < 8) {
                m.clump(f, s, &mut out);
            } else {
                look.cells(f, nb, if s == 8 { Level::Near } else { Level::Mid }, &env, &mut out);
            }
            for cell in &out {
                let p = [
                    f.site.x as i32 * s + cell.at[0],
                    (f.site.y as i32 + 1) * s + cell.at[1],
                    f.site.z as i32 * s + cell.at[2],
                ];
                // Never through the ground: a cell whose world voxel is solid is dropped.
                let (wx, wy, mut wz) = (p[0].div_euclid(s), p[1].div_euclid(s), p[2].div_euclid(s));
                if c.topology.wraps_z() {
                    wz = wz.rem_euclid(c.depth as i32);
                }
                if wy < 0 || wy >= c.height as i32 || wz < 0 || wz >= c.depth as i32 {
                    continue;
                }
                if view.is_solid(i64::from(wx), wy as u32, wz as u32) {
                    continue;
                }
                let mut tag = if painted { cell.at[1] as u8 } else { 0 };
                if layered.is_some() {
                    // Four bits for height, two for sickle tips crossing the support edge.
                    debug_assert!(tag < 16);
                    tag |= u8::from(!(0..s).contains(&cell.at[0])) << 4;
                    tag |= u8::from(!(0..s).contains(&cell.at[2])) << 5;
                }
                cells.push(([p[0] - key.x as i32 * s, p[1], p[2] - key.z as i32 * s], cell.rgb, tag));
            }
        }
        if !cells.is_empty() {
            levels.push((s, cells));
        }
    }
    if levels.is_empty() {
        return Ok(None);
    }
    let mut palette = Vec::new();
    let mut index = FxHashMap::default();
    let grids: Vec<(i32, Grid, usize)> = levels.iter().map(|(s, cells)| (*s, grid_of(cells, &mut palette, &mut index), cells.len())).collect();
    let colours: Vec<Colour> = palette.iter().map(|&rgb| Colour { base: srgb_linear(rgb), emit: None }).collect();
    let mut model: Option<Model> = None;
    let (mut near_cells, mut mid_cells, mut far_cells) = (0, 0, 0);
    for (s, grid, n) in grids {
        match s { 8 => near_cells = n, 2 => far_cells = n, _ => mid_cells = n }
        let spec = ModelSpec {
            name: look.name().into(),
            finest: 1.0 / s as f32,
            anchor: [0.0; 3],
            levels: if s == 1 || painted { 1 } else { 3 },
            fill: Fill::Ball,
            // Keep the joint faces revealed by sliding adjacent fine tiers.
            // Their bone bytes carry heights, and the draw itself is unrigged.
            rigged: layered.is_some() && s == 8,
        };
        let mut m = Model::build(&spec, grid, colours.clone()).map_err(|e| anyhow::anyhow!("{} at {key:?}: {e}", look.name()))?;
        m.rigged = false;
        model = Some(match model {
            None => m,
            Some(mut a) => {
                let d = ((a.centre[0] - m.centre[0]).powi(2) + (a.centre[1] - m.centre[1]).powi(2) + (a.centre[2] - m.centre[2]).powi(2)).sqrt();
                a.radius = a.radius.max(d + m.radius);
                a.top = a.top.max(m.top);
                a.levels.extend(m.levels);
                a
            }
        });
    }
    let model = model.expect("a level");
    let quads = model.levels.iter().map(|l| l.faces.len()).collect();
    Ok(Some(Brick { pos: [key.x as f32, 0.0, key.z as f32], model, faces: faces.len(), near_cells, mid_cells, far_cells, quads }))
}

/// COVER-MERGE: a moss brick through the grass's level machinery. Its accepted near cells
/// (eighths) are the finest level; the quarter- and half-voxel levels are made from them as
/// LOOK-MOSS made its coarse levels (occupancy `occupancy`, each coarse top coloured from the
/// fine tops it covers), with each coarse voxel's bone byte its height above its support in
/// that level's cells, so the fine pass blends the levels by on-screen size as it does the
/// meadow's (eighths at 20+ px, quarters 6.5-12, halves at 3 or less) and lowers each toward
/// its support as it fades. A level no view shows (key) is left out; an empty last level lets
/// the pass end on the terrain's moss paint.
fn moss_brick(look: &dyn CoverLook, occupancy: f32, faces: &[(FaceIn, Neighbours)], env: &Env<'_>, key: Key, world: &World) -> Result<Option<Brick>> {
    let view = world.view();
    let c = world.config();
    let s = cover_looks::NEAR;
    let mut out = Vec::new();
    let mut cells = Vec::new();
    for (f, nb) in faces {
        out.clear();
        look.cells(f, nb, Level::Near, env, &mut out);
        for cell in &out {
            let p = [f.site.x as i32 * s + cell.at[0], (f.site.y as i32 + 1) * s + cell.at[1], f.site.z as i32 * s + cell.at[2]];
            let (wx, wy, mut wz) = (p[0].div_euclid(s), p[1].div_euclid(s), p[2].div_euclid(s));
            if c.topology.wraps_z() { wz = wz.rem_euclid(c.depth as i32); }
            if wy < 0 || wy >= c.height as i32 || wz < 0 || wz >= c.depth as i32 { continue; }
            if view.is_solid(i64::from(wx), wy as u32, wz as u32) { continue; }
            debug_assert!((0..16).contains(&cell.at[1]));
            cells.push(([p[0] - key.x as i32 * s, p[1], p[2] - key.z as i32 * s], cell.rgb, cell.at[1].clamp(0, 15) as u8));
        }
    }
    if cells.is_empty() { return Ok(None); }
    let mut palette = Vec::new();
    let mut index = FxHashMap::default();
    let grid = grid_of(&cells, &mut palette, &mut index);
    let colours: Vec<Colour> = palette.iter().map(|&rgb| Colour { base: srgb_linear(rgb), emit: None }).collect();
    let spec = ModelSpec { name: look.name().into(), finest: 1.0 / s as f32, anchor: [0.0; 3], levels: 3,
        fill: Fill::Cover(occupancy), rigged: false };
    let mut model = Model::build(&spec, grid, colours).map_err(|e| anyhow::anyhow!("{} at {key:?}: {e}", look.name()))?;
    moss_crown_colours(&mut model);
    // A coarse voxel's children share one support (a world voxel holds whole quarter and half
    // cells), so its height in its own cells is the eighth height shifted down by its level.
    for (k, level) in model.levels.iter_mut().enumerate().skip(1) {
        for face in &mut level.faces {
            let bone = ((face[1] >> 12) & 15) >> k;
            face[1] = (face[1] & !(63 << 12)) | (bone << 12);
        }
    }
    // The contact face of a cube sitting directly on its support is buried (LOOK-MOSS).
    let fine = &mut model.levels[0];
    let min = fine.origin.map(|v| (v * 8.).round() as i32);
    fine.faces.retain(|face| {
        let p = face[0];
        if p >> 24 != 2 { return true; }
        let y = min[1] + ((p >> 8) & 255) as i32;
        if y % 8 != 0 || y < 8 { return true; }
        let x = i64::from(key.x) + i64::from(min[0] + (p & 255) as i32).div_euclid(8);
        let z = (key.z as i32 + (min[2] + ((p >> 16) & 255) as i32).div_euclid(8)).rem_euclid(c.depth as i32) as u32;
        !view.is_solid(x, (y / 8 - 1) as u32, z)
    });
    let near_cells = if key.near { cells.len() } else { 0 };
    let (mid_cells, far_cells) = (model.levels[1].voxels, model.levels[2].voxels);
    if !key.quarter { model.levels.remove(1); }
    if !key.near { model.levels.remove(0); }
    model.levels.push(cubarium_gpu::fine::Level { size: 1., origin: [0.; 3], dims: [0; 3], voxels: 0, faces: Vec::new(), skin: Vec::new() });
    let quads = model.levels.iter().map(|l| l.faces.len()).collect();
    Ok(Some(Brick { pos: [key.x as f32, 0.0, key.z as f32], model, faces: faces.len(), near_cells, mid_cells, far_cells, quads }))
}

/// The faces' groups a set of views sees: each 8x8 brick whose middle falls in some view
/// (grown by a margin) is kept, near when some view's voxel there is large enough for a
/// level finer than a world voxel (by a quarter level's margin); mid-only bricks are merged
/// into 64x64 blocks.
fn groups(faces: &Faces, views: &[CoreView], fov: f32, height: u32, fine_target_px: Option<f32>, near_brick: u32, looks: &[Arm]) -> BTreeMap<Key, Vec<(FaceIn, Neighbours)>> {
    let all = || looks.iter().flat_map(|a| a.looks());
    let layered = all().any(layered_look);
    let legacy_paint = all().any(|l| l.meadow().is_some_and(|m| !m.layered));
    let ordinary = all().any(|l| l.meadow().is_none() && moss_levels(l).is_none());
    let mut by8: BTreeMap<(u32, u32), Vec<&FaceIn>> = BTreeMap::new();
    for f in &faces.faces {
        by8.entry((f.site.x / 8 * 8, f.site.z / 8 * 8)).or_default().push(f);
    }
    let mut out: BTreeMap<Key, Vec<(FaceIn, Neighbours)>> = BTreeMap::new();
    for (&(x, z), list) in &by8 {
        let y = list.iter().map(|f| f.site.y as f32).sum::<f32>() / list.len() as f32 + 1.0;
        let (mut any, mut near, mut quarter) = (false, false, false);
        let rise = list.iter().map(|f| (f.site.y as f32 + 1.0 - y).abs()).fold(0.0, f32::max);
        let radius = (32.0 + rise*rise).sqrt() + 2.0;
        // Each lap of the ring a view may see it on (x always wraps; z when the world does).
        let (w, d) = (faces.width as f32, faces.depth as f32);
        let zl: &[f32] = if faces.wrap_z { &[-1.0, 0.0, 1.0] } else { &[0.0] };
        for v in views {
            for lx in [-1.0f32, 0.0, 1.0] {
                for &lz in zl {
                    let centre = [x as f32 + 4.0 + lx * w, y, z as f32 + 4.0 + lz * d];
                    let (px, inside) = project(v, fov, height, centre, 0.25);
                    // LOOK-MOSS: at a close camera a brick's middle may be out of the picture
                    // while its columns are in it.
                    let low = list.iter().map(|f| f.site.y).min().unwrap_or(0) as f32;
                    let high = list.iter().map(|f| f.site.y).max().unwrap_or(0) as f32 + 2.0;
                    let seen = inside || px > 0.0 && cubarium_gpu::wgpu_backend::mesh_core::in_view(&v.view_proj,
                        [centre[0] - 4.0, low, centre[2] - 4.0], [centre[0] + 4.0, high, centre[2] + 4.0]);
                    if seen {
                        any = true;
                        near |= fine_target_px.is_some_and(|target| ordinary && ideal_level(px, 0.125, target) < 2.75
                            || legacy_paint && meadow::relief(px) > 0.0);
                        if layered {
                            let focal = height as f32 / (2.0*(0.5*fov.to_radians()).tan());
                            let closest = focal / (focal/px - radius).max(0.5);
                            near |= fine_target_px.is_some() && closest > meadow::BANDS[2];
                            quarter |= closest > meadow::BANDS[0];
                        }
                    }
                }
            }
        }
        if !any {
            continue;
        }
        for f in list {
            let key = if near {
                Key { x: f.site.x / near_brick * near_brick, z: f.site.z / near_brick * near_brick, band: f.site.y / 24, near, quarter }
            } else {
                let (side, band) = if layered { (16, 32) } else { (64, 128) };
                Key { x: f.site.x / side * side, z: f.site.z / side * side, band: f.site.y / band, near, quarter }
            };
            out.entry(key).or_default().push((**f, faces.neighbours(f)));
        }
    }
    out
}

/// Render `frames` frames of `view` (the fine clock stepping), the last one's pixels.
fn settle(gpu: &cubarium_gpu::Gpu, r: &cubarium_gpu::VoxelRenderer, core: &mut RenderCore, view: &CoreView, look: CoreLook, size: (u32, u32), frames: u32) -> Result<Vec<u8>> {
    core.reset_history();
    let mut rgba = Vec::new();
    for i in 0..frames {
        core.set_fine_clock(f64::from(i) * 0.1);
        rgba = core.render(gpu, r, view, look, size)?.0;
    }
    Ok(rgba)
}

fn write_png(path: &Path, size: (u32, u32), rgba: &[u8]) -> Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let pending = path.with_extension(format!("{}.partial.png", std::process::id()));
    cubarium_gpu::target::write_png(&pending, size.0, size.1, rgba)?;
    Ok(std::fs::rename(pending, path)?)
}

/// Install `flora` paused, the app's fine models on, the first frame drawn.
fn open(args: &Args, root: &Path, world: World, flora: Flora, fauna: Fauna, size: (u32, u32)) -> Result<Live> {
    let t0 = Instant::now();
    let mut live = Live::open(&root.join(&args.config), root, size, world, flora, fauna, true)?;
    if let Some(mode) = args.antialiasing {
        live.host.set_antialiasing(mode);
    }
    if let Some(ratio) = args.render_ratio {
        live.host.set_render_ratio(ratio);
    }
    live.host.set_fine_enabled(true);
    let at = live.pause_at(None, Duration::from_secs(200))?;
    live.first_frame(Duration::from_secs(200))?;
    eprintln!("cover_look_capture: installed and paused at tick {at} after {:.1} s", t0.elapsed().as_secs_f64());
    Ok(live)
}

fn render_ratio(value: &str) -> Result<f32, String> {
    value.parse::<f32>().ok().filter(|r| (1.0..=2.0).contains(r))
        .ok_or_else(|| "render ratio must be between 1 and 2".to_owned())
}

/// Report the frozen look and the actual scene texture from the first film frame.
fn log_film_sampling(core: &RenderCore, look: CoreLook, output: (u32, u32)) -> Result<()> {
    let outputs = core.outputs().context("no rendered film frame")?;
    let scene = outputs.depth.texture().size();
    let ratio = look.temporal.map_or(1.0, |settings| settings.render_ratio);
    eprintln!("cover_look_capture: primary={:?} temporal={} render_ratio={ratio} scene={}x{} output={}x{}",
        look.primary, look.temporal.is_some(), scene.width, scene.height, output.0, output.1);
    Ok(())
}

#[test]
fn capture_ratio_rejects_invalid_scene_scales() {
    assert_eq!(render_ratio("1.25"), Ok(1.25));
    for invalid in ["0.99", "2.01", "NaN", "inf", "half"] {
        assert!(render_ratio(invalid).is_err());
    }
}

/// A film's camera at `t` seconds of `length`: an orbit of the first pose at 12 degrees a
/// second, or a zoom from the first pose through the second to the third (zoom eased in
/// log, the focus moving in the second half).
fn film_camera(film: &str, poses: &[Pose], t: f32, length: f32) -> CoreCamera {
    match film {
        "orbit-zoom" => {
            let p = poses[0];
            let orbit = 0.56 * length;
            let yaw = p.yaw + 36.0 * (t.min(orbit) / orbit * std::f32::consts::FRAC_PI_2).sin();
            let u = ((t - orbit) / (length - orbit)).clamp(0.0, 1.0);
            let zoom = p.zoom * (poses.last().unwrap().zoom / p.zoom).powf(u * u * (3.0 - 2.0 * u));
            CoreCamera::perspective(p.focus, yaw, p.pitch, p.fov, zoom)
        }
        "wind" => poses[0].camera(),
        "orbit" => {
            let p = poses[0];
            CoreCamera::perspective(p.focus, p.yaw + 12.0 * t, p.pitch, p.fov, p.zoom)
        }
        _ => {
            let s = (t / length).clamp(0.0, 1.0);
            let s = s * s * (3.0 - 2.0 * s);
            let (a, b, u) = if s < 0.5 { (poses[0], poses[1], s * 2.0) } else { (poses[1], poses[2], s * 2.0 - 1.0) };
            let zoom = a.zoom * (b.zoom / a.zoom).powf(u);
            let focus = [0, 1, 2].map(|i| a.focus[i] + (b.focus[i] - a.focus[i]) * u);
            CoreCamera::perspective(focus, a.yaw, a.pitch, a.fov, zoom)
        }
    }
}

/// A lossless film of one arm, piped to ffmpeg frame by frame.
struct Film {
    child: std::process::Child,
    input: std::process::ChildStdin,
    pending: PathBuf,
    destination: PathBuf,
}

impl Film {
    fn new(path: &Path, size: (u32, u32)) -> Result<Film> {
        use std::process::{Command, Stdio};
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let pending = path.with_extension(format!("{}.partial.mp4", std::process::id()));
        let mut child = Command::new("ffmpeg")
            .args(["-nostdin", "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", size.0, size.1), "-r", "60", "-i", "-",
                "-c:v", "libx264", "-preset", "ultrafast", "-qp", "0", "-pix_fmt", "yuv444p", "-threads", "4"])
            .arg(&pending)
            .stdin(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().context("film input")?;
        Ok(Film { child, input, pending, destination: path.to_owned() })
    }
    fn push(&mut self, rgba: &[u8]) -> Result<()> {
        use std::io::Write;
        Ok(self.input.write_all(rgba)?)
    }
    fn finish(self) -> Result<()> {
        drop(self.input);
        let mut child = self.child;
        ensure!(child.wait()?.success(), "ffmpeg failed");
        Ok(std::fs::rename(self.pending, self.destination)?)
    }
}

/// The breeze seconds at which the focus column `x` is in the middle of a packet's hold.
fn breeze_t0(b: &cubarium_gpu::plants::Breeze, x: f32, width: u32) -> f64 {
    f64::from(b.sweeps) * b.period_s * f64::from(x / width as f32) + b.rise_s + 0.5 * b.hold_s
}

/// The models and instances of one candidate over `groups`, appended to the app's.
struct Drawn {
    models: Vec<Model>,
    instances: Vec<FineInstance>,
    counts: serde_json::Map<String, serde_json::Value>,
}

fn draw_look(look: &dyn CoverLook, li: usize, groups: &BTreeMap<Key, Vec<(FaceIn, Neighbours)>>, env: &Env<'_>, wind: &(dyn Fn(Site) -> f32 + Sync),
             world: &World, app: (&[Model], &[FineInstance]), view: &CoreView, fov: f32, height: u32, target_px: f32) -> Result<Drawn> {
    use rayon::prelude::*;
    // COVER-MERGE: in an arm of several looks each face is drawn by its own species' look.
    let own: BTreeMap<Key, Vec<(FaceIn, Neighbours)>> = groups.iter()
        .map(|(k, v)| (*k, v.iter().filter(|(f, _)| look.name() == "control" || look.species().contains(&f.species)).copied().collect::<Vec<_>>()))
        .filter(|(_, v)| !v.is_empty()).collect();
    let groups = &own;
    let keys: Vec<&Key> = groups.keys().collect();
    let built: Vec<Result<Option<Brick>>> = keys.par_iter().map(|k| brick(look, &groups[*k], env, wind, **k, world)).collect();
    let mut models = app.0.to_vec();
    let mut instances = app.1.to_vec();
    let (mut faces, mut near_cells, mut mid_cells, mut drawn, mut bricks) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut quads = [0usize; 4];
    let mut far_cells = 0;
    let layered = layered_look(look);
    let moss = moss_levels(look).is_some();
    for (k, b) in keys.iter().zip(built) {
        let Some(b) = b? else { continue };
        bricks += 1;
        faces += b.faces;
        near_cells += b.near_cells;
        mid_cells += b.mid_cells;
        far_cells += b.far_cells;
        for (level, q) in b.model.levels.iter().zip(&b.quads) {
            let slot = match (1.0 / level.size).round() as i32 { 8 => 0, 4 => 1, 2 => 2, _ => 3 };
            quads[slot] += q;
        }
        // The level the pass picks here by its own rule, from the anchor's voxel (estimate).
        let px = [-1.0f32, 0.0, 1.0].iter()
            .map(|lx| project(view, fov, height, [b.pos[0] + 4.0 + lx * world.config().width as f32, b.model.centre[1], b.pos[2] + 4.0], 0.0))
            .filter(|p| p.1).map(|p| p.0).fold(0.0f32, f32::max);
        let lvl = ideal_level(px, b.model.finest, target_px).round().clamp(0.0, (b.model.levels.len() - 1) as f32) as usize;
        if layered && px > 0.0 {
            let weights = meadow::weights(px);
            drawn += b.model.levels.iter().filter(|l| {
                let band = if l.size < 0.25 { 0 } else if l.size < 0.5 { 1 } else { 2 };
                weights[band] > 0.0
            }).map(|l| l.faces.len()).sum::<usize>();
        } else if look.meadow().is_none() && !moss || !layered && meadow::relief(px) > 0.0 {
            drawn += b.quads[lvl];
        }
        instances.push(FineInstance {
            key: (1 << 61) | ((li as u64) << 40) | k.id(),
            model: models.len(),
            place: if look.meadow().is_some() || moss { FinePlace::Meadow { pos: b.pos, layered, still: moss } } else { FinePlace::Free { pos: b.pos, heading: std::f32::consts::FRAC_PI_2 } },
        });
        models.push(b.model);
    }
    let mut counts = serde_json::Map::new();
    for (k, v) in [
        ("faces", faces), ("candidate_faces", groups.values().map(Vec::len).sum()),
        ("near_faces", groups.iter().filter(|(k, _)| k.near && look.has_near()).map(|(_, v)| v.len()).sum()),
        ("instances", bricks), ("near_cells", near_cells), ("mid_cells", mid_cells), ("far_cells", far_cells),
        ("quads_eighth", quads[0]), ("quads_quarter", quads[1]), ("quads_half", quads[2]), ("quads_mid", quads[3]),
        ("quads_drawn_estimate", drawn),
    ] {
        counts.insert(k.into(), v.into());
    }
    if let Some(m) = look.meadow() {
        let paints = groups.values().flatten().filter(|(f, _)| m.ground(f) != 0).count();
        counts.insert("ground_paint_records".into(), paints.into());
    }
    Ok(Drawn { models, instances, counts })
}

/// An arm: a candidate and the breeze it sees (`--looks G-D:still` draws G-D in still air).
struct Arm<'a> {
    look: &'a dyn CoverLook,
    /// COVER-MERGE: further looks drawn together with `look` (`--looks AG-8+AM-4`).
    with: Vec<&'a dyn CoverLook>,
    name: String,
    wind: f32,
    /// A painted meadow's fixed strength (`--wind`, or 0 for `:still`); `None` follows the weather.
    meadow_wind: Option<f32>,
}

impl<'a> Arm<'a> {
    fn looks(&self) -> impl Iterator<Item = &'a dyn CoverLook> + '_ {
        std::iter::once(self.look).chain(self.with.iter().copied())
    }
}

/// Every look of `arm` over `groups`, each appended to the models and instances before it.
fn draw_arm(arm: &Arm<'_>, li: usize, groups: &BTreeMap<Key, Vec<(FaceIn, Neighbours)>>, env: &Env<'_>, wind: &(dyn Fn(Site) -> f32 + Sync),
            world: &World, app: (&[Model], &[FineInstance]), view: &CoreView, fov: f32, height: u32, target_px: f32) -> Result<Drawn> {
    let mut d = draw_look(arm.look, li, groups, env, wind, world, app, view, fov, height, target_px)?;
    for (j, look) in arm.with.iter().enumerate() {
        let next = draw_look(*look, li + 8 * (j + 1), groups, env, wind, world, (&d.models, &d.instances), view, fov, height, target_px)?;
        for (k, v) in next.counts {
            d.counts.insert(format!("{}.{k}", look.name()), v);
        }
        d.models = next.models;
        d.instances = next.instances;
    }
    Ok(d)
}

/// The run's `[render.meadow]` overrides and weather wind over the app's look.
fn meadow_look(args: &Args, core: &mut RenderCore, mut look: CoreLook) -> CoreLook {
    let m = &mut look.meadow;
    for (knob, value) in [(&mut m.sheen, args.sheen), (&mut m.sheen_lift, args.sheen_lift),
        (&mut m.sheen_desaturate, args.sheen_desaturate), (&mut m.sheen_ceiling, args.sheen_ceiling)] {
        if let Some(v) = value { *knob = v; }
    }
    core.set_water_weather_wind(args.weather_wind);
    core.reset_water_weather();
    look
}

/// The arm's ground paint in one table: a meadow's flat paint and the mosses' quarter paint
/// (sixteen samples a support at quarter-voxel centres), each on its own species' faces.
fn paint_ground(gpu: &cubarium_gpu::Gpu, core: &mut RenderCore, arm: &Arm<'_>, faces: &Faces) -> Result<()> {
    use cubarium_gpu::wgpu_backend::render_core::meadow::{GroundPaint, GroundQuarters};
    let (mut flat, mut quarters) = (Vec::new(), Vec::new());
    let mut layered = false;
    for look in arm.looks() {
        let mine = || faces.faces.iter().filter(|f| look.species().contains(&f.species));
        if let Some(m) = look.meadow() {
            layered |= m.layered;
            flat.extend(mine().map(|f| GroundPaint { site: [f.site.x, f.site.y, f.site.z], rgba: m.ground(f) }));
        } else {
            quarters.extend(mine().filter_map(|f| {
                look.ground_colour(f, [0.5; 2])?;
                Some(GroundQuarters { site: [f.site.x, f.site.y, f.site.z], rgba: std::array::from_fn(|i| {
                    let uv = [i % 4, i / 4].map(|n| (n as f32 + 0.5) / 4.);
                    look.ground_colour(f, uv).unwrap_or(0)
                }) })
            }));
        }
    }
    let wind = if arm.looks().any(|l| l.meadow().is_some()) { arm.meadow_wind } else { Some(0.0) };
    core.set_ground(gpu, &flat, &quarters, wind, layered)
}

/// Arrange examples in a paused, disposable copy. Preserve animal size and species materials.
fn contrast_subjects(world: &World, flora: &mut Flora, fauna: &mut Fauna, pose: Pose) -> Result<()> {
    use cubarium_voxel_fauna::{Founder, BodySpec, Spot};
    let surface = |dx: i32, dz: i32| -> Result<Site> {
        let x = (pose.focus[0] as i32 + dx).rem_euclid(world.config().width as i32) as u32;
        let z = (pose.focus[2] as i32 + dz).clamp(0, world.config().depth as i32 - 1) as u32;
        Ok(Site { x, z, y: world.view().surface_y(i64::from(x), z).context("no ground at subject")? })
    };
    for (founder, dx, dz, heading) in [(Founder::Browser,-8,3,1.3), (Founder::Blind,8,-1,-1.2)] {
        let at = surface(dx, dz)?;
        fauna.place_body(world, flora, founder, Spot::Face(at), BodySpec { heading_rad: heading, ..Default::default() })
            .map_err(anyhow::Error::msg)?;
    }
    let at = surface(0, -1)?;
    if !flora.stands_at(at).iter().any(|s| s.species == Species::Glowcap) {
        let species = Species::Glowcap;
        let wood = flora.config().species(species).wood_max * 0.8;
        ensure!(flora.apply(world, cubarium_voxel_flora::Command::SeedOnFace { site: at, species, wood }),
            "could not stage a glowcap at {at:?}");
    }
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    ensure!(!args.counts_only || (!args.today && args.film.is_none() && !args.measure_4k),
        "counts require candidate stills without timing");
    ensure!(!args.measure_4k || (!args.today && args.film.is_none() && (args.width, args.height) == (3840, 2160)),
        "4K timestamps require 3840x2160 candidate stills");
    ensure!(args.near_brick > 0, "near bricks need at least one column");
    let root = std::env::current_dir()?;
    let size = (args.width, args.height);
    let poses: BTreeMap<String, Pose> = serde_json::from_slice(&std::fs::read(&args.cameras)?)?;
    let cams: Vec<(String, Pose)> = if args.camera.is_empty() {
        poses.into_iter().collect()
    } else {
        args.camera.iter().map(|n| Ok((n.clone(), *poses.get(n).with_context(|| format!("no camera {n}"))?))).collect::<Result<_>>()?
    };
    ensure!(!cams.is_empty(), "no camera");
    let rows: Vec<Row> = args.rows.iter().map(|r| Row::parse(r)).collect::<Result<_>>()?;
    let t0 = Instant::now();
    let (mut world, mut flora, mut fauna) = load(&args.save)?;
    if args.contrast { contrast_subjects(&world, &mut flora, &mut fauna, cams[0].1)?; }
    if args.expose_rock {
        use cubarium_voxel::{CellEdit, Material, sculpt::{Falloff, footprint}};
        let mut centres = Vec::new();
        let wrap = world.config().wrap();
        let focus = cams[0].1.focus;
        if args.moss_plot_at.is_empty() {
            ensure!(args.moss_species.as_deref() == Some("stonecushion"), "expose-rock needs a stonecushion plot");
            centres.push(wrap.col(focus[0].floor() as i64, focus[2].floor() as i64).context("plot outside world")?);
        }
        for p in &args.moss_plot_at {
            let (sp, dx, dz) = plot_at(p)?;
            if sp == Species::Stonecushion {
                centres.push(wrap.col(focus[0].floor() as i64 + i64::from(dx), focus[2].floor() as i64 + i64::from(dz)).context("plot outside world")?);
            }
        }
        let plot = footprint(wrap, &centres, 15, Falloff::Flat);
        let view = world.view();
        let mut edits = Vec::new();
        for (x, z, _) in plot.columns {
            let Some(top) = view.surface_y(x.into(), z) else { continue };
            for y in (0..=top).rev().take_while(|&y| view.material_at(x.into(), y, z) == Material::Soil) {
                edits.push(CellEdit { x: x.into(), y, z, material: Material::Air });
            }
        }
        world.apply_batch(&edits);
        // Digging releases the former soil's pore water into the cut. Drain only
        // those cells on the specimen copy so the exposed rock stays visible.
        let volume_m3 = world.config().voxel_volume();
        for edit in &edits {
            world.apply(cubarium_voxel::Command::RemoveWater { x: edit.x, y: edit.y, z: edit.z, volume_m3 });
        }
        eprintln!("cover_look_capture: exposed rock under {} soil cells at {centres:?}", edits.len());
    }
    let c = world.config();
    let mut meadows = [cover_looks::meadow::PAINTED, cover_looks::meadow::LAYERED];
    for meadow in &mut meadows {
        meadow.field.periods = [c.width, if c.topology.wraps_z() { c.depth } else { 0 }];
        if !args.meadow_scales.is_empty() {
            meadow.field.scales = args.meadow_scales.as_slice().try_into().context("supply three meadow scales")?;
        }
        if !args.meadow_weights.is_empty() {
            meadow.field.weights = args.meadow_weights.as_slice().try_into().context("supply three meadow weights")?;
        }
        ensure!(meadow.field.scales.iter().all(|s| s.is_finite() && *s >= 1.0)
            && meadow.field.weights.iter().all(|s| s.is_finite() && *s >= 0.0), "invalid meadow octaves");
    }
    // LOOK-MOSS's presets with this run's knobs and the world's wrap.
    let mut moss = Vec::new();
    for n in args.looks.iter().flat_map(|n| n.split('+')) {
        if let Some(mut arm) = cover_looks::moss::cushions::preset(n.trim_end_matches(":still")) {
            arm.field.periods = [c.width, if c.topology.wraps_z() { c.depth } else { 0 }];
            if arm.surface == cover_looks::moss::cushions::Surface::FoldedRosette {
                if let Some(scale) = args.rosette_scale {
                    ensure!((1.0..=3.0).contains(&scale), "rosette scale must be 1..3");
                    arm.spacing = scale * cover_looks::moss::cushions::STONE.spacing;
                }
            }
            if let (Some(v), cover_looks::moss::cushions::Surface::Hummocks { full_breadth }) =
                (args.hummock_breadth, &mut arm.surface)
            {
                ensure!((0.57..=1.).contains(&v), "hummock breadth must be 0.57..1");
                *full_breadth = v;
            }
            if let Some(v) = args.speckle_density {
                ensure!((0.0..=1.0).contains(&v), "speckle density must be 0..1");
                arm.speckle_density = v;
            }
            if let Some(v) = &args.speckle_blue {
                let v = v.trim_start_matches('#');
                ensure!(v.len() == 6, "expected six sRGB hex digits");
                arm.speckle_blue = u32::from_str_radix(v, 16)?;
            }
            if let Some(h) = args.speckle_height {
                ensure!((1..=8).contains(&h), "speckle height must be 1..8");
                arm.speckle_height = h;
            }
            moss.push(arm);
        }
    }
    let find = |base: &str| -> Result<&dyn CoverLook> {
        meadows.iter().find(|m| base == m.name()).map(|m| m as &dyn CoverLook)
            .or_else(|| moss.iter().find(|m| m.id == base).map(|m| m as &dyn CoverLook))
            .or_else(|| cover_looks::by_name(base)).with_context(|| format!("no candidate {base}"))
    };
    let arms: Vec<Arm> = args.looks.iter().map(|n| {
        let (base, still) = match n.strip_suffix(":still") { Some(b) => (b, true), None => (n.as_str(), false) };
        let mut parts = base.split('+');
        let look = find(parts.next().unwrap_or(base))?;
        let with = parts.map(&find).collect::<Result<Vec<_>>>()?;
        let meadowed = look.meadow().is_some() || with.iter().any(|l| l.meadow().is_some());
        let default_wind = if meadowed { 1.0 } else { 0.0 };
        let wind = if still { 0.0 } else { args.wind.unwrap_or(default_wind) };
        let meadow_wind = if still { Some(0.0) } else { args.wind };
        Ok(Arm { look, with, name: if still { format!("{base}-still") } else { base.to_string() }, wind, meadow_wind })
    }).collect::<Result<_>>()?;
    ensure!(args.today != !arms.is_empty(), "give --today or --looks");
    let species: Vec<Species> = if let Some(target) = &args.moss_species {
        let sp = if target == "velvetpad" { Species::Velvetpad } else { Species::Stonecushion };
        ensure!(arms.iter().all(|a| a.look.name() == "control" || a.look.species().contains(&sp)), "look belongs to another species");
        vec![sp]
    } else if arms.is_empty() { vec![Species::Springturf] } else {
        let mut s: Vec<Species> = arms.iter().flat_map(|a| a.looks().flat_map(|l| l.species().iter().copied()).collect::<Vec<_>>()).collect();
        s.sort_by_key(|s| s.index());
        s.dedup();
        s
    };
    ensure!(!args.moss_plot || (!args.today && species.len() == 1 && is_moss(species[0])), "moss plot needs one moss species");
    cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
    // The driver's pipeline cache kept between runs (each run is its own process).
    cubarium_gpu::pipeline_cache::set_dir(Some(std::env::var_os("COVER_LOOK_PIPELINE_CACHE")
        .map_or_else(|| PathBuf::from("/build/scratch/LOOK-GRASS/pipeline-cache"), PathBuf::from)));
    let flora = if args.hide_seed_marks { without_seed_marks(&world, &flora)? } else { flora };
    eprintln!("cover_look_capture: loaded {} in {:.1} s", args.save.display(), t0.elapsed().as_secs_f64());
    let vc: VoxelConfig = toml::from_str(&std::fs::read_to_string(root.join(&args.config))?)?;
    let breeze = vc.plants.wind.breeze();
    let breeze = &breeze;
    let film = args.film.clone();
    let fsize = if film.is_some() { (args.film_width, args.film_height) } else { size };
    let target_px = vc.render.fine.target_px(args.lod_rows.unwrap_or(fsize.1));
    let width = world.config().width;
    let tb = breeze_t0(breeze, cams[0].1.focus[0], width);
    let wind_at = |scale: f32, t: f64| move |site: Site| -> f32 {
        if scale <= 0.0 { 0.0 } else { scale * breeze.strength(f64::from(site.x) / f64::from(width), tb + t, [0.0; 3]) as f32 }
    };
    let film_len = if film.as_deref() == Some("orbit") { args.seconds.unwrap_or(7.0) } else { args.seconds.unwrap_or(8.0) };
    if film.as_deref() == Some("orbit-zoom") {
        ensure!(cams.len() >= 2 && film_len > 0.0, "orbit-zoom needs a close and a far camera and a positive duration");
    }
    let frames = (film_len * 60.0).round() as u32;
    let film_poses: Vec<Pose> = cams.iter().map(|c| c.1).collect();
    let film_dir = |arm: &str| -> PathBuf {
        args.film_dir.join(film.as_deref().unwrap_or("none")).join(format!("{arm}.mp4"))
    };

    if args.today {
        for &row in &rows {
            let f = row_flora(&world, &flora, row, &species)?;
            let mut live = open(&args, &root, world.clone(), f, fauna.clone(), fsize)?;
            if let Some(film) = &film {
                let cam = film_camera(film, &film_poses, 0.0, film_len);
                live.host.free_place(cam);
                live.run_for(0.5)?;
                live.host.with_frozen_free_view(cam, fsize, |gpu, r, core, look| {
                    let mut out = Film::new(&film_dir("today"), fsize)?;
                    core.reset_history();
                    for i in 0..frames {
                        let t = i as f32 / 60.0;
                        core.set_presentation_seconds(Some(f64::from(t)));
                        core.set_fine_clock(f64::from(t));
                        let view = film_camera(film, &film_poses, t, film_len).view(fsize);
                        out.push(&core.render(gpu, r, &view, look, fsize)?.0)?;
                        if i == 0 { log_film_sampling(core, look, fsize)?; }
                    }
                    out.finish()
                })?;
                eprintln!("cover_look_capture: film {film} today at {:.1} s", t0.elapsed().as_secs_f64());
                live.close();
                continue;
            }
            for (name, pose) in &cams {
                let cam = pose.camera();
                live.host.free_place(cam);
                live.run_for(0.5)?;
                let dir = args.out.join("panels").join(name).join(row.name());
                live.host.with_frozen_free_view(cam, size, |gpu, r, core, look| {
                    core.set_presentation_seconds(Some(0.0));
                    let view = cam.view(size);
                    for _ in 0..128 {
                        core.render(gpu, r, &view, look, size)?;
                        if !core.shadow_work_pending() { break; }
                    }
                    let rgba = settle(gpu, r, core, &view, look, size, STILL_FRAMES)?;
                    write_png(&dir.join("today.png"), size, &rgba)?;
                    let _ = cubarium_gpu::pipeline_cache::save(gpu);
                    if args.far_blocks {
                        let far = cubarium_gpu::wgpu_backend::render_core::life::plant_far::FarSettings { px: 2.0, band: 0.5, fill: false, budget: 256 };
                        let fl = CoreLook { far_cover: Some(far), ..look };
                        let mut n = 0;
                        while core.far_cover_waiting() > 0 && n < 400 {
                            core.render(gpu, r, &view, fl, size)?;
                            n += 1;
                        }
                        let rgba = settle(gpu, r, core, &view, fl, size, STILL_FRAMES)?;
                        write_png(&dir.join("today-F1.png"), size, &rgba)?;
                    }
                    Ok(())
                })?;
                eprintln!("cover_look_capture: today {name} {} at {:.1} s", row.name(), t0.elapsed().as_secs_f64());
            }
            live.close();
        }
        return Ok(());
    }

    // The candidates: one install without the species' stands; each row's inputs.
    let lib = cubarium::voxel::load_models(&vc).context("the stand models")?;
    let c = world.config().clone();
    struct RowIn {
        row: Row,
        faces: Faces,
        today: FxHashMap<Site, Vec<Cell>>,
    }
    let mut inputs = Vec::new();
    for &row in &rows {
        // AG-7 thins individual blades against fractional cover; the old specimens additionally
        // select whole faces at a boundary. Give each its original row when rendering comparisons.
        let f = if row == Row::Edge && arms.iter().all(|a| a.look.meadow().is_some()) {
            flora.clone()
        } else { row_flora(&world, &flora, row, &species)? };
        let today = if arms.iter().any(|a| a.look.name() == "control") { today_cells(&world, &f, &lib, &species) } else { FxHashMap::default() };
        let faces = if args.moss_plot {
            moss_plot(&world, flora.config(), species[0], row, cams[0].1)?
        } else {
            let mut faces = Faces::of(f.view(), &species, row, c.width, c.depth, c.topology.wraps_z());
            // COVER-MERGE: moss plots beside the save's own cover; a plot's faces replace
            // whatever else the save grows there.
            for p in &args.moss_plot_at {
                let (sp, dx, dz) = plot_at(p)?;
                let mut pose = cams[0].1;
                pose.focus[0] += dx as f32;
                pose.focus[2] += dz as f32;
                pose.focus[1] = world.view().surface_y(i64::from(pose.focus[0].floor() as i32).rem_euclid(i64::from(c.width)),
                    (pose.focus[2].floor() as i32).clamp(0, c.depth as i32 - 1) as u32).map_or(pose.focus[1], |y| y as f32 + 1.0);
                let plot = moss_plot(&world, flora.config(), sp, row, pose)?;
                let taken: std::collections::HashSet<(u32, u32)> = plot.faces.iter().map(|f| (f.site.x, f.site.z)).collect();
                let mut kept: Vec<FaceIn> = faces.faces.into_iter().filter(|f| !taken.contains(&(f.site.x, f.site.z))).collect();
                kept.extend(plot.faces);
                faces = Faces::from_faces(kept, c.width, c.depth, c.topology.wraps_z());
            }
            faces
        };
        eprintln!("cover_look_capture: row {} has {} faces, {} stamped faces, {} with heads (parcel >= {})",
            row.name(), faces.faces.len(), today.len(), faces.faces.iter().filter(|f| cover_looks::grass::ge_heads(f)).count(), cover_looks::grass::GE_NEAR_PACKAGE);
        inputs.push(RowIn { row, faces, today });
    }
    let counts_dir = args.out.join("counts");
    std::fs::create_dir_all(&counts_dir)?;
    if args.counts_only {
        for (name, pose) in &cams {
            let view = pose.camera().view(size);
            for input in &inputs {
                let groups = groups(&input.faces, std::slice::from_ref(&view), pose.fov, size.1,
                    (!args.mid_only).then_some(target_px), args.near_brick, &arms);
                for (i, arm) in arms.iter().enumerate() {
                    let env = Env { seconds: tb as f32, wind: 0.0, today: Some(&input.today) };
                    let data = draw_arm(arm, i, &groups, &env, &wind_at(arm.wind, 0.0),
                        &world, (&[], &[]), &view, pose.fov, size.1, target_px)?;
                    std::fs::write(counts_dir.join(format!("{name}-{}-{}.json", input.row.name(), arm.name)),
                        serde_json::to_vec_pretty(&data.counts)?)?;
                }
            }
        }
        return Ok(());
    }
    let mut bare = flora.clone();
    // Keep the normal field drawing for other species while removing the candidate's tuft.
    if !flora.view().field.is_empty() {
        let field = flora.view().field;
        let mut other_tufts: Vec<_> = field.cells().iter().filter_map(|cell|
            cubarium::voxel::tufts::tuft_of(flora.config(), field, cell, None, 0, c.width, c.depth))
            .filter(|t| !species.contains(&t.species)).collect();
        other_tufts.sort_by_key(|t| t.site);
        let mut merged = Vec::new();
        cubarium::voxel::tufts::merge_into(flora.view().stands, &other_tufts, &mut merged);
        bare = with_stands(&world, &bare, &merged)?;
        let empty = ciborium::Value::serialized(cubarium_voxel_flora::GroundCover::none())?;
        bare = with_flora_field(&world, &bare, "field", empty)?;
    }
    let gone: Vec<_> = flora.view().stands.iter().filter(|s| species.contains(&s.species)).map(|s| (s.site, s.place)).collect();
    bare.remove_stands(&gone);
    let mut live = open(&args, &root, world.clone(), bare, fauna.clone(), fsize)?;

    if let Some(film) = &film {
        let input = &inputs[0];
        let cam = film_camera(film, &film_poses, 0.0, film_len);
        live.host.free_place(cam);
        live.run_for(0.5)?;
        let views: Vec<CoreView> = (0..=frames).step_by(10).map(|i| film_camera(film, &film_poses, i as f32 / 60.0, film_len).view(fsize)).collect();
        let fov = film_poses[0].fov;
        let groups = groups(&input.faces, &views, fov, fsize.1, Some(target_px), args.near_brick, &arms);
        live.host.with_frozen_free_view(cam, fsize, |gpu, r, core, look| {
            let app_models: Vec<Model> = core.fine_models().context("no fine pass")?.to_vec();
            let (app_instances, lod) = core.fine_instances().map(|(i, l)| (i.to_vec(), l)).context("no fine pass")?;
            let lod = LodLook { target_px, ..lod };
            for (li, arm) in arms.iter().enumerate() {
                paint_ground(gpu, core, arm, &input.faces)?;
                let look = meadow_look(&args, core, look);
                let moving = arm.wind > 0.0 && arm.look.name() == "G-D";
                let mut out = Film::new(&film_dir(&arm.name), fsize)?;
                core.reset_history();
                core.forget_fine_levels();
                core.set_fine_shadows(arm.looks().any(|l| l.meadow().is_some()));
                let mut dropped = 0;
                // In wind, the near groups are rebuilt every WIND_STEP frames (the wave moves
                // at 60 / WIND_STEP steps a second); the mid-only blocks, far off, keep their
                // first frame (their sheen does not move).
                let (near_g, mid_g): (BTreeMap<Key, _>, BTreeMap<Key, _>) = groups.iter().map(|(k, v)| (*k, v.clone())).partition(|(k, _)| k.near);
                let env0 = Env { seconds: tb as f32, wind: 0.0, today: Some(&input.today) };
                let w0 = wind_at(arm.wind, 0.0);
                let view0 = film_camera(film, &film_poses, 0.0, film_len).view(fsize);
                let base = draw_arm(arm, li, &mid_g, &env0, &w0, &world, (&app_models, &app_instances), &view0, fov, fsize.1, target_px)?;
                let tw = Instant::now();
                for i in 0..frames {
                    let t = i as f32 / 60.0;
                    let view = film_camera(film, &film_poses, t, film_len).view(fsize);
                    if i == 0 || (moving && i % WIND_STEP == 0) {
                        let env = Env { seconds: tb as f32 + t, wind: 0.0, today: Some(&input.today) };
                        let w = wind_at(arm.wind, f64::from(t));
                        let d = draw_arm(arm, li + 64, &near_g, &env, &w, &world, (&base.models, &base.instances), &view, fov, fsize.1, target_px)?;
                        core.set_fine_models(gpu, d.models)?;
                        core.set_fine_instances(d.instances, lod, None);
                    }
                    if i == 30 {
                        eprintln!("cover_look_capture: {} 30 frames in {:.1} s", arm.name, tw.elapsed().as_secs_f64());
                    }
                    if i == frames / 2 && args.weather_wind_to.is_some() {
                        core.set_water_weather_wind(args.weather_wind_to);
                    }
                    core.set_presentation_seconds(Some(f64::from(t)));
                    core.set_fine_clock(f64::from(t));
                    out.push(&core.render(gpu, r, &view, look, fsize)?.0)?;
                    if i == 0 { log_film_sampling(core, look, fsize)?; }
                    if args.weather_wind_to.is_some() {
                        eprintln!("cover_look_capture: frame {i} meadow strength {:.5}", core.meadow_strength());
                    }
                    dropped = dropped.max(core.fine_stats().map_or(0, |s| s.dropped));
                }
                out.finish()?;
                eprintln!("cover_look_capture: meadow strength {:.3} at the last frame", core.meadow_strength());
                eprintln!("cover_look_capture: film {film} {} ({} groups, at most {dropped} instances dropped) at {:.1} s", arm.name, groups.len(), t0.elapsed().as_secs_f64());
            }
            core.set_fine_models(gpu, app_models)?;
            core.set_fine_instances(app_instances, lod, None);
            core.set_fine_shadows(true);
            Ok(())
        })?;
        live.close();
        return Ok(());
    }

    for (name, pose) in &cams {
        let cam = pose.camera();
        live.host.free_place(cam);
        live.run_for(0.5)?;
        let view = cam.view(size);
        live.host.with_frozen_free_view(cam, size, |gpu, r, core, look| {
            core.set_presentation_seconds(Some(0.0));
            for _ in 0..128 {
                core.render(gpu, r, &view, look, size)?;
                if !core.shadow_work_pending() { break; }
            }
            let _ = cubarium_gpu::pipeline_cache::save(gpu);
            let app_models: Vec<Model> = core.fine_models().context("no fine pass: are the fine models in this tree?")?.to_vec();
            let (app_instances, lod) = core.fine_instances().map(|(i, l)| (i.to_vec(), l)).context("no fine pass")?;
            let lod = LodLook { target_px, ..lod };
            for input in &inputs {
                let fine_target = (!args.mid_only).then_some(lod.target_px);
                let groups = groups(&input.faces, std::slice::from_ref(&view), pose.fov, size.1, fine_target, args.near_brick, &arms);
                for (li, arm) in arms.iter().enumerate() {
                    paint_ground(gpu, core, arm, &input.faces)?;
                    let look = meadow_look(&args, core, look);
                    let t = Instant::now();
                    let env = Env { seconds: tb as f32, wind: 0.0, today: Some(&input.today) };
                    let w = wind_at(arm.wind, 0.0);
                    let d = draw_arm(arm, li, &groups, &env, &w, &world, (&app_models, &app_instances), &view, pose.fov, size.1, lod.target_px)?;
                    let mut counts = d.counts;
                    let built_s = t.elapsed().as_secs_f64();
                    core.set_fine_models(gpu, d.models)?;
                    core.set_fine_instances(d.instances, lod, None);
                    core.forget_fine_levels();
                    // Ground cover casts no sun shadow (direction.md 700-710): the fine pass's
                    // casting is off while the candidates draw.
                    core.set_fine_shadows(arm.looks().any(|l| l.meadow().is_some()));
                    let rgba = settle(gpu, r, core, &view, look, size, STILL_FRAMES)?;
                    let dir = args.out.join("panels").join(name).join(input.row.name());
                    if args.measure_4k {
                        ensure!(gpu.adapter.get_info().name.contains("5090") && size == (3840,2160),
                            "4K timestamps require the RTX 5090 and 3840x2160");
                        let mut times = Vec::new();
                        for i in 0..7 {
                            core.set_fine_clock(2.3 + f64::from(i) / 60.0);
                            times.push(core.render(gpu, r, &view, look, size)?.1.context("no GPU timestamps")?.frame());
                        }
                        times.sort_by(f64::total_cmp);
                        counts.insert("frame_ms_5090_median".into(), times[3].into());
                    }
                    write_png(&dir.join(format!("{}.png", arm.name)), size, &rgba)?;
                    let stats = core.fine_stats();
                    let dropped = stats.map_or(0, |s| s.dropped);
                    counts.insert("today_stamped_cells_world".into(), input.today.values().map(Vec::len).sum::<usize>().into());
                    counts.insert("fine_instances_dropped".into(), dropped.into());
                    counts.insert("fine_stats".into(), format!("{stats:?}").into());
                    std::fs::write(
                        args.out.join("counts").join(format!("{name}-{}-{}.json", input.row.name(), arm.name)),
                        serde_json::to_vec_pretty(&serde_json::Value::Object(counts.clone()))?,
                    )?;
                    eprintln!("cover_look_capture: {name} {} {}: {} faces, {} quads drawn (est.), {dropped} dropped, built in {built_s:.1} s, at {:.1} s",
                        input.row.name(), arm.name, counts["faces"], counts["quads_drawn_estimate"], t0.elapsed().as_secs_f64());
                }
            }
            core.set_fine_models(gpu, app_models)?;
            core.set_fine_instances(app_instances, lod, None);
            core.set_fine_shadows(true);
            Ok(())
        })?;
    }
    live.close();
    Ok(())
}
