//! **Glassfilm** (`design/handoffs/voxel-roster-2026-10-01.md`, brief R2a): a thin living
//! film on shallow submerged ground, the fourth pool on [`Ground`] (`film`,
//! `film_mineral`, `film_energy`).
//!
//! It updates after each plant step that crosses a simulated second ([`FILM_EVERY`]
//! flora ticks), with `dt` covering all crossed seconds, after
//! decomposition, so what dies to litter this tick decomposes from the next. Per site
//! holding film, from the film it held when the step began:
//!
//! - **Eligible** while the standing water over its support face is at least
//!   `film_wet_min_depth_m` (and above 0) and at most `film_max_depth_m`. Shallower water
//!   is a **residue** and the site is dry unless land-wet: what a drained shower or a stopped film leaves
//!   on a ledge, below the depth the water solver still spreads, often under an overhang
//!   where evaporation never reaches it, so without the threshold such a ledge would read
//!   wet forever.
//! - **Growth** (eligible sites only): `film_growth_per_s · s(light) · film · (1 − film / K)`,
//!   `K = film_capacity_per_m2 · cell area`, `light` = the plants' sky × canopy
//!   transmission × the day's daylight × `exp(−film_extinction_per_m · depth)`, and `s`
//!   the saturating response [`film_light_response`] (`film_light_half`). No
//!   construction cost. New tissue draws `film_n_tissue` mineral per unit from the site's
//!   `mineral` and is capped by what the pool can pay for. Booked as plant production is:
//!   `fixed_in`, and `film_energy_density` per unit as `light_in`.
//! - **Upkeep** on every site holding film, wet or dry: `film_maintenance_per_s · film`,
//!   respired (`respired_out`, its energy at the stock's density as heat), its mineral
//!   back to the site's pool.
//! - **Death** on a dry or too-deep site: `film_dry_death_per_s · film` into the site's
//!   own litter, under litter's energy cap. In the step a dry film would fall below
//!   `film_gone_fraction` of the site's capacity, all of it dies (what upkeep does not
//!   respire goes to litter), so a dried site ends at exactly no film and leaves the film
//!   sites rather than keeping an exponential sliver.
//! - **Land-wet ground** (SNAIL-FIX, [`FilmWet::Land`]): a face with no more than a residue
//!   over it whose pore fill is at least `film_land_moisture_min` grows film at
//!   `film_land_growth_per_s · s(sky light × daylight) · film · (1 − film / K_land)`,
//!   `K_land = film_land_capacity_per_m2 · cell area`; film above `K_land` there dies back
//!   at `film_dry_death_per_s` to litter; it gives and receives spread (receiving up to
//!   `K_land`). Drier than that it is a dry site. Film is a pool, not a cover slot.
//! - **Wetter ground and the shore** (SNAIL-LAND): a face within `film_shore_band_m` of
//!   standing water at or below it is land-wet from `film_shore_moisture_min`; and a
//!   land-wet face's capacity runs linearly with pore fill from `film_land_capacity_per_m2`
//!   at its floor to `film_land_capacity_wet_per_m2` at saturation ([`land_capacity_per_m2`]).
//! - **Spread** (between eligible and land-wet sites only, so a dry residue neither gives nor receives): an
//!   eligible site with less film gains from each eligible 4-neighbour
//!   `film_spread_per_s · neighbour film` (never more than half the difference, so a pair
//!   does not overshoot and swap), paid by the neighbour at its own densities. A target
//!   with no [`Ground`] is provisioned as a deposit's is.

use cubarium_voxel::{DT, TICK_HZ, VoxelView, World};

use crate::step::add_litter_cap;
use crate::{Flora, FloraConfig, Ground, Site, take_pool};

/// Flora ticks per film step: one simulated second. A scheduling numeric, not ecology.
pub(crate) const FILM_EVERY: u64 = TICK_HZ as u64;

/// How many film steps fall in the plant step ending on `tick` and covering `span`
/// ticks: the whole seconds crossed, one per tick that is a multiple of [`FILM_EVERY`].
pub(crate) fn film_steps(tick: u64, span: u64) -> u64 {
    tick / FILM_EVERY - tick.saturating_sub(span) / FILM_EVERY
}

