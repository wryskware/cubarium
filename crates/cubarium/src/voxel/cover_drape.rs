//! **COVER-DRAPE: a tread's ground cover drawn down over the riser below its edge**
//! (`[render.meadow] cover_drape`, off by default: a look nobody has chosen yet).
//!
//! A rolling hillside is one sloped surface that the grid draws as treads and one-voxel risers.
//! Since VINE-SLOPE the risers of gentle ground carry no vine, so they show as bare stripes
//! between grassy treads. Here a covered face (a tread) whose side drops to air, where soil holds
//! at that riser (`VoxelView::soil_holds`, the latticevine's own query and angle), draws its own
//! cover down over the riser: the same species, density and state (green, cured, grazed), so a
//! cured slope drapes straw and a green one green. Walls, where soil cannot hold, are left alone.
//! Drawing only: no simulation state, nothing saved.
//!
//! - [`DrapeReader`], beside the cover reader on the simulation's thread: marks each covered
//!   face's draped sides in its [`super::CoverFace::solid`] word (above the solid mask), the
//!   soil verdicts kept between reads and dropped where the terrain moved (the vine's rule,
//!   `cubarium_voxel_flora::cover::Cover::refresh_slopes`).
//! - [`near_cells`]: the drape's cells at the near level from the tread's own near cells, in
//!   one of two ways ([`CoverDrape::Hang`], [`CoverDrape::Fold`]); the build adds them to the
//!   tread's brick after its own cells, so the lower tread's cells win where they meet.

use cubarium_voxel::registry::CoverDrape;
use cubarium_voxel::{Material, VoxelView};
use cubarium_voxel_flora::Site;
use rustc_hash::{FxHashMap, FxHashSet};

use super::CoverFace;
use super::cover_looks::{Cell, NEAR, face_hash, mix, unit};

/// The four sides a tread can drape over, `(dx, dz)`, in bit order.
pub const SIDES: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// Where the draped sides sit in [`CoverFace::solid`]: four bits above its 36-bit mask.
pub const SHIFT: u32 = 36;
/// [`CoverFace::solid`]'s bit for the fold ([`CoverDrape::Fold`]); clear, the hang.
pub const FOLD: u64 = 1 << 40;

/// The cells the soil verdicts of one terrain move are patched around; a larger move drops
/// them all (the vine's `SLOPE_PATCH_MAX`). A cache size.
const PATCH_MAX: usize = 512;

/// How far a changed cell reaches a face's slope reading: the slope's ball radius, 3.
const REACH: i64 = 3;

/// Whether the mask's side voxel `(dx, 0, dz)` from the support is open.
fn side_open(solid: u64, (dx, dz): (i32, i32)) -> bool {
    (solid >> ((dz + 1) * 3 + (dx + 1))) & 1 == 0
}

/// What one [`DrapeReader::mark`] did, by counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkCounts {
    /// Sides of covered faces open to an unflooded air voxel (each site's once).
    pub candidates: usize,
    /// Of those, the soil verdicts read now (the rest were kept).
    pub read: usize,
    /// Faces' sides marked draped (per face: a site with two species counts twice).
    pub draped: usize,
}

/// **The drape's reader**: the way it draws, and the soil verdicts of the risers it has read.
#[derive(Default)]
pub struct DrapeReader {
    pub way: CoverDrape,
    /// Whether soil holds at each `(support, side)` riser read, kept until the terrain moves
    /// near it; only the last read's risers are kept.
    holds: FxHashMap<(Site, u8), bool>,
    /// The terrain version, world and holding angle the verdicts were read against.
    version: Option<u64>,
    world: Option<u64>,
    hold: Option<u64>,
    /// The last mark's counts.
    pub last: MarkCounts,
}

impl DrapeReader {
    pub fn new(way: CoverDrape) -> DrapeReader {
        DrapeReader { way, ..DrapeReader::default() }
    }

    /// Forget every verdict.
    pub fn reset(&mut self) {
        self.holds.clear();
        self.version = None;
    }

