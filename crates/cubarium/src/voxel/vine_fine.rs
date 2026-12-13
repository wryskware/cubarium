//! Latticevine's wall-space specimen rule. World coordinates are canonical at each
//! resolution, including edge crossings on either lap. Work on a bounded slice:
//! supply faces within six world cells (Chebyshev, wrapped) of the requested
//! output and discard the halo after baking. One edge supplies cover/parent data,
//! geometry can reach two cells below its source, bevel reads one quarter cell,
//! and a spur reads the surface under its footprint. Accents never read accents.
//! Independent overlapping slices therefore agree. Never densify an entire world.
use super::{
    colours,
    cover_looks::patch_field::{Contrast, PatchField},
    vine::{self, Accent, Density},
};
use cubarium_gpu::fine::Grid;
use cubarium_voxel::Config;
use cubarium_voxel_flora::{Face, FaceDir, FaceDraw};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod growth;
pub mod live;
pub mod draw;
mod watch;
#[cfg(test)]
mod crop_tests;
#[cfg(test)]
mod tests;

pub type Cell = [i32; 3];
type UV = [i32; 2];
pub const HALO: i32 = 6;

/// VINE-VARY: the first nine tones are the foliage ramp, dark to light: the rim swatch
/// (step 0), the leaf swatch (step 4) and the tip swatch (step 8), with three blends
/// between each pair (`mesh_shade.wgsl` blends them the same way). A leaf's step is its
/// relief (rim, leaf or tip) pulled toward the world [`Drift`] field. A packed quad
/// carries the tone in four bits.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u16)]
pub enum Tone {
    Rim,
    Rim1,
    Rim2,
    Rim3,
    Leaf,
    Leaf1,
    Leaf2,
    Leaf3,
    Tip,
    OldRunner,
    Runner,
    Node,
    Bell,
    Bead,
}

/// Steps on the foliage ramp ([`Tone`]'s first nine).
pub const FOLIAGE_STEPS: usize = 9;
/// Every tone in palette order.
pub const TONES: usize = 14;

impl Tone {
    const RAMP: [Tone; FOLIAGE_STEPS] = [
        Tone::Rim, Tone::Rim1, Tone::Rim2, Tone::Rim3, Tone::Leaf,
        Tone::Leaf1, Tone::Leaf2, Tone::Leaf3, Tone::Tip,
    ];
    /// Step `k` (0 darkest) of the foliage ramp, clamped to it.
    pub fn foliage(k: usize) -> Tone {
        Self::RAMP[k.min(FOLIAGE_STEPS - 1)]
    }
    /// FRUIT-BUNCH: whether this is a flower's or a bunch's own colour (its bells and beads),
    /// which a coarser level draws only where it fills at least half a cell ([`levels`]).
    pub fn is_accent(self) -> bool {
        matches!(self, Tone::Bell | Tone::Bead)
    }
    /// Whether this is a leaf tone (on the foliage ramp) rather than a stem or an accent.
    pub fn is_foliage(self) -> bool {
        (self as usize) < FOLIAGE_STEPS
    }
}

/// VINE-VARY (Wrysk 2026-12-07, options 1 and 3): **a world field that drifts the fine
/// vine's leaf colour and density**, as the moss's patch field drifts its colour
/// (`[render.vine]`). The field is the moss's octave sampler ([`PatchField::field_3d`])
/// read at the leaf's world position, so it runs on across faces, planes and the torus seam.
/// Read when a renderer starts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Drift {
    /// How far a leaf's colour follows the field rather than its relief, 0..1: 0 keeps the
    /// rim, leaf and tip swatches as they were; the moss gives its patch field 0.56.
    pub colour: f32,
    /// How thin the field's thinnest drifts make the carpet, 0..1: leaf height is scaled by
    /// `1 - density * (1 - field)^2`, so the runners show through where the field is low.
    /// 0 keeps the carpet as it was.
    pub density: f32,
    /// The field's octaves' wavelengths, world voxels, broad to fine (the moss's).
    pub wavelengths: [f32; 3],
    /// The octaves' relative amplitudes (the moss's); zero omits one.
    pub weights: [f32; 3],
    /// The linear contrast gain about the field's middle (the moss's 1.7).
    pub contrast: f32,
}

