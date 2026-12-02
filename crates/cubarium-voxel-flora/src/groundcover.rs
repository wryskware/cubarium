//! **The ground-cover field** (GROUNDCOVER-1, `design/groundcover-field-plan-2026-10-18.md`
//! slice 1, behind [`FloraConfig::groundcover_field`], default off): the species that carry
//! [`SpeciesConfig::ground_cover`] — springturf, velvetpad and stonecushion today — live as a
//! **cover field** on support faces instead of as individual stands (Wrysk's D1–D4, D6).
//! With the switch on they are never stands: founders of those species land in the field,
//! their seeds never germinate stands, and nothing else changes for the individual species.
//!
//! # State and units
//!
//! A [`FieldCell`] is keyed by its support face ([`Site`]) and holds `faces` faces of area
//! (one at face resolution; a coarser grid later sets more, keyed by a column block and a
//! surface run, D6). Per ground-cover species present it holds a [`CoverStock`]:
//!
//! - `cover`, the fraction of the cell's area the species occupies, `0..=1`, the
//!   species' covers summing to at most 1;
//! - its foliage `P`, base `W` (rhizome, mat or cushion tissue: a stand's wood), reserve `Q`
//!   and mineral inventory as **cell totals** — organic units the cell holds, not densities.
//!
//! **Every capacity is derived from the integrated stocks and the occupied area**, never
//! from a per-cell constant: with `A = cover · faces` the occupied area in faces, the base
//! fills to `A · wood_max` (one full-cover face carries one adult stand's wood: today a stand
//! holds one face), foliage to `alpha · W`, reserve to `reserve_cap · W`; maintenance,
//! growth rates follow `W` and `P`, and green leaves transpire over their covered area. The mineral Monod term
//! reads the cell's pool **per face**. So the rules are linear in the totals and in `A`, and
//! the **refinement property** holds: one cell of four faces holding totals `S` earns and
//! carries exactly what four one-face cells holding `S / 4` each do under the same light,
//! water and mineral per face. Intensive tests (curing's break-even, the layer bands the
//! light is read at) read per-occupied-face values `W / A`, `P / A`.
//!
//! # Viability (no immortal remnants)
//!
//! A stock whose base falls below `A · alive_min` cannot hold its whole area alive: its
//! cover **retreats** to `W / (faces · alive_min)`, the area its base still holds, booked as
//! cover lost under the cause ([`FloraLedger::cover_lost`]). A stock whose cover falls below
//! [`FloraConfig::groundcover_cover_min`] (or a dormant one past `cure_max_s`, or one whose
//! base is gone) **dies whole**: base to the cell's dead wood, foliage and reserve to its
//! litter, its mineral split between them by organic share — a stand's death
//! (`step::die`) — so nothing is left as an exponential sliver and the residual stock
//! returns to the ground pools it came from.
//!
//! # One plant step
//!
//! - **Prep**: cells on a face the terrain took away are booked out (`removed_*`); standing
//!   water deeper than the species' `drown_depth_m` kills cover at
//!   [`FloraConfig::groundcover_drown_per_s`] (a rate, not a kill switch); the root reads
//!   and the drink wants.
//! - **Drink** (D5): each stock reads the soil its roots reach in each column of its
//!   footprint through **explicit precomputed root-access weights** (Astra §9): for every
//!   column within the species' `rooting_radius` of the face, every `Material::Soil` cell
//!   inside the root window (the support row and the `rooting_depth − 1` rows under it) — a
//!   stand's root box on that face (GROUNDCOVER-PARITY; reading only each column's top cell
//!   cured the field early and woke it in one sweep) — at weight 1 for the face's own column
//!   and [`FloraConfig::groundcover_root_side_weight`] for the others (1: a stand's equal
//!   weights). A
//!   rock-supported cushion thus drinks from the soil pocket beside it and from nothing on
//!   bare rock; cover beside a wet pocket reads it at its weight. `μ` is the species' ramp of
//!   the weighted mean available water; the waterlogged share is the weighted share of
//!   reached soil cells at `saturated_pore`. The demand (depth rate × covered m² × μ × air × dt) is shared over
//!   the reached cells by weight times drinkable water and joins the stands' and vines'
//!   per-voxel split (one withdrawal per voxel, proportional shares).
//! - **Light** from the **individual** crowns only (`step::light_per_stand`): the sky over
//!   the face times every taller foliage layer of every stand over it, read at the species'
//!   own layer bands for its per-face base. Cells do not shade each other or themselves (a
//!   stand never shades itself either). The field shades individual stands on its own
//!   face (`step::light_per_stand`, GROUNDCOVER-2).
//! - **Growth**, after the stands' own: a stand's budget per stock — aeration stress,
//!   curing and dormancy (`cure_step`, per species per cell), income
//!   (`photosynthesis` on lit foliage, `μ`, aeration and Monod, capped by the pool's draw
//!   rate, the tissue it can fund and the spend), maintenance from income then reserve,
//!   reserve share, foliage, base, the reserve's rest, the day-gated and night-budgeted
//!   reflush, the mineral settle, senescence to litter, dieback to dead wood, the induced
//!   defence's decay — then the viability rule above.
//!
//! The ledger lines are the stands': `fixed_in`, `light_in`, `respired_out`, `heat_out`,
//! litter and dead wood on the cell's ground, `foliage_built`, `shed_organic`,
//! `stand_respired`, the cure counters; organic, mineral and energy conserve exactly.
//!
//! **Slice 2** (GROUNDCOVER-2) lives in [`crate::groundcover_spread`]: vegetative spread,
//! seed density and establishment, burrs from the field, turf-over-pad displacement; woody
//! recruits on field cells come up through `seeds::germinate` and the field shades them in
//! `step::light_per_stand`. Drawing is slice 4.
//!
//! # The consumers (GROUNDCOVER-3, plan §3.5–3.6, Wrysk's D4)
//!
//! A grazer's bite takes from the sward of the cells under its mouth, each keeping its own
//! refuge and induced defence. [`stock_reach`] reads one stock through the species' layers
//! at its per-face base: what the layers in a mouth band hold above their grazing floors
//! (`max(0, P − refuge · alpha · W)` over every layer), cell totals. A cell offers its best
//! cover's `(1 − defence) × edible` ([`GroundCover::offer_at`]); `bite` takes from that
//! stock down to the floors at most, after the defence, raises the defence by
//! `defence_per_bite`, and the caller books it as a stand's bite. The feeding cone and the
//! hunt cue read a cell's edible stock ([`GroundCover::edible_at`]).
//!
//! The occupancy shows each cell by its [`Shown`] — the rows its covers' foliage layers fill
//! and the stands' class rule (foliage while any cover is above its floors, else stripped).
//! A **dirty list** carries the cells whose showing changed: `sync_shown` compares every cell
//! once per plant step, and a bite, a founding or a clear lists its own cell, so the
//! consumers re-lay only those columns ([`GroundCover::changes_since`]).
//!
//! [`GroundCover::cover_window`] is the hook drawing (slice 4) reads.

use cubarium_voxel::organism::{Budget, settle_mineral, tissue_funded};
use cubarium_voxel::{Material, VoxelView};
use serde::{Deserialize, Serialize};

use crate::step::{
    Climate, CureRead, CureStep, add_litter_cap, cure_step, decay_share, photosynthesis,
};
use crate::{DeathCause, FloraConfig, FloraLedger, Ground, Site, Species, Stand, Trophic};

/// One ground-cover species in one [`FieldCell`]: its share of the cell's area and its
/// stocks as **cell totals** (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CoverStock {
    pub species: Species,
    /// Fraction of the cell's area this species occupies, `0..=1`.
    pub cover: f64,
    /// `W`, base tissue (rhizome, mat, cushion), organic units in the cell.
    pub wood: f64,
    /// `P`, foliage, organic units in the cell.
    pub foliage: f64,
    /// `Q`, reserve, organic units in the cell.
    pub reserve: f64,
    /// The mineral the stock's tissue holds: an inventory, as [`Stand::mineral`].
    pub mineral: f64,
    /// Waterlogging stress of the root zone, `0..=1`, as [`Stand::aeration_stress`].
    pub aeration_stress: f64,
    /// Dormant in drought ([`SpeciesConfig::cure_after_s`]), as [`Stand::cured`].
    pub cured: bool,
    /// Seconds dry while green, seconds dormant once cured, as [`Stand::dry_s`].
    pub dry_s: f64,
    /// Induced grazing defence, `0..1`, decaying at the species' half-life: the hook the
    /// consumers' slice raises.
    pub defence: f64,
    /// Light response, moisture `μ` and pore water taken at the last step: inspection.
    pub light: f64,
    pub moisture: f64,
    pub water_m3: f64,
    /// Propagule material paid for and saved toward the next whole package (GROUNDCOVER-2,
    /// [`crate::groundcover_spread`]), organic units, as [`Stand::parcel`]: its mineral
    /// stays in [`CoverStock::mineral`] until a package leaves.
    #[serde(default)]
    pub parcel: f64,
}

