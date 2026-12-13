//! **FINE-PLANTS** (Wrysk, 2026-12-07: "can we work on getting more plants onto fine+LoD
//! models?"; "voxels that animate growing in and out of existance, following the rule that
//! everything has to be smoothed, no hard steps"): every plant of `render.fine.plants` drawn on
//! the fine pass with the model its coarse instance draws, at every size step, variant, foliage
//! state and fruit stage, and every change of it played voxel by voxel.
//!
//! - **Models.** `scripts/blender/bake_fine_models.py --plants` bakes the coarse 125 mm
//!   models at 125 mm / 16 (`<species>/s<step>-v<variant>-k<state>.fvx`). A model here is one
//!   of them, the fruit dressed on it at the fine grid ([`super::fruit::dress`]), as a level
//!   chain whose faces name **colour tuples** (`rcore_fine.wgsl`'s grown plants): each tuple a
//!   palette row for each of the model's states a look, and one block of rows per look (wilt,
//!   cured, ripe crop, glowcap lip, accent shown: [`Looks`]), the colours `stand::model_colours`
//!   paints the coarse cells.
//! - **Changes** (FINE-PLANTS-4). A stand keeps a **change chain** of up to [`STATES`] states,
//!   oldest first: what it showed, then each change since, begun when it joined. Its model is
//!   the union of the chain's shapes, each voxel marked with the states that hold it, every face
//!   between voxels not held by every state kept. Each change is layered over the ones before:
//!   the pass eases each voxel from wherever those have it toward the change's state, arriving
//!   ones growing from their own middle and leaving ones shrinking, at their moment in the
//!   coarse plant pass's order (`[plants] grow_s`, `order`, `jitter` over `foliage_fade_s`);
//!   each state's look fades in over `[light] colour_fade_s` over the mix before it. So a change
//!   that comes while another plays aims at the stand's current state and goes on from where
//!   its voxels are: nothing restarts, nothing waits for the change before to land, and it ends
//!   when the coarse plant's does (a model build later). A species without foliage states thins
//!   by its layers' fills (each state's), a world voxel's fine voxels kept or dropped together
//!   (`model::keeps` of the world voxel, as the coarse cells). A stand born after the first list
//!   grows in from nothing; a stand gone shrinks out.
//! - **Building.** Models are built off the frame ([`FinePlants`]'s threads) and kept by key;
//!   until a stand's model is built it keeps its coarse model. Each model in use takes one of
//!   the pass's plant slots (`render.fine.plant_slots`), uploaded with `put_fine_model`.
//!
//! The coarse cells stay in the volume (shadows, the sim); only their drawing is left out.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak, mpsc};

use anyhow::{Context, Result, ensure};
use rustc_hash::{FxHashMap, FxHashSet};

use cubarium_gpu::fine::{Colour, Grid, Level, Model, word_face};
use cubarium_gpu::wgpu_backend::render_core::{FineInstance, FinePlace, MorphState, PlantMorph};
use cubarium_voxel_flora::Species;

use super::FineConfig;
use super::colours::{self, Lip};
use super::fruit::{FruitDraw, dress_fine};
use super::model::{self, ModelCell, Tag};
use super::stand::{self, ModelKey};
use crate::present::srgb_linear;
use crate::sink::gpu::voxel::PlantSlot;

/// The neighbour across each face, in `figure.wgsl`'s face order (`fine::Grid::faces`).
const FACE_NEIGHBOURS: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];

/// The species `render.fine.plants` names (names no species has are left out).
pub fn species_of(config: &FineConfig) -> Vec<Species> {
    config.plants.iter().filter_map(|n| Species::ALL.iter().copied().find(|s| s.name() == n)).collect()
}

/// GLOW-HAZE: the glow strengths `render.fine.plant_glow_haze` gives, by species (names no
/// species has are left out; a species not listed is 1).
pub fn glow_haze_of(config: &FineConfig) -> FxHashMap<Species, f32> {
    config.plant_glow_haze.iter().filter_map(|(n, &k)| Species::ALL.iter().copied().find(|s| s.name() == n).map(|s| (s, k))).collect()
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
    /// FINE-PLANTS-2: a plant beneath, its voxels inside the trunk of the plant over it moved
    /// toward the camera as its coarse cells are (`encode::Encoder::under`).
    pub under: Option<Under>,
}

/// A baked model: species, size step, variant, foliage state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Baked {
    pub species: Species,
    pub step: u16,
    pub variant: u8,
    pub state: u8,
}

/// **FINE-PLANTS-2: a plant beneath another on its face** (RENDER-UNDER): the plant over it
/// (its baked model, its quarter) and its own quarter. Its world voxels inside the over plant's
/// coarse trunk cells move toward the camera (`z - 1`, ...) to the first the trunk does not
/// hold, one landing on a cell of its own dropped: the coarse shape's rule, world voxel by world
/// voxel, so the fine voxels draw where its coarse cells do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Under {
    pub over: Baked,
    pub over_quarter: u8,
    pub quarter: u8,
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

/// The most states a stand's change chain holds (`PlantMorph`'s).
pub const STATES: usize = cubarium_gpu::wgpu_backend::render_core::MORPH_STATES;

/// A plant model by what it is: one shape, or FINE-PLANTS-4 a change chain's: its distinct
/// shapes in the order the chain first shows them (`None`: nothing, a stand born or gone), the
/// first `.1` of them (2 to [`STATES`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    One(Req),
    Chain([Option<Req>; STATES], u8),
}

impl Key {
    /// The model a chain of states `states` (oldest first, at most [`STATES`]) draws, and each
    /// state's model state; `None` for a chain of nothing alone.
    pub fn of(states: &[Option<Req>]) -> Option<(Key, [u8; STATES])> {
        let mut distinct: [Option<Req>; STATES] = [None; STATES];
        let mut count = 0usize;
        let mut ms = [0u8; STATES];
        for (k, r) in states.iter().take(STATES).enumerate() {
            let at = match distinct[..count].iter().position(|d| d == r) {
                Some(i) => i,
                None => {
                    distinct[count] = *r;
                    count += 1;
                    count - 1
                }
            };
            ms[k] = at as u8;
        }
        match (count, distinct[0]) {
            (0, _) | (1, None) => None,
            (1, Some(r)) => Some((Key::One(r), ms)),
            _ => Some((Key::Chain(distinct, count as u8), ms)),
        }
    }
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
    // FINE-PLANTS-3: a fruit's seam cells are the coarse glyph's marked seam rows: the plates'
    // shadow colour, and the ripe fruit's seam glow over the whole cell. A glowcap's lip glows
    // on its marked rows on the coarse cell; its fine lip cells (a rim a fine voxel or two
    // thick) glow whole. LANTERNBERRY-FINE: a lanternberry's lantern glows on its heart
    // stripe on the coarse cell; on the fine model its warm cells are the lantern's inside
    // (seen through the open mouth), so they glow whole while ripe and not at all otherwise.
    let seam = ck.tag == Tag::Fruit && ck.material == 1;
    let lit_lip = !matches!(key.lip, Lip::None);
    let lantern = ck.tag == Tag::Accent && ck.material == model::WARM;
    Colour {
        base: if ck.tag == Tag::Trunk || seam { style.wood } else { style.crown },
        emit: glow.filter(|g| g.whole || seam || lit_lip || lantern).map(|g| srgb_linear(g.rgb)),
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
    /// FINE-PLANTS-2: the coarse plant models (a plant beneath reads the trunk over it and its
    /// own cells there; without them it is not moved).
    coarse: Option<Arc<model::ModelLibrary>>,
    /// FINE-PLANTS-2: the finest voxels along a world voxel's edge of the models read by
    /// [`Self::has`] (the largest of them; 0 before).
    per_world: std::sync::atomic::AtomicU16,
    /// FINE-PLANTS-7: each species' model file, its index read once.
    packs: Mutex<FxHashMap<Species, Arc<super::fine::FinePack>>>,
}

impl Source {
    pub fn new(dir: &Path, world_voxel_m: f64, emission: bool) -> Source {
        Source { dir: dir.to_path_buf(), world_voxel_m, emission, tops: Mutex::new(FxHashMap::default()), coarse: None, per_world: Default::default(), packs: Mutex::new(FxHashMap::default()) }
    }

    /// FINE-PLANTS-2: with the coarse plant models a plant beneath moves as its coarse cells do.
    pub fn with_coarse(mut self, coarse: Option<Arc<model::ModelLibrary>>) -> Source {
        self.coarse = coarse;
        self
    }

    /// The coarse cells of baked model `b`.
    fn coarse_cells(&self, b: Baked) -> Option<&[ModelCell]> {
        self.coarse.as_ref()?.plant(b.species)?.steps.get(usize::from(b.step))?.cells(usize::from(b.variant), usize::from(b.state))
    }

    /// FINE-PLANTS-2: each world voxel (offset from the root, unturned) of the plant beneath
    /// (`own`: its coarse cells, in their order, then `extra`, those only its fine voxels hold)
    /// that moves, to where it moves (`None`: dropped), by [`Under`]'s rule.
    fn under_moves(&self, u: Under, own: &[[i32; 3]], extra: &[[i32; 3]]) -> FxHashMap<[i32; 3], Option<[i32; 3]>> {
        match self.coarse_cells(u.over) {
            Some(over) => under_moves(over, u, own, extra),
            None => FxHashMap::default(),
        }
    }

    /// FINE-PLANTS-7: the species' model file (`<dir>/<species>.fvp`), its index read on first use.
    fn pack(&self, species: Species) -> Result<Arc<super::fine::FinePack>> {
        if let Some(p) = self.packs.lock().expect("packs").get(&species) {
            return Ok(p.clone());
        }
        let p = Arc::new(super::fine::FinePack::open(&self.dir.join(format!("{}.fvp", species.name())))?);
        self.packs.lock().expect("packs").insert(species, p.clone());
        Ok(p)
    }

    fn fvx(&self, species: Species, step: u16, variant: u8, state: u8) -> Result<super::fine::Fvx> {
        self.pack(species)?.read(&format!("s{step:02}-v{variant}-k{state}"))
    }