impl Default for Drift {
    fn default() -> Self {
        Self {
            colour: 0.56,
            density: 0.75,
            wavelengths: [12.0, 2.8, 0.6],
            weights: [0.47, 0.34, 0.19],
            contrast: 1.7,
        }
    }
}

/// The drift field's lattice salt (any fixed number: it is not a per-face seed).
const DRIFT_SALT: u64 = 0x7617_e5a1;

impl Drift {
    /// The sampler on `world`'s wrapped axes.
    fn field(&self, world: &Config) -> PatchField {
        PatchField {
            scales: self.wavelengths,
            weights: self.weights,
            periods: [world.width, if world.topology.wraps_z() { world.depth } else { 0 }],
            contrast: Contrast::Linear(self.contrast),
        }
    }
    /// The field at world point `p` (voxels), 0..1.
    pub fn at(&self, world: &Config, p: [f32; 3]) -> f32 {
        self.field(world).field_3d(p, DRIFT_SALT)
    }
    /// The foliage tone of a leaf of `relief` (0 rim, 0.5 leaf, 1 tip) where the field is
    /// `field`: the relief pulled toward the field by [`Self::colour`].
    pub fn tone(&self, relief: f32, field: f32) -> Tone {
        let s = self.colour.clamp(0.0, 1.0);
        let t = ((1.0 - s) * relief + s * field).clamp(0.0, 1.0);
        Tone::foliage((t * (FOLIAGE_STEPS - 1) as f32).round() as usize)
    }
    /// The factor on leaf height where the field is `field`.
    pub fn thickness(&self, field: f32) -> f32 {
        1.0 - self.density.clamp(0.0, 1.0) * (1.0 - field.clamp(0.0, 1.0)).powi(2)
    }
}

/// The world point (voxels) at the centre of canonical cell `p` of `scale` per voxel.
fn centre(p: Cell, scale: i32) -> [f32; 3] {
    p.map(|v| (v as f32 + 0.5) / scale as f32)
}

