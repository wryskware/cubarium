//! **COVER-WIRE: the accepted ground cover in the game** (`[render.meadow] cover_looks`).
//!
//! Wrysk accepted the new ground cover in the capture tool (2026-12-04): the AG-8 meadow
//! (painted sickle blades, two coarser clump levels, drifting gust layers and the light
//! sheen, `cubarium_gpu::wgpu_backend::render_core::meadow`) for springturf, and the AM-4
//! velvetpad and SC-4-large stonecushion moss bricks through the same layered levels. This
//! module is the game's feed of them, ported from the capture
//! (`examples/cover_look_capture.rs`: `face_of`, `colours`, `brick`, `moss_brick`, `groups`,
//! `paint_ground`), the looks themselves untouched:
//!
//! - [`CoverReader`], on the simulation's thread (the snapshot copier): every covered face
//!   of the three species, read from the live flora (field stocks and any stands of them),
//!   each with the solid voxels around it ([`CoverFace::solid`]) that the bricks drop cells
//!   into. Re-read once a plant step (and on an edit while the world stands still), so a
//!   cover that spreads, is grazed or dies changes the picture within a plant step.
//! - [`build`], off the presenter (a thread of its own, [`CoverBuilder`]): the faces in
//!   8 x 8-column bricks per species, each brick's three levels (eighth, quarter and half
//!   voxel) and the ground paint. A brick whose cells did not change keeps its model
//!   ([`BrickCache`]): growth between plant steps that moves no cell builds nothing.
//!
//! The render core draws what this hands it: the bricks as [`FinePlace::Meadow`] fine
//! instances and the paint through `RenderCore::set_ground`. With the switch off none of
//! this runs and the tufts are drawn as before.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use anyhow::{Result, anyhow};
use cubarium_gpu::fine::{Colour, Fill, Grid, Level as FineLevel, Model, ModelSpec};
use cubarium_gpu::wgpu_backend::render_core::meadow::{GroundPaint, GroundQuarters, GroundWords};
use cubarium_gpu::wgpu_backend::render_core::{FineInstance, FinePlace};
use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraConfig, FloraView, Site, Species, Stand};
use rustc_hash::{FxHashMap, FxHasher};

use super::cover_looks::{self, Colours, CoverLook, Env, FaceIn, Level, NO_GROUND, Neighbours};
use super::cover_looks::moss::cushions::{self, Cushions};
use super::cover_looks::meadow::{self, Meadow};
use cubarium_voxel::registry::CoverDrape;

/// COVER-DRAPE: a tread's cover drawn down over the riser below its edge.
#[path = "cover_drape.rs"]
pub mod drape;

/// The species this feed draws, in its look order.
pub const SPECIES: [Species; 3] = [Species::Springturf, Species::Velvetpad, Species::Stonecushion];

/// The accepted looks' names, in [`SPECIES`] order (`cover_looks`' presets).
pub const LOOKS: [&str; 3] = ["AG-8", "AM-4", "SC-4-large"];

/// Columns along a brick's edge: the accepted films' near bricks (`--near-brick 8`).
pub const BRICK: u32 = 8;
/// Rows of support `y` a brick spans (the capture's near band).
pub const BAND: u32 = 24;

/// The top bits of a cover brick's fine-instance key: beside the animals' figure ids, the
/// plants' `1 << 63` and the buildings' `1 << 62`.
pub const KEY: u64 = 1 << 61;

/// Whether `species` is drawn by this feed when the switch is on.
pub fn drawn(species: Species) -> bool {
    SPECIES.contains(&species)
}

/// One covered face and the solid voxels around it: bit `dy * 9 + (dz + 1) * 3 + (dx + 1)`
/// is the voxel at `(x + dx, y + dy, z + dz)` from the support, `dx, dz` in `-1..=1`, `dy` in
/// `0..4` (the support's row and the three above, where the cells and their contact faces
/// fall). A voxel outside the world (past a closed `z` edge, above the top) reads solid.
///
/// COVER-DRAPE: above the mask's 36 bits, the sides whose riser the face's cover is drawn
/// over (bits [`drape::SHIFT`]`..+4`, in [`drape::SIDES`] order) and how ([`drape::FOLD`]);
/// all clear with the drape off. Kept in this word so every cache keyed on it follows them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverFace {
    pub face: FaceIn,
    pub solid: u64,
}

impl CoverFace {
    /// Whether the voxel `(dx, dy, dz)` from the support is solid, or outside the mask
    /// (`None`: never looked up by the cells, which stay within it).
    pub fn solid_at(&self, dx: i32, dy: i32, dz: i32) -> Option<bool> {
        if !(-1..=1).contains(&dx) || !(-1..=1).contains(&dz) || !(0..4).contains(&dy) {
            return None;
        }
        Some((self.solid >> (dy * 9 + (dz + 1) * 3 + (dx + 1))) & 1 == 1)
    }

    /// COVER-DRAPE: the sides draped, a bit each in [`drape::SIDES`] order.
    pub fn drape_sides(&self) -> u8 {
        ((self.solid >> drape::SHIFT) & 15) as u8
    }

    /// COVER-DRAPE: how the draped sides are drawn.
    pub fn drape_way(&self) -> CoverDrape {
        match (self.drape_sides(), self.solid & drape::FOLD != 0) {
            (0, _) => CoverDrape::Off,
            (_, true) => CoverDrape::Fold,
            (_, false) => CoverDrape::Hang,
        }
    }
}

/// Every covered face of the drawn species as of one read, and the world's shape.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoverFaces {
    pub faces: Vec<CoverFace>,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub wrap_z: bool,
    /// The flora tick read.
    pub tick: u64,
}

/// **The species' drawing colours** as the capture drew the accepted looks: the mosses'
/// accepted stand colours (`stand.rs`'s pad and cushion constants), the grass's the app's
/// model colours (`colours::plant`), each with its cured straw.
pub fn colours(config: &FloraConfig, species: Species) -> Colours {
    if matches!(species, Species::Velvetpad | Species::Stonecushion) {
        use super::stand as st;
        let (wood, crown, heart) = if species == Species::Velvetpad {
            (st::PAD_WOOD_SRGB, st::PAD_CROWN_SRGB, st::PAD_HEART_SRGB)
        } else {
            (st::CUSHION_WOOD_SRGB, st::CUSHION_CROWN_SRGB, st::CUSHION_HEART_SRGB)
        };
        let straw = config.species(species).cured_srgb;
        return Colours { wood, crown, heart, straw: if straw != 0 { straw } else { crown } };
    }
    use super::colours::{BANDS, cured, plant};
    use super::model::{Tag, named_index};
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

/// A stand as the field holds it on its own face (the capture's mapping): cover 1, fill,
/// size, cured, moisture, defence, stripped, parcel.
pub fn face_of(config: &FloraConfig, s: &Stand, colours: Colours) -> FaceIn {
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
        colours,
    }
}

/// The solid mask of [`CoverFace::solid`] around `site`.
pub fn solid_mask(view: &VoxelView<'_>, site: Site) -> u64 {
    let c = view.config;
    let mut mask = 0u64;
    for dy in 0..4i64 {
        for dz in -1i64..=1 {
            for dx in -1i64..=1 {
                let y = i64::from(site.y) + dy;
                let mut z = i64::from(site.z) + dz;
                if c.topology.wraps_z() {
                    z = z.rem_euclid(i64::from(c.depth));
                }
                let solid = if y < 0 || y >= i64::from(c.height) || z < 0 || z >= i64::from(c.depth) {
                    true
                } else {
                    view.is_solid(i64::from(site.x) + dx, y as u32, z as u32)
                };
                if solid {
                    mask |= 1 << (dy * 9 + (dz + 1) * 3 + (dx + 1));
                }
            }
        }
    }
    mask
}

/// **Every covered face of the drawn species** in `flora`: its stands of them (cover 1) and
/// its field stocks with cover, as the capture's `Faces::of` reads them.
pub fn read(view: &VoxelView<'_>, flora: FloraView<'_>) -> CoverFaces {
    use rayon::prelude::*;
    let config = flora.config;
    let colours: [Colours; 3] = SPECIES.map(|s| colours(config, s));
    let colour_of = |s: Species| colours[SPECIES.iter().position(|&d| d == s).unwrap_or(0)];
    let mut faces: Vec<CoverFace> = flora.stands.iter()
        .filter(|s| drawn(s.species))
        .map(|s| CoverFace { face: face_of(config, s, colour_of(s.species)), solid: solid_mask(view, s.site) })
        .collect();
    let field = flora.field;
    let cells = field.cells();
    let from_field: Vec<CoverFace> = cells.par_iter().flat_map_iter(|cell| {
        let solid = solid_mask(view, cell.site);
        cell.stocks.iter().filter(|s| drawn(s.species) && s.cover > 0.0).map(move |stock| {
            let stand = cubarium_voxel_flora::groundcover::drawn_stand(config, cell, stock);
            let mut face = face_of(config, &stand, colour_of(stock.species));
            face.cover = stock.cover as f32;
            CoverFace { face, solid }
        })
    }).collect();
    faces.extend(from_field);
    faces.sort_by_key(|f| (f.face.site, f.face.species.index()));
    let c = view.config;
    CoverFaces { faces, width: c.width, height: c.height, depth: c.depth, wrap_z: c.topology.wraps_z(), tick: flora.tick }
}

