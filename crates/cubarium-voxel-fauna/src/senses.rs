//! **Phase-one sensing**: the detritus cue field, the chem/light receptors, the material
//! cone, and the shared occupancy query they read (`design/voxel-senses.md` §1, §3, §4;
//! `design/voxel-senses-phase1-plan.md`, "Initial cue field settings").
//!
//! Phase one has exactly **one cue channel**. Its field is a set of support-layer
//! nodes — exposed support faces, keyed by the cell of the solid voxel whose top face they
//! are — connected only to same-height orthogonal neighbours through the open near-surface
//! medium. Roof and floor never share a node, and there is no vertical transport. Source
//! strength is the **actual detritus stock** per site — the litter and the carrion on
//! it (decisions §3) — so a depleted patch stops emitting while its residue decays. The
//! shredder's third food, glowcap cap tissue, is found at the mouth and is not a source
//! ([`DetritusField`]). It was the litter stock alone until 2026-09-22, and on a world
//! holding only litter it still is; the observation channel is `Chem(detritus)` since
//! contract v2 (it was `Chem(litter)` under schema 1), in the same slot.
//!
//! # The update, in one place
//!
//! Every [`UPDATE_TICKS`] ticks (0.5 s at 20 Hz), in this fixed order — the same order in
//! settling and live updates:
//!
//! 1. **Emission**: each node whose site holds detritus gains `min(detritus / emit_reference, 1) ·
//!    UPDATE_S` cue units.
//! 2. **Decay**: every worked node decays with half-life [`CueConfig::half_life_s`].
//! 3. **Diffusion**: a convex nearest-neighbour mix of [`CueConfig::diffuse_fraction`]; a missing or
//!    blocked neighbour reflects the local value.
//! 4. **Discard**: values below [`CueConfig::threshold`] are dropped.
//!
//! Only the active set (nodes holding a value or a source) plus their immediate neighbours
//! is processed — never a per-animal emitter scan. Terrain connectivity is cached and
//! rebuilt only when the world's [`terrain_version`](VoxelView) or shape changes.
//!
//! # Reading it back
//!
//! `Chem` is sampled by **connectivity-aware bilinear interpolation** among the same-layer
//! nodes of the receptor's cell; a corner that is not a support face (a wall, another
//! floor) is excluded and the weights renormalize, so a reading never interpolates through
//! a wall or off one floor onto another. An unsupported receptor is invalid. `Light` is
//! uniform sky illumination × terrain exposure (no canopy, no emission — a glowcap is
//! invisible). The browser's `Cone` runs a fixed ray fan against a shared occupancy map of
//! stands, surface resources and animal bodies, with terrain/water/wood/litter occluding
//! without being exposed as classes.
//!
//! # Occlusion, contract v2 (D3, D4)
//!
//! Terrain stops a ray. **Free water stops it only below its surface**: a cell holding
//! fill `f` is water from its floor up to `f × cell height`, and air above that — no new
//! constant. **A ground pool stops it only in the whole voxels its pile fills**
//! ([`cubarium_voxel_flora::FloraConfig::pile_cells`]: each organic stock's mass over its own
//! bulk density, over the face; SIGHT-PUSH, Wrysk 2026-12-02: real density, whole voxels), so
//! a pile short of one voxel blocks nothing and a taller one blocks its full cells. **The strip's `z` edge is solid**: a ray leaving the `z` range is a hit, not
//! a miss, because a body cannot go there. A ray leaving the top of the world is open sky.
//! The same clauses are [`crate::manifest::OCCLUSION_RULE`], in the digest.
//!
//! A ray is walked **cell by cell** (Amanatides–Woo, [`Dda`]): every cell it passes
//! through, once, in order; a hit is at the ray's entry into the struck cell, and water
//! and a pool are entered where the ray crosses their surface plane
//! ([`crate::manifest::CONE_TRAVERSAL`], in the browser's digest).
//!
//! # Ownership
//!
//! A [`Senses`] is **per-arena state**, owned by the arena that builds it and settled
//! before the first observation. The static tick receives it through
//! [`Fauna::step_with_senses`](crate::Fauna::step_with_senses) (a new method; the live
//! [`Fauna::step`](crate::Fauna::step) signature is untouched and has no senses). There is
//! no per-read energy bill: sensing is computed, not billed.

use rustc_hash::FxHashMap;

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraView, Ground, Site, StandLayer};

use crate::Pose;
use crate::CueConfig;
use crate::manifest::Manifest;

/// Field updates run every this many ticks (0.5 s at 20 Hz).
pub const UPDATE_TICKS: u64 = 10;
/// Seconds of emission and decay each update covers.
pub const UPDATE_S: f64 = 0.5;
/// Settling budget: at most this many field updates.
pub const SETTLE_MAX_UPDATES: usize = 120;
/// Settling convergence: stop when the max per-node change stays below this for
/// [`SETTLE_STABLE`] consecutive updates.
const SETTLE_EPS: f64 = 1e-4;
const SETTLE_STABLE: u32 = 8;

/// **How often a smell field re-reads its sources**, in fauna ticks (SIM3X-SMELL,
/// 2026-12-02): [`CueConfig::field_period_s`] in whole [`UPDATE_S`] steps, at least one, times
/// [`UPDATE_TICKS`], so a scan always falls on one of the field's own update ticks. Each field
/// still updates every [`UPDATE_TICKS`]; between scans it emits the sources its last scan held.
/// 40 ticks (2 s) by default; 10 (0.5 s) scans on every update, as before.
pub fn source_scan_ticks(cue: &CueConfig) -> u64 {
    let steps = cue.field_period_s / UPDATE_S;
    let steps = if steps.is_finite() { steps.round().max(1.0) as u64 } else { 1 };
    steps * UPDATE_TICKS
}

/// DETRITUS-SPIKE: a cue field update walks the whole graph in node ranges on the pool
/// ([`DetritusField::update_dense`]) when the nodes holding a value plus the held sources are
/// at least one in `DENSE_SHARE` of the graph's nodes. Below it the sparse working-set update
/// is cheaper. Either path gives the same values; only the cost differs.
const DENSE_SHARE: usize = 8;
/// No dense update on a graph smaller than this: the lists cost nothing there.
const DENSE_MIN_NODES: usize = 1024;
/// The smallest node range of a dense update's pool job.
const DENSE_MIN_RANGE: usize = 1024;
/// The smallest ground or stand range of a source scan's pool job.
const SCAN_MIN_ENTRIES: usize = 1024;

fn decay_factor(cue: &CueConfig) -> f64 {
    (-(std::f64::consts::LN_2 * UPDATE_S / cue.half_life_s)).exp()
}

/// The support-layer adjacency graph for one terrain geometry.
///
/// A node is one exposed support face (the solid voxel whose top face is exposed). Two
/// nodes at the **same height** are neighbours when their columns are orthogonally
/// adjacent — a column with no support face at that height is a barrier, so a wall breaks
/// the layer and a roof never meets the floor beneath it. Pure geometry: rebuilt only when
/// `terrain_version` or the shape changes.
///
/// **Dense** (`design/handoffs/voxel-hot-path-geometry-2026-09-24.md`, item 5): nodes are
/// numbered column by column, a column's nodes found from its first node, and each node
/// carries its neighbour in each of the four directions — no hashing on the update path.
/// Shared by reference between the clones of a settled field: an episode's clone of a
/// fixture's field copies no geometry.
#[derive(Clone, Debug, Default)]
struct Connectivity {
    wrap_z: bool,
    version: u64,
    /// The runtime identity of the world it was built or patched on
    /// ([`VoxelView::terrain_cache_key`]): only that world's change record may patch it.
    world: Option<u64>,
    width: u32,
    height: u32,
    depth: u32,
    /// Per column `z * width + x`, its first node; `plane + 1` entries, so column `k`'s
    /// nodes are `col_start[k]..col_start[k + 1]`, ascending in `y`.
    col_start: Vec<u32>,
    /// Per node: the `Config::index` of its support face's solid voxel, and its row.
    cell: Vec<usize>,
    y: Vec<u32>,
    /// Per node: its same-height neighbour node in the directions `-x`, `+x`, `-z`, `+z`
    /// ([`DIRS`]), [`NO_NODE`] where there is none (a barrier or the strip's end).
    neighbors: Vec<[u32; 4]>,
}

/// The four same-height directions, in the order the diffusion sums them.
const DIRS: [(i64, i64); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

/// No node in that direction.
const NO_NODE: u32 = u32::MAX;

impl Connectivity {
    fn current(&self, view: &VoxelView<'_>) -> bool {
        let c = view.config;
        self.version == view.terrain_version
            && self.width == c.width
            && self.height == c.height
            && self.depth == c.depth
            && self.wrap_z == c.topology.wraps_z()
    }

    fn build(view: &VoxelView<'_>) -> Connectivity {
        let c = view.config;
        let plane = c.width as usize * c.depth as usize;
        let mut col_start: Vec<u32> = Vec::with_capacity(plane + 1);
        let mut cell: Vec<usize> = Vec::new();
        let mut ys: Vec<u32> = Vec::new();
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                col_start.push(cell.len() as u32);
                let mut from = 0;
                while let Some(y) = view.lowest_support_in(x, z, from, c.height) {
                    cell.push(c.index(x, y, z));
                    ys.push(y);
                    from = y + 1;
                }
            }
        }
        col_start.push(cell.len() as u32);
        let mut graph = Connectivity {
            wrap_z: c.topology.wraps_z(),
            version: view.terrain_version,
            world: view.terrain_cache_key().map(|k| k.0),
            width: c.width,
            height: c.height,
            depth: c.depth,
            col_start,
            cell,
            y: ys,
            neighbors: Vec::new(),
        };
        let mut neighbors = Vec::with_capacity(graph.cell.len());
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                let col = graph.column(x, z);
                for n in graph.col_start[col]..graph.col_start[col + 1] {
                    neighbors.push(graph.neighbours_of(x, z, graph.y[n as usize]));
                }
            }
        }
        graph.neighbors = neighbors;
        graph
    }

    /// The same-height neighbours of the face on row `y` of column `(x, z)`.
    fn neighbours_of(&self, x: i64, z: u32, y: u32) -> [u32; 4] {
        let mut nb = [NO_NODE; 4];
        for (k, (dx, dz)) in DIRS.into_iter().enumerate() {
            let nz = i64::from(z) + dz;
            let wrap = cubarium_voxel::Wrap { width: self.width, depth: self.depth, wrap_z: self.wrap_z };
            let Some(nz) = wrap.z(nz) else { continue };
            nb[k] = self.node_at(self.column(x + dx, nz as u32), y).unwrap_or(NO_NODE);
        }
        nb
    }

    /// **The graph brought to `view`'s terrain from the change record** (TERRAIN-EDITS), when
    /// it is this world's and every column a solidity flip touched keeps its count of support
    /// faces (a dig or a wall moves a column's top face; it rarely opens or closes a ledge):
    /// the nodes keep their numbers, the touched columns' faces are read again, and so are
    /// the neighbours of every node in them and in their four neighbour columns — exactly
    /// what [`Connectivity::build`] gives, node for node. `None`: build whole.
    fn patched(&self, view: &VoxelView<'_>) -> Option<Connectivity> {
        let c = view.config;
        if (self.width, self.height, self.depth, self.wrap_z) != (c.width, c.height, c.depth, c.topology.wraps_z())
            || self.world.is_none()
            || self.world != view.terrain_cache_key().map(|k| k.0)
        {
            return None;
        }
        let plane = c.width as usize * c.depth as usize;
        if self.col_start.len() != plane + 1 {
            return None;
        }
        let mut cols: Vec<usize> = view
            .terrain_changes_since(self.version)?
            .filter(|e| e.flips())
            .map(|e| e.cell as usize % plane)
            .collect();
        cols.sort_unstable();
        cols.dedup();
        if cols.len() * 4 > plane {
            return None;
        }
        let mut g = self.clone();
        let mut faces = Vec::new();
        for &col in &cols {
            let (x, z) = ((col % c.width as usize) as i64, (col / c.width as usize) as u32);
            faces.clear();
            let mut from = 0;
            while let Some(y) = view.lowest_support_in(x, z, from, c.height) {
                faces.push(y);
                from = y + 1;
            }
            let (a, b) = (g.col_start[col] as usize, g.col_start[col + 1] as usize);
            if faces.len() != b - a {
                return None;
            }
            for (k, &y) in faces.iter().enumerate() {
                g.y[a + k] = y;
                g.cell[a + k] = c.index(x, y, z);
            }
        }
        let mut near: Vec<usize> = Vec::with_capacity(cols.len() * 5);
        for &col in &cols {
            let (x, z) = ((col % c.width as usize) as i64, (col / c.width as usize) as u32);
            near.push(col);
            for (dx, dz) in DIRS {
                let nz = i64::from(z) + dz;
                if let Some(nz) = c.wrap().z(nz) {
                    near.push(g.column(x + dx, nz));
                }
            }
        }
        near.sort_unstable();
        near.dedup();
        for col in near {
            let (x, z) = ((col % c.width as usize) as i64, (col / c.width as usize) as u32);
            for n in g.col_start[col]..g.col_start[col + 1] {
                g.neighbors[n as usize] = g.neighbours_of(x, z, g.y[n as usize]);
            }
        }
        g.version = view.terrain_version;
        Some(g)
    }

    /// The column index of `(x, z)`, `x` wrapped; `z` in range.
    fn column(&self, x: i64, z: u32) -> usize {
        z as usize * self.width as usize + x.rem_euclid(i64::from(self.width)) as usize
    }

    /// The node on row `y` of column `col`, if that face is one.
    fn node_at(&self, col: usize, y: u32) -> Option<u32> {
        let (a, b) = (
            *self.col_start.get(col)? as usize,
            *self.col_start.get(col + 1)? as usize,
        );
        self.y[a..b]
            .iter()
            .position(|&ny| ny == y)
            .map(|k| (a + k) as u32)
    }

    /// The node on the face `(x, y, z)`, if it is one.
    fn node(&self, x: i64, y: u32, z: u32) -> Option<u32> {
        if z >= self.depth || self.width == 0 {
            return None;
        }
        self.node_at(self.column(x, z), y)
    }

    fn len(&self) -> usize {
        self.cell.len()
    }
}

/// Sparse concentration history at the last update of one cue. Cell indices
/// survive a terrain edit which renumbers or removes support faces.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SavedCue {
    terrain: Option<u64>,
    #[serde(with = "saved_levels")]
    levels: Vec<(usize, f64)>,
    /// The sources the field's last scan read and its updates emit until the next
    /// (SIM3X-SMELL): `None` before any scan, which the next update then makes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held: Option<SavedHeld>,
}

/// A cue field's held sources in a save: the scan period they were read in
/// ([`cubarium_voxel::cadence::period_of`]) and each source face's cell with the emission it
/// adds per update, ascending by cell.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SavedHeld {
    period: u64,
    #[serde(with = "saved_levels")]
    sources: Vec<(usize, f64)>,
}

/// Store gaps between sorted active cell indices. Group equal-significance
/// bytes of the concentrations so disk compression can see their common
/// prefixes while preserving every bit used by the next diffusion step.
mod saved_levels {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Packed {
        #[serde(with = "cubarium_voxel::statecodec::compact")]
        gaps: Vec<usize>,
        #[serde(with = "cubarium_voxel::statecodec::bytes")]
        values: Vec<u8>,
    }

    pub(super) fn serialize<S: Serializer>(levels: &[(usize, f64)], serializer: S) -> Result<S::Ok, S::Error> {
        let mut previous = 0;
        let gaps = levels.iter().map(|&(cell, _)| {
            let gap = cell - previous;
            previous = cell;
            gap
        }).collect();
        let mut values = vec![0; levels.len() * 8];
        for (i, (_, level)) in levels.iter().enumerate() {
            for (lane, byte) in level.to_le_bytes().into_iter().enumerate() {
                values[lane * levels.len() + i] = byte;
            }
        }
        Packed { gaps, values }.serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<(usize, f64)>, D::Error> {
        use serde::de::Error;
        let Packed { gaps, values } = Packed::deserialize(deserializer)?;
        let count = gaps.len();
        if count.checked_mul(8) != Some(values.len()) {
            return Err(D::Error::custom("wrong number of saved cue concentrations"));
        }
        let mut cell = 0usize;
        gaps.into_iter().enumerate().map(|(i, gap)| {
            cell = cell.checked_add(gap).ok_or_else(|| D::Error::custom("saved cue cell out of range"))?;
            if i > 0 && gap == 0 {
                return Err(D::Error::custom("duplicate saved cue cell"));
            }
            let bytes = std::array::from_fn(|lane| values[lane * count + i]);
            Ok((cell, f64::from_le_bytes(bytes)))
        }).collect()
    }
}

/// The ambient receptors' history between samples. The next phase is given by
/// the saved fauna tick. Connectivity, diffusion scratch and lighting are derived.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, bevy_ecs::prelude::Resource)]
pub struct SavedSenses {
    // Retained in the extension layout. The loaded fauna config supplies the
    // active settings, including any defaults migrated at load.
    cue: CueConfig,
    detritus: SavedCue,
    fungal: SavedCue,
    film: SavedCue,
    #[serde(with = "cubarium_voxel::statecodec::compact")]
    trends: std::collections::BTreeMap<u64, f64>,
}

/// The **detritus** cue field: one value per support-layer node.
///
/// Named for what it carries since decisions §3: the source at a face is the **litter
/// and carrion** on it — matter that decays and smells — with the litter field's own
/// emission curve, transport, decay and threshold
/// (`design/handoffs/voxel-diets-2026-09-22.md`). On a world holding only litter it is
/// the litter field it has always been, value for value.
///
/// **Glowcap cap tissue is a shredder's food and is not one of this field's sources**
/// (decisions §3, amended 2026-09-22 on the measurement below): a cap is *found*, by
/// contact and taste at the mouth, and not *smelled*. It was a source for one build and
/// the measurement rejected it — emission is `min(stock / M_EMIT, 1)` with `M_EMIT`
/// 0.05, so on `default` each of the nine caps (0.106) saturated exactly as each of the
/// eight litter tiles (0.2) does, nearly tripling the source count with a food a
/// shredder empties in a bite; the lineage went extinct at about minute 300 against 10
/// alive at six hours without it, and 17 shredders were alive at 60 minutes with the
/// caps out of the cue against 4 with them in
/// (`design/7_Research/voxel-census-2026-09-20.md`, "Diets, 2026-09-22"). Weighting a
/// source by its class was rejected as a knob.
///
/// The observation channel it feeds is `Chem(detritus)` (contract v2; `Chem(litter)`
/// under schema 1), in the same slot and width.
///
/// **Dense** (hot-path geometry, item 5): one value per node of the graph, the nodes
/// holding one listed, and per-node scratch reused across updates — no hash map and no
/// sort on the update path. The arithmetic is the map field's, node for node and in the
/// same order, so every reading is the map field's.
#[derive(Clone, Debug, Default)]
pub(crate) struct DetritusField {
    /// What emits into it ([`CueSource`]): ground detritus (the shredder's field, the
    /// default) or saprotroph cap stock (the capgnawer's fungal field, roster R1). The
    /// transport, decay, threshold and emission curve are the same for both.
    source: CueSource,
    /// Levels awaiting their first update on edited terrain.
    loaded: Option<SavedCue>,
    /// Cue units per node; zero where the node holds nothing (every held value is at
    /// least [`CueConfig::threshold`]).
    value: Vec<f64>,
    /// The nodes holding a value.
    active: Vec<u32>,
    graph: std::sync::Arc<Connectivity>,
    /// Per-node scratch for one update: the update it was last put in the working set
    /// (`epoch`), its emission, its value after emission and decay.
    seen: Vec<u32>,
    emit: Vec<f64>,
    prime: Vec<f64>,
    epoch: u32,
    work: Vec<u32>,
    /// **The held sources** (SIM3X-SMELL): each source node and the emission it adds per
    /// update, in scan order, as the last scan read them. Every update emits these; only an
    /// update in a new scan period ([`source_scan_ticks`]) reads the world for them again.
    held: Vec<(u32, f64)>,
    /// The scan period `held` was read in; `None` when nothing is held or an update without
    /// a period ([`DetritusField::update`], settling) read it, so the next update rescans.
    held_period: Option<u64>,
    /// Whether `emit` holds the held sources' emission on every node and zero elsewhere
    /// (DETRITUS-SPIKE's dense update); a sparse update or a scan through the scratch clears it.
    emit_dense: bool,
    /// **The node of each ground entry's site, by ground position** (DETRITUS-SPIKE), as the
    /// last scan found it: a scan reads an entry's node here when the site there is the
    /// entry's, and looks it up in the graph (and notes it) otherwise. The ground is in site
    /// order, the graph in column order, so the lookups stride across the graph; the notes are
    /// read in order. Cleared when the graph changes; shared by clones until one scans.
    site_nodes: std::sync::Arc<Vec<(Site, u32)>>,
    /// The field's own numbers ([`CueConfig`]): half-life, diffusion, discard threshold
    /// and the emission reference.
    cue: CueConfig,
}

/// What a cue field's sources are. One field type carries both; only the source scan
/// differs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CueSource {
    /// Litter plus carrion on each support face ([`detritus_of`]): `Chem(detritus)`.
    #[default]
    Detritus,
    /// The **fungal** field (roster R1): each support face a saprotroph stand is rooted on
    /// emits by its cap stock (the stand's foliage), `min(cap / emit_reference, 1)` — the
    /// detritus field's curve. Litter and carrion are not sources: `Chem(fungal)`, the
    /// capgnawer's, does not answer a litter pile.
    Fungal,
    /// The **film** field (roster R2b): each support face holding glassfilm emits by its
    /// film stock against the film's capacity per face, `min(film / capacity, 1)`.
    /// `Chem(film)`, the ripple-snail's; litter, carrion and caps are not sources.
    Film,
}