    /// FINE-PLANTS-7: every model the species' file holds, as (size step, variant, state), in order.
    pub fn models(&self, species: Species) -> Result<Vec<(u16, u8, u8)>> {
        let pack = self.pack(species)?;
        let mut out = pack
            .names()
            .map(|name| {
                let bad = || format!("model name {name}");
                let p: Vec<&str> = name.split('-').collect();
                ensure!(p.len() == 3, "{}", bad());
                let num = |s: &str, pre: char| s.strip_prefix(pre).and_then(|v| v.parse::<u16>().ok()).with_context(bad);
                Ok((num(p[0], 's')?, u8::try_from(num(p[1], 'v')?)?, u8::try_from(num(p[2], 'k')?)?))
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort_unstable();
        Ok(out)
    }

    /// Whether the species' models are here and of this world's voxel size (a model's steps
    /// are the plant library's of its size: another size's would be other plants); the first
    /// file read for it.
    pub fn has(&self, species: Species) -> Result<()> {
        let f = self.fvx(species, 0, 0, 0)?;
        let world = f64::from(f.voxel_m) * f64::from(f.per_world());
        ensure!(
            (world - self.world_voxel_m).abs() < 1e-6 * self.world_voxel_m.max(1e-9),
            "the {} models are baked for {:.0} mm voxels, the world's are {:.0} mm",
            species.name(),
            world * 1e3,
            self.world_voxel_m * 1e3
        );
        self.per_world.fetch_max(f.per_world(), std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// FINE-PLANTS-2: the finest voxels along a world voxel's edge of the species
    /// [`Self::has`] found (their levels: this one's log2 plus one, the last the world's voxel).
    pub fn per_world(&self) -> u16 {
        self.per_world.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn read(&self, species: Species, step: u16, variant: u8, state: u8) -> Result<(Vec<ModelCell>, u16, f32)> {
        let f = self.fvx(species, step, variant, state)?;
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
        let mut out = colour_cells(&cells, s.fruit, top, per_world, voxel_m, req.thins);
        if let Some(u) = s.under {
            // Each fine voxel moves with its world voxel, as the coarse cell there does.
            let per = i32::from(per_world.max(1));
            let world = |p: [i32; 3]| p.map(|v| v.div_euclid(per));
            let own: Vec<[i32; 3]> = self
                .coarse_cells(Baked { species: s.species, step: s.step, variant: s.variant, state: s.state })
                .map(|c| c.iter().map(|m| m.offset).collect())
                .unwrap_or_default();
            let known: FxHashSet<[i32; 3]> = own.iter().copied().collect();
            let mut extra: Vec<[i32; 3]> = out.cells.iter().map(|c| world(c.0)).filter(|w| !known.contains(w)).collect();
            extra.sort_unstable();
            extra.dedup();
            let moves = self.under_moves(u, &own, &extra);
            if !moves.is_empty() {
                out.cells.retain_mut(|c| match moves.get(&world(c.0)) {
                    None => true,
                    Some(None) => false,
                    Some(Some(to)) => {
                        let from = world(c.0);
                        for k in 0..3 {
                            c.0[k] += (to[k] - from[k]) * per;
                        }
                        true
                    }
                });
            }
        }
        Ok(out)
    }

    /// **Build a model**: one shape, or a change chain's (FINE-PLANTS-4).
    pub fn build(&self, key: &Key) -> Result<Built> {
        match key {
            Key::One(req) => {
                let cells = self.cells(req)?;
                build(req.shape.species, req.straw, req.thins, &[Some(&cells)], self.world_voxel_m, self.emission)
            }
            Key::Chain(reqs, n) => {
                let reqs = &reqs[..usize::from(*n).min(STATES)];
                let any = reqs.iter().flatten().next().context("a chain of nothing")?;
                let cells = reqs.iter().map(|r| r.as_ref().map(|r| self.cells(r)).transpose()).collect::<Result<Vec<_>>>()?;
                let sides: Vec<Option<&Cells>> = cells.iter().map(Option::as_ref).collect();
                build(any.shape.species, any.straw, any.thins, &sides, self.world_voxel_m, self.emission)
            }
        }
    }
}

/// FINE-PLANTS-2: [`Source::under_moves`] with the over plant's coarse cells `over`.
fn under_moves(over: &[ModelCell], u: Under, own: &[[i32; 3]], extra: &[[i32; 3]]) -> FxHashMap<[i32; 3], Option<[i32; 3]>> {
    let mut out = FxHashMap::default();
    let turned = |q: u8, o: [i32; 3]| {
        let (dx, dz) = model::turn(q, o[0], o[2]);
        [dx, o[1], dz]
    };
    let trunk: FxHashSet<[i32; 3]> = over.iter().filter(|c| c.tag == Tag::Trunk).map(|c| turned(u.over_quarter, c.offset)).collect();
    if trunk.is_empty() {
        return out;
    }
    let mut taken: FxHashSet<[i32; 3]> = own.iter().chain(extra).map(|&o| turned(u.quarter, o)).filter(|p| !trunk.contains(p)).collect();
    let back = (4 - (u.quarter & 3)) & 3;
    for &o in own.iter().chain(extra) {
        let p = turned(u.quarter, o);
        if !trunk.contains(&p) || out.contains_key(&o) {
            continue;
        }
        let mut f = p;
        while trunk.contains(&f) {
            f[2] -= 1;
        }
        out.insert(o, taken.insert(f).then(|| turned(back, f)));
    }
    out
}

/// `cells` (a baked model's, `top` its full state's top) with `fruit` dressed on, keyed for
/// colour and thinning.
fn colour_cells(cells: &[ModelCell], fruit: Option<FruitDraw>, top: i32, per_world: u16, voxel_m: f32, thins: bool) -> Cells {
    let dressed = fruit.map(|d| dress_fine(cells, d, f64::from(voxel_m), per_world));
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
            // FINE-PLANTS-3: a plate's cell is its body (0) or its seam (1, `fruit::dress_fine`).
            let material = if tag == Tag::Fruit { m.material.min(1) } else { m.material };
            let thin = match m.tag {
                Tag::Foliage(i) | Tag::Drape(i) if thins => (i + 1).min(7),
                _ => 0,
            };
            (m.offset, Ck { tag, material, band }, thin)
        })
        .collect();
    Cells { cells, per_world, voxel_m }
}

/// **A built plant model**, its palette's colour tuples and its states (rows a look: their
/// product; FINE-PLANTS-4), its looks, its top and reach from its axis (model units, the grow
/// order's ranks) and whether it thins.
#[derive(Clone, Debug)]
pub struct Built {
    pub model: Model,
    pub tuples: usize,
    pub states: usize,
    pub looks: Looks,
    pub top: f32,
    pub reach: f32,
    pub thins: bool,
}

impl Built {
    /// Palette rows from the model's first to look `look` with its accents `accent`.
    pub fn look_row(&self, look: u8, accent: bool) -> u32 {
        (self.looks.block(look, accent) * self.states * self.tuples) as u32
    }

    /// The bytes it holds (faces, QUAD-MERGE their quads, and palette).
    pub fn bytes(&self) -> usize {
        self.model.bytes() + self.model.palette.len() * 32
    }

    /// **QUAD-MERGE-2: what it costs of a frame's put budget**: its bytes but its quads' (its
    /// faces and palette, as before the merge), so plant models are put at the pace they were;
    /// a frame's upload is that much larger (a quad word a merged quad, about a third more
    /// bytes at the finest level).
    pub fn put_bytes(&self) -> usize {
        self.byte_costs().1
    }

    /// Full bytes and bytes charged to the frame, from the same model.
    fn byte_costs(&self) -> (usize, usize) {
        let bytes = self.bytes();
        let quads = self.model.levels.iter().map(|l| l.quad_slots() * 8).sum::<usize>();
        (bytes, bytes - quads)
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

/// FINE-PLANTS-4: the state bits of a voxel every state holds (it stays).
const ALL_STATES: u8 = (1 << STATES) - 1;

/// **A level's faces for a grown plant** (`rcore_fine.wgsl`'s face word): every open face of
/// a drawn voxel, and those between drawn voxels that are not both held by every state
/// (`mask`: a bit a model state, the last state's repeated up to [`STATES`]; [`ALL_STATES`]
/// stays) or, when the plant thins, that lie between two world voxels either of which thins;
/// each marked with its voxel's states and thinning layer and, between drawn voxels, the voxel
/// beyond's.
fn faces(grid: &Grid, drawn: &[bool], mask: &[u8], thins: bool, level: u32, per_world: u16) -> Result<Vec<[u32; 2]>> {
    let thin = |i: usize| u32::from(grid.bone[i] & 7);
    let moves = |i: usize| mask[i] != ALL_STATES;
    let apart = |i: usize, j: usize| world_cell(grid.voxel(i), level, per_world) != world_cell(grid.voxel(j), level, per_world);
    let (mut out, slots) = grid
        .faces_keeping(drawn, |i, j| moves(i) || moves(j) || (thins && (thin(i) != 0 || thin(j) != 0) && apart(i, j)))
        .map_err(anyhow::Error::msg)?;
    for (f, &slot) in out.iter_mut().zip(&slots) {
        let i = slot as usize;
        let n = FACE_NEIGHBOURS[word_face(f[0]) as usize];
        let p = grid.voxel(i);
        let mut w = (f[1] & !(0x3F << 12) & !(0xF << 28)) | thin(i) << 12 | u32::from(mask[i] & ALL_STATES) << 28;
        if let Some(j) = grid.index([p[0] + n[0], p[1] + n[1], p[2] + n[2]]).filter(|&j| drawn[j]) {
            if moves(i) || moves(j) {
                w |= 1 << 27;
            } else {
                w |= 1 << 26 | thin(j) << 15;
            }
        }
        f[1] = w;
    }
    Ok(out)
}

/// Faces in every model state can merge. On an aligned single shape, thinning also
/// acts as a unit per world voxel and layer, including the neighbour across a bit-26
/// face. The camera uses the raw faces while fills change. Keep both layers and the
/// neighbour flags in the key. Colour and crease are still read per face.
fn merge_key(w: [u32; 2], merge_thinning: bool) -> Option<u32> {
    let y = w[1];
    let stays = y >> 28 == u32::from(ALL_STATES);
    let fixed = y >> 12 & 7 == 0 && y >> 26 & 1 == 0;
    (stays && (fixed || merge_thinning)).then_some(y & 0xFC03_F000)
}

/// **Build a grown plant's model** from its states' sides (FINE-PLANTS-4: a plain model one,
/// a change chain's up to [`STATES`], oldest first; `None` a state of nothing): the union of
/// their chains, each voxel's colour tuple (its colour key in each state) and state bits, every
/// look's rows (a row a state a tuple).
fn build(species: Species, straw: u32, thins: bool, sides: &[Option<&Cells>], world_voxel_m: f64, emission: bool) -> Result<Built> {
    ensure!(!sides.is_empty() && sides.len() <= STATES, "a model of {} states", sides.len());
    let states = sides.len();
    let first = sides.iter().flatten().next().copied().context("a model of nothing")?;
    for c in sides.iter().flatten() {
        ensure!(c.per_world == first.per_world && c.voxel_m == first.voxel_m, "a change between models of two grids");
    }
    let per = first.per_world.max(1);
    let levels = (u32::from(per).ilog2() + 1) as usize;
    // The colour keys of every side, one list.
    let mut cks: Vec<Ck> = Vec::new();
    let mut ck_of: FxHashMap<Ck, u16> = FxHashMap::default();
    let mut key = |ck: Ck| -> u16 {
        *ck_of.entry(ck).or_insert_with(|| {
            cks.push(ck);
            (cks.len() - 1) as u16
        })
    };
    let chains: Vec<Option<Chain>> = sides
        .iter()
        .map(|c| {
            c.map(|c| {
                let list: Vec<_> = c.cells.iter().map(|&(p, ck, thin)| (p, key(ck), thin)).collect();
                chain(list.into_iter(), levels)
            })
        })
        .collect();
    ensure!(cks.len() < 4095, "{} colour keys", cks.len());
    // The colour tuples: a key (or none) a state; a plain model's are its keys.
    type Tuple = [Option<u16>; STATES];
    let mut tuples: Vec<Tuple> = Vec::new();
    let mut tuple_of: FxHashMap<Tuple, u16> = FxHashMap::default();
    if states == 1 {
        for k in 0..cks.len() as u16 {
            let mut t: Tuple = [None; STATES];
            t[0] = Some(k);
            tuple_of.insert(t, k);
            tuples.push(t);
        }
    }
    let unit = (f64::from(first.voxel_m) * f64::from(per) / world_voxel_m) as f32;
    // Only here does every level's block coincide exactly with a fineGrowScale
    // hash cell. Multiple shapes retain their original, fill-independent quads.
    let merge_thinning = states == 1 && thins && per.is_power_of_two() && unit == 1.0;
    let anchor = [-0.5f32, 0.0, -0.5];
    let mut out = Vec::with_capacity(levels);
    for k in 0..levels {
        let grids: Vec<Option<(&Grid, &Vec<bool>)>> = chains.iter().map(|c| c.as_ref().map(|c| (&c.grids[k], &c.drawn[k]))).collect();
        let boxes: Vec<_> = grids.iter().flatten().filter(|g| !g.0.cover.is_empty()).map(|g| (g.0.min, g.0.dims)).collect();
        let size = (1u32 << k) as f32 / f32::from(per) * unit;
        let Some(lo) = (0..3).map(|ax| boxes.iter().map(|b| b.0[ax]).min()).collect::<Option<Vec<_>>>() else {
            out.push(Level { size, origin: [0.0; 3], dims: [0; 3], voxels: 0, faces: Vec::new(), skin: Vec::new(), quads: Vec::new() });
            continue;
        };
        let hi: Vec<i32> = (0..3).map(|ax| boxes.iter().map(|b| b.0[ax] + b.1[ax] as i32).max().unwrap_or(0)).collect();
        let dims = [0, 1, 2].map(|ax| (hi[ax] - lo[ax]) as u32);
        let n = dims.iter().map(|&d| d as usize).product();
        let mut g = Grid { min: [lo[0], lo[1], lo[2]], dims, cover: vec![0.0; n], colour: vec![0; n], bone: vec![0; n] };
        let mut drawn = vec![false; n];
        let mut mask = vec![0u8; n];
        let at = |side: Option<(&Grid, &Vec<bool>)>, p: [i32; 3]| side.and_then(|(sg, sd)| sg.index(p).filter(|&j| sd[j]).map(|j| (sg.colour[j], sg.bone[j])));
        for i in 0..n {
            let p = g.voxel(i);
            let mut tuple: Tuple = [None; STATES];
            let mut bits = 0u8;
            let mut bone = None;
            for (s, side) in grids.iter().enumerate() {
                if let Some(v) = at(*side, p) {
                    tuple[s] = Some(v.0);
                    bits |= 1 << s;
                    bone = Some(v.1);
                }
            }
            if bits == 0 {
                continue;
            }
            // The last state's bit repeated up to [`STATES`]: a voxel every state holds reads
            // [`ALL_STATES`].
            if bits >> (states - 1) & 1 == 1 {
                bits |= ALL_STATES & !((1 << states) - 1);
            }
            let next = tuples.len() as u16;
            let index = *tuple_of.entry(tuple).or_insert(next);
            if index == next {
                tuples.push(tuple);
            }
            drawn[i] = true;
            g.cover[i] = 1.0;
            g.colour[i] = index;
            g.bone[i] = bone.unwrap_or(0);
            mask[i] = bits;
        }
        ensure!(tuples.len() < 4096, "{} colour tuples", tuples.len());
        let faces = faces(&g, &drawn, &mask, thins, k as u32, per)?;
        let origin = [0, 1, 2].map(|ax| (anchor[ax] + lo[ax] as f32 * (1u32 << k) as f32 / f32::from(per)) * unit);
        let mut level = Level { size, origin, dims, voxels: drawn.iter().filter(|&&d| d).count(), faces, skin: Vec::new(), quads: Vec::new() };
        level.sort_by_direction();
        // Keep each quad in one world voxel, side faces at one sway height.
        level.merge_quads(u32::from(per) >> k, g.min, |w| merge_key(w, merge_thinning));
        out.push(level);
    }
    // Every look's rows: each tuple's colour in each state (a state without the voxel takes the
    // nearest state's that has it, earlier first).
    let looks = Looks::of(species, straw);
    let colours: Vec<Vec<Colour>> = (0..looks.count()).map(|b| cks.iter().map(|&ck| colour_of(species, ck, &looks, b, straw, emission)).collect()).collect();
    let mut palette = Vec::with_capacity(looks.count() * tuples.len() * states);
    for row in &colours {
        for t in &tuples {
            for s in 0..states {
                let ck = t[s].or_else(|| t[..s].iter().rev().flatten().next().copied()).or_else(|| t[s..states].iter().flatten().next().copied()).unwrap_or(0);
                palette.push(row[usize::from(ck)]);
            }
        }
    }
    // Its sphere and top (every level's boxes), and the ranks' top and reach (the finest
    // voxels' middles of every side).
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
    for c in sides.iter().flatten() {
        for &(p, _, _) in &c.cells {
            let m = p.map(|v| (v as f32 + 0.5) * fine);
            top = top.max(m[1] * unit);
            reach = reach.max(((m[0] - 0.5).powi(2) + (m[2] - 0.5).powi(2)).sqrt() * unit);
        }
    }
    let name = format!("{}{}", species.name(), if states == 1 { "" } else { " change" });
    Ok(Built {
        model: Model { name, finest: fine * unit, rigged: false, levels: out.into(), palette, centre, radius, top: model_top },
        tuples: tuples.len(),
        states,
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
    /// `[light] colour_fade_s`: a change's look fades in over it, and (FINE-GLOW) its glow
    /// comes on over it, as the stand's coarse cells blend their colours and glow.
    pub colour_fade_s: f32,
    pub centre_out: bool,
    /// FINE-PLANTS-2: seconds a stand's hand-over between its coarse cells and its fine model
    /// takes (the fine pass's change of level, `LodLook::fade_s`).
    pub hand_s: f32,
}

impl Timing {
    /// The pass's timing: the voxels' moments spread over the fade less one voxel's grow.
    pub fn pass(&self) -> cubarium_gpu::wgpu_backend::render_core::PlantTiming {
        cubarium_gpu::wgpu_backend::render_core::PlantTiming {
            window: (self.fade_s - self.grow_s).max(0.0),
            grow_s: self.grow_s.max(0.0),
            jitter: self.jitter,
            centre_out: self.centre_out,
            glow_fade_s: self.colour_fade_s.max(0.0),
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

/// **FINE-PLANTS-4: a state of a stand's change chain**: what it shows (`None`: nothing) and
/// when the change into it began (the chain's first: long since).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Link {
    drawn: Option<Drawn>,
    t0: f64,
}

const NO_LINK: Link = Link { drawn: None, t0: f64::NEG_INFINITY };

/// **A stand drawn fine** (FINE-PLANTS-4): its **change chain**, oldest first: the first state
/// stands, and each later one is a change begun at its `t0` and layered over the ones before
/// (`rcore_fine.wgsl`'s `fineGrowScale`), so a change that comes while others play aims at the
/// stand's current state and takes each voxel from where it is. A state leaves the chain's front
/// once the change after it is over (its voxels and colours no longer show anything of it).
#[derive(Clone, Copy, Debug)]
struct Track {
    links: [Link; STATES],
    n: usize,
    /// The newest state the stand wants and its chain does not hold yet (it joins once there is
    /// room and its model is in a slot).
    pending: Option<Option<Drawn>>,
    /// The chain model asked for a pending state, and that state (it joins when its model is
    /// built, if no newer one's is by then).
    asked: Option<(Key, Option<Drawn>)>,
    /// FINE-PLANTS-8: the state it wants that cannot be drawn fine (its model cannot be built,
    /// or a gone stand's leaving model has no slot): the stand hands back to its coarse cells
    /// and is let go once the hand-over is done.
    stuck: Option<Option<Drawn>>,
    place: crate::sink::gpu::voxel::PlantSlot,
    /// FINE-PLANTS-2: its hand-over from or to its coarse cells.
    hand: Hand,
}

/// **FINE-PLANTS-2: a stand's hand-over between its coarse cells and its fine model**: its
/// share drawn fine eases from `from` to `to` (0 coarse alone, 1 fine alone) over
/// [`Timing::hand_s`] from `t0`, as a change of level cross-fades.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hand {
    from: f32,
    to: f32,
    t0: f64,
}

impl Hand {
    const WHOLE: Hand = Hand { from: 1.0, to: 1.0, t0: f64::NEG_INFINITY };

    fn at(&self, now: f64, s: f32) -> f32 {
        let t = if s > 0.0 { ((now - self.t0) / f64::from(s)).clamp(0.0, 1.0) as f32 } else { 1.0 };
        self.from + (self.to - self.from) * t * t * (3.0 - 2.0 * t)
    }

    /// Toward `to` from where it is at `now`.
    fn toward(&self, to: f32, now: f64, s: f32) -> Hand {
        if self.to == to { *self } else { Hand { from: self.at(now, s), to, t0: now } }
    }
}

impl Track {
    fn new(links: &[Link], place: crate::sink::gpu::voxel::PlantSlot, hand: Hand) -> Track {
        let mut all = [NO_LINK; STATES];
        all[..links.len()].copy_from_slice(links);
        Track { links: all, n: links.len(), pending: None, asked: None, stuck: None, place, hand }
    }

    fn chain(&self) -> &[Link] {
        &self.links[..self.n]
    }

    /// What its newest state shows.
    fn last(&self) -> Option<Drawn> {
        self.links[self.n - 1].drawn
    }

    /// The model its chain draws, with `extra` joined at its end (`None`: nothing to draw).
    fn key_with(&self, extra: Option<Option<Drawn>>) -> Option<(Key, [u8; STATES])> {
        if self.n == 1 && extra.is_none() {
            return self.links[0].drawn.map(|d| (Key::One(d.req), [0; STATES]));
        }
        let mut reqs: [Option<Req>; STATES] = [None; STATES];
        let mut n = 0;
        for l in self.chain().iter().map(|l| l.drawn).chain(extra) {
            if n == STATES {
                return None;
            }
            reqs[n] = l.map(|d| d.req);
            n += 1;
        }
        Key::of(&reqs[..n])
    }

    fn key(&self) -> Option<Key> {
        self.key_with(None).map(|k| k.0)
    }

    /// The states whose change is over by `now` leave the chain's front, but for its newest.
    fn expire(&mut self, now: f64, landed: f64) {
        while self.n > 1 && now - self.links[1].t0 >= landed {
            self.links.copy_within(1..self.n, 0);
            self.n -= 1;
            self.links[self.n] = NO_LINK;
        }
    }

    /// `to` joins its chain, its change beginning at `t0`.
    fn join(&mut self, to: Option<Drawn>, t0: f64) {
        self.links[self.n] = Link { drawn: to, t0 };
        self.n += 1;
        if self.pending == Some(to) {
            self.pending = None;
        }
        self.asked = None;
        self.stuck = None;
    }

    /// FINE-PLANTS-8: whether its hand-back to its coarse cells is done (it is let go).
    fn handed_back(&self, now: f64, hand_s: f32) -> bool {
        self.hand.to == 0.0 && now - self.hand.t0 >= f64::from(hand_s)
    }

    /// Whether it shows nothing and nothing is under way (a stand gone that has shrunk out).
    fn spent(&self, now: f64, landed: f64) -> bool {
        self.last().is_none() && (self.n == 1 || now - self.links[self.n - 1].t0 >= landed) && self.pending.is_none_or(|p| p.is_none())
    }
}

enum State {
    Pending,
    // Only cached models are immutable. Keep the full size and the frame's
    // charge here so accounting never has to visit their levels again.
    Ready { built: Arc<Built>, bytes: usize, charged: usize },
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
    /// FINE-PLANTS-2: the bytes of the models slotted this frame (put on the device by
    /// [`FinePlants::puts`]); the first list's models built on every core before it was drawn,
    /// and how long that took.
    pub put_bytes: usize,
    pub first_built: usize,
    pub first_build_ms: f64,
    /// QUAD-MERGE-2: stands on their way to being drawn as they ask: near ones whose model is
    /// being built or waits for a frame's put budget, ones whose next state's model is on its
    /// way, and ones handing over to or back from their coarse cells. While any is, the
    /// presenter keeps drawing (a still camera on a paused world included), so they arrive.
    pub arriving: usize,
}

type Builder = Arc<dyn Fn(&Key) -> Result<Built> + Send + Sync>;

/// One small record per published plant, in list order. A model waiting to
/// build keeps its birth clock even off camera. A plant handing back still
/// has a track, but no longer gets the near test's hysteresis.
#[derive(Clone, Copy)]
enum Sighting {
    Coarse,
    Born(f64),
    Tracked { fine: bool },
    /// A single state, no work pending, still in the same place. Its hand-over
    /// can keep playing from this time without touching the track.
    Settled(f64),
}

impl Sighting {
    fn recheck(self) -> Self {
        if matches!(self, Self::Settled(_)) { Self::Tracked { fine: true } } else { self }
    }
}

/// The part of a plant instance that survives from picture to picture.
/// A live chain pins its slot. Rebuild this record when it changes, and
/// evaluate clocks, lighting and the pass's current settings at draw time.
struct Prepared {
    slot: usize,
    root: [f32; 3],
    plant: Option<u32>,
    top: f32,
    species: Species,
    hand: Hand,
    starts: [f64; STATES],
    morph: PlantMorph,
}

/// FINE-ROWS: the next row revision ([`PlantMorph::rev`]), shared by every plant list in the
/// process so a revision never names two contents, even across a world loaded again.
static NEXT_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// FINE-ROWS: whether two prepared draws give the same settled row (`PlantMorph::rev`'s
/// promise), bit for bit. Every field is named, so a new one must be placed here.
fn same_row(a: &Prepared, b: &Prepared) -> bool {
    let Prepared { slot, root, plant, top, species: _, hand: _, starts: _, morph } = a;
    let PlantMorph { states, count, stride, thins, id, top: morph_top, radius, glow, haze, handover, rev: _ } = morph;
    let bits = |x: &[f32], y: &[f32]| x.iter().map(|v| v.to_bits()).eq(y.iter().map(|v| v.to_bits()));
    let state = |x: &MorphState, y: &MorphState| {
        let MorphState { look, weight, model_state, fill, since } = x;
        *look == y.look && bits(&[*weight, *since], &[y.weight, y.since]) && *model_state == y.model_state && *fill == y.fill
    };
    let m = &b.morph;
    *slot == b.slot && bits(root, &b.root) && *plant == b.plant && bits(&[*top], &[b.top])
        && states.iter().zip(&m.states).all(|(x, y)| state(x, y))
        && (*count, *stride, *thins, *id) == (m.count, m.stride, m.thins, m.id)
        && bits(&[*morph_top, *radius, *glow, *haze, *handover], &[m.top, m.radius, m.glow, m.haze, m.handover])
}

fn draw_order(id: u64) -> (u64, u64) {
    ((1 << 63) | id, id)
}

/// The encoder owns the publication and observe keeps the rows it stepped.
/// Remember their identities without keeping either vector alive.
struct FilteredFeed {
    source: Weak<Vec<PlantSlot>>,
    loaded: [bool; Species::COUNT],
    rows: Weak<Vec<PlantSlot>>,
}

/// A tentative match, valid for one pair of filtered lists. Camera-only
/// steps can change the old rows' hold flags even with the same list.
pub(crate) struct PlantMatches {
    previous: Arc<Vec<PlantSlot>>,
    frame: u64,
    list: Arc<Vec<PlantSlot>>,
    next: Vec<Sighting>,
    unmatched: Vec<usize>,
    departed: Vec<u64>,
}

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
    /// A new pass contains only placeholders, even if no plants are visible yet.
    reset_pending: bool,
    /// Refused slots and their next retry frame. The device still has the old model.
    refused: FxHashMap<usize, u64>,
    /// FINE-PLANTS-3: slots let go since the last [`Self::puts`] (their room given back on the
    /// device by putting nothing there).
    emptied: Vec<usize>,
    stands: FxHashMap<u64, Track>,
    /// Tracks missing from the observed list. Give them what's left of the
    /// upload budget after the living stands, in stable stand ID order.
    departed: BTreeSet<u64>,
    draws: BTreeMap<(u64, u64), Prepared>,
    filtered: Option<FilteredFeed>,
    list: Arc<Vec<PlantSlot>>,
    known: Vec<Sighting>,
    /// How many stands currently draw each chain, including those handing back.
    users: FxHashMap<Key, usize>,
    /// The first candidate slot still to try this frame. Slots only fill during a step.
    next_free: usize,
    next_idle: usize,
    first: bool,
    frame: u64,
    cache_bytes: usize,
    timing: Timing,
    said: FxHashSet<Key>,
    /// FINE-PLANTS-2: the bytes of models a frame may slot (and so put), what is left of them
    /// this frame and how many it slotted; whether this frame slots without a limit (the first
    /// list's).
    put_budget: usize,
    put_left: usize,
    put_count: usize,
    put_any: bool,
    /// FINE-PLANTS-2: seconds the first list may build on every core before it is drawn.
    first_build_s: f64,
    first_built: usize,
    first_build_ms: f64,
    /// GLOW-HAZE: each species' glow strength in the bloom ([`glow_haze_of`]; 1 unlisted).
    haze: [f32; Species::COUNT],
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
            reset_pending: false,
            refused: FxHashMap::default(),
            emptied: Vec::new(),
            stands: FxHashMap::default(),
            departed: BTreeSet::new(),
            draws: BTreeMap::new(),
            filtered: None,
            list: Arc::default(),
            known: Vec::new(),
            users: FxHashMap::default(),
            next_free: 0,
            next_idle: 0,
            first: true,
            frame: 0,
            cache_bytes: cache_mb << 20,
            timing,
            said: FxHashSet::default(),
            put_budget: usize::MAX,
            put_left: usize::MAX,
            put_count: 0,
            put_any: false,
            first_build_s: 0.0,
            first_built: 0,
            first_build_ms: 0.0,
            haze: [1.0; Species::COUNT],
            stats: Stats::default(),
        }
    }

    /// FINE-PLANTS-2: `put_bytes` of models slotted a frame (at least one), and `first_build_s`
    /// seconds the first list's models may build on every core before it is drawn.
    pub fn set_budget(&mut self, put_bytes: usize, first_build_s: f64) {
        self.put_budget = put_bytes;
        self.first_build_s = first_build_s.max(0.0);
    }

    /// GLOW-HAZE: each species' glow strength in the bloom ([`glow_haze_of`]): the bloom takes
    /// its stands' glow times it, their faces drawn as before (a species not listed: 1).
    pub fn set_glow_haze(&mut self, haze: FxHashMap<Species, f32>) {
        self.haze.fill(1.0);
        for (species, amount) in haze {
            self.haze[species.index()] = amount;
        }
    }

    /// FINE-PLANTS-2: the first list's plain models, built now on every core (until
    /// [`Self::set_budget`]'s seconds run out; the rest are built off the frame), so the
    /// stands it shows are fine from their first frame.
    fn build_first(&mut self, list: &[crate::sink::gpu::voxel::PlantSlot]) {
        use rayon::prelude::*;
        if self.first_build_s <= 0.0 || self.threads == 0 {
            return;
        }
        let keys: FxHashSet<Key> = list.iter().filter_map(|s| s.fine).map(|d| Key::One(Req::of(&d))).filter(|k| !self.models.contains_key(k)).collect();
        let keys: Vec<Key> = keys.into_iter().collect();
        let at = std::time::Instant::now();
        let limit = std::time::Duration::from_secs_f64(self.first_build_s);
        let builder = self.builder.clone();
        let built: Vec<(Key, Result<Built>)> =
            keys.into_par_iter().filter_map(|k| (at.elapsed() < limit).then(|| (k, builder(&k)))).collect();
        self.first_built = built.iter().filter(|b| b.1.is_ok()).count();
        self.first_build_ms = at.elapsed().as_secs_f64() * 1e3;
        for (key, b) in built {
            self.landed(key, b);
        }
    }

    /// PLANT-CAP: whether stand `stand` is drawn fine now (handing over to its fine model or
    /// there; not one handing back), as [`Self::step`]'s `near` is told.
    pub fn fine_now(&self, stand: u64) -> bool {
        self.stands.get(&stand).is_some_and(|t| t.hand.to >= 1.0)
    }

    /// Camera motion changes admission each picture, but which stands have
    /// fine models depends only on the immutable feed and the loaded species.
    pub(crate) fn filter_feed(&mut self, fed: &Arc<Vec<PlantSlot>>, species: &[Species]) -> Arc<Vec<PlantSlot>> {
        let mut loaded = [false; Species::COUNT];
        for sp in species {
            loaded[sp.index()] = true;
        }
        let source = Arc::downgrade(fed);
        if let Some(last) = &self.filtered
            && last.source.ptr_eq(&source) && last.loaded == loaded
            && let Some(rows) = last.rows.upgrade()
        {
            return rows;
        }
        let draws = |s: &PlantSlot| s.fine.is_some_and(|d| loaded[d.shape.species.index()]);
        let rows = if fed.iter().all(draws) {
            Arc::clone(fed)
        } else {
            Arc::new(fed.iter().copied().filter(draws).collect())
        };
        self.filtered = Some(FilteredFeed { source, loaded, rows: Arc::downgrade(&rows) });
        rows
    }

    pub(crate) fn needs_match(&self, list: &Arc<Vec<PlantSlot>>) -> bool {
        !self.list.is_empty() && !Arc::ptr_eq(list, &self.list)
    }

    /// Match a new publication to the last picture actually stepped, even if
    /// intermediate packets were skipped. The encoder normally lists plants
    /// in site order. Compare roots only to find matching runs. Stand IDs
    /// alone carry history across moves, shared roots and recycled slots.
    pub(crate) fn match_rows(&self, list: &Arc<Vec<PlantSlot>>) -> PlantMatches {
        let mut next = Vec::with_capacity(list.len());
        let mut moved = FxHashMap::default();
        let mut unmatched = Vec::new();
        let mut old = self.list.iter().zip(&self.known).filter(|(s, _)| s.fine.is_some()).peekable();
        for (row, s) in list.iter().enumerate() {
            if s.fine.is_none() {
                next.push(Sighting::Coarse);
                continue;
            }
            while let Some((prev, seen)) = old.next_if(|(p, _)| p.stand != s.stand && p.root < s.root) {
                moved.insert(prev.stand, seen.recheck());
            }
            if let Some((prev, seen)) = old.next_if(|(p, _)| p.stand == s.stand) {
                // A deletion can shift the entire tail without changing
                // a draw. Compare the actual stand, including its tip slot.
                next.push(if matches!(seen, Sighting::Settled(_)) && prev != s {
                    seen.recheck()
                } else {
                    *seen
                });
            } else {
                unmatched.push(row);
                next.push(Sighting::Coarse);
            }
        }
        if !unmatched.is_empty() {
            moved.extend(old.by_ref().map(|(s, &seen)| (s.stand, seen.recheck())));
            unmatched.retain(|&row| {
                let Some(seen) = moved.remove(&list[row].stand) else { return true };
                next[row] = seen;
                false
            });
        }
        // Only unmatched tracks disappear. Include any trailing rows,
        // even when there were no new rows to reconcile (or none at all).
        let mut departed = Vec::new();
        for (id, seen) in moved.into_iter().chain(old.map(|(s, &seen)| (s.stand, seen))) {
            if matches!(seen, Sighting::Tracked { .. } | Sighting::Settled(_)) {
                departed.push(id);
            }
        }
        PlantMatches { previous: self.list.clone(), frame: self.frame, list: list.clone(), next, unmatched, departed }
    }

    pub(crate) fn observe(&mut self, list: &Arc<Vec<PlantSlot>>, now: f64) {
        self.observe_matched(list, now, None);
    }

    /// Only the actual plant picture can start a birth clock, reclaim a
    /// disappearing track or mark a departure. A discarded scan does none.
    pub(crate) fn observe_matched(&mut self, list: &Arc<Vec<PlantSlot>>, now: f64, matched: Option<Box<PlantMatches>>) {
        if Arc::ptr_eq(list, &self.list) {
            return;
        }
        let matched = (!self.list.is_empty()).then(|| {
            matched.filter(|m| m.frame == self.frame && Arc::ptr_eq(&m.previous, &self.list) && Arc::ptr_eq(&m.list, list))
                .map_or_else(|| self.match_rows(list), |m| *m)
        });
        let mut first_sighting = |s: &PlantSlot| {
            if self.first || s.fine.is_none() {
                Sighting::Coarse
            } else if self.departed.remove(&s.stand) {
                // Back before its disappearance finished playing.
                Sighting::Tracked { fine: self.stands[&s.stand].hand.to >= 1.0 }
            } else {
                Sighting::Born(now)
            }
        };
        if let Some(mut matched) = matched {
            for row in matched.unmatched {
                matched.next[row] = first_sighting(&list[row]);
            }
            self.departed.extend(matched.departed);
            self.known = matched.next;
        } else {
            self.known = list.iter().map(first_sighting).collect();
        }
        self.list = Arc::clone(list);
    }

    /// The presenter's helpers read hysteresis in the same order as the list.
    pub(crate) fn fine_lookup(&self) -> impl Fn(usize) -> bool + Sync + '_ {
        let known = &self.known;
        move |row| matches!(known[row], Sighting::Tracked { fine: true } | Sighting::Settled(_))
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
            Ok(b) => {
                let (bytes, charged) = b.byte_costs();
                State::Ready { built: Arc::new(b), bytes, charged }
            }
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
                let State::Ready { charged, .. } = e.state else { return None };
                if let Some(s) = e.slot {
                    return Some(s);
                }
                // FINE-PLANTS-2: past the frame's put budget (after one), it waits a frame.
                if !self.put_any && self.put_count > 0 && charged > self.put_left {
                    return None;
                }
            }
        }
        // let_go emptied every unused slot last frame, so the remaining idle
        // slots have identical age. Keep the same first-empty, then first-idle order.
        let free = loop {
            if self.next_free < self.slots.len() {
                let i = self.next_free;
                self.next_free += 1;
                if self.slots[i].is_none() {
                    break i;
                }
            } else if self.next_idle < self.slots.len() {
                let i = self.next_idle;
                self.next_idle += 1;
                if self.slots[i].as_ref().and_then(|k| self.models.get(k)).is_none_or(|e| e.used < frame) {
                    break i;
                }
            } else {
                return None;
            }
        };
        self.put_in(free, key);
        Some(free)
    }

    /// Built model `key` into slot `free` (what it held let go), counted against the frame's
    /// put budget and owed to the device.
    fn put_in(&mut self, free: usize, key: Key) {
        if let Some(old) = self.slots[free].take()
            && let Some(e) = self.models.get_mut(&old)
        {
            e.slot = None;
        }
        self.refused.remove(&free);
        self.slots[free] = Some(key);
        let frame = self.frame;
        let e = self.models.get_mut(&key).expect("asked");
        e.slot = Some(free);
        e.used = frame;
        if let State::Ready { bytes, charged, .. } = e.state {
            self.put_left = self.put_left.saturating_sub(charged);
            self.stats.put_bytes += bytes;
        }
        self.put_count += 1;
        if !self.owed.contains(&free) {
            self.owed.push(free);
        }
    }

    /// **FINE-PLANTS-8: a stand's next model in its own slot**: when every slot is in use, the
    /// built model `key` its chain moves to takes the slot of the model it draws now, if no other
    /// stand draws that one (within the frame's put budget). So a stand never waits on a full
    /// set of slots for its own next change (a stand gone shrinks out in the slot it held).
    fn own_slot(&mut self, t: &Track, key: Key) -> Option<usize> {
        let State::Ready { charged, .. } = self.models.get(&key)?.state else { return None };
        if !self.put_any && self.put_count > 0 && charged > self.put_left {
            return None;
        }
        let cur = t.key()?;
        if cur == key || self.users.get(&cur) != Some(&1) {
            return None;
        }
        let s = self.models.get(&cur)?.slot?;
        self.put_in(s, key);
        Some(s)
    }

    /// Transfer a stand's claim when it joins, leaves or changes shape. A change
    /// of look often keeps exactly the same model.
    fn transfer(&mut self, before: Option<Key>, after: Option<Key>) {
        if before == after {
            return;
        }
        if let Some(key) = before {
            let count = self.users.get_mut(&key).expect("a stand holds this model");
            *count -= 1;
            if *count == 0 {
                self.users.remove(&key);
            }
        }
        if let Some(key) = after {
            *self.users.entry(key).or_default() += 1;
        }
    }

    /// **One frame's step**: `list` the fine stands this frame (each with what it draws), `now`
    /// the frame clock. FINE-PLANTS-4: each stand's change chain moves on ([`Self::advance`]):
    /// a newer state joins as soon as its model is in a slot (a newer one replaces any still
    /// waiting), the states whose change is over leave; a stand gone shrinks out; a stand first
    /// seen after the first list grows in.
    ///
    /// FINE-PLANTS-2: `near` says whether a stand shows a level finer than the world's voxel
    /// (its second argument: whether it is drawn fine now, for the hysteresis). Only those are
    /// drawn fine: a stand that comes near hands over from its coarse cells (from the first list
    /// on, which is fine at once), one that goes far hands back and is let go; a far stand has
    /// no model, slot or instance.
    pub fn step(&mut self, list: &[crate::sink::gpu::voxel::PlantSlot], now: f64, near: &dyn Fn(&crate::sink::gpu::voxel::PlantSlot, bool) -> bool) {
        let nears: Vec<_> = list.iter().map(|s| s.fine.is_some() && near(s, self.fine_now(s.stand))).collect();
        self.step_selected(list, now, &nears);
    }

    pub(crate) fn step_selected(&mut self, list: &[PlantSlot], now: f64, nears: &[bool]) {
        self.observe(&Arc::new(list.to_vec()), now);
        self.step_observed(now, nears);
    }

    /// Step the observed list in admission order. Only selected plants and
    /// active tracks need to visit the model table.
    pub(crate) fn step_observed(&mut self, now: f64, nears: &[bool]) {
        let list = Arc::clone(&self.list);
        debug_assert_eq!(list.len(), nears.len());
        self.frame += 1;
        self.poll();
        let hand_s = self.timing.hand_s;
        self.put_any = self.first && !list.is_empty();
        if self.put_any {
            let near_list: Vec<_> = list.iter().zip(nears).filter(|x| *x.1).map(|x| *x.0).collect();
            self.build_first(&near_list);
        }
        self.stats = Stats {
            first_built: self.first_built,
            first_build_ms: self.first_build_ms,
            ..Stats::default()
        };
        let mut pending = Vec::new();
        self.put_left = self.put_budget;
        self.put_count = 0;
        self.next_free = 0;
        self.next_idle = 0;
        let landed = self.timing.landed();

        // Every live chain keeps its model until its replacement has a slot.
        // Protect each shared slot once before admission can reuse an idle one.
        let mut stands = std::mem::take(&mut self.stands);
        for key in self.users.keys() {
            let model = self.models.get_mut(key).expect("live plant model");
            debug_assert!(model.slot.is_some());
            model.used = self.frame;
        }
        for (row, &is_near) in nears.iter().enumerate() {
            let seen = self.known[row];
            if let Sighting::Settled(start) = seen && is_near {
                self.stats.arriving += usize::from(now - start < f64::from(hand_s));
                continue;
            }
            if !is_near && !matches!(seen, Sighting::Tracked { .. } | Sighting::Settled(_)) {
                continue;
            }
            let s = &list[row];
            let Some(d) = s.fine else { continue };
            if let Some(t) = stands.get_mut(&s.stand) {
                let hand = t.hand;
                let moved = t.place != *s;
                t.place = *s;
                if !is_near {
                    t.hand = t.hand.toward(0.0, now, hand_s);
                }
                let changed = self.advance(t, Some(Drawn::of(&d)), now);
                if is_near {
                    // A model that failed to build hands back to the coarse cells.
                    let to = if t.stuck.is_some() { 0.0 } else { 1.0 };
                    t.hand = t.hand.toward(to, now, hand_s);
                }
                if t.handed_back(now, hand_s) {
                    self.transfer(t.key(), None);
                    self.draws.remove(&draw_order(s.stand));
                    stands.remove(&s.stand);
                    self.known[row] = Sighting::Coarse;
                } else {
                    if moved || changed || hand != t.hand {
                        self.prepare(t);
                    }
                    self.known[row] = self.count_track(t, now, &mut pending);
                }
            } else if is_near {
                let hand = if self.put_any { Hand::WHOLE } else { Hand { from: 0.0, to: 1.0, t0: now } };
                let target = Some(Drawn::of(&d));
                let t = match seen {
                    Sighting::Born(t0) if now - t0 < landed => Track::new(&[NO_LINK, Link { drawn: target, t0 }], *s, hand),
                    _ => Track::new(&[Link { drawn: target, t0: f64::NEG_INFINITY }], *s, hand),
                };
                let key = t.key().expect("a new stand has its target");
                if self.want(key).is_some() {
                    self.transfer(None, Some(key));
                    self.prepare(&t);
                    self.known[row] = self.count_track(&t, now, &mut pending);
                    stands.insert(s.stand, t);
                } else {
                    self.stats.waiting += 1;
                    if self.on_its_way(&key) {
                        self.stats.arriving += 1;
                    }
                }
            }
        }
        self.first &= list.is_empty();
        // A stand gone shrinks out. If that model failed or lacked a slot it
        // hands back instead, so it still leaves within the fade.
        if !self.departed.is_empty() {
            let mut departed = std::mem::take(&mut self.departed);
            departed.retain(|&id| {
                let t = stands.get_mut(&id).expect("a disappearing plant has a track");
                // The feed can give the old tip and pick slot to a new stand
                // immediately. Finish the fade without reading that slot. A
                // reappearance (even at the old address) must bind it again.
                let unbound = t.place.fine.take().is_some();
                let hand = t.hand;
                let changed = self.advance(t, None, now);
                if t.stuck.is_some() {
                    t.hand = t.hand.toward(0.0, now, hand_s);
                }
                if t.spent(now, landed) || t.handed_back(now, hand_s) {
                    self.transfer(t.key(), None);
                    self.draws.remove(&draw_order(id));
                    stands.remove(&id);
                    return false;
                }
                if unbound || changed || hand != t.hand {
                    self.prepare(t);
                }
                self.count_track(t, now, &mut pending);
                true
            });
            self.departed = departed;
        }
        self.stands = stands;
        debug_assert_eq!(self.stands.len(), self.draws.len());
        self.stats.drawn = self.stands.len();
        self.finish_models();
        // Pending chains depend on the final put budget and the surviving cache.
        self.stats.arriving += pending.iter().filter(|k| self.on_its_way(k)).count();
    }

    fn count_track(&mut self, t: &Track, now: f64, pending: &mut Vec<Key>) -> Sighting {
        self.stats.changing += usize::from(t.n > 1);
        let start = if t.hand.from != t.hand.to { t.hand.t0 } else { f64::NEG_INFINITY };
        if now - start < f64::from(self.timing.hand_s) {
            self.stats.arriving += 1;
        } else if let Some((k, _)) = t.pending.and_then(|p| t.key_with(Some(p))) {
            pending.push(k);
        }
        let fine = t.hand.to >= 1.0;
        if fine && t.n == 1 && t.pending.is_none() && t.stuck.is_none() {
            Sighting::Settled(start)
        } else {
            Sighting::Tracked { fine }
        }
    }

    /// **QUAD-MERGE-2: whether model `key`, just found not in a slot, is on its way**: being
    /// built, or built and waiting for a later frame's put budget. Not one that cannot be built,
    /// nor one that found no slot free (it waits on other stands letting theirs go, not on time).
    fn on_its_way(&self, key: &Key) -> bool {
        match self.models.get(key).map(|e| &e.state) {
            Some(State::Pending) => true,
            Some(State::Ready { charged, .. }) => !self.put_any && self.put_count > 0 && *charged > self.put_left,
            _ => false,
        }
    }

    /// Whether model `key` is built (or failed): `Some(true)` built, `Some(false)` failed,
    /// `None` being built or never asked.
    fn built(&self, key: &Key) -> Option<bool> {
        match self.models.get(key)?.state {
            State::Ready { .. } => Some(true),
            State::Failed => Some(false),
            State::Pending => None,
        }
    }

    /// **FINE-PLANTS-4: a stand's chain moves on** toward `want` (what it shows now; `None`:
    /// gone): the states whose change is over leave its front; a state it does not hold yet
    /// becomes its pending one (replacing any older) and joins, its change beginning now, once
    /// the chain has room and the model of the chain with it is in a slot (FINE-PLANTS-8: when
    /// every slot is in use, the slot of the model it draws now, if it alone draws that). A full
    /// chain waits for its oldest change to end; the last free place waits a third of a change's
    /// length after the newest began, so changes that come faster than that share the chain's
    /// places rather than filling it (they join at most a third of a change late). One chain
    /// model is built for a stand at a time.
    ///
    /// FINE-PLANTS-8: only the state the stand wants now ever joins: a model asked for an older
    /// one that lands after the stand moved on is not used, and the newest is asked for then. A
    /// state whose model cannot be built, or (a stand gone) whose built model gets no slot, is
    /// [`Track::stuck`]: the stand hands back to its coarse cells rather than show a stale step.
    /// Returns whether the chain being drawn changed.
    fn advance(&mut self, t: &mut Track, want: Option<Drawn>, now: f64) -> bool {
        let landed = self.timing.landed();
        let unchanged = t.last() == want;
        if unchanged {
            t.pending = None;
            t.asked = None;
            t.stuck = None;
            if t.n == 1 || now - t.links[1].t0 < landed {
                return false;
            }
        }
        // Expiring a link can change the model as surely as joining one.
        // Until the shorter model is ready, the old chain still draws the
        // right picture: the finished state's contribution has reached zero.
        // If another change is due, request the combined result directly.
        let mut next = *t;
        next.expire(now, landed);
        if unchanged {
            let key = next.key();
            if key.is_none_or(|k| self.want(k).or_else(|| self.own_slot(t, k)).is_some()) {
                self.transfer(t.key(), key);
                *t = next;
                return true;
            }
            return false;
        }
        if t.stuck != Some(want) {
            t.stuck = None;
        }
        t.pending = Some(want);
        let room = STATES - next.n;
        let gap = landed / (STATES - 1) as f64;
        if room == 0 || (room == 1 && now - next.links[next.n - 1].t0 < gap) {
            return false;
        }
        let Some((newest, _)) = next.key_with(Some(want)) else { return false };
        if self.built(&newest).is_none()
            && let Some((k, _)) = t.asked
        {
            if self.built(&k).is_none() && self.models.contains_key(&k) {
                // Still building: the stand waits for it.
                let _ = self.want(k);
                return false;
            }
            // Landed (or let go): an older state's is not used; the newest is asked for.
            t.asked = None;
        }
        if self.want(newest).or_else(|| self.own_slot(t, newest)).is_some() {
            self.transfer(t.key(), Some(newest));
            next.pending = None;
            next.join(want, now);
            *t = next;
            return true;
        }
        match self.built(&newest) {
            Some(false) => {
                t.stuck = Some(want);
                t.pending = None;
                t.asked = None;
            }
            Some(true) => {
                if want.is_none() {
                    t.stuck = Some(want);
                }
            }
            None => t.asked = Some((newest, want)),
        }
        false
    }

    /// FINE-PLANTS-3: every slot whose model no stand drew this frame is let go, so the
    /// device's model buffers hold only what is drawn (the model stays built in the cache, and
    /// is slotted and put again if a stand asks for it).
    /// Account for all models in the same walk, before evicting any excess.
    fn finish_models(&mut self) {
        for e in self.models.values_mut() {
            if e.used < self.frame && let Some(i) = e.slot.take() {
                self.slots[i] = None;
                self.owed.retain(|&o| o != i);
                self.refused.remove(&i);
                self.emptied.push(i);
            }
            match e.state {
                State::Pending => self.stats.pending += 1,
                State::Failed => self.stats.failed += 1,
                State::Ready { bytes, .. } => {
                    self.stats.built += 1;
                    self.stats.kept_bytes += bytes;
                    if e.slot.is_some() {
                        self.stats.slots += 1;
                        self.stats.slot_bytes += bytes;
                    }
                }
            }
        }
        if self.stats.kept_bytes <= self.cache_bytes || self.stats.built == self.stats.slots {
            return;
        }
        // Evict only unslotted models, longest unused first.
        let mut idle: Vec<_> = self.models.iter().filter_map(|(k, e)| {
            let State::Ready { bytes, .. } = e.state else { return None };
            e.slot.is_none().then(|| (e.used, *k, bytes))
        }).collect();
        idle.sort_by_key(|x| x.0);
        for (_, k, b) in idle {
            if self.stats.kept_bytes <= self.cache_bytes {
                break;
            }
            self.models.remove(&k);
            self.stats.built -= 1;
            self.stats.kept_bytes -= b;
        }
    }

    /// The pass has just replaced all our slots with empty models. The next
    /// plant picture can come much later, after several views outside culling range.
    pub(crate) fn reset_uploads(&mut self) {
        self.reset_pending = true;
    }

    pub(crate) fn waiting_for_room(&self) -> bool {
        !self.refused.is_empty()
    }

    /// The device kept its old allocation. Keep the stand coarse until the
    /// replacement fits. Releasing a slot gives a pending model another chance
    /// immediately. Otherwise stagger retries to avoid copying a full cache each frame.
    pub(crate) fn put_failed(&mut self, slot: usize) {
        if self.slots[slot].is_some() {
            let delay = 32 - (self.frame.wrapping_add(slot as u64) % 32);
            self.refused.insert(slot, self.frame + delay);
        }
    }

    /// The models owed to the pass's plant slots (by slot, from the first plant slot): those
    /// slotted since the last call, or every slotted one (`all`: the pass's list was set again).
    /// FINE-PLANTS-3: a slot let go is owed an empty model (its room given back).
    pub fn puts(&mut self, all: bool) -> Vec<(usize, Model)> {
        let all = std::mem::take(&mut self.reset_pending) || all;
        let emptied = std::mem::take(&mut self.emptied);
        let slots: Vec<usize> = if all {
            self.owed.clear();
            self.refused.clear();
            (0..self.slots.len()).filter(|&i| self.slots[i].is_some()).collect()
        } else {
            let mut slots = std::mem::take(&mut self.owed);
            let scheduled = slots.len();
            self.refused.retain(|&slot, next| {
                if !emptied.is_empty() || *next <= self.frame {
                    slots.push(slot);
                    return false;
                }
                true
            });
            slots[scheduled..].sort_unstable();
            slots
        };
        // A slot let go and taken again this frame is owed its new model only.
        let mut out: Vec<(usize, Model)> = if all {
            Vec::new()
        } else {
            let mut e: Vec<usize> = emptied.into_iter().filter(|&i| self.slots[i].is_none()).collect();
            e.sort_unstable();
            e.dedup();
            e.into_iter().map(|i| (i, empty_model(i))).collect()
        };
        out.extend(slots.into_iter().filter_map(|i| {
            let key = self.slots[i]?;
            match &self.models.get(&key)?.state {
                State::Ready { built, .. } => Some((i, built.model.clone())),
                _ => None,
            }
        }));
        out
    }

    fn prepare(&mut self, t: &Track) {
        let (key, ms) = t.key_with(None).expect("a live track draws a model");
        let e = &self.models[&key];
        let (State::Ready { built: b, .. }, Some(slot)) = (&e.state, e.slot) else { unreachable!("live plant model") };
        let chain = t.chain();
        let mut d = chain.iter().find_map(|l| l.drawn).expect("a live track has a look");
        let mut states = [MorphState::default(); STATES];
        for (k, l) in chain.iter().enumerate() {
            // A state of nothing shows its neighbour's look (no voxel is in it).
            d = l.drawn.unwrap_or(d);
            states[k] = MorphState { look: b.look_row(d.look, d.accent), model_state: ms[k], fill: d.fill, ..MorphState::default() };
        }
        states[0].since = 1.0e6;
        states[0].weight = 1.0;
        let p = t.place;
        let mut next = Prepared {
            slot,
            root: p.root.map(|v| v as f32),
            plant: p.fine.map(|_| p.plant),
            top: p.top as f32,
            species: p.species,
            hand: t.hand,
            starts: t.links.map(|l| l.t0),
            morph: PlantMorph {
                states,
                count: t.n as u8,
                stride: b.states as u8,
                thins: b.thins,
                id: p.stand,
                top: b.top,
                radius: b.reach,
                glow: 1.0,
                haze: 1.0,
                handover: 1.0,
                rev: 0,
            },
        };
        // FINE-ROWS: a new revision only where the row's inputs changed (not for a hand-over
        // or a later state's clock alone), so the pass checks only those rows in full.
        let order = draw_order(p.stand);
        next.morph.rev = match self.draws.get(&order) {
            Some(old) if same_row(old, &next) => old.morph.rev,
            _ => NEXT_REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        };
        self.draws.insert(order, next);
    }

    /// The fine pass's instances this frame: each stand at its slot's model (`first`: the first
    /// plant slot's index in the pass), placed and swaying as its coarse plant (`turn`: turned by
    /// its quarter), with its change chain; `glow` what a stand's glow is multiplied by this
    /// frame (FINE-PLANTS-2: a glowcap's candle, by its stand and species).
    ///
    /// FINE-PLANTS-4: each state's colour share is layered as its voxels are: each change's look
    /// fades in over `[light] colour_fade_s` from its start over the mix of the ones before it.
    pub fn instances(&self, first: usize, exponent: f32, turn: bool, now: f64, glow: &dyn Fn(u64, Species) -> f32) -> Vec<FineInstance> {
        let mut out = Vec::with_capacity(self.draws.len());
        self.append_instances(&mut out, first, exponent, turn, now, glow);
        out
    }

    pub(crate) fn draw_count(&self) -> usize {
        self.draws.len()
    }

    /// Keep the usual stream exact-sized. Only a failed put needs a filter,
    /// and it must exclude every reference to that slot, even a shared model.
    pub(crate) fn append_instances(&self, out: &mut Vec<FineInstance>, first: usize, exponent: f32, turn: bool, now: f64, glow: impl Fn(u64, Species) -> f32) {
        let stands = self.iter_instances(first, exponent, turn, now, glow);
        if self.refused.is_empty() {
            out.extend(stands);
        } else {
            out.extend(stands.filter(|i| !self.refused.contains_key(&(i.model - first))));
        }
    }

    /// Stream the stands in draw order so the presenter can write into the scene's list.
    fn iter_instances(&self, first: usize, exponent: f32, turn: bool, now: f64, glow: impl Fn(u64, Species) -> f32) -> impl ExactSizeIterator<Item = FineInstance> {
        let fade = f64::from(self.timing.colour_fade_s);
        self.draws.iter().map(move |(&(key, id), p)| {
            let mut morph = p.morph;
            for k in 1..usize::from(morph.count) {
                let since = (now - p.starts[k]).max(0.0);
                let share = if fade > 0.0 { (since / fade).min(1.0) as f32 } else { 1.0 };
                for state in &mut morph.states[..k] {
                    state.weight *= 1.0 - share;
                }
                morph.states[k].since = since as f32;
                morph.states[k].weight = share;
            }
            morph.glow = glow(id, p.species);
            morph.haze = self.haze[p.species.index()];
            morph.handover = p.hand.at(now, self.timing.hand_s);
            let quarter = if turn { model::plant_quarter(id) } else { 0 };
            FineInstance {
                key,
                model: first + p.slot,
                place: FinePlace::Grown { root: p.root, quarter, plant: p.plant, exponent, top: p.top, morph },
            }
        })
    }
}

/// FINE-PLANTS-3: what an idle plant slot holds (nothing: its room given back).
pub fn empty_model(slot: usize) -> Model {
    Model { name: format!("plant slot {slot}"), finest: 1.0, rigged: false, levels: Default::default(), palette: Vec::new(), centre: [0.0; 3], radius: 0.0, top: 0.0 }
}

#[cfg(test)]
#[path = "fine_plants_indep_tests.rs"]
mod indep_tests;

#[cfg(test)]
mod tests {
    use super::*;

    mod track_publications;
    /// FINE-ROWS-TESTS: the independent pass's tests of the row revisions.
    mod row_revisions;

    fn cells(list: &[([i32; 3], Tag)]) -> Cells {
        let cells: Vec<ModelCell> = list.iter().map(|&(offset, tag)| ModelCell { offset, material: model::named_index("p2"), tag }).collect();
        colour_cells(&cells, None, 32, 16, 0.125 / 16.0, true)
    }

    /// The part (0 stays, 1 arrives, 2 leaves) of every face of level `k` of a change between
    /// two states, by its voxel (FINE-PLANTS-4: from its state bits).
    fn parts(b: &Built, k: usize) -> Vec<([u32; 3], u32)> {
        b.model.levels[k]
            .faces
            .iter()
            .map(|f| {
                let part = match (f[1] >> 28) & 0xF {
                    0xF => 0,
                    0xE => 1,
                    0x1 => 2,
                    m => panic!("state bits {m:#x} in a change of two"),
                };
                (cubarium_gpu::fine::word_voxel(f[0]), part)
            })
            .collect()
    }

    /// A quad stays inside a world voxel. A change's arriving and leaving cells stay separate.
    #[test]
    fn a_plant_level_merges_within_world_voxels_and_keeps_moving_faces_alone() {
        // Two world voxels of trunk side by side: level 0's top is two 16 x 16 quads.
        let two: Vec<_> = (0..32).flat_map(|x| (0..16).flat_map(move |y| (0..16).map(move |z| ([x, y, z], Tag::Trunk)))).collect();
        let b = build(Species::Bloomcrown, 0, false, &[Some(&cells(&two))], 0.125, false).unwrap();
        let l = &b.model.levels[0];
        let tops: Vec<_> = l.quads.iter().map(|&q| cubarium_gpu::fine::quad_parts(q)).filter(|&(f, _, _)| word_face(l.faces[f as usize][0]) == 3).collect();
        assert_eq!(tops.iter().map(|&(_, w, h)| (w, h)).collect::<Vec<_>>(), [(16, 16), (16, 16)]);
        assert!(l.quads.iter().all(|&q| { let (_, w, h) = cubarium_gpu::fine::quad_parts(q); w <= 16 && h <= 16 }));
        // The world-voxel level has nothing to merge: its faces stay alone.
        assert!(b.model.levels.last().unwrap().quads.is_empty());
        // A change: only faces every state holds merge.
        let stem: Vec<_> = (0..16).flat_map(|y| (0..16).flat_map(move |x| (0..16).map(move |z| ([x, y, z], Tag::Trunk)))).collect();
        let grown: Vec<_> = (1..32).flat_map(|y| (0..16).flat_map(move |x| (0..16).map(move |z| ([x, y, z], Tag::Trunk)))).collect();
        let b = build(Species::Siphonreed, 0, true, &[Some(&cells(&stem)), Some(&cells(&grown))], 0.125, false).unwrap();
        let l = &b.model.levels[0];
        assert!(!l.quads.is_empty());
        for &q in &l.quads {
            let (first, w, h) = cubarium_gpu::fine::quad_parts(q);
            if w * h > 1 {
                assert!((first..first + w * h).all(|i| l.faces[i as usize][1] >> 28 == 0xF), "a quad of faces that stay");
            }
        }
    }

    #[test]
    fn one_aligned_foliage_layer_merges_only_on_a_single_shape() {
        let leaf: Vec<_> = (0..16).flat_map(|x| (0..16).map(move |z| ([x, 0, z], Tag::Foliage(0)))).collect();
        let mut sheet = cells(&leaf);
        let model = |sides: &[Option<&Cells>], size| build(Species::Siphonreed, 0, true, sides, size, false).unwrap();
        let b = model(&[Some(&sheet)], 0.125);
        let level = &b.model.levels[0];
        // Two 16 x 16 surfaces plus four one-row edges. All original faces stay available.
        assert_eq!(level.faces.len(), 2 * 16 * 16 + 4 * 16);
        assert_eq!(level.quads.len(), 6);
        assert_eq!(level.quads.iter().filter(|&&q| cubarium_gpu::fine::quad_parts(q).2 == 16).count(), 2);
        assert!(model(&[Some(&sheet), Some(&sheet)], 0.125).model.levels[0].quads.is_empty());
        assert!(model(&[Some(&sheet)], 0.25).model.levels[0].quads.is_empty());
        sheet.per_world = 12;
        sheet.voxel_m = 0.125 / 12.0;
        assert!(model(&[Some(&sheet)], 0.125).model.levels[0].quads.is_empty());
    }

    /// QUAD-MERGE: the face records of the plant models in `assets/voxel-models/fine`, before and
    /// after the merge (`--ignored --nocapture`): each species' largest model's finest level and
    /// all its models' finest levels, with what keeping quads within one world voxel costs.
    #[test]
    #[ignore]
    fn quad_counts() {
        use rayon::prelude::*;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/voxel-models/fine");
        let source = Source::new(&dir, 0.125, true);
        for species in [Species::Umbrellafrond, Species::Bloomcrown, Species::Siphonreed, Species::Glowcap] {
            let models = source.models(species).unwrap();
            let thins = models.iter().all(|m| m.2 == 0);
            // Per model: (faces, quads, faces that never merge, quads without the world-voxel cut), level 0.
            let counts: Vec<(usize, usize, usize, usize)> = models
                .par_iter()
                .map(|&(step, variant, state)| {
                    let req = Req { shape: Shape { species, step, variant, state, fruit: None, under: None }, straw: 0, thins };
                    let b = source.build(&Key::One(req)).unwrap();
                    let l = &b.model.levels[0];
                    let quads = if l.quads.is_empty() { l.faces.len() } else { l.quads.len() };
                    let alone = l.faces.iter().filter(|&&f| merge_key(f, thins).is_none()).count();
                    let mut free = l.clone();
                    free.merge_quads(1 << 20, [0; 3], |w| merge_key(w, thins));
                    let free_quads = if free.quads.is_empty() { free.faces.len() } else { free.quads.len() };
                    (l.faces.len(), quads, alone, free_quads)
                })
                .collect();
            let big = counts.iter().max_by_key(|c| c.0).copied().unwrap_or_default();
            let sum = counts.iter().fold((0, 0, 0, 0), |a, c| (a.0 + c.0, a.1 + c.1, a.2 + c.2, a.3 + c.3));
            let pct = |a: usize, b: usize| 100.0 * a as f64 / b.max(1) as f64;
            println!(
                "{:>14} thins {thins:5} models {:3} | largest level 0: faces {:>7} quads {:>7} ({:.1}%), never merge {:>7}, uncut quads {:>7} ({:.1}%) | all level 0: faces {:>9} quads {:>9} ({:.1}%), never merge {:>8}, uncut {:>9} ({:.1}%)",
                species.name(), counts.len(), big.0, big.1, pct(big.1, big.0), big.2, big.3, pct(big.3, big.0), sum.0, sum.1, pct(sum.1, sum.0), sum.2, sum.3, pct(sum.3, sum.0)
            );
        }
    }

    /// QUAD-MERGE-2: what building a plant model costs, and the merge's share of it (each level
    /// merged again, the same work), one at a time (`--release --ignored --nocapture`): every
    /// eighth model of each species, its pack read first.
    #[test]
    #[ignore]
    fn build_cost() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/voxel-models/fine");
        let source = Source::new(&dir, 0.125, true);
        for species in [Species::Umbrellafrond, Species::Bloomcrown, Species::Siphonreed, Species::Glowcap] {
            source.has(species).unwrap();
            let per = source.per_world();
            let models = source.models(species).unwrap();
            let thins = models.iter().all(|m| m.2 == 0);
            let req = |&(step, variant, state): &(u16, u8, u8)| Key::One(Req { shape: Shape { species, step, variant, state, fruit: None, under: None }, straw: 0, thins });
            source.build(&req(&models[0])).unwrap();
            let (mut build, mut merge, mut most, mut faces, mut n) = (0.0f64, 0.0f64, (0.0f64, 0.0f64), 0usize, 0usize);
            for m in models.iter().step_by(8) {
                let t = std::time::Instant::now();
                let b = source.build(&req(m)).unwrap();
                let bt = t.elapsed().as_secs_f64() * 1e3;
                let mut mt = 0.0;
                for (k, l) in b.model.levels.iter().enumerate() {
                    let mut c = l.clone();
                    let t = std::time::Instant::now();
                    let min = [(l.origin[0] + 0.5) / l.size, l.origin[1] / l.size, (l.origin[2] + 0.5) / l.size].map(|v| v.round() as i32);
                    c.merge_quads(u32::from(per) >> k, min, |w| merge_key(w, thins));
                    mt += t.elapsed().as_secs_f64() * 1e3;
                }
                faces += b.model.levels.iter().map(|l| l.faces.len()).sum::<usize>();
                (build, merge, n) = (build + bt, merge + mt, n + 1);
                if bt > most.0 {
                    most = (bt, mt);
                }
            }
            let nf = n.max(1) as f64;
            println!(
                "build_cost {:>14}: {n:3} models, {:>8.0} faces each; build {:7.1} ms each (merge {:6.2} ms, {:4.1}%); slowest build {:7.1} ms (merge {:6.2} ms)",
                species.name(), faces as f64 / nf, build / nf, merge / nf, 100.0 * merge / build.max(1e-9), most.0, most.1
            );
        }
    }

    #[test]
    fn a_change_marks_what_arrives_leaves_and_stays_at_every_level() {
        // A 16-voxel stem (one world voxel), and a model that adds a world voxel on top and
        // drops the stem's lowest finest row.
        let stem: Vec<_> = (0..16).flat_map(|y| (0..16).flat_map(move |x| (0..16).map(move |z| ([x, y, z], Tag::Trunk)))).collect();
        let grown: Vec<_> = (1..32).flat_map(|y| (0..16).flat_map(move |x| (0..16).map(move |z| ([x, y, z], Tag::Trunk)))).collect();
        let b = build(Species::Siphonreed, 0, true, &[Some(&cells(&stem)), Some(&cells(&grown))], 0.125, false).unwrap();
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
        assert!(b.model.levels[0].faces.iter().any(|f| (f[1] >> 27) & 1 == 1 && (f[1] >> 28) & 0xF == 0xF));
    }

    #[test]
    fn a_plain_model_names_each_colour_once_and_every_look_has_its_rows() {
        let b = build(Species::Bloomcrown, 0x00AA_BB66, false, &[Some(&cells(&[([0, 0, 0], Tag::Trunk), ([0, 20, 0], Tag::Foliage(1))]))], 0.125, true).unwrap();
        assert_eq!(b.states, 1);
        assert_eq!(b.model.palette.len(), b.looks.count() * b.tuples);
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
        let row = |look: u8, tuple: usize| b.model.palette[b.look_row(look, false) as usize + tuple].base;
        let (trunk, leaf) = (0, 1);
        assert_ne!(row(0, leaf), row(model::WILT_LEVELS - 1, leaf));
        assert_eq!(row(0, trunk), row(model::WILT_LEVELS - 1, trunk));
    }

    #[test]
    fn faces_between_world_voxels_that_thin_apart_are_kept_and_marked() {
        // Two world voxels of foliage side by side: the face between them is kept and names
        // the layer beyond; within one world voxel no inner face is kept.
        let two: Vec<_> = (0..32).flat_map(|x| (0..16).flat_map(move |y| (0..16).map(move |z| ([x, y, z], Tag::Foliage(0))))).collect();
        let b = build(Species::Siphonreed, 0, true, &[Some(&cells(&two))], 0.125, false).unwrap();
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
            shape: Shape { species: Species::Siphonreed, step, variant: 0, state: 0, fruit: None, under: None },
            look: 0,
            accent: false,
            fill: [1 << 24; 4],
            straw: 0,
            thins: true,
        }
    }

