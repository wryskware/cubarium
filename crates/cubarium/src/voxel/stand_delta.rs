//! The change-only stand rebuild ([`Stands::set_incremental`]).
//!
//! Everything that stamps cells — a stand, a ground mark (log, litter, film, carrion,
//! seed), the vine's plain cells — is a **claimant** holding the parts it would place, its
//! **claims**, exactly as the full rebuild's [`Stands::place`] calls would place them. A
//! claimant is restamped only when what it draws from moved:
//!
//! - a stand with a baked model: its model step, anchor, wilt level, lip, ripeness and,
//!   per foliage layer, the band of fill within which the same cells are kept
//!   ([`ModelSig`]): the stand's raw stocks move every tick, its drawn cells rarely;
//! - a stand without one ([`parts_of`]): every rebuild, since its colours follow its fill;
//! - a ground mark: its presence and, for a seed or film mark, its species or level;
//! - the vine: the face address, density and accent of each cover slot.
//!
//! A cell's part is the claim the full rebuild would leave there: the highest rank, and of
//! equal ranks the one placed last — claimants in the full rebuild's order (stands by
//! site, then logs, litter, film, carrion and seeds by site, then the vine), claims in
//! their own order. A vine claim ranks below every other, as the full rebuild draws the
//! vine only into cells nothing else took. Only the cells some claimant's claims moved on
//! are resolved again; they are [`Stands::dirty`].
//!
//! A style index names one thing for as long as the rebuild keeps it ([`StyleId`]): a model
//! cell key, a stand without a model, a vine density and accent, a mark kind. That is the
//! full rebuild's equivalence — two crown cells continue one canopy exactly when their
//! style indices are equal — kept across rebuilds.

use cubarium_voxel_flora::Site;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;

use crate::sink::gpu::pack_timer::lap;

use super::*;

/// What one style index names in the change-only rebuild, so a style keeps its index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum StyleId {
    /// A stand drawn without a model: its own colours, which follow its fill and wilt.
    Stand(u64),
    /// The vine's plain cells at one density and accent.
    Vine(u8),
    Log,
    Litter,
    Carrion,
    /// A seed mark in one species' colours.
    Seed(u8),
    /// A film mark at one level.
    Film(u8),
}

/// The order a mark kind places in, after every stand; the vine is last.
const LOGS: u64 = 1;
const LITTER: u64 = 2;
const FILM: u64 = 3;
const CARRION: u64 = 4;
const SEEDS: u64 = 5;

/// A site's order within its pass: `Site`'s own order, `(x, y, z)`.
fn site_key(site: Site) -> u64 {
    (u64::from(site.x) << 32) | (u64::from(site.y) << 16) | u64::from(site.z)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Stand,
    Mark,
}

/// The band of a fraction within which a model keeps the same cells: `lo < f ≤ hi`, for
/// the fraction as [`model::keeps`] reads it ([`effective`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Band {
    lo: f64,
    hi: f64,
}

impl Band {
    const ANY: Band = Band {
        lo: f64::NEG_INFINITY,
        hi: f64::INFINITY,
    };

    /// The band around `f` among `thresholds` (a cell is kept iff its threshold `< f`).
    fn around(f: f64, thresholds: impl Iterator<Item = f64>) -> Band {
        let mut b = Band::ANY;
        for t in thresholds {
            if t < f {
                b.lo = b.lo.max(t);
            } else {
                b.hi = b.hi.min(t);
            }
        }
        b
    }

    #[inline]
    fn holds(self, f: f64) -> bool {
        self.lo < f && f <= self.hi
    }
}

/// A fraction as [`model::keeps`] reads it: nothing at or below 0 (or NaN), everything at
/// or above 1, else a cell whose threshold is below it.
#[inline]
fn effective(f: f64) -> f64 {
    if !(f > 0.0) {
        0.0
    } else if f >= 1.0 {
        1.0
    } else {
        f
    }
}

/// What a model stand's stamp read, as far as its cells can tell.
#[derive(Clone, Debug, PartialEq)]
struct ModelSig {
    model: (usize, usize),
    anchor: (i64, u32, u32),
    wilt: u8,
    lip: colours::Lip,
    /// The cured colour drawn, if any: a cure or a wake alone restyles the crown.
    cured: Option<u32>,
    ripe_at: bool,
    foliage: [Band; MAX_FOLIAGE_LAYERS],
    fruit: Band,
    /// The quarter turn the model is drawn at ([`Stands::plant_quarter`]).
    quarter: u8,
    /// The model of the plant over a plant beneath, whose trunk it is drawn in front of,
    /// and its quarter turn.
    over: Option<((usize, usize), u8)>,
    /// A species with foliage states: the state drawn and its fade. Its foliage bands
    /// are then [`Band::ANY`] (the state model is drawn whole), and a fade restamps every
    /// rebuild its blend moves.
    state: Option<model::FoliageTrack>,
    /// The fruit dressed on (BLOOMCROWN-FRUIT), quantised: a restamp per quantum.
    crop: Option<crate::voxel::fruit::FruitDraw>,
}

/// A model's identity: the library slice it is.
fn model_id(cells: &[ModelCell]) -> (usize, usize) {
    (cells.as_ptr() as usize, cells.len())
}

impl ModelSig {
    fn of(cells: &[ModelCell], id: u64, quarter: u8, inp: &ModelInputs, over: Option<(&[ModelCell], u8)>) -> ModelSig {
        let mut foliage = [Band::ANY; MAX_FOLIAGE_LAYERS];
        let thinned = if inp.state.is_some() { 0 } else { MAX_FOLIAGE_LAYERS };
        for (i, band) in foliage.iter_mut().enumerate().take(thinned) {
            let f = effective(inp.foliage[i]);
            *band = Band::around(
                f,
                cells.iter().filter_map(|m| match m.tag {
                    Tag::Foliage(l) | Tag::Drape(l) if usize::from(l) == i => {
                        Some(model::keep_threshold(id, m.offset, l))
                    }
                    _ => None,
                }),
            );
        }
        let fruit = if inp.fruit {
            Band::around(
                effective(inp.ripe),
                cells
                    .iter()
                    .filter(|m| m.tag == Tag::Accent && m.material == model::WARM)
                    .map(|m| model::keep_threshold(id, m.offset, model::FRUIT_LAYER)),
            )
        } else {
            Band::ANY
        };
        ModelSig {
            model: model_id(cells),
            anchor: (inp.anchor.x, inp.anchor.y, inp.anchor.z),
            wilt: inp.wilt,
            lip: inp.lip,
            cured: inp.cured,
            ripe_at: inp.ripe >= model::RIPE_AT,
            foliage,
            fruit,
            quarter,
            over: over.map(|(c, q)| (model_id(c), q)),
            state: inp.state.map(|s| s.track),
            crop: inp.crop,
        }
    }

    /// Whether a stamp of `cells` from `inp` would place what this one did.
    fn holds(&self, cells: &[ModelCell], quarter: u8, inp: &ModelInputs, over: Option<(&[ModelCell], u8)>) -> bool {
        self.model == model_id(cells)
            && self.quarter == quarter
            && self.over == over.map(|(c, q)| (model_id(c), q))
            && self.anchor == (inp.anchor.x, inp.anchor.y, inp.anchor.z)
            && self.wilt == inp.wilt
            && self.lip == inp.lip
            && self.cured == inp.cured
            && self.ripe_at == (inp.ripe >= model::RIPE_AT)
            && self.state == inp.state.map(|s| s.track)
            && self.crop == inp.crop
            && self
                .foliage
                .iter()
                .zip(&inp.foliage)
                .all(|(b, &f)| b.holds(effective(f)))
            && (!inp.fruit || self.fruit.holds(effective(inp.ripe)))
    }
}

