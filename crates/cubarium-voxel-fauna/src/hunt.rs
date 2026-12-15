//! **The lanternjaw's patrol** (the detritus web D2,
//! `design/lanternjaw-detritus-web-proposal-2026-10-05.md` §3.2 with Astra's corrections,
//! `design/7_Research/astra-detritus-web-review-2026-10-05.md`): a mobile sit-and-wait
//! hunter of small ground prey, like a scorpion or a centipede. It replaces the P1 ambush's
//! crown seeking while the world's [`HuntConfig::patrol`] is on, over the lanternjaw's
//! heuristic only ([`crate::LanternjawPatrol`]), as the pack tactic does over the
//! Veilhound's. Its numbers are [`HuntConfig`]'s, every one a plausible start, untuned.
//!
//! Each controller sample of a hungry lanternjaw (eating latch on):
//!
//! 1. **Senses.** Every size-eligible prey ([`crate::is_prey_of`]: its list, its window,
//!    a seedporter only grounded, a bellwing only at rest) it **sees** — within
//!    [`HuntConfig::sight_m`], ahead of it and not hidden (the flee rule's ray) — or
//!    **feels**: its tremor, `mass × speed / d²` within the tremor radius (predation §2.2),
//!    split left and right. Each lineage met is an **encounter**: it adds the sample's
//!    seconds to the **search image** ([`HuntMemory::image`]), which decays with
//!    [`HuntConfig::search_memory_s`].
//! 2. **Attack preference.** Whether it takes on a prey it meets is drawn once per
//!    [`HuntConfig::attack_decision_s`] per prey ([`accepts`]), at its [`profitability`] (the
//!    share of a kill one strike makes) times [`attack_preference`]. By default it is
//!    opportunistic: the preference is 1 for every listed prey (`attack_explore` 1, share
//!    switching off), so profitability alone decides. With D2b's share switching on, the
//!    preference is the lineage's **share** of its recent eligible encounters
//!    relative to the most-met lineage's, raised to [`HuntConfig::switch_exponent`]. A
//!    lineage that turns rare among the prey it meets is passed over even when met — the
//!    falling per-prey risk at low density Astra asked for — and the image follows what it
//!    meets, not what it caught, so a lineage that recovers is taken up again as it is met.
//!    With [`HuntConfig::strike_chosen_only`] its strike capsule asks the same draw, so a
//!    passed-over prey standing in reach is not struck either.
//! 3. **Engage.** The nearest accepted prey it sees: face it, creep at the teachers'
//!    stalk (it stays a still shape) until it is in reach, feed held — the body turns that
//!    into a strike when the strike capsule holds prey. Failing that, the louder side of
//!    accepted prey's tremor at least [`HuntConfig::tremor_turn`]: turn toward it, feed
//!    held.
//! 4. **Patrol.** Otherwise it waits still on its patch with the lure lit for
//!    [`HuntConfig::patch_wait_s`], its jaw ready (LJ-HUNT, [`HuntConfig::wait_strikes`]:
//!    feed held, so a prey that comes into its strike capsule is struck); a fruitless wait
//!    (or a walk given up) remembers the patch as fruitless for
//!    [`HuntConfig::fruitless_memory_s`], and it chooses the next:
//!    the food of its prey within [`HuntConfig::cue_scan_m`] pooled into
//!    [`HuntConfig::patch_m`] squares, each lineage's cue scaled to its best square and
//!    weighted by its attack preference — and (S2) the scent its prey lay on those food faces
//!    ([`HuntConfig::patch_scent_weight`], the small-prey channel: a boom's scent draws it) —
//!    the best open square at least
//!    [`HuntConfig::patch_min_hop_m`] away — or, a [`HuntConfig::patrol_explore`] share
//!    of the time, any open square. With no food in reach it walks off in a drawn
//!    direction.
//!
//! A fed lanternjaw (latch off) stands still, lure dark. Eating carrion at its mouth and
//! yielding a carcass stay the ambush's and the carcass yield's.
//!
//! **HUNTER-MEAL** (Astra's open questions §3, 2026-10-05): with [`HuntConfig::meal_first`]
//! a hungry hunter first eats a usable carcass (carrion under a carcass record) at its mouth
//! or walks to one within [`HuntConfig::carcass_scan_m`] ([`meal_step`], the Veilhound's
//! pack tactic too between hunts), and does not strike while its mouth is over one. With
//! [`HuntConfig::reachable_only`] patches and carcasses count only on the hunter's walking
//! route graph (the Veilhound's chase graph, [`crate::encounter::RouteGraph`]) within the
//! route steps it walks before giving up, and it walks there along the graph. A kill marks
//! its place productive ([`HuntMemory::productive`]), which the patch choice favours.

use std::sync::Arc;

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraView, Site, Trophic};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::encounter::RouteGraph;
use crate::{Actions, Food, Founder, HuntConfig};
#[cfg(test)]
use crate::Fauna;

/// How many fruitless patches one hunter remembers at once (a cache size, not ecology).
pub const FRUITLESS_SLOTS: usize = 6;

/// What a patroller is doing ([`HuntMemory::mode`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HuntMode {
    /// No patch: the next sample chooses one.
    #[default]
    Idle,
    /// Walking to [`HuntMemory::patch`].
    Travel,
    /// Waiting still on it, the lure lit.
    Wait,
    /// Going to a usable carcass, or eating at one (HUNTER-MEAL's meal step).
    Meal,
}

/// One remembered fruitless patch: its centre, metres, and the tick it is forgotten at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FruitlessPatch {
    pub x: f64,
    pub z: f64,
    pub until_tick: u64,
    /// **The meal's own** (BONDS-MEAT): remembered by the meal step, a walk to a carcass there
    /// that did not arrive ([`HuntMemory::remember_meal_fruitless`]); only these give a carcass
    /// up ([`HuntMemory::is_meal_fruitless`]). A patrol's empty wait or a carrion trail that
    /// found no carcass is not one: it says nothing about a carcass that lies there now. By
    /// name; a save without it reads `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub meal: bool,
}

/// A patroller's memory ([`crate::Animal::hunt`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HuntMemory {
    pub mode: HuntMode,
    /// The patch centre it walks to or waits on, metres `(x, z)`.
    pub patch: (f64, f64),
    /// The face it walks to on its route graph (`(x, y, z)`), when the patch was chosen
    /// on it ([`HuntConfig::reachable_only`]).
    pub patch_face: Option<(u32, u32, u32)>,
    /// Controller samples in the current mode.
    pub samples: u32,
    /// Samples of an escape from a refused motor left.
    pub escape: u32,
    pub fruitless: [FruitlessPatch; FRUITLESS_SLOTS],
    /// **Productive places** (HUNTER-MEAL): where its recent kills were, each until the tick
    /// it is forgotten ([`HuntConfig::success_memory_s`]).
    pub productive: [FruitlessPatch; FRUITLESS_SLOTS],
    /// **The search image**: seconds of contact with size-eligible prey per lineage, decayed
    /// with [`HuntConfig::search_memory_s`].
    #[serde(with = "crate::keys::by_founder")]
    pub image: [f64; Founder::COUNT],
    /// The tick the image was last decayed to.
    pub image_tick: u64,
}

impl HuntMemory {
    /// Decay the image to `tick` (e-fold [`HuntConfig::search_memory_s`]), then add
    /// `dt_s` of contact to every lineage `met`.
    pub fn meet(&mut self, cfg: &HuntConfig, tick: u64, met: &[bool; Founder::COUNT], dt_s: f64) {
        let elapsed = tick.saturating_sub(self.image_tick) as f64 * crate::DT;
        if elapsed > 0.0 && cfg.search_memory_s > 0.0 {
            let k = (-elapsed / cfg.search_memory_s).exp();
            for v in &mut self.image {
                *v *= k;
            }
        }
        self.image_tick = self.image_tick.max(tick);
        if dt_s > 0.0 && dt_s.is_finite() {
            for (v, &m) in self.image.iter_mut().zip(met) {
                if m {
                    *v += dt_s;
                }
            }
        }
    }

    /// Remember a fruitless patch at `(x, z)` until `until_tick`, over the slot that is
    /// forgotten soonest.
    pub fn remember_fruitless(&mut self, x: f64, z: f64, until_tick: u64) {
        let slot = self
            .fruitless
            .iter_mut()
            .min_by_key(|p| p.until_tick)
            .expect("at least one slot");
        *slot = FruitlessPatch { x, z, until_tick, meal: false };
    }

    /// The meal step's give-up: a carcass at `(x, z)` it walked to and did not reach, remembered
    /// like any fruitless patch (the patrol avoids it too) and, alone among them, one that
    /// gives a carcass there up ([`Self::is_meal_fruitless`]).
    pub fn remember_meal_fruitless(&mut self, x: f64, z: f64, until_tick: u64) {
        let slot = self.fruitless.iter_mut().min_by_key(|p| p.until_tick).expect("at least one slot");
        *slot = FruitlessPatch { x, z, until_tick, meal: true };
    }

