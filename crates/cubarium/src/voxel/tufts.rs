//! **The ground-cover field drawn as tufts** (GROUNDCOVER-4, plan
//! `design/groundcover-field-plan-2026-10-18.md` §5 option (a), Wrysk's D7): with
//! `flora.groundcover_field` on, springturf, velvetpad and stonecushion live as per-face
//! cover ([`GroundCover`]) instead of stands. This module turns that cover back into
//! stand-shaped **tufts** the renderer draws with today's models, exactly as it draws a
//! stand: model step from the per-occupied-face base, foliage state from its fill, cured
//! colour, wilt and ripe accents from the stock ([`drawn_stand`]).
//!
//! # Placement and thinning
//!
//! Each face holding a cell draws **at most one** tuft, as a face held at most one ground
//! cover stand. A fixed per-face draw `u` in `[0, 1)` ([`face_draw`]) is laid against the
//! cell's covers stacked in species order: the face draws the species whose stretch of
//! `[0, Σ cover)` holds `u`, or nothing past the last. So a species at cover `c` draws on
//! about `c` of its faces (partial cover reads as a partly filled patch), and a small
//! change of cover only flips the faces whose `u` sits at the edge it moved. A face keeps
//! the tuft it draws until its edge has moved [`HOLD`] past `u` (hysteresis), so cover
//! wobbling about a face's draw never flickers it.
//!
//! **The cover read** is the cell's own cover (`radius` 0, the plain version). A radius
//! `r > 0` reads the mean over the `(2r + 1)²` columns around the face instead
//! ([`GroundCover::cover_window`]): the 3×3 / 5×5 average Wrysk asked to be possible, for
//! density variants an art thread may draw later. Only the cover read changes; the stack,
//! the draw and the hold stay.
//!
//! # Identity, fades and change-only
//!
//! A tuft's id is its `(face, species)` ([`tuft_id`]): its model variant, quarter turn and
//! foliage cross-fade key on it, as a stand's do on its id. A tuft that appears or goes
//! grows in or shrinks out through the plant pass (`sink::gpu::plants`), a cure or wake
//! cross-fades through the colour swaps (GLOW-EASE), a foliage state cross-fades — the
//! stands' own fades, so nothing pops.
//!
//! The tuft list is kept between ticks and changed only where the field did: the cells on
//! the field's change log ([`GroundCover::changes_since`]: bites, foundings, clears, and
//! every cell whose rows or grazed class moved at a plant step), and a sweep that re-reads
//! one plant step's share of the cells each update ([`FloraConfig::step_every`]), which
//! catches what the log does not carry (cover, cure, moisture, base) within a plant step.
//! The stand rebuild then restamps only tufts whose drawn signature moved, and the pack
//! uploads only their cells, as for stands.
//!
//! # Covered faces
//!
//! A view with its field drawn as tufts has no field, and a tuft stands on only some of the
//! faces cover grows on. So the tufts also keep **every face the field grows cover on**
//! ([`Tufts::covered`], [`FieldCell::grows_cover`]), changed with the tufts: the renderer
//! hides seed marks there (SEED-MARKS, Wrysk 2026-12-03), with the cover looks on or off.

use std::sync::Arc;

use cubarium_voxel_flora::groundcover::drawn_stand;
use cubarium_voxel_flora::{
    FaceLayer, FieldCell, FieldCursor, FloraConfig, FloraView, GroundCover, Site, Species, Stand,
};

/// The top bit of a tuft's id: flora stand ids count up from 0 and never reach it.
pub const TUFT_ID: u64 = 1 << 63;

/// How far past a face's draw a drawn species' cover edge must move before the face lets
/// its tuft go (in cover, `0..1`): presentation hysteresis, not ecology.
pub const HOLD: f64 = 0.03;

/// A tuft's stable id: [`TUFT_ID`], the face (`x` 24 bits, `y` and `z` 16 each) and the
/// species.
pub fn tuft_id(site: Site, species: Species) -> u64 {
    TUFT_ID
        | (u64::from(site.x & 0xFF_FFFF) << 38)
        | (u64::from(site.y & 0xFFFF) << 22)
        | (u64::from(site.z & 0xFFFF) << 6)
        | species.index() as u64
}

