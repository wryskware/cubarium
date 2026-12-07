//! **FINE-PLANTS** (Wrysk, 2026-12-07: "can we work on getting more plants onto fine+LoD
//! models?"; "voxels that animate growing in and out of existance, following the rule that
//! everything has to be smoothed, no hard steps"): every plant of `render.fine.plants` drawn on
//! the fine pass with the model its coarse instance draws, at every size step, variant, foliage
//! state and fruit stage, and every change of it played voxel by voxel.
//!
//! - **Models.** `scripts/blender/bake_fine_models.py --plants` bakes the coarse 125 mm
//!   models at 125 mm / 16 (`<species>/s<step>-v<variant>-k<state>.fvx`). A model here is one
//!   of them, the fruit dressed on it at the fine grid ([`super::fruit::dress`]), as a level
//!   chain whose faces name **colour pairs** (`rcore_fine.wgsl`'s grown plants): each pair two
//!   palette rows a look, and one block of rows per look (wilt, cured, ripe crop, glowcap lip,
//!   accent shown: [`Looks`]), the colours `stand::model_colours` paints the coarse cells.
//! - **Changes.** When what a stand draws changes, it plays a **change model** for the
//!   window: the union of the two models, each voxel staying, arriving or leaving, its pair the
//!   colour it leaves and the one it reaches, every face between voxels that do not both stay
//!   kept. The pass grows each arriving voxel in from its own middle and shrinks each leaving
//!   one at its moment in the coarse plant pass's order (`[plants] grow_s`, `order`, `jitter`
//!   over `foliage_fade_s`); a look's change mixes its colours over `[light] colour_fade_s`. A
//!   species without foliage states thins by its layers' fills, a world voxel's fine voxels kept
//!   or dropped together (`model::keeps` of the world voxel, as the coarse cells), arriving and
//!   leaving the same way. A stand born after the first list grows in from nothing; a stand
//!   gone shrinks out. A change waits for the one under way to land, and for its model.
//! - **Building.** Models are built off the frame ([`FinePlants`]'s threads) and kept by key;
//!   until a stand's model is built it keeps its coarse model. Each model in use takes one of
//!   the pass's plant slots (`render.fine.plant_slots`), uploaded with `put_fine_model`.
//!
//! The coarse cells stay in the volume (shadows, the sim); only their drawing is left out.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use anyhow::{Context, Result, ensure};
use rustc_hash::{FxHashMap, FxHashSet};

use cubarium_gpu::fine::{Colour, Grid, Level, Model, word_face};
use cubarium_gpu::wgpu_backend::render_core::{FineInstance, FinePlace, PlantMorph};
use cubarium_voxel_flora::Species;

use super::FineConfig;
use super::colours::{self, Lip};
use super::fruit::{FruitDraw, dress};
use super::model::{self, ModelCell, Tag};
use super::stand::{self, ModelKey};
use crate::present::srgb_linear;

/// The neighbour across each face, in `figure.wgsl`'s face order (`fine::Grid::faces`).
const FACE_NEIGHBOURS: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];

/// The species `render.fine.plants` names (names no species has are left out).
pub fn species_of(config: &FineConfig) -> Vec<Species> {
    config.plants.iter().filter_map(|n| Species::ALL.iter().copied().find(|s| s.name() == n)).collect()
}

/// **A baked model and the fruit dressed on it**: what a plant's geometry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shape {
    pub species: Species,
    pub step: u16,
    pub variant: u8,
    pub state: u8,
    /// The fruit dressed on (its `ripe` is a look, always `false` here).
    pub fruit: Option<FruitDraw>,
}

/// **What a stand's fine model draws**, read off its coarse instance's record
/// (`encode::Encoder::fine_plants`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FineDraw {
    pub shape: Shape,
    /// The record's look byte (`encode::pack_look`: wilt, lip, cured, crop ripe).
    pub look: u8,
    /// Whether its warm accents show (nectar held, a propagule ripe).
    pub accent: bool,
    /// Each foliage layer's fill, 24 bits (`encode::fill_q24`; full for a species drawn by
    /// foliage state).
    pub fill: [u32; 4],
    /// The species' cured colour (sRGB; 0: none).
    pub straw: u32,
    /// Whether the species thins by its fills (it has no foliage states).
    pub thins: bool,
}

/// **What a plant model is built from**: its shape, and what its palette and faces depend on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Req {
    pub shape: Shape,
    pub straw: u32,
    pub thins: bool,
}

impl Req {
    pub fn of(d: &FineDraw) -> Req {
        Req { shape: d.shape, straw: d.straw, thins: d.thins }
    }
}

/// A plant model by what it is: one shape, or a change between two (`None`: nothing, a stand
/// born or gone).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    One(Req),
    Change(Option<Req>, Option<Req>),
}

/// **The looks a species' palette holds** (one block of rows each): every wilt level, and
/// cured, a ripe crop and the glowcap's lip where the species has them, each with its accents
/// shown or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Looks {
    cured: bool,
    crop: bool,
    lip: bool,
}

impl Looks {
    pub fn of(species: Species, straw: u32) -> Looks {
        Looks { cured: straw != 0, crop: super::fruit::draws(species), lip: species == Species::Glowcap }
    }

    fn dims(&self) -> [usize; 5] {
        [usize::from(model::WILT_LEVELS), 1 + usize::from(self.cured), 1 + usize::from(self.crop), if self.lip { 3 } else { 1 }, 2]
    }

    /// Looks (blocks of rows) in all.
    pub fn count(&self) -> usize {
        self.dims().iter().product()
    }

    /// The block of look byte `look` (`encode::pack_look`) with its accents shown or not.
    pub fn block(&self, look: u8, accent: bool) -> usize {
        let d = self.dims();
        let parts = [usize::from(look & 15), usize::from((look >> 6) & 1), usize::from((look >> 7) & 1), usize::from((look >> 4) & 3), usize::from(accent)];
        parts.iter().zip(d).fold(0, |b, (&p, n)| b * n + p.min(n - 1))
    }