/// **The faces as of the last plant step**, on the simulation's thread (the copier). Kept
/// between fills, re-read when a plant step has passed since the last read, when the world
/// is another, and on every fill at the tick of the last read (an edit to a paused world);
/// otherwise every fill hands out the same list.
#[derive(Default)]
pub struct CoverReader {
    faces: Option<Arc<CoverFaces>>,
    /// COVER-DRAPE: marks each read's draped sides ([`drape::DrapeReader`]; hang by default, Wrysk 2026-12-14).
    pub drape: drape::DrapeReader,
    /// The plant step, tick and world of the last read.
    step: u64,
    tick: u64,
    world: Option<u64>,
    /// Reads made (diagnostics and tests).
    pub reads: u64,
}

impl CoverReader {
    /// Forget the faces: the next fill reads again.
    pub fn reset(&mut self) {
        self.faces = None;
        self.drape.reset();
    }

    /// The faces for this fill, re-read when due.
    pub fn read(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, world: Option<u64>) -> Arc<CoverFaces> {
        let step = flora.tick / u64::from(flora.config.step_every.max(1));
        // COVER-PAUSED: a fill at the tick of the last read is an edit to a world standing
        // still (the session posts a paused world only when it was edited): read again
        // whatever moved. A stand placed or removed, or a dig beside the cover, moves no
        // field cursor, and a paused paint was seen to move none either.
        let due = match &self.faces {
            None => true,
            Some(_) => self.world != world || step != self.step || flora.tick <= self.tick,
        };
        if due {
            let mut faces = read(view, flora);
            self.drape.mark(view, &mut faces.faces);
            self.faces = Some(Arc::new(faces));
            self.reads += 1;
        }
        self.step = step;
        self.tick = flora.tick;
        self.world = world;
        self.faces.clone().expect("read above")
    }
}

/// The accepted looks with this world's wrap (their colour fields close around the ring).
pub struct Looks {
    pub meadow: Meadow,
    pub velvet: Cushions,
    pub stone: Cushions,
    /// The world shape they are for.
    pub shape: (u32, u32, bool),
}

impl Looks {
    pub fn for_world(width: u32, depth: u32, wrap_z: bool) -> Looks {
        let periods = [width, if wrap_z { depth } else { 0 }];
        let mut meadow = meadow::LAYERED;
        meadow.field.periods = periods;
        let preset = |id: &str| {
            let mut c = cushions::preset(id).expect("an accepted moss preset");
            c.field.periods = periods;
            c
        };
        Looks { meadow, velvet: preset(LOOKS[1]), stone: preset(LOOKS[2]), shape: (width, depth, wrap_z) }
    }

    /// The moss look of species index `i` ([`SPECIES`], 1 or 2).
    pub fn moss(&self, i: usize) -> &Cushions {
        if i == 1 { &self.velvet } else { &self.stone }
    }

    /// The look of species index `i` ([`SPECIES`]).
    pub fn look(&self, i: usize) -> &dyn CoverLook {
        match i {
            0 => &self.meadow,
            1 => &self.velvet,
            _ => &self.stone,
        }
    }
}

/// A brick: 8 x 8 columns of one species' faces within a band of support rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BrickKey {
    /// [`SPECIES`] index.
    pub look: u8,
    pub x: u32,
    pub z: u32,
    pub band: u32,
}

impl BrickKey {
    pub fn of(look: usize, site: Site) -> BrickKey {
        BrickKey { look: look as u8, x: site.x / BRICK * BRICK, z: site.z / BRICK * BRICK, band: site.y / BAND }
    }

    /// Its fine-instance key ([`KEY`]).
    pub fn id(&self) -> u64 {
        KEY | (u64::from(self.look) << 56) | (u64::from(self.x) << 32) | (u64::from(self.z) << 8) | u64::from(self.band & 0xff)
    }

    /// How the fine pass places its brick: the layered levels' distance blend, with the
    /// meadow's wind and sheen for the grass and still for the mosses (the capture's places).
    pub fn place(&self) -> FinePlace {
        FinePlace::Meadow { pos: [self.x as f32, 0.0, self.z as f32], layered: true, still: self.look != 0 }
    }

    /// Its brick's fine instance, its model at `model`.
    pub fn instance(&self, model: usize) -> FineInstance {
        FineInstance { key: self.id(), model, place: self.place() }
    }
}

/// One built brick.
#[derive(Clone, Debug)]
pub struct Brick {
    pub key: BrickKey,
    /// Its anchor (world voxels).
    pub pos: [f32; 3],
    pub model: Arc<Model>,
    /// The faces it holds.
    pub faces: usize,
    /// Their mean support `y`.
    pub y: f32,
}

impl Brick {
    /// How the fine pass places it ([`BrickKey::place`]).
    pub fn place(&self) -> FinePlace {
        self.key.place()
    }
}

/// The models kept from the last build, by brick: its cells' hash and its model (`None`:
/// the brick drew no cell).
#[derive(Default)]
pub struct BrickCache {
    bricks: FxHashMap<BrickKey, Kept>,
    looks: Option<Arc<Looks>>,
    /// COVER-CHURN (meter on only): the last build's faces by brick, to say what changed.
    seen: Option<BTreeMap<BrickKey, Vec<(CoverFace, Neighbours)>>>,
}

/// What a brick kept from its last build: the hash of its faces' visible inputs
/// ([`input_hash`]), its cells' hash, its model (`None`: no cell) and its faces' paint.
#[derive(Clone)]
struct Kept {
    input: u64,
    cells: u64,
    model: Option<Arc<Model>>,
    paint: Arc<BrickPaint>,
    /// Its faces' noise ([`BrickNoise`]) and the hash of their places it is for.
    sites: u64,
    noise: Option<Arc<BrickNoise>>,
}

/// **COVER-CHURN: what one build did, by counts** (the `cover` RENDER_METER event under
/// `CUBARIUM_FRAME_LOG`). Milliseconds are summed over the pool's threads.
#[derive(Clone, Debug, Default)]
pub struct BuildCounts {
    /// Bricks with faces, per look.
    pub bricks: [usize; 3],
    /// Bricks whose faces' raw inputs (every field, the neighbours and the solid mask) differ
    /// from the last build's, or that are new.
    pub changed: [usize; 3],
    /// Bricks whose faces' visible inputs changed (or that are new): their cells were made.
    pub cells_made: [usize; 3],
    /// Bricks whose cells were made and differed from the last build's (or are new).
    pub cells_changed: [usize; 3],
    /// Models made, and of those equal to the model they replace (meter on only).
    pub models: [usize; 3],
    pub models_equal: usize,
    /// Faces whose raw inputs differ from the last build's same face.
    pub faces_changed: usize,
    /// Faces whose visible inputs (those the look reads) differ.
    pub faces_visible: usize,
    /// Cells and model milliseconds per look.
    pub cells_ms_by: [f64; 3],
    pub model_ms_by: [f64; 3],
    /// Changed bricks by what changed (a brick counts once for each field that changed in
    /// any of its faces), meter on only; and the same for bricks whose cells changed.
    pub why: BTreeMap<&'static str, usize>,
    pub why_cells: BTreeMap<&'static str, usize>,
    /// The serial grouping (columns, neighbours), the ground paint, the cells, their hash,
    /// and the models.
    pub group_ms: f64,
    pub paint_ms: f64,
    pub cells_ms: f64,
    pub hash_ms: f64,
    pub model_ms: f64,
    /// Bricks whose noise was made (their faces' places changed, or new), its milliseconds,
    /// and the bytes of noise kept.
    pub noise_made: usize,
    pub noise_ms: f64,
    pub noise_bytes: usize,
    /// The bytes of paint kept.
    pub paint_bytes: usize,
    /// The whole build's wall time.
    pub wall_ms: f64,
    /// COVER-DRAPE: the faces' draped sides.
    pub drape_sides: usize,
}