#[cfg(test)]
#[path = "source_scan_tests.rs"]
mod source_scan_tests;

#[cfg(test)]
#[path = "dense_field_tests.rs"]
mod dense_field_tests;

/// The detritus stock at one support face — its litter plus its carrion — and
/// therefore the emitter strength.
///
/// Two things a shredder can reach are deliberately **not** in it. A glowcap cap is its
/// food and is found at the mouth rather than smelled across a floor
/// ([`DetritusField`]); dead wood is a glowcap's substrate and not a shredder's food at
/// all, so a cue over a log would send the animal to something it cannot eat.
fn detritus_of(g: &Ground) -> f64 {
    g.litter + g.carrion
}

#[cfg(feature = "profile")]
impl CueSource {
    /// The profile counter `cue.<field>.<what>` (SIM3X-SMELL's counts per tick).
    fn counter(self, what: &str) -> &'static str {
        match (self, what) {
            (CueSource::Detritus, "sources_scanned") => "cue.detritus.sources_scanned",
            (CueSource::Fungal, "sources_scanned") => "cue.fungal.sources_scanned",
            (CueSource::Film, "sources_scanned") => "cue.film.sources_scanned",
            (CueSource::Detritus, "held") => "cue.detritus.held",
            (CueSource::Fungal, "held") => "cue.fungal.held",
            (CueSource::Film, "held") => "cue.film.held",
            (CueSource::Detritus, "graph") => "cue.detritus.graph",
            (CueSource::Fungal, "graph") => "cue.fungal.graph",
            (CueSource::Film, "graph") => "cue.film.graph",
            (CueSource::Detritus, "sources") => "cue.detritus.sources",
            (CueSource::Fungal, "sources") => "cue.fungal.sources",
            (CueSource::Film, "sources") => "cue.film.sources",
            (CueSource::Detritus, "diffuse") => "cue.detritus.diffuse",
            (CueSource::Fungal, "diffuse") => "cue.fungal.diffuse",
            (CueSource::Film, "diffuse") => "cue.film.diffuse",
            (CueSource::Detritus, _) => "cue.detritus.nodes_visited",
            (CueSource::Fungal, _) => "cue.fungal.nodes_visited",
            (CueSource::Film, _) => "cue.film.nodes_visited",
        }
    }
}

impl DetritusField {
    fn snapshot(&self) -> SavedCue {
        if let Some(saved) = &self.loaded {
            return saved.clone();
        }
        let mut levels: Vec<_> = self.active.iter().map(|&n| {
            let i = n as usize;
            (self.graph.cell[i], self.value[i])
        }).collect();
        levels.sort_unstable_by_key(|&(cell, _)| cell);
        let held = self.held_period.map(|period| {
            let mut sources: Vec<_> = self.held.iter().map(|&(n, e)| (self.graph.cell[n as usize], e)).collect();
            sources.sort_unstable_by_key(|&(cell, _)| cell);
            SavedHeld { period, sources }
        });
        SavedCue { terrain: (self.graph.width != 0).then_some(self.graph.version), levels, held }
    }

    fn ensure_graph(&mut self, view: &VoxelView<'_>) {
        if self.graph.current(view) {
            return;
        }
        #[cfg(feature = "profile")]
        let mut _reader_timer = cubarium_voxel::profile::reader_timer(cubarium_voxel::profile::Reader::LitterGraph);
        // TERRAIN-EDITS: patched from the change record when the edits keep every touched
        // column's face count, else built whole; the values are carried the same way.
        let graph = match self.graph.patched(view) {
            Some(g) => g,
            None => {
                #[cfg(feature = "profile")]
                _reader_timer.whole();
                Connectivity::build(view)
            }
        };
        // Terrain changed: drop values for nodes that no longer exist and keep the
        // rest. The fresh graph is what defines the nodes from here on.
        let mut value = vec![0.0; graph.len()];
        let mut active = Vec::with_capacity(self.active.len());
        for &n in &self.active {
            let cell = self.graph.cell[n as usize];
            let (x, y, z) = view.config.coords(cell);
            if let Some(m) = graph.node(i64::from(x), y, z) {
                value[m as usize] = self.value[n as usize];
                active.push(m);
            }
        }
        // The held sources move with their faces the same way (a face that is gone no
        // longer emits; the next scan reads the edited ground).
        let mut held = Vec::with_capacity(self.held.len());
        for &(n, e) in &self.held {
            let (x, y, z) = view.config.coords(self.graph.cell[n as usize]);
            if let Some(m) = graph.node(i64::from(x), y, z) {
                held.push((m, e));
            }
        }
        if let Some(saved) = self.loaded.take() {
            let node_of = |cell: usize| {
                (cell < view.config.cells()).then(|| view.config.coords(cell)).and_then(|(x, y, z)| graph.node(i64::from(x), y, z))
            };
            for (cell, level) in saved.levels {
                if let Some(n) = node_of(cell) {
                    value[n as usize] = level;
                    active.push(n);
                }
            }
            self.held_period = saved.held.as_ref().map(|h| h.period);
            held = saved.held.map_or_else(Vec::new, |h| h.sources.into_iter().filter_map(|(cell, e)| Some((node_of(cell)?, e))).collect());
        }
        self.held = held;
        self.value = value;
        self.active = active;
        self.seen = vec![0; graph.len()];
        self.emit = vec![0.0; graph.len()];
        self.prime = vec![0.0; graph.len()];
        self.emit_dense = false;
        self.site_nodes = Default::default();
        self.epoch = 0;
        self.graph = std::sync::Arc::new(graph);
    }

    /// The value on the node at `cell` (`Config::index` of a support face), zero where
    /// there is none or the cell is not a node.
    #[cfg(test)]
    pub(crate) fn value_at(&self, cell: usize) -> f64 {
        let (w, d) = (self.graph.width as usize, self.graph.depth as usize);
        if w == 0 || d == 0 {
            return 0.0;
        }
        let (x, rest) = (cell % w, cell / w);
        let (z, y) = (rest % d, rest / d);
        self.graph
            .node(x as i64, y as u32, z as u32)
            .map_or(0.0, |n| self.value[n as usize])
    }

    /// The cells holding a value, ascending.
    #[cfg(test)]
    fn active_cells(&self) -> Vec<usize> {
        let mut cells: Vec<usize> = self
            .active
            .iter()
            .map(|&n| self.graph.cell[n as usize])
            .collect();
        cells.sort_unstable();
        cells
    }

    /// The neighbour cells of the node at `cell`, ascending; `None` if it is no node.
    #[cfg(test)]
    fn neighbor_cells(&self, view: &VoxelView<'_>, cell: usize) -> Option<Vec<usize>> {
        let (x, y, z) = view.config.coords(cell);
        let n = self.graph.node(i64::from(x), y, z)?;
        let mut out: Vec<usize> = self.graph.neighbors[n as usize]
            .iter()
            .filter(|&&m| m != NO_NODE)
            .map(|&m| self.graph.cell[m as usize])
            .collect();
        out.sort_unstable();
        out.dedup();
        Some(out)
    }

    /// The cue concentration at the receptor, interpolated among the connected same-layer
    /// nodes of its cell. `None` when the pose is off the strip, unsupported, or no corner
    /// is a node (e.g. standing inside a solid — a wall — which is out of medium).
    pub(crate) fn sample(&self, view: &VoxelView<'_>, pose: &Pose, standing_y: u32) -> Option<f64> {
        let c = view.config;
        let (cx, cz) = pose.column_in(c.voxel_m, c.wrap())?;
        let wx = cx.rem_euclid(i64::from(c.width));
        if !view.is_support(wx, standing_y, cz) {
            return None;
        }
        if !self.graph.current(view) || self.graph.node(wx, standing_y, cz).is_none() {
            return None;
        }
        // A node's value sits at its face centre, so the bilinear stencil is centred on
        // `pose / v - 0.5`: a receptor at a face centre reads that node alone, and one
        // between two centres blends them. Flooring the raw pose put the stencil's corner
        // on the receptor and shifted the whole sampled field half a voxel (P2-T finding).
        let v = c.voxel_m;
        let xf = pose.x / v - 0.5;
        let zf = pose.z / v - 0.5;
        let x0 = xf.floor() as i64;
        let z0 = zf.floor() as i64;
        let (dx, dz) = (xf - x0 as f64, zf - z0 as f64);
        let mut sum = 0.0;
        let mut wsum = 0.0;
        for (odx, odz, w) in [
            (0i64, 0i64, (1.0 - dx) * (1.0 - dz)),
            (1, 0, dx * (1.0 - dz)),
            (0, 1, (1.0 - dx) * dz),
            (1, 1, dx * dz),
        ] {
            let z = z0 + odz;
            let Some(z) = c.wrap().z(z) else { continue };
            let Some(n) = self.graph.node(x0 + odx, standing_y, z as u32) else {
                continue;
            };
            let value = self.value[n as usize];
            if value != 0.0 {
                sum += w * value;
            }
            wsum += w;
        }
        if wsum <= 0.0 { None } else { Some(sum / wsum) }
    }

    /// One field update. Returns the largest per-node absolute change (the settling
    /// criterion).
    /// It reads its sources afresh, as every update did before SIM3X-SMELL.
    pub(crate) fn update(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>) -> f64 {
        self.update_with_threads(view, fv, 1)
    }

    fn update_with_threads(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, threads: usize) -> f64 {
        self.update_in(view, fv, threads, None)
    }

    /// One field update in scan period `period` ([`cubarium_voxel::cadence::period_of`] of
    /// the tick, SIM3X-SMELL): the sources are read from the world when the held ones were
    /// read in another period (or `period` is `None`), and otherwise the held ones emit. The
    /// emission, decay, diffusion and discard are the same either way.
    fn update_in(
        &mut self,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        threads: usize,
        period: Option<u64>,
    ) -> f64 {
        #[cfg(feature = "profile")]
        let mut _seq = cubarium_voxel::profile::spot::seq(self.source.counter("graph"));
        self.ensure_graph(view);
        #[cfg(feature = "profile")]
        _seq.next(self.source.counter("sources"));
        let graph = std::sync::Arc::clone(&self.graph);
        // A fresh epoch marks this update's working set; on wrapping, clear the marks.
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.seen.fill(0);
            self.epoch = 1;
        }
        let epoch = self.epoch;

        // Sources: for the detritus field every site holding detritus — litter or
        // carrion on the ground — that is a node; a fungal cap standing on a face is food
        // and not a source there ([`detritus_of`]). For the fungal field every stocked
        // saprotroph stand's root face. Each is a root, with its emission noted.
        // SIM3X-SMELL: read once a scan period and held; between scans the held sources are
        // the roots, with the emissions the scan noted, in the scan's order.
        self.work.clear();
        let rescan = period.is_none() || self.held_period != period;
        #[cfg(feature = "profile")]
        if rescan {
            let scanned = match self.source {
                CueSource::Detritus | CueSource::Film => fv.ground.len(),
                CueSource::Fungal => fv.stands.len(),
            };
            cubarium_voxel::profile::spot::count(self.source.counter("sources_scanned"), scanned as u64);
        }
        if rescan {
            self.scan_sources(view, fv, &graph, threads, epoch);
            self.held_period = period;
        }
        // The sources it holds (what a save of the field carries for them).
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count(self.source.counter("held"), self.held.len() as u64);

        // DETRITUS-SPIKE: a field whose values and sources cover a good share of the graph
        // (the detritus field on a littered world: 233k sources on 273k nodes) is updated
        // over the whole graph, in node ranges on the pool, with no working-set lists. A node
        // outside the sparse working set holds nothing and emits nothing, so its emission
        // plus decay is zero and it reads as the zero the sparse path gives an unseen
        // neighbour: the values are the sparse path's.
        if self.dense_due(graph.len()) {
            #[cfg(feature = "profile")]
            _seq.next(self.source.counter("diffuse"));
            return self.update_dense(&graph, threads, rescan);
        }
        // The sparse path writes `emit` only on its working set.
        self.emit_dense = false;
        for &(n, e) in &self.held {
            self.emit[n as usize] = e;
            self.seen[n as usize] = epoch;
            self.work.push(n);
        }
        // Working set: active (nodes holding a value) + sources + exactly their
        // immediate same-height neighbours — not transitively. Every node that is not a
        // source emits nothing this update.
        for &n in &self.active {
            if self.seen[n as usize] != epoch {
                self.seen[n as usize] = epoch;
                self.emit[n as usize] = 0.0;
                self.work.push(n);
            }
        }
        let roots = self.work.len();
        for r in 0..roots {
            let n = self.work[r] as usize;
            for &m in &graph.neighbors[n] {
                if m != NO_NODE && self.seen[m as usize] != epoch {
                    self.seen[m as usize] = epoch;
                    self.emit[m as usize] = 0.0;
                    self.work.push(m);
                }
            }
        }

        // Order 1+2: emission then decay.
        #[cfg(feature = "profile")]
        _seq.next(self.source.counter("diffuse"));
        let decay = decay_factor(&self.cue);
        for &n in &self.work {
            let n = n as usize;
            self.prime[n] = (self.value[n] + self.emit[n]) * decay;
        }