impl CoverStock {
    /// Organic matter the stock holds, its saved parcel included (as `Stand::material`).
    pub fn organic(&self) -> f64 {
        self.wood + self.foliage + self.reserve + self.parcel
    }
}

/// **Ground-cover seed density** on one face for one species (GROUNDCOVER-2, plan §3.2 and
/// 3.3.6): the seed bank of a field species as a scalar of organic matter and its mineral,
/// in place of [`crate::SeedCohort`] bins. It decays first-order and establishes as cover
/// ([`crate::groundcover_spread`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeedDensity {
    pub site: Site,
    pub species: Species,
    pub organic: f64,
    pub mineral: f64,
}

/// One cell of the field: a support face (D6: one cell per face today) and the cover
/// stocks on it, sorted by species, at most one per species.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldCell {
    /// The cell's key: its support face. A coarser grid keys by column block and surface
    /// run, with its ground pools summed.
    pub site: Site,
    /// The cell's area in support faces.
    pub faces: u32,
    pub stocks: Vec<CoverStock>,
}

impl FieldCell {
    /// Cover not held by any species, `0..=1`: the room spread will fill (slice 2).
    pub fn free(&self) -> f64 {
        (1.0 - self.stocks.iter().map(|s| s.cover).sum::<f64>()).max(0.0)
    }

    pub fn stock(&self, species: Species) -> Option<&CoverStock> {
        self.stocks.iter().find(|s| s.species == species)
    }
}

/// The field: every cell, sorted by key. Its root-access weights are derived and cached,
/// not saved.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GroundCover {
    /// Saved compact (SAVE-FORMAT: a record per cell, positional inside the named envelope):
    /// a change to [`FieldCell`] is a layout change, a plant-schema bump.
    #[serde(with = "cubarium_voxel::statecodec::compact")]
    pub(crate) cells: Vec<FieldCell>,
    /// The field species' seed density, sorted by `(site, species)` (GROUNDCOVER-2). A
    /// face may hold seed with no cell on it. Saved compact, like `cells`.
    #[serde(default, with = "cubarium_voxel::statecodec::compact")]
    pub(crate) seeds: Vec<SeedDensity>,
    /// Bumped by every change to which stocks exist: the access cache's key.
    #[serde(skip)]
    generation: u64,
    #[serde(skip)]
    access: AccessCache,
    /// What the occupancy shows of each cell and the log of cells whose showing changed
    /// (GROUNDCOVER-3): derived, not saved.
    #[serde(skip)]
    show: ShowLog,
}

/// Totals of one species over the field, for a census.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CoverTotals {
    /// Σ cover · faces: comparable with a count of one-face stands.
    pub faces: f64,
    pub foliage: f64,
    pub wood: f64,
    pub reserve: f64,
    /// Σ cover · faces of cured stocks.
    pub cured_faces: f64,
    /// Stocks present (cells holding the species).
    pub cells: usize,
}

impl GroundCover {
    /// An empty field, for a view built by hand (a renderer's copy that does not carry the
    /// field yet).
    pub fn none() -> &'static GroundCover {
        static NONE: GroundCover = GroundCover {
            cells: Vec::new(),
            seeds: Vec::new(),
            generation: 0,
            access: AccessCache { key: None, start: Vec::new(), entries: Vec::new() },
            show: ShowLog { id: 0, shown: Vec::new(), dirty: Vec::new(), base: 0 },
        };
        &NONE
    }

    pub fn cells(&self) -> &[FieldCell] {
        &self.cells
    }

    /// The field species' seed density, sorted by `(site, species)`.
    pub fn seeds(&self) -> &[SeedDensity] {
        &self.seeds
    }

    /// Mark a change to which stocks exist (the access cache's key).
    pub(crate) fn bump(&mut self) {
        self.generation += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The cell on `site`, if any.
    pub fn cell_at(&self, site: Site) -> Option<&FieldCell> {
        self.cells.binary_search_by_key(&site, |c| c.site).ok().map(|i| &self.cells[i])
    }

    /// One species' cover on `site`, `0..=1`.
    pub fn cover_at(&self, site: Site, species: Species) -> f64 {
        self.cell_at(site).and_then(|c| c.stock(species)).map_or(0.0, |s| s.cover)
    }

    /// **Per-face cover a renderer averages** (D7: tufts placed by cover over a 3×3 or
    /// 5×5 area): the mean of `species`' cover over the `(2r + 1)²` columns around `site`
    /// (`x` wrapping at `width`, `z` clipped), each column read at its cell nearest `site.y`
    /// within `r` rows, an empty column counting zero.
    pub fn cover_window(&self, site: Site, r: u32, species: Species, width: u32, depth: u32) -> f64 {
        self.cover_window_wrapped(site, r, species, cubarium_voxel::Wrap::ring(width, depth))
    }

    /// [`Self::cover_window`] with the world's topology, including seam-crossing torus windows.
    pub fn cover_window_wrapped(&self, site: Site, r: u32, species: Species, wrap: cubarium_voxel::Wrap) -> f64 {
        let r = i64::from(r);
        let mut sum = 0.0;
        let mut n = 0usize;
        // Keep the ring's sampling multiplicity; a torus window visits each column once.
        let xs = wrap.x_span(site.x, r as u32);
        let (x0, xn) = if wrap.wrap_z { (i64::from(xs.start), i64::from(xs.len)) } else { (i64::from(site.x) - r, 2 * r + 1) };
        for z in wrap.z_span(site.z, r as u32).iter() {
            for raw_x in x0..x0 + xn {
                let x = wrap.x(raw_x);
                n += 1;
                let lo = Site { x, y: site.y.saturating_sub(r as u32), z: 0 };
                let start = self.cells.partition_point(|c| c.site < lo);
                let mut best: Option<(u32, f64)> = None;
                for c in &self.cells[start..] {
                    if c.site.x != x || c.site.y > site.y + r as u32 {
                        break;
                    }
                    if c.site.z != z {
                        continue;
                    }
                    let d = c.site.y.abs_diff(site.y);
                    let v = c.stock(species).map_or(0.0, |s| s.cover);
                    if best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, v));
                    }
                }
                sum += best.map_or(0.0, |b| b.1);
            }
        }
        if n == 0 { 0.0 } else { sum / n as f64 }
    }

    /// Totals of `species` over the field.
    pub fn totals(&self, species: Species) -> CoverTotals {
        let mut t = CoverTotals::default();
        for c in &self.cells {
            if let Some(s) = c.stock(species) {
                let a = s.cover * f64::from(c.faces);
                t.faces += a;
                t.foliage += s.foliage;
                t.wood += s.wood;
                t.reserve += s.reserve;
                if s.cured {
                    t.cured_faces += a;
                }
                t.cells += 1;
            }
        }
        t
    }

    /// Organic matter, mineral and energy the field holds, its seed density included.
    pub fn stocks(&self, config: &FloraConfig) -> (f64, f64, f64) {
        let (mut o, mut m, mut e) = (0.0, 0.0, 0.0);
        for c in &self.cells {
            for s in &c.stocks {
                let org = s.organic();
                o += org;
                m += s.mineral;
                e += config.species(s.species).energy_density * org;
            }
        }
        for d in &self.seeds {
            o += d.organic;
            m += d.mineral;
            e += config.species(d.species).energy_density * d.organic;
        }
        (o, m, e)
    }

    /// Every stock in field order, flat: what the step's per-stock vectors index.
    fn flat_len(&self) -> usize {
        self.cells.iter().map(|c| c.stocks.len()).sum()
    }
}

// ------------------------------------------------------------------ founding

