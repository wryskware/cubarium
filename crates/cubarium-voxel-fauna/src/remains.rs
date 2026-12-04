//! **REMAINS: a dead body stays a body** (`design/direction.md`, "One path for every dead body"
//! and "A dead body stays a body", 2026-12-02/03). Every death that leaves a corpse leaves a
//! [`Remains`] record on this layer, whatever the cause: it holds the body's organic matter,
//! mineral and energy, with its lineage, size, pose, time of death and how far it has rotted.
//! Mouths take from it, colonists butcher it, a Veilhound drags it (a pose change), and it
//! decomposes on the ground's carrion rule: organic matter respired out of the system, its
//! mineral shed to the supported faces under its footprint at the same fraction, its energy
//! leaving as heat at the stock's density. At the spent threshold whatever is left goes to
//! the ground's carrion pool under the footprint, conserved, and the record ends.
//!
//! Remains are a light list, **not** roster animals: no per-body rule ever runs on one. The
//! list is in id order (the dead animal's id, never reused), so every pass over it is the same
//! order however the world runs.

use serde::{Deserialize, Serialize};

use cubarium_voxel_flora::{DepositKind, Flora, Site, Taken};

use crate::{Departure, Founder, Pose};

/// **The remains' knobs** (`fauna.remains.*`). The decomposition rate itself is the ground's
/// carrion rate ([`cubarium_voxel_flora::FloraConfig::carrion_decomposition`]): one knob for
/// a dead body's rot, on a body or on the ground.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemainsConfig {
    /// A record ends once the organic matter it holds has fallen to this fraction of what the
    /// body died with; the rest goes to the ground's carrion under its footprint. 0.02 (the
    /// ground carcass record's old `carcass_gone_fraction`).
    pub spent_fraction: f64,
    /// Below this fraction of what the body died with, the record draws as **remains**
    /// rather than the body (dossier D2's "collapsed body, then bone"). 0.3 (the old
    /// `carcass_remains_fraction`). A drawing threshold: no rule reads it.
    pub collapsed_fraction: f64,
    /// Seconds between decomposition steps of the list (each step covers the time since the
    /// last). 2 s, the plant step's cadence at which the ground's carrion rots.
    pub decay_every_s: f64,
}

impl Default for RemainsConfig {
    fn default() -> Self {
        RemainsConfig { spent_fraction: 0.02, collapsed_fraction: 0.3, decay_every_s: 2.0 }
    }
}

/// **One dead body** ([`crate::FaunaView::remains`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Remains {
    /// The dead animal's id: stable for the record's life, and never another body's.
    pub id: u64,
    /// Its lineage (`None` for a body that carried none).
    pub lineage: Option<Founder>,
    /// Its body size when it died ([`crate::Animal::body`]).
    pub body: f64,
    /// Where it lies and which way: the dead animal's pose, its height on its face. A drag
    /// moves it.
    pub pose: Pose,
    /// The support face it lies on.
    pub site: Site,
    /// The faces under its footprint that hold it, own face first: those its decomposition
    /// sheds to and a mouth reaches it from ([`lie`]: read where it came to lie, and again
    /// whenever the ground's solid cells change, [`settle`]). Empty while nothing holds it.
    pub faces: Vec<Site>,
    /// The layer's tick it died on.
    pub died_tick: u64,
    /// What it died of.
    pub cause: Departure,
    /// What the body still holds.
    pub held: Taken,
    /// What it held when it died, before any mouth took from it.
    pub at_death: Taken,
    /// How far it has rotted: its decay steps so far kept `exp(-rot)` of its tissue, whatever
    /// mouths took meanwhile (at small steps, the decomposition rate times its time dead).
    pub rot: f64,
    /// **Judged** (BONDS stage 1, VH-DRAG): a hound has made the first judgment of this kill
    /// (drag it home, or leave it), which the pack record's feast held before. By name; a save
    /// without it reads unjudged.
    #[serde(default)]
    pub judged: bool,
}

impl Remains {
    /// The organic matter left, as a fraction of what the body died with (0 for a body that
    /// died with none).
    pub fn remaining_fraction(&self) -> f64 {
        if self.at_death.organic > 0.0 { (self.held.organic / self.at_death.organic).clamp(0.0, 1.0) } else { 0.0 }
    }

    /// How far decomposition has gone, 0 fresh to 1 where an uneaten body ends
    /// ([`RemainsConfig::spent_fraction`]): the share of its tissue rot has taken, scaled so
    /// that the end reads 1.
    pub fn decay_fraction(&self, config: &RemainsConfig) -> f64 {
        let lost = 1.0 - (-self.rot.max(0.0)).exp();
        let end = 1.0 - config.spent_fraction.clamp(0.0, 1.0);
        if end > 0.0 { (lost / end).clamp(0.0, 1.0) } else { 1.0 }
    }

