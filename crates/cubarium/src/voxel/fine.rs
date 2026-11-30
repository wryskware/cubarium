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
    let rig = cubarium_gpu::frig::read(&entry.dir).with_context(|| format!("render.fine.rigs.{name}.dir {}", entry.dir.display()))?;
    ensure!(rig.bones.len() <= usize::from(cubarium_gpu::fine::MAX_BONES), "render.fine.rigs.{name}: {} bones", rig.bones.len());
    for (key, clip) in [("walk_clip", &entry.walk_clip), ("eat_clip", &entry.eat_clip), ("rest_clip", &entry.rest_clip)] {
        ensure!(clip.is_empty() || rig.clip(clip).is_some(), "render.fine.rigs.{name}.{key} {clip:?}: the rig has no such clip");
    }
    let mut model = cubarium_gpu::fine_skin::model(&format!("{name} (skinned)"), &rig, world_voxel_m as f32, per, entry.levels as usize)?;
    shift(&mut model, entry.offset);
    let clips = cubarium_gpu::fine_pose::PoseClips {
        walk: entry.walk_clip.clone(),
        eat: entry.eat_clip.clone(),
        rest: (!entry.rest_clip.is_empty()).then(|| (entry.rest_clip.clone(), entry.rest_at_s)),
        walk_rate: entry.walk_rate,
        walk_rate_min: entry.walk_rate_min,
        walk_rate_max: entry.walk_rate_max,
    };
    Ok(LoadedRig { founder, rig, model, offset: entry.offset, clips })
}

/// Every rig in force ([`super::FineConfig::rig_entries`]), each loaded or why not, by
/// lineage name; nothing while the fine pass is off.
pub fn load_rigs(config: &super::FineConfig, world_voxel_m: f64) -> Vec<(String, Result<LoadedRig>)> {
    if !config.enabled {
        return Vec::new();
    }
    config.rig_entries().into_iter().map(|(name, entry)| {
        let loaded = load_rig(&name, &entry, world_voxel_m);
        (name, loaded)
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
/// posed by its own rows when it has some), each fine plant at its slot (model `plant_model`,
/// with its quarter turn; none without one); nothing while the trial is off.
pub fn instances(
    config: &super::FineConfig,
    animals: &[(u64, usize, Option<(u32, u32)>)],
    plants: &[(crate::sink::gpu::voxel::PlantSlot, u8)],
    plant_model: Option<usize>,
    exponent: f32,
) -> Vec<cubarium_gpu::wgpu_backend::render_core::FineInstance> {
    use cubarium_gpu::wgpu_backend::render_core::{FineInstance, FinePlace};
    if !config.enabled {
        return Vec::new();
    }
    let animals = animals.iter().map(|&(id, model, pose)| FineInstance { key: id, model, place: FinePlace::Figure { id, pose } });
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

    #[test]
    fn disabled_fine_needs_no_models() {
        let config = super::super::FineConfig { enabled: false, normal_px: f32::NAN, ..Default::default() };
        assert!(super::load(&config, true, 0.125).unwrap().is_none());
        assert!(super::load_rigs(&config, 0.125).is_empty());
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
        let slot = crate::sink::gpu::voxel::PlantSlot { stand: 9, species: cubarium_voxel_flora::Species::Bloomcrown, plant: 3, root: [4, 5, 6], top: 7 };
        let animals = [(11, 0, Some((0, 31))), (12, 2, None)];
        let mut config = super::super::FineConfig { enabled: false, ..Default::default() };
        assert!(super::instances(&config, &animals, &[(slot, 1)], Some(1), 1.5).is_empty());
        config.enabled = true;
        let list = super::instances(&config, &animals, &[(slot, 1)], Some(1), 1.5);
        assert_eq!(list.len(), 3);
        assert_eq!((list[0].model, list[0].place), (0, FinePlace::Figure { id: 11, pose: Some((0, 31)) }));
        assert_eq!((list[1].model, list[1].place), (2, FinePlace::Figure { id: 12, pose: None }));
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
}