/// **A founder in the field** (plan §3.8): `cover` of the face `site` for `species`, its
/// stocks at a founder stand's equilibrium fill per occupied face — base `wood`, full foliage
/// `alpha · wood`, full reserve `reserve_cap · wood` — and its mineral at `n_tissue`, all
/// booked as seeded. Refused when the cover would not fit beside what the cell already holds,
/// when the species is already on the face, or when the per-face base is below `alive_min`.
pub(crate) fn found(
    config: &FloraConfig,
    field: &mut GroundCover,
    ledger: &mut FloraLedger,
    site: Site,
    species: Species,
    wood: f64,
) -> bool {
    let sc = config.species(species);
    let cover = config.groundcover_founder_cover.clamp(0.0, 1.0);
    if !(wood.is_finite() && wood >= sc.alive_min) || !(cover > 0.0) || cover < config.groundcover_cover_min {
        return false;
    }
    let at = match field.cells.binary_search_by_key(&site, |c| c.site) {
        Ok(i) => i,
        Err(i) => {
            field.cells.insert(i, FieldCell { site, faces: 1, stocks: Vec::new() });
            i
        }
    };
    let cell = &mut field.cells[at];
    if cell.stock(species).is_some() || cell.free() + 1e-12 < cover {
        if cell.stocks.is_empty() {
            field.cells.remove(at);
        }
        return false;
    }
    let area = cover * f64::from(cell.faces);
    let w = wood * area;
    let p = sc.alpha * w;
    let q = sc.reserve_cap * w;
    let organic = w + p + q;
    let mineral = sc.n_tissue * organic;
    let stock = CoverStock {
        species,
        cover,
        wood: w,
        foliage: p,
        reserve: q,
        mineral,
        aeration_stress: 0.0,
        cured: false,
        dry_s: 0.0,
        defence: 0.0,
        light: 0.0,
        moisture: 0.0,
        water_m3: 0.0,
        parcel: 0.0,
    };
    let k = cell.stocks.partition_point(|s| s.species < species);
    cell.stocks.insert(k, stock);
    field.generation += 1;
    field.show.push(site);
    ledger.seeded_organic_in += organic;
    ledger.seeded_mineral_in += mineral;
    ledger.seeded_energy_in += sc.energy_density * organic;
    ledger.cover_founded[species.index()] += area;
    true
}

// ------------------------------------------------------------------ prep

/// Cells whose face is no longer a support or is built over: every stock booked out as removed, its cover
/// under [`FloraLedger::cover_removed`]; seed density on such a face goes out with it.
pub(crate) fn prune(config: &FloraConfig, field: &mut GroundCover, ledger: &mut FloraLedger, view: &VoxelView<'_>) {
    let supported = |s: &Site| view.is_support(i64::from(s.x), s.y, s.z) && !crate::step::built_site(view, *s);
    if !field.seeds.iter().all(|d| supported(&d.site)) {
        field.seeds.retain(|d| {
            if supported(&d.site) {
                return true;
            }
            ledger.removed_organic_out += d.organic;
            ledger.removed_mineral_out += d.mineral;
            ledger.removed_energy_out += config.species(d.species).energy_density * d.organic;
            false
        });
    }
    if field.cells.iter().all(|c| supported(&c.site)) {
        return;
    }
    field.cells.retain(|c| {
        if supported(&c.site) {
            return true;
        }
        remove_stocks(config, ledger, c);
        false
    });
    field.generation += 1;
}

/// Book every stock of `cell` out as removed by an edit (organic, mineral, energy), its
/// cover under [`FloraLedger::cover_removed`] (the cause line Clear and prune lacked).
fn remove_stocks(config: &FloraConfig, ledger: &mut FloraLedger, cell: &FieldCell) {
    let faces = f64::from(cell.faces);
    for s in &cell.stocks {
        let o = s.organic();
        ledger.removed_organic_out += o;
        ledger.removed_mineral_out += s.mineral;
        ledger.removed_energy_out += config.species(s.species).energy_density * o;
        ledger.cover_removed[s.species.index()] += s.cover.max(0.0) * faces;
    }
}

/// A `Clear` on `site`: its cell's stocks booked out as removed. Whether there was one.
pub(crate) fn clear(config: &FloraConfig, field: &mut GroundCover, ledger: &mut FloraLedger, site: Site) -> bool {
    let Ok(i) = field.cells.binary_search_by_key(&site, |c| c.site) else {
        return false;
    };
    let cell = field.cells.remove(i);
    remove_stocks(config, ledger, &cell);
    field.generation += 1;
    field.show.push(site);
    true
}

/// **Drowning as a rate**: standing water over a cell deeper than a species'
/// `drown_depth_m` kills `decay_share(groundcover_drown_per_s, dt)` of its cover and the
/// same share of each stock (base to dead wood, the rest to litter), cause
/// [`DeathCause::Drowned`]; the viability rule then finishes a remnant.
pub(crate) fn drown(
    config: &FloraConfig,
    field: &mut GroundCover,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    view: &VoxelView<'_>,
    dt: f64,
) {
    let share = decay_share(config.groundcover_drown_per_s, dt);
    if !(share > 0.0) {
        return;
    }
    let mut changed = false;
    for cell in field.cells.iter_mut() {
        let site = cell.site;
        let depth = view.water_depth_m(i64::from(site.x), site.y, site.z);
        if !(depth > 0.0) {
            continue;
        }
        let faces = f64::from(cell.faces);
        let mut hit = false;
        for s in cell.stocks.iter_mut() {
            let sc = config.species(s.species);
            if depth <= sc.drown_depth_m {
                continue;
            }
            hit = true;
            let gi = ground_slot(ground, site);
            let lost_cover = s.cover * share;
            kill_share(config, s, &mut ground[gi], ledger, share);
            s.cover -= lost_cover;
            ledger.cover_lost[DeathCause::Drowned.index()][s.species.index()] += lost_cover * faces;
        }
        if hit {
            changed |= settle_viability(config, cell, ground, ledger, &[DeathCause::Drowned; Species::COUNT]);
        }
    }
    if changed {
        field.cells.retain(|c| !c.stocks.is_empty());
        field.generation += 1;
    }
}

/// What one stock's roots read before any withdrawal.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FieldRead {
    pub(crate) moisture: f64,
    pub(crate) available: f64,
    pub(crate) saturated: f64,
}

/// The per-stock root reads and the drink wants: `(voxel, flat stock index, wanted)` into
/// `wants`, and each stock's `(site, species)` into `ids` (who a planned drink's indices
/// name). Refreshes the access cache first.
pub(crate) fn drink_wants(
    config: &FloraConfig,
    field: &mut GroundCover,
    areas: &[f64],
    view: &VoxelView<'_>,
    wants: &mut Vec<(u32, u32, f64)>,
    ids: &mut Vec<(Site, Species)>,
    dt: f64,
) -> Vec<FieldRead> {
    wants.clear();
    ids.clear();
    sync_access(config, field, view);
    let mut reads = Vec::with_capacity(field.flat_len());
    let mats = &view.config.materials;
    let m = Material::Soil;
    let (wp, cap) = (mats.wilting_point(m), mats.pore_capacity(m));
    let volume = view.config.voxel_volume();
    // The air's cut on every demand (VPD-TRANSPIRE); the stock's `μ` stays the soil's.
    let air = config.transpiration_scale_of(view);
    let acc = &field.access;
    let mut k = 0usize;
    for cell in &field.cells {
        for s in &cell.stocks {
            let sc = config.species(s.species);
            let entries = &acc.entries[acc.start[k] as usize..acc.start[k + 1] as usize];
            let (mut water, mut band, mut sat, mut stock) = (0.0, 0.0, 0.0, 0.0);
            for &(v, w) in entries {
                let pore = view.pore(v as usize);
                water += w * crate::step::available_water(mats, m, pore);
                band += w;
                if pore >= sc.saturated_pore {
                    sat += w;
                }
                stock += w * (pore - wp).max(0.0) * cap * volume;
            }
            let mean = (band > 0.0).then(|| water / band);
            let available = sc.damp_available(mean, 0.0);
            let mut read = FieldRead {
                available: available.unwrap_or(0.0),
                moisture: available.map_or(0.0, |a| sc.moisture_at(a)),
                saturated: if band > 0.0 { sat / band } else { 0.0 },
            };
            if sc.water_depth_min_m > 0.0
                && crate::step::standing_water_beside(view, cell.site) < sc.water_depth_min_m
            {
                read.moisture = 0.0;
            }
            let demand = (sc.transpiration_m_per_s * areas[k] * read.moisture * air * dt).max(0.0);
            if demand > 0.0 && stock > 0.0 {
                for &(v, w) in entries {
                    let d = w * (view.pore(v as usize) - wp).max(0.0) * cap * volume;
                    let share = demand * d / stock;
                    if share > 0.0 {
                        wants.push((v, k as u32, share));
                    }
                }
            }
            ids.push((cell.site, s.species));
            reads.push(read);
            k += 1;
        }
    }
    reads
}

