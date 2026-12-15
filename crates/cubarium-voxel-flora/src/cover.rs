//! **The latticevine face cover** (D15 Revision 2,
//! `design/art-direction/species-dossier-D15-latticevine-2026-09-23.md`; brief
//! `design/handoffs/latticevine-cover-sim-2026-09-23.md`).
//!
//! # The model
//!
//! - A **face** is a solid terrain voxel plus an outward direction: the four horizontal
//!   sides and down (an overhang's underside). Up is the ordinary stand world and is never a
//!   face here. A face is **eligible** when its voxel is solid terrain (any material) and the
//!   voxel beyond it is **inside the world**, **air**, and not flooded — its free water under
//!   the world's [`cubarium_voxel::Config::standing_support_fill`], so a shower's film
//!   running past a wall foot does not strip the root face while a pool rising over it
//!   does ([`face_eligible`]).
//! - A **vine** ([`Vine`]) is rooted on a support face ([`Site`]) and owns **covered faces**
//!   ([`CoveredFace`]). Sisters share a `lineage`; nothing else.
//! - **Cover adjacency** (what "spread onto an adjacent face" and "path distance along
//!   owned cover" walk over), four kinds:
//!   1. *planar*: the same direction on a face-adjacent voxel in the face's own plane (up,
//!      down or sideways along a wall; sideways along an underside);
//!   2. *convex edge*: the same voxel, two perpendicular allowed directions (round a
//!      corner of a pillar, or off a wall's bottom edge onto the underside beneath it);
//!   3. *concave corner*: two faces with perpendicular directions whose **front voxels
//!      coincide** (a wall meeting the underside of the ledge above it, or an inside
//!      corner of two walls);
//!   4. *stair*: two side faces with the same direction, one voxel up and one voxel back,
//!      so the upper one's front voxel sits on the lower one's voxel — a runner crossing a
//!      one-voxel tread up a stepped slope ([`stair_up`]). A deeper tread is not crossed.
//! - **Root relation** (where a founder or a sister may root, and which face it starts on):
//!   a root on support face `s` is next to (a) any face whose front voxel is the voxel
//!   directly above `s` — the **foot** of a wall — and (b) any side face of `s`'s own
//!   voxel — the **lip** of a ledge, from which the vine hangs down.
//!
//! # One tick
//!
//! [`prep`] runs before the drink: faces that stopped being eligible and vines whose root
//! support went are booked out as `removed_*`, each face's light is read (once, through the
//! layer's sky cache, and again only when the terrain version moves), and each vine's leaf
//! and light totals are summed. The drink (`step.rs`) then adds each vine's demand to the
//! same per-voxel split the stands use (with [`VineConfig::seep_drinker`] on, each face's
//! wall cell is a source beside the root box: [`seep_wants`]). [`grow`] runs after the stands grow: dormancy
//! timers, income and upkeep per vine, then one pass over the faces for dieback, leaf fall,
//! regrowth (a face greens only once the face nearer its root was green at the start of the
//! tick, so regreening runs out from the root), the spur cycle and the contest wheel; then
//! the contests, the starving vines' outermost runners, and the spread and sister checks of
//! the vines whose slot on the spread wheel is due.
//!
//! # Mass
//!
//! A vine's organic matter is its reserve plus, per face, `leafiness · leaf_mass`, the
//! runner's `runner_mass`, and any nectar and fruit; its energy is `energy_density` times
//! that, and its mineral is its own store ([`Vine::mineral`], drawn from its root's soluble
//! pool, the minimal gut's repair 3). Income is `fixed_in`, upkeep and construction are
//! `respired_out`, leaf fall, spent fruit, dropped runners and a dead vine's reserve are
//! litter on the ground below, grazing and feeding are `consumed_*_out`, founders and
//! hand-built cover are `seeded_*_in`, and terrain edits are `removed_*_out`. Regrowth,
//! spreading onto a face, nectar and fruit set, and a sister's purse are transfers inside
//! the vines.

use std::sync::{Arc, Weak};

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use cubarium_voxel::{Config as WorldConfig, Material, VoxelView, World};

use cubarium_voxel::organism::{Budget, build_from};

use crate::step::{self, Rng};
use crate::{Flora, FloraConfig, FloraLedger, Ground, Site, Taken};

/// A vine's identity: unique for the life of the layer, never reused.
pub type VineId = u64;

/// Stream key for the spur start jitter (`step.rs` keeps the others).
const DOMAIN_SPUR: u64 = 10;
/// Stream key for a bloom's start (POLLINATION, [`VineConfig::faces_per_bloom`]).
const DOMAIN_BLOOM: u64 = 19;
/// Stream key for the founders' draw.
const DOMAIN_VINE_FOUNDERS: u64 = 11;
/// Slack on timers and spells counted in `DT` steps: twenty additions of 0.05 are not 1.0.
const EPS: f64 = 1e-9;
/// No path from the root: a face cut off from its root by a lost or contested face.
const FAR: u32 = u32::MAX;
/// A flat voxel index not yet resolved.
const UNRESOLVED: u32 = u32::MAX;

/// Which way a covered face looks. Up is not here: the top of a solid is a stand's
/// support face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum FaceDir {
    /// Faces `+x`: the voxel beyond is `x + 1` (wrapped).
    PosX,
    /// Faces `−x`.
    NegX,
    /// Faces `+z`.
    PosZ,
    /// Faces `−z`.
    NegZ,
    /// An underside: the voxel beyond is `y − 1`.
    Down,
}

impl FaceDir {
    pub const ALL: [FaceDir; 5] = [
        FaceDir::PosX,
        FaceDir::NegX,
        FaceDir::PosZ,
        FaceDir::NegZ,
        FaceDir::Down,
    ];
    /// The four sides.
    pub const SIDES: [FaceDir; 4] = [FaceDir::PosX, FaceDir::NegX, FaceDir::PosZ, FaceDir::NegZ];

    /// `(dx, dy, dz)` from the face's voxel to the voxel beyond it.
    pub fn offset(self) -> (i64, i64, i64) {
        match self {
            FaceDir::PosX => (1, 0, 0),
            FaceDir::NegX => (-1, 0, 0),
            FaceDir::PosZ => (0, 0, 1),
            FaceDir::NegZ => (0, 0, -1),
            FaceDir::Down => (0, -1, 0),
        }
    }

    pub fn is_underside(self) -> bool {
        self == FaceDir::Down
    }

    fn index(self) -> u64 {
        match self {
            FaceDir::PosX => 0,
            FaceDir::NegX => 1,
            FaceDir::PosZ => 2,
            FaceDir::NegZ => 3,
            FaceDir::Down => 4,
        }
    }

    /// The allowed directions perpendicular to this one.
    fn perpendicular(self) -> &'static [FaceDir] {
        match self {
            FaceDir::PosX | FaceDir::NegX => &[FaceDir::PosZ, FaceDir::NegZ, FaceDir::Down],
            FaceDir::PosZ | FaceDir::NegZ => &[FaceDir::PosX, FaceDir::NegX, FaceDir::Down],
            FaceDir::Down => &FaceDir::SIDES,
        }
    }

    /// The four voxel steps that stay in this face's plane.
    fn plane_steps(self) -> [(i64, i64, i64); 4] {
        match self {
            FaceDir::PosX | FaceDir::NegX => [(0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)],
            FaceDir::PosZ | FaceDir::NegZ => [(0, 1, 0), (0, -1, 0), (1, 0, 0), (-1, 0, 0)],
            FaceDir::Down => [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)],
        }
    }
}

/// A face address: the solid voxel `(x, y, z)` (x stored wrapped into `0..width`) and the
/// direction it looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Face {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub dir: FaceDir,
}

impl Face {
    pub fn new(x: u32, y: u32, z: u32, dir: FaceDir) -> Face {
        Face { x, y, z, dir }
    }

    /// The voxel in front of the face, `x` wrapped; `None` when it lies outside the world
    /// (`z` outside `0..depth`, `y` below 0).
    pub fn front(&self, view: &VoxelView<'_>) -> Option<(u32, u32, u32)> {
        front_in(view.config, *self)
    }

    fn key(self) -> (u64, u64, u64) {
        (
            u64::from(self.x),
            (u64::from(self.y) << 32) | u64::from(self.z),
            self.dir.index(),
        )
    }

    /// A well-mixed hash of the address: the contest wheel's phase.
    fn hash(self) -> u64 {
        let (a, b, c) = self.key();
        step::mix(step::mix(a ^ 0x5bd1_e995) ^ b ^ (c << 61))
    }
}

/// One voxel step from `(x, y, z)`, `x` wrapped; `None` off the top, bottom or walls.
fn step_voxel(
    c: &WorldConfig,
    x: u32,
    y: u32,
    z: u32,
    d: (i64, i64, i64),
) -> Option<(u32, u32, u32)> {
    let ny = y as i64 + d.1;
    if ny < 0 || ny >= c.height as i64 {
        return None;
    }
    let (nx, nz) = c.wrap().step(x, z, d.0, d.2)?;
    Some((nx, ny as u32, nz))
}

fn front_in(c: &WorldConfig, f: Face) -> Option<(u32, u32, u32)> {
    if f.y >= c.height || f.z >= c.depth {
        return None;
    }
    step_voxel(c, f.x, f.y, f.z, f.dir.offset())
}

/// Whether `face` can carry cover: it is exposed ([`face_exposed`]) and, for a side face, the
/// ground there is too steep for soil to hold ([`soil_cannot_hold`]).
pub fn face_eligible(view: &VoxelView<'_>, face: Face) -> bool {
    face_exposed(view, face) && soil_cannot_hold(view, face)
}

/// **The vine's ground** (VINE-SLOPE, Wrysk 2026-12-14): an underside always; a side face
/// where the ground's real slope is at or above the soil's holding angle
/// ([`cubarium_voxel::VoxelView::soil_holds`], [`cubarium_voxel::Config::soil_hold_deg`]).
/// A gentle slope's one-voxel risers are the soil's ground and the grass's; a wall is the
/// vine's. Any material: rock steps on a gentle slope are not the vine's either.
pub fn soil_cannot_hold(view: &VoxelView<'_>, face: Face) -> bool {
    face.dir.is_underside() || !view.soil_holds(face.x, face.y, face.z, face.dir.offset())
}

/// Whether `face` is **exposed**: its voxel is solid terrain and the voxel in front of it is
/// inside the world, air, and not flooded (free water under the world's
/// [`cubarium_voxel::Config::standing_support_fill`]). Any solid natural material
/// qualifies; a built wall or door never does (colony P1, MAT-BUILT: nothing establishes
/// on a built cell). The cheap half of [`face_eligible`], read first.
pub fn face_exposed(view: &VoxelView<'_>, face: Face) -> bool {
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add_fine(cubarium_voxel::profile::Count::VineEligible, 1);
    let c = view.config;
    if face.x >= c.width || face.y >= c.height || face.z >= c.depth {
        return false;
    }
    let m = view.material_at(face.x as i64, face.y, face.z);
    if !m.is_solid() || m.is_built() {
        return false;
    }
    let Some((fx, fy, fz)) = front_in(c, face) else {
        return false;
    };
    let i = c.index(fx as i64, fy, fz);
    view.material[i] == Material::Air && view.free[i] < c.standing_support_fill
}

/// **The one light rule the step uses** for a face: `sky` — the sky visibility of the air
/// voxel in front of the face — times the orientation factor, 1 for the four sides and
/// [`VineConfig::underside_light`] for [`FaceDir::Down`]. Shading by stand crowns is not in
/// it (v1).
pub fn face_light(config: &VineConfig, dir: FaceDir, sky: f64) -> f64 {
    if dir.is_underside() {
        sky * config.underside_light
    } else {
        sky
    }
}

/// **An open wall's lit area**: the eligible faces joined to `start` in its own plane
/// (the same direction; up, down and sideways along a wall, [`FaceDir::plane_steps`]),
/// and the sum of their [`face_light`], read as the step reads it (the sky of the front
/// voxel's floor, through `sky`, a site-sorted cache). The founders' rank. Light is read
/// on at most 64 faces spread through the wall and scaled up to its size.
pub(crate) fn wall_lit_area(
    view: &VoxelView<'_>,
    vc: &VineConfig,
    start: Face,
    sky: &mut Vec<(Site, f64)>,
) -> (Vec<Face>, f64) {
    let c = view.config;
    let mut faces = vec![start];
    let mut seen: FxHashSet<Face> = FxHashSet::default();
    seen.insert(start);
    let mut i = 0;
    while i < faces.len() {
        let f = faces[i];
        i += 1;
        for s in f.dir.plane_steps() {
            if let Some((x, y, z)) = step_voxel(c, f.x, f.y, f.z, s) {
                let n = Face::new(x, y, z, f.dir);
                if !seen.contains(&n) && face_eligible(view, n) {
                    seen.insert(n);
                    faces.push(n);
                }
            }
        }
    }
    const SAMPLES: usize = 64;
    let stride = faces.len().div_ceil(SAMPLES).max(1);
    let (mut sum, mut n) = (0.0, 0usize);
    for f in faces.iter().step_by(stride) {
        let sv = front_in(c, *f)
            .and_then(|(x, y, z)| (y >= 1).then_some(Site { x, y: y - 1, z }))
            .map_or(0.0, |k| step::sky_at(sky, view, k));
        sum += face_light(vc, f.dir, sv);
        n += 1;
    }
    let area = if n > 0 { sum / n as f64 * faces.len() as f64 } else { 0.0 };
    (faces, area)
}

/// The side face one step up a staircase from `f`, the same direction: the riser whose
/// front voxel sits on top of `f`'s own voxel, across a one-voxel tread. `None` for an
/// underside or off the world. Not screened.
pub(crate) fn stair_up(c: &WorldConfig, f: Face) -> Option<Face> {
    if f.dir.is_underside() {
        return None;
    }
    let o = f.dir.offset();
    step_voxel(c, f.x, f.y, f.z, (-o.0, 1, -o.2)).map(|(x, y, z)| Face::new(x, y, z, f.dir))
}

/// The side face one step down a staircase from `f`: [`stair_up`] the other way.
pub(crate) fn stair_down(c: &WorldConfig, f: Face) -> Option<Face> {
    if f.dir.is_underside() {
        return None;
    }
    let o = f.dir.offset();
    step_voxel(c, f.x, f.y, f.z, (o.0, -1, o.2)).map(|(x, y, z)| Face::new(x, y, z, f.dir))
}

/// Every face cover-adjacent to `f` (planar, convex edge, concave corner, stair), in a
/// fixed order, into `out`. Not screened for eligibility.
pub(crate) fn neighbours(c: &WorldConfig, f: Face, out: &mut Vec<Face>) {
    out.clear();
    for s in f.dir.plane_steps() {
        if let Some((x, y, z)) = step_voxel(c, f.x, f.y, f.z, s) {
            out.push(Face::new(x, y, z, f.dir));
        }
    }
    out.extend(stair_up(c, f));
    out.extend(stair_down(c, f));
    for &d in f.dir.perpendicular() {
        out.push(Face::new(f.x, f.y, f.z, d));
    }
    if let Some((fx, fy, fz)) = front_in(c, f) {
        for &d in f.dir.perpendicular() {
            let o = d.offset();
            if let Some((x, y, z)) = step_voxel(c, fx, fy, fz, (-o.0, -o.1, -o.2)) {
                out.push(Face::new(x, y, z, d));
            }
        }
    }
}

/// Whether a root on `s` is next to `f` (the module doc's root relation).
fn root_adjacent(c: &WorldConfig, s: Site, f: Face) -> bool {
    (f.dir != FaceDir::Down && (f.x, f.y, f.z) == (s.x, s.y, s.z))
        || front_in(c, f) == Some((s.x, s.y + 1, s.z))
}

/// The support faces a root next to `f` could sit on: under its front voxel (a foot), and
/// its own voxel for a side face (a lip). Not screened.
fn root_sites(c: &WorldConfig, f: Face) -> [Option<Site>; 2] {
    let foot = front_in(c, f).and_then(|(x, y, z)| (y >= 1).then_some(Site { x, y: y - 1, z }));
    let lip = (f.dir != FaceDir::Down).then_some(Site {
        x: f.x,
        y: f.y,
        z: f.z,
    });
    [foot, lip]
}

/// A spur's place in its cycle: bare → bud → flower → fruit → spent → bare.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SpurPhase {
    #[default]
    Bare,
    Bud,
    /// Holds [`CoveredFace::nectar`].
    Flower,
    /// Holds [`CoveredFace::fruit`], the bead mass.
    Fruit,
    Spent,
}

/// One latticevine plant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vine {
    pub id: VineId,
    /// Shared by a founder and every sister rooted from it, transitively.
    pub lineage: u64,
    /// The support face the root drinks under, like a stand's site.
    pub root: Site,
    /// The face next to the root that carries the root arch; path distances along the
    /// cover are measured from it.
    pub root_face: Face,
    /// The root box's mean available water last tick (the available-water scale: 0 at the wilting
    /// point, 1 at field capacity): what income's moisture ramp and the dormancy spells
    /// read.
    pub water: f64,
    /// Pore water the root actually got last tick, cubic metres: its share of the drink
    /// path's split. For inspection and tests, like [`crate::Stand::water_m3`].
    pub drank_m3: f64,
    /// Reserve, organic material units: pays upkeep, regrowth, spread, sisters and spurs.
    pub reserve: f64,
    /// Leafless and holding: spurs stop, upkeep is woody only.
    pub dormant: bool,
    /// Seconds the root's moisture has stayed below [`VineConfig::dry_water`].
    pub dry_s: f64,
    /// Seconds the root's moisture has stayed above [`VineConfig::wet_water`].
    pub wet_s: f64,
    /// Flora tick at which it rooted.
    pub born_tick: u64,
    /// End of the last visit to this root, initially its birth tick.
    pub last_step_tick: u64,
    /// **Mineral in the vine's tissue** (the minimal gut's repair 3 item 2): drawn from
    /// the soluble pool of its root's site up to [`VineConfig::mineral_fraction`] of its
    /// tissue, and carried out pro rata by its leaf, nectar and fruit when they are eaten.
    /// A founder arrives with none.
    #[serde(default)]
    pub mineral: f64,
}

/// One covered rock face.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoveredFace {
    pub face: Face,
    pub owner: VineId,
    /// `0..=1`. The face holds `leafiness · VineConfig::leaf_mass` of leaf; at 0 it is a bare
    /// runner, still owned.
    pub leafiness: f64,
    /// Whether the owner's root arch is on this face (the face next to its root).
    pub rooted: bool,
    pub spur: SpurPhase,
    /// Seconds left in the current spur phase, or, bare, of its random rest before the next
    /// start (at most 0 until one is drawn: below 0, the spent phase's overshoot, which
    /// the rest drawn next is shortened by).
    pub spur_timer_s: f64,
    /// Organic matter in the flower. Positive only in [`SpurPhase::Flower`].
    pub nectar: f64,
    /// Organic matter in the bead bunch. Positive only in [`SpurPhase::Fruit`].
    pub fruit: f64,
    /// Pollinator visits to this face's flower (FLOWER-FRUIT, [`Flora::visit_face`]),
    /// counted while it is in flower and cleared when the next bud opens.
    #[serde(default)]
    pub visits: u16,
}

impl CoveredFace {
    /// In flower holding nectar: a flower of [`Cover::flowers`].
    pub fn in_flower(&self) -> bool {
        self.spur == SpurPhase::Flower && self.nectar > 0.0
    }

    fn organic(&self, vc: &VineConfig) -> f64 {
        self.leafiness * vc.leaf_mass + vc.runner_mass + self.nectar + self.fruit
    }
}

/// What the presenter draws a covered face from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceDraw {
    pub face: Face,
    pub owner: VineId,
    pub leafiness: f64,
    pub rooted: bool,
    /// The owner's dormancy.
    pub dormant: bool,
    pub spur: SpurPhase,
}

/// A founder: where it roots, the face it starts on, its reserve, and optionally the
/// lineage it joins (a test or a seeder building sisters by hand; `None` is a new lineage).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VineSeed {
    pub root: Site,
    pub first: Face,
    pub reserve: f64,
    pub lineage: Option<u64>,
}

/// Per-face working state, derived from the saved records and rebuilt when missing.
#[derive(Clone, Copy, Debug)]
struct FaceExtra {
    /// Path distance from the owner's root face along its cover; [`FAR`] when cut off.
    dist: u32,
    /// The owned face one step nearer the root.
    parent: Option<Face>,
    /// [`face_light`] of the face; NaN until read, and again after a terrain change.
    light: f64,
    /// Where this face's litter lands; `None` until resolved.
    litter: Option<Site>,
    /// Leafy at the start of this tick: the regreening gate.
    green0: bool,
    /// Flat indices of the face's voxel and its front voxel ([`UNRESOLVED`] until read).
    voxel: u32,
    front: u32,
    /// VINE-SLOPE: whether the ground at the face is too steep for soil
    /// ([`soil_cannot_hold`]): [`STEEP_UNREAD`] until read, and again after a solidity
    /// change near it ([`Cover::refresh_slopes`]).
    steep: u8,
    /// BFS visit stamp.
    seen: u32,
    /// PLANT-SPREAD F: on a spread step, the slice the owner's root steps with and this
    /// slot's place in that slice's list ([`Slicing`]); [`NO_SLICE`] when not filed.
    slice: u16,
    pos: u32,
}

impl FaceExtra {
    fn new(dist: u32, parent: Option<Face>) -> FaceExtra {
        FaceExtra {
            dist,
            parent,
            light: f64::NAN,
            litter: None,
            green0: false,
            voxel: UNRESOLVED,
            front: UNRESOLVED,
            steep: STEEP_UNREAD,
            seen: 0,
            slice: NO_SLICE,
            pos: 0,
        }
    }
}

/// A slot filed in no slice's list.
const NO_SLICE: u16 = u16::MAX;

/// [`FaceExtra::steep`]: not read since the terrain last moved near the face.
const STEEP_UNREAD: u8 = 0;
/// [`FaceExtra::steep`]: soil holds there (not the vine's ground).
const STEEP_NO: u8 = 1;
/// [`FaceExtra::steep`]: too steep for soil (the vine's ground).
const STEEP_YES: u8 = 2;

/// The most cells changing solidity in one terrain move that [`Cover::refresh_slopes`]
/// patches around (each clears the verdicts of the faces within the slope's reach, 7³
/// voxels by 4 directions); a larger move drops every verdict. A cache size.
const SLOPE_PATCH_MAX: usize = 512;

/// A face's slope verdict as [`FaceExtra::steep`] stores it.
fn steep_code(steep: bool) -> u8 {
    if steep { STEEP_YES } else { STEEP_NO }
}

/// PLANT-THREADS: the fewest vines, and the fewest faces, a worker is handed (a vine's root
/// box read costs a few microseconds, a face's wall read or step a tenth of one).
const VINE_CHUNK: usize = 64;
const FACE_CHUNK: usize = 512;
/// The fewest due vines whose spread checks make a task (a walk is a few microseconds).
const SPREAD_CHUNK: usize = 8;

/// **The faces by the slice that steps them** (PLANT-SPREAD F, vines by root): a vine and
/// every face it owns step with the slice its root's column falls in
/// ([`crate::spread::SliceMap::slice_of`]). Per slice, the slots its vines own, in no fixed
/// order; kept up to date as faces are covered, cleared and change owner, and laid afresh
/// when the map changes. Never saved.
#[derive(Clone, Debug)]
struct Slicing {
    map: crate::spread::SliceMap,
    faces: Vec<Vec<u32>>,
}

/// Per-vine working state, aligned with `Cover::vines`.
#[derive(Clone, Copy, Debug, Default)]
struct VineAux {
    /// This root's elapsed ticks, shared by its face and spread passes.
    span: u64,
    /// Bloom start probability over this root's elapsed time.
    start_p: f64,
    /// Covered faces owned.
    faces: u32,
    /// Σ leafiness and Σ light · leafiness at the start of the tick.
    leaf: f64,
    light_leaf: f64,
    /// The drink's read: root box mean available water, the moisture ramp, the demand
    /// asked and what the split gave.
    mu: f64,
    demand: f64,
    drank: f64,
    /// Dieback this tick: the fraction of every face's leaf that survives.
    leaf_scale: f64,
    /// Upkeep unpaid even by the leaves: the outermost runner goes.
    starving: bool,
}

/// The rebuilt-on-demand indexes (never saved).
#[derive(Clone, Debug, Default)]
struct Runtime {
    built: bool,
    /// Wall-face slots in `Cover::faces` by x column, shared by immutable queries. Stepping
    /// whole, invalidated whenever a face is added or removed (the only moves of a slot); on
    /// a spread step (PLANT-SPREAD F: faces move every tick) patched on insertion and slot
    /// swaps instead, its lists then in no fixed order. Ownership and stocks change neither
    /// geometry nor slots.
    wall_columns: std::sync::OnceLock<FxHashMap<u32, Vec<u32>>>,
    /// FAUNA-GROW: the same wall-face slots by cell of [`WALL_CELL`] × [`WALL_CELL`] columns
    /// (`(x / WALL_CELL, z / WALL_CELL)`), patched on face insertion and slot swaps so
    /// growth does not make the next local query rebuild all faces.
    wall_cells: std::sync::OnceLock<FxHashMap<(u32, u32), Vec<u32>>>,
    /// Live flowers in storage order; patched with spur changes and slot swaps.
    flower_slots: std::sync::OnceLock<std::collections::BTreeSet<u32>>,
    /// All faces in the flower phase, including drained members of a bloom.
    /// Beacon geometry reads those too; nectar withdrawals do not move them.
    flower_phase_slots: std::sync::OnceLock<std::collections::BTreeSet<u32>>,
    /// Face → slot in `Cover::faces`.
    index: FxHashMap<Face, u32>,
    /// FIRST-TICK: face → slot for the reads of a layer not yet indexed (after a load, until
    /// the plants' first step builds `index`): built on the first such read, so that a face
    /// lookup is not a scan of every face (the animals' first tick after a load reads tens of
    /// thousands of faces before the plants step). It answers what the scan answered (a face
    /// is in one slot); dropped when `index` is built. Read only while `built` is false.
    lookup: std::sync::OnceLock<FxHashMap<Face, u32>>,
    /// POLLINATION-2: the blooms, slot for slot ([`Cover::bloom_of`]).
    blooms: crate::bloom::BloomTree,
    extra: Vec<FaceExtra>,
    /// Read-only render publication. Parent storage slot (u32::MAX for none) and path length.
    render_paths: Vec<[u32; 2]>,
    /// PACK-MARKS, a render picture only: each slot's path as the live layer held it (parent
    /// face, path length), which the next picture patched from this one compares against.
    render_raw: Vec<(Option<Face>, u32)>,
    /// PACK-MARKS, a render picture only: the steps from the pictures before it, newest
    /// first ([`Cover::drawn_since`]).
    drawn: Vec<DrawStep>,
    aux: Vec<VineAux>,
    /// Root site → the vine rooted there.
    roots: FxHashMap<Site, VineId>,
    /// The terrain version the lights and litter sites were read against.
    light_version: Option<u64>,
    /// VINE-SLOPE: the slope verdicts ([`soil_cannot_hold`]) of side faces not covered that
    /// a spread check read, kept until the terrain moves near them ([`Cover::refresh_slopes`]);
    /// a covered face keeps its own in [`FaceExtra::steep`].
    steep: FxHashMap<Face, bool>,
    /// The terrain version, world identity and soil holding angle the slope verdicts were
    /// read against.
    slope_version: Option<u64>,
    slope_world: Option<u64>,
    slope_hold: Option<u64>,
    /// Vines whose path distances need a fresh walk.
    dirty: Vec<VineId>,
    stamp: u32,
    /// Scratch.
    nbuf: Vec<Face>,
    /// Water the vines drew this session (since the layer was built or loaded; never
    /// saved), cubic metres: through their root boxes, and through their faces' wall cells
    /// ([`VineConfig::seep_drinker`]). Diagnostics; the ledger's `transpired_m3` holds both.
    session_root_m3: f64,
    session_seep_m3: f64,
    /// PLANT-SPREAD F: the faces by slice, on a spread step ([`Slicing`]); `None` stepping whole.
    slicing: Option<Slicing>,
    /// The slice stepping now and its vines (indices into `Cover::vines`, ascending), from
    /// [`prep_slice`] to the end of [`grow`]; `None` when every vine steps.
    stepping: Option<(u32, Vec<u32>)>,
    /// The slots whose record a spread step moved (a stock a reader reads, or the face held
    /// there), for the change list ([`Cover::take_listed`]). Only on a spread step.
    listed: Vec<u32>,
    /// Faces covered and cleared since the layer was built ([`Cover::reshapes`]).
    reshapes: u64,
    /// Last reshape for which the spread face list cannot describe the changes.
    unlisted_reshape: u64,
}