    /// Whether it draws as remains rather than the body ([`RemainsConfig::collapsed_fraction`]).
    pub fn collapsed(&self, config: &RemainsConfig) -> bool {
        self.held.organic < config.collapsed_fraction * self.at_death.organic
    }

    /// Seconds since it died, at layer tick `now`.
    pub fn dead_s(&self, now: u64) -> f64 {
        now.saturating_sub(self.died_tick) as f64 * cubarium_voxel::DT
    }

    /// Whether anything is left to eat or butcher.
    pub fn edible(&self) -> bool {
        self.held.organic > 0.0
    }

    /// Whether an eater that leaves the dead of lineage `left`
    /// ([`crate::FounderPhysiology::dead_left`]; `None`: it leaves none) leaves this body: it
    /// is of that lineage (BONDS stage 1, hounds don't eat hounds).
    pub fn left_by(&self, left: Option<Founder>) -> bool {
        left.is_some() && self.lineage == left
    }
}

/// `whole` in `n` even shares, the last being `whole` less the sum of the others as they add
/// in order. That subtraction is exact (the others hold at least half of `whole`, Sterbenz),
/// so the shares, added in order, give back `whole` to the bit.
pub(crate) fn even_shares(whole: Taken, n: usize) -> impl Iterator<Item = Taken> {
    let n = n.max(1);
    let k = n as f64;
    let share = Taken { organic: whole.organic / k, mineral: whole.mineral / k, energy: whole.energy / k };
    let mut sum = Taken::default();
    (0..n).map(move |i| {
        if i + 1 == n {
            Taken { organic: whole.organic - sum.organic, mineral: whole.mineral - sum.mineral, energy: whole.energy - sum.energy }
        } else {
            sum.organic += share.organic;
            sum.mineral += share.mineral;
            sum.energy += share.energy;
            share
        }
    })
}

/// Put a new record in the list at its id's place.
pub(crate) fn insert(list: &mut Vec<Remains>, r: Remains) {
    match list.binary_search_by_key(&r.id, |x| x.id) {
        Ok(i) => list[i] = r,
        Err(i) => list.insert(i, r),
    }
}

/// The record of dead body `id` in the id-ordered `list`.
pub(crate) fn find(list: &[Remains], id: u64) -> Option<&Remains> {
    list.binary_search_by_key(&id, |r| r.id).ok().map(|i| &list[i])
}

/// The record of dead body `id` in the id-ordered `list`, to write.
pub(crate) fn find_mut(list: &mut [Remains], id: u64) -> Option<&mut Remains> {
    list.binary_search_by_key(&id, |r| r.id).ok().map(move |i| &mut list[i])
}

/// **Where a dead body lies on the ground as it is now**: its support face and the faces under
/// its footprint that hold it, own face first. A body of `lineage` and size `body` at `pose`
/// on `site` lies on `site` while that is a support face; with the ground under it gone (dug
/// out, not built over) it falls down its own column to the highest support face there, as a
/// live body does ([`crate::step::begin`]'s terrain rule), and lies there. Its footprint is
/// read from where it lies ([`crate::step::body_faces`]) and only support faces count, so its
/// own face drops out when it is buried and no other column holds it. **Empty when no face
/// holds it at all** (buried with nothing under its footprint, or nothing below it in its
/// column): it then keeps everything it holds on its record, rots and sheds nothing and does
/// not end ([`decay`], [`end_spent`]) until the ground holds it again.
///
/// A fixed point: a body read where this put it reads the same, so the faces are a function
/// of the ground and the pose, however often they are read ([`settle`]).
pub(crate) fn lie(view: &cubarium_voxel::VoxelView<'_>, config: &crate::FaunaConfig, lineage: Option<Founder>, body: f64, pose: Pose, site: Site) -> (Site, Vec<Site>) {
    let x = i64::from(site.x);
    let mut site = site;
    let inside = site.y < view.config.height && site.z < view.config.depth;
    if inside && !view.is_support(x, site.y, site.z) && !view.is_solid(x, site.y, site.z) {
        if let Some(y) = (0..site.y).rev().find(|&y| view.is_support(x, y, site.z)) {
            site.y = y;
        }
    }
    let mut faces = crate::step::body_faces(view, config, lineage, body, pose, site);
    faces.retain(|f| view.is_support(i64::from(f.x), f.y, f.z));
    (site, faces)
}