    /// Block `block`'s wilt level, cured, crop ripe, lip and accent.
    fn parts(&self, mut block: usize) -> [usize; 5] {
        let d = self.dims();
        let mut out = [0; 5];
        for k in (0..5).rev() {
            out[k] = block % d[k];
            block /= d[k];
        }
        out
    }
}

/// A fine voxel's colour key: its tag (a fallen voxel as its layer's foliage), material and
/// band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Ck {
    tag: Tag,
    material: u8,
    band: u8,
}

/// The colour a voxel of key `ck` takes in look `block`: `stand::Stands::stamp_model`'s key for
/// it, `stand::model_colours`'s colours (the trunk its wood, the rest its crown colour), and its
/// whole-voxel glow when emission is on.
fn colour_of(species: Species, ck: Ck, looks: &Looks, block: usize, straw: u32, emission: bool) -> Colour {
    let [wilt, cured, crop, lip, accent] = looks.parts(block);
    let cured = cured == 1 && straw != 0;
    let crop_ripe = crop == 1;
    let (tint, ripe, heart, crown) = match ck.tag {
        Tag::Trunk => (0, true, false, false),
        Tag::Fruit => (0, crop_ripe, false, true),
        Tag::Foliage(_) | Tag::Drape(_) | Tag::Fallen(_) if cured => (0, true, false, true),
        Tag::Foliage(_) | Tag::Drape(_) | Tag::Fallen(_) => (wilt as u8, true, false, true),
        Tag::Accent => (0, ck.material != model::WARM || accent == 1, true, false),
    };
    let lip = match lip {
        1 => Lip::Fruiting,
        2 => Lip::Ripe,
        _ => Lip::None,
    };
    let key = ModelKey {
        species,
        tag: ck.tag,
        material: ck.material,
        band: ck.band,
        wilt: tint,
        heart,
        ripe,
        lip: if matches!(ck.tag, Tag::Foliage(_)) && ck.material == model::named_index("p2") { lip } else { Lip::None },
        cured: cured && crown && ck.tag != Tag::Fruit,
    };
    let (style, glow) = stand::model_colours(key, cured.then_some(straw), emission);
    Colour {
        base: if ck.tag == Tag::Trunk { style.wood } else { style.crown },
        emit: glow.filter(|g| g.whole).map(|g| srgb_linear(g.rgb)),
    }
}

/// One shape's fine voxels: (finest index, colour key, thinning layer: 0 never, else the
/// foliage index + 1), and its grid.
struct Cells {
    cells: Vec<([i32; 3], Ck, u8)>,
    per_world: u16,
    voxel_m: f32,
}

/// **Where plant models are read from and how they are made.**
pub struct Source {
    dir: PathBuf,
    world_voxel_m: f64,
    emission: bool,
    /// Each step and variant's full-state top (its bands' height), once read.
    tops: Mutex<FxHashMap<(Species, u16, u8), i32>>,
}

impl Source {
    pub fn new(dir: &Path, world_voxel_m: f64, emission: bool) -> Source {
        Source { dir: dir.to_path_buf(), world_voxel_m, emission, tops: Mutex::new(FxHashMap::default()) }
    }

    fn path(&self, species: Species, step: u16, variant: u8, state: u8) -> PathBuf {
        self.dir.join(species.name()).join(format!("s{step:02}-v{variant}-k{state}.fvx"))
    }

    /// Whether the species' models are here and of this world's voxel size (a model's steps
    /// are the plant library's of its size: another size's would be other plants); the first
    /// file read for it.
    pub fn has(&self, species: Species) -> Result<()> {
        let path = self.path(species, 0, 0, 0);
        let f = super::fine::read_fvx(&path)?;
        let world = f64::from(f.voxel_m) * f64::from(f.per_world());
        ensure!(
            (world - self.world_voxel_m).abs() < 1e-6 * self.world_voxel_m.max(1e-9),
            "{} is baked for {:.0} mm voxels, the world's are {:.0} mm",
            path.display(),
            world * 1e3,
            self.world_voxel_m * 1e3
        );
        Ok(())
    }