/// The vines and their covered faces: dense records with an FxHash index keyed by face,
/// the working indexes rebuilt from the records after a load.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Cover {
    /// Sorted by id.
    vines: Vec<Vine>,
    /// Slot order (a removal swaps the last record in).
    faces: Vec<CoveredFace>,
    next_vine: VineId,
    next_lineage: u64,
    /// Faces to contest at the next step: crossed below the threshold between ticks.
    contest_queue: Vec<Face>,
    #[serde(skip)]
    rt: Runtime,
}

/// PACK-MARKS: one step between two render pictures: the earlier picture (by identity) and
/// every slot whose draw input ([`Cover::runner_draws_in`]: the record's drawn fields, its
/// owner's dormancy and root, its path) may differ in the later one, ascending.
#[derive(Clone, Debug)]
struct DrawStep {
    from: Weak<Cover>,
    slots: Arc<Vec<u32>>,
}

/// The pictures between which [`RenderCover`] keeps its steps (a buffer size, not a knob):
/// a reader as far behind as this still gets its changes.
const DRAW_STEPS: usize = 8;
/// Earlier pictures kept to be patched into a later one once no reader holds them.
const SPARE_PICTURES: usize = 2;

/// Face rows in one parallel run when patching a render picture.
#[cfg(feature = "parallel")]
const PICTURE_CHUNK: usize = 8192;

/// PACK-MARKS: measurement only. With `CUBARIUM_COVER_WHOLE=1` every picture is copied whole
/// and lists no changes, as before PACK-MARKS (the probe's base arm).
pub fn cover_whole_switch() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CUBARIUM_COVER_WHOLE").is_some_and(|v| v == "1"))
}

/// The last cover published to the renderer. Only a weak reference points
/// into the simulation. Every mutable borrow goes through Shared::deref_mut,
/// whose Arc::make_mut disassociates this weak reference before writing.
///
/// PACK-MARKS: a picture is patched from an earlier one no reader holds any more (or from a
/// copy of the last), so publishing copies only what moved, and each picture lists, step by
/// step, the slots whose draw input moved since the pictures before it.
#[derive(Default)]
pub struct RenderCover {
    source: Weak<Cover>,
    picture: Arc<Cover>,
    /// Whether `picture` can be patched: it was cut from an indexed layer (its face lookup is
    /// the layer's index) and its steps are known.
    patchable: bool,
    /// Pictures published before `picture`, oldest first.
    spares: std::collections::VecDeque<Arc<Cover>>,
    /// The steps between the last pictures, oldest first; the last ends at `picture`.
    steps: std::collections::VecDeque<DrawStep>,
    /// HOOK-MEASURE: what the publishes so far did (plain counts, cumulative).
    counts: CoverPublishCounts,
}

/// HOOK-MEASURE: what [`RenderCover::read`] has done so far, cumulative (a reader takes the
/// difference across a read). Counting only: nothing reads them to decide anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoverPublishCounts {
    /// Reads that published a new picture (the live layer moved).
    pub publishes: u64,
    /// Publishes built whole ([`Cover`]'s whole picture: not patchable, or the whole switch).
    pub wholes: u64,
    /// Patched publishes whose base was a clone of the last picture (no spare was free).
    pub copies: u64,
    /// Patched publishes whose base was a spare picture no reader held.
    pub spares_reused: u64,
    /// Face records compared by the patches (the rows both pictures hold).
    pub compared: u64,
    /// Slots the patches listed as moved (before the union with older steps).
    pub listed: u64,
}

impl RenderCover {
    /// Publish the records for tiles, masks, roots and glow. The renderer reads
    /// these in storage order and uses the face lookup and live-flower slots.
    /// The plant step keeps its path, water, bloom and spread working sets.
    pub fn read(&mut self, flora: &Flora) -> Arc<Cover> {
        let live = flora.shared_cover();
        let source = Arc::downgrade(&live);
        if !self.source.ptr_eq(&source) {
            let picture = cubarium_voxel::voxel_spot!("cover.publish_records", { self.next_picture(&live) });
            self.picture = picture;
            self.source = source;
        }
        self.picture.clone()
    }

    /// HOOK-MEASURE: what the publishes so far did ([`CoverPublishCounts`]).
    pub fn counts(&self) -> CoverPublishCounts {
        self.counts
    }

    fn next_picture(&mut self, live: &Cover) -> Arc<Cover> {
        let prev = std::mem::take(&mut self.picture);
        self.counts.publishes += 1;
        if !(self.patchable && live.rt.built && !cover_whole_switch()) {
            self.spares.clear();
            self.steps.clear();
            self.patchable = live.rt.built;
            self.counts.wholes += 1;
            return Arc::new(Cover::whole_picture(live));
        }
        // A spare no reader holds (the oldest first) is patched to the layer; failing that, a
        // copy of the last picture. Either way the steps from it to `prev` are known.
        let prev_from = Arc::downgrade(&prev);
        self.spares.push_back(prev);
        let named = |a: &Arc<Cover>, w: &Weak<Cover>| std::ptr::eq(Arc::as_ptr(a), w.as_ptr());
        let mut base = None;
        let mut k = 0;
        while k < self.spares.len() {
            let spare = &self.spares[k];
            if Arc::strong_count(spare) == 1 && (named(spare, &prev_from) || self.steps.iter().any(|s| named(spare, &s.from))) {
                let spare = self.spares.remove(k).expect("a spare in range");
                let from = Arc::downgrade(&spare);
                // A reader can take a new hold only through a weak reference: then the spare
                // stays and the next is tried.
                match Arc::try_unwrap(spare) {
                    Ok(cover) => {
                        base = Some((from, cover));
                        break;
                    }
                    Err(spare) => self.spares.insert(k, spare),
                }
            }
            k += 1;
        }
        let (from, mut pic) = match base {
            Some(b) => {
                self.counts.spares_reused += 1;
                b
            }
            None => {
                self.counts.copies += 1;
                (prev_from.clone(), Cover::picture_copy(self.spares.back().expect("the last picture")))
            }
        };
        self.counts.compared += pic.faces.len().min(live.faces.len()) as u64;
        let mut slots = pic.patch_picture(live);
        self.counts.listed += slots.len() as u64;
        // Patching an older spare finds differences from that spare, not
        // from the last published picture. Earlier changes can also have
        // been undone. Check the union against the last picture so a large
        // edit doesn't get carried into every later step as the spares rotate.
        if !from.ptr_eq(&prev_from) {
            let prev = self.spares.back().expect("the previous picture was not the spare");
            let at = self.steps.iter().position(|s| s.from.ptr_eq(&from)).expect("the spare has a step");
            for step in self.steps.range(at..) {
                slots.extend_from_slice(&step.slots);
            }
            slots.extend(prev.face_count() as u32..pic.face_count() as u32);
            slots.sort_unstable();
            slots.dedup();
            slots.retain(|&slot| pic.draw_changed(prev, slot as usize));
        }
        self.steps.push_back(DrawStep { from: prev_from, slots: Arc::new(slots) });
        while self.steps.len() > DRAW_STEPS {
            self.steps.pop_front();
        }
        // A spare older than the steps kept could not be patched with its steps known.
        while self.spares.len() > SPARE_PICTURES {
            self.spares.pop_front();
        }
        pic.rt.drawn = self.steps.iter().rev().cloned().collect();
        Arc::new(pic)
    }
}

impl cubarium_voxel::memory::HeapBytes for RenderCover {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        self.picture.heap_bytes(r, p);
        // PACK-MARKS: earlier pictures kept to be patched (a reader may hold one too).
        for spare in &self.spares {
            spare.heap_bytes(r, &cubarium_voxel::memory::child(p, "spares"));
        }
    }
}

impl PartialEq for Cover {
    fn eq(&self, other: &Cover) -> bool {
        self.vines == other.vines
            && self.faces() == other.faces()
            && self.next_vine == other.next_vine
            && self.next_lineage == other.next_lineage
    }
}

/// FIRST-TICK-TESTS: a test switch, off: when on, an unindexed layer's face lookups scan
/// every face as they did before FIRST-TICK (the old path the face map must answer).
#[doc(hidden)]
pub static FORCE_FACE_SCAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The side of a cell of [`Cover::wall_covered_in_cell`], in columns (a cache shape, not a knob).
pub const WALL_CELL: u32 = 8;

fn vine_at(vines: &[Vine], id: VineId) -> Option<usize> {
    vines.binary_search_by_key(&id, |v| v.id).ok()
}

/// The fewest faces, and vines, a pool worker takes in a spread step's prep (PAR-START):
/// layout numbers, not knobs (below them the pool's hand-off costs more than the reads).
const PREP_FACE_CHUNK: usize = 256;
const PREP_VINE_CHUNK: usize = 2048;

/// `f(slot, its extra)` for every slot of `slots` (ascending, distinct), in contiguous runs
/// of them on the compute pool ([`step::for_chunks_floor`], at least [`PREP_FACE_CHUNK`] a
/// worker): each run holds the stretch of `extra` its slots lie in and writes only its own
/// faces' entries. The results in `slots` order, whatever the thread count.
fn for_slots<T: Send + 'static>(
    slots: &[u32],
    extra: &mut [FaceExtra],
    threads: usize,
    f: impl Fn(usize, &mut FaceExtra) -> T + Sync,
) -> Vec<T> {
    let n = slots.len();
    let chunks = step::chunk_count_floor(n, threads, PREP_FACE_CHUNK);
    let per = n.div_ceil(chunks.max(1)).max(1);
    let mut parts: Vec<(usize, &mut [FaceExtra])> = Vec::with_capacity(chunks);
    let mut rest = extra;
    let mut base = 0;
    for k in 0..chunks {
        let end = ((k + 1) * per).min(n);
        let cut = if k + 1 == chunks || end >= n { rest.len() } else { slots[end] as usize - base };
        let (head, tail) = std::mem::take(&mut rest).split_at_mut(cut);
        parts.push((base, head));
        base += cut;
        rest = tail;
    }
    step::for_chunks_floor(n, threads, PREP_FACE_CHUNK, &mut parts, || unreachable!("a run per chunk"), |r, (base, part)| {
        slots[r].iter().map(|&s| f(s as usize, &mut part[s as usize - *base])).collect::<Vec<T>>()
    })
    .into_iter()
    .flatten()
    .collect()
}

impl Cover {
    /// Every living vine, sorted by id.
    pub fn vines(&self) -> &[Vine] {
        &self.vines
    }

    pub fn vine(&self, id: VineId) -> Option<&Vine> {
        vine_at(&self.vines, id).map(|i| &self.vines[i])
    }

    /// The covered face at `face`, if any vine owns it.
    pub fn face(&self, face: Face) -> Option<&CoveredFace> {
        self.slot_any(face).map(|s| &self.faces[s])
    }

    /// FIRST-TICK tests: whether the layer is indexed, and the address of the unindexed
    /// layer's face map when one is held (the same address after many reads: built once).
    #[cfg(test)]
    pub(crate) fn lookup_state(&self) -> (bool, Option<usize>) {
        (self.rt.built, self.rt.lookup.get().map(|m| m as *const _ as usize))
    }

    /// The face → slot map of a layer not yet indexed ([`Runtime::lookup`]).
    fn unbuilt_lookup(&self) -> &FxHashMap<Face, u32> {
        self.rt.lookup.get_or_init(|| {
            let mut m = FxHashMap::with_capacity_and_hasher(self.faces.len(), Default::default());
            for (s, c) in self.faces.iter().enumerate() {
                // The scan's answer is the first slot holding the face.
                m.entry(c.face).or_insert(s as u32);
            }
            m
        })
    }

