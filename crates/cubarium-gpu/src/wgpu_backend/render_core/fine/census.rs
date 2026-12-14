//! **TRI-WHY: what the fine models' entries are, counted** (a counted frame only).
//!
//! In game terms: of the plants, ground cover, buildings and animals drawn as fine models, how
//! many entries (an instance on one lap at one level) each kind draws at each level, how big
//! a voxel of that level and the whole entry are on the picture as rendered, and how many put
//! no pixel in the picture because nearer things hide them wholly.
//!
//! - **The list part**: a list built for a census job ([`super::Job::census`]) keeps one
//!   [`CensusEntry`] a drawn entry (its kind, level, faces, world centre, voxel and radius);
//!   no other list makes or holds any ([`super::FineLists::census`] is `None`).
//! - **The picture part**: the counted picture measures them against its own camera and
//!   drawn size ([`tally`]), and after the picture draws each entry again over its layer's
//!   finished depth into an id target (layer A at its four samples, the grown plants in the
//!   plant layer), each sample naming the entry whose own fragment made that depth; a compute
//!   pass counts each entry's samples ([`CensusGpu`]).
//!
//! **The hidden count's limits.** Layer A's depth is its own (cover, buildings, animals): its
//! fragments were already left out behind the core's surface and the plants (the occluder),
//! so an entry with no sample is hidden by the terrain, the plants or another layer-A model.
//! The grown plants are counted in the plant layer against the plants' depth and then the
//! core's surface (the terrain), not against layer A drawn over them later. Layer B (entries
//! mid-fade) is not measured ([`FineCensus::layer_b`]). LIVE's posed meshes are not entries.
//! A sample shared by two entries at exactly the same depth counts for each.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::super::super::Gpu;
use super::{Cands, CoreView, CoverLook, Draw, FineFrame, FinePlace, FinePush, Src, VoxelProjection, draw_direct, life};

/// The kinds counted, in [`FineCensus::kinds`]' order.
pub const KINDS: [&str; 5] = ["grown", "cover", "building", "animal", "other"];
pub(super) const GROWN: u8 = 0;
pub(super) const COVER: u8 = 1;
pub(super) const BUILDING: u8 = 2;
pub(super) const ANIMAL: u8 = 3;
pub(super) const OTHER: u8 = 4;

/// The levels counted (deeper levels count as the last).
pub const LEVELS: usize = 8;
/// One voxel of the entry's level on the picture as rendered, pixels: under 0.5, 0.5-1, 1-2,
/// 2-4, 4-8, 8 and over.
pub const VOXEL_PX: [f32; 5] = [0.5, 1.0, 2.0, 4.0, 8.0];
/// The entry's whole extent (its sphere's diameter) on the picture as rendered, pixels: under
/// 4, 4-8, 8-16, 16-32, 32-64, 64 and over.
pub const EXTENT_PX: [f32; 5] = [4.0, 8.0, 16.0, 32.0, 64.0];
/// The pixels an entry shows: 0, 1-4, 5-16, 17-64, over 64.
pub const SHOWN_PX: [u32; 4] = [0, 4, 16, 64];

/// Which bucket of `edges` (ascending) `v` falls in: below the first is 0, at or past the
/// last is `edges.len()`.
fn bucket(edges: &[f32], v: f32) -> usize {
    edges.iter().take_while(|&&e| v >= e).count()
}

/// The bucket of [`VOXEL_PX`] a voxel of `px` pixels falls in.
pub fn voxel_bucket(px: f32) -> usize {
    bucket(&VOXEL_PX, px)
}

/// The bucket of [`EXTENT_PX`] an extent of `px` pixels falls in.
pub fn extent_bucket(px: f32) -> usize {
    bucket(&EXTENT_PX, px)
}

/// The bucket of [`SHOWN_PX`] `px` shown pixels fall in (0 alone in the first).
pub fn shown_bucket(px: u32) -> usize {
    SHOWN_PX.iter().take_while(|&&e| px > e).count()
}

/// Samples to pixels: a pixel per `per_pixel` samples, any sample at least one.
pub fn shown_px(samples: u32, per_pixel: u32) -> u32 {
    samples.div_ceil(per_pixel.max(1))
}

/// **One drawn entry of a census list.**
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CensusEntry {
    /// Its kind ([`KINDS`]), level, its model's levels, its layer (0 A, 1 B, 2 the plant layer).
    pub(super) kind: u8,
    pub(super) level: u8,
    pub(super) levels: u8,
    pub(super) layer: u8,
    pub(super) model: u32,
    /// The instance number its draws give it (the census targets' id, less one).
    pub(super) row: u32,
    /// Faces submitted (FINE-DIRS: of the directions it can show), and its level's whole (in
    /// the draw's unit: a merged quad counts as one, as it is drawn).
    pub(super) faces: u32,
    pub(super) whole: u32,
    /// Its model's sphere in the world (centre, radius) and its level's and its model's
    /// coarsest level's voxel edge, world voxels.
    pub(super) centre: [f32; 3],
    pub(super) radius: f32,
    pub(super) voxel: f32,
    pub(super) coarsest: f32,
}

/// The kind an instance standing at `place` counts as.
fn kind_of(place: &FinePlace) -> u8 {
    match place {
        FinePlace::Grown { .. } => GROWN,
        FinePlace::Meadow { .. } => COVER,
        FinePlace::Building { .. } => BUILDING,
        FinePlace::Figure { .. } | FinePlace::Posed { .. } => ANIMAL,
        FinePlace::Plant { .. } | FinePlace::Free { .. } => OTHER,
    }
}

/// **A walked list's census** (a census job's alone): each entry `draws` name (their
/// `first` counting `order`'s places, the rows `row_base` on), with the faces they submit for
/// it, its kind (a grown plant's or a cover brick's by its source, any other by the kind of
/// the first instance of its model in `look`), level and its model's sphere and voxels in the
/// world (its entry's axes' scale).
pub(super) fn census_of(draws: &[Draw], order: &[(u64, u32)], keyed: &Cands, look: &CoverLook<'_>, row_base: u32) -> CensusList {
    let mut kinds = vec![OTHER; look.models.len()];
    let mut seen = vec![false; look.models.len()];
    for inst in look.instances {
        if let Some(s) = seen.get_mut(inst.model).filter(|s| !**s) {
            *s = true;
            kinds[inst.model] = kind_of(&inst.place);
        }
    }
    // Each entry's faces and its level's whole, and its layer, from the draws that name it.
    let mut drawn: Vec<Option<(u32, u32, u8)>> = vec![None; order.len()];
    for d in draws {
        let layer = if d.plant { 2 } else { u8::from(d.b) };
        for i in d.first..d.first + d.count {
            if let Some(slot) = drawn.get_mut(i as usize) {
                let faces = slot.map_or(0, |s| s.0) + d.faces;
                *slot = Some((faces, d.spans[6], layer));
            }
        }
    }
    let mut entries = Vec::with_capacity(drawn.iter().flatten().count());
    for (i, (&(key, c), slot)) in order.iter().zip(&drawn).enumerate() {
        let Some((faces, whole, layer)) = *slot else { continue };
        let (model, level, _) = Cands::unpack(key);
        let Some(m) = look.models.get(model) else { continue };
        let Some(lv) = m.levels.get(usize::from(level)) else { continue };
        let kind = match keyed.src[c as usize] {
            Src::Grown { .. } => GROWN,
            Src::Cover { .. } => COVER,
            Src::Entry(_) => kinds[model],
        };
        let (centre, scale) = placed(keyed, c, look, m);
        let coarsest = m.levels.last().map_or(lv.size, |l| l.size);
        entries.push(CensusEntry {
            kind, level, levels: m.levels.len().min(255) as u8, layer, model: model as u32, row: row_base + i as u32, faces, whole,
            centre, radius: m.radius * scale, voxel: lv.size * scale, coarsest: coarsest * scale,
        });
    }
    CensusList { entries, whole: true }
}