/// Credit each stock what the split gave it, `got[k]` for flat stock `k`.
pub(crate) fn credit(field: &mut GroundCover, got: &[f64]) {
    let mut k = 0usize;
    for cell in field.cells.iter_mut() {
        for s in cell.stocks.iter_mut() {
            s.water_m3 = got.get(k).copied().unwrap_or(0.0);
            k += 1;
        }
    }
}

/// A planned drink's shortfall, off the stock that asked.
pub(crate) fn debit(field: &mut GroundCover, site: Site, species: Species, d: f64) {
    if let Ok(i) = field.cells.binary_search_by_key(&site, |c| c.site)
        && let Some(s) = field.cells[i].stocks.iter_mut().find(|s| s.species == species)
    {
        s.water_m3 = (s.water_m3 - d).max(0.0);
    }
}

/// The light phase's receivers: per stock in field order, a stand-shaped stand-in on the
/// cell's face carrying the per-occupied-face base and foliage (what the species' layer
/// bands are read at), its foliage binned into the layers bottom-up as a stand's is.
pub(crate) fn receivers(config: &FloraConfig, field: &GroundCover) -> Vec<Stand> {
    let mut out = Vec::with_capacity(field.flat_len());
    for cell in &field.cells {
        for s in &cell.stocks {
            out.push(stand_in(config, cell.site, cell.faces, s));
        }
    }
    out
}

/// One stock as a stand-shaped stand-in on its cell's face, carrying the per-occupied-face
/// base and foliage, its foliage binned into the species' layers bottom-up as a stand's is:
/// what the light phase's receivers and the consumers' reads ([`stock_reach`]) read the
/// species' layer bands at.
fn stand_in(config: &FloraConfig, site: Site, faces: u32, s: &CoverStock) -> Stand {
    let sc = config.species(s.species);
    let a = (s.cover * f64::from(faces)).max(f64::MIN_POSITIVE);
    let mut st = Stand {
        id: u64::MAX,
        site,
        species: s.species,
        stage: crate::Stage::Alive,
        wood: s.wood / a,
        foliage: s.foliage / a,
        reserve: 0.0,
        light: 0.0,
        moisture: 0.0,
        water_m3: 0.0,
        mineral: 0.0,
        aeration_stress: 0.0,
        parcel: 0.0,
        layer_stock: [0.0; crate::MAX_FOLIAGE_LAYERS],
        profile_stage: 0,
        defence: 0.0,
        nectar: 0.0,
        fruit: 0.0,
        fruit_age_s: 0.0,
        fruit_rest_s: 0.0,
        crop: crate::Crop::default(),
        cured: false,
        dry_s: 0.0,
        support: None,
        place: crate::FaceLayer::Plant,
    };
    st.bin_foliage(sc, config.voxel_m);
    st
}

/// **Every layer of one stock**, trunks included, bottom-up (GC-PERCH): the layers a stand of
/// its species at the stock's per-occupied-face base on the cell's face has ([`stand_in`]),
/// discs, cells and per-face stocks alike. What a flyer lands, perches and shelters on, as on
/// a stand's crown.
pub fn stock_layers<'c>(config: &'c FloraConfig, site: Site, faces: u32, s: &CoverStock) -> crate::LayerIter<'c> {
    crate::layer_iter(config, &stand_in(config, site, faces, s), config.voxel_m)
}

// ------------------------------------------------------------------ consumers

/// **What a mouth can take from one stock** (GROUNDCOVER-3, plan §3.5, Wrysk's D4: a bite
/// takes from the sward stock of the cells under the mouth, each cell keeping its own refuge
/// and induced defence): over the species' foliage layers at the stock's per-occupied-face
/// base ([`stand_in`]) whose cell lies in `band` (every layer for `None`), `(edible, full)`
/// as **cell totals** — `edible` what they hold above their grazing floors (`graze_refuge`
/// of each layer's capacity, so `max(0, P − refuge · alpha · W)` when the band holds every
/// layer), `full` what they would hold above those floors at full foliage. The cover's band
/// is the cells over its support its layers sit in: one for a mat, two for a taller tuft.
/// No defence here: an offer scales `edible` by `1 − defence` ([`GroundCover::offer_at`]).
pub fn stock_reach(
    config: &FloraConfig,
    site: Site,
    faces: u32,
    s: &CoverStock,
    band: Option<&std::ops::RangeInclusive<i64>>,
) -> (f64, f64) {
    stock_reach_where(config, site, faces, s, band, |_| true)
}

/// [`stock_reach`] over only the foliage layers whose **disc** a mouth reaches
/// (GROUNDCOVER-PARITY): `covers(radius_v)` says whether a layer disc of `radius_v` voxels
/// around the cell's own column covers one of the mouth's columns — the test a stand's layer
/// disc of that radius on that face passes (the fauna's `disc_covers`; [`reach_span`] bounds
/// where to look). The layers' radii are a stand's
/// at the stock's per-occupied-face base ([`stand_in`]), so a cell is offered to the mouth
/// positions a stand of its species and size on its face would be. `|_| true` is
/// [`stock_reach`].
pub fn stock_reach_where(
    config: &FloraConfig,
    site: Site,
    faces: u32,
    s: &CoverStock,
    band: Option<&std::ops::RangeInclusive<i64>>,
    covers: impl Fn(f64) -> bool,
) -> (f64, f64) {
    let a = s.cover * f64::from(faces);
    if !(a > 0.0) {
        return (0.0, 0.0);
    }
    let st = stand_in(config, site, faces, s);
    let (mut edible, mut full, mut whole) = (0.0, 0.0, 0.0);
    for l in crate::layer_iter(config, &st, config.voxel_m).filter(|l| l.kind.bears_foliage()) {
        whole += l.stock - l.floor;
        if band.is_some_and(|b| !b.contains(&l.cell)) || !covers(l.radius_v) {
            continue;
        }
        edible += l.edible();
        full += (l.capacity - l.floor).max(0.0);
    }
    // The stock keeps one foliage scalar, re-binned bottom-up after every bite, so a layer
    // can show stock above its own floor while the stock as a whole sits at its floors
    // (a two-layer cover bitten down leaves it all in the low layer). The whole stock's
    // floor caps what any band offers: `max(0, P − refuge · alpha · W)`, plan §3.5. Float
    // residue at the floors is dust, as a layer's is.
    let whole = if whole > crate::layers::EDIBLE_DUST { whole } else { 0.0 };
    (edible.min(whole) * a, full * a)
}

/// **The widest disc span a field stock of `species` reaches** (GROUNDCOVER-PARITY), in whole
/// cells: `floor` of its widest foliage layer's radius (over every profile stage) at its
/// widest crown radius (`crown_radius_m`, either end), in voxels of `config.voxel_m`. A stand
/// of the species never spreads a layer disc wider, at any size, so a consumer looking for
/// the field cells whose discs may cover a column looks this far around it. 0 for a species
/// with no foliage layer.
pub fn reach_span(config: &FloraConfig, species: Species) -> i64 {
    let sc = config.species(species);
    let crown = sc.crown_radius_m[0].max(sc.crown_radius_m[1]).max(0.0) / config.voxel_m;
    sc.profile
        .iter()
        .flat_map(|p| p.layers.iter())
        .filter(|l| l.kind.bears_foliage())
        .map(|l| (l.radius * crown).max(0.0).floor() as i64)
        .max()
        .unwrap_or(0)
}

/// [`reach_span`] over every species the field holds ([`in_field`]): how far around a
/// column any field cell's disc may reach. 0 with the switch off.
pub fn field_reach_span(config: &FloraConfig) -> i64 {
    Species::ALL.iter().filter(|&&s| in_field(config, s)).map(|&s| reach_span(config, s)).max().unwrap_or(0)
}

/// **How the occupancy shows one cell** (plan §3.6): the rows its covers' foliage layers
/// span over the support and whether any of them holds foliage above its grazing floor
/// (`ENV_FOLIAGE`) or none does (`ENV_STRIPPED`) — the stands' class rule (a layer with
/// edible stock is foliage to an eye, one without is a stripped crown), with the cell as
/// one claimant. The quantised level is that class and the rows: a cell's showing changes
/// only when it is grazed to its floors or regrows past them, or its tuft gains or loses a
/// row, never on growth that crosses neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub site: Site,
    /// The lowest and highest cell rows (`y`) the cell's foliage layers occupy.
    pub rows: (i64, i64),
    /// Some cover holds foliage above its grazing floor.
    pub foliage: bool,
    /// **The disc it shows over** (GROUNDCOVER-PARITY): the columns at offsets `(dx, dz)`
    /// from the cell's own with `dx² + dz² ≤ reach2`, `floor(r²)` of its widest foliage
    /// layer's disc radius `r` in voxels — exactly the integer disc a stand's layer of that
    /// radius on this face covers (0: the cell's own column only). The rows are the union of
    /// its layers' rows, laid over that one disc.
    pub reach2: u32,
}