    fn read(&self, species: Species, step: u16, variant: u8, state: u8) -> Result<(Vec<ModelCell>, u16, f32)> {
        let f = super::fine::read_fvx(&self.path(species, step, variant, state))?;
        let mats = super::fine::remap(f.materials())?;
        let cells = f
            .cells
            .iter()
            .map(|c| {
                Ok(ModelCell {
                    offset: c.p(),
                    material: *mats.get(usize::from(c.material())).context("a material past the file's")?,
                    tag: Tag::from_byte(c.tag()).with_context(|| format!("tag {:#x}", c.tag()))?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((cells, f.per_world(), f.voxel_m))
    }

    fn top(&self, species: Species, step: u16, variant: u8) -> Result<i32> {
        if let Some(&t) = self.tops.lock().expect("tops").get(&(species, step, variant)) {
            return Ok(t);
        }
        let (cells, _, _) = self.read(species, step, variant, 0)?;
        let t = cells.iter().map(|m| m.offset[1]).max().unwrap_or(0);
        self.tops.lock().expect("tops").insert((species, step, variant), t);
        Ok(t)
    }

    /// The shape's voxels: the baked model, its fruit dressed on, each voxel's colour key
    /// (its band up the full state's top, a plate's up the fruit) and thinning layer.
    fn cells(&self, req: &Req) -> Result<Cells> {
        let s = req.shape;
        let (cells, per_world, voxel_m) = self.read(s.species, s.step, s.variant, s.state)?;
        let top = self.top(s.species, s.step, s.variant)?;
        Ok(colour_cells(&cells, s.fruit, top, per_world, voxel_m, req.thins))
    }

    /// **Build a model**: one shape, or a change between two.
    pub fn build(&self, key: &Key) -> Result<Built> {
        match key {
            Key::One(req) => {
                let cells = self.cells(req)?;
                build(req.shape.species, req.straw, req.thins, None, Some(&cells), self.world_voxel_m, self.emission)
            }
            Key::Change(a, b) => {
                let any = a.or(*b).context("a change between nothing and nothing")?;
                let ca = a.as_ref().map(|r| self.cells(r)).transpose()?;
                let cb = b.as_ref().map(|r| self.cells(r)).transpose()?;
                build(any.shape.species, any.straw, any.thins, ca.as_ref(), cb.as_ref(), self.world_voxel_m, self.emission)
            }
        }
    }
}

/// `cells` (a baked model's, `top` its full state's top) with `fruit` dressed on, keyed for
/// colour and thinning.
fn colour_cells(cells: &[ModelCell], fruit: Option<FruitDraw>, top: i32, per_world: u16, voxel_m: f32, thins: bool) -> Cells {
    let dressed = fruit.map(|d| dress(cells, d, f64::from(voxel_m)));
    let (list, ramp) = match &dressed {
        Some(d) => (&d.cells[..], Some((d.base, d.top))),
        None => (cells, None),
    };
    let cells = list
        .iter()
        .map(|m| {
            let (tag, band) = match m.tag {
                Tag::Fallen(i) => (Tag::Foliage(i), colours::BANDS - 1),
                Tag::Fruit => {
                    let (base, t) = ramp.unwrap_or((0, 0));
                    (Tag::Fruit, colours::band(m.offset[1] - base, t - base))
                }
                t => (t, colours::band(m.offset[1], top)),
            };
            // A plate's parity is not a colour (`colours::plant` ignores it): one key a band.
            let material = if tag == Tag::Fruit { 0 } else { m.material };
            let thin = match m.tag {
                Tag::Foliage(i) | Tag::Drape(i) if thins => (i + 1).min(7),
                _ => 0,
            };
            (m.offset, Ck { tag, material, band }, thin)
        })
        .collect();
    Cells { cells, per_world, voxel_m }
}

/// **A built plant model**, its palette's pairs (rows a look: twice this), its looks, its
/// top and reach from its axis (model units, the grow order's ranks) and whether it thins.
#[derive(Clone, Debug)]
pub struct Built {
    pub model: Model,
    pub pairs: usize,
    pub looks: Looks,
    pub top: f32,
    pub reach: f32,
    pub thins: bool,
}

impl Built {
    /// Palette rows from the model's first to look `look` with its accents `accent`.
    pub fn look_row(&self, look: u8, accent: bool) -> u32 {
        (self.looks.block(look, accent) * 2 * self.pairs) as u32
    }

    /// The bytes it holds (faces and palette).
    pub fn bytes(&self) -> usize {
        self.model.bytes() + self.model.palette.len() * 32
    }
}

/// A side's level chain: each level's grid (colour: the key's index, bone: the thinning layer)
/// and which of its voxels are drawn (the ball rule).
struct Chain {
    grids: Vec<Grid>,
    drawn: Vec<Vec<bool>>,
}

fn chain(cells: impl Iterator<Item = ([i32; 3], u16, u8)>, levels: usize) -> Chain {
    let finest = Grid::from_cells(cells);
    let mut grids = Vec::with_capacity(levels);
    let mut drawn = Vec::with_capacity(levels);
    for k in 0..levels {
        let g = if k == 0 { finest.clone() } else { grids.last().map(Grid::downsample).expect("a level before") };
        drawn.push(g.ball(&finest, k as u32));
        grids.push(g);
    }
    Chain { grids, drawn }
}

/// The world voxel (offset from the root, unturned) a level-`level` voxel `p` lies in.
fn world_cell(p: [i32; 3], level: u32, per_world: u16) -> [i64; 3] {
    p.map(|v| (i64::from(v) << level).div_euclid(i64::from(per_world.max(1))))
}

/// **A level's faces for a grown plant** (`rcore_fine.wgsl`'s face word): every open face of
/// a drawn voxel, and those between drawn voxels that do not both stay (`part`: 0 stays, 1
/// arrives, 2 leaves) or, when the plant thins, that lie between two world voxels either of
/// which thins; each marked with its voxel's part and thinning layer and, between drawn voxels,
/// the voxel beyond's.
fn faces(grid: &Grid, drawn: &[bool], part: &[u8], thins: bool, level: u32, per_world: u16) -> Result<Vec<[u32; 2]>> {
    let thin = |i: usize| u32::from(grid.bone[i] & 7);
    let apart = |i: usize, j: usize| world_cell(grid.voxel(i), level, per_world) != world_cell(grid.voxel(j), level, per_world);
    let (mut out, slots) = grid
        .faces_keeping(drawn, |i, j| part[i] != 0 || part[j] != 0 || (thins && (thin(i) != 0 || thin(j) != 0) && apart(i, j)))
        .map_err(anyhow::Error::msg)?;
    for (f, &slot) in out.iter_mut().zip(&slots) {
        let i = slot as usize;
        let n = FACE_NEIGHBOURS[word_face(f[0]) as usize];
        let p = grid.voxel(i);
        let mut w = (f[1] & !(0x3F << 12)) | thin(i) << 12 | u32::from(part[i]) << 28;
        if let Some(j) = grid.index([p[0] + n[0], p[1] + n[1], p[2] + n[2]]).filter(|&j| drawn[j]) {
            if part[i] != 0 || part[j] != 0 {
                w |= 1 << 27;
            } else {
                w |= 1 << 26 | thin(j) << 15;
            }
        }
        f[1] = w;
    }
    Ok(out)
}

/// **Build a grown plant's model** from side `a` (the model a change leaves) and `b` (the one it
/// reaches; one alone, `b`, for a plain model): the union of their chains, each voxel's colour
/// pair and part, every look's rows.
fn build(species: Species, straw: u32, thins: bool, a: Option<&Cells>, b: Option<&Cells>, world_voxel_m: f64, emission: bool) -> Result<Built> {
    let plain = a.is_none();
    let first = b.or(a).context("a model of nothing")?;
    for c in [a, b].into_iter().flatten() {
        ensure!(c.per_world == first.per_world && c.voxel_m == first.voxel_m, "a change between models of two grids");
    }
    let per = first.per_world.max(1);
    let levels = (u32::from(per).ilog2() + 1) as usize;
    // The colour keys of both sides, one list.
    let mut cks: Vec<Ck> = Vec::new();
    let mut ck_of: FxHashMap<Ck, u16> = FxHashMap::default();
    let mut key = |ck: Ck| -> u16 {
        *ck_of.entry(ck).or_insert_with(|| {
            cks.push(ck);
            (cks.len() - 1) as u16
        })
    };
    let side = |c: Option<&Cells>, key: &mut dyn FnMut(Ck) -> u16| {
        c.map(|c| {
            let list: Vec<_> = c.cells.iter().map(|&(p, ck, thin)| (p, key(ck), thin)).collect();
            chain(list.into_iter(), levels)
        })
    };
    let ca = side(a, &mut key);
    let cb = side(b, &mut key);
    ensure!(cks.len() < 4095, "{} colour keys", cks.len());
    // The colour pairs: a plain model's are its keys, twice.
    let mut pairs: Vec<(Option<u16>, Option<u16>)> = Vec::new();
    let mut pair_of: FxHashMap<(Option<u16>, Option<u16>), u16> = FxHashMap::default();
    if plain {
        pairs.extend((0..cks.len() as u16).map(|k| (Some(k), Some(k))));
        pair_of.extend(pairs.iter().enumerate().map(|(i, &p)| (p, i as u16)));
    }
    let unit = (f64::from(first.voxel_m) * f64::from(per) / world_voxel_m) as f32;
    let anchor = [-0.5f32, 0.0, -0.5];
    let mut out = Vec::with_capacity(levels);
    for k in 0..levels {
        let ga = ca.as_ref().map(|c| (&c.grids[k], &c.drawn[k]));
        let gb = cb.as_ref().map(|c| (&c.grids[k], &c.drawn[k]));
        let boxes: Vec<_> = [ga, gb].into_iter().flatten().filter(|g| !g.0.cover.is_empty()).map(|g| (g.0.min, g.0.dims)).collect();
        let size = (1u32 << k) as f32 / f32::from(per) * unit;
        let Some(lo) = (0..3).map(|ax| boxes.iter().map(|b| b.0[ax]).min()).collect::<Option<Vec<_>>>() else {
            out.push(Level { size, origin: [0.0; 3], dims: [0; 3], voxels: 0, faces: Vec::new(), skin: Vec::new() });
            continue;
        };
        let hi: Vec<i32> = (0..3).map(|ax| boxes.iter().map(|b| b.0[ax] + b.1[ax] as i32).max().unwrap_or(0)).collect();
        let dims = [0, 1, 2].map(|ax| (hi[ax] - lo[ax]) as u32);
        let n = dims.iter().map(|&d| d as usize).product();
        let mut g = Grid { min: [lo[0], lo[1], lo[2]], dims, cover: vec![0.0; n], colour: vec![0; n], bone: vec![0; n] };
        let mut drawn = vec![false; n];
        let mut part = vec![0u8; n];
        let at = |side: Option<(&Grid, &Vec<bool>)>, p: [i32; 3]| side.and_then(|(sg, sd)| sg.index(p).filter(|&j| sd[j]).map(|j| (sg.colour[j], sg.bone[j])));
        for i in 0..n {
            let p = g.voxel(i);
            let (va, vb) = (at(ga, p), at(gb, p));
            if va.is_none() && vb.is_none() {
                continue;
            }
            let pair = (va.map(|v| v.0), vb.map(|v| v.0));
            let next = pairs.len() as u16;
            let index = *pair_of.entry(pair).or_insert(next);
            if index == next {
                pairs.push(pair);
            }
            drawn[i] = true;
            g.cover[i] = 1.0;
            g.colour[i] = index;
            g.bone[i] = vb.or(va).map_or(0, |v| v.1);
            part[i] = match (va.is_some(), vb.is_some()) {
                (true, false) => 2,
                (false, true) if !plain => 1,
                _ => 0,
            };
        }
        ensure!(pairs.len() < 4096, "{} colour pairs", pairs.len());
        let faces = faces(&g, &drawn, &part, thins, k as u32, per)?;
        let origin = [0, 1, 2].map(|ax| (anchor[ax] + lo[ax] as f32 * (1u32 << k) as f32 / f32::from(per)) * unit);
        out.push(Level { size, origin, dims, voxels: drawn.iter().filter(|&&d| d).count(), faces, skin: Vec::new() });
    }
    // Every look's rows: each pair's leaving colour, then its arriving one.
    let looks = Looks::of(species, straw);
    let colours: Vec<Vec<Colour>> = (0..looks.count()).map(|b| cks.iter().map(|&ck| colour_of(species, ck, &looks, b, straw, emission)).collect()).collect();
    let mut palette = Vec::with_capacity(looks.count() * pairs.len() * 2);
    for row in &colours {
        for &(from, to) in &pairs {
            let (f, t) = (from.or(to).unwrap_or(0), to.or(from).unwrap_or(0));
            palette.push(row[usize::from(f)]);
            palette.push(row[usize::from(t)]);
        }
    }
    // Its sphere and top (every level's boxes), and the ranks' top and reach (the finest
    // voxels' middles of both sides).
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for l in out.iter().filter(|l| l.voxels > 0) {
        for ax in 0..3 {
            lo[ax] = lo[ax].min(l.origin[ax]);
            hi[ax] = hi[ax].max(l.origin[ax] + l.dims[ax] as f32 * l.size);
        }
    }
    if lo[0] > hi[0] {
        lo = [0.0; 3];
        hi = [0.0; 3];
    }
    let centre = [0, 1, 2].map(|ax| 0.5 * (lo[ax] + hi[ax]));
    let radius = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
    let model_top = out.first().map_or(0.0, |l| l.origin[1] + l.dims[1] as f32 * l.size);
    let (mut top, mut reach) = (0.0f32, 0.0f32);
    let fine = 1.0 / f32::from(per);
    for c in [a, b].into_iter().flatten() {
        for &(p, _, _) in &c.cells {
            let m = p.map(|v| (v as f32 + 0.5) * fine);
            top = top.max(m[1] * unit);
            reach = reach.max(((m[0] - 0.5).powi(2) + (m[2] - 0.5).powi(2)).sqrt() * unit);
        }
    }
    let name = format!("{}{}", species.name(), if plain { "" } else { " change" });
    Ok(Built {
        model: Model { name, finest: fine * unit, rigged: false, levels: out, palette, centre, radius, top: model_top },
        pairs: pairs.len(),
        looks,
        top,
        reach,
        thins,
    })
}

// --- the stands -------------------------------------------------------------------------------

/// How a grown plant's changes play: `[plants]` and `foliage_fade_s` (`encode::life_timing`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub fade_s: f32,
    pub grow_s: f32,
    pub jitter: f32,
    pub colour_fade_s: f32,
    pub centre_out: bool,
}

impl Timing {
    /// The pass's timing: the voxels' moments spread over the fade less one voxel's grow.
    pub fn pass(&self) -> cubarium_gpu::wgpu_backend::render_core::PlantTiming {
        cubarium_gpu::wgpu_backend::render_core::PlantTiming {
            window: (self.fade_s - self.grow_s).max(0.0),
            grow_s: self.grow_s.max(0.0),
            jitter: self.jitter,
            centre_out: self.centre_out,
        }
    }

    /// Seconds after its start a change has landed (`LifeTiming::window`).
    pub fn landed(&self) -> f64 {
        f64::from(self.fade_s.max(self.colour_fade_s).max(self.grow_s).max(0.0))
    }
}

/// What a stand shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    req: Req,
    look: u8,
    accent: bool,
    fill: [u32; 4],
}

impl Drawn {
    fn of(d: &FineDraw) -> Drawn {
        Drawn { req: Req::of(d), look: d.look, accent: d.accent, fill: d.fill }
    }
}

/// A change under way: what it leaves and reaches (`None`: nothing), since when, its model.
#[derive(Clone, Copy, Debug)]
struct Change {
    from: Option<Drawn>,
    to: Option<Drawn>,
    t0: f64,
    key: Key,
}

#[derive(Clone, Copy, Debug)]
struct Track {
    shown: Drawn,
    change: Option<Change>,
    place: crate::sink::gpu::voxel::PlantSlot,
}

impl Track {
    fn key(&self) -> Key {
        self.change.map_or(Key::One(self.shown.req), |c| c.key)
    }
}

enum State {
    Pending,
    Ready(Arc<Built>),
    Failed,
}

struct Entry {
    state: State,
    slot: Option<usize>,
    /// The last frame a stand drew it.
    used: u64,
}

/// What a frame did (diagnostics, the capture's report).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Stands drawn fine, and of them changing.
    pub drawn: usize,
    pub changing: usize,
    /// Stands waiting for their first model (drawn coarse meanwhile).
    pub waiting: usize,
    /// Models built and kept, being built, and failed.
    pub built: usize,
    pub pending: usize,
    pub failed: usize,
    /// Slots holding a model; the bytes of the models built and kept (CPU), and of those in
    /// slots (on the device).
    pub slots: usize,
    pub kept_bytes: usize,
    pub slot_bytes: usize,
}

type Builder = Arc<dyn Fn(&Key) -> Result<Built> + Send + Sync>;

/// **The fine plants**: their models (built off the frame, kept by key, each in use in one of
/// the pass's plant slots) and each stand's change over time.
pub struct FinePlants {
    builder: Builder,
    threads: usize,
    jobs: Option<mpsc::Sender<Key>>,
    done: Option<mpsc::Receiver<(Key, Result<Built>)>>,
    models: FxHashMap<Key, Entry>,
    slots: Vec<Option<Key>>,
    owed: Vec<usize>,
    stands: FxHashMap<u64, Track>,
    known: FxHashSet<u64>,
    first: bool,
    frame: u64,
    cache_bytes: usize,
    timing: Timing,
    said: FxHashSet<Key>,
    pub stats: Stats,
}

impl FinePlants {
    /// From `source`, `slots` plant slots, `threads` building threads (0: built on the calling
    /// thread, at once: tests) and `cache_mb` of built models kept.
    pub fn new(source: Arc<Source>, slots: usize, threads: usize, cache_mb: usize, timing: Timing) -> FinePlants {
        let builder: Builder = Arc::new(move |k: &Key| source.build(k));
        FinePlants::with_builder(builder, slots, threads, cache_mb, timing)
    }