/// Candidate `c`'s model sphere centre in the world and its axes' scale (model `m`'s).
pub(super) fn placed(keyed: &Cands, c: u32, look: &CoverLook<'_>, m: &crate::fine::Model) -> ([f32; 3], f32) {
    let e = keyed.entry_at(c, look);
    let axes = [e.ax, e.ay, e.az];
    let scale = (axes[0][0] * axes[0][0] + axes[0][1] * axes[0][1] + axes[0][2] * axes[0][2]).sqrt();
    let centre = [0, 1, 2].map(|k| e.pos[k] + axes[0][k] * m.centre[0] + axes[1][k] * m.centre[1] + axes[2][k] * m.centre[2]);
    (centre, scale)
}

/// **CULL-SIZE: the oracle's switch**, read once: `CUBARIUM_FINE_ORACLE=1` (a probe's alone).
pub(super) fn oracle_asked() -> bool {
    static ASKED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| std::env::var("CUBARIUM_FINE_ORACLE").is_ok_and(|v| v == "1"))
}

/// One counted row's entry, as the oracle matches it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OracleRow {
    model: u32,
    level: u8,
    layer: u8,
    centre: [f32; 3],
    hidden: bool,
}

/// **CULL-SIZE: the oracle**: a probe's measure of the most any cull of the fine entries could
/// win. After a counted frame, the entries its census found hidden (no sample in a measured
/// layer) are left out of the camera's draws (their rows get no instances; their sun casts,
/// picks, figure rows and the coarse plants they stand in for are untouched) for as long as the
/// list drawn is the one counted: the same centred camera and picture size, and in each part
/// of the list (static, dynamic) every row the same entry (model, level, layer and world
/// centre, bit for bit) and no counted row past its end. A part that differs skips nothing.
#[derive(Debug)]
pub(crate) struct Oracle {
    pub(super) view: CoreView,
    pub(super) size: (u32, u32),
    rows: Vec<Option<OracleRow>>,
    hidden: u32,
    hidden_faces: u64,
}

impl Oracle {
    /// The hidden entries it leaves out, and their faces (as the census counted them).
    pub(super) fn hidden(&self) -> u32 {
        self.hidden
    }

    pub(super) fn hidden_faces(&self) -> u64 {
        self.hidden_faces
    }

    /// From a counted `list` (of `view` and `size`) and its shown samples by row.
    pub(super) fn of(list: &CensusList, view: CoreView, size: (u32, u32), shown: &[u32], measured: [bool; 3], per_pixel: [u32; 3]) -> Oracle {
        let len = list.entries.iter().map(|e| e.row as usize + 1).max().unwrap_or(0);
        let mut rows = vec![None; len];
        let (mut hidden, mut hidden_faces) = (0, 0);
        for e in &list.entries {
            let layer = usize::from(e.layer.min(2));
            let px = shown_px(shown.get(e.row as usize).copied().unwrap_or(0), per_pixel[layer]);
            let h = measured[layer] && px == 0;
            hidden += u32::from(h);
            hidden_faces += if h { u64::from(e.faces) } else { 0 };
            rows[e.row as usize] = Some(OracleRow { model: e.model, level: e.level, layer: e.layer, centre: e.centre, hidden: h });
        }
        Oracle { view, size, rows, hidden, hidden_faces }
    }

    /// **A walked part's rows to leave out** (by order index), its rows `row_base` on, `n` of
    /// its room's `room`; `entry(i)` the model, level, layer and centre of its entry `i`.
    /// `None` when the part is not the one counted.
    pub(super) fn skips(&self, row_base: usize, room: usize, n: usize, entry: impl Fn(usize) -> Option<(u32, u8, u8, [f32; 3])>) -> Option<Vec<bool>> {
        let past = self.rows.get(row_base + n..(row_base + room).min(self.rows.len())).unwrap_or(&[]);
        if past.iter().any(Option::is_some) {
            return None;
        }
        let mut skip = vec![false; n];
        for (i, s) in skip.iter_mut().enumerate() {
            let Some(r) = self.rows.get(row_base + i).copied().flatten() else { continue };
            let (model, level, layer, centre) = entry(i)?;
            if (model, level, layer) != (r.model, r.level, r.layer) || centre.map(f32::to_bits) != r.centre.map(f32::to_bits) {
                return None;
            }
            *s = r.hidden;
        }
        Some(skip)
    }
}

/// **CULL-SIZE: what the oracle did** since the switch was set (reported with each census).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OracleCounts {
    /// Whether the switch is on, and the hidden entries (and their faces) the last census armed it with.
    pub on: bool,
    pub hidden: u32,
    pub hidden_faces: u64,
    /// Pictures whose list left entries out, the entries the last of them left out, and the
    /// parts of lists made while armed that were not the list counted (they left nothing out).
    pub pictures: u32,
    pub skipped_last: u32,
    pub refused: u32,
}

/// **CULL-SIZE: one practical cull test's count** for a kind: of the hidden entries, those it
/// skips (and their faces); its misses, the shown entries it would skip (a wrong picture).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CullTest {
    pub skipped: u32,
    pub skipped_faces: u64,
    pub misses: u32,
    pub miss_faces: u64,
}

impl CullTest {
    fn add(&mut self, skips: bool, hidden: bool, faces: u64) {
        match (skips, hidden) {
            (true, true) => {
                self.skipped += 1;
                self.skipped_faces += faces;
            }
            (true, false) => {
                self.misses += 1;
                self.miss_faces += faces;
            }
            _ => {}
        }
    }
}

/// The bits a row gathers in the cull tests (`fine_census_tests.wgsl`'s `CENSUS_*`).
pub mod bits {
    pub const BOXED: u32 = 1;
    pub const OUTSIDE: u32 = 2;
    pub const TILE_TERRAIN: u32 = 4;
    pub const TILE_ALL: u32 = 8;
    pub const BOX_SEEN: u32 = 16;
    pub const TODAY_CULLED: u32 = 32;
    pub const TODAY_KEPT: u32 = 64;
}

/// Which cull tests ran (bits of [`CensusGpu::tested`]).
pub const TESTED_TILES: u32 = 1;
pub const TESTED_TERRAIN_CULL: u32 = 2;

/// **A list's census**: its entries, and whether the static list's are among them (a merged
/// list whose static part was built without a census has the dynamic part's alone).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CensusList {
    pub(super) entries: Vec<CensusEntry>,
    pub(super) whole: bool,
}