    fn plants(slots: usize) -> FinePlants {
        let builder: Builder = Arc::new(|k: &Key| {
            let reqs: Vec<Option<Req>> = match k {
                Key::One(r) => vec![Some(*r)],
                Key::Chain(r, n) => r[..usize::from(*n)].to_vec(),
            };
            let col = |n: i32| -> Vec<([i32; 3], Tag)> { (0..n).map(|y| ([0, y, 0], Tag::Trunk)).collect() };
            let sides: Vec<Option<Cells>> = reqs.iter().map(|r| r.map(|r| cells(&col(1 + i32::from(r.shape.step))))).collect();
            let sides: Vec<Option<&Cells>> = sides.iter().map(Option::as_ref).collect();
            build(Species::Siphonreed, 0, true, &sides, 0.125, false)
        });
        FinePlants::with_builder(builder, slots, 0, 64, Timing { fade_s: 2.0, grow_s: 0.35, jitter: 0.3, colour_fade_s: 2.0, centre_out: false, hand_s: 0.4 })
    }

    fn since(p: &FinePlants, now: f64) -> Vec<(u64, f32)> {
        p.instances(0, 2.0, false, now, &|_, _| 1.0).iter().map(|i| match i.place {
            FinePlace::Grown { morph, .. } => (i.key & !(1 << 63), morph.newest().since),
            _ => unreachable!(),
        }).collect()
    }