/// sRGB knobs in the same units as colours::vine. The node is the mock's D15 holdfast.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// VINE-VARY: the world field's colour and density drift.
    pub drift: Drift,
    pub full_at: f64,
    pub rim: u32,
    pub leaf: u32,
    pub tip: u32,
    pub old_runner: u32,
    pub runner: u32,
    pub node: u32,
    pub bell: u32,
    pub bead: u32,
}
impl Default for Look {
    fn default() -> Self {
        let swatch = colours::vine;
        let full = swatch(Density::Full, Accent::None);
        let bare = swatch(Density::Bare, Accent::None);
        Self {
            drift: Drift::default(),
            full_at: 0.5,
            rim: swatch(Density::Thin, Accent::None).body,
            leaf: full.body,
            tip: full.glint,
            old_runner: bare.body,
            runner: bare.glint,
            node: 0x510b6d,
            bell: swatch(Density::Full, Accent::Flower).body,
            bead: swatch(Density::Full, Accent::Fruit).body,
        }
    }
}
impl Look {
    /// Every tone's sRGB swatch in [`Tone`] order: the foliage ramp's blends are made per
    /// channel in sRGB, as `mesh_shade.wgsl` makes them.
    pub fn palette(&self) -> [u32; TONES] {
        let blend = |a: u32, b: u32, t: f32| {
            (0..3).fold(0, |rgb, k| {
                let [x, y] = [a, b].map(|c| ((c >> (8 * k)) & 255) as f32);
                rgb | (((x + (y - x) * t).round() as u32) << (8 * k))
            })
        };
        let mut out = [0; TONES];
        for (k, slot) in out.iter_mut().take(FOLIAGE_STEPS).enumerate() {
            let t = k as f32 / 4.0;
            *slot = if t <= 1.0 { blend(self.rim, self.leaf, t) } else { blend(self.leaf, self.tip, t - 1.0) };
        }
        out[FOLIAGE_STEPS..].copy_from_slice(&[self.old_runner, self.runner, self.node, self.bell, self.bead]);
        out
    }
    fn growth(&self, d: FaceDraw) -> f64 {
        if d.dormant {
            0.0
        } else {
            (d.leafiness / self.full_at.max(1e-6)).clamp(0.0, 1.0)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    pub draw: FaceDraw,
    pub parent: Option<Face>,
    pub distance: u32,
    /// First runner ends at the upper edge for a lip root, lower edge for a foot.
    pub lip_root: bool,
}

fn axis(dir: FaceDir) -> (usize, usize, usize, i32) {
    use FaceDir::*;
    match dir {
        PosX => (2, 1, 0, 1),
        NegX => (2, 1, 0, -1),
        PosZ => (0, 1, 2, 1),
        NegZ => (0, 1, 2, -1),
        Down => (0, 2, 1, -1),
    }
}
fn location(f: Face) -> Cell {
    [f.x as i32, f.y as i32, f.z as i32]
}
fn cell(f: Face, size: i32, [i, j]: UV, depth: i32) -> Cell {
    let (u, v, n, sign) = axis(f.dir);
    let mut p = location(f).map(|x| x * size);
    p[u] += i;
    p[v] += j;
    p[n] += if sign > 0 { size + depth } else { -1 - depth };
    p
}
fn canonical(mut p: Cell, scale: i32, w: &Config) -> Cell {
    p[0] = p[0].rem_euclid(w.width as i32 * scale);
    if w.topology.wraps_z() {
        p[2] = p[2].rem_euclid(w.depth as i32 * scale);
    }
    p
}
fn hash(words: &[i32]) -> u32 {
    let mut h = 0x9e3779b9;
    for &word in words {
        h = (h ^ word as u32).wrapping_mul(0x85ebca6b);
        h = (h ^ (h >> 13)).wrapping_mul(0xc2b2ae35);
        h ^= h >> 16;
    }
    h
}
fn unit(words: &[i32]) -> f64 {
    f64::from(hash(words)) / 4294967296.0
}

/// (low corner of shared edge, axis along it). Tangents always point in
/// increasing world coordinates, including on negative-facing walls.
fn edge(f: Face, side: usize, w: &Config) -> (Cell, usize) {
    let (u, v, n, sign) = axis(f.dir);
    let mut p = location(f);
    p[n] += i32::from(sign > 0);
    p[v] += i32::from(side == 0);
    p[u] += i32::from(side == 1);
    (canonical(p, 1, w), if side % 2 == 0 { u } else { v })
}
fn endpoint(side: usize, t: i32) -> UV {
    [[t, 7], [7, t], [t, 0], [0, t]][side]
}

/// Canonical address wins an overlap within the same drawing layer, so merging
/// workers never turns iteration order into a colour or silhouette decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd)]
struct Paint {
    priority: u8,
    face: Face,
    tone: Tone,
}
type Layer = rustc_hash::FxHashMap<Cell, Paint>;
fn ink(layer: &mut Layer, p: Cell, paint: Paint) {
    layer
        .entry(p)
        .and_modify(|old| *old = (*old).max(paint))
        .or_insert(paint);
}

pub struct Wall<'a> {
    world: &'a Config,
    faces: BTreeMap<Face, Input>,
    edges: BTreeMap<(Cell, usize), Vec<Face>>,
}
impl<'a> Wall<'a> {
    pub fn new(world: &'a Config, input: impl IntoIterator<Item = Input>) -> Self {
        let mut wall = Self {
            world,
            faces: BTreeMap::new(),
            edges: BTreeMap::new(),
        };
        for mut item in input {
            let wrap = |mut f: Face| {
                let p = canonical(location(f), 1, world);
                f.x = p[0] as u32;
                f.z = p[2] as u32;
                f
            };
            item.draw.face = wrap(item.draw.face);
            item.parent = item.parent.map(wrap);
            wall.faces.insert(item.draw.face, item);
        }
        for &f in wall.faces.keys() {
            for side in 0..4 {
                wall.edges.entry(edge(f, side, world)).or_default().push(f);
            }
        }
        wall
    }
    fn air(&self, p: Cell, scale: i32, solid: &impl Fn(Cell) -> bool) -> bool {
        let q = canonical(p.map(|x| x.div_euclid(scale)), 1, self.world);
        (0..self.world.height as i32).contains(&q[1])
            && (0..self.world.depth as i32).contains(&q[2])
            && !solid(q)
    }
    fn neighbours(&self, f: Face, side: usize) -> impl Iterator<Item = Face> + '_ {
        self.edges
            .get(&edge(f, side, self.world))
            .into_iter()
            .flatten()
            .copied()
            .filter(move |&g| g != f)
    }
    fn stair(&self, f: Face, side: usize) -> Option<Face> {
        if f.dir == FaceDir::Down || side % 2 == 1 {
            return None;
        }
        let (_, _, n, sign) = axis(f.dir);
        let d = if side == 0 { 1 } else { -1 };
        let mut p = location(f);
        p[n] -= d * sign;
        p[1] += d;
        let [x, y, z] = canonical(p, 1, self.world);
        let g = Face::new(x as u32, y.try_into().ok()?, z.try_into().ok()?, f.dir);
        self.faces.contains_key(&g).then_some(g)
    }
    /// VINE-VARY: a vine face of the same direction one voxel over the edge on `side` and
    /// one plane in or out (a stair step of a rounded or stepped wall), on any side.
    fn step(&self, f: Face, side: usize) -> Option<Face> {
        let (u, v, n, _) = axis(f.dir);
        [-1, 1].into_iter().find_map(|d| {
            let mut p = location(f);
            p[[v, u, v, u][side]] += if side < 2 { 1 } else { -1 };
            p[n] += d;
            let [x, y, z] = canonical(p, 1, self.world);
            let g = Face::new(x.try_into().ok()?, y.try_into().ok()?, z.try_into().ok()?, f.dir);
            self.faces.contains_key(&g).then_some(g)
        })
    }