/// **One kind's counts** in a counted frame ([`FineCensus`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CensusKind {
    /// Its models among the entries, the fewest and most levels they have, and their
    /// coarsest levels' voxel edge (world voxels), least and most.
    pub models: u32,
    pub levels_min: u32,
    pub levels_max: u32,
    pub coarsest_min: f32,
    pub coarsest_max: f32,
    /// By level: entries, faces submitted, faces of the whole level.
    pub entries: [u32; LEVELS],
    pub faces: [u64; LEVELS],
    pub faces_whole: [u64; LEVELS],
    /// Entries and their faces by one voxel's drawn pixels ([`VOXEL_PX`]); those at their
    /// model's coarsest level alone too.
    pub entries_by_voxel_px: [u32; 6],
    pub faces_by_voxel_px: [u64; 6],
    pub coarsest_by_voxel_px: [u32; 6],
    /// Entries and their faces by the whole entry's drawn pixels ([`EXTENT_PX`]).
    pub entries_by_extent_px: [u32; 6],
    pub faces_by_extent_px: [u64; 6],
    /// Of the entries whose layer was measured: how many, how many put no pixel in it (and
    /// their faces), and all of them by the pixels they show ([`SHOWN_PX`]).
    pub measured: u32,
    pub hidden: u32,
    pub hidden_faces: u64,
    pub by_shown_px: [u32; 5],
    /// CULL-SIZE (with the tile tests run, [`FineCensus::tested`]): of the hidden entries,
    /// those wholly off the picture (their box's rectangle, as the tile test rounds it), and
    /// those a test had a box for (the rest no test skips); with their faces.
    pub hidden_outside: u32,
    pub hidden_outside_faces: u64,
    pub hidden_boxed: u32,
    pub hidden_boxed_faces: u64,
    /// What each practical test skips, tested against the counted picture's own finished
    /// depth: the tile test with the terrain's tiles (today's) and with tiles of everything
    /// drawn (the grown plants: terrain and plants), each with the boxes off the picture; the
    /// box drawn against that depth; today's terrain cull as a normal picture runs it.
    pub tile_terrain: CullTest,
    pub tile_all: CullTest,
    pub box_drawn: CullTest,
    pub terrain_cull: CullTest,
}

/// **TRI-WHY: a counted frame's fine entries by kind, level and size** ([`KINDS`]' order).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FineCensus {
    pub kinds: [CensusKind; 5],
    /// The static list (plants, cover, buildings) was counted, not the animals' alone.
    pub whole: bool,
    /// Whether the hidden entries were measured (layer A, the plant layer), and the entries in
    /// layer B (mid-fade, never measured).
    pub measured_a: bool,
    pub measured_plants: bool,
    pub layer_b: u32,
    /// The picture size the pixels are of (as rendered, before any upscale).
    pub size: (u32, u32),
    /// CULL-SIZE: which cull tests ran ([`TESTED_TILES`]: the tile and box tests;
    /// [`TESTED_TERRAIN_CULL`]: today's terrain cull).
    pub tested: u32,
    /// CULL-SIZE: the oracle's doings since the census before ([`Oracle`]).
    pub oracle: OracleCounts,
}

/// **The census of `entries` for a picture of `size` from `view`**, with each entry's shown
/// samples by row (`shown`, those of the layers measured: `measured[layer]`, `per_pixel`
/// samples a pixel in each layer) when the hidden pass ran.
pub(super) fn tally(list: &CensusList, view: &CoreView, size: (u32, u32), shown: Option<(&[u32], [bool; 3], [u32; 3])>,
    tests: Option<(&[u32], u32)>) -> FineCensus {
    let projection = VoxelProjection::new(view, size);
    let mut out = FineCensus { whole: list.whole, size, ..FineCensus::default() };
    if let Some((_, measured, _)) = shown {
        out.measured_a = measured[0];
        out.measured_plants = measured[2];
    }
    // CULL-SIZE: the tests only count where the hidden ones were measured.
    let tests = tests.filter(|_| shown.is_some());
    out.tested = tests.map_or(0, |t| t.1);
    let mut models: Vec<(u8, u32, u8, f32)> = Vec::new();
    for e in &list.entries {
        let k = &mut out.kinds[usize::from(e.kind.min(4))];
        let level = usize::from(e.level).min(LEVELS - 1);
        let (faces, whole) = (u64::from(e.faces), u64::from(e.whole));
        k.entries[level] += 1;
        k.faces[level] += faces;
        k.faces_whole[level] += whole;
        let px = projection.at(e.centre);
        let v = voxel_bucket(px * e.voxel);
        k.entries_by_voxel_px[v] += 1;
        k.faces_by_voxel_px[v] += faces;
        if e.level + 1 >= e.levels {
            k.coarsest_by_voxel_px[v] += 1;
        }
        let x = extent_bucket(px * 2.0 * e.radius);
        k.entries_by_extent_px[x] += 1;
        k.faces_by_extent_px[x] += faces;
        models.push((e.kind.min(4), e.model, e.levels, e.coarsest));
        if e.layer == 1 {
            out.layer_b += 1;
        }
        if let Some((samples, measured, per_pixel)) = shown {
            let layer = usize::from(e.layer.min(2));
            if measured[layer] {
                let px = shown_px(samples.get(e.row as usize).copied().unwrap_or(0), per_pixel[layer]);
                k.measured += 1;
                k.by_shown_px[shown_bucket(px)] += 1;
                let hidden = px == 0;
                if hidden {
                    k.hidden += 1;
                    k.hidden_faces += faces;
                }
                if let Some((words, tested)) = tests {
                    let b = words.get(e.row as usize).copied().unwrap_or(0);
                    if tested & TESTED_TILES != 0 {
                        let outside = b & bits::OUTSIDE != 0;
                        if hidden && outside {
                            k.hidden_outside += 1;
                            k.hidden_outside_faces += faces;
                        }
                        if hidden && b & bits::BOXED != 0 {
                            k.hidden_boxed += 1;
                            k.hidden_boxed_faces += faces;
                        }
                        k.tile_terrain.add(outside || b & bits::TILE_TERRAIN != 0, hidden, faces);
                        k.tile_all.add(outside || b & bits::TILE_ALL != 0, hidden, faces);
                        k.box_drawn.add(b & bits::BOXED != 0 && b & bits::BOX_SEEN == 0, hidden, faces);
                    }
                    if tested & TESTED_TERRAIN_CULL != 0 {
                        k.terrain_cull.add(b & bits::TODAY_CULLED != 0 && b & bits::TODAY_KEPT == 0, hidden, faces);
                    }
                }
            }
        }
    }
    models.sort_by_key(|m| (m.0, m.1));
    models.dedup_by_key(|m| (m.0, m.1));
    for (kind, _, levels, coarsest) in models {
        let k = &mut out.kinds[usize::from(kind)];
        let levels = u32::from(levels);
        if k.models == 0 {
            (k.levels_min, k.levels_max, k.coarsest_min, k.coarsest_max) = (levels, levels, coarsest, coarsest);
        } else {
            k.levels_min = k.levels_min.min(levels);
            k.levels_max = k.levels_max.max(levels);
            k.coarsest_min = k.coarsest_min.min(coarsest);
            k.coarsest_max = k.coarsest_max.max(coarsest);
        }
        k.models += 1;
    }
    out
}