/// What differs between a brick's last faces and its new ones, by field.
/// Returns the faces with any change and with a change the look reads (its visible inputs).
fn changes(look: u8, old: &[(CoverFace, Neighbours)], new: &[(CoverFace, Neighbours)], out: &mut Vec<&'static str>) -> (usize, usize) {
    out.clear();
    if old.len() != new.len() || old.iter().zip(new).any(|(a, b)| a.0.face.site != b.0.face.site) {
        out.push("faces");
        return (new.len(), new.len());
    }
    let (mut faces, mut visible) = (0, 0);
    let rim = |n: &Neighbours| [(1, 0), (1, 2), (0, 1), (2, 1)].map(|(z, x)| if n.rise[z][x] == 0 { n.cover[z][x] } else { 0.0 });
    for ((a, na), (b, nb)) in old.iter().zip(new) {
        let (f, g) = (&a.face, &b.face);
        let fields: [(&'static str, bool); 12] = [
            ("cover", f.cover != g.cover),
            ("fill", f.fill != g.fill),
            ("size", f.size != g.size),
            ("cured", f.cured != g.cured),
            ("colours", f.colours != g.colours),
            ("solid", a.solid != b.solid),
            ("moisture", f.moisture != g.moisture),
            ("defence", f.defence != g.defence),
            ("stripped", f.stripped != g.stripped),
            ("parcel", f.parcel != g.parcel),
            ("nb_rim", rim(na) != rim(nb)),
            ("nb_other", na != nb && rim(na) == rim(nb)),
        ];
        let mut any = false;
        visible += usize::from(fields[..6].iter().any(|f| f.1) || (look == 1 && fields[10].1));
        for (name, differs) in fields {
            if differs {
                any = true;
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        faces += usize::from(any);
    }
    (faces, visible)
}

/// COVER-CHURN (diagnostics): `faces` as plain little-endian words, for an offline build of
/// a real world's bricks (`load_faces`): the shape and tick, then per face its site, look
/// index, every input and its solid mask.
pub fn dump_faces(faces: &CoverFaces) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + faces.faces.len() * 72);
    for w in [faces.width, faces.height, faces.depth, u32::from(faces.wrap_z)] {
        out.extend(w.to_le_bytes());
    }
    out.extend(faces.tick.to_le_bytes());
    out.extend((faces.faces.len() as u64).to_le_bytes());
    for cf in &faces.faces {
        let f = &cf.face;
        let look = SPECIES.iter().position(|&s| s == f.species).unwrap_or(0) as u32;
        let c = f.colours;
        for w in [f.site.x, f.site.y, f.site.z, look, f.cover.to_bits(), f.fill.to_bits(), f.size.to_bits(), u32::from(f.cured),
            f.moisture.to_bits(), f.defence.to_bits(), u32::from(f.stripped), f.parcel.to_bits(), c.wood, c.crown, c.heart, c.straw] {
            out.extend(w.to_le_bytes());
        }
        out.extend(cf.solid.to_le_bytes());
    }
    out
}

/// The faces [`dump_faces`] wrote (`None`: not such a dump).
pub fn load_faces(bytes: &[u8]) -> Option<CoverFaces> {
    let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().expect("4")));
    let u64_at = |i: usize| bytes.get(i..i + 8).map(|b| u64::from_le_bytes(b.try_into().expect("8")));
    let n = u64_at(24)? as usize;
    let mut faces = Vec::with_capacity(n);
    for k in 0..n {
        let at = 32 + k * 72;
        let w = |j: usize| u32_at(at + 4 * j);
        let f = |j: usize| w(j).map(f32::from_bits);
        let face = FaceIn {
            site: Site { x: w(0)?, y: w(1)?, z: w(2)? },
            species: *SPECIES.get(w(3)? as usize)?,
            cover: f(4)?, fill: f(5)?, size: f(6)?, cured: w(7)? != 0, moisture: f(8)?, defence: f(9)?, stripped: w(10)? != 0,
            parcel: f(11)?,
            colours: Colours { wood: w(12)?, crown: w(13)?, heart: w(14)?, straw: w(15)? },
        };
        faces.push(CoverFace { face, solid: u64_at(at + 64)? });
    }
    Some(CoverFaces { faces, width: u32_at(0)?, height: u32_at(4)?, depth: u32_at(8)?, wrap_z: u32_at(12)? != 0, tick: u64_at(16)? })
}

/// Whether the frame log (and so the cover meter) is on.
fn meter_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_FRAME_LOG").is_some())
}

/// One build's output.
#[derive(Clone, Default)]
pub struct Built {
    /// Every brick with cells, in key order.
    pub bricks: Vec<Brick>,
    /// The meadow's flat paint and the mosses' quarter paint, for `RenderCore::set_ground`.
    pub flat: Vec<GroundPaint>,
    pub quarters: Vec<GroundQuarters>,
    /// FINE-SPIKE: the paint packed into the core's ground table on the build's thread, when
    /// the builder was told the world's size ([`CoverBuilder::poll`]).
    pub ground: Option<GroundWords>,
    /// Bricks whose model was made afresh, and kept from the last build.
    pub rebuilt: usize,
    pub reused: usize,
    /// The faces built from.
    pub faces: usize,
    /// The flora tick of the faces.
    pub tick: u64,
    /// COVER-CHURN: what the build did, by counts.
    pub counts: BuildCounts,
}

impl Built {
    /// The device bytes of the bricks' faces (all levels).
    pub fn model_bytes(&self) -> usize {
        self.bricks.iter().flat_map(|b| &b.model.levels).map(FineLevel::bytes).sum()
    }

    /// One line for the log: per look its faces and bricks and its fullest brick's middle,
    /// and the bricks' device bytes.
    pub fn summary(&self) -> String {
        let mut out = format!("{} faces (tick {})", self.faces, self.tick);
        for (i, name) in LOOKS.iter().enumerate() {
            let mine = self.bricks.iter().filter(|b| usize::from(b.key.look) == i);
            let (n, faces) = mine.clone().fold((0, 0), |(n, f), b| (n + 1, f + b.faces));
            let full = mine.max_by_key(|b| b.faces).map_or_else(String::new, |b|
                format!(" fullest at ({:.0}, {:.0}, {:.0})", b.pos[0] + BRICK as f32 / 2.0, b.y + 1.0, b.pos[2] + BRICK as f32 / 2.0));
            out += &format!("; {name}: {faces} faces in {n} bricks{full}");
        }
        if self.counts.drape_sides > 0 {
            out += &format!("; drape: {} sides", self.counts.drape_sides);
        }
        out + &format!("; {:.1} MB of faces", self.model_bytes() as f64 / 1e6)
    }
}

/// Each species' faces by column (support `y`, cover), for their neighbours. COVER-CHURN:
/// held dense over the world's columns (each column's faces in the faces' order, as a map of
/// lists held them); a face off the world's columns is never asked for and is left out.
struct Columns {
    /// Per look: per column `x + width z` its first entry, and one past its last.
    start: [Vec<u32>; 3],
    /// Per look: the columns' faces, column after column.
    entries: [Vec<(u32, f32)>; 3],
    width: u32,
    depth: u32,
    wrap_z: bool,
}

impl Columns {
    fn of(faces: &CoverFaces) -> Columns {
        let n = faces.width as usize * faces.depth as usize;
        let column = |f: &CoverFace| (f.face.site.x < faces.width && f.face.site.z < faces.depth)
            .then(|| f.face.site.x as usize + faces.width as usize * f.face.site.z as usize);
        let mut start: [Vec<u32>; 3] = std::array::from_fn(|_| vec![0u32; n + 1]);
        let mut used = [false; 3];
        for f in &faces.faces {
            if let Some(i) = SPECIES.iter().position(|&s| s == f.face.species) && let Some(c) = column(f) {
                start[i][c + 1] += 1;
                used[i] = true;
            }
        }
        let mut entries: [Vec<(u32, f32)>; 3] = Default::default();
        for i in 0..3 {
            if !used[i] {
                start[i] = Vec::new();
                continue;
            }
            for c in 0..n {
                start[i][c + 1] += start[i][c];
            }
            entries[i] = vec![(0, 0.0); start[i][n] as usize];
        }
        let mut next = start.clone();
        for f in &faces.faces {
            if let Some(i) = SPECIES.iter().position(|&s| s == f.face.species) && let Some(c) = column(f) {
                entries[i][next[i][c] as usize] = (f.face.site.y, f.face.cover);
                next[i][c] += 1;
            }
        }
        Columns { start, entries, width: faces.width, depth: faces.depth, wrap_z: faces.wrap_z }
    }

    /// The faces of `look` on column `(x, z)`, in the faces' order.
    fn column(&self, look: usize, x: u32, z: u32) -> &[(u32, f32)] {
        let start = &self.start[look];
        if start.is_empty() {
            return &[];
        }
        let c = x as usize + self.width as usize * z as usize;
        &self.entries[look][start[c] as usize..start[c + 1] as usize]
    }

    /// The same species' cover and rise on the eight columns around `f` (the capture's
    /// `Faces::neighbours`, per species as [`Neighbours`] says).
    fn neighbours(&self, look: usize, f: &FaceIn) -> Neighbours {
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
                if let Some(&(y, c)) = self.column(look, x, z as u32).iter().min_by_key(|(y, _)| y.abs_diff(f.site.y))
                {
                    n.cover[(dz + 1) as usize][(dx + 1) as usize] = c;
                    n.rise[(dz + 1) as usize][(dx + 1) as usize] = (y as i64 - f.site.y as i64).clamp(-127, 127) as i8;
                }
            }
        }
        n
    }
}

/// The solid voxels a brick's faces know, by world voxel (`x` unwrapped as the brick's cells
/// are, `z` unwrapped too): what the capture asked the world view. COVER-CHURN: held dense
/// over the faces' box (a later face's word for a voxel wins, as it did in a map).
struct Solid {
    lo: [i32; 3],
    dims: [i32; 3],
    /// Per voxel of the box: 0 unknown (open), 1 open, 2 solid.
    known: Vec<u8>,
}

impl Solid {
    /// No voxel known.
    #[cfg(test)]
    fn open() -> Solid {
        Solid { lo: [0; 3], dims: [0; 3], known: Vec::new() }
    }