    /// **The flowers** (the beacon export, S3 of the senses pass): every covered face in
    /// flower holding nectar, in no particular order — what a flyer's light sense and its
    /// floral smell read, without the copy and sort of [`Cover::faces`].
    pub fn flowers(&self) -> impl Iterator<Item = &CoveredFace> + '_ {
        self.flowers_in_slots().map(|(_, c)| c)
    }

    /// [`Cover::flowers`], each with its storage slot ([`Cover::in_slot`]).
    pub fn flowers_in_slots(&self) -> impl Iterator<Item = (usize, &CoveredFace)> + '_ {
        let slots = self.rt.flower_slots.get_or_init(|| self.faces.iter().enumerate()
            .filter(|(_, c)| c.in_flower()).map(|(i, _)| i as u32).collect());
        #[cfg(feature = "profile")]
        if cubarium_voxel::profile::oracle::on() {
            let scan: Vec<_> = self.faces.iter().enumerate().filter(|(_, c)| c.in_flower()).map(|(i, _)| i as u32).collect();
            cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::BeaconFlowers,
                slots.iter().copied().eq(scan));
        }
        slots.iter().map(|&i| (i as usize, &self.faces[i as usize]))
    }

    /// Flower-phase faces in storage order, including those holding no nectar.
    pub fn flower_phase_in_slots(&self) -> impl Iterator<Item = (usize, &CoveredFace)> + '_ {
        let slots = self.rt.flower_phase_slots.get_or_init(|| self.faces.iter().enumerate()
            .filter(|(_, c)| c.spur == SpurPhase::Flower).map(|(i, _)| i as u32).collect());
        slots.iter().map(|&i| (i as usize, &self.faces[i as usize]))
    }

    /// **The bloom `face` flowers in** (POLLINATION-2, Wrysk 2026-10-22: "one bloom spans
    /// about 30 faces"): the name every covered face of one bloom shares, a face of the same
    /// direction ([`crate::bloom`], POLLINATION-3: a touching patch of covered faces, cut
    /// into pieces of about [`VineConfig::faces_per_bloom`] when it holds twice that or more).
    /// A face not covered is a bloom of its own, named by itself. `face` itself with blooms
    /// off, and on a layer not yet indexed (after a load, until the plants' next step).
    pub fn bloom_of(&self, face: Face) -> Face {
        if !self.rt.built {
            return face;
        }
        match self.rt.index.get(&face) {
            Some(&s) => self.rt.blooms.name(s as usize).unwrap_or(face),
            None => self.rt.blooms.resolve(face),
        }
    }

    /// **The covered faces of `face`'s bloom** ([`Cover::bloom_of`]): their storage slots
    /// ([`Cover::in_slot`]), `face`'s own among them when it is covered, in no fixed order.
    /// With blooms off, or on a layer not yet indexed, `face`'s own slot alone.
    pub fn bloom_slots(&self, face: Face) -> Vec<usize> {
        if !self.rt.built || !self.rt.blooms.shape().on() {
            return self.slot_any(face).into_iter().collect();
        }
        let b = self.bloom_of(face);
        self.rt
            .blooms
            .root_members(face)
            .iter()
            .filter(|&&s| self.rt.blooms.name(s as usize) == Some(b))
            .map(|&s| s as usize)
            .collect()
    }

    /// **FRUIT-BUNCH: the faces the bunch on the face in `slot` carries** (its bloom's faces
    /// over the bloom's bunches, [`crate::bloom`]); 0 where no bunch hangs and past the end.
    /// Only a bunch flowers and fruits. On a layer not yet indexed every face reads as a bloom
    /// and a bunch of its own (1), as [`Cover::bloom_of`] reads it.
    pub fn bunch_carry(&self, slot: usize) -> f64 {
        if slot >= self.faces.len() {
            0.0
        } else if self.rt.built {
            self.rt.blooms.carry(slot)
        } else {
            1.0
        }
    }

    /// Whether a bunch hangs on the face in `slot` ([`Cover::bunch_carry`]).
    pub fn is_bunch(&self, slot: usize) -> bool {
        self.bunch_carry(slot) > 0.0
    }

    /// The storage slot of covered `face` ([`Cover::in_slot`]), indexed or not.
    pub fn slot(&self, face: Face) -> Option<usize> {
        self.slot_any(face)
    }

    /// The slot of `face`, indexed or not.
    fn slot_any(&self, face: Face) -> Option<usize> {
        if self.rt.built {
            self.rt.index.get(&face).map(|&s| s as usize)
        } else if FORCE_FACE_SCAN.load(std::sync::atomic::Ordering::Relaxed) {
            self.faces.iter().position(|c| c.face == face)
        } else {
            self.unbuilt_lookup().get(&face).map(|&s| s as usize)
        }
    }

    /// The covered face in storage slot `slot` ([`Cover::iter`]'s order), `None` past
    /// the end. A slot names a face only until a face is added or removed.
    pub fn in_slot(&self, slot: usize) -> Option<&CoveredFace> {
        self.faces.get(slot)
    }

    /// **How many times a face was covered or cleared**, or the blooms were cut afresh (the
    /// layer indexed after a load, a new bloom shape: BEACON-PATCH), since this layer was built
    /// or loaded (PLANT-SPREAD F): unchanged, the slots hold the same faces and the blooms are
    /// cut as before, so a reader of the listed slots ([`crate::Touched`]) knows only their stocks
    /// moved. Never saved.
    pub fn reshapes(&self) -> u64 {
        self.rt.reshapes
    }

    /// Whether all reshapes since this stamp published every affected slot to the spread
    /// face list. Indexing a loaded layer or changing the bloom shape cuts every bloom.
    pub fn reshapes_listed_since(&self, stamp: u64) -> bool {
        (self.rt.unlisted_reshape..=self.rt.reshapes).contains(&stamp)
    }

    /// Whether the face index and the blooms are built, cut to `config`'s bloom shape: a take
    /// or a visit then builds nothing, so [`Cover::bloom_of`] and [`Cover::bloom_slots`]
    /// answer the same before and after it (ACT-TAILS: a search made before the act's takes
    /// reads the blooms they will). Never saved.
    pub fn indexed_for(&self, config: &FloraConfig) -> bool {
        self.rt.built && self.rt.blooms.shape() == config.vine_bloom_shape()
    }

    /// How many faces are covered.
    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    /// Water the vines drew this session (since the layer was built or loaded; never
    /// saved), cubic metres: `(through root boxes, through faces' wall cells)`. The second
    /// is zero unless [`VineConfig::seep_drinker`] is on. A census diagnostic.
    pub fn session_drink_m3(&self) -> (f64, f64) {
        (self.rt.session_root_m3, self.rt.session_seep_m3)
    }

    /// The available water ([`step::available_water`], 0 at the wilting point, 1 at field
    /// capacity, above 1 wetter) of the solid cell `face` clings to: what a seep-drinking
    /// face reads ([`VineConfig::seep_drinker`]). 0 outside the world or in a cell with no
    /// pore band (bedrock).
    pub fn wall_water(view: &VoxelView<'_>, face: Face) -> f64 {
        let c = view.config;
        if face.x >= c.width || face.y >= c.height || face.z >= c.depth {
            return 0.0;
        }
        let i = c.index(face.x as i64, face.y, face.z);
        step::available_water(&c.materials, view.material[i], view.pore(i))
    }

    /// Every covered face, in storage order (no copy, no sort).
    pub fn iter(&self) -> impl Iterator<Item = &CoveredFace> + '_ {
        self.faces.iter()
    }

    /// Covered wall faces in the x columns accepted by `keep`, in no particular order.
    /// The geometry index is transient and built lazily, including after a load.
    /// Queries still check their current distance, height and any nesting conditions.
    pub fn wall_faces_in_columns<'a>(
        &'a self,
        keep: impl Fn(u32) -> bool + 'a,
    ) -> impl Iterator<Item = Face> + 'a {
        self.wall_covered_in_columns(keep).map(|cf| cf.face)
    }

    /// [`Cover::wall_faces_in_columns`] as the covered records themselves, read at their
    /// slots (no face lookup; REFLEX-FIX), in no particular order.
    pub fn wall_covered_in_columns<'a>(
        &'a self,
        keep: impl Fn(u32) -> bool + 'a,
    ) -> impl Iterator<Item = &'a CoveredFace> + 'a {
        let columns = self.rt.wall_columns.get_or_init(|| {
            let mut columns: FxHashMap<u32, Vec<u32>> = FxHashMap::default();
            for (s, cf) in self.faces.iter().enumerate() {
                if !cf.face.dir.is_underside() {
                    columns.entry(cf.face.x).or_default().push(s as u32);
                }
            }
            columns
        });
        columns
            .iter()
            .filter(move |(x, _)| keep(**x))
            .flat_map(move |(_, slots)| slots.iter().map(move |&s| &self.faces[s as usize]))
    }

    /// **FAUNA-GROW: the covered wall faces (not undersides) whose column lies in cell
    /// `(cx, cz)`** — columns `cx · WALL_CELL ..` and `cz · WALL_CELL ..`, [`WALL_CELL`] of
    /// each — as the records themselves, in no particular order: what a query within a
    /// radius reads cell by cell instead of every column in an x band
    /// ([`Cover::wall_covered_in_columns`]). Built lazily, like that index.
    pub fn wall_covered_in_cell(&self, cx: u32, cz: u32) -> impl Iterator<Item = &CoveredFace> + '_ {
        let cells = self.rt.wall_cells.get_or_init(|| {
            let mut cells: FxHashMap<(u32, u32), Vec<u32>> = FxHashMap::default();
            for (s, cf) in self.faces.iter().enumerate() {
                if !cf.face.dir.is_underside() {
                    cells.entry((cf.face.x / WALL_CELL, cf.face.z / WALL_CELL)).or_default().push(s as u32);
                }
            }
            cells
        });
        cells.get(&(cx, cz)).into_iter().flat_map(move |slots| slots.iter().map(move |&s| &self.faces[s as usize]))
    }

    /// Every covered face, sorted by face.
    pub fn faces(&self) -> Vec<CoveredFace> {
        let mut out = self.faces.clone();
        out.sort_unstable_by_key(|c| c.face);
        out
    }

    /// The faces `id` owns, sorted by face.
    pub fn faces_of(&self, id: VineId) -> Vec<CoveredFace> {
        let mut out: Vec<CoveredFace> = self
            .faces
            .iter()
            .filter(|c| c.owner == id)
            .copied()
            .collect();
        out.sort_unstable_by_key(|c| c.face);
        out
    }

    /// [`Cover::draw`] without the allocation or the sort: every covered face's
    /// [`FaceDraw`], in no particular order. A read-only view for a presenter that only
    /// needs to know whether what it draws moved.
    pub fn face_draws(&self) -> impl Iterator<Item = FaceDraw> + '_ {
        self.faces.iter().map(|c| self.face_draw(c))
    }

    fn face_draw(&self, c: &CoveredFace) -> FaceDraw {
        FaceDraw {
            face: c.face,
            owner: c.owner,
            leafiness: c.leafiness,
            rooted: c.rooted,
            dormant: self.vine(c.owner).is_some_and(|v| v.dormant),
            spur: c.spur,
        }
    }

    /// Fine presenter input from the live cover. The optional pair is the derived
    /// (parent, distance to root). A root has an indexed pair with no parent.
    /// An unindexed cover has no pair. Render snapshots carry compact path rows. Reading never
    /// rebuilds paths, allocates, or changes the saved records.
    pub fn runner_draws(&self) -> impl Iterator<Item = (FaceDraw, Option<(Option<Face>, u32)>)> + '_ {
        self.runner_draws_in(0..self.faces.len()).map(|(_, draw, path)| (draw, path))
    }

    /// [`Cover::runner_draws`] over the record slots `slots` only, each with its slot (clamped
    /// to the records held): a reader can split the records across threads.
    pub fn runner_draws_in(&self, slots: std::ops::Range<usize>) -> impl Iterator<Item = (usize, FaceDraw, Option<(Option<Face>, u32)>)> + '_ {
        let end = slots.end.min(self.faces.len());
        let start = slots.start.min(end);
        self.faces[start..end].iter().enumerate().map(move |(k, c)| {
            let slot = start + k;
            let draw = self.face_draw(c);
            let path = self.rt.extra.get(slot).map(|e| (e.parent, e.dist)).or_else(||
                self.rt.render_paths.get(slot).map(|&[parent, dist]| (
                    self.faces.get(parent as usize).map(|c| c.face), dist,
                )));
            (slot, draw, path)
        })
    }

    /// PACK-MARKS: every slot whose draw input may differ from `base`'s (a render picture
    /// this one was published after, by identity), ascending and unique: `None` when this
    /// picture does not know its steps from `base` (another layer, a whole copy, or more than a
    /// few pictures behind); the reader then compares every slot. Slots at or past
    /// [`Cover::face_count`] are not listed.
    pub fn drawn_since(&self, base: &Weak<Cover>) -> Option<Vec<u32>> {
        let at = self.rt.drawn.iter().position(|s| s.from.ptr_eq(base))?;
        let mut out: Vec<u32> = Vec::new();
        for step in &self.rt.drawn[..=at] {
            out.extend_from_slice(&step.slots);
        }
        let n = self.faces.len() as u32;
        out.retain(|&s| s < n);
        out.sort_unstable();
        out.dedup();
        Some(out)
    }

    /// The inputs to the vine marks and detailed runners in two published
    /// pictures. Parent slots can move even when the stored parent face stays put.
    fn draw_changed(&self, previous: &Self, slot: usize) -> bool {
        let Some(a) = self.faces.get(slot) else { return false };
        let Some(b) = previous.faces.get(slot) else { return true };
        let owner = |c: &Cover| c.vine(a.owner).map(|v| (v.dormant, v.root));
        a.face != b.face || a.owner != b.owner || a.leafiness.to_bits() != b.leafiness.to_bits()
            || a.rooted != b.rooted || a.spur != b.spur
            || self.rt.render_raw[slot] != previous.rt.render_raw[slot]
            || self.rt.render_paths[slot] != previous.rt.render_paths[slot]
            || owner(self) != owner(previous)
    }

    /// A render picture of `live`, copied whole.
    fn whole_picture(live: &Cover) -> Cover {
        let lookup = if live.rt.built { live.rt.index.clone().into() } else { live.rt.lookup.clone() };
        Cover {
            vines: live.vines.clone(),
            faces: live.faces.clone(),
            rt: Runtime {
                render_paths: live.rt.extra.iter().map(|e| [
                    e.parent.and_then(|f| live.rt.index.get(&f).copied()).unwrap_or(u32::MAX),
                    e.dist,
                ]).collect(),
                render_raw: live.rt.extra.iter().map(|e| (e.parent, e.dist)).collect(),
                lookup, flower_slots: live.rt.flower_slots.clone(), ..Default::default()
            },
            ..Default::default()
        }
    }

    /// A copy of a render picture's published parts (no steps).
    fn picture_copy(pic: &Cover) -> Cover {
        Cover {
            vines: pic.vines.clone(),
            faces: pic.faces.clone(),
            rt: Runtime {
                render_paths: pic.rt.render_paths.clone(),
                render_raw: pic.rt.render_raw.clone(),
                lookup: pic.rt.lookup.clone(),
                flower_slots: pic.rt.flower_slots.clone(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// PACK-MARKS: patch this render picture (cut from an indexed layer) into
    /// [`Cover::whole_picture`]`(live)` for an indexed `live`, writing only what differs;
    /// returns every slot whose draw input may differ from this picture's, ascending.
    ///
    /// A slot's draw input is its record's drawn fields, its owner's dormancy and root, its
    /// path length and its parent face, published only while the layer indexes it. So a slot
    /// is listed when its record's drawn fields or its path moved, when its owner's dormancy
    /// or root moved, when it is new, or when its parent face is one whose place in the index
    /// may have moved (a face that left or entered a slot here). The face lookup and the
    /// parent rows change only for those faces.
    fn patch_picture(&mut self, live: &Cover) -> Vec<u32> {
        debug_assert!(live.rt.built && live.rt.extra.len() == live.faces.len());
        // The vines whose dormancy or root moved, or that came or went (both lists sorted by id).
        let mut vines_moved: Vec<VineId> = Vec::new();
        {
            let (have, want) = (&self.vines, &live.vines);
            let (mut i, mut j) = (0, 0);
            loop {
                match (have.get(i), want.get(j)) {
                    (None, None) => break,
                    (Some(x), Some(y)) if x.id == y.id => {
                        if x.dormant != y.dormant || x.root != y.root {
                            vines_moved.push(x.id);
                        }
                        i += 1;
                        j += 1;
                    }
                    (Some(x), y) if y.is_none_or(|y| x.id < y.id) => {
                        vines_moved.push(x.id);
                        i += 1;
                    }
                    (_, Some(y)) => {
                        vines_moved.push(y.id);
                        j += 1;
                    }
                    (Some(_), None) => unreachable!("taken by the arm before"),
                }
            }
            vines_moved.sort_unstable();
        }
        self.vines.clone_from(&live.vines);
        let owner_moved = |id: VineId| !vines_moved.is_empty() && vines_moved.binary_search(&id).is_ok();
        let row = |p: Option<Face>| p.and_then(|f| live.rt.index.get(&f).copied()).unwrap_or(u32::MAX);
        let (old_n, n) = (self.faces.len(), live.faces.len());
        let rt = &mut self.rt;
        // The published rows are independent until we repair the lookup and the
        // children of moved faces. Patch disjoint slices in the caller's pool.
        let patch = |base: usize, faces: &mut [CoveredFace], raw_paths: &mut [(Option<Face>, u32)], paths: &mut [[u32; 2]]| {
            let (mut listed, mut moved_faces) = (Vec::new(), Vec::new());
            let rows = faces.iter_mut().zip(&live.faces[base..]).zip(&live.rt.extra[base..]);
            for (k, ((have, want), e)) in rows.enumerate() {
                let mut drawn = false;
                // To the bit (a NaN or a signed zero is a change), as a whole copy would be; every
                // field named, so a new one cannot be missed.
                let CoveredFace { face, owner, leafiness, rooted, spur, spur_timer_s, nectar, fruit, visits } = *want;
                let same = have.face == face
                    && have.owner == owner
                    && have.leafiness.to_bits() == leafiness.to_bits()
                    && have.rooted == rooted
                    && have.spur == spur
                    && have.spur_timer_s.to_bits() == spur_timer_s.to_bits()
                    && have.nectar.to_bits() == nectar.to_bits()
                    && have.fruit.to_bits() == fruit.to_bits()
                    && have.visits == visits;
                if !same {
                    if have.face != want.face {
                        moved_faces.push(have.face);
                        moved_faces.push(want.face);
                    }
                    drawn = have.face != want.face
                        || have.owner != want.owner
                        || have.leafiness.to_bits() != want.leafiness.to_bits()
                        || have.rooted != want.rooted
                        || have.spur != want.spur;
                    *have = *want;
                }
                let raw = (e.parent, e.dist);
                if raw_paths[k] != raw {
                    raw_paths[k] = raw;
                    paths[k] = [row(e.parent), e.dist];
                    drawn = true;
                }
                if drawn || owner_moved(want.owner) {
                    listed.push((base + k) as u32);
                }
            }
            (listed, moved_faces)
        };
        let common = old_n.min(n);
        let mut patch_all = || {
            #[cfg(feature = "parallel")]
            if common >= 2 * PICTURE_CHUNK && rayon::current_thread_index().is_some() && rayon::current_num_threads() > 1 {
                use rayon::prelude::*;
                let runs: Vec<_> = self.faces[..common].par_chunks_mut(PICTURE_CHUNK)
                    .zip(rt.render_raw[..common].par_chunks_mut(PICTURE_CHUNK))
                    .zip(rt.render_paths[..common].par_chunks_mut(PICTURE_CHUNK))
                    .enumerate()
                    .map(|(k, ((faces, raw), paths))| patch(k * PICTURE_CHUNK, faces, raw, paths))
                    .collect();
                let (mut listed, mut moved) = (Vec::new(), Vec::new());
                for (slots, faces) in runs {
                    listed.extend(slots);
                    moved.extend(faces);
                }
                return (listed, moved);
            }
            patch(0, &mut self.faces[..common], &mut rt.render_raw, &mut rt.render_paths)
        };
        let (mut listed, mut moved_faces) = patch_all();
        if n > old_n {
            self.faces.extend_from_slice(&live.faces[old_n..]);
            for (i, e) in live.rt.extra.iter().enumerate().skip(old_n) {
                rt.render_raw.push((e.parent, e.dist));
                rt.render_paths.push([row(e.parent), e.dist]);
                moved_faces.push(live.faces[i].face);
                listed.push(i as u32);
            }
        } else {
            moved_faces.extend(self.faces[n..].iter().map(|c| c.face));
            self.faces.truncate(n);
            rt.render_raw.truncate(n);
            rt.render_paths.truncate(n);
        }
        if !moved_faces.is_empty() {
            moved_faces.sort_unstable();
            moved_faces.dedup();
            // The lookup is the layer's index again: only these faces' entries moved.
            if let Some(lookup) = rt.lookup.get_mut() {
                for f in &moved_faces {
                    match live.rt.index.get(f) {
                        Some(&s) => {
                            lookup.insert(*f, s);
                        }
                        None => {
                            lookup.remove(f);
                        }
                    }
                }
            }
            // The children of those faces: a bit per hashed face first, the list on a hit.
            const BITS: usize = 1 << 12;
            let bit = |f: &Face| {
                (f.x.wrapping_mul(0x9E37_79B1) ^ f.y.wrapping_mul(0x85EB_CA77) ^ f.z.wrapping_mul(0xC2B2_AE3D) ^ f.dir as u32) as usize % BITS
            };
            let mut filter = vec![0u64; BITS / 64];
            for f in &moved_faces {
                let b = bit(f);
                filter[b / 64] |= 1 << (b % 64);
            }
            for (i, (p, dist)) in rt.render_raw.iter().enumerate() {
                let Some(p) = p else { continue };
                let b = bit(p);
                if filter[b / 64] & (1 << (b % 64)) != 0 && moved_faces.binary_search(p).is_ok() {
                    rt.render_paths[i] = [row(Some(*p)), *dist];
                    listed.push(i as u32);
                }
            }
        }
        if rt.lookup.get().is_none() {
            rt.lookup = live.rt.index.clone().into();
        }
        // Every other index a reader builds on first read (wall columns and cells, the flower
        // phase) starts afresh, as on a whole copy: the earlier picture's would be stale.
        let kept = std::mem::take(rt);
        *rt = Runtime {
            render_paths: kept.render_paths,
            render_raw: kept.render_raw,
            lookup: kept.lookup,
            flower_slots: live.rt.flower_slots.clone(),
            ..Default::default()
        };
        listed.sort_unstable();
        listed.dedup();
        listed
    }

    /// A cold save has records and roots but no runner parents. For an offline
    /// specimen, walk the simulation's own tree on a private copy, without
    /// advancing a tick. The live feed can use the cheaper runner_draws iterator.
    pub fn restored_runner_draws(&self, world: &WorldConfig, config: &FloraConfig) -> Vec<(FaceDraw, Option<Face>, u32)> {
        let mut copy = self.clone();
        copy.ensure_built(config.vine_bloom_shape());
        for e in &mut copy.rt.extra {
            e.parent = None;
            e.dist = FAR;
        }
        let mut walk = Vec::new();
        for vi in 0..copy.vines.len() {
            copy.walk_vine(world, vi, &mut walk);
        }
        copy.face_draws().zip(&copy.rt.extra).map(|(draw, e)| (draw, e.parent, e.dist)).collect()
    }

    /// One [`FaceDraw`] per covered face, sorted by face: the presenter's whole read.
    pub fn draw(&self) -> Vec<FaceDraw> {
        let mut out: Vec<FaceDraw> = self
            .faces
            .iter()
            .map(|c| FaceDraw {
                face: c.face,
                owner: c.owner,
                leafiness: c.leafiness,
                rooted: c.rooted,
                dormant: self.vine(c.owner).is_some_and(|v| v.dormant),
                spur: c.spur,
            })
            .collect();
        out.sort_unstable_by_key(|d| d.face);
        out
    }

    /// Organic matter in every vine: reserves, leaves, runners, nectar and fruit.
    pub(crate) fn organic(&self, vc: &VineConfig) -> f64 {
        self.vines.iter().map(|v| v.reserve).sum::<f64>()
            + self.faces.iter().map(|c| c.organic(vc)).sum::<f64>()
    }

    // ------------------------------------------------------------ indexes

    /// Build the working indexes if missing, and the blooms if missing or cut otherwise
    /// than `blooms` (POLLINATION-2).
    fn ensure_built(&mut self, blooms: crate::bloom::BloomShape) {
        if self.rt.built {
            if self.rt.blooms.shape() != blooms {
                let faces: Vec<Face> = self.faces.iter().map(|c| c.face).collect();
                self.rt.blooms.rebuild(blooms, &faces);
                // BEACON-PATCH: the blooms cut otherwise is a reshape to their readers.
                self.rt.reshapes += 1;
                self.rt.unlisted_reshape = self.rt.reshapes;
            }
            return;
        }
        let faces: Vec<Face> = self.faces.iter().map(|c| c.face).collect();
        self.rt.blooms.rebuild(blooms, &faces);
        // BEACON-PATCH: an unindexed layer reads every face as its own bloom; indexed, the
        // faces group into blooms: a reshape to the blooms' readers.
        self.rt.reshapes += 1;
        self.rt.unlisted_reshape = self.rt.reshapes;
        let rt = &mut self.rt;
        rt.lookup.take();
        rt.index.clear();
        rt.index.reserve(self.faces.len());
        rt.extra.clear();
        rt.aux = vec![VineAux::default(); self.vines.len()];
        rt.roots.clear();
        for (s, c) in self.faces.iter().enumerate() {
            rt.index.insert(c.face, s as u32);
            rt.extra.push(FaceExtra::new(FAR, None));
            if let Some(vi) = vine_at(&self.vines, c.owner) {
                rt.aux[vi].faces += 1;
            }
        }
        for v in &self.vines {
            rt.roots.insert(v.root, v.id);
        }
        rt.light_version = None;
        rt.steep.clear();
        rt.slope_version = None;
        rt.dirty = self.vines.iter().map(|v| v.id).collect();
        rt.built = true;
    }

    /// **Drop the slope verdicts the terrain moved under** (VINE-SLOPE): when the terrain
    /// version moved, every cell that changed solidity since clears the verdicts of the side
    /// faces whose slope reads it (the faces of the voxels within three of it, the slope's
    /// reach), covered or not; with no change list to read (another world, a log that no
    /// longer reaches back, more than [`SLOPE_PATCH_MAX`] cells) every verdict goes. The
    /// sky cache's rule (`step::refresh_sky_cache`). A changed holding angle drops every verdict.
    /// After [`Cover::ensure_built`].
    fn refresh_slopes(&mut self, view: &VoxelView<'_>) {
        let version = view.terrain_version;
        let id = view.terrain_cache_key().map(|k| k.0);
        let rt = &mut self.rt;
        // The holding angle changed on a loaded world: every verdict goes.
        let hold = view.config.soil_hold_deg.to_bits();
        if rt.slope_hold != Some(hold) {
            rt.slope_version = None;
            rt.slope_hold = Some(hold);
        }
        if rt.slope_version != Some(version) {
            let flips: Option<Vec<u32>> = rt
                .slope_version
                .filter(|_| id.is_some() && (rt.slope_world.is_none() || rt.slope_world == id))
                .and_then(|v| view.terrain_changes_since(v))
                .map(|edits| edits.filter(|e| e.was.is_solid() != e.now.is_solid()).map(|e| e.cell).collect());
            match flips {
                Some(cells) if cells.len() <= SLOPE_PATCH_MAX => {
                    let c = view.config;
                    let wrap = c.wrap();
                    for cell in cells {
                        let (x, y, z) = c.coords(cell as usize);
                        for dz in -3..=3i64 {
                            let Some(fz) = wrap.z(i64::from(z) + dz) else { continue };
                            for dy in -3..=3i64 {
                                let fy = i64::from(y) + dy;
                                if fy < 0 || fy >= i64::from(c.height) {
                                    continue;
                                }
                                for dx in -3..=3i64 {
                                    let fx = wrap.x(i64::from(x) + dx);
                                    for dir in FaceDir::SIDES {
                                        let f = Face::new(fx, fy as u32, fz, dir);
                                        rt.steep.remove(&f);
                                        if let Some(&s) = rt.index.get(&f) {
                                            rt.extra[s as usize].steep = STEEP_UNREAD;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {
                    rt.steep.clear();
                    for x in &mut rt.extra {
                        x.steep = STEEP_UNREAD;
                    }
                }
            }
            rt.slope_version = Some(version);
        }
        rt.slope_world = id;
    }

    /// [`face_eligible`] through the kept slope verdicts ([`Runtime::steep`]), reading and
    /// keeping a missing one.
    fn eligible_kept(&mut self, view: &VoxelView<'_>, f: Face) -> bool {
        face_exposed(view, f) && (f.dir.is_underside() || *self.rt.steep.entry(f).or_insert_with(|| soil_cannot_hold(view, f)))
    }

    fn mark_dirty(&mut self, id: VineId) {
        self.rt.dirty.push(id);
    }

    fn add_face(&mut self, cf: CoveredFace, dist: u32, parent: Option<Face>) {
        self.rt.reshapes += 1;
        if self.rt.slicing.is_none() {
            self.rt.wall_columns.take();
            self.rt.unlisted_reshape = self.rt.reshapes;
        }
        let slot = self.faces.len() as u32;
        if !cf.face.dir.is_underside() {
            if let Some(cells) = self.rt.wall_cells.get_mut() {
                cells.entry((cf.face.x / WALL_CELL, cf.face.z / WALL_CELL)).or_default().push(slot);
            }
            // PLANT-SPREAD F: patched like the cells (faces are covered on every spread step).
            if let Some(columns) = self.rt.wall_columns.get_mut() {
                columns.entry(cf.face.x).or_default().push(slot);
            }
        }
        if let Some(flowers) = self.rt.flower_slots.get_mut() {
            if cf.in_flower() { flowers.insert(slot); }
        }
        if let Some(flowers) = self.rt.flower_phase_slots.get_mut() {
            if cf.spur == SpurPhase::Flower { flowers.insert(slot); }
        }
        self.rt.lookup.take();
        self.rt.index.insert(cf.face, slot);
        self.faces.push(cf);
        let faces = &self.faces;
        self.rt.blooms.push(cf.face, |s| faces[s as usize].face);
        self.rt.extra.push(FaceExtra::new(dist, parent));
        if let Some(vi) = vine_at(&self.vines, cf.owner) {
            self.rt.aux[vi].faces += 1;
        }
        if self.rt.slicing.is_some() {
            self.file_slot(slot as usize);
            self.rt.listed.extend_from_slice(self.rt.blooms.changed_slots());
        }
    }

    /// Remove the record in `slot`, swapping the last one in; returns it.
    fn remove_slot(&mut self, slot: usize) -> CoveredFace {
        self.remove_slot_tracked(slot, false)
    }

    // An excavation publishes the bloom tree's changed slots directly, even
    // between spread steps when there is no slicing index.
    fn remove_slot_tracked(&mut self, slot: usize, publish: bool) -> CoveredFace {
        self.rt.reshapes += 1;
        if self.rt.slicing.is_none() {
            self.rt.wall_columns.take();
            if !publish { self.rt.unlisted_reshape = self.rt.reshapes; }
        }
        let faces = &self.faces;
        self.rt.blooms.swap_remove(slot as u32, faces[slot].face, |s| faces[s as usize].face);
        let last = self.faces.len() - 1;
        if let Some(cells) = self.rt.wall_cells.get_mut() {
            let removed = self.faces[slot].face;
            let moved = self.faces[last].face;
            if !removed.dir.is_underside() {
                if let Some(bucket) = cells.get_mut(&(removed.x / WALL_CELL, removed.z / WALL_CELL)) {
                    bucket.retain(|&s| s != slot as u32);
                }
            }
            if slot != last && !moved.dir.is_underside() {
                if let Some(bucket) = cells.get_mut(&(moved.x / WALL_CELL, moved.z / WALL_CELL)) {
                    for s in bucket { if *s == last as u32 { *s = slot as u32; } }
                }
            }
        }
        if let Some(columns) = self.rt.wall_columns.get_mut() {
            let removed = self.faces[slot].face;
            let moved = self.faces[last].face;
            if !removed.dir.is_underside() {
                if let Some(bucket) = columns.get_mut(&removed.x) {
                    bucket.retain(|&s| s != slot as u32);
                }
            }
            if slot != last && !moved.dir.is_underside() {
                if let Some(bucket) = columns.get_mut(&moved.x) {
                    for s in bucket { if *s == last as u32 { *s = slot as u32; } }
                }
            }
        }
        if let Some(flowers) = self.rt.flower_slots.get_mut() {
            flowers.remove(&(slot as u32));
            if flowers.remove(&(last as u32)) && slot != last { flowers.insert(slot as u32); }
        }
        if let Some(flowers) = self.rt.flower_phase_slots.get_mut() {
            flowers.remove(&(slot as u32));
            if flowers.remove(&(last as u32)) && slot != last { flowers.insert(slot as u32); }
        }
        if self.rt.slicing.is_some() {
            self.unfile_slot(slot);
            if slot != last {
                let (k, p) = (self.rt.extra[last].slice, self.rt.extra[last].pos);
                if let Some(list) = self.rt.slicing.as_mut().and_then(|sl| sl.faces.get_mut(usize::from(k))) {
                    list[p as usize] = slot as u32;
                }
            }
            self.rt.listed.extend_from_slice(self.rt.blooms.changed_slots());
        }
        self.rt.lookup.take();
        let cf = self.faces.swap_remove(slot);
        self.rt.extra.swap_remove(slot);
        self.rt.index.remove(&cf.face);
        if slot < self.faces.len() {
            self.rt.index.insert(self.faces[slot].face, slot as u32);
        }
        if let Some(vi) = vine_at(&self.vines, cf.owner) {
            self.rt.aux[vi].faces = self.rt.aux[vi].faces.saturating_sub(1);
        }
        self.rt.dirty.push(cf.owner);
        cf
    }

    fn add_vine(&mut self, v: Vine) {
        debug_assert!(self.vines.last().is_none_or(|l| l.id < v.id));
        self.rt.roots.insert(v.root, v.id);
        self.vines.push(v);
        self.rt.aux.push(VineAux::default());
    }

    fn remove_vine(&mut self, vi: usize) -> Vine {
        let v = self.vines.remove(vi);
        self.rt.aux.remove(vi);
        if self.rt.roots.get(&v.root) == Some(&v.id) {
            self.rt.roots.remove(&v.root);
        }
        v
    }

    fn slot_of(&self, f: Face) -> Option<usize> {
        self.rt.index.get(&f).map(|&s| s as usize)
    }

    // ------------------------------------------------------------ PLANT-SPREAD F: slices

    /// The slice that steps a face owned by `owner` (its root's column), or, for a face whose
    /// owner is gone, the face's own column.
    fn owner_slice(&self, map: &crate::spread::SliceMap, owner: VineId, face: Face) -> u16 {
        let (x, z) = match vine_at(&self.vines, owner) {
            Some(vi) => (self.vines[vi].root.x, self.vines[vi].root.z),
            None => (face.x, face.z),
        };
        map.slice_of(x, z) as u16
    }

    /// File `slot` in its owner's slice's list (slicing on, the slot filed nowhere).
    fn file_slot(&mut self, slot: usize) {
        let Some(map) = self.rt.slicing.as_ref().map(|sl| sl.map.clone()) else { return };
        let k = self.owner_slice(&map, self.faces[slot].owner, self.faces[slot].face);
        let Some(sl) = self.rt.slicing.as_mut() else { return };
        let list = &mut sl.faces[usize::from(k)];
        self.rt.extra[slot].slice = k;
        self.rt.extra[slot].pos = list.len() as u32;
        list.push(slot as u32);
    }

    /// Take `slot` out of its slice's list.
    fn unfile_slot(&mut self, slot: usize) {
        let (k, p) = (self.rt.extra[slot].slice, self.rt.extra[slot].pos as usize);
        let Some(list) = self.rt.slicing.as_mut().and_then(|sl| sl.faces.get_mut(usize::from(k))) else { return };
        list.swap_remove(p);
        if let Some(&moved) = list.get(p) {
            self.rt.extra[moved as usize].pos = p as u32;
        }
        self.rt.extra[slot].slice = NO_SLICE;
    }

    /// `slot`'s face changes owner to `to`, and with it, maybe, its slice.
    fn set_owner(&mut self, slot: usize, to: VineId) {
        self.faces[slot].owner = to;
        if let Some(map) = self.rt.slicing.as_ref().map(|sl| sl.map.clone()) {
            if self.owner_slice(&map, to, self.faces[slot].face) != self.rt.extra[slot].slice {
                self.unfile_slot(slot);
                self.file_slot(slot);
            }
        }
    }

    /// Step by the slices of `map` from now: the faces filed by their owners' roots (laid
    /// afresh when the map is another).
    fn slice_by(&mut self, map: &crate::spread::SliceMap) {
        if self.rt.slicing.as_ref().is_some_and(|sl| sl.map == *map) {
            return;
        }
        self.rt.slicing = Some(Slicing { map: map.clone(), faces: vec![Vec::new(); map.count() as usize] });
        for x in &mut self.rt.extra {
            x.slice = NO_SLICE;
        }
        for s in 0..self.faces.len() {
            self.file_slot(s);
        }
    }

    #[cfg_attr(not(feature = "profile"), allow(dead_code))]
    /// Whether the slices' lists are a fresh filing's (as sets) and every slot knows its place
    /// (PLANT-SPREAD F, the oracle's `vine_slices` and tests).
    pub(crate) fn slicing_matches(&self) -> bool {
        let Some(sl) = &self.rt.slicing else { return true };
        let mut fresh: Vec<Vec<u32>> = vec![Vec::new(); sl.faces.len()];
        for (s, cf) in self.faces.iter().enumerate() {
            fresh[usize::from(self.owner_slice(&sl.map, cf.owner, cf.face))].push(s as u32);
        }
        sl.faces.iter().zip(&fresh).all(|(kept, want)| {
            let mut kept = kept.clone();
            kept.sort_unstable();
            kept == *want
        }) && sl.faces.iter().enumerate().all(|(k, list)| {
            list.iter().enumerate().all(|(p, &s)| {
                let x = &self.rt.extra[s as usize];
                usize::from(x.slice) == k && x.pos as usize == p
            })
        })
    }

    /// Step whole from now: no lists kept.
    fn unslice(&mut self) {
        self.rt.slicing = None;
        self.rt.stepping = None;
        self.rt.listed.clear();
    }

    /// The slots slice `k`'s vines own now, ascending.
    fn slice_slots(&self, k: u32) -> Vec<u32> {
        let mut out = self.rt.slicing.as_ref().and_then(|sl| sl.faces.get(k as usize)).cloned().unwrap_or_default();
        out.sort_unstable();
        out
    }

    /// The vines stepping now, ascending indices (every vine stepping whole).
    fn stepping_vines(&self) -> Vec<usize> {
        match &self.rt.stepping {
            Some((_, vines)) => vines.iter().map(|&v| v as usize).collect(),
            None => (0..self.vines.len()).collect(),
        }
    }

    /// Every slot `id` owns, ascending: its slice's list on a spread step, else a scan.
    fn slots_owned(&self, id: VineId) -> Vec<usize> {
        match &self.rt.slicing {
            Some(sl) => {
                let Some(vi) = vine_at(&self.vines, id) else { return Vec::new() };
                let r = self.vines[vi].root;
                let k = sl.map.slice_of(r.x, r.z) as usize;
                let mut out: Vec<usize> = sl.faces[k].iter().map(|&s| s as usize).filter(|&s| self.faces[s].owner == id).collect();
                out.sort_unstable();
                out
            }
            None => self.slots_of(id),
        }
    }

    /// **The slots a spread step moved** since the last call (PLANT-SPREAD F), for the change
    /// list: a face whose leaf, spur, nectar, beads or visits changed, and both slots of every
    /// cover and clearing, including slots whose faces now belong to a different bloom.
    /// Possibly repeated; a slot at or past [`Cover::face_count`] names a record gone.
    pub(crate) fn take_listed(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.rt.listed)
    }

    /// Breadth-first walk over the faces `owner` owns, from `start`, in visit order:
    /// `(slot, distance, parent)`. Marks visits with a fresh stamp.
    fn walk(
        &mut self,
        c: &WorldConfig,
        start: usize,
        owner: VineId,
        out: &mut Vec<(u32, u32, Option<Face>)>,
    ) {
        out.clear();
        self.rt.stamp = self.rt.stamp.wrapping_add(1);
        if self.rt.stamp == 0 {
            for e in &mut self.rt.extra {
                e.seen = 0;
            }
            self.rt.stamp = 1;
        }
        let stamp = self.rt.stamp;
        let mut nbuf = std::mem::take(&mut self.rt.nbuf);
        self.rt.extra[start].seen = stamp;
        out.push((start as u32, 0, None));
        let mut head = 0;
        while head < out.len() {
            let (slot, d, _) = out[head];
            head += 1;
            let here = self.faces[slot as usize].face;
            neighbours(c, here, &mut nbuf);
            for &n in &nbuf {
                if let Some(&ns) = self.rt.index.get(&n) {
                    let ns = ns as usize;
                    if self.faces[ns].owner == owner && self.rt.extra[ns].seen != stamp {
                        self.rt.extra[ns].seen = stamp;
                        out.push((ns as u32, d + 1, Some(here)));
                    }
                }
            }
        }
        self.rt.nbuf = nbuf;
    }

    /// Fresh path distances for vine `vi` from its root face: every face reached gets its
    /// distance and parent; the rest are left to the caller. Returns the walk.
    fn walk_vine(&mut self, c: &WorldConfig, vi: usize, out: &mut Vec<(u32, u32, Option<Face>)>) {
        out.clear();
        let v = self.vines[vi];
        let Some(start) = self.slot_of(v.root_face) else {
            return;
        };
        if self.faces[start].owner != v.id {
            return;
        }
        self.walk(c, start, v.id, out);
        for &(s, d, p) in out.iter() {
            let e = &mut self.rt.extra[s as usize];
            e.dist = d;
            e.parent = p;
        }
    }

    /// Every slot `id` owns (a scan: events only).
    fn slots_of(&self, id: VineId) -> Vec<usize> {
        (0..self.faces.len())
            .filter(|&s| self.faces[s].owner == id)
            .collect()
    }

    /// Reserve per covered face: the contest's score.
    fn score(&self, vi: usize) -> f64 {
        self.vines[vi].reserve / f64::from(self.rt.aux[vi].faces.max(1))
    }
}

/// The latticevine's numbers: [`crate::FloraConfig::latticevine`]. Every default is a
/// placeholder (`design/backlog.md` §1), authored on the 0.25 m reference voxel; only the
/// root box is rescaled on a finer grid ([`crate::FloraConfig::for_voxel_size`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VineConfig {
    /// Root box, as a stand's: voxels down from the support, and sideways.
    pub rooting_depth: u32,
    pub rooting_radius: u32,
    /// Water demand per unit of total leafiness, cubic metres per second, times the
    /// moisture ramp. Not capped: a thirsty vine can empty its box, and shares it with any
    /// stand there through the one split.
    pub transpiration_m3_per_s: f64,
    /// Income moisture ramp on the available-water scale: 0 at `wilt_water`,
    /// 1 at `full_water`.
    pub wilt_water: f64,
    pub full_water: f64,
    /// Dormancy: the root's available water below `dry_water` for `dry_spell_s` means
    /// dormancy; above `wet_water` (> `dry_water`) for `wet_spell_s` means regreening.
    pub dry_water: f64,
    pub wet_water: f64,
    pub dry_spell_s: f64,
    pub wet_spell_s: f64,
    /// How long the leaf fall takes once dormancy starts, seconds (a full face; a thinner
    /// one is bare sooner).
    pub leaf_fall_s: f64,
    /// Organic income per second of a face at light 1, leafiness 1, moisture 1, water met.
    pub assimilation: f64,
    /// Orientation factor of an underside ([`face_light`]); the sides are 1.
    pub underside_light: f64,
    /// Organic matter a face's leaves hold at leafiness 1.
    pub leaf_mass: f64,
    /// Organic matter in one face's runner (wood).
    pub runner_mass: f64,
    /// Leaf upkeep per second of a face at leafiness 1, organic units.
    pub leaf_upkeep: f64,
    /// Woody upkeep per second per covered face, paid dormant or not.
    pub wood_upkeep: f64,
    /// Leafiness per second a paid face regains.
    pub regrow_rate: f64,
    /// Reserve paid to cover one new face: its runner, the rest respired as construction.
    /// The new face also buys leaf up to `contest_threshold`, so it is born not contestable.
    pub spread_cost: f64,
    /// How often a vine tries to spread (and to root a sister), seconds.
    pub spread_check_s: f64,
    /// Reserve the parent hands a sister: the sister's starting reserve.
    pub sister_cost: f64,
    /// A sister roots only from a face at least this many faces from the parent's root
    /// along the cover, so a colony along a wall foot does not root at every face.
    pub sister_min_dist: u32,
    /// Leafiness below which a face is contestable.
    pub contest_threshold: f64,
    /// The slow check wheel's period for contestable faces, seconds.
    pub contest_check_s: f64,
    /// Reserve **per covered face** a vine needs before its spurs start a cycle.
    pub spur_reserve_min: f64,
    /// The flowering share of the reserve: spreading and sisters spend only what is above
    /// `spread_hold · spur_reserve_min` per covered face, so a growing vine still has the
    /// reserve to keep flowering. Leaf regrowth is not held back. 0 spends it all
    /// on spreading (the vine never flowers while it grows). At 2 the hold is about a
    /// minute of a lit face's income at the 3× pace, so the spread barely slows.
    pub spread_hold: f64,
    /// **The share of covered faces carrying a flower or a bead bunch at once**, over the
    /// long run (plants-flowering-vines 2026-10-03). Each face cycles on its own: a rest
    /// drawn at random (exponential, keyed by the face and the tick), then bud, flower,
    /// fruit and spent. The rest's mean is what makes this share:
    /// `(flower_s + fruit_s) / spur_share` is a face's mean cycle ([`VineConfig::spur_cycle_s`]),
    /// never shorter than the four phases back to back (1 or more: no rest at all). 0
    /// never flowers. FRUIT-BUNCH: with blooms on only a bloom's bunches cycle
    /// ([`VineConfig::bunch_square`]), each for its share of the bloom's faces, so this is the
    /// share of bunches in flower or fruit; a bloom's nectar and fruit are unchanged.
    pub spur_share: f64,
    /// Phase lengths, seconds.
    pub bud_s: f64,
    pub flower_s: f64,
    pub fruit_s: f64,
    pub spent_s: f64,
    /// **Nectar a covered face offers per second over the long run**, organic units per
    /// reference face: production per unit of vine area. A flower opens holding this rate
    /// times the mean cycle, so the long-run supply of a colony of `N` faces is
    /// `N · nectar_per_face_s` whatever [`VineConfig::spur_share`] is.
    pub nectar_per_face_s: f64,
    /// **The pigment its nectar carries** (BELLWING-PIGMENT, as
    /// [`crate::SpeciesConfig::nectar_pigment`]): none for the latticevine.
    #[serde(default)]
    pub nectar_pigment: Option<crate::Pigment>,
    /// **The strength of that pigment** (as [`crate::SpeciesConfig::nectar_pigment_strength`]):
    /// 0 is none.
    #[serde(default)]
    pub nectar_pigment_strength: f64,
    /// **Faces per bloom** (POLLINATION, Wrysk 2026-10-22: vine flowers open in clusters,
    /// "one bloom spans about 30 faces and one sip pollinates the cluster"; POLLINATION-2:
    /// about this many whatever the vines' coverage): the covered faces of one direction are
    /// cut into blooms of about this many ([`crate::bloom`], POLLINATION-3: a touching patch
    /// of them under twice this is one bloom, a bigger one is cut in halves while its halves
    /// are nearer this on a log scale; no wider than [`VineConfig::bloom_span_m`]).
    /// The faces of one bloom:
    ///
    /// - start their cycles together: a start drawn for the bloom, memoryless, at the rate a
    ///   lone face's rest would give ([`VineConfig::spur_rest_s`]), so the share in flower and
    ///   each face's long-run nectar and fruit are what they were;
    /// - pool their nectar (each face still opens with [`VineConfig::nectar_per_flower`], so
    ///   the pool is that times the faces in it, set by [`VineConfig::nectar_per_face_s`]): a
    ///   sip at any of them draws on all of them;
    /// - read as one flower to a flyer's light and smell;
    /// - are visited together: one pollinator's visit to any of them visits them all
    ///   ([`Flora::visit_face`]).
    ///
    /// 0 turns it off: every face flowers on its own, as before POLLINATION.
    pub faces_per_bloom: f64,
    /// **A bloom's widest span** (POLLINATION-2), metres: the side of the root cubes blooms
    /// are cut from (the largest power of two voxels within it), so thinly covered rock makes
    /// blooms no wider than this, holding fewer faces. At or below one voxel every face
    /// flowers on its own.
    pub bloom_span_m: f64,
    /// **The side of a bunch's square**, covered faces (FRUIT-BUNCH, Wrysk 2026-12-07: "lets
    /// do 3", fewer and bigger bunches; "if we cluster them more then animals wont have to move
    /// as much to eat them and can get bigger handfuls"): a bloom flowers and fruits only as
    /// bunches, about one in every square of this many faces a side of its wall (one face of
    /// each square, picked by a hash of the square: [`crate::bloom::bunch_spot`]), and on its
    /// least face when none of its faces is such a spot. Each bunch opens with the nectar and
    /// sets the fruit of its share of the bloom's faces (the bloom's faces over its bunches),
    /// so a bloom's production is what its faces made one by one. 0: one bunch a bloom. With
    /// blooms off ([`VineConfig::faces_per_bloom`] 0) every face is a bunch of its own.
    #[serde(default = "default_bunch_square")]
    pub bunch_square: u32,
    /// **A bite at a bunch, in ordinary bites** (FRUIT-BUNCH): an eater's mouthful from a vine
    /// bunch is this many times its ordinary bite of fruit (still no more than its gut has room
    /// for, nor than the bunch holds). 1: an ordinary bite.
    #[serde(default = "default_bunch_handful")]
    pub bunch_handful: f64,
    /// **Bead fruit a covered face sets per second over the long run**, organic units per
    /// reference face, the same way: a bunch sets holding this rate times the mean cycle —
    /// when its flower was pollinated; an unvisited flower sets `pollination_floor` of it.
    pub fruit_per_face_s: f64,
    /// **What a unit of bead fruit costs the vine**, units of reserve (FLOWER-FRUIT, Wrysk
    /// 2026-10-09, about 2–3): the unit beyond the fruit is respired, its energy as heat.
    /// 1: fruit at par.
    pub fruit_cost: f64,
    /// **The pollination floor**: the share of a full bunch a flower no pollinator visited
    /// sets ([`Flora::visit_face`]). 1: visits change nothing.
    pub pollination_floor: f64,
    /// **The visit-to-fruit rule**: visits to a flower that set a full bunch; `v` visits set
    /// `floor + (1 − floor) · min(1, v / pollination_visits)` of it.
    pub pollination_visits: f64,
    /// **FRUIT-RAIN: a bunch sets only on watered roots** (Wrysk 2026-12-10, card 20261210-w8bbb
    /// A): when a flower closes, each vine paying for the bunch sets its part scaled by a ramp
    /// over its own water ([`Vine::water`], the read its dormancy takes: the mean over its faces
    /// of the root box's or the wall's available water, whichever is wetter; 0 at the wilting
    /// point, 1 at field capacity): nothing at or below `fruit_dry_water`, all at or above
    /// `fruit_wet_water`, linear between. What it does not set stays in its reserve; beads
    /// already set are untouched. Both 0: water never limits the set. The defaults are the
    /// stands' ([`crate::SpeciesConfig::fruit_dry_water`]).
    pub fruit_dry_water: f64,
    pub fruit_wet_water: f64,
    /// Energy per unit of organic matter in the vine's tissue.
    pub energy_density: f64,
    /// **Mineral per unit of the vine's tissue** (the minimal gut's repair 3 item 2): the
    /// vine draws soluble mineral from its root's site up to this fraction of its tissue
    /// (reserve, leaf and runners), and its leaf, nectar and fruit carry this fraction of
    /// their organic matter out of that store, never more than it holds. 0.01, the
    /// bloomcrown's nectar fraction.
    #[serde(default = "default_vine_mineral_fraction")]
    pub mineral_fraction: f64,
    /// Founder vines [`Flora::seed_vine_founders`] roots on a fresh world: the **floor**
    /// under the area count `founders_per_m2` ([`VineConfig::founder_count`]).
    pub founders: u32,
    /// Founder vines per square metre of world floor (`width · depth · voxel_m²`); the
    /// count is `max(founders, round(founders_per_m2 · area))`. 0.0625 gives the 192 m²
    /// desktop terrarium 12.
    pub founders_per_m2: f64,
    /// Each founder's starting reserve.
    pub founder_reserve: f64,
    /// The fewest voxels between two founders' roots (straight-line distance, the `x`
    /// axis wrapped). A count of voxels, **not** rescaled with the voxel size.
    pub founder_spacing: u32,
    /// Metres of floor (the horizontal distance, `x` wrapped, `z`; height ignored) the
    /// founders keep between their roots while the walls allow it, so the tallest walls
    /// of **different** structures get one each rather than one tall structure taking
    /// them all. When too few spread-apart walls remain, the rest root at
    /// `founder_spacing`, so the count holds. 0 turns it off. 3 m gives the 32 m-wide
    /// desktop terrarium room for about ten.
    pub founder_spread_m: f64,
    /// **A banked vine seed's dormancy** (roster mechanics fix 3), seconds: latticevine
    /// seed voided from a gut ([`crate::Flora::deposit_vine_seeds`]) older than this at
    /// its site's bank check falls to the litter. A stand seed's `seed_max_age_s`; 8 h.
    pub seed_max_age_s: f64,
    /// **The rock-seep drinker** (VINE-SEEP, `design/groundcover-field-plan-2026-10-18.md`
    /// §6.3 V3; on by default since ROCK-FOUNDING, Wrysk 2026-10-19: "found rock drier
    /// first, then switch it on", so walls start wet only where the table, the rain or the
    /// spring wet them: `cubarium_voxel::hydrate::RockFounding`). On, every covered face also
    /// drinks from the pore water of the solid cell it clings to (its column's soil/rock
    /// bucket at that row, the aquifer where the row is under the water table), beside the
    /// root box, which stays one source. A face's demand is `transpiration_m3_per_s ·
    /// leafiness · max(μ_root, μ_wall)`, the two ramps on the available-water scale of each
    /// source's own material; it is split between the root box and the wall cell in
    /// proportion to `μ_root : μ_wall`. Income's ramp is the per-face ramp, light-weighted;
    /// the vine's `water` (dormancy) is the mean over its faces of `max(root, min(wall, 1))`.
    /// Off, or on with every wall dry, the vine drinks exactly as before. No new numbers:
    /// the ramps and spells are the ones above.
    pub seep_drinker: bool,
}

impl VineConfig {
    /// **Derive a [`VineConfig`] from master [`cubarium_voxel::weather::EcologyClocks`]**
    /// (ECO-C4a derivation layer): recomputes face assimilation, leaf upkeep, regrowth,
    /// nectar, and fruit rates from `clocks`, keeping wall-water transpiration and physical
    /// face masses untouched.
    pub fn derived(clocks: cubarium_voxel::weather::EcologyClocks) -> VineConfig {
        let mut vc = VineConfig {
            rooting_depth: 2,
            rooting_radius: 1,
            transpiration_m3_per_s: 6e-8,
            wilt_water: 0.1,
            full_water: 0.5,
            dry_water: 0.15,
            wet_water: 0.4,
            dry_spell_s: 600.0,
            wet_spell_s: 300.0,
            leaf_fall_s: 60.0,
            assimilation: 0.0,
            underside_light: 0.15,
            leaf_mass: 0.00625,
            runner_mass: 0.0025,
            leaf_upkeep: 0.0,
            wood_upkeep: 2.5e-7,
            regrow_rate: 0.0,
            spread_cost: 0.00625,
            spread_check_s: 5.0,
            sister_cost: 0.0125,
            sister_min_dist: 4,
            contest_threshold: 0.2,
            contest_check_s: 30.0,
            spur_reserve_min: 0.000625,
            spread_hold: 2.0,
            // A tenth of a colony's faces in flower or fruit at once (a third of them in
            // flower): with the phases below a face's mean cycle is an hour, so a face
            // flowers about twice a world day (7,200 s), each time at a random moment.
            spur_share: 0.1,
            bud_s: 60.0,
            flower_s: 120.0,
            fruit_s: 240.0,
            spent_s: 60.0,
            nectar_per_face_s: 0.0,
            // BELLWING-PIGMENT (Wrysk 2026-12-05): vine nectar carries no pigment.
            nectar_pigment: None,
            nectar_pigment_strength: 0.0,
            // POLLINATION (Wrysk 2026-10-22): "one bloom spans about 30 faces" — his number.
            faces_per_bloom: 30.0,
            // POLLINATION-2: a plausible start, untuned: 16 voxels on the wide world's
            // 0.125 m grid, 8 on the 0.25 m reference; a fully covered flat wall cut to ~30
            // needs 5–6 voxels a side, the census's thin cover (~7 faces in 6 × 6) ~13.
            bloom_span_m: 2.0,
            // FRUIT-BUNCH (Wrysk 2026-12-07, the picture they chose): one bunch in a 4 × 4 square.
            bunch_square: default_bunch_square(),
            bunch_handful: default_bunch_handful(),
            fruit_per_face_s: 0.0,
            // FLOWER-FRUIT (Wrysk 2026-10-09), plausible starts, untuned: the lanternberry's
            // cost and floor; a vine flower is one flower, so one visit pollinates it.
            fruit_cost: 2.5,
            pollination_floor: 0.1,
            pollination_visits: 1.0,
            fruit_dry_water: crate::default_fruit_dry_water(),
            fruit_wet_water: crate::default_fruit_wet_water(),
            energy_density: 1.0,
            mineral_fraction: 0.025,
            founders: 6,
            founders_per_m2: 0.0625,
            founder_reserve: 0.0125,
            founder_spacing: 8,
            founder_spread_m: 3.0,
            seed_max_age_s: 28_800.0,
            seep_drinker: true,
        };
        crate::derive::apply_vine_rates(&mut vc, clocks);
        vc
    }
}

impl Default for VineConfig {
    /// The reference defaults on the 0.25 m voxel (0.0625 m² face), with assimilation,
    /// upkeep, regrowth, nectar, and fruit rates derived via [`VineConfig::derived`] from
    /// [`cubarium_voxel::weather::EcologyClocks::DEFAULT`].
    fn default() -> VineConfig {
        VineConfig::derived(cubarium_voxel::weather::EcologyClocks::DEFAULT)
    }
}

impl VineConfig {
    /// **A face's mean spur cycle**, seconds: `(flower_s + fruit_s) / spur_share`, never
    /// shorter than the four phases back to back. Infinite when `spur_share` is not
    /// positive (no face ever flowers).
    pub fn spur_cycle_s(&self) -> f64 {
        let phases = self.bud_s + self.flower_s + self.fruit_s + self.spent_s;
        if !(self.spur_share > 0.0) {
            return f64::INFINITY;
        }
        ((self.flower_s + self.fruit_s) / self.spur_share).max(phases)
    }

    /// The mean rest between one face's cycles, seconds: the mean cycle less its phases.
    pub fn spur_rest_s(&self) -> f64 {
        let phases = self.bud_s + self.flower_s + self.fruit_s + self.spent_s;
        (self.spur_cycle_s() - phases).max(0.0)
    }

    /// The nectar a flower opens with: [`VineConfig::nectar_per_face_s`] times the mean
    /// cycle (0 when no face flowers).
    pub fn nectar_per_flower(&self) -> f64 {
        let t = self.spur_cycle_s();
        if t.is_finite() { (self.nectar_per_face_s * t).max(0.0) } else { 0.0 }
    }

    /// **How blooms are cut** on a grid of `voxel_m` cells ([`VineConfig::faces_per_bloom`],
    /// [`VineConfig::bloom_span_m`]): the target and the root cube's side, the largest power
    /// of two voxels within the span (off at one voxel or a target of 0).
    pub fn bloom_shape(&self, voxel_m: f64) -> crate::BloomShape {
        let span = if self.bloom_span_m > 0.0 && voxel_m > 0.0 && self.bloom_span_m.is_finite() {
            (self.bloom_span_m / voxel_m).round().clamp(1.0, f64::from(1u32 << 15))
        } else {
            1.0
        };
        let root = 1u32 << (31 - (span as u32).leading_zeros());
        let target = if self.faces_per_bloom.is_finite() { self.faces_per_bloom.max(0.0) } else { 0.0 };
        if target > 0.0 && root > 1 { crate::BloomShape { target, root, bunch: self.bunch_square } } else { crate::BloomShape::OFF }
    }

    /// The fruit a bead bunch sets with: [`VineConfig::fruit_per_face_s`] times the mean
    /// cycle (0 when no face flowers).
    pub fn fruit_per_bunch(&self) -> f64 {
        let t = self.spur_cycle_s();
        if t.is_finite() { (self.fruit_per_face_s * t).max(0.0) } else { 0.0 }
    }

    /// How many founders a world of `area_m2` of floor gets:
    /// `max(founders, round(founders_per_m2 · area_m2))`.
    pub fn founder_count(&self, area_m2: f64) -> usize {
        let by_area = (self.founders_per_m2 * area_m2).round();
        let by_area = if by_area.is_finite() && by_area > 0.0 { by_area as usize } else { 0 };
        by_area.max(self.founders as usize)
    }
}


/// The site a face's litter lands on: the first solid under its front voxel, which is a
/// support face by construction; `fallback` when there is none.
/// FRUIT-BUNCH: one bunch in a square of 4 × 4 faces (the layout Wrysk chose, 2026-12-07).
fn default_bunch_square() -> u32 {
    4
}

/// FRUIT-BUNCH, a plausible start, untuned: a handful is a few mouthfuls.
fn default_bunch_handful() -> f64 {
    3.0
}

fn default_vine_mineral_fraction() -> f64 {
    VineConfig::default().mineral_fraction
}

fn litter_site(view: &VoxelView<'_>, f: Face, fallback: Site) -> Site {
    if let Some((x, y, z)) = front_in(view.config, f) {
        for yy in (0..y).rev() {
            if view.material_at(x as i64, yy, z).is_solid() {
                return Site { x, y: yy, z };
            }
        }
    }
    fallback
}

/// Where a covered face that stopped being eligible drops its leaf, runner, nectar and fruit
/// (VINE-LITTER): down the column of the air voxel in front of it, as a starving vine's
/// dropped runner's do ([`litter_site`]), else at its vine's root. Its matter stays in the
/// world as litter: a dead vine's leaves and stems fall to the ground.
fn lost_face_litter(vines: &[Vine], view: &VoxelView<'_>, cf: &CoveredFace) -> Site {
    let f = cf.face;
    let root = vine_at(vines, cf.owner).map_or(Site { x: f.x, y: f.y, z: f.z }, |vi| vines[vi].root);
    litter_site(view, f, root)
}

/// Book `organic` of vine tissue into the litter at `site`, through the one litter rule.
fn deposit_litter(
    config: &FloraConfig,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    site: Site,
    organic: f64,
) {
    if !(organic > 0.0) {
        return;
    }
    let e = config.latticevine.energy_density;
    let gi = step::provisioned_slot(config, ground, site, ledger);
    step::add_litter_cap(
        config.litter_energy_cap,
        &mut ground[gi],
        organic,
        0.0,
        e * organic,
        ledger,
    );
    ledger.vine_litter += organic;
}

/// Deposit a batch of `(site, organic)` litter, summed per site, in site order.
fn flush_litter(
    config: &FloraConfig,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    litter: &mut Vec<(Site, f64)>,
) {
    if litter.is_empty() {
        return;
    }
    litter.sort_by_key(|e| e.0);
    let mut sums: Vec<(Site, f64)> = Vec::new();
    let mut i = 0;
    while i < litter.len() {
        let site = litter[i].0;
        let mut sum = 0.0;
        while i < litter.len() && litter[i].0 == site {
            sum += litter[i].1;
            i += 1;
        }
        sums.push((site, sum));
    }
    provision_sites(config, ground, ledger, sums.iter().filter(|(_, sum)| *sum > 0.0).map(|(site, _)| *site));
    for (site, sum) in sums {
        deposit_litter(config, ground, ledger, site, sum);
    }
    litter.clear();
}

/// **The ground slots a batch of deposits will open, opened in one pass** (TICK-TAIL): `sites`
/// ascending, each opened as [`step::provisioned_slot`] opens one (its `initial_mineral` booked
/// in site order), without its mark, which the deposit makes. A dying vine's litter falls on
/// sites the ground has no slot for, and each slot opened one at a time shifted the whole
/// sorted ground (World 5: tens of milliseconds on one tick); the deposits that follow then
/// find every slot and change it as they did, and the ground ends the same.
fn provision_sites(config: &FloraConfig, ground: &mut Vec<Ground>, ledger: &mut FloraLedger, sites: impl Iterator<Item = Site>) {
    let missing: Vec<Site> = sites.filter(|s| ground.binary_search_by_key(s, |g| g.site).is_err()).collect();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::spot::count("litter.new_slots", missing.len() as u64);
    if missing.len() < 2 {
        return;
    }
    debug_assert!(missing.windows(2).all(|w| w[0] < w[1]), "the sites come ascending and once each");
    let mut fresh: Vec<Ground> = Vec::with_capacity(missing.len());
    for &s in &missing {
        ledger.seeded_mineral_in += config.initial_mineral;
        fresh.push(Ground::new(s, config.initial_mineral));
    }
    // Merged in place from the back: the ground grows by the new slots, and each old slot past
    // the first new one moves once (an insert at a time moved it once per new slot before it).
    let n = ground.len();
    ground.resize_with(n + fresh.len(), || Ground::new(Site { x: 0, y: 0, z: 0 }, 0.0));
    let (mut old, mut at) = (n, ground.len());
    while let Some(last) = fresh.last() {
        at -= 1;
        if old > 0 && ground[old - 1].site > last.site {
            ground.swap(old - 1, at);
            old -= 1;
        } else {
            ground[at] = fresh.pop().expect("a new slot");
        }
    }
    debug_assert!(ground.windows(2).all(|w| w[0].site < w[1].site), "the ground stays sorted");
}

fn book_removed(ledger: &mut FloraLedger, e: f64, organic: f64) {
    ledger.removed_organic_out += organic;
    ledger.removed_energy_out += e * organic;
}

fn book_respired(ledger: &mut FloraLedger, e: f64, organic: f64) {
    ledger.respired_out += organic;
    ledger.heat_out += e * organic;
}

// ------------------------------------------------------------------ the tick

/// The prep's slope half of a covered face's eligibility check ([`soil_cannot_hold`]):
/// the face's kept verdict, else one a spread check kept for it, else read now; kept on the
/// face either way.
fn steep_kept(x: &mut FaceExtra, kept: &FxHashMap<Face, bool>, view: &VoxelView<'_>, f: Face) -> bool {
    if x.steep == STEEP_UNREAD {
        let steep = f.dir.is_underside() || kept.get(&f).copied().unwrap_or_else(|| soil_cannot_hold(view, f));
        x.steep = steep_code(steep);
    }
    x.steep == STEEP_YES
}

/// Before the drink: terrain removals, lights, and each vine's leaf and light totals.
pub(crate) fn prep(flora: &mut Flora, world: &World) {
    let Flora {
        config,
        cover,
        ground,
        ledger,
        sky,
        ..
    } = flora;
    let cover: &mut Cover = cover;
    cover.ensure_built(config.vine_bloom_shape());
    cover.unslice();
    if cover.faces.is_empty() && cover.vines.is_empty() {
        return;
    }
    let view = world.view();
    let c = view.config;
    let vc = &config.latticevine;
    let e = vc.energy_density;
    cover.refresh_slopes(&view);

    if cover.rt.light_version != Some(view.terrain_version) {
        cubarium_voxel::voxel_reader!(VineLight, whole);
        for x in &mut cover.rt.extra {
            x.light = f64::NAN;
            x.litter = None;
        }
        cover.rt.light_version = Some(view.terrain_version);
    }

    // A vine whose root support is gone (or built over) dies whole: its tissue is booked
    // out with the terrain that took it, as a stand's is.
    let mut vi = 0;
    while vi < cover.vines.len() {
        let v = cover.vines[vi];
        if view.is_support(v.root.x as i64, v.root.y, v.root.z)
            && !view.material_at(v.root.x as i64, v.root.y, v.root.z).is_built()
        {
            vi += 1;
            continue;
        }
        for s in cover.slots_of(v.id).into_iter().rev() {
            let cf = cover.remove_slot(s);
            book_removed(ledger, e, cf.organic(vc));
            ledger.vine_faces_lost += 1;
        }
        book_removed(ledger, e, v.reserve);
        ledger.removed_mineral_out += v.mineral;
        cover.remove_vine(vi);
        ledger.vine_deaths += 1;
    }

    // Faces that stopped being eligible fall as litter ([`lost_face_litter`]); then the totals.
    cover.rt.dirty.sort_unstable();
    cover.rt.dirty.dedup();
    let mut need_light: Vec<u32> = Vec::new();
    let mut litter: Vec<(Site, f64)> = Vec::new();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add_fine(cubarium_voxel::profile::Count::VineEligible, cover.faces.len() as u64);
    let mut s = 0;
    while s < cover.faces.len() {
        let f = cover.faces[s].face;
        let x = &mut cover.rt.extra[s];
        if x.voxel == UNRESOLVED {
            x.voxel = if f.x < c.width && f.y < c.height && f.z < c.depth {
                c.index(f.x as i64, f.y, f.z) as u32
            } else {
                UNRESOLVED - 1
            };
            x.front =
                front_in(c, f).map_or(UNRESOLVED - 1, |(a, b, d)| c.index(a as i64, b, d) as u32);
        }
        let ok = x.voxel < UNRESOLVED - 1
            && x.front < UNRESOLVED - 1
            && view.material[x.voxel as usize].is_solid()
            && !view.material[x.voxel as usize].is_built()
            && view.material[x.front as usize] == Material::Air
            && view.free[x.front as usize] < view.config.standing_support_fill
            && steep_kept(x, &cover.rt.steep, &view, f);
        if !ok {
            let site = lost_face_litter(&cover.vines, &view, &cover.faces[s]);
            let cf = cover.remove_slot(s);
            litter.push((site, cf.organic(vc)));
            ledger.vine_faces_lost += 1;
            continue;
        }
        if x.light.is_nan() {
            need_light.push(s as u32);
        }
        s += 1;
    }
    flush_litter(config, ground, ledger, &mut litter);
    cover.rt.dirty.sort_unstable();
    cover.rt.dirty.dedup();

    if !need_light.is_empty() {
        // The layer's sky cache, keyed by the support face under the front voxel: the sky
        // of the front voxel's floor. Missing keys are read and merged in one sort.
        let key = |f: Face| {
            front_in(c, f).and_then(|(x, y, z)| (y >= 1).then_some(Site { x, y: y - 1, z }))
        };
        let mut missing: Vec<Site> = need_light
            .iter()
            .filter_map(|&s| key(cover.faces[s as usize].face))
            .filter(|k| sky.binary_search_by_key(k, |e| e.0).is_err())
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if !missing.is_empty() {
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::add(
                cubarium_voxel::profile::Count::SkyRays,
                missing.len() as u64,
            );
            sky.extend(
                missing
                    .iter()
                    .map(|&k| (k, view.sky_visibility(k.x as i64, k.y, k.z))),
            );
            sky.sort_by_key(|e| e.0);
        }
        for &s in &need_light {
            let f = cover.faces[s as usize].face;
            let sv = key(f).map_or(0.0, |k| step::sky_at(sky, &view, k));
            cover.rt.extra[s as usize].light = face_light(vc, f.dir, sv);
        }
    }

    for a in &mut cover.rt.aux {
        a.leaf = 0.0;
        a.light_leaf = 0.0;
    }
    let any_dirty = !cover.rt.dirty.is_empty();
    for s in 0..cover.faces.len() {
        let cf = &cover.faces[s];
        let x = &mut cover.rt.extra[s];
        x.green0 = cf.leafiness > 0.0;
        if any_dirty && cover.rt.dirty.binary_search(&cf.owner).is_ok() {
            x.dist = FAR;
            x.parent = None;
        }
        if let Some(vi) = vine_at(&cover.vines, cf.owner) {
            let a = &mut cover.rt.aux[vi];
            a.leaf += cf.leafiness;
            a.light_leaf += x.light * cf.leafiness;
        }
    }
    if any_dirty {
        let dirty = std::mem::take(&mut cover.rt.dirty);
        let mut walk = Vec::new();
        for id in dirty {
            if let Some(vi) = vine_at(&cover.vines, id) {
                cover.walk_vine(c, vi, &mut walk);
            }
        }
    }
}

/// **[`prep`] for one slice of a spread step** (PLANT-SPREAD F, vines by root): the vines
/// whose root's column steps with slice `k` of `map`, and their faces, wherever those lie.
/// The same work in the same order as [`prep`], over them alone: a root support gone, faces
/// no longer eligible, the lights still to read, and the leaf and light totals; then the
/// fresh walks of those of them a contest, a dropped runner or a sister left to walk again.
/// Every other vine is as its own slice's last step left it.
pub(crate) fn prep_slice(flora: &mut Flora, world: &World, map: &crate::spread::SliceMap, k: u32, threads: usize) {
    let Flora {
        config,
        cover,
        ground,
        ledger,
        sky,
        ..
    } = flora;
    let cover: &mut Cover = cover;
    cubarium_voxel::voxel_seq!(sp, "cover.prep.build");
    cover.ensure_built(config.vine_bloom_shape());
    cover.slice_by(map);
    cover.rt.stepping = Some((k, Vec::new()));
    if cover.faces.is_empty() && cover.vines.is_empty() {
        return;
    }
    let view = world.view();
    let c = view.config;
    let vc = &config.latticevine;
    let e = vc.energy_density;
    let mine_vine = |v: &Vine| map.slice_of(v.root.x, v.root.z) == k;
    cover.refresh_slopes(&view);

    if cover.rt.light_version != Some(view.terrain_version) {
        cubarium_voxel::voxel_reader!(VineLight, whole);
        for x in &mut cover.rt.extra {
            x.light = f64::NAN;
            x.litter = None;
        }
        cover.rt.light_version = Some(view.terrain_version);
    }

    cubarium_voxel::voxel_seq_next!(sp, "cover.prep.roots");
    // A vine whose root support is gone (or built over) dies whole. PAR-START: which of
    // the slice's vines those are is read on the compute pool (a vine's verdict is its
    // root's alone), and they go in index order, as the one loop took them; the slice's
    // stepping vines are the rest, renumbered past the ones gone.
    let verdicts = step::for_chunks_floor(cover.vines.len(), threads, PREP_VINE_CHUNK, &mut Vec::new(), || (), |r, _| {
        let mut out = (Vec::new(), Vec::new());
        for vi in r {
            let v = &cover.vines[vi];
            if !mine_vine(v) {
                continue;
            }
            out.0.push(vi as u32);
            if !(view.is_support(v.root.x as i64, v.root.y, v.root.z)
                && !view.material_at(v.root.x as i64, v.root.y, v.root.z).is_built())
            {
                out.1.push(vi as u32);
            }
        }
        out
    });
    let (mut stepping, mut dying): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    for (m, d) in verdicts {
        stepping.extend(m);
        dying.extend(d);
    }
    for (gone, &at) in dying.iter().enumerate() {
        let vi = at as usize - gone;
        let v = cover.vines[vi];
        for s in cover.slots_owned(v.id).into_iter().rev() {
            let cf = cover.remove_slot(s);
            book_removed(ledger, e, cf.organic(vc));
            ledger.vine_faces_lost += 1;
        }
        book_removed(ledger, e, v.reserve);
        ledger.removed_mineral_out += v.mineral;
        cover.remove_vine(vi);
        ledger.vine_deaths += 1;
    }
    // The stepping vines' indices once the dead are gone (each dead vine is one of them).
    if !dying.is_empty() {
        let mut gone = 0;
        stepping.retain_mut(|vi| {
            if dying.get(gone) == Some(vi) {
                gone += 1;
                return false;
            }
            *vi -= gone as u32;
            true
        });
    }

    cubarium_voxel::voxel_seq_next!(sp, "cover.prep.eligible");
    // Faces that stopped being eligible fall as litter (highest slot first, so no slot
    // still to clear moves). PAR-START: each face resolved and read on the compute pool,
    // the slice's slots in contiguous runs, each run writing only its own faces.
    let slots = cover.slice_slots(k);
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::add_fine(cubarium_voxel::profile::Count::VineEligible, slots.len() as u64);
    let gone: Vec<usize> = {
        let Cover { faces, rt, .. } = &mut *cover;
        let Runtime { extra, steep, .. } = rt;
        let steep = &*steep;
        for_slots(&slots, extra, threads, |s, x| {
            let f = faces[s].face;
            if x.voxel == UNRESOLVED {
                x.voxel = if f.x < c.width && f.y < c.height && f.z < c.depth {
                    c.index(f.x as i64, f.y, f.z) as u32
                } else {
                    UNRESOLVED - 1
                };
                x.front =
                    front_in(c, f).map_or(UNRESOLVED - 1, |(a, b, d)| c.index(a as i64, b, d) as u32);
            }
            let ok = x.voxel < UNRESOLVED - 1
                && x.front < UNRESOLVED - 1
                && view.material[x.voxel as usize].is_solid()
                && !view.material[x.voxel as usize].is_built()
                && view.material[x.front as usize] == Material::Air
                && view.free[x.front as usize] < view.config.standing_support_fill
                && steep_kept(x, steep, &view, f);
            (!ok).then_some(s)
        })
        .into_iter()
        .flatten()
        .collect()
    };
    let mut litter: Vec<(Site, f64)> = Vec::new();
    for &s in gone.iter().rev() {
        let site = lost_face_litter(&cover.vines, &view, &cover.faces[s]);
        let cf = cover.remove_slot(s);
        litter.push((site, cf.organic(vc)));
        ledger.vine_faces_lost += 1;
    }
    flush_litter(config, ground, ledger, &mut litter);
    cubarium_voxel::voxel_seq_next!(sp, "cover.prep.stepping");
    let mine = cover.slice_slots(k);

    cubarium_voxel::voxel_seq_next!(sp, "cover.prep.light");
    let need_light: Vec<u32> = {
        let extra = &cover.rt.extra;
        step::for_chunks_floor(mine.len(), threads, PREP_FACE_CHUNK, &mut Vec::new(), || (), |r, _| {
            mine[r].iter().copied().filter(|&s| extra[s as usize].light.is_nan()).collect::<Vec<u32>>()
        })
        .concat()
    };
    if !need_light.is_empty() {
        let key = |f: Face| {
            front_in(c, f).and_then(|(x, y, z)| (y >= 1).then_some(Site { x, y: y - 1, z }))
        };
        let mut missing: Vec<Site> = need_light
            .iter()
            .filter_map(|&s| key(cover.faces[s as usize].face))
            .filter(|k| sky.binary_search_by_key(k, |e| e.0).is_err())
            .collect();
        missing.sort_unstable();
        missing.dedup();
        if !missing.is_empty() {
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::add(
                cubarium_voxel::profile::Count::SkyRays,
                missing.len() as u64,
            );
            let fresh: Vec<(Site, f64)> = missing.iter().map(|&k| (k, view.sky_visibility(k.x as i64, k.y, k.z))).collect();
            step::merge_sky(sky, &fresh);
        }
        for &s in &need_light {
            let f = cover.faces[s as usize].face;
            let sv = key(f).map_or(0.0, |k| step::sky_at(sky, &view, k));
            cover.rt.extra[s as usize].light = face_light(vc, f.dir, sv);
        }
    }

    cubarium_voxel::voxel_seq_next!(sp, "cover.prep.totals");
    // The walks this slice's vines are owed; every other vine keeps its own for its slice.
    cover.rt.dirty.sort_unstable();
    cover.rt.dirty.dedup();
    let (walk_now, later): (Vec<VineId>, Vec<VineId>) = std::mem::take(&mut cover.rt.dirty)
        .into_iter()
        .filter(|&id| vine_at(&cover.vines, id).is_some())
        .partition(|&id| vine_at(&cover.vines, id).is_some_and(|vi| mine_vine(&cover.vines[vi])));
    cover.rt.dirty = later;
    for &vi in &stepping {
        let a = &mut cover.rt.aux[vi as usize];
        a.leaf = 0.0;
        a.light_leaf = 0.0;
    }
    let any_dirty = !walk_now.is_empty();
    // PAR-START: each face's regreening gate and walk reset written, and its vine found, on
    // the compute pool; the vines' leaf and light sums added here in slot order.
    let leaves = {
        let Cover { faces, vines, rt, .. } = &mut *cover;
        for_slots(&mine, &mut rt.extra, threads, |s, x| {
            let cf = &faces[s];
            x.green0 = cf.leafiness > 0.0;
            if any_dirty && walk_now.binary_search(&cf.owner).is_ok() {
                x.dist = FAR;
                x.parent = None;
            }
            vine_at(vines, cf.owner).map(|vi| (vi as u32, cf.leafiness, x.light))
        })
    };
    for (vi, leafiness, light) in leaves.into_iter().flatten() {
        let a = &mut cover.rt.aux[vi as usize];
        a.leaf += leafiness;
        a.light_leaf += light * leafiness;
    }
    cubarium_voxel::voxel_seq_next!(sp, "cover.prep.walks");
    let mut walk = Vec::new();
    for id in walk_now {
        if let Some(vi) = vine_at(&cover.vines, id) {
            cover.walk_vine(c, vi, &mut walk);
        }
    }
    cover.rt.stepping = Some((k, stepping));
}

/// The drink's read for the vines: each root box's mean available water and moisture
/// ramp, the vine's demand, and that demand shared over the box's cells as
/// `(voxel, vine index, want)` in vine order. With [`VineConfig::seep_drinker`] on, the
/// faces' wall-cell wants follow every root box's ([`seep_wants`]). Returns where the
/// faces' wants begin in `wants` (its length when there are none), which the credit and
/// the debit pass back as `seep`.
pub(crate) fn drink_wants(
    flora: &mut Flora,
    view: &VoxelView<'_>,
    box_: &mut Vec<usize>,
    drinkable: &mut Vec<f64>,
    wants: &mut Vec<(u32, u32, f64)>,
    time: step::BodyTime,
    threads: usize,
) -> usize {
    wants.clear();
    let Flora { config, cover, .. } = flora;
    let vc = &config.latticevine;
    // The air's cut on every demand (VPD-TRANSPIRE). The vine's income reads the share of
    // this cut demand met, so humid air is no drought.
    let air = config.transpiration_scale_of(view);
    if vc.seep_drinker {
        return seep_wants(cover, vc, view, box_, drinkable, wants, air, time, threads);
    }
    // PLANT-SPREAD F: on a spread step, the slice's vines ([`prep_slice`]).
    for vi in cover.stepping_vines() {
        // A stand's root box and read. The vine has no aeration rule, so no cell counts
        // as saturated.
        let (water, band, _) = step::read_root_box(
            view,
            cover.vines[vi].root,
            vc.rooting_depth,
            vc.rooting_radius,
            f64::INFINITY,
            box_,
            drinkable,
        );
        let avail = if band > 0.0 { water / band } else { 0.0 };
        let mu = step::ramp(avail, vc.wilt_water, vc.full_water);
        let dt = time.dt(cover.vines[vi].last_step_tick);
        let a = &mut cover.rt.aux[vi];
        let demand = (vc.transpiration_m3_per_s * a.leaf * mu * air * dt).max(0.0);
        a.mu = mu;
        a.demand = demand;
        a.drank = 0.0;
        cover.vines[vi].water = avail;
        step::share_over_box(demand, box_, drinkable, |v, share| {
            wants.push((v as u32, vi as u32, share));
        });
    }
    wants.len()
}

/// [`drink_wants`] for the rock-seep drinker ([`VineConfig::seep_drinker`]).
///
/// - **Sources.** The root box, read as a stand's, is one source; each covered face's wall
///   cell (the solid voxel it clings to) is another: [`VoxelView::pore`] there, which is
///   its column's bucket at that row, or full under the water table (a withdrawal there
///   comes out of the aquifer). Each source's available water is on its own material's
///   scale ([`step::available_water`]), so a rock wall at its field capacity reads 1 like a
///   drained soil box.
/// - **A face's demand** is `transpiration · leafiness · max(μ_root, μ_wall)` (a face is
///   fed by the better of its stem and its clinging roots), split `μ_root : μ_wall`
///   between the root box (summed per vine and shared over the box as before) and its wall
///   cell (one want on that voxel). A face on a dry wall draws nothing from it.
/// - **Shared cells.** Faces of one or several vines on one wall voxel, and stands or
///   other vines on a root-box cell, all join the drink's one per-voxel split: each voxel
///   gives at most what it holds above its wilting point, shared proportional to demand.
///   Distinct rows of one bucket are distinct voxels of it, each bounded by the bucket's
///   fill, so their sum never exceeds the bucket; the withdrawal debits the bucket (or
///   the aquifer) itself.
/// - **Income's ramp** is the per-face `max(μ_root, μ_wall)` weighted by `light ·
///   leafiness`, so income is the sum over faces; **the vine's `water`** (what dormancy
///   reads) is the mean over all its faces, leafy or bare, of `max(root, min(wall, 1))`:
///   a vine on a wet cliff stays awake on a dry foot, one on a dry wall over a dry foot
///   goes dormant, and a saturated face counts as field capacity so a few seeping faces do
///   not outvote a dry cover. A vine with no faces reads its root.
///
/// PLANT-THREADS: the root boxes are read by chunks of vines and the faces' walls by chunks
/// of faces, each a read of the world and of its own vine or face alone; what a face adds to
/// its vine's sums is then added in face order on one thread, as the one loop added it.
#[allow(clippy::too_many_arguments)]
fn seep_wants(
    cover: &mut Cover,
    vc: &VineConfig,
    view: &VoxelView<'_>,
    box_: &mut Vec<usize>,
    drinkable: &mut Vec<f64>,
    wants: &mut Vec<(u32, u32, f64)>,
    air: f64,
    time: step::BodyTime,
    threads: usize,
) -> usize {
    #[cfg(test)]
    if step::serial_reference() {
        return seep_wants_serial(cover, vc, view, box_, drinkable, wants, air, time);
    }
    let _ = (box_, drinkable);
    #[derive(Clone, Copy, Default)]
    struct Acc {
        avail: f64,
        mu: f64,
        root_demand: f64,
        wall_demand: f64,
        water: f64,
        faces: u32,
        light_eff: f64,
        leaf_eff: f64,
    }
    /// What one face adds to its vine's sums: read off the world and the face alone.
    #[derive(Clone, Copy)]
    struct FaceRead {
        /// The owner's index, `u32::MAX` when it is gone.
        vi: u32,
        water: f64,
        light_eff: f64,
        leaf_eff: f64,
        /// Whether the face asks for water at all, and of that what its root box is asked.
        asks: bool,
        root: f64,
        /// The wall voxel asked and how much, `u32::MAX` for none.
        wall: u32,
        to_wall: f64,
    }
    cubarium_voxel::voxel_seq!(spots, "vine_wants.lists");
    let n = cover.vines.len();
    let mut acc = vec![Acc::default(); n];
    // Every root box, read once and kept (concatenated) for its share below.
    let mut cells: Vec<usize> = Vec::new();
    let mut stock: Vec<f64> = Vec::new();
    let mut spans: Vec<(usize, usize)> = vec![(0, 0); n];
    // PLANT-SPREAD F: on a spread step, the slice's vines and their faces ([`prep_slice`]).
    let vines = cover.stepping_vines();
    let slots: Vec<usize> = match &cover.rt.stepping {
        Some((k, _)) => cover.slice_slots(*k).into_iter().map(|s| s as usize).collect(),
        None => (0..cover.faces.len()).collect(),
    };
    cubarium_voxel::voxel_seq_next!(spots, "vine_wants.boxes");
    {
        let all = &cover.vines;
        let boxes = step::for_chunks_floor(vines.len(), threads, VINE_CHUNK, &mut Vec::new(), || (Vec::new(), Vec::new()), |range, scratch: &mut (Vec<usize>, Vec<f64>)| {
            cubarium_voxel::voxel_spot!("vine_wants.boxes.workers", {
                let mut read: Vec<(f64, usize)> = Vec::with_capacity(range.len());
                let (mut cells, mut stock) = (Vec::new(), Vec::new());
                for &vi in &vines[range] {
                    let (water, band, _) =
                        step::read_root_box(view, all[vi].root, vc.rooting_depth, vc.rooting_radius, f64::INFINITY, &mut scratch.0, &mut scratch.1);
                    read.push((if band > 0.0 { water / band } else { 0.0 }, scratch.0.len()));
                    cells.extend_from_slice(&scratch.0);
                    stock.extend_from_slice(&scratch.1);
                }
                (read, cells, stock)
            })
        });
        // In vine order: each box's place in the kept lists is the one loop's.
        let mut next = vines.iter();
        for (read, c, s) in boxes {
            let mut at = cells.len();
            cells.extend_from_slice(&c);
            stock.extend_from_slice(&s);
            for (avail, len) in read {
                let vi = *next.next().expect("a read per stepping vine");
                acc[vi].avail = avail;
                acc[vi].mu = step::ramp(avail, vc.wilt_water, vc.full_water);
                spans[vi] = (at, at + len);
                at += len;
            }
        }
    }
    // The faces: each one's wall read, demand and split.
    cubarium_voxel::voxel_seq_next!(spots, "vine_wants.faces");
    let mats = &view.config.materials;
    let mut face_wants: Vec<(u32, u32, f64)> = Vec::new();
    {
        let (all, faces, extra, acc_read) = (&cover.vines, &cover.faces, &cover.rt.extra, &acc);
        let reads = step::for_chunks_floor(slots.len(), threads, FACE_CHUNK, &mut Vec::new(), || (), |range, _| {
            cubarium_voxel::voxel_spot!("vine_wants.faces.workers", {
                slots[range]
                    .iter()
                    .map(|&s| {
                        let cf = &faces[s];
                        let gone = FaceRead { vi: u32::MAX, water: 0.0, light_eff: 0.0, leaf_eff: 0.0, asks: false, root: 0.0, wall: u32::MAX, to_wall: 0.0 };
                        let Some(vi) = vine_at(all, cf.owner) else {
                            return gone;
                        };
                        let x = &extra[s];
                        let a = &acc_read[vi];
                        let wall = (x.voxel < UNRESOLVED - 1).then_some(x.voxel as usize);
                        let avail_wall = wall.map_or(0.0, |i| step::available_water(mats, view.material[i], view.pore(i)));
                        let mu_wall = step::ramp(avail_wall, vc.wilt_water, vc.full_water);
                        let eff = a.mu.max(mu_wall);
                        let leaf = cf.leafiness;
                        let light = if x.light.is_finite() { x.light } else { 0.0 };
                        let mut read = FaceRead { vi: vi as u32, water: a.avail.max(avail_wall.min(1.0)), light_eff: light * leaf * eff, leaf_eff: leaf * eff, ..gone };
                        let dt = time.dt(all[vi].last_step_tick);
                        let demand = (vc.transpiration_m3_per_s * leaf * eff * air * dt).max(0.0);
                        if demand <= 0.0 {
                            return read;
                        }
                        let both = a.mu + mu_wall;
                        let to_wall = if both > 0.0 { demand * mu_wall / both } else { 0.0 };
                        read.asks = true;
                        read.root = demand - to_wall;
                        if let Some(i) = wall.filter(|_| to_wall > 0.0) {
                            read.wall = i as u32;
                            read.to_wall = to_wall;
                        }
                        read
                    })
                    .collect::<Vec<FaceRead>>()
            })
        });
        // In face order, every sum the one loop's: a vine's faces lie in many chunks.
        for r in reads.iter().flatten() {
            if r.vi == u32::MAX {
                continue;
            }
            let a = &mut acc[r.vi as usize];
            a.water += r.water;
            a.faces += 1;
            a.light_eff += r.light_eff;
            a.leaf_eff += r.leaf_eff;
            if !r.asks {
                continue;
            }
            a.root_demand += r.root;
            if r.wall != u32::MAX {
                a.wall_demand += r.to_wall;
                face_wants.push((r.wall, r.vi, r.to_wall));
            }
        }
    }
    cubarium_voxel::voxel_seq_next!(spots, "vine_wants.share");
    // PAR-START: each vine's root demand shared over its box in runs of vines on the
    // compute pool, the wants joined in vine order; each vine's own sums written here.
    let shares = step::for_chunks_floor(vines.len(), threads, VINE_CHUNK, &mut Vec::new(), || (), |range, _| {
        let mut out = Vec::new();
        for &vi in &vines[range] {
            let (lo, hi) = spans[vi];
            step::share_over_box(acc[vi].root_demand, &cells[lo..hi], &stock[lo..hi], |v, share| {
                out.push((v as u32, vi as u32, share));
            });
        }
        out
    });
    for &vi in &vines {
        let a = &acc[vi];
        let aux = &mut cover.rt.aux[vi];
        aux.mu = if aux.light_leaf > 0.0 {
            a.light_eff / aux.light_leaf
        } else if aux.leaf > 0.0 {
            a.leaf_eff / aux.leaf
        } else {
            a.mu
        };
        aux.demand = a.root_demand + a.wall_demand;
        aux.drank = 0.0;
        cover.vines[vi].water = if a.faces > 0 { a.water / f64::from(a.faces) } else { a.avail };
    }
    for part in shares {
        wants.extend_from_slice(&part);
    }
    let seep_from = wants.len();
    wants.extend_from_slice(&face_wants);
    seep_from
}

/// [`seep_wants`] as one loop over the vines and one over the faces: what the threaded one
/// must give, to the bit (`plant_threads_tests.rs`).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn seep_wants_serial(
    cover: &mut Cover,
    vc: &VineConfig,
    view: &VoxelView<'_>,
    box_: &mut Vec<usize>,
    drinkable: &mut Vec<f64>,
    wants: &mut Vec<(u32, u32, f64)>,
    air: f64,
    time: step::BodyTime,
) -> usize {
    #[derive(Clone, Copy, Default)]
    struct Acc {
        avail: f64,
        mu: f64,
        root_demand: f64,
        wall_demand: f64,
        water: f64,
        faces: u32,
        light_eff: f64,
        leaf_eff: f64,
    }
    let n = cover.vines.len();
    let mut acc = vec![Acc::default(); n];
    // Every root box, read once and kept (concatenated) for its share below.
    let mut cells: Vec<usize> = Vec::new();
    let mut stock: Vec<f64> = Vec::new();
    let mut spans: Vec<(usize, usize)> = vec![(0, 0); n];
    // PLANT-SPREAD F: on a spread step, the slice's vines and their faces ([`prep_slice`]).
    let vines = cover.stepping_vines();
    let slots: Vec<usize> = match &cover.rt.stepping {
        Some((k, _)) => cover.slice_slots(*k).into_iter().map(|s| s as usize).collect(),
        None => (0..cover.faces.len()).collect(),
    };
    for &vi in &vines {
        let a = &mut acc[vi];
        let (water, band, _) = step::read_root_box(
            view,
            cover.vines[vi].root,
            vc.rooting_depth,
            vc.rooting_radius,
            f64::INFINITY,
            box_,
            drinkable,
        );
        a.avail = if band > 0.0 { water / band } else { 0.0 };
        a.mu = step::ramp(a.avail, vc.wilt_water, vc.full_water);
        let at = cells.len();
        cells.extend_from_slice(box_);
        stock.extend_from_slice(drinkable);
        spans[vi] = (at, cells.len());
    }
    // The faces: each one's wall read, demand and split.
    let mats = &view.config.materials;
    let mut face_wants: Vec<(u32, u32, f64)> = Vec::new();
    for &s in &slots {
        let cf = &cover.faces[s];
        let Some(vi) = vine_at(&cover.vines, cf.owner) else {
            continue;
        };
        let x = &cover.rt.extra[s];
        let a = &mut acc[vi];
        let wall = (x.voxel < UNRESOLVED - 1).then_some(x.voxel as usize);
        let avail_wall = wall.map_or(0.0, |i| {
            step::available_water(mats, view.material[i], view.pore(i))
        });
        let mu_wall = step::ramp(avail_wall, vc.wilt_water, vc.full_water);
        a.water += a.avail.max(avail_wall.min(1.0));
        a.faces += 1;
        let eff = a.mu.max(mu_wall);
        let leaf = cf.leafiness;
        let light = if x.light.is_finite() { x.light } else { 0.0 };
        a.light_eff += light * leaf * eff;
        a.leaf_eff += leaf * eff;
        let dt = time.dt(cover.vines[vi].last_step_tick);
        let demand = (vc.transpiration_m3_per_s * leaf * eff * air * dt).max(0.0);
        if demand <= 0.0 {
            continue;
        }
        let both = a.mu + mu_wall;
        let to_wall = if both > 0.0 { demand * mu_wall / both } else { 0.0 };
        a.root_demand += demand - to_wall;
        if let Some(i) = wall.filter(|_| to_wall > 0.0) {
            a.wall_demand += to_wall;
            face_wants.push((i as u32, vi as u32, to_wall));
        }
    }
    for &vi in &vines {
        let a = &acc[vi];
        let aux = &mut cover.rt.aux[vi];
        aux.mu = if aux.light_leaf > 0.0 {
            a.light_eff / aux.light_leaf
        } else if aux.leaf > 0.0 {
            a.leaf_eff / aux.leaf
        } else {
            a.mu
        };
        aux.demand = a.root_demand + a.wall_demand;
        aux.drank = 0.0;
        cover.vines[vi].water = if a.faces > 0 { a.water / f64::from(a.faces) } else { a.avail };
        let (lo, hi) = spans[vi];
        step::share_over_box(a.root_demand, &cells[lo..hi], &stock[lo..hi], |v, share| {
            wants.push((v as u32, vi as u32, share));
        });
    }
    let seep_from = wants.len();
    wants.extend_from_slice(&face_wants);
    seep_from
}

/// The drink's credit: a vine's share of what each of its cells gave up; `seep` for a
/// face's wall-cell want ([`drink_wants`]'s split).
pub(crate) fn drink_credit(flora: &mut Flora, vi: usize, got: f64, seep: bool) {
    let cover: &mut Cover = &mut flora.cover;
    cover.rt.aux[vi].drank += got;
    if seep {
        cover.rt.session_seep_m3 += got;
    } else {
        cover.rt.session_root_m3 += got;
    }
}

/// Every vine's id, in vine order: who a planned drink's vine indices name.
pub(crate) fn vine_ids(flora: &Flora) -> impl Iterator<Item = VineId> + '_ {
    flora.cover.vines.iter().map(|v| v.id)
}

/// A planned drink's shortfall off vine `id`'s `drank_m3`, if the vine still stands (the
/// overlapped tick's settle; `step.rs`). Vines are sorted by id.
pub(crate) fn drink_debit(flora: &mut Flora, id: VineId, debit: f64, seep: bool) {
    let cover: &mut Cover = &mut flora.cover;
    if seep {
        cover.rt.session_seep_m3 -= debit;
    } else {
        cover.rt.session_root_m3 -= debit;
    }
    let vines = &mut cover.vines;
    if let Ok(i) = vines.binary_search_by_key(&id, |v| v.id) {
        vines[i].drank_m3 = (vines[i].drank_m3 - debit).max(0.0);
    }
}

/// After the drink's split: the vines' `drank_m3`.
pub(crate) fn drink_done(flora: &mut Flora) {
    let cover: &mut Cover = &mut flora.cover;
    if cover.rt.stepping.is_some() {
        // PLANT-SPREAD F: the slice's vines only; every other one's is its own last step's.
        for vi in cover.stepping_vines() {
            cover.vines[vi].drank_m3 = cover.rt.aux[vi].drank;
        }
        return;
    }
    for (v, a) in cover.vines.iter_mut().zip(&cover.rt.aux) {
        v.drank_m3 = a.drank;
    }
}

/// After the stands grow: dormancy, the economy, the per-face pass, contests, starvation,
/// spread and sisters.
///
/// PLANT-SPREAD F: on a spread step, the slice's vines ([`prep_slice`]) and their faces, and
/// the contests over their faces; `bloom_tick` keys a bloom's start (the plant tick, or on a
/// spread step the clock's own: the same for every slice of one clock, so a bloom whose
/// faces belong to vines of several slices still starts on one clock).
pub(crate) fn grow(flora: &mut Flora, world: &World, climate: step::Climate, span: u64, bloom_tick: u64, threads: usize) {
    let tick = flora.tick;
    let dt = climate.dt;
    let view = world.view();
    let Flora {
        config,
        cover,
        ground,
        ledger,
        ..
    } = flora;
    let cover: &mut Cover = cover;
    cover.ensure_built(config.vine_bloom_shape());
    if cover.vines.is_empty() {
        cover.contest_queue.clear();
        return;
    }
    let c = view.config;
    let vc = &config.latticevine;
    let e = vc.energy_density;
    let thr = vc.contest_threshold;

    let rest_mean = vc.spur_rest_s();
    let bloom_chance = |seconds: f64| if rest_mean > 0.0 { 1.0 - (-seconds / rest_mean).exp() } else { 1.0 };
    let slice_chance = bloom_chance(dt);
    let stepping = cover.stepping_vines();
    let slice = cover.rt.stepping.as_ref().map(|(k, _)| *k);
    let listing = cover.rt.slicing.is_some();

    cubarium_voxel::voxel_seq!(sp, "cover.grow.vines");
    // PAR-FINISH: each stepping vine's root searched in the ground on the workers first (the
    // pass below writes the ground only by a root's entry, and a new entry it inserts moves
    // the later searches' answers, which `added` follows).
    let roots_at: Vec<Result<usize, usize>> = {
        let (vines, ground_ro, stepping) = (&cover.vines, &ground[..], &stepping[..]);
        step::for_pieces(stepping.len(), threads, ROOT_PIECE, 1, |range| {
            stepping[range].iter().map(|&vi| ground_ro.binary_search_by_key(&vines[vi].root, |g| g.site)).collect::<Vec<_>>()
        })
        .concat()
    };
    let mut added: Vec<Site> = Vec::new();
    // ---- 1. dormancy and the economy, per vine
    for (&vi, &root_at) in stepping.iter().zip(&roots_at) {
        let a = cover.rt.aux[vi];
        let v = &mut cover.vines[vi];
        let elapsed = tick - v.last_step_tick;
        v.last_step_tick = tick;
        cover.rt.aux[vi].span = elapsed;
        let dt = step::span_dt(elapsed);
        cover.rt.aux[vi].start_p = if elapsed == span { slice_chance } else { bloom_chance(dt) };
        if v.water < vc.dry_water {
            v.dry_s += dt;
        } else {
            v.dry_s = 0.0;
        }
        if v.water > vc.wet_water {
            v.wet_s += dt;
        } else {
            v.wet_s = 0.0;
        }
        if !v.dormant && v.dry_s >= vc.dry_spell_s - EPS {
            v.dormant = true;
            ledger.vine_dormancies += 1;
        } else if v.dormant && v.wet_s >= vc.wet_spell_s - EPS {
            v.dormant = false;
        }

        let water = if a.demand > 0.0 {
            (a.drank / a.demand).min(1.0)
        } else {
            1.0
        };
        let prod = config.productivity_scale.max(0.0);
        // A stand's income function, over the vine's lit leaves: `light_leaf` is
        // Σ light · leafiness, and the limit is the share of its water demand met.
        let income = if v.dormant {
            0.0
        } else {
            step::photosynthesis(vc.assimilation * prod, a.light_leaf, climate.daylight, a.mu, water, dt)
        };
        ledger.fixed_in += income;
        ledger.light_in += e * income;

        // The organism budget: upkeep from income, then reserve, and the rest of the income
        // to the reserve, which has no cap. Building (regrowth, spread, spurs) is paid out
        // of the reserve below.
        let upkeep = (vc.leaf_upkeep * a.leaf + vc.wood_upkeep * f64::from(a.faces))
            * climate.upkeep
            * climate.night
            * dt;
        let mut budget = Budget::new(income, f64::INFINITY);
        let short = budget.upkeep(&mut v.reserve, upkeep).unpaid;
        v.reserve += budget.store(f64::INFINITY);
        book_respired(ledger, e, budget.close());
        // The mineral store (the minimal gut's repair 3 item 2): toward
        // `mineral_fraction` of its tissue, drawn from (or, above it, returned to) the
        // soluble pool of its root's site. A transfer inside the layer.
        let tissue = v.reserve + a.leaf * vc.leaf_mass + f64::from(a.faces) * vc.runner_mass;
        let target = vc.mineral_fraction * tissue;
        if (v.mineral - target).abs() > 1e-18 {
            let at = step::searched_since(root_at, v.root, &added);
            let gi = step::provisioned_slot_at(config, ground, v.root, at, ledger);
            step::note_added(&mut added, at, v.root);
            let g = &mut ground[gi];
            if v.mineral < target {
                let draw = (target - v.mineral).min(g.mineral.max(0.0));
                g.mineral -= draw;
                v.mineral += draw;
            } else {
                let back = v.mineral - target;
                v.mineral -= back;
                g.mineral += back;
            }
        }
        let aux = &mut cover.rt.aux[vi];
        aux.leaf_scale = 1.0;
        aux.starving = false;
        if short > 1e-15 {
            // Dieback: the leaves are burned for the rest, evenly; what the leaves cannot
            // pay, a runner can: the outermost goes.
            let leaf = a.leaf * vc.leaf_mass;
            if !v.dormant && leaf > short {
                aux.leaf_scale = 1.0 - short / leaf;
            } else {
                if !v.dormant && leaf > 0.0 {
                    aux.leaf_scale = 0.0;
                }
                aux.starving = true;
            }
        }
    }

    cubarium_voxel::voxel_seq_next!(sp, "cover.grow.faces");
    // ---- 2. one pass over the faces
    // The spur clock (plants-flowering-vines 2026-10-03): every face on its own, a random
    // rest between cycles whose mean sets the share in flower or fruit, and the amounts
    // that make the long-run production per face the knob's.
    let flowering = vc.spur_cycle_s().is_finite();
    // POLLINATION: the faces of one bloom start together. The bloom's start is memoryless
    // at the rest's rate: this tick's chance, the same for every face of the bloom.
    let blooms_on = config.vine_bloom_shape().on();
    let prod = config.productivity_scale.max(0.0);
    let (nectar_amount, fruit_amount) = (vc.nectar_per_flower() * prod, vc.fruit_per_bunch() * prod);
    let wheel = cubarium_voxel::ticks_at_least_one(vc.contest_check_s);
    let mut litter: Vec<(Site, f64)> = Vec::new();
    let world_seed = c.seed;
    let slots: Vec<usize> = match slice {
        Some(k) => cover.slice_slots(k).into_iter().map(|s| s as usize).collect(),
        None => (0..cover.faces.len()).collect(),
    };
    let pass = FacePass {
        vc,
        view: &view,
        tick,
        bloom_tick,
        world_seed,
        rest_mean,
        flowering,
        blooms_on,
        nectar_amount,
        fruit_amount,
        wheel,
        thr,
        listing,
        prod,
    };
    // PLANT-THREADS. A face's step writes its own record and its vine's reserve and reads
    // nothing another face's step writes (`face_step`), so the vines are stepped apart: the
    // vines cut into runs of about as many faces, a worker to a run, each taking its vines'
    // faces in slot order. What the steps send to the ledger, the litter and the cover's
    // lists is kept by slot and booked after in slot order: every sum is the one loop's.
    let chunks = if step::serial_reference() { 1 } else { step::chunk_count_floor(slots.len(), threads, FACE_CHUNK) };
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::spot::count("cover.grow.faces.runs", chunks as u64);
    if chunks <= 1 {
        let Cover {
            vines,
            faces,
            contest_queue,
            rt,
            ..
        } = cover;
        let mut sink = FacesDirect { e, ledger, litter: &mut litter };
        let mut draws: Vec<(u32, SharedDraw)> = Vec::new();
        for s in slots {
            let owner = faces[s].owner;
            let Some(vi) = vine_at(vines, owner) else {
                continue;
            };
            let open = face_open(faces, &rt.extra, &rt.index, s, owner);
            let bloom = rt.blooms.name(s).unwrap_or(faces[s].face);
            let carry = rt.blooms.carry(s);
            let a = rt.aux[vi];
            let v = &mut vines[vi];
            let mut f = faces[s];
            let moves = {
                let (blooms, faces) = (&rt.blooms, &*faces);
                face_step(&pass, &mut f, &mut v.reserve, v.dormant, v.water, v.root, &a, open, bloom, carry, || own_bloom_share(blooms, faces, s), &mut rt.extra[s].litter, &mut sink)
            };
            faces[s] = f;
            if let Some(d) = moves.shared {
                draws.push((s as u32, d));
            }
            if let Some(on) = moves.flower {
                if let Some(flowers) = rt.flower_slots.get_mut() {
                    if on { flowers.insert(s as u32); } else { flowers.remove(&(s as u32)); }
                }
            }
            if let Some(on) = moves.flower_phase {
                if let Some(flowers) = rt.flower_phase_slots.get_mut() {
                    if on { flowers.insert(s as u32); } else { flowers.remove(&(s as u32)); }
                }
            }
            if moves.listed {
                rt.listed.push(s as u32);
            }
            if moves.contest {
                contest_queue.push(faces[s].face);
            }
        }
        settle_shared(vc, e, &draws, faces, vines, rt, ledger);
    } else {
        let Cover {
            vines,
            faces,
            contest_queue,
            rt,
            ..
        } = cover;
        // Each face's vine, by its place in the slot list (`u32::MAX`: its vine is gone).
        let owner: Vec<u32> = {
            let (vines, faces) = (&*vines, &*faces);
            step::for_chunks_floor(slots.len(), threads, FACE_CHUNK, &mut Vec::new(), || (), |range, _| {
                slots[range].iter().map(|&s| vine_at(vines, faces[s].owner).map_or(u32::MAX, |vi| vi as u32)).collect::<Vec<u32>>()
            })
            .into_iter()
            .flatten()
            .collect()
        };
        // The vines cut into `chunks` runs by the faces they own (`cuts[k]..cuts[k + 1]`).
        let mut cuts: Vec<usize> = vec![0];
        {
            let total: u64 = stepping.iter().map(|&vi| u64::from(rt.aux[vi].faces)).sum();
            let mut held = 0u64;
            for &vi in &stepping {
                held += u64::from(rt.aux[vi].faces);
                if cuts.len() < chunks && held * chunks as u64 >= total * cuts.len() as u64 {
                    cuts.push(vi + 1);
                }
            }
            cuts.resize(chunks, vines.len());
            cuts.push(vines.len());
        }
        let parts: Vec<FacesPart> = {
            let (vines, faces, extra, index, aux, blooms) = (&*vines, &*faces, &rt.extra, &rt.index, &rt.aux, &rt.blooms);
            let (slots, owner, cuts, pass) = (&slots, &owner, &cuts, &pass);
            step::par_map(chunks, threads, move |k| {
                cubarium_voxel::voxel_spot!("cover.grow.faces.workers", {
                    let (lo, hi) = (cuts[k], cuts[k + 1]);
                    let mut part = FacesPart { reserve: vines[lo..hi].iter().map(|v| v.reserve).collect(), ..FacesPart::default() };
                    for (at, &s) in slots.iter().enumerate() {
                        let vi = owner[at] as usize;
                        if vi < lo || vi >= hi {
                            continue;
                        }
                        let mut f = faces[s];
                        let open = face_open(faces, extra, index, s, f.owner);
                        let bloom = blooms.name(s).unwrap_or(f.face);
                        let carry = blooms.carry(s);
                        let mut litter_at = extra[s].litter;
                        let v = &vines[vi];
                        let moves = face_step(pass, &mut f, &mut part.reserve[vi - lo], v.dormant, v.water, v.root, &aux[vi], open, bloom, carry, || own_bloom_share(blooms, faces, s), &mut litter_at, &mut FacesKept { slot: s as u32, events: &mut part.events });
                        part.faces.push((s as u32, f));
                        if let Some(d) = moves.shared {
                            part.shared.push((s as u32, d));
                        }
                        if let (None, Some(site)) = (extra[s].litter, litter_at) {
                            part.litter_at.push((s as u32, site));
                        }
                        if let Some(on) = moves.flower {
                            part.flower.push((s as u32, on));
                        }
                        if let Some(on) = moves.flower_phase {
                            part.flower_phase.push((s as u32, on));
                        }
                        if moves.listed {
                            part.listed.push(at as u32);
                        }
                        if moves.contest {
                            part.contest.push(at as u32);
                        }
                    }
                    part
                })
            })
        };
        // The records back, each face's and each vine's its own.
        let mut events: Vec<(u32, FaceEvent)> = Vec::new();
        let mut draws: Vec<(u32, SharedDraw)> = Vec::new();
        let (mut listed, mut contest) = (vec![false; slots.len()], vec![false; slots.len()]);
        for (k, part) in parts.iter().enumerate() {
            for &(s, f) in &part.faces {
                faces[s as usize] = f;
            }
            for &(s, site) in &part.litter_at {
                rt.extra[s as usize].litter = Some(site);
            }
            for (v, &reserve) in vines[cuts[k]..cuts[k + 1]].iter_mut().zip(&part.reserve) {
                v.reserve = reserve;
            }
            for &(s, on) in &part.flower {
                if let Some(flowers) = rt.flower_slots.get_mut() {
                    if on { flowers.insert(s); } else { flowers.remove(&s); }
                }
            }
            for &(s, on) in &part.flower_phase {
                if let Some(flowers) = rt.flower_phase_slots.get_mut() {
                    if on { flowers.insert(s); } else { flowers.remove(&s); }
                }
            }
            events.extend_from_slice(&part.events);
            draws.extend_from_slice(&part.shared);
            for &at in &part.listed {
                listed[at as usize] = true;
            }
            for &at in &part.contest {
                contest[at as usize] = true;
            }
        }
        // In slot order, as the one loop sent them: a face's own in the order it sent them
        // (the sort is stable, and each worker kept its faces ascending).
        events.sort_by_key(|ev| ev.0);
        let mut sink = FacesDirect { e, ledger, litter: &mut litter };
        for (_, event) in events {
            match event {
                FaceEvent::Respired(organic) => sink.respired(organic),
                FaceEvent::Litter(site, organic) => sink.litter(site, organic),
                FaceEvent::FruitSet(overhead, visited, b) => sink.fruit_set(overhead, visited, b),
                FaceEvent::Nectar(organic) => sink.nectar(organic),
                FaceEvent::FoliageBuilt(organic) => sink.foliage_built(organic),
            }
        }
        // In slot order, as the one loop settles them.
        draws.sort_by_key(|d| d.0);
        settle_shared(vc, e, &draws, faces, vines, rt, ledger);
        for (at, &s) in slots.iter().enumerate() {
            if listed[at] {
                rt.listed.push(s as u32);
            }
            if contest[at] {
                contest_queue.push(faces[s].face);
            }
        }
    }
    cubarium_voxel::voxel_seq_next!(sp, "cover.grow.litter");
    flush_litter(config, ground, ledger, &mut litter);

    cubarium_voxel::voxel_seq_next!(sp, "cover.grow.contests");
    // ---- 3. contests
    let mut queue = std::mem::take(&mut cover.contest_queue);
    if let Some(k) = slice {
        // PLANT-SPREAD F: the faces the slice's vines own; the rest wait for their own.
        let (mine, later): (Vec<Face>, Vec<Face>) = queue.into_iter().filter(|&f| cover.slot_of(f).is_some()).partition(|&f| {
            cover.slot_of(f).is_some_and(|s| u32::from(cover.rt.extra[s].slice) == k)
        });
        queue = mine;
        cover.contest_queue = later;
    }
    queue.sort_unstable();
    queue.dedup();
    for f in queue {
        contest(cover, c, f, thr, ledger);
    }

    cubarium_voxel::voxel_seq_next!(sp, "cover.grow.starve");
    // ---- 4. starving vines lose their outermost runner
    let starving: Vec<VineId> = stepping
        .iter()
        .filter(|&&vi| cover.rt.aux[vi].starving)
        .map(|&vi| cover.vines[vi].id)
        .collect();
    for id in starving {
        drop_outermost(cover, c, &view, id, vc, &mut litter, ledger);
    }
    flush_litter(config, ground, ledger, &mut litter);

    cubarium_voxel::voxel_seq_next!(sp, "cover.grow.spread");
    // ---- 5. spread and sisters, for the vines due on the spread wheel
    let spread_period = cubarium_voxel::ticks_at_least_one(vc.spread_check_s);
    let due: Vec<VineId> = stepping
        .iter()
        .filter_map(|&vi| {
            let v = &cover.vines[vi];
            (!v.dormant && step::due_in_window(step::mix(v.id), tick, cover.rt.aux[vi].span, spread_period)).then_some(v.id)
        })
        .collect();
    // PLANT-THREADS: each due vine's walk and what it would take, read on the threads off the
    // cover as it stands; then taken in vine order on this thread (`spread_planned`).
    let plans = if step::serial_reference() { Vec::new() } else { plan_spreads(cover, &view, vc, &due, threads) };
    if plans.is_empty() {
        for id in due {
            spread(cover, &view, id, vc, tick, ledger);
        }
    } else {
        for (id, plan) in due.into_iter().zip(plans) {
            spread_planned(cover, &view, id, vc, tick, ledger, plan);
        }
    }

    cubarium_voxel::voxel_seq_next!(sp, "cover.grow.dead");
    // ---- 6. a vine with no faces left is dead: its reserve falls at its root
    // (PLANT-SPREAD F: on a spread step, the slice's own; a vine of another slice a contest
    // left bare dies on its slice's step.)
    // PAR-FINISH: the dead are the stepping vines with no faces, removed in ascending
    // place as a walk over every vine met them (each removal moves the later ones down one);
    // the walk itself read every vine of the world and searched each in the slice's list.
    // A whole step's are every vine, the sisters its spread rooted included.
    let mut dead: Vec<usize> = match slice {
        Some(_) => stepping.iter().copied().filter(|&vi| cover.rt.aux[vi].faces == 0).collect(),
        None => (0..cover.vines.len()).filter(|&vi| cover.rt.aux[vi].faces == 0).collect(),
    };
    dead.sort_unstable();
    dead.dedup();
    for (k, &was) in dead.iter().enumerate() {
        let vi = was - k;
        let v = cover.remove_vine(vi);
        deposit_litter(config, ground, ledger, v.root, v.reserve);
        // Its mineral goes back to its root's soluble pool (inside the layer).
        if v.mineral > 0.0 {
            let gi = step::provisioned_slot(config, ground, v.root, ledger);
            ground[gi].mineral += v.mineral;
        }
        ledger.vine_deaths += 1;
    }
    // The slice's vine indices name nothing past its step.
    if let Some(k) = slice {
        cover.rt.stepping = Some((k, Vec::new()));
        #[cfg(feature = "profile")]
        if cubarium_voxel::profile::oracle::on() {
            cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::VineSlices, cover.slicing_matches());
        }
    }
}

/// PAR-FINISH: the fewest vine roots a worker searches the ground for.
const ROOT_PIECE: usize = 512;

/// What the faces' pass reads that no face's step changes (PLANT-THREADS).
#[derive(Clone, Copy)]
struct FacePass<'a> {
    vc: &'a VineConfig,
    view: &'a VoxelView<'a>,
    tick: u64,
    bloom_tick: u64,
    world_seed: u64,
    rest_mean: f64,
    flowering: bool,
    blooms_on: bool,
    nectar_amount: f64,
    fruit_amount: f64,
    wheel: u64,
    thr: f64,
    listing: bool,
    prod: f64,
}

/// What a face's step sends beyond its own record and its vine's reserve: the ledger's sums
/// and the litter under it. On one thread they are booked as they come ([`FacesDirect`]); on
/// several they are kept with the face's slot ([`FacesKept`]) and booked in slot order after.
trait FaceSink {
    /// Tissue burned for upkeep (dieback): respired.
    fn respired(&mut self, organic: f64);
    /// Tissue shed onto `site`.
    fn litter(&mut self, site: Site, organic: f64);
    /// A flower set `b` of fruit, `overhead` respired for it.
    fn fruit_set(&mut self, overhead: f64, visited: bool, b: f64);
    /// A flower opened with `organic` of nectar (`FloraLedger::nectar_made`).
    fn nectar(&mut self, organic: f64);
    /// Leaf constructed on a face from the vine’s reserve.
    fn foliage_built(&mut self, organic: f64);
}

struct FacesDirect<'a> {
    e: f64,
    ledger: &'a mut FloraLedger,
    litter: &'a mut Vec<(Site, f64)>,
}

impl FaceSink for FacesDirect<'_> {
    fn respired(&mut self, organic: f64) {
        book_respired(self.ledger, self.e, organic);
    }
    fn litter(&mut self, site: Site, organic: f64) {
        self.litter.push((site, organic));
    }
    fn fruit_set(&mut self, overhead: f64, visited: bool, b: f64) {
        if overhead > 0.0 {
            book_respired(self.ledger, self.e, overhead);
            self.ledger.fruit_overhead += overhead;
        }
        self.ledger.crops_set[usize::from(visited)] += 1;
        self.ledger.fruit_set[usize::from(visited)] += b;
    }
    fn nectar(&mut self, organic: f64) {
        self.ledger.nectar_made += organic;
    }
    fn foliage_built(&mut self, organic: f64) {
        self.ledger.vine_foliage_built += organic;
    }
}

#[derive(Clone, Copy)]
enum FaceEvent {
    Respired(f64),
    Litter(Site, f64),
    FruitSet(f64, bool, f64),
    Nectar(f64),
    FoliageBuilt(f64),
}

struct FacesKept<'a> {
    slot: u32,
    events: &'a mut Vec<(u32, FaceEvent)>,
}

impl FaceSink for FacesKept<'_> {
    fn respired(&mut self, organic: f64) {
        self.events.push((self.slot, FaceEvent::Respired(organic)));
    }
    fn litter(&mut self, site: Site, organic: f64) {
        self.events.push((self.slot, FaceEvent::Litter(site, organic)));
    }
    fn fruit_set(&mut self, overhead: f64, visited: bool, b: f64) {
        self.events.push((self.slot, FaceEvent::FruitSet(overhead, visited, b)));
    }
    fn nectar(&mut self, organic: f64) {
        self.events.push((self.slot, FaceEvent::Nectar(organic)));
    }
    fn foliage_built(&mut self, organic: f64) {
        if organic > 0.0 {
            self.events.push((self.slot, FaceEvent::FoliageBuilt(organic)));
        }
    }
}