/// The standing water over support face `(x, y, z)`, if the face is wet-eligible: above 0,
/// at least `film_wet_min_depth_m` (shallower is a residue, dry) and at most
/// `film_max_depth_m`.
pub(crate) fn eligible_depth(
    view: &VoxelView<'_>,
    c: &FloraConfig,
    x: i64,
    y: u32,
    z: u32,
) -> Option<f64> {
    let d = view.standing_depth_m(x, y, z);
    (d > 0.0 && d >= c.film_wet_min_depth_m && d <= c.film_max_depth_m).then_some(d)
}

/// [`eligible_depth`] as a yes or no.
pub(crate) fn eligible(view: &VoxelView<'_>, c: &FloraConfig, x: i64, y: u32, z: u32) -> bool {
    eligible_depth(view, c, x, y, z).is_some()
}

/// **Where a site's film stands** (SNAIL-FIX): under water it is wet-eligible under
/// ([`eligible_depth`]), on **land-wet** ground (no deeper water than a residue, and the
/// face voxel's pore fill at least [`FloraConfig::film_land_moisture_min`]), or dry
/// (including too deep).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilmWet {
    /// Wet-eligible under this much standing water, metres.
    Under(f64),
    /// Land-wet ground.
    Land,
    /// Dry or too deep: the film dies.
    Dry,
}

/// The [`FilmWet`] class of support face `(x, y, z)`.
/// The share of its full-light growth rate a film reaches in light `light` (a share of
/// full sky): `L / (κ + (1 − κ) · L)`, `κ = h / (1 − h)` for `h` = `film_light_half`.
/// 0 in the dark, 1 in full light, ½ at `h`; a straight line at `h` = 0.5, flat full speed
/// in any light at 0. Light above full counts as full.
pub fn film_light_response(c: &FloraConfig, light: f64) -> f64 {
    let l = light.clamp(0.0, 1.0);
    let h = c.film_light_half.clamp(0.0, 0.5);
    let kappa = h / (1.0 - h);
    let d = kappa + (1.0 - kappa) * l;
    if d > 0.0 { l / d } else { 0.0 }
}

pub fn film_wet(view: &VoxelView<'_>, c: &FloraConfig, x: i64, y: u32, z: u32) -> FilmWet {
    classify(view, c, x, y, z).0
}

/// [`film_wet`] with, for a land-wet face, its capacity per square metre
/// ([`land_capacity_per_m2`]); 0 otherwise.
pub(crate) fn classify(view: &VoxelView<'_>, c: &FloraConfig, x: i64, y: u32, z: u32) -> (FilmWet, f64) {
    let d = view.standing_depth_m(x, y, z);
    if d > 0.0 && d >= c.film_wet_min_depth_m && d <= c.film_max_depth_m {
        return (FilmWet::Under(d), 0.0);
    }
    let cfg = view.config;
    if d > c.film_max_depth_m || z >= cfg.depth || y >= cfg.height || !view.has_pore() {
        return (FilmWet::Dry, 0.0);
    }
    let m = view.pore_at(x, y, z);
    if !m.is_finite() {
        return (FilmWet::Dry, 0.0);
    }
    // SNAIL-LAND: in the shore band the floor is the shore's; the band is only searched
    // for a face that is under the land floor and could clear the shore's.
    let floor = if m >= c.film_land_moisture_min {
        c.film_land_moisture_min
    } else if m >= c.film_shore_moisture_min && shore_band(view, c.film_shore_band_m, x, y, z) {
        c.film_shore_moisture_min
    } else {
        return (FilmWet::Dry, 0.0);
    };
    (FilmWet::Land, land_capacity_per_m2(c, m, floor))
}

/// **Land film capacity** (SNAIL-LAND), organic matter per square metre, on a face of
/// pore fill `m` whose moisture floor is `floor`: `film_land_capacity_per_m2` at the floor,
/// rising linearly to `film_land_capacity_wet_per_m2` at saturation (pore fill 1).
pub fn land_capacity_per_m2(c: &FloraConfig, m: f64, floor: f64) -> f64 {
    let span = 1.0 - floor;
    let t = if span > 0.0 { ((m - floor) / span).clamp(0.0, 1.0) } else { 1.0 };
    let (lo, hi) = (c.film_land_capacity_per_m2, c.film_land_capacity_wet_per_m2);
    (lo + (hi - lo) * t).max(0.0)
}