    fn of(faces: &[(CoverFace, Neighbours)]) -> Solid {
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for (f, _) in faces {
            let s = f.face.site;
            let p = [s.x as i32, s.y as i32, s.z as i32];
            for a in 0..3 {
                lo[a] = lo[a].min(p[a] + if a == 1 { 0 } else { -1 });
                hi[a] = hi[a].max(p[a] + if a == 1 { 3 } else { 1 });
            }
        }
        if faces.is_empty() {
            return Solid { lo: [0; 3], dims: [0; 3], known: Vec::new() };
        }
        let dims = [0, 1, 2].map(|a| hi[a] - lo[a] + 1);
        let mut solid = Solid { lo, dims, known: vec![0; (dims[0] * dims[1] * dims[2]) as usize] };
        for (f, _) in faces {
            let s = f.face.site;
            for dy in 0..4 {
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        let at = f.solid_at(dx, dy, dz).unwrap_or(false);
                        let i = solid.index(s.x as i32 + dx, s.y as i32 + dy, s.z as i32 + dz).expect("inside the faces' box");
                        solid.known[i] = 1 + u8::from(at);
                    }
                }
            }
        }
        solid
    }

    fn index(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let d = [x - self.lo[0], y - self.lo[1], z - self.lo[2]];
        if (0..3).any(|a| d[a] < 0 || d[a] >= self.dims[a]) {
            return None;
        }
        Some((d[0] + self.dims[0] * (d[1] + self.dims[1] * d[2])) as usize)
    }

    /// Whether the world voxel is solid; a voxel no face knows is open.
    fn at(&self, x: i32, y: i32, z: i32) -> bool {
        self.index(x, y, z).is_some_and(|i| self.known[i] == 2)
    }
}

/// A brick's cells per level, `(scale, cells)`: positions in the level's cells relative to
/// the brick's corner (`y` absolute), sRGB, and the tag byte.
type LevelCells = Vec<(i32, Vec<([i32; 3], u32, u8)>)>;

/// The capture's `brick` cells for the layered meadow at every level (eighth, quarter, half,
/// and whole voxel for FAR-LOOKS' coarser far level).
/// With `noise` (the faces' [`Meadow::noise`], in their order) the drawing reads it; without,
/// the look's own rule draws (the reference).
fn meadow_cells(m: &Meadow, faces: &[(CoverFace, Neighbours)], noise: Option<&[[f32; 3]]>, env: &Env<'_>, key: BrickKey, shape: (u32, u32, bool), solid: &Solid) -> LevelCells {
    let (_, depth, wrap_z) = shape;
    let mut out = Vec::new();
    let mut levels = Vec::new();
    // COVER-DRAPE: each draped side's near cells, from its tread's (the coarser levels' too).
    let mut drapes: Vec<(usize, Vec<cover_looks::Cell>)> = Vec::new();
    let mut coarse = Vec::new();
    for s in [8, 4, 2, 1] {
        let mut cells = Vec::new();
        let mut draped = Vec::new();
        for (n, (cf, nb)) in faces.iter().enumerate() {
            let f = &cf.face;
            out.clear();
            match (noise, s < 8) {
                (Some(noise), true) => m.clump_with(f, s, &noise[n], &mut out),
                (Some(noise), false) => m.cells_with(f, &noise[n], &mut out),
                (None, true) => m.clump(f, s, &mut out),
                (None, false) => m.cells(f, nb, Level::Near, env, &mut out),
            }
            for cell in &out {
                let Some(p) = brick_cell(cf, s, cell, key, depth, wrap_z, solid) else { continue };
                // Four bits for height, two for sickle tips crossing the support edge.
                let mut tag = cell.at[1] as u8;
                tag |= u8::from(!(0..s).contains(&cell.at[0])) << 4;
                tag |= u8::from(!(0..s).contains(&cell.at[2])) << 5;
                cells.push((p, cell.rgb, tag));
            }
            let sides = cf.drape_sides();
            if sides == 0 {
                continue;
            }
            for (side, &(dx, dz)) in drape::SIDES.iter().enumerate().filter(|(k, _)| sides & (1 << k) != 0) {
                match s {
                    8 => {
                        let mut near = Vec::new();
                        drape::near_cells(cf.drape_way(), f.site, side, &out, f.cover, &mut near);
                        drapes.push((n, near));
                    }
                    // The far block: the tread's own, in front of the riser (no lean).
                    1 => if let Some(c) = out.first() {
                        let cell = cover_looks::Cell { at: [dx, -1, dz], rgb: c.rgb };
                        if let Some(p) = brick_cell(cf, 1, &cell, key, depth, wrap_z, solid) {
                            draped.push((p, cell.rgb, 0));
                        }
                    },
                    _ => {}
                }
            }
        }
        // The drape's cells after every tread's: where they meet a lower tread's, its own win.
        if s != 1 {
            for (n, near) in &drapes {
                let cf = &faces[*n].0;
                let level: &[cover_looks::Cell] = if s == 8 {
                    near
                } else {
                    coarse.clear();
                    drape::coarsen(near, s, &mut coarse);
                    &coarse
                };
                for cell in level {
                    let Some(p) = brick_cell(cf, s, cell, key, depth, wrap_z, solid) else { continue };
                    // Height 0 (still); off its tread's column, the edge bit leans it back
                    // into the support as the levels blend.
                    let tag = (u8::from(!(0..s).contains(&cell.at[0])) << 4) | (u8::from(!(0..s).contains(&cell.at[2])) << 5);
                    draped.push((p, cell.rgb, tag));
                }
            }
        }
        cells.extend(draped);
        if !cells.is_empty() {
            levels.push((s, cells));
        }
    }
    levels
}

/// A face's cell at scale `s` as a brick's (relative to the brick's corner, `y` absolute), or
/// `None` where its world voxel is solid or off the world: never through the ground.
fn brick_cell(cf: &CoverFace, s: i32, cell: &cover_looks::Cell, key: BrickKey, depth: u32, wrap_z: bool, solid: &Solid) -> Option<[i32; 3]> {
    let f = &cf.face;
    let p = [f.site.x as i32 * s + cell.at[0], (f.site.y as i32 + 1) * s + cell.at[1], f.site.z as i32 * s + cell.at[2]];
    let (wx, wy, wz) = (p[0].div_euclid(s), p[1].div_euclid(s), p[2].div_euclid(s));
    let zw = if wrap_z { wz.rem_euclid(depth as i32) } else { wz };
    if wy < 0 || zw < 0 || zw >= depth as i32 || solid.at(wx, wy, wz) {
        return None;
    }
    Some([p[0] - key.x as i32 * s, p[1], p[2] - key.z as i32 * s])
}

/// The capture's `moss_brick` eighth cells (its coarse levels are made from them).
/// With `noise` (the faces' [`cushions::Noise`], in their order) the drawing reads it;
/// without, the look's own rule draws (the reference).
fn moss_cells(look: &Cushions, faces: &[(CoverFace, Neighbours)], noise: Option<&[cushions::Noise]>, env: &Env<'_>, key: BrickKey, shape: (u32, u32, bool), solid: &Solid) -> LevelCells {
    let (_, depth, wrap_z) = shape;
    let s = cover_looks::NEAR;
    let mut out = Vec::new();
    let mut cells = Vec::new();
    let mut draped = Vec::new();
    let mut near = Vec::new();
    for (n, (cf, nb)) in faces.iter().enumerate() {
        let f = &cf.face;
        out.clear();
        match noise {
            Some(noise) => look.cells_with(f, nb, &noise[n], &mut out),
            None => look.cells(f, nb, Level::Near, env, &mut out),
        }
        for cell in &out {
            let Some(p) = brick_cell(cf, s, cell, key, depth, wrap_z, solid) else { continue };
            cells.push((p, cell.rgb, cell.at[1].clamp(0, 15) as u8));
        }
        // COVER-DRAPE: the draped sides' cells (height 0), after every tread's.
        let sides = cf.drape_sides();
        for side in (0..4).filter(|k| sides & (1 << k) != 0) {
            near.clear();
            drape::near_cells(cf.drape_way(), f.site, side, &out, f.cover, &mut near);
            draped.extend(near.iter().filter_map(|cell| brick_cell(cf, s, cell, key, depth, wrap_z, solid).map(|p| (p, cell.rgb, 0u8))));
        }
    }
    cells.extend(draped);
    if cells.is_empty() { Vec::new() } else { vec![(s, cells)] }
}

/// The palette index of each cell's colour, the palette grown as new colours come.
fn grid_of(cells: &[([i32; 3], u32, u8)], palette: &mut Vec<u32>, index: &mut FxHashMap<u32, u16>) -> Grid {
    // COVER-CHURN: a column's cells mostly share a colour; the last one's index is kept.
    let mut last: Option<(u32, u16)> = None;
    Grid::from_cells(cells.iter().map(|&(p, rgb, height)| {
        let i = match last {
            Some((c, i)) if c == rgb => i,
            _ => *index.entry(rgb).or_insert_with(|| {
                palette.push(rgb);
                (palette.len() - 1) as u16
            }),
        };
        last = Some((rgb, i));
        (p, i, height)
    }))
}

fn palette_colours(palette: &[u32]) -> Vec<Colour> {
    palette.iter().map(|&rgb| Colour { base: crate::present::srgb_linear(rgb), emit: None }).collect()
}