/// What a face's step changed that the cover's lists follow.
#[derive(Clone, Copy)]
struct FaceMoves {
    /// Whether it is in flower now, when that changed; likewise in the flower phase.
    flower: Option<bool>,
    flower_phase: Option<bool>,
    /// A stock a reader reads moved (a spread step's change list).
    listed: bool,
    /// It crossed below the contest threshold, or is weak and due on the contest wheel.
    contest: bool,
    /// BUNCH-FIX: what the bloom's other vines owe or get back ([`settle_shared`]).
    shared: Option<SharedDraw>,
}

/// The regreening gate of the face in slot `s` of vine `owner`: it is rooted or at the root,
/// or the face one step nearer the root was leafy when the tick began (or there is none).
fn face_open(faces: &[CoveredFace], extra: &[FaceExtra], index: &FxHashMap<Face, u32>, s: usize, owner: VineId) -> bool {
    let x = &extra[s];
    faces[s].rooted
        || x.dist == 0
        || match x.parent {
            None => true,
            Some(p) => match index.get(&p) {
                Some(&ps) if faces[ps as usize].owner == owner => extra[ps as usize].green0,
                _ => true,
            },
        }
}

/// **One face's step**: dieback, leaf fall or regrowth, and its spur's clock. It reads the
/// world, the pass's numbers, its vine's tick-start record `a` and whether the vine is
/// `dormant`, and writes its own record `f`, its vine's `reserve` (the vine's faces step in
/// slot order, each on what the one before left), where its litter lands (`litter_at`, read
/// once and kept) and `sink`. Nothing else: so the faces of two vines step in any order.
///
/// FRUIT-BUNCH: `carry` is the share of its bloom the face's bunch carries
/// ([`crate::bloom::BloomTree::carry`]): a face with none never starts a cycle, and a bunch
/// opens with that many faces' nectar and sets that many faces' fruit. A face already in a
/// cycle when it lost its bunch (its bloom re-cut) finishes it with its own share.
///
/// BUNCH-FIX: each vine pays for its own faces. `own_share` reads the share of the bunch's
/// bloom its owner holds (1 with one owner; read only when a bunch pays or gives back); the
/// face's vine pays that part here, and what the bloom's other vines owe or get back goes in
/// [`FaceMoves::shared`] for [`settle_shared`].
#[allow(clippy::too_many_arguments)]
fn face_step(
    p: &FacePass<'_>,
    f: &mut CoveredFace,
    reserve: &mut f64,
    dormant: bool,
    water: f64,
    root: Site,
    a: &VineAux,
    open: bool,
    bloom: Face,
    carry: f64,
    own_share: impl Fn() -> f64,
    litter_at: &mut Option<Site>,
    sink: &mut impl FaceSink,
) -> FaceMoves {
    let FacePass { vc, view, tick, bloom_tick, world_seed, rest_mean, flowering, blooms_on, nectar_amount, fruit_amount, wheel, thr, listing, prod } = *p;
    let span = a.span;
    let dt = step::span_dt(span);
    let face = f.face;
    let before = f.leafiness;
    let was = (f.spur, f.nectar.to_bits(), f.fruit.to_bits(), f.visits);

    if a.leaf_scale < 1.0 && f.leafiness > 0.0 {
        let kept = f.leafiness * a.leaf_scale;
        let burned = (f.leafiness - kept) * vc.leaf_mass;
        f.leafiness = kept;
        sink.respired(burned);
    }
    if dormant {
        if f.leafiness > 0.0 {
            let dl = (dt / vc.leaf_fall_s).min(f.leafiness);
            let lost = if f.leafiness - dl <= 1e-12 {
                std::mem::replace(&mut f.leafiness, 0.0)
            } else {
                f.leafiness -= dl;
                dl
            };
            sink.litter(*litter_at.get_or_insert_with(|| litter_site(view, face, root)), lost * vc.leaf_mass);
        }
    } else if open && f.leafiness < 1.0 && vc.regrow_rate > 0.0 && prod > 0.0 && *reserve > 0.0 {
        // Leaf out of the reserve at par: a vine's leaf has no construction cost.
        let want = (vc.regrow_rate * prod * dt).min(1.0 - f.leafiness) * vc.leaf_mass;
        let built = build_from(reserve, want, 1.0);
        f.leafiness += built / vc.leaf_mass;
        sink.foliage_built(built);
        if 1.0 - f.leafiness < 1e-12 {
            f.leafiness = 1.0;
        }
    }

    let was_flower = f.in_flower();
    let was_flower_phase = f.spur == SpurPhase::Flower;
    // FRUIT-BUNCH: the faces this face's spur makes nectar and fruit for.
    let share_of = if carry > 0.0 { carry } else { 1.0 };
    // BUNCH-FIX: the share of the bunch this face's vine pays for (its faces of the bloom).
    let own = || if carry > 0.0 { own_share().clamp(0.0, 1.0) } else { 1.0 };
    let mut shared = SharedDraw::default();
    // Spurs.
    match f.spur {
        SpurPhase::Bare => {
            // A bare spur's timer is its rest; at or below 0 none is drawn yet,
            // and below 0 it is the time the spent phase already ran past its
            // end. Dormancy clears it, so a vine waking draws fresh rests face by
            // face.
            if dormant || !flowering {
                f.spur_timer_s = 0.0;
            } else if blooms_on {
                // POLLINATION: a bloom's faces wait for the bloom's start, a draw
                // keyed by the bloom and the tick, so every bare face of it buds on
                // the same tick and they keep step through the fixed phases. A face
                // that fell out of step (dormancy, a new face) joins the next start.
                f.spur_timer_s = 0.0;
                // The tick is a key part of its own: folded into the bloom's address
                // (`kb ^ tick`), neighbouring blooms would meet the same keys a few
                // ticks apart and start nearly together.
                let (ka, kb, kc) = bloom.key();
                let mut rng = Rng::keyed(DOMAIN_BLOOM, ka ^ world_seed.rotate_left(17), kb ^ (kc << 61), bloom_tick);
                // FRUIT-BUNCH: only the bloom's bunches start; its other faces stay bare.
                if rng.unit() < a.start_p && carry > 0.0 {
                    let per_face = *reserve / f64::from(a.faces.max(1));
                    if per_face >= vc.spur_reserve_min {
                        f.spur = SpurPhase::Bud;
                        f.spur_timer_s = vc.bud_s;
                    }
                }
            } else {
                if f.spur_timer_s <= 0.0 {
                    // Exponential, keyed by the face and the tick: memoryless, so
                    // the starts of a colony are scattered in time and place from
                    // the first, and no event lines them up. The rest runs from
                    // where the spent phase ended, so the overshoot is carried and
                    // this step is the rest's first: a cycle is its phases and its
                    // rest on any plant clock (`tests/plant_clock_rates.rs`).
                    let (ka, kb, kc) = f.face.key();
                    let mut rng =
                        Rng::keyed(DOMAIN_SPUR, ka ^ world_seed.rotate_left(17), kb ^ tick, kc);
                    let u = 1.0 - rng.unit();
                    f.spur_timer_s += (-u.ln() * rest_mean).max(0.0);
                }
                f.spur_timer_s -= dt;
                if f.spur_timer_s <= EPS {
                    // Without the reserve this start is skipped and a new rest is
                    // drawn next tick: a short vine never queues its spurs up to
                    // open together once it can pay.
                    let per_face = *reserve / f64::from(a.faces.max(1));
                    if per_face >= vc.spur_reserve_min {
                        f.spur = SpurPhase::Bud;
                        f.spur_timer_s += vc.bud_s;
                    } else {
                        f.spur_timer_s = 0.0;
                    }
                }
            }
        }
        SpurPhase::Bud => {
            if dormant {
                f.spur = SpurPhase::Bare;
                f.spur_timer_s = 0.0;
            } else {
                f.spur_timer_s -= dt;
                if f.spur_timer_s <= EPS {
                    let mine = own();
                    let n = (nectar_amount * share_of * mine).min(*reserve).max(0.0);
                    if mine < 1.0 {
                        shared.open = nectar_amount * share_of;
                    }
                    *reserve -= n;
                    f.nectar = n;
                    sink.nectar(n);
                    f.visits = 0;
                    f.spur = SpurPhase::Flower;
                    f.spur_timer_s += vc.flower_s;
                }
            }
        }
        SpurPhase::Flower => {
            if dormant {
                let back = f.nectar * own();
                *reserve += back;
                shared.give_back = f.nectar - back;
                f.nectar = 0.0;
                f.spur = SpurPhase::Bare;
                f.spur_timer_s = 0.0;
            } else {
                f.spur_timer_s -= dt;
                if f.spur_timer_s <= EPS {
                    // What the visitors left is taken back; the beads set by
                    // the visits (FLOWER-FRUIT) and are paid at `fruit_cost`, the
                    // overhead respired.
                    let mine = own();
                    let back = f.nectar * mine;
                    *reserve += back;
                    shared.give_back = f.nectar - back;
                    f.nectar = 0.0;
                    let share = crate::pollinated_share(vc.pollination_floor, vc.pollination_visits, f64::from(f.visits));
                    let cost = vc.fruit_cost.max(1.0);
                    // FRUIT-RAIN: this vine's part follows its own water; the bloom's other
                    // vines scale theirs by theirs ([`settle_shared`]).
                    let wet = vine_fruit_water_share(vc, water);
                    let b = (wet * share * fruit_amount * share_of * mine).min(*reserve / cost).max(0.0);
                    if mine < 1.0 {
                        shared.set = Some((share * fruit_amount * share_of, f.visits > 0));
                    }
                    *reserve -= cost * b;
                    let overhead = (cost - 1.0) * b;
                    sink.fruit_set(overhead, f.visits > 0, b);
                    f.fruit = b;
                    f.spur = SpurPhase::Fruit;
                    f.spur_timer_s += vc.fruit_s;
                }
            }
        }
        SpurPhase::Fruit => {
            // Beads already set stay through a dormancy until eaten or spent.
            f.spur_timer_s -= dt;
            if f.spur_timer_s <= EPS {
                let b = f.fruit;
                f.fruit = 0.0;
                if b > 0.0 {
                    sink.litter(*litter_at.get_or_insert_with(|| litter_site(view, face, root)), b);
                }
                f.spur = SpurPhase::Spent;
                f.spur_timer_s += vc.spent_s;
            }
        }
        SpurPhase::Spent => {
            f.spur_timer_s -= dt;
            if f.spur_timer_s <= EPS {
                // The overshoot, kept for the rest drawn next (never above 0, so
                // the bare spur does draw one).
                f.spur = SpurPhase::Bare;
                f.spur_timer_s = f.spur_timer_s.min(0.0);
            }
        }
    }

    FaceMoves {
        flower: (was_flower != f.in_flower()).then(|| f.in_flower()),
        flower_phase: (was_flower_phase != (f.spur == SpurPhase::Flower)).then(|| f.spur == SpurPhase::Flower),
        listed: listing && (f.leafiness.to_bits() != before.to_bits() || (f.spur, f.nectar.to_bits(), f.fruit.to_bits(), f.visits) != was),
        // A face that crossed below the threshold this tick, or a weak one whose slot on
        // the contest wheel is due.
        contest: f.leafiness < thr && !f.rooted && (before >= thr || step::due_in_window(wheel - f.face.hash() % wheel, tick, span, wheel)),
        shared: (shared.open > 0.0 || shared.give_back > 0.0 || shared.set.is_some()).then_some(shared),
    }
}