struct Claimant {
    kind: Kind,
    order: u64,
    /// The rebuild that last saw it.
    seen: u64,
    claims: Vec<(u32, Part)>,
    sig: Option<ModelSig>,
}

/// The change-only rebuild's state.
#[derive(Default)]
pub(crate) struct Inc {
    claimants: Vec<Claimant>,
    free: Vec<u32>,
    by_stand: FxHashMap<u64, u32>,
    marks: FxHashMap<(u64, Site), u32>,
    vines: VineStamps,
    /// Per grid cell with any claim: `(claimant, claim index)`.
    cell_claims: FxHashMap<u32, Vec<(u32, u32)>>,
    pub(crate) style_ids: FxHashMap<StyleId, u16>,
    /// Set when [`Stands::new_style`] changed a kept style's colours.
    pub(crate) restyled: bool,
    /// Each stamped cell's place in `Stands::stamped`.
    stamp_pos: FxHashMap<u32, u32>,
    /// Each stand claimant's index in this rebuild's `FloraView::stands`.
    pub(crate) k_of_slot: Vec<u32>,
    seen: u64,
    /// Cells some claim moved on this rebuild.
    changed: Vec<u32>,
    pub(crate) dirty: Vec<u32>,
    /// Each ground site's marks last rebuild: log, litter, carrion, seed species + 1.
    ground: Vec<(Site, [u8; 4])>,
    /// Each film mark's site and level last rebuild.
    film: Vec<(Site, u8)>,
    /// The reference walk only ([`Inc::film_every`]): the film marks not yet at their target,
    /// every one visited every rebuild (main's walk before MARKS).
    film_moving: FxHashSet<Site>,
    /// MARKS: the film marks not yet at their target, by site, with the target each was last
    /// read at ([`step_film`]).
    film_easing: Vec<(Site, Option<f32>)>,
    /// MARKS: the flora config the film targets were last read with; a change visits every
    /// moving mark (a target is a function of the stock and the config).
    film_config: Option<cubarium_voxel_flora::FloraConfig>,
    /// MARKS (tests and the `--check-film` probe): visit every moving film mark every rebuild,
    /// as before the schedule. Kept across a reset.
    pub(crate) film_every: bool,
    seed_expiries: BTreeSet<(u64, Site)>,
    ground_tick: u64,
    pub(crate) reset: bool,
    started: bool,
    /// DIG-512: where the terrain's solidity moved since the last rebuild
    /// ([`Stands::terrain_flipped`]): the claimants that could read those cells restamp.
    pub(crate) touch: Option<Touch>,
    /// Each species' model reach ([`Reach`]), of the library it was read off.
    reach: Option<(usize, Vec<Option<Reach>>)>,
    /// RB-PACK: what the stands were at the last rebuild, by index ([`note_stands`]), and per
    /// index whether this rebuild's stand there is the same value; `same_ok` when the rest of
    /// what a stand's drawing reads did not move either (the flora config, the library, the
    /// turn): only then does `same` let a stand skip its inputs ([`stands`]).
    prev: Vec<Stand>,
    pub(crate) same: Vec<bool>,
    pub(crate) same_ok: bool,
    config: Option<cubarium_voxel_flora::FloraConfig>,
    lib_key: usize,
    turn: Option<bool>,
    /// RB-PACK: per index, the claimant slot of the stand there at the last rebuild when it
    /// was drawn by its model ([`NO_FAST`] otherwise), and per slot the plant over a plant
    /// beneath (`species`, wood bits, id) its drawing read ([`over_cells`]).
    fast_slot: Vec<u32>,
    top_of_slot: Vec<Option<(Species, u64, u64)>>,
}

impl Inc {
    /// Vine restamps, vine cells stamped, and distinct cells resolved in the last rebuild.
    pub(super) fn stamp_counts(&self) -> (usize, usize, usize) {
        (usize::from(self.vines.restamped), self.vines.restamped_cells, self.changed.len())
    }

    /// The rebuild's sequence number (one more each rebuild; it starts again with the state).
    pub(crate) fn seq(&self) -> u64 {
        self.seen
    }
}

/// No claimant slot a stand may keep by [`Inc::same`] ([`Inc::fast_slot`]).
const NO_FAST: u32 = u32::MAX;

/// RB-PACK: note which of `flora`'s stands are the same values, at the same index, as at the
/// last rebuild ([`Inc::same`]), and whether the rest of what their drawing reads held.
/// Exact by construction: a stand's model, inputs and foliage discs are functions of its own
/// value, the flora config, the library and the turn (and, for the plant beneath, the plant
/// over it; for a fungus, its neighbours and the terrain; for a glowcap, the ground: those
/// [`stands`] never skips).
fn note_stands(inc: &mut Inc, flora: FloraView<'_>, lib: Option<&ModelLibrary>, turn: bool) {
    let lib_key = lib.map_or(0, |l| l as *const ModelLibrary as usize);
    let config_same = inc.config.as_ref() == Some(flora.config);
    if !config_same {
        inc.config = Some(flora.config.clone());
    }
    inc.same_ok = config_same && inc.lib_key == lib_key && inc.turn == Some(turn);
    inc.lib_key = lib_key;
    inc.turn = Some(turn);
    let n = flora.stands.len();
    inc.same.clear();
    inc.same.reserve(n);
    let have = inc.prev.len().min(n);
    crate::sink::gpu::pack_timer::count!("#stand compares", have);
    for (p, s) in inc.prev[..have].iter_mut().zip(&flora.stands[..have]) {
        let eq = p == s;
        if !eq {
            *p = *s;
        }
        inc.same.push(eq);
    }
    inc.prev.truncate(n);
    inc.prev.extend_from_slice(&flora.stands[have..]);
    inc.same.resize(n, false);
}

/// **STEP3-FLORA: the marks-only rebuild compares no stand.** It stamps no stand
/// ([`Stands::set_marks_only`]), so nothing reads [`Inc::same`] or what [`note_stands`] keeps:
/// they are let go, and a rebuild that draws stands again starts their comparison afresh
/// (every stand read, as after a reset), so no stale `same` can keep a stand.
fn forget_stands(inc: &mut Inc) {
    // Let go of the copies too (a whole stand list's worth), not only their contents.
    inc.prev = Vec::new();
    inc.same = Vec::new();
    inc.fast_slot = Vec::new();
    inc.same_ok = false;
    inc.config = None;
    inc.turn = None;
    crate::sink::gpu::pack_timer::count!("#stand compares", 0);
}

/// **What a terrain edit can move of the stands** (DIG-512). A claimant reads the terrain
/// only as solidity: [`Stands::place`] and [`model::each_plant_cell`] drop a cell where the
/// terrain is solid, and [`drawn_site`] looks for a support face one column round a
/// fungus's site. So a claimant whose claims an edit can move is one whose model, mark or
/// glyph reaches a cell whose solidity flipped: those restamp, and every other keeps its
/// claims — what the rebuild from nothing would have placed for it all the same.
#[derive(Clone, Debug, Default)]
pub(crate) struct Touch {
    /// The flipped cells, `(x, y, z)` with `x` in `0..width`, sorted.
    cells: Vec<(u32, u32, u32)>,
    /// Their bounding boxes per 8³ brick (or coarser), inclusive: `[x0, x1, y0, y1, z0, z1]`.
    boxes: Vec<[i64; 6]>,
    /// All of them: `[y0, y1, z0, z1]`.
    bound: [i64; 4],
}

/// The most flipped cells one rebuild restamps around; past it the rebuild starts again
/// from nothing (as before DIG-512).
pub(crate) const TOUCH_CELLS_MAX: usize = 1 << 18;
/// The most boxes [`Touch`] tests a claimant against before it coarsens them.
const TOUCH_BOXES_MAX: usize = 256;