    /// FINE-ROWS: what a stand's row revision vouches for (`PlantMorph::rev`): its place and
    /// morph, bar the glow, haze, hand-over and the later states' clocks.
    fn row_inputs(i: &FineInstance) -> Vec<u64> {
        let FinePlace::Grown { root, plant, top, morph, .. } = i.place else { unreachable!() };
        let f = |x: f32| u64::from(x.to_bits());
        let mut v = vec![i.key, plant.map_or(u64::MAX, u64::from), f(top), u64::from(morph.count), u64::from(morph.stride),
            u64::from(morph.thins), morph.id, f(morph.top), f(morph.radius), f(morph.states[0].since)];
        v.extend(root.map(f));
        if morph.count == 1 {
            v.push(f(morph.states[0].weight));
        }
        for s in &morph.states {
            v.extend([u64::from(s.look), u64::from(s.model_state)]);
            v.extend(s.fill.map(u64::from));
        }
        v
    }

    fn rev_of(p: &FinePlants, stand: u64, now: f64) -> u64 {
        let list = p.instances(0, 2.0, true, now, &|_, _| 1.0);
        let i = list.iter().find(|i| i.key == (1 << 63) | stand).expect("the stand draws");
        let FinePlace::Grown { morph, .. } = i.place else { unreachable!() };
        morph.rev
    }