    /// Finest cubes with the winning source face, suitable for grouping by output
    /// cell/slice. Solid receives canonical world voxel addresses only.
    pub fn cubes(&self, look: &Look, solid: impl Fn(Cell) -> bool) -> BTreeMap<Cell, (Face, Tone)> {
        let (mut stems, quarters, spurs) = self.stamps(|_| true, |input, stems, quarters|
            self.grow(input, look, &solid, stems, quarters));
        self.paint(&solid, &mut stems, quarters, spurs);
        stems.into_iter().map(|(p, c)| (p, (c.face, c.tone))).collect()
    }

    fn grow(&self, input: Input, look: &Look, solid: &impl Fn(Cell) -> bool,
            stems: &mut Layer, quarters: &mut Layer) -> UV {
        let tree = growth::tree(self, input, solid, stems);
        growth::clumps(self, input, look, &tree, solid, quarters);
        tree.spot
    }

    fn stamps(&self, grow: impl Fn(Face) -> bool,
              mut stamp: impl FnMut(Input, &mut Layer, &mut Layer) -> UV) -> (Layer, Layer, Vec<Face>) {
        let mut stems = Layer::default();
        let mut quarters = Layer::default();
        let mut spurs = Vec::with_capacity(self.faces.len());
        for (&f, input) in &self.faces {
            if !grow(f) { continue; }
            stamp(*input, &mut stems, &mut quarters);
            spurs.push(f);
        }
        (stems, quarters, spurs)
    }