    /// Whether `(x, z)` is within [`HuntConfig::fruitless_radius_m`] of a fruitless patch
    /// still remembered at `tick`.
    pub fn is_fruitless(&self, cfg: &HuntConfig, x: f64, z: f64, tick: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> bool {
        let ring = ring.into();
        near_any(&self.fruitless, cfg.fruitless_radius_m, x, z, tick, ring)
    }

    /// Whether a carcass at `(x, z)` is one the meal step gave up (BONDS-MEAT): within
    /// [`HuntConfig::fruitless_radius_m`] of a patch its own give-up remembered
    /// ([`Self::remember_meal_fruitless`]) and still remembered at `tick`.
    pub fn is_meal_fruitless(&self, cfg: &HuntConfig, x: f64, z: f64, tick: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> bool {
        let ring = ring.into();
        self.fruitless.iter().any(|p| p.meal && near_any(std::slice::from_ref(p), cfg.fruitless_radius_m, x, z, tick, ring))
    }

    /// Remember a kill at `(x, z)` as a productive place until `until_tick`, over the slot
    /// forgotten soonest, and forget any fruitless patch there.
    pub fn remember_productive(&mut self, cfg: &HuntConfig, x: f64, z: f64, tick: u64, until_tick: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy) {
        let ring = ring.into();
        let slot = self
            .productive
            .iter_mut()
            .min_by_key(|p| p.until_tick)
            .expect("at least one slot");
        *slot = FruitlessPatch { x, z, until_tick, meal: false };
        for p in &mut self.fruitless {
            if near_any(std::slice::from_ref(p), cfg.fruitless_radius_m, x, z, tick, ring) {
                p.until_tick = 0;
            }
        }
    }

    /// Whether `(x, z)` is within `radius` of a fruitless place still remembered at `tick`
    /// (SCENT-CARRION: a carrion trail given up, [`HuntConfig::carrion_trail_shun_m`]).
    pub fn near_fruitless(&self, radius: f64, x: f64, z: f64, tick: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> bool {
        let ring = ring.into();
        near_any(&self.fruitless, radius, x, z, tick, ring)
    }

    /// Whether `(x, z)` is within [`HuntConfig::fruitless_radius_m`] of a productive place
    /// still remembered at `tick`.
    pub fn is_productive(&self, cfg: &HuntConfig, x: f64, z: f64, tick: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> bool {
        let ring = ring.into();
        near_any(&self.productive, cfg.fruitless_radius_m, x, z, tick, ring)
    }
}

/// Whether `(x, z)` is within `radius` of a place in `places` still remembered at `tick`.
fn near_any(places: &[FruitlessPatch], radius: f64, x: f64, z: f64, tick: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> bool {
    let ring = ring.into();
    places.iter().any(|p| {
        p.until_tick > tick && {
            let (dx, dz) = ring.delta((p.x, p.z), (x, z));
            dx * dx + dz * dz <= radius * radius
        }
    })
}

/// **The encounter share** of `prey` (share switching): its recent contact plus the naive
/// expectation [`HuntConfig::attack_prior_s`], over the same summed across every lineage on
/// the hunter's list, `(m_k + m₀) / Σ_j (m_j + m₀)`. 0 for a lineage not on its list.
pub fn encounter_share(cfg: &HuntConfig, h: &crate::Hunter, image: &[f64; Founder::COUNT], prey: Founder) -> f64 {
    if !h.hunts(prey) {
        return 0.0;
    }
    let prior = if cfg.attack_prior_s.is_finite() { cfg.attack_prior_s.max(0.0) } else { 0.0 };
    let weight = |f: Founder| {
        let m = image[f.index()];
        (if m.is_finite() { m.max(0.0) } else { 0.0 }) + prior
    };
    let listed = Founder::ALL.iter().copied().filter(|&f| h.hunts(f));
    let total: f64 = listed.clone().map(weight).sum();
    if total > 0.0 {
        weight(prey) / total
    } else {
        1.0 / listed.count().max(1) as f64
    }
}

/// **The attack preference** for `prey` given the search image `image`, in `[0, 1]`.
///
/// Share switching on (D2b): `(s_k / max_j s_j)^γ` with `s` the [`encounter_share`]s over
/// the hunter's list and `γ` [`HuntConfig::switch_exponent`]. The lineage it meets most is
/// attacked at its full profitability; one met half as often, at `2^−γ` of it; a lineage
/// whose share falls loses preference faster than its share for `γ > 1`. With nothing met
/// lately (all at the prior, or no prior and no contact) every listed lineage is at 1.
///
/// Off (D2): `explore + (1 − explore) · m / (m + half)` on the lineage's absolute contact
/// `m`, from the floor [`HuntConfig::attack_explore`] toward 1, halfway at
/// [`HuntConfig::attack_half_s`].
pub fn attack_preference(cfg: &HuntConfig, h: &crate::Hunter, image: &[f64; Founder::COUNT], prey: Founder) -> f64 {
    if !cfg.share_switching {
        let explore = cfg.attack_explore.clamp(0.0, 1.0);
        let m = image[prey.index()];
        let m = if m.is_finite() { m.max(0.0) } else { 0.0 };
        let half = cfg.attack_half_s.max(1e-9);
        return explore + (1.0 - explore) * m / (m + half);
    }
    let share = encounter_share(cfg, h, image, prey);
    let top = Founder::ALL
        .iter()
        .map(|&f| encounter_share(cfg, h, image, f))
        .fold(0.0f64, f64::max);
    if !(top > 0.0) {
        return 0.0;
    }
    let gamma = if cfg.switch_exponent.is_finite() { cfg.switch_exponent.max(0.0) } else { 1.0 };
    (share / top).clamp(0.0, 1.0).powf(gamma)
}

/// **The attack chance** of hunter `a` on prey `o` this decision window:
/// [`profitability`] × [`attack_preference`] from `a`'s search image × its taste for `o`'s
/// lineage ([`crate::Hunter::prey_weight`], LANTERNJAW-DIET). 0 for a body that is not a
/// hunter or not a founder.
pub fn attack_chance(config: &crate::FaunaConfig, a: &crate::Animal, o: &crate::Animal) -> f64 {
    let (Some(hf), Some(pf)) = (a.founder, o.founder) else {
        return 0.0;
    };
    let Some(h) = config.founder(hf).active_hunter() else {
        return 0.0;
    };
    let (hp, pp) = (config.founder(hf), config.founder(pf));
    profitability(&h, hp.size(a.body), pp.size(o.body), pp.armour)
        * attack_preference(&config.hunt, &h, &a.hunt.image, pf)
        * h.prey_weight[pf.index()].clamp(0.0, 1.0)
}

/// **Whether hunter `a` takes on prey `o`** at `tick`: one draw per pair per
/// [`HuntConfig::attack_decision_s`] window against [`attack_chance`]. The patrol's choice
/// and, with [`HuntConfig::strike_chosen_only`], its strike capsule both ask this, so they
/// agree within a window.
pub fn accepts(config: &crate::FaunaConfig, a: &crate::Animal, o: &crate::Animal, tick: u64) -> bool {
    let window = u64::try_from(cubarium_voxel::ticks_at_least_one(config.hunt.attack_decision_s)).unwrap_or(u64::MAX).max(1);
    draw(DOMAIN_ATTACK, a.id, o.id, tick / window) < attack_chance(config, a, o)
}

/// **Profitability**: the share of a kill one strike makes on a prey of `prey_size` with
/// `armour`, `min(1, power × (S_pred / S_prey) × (1 − armour))` — the wound formula
/// (predation §2.4). A prey it kills in one strike is worth 1; an adult grazer that takes
/// three hits about a third. It scales the attack preference, so the small prey are its
/// living and the big ones a chance (proposal §3.2: adult grazers "are not its living").
/// Both sizes are demand-independent ([`crate::FounderPhysiology::size`]).
pub fn profitability(h: &crate::Hunter, hunter_size: f64, prey_size: f64, armour: f64) -> f64 {
    if !(prey_size > 0.0) {
        return 1.0;
    }
    let hit = h.strike_power * (hunter_size / prey_size) * (1.0 - armour);
    if hit.is_finite() { hit.clamp(0.0, 1.0) } else { 1.0 }
}

/// A uniform draw in `[0, 1)` from three keys and a domain (SplitMix64).
fn draw(domain: u64, a: u64, b: u64, c: u64) -> f64 {
    fn mix(mut z: u64) -> u64 {
        z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    let h = mix(mix(mix(domain ^ a) ^ b) ^ c);
    (h >> 11) as f64 / (1u64 << 53) as f64
}

const DOMAIN_ATTACK: u64 = 0xA77AC;
const DOMAIN_EXPLORE: u64 = 0xE4910;
const DOMAIN_ESCAPE: u64 = 0xE5CA9;

/// Steer toward a heading: turn in place while it is more than 60° off, else go at
/// `forward` turning toward it (full turn beyond 45°).
pub(crate) fn head(heading: f64, want: f64, forward: f64, feed: f64) -> Actions {
    use std::f64::consts::{FRAC_PI_3, FRAC_PI_4, PI, TAU};
    let d = (want - heading).rem_euclid(TAU);
    let diff = if d > PI { d - TAU } else { d };
    Actions {
        forward: if diff.abs() > FRAC_PI_3 { 0.0 } else { forward },
        turn: (diff / FRAC_PI_4).clamp(-1.0, 1.0),
        feed,
    }
}

/// How strongly one ground entry or stand offers `food`, `[0, 1]`: the detritus field's
/// emission curve for litter and carrion, the edible film's against its capacity, and
/// presence for stand tissue above its grazing floor, nectar and fruit (TASTE: only what
/// the prey can eat, [`FloraView::edible_film`], [`FloraView::edible_foliage`]).
pub(crate) fn ground_cue(fv: &FloraView<'_>, fauna: &(impl crate::live::AsSee + ?Sized), g: &cubarium_voxel_flora::Ground, food: Food, cell_m2: f64) -> f64 {
    let fauna = &fauna.see();
    let reference = fauna.config.cue.emit_reference;
    let sat = |x: f64, r: f64| if r > 0.0 && x > 0.0 { (x / r).min(1.0) } else { 0.0 };
    match food {
        Food::Litter => sat(g.litter, reference),
        Food::CapTissue => sat(fv.edible_ground_mycelium(g), reference),
        Food::Carrion => sat(g.carrion, reference),
        Food::Film => sat(fv.edible_film(g), fv.config.film_capacity_per_m2 * cell_m2),
        _ => 0.0,
    }
}

/// A troop marks a food patch while the shared cap pool holds tissue.
pub(crate) fn troop_cue(fv: &FloraView<'_>, net: u32, food: Food) -> f64 {
    f64::from(food == Food::CapTissue && fv.edible_caps(net) > 0.0)
}

pub(crate) fn stand_cue(fv: &FloraView<'_>, st: &cubarium_voxel_flora::Stand, food: Food) -> f64 {
    let trophic = fv.config.species(st.species).trophic;
    let on = match food {
        Food::Foliage => trophic != Trophic::Saprotroph && fv.edible_foliage(st) > 0.0,
        Food::Nectar => st.nectar > 0.0,
        Food::Fruit => st.fruit > 0.0,
        _ => false,
    };
    if on { 1.0 } else { 0.0 }
}

/// **A ground-cover field cell's cue** (GROUNDCOVER-3): presence of foliage above its covers'
/// grazing floors ([`cubarium_voxel_flora::GroundCover::edible_at`]) for a diet that takes
/// foliage, as [`stand_cue`] reads a stand — the cell is one face, as a turf stand was.
pub(crate) fn field_cue(fv: &FloraView<'_>, cell: &cubarium_voxel_flora::FieldCell, food: Food) -> f64 {
    if food != Food::Foliage {
        return 0.0;
    }
    let on = cell.stocks.iter().any(|s| {
        fv.config.species(s.species).trophic != Trophic::Saprotroph
            && cubarium_voxel_flora::stock_reach(fv.config, cell.site, cell.faces, s, None).0 > 0.0
    });
    if on { 1.0 } else { 0.0 }
}

/// **The field cells a patrol scan of `scan` metres round `(px, pz)` may reach, in site
/// order** (GC-FAUNA): the columns of `x` and rows of `z` within the scan and a cell more,
/// read from the field's column index, each column of `x` in site order and the columns by
/// ascending `x` — the whole field's site order with only cells beyond the scan left out
/// (the scan's own distance test drops those anyway), where the walk read the whole field.
/// The whole field, in site order, for a scan the index cannot bound.
pub(crate) fn field_in_reach<'f>(fv: &FloraView<'f>, view: &VoxelView<'_>, (px, pz): (f64, f64), scan: f64) -> Vec<&'f cubarium_voxel_flora::FieldCell> {
    let c = view.config;
    let v = c.voxel_m;
    let wrap = c.wrap();
    let whole = || fv.field.sorted().collect();
    let reach = (scan / v).ceil() + 1.0;
    let (cx, cz) = ((px / v).floor(), (pz / v).floor());
    // Past these the window is the whole ring anyway, or the numbers are not a place.
    let bound = f64::from(c.width.max(c.depth)) * 4.0;
    if !(reach.abs() <= bound && cx.abs() <= bound && cz.abs() <= bound) {
        return whole();
    }
    let (reach, cx, cz) = (reach as i64, cx as i64, cz as i64);
    let Some(zs) = wrap.z_interval(cz - reach, cz + reach) else {
        return whole();
    };
    let mut xs: Vec<u32> = wrap.x_interval(cx - reach, cx + reach).iter().collect();
    xs.sort_unstable();
    let mut out = Vec::new();
    for x in xs {
        let from = out.len();
        for run in zs.runs().into_iter().filter(|r| !r.is_empty()) {
            out.extend(fv.field.column_window(x, run.start, run.end - 1));
        }
        out[from..].sort_unstable_by_key(|cell| cell.site);
    }
    out
}

/// **Choose the next patch** for the hunter at `i`: the centre of the best open square
/// of its prey's food within the scan, or (exploring, or with none) a drawn one. Books the
/// choice.
///
/// HUNTER-MEAL: with [`HuntConfig::reachable_only`] and the hunter on its route graph, a
/// square counts only when one of its food faces can be taken from a node on its route
/// field (the walk it makes before giving up), and the patch it walks to is that node (the
/// nearest by route); with no food in reach, a drawn node of the field. A square by a
/// remembered kill ([`HuntMemory::is_productive`]) scores `1 + success_boost` times its
/// cue and is not held fruitless. The face walked to goes to [`HuntMemory::patch_face`].
///
/// **PATROL-FROZEN**: on either base ([`crate::own::Rules`]): its own body's memory is its
/// write, the ledger's counters are claims; it reads the layer as its base has it.
pub(crate) fn choose_patch<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>, h: &crate::Hunter) -> (f64, f64) {
    let a = fauna.animal(i);
    // TEMPERAMENT: the global patrol knobs at its own dials.
    let cfg = {
        let layer = fauna.layer();
        crate::temperament::Dials::of(&layer.config, &a).hunt(&layer.config.hunt)
    };
    let tick = fauna.layer().tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let pm = cfg.patch_m.max(v);
    let scan = cfg.cue_scan_m.max(0.0);
    let route = route_from(fauna, i, view);
    if cfg.reachable_only && route.is_none() {
        fauna.defer(|f| f.ledger_mut().hunt_off_route += 1);
    }
    // The layer as its base has it, read until the pick.
    let lay = fauna.layer();
    // BONDS-BATCH3 (Wrysk 2026-12-05: "1, keep off unless in real need like wolves do"): a
    // hound that minds other packs' ground (`Some(its den)`) chooses no place that reads
    // foreign to it; one in real need chooses as before. Read once per candidate, at a choice.
    let keep_off = crate::pack::tactics::patrol_keeps_off(&lay, view, &a);
    // Which foods mark which prey lineage's habitat. COLONIST-BODY: only a lineage the world
    // founds or holds now: a prey neither founded nor placed (the colonist in an ambient
    // world, placed only by a god tool) is no reason to patrol its foods.
    let held = |f: Founder| {
        lay.config.founder(f).founding_count > 0 || lay.animals.iter().any(|o| o.founder == Some(f))
    };
    let lineages: Vec<Founder> = Founder::ALL.iter().copied().filter(|&f| h.hunts(f) && held(f)).collect();
    let mut weight: Vec<f64> = lineages.iter().map(|&f| attack_preference(&cfg, h, &a.hunt.image, f)).collect();
    // S2: one more cue, the scent its prey lay (its record's channels, review §4 item 3).
    // SCENT-CARRION: and the carrion it would eat ([`crate::perception::patch_channels`]).
    let followed = a.founder.map(|f| crate::perception::patch_channels(&lay.config, f)).unwrap_or_default();
    let smells = cfg.patch_scent_weight > 0.0 && followed.iter().any(|&c| c);
    weight.push(if smells { cfg.patch_scent_weight } else { 0.0 });
    let n = weight.len();
    /// One square: the cue per lineage, and its nearest reachable food node `(steps, node)`.
    struct Square {
        cues: Vec<f64>,
        node: Option<(u32, usize)>,
    }
    // Squares keyed by their absolute index.
    let mut squares: FxHashMap<(i64, i64), Square> = FxHashMap::default();
    let add = |site: Site, cues: &[f64], squares: &mut FxHashMap<(i64, i64), Square>| {
        if !cues.iter().any(|&c| c > 0.0) {
            return;
        }
        let (x, z) = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
        if dx * dx + dz * dz > scan * scan {
            return;
        }
        let reach = route.as_ref().and_then(|r| r.reach(site, v).map(|(j, d)| (d, j)));
        let key = ((x.rem_euclid(ring.x_m) / pm).floor() as i64, (z / pm).floor() as i64);
        let sq = squares.entry(key).or_insert_with(|| Square { cues: vec![0.0; n], node: None });
        for (c, &cue) in sq.cues.iter_mut().zip(cues) {
            *c += cue;
        }
        if let Some(n) = reach {
            if sq.node.is_none_or(|b| n < b) {
                sq.node = Some(n);
            }
        }
    };
    let cell_m2 = v * v;
    let mut cues = vec![0.0; n];
    cubarium_voxel::voxel_seq!(spots, "hunt.ground");
    for g in fv.ground.iter() {
        if g.litter <= 0.0 && g.carrion <= 0.0 && g.film <= 0.0 && g.myc <= 0.0 {
            continue;
        }
        for (k, f) in lineages.iter().enumerate() {
            let diet = lay.config.founder(*f).diet;
            cues[k] = diet.foods().map(|food| ground_cue(fv, &lay, g, food, cell_m2)).sum();
        }
        cues[n - 1] = if smells {
            crate::ScentChannel::ALL
                .iter()
                .filter(|ch| followed[ch.index()])
                .map(|&ch| lay.scent.level(view, ch, i64::from(g.site.x), g.site.y, g.site.z))
                .sum()
        } else {
            0.0
        };
        add(g.site, &cues, &mut squares);
    }
    cues[n - 1] = 0.0;
    cubarium_voxel::voxel_seq_next!(spots, "hunt.stands");
    for st in fv.stands.iter() {
        for (k, f) in lineages.iter().enumerate() {
            let diet = lay.config.founder(*f).diet;
            cues[k] = diet.foods().map(|food| stand_cue(fv, st, food)).sum();
        }
        add(st.site, &cues, &mut squares);
    }
    // Troops, like flowering stands, mark a patch by presence. Count one
    // shared food stock once, however many caps the troop draws.
    for (net, tr) in fv.troops() {
        for (k, f) in lineages.iter().enumerate() {
            cues[k] = lay.config.founder(*f).diet.foods().map(|food| troop_cue(fv, net, food)).sum();
        }
        add(tr.site, &cues, &mut squares);
    }
    let foliage = lineages.iter().any(|f| lay.config.founder(*f).diet.eats(Food::Foliage));
    cubarium_voxel::voxel_seq_next!(spots, "hunt.field");
    #[cfg(feature = "profile")]
    let (mut walked, mut in_scan) = (0u64, 0u64);
    let in_reach = if foliage { field_in_reach(fv, view, (a.pose.x, a.pose.z), scan) } else { Vec::new() };
    for cell in in_reach {
        #[cfg(feature = "profile")]
        {
            walked += 1;
        }
        // Out of the scan, `add` drops it: skip the cue's layer read.
        let (x, z) = ((f64::from(cell.site.x) + 0.5) * v, (f64::from(cell.site.z) + 0.5) * v);
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
        if dx * dx + dz * dz > scan * scan {
            continue;
        }
        #[cfg(feature = "profile")]
        {
            in_scan += 1;
        }
        for (k, f) in lineages.iter().enumerate() {
            let diet = lay.config.founder(*f).diet;
            cues[k] = diet.foods().map(|food| field_cue(fv, cell, food)).sum();
        }
        add(cell.site, &cues, &mut squares);
    }
    cubarium_voxel::voxel_seq_next!(spots, "hunt.pick");
    #[cfg(feature = "profile")]
    {
        use cubarium_voxel::profile::{Count, add};
        add(Count::HuntScans, 1);
        add(Count::HuntFieldWalked, walked);
        add(Count::HuntFieldInScan, in_scan);
    }
    // Each lineage's cue against its own best square, weighted by its preference.
    let mut best = vec![0.0f64; lineages.len()];
    for sq in squares.values() {
        for (b, &c) in best.iter_mut().zip(&sq.cues) {
            *b = b.max(c);
        }
    }
    let centre = |(kx, kz): (i64, i64)| (((kx as f64) + 0.5) * pm, ((kz as f64) + 0.5) * pm);
    // (square centre, score, distance, the node walked to)
    type Entry = ((f64, f64), f64, f64, Option<usize>);
    let mut open: Vec<Entry> = Vec::new();
    let mut fruitless: Vec<Entry> = Vec::new();
    let mut unreachable = 0u64;
    for (&key, sq) in &squares {
        let (x, z) = centre(key);
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
        let d = (dx * dx + dz * dz).sqrt();
        if d < cfg.patch_min_hop_m {
            continue;
        }
        let mut score: f64 = sq
            .cues
            .iter()
            .zip(&best)
            .zip(&weight)
            .map(|((&c, &b), &w)| if b > 0.0 { w * c / b } else { 0.0 })
            .sum();
        if !(score > 0.0) {
            continue;
        }
        if route.is_some() && sq.node.is_none() {
            unreachable += 1;
            continue;
        }
        // BONDS-BATCH3: the place it would walk to (the node, on its route; else the square).
        if keep_off.is_some() {
            let place = match (sq.node, &route) {
                (Some((_, j)), Some(r)) => r.graph.centre(j),
                _ => (x.rem_euclid(ring.x_m), z),
            };
            if crate::pack::foreign_at(&lay, &a, place, view) {
                continue;
            }
        }
        let productive = a.hunt.is_productive(&cfg, x, z, tick, ring);
        if productive {
            score *= 1.0 + cfg.success_boost.max(0.0);
        }
        let entry = ((x, z), score, d, sq.node.map(|n| n.1));
        if !productive && a.hunt.is_fruitless(&cfg, x, z, tick, ring) {
            fruitless.push(entry);
        } else {
            open.push(entry);
        }
    }
    fauna.defer(move |f| f.ledger_mut().hunt_unreachable_squares += unreachable);
    // Every square remembered fruitless: the memory gives way rather than strand it.
    let pool = if open.is_empty() { &mut fruitless } else { &mut open };
    // A stable order, so a draw picks the same square for the same world.
    pool.sort_by(|p, q| p.0.0.total_cmp(&q.0.0).then(p.0.1.total_cmp(&q.0.1)));
    let explore = draw(DOMAIN_EXPLORE, a.id, tick, 0) < cfg.patrol_explore;
    let pick = if pool.is_empty() {
        None
    } else if explore {
        let k = ((draw(DOMAIN_EXPLORE, a.id, tick, 1) * pool.len() as f64) as usize).min(pool.len() - 1);
        Some(pool[k])
    } else {
        pool.iter().copied().max_by(|p, q| p.1.total_cmp(&q.1).then(q.2.total_cmp(&p.2)))
    };
    let face_of = |r: &Route, j: usize| {
        let f = r.graph.faces[j];
        (f.x, f.y, f.z)
    };
    match pick {
        Some(p) => {
            if explore {
                fauna.defer(|f| f.ledger_mut().hunt_explored += 1);
            } else {
                fauna.defer(|f| f.ledger_mut().hunt_chosen += 1);
            }
            match (p.3, &route) {
                (Some(j), Some(r)) => {
                    fauna.me_mut(i).hunt.patch_face = Some(face_of(r, j));
                    r.graph.centre(j)
                }
                _ => {
                    fauna.me_mut(i).hunt.patch_face = None;
                    (p.0.0.rem_euclid(ring.x_m), p.0.1)
                }
            }
        }
        None => {
            // No food in reach: walk off in a drawn direction — on its route, a drawn node of
            // the field at least the minimum hop away.
            fauna.defer(|f| f.ledger_mut().hunt_explored += 1);
            if let Some(r) = &route {
                let mut far: Vec<usize> = r
                    .field
                    .keys()
                    .copied()
                    .filter(|&j| {
                        let (x, z) = r.graph.centre(j);
                        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
                        let d = (dx * dx + dz * dz).sqrt();
                        d >= cfg.patch_min_hop_m && d <= scan.max(cfg.patch_min_hop_m)
                    })
                    .collect();
                // BONDS-BATCH3: none on foreign ground (read only for the nodes in the hop band).
                if keep_off.is_some() {
                    let lay = fauna.layer();
                    far.retain(|&j| !crate::pack::foreign_at(&lay, &a, r.graph.centre(j), view));
                }
                if !far.is_empty() {
                    // PATH-S0: in key order, not index order (the same order today).
                    far.sort_unstable_by_key(|&j| r.graph.node_key(j));
                    let k = ((draw(DOMAIN_EXPLORE, a.id, tick, 2) * far.len() as f64) as usize).min(far.len() - 1);
                    fauna.me_mut(i).hunt.patch_face = Some(face_of(r, far[k]));
                    return r.graph.centre(far[k]);
                }
            }
            fauna.me_mut(i).hunt.patch_face = None;
            let angle = draw(DOMAIN_EXPLORE, a.id, tick, 2) * std::f64::consts::TAU;
            let r = 0.5 * scan.max(cfg.patch_min_hop_m);
            let depth_m = f64::from(view.config.depth) * v;
            let drawn = (
                (a.pose.x + r * angle.sin()).rem_euclid(ring.x_m),
                if view.config.topology.wraps_z() { ring.canon(a.pose.x, a.pose.z + r * angle.cos()).unwrap().1 } else { (a.pose.z + r * angle.cos()).clamp(0.5 * v, (depth_m - 0.5 * v).max(0.5 * v)) },
            );
            // BONDS-BATCH3 (OPEN: how a hound with every place foreign "rests"): nothing but
            // foreign ground in reach, it goes home and waits at its den (the patrol's wait),
            // choosing again when the wait runs out.
            match keep_off {
                Some(den) if crate::pack::foreign_at(&fauna.layer(), &a, drawn, view) => {
                    fauna.me_mut(i).hunt.patch_face = Some((den.x, den.y, den.z));
                    ((f64::from(den.x) + 0.5) * v, (f64::from(den.z) + 0.5) * v)
                }
                _ => drawn,
            }
        }
    }
}

// ------------------------------------------------------------------ routes (HUNTER-MEAL)

/// A hunter's place on its lineage's walking route graph ([`HuntConfig::reachable_only`]):
/// the graph, the route field from its node out to the steps it walks before it gives a walk
/// up, and how near a node must be to a food face for its mouth to take it.
pub(crate) struct Route {
    pub graph: Arc<RouteGraph>,
    pub field: FxHashMap<usize, u32>,
    pub food_r: u32,
}

impl Route {
    /// The node a body takes `site` from (within its mouth's reach of the face) if it is
    /// on the field, and its route distance.
    pub fn reach(&self, site: Site, v: f64) -> Option<(usize, u32)> {
        let centre = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
        let j = self.graph.node_near(site, centre, self.food_r)?;
        self.field.get(&j).map(|&d| (j, d))
    }
}

/// The route steps (one voxel each) a hunter walks before it gives a walk up:
/// `cruise × patrol_give_up_s / voxel`.
fn reach_steps(fauna: &(impl crate::live::AsSee + ?Sized), founder: Founder, v: f64) -> u32 {
    let fauna = &fauna.see();
    let m = fauna.config.manifest(founder).cruise_m_per_s * fauna.config.hunt.patrol_give_up_s;
    if m.is_finite() && m > 0.0 && v > 0.0 { (m / v).floor().min(f64::from(u32::MAX)) as u32 } else { 0 }
}

/// The hunter at `i` on its walking route graph, `None` when [`HuntConfig::reachable_only`]
/// is off or it stands off the graph (the graph is the adult disc's; a juvenile in a gap
/// may be off it): the callers then take main's rule.
pub(crate) fn route_from<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>) -> Option<Route> {
    route_start(fauna, i, view).map(RouteStart::route)
}

/// [`route_from`] up to its route field: the graph refresh ([`Fauna::routes`], whose
/// rebuild clock must tick exactly as `route_from`'s does) and the start node, with the
/// breadth-first field left for [`RouteStart::route`], so a caller that may not use the
/// route (`flower_ambush`'s wait beside a flower) skips the field.
struct RouteStart {
    graph: Arc<RouteGraph>,
    from: usize,
    steps: u32,
    food_r: u32,
}

impl RouteStart {
    /// The node a body takes `site` from (within its mouth's reach of the face), as
    /// [`Route::reach`] finds it, without its distance.
    fn node_for(&self, site: Site, v: f64) -> Option<usize> {
        let centre = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
        self.graph.node_near(site, centre, self.food_r)
    }

    fn route(self) -> Route {
        let field = self.graph.distances(self.from, self.steps);
        Route { graph: self.graph, field, food_r: self.food_r }
    }
}

/// **A breadth-first route field grown on demand** (TICK-TAIL-2): [`RouteGraph::distances`]'s
/// search from one node out to `max_steps`, in its order (a node found gets its parent's
/// distance plus one; a node at `max_steps` is not expanded), run only until the nodes asked
/// for are found. BFS finds each node at its final distance, so what it holds is what the
/// whole field holds for every node it has found, and a node it never finds before the search
/// runs dry is outside the whole field too.
struct Breadth {
    /// The found nodes' distances plus one, by node (0: not found).
    dist: Vec<u32>,
    queue: Vec<u32>,
    head: usize,
    max_steps: u32,
    /// The walkable component of the start node: no route step leaves it.
    home: crate::encounter::ComponentId,
}

impl Breadth {
    fn new(graph: &RouteGraph, from: usize, max_steps: u32) -> Breadth {
        let mut dist = vec![0u32; graph.faces.len()];
        dist[from] = 1;
        Breadth { dist, queue: vec![from as u32], head: 0, max_steps, home: graph.components[from] }
    }

    /// The distance of node `j` in steps, if found.
    fn get(&self, j: usize) -> Option<u32> {
        self.dist.get(j).and_then(|&d| d.checked_sub(1))
    }

    /// **The node of `cands` the pick takes** (each `(d, node)`): the least by `(d, its route
    /// distance, its key)` among those the whole field out to `max_steps` holds, `None` with
    /// none. The search grows only until that is settled.
    ///
    /// SLOW-DECIDERS: it grew until every listed node was found or the search ran dry, so one
    /// node the walk could not reach (up a stand beside a flower, behind a wall from a prey)
    /// grew the whole field out to the walk's steps every decision (World 5: about 90,000 nodes
    /// for one lanternjaw's flower ambush, 8-14 ms). Now it stops at the first level where
    /// the pick cannot change: about to take a node at distance `k`, every node within `k`
    /// is found at its final distance, so with the best found at `k` or less and no node it
    /// has not found nearer by `d` (one found later is farther by route, so it loses on equal
    /// `d`), no later node beats it. A node of another walkable component (or a masked node)
    /// is never found, so it is never waited for. Whether a node found is a candidate is a
    /// search of them sorted (it was a pass over them per node found).
    fn nearest(&mut self, graph: &RouteGraph, cands: &[(f64, usize)]) -> Option<usize> {
        type Best = (f64, u32, u64, usize);
        let better = |x: &Best, y: &Best| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)).is_lt();
        let findable = |j: usize| graph.components[j] == self.home;
        let mut best: Option<Best> = None;
        for &(d, j) in cands {
            if let Some(fd) = self.get(j) {
                let c = (d, fd, graph.node_key(j), j);
                if best.is_none_or(|b| better(&c, &b)) {
                    best = Some(c);
                }
            }
        }
        // The candidates still to find that could beat the best, `(node, d)` sorted by node.
        let mut want: Vec<(usize, f64)> = cands.iter().filter(|&&(_, j)| self.get(j).is_none() && findable(j)).map(|&(d, j)| (j, d)).collect();
        want.sort_unstable_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)));
        let ahead = |best: &Option<Best>, this: &Breadth| want.iter().filter(|&&(j, d)| this.get(j).is_none() && best.is_none_or(|b| d.total_cmp(&b.0).is_lt())).count();
        let mut left = ahead(&best, self);
        while let Some(&i) = self.queue.get(self.head) {
            let i = i as usize;
            let d = self.dist[i] - 1;
            if left == 0 && best.is_none_or(|b| b.1 <= d) {
                break;
            }
            self.head += 1;
            if d >= self.max_steps {
                continue;
            }
            for j in graph.row(i) {
                if self.dist[j] == 0 {
                    self.dist[j] = d + 2;
                    self.queue.push(j as u32);
                    let at = want.partition_point(|w| w.0 < j);
                    let mut moved = false;
                    for &(_, dj) in want[at..].iter().take_while(|w| w.0 == j) {
                        let c = (dj, d + 1, graph.node_key(j), j);
                        if best.is_none_or(|b| better(&c, &b)) {
                            best = Some(c);
                            moved = true;
                        }
                    }
                    if moved {
                        left = ahead(&best, self);
                    }
                }
            }
        }
        best.map(|b| b.3)
    }
}

