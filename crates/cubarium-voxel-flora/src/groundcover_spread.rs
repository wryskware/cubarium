//! **The ground-cover field's spread, seeds and succession** (GROUNDCOVER-2,
//! `design/groundcover-field-plan-2026-10-18.md` slice 2, items 3.3.5–3.3.8, behind
//! [`FloraConfig::groundcover_field`]). Slice 1 ([`crate::groundcover`]) let a cell's cover
//! only shrink; this module is how it grows and moves. Every number is a stand knob the
//! species already carries: nothing here is a new ecological constant.
//!
//! # Propagules (every plant step)
//!
//! A stock is `A = cover · faces` stand-equivalents (one full-cover face holds one adult
//! stand, slice 1's unit). Its saving rule is a stand's (`seeds::propagate`) on those
//! totals: while its per-face base `W / A` is at least `donor_min` and it is not cured, it
//! asks `propagule_rate · dt · A` (times the caps' fullness factor where
//! `propagule_cap_share` says so), funded from its reserve above `donor_reserve_floor ·
//! reserve_cap · W`, construction (`build`) respired, the rest saved in
//! [`crate::CoverStock::parcel`].
//!
//! # Dispatch (each cell at its check)
//!
//! A cell is dispatched on its seed-bank check phase (`seeds::check_phase`, every
//! `seed_check_s`), so the work is spread over the period. Each whole package
//! (`seeds::package_of`) in a stock's parcel takes one keyed draw:
//!
//! - with probability `clonal_share` a **runner** (vegetative spread, plan 3.3.5). Its
//!   receiver is drawn uniformly among the cell's own face and the support faces of the
//!   columns within `runner_reach` (within one voxel of height, as a runner crawls:
//!   `seeds::support_near`), and it roots there with probability equal to the receiver's
//!   **room** — its free fraction, plus the cover of any ground cover the species' runners
//!   may root through (`seeds::runner_may_take`: `runners_overtop` and `overtop_covers`) —
//!   only if the species' establishment gates and canopy gate pass on that face
//!   (`step::establishes`: `establish_light_min`, `establish_water_min`,
//!   `establish_saturated_max`, flooding, and the light through taller crowns). In
//!   expectation the flux out of a donor is `∝ vigour · clonal_share · mean free fraction`,
//!   the Fisher–KPP form; canopy-aware rooting falls out of the canopy gate. A runner with
//!   no taker stays in the parcel (`runner_kept`), as today's does, unless every package is
//!   a runner (`clonal_share` 1), which then leaves as a seed;
//! - otherwise **one seed**, landed by the species' own kernel (`seeds::landing`: Wald for
//!   springturf, wind for stonecushion, spores for velvetpad) into the target face's
//!   [`crate::groundcover::SeedDensity`], or as litter where a spore finds no ground.
//!
//! A package that roots builds what a germination would (`seeds::newborn_stocks`): base
//! `w_frac` of it — `alive_min` for a minimum package — foliage and reserve. The cover it
//! gains is the area that base holds alive, `W / (faces · alive_min)` (one face for a
//! minimum package: today's runner daughter holds one face), capped by the receiver's room,
//! so **spread never exceeds free space** plus what it displaces, and the donor pays it as a
//! plain transfer (no `runner_support_s`). A package whose cover would land under
//! [`FloraConfig::groundcover_cover_min`] on a face the species does not yet hold is not
//! sent (no immortal remnant is created). Room taken from another cover is **displacement**
//! (plan 3.3.7): that share of the displaced stock dies to the cell's dead wood and litter,
//! booked as cover lost [`DeathCause::Displaced`]; it happens only where the displacer's
//! gates pass and at the rate its runner flux sets, so turf takes pad where turf thrives
//! and damp ground still pushes turf out through turf's own stress.
//!
//! # Seed density (each face at its check)
//!
//! A face's seed density decays first-order at `k = a / (1 − e^{−aT})`, `a` the species'
//! `seed_attrition_per_s` and `T` its `seed_max_age_s`: the rate whose mean residence equals
//! a cohort's under attrition `a` and expiry at `T` (plan 3.2, "seed age turns into a
//! first-order attrition rate"). What decays goes to the face's litter; a density under half
//! a package (no whole seed by `seeds::seeds_in`'s rounding) goes whole (no immortal
//! remnant). Then **establishment** (plan 3.3.6) by today's germination: among the species
//! with a whole seed there, room on the face and every gate passing (`step::establishes`,
//! the dry season's `establish_water_min` included), a lottery weighted by
//! `seeds::lottery_weight` picks one; it comes up with probability `1/2` under
//! [`FloraConfig::sprout_after_arming`] (today's arm-then-sprout takes two checks per birth)
//! or 1 without, one seed's share of the density (`1/n`) building cover as a runner package
//! does. A seed may take a cover it may come up through ([`crate::seeds`]'s `may_overtop`)
//! only on its `overtop_per_check` draw, booked [`DeathCause::Overtopped`].