/// **The dead bodies on the ground as it is now** (the tick's start, and the remains' tick
/// before they shed): every record read again where it lies ([`lie`]) when the world's solid
/// cells have changed since the last read (or the world has no version to tell): a body whose
/// ground was dug out comes down its column, and the faces it sheds to, a mouth reaches it
/// from and its scent and drawing stand on are those that hold it now. Serial, in id order.
pub(crate) fn settle(fauna: &mut crate::live::Cx<'_>, view: &cubarium_voxel::VoxelView<'_>) {
    let key = view.solid_cache_key();
    if fauna.remains.is_empty() || (key.is_some() && key == fauna.remains_ground) {
        fauna.remains_ground = key;
        return;
    }
    let config = fauna.config.clone();
    let v = view.config.voxel_m;
    for r in fauna.remains.iter_mut() {
        let (site, faces) = lie(view, &config, r.lineage, r.body, r.pose, r.site);
        if site != r.site {
            r.site = site;
            r.pose.y_m = crate::surface_m(site.y, v);
        }
        r.faces = faces;
    }
    fauna.remains_ground = key;
}

/// **A dead body dragged** (VH-DRAG): a pose change. Record `r` comes to lie at `(x, z)` on
/// face `site` (on that face, its heading kept), and the faces under its footprint are read
/// again where it lies now ([`lie`]), so its decomposition sheds there. Everything it holds
/// moves with it: matter, rot and the time of death. **Refused** (`false`, the record
/// unmoved) when `site` is not a support face: a body is never carried to where nothing
/// holds it (the old ground carcass's move refused a bad destination too).
pub(crate) fn drag_to(r: &mut Remains, view: &cubarium_voxel::VoxelView<'_>, config: &crate::FaunaConfig, (x, z): (f64, f64), site: Site) -> bool {
    if !(x.is_finite() && z.is_finite()) || !view.is_support(i64::from(site.x), site.y, site.z) {
        return false;
    }
    let v = view.config.voxel_m;
    let pose = Pose { x, z, y_m: crate::surface_m(site.y, v), heading_rad: r.pose.heading_rad };
    let (lies, faces) = lie(view, config, r.lineage, r.body, pose, site);
    debug_assert_eq!(lies, site, "a supported face holds the body where it is");
    r.pose = pose;
    r.site = site;
    r.faces = faces;
    true
}

/// `want` organic matter off record `r`, with its mineral and energy pro rata, never more
/// than it holds; the whole stock with the last of it, so no dust is left on the record
/// ([`crate::step::take_from_pool`], a stomach's and a pool's rule). The taken triplet.
pub(crate) fn take(r: &mut Remains, want: f64) -> Taken {
    crate::step::take_from_pool(&mut r.held, want)
}

/// **The remains' tick** (the deaths phase's last step): the records read on the ground as it
/// is now ([`settle`]); on the decomposition cadence every record rots for the time it has
/// been dead since the last step, at most the cadence ([`decay`]: a body that died this tick
/// has been dead for no time and loses nothing); then every record at or below its spent
/// threshold ends ([`end_spent`]). Serial, in id order.
pub(crate) fn step(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, view: &cubarium_voxel::VoxelView<'_>) {
    if fauna.remains.is_empty() {
        return;
    }
    settle(fauna, view);
    let every = cubarium_voxel::ticks_at_least_one(fauna.config.remains.decay_every_s).max(1);
    if fauna.tick % every == 0 {
        let dt = every as f64 * cubarium_voxel::DT;
        let now = fauna.tick;
        decay_each(fauna, flora, |r| dt.min(r.dead_s(now)));
    }
    let spent = fauna.config.remains.spent_fraction;
    end_spent(fauna, flora, spent);
}

/// `dt` seconds of decomposition on every record, by the ground carrion's rule
/// ([`cubarium_voxel_flora::FloraConfig::carrion_decomposition`], the same knob): `rate · dt`
/// of the organic matter it holds respired out of the system, its mineral shed at the same
/// fraction in even shares to its faces, its energy out as heat at the same fraction, so
/// neither density moves. A record no face holds ([`lie`]) keeps everything. (Tests: the tick
/// charges each record only its own time dead, [`step`].)
#[cfg(test)]
pub(crate) fn decay(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, dt: f64) {
    decay_each(fauna, flora, |_| dt);
}