/// **What a flower ambush's proof that a flower has no node in reach holds on** (JAW-CACHE):
/// the route graph (the `Arc` itself, held, so its address is never another graph's), the
/// start node, the steps the walk takes, and the rule the candidate nodes are read by
/// (`flower_ambush_m` and the bellwing's light reach, as bits). [`Breadth::nearest`]'s answer
/// is a function of these, the candidates, and so of the flower's place ([`FlowerAt`]).
#[derive(Clone)]
pub(crate) struct AmbushKey {
    graph: Arc<RouteGraph>,
    from: usize,
    steps: u32,
    radius: u64,
    light: u64,
}

impl AmbushKey {
    fn new(graph: &Arc<RouteGraph>, from: usize, steps: u32, radius_m: f64, light_m: f64) -> AmbushKey {
        AmbushKey { graph: graph.clone(), from, steps, radius: radius_m.to_bits(), light: light_m.to_bits() }
    }

    fn same(&self, o: &AmbushKey) -> bool {
        Arc::ptr_eq(&self.graph, &o.graph) && (self.from, self.steps, self.radius, self.light) == (o.from, o.steps, o.radius, o.light)
    }
}

/// A flower as the ambush reads it: its `x`, `z` and height, as bits.
pub(crate) type FlowerAt = [u64; 3];

