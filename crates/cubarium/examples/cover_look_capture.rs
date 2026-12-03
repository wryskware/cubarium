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
use cubarium::voxel::stand::{self as standmod, Part, Stands};
use cubarium_gpu::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec, ideal_level};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreView, FineInstance, FinePlace, RenderCore};
use cubarium_voxel::World;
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
    /// Today's app picture per row.
    #[arg(long)]
    today: bool,
    /// Species to keep in a matched comparison (also determines which stands today's row edits).
    #[arg(long, value_parser = ["velvetpad", "stonecushion"])]
    moss_species: Option<String>,
    /// Hide ground seed-bank marks in the paused capture.
    #[arg(long)]
    hide_seed_marks: bool,
    /// Build the visible candidate bricks and write their mesh counts without opening a device.
    #[arg(long)]
    counts_only: bool,
    /// Six-second 60 Hz orbit of one moss candidate and normal stock.
    #[arg(long)]
    moss_orbit: Option<PathBuf>,
    /// End distance for inspecting a moss orbit through its levels of detail.
    #[arg(long, requires = "moss_orbit")]
    orbit_end_distance: Option<f32>,
    /// Draw a full-growth moss specimen on soil or rock around the focus.
    #[arg(long)]
    moss_plot: bool,
    /// Uncover and drain the rock beneath the soil on the paused stonecushion plot.
    #[arg(long, requires = "moss_plot")]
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
    /// Breeze strength the candidates see in stills (0: still air).
    #[arg(long, default_value_t = 0.0)]
    wind: f32,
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