/// **FRUIT-RAIN: the share of its part of a bunch a vine's water lets it set**: a ramp over
/// [`Vine::water`] from [`VineConfig::fruit_dry_water`] (none) to
/// [`VineConfig::fruit_wet_water`] (all). Both 0: always all.
pub(crate) fn vine_fruit_water_share(vc: &VineConfig, water: f64) -> f64 {
    step::ramp(water, vc.fruit_dry_water, vc.fruit_wet_water)
}

/// BUNCH-FIX: what a bunch's step leaves to its bloom's other vines (their faces of the
/// bloom, each paying for its own as before bunches): nectar to give back, the bunch's whole
/// nectar to open with and its whole fruit to set (each other vine pays its faces' part).
#[derive(Clone, Copy, Debug, Default)]
struct SharedDraw {
    give_back: f64,
    open: f64,
    /// The bunch's whole fruit and whether it was visited.
    set: Option<(f64, bool)>,
}

/// BUNCH-FIX: the bloom of the bunch in `slot`: its faces (`total`), the share its own vine
/// holds, and each other vine's faces in `others` (by id). With blooms off or unindexed the
/// face is its own bloom: total 1, all its own.
fn bloom_owners(blooms: &crate::bloom::BloomTree, faces: &[CoveredFace], slot: usize, others: &mut Vec<(VineId, u32)>) -> (u32, u32) {
    others.clear();
    let f = faces[slot];
    let Some(name) = blooms.name(slot) else {
        return (1, 1);
    };
    let (mut total, mut own) = (0u32, 0u32);
    for &m in blooms.root_members(f.face) {
        if blooms.name(m as usize) != Some(name) {
            continue;
        }
        total += 1;
        let o = faces[m as usize].owner;
        if o == f.owner {
            own += 1;
        } else if let Some(e) = others.iter_mut().find(|e| e.0 == o) {
            e.1 += 1;
        } else {
            others.push((o, 1));
        }
    }
    if total == 0 {
        return (1, 1);
    }
    others.sort_unstable();
    (total, own)
}