fn flower_at(b: &crate::light::Beacon) -> FlowerAt {
    [b.x.to_bits(), b.z.to_bits(), b.y_m.to_bits()]
}

/// The flowers a hunter's memory holds at most ([`AmbushMemo`]); the oldest goes first. A
/// cost bound, not a knob: a flower forgotten is only proved again.
pub(crate) const AMBUSH_MEMO_SLOTS: usize = 8;

/// **A hunter's memory of the flowers it cannot walk to** (JAW-CACHE, the body's own session
/// side entry `ambush_memo`, not saved): the flowers whose every candidate node a whole
/// route field out to the walk's steps proved out of reach, under one [`AmbushKey`]. It is
/// read only under that key, so a remembered flower is one a fresh proof finds none for; a
/// new key drops it. On World 5 one lanternjaw proved the same flower out of reach from the
/// same node on the same graph nearly every decision, each proof the whole field
/// (95,000 nodes, 8 ms).
#[derive(Clone)]
pub(crate) struct AmbushMemo {
    key: AmbushKey,
    dead: Vec<FlowerAt>,
}

impl AmbushMemo {
    /// Whether it holds `flower` out of reach under `key`.
    fn knows(&self, key: &AmbushKey, flower: FlowerAt) -> bool {
        self.key.same(key) && self.dead.contains(&flower)
    }

    /// `memo` with `flower` out of reach under `key`: its flowers kept under the same key
    /// (the oldest dropped past [`AMBUSH_MEMO_SLOTS`]), none under another.
    fn with(memo: Option<&AmbushMemo>, key: &AmbushKey, flower: FlowerAt) -> AmbushMemo {
        let mut dead = memo.filter(|m| m.key.same(key)).map_or_else(Vec::new, |m| m.dead.clone());
        dead.retain(|&f| f != flower);
        if dead.len() >= AMBUSH_MEMO_SLOTS {
            dead.drain(..=dead.len() - AMBUSH_MEMO_SLOTS);
        }
        dead.push(flower);
        AmbushMemo { key: key.clone(), dead }
    }
}

/// The graph by its version and size, not its address (the side state's agreement check and
/// the tests that set two runs side by side read `Debug`), nor its whole content.
impl std::fmt::Debug for AmbushMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let k = &self.key;
        f.debug_struct("AmbushMemo")
            .field("graph", &(k.graph.stamp.as_ref().map(|s| s.version), k.graph.faces.len()))
            .field("from", &k.from)
            .field("steps", &k.steps)
            .field("radius", &k.radius)
            .field("light", &k.light)
            .field("dead", &self.dead)
            .finish()
    }
}

impl cubarium_voxel::memory::HeapBytes for AmbushMemo {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        r.vec(&cubarium_voxel::memory::child(p, "dead"), &self.dead);
    }
}

/// The answers a [`RouteMemo`] holds of each kind at most; the oldest goes first. A cost
/// bound, not a knob: an answer forgotten is only searched again.
pub(crate) const ROUTE_MEMO_SLOTS: usize = 8;

/// **A hunter's memory of its route searches from where it stands** (PATROL-SPREAD, the
/// body's own session side entry `route_memo`, not saved): the answers of the breadth-first
/// searches its flower ambush ([`Breadth::nearest`]) and its meal step
/// ([`RouteGraph::distances_of`]) made from one start: the route graph (the `Arc` itself,
/// held, so its address is never another graph's), the start node and the steps the walk
/// takes. Each answer is a function of these and of what was asked, so one read back under
/// the same start is the answer a fresh search finds; a new start drops them all. A hunter
/// that stands still (waiting, or held at a wall) asked the same question every decision,
/// and one whose answer lay past the walk's steps searched the whole field out to them each
/// time (world 6: 115,000 nodes, 5-10 ms, for one lanternjaw's flower; day 12: 250,000 nodes'
/// graph, 4-15 ms, for one lanternjaw's carcass out of reach).
#[derive(Clone)]
pub(crate) struct RouteMemo {
    graph: Arc<RouteGraph>,
    from: usize,
    steps: u32,
    /// A flower ambush's pick: (`flower_ambush_m` and the light reach as bits, the flower)
    /// to the node [`Breadth::nearest`] took, if any.
    picks: Vec<([u64; 2], FlowerAt, Option<usize>)>,
    /// A meal step's search: the listed nodes to their distances.
    meals: Vec<(Vec<usize>, Vec<Option<u32>>)>,
}

impl RouteMemo {
    fn holds(&self, r: &RouteStart) -> bool {
        Arc::ptr_eq(&self.graph, &r.graph) && self.from == r.from && self.steps == r.steps
    }

    /// The ambush node remembered for `flower` under rule `rule` from start `r`; `None` when
    /// not remembered (`Some(None)`: remembered with no node in reach).
    fn pick(memo: Option<&RouteMemo>, r: &RouteStart, rule: [u64; 2], flower: FlowerAt) -> Option<Option<usize>> {
        #[cfg(test)]
        if route_memo_switch::OFF.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let m = memo.filter(|m| m.holds(r))?;
        let got = m.picks.iter().find(|p| p.0 == rule && p.1 == flower).map(|p| p.2);
        #[cfg(test)]
        if let Some(j) = got {
            route_memo_switch::read(if j.is_some() { route_memo_switch::PICK_NODE } else { route_memo_switch::PICK_NONE });
        }
        got
    }

    /// The distances remembered for `nodes` from start `r`.
    fn meal(memo: Option<&RouteMemo>, r: &RouteStart, nodes: &[usize]) -> Option<Vec<Option<u32>>> {
        #[cfg(test)]
        if route_memo_switch::OFF.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let m = memo.filter(|m| m.holds(r))?;
        let got = m.meals.iter().find(|e| e.0 == nodes).map(|e| e.1.clone());
        #[cfg(test)]
        if got.is_some() {
            route_memo_switch::read(route_memo_switch::MEAL);
        }
        got
    }