impl Touch {
    /// Add `cells` (any order, `x` in `0..width`). False when the touch grew past
    /// [`TOUCH_CELLS_MAX`].
    pub(crate) fn add(&mut self, cells: impl IntoIterator<Item = (u32, u32, u32)>) -> bool {
        self.cells.extend(cells);
        self.cells.sort_unstable();
        self.cells.dedup();
        if self.cells.len() > TOUCH_CELLS_MAX {
            return false;
        }
        for shift in [3u32, 5, 7, 9] {
            let mut by: FxHashMap<(u32, u32, u32), [i64; 6]> = FxHashMap::default();
            for &(x, y, z) in &self.cells {
                let (xi, yi, zi) = (i64::from(x), i64::from(y), i64::from(z));
                let b = by.entry((x >> shift, y >> shift, z >> shift)).or_insert([xi, xi, yi, yi, zi, zi]);
                *b = [b[0].min(xi), b[1].max(xi), b[2].min(yi), b[3].max(yi), b[4].min(zi), b[5].max(zi)];
            }
            if by.len() <= TOUCH_BOXES_MAX || shift == 9 {
                let mut boxes: Vec<[i64; 6]> = by.into_values().collect();
                boxes.sort_unstable();
                self.boxes = boxes;
                break;
            }
        }
        self.bound = self.boxes.iter().fold([i64::MAX, i64::MIN, i64::MAX, i64::MIN], |a, b| {
            [a[0].min(b[2]), a[1].max(b[3]), a[2].min(b[4]), a[3].max(b[5])]
        });
        true
    }

    /// Whether a flipped cell may lie in the box `x0..=x1`, `y0..=y1`, `z0..=z1` (`x` on a
    /// ring of `width`, any integers).
    pub(crate) fn hits(&self, width: u32, x: (i64, i64), y: (i64, i64), z: (i64, i64)) -> bool {
        if y.1 < self.bound[0] || y.0 > self.bound[1] || z.1 < self.bound[2] || z.0 > self.bound[3] {
            return false;
        }
        let w = i64::from(width.max(1));
        let span = x.1 - x.0;
        let x0 = x.0.rem_euclid(w);
        self.boxes.iter().any(|b| {
            y.1 >= b[2]
                && y.0 <= b[3]
                && z.1 >= b[4]
                && z.0 <= b[5]
                && (span + 1 >= w || (x0 + span >= b[0] && x0 <= b[1]) || (x0 + span >= b[0] + w && x0 <= b[1] + w))
        })
    }

    /// Whether the cell over `site` (a mark's) flipped.
    fn over(&self, width: u32, site: Site) -> bool {
        let x = site.x % width.max(1);
        self.cells.binary_search(&(x, site.y + 1, site.z)).is_ok()
    }
}

/// How far a species' models reach from their anchor, over every step, variant and
/// foliage state: `r` columns any way (any quarter turn) and `y0..=y1` rows.
#[derive(Clone, Copy, Debug)]
struct Reach {
    r: i64,
    y0: i64,
    y1: i64,
}

fn reaches(lib: &ModelLibrary) -> Vec<Option<Reach>> {
    Species::ALL
        .iter()
        .map(|&sp| {
            let m = lib.plant(sp)?;
            let mut r = Reach { r: 0, y0: 0, y1: 0 };
            for step in &m.steps {
                for cells in step.variants.iter().chain(step.states.iter().flatten()) {
                    for c in cells {
                        r.r = r.r.max(i64::from(c.offset[0]).abs()).max(i64::from(c.offset[2]).abs());
                        r.y0 = r.y0.min(i64::from(c.offset[1]));
                        r.y1 = r.y1.max(i64::from(c.offset[1]));
                    }
                }
            }
            Some(r)
        })
        .collect()
}

/// One change-only rebuild.
pub(super) fn rebuild(s: &mut Stands, view: &VoxelView<'_>, flora: FloraView<'_>, lib: Option<&ModelLibrary>, sites: Option<&[Site]>) {
    let mut inc = s.inc.take().expect("an incremental rebuild");
    if inc.vines.topology.is_some_and(|t| t != view.config.topology) {
        inc.reset = true;
    }
    inc.dirty.clear();
    inc.changed.clear();
    // A rebuild from nothing restamps everything anyway.
    let touch = inc.touch.take().filter(|_| !inc.reset && inc.started);
    // SEED-MARKS: covered faces that moved may hide or show a mark at any site.
    let sites = sites.filter(|_| inc.started && !inc.reset && flora.tick >= inc.ground_tick && !s.covered_moved);
    s.covered_moved = false;
    if inc.reset || !inc.started {
        // From nothing: every cell stamped so far is dirty, every claimant goes.
        for &i in &s.stamped {
            s.grid.set(i as usize, Part::None);
            if !s.owner.is_empty() {
                s.owner.set(i as usize, 0);
            }
        }
        inc.dirty.extend(s.stamped.drain(..));
        let started = std::mem::take(&mut inc.k_of_slot);
        drop(started);
        *inc = Inc {
            started: true,
            dirty: std::mem::take(&mut inc.dirty),
            film_every: inc.film_every,
            ..Inc::default()
        };
        s.styles.clear();
        s.model_tags.clear();
        s.emits.clear();
        s.model_styles.fill(NO_STYLE);
    }
    inc.seen += 1;
    inc.restyled = false;
    let turn = s.turn;
    if s.marks_only {
        forget_stands(&mut inc);
    } else {
        note_stands(&mut inc, flora, lib, turn);
    }
    s.inc = Some(inc);
    lap!("stand same");

    if !s.marks_only {
        stands(s, view, flora, lib, touch.as_ref());
    }
    lap!("stand keys");
    if let Some(sites) = sites {
        marks_at_sites(s, view, flora, touch.as_ref(), sites);
    } else {
        marks(s, view, flora, touch.as_ref());
    }
    s.inc.as_mut().unwrap().ground_tick = flora.tick;
    lap!("marks");
    if s.vine_cells {
        vines(s, view, flora, touch.as_ref());
    }
    lap!("vines");
    resolve(s);
    lap!("resolve");

    // A style table grown far past what is live (stands without a model renaming their
    // colours) starts again next rebuild.
    let inc = s.inc.as_mut().expect("kept");
    if s.styles.len() > 32_768 {
        inc.reset = true;
    }
}

fn inc(s: &mut Stands) -> &mut Inc {
    s.inc.as_mut().expect("an incremental rebuild")
}

/// A claimant slot, new or reused.
fn claimant(inc: &mut Inc, kind: Kind, order: u64) -> u32 {
    let c = Claimant {
        kind,
        order,
        seen: inc.seen,
        claims: Vec::new(),
        sig: None,
    };
    match inc.free.pop() {
        Some(slot) => {
            inc.claimants[slot as usize] = c;
            slot
        }
        None => {
            inc.claimants.push(c);
            (inc.claimants.len() - 1) as u32
        }
    }
}

/// Give `slot` the claims `new`; the cells either set touched are re-resolved. With
/// `force`, the cells are re-resolved even when the claims did not move (a style they
/// name changed its colours).
fn set_claims(inc: &mut Inc, slot: u32, new: Vec<(u32, Part)>, force: bool) {
    let old = std::mem::take(&mut inc.claimants[slot as usize].claims);
    if old == new && !force {
        inc.claimants[slot as usize].claims = old;
        return;
    }
    for &(cell, _) in &old {
        if let Some(list) = inc.cell_claims.get_mut(&cell) {
            list.retain(|&(s, _)| s != slot);
            if list.is_empty() {
                inc.cell_claims.remove(&cell);
            }
        }
        inc.changed.push(cell);
    }
    for (k, &(cell, _)) in new.iter().enumerate() {
        inc.cell_claims.entry(cell).or_default().push((slot, k as u32));
        inc.changed.push(cell);
    }
    inc.claimants[slot as usize].claims = new;
}