/// BUNCH-FIX: the share of `slot`'s bloom the face's own vine holds ([`bloom_owners`]).
fn own_bloom_share(blooms: &crate::bloom::BloomTree, faces: &[CoveredFace], slot: usize) -> f64 {
    let mut others = Vec::new();
    let (total, own) = bloom_owners(blooms, faces, slot, &mut others);
    if own == total { 1.0 } else { f64::from(own) / f64::from(total) }
}

/// BUNCH-FIX: **the bloom's other vines settle a bunch's step**, in slot order after every
/// face stepped (so one thread or many give the same): each gets back its part of the
/// nectar returned, and, unless dormant or below `spur_reserve_min` a face (when its faces
/// would not have started before bunches), pays its faces' part of the bunch's nectar and
/// fruit from its own reserve, what it cannot pay missing from the bunch.
#[allow(clippy::too_many_arguments)]
fn settle_shared(
    vc: &VineConfig,
    e: f64,
    draws: &[(u32, SharedDraw)],
    faces: &mut [CoveredFace],
    vines: &mut [Vine],
    rt: &mut Runtime,
    ledger: &mut FloraLedger,
) {
    let mut others: Vec<(VineId, u32)> = Vec::new();
    let cost = vc.fruit_cost.max(1.0);
    for &(s, d) in draws {
        let s = s as usize;
        let (total, own) = bloom_owners(&rt.blooms, faces, s, &mut others);
        let owner_vi = vine_at(vines, faces[s].owner);
        let rest = total - own;
        let was_flower = faces[s].in_flower();
        // Nectar back: by faces held, the last taking the remainder so none is lost; a gone
        // vine's part (or all, with no other vine left) to the bunch's own vine.
        let mut left = d.give_back;
        for (k, &(o, c)) in others.iter().enumerate() {
            let amt = if k + 1 == others.len() { left } else { d.give_back * f64::from(c) / f64::from(rest) };
            left -= amt;
            match vine_at(vines, o).or(owner_vi) {
                Some(vi) => vines[vi].reserve += amt,
                None => left += amt,
            }
        }
        if left > 0.0 {
            match owner_vi {
                Some(vi) => vines[vi].reserve += left,
                // No vine to take it: it falls as the vine's tissue would, respired.
                None => book_respired(ledger, e, left),
            }
        }
        for &(o, c) in &others {
            let Some(vi) = vine_at(vines, o) else {
                continue;
            };
            let faces_of = f64::from(rt.aux[vi].faces.max(1));
            let v = &mut vines[vi];
            if v.dormant || v.reserve / faces_of < vc.spur_reserve_min {
                continue;
            }
            let part = f64::from(c) / f64::from(total);
            if d.open > 0.0 {
                let n = (d.open * part).min(v.reserve).max(0.0);
                v.reserve -= n;
                faces[s].nectar += n;
                ledger.nectar_made += n;
            }
            if let Some((full, visited)) = d.set {
                // FRUIT-RAIN: each vine's part follows its own water.
                let b = (vine_fruit_water_share(vc, v.water) * full * part).min(v.reserve / cost).max(0.0);
                v.reserve -= cost * b;
                let overhead = (cost - 1.0) * b;
                if overhead > 0.0 {
                    book_respired(ledger, e, overhead);
                    ledger.fruit_overhead += overhead;
                }
                ledger.fruit_set[usize::from(visited)] += b;
                faces[s].fruit += b;
            }
        }
        if was_flower != faces[s].in_flower()
            && let Some(flowers) = rt.flower_slots.get_mut()
        {
            if faces[s].in_flower() { flowers.insert(s as u32); } else { flowers.remove(&(s as u32)); }
        }
    }
}