/// Whether `id` names a tuft rather than a flora stand.
pub fn is_tuft(id: u64) -> bool {
    id & TUFT_ID != 0
}

/// Read the support face and species from a picked tuft's draw id.
pub(crate) fn tuft_site_species(id: u64) -> Option<(Site, Species)> {
    if !is_tuft(id) {
        return None;
    }
    let site = Site {
        x: ((id >> 38) & 0xFF_FFFF) as u32,
        y: ((id >> 22) & 0xFFFF) as u32,
        z: ((id >> 6) & 0xFFFF) as u32,
    };
    let species = *Species::ALL.get((id & 0x3F) as usize)?;
    Some((site, species))
}

/// A face's fixed draw in `[0, 1)`: a hash of its site alone.
pub fn face_draw(site: Site) -> f64 {
    let mut z = (u64::from(site.x) << 40) ^ (u64::from(site.y) << 20) ^ u64::from(site.z) ^ 0x7A1F_7E5D_0C0F_E2D1;
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// **Which species a face draws** from its covers, stacked in the order given: the one
/// whose stretch holds `u`, or `None` past the last. `held`, the species the face drew
/// last, keeps it while `u` is within `hold` of its stretch.
pub fn pick(covers: &[(Species, f64)], u: f64, held: Option<Species>, hold: f64) -> Option<Species> {
    let mut lo = 0.0;
    let mut hit = None;
    for &(species, c) in covers {
        let c = c.clamp(0.0, 1.0);
        let hi = lo + c;
        if c > 0.0 {
            if held == Some(species) && u >= lo - hold && u < hi + hold {
                return Some(species);
            }
            if hit.is_none() && u >= lo && u < hi {
                hit = Some(species);
            }
        }
        lo = hi;
    }
    hit
}

/// The tuft `cell` draws, if any: [`pick`] over its covers (the cell's own at `radius` 0,
/// else the window mean), then that stock as a stand ([`drawn_stand`]) with its tuft id.
pub fn tuft_of(
    config: &FloraConfig,
    field: &GroundCover,
    cell: &FieldCell,
    held: Option<Species>,
    radius: u32,
    width: u32,
    depth: u32,
) -> Option<Stand> {
    let mut covers = [(Species::Springturf, 0.0); Species::ALL.len()];
    let mut n = 0;
    for s in cell.stocks.iter().filter(|s| s.cover > 0.0) {
        let c = if radius == 0 { s.cover } else { field.cover_window(cell.site, radius, s.species, width, depth) };
        covers[n] = (s.species, c);
        n += 1;
    }
    let species = pick(&covers[..n], face_draw(cell.site), held, HOLD)?;
    let stock = cell.stock(species)?;
    let mut st = drawn_stand(config, cell, stock);
    st.id = tuft_id(cell.site, species);
    st.place = FaceLayer::Plant;
    Some(st)
}

/// The drawn tufts, kept between updates ([`self`]).
#[derive(Default)]
pub struct Tufts {
    /// The cover read's radius: 0 the cell's own cover, `r` the `(2r + 1)²` mean.
    radius: u32,
    /// Every drawn tuft, sorted by site, one per site, each at [`FaceLayer::Plant`] (the
    /// merge sets its place on a face it shares).
    drawn: Vec<Stand>,
    /// The field's change log as of the last update; `None` re-reads every cell.
    log: Option<FieldCursor>,
    /// The sweep's next site: it walks the cells in site order, wrapping.
    sweep: Option<Site>,
    /// The merged stand list a view hands out ([`Tufts::view`]).
    merged: Vec<Stand>,
    /// SEED-MARKS: every face the field grows cover on ([`FieldCell::grows_cover`]),
    /// sorted; replaced (not changed in place) when a face comes or goes, so a holder of the
    /// last one keeps it.
    covered: Arc<Vec<Site>>,
}

impl Tufts {
    /// Read cover over the `(2r + 1)²` window around each face (0: the face's own).
    pub fn set_radius(&mut self, radius: u32) {
        if radius != self.radius {
            self.radius = radius;
            self.log = None;
        }
    }

    /// Forget everything: the next update re-reads every cell (another world).
    pub fn reset(&mut self) {
        self.drawn.clear();
        self.log = None;
        self.sweep = None;
        self.covered = Arc::default();
    }

    /// The drawn tufts, sorted by site.
    pub fn drawn(&self) -> &[Stand] {
        &self.drawn
    }

    /// **Every face the field grows cover on** as of the last update, sorted by site
    /// ([`FieldCell::grows_cover`]): where a seed mark hides though no tuft stands there.
    /// The same `Arc` until a face comes or goes.
    pub fn covered(&self) -> Arc<Vec<Site>> {
        self.covered.clone()
    }

    /// Bring the tufts up to date with `flora`'s field: the cells on its change log since
    /// the last update and one plant step's share of the sweep (every cell when the log
    /// does not reach back). An empty field draws nothing.
    pub fn update(&mut self, flora: FloraView<'_>, width: u32, depth: u32) {
        let field = flora.field;
        if field.is_empty() {
            self.drawn.clear();
            self.log = Some(field.cursor());
            self.sweep = None;
            if !self.covered.is_empty() {
                self.covered = Arc::default();
            }
            return;
        }
        let mut sites: Vec<Site> = match self.log.and_then(|c| field.changes_since(c)) {
            Some(list) => list.to_vec(),
            None => {
                // Everything, and every tuft or covered face whose cell has gone.
                let mut all: Vec<Site> = field.cells().iter().map(|c| c.site).collect();
                all.extend(self.drawn.iter().map(|t| t.site));
                all.extend(self.covered.iter().copied());
                all
            }
        };
        // The sweep: one plant step's share of the cells in site order from where it stopped
        // (from the first once it passed the last), and every drawn tuft in the same stretch
        // of sites (one whose cell went off the log).
        let share = field.len().div_ceil(flora.config.step_every.max(1) as usize).max(1);
        let begin = self.sweep.and_then(|s| field.sorted_from(s).next()).map(|c| c.site);
        let lo = begin.filter(|&b| field.sorted().next().map(|c| c.site) != Some(b));
        let mut stretch = field.sorted_from(begin.unwrap_or(Site { x: 0, y: 0, z: 0 }));
        sites.extend(stretch.by_ref().take(share).map(|c| c.site));
        let hi = stretch.next().map(|c| c.site);
        let a = lo.map_or(0, |lo| self.drawn.partition_point(|t| t.site < lo));
        let b = hi.map_or(self.drawn.len(), |hi| self.drawn.partition_point(|t| t.site < hi));
        sites.extend(self.drawn[a..b.max(a)].iter().map(|t| t.site));
        self.sweep = hi;
        sites.sort_unstable();
        sites.dedup();

        let updates: Vec<(Site, Option<Stand>)> = sites
            .iter()
            .map(|&site| {
                let held = self
                    .drawn
                    .binary_search_by_key(&site, |t| t.site)
                    .ok()
                    .map(|i| self.drawn[i].species);
                let tuft = field
                    .cell_at(site)
                    .and_then(|c| tuft_of(flora.config, field, c, held, self.radius, width, depth));
                (site, tuft)
            })
            .collect();
        apply(&mut self.drawn, &updates);
        let grows: Vec<(Site, bool)> =
            sites.iter().map(|&site| (site, field.cell_at(site).is_some_and(|c| c.grows_cover(flora.config)))).collect();
        if let Some(next) = covered_after(&self.covered, &grows) {
            self.covered = Arc::new(next);
        }
        self.log = Some(field.cursor());
    }

    /// `flora` with its tufts among its stands ([`merge_into`]) and no field (so nothing
    /// downstream draws it twice). With an empty field, `flora` as it is.
    pub fn view<'a>(&'a mut self, flora: FloraView<'a>, width: u32, depth: u32) -> FloraView<'a> {
        self.view_covered(flora, width, depth).0
    }

    /// [`Tufts::view`] and, when the field was drawn as tufts, the faces it grows cover on
    /// ([`Tufts::covered`]): what the view no longer shows. `None` with an empty field.
    pub fn view_covered<'a>(&'a mut self, flora: FloraView<'a>, width: u32, depth: u32) -> (FloraView<'a>, Option<Arc<Vec<Site>>>) {
        if flora.field.is_empty() {
            return (flora, None);
        }
        self.update(flora, width, depth);
        merge_into(flora.stands, &self.drawn, &mut self.merged);
        (FloraView { stands: &self.merged, field: GroundCover::none(), ..flora }, Some(self.covered.clone()))
    }
}