    /// Drop the verdicts the terrain moved under: those within the slope's reach of every cell
    /// that changed solidity since the last read, or every one when the change list does not
    /// reach back, names too many cells, or the world or the holding angle is another.
    fn refresh(&mut self, view: &VoxelView<'_>) {
        let id = view.terrain_cache_key().map(|k| k.0);
        let hold = view.config.soil_hold_deg.to_bits();
        if self.hold != Some(hold) || self.world != id || id.is_none() {
            self.version = None;
        }
        (self.hold, self.world) = (Some(hold), id);
        let version = view.terrain_version;
        if self.version == Some(version) {
            return;
        }
        let flips: Option<Vec<u32>> = self.version
            .and_then(|v| view.terrain_changes_since(v))
            .map(|edits| edits.filter(|e| e.was.is_solid() != e.now.is_solid()).map(|e| e.cell).collect());
        match flips {
            Some(cells) if cells.len() <= PATCH_MAX => {
                let c = view.config;
                let wrap = c.wrap();
                for cell in cells {
                    let (x, y, z) = c.coords(cell as usize);
                    for dz in -REACH..=REACH {
                        let Some(fz) = wrap.z(i64::from(z) + dz) else { continue };
                        for dy in -REACH..=REACH {
                            let fy = i64::from(y) + dy;
                            if fy < 0 || fy >= i64::from(c.height) {
                                continue;
                            }
                            for dx in -REACH..=REACH {
                                let fx = wrap.x(i64::from(x) + dx);
                                for k in 0..4u8 {
                                    self.holds.remove(&(Site { x: fx, y: fy as u32, z: fz }, k));
                                }
                            }
                        }
                    }
                }
            }
            _ => self.holds.clear(),
        }
        self.version = Some(version);
    }

    /// **Mark the draped sides** of `faces` (read from `view`'s world): a side of the support
    /// whose voxel is unflooded air and where soil holds at that riser face. With the way
    /// [`CoverDrape::Off`], nothing is marked and nothing read.
    pub fn mark(&mut self, view: &VoxelView<'_>, faces: &mut [CoverFace]) {
        use rayon::prelude::*;
        self.last = MarkCounts::default();
        if self.way == CoverDrape::Off {
            return;
        }
        self.refresh(view);
        let c = view.config;
        let wrap = c.wrap();
        let front_open = |s: Site, (dx, dz): (i32, i32)| -> bool {
            let Some(z) = wrap.z(i64::from(s.z) + i64::from(dz)) else { return false };
            let i = c.index(i64::from(s.x) + i64::from(dx), s.y, z);
            view.material[i] == Material::Air && view.free[i] < c.standing_support_fill
        };
        // Each face's open sides, and every riser asked once.
        let mut asked: FxHashSet<(Site, u8)> = FxHashSet::default();
        let open: Vec<u8> = faces.iter().map(|cf| {
            let mut bits = 0u8;
            for (k, &side) in SIDES.iter().enumerate() {
                if side_open(cf.solid, side) && front_open(cf.face.site, side) {
                    bits |= 1 << k;
                    asked.insert((cf.face.site, k as u8));
                }
            }
            bits
        }).collect();
        let mut kept: FxHashMap<(Site, u8), bool> = FxHashMap::with_capacity_and_hasher(asked.len(), Default::default());
        let mut missing = Vec::new();
        for key in asked {
            match self.holds.get(&key) {
                Some(&h) => { kept.insert(key, h); }
                None => missing.push(key),
            }
        }
        let read: Vec<((Site, u8), bool)> = missing.par_iter().map(|&(s, k)| {
            let (dx, dz) = SIDES[usize::from(k)];
            ((s, k), view.soil_holds(s.x, s.y, s.z, (i64::from(dx), 0, i64::from(dz))))
        }).collect();
        self.last.candidates = kept.len() + read.len();
        self.last.read = read.len();
        kept.extend(read);
        let fold = if self.way == CoverDrape::Fold { FOLD } else { 0 };
        for (cf, bits) in faces.iter_mut().zip(open) {
            cf.solid &= (1 << SHIFT) - 1;
            let mut draped = 0u64;
            for k in 0..4u8 {
                if bits & (1 << k) != 0 && kept.get(&(cf.face.site, k)).copied().unwrap_or(false) {
                    draped |= 1 << k;
                }
            }
            if draped != 0 {
                self.last.draped += draped.count_ones() as usize;
                cf.solid |= (draped << SHIFT) | fold;
            }
        }
        self.holds = kept;
    }
}

/// A riser cell `(along, down, out)` in eighths as a cell of the tread's frame (from the low
/// corner of the air cell over the face): `along` the edge `0..8`, `down` from the lip (0 the
/// cell just under it, negative above the lip), `out` from the riser's face (0 touching it).
pub fn riser_at(side: usize, along: i32, down: i32, out: i32) -> [i32; 3] {
    let y = -1 - down;
    match side {
        0 => [NEAR + out, y, along],
        1 => [-1 - out, y, along],
        2 => [along, y, NEAR + out],
        _ => [along, y, -1 - out],
    }
}

