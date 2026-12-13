//! Fine trial model readers shared by the app and headless captures.
//! Follows design/art-direction/Cubarium_Art_Direction_v0.1.md via the existing colours and the trial's Ball fill rule.
use std::collections::HashMap;
use std::path::Path;
use anyhow::{Context, Result, ensure};
use cubarium_gpu::fine::{Colour, Fill, Grid, Model, ModelSpec};
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_flora::Species;
use crate::present::srgb_linear;
use super::colours;
use super::fruit::FruitDraw;
use cubarium_voxel_flora::CropStage;
use super::model::{self, ModelCell, Tag};
const FILL: Fill = Fill::Ball;

pub struct FvxCell {
    p: [i32; 3],
    material: u8,
    tag: u8,
    bone: u8,
}

pub struct Fvx {
    pub voxel_m: f32,
    per_world: u16,
    materials: Vec<String>,
    pub bones: Vec<String>,
    pub cells: Vec<FvxCell>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let s = self.b.get(self.at..self.at + n).context("the file ends early")?;
        self.at += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn i16(&mut self) -> Result<i16> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn name(&mut self) -> Result<String> {
        let n = usize::from(self.u8()?);
        Ok(String::from_utf8(self.take(n)?.to_vec())?)
    }
}

impl FvxCell {
    /// Its fine voxel index in the model's frame.
    pub fn p(&self) -> [i32; 3] {
        self.p
    }
    /// Its entry in the file's material names.
    pub fn material(&self) -> u8 {
        self.material
    }
    /// Its tag byte (`model::Tag::to_byte`'s).
    pub fn tag(&self) -> u8 {
        self.tag
    }
}

impl Fvx {
    /// Fine voxels a world voxel along an edge.
    pub fn per_world(&self) -> u16 {
        self.per_world
    }
    /// The material names its cells index.
    pub fn materials(&self) -> &[String] {
        &self.materials
    }
}

/// `scripts/blender/bake_fine_models.py`'s file (and `art/buildings/finelib.py`'s).
pub fn read_fvx(path: &Path) -> Result<Fvx> {
    let b = std::fs::read(path).with_context(|| path.display().to_string())?;
    parse_fvx(&b, false).with_context(|| path.display().to_string())
}

/// An FVX1 file's bytes; `columns`: its cells as [`FinePack`]'s delta columns.
fn parse_fvx(b: &[u8], columns: bool) -> Result<Fvx> {
    let mut r = Reader { b, at: 0 };
    ensure!(r.take(4)? == b"FVX1", "not an FVX1 file");
    let _kind = r.u8()?;
    let voxel_m = r.f32()?;
    let per_world = r.u16()?;
    let materials = (0..r.u8()?).map(|_| r.name()).collect::<Result<Vec<_>>>()?;
    let n_bones = r.u8()?;
    let mut bones = Vec::new();
    for _ in 0..n_bones {
        bones.push(r.name()?);
        r.u8()?;
    }
    let n = r.u32()? as usize;
    ensure!(b.len() - r.at == 9 * n, "{} bytes of cells for {n} cells", b.len() - r.at);
    let mut cells = Vec::with_capacity(n);
    if columns {
        let at = r.at;
        let col = |axis: usize, i: usize| i16::from_le_bytes([b[at + 2 * (axis * n + i)], b[at + 2 * (axis * n + i) + 1]]);
        let byte = |k: usize, i: usize| b[at + 6 * n + k * n + i];
        let mut p = [0i16; 3];
        for i in 0..n {
            for (axis, v) in p.iter_mut().enumerate() {
                *v = v.wrapping_add(col(axis, i));
            }
            cells.push(FvxCell { p: p.map(i32::from), material: byte(0, i), tag: byte(1, i), bone: byte(2, i) });
        }
    } else {
        for _ in 0..n {
            let p = [i32::from(r.i16()?), i32::from(r.i16()?), i32::from(r.i16()?)];
            cells.push(FvxCell { p, material: r.u8()?, tag: r.u8()?, bone: r.u8()? });
        }
    }
    Ok(Fvx { voxel_m, per_world, materials, bones, cells })
}

/// FINE-PLANTS-7: **one species' fine models in one game file** (`scripts/blender/fine_pack.py`
/// writes it from a bake): an index of the models by name (`s05-v0-k0`), then each model as its
/// own zstd frame, so a model is read and unpacked alone.
pub struct FinePack {
    path: std::path::PathBuf,
    /// Name to (offset, packed length, unpacked length).
    index: HashMap<String, (u64, usize, usize)>,
}

impl FinePack {
    /// Reads the file's index only.
    pub fn open(path: &Path) -> Result<FinePack> {
        use std::io::Read;
        let ctx = || path.display().to_string();
        let mut f = std::fs::File::open(path).with_context(ctx)?;
        let mut head = [0u8; 8];
        f.read_exact(&mut head).with_context(ctx)?;
        ensure!(&head[..4] == b"FVP1", "{}: not an FVP1 file", path.display());
        let count = u32::from_le_bytes(head[4..].try_into()?) as usize;
        // Each entry: a length byte, its name (at most 255 bytes) and three u32s.
        let mut rest = Vec::new();
        f.take((count * (1 + 255 + 12)) as u64).read_to_end(&mut rest).with_context(ctx)?;
        let mut r = Reader { b: &rest, at: 0 };
        let mut index = HashMap::with_capacity(count);
        for _ in 0..count {
            let name = r.name().with_context(ctx)?;
            let (at, packed, raw) = (r.u32()?, r.u32()?, r.u32()?);
            index.insert(name, (u64::from(at), packed as usize, raw as usize));
        }
        Ok(FinePack { path: path.to_path_buf(), index })
    }

    /// The models' names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.index.keys().map(String::as_str)
    }

    /// Model `name`, read and unpacked.
    pub fn read(&self, name: &str) -> Result<Fvx> {
        use std::io::{Read, Seek, SeekFrom};
        let &(at, packed, raw) = self.index.get(name).with_context(|| format!("{}: no model {name}", self.path.display()))?;
        let ctx = || format!("{} {name}", self.path.display());
        let mut f = std::fs::File::open(&self.path).with_context(ctx)?;
        f.seek(SeekFrom::Start(at)).with_context(ctx)?;
        let mut frame = vec![0u8; packed];
        f.read_exact(&mut frame).with_context(ctx)?;
        let b = zstd::bulk::decompress(&frame, raw).with_context(ctx)?;
        ensure!(b.len() == raw, "{}: {} bytes unpacked, the index says {raw}", ctx(), b.len());
        parse_fvx(&b, true).with_context(ctx)
    }
}

/// A MagicaVoxel file's one model: its voxels (x, y, z, palette index) and palette (sRGB).
fn read_vox(path: &Path) -> Result<(Vec<[u8; 4]>, [u32; 256])> {
    let b = std::fs::read(path).with_context(|| path.display().to_string())?;
    ensure!(b.get(..4) == Some(b"VOX "), "{}: not a .vox", path.display());
    let mut at = 8;
    let mut voxels = Vec::new();
    let mut palette = [0u32; 256];
    let mut have_palette = false;
    while at + 12 <= b.len() {
        let id = &b[at..at + 4];
        let content = u32::from_le_bytes(b[at + 4..at + 8].try_into()?) as usize;
        let body = at + 12;
        match id {
            // MAIN's content is empty and its children follow: walk into it.
            b"MAIN" => {
                at = body;
                continue;
            }
            b"XYZI" => {
                let n = u32::from_le_bytes(b[body..body + 4].try_into()?) as usize;
                for k in 0..n {
                    let o = body + 4 + 4 * k;
                    voxels.push([b[o], b[o + 1], b[o + 2], b[o + 3]]);
                }
            }
            b"RGBA" => {
                // Entry k is colour index k + 1.
                for k in 0..255 {
                    let o = body + 4 * k;
                    palette[k + 1] = u32::from(b[o]) << 16 | u32::from(b[o + 1]) << 8 | u32::from(b[o + 2]);
                }
                have_palette = true;
            }
            _ => {}
        }
        let children = u32::from_le_bytes(b[at + 8..at + 12].try_into()?) as usize;
        at = body + content + children;
    }
    ensure!(have_palette && !voxels.is_empty(), "{}: no voxels or no palette", path.display());
    Ok((voxels, palette))
}

/// The palette a model's cells index, one entry per colour.
#[derive(Default)]
struct Pal {
    list: Vec<Colour>,
    index: HashMap<[u32; 6], u16>,
}

impl Pal {
    fn of(&mut self, c: Colour) -> u16 {
        let e = c.emit.unwrap_or([-1.0; 3]);
        let key = [c.base[0], c.base[1], c.base[2], e[0], e[1], e[2]].map(f32::to_bits);
        *self.index.entry(key).or_insert_with(|| {
            self.list.push(c);
            (self.list.len() - 1) as u16
        })
    }
}

fn levels_of(per_world: u16) -> usize {
    (u32::from(per_world).max(1).ilog2() + 1) as usize
}

/// The material names a file's cells index, as today's palette numbers them.
pub(crate) fn remap(materials: &[String]) -> Result<Vec<u8>> {
    materials.iter().map(|m| model::palette_index(m).with_context(|| format!("material {m:?}"))).collect()
}

/// The adult frondgrazer: today's coat colours ([`colours::animal`], the figure's base slot),
/// each cell on its rig bone.
pub fn frondgrazer(f: &Fvx) -> Result<Model> {
    let mats = remap(&f.materials)?;
    let top = f.cells.iter().map(|c| c.p[1]).max().unwrap_or(0);
    let mut pal = Pal::default();
    let cells: Vec<_> = f
        .cells
        .iter()
        .map(|c| {
            let material = mats[usize::from(c.material)];
            let accent = c.tag == Tag::Accent.to_byte();
            let sw = colours::animal(Founder::Browser, material, colours::band(c.p[1], top), accent, 0.0);
            let emit = colours::animal_emission(Founder::Browser, material, accent).map(srgb_linear);
            (c.p, pal.of(Colour { base: srgb_linear(sw.shadow), emit }), c.bone)
        })
        .collect();
    let spec = ModelSpec {
        name: "frondgrazer".into(),
        finest: 1.0 / f32::from(f.per_world),
        anchor: [-0.5, 0.0, -0.5],
        levels: levels_of(f.per_world),
        fill: FILL,
        rigged: true,
    };
    Model::build(&spec, Grid::from_cells(cells), pal.list).map_err(anyhow::Error::msg)
}

/// The adult bloomcrown with a full ripe fruit dressed at its fine grid: today's plant
/// colours (trunk in its shadow slot, the rest in its body slot) and its whole-cell glows.
pub fn bloomcrown(f: &Fvx, emission: bool) -> Result<Model> {
    let mats = remap(&f.materials)?;
    let cells: Vec<ModelCell> = f
        .cells
        .iter()
        .map(|c| {
            Ok(ModelCell {
                offset: c.p,
                material: mats[usize::from(c.material)],
                tag: Tag::from_byte(c.tag).with_context(|| format!("tag {:#x}", c.tag))?,
            })
        })
        .collect::<Result<_>>()?;
    let top = cells.iter().map(|m| m.offset[1]).max().unwrap_or(0);
    let draw = FruitDraw::new(CropStage::Ripe, 1.0, 1.0).context("a ripe fruit draws")?;
    let dressed = super::fruit::dress_fine(&cells, draw, f64::from(f.voxel_m), f.per_world());
    let mut pal = Pal::default();
    let grid: Vec<_> = dressed
        .cells
        .iter()
        .map(|m| {
            let (tag, band) = match m.tag {
                Tag::Fallen(i) => (Tag::Foliage(i), colours::BANDS - 1),
                Tag::Fruit => (Tag::Fruit, colours::band(m.offset[1] - dressed.base, dressed.top - dressed.base)),
                t => (t, colours::band(m.offset[1], top)),
            };
            let ripe = if tag == Tag::Fruit { draw.ripe } else { true };
            let sw = colours::plant(Species::Bloomcrown, tag, m.material, band, ripe);
            let base = srgb_linear(if tag == Tag::Trunk { sw.shadow } else { sw.body });
            // A glow marked on a glyph's texels (a fruit's seam rows) has no texels here.
            let emit = colours::plant_emission(Species::Bloomcrown, tag, m.material, ripe, colours::Lip::None)
                .filter(|g| emission && g.whole)
                .map(|g| srgb_linear(g.rgb));
            (m.offset, pal.of(Colour { base, emit }), 0u8)
        })
        .collect();
    let spec = ModelSpec {
        name: "bloomcrown".into(),
        finest: 1.0 / f32::from(f.per_world),
        anchor: [-0.5, 0.0, -0.5],
        levels: levels_of(f.per_world),
        fill: FILL,
        rigged: false,
    };
    Model::build(&spec, Grid::from_cells(grid), pal.list).map_err(anyhow::Error::msg)
}

/// The fennec colonist from its `.vox` (`voxel_from_mesh.py`: x the figure's left, y from its
/// front backward, z up), at `per_world` voxels a world voxel: the model's x forward (the
/// vox's -y), y up, z = x cross y (the vox's -x), its feet's middle on the anchor.
pub fn fennec(path: &Path, per_world: u16) -> Result<Model> {
    let (voxels, palette) = read_vox(path)?;
    let mut pal = Pal::default();
    let cells: Vec<_> = voxels
        .iter()
        .map(|v| {
            let p = [-i32::from(v[1]) - 1, i32::from(v[2]), -i32::from(v[0]) - 1];
            (p, pal.of(Colour { base: srgb_linear(palette[usize::from(v[3])]), emit: None }), 0u8)
        })
        .collect();
    let lo = [0, 1, 2].map(|a| cells.iter().map(|c| c.0[a]).min().unwrap_or(0));
    let hi = [0, 1, 2].map(|a| cells.iter().map(|c| c.0[a]).max().unwrap_or(0));
    let finest = 1.0 / f32::from(per_world);
    let mid = |a: usize| 0.5 * (lo[a] + hi[a] + 1) as f32;
    let spec = ModelSpec {
        name: "fennec".into(),
        finest,
        anchor: [-mid(0) * finest, -lo[1] as f32 * finest, -mid(2) * finest],
        levels: levels_of(per_world),
        fill: FILL,
        rigged: false,
    };
    Model::build(&spec, Grid::from_cells(cells), pal.list).map_err(anyhow::Error::msg)
}