impl Shown {
    /// The disc's span in whole cells, `floor(√reach2)`.
    pub fn span(&self) -> i64 {
        let mut r = (f64::from(self.reach2)).sqrt() as i64;
        while r * r > i64::from(self.reach2) {
            r -= 1;
        }
        while (r + 1) * (r + 1) <= i64::from(self.reach2) {
            r += 1;
        }
        r
    }
}

/// A consumer's place in a field's change log ([`GroundCover::changes_since`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldCursor {
    id: u64,
    at: u64,
    /// The field held no cell when the consumer laid it: nothing of it was laid.
    empty: bool,
}

/// The longest change log kept before it is dropped whole; a consumer behind it re-lays
/// every cell. A buffer size, not an ecological number.
const SHOW_LOG_CAP: usize = 1 << 16;

static NEXT_SHOW_LOG: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The showing of every cell as of the last sync, sorted by site, and the **dirty list**:
/// every cell whose showing changed since — a plant step's sync, a bite, a founding or a
/// clear — as an append-only log a consumer reads from its cursor. Every copy (a clone, a
/// load) is a new log, so a consumer holding another's cursor re-lays everything.
struct ShowLog {
    id: u64,
    shown: Vec<Shown>,
    dirty: Vec<Site>,
    /// The log position of `dirty[0]`.
    base: u64,
}

impl ShowLog {
    fn fresh() -> ShowLog {
        ShowLog {
            id: NEXT_SHOW_LOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            shown: Vec::new(),
            dirty: Vec::new(),
            base: 0,
        }
    }

    fn push(&mut self, site: Site) {
        if self.dirty.len() >= SHOW_LOG_CAP {
            self.base += self.dirty.len() as u64;
            self.dirty.clear();
        }
        self.dirty.push(site);
    }
}

impl Default for ShowLog {
    fn default() -> ShowLog {
        ShowLog::fresh()
    }
}

impl Clone for ShowLog {
    fn clone(&self) -> ShowLog {
        ShowLog { shown: self.shown.clone(), ..ShowLog::fresh() }
    }
}

impl std::fmt::Debug for ShowLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ShowLog({} shown, {} dirty)", self.shown.len(), self.dirty.len())
    }
}

impl GroundCover {
    /// The cells on column `x` (any `y`, any `z`), in site order: the field is sorted by
    /// `(x, y, z)`, so a column `(x, z)` is this run filtered by `z`.
    pub fn column(&self, x: u32) -> &[FieldCell] {
        let a = self.cells.partition_point(|c| c.site.x < x);
        let b = a + self.cells[a..].partition_point(|c| c.site.x == x);
        &self.cells[a..b]
    }

    /// The cell's **edible stock**, `Σ_s` of every cover's foliage above its grazing floors
    /// over all its layers ([`stock_reach`]), no defence: what a feeding cone and a hunt cue
    /// read of it. 0 for no cell.
    pub fn edible_at(&self, config: &FloraConfig, site: Site) -> f64 {
        self.cell_at(site)
            .map_or(0.0, |c| c.stocks.iter().map(|s| stock_reach(config, c.site, c.faces, s, None).0).sum())
    }

    /// `(edible, full)` of one species' stock on `site` inside `band` ([`stock_reach`]).
    pub fn reach_of(
        &self,
        config: &FloraConfig,
        site: Site,
        species: Species,
        band: Option<&std::ops::RangeInclusive<i64>>,
    ) -> (f64, f64) {
        self.reach_of_where(config, site, species, band, |_| true)
    }

    /// [`GroundCover::reach_of`] over only the layers whose disc reaches the mouth
    /// ([`stock_reach_where`]).
    pub fn reach_of_where(
        &self,
        config: &FloraConfig,
        site: Site,
        species: Species,
        band: Option<&std::ops::RangeInclusive<i64>>,
        covers: impl Fn(f64) -> bool,
    ) -> (f64, f64) {
        self.cell_at(site)
            .and_then(|c| c.stock(species).map(|s| stock_reach_where(config, c.site, c.faces, s, band, &covers)))
            .unwrap_or((0.0, 0.0))
    }

    /// **A mouth band's offer at one cell** (plan §3.5): among the covers on `site` that
    /// `accept` takes, the one with the most `(1 − defence) × edible` inside `band`, ties to
    /// the lower species: `(species, edible, offer)` — `edible` the stock a bite diminishes
    /// on, `offer` what a bite would get (the defence shrinks the bite at the withdrawal).
    /// `None` when nothing in the band is above its floor.
    pub fn offer_at(
        &self,
        config: &FloraConfig,
        site: Site,
        band: &std::ops::RangeInclusive<i64>,
        accept: impl Fn(Species) -> bool,
    ) -> Option<(Species, f64, f64)> {
        let c = self.cell_at(site)?;
        Self::offer_in(config, c, band, accept)
    }

    /// [`GroundCover::offer_at`] of a cell in hand.
    pub fn offer_in(
        config: &FloraConfig,
        c: &FieldCell,
        band: &std::ops::RangeInclusive<i64>,
        accept: impl Fn(Species) -> bool,
    ) -> Option<(Species, f64, f64)> {
        Self::offer_in_where(config, c, band, accept, |_| true)
    }

    /// [`GroundCover::offer_in`] over only the layers whose disc reaches the mouth
    /// (`covers(radius_v)`, [`stock_reach_where`]): a mouth's offer from a cell off its own
    /// columns, as from a stand on that face.
    pub fn offer_in_where(
        config: &FloraConfig,
        c: &FieldCell,
        band: &std::ops::RangeInclusive<i64>,
        accept: impl Fn(Species) -> bool,
        covers: impl Fn(f64) -> bool,
    ) -> Option<(Species, f64, f64)> {
        let mut best: Option<(Species, f64, f64)> = None;
        for s in c.stocks.iter().filter(|s| s.foliage > 0.0 && accept(s.species)) {
            let (edible, _) = stock_reach_where(config, c.site, c.faces, s, Some(band), &covers);
            if !(edible > 0.0) {
                continue;
            }
            let offer = (1.0 - s.defence.clamp(0.0, 1.0)) * edible;
            if best.is_none_or(|(_, _, o)| offer > o) {
                best = Some((s.species, edible, offer));
            }
        }
        best
    }

    /// **The cell a bite of `species` on `site` comes from**, for the presenter: the lowest
    /// of its foliage layers inside `band` holding foliage above its floor, on the cell's own
    /// column. `None` when the band reaches none of it.
    pub fn bitten_cell(
        &self,
        config: &FloraConfig,
        site: Site,
        species: Species,
        band: &std::ops::RangeInclusive<i64>,
    ) -> Option<Site> {
        let c = self.cell_at(site)?;
        let s = c.stock(species)?;
        let st = stand_in(config, c.site, c.faces, s);
        crate::layer_iter(config, &st, config.voxel_m)
            .filter(|l| l.kind.bears_foliage() && l.edible() > 0.0 && band.contains(&l.cell) && l.cell >= 0)
            .map(|l| l.cell)
            .min()
            .map(|y| Site { y: y as u32, ..site })
    }

    /// How the occupancy shows `cell` now ([`Shown`]); `None` for a cell with no foliage
    /// layer.
    pub fn shown_of(config: &FloraConfig, cell: &FieldCell) -> Option<Shown> {
        let mut rows: Option<(i64, i64)> = None;
        let mut foliage = false;
        let mut reach2 = 0u32;
        for s in cell.stocks.iter().filter(|s| s.cover > 0.0) {
            let st = stand_in(config, cell.site, cell.faces, s);
            for l in crate::layer_iter(config, &st, config.voxel_m).filter(|l| l.kind.bears_foliage()) {
                rows = Some(rows.map_or(l.cells, |(lo, hi)| (lo.min(l.cells.0), hi.max(l.cells.1))));
                foliage |= l.edible() > 0.0;
                let r2 = (l.radius_v * l.radius_v).floor();
                if r2.is_finite() && r2 > 0.0 {
                    reach2 = reach2.max(r2.min(f64::from(u32::MAX)) as u32);
                }
            }
        }
        rows.map(|rows| Shown { site: cell.site, rows, foliage, reach2 })
    }