use rustc_hash::FxHashMap;

use cubarium_voxel::{DT, VoxelView, World};

use crate::groundcover::{
    CoverStock, FieldCell, GroundCover, SeedDensity, kill_share, pull, settle_viability,
};
use crate::seeds::{
    Landing, check_period, check_phase, landing, lottery, lottery_weight, may_overtop, newborn_stocks, overtops,
    package_of, runner_may_take, support_near,
};
use crate::spread::Active;
use crate::step::{
    DOMAIN_FIELD_CLONAL, DOMAIN_FIELD_ESTABLISH, DOMAIN_FIELD_RUNNER, Establish, Rng, add_litter_cap, establishes,
    provisioned_slot,
};
use crate::{DeathCause, Flora, FloraConfig, FloraLedger, Ground, Site, Species};

/// The most packages one stock dispatches at one check: a bound on a check's work, not an
/// ecological number (the rest wait in the parcel for the next check).
const MAX_PACKAGES_PER_CHECK: usize = 64;

/// **The field's slice-2 step**, after the stands' seed bank and propagation: fund every
/// stock of the step's cells (`act`) over `dt`, then dispatch the due cells' packages and
/// check the due faces' seed density among the step's seed entries. `span` is the plant
/// step's ticks, ending at `flora.tick`. A package lands where its kernel sends it, in this
/// slice or another: a cell of another slice takes it as its own last step left it, and the
/// write goes on the showing's change list (the stands' rule at a slice's edge).
pub(crate) fn step(flora: &mut Flora, world: &World, span: u64, dt: f64, act: &Active) {
    if !flora.config.groundcover_field || (flora.field.cells.is_empty() && flora.field.seeds.is_empty()) {
        return;
    }
    let Flora { config, tick, stands, ground, ledger, sky, field, .. } = flora;
    let tick = *tick;
    let view = world.view();
    let daylight = world.life_daylight();
    let period = check_period(config);
    let window = Window { last: tick, span: span.max(1), period };
    let mut ctx = Ctx { config, view: &view, stands, sky, daylight, tick, gates: FxHashMap::default() };
    cubarium_voxel::voxel_spot!("gcs.fund", { fund(config, field, ledger, dt, act) });
    let sends = cubarium_voxel::voxel_spot!("gcs.plan", { plan(&mut ctx, field, ground, ledger, window, act) });
    crate::groundcover::tally("n.gcs.sends", sends.len() as u64);
    cubarium_voxel::voxel_spot!("gcs.dispatch", { dispatch(config, field, ground, ledger, &sends) });
    cubarium_voxel::voxel_spot!("gcs.establish", { establish(&mut ctx, field, ground, ledger, window, act) });
    crate::groundcover::tally("n.gcs.gate_misses", ctx.gates.len() as u64);
}

/// The ticks a plant step covers and the check period: which faces are due.
#[derive(Clone, Copy)]
struct Window {
    last: u64,
    span: u64,
    period: u64,
}

impl Window {
    /// Whether `site`'s check phase falls inside `(last − span, last]`.
    fn due(&self, site: Site) -> bool {
        if self.span >= self.period {
            return true;
        }
        let ph = check_phase(site, self.period);
        let a = (self.last + 1).saturating_sub(self.span) % self.period;
        let b = self.last % self.period;
        if a <= b { a <= ph && ph <= b } else { ph >= a || ph <= b }
    }