/// Load the fine bloomcrown when enabled. Animals load their rigs independently.
pub fn load_plant(config: &super::FineConfig, emission: bool, world_voxel_m: f64) -> Result<Option<Model>> {
    if !config.enabled { return Ok(None); }
    for (name, px) in [("normal_px", config.normal_px), ("fine_px", config.fine_px)] {
        ensure!(px.is_finite() && px > 0.0, "render.fine.{name} must be finite and positive");
    }
    let plant = read_fvx(&config.models_dir.join("bloomcrown.fvx"))?;
    ensure!(world_voxel_m.is_finite() && world_voxel_m > 0.0, "fine models need a positive world voxel size");
    let mut model = bloomcrown(&plant, emission)?;
    let scale = plant.voxel_m * f32::from(plant.per_world) / world_voxel_m as f32;
    model.finest *= scale;
    model.centre = model.centre.map(|x| x * scale);
    model.radius *= scale;
    model.top *= scale;
    for level in &mut model.levels {
        level.size *= scale;
        level.origin = level.origin.map(|x| x * scale);
    }
    Ok(Some(model))
}

/// SHREDDER-APP: the founder a rig entry's lineage name (`[render.fine.rigs.<name>]`) names.
pub fn founder_named(name: &str) -> Option<Founder> {
    Founder::ALL.into_iter().find(|f| f.name() == name)
}

/// One species' rig, loaded: its rig, its skinned chain (FINE-SKIN-APP: the mesh's own
/// colours, `entry.per_world` voxels a world voxel at the finest, `entry.levels` levels) set
/// at `entry.offset` from the figure's anchor, and the clips its poses play.
pub struct LoadedRig {
    pub founder: Founder,
    pub rig: cubarium_gpu::frig::Rig,
    pub model: Model,
    pub offset: [f32; 3],
    pub clips: cubarium_gpu::fine_pose::PoseClips,
    /// BELLWING-LOOK: its model's colour rows (its folder's `tints.json`), when it has them.
    pub tints: Option<cubarium_gpu::fine_tint::Tints>,
    /// VH-AGES (VEILHOUND-FINE's old chain): the chains of the entry's age stages that loaded,
    /// in order (each its `age_stages` rig, the same skeleton, built and shifted as `model`),
    /// each with the share of a body's whole lifespan from which it draws it. A stage that
    /// failed to load is left out (said once, in `stage_errors`): its bodies draw the stage
    /// before it.
    pub stages: Vec<(Model, f64)>,
    pub stage_errors: Vec<anyhow::Error>,
    /// The held intents that read as alert (`upright_intents`).
    pub upright_intents: Vec<String>,
    /// RS-DRAW: the chain a landed body draws (`perched_dir`'s rig, the same bones), built and
    /// shifted as `model`; `None`: none named, or it failed to load (said once, in
    /// `perched_error`).
    pub perched: Option<Perched>,
    pub perched_error: Option<anyhow::Error>,
    /// BODY-DRAW: which of its lineage's bodies this is and how many it has (`(k, n)`: the
    /// entry's `dir` is body 0, its `bodies` 1 on), when it has more than one: it draws only
    /// the bodies [`stand_in`] gives body `k`. `None`: every body of the lineage.
    pub body: Option<(u32, u32)>,
}

/// BODY-DRAW: **the stand-in pick of a body's build and skin tone** (display only, until the
/// colony gives each person a look: the colonist pieces plan, choice 8): of `bodies` builds and
/// `tones` tones, `(build, tone)` from its id alone, so the same after a save and load (an
/// animal's id is saved and never changes). The id is mixed first (splitmix64's finaliser), so
/// consecutive ids do not take the builds and tones in turn: the build is the mix modulo
/// `bodies`, the tone the rest of it modulo `tones`.
pub fn stand_in(id: u64, bodies: u32, tones: u32) -> (u32, u32) {
    let h = super::model::mix64(id);
    let (bodies, tones) = (u64::from(bodies.max(1)), u64::from(tones.max(1)));
    ((h % bodies) as u32, ((h / bodies) % tones) as u32)
}

/// RS-DRAW: **a rig's perched chain**: the mesh of a second rig whose bind is the landed pose
/// (the skewgaze's folded sculpt), and the rows that take the flying rig's poses onto it.
/// The flying rig's poses move the flying bind; `fix` is, bone by bone, the inverse of the
/// flying rig's landed pose (its landing clip's last frame), so a pose `R` of the flying rig
/// draws the perched mesh with `R * fix`: landed (`R` the landed pose) it stands at its own
/// bind, exactly its sculpt.
#[derive(Clone, Debug)]
pub struct Perched {
    pub model: Model,
    pub fix: Vec<cubarium_gpu::frig::Rows>,
}

/// `a` after `b`: the rows of `x -> a(b(x))`.
pub fn compose_rows(a: &cubarium_gpu::frig::Rows, b: &cubarium_gpu::frig::Rows) -> cubarium_gpu::frig::Rows {
    std::array::from_fn(|r| {
        let mut row = [0.0f32; 4];
        for c in 0..4 {
            row[c] = (0..3).map(|k| a[r][k] * b[k][c]).sum::<f32>();
        }
        row[3] += a[r][3];
        row
    })
}

/// The inverse affine map of `m`'s rows; `None` when its linear part is singular.
pub fn invert_rows(m: &cubarium_gpu::frig::Rows) -> Option<cubarium_gpu::frig::Rows> {
    let a = |r: usize, c: usize| f64::from(m[r][c]);
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let inv = [
        [a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1), a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2), a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)],
        [a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2), a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0), a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)],
        [a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0), a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1), a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)],
    ]
    .map(|row| row.map(|v| v / det));
    let t = [a(0, 3), a(1, 3), a(2, 3)];
    Some(std::array::from_fn(|r| {
        let lin = inv[r];
        [lin[0] as f32, lin[1] as f32, lin[2] as f32, (-(lin[0] * t[0] + lin[1] * t[1] + lin[2] * t[2])) as f32]
    }))
}

/// [`LoadedRig`] for the entry named `name`.
pub fn load_rig(name: &str, entry: &super::FineRig, world_voxel_m: f64) -> Result<LoadedRig> {
    let founder = founder_named(name).with_context(|| format!("render.fine.rigs.{name}: no lineage of that name"))?;
    let per = entry.per_world;
    ensure!(per.is_power_of_two() && per <= 128, "render.fine.rigs.{name}.per_world {per} must be a power of two up to 128");
    let most = per.ilog2() + 1;
    ensure!((1..=most).contains(&entry.levels), "render.fine.rigs.{name}.levels {} must be 1 to {most}", entry.levels);
    ensure!(entry.offset.iter().all(|x| x.is_finite()), "render.fine.rigs.{name}.offset must be finite");
    ensure!(
        entry.walk_rate > 0.0 && entry.walk_rate_min >= 0.0 && entry.walk_rate_max >= entry.walk_rate_min,
        "render.fine.rigs.{name}: walk_rate must be positive and walk_rate_min at most walk_rate_max"
    );
    ensure!(world_voxel_m.is_finite() && world_voxel_m > 0.0, "fine rigs need a positive world voxel size");
    ensure!(entry.scale.is_finite() && entry.scale > 0.0, "render.fine.rigs.{name}.scale {} must be finite and positive", entry.scale);
    let rig = cubarium_gpu::frig::read(&entry.dir).with_context(|| format!("render.fine.rigs.{name}.dir {}", entry.dir.display()))?;
    // SHREDDER-SIZE: the chain, the poses and the walk's speed all come from the scaled rig.
    let rig = if entry.scale == 1.0 { rig } else { rig.scaled(entry.scale as f32) };
    ensure!(rig.bones.len() <= usize::from(cubarium_gpu::fine::MAX_BONES), "render.fine.rigs.{name}: {} bones", rig.bones.len());
    ensure!(entry.run_min_bl_s > 0.0, "render.fine.rigs.{name}.run_min_bl_s must be positive");
    for (k, st) in entry.age_stages.iter().enumerate() {
        ensure!((0.0..=1.0).contains(&st.from), "render.fine.rigs.{name}.age_stages.{k}.from must be 0 to 1");
        ensure!(
            k == 0 || entry.age_stages[k - 1].from <= st.from,
            "render.fine.rigs.{name}.age_stages.{k}.from {} is under the stage before's {}: the stages go in order of age",
            st.from,
            entry.age_stages[k - 1].from
        );
    }
    for (key, clip) in [
        ("walk_clip", &entry.walk_clip),
        ("eat_clip", &entry.eat_clip),
        ("rest_clip", &entry.rest_clip),
        ("run_clip", &entry.run_clip),
        ("asleep_clip", &entry.asleep_clip),
        ("upright_clip", &entry.upright_clip),
        ("display_clip", &entry.display_clip),
        ("howl_clip", &entry.howl_clip),
    ] {
        ensure!(clip.is_empty() || rig.clip(clip).is_some(), "render.fine.rigs.{name}.{key} {clip:?}: the rig has no such clip");
    }
    ensure!(entry.howl_loops >= 1, "render.fine.rigs.{name}.howl_loops must be at least 1");
    // SKEWGAZE-GLIDE: the glide's lines. Its clip may be missing from the rig (not used: the
    // body beats in the air the whole time, the look before the clip was made).
    for (key, v) in [("glide_sink_m_s", entry.glide_sink_m_s), ("glide_climb_m_s", entry.glide_climb_m_s), ("glide_min_bl_s", entry.glide_min_bl_s), ("glide_burst_s", entry.glide_burst_s)] {
        ensure!(v.is_finite() && v > 0.0, "render.fine.rigs.{name}.{key} {v} must be finite and positive");
    }
    ensure!(entry.glide_level_s.is_finite() && entry.glide_level_s >= 0.0, "render.fine.rigs.{name}.glide_level_s {} must be finite and not negative", entry.glide_level_s);
    // VEILHOUND-CLIPS: a lead names one of the entry's state clips and two one-shot clips of
    // the rig (each played over its own length).
    let states = [&entry.asleep_clip, &entry.upright_clip, &entry.display_clip, &entry.howl_clip, &entry.eat_clip];
    for l in &entry.leads {
        ensure!(!l.state.is_empty() && states.contains(&&l.state), "render.fine.rigs.{name}.leads: {:?} is not one of the entry's state clips (asleep, upright, display, howl or eat)", l.state);
        for clip in [&l.lead_in, &l.lead_out] {
            let c = rig.clip(clip).with_context(|| format!("render.fine.rigs.{name}.leads ({:?}): the rig has no clip {clip:?}", l.state))?;
            ensure!(!c.looped, "render.fine.rigs.{name}.leads ({:?}): {clip:?} loops; a lead plays once", l.state);
        }
    }
    let mut model = cubarium_gpu::fine_skin::model_sized(&format!("{name} (skinned)"), &rig, world_voxel_m as f32, per, entry.levels as usize, entry.true_size)?;
    shift(&mut model, entry.offset);
    let doc = cubarium_gpu::fine_tint::read(&entry.dir).with_context(|| format!("render.fine.rigs.{name}"))?;
    // VEILHOUND-FIX, VH-AGES: each age stage's chain carries the young one's tints (its own
    // `tints.json`, or the young rig's), all laid out with one stride, so a body's palette
    // offset picks the same row in every chain and an older body keeps its individual's colour.
    let mut stages = Vec::new();
    let mut stage_errors = Vec::new();
    for (k, st) in entry.age_stages.iter().enumerate() {
        let loaded = load_stage(name, k, &st.dir, entry, &rig, world_voxel_m).and_then(|m| match &doc {
            Some(young_doc) => stage_tints(name, k, &st.dir, young_doc).map(|d| (m, Some(d))),
            None => Ok((m, None)),
        });
        match loaded {
            Ok((m, d)) => stages.push((m, st.from, d)),
            Err(e) => stage_errors.push(e),
        }
    }
    if doc.is_some() {
        let stride = stages.iter().map(|(m, _, _)| m.palette.len()).fold(model.palette.len(), usize::max);
        for m in std::iter::once(&mut model).chain(stages.iter_mut().map(|(m, _, _)| m)) {
            if let Some(&last) = m.palette.last() {
                m.palette.resize(stride, last);
            }
        }
    }
    let mut stages_tinted = Vec::with_capacity(stages.len());
    for (k, (mut m, from, d)) in stages.into_iter().enumerate() {
        match d {
            Some(d) => match cubarium_gpu::fine_tint::apply(&mut m, &d).with_context(|| format!("render.fine.rigs.{name}.age_stages ({}): tints", m.name)) {
                Ok(_) => stages_tinted.push((m, from)),
                Err(e) => stage_errors.push(e.context(format!("age stage {k}"))),
            },
            None => stages_tinted.push((m, from)),
        }
    }
    let stages = stages_tinted;
    let tints = match &doc {
        Some(doc) => Some(cubarium_gpu::fine_tint::apply(&mut model, doc).with_context(|| format!("render.fine.rigs.{name}: tints"))?),
        None => None,
    };
    let clips = cubarium_gpu::fine_pose::PoseClips {
        walk: entry.walk_clip.clone(),
        eat: entry.eat_clip.clone(),
        rest: (!entry.rest_clip.is_empty()).then(|| (entry.rest_clip.clone(), entry.rest_at_s)),
        walk_rate: entry.walk_rate,
        walk_rate_min: entry.walk_rate_min,
        walk_rate_max: entry.walk_rate_max,
        rest_plays: entry.rest_plays,
        run: entry.run_clip.clone(),
        run_min_bl_s: entry.run_min_bl_s,
        asleep: entry.asleep_clip.clone(),
        upright: entry.upright_clip.clone(),
        display: entry.display_clip.clone(),
        howl: entry.howl_clip.clone(),
        howl_loops: entry.howl_loops,
        howl_when: entry.howl_calls.clone(),
        leads: entry.leads.iter().map(|l| cubarium_gpu::fine_pose::LeadClips { state: l.state.clone(), into: l.lead_in.clone(), out: l.lead_out.clone() }).collect(),
        perch: None,
        glide: entry.glide_clip.clone(),
        glide_sink_m_s: entry.glide_sink_m_s,
        glide_climb_m_s: entry.glide_climb_m_s,
        glide_min_bl_s: entry.glide_min_bl_s,
        glide_level_s: entry.glide_level_s,
        glide_burst_s: entry.glide_burst_s,
    };
    let (perched, perched_error) = if entry.perched_dir.as_os_str().is_empty() {
        (None, None)
    } else {
        match load_perched(name, entry, &rig, world_voxel_m) {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e)),
        }
    };
    Ok(LoadedRig { founder, rig, model, offset: entry.offset, clips, tints, stages, stage_errors, upright_intents: entry.upright_intents.clone(), perched, perched_error, body: None })
}