/// Apply `updates` (sorted by site, distinct) to `drawn` (sorted by site): each site's
/// tuft replaced, added or removed, in one pass.
fn apply(drawn: &mut Vec<Stand>, updates: &[(Site, Option<Stand>)]) {
    if updates.is_empty() {
        return;
    }
    let old = std::mem::take(drawn);
    drawn.reserve(old.len() + updates.len());
    let mut i = 0;
    for (site, tuft) in updates {
        while i < old.len() && old[i].site < *site {
            drawn.push(old[i]);
            i += 1;
        }
        if i < old.len() && old[i].site == *site {
            i += 1;
        }
        if let Some(t) = tuft {
            drawn.push(*t);
        }
    }
    drawn.extend_from_slice(&old[i..]);
}

/// The covered faces `covered` (sorted) with each of `grows` (sorted by site, distinct) set
/// to whether cover grows there; `None` when no face came or went.
fn covered_after(covered: &[Site], grows: &[(Site, bool)]) -> Option<Vec<Site>> {
    if !grows.iter().any(|&(site, now)| covered.binary_search(&site).is_ok() != now) {
        return None;
    }
    let mut out = Vec::with_capacity(covered.len() + grows.len());
    let mut i = 0;
    for &(site, now) in grows {
        while i < covered.len() && covered[i] < site {
            out.push(covered[i]);
            i += 1;
        }
        if i < covered.len() && covered[i] == site {
            i += 1;
        }
        if now {
            out.push(site);
        }
    }
    out.extend_from_slice(&covered[i..]);
    Some(out)
}