fn drop_claimant(inc: &mut Inc, slot: u32) {
    set_claims(inc, slot, Vec::new(), false);
    inc.free.push(slot);
}

/// Collect what `stamp` places, as claims.
fn collect(s: &mut Stands, stamp: impl FnOnce(&mut Stands)) -> Vec<(u32, Part)> {
    s.collect = Some(Vec::new());
    stamp(s);
    s.collect.take().unwrap_or_default()
}

fn stands(s: &mut Stands, view: &VoxelView<'_>, flora: FloraView<'_>, lib: Option<&ModelLibrary>, touch: Option<&Touch>) {
    let seen = inc(s).seen;
    let width = s.width;
    let reach = match (touch, lib) {
        (Some(_), Some(lib)) => {
            let key = lib as *const ModelLibrary as usize;
            let i = inc(s);
            if i.reach.as_ref().is_none_or(|r| r.0 != key) {
                i.reach = Some((key, reaches(lib)));
            }
            i.reach.as_ref().map(|r| r.1.clone())
        }
        _ => None,
    };
    // RB-PACK: a stand the same value at the same index as at the last rebuild, drawn then by
    // its model, keeps its claims without reading its inputs again (they are functions of
    // its value, `note_stands`) — unless a terrain edit reaches the stands this rebuild.
    let fast = touch.is_none() && lib.is_some() && inc(s).same_ok;
    let mut fast_slot = std::mem::take(&mut inc(s).fast_slot);
    let prev_fast = std::mem::take(&mut fast_slot);
    fast_slot.resize(flora.stands.len(), NO_FAST);
    let this_gen = s.foliage_gen;
    let mut fast_n = 0usize;
    // Stand claimants seen this rebuild: when every one kept is, none is gone.
    let mut visited = 0usize;
    for (k, stand) in flora.stands.iter().enumerate() {
        let site = stand.site;
        if fast
            && inc(s).same[k]
            && let Some(&slot) = prev_fast.get(k).filter(|&&slot| slot != NO_FAST)
            && stand.place != cubarium_voxel_flora::FaceLayer::Fungus
            && stand.species != Species::Glowcap
            && (stand.place != cubarium_voxel_flora::FaceLayer::Under
                || inc(s).top_of_slot.get(slot as usize).copied().flatten()
                    == flora.stand_at(site).map(|t| (t.species, t.wood.to_bits(), t.id)))
            && s.foliage_settled(stand.id, this_gen)
        {
            let i = inc(s);
            debug_assert_eq!(i.by_stand.get(&stand.id), Some(&slot));
            if i.k_of_slot.len() <= slot as usize {
                i.k_of_slot.resize(slot as usize + 1, 0);
            }
            i.k_of_slot[slot as usize] = k as u32;
            i.claimants[slot as usize].seen = seen;
            fast_slot[k] = slot;
            fast_n += 1;
            visited += 1;
            continue;
        }
        // In `FloraView::stands`' own order, which the full rebuild places in: by site, then
        // by the stand's place on its face (`Stand::place`: the top plant, its fungus, the
        // plant beneath). Two plants share a face's species layer, so the place and not the
        // species' layer tells them apart. Two bits for the place keep a stand's order
        // under the marks' (`pass << 48`) for any strip narrower than 2^14 voxels.
        let order = (site_key(stand.site) << 2) | stand.place.index() as u64;
        // A fungus with no caps draws nothing: unseen, so its claims go below.
        let drawn = as_drawn(view, flora, stand);
        let stand = match &drawn {
            Drawn::Hidden => continue,
            Drawn::Same => stand,
            Drawn::As(s) => s,
        };
        let i = inc(s);
        let slot = match i.by_stand.get(&stand.id) {
            Some(&slot) => slot,
            None => {
                let slot = claimant(i, Kind::Stand, order);
                i.by_stand.insert(stand.id, slot);
                slot
            }
        };
        if i.k_of_slot.len() <= slot as usize {
            i.k_of_slot.resize(slot as usize + 1, 0);
        }
        i.k_of_slot[slot as usize] = k as u32;
        let c = &mut i.claimants[slot as usize];
        c.seen = seen;
        visited += 1;
        if c.order != order {
            // The face's two plants swapped places: what it claims resolves again in its
            // new order, even if its cells hold.
            c.order = order;
            i.changed.extend(c.claims.iter().map(|&(cell, _)| cell));
        }
        s.placing = slot + 1;
        match lib.and_then(|lib| model_cells(lib, flora, stand).map(|c| (lib, c))) {
            Some((lib, cells)) => {
                let inp = s.model_inputs(lib, flora, stand);
                let over = over_cells(lib, flora, stand);
                let quarter = s.plant_quarter(stand.id);
                let over_turned = over.map(|(c, id)| (c, s.plant_quarter(id)));
                let held = inc(s).claimants[slot as usize]
                    .sig
                    .as_ref()
                    .is_some_and(|sig| sig.holds(cells, quarter, &inp, over_turned));
                // DIG-512: a stand the terrain edit reaches restamps although its inputs held.
                let touched = touch.is_some_and(|t| {
                    let of = |sp: Species| reach.as_ref().and_then(|r| r[sp.index()]);
                    let top = over.and_then(|_| flora.stand_at(stand.site)).and_then(|top| of(top.species));
                    let Some(r) = [of(stand.species), top].into_iter().flatten().reduce(|a, b| Reach {
                        r: a.r.max(b.r),
                        y0: a.y0.min(b.y0),
                        y1: a.y1.max(b.y1),
                    }) else {
                        return true;
                    };
                    let (ax, ay, az) = (inp.anchor.x, i64::from(inp.anchor.y), i64::from(inp.anchor.z));
                    // One cell more each way: a cover cell moved in front of a trunk.
                    let r1 = r.r + 1;
                    let (sx, sy, sz) = (i64::from(site.x), i64::from(site.y), i64::from(site.z));
                    t.hits(width, (ax - r1, ax + r1), (ay + r.y0 - 1, ay + r.y1 + 1), (az - r1, az + r1))
                        // A fungus's drawn face: the support faces one column round its site.
                        || t.hits(width, (sx - 1, sx + 1), (sy, sy + 1), (sz - 1, sz + 1))
                });
                // RB-PACK: what the next rebuild may keep this stand by.
                let top = (stand.place == cubarium_voxel_flora::FaceLayer::Under)
                    .then(|| flora.stand_at(site).map(|t| (t.species, t.wood.to_bits(), t.id)))
                    .flatten();
                {
                    let i = inc(s);
                    if i.top_of_slot.len() <= slot as usize {
                        i.top_of_slot.resize(slot as usize + 1, None);
                    }
                    i.top_of_slot[slot as usize] = top;
                }
                fast_slot[k] = slot;
                if held && !touched {
                    continue;
                }
                let claims = collect(s, |s| {
                    s.stamp_model(view, lib, flora, stand, cells, over);
                });
                let i = inc(s);
                i.claimants[slot as usize].sig = Some(ModelSig::of(cells, stand.id, quarter, &inp, over_turned));
                set_claims(i, slot, claims, false);
            }
            None => {
                inc(s).restyled = false;
                let style = s.new_style(StyleId::Stand(stand.id), style_of(flora, stand));
                let claims = match style {
                    Some(style) => collect(s, |s| {
                        for (cell, part) in parts_of_in(flora, stand, style, torus_depth(view)) {
                            s.place(view, cell, part);
                        }
                    }),
                    None => Vec::new(),
                };
                let i = inc(s);
                let force = i.restyled;
                i.claimants[slot as usize].sig = None;
                set_claims(i, slot, claims, force);
            }
        }
    }
    s.placing = 0;
    crate::sink::gpu::pack_timer::count!("#stands kept", fast_n);
    crate::sink::gpu::pack_timer::count!("#stands read", flora.stands.len() - fast_n);
    lap!("stand loop");
    let i = inc(s);
    i.fast_slot = fast_slot;
    // RB-PACK: the scan over every claimant only when some were not seen.
    let gone: Vec<(u64, u32)> = if visited == i.by_stand.len() {
        Vec::new()
    } else {
        i.by_stand
            .iter()
            .filter(|(_, slot)| i.claimants[**slot as usize].seen != seen)
            .map(|(&id, &slot)| (id, slot))
            .collect()
    };
    for (id, slot) in gone {
        i.by_stand.remove(&id);
        drop_claimant(i, slot);
    }
}