/// **The shore band** (SNAIL-LAND, [`FloraConfig::film_shore_band_m`]): whether a column
/// within `band_m` (horizontal, centre to centre; `x` wraps) of face `(x, y, z)` has its
/// highest support face at or below row `y` under standing water. The face's own column
/// counts. `false` for a band of 0.
pub fn shore_band(view: &VoxelView<'_>, band_m: f64, x: i64, y: u32, z: u32) -> bool {
    let cfg = view.config;
    let v = cfg.voxel_m;
    if !(band_m > 0.0) || !(v > 0.0) {
        return false;
    }
    let r = band_m / v;
    let k = (r + 1e-9).floor() as i64;
    for dz in -k..=k {
        let zz = i64::from(z) + dz;
        let Some(zz) = cfg.wrap().z(zz) else { continue };
        for dx in -k..=k {
            if ((dx * dx + dz * dz) as f64) > r * r + 1e-9 {
                continue;
            }
            let xx = (x + dx).rem_euclid(i64::from(cfg.width));
            if let Some(yy) = view.highest_support_in(xx, zz as u32, 0, y)
                && view.standing_depth_m(xx, yy, zz as u32) > 0.0
            {
                return true;
            }
        }
    }
    false
}

/// **Land film census** (SNAIL-FIX readout): over every column's top support face, the
/// number of land-wet faces ([`FilmWet::Land`]); and over every site holding film, the
/// film on land-wet faces and the number of them holding any.
pub fn land_census(flora: &Flora, world: &World) -> (f64, usize, usize) {
    let view = world.view();
    let c = &flora.config;
    let cfg = view.config;
    let mut wet_faces = 0usize;
    for z in 0..cfg.depth {
        for x in 0..i64::from(cfg.width) {
            if let Some(y) = view.highest_support_in(x, z, 0, cfg.height.saturating_sub(1))
                && film_wet(&view, c, x, y, z) == FilmWet::Land
            {
                wet_faces += 1;
            }
        }
    }
    let (mut film, mut filmed) = (0.0, 0usize);
    for g in flora.ground.iter().filter(|g| g.film > 0.0) {
        let s = g.site;
        if film_wet(&view, c, i64::from(s.x), s.y, s.z) == FilmWet::Land {
            film += g.film;
            filmed += 1;
        }
    }
    (film, filmed, wet_faces)
}

/// Every site holding film, in site order: the receivers the light phase computes sky and
/// canopy transmission for on a film tick.
pub(crate) fn receivers(flora: &Flora, act: &crate::spread::Active) -> Vec<Site> {
    flora
        .ground
        .iter()
        .filter(|g| g.film > 0.0 && act.has(g.site))
        .map(|g| g.site)
        .collect()
}

/// [`receivers`] of a spread step (PLANT-SPREAD D) from `maybe`, the slice's sites that held
/// film when its ground was found (ascending): those still holding some, found by a galloping
/// search instead of a pass over the ground.
pub(crate) fn receivers_among(flora: &Flora, maybe: &[Site]) -> Vec<Site> {
    let ground = &flora.ground;
    let mut at = 0usize;
    let mut out = Vec::with_capacity(maybe.len());
    for &site in maybe {
        at = crate::step::gallop(ground, at, site);
        if at < ground.len() && ground[at].site == site && ground[at].film > 0.0 {
            out.push(site);
        }
    }
    out
}

/// One film step. `open` is each [`receivers`] site's sky × canopy transmission, in the
/// same (site) order; `daylight` the day's share of light the plants use.
/// **PLANT-FINISH: the film step's reads of the world, ahead of it.** Per receiver site
/// (`sites`, ascending, the step's `open` in its order): how wet its face is
/// ([`classify`]), and its four neighbours' spread targets, each the support face the
/// spread would reach ([`crate::seeds::support_near`]) and how wet that is. Reads only the
/// world and the config, which nothing in a tick's plant step writes, so the overlapped
/// tick computes them beside the animals' reads and [`step`] reads them back for the sites
/// it steps; a site missing here (none, by the step's own lists) is read where it stands.
#[derive(Debug, Default)]
pub(crate) struct FilmReads {
    sites: Vec<Site>,
    /// `(wet, land capacity per m²)` per site.
    wet: Vec<(FilmWet, f64)>,
    /// Per site, per neighbour in [`cubarium_voxel::WrapM::neighbours4`]'s order: `None` for
    /// no column or no support face, else the face and its `classify`.
    targets: Vec<[Option<(Site, FilmWet, f64)>; 4]>,
}