/// **Stands and tufts as one list** in `FloraView::stands`' order (`(site, place)`): a
/// tuft on a face with no plant is its plant; on a face whose plant is a stand (a woody
/// recruit in the field) it is the plant beneath ([`FaceLayer::Under`], drawn in front of
/// the trunk as a cover under a crown is), unless that place is taken too, when it is not
/// drawn.
pub fn merge_into(stands: &[Stand], tufts: &[Stand], out: &mut Vec<Stand>) {
    out.clear();
    out.reserve(stands.len() + tufts.len());
    let (mut i, mut j) = (0, 0);
    while i < stands.len() || j < tufts.len() {
        let take_stand = match (stands.get(i), tufts.get(j)) {
            (Some(s), Some(t)) => s.site < t.site,
            (Some(_), None) => true,
            _ => false,
        };
        if take_stand {
            out.push(stands[i]);
            i += 1;
            continue;
        }
        let mut t = tufts[j];
        j += 1;
        let start = i;
        while i < stands.len() && stands[i].site == t.site {
            i += 1;
        }
        let group = &stands[start..i];
        if !group.iter().any(|s| s.place == FaceLayer::Plant) {
            t.place = FaceLayer::Plant;
            out.push(t);
            out.extend_from_slice(group);
        } else if !group.iter().any(|s| s.place == FaceLayer::Under) {
            out.extend_from_slice(group);
            t.place = FaceLayer::Under;
            out.push(t);
        } else {
            out.extend_from_slice(group);
        }
    }
}

#[cfg(test)]
#[path = "tufts_tests.rs"]
mod tests;

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Tufts {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        self.drawn.heap_bytes(r, &child(path, "drawn"));
        self.merged.heap_bytes(r, &child(path, "merged"));
        self.covered.as_ref().heap_bytes(r, &child(path, "covered"));
    }
}