    /// `memo` kept under start `r` (a fresh one under another), to take `add`.
    fn under(memo: Option<&RouteMemo>, r: &RouteStart, add: impl FnOnce(&mut RouteMemo)) -> RouteMemo {
        let mut m = match memo.filter(|m| m.holds(r)) {
            Some(m) => m.clone(),
            None => RouteMemo { graph: r.graph.clone(), from: r.from, steps: r.steps, picks: Vec::new(), meals: Vec::new() },
        };
        add(&mut m);
        m
    }

    fn with_pick(memo: Option<&RouteMemo>, r: &RouteStart, rule: [u64; 2], flower: FlowerAt, node: Option<usize>) -> RouteMemo {
        RouteMemo::under(memo, r, |m| {
            m.picks.retain(|p| !(p.0 == rule && p.1 == flower));
            if m.picks.len() >= ROUTE_MEMO_SLOTS {
                m.picks.drain(..=m.picks.len() - ROUTE_MEMO_SLOTS);
            }
            m.picks.push((rule, flower, node));
        })
    }

    fn with_meal(memo: Option<&RouteMemo>, r: &RouteStart, nodes: Vec<usize>, found: Vec<Option<u32>>) -> RouteMemo {
        RouteMemo::under(memo, r, |m| {
            m.meals.retain(|e| e.0 != nodes);
            if m.meals.len() >= ROUTE_MEMO_SLOTS {
                m.meals.drain(..=m.meals.len() - ROUTE_MEMO_SLOTS);
            }
            m.meals.push((nodes, found));
        })
    }
}

/// PATROL-SPREAD-TESTS: the test switch that never reads a [`RouteMemo`] (every search runs
/// fresh; the memory is still written), and the count of remembered answers read back, by
/// kind (process-global: one test per process, as nextest runs them).
#[cfg(test)]
pub(crate) mod route_memo_switch {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    pub(crate) static OFF: AtomicBool = AtomicBool::new(false);
    pub(crate) static HITS: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
    /// A flower pick remembered with a node, one remembered with none, a meal search.
    pub(crate) const PICK_NODE: usize = 0;
    pub(crate) const PICK_NONE: usize = 1;
    pub(crate) const MEAL: usize = 2;
    pub(crate) fn read(kind: usize) {
        HITS[kind].fetch_add(1, Ordering::SeqCst);
    }
    pub(crate) fn hits(kind: usize) -> u64 {
        HITS[kind].load(Ordering::SeqCst)
    }
}

/// The graph by its version and size, not its address (as [`AmbushMemo`]'s).
impl std::fmt::Debug for RouteMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteMemo")
            .field("graph", &(self.graph.stamp.as_ref().map(|s| s.version), self.graph.faces.len()))
            .field("from", &self.from)
            .field("steps", &self.steps)
            .field("picks", &self.picks)
            .field("meals", &self.meals)
            .finish()
    }
}

impl cubarium_voxel::memory::HeapBytes for RouteMemo {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        r.vec(&cubarium_voxel::memory::child(p, "picks"), &self.picks);
        r.vec(&cubarium_voxel::memory::child(p, "meals"), &self.meals);
        for (nodes, found) in &self.meals {
            r.vec(&cubarium_voxel::memory::child(p, "meals.nodes"), nodes);
            r.vec(&cubarium_voxel::memory::child(p, "meals.found"), found);
        }
    }
}

/// **The ambush node for one flower** (JAW-CACHE): none at once when `memo` holds the flower
/// out of reach under `key`; else [`Breadth::nearest`] over `cands` on `field` (made on first
/// need, shared by the decision's flowers). With the write to the memory: the flower added
/// when the field found none, the memory dropped when it was under another key, else none.
/// The decision calls [`ambush_pick_or`], this with its search built only when it runs.
#[cfg(test)]
fn ambush_pick(memo: Option<&AmbushMemo>, key: &AmbushKey, flower: FlowerAt, field: &mut Option<Breadth>, cands: &[(f64, usize)]) -> (Option<usize>, Option<Option<AmbushMemo>>) {
    let (j, write, _) = ambush_pick_or(memo, key, flower, None, || field.get_or_insert_with(|| Breadth::new(&key.graph, key.from, key.steps)).nearest(&key.graph, cands));
    (j, write)
}

/// [`ambush_pick`] with `search` for its search, or `known`, that search's answer remembered
/// (PATROL-SPREAD, [`RouteMemo`]); with whether it searched.
fn ambush_pick_or(memo: Option<&AmbushMemo>, key: &AmbushKey, flower: FlowerAt, known: Option<Option<usize>>, search: impl FnOnce() -> Option<usize>) -> (Option<usize>, Option<Option<AmbushMemo>>, bool) {
    if memo.is_some_and(|m| m.knows(key, flower)) {
        return (None, None, false);
    }
    let (j, searched) = match known {
        Some(j) => (j, false),
        None => (search(), true),
    };
    let write = match (j, memo) {
        (None, _) => Some(Some(AmbushMemo::with(memo, key, flower))),
        (Some(_), Some(m)) if !m.key.same(key) => Some(None),
        _ => None,
    };
    (j, write, searched)
}

fn route_start<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>) -> Option<RouteStart> {
    let cfg = fauna.layer().config.hunt;
    if !cfg.reachable_only {
        return None;
    }
    let a = fauna.animal(i);
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    let v = view.config.voxel_m;
    let graph = fauna.routes(view, founder);
    let geometry = phys.body_at(a.body);
    let cols = |m: f64| if m.is_finite() && v > 0.0 { (m / v).ceil().max(0.0) as u32 } else { 0 };
    let own_r = cols(geometry.footprint_radius());
    let food_r = cols(geometry.footprint_radius() + geometry.mouth_reach_m);
    let from = graph.node_near(a.site, (a.pose.x, a.pose.z), own_r)?;
    let steps = reach_steps(&fauna.layer(), founder, v);
    Some(RouteStart { graph, from, steps, food_r })
}

/// Where the hunter at `i` heads on its way to node `goal` at `goal_xy`: straight at it when
/// the line is walkable on the graph, else the next node of its route there.
fn waypoint<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, graph: &Arc<RouteGraph>, from: usize, goal: usize, steps: u32) -> (f64, f64) {
    let a = fauna.animal(i);
    let goal_xy = graph.centre(goal);
    if from == goal || graph.walk_line_to(from, (a.pose.x, a.pose.z), goal_xy, goal) {
        return goal_xy;
    }
    let field = fauna.hunt_path(graph, a.id, goal, steps);
    graph.next_toward(&field, from).map_or(goal_xy, |j| graph.centre(j))
}

/// Whether a mouth of `a` (standing as it is) reaches a **usable carcass**: a dead body of
/// `remains` holding organic matter ([`crate::body::mouth_remains`], REMAINS), not of lineage
/// `left` (its own dead it leaves, [`crate::FounderPhysiology::dead_left`]).
pub(crate) fn mouth_on_carcass(remains: &[crate::Remains], view: &VoxelView<'_>, a: &crate::Animal, geometry: &crate::Body, left: Option<crate::Founder>) -> bool {
    !remains.is_empty() && crate::body::mouth_remains(remains, view, &crate::body::mouth_columns(view, &a.pose, geometry), a.site.y, left).is_some()
}

/// **The meal step** (HUNTER-MEAL, [`HuntConfig::meal_first`]) for the hungry hunter at `i`
/// that eats carrion: with its mouth over a usable carcass, eat (feed held, still); else,
/// with one it can walk to within [`HuntConfig::carcass_scan_m`] (on its route field when
/// [`HuntConfig::reachable_only`], the nearest by route; else the nearest), go to it, feed
/// off so nothing is struck on the way. A walk that has not reached its carcass after
/// [`HuntConfig::patrol_give_up_s`] remembers it fruitless. `None`: no meal to go to.
/// **Body `i` holds still at a carcass meal** ([`meal_step`]'s eating case, without its
/// bookkeeping): it wants food and eats carrion, its mouth is on a carcass from where it
/// stands (not above it on a perch, not up a stem), and nothing else holds it. ECO-INT:
/// such a body has food, so the tree check does not run for it and its stillness is not a
/// pressed walk (the wide-world churn: seedporters eating a carcass beside the founding grove
/// ran the check, the meal held them still, and the pressed-walk rule shunned every host in
/// turn).
pub(crate) fn eating_carrion_here(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>) -> bool {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let Some(founder) = a.founder else { return false };
    let phys = fauna.config.founder(founder);
    // The meal comes through the catch (`catch_step`), so only a catching body has one.
    if !fauna.config.hunt.meal_first
        || !phys.catch_bellwings
        || !a.eating
        || a.attached.is_some()
        || a.strike.is_some()
        || phys.active_hunter().is_none()
        || !phys.diet.foods().any(|f| f == Food::Carrion)
        || a.mobility.mode == crate::MobilityMode::Climb
    {
        return false;
    }
    let v = view.config.voxel_m;
    let geometry = phys.body_at(a.body);
    let above_meal = a.mobility.mode == crate::MobilityMode::Perched && a.pose.y_m > crate::surface_m(a.site.y, v) + geometry.mouth_ceiling_m;
    !above_meal && mouth_on_carcass(&fauna.remains, view, a, &geometry, phys.dead_left(founder))
}

/// **Body `i` stands with its mouth on the meat** (BONDS-RIVAL-MEAT2: the meeting's
/// `resolve_meat`, Wrysk 2026-12-06: "1, mouth on the meat adds resolve"): it eats carrion and
/// a usable carcass ([`mouth_on_carcass`]'s, not of the lineage it leaves) lies under its mouth
/// from where it stands when it faces that carcass. Where it stands, not what it does: it keeps
/// it while it turns in place (a meeting's display turns it to face its rival), whether or not
/// it is eating or striking now; it loses it when it steps away. Not up a stem, not riding a
/// body, not perched above the meal. Reads its own body and the remains.
pub(crate) fn mouth_at_meat(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>) -> bool {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let Some(founder) = a.founder else { return false };
    let phys = fauna.config.founder(founder);
    if fauna.remains.is_empty() || a.attached.is_some() || a.mobility.mode == crate::MobilityMode::Climb || !phys.diet.foods().any(|f| f == Food::Carrion) {
        return false;
    }
    let v = view.config.voxel_m;
    let geometry = phys.body_at(a.body);
    if a.mobility.mode == crate::MobilityMode::Perched && a.pose.y_m > crate::surface_m(a.site.y, v) + geometry.mouth_ceiling_m {
        return false;
    }
    let left = phys.dead_left(founder);
    let ring = view.config.wrap_m();
    let width = i64::from(view.config.width);
    fauna.remains.iter().filter(|r| r.edible() && !r.left_by(left)).any(|r| {
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (r.pose.x, r.pose.z));
        let mut pose = a.pose;
        if dx * dx + dz * dz > 1e-18 {
            pose.heading_rad = dx.atan2(dz);
        }
        crate::body::mouth_reaches(r, width, &crate::body::mouth_columns(view, &pose, &geometry), a.site.y)
    })
}

pub(crate) fn meal_step<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>) -> Option<Actions> {
    meal_step_among(fauna, i, view, None)
}

/// [`meal_step`] to one carcass, the dead body `remains` (the Veilhound pack's feast), at any
/// distance: the same walk — on the route field when [`HuntConfig::reachable_only`], given up
/// and remembered fruitless after [`HuntConfig::patrol_give_up_s`]. `None`: it is gone, not on
/// the hunter's route field, or remembered fruitless, or the meal step does not apply.
pub(crate) fn meal_step_to<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, remains: u64) -> Option<Actions> {
    meal_step_among(fauna, i, view, Some(remains))
}