    /// Seconds a due face's seed density has aged since its last check.
    fn elapsed_s(&self) -> f64 {
        self.period.max(self.span) as f64 * DT
    }

    /// The window less its first `ticks` (`Excused`): a column or stock that had them
    /// already, with its old slice or before it was born, is not checked in them again.
    fn less(self, ticks: u32) -> Window {
        Window { span: self.span.saturating_sub(u64::from(ticks)).max(1), ..self }
    }
}

/// What the gates read, and their answers memoised for this step.
struct Ctx<'a, 'v> {
    config: &'a FloraConfig,
    view: &'a VoxelView<'v>,
    stands: &'a crate::StandStore,
    sky: &'a mut Vec<(Site, f64)>,
    daylight: f64,
    tick: u64,
    gates: FxHashMap<(Site, Species), Establish>,
}

impl Ctx<'_, '_> {
    /// `step::establishes` for `species` on `site`, once per step.
    fn gate(&mut self, ground: &[Ground], site: Site, species: Species) -> Establish {
        if let Some(&e) = self.gates.get(&(site, species)) {
            return e;
        }
        let e = establishes(self.view, self.sky, ground, self.stands, self.config, site, species, self.daylight);
        self.gates.insert((site, species), e);
        e
    }

    fn site_index(&self, site: Site) -> u64 {
        self.view.config.index(i64::from(site.x), site.y, site.z) as u64
    }
}

// ------------------------------------------------------------------ funding

/// The stands' saving rule on every stock's totals (module docs).
fn fund(config: &FloraConfig, field: &mut GroundCover, ledger: &mut FloraLedger, dt: f64, act: &Active) {
    let mine = field.members(act);
    let GroundCover { cells, excused, .. } = field;
    for slot in mine {
        let cell = &mut cells[slot as usize];
        let faces = f64::from(cell.faces);
        for s in cell.stocks.iter_mut() {
            let sc = config.species(s.species);
            let a = s.cover * faces;
            if s.cured || !(a > 0.0) || !(sc.propagule_rate > 0.0) || s.wood / a < sc.donor_min {
                continue;
            }
            let k = s.species.index();
            let build = 1.0 + sc.build;
            let dt = excused.dt(cell.site, s.species, dt);
            let ask = (sc.propagule_rate * dt * a * fullness(config, s)).max(0.0);
            ledger.propagule_requested[k] += ask / build;
            let floor = sc.donor_reserve_floor * sc.reserve_cap * s.wood;
            let take = (s.reserve - floor).max(0.0).min(ask).min(s.reserve.max(0.0));
            if take > 0.0 {
                let net = take / build;
                s.reserve -= take;
                s.parcel += net;
                ledger.propagule_funded[k] += net;
                ledger.respired_out += take - net;
                ledger.heat_out += sc.energy_density * (take - net);
            }
        }
    }
}

/// `seeds::propagule_fullness_factor` on a stock: `1 − s + s · min(P / (alpha · W), 1)`.
fn fullness(config: &FloraConfig, s: &CoverStock) -> f64 {
    let sc = config.species(s.species);
    let share = sc.propagule_cap_share.clamp(0.0, 1.0);
    let full = sc.alpha * s.wood;
    if !(share > 0.0) || !(full > 0.0 && full.is_finite()) {
        return 1.0;
    }
    1.0 - share + share * (s.foliage / full).clamp(0.0, 1.0)
}

// ------------------------------------------------------------------ dispatch

/// Where one package goes.
#[derive(Clone, Copy, Debug)]
enum Move {
    Runner(Site),
    Seed(Site),
    Lost(Site),
}

/// One package a due cell sends, decided against the field as it stood at the check.
#[derive(Clone, Copy, Debug)]
struct Send {
    from: Site,
    species: Species,
    to: Move,
}