        // Diffusion reads frozen prime/seen and writes disjoint node ranges on the
        // existing compute pool. Sparse working sets keep the original work-list sweep;
        // scanning the whole graph for those would cost more than the split saves.
        let mut max_change = 0.0f64;
        self.active.clear();
        let split = cfg!(feature = "parallel")
            && threads > 1
            && self.work.len() >= graph.len() / 4
            && self.work.len() >= 256;
        // The update's own work for the profile: the nodes the diffusion visits (the whole
        // graph on the split path, which walks it).
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count(
            self.source.counter("nodes_visited"),
            if split { graph.len() } else { self.work.len() } as u64,
        );
        if split {
            let prime = &self.prime;
            let seen = &self.seen;
            let cue = self.cue;
            let per = crate::par::ranges(graph.len(), threads, 256)[0]
                .len()
                .max(1);
            // Keep the threshold decision itself: inferring it from the stored value
            // would change behaviour for a zero/negative threshold or a NaN update.
            let mut keep = vec![false; graph.len()];
            let mut jobs: Vec<crate::par::Job<'_, f64>> = Vec::new();
            for (part, (values, flags)) in self
                .value
                .chunks_mut(per)
                .zip(keep.chunks_mut(per))
                .enumerate()
            {
                let graph = &graph;
                jobs.push(Box::new(move || {
                    let mut change = 0.0f64;
                    for (offset, (value, flag)) in values.iter_mut().zip(flags).enumerate() {
                        let n = part * per + offset;
                        if seen[n] != epoch {
                            continue;
                        }
                        let updated =
                            Self::diffused(graph, prime, seen, epoch, cue.diffuse_fraction, n);
                        change = change.max((updated - *value).abs());
                        *flag = updated >= cue.threshold;
                        *value = if *flag { updated } else { 0.0 };
                    }
                    change
                }));
            }
            for change in crate::par::run(threads, jobs) {
                max_change = max_change.max(change);
            }
            // Work order determines the next update's active-list order. Preserve it
            // even though workers visited nodes in dense index order.
            self.active
                .extend(self.work.iter().copied().filter(|&n| keep[n as usize]));
        } else {
            for &n in &self.work {
                let n = n as usize;
                let updated = Self::diffused(
                    &graph,
                    &self.prime,
                    &self.seen,
                    epoch,
                    self.cue.diffuse_fraction,
                    n,
                );
                max_change = max_change.max((updated - self.value[n]).abs());
                if updated >= self.cue.threshold {
                    self.value[n] = updated;
                    self.active.push(n as u32);
                } else {
                    self.value[n] = 0.0;
                }
            }
        }
        max_change
    }

    /// Whether this update takes the dense path ([`DetritusField::update_dense`]): the nodes
    /// holding a value plus the held sources are at least [`DENSE_SHARE`] of the graph (the
    /// sparse working set adds their neighbours, so it is larger still).
    fn dense_due(&self, nodes: usize) -> bool {
        nodes >= DENSE_MIN_NODES && (self.active.len() + self.held.len()) * DENSE_SHARE >= nodes
    }

    /// **Read the sources into `held`** (a scan, SIM3X-SMELL), in the scan's order: the
    /// ground's detritus or film per face, in ground order, read in ground ranges on the pool
    /// and joined in range order (one ground entry per site, so a face is a source once); the
    /// fungal stands likewise, summing in stand order through the `seen`/`emit` scratch of
    /// `epoch` even where two stands on one face fall on opposite sides of a range boundary.
    fn scan_sources(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, graph: &Connectivity, threads: usize, epoch: u32) {
        self.held.clear();
        let emit_reference = self.cue.emit_reference;
        match self.source {
            CueSource::Detritus | CueSource::Film => {
                // A film face emits against the film's own capacity per face, not the
                // detritus reference: glassfilm is far thinner per face than litter, and
                // against `emit_reference` a full film emitted about 0.1 (roster R2b).
                let voxel_m = view.config.voxel_m;
                let capacity = fv.config.film_capacity_per_m2 * voxel_m * voxel_m;
                let source = self.source;
                // The emission per update of one ground entry, `None` where it is no source:
                // detritus by its litter and carrion; film by its edible film (TASTE: above the
                // grazing refuge; a face grazed to the refuge is no source).
                let emission = move |g: &Ground| -> Option<f64> {
                    match source {
                        CueSource::Detritus => (g.litter > 0.0 || g.carrion > 0.0)
                            .then(|| (detritus_of(g) / emit_reference).min(1.0) * UPDATE_S),
                        _ => (g.film > 0.0 && fv.edible_film(g) > 0.0)
                            .then(|| film_strength(fv.edible_film(g), capacity) * UPDATE_S),
                    }
                };
                let read = move |part: &[Ground], notes: &mut [(Site, u32)], out: &mut Vec<(u32, f64)>| {
                    for (g, note) in part.iter().zip(notes) {
                        let Some(e) = emission(g) else { continue };
                        let n = if note.0 == g.site {
                            note.1
                        } else {
                            let n = graph.node(i64::from(g.site.x), g.site.y, g.site.z).unwrap_or(NO_NODE);
                            *note = (g.site, n);
                            n
                        };
                        if n != NO_NODE {
                            out.push((n, e));
                        }
                    }
                };
                // A site no ground entry has: `x` is stored wrapped into the width.
                const UNNOTED: (Site, u32) = (Site { x: u32::MAX, y: u32::MAX, z: u32::MAX }, NO_NODE);
                let notes = std::sync::Arc::make_mut(&mut self.site_nodes);
                notes.resize(fv.ground.len(), UNNOTED);
                let ranges = crate::par::ranges(fv.ground.len(), threads, SCAN_MIN_ENTRIES);
                if ranges.len() <= 1 {
                    read(fv.ground, notes, &mut self.held);
                } else {
                    let per = ranges[0].len().max(1);
                    let jobs: Vec<crate::par::Job<'_, Vec<(u32, f64)>>> = fv
                        .ground
                        .chunks(per)
                        .zip(notes.chunks_mut(per))
                        .map(|(part, notes)| -> crate::par::Job<'_, Vec<(u32, f64)>> {
                            Box::new(move || {
                                let mut out = Vec::with_capacity(part.len());
                                read(part, notes, &mut out);
                                out
                            })
                        })
                        .collect();
                    for part in crate::par::run(threads, jobs) {
                        self.held.extend_from_slice(&part);
                    }
                }
            }
            CueSource::Fungal => {
                // Edible caps emit first; a cropped fungus still advertises exposed
                // mycelium when the species offers it to grazers.
                self.work.clear();
                self.emit_dense = false;
                let read = |st: &cubarium_voxel_flora::Stand| {
                    if fv.config.species(st.species).trophic != cubarium_voxel_flora::Trophic::Saprotroph {
                        return None;
                    }
                    let edible = fv.edible_foliage(st) + fv.edible_mycelium(st);
                    if !(edible > 0.0) {
                        return None;
                    }
                    let n = graph.node(i64::from(st.site.x), st.site.y, st.site.z)?;
                    Some((n, edible / emit_reference * UPDATE_S))
                };
                let mut emit = |(n, add): (u32, f64)| {
                    let n = n as usize;
                    if self.seen[n] == epoch {
                        // Two stands on one face emit as their summed stock would.
                        self.emit[n] = (self.emit[n] + add).min(UPDATE_S);
                    } else {
                        self.emit[n] = add.min(UPDATE_S);
                        self.seen[n] = epoch;
                        self.work.push(n as u32);
                    }
                };
                let ranges = crate::par::ranges(fv.stands.len(), threads, SCAN_MIN_ENTRIES);
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::spot::count("cue.fungal.scan_ranges", ranges.len() as u64);
                if ranges.len() == 1 {
                    fv.stands.iter().filter_map(read).for_each(emit);
                } else {
                    let jobs = ranges.into_iter().map(|r| -> crate::par::Job<'_, Vec<(u32, f64)>> {
                        Box::new(move || fv.stands.range(r).filter_map(read).collect())
                    }).collect();
                    for part in crate::par::run(threads, jobs) {
                        part.into_iter().for_each(&mut emit);
                    }
                }
                self.held.extend(self.work.iter().map(|&n| (n, self.emit[n as usize])));
                self.work.clear();
            }
        }
    }

    /// **The dense update** (DETRITUS-SPIKE): emission, decay, diffusion and discard over
    /// every node of the graph, in node ranges on the pool, with the arithmetic of
    /// [`DetritusField::diffused`] node for node. `emit` holds the held sources' emission per
    /// node and zero elsewhere, rebuilt only when the sources were read again (`rescan`) or a
    /// sparse update used it as scratch. The nodes that keep a value become `active`, in node
    /// order. Returns the largest per-node change.
    fn update_dense(&mut self, graph: &Connectivity, threads: usize, rescan: bool) -> f64 {
        let nodes = graph.len();
        if rescan || !self.emit_dense {
            self.emit.fill(0.0);
            // In held order, so a face listed twice emits its last entry, as on the sparse path.
            for &(n, e) in &self.held {
                self.emit[n as usize] = e;
            }
            self.emit_dense = true;
        }
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count(self.source.counter("nodes_visited"), nodes as u64);
        let ranges = crate::par::ranges(nodes, threads, DENSE_MIN_RANGE);
        let per = ranges[0].len().max(1);
        let cue = self.cue;
        // Order 1+2: emission then decay, every node.
        let decay = decay_factor(&cue);
        {
            let jobs: Vec<crate::par::Job<'_, ()>> = self
                .prime
                .chunks_mut(per)
                .zip(self.value.chunks(per).zip(self.emit.chunks(per)))
                .map(|(prime, (value, emit))| -> crate::par::Job<'_, ()> {
                    Box::new(move || {
                        for ((p, v), e) in prime.iter_mut().zip(value).zip(emit) {
                            *p = (v + e) * decay;
                        }
                    })
                })
                .collect();
            crate::par::run(threads, jobs);
        }
        // Order 3+4: diffusion over `prime` (frozen) and discard, written in place.
        let prime = &self.prime;
        let jobs: Vec<crate::par::Job<'_, (f64, Vec<u32>)>> = self
            .value
            .chunks_mut(per)
            .enumerate()
            .map(|(part, values)| -> crate::par::Job<'_, (f64, Vec<u32>)> {
                Box::new(move || {
                    let mut change = 0.0f64;
                    let mut kept = Vec::with_capacity(values.len());
                    for (offset, value) in values.iter_mut().enumerate() {
                        let n = part * per + offset;
                        let updated = Self::diffused_dense(graph, prime, cue.diffuse_fraction, n);
                        change = change.max((updated - *value).abs());
                        // A node the sparse path would not have visited holds zero here; it
                        // stays out of the active list, which then holds what the sparse
                        // path's does but for zero-valued nodes under a threshold of zero or
                        // below (they emit and read as zero either way).
                        if updated >= cue.threshold && (updated != 0.0 || *value != 0.0) {
                            *value = updated;
                            kept.push(n as u32);
                        } else {
                            *value = 0.0;
                        }
                    }
                    (change, kept)
                })
            })
            .collect();
        let mut max_change = 0.0f64;
        self.active.clear();
        for (change, kept) in crate::par::run(threads, jobs) {
            max_change = max_change.max(change);
            self.active.extend_from_slice(&kept);
        }
        max_change
    }

    /// One node of the dense update: [`DetritusField::diffused`] with every connected
    /// neighbour in the working set (one outside the sparse set has a zero `prime`).
    fn diffused_dense(graph: &Connectivity, prime: &[f64], fraction: f64, n: usize) -> f64 {
        let p = prime[n];
        let z = (graph.cell[n] / graph.width as usize) % graph.depth as usize;
        let mut total = 0.0;
        for (k, (_, dz)) in DIRS.into_iter().enumerate() {
            let nz = z as i64 + dz;
            let wrap = cubarium_voxel::Wrap {
                width: graph.width,
                depth: graph.depth,
                wrap_z: graph.wrap_z,
            };
            let nb_value = if wrap.z(nz).is_none() {
                p // the world's non-wrapping z boundary reflects
            } else {
                match graph.neighbors[n][k] {
                    NO_NODE => p, // blocked/missing support reflects the local value
                    m => prime[m as usize],
                }
            };
            total += nb_value;
        }
        let mean = total / 4.0;
        (1.0 - fraction) * p + fraction * mean
    }

    /// One node, with the serial direction and floating-point operation order.
    fn diffused(
        graph: &Connectivity,
        prime: &[f64],
        seen: &[u32],
        epoch: u32,
        fraction: f64,
        n: usize,
    ) -> f64 {
        let p = prime[n];
        let z = (graph.cell[n] / graph.width as usize) % graph.depth as usize;
        let mut total = 0.0;
        for (k, (_, dz)) in DIRS.into_iter().enumerate() {
            let nz = z as i64 + dz;
            let wrap = cubarium_voxel::Wrap {
                width: graph.width,
                depth: graph.depth,
                wrap_z: graph.wrap_z,
            };
            let nb_value = if wrap.z(nz).is_none() {
                p // the world's non-wrapping z boundary reflects
            } else {
                match graph.neighbors[n][k] {
                    NO_NODE => p, // blocked/missing support reflects the local value
                    m if seen[m as usize] == epoch => prime[m as usize],
                    _ => 0.0,
                }
            };
            total += nb_value;
        }
        let mean = total / 4.0;
        let updated = (1.0 - fraction) * p + fraction * mean;
        updated
    }
}

/// One body's chem trend state: the smoothed encoded response.
#[derive(Clone, Copy, Debug, Default)]
struct ChemTrend {
    smoothed: f64,
}

/// Per-arena sensory state: the settled detritus field plus the per-body trend stores, which
/// are episode-private (a fresh arena starts a fresh `Senses`).
#[derive(Clone, Debug)]
pub struct Senses {
    field: DetritusField,
    /// The fungal field (roster R1), the capgnawer's `Chem(fungal)`: the same transport
    /// as `field`, sourced by saprotroph cap stock. Updated and settled with it.
    fungal: DetritusField,
    /// The film field (roster R2b), the ripple-snail's `Chem(film)`: the same transport,
    /// sourced by the glassfilm stock per site. Updated and settled with the others.
    film: DetritusField,
    chem_trend: FxHashMap<u64, ChemTrend>,
    /// The static episode's held cone occupancy ([`Senses::hold_cone`]); `None` builds
    /// one per controller stage.
    cone: Option<Box<HeldCone>>,
    /// The static episode's light memo ([`Senses::hold_light`]); `None` computes the
    /// sky fan at every observation.
    light: Option<Box<LightMemo>>,
}

impl Default for Senses {
    fn default() -> Senses {
        Senses::with_cue(CueConfig::default())
    }
}

impl Senses {
    /// An empty, unsettled senses handle.
    pub fn new() -> Senses {
        Senses::with_cue(CueConfig::default())
    }

    /// An empty, unsettled senses handle whose field runs on `cue`'s numbers (a world
    /// whose [`crate::FaunaConfig::cue`] is not the default builds its handle here).
    pub fn with_cue(cue: CueConfig) -> Senses {
        let mut senses = Senses {
            field: DetritusField { source: CueSource::Detritus, ..DetritusField::default() },
            fungal: DetritusField { source: CueSource::Fungal, ..DetritusField::default() },
            film: DetritusField { source: CueSource::Film, ..DetritusField::default() },
            chem_trend: FxHashMap::default(),
            cone: None,
            light: None,
        };
        senses.follow_cue(cue);
        senses
    }

    /// **The fields' numbers from `cue`, the animals' layer's [`crate::FaunaConfig::cue`] as
    /// it stands** (SMALLS 2026-12-04): a knob changed while the world runs is the one the next
    /// update runs under, as a world loaded under the new config ([`Senses::restore`]) would.
    /// The levels and held sources stay as they are. The fungal field takes
    /// [`CueConfig::fungal_half_life_s`] as its half-life. The layer's tick calls this before
    /// each field update; nothing moves when `cue` is unchanged.
    pub fn follow_cue(&mut self, cue: CueConfig) {
        self.field.cue = cue;
        self.fungal.cue = CueConfig { half_life_s: cue.fungal_half_life_s, ..cue };
        self.film.cue = cue;
    }

    /// Save just active support cells and each receptor's smoothed last reading.
    pub fn snapshot(&self) -> SavedSenses {
        SavedSenses {
            cue: self.field.cue,
            detritus: self.field.snapshot(),
            fungal: self.fungal.snapshot(),
            film: self.film.snapshot(),
            trends: self.chem_trend.iter().map(|(&id, t)| (id, t.smoothed)).collect(),
        }
    }

    /// Restore each field on its own saved terrain. A stale field samples as
    /// invalid until its phase, when surviving cells carry their old values.
    /// The caller supplies the loaded layer's settings for future field updates.
    pub fn restore(saved: SavedSenses, view: &VoxelView<'_>, cue: CueConfig) -> Self {
        let mut senses = Self::with_cue(cue);
        senses.chem_trend = saved.trends.into_iter().map(|(id, smoothed)| (id, ChemTrend { smoothed })).collect();
        for (f, old) in [(&mut senses.field, saved.detritus), (&mut senses.fungal, saved.fungal), (&mut senses.film, saved.film)] {
            let current = old.terrain == Some(view.terrain_version);
            f.loaded = Some(old);
            if current {
                f.ensure_graph(view);
            }
        }
        senses
    }

    /// Empty the per-body trend stores. They are **episode-private** state (a trend
    /// history is a controller's memory, not the field's), so a driver reusing a settled
    /// field for an unchanged source layout calls this on its `clone()` before the first
    /// observation — otherwise a new episode's animal ids could pick up a dead episode's
    /// trend and read a false gradient.
    pub fn reset_trends(&mut self) {
        self.chem_trend.clear();
    }

    /// Hold the browser cone's occupancy across controller stages instead of building
    /// it per stage: the **static** schedule's choice, where terrain, water and growth are
    /// frozen and only bodies, bites and deaths move ([`HeldCone`]). The held grid always
    /// equals a fresh build, so this changes no reading; it is a cost choice, and the
    /// live world, whose plants grow every tick, does not make it. A clone carries the
    /// grid it holds.
    pub fn hold_cone(&mut self) {
        if self.cone.is_none() {
            self.cone = Some(Box::default());
        }
    }

    /// Memo the `Light` receptor for the episode: the static schedule's choice. The
    /// reading is [`VoxelView::sky_visibility`] of the standing face, which is pure
    /// terrain geometry — no water, no plants, no bodies — so on a frozen world it is a
    /// function of the face alone. The memo keys on the world's `terrain_version` and
    /// shape and recomputes when either moves, so it always returns the direct call's
    /// value, bit for bit.
    pub fn hold_light(&mut self) {
        if self.light.is_none() {
            self.light = Some(Box::default());
        }
    }

    /// Fill the held light memo for every support face of `view`'s terrain now, so every
    /// clone of this handle — each episode of a frozen fixture — starts with the whole
    /// sky read and computes none of it. Nothing without [`Senses::hold_light`]. The
    /// values are the direct call's, as the lazy memo's are.
    pub fn warm_light(&mut self, view: &VoxelView<'_>) {
        if let Some(memo) = self.light.as_deref_mut() {
            memo.warm(view);
        }
    }

    /// Stop holding the cone occupancy: every controller stage builds its own window
    /// again (a schedule whose plants grow).
    pub fn release_cone(&mut self) {
        self.cone = None;
    }

    /// Stop memoing the light receptor.
    pub fn release_light(&mut self) {
        self.light = None;
    }

    /// The standing face's sky visibility through the held memo, or `None` when this
    /// senses handle does not hold one.
    #[cfg(test)]
    pub(crate) fn held_sky(&mut self, view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> Option<f64> {
        self.light.as_deref_mut().map(|m| m.sky(view, x, y, z))
    }

    /// [`Senses::held_sky`] without writing: `None` when no memo is held, `Some(None)`
    /// when the memo has not computed that face yet. The parallel observation stage reads
    /// this and hands a miss back as a [`SenseWrites`] to remember.
    pub(crate) fn peek_sky(&self, view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> Option<Option<f64>> {
        self.light.as_deref().map(|m| m.peek(view, x, y, z))
    }

    /// Make sure the held light memo (if any) is indexed for the current terrain, so a
    /// read-only [`Senses::peek_sky`] can hit it.
    pub(crate) fn index_light(&mut self, view: &VoxelView<'_>) {
        if let Some(m) = self.light.as_deref_mut() {
            m.ensure_index(view);
        }
    }

    /// Lend the held occupancy out for a controller stage (see [`Senses::return_cone`]).
    pub(crate) fn take_cone(&mut self) -> Option<Box<HeldCone>> {
        self.cone.take()
    }

    pub(crate) fn return_cone(&mut self, cone: Option<Box<HeldCone>>) {
        if cone.is_some() {
            self.cone = cone;
        }
    }

    /// One field update (`view` + current flora as read, `dt = UPDATE_S`).
    #[cfg(test)]
    pub(crate) fn update(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>) {
        self.field.update(view, fv);
        self.fungal.update(view, fv);
        self.film.update(view, fv);
    }

    /// [`Senses::update`] as independent jobs, one per field (ECS-S6): the detritus,
    /// fungal and film fields share nothing but what they read (the world and the plants), so
    /// the step runs them side by side ([`crate::par::run`]) and each comes out as its own
    /// serial update would leave it, whatever the thread count. Each large cue sweep
    /// uses disjoint node ranges on that same pool; sparse sweeps stay serial.
    ///
    /// FIELD-PHASES: only the fields `due` names (detritus, fungal, film), each on its own
    /// phase of the update period; for the same reason, which tick a field updates on changes
    /// nothing in the others. SIM3X-SMELL: `scan_periods` are each field's source-scan period
    /// at this tick ([`DetritusField::update_in`]).
    pub(crate) fn update_jobs<'a>(
        &'a mut self,
        view: &'a VoxelView<'a>,
        fv: &'a FloraView<'a>,
        threads: usize,
        due: [bool; 3],
        scan_periods: [u64; 3],
    ) -> Vec<crate::par::Job<'a, ()>> {
        let Senses { field, fungal, film, .. } = self;
        let mut jobs: Vec<crate::par::Job<'a, ()>> = Vec::with_capacity(3);
        for (k, f) in [field, fungal, film].into_iter().enumerate() {
            if due[k] {
                let period = scan_periods[k];
                jobs.push(Box::new(move || {
                    f.update_in(view, fv, threads, Some(period));
                }));
            }
        }
        jobs
    }

    /// The three cue fields' bit-exact text (detritus, fungal, film), for a test that tells
    /// which of them a tick updated. The held sources are left out (SIM3X-SMELL): they are a
    /// cache of the field's inputs, which a field reading its sources at every update
    /// ([`Senses::update`]) holds under no period, and they change only in an update.
    #[cfg(test)]
    pub(crate) fn fields_text(&self) -> [String; 3] {
        let text = |f: &DetritusField| format!("{:?}", DetritusField { held: Vec::new(), held_period: None, ..f.clone() });
        [text(&self.field), text(&self.fungal), text(&self.film)]
    }

    /// Settle the field against a layout: at most [`SETTLE_MAX_UPDATES`] updates, stopping
    /// early once the max per-node change stays below [`SETTLE_EPS`] for
    /// [`SETTLE_STABLE`] consecutive updates. Returns `(updates run, converged)`; the
    /// caller charges the setup to the benchmark and reuses the result only for unchanged
    /// source layouts.
    pub fn settle(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>) -> (usize, bool) {
        let mut stable = 0u32;
        for updates in 1..=SETTLE_MAX_UPDATES {
            let change = self
                .field
                .update(view, fv)
                .max(self.fungal.update(view, fv))
                .max(self.film.update(view, fv));
            if change < SETTLE_EPS {
                stable += 1;
                if stable >= SETTLE_STABLE {
                    return (updates, true);
                }
            } else {
                stable = 0;
            }
        }
        (SETTLE_MAX_UPDATES, false)
    }