/// **A picture's census on the device**: the pipelines, each entry's shown samples by row,
/// and what was measured (set as the passes are recorded).
pub(super) struct CensusGpu {
    pipes: Arc<CensusPipes>,
    pub(super) shown: wgpu::Buffer,
    pub(super) rows: u32,
    /// Bit 0: layer A measured; bit 2: the plant layer.
    pub(super) measured: AtomicU32,
    /// The plant layer's samples a pixel (layer A's are [`life::FIG_SAMPLES`]).
    pub(super) plant_samples: AtomicU32,
    /// CULL-SIZE: each row's cull-test bits ([`bits`]), its sphere and the box it takes
    /// (`fine_census_tests.wgsl`), its bent box; which tests ran ([`TESTED_TILES`]); layer A's
    /// view depth by sample and its texel (0, 0)'s screen pixel, once its census drew.
    pub(super) bits: wgpu::Buffer,
    spheres: wgpu::Buffer,
    kinds: wgpu::Buffer,
    boxes: wgpu::Buffer,
    pub(super) tested: AtomicU32,
    a_depth: std::sync::Mutex<Option<(wgpu::TextureView, (u32, u32))>>,
}

/// The box a census row's tests take: 0 none (layer B, never tested), 1 a grown plant's, 2 a
/// cover brick's (none for an ordinary meadow entry), 3 its sphere's (any other layer-A entry).
fn box_kind(e: &CensusEntry) -> u32 {
    match (e.layer, e.kind) {
        (2, _) => 1,
        (0, COVER) => 2,
        (0, _) => 3,
        _ => 0,
    }
}

impl CensusGpu {
    pub(super) fn new(gpu: &Gpu, pipes: Arc<CensusPipes>, list: &CensusList) -> CensusGpu {
        let rows = list.entries.iter().map(|e| e.row + 1).max().unwrap_or(1).max(1);
        let words = |label: &str, size: u64| gpu.buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shown = words("core fine census shown", u64::from(rows) * 4);
        let bits = words("core fine census test bits", u64::from(rows) * 4);
        let boxes = words("core fine census boxes", u64::from(rows) * 32);
        let mut kinds = vec![0u32; rows as usize];
        let mut spheres = vec![[0.0f32; 4]; rows as usize];
        for e in &list.entries {
            kinds[e.row as usize] = box_kind(e);
            spheres[e.row as usize] = [e.centre[0], e.centre[1], e.centre[2], e.radius];
        }
        let upload = |label: &str, bytes: &[u8]| {
            let b = words(label, bytes.len() as u64);
            gpu.queue.write_buffer(&b, 0, bytes);
            b
        };
        CensusGpu {
            pipes, shown, rows, measured: AtomicU32::new(0), plant_samples: AtomicU32::new(1),
            bits, boxes, kinds: upload("core fine census box kinds", bytemuck::cast_slice(&kinds)),
            spheres: upload("core fine census spheres", bytemuck::cast_slice(&spheres)),
            tested: AtomicU32::new(0), a_depth: std::sync::Mutex::new(None),
        }
    }

    /// What was measured (A, B, the plant layer) and each layer's samples a pixel.
    pub(super) fn layers(&self) -> ([bool; 3], [u32; 3]) {
        let m = self.measured.load(Ordering::Acquire);
        ([m & 1 != 0, false, m & 4 != 0], [life::FIG_SAMPLES, life::FIG_SAMPLES, self.plant_samples.load(Ordering::Acquire)])
    }
}

/// **The census's pipelines**, made the first time a census is asked (never for a picture
/// that is not counted).
pub(super) struct CensusPipes {
    a: wgpu::RenderPipeline,
    plant: wgpu::RenderPipeline,
    tally_ms: wgpu::ComputePipeline,
    tally: wgpu::ComputePipeline,
    /// CULL-SIZE: the cull tests (`fine_census_tests.wgsl`, in a module of their own).
    merge: wgpu::ComputePipeline,
    depth_tiles: wgpu::ComputePipeline,
    tiles: wgpu::ComputePipeline,
    cull: wgpu::ComputePipeline,
    /// HIDDEN-CULL: the cull of every entry by itself, by row.
    entry_cull: wgpu::ComputePipeline,
    boxes: wgpu::RenderPipeline,
}

/// CULL-SIZE: the samples the box test draws a picture pixel with.
const BOX_SAMPLES: u32 = 4;

/// What the census pipelines are made from (the fine pass's module and layouts).
#[derive(Clone)]
pub(super) struct CensusSource {
    pub(super) world_layout: wgpu::BindGroupLayout,
    pub(super) data_layout: wgpu::BindGroupLayout,
    pub(super) module: wgpu::ShaderModule,
    pub(super) constants: Vec<(String, f64)>,
}

/// The census's tally module, as built (the RTX 3070's shader rules check it:
/// `single_exit_tests.rs`).
pub(crate) fn tally_source() -> &'static str {
    TALLY
}

/// CULL-SIZE: the census's cull tests, composed after the cull's own source, as built.
pub(crate) fn tests_source() -> String {
    format!("{}\n{}", crate::wgpu_backend::life_feed::cull_source(), include_str!("../../../../shaders/fine_census_tests.wgsl"))
}

const TALLY: &str = r"
@group(0) @binding(0) var<storage, read_write> shown: array<atomic<u32>>;
@group(0) @binding(1) var idsMs: texture_multisampled_2d<u32>;
@group(0) @binding(2) var ids: texture_2d<u32>;

fn countId(id: u32) {
    if (id != 0u && id - 1u < arrayLength(&shown)) { atomicAdd(&shown[id - 1u], 1u); }
}

@compute @workgroup_size(8, 8)
fn tallyMs(@builtin(global_invocation_id) g: vec3<u32>) {
    if (any(g.xy >= textureDimensions(idsMs))) { return; }
    for (var s = 0u; s < textureNumSamples(idsMs); s++) {
        countId(textureLoad(idsMs, vec2<i32>(g.xy), i32(s)).x);
    }
}

@compute @workgroup_size(8, 8)
fn tally(@builtin(global_invocation_id) g: vec3<u32>) {
    if (any(g.xy >= textureDimensions(ids))) { return; }
    countId(textureLoad(ids, vec2<i32>(g.xy), 0).x);
}
";