/// A run of vines' faces stepped on a worker: what it hands back.
#[derive(Default)]
struct FacesPart {
    /// Each face's record after its step, by slot.
    faces: Vec<(u32, CoveredFace)>,
    /// Litter sites read for the first time.
    litter_at: Vec<(u32, Site)>,
    /// The run's vines' reserves after their faces, from its first vine.
    reserve: Vec<f64>,
    events: Vec<(u32, FaceEvent)>,
    /// Places in the pass's slot list: the faces listed, and those to contest.
    listed: Vec<u32>,
    contest: Vec<u32>,
    flower: Vec<(u32, bool)>,
    flower_phase: Vec<(u32, bool)>,
    /// BUNCH-FIX: the bunches whose bloom's other vines settle after ([`settle_shared`]).
    shared: Vec<(u32, SharedDraw)>,
}

/// One contested face: its owner keeps it unless an owner of an adjacent face has strictly
/// more reserve per covered face.
fn contest(cover: &mut Cover, c: &WorldConfig, f: Face, thr: f64, ledger: &mut FloraLedger) {
    let Some(slot) = cover.slot_of(f) else {
        return;
    };
    let cf = cover.faces[slot];
    if cf.leafiness >= thr || cf.rooted {
        return;
    }
    let Some(owner_vi) = vine_at(&cover.vines, cf.owner) else {
        return;
    };
    let mut best = cover.score(owner_vi);
    let mut winner: Option<(usize, Face, u32)> = None;
    let mut nbuf = std::mem::take(&mut cover.rt.nbuf);
    neighbours(c, f, &mut nbuf);
    for &n in &nbuf {
        let Some(ns) = cover.slot_of(n) else {
            continue;
        };
        let o = cover.faces[ns].owner;
        if o == cf.owner {
            continue;
        }
        let Some(vi) = vine_at(&cover.vines, o) else {
            continue;
        };
        let score = cover.score(vi);
        let d = cover.rt.extra[ns].dist;
        // Strictly ahead: the owner keeps a tie, and the first challenger keeps one too.
        if score > best {
            best = score;
            winner = Some((vi, n, d));
        }
    }
    cover.rt.nbuf = nbuf;
    let Some((vi, via, d)) = winner else {
        return;
    };
    let to = cover.vines[vi].id;
    cover.set_owner(slot, to);
    cover.rt.aux[owner_vi].faces -= 1;
    cover.rt.aux[vi].faces += 1;
    let x = &mut cover.rt.extra[slot];
    x.dist = d.saturating_add(1);
    x.parent = Some(via);
    cover.mark_dirty(cf.owner);
    cover.mark_dirty(to);
    ledger.vine_faces_contested += 1;
}

/// A starving vine's outermost face — greatest path distance from its root, a face cut off
/// from the root first, the root face last — goes: the runner's wood is drawn back into
/// the reserve (the dossier's "the plant's reserve sits in the runners"), so the next
/// runner goes only once that is spent too and a drought shrinks the colony over hours
/// rather than ticks; what leaf, nectar and fruit it still held fall as litter; the face is
/// bare rock.
fn drop_outermost(
    cover: &mut Cover,
    c: &WorldConfig,
    view: &VoxelView<'_>,
    id: VineId,
    vc: &VineConfig,
    litter: &mut Vec<(Site, f64)>,
    ledger: &mut FloraLedger,
) {
    let Some(vi) = vine_at(&cover.vines, id) else {
        return;
    };
    let slots = cover.slots_owned(id);
    for &s in &slots {
        cover.rt.extra[s].dist = FAR;
        cover.rt.extra[s].parent = None;
    }
    let mut walk = Vec::new();
    cover.walk_vine(c, vi, &mut walk);
    let Some(&s) = slots.iter().max_by_key(|&&s| {
        let cf = &cover.faces[s];
        (!cf.rooted, cover.rt.extra[s].dist, cf.face)
    }) else {
        return;
    };
    let root = cover.vines[vi].root;
    let site = litter_site(view, cover.faces[s].face, root);
    let cf = cover.remove_slot(s);
    cover.vines[vi].reserve += vc.runner_mass;
    litter.push((site, cf.organic(vc) - vc.runner_mass));
    ledger.vine_faces_lost += 1;
}

/// A vine's spread check: every eligible unowned face adjacent to its cover that the
/// reserve can pay for, nearest the root first; then at most one sister.
fn spread(
    cover: &mut Cover,
    view: &VoxelView<'_>,
    id: VineId,
    vc: &VineConfig,
    tick: u64,
    ledger: &mut FloraLedger,
) {
    let c = view.config;
    let e = vc.energy_density;
    let Some(vi) = vine_at(&cover.vines, id) else {
        return;
    };
    let new_cost = vc.spread_cost + vc.contest_threshold * vc.leaf_mass;
    // The flowering share stays: only the reserve above it spreads.
    let hold = vc.spread_hold * vc.spur_reserve_min * f64::from(cover.rt.aux[vi].faces.max(1));
    let spare = |cover: &Cover| cover.vines[vi].reserve - hold;
    let can_spread = spare(cover) >= new_cost;
    let can_sister = spare(cover) >= vc.sister_cost;
    if !can_spread && !can_sister {
        return;
    }
    let mut walk = Vec::new();
    cover.walk_vine(c, vi, &mut walk);
    if walk.is_empty() {
        return;
    }

    // A sister first, where the cover reaches free soil far enough from the root
    // (plants-flowering-vines 2026-10-03): before, the spread spent the spare reserve
    // first and a sister was looked for with what was left, so a vine with faces still
    // to take — a big wall, never fully covered — never rooted one and the whole wall
    // drank and starved through one root box. A sister takes this check; the spread
    // goes on at the next.
    if can_sister {
        let own_root = cover.vines[vi].root;
        let mut found: Option<(Site, usize)> = None;
        'members: for &(s, d, _) in &walk {
            if d < vc.sister_min_dist {
                continue;
            }
            let f = cover.faces[s as usize].face;
            for site in root_sites(c, f).into_iter().flatten() {
                if site != own_root
                    && !cover.rt.roots.contains_key(&site)
                    && view.material_at(site.x as i64, site.y, site.z) == Material::Soil
                    && view.is_support(site.x as i64, site.y, site.z)
                {
                    found = Some((site, s as usize));
                    break 'members;
                }
            }
        }
        if let Some((site, root_slot)) = found {
            root_sister(cover, c, vi, site, root_slot, vc, tick, ledger);
            return;
        }
    }

    if can_spread {
        let mut nbuf = std::mem::take(&mut cover.rt.nbuf);
        let mut seen: FxHashSet<Face> = FxHashSet::default();
        let mut targets: Vec<(Face, u32, Face)> = Vec::new();
        for &(s, d, _) in &walk {
            let here = cover.faces[s as usize].face;
            neighbours(c, here, &mut nbuf);
            for &n in &nbuf {
                if !cover.rt.index.contains_key(&n) && seen.insert(n) && cover.eligible_kept(view, n) {
                    targets.push((n, d, here));
                }
            }
        }
        cover.rt.nbuf = nbuf;
        let root_face = cover.vines[vi].root_face;
        for (n, d, from) in targets {
            if spare(cover) < new_cost {
                break;
            }
            cover.vines[vi].reserve -= new_cost;
            book_respired(ledger, e, vc.spread_cost - vc.runner_mass);
            cover.add_face(
                CoveredFace {
                    face: n,
                    owner: id,
                    leafiness: vc.contest_threshold,
                    rooted: n == root_face,
                    spur: SpurPhase::Bare,
                    spur_timer_s: 0.0,
                    visits: 0,
                    nectar: 0.0,
                    fruit: 0.0,
                },
                d + 1,
                Some(from),
            );
            ledger.vine_faces_spread += 1;
            ledger.vine_foliage_built += vc.contest_threshold * vc.leaf_mass;
        }
    }
}

/// What [`spread`] reads for one vine that can pay for a face or a sister, read ahead of the
/// vines' turns (PLANT-THREADS): its walk from the root, the sister it would root, or else
/// the bare faces it would take, in the order it would take them.
struct SpreadPlan {
    walk: Vec<(u32, u32, Option<Face>)>,
    sister: Option<(Site, usize)>,
    can_spread: bool,
    targets: Vec<(Face, u32, Face)>,
    /// VINE-SLOPE: the slope verdicts it read that the cover did not keep yet, for
    /// [`Runtime::steep`].
    fresh: Vec<(Face, bool)>,
}

/// [`Cover::walk`] over a cover that is only read: the same faces in the same order, the
/// visits kept in `seen` and not in the cover's own stamps.
#[allow(clippy::too_many_arguments)]
fn walk_read(
    faces: &[CoveredFace],
    index: &FxHashMap<Face, u32>,
    c: &WorldConfig,
    start: usize,
    owner: VineId,
    seen: &mut FxHashSet<u32>,
    nbuf: &mut Vec<Face>,
    out: &mut Vec<(u32, u32, Option<Face>)>,
) {
    out.clear();
    seen.clear();
    seen.insert(start as u32);
    out.push((start as u32, 0, None));
    let mut head = 0;
    while head < out.len() {
        let (slot, d, _) = out[head];
        head += 1;
        let here = faces[slot as usize].face;
        neighbours(c, here, nbuf);
        for &n in nbuf.iter() {
            if let Some(&ns) = index.get(&n)
                && faces[ns as usize].owner == owner
                && seen.insert(ns)
            {
                out.push((ns, d + 1, Some(here)));
            }
        }
    }
}

/// **The due vines' spread checks, read on the threads** (PLANT-THREADS): for each of `due`,
/// `None` where [`spread`] would return before its walk, else its [`SpreadPlan`]. Empty when
/// there are too few vines to share out: the caller then runs [`spread`] itself.
///
/// A plan reads the vine's own faces and record, which no other vine's spread writes, and
/// two things another vine's spread does write: which faces are covered (a face it takes)
/// and which sites hold a root (a sister it roots). Both only grow while the vines take
/// their turns, so [`spread_planned`] can tell what a plan could not have read.
fn plan_spreads(cover: &Cover, view: &VoxelView<'_>, vc: &VineConfig, due: &[VineId], threads: usize) -> Vec<Option<SpreadPlan>> {
    let groups = step::chunk_count_floor(due.len(), 4 * threads, SPREAD_CHUNK);
    if threads <= 1 || groups <= 1 {
        return Vec::new();
    }
    let c = view.config;
    let per = due.len().div_ceil(groups);
    let (vines, faces, index, roots, aux) = (&cover.vines, &cover.faces, &cover.rt.index, &cover.rt.roots, &cover.rt.aux);
    let kept = &cover.rt.steep;
    let new_cost = vc.spread_cost + vc.contest_threshold * vc.leaf_mass;
    let plans = step::par_map(groups, threads, |g| {
        cubarium_voxel::voxel_spot!("cover.grow.spread.workers", {
            let mut seen: FxHashSet<u32> = FxHashSet::default();
            let mut taken: FxHashSet<Face> = FxHashSet::default();
            let mut nbuf: Vec<Face> = Vec::new();
            due[(g * per).min(due.len())..((g + 1) * per).min(due.len())]
                .iter()
                .map(|&id| {
                    let vi = vine_at(vines, id)?;
                    let v = &vines[vi];
                    let hold = vc.spread_hold * vc.spur_reserve_min * f64::from(aux[vi].faces.max(1));
                    let spare = v.reserve - hold;
                    let (can_spread, can_sister) = (spare >= new_cost, spare >= vc.sister_cost);
                    if !can_spread && !can_sister {
                        return None;
                    }
                    let mut plan = SpreadPlan { walk: Vec::new(), sister: None, can_spread, targets: Vec::new(), fresh: Vec::new() };
                    // [`Cover::walk_vine`]'s start: the root face, while the vine owns it.
                    let Some(&start) = index.get(&v.root_face) else {
                        return Some(plan);
                    };
                    if faces[start as usize].owner != id {
                        return Some(plan);
                    }
                    walk_read(faces, index, c, start as usize, id, &mut seen, &mut nbuf, &mut plan.walk);
                    if can_sister {
                        'members: for &(s, d, _) in &plan.walk {
                            if d < vc.sister_min_dist {
                                continue;
                            }
                            for site in root_sites(c, faces[s as usize].face).into_iter().flatten() {
                                if site != v.root
                                    && !roots.contains_key(&site)
                                    && view.material_at(site.x as i64, site.y, site.z) == Material::Soil
                                    && view.is_support(site.x as i64, site.y, site.z)
                                {
                                    plan.sister = Some((site, s as usize));
                                    break 'members;
                                }
                            }
                        }
                    }
                    if plan.sister.is_none() && can_spread {
                        taken.clear();
                        for &(s, d, _) in &plan.walk {
                            let here = faces[s as usize].face;
                            neighbours(c, here, &mut nbuf);
                            for &n in &nbuf {
                                if !index.contains_key(&n)
                                    && taken.insert(n)
                                    && face_exposed(view, n)
                                    && (n.dir.is_underside()
                                        || kept.get(&n).copied().unwrap_or_else(|| {
                                            let steep = soil_cannot_hold(view, n);
                                            plan.fresh.push((n, steep));
                                            steep
                                        }))
                                {
                                    plan.targets.push((n, d, here));
                                }
                            }
                        }
                    }
                    Some(plan)
                })
                .collect::<Vec<Option<SpreadPlan>>>()
        })
    });
    plans.into_iter().flatten().collect()
}

/// **A vine's spread check off its plan** ([`plan_spreads`]), on its turn: what [`spread`]
/// does, to the bit.
///
/// - The walk is the vine's own faces: no other vine's turn changed them.
/// - A sister's site may have been rooted by a vine before this one: then the plan's search
///   is not this turn's, and [`spread`] runs whole. A site the plan passed over for holding
///   a root still holds it (no root leaves during the turns), so an untaken site found first
///   is still the first.
/// - A bare face of the plan may have been covered by a vine before this one: it is passed
///   over, as [`spread`]'s own search on this turn would never have listed it. A face bare
///   now was bare for the plan, so nothing is missing, and the order is the walk's.
fn spread_planned(cover: &mut Cover, view: &VoxelView<'_>, id: VineId, vc: &VineConfig, tick: u64, ledger: &mut FloraLedger, plan: Option<SpreadPlan>) {
    let Some(mut plan) = plan else {
        return;
    };
    cover.rt.steep.extend(plan.fresh.drain(..));
    if plan.sister.is_some_and(|(site, _)| cover.rt.roots.contains_key(&site)) {
        return spread(cover, view, id, vc, tick, ledger);
    }
    let c = view.config;
    let e = vc.energy_density;
    let Some(vi) = vine_at(&cover.vines, id) else {
        return;
    };
    let new_cost = vc.spread_cost + vc.contest_threshold * vc.leaf_mass;
    let hold = vc.spread_hold * vc.spur_reserve_min * f64::from(cover.rt.aux[vi].faces.max(1));
    // [`Cover::walk_vine`]'s writes: the fresh distances.
    for &(s, d, p) in &plan.walk {
        let x = &mut cover.rt.extra[s as usize];
        x.dist = d;
        x.parent = p;
    }
    if plan.walk.is_empty() {
        return;
    }
    if let Some((site, root_slot)) = plan.sister {
        root_sister(cover, c, vi, site, root_slot, vc, tick, ledger);
        return;
    }
    if plan.can_spread {
        let root_face = cover.vines[vi].root_face;
        for (n, d, from) in plan.targets {
            if cover.rt.index.contains_key(&n) {
                continue;
            }
            if cover.vines[vi].reserve - hold < new_cost {
                break;
            }
            cover.vines[vi].reserve -= new_cost;
            book_respired(ledger, e, vc.spread_cost - vc.runner_mass);
            cover.add_face(
                CoveredFace {
                    face: n,
                    owner: id,
                    leafiness: vc.contest_threshold,
                    rooted: n == root_face,
                    spur: SpurPhase::Bare,
                    spur_timer_s: 0.0,
                    visits: 0,
                    nectar: 0.0,
                    fruit: 0.0,
                },
                d + 1,
                Some(from),
            );
            ledger.vine_faces_spread += 1;
            ledger.vine_foliage_built += vc.contest_threshold * vc.leaf_mass;
        }
    }
}

/// Root a sister of vine `vi` on `site`, its root arch on the face in `root_slot`. It takes
/// the faces strictly nearer its root than the parent's along the parent's cover.
#[allow(clippy::too_many_arguments)]
fn root_sister(
    cover: &mut Cover,
    c: &WorldConfig,
    vi: usize,
    site: Site,
    root_slot: usize,
    vc: &VineConfig,
    tick: u64,
    ledger: &mut FloraLedger,
) {
    let parent = cover.vines[vi];
    let id = cover.next_vine;
    cover.next_vine += 1;
    cover.vines[vi].reserve -= vc.sister_cost;
    let root_face = cover.faces[root_slot].face;
    cover.add_vine(Vine {
        id,
        lineage: parent.lineage,
        root: site,
        root_face,
        water: 0.0,
        drank_m3: 0.0,
        reserve: vc.sister_cost,
        dormant: false,
        dry_s: 0.0,
        wet_s: 0.0,
        born_tick: tick,
        last_step_tick: tick,
        mineral: 0.0,
    });
    let sister_vi = cover.vines.len() - 1;
    // The parent's distances are fresh from this check's walk.
    let mut walk = Vec::new();
    cover.walk(c, root_slot, parent.id, &mut walk);
    for (s, d, p) in walk {
        let s = s as usize;
        if d < cover.rt.extra[s].dist {
            cover.set_owner(s, id);
            cover.rt.aux[vi].faces -= 1;
            cover.rt.aux[sister_vi].faces += 1;
            let x = &mut cover.rt.extra[s];
            x.dist = d;
            x.parent = p;
        }
    }
    cover.faces[root_slot].rooted = true;
    cover.mark_dirty(parent.id);
    cover.mark_dirty(id);
    ledger.vine_sisters += 1;
}

// ------------------------------------------------------------------ the public verbs

/// **One latticevine seed** (roster mechanics fix 3): the organic matter a seed needs to
/// found a vine on one face — a runner and leaf up to `contest_threshold`, what a spread
/// pays to cover a new face — the vine's counterpart of a stand seed's package
/// (`alive_min / w_frac`).
pub fn vine_seed_package(vc: &VineConfig) -> f64 {
    vc.runner_mass + vc.contest_threshold * vc.leaf_mass
}

impl Flora {
    /// **LOAD-EQUAL: index a decoded cover** ([`crate::snapshot`]'s load): the working indexes
    /// and the blooms built as the plants' first step would build them, so that a reader before
    /// that step (the animals' first tick after a load: [`Cover::bloom_of`],
    /// [`Cover::bloom_slots`]) gets the answers a layer never saved gives. Until FIRST-TICK the
    /// first step built them; a decoded layer read before it named every flower face its own
    /// bloom. One pass over the faces (the index) and one regrouping of each root cube's faces
    /// (the blooms): the work the first step did, moved to the load.
    pub(crate) fn index_cover_after_load(&mut self) {
        self.cover.ensure_built(self.config.vine_bloom_shape());
    }
}

impl Flora {
    /// **A banked vine seed comes up** (roster mechanics fix 3), at its site's bank check:
    /// with at least one whole seed ([`vine_seed_package`]) banked on `site`, a soil
    /// support face that holds no vine root, and a face beside it a vine can root on (a
    /// wall foot, then a ledge lip: the founders' candidates, the first eligible and
    /// unowned in a fixed order), the whole lot founds a new vine there — its runner, leaf
    /// up to leafiness 1 and the rest as reserve. A transfer inside the plant layer, so
    /// nothing is booked in; the lot's mineral goes to the site's pool (a vine holds
    /// none). `false` leaves the lot banked.
    pub(crate) fn germinate_vine_seed(&mut self, world: &World, site: Site) -> bool {
        let view = world.view();
        let c = view.config;
        let Ok(gi) = self.ground.binary_search_by_key(&site, |g| g.site) else {
            return false;
        };
        let Some(lot) = self.ground[gi].vine_seeds else {
            return false;
        };
        let vc = self.config.latticevine.clone();
        if lot.organic < vine_seed_package(&vc) - 1e-15
            || site.x >= c.width
            || !view.is_support(i64::from(site.x), site.y, site.z)
            || view.material_at(i64::from(site.x), site.y, site.z) != Material::Soil
        {
            return false;
        }
        self.cover.ensure_built(self.config.vine_bloom_shape());
        if self.cover.rt.roots.contains_key(&site) {
            return false;
        }
        let ok = |cover: &Cover, f: Face| face_eligible(&view, f) && !cover.rt.index.contains_key(&f) && root_adjacent(c, site, f);
        let mut first = None;
        for d in FaceDir::SIDES {
            let o = d.offset();
            if let Some((wx, wy, wz)) = step_voxel(c, site.x, site.y + 1, site.z, (-o.0, -o.1, -o.2)) {
                let f = Face::new(wx, wy, wz, d);
                if ok(&self.cover, f) {
                    first = Some(f);
                    break;
                }
            }
        }
        if first.is_none() {
            first = FaceDir::SIDES
                .into_iter()
                .map(|d| Face::new(site.x, site.y, site.z, d))
                .find(|&f| ok(&self.cover, f));
        }
        let Some(first) = first else {
            return false;
        };
        // Not a take: the change list begins afresh (FAUNA-MAPS M2). Only when a vine comes up
        // (PLANT-SPREAD D): a spread step checks banked lots every tick, and a refused one
        // moved nothing.
        self.crowns.touched.restart();
        let leafiness = ((lot.organic - vc.runner_mass) / vc.leaf_mass).clamp(0.0, 1.0);
        let reserve = (lot.organic - vc.runner_mass - leafiness * vc.leaf_mass).max(0.0);
        let cover: &mut Cover = &mut self.cover;
        let id = cover.next_vine;
        cover.next_vine += 1;
        let lineage = cover.next_lineage;
        cover.next_lineage += 1;
        cover.add_vine(Vine {
            id,
            lineage,
            root: site,
            root_face: first,
            water: 0.0,
            drank_m3: 0.0,
            reserve,
            dormant: false,
            dry_s: 0.0,
            wet_s: 0.0,
            born_tick: self.tick,
            last_step_tick: self.tick,
            mineral: 0.0,
        });
        cover.add_face(
            CoveredFace {
                face: first,
                owner: id,
                leafiness,
                rooted: true,
                spur: SpurPhase::Bare,
                spur_timer_s: 0.0,
                visits: 0,
                nectar: 0.0,
                fruit: 0.0,
            },
            0,
            None,
        );
        let g = &mut self.ground[gi];
        g.mineral += lot.mineral;
        g.vine_seeds = None;
        self.ledger.vine_births += 1;
        true
    }