    /// The encoded cue concentration at a receptor, or `None` when the receptor is
    /// unsupported or out of the connected medium.
    pub(crate) fn sample_cue(
        &self,
        view: &VoxelView<'_>,
        pose: &Pose,
        standing_y: u32,
    ) -> Option<f64> {
        self.field.sample(view, pose, standing_y)
    }

    /// The film field's concentration at a receptor (`Chem(film)`, roster R2b), or `None`
    /// as [`Senses::sample_cue`].
    pub(crate) fn sample_film(
        &self,
        view: &VoxelView<'_>,
        pose: &Pose,
        standing_y: u32,
    ) -> Option<f64> {
        self.film.sample(view, pose, standing_y)
    }

    /// The fungal field's concentration at a receptor (`Chem(fungal)`), or `None` as
    /// [`Senses::sample_cue`].
    pub(crate) fn sample_fungal(
        &self,
        view: &VoxelView<'_>,
        pose: &Pose,
        standing_y: u32,
    ) -> Option<f64> {
        self.fungal.sample(view, pose, standing_y)
    }

    /// Advance a body's trend state and return the trend channel for this sample. The
    /// first sample of a body (a birth, or the start of a fresh episode) initializes the
    /// history from itself and emits **zero** — no false gradient.
    #[cfg(test)]
    pub(crate) fn advance_chem_trend(
        &mut self,
        id: u64,
        response: f64,
        manifest: &Manifest,
    ) -> f64 {
        let (trend, smoothed) = self.peek_chem_trend(id, response, manifest);
        self.set_chem_trend(id, smoothed);
        trend
    }

    /// [`Senses::advance_chem_trend`] without writing: the trend channel and the smoothed
    /// value the body's store holds afterwards ([`Senses::set_chem_trend`]). A body's store
    /// is its own, so the stores of a stage's bodies can be written back in any order.
    pub(crate) fn peek_chem_trend(&self, id: u64, response: f64, manifest: &Manifest) -> (f64, f64) {
        let dt = manifest.controller_period_s.max(1e-9);
        let tau = manifest.tunings.chem_tau_s.max(1e-9);
        let scale = manifest.tunings.trend_scale_s;
        let prev = self.chem_trend.get(&id).map_or(response, |e| e.smoothed);
        let alpha = 1.0 - (-(dt / tau)).exp();
        let s = prev + alpha * (response - prev);
        if !s.is_finite() {
            return (0.0, prev);
        }
        let rate = (s - prev) / dt;
        ((rate * scale).clamp(-1.0, 1.0), s)
    }

    pub(crate) fn set_chem_trend(&mut self, id: u64, smoothed: f64) {
        self.chem_trend.insert(id, ChemTrend { smoothed });
    }
}

/// What one observation would have written into the [`Senses`] handle, held back so the
/// observation itself only reads (the parallel controller stage): the body's chem-trend
/// store and a light-memo miss. [`SenseWrites::apply`] writes them.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SenseWrites {
    pub chem: Option<(u64, f64)>,
    pub sky: Option<(i64, u32, u32, f64)>,
}

impl SenseWrites {
    pub(crate) fn apply(self, senses: &mut Senses, view: &VoxelView<'_>) {
        if let Some((id, smoothed)) = self.chem {
            senses.set_chem_trend(id, smoothed);
        }
        if let (Some((x, y, z, v)), Some(m)) = (self.sky, senses.light.as_deref_mut()) {
            m.remember(view, x, y, z, v);
        }
    }
}

/// What the cone's first hit is. Terrain and water are read off the world directly;
/// everything else comes from the occupancy map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// A stand's live crown cell — exposed as `foliage`.
    Foliage,
    /// An animal body's occupied cell — exposed as `body`.
    Body,
    /// Wood, litter/carrion/dead-wood pools, terrain, water: they occlude but are not
    /// exposed as a class.
    Occluder,
}

/// What the ray actually struck, before [`Class`] collapses four of these into one
/// `Occluder`. Diagnosis only: the policy never sees a `Fine`, and
/// [`Fine::coarse`] is the single place the two are related, so a cone reading cannot
/// drift from the census that explains it.
///
/// It exists because a blank cone has four unrelated causes — a slope, standing water or
/// a shower film, a crown someone has already stripped, and a ground pool of
/// litter/carrion/dead wood — and `Class::Occluder` cannot tell them apart
/// (`design/handoffs/voxel-cone-autopsy-2026-09-21.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fine {
    /// A solid voxel: terrain, which on a landscape is usually the slope ahead.
    Terrain,
    /// A cell holding free water: the lake, a puddle, or a film left by a shower.
    Water,
    /// A stand's crown cell whose `foliage` is zero — grazed bare, still occluding.
    StrippedCrown,
    /// A stand's **trunk** cell: structure, never food, always an occluder. Its own
    /// name because a blank cone with a stem in it is a different fact from a blank
    /// cone with a stripped crown in it, and since plants have layers a trunk is in
    /// the occupancy map at all.
    Trunk,
    /// A stand's crown cell with foliage standing in it.
    FoliageCrown,
    /// A ground pool of litter, carrion or dead wood, below its physical height.
    GroundPool,
    /// Another animal's body cell.
    Body,
}

impl Fine {
    /// The class the policy's [`SectorReading`] is built from. **The only mapping**:
    /// every coarse reading in the crate comes through here.
    pub(crate) const fn coarse(self) -> Class {
        match self {
            Fine::FoliageCrown => Class::Foliage,
            Fine::Body => Class::Body,
            Fine::Terrain | Fine::Water | Fine::StrippedCrown | Fine::Trunk | Fine::GroundPool => {
                Class::Occluder
            }
        }
    }
}

/// One cone sector's accumulated reading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SectorReading {
    pub clear: f64,
    pub all_proximity: f64,
    pub foliage_fraction: f64,
    pub foliage_proximity: f64,
    pub body_fraction: f64,
    pub body_proximity: f64,
}

impl SectorReading {
    const ZERO: SectorReading = SectorReading {
        clear: 0.0,
        all_proximity: 0.0,
        foliage_fraction: 0.0,
        foliage_proximity: 0.0,
        body_fraction: 0.0,
        body_proximity: 0.0,
    };
}

/// The three-sector cone reading, in manifest order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ConeReading {
    pub valid: bool,
    pub sectors: [SectorReading; 3],
}

#[path = "live_grid.rs"]
mod live_grid;
pub(crate) use live_grid::{Flavour, LiveGrid, LiveView};

/// The occupancy a stage's readers march: an owned grid (a diagnostic, a static
/// episode's held cone, a test) or one flavour of the live stage's held grid.
#[derive(Clone, Copy)]
pub(crate) enum Occ<'a> {
    Grid(&'a ConeOccupancy),
    Live(LiveView<'a>),
}

impl<'a> From<&'a ConeOccupancy> for Occ<'a> {
    fn from(o: &'a ConeOccupancy) -> Self {
        Occ::Grid(o)
    }
}

impl CellOccupancy for Occ<'_> {
    #[inline]
    fn any(&self, cell: usize) -> bool {
        match self {
            Occ::Grid(o) => o.any(cell),
            Occ::Live(o) => o.any(cell),
        }
    }
    #[inline]
    fn other_body(&self, cell: usize, observer_id: u64) -> bool {
        match self {
            Occ::Grid(o) => o.other_body(cell, observer_id),
            Occ::Live(o) => o.other_body(cell, observer_id),
        }
    }
    #[inline]
    fn environment(&self, cell: usize) -> Option<Fine> {
        match self {
            Occ::Grid(o) => o.environment(cell),
            Occ::Live(o) => o.environment(cell),
        }
    }
    #[inline]
    fn pool_top(&self, cell: usize) -> Option<f64> {
        match self {
            Occ::Grid(o) => o.pool_top(cell),
            Occ::Live(o) => o.pool_top(cell),
        }
    }
}

/// What the march asks of an occupancy, one cell at a time: another body than the
/// observer's, a stand's class, a ground pool's top. [`ConeOccupancy`] is the live one;
/// the march is generic so a test can run the very same march against a reference.
pub(crate) trait CellOccupancy {
    /// Whether anything at all may be in `cell` — a cheap pre-check the march may skip
    /// the three queries on. `true` is always a safe answer.
    fn any(&self, _cell: usize) -> bool {
        true
    }
    /// A body other than `observer_id` occupies `cell`.
    fn other_body(&self, cell: usize, observer_id: u64) -> bool;
    /// The stand class claiming `cell`, if any.
    fn environment(&self, cell: usize) -> Option<Fine>;
    /// The top, in metres, of the ground pool reaching into `cell`, if any.
    fn pool_top(&self, cell: usize) -> Option<f64>;
}

/// Observer-specific crown classes over shared geometry. Resolve only crown hits through
/// the plant layer's nearby-stand index, in the same first-claim order as the grid lay.
pub(crate) struct FeedingCone<'a, O> {
    occupancy: &'a O,
    flora: &'a FloraView<'a>,
    wrap: cubarium_voxel::Wrap,
    width: u32,
    depth: u32,
    threshold: f64,
    /// GC-FAUNA: the field cells' showings this cone has read, by site: one observation's
    /// rays strike neighbouring cells, whose neighbourhoods are mostly the same field cells,
    /// and the plant layer does not move while it looks.
    shown: std::cell::RefCell<rustc_hash::FxHashMap<Site, Option<cubarium_voxel_flora::Shown>>>,
}

impl<'a, O: CellOccupancy> FeedingCone<'a, O> {
    pub(crate) fn new(
        view: &VoxelView<'_>,
        flora: &'a FloraView<'a>,
        occupancy: &'a O,
        phys: &crate::FounderPhysiology,
        gate: f64,
        emit_reference: f64,
    ) -> Self {
        let reference = phys.taste_reference_on(emit_reference, view.config.voxel_m, flora.config);
        // E/reference / (E/reference + 1) > gate, solved once for this observer.
        let threshold = if gate >= 1.0 { f64::INFINITY } else { reference * gate / (1.0 - gate) };
        Self {
            occupancy,
            flora,
            wrap: view.config.wrap(),
            width: view.config.width,
            depth: view.config.depth,
            threshold,
            shown: Default::default(),
        }
    }
}

impl<O: CellOccupancy> CellOccupancy for FeedingCone<'_, O> {
    fn any(&self, cell: usize) -> bool {
        self.occupancy.any(cell)
    }

    fn other_body(&self, cell: usize, observer_id: u64) -> bool {
        self.occupancy.other_body(cell, observer_id)
    }

    fn environment(&self, cell: usize) -> Option<Fine> {
        let class = self.occupancy.environment(cell)?;
        if class != Fine::FoliageCrown || self.threshold == 0.0 {
            return Some(class);
        }
        let (w, d) = (self.width as usize, self.depth as usize);
        let (x, rest) = (cell % w, cell / w);
        let (z, y) = ((rest % d) as u32, (rest / d) as i64);
        let at_stand = |stand: &cubarium_voxel_flora::Stand| {
            self.flora.layers(stand).find(|layer| {
                layer.cell == y && crate::body::disc_covers_in(
                    i64::from(stand.site.x), i64::from(stand.site.z), layer.radius_v.ceil() as i64,
                    layer.radius_v * layer.radius_v, self.wrap, x as i64, z,
                )
            }).map(|layer| layer_class(&layer, self.threshold))
        };
        // A ground-cover field cell's rows over its disc (GROUNDCOVER-3; disc
        // GROUNDCOVER-PARITY): its edible stock against the threshold, as a stand's layer is.
        // Stands claim a cell first, as they are laid first; among the field cells, the first
        // in field order whose showing covers the cell, as the lay keeps the first claim.
        let at_field = || {
            // The neighbourhood of one column comes by ascending site: the first cell that
            // covers this one is the one the lay let claim it.
            let mut first: Option<Fine> = None;
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::add_fine(cubarium_voxel::profile::Count::ConeFieldClaims, 1);
            let mut memo = self.shown.borrow_mut();
            crate::body::each_field_cell_near_column_in(self.flora, self.wrap, x as i64, z, |c| {
                let shown = *memo.entry(c.site).or_insert_with(|| {
                    #[cfg(feature = "profile")]
                    cubarium_voxel::profile::add_fine(cubarium_voxel::profile::Count::ConeFieldShown, 1);
                    cubarium_voxel_flora::GroundCover::shown_of(self.flora.config, c)
                });
                let Some(shown) = shown else {
                    return true;
                };
                if !(shown.rows.0 <= y && y <= shown.rows.1) || !field_shows_over_in(self.wrap, &shown, x as i64, z) {
                    return true;
                }
                let edible: f64 = c
                    .stocks
                    .iter()
                    .map(|s| cubarium_voxel_flora::stock_reach(self.flora.config, c.site, c.faces, s, None).0)
                    .sum();
                first = Some(if edible > self.threshold { Fine::FoliageCrown } else { Fine::StrippedCrown });
                false
            });
            first
        };
        // A hand-built flora view may have no index; it uses the identical ordered scan.
        match self.flora.stands_near(x as i64, z, self.width, self.depth) {
            Some(mut near) => near.find_map(|i| at_stand(&self.flora.stands[i as usize])),
            None => self.flora.stands.iter().find_map(at_stand),
        }
        .or_else(at_field)
        .or(Some(class))
    }

    fn pool_top(&self, cell: usize) -> Option<f64> {
        self.occupancy.pool_top(cell)
    }
}

/// The two low bits of a [`ConeOccupancy`] cell: which stand class claims it.
const ENV_MASK: u8 = 0b0011;
const ENV_FOLIAGE: u8 = 1;
const ENV_STRIPPED: u8 = 2;
const ENV_TRUNK: u8 = 3;
/// A ground pool reaches into the cell; its top is in [`ConeOccupancy::pools`].
const POOL_BIT: u8 = 0b0100;
/// At least one body stands in the cell; which ones are in [`ConeOccupancy::bodies`].
const BODY_BIT: u8 = 0b1000;

const fn env_code(fine: Fine) -> u8 {
    match fine {
        Fine::FoliageCrown => ENV_FOLIAGE,
        Fine::StrippedCrown => ENV_STRIPPED,
        _ => ENV_TRUNK,
    }
}

/// Occupancy shared by every cone sampled in one controller stage. Environment geometry
/// and bodies are indexed once; a ray ignores only its observer's id, so another body in
/// the same cell remains visible.
///
/// **Dense**: one byte per world cell ([`cubarium_voxel::Config::index`]) holds the stand
/// class claiming it, whether a ground pool reaches into it, and whether a body stands in
/// it; the pools' tops and the bodies' ids sit in short side lists sorted by cell, read
/// only when the byte says so. A ray step is one byte load (cone-speed item 2; it was
/// three SipHash map lookups).
///
/// A **windowed** build ([`cone_occupancy_window`]) indexes only the columns a set of
/// observers' rays can reach; a ray from one of those observers reads exactly what it
/// would read against the full build, because nothing outside the window is on its path.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ConeOccupancy {
    cells: Vec<u8>,
    /// `(cell, top in metres)` for every cell carrying [`POOL_BIT`], sorted by cell.
    pools: Vec<(u32, f64)>,
    /// `(cell, body id)` for every indexed body, sorted by cell, in animal order within
    /// a cell.
    bodies: Vec<(u32, u64)>,
}

impl CellOccupancy for ConeOccupancy {
    #[inline]
    fn any(&self, cell: usize) -> bool {
        self.byte(cell) != 0
    }

    #[inline]
    fn other_body(&self, cell: usize, observer_id: u64) -> bool {
        if self.byte(cell) & BODY_BIT == 0 {
            return false;
        }
        let cell = cell as u32;
        let from = self.bodies.partition_point(|&(c, _)| c < cell);
        self.bodies[from..]
            .iter()
            .take_while(|&&(c, _)| c == cell)
            .any(|&(_, id)| id != observer_id)
    }

    #[inline]
    fn environment(&self, cell: usize) -> Option<Fine> {
        match self.byte(cell) & ENV_MASK {
            0 => None,
            ENV_FOLIAGE => Some(Fine::FoliageCrown),
            ENV_STRIPPED => Some(Fine::StrippedCrown),
            _ => Some(Fine::Trunk),
        }
    }

    #[inline]
    fn pool_top(&self, cell: usize) -> Option<f64> {
        if self.byte(cell) & POOL_BIT == 0 {
            return None;
        }
        let cell = cell as u32;
        self.pools
            .binary_search_by_key(&cell, |&(c, _)| c)
            .ok()
            .map(|i| self.pools[i].1)
    }
}

impl ConeOccupancy {
    fn empty(cells: usize) -> ConeOccupancy {
        ConeOccupancy {
            cells: vec![0; cells],
            pools: Vec::new(),
            bodies: Vec::new(),
        }
    }

    #[inline]
    fn byte(&self, cell: usize) -> u8 {
        self.cells.get(cell).copied().unwrap_or(0)
    }

    /// Every layer of every profile, not one disc per stand: a foliage-bearing layer
    /// holding stock is foliage to an eye, one holding none is a stripped crown, and a
    /// trunk is structure. **Porosity does not enter here**: it is a light property, and
    /// a porous canopy is still leaves to an eye — a known simplification, recorded in
    /// `design/voxel-encounter-contract-2026-09-21.md` §8.
    ///
    /// Foliage is laid down **before** structure, over both passes, so that where a
    /// rosette wraps its own stem the eye reads the food and not the stick. The first
    /// claim on a cell keeps it, as it always has. `claim` sees every foliage claim as
    /// `(cell, stand index, layer position)` — the held occupancy's record of who owns a
    /// crown cell, which a bite can re-class but never move.
    fn lay_stands(
        &mut self,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        window: Option<&[bool]>,
        claim: impl FnMut(usize, usize, usize),
    ) {
        let discs = StandDiscs::of(fv, view.config.height, 1);
        let mut band = Band::whole(&mut self.cells, view);
        band.lay_stands(view, &discs, window, claim);
        band.lay_field(view, &field_shows(fv), window);
    }

    /// Ground pools occlude the whole voxels their pile fills over the face (D3, SIGHT-PUSH:
    /// [`pool_top_m`]). A stand's claim on a cell comes first, and the first pool (in site
    /// order) to reach a cell keeps it.
    fn lay_pools<'g>(
        &mut self,
        view: &VoxelView<'_>,
        ground: impl IntoIterator<Item = &'g Ground>,
        window: Option<&[bool]>,
        flora: &cubarium_voxel_flora::FloraConfig,
    ) {
        let c = view.config;
        let tops = ground
            .into_iter()
            .filter_map(|g| pool_top_m(g, c.voxel_m, flora).map(|top| (g.site, top)));
        let mut band = Band::whole(&mut self.cells, view);
        band.lay_pools(view, tops, window, &mut self.pools);
    }

    /// Clear every body's bit and forget the list, for a re-index.
    fn clear_bodies(&mut self) {
        for &(cell, _) in &self.bodies {
            self.cells[cell as usize] &= !BODY_BIT;
        }
        self.bodies.clear();
    }

    /// Every body's occupied cell (the layer over its standing face), in animal order:
    /// what the v2 cone reads.
    fn lay_bodies(
        &mut self,
        view: &VoxelView<'_>,
        fauna: &crate::FaunaView<'_>,
        window: Option<&[bool]>,
    ) {
        self.lay_bodies_as(view, fauna, window, false);
    }

    /// [`Band::lay_bodies`] over the whole grid.
    fn lay_bodies_as(
        &mut self,
        view: &VoxelView<'_>,
        fauna: &crate::FaunaView<'_>,
        window: Option<&[bool]>,
        volume: bool,
    ) {
        let mut band = Band::whole(&mut self.cells, view);
        band.lay_bodies(view, fauna, window, volume, &mut self.bodies);
        // Stable: bodies sharing a cell stay in animal order.
        self.bodies.sort_by_key(|&(cell, _)| cell);
    }
}