impl CensusPipes {
    pub(super) fn build(gpu: &Gpu, src: &CensusSource) -> anyhow::Result<CensusPipes> {
        gpu.validated("core fine census", || {
            let cam_layout = life::cam_layout(gpu);
            let images_layout = life::figure_images_layout(gpu);
            let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("core fine census"),
                bind_group_layouts: &[Some(&src.world_layout), Some(&src.data_layout), Some(&cam_layout), Some(&images_layout)],
                immediate_size: 32,
            });
            let constants: Vec<(&str, f64)> = src.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let render = |label: &str, vs: &str, fs: &str, samples: u32, targets: &[Option<wgpu::ColorTargetState>]| {
                crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &src.module,
                        entry_point: Some(vs),
                        compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &src.module,
                        entry_point: Some(fs),
                        compilation_options: wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() },
                        targets,
                    }),
                    primitive: Default::default(),
                    // Over the layer's finished depth: a sample its own fragment made passes.
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::LessEqual),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                    multiview_mask: None,
                    cache: None,
                })
            };
            let id = Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::R32Uint, blend: None, write_mask: wgpu::ColorWrites::ALL });
            // CULL-SIZE: layer A's census writes each sample's view depth beside its entry.
            let a = render("core fine census A", "rcFineCensusVert", "rcFineCensusFrag", life::FIG_SAMPLES, &[id.clone(), id.clone()]);
            let plant = render("core fine census plants", "rcFinePlantCensusVert", "rcFinePlantCensusFrag", 1, &[id]);
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("core fine census tally"),
                source: wgpu::ShaderSource::Wgsl(tally_source().into()),
            });
            let compute = |entry: &str| crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                label: Some("core fine census tally"),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            // CULL-SIZE: the cull tests, composed after the cull's own source.
            let tests = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("core fine census cull tests"),
                source: wgpu::ShaderSource::Wgsl(tests_source().into()),
            });
            let test = |entry: &str| crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                label: Some("core fine census cull tests"),
                layout: None,
                module: &tests,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            });
            let boxes = crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
                label: Some("core fine census boxes"),
                layout: None,
                vertex: wgpu::VertexState { module: &tests, entry_point: Some("census_box_vert"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &tests,
                    entry_point: Some("census_box_frag"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::R8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState { count: BOX_SAMPLES, ..Default::default() },
                multiview_mask: None,
                cache: None,
            });
            Ok(CensusPipes {
                a, plant, tally_ms: compute("tallyMs"), tally: compute("tally"),
                merge: test("census_merge"), depth_tiles: test("depth_tiles"), tiles: test("census_tiles"), cull: test("census_cull"),
                entry_cull: test("census_entry_cull"), boxes,
            })
        })
    }
}

/// An id target the size and samples of `depth`'s texture.
fn ids_like(gpu: &Gpu, depth: &wgpu::TextureView) -> wgpu::Texture {
    let t = depth.texture();
    gpu.sized_texture(&wgpu::TextureDescriptor {
        label: Some("core fine census ids"),
        size: t.size(),
        mip_level_count: 1,
        sample_count: t.sample_count(),
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R32Uint,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// The groups the census draws bind (as the layer's own draws do).
pub(crate) struct CensusBinds<'a> {
    pub(crate) world: &'a wgpu::BindGroup,
    pub(crate) cam: &'a wgpu::BindGroup,
    pub(crate) images: &'a wgpu::BindGroup,
}

impl FineFrame {
    /// **TRI-WHY: layer A's entries counted** over its finished `depth` (the layer's texel
    /// (0, 0) is screen pixel `origin`, as [`FineFrame::draw`] draws it); nothing without a
    /// census.
    pub(crate) fn census_layer_a(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, origin: (u32, u32),
        screen: (u32, u32), before: u32, binds: &CensusBinds<'_>) {
        let Some(c) = &self.census else { return };
        let draws: Vec<&Draw> = self.draws.iter().filter(|d| !d.b && !d.plant).collect();
        let ids = ids_like(gpu, depth);
        let view = ids.create_view(&Default::default());
        // CULL-SIZE: each sample's view depth beside its entry, for the cull tests.
        let depths = ids_like(gpu, depth).create_view(&Default::default());
        {
            let mut pass = self.census_pass(encoder, &view, Some(&depths), depth, "core fine census A");
            pass.set_viewport(-(origin.0 as f32), -(origin.1 as f32), screen.0 as f32, screen.1 as f32, 0.0, 1.0);
            pass.set_pipeline(&c.pipes.a);
            self.census_binds(&mut pass, binds);
            for d in draws {
                let push = FinePush { k: [d.first_face as i32, before as i32, d.skin, i32::from(self.quads.is_some())], origin: self.push_origin(origin) };
                pass.set_immediates(0, bytemuck::bytes_of(&push));
                draw_direct(&mut pass, d, self.quads.is_some(), |n| [Some(0..n), None]);
            }
        }
        c.tally(gpu, encoder, &view, true);
        c.measured.fetch_or(1, Ordering::AcqRel);
        if let Ok(mut a) = c.a_depth.lock() {
            *a = Some((depths, origin));
        }
    }

    /// **TRI-WHY: the grown plants counted** over the plant layer's finished `depth` (`aa`
    /// samples a picture pixel along each axis), then the core's surface (`binds.images`
    /// naming the core's depth).
    pub(crate) fn census_plants(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, depth: &wgpu::TextureView, aa: u32, binds: &CensusBinds<'_>) {
        let Some(c) = &self.census else { return };
        let ids = ids_like(gpu, depth);
        let view = ids.create_view(&Default::default());
        {
            let mut pass = self.census_pass(encoder, &view, None, depth, "core fine census plants");
            pass.set_pipeline(&c.pipes.plant);
            self.census_binds(&mut pass, binds);
            for d in self.draws.iter().filter(|d| d.plant) {
                let push = FinePush { k: [d.first_face as i32, 0, -1, i32::from(self.quads.is_some())], origin: [aa as i32, 0, 0, 0] };
                pass.set_immediates(0, bytemuck::bytes_of(&push));
                draw_direct(&mut pass, d, self.quads.is_some(), |n| [Some(0..n), None]);
            }
        }
        c.tally(gpu, encoder, &view, false);
        c.plant_samples.store(aa * aa, Ordering::Release);
        c.measured.fetch_or(4, Ordering::AcqRel);
    }

    fn census_pass<'e>(&self, encoder: &'e mut wgpu::CommandEncoder, ids: &wgpu::TextureView, depths: Option<&wgpu::TextureView>,
        depth: &wgpu::TextureView, label: &str) -> wgpu::RenderPass<'e> {
        let target = |view| Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
        });
        let targets = [target(ids), depths.and_then(target)];
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &targets[..1 + usize::from(depths.is_some())],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        })
    }

    fn census_binds(&self, pass: &mut wgpu::RenderPass<'_>, binds: &CensusBinds<'_>) {
        pass.set_bind_group(0, binds.world, &[0]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_bind_group(2, binds.cam, &[]);
        pass.set_bind_group(3, binds.images, &[]);
        if let Some(q) = &self.quads {
            pass.set_index_buffer(q.slice(..), wgpu::IndexFormat::Uint32);
        }
    }
}

/// **CULL-SIZE: what the cull tests are run with** (`life.rs`'s, as its cull is): the view,
/// the plants' slots and their tips, the bend, the ring (its width and depth, the plant
/// commands, the cover's wind), the depth test's picture size, parallel reach and bias, and the
/// finished depths: the core's (the terrain) and the occluder layer A was drawn against (the
/// terrain and the plants, or the terrain alone).
pub(crate) struct CensusTests<'a> {
    pub(crate) view_proj: [[f32; 4]; 4],
    pub(crate) slots: (u32, u32),
    pub(crate) tips: Option<&'a wgpu::Buffer>,
    pub(crate) bend: [f32; 4],
    pub(crate) ring: [f32; 4],
    pub(crate) depth: [f32; 4],
    pub(crate) terrain: &'a wgpu::TextureView,
    pub(crate) plants: &'a wgpu::TextureView,
}

impl FineFrame {
    /// Whether this frame is a counted one with a census.
    pub(crate) fn has_census(&self) -> bool {
        self.census.is_some()
    }