/// A face's room for `species`: `(free, takeable, holds)` — its free fraction, the cover
/// of stocks `takes(species, other)` allows it to displace, and whether it already holds
/// the species. A face with no cell is all free.
fn room(cell: Option<&FieldCell>, species: Species, takes: impl Fn(Species) -> bool) -> (f64, f64, bool) {
    let Some(cell) = cell else {
        return (1.0, 0.0, false);
    };
    let takeable = cell
        .stocks
        .iter()
        .filter(|s| s.species != species && takes(s.species))
        .map(|s| s.cover)
        .sum::<f64>();
    (cell.free(), takeable, cell.stock(species).is_some())
}

/// Decide every due cell's packages (module docs), reading the field as it stands.
fn plan(
    ctx: &mut Ctx<'_, '_>,
    field: &GroundCover,
    ground: &[Ground],
    ledger: &mut FloraLedger,
    window: Window,
    act: &Active,
) -> Vec<Send> {
    let config = ctx.config;
    let world_seed = ctx.view.config.seed;
    let mut sends = Vec::new();
    let mut faces: Vec<Site> = Vec::new();
    let (mut due_cells, mut packages) = (0u64, 0u64);
    for slot in field.members(act) {
        let cell = &field.cells[slot as usize];
        if !window.due(cell.site) {
            continue;
        }
        let home = cell.site;
        due_cells += 1;
        let home_index = ctx.site_index(home);
        for s in &cell.stocks {
            // A stock's check falls in its own time only (`Excused`).
            if !window.less(field.excused.of(home, s.species)).due(home) {
                continue;
            }
            let sc = config.species(s.species);
            let package = package_of(sc);
            if s.cured || !(package > 0.0) || s.parcel < package {
                continue;
            }
            let k = s.species.index();
            let n = ((s.parcel / package).floor() as usize).min(MAX_PACKAGES_PER_CHECK);
            packages += n as u64;
            let a = (s.cover * f64::from(cell.faces)).max(f64::MIN_POSITIVE);
            // The candidate faces of this stock's runners: its own and its reach's.
            faces.clear();
            if sc.clonal_share > 0.0 {
                faces.push(home);
                let reach = i64::from(sc.runner_reach);
                for z in ctx.view.config.wrap().z_span(home.z, reach as u32).iter() {
                    for dx in -reach..=reach {
                        if dx == 0 && z == home.z {
                            continue;
                        }
                        if let Some(site) = support_near(ctx.view, i64::from(home.x) + dx, z as u32, home.y)
                            && site != home
                            && !faces.contains(&site)
                        {
                            faces.push(site);
                        }
                    }
                }
            }
            for j in 0..n {
                let salt = ((k as u64) << 8 | j as u64) << 40;
                let key = home_index ^ salt;
                let mut rng = Rng::keyed(DOMAIN_FIELD_CLONAL, world_seed, key, ctx.tick);
                if sc.clonal_share > 0.0 && rng.unit() < sc.clonal_share {
                    let mut pick = Rng::keyed(DOMAIN_FIELD_RUNNER, world_seed, key, ctx.tick);
                    let to = faces[pick.below(faces.len())];
                    let (free, takeable, _) =
                        room(field.cell_at(to), s.species, |c| runner_may_take(config, s.species, c));
                    let rooted = pick.unit() < (free + takeable).min(1.0)
                        && match ctx.gate(ground, to, s.species) {
                            Establish::Yes => true,
                            Establish::Canopy => {
                                ledger.runner_canopy_refused[k] += 1;
                                false
                            }
                            Establish::Gates => false,
                        };
                    if rooted {
                        sends.push(Send { from: home, species: s.species, to: Move::Runner(to) });
                        continue;
                    }
                    if sc.clonal_share < 1.0 {
                        ledger.runner_kept[k] += 1;
                        continue;
                    }
                }
                // One seed, by the species' own kernel, keyed apart from the cell's other
                // packages this tick.
                let wood = s.wood / a;
                match landing(ctx.view, ground, config, sc, home, wood, world_seed, ctx.tick ^ salt) {
                    Landing::Bank(site) => sends.push(Send { from: home, species: s.species, to: Move::Seed(site) }),
                    Landing::Lost(site) => sends.push(Send { from: home, species: s.species, to: Move::Lost(site) }),
                    Landing::Retry => {}
                }
            }
        }
    }
    crate::groundcover::tally("n.gcs.plan_due_cells", due_cells);
    crate::groundcover::tally("n.gcs.plan_packages", packages);
    sends
}