/// The capture's meadow model: one painted level per scale, merged finest first.
fn meadow_model(name: &str, levels: &LevelCells) -> Result<Model> {
    let mut palette = Vec::new();
    let mut index = FxHashMap::default();
    let grids: Vec<(i32, Grid)> = levels.iter().map(|(s, cells)| (*s, grid_of(cells, &mut palette, &mut index))).collect();
    let colours = palette_colours(&palette);
    let mut model: Option<Model> = None;
    for (s, grid) in grids {
        let spec = ModelSpec {
            name: name.into(),
            finest: 1.0 / s as f32,
            anchor: [0.0; 3],
            levels: 1,
            fill: Fill::Ball,
            // Keep the joint faces revealed by sliding adjacent fine tiers.
            // Their bone bytes carry heights, and the draw itself is unrigged.
            rigged: s == 8,
        };
        let mut m = Model::build(&spec, grid, colours.clone()).map_err(|e| anyhow!("{name}: {e}"))?;
        m.rigged = false;
        model = Some(match model {
            None => m,
            Some(mut a) => {
                // Keep the base three levels' bounds identical so `cover_far_px = 0` leaves
                // culling and level projection unchanged.
                if s >= 2 {
                    let d = ((a.centre[0] - m.centre[0]).powi(2) + (a.centre[1] - m.centre[1]).powi(2) + (a.centre[2] - m.centre[2]).powi(2)).sqrt();
                    a.radius = a.radius.max(d + m.radius);
                    a.top = a.top.max(m.top);
                }
                a.levels.extend(m.levels);
                a
            }
        });
    }
    model.ok_or_else(|| anyhow!("{name}: no level"))
}