    /// **CULL-SIZE: today's terrain cull, by row**: its `records` from `source` and what it
    /// kept of them (`visible`, [`crate::wgpu_backend::life_feed::LifeCull::record_fine`]'s, run
    /// for the count alone); nothing without a census.
    pub(crate) fn census_cull(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, source: &wgpu::Buffer, visible: &wgpu::Buffer, records: u32) {
        let Some(c) = &self.census else { return };
        let p = &c.pipes;
        let count = uniform(gpu, "core fine census records", bytemuck::cast_slice(&[records, 0, 0, 0]));
        let group = bind(gpu, &p.cull, &[
            (23, c.kinds.as_entire_binding()), (24, c.bits.as_entire_binding()), (30, source.as_entire_binding()),
            (31, visible.as_entire_binding()), (35, count.as_entire_binding()),
        ]);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("core fine census terrain cull"), timestamp_writes: None });
        pass.set_pipeline(&p.cull);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(records.div_ceil(64), 1, 1);
        c.tested.fetch_or(TESTED_TERRAIN_CULL, Ordering::AcqRel);
    }

    /// **HIDDEN-CULL: the terrain cull of every entry by itself, by row**: what
    /// [`crate::wgpu_backend::life_feed::LifeCull::record_entries`] marked and kept (run for the
    /// count alone); nothing without a census.
    pub(crate) fn census_entry_cull(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, kept: &crate::wgpu_backend::life_feed::EntryCulled) {
        let Some(c) = &self.census else { return };
        let p = &c.pipes;
        let rows = kept.rows.min(c.rows);
        let count = uniform(gpu, "core fine census entry rows", bytemuck::cast_slice(&[rows, 0, 0, 0]));
        let group = bind(gpu, &p.entry_cull, &[
            (23, c.kinds.as_entire_binding()), (24, c.bits.as_entire_binding()), (35, count.as_entire_binding()),
            (38, kept.marks.as_entire_binding()), (39, kept.kept.as_entire_binding()),
        ]);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("core fine census entry cull"), timestamp_writes: None });
        pass.set_pipeline(&p.entry_cull);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(rows.div_ceil(64), 1, 1);
        c.tested.fetch_or(TESTED_TERRAIN_CULL, Ordering::AcqRel);
    }

    /// **CULL-SIZE: the practical cull tests**, after the picture (layer A's census drawn, when
    /// it was): the finished depth with layer A in it, tiles of the terrain, of the terrain and
    /// plants and of everything, each row's box tested against them and drawn against that
    /// depth; nothing without a census.
    pub(crate) fn census_tests(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, t: &CensusTests<'_>) {
        let Some(c) = &self.census else { return };
        let p = &c.pipes;
        let size = t.terrain.texture().size();
        let params = uniform(gpu, "core fine census cull params", &crate::wgpu_backend::life_feed::census_params(t.view_proj, t.slots, t.bend, t.ring, t.depth));
        let still_tips;
        let tips = match t.tips {
            Some(b) => b,
            None => {
                still_tips = uniform_storage(gpu, "core fine census no tips", &[0; 4]);
                &still_tips
            }
        };
        // Layer A's view depth by sample (a sample-less stand-in when it was not drawn).
        let a = c.a_depth.lock().ok().and_then(|a| a.clone());
        let none_a = a.is_none().then(|| {
            gpu.sized_texture(&wgpu::TextureDescriptor {
                label: Some("core fine census no layer A"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: life::FIG_SAMPLES,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Uint,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }).create_view(&Default::default())
        });
        let (a_view, origin) = match (&a, &none_a) {
            (Some((v, o)), _) => (v, [o.0 as i32, o.1 as i32, 1, 0]),
            (None, Some(v)) => (v, [0; 4]),
            (None, None) => return,
        };
        let merged = gpu.sized_texture(&wgpu::TextureDescriptor {
            label: Some("core fine census finished depth"),
            size: wgpu::Extent3d { width: size.width, height: size.height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rg32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        }).create_view(&Default::default());
        let origin = uniform(gpu, "core fine census layer A origin", bytemuck::cast_slice(&origin));
        let tex = wgpu::BindingResource::TextureView;
        let merge = bind(gpu, &p.merge, &[(27, tex(t.plants)), (29, tex(a_view)), (32, tex(&merged)), (33, origin.as_entire_binding())]);
        // The tiles: of the terrain (today's), of the terrain and plants, of everything.
        let dims = [size.width.div_ceil(TILE), size.height.div_ceil(TILE)];
        let tiles: Vec<(wgpu::Buffer, wgpu::BindGroup)> = [t.terrain, t.plants, &merged].into_iter().map(|source| {
            let buffer = gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("core fine census depth tiles"),
                size: u64::from(dims[0] * dims[1]) * 4,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            let group = bind(gpu, &p.depth_tiles, &[(16, buffer.as_entire_binding()), (17, tex(source))]);
            (buffer, group)
        }).collect();
        // Each tile pass: its tiles, the bit it sets, the rows it tests, whether it boxes.
        let passes = [(0, bits::TILE_TERRAIN, 3, 1), (1, bits::TILE_ALL, 1, 0), (2, bits::TILE_ALL, 2, 0)];
        let tests: Vec<wgpu::BindGroup> = passes.iter().map(|&(i, bit, rows, boxes)| {
            let pass = uniform(gpu, "core fine census tile pass", bytemuck::cast_slice(&[bit, rows, boxes, 0u32]));
            bind(gpu, &p.tiles, &[
                (0, params.as_entire_binding()), (2, tips.as_entire_binding()), (15, tiles[i].0.as_entire_binding()),
                (19, self.arena.as_entire_binding()), (20, self.copies.as_entire_binding()), (22, c.spheres.as_entire_binding()),
                (23, c.kinds.as_entire_binding()), (24, c.bits.as_entire_binding()), (25, c.boxes.as_entire_binding()),
                (26, pass.as_entire_binding()),
            ])
        }).collect();
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("core fine census cull tests"), timestamp_writes: None });
            pass.set_pipeline(&p.merge);
            pass.set_bind_group(0, &merge, &[]);
            pass.dispatch_workgroups(size.width.div_ceil(8), size.height.div_ceil(8), 1);
            pass.set_pipeline(&p.depth_tiles);
            for (_, group) in &tiles {
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(dims[0].div_ceil(8), dims[1], 1);
            }
            pass.set_pipeline(&p.tiles);
            for group in &tests {
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups(c.rows.min(65535), c.rows.div_ceil(65535), 1);
            }
        }
        // The boxes drawn against the finished depth.
        let target = gpu.sized_texture(&wgpu::TextureDescriptor {
            label: Some("core fine census boxes"),
            size: wgpu::Extent3d { width: size.width, height: size.height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: BOX_SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        }).create_view(&Default::default());
        let boxes = bind(gpu, &p.boxes, &[
            (0, params.as_entire_binding()), (23, c.kinds.as_entire_binding()), (24, c.bits.as_entire_binding()),
            (27, tex(t.plants)), (28, tex(&merged)), (34, c.boxes.as_entire_binding()),
        ]);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("core fine census boxes"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Discard },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&p.boxes);
        pass.set_bind_group(0, &boxes, &[]);
        pass.draw(0..36, 0..c.rows);
        c.tested.fetch_or(TESTED_TILES, Ordering::AcqRel);
    }
}

/// Render pixels on a side of a depth tile (`life_cull.wgsl`'s `TILE`).
const TILE: u32 = 8;