/// Replace one field on the capture copy through the save's named codec.
fn with_flora_field(world: &World, flora: &Flora, field: &str, value: ciborium::Value) -> Result<Flora> {
    use ciborium::Value;
    let bytes = cubarium_voxel_flora::snapshot::encode(flora);
    let mut v: Value = cubarium_voxel::statecodec::decode(&bytes)?;
    let map = v.as_map_mut().context("envelope")?;
    let f = map.iter_mut().find(|(k, _)| k.as_text() == Some("flora")).context("no flora")?;
    let fm = f.1.as_map_mut().context("flora map")?;
    let entry = fm.iter_mut().find(|(k, _)| k.as_text() == Some(field))
        .with_context(|| format!("no flora field {field}"))?;
    entry.1 = value;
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
            let value = ciborium::Value::serialized(&stands).context("stands as a value")?;
            with_flora_field(world, flora, "stands", value)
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

/// The species' drawing colours: today's stand colours and its straw.
fn colours(config: &FloraConfig, species: Species) -> Colours {
    let (wood, crown, heart) = match species {
        Species::Springturf => (standmod::TURF_WOOD_SRGB, standmod::TURF_CROWN_SRGB, standmod::TURF_HEART_SRGB),
        Species::Velvetpad => (standmod::PAD_WOOD_SRGB, standmod::PAD_CROWN_SRGB, standmod::PAD_HEART_SRGB),
        Species::Stonecushion => (standmod::CUSHION_WOOD_SRGB, standmod::CUSHION_CROWN_SRGB, standmod::CUSHION_HEART_SRGB),
        _ => (0x333333, 0x888888, 0xCCCCCC),
    };
    let straw = config.species(species).cured_srgb;
    Colours { wood, crown, heart, straw: if straw != 0 { straw } else { crown } }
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
    fn of(flora: FloraView<'_>, species: &[Species], row: Row, width: u32, depth: u32, wrap_z: bool, field_stocks: bool) -> Faces {
        let mut faces: Vec<FaceIn> = flora.stands.iter()
            .filter(|s| species.contains(&s.species))
            .map(|s| face_of(flora.config, s))
            .collect();
        if field_stocks {
            for cell in flora.field.cells() {
                for s in cell.stocks.iter().filter(|s| s.cover > 0. && species.contains(&s.species)) {
                    let mut stand = cubarium_voxel_flora::groundcover::drawn_stand(flora.config, cell, s);
                    match row {
                        Row::Straw => cure(flora.config, &mut stand),
                        Row::Grazed => graze(flora.config, &mut stand),
                        _ => {}
                    }
                    let mut face = face_of(flora.config, &stand);
                    face.cover = s.cover as f32;
                    faces.push(face);
                }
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
                if self.wrap_z { z = z.rem_euclid(self.depth as i32); }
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
    let w = c.width as i64;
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
        if c.topology.wraps_z() && is_moss(s.species) {
            let depth = i64::from(c.depth);
            dz = (dz + depth / 2).rem_euclid(depth) - depth / 2;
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
    /// Quads per level, finest first.
    quads: Vec<usize>,
}

/// The fine pass's model of `cells` (world fine coordinates at `scale` per voxel): `levels`
/// levels by the pass's ball downsample.
fn grid_of(cells: &[([i32; 3], u32)], palette: &mut Vec<u32>, index: &mut FxHashMap<u32, u16>) -> Grid {
    Grid::from_cells(cells.iter().map(|&(p, rgb)| {
        let i = *index.entry(rgb).or_insert_with(|| {
            palette.push(rgb);
            (palette.len() - 1) as u16
        });
        (p, i, 0)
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

/// Build one candidate's brick over `faces` (all in the 8x8 columns at `origin`).
fn brick(look: &dyn CoverLook, faces: &[(FaceIn, Neighbours)], env: &Env<'_>, origin: (u32, u32), near: bool, world: &World, name: &str, centre_anchor: bool) -> Result<Option<Brick>> {
    let view = world.view();
    let c = world.config();
    let painted = look.ground_colour(&faces[0].0,[0.5;2]).is_some();
    let mut out = Vec::new();
    let mut levels: Vec<(i32, Vec<([i32; 3], u32)>)> = Vec::new();
    let wants = if near && look.has_near() { vec![Level::Near, Level::Mid] } else { vec![Level::Mid] };
    for level in wants {
        let s = level.scale();
        let mut cells = Vec::new();
        for (f, nb) in faces {
            out.clear();
            look.cells(f, nb, level, env, &mut out);
            for cell in &out {
                let p = [
                    f.site.x as i32 * s + cell.at[0],
                    (f.site.y as i32 + 1) * s + cell.at[1],
                    f.site.z as i32 * s + cell.at[2],
                ];
                // Never through the ground: a cell whose world voxel is solid is dropped.
                let (wx, wy, mut wz) = (p[0].div_euclid(s), p[1].div_euclid(s), p[2].div_euclid(s));
                if c.topology.wraps_z() && is_moss(f.species) {
                    wz = wz.rem_euclid(c.depth as i32);
                }
                if wy < 0 || wy >= c.height as i32 || wz < 0 || wz >= c.depth as i32 {
                    continue;
                }
                if view.is_solid(i64::from(wx), wy as u32, wz as u32) {
                    continue;
                }
                cells.push(([p[0] - origin.0 as i32 * s, p[1], p[2] - origin.1 as i32 * s], cell.rgb));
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
    let (mut near_cells, mut mid_cells) = (0, 0);
    for (s, grid, n) in grids {
        if s == 1 { mid_cells = n } else { near_cells = n }
        let occupancy = cover_looks::moss::cushions::coarse_occupancy(look.name());
        let spec = ModelSpec {
            name: name.into(),
            finest: 1.0 / s as f32,
            anchor: [0.0; 3],
            levels: if s == 1 { 1 } else { 3 },
            fill: occupancy.map_or(Fill::Ball, Fill::Cover),
            rigged: false,
        };
        let mut m = Model::build(&spec, grid, colours.clone()).map_err(anyhow::Error::msg)?;
        if occupancy.is_some() { moss_crown_colours(&mut m); }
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
    let mut model = model.expect("a level");
    if painted {
        // The contact face of a cube sitting directly on its support is buried.
        // At coarser levels retain all faces to respect the quantised silhouette.
        let fine = &mut model.levels[0];
        let min = fine.origin.map(|v| (v * 8.).round() as i32);
        fine.faces.retain(|face| {
            let p = face[0];
            if p >> 24 != 2 { return true; }
            let y = min[1] + ((p >> 8) & 255) as i32;
            if y % 8 != 0 || y < 8 { return true; }
            let x = i64::from(origin.0) + i64::from(min[0] + (p & 255) as i32).div_euclid(8);
            let z = origin.1 + ((min[2] + ((p >> 16) & 255) as i32) / 8) as u32;
            !view.is_solid(x, (y/8 - 1) as u32, z)
        });
        // A real empty last level lets the fine pass fade to the persistent terrain paint.
        model.levels.push(cubarium_gpu::fine::Level { size: 1., origin: [0.;3],
            dims: [0;3], voxels: 0, faces: Vec::new(), skin: Vec::new() });
    }
    let mut pos = [origin.0 as f32, 0., origin.1 as f32];
    if centre_anchor {
        // The fine pass chooses its level at the instance origin. Put that
        // origin on this shelf and keep the same world-space geometry.
        for axis in 0..3 {
            let offset = model.centre[axis];
            pos[axis] += offset;
            for level in &mut model.levels { level.origin[axis] -= offset; }
        }
        model.top -= model.centre[1];
        model.centre = [0.;3];
    }
    let quads = model.levels.iter().map(|l| l.faces.len()).collect();
    Ok(Some(Brick {
        pos,
        model,
        faces: faces.len(),
        near_cells,
        mid_cells,
        quads,
    }))
}

type FaceGroup = Vec<(FaceIn, Neighbours)>;
type DrawGroups = BTreeMap<((u32, u32), u32, bool), FaceGroup>;

fn is_moss(species: Species) -> bool {
    matches!(species, Species::Velvetpad | Species::Stonecushion)
}

/// Test an 8x8-column brick against the camera. Moss can be visible across the ring seam.
/// Its fine groups split shelves vertically to fit the model's eight-bit coordinates.
/// Larger mid-only groups leave enough figure slots for the world at the far camera.
fn visible_groups(faces: &Faces, views: &[CoreView], fov: f32, height: u32, target_px: f32, specimen: bool) -> DrawGroups {
    let mut bricks: BTreeMap<(u32, u32), Vec<&FaceIn>> = BTreeMap::new();
    for f in &faces.faces {
        bricks.entry((f.site.x / 8 * 8, f.site.z / 8 * 8)).or_default().push(f);
    }
    let mut groups = DrawGroups::new();
    for ((x, z), list) in bricks {
        let moss = is_moss(list[0].species);
        let y = list.iter().map(|f| f.site.y as f32).sum::<f32>() / list.len() as f32 + 1.0;
        let low = list.iter().map(|f| f.site.y).min().unwrap() as f32;
        let high = list.iter().map(|f| f.site.y).max().unwrap() as f32 + 2.;
        let laps = if moss { -1..=1 } else { 0..=0 };
        let z_laps = if faces.wrap_z { laps.clone() } else { 0..=0 };
        let mut visible = false;
        let mut near = false;
        for lx in laps {
            for lz in z_laps.clone() {
                let centre = [x as f32 + 4.0 + (lx as f32) * faces.width as f32, y,
                              z as f32 + 4.0 + (lz as f32) * faces.depth as f32];
                for view in views {
                    let (px, inside) = project(view, fov, height, centre, 0.25);
                    let bounds_seen = specimen && cubarium_gpu::wgpu_backend::mesh_core::in_view(
                        &view.view_proj,
                        [centre[0]-4., low, centre[2]-4.],
                        [centre[0]+4., high, centre[2]+4.],
                    );
                    if !inside && !bounds_seen { continue; }
                    visible = true;
                    near |= ideal_level(px, 0.125, target_px) < if moss { 2.75 } else { 3.5 };
                }
            }
        }
        if visible {
            for f in list {
                let (side, shelf) = if !moss { (8, 0) }
                    else if near { (16, f.site.y / 24) } else { (64, f.site.y / 128) };
                let origin = (x / side * side, z / side * side);
                groups.entry((origin, shelf, near)).or_default().push((*f, faces.neighbours(f)));
            }
        }
    }
    groups
}

type Counts = serde_json::Map<String, serde_json::Value>;

/// The same meshed bricks and denominators feed the device and the CPU counts report.
fn build_counted(look_: &dyn CoverLook, li: usize, seen: &DrawGroups, env: &Env<'_>, world: &World,
    app_models: &[Model], app_instances: &[FineInstance], view: &CoreView, fov: f32, height: u32,
    target_px: f32, moss_comparison: bool, specimen: bool) -> Result<(Vec<Model>, Vec<FineInstance>, Counts)> {
    let built: Vec<Result<Option<Brick>>> = {
        use rayon::prelude::*;
        seen.par_iter().map(|(&(origin, _, near), faces)| brick(look_, faces, env, origin, near, world, look_.name(), specimen)).collect()
    };
    let mut models = app_models.to_vec();
    let mut instances = app_instances.to_vec();
    let mut counts = serde_json::Map::new();
    let (mut faces, mut near_cells, mut mid_cells, mut drawn) = (0usize, 0usize, 0usize, 0usize);
    let mut quads = [0usize; 4];
    let mut drawn_cells = 0;
    for (bi, b) in built.into_iter().enumerate() {
        let Some(b) = b? else { continue };
        faces += b.faces;
        near_cells += b.near_cells;
        mid_cells += b.mid_cells;
        let finest = b.model.finest;
        let first = if b.model.levels.len() == 1 { 3 } else { 0 };
        for (i, q) in b.quads.iter().enumerate() {
            quads[first + i] += q;
        }
        // The level the pass will pick here, by the same rule (estimate).
        let y = b.model.centre[1];
        let projected = |lap: i32| {
            let x = b.pos[0] + 4.0 + lap as f32 * world.config().width as f32;
            project(view, fov, height, [x, y, b.pos[2] + 4.0], 0.0)
        };
        let px = if specimen {
            project(view, fov, height, b.pos, 0.).0
        } else if moss_comparison {
            (-1..=1).map(projected).filter(|(_, visible)| *visible)
                .map(|(px, _)| px).fold(0.0, f32::max)
        } else {
            projected(0).0
        };
        let lvl = ideal_level(px, finest, target_px).round().clamp(0.0, (b.model.levels.len() - 1) as f32) as usize;
        drawn += b.quads[lvl];
        drawn_cells += b.model.levels[lvl].voxels;
        instances.push(FineInstance {
            key: (1 << 61) | ((li as u64) << 40) | bi as u64,
            model: models.len(),
            place: FinePlace::Free { pos: b.pos, heading: std::f32::consts::FRAC_PI_2 },
        });
        models.push(b.model);
    }
    for (k, v) in [
        ("faces", faces), ("bricks", seen.len()), ("near_cells", near_cells), ("mid_cells", mid_cells),
        ("quads_eighth", quads[0]), ("quads_quarter", quads[1]), ("quads_half", quads[2]), ("quads_mid", quads[3]),
        ("quads_drawn_estimate", drawn), ("cells_drawn_estimate", drawn_cells),
    ] {
        counts.insert(k.into(), v.into());
    }
    if moss_comparison {
        for (key, near_only) in [("eligible_faces", false), ("near_eligible_faces", true)] {
            let n: usize = seen.iter().filter(|(key, _)| !near_only || (key.2 && look_.has_near()))
                .map(|(_, faces)| faces.len()).sum();
            counts.insert(key.into(), n.into());
        }
    }
    Ok((models, instances, counts))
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
    cubarium_gpu::target::write_png(path, size.0, size.1, rgba)
}

/// Install `flora` paused, the app's fine models on, the first frame drawn.
fn open(args: &Args, root: &Path, world: World, flora: Flora, fauna: Fauna, size: (u32, u32)) -> Result<Live> {
    let t0 = Instant::now();
    let mut live = Live::open(&root.join(&args.config), root, size, world, flora, fauna, true)?;
    live.host.set_fine_enabled(true);
    let at = live.pause_at(None, Duration::from_secs(200))?;
    live.first_frame(Duration::from_secs(200))?;
    eprintln!("cover_look_capture: installed and paused at tick {at} after {:.1} s", t0.elapsed().as_secs_f64());
    Ok(live)
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    let root = std::env::current_dir()?;
    let size = (args.width, args.height);
    let poses: BTreeMap<String, Pose> = serde_json::from_slice(&std::fs::read(&args.cameras)?)?;
    let cams: Vec<(String, Pose)> = poses.into_iter().filter(|(n, _)| args.camera.is_empty() || args.camera.contains(n)).collect();
    ensure!(!cams.is_empty(), "no camera");
    let rows: Vec<Row> = args.rows.iter().map(|r| Row::parse(r)).collect::<Result<_>>()?;
    let t0 = Instant::now();
    let (mut world, mut flora, fauna) = load(&args.save)?;
    if args.expose_rock {
        ensure!(args.moss_species.as_deref() == Some("stonecushion"), "expose-rock needs a stonecushion plot");
        use cubarium_voxel::{CellEdit, Material, sculpt::{Falloff, footprint}};
        let focus = cams[0].1.focus;
        let wrap = world.config().wrap();
        let centre = wrap.col(focus[0].floor() as i64, focus[2].floor() as i64).context("plot outside world")?;
        let plot = footprint(wrap, &[centre], 15, Falloff::Flat);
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
        eprintln!("cover_look_capture: exposed rock under {} soil cells at {centre:?}", edits.len());
    }
    let c = world.config();
    let mut moss = Vec::new();
    for n in &args.looks {
        if let Some(mut arm) = cover_looks::moss::cushions::preset(n) {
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
    let looks: Vec<&dyn CoverLook> = args.looks.iter()
        .map(|n| moss.iter().find(|m| m.id == n).map(|m| m as &dyn CoverLook).or_else(|| cover_looks::by_name(n)).with_context(|| format!("no candidate {n}")))
        .collect::<Result<_>>()?;
    ensure!(args.today != !looks.is_empty(), "give --today or --looks");
    let species: Vec<Species> = if let Some(target) = &args.moss_species {
        let sp = if target == "velvetpad" { Species::Velvetpad } else { Species::Stonecushion };
        ensure!(looks.iter().all(|l| l.name() == "control" || l.species().contains(&sp)), "look belongs to another species");
        vec![sp]
    } else if looks.is_empty() { vec![Species::Springturf] } else {
        let mut s: Vec<Species> = looks.iter().flat_map(|l| l.species().iter().copied()).collect();
        s.sort_by_key(|s| s.index());
        s.dedup();
        s
    };
    let moss_comparison = species.iter().copied().all(is_moss);
    ensure!(!args.counts_only || (!args.today && args.moss_orbit.is_none()), "counts only needs candidate stills");
    cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
    if args.moss_orbit.is_some() {
        ensure!(args.orbit_end_distance.is_none_or(|d| d.is_finite() && d > 0.), "orbit end distance must be positive");
        ensure!(moss_comparison && looks.len() == 1 && cams.len() == 1 && rows == [Row::Normal],
            "a moss orbit needs one look, one camera and the normal row");
    }
    ensure!(!args.moss_plot || (!args.today && moss_comparison && species.len() == 1), "moss plot needs one moss species");
    if args.hide_seed_marks {
        flora = without_seed_marks(&world, &flora)?;
    }
    eprintln!("cover_look_capture: loaded {} in {:.1} s", args.save.display(), t0.elapsed().as_secs_f64());
    let vc: VoxelConfig = toml::from_str(&std::fs::read_to_string(root.join(&args.config))?)?;
    let target_px = vc.render.fine.target_px(size.1);

    if args.today {
        for &row in &rows {
            let f = row_flora(&world, &flora, row, &species)?;
            let mut live = open(&args, &root, world.clone(), f, fauna.clone(), size)?;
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
        let f = row_flora(&world, &flora, row, &species)?;
        let today = if looks.iter().any(|l| matches!(l.name(), "control" | "S-A")) { today_cells(&world, &f, &lib, &species) } else { FxHashMap::default() };
        // The reference stamps use whole stands. Rules receive fractional cover on the
        // original faces, so the taper is applied exactly once.
        let stock = if moss_comparison && matches!(row, Row::Edge) { flora.view() } else { f.view() };
        let faces = if args.moss_plot {
            moss_plot(&world, flora.config(), species[0], row, cams[0].1)?
        } else {
            Faces::of(stock, &species, row, c.width, c.depth, moss_comparison && c.topology.wraps_z(), !moss.is_empty())
        };
        eprintln!("cover_look_capture: row {} has {} faces, {} stamped faces", row.name(), faces.faces.len(), today.len());
        inputs.push(RowIn { row, faces, today });
    }
    let specimen = args.moss_plot || !moss.is_empty();
    if args.counts_only {
        let out = args.out.join("counts");
        std::fs::create_dir_all(&out)?;
        for (name, pose) in &cams {
            let view = pose.camera().view(size);
            for input in &inputs {
                let groups = visible_groups(&input.faces, std::slice::from_ref(&view), pose.fov, size.1, target_px, specimen);
                let env = Env { seconds: 0., wind: args.wind, today: Some(&input.today) };
                for (li, look_) in looks.iter().enumerate() {
                    let (_, _, counts) = build_counted(*look_, li, &groups, &env, &world, &[], &[],
                        &view, pose.fov, size.1, target_px, moss_comparison, specimen)?;
                    std::fs::write(out.join(format!("{name}-{}-{}.json",input.row.name(),look_.name())),
                        serde_json::to_vec_pretty(&counts)?)?;
                }
            }
        }
        return Ok(());
    }
    let mut bare = flora.clone();
    if specimen && flora.view().field.cells().iter().any(|c| c.stocks.iter().any(|s| species.contains(&s.species))) {
        use cubarium_voxel::statecodec::compact;
        let field = flora.view().field;
        let mut kept = field.cells().to_vec();
        for c in &mut kept { c.stocks.retain(|s| !species.contains(&s.species)); }
        let mut value = ciborium::Value::serialized(field)?;
        let (_,cells) = value.as_map_mut().context("field map")?.iter_mut()
            .find(|(k,_)| k.as_text()==Some("cells")).context("field cells")?;
        *cells = ciborium::Value::Bytes(compact::encode(&kept));
        bare = with_flora_field(&world,&bare,"field",value)?;
    }
    let gone: Vec<_> = flora.view().stands.iter().filter(|s| species.contains(&s.species)).map(|s| (s.site, s.place)).collect();
    bare.remove_stands(&gone);
    let mut live = open(&args, &root, world.clone(), bare, fauna.clone(), size)?;
    std::fs::create_dir_all(args.out.join("counts"))?;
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
            let app_models: Vec<Model> = core.fine_models().context("no fine pass: are the fine models in this tree?")?.to_vec();
            let (app_instances, lod) = core.fine_instances().map(|(i, l)| (i.to_vec(), l)).context("no fine pass")?;
            let lod = LodLook { target_px, ..lod };
            for input in &inputs {
                let orbit_view = |t: f32| {
                    let distance = args.orbit_end_distance.map_or(pose.zoom, |end| {
                        pose.zoom * (end / pose.zoom).powf((t * 60. / 359.).clamp(0., 1.))
                    });
                    CoreCamera::perspective(pose.focus, pose.yaw + 12.*t, pose.pitch, pose.fov, distance).view(size)
                };
                let views = if args.moss_orbit.is_some() {
                    (0..=24).map(|i| orbit_view(i as f32/4.)).collect()
                } else { vec![cam.view(size)] };
                let seen = visible_groups(&input.faces, &views, pose.fov, size.1, lod.target_px, specimen);
                for (li, look_) in looks.iter().enumerate() {
                    if !moss.is_empty() {
                        let paint = input.faces.faces.iter().filter_map(|f| {
                            look_.ground_colour(f,[0.5;2])?;
                            let rgba = std::array::from_fn(|i| {
                                let uv = [i%4, i/4].map(|n| (n as f32 + 0.5)/4.);
                                look_.ground_colour(f,uv).unwrap_or(0)
                            });
                            Some(([f.site.x,f.site.y,f.site.z],rgba))
                        });
                        core.set_ground_quarters(gpu, paint)?;
                    }
                    let t = Instant::now();
                    let env = Env { seconds: 0.0, wind: args.wind, today: Some(&input.today) };
                    let (models, instances, mut counts) = build_counted(*look_, li, &seen, &env,
                        &world, &app_models, &app_instances, &view, pose.fov, size.1, lod.target_px, moss_comparison, specimen)?;
                    let (faces, drawn) = (counts["faces"].clone(), counts["quads_drawn_estimate"].clone());
                    let built_s = t.elapsed().as_secs_f64();
                    core.set_fine_models(gpu, models)?;
                    core.set_fine_instances(instances, lod, None);
                    core.forget_fine_levels();
                    // Ground cover casts no sun shadow (direction.md 700-710): the fine pass's
                    // casting is off while the candidates draw.
                    core.set_fine_shadows(false);
                    let rgba = settle(gpu, r, core, &view, look, size, STILL_FRAMES)?;
                    let dir = args.out.join("panels").join(name).join(input.row.name());
                    write_png(&dir.join(format!("{}.png", look_.name())), size, &rgba)?;
                    let stats = core.fine_stats();
                    if let Some(path) = &args.moss_orbit {
                        use std::io::Write;
                        use std::process::{Command, Stdio};
                        let title = format!("{}   {}   /   normal growth", look_.name(), look_.title());
                        let header = format!("pad=iw:ih+72:0:72:color=0x201d2c,drawtext=fontfile=/usr/share/fonts/TTF/DejaVuSans-Bold.ttf:text='{title}':fontsize=28:fontcolor=white:x=24:y=20");
                        let mut encoder = Command::new("ffmpeg")
                            .args(["-v","error","-y","-f","rawvideo","-pix_fmt","rgba","-s",
                                &format!("{}x{}",size.0,size.1),"-r","60","-i","-",
                                "-vf",&header,"-c:v","libx264","-preset","veryfast","-pix_fmt","yuv444p","-crf","12","-threads","4"])
                            .arg(path).stdin(Stdio::piped()).spawn()?;
                        let mut sink = encoder.stdin.take().context("ffmpeg input")?;
                        let frames = (0..360).try_for_each(|i| -> Result<()> {
                            let t = i as f32/60.;
                            core.set_presentation_seconds(Some(f64::from(t)));
                            core.set_fine_clock(2.4 + f64::from(t));
                            sink.write_all(&core.render(gpu,r,&orbit_view(t),look,size)?.0)?;
                            Ok(())
                        });
                        drop(sink);
                        let status = encoder.wait()?;
                        frames?;
                        ensure!(status.success(), "orbit encoder failed");
                    }
                    counts.insert("today_stamped_cells".into(), input.today.values().map(Vec::len).sum::<usize>().into());
                    counts.insert("fine_stats".into(), format!("{stats:?}").into());
                    std::fs::write(
                        args.out.join("counts").join(format!("{name}-{}-{}.json", input.row.name(), look_.name())),
                        serde_json::to_vec_pretty(&serde_json::Value::Object(counts))?,
                    )?;
                    eprintln!("cover_look_capture: {name} {} {}: {faces} faces, {drawn} quads drawn (est.), built in {built_s:.1} s, at {:.1} s",
                        input.row.name(), look_.name(), t0.elapsed().as_secs_f64());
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