/// When a group of fine cubes becomes one coarse cube, its internal side material usually
/// wins the volume vote: the capture colours each coarse upward face from the actual upward
/// faces in that volume (LOOK-MOSS), keeping the darker sides and all geometry.
fn moss_crown_colours(model: &mut Model) {
    let Some((fine, coarser)) = model.levels.split_first_mut() else { return; };
    let index = |word: u32, origin: [i32; 3]| {
        { let v = cubarium_gpu::fine::word_voxel(word); std::array::from_fn(|i| origin[i] + v[i] as i32) }
    };
    let origin = fine.origin.map(|v| (v / fine.size).round() as i32);
    // COVER-CHURN: each sample's order key (its colour's luminance, then its palette index):
    // the coarse top takes the middle one (`len / 2`) of its samples in this order, which
    // depends on the samples alone, not on their order. Gathered by a counting pass over the
    // coarse box in place of a map of lists.
    let key = |i: u16| {
        let [r, g, b] = model.palette[usize::from(i)].base;
        ((0.2126 * r + 0.7152 * g + 0.0722 * b).to_bits(), i)
    };
    let fine_tops: Vec<([i32; 3], (u32, u16))> = fine.faces.iter()
        .filter(|&&[word, _]| cubarium_gpu::fine::word_face(word) == 3)
        .map(|&[word, material]| (index(word, origin), key((material & 0xfff) as u16)))
        .collect();
    // Each coarse voxel's samples gathered by a counting pass over the level's box.
    let (mut starts, mut samples) = (Vec::new(), vec![(0u32, 0u16); fine_tops.len()]);
    for (k, level) in coarser.iter_mut().enumerate() {
        let scale = 1 << (k + 1);
        let lo = level.origin.map(|v| (v / level.size).round() as i32);
        let dims = level.dims.map(|d| d as i32);
        let slot = |at: [i32; 3]| {
            let d = [at[0] - lo[0], at[1] - lo[1], at[2] - lo[2]];
            ((0..3).all(|a| d[a] >= 0 && d[a] < dims[a])).then(|| (d[0] + dims[0] * (d[1] + dims[1] * d[2])) as usize)
        };
        starts.clear();
        starts.resize((dims[0] * dims[1] * dims[2]) as usize + 1, 0u32);
        for &(at, _) in &fine_tops {
            if let Some(s) = slot(at.map(|a| a.div_euclid(scale))) {
                starts[s + 1] += 1;
            }
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        for &(at, key) in &fine_tops {
            if let Some(s) = slot(at.map(|a| a.div_euclid(scale))) {
                samples[next[s] as usize] = key;
                next[s] += 1;
            }
        }
        for [word, material] in &mut level.faces {
            if cubarium_gpu::fine::word_face(*word) != 3 { continue; }
            let Some(s) = slot(index(*word, lo)) else { continue };
            let mine = &mut samples[starts[s] as usize..starts[s + 1] as usize];
            if !mine.is_empty() {
                let mid = mine.len() / 2;
                let (_, &mut (_, palette_index), _) = mine.select_nth_unstable(mid);
                *material = (*material & !0xfff) | u32::from(palette_index);
            }
        }
    }
}

/// The capture's moss model through the layered levels: the eighths and the quarter and half
/// levels made from them (coarse occupancy `occupancy`, coarse tops coloured from the fine
/// tops), each coarse voxel's bone byte its height in its own level's cells, the buried
/// contact faces dropped, and a coarser one-voxel level for FAR-LOOKS (omitted when off).
fn moss_model(name: &str, occupancy: f32, levels: &LevelCells, key: BrickKey, solid: &Solid) -> Result<Model> {
    let cells = &levels[0].1;
    let s = cover_looks::NEAR;
    let mut palette = Vec::new();
    let mut index = FxHashMap::default();
    let grid = grid_of(cells, &mut palette, &mut index);
    let colours = palette_colours(&palette);
    let spec = ModelSpec { name: name.into(), finest: 1.0 / s as f32, anchor: [0.0; 3], levels: 3,
        fill: Fill::Cover(occupancy), rigged: false };
    // The contact face of a cube sitting directly on its support is buried (LOOK-MOSS): its
    // finest level is made without them (COVER-CHURN: made and then dropped before).
    let buried = |level: usize, min: [i32; 3], v: [u32; 3], face: u32| {
        if level != 0 || face != 2 { return false; }
        let y = min[1] + v[1] as i32;
        if y % 8 != 0 || y < 8 { return false; }
        let x = key.x as i32 + (min[0] + v[0] as i32).div_euclid(8);
        let z = key.z as i32 + (min[2] + v[2] as i32).div_euclid(8);
        solid.at(x, y / 8 - 1, z)
    };
    let (mut model, half) = Model::build_with_last_grid_where(&spec, grid, colours.clone(), |k, min, v, f| !buried(k, min, v, f))
        .map_err(|e| anyhow!("{name}: {e}"))?;
    // Build the one-voxel level separately so `model.centre`, `model.radius`, and `model.top`
    // remain bit-for-bit identical to the three-level model when `cover_far_px = 0`.
    // Halve the volume occupancy threshold because moss sits flat on its support: doubling
    // the cell height from 0.5 to 1.0 halves the fraction of the cube height a sheet fills.
    let far_grid = half.downsample();
    let far_spec = ModelSpec { name: name.into(), finest: 1.0, anchor: [0.0; 3], levels: 1,
        fill: Fill::Cover(occupancy * 0.5), rigged: false };
    if let Ok(far) = Model::build(&far_spec, far_grid, colours)
        && let Some(lv) = far.levels.into_iter().next()
    {
        model.levels.push(lv);
    } else {
        model.levels.push(FineLevel { size: 1., origin: [0.; 3], dims: [0; 3], voxels: 0, faces: Vec::new(), skin: Vec::new(), quads: Vec::new() });
    }
    moss_crown_colours(&mut model);
    for (k, level) in model.levels.iter_mut().enumerate().skip(1) {
        for face in &mut level.faces {
            let bone = ((face[1] >> 12) & 15) >> k;
            face[1] = (face[1] & !(63 << 12)) | (bone << 12);
        }
    }
    Ok(model)
}

/// A hash of a brick's cells and of the solid voxels its faces know.
fn cells_hash(levels: &LevelCells, faces: &[(CoverFace, Neighbours)]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = FxHasher::default();
    for (s, cells) in levels {
        s.hash(&mut h);
        cells.hash(&mut h);
    }
    for (f, _) in faces {
        f.solid.hash(&mut h);
    }
    h.finish()
}

/// COVER-CHURN: **a hash of what a brick's look reads of its faces**: each face's site,
/// cover, fill, size, cured, colours and solid mask, and for the mosses its neighbours (the
/// velvetpad mat reads its four edge neighbours' cover; the meadow reads none). The cells, the
/// model and the paint are pure functions of these, the brick's key and the world's shape:
/// equal hashes draw the same. The stock's moisture, defence, stripped flag and parcel, which
/// move on every plant step, are read by none of the three looks.
fn input_hash(look: u8, faces: &[(CoverFace, Neighbours)]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = FxHasher::default();
    faces.len().hash(&mut h);
    for (cf, nb) in faces {
        let f = &cf.face;
        let c = f.colours;
        (f.site, f.cover.to_bits(), f.fill.to_bits(), f.size.to_bits(), f.cured, [c.wood, c.crown, c.heart, c.straw], cf.solid).hash(&mut h);
        if look != 0 {
            (nb.cover.map(|r| r.map(f32::to_bits)), nb.rise).hash(&mut h);
        }
    }
    h.finish()
}

/// A brick's faces' ground paint, in their order: the meadow's flat paint, or a moss's
/// quarters (`None`: the face paints none).
enum BrickPaint {
    Flat(Vec<u32>),
    Quarters(Vec<Option<[u32; 16]>>),
}

impl BrickPaint {
    /// The bytes it holds.
    fn bytes(&self) -> usize {
        match self {
            BrickPaint::Flat(v) => v.capacity() * 4,
            BrickPaint::Quarters(v) => v.capacity() * std::mem::size_of::<Option<[u32; 16]>>(),
        }
    }
}

/// What a brick's faces' drawings read of their places alone, in their order (made again
/// only when its faces' places change).
enum BrickNoise {
    Meadow(Vec<[f32; 3]>),
    Moss(Vec<cushions::Noise>),
}

impl BrickNoise {
    fn of(looks: &Looks, look: usize, faces: &[(CoverFace, Neighbours)]) -> BrickNoise {
        if look == 0 {
            BrickNoise::Meadow(faces.iter().map(|(f, _)| looks.meadow.noise(f.face.site)).collect())
        } else {
            let l = looks.moss(look);
            BrickNoise::Moss(faces.iter().map(|(f, _)| l.noise(f.face.site)).collect())
        }
    }

    /// The bytes it holds.
    fn bytes(&self) -> usize {
        match self {
            BrickNoise::Meadow(v) => v.capacity() * std::mem::size_of::<[f32; 3]>(),
            BrickNoise::Moss(v) => v.capacity() * std::mem::size_of::<cushions::Noise>() + v.iter().map(cushions::Noise::heap_bytes).sum::<usize>(),
        }
    }
}

/// A hash of a brick's faces' places.
fn sites_hash(faces: &[(CoverFace, Neighbours)]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = FxHasher::default();
    faces.len().hash(&mut h);
    for (f, _) in faces {
        f.face.site.hash(&mut h);
    }
    h.finish()
}

/// The paint of a brick's faces, in their order. With `noise` it reads it (a moss always
/// paints its quarters: [`Cushions`]' ground colour is never `None`); without, the looks'
/// own rules paint (the reference).
fn paint(looks: &Looks, look: usize, faces: &[(CoverFace, Neighbours)], noise: Option<&BrickNoise>) -> BrickPaint {
    match noise {
        Some(BrickNoise::Meadow(noise)) => {
            return BrickPaint::Flat(faces.iter().zip(noise).map(|((cf, _), n)| looks.meadow.ground_with(&cf.face, n)).collect());
        }
        Some(BrickNoise::Moss(noise)) => {
            let l = looks.moss(look);
            return BrickPaint::Quarters(faces.iter().zip(noise).map(|((cf, _), n)| Some(l.ground_with(&cf.face, n))).collect());
        }
        None => {}
    }
    if look == 0 {
        return BrickPaint::Flat(faces.iter().map(|(cf, _)| looks.meadow.ground(&cf.face)).collect());
    }
    let l = looks.look(look);
    BrickPaint::Quarters(faces.iter().map(|(cf, _)| {
        let f = &cf.face;
        l.ground_colour(f, [0.5; 2])?;
        Some(std::array::from_fn(|k| {
            let uv = [k % 4, k / 4].map(|n| (n as f32 + 0.5) / 4.);
            l.ground_colour(f, uv).unwrap_or(0)
        }))
    }).collect())
}

/// A brick's faces (with their neighbours) and their places in the build's face list.
#[derive(Default)]
struct Group {
    faces: Vec<(CoverFace, Neighbours)>,
    at: Vec<u32>,
}

/// **Build the bricks and paint** of `faces`, keeping from `cache` each brick whose faces'
/// visible inputs did not change ([`input_hash`]: its model and paint as they were, nothing
/// made), and each whose cells did not change (its model), and leaving this build's in it.
pub fn build(faces: &CoverFaces, cache: &mut BrickCache) -> Result<Built> {
    build_with(faces, cache, false)
}

/// COVER-CHURN: **the build as it was before its caches**, the reference the incremental
/// build must equal: every brick drawn afresh by the looks' own rules, no noise kept.
pub fn build_reference(faces: &CoverFaces) -> Result<Built> {
    build_with(faces, &mut BrickCache::default(), true)
}

fn build_with(faces: &CoverFaces, cache: &mut BrickCache, reference: bool) -> Result<Built> {
    use rayon::prelude::*;
    use std::time::Instant;
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let start = Instant::now();
    let shape = (faces.width, faces.depth, faces.wrap_z);
    let looks = match &cache.looks {
        Some(l) if l.shape == shape => l.clone(),
        _ => {
            cache.bricks.clear();
            cache.seen = None;
            let l = Arc::new(Looks::for_world(faces.width, faces.depth, faces.wrap_z));
            cache.looks = Some(l.clone());
            l
        }
    };
    let mut counts = BuildCounts { drape_sides: faces.faces.iter().map(|f| f.drape_sides().count_ones() as usize).sum(), ..BuildCounts::default() };
    let columns = Columns::of(faces);
    let mut groups: BTreeMap<BrickKey, Group> = BTreeMap::new();
    for (n, cf) in faces.faces.iter().enumerate() {
        let Some(i) = SPECIES.iter().position(|&s| s == cf.face.species) else { continue };
        let f = &cf.face;
        let g = groups.entry(BrickKey::of(i, f.site)).or_default();
        g.faces.push((*cf, columns.neighbours(i, f)));
        g.at.push(n as u32);
    }
    counts.group_ms = ms(start);
    let env = Env { seconds: 0.0, wind: 0.0, today: None };
    let old = &cache.bricks;
    let seen = cache.seen.as_ref();
    struct Made {
        key: BrickKey,
        kept: Kept,
        fresh: bool,
        faces: usize,
        y: f32,
        changed: bool,
        made_cells: bool,
        cells_changed: bool,
        equal: bool,
        faces_changed: (usize, usize),
        why: Vec<&'static str>,
        made_noise: bool,
        ms: [f64; 5],
    }
    let made: Vec<Made> = groups.par_iter().map(|(key, group)| {
        let list = &group.faces;
        let mut why = Vec::new();
        let (changed, faces_changed) = match seen.map(|s| s.get(key)) {
            Some(Some(last)) => {
                let n = changes(key.look, last, list, &mut why);
                (!why.is_empty(), n)
            }
            Some(None) => {
                why.push("new");
                (true, (list.len(), list.len()))
            }
            None => (true, (0, 0)),
        };
        let y = list.iter().map(|(f, _)| f.face.site.y as f32).sum::<f32>() / list.len().max(1) as f32;
        let t = Instant::now();
        let input = input_hash(key.look, list);
        let prev = old.get(key);
        let mut m = Made { key: *key, kept: Kept { input, cells: 0, model: None, paint: Arc::new(BrickPaint::Flat(Vec::new())), sites: 0, noise: None }, fresh: true,
            faces: list.len(), y, changed, made_cells: false, cells_changed: true, equal: false, faces_changed, why,
            made_noise: false, ms: [0.0, ms(t), 0.0, 0.0, 0.0] };
        if !reference && let Some(k) = prev && k.input == input {
            m.kept = k.clone();
            (m.fresh, m.cells_changed) = (false, false);
            return Ok(m);
        }
        let t = Instant::now();
        if !reference {
            m.kept.sites = sites_hash(list);
            m.kept.noise = Some(match prev {
                Some(Kept { sites, noise: Some(noise), .. }) if *sites == m.kept.sites => noise.clone(),
                _ => {
                    m.made_noise = true;
                    Arc::new(BrickNoise::of(&looks, usize::from(key.look), list))
                }
            });
        }
        m.ms[4] = ms(t);
        let noise = m.kept.noise.as_deref();
        let t = Instant::now();
        m.kept.paint = paint(&looks, usize::from(key.look), list, noise).into();
        m.ms[3] = ms(t);
        let t = Instant::now();
        let solid = Solid::of(list);
        let look = looks.look(usize::from(key.look));
        let levels = match noise {
            _ if key.look != 0 => moss_cells(looks.moss(usize::from(key.look)), list,
                match noise { Some(BrickNoise::Moss(n)) => Some(n), _ => None }, &env, *key, shape, &solid),
            Some(BrickNoise::Meadow(n)) => meadow_cells(&looks.meadow, list, Some(n), &env, *key, shape, &solid),
            _ => meadow_cells(&looks.meadow, list, None, &env, *key, shape, &solid),
        };
        m.made_cells = true;
        m.ms[0] = ms(t);
        let t = Instant::now();
        m.kept.cells = cells_hash(&levels, list);
        m.ms[1] += ms(t);
        if let Some(k) = prev && k.cells == m.kept.cells {
            m.kept.model = k.model.clone();
            (m.fresh, m.cells_changed) = (false, false);
            return Ok(m);
        }
        if levels.is_empty() {
            return Ok(m);
        }
        let t = Instant::now();
        let model = if key.look == 0 {
            meadow_model(look.name(), &levels)?
        } else {
            let occupancy = cushions::coarse_occupancy(look.name()).ok_or_else(|| anyhow!("{}: no coarse occupancy", look.name()))?;
            moss_model(look.name(), occupancy, &levels, *key, &solid)?
        };
        m.ms[2] = ms(t);
        m.equal = meter_on() && prev.and_then(|k| k.model.as_deref()).is_some_and(|o| *o == model);
        m.kept.model = Some(Arc::new(model));
        Ok(m)
    }).collect::<Result<_>>()?;
    let t = Instant::now();
    // The paint in the faces' order, as one walk of the faces laid it before: each face's
    // brick and its place there.
    let mut owner: Vec<(u32, u32)> = vec![(u32::MAX, 0); faces.faces.len()];
    for (b, group) in groups.values().enumerate() {
        for (i, &n) in group.at.iter().enumerate() {
            owner[n as usize] = (b as u32, i as u32);
        }
    }
    let (mut flat, mut quarters) = (Vec::new(), Vec::new());
    for (cf, &(b, i)) in faces.faces.iter().zip(&owner) {
        let Some(m) = made.get(b as usize) else { continue };
        let site = [cf.face.site.x, cf.face.site.y, cf.face.site.z];
        match &*m.kept.paint {
            BrickPaint::Flat(v) => flat.push(GroundPaint { site, rgba: v[i as usize] }),
            BrickPaint::Quarters(v) => if let Some(rgba) = v[i as usize] {
                quarters.push(GroundQuarters { site, rgba });
            },
        }
    }
    counts.paint_ms = ms(t);
    let mut built = Built { flat, quarters, faces: faces.faces.len(), tick: faces.tick, ..Built::default() };
    let mut bricks = FxHashMap::default();
    for m in made {
        let look = usize::from(m.key.look);
        counts.bricks[look] += 1;
        counts.changed[look] += usize::from(m.changed);
        counts.cells_made[look] += usize::from(m.made_cells);
        counts.cells_changed[look] += usize::from(m.cells_changed);
        counts.models[look] += usize::from(m.fresh && m.kept.model.is_some());
        counts.models_equal += usize::from(m.equal);
        counts.faces_changed += m.faces_changed.0;
        counts.faces_visible += m.faces_changed.1;
        counts.cells_ms_by[look] += m.ms[0];
        counts.model_ms_by[look] += m.ms[2];
        for w in &m.why {
            *counts.why.entry(w).or_default() += 1;
            if m.cells_changed {
                *counts.why_cells.entry(w).or_default() += 1;
            }
        }
        counts.cells_ms += m.ms[0];
        counts.hash_ms += m.ms[1];
        counts.model_ms += m.ms[2];
        counts.paint_ms += m.ms[3];
        counts.noise_ms += m.ms[4];
        counts.noise_made += usize::from(m.made_noise);
        counts.noise_bytes += m.kept.noise.as_ref().map_or(0, |n| n.bytes());
        counts.paint_bytes += m.kept.paint.bytes();
        if m.fresh { built.rebuilt += 1 } else { built.reused += 1 }
        if let Some(model) = &m.kept.model {
            built.bricks.push(Brick { key: m.key, pos: [m.key.x as f32, 0.0, m.key.z as f32], model: model.clone(), faces: m.faces, y: m.y });
        }
        bricks.insert(m.key, m.kept);
    }
    cache.bricks = bricks;
    cache.seen = meter_on().then(|| groups.into_iter().map(|(k, g)| (k, g.faces)).collect());
    counts.wall_ms = ms(start);
    built.counts = counts;
    Ok(built)
}

/// **The cover bricks as the fine pass holds them** (after the scene's other models): which
/// slot of the pass's model list each brick's model sits in, and what is still to be put
/// there. A build that changed some bricks puts only those, a few megabytes a frame
/// (`RenderCore::put_fine_model`), so a plant step's growth never re-sends the whole list; the
/// whole list goes up only on a fresh pass, when the models before the bricks changed, or
/// when a brick no longer fits the pass's room.
#[derive(Default)]
pub struct CoverScene {
    /// The newest build's bricks, in key order.
    latest: Vec<Brick>,
    /// Drawn bricks in key order. The pass holds the active geometry until
    /// replacement. Keep only identity here so the old cache record can expire.
    slots: BTreeMap<BrickKey, (usize, Weak<Model>)>,
    /// Slots of bricks gone, to be used again.
    free: Vec<usize>,
    /// Slots in the pass (its models past the scene's others).
    pub count: usize,
    /// Bricks whose newest model is not yet put.
    pending: BTreeMap<BrickKey, Arc<Model>>,
    /// The newest paint, owed to the core.
    pub flat: Vec<GroundPaint>,
    pub quarters: Vec<GroundQuarters>,
    /// FINE-SPIKE: the same paint packed off the presenter (`None`: packed when set).
    pub ground: Option<GroundWords>,
    pub paint_owed: bool,
    /// The count of the scene's other models the slots follow (`None`: the whole list is
    /// owed).
    pub base: Option<usize>,
    /// Bytes put in place, and whole lists sent (diagnostics and tests).
    pub put_bytes: u64,
    pub wholes: u64,
}

impl CoverScene {
    /// Whether any build has come in.
    pub fn active(&self) -> bool {
        !self.latest.is_empty() || !self.slots.is_empty() || self.paint_owed
    }

    /// Take in a build: its changed and new bricks owed, its gone bricks' slots freed, its
    /// paint owed.
    pub fn take(&mut self, built: Built) {
        self.pending.clear();
        let keep: rustc_hash::FxHashSet<BrickKey> = built.bricks.iter().map(|b| b.key).collect();
        let gone: Vec<BrickKey> = self.slots.keys().filter(|k| !keep.contains(k)).copied().collect();
        for k in gone {
            if let Some((slot, _)) = self.slots.remove(&k) {
                self.free.push(slot);
            }
        }
        for b in &built.bricks {
            if !self.slots.get(&b.key).is_some_and(|(_, m)| m.ptr_eq(&Arc::downgrade(&b.model))) {
                self.pending.insert(b.key, b.model.clone());
            }
        }
        self.latest = built.bricks;
        self.flat = built.flat;
        self.quarters = built.quarters;
        // The ground table is owed only when it changed: a build whose packed table equals the
        // one held (a plant step that moved no paint) uploads nothing.
        let same = built.ground.is_some() && built.ground == self.ground;
        self.ground = built.ground;
        self.paint_owed |= !same;
    }

    /// **The whole list**: every brick of the newest build in slots `0..`, its models in slot
    /// order; nothing left owed. `base` is the count of the models before them.
    pub fn whole(&mut self, base: usize) -> Vec<Arc<Model>> {
        self.slots.clear();
        self.free.clear();
        self.pending.clear();
        for (i, b) in self.latest.iter().enumerate() {
            self.slots.insert(b.key, (i, Arc::downgrade(&b.model)));
        }
        self.count = self.latest.len();
        self.base = Some(base);
        self.wholes += 1;
        self.latest.iter().map(|b| b.model.clone()).collect()
    }

    /// The owed bricks to put this frame, up to about `budget` bytes of faces (at least one):
    /// each with the slot it goes to (its own, a freed one, or the next past the last).
    pub fn puts(&mut self, budget: usize) -> Vec<(usize, Arc<Model>)> {
        let mut out = Vec::new();
        let mut bytes = 0;
        while bytes < budget {
            let Some((key, model)) = self.pending.pop_first() else { break };
            let slot = match self.slots.get(&key) {
                Some((slot, _)) => *slot,
                None => self.free.pop().unwrap_or_else(|| {
                    self.count += 1;
                    self.count - 1
                }),
            };
            let b = model.levels.iter().map(FineLevel::bytes).sum::<usize>();
            bytes += b;
            self.put_bytes += b as u64;
            self.slots.insert(key, (slot, Arc::downgrade(&model)));
            out.push((slot, model));
        }
        out
    }

    /// Bricks still owed.
    pub fn owed(&self) -> usize {
        self.pending.len()
    }

    /// Stream only resident bricks, even while a new build is still going up.
    pub(crate) fn iter_instances(&self, base: usize) -> impl ExactSizeIterator<Item = FineInstance> + '_ {
        self.slots.iter().map(move |(key, (slot, _))| key.instance(base + *slot))
    }

    /// The fine instances of the bricks drawn, their models from `base`, in key order.
    pub fn instances(&self, base: usize) -> Vec<FineInstance> {
        self.iter_instances(base).collect()
    }
}

