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
use super::fruit::{FruitDraw, dress};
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
    let mut r = Reader { b: &b, at: 0 };
    ensure!(r.take(4)? == b"FVX1", "{}: not an FVX1 file", path.display());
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
    let mut cells = Vec::with_capacity(n);
    for _ in 0..n {
        let p = [i32::from(r.i16()?), i32::from(r.i16()?), i32::from(r.i16()?)];
        cells.push(FvxCell { p, material: r.u8()?, tag: r.u8()?, bone: r.u8()? });
    }
    ensure!(r.at == b.len(), "{}: trailing bytes", path.display());
    Ok(Fvx { voxel_m, per_world, materials, bones, cells })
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
fn remap(materials: &[String]) -> Result<Vec<u8>> {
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
    let dressed = dress(&cells, draw, f64::from(f.voxel_m));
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


/// Load only when enabled: switching the trial off never reads or allocates fine models.
pub fn load(config: &super::FineConfig, emission: bool, world_voxel_m: f64) -> Result<Option<Vec<Model>>> {
    if !config.enabled { return Ok(None); }
    for (name, px) in [("normal_px", config.normal_px), ("fine_px", config.fine_px)] {
        ensure!(px.is_finite() && px > 0.0, "render.fine.{name} must be finite and positive");
    }
    let dir = &config.models_dir;
    let animal = read_fvx(&dir.join("frondgrazer.fvx"))?;
    ensure!(animal.bones.len() <= usize::from(cubarium_gpu::fine::MAX_BONES), "too many fine bones");
    let plant = read_fvx(&dir.join("bloomcrown.fvx"))?;
    ensure!(world_voxel_m.is_finite() && world_voxel_m > 0.0, "fine models need a positive world voxel size");
    let mut models = vec![frondgrazer(&animal)?, bloomcrown(&plant, emission)?];
    for (m, file) in models.iter_mut().zip([&animal, &plant]) {
        let scale = file.voxel_m * f32::from(file.per_world) / world_voxel_m as f32;
        m.finest *= scale;
        m.centre = m.centre.map(|x| x * scale);
        m.radius *= scale;
        m.top *= scale;
        for level in &mut m.levels {
            level.size *= scale;
            level.origin = level.origin.map(|x| x * scale);
        }
    }
    Ok(Some(models))
}

/// FINE-SKIN-APP: the frondgrazer's rig (`render.fine.rig_dir`, a FRIG1 folder) and its
/// skinned chain (`cubarium_gpu::fine_skin`: the mesh's own colours, `rig_per_world` voxels a
/// world voxel at the finest), or `None` when no rig is set. Both styles draw from these
/// (FINE-RIG Arm LIVE: the chain's levels and level pick, the rig's mesh posed by the same
/// rows), whichever [`style`] picks.
pub fn load_rig(config: &super::FineConfig, world_voxel_m: f64) -> Result<Option<(cubarium_gpu::frig::Rig, Model)>> {
    if !config.enabled || config.rig_dir.as_os_str().is_empty() {
        return Ok(None);
    }
    let per = config.rig_per_world;
    ensure!(per.is_power_of_two() && per <= 128, "render.fine.rig_per_world {per} must be a power of two up to 128");
    let rig = cubarium_gpu::frig::read(&config.rig_dir).with_context(|| format!("render.fine.rig_dir {}", config.rig_dir.display()))?;
    let levels = (per.ilog2() + 1) as usize;
    let model = cubarium_gpu::fine_skin::model("frondgrazer (skinned)", &rig, world_voxel_m as f32, per, levels)?;
    Ok(Some((rig, model)))
}

/// How the rigged fine animals draw (`render.fine.animal_draw`): SKIN's bending voxels or
/// LIVE's posed mesh voxelised each frame (`cubarium_gpu::fine_live`).
pub fn style(config: &super::FineConfig) -> cubarium_gpu::fine::FineStyle {
    match config.animal_draw {
        super::FineAnimalDraw::Skin => cubarium_gpu::fine::FineStyle::Skin,
        super::FineAnimalDraw::Live => cubarium_gpu::fine::FineStyle::Live,
    }
}

/// The fine pass's instances: each fine animal following its figure (model 0, posed by its
/// own rows when it has some), each fine plant at its slot (model 1, with its quarter turn);
/// nothing while the trial is off.
pub fn instances(
    config: &super::FineConfig,
    animals: &[(u64, Option<(u32, u32)>)],
    plants: &[(crate::sink::gpu::voxel::PlantSlot, u8)],
    exponent: f32,
) -> Vec<cubarium_gpu::wgpu_backend::render_core::FineInstance> {
    use cubarium_gpu::wgpu_backend::render_core::{FineInstance, FinePlace};
    if !config.enabled {
        return Vec::new();
    }
    let animals = animals.iter().map(|&(id, pose)| FineInstance { key: id, model: 0, place: FinePlace::Figure { id, pose } });
    let plants = plants.iter().map(|&(s, quarter)| FineInstance {
        key: (1 << 63) | s.stand,
        model: 1,
        place: FinePlace::Plant { root: s.root.map(|v| v as f32), quarter, plant: Some(s.plant), exponent, top: s.top as f32 },
    });
    animals.chain(plants).collect()
}

#[cfg(test)]
mod tests {
    use cubarium_gpu::wgpu_backend::render_core::FinePlace;

    #[test]
    fn disabled_fine_needs_no_models() {
        let config = super::super::FineConfig { enabled: false, normal_px: f32::NAN, ..Default::default() };
        assert!(super::load(&config, true, 0.125).unwrap().is_none());
        assert!(super::load_rig(&config, 0.125).unwrap().is_none());
    }

    #[test]
    fn animal_draw_live_selects_the_live_style_and_loads_the_rig_it_draws() {
        use cubarium_gpu::fine::FineStyle;
        let dir = std::env::temp_dir().join(format!("fine-live-style-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rig = cubarium_gpu::frig::bending_cylinder(0.06, 0.25, 0.06, 1.0, 12, 0.05);
        cubarium_gpu::frig::write(&dir, &rig).unwrap();
        let mut config = super::super::FineConfig { enabled: true, rig_dir: dir.clone(), rig_per_world: 4, ..Default::default() };
        assert_eq!(super::style(&config), FineStyle::Skin);
        config.animal_draw = super::super::FineAnimalDraw::Live;
        assert_eq!(super::style(&config), FineStyle::Live);
        let (loaded, model) = super::load_rig(&config, 0.125).unwrap().expect("a rig to draw LIVE from");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(loaded, rig);
        assert!(!model.levels.is_empty());
    }

    #[test]
    fn the_fine_pass_off_draws_nothing_and_on_follows_each_figure_with_its_pose() {
        let slot = crate::sink::gpu::voxel::PlantSlot { stand: 9, species: cubarium_voxel_flora::Species::Bloomcrown, plant: 3, root: [4, 5, 6], top: 7 };
        let animals = [(11, Some((0, 31))), (12, None)];
        let mut config = super::super::FineConfig { enabled: false, ..Default::default() };
        assert!(super::instances(&config, &animals, &[(slot, 1)], 1.5).is_empty());
        config.enabled = true;
        let list = super::instances(&config, &animals, &[(slot, 1)], 1.5);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].place, FinePlace::Figure { id: 11, pose: Some((0, 31)) });
        assert_eq!(list[1].place, FinePlace::Figure { id: 12, pose: None });
        assert!(matches!(list[2].place, FinePlace::Plant { quarter: 1, plant: Some(3), .. }));
        assert!(list.iter().map(|i| i.key).collect::<std::collections::HashSet<_>>().len() == 3, "keys are unique");
    }
}