/// A tread cell's place `(along, toward)` relative to side `side`'s edge: `toward` 7 at the
/// lip, 0 at the far edge.
fn tread_at(side: usize, at: [i32; 3]) -> (i32, i32) {
    match side {
        0 => (at[2], at[0]),
        1 => (at[2], NEAR - 1 - at[0]),
        2 => (at[0], at[2]),
        _ => (at[0], NEAR - 1 - at[2]),
    }
}

/// How many eighths the fold stands out from the riser before its tips turn up.
pub const FOLD_OUT: i32 = 2;

/// **The drape's near cells** over side `side` of the tread at `site`, from the tread's own
/// near cells `tread` (its look's cells at the near level, in its frame), `cover` the share of
/// the face the species covers. Appended to `out` in the tread's frame ([`riser_at`]); cells
/// below the riser or in solid ground are the caller's to drop. A tread drawing nothing drapes
/// nothing.
///
/// - [`CoverDrape::Hang`]: blades over the lip, one cell on the tread's edge then hanging
///   against the riser, in up to eight places along the edge (each present at a chance of
///   `0.9 × cover`), each as long as the tread's cover is tall times `0.45..1` (at most the
///   riser), coloured from the tread's own cells by height: the lip as the tread's roots, the
///   ends as its tips.
/// - [`CoverDrape::Fold`]: the tread's cells turned down over the lip onto the riser (a cell
///   `t` eighths from the lip sits `t` under it), each standing out by its height up to
///   [`FOLD_OUT`] and rising by the rest, in its own colour.
pub fn near_cells(way: CoverDrape, site: Site, side: usize, tread: &[Cell], cover: f32, out: &mut Vec<Cell>) {
    if tread.is_empty() {
        return;
    }
    match way {
        CoverDrape::Off => {}
        CoverDrape::Hang => {
            let tall = tread.iter().map(|c| c.at[1]).max().unwrap_or(0).max(0) + 1;
            let mut ramp: Vec<Option<u32>> = vec![None; tall as usize];
            for c in tread {
                if c.at[1] >= 0 && ramp[c.at[1] as usize].is_none() {
                    ramp[c.at[1] as usize] = Some(c.rgb);
                }
            }
            let mut last = tread[0].rgb;
            let ramp: Vec<u32> = ramp.into_iter().map(|c| {
                last = c.unwrap_or(last);
                last
            }).collect();
            for along in 0..NEAR {
                let h = face_hash(site, 0xD4A9_0000 + (side as u64) * 64 + along as u64);
                if unit(h) >= 0.9 * cover.clamp(0.0, 1.0) {
                    continue;
                }
                let len = ((tall as f32) * (0.45 + 0.55 * unit(mix(h)))).round().clamp(1.0, NEAR as f32) as i32;
                out.push(Cell { at: riser_at(side, along, -1, -1), rgb: ramp[0] });
                for down in 0..len {
                    let t = (((down + 1) * tall) / (len + 1)).min(tall - 1);
                    out.push(Cell { at: riser_at(side, along, down, 0), rgb: ramp[t as usize] });
                }
            }
        }
        CoverDrape::Fold => {
            for c in tread {
                let (along, toward) = tread_at(side, c.at);
                let h = c.at[1].max(0);
                let down = (NEAR - 1 - toward) - (h - FOLD_OUT).max(0);
                out.push(Cell { at: riser_at(side, along, down, h.min(FOLD_OUT)), rgb: c.rgb });
            }
        }
    }
}

/// Near cells (eighths) as cells of scale `s` (cells per voxel, dividing [`NEAR`]): each coarse
/// cell holding any, coloured as the first that fell in it.
pub fn coarsen(cells: &[Cell], s: i32, out: &mut Vec<Cell>) {
    let k = NEAR / s;
    let mut seen: FxHashSet<[i32; 3]> = FxHashSet::default();
    for c in cells {
        let at = c.at.map(|v| v.div_euclid(k));
        if seen.insert(at) {
            out.push(Cell { at, rgb: c.rgb });
        }
    }
}

#[cfg(test)]
#[path = "cover_drape_tests.rs"]
mod tests;