    /// FINE-ROWS: through growth, a landing, a move, a hand-back and return, a departure and a
    /// newcomer, a revision always names one set of row inputs, and a hand-over alone keeps it.
    #[test]
    fn a_row_revision_names_one_set_of_row_inputs_through_every_change() {
        let mut p = plants(4);
        let mut seen: FxHashMap<u64, Vec<u64>> = FxHashMap::default();
        let mut check = |p: &FinePlants, now: f64| {
            for i in p.instances(0, 2.0, true, now, &|_, _| 1.0) {
                let FinePlace::Grown { morph, .. } = i.place else { unreachable!() };
                assert_ne!(morph.rev, 0, "every stand carries a revision");
                let inputs = row_inputs(&i);
                assert_eq!(seen.entry(morph.rev).or_insert_with(|| inputs.clone()), &inputs, "revision {} at {now}", morph.rev);
            }
        };
        let moved = |stand, d| crate::sink::gpu::voxel::PlantSlot { root: [3, 1, 0], ..slot(stand, d) };
        let steps: [(f64, Vec<_>, Vec<bool>); 8] = [
            (0.0, vec![slot(1, draw(0)), slot(2, draw(0))], vec![true, true]),
            (1.0, vec![slot(1, draw(1)), slot(2, draw(0))], vec![true, true]),
            (4.0, vec![slot(1, draw(1)), slot(2, draw(0))], vec![true, true]),
            (5.0, vec![slot(1, draw(1)), moved(2, draw(0))], vec![true, true]),
            (6.0, vec![slot(1, draw(1)), moved(2, draw(0))], vec![true, false]),
            (6.2, vec![slot(1, draw(1)), moved(2, draw(0))], vec![true, true]),
            (8.0, vec![moved(2, draw(0))], vec![true]),
            (9.0, vec![moved(2, draw(0)), slot(3, draw(1))], vec![true, true]),
        ];
        for (now, list, near) in steps {
            let before = (now == 6.0).then(|| rev_of(&p, 2, now));
            p.step_selected(&list, now, &near);
            for dt in [0.0, 0.1, 0.5, 1.5] {
                check(&p, now + dt);
            }
            if let Some(before) = before {
                assert_eq!(rev_of(&p, 2, now), before, "a hand-back alone keeps the revision");
            }
        }
        let landed = rev_of(&p, 3, 9.0);
        p.step_selected(&[moved(2, draw(0)), slot(3, draw(1))], 12.0, &[true, true]);
        assert_ne!(rev_of(&p, 3, 12.0), landed, "a newcomer's growth lands under a new revision");
        check(&p, 12.0);
        // Another plant list in the process (a world loaded again) never reuses a revision.
        let mut q = plants(4);
        q.step_selected(&[slot(1, draw(0)), slot(2, draw(0))], 0.0, &[true, true]);
        for stand in [1, 2] {
            assert!(!seen.contains_key(&rev_of(&q, stand, 0.0)));
        }
    }