    /// The end of the change log: a consumer that has laid every cell as it stands now
    /// keeps this.
    pub fn cursor(&self) -> FieldCursor {
        FieldCursor { id: self.show.id, at: self.show.base + self.show.dirty.len() as u64, empty: self.cells.is_empty() }
    }

    /// **The dirty list since `cursor`**: every cell whose showing may have changed since,
    /// possibly repeated, or `None` when the log no longer reaches back that far or is
    /// another field's — the consumer then re-lays every cell. Re-reading each listed
    /// cell's [`GroundCover::shown_of`] (or its absence) brings a consumer's copy up to date.
    /// A consumer that laid an empty field, asking of an empty field, has nothing to change
    /// whichever field it was (the switch off: a copied world never forces a re-lay).
    pub fn changes_since(&self, cursor: FieldCursor) -> Option<&[Site]> {
        if cursor.empty && self.cells.is_empty() {
            return Some(&[]);
        }
        let log = &self.show;
        let end = log.base + log.dirty.len() as u64;
        (cursor.id == log.id && cursor.at >= log.base && cursor.at <= end)
            .then(|| &log.dirty[(cursor.at - log.base) as usize..])
    }
}

/// **Bring the showing up to date** after a plant step: every cell's [`Shown`] read again
/// and compared with the last sync's; each cell that changed, came or went joins the dirty
/// list. One pass over the cells per plant step; the consumers re-lay only what it lists.
pub(crate) fn sync_shown(config: &FloraConfig, field: &mut GroundCover) {
    if field.cells.is_empty() && field.show.shown.is_empty() {
        return;
    }
    let next: Vec<Shown> = field.cells.iter().filter_map(|c| GroundCover::shown_of(config, c)).collect();
    let old = std::mem::take(&mut field.show.shown);
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < next.len() {
        match (old.get(i), next.get(j)) {
            (Some(a), Some(b)) if a.site == b.site => {
                if a != b {
                    field.show.push(b.site);
                }
                i += 1;
                j += 1;
            }
            (Some(a), b) if b.is_none_or(|b| a.site < b.site) => {
                field.show.push(a.site);
                i += 1;
            }
            (_, Some(b)) => {
                field.show.push(b.site);
                j += 1;
            }
            (_, None) => unreachable!("the walk ends when both lists do"),
        }
    }
    field.show.shown = next;
}

/// **A grazer's bite of the field** (`Meal::Field`, D4): up to `want` of `species`' foliage
/// on the cell `site`, from the layers whose cell lies in `band`, never below their grazing
/// floors. The induced defence takes its share first — the bite gets `(1 − defence)` of the
/// ask — and a bite that took anything raises the stock's defence by `defence_per_bite`
/// toward 1, as a stand's does. The mineral leaves by the stock's fraction rule, the energy
/// at the species' density. Returns `(organic, mineral, energy)` for the caller to book, or
/// `None`, moving nothing, when there is nothing to take. The cell's showing is refreshed
/// and, if it changed, listed dirty.
pub(crate) fn bite(
    config: &FloraConfig,
    field: &mut GroundCover,
    site: Site,
    species: Species,
    want: f64,
    band: &std::ops::RangeInclusive<i64>,
) -> Option<(f64, f64, f64)> {
    if !(want > 0.0) || !want.is_finite() {
        return None;
    }
    let ci = field.cells.binary_search_by_key(&site, |c| c.site).ok()?;
    let (faces, sc) = (field.cells[ci].faces, config.species(species));
    let s = field.cells[ci].stocks.iter_mut().find(|s| s.species == species)?;
    let want = want * (1.0 - s.defence.clamp(0.0, 1.0));
    if !(want > 0.0) {
        return None;
    }
    let (edible, _) = stock_reach(config, site, faces, s, Some(band));
    let organic = want.min(edible).min(s.foliage.max(0.0));
    if !(organic > 0.0) {
        return None;
    }
    let before = s.organic();
    s.foliage -= organic;
    let mineral = pull(&mut s.mineral, before, organic);
    let rise = sc.defence_per_bite;
    if rise > 0.0 {
        s.defence += rise.min(1.0) * (1.0 - s.defence);
    }
    refresh_shown(config, field, ci);
    Some((organic, mineral, sc.energy_density * organic))
}

/// One cell's showing after a change between plant steps: updated in place and listed dirty
/// when it moved; a cell the last sync did not see is listed for the next to store.
fn refresh_shown(config: &FloraConfig, field: &mut GroundCover, ci: usize) {
    let site = field.cells[ci].site;
    let now = GroundCover::shown_of(config, &field.cells[ci]);
    match field.show.shown.binary_search_by_key(&site, |s| s.site) {
        Ok(k) if now == Some(field.show.shown[k]) => {}
        Ok(k) => {
            match now {
                Some(n) => field.show.shown[k] = n,
                None => {
                    field.show.shown.remove(k);
                }
            }
            field.show.push(site);
        }
        Err(_) => field.show.push(site),
    }
}

// ------------------------------------------------------------------ root access

/// **The explicit root-access weights** (Astra §9), per stock in field order:
/// `entries[start[k]..start[k + 1]]` are `(voxel, weight)`. Keyed by the world's terrain
/// identity and revision, its dimensions, the field's generation and the knobs that shape
/// it; rebuilt whole when any moves.
#[derive(Default)]
struct AccessCache {
    key: Option<AccessKey>,
    start: Vec<u32>,
    entries: Vec<(u32, f64)>,
}

#[derive(Clone, PartialEq)]
struct AccessKey {
    terrain: (u64, u64),
    dims: (u32, u32, u32),
    generation: u64,
    side: u64,
    roots: Vec<(u32, u32)>,
}

impl Clone for AccessCache {
    fn clone(&self) -> AccessCache {
        AccessCache::default()
    }
}

impl std::fmt::Debug for AccessCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccessCache")
    }
}

fn sync_access(config: &FloraConfig, field: &mut GroundCover, view: &VoxelView<'_>) {
    let c = view.config;
    let key = view.terrain_cache_key().map(|terrain| AccessKey {
        terrain,
        dims: (c.width, c.height, c.depth),
        generation: field.generation,
        side: config.groundcover_root_side_weight.to_bits(),
        roots: Species::ALL
            .iter()
            .map(|&s| (config.species(s).rooting_depth, config.species(s).rooting_radius))
            .collect(),
    });
    if key.is_some() && field.access.key == key {
        return;
    }
    #[cfg(feature = "profile")]
    let _reader_timer = field.access.key.as_ref().zip(key.as_ref()).is_some_and(|(a, b)| a.terrain != b.terrain).then(|| {
        let mut t = cubarium_voxel::profile::reader_timer(cubarium_voxel::profile::Reader::TurfAccess);
        t.whole();
        t
    });
    let side = config.groundcover_root_side_weight.max(0.0);
    let mut start = Vec::with_capacity(field.flat_len() + 1);
    let mut entries = Vec::new();
    start.push(0u32);
    for cell in &field.cells {
        for s in &cell.stocks {
            let sc = config.species(s.species);
            root_access_into(view, cell.site, sc.rooting_depth, sc.rooting_radius, side, &mut entries);
            start.push(entries.len() as u32);
        }
    }
    field.access = AccessCache { key, start, entries };
}

/// **One face's root access** into `out`: for every column within `radius` of `site`
/// (`x` wrapping, `z` clipped), **every** soil cell in the root window — rows
/// `site.y + 1 − depth ..= site.y`, top down — at weight 1 for the face's own column and
/// `side` for the rest. That is a stand's root box on the same face (`step::read_root_box`:
/// the same cells; at `side` 1 the same equal weights), so the field's moisture, its
/// saturated share, its drink split and its cure clock read the water a stand there reads
/// (GROUNDCOVER-PARITY: reading only each column's top soil cell made the field cure early
/// and wake in one sweep, the top cell drying and wetting first). Columns with no soil in
/// the window give nothing. Public for the test pass.
pub fn root_access_into(view: &VoxelView<'_>, site: Site, depth: u32, radius: u32, side: f64, out: &mut Vec<(u32, f64)>) {
    let c = view.config;
    let span = depth.min(site.y + 1);
    if span == 0 {
        return;
    }
    let r = i64::from(radius);
    let y_lo = site.y + 1 - span;
    let wrap = c.wrap();
    let xs = wrap.x_span(site.x, radius);
    let (x0, xn) = if wrap.wrap_z { (i64::from(xs.start), i64::from(xs.len)) } else { (i64::from(site.x) - r, 2 * r + 1) };
    for z in wrap.z_span(site.z, radius).iter() {
        for raw_x in x0..x0 + xn {
            let x = i64::from(wrap.x(raw_x));
            let own = if wrap.wrap_z { x == i64::from(site.x) && z == site.z } else { raw_x == i64::from(site.x) && z == site.z };
            let w = if own { 1.0 } else { side };
            if !(w > 0.0) {
                continue;
            }
            for y in (y_lo..=site.y).rev() {
                let i = c.index(x, y, z as u32);
                if view.material[i] == Material::Soil {
                    out.push((i as u32, w));
                }
            }
        }
    }
}