    /// [`FinePlants::new`] with its own way of building (tests).
    pub fn with_builder(builder: Builder, slots: usize, threads: usize, cache_mb: usize, timing: Timing) -> FinePlants {
        FinePlants {
            builder,
            threads,
            jobs: None,
            done: None,
            models: FxHashMap::default(),
            slots: vec![None; slots],
            owed: Vec::new(),
            stands: FxHashMap::default(),
            known: FxHashSet::default(),
            first: true,
            frame: 0,
            cache_bytes: cache_mb << 20,
            timing,
            said: FxHashSet::default(),
            stats: Stats::default(),
        }
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub fn set_timing(&mut self, timing: Timing) {
        self.timing = timing;
    }

    fn spawn(&mut self) {
        let (jobs, rx) = mpsc::channel::<Key>();
        let (tx, done) = mpsc::channel();
        let rx = Arc::new(Mutex::new(rx));
        for k in 0..self.threads {
            let (rx, tx, builder) = (rx.clone(), tx.clone(), self.builder.clone());
            let spawned = std::thread::Builder::new().name(format!("fine-plants-{k}")).spawn(move || {
                loop {
                    let job = rx.lock().ok().and_then(|r| r.recv().ok());
                    let Some(key) = job else { return };
                    let built = builder(&key);
                    if tx.send((key, built)).is_err() {
                        return;
                    }
                }
            });
            if spawned.is_err() {
                break;
            }
        }
        self.jobs = Some(jobs);
        self.done = Some(done);
    }

    fn landed(&mut self, key: Key, built: Result<Built>) {
        let state = match built {
            Ok(b) => State::Ready(Arc::new(b)),
            Err(e) => {
                if self.said.insert(key) {
                    eprintln!("cubarium: a fine plant model could not be built ({key:?}): {e:#}");
                }
                State::Failed
            }
        };
        let e = self.models.entry(key).or_insert(Entry { state: State::Pending, slot: None, used: 0 });
        e.state = state;
    }

    /// The models built since the last frame, taken in.
    fn poll(&mut self) {
        let mut got = Vec::new();
        if let Some(rx) = &self.done {
            while let Ok(r) = rx.try_recv() {
                got.push(r);
            }
        }
        for (key, built) in got {
            self.landed(key, built);
        }
    }

    /// Model `key` in a slot for this frame, asked for if it is not built; `None` until it is
    /// built and has a slot (a slot no stand drew this frame is taken, the longest unused
    /// first).
    fn want(&mut self, key: Key) -> Option<usize> {
        let frame = self.frame;
        match self.models.get_mut(&key) {
            None => {
                self.models.insert(key, Entry { state: State::Pending, slot: None, used: frame });
                if self.threads == 0 {
                    let built = (self.builder)(&key);
                    self.landed(key, built);
                    return self.want(key);
                }
                if self.jobs.is_none() {
                    self.spawn();
                }
                if let Some(j) = &self.jobs
                    && j.send(key).is_err()
                {
                    self.landed(key, Err(anyhow::anyhow!("the building threads are gone")));
                }
                return None;
            }
            Some(e) => {
                e.used = frame;
                if !matches!(e.state, State::Ready(_)) {
                    return None;
                }
                if let Some(s) = e.slot {
                    return Some(s);
                }
            }
        }
        let free = self.slots.iter().position(Option::is_none).or_else(|| {
            let mut best: Option<(u64, usize)> = None;
            for (i, k) in self.slots.iter().enumerate() {
                let used = k.and_then(|k| self.models.get(&k)).map_or(0, |e| e.used);
                if used < frame && best.is_none_or(|b| used < b.0) {
                    best = Some((used, i));
                }
            }
            best.map(|b| b.1)
        })?;
        if let Some(old) = self.slots[free].take()
            && let Some(e) = self.models.get_mut(&old)
        {
            e.slot = None;
        }
        self.slots[free] = Some(key);
        self.models.get_mut(&key).expect("asked").slot = Some(free);
        self.owed.push(free);
        Some(free)
    }

    /// **One frame's step**: `list` the fine stands this frame (each with what it draws), `now`
    /// the frame clock. Changes land, start (their models built and slotted) or wait; a stand
    /// gone shrinks out; a stand first seen after the first list grows in.
    pub fn step(&mut self, list: &[crate::sink::gpu::voxel::PlantSlot], now: f64) {
        self.frame += 1;
        self.poll();
        let landed = self.timing.landed();
        let mut here: FxHashSet<u64> = FxHashSet::default();
        // The models drawn now first, so no slot a stand still draws is taken below.
        let keys: Vec<Key> = self.stands.values().map(Track::key).collect();
        for k in keys {
            let _ = self.want(k);
        }
        for s in list {
            let Some(d) = s.fine else { continue };
            here.insert(s.stand);
            let target = Drawn::of(&d);
            match self.stands.get(&s.stand).copied() {
                None => {
                    let born = !self.first && !self.known.contains(&s.stand);
                    let key = if born { Key::Change(None, Some(target.req)) } else { Key::One(target.req) };
                    if self.want(key).is_some() {
                        let change = born.then_some(Change { from: None, to: Some(target), t0: now, key });
                        self.stands.insert(s.stand, Track { shown: target, change, place: *s });
                    }
                }
                Some(mut t) => {
                    t.place = *s;
                    if !self.land(&mut t, now, landed) {
                        // Shrunk out and back (a stand gone and returned): it grows in afresh.
                        self.stands.remove(&s.stand);
                        self.known.remove(&s.stand);
                        continue;
                    }
                    if t.change.is_none() && target != t.shown {
                        let key = if target.req != t.shown.req { Key::Change(Some(t.shown.req), Some(target.req)) } else { Key::One(target.req) };
                        if self.want(key).is_some() {
                            t.change = Some(Change { from: Some(t.shown), to: Some(target), t0: now, key });
                            // Its own model, built by the time the change lands.
                            let _ = self.want(Key::One(target.req));
                        }
                    }
                    self.stands.insert(s.stand, t);
                }
            }
        }
        if self.first {
            self.known.extend(here.iter().copied());
            self.first = list.is_empty();
        } else {
            self.known.extend(here.iter().copied());
        }
        // The stands gone: each shrinks out, then is dropped.
        let gone: Vec<u64> = self.stands.keys().copied().filter(|id| !here.contains(id)).collect();
        for id in gone {
            let mut t = self.stands[&id];
            if !self.land(&mut t, now, landed) {
                self.stands.remove(&id);
                self.known.remove(&id);
                continue;
            }
            if t.change.is_none() {
                let key = Key::Change(Some(t.shown.req), None);
                if self.want(key).is_some() {
                    t.change = Some(Change { from: Some(t.shown), to: None, t0: now, key });
                } else if matches!(self.models.get(&key).map(|e| &e.state), Some(State::Failed)) {
                    self.stands.remove(&id);
                    continue;
                }
            }
            self.stands.insert(id, t);
        }
        self.trim();
        let ready = self.models.values().filter(|e| matches!(e.state, State::Ready(_))).count();
        self.stats = Stats {
            drawn: self.stands.len(),
            changing: self.stands.values().filter(|t| t.change.is_some()).count(),
            waiting: list.iter().filter(|s| s.fine.is_some() && !self.stands.contains_key(&s.stand)).count(),
            built: ready,
            pending: self.models.values().filter(|e| matches!(e.state, State::Pending)).count(),
            failed: self.models.values().filter(|e| matches!(e.state, State::Failed)).count(),
            slots: self.slots.iter().filter(|s| s.is_some()).count(),
            kept_bytes: self.models.values().map(|e| if let State::Ready(b) = &e.state { b.bytes() } else { 0 }).sum(),
            slot_bytes: self.slots.iter().flatten().filter_map(|k| self.models.get(k)).map(|e| if let State::Ready(b) = &e.state { b.bytes() } else { 0 }).sum(),
        };
    }

    /// A change of `t` landed by `now` ends, once the model it reaches is in a slot (until then
    /// its change model goes on showing where it landed). `false`: it shrank out to nothing.
    fn land(&mut self, t: &mut Track, now: f64, landed: f64) -> bool {
        let Some(c) = t.change else { return true };
        if now - c.t0 < landed {
            return true;
        }
        let Some(to) = c.to else { return false };
        if self.want(Key::One(to.req)).is_some() {
            t.shown = to;
            t.change = None;
        }
        true
    }

    /// Past the cache's bytes, the built models in no slot are let go, the longest unused first.
    fn trim(&mut self) {
        let bytes = |e: &Entry| if let State::Ready(b) = &e.state { b.bytes() } else { 0 };
        let mut total: usize = self.models.values().map(bytes).sum();
        if total <= self.cache_bytes {
            return;
        }
        let mut idle: Vec<(u64, Key, usize)> = self.models.iter().filter(|(_, e)| e.slot.is_none() && matches!(e.state, State::Ready(_))).map(|(k, e)| (e.used, *k, bytes(e))).collect();
        idle.sort_by_key(|x| x.0);
        for (_, k, b) in idle {
            if total <= self.cache_bytes {
                break;
            }
            self.models.remove(&k);
            total -= b;
        }
    }

    /// The models owed to the pass's plant slots (by slot, from the first plant slot): those
    /// slotted since the last call, or every slotted one (`all`: the pass's list was set again).
    pub fn puts(&mut self, all: bool) -> Vec<(usize, Model)> {
        let slots: Vec<usize> = if all {
            self.owed.clear();
            (0..self.slots.len()).filter(|&i| self.slots[i].is_some()).collect()
        } else {
            std::mem::take(&mut self.owed)
        };
        slots
            .into_iter()
            .filter_map(|i| {
                let key = self.slots[i]?;
                match &self.models.get(&key)?.state {
                    State::Ready(b) => Some((i, b.model.clone())),
                    _ => None,
                }
            })
            .collect()
    }

    /// The fine pass's instances this frame: each stand at its slot's model (`first`: the first
    /// plant slot's index in the pass), placed and swaying as its coarse plant (`turn`: turned by
    /// its quarter), with its change.
    pub fn instances(&self, first: usize, exponent: f32, turn: bool, now: f64) -> Vec<FineInstance> {
        let mut out: Vec<FineInstance> = Vec::with_capacity(self.stands.len());
        for (&id, t) in &self.stands {
            let Some(e) = self.models.get(&t.key()) else { continue };
            let (State::Ready(b), Some(slot)) = (&e.state, e.slot) else { continue };
            let (from, to, since, share) = match t.change {
                Some(c) => {
                    let from = c.from.or(c.to).unwrap_or(t.shown);
                    let to = c.to.or(c.from).unwrap_or(t.shown);
                    let since = (now - c.t0).max(0.0);
                    let share = if self.timing.colour_fade_s > 0.0 { (since / f64::from(self.timing.colour_fade_s)).min(1.0) } else { 1.0 };
                    (from, to, since as f32, share as f32)
                }
                None => (t.shown, t.shown, 1.0e6, 1.0),
            };
            let quarter = if turn { model::plant_quarter(id) } else { 0 };
            let p = t.place;
            out.push(FineInstance {
                key: (1 << 63) | id,
                model: first + slot,
                place: FinePlace::Grown {
                    root: p.root.map(|v| v as f32),
                    quarter,
                    plant: Some(p.plant),
                    exponent,
                    top: p.top as f32,
                    morph: PlantMorph {
                        look: b.look_row(to.look, to.accent),
                        from_look: b.look_row(from.look, from.accent),
                        colour_share: share,
                        since,
                        fill: to.fill,
                        from_fill: from.fill,
                        thins: b.thins,
                        id,
                        top: b.top,
                        radius: b.reach,
                    },
                },
            });
        }
        out.sort_by_key(|i| i.key);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(list: &[([i32; 3], Tag)]) -> Cells {
        let cells: Vec<ModelCell> = list.iter().map(|&(offset, tag)| ModelCell { offset, material: model::named_index("p2"), tag }).collect();
        colour_cells(&cells, None, 32, 16, 0.125 / 16.0, true)
    }

    /// The parts (0 stays, 1 arrives, 2 leaves) of every face of level `k` by its voxel.
    fn parts(b: &Built, k: usize) -> Vec<([u32; 3], u32)> {
        b.model.levels[k].faces.iter().map(|f| (cubarium_gpu::fine::word_voxel(f[0]), (f[1] >> 28) & 3)).collect()
    }

    #[test]
    fn a_change_marks_what_arrives_leaves_and_stays_at_every_level() {
        // A 16-voxel stem (one world voxel), and a model that adds a world voxel on top and
        // drops the stem's lowest finest row.
        let stem: Vec<_> = (0..16).flat_map(|y| (0..16).flat_map(move |x| (0..16).map(move |z| ([x, y, z], Tag::Trunk)))).collect();
        let grown: Vec<_> = (1..32).flat_map(|y| (0..16).flat_map(move |x| (0..16).map(move |z| ([x, y, z], Tag::Trunk)))).collect();
        let b = build(Species::Siphonreed, 0, true, Some(&cells(&stem)), Some(&cells(&grown)), 0.125, false).unwrap();
        let level0 = parts(&b, 0);
        assert!(level0.iter().any(|&(v, p)| v[1] >= 16 && p == 1), "the new voxels arrive");
        assert!(level0.iter().all(|&(v, p)| v[1] < 16 || p == 1), "nothing above the old top stays or leaves");
        assert!(level0.iter().any(|&(v, p)| v[1] == 0 && p == 2), "the dropped row leaves");
        assert!(level0.iter().all(|&(v, p)| v[1] == 0 || v[1] >= 16 || p == 0), "the rest stays");
        // The world-voxel level: the stem's cell stays, the new one arrives.
        let last = b.model.levels.len() - 1;
        let world = parts(&b, last);
        assert!(world.iter().any(|&(_, p)| p == 1) && world.iter().any(|&(_, p)| p == 0));
        // A face between the staying stem and the arriving cell above it is kept, so the
        // stem's top shows while the cell grows in.
        assert!(b.model.levels[0].faces.iter().any(|f| (f[1] >> 27) & 1 == 1 && (f[1] >> 28) & 3 == 0));
    }

    #[test]
    fn a_plain_model_names_each_colour_twice_and_every_look_has_its_rows() {
        let b = build(Species::Bloomcrown, 0x00AA_BB66, false, None, Some(&cells(&[([0, 0, 0], Tag::Trunk), ([0, 20, 0], Tag::Foliage(1))])), 0.125, true).unwrap();
        assert_eq!(b.model.palette.len(), b.looks.count() * 2 * b.pairs);
        let looks = Looks::of(Species::Bloomcrown, 0x00AA_BB66);
        let mut seen = FxHashSet::default();
        for wilt in 0..model::WILT_LEVELS {
            for flags in [0u8, 0x40, 0x80, 0xC0] {
                for accent in [false, true] {
                    let block = looks.block(wilt | flags, accent);
                    assert!(block < looks.count());
                    assert!(seen.insert(block), "each look its own rows");
                }
            }
        }
        // Wilted foliage is not turgid foliage; the trunk takes no wilt.
        let row = |look: u8, pair: usize| b.model.palette[b.look_row(look, false) as usize + 2 * pair + 1].base;
        let (trunk, leaf) = (0, 1);
        assert_ne!(row(0, leaf), row(model::WILT_LEVELS - 1, leaf));
        assert_eq!(row(0, trunk), row(model::WILT_LEVELS - 1, trunk));
    }

    #[test]
    fn faces_between_world_voxels_that_thin_apart_are_kept_and_marked() {
        // Two world voxels of foliage side by side: the face between them is kept and names
        // the layer beyond; within one world voxel no inner face is kept.
        let two: Vec<_> = (0..32).flat_map(|x| (0..16).flat_map(move |y| (0..16).map(move |z| ([x, y, z], Tag::Foliage(0))))).collect();
        let b = build(Species::Siphonreed, 0, true, None, Some(&cells(&two)), 0.125, false).unwrap();
        let inner: Vec<_> = b.model.levels[0].faces.iter().filter(|f| (f[1] >> 26) & 1 == 1).collect();
        assert!(!inner.is_empty());
        for f in &inner {
            let v = cubarium_gpu::fine::word_voxel(f[0]);
            assert!(v[0] == 15 || v[0] == 16, "only at the world voxels' boundary, not {v:?}");
            assert_eq!((f[1] >> 12) & 7, 1, "its own layer");
            assert_eq!((f[1] >> 15) & 7, 1, "the layer beyond");
        }
    }

    fn slot(stand: u64, d: FineDraw) -> crate::sink::gpu::voxel::PlantSlot {
        crate::sink::gpu::voxel::PlantSlot { stand, species: d.shape.species, plant: 0, root: [0, 1, 0], top: 4, fine: Some(d) }
    }

    fn draw(step: u16) -> FineDraw {
        FineDraw {
            shape: Shape { species: Species::Siphonreed, step, variant: 0, state: 0, fruit: None },
            look: 0,
            accent: false,
            fill: [1 << 24; 4],
            straw: 0,
            thins: true,
        }
    }

    fn plants(slots: usize) -> FinePlants {
        let builder: Builder = Arc::new(|k: &Key| {
            let step = |r: &Option<Req>| r.map_or(0, |r| i32::from(r.shape.step));
            let (a, b) = match k {
                Key::One(r) => (None, Some(*r)),
                Key::Change(a, b) => (*a, *b),
            };
            let col = |n: i32| -> Vec<([i32; 3], Tag)> { (0..n).map(|y| ([0, y, 0], Tag::Trunk)).collect() };
            let ca = a.map(|_| cells(&col(1 + step(&a))));
            let cb = b.map(|_| cells(&col(1 + step(&b))));
            build(Species::Siphonreed, 0, true, ca.as_ref(), cb.as_ref(), 0.125, false)
        });
        FinePlants::with_builder(builder, slots, 0, 64, Timing { fade_s: 2.0, grow_s: 0.35, jitter: 0.3, colour_fade_s: 2.0, centre_out: false })
    }

    fn since(p: &FinePlants, now: f64) -> Vec<(u64, f32)> {
        p.instances(0, 2.0, false, now).iter().map(|i| match i.place {
            FinePlace::Grown { morph, .. } => (i.key & !(1 << 63), morph.since),
            _ => unreachable!(),
        }).collect()
    }

    #[test]
    fn a_stand_first_seen_later_grows_in_and_a_change_plays_then_lands() {
        let mut p = plants(8);
        p.step(&[slot(1, draw(0))], 0.0);
        assert_eq!(since(&p, 0.0), vec![(1, 1.0e6)], "the first list stands as it is");
        p.step(&[slot(1, draw(0)), slot(2, draw(0))], 1.0);
        assert_eq!(since(&p, 1.5)[1], (2, 0.5), "a stand born later grows in");
        // A step up plays a change from its start, and lands after the fade.
        p.step(&[slot(1, draw(1)), slot(2, draw(0))], 2.0);
        assert_eq!(since(&p, 2.0)[0], (1, 0.0));
        let changing = p.stats.changing;
        assert_eq!(changing, 2, "stand 2 still growing in, stand 1 changing");
        p.step(&[slot(1, draw(1)), slot(2, draw(0))], 4.5);
        assert_eq!(p.stats.changing, 0, "both landed");
    }

    #[test]
    fn a_stand_gone_shrinks_out_then_is_dropped_and_a_full_set_of_slots_waits() {
        let mut p = plants(8);
        p.step(&[slot(1, draw(0)), slot(2, draw(1))], 0.0);
        p.step(&[slot(1, draw(0))], 1.0);
        assert_eq!(p.stats.drawn, 2, "the gone stand still shrinking out");
        assert_eq!(since(&p, 1.0)[1], (2, 0.0));
        p.step(&[slot(1, draw(0))], 3.5);
        assert_eq!(p.stats.drawn, 1, "dropped once it has shrunk");
        // One slot: a second model cannot be drawn while the first is in use, so the new
        // stand keeps its coarse model.
        let mut q = plants(1);
        q.step(&[slot(1, draw(0)), slot(2, draw(1))], 0.0);
        assert_eq!((q.stats.drawn, q.stats.waiting), (1, 1));
    }
}