/// **The build off the presenter**: one thread at a time takes the newest faces and the
/// cache, builds on a small pool of its own, and hands both back; the presenter polls it
/// each frame and never waits.
#[derive(Default)]
pub struct CoverBuilder {
    cache: Option<BrickCache>,
    job: Option<std::thread::JoinHandle<(BrickCache, Result<Built>)>>,
    /// The faces last given to a job.
    asked: Option<Arc<CoverFaces>>,
    /// Builds finished (diagnostics).
    pub builds: u64,
}

/// COVER-CHURN: one build's counts as a `cover` RENDER_METER event; `pack_ms` the ground
/// paint's packing on the build's own thread.
fn meter(b: &Built, pack_ms: f64) {
    let c = &b.counts;
    let wall_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64();
    let sum = |a: &[usize; 3]| a.iter().sum::<usize>();
    eprintln!("RENDER_METER {}", serde_json::json!({
        "event": "cover", "wall_s": wall_s, "tick": b.tick, "faces": b.faces,
        "bricks": sum(&c.bricks), "changed": sum(&c.changed), "cells_made": sum(&c.cells_made), "cells_changed": sum(&c.cells_changed),
        "models": sum(&c.models), "models_equal": c.models_equal, "faces_changed": c.faces_changed,
        "faces_visible": c.faces_visible,
        "by_look": {"cells_ms": c.cells_ms_by, "model_ms": c.model_ms_by, "bricks": c.bricks, "changed": c.changed, "cells_made": c.cells_made, "cells_changed": c.cells_changed, "models": c.models},
        "why": c.why, "why_cells": c.why_cells,
        "ms": c.wall_ms, "group_ms": c.group_ms, "paint_ms": c.paint_ms, "cells_ms": c.cells_ms, "hash_ms": c.hash_ms,
        "model_ms": c.model_ms, "pack_ms": pack_ms,
        "noise_made": c.noise_made, "noise_ms": c.noise_ms, "noise_bytes": c.noise_bytes, "paint_bytes": c.paint_bytes,
    }));
}