/// Carry out the planned packages in order, each against the field as it now stands: a
/// runner that no longer fits stays in its donor's parcel.
fn dispatch(config: &FloraConfig, field: &mut GroundCover, ground: &mut Vec<Ground>, ledger: &mut FloraLedger, sends: &[Send]) {
    // Seeds landed this step, merged into the density in one pass at the end.
    let mut landed: Vec<SeedDensity> = Vec::new();
    for send in sends {
        let sc = config.species(send.species);
        let k = send.species.index();
        let package = package_of(sc);
        let Some(ci) = field.slot(send.from) else {
            continue;
        };
        let Some(si) = field.cells[ci].stocks.iter().position(|s| s.species == send.species) else {
            continue;
        };
        if field.cells[ci].stocks[si].parcel < package {
            continue;
        }
        if let Move::Runner(to) = send.to {
            let take = |c: Species| runner_may_take(config, send.species, c);
            if fits(config, field, to, send.species, package, &take).is_none() {
                ledger.runner_kept[k] += 1;
                continue;
            }
        }
        // Spend the package from the donor: its share of the stock's mineral with it.
        let mineral = {
            let s = &mut field.cells[ci].stocks[si];
            let before = s.organic();
            s.parcel = (s.parcel - package).max(0.0);
            pull(&mut s.mineral, before, package)
        };
        ledger.propagule_landed[k] += package;
        match send.to {
            Move::Runner(to) => {
                let take = |c: Species| runner_may_take(config, send.species, c);
                let gained =
                    place(config, field, ground, ledger, to, send.species, package, mineral, &take, DeathCause::Displaced);
                ledger.cover_runner[k] += gained;
                ledger.clonal_births[k] += 1;
            }
            Move::Seed(site) => {
                provisioned_slot(config, ground, site, ledger);
                landed.push(SeedDensity { site, species: send.species, organic: package, mineral });
                ledger.seeds_landed[k] += 1;
            }
            Move::Lost(site) => {
                let gi = provisioned_slot(config, ground, site, ledger);
                add_litter_cap(config.litter_energy_cap, &mut ground[gi], package, mineral, sc.energy_density * package, ledger);
                ledger.seeds_lost[k] += 1;
            }
        }
    }
    merge_seeds(field, landed);
}

/// Merge `new` seed into the field's density, summing equal keys: the new sorted by
/// `(site, species)` (stably, so equal keys keep their landing order) and each added to its
/// entry in that order, so every entry sums what landed on it in the order the sorted merge
/// always summed it.
fn merge_seeds(field: &mut GroundCover, mut new: Vec<SeedDensity>) {
    if new.is_empty() {
        return;
    }
    new.sort_by(|a, b| (a.site, a.species).cmp(&(b.site, b.species)));
    for d in new {
        match field.seed_slot(d.site, d.species) {
            Some(i) => {
                field.seeds[i].organic += d.organic;
                field.seeds[i].mineral += d.mineral;
            }
            None => field.push_seed(d),
        }
    }
}

/// The cover `organic` of `species` would gain on `site` now, or `None` when it would not
/// root: no room, or under `groundcover_cover_min` on a face the species does not hold.
fn fits(
    config: &FloraConfig,
    field: &GroundCover,
    site: Site,
    species: Species,
    organic: f64,
    takes: &impl Fn(Species) -> bool,
) -> Option<f64> {
    let sc = config.species(species);
    let cell = field.cell_at(site);
    let faces = f64::from(cell.map_or(1, |c| c.faces));
    let (free, takeable, holds) = room(cell, species, takes);
    let (w, _, _) = newborn_stocks(sc, organic);
    let want = w / (faces * sc.alive_min.max(f64::MIN_POSITIVE));
    let gain = want.min(free + takeable).min(1.0);
    let floor = if holds { 0.0 } else { config.groundcover_cover_min };
    (gain > 0.0 && gain >= floor).then_some(gain)
}