impl FilmReads {
    pub(crate) fn of(c: &FloraConfig, world: &World, sites: &[Site], threads: usize) -> FilmReads {
        let view = world.view();
        let wrap = view.config.wrap();
        let read = |s: Site| -> ((FilmWet, f64), [Option<(Site, FilmWet, f64)>; 4]) {
            let wet = classify(&view, c, i64::from(s.x), s.y, s.z);
            let mut targets = [None; 4];
            // A dry face is never a source: its neighbours are never read.
            if wet.0 != FilmWet::Dry {
                let cols = wrap.neighbours4(s.z as usize * wrap.width as usize + s.x as usize);
                for (t, col) in targets.iter_mut().zip(cols) {
                    if col == usize::MAX {
                        continue;
                    }
                    let (x, z) = (col % wrap.width as usize, col / wrap.width as usize);
                    *t = crate::seeds::support_near(&view, x as i64, z as u32, s.y).map(|to| {
                        let (w, k) = classify(&view, c, i64::from(to.x), to.y, to.z);
                        (to, w, k)
                    });
                }
            }
            (wet, targets)
        };
        // Chunks of sites over the pool: the step's receivers are a few hundred to thousands.
        const PER: usize = 256;
        let parts = crate::step::par_map(sites.len().div_ceil(PER), threads, |k| {
            sites[k * PER..((k + 1) * PER).min(sites.len())].iter().map(|&s| read(s)).collect::<Vec<_>>()
        });
        let (wet, targets) = parts.into_iter().flatten().unzip();
        FilmReads { sites: sites.to_vec(), wet, targets }
    }

    fn at(&self, k: usize, site: Site) -> Option<usize> {
        (k < self.sites.len() && self.sites[k] == site).then_some(k)
    }
}