/// One profile layer's disc as the occupancy lays it, read once from the plant layer: its
/// stand's column, its rows, its radius and the class it shows an eye.
#[derive(Clone, Copy, Debug)]
struct LayerDisc {
    x: i64,
    z: i64,
    rows: (i64, i64),
    span: i64,
    r2: f64,
    code: u8,
    stand: u32,
    layer: u32,
}

impl LayerDisc {
    fn of(site: Site, layer: &StandLayer, si: usize, li: usize) -> LayerDisc {
        LayerDisc {
            x: i64::from(site.x),
            z: i64::from(site.z),
            rows: layer.cells,
            span: layer.radius_v.ceil() as i64,
            r2: layer.radius_v * layer.radius_v,
            code: env_code(layer_class(layer, 0.0)),
            stand: si as u32,
            layer: li as u32,
        }
    }
}

/// The bands among `bands` (band `k` owns layers `y % bands == k`) that own a layer of
/// `from..=to` a lay can touch (`0 < y < height`), in band order.
fn bands_of(from: i64, to: i64, height: u32, bands: usize, mut f: impl FnMut(usize)) {
    let (from, to) = (from.max(1), to.min(i64::from(height) - 1));
    if from > to {
        return;
    }
    if (to - from + 1) as usize >= bands {
        (0..bands).for_each(f);
        return;
    }
    // Fewer consecutive layers than bands: each falls to a different band.
    for y in from..=to {
        f(y as usize % bands);
    }
}

/// **The ground-cover field's cells as an eye sees them** (GROUNDCOVER-3, plan §3.6): every
/// cell's [`cubarium_voxel_flora::Shown`] — the rows over its support its covers' foliage
/// layers fill, foliage while any cover holds stock above its grazing floor, else a stripped
/// crown — in field order. Laid after every stand ([`Band::lay_field`]).
pub(crate) fn field_shows(fv: &FloraView<'_>) -> Vec<cubarium_voxel_flora::Shown> {
    fv.field
        .sorted()
        .filter_map(|c| cubarium_voxel_flora::GroundCover::shown_of(fv.config, c))
        .collect()
}

/// The class code a field cell's showing writes.
pub(crate) fn field_code(shown: &cubarium_voxel_flora::Shown) -> u8 {
    if shown.foliage { ENV_FOLIAGE } else { ENV_STRIPPED }
}

/// **A field cell's showing as the disc it lays** (GROUNDCOVER-PARITY): its rows over the
/// integer disc of its widest layer ([`cubarium_voxel_flora::Shown::reach2`]) around the
/// cell's own column — the cells a stand's layer of that radius on that face claims.
fn field_disc(shown: &cubarium_voxel_flora::Shown) -> LayerDisc {
    LayerDisc {
        x: i64::from(shown.site.x),
        z: i64::from(shown.site.z),
        rows: shown.rows,
        span: shown.span(),
        r2: f64::from(shown.reach2),
        code: field_code(shown),
        stand: u32::MAX,
        layer: u32::MAX,
    }
}

/// Whether a field cell's showing claims the column `(cx, cz)` of a `width × depth` strip: its disc
/// ([`field_disc`]) covers it, the stands' disc rule.


pub(crate) fn field_shows_over_in(wrap: cubarium_voxel::Wrap, shown: &cubarium_voxel_flora::Shown, cx: i64, cz: u32) -> bool {
    crate::body::disc_covers_in(
        i64::from(shown.site.x),
        i64::from(shown.site.z),
        shown.span(),
        f64::from(shown.reach2),
        wrap,
        cx,
        cz,
    )
}

/// Every stand's layer discs in the order [`Band::lay_stands`] lays them — the
/// foliage-bearing layers of every stand (stand order, then layer order), then the
/// trunks likewise — sorted into the bands that own their layers. Read once per stage
/// (it was read once per pass per grid), in stand chunks across the compute pool when
/// `threads` allows; a band reads its own discs chunk by chunk, in the same order.
struct StandDiscs {
    /// `[chunk][band]`: the chunk's foliage discs, and its trunk discs, a band lays.
    parts: Vec<(Vec<Vec<LayerDisc>>, Vec<Vec<LayerDisc>>)>,
}

impl StandDiscs {
    /// Read serially: the one-band whole-grid build's.
    fn of(fv: &FloraView<'_>, height: u32, bands: usize) -> StandDiscs {
        StandDiscs {
            parts: vec![StandDiscs::read(fv, height, bands, 0..fv.stands.len())],
        }
    }

    /// One chunk of stands' discs, by band.
    fn read(fv: &FloraView<'_>, height: u32, bands: usize, stands: std::ops::Range<usize>) -> DiscPart {
        let (mut foliage, mut trunks) = (vec![Vec::new(); bands], vec![Vec::new(); bands]);
        let mut buf = Vec::new();
        for si in stands {
            let stand = &fv.stands[si];
            buf.clear();
            fv.profile_layers_into(stand, &mut buf);
            for (li, layer) in buf.iter().enumerate() {
                let disc = LayerDisc::of(stand.site, layer, si, li);
                let lists = if layer.kind.bears_foliage() { &mut foliage } else { &mut trunks };
                bands_of(disc.rows.0, disc.rows.1, height, bands, |b| lists[b].push(disc));
            }
        }
        (foliage, trunks)
    }
}

type DiscPart = (Vec<Vec<LayerDisc>>, Vec<Vec<LayerDisc>>);
/// Some cell layers of a dense occupancy grid ([`cubarium_voxel::Config::index`] is
/// `y`-major, so one layer is one contiguous run of `plane` cells): `rows[y]` is layer
/// `y`'s cells when this band owns it. Every lay below touches only its own layers' cells,
/// in the whole grid's order, so a band holds exactly what the same layers hold after a
/// whole-grid build: bands can be laid side by side and their side lists joined and
/// sorted by cell. A band owns interleaved layers (`y % bands`), so the ground's few
/// busy layers are shared out.
struct Band<'a> {
    /// Which band of [`Band::interleaved`]'s this is (0 for a whole grid).
    index: usize,
    rows: Vec<Option<&'a mut [u8]>>,
    owns: Vec<bool>,
    plane: usize,
}

impl<'a> Band<'a> {
    fn whole(cells: &'a mut [u8], view: &VoxelView<'_>) -> Band<'a> {
        let plane = view.config.width as usize * view.config.depth as usize;
        let rows: Vec<Option<&mut [u8]>> = cells.chunks_mut(plane).map(Some).collect();
        Band {
            index: 0,
            owns: vec![true; rows.len()],
            rows,
            plane,
        }
    }

    /// Grid `cells` split into `n` bands, band `k` owning the layers `y % n == k`.
    fn interleaved(cells: &'a mut [u8], view: &VoxelView<'_>, n: usize) -> Vec<Band<'a>> {
        let plane = view.config.width as usize * view.config.depth as usize;
        let height = view.config.height as usize;
        let mut bands: Vec<Band<'a>> = (0..n)
            .map(|index| Band {
                index,
                rows: (0..height).map(|_| None).collect(),
                owns: vec![false; height],
                plane,
            })
            .collect();
        for (y, row) in cells.chunks_mut(plane).enumerate() {
            let b = &mut bands[y % n];
            b.rows[y] = Some(row);
            b.owns[y] = true;
        }
        bands
    }

    /// The byte of `cell`, which is in owned layer `y`.
    #[inline]
    fn byte<'r>(rows: &'r mut [Option<&'a mut [u8]>], plane: usize, cell: usize, y: u32) -> &'r mut u8 {
        let row = rows[y as usize].as_deref_mut().expect("a band lays only its own layers");
        &mut row[cell - y as usize * plane]
    }

    fn lay_stands(
        &mut self,
        view: &VoxelView<'_>,
        discs: &StandDiscs,
        window: Option<&[bool]>,
        mut claim: impl FnMut(usize, usize, usize),
    ) {
        let Band { index, rows, owns, plane } = self;
        let (k, plane) = (*index, *plane);
        for foliage_pass in [true, false] {
            let lists = discs.parts.iter().map(|(f, t)| if foliage_pass { &f[k] } else { &t[k] });
            for d in lists.flatten() {
                for_each_disc_cell(view.config, d, window, owns, |cell, y| {
                    let b = Band::byte(rows, plane, cell, y);
                    if *b & ENV_MASK == 0 {
                        *b |= d.code;
                        if foliage_pass {
                            claim(cell, d.stand as usize, d.layer as usize);
                        }
                    }
                });
            }
        }
    }

    /// **The field cells' classes** ([`field_shows`]), after every stand's discs and before
    /// the pools: each cell's rows over its disc ([`field_disc`], GROUNDCOVER-PARITY: the
    /// columns a stand of its cover on its face claims), in field order, wherever nothing
    /// claimed the cell first.
    fn lay_field(&mut self, view: &VoxelView<'_>, shows: &[cubarium_voxel_flora::Shown], window: Option<&[bool]>) {
        let c = view.config;
        let Band { rows, owns, plane, .. } = self;
        for sh in shows {
            if sh.site.z >= c.depth || sh.site.x >= c.width {
                continue;
            }
            let d = field_disc(sh);
            for_each_disc_cell(c, &d, window, owns, |cell, y| {
                let b = Band::byte(rows, *plane, cell, y);
                if *b & ENV_MASK == 0 {
                    *b |= d.code;
                }
            });
        }
    }

    /// See [`ConeOccupancy::lay_pools`]: `tops` is every ground entry holding organic
    /// matter, in ground order, with its pool top ([`pool_top_m`]). The pools reaching this
    /// band's cells are pushed onto `pools` in ground order.
    fn lay_pools(
        &mut self,
        view: &VoxelView<'_>,
        tops: impl IntoIterator<Item = (Site, f64)>,
        window: Option<&[bool]>,
        pools: &mut Vec<(u32, f64)>,
    ) {
        let c = view.config;
        for (site, top) in tops {
            if !column_seen(c, window, i64::from(site.x)) {
                continue;
            }
            let mut y = site.y + 1;
            while y < c.height && f64::from(y) * c.voxel_m < top {
                if self.owns[y as usize] {
                    let cell = c.index(i64::from(site.x), y, site.z);
                    let b = Band::byte(&mut self.rows, self.plane, cell, y);
                    if *b & (ENV_MASK | POOL_BIT) == 0 {
                        *b |= POOL_BIT;
                        pools.push((cell as u32, top));
                    }
                }
                y += 1;
            }
        }
    }

    /// `volume` false is [`ConeOccupancy::lay_bodies`]'s one cell per body. `volume` true
    /// is **bodies with volume** (`design/predation-and-flight-2026-09-28.md` §2.2), the
    /// predation queries' occupancy until contract v3: every body fills its footprint disc
    /// — the columns whose centres lie within its radius, and always its own — times its
    /// current height, from the layer over its standing face up through
    /// `ceil(height / voxel)` layers, in animal order. A 0.45 m lanternjaw is four cells
    /// tall at 0.125 m. Movement still ignores other animals. The slab's cells are pushed
    /// onto `bodies` in animal order, unsorted.
    fn lay_bodies(
        &mut self,
        view: &VoxelView<'_>,
        fauna: &crate::FaunaView<'_>,
        window: Option<&[bool]>,
        volume: bool,
        bodies: &mut Vec<(u32, u64)>,
    ) {
        let c = view.config;
        let v = c.voxel_m;
        for a in fauna.animals {
            let Some((ax, az)) = a.pose.column_in(v, c.wrap()) else {
                continue;
            };
            let first = i64::from(a.sense_layer(v)) + 1;
            let geometry = if volume { crate::body_of(fauna.config, a) } else { None };
            let (radius, tall) = match geometry {
                Some(b) => (
                    b.footprint_radius(),
                    (b.height_m / v).ceil().max(1.0).min(f64::from(c.height)) as i64,
                ),
                None => (0.0, 1),
            };
            let (from, to) = (first, first + tall);
            if !(from..to).any(|y| y > 0 && y < i64::from(c.height) && self.owns[y as usize]) {
                continue;
            }
            let span = (radius / v).ceil() as i64;
            for dz in -span..=span {
                let z = i64::from(az) + dz;
                let Some(wz) = c.wrap().z(z) else { continue };
                for dx in -span..=span {
                    let x = ax + dx;
                    if dx != 0 || dz != 0 {
                        // The column's centre against the body's centre, metres.
                        let cx = (x as f64 + 0.5) * v - a.pose.x;
                        let cz = (z as f64 + 0.5) * v - a.pose.z;
                        if cx * cx + cz * cz > radius * radius {
                            continue;
                        }
                    }
                    let wx = x.rem_euclid(i64::from(c.width));
                    if !column_seen(c, window, wx) {
                        continue;
                    }
                    for layer in from..to {
                        if layer <= 0 || layer >= i64::from(c.height) || !self.owns[layer as usize] {
                            continue;
                        }
                        let cell = c.index(wx, layer as u32, wz);
                        *Band::byte(&mut self.rows, self.plane, cell, layer as u32) |= BODY_BIT;
                        bodies.push((cell as u32, a.id));
                    }
                }
            }
        }
    }
}

/// The stand class a profile layer shows an eye.
fn layer_class(layer: &StandLayer, feeding_threshold: f64) -> Fine {
    if !layer.kind.bears_foliage() {
        Fine::Trunk
    } else if layer.edible() > feeding_threshold {
        Fine::FoliageCrown
    } else {
        Fine::StrippedCrown
    }
}

/// A ground entry's pool top in metres: the top of the whole voxels its pile fills over its
/// face ([`cubarium_voxel_flora::FloraConfig::pile_cells`], SIGHT-PUSH), or `None` when it
/// fills none. Written as the lay's own cell bound (`y · voxel_m`), so a lay walking
/// `y · voxel_m < top` stops exactly there.
pub(crate) fn pool_top_m(g: &Ground, voxel_m: f64, flora: &cubarium_voxel_flora::FloraConfig) -> Option<f64> {
    let cells = flora.pile_cells(g, voxel_m);
    (cells > 0).then(|| f64::from(g.site.y.saturating_add(1).saturating_add(cells)) * voxel_m)
}

fn column_seen(c: &cubarium_voxel::Config, window: Option<&[bool]>, cx: i64) -> bool {
    window.is_none_or(|w| w[cx.rem_euclid(i64::from(c.width)) as usize])
}

/// Every cell a profile layer's disc covers — its rows, the integer disc of its radius
/// around the stand's column, clipped to the strip's `z` range and the window.
fn for_each_disc_cell(
    c: &cubarium_voxel::Config,
    d: &LayerDisc,
    window: Option<&[bool]>,
    owns: &[bool],
    mut f: impl FnMut(usize, u32),
) {
    // Only the layers the band being laid owns.
    let owned = |y: i64| y > 0 && y < i64::from(c.height) && owns[y as usize];
    if !(d.rows.0..=d.rows.1).any(owned) {
        return;
    }
    if window.is_some() && !(d.x - d.span..=d.x + d.span).any(|cx| column_seen(c, window, cx)) {
        return;
    }
    let (width, depth) = (i64::from(c.width), i64::from(c.depth));
    // A disc narrower than the ring wraps at most once either way.
    let wrap = |x: i64| {
        if d.span >= width {
            x.rem_euclid(width)
        } else if x < 0 {
            x + width
        } else if x >= width {
            x - width
        } else {
            x
        }
    };
    for cell_y in d.rows.0..=d.rows.1 {
        if !owned(cell_y) {
            continue;
        }
        for canonical_z in c.wrap().z_span(d.z as u32, d.span as u32).iter() {
            let dz = c.wrap().dz(d.z, i64::from(canonical_z));
            let z = d.z + dz;
            let Some(z) = c.wrap().z(z) else { continue };
            let z = i64::from(z);
            // `Config::index` of `(·, cell_y, z)`.
            let row = (cell_y * depth + z) * width;
            for dx in -d.span..=d.span {
                if (dx * dx + dz * dz) as f64 > d.r2 {
                    continue;
                }
                let cx = wrap(d.x + dx);
                if window.is_some_and(|w| !w[cx as usize]) {
                    continue;
                }
                f((row + cx) as usize, cell_y as u32);
            }
        }
    }
}

pub(crate) fn cone_occupancy(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    fauna: &crate::FaunaView<'_>,
) -> ConeOccupancy {
    cone_occupancy_with(view, fv, fauna, true)
}

/// [`cone_occupancy`] with the ground-pool occluder made optional.
///
/// The live cone always passes `true`: a litter, carrion or dead-wood pool occludes up
/// to its physical height (D3). `false` leaves pools out altogether, for a diagnostic
/// arm that asks what the eye would see with no pools at all.
pub(crate) fn cone_occupancy_with(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    fauna: &crate::FaunaView<'_>,
    pools_occlude: bool,
) -> ConeOccupancy {
    build_occupancy(view, fv, fauna, pools_occlude, None)
}

/// The live occupancy for **one controller stage**: indexed only over the columns the
/// observers at `observer_x_m` can see within `range_m`, plus a column of margin either
/// side. A ray from one of those observers never leaves that window
/// horizontally, so it reads exactly what the full build would give it; the cost is
/// proportional to the observers' share of the ring instead of to the whole world.
pub(crate) fn cone_occupancy_window(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    fauna: &crate::FaunaView<'_>,
    observer_x_m: impl IntoIterator<Item = f64>,
    range_m: f64,
) -> ConeOccupancy {
    let window = window_columns(view, observer_x_m, range_m);
    build_occupancy(view, fv, fauna, true, window.as_deref())
}

/// The columns observers at `observer_x_m` can see within `range_m`, plus a column of
/// margin either side; `None` (the whole ring) when that is every column or nothing sane
/// bounds it.
pub(crate) fn window_columns(
    view: &VoxelView<'_>,
    observer_x_m: impl IntoIterator<Item = f64>,
    range_m: f64,
) -> Option<Vec<bool>> {
    let c = view.config;
    let width = i64::from(c.width);
    let mut window = vec![false; c.width as usize];
    for x in observer_x_m {
        if !x.is_finite() || !range_m.is_finite() {
            // Nothing sane to bound: fall back to the whole ring.
            return None;
        }
        let lo = ((x - range_m) / c.voxel_m).floor() as i64 - 1;
        let hi = ((x + range_m) / c.voxel_m).floor() as i64 + 1;
        if hi - lo + 1 >= width {
            return None;
        }
        for cx in lo..=hi {
            window[cx.rem_euclid(width) as usize] = true;
        }
    }
    Some(window)
}

/// The one occupancy builder: every stand layer, ground pool and body, restricted to the
/// columns `window` marks when there is one.
pub(crate) fn build_occupancy(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    fauna: &crate::FaunaView<'_>,
    pools_occlude: bool,
    window: Option<&[bool]>,
) -> ConeOccupancy {
    build_occupancy_as(view, fv, fauna, pools_occlude, window, false)
}