/// **One package roots** on `site` (checked by [`fits`] first): its stocks
/// (`newborn_stocks`), cover from the free room first and then pro rata from the covers
/// `takes` allows — those shares dying to the cell's ground under `cause` — merged into the
/// species' stock or a new one. Returns the cover gained, in faces.
#[allow(clippy::too_many_arguments)]
fn place(
    config: &FloraConfig,
    field: &mut GroundCover,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    site: Site,
    species: Species,
    organic: f64,
    mineral: f64,
    takes: &impl Fn(Species) -> bool,
    cause: DeathCause,
) -> f64 {
    let sc = config.species(species);
    let Some(gain) = fits(config, field, site, species, organic, takes) else {
        // Unreachable after `fits`; harmless if that changes: the package is seed here.
        add_seed(field, site, species, organic, mineral);
        return 0.0;
    };
    let gi = provisioned_slot(config, ground, site, ledger);
    let ci = field.entry(site);
    // The write may cross a slice's edge: the next sync reads the cell again.
    field.show_pending(site);
    let cell = &mut field.cells[ci];
    let faces = f64::from(cell.faces);
    // Displacement: the room beyond the free share, pro rata from the takeable covers.
    let need = (gain - cell.free()).max(0.0);
    let mut displaced = false;
    if need > 0.0 {
        let takeable: f64 =
            cell.stocks.iter().filter(|s| s.species != species && takes(s.species)).map(|s| s.cover).sum();
        if takeable > 0.0 {
            for s in cell.stocks.iter_mut().filter(|s| s.species != species && takes(s.species)) {
                let lost = (need * s.cover / takeable).min(s.cover);
                if !(lost > 0.0) {
                    continue;
                }
                let share = lost / s.cover;
                kill_share(config, s, &mut ground[gi], ledger, share);
                s.cover -= lost;
                ledger.cover_lost[cause.index()][s.species.index()] += lost * faces;
                displaced = true;
            }
        }
    }
    let (w, p, q) = newborn_stocks(sc, organic);
    let created = match cell.stocks.iter_mut().find(|s| s.species == species) {
        Some(s) => {
            s.cover = (s.cover + gain).min(1.0);
            s.wood += w;
            s.foliage += p;
            s.reserve += q;
            s.mineral += mineral;
            false
        }
        None => {
            let k = cell.stocks.partition_point(|s| s.species < species);
            cell.stocks.insert(
                k,
                CoverStock {
                    species,
                    cover: gain,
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
                },
            );
            true
        }
    };
    let mut dead = Vec::new();
    let died = displaced && settle_viability(config, cell, ground, ledger, &[cause; Species::COUNT], &mut dead);
    field.forget(&dead);
    if created {
        // Charged from now on only, whichever slice it falls in.
        field.born(site, species);
    }
    if created || died {
        field.bump();
    }
    gain * faces
}

/// Seed of a field species onto `site`'s density: organic and mineral added, a new entry
/// inserted in `(site, species)` order. Booking is the caller's.
pub(crate) fn add_seed(field: &mut GroundCover, site: Site, species: Species, organic: f64, mineral: f64) {
    if !(organic > 0.0) && !(mineral > 0.0) {
        return;
    }
    match field.seed_slot(site, species) {
        Some(i) => {
            field.seeds[i].organic += organic;
            field.seeds[i].mineral += mineral;
        }
        None => field.push_seed(SeedDensity { site, species, organic, mineral }),
    }
}

// ------------------------------------------------------------------ seed density

/// The first-order rate a field species' seed density decays at (module docs), per second:
/// `a / (1 − e^{−aT})`, or `1 / T` with no attrition, or `a` with no expiry.
pub fn seed_decay_per_s(sc: &crate::SpeciesConfig) -> f64 {
    let a = sc.seed_attrition_per_s.max(0.0);
    let t = sc.seed_max_age_s;
    match (a > 0.0, t > 0.0 && t.is_finite()) {
        (true, true) => a / (1.0 - (-a * t).exp()),
        (false, true) => 1.0 / t,
        (true, false) => a,
        (false, false) => 0.0,
    }
}