/// RS-DRAW: an entry's perched chain ([`Perched`]): `perched_dir`'s rig, the same bones as
/// `flying` by name and parent, built as the entry's own chain (scale, levels, true size,
/// offset). Its landing clip (`land_clip`) must end at its own bind (the landed pose is its
/// bind), and `flying`'s landing clip's last frame must invert, bone by bone.
fn load_perched(name: &str, entry: &super::FineRig, flying: &cubarium_gpu::frig::Rig, world_voxel_m: f64) -> Result<Perched> {
    let rig = cubarium_gpu::frig::read(&entry.perched_dir).with_context(|| format!("render.fine.rigs.{name}.perched_dir {}", entry.perched_dir.display()))?;
    let rig = if entry.scale == 1.0 { rig } else { rig.scaled(entry.scale as f32) };
    ensure!(rig.bones == flying.bones, "render.fine.rigs.{name}.perched_dir: its skeleton is not the rig's ({} bones, {} there)", rig.bones.len(), flying.bones.len());
    ensure!(!entry.land_clip.is_empty(), "render.fine.rigs.{name}.perched_dir needs a land_clip (the landed pose it is bound in)");
    let unit = world_voxel_m as f32;
    let n = flying.bones.len();
    let last = |r: &cubarium_gpu::frig::Rig| -> Result<Vec<cubarium_gpu::frig::Rows>> {
        let c = r.clip(&entry.land_clip).with_context(|| format!("render.fine.rigs.{name}: a rig has no land_clip {:?}", entry.land_clip))?;
        Ok(c.rows_at(c.seconds(), n, unit))
    };
    let landed = last(flying)?;
    for (b, rows) in last(&rig)?.iter().enumerate() {
        let off = rows.iter().zip(&cubarium_gpu::frig::IDENTITY).flat_map(|(a, i)| a.iter().zip(i).map(|(x, y)| (x - y).abs())).fold(0.0f32, f32::max);
        ensure!(off < 1e-3, "render.fine.rigs.{name}.perched_dir: its {:?} ends {off} from its bind at bone {b}: not bound in the landed pose", entry.land_clip);
    }
    let fix = landed
        .iter()
        .enumerate()
        .map(|(b, m)| invert_rows(m).with_context(|| format!("render.fine.rigs.{name}: the landed pose of bone {b} does not invert")))
        .collect::<Result<Vec<_>>>()?;
    let mut model = cubarium_gpu::fine_skin::model_sized(&format!("{name} (perched, skinned)"), &rig, unit, entry.per_world, entry.levels as usize, entry.true_size)?;
    shift(&mut model, entry.offset);
    Ok(Perched { model, fix })
}

/// VEILHOUND-FINE, VH-AGES: the chain of an entry's age stage `k` (its rig in `dir`): its
/// mesh, built as the entry's own (scale, levels, true size, offset); its skeleton must be
/// `young`'s (the same bones by name and parent), since one pose drives every stage.
fn load_stage(name: &str, k: usize, dir: &std::path::Path, entry: &super::FineRig, young: &cubarium_gpu::frig::Rig, world_voxel_m: f64) -> Result<Model> {
    let key = format!("render.fine.rigs.{name}.age_stages.{k}.dir");
    let rig = cubarium_gpu::frig::read(dir).with_context(|| format!("{key} {}", dir.display()))?;
    let rig = if entry.scale == 1.0 { rig } else { rig.scaled(entry.scale as f32) };
    ensure!(rig.bones == young.bones, "{key}: its skeleton is not the young rig's ({} bones, {} there)", rig.bones.len(), young.bones.len());
    let label = dir.file_name().map_or_else(|| format!("stage {k}"), |f| f.to_string_lossy().into_owned());
    let mut model = cubarium_gpu::fine_skin::model_sized(&format!("{name} ({label}, skinned)"), &rig, world_voxel_m as f32, entry.per_world, entry.levels as usize, entry.true_size)?;
    shift(&mut model, entry.offset);
    Ok(model)
}

/// VEILHOUND-FIX, VH-AGES: the tints of age stage `k` (its rig in `dir`) when the young rig is
/// tinted (`young_doc`, its `tints.json`): the stage's own `tints.json` if its folder has one,
/// else the young's, with the same rows. The caller pads every chain's base palette to one
/// length (the padding never drawn) so one stride serves them all.
fn stage_tints(name: &str, k: usize, dir: &std::path::Path, young_doc: &cubarium_gpu::fine_tint::TintDoc) -> Result<cubarium_gpu::fine_tint::TintDoc> {
    let key = format!("render.fine.rigs.{name}.age_stages.{k}.dir");
    let own = cubarium_gpu::fine_tint::read(dir).with_context(|| key.clone())?;
    let doc = own.unwrap_or_else(|| young_doc.clone());
    ensure!(
        doc.rows() == young_doc.rows() && doc.pigments == young_doc.pigments,
        "{key}: its tints.json has {} rows of {:?}, the young rig's {} of {:?}",
        doc.rows(),
        doc.pigments,
        young_doc.rows(),
        young_doc.pigments
    );
    Ok(doc)
}

/// BELLWING-PERCH: the landing `config` names for a landed bellwing (`render.fine.
/// bellwing_perch`): `hover` none (it holds the rig's rest pose), `folded` the rig's `perch`
/// clip, `idle` its `settle` clip and then its `idle` loop (`art/gen/tools/bellwing_rig.py`).
pub fn bellwing_perch(config: &super::FineConfig) -> Option<cubarium_gpu::fine_pose::PerchClips> {
    use super::BellwingPerch as P;
    let land_s = config.bellwing_perch_fold_s;
    match config.bellwing_perch {
        P::Hover => None,
        P::Folded => Some(cubarium_gpu::fine_pose::PerchClips { land: "perch".into(), land_s, idle: None }),
        P::Idle => Some(cubarium_gpu::fine_pose::PerchClips { land: "settle".into(), land_s, idle: Some(("idle".into(), config.bellwing_perch_idle_s)) }),
    }
}

/// RS-DRAW: the landing an entry names (`land_clip`, `landed_clip`), if it names one.
pub fn entry_perch(entry: &super::FineRig) -> Option<cubarium_gpu::fine_pose::PerchClips> {
    (!entry.land_clip.is_empty()).then(|| cubarium_gpu::fine_pose::PerchClips {
        land: entry.land_clip.clone(),
        land_s: entry.land_s,
        idle: (!entry.landed_clip.is_empty()).then(|| (entry.landed_clip.clone(), entry.landed_s)),
    })
}

/// The landing on a loaded rig: the entry's own ([`entry_perch`]), else for the bellwing
/// [`bellwing_perch`]; an error when its rig lacks the clips it needs (a rig built before
/// BELLWING-PERCH) or a time is not positive.
fn with_perch(mut l: LoadedRig, entry: &super::FineRig, config: &super::FineConfig) -> Result<LoadedRig> {
    if let Some(p) = entry_perch(entry) {
        ensure!(p.land_s.is_finite() && p.land_s > 0.0, "render.fine.rigs.{}.land_s {} must be positive", l.founder.name(), p.land_s);
        for clip in std::iter::once(&p.land).chain(p.idle.as_ref().map(|i| &i.0)) {
            ensure!(l.rig.clip(clip).is_some(), "render.fine.rigs.{}: the rig has no {clip:?} clip", l.founder.name());
        }
        if let Some((_, period)) = &p.idle {
            ensure!(period.is_finite() && *period > 0.0, "render.fine.rigs.{}.landed_s {period} must be positive", l.founder.name());
        }
        l.clips.perch = Some(p);
        return Ok(l);
    }
    if l.founder != Founder::Bellwing {
        return Ok(l);
    }
    if let Some(p) = bellwing_perch(config) {
        ensure!(p.land_s.is_finite() && p.land_s > 0.0, "render.fine.bellwing_perch_fold_s {} must be positive", p.land_s);
        for clip in std::iter::once(&p.land).chain(p.idle.as_ref().map(|i| &i.0)) {
            ensure!(l.rig.clip(clip).is_some(), "render.fine.bellwing_perch {:?}: the bellwing's rig has no {clip:?} clip (rebuild it: art/gen/tools/bellwing_rig.py)", config.bellwing_perch.name());
        }
        if let Some((_, period)) = &p.idle {
            ensure!(period.is_finite() && *period > 0.0, "render.fine.bellwing_perch_idle_s {period} must be positive");
        }
        l.clips.perch = Some(p);
    }
    Ok(l)
}

/// Every rig in force ([`super::FineConfig::rig_entries`]), each loaded or why not, by
/// lineage name; nothing while the fine pass is off.
pub fn load_rigs(config: &super::FineConfig, world_voxel_m: f64) -> Vec<(String, Result<LoadedRig>)> {
    if !config.enabled {
        return Vec::new();
    }
    finish_rigs(read_rigs(config, world_voxel_m), config)
}

/// The expensive part is voxelising the meshes. Keep the results, including
/// failures, in entry and body order until the first frame chooses its clips.
pub(crate) struct RigLoad {
    name: String,
    entry: super::FineRig,
    first: Result<LoadedRig>,
    bodies: Vec<Result<LoadedRig>>,
}

pub(crate) fn read_rigs(config: &super::FineConfig, world_voxel_m: f64) -> Vec<RigLoad> {
    config.rig_entries().into_iter().map(|(name, entry)| {
        let first = load_rig(&name, &entry, world_voxel_m);
        let bodies = entry.bodies.iter().map(|dir| {
            let body = super::FineRig { dir: dir.clone(), bodies: Vec::new(), ..entry.clone() };
            load_rig(&name, &body, world_voxel_m)
        }).collect();
        RigLoad { name, entry, first, bodies }
    }).collect()
}

/// A perch change before first use must still select and validate the new
/// clips. Compare skeletons only against a first body that passed validation.
pub(crate) fn finish_rigs(rigs: Vec<RigLoad>, config: &super::FineConfig) -> Vec<(String, Result<LoadedRig>)> {
    rigs.into_iter().flat_map(|RigLoad { name, entry, first, bodies }| {
        let first = first.and_then(|l| with_perch(l, &entry, config));
        if entry.bodies.is_empty() {
            return vec![(name, first)];
        }
        // BODY-DRAW: one loaded rig a body, each its own clips; body 0 is `dir`.
        let n = entry.bodies.len() as u32 + 1;
        let bones = first.as_ref().ok().map(|l| l.rig.bones.clone());
        let mut out = vec![(name.clone(), first.map(|l| LoadedRig { body: Some((0, n)), ..l }))];
        for (k, (dir, body)) in entry.bodies.iter().zip(bodies).enumerate() {
            let loaded = body.and_then(|l| with_perch(l, &entry, config)).and_then(|l| {
                ensure!(
                    bones.as_ref().is_none_or(|b| *b == l.rig.bones),
                    "render.fine.rigs.{name}.bodies.{k} {}: its bones are not the first body's (by name and parent)",
                    dir.display()
                );
                Ok(LoadedRig { body: Some((k as u32 + 1, n)), ..l })
            });
            out.push((name.clone(), loaded));
        }
        out
    }).collect()
}

/// Move a model's frame by `offset` (model units): what drew at `p` draws at `p + offset`.
pub fn shift(model: &mut Model, offset: [f32; 3]) {
    for level in &mut model.levels {
        level.origin = std::array::from_fn(|k| level.origin[k] + offset[k]);
    }
    model.centre = std::array::from_fn(|k| model.centre[k] + offset[k]);
    model.top += offset[1];
}

/// Skinning rows of a rig posed about its own origin, for its chain [`shift`]ed by `offset`:
/// each row conjugated by the shift (x -> M (x - offset) + t + offset), so the bones still
/// turn about the rig's own joints.
pub fn shift_rows(rows: &mut [cubarium_gpu::frig::Rows], offset: [f32; 3]) {
    if offset == [0.0; 3] {
        return;
    }
    for r in rows {
        for k in 0..3 {
            r[k][3] += offset[k] - (r[k][0] * offset[0] + r[k][1] * offset[1] + r[k][2] * offset[2]);
        }
    }
}