/// Set the mark of pass `pass` at `site` to `part_of(style)` in `style`, or remove it.
fn mark(
    s: &mut Stands,
    view: &VoxelView<'_>,
    pass: u64,
    site: Site,
    style: Option<(StyleId, Style)>,
    part_of: fn(u16) -> Part,
) {
    let key = (pass, site);
    match style {
        None => {
            let i = inc(s);
            if let Some(slot) = i.marks.remove(&key) {
                drop_claimant(i, slot);
            }
        }
        Some((id, value)) => {
            let Some(style) = s.new_style(id, value) else { return };
            let claims = collect(s, |s| {
                s.place(
                    view,
                    Cell {
                        x: i64::from(site.x),
                        y: site.y + 1,
                        z: site.z,
                    },
                    part_of(style),
                );
            });
            let i = inc(s);
            let slot = match i.marks.get(&key) {
                Some(&slot) => slot,
                None => {
                    let slot = claimant(i, Kind::Mark, (pass << 48) | site_key(site));
                    i.marks.insert(key, slot);
                    slot
                }
            };
            set_claims(i, slot, claims, false);
        }
    }
}

fn ground_change(s: &mut Stands, view: &VoxelView<'_>, site: Site, was: [u8; 4], now: [u8; 4], force: bool) {
    let passes: [(usize, u64, StyleId, fn() -> Style, fn(u16) -> Part); 3] = [
        (0, LOGS, StyleId::Log, log_style, Part::Log),
        (1, LITTER, StyleId::Litter, litter_style, Part::Litter),
        (2, CARRION, StyleId::Carrion, carrion_style, Part::Carrion),
    ];
    for (k, pass, id, style, part) in passes {
        if was[k] != now[k] || (force && now[k] != 0) {
            mark(s, view, pass, site, (now[k] != 0).then(|| (id, style())), part);
        }
    }
    if was[3] != now[3] || (force && now[3] != 0) {
        let style = now[3]
            .checked_sub(1)
            .and_then(|i| Species::ALL.get(usize::from(i)))
            .map(|&sp| (StyleId::Seed(sp.index() as u8), seed_style(sp)));
        mark(s, view, SEEDS, site, style, Part::Sprout);
    }
}

fn seed_expiry(g: &cubarium_voxel_flora::Ground, marks: [u8; 4], flora: FloraView<'_>) -> Option<u64> {
    let (species, at) = g.last_landing?;
    if marks[3] != species.index() as u8 + 1 { return None }
    let recent = (flora.config.seed_mark_recent_s * f64::from(cubarium_voxel::TICK_HZ)).round() as u64;
    at.checked_add(recent)?.checked_add(1).filter(|&when| when > flora.tick)
}

fn patch_site<T: Copy>(list: &mut Vec<(Site, T)>, site: Site, value: Option<T>) -> Option<T> {
    match (list.binary_search_by_key(&site, |p| p.0), value) {
        (Ok(i), Some(v)) => Some(std::mem::replace(&mut list[i].1, v)),
        (Ok(i), None) => Some(list.remove(i).1),
        (Err(i), Some(v)) => { list.insert(i, (site, v)); None }
        (Err(_), None) => None,
    }
}

/// `ground`'s entry at `site` ([`FloraView::ground_at`]), searched from `*from` forward by
/// doubling steps; `*from` moves to where `site` is or would be, so ascending sites search
/// only the gaps between them.
fn seek_ground<'a>(ground: &'a [cubarium_voxel_flora::Ground], from: &mut usize, site: Site) -> Option<&'a cubarium_voxel_flora::Ground> {
    seek(ground, from, site, |g| g.site).ok().map(|i| &ground[i])
}

/// `list.binary_search_by_key(&site, key)` (a list sorted by site, one entry a site),
/// searched from `*from` forward by doubling steps: every entry before `*from` must be below
/// `site`. `*from` moves to the answer's index, which stays such a bound for any later site
/// after an entry is put in or taken out there ([`patch_site_from`]).
fn seek<T>(list: &[T], from: &mut usize, site: Site, key: impl Fn(&T) -> Site) -> Result<usize, usize> {
    let lo = (*from).min(list.len());
    let mut step = 1usize;
    let mut hi = lo;
    while hi < list.len() && key(&list[hi]) < site {
        hi = lo + step;
        step *= 2;
    }
    let hi = hi.min(list.len());
    // `hi` holds a site at or past `site`, or is the end.
    let at = lo + list[lo..hi].partition_point(|e| key(e) < site);
    *from = at;
    if list.get(at).is_some_and(|e| key(e) == site) { Ok(at) } else { Err(at) }
}

/// [`patch_site`], searched forward from `*from` ([`seek`]).
fn patch_site_from<T: Copy>(list: &mut Vec<(Site, T)>, from: &mut usize, site: Site, value: Option<T>) -> Option<T> {
    match (seek(list, from, site, |p| p.0), value) {
        (Ok(i), Some(v)) => Some(std::mem::replace(&mut list[i].1, v)),
        (Ok(i), None) => Some(list.remove(i).1),
        (Err(i), Some(v)) => { list.insert(i, (site, v)); None }
        (Err(_), None) => None,
    }
}

/// One rebuild's easing of a drawn film mark at `from` toward `target` (its stock's strength;
/// `None`: the film is gone) by `k`: the mark's next drawn strength, `None` once it has dimmed
/// out. The arithmetic of [`ease_film`], mark by mark.
#[inline]
fn eased(from: f32, target: Option<f32>, k: f32) -> Option<f32> {
    match target {
        Some(t) if k >= 1.0 => Some(t),
        Some(t) => Some(from + (t - from) * k),
        None => Some(from * (1.0 - k)).filter(|d| d * FILM_LEVELS >= 0.5),
    }
}