pub(crate) fn build_occupancy_as(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    fauna: &crate::FaunaView<'_>,
    pools_occlude: bool,
    window: Option<&[bool]>,
    volume: bool,
) -> ConeOccupancy {
    let mut occ = ConeOccupancy::empty(view.config.cells());
    occ.lay_stands(view, fv, window, |_, _, _| {});
    if pools_occlude {
        occ.lay_pools(view, fv.ground.iter(), window, fv.config);
        occ.pools.sort_unstable_by_key(|&(cell, _)| cell);
    }
    occ.lay_bodies_as(view, fauna, window, volume);
    occ
}

/// **The predation occupancy** (predation §2.2): the cone's geometry with **bodies with
/// volume**, over the whole ring. What the predation queries' sight lines read — the
/// lanternjaw's cone, a heuristic prey's look for a threat — until contract v3 makes it
/// the cone's own; the v2 cone keeps [`cone_occupancy`]'s one cell per body.
#[cfg(test)]
pub(crate) fn predation_occupancy(
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    fauna: &crate::FaunaView<'_>,
) -> ConeOccupancy {
    build_occupancy_as(view, fv, fauna, true, None, true)
}

/// The `Light` receptor's memo for a frozen world (cone-speed follow-up): the sky
/// visibility of every support face, computed the first time a body stands on it — or
/// for every face at once when a fixture is warmed ([`Senses::warm_light`]) — and read
/// from then on. Keyed on the terrain version and shape, so it always returns the direct
/// call's value; a ledge and the floor under it are two entries, not one slot they take
/// turns in. Dense, no hashing (hot-path geometry, item 6).
#[derive(Clone, Debug, Default)]
pub(crate) struct LightMemo {
    shape: (u64, u32, u32, u32, bool),
    /// Per column `z * width + x`, its first face in `faces`; `plane + 1` entries, empty
    /// until the index is built for `shape`.
    col_start: Vec<u32>,
    /// `(face y, sky)`, grouped by column and ascending in `y`; `NaN` until computed.
    faces: Vec<(u32, f64)>,
}

impl LightMemo {
    /// Index every support face of the current terrain, none of them computed yet.
    pub(crate) fn ensure_index(&mut self, view: &VoxelView<'_>) {
        let c = view.config;
        let shape = (view.terrain_version, c.width, c.height, c.depth, c.topology.wraps_z());
        let plane = c.width as usize * c.depth as usize;
        if self.shape == shape && self.col_start.len() == plane + 1 {
            return;
        }
        cubarium_voxel::voxel_reader!(LightMemo, whole);
        self.shape = shape;
        self.col_start.clear();
        self.faces.clear();
        self.col_start.reserve(plane + 1);
        for z in 0..c.depth {
            for x in 0..c.width as i64 {
                self.col_start.push(self.faces.len() as u32);
                let mut from = 0;
                while let Some(y) = view.lowest_support_in(x, z, from, c.height) {
                    self.faces.push((y, f64::NAN));
                    from = y + 1;
                }
            }
        }
        self.col_start.push(self.faces.len() as u32);
    }