    #[test]
    fn stands_stream_in_draw_order_after_the_animals() {
        let mut p = plants(1);
        p.step(&[slot(9, draw(0)), slot(2, draw(0))], 0.0, &|_, _| true);
        let mut scene = vec![FineInstance { key: 7, model: 0, place: FinePlace::Figure { id: 7, pose: None, tint: 0 } }];
        let stands = p.iter_instances(3, 2.0, false, 0.0, |id, _| id as f32);
        assert_eq!(stands.len(), 2);
        scene.extend(stands);
        assert_eq!(scene.len(), 3);
        assert_eq!(scene[0].key, 7);
        for (instance, id) in scene[1..].iter().zip([2_u64, 9]) {
            let FinePlace::Grown { morph, .. } = instance.place else { unreachable!() };
            assert_eq!((instance.key, instance.model, morph.glow), ((1 << 63) | id, 3, id as f32));
        }
    }

    #[test]
    fn a_stand_first_seen_later_grows_in_and_a_change_plays_then_lands() {
        let mut p = plants(8);
        p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
        assert_eq!(since(&p, 0.0), vec![(1, 1.0e6)], "the first list stands as it is");
        p.step(&[slot(1, draw(0)), slot(2, draw(0))], 1.0, &|_, _| true);
        assert_eq!(since(&p, 1.5)[1], (2, 0.5), "a stand born later grows in");
        // A step up plays a change from its start, and lands after the fade.
        p.step(&[slot(1, draw(1)), slot(2, draw(0))], 2.0, &|_, _| true);
        assert_eq!(since(&p, 2.0)[0], (1, 0.0));
        let changing = p.stats.changing;
        assert_eq!(changing, 2, "stand 2 still growing in, stand 1 changing");
        p.step(&[slot(1, draw(1)), slot(2, draw(0))], 4.5, &|_, _| true);
        assert_eq!(p.stats.changing, 0, "both landed");
        assert_eq!(since(&p, 4.5), [(1, 1.0e6), (2, 1.0e6)]);
    }

    #[test]
    fn a_settled_plant_keeps_drawing_while_its_smaller_model_is_still_building() {
        let mut p = plants(1);
        p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
        let plant = [slot(1, draw(1))];
        p.step(&plant, 1.0, &|_, _| true);
        let _ = p.puts(false);
        let settled = Key::One(Req::of(&draw(1)));
        p.models.insert(settled, Entry { state: State::Pending, slot: None, used: 0 });
        p.step(&plant, 3.0, &|_, _| true);
        assert_eq!(since(&p, 3.0), [(1, 2.0)], "the last state is at full weight");
        assert!(p.puts(false).is_empty(), "the live slot stays intact");

        let built = (p.builder)(&settled);
        p.landed(settled, built);
        p.step(&plant, 3.1, &|_, _| true);
        assert_eq!(since(&p, 3.1), [(1, 1.0e6)]);
        assert_eq!(p.puts(false).len(), 1, "the replacement takes the same slot");
    }

    #[test]
    fn a_shared_slot_is_not_replaced_until_its_other_stand_has_handed_back() {
        let mut p = plants(1);
        p.step_selected(&[slot(1, draw(0)), slot(2, draw(0))], 0.0, &[true, true]);
        assert_eq!(p.puts(false).len(), 1);
        // The first stand starts handing back before the second asks to grow.
        let list = [slot(1, draw(0)), slot(2, draw(1))];
        p.step_selected(&list, 1.0, &[false, true]);
        assert!(p.puts(false).is_empty());
        assert_eq!(since(&p, 1.2), [(1, 1.0e6), (2, 1.0e6)]);
        // The hand-back has finished. Stand 2 alone now owns the only slot.
        p.step_selected(&list, 1.5, &[false, true]);
        assert_eq!(p.puts(false).len(), 1);
        assert_eq!(since(&p, 1.75), [(2, 0.25)]);
    }

    #[test]
    fn offscreen_churn_keeps_only_the_living_plants() {
        let mut p = plants(1);
        for i in 1..=64 {
            let rows = [slot(i * 2, draw(0)), slot(1, draw(0)), slot(i * 2 + 1, draw(0))];
            p.step_selected(&rows, i as f64, &[false; 3]);
        }
        assert_eq!(p.known.len(), 3);
        assert_eq!(p.stats.drawn, 0);
        p.step_selected(&[], 65.0, &[]);
        assert_eq!(p.known.len(), 0);
    }

    #[test]
    fn feed_filter_follows_loaded_species_and_releases_the_source() {
        let mut p = plants(8);
        let reed = slot(1, draw(0));
        let mut cap = draw(0);
        cap.shape.species = Species::Glowcap;
        let cap = slot(2, cap);
        let fed = Arc::new(vec![reed, cap]);
        let both = [Species::Siphonreed, Species::Glowcap];
        assert!(Arc::ptr_eq(&fed, &p.filter_feed(&fed, &both)));
        let rows = p.filter_feed(&fed, &both[..1]);
        assert_eq!(rows.as_slice(), &[reed]);
        assert!(Arc::ptr_eq(&rows, &p.filter_feed(&fed, &both[..1])));
        assert_eq!(p.filter_feed(&fed, &both[1..]).as_slice(), &[cap]);
        assert!(Arc::ptr_eq(&fed, &p.filter_feed(&fed, &both)));
        assert!(p.filter_feed(&fed, &[]).is_empty());
        assert_eq!(Arc::strong_count(&fed), 1);
    }

    #[test]
    fn repeated_filtered_pictures_still_step_growth_and_camera_handovers() {
        let mut p = plants(8);
        let coarse = PlantSlot { fine: None, ..slot(2, draw(0)) };
        let loaded = [Species::Siphonreed];
        let mut fed = Arc::new(vec![coarse, slot(1, draw(0))]);
        let first = p.filter_feed(&fed, &loaded);
        assert_eq!(first.as_slice(), &[fed[1]]);
        p.observe(&first, 0.0);
        p.step_observed(0.0, &[true]);

        Arc::make_mut(&mut fed)[1] = slot(1, draw(1));
        let changed = p.filter_feed(&fed, &loaded);
        p.observe(&changed, 1.0);
        p.step_observed(1.0, &[true]);
        assert_eq!(since(&p, 1.5), [(1, 0.5)]);
        drop(changed);
        for (now, near) in [(3.5, true), (4.0, false), (4.5, false)] {
            let rows = p.filter_feed(&fed, &loaded);
            assert!(Arc::ptr_eq(&rows, &p.list));
            p.observe(&rows, now);
            p.step_observed(now, &[near]);
            assert_eq!(p.stats.changing, 0);
        }
        assert_eq!(p.stats.drawn, 0);
    }