pub(crate) fn step(
    flora: &mut Flora,
    world: &World,
    open: &[(Site, f64)],
    reads: Option<&FilmReads>,
    daylight: f64,
    steps: u64,
    act: &crate::spread::Active,
    threads: usize,
) {
    cubarium_voxel::voxel_seq!(flsp, "film.sites");
    let view = world.view();
    let dt = (steps * FILM_EVERY) as f64 * DT;
    let Flora {
        config: c,
        ground,
        ledger,
        ..
    } = flora;
    let voxel_m = view.config.voxel_m;
    let cap = c.film_capacity_per_m2 * voxel_m * voxel_m;
    let area = voxel_m * voxel_m;
    let (n_t, e_t) = (c.film_n_tissue, c.film_energy_density);

    // The step-start film of every site holding any, and the eligible ones' sites: what
    // spread reads, so its order of application changes no amount.
    let mut before: Vec<(Site, f64)> = Vec::new();
    let mut sources: Vec<(Site, f64)> = Vec::new();
    // PLANT-FINISH: each source's place in `reads`, when it has one.
    let mut source_reads: Vec<Option<usize>> = Vec::new();
    // `reads` is `open`'s sites in `open`'s order, or not used.
    let reads = reads.filter(|r| r.sites.len() == open.len() && r.sites.iter().zip(open).all(|(a, b)| *a == b.0));

    let mut k = 0;
    // A spread step (PLANT-SPREAD) steps its own slice's film: the receivers `open` its prep
    // found (PLANT-SPREAD D: found again by a galloping search, not a pass over the ground;
    // nothing between the prep and here gives a site film or takes it).
    let entries: Vec<usize> = if act.is_all() {
        (0..ground.len()).collect()
    } else {
        let mut at = 0usize;
        let mut out = Vec::with_capacity(open.len());
        for &(site, _) in open {
            at = crate::step::gallop(ground, at, site);
            if at < ground.len() && ground[at].site == site {
                out.push(at);
            }
        }
        out
    };
    for gi in entries {
        let g = &mut ground[gi];
        let f = g.film;
        if !(f > 0.0) || !act.has(g.site) {
            continue;
        }
        let s = g.site;
        before.push((s, f));
        let pre = reads.and_then(|r| {
            let at = r.sites.partition_point(|&x| x < s);
            r.at(at, s)
        });
        let (wet, land_k) = match (reads, pre) {
            (Some(r), Some(at)) => r.wet[at],
            _ => classify(&view, c, i64::from(s.x), s.y, s.z),
        };
        let land_cap = land_k * area;
        let depth = match wet {
            FilmWet::Under(d) => Some(d),
            _ => None,
        };
        let land = wet == FilmWet::Land;
        while k < open.len() && open[k].0 < s {
            k += 1;
        }
        let sky = if k < open.len() && open[k].0 == s {
            open[k].1
        } else {
            0.0
        };

        // ---- growth, from the step-start film and the step-start pool
        let prod = c.productivity_scale.max(0.0);
        let grown = match depth {
            Some(d) if cap > 0.0 => {
                let light = film_light_response(c, sky * daylight * (-c.film_extinction_per_m * d).exp());
                (c.film_growth_per_s * prod * light * f * (1.0 - f / cap) * dt)
                    .max(0.0)
                    .min(cubarium_voxel::organism::tissue_funded(g.mineral, n_t))
            }
            // Land-wet ground (SNAIL-FIX): full sky light, its own rate and capacity.
            None if land && land_cap > 0.0 => {
                let light = film_light_response(c, sky * daylight);
                (c.film_land_growth_per_s * prod * light * f * (1.0 - f / land_cap) * dt)
                    .max(0.0)
                    .min(cubarium_voxel::organism::tissue_funded(g.mineral, n_t))
            }
            _ => 0.0,
        };
        let dry = wet == FilmWet::Dry;
        if !dry {
            sources.push((s, f));
            source_reads.push(pre);
        }

        // ---- upkeep everywhere, death where dry or too deep, and on land-wet ground
        // what stands above the land capacity
        let mut respired = c.film_maintenance_per_s * dt * f;
        let mut died = if dry {
            c.film_dry_death_per_s * dt * f
        } else if land && f > land_cap {
            (c.film_dry_death_per_s * dt * (f - land_cap)).min(f - land_cap)
        } else {
            0.0
        };
        if respired + died > f {
            respired *= f / (respired + died);
            died = f - respired;
        }
        // A dry film that would fall under the floor dies whole this step: a dried site
        // ends at exactly nothing, not an exponential sliver.
        let gone = dry && f - respired - died < c.film_gone_fraction * cap;
        if gone {
            died = f - respired;
        }
        let lost = respired + died;
        if lost > 0.0 {
            // Pro rata out of the stock, then split between the two sinks.
            let all = gone || lost >= f;
            let lost_m = if all {
                g.film_mineral
            } else {
                g.film_mineral * (lost / f)
            };
            let lost_e = if all {
                g.film_energy
            } else {
                g.film_energy * (lost / f)
            };
            let (resp_m, resp_e) = (lost_m * respired / lost, lost_e * respired / lost);
            let (died_m, died_e) = (lost_m - resp_m, lost_e - resp_e);
            if all {
                g.film = 0.0;
                g.film_mineral = 0.0;
                g.film_energy = 0.0;
            } else {
                g.film -= lost;
                g.film_mineral -= lost_m;
                g.film_energy -= lost_e;
            }
            g.mineral += resp_m;
            ledger.respired_out += respired;
            ledger.heat_out += resp_e;
            ledger.film_respired += respired;
            if died > 0.0 {
                add_litter_cap(c.litter_energy_cap, g, died, died_m, died_e, ledger);
                ledger.film_to_litter += died;
            }
        }

        // ---- the new tissue, paid from the site's pool
        if grown > 0.0 {
            let drawn = (n_t * grown).min(g.mineral).max(0.0);
            g.mineral -= drawn;
            g.film += grown;
            g.film_mineral += drawn;
            g.film_energy += e_t * grown;
            ledger.fixed_in += grown;
            ledger.light_in += e_t * grown;
            ledger.film_produced += grown;
        }
    }

    // ---- spread, from the step-start film
    cubarium_voxel::voxel_seq_next!(flsp, "film.spread");
    if !(c.film_spread_per_s > 0.0) || sources.is_empty() {
        return;
    }
    let rate = c.film_spread_per_s * dt;
    let wrap = view.config.wrap();
    // PAR-FINISH: the moves are planned on the workers, a piece of the sources each: a
    // source's moves read only the step-start film (`before`), the reads and, outside a
    // spread step's slice, the ground, none of which the planning writes. Each move carries
    // where its two sites stood in the ground then; the moves are applied below on this
    // thread in the sources' order, as one pass made them.
    let ground_ro: &[Ground] = ground;
    let (sources, source_reads, before) = (&sources[..], &source_reads[..], &before[..]);
    let plan = |range: std::ops::Range<usize>| -> Vec<Move> {
        let mut moves: Vec<Move> = Vec::new();
        for (&(from, f), &pre) in sources[range.clone()].iter().zip(&source_reads[range]) {
            let cols = wrap.neighbours4(from.z as usize * wrap.width as usize + from.x as usize);
            for (j, col) in cols.into_iter().enumerate() {
                // The target and its wetness: read ahead (PLANT-FINISH), or here.
                let target = match (reads, pre) {
                    (Some(r), Some(at)) => r.targets[at][j],
                    _ => {
                        if col == usize::MAX { continue; }
                        let (x, z) = (col % wrap.width as usize, col / wrap.width as usize);
                        crate::seeds::support_near(&view, x as i64, z as u32, from.y).map(|to| {
                            let (w, k) = classify(&view, c, i64::from(to.x), to.y, to.z);
                            (to, w, k)
                        })
                    }
                };
                let Some((to, to_wet, to_k)) = target else {
                    continue;
                };
                if to == from {
                    continue;
                }
                // Onto wet-eligible ground, or land-wet ground up to its own capacity.
                let room = match (to_wet, to_k) {
                    (FilmWet::Under(_), _) => f64::INFINITY,
                    (FilmWet::Land, k) => k * area,
                    (FilmWet::Dry, _) => continue,
                };
                // Outside a spread step's slice, nothing has moved the film yet this step.
                let there = match before.binary_search_by_key(&to, |e| e.0) {
                    Ok(i) => before[i].1,
                    Err(_) if !act.is_all() => {
                        ground_ro.binary_search_by_key(&to, |g| g.site).map_or(0.0, |i| ground_ro[i].film)
                    }
                    Err(_) => 0.0,
                };
                if there < f && there < room {
                    let amount = (rate * f).min(0.5 * (f - there)).min(room - there);
                    if amount > 0.0 {
                        let to_at = ground_ro.binary_search_by_key(&to, |g| g.site);
                        let from_at = ground_ro.binary_search_by_key(&from, |g| g.site);
                        moves.push(Move { from, to, amount, to_at, from_at });
                    }
                }
            }
        }
        moves
    };
    let moves: Vec<Move> = if crate::step::serial_reference() {
        plan(0..sources.len())
    } else {
        crate::step::for_pieces(sources.len(), threads, SPREAD_PIECE, 1, plan).concat()
    };
    #[cfg(test)]
    if !crate::step::serial_reference() {
        crate::step::finish_count(crate::step::FinishCount::FilmMoves, moves.len() as u64);
    }
    // The sites the moves below gave a ground entry, ascending: an index found before them
    // moves up by those below its site.
    let mut added: Vec<Site> = Vec::new();
    for &Move { from, to, amount, to_at, from_at } in &moves {
        let to_at = crate::step::searched_since(to_at, to, &added);
        let t = crate::step::provisioned_slot_at(c, ground, to, to_at, ledger);
        crate::step::note_added(&mut added, to_at, to);
        let Ok(s) = crate::step::searched_since(from_at, from, &added) else {
            continue;
        };
        let src = &mut ground[s];
        let Some(moved) = take_pool(
            &mut src.film,
            &mut src.film_mineral,
            &mut src.film_energy,
            amount,
        ) else {
            continue;
        };
        let dst = &mut ground[t];
        dst.film += moved.organic;
        dst.film_mineral += moved.mineral;
        dst.film_energy += moved.energy;
    }
}

/// PAR-FINISH: the fewest film sources a worker plans the spread of (a source's four
/// targets are four searches of the step-start film).
const SPREAD_PIECE: usize = 256;

/// One planned film move: `amount` from `from` to `to`, and where each site stood in the
/// ground when the moves were planned (a [`slice::binary_search`]'s answer).
#[derive(Clone, Copy)]
struct Move {
    from: Site,
    to: Site,
    amount: f64,
    to_at: Result<usize, usize>,
    from_at: Result<usize, usize>,
}