    #[cfg(test)]
    pub(crate) fn sky(&mut self, view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> f64 {
        let c = view.config;
        if z >= c.depth {
            return view.sky_visibility(x, y, z);
        }
        self.ensure_index(view);
        let col = z as usize * c.width as usize + x.rem_euclid(i64::from(c.width)) as usize;
        let (a, b) = (self.col_start[col] as usize, self.col_start[col + 1] as usize);
        let Some(entry) = self.faces[a..b].iter_mut().find(|f| f.0 == y) else {
            // Not a support face: nothing a body stands on, so nothing to keep.
            return view.sky_visibility(x, y, z);
        };
        if entry.1.is_nan() {
            entry.1 = view.sky_visibility(x, y, z);
        }
        entry.1
    }

    /// The memo's slot for a support face, when the index is current for `view`.
    fn slot(&self, view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> Option<usize> {
        let c = view.config;
        let plane = c.width as usize * c.depth as usize;
        if z >= c.depth
            || self.shape != (view.terrain_version, c.width, c.height, c.depth, c.topology.wraps_z())
            || self.col_start.len() != plane + 1
        {
            return None;
        }
        let col = z as usize * c.width as usize + x.rem_euclid(i64::from(c.width)) as usize;
        let (a, b) = (self.col_start[col] as usize, self.col_start[col + 1] as usize);
        self.faces[a..b].iter().position(|f| f.0 == y).map(|k| a + k)
    }

    /// What [`LightMemo::sky`] would return if it is already known, without computing.
    pub(crate) fn peek(&self, view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> Option<f64> {
        self.slot(view, x, y, z)
            .map(|k| self.faces[k].1)
            .filter(|v| !v.is_nan())
    }

    /// Keep a face's computed value (`view.sky_visibility` there), as [`LightMemo::sky`]
    /// would have on a miss.
    pub(crate) fn remember(&mut self, view: &VoxelView<'_>, x: i64, y: u32, z: u32, v: f64) {
        self.ensure_index(view);
        if let Some(k) = self.slot(view, x, y, z)
            && self.faces[k].1.is_nan()
        {
            self.faces[k].1 = v;
        }
    }

    /// Compute every face not yet computed.
    fn warm(&mut self, view: &VoxelView<'_>) {
        self.ensure_index(view);
        let c = view.config;
        for z in 0..c.depth {
            for x in 0..c.width as usize {
                let col = z as usize * c.width as usize + x;
                let (a, b) = (self.col_start[col] as usize, self.col_start[col + 1] as usize);
                for f in &mut self.faces[a..b] {
                    if f.1.is_nan() {
                        f.1 = view.sky_visibility(x as i64, f.0, z);
                    }
                }
            }
        }
    }
}

/// The cone occupancy **held across controller stages** of a static episode (cone-speed
/// item 4). In a static episode the terrain, the water and the plants' growth are
/// frozen; what changes is bodies (every tick) and what they eat or leave behind (a bite
/// strips a crown or shrinks a pool; a death lays carrion). So the grid is built over
/// the whole world once, and each stage then
///
/// - re-indexes the bodies,
/// - re-classes the crown cells of any stand whose layers' stocked/bare pattern moved —
///   a bite can turn a crown cell bare but never moves it, so the cell's claimant (which
///   stand and layer laid it, recorded at the build) is unchanged, and
/// - re-lays the pool cells of any column whose ground entries changed.
///
/// What changed is found by **comparing** the plant layer with the snapshot the grid was
/// built from — every stand's site, species, wood and stocked-layer mask, every ground
/// entry's organic total — not by trusting the caller to report its bites: a training
/// world holds tens of stands and ground entries, so the comparison is cheap, and any
/// change it cannot patch (a stand added, removed or grown; the terrain or the shape
/// moved) is a full rebuild. A held grid therefore always equals a fresh build; holding
/// it is only a question of cost, which is why the live world (whose plants grow every
/// tick) does not.
#[derive(Clone, Debug, Default)]
pub(crate) struct HeldCone {
    occ: ConeOccupancy,
    built: bool,
    shape: (u64, u32, u32, u32, u64, bool),
    stands: Vec<HeldStand>,
    /// `(site, organic bits)` for every ground entry, in the plant layer's site order.
    ground: Vec<(Site, u64)>,
    /// Per cell: `0`, or `1 + (stand index << 8 | layer position)` of the foliage layer
    /// that claimed it.
    claims: Vec<u32>,
    /// The ground-cover field's change log as of the build: any listed change rebuilds.
    field: cubarium_voxel_flora::FieldCursor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct HeldStand {
    site: Site,
    species: cubarium_voxel_flora::Species,
    wood: u64,
    /// Bit `i`: foliage layer `i` holds edible foliage (above its grazing floor).
    stocked: u8,
}

impl HeldStand {
    fn of(stand: &cubarium_voxel_flora::Stand, fv: &FloraView<'_>) -> HeldStand {
        let mut stocked = 0u8;
        for layer in fv.profile_layers(stand) {
            if let Some(i) = layer.foliage_index {
                if layer.edible() > 0.0 {
                    stocked |= 1 << i;
                }
            }
        }
        HeldStand {
            site: stand.site,
            species: stand.species,
            wood: stand.wood.to_bits(),
            stocked,
        }
    }

    fn same_geometry(&self, other: &HeldStand) -> bool {
        self.site == other.site && self.species == other.species && self.wood == other.wood
    }
}

fn claim_code(stand: usize, layer: usize) -> u32 {
    1 + ((stand as u32) << 8 | layer as u32)
}

impl HeldCone {
    /// Bring the held grid up to date with the world, the plant layer and the bodies as
    /// they stand, and hand it out. Equal to [`cone_occupancy`] on the same state.
    pub(crate) fn refresh(
        &mut self,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        fauna: &crate::FaunaView<'_>,
    ) -> &ConeOccupancy {
        let c = view.config;
        let shape = (
            view.terrain_version,
            c.width,
            c.height,
            c.depth,
            c.voxel_m.to_bits(),
            c.topology.wraps_z(),
        );
        let stands: Vec<HeldStand> = fv.stands.iter().map(|s| HeldStand::of(s, fv)).collect();
        let geometry_held = self.built
            && self.shape == shape
            && fv.field.changes_since(self.field).is_some_and(|d| d.is_empty())
            && self.stands.len() == stands.len()
            && self
                .stands
                .iter()
                .zip(&stands)
                .all(|(a, b)| a.same_geometry(b));
        if !geometry_held {
            #[cfg(feature = "profile")]
            let _reader_timer = (self.built && self.shape.0 != shape.0).then(|| {
                let mut t = cubarium_voxel::profile::reader_timer(cubarium_voxel::profile::Reader::ConeGrid);
                t.whole();
                t
            });
            self.rebuild(view, fv, fauna, shape, stands);
            return &self.occ;
        }
        // Bites: re-class the crown cells of every stand whose stocked mask moved.
        let every_layer = vec![true; view.config.height as usize];
        for (si, (old, new)) in self.stands.iter_mut().zip(&stands).enumerate() {
            if old.stocked == new.stocked {
                continue;
            }
            *old = *new;
            let stand = &fv.stands[si];
            for (li, layer) in fv.profile_layers(stand).iter().enumerate() {
                if !layer.kind.bears_foliage() {
                    continue;
                }
                let (code, claim) = (env_code(layer_class(layer, 0.0)), claim_code(si, li));
                let (cells, claims) = (&mut self.occ.cells, &self.claims);
                let disc = LayerDisc::of(stand.site, layer, si, li);
                for_each_disc_cell(view.config, &disc, None, &every_layer, |cell, _| {
                    if claims[cell] == claim {
                        cells[cell] = (cells[cell] & !ENV_MASK) | code;
                    }
                });
            }
        }
        // Meals and deaths: re-lay the pools of every column whose ground moved.
        let ground: Vec<(Site, u64)> = fv
            .ground
            .iter()
            .map(|g| (g.site, (g.litter + g.carrion + g.dead_wood).to_bits()))
            .collect();
        if ground != self.ground {
            let mut dirty: Vec<(u32, u32)> = Vec::new();
            let (mut i, mut j) = (0, 0);
            while i < self.ground.len() || j < ground.len() {
                let (a, b) = (self.ground.get(i), ground.get(j));
                match (a, b) {
                    (Some(a), Some(b)) if a.0 == b.0 => {
                        if a.1 != b.1 {
                            dirty.push((a.0.x, a.0.z));
                        }
                        i += 1;
                        j += 1;
                    }
                    (Some(a), Some(b)) if a.0 < b.0 => {
                        dirty.push((a.0.x, a.0.z));
                        i += 1;
                    }
                    (Some(_), Some(b)) | (None, Some(b)) => {
                        dirty.push((b.0.x, b.0.z));
                        j += 1;
                    }
                    (Some(a), None) => {
                        dirty.push((a.0.x, a.0.z));
                        i += 1;
                    }
                    (None, None) => unreachable!(),
                }
            }
            dirty.sort_unstable();
            dirty.dedup();
            self.relay_pools(view, fv, &dirty);
            self.ground = ground;
        }
        self.occ.clear_bodies();
        self.occ.lay_bodies(view, fauna, None);
        &self.occ
    }

    fn rebuild(
        &mut self,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        fauna: &crate::FaunaView<'_>,
        shape: (u64, u32, u32, u32, u64, bool),
        stands: Vec<HeldStand>,
    ) {
        let cells = view.config.cells();
        let mut occ = ConeOccupancy::empty(cells);
        let mut claims = std::mem::take(&mut self.claims);
        claims.clear();
        claims.resize(cells, 0);
        occ.lay_stands(view, fv, None, |cell, si, li| {
            claims[cell] = claim_code(si, li);
        });
        occ.lay_pools(view, fv.ground.iter(), None, fv.config);
        occ.pools.sort_unstable_by_key(|&(cell, _)| cell);
        occ.lay_bodies(view, fauna, None);
        *self = HeldCone {
            occ,
            built: true,
            shape,
            stands,
            ground: fv
                .ground
                .iter()
                .map(|g| (g.site, (g.litter + g.carrion + g.dead_wood).to_bits()))
                .collect(),
            claims,
            field: fv.field.cursor(),
        };
    }

    /// Clear and re-lay the pool cells of the `(x, z)` columns in `dirty` (sorted), from
    /// every ground entry in those columns in site order — only an entry in a column can
    /// reach a cell of it, so this is exactly what a fresh build lays there.
    fn relay_pools(
        &mut self,
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        dirty: &[(u32, u32)],
    ) {
        if dirty.is_empty() {
            return;
        }
        let c = view.config;
        for &(x, z) in dirty {
            for y in 0..c.height {
                self.occ.cells[c.index(i64::from(x), y, z)] &= !POOL_BIT;
            }
        }
        self.occ.pools.retain(|&(cell, _)| {
            let (x, _, z) = c.coords(cell as usize);
            dirty.binary_search(&(x, z)).is_err()
        });
        for &(x, z) in dirty {
            let from = fv.ground.partition_point(|g| g.site.x < x);
            let column = fv.ground[from..]
                .iter()
                .take_while(|g| g.site.x == x)
                .filter(|g| g.site.z == z);
            self.occ.lay_pools(view, column, None, fv.config);
        }
        self.occ.pools.sort_unstable_by_key(|&(cell, _)| cell);
    }
}

/// March one ray from `origin` (metres) along unit `dir`, returning the first hit's
/// distance and **fine** class within `range`. The traversal is **cell-exact** ([`Dda`]):
/// every cell the ray passes through is visited once, in order, and a hit's distance is
/// the ray's entry into the struck cell — or, for water and a ground pool, its entry
/// into the part below the surface, solved against the plane. A ray that leaves the top
/// or the bottom of the world is a clear ray, and one that leaves the strip's `z` range
/// **hits the edge** as terrain (D4), at the edge.
///
/// The order of the tests below is the occlusion policy: the world's bounds, terrain,
/// free water below its surface (D3), a body, a stand's cell, then a ground pool below
/// its height (D3). Only the returned class is finer — [`Fine::coarse`] turns it back
/// into what the policy reads.
pub(crate) fn ray_first_hit<O: CellOccupancy>(
    view: &VoxelView<'_>,
    occupancy: &O,
    observer_id: u64,
    origin: (f64, f64, f64),
    dir: (f64, f64, f64),
    range: f64,
) -> Option<(f64, Fine)> {
    ray_first_hit_cell(view, occupancy, observer_id, origin, dir, range)
        .map(|(distance, fine, _)| (distance, fine))
}

/// [`ray_first_hit`] with the **cell index** it struck, so a diagnostic can say which
/// stand's crown a ray found rather than only that it found foliage. The march is the
/// live one; [`ray_first_hit`] is this with the cell dropped.
pub(crate) fn ray_first_hit_cell<O: CellOccupancy>(
    view: &VoxelView<'_>,
    occupancy: &O,
    observer_id: u64,
    origin: (f64, f64, f64),
    dir: (f64, f64, f64),
    range: f64,
) -> Option<(f64, Fine, usize)> {
    ray_first_hit_cell_in(view, occupancy, observer_id, origin, dir, range)
}

/// The march itself, over any [`CellOccupancy`].
pub(crate) fn ray_first_hit_cell_in<O: CellOccupancy>(
    view: &VoxelView<'_>,
    occupancy: &O,
    observer_id: u64,
    origin: (f64, f64, f64),
    dir: (f64, f64, f64),
    range: f64,
) -> Option<(f64, Fine, usize)> {
    march(view, occupancy, observer_id, origin, dir, range, &mut MarchStats::default())
}

/// What a march stepped through, for the tick profile: cells, and of those the empty
/// air (no terrain, no free water, no occupancy).
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct MarchStats {
    pub rays: u64,
    pub cells: u64,
    pub empty: u64,
}

#[inline]
fn march<O: CellOccupancy>(
    view: &VoxelView<'_>,
    occupancy: &O,
    observer_id: u64,
    origin: (f64, f64, f64),
    dir: (f64, f64, f64),
    range: f64,
    stats: &mut MarchStats,
) -> Option<(f64, Fine, usize)> {
    let c = view.config;
    let v = c.voxel_m;
    let (width, height, depth) = (i64::from(c.width), i64::from(c.height), i64::from(c.depth));
    stats.rays += 1;
    for step in Dda::new(v, origin, dir, range) {
        stats.cells += 1;
        let t = step.t_in;
        if step.y < 0 || step.y >= height {
            return None; // escaped upward or below the world: clear
        }
        let (y, wx) = (step.y as u32, step.x.rem_euclid(width));
        let wz = c.wrap().z(step.z);
        if wz.is_none() {
            // The edge of the world is a wall (D4): the cell reported is the last one
            // inside the strip, at the height the ray reached the edge.
            let edge = step.z.clamp(0, depth - 1) as u32;
            return Some((t, Fine::Terrain, c.index(wx, y, edge)));
        }
        let cell = c.index(wx, y, wz.unwrap());
        if view.material[cell].is_solid() {
            return Some((t, Fine::Terrain, cell));
        }
        // Water is a surface, not a cell (D3): a cell holding fill `f` is water from its
        // floor to `f × cell height`, and the ray passes through the air above.
        let fill = view.free[cell];
        if fill > 0.0 {
            let surface = (f64::from(y) + fill.min(1.0)) * v;
            if let Some(te) = entry_below(origin.1, dir.1, &step, surface, range) {
                return Some((te, Fine::Water, cell));
            }
        }
        if !occupancy.any(cell) {
            stats.empty += u64::from(fill <= 0.0);
            continue;
        }
        if occupancy.other_body(cell, observer_id) {
            return Some((t, Fine::Body, cell));
        }
        if let Some(class) = occupancy.environment(cell) {
            return Some((t, class, cell));
        }
        if let Some(top) = occupancy.pool_top(cell) {
            if let Some(te) = entry_below(origin.1, dir.1, &step, top, range) {
                return Some((te, Fine::GroundPool, cell));
            }
        }
    }
    None
}

/// Where the ray's stretch through `step` first lies **below** the horizontal plane
/// `surface` (metres), within `range`: the cell entry if it is already under it, else
/// the plane crossing on the way down, else nowhere.
#[inline]
fn entry_below(oy: f64, dy: f64, step: &DdaCell, surface: f64, range: f64) -> Option<f64> {
    if oy + dy * step.t_in < surface {
        return Some(step.t_in);
    }
    if dy < 0.0 {
        let ts = (surface - oy) / dy;
        if ts < step.t_out && ts <= range {
            return Some(ts.max(step.t_in));
        }
    }
    None
}

/// One cell a ray passes through: its **unwrapped** coordinates (the march wraps `x` and
/// checks the bounds) and the ray parameter, metres, at which it enters and leaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DdaCell {
    pub x: i64,
    pub y: i64,
    pub z: i64,
    pub t_in: f64,
    pub t_out: f64,
}

/// The cell-exact traversal of a ray through the voxel grid (Amanatides–Woo): every
/// cell the ray passes through, once, in order, while its entry is within `range`. The
/// first cell is the one holding the origin, entered at 0 (on a face, the one the ray
/// moves into). Each crossing is solved from the face it crosses, not accumulated, so a
/// distance is the analytic one. A non-finite origin, direction or range yields
/// nothing.
pub(crate) struct Dda {
    cell: [i64; 3],
    step: [i64; 3],
    origin: [f64; 3],
    dir: [f64; 3],
    voxel_m: f64,
    /// The ray parameter at which it crosses the next face on each axis.
    next: [f64; 3],
    /// Entry into the current cell.
    t: f64,
    range: f64,
}

impl Dda {
    pub(crate) fn new(
        voxel_m: f64,
        origin: (f64, f64, f64),
        dir: (f64, f64, f64),
        range: f64,
    ) -> Dda {
        let o = [origin.0, origin.1, origin.2];
        let d = [dir.0, dir.1, dir.2];
        let sane = voxel_m > 0.0
            && voxel_m.is_finite()
            && range.is_finite()
            && o.iter().chain(&d).all(|x| x.is_finite());
        let mut dda = Dda {
            cell: [0; 3],
            step: [0; 3],
            origin: o,
            dir: d,
            voxel_m,
            next: [f64::INFINITY; 3],
            t: if sane { 0.0 } else { f64::INFINITY },
            range: if sane { range } else { f64::NEG_INFINITY },
        };
        if !sane {
            return dda;
        }
        for a in 0..3 {
            let u = o[a] / voxel_m;
            dda.step[a] = if d[a] > 0.0 {
                1
            } else if d[a] < 0.0 {
                -1
            } else {
                0
            };
            // On a face and moving down the axis, the cell is the one below the face.
            dda.cell[a] = if dda.step[a] < 0 {
                u.ceil() as i64 - 1
            } else {
                u.floor() as i64
            };
            dda.next[a] = dda.face(a);
        }
        dda
    }

    /// The ray parameter at the current cell's exit face on axis `a`.
    #[inline]
    fn face(&self, a: usize) -> f64 {
        match self.step[a] {
            0 => f64::INFINITY,
            s => {
                let f = (self.cell[a] + i64::from(s > 0)) as f64 * self.voxel_m;
                (f - self.origin[a]) / self.dir[a]
            }
        }
    }
}

impl Iterator for Dda {
    type Item = DdaCell;

    #[inline]
    fn next(&mut self) -> Option<DdaCell> {
        if !(self.t <= self.range) {
            return None;
        }
        let a = if self.next[0] <= self.next[1] && self.next[0] <= self.next[2] {
            0
        } else if self.next[1] <= self.next[2] {
            1
        } else {
            2
        };
        let out = DdaCell {
            x: self.cell[0],
            y: self.cell[1],
            z: self.cell[2],
            t_in: self.t,
            t_out: self.next[a],
        };
        self.t = self.next[a];
        self.cell[a] += self.step[a];
        self.next[a] = self.face(a);
        Some(out)
    }
}

/// Whether an eye can be sampled from here at all, in [`cone_readings`]' own order:
/// the pose has to be in a column, that column has to be a support face at the standing
/// layer, and the manifest has to declare three sectors. Shared with the diagnostic
/// census so "the cone was invalid" means one thing in this crate.
pub(crate) fn cone_valid(
    view: &VoxelView<'_>,
    pose: &Pose,
    standing_y: u32,
    manifest: &Manifest,
) -> bool {
    let c = view.config;
    let Some((cx, cz)) = pose.column_in(c.voxel_m, c.wrap()) else {
        return false;
    };
    let wx = cx.rem_euclid(i64::from(c.width));
    view.is_support(wx, standing_y, cz) && manifest.sector_centres_deg.len() == 3
}

/// Where the eye is, in metres: the body's own column, and `0.8 × body height` over the
/// **standing surface** `(standing_y + 1) · voxel_m` (decisions §6;
/// `design/handoffs/voxel-body-anchors-2026-09-22.md`).
///
/// It is a length, so the grid does not appear in it at all. Contract v2 writes the eye fraction into the
/// manifest's digest (D1).
pub(crate) fn cone_origin(
    view: &VoxelView<'_>,
    pose: &Pose,
    standing_y: u32,
    body: &crate::Body,
) -> (f64, f64, f64) {
    (
        pose.x,
        crate::surface_m(standing_y, view.config.voxel_m) + body.eye_m,
        pose.z,
    )
}

/// One ray's unit direction from the heading, its sector centre and its two offsets, all
/// in degrees. The single expression both the reading and the census use.
pub(crate) fn ray_direction(
    heading_rad: f64,
    centre_deg: f64,
    yaw_offset_deg: f64,
    pitch_offset_deg: f64,
) -> (f64, f64, f64) {
    let yaw = heading_rad + centre_deg.to_radians() + yaw_offset_deg.to_radians();
    let pitch = pitch_offset_deg.to_radians();
    (
        pitch.cos() * yaw.sin(),
        pitch.sin(),
        pitch.cos() * yaw.cos(),
    )
}

/// The browser's material cone: sectors and their offsets as the manifest declares them,
/// 2 m range at the manifest's fixed encoding reference, five pitches −40..+40 (45 rays;
/// decisions §6). Each sector value is a fraction of the whole fan's ray count. It has
/// no memory, no expansion and no body identity — a fresh reading per observation.
pub(crate) fn cone_readings<O: CellOccupancy>(
    view: &VoxelView<'_>,
    occupancy: &O,
    observer_id: u64,
    pose: &Pose,
    standing_y: u32,
    manifest: &Manifest,
    body: &crate::Body,
) -> ConeReading {
    cone_readings_in(view, None, occupancy, observer_id, pose, standing_y, manifest, body)
}

/// [`cone_readings`], with the plant layer a **fruit cone** reads (F3,
/// [`Manifest::cone_counts_fruit`]): given `fruit`, a ray's first hit fills the class slot
/// only when it is fruit — a crown cell of a stand hanging fruit, or a latticevine face in
/// fruit it entered — and plain foliage is an occluder.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cone_readings_in<O: CellOccupancy>(
    view: &VoxelView<'_>,
    fruit: Option<&cubarium_voxel_flora::FloraView<'_>>,
    occupancy: &O,
    observer_id: u64,
    pose: &Pose,
    standing_y: u32,
    manifest: &Manifest,
    body: &crate::Body,
) -> ConeReading {
    let invalid = ConeReading {
        valid: false,
        sectors: [SectorReading::ZERO; 3],
    };
    if !cone_valid(view, pose, standing_y, manifest) {
        return invalid;
    }
    let range = manifest.cone_range_m;
    let origin = cone_origin(view, pose, standing_y, body);
    let heading = pose.heading_rad;
    let rays = manifest.ray_yaw_offsets_deg.len() * manifest.ray_pitch_offsets_deg.len();
    let ray_count = f64::from(rays as u32);
    let mut sectors = [SectorReading::ZERO; 3];
    // A banded cone (the loftstrider's, roster R1) counts a foliage crown cell only when
    // the mouth band reaches its layer from the standing face; any other crown cell it
    // strikes still stops the ray, as an occluder.
    let band = manifest
        .cone_banded_to_mouth
        .then(|| body.mouth_layers(standing_y, view.config.voxel_m));
    #[cfg(feature = "profile")]
    let _cone = cubarium_voxel::profile::start_fine(cubarium_voxel::profile::Phase::FaunaCone);
    let mut stats = MarchStats::default();
    for (si, &centre_deg) in manifest.sector_centres_deg.iter().enumerate() {
        let (mut clear, mut hit, mut hit_prox) = (0u32, 0u32, 0.0f64);
        let (mut fol, mut fol_prox) = (0u32, 0.0f64);
        let (mut bdy, mut bdy_prox) = (0u32, 0.0f64);
        for &oyaw in manifest.ray_yaw_offsets_deg {
            for &opitch in manifest.ray_pitch_offsets_deg {
                let dir = ray_direction(heading, centre_deg, oyaw, opitch);
                match march(view, occupancy, observer_id, origin, dir, range, &mut stats) {
                    None => clear += 1,
                    Some((dist, fine, cell)) => {
                        let mut class = fine.coarse();
                        if let Some(fv) = fruit {
                            let terrain = fine == Fine::Terrain;
                            if class == Class::Foliage || terrain {
                                #[cfg(feature = "profile")]
                                let _fruit = cubarium_voxel::profile::start_fine(
                                    cubarium_voxel::profile::Phase::FaunaConeFruit,
                                );
                                class = if crate::flight::fruit_at_hit(view, fv, cell, terrain, origin, dir, dist) {
                                    Class::Foliage
                                } else {
                                    Class::Occluder
                                };
                            }
                        }
                        if class == Class::Foliage
                            && let Some(band) = &band
                            && !band.contains(&i64::from(view.config.coords(cell).1))
                        {
                            class = Class::Occluder;
                        }
                        let prox = (1.0 - dist / range).clamp(0.0, 1.0);
                        hit += 1;
                        hit_prox += prox;
                        match class {
                            Class::Foliage => {
                                fol += 1;
                                fol_prox += prox;
                            }
                            Class::Body => {
                                bdy += 1;
                                bdy_prox += prox;
                            }
                            Class::Occluder => {}
                        }
                    }
                }
            }
        }
        sectors[si] = SectorReading {
            clear: f64::from(clear) / ray_count,
            all_proximity: if hit > 0 {
                hit_prox / f64::from(hit)
            } else {
                0.0
            },
            foliage_fraction: f64::from(fol) / ray_count,
            foliage_proximity: if fol > 0 {
                fol_prox / f64::from(fol)
            } else {
                0.0
            },
            body_fraction: f64::from(bdy) / ray_count,
            body_proximity: if bdy > 0 {
                bdy_prox / f64::from(bdy)
            } else {
                0.0
            },
        };
    }
    #[cfg(feature = "profile")]
    {
        use cubarium_voxel::profile::{Count, add};
        add(Count::ConeRays, stats.rays);
        add(Count::ConeCells, stats.cells);
        add(Count::ConeEmptyCells, stats.empty);
    }
    let _ = stats;
    ConeReading {
        valid: true,
        sectors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Founder;
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
    use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig};

    /// A flat world: 8 × 6 × 6 voxels at 0.25 m, soil 1..=2, support at y = 2.
    fn flat_world() -> World {
        let mut world = World::empty(VoxelConfig {
            width: 8,
            height: 6,
            depth: 6,
            voxel_m: 0.25,
            ..VoxelConfig::default()
        });
        for z in 0..6 {
            for x in 0..8 {
                for y in 1..=2 {
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        world
    }

    fn site(x: u32, z: u32) -> Site {
        Site { x, y: 2, z }
    }

    fn litter(flora: &mut Flora, x: u32, z: u32, amount: f64) {
        flush_deposit(flora, site(x, z), amount);
    }

    fn flush_deposit(flora: &mut Flora, site: Site, amount: f64) {
        assert!(
            flora.deposit(
                site,
                Deposit {
                    kind: DepositKind::Litter,
                    organic: amount,
                    mineral: amount * 0.02,
                    energy: amount * 2.0,
                },
            ),
            "a deposit on a support face"
        );
    }

    fn pose_at(x_m: f64, z_m: f64) -> Pose {
        Pose {
            x: x_m,
            z: z_m,
            heading_rad: 0.0,
            y_m: 0.0,
        }
    }

    fn settle_litter() -> (World, Flora, Senses) {
        let world = flat_world();
        let mut flora = Flora::new(FloraConfig::default());
        litter(&mut flora, 2, 2, 0.2);
        let mut senses = Senses::new();
        let (v, fv) = (world.view(), flora.view());
        let (updates, converged) = senses.settle(&v, &fv);
        assert!(converged, "the field converged after {updates} updates");
        (world, flora, senses)
    }

    #[test]
    fn load_equal_cue_fields_keep_values_with_new_config_defaults() {
        use cubarium_voxel::registry::{Range, Registry, Row};
        use cubarium_voxel::statecodec::{decode, encode};

        let world = flat_world();
        let view = world.view();
        let mut config = crate::FaunaConfig::default();
        config.cue.half_life_s = 3.0;
        config.cue.fungal_half_life_s = 7.0;
        let mut defaults = config.clone();
        defaults.cue.half_life_s = 6.0;
        defaults.cue.fungal_half_life_s = 9.0;
        let table = Registry::new("fauna", vec![
            Row::new("fauna.cue.half_life_s", "s", Range::positive(), "").retired(&[3.0]),
            Row::new("fauna.cue.fungal_half_life_s", "s", Range::positive(), "").retired(&[5.0]),
        ], vec![], vec![]);
        let mut fauna = crate::Fauna::new(config.clone());
        let source = |level| SavedCue {
            terrain: Some(view.terrain_version),
            levels: vec![(view.config.index(2, 2, 2), level)],
            held: None,
        };
        let saved = SavedSenses {
            cue: config.cue,
            detritus: source(0.5),
            fungal: source(0.25),
            film: source(0.125),
            trends: [(1, 0.75)].into_iter().collect(),
        };
        fauna.set_pending_exts(vec![("ambient_cues".into(), encode(&saved))]);

        let loaded = crate::snapshot::decode_over(&fauna.save(), &defaults, &table).unwrap();
        let cue = loaded.config().cue;
        assert_eq!(cue.half_life_s, defaults.cue.half_life_s);
        assert_eq!(cue.fungal_half_life_s, config.cue.fungal_half_life_s);
        let extensions = loaded.save_exts();
        let restored = Senses::restore(decode(&extensions[0].1).unwrap(), &view, cue);
        assert_eq!(restored.field.cue, cue);
        assert_eq!(restored.film.cue, cue);
        assert_eq!(restored.fungal.cue.half_life_s, cue.fungal_half_life_s);
        let back = restored.snapshot();
        assert_eq!(encode(&back.detritus), encode(&saved.detritus));
        assert_eq!(encode(&back.fungal), encode(&saved.fungal));
        assert_eq!(encode(&back.film), encode(&saved.film));
        assert_eq!(back.trends, saved.trends);
    }

    #[test]
    fn one_update_visits_only_sources_and_their_immediate_neighbors() {
        let world = flat_world();
        let mut flora = Flora::new(FloraConfig::default());
        litter(&mut flora, 2, 2, 0.2);
        let mut senses = Senses::new();
        senses.update(&world.view(), &flora.view());

        assert_eq!(
            senses.field.active_cells().len(),
            5,
            "one source plus four neighbors"
        );
        for cell in senses.field.active_cells() {
            let (x, y, z) = world.view().config.coords(cell);
            let dx = (i64::from(x) - 2).abs().min((i64::from(x) + 8 - 2).abs());
            let dz = (i64::from(z) - 2).abs();
            assert_eq!(y, 2);
            assert!(dx + dz <= 1, "transitive traversal reached ({x}, {z})");
        }
    }

    #[test]
    fn the_nonwrapping_boundary_reflects_the_local_value() {
        let world = flat_world();
        let mut edge_flora = Flora::new(FloraConfig::default());
        litter(&mut edge_flora, 2, 0, 0.2);
        let mut edge = Senses::new();
        edge.update(&world.view(), &edge_flora.view());
        let edge_cell = world.view().config.index(2, 2, 0);

        let mut middle_flora = Flora::new(FloraConfig::default());
        litter(&mut middle_flora, 2, 2, 0.2);
        let mut middle = Senses::new();
        middle.update(&world.view(), &middle_flora.view());
        let middle_cell = world.view().config.index(2, 2, 2);

        assert!(
            edge.field.value_at(edge_cell) > middle.field.value_at(middle_cell),
            "the missing z neighbor reflects instead of disappearing from the average"
        );
    }

    /// A source creates a local response; removing the litter stops emission and the
    /// residue decays.
    #[test]
    fn a_source_creates_and_its_removal_decays_the_residue() {
        let (world, mut flora, mut senses) = settle_litter();
        let v = world.view();
        // Standing on the source: a strong local cue, ordered by distance as it falls off.
        let at_source = senses.sample_cue(&v, &pose_at(2.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125), 2);
        let two_away = senses.sample_cue(&v, &pose_at(4.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125), 2);
        let (a, b) = (at_source.expect("supported"), two_away.expect("supported"));
        assert!(
            a > 0.0 && b > 0.0 && b < a,
            "a gradient falls off from the source"
        );

        // Consume the whole tile; the next update stops emitting, so the residue falls.
        assert!(flora.take_litter(site(2, 2), 1.0).is_some());
        let fv = flora.view();
        let after = senses
            .sample_cue(&v, &pose_at(2.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125), 2)
            .expect("still a node");
        let mut fallen = after;
        for _ in 0..20 {
            senses.update(&v, &fv);
            fallen = senses
                .sample_cue(&v, &pose_at(2.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125), 2)
                .expect("still a node");
        }
        assert!(
            fallen < after,
            "with no source the residue decays: {fallen} after {after}"
        );
    }

    /// **The cue is detritus** (`design/handoffs/voxel-diets-2026-09-22.md`,
    /// deliverable 1, written before the rule): a carrion pool on a face with no litter
    /// anywhere raises the field over it, because carrion is now one of the shredder's
    /// three foods and the cue is what it steers by.
    #[test]
    fn a_carrion_pool_with_no_litter_raises_the_cue() {
        let world = flat_world();
        let mut flora = Flora::new(FloraConfig::default());
        assert!(flora.deposit(
            site(2, 2),
            Deposit {
                kind: DepositKind::Carrion,
                organic: 0.2,
                mineral: 0.2 * 0.05,
                energy: 0.2 * 2.0,
            },
        ));
        assert_eq!(
            flora.view().ground_at(site(2, 2)).expect("a pool").litter,
            0.0,
            "the fixture holds no litter at all"
        );
        let mut senses = Senses::new();
        let (v, fv) = (world.view(), flora.view());
        let (updates, converged) = senses.settle(&v, &fv);
        assert!(converged, "the field converged after {updates} updates");
        let at_source = senses
            .sample_cue(&v, &pose_at(2.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125), 2)
            .expect("supported");
        assert!(at_source > 0.0, "a corpse emits a cue: {at_source}");
    }

    /// **A litter-only world reads what it always read, and the source set is litter
    /// and carrion.** The source term is the sum of the matter that decays on a face,
    /// so the field is a function of that sum alone: the same stock as litter or as
    /// carrion settles to the same value, and with only litter present the sum *is* the
    /// litter and the field *is* the litter field.
    ///
    /// Two things a shredder can reach raise nothing. **A glowcap cap is food and not a
    /// source** — decisions §3 as amended 2026-09-22: a cap is found at the mouth, not
    /// smelled across a floor, and the arm that made it a source cost `default` its
    /// shredder lineage. Dead wood is not even food. Together they pin the source set
    /// rather than "anything a mouth could reach".
    ///
    /// Written this way deliberately: a pinned numeric cue would be a golden value of
    /// the transport constants, which this package does not touch.
    #[test]
    fn the_cue_sources_are_litter_and_carrion_and_nothing_else() {
        use cubarium_voxel_flora::{Command as FloraCommand, Species as Plant};

        let world = flat_world();
        let probe = pose_at(2.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125);
        let settled = |flora: &Flora| -> f64 {
            let mut senses = Senses::new();
            let (v, fv) = (world.view(), flora.view());
            let (updates, converged) = senses.settle(&v, &fv);
            assert!(converged, "the field converged after {updates} updates");
            senses.sample_cue(&v, &probe, 2).expect("supported")
        };
        let stock = 0.2;
        let deposited = |kind: DepositKind| -> Flora {
            let mut flora = Flora::new(FloraConfig::default());
            assert!(flora.deposit(
                site(2, 2),
                Deposit {
                    kind,
                    organic: stock,
                    mineral: stock * 0.05,
                    energy: stock * 2.0,
                },
            ));
            flora
        };

        let litter_only = settled(&deposited(DepositKind::Litter));
        assert!(litter_only > 0.0, "the litter fixture emits");
        assert_eq!(
            settled(&deposited(DepositKind::Carrion)),
            litter_only,
            "the same stock as carrion is the same source"
        );

        // A glowcap cap standing on the face: the shredder's food, and no cue.
        let mut fungal = Flora::new(FloraConfig::default());
        let wood_max = fungal.config().species(Plant::Glowcap).wood_max;
        assert!(fungal.apply(
            &world,
            FloraCommand::Seed {
                x: 2,
                z: 2,
                species: Plant::Glowcap,
                wood: wood_max,
            },
        ));
        let cap = fungal
            .view()
            .fungus_at(site(2, 2))
            .expect("the seeded glowcap")
            .foliage;
        assert!(cap > 0.0, "the cap holds tissue");
        let quiet = |flora: &Flora, what: &str| {
            let mut senses = Senses::new();
            let (v, fv) = (world.view(), flora.view());
            senses.settle(&v, &fv);
            assert_eq!(
                senses.sample_cue(&v, &probe, 2),
                Some(0.0),
                "{what} is a valid support with no detritus cue on it"
            );
        };
        quiet(&fungal, "a glowcap cap");
        // Dead wood is a glowcap's substrate, not a shredder's food at all.
        quiet(&deposited(DepositKind::DeadWood), "a log");
    }

    /// Roof and floor never share a node: a litter source on a roof does not reach the
    /// floor beneath it, and each layer's adjacency contains only its own height.
    #[test]
    fn a_roof_source_never_reaches_the_floor() {
        let mut world = flat_world();
        // A roofed floor: columns 2..4 carry soil at y = 4..5, so their support faces sit
        // at y = 4 while the ground stays at y = 2, with open air between.
        for z in 1..=3 {
            for x in 2..=4 {
                world.apply(WorldCommand::SetMaterial {
                    x,
                    y: 4,
                    z,
                    material: Material::Soil,
                });
            }
        }
        let v = world.view();
        assert!(v.is_support(3, 4, 2) && v.is_support(3, 2, 2));

        let mut flora = Flora::new(FloraConfig::default());
        // Litter on the **roof** floor, y = 4.
        flush_deposit(&mut flora, Site { x: 3, y: 4, z: 2 }, 0.2);
        let mut senses = Senses::new();
        let (v, fv) = (world.view(), flora.view());
        senses.settle(&v, &fv);

        // The graph never connects the two layers.
        let floor_cell = v.config.index(3, 2, 2);
        assert!(
            senses
                .field
                .neighbor_cells(&v, floor_cell)
                .is_some_and(|nb| nb.iter().all(|&n| {
                    let (_, ny, _) = v.config.coords(n);
                    ny == 2
                })),
            "the floor layer's neighbours are all floor nodes"
        );

        // The floor beneath the roof source reads nothing; the roof itself reads strong.
        let floor_reading =
            senses.sample_cue(&v, &pose_at(3.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125), 2);
        assert_eq!(floor_reading, Some(0.0), "no vertical transport");
        let roof_reading =
            senses.sample_cue(&v, &pose_at(3.0 * 0.25 + 0.125, 2.0 * 0.25 + 0.125), 4);
        assert!(roof_reading.expect("roof node") > 0.0);
    }

    /// Two sub-voxel positions inside one gradient cell differ, and a wall (a column that
    /// is not a node at the standing layer) excludes its far-side value from the
    /// interpolation.
    #[test]
    fn sub_voxel_positions_are_interpolated_and_walls_exclude_far_side() {
        let (world, _flora, senses) = settle_litter();
        let v = world.view();
        let near = senses
            .sample_cue(&v, &pose_at(2.0 * 0.25 + 0.01, 2.0 * 0.25 + 0.5), 2)
            .unwrap();
        let far = senses
            .sample_cue(&v, &pose_at(2.0 * 0.25 + 0.49, 2.0 * 0.25 + 0.5), 2)
            .unwrap();
        assert!(
            (near - far).abs() > 1e-4,
            "bilinear: two positions in one cell read different concentrations"
        );

        // A wall column at (4, z) that reaches the body layer: its support face is at y=3,
        // so it is not a node at the standing layer and must not leak its far side.
        let mut walled = flat_world();
        for z in 2..=4 {
            walled.apply(WorldCommand::SetMaterial {
                x: 4,
                y: 3,
                z,
                material: Material::Soil,
            });
        }
        let mut flora = Flora::new(FloraConfig::default());
        litter(&mut flora, 2, 3, 0.2); // far side (west of the wall)
        let mut senses = Senses::new();
        let (v, fv) = (walled.view(), flora.view());
        senses.settle(&v, &fv);
        // Receptor just east of the wall (column 5), at the wall's near edge: its cell's
        // west corner is the wall column, which is excluded, so it reads its own (bare,
        // zero) side — the far-side litter never enters.
        let reading = senses
            .sample_cue(&v, &pose_at(5.0 * 0.25 + 0.01, 3.0 * 0.25 + 0.5), 2)
            .unwrap();
        assert!(
            reading < 0.01,
            "a reading across the wall kept the far-side value: {reading}"
        );
    }

    /// Birth has no false trend: the first sample initializes history from itself (zero
    /// derivative), a rising field makes it positive.
    #[test]
    fn the_first_sample_has_no_trend_and_a_rise_outputs_positive() {
        let manifest = Founder::Blind.manifest();
        let mut senses = Senses::new();
        assert_eq!(
            senses.advance_chem_trend(7, 0.5, &manifest),
            0.0,
            "first sample"
        );
        let rising = senses.advance_chem_trend(7, 0.9, &manifest);
        assert!(
            rising > 0.0,
            "a rising response gives a positive trend, got {rising}"
        );
        let falling = senses.advance_chem_trend(7, 0.2, &manifest);
        assert!(
            falling < 0.0,
            "a falling response gives a negative trend, got {falling}"
        );
        assert!((-1.0..=1.0).contains(&senses.advance_chem_trend(7, 1.0, &manifest)));
    }

    /// `reset_trends` makes a settled field safe to hand to a fresh episode: the dead
    /// episode's trend history cannot reach the new episode's bodies, whose ids start
    /// over — without it, body 0 of the next episode would read a dead body's history as
    /// a false gradient.
    #[test]
    fn reset_trends_clears_the_episode_private_history() {
        let manifest = Founder::Blind.manifest();
        let mut senses = Senses::new();
        assert_eq!(
            senses.advance_chem_trend(0, 0.5, &manifest),
            0.0,
            "first sample"
        );
        assert_ne!(
            senses.advance_chem_trend(0, 0.9, &manifest),
            0.0,
            "a real trend"
        );
        senses.reset_trends();
        assert_eq!(
            senses.advance_chem_trend(0, 0.9, &manifest),
            0.0,
            "the cleared history re-initializes from the first sample"
        );
    }

    /// Light is uniform sky × terrain exposure: open ground reads 1, a cell under a solid
    /// roof reads 0, and nothing emissive exists to detect.
    #[test]
    fn light_an_open_receptor_differs_from_a_covered_one() {
        let mut world = flat_world();
        // A one-voxel roof over column (2, 2) at the body layer.
        world.apply(WorldCommand::SetMaterial {
            x: 2,
            y: 3,
            z: 2,
            material: Material::Soil,
        });
        let v = world.view();
        let open = v.sky_visibility(5, 2, 2);
        assert!((open - 1.0).abs() < 1e-9, "open sky reads {open}");
        let covered = v.sky_visibility(2, 2, 2);
        assert!(
            covered < 1e-9,
            "a roofed cell reads zero sky, got {covered}"
        );
        // Glowcap emission is not modeled: the light channel is sky visibility alone, so a
        // bright fungal source to the side cannot change a receptor that is underground.
        assert_eq!(covered, 0.0, "no emissive contribution exists to read");
    }

    #[test]
    fn a_crown_is_foliage_only_above_the_observers_feed_gate() {
        let world = flat_world();
        let view = world.view();
        let mut flora = Flora::new(FloraConfig::for_voxel_size(view.config.voxel_m));
        let species = cubarium_voxel_flora::Species::Springturf;
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: 5, z: 2, species, wood }));
        let original = flora.view();
        let mut stands = original.stands.to_vec();
        let layer = original.layers(&stands[0]).next().unwrap();
        let threshold = layer.edible() * 0.25;
        assert!(threshold > 0.0);
        let mut cfg = crate::FaunaConfig::default();
        cfg.teachers.feed_gate = 0.25;
        let reference = threshold * (1.0 - cfg.teachers.feed_gate) / cfg.teachers.feed_gate;
        let phys = &mut cfg.founders[Founder::Browser.index()];
        phys.taste_reference_food = reference * 100.0;
        phys.taste_reference = Some(reference);
        let mut fauna = crate::Fauna::new(cfg);
        assert!(fauna.apply(&world, crate::Command::IntroduceFounder {
            x: 2, z: 2, founder: Founder::Browser, stores: crate::StartingStores::FULL,
            heading_rad: std::f64::consts::FRAC_PI_2,
        }));
        let manifest = fauna.config.manifest(Founder::Browser);
        let cn = manifest.modules.iter().find(|m| m.name == "Cone(3, foliage/body)").unwrap();
        let phys = fauna.config.founder(Founder::Browser);
        let cell = view.config.index(5, layer.cell as u32, 2);
        let mut held = HeldCone::default();
        let mut live = LiveGrid::default();
        for (stock, expected) in [(threshold * 0.5, Fine::StrippedCrown), (threshold * 2.0, Fine::FoliageCrown), (threshold * 0.5, Fine::StrippedCrown)] {
            stands[0].layer_stock[layer.foliage_index.unwrap()] = layer.floor + stock;
            stands[0].foliage = stands[0].layer_stock.iter().sum();
            let fv = FloraView { stands: (&stands).into(), ..flora.view() };
            let resolved = fv.layers(&stands[0]).next().unwrap();
            let cue = resolved.edible() / reference;
            assert_eq!(cue / (cue + 1.0) > fauna.config.teachers.feed_gate, expected == Fine::FoliageCrown);
            assert_eq!(layer_class(&resolved, threshold), expected);
            let av = fauna.view();
            let grid = cone_occupancy(&view, &fv, &av);
            let cone = FeedingCone::new(&view, &fv, &grid, phys, fauna.config.teachers.feed_gate, fauna.config.cue.emit_reference);
            assert_eq!(cone.environment(cell), Some(expected));
            let cached = held.refresh(&view, &fv, &av);
            let cone = FeedingCone::new(&view, &fv, cached, phys, fauna.config.teachers.feed_gate, fauna.config.cue.emit_reference);
            assert_eq!(cone.environment(cell), Some(expected), "held geometry reads the current stock");
            live.refresh(&view, &fv, &av, 1, (true, false));
            let live_view = live.view(&view, Flavour::Flat);
            let cone = FeedingCone::new(&view, &fv, &live_view, phys, fauna.config.teachers.feed_gate, fauna.config.cue.emit_reference);
            assert_eq!(cone.environment(cell), Some(expected), "live geometry reads the current stock");
            let obs = crate::body::observation(&fauna, 0, &view, &fv, &manifest, None, Some(Occ::Live(live_view)));
            assert_eq!(obs[cn.offset + 6 + 2] > 0.0, expected == Fine::FoliageCrown, "brain cone input agrees");
            let mut discerning = *phys;
            discerning.taste_reference = Some(reference * 4.0);
            let cone = FeedingCone::new(&view, &fv, &grid, &discerning, fauna.config.teachers.feed_gate, fauna.config.cue.emit_reference);
            assert_eq!(cone.environment(cell), Some(Fine::StrippedCrown), "another observer has its own reference");
            let gate = fauna.config.teachers.feed_gate;
            let stricter_gate = gate + (1.0 - gate) * 0.5;
            let cone = FeedingCone::new(&view, &fv, &grid, phys, stricter_gate, fauna.config.cue.emit_reference);
            assert_eq!(cone.environment(cell), Some(Fine::StrippedCrown), "the gate also belongs to the observer");
        }
    }

    /// Cone: the centre sector sees a stand dead ahead, a foreground rock occludes the
    /// foliage behind it, and an empty direction reads all-zero class slots with the eye
    /// still valid.
    #[test]
    fn a_foreground_rock_blocks_foliage_and_empty_slots_are_zero() {
        const H: f64 = std::f64::consts::FRAC_PI_2; // heading east (+x)
        let world = flat_world();
        let v = world.view();
        let mut flora = Flora::new(FloraConfig::default());
        let wood = 0.5
            * flora
                .config()
                .species(cubarium_voxel_flora::Species::Springturf)
                .wood_max;
        assert!(flora.apply(
            &world,
            cubarium_voxel_flora::Command::Seed {
                x: 5,
                z: 2,
                species: cubarium_voxel_flora::Species::Springturf,
                wood,
            },
        ));
        let fauna = crate::Fauna::new(crate::FaunaConfig::default());
        let manifest = Founder::Browser.manifest();
        let body = crate::FounderPhysiology::frozen(Founder::Browser).adult_body();
        let fv = flora.view();
        let fv_ = fauna.view();

        // Facing the turf from three columns west along +x: the centre sector reports
        // foliage with a positive fraction and proximity.
        let pose = Pose {
            x: 2.0 * 0.25 + 0.125,
            z: 2.0 * 0.25 + 0.125,
            heading_rad: H,
            y_m: 0.0,
        };
        let occupancy = cone_occupancy(&v, &fv, &fv_);
        let cone = cone_readings(&v, &occupancy, u64::MAX, &pose, 2, &manifest, &body);
        assert!(cone.valid);
        let centre = cone.sectors[1];
        assert!(centre.foliage_fraction > 0.0, "foliage visible ahead");
        assert!(centre.foliage_proximity > 0.0);
        assert!(centre.clear < 1.0);

        // Put a rock wall right in front of the eye: it occludes the foliage behind it.
        let mut walled = flat_world();
        for z in 2..=3u32 {
            walled.apply(WorldCommand::SetMaterial {
                x: 3,
                y: 3,
                z,
                material: Material::Soil,
            });
        }
        let wv = walled.view();
        let mut wflora = Flora::new(FloraConfig::default());
        assert!(wflora.apply(
            &walled,
            cubarium_voxel_flora::Command::Seed {
                x: 5,
                z: 2,
                species: cubarium_voxel_flora::Species::Springturf,
                wood,
            },
        ));
        let occupancy = cone_occupancy(&wv, &wflora.view(), &fv_);
        let cone = cone_readings(&wv, &occupancy, u64::MAX, &pose, 2, &manifest, &body);
        assert_eq!(
            cone.sectors[1].foliage_fraction, 0.0,
            "the wall hides the foliage behind it"
        );
        assert!(
            cone.sectors[1].all_proximity > 0.0,
            "the wall is still an occluding hit"
        );

        // An empty direction (nothing in the world, facing north into open ground): every
        // class slot is zero with the eye valid — a measured miss, never a magic hit.
        let empty = flat_world();
        let ev = empty.view();
        let eflora = Flora::new(FloraConfig::default());
        let pose = Pose {
            x: 0.5,
            z: 0.5,
            heading_rad: 0.0,
            y_m: 0.0,
        };
        let occupancy = cone_occupancy(&ev, &eflora.view(), &fv_);
        let cone = cone_readings(&ev, &occupancy, u64::MAX, &pose, 2, &manifest, &body);
        assert!(cone.valid);
        for sec in cone.sectors {
            assert_eq!((sec.foliage_fraction, sec.body_fraction), (0.0, 0.0));
            assert_eq!((sec.foliage_proximity, sec.body_proximity), (0.0, 0.0));
        }
    }

    #[test]
    fn a_real_observer_does_not_occlude_itself_but_sees_another_body() {
        const H: f64 = std::f64::consts::FRAC_PI_2;
        let world = flat_world();
        let view = world.view();
        let flora = Flora::new(FloraConfig::default());
        let manifest = Founder::Browser.manifest();
        let mut fauna = crate::Fauna::new(crate::FaunaConfig::default());
        assert!(fauna.apply(
            &world,
            crate::Command::IntroduceFounder {
                x: 2,
                z: 2,
                founder: Founder::Browser,
                stores: crate::StartingStores::FULL,
                heading_rad: H,
            },
        ));
        let observer = fauna.view().animals[0];
        let body = fauna
            .config()
            .founder(Founder::Browser)
            .body_at(observer.body);
        let occupancy = cone_occupancy(&view, &flora.view(), &fauna.view());
        let alone = cone_readings(
            &view,
            &occupancy,
            observer.id,
            &observer.pose,
            observer.site.y,
            &manifest,
            &body,
        );
        assert!(
            alone
                .sectors
                .iter()
                .all(|sector| sector.body_fraction == 0.0),
            "the observer's own occupied cell is excluded"
        );

        assert!(fauna.apply(
            &world,
            crate::Command::IntroduceFounder {
                x: 4,
                z: 2,
                founder: Founder::Browser,
                stores: crate::StartingStores::FULL,
                heading_rad: 0.0,
            },
        ));
        let occupancy = cone_occupancy(&view, &flora.view(), &fauna.view());
        let with_other = cone_readings(
            &view,
            &occupancy,
            observer.id,
            &observer.pose,
            observer.site.y,
            &manifest,
            &body,
        );
        assert!(
            with_other.sectors[1].body_fraction > 0.0,
            "the other body ahead remains visible"
        );
    }
}

/// A film face's emission strength, per second of the cue's unit: its film against the
/// film's capacity per face, `min(film / capacity, 1)`, so a full site emits 1 and a
/// half-full one 0.5 (e3d2f559; the taste's rule, roster mechanics item 5).
fn film_strength(film: f64, capacity: f64) -> f64 {
    if capacity > 0.0 { (film / capacity).min(1.0) } else { 0.0 }
}

/// What the film on `site` emits into the `Chem(film)` field, per second before the
/// field's transport ([`film_strength`] on the world's cell area), or `None` when the
/// site holds no film.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn film_emission(view: &VoxelView<'_>, fv: &FloraView<'_>, site: Site) -> Option<f64> {
    let g = fv.ground_at(site).filter(|g| fv.edible_film(g) > 0.0)?;
    let v = view.config.voxel_m;
    Some(film_strength(fv.edible_film(g), fv.config.film_capacity_per_m2 * v * v))
}

#[cfg(test)]
#[path = "senses_record_tests.rs"]
mod record_tests;

crate::memory::owner!(Connectivity { vectors [col_start, cell, y, neighbors] maps [] fields [] });
crate::memory::owner!(DetritusField { vectors [value, active, seen, emit, prime, work] maps [] fields [graph] });
crate::memory::owner!(Senses { vectors [] maps [chem_trend] fields [field, fungal, film, cone, light] });
crate::memory::owner!(LightMemo { vectors [col_start, faces] maps [] fields [] });
crate::memory::owner!(ConeOccupancy { vectors [cells, pools, bodies] maps [] fields [] });
crate::memory::owner!(HeldCone { vectors [stands, ground, claims] maps [] fields [occ] });

#[cfg(test)]
#[path = "field_split_tests.rs"]
mod field_split_tests;