fn pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Option<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .thread_name(|i| format!("cubarium-cover-{i}"))
        // APP-PACE: made from a build the presenter asked for; off its reserved CPUs.
        .start_handler(|_| { cubarium_session::place_off_presenter(); })
        .build()
        .ok()).as_ref()
}

impl CoverBuilder {
    /// A finished build, if one came in; and a new one started when `faces` is newer than
    /// the last asked and none runs. `world` (width, height, depth): the build also packs its
    /// ground paint for a world that size ([`Built::ground`]), off the presenter.
    pub fn poll(&mut self, faces: Option<&Arc<CoverFaces>>, world: Option<(u32, u32, u32)>) -> Option<Built> {
        let mut done = None;
        if self.job.as_ref().is_some_and(|j| j.is_finished()) {
            let job = self.job.take().expect("checked");
            match job.join() {
                Ok((cache, built)) => {
                    self.cache = Some(cache);
                    self.builds += 1;
                    match built {
                        Ok(b) => done = Some(b),
                        Err(e) => eprintln!("cubarium: the cover looks could not be built: {e:#}"),
                    }
                }
                Err(_) => eprintln!("cubarium: the cover looks' build panicked"),
            }
        }
        if self.job.is_none() && let Some(faces) = faces
            && !self.asked.as_ref().is_some_and(|a| Arc::ptr_eq(a, faces))
        {
            self.asked = Some(faces.clone());
            let faces = faces.clone();
            let mut cache = self.cache.take().unwrap_or_default();
            self.job = std::thread::Builder::new().name("cubarium-cover".into()).spawn(move || {
                cubarium_session::place_off_presenter();
                // COVER-CHURN (diagnostics): `CUBARIUM_COVER_DUMP=<dir>` writes the first few
                // builds' faces there, for an offline build of this world's bricks.
                if let Some(dir) = std::env::var_os("CUBARIUM_COVER_DUMP") {
                    static DUMPED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                    let n = DUMPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if n < 4 {
                        let path = std::path::Path::new(&dir).join(format!("faces-{n}.bin"));
                        if let Err(e) = std::fs::write(&path, dump_faces(&faces)) {
                            eprintln!("cubarium: the cover faces could not be written to {}: {e}", path.display());
                        }
                    }
                }
                let built = match pool() {
                    Some(p) => p.install(|| build(&faces, &mut cache)),
                    None => build(&faces, &mut cache),
                };
                // A paint that cannot be packed (outside the world) is packed, and refused, when set.
                let built = built.map(|mut b| {
                    let t = std::time::Instant::now();
                    b.ground = world.and_then(|w| GroundWords::pack(&b.flat, &b.quarters, w).ok());
                    if meter_on() {
                        meter(&b, t.elapsed().as_secs_f64() * 1e3);
                    }
                    b
                });
                (cache, built)
            }).ok();
        }
        done
    }

    /// Whether a build is running.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

#[test]
fn far_moss_counts_even_the_half_voxels_below_threshold_and_keeps_the_base_bounds() {
    let key = BrickKey { look: 1, x: 8, z: 0, band: 0 };
    let solid = Solid::open();
    // Move one cell of a thin sheet to the opposite corner. One half voxel now
    // misses 1/4 cover, but the whole cube still just reaches 1/8 (64 of 512).
    let mut cells: Vec<_> = (-8..0).flat_map(|x| (0..8).map(move |z| ([x, 12, z], 0x335522, 4))).collect();
    cells.pop();
    let mut levels = vec![(8, cells)];
    let sparse = moss_model("sheet", 0.25, &levels, key, &solid).unwrap();
    assert_eq!(sparse.levels[3].voxels, 0);
    levels[0].1.push(([-8, 13, 0], 0x335522, 5));
    let model = moss_model("sheet", 0.25, &levels, key, &solid).unwrap();
    assert_eq!(model.levels.iter().map(|l| l.voxels).collect::<Vec<_>>(), [64, 16, 3, 1]);
    assert_eq!(model.levels[3].origin, [-1., 1., 0.]);
    assert_eq!(model.levels[3].faces.len(), 6);
    // The half level starts at y = 1.5, even though the far cube starts at 1.
    assert_eq!(model.centre, [-0.5, 1.75, 0.5]);
    assert_eq!(model.radius, 0.75);
    assert_eq!(model.top, 1.75);
}

#[test]
fn invalid_far_moss_threshold_leaves_an_empty_slot_after_the_base_levels() {
    let key = BrickKey { look: 1, x: 0, z: 0, band: 0 };
    let levels = vec![(8, vec![([0, 8, 0], 0x335522, 0)])];
    // Halving the smallest positive threshold rounds to zero, invalid for the far model.
    let model = moss_model("tuft", f32::from_bits(1), &levels, key, &Solid::open()).unwrap();
    assert_eq!(model.levels.iter().map(|l| l.voxels).collect::<Vec<_>>(), [1, 1, 1, 0]);
    assert_eq!(model.levels[3].size, 1.0);
    assert_eq!(model.levels[3].dims, [0; 3]);
    assert!(model.levels[3].faces.is_empty());
}

#[test]
fn replaced_cover_meshes_drop_while_their_slots_still_draw() {
    let build = |colour| {
        let model = meadow_model("grass", &vec![(8, vec![([0; 3], colour, 0)])]).unwrap();
        let brick = Brick {
            key: BrickKey { look: 0, x: 0, z: 0, band: 0 }, pos: [0.0; 3],
            model: Arc::new(model), faces: 1, y: 0.0,
        };
        Built { bricks: vec![brick], ..Built::default() }
    };
    let mut scene = CoverScene::default();
    scene.take(build(0x123456));
    let first = Arc::downgrade(&scene.whole(3)[0]);
    let second = build(0x654321);
    scene.take(second.clone());
    assert!(first.upgrade().is_none());
    assert_eq!(scene.owed(), 1);
    assert_eq!(scene.iter_instances(3).next().unwrap().model, 3);
    let put = Arc::downgrade(&scene.puts(1)[0].1);
    scene.take(second);
    assert_eq!(scene.owed(), 0, "a reused mesh needs no upload");
    scene.take(build(0xabcdef));
    assert!(put.upgrade().is_none());
    assert_eq!(scene.puts(1)[0].0, 0, "reuse the same slot");
}

#[test]
fn cover_draw_order_follows_keys_when_a_new_brick_takes_an_earlier_slot() {
    let model = Arc::new(meadow_model("grass", &vec![(8, vec![([0; 3], 0xffffff, 0)])]).unwrap());
    let key = |x| BrickKey { look: 0, x, z: 0, band: 0 };
    let build = |xs: [u32; 2]| Built {
        bricks: xs.into_iter().map(|x| Brick {
            key: key(x), pos: [x as f32, 0.0, 0.0], model: model.clone(), faces: 1, y: 0.0,
        }).collect(),
        ..Built::default()
    };
    let mut scene = CoverScene::default();
    scene.take(build([0, 8]));
    scene.whole(3);
    scene.take(build([8, 16]));
    let drawn = |scene: &CoverScene, base| scene.iter_instances(base).map(|i| (i.key, i.model)).collect::<Vec<_>>();
    assert_eq!(drawn(&scene, 3), [(key(8).id(), 4)]);
    scene.puts(1);
    assert_eq!(drawn(&scene, 7), [(key(8).id(), 8), (key(16).id(), 7)]);
}

#[cfg(test)]
#[path = "cover_feed_tests.rs"]
mod tests;

// FINE-SPIKE: in-flight changes, bounded puts and an unchanged world (independent pass).
#[cfg(test)]
#[path = "cover_feed_indep_tests.rs"]
mod indep_tests;

// COVER-CHURN: the build on a real world's dumped faces, and the incremental build's sameness.
#[cfg(test)]
#[path = "cover_feed_churn_tests.rs"]
mod churn_tests;

// COVER-CHURN: the incremental build equals a build afresh after any sequence of world changes,
// with the buried faces and the palette checked on their own (independent pass).
#[cfg(test)]
#[path = "cover_feed_churn_indep.rs"]
mod churn_indep;

// FAR-TESTS: the one-voxel cover level leaves off as today and stands where the half level does
// (independent pass).
#[cfg(test)]
#[path = "cover_feed_far_indep.rs"]
mod far_indep;

// COVER-DRAPE-TESTS: grass hung over the gentle slope steps, through the copier and the build
// (independent pass).
#[cfg(test)]
#[path = "cover_drape_indep.rs"]
mod drape_indep;