/// **MARKS: the film marks easing toward their targets, stepped in one pass.** A film mark
/// not at its target is stepped every rebuild ([`eased`]) for as long as it eases; on World 5
/// that is 79,000 marks a version, of which a handful change level. Main visited each through
/// the whole per-site walk (the ground lookup, the ground marks, three binary searches, a hash
/// set), about 0.5 µs a mark. Here the marks the journal does not list are stepped in one
/// sequential merge of this list with [`Stands::film_drawn`] (both by site), with the target
/// each was last read at, which is its target still: the journal lists every site whose
/// ground moved, and a config change sends every moving mark through the walk. A mark whose
/// step keeps its level is written in place; one whose level changes, or that dims out, is
/// left unstepped and goes through the walk, which steps it from the same strength with the
/// same target, so it draws as main's did. Every mark is stepped once a rebuild with main's
/// arithmetic in main's order of rebuilds: the drawn strengths, levels, styles and packets are
/// main's, bit for bit. (Composing the easing over several rebuilds instead would round
/// differently.)
fn step_film(s: &mut Stands, k: f32, listed: &[Site], visit: &mut Vec<Site>) -> usize {
    let mut easing = std::mem::take(&mut inc(s).film_easing);
    let mut kept = 0usize;
    let mut stepped = 0usize;
    let mut j = 0usize;
    let mut l = 0usize;
    let drawn_list = &mut s.film_drawn;
    for e in 0..easing.len() {
        let (site, target) = easing[e];
        while l < listed.len() && listed[l] < site {
            l += 1;
        }
        if listed.get(l) == Some(&site) {
            // The walk reads it again (its stock moved).
            continue;
        }
        while j < drawn_list.len() && drawn_list[j].0 < site {
            j += 1;
        }
        let Some(slot) = drawn_list.get_mut(j).filter(|p| p.0 == site) else {
            // Not drawn (never: an easing mark is drawn): the walk decides.
            visit.push(site);
            continue;
        };
        stepped += 1;
        let d = slot.1;
        match eased(d, target, k) {
            Some(n) if film_level(n) == film_level(d) => {
                slot.1 = n;
                if Some(n) != target {
                    easing[kept] = (site, target);
                    kept += 1;
                }
            }
            // A level change or a mark dimming out: the walk steps it.
            _ => visit.push(site),
        }
    }
    easing.truncate(kept);
    inc(s).film_easing = easing;
    stepped
}

fn marks_at_sites(s: &mut Stands, view: &VoxelView<'_>, flora: FloraView<'_>, touch: Option<&Touch>, changed: &[Site]) {
    let k = s.film_step();
    let every = inc(s).film_every;
    // APP-TICK (measurement only, with the pack laps on): where the sites come from, and how
    // many of them move a mark.
    crate::sink::gpu::pack_timer::count!("#journal sites", changed.len());
    let moving = if every { inc(s).film_moving.len() } else { inc(s).film_easing.len() };
    crate::sink::gpu::pack_timer::count!("#film moving", moving);
    let (mut ground_changes, mut film_changes) = (0usize, 0usize);
    let mut sites = changed.to_vec();
    while let Some(&(at, site)) = inc(s).seed_expiries.first() {
        if at > flora.tick { break }
        inc(s).seed_expiries.pop_first();
        sites.push(site);
    }
    if let Some(t) = touch {
        sites.extend(t.cells.iter().filter_map(|&(x, y, z)| Some(Site { x, y: y.checked_sub(1)?, z })));
    }
    if every {
        sites.extend(inc(s).film_moving.iter().copied());
    } else {
        sites.sort_unstable();
        sites.dedup();
        let i = inc(s);
        if i.film_config.as_ref() != Some(flora.config) {
            // A target reads the config: when it moved, every moving mark goes through the walk.
            i.film_config = Some(flora.config.clone());
            sites.extend(i.film_easing.drain(..).map(|(site, _)| site));
        } else {
            let mut visit = Vec::new();
            let stepped = step_film(s, k, &sites, &mut visit);
            crate::sink::gpu::pack_timer::count!("#film stepped", stepped);
            crate::sink::gpu::pack_timer::count!("#film to the walk", visit.len());
            sites.extend(visit);
        }
    }
    // MARKS (with the pack laps on): the film pass apart from the walk ("marks" after it).
    lap!("film pass");
    sites.sort_unstable();
    sites.dedup();
    crate::sink::gpu::pack_timer::count!("#mark sites", sites.len());
    // The marks the walk leaves easing, merged into the list after it (by site).
    let mut easing: Vec<(Site, Option<f32>)> = Vec::new();
    // The ground entry of each site, found forward from the last (the sites ascend): the
    // ground list is large and its entries wide, so a search from scratch misses the cache at
    // every probe.
    let (mut ground_at, mut marks_at, mut drawn_at) = (0usize, 0usize, 0usize);
    for &site in &sites {
        if every {
            // The reference walk searches from scratch, as main's did.
            (ground_at, marks_at, drawn_at) = (0, 0, 0);
        }
        let g = seek_ground(flora.ground, &mut ground_at, site);
        let now = g.map(|g| super::ground_marks_drawn(g, &flora, s.covered()));
        let was = patch_site_from(&mut inc(s).ground, &mut marks_at, site, now).unwrap_or_default();
        let now = now.unwrap_or_default();
        let force = touch.is_some_and(|t| t.over(s.width, site));
        if let Some(at) = g.and_then(|g| seed_expiry(g, now, flora)) {
            inc(s).seed_expiries.insert((at, site));
        }
        if was != now || force {
            ground_changes += 1;
            ground_change(s, view, site, was, now, force);
        }
        let target = g.filter(|g| g.film > 0.0).map(|g| cubarium_session::view_state::film_strength(g.film, flora.config));
        let old = seek(&s.film_drawn, &mut drawn_at, site, |p| p.0).ok().map(|i| s.film_drawn[i].1);
        let drawn = eased(old.unwrap_or_default(), target, k);
        if every {
            if drawn != target { inc(s).film_moving.insert(site); } else { inc(s).film_moving.remove(&site); }
        } else if drawn != target {
            easing.push((site, target));
        }
        if old != drawn { patch_site_from(&mut s.film_drawn, &mut drawn_at, site, drawn); }
        let level = drawn.map(film_level);
        if old.map(film_level) != level || (force && level.is_some()) {
            film_changes += 1;
            patch_site(&mut inc(s).film, site, level);
            film_change(s, view, site, level);
        }
    }
    if !every {
        // The list after the pass holds no site the walk visited (`step_film` left out the
        // listed ones and those it sent): a merge of the two.
        let i = inc(s);
        if !easing.is_empty() {
            let kept = std::mem::take(&mut i.film_easing);
            let mut merged = Vec::with_capacity(kept.len() + easing.len());
            let (mut a, mut b) = (kept.into_iter().peekable(), easing.into_iter().peekable());
            loop {
                let take_a = match (a.peek(), b.peek()) {
                    (None, None) => break,
                    (Some(x), Some(y)) => x.0 < y.0,
                    (Some(_), None) => true,
                    (None, Some(_)) => false,
                };
                merged.push(if take_a { a.next() } else { b.next() }.expect("peeked"));
            }
            merged.dedup_by_key(|e| e.0);
            i.film_easing = merged;
        }
    }
    crate::sink::gpu::pack_timer::count!("#ground mark changes", ground_changes);
    crate::sink::gpu::pack_timer::count!("#film level changes", film_changes);
}

fn film_change(s: &mut Stands, view: &VoxelView<'_>, site: Site, level: Option<u8>) {
    let style = level.map(|l| (StyleId::Film(l), film_style(f32::from(l) / FILM_LEVELS)));
    mark(s, view, FILM, site, style, Part::Film);
}