/// A group of `pipeline`'s first layout from `(binding, resource)` pairs.
fn bind<P: GroupLayout>(gpu: &Gpu, pipeline: &P, entries: &[(u32, wgpu::BindingResource<'_>)]) -> wgpu::BindGroup {
    let entries: Vec<wgpu::BindGroupEntry<'_>> = entries.iter().map(|(binding, resource)| wgpu::BindGroupEntry { binding: *binding, resource: resource.clone() }).collect();
    gpu.bind_group(&wgpu::BindGroupDescriptor { label: Some("core fine census cull tests"), layout: &pipeline.layout0(), entries: &entries })
}

/// A pipeline's first bind group layout (compute or render).
trait GroupLayout {
    fn layout0(&self) -> wgpu::BindGroupLayout;
}

impl GroupLayout for wgpu::ComputePipeline {
    fn layout0(&self) -> wgpu::BindGroupLayout {
        self.get_bind_group_layout(0)
    }
}

impl GroupLayout for wgpu::RenderPipeline {
    fn layout0(&self) -> wgpu::BindGroupLayout {
        self.get_bind_group_layout(0)
    }
}

/// A uniform buffer holding `bytes`.
fn uniform(gpu: &Gpu, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let b = gpu.buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes.len() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    gpu.queue.write_buffer(&b, 0, bytes);
    b
}

/// A storage buffer holding `bytes`.
fn uniform_storage(gpu: &Gpu, label: &str, bytes: &[u8]) -> wgpu::Buffer {
    let b = gpu.buffer(&wgpu::BufferDescriptor { label: Some(label), size: bytes.len() as u64, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    gpu.queue.write_buffer(&b, 0, bytes);
    b
}

impl CensusGpu {
    /// Each sample of `ids` added to its entry's count.
    fn tally(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ids: &wgpu::TextureView, multisampled: bool) {
        let pipeline = if multisampled { &self.pipes.tally_ms } else { &self.pipes.tally };
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("core fine census tally"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.shown.as_entire_binding() },
                wgpu::BindGroupEntry { binding: if multisampled { 1 } else { 2 }, resource: wgpu::BindingResource::TextureView(ids) },
            ],
        });
        let size = ids.texture().size();
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("core fine census tally"), timestamp_writes: None });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(size.width.div_ceil(8), size.height.div_ceil(8), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wgpu_backend::render_core::CoreCamera;

    /// An entry of `kind` at level `level` of `levels`, its voxel `voxel` and radius `radius`
    /// (world voxels), `faces` of `whole` submitted, at `centre`, in layer A as row `row`.
    fn entry(kind: u8, level: u8, levels: u8, voxel: f32, radius: f32, faces: u32, row: u32) -> CensusEntry {
        CensusEntry {
            kind, level, levels, layer: 0, model: u32::from(kind) * 10 + u32::from(levels), row, faces, whole: 2 * faces,
            centre: [20.0, 2.0, 12.0], radius, voxel, coarsest: 0.25 * f32::from(1u8 << (levels - 1)),
        }
    }

    /// A parallel camera 50 voxels tall over a 200 x 100 picture: two pixels a world voxel
    /// everywhere in view, whatever the depth.
    fn two_px() -> (CoreView, (u32, u32)) {
        let size = (200, 100);
        (CoreCamera::orthographic([20.0, 2.0, 12.0], 30.0, 40.0, 50.0).view(size), size)
    }

    #[test]
    fn the_buckets_take_their_lower_edge_and_leave_their_upper() {
        assert_eq!([0.0, 0.49, 0.5, 0.99, 1.0, 3.99, 4.0, 7.99, 8.0, 100.0].map(voxel_bucket), [0, 0, 1, 1, 2, 3, 4, 4, 5, 5]);
        assert_eq!([0.0, 3.9, 4.0, 8.0, 16.0, 31.9, 32.0, 64.0, 1e6].map(extent_bucket), [0, 0, 1, 2, 3, 3, 4, 5, 5]);
        assert_eq!([0, 1, 4, 5, 16, 17, 64, 65].map(shown_bucket), [0, 1, 1, 2, 2, 3, 3, 4]);
        // Four samples a pixel: three samples are one pixel, 65 are 17.
        assert_eq!([0, 1, 3, 4, 5, 64, 65].map(|s| shown_px(s, 4)), [0, 1, 1, 1, 2, 16, 17]);
    }

    /// **Hand-worked**: at two pixels a voxel, voxels of 0.2, 0.4, 0.75, 1.5, 3 and 5 world
    /// voxels span 0.4, 0.8, 1.5, 3, 6 and 10 pixels (one a bucket), and radii of 0.5, 1.5,
    /// 3, 6, 12 and 20 make extents of 2, 6, 12, 24, 48 and 80 pixels (one a bucket).
    #[test]
    fn a_hand_worked_frame_falls_one_entry_a_bucket() {
        let (view, size) = two_px();
        assert!((VoxelProjection::new(&view, size).at([20.0, 2.0, 12.0]) - 2.0).abs() < 1e-3, "the fixture's scale");
        let voxels = [0.2, 0.4, 0.75, 1.5, 3.0, 5.0];
        let radii = [0.5, 1.5, 3.0, 6.0, 12.0, 20.0];
        let entries: Vec<CensusEntry> = (0..6).map(|i| {
            // Kind cover, levels 0..5 of a six-level model (the last its coarsest).
            entry(COVER, i as u8, 6, voxels[i], radii[5 - i], 10 * (i as u32 + 1), i as u32)
        }).collect();
        let c = tally(&CensusList { entries, whole: true }, &view, size, None, None);
        let k = &c.kinds[usize::from(COVER)];
        assert_eq!(k.entries_by_voxel_px, [1; 6]);
        assert_eq!(k.entries_by_extent_px, [1; 6]);
        // Faces 10..60 by level; the voxel buckets hold the same order, the extent buckets the
        // reverse (the largest radius went to level 0).
        assert_eq!(k.faces_by_voxel_px, [10, 20, 30, 40, 50, 60]);
        assert_eq!(k.faces_by_extent_px, [60, 50, 40, 30, 20, 10]);
        assert_eq!(&k.entries[..6], &[1; 6]);
        assert_eq!(&k.faces_whole[..6], &[20, 40, 60, 80, 100, 120]);
        // Only level 5 is its model's coarsest: its voxel spans 10 pixels.
        assert_eq!(k.coarsest_by_voxel_px, [0, 0, 0, 0, 0, 1]);
        assert_eq!((k.models, k.levels_min, k.levels_max, k.coarsest_min), (1, 6, 6, 8.0));
        assert_eq!((k.measured, k.hidden), (0, 0), "nothing measured without the hidden pass");
        assert!(c.whole);
    }

    /// Shown samples by row: a row with none is hidden (its faces counted), the rest fall by
    /// their pixels; entries of an unmeasured layer (B) are neither.
    #[test]
    fn hidden_entries_are_those_with_no_sample_in_a_measured_layer() {
        let (view, size) = two_px();
        let mut entries = vec![
            entry(BUILDING, 0, 2, 0.5, 2.0, 100, 0),
            entry(BUILDING, 0, 2, 0.5, 2.0, 200, 1),
            entry(BUILDING, 1, 2, 1.0, 2.0, 300, 2),
            entry(GROWN, 0, 3, 0.25, 4.0, 50, 3),
        ];
        entries[3].layer = 2;
        let mut b = entry(BUILDING, 1, 2, 1.0, 2.0, 400, 4);
        b.layer = 1;
        entries.push(b);
        // Rows 0..4: 0 samples, 3 (one pixel at four), 300 (75 pixels), 9 (plant layer at one
        // sample a pixel: 9 pixels), 0 (layer B: not read).
        let shown = [0, 3, 300, 9, 0];
        let c = tally(&CensusList { entries, whole: false }, &view, size, Some((&shown, [true, false, true], [4, 4, 1])), None);
        let b = &c.kinds[usize::from(BUILDING)];
        assert_eq!((b.measured, b.hidden, b.hidden_faces), (3, 1, 100));
        assert_eq!(b.by_shown_px, [1, 1, 0, 0, 1]);
        let g = &c.kinds[usize::from(GROWN)];
        assert_eq!((g.measured, g.hidden, g.by_shown_px), (1, 0, [0, 0, 1, 0, 0]));
        assert_eq!(c.layer_b, 1);
        assert!(c.measured_a && c.measured_plants && !c.whole);
        // One building model of two levels (kind * 10 + levels names the model here).
        assert_eq!((b.models, b.levels_min, b.levels_max), (1, 2, 2));
    }

    /// CULL-SIZE, hand-worked: four layer-A entries, two hidden and two shown, with each
    /// test's bits; a test skipping a shown entry is a miss, an entry with no box is skipped by
    /// no box test, and an entry off the picture counts as skipped by both tile tests.
    #[test]
    fn each_cull_test_counts_the_hidden_it_skips_and_the_shown_it_would_miss() {
        let (view, size) = two_px();
        let entries: Vec<CensusEntry> = (0..4).map(|i| entry(BUILDING, 0, 2, 0.5, 2.0, 10 * (i + 1), i)).collect();
        // Rows 0, 1 hidden (no samples); 2, 3 shown.
        let shown = [0, 0, 8, 8];
        use bits::*;
        let words = [
            // Off the picture, boxed (no box pixel seen), today's cull culled it.
            BOXED | OUTSIDE | TODAY_CULLED,
            // Boxed, behind everything's tiles (not the terrain's), a box pixel seen.
            BOXED | TILE_ALL | BOX_SEEN | TODAY_KEPT,
            // Shown, but the terrain tiles and its box would skip it (misses).
            BOXED | TILE_TERRAIN,
            // Shown, no box: no box test skips it; today's cull culled and kept it (kept).
            TODAY_CULLED | TODAY_KEPT,
        ];
        let tested = TESTED_TILES | TESTED_TERRAIN_CULL;
        let c = tally(&CensusList { entries, whole: true }, &view, size, Some((&shown, [true, false, false], [4, 4, 1])), Some((&words, tested)));
        let b = &c.kinds[usize::from(BUILDING)];
        assert_eq!(c.tested, tested);
        assert_eq!((b.hidden, b.hidden_faces, b.hidden_outside, b.hidden_outside_faces, b.hidden_boxed, b.hidden_boxed_faces), (2, 30, 1, 10, 2, 30));
        assert_eq!(b.tile_terrain, CullTest { skipped: 1, skipped_faces: 10, misses: 1, miss_faces: 30 });
        assert_eq!(b.tile_all, CullTest { skipped: 2, skipped_faces: 30, misses: 0, miss_faces: 0 });
        assert_eq!(b.box_drawn, CullTest { skipped: 1, skipped_faces: 10, misses: 1, miss_faces: 30 });
        assert_eq!(b.terrain_cull, CullTest { skipped: 1, skipped_faces: 10, misses: 0, miss_faces: 0 });
        // Without the hidden pass the tests count nothing.
        let none = tally(&CensusList { entries: vec![entry(BUILDING, 0, 2, 0.5, 2.0, 10, 0)], whole: true }, &view, size, None, Some((&words, tested)));
        assert_eq!((none.tested, none.kinds[usize::from(BUILDING)].tile_all), (0, CullTest::default()));
    }

    /// The oracle leaves out the hidden rows of a part that is the list counted, and nothing
    /// of a part whose entry moved, changed level or grew past the counted rows.
    #[test]
    fn the_oracle_skips_only_the_hidden_rows_of_the_list_counted() {
        let (view, size) = two_px();
        // Rows 0..3 counted in layer A; row 1 hidden; row 3 of the room's second part.
        let mut entries: Vec<CensusEntry> = (0..3).map(|i| entry(BUILDING, 1, 2, 0.5, 2.0, 10, i)).collect();
        entries.push(entry(ANIMAL, 0, 2, 0.5, 2.0, 7, 5));
        let list = CensusList { entries, whole: true };
        let o = Oracle::of(&list, view, size, &[4, 0, 4, 0, 0, 0], [true, false, true], [4, 4, 1]);
        assert_eq!((o.hidden(), o.hidden_faces()), (2, 17), "row 1 and the animal's row 5");
        let same = |i: usize| Some((u32::from(BUILDING) * 10 + 2, 1, 0, [20.0, 2.0, 12.0])).filter(|_| i < 3);
        // The first part (rows 0..3 of a room of 4) as counted.
        assert_eq!(o.skips(0, 4, 3, same), Some(vec![false, true, false]));
        // An entry moved, or at another level: the part draws whole.
        assert_eq!(o.skips(0, 4, 3, |i| same(i).map(|(m, l, a, c)| (m, l, a, if i == 2 { [20.0, 2.5, 12.0] } else { c }))), None);
        assert_eq!(o.skips(0, 4, 3, |i| same(i).map(|(m, _, a, c)| (m, 0, a, c))), None);
        // A shorter list than counted (row 2 counted past its end): whole.
        assert_eq!(o.skips(0, 4, 2, same), None);
        // The second part (rows 4..8): its row 5 the animal's, hidden.
        let animal = |i: usize| (i == 1).then_some((u32::from(ANIMAL) * 10 + 2, 0, 0, [20.0, 2.0, 12.0]));
        assert_eq!(o.skips(4, 4, 2, animal), Some(vec![false, true]));
    }

    /// The draws cut round the oracle's rows: runs of the rows it does not name, every other
    /// field kept; without rows to leave out the draws pass as they are.
    #[test]
    fn skipped_rows_cut_the_draws_into_the_runs_left() {
        use super::super::{Draw, SkipRows};
        let d = |first: u32, count: u32| Draw { b: false, plant: false, first_face: 7, faces: 3, skin: -1, first, count, spans: [0; 7], dims: [1; 3], dirs: 63 };
        let runs = |skip: Option<&[bool]>| SkipRows::new([d(0, 5), d(5, 2), d(7, 1)].into_iter(), skip).map(|x| (x.first, x.count, x.first_face)).collect::<Vec<_>>();
        assert_eq!(runs(None), [(0, 5, 7), (5, 2, 7), (7, 1, 7)]);
        let skip = [false, true, true, false, false, true, true, false];
        assert_eq!(runs(Some(&skip)), [(0, 1, 7), (3, 2, 7), (7, 1, 7)], "draw 5..7 wholly left out");
        assert_eq!(runs(Some(&[true; 8])), []);
    }
}