/// The due faces' seed density among the step's seed entries (`act`): decay, dust, then one
/// establishment per face at most (module docs).
fn establish(
    ctx: &mut Ctx<'_, '_>,
    field: &mut GroundCover,
    ground: &mut Vec<Ground>,
    ledger: &mut FloraLedger,
    window: Window,
    act: &Active,
) {
    if field.seeds.is_empty() {
        return;
    }
    let config = ctx.config;
    let world_seed = ctx.view.config.seed;
    // The step's entries by key, in `(site, species)` order; a site's are consecutive, each
    // with its slot. No write below moves an entry (an establishment's refused package, the
    // one write that adds an entry, pushes it into a slot of its own), so each slot holds its
    // key until the emptied go at the end (GC-PERF: no search per entry).
    let mine = field.seed_members(act);
    let keys: Vec<(Site, Species)> = mine.iter().map(|&i| &field.seeds[i as usize]).map(|d| (d.site, d.species)).collect();
    let slot = |field: &GroundCover, at: usize| {
        let j = mine[at] as usize;
        debug_assert_eq!(field.seed_slot(keys[at].0, keys[at].1), Some(j), "a member seed entry keeps its slot");
        j
    };
    let mut i = 0;
    let (mut due_sites, mut due_entries) = (0u64, 0u64);
    while i < keys.len() {
        let site = keys[i].0;
        let mut end = i + 1;
        while end < keys.len() && keys[end].0 == site {
            end += 1;
        }
        // The face's own time only: a column that stepped with another slice since was
        // checked there (`Excused`).
        let window = window.less(field.excused.col(site.x, site.z));
        if !window.due(site) || !ctx.view.is_support(i64::from(site.x), site.y, site.z) {
            i = end;
            continue;
        }
        // Decay, and dust under half a seed, to the face's litter.
        due_sites += 1;
        due_entries += (end - i) as u64;
        let gi = provisioned_slot(config, ground, site, ledger);
        for at in i..end {
            let j = slot(field, at);
            let d = &mut field.seeds[j];
            let sc = config.species(d.species);
            let package = package_of(sc);
            let f = (1.0 - (-seed_decay_per_s(sc) * window.elapsed_s()).exp()).clamp(0.0, 1.0);
            let (mut o, mut m) = (d.organic * f, d.mineral * f);
            if !(package > 0.0) || (d.organic - o) / package < 0.5 {
                (o, m) = (d.organic, d.mineral);
            }
            if o > 0.0 || m > 0.0 {
                add_litter_cap(config.litter_energy_cap, &mut ground[gi], o, m, sc.energy_density * o, ledger);
                ledger.field_seed_decayed[d.species.index()] += o;
                d.organic -= o;
                d.mineral -= m;
            }
        }
        // The lottery among the species with a whole seed, room and every gate passing.
        let mut candidates: Vec<(Species, u64)> = Vec::new();
        for at in i..end {
            let d = field.seeds[slot(field, at)];
            let sc = config.species(d.species);
            let package = package_of(sc);
            if !(package > 0.0) || !(d.organic > 0.0) {
                continue;
            }
            let n = (d.organic / package).round() as u64;
            if n == 0 {
                continue;
            }
            let (free, takeable, holds) =
                room(field.cell_at(site), d.species, |c| may_overtop(config, d.species, c));
            let floor = if holds { f64::MIN_POSITIVE } else { config.groundcover_cover_min };
            if free < floor && !(takeable > 0.0) {
                continue;
            }
            match ctx.gate(ground, site, d.species) {
                Establish::Yes => candidates.push((d.species, lottery_weight(n, sc))),
                Establish::Canopy => ledger.canopy_refused[d.species.index()] += 1,
                Establish::Gates => {}
            }
        }
        let site_index = ctx.site_index(site) ^ (0xF1E1D << 40);
        let mut rng = Rng::keyed(DOMAIN_FIELD_ESTABLISH, world_seed, site_index, ctx.tick);
        let sprout = if config.sprout_after_arming { rng.unit() < 0.5 } else { true };
        if sprout && let Some(species) = lottery(world_seed, site_index, ctx.tick, &candidates) {
            let sc = config.species(species);
            let at = (i..end).find(|&at| keys[at].1 == species).unwrap_or(i);
            let j = slot(field, at);
            let n = (field.seeds[j].organic / package_of(sc)).round().max(1.0);
            let (o, m) = (field.seeds[j].organic / n, field.seeds[j].mineral / n);
            // Through a cover it may come up through, only on its per-check draw.
            let through = overtops(world_seed, site_index, ctx.tick, sc.overtop_per_check);
            let takes = |c: Species| through && may_overtop(config, species, c);
            if fits(config, field, site, species, o, &takes).is_some() {
                field.seeds[j].organic -= o;
                field.seeds[j].mineral -= m;
                let gained = place(config, field, ground, ledger, site, species, o, m, &takes, DeathCause::Overtopped);
                ledger.cover_seeded[species.index()] += gained;
                ledger.seeds_germinated[species.index()] += 1;
            }
        }
        i = end;
    }
    crate::groundcover::tally("n.gcs.est_due_sites", due_sites);
    crate::groundcover::tally("n.gcs.est_due_entries", due_entries);
    // The emptied, found by their slots (still each key's: nothing has moved), then taken out
    // in key order. Taking one out moves another entry but never empties it.
    let emptied: Vec<(Site, Species)> = (0..keys.len())
        .filter(|&at| {
            let d = &field.seeds[slot(field, at)];
            !(d.organic > 0.0 || d.mineral > 0.0)
        })
        .map(|at| keys[at])
        .collect();
    for k in emptied {
        field.take_seed(k.0, k.1);
    }
}