fn marks(s: &mut Stands, view: &VoxelView<'_>, flora: FloraView<'_>, touch: Option<&Touch>) {
    // Logs, litter, carrion and seed marks: each ground site's state against last
    // rebuild's, both in site order.
    let width = s.width;
    let old = std::mem::take(&mut inc(s).ground);
    let mut new: Vec<(Site, [u8; 4])> = Vec::with_capacity(flora.ground.len());
    inc(s).seed_expiries.clear();
    crate::sink::gpu::pack_timer::count!("#mark sites", flora.ground.len());
    for g in flora.ground {
        let value = super::ground_marks_drawn(g, &flora, s.covered());
        if let Some(at) = seed_expiry(g, value, flora) { inc(s).seed_expiries.insert((at, g.site)); }
        new.push((g.site, value));
    }
    let mut changes: Vec<(Site, [u8; 4], [u8; 4])> = Vec::new();
    // DIG-512: the sites whose mark cell flipped, placed again whatever their state.
    let mut forced: Vec<(Site, [u8; 4])> = Vec::new();
    if let Some(t) = touch {
        forced.extend(new.iter().filter(|&&(site, now)| now != [0; 4] && t.over(width, site)).copied());
    }
    {
        let (mut a, mut b) = (old.iter().peekable(), new.iter().peekable());
        loop {
            match (a.peek(), b.peek()) {
                (None, None) => break,
                (Some(&&(sa, va)), Some(&&(sb, vb))) if sa == sb => {
                    if va != vb {
                        changes.push((sa, va, vb));
                    }
                    a.next();
                    b.next();
                }
                (Some(&&(sa, va)), Some(&&(sb, _))) if sa < sb => {
                    changes.push((sa, va, [0; 4]));
                    a.next();
                }
                (Some(&&(sa, va)), None) => {
                    changes.push((sa, va, [0; 4]));
                    a.next();
                }
                (_, Some(&&(sb, vb))) => {
                    changes.push((sb, [0; 4], vb));
                    b.next();
                }
            }
        }
    }
    inc(s).ground = new;
    let changes = changes.into_iter().map(|(site, was, now)| (site, was, now, false));
    let forced = forced.into_iter().map(|(site, now)| (site, now, now, true));
    for (site, was, now, force) in changes.chain(forced) {
        ground_change(s, view, site, was, now, force);
    }

    lap!("ground marks");
    // Film: every drawn mark, at its level.
    s.ease_film_marks(flora);
    let mut moving = std::mem::take(&mut inc(s).film_moving);
    moving.clear();
    let mut easing = std::mem::take(&mut inc(s).film_easing);
    easing.clear();
    let every = inc(s).film_every;
    let mut ground = flora.ground.iter().peekable();
    for &(site, drawn) in &s.film_drawn {
        while ground.peek().is_some_and(|g| g.site < site) { ground.next(); }
        let target = ground.peek().filter(|g| g.site == site && g.film > 0.0)
            .map(|g| cubarium_session::view_state::film_strength(g.film, flora.config));
        if Some(drawn) != target {
            if every {
                moving.insert(site);
            } else {
                easing.push((site, target));
            }
        }
    }
    // MARKS: the moving marks with their targets, for the journal rebuilds' pass.
    let i = inc(s);
    i.film_easing = easing;
    i.film_config = Some(flora.config.clone());
    i.film_moving = moving;
    lap!("film ease");
    let old = std::mem::take(&mut inc(s).film);
    let new: Vec<(Site, u8)> = s.film_drawn.iter().map(|&(site, d)| (site, film_level(d))).collect();
    let (mut a, mut b) = (old.iter().peekable(), new.iter().peekable());
    let mut changes: Vec<(Site, Option<u8>)> = Vec::new();
    loop {
        match (a.peek(), b.peek()) {
            (None, None) => break,
            (Some(&&(sa, la)), Some(&&(sb, lb))) if sa == sb => {
                if la != lb {
                    changes.push((sb, Some(lb)));
                }
                a.next();
                b.next();
            }
            (Some(&&(sa, _)), Some(&&(sb, _))) if sa < sb => {
                changes.push((sa, None));
                a.next();
            }
            (Some(&&(sa, _)), None) => {
                changes.push((sa, None));
                a.next();
            }
            (_, Some(&&(sb, lb))) => {
                changes.push((sb, Some(lb)));
                b.next();
            }
        }
    }
    if let Some(t) = touch {
        // DIG-512: a film mark whose cell flipped is placed again (once).
        changes.sort_unstable_by_key(|c| c.0);
        for &(site, level) in &new {
            if t.over(width, site) && changes.binary_search_by_key(&site, |c| c.0).is_err() {
                changes.push((site, Some(level)));
            }
        }
    }
    inc(s).film = new;
    for (site, level) in changes {
        film_change(s, view, site, level);
    }
}

/// What [`vine::cells`] reads of the covered faces, as one key: the same faces drawing the
/// same way give the same key whatever order the cover holds them in.
pub(crate) fn vine_key(draws: impl Iterator<Item = FaceDraw>, root: impl Fn(u64) -> Option<Site>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut sum = 0u64;
    let mut n = 0u64;
    for d in draws {
        let mut h = rustc_hash::FxHasher::default();
        (d.face.x, d.face.y, d.face.z, d.face.dir as u8).hash(&mut h);
        (vine::density(d.leafiness, d.dormant) as u8, vine::accent(d.spur) as u8, d.rooted).hash(&mut h);
        if d.rooted {
            root(d.owner).map(|r| (r.x, r.y, r.z)).hash(&mut h);
        }
        sum = sum.wrapping_add(h.finish());
        n += 1;
    }
    sum ^ n.rotate_left(32)
}

/// The only face inputs a plain crown uses. Root arches, exits and neighbour masks are tiles.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PlainFace {
    face: cubarium_voxel_flora::Face,
    density: vine::Density,
    accent: vine::Accent,
}

type VinePos = (u32, u32, u32);

#[derive(Default)]
struct VineVoxel {
    /// Cover slots facing this voxel, including a losing face that may become visible.
    slots: Vec<usize>,
    /// The winning face's plain-cell inputs, even if terrain currently clips its stamp.
    look: Option<(vine::Density, vine::Accent)>,
    /// The vine claimant's single lowest-priority part here, absent inside solid terrain.
    claim: Option<Part>,
}

#[derive(Default)]
struct VineStamps {
    faces: Vec<PlainFace>,
    cells: FxHashMap<VinePos, VineVoxel>,
    topology: Option<cubarium_voxel::Topology>,
    restamped: bool,
    restamped_cells: usize,
}

impl VineStamps {
    /// The spread-step change list omits some owner transfers, and a posted version can
    /// skip steps. Compare storage slots exactly, without hashing or stamping unchanged faces.
    fn compare(&mut self, draws: impl Iterator<Item = PlainFace>, view: &VoxelView<'_>, moved: &mut Vec<VinePos>) {
        let mut n = 0;
        for (slot, draw) in draws.enumerate() {
            n = slot + 1;
            let old = self.faces.get(slot).copied();
            if old == Some(draw) { continue; }
            if let Some(old) = old {
                if old.face != draw.face {
                    self.remove_face(slot, old, view, moved);
                }
                self.faces[slot] = draw;
            } else {
                self.faces.push(draw);
            }
            if let Some(pos) = vine::front_cell(draw.face, view.config) {
                if old.is_none_or(|old| old.face != draw.face) {
                    self.cells.entry(pos).or_default().slots.push(slot);
                }
                moved.push(pos);
            }
        }
        while self.faces.len() > n {
            let old = self.faces.pop().unwrap();
            self.remove_face(self.faces.len(), old, view, moved);
        }
    }

    fn remove_face(&mut self, slot: usize, old: PlainFace, view: &VoxelView<'_>, moved: &mut Vec<VinePos>) {
        if let Some(pos) = vine::front_cell(old.face, view.config) {
            self.cells.get_mut(&pos).unwrap().slots.retain(|&s| s != slot);
            moved.push(pos);
        }
    }
}