// ------------------------------------------------------------------ growth

/// **The field's growth** for one plant step, after the stands': every stock's budget, then
/// the viability rule. `light[k]` and `reads[k]` are flat stock `k`'s from this step's reads.
pub(crate) fn grow(
    config: &FloraConfig,
    field: &mut GroundCover,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    light: &[f64],
    reads: &[FieldRead],
    climate: Climate,
) {
    let mut k = 0usize;
    let mut changed = false;
    for cell in field.cells.iter_mut() {
        let gi = ground_slot(ground, cell.site);
        let faces = f64::from(cell.faces);
        let mut causes = [DeathCause::Starved; Species::COUNT];
        for (j, s) in cell.stocks.iter_mut().enumerate() {
            let l = light.get(k).copied().unwrap_or(0.0);
            let r = reads.get(k).copied().unwrap_or_default();
            k += 1;
            causes[j] = grow_stock(config, s, faces, &mut ground[gi], l, r, climate, ledger);
        }
        // Cover retreats to what its base holds alive, then a remnant dies whole.
        for (j, s) in cell.stocks.iter_mut().enumerate() {
            let cause = causes[j];
            let sc = config.species(s.species);
            let holds = s.wood.max(0.0) / (faces * sc.alive_min.max(f64::MIN_POSITIVE));
            if holds < s.cover {
                ledger.cover_lost[cause.index()][s.species.index()] += (s.cover - holds) * faces;
                s.cover = holds;
            }
        }
        changed |= settle_viability(config, cell, ground, ledger, &causes);
    }
    if changed {
        field.cells.retain(|c| !c.stocks.is_empty());
        field.generation += 1;
    }
}

/// One stock's budget: a stand's (`step::grow_stand_cause`) on cell totals, with no crop,
/// nectar, fruit or layers. Returns the cause any cover lost this step is booked under
/// (drought while dormant, starvation otherwise).
#[allow(clippy::too_many_arguments)]
fn grow_stock(
    config: &FloraConfig,
    s: &mut CoverStock,
    faces: f64,
    g: &mut Ground,
    l_eff: f64,
    read: FieldRead,
    climate: Climate,
    ledger: &mut FloraLedger,
) -> DeathCause {
    let Climate { daylight, upkeep, night, to_dawn_s, dt, .. } = climate;
    let sc = config.species(s.species);
    let si = s.species.index();
    let e_v = sc.energy_density;
    let mu = read.moisture;
    s.light = l_eff;
    s.moisture = mu;

    // The induced defence relaxes at its half-life.
    if s.defence > 0.0 && sc.defence_half_life_s > 0.0 {
        s.defence *= 0.5f64.powf(dt / sc.defence_half_life_s);
        if s.defence < 1e-12 {
            s.defence = 0.0;
        }
    }

    // Aeration stress, closing on its target first-order (the stand's rule).
    let tol = sc.establish_saturated_max;
    let target = if tol >= 1.0 { 0.0 } else { ((read.saturated - tol) / (1.0 - tol)).clamp(0.0, 1.0) };
    let was = s.aeration_stress;
    let stress = if target > was {
        (was + decay_share(sc.stress_rate_per_s, dt) * (target - was)).clamp(0.0, 1.0)
    } else if target < was {
        (was - decay_share(sc.relax_rate_per_s, dt) * (was - target)).clamp(0.0, 1.0)
    } else {
        was
    };
    s.aeration_stress = stress;

    let n0 = g.mineral;
    let n_face = n0.max(0.0) / faces;
    let night = if sc.trophic == Trophic::Photo { night } else { 1.0 };

    // Curing, per species per cell.
    if sc.cure_after_s > 0.0 && sc.trophic == Trophic::Photo {
        let r = CureRead {
            available: read.available,
            moisture: mu,
            light_eff: l_eff,
            stress,
            mineral: n_face,
            wood: s.wood,
            foliage: s.foliage,
        };
        let step = cure_step(sc, s.cured, &mut s.dry_s, &r, dt);
        match step {
            CureStep::Green => {}
            CureStep::Wake => {
                s.cured = false;
                ledger.cure_wakes[si] += 1;
            }
            CureStep::Cure | CureStep::Dormant => {
                if step == CureStep::Cure {
                    let shed = (sc.cure_shed.clamp(0.0, 1.0) * s.foliage).max(0.0);
                    let before = s.organic();
                    s.foliage -= shed;
                    let m = pull(&mut s.mineral, before, shed);
                    add_litter_cap(config.litter_energy_cap, g, shed, m, e_v * shed, ledger);
                    ledger.shed_organic[si] += shed;
                    ledger.cure_shed_organic[si] += shed;
                    ledger.cures[si] += 1;
                    s.cured = true;
                    s.dry_s = 0.0;
                }
                // Dormant: `cure_upkeep` of maintenance from the reserve, dieback on what
                // it cannot pay; the clock runs.
                let m = (sc.maintenance * upkeep * night * sc.cure_upkeep * s.wood * dt).max(0.0);
                let mut budget = Budget::new(0.0, 0.0);
                let unpaid = budget.upkeep(&mut s.reserve, m).unpaid;
                let respired = budget.close();
                book_respired(ledger, si, respired, e_v * respired);
                dieback(s, g, sc.dieback * unpaid, e_v);
                s.dry_s += dt;
                if sc.cure_max_s > 0.0 && s.dry_s >= sc.cure_max_s {
                    // The drought outlasted the dormancy: the viability rule takes it. Its
                    // cover is booked lost here, since the rule books the cover left (none).
                    ledger.cover_lost[DeathCause::Drought.index()][si] += s.cover.max(0.0) * faces;
                    s.cover = 0.0;
                }
                return DeathCause::Drought;
            }
        }
    }

    // ---- income and demands, linear in the totals; capacities from the occupied area
    let prod = if sc.trophic == Trophic::Photo { config.productivity_scale.max(0.0) } else { 1.0 };
    let (w0, p0, q0) = (s.wood, s.foliage, s.reserve);
    let area = s.cover * faces;
    let p_cap = sc.alpha * w0;
    let q_max = sc.reserve_cap * w0;
    let w_cap = sc.wood_max * area;
    let m = sc.maintenance * upkeep * night * w0 * dt;
    let d_p = (p_cap - p0).max(0.0).min(sc.foliage_rate * prod * w0 * dt);
    let d_w = (w_cap - w0).max(0.0).min(sc.wood_rate * prod * w0 * dt);
    let d_q = (q_max - q0).max(0.0);
    let monod = if n_face + sc.nutrient_half > 0.0 { n_face / (n_face + sc.nutrient_half) } else { 0.0 };
    let a = photosynthesis(sc.assimilation * prod, l_eff * p0, daylight, mu, (1.0 - stress) * monod, dt)
        .min(sc.nutrient_draw_max * n0 * dt)
        .min(tissue_funded(n0, sc.n_tissue))
        .max(0.0)
        .min(m + (1.0 + sc.build) * (d_p + d_w) + d_q);
    ledger.fixed_in += a;
    ledger.light_in += e_v * a;

    let mut budget = Budget::new(a, tissue_funded(n0.max(0.0), sc.n_tissue));
    let unpaid = budget.upkeep(&mut s.reserve, m).unpaid;
    let dq_s = budget.store((sc.reserve_share * budget.income).min(d_q));
    s.reserve += dq_s;
    let dp_a = budget.build(d_p, sc.build);
    let mut night_left = match (sc.trophic, to_dawn_s) {
        (Trophic::Photo, Some(t)) => {
            let hold = m / dt * t + sc.night_floor * q_max;
            Some((s.reserve - hold).max(0.0) / t.max(sc.night_min_s) * dt)
        }
        _ => None,
    };
    let flush_light = if night_left.is_none() && sc.trophic == Trophic::Photo { daylight } else { 1.0 };
    let flush_to = sc.reflush_below * sc.reflush_cap(w0 / area.max(f64::MIN_POSITIVE)) * area;
    let dp_q = if p0 < flush_to {
        let mut want = ((d_p - dp_a) * flush_light).min((flush_to - p0 - dp_a).max(0.0));
        if let Some(left) = night_left {
            want = want.min(left / (1.0 + sc.build));
        }
        let x = budget.build_from(&mut s.reserve, want, sc.build);
        if let Some(left) = night_left.as_mut() {
            let cost = (1.0 + sc.build) * x;
            *left = (*left - cost).max(0.0);
            ledger.night_spend[si][0] += cost;
        }
        x
    } else {
        0.0
    };
    s.foliage += dp_a + dp_q;
    ledger.foliage_built[si] += dp_a + dp_q;
    let dw = budget.build(d_w, sc.build);
    s.wood += dw;
    let dq_r = budget.store((d_q - dq_s).max(0.0));
    s.reserve += dq_r;
    let respired = budget.close();
    book_respired(ledger, si, respired, e_v * respired);

    // The new tissue's mineral, from the cell's pool.
    let need = (sc.n_tissue * (dq_s + dp_a + dw + dq_r)).max(0.0);
    let settled = settle_mineral(0.0, need, g.mineral);
    s.mineral += settled.drawn - settled.released;
    g.mineral += settled.released - settled.drawn;

    // Senescence to litter, dieback to dead wood.
    let shed = (sc.senescence * night * s.foliage * dt).min(s.foliage).max(0.0);
    if shed > 0.0 {
        let before = s.organic();
        s.foliage -= shed;
        let sm = pull(&mut s.mineral, before, shed);
        add_litter_cap(config.litter_energy_cap, g, shed, sm, e_v * shed, ledger);
        ledger.shed_organic[si] += shed;
    }
    dieback(s, g, sc.dieback * unpaid, e_v);
    DeathCause::Starved
}