/// How the rigged fine animals draw (`render.fine.animal_draw`): SKIN's bending voxels or
/// LIVE's posed mesh voxelised each frame (`cubarium_gpu::fine_live`).
pub fn style(config: &super::FineConfig) -> cubarium_gpu::fine::FineStyle {
    match config.animal_draw {
        super::FineAnimalDraw::Skin => cubarium_gpu::fine::FineStyle::Skin,
        super::FineAnimalDraw::Live => cubarium_gpu::fine::FineStyle::Live,
    }
}

/// The fine pass's instances: each fine animal following its figure (its species' model,
/// posed by its own rows when it has some, its colours from its palette offset), each fine plant at its slot (model `plant_model`,
/// with its quarter turn; none without one); nothing while the trial is off.
pub fn instances(
    config: &super::FineConfig,
    animals: &[(u64, usize, Option<(u32, u32)>, u32)],
    plants: &[(crate::sink::gpu::voxel::PlantSlot, u8)],
    plant_model: Option<usize>,
    exponent: f32,
) -> Vec<cubarium_gpu::wgpu_backend::render_core::FineInstance> {
    use cubarium_gpu::wgpu_backend::render_core::{FineInstance, FinePlace};
    if !config.enabled {
        return Vec::new();
    }
    let animals = animals.iter().map(|&(id, model, pose, tint)| FineInstance { key: id, model, place: FinePlace::Figure { id, pose, tint } });
    let plants = plant_model.into_iter().flat_map(|model| plants.iter().map(move |&(s, quarter)| FineInstance {
        key: (1 << 63) | s.stand,
        model,
        place: FinePlace::Plant { root: s.root.map(|v| v as f32), quarter, plant: Some(s.plant), exponent, top: s.top as f32 },
    }));
    animals.chain(plants).collect()
}

#[cfg(test)]
mod tests {
    use cubarium_gpu::wgpu_backend::render_core::FinePlace;

    /// BODY-DRAW: the stand-in is the id's alone (the same every call, so after a load), in
    /// range, and spreads ids over every build and tone (a run of ids is not one build).
    #[test]
    fn the_stand_in_is_the_ids_own_and_spreads_over_builds_and_tones() {
        let mut seen = std::collections::BTreeSet::new();
        for id in 0..200u64 {
            let (b, t) = super::stand_in(id, 2, 3);
            assert_eq!((b, t), super::stand_in(id, 2, 3));
            assert!(b < 2 && t < 3, "id {id}: {b}, {t}");
            assert_eq!(super::stand_in(id, 2, 5).0, b, "id {id}: its build does not hang on the tones");
            seen.insert((b, t));
        }
        assert_eq!(seen.len(), 6, "every build with every tone: {seen:?}");
        assert!((0..8u64).map(|id| super::stand_in(id, 2, 3).0).collect::<std::collections::BTreeSet<_>>().len() == 2);
        assert_eq!(super::stand_in(7, 1, 1), (0, 0));
        assert_eq!(super::stand_in(7, 0, 0), (0, 0), "no bodies or tones reads as one");
    }

    /// BODY-DRAW: the shipped colonist entry loads, with its switch on, as one rig a body (the
    /// man's body 0 of 2, the woman's 1), each with rest and walk and the five skin tones;
    /// with it off, nothing of the colonist's loads.
    #[test]
    fn the_colonists_bodies_load_only_with_their_switch() {
        let root = crate::manifest_dir().join("../..");
        let mut entry = super::super::FineRig::colonist();
        entry.dir = root.join(&entry.dir);
        entry.bodies = entry.bodies.iter().map(|d| root.join(d)).collect();
        let config = |on: bool| super::super::FineConfig {
            enabled: true, colonist_bodies: on, rigs: std::collections::BTreeMap::from([("colonist".to_string(), entry.clone())]), ..Default::default()
        };
        assert!(super::load_rigs(&config(false), 0.125).is_empty(), "off: not loaded");
        let loaded = super::load_rigs(&config(true), 0.125);
        assert_eq!(loaded.len(), 2);
        for (k, (name, l)) in loaded.into_iter().enumerate() {
            let l = l.unwrap_or_else(|e| panic!("body {k}: {e:#}"));
            assert_eq!((name.as_str(), l.founder, l.body), ("colonist", cubarium_voxel_fauna::Founder::Colonist, Some((k as u32, 2))));
            assert!(l.rig.clip("walk").is_some_and(|c| c.speed_mps == Some(1.0)) && l.rig.clip("rest").is_some(), "body {k}: its clips");
            assert_eq!(l.tints.map(|t| t.steps), Some(4), "body {k}: five tones");
        }
    }

    /// BODY-DRAW-2: each colonist body has its head (joined in its model): at its finest level,
    /// in the rig's bind, it stands 1.00 m (8 world voxels of 0.125 m) from its soles to its
    /// crown, within a finest voxel (1/256 m), the sim's colonist's height.
    #[test]
    fn each_colonist_body_stands_a_metre_to_its_crown() {
        let root = crate::manifest_dir().join("../..");
        let entry = super::super::FineRig::colonist();
        for dir in std::iter::once(&entry.dir).chain(&entry.bodies) {
            let e = super::super::FineRig { dir: root.join(dir), bodies: Vec::new(), ..entry.clone() };
            let l = super::load_rig("colonist", &e, 0.125).unwrap_or_else(|err| panic!("{}: {err:#}", dir.display()));
            let (lo, hi, size) = level_boxes(&l.model)[0];
            assert_eq!(size, 1.0 / 32.0, "{}: the finest level", dir.display());
            let tall = hi[1] - lo[1];
            assert!((tall - 8.0).abs() <= size + 1e-4, "{}: {tall} world voxels tall, not 8 (1.00 m)", dir.display());
        }
    }

    #[test]
    fn disabled_fine_needs_no_models() {
        let config = super::super::FineConfig { enabled: false, normal_px: f32::NAN, ..Default::default() };
        assert!(super::load_plant(&config, true, 0.125).unwrap().is_none());
        assert!(super::load_rigs(&config, 0.125).is_empty());
    }