/// The field's burr donor on `site` (plan 3.3.6): the stock of a species with a positive
/// `burr_pickup` that is green and whose per-face base is at least `donor_min`, with its
/// cover — the pickup draw's `c_turf`. Index into the cell's stocks.
pub(crate) fn burr_donor(config: &FloraConfig, field: &GroundCover, site: Site) -> Option<(usize, f64)> {
    let cell = field.cell_at(site)?;
    let faces = f64::from(cell.faces);
    cell.stocks.iter().enumerate().find_map(|(j, s)| {
        let sc = config.species(s.species);
        let a = s.cover * faces;
        (sc.burr_pickup > 0.0 && !s.cured && a > 0.0 && s.wood / a >= sc.donor_min).then_some((j, s.cover))
    })
}

/// A burr from the field's donor on `site`: one whole package funded as a stand's is (what
/// the parcel lacks, gross of construction, from the reserve above the donor floor) and paid
/// out with its mineral. `None`, changing nothing, when the reserve cannot fund it.
pub(crate) fn burr_package(
    config: &FloraConfig,
    field: &mut GroundCover,
    ledger: &mut FloraLedger,
    site: Site,
    stock: usize,
) -> Option<(Species, f64, f64)> {
    let ci = field.slot(site)?;
    let s = field.cells[ci].stocks.get_mut(stock)?;
    let sc = config.species(s.species);
    let package = package_of(sc);
    if !(package > 0.0) {
        return None;
    }
    let build = 1.0 + sc.build;
    let lack = (package - s.parcel).max(0.0);
    let gross = lack * build;
    let floor = sc.donor_reserve_floor * sc.reserve_cap * s.wood;
    if s.reserve - floor < gross {
        return None;
    }
    let k = s.species.index();
    if gross > 0.0 {
        s.reserve -= gross;
        s.parcel += lack;
        ledger.propagule_funded[k] += lack;
        ledger.respired_out += gross - lack;
        ledger.heat_out += sc.energy_density * (gross - lack);
    }
    let before = s.organic();
    s.parcel = (s.parcel - package).max(0.0);
    let mineral = pull(&mut s.mineral, before, package);
    ledger.propagule_landed[k] += package;
    Some((s.species, package, mineral))
}

/// Each stock's cover of the cells `mine`, in order: the weights of the field's shade on the
/// stands of its faces (`step::light_per_stand`), parallel to `groundcover::receivers`.
pub(crate) fn receiver_covers(field: &GroundCover, mine: &[u32]) -> Vec<f64> {
    mine.iter().flat_map(|&i| field.cells[i as usize].stocks.iter().map(|s| s.cover)).collect()
}

#[cfg(test)]
#[path = "groundcover_spread_tests.rs"]
mod tests;