    #[test]
    fn moved_plants_keep_their_clocks_and_hysteresis_across_skipped_publications() {
        let mut p = plants(8);
        let at = |stand, x| PlantSlot { root: [x, 1, 0], ..slot(stand, draw(0)) };
        p.step_selected(&[at(10, 0), at(20, 1)], 0.0, &[true, false]);
        p.step_selected(&[at(10, 0), at(20, 1), at(30, 2)], 1.0, &[true, false, false]);

        // One packet later a transplant crosses the others, one stand is
        // gone and a new one has taken its place. All share a fixture slot.
        let rows = Arc::new(vec![at(30, 0), at(40, 1), at(10, 2)]);
        p.observe(&rows, 1.5);
        assert_eq!([0, 1, 2].map(p.fine_lookup()), [false, false, true]);
        p.step_observed(1.5, &[true, true, false]);
        assert_eq!(since(&p, 1.75), [(10, 1.0e6), (30, 0.75), (40, 0.25)]);

        // The camera turns back while the very same packet is still current.
        p.observe(&rows, 1.75);
        assert_eq!([0, 1, 2].map(p.fine_lookup()), [true, true, false]);
        p.step_observed(1.75, &[true; 3]);
        assert!(p.fine_now(10));
        assert_eq!(since(&p, 2.0), [(10, 1.0e6), (30, 1.0), (40, 0.5)]);
    }

    #[test]
    fn an_offscreen_birth_keeps_its_clock_and_an_unchanged_stand_takes_its_new_slot() {
        let mut p = plants(8);
        p.step_selected(&[slot(1, draw(0))], 0.0, &[true]);
        let mut list = [slot(1, draw(0)), slot(2, draw(0))];
        p.step_selected(&list, 1.0, &[true, false]);
        list[0].plant = 19;
        p.step_selected(&list, 1.5, &[true, true]);
        assert_eq!(since(&p, 1.75), [(1, 1.0e6), (2, 0.75)]);
        let instances = p.instances(0, 2.0, false, 1.75, &|_, _| 1.0);
        assert!(matches!(instances[0].place, FinePlace::Grown { plant: Some(19), .. }));
    }

    #[test]
    fn parallel_plant_selection_keeps_the_held_stand_then_breaks_distance_ties_by_id() {
        use crate::sink::gpu::voxel::plant_selection;
        let list: Vec<_> = (1..=4096).rev().map(|id| slot(id, draw(1))).collect();
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        for helpers in [None, Some(&pool)] {
            let (flags, count) = plant_selection(&list, &|s, _| s.stand != 1, &|row| list[row].stand == 4096,
                &|s| if s.stand == 4096 { 110.0 } else { 100.0 }, 3, helpers);
            assert_eq!(count, 3);
            let kept: Vec<_> = list.iter().zip(flags).filter_map(|(s, yes)| yes.then_some(s.stand)).collect();
            assert_eq!(kept, [4096, 3, 2]);
        }
    }

    #[test]
    fn cache_counts_finished_models_and_evicts_the_oldest_idle_one_first() {
        let mut p = plants(3);
        let key = |step| Key::One(Req::of(&draw(step)));
        let [old, recent, live, pending, failed] = [0, 1, 2, 3, 4].map(key);
        let mut b = (p.builder)(&recent).unwrap();
        let charge = b.put_bytes();
        let bytes = b.bytes();
        // A builder may still edit its model before handing it to the cache.
        b.model.levels[0].quads.extend([0, 0]);
        assert_eq!((b.bytes(), b.put_bytes()), (bytes + 8, charge));
        p.landed(recent, Ok(b));
        p.models.insert(pending, Entry { state: State::Pending, slot: None, used: 0 });
        p.landed(failed, Err(anyhow::anyhow!("test failure")));
        p.want(old).unwrap();
        p.frame += 1;
        p.want(recent).unwrap();
        let live_bytes = (p.builder)(&live).unwrap().bytes();
        p.cache_bytes = live_bytes + bytes + 8;
        let list = [slot(1, draw(2))];
        p.step(&list, 0.0, &|_, _| true);
        assert!(!p.models.contains_key(&old));
        assert_eq!(p.built(&recent), Some(true));
        assert_eq!((p.stats.built, p.stats.pending, p.stats.failed), (2, 1, 1));
        assert_eq!(p.stats.kept_bytes, p.cache_bytes);
        assert_eq!((p.stats.slot_bytes, p.stats.put_bytes), (live_bytes, live_bytes));

        p.cache_bytes = 0;
        p.step(&list, 1.0, &|_, _| true);
        assert_eq!((p.stats.built, p.stats.slots), (1, 1));
        assert_eq!((p.stats.kept_bytes, p.stats.slot_bytes, p.stats.put_bytes), (live_bytes, live_bytes, 0));
    }

    /// FINE-PLANTS-3: a slot no stand draws gives its room back (an empty model is put there).
    #[test]
    fn a_slot_no_stand_draws_is_emptied_on_the_device() {
        let mut p = plants(8);
        p.step(&[slot(1, draw(0)), slot(2, draw(1))], 0.0, &|_, _| true);
        let first = p.puts(false);
        assert_eq!(first.len(), 2, "both models put");
        assert!(first.iter().all(|(_, m)| !m.levels.is_empty()));
        p.step(&[slot(1, draw(0))], 1.0, &|_, _| true);
        p.step(&[slot(1, draw(0))], 3.5, &|_, _| true);
        p.step(&[slot(1, draw(0))], 3.6, &|_, _| true);
        assert_eq!(p.stats.slots, 1, "the gone stand's models hold no slot");
        let puts = p.puts(false);
        assert!(!puts.is_empty() && puts.iter().all(|(_, m)| m.levels.is_empty()), "only empties owed: {:?}", puts.iter().map(|x| x.0).collect::<Vec<_>>());
        assert!(p.puts(false).is_empty(), "owed once");
    }

    #[test]
    fn deleting_rows_keeps_the_shifted_run_settled_and_finds_both_ends() {
        let mut p = plants(8);
        let row = |id| PlantSlot { root: [id as _, 1, 0], ..slot(id, draw(0)) };
        p.step_selected(&[row(1), row(2), row(3), row(4)], 0., &[true; 4]);
        let middle = Arc::new(vec![row(2), row(3)]);
        p.observe(&middle, 1.);
        assert!(p.known.iter().all(|s| matches!(s, Sighting::Settled(_))));
        p.step_observed(1., &[true; 2]);
        assert_eq!((p.stats.drawn, p.stats.changing), (4, 2));

        // One comes back and disappears again before either fade finishes.
        // The other keeps its original clock through both publications.
        p.step_selected(&[row(1), row(2), row(3)], 1.25, &[true; 3]);
        p.observe(&middle, 2.);
        p.step_observed(2., &[true; 2]);
        p.step_observed(3., &[true; 2]);
        assert_eq!(since(&p, 3.), [(1, 1.), (2, 1.0e6), (3, 1.0e6)]);
        p.step_observed(4., &[true; 2]);
        assert_eq!((p.stats.drawn, p.stats.changing), (2, 0));
    }

    #[test]
    fn two_departures_compete_for_one_free_slot_while_their_neighbours_keep_drawing() {
        let mut p = plants(3);
        let live = [slot(3, draw(0)), slot(4, draw(1))];
        p.step_selected(&[live[0], live[1], slot(2, draw(1)), slot(1, draw(0))], 0., &[true; 4]);
        assert_eq!(p.puts(false).len(), 2);
        p.step_selected(&live, 1., &[true; 2]);
        // Both old models have a living user. Only the first ID can get a
        // shrink model, so the other must finish its coarse handover.
        assert_eq!(p.puts(false).len(), 1);
        assert_eq!((p.stats.slots, p.stats.changing, p.stats.arriving), (3, 1, 1));
        p.step_observed(1.5, &[true; 2]);
        assert_eq!(since(&p, 1.5), [(1, 0.5), (3, 1.0e6), (4, 1.0e6)]);
        p.step_observed(3., &[true; 2]);
        assert_eq!(handovers(&p, 3.), [(3, 1.), (4, 1.)]);
    }

    #[test]
    fn a_stand_gone_shrinks_out_then_is_dropped_and_a_full_set_of_slots_waits() {
        let mut p = plants(8);
        p.step(&[slot(1, draw(0)), slot(2, draw(1))], 0.0, &|_, _| true);
        p.step(&[slot(1, draw(0))], 1.0, &|_, _| true);
        assert_eq!(p.stats.drawn, 2, "the gone stand still shrinking out");
        assert_eq!(since(&p, 1.0)[1], (2, 0.0));
        p.step(&[slot(1, draw(0))], 3.5, &|_, _| true);
        assert_eq!(p.stats.drawn, 1, "dropped once it has shrunk");
        // One slot: a second model cannot be drawn while the first is in use, so the new
        // stand keeps its coarse model.
        let mut q = plants(1);
        q.step(&[slot(1, draw(0)), slot(2, draw(1))], 0.0, &|_, _| true);
        assert_eq!((q.stats.drawn, q.stats.waiting), (1, 1));
    }

    /// FINE-PLANTS-2: past the first list, a frame slots models up to its put budget (one at
    /// least); the first list slots every model it needs at once.
    #[test]
    fn past_the_first_list_a_frame_puts_up_to_its_budget() {
        let mut p = plants(8);
        p.set_budget(1, 0.0);
        p.step(&[slot(1, draw(0)), slot(2, draw(1)), slot(3, draw(2))], 0.0, &|_, _| true);
        assert_eq!(p.stats.drawn, 3, "the first list: every model at once");
        let list = [slot(1, draw(0)), slot(2, draw(1)), slot(3, draw(2)), slot(4, draw(3)), slot(5, draw(4))];
        p.step(&list, 1.0, &|_, _| true);
        assert_eq!((p.stats.drawn, p.stats.waiting), (4, 1), "one new model a frame past the budget");
        p.step(&list, 1.1, &|_, _| true);
        assert_eq!((p.stats.drawn, p.stats.waiting), (5, 0));
    }

    /// QUAD-MERGE-2: a stand that finds every slot drawn by other stands waits, but is not
    /// arriving: it waits on them letting a slot go, not on time.
    #[test]
    fn a_stand_waiting_on_a_full_set_of_slots_is_not_arriving() {
        let mut p = plants(1);
        let list = [slot(1, draw(0)), slot(2, draw(1))];
        p.step(&list, 0.0, &|_, _| true);
        p.step(&list, 1.0, &|_, _| true);
        assert_eq!((p.stats.drawn, p.stats.waiting, p.stats.arriving), (1, 1, 0));
    }

    /// QUAD-MERGE-2: a near stand is arriving while its model waits for a frame's put budget
    /// and while it hands over from its coarse cells (`hand_s` 0.4), and not once it is drawn
    /// fine whole; the first list is fine at once.
    #[test]
    fn a_stand_arrives_until_its_hand_over_ends() {
        let mut p = plants(8);
        p.set_budget(1, 0.0);
        p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
        assert_eq!(p.stats.arriving, 0, "the first list is fine at once");
        let list = [slot(1, draw(0)), slot(2, draw(1)), slot(3, draw(2))];
        p.step(&list, 1.0, &|_, _| true);
        assert_eq!((p.stats.waiting, p.stats.arriving), (1, 2), "one handing over, one waiting for the budget");
        p.step(&list, 1.1, &|_, _| true);
        assert_eq!((p.stats.waiting, p.stats.arriving), (0, 2), "both handing over");
        p.step(&list, 1.45, &|_, _| true);
        assert_eq!(p.stats.arriving, 1, "the first hand-over over");
        p.step(&list, 1.6, &|_, _| true);
        assert_eq!(p.stats.arriving, 0);
    }

    /// QUAD-MERGE-2: a frame's put budget is charged a model's faces and palette, not its
    /// quads, so models are put at the pace they were before the merge: two whose faces fit a
    /// frame's budget go up in the same frame though their quads take them past it.
    #[test]
    fn the_put_budget_is_charged_faces_not_quads() {
        // Trunk slabs a world voxel square (16 x 16 finest voxels), 1 + step voxels high.
        let builder: Builder = Arc::new(|k: &Key| {
            let Key::One(r) = k else { anyhow::bail!("one shape") };
            let n = 1 + i32::from(r.shape.step);
            let slab: Vec<_> = (0..16).flat_map(|x| (0..n).flat_map(move |y| (0..16).map(move |z| ([x, y, z], Tag::Trunk)))).collect();
            build(Species::Siphonreed, 0, true, &[Some(&cells(&slab))], 0.125, false)
        });
        let size = |step: u16| {
            let b = builder(&Key::One(Req::of(&draw(step)))).unwrap();
            assert!(!b.model.levels[0].quads.is_empty(), "the slab merges");
            (b.put_bytes(), b.bytes())
        };
        let ((a_put, a_all), (b_put, b_all)) = (size(3), size(4));
        assert!(a_put < a_all && b_put < b_all);
        let budget = a_put + b_put;
        assert!(budget < a_all + b_all, "the quads take the pair past the budget");
        let mut p = FinePlants::with_builder(builder, 8, 0, 64, Timing { fade_s: 2.0, grow_s: 0.35, jitter: 0.3, colour_fade_s: 2.0, centre_out: false, hand_s: 0.4 });
        p.set_budget(budget, 0.0);
        // Stands 2 and 3 known from the first list but far, so near later they show their own
        // models (not a grow-in from nothing).
        let list = [slot(1, draw(0)), slot(2, draw(3)), slot(3, draw(4))];
        p.step(&list, 0.0, &|s, _| s.stand == 1);
        assert_eq!(p.stats.drawn, 1, "the first list's near stand");
        p.step(&list, 1.0, &|_, _| true);
        assert_eq!((p.stats.drawn, p.stats.waiting), (3, 0), "both new models in one frame");
        assert_eq!(p.stats.put_bytes, a_all + b_all, "the bytes put are counted whole");
    }

    /// FINE-PLANTS-2: a stand born after the first list whose model lands late grows in from
    /// when it was first seen, not from when its model landed.
    #[test]
    fn a_stand_born_later_grows_from_when_it_was_first_seen() {
        let mut p = plants(8);
        p.set_budget(1, 0.0);
        p.step(&[slot(1, draw(0)), slot(2, draw(1))], 0.0, &|_, _| true);
        // Two born at 1.0: only one model a frame, so the second is slotted a frame later.
        let list = [slot(1, draw(0)), slot(2, draw(1)), slot(3, draw(2)), slot(4, draw(3))];
        p.step(&list, 1.0, &|_, _| true);
        p.step(&list, 1.25, &|_, _| true);
        let s = since(&p, 1.5);
        assert_eq!(s.len(), 4);
        assert!(s[2..].iter().all(|&(_, t)| (t - 0.5).abs() < 1e-6), "both grow from 1.0: {s:?}");
    }