    #[test]
    fn a_fine_bloomcrown_loads_without_the_old_static_animal_model() {
        let dir = std::env::temp_dir().join(format!("fine-plant-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut file = b"FVX1\x00".to_vec();
        file.extend(0.125f32.to_le_bytes());
        file.extend(1u16.to_le_bytes());
        file.extend(b"\x01\x04plum\x00"); // One material, zero bones.
        file.extend(1u32.to_le_bytes());
        file.extend([0, 0, 0, 0, 0, 0, 0, super::Tag::Trunk.to_byte(), 0]);
        std::fs::write(dir.join("bloomcrown.fvx"), file).unwrap();
        let config = super::super::FineConfig { enabled: true, models_dir: dir.clone(), ..Default::default() };
        let model = super::load_plant(&config, true, 0.125);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(model.unwrap().unwrap().name, "bloomcrown");
    }

    #[test]
    fn animal_draw_live_selects_the_live_style_and_loads_the_rig_it_draws() {
        use cubarium_gpu::fine::FineStyle;
        let dir = std::env::temp_dir().join(format!("fine-live-style-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        cubarium_gpu::frig::write(&dir, &rig).unwrap();
        let mut config = super::super::FineConfig { enabled: true, rig_dir: Some(dir.clone()), rig_per_world: Some(4), rigs: Default::default(), ..Default::default() };
        assert_eq!(super::style(&config), FineStyle::Skin);
        config.animal_draw = super::super::FineAnimalDraw::Live;
        assert_eq!(super::style(&config), FineStyle::Live);
        let mut loaded = super::load_rigs(&config, 0.125);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(loaded.len(), 1);
        let (name, l) = loaded.pop().unwrap();
        let l = l.expect("a rig to draw LIVE from");
        assert_eq!((name.as_str(), l.founder), ("frondgrazer", cubarium_voxel_fauna::Founder::Browser));
        assert_eq!(l.rig, rig);
        assert_eq!(l.model.levels.len(), 3, "the old form's 4 voxels a world voxel: one level a halving");
    }

    #[test]
    fn the_fine_pass_off_draws_nothing_and_on_follows_each_figure_with_its_pose() {
        let slot = crate::sink::gpu::voxel::PlantSlot { stand: 9, species: cubarium_voxel_flora::Species::Bloomcrown, plant: 3, root: [4, 5, 6], top: 7, fine: None };
        let animals = [(11, 0, Some((0, 31)), 0), (12, 2, None, 40)];
        let mut config = super::super::FineConfig { enabled: false, ..Default::default() };
        assert!(super::instances(&config, &animals, &[(slot, 1)], Some(1), 1.5).is_empty());
        config.enabled = true;
        let list = super::instances(&config, &animals, &[(slot, 1)], Some(1), 1.5);
        assert_eq!(list.len(), 3);
        assert_eq!((list[0].model, list[0].place), (0, FinePlace::Figure { id: 11, pose: Some((0, 31)), tint: 0 }));
        assert_eq!((list[1].model, list[1].place), (2, FinePlace::Figure { id: 12, pose: None, tint: 40 }), "its palette offset rides with it");
        assert!(matches!(list[2].place, FinePlace::Plant { quarter: 1, plant: Some(3), .. }));
        assert_eq!(list[2].model, 1);
        assert!(list.iter().map(|i| i.key).collect::<std::collections::HashSet<_>>().len() == 3, "keys are unique");
        assert_eq!(super::instances(&config, &animals, &[(slot, 1)], None, 1.5).len(), 2, "no plant model: no fine plants");
    }

    /// A shifted chain posed by conjugated rows lands where the unshifted chain posed by the
    /// rows lands, moved by the offset (a bone turning about its own joint, not the anchor).
    #[test]
    fn shifted_rows_turn_the_shifted_chain_about_the_rigs_own_joints() {
        let offset = [-0.5f32, 0.25, 0.75];
        // A quarter turn about y, then a move: hand-built rows.
        let row: cubarium_gpu::frig::Rows = [[0.0, 0.0, 1.0, 0.3], [0.0, 1.0, 0.0, -0.2], [-1.0, 0.0, 0.0, 0.1]];
        let apply = |r: &cubarium_gpu::frig::Rows, p: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| r[k][0] * p[0] + r[k][1] * p[1] + r[k][2] * p[2] + r[k][3]) };
        let mut shifted = [row];
        super::shift_rows(&mut shifted, offset);
        for p in [[0.0f32, 0.0, 0.0], [1.0, 2.0, -3.0], [0.5, -0.5, 0.25]] {
            let want: [f32; 3] = std::array::from_fn(|k| apply(&row, p)[k] + offset[k]);
            let got = apply(&shifted[0], std::array::from_fn(|k| p[k] + offset[k]));
            for k in 0..3 {
                assert!((got[k] - want[k]).abs() < 1e-5, "{p:?}: {got:?} != {want:?}");
            }
        }
        let mut identity = [cubarium_gpu::frig::IDENTITY];
        super::shift_rows(&mut identity, offset);
        assert_eq!(identity[0], cubarium_gpu::frig::IDENTITY, "the rest pose stays the identity");
    }

    /// The drawn body's x span (model units) of each level of `m`, posed by `rows` (empty: at
    /// rest), from every face's corners.
    fn level_spans(m: &cubarium_gpu::fine::Model, rows: &[cubarium_gpu::frig::Rows]) -> Vec<(f32, f32, f32)> {
        m.levels
            .iter()
            .map(|level| {
                let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                for i in 0..level.faces.len() {
                    for c in cubarium_gpu::fine_skin::face_corners(level, i, rows).0 {
                        lo = lo.min(c[0]);
                        hi = hi.max(c[0]);
                    }
                }
                (lo, hi, level.size)
            })
            .collect()
    }

    /// SIZE-TRUE: each level's drawn box (model units, all three axes) at rest, and its voxel.
    fn level_boxes(m: &cubarium_gpu::fine::Model) -> Vec<([f32; 3], [f32; 3], f32)> {
        m.levels
            .iter()
            .map(|level| {
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for i in 0..level.faces.len() {
                    for c in cubarium_gpu::fine_skin::face_corners(level, i, &[]).0 {
                        for a in 0..3 {
                            lo[a] = lo[a].min(c[a]);
                            hi[a] = hi[a].max(c[a]);
                        }
                    }
                }
                (lo, hi, level.size)
            })
            .collect()
    }

    /// SHREDDER-SIZE: an entry's `scale` draws its rig that many times its size at every level
    /// (hand-worked: the 0.5 m test cylinder at 1.5 is 0.75 m, 6 world voxels of 0.125 m; a
    /// level's span is the body's give or take the bake rule's half voxel each end), moves its
    /// walk's ground speed and length with it, and a scale that is not positive is refused.
    #[test]
    fn an_entrys_scale_sizes_its_chain_at_every_level_and_its_walk_speed_with_it() {
        use super::super::FineRig;
        let dir = std::env::temp_dir().join(format!("fine-rig-scale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.02);
        cubarium_gpu::frig::write(&dir, &rig).unwrap();
        let entry = FineRig { dir: dir.clone(), per_world: 8, levels: 4, scale: 1.5, ..FineRig::default() };
        let big = super::load_rig("littershredder", &entry, 0.125);
        let plain = super::load_rig("littershredder", &FineRig { scale: 1.0, ..entry.clone() }, 0.125);
        let refused: Vec<_> = [0.0, -1.0, f64::NAN].iter().map(|&scale| super::load_rig("littershredder", &FineRig { scale, ..entry.clone() }, 0.125).is_err()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let (big, plain) = (big.unwrap(), plain.unwrap());
        assert_eq!(refused, [true; 3], "a scale of 0, below 0 or not a number is refused");
        for (k, (lo, hi, size)) in level_spans(&big.model, &[]).into_iter().enumerate() {
            let span = hi - lo;
            assert!(span >= 6.0 - size && span <= 6.0 + 2.0 * size, "level {k} (voxel {size}): spans {span} world voxels, not 6");
            assert!(lo.abs() <= size, "level {k}: starts at {lo}, not the rig's origin");
        }
        for (k, (lo, hi, size)) in level_spans(&plain.model, &[]).into_iter().enumerate() {
            assert!((hi - lo - 4.0).abs() <= 2.0 * size, "level {k}: the unscaled rig spans {} world voxels, not 4", hi - lo);
        }
        assert!((big.rig.length_m - 0.75).abs() < 1e-6);
        let speed = |r: &cubarium_gpu::frig::Rig| r.clip("walk").unwrap().speed_mps.unwrap();
        assert!((speed(&big.rig) - 1.5 * speed(&plain.rig)).abs() < 1e-6, "the walk covers 1.5 times the ground a cycle");
        // The pose driver reads the scaled rig: the same clip rate at 1.5 times the speed.
        let wrap = [None, None];
        let d_big = cubarium_gpu::fine_pose::PoseDriver::with_clips(&big.rig, 0.125, wrap, &big.clips);
        let d_plain = cubarium_gpu::fine_pose::PoseDriver::with_clips(&plain.rig, 0.125, wrap, &plain.clips);
        assert!((d_big.walk_clip_rate(6.0, false) - d_plain.walk_clip_rate(4.0, false)).abs() < 1e-9);
    }

    /// The rig folder a shipped entry names, under `CUBARIUM_RIG_ROOT` or the checkout.
    fn real_rig(entry: super::super::FineRig) -> super::super::FineRig {
        let root = std::env::var_os("CUBARIUM_RIG_ROOT").map_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."), std::path::PathBuf::from);
        super::super::FineRig { dir: root.join(&entry.dir), ..entry }
    }

    /// SIZE-TRUE: a shipped species' chain, in its rig's rest pose, is the sim adult's
    /// `[length, height, width]` in world voxels at every level, the world-voxel level
    /// included: the length within a finest voxel at every level, and at the last level each
    /// dimension the whole voxels it rounds to (the sim's own: 3 x 1 x 1, 6 x 3 x 3).
    fn assert_true_size(name: &str, entry: super::super::FineRig, sim: [f32; 3]) {
        let l = super::load_rig(name, &entry, 0.125).expect("the rig loads");
        let fine = 1.0 / entry.per_world as f32;
        // For the record, before SIZE-TRUE: the ball rule alone (`true_size` false).
        let before = super::load_rig(name, &super::super::FineRig { true_size: false, ..entry.clone() }, 0.125).expect("the rig loads").model;
        for (k, (lo, hi, size)) in level_boxes(&before).iter().enumerate() {
            let dims = [0, 1, 2].map(|a| hi[a] - lo[a]);
            eprintln!("{name} before, level {k} (voxel {size}): {:.4} x {:.4} x {:.4} world voxels (long, tall, wide)", dims[0], dims[1], dims[2]);
        }
        let boxes = level_boxes(&l.model);
        for (k, (lo, hi, size)) in boxes.iter().enumerate() {
            let dims = [0, 1, 2].map(|a| hi[a] - lo[a]);
            eprintln!("{name} level {k} (voxel {size}): x {:.4} .. {:.4}, {:.4} x {:.4} x {:.4} world voxels (long, tall, wide)", lo[0], hi[0], dims[0], dims[1], dims[2]);
            assert!((dims[0] - sim[0]).abs() <= fine + 1e-4, "{name} level {k}: {} world voxels long, not {}", dims[0], sim[0]);
        }
        let (lo, hi, size) = boxes.last().unwrap();
        assert_eq!(*size, 1.0, "{name}: the last level is the world voxel");
        assert_eq!([0, 1, 2].map(|a| hi[a] - lo[a]), sim, "{name}: the world-voxel level is the sim's body");
    }

    /// SIZE-TRUE on the littershredder's own rig (tracked at
    /// `<root>/assets/fine-rigs/littershredder`, `<root>` the checkout or
    /// `CUBARIUM_RIG_ROOT`): its fine body is the sim adult's 0.375 m, 3 world voxels long, at
    /// every level, the world-voxel level 3 x 1 x 1 (before: 4 long there), centred on its
    /// coarse model (cells x -1.5..1.5 round the anchor); every claw at rest meets the ground
    /// within a fine voxel; and one height holds every claw at rest and the walk's lowest claw
    /// (the planted one) in every frame within a fine voxel of the ground. The shipped offset
    /// (up 0.016 world voxels, the entry before SHREDDER-SIZE) is not that height: it lets the
    /// walk's planted claw sink 1.2 to 2.2 mm, printed here, not held.
    #[test]
    fn the_littershredders_fine_body_is_the_sims_size_at_every_level_and_stands_on_its_claws() {
        use super::super::FineRig;
        let entry = real_rig(FineRig::littershredder());
        assert_true_size("littershredder", entry.clone(), [3.0, 1.0, 1.0]);
        let unit = 0.125f32;
        let l = super::load_rig("littershredder", &entry, f64::from(unit)).expect("the rig loads");
        let nb = l.rig.bones.len();
        let rest_rows = l.rig.clip(&entry.rest_clip).unwrap().rows_at(entry.rest_at_s, nb, unit);
        let fine = 1.0 / entry.per_world as f32;
        let (lo, hi, _) = level_spans(&l.model, &[]).pop().unwrap();
        assert_eq!((lo, hi), (-1.5, 1.5), "the world-voxel level on the coarse model's cells");
        // The claws' lowest points, from the mesh posed by the rig's own rows (about its own
        // origin) and raised by the offset: world voxels above the ground.
        let mesh = &l.rig.meshes[0];
        let claws: Vec<u8> = l.rig.bones.iter().enumerate().filter(|(_, b)| b.name.ends_with("claw")).map(|(i, _)| i as u8).collect();
        assert_eq!(claws.len(), 12, "six pairs of legs");
        let lows = |rows: &[cubarium_gpu::frig::Rows]| -> Vec<f32> {
            let mut low = vec![f32::MAX; claws.len()];
            for v in 0..mesh.positions.len() {
                let w = mesh.weights[v];
                let main = (0..4).max_by_key(|&k| w[k]).unwrap();
                let Some(c) = claws.iter().position(|&b| b == mesh.joints[v][main]) else { continue };
                let p = mesh.positions[v].map(|x| x / unit);
                let y: f32 = (0..4).map(|k| f32::from(w[k]) / 255.0 * { let r = &rows[usize::from(mesh.joints[v][k])][1]; r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3] }).sum::<f32>() + l.offset[1];
                low[c] = low[c].min(y);
            }
            low
        };
        let mm = |v: f32| v * unit * 1000.0;
        let at_rest = lows(&rest_rows);
        eprintln!("at rest, the claws' lowest points: {:?} mm", at_rest.iter().map(|&v| mm(v)).collect::<Vec<_>>());
        assert!(at_rest.iter().all(|y| y.abs() <= fine), "at rest a claw stands more than a fine voxel off the ground");
        let walk = l.rig.clip(&entry.walk_clip).unwrap();
        let planted: Vec<f32> = (0..walk.frames).map(|f| lows(&walk.rows_at(f as f64 / f64::from(walk.fps), nb, unit)).into_iter().fold(f32::MAX, f32::min)).collect();
        let (lo, hi) = planted.iter().chain(&at_rest).fold((f32::MAX, f32::MIN), |(lo, hi), &y| (lo.min(y), hi.max(y)));
        eprintln!("the walk's planted claw: {:?} mm; every claw at rest and the walk's planted claw: {:.2} .. {:.2} mm, middle {:.2} mm", planted.iter().map(|&v| mm(v)).collect::<Vec<_>>(), mm(lo), mm(hi), mm(0.5 * (lo + hi)));
        let raise = -0.5 * (lo + hi);
        eprintln!("raised {:.2} mm more (offset up {:.4} world voxels), every claw at rest and the walk's planted claw within {:.2} mm", mm(raise), l.offset[1] + raise, mm(0.5 * (hi - lo)));
        for (f, y) in planted.iter().enumerate() {
            assert!((y + raise).abs() <= fine, "walk frame {f}: the planted claw {:.2} mm off the ground at the best height", mm(y + raise));
        }
    }

    /// SIZE-TRUE on the frondgrazer's own rig (tracked, as above, at
    /// `assets/fine-rigs/frondgrazer`): the sim adult's 0.75 m, 6 world voxels
    /// long, at every level, the world-voxel level 6 x 3 x 3 (before: 6 x 5 x 4).
    #[test]
    fn the_frondgrazers_fine_body_is_the_sims_size_at_every_level() {
        assert_true_size("frondgrazer", real_rig(super::super::FineRig::frondgrazer()), [6.0, 3.0, 3.0]);
    }

    /// BELLWING-LOOK on the bellwing's own rig (made by `art/gen/tools/bellwing_rig.py`,
    /// installed at `<root>/assets/fine-rigs/bellwing`): with no pigment its lip
    /// is the picked cyan (#40F6FF, cobalt-cyan), full bloomcrown pigment draws it magenta
    /// (#FF19CE, mix-cobalt-magenta-lip) and full lanternberry pigment amber (#FFB341, "amber
    /// 2a"); the bell's crown and middle (#2C2693, #2F34B7, #2A4BD1) are the same at every
    /// pigment; both clips and seven levels load.
    #[test]
    fn the_bellwings_lip_follows_its_pigment_and_its_bell_stays_cobalt() {
        let entry = real_rig(super::super::FineRig::bellwing());
        let l = super::load_rig("bellwing", &entry, 0.125).expect("the rig loads");
        assert_eq!(l.model.levels.len(), 7);
        for (k, lv) in l.model.levels.iter().enumerate() {
            eprintln!("bellwing level {k}: voxel {:.5} m, {} voxels, {} faces, {} device bytes", lv.size * 0.125, lv.voxels, lv.faces.len(), lv.bytes());
        }
        eprintln!("bellwing palette: {} entries, {} bytes", l.model.palette.len(), l.model.palette.len() * 32);
        assert!(l.rig.clip("hover").is_some() && l.rig.clip("feed").is_some());
        let t = l.tints.expect("its tints");
        let lin = |c: u32| cubarium_gpu::palette::srgb_linear(c);
        let row = |m: f32, a: f32| &l.model.palette[t.offset([m, a]) as usize..][..t.stride as usize];
        let has = |r: &[cubarium_gpu::fine::Colour], c: u32| r.iter().any(|x| x.base == lin(c));
        assert!(has(row(0.0, 0.0), 0x40F6FF), "no pigment: the cyan lip");
        assert!(has(row(1.0, 0.0), 0xFF19CE) && !has(row(1.0, 0.0), 0x40F6FF), "bloomcrown pigment: the magenta lip");
        assert!(has(row(0.0, 1.0), 0xFFB341) && !has(row(0.0, 1.0), 0x40F6FF), "lanternberry pigment: the amber lip");
        // The bell's untinted colours, as the model's palette holds them (6-bit bins).
        let bin = |c: u32| lin(c & 0xFCFCFC | 0x020202);
        for m in 0..=4 {
            for a in 0..=4 {
                let r = row(m as f32 / 4.0, a as f32 / 4.0);
                for bell in [0x2C2693, 0x2F34B7, 0x2A4BD1] {
                    assert!(r.iter().any(|x| x.base == bin(bell)), "pigment ({m}/4, {a}/4): bell #{bell:06X} kept");
                }
            }
        }
    }

    // ---- BELLWING-PERCH: the landed looks on the bellwing's own rig -------------------------

    const PERCH_LOOK: cubarium_gpu::fine_pose::PoseLook = cubarium_gpu::fine_pose::PoseLook { fade_s: 0.3, walk_min_bl_s: 0.05, speed_smooth_s: 0.25 };

    /// The bellwing's rig loaded as `render.fine.bellwing_perch = perch` loads it.
    fn perched_rig(perch: super::super::BellwingPerch) -> super::LoadedRig {
        let mut config = super::super::FineConfig { enabled: true, bellwing_perch: perch, bellwing_perch_fold_s: 0.4, bellwing_perch_idle_s: 2.0, ..Default::default() };
        config.rigs = std::collections::BTreeMap::from([("bellwing".to_string(), real_rig(super::super::FineRig::bellwing()))]);
        let (_, l) = super::load_rigs(&config, 0.125).pop().expect("one entry");
        l.expect("the rig loads")
    }

    /// The rig's vertices that one bone alone moves, after `rows`: (bone, [x, y, z]) in world
    /// voxels from the rig's origin (the body's anchor: what it is perched on is y = 0).
    fn posed(l: &super::LoadedRig, rows: &[cubarium_gpu::frig::Rows]) -> Vec<(usize, [f32; 3])> {
        let mesh = &l.rig.meshes[0];
        mesh.positions.iter().enumerate().filter(|(v, _)| mesh.weights[*v][0] == 255).map(|(v, p)| {
            let (b, p) = (usize::from(mesh.joints[v][0]), p.map(|x| x / 0.125));
            let r = &rows[b];
            (b, std::array::from_fn(|k| r[k][0] * p[0] + r[k][1] * p[1] + r[k][2] * p[2] + r[k][3]))
        }).collect()
    }

    /// Body 7 holding still for `frames` frames, flying or landed: every frame's rows.
    fn hold(d: &mut cubarium_gpu::fine_pose::PoseDriver, now: &mut f64, frames: usize, air: bool) -> Vec<Vec<cubarium_gpu::frig::Rows>> {
        let flying: std::collections::HashSet<u64> = if air { [7].into() } else { Default::default() };
        (0..frames).map(|_| {
            *now += 1.0 / 60.0;
            d.step_flying(*now, &[cubarium_gpu::fine_pose::Seen { id: 7, pos: [10.0, 4.0], eating: false }], &flying, &PERCH_LOOK);
            d.rows(7, &PERCH_LOOK).expect("seen")
        }).collect()
    }

    fn row_gap(a: &[cubarium_gpu::frig::Rows], b: &[cubarium_gpu::frig::Rows]) -> f32 {
        a.iter().zip(b).flat_map(|(x, y)| (0..3).flat_map(move |r| (0..4).map(move |c| (x[r][c] - y[r][c]).abs()))).fold(0.0, f32::max)
    }

    /// BELLWING-PERCH on the bellwing's own rig (`assets/fine-rigs/bellwing`):
    /// - `hover` landed is the hovering pose, still, the bell standing well clear of what it
    ///   is perched on (on its siphon);
    /// - `folded` and `idle` landed set the bell's lip on it (within a fine voxel, nothing
    ///   under it), the siphon's tip no lower than the lip;
    /// - `folded`'s vanes lie along the bell: every vane's mean and furthest gap off the bell's
    ///   outer surface under 0.8 of the hovering vane's, its reach from the axis less than
    ///   hovering (the lower pair hangs close to the axis already while hovering, and a vane
    ///   folded onto a bell that widens to the rim cannot come much nearer it), and hold still;
    /// - `idle`'s vanes stay spread (as far out as hovering ones, within a tenth) and move
    ///   over the period: half a period apart the pose differs, a whole period apart it is
    ///   the same;
    /// - a flying bellwing's rows are the same, frame for frame, under all three.
    #[test]
    fn the_bellwings_landed_looks_settle_fold_and_drift_and_leave_flight_alone() {
        use super::super::BellwingPerch as P;
        let fine = 1.0 / 64.0;
        let mut flown = Vec::new();
        let mut landed = std::collections::BTreeMap::new();
        for perch in P::ALL {
            let l = perched_rig(perch);
            assert_eq!(l.clips.perch.is_some(), perch != P::Hover);
            let mut d = cubarium_gpu::fine_pose::PoseDriver::with_clips(&l.rig, 0.125, [None, None], &l.clips);
            let mut now = 0.0;
            flown.push(hold(&mut d, &mut now, 90, true));
            // Landed: the landing (0.4 s) and the fades done, then a period (2 s) of frames.
            let rows = hold(&mut d, &mut now, 60 + 121, false);
            let (a, half, whole) = (&rows[60], &rows[120], &rows[180]);
            let at = posed(&l, a);
            let low = |bones: std::ops::RangeInclusive<usize>| at.iter().filter(|(b, _)| bones.contains(b)).map(|(_, p)| p[1]).fold(f32::INFINITY, f32::min);
            // The bell's outer surface: its widest reach from the axis in each height band (a
            // sixteenth of a world voxel); a vane voxel's gap to the bell is its reach from the
            // axis less the bell's at its height (all of its reach above or below the bell).
            let band = |y: f32| (y * 16.0).floor() as i32;
            let mut bell_r: std::collections::HashMap<i32, f32> = Default::default();
            for (_, p) in at.iter().filter(|(b, _)| *b == 0) {
                let r = bell_r.entry(band(p[1])).or_insert(0.0);
                *r = r.max(p[0].hypot(p[2]));
            }
            let stats = |r: Vec<f32>| (r.iter().sum::<f32>() / r.len() as f32, r.iter().copied().fold(0.0, f32::max));
            let reach = |bone: usize| stats(at.iter().filter(|(b, _)| *b == bone).map(|(_, p)| p[0].hypot(p[2])).collect());
            let gap = |bone: usize| stats(at.iter().filter(|(b, _)| *b == bone).map(|(_, p)| (p[0].hypot(p[2]) - bell_r.get(&band(p[1])).copied().unwrap_or(0.0)).max(0.0)).collect());
            let vanes: Vec<(f32, f32)> = (1..=4).map(reach).collect();
            let gaps: Vec<(f32, f32)> = (1..=4).map(gap).collect();
            eprintln!("{}: bell's lowest {:.3}, siphon's lowest {:.3}, whole body's lowest {:.3} voxels; vanes (mean, furthest from the axis) {vanes:?}; (mean, furthest off the bell) {gaps:?}; half a period on {:.4}, a period on {:.4}",
                perch.name(), low(0..=0), low(5..=7), low(0..=7), row_gap(a, half), row_gap(a, whole));
            landed.insert(perch.name(), (low(0..=0), low(5..=7), low(0..=7), vanes, row_gap(a, half), row_gap(a, whole), gaps));
        }
        assert!(flown[1] == flown[0] && flown[2] == flown[0], "flying is the same under every landed look");
        assert!(row_gap(&flown[0][10], &flown[0][22]) > 0.05, "and it beats");
        let (hover, folded, idle) = (&landed["hover"], &landed["folded"], &landed["idle"]);
        assert!(hover.0 > 0.3 && hover.4 == 0.0 && hover.5 == 0.0, "hover: the bell {} voxels up, still", hover.0);
        for (name, l) in [("folded", folded), ("idle", idle)] {
            assert!(l.0.abs() <= fine, "{name}: the bell's lip {} voxels from what it is perched on", l.0);
            assert!(l.2 >= -fine, "{name}: something {} voxels under what it is perched on", l.2);
            assert!(l.1 >= l.0 - fine, "{name}: the siphon's tip {} under the lip {}", l.1, l.0);
        }
        for k in 0..4 {
            assert!(folded.3[k].0 < hover.3[k].0 && folded.3[k].1 < hover.3[k].1, "vane {k}: folded {:?}, hovering {:?} from the axis", folded.3[k], hover.3[k]);
            assert!(folded.6[k].0 < 0.8 * hover.6[k].0 && folded.6[k].1 < 0.8 * hover.6[k].1, "vane {k}: folded {:?}, hovering {:?} off the bell", folded.6[k], hover.6[k]);
            assert!(idle.3[k].1 > 0.9 * hover.3[k].1, "vane {k}: idle {:?} stays spread (hovering {:?})", idle.3[k], hover.3[k]);
        }
        assert!(folded.4 == 0.0 && folded.5 == 0.0, "folded holds still");
        assert!(idle.4 > 0.02 && idle.5 < 0.1 * idle.4, "idle moves over its period: half {} whole {}", idle.4, idle.5);
    }

    /// BELLWING-PERCH on the bellwing's own rig: landing and taking off, no frame moves a row
    /// further than three times its even share of the way between the flying poses and the
    /// landed one over the fold time (the fold eases in and out, so it peaks at one and a half
    /// times even; the short fades between the beat and the fold's ends add the rest), and
    /// that is a small part of the way.
    #[test]
    fn the_bellwing_lands_and_takes_off_without_a_jump() {
        use super::super::BellwingPerch as P;
        for perch in [P::Folded, P::Idle] {
            let l = perched_rig(perch);
            let mut d = cubarium_gpu::fine_pose::PoseDriver::with_clips(&l.rig, 0.125, [None, None], &l.clips);
            let mut now = 0.0;
            let mut rows = hold(&mut d, &mut now, 45, true);
            rows.extend(hold(&mut d, &mut now, 150, false));
            let landed = rows.last().unwrap().clone();
            rows.extend(hold(&mut d, &mut now, 90, true));
            let way = rows[..45].iter().map(|r| row_gap(r, &landed)).fold(0.0, f32::max);
            let share = way * (1.0 / 60.0) / 0.4;
            let worst = rows.windows(2).map(|w| row_gap(&w[0], &w[1])).fold(0.0, f32::max);
            eprintln!("{}: the way {way:.3}, a frame's even share {share:.4}, the worst frame {worst:.4}", perch.name());
            assert!(way > 0.5, "the landed pose is far from the flying one: {way}");
            assert!(worst <= 3.0 * share, "{}: a frame moved {worst}, its even share is {share}", perch.name());
            assert!(row_gap(rows.last().unwrap(), &landed) > 0.5 * way, "it took off again");
        }
    }

    /// Every vertex of the rig's finest mesh posed by `rows` (its weights blended): world
    /// voxels from the rig's origin, in the rig's frame.
    fn skinned(l: &super::LoadedRig, rows: &[cubarium_gpu::frig::Rows]) -> Vec<[f32; 3]> {
        let mesh = &l.rig.meshes[0];
        mesh.positions.iter().enumerate().map(|(v, p)| {
            let p = p.map(|x| x / 0.125);
            let mut q = [0.0f32; 3];
            for i in 0..4 {
                let w = f32::from(mesh.weights[v][i]) / 255.0;
                if w > 0.0 {
                    let r = &rows[usize::from(mesh.joints[v][i])];
                    for k in 0..3 {
                        q[k] += w * (r[k][0] * p[0] + r[k][1] * p[1] + r[k][2] * p[2] + r[k][3]);
                    }
                }
            }
            q
        }).collect()
    }

    /// BELLWING-WALL (Wrysk 2026-12-08: "turn the bell so its lip rests against the wall, like
    /// a moth on a tree trunk"), on the bellwing's own rig, `folded` and `idle`, on each of the
    /// four sides of a wall and at four headings, through the landing and a whole landed loop:
    /// - landed, the bell's crown points straight out of the wall (its own up within 3 degrees
    ///   of the face's outward normal), so its lip's normal points into the face;
    /// - no vertex of the body is inside the wall (past the face's plane by more than 1e-3
    ///   voxels), and the lip lies on the face (the body's nearest point within a finest
    ///   voxel, 1/64, of the plane);
    /// - the bell sits on the face it clings to: no part of the body below that face's row
    ///   (BELLWING-WALL-FIX), its axis within the row;
    /// - the landing turns it there with no jump (no frame moves a row more than three times
    ///   its even share of the way over the fold time), and taking off it is the flying body
    ///   again, frame for frame as one that never landed;
    /// - a body landed on the ground beside it in the same driver is posed as one in a driver
    ///   with no wall at all.
    #[test]
    fn a_bellwing_on_a_wall_lays_its_lip_on_the_face() {
        use super::super::BellwingPerch as P;
        use cubarium_gpu::fine_pose::{Cling, PoseDriver, Seen, States};
        let fine = 1.0 / 64.0;
        let (pos, base) = ([10.3f32, 4.6f32], 3.2f32);
        for perch in [P::Folded, P::Idle] {
            let l = perched_rig(perch);
            for into in [[1i8, 0i8], [-1, 0], [0, 1], [0, -1]] {
                for heading in [0.0f32, 0.7, 2.0, -2.5] {
                    let cell = [
                        (pos[0].floor() as i32 + i32::from(into[0])) as u32,
                        3,
                        (pos[1].floor() as i32 + i32::from(into[1])) as u32,
                    ];
                    let cling = Cling { cell, into, heading, base_m: base * 0.125 };
                    let (ix, iz) = (f32::from(into[0]), f32::from(into[1]));
                    // The face's plane along its axis and the body's coordinate there.
                    let plane = if ix != 0.0 { if ix > 0.0 { cell[0] as f32 } else { cell[0] as f32 + 1.0 } } else if iz > 0.0 { cell[2] as f32 } else { cell[2] as f32 + 1.0 };
                    let (sh, ch) = heading.sin_cos();
                    let world = |q: [f32; 3]| [pos[0] + q[0] * sh - q[2] * ch, base + q[1], pos[1] + q[0] * ch + q[2] * sh];
                    let depth = |w: [f32; 3]| if ix != 0.0 { ix * (w[0] - plane) } else { iz * (w[2] - plane) };
                    let mut d = PoseDriver::with_clips(&l.rig, 0.125, [Some(160.0), None], &l.clips);
                    let mut plain = PoseDriver::with_clips(&l.rig, 0.125, [Some(160.0), None], &l.clips);
                    let mut now = 0.0;
                    let mut frame = |d: &mut PoseDriver, plain: &mut PoseDriver, air: bool| {
                        now += 1.0 / 60.0;
                        let seen = [Seen { id: 7, pos, eating: false }, Seen { id: 8, pos: [pos[0] + 6.0, pos[1]], eating: false }];
                        let flying: std::collections::HashSet<u64> = if air { [7, 8].into() } else { Default::default() };
                        let states = States { flying: flying.clone(), clinging: if air { Default::default() } else { [(7, cling)].into() }, ..States::default() };
                        d.step_states(now, &seen, &states, &PERCH_LOOK);
                        plain.step_states(now, &seen, &States { flying, ..States::default() }, &PERCH_LOOK);
                        let (a, b) = (d.rows(7, &PERCH_LOOK).unwrap(), d.rows(8, &PERCH_LOOK).unwrap());
                        assert_eq!(b, plain.rows(8, &PERCH_LOOK).unwrap(), "the body on the ground beside it");
                        (a, plain.rows(7, &PERCH_LOOK).unwrap())
                    };
                    let mut rows: Vec<_> = (0..45).map(|_| frame(&mut d, &mut plain, true).0).collect();
                    // The landing (0.4 s) and its fade, then the idle's whole loop (2 s).
                    let landed: Vec<_> = (0..60 + 121).map(|_| frame(&mut d, &mut plain, false).0).collect();
                    let way = rows.iter().map(|r| row_gap(r, &landed[59])).fold(0.0, f32::max);
                    rows.extend(landed.iter().cloned());
                    let worst = rows.windows(2).map(|w| row_gap(&w[0], &w[1])).fold(0.0, f32::max);
                    let share = way * (1.0 / 60.0) / 0.4;
                    let what = format!("{} into {into:?} heading {heading}", perch.name());
                    assert!(worst <= 3.0 * share, "{what}: a frame moved {worst}, its even share {share}");
                    for (f, r) in landed.iter().enumerate().skip(30).step_by(10) {
                        let b = &r[0];
                        let up = world([b[0][1], b[1][1], b[2][1]]);
                        let up = [up[0] - pos[0], up[1] - base, up[2] - pos[1]];
                        let out = -(up[0] * ix + up[2] * iz) / (up[0] * up[0] + up[1] * up[1] + up[2] * up[2]).sqrt();
                        assert!(out >= 3f32.to_radians().cos(), "{what} frame {f}: the crown is {:.1} degrees off the face's normal", out.clamp(-1.0, 1.0).acos().to_degrees());
                        let pts: Vec<[f32; 3]> = skinned(&l, r).into_iter().map(world).collect();
                        let deepest = pts.iter().map(|&w| depth(w)).fold(f32::NEG_INFINITY, f32::max);
                        assert!(deepest <= 1e-3, "{what} frame {f}: a vertex {deepest} voxels inside the wall");
                        assert!(deepest >= -fine, "{what} frame {f}: the nearest point {deepest} voxels off the face");
                        // BELLWING-WALL-FIX: nothing below the floor of the face's row, and the
                        // bell's axis no higher than the landed body's reach needs (a folded
                        // body's vanes reach past half a voxel, so the bell may stand a little
                        // above its row's top).
                        let lo = pts.iter().map(|w| w[1]).fold(f32::INFINITY, f32::min);
                        assert!(lo >= cell[1] as f32 - 1e-3, "{what} frame {f}: a vertex at y {lo:.3}, below the face's row {}", cell[1]);
                        let axis = base + b[1][3];
                        assert!(axis <= cell[1] as f32 + 1.0, "{what} frame {f}: the bell's axis at y {axis:.3}, above the face's row {}", cell[1]);
                    }
                    // Taking off: once the landing has run back and its fade is done, the
                    // flying body again.
                    let off: Vec<_> = (0..90).map(|_| frame(&mut d, &mut plain, true)).collect();
                    assert!(off[60..].iter().all(|(a, b)| row_gap(a, b) < 1e-5), "{what}: flying again, as one that never landed");
                }
            }
        }
    }

    /// BELLWING-PERCH: a rig built before the landed looks (no `perch`, `settle` or `idle`
    /// clip) loads under `hover` and is refused by name under the other two; other species'
    /// rigs are not asked for the clips.
    #[test]
    fn a_rig_without_the_landing_clips_serves_hover_alone() {
        use super::super::{BellwingPerch as P, FineConfig, FineRig};
        let dir = std::env::temp_dir().join(format!("cubarium-perch-rigs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        cubarium_gpu::frig::write(&dir, &cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.2, 12, 0.05)).unwrap();
        let entry = FineRig { dir: dir.clone(), per_world: 4, levels: 2, ..FineRig::default() };
        for perch in P::ALL {
            let config = FineConfig {
                enabled: true,
                bellwing_perch: perch,
                rigs: std::collections::BTreeMap::from([("bellwing".to_string(), entry.clone()), ("frondgrazer".to_string(), entry.clone())]),
                ..Default::default()
            };
            for (name, loaded) in super::load_rigs(&config, 0.125) {
                match (name.as_str(), perch, loaded) {
                    ("bellwing", P::Hover, Ok(l)) => assert_eq!(l.clips.perch, None),
                    ("bellwing", P::Folded, Err(e)) => assert!(format!("{e:#}").contains("\"perch\" clip"), "{e:#}"),
                    ("bellwing", P::Idle, Err(e)) => assert!(format!("{e:#}").contains("\"settle\" clip"), "{e:#}"),
                    ("frondgrazer", _, Ok(l)) => assert_eq!(l.clips.perch, None),
                    (name, perch, got) => panic!("{name} under {}: {:?}", perch.name(), got.map(|l| l.clips)),
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Each entry loads on its own: a missing folder, an unknown lineage, a clip the rig lacks
    /// or a bad chain fails that entry alone, naming it; the rest load.
    #[test]
    fn each_rig_entry_loads_or_fails_on_its_own() {
        use super::super::FineRig;
        let dir = std::env::temp_dir().join(format!("fine-rig-entries-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        cubarium_gpu::frig::write(&dir, &rig).unwrap();
        let good = FineRig { dir: dir.clone(), per_world: 4, levels: 2, offset: [-0.5, 0.0, 0.0], ..FineRig::default() };
        let rigs = std::collections::BTreeMap::from([
            ("littershredder".to_string(), good.clone()),
            ("frondgrazer".to_string(), FineRig { dir: dir.join("missing"), ..good.clone() }),
            ("lanternjaw".to_string(), FineRig { eat_clip: "no-such-clip".into(), ..good.clone() }),
            ("loftstrider".to_string(), FineRig { levels: 4, ..good.clone() }),
            ("not-a-lineage".to_string(), good.clone()),
        ]);
        let config = super::super::FineConfig { enabled: true, rigs, ..Default::default() };
        let loaded = super::load_rigs(&config, 0.125);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(loaded.len(), 5);
        for (name, l) in &loaded {
            match name.as_str() {
                "littershredder" => {
                    let l = l.as_ref().expect("the good entry loads");
                    assert_eq!(l.founder, cubarium_voxel_fauna::Founder::Blind);
                    assert_eq!(l.model.levels.len(), 2);
                    assert_eq!(l.offset, [-0.5, 0.0, 0.0]);
                }
                _ => {
                    let e = format!("{:#}", l.as_ref().err().unwrap_or_else(|| panic!("{name} loaded")));
                    assert!(e.contains(name.as_str()), "{name}: {e}");
                }
            }
        }
    }

    /// VEILHOUND-FINE: an entry's `old_dir` rig loads once as a second chain beside the young
    /// one (same levels, the old mesh's own voxels); an old rig of another skeleton, or a
    /// missing folder, leaves the young rig loaded and says why, naming `old_dir`; each new
    /// clip name the rig lacks is refused by its key; the entry's clips reach the driver's.
    #[test]
    fn an_old_rig_loads_beside_the_young_one_and_a_bad_one_leaves_the_young() {
        use super::super::FineRig;
        use cubarium_voxel::registry::FineAgeStage;
        let root = std::env::temp_dir().join(format!("fine-rig-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let young = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        // The old one: the same skeleton and clips, a fatter body.
        let old = cubarium_gpu::frig::Rig { meshes: cubarium_gpu::frig::bending_cylinder(0.09, 0.25, 0.06, 1.0, 12, 0.05).meshes, ..young.clone() };
        // Another skeleton: the second bone named otherwise.
        let mut other = young.clone();
        other.bones[1].name = "other".into();
        for (dir, rig) in [("young", &young), ("old", &old), ("other", &other)] {
            cubarium_gpu::frig::write(&root.join(dir), rig).unwrap();
        }
        let entry = FineRig {
            dir: root.join("young"),
            age_stages: vec![FineAgeStage { dir: root.join("old"), from: 0.7 }],
            per_world: 8,
            levels: 4,
            run_clip: "walk".into(),
            asleep_clip: "graze".into(),
            upright_clip: "graze".into(),
            run_min_bl_s: 1.5,
            rest_plays: true,
            rest_clip: "graze".into(),
            upright_intents: vec!["stalk".into()],
            ..FineRig::default()
        };
        let both = super::load_rig("chorister", &entry, 0.125);
        let other = super::load_rig("chorister", &FineRig { age_stages: vec![FineAgeStage { dir: root.join("other"), from: 0.7 }], ..entry.clone() }, 0.125);
        let missing = super::load_rig("chorister", &FineRig { age_stages: vec![FineAgeStage { dir: root.join("gone"), from: 0.7 }], ..entry.clone() }, 0.125);
        let refused: Vec<String> = ["run_clip", "asleep_clip", "upright_clip"]
            .iter()
            .map(|key| {
                let mut e = entry.clone();
                match *key {
                    "run_clip" => e.run_clip = "gallop".into(),
                    "asleep_clip" => e.asleep_clip = "doze".into(),
                    _ => e.upright_clip = "rear".into(),
                }
                super::load_rig("chorister", &e, 0.125).err().map(|e| format!("{e:#}")).unwrap_or_default()
            })
            .collect();
        std::fs::remove_dir_all(&root).unwrap();
        let both = both.expect("the entry loads");
        let (m, at) = both.stages.first().expect("the old chain");
        assert_eq!(*at, 0.7);
        assert_eq!(m.levels.len(), both.model.levels.len());
        assert!(m.levels[0].voxels > both.model.levels[0].voxels, "the old mesh's own voxels: {} vs {}", m.levels[0].voxels, both.model.levels[0].voxels);
        assert!(both.stage_errors.is_empty());
        assert_eq!(both.upright_intents, ["stalk"]);
        let c = &both.clips;
        assert_eq!((c.run.as_str(), c.asleep.as_str(), c.upright.as_str(), c.run_min_bl_s, c.rest_plays), ("walk", "graze", "graze", 1.5, true));
        for (what, l) in [("another skeleton", other), ("a missing folder", missing)] {
            let l = l.unwrap_or_else(|e| panic!("{what}: the young rig still loads: {e:#}"));
            assert!(l.stages.is_empty(), "{what}");
            let e = format!("{:#}", l.stage_errors.first().unwrap_or_else(|| panic!("{what}: no reason given")));
            assert!(e.contains("age_stages.0.dir"), "{what}: {e}");
        }
        for (key, e) in ["run_clip", "asleep_clip", "upright_clip"].iter().zip(&refused) {
            assert!(e.contains(key), "{key}: {e:?}");
        }
    }

    /// VH-AGES: an entry's age stages load in order, each its own chain beside the young one
    /// with its share; a stage whose folder is missing is left out, said by its key
    /// (`age_stages.<k>.dir`), and the others still load; stages out of order, or a share
    /// outside 0 to 1, refuse the entry by key. Under a tinted young rig every stage's palette
    /// takes one stride with the young one.
    #[test]
    fn age_stages_load_in_order_and_a_missing_one_is_left_out() {
        use super::super::FineRig;
        use cubarium_voxel::registry::FineAgeStage;
        let root = std::env::temp_dir().join(format!("fine-rig-stages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let young = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        let fatter = |r: f32| cubarium_gpu::frig::Rig { meshes: cubarium_gpu::frig::bending_cylinder(r, 0.25, 0.06, 1.0, 12, 0.05).meshes, ..young.clone() };
        for (dir, rig) in [("young", young.clone()), ("a", fatter(0.07)), ("c", fatter(0.09))] {
            cubarium_gpu::frig::write(&root.join(dir), &rig).unwrap();
        }
        let stage = |dir: &str, from: f64| FineAgeStage { dir: root.join(dir), from };
        let entry = FineRig { dir: root.join("young"), per_world: 8, levels: 4, age_stages: vec![stage("a", 0.4), stage("b", 0.5), stage("c", 0.6)], ..FineRig::default() };
        let loaded = super::load_rig("chorister", &entry, 0.125);
        let backwards = super::load_rig("chorister", &FineRig { age_stages: vec![stage("a", 0.6), stage("c", 0.4)], ..entry.clone() }, 0.125);
        let outside = super::load_rig("chorister", &FineRig { age_stages: vec![stage("a", 1.5)], ..entry.clone() }, 0.125);
        // A tinted young rig: the stages take its tints.json and one stride.
        let tint = r#"{"format":"TINT1","pigments":["magenta","amber"],"steps":1,"colours":{}}"#;
        std::fs::write(root.join("young").join(cubarium_gpu::fine_tint::FILE), tint).unwrap();
        let tinted = super::load_rig("chorister", &entry, 0.125);
        std::fs::remove_dir_all(&root).unwrap();
        let l = loaded.unwrap_or_else(|e| panic!("the entry loads: {e:#}"));
        assert_eq!(l.stages.iter().map(|s| s.1).collect::<Vec<_>>(), [0.4, 0.6], "the present stages, in order");
        let voxels = |m: &super::Model| m.levels[0].voxels;
        assert!(voxels(&l.model) < voxels(&l.stages[0].0) && voxels(&l.stages[0].0) < voxels(&l.stages[1].0), "each stage its own mesh");
        assert_eq!(l.stage_errors.len(), 1);
        let e = format!("{:#}", l.stage_errors[0]);
        assert!(e.contains("age_stages.1.dir"), "{e}");
        for (what, r) in [("out of order", backwards), ("a share over 1", outside)] {
            let e = r.err().map(|e| format!("{e:#}")).unwrap_or_else(|| panic!("{what}: the entry loaded"));
            assert!(e.contains("age_stages"), "{what}: {e}");
        }
        let t = tinted.unwrap_or_else(|e| panic!("the tinted entry loads: {e:#}"));
        let stride = t.tints.expect("the young rig's tints").stride as usize;
        assert_eq!(t.stages.len(), 2);
        for (m, _) in &t.stages {
            assert_eq!(m.palette.len() % stride, 0, "{}: its palette rows have the young one's stride {stride}", m.name);
            assert_eq!(m.palette.len(), t.model.palette.len(), "{}: as many rows as the young chain", m.name);
        }
    }

    /// The entries before VEILHOUND-FINE name none of its clips, no old rig and no alert
    /// intents, so they play as before; the Veilhound's entry is on in the defaults.
    #[test]
    fn the_older_entries_name_none_of_the_new_clips_and_the_veilhound_is_on() {
        use super::super::{FineConfig, FineRig};
        for (name, e) in [("frondgrazer", FineRig::frondgrazer()), ("littershredder", FineRig::littershredder()), ("bellwing", FineRig::bellwing())] {
            assert!(e.run_clip.is_empty() && e.asleep_clip.is_empty() && e.upright_clip.is_empty(), "{name}");
            assert!(e.age_stages.is_empty() && e.upright_intents.is_empty() && !e.rest_plays, "{name}");
        }
        let rigs = FineConfig::default().rig_entries();
        assert_eq!(rigs.get("chorister"), Some(&FineRig::veilhound()));
        assert!(super::founder_named("chorister") == Some(cubarium_voxel_fauna::Founder::Chorister));
    }

    /// VEILHOUND-FINE on the Veilhound's own rigs (made by `art/gen/tools/veilhound_rig.py`,
    /// installed at `<root>/assets/fine-rigs/veilhound/{young,old}`, `<root>`
    /// the checkout or `CUBARIUM_RIG_ROOT`): both load with every clip the entry names, the
    /// same skeleton, the levels down to the world voxel, at most `MAX_BONES` bones; and the
    /// counts for the record (per level voxels, faces and device bytes; the skin's bytes; bone
    /// rows a frame a hound), beside the littershredder's.
    #[test]
    fn the_veilhounds_rigs_load_and_their_counts() {
        use super::super::FineRig;
        let entry = real_rig(FineRig::veilhound());
        // VH-AGES: the old (full-mane) stage, the last; the in-between manes are checked with
        // every shipped folder (`assets_home_tests`).
        let last = FineRig::veilhound().age_stages.last().cloned().expect("the Veilhound has age stages");
        let old_dir = real_rig(FineRig { dir: last.dir.clone(), ..FineRig::default() }).dir;
        let entry = FineRig { age_stages: vec![cubarium_voxel::registry::FineAgeStage { dir: old_dir, ..last }], ..entry };
        let l = super::load_rig("chorister", &entry, 0.125).expect("the rig loads");
        assert!(l.stage_errors.is_empty(), "{:?}", l.stage_errors);
        let (old, _) = l.stages.first().expect("the old chain");
        assert!(l.rig.bones.len() <= usize::from(cubarium_gpu::fine::MAX_BONES));
        assert_eq!(l.model.levels.last().unwrap().size, 1.0, "the last level is the world voxel");
        let count = |who: &str, m: &cubarium_gpu::fine::Model, bones: usize| {
            for (k, lv) in m.levels.iter().enumerate() {
                eprintln!("{who} level {k}: voxel {:.5} m, dims {:?}, {} voxels, {} faces, {} device bytes ({} of them skin)", lv.size * 0.125, lv.dims, lv.voxels, lv.faces.len(), lv.bytes(), lv.skin.len() * 16);
            }
            let skin: usize = m.levels.iter().map(|lv| lv.skin.len() * 16).sum();
            eprintln!("{who}: {} device bytes in all, {skin} of them skin; {bones} bone rows a frame a body ({} bytes)", m.bytes(), bones * 48);
        };
        count("Veilhound young", &l.model, l.rig.bones.len());
        count("Veilhound old", old, l.rig.bones.len());
        for (k, (lo, hi, size)) in level_boxes(&l.model).iter().enumerate() {
            eprintln!("Veilhound young level {k} (voxel {size}): x {:.3} .. {:.3}, y {:.3} .. {:.3}, z {:.3} .. {:.3} world voxels", lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
        }
        for (k, (lo, hi, size)) in level_boxes(old).iter().enumerate() {
            eprintln!("Veilhound old level {k} (voxel {size}): x {:.3} .. {:.3}, y {:.3} .. {:.3}, z {:.3} .. {:.3} world voxels", lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]);
        }
        let shredder = super::load_rig("littershredder", &real_rig(FineRig::littershredder()), 0.125).expect("the littershredder's rig loads");
        count("littershredder", &shredder.model, shredder.rig.bones.len());
        // FINE-SIZE: the frondgrazer's too, and each rig's meshes as read (host bytes: 24 a
        // vertex, 12 a triangle).
        let grazer = super::load_rig("frondgrazer", &real_rig(FineRig::frondgrazer()), 0.125).expect("the frondgrazer's rig loads");
        count("frondgrazer", &grazer.model, grazer.rig.bones.len());
        for (who, rig) in [("Veilhound young", &l.rig), ("littershredder", &shredder.rig), ("frondgrazer", &grazer.rig)] {
            for m in &rig.meshes {
                eprintln!("{who} mesh {:?}: {} vertices, {} triangles, {} host bytes", m.name, m.positions.len(), m.triangles.len(), m.positions.len() * 24 + m.triangles.len() * 12);
            }
        }
        for name in ["rest", "walk", "run", "graze", "asleep", "upright"] {
            let c = l.rig.clip(name).unwrap_or_else(|| panic!("the rig's {name} clip"));
            eprintln!("clip {name}: {:.2} s, looped {}, speed {:?} m/s", c.seconds(), c.looped, c.speed_mps);
        }
        eprintln!("rig length {:.3} m", l.rig.length_m);
    }

    /// The lowest point of `rig`'s mesh posed by `rows` (model frame, world voxels): the
    /// rows' blend of each vertex, as the skinned voxels are moved.
    fn mesh_low(rig: &cubarium_gpu::frig::Rig, rows: &[cubarium_gpu::frig::Rows], unit: f32) -> f32 {
        let mesh = &rig.meshes[0];
        let mut low = f32::MAX;
        for v in 0..mesh.positions.len() {
            let w = mesh.weights[v];
            let p = mesh.positions[v].map(|x| x / unit);
            let y: f32 = (0..4).map(|k| f32::from(w[k]) / 255.0 * { let r = &rows[usize::from(mesh.joints[v][k])][1]; r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3] }).sum();
            low = low.min(y);
        }
        low
    }

    /// The lowest drawn corner of each level of `m` posed by `rows` (model frame).
    fn drawn_lows(m: &cubarium_gpu::fine::Model, rows: &[cubarium_gpu::frig::Rows]) -> Vec<f32> {
        m.levels
            .iter()
            .map(|level| (0..level.faces.len()).flat_map(|i| cubarium_gpu::fine_skin::face_corners(level, i, rows).0).map(|c| c[1]).fold(f32::MAX, f32::min))
            .collect()
    }

    /// VEILHOUND-FEET on the Veilhound's own rig (not in git, as above): where its feet stand
    /// against the ground its anchor is on (the support face's top, the model frame's y = 0,
    /// `crate::voxel::figure::feet`), per clip a planted body plays: over every frame, the
    /// lowest point of the posed mesh and the lowest drawn corner of each level, millimetres,
    /// printed; at the finest level a planted clip's lowest point is within a fine voxel of the
    /// ground in every frame.
    #[test]
    #[ignore = "slow (about 19 s): every frame of every planted clip; run with --run-ignored all"]
    fn the_veilhounds_feet_against_the_ground() {
        use super::super::FineRig;
        let entry = real_rig(FineRig::veilhound());
        let unit = 0.125f32;
        let l = super::load_rig("chorister", &entry, f64::from(unit)).expect("the rig loads");
        let nb = l.rig.bones.len();
        let mm = |v: f32| v * unit * 1000.0;
        for name in ["rest", "walk", "graze", "upright", "run", "asleep"] {
            let c = l.rig.clip(name).unwrap();
            let (mut mesh, mut drawn) = ((f32::MAX, f32::MIN), vec![(f32::MAX, f32::MIN); l.model.levels.len()]);
            for f in 0..c.frames {
                let mut rows = c.rows_at(f as f64 / f64::from(c.fps), nb, unit);
                super::shift_rows(&mut rows, l.offset);
                let m = mesh_low(&l.rig, &rows, unit) + l.offset[1];
                mesh = (mesh.0.min(m), mesh.1.max(m));
                for (k, d) in drawn_lows(&l.model, &rows).into_iter().enumerate() {
                    drawn[k] = (drawn[k].0.min(d), drawn[k].1.max(d));
                }
            }
            eprintln!("{name} ({} frames): mesh's lowest point {:.1} .. {:.1} mm", c.frames, mm(mesh.0), mm(mesh.1));
            for (k, (lo, hi)) in drawn.iter().enumerate() {
                eprintln!("  level {k} (voxel {:.1} mm): lowest drawn corner {:.1} .. {:.1} mm", mm(l.model.levels[k].size), mm(*lo), mm(*hi));
            }
            // A body planted on its feet (all but the run's flight and the curled sleep) meets
            // the ground at the finest level in every frame: within a fine voxel, neither
            // floating nor sunk.
            if name != "run" && name != "asleep" {
                let fine = 1.0 / entry.per_world as f32;
                assert!(drawn[0].0 >= -fine && drawn[0].1 <= fine, "{name}: the finest level's lowest point {:.1} .. {:.1} mm, more than a fine voxel off the ground", mm(drawn[0].0), mm(drawn[0].1));
            }
        }
        let rest = drawn_lows(&l.model, &[]);
        eprintln!("rig rest pose (unskinned): mesh lowest {:.1} mm; drawn {:?} mm", mm(mesh_low(&l.rig, &vec![[[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]; nb], unit)), rest.iter().map(|&v| mm(v)).collect::<Vec<_>>());
    }
}

/// PERCH-FOLDED-TESTS: the independent pass's tests of the folded landing as the default.
#[cfg(test)]
#[path = "fine_perch_indep_tests.rs"]
mod perch_indep_tests;

/// FINE-SIZE: the independent pass's tests of the shipped rigs' sizes and the welded meshes.
#[cfg(test)]
#[path = "fine_size_indep_tests.rs"]
mod size_indep_tests;

/// FINE-PLANTS-7: the fine plant model files.
#[cfg(test)]
mod pack_tests {
    use super::{FinePack, parse_fvx};

    /// An FVX1 file of `cells` (x, y, z, material, tag, bone), and its column form.
    fn fvx(cells: &[(i16, i16, i16, u8, u8, u8)]) -> (Vec<u8>, Vec<u8>) {
        let mut head = b"FVX1".to_vec();
        head.push(0);
        head.extend(0.5f32.to_le_bytes());
        head.extend(16u16.to_le_bytes());
        head.push(2);
        for name in ["plum", "violet"] {
            head.push(name.len() as u8);
            head.extend(name.as_bytes());
        }
        head.push(0);
        head.extend((cells.len() as u32).to_le_bytes());
        let mut rows = head.clone();
        for &(x, y, z, m, t, b) in cells {
            for v in [x, y, z] {
                rows.extend(v.to_le_bytes());
            }
            rows.extend([m, t, b]);
        }
        let mut cols = head;
        for axis in 0..3 {
            let mut prev = 0i16;
            for c in cells {
                let v = [c.0, c.1, c.2][axis];
                cols.extend(v.wrapping_sub(prev).to_le_bytes());
                prev = v;
            }
        }
        for k in 0..3 {
            cols.extend(cells.iter().map(|c| [c.3, c.4, c.5][k]));
        }
        (rows, cols)
    }

    #[test]
    fn a_packed_model_reads_as_its_fvx() {
        let a = [(3, 0, 1, 0, 1, 0), (-4, 7, i16::MIN, 1, 2, 0), (i16::MAX, -1, 2, 1, 0, 0)];
        let b = [(0, 0, 0, 1, 0, 0)];
        let models = [("s00-v0-k0", fvx(&a)), ("s01-v2-k3", fvx(&b))];
        let frames: Vec<Vec<u8>> = models.iter().map(|(_, (_, cols))| zstd::bulk::compress(cols, 3).unwrap()).collect();
        let mut file = b"FVP1".to_vec();
        file.extend((models.len() as u32).to_le_bytes());
        let mut at = 8 + models.iter().map(|(n, _)| 1 + n.len() + 12).sum::<usize>();
        for ((name, (_, cols)), frame) in models.iter().zip(&frames) {
            file.push(name.len() as u8);
            file.extend(name.as_bytes());
            for v in [at, frame.len(), cols.len()] {
                file.extend((v as u32).to_le_bytes());
            }
            at += frame.len();
        }
        frames.iter().for_each(|f| file.extend(f));
        let dir = std::env::temp_dir().join(format!("fvp-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plant.fvp");
        std::fs::write(&path, &file).unwrap();
        let pack = FinePack::open(&path).unwrap();
        let mut names: Vec<&str> = pack.names().collect();
        names.sort();
        assert_eq!(names, ["s00-v0-k0", "s01-v2-k3"]);
        for (name, (rows, _)) in &models {
            let (want, got) = (parse_fvx(rows, false).unwrap(), pack.read(name).unwrap());
            let cells = |f: &super::Fvx| f.cells.iter().map(|c| (c.p, c.material, c.tag, c.bone)).collect::<Vec<_>>();
            assert_eq!(cells(&got), cells(&want), "{name}");
            assert_eq!((got.voxel_m, got.per_world, got.materials()), (want.voxel_m, want.per_world, want.materials()));
        }
        assert_eq!(cells_at(&pack, "s00-v0-k0")[1], [-4, 7, i32::from(i16::MIN)]);
        assert!(pack.read("s09-v0-k0").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn cells_at(pack: &FinePack, name: &str) -> Vec<[i32; 3]> {
        pack.read(name).unwrap().cells.iter().map(|c| c.p).collect()
    }

    /// The tracked game files the default config points at hold every default plant.
    #[test]
    fn the_default_plants_are_game_files() {
        let config = super::super::FineConfig::default();
        assert!(config.plants_dir.starts_with("assets"), "{}", config.plants_dir.display());
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(&config.plants_dir);
        for name in &config.plants {
            let pack = FinePack::open(&dir.join(format!("{name}.fvp"))).unwrap();
            let f = pack.read("s00-v0-k0").unwrap();
            assert!(!f.cells.is_empty() && f.per_world() > 0, "{name}");
        }
    }
}