fn meal_step_among<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, only: Option<u64>) -> Option<Actions> {
    let a = fauna.animal(i);
    let cfg = {
        let layer = fauna.layer();
        crate::temperament::Dials::of(&layer.config, &a).hunt(&layer.config.hunt)
    };
    if !cfg.meal_first || !a.eating || a.attached.is_some() || a.strike.is_some() {
        return None;
    }
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    phys.active_hunter()?;
    if !phys.diet.foods().any(|f| f == Food::Carrion) {
        return None;
    }
    let tick = fauna.layer().tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let geometry = phys.body_at(a.body);
    let left = phys.dead_left(founder);
    let mut m = a.hunt;
    let above_meal = a.mobility.mode == crate::MobilityMode::Perched
        && a.pose.y_m > crate::surface_m(a.site.y, v) + geometry.mouth_ceiling_m;
    // TRAPS: up a stem or a vine (`Climb`) its feeding takes only fruit, so a carcass at the
    // foot is no meal from there, however near its mouth (seedporters walked into a stem on
    // the way to a carcass at its base and held still on it "eating" for an hour, starving).
    // It climbs down to the carcass first.
    let on_stem = a.mobility.mode == crate::MobilityMode::Climb;
    let get_down = |fauna: &mut L| {
        fauna.me_mut(i).mobility.falling = true;
        Actions { forward: 0.0, turn: 0.0, feed: 0.0 }
    };
    // A meal aimed at one body (`only`) eats that body: another lying where it lay (its
    // replacement, a bystander) is no meal of it.
    let at_mouth = !above_meal && {
        let list = &fauna.layer().core().remains;
        match only {
            Some(id) => crate::remains::find(list, id).is_some_and(|r| {
                r.edible() && !r.left_by(left) && crate::body::mouth_reaches(r, i64::from(view.config.width), &crate::body::mouth_columns(view, &a.pose, &geometry), a.site.y)
            }),
            None => mouth_on_carcass(list, view, &a, &geometry, left),
        }
    };
    if at_mouth {
        if on_stem {
            return Some(get_down(fauna));
        }
        m.mode = HuntMode::Meal;
        m.samples = 0;
        fauna.me_mut(i).hunt = m;
        fauna.defer(|f| f.ledger_mut().hunt_meal_eat_samples += 1);
        return Some(Actions { forward: 0.0, turn: 0.0, feed: 1.0 });
    }
    let scan = cfg.carcass_scan_m.max(0.0);
    let centre = |s: Site| ((f64::from(s.x) + 0.5) * v, (f64::from(s.z) + 0.5) * v);
    // SENSES-CORE: the carcasses it knows of are its record's (the carcass scan); each walked
    // to at the face its body lies on now (REMAINS).
    let ids: Vec<u64> = match only {
        Some(id) => vec![id],
        None => {
            let want = crate::perception::Want { carcasses: true, ..Default::default() };
            crate::perception::refresh(fauna, i, view, None, want);
            fauna.percept_now(a.id).map(|p| p.carcass_ids().collect()).unwrap_or_default()
        }
    };
    let sites: Vec<Site> = {
        let layer = fauna.layer();
        let list = &layer.core().remains;
        ids.iter().filter_map(|&id| crate::remains::find(list, id).filter(|r| r.edible() && !r.left_by(left)).map(|r| r.site)).collect()
    };
    let near: Vec<(Site, f64)> = sites
        .iter()
        .filter_map(|&s| {
            let (x, z) = centre(s);
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
            let d = (dx * dx + dz * dz).sqrt();
            // BONDS-MEAT: only the meal's own give-up gives a carcass up; a patrol's empty
            // patch or a spent carrion trail there said nothing of the carcass lying there now.
            ((only.is_some() || d <= scan) && !a.hunt.is_meal_fruitless(&cfg, x, z, tick, ring)).then_some((s, d))
        })
        .collect();
    if on_stem {
        return (!near.is_empty()).then(|| get_down(fauna));
    }
    if above_meal {
        // The catch fell to a support face. Descend to the nearest carcass it knows
        // through the same perception scan; a crown cannot eat through empty air.
        return near.iter().min_by(|x, y| x.1.total_cmp(&y.1)).map(|(site, _)| {
            let (x, z) = centre(*site);
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
            head(a.pose.heading_rad, dx.atan2(dz), fauna.layer().config.teachers.stalk, 0.0)
        });
    }
    let leave = |fauna: &mut L, mut m: HuntMemory| {
        if m.mode == HuntMode::Meal {
            m.mode = HuntMode::Idle;
            m.samples = 0;
        }
        fauna.me_mut(i).hunt = m;
    };
    if near.is_empty() {
        leave(fauna, m);
        return None;
    }
    // The carcass to go to, and the point to head for. HOUND-COST: the route distances of
    // the carcasses' nodes alone ([`RouteGraph::distances_of`]), not the whole field out to
    // the walk's steps, which it searched and dropped every decision.
    let route = route_start(fauna, i, view);
    let (site, go) = match &route {
        Some(r) => {
            let picks: Vec<(Site, usize)> = near.iter().filter_map(|&(s, _)| r.node_for(s, v).map(|j| (s, j))).collect();
            let nodes: Vec<usize> = picks.iter().map(|p| p.1).collect();
            // PATROL-SPREAD: the answer of the last such search from this start, if it made one.
            let found = match RouteMemo::meal(fauna.route_memo(a.id), r, &nodes) {
                Some(found) => {
                    debug_assert_eq!(found, r.graph.distances_of(r.from, r.steps, &nodes), "PATROL-SPREAD: a remembered meal search differs from a fresh one");
                    found
                }
                None => {
                    let found = r.graph.distances_of(r.from, r.steps, &nodes);
                    let m = RouteMemo::with_meal(fauna.route_memo(a.id), r, nodes, found.clone());
                    fauna.set_route_memo(a.id, Some(m));
                    found
                }
            };
            let best = picks
                .iter()
                .zip(found)
                .filter_map(|(&(s, j), d)| d.map(|d| (d, s, j)))
                .min_by(|p, q| p.0.cmp(&q.0).then(p.1.cmp(&q.1)));
            let Some((_, s, j)) = best else {
                leave(fauna, m);
                return None;
            };
            let go = waypoint(fauna, i, &r.graph, r.from, j, r.steps);
            (s, go)
        }
        None => {
            let (s, _) = near
                .iter()
                .copied()
                .min_by(|p, q| p.1.total_cmp(&q.1).then(p.0.cmp(&q.0)))
                .expect("not empty");
            (s, centre(s))
        }
    };
    let cadence_s = fauna.layer().config.manifest(founder).controller_period_s;
    if m.mode == HuntMode::Meal {
        m.samples += 1;
        if m.samples >= samples_for(cfg.patrol_give_up_s, cadence_s) {
            let (x, z) = centre(site);
            m.remember_meal_fruitless(x, z, tick + cubarium_voxel::ticks_at_least_one(cfg.fruitless_memory_s));
            fauna.defer(|f| f.ledger_mut().hunt_fruitless += 1);
            m.mode = HuntMode::Idle;
            m.samples = 0;
            fauna.me_mut(i).hunt = m;
            return None;
        }
    } else {
        m.mode = HuntMode::Meal;
        m.samples = 0;
        m.escape = 0;
    }
    // Walking: the teachers' escape from a refused motor, else toward the carcass.
    let t = fauna.layer().config.teachers;
    let fb = a.founder_state.feedback;
    let refused = fb.attempted_equivalent > 0.0 && fb.delivered_equivalent / fb.attempted_equivalent < t.motor_refused;
    if refused && m.escape == 0 {
        m.escape = t.escape_samples.max(1);
    }
    let act = if m.escape > 0 {
        m.escape -= 1;
        let side = if draw(DOMAIN_ESCAPE, a.id, tick / u64::from(t.escape_samples.max(1)), 1) < 0.5 { -1.0 } else { 1.0 };
        Actions { forward: t.escape_creep, turn: side, feed: 0.0 }
    } else {
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (go.0, go.1));
        // GAIT, the arrival: no faster than covers what is left to the carcass's column (a
        // voxel at least) in one controller interval, so a fast walker does not overshoot it
        // and circle (the Veilhound at 1.4 m/s did, on a carcass a step up).
        let (cx, cz) = centre(site);
        let (ex, ez) = ring.delta((a.pose.x, a.pose.z), (cx, cz));
        let interval_m = fauna.layer().config.manifest(founder).cruise_m_per_s * founder.manifest().cadence_ticks() as f64 * cubarium_voxel::DT;
        let left = (ex * ex + ez * ez).sqrt().max(v);
        let forward = if interval_m > 0.0 { (left / interval_m).min(1.0) } else { 1.0 };
        head(a.pose.heading_rad, dx.atan2(dz), forward, 0.0)
    };
    fauna.me_mut(i).hunt = m;
    fauna.defer(|f| f.ledger_mut().hunt_meal_walk_samples += 1);
    Some(act)
}

/// The point a travelling patroller heads for on its way to [`HuntMemory::patch_face`]
/// ([`waypoint`]); `None` off the route rule, off the graph, or with no face (straight at
/// the patch, main's rule).
fn travel_point<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>) -> Option<(f64, f64)> {
    let cfg = fauna.layer().config.hunt;
    if !cfg.reachable_only {
        return None;
    }
    let a = fauna.animal(i);
    let (x, y, z) = a.hunt.patch_face?;
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    let v = view.config.voxel_m;
    let graph = fauna.routes(view, founder);
    let goal = graph.face(Site { x, y, z })?;
    let own_r = (phys.body_at(a.body).footprint_radius() / v).ceil().max(0.0) as u32;
    let from = graph.node_near(a.site, (a.pose.x, a.pose.z), own_r)?;
    let steps = reach_steps(&fauna.layer(), founder, v);
    Some(waypoint(fauna, i, &graph, from, goal, steps))
}

/// Controller samples in `s` seconds at `cadence_s` a sample, at least one.
fn samples_for(s: f64, cadence_s: f64) -> u32 {
    if cadence_s > 0.0 && s.is_finite() { (s / cadence_s).ceil().clamp(1.0, f64::from(u32::MAX)) as u32 } else { 1 }
}

/// A kill by `striker` of a prey that stood at `(x, z)` (HUNTER-MEAL): the place is
/// remembered productive in the striker's memory for [`HuntConfig::success_memory_s`].
pub(crate) fn remember_kill(fauna: &mut crate::live::Cx<'_>, striker: u64, x: f64, z: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) {
    let ring = ring.into();
    let cfg = fauna.config.hunt;
    if !(cfg.success_memory_s > 0.0) {
        return;
    }
    let tick = fauna.tick;
    let until = tick + cubarium_voxel::ticks_at_least_one(cfg.success_memory_s);
    if let Ok(j) = fauna.animals.binary_search_by_key(&striker, |a| a.id) {
        fauna.animals[j].hunt.remember_productive(&cfg, x, z, tick, until, ring);
        fauna.ledger_mut().hunt_productive_kills += 1;
    }
}