    fn paint(&self, solid: &impl Fn(Cell) -> bool, stems: &mut Layer, quarters: Layer, spurs: Vec<Face>) {
        // Each quarter can add at most eight fine cubes. Grow the stems map once
        // before expanding the foliage instead of rehashing it as the patch fills.
        stems.reserve(8 * quarters.len());
        for (&p, paint) in &quarters {
            let supported: [[bool; 2]; 3] = std::array::from_fn(|axis|
                [-1, 1].map(|step| {
                    let mut q = p;
                    q[axis] += step;
                    quarters.contains_key(&canonical(q, 4, self.world)) || !self.air(q, 4, &solid)
                }));
            for bits in 0..8 {
                let b: Cell = std::array::from_fn(|a| (bits >> a) & 1);
                if (0..3).any(|a| supported[a][b[a] as usize]) {
                    let q = std::array::from_fn(|a| 2 * p[a] + b[a]);
                    ink(stems, q, *paint);
                }
            }
        }
        let mut accents = quarters;
        accents.clear();
        // FRUIT-BUNCH: the sim's spurs hang only on its bunches, and each is drawn as one.
        for f in spurs {
            growth::bunch(self, self.faces[&f], &|p| stems.contains_key(&p), solid, &mut accents);
        }
        stems.extend(accents);
    }

    /// Last level uses the presenter's cell arbitration, density and accent.
    pub fn plain(
        &self,
        root: impl Fn(u64) -> Option<cubarium_voxel_flora::Site>,
    ) -> Vec<vine::VineCell> {
        let draws: Vec<_> = self.faces.values().map(|i| i.draw).collect();
        vine::cells(&draws, self.world, root)
    }
}

/// Occupancy statistics survive the choice of silhouette at each level. The
/// drawing mask is separate so a clipped corner still contributes its weight
/// and colour at the next level.
pub struct VineLevel {
    pub grid: Grid,
    pub drawn: Vec<bool>,
}

/// FRUIT-BUNCH: by level, the share of a cell's finest cells that must be set for it to be
/// drawn in a bell's or a bead's colour (the finest level draws every set cell). About the
/// share a twice-size bunch fills of the cells it spans, so it keeps about its size.
pub(crate) const ACCENT_FILL: [f32; 3] = [0.0, 0.5, 0.25];

/// Whether palette index `c` is an accent tone ([`Tone::is_accent`]).
pub(crate) fn accent_colour(c: u16) -> bool {
    c == Tone::Bell as u16 || c == Tone::Bead as u16
}

/// Downsample one contiguous output brick in world-aligned coordinates.
/// At a seam, use one brick per canonical interval (or unwrap its cells
/// together first). The fourth level is Wall::plain, on the same world cells.
pub fn levels(cubes: impl IntoIterator<Item = (Cell, Tone)>) -> [VineLevel; 3] {
    let finest = Grid::from_cells(cubes.into_iter().map(|(p, t)| (p, t as u16, 0)));
    let quarter = finest.downsample();
    let half = quarter.downsample();
    // FRUIT-BUNCH: a cell whose colour is a bell's or a bead's is drawn at a coarser level only
    // where it is full enough ([`ACCENT_FILL`]), so a bunch keeps about its size instead of
    // every corner of it filling a whole coarse cell (the chunky bright squares).
    let keep = |grid: &Grid, level: usize, mut drawn: Vec<bool>| {
        for (i, d) in drawn.iter_mut().enumerate() {
            if *d && accent_colour(grid.colour[i]) && grid.cover[i] < ACCENT_FILL[level] {
                *d = false;
            }
        }
        drawn
    };
    let masks = [
        finest.mask(1.0),
        keep(&quarter, 1, quarter.ball(&finest, 1)),
        keep(&half, 2, half.ball(&finest, 2)),
    ];
    let mut masks = masks.into_iter();
    [finest, quarter, half].map(|grid| VineLevel {
        grid,
        drawn: masks.next().unwrap(),
    })
}