fn book_respired(ledger: &mut FloraLedger, si: usize, organic: f64, heat: f64) {
    ledger.respired_out += organic;
    ledger.heat_out += heat;
    ledger.stand_respired[si] += organic;
}

/// `amount` of base to the cell's dead wood, with its mineral and energy.
pub(crate) fn dieback(s: &mut CoverStock, g: &mut Ground, amount: f64, e_v: f64) {
    let d = s.wood.min(amount).max(0.0);
    if !(d > 0.0) {
        return;
    }
    let before = s.organic();
    s.wood -= d;
    let m = pull(&mut s.mineral, before, d);
    g.dead_wood += d;
    g.dead_wood_mineral += m;
    g.dead_wood_energy += e_v * d;
}

/// The mineral of `moved` units out of a stock of `before`, pro rata (`step::pull_mineral`).
pub(crate) fn pull(mineral: &mut f64, before: f64, moved: f64) -> f64 {
    if moved <= 0.0 || before <= 0.0 || *mineral <= 0.0 {
        return 0.0;
    }
    let out = if moved >= before { *mineral } else { cubarium_voxel::pro_rata(*mineral, moved, before) };
    *mineral -= out;
    out
}

/// `share` of every stock to the ground: base to dead wood, foliage, reserve and parcel to
/// litter, the mineral with each by organic share. Cover is the caller's.
pub(crate) fn kill_share(config: &FloraConfig, s: &mut CoverStock, g: &mut Ground, ledger: &mut FloraLedger, share: f64) {
    let share = share.clamp(0.0, 1.0);
    let e_v = config.species(s.species).energy_density;
    let (w, rest) = (s.wood * share, (s.foliage + s.reserve + s.parcel) * share);
    let total = s.organic();
    let m = if share >= 1.0 { s.mineral } else { s.mineral * share };
    let wm = if total > 0.0 { cubarium_voxel::pro_rata(m, s.wood, total) } else { 0.0 };
    s.wood -= w;
    s.foliage -= s.foliage * share;
    s.reserve -= s.reserve * share;
    s.parcel -= s.parcel * share;
    s.mineral -= m;
    g.dead_wood += w;
    g.dead_wood_mineral += wm;
    g.dead_wood_energy += e_v * w;
    add_litter_cap(config.litter_energy_cap, g, rest, (m - wm).max(0.0), e_v * rest, ledger);
}

/// **The viability rule**: every stock of `cell` under `groundcover_cover_min` (or with no
/// base left) dies whole to the cell's ground, under `causes[j]` for the cell's `j`-th
/// stock. Returns whether any stock went.
pub(crate) fn settle_viability(
    config: &FloraConfig,
    cell: &mut FieldCell,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    causes: &[DeathCause; Species::COUNT],
) -> bool {
    let floor = config.groundcover_cover_min;
    let viable = |s: &CoverStock| s.cover >= floor && s.cover > 0.0 && s.wood > 0.0;
    if cell.stocks.iter().all(viable) {
        return false;
    }
    let faces = f64::from(cell.faces);
    let site = cell.site;
    let before = cell.stocks.len();
    let mut keep = Vec::with_capacity(before);
    for (j, mut s) in cell.stocks.drain(..).enumerate() {
        if viable(&s) {
            keep.push(s);
            continue;
        }
        let cause = causes[j.min(Species::COUNT - 1)];
        let gi = ground_slot(ground, site);
        ledger.cover_lost[cause.index()][s.species.index()] += s.cover.max(0.0) * faces;
        ledger.cover_extinct[s.species.index()] += 1;
        kill_share(config, &mut s, &mut ground[gi], ledger, 1.0);
    }
    cell.stocks = keep;
    cell.stocks.len() != before
}

/// The ground slot of `site`, created empty if missing (a cell always has one from its
/// founding; empty is the only creation that books nothing).
pub(crate) fn ground_slot(ground: &mut Vec<Ground>, site: Site) -> usize {
    match ground.binary_search_by_key(&site, |g| g.site) {
        Ok(i) => i,
        Err(i) => {
            ground.insert(i, Ground::new(site, 0.0));
            i
        }
    }
}

/// The light the field's receivers get, through [`crate::step::light_response`].
pub(crate) fn respond(config: &FloraConfig, receivers: &[Stand], open: Vec<f64>) -> Vec<f64> {
    receivers
        .iter()
        .zip(open)
        .map(|(r, l)| crate::step::light_response(config.species(r.species), l))
        .collect()
}

/// Whether ground-cover species run in the field (and never as stands).
pub(crate) fn in_field(config: &FloraConfig, species: Species) -> bool {
    config.groundcover_field && config.species(species).ground_cover
}

/// **One stock as a drawable stand** (read-only accessor for GROUNDCOVER-4's tufts): the
/// stand-shaped stand-in the light phase and the consumers read ([`stand_in`]: the
/// per-occupied-face base and foliage, binned into the species' layers), carrying the
/// stock's moisture, cure and per-occupied-face parcel, which a model's wilt, cured colour
/// and ripe accents read. Its id is the caller's to set.
pub fn drawn_stand(config: &FloraConfig, cell: &FieldCell, stock: &CoverStock) -> Stand {
    let mut st = stand_in(config, cell.site, cell.faces, stock);
    let a = (stock.cover * f64::from(cell.faces)).max(f64::MIN_POSITIVE);
    st.moisture = stock.moisture;
    st.light = stock.light;
    st.cured = stock.cured;
    st.dry_s = stock.dry_s;
    st.parcel = stock.parcel / a;
    st.defence = stock.defence;
    st
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for GroundCover {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "seeds"), &self.seeds);
        self.cells.heap_bytes(r, &child(p, "cells"));
        self.access.heap_bytes(r, &child(p, "access"));
        self.show.heap_bytes(r, &child(p, "show"));
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for FieldCell {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "stocks"), &self.stocks);
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for ShowLog {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "shown"), &self.shown);
        r.vec(&child(p, "dirty"), &self.dirty);
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for AccessCache {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "start"), &self.start);
        r.vec(&child(p, "entries"), &self.entries);
        self.key.heap_bytes(r, &child(p, "key"));
    }
}

/// Retained allocation capacities; observation only.
impl cubarium_voxel::memory::HeapBytes for AccessKey {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "roots"), &self.roots);
    }
}

impl GroundCover {
    pub(crate) fn trim_capacity(&mut self) -> usize {
        use cubarium_voxel::memory::trim_vec;
        let mut saved = trim_vec(&mut self.cells) + trim_vec(&mut self.seeds);
        for cell in &mut self.cells { saved += trim_vec(&mut cell.stocks); }
        saved
    }
}