/// `dt_of(record)` seconds of decomposition on each record ([`decay`]'s rule).
fn decay_each(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, dt_of: impl Fn(&Remains) -> f64) {
    let rate = flora.config().carrion_decomposition.max(0.0);
    let mut list = std::mem::take(&mut fauna.remains);
    for r in list.iter_mut() {
        let dt = dt_of(r);
        if !(dt > 0.0) || r.faces.is_empty() {
            continue;
        }
        let organic = r.held.organic;
        // The step keeps `1 − rate·dt` of the tissue; `rot` adds what keeps `exp(−rot)` exactly
        // that (capped where the step takes everything).
        let step = (rate * dt).clamp(0.0, 1.0);
        r.rot += (-(1.0 - step).ln()).min(50.0);
        let dec = (step * organic).min(organic).max(0.0);
        if !(dec > 0.0) {
            continue;
        }
        let f = dec / organic;
        let (mineral, energy) = (r.held.mineral * f, r.held.energy * f);
        r.held.organic -= dec;
        r.held.mineral -= mineral;
        r.held.energy -= energy;
        let l = fauna.ledger_mut();
        l.decomposed_organic_out += dec;
        l.decomposed_energy_out += energy;
        l.decomposed_mineral_shed += mineral;
        shed(fauna, flora, &r.faces, Taken { organic: 0.0, mineral, energy: 0.0 });
    }
    fauna.remains = list;
}

/// End every record holding no more organic matter than `spent` of what its body died with:
/// what it still holds goes to the ground's carrion under its footprint in even shares, own
/// face first, and the record is gone. A record no face holds ([`lie`]) stays, everything
/// it holds on it, until the ground holds it again.
pub(crate) fn end_spent(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, spent: f64) {
    let mut list = std::mem::take(&mut fauna.remains);
    list.retain(|r| {
        if r.held.organic > spent * r.at_death.organic || r.faces.is_empty() {
            return true;
        }
        shed(fauna, flora, &r.faces, r.held);
        false
    });
    fauna.remains = list;
}

/// Tests: end every record now, whatever it holds, so its whole stock lands under its
/// footprint as the spent threshold would put it there.
#[cfg(test)]
pub(crate) fn end_all(fauna: &mut crate::Fauna, flora: &mut Flora) {
    fauna.lane(|cx| end_spent(cx, flora, f64::INFINITY));
}

/// `what` to the ground under a body's footprint in even shares, own face first: carrion
/// (mineral and energy alone go to the face's mineral pool and out as heat, the plant layer's
/// rule for a deposit with no organic matter). `faces` is never empty (a record no face holds
/// neither rots nor ends).
fn shed(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, faces: &[Site], what: Taken) {
    debug_assert!(!faces.is_empty(), "a body sheds only to faces that hold it");
    for (&face, share) in faces.iter().zip(even_shares(what, faces.len())) {
        fauna.ledger_mut().book_deposit(flora, face, DepositKind::Carrion, share);
    }
}

impl crate::Fauna {
    /// **Lay a dead body** (a scene, a harness, a test): a body of `lineage` holding `organic`
    /// (with its lineage's tissue mineral and energy) lying on `site` alone, heading
    /// `heading_rad`, as a death would leave it (a kill by a Veilhound, as far as its record
    /// says), its matter booked `introduced_*_in` as an
    /// introduction's is. Its id is the next one the layer issues. `None`, and nothing laid,
    /// for an organic amount that is not finite and positive.
    pub fn lay_remains(&mut self, site: Site, lineage: Founder, organic: f64, heading_rad: f64, voxel_m: f64) -> Option<u64> {
        if !(organic.is_finite() && organic > 0.0 && heading_rad.is_finite()) {
            return None;
        }
        let core = self.config.founder(lineage).core;
        let held = Taken { organic, mineral: core.n_tissue * organic, energy: core.energy_density * organic };
        let id = self.ledger.births;
        let tick = self.tick;
        self.lane(|cx| {
            let l = cx.ledger_mut();
            l.births += 1;
            l.introduced_organic_in += held.organic;
            l.introduced_mineral_in += held.mineral;
            l.introduced_energy_in += held.energy;
            let pose = crate::Pose { heading_rad, ..crate::Pose::at_site(site, voxel_m) };
            let r = Remains {
                id,
                lineage: Some(lineage),
                body: organic,
                pose,
                site,
                faces: vec![site],
                died_tick: tick,
                cause: Departure::Killed { by: Founder::Chorister },
                held,
                at_death: held,
                rot: 0.0,
                judged: false,
            };
            insert(&mut cx.remains, r);
            // Laid without the ground at hand: the next settle reads it where it lies.
            cx.remains_ground = None;
        });
        Some(id)
    }
}