/// The patrol's answer for the due body at `i` — its held actions and its lure — or
/// `None` to leave its controller's (the patrol off, no hunter table, riding, striking).
///
/// **PATROL-FROZEN**: on either base ([`crate::own::Rules`]), as the seedporter's catch
/// ([`catch_step`]). A lanternjaw's decision in the controller stage's parallel pass runs it
/// on the frozen view: its own body (its [`HuntMemory`]) and percept record are its writes;
/// the ledger's counters, the funnel's count and the route-field stats are claims; the shared
/// caches it reads (its lineage's route graph, this tick's carcass faces, the beacons) are
/// warmed before the pass (`step::controllers::warm`). It took the live layer
/// (`Own::with_live`), which threw every lanternjaw's frozen decision away and decided it
/// again in the serial lane. The Veilhound's pack tactic still calls it on the live layer.
pub(crate) fn steer<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    occupancy: Option<crate::senses::Occ<'_>>,
) -> Option<(Actions, f64)> {
    let a = fauna.animal(i);
    // TEMPERAMENT: the global patrol knobs at its own dials.
    let cfg = {
        let layer = fauna.layer();
        crate::temperament::Dials::of(&layer.config, &a).hunt(&layer.config.hunt)
    };
    if !cfg.patrol {
        return None;
    }
    let founder = a.founder?;
    let phys = *fauna.layer().config.founder(founder);
    let h = phys.active_hunter()?;
    if a.attached.is_some() || a.strike.is_some() {
        return None;
    }
    let tick = fauna.layer().tick;
    let _v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let cadence_s = fauna.layer().config.manifest(founder).controller_period_s;
    let samples_of = |s: f64| -> u32 {
        if cadence_s > 0.0 && s.is_finite() {
            (s / cadence_s).ceil().clamp(1.0, f64::from(u32::MAX)) as u32
        } else {
            1
        }
    };
    let lit = if h.lure_power > 0.0 { 1.0 } else { 0.0 };
    let still = Actions { forward: 0.0, turn: 0.0, feed: 0.0 };
    // LJ-HUNT: waiting in ambush, the jaw is ready — feed held, so the strike capsule takes a
    // size-eligible prey that comes into it ([`HuntConfig::wait_strikes`]).
    let ambush = Actions { feed: if cfg.wait_strikes { 1.0 } else { 0.0 }, ..still };
    // Fed: digest where it stands.
    if !a.eating {
        fauna.me_mut(i).hunt.mode = HuntMode::Idle;
        return Some((still, 0.0));
    }
    // HUNTER-MEAL: a usable carcass at its mouth or one it can walk to comes first.
    if let Some(go) = meal_step(fauna, i, view) {
        return Some((go, 0.0));
    }

    // 1. Senses: the size-eligible prey it sees or feels, and its encounters.
    let pc = fauna.layer().config.predation;
    let (fx, fz) = a.pose.forward();
    let (rx, rz) = (fz, -fx);
    let mut met = [false; Founder::COUNT];
    let mut declined = [false; Founder::COUNT];
    let mut target: Option<(f64, f64, f64)> = None;
    let mut tremor = [0.0f64; 2];
    let reach = cfg.sight_m.max(pc.tremor_radius_m);
    // SENSES-CORE: the prey in its record — by the patrol's own rule while its lineage's
    // table is not live ([`crate::perception::refresh`]); a live lineage's core tracks read
    // through the same reach, sight range and tremor radius.
    crate::perception::refresh(fauna, i, view, occupancy, crate::perception::Want { prey: true, ..Default::default() });
    let tracks: Vec<crate::Track> = fauna
        .percept_now(a.id)
        .map(|p| p.tracks().iter().filter(|t| t.class == crate::perception::class::PREY).copied().collect())
        .unwrap_or_default();
    let mut target_id: Option<u64> = None;
    for t in &tracks {
        let Some(o) = fauna.layer().animal_by_id(t.id).copied() else { continue };
        if !crate::is_prey_of(&fauna.layer().config, &a, &o) {
            continue;
        }
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (t.x, t.z));
        let d = (dx * dx + dz * dz).sqrt();
        if d > reach {
            continue;
        }
        let felt = if t.modes & crate::perception::TREMOR != 0 && d <= pc.tremor_radius_m { t.felt } else { 0.0 };
        let seen = t.modes & crate::perception::SIGHT != 0 && d <= cfg.sight_m && dx * fx + dz * fz >= 0.0;
        if !(seen || felt > 0.0) {
            continue;
        }
        let Some(pf) = o.founder else { continue };
        met[pf.index()] = true;
        if !accepts(&fauna.layer().config, &a, &o, tick) {
            declined[pf.index()] = true;
            continue;
        }
        // VH-BOLD: a Veilhound's patrol engages only prey its tactic's choice could strike.
        if seen && target.is_none_or(|t| d < t.0) && crate::pack::tactics::patrol_engages(fauna, i, view, t) {
            target = Some((d, dx, dz));
            target_id = Some(o.id);
        }
        if felt > 0.0 {
            let side = dx * rx + dz * rz;
            if side > 0.0 {
                tremor[1] += felt;
            } else if side < 0.0 {
                tremor[0] += felt;
            } else {
                tremor[0] += 0.5 * felt;
                tremor[1] += 0.5 * felt;
            }
        }
    }
    fauna.me_mut(i).hunt.meet(&cfg, tick, &met, cadence_s);
    fauna.defer(move |f| {
        for (k, &m) in met.iter().enumerate() {
            if m {
                f.ledger_mut().hunt_encounter_s_by_prey[k] += cadence_s;
            }
            if declined[k] {
                f.ledger_mut().hunt_declined_s_by_prey[k] += cadence_s;
            }
        }
    });

    // 2. Engage: a prey in sight, then prey tremor.
    if let Some((d, dx, dz)) = target {
        let geometry = phys.body_at(a.body);
        let in_reach = (h.jaw_forward_length_fraction + h.strike_reach_length_fraction) * geometry.length_m;
        let forward = if d <= in_reach { 0.0 } else { fauna.layer().config.teachers.stalk };
        let m = &mut fauna.me_mut(i).hunt;
        m.mode = HuntMode::Wait;
        m.patch = (a.pose.x, a.pose.z);
        m.samples = 0;
        fauna.defer(|f| f.ledger_mut().hunt_engaged_samples += 1);
        if let Some(id) = target_id {
            crate::perception::approach(fauna, a.id, id);
        }
        return Some((head(a.pose.heading_rad, dx.atan2(dz), forward, 1.0), lit));
    }
    if tremor[0] + tremor[1] >= cfg.tremor_turn && tremor[0] + tremor[1] > 0.0 {
        let turn = if tremor[0] > tremor[1] { -1.0 } else { 1.0 };
        let m = &mut fauna.me_mut(i).hunt;
        m.mode = HuntMode::Wait;
        m.patch = (a.pose.x, a.pose.z);
        m.samples = 0;
        fauna.defer(|f| f.ledger_mut().hunt_engaged_samples += 1);
        return Some((Actions { forward: 0.0, turn, feed: 1.0 }, lit));
    }

    // MIMIC: the same patrol holds beside flowers by day, after prey and meals win.
    if phys.lure_daylight
        && fauna.layer().night.since_set_h.is_infinite()
        && view.config.day.mode != cubarium_voxel::weather::DayMode::Off
    {
        if let Some(go) = flower_ambush(fauna, i, view) {
            return Some((go, if go.forward == 0.0 { lit } else { 0.0 }));
        }
    }

    // 3. The patrol.
    let forget_at = tick + cubarium_voxel::ticks_at_least_one(cfg.fruitless_memory_s);
    let mut m = fauna.animal(i).hunt;
    if m.mode == HuntMode::Wait {
        m.samples += 1;
        if m.samples < samples_of(cfg.patch_wait_s) {
            fauna.me_mut(i).hunt = m;
            fauna.defer(|f| f.ledger_mut().hunt_wait_samples += 1);
            return Some((ambush, lit));
        }
        // A fruitless wait: remember the patch and choose the next.
        m.remember_fruitless(m.patch.0, m.patch.1, forget_at);
        fauna.defer(|f| f.ledger_mut().hunt_fruitless += 1);
        m.mode = HuntMode::Idle;
    }
    if m.mode == HuntMode::Travel {
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (m.patch.0, m.patch.1));
        let d = (dx * dx + dz * dz).sqrt();
        if d <= cfg.patch_arrive_m {
            m.mode = HuntMode::Wait;
            m.samples = 0;
            fauna.me_mut(i).hunt = m;
            fauna.defer(|f| f.ledger_mut().hunt_wait_samples += 1);
            return Some((ambush, lit));
        }
        m.samples += 1;
        if m.samples >= samples_of(cfg.patrol_give_up_s) {
            m.remember_fruitless(m.patch.0, m.patch.1, forget_at);
            fauna.defer(|f| f.ledger_mut().hunt_fruitless += 1);
            m.mode = HuntMode::Idle;
        }
    }
    if m.mode == HuntMode::Idle {
        fauna.me_mut(i).hunt = m;
        let patch = choose_patch(fauna, i, view, fv, &h);
        m = fauna.animal(i).hunt;
        m.patch = patch;
        m.mode = HuntMode::Travel;
        m.samples = 0;
        m.escape = 0;
    }
    // Walking: the teachers' escape from a refused motor, else straight for the patch.
    let t = fauna.layer().config.teachers;
    let fb = a.founder_state.feedback;
    let refused = fb.attempted_equivalent > 0.0 && fb.delivered_equivalent / fb.attempted_equivalent < t.motor_refused;
    if refused && m.escape == 0 {
        m.escape = t.escape_samples.max(1);
    }
    let act = if m.escape > 0 {
        m.escape -= 1;
        let side = if draw(DOMAIN_ESCAPE, a.id, tick / u64::from(t.escape_samples.max(1)), 0) < 0.5 { -1.0 } else { 1.0 };
        Actions { forward: t.escape_creep, turn: side, feed: 0.0 }
    } else {
        // HUNTER-MEAL: along its route graph where the straight line is not walkable.
        fauna.me_mut(i).hunt = m;
        let go = travel_point(fauna, i, view).unwrap_or(m.patch);
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (go.0, go.1));
        head(a.pose.heading_rad, dx.atan2(dz), 1.0, 0.0)
    };
    fauna.me_mut(i).hunt = m;
    fauna.defer(|f| f.ledger_mut().hunt_travel_samples += 1);
    Some((act, 0.0))
}
/// Choose a reachable flower-side patch instead of a dark detritivore patch by day.
fn flower_ambush<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>) -> Option<Actions> {
    let a = fauna.animal(i);
    let phys = *fauna.layer().config.founder(a.founder?);
    let radius = phys.flower_ambush_m;
    if radius <= 0.0 {
        return None;
    }
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let light_m = fauna.layer().config.founder(Founder::Bellwing).senses.light_m;
    let cue_scan_m = fauna.layer().config.hunt.cue_scan_m;
    let mut flowers: Vec<_> = fauna
        .layer()
        .beacons
        .list()
        .iter()
        .filter(|b| b.kind == crate::light::BeaconKind::Flower)
        .filter_map(|b| {
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (b.x, b.z));
            let d = dx.hypot(dz);
            (d <= cue_scan_m).then_some((d, *b))
        })
        .collect();
    flowers.sort_by(|x, y| {
        x.0.total_cmp(&y.0)
            .then(x.1.x.total_cmp(&y.1.x))
            .then(x.1.z.total_cmp(&y.1.z))
    });
    // The graph refresh and start node now, as `route_from` would; the field only once a
    // flower needs it (the wait beside a flower does not), and then grown only as far as the
    // flowers' nodes need (TICK-TAIL-2, [`Breadth`]: the whole field's distances for every
    // node the pick reads; it was the whole field, 10-22 ms for one lanternjaw on World 5).
    // JAW-CACHE: a flower proved out of reach is remembered under what the proof holds on
    // ([`AmbushMemo`]), and not proved again while that holds.
    let start = route_start(fauna, i, view);
    let key = start.as_ref().map(|r| AmbushKey::new(&r.graph, r.from, r.steps, radius, light_m));
    let mut field: Option<Breadth> = None;
    for (d, b) in flowers {
        if d <= radius && (b.y_m - a.pose.y_m).abs() <= light_m {
            let m = &mut fauna.me_mut(i).hunt;
            m.mode = HuntMode::Wait;
            m.patch = (a.pose.x, a.pose.z);
            m.samples = 0;
            fauna.defer(|f| f.ledger_mut().hunt_wait_samples += 1);
            return Some(Actions {
                forward: 0.0,
                turn: 0.0,
                feed: 1.0,
            });
        }
        let goal = if let (Some(r), Some(key)) = (&start, &key) {
            // The nodes the pick may take: within `radius` of the flower, in its light's reach
            // in height (PATH-S6: read off the columns about it, not the whole field).
            let near = |j: usize| {
                let site = r.graph.faces[j];
                let (x, z) = r.graph.centre(j);
                let (dx, dz) = ring.delta((x, z), (b.x, b.z));
                let d = dx.hypot(dz);
                (d <= radius && (b.y_m - crate::surface_m(site.y, v)).abs() <= light_m).then_some(d)
            };
            // The pick: the node nearest the flower, then nearest by route, then by key.
            // PATROL-SPREAD: the answer of the last such search from this start, if it made one.
            let flower = flower_at(&b);
            let rule = [radius.to_bits(), light_m.to_bits()];
            let known = RouteMemo::pick(fauna.route_memo(a.id), r, rule, flower);
            let search = || {
                let cands: Vec<(f64, usize)> = r.graph.nodes_around((b.x, b.z), radius).filter_map(|j| near(j).map(|d| (d, j))).collect();
                field.get_or_insert_with(|| Breadth::new(&key.graph, key.from, key.steps)).nearest(&key.graph, &cands)
            };
            let (j, write, searched) = ambush_pick_or(fauna.ambush_memo(a.id), key, flower, known, search);
            if let Some(m) = write {
                fauna.set_ambush_memo(a.id, m);
            }
            if searched {
                let m = RouteMemo::with_pick(fauna.route_memo(a.id), r, rule, flower, j);
                fauna.set_route_memo(a.id, Some(m));
            }
            #[cfg(debug_assertions)]
            {
                let whole = r.graph.distances(r.from, r.steps);
                let scan = whole
                    .iter()
                    .filter_map(|(&j, &fd)| near(j).map(|d| (d, fd, r.graph.node_key(j), j)))
                    .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)))
                    .map(|(_, _, _, j)| j);
                debug_assert_eq!(j, scan, "TICK-TAIL-2: the ambush node off the grown field differs from the scan of the whole field");
            }
            j.map(|j| (r.graph.centre(j), Some(j)))
        } else if !fauna.layer().config.hunt.reachable_only && (b.y_m - a.pose.y_m).abs() <= light_m {
            Some(((b.x, b.z), None))
        } else {
            None
        };
        let Some((patch, node)) = goal else { continue };
        let go = match (&start, node) {
            (Some(r), Some(j)) => waypoint(fauna, i, &r.graph, r.from, j, r.steps),
            _ => patch,
        };
        let m = &mut fauna.me_mut(i).hunt;
        m.mode = HuntMode::Travel;
        m.patch = patch;
        m.samples = 0;
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (go.0, go.1));
        fauna.defer(|f| f.ledger_mut().hunt_travel_samples += 1);
        return Some(head(
            a.pose.heading_rad,
            dx.atan2(dz),
            fauna.layer().config.teachers.stalk,
            0.0,
        ));
    }
    None
}