    /// FINE-PLANTS-2: a plant beneath's world voxels inside the trunk over it move toward the
    /// camera to the first the trunk does not hold, one landing on a voxel of its own dropped;
    /// the rest stay (RENDER-UNDER's rule), with both plants turned.
    #[test]
    fn a_plant_beneath_moves_out_of_the_trunk_over_it_as_its_coarse_cells_do() {
        let cell = |o: [i32; 3], tag| ModelCell { offset: o, material: 0, tag };
        let over = [cell([0, 0, 0], Tag::Trunk), cell([0, 1, 0], Tag::Trunk), cell([0, 0, -1], Tag::Trunk), cell([0, 2, 0], Tag::Foliage(0))];
        let any = Baked { species: Species::Siphonreed, step: 0, variant: 0, state: 0 };
        let u = Under { over: any, over_quarter: 0, quarter: 0 };
        let own = [[0, 0, 0], [0, 1, 0], [0, 1, -1], [1, 0, 0]];
        let m = under_moves(&over, u, &own, &[]);
        assert_eq!(m.get(&[0, 0, 0]), Some(&Some([0, 0, -2])), "past two trunk voxels toward the camera");
        assert_eq!(m.get(&[0, 1, 0]), Some(&None), "onto a voxel of its own: dropped");
        assert!(!m.contains_key(&[1, 0, 0]) && !m.contains_key(&[0, 1, -1]), "outside the trunk: stays");
        // Turned a quarter (both plants): the same in the world, its own offsets turned back.
        let (dx, dz) = model::turn(3, 0, -2);
        let u = Under { over: any, over_quarter: 1, quarter: 1 };
        let over1: Vec<ModelCell> = over.iter().map(|c| { let (x, z) = model::turn(3, c.offset[0], c.offset[2]); cell([x, c.offset[1], z], c.tag) }).collect();
        let m = under_moves(&over1, u, &[[0, 0, 0]], &[]);
        assert_eq!(m.get(&[0, 0, 0]), Some(&Some([dx, 0, dz])));
    }

    fn handovers(p: &FinePlants, now: f64) -> Vec<(u64, f32)> {
        p.instances(0, 2.0, false, now, &|_, _| 1.0).iter().map(|i| match i.place {
            FinePlace::Grown { morph, .. } => (i.key & !(1 << 63), morph.handover),
            _ => unreachable!(),
        }).collect()
    }

    /// FINE-PLANTS-2: a far stand has no model, slot or instance; one that comes near hands
    /// over from its coarse cells over the hand-over's seconds, and one that goes far hands back
    /// and is let go. The first list's near stands are fine at once.
    #[test]
    fn only_near_stands_are_fine_and_each_hands_over_both_ways() {
        let mut p = plants(8);
        let far2 = |s: &crate::sink::gpu::voxel::PlantSlot, _: bool| s.stand != 2;
        p.step(&[slot(1, draw(0)), slot(2, draw(1))], 0.0, &far2);
        assert_eq!((p.stats.drawn, p.stats.slots, p.stats.built), (1, 1, 1), "the far stand has nothing");
        assert_eq!(handovers(&p, 0.0), vec![(1, 1.0)], "the first list's near stand is fine at once");
        p.step(&[slot(1, draw(0)), slot(2, draw(1))], 1.0, &|_, _| true);
        let h = handovers(&p, 1.2);
        assert_eq!(h[0], (1, 1.0));
        assert!(h[1].0 == 2 && h[1].1 > 0.0 && h[1].1 < 1.0, "coming near, half handed over: {h:?}");
        assert_eq!(handovers(&p, 1.4)[1], (2, 1.0), "handed over after 0.4 s");
        p.step(&[slot(1, draw(0)), slot(2, draw(1))], 2.0, &far2);
        assert_eq!(p.stats.drawn, 2, "handing back");
        let h = handovers(&p, 2.2)[1].1;
        assert!(h > 0.0 && h < 1.0, "{h}");
        p.step(&[slot(1, draw(0)), slot(2, draw(1))], 2.5, &far2);
        assert_eq!(p.stats.drawn, 1, "let go once handed back");
    }

    /// PLANT-CAP: of the near stands, the nearest are drawn fine while their copies in view fit
    /// the budget, and from the first that does not fit on the rest stay coarse; a stand drawn
    /// fine now ranks at nine tenths of its distance; a far stand, or one with no fine draw,
    /// takes no room.
    #[test]
    fn the_budget_keeps_the_nearest_near_stands_whose_copies_fit() {
        use crate::sink::gpu::voxel::{PlantSlot, plant_fine_budget};
        // (stand, squared distance, copies in view): stand 5 is far, stand 6 has no fine draw.
        let stands = [(1u64, 100.0f32, 2u32), (2, 110.0, 1), (3, 50.0, 3), (4, 200.0, 1), (5, 10.0, 1), (6, 1.0, 1)];
        let list: Vec<PlantSlot> = stands.iter().map(|&(id, _, _)| PlantSlot { fine: (id != 6).then(|| draw(0)), ..slot(id, draw(0)) }).collect();
        let of = |s: &PlantSlot| stands.iter().find(|x| x.0 == s.stand).copied().unwrap();
        let near = |s: &PlantSlot, _: bool| s.stand != 5;
        let fine_now = |id: u64| id == 2;
        let set = |b: u32| {
            let mut v: Vec<u64> = plant_fine_budget(&list, &near, &fine_now, &|s| of(s).1, &|s| of(s).2, b).into_iter().collect();
            v.sort_unstable();
            v
        };
        // Ranked: 3 (50, 3 copies), 2 (110 held: 89.1, 1), 1 (100, 2), 4 (200, 1).
        assert_eq!(set(4), [2, 3], "3 then 2 fill 4; 1 does not fit, and 4 behind it is not taken either");
        assert_eq!(set(6), [1, 2, 3]);
        assert_eq!(set(7), [1, 2, 3, 4]);
        assert_eq!(set(2), Vec::<u64>::new(), "the nearest does not fit: none is drawn fine");
        // Not held, stand 2 (110) ranks after stand 1 (100).
        let none_now = |_: u64| false;
        let v: Vec<u64> = plant_fine_budget(&list, &near, &none_now, &|s| of(s).1, &|s| of(s).2, 5).into_iter().collect();
        assert_eq!(v.len(), 2, "3 and 1 fill 5: {v:?}");
        assert!(v.contains(&3) && v.contains(&1));
    }

    /// NEAREST-COPY: a stand is judged near on its nearest copy round the ring alone. A camera
    /// looking along x on a ring 64 wide: a stand 12 voxels behind the eye is not near, though
    /// its copy a lap on, 52 ahead, is in view where a stand of its own would be near (one 52
    /// ahead on a ring 128 wide, whose nearest copy that is); the stand 12 ahead is near.
    #[test]
    fn a_stand_is_near_on_its_nearest_copy_alone() {
        use crate::sink::gpu::voxel::{PlantSlot, plant_near_rule};
        use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
        let size = (320u32, 180u32);
        let view = (0..8)
            .map(|k| CoreCamera::perspective([32.0, 8.0, 32.0], 45.0 * k as f32, 5.0, 35.0, 1.0).view(size))
            .find(|v| v.forward[0] > 0.9)
            .expect("fixture: a camera looking along +x");
        let eye = view.eye;
        let at = |dx: f32, ring: f32| PlantSlot { root: [(eye[0] + dx).rem_euclid(ring) as i64, (eye[1] - 2.0) as i64, eye[2] as i64], top: 2, ..slot(1, draw(2)) };
        let near = |s: &PlantSlot, ring: f32| plant_near_rule(&view, size, 2.0, 16, (ring, 64.0, false))(s, false);
        assert!(near(&at(52.0, 128.0), 128.0), "fixture: a stand 52 ahead, its nearest copy in view, is near");
        assert!(!near(&at(-12.0, 64.0), 64.0), "12 behind: its nearest copy is out of view, its copy 52 ahead does not count");
        assert!(near(&at(12.0, 64.0), 64.0), "12 ahead: its nearest copy is in view and near");
    }

    /// FINE-PLANTS-4: a chain's model names each distinct shape once, in the order the chain
    /// first shows it, and each state its shape's place; a chain of one shape is that shape's
    /// plain model, and one of nothing alone draws nothing.
    #[test]
    fn a_chain_names_each_shape_once_in_the_order_it_first_shows() {
        let (a, b) = (Some(Req::of(&draw(0))), Some(Req::of(&draw(1))));
        assert_eq!(Key::of(&[a]).map(|k| k.0), Some(Key::One(a.unwrap())));
        assert_eq!(Key::of(&[None]), None);
        let (key, ms) = Key::of(&[a, b, a]).unwrap();
        assert_eq!(key, Key::Chain([a, b, None, None], 2));
        assert_eq!(&ms[..3], &[0, 1, 0]);
        let (key, ms) = Key::of(&[None, a]).unwrap();
        assert_eq!(key, Key::Chain([None, a, None, None], 2));
        assert_eq!(&ms[..2], &[0, 1]);
    }

    /// FINE-PLANTS-4: a change that comes while another plays joins the chain at once (it does
    /// not wait for the one before to land), and the chain gives its front back once a change
    /// after it is over.
    #[test]
    fn a_change_under_way_is_joined_at_once_and_the_chain_empties_as_changes_end() {
        let mut p = plants(8);
        p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
        p.step(&[slot(1, draw(1))], 1.0, &|_, _| true);
        p.step(&[slot(1, draw(2))], 1.3, &|_, _| true);
        assert_eq!(p.stands[&1].n, 3, "both changes in the chain");
        assert_eq!(p.stands[&1].last().map(|d| d.req.shape.step), Some(2), "aiming at the newest");
        assert_eq!(since(&p, 1.5), vec![(1, 0.2)], "the newest change from when it joined");
        // The first change is over at 3.0 (the timing's 2 s): its state before leaves.
        p.step(&[slot(1, draw(2))], 3.1, &|_, _| true);
        assert_eq!(p.stands[&1].n, 2);
        p.step(&[slot(1, draw(2))], 3.4, &|_, _| true);
        assert_eq!((p.stands[&1].n, p.stats.changing), (1, 0), "both over: it stands as it is");
    }

    /// FINE-PLANTS-4: changes faster than a third of a change's length share the chain's last
    /// place: the newest waiting replaces any older one, and joins once the gap has passed; a
    /// full chain waits for its oldest change to end.
    #[test]
    fn a_newer_state_replaces_one_waiting_and_a_full_chain_waits() {
        let mut p = plants(8);
        p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
        p.step(&[slot(1, draw(1))], 1.0, &|_, _| true);
        p.step(&[slot(1, draw(2))], 1.1, &|_, _| true);
        assert_eq!(p.stands[&1].n, 3);
        // One place left, and the last change began 0.1 s ago (the gap is 2/3 s): it waits.
        p.step(&[slot(1, draw(3))], 1.2, &|_, _| true);
        p.step(&[slot(1, draw(4))], 1.3, &|_, _| true);
        assert_eq!(p.stands[&1].n, 3, "waiting");
        p.step(&[slot(1, draw(4))], 1.8, &|_, _| true);
        let t = p.stands[&1];
        assert_eq!(t.n, 4);
        assert_eq!(t.last().map(|d| d.req.shape.step), Some(4), "the newest joined, not the one it replaced");
        // Full: a fifth waits until the oldest change (begun 1.0) ends at 3.0.
        p.step(&[slot(1, draw(5))], 2.0, &|_, _| true);
        assert_eq!(p.stands[&1].last().map(|d| d.req.shape.step), Some(4));
        p.step(&[slot(1, draw(5))], 3.05, &|_, _| true);
        assert_eq!(p.stands[&1].last().map(|d| d.req.shape.step), Some(5), "joined once a place came free");
    }

    /// FINE-PLANTS-8: a state asked for and still building (here: marked building, as another
    /// thread's would be) that the stand no longer wants does not join when it lands; the
    /// state it wants then does.
    #[test]
    fn a_model_landing_for_a_state_no_longer_wanted_does_not_join() {
        let mut p = plants(8);
        p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
        let old = Key::of(&[Some(Req::of(&draw(0))), Some(Req::of(&draw(1)))]).unwrap().0;
        p.models.insert(old, Entry { state: State::Pending, slot: None, used: 0 });
        p.step(&[slot(1, draw(1))], 1.0, &|_, _| true);
        p.step(&[slot(1, draw(2))], 1.1, &|_, _| true);
        assert_eq!(p.stands[&1].n, 1, "fixture: waiting on the building model");
        let built = (p.builder)(&old);
        p.landed(old, built);
        p.step(&[slot(1, draw(2))], 1.2, &|_, _| true);
        let steps: Vec<Option<u16>> = p.stands[&1].chain().iter().map(|l| l.drawn.map(|d| d.req.shape.step)).collect();
        assert_eq!(steps, vec![Some(0), Some(2)], "only the state wanted now joins");
    }

    /// FINE-GLOW: a change's glow comes on over the colour fade, as the stand's coarse cells
    /// blend their glow (Wrysk 2026-12-08: "4 s for both"), not over `emit_fade_s`; and a
    /// change has landed once the longer of the shape's and the colour's fade is over.
    #[test]
    fn the_glow_eases_over_the_colour_fade() {
        let t = Timing { fade_s: 2.0, grow_s: 0.35, jitter: 0.3, colour_fade_s: 4.0, centre_out: false, hand_s: 0.4 };
        assert_eq!(t.pass().glow_fade_s, 4.0);
        assert_eq!(t.landed(), 4.0);
        let short = Timing { colour_fade_s: 0.5, ..t };
        assert_eq!(short.pass().glow_fade_s, 0.5);
        assert_eq!(short.landed(), 2.0);
    }

    /// GLOW-HAZE: a stand's glow strength in the bloom is its species' from
    /// `render.fine.plant_glow_haze` (names no species has left out), 1 for a species not listed.
    #[test]
    fn a_stands_glow_haze_is_its_species() {
        let cfg = FineConfig { plant_glow_haze: [("siphonreed".to_string(), 2.5), ("nothing".to_string(), 7.0)].into(), ..FineConfig::default() };
        let haze = glow_haze_of(&cfg);
        assert_eq!(haze.len(), 1);
        assert_eq!(haze.get(&Species::Siphonreed), Some(&2.5));
        let morph = |p: &FinePlants| match p.instances(0, 2.0, false, 1.0, &|_, _| 1.0)[0].place {
            FinePlace::Grown { morph, .. } => morph,
            _ => unreachable!(),
        };
        let mut p = plants(8);
        p.step(&[slot(1, draw(0))], 0.0, &|_, _| true);
        assert_eq!(morph(&p).haze, 1.0, "not set: 1");
        p.set_glow_haze(haze);
        assert_eq!(morph(&p).haze, 2.5);
        p.set_glow_haze([(Species::Glowcap, 5.0)].into_iter().collect());
        assert_eq!(morph(&p).haze, 1.0, "another species listed: 1");
    }

    /// FINE-PLANTS-4: the colours' shares are layered as the changes are: each newer state
    /// fades in over the colour fade from its start, the older ones' shares shrink by it, and
    /// they always sum to one.
    #[test]
    fn each_newer_states_colour_fades_in_over_the_mix_before_it() {
        let mut p = plants(8);
        let looked = |look: u8| FineDraw { look, ..draw(0) };
        p.step(&[slot(1, looked(0))], 0.0, &|_, _| true);
        p.step(&[slot(1, looked(1))], 1.0, &|_, _| true);
        p.step(&[slot(1, looked(2))], 1.5, &|_, _| true);
        let FinePlace::Grown { morph, .. } = p.instances(0, 2.0, false, 2.0, &|_, _| 1.0)[0].place else { unreachable!() };
        assert_eq!((morph.count, morph.stride), (3, 1), "a look's change needs no other model");
        let w: Vec<f32> = morph.states[..3].iter().map(|s| s.weight).collect();
        // Colour fade 2 s: the second state half in at 2.0, the third a quarter.
        assert!((w[2] - 0.25).abs() < 1e-5 && (w[1] - 0.5 * 0.75).abs() < 1e-5 && (w[0] - 0.5 * 0.75).abs() < 1e-5, "{w:?}");
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    }
}