fn vines(s: &mut Stands, view: &VoxelView<'_>, flora: FloraView<'_>, touch: Option<&Touch>) {
    use crate::sink::gpu::pack_timer::enabled;
    let mut vines = std::mem::take(&mut inc(s).vines);
    vines.topology = Some(view.config.topology);
    let scan = enabled().then(std::time::Instant::now);
    let mut moved = Vec::new();
    if let Some(draws) = &s.cover_override {
        vines.compare(draws.iter().map(|d| PlainFace {
            face: d.face, density: vine::density(d.leafiness, d.dormant), accent: vine::accent(d.spur),
        }), view, &mut moved);
    } else {
        let dormant: FxHashSet<_> = flora.cover.vines().iter().filter(|v| v.dormant).map(|v| v.id).collect();
        vines.compare(flora.cover.iter().map(|d| PlainFace {
            face: d.face, density: vine::density(d.leafiness, dormant.contains(&d.owner)), accent: vine::accent(d.spur),
        }), view, &mut moved);
    }
    if let Some(start) = scan {
        crate::sink::gpu::pack_timer::tally("vine face scan", start.elapsed().as_secs_f64() * 1e3);
    }
    if let Some(touch) = touch {
        moved.extend(touch.cells.iter().filter(|pos| vines.cells.contains_key(pos)).copied());
    }
    // The whole stamp creates styles in (z,y,x) order. Keep it even for styles first
    // encountered under solid terrain. For equal face kinds the first draw wins.
    moved.sort_unstable_by_key(|&(x, y, z)| (z, y, x));
    moved.dedup();
    let mut styles = [None; 12];
    let mut restamped = 0;
    let mut changed = 0;
    inc(s).restyled = false;
    for pos @ (x, y, z) in moved {
        let voxel = vines.cells.get_mut(&pos).unwrap();
        let winner = voxel.slots.iter().copied()
            .min_by_key(|&i| (vine::CellKind::of(vines.faces[i].face.dir), i));
        let look = winner.map(|i| (vines.faces[i].density, vines.faces[i].accent));
        let visible = look.is_some() && !view.material_at(i64::from(x), y, z).is_solid();
        if look != voxel.look || visible != voxel.claim.is_some() {
            let part = look.and_then(|(density, accent)| s.vine_part(density, accent, &mut styles))
                .filter(|_| visible);
            voxel.look = look;
            if voxel.claim != part {
                voxel.claim = part;
                let cell = s.index(i64::from(x), y, z) as u32;
                inc(s).changed.push(cell);
                restamped += usize::from(part.is_some());
                changed += 1;
            }
        }
        if winner.is_none() {
            vines.cells.remove(&pos);
        }
    }
    // A kept style that changed colour also dirties the cells that retained its index.
    if inc(s).restyled {
        for (&(x, y, z), voxel) in &vines.cells {
            if voxel.claim.is_some() {
                let cell = s.index(i64::from(x), y, z) as u32;
                inc(s).changed.push(cell);
            }
        }
    }
    vines.restamped = changed != 0 || inc(s).restyled;
    vines.restamped_cells = restamped;
    inc(s).vines = vines;
}

/// Resolve every cell some claim moved on: its part, owner and place in `stamped`.
fn resolve(s: &mut Stands) {
    let mut inc = s.inc.take().expect("an incremental rebuild");
    let rank = |p: Part| -> u8 {
        match p {
            Part::None => 0,
            Part::Litter(_) | Part::Carrion(_) | Part::Film(_) => 2,
            Part::Sprout(_) => 3,
            Part::Log(_) => 4,
            Part::Crown { .. } => 5,
            Part::Trunk(_) => 6,
        }
    };
    let mut changed = std::mem::take(&mut inc.changed);
    changed.sort_unstable();
    changed.dedup();
    for &cell in &changed {
        let mut best: Option<((u8, u64, u32), Part, u32)> = None;
        if let Some(list) = inc.cell_claims.get(&cell) {
            for &(slot, k) in list {
                let c = &inc.claimants[slot as usize];
                let part = c.claims[k as usize].1;
                let r = rank(part);
                if r == 0 {
                    continue;
                }
                let at = (r, c.order, k);
                if best.is_none_or(|(b, _, _)| at > b) {
                    let owner = if c.kind == Kind::Stand { slot + 1 } else { 0 };
                    best = Some((at, part, owner));
                }
            }
        }
        let i = cell as usize;
        let (part, owner) = best.map_or_else(|| {
            let vine = inc.vines.cells.get(&s.xyz(cell)).and_then(|v| v.claim);
            (vine.unwrap_or(Part::None), 0)
        }, |(_, p, o)| (p, o));
        s.grid.set(i, part);
        if !s.owner.is_empty() {
            s.owner.set(i, owner);
        }
        match (part != Part::None, inc.stamp_pos.get(&cell).copied()) {
            (true, None) => {
                inc.stamp_pos.insert(cell, s.stamped.len() as u32);
                s.stamped.push(cell);
            }
            (false, Some(at)) => {
                inc.stamp_pos.remove(&cell);
                s.stamped.swap_remove(at as usize);
                if let Some(&moved) = s.stamped.get(at as usize) {
                    inc.stamp_pos.insert(moved, at);
                }
            }
            _ => {}
        }
    }
    inc.dirty.extend_from_slice(&changed);
    inc.changed = changed;
    if crate::sink::gpu::pack_timer::enabled() {
        use crate::sink::gpu::pack_timer::tally;
        let (restamps, stamped, resolved) = inc.stamp_counts();
        if s.vine_cells {
            tally("#vine restamps", restamps as f64);
            tally("#vine cells", stamped as f64);
        }
        tally("#resolved cells", resolved as f64);
    }
    s.inc = Some(inc);
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Inc {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "claimants"), &self.claimants);
        r.vec(&child(path, "vine_faces"), &self.vines.faces);
        crate::memory::map(r, &child(path, "vine_cells.payload_lower_bound"), &self.vines.cells);
        for voxel in self.vines.cells.values() {
            r.vec(&child(path, "vine_cells.slots"), &voxel.slots);
        }
        r.vec(&child(path, "free"), &self.free);
        r.vec(&child(path, "k_of_slot"), &self.k_of_slot);
        r.vec(&child(path, "changed"), &self.changed);
        r.vec(&child(path, "dirty"), &self.dirty);
        r.vec(&child(path, "ground"), &self.ground);
        r.vec(&child(path, "film"), &self.film);
        r.vec(&child(path, "film_easing"), &self.film_easing);
        crate::memory::map(
            r,
            &child(path, "by_stand.payload_lower_bound"),
            &self.by_stand,
        );
        crate::memory::map(r, &child(path, "marks.payload_lower_bound"), &self.marks);
        crate::memory::map(
            r,
            &child(path, "cell_claims.payload_lower_bound"),
            &self.cell_claims,
        );
        crate::memory::map(
            r,
            &child(path, "style_ids.payload_lower_bound"),
            &self.style_ids,
        );
        crate::memory::map(
            r,
            &child(path, "stamp_pos.payload_lower_bound"),
            &self.stamp_pos,
        );
        self.touch.heap_bytes(r, &child(path, "touch"));
        for c in &self.claimants {
            r.vec(&child(path, "claimants.claims"), &c.claims);
        }
        for v in self.cell_claims.values() {
            r.vec(&child(path, "cell_claims.values"), v);
        }
        if let Some((_, reach)) = &self.reach {
            r.vec(&child(path, "reach"), reach);
        }
    }
}

// Retained CPU allocations; inline fields belong to their enclosing container.
impl cubarium_voxel::memory::HeapBytes for Touch {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "cells"), &self.cells);
        r.vec(&child(path, "boxes"), &self.boxes);
    }
}

/// MARKS-TESTS: the film marks' pass against main's walk, version by version.
#[cfg(test)]
#[path = "stand_film_tests.rs"]
mod film_tests;

/// MARKS-INDEP: the independent pass's checks of the film schedule against main's walk and a
/// fresh reading.
#[cfg(test)]
#[path = "stand_marks_indep_tests.rs"]
mod marks_indep;

#[cfg(test)]
#[path = "stand_vine_tests.rs"]
mod vine_tests;

/// SEED-MARKS: no seed mark on a face ground cover holds, in every lane.
#[cfg(test)]
#[path = "seed_marks_cover_tests.rs"]
mod seed_marks_cover_tests;