    /// Root a founder vine on `seed.root` covering `seed.first` at leafiness 1, rooted,
    /// with `seed.reserve`; its organic matter booked as `seeded_*_in`. Refused (`None`)
    /// when the root is not a support face or already holds a vine root, or `first` is not
    /// eligible, is owned, or is not next to the root (the module doc's root relation). A
    /// stand on the same site is no obstacle.
    pub fn seed_vine(&mut self, world: &World, seed: VineSeed) -> Option<VineId> {
        // Not a take: the change list begins afresh (FAUNA-MAPS M2).
        self.crowns.touched.restart();
        let view = world.view();
        let c = view.config;
        let cover: &mut Cover = &mut self.cover;
        cover.ensure_built(self.config.vine_bloom_shape());
        let vc = &self.config.latticevine;
        let root = seed.root;
        if root.x >= c.width
            || !view.is_support(root.x as i64, root.y, root.z)
            || cover.rt.roots.contains_key(&root)
            || !face_eligible(&view, seed.first)
            || cover.rt.index.contains_key(&seed.first)
            || !root_adjacent(c, root, seed.first)
            || !(seed.reserve.is_finite() && seed.reserve >= 0.0)
        {
            return None;
        }
        let id = cover.next_vine;
        cover.next_vine += 1;
        let lineage = match seed.lineage {
            Some(l) => {
                cover.next_lineage = cover.next_lineage.max(l + 1);
                l
            }
            None => {
                let l = cover.next_lineage;
                cover.next_lineage += 1;
                l
            }
        };
        cover.add_vine(Vine {
            id,
            lineage,
            root,
            root_face: seed.first,
            water: 0.0,
            drank_m3: 0.0,
            reserve: seed.reserve,
            dormant: false,
            dry_s: 0.0,
            wet_s: 0.0,
            born_tick: self.tick,
            last_step_tick: self.tick,
            mineral: 0.0,
        });
        let cf = CoveredFace {
            face: seed.first,
            owner: id,
            leafiness: 1.0,
            rooted: true,
            spur: SpurPhase::Bare,
            spur_timer_s: 0.0,
            visits: 0,
            nectar: 0.0,
            fruit: 0.0,
        };
        let organic = seed.reserve + cf.organic(vc);
        cover.add_face(cf, 0, None);
        self.ledger.seeded_organic_in += organic;
        self.ledger.seeded_energy_in += vc.energy_density * organic;
        self.ledger.vine_births += 1;
        Some(id)
    }

    /// Hand-built cover for founders and fixtures: extend `vine` onto `face` at
    /// `leafiness`, its runner and leaf booked as `seeded_*_in`. Refused when `face` is not
    /// eligible, is owned, or is not cover-adjacent to a face `vine` already owns.
    pub fn cover_face(&mut self, world: &World, vine: VineId, face: Face, leafiness: f64) -> bool {
        // Not a take: the change list begins afresh (FAUNA-MAPS M2).
        self.crowns.touched.restart();
        let view = world.view();
        let c = view.config;
        let cover: &mut Cover = &mut self.cover;
        cover.ensure_built(self.config.vine_bloom_shape());
        let vc = &self.config.latticevine;
        let Some(vi) = vine_at(&cover.vines, vine) else {
            return false;
        };
        if !leafiness.is_finite()
            || !face_eligible(&view, face)
            || cover.rt.index.contains_key(&face)
        {
            return false;
        }
        let mut nbuf = Vec::new();
        neighbours(c, face, &mut nbuf);
        let mut via: Option<(u32, Face)> = None;
        for &n in &nbuf {
            if let Some(s) = cover.slot_of(n)
                && cover.faces[s].owner == vine
            {
                let d = cover.rt.extra[s].dist;
                if via.is_none_or(|(vd, _)| d < vd) {
                    via = Some((d, n));
                }
            }
        }
        let Some((d, from)) = via else {
            return false;
        };
        let cf = CoveredFace {
            face,
            owner: vine,
            leafiness: leafiness.clamp(0.0, 1.0),
            rooted: face == cover.vines[vi].root_face,
            spur: SpurPhase::Bare,
            spur_timer_s: 0.0,
            visits: 0,
            nectar: 0.0,
            fruit: 0.0,
        };
        let organic = cf.organic(vc);
        cover.add_face(cf, d.saturating_add(1), Some(from));
        self.ledger.seeded_organic_in += organic;
        self.ledger.seeded_energy_in += vc.energy_density * organic;
        true
    }

    /// A grazer's bite: thin `face`'s leafiness by up to `want` organic units of leaf and
    /// return what was taken, booked as `consumed_*_out`. The runner stays and the face
    /// stays owned. `None` when the face is not covered or holds no leaf.
    pub fn crop(&mut self, face: Face, want: f64) -> Option<Taken> {
        if !(want > 0.0) || !want.is_finite() {
            return None;
        }
        let vc = &self.config.latticevine;
        let cover: &mut Cover = &mut self.cover;
        cover.ensure_built(self.config.vine_bloom_shape());
        let s = cover.slot_of(face)?;
        self.crowns.touched.face(s);
        let f = &mut cover.faces[s];
        let leaf = f.leafiness * vc.leaf_mass;
        if !(leaf > 0.0) {
            return None;
        }
        let before = f.leafiness;
        let owner = f.owner;
        let took = if want >= leaf {
            f.leafiness = 0.0;
            leaf
        } else {
            f.leafiness = (leaf - want) / vc.leaf_mass;
            want
        };
        if before >= vc.contest_threshold && f.leafiness < vc.contest_threshold && !f.rooted {
            cover.contest_queue.push(face);
        }
        let fraction = vc.mineral_fraction;
        let energy = vc.energy_density * took;
        let mineral = self.vine_mineral_out(owner, fraction * took);
        let taken = Taken {
            organic: took,
            mineral,
            energy,
        };
        self.ledger.vine_foliage_taken += took;
        Some(self.book_vine_consumed(taken))
    }

    /// Drink up to `want` of `face`'s nectar. `None` unless the face is in flower with
    /// nectar left. Booked as `consumed_*_out`.
    pub fn take_nectar(&mut self, face: Face, want: f64) -> Option<Taken> {
        self.take_spur(face, want, SpurPhase::Flower)
    }

    /// Eat up to `want` of `face`'s beads. `None` unless the face is in fruit with beads
    /// left. Booked as `consumed_*_out`.
    pub fn take_fruit(&mut self, face: Face, want: f64) -> Option<Taken> {
        self.take_spur(face, want, SpurPhase::Fruit)
    }

    /// **A sip across a patch** (VINE-C, Wrysk 2026-10-09: option C): up to `want` of the
    /// nectar of every face in `faces` that is in flower, drawn from each in proportion to
    /// what it holds, so a mouth reaching several small faces drinks as from one face of their
    /// total. `None` when none of them holds nectar.
    pub fn take_nectar_patch(&mut self, faces: &[Face], want: f64) -> Option<Taken> {
        self.take_spur_patch(faces, want, SpurPhase::Flower)
    }

    /// **A bite across a patch** (VINE-C): up to `want` of the beads of every face in
    /// `faces` that is in fruit, drawn from each in proportion to what it holds. `None` when
    /// none of them holds fruit.
    pub fn take_fruit_patch(&mut self, faces: &[Face], want: f64) -> Option<Taken> {
        self.take_spur_patch(faces, want, SpurPhase::Fruit)
    }

    /// What `face` holds of `phase`'s product (nectar in flower, beads in fruit); 0 in any
    /// other phase or off the cover.
    pub fn spur_stock(&self, face: Face, phase: SpurPhase) -> f64 {
        self.cover.face(face).map_or(0.0, |f| match (f.spur, phase) {
            (SpurPhase::Flower, SpurPhase::Flower) => f.nectar,
            (SpurPhase::Fruit, SpurPhase::Fruit) => f.fruit,
            _ => 0.0,
        })
    }

    /// **A fixture's spur** (tests and studies, VINE-C): put covered `face` at the start of
    /// `phase` (flower or fruit) holding `stock` of its product, nectar or beads — the face's
    /// old product taken out and the new one booked as seeded (`seeded_*_in`), so the ledger
    /// still closes. `false`, changing nothing, off the cover or for another phase.
    #[doc(hidden)]
    pub fn set_spur(&mut self, face: Face, phase: SpurPhase, stock: f64) -> bool {
        if !matches!(phase, SpurPhase::Flower | SpurPhase::Fruit) || !(stock >= 0.0) || !stock.is_finite() {
            return false;
        }
        let e = self.config.latticevine.energy_density;
        let length = if phase == SpurPhase::Flower { self.config.latticevine.flower_s } else { self.config.latticevine.fruit_s };
        let cover: &mut Cover = &mut self.cover;
        cover.ensure_built(self.config.vine_bloom_shape());
        let Some(s) = cover.slot_of(face) else {
            return false;
        };
        self.crowns.touched.restart();
        let f = &mut cover.faces[s];
        let old = f.nectar + f.fruit;
        f.spur = phase;
        // The phase's whole length to run.
        f.spur_timer_s = length;
        f.visits = 0;
        f.nectar = if phase == SpurPhase::Flower { stock } else { 0.0 };
        f.fruit = if phase == SpurPhase::Fruit { stock } else { 0.0 };
        if let Some(flowers) = cover.rt.flower_slots.get_mut() {
            if f.in_flower() { flowers.insert(s as u32); } else { flowers.remove(&(s as u32)); }
        }
        if let Some(flowers) = cover.rt.flower_phase_slots.get_mut() {
            if f.spur == SpurPhase::Flower { flowers.insert(s as u32); } else { flowers.remove(&(s as u32)); }
        }
        let net = stock - old;
        self.ledger.seeded_organic_in += net;
        self.ledger.seeded_energy_in += e * net;
        true
    }

    fn take_spur_patch(&mut self, faces: &[Face], want: f64, phase: SpurPhase) -> Option<Taken> {
        if !(want > 0.0) || !want.is_finite() {
            return None;
        }
        self.cover.ensure_built(self.config.vine_bloom_shape());
        let mut seen: Vec<Face> = Vec::with_capacity(faces.len());
        let mut held: Vec<(Face, f64)> = Vec::with_capacity(faces.len());
        for &f in faces {
            if seen.contains(&f) {
                continue;
            }
            seen.push(f);
            let s = self.spur_stock(f, phase);
            if s > 0.0 {
                held.push((f, s));
            }
        }
        let total: f64 = held.iter().map(|h| h.1).sum();
        if !(total > 0.0) {
            return None;
        }
        let share = (want / total).min(1.0);
        let mut sum = Taken::default();
        for (f, s) in held {
            // All of it at a share of 1, so a full draw empties every face exactly.
            let ask = if share >= 1.0 { s } else { s * share };
            if let Some(t) = self.take_spur(f, ask, phase) {
                sum.organic += t.organic;
                sum.mineral += t.mineral;
                sum.energy += t.energy;
            }
        }
        (sum.organic > 0.0).then_some(sum)
    }

    /// **A pollinator's visit** to `face`'s flower (FLOWER-FRUIT): counted on the face while
    /// it is in flower, toward the bunch it sets ([`VineConfig::pollination_visits`]), and
    /// in `FloraLedger::flower_visits`. `false`, booking nothing, unless the face is in
    /// flower.
    ///
    /// POLLINATION ([`VineConfig::faces_per_bloom`]): the visit is to the face's whole bloom. Every
    /// face of it in flower counts the one visit, and the ledger books one visit. A caller
    /// visiting several faces of one bloom at once visits the bloom once
    /// ([`Cover::bloom_of`]).
    pub fn visit_face(&mut self, face: Face) -> bool {
        let cover: &mut Cover = &mut self.cover;
        cover.ensure_built(self.config.vine_bloom_shape());
        let Some(s) = cover.slot_of(face) else {
            return false;
        };
        if cover.faces[s].spur != SpurPhase::Flower {
            return false;
        }
        for m in cover.bloom_slots(face) {
            let f = &mut cover.faces[m];
            if f.spur == SpurPhase::Flower {
                f.visits = f.visits.saturating_add(1);
                self.crowns.touched.face(m);
            }
        }
        self.ledger.flower_visits[1] += 1;
        true
    }

    fn take_spur(&mut self, face: Face, want: f64, phase: SpurPhase) -> Option<Taken> {
        if !(want > 0.0) || !want.is_finite() {
            return None;
        }
        let e = self.config.latticevine.energy_density;
        let cover: &mut Cover = &mut self.cover;
        cover.ensure_built(self.config.vine_bloom_shape());
        let s = cover.slot_of(face)?;
        self.crowns.touched.face(s);
        let f = &mut cover.faces[s];
        if f.spur != phase {
            return None;
        }
        let stock = match phase {
            SpurPhase::Flower => &mut f.nectar,
            _ => &mut f.fruit,
        };
        if !(*stock > 0.0) {
            return None;
        }
        let took = if want >= *stock {
            std::mem::replace(stock, 0.0)
        } else {
            *stock -= want;
            want
        };
        let owner = f.owner;
        if !f.in_flower() {
            if let Some(flowers) = cover.rt.flower_slots.get_mut() { flowers.remove(&(s as u32)); }
        }
        let mineral = self.vine_mineral_out(owner, self.config.latticevine.mineral_fraction * took);
        let taken = Taken {
            organic: took,
            mineral,
            energy: e * took,
        };
        Some(self.book_vine_consumed(taken))
    }

    /// Up to `want` of mineral out of vine `owner`'s store (all it holds when that is
    /// less): what an eaten product carries.
    fn vine_mineral_out(&mut self, owner: VineId, want: f64) -> f64 {
        let Some(vi) = vine_at(&self.cover.vines, owner) else {
            return 0.0;
        };
        let v = &mut self.cover.vines[vi];
        let m = want.max(0.0).min(v.mineral);
        v.mineral -= m;
        m
    }

    fn book_vine_consumed(&mut self, taken: Taken) -> Taken {
        self.ledger.consumed_organic_out += taken.organic;
        self.ledger.consumed_mineral_out += taken.mineral;
        self.ledger.consumed_energy_out += taken.energy;
        taken
    }

    /// Root [`VineConfig::founder_count`] founder vines on a fresh world (the floor's area
    /// times [`VineConfig::founders_per_m2`], at least [`VineConfig::founders`]), each with
    /// [`VineConfig::founder_reserve`]: on soil support faces at the **foot** of a wall at
    /// least three faces tall, or on the **lip** of a soil ledge with at least two faces of
    /// drop below it (a stepped slope's risers count, joined by [`stair_up`]). The
    /// **biggest lit open walls first** (plants-flowering-vines 2026-10-03): each
    /// candidate carries the lit area of the open wall its first face is part of — the
    /// eligible faces joined to it in its own plane, each weighted by its [`face_light`]
    /// ([`wall_lit_area`]) — and the world seed's shuffle only breaks ties. (Before, the
    /// rank was a wall's height counted up stair risers too, so a long stepped slope beat
    /// every sheer face: on the desktop terrarium no founder took any of the big open
    /// walls.) Kept
    /// [`VineConfig::founder_spacing`] voxels apart, and [`VineConfig::founder_spread_m`]
    /// of floor apart while the walls allow it (a second pass fills the rest at the
    /// spacing alone). Returns how many rooted.
    pub fn seed_vine_founders(&mut self, world: &World) -> usize {
        // Not a take: the change list begins afresh (FAUNA-MAPS M2).
        self.crowns.touched.restart();
        let view = world.view();
        let c = view.config;
        let area = f64::from(c.width) * f64::from(c.depth) * c.voxel_m * c.voxel_m;
        let want = self.config.latticevine.founder_count(area);
        if want == 0 {
            return 0;
        }
        let ok = |f: Face| face_eligible(&view, f);
        // The next eligible face up from `f`, straight up the wall or up a stair.
        let up = |f: Face| {
            step_voxel(c, f.x, f.y, f.z, (0, 1, 0))
                .map(|(x, y, z)| Face::new(x, y, z, f.dir))
                .filter(|&n| ok(n))
                .or_else(|| stair_up(c, f).filter(|&n| ok(n)))
        };
        let mut candidates: Vec<(Site, Face, f64)> = Vec::new();
        for z in 0..c.depth {
            for x in 0..c.width {
                for y in view.supports_in_column(x as i64, z) {
                    if view.material_at(x as i64, y, z) != Material::Soil {
                        continue;
                    }
                    let s = Site { x, y, z };
                    for d in FaceDir::SIDES {
                        let o = d.offset();
                        // Foot: the wall voxel beside the air over `s`, looking back at it.
                        // At least three faces tall, counting a stepped slope's risers.
                        if let Some((wx, wy, wz)) = step_voxel(c, x, y + 1, z, (-o.0, -o.1, -o.2))
                            && ok(Face::new(wx, wy, wz, d))
                            && up(Face::new(wx, wy, wz, d)).and_then(up).is_some()
                        {
                            let f = Face::new(wx, wy, wz, d);
                            candidates.push((s, f, 0.0));
                        }
                        // Lip: the ledge's own side, with a drop below it, straight or
                        // down a stair.
                        let lip = Face::new(x, y, z, d);
                        if y >= 1
                            && ok(lip)
                            && (ok(Face::new(x, y - 1, z, d))
                                || stair_down(c, lip).is_some_and(|n| ok(n)))
                        {
                            candidates.push((s, lip, 0.0));
                        }
                    }
                }
            }
        }
        if candidates.is_empty() {
            return 0;
        }
        // Each candidate's wall: its lit open area, one walk per wall.
        {
            let vc = &self.config.latticevine;
            let mut sky: Vec<(Site, f64)> = Vec::new();
            let mut wall_of: FxHashMap<Face, usize> = FxHashMap::default();
            let mut areas: Vec<f64> = Vec::new();
            for cand in &mut candidates {
                let w = match wall_of.get(&cand.1) {
                    Some(&w) => w,
                    None => {
                        let (faces, area) = wall_lit_area(&view, vc, cand.1, &mut sky);
                        let w = areas.len();
                        areas.push(area);
                        for f in faces {
                            wall_of.insert(f, w);
                        }
                        w
                    }
                };
                cand.2 = areas[w];
            }
        }
        // A keyed shuffle, then the biggest lit wall first — the sort is stable, so the
        // shuffle breaks the ties — then the first that keep their distance.
        let mut rng = Rng::keyed(DOMAIN_VINE_FOUNDERS, c.seed, candidates.len() as u64, 0);
        for i in (1..candidates.len()).rev() {
            let j = rng.below(i + 1);
            candidates.swap(i, j);
        }
        candidates.sort_by(|a, b| b.2.total_cmp(&a.2));
        let wrap = c.wrap();
        let spacing = i64::from(self.config.latticevine.founder_spacing);
        let apart = |a: Site, b: Site| {
            let dx = wrap.dx(a.x as i64, b.x as i64);
            let dy = a.y as i64 - b.y as i64;
            let dz = wrap.dz(a.z as i64, b.z as i64);
            dx * dx + dy * dy + dz * dz >= spacing * spacing
        };
        // Floor distance in voxels: `x` wrapped and `z`, height ignored.
        let spread = self.config.latticevine.founder_spread_m / c.voxel_m;
        let spread_apart = |a: Site, b: Site| {
            let dx = wrap.dx(a.x as i64, b.x as i64) as f64;
            let dz = wrap.dz(a.z as i64, b.z as i64) as f64;
            dx * dx + dz * dz >= spread * spread
        };
        let reserve = self.config.latticevine.founder_reserve;
        let mut rooted: Vec<Site> = Vec::new();
        // First spread apart, tallest first; then, if the walls ran out, the rest at the
        // spacing alone.
        let passes: &[bool] = if spread > 0.0 { &[true, false] } else { &[false] };
        for &wide in passes {
            for &(site, first, _) in &candidates {
                if rooted.len() >= want {
                    break;
                }
                if !rooted
                    .iter()
                    .all(|&r| apart(r, site) && (!wide || spread_apart(r, site)))
                {
                    continue;
                }
                if self
                    .seed_vine(
                        world,
                        VineSeed {
                            root: site,
                            first,
                            reserve,
                            lineage: None,
                        },
                    )
                    .is_some()
                {
                    rooted.push(site);
                }
            }
        }
        rooted.len()
    }
}

impl Flora {
    /// **A latticevine painted on `site`** (WORLD-EDIT, `crate::edit`): a founder vine rooted
    /// on the support face `site`, on the first face beside it a vine can root on (a wall
    /// foot, then a ledge lip: the banked seed's order), with the founders' reserve and that
    /// face's leafiness `leafiness` (clamped to `0..=1`), all booked `seeded_*_in`. The vine's
    /// id, or why not: not a soil support face, a vine already rooted there, or no face
    /// beside it to root on.
    pub fn paint_vine(&mut self, world: &World, site: Site, leafiness: f64) -> Result<VineId, String> {
        // Not a take: the change list begins afresh (FAUNA-MAPS M2).
        self.crowns.touched.restart();
        let view = world.view();
        let c = view.config;
        if !leafiness.is_finite() {
            return Err("the amount is not finite".into());
        }
        if site.x >= c.width || site.z >= c.depth || !view.is_support(i64::from(site.x), site.y, site.z) {
            return Err("not a support face".into());
        }
        if view.material_at(i64::from(site.x), site.y, site.z) != Material::Soil {
            return Err("a latticevine roots in soil".into());
        }
        self.cover.ensure_built(self.config.vine_bloom_shape());
        if self.cover.rt.roots.contains_key(&site) {
            return Err("a latticevine is already rooted there".into());
        }
        let ok = |cover: &Cover, f: Face| face_eligible(&view, f) && !cover.rt.index.contains_key(&f) && root_adjacent(c, site, f);
        let mut first = None;
        for d in FaceDir::SIDES {
            let o = d.offset();
            if let Some((wx, wy, wz)) = step_voxel(c, site.x, site.y + 1, site.z, (-o.0, -o.1, -o.2)) {
                let f = Face::new(wx, wy, wz, d);
                if ok(&self.cover, f) {
                    first = Some(f);
                    break;
                }
            }
        }
        if first.is_none() {
            first = FaceDir::SIDES.into_iter().map(|d| Face::new(site.x, site.y, site.z, d)).find(|&f| ok(&self.cover, f));
        }
        let first = first.ok_or("no wall foot or ledge lip beside it for a vine to climb")?;
        let reserve = self.config.latticevine.founder_reserve;
        let id = self
            .seed_vine(world, VineSeed { root: site, first, reserve, lineage: None })
            .ok_or("the cover refused the vine")?;
        let vc = &self.config.latticevine;
        let s = self.cover.slot_of(first).expect("just covered");
        let want = leafiness.clamp(0.0, 1.0);
        let d = (want - self.cover.faces[s].leafiness) * vc.leaf_mass;
        self.cover.faces[s].leafiness = want;
        self.ledger.seeded_organic_in += d;
        self.ledger.seeded_energy_in += vc.energy_density * d;
        Ok(id)
    }

    /// **Every latticevine rooted on `site` taken out** (WORLD-EDIT): its faces, reserve and
    /// mineral booked `removed_*_out`. The vines removed.
    pub fn clear_vines_at(&mut self, site: Site) -> usize {
        // Not a take: the change list begins afresh (FAUNA-MAPS M2).
        self.crowns.touched.restart();
        self.clear_rooted_vines(site)
    }

    pub(crate) fn clear_rooted_vines(&mut self, site: Site) -> usize {
        self.cover.ensure_built(self.config.vine_bloom_shape());
        let vc = self.config.latticevine.clone();
        let e = vc.energy_density;
        let mut n = 0;
        let mut vi = 0;
        while vi < self.cover.vines.len() {
            let v = self.cover.vines[vi];
            if v.root != site {
                vi += 1;
                continue;
            }
            for s in self.cover.slots_of(v.id).into_iter().rev() {
                let cf = self.cover.remove_slot_tracked(s, true);
                for &slot in self.cover.rt.blooms.changed_slots() {
                    self.crowns.touched.face(slot as usize);
                }
                book_removed(&mut self.ledger, e, cf.organic(&vc));
            }
            book_removed(&mut self.ledger, e, v.reserve);
            self.ledger.removed_mineral_out += v.mineral;
            self.cover.remove_vine(vi);
            n += 1;
        }
        n
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for Cover {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "vines"), &self.vines);
        r.vec(&child(p, "faces"), &self.faces);
        r.vec(&child(p, "contest_queue"), &self.contest_queue);
        self.rt.heap_bytes(r, &child(p, "rt"));
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for Runtime {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "extra"), &self.extra);
        r.vec(&child(p, "render paths"), &self.render_paths);
        r.vec(&child(p, "render raw"), &self.render_raw);
        r.vec(&child(p, "aux"), &self.aux);
        r.vec(&child(p, "dirty"), &self.dirty);
        r.vec(&child(p, "nbuf"), &self.nbuf);
        self.wall_columns.heap_bytes(r, &child(p, "wall_columns"));
        self.wall_cells.heap_bytes(r, &child(p, "wall_cells"));
        self.index.heap_bytes(r, &child(p, "index"));
        self.lookup.heap_bytes(r, &child(p, "lookup"));
        self.roots.heap_bytes(r, &child(p, "roots"));
    }
}

cubarium_voxel::heap_struct!(Face {});

#[cfg(test)]
#[test]
fn spread_cover_reports_bloom_changes_against_a_fresh_cut() {
    use crate::BloomShape;
    let wrap = cubarium_voxel::Wrap { width: 8, depth: 8, wrap_z: true };
    let slices = crate::spread::SliceMap::new(2, 0, wrap);
    for shape in [BloomShape::OFF, BloomShape { target: 3.0, root: 8, bunch: 0 }] {
        let mut cover = Cover::default();
        cover.ensure_built(shape);
        cover.slice_by(&slices);
        let mut before = Vec::new();
        for step in 0..40 {
            let stamp = cover.reshapes();
            if step < 24 {
                let face = Face::new(3, step % 4, step / 4, FaceDir::NegX);
                let cf = CoveredFace {
                    face, owner: 1, leafiness: 1.0, rooted: false, spur: SpurPhase::Flower,
                    spur_timer_s: 0.0, visits: 0, nectar: 1.0, fruit: 0.0,
                };
                cover.add_face(cf, 0, None);
            } else {
                cover.remove_slot(step as usize % cover.face_count());
            }
            assert!(cover.reshapes_listed_since(stamp));
            let faces: Vec<_> = cover.faces.iter().map(|f| f.face).collect();
            let mut fresh = crate::bloom::BloomTree::default();
            fresh.rebuild(shape, &faces);
            let after: Vec<_> = faces.iter().enumerate().map(|(i, face)| (*face, fresh.name(i))).collect();
            let changed: Vec<_> = (0..before.len().max(after.len()))
                .filter(|&i| before.get(i) != after.get(i)).map(|i| i as u32).collect();
            let mut reported = cover.take_listed();
            reported.sort_unstable();
            reported.dedup();
            assert_eq!(reported, changed, "edit {step}, shape {shape:?}");
            before = after;
        }
        let stamp = cover.reshapes();
        cover.ensure_built(BloomShape { target: 2.0, root: 4, bunch: 0 });
        assert!(!cover.reshapes_listed_since(stamp));
    }
}

#[cfg(test)]
#[path = "cover_report_indep_tests.rs"]
mod cover_report_indep_tests;

#[cfg(test)]
#[path = "tick_tail_litter_tests.rs"]
mod tick_tail_litter_tests;

#[cfg(test)]
#[path = "tick_tail_litter_indep_tests.rs"]
mod tick_tail_litter_indep_tests;

#[cfg(test)]
#[path = "render_patch_tests.rs"]
mod render_patch_tests;

#[cfg(test)]
#[path = "fruit_rain_vine_tests.rs"]
mod fruit_rain_vine_tests;

#[cfg(test)]
#[path = "vine_litter_tests.rs"]
mod vine_litter_tests;

#[cfg(test)]
#[path = "vine_slope_indep_tests.rs"]
mod vine_slope_indep_tests;