/// A fruit eater takes an insect in reach (a bellwing, or a small lanternjaw juvenile), or
/// makes a bounded detour to sensed low visitors.
///
/// **FAUNA-MAPS stage 1**: on either base ([`crate::own::Rules`]). A body's decision in the
/// controller stage's parallel pass runs it on the frozen view: its own body and percept record
/// are its writes, the ledger's counters and the route-field stats are claims, and the shared
/// caches it reads (the route graph, this tick's carcass faces) are warmed before the pass
/// (`step::controllers::warm`). It took the live layer (`Own::with_live`), which threw every
/// seedporter's frozen decision away and decided it again in the serial lane.
pub(crate) fn catch_step<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
) -> Option<Actions> {
    let a = fauna.animal(i);
    let phys = *fauna.layer().core().config.founder(a.founder?);
    if !phys.catch_bellwings
        || !a.eating
        || a.attached.is_some()
        || a.strike.is_some()
        || a.mobility.climb.is_some()
        || matches!(
            a.mobility.mode,
            crate::MobilityMode::Glide | crate::MobilityMode::Fly
        )
    {
        return None;
    }
    // SP-SHREDDER: fruit is the staple even with a catch at the same mouth.
    if crate::step::glider_fruit_in_reach(view, fv, &a, &phys).is_some() {
        return None;
    }
    if let Some(go) = meal_step(fauna, i, view) {
        return Some(go);
    }
    let h = phys.active_hunter()?;
    let geometry = phys.body_at(a.body);
    // A vine locks heading. The ground/crown catch's turn-in-place answer cannot
    // orient this body, and in Climb it cannot strike at all. Only hold a vine
    // perch to feed when a prey is already in the actual strike capsule.
    // STILL-REST: climbing (a stem as a vine) it neither turns (the climb holds its heading)
    // nor strikes (only a body on its feet or perched does), so the wait below held a hungry
    // seedporter on a stem for good, turning in place against a littershredder beside it.
    if a.mobility.mode == crate::MobilityMode::Climb {
        return None;
    }
    if matches!(a.mobility.mode, crate::MobilityMode::Climb | crate::MobilityMode::Perched)
        && a.mobility.perch.is_some_and(|p| matches!(p.anchor, crate::PerchAnchor::Vine(_)))
    {
        if a.mobility.mode != crate::MobilityMode::Perched { return None; }
        let prey = crate::step::prey_in_capsule(&fauna.layer(), i, view, &geometry, &h)?;
        crate::perception::approach(fauna, a.id, prey);
        return Some(Actions { forward: 0.0, turn: 0.0, feed: 1.0 });
    }
    let target = catch_wait_target(&fauna.layer(), i, view, &geometry, &h);
    let Some((_, dx, dz, id)) = target else {
        return catch_foray(fauna, i, view, fv);
    };
    let m = &mut fauna.me_mut(i).hunt;
    m.mode = HuntMode::Wait;
    m.samples = 0;
    crate::perception::approach(fauna, a.id, id);
    Some(head(a.pose.heading_rad, dx.atan2(dz), 0.0, 1.0))
}

/// **The prey the catch waits for** (its nearest, `(distance, dx, dz, id)`): a prey of its
/// catch's list whose cylinder a turn in place brings into its strike capsule, in the strike
/// band in height (SP-FREEZE2) and, along its heading once it faces the prey, between the
/// capsule's back end (its jaw, less the two bodies' radii) and its tip (plus them).
/// **SP-OSC**: the back bound. It was the reach alone, from the body's centre, so a bellwing
/// perched over its back (in the band, 4 cm from its centre, the jaw 25 cm ahead) held a
/// hungry seedporter still in the wait for ten minutes: no turn ever met it.
fn catch_wait_target(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, geometry: &crate::Body, h: &crate::Hunter) -> Option<(f64, f64, f64, u64)> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let ring = view.config.wrap_m();
    fauna
        .animals
        .iter()
        // Any prey of its catch's list: bellwings, shredders and small lanternjaws.
        .filter(|o| crate::is_prey_of(&fauna.config, a, o))
        .filter_map(|o| {
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
            let d = dx.hypot(dz);
            let pg = crate::body_of(&fauna.config, o)?;
            let radii = geometry.footprint_radius() + pg.footprint_radius();
            let back = h.jaw_forward_length_fraction * geometry.length_m - radii;
            let reach = (h.jaw_forward_length_fraction + h.strike_reach_length_fraction) * geometry.length_m + radii;
            // SP-FREEZE2: only a prey its strike can meet in height. A bellwing sipping in
            // the crown overhead is within reach on the map and never strikable: the wait
            // for it held a hungry body turning in place under the stand for minutes.
            // STILL-REST: and one whose lunge, once faced, reaches it. A bellwing hanging under
            // an overhang past a ledge's lip met every test above, and the lunge, which cannot
            // step off the lip, never did: a hungry seedporter stood faced at it for minutes.
            (back <= d
                && d <= reach
                && crate::step::in_strike_band(view, a, geometry, h, o, &pg)
                && crate::step::faced_lunge_meets(&fauna.config, view, a, geometry, h, o))
                .then_some((d, dx, dz, o.id))
        })
        .min_by(|x, y| x.0.total_cmp(&y.0).then(x.3.cmp(&y.3)))
}

/// **SP-OSC: body `i`'s catch holds it in the wait** ([`catch_step`]'s waiting case, without
/// its bookkeeping): a catching body on the ground that wants food, no fruit at its mouth and
/// no carcass meal at its mouth, with a prey it waits for ([`catch_wait_target`]). Such a body
/// has food in reach, so its fruit walk and tree check do not run for it, as for a carcass
/// meal ([`eating_carrion_here`]): the wait held it still under the check's label, the
/// stillness read as a pressed walk, and the check traded its aim for the next host every
/// `teachers.press_replan_s`.
pub(crate) fn catch_waits(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>) -> bool {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let Some(founder) = a.founder else { return false };
    let phys = fauna.config.founder(founder);
    if !phys.catch_bellwings
        || !a.eating
        || a.attached.is_some()
        || a.strike.is_some()
        || a.mobility.climb.is_some()
        || a.mobility.mode != crate::MobilityMode::Ground
        || eating_carrion_here(fauna, i, view)
        || crate::step::glider_fruit_in_reach(view, fv, a, phys).is_some()
    {
        return false;
    }
    let Some(h) = phys.active_hunter() else { return false };
    let geometry = phys.body_at(a.body);
    catch_wait_target(fauna, i, view, &geometry, &h).is_some()
}

/// Fruit stays the staple. A hungry ground forager without fruit at its mouth
/// makes a short detour only to a dense cluster it actually saw, at catch height.
/// Fruitless detours use the same patch memory as ordinary hunting.
fn catch_foray<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &FloraView<'_>) -> Option<Actions> {
    let a = fauna.animal(i);
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    if phys.catch_foray_m <= 0.0 || phys.catch_foray_s <= 0.0
        || a.mobility.mode != crate::MobilityMode::Ground
        || crate::step::glider_fruit_in_reach(view, fv, &a, &phys).is_some()
    {
        let m = &mut fauna.me_mut(i).hunt;
        m.samples = 0;
        m.mode = HuntMode::Idle;
        return None;
    }
    let ring = view.config.wrap_m();
    let (cfg, now, memory) = {
        let layer = fauna.layer();
        (layer.config.hunt, layer.tick, cubarium_voxel::ticks_at_least_one(layer.config.perception.give_up_s))
    };
    let list = phys.active_hunter()?;
    let mut targets: Vec<_> = {
        let layer = fauna.layer();
        let p = fauna.percept_now(a.id)?;
        p.tracks.iter().take(usize::from(p.n))
            .filter(|t| t.known && Founder::ALL.get(usize::from(t.lineage)).is_some_and(|&f| list.hunts(f))
                && t.modes & crate::perception::SIGHT != 0 && now.saturating_sub(t.tick) <= memory)
            .filter_map(|t| {
                let prey = layer.animals.iter().find(|b| b.id == t.id)?;
                if !crate::is_prey_of(&layer.config, &a, prey)
                    || a.hunt.is_fruitless(&cfg, t.x, t.z, now, ring) { return None; }
                let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (t.x, t.z));
                let d = dx.hypot(dz);
                (d <= phys.catch_foray_m).then_some((d, *t))
            }).collect()
    };
    if targets.is_empty() || (targets.len() as f64) < phys.catch_foray_min {
        let m = &mut fauna.me_mut(i).hunt;
        m.mode = HuntMode::Idle;
        m.samples = 0;
        return None;
    }
    targets.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
    let cadence_s = founder.manifest().cadence_ticks() as f64 / f64::from(crate::TICK_HZ);
    if a.hunt.mode == HuntMode::Travel && a.hunt.samples >= samples_for(phys.catch_foray_s, cadence_s) {
        let m = &mut fauna.me_mut(i).hunt;
        m.remember_fruitless(a.hunt.patch.0, a.hunt.patch.1,
            now + cubarium_voxel::ticks_at_least_one(cfg.fruitless_memory_s));
        m.mode = HuntMode::Idle;
        m.samples = 0;
        return None;
    }
    // TICK-TAIL-2: the route field is grown only as far as the targets' nodes need
    // ([`Breadth`]): the same breadth-first search in the same order, stopped once every node
    // the pick below can read is found (a node's distance is final when it is found), so each
    // pick reads the distances the whole field held. It was the whole field out to `steps`
    // (World 5: 7-12 ms for one hungry seedporter, every 5 ticks).
    let route = route_start(fauna, i, view);
    let mut field = route.as_ref().map(|r| Breadth::new(&r.graph, r.from, r.steps));
    let h = phys.active_hunter()?;
    let g = phys.body_at(a.body);
    for (_, target) in targets {
        let reach = (h.jaw_forward_length_fraction + h.strike_reach_length_fraction)*g.length_m;
        let goal = if let (Some(r), Some(field)) = (&route, field.as_mut()) {
            // The nodes the pick may take: within the strike's reach of the target, in its
            // height band (PATH-S6: read off the columns about it, not the whole field).
            let near = |j: usize| {
                let (x, z) = r.graph.centre(j);
                let (dx, dz) = ring.delta((x, z), (target.x, target.z));
                let dy = target.y_m - crate::surface_m(r.graph.faces[j].y, view.config.voxel_m);
                dx.hypot(dz) <= reach && dy <= phys.catch_ceiling_m && dy.abs() <= h.strike_height_m(&g)
            };
            // The pick is the nearest by route alone: every candidate at the same `d`.
            let cands: Vec<(f64, usize)> = r.graph.nodes_around((target.x, target.z), reach).filter(|&j| near(j)).map(|j| (0.0, j)).collect();
            let j = field.nearest(&r.graph, &cands);
            #[cfg(debug_assertions)]
            {
                let whole = r.graph.distances(r.from, r.steps);
                let scan = whole.iter().filter(|&(&j, _)| near(j)).map(|(&j, &fd)| (fd, r.graph.node_key(j), j)).min().map(|(_, _, j)| j);
                debug_assert_eq!(j, scan, "TICK-TAIL-2: the catch node off the grown field differs from the scan of the whole field");
            }
            j.map(|j| waypoint(fauna, i, &r.graph, r.from, j, r.steps))
        } else if !cfg.reachable_only {
            Some((target.x, target.z))
        } else { None };
        let Some((x, z)) = goal else { continue };
        let m = &mut fauna.me_mut(i).hunt;
        if m.mode != HuntMode::Travel { m.samples = 0; }
        m.mode = HuntMode::Travel;
        m.samples = m.samples.saturating_add(1);
        m.patch = (target.x, target.z);
        crate::perception::approach(fauna, a.id, target.id);
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
        return Some(head(a.pose.heading_rad, dx.atan2(dz), 1.0, 0.0));
    }
    None
}

#[cfg(test)]
#[path = "lazy_route_tests.rs"]
mod lazy_route_tests;

#[cfg(test)]
#[path = "path_s6_hunt_tests.rs"]
mod path_s6_hunt_tests;

#[cfg(test)]
#[path = "tick_tail_2_breadth_indep_tests.rs"]
mod tick_tail_2_breadth_indep_tests;

#[cfg(test)]
#[path = "slow_deciders_breadth_tests.rs"]
mod slow_deciders_breadth_tests;

#[cfg(test)]
#[path = "jaw_cache_tests.rs"]
mod jaw_cache_tests;

#[cfg(test)]
#[path = "jaw_cache_indep_tests.rs"]
mod jaw_cache_indep_tests;

#[cfg(test)]
#[path = "route_memo_tests.rs"]
mod route_memo_tests;

#[cfg(test)]
#[path = "route_memo_indep_tests.rs"]
mod route_memo_indep_tests;
