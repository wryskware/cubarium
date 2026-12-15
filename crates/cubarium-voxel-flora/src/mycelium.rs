//! **The glowcap's mycelium and its troops** (MYC-FIELD, `design/glowcap-troops-plan-2026-12-14.md`,
//! Wrysk's decisions in `design/flora.md`, "Glowcap and other fungi").
//!
//! A glowcap is a mycelium living unseen in the litter and dead wood of the ground; where it
//! is well fed and the ground is wet it puts up one troop of mushrooms for about a game day.
//! Built the plain way: a hidden amount on each ground face ([`Ground::myc`], with its mineral
//! and energy, and the network that owns it, [`Ground::net`]), a short list of networks
//! ([`Network`]), and at most one [`Troop`] per network.
//!
//! **Per face, once a plant step** (the slice's own faces with the slice's `dt`, after the
//! film), from the step-start state, each face reads its wetness `w` (the glowcap's moisture
//! ramp of the face voxel's available water, never under `dark_damp · darkness`), its sun (sky
//! × canopy transmission × daylight, the film's read) and its darkness (the glowcap's ramp of
//! terrain sky), and:
//!
//! 1. **Capacity** `K = k_litter · litter + k_wood · dead_wood + dark_capacity_per_m2 · area ·
//!    darkness`.
//! 2. **Food.** It wants upkeep, then growth `growth · w · m · (1 − m/K)`, then fruiting
//!    `fruit · w · m` (only while its network's store is under its cap). The wants are paid by
//!    the seep first (3.), then from its litter and dead wood pro rata, `food_yield` of what
//!    is taken becoming tissue and the rest respired, up to `uptake · w · m · dt` and never
//!    more than half of either pool. Unpaid upkeep is respired out of the mycelium. Fruiting
//!    moves the tissue it pays for into the network's store.
//! 3. **The seep**: in the dark, `seep · darkness · w · m · dt` of drip water pays wants too,
//!    booked `seep_*_in`.
//! 4. **Drying and sun**: under `dry_below` it loses `(dry_death + sun_death · sun) · (1 −
//!    w/dry_below) · m` to its own litter; over `K`, `over_death` of the excess. A losing face
//!    that would fall under `gone_per_m2` dies whole and its network clears.
//! 5. **Spread**: a face not drying gives each of its four neighbours holding less `spread ·
//!    w · m · dt` (at most half the difference and the neighbour's room under its `K`), when
//!    the neighbour is its own network's or nobody's; nobody's takes the first network to
//!    reach it, in site order. A face holding less than the `gone_per_m2` floor is open ground:
//!    the trace a front pushes ahead of itself claims nothing, so another network's spread or a
//!    spore may take the face, its trace falling to the face's litter first.
//!
//! Reads and wants are planned on the workers and returned as values; the moves, the store
//! deposits and the networks' sums are applied on one thread in site order, so nothing
//! depends on the thread count. **Once a cycle** (when the slices wrap; every step when the
//! layer steps whole) one serial pass in network order does the flush, the troop's life,
//! spores and deaths (rules 6 to 8) from the sums the cycle gathered.

use cubarium_voxel::weather::EcologyClocks;
use cubarium_voxel::{VoxelView, World};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use crate::spread::Active;
use crate::step::{Rng, add_litter_cap};
use crate::{Flora, FloraConfig, FloraLedger, FloraView, Ground, Site, Species, SpeciesConfig, Taken, take_pool};

/// Keyed-draw domains: a spore's landing, a troop's layout jitter.
const DOMAIN_MYC_SPORE: u64 = 40;
const DOMAIN_MYC_LAYOUT: u64 = 41;

/// PAR-FINISH: the fewest faces a worker plans (each reads one voxel, one sky and four
/// neighbours). A scheduling numeric.
const PLAN_PIECE: usize = 256;

// ------------------------------------------------------------------------------ knobs

/// **The mycelium's knobs** (`flora.mycelium.*`). The glowcap's species row supplies only what
/// it already holds and others read: `n_tissue`, `energy_density`, the darkness ramp
/// (`dark_sky_max`, `dark_sky_full`), `dark_damp`, `wilt_water` and `full_water`. Rates are per
/// second at the world's clocks, set in [`crate::derive::apply_mycelium_rates`] from the day.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MyceliumConfig {
    /// Mycelium a face carries per unit of its litter, kg/kg. Fungal mass is 1 to 10 % of
    /// colonised litter; the top, so the eaters' food is real.
    pub k_litter: f64,
    /// Mycelium a face carries per unit of its dead wood, kg/kg. Wood rots twelve times slower
    /// than litter and only its surface is in reach: a 200 g log face holds 6 g.
    pub k_wood: f64,
    /// Mycelium a fully dark face carries with no food on it, kg per m²: a cave floor carries
    /// what a littered forest face does.
    pub dark_capacity_per_m2: f64,
    /// Logistic growth per second at full wetness, /s: doubles in 173 s on wet ground.
    pub growth_per_s: f64,
    /// Upkeep per second per unit mycelium, /s, respired: 14 % a world day.
    pub upkeep_per_s: f64,
    /// Fruiting per second per unit mycelium at full wetness, /s, into the network's store: a
    /// wet network sends a quarter of its mass a day.
    pub fruit_per_s: f64,
    /// Most food taken per second per unit mycelium at full wetness, kg/kg/s: pays upkeep,
    /// fruiting and full growth at the yield.
    pub uptake_per_s: f64,
    /// Share of the food taken that becomes tissue; the rest is respired at once (the plan's
    /// `yield`, a Rust keyword). The stand row's old `substrate_yield`.
    pub food_yield: f64,
    /// Drip water's food per second per unit mycelium at darkness 1 and full wetness, /s: pays
    /// upkeep and fruiting at darkness 0.5 and wetness 0.6.
    pub seep_per_s: f64,
    /// Spread to each poorer neighbour per second per unit mycelium at full wetness, /s: a
    /// front of about 0.37 m a world day on wet ground.
    pub spread_per_s: f64,
    /// Wetness (0..1) under which a face dries and loses mycelium, and a network's wet spell
    /// breaks. The stand row's old `cap_flush_dry`.
    pub dry_below: f64,
    /// Loss per second of bone-dry mycelium in shade, /s, to litter: half gone in 3 days.
    pub dry_death_per_s: f64,
    /// Extra loss per second per unit sun on bone-dry ground, /s, to litter: a dry open
    /// meadow (sun 0.52) loses half in half a day.
    pub sun_death_per_s: f64,
    /// Loss per second of mycelium over its face's capacity, /s, to litter: mycelium whose
    /// food rotted away follows it down in minutes.
    pub over_death_per_s: f64,
    /// A losing face under this much mycelium per m² dies whole, kg/m² (8 mg on a 0.125 m face,
    /// 3 % of a littered face's capacity).
    pub gone_per_m2: f64,
    /// Share of a face's mycelium a grazer can reach. The stand row's old `mycelium_graze_fraction`.
    pub graze_fraction: f64,
    /// A network's store cap and flush size as a share of its mass (between `troop_min_kg` and
    /// `troop_max_kg`): with `fruit_per_s`, a store fills in 3 wet days.
    pub store_cap_share: f64,
    /// Mean wetness at and above which a network's wet spell grows.
    pub flush_wet: f64,
    /// Seconds of wet spell before a network may flush: three game hours, a wet spell and not
    /// a shower's edge.
    pub flush_wet_s: f64,
    /// The smallest troop, kg: one small cap and its buttons.
    pub troop_min_kg: f64,
    /// The biggest troop, kg (Wrysk, S2, 2026-12-14): one 45 cm cap, two 23 cm, four 16 cm and
    /// four buttons, about 98 g.
    pub troop_max_kg: f64,
    /// Seconds a troop takes to come up from its store: within a night.
    pub troop_rise_s: f64,
    /// A troop's life from its flush to its fade, seconds: one world day.
    pub troop_life_s: f64,
    /// Seconds a faded troop's caps take to die to the litter.
    pub troop_fade_s: f64,
    /// Caps on drying ground wither this many times as fast as the mycelium under them.
    pub cap_dry_factor: f64,
    /// Spores a troop casts when it reaches its peak.
    pub spore_tries: u32,
    /// Farthest a spore lands from its troop, metres: a troop reaches the next grove.
    pub spore_reach_m: f64,
    /// Mycelium a spore founds a network with, kg (twice the `gone_per_m2` floor of a 0.125 m
    /// face), out of the troop's caps.
    pub inoculum_kg: f64,
    /// Least wetness a spore founds on.
    pub found_wet_min: f64,
    /// Least distance between two networks founded with a new world, metres.
    pub found_spacing_m: f64,
    /// Radius of the disc a new world's network starts on at capacity, metres.
    pub found_radius_m: f64,
    /// A troop's spread, metres from its site, `[smallest, healthiest]`, run linearly with its
    /// peak from `troop_min_kg` to `troop_max_kg` (Wrysk, 2026-12-14): a small troop a quarter
    /// metre across, the healthiest (11 caps) about 1.2 m, since caps of these sizes do not
    /// fit closer without touching.
    pub troop_radius_m: [f64; 2],
    /// Dry mass of a full cap of each model size, kg, smallest first (Wrysk, S2, 2026-12-14): a
    /// button about 8 cm tall, then 16 cm, 23 cm and a 45 cm centrepiece, by height cubed
    /// against the 16 cm cap's 3 g.
    pub cap_mass_kg: Vec<f64>,
    /// How many caps of each size a troop holds at most, from its biggest size that fits
    /// downwards: one centrepiece, two of the next size, then four of each smaller (so the
    /// healthiest troop is 1 + 2 + 4 + 4 caps). A layout count.
    pub size_counts: Vec<u32>,
}

impl Default for MyceliumConfig {
    fn default() -> MyceliumConfig {
        MyceliumConfig::derived(EcologyClocks::DEFAULT)
    }
}

impl MyceliumConfig {
    /// The shipped knobs at `clocks`: rates and durations from the world day
    /// ([`crate::derive::apply_mycelium_rates`]), the rest as set here.
    pub fn derived(clocks: EcologyClocks) -> MyceliumConfig {
        let mut m = MyceliumConfig {
            k_litter: 0.10,
            k_wood: 0.03,
            dark_capacity_per_m2: 0.020,
            growth_per_s: 0.0,
            upkeep_per_s: 0.0,
            fruit_per_s: 0.0,
            uptake_per_s: 0.0,
            food_yield: 0.4,
            seep_per_s: 0.0,
            spread_per_s: 0.0,
            dry_below: 0.3,
            dry_death_per_s: 0.0,
            sun_death_per_s: 0.0,
            over_death_per_s: 0.0,
            gone_per_m2: 5.0e-4,
            graze_fraction: 0.5,
            store_cap_share: 0.75,
            flush_wet: 0.6,
            flush_wet_s: 0.0,
            troop_min_kg: 0.012,
            troop_max_kg: 0.10,
            troop_rise_s: 0.0,
            troop_life_s: 0.0,
            troop_fade_s: 0.0,
            cap_dry_factor: 6.0,
            spore_tries: 4,
            spore_reach_m: 8.0,
            inoculum_kg: 1.5e-5,
            found_wet_min: 0.3,
            found_spacing_m: 2.0,
            found_radius_m: 0.5,
            troop_radius_m: [0.125, 0.6],
            cap_mass_kg: vec![0.0004, 0.003, 0.009, 0.067],
            size_counts: vec![1, 2, 4, 4],
        };
        crate::derive::apply_mycelium_rates(&mut m, clocks);
        m
    }

    /// A face's capacity, kg: rule 1.
    pub fn capacity(&self, litter: f64, dead_wood: f64, darkness: f64, area_m2: f64) -> f64 {
        (self.k_litter * litter.max(0.0) + self.k_wood * dead_wood.max(0.0) + self.dark_capacity_per_m2 * area_m2 * darkness.max(0.0)).max(0.0)
    }

    /// A network of `mass` kg's store cap and flush size: `min(max(troop_min_kg,
    /// store_cap_share · mass), troop_max_kg)`.
    pub fn store_cap(&self, mass: f64) -> f64 {
        (self.store_cap_share * mass.max(0.0)).max(self.troop_min_kg).min(self.troop_max_kg).max(0.0)
    }

    /// A troop of `peak` kg's radius, metres.
    pub fn troop_radius(&self, peak: f64) -> f64 {
        let [lo, hi] = self.troop_radius_m;
        let span = self.troop_max_kg - self.troop_min_kg;
        let t = if span > 0.0 { ((peak - self.troop_min_kg) / span).clamp(0.0, 1.0) } else { 1.0 };
        (lo + (hi - lo) * t).max(0.0)
    }
}

// ------------------------------------------------------------------------------ state

/// **A network**: one mycelium individual. Its id is its place in [`Mycelium`]'s list plus one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Network {
    /// The fruiting store: filled by its faces' fruiting, spent on a troop.
    pub store: Taken,
    /// Seconds it has been wet without a break.
    pub wet_s: f64,
    /// Troops it has put up.
    pub flushes: u32,
    /// Its richest wet face at the last pass: where a troop comes up, and where its store falls
    /// as litter if it dies.
    pub home: Site,
    /// Its troop, if one stands.
    pub troop: Option<Troop>,
}

/// **A troop**: the mushrooms one network puts up for about a day.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Troop {
    /// Its centre face.
    pub site: Site,
    /// The caps standing: organic, mineral, energy.
    pub caps: Taken,
    /// The most caps it holds: the store it took at its flush, kg.
    pub peak: f64,
    /// Seconds since its flush.
    pub age_s: f64,
}

/// **One cap as drawn** (package 3's interface): its id (`1 << 63 | net << 8 | slot`, a range
/// no stand uses), the face it stands on, its model size (an index into `cap_mass_kg`), how
/// grown it is (its share of its full mass, `0..=1`), and whether it glows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapDraw {
    pub id: u64,
    pub site: Site,
    pub size: u8,
    pub fill: f32,
    pub lit: bool,
    /// The network it belongs to.
    pub net: u32,
}

/// A network's sums over its faces for one cycle: derived, never saved.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NetSums {
    /// Faces holding its mycelium.
    pub faces: u32,
    /// Its mycelium, kg.
    pub mass: f64,
    /// Its faces' capacity, kg.
    pub capacity: f64,
    /// The sum of its faces' wetness (the mean is over `faces`).
    pub wet_sum: f64,
    /// Its richest face not drying, and that face's mycelium.
    pub home: Option<(Site, f64)>,
}

impl NetSums {
    /// Mean wetness over its faces; 0 with none.
    pub fn mean_wet(&self) -> f64 {
        if self.faces > 0 { self.wet_sum / f64::from(self.faces) } else { 0.0 }
    }

    fn add_face(&mut self, site: Site, m: f64, k: f64, w: f64, dry_below: f64) {
        self.faces += 1;
        self.mass += m;
        self.capacity += k;
        self.wet_sum += w;
        if w >= dry_below && self.home.is_none_or(|(s, best)| m > best || (m == best && site < s)) {
            self.home = Some((site, m));
        }
    }
}

/// One cap's place in a troop's layout: derived from the troop and the terrain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CapSlot {
    site: Site,
    size: u8,
    /// Its full mass in the troop, kg (the sizes' masses scaled so the slots sum to the peak).
    mass: f64,
}

/// One face's saved mycelium (the per-face record in the save, beside the compact ground,
/// whose layout this package leaves unchanged).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct MycFace {
    site: Site,
    myc: f64,
    mineral: f64,
    energy: f64,
    net: u32,
}

/// Where a cycle of the slices stands: the next slice expected, of how many, and whether every
/// slice so far stepped in order.
#[derive(Clone, Copy, Debug, Default)]
struct Cycle {
    next: u32,
    count: u32,
    valid: bool,
}

/// **The networks and what is derived from them** ([`Flora`]'s `mycelium`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Mycelium {
    /// Per id − 1; `None` is a free id, reused lowest first.
    #[serde(default)]
    pub(crate) networks: Vec<Option<Network>>,
    /// The last closed cycle's sums per id − 1 (or the load's rebuild).
    #[serde(skip)]
    sums: Vec<NetSums>,
    /// This cycle's sums so far.
    #[serde(skip)]
    acc: Vec<NetSums>,
    #[serde(skip)]
    cycle: Cycle,
    /// Founded since the cycle began: spared the death check at its close.
    #[serde(skip)]
    fresh: Vec<bool>,
    /// Each standing troop's layout, per id − 1.
    #[serde(skip)]
    layouts: Vec<Vec<CapSlot>>,
    /// Every face a troop covers, and its network.
    #[serde(skip)]
    cover: FxHashMap<Site, Vec<u32>>,
    /// An emitter may have appeared or gone out since the last beacon read.
    #[serde(skip)]
    lights: u64,
    /// The layouts need the terrain to be rebuilt (a load without a world, an edit).
    #[serde(skip)]
    stale: bool,
}

impl Mycelium {
    /// An empty layer's mycelium, for a hand-built [`FloraView`].
    pub fn none() -> &'static Mycelium {
        static NONE: std::sync::OnceLock<Mycelium> = std::sync::OnceLock::new();
        NONE.get_or_init(Mycelium::default)
    }

    /// Whether no network lives (nothing to step).
    pub fn is_empty(&self) -> bool {
        self.networks.iter().all(Option::is_none)
    }

    /// The stores' and caps' stocks: organic, mineral, energy (the faces' are on the ground).
    pub fn stock(&self) -> Taken {
        let mut t = Taken::default();
        for n in self.networks.iter().flatten() {
            t.add(n.store);
            if let Some(tr) = &n.troop {
                t.add(tr.caps);
            }
        }
        t
    }

    fn get(&self, id: u32) -> Option<&Network> {
        self.networks.get((id as usize).checked_sub(1)?)?.as_ref()
    }

    fn ensure(&mut self, n: usize) {
        for v in [&mut self.sums, &mut self.acc] {
            if v.len() < n {
                v.resize(n, NetSums::default());
            }
        }
        if self.fresh.len() < n {
            self.fresh.resize(n, false);
        }
        if self.layouts.len() < n {
            self.layouts.resize(n, Vec::new());
        }
    }

    /// A new network's id: the lowest free one.
    fn alloc(&mut self, net: Network) -> u32 {
        let i = match self.networks.iter().position(Option::is_none) {
            Some(i) => {
                self.networks[i] = Some(net);
                i
            }
            None => {
                self.networks.push(Some(net));
                self.networks.len() - 1
            }
        };
        self.ensure(self.networks.len());
        self.sums[i] = NetSums::default();
        self.acc[i] = NetSums::default();
        self.fresh[i] = true;
        self.layouts[i].clear();
        i as u32 + 1
    }

    fn rebuild_cover(&mut self) {
        self.cover.clear();
        for (i, n) in self.networks.iter().enumerate() {
            if n.as_ref().is_some_and(|n| n.troop.is_some()) {
                for slot in &self.layouts[i] {
                    self.cover.entry(slot.site).or_default().push(i as u32 + 1);
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------ reads

/// The terrain sky over `site`: the layer's sky cache, else the world's.
fn sky_of(cache: &[(Site, f64)], view: &VoxelView<'_>, site: Site) -> f64 {
    match cache.binary_search_by_key(&site, |e| e.0) {
        Ok(i) => cache[i].1,
        Err(_) => view.sky_visibility(i64::from(site.x), site.y, site.z),
    }
}

/// A face's wetness `w`, `0..=1`: the glowcap's moisture ramp of the face voxel's available
/// water, never under `dark_damp · darkness` (the root box of one voxel, as a stand's reads it).
pub fn face_wetness(view: &VoxelView<'_>, sc: &SpeciesConfig, site: Site, darkness: f64) -> f64 {
    let c = view.config;
    let mut avail = None;
    if site.y < c.height && site.z < c.depth {
        let i = c.index(i64::from(site.x), site.y, site.z);
        let m = view.material[i];
        let mats = &c.materials;
        if m == cubarium_voxel::Material::Soil && (mats.field_capacity(m) - mats.wilting_point(m)) * mats.pore_capacity(m) > 0.0 {
            avail = Some(crate::step::available_water(mats, m, view.pore(i)));
        }
    }
    sc.damp_available(avail, darkness).map_or(0.0, |a| sc.moisture_at(a))
}

/// What one face reads: wetness, darkness and capacity.
fn face_read(c: &MyceliumConfig, sc: &SpeciesConfig, view: &VoxelView<'_>, sky: &[(Site, f64)], g: &Ground, area: f64) -> (f64, f64, f64) {
    let dark = sc.darkness(sky_of(sky, view, g.site));
    let w = face_wetness(view, sc, g.site, dark);
    (w, dark, c.capacity(g.litter, g.dead_wood, dark, area))
}

/// The four neighbours' faces of `site` (the film's spread targets).
fn neighbours(view: &VoxelView<'_>, site: Site) -> [Option<Site>; 4] {
    let wrap = view.config.wrap();
    let cols = wrap.neighbours4(site.z as usize * wrap.width as usize + site.x as usize);
    let mut out = [None; 4];
    for (o, col) in out.iter_mut().zip(cols) {
        if col == usize::MAX {
            continue;
        }
        let (x, z) = (col % wrap.width as usize, col / wrap.width as usize);
        *o = crate::seeds::support_near(view, x as i64, z as u32, site.y).filter(|&t| t != site);
    }
    out
}

// ------------------------------------------------------------------------------ the step

/// The mycelium's light receivers for a step: the slice's faces holding mycelium (`maybe`,
/// ascending) and the slice's troop sites, ascending and once each.
pub(crate) fn receivers(m: &Mycelium, mut maybe: Vec<Site>, act: &Active) -> Vec<Site> {
    let before = maybe.len();
    for n in m.networks.iter().flatten() {
        if let Some(tr) = &n.troop
            && act.has(tr.site)
        {
            maybe.push(tr.site);
        }
    }
    if maybe.len() > before {
        maybe.sort_unstable();
        maybe.dedup();
    }
    maybe
}

/// One face's planned step: everything decided from the step-start state.
#[derive(Clone, Copy, Debug)]
struct FacePlan {
    gi: usize,
    site: Site,
    net: u32,
    w: f64,
    k: f64,
    /// Food taken, organic: from litter, from dead wood, of seep.
    take_litter: f64,
    take_wood: f64,
    seep: f64,
    /// Tissue grown on the face and paid into the store.
    grown: f64,
    fruit: f64,
    /// Upkeep left unpaid, respired out of the mycelium.
    starve: f64,
    /// Mycelium died to the face's litter.
    died: f64,
    gone: bool,
}

/// One planned spread move.
#[derive(Clone, Copy, Debug)]
struct Move {
    from: Site,
    to: Site,
    net: u32,
    amount: f64,
    /// The target's capacity when planned.
    k: f64,
    to_at: Result<usize, usize>,
    from_at: Result<usize, usize>,
}

struct Ctx<'a> {
    c: &'a MyceliumConfig,
    sc: &'a SpeciesConfig,
    view: VoxelView<'a>,
    ground: &'a [Ground],
    sky: &'a [(Site, f64)],
    /// Per id − 1: whether the store is under its cap.
    fruit_ok: &'a [bool],
    area: f64,
    dt: f64,
    daylight: f64,
}

/// The most tissue `t` (growth and fruit together) the face's mineral can build, given its
/// paid upkeep: built tissue draws `n_t` per unit from the food's own mineral (seep at `n_t`,
/// litter and wood at `rho` per unit taken) and then from the face's pool.
fn mineral_capped(t0: f64, up: f64, seep_max: f64, food_yield: f64, rho: f64, n_t: f64, pool: f64) -> f64 {
    let feasible = |t: f64| {
        let need = up + t;
        let seep = seep_max.min(need);
        let s = if food_yield > 0.0 { (need - seep).max(0.0) / food_yield } else { 0.0 };
        n_t * t <= rho * s + n_t * seep + pool.max(0.0) + 1e-18
    };
    if !(n_t > 0.0) || feasible(t0) {
        return t0;
    }
    let (mut lo, mut hi) = (0.0, t0);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if feasible(mid) { lo = mid } else { hi = mid }
    }
    lo
}

fn plan_face(x: &Ctx<'_>, gi: usize, open: f64, moves: &mut Vec<Move>) -> FacePlan {
    let (c, sc) = (x.c, x.sc);
    let g = &x.ground[gi];
    let (m, site, net) = (g.myc, g.site, g.net);
    let (w, dark, k) = face_read(c, sc, &x.view, x.sky, g, x.area);
    let sun = (open * x.daylight).max(0.0);
    let dt = x.dt;
    let fruit_ok = x.fruit_ok.get((net as usize).wrapping_sub(1)).copied().unwrap_or(false);

    // ---- the wants (rule 2)
    let upkeep = c.upkeep_per_s * m * dt;
    let grow = if k > m { c.growth_per_s * w * m * (1.0 - m / k) * dt } else { 0.0 }.max(0.0);
    let fruit = if fruit_ok { c.fruit_per_s * w * m * dt } else { 0.0 }.max(0.0);
    // ---- what pays them: the seep (rule 3), then the face's food
    let seep_max = (c.seep_per_s * dark * w * m * dt).max(0.0);
    let pools = g.litter.max(0.0) + g.dead_wood.max(0.0);
    let s_max = (c.uptake_per_s * w * m * dt).min(0.5 * pools).max(0.0);
    let yld = c.food_yield.clamp(0.0, 1.0);
    let avail = seep_max + yld * s_max;
    let up = upkeep.min(avail);
    let mut rest = avail - up;
    let mut g_paid = grow.min(rest);
    rest -= g_paid;
    let mut f_paid = fruit.min(rest);
    let rho = if pools > 0.0 { (g.litter_mineral.max(0.0) + g.dead_wood_mineral.max(0.0)) / pools } else { 0.0 };
    let t = mineral_capped(g_paid + f_paid, up, seep_max, yld, rho, sc.n_tissue, g.mineral);
    if t < g_paid + f_paid {
        // Fruit gives way first.
        f_paid = (t - g_paid).max(0.0);
        g_paid = g_paid.min(t);
    }
    // ---- losses (rules 2 and 4)
    let mut starve = upkeep - up;
    let drying = if w < c.dry_below && c.dry_below > 0.0 {
        (c.dry_death_per_s + c.sun_death_per_s * sun) * (1.0 - w / c.dry_below) * m * dt
    } else {
        0.0
    };
    let over = if m > k { (c.over_death_per_s * (m - k) * dt).min(m - k) } else { 0.0 };
    let mut died = (drying + over).max(0.0);
    if starve + died > m {
        let f = m / (starve + died);
        starve *= f;
        died = m - starve;
    }
    // A losing face under the floor dies whole: it neither grows nor fruits this step.
    let gone = g_paid - starve - died < 0.0 && m + g_paid - starve - died < c.gone_per_m2 * x.area;
    if gone {
        g_paid = 0.0;
        f_paid = 0.0;
        died = (m - starve).max(0.0);
    }
    let need = up + g_paid + f_paid;
    let seep = seep_max.min(need);
    let s = if yld > 0.0 { ((need - seep) / yld).clamp(0.0, s_max) } else { 0.0 };
    let (take_litter, take_wood) = if pools > 0.0 {
        let l = s * g.litter.max(0.0) / pools;
        (l, s - l)
    } else {
        (0.0, 0.0)
    };

    // ---- spread (rule 5), from the step-start state
    if !gone && w >= c.dry_below && m > 0.0 && c.spread_per_s > 0.0 {
        let rate = c.spread_per_s * w * m * dt;
        let from_at = Ok(gi);
        for to in neighbours(&x.view, site).into_iter().flatten() {
            let to_at = x.ground.binary_search_by_key(&to, |e| e.site);
            let (there, owner, litter, wood) = match to_at {
                Ok(i) => (x.ground[i].myc, x.ground[i].net, x.ground[i].litter, x.ground[i].dead_wood),
                Err(_) => (0.0, 0, 0.0, 0.0),
            };
            // Another network's face holds it out unless it is only a trace under the floor,
            // which this move clears on arrival.
            if owner != 0 && owner != net && there >= c.gone_per_m2 * x.area {
                continue;
            }
            let there = if owner == net { there } else { 0.0 };
            let kn = c.capacity(litter, wood, sc.darkness(sky_of(x.sky, &x.view, to)), x.area);
            if !(kn > there) || !(there < m) {
                continue;
            }
            let amount = rate.min(0.5 * (m - there)).min(kn - there);
            if amount > 0.0 {
                moves.push(Move { from: site, to, net, amount, k: kn, to_at, from_at });
            }
        }
    }
    FacePlan { gi, site, net, w, k, take_litter, take_wood, seep, grown: g_paid, fruit: f_paid, starve, died, gone }
}

/// Take `share` (0..=1) of a pool triple.
fn take_share(t: &mut Taken, share: f64) -> Taken {
    if !(share > 0.0) {
        return Taken::default();
    }
    if share >= 1.0 {
        return std::mem::take(t);
    }
    let out = Taken { organic: t.organic * share, mineral: t.mineral * share, energy: t.energy * share };
    t.organic -= out.organic;
    t.mineral -= out.mineral;
    t.energy -= out.energy;
    out
}

/// Put `t` into `site`'s litter, the site provisioned as a deposit's is.
fn to_litter(cfg: &FloraConfig, ground: &mut Vec<Ground>, ledger: &mut FloraLedger, site: Site, t: Taken) {
    if !(t.organic > 0.0 || t.mineral > 0.0 || t.energy > 0.0) {
        return;
    }
    let i = crate::step::provisioned_slot(cfg, ground, site, ledger);
    add_litter_cap(cfg.litter_energy_cap, &mut ground[i], t.organic, t.mineral, t.energy, ledger);
}

/// Open a face under the floor to another network: its trace of mycelium falls to its own
/// litter and the face is nobody's.
fn clear_trace(cfg: &FloraConfig, g: &mut Ground, ledger: &mut FloraLedger) {
    if g.myc > 0.0 || g.myc_mineral > 0.0 || g.myc_energy > 0.0 {
        let (o, m, e) = (g.myc, g.myc_mineral, g.myc_energy);
        g.myc = 0.0;
        g.myc_mineral = 0.0;
        g.myc_energy = 0.0;
        add_litter_cap(cfg.litter_energy_cap, g, o, m, e, ledger);
        ledger.myc_to_litter += o;
    }
    g.net = 0;
}

/// **One mycelium step** on the step's receivers `open` (ascending, each with its sky ×
/// canopy transmission), after the film.
pub(crate) fn step(flora: &mut Flora, world: &World, open: &[(Site, f64)], daylight: f64, dt: f64, act: &Active, threads: usize) {
    if flora.mycelium.networks.is_empty() {
        return;
    }
    cubarium_voxel::voxel_seq!(mysp, "myc.plan");
    let view = world.view();
    if flora.mycelium.stale {
        rebuild_layouts(flora, world);
    }
    let n_nets = flora.mycelium.networks.len();
    flora.mycelium.ensure(n_nets);
    begin_cycle(&mut flora.mycelium, act);
    let area = view.config.voxel_m * view.config.voxel_m;
    let Flora { config, ground, ledger, mycelium, sky, .. } = flora;
    let c = &config.mycelium;
    let sc = config.species(Species::Glowcap);
    let (n_t, e_t) = (sc.n_tissue, sc.energy_density);

    // The faces holding mycelium among the receivers, found by a galloping search.
    let mut faces: Vec<(usize, f64)> = Vec::with_capacity(open.len());
    let mut at = 0usize;
    for &(site, o) in open {
        at = crate::step::gallop(ground, at, site);
        if at < ground.len() && ground[at].site == site && ground[at].myc > 0.0 && act.has(site) {
            faces.push((at, o));
        }
    }
    let fruit_ok: Vec<bool> = mycelium
        .networks
        .iter()
        .zip(&mycelium.sums)
        .map(|(n, s)| n.as_ref().is_some_and(|n| n.store.organic < c.store_cap(s.mass)))
        .collect();
    let ctx = Ctx { c, sc, view: world.view(), ground: &ground[..], sky: &sky[..], fruit_ok: &fruit_ok, area, dt, daylight };
    let plan = |range: std::ops::Range<usize>| -> (Vec<FacePlan>, Vec<Move>) {
        let mut moves = Vec::new();
        let plans = faces[range].iter().map(|&(gi, o)| plan_face(&ctx, gi, o, &mut moves)).collect();
        (plans, moves)
    };
    let parts: Vec<(Vec<FacePlan>, Vec<Move>)> = if crate::step::serial_reference() {
        vec![plan(0..faces.len())]
    } else {
        crate::step::for_pieces(faces.len(), threads, PLAN_PIECE, 1, plan)
    };
    drop(ctx);
    let (mut plans, mut moves) = (Vec::with_capacity(faces.len()), Vec::new());
    for (p, m) in parts {
        plans.extend(p);
        moves.extend(m);
    }

    // ---- apply, in site order
    cubarium_voxel::voxel_seq_next!(mysp, "myc.apply");
    for p in &plans {
        let g = &mut ground[p.gi];
        debug_assert_eq!(g.site, p.site);
        let tl = take_pool(&mut g.litter, &mut g.litter_mineral, &mut g.litter_energy, p.take_litter).unwrap_or_default();
        let tw = take_pool(&mut g.dead_wood, &mut g.dead_wood_mineral, &mut g.dead_wood_energy, p.take_wood).unwrap_or_default();
        let seep = Taken { organic: p.seep, mineral: n_t * p.seep, energy: e_t * p.seep };
        ledger.seep_organic_in += seep.organic;
        ledger.seep_mineral_in += seep.mineral;
        ledger.seep_energy_in += seep.energy;
        ledger.myc_uptake_by_pool[0] += tl.organic;
        ledger.myc_uptake_by_pool[1] += tw.organic;
        ledger.myc_uptake_by_pool[2] += seep.organic;
        let o_in = tl.organic + tw.organic + seep.organic;
        let m_in = tl.mineral + tw.mineral + seep.mineral;
        let e_in = tl.energy + tw.energy + seep.energy;
        let built = p.grown + p.fruit;
        // Tissue's mineral from the food first, then the face's pool; the rest of the food's
        // mineral back to the pool.
        let m_t = n_t * built;
        g.mineral += m_in - m_t;
        if g.mineral < 0.0 {
            // Float dust only: the plan capped the tissue at what could be paid.
            g.mineral = 0.0;
        }
        let e_built = (e_t * built).min(e_in.max(0.0));
        let resp = (o_in - built).max(0.0);
        ledger.respired_out += resp;
        ledger.myc_respired += resp;
        ledger.heat_out += e_in - e_built;
        // Starvation and death out of the step-start mycelium.
        let lost = p.starve + p.died;
        if lost > 0.0 {
            let all = p.gone || lost >= g.myc;
            let share = if all { 1.0 } else { lost / g.myc };
            let mut pool = Taken { organic: g.myc, mineral: g.myc_mineral, energy: g.myc_energy };
            let out = take_share(&mut pool, share);
            g.myc = pool.organic;
            g.myc_mineral = pool.mineral;
            g.myc_energy = pool.energy;
            let f_resp = if out.organic > 0.0 { (p.starve / out.organic).min(1.0) } else { 0.0 };
            let resp_m = out.mineral * f_resp;
            let resp_e = out.energy * f_resp;
            let starve = out.organic * f_resp;
            g.mineral += resp_m;
            ledger.respired_out += starve;
            ledger.myc_respired += starve;
            ledger.heat_out += resp_e;
            let died = out.organic - starve;
            if died > 0.0 || out.mineral - resp_m > 0.0 {
                add_litter_cap(config.litter_energy_cap, g, died, out.mineral - resp_m, out.energy - resp_e, ledger);
                ledger.myc_to_litter += died;
            }
        }
        if p.grown > 0.0 && built > 0.0 {
            g.myc += p.grown;
            g.myc_mineral += n_t * p.grown;
            g.myc_energy += e_built * p.grown / built;
            ledger.myc_grown += p.grown;
        }
        if !(g.myc > 0.0) {
            g.myc = 0.0;
            g.myc_mineral = 0.0;
            g.myc_energy = 0.0;
            g.net = 0;
        }
        if p.fruit > 0.0 && built > 0.0
            && let Some(Some(n)) = mycelium.networks.get_mut((p.net as usize).wrapping_sub(1))
        {
            n.store.add(Taken { organic: p.fruit, mineral: n_t * p.fruit, energy: e_built * p.fruit / built });
            ledger.myc_fruited += p.fruit;
        }
    }

    // ---- spread moves, in the sources' order
    let mut added: Vec<Site> = Vec::new();
    // Faces a network claimed this step: the first to reach a face keeps it for the step.
    let mut claimed: FxHashSet<Site> = FxHashSet::default();
    let floor = c.gone_per_m2 * area;
    for mv in &moves {
        let Ok(s) = crate::step::searched_since(mv.from_at, mv.from, &added) else { continue };
        if ground[s].net != mv.net || !(ground[s].myc > 0.0) {
            continue;
        }
        let to_at = crate::step::searched_since(mv.to_at, mv.to, &added);
        // The target as it stands now: still nobody's or this network's, and with room.
        let (there, owner) = match to_at {
            Ok(i) => (ground[i].myc, ground[i].net),
            Err(_) => (0.0, 0),
        };
        let foreign = owner != 0 && owner != mv.net;
        if foreign && (there >= floor || claimed.contains(&mv.to)) {
            continue;
        }
        let there = if foreign { 0.0 } else { there };
        let amount = mv.amount.min((mv.k - there).max(0.0));
        if !(amount > 0.0) {
            continue;
        }
        let t = crate::step::provisioned_slot_at(config, ground, mv.to, to_at, ledger);
        if foreign {
            clear_trace(config, &mut ground[t], ledger);
        }
        if owner != mv.net {
            claimed.insert(mv.to);
        }
        crate::step::note_added(&mut added, to_at, mv.to);
        let s = crate::step::searched_since(mv.from_at, mv.from, &added).expect("the source was found above");
        let src = &mut ground[s];
        let Some(moved) = take_pool(&mut src.myc, &mut src.myc_mineral, &mut src.myc_energy, amount) else { continue };
        if !(src.myc > 0.0) {
            src.myc = 0.0;
            src.myc_mineral = 0.0;
            src.myc_energy = 0.0;
            src.net = 0;
        }
        let dst = &mut ground[t];
        dst.myc += moved.organic;
        dst.myc_mineral += moved.mineral;
        dst.myc_energy += moved.energy;
        dst.net = mv.net;
    }

    // ---- the networks' sums over the stepped faces, as the step left them
    for p in &plans {
        let Ok(i) = crate::step::searched_since(Ok(p.gi), p.site, &added) else { continue };
        let g = &ground[i];
        if g.myc > 0.0 && g.net != 0 && (g.net as usize) <= mycelium.acc.len() {
            mycelium.acc[g.net as usize - 1].add_face(g.site, g.myc, p.k, p.w, c.dry_below);
        }
    }

    // ---- caps on drying ground (rule 6), at the slice's troop sites
    cubarium_voxel::voxel_seq_next!(mysp, "myc.caps");
    for n in mycelium.networks.iter_mut().flatten() {
        let Some(tr) = n.troop.as_mut() else { continue };
        if !act.has(tr.site) || !(tr.caps.organic > 0.0) {
            continue;
        }
        let dark = sc.darkness(sky_of(sky, &view, tr.site));
        let w = face_wetness(&view, sc, tr.site, dark);
        if !(w < c.dry_below) || !(c.dry_below > 0.0) {
            continue;
        }
        let sun = open.binary_search_by_key(&tr.site, |e| e.0).map_or(0.0, |i| open[i].1) * daylight;
        let share = ((c.dry_death_per_s + c.sun_death_per_s * sun.max(0.0)) * (1.0 - w / c.dry_below) * c.cap_dry_factor * dt).clamp(0.0, 1.0);
        let out = take_share(&mut tr.caps, share);
        ledger.caps_to_litter += out.organic;
        to_litter(config, ground, ledger, tr.site, out);
    }

    // ---- the cycle's close
    if end_cycle(mycelium, act) {
        pass(flora, world, dt);
    }
}

/// A step's place in the cycle, before it adds to the sums: the cycle's first slice (or a
/// whole step) begins the sums afresh; a slice out of order breaks the cycle.
fn begin_cycle(m: &mut Mycelium, act: &Active) {
    let (k, count) = match act.map() {
        None => (0, 1),
        Some(map) => (act.index(), map.count()),
    };
    if k == 0 {
        for s in &mut m.acc {
            *s = NetSums::default();
        }
        m.cycle = Cycle { next: 1, count, valid: true };
    } else if m.cycle.valid && m.cycle.next == k && m.cycle.count == count {
        m.cycle.next += 1;
    } else {
        m.cycle.valid = false;
    }
}

/// Whether this step closed a whole cycle (and the pass is due).
fn end_cycle(m: &mut Mycelium, _act: &Active) -> bool {
    let done = m.cycle.valid && m.cycle.next == m.cycle.count;
    if done {
        m.cycle.valid = false;
    }
    done
}

// ------------------------------------------------------------------------------ the pass

/// **The network pass** (rules 6 to 8), once a closed cycle of `dt` seconds, in id order.
fn pass(flora: &mut Flora, world: &World, dt: f64) {
    cubarium_voxel::voxel_seq!(mypa, "myc.pass");
    let view = world.view();
    let seed = view.config.seed;
    let voxel_m = view.config.voxel_m;
    let area = voxel_m * voxel_m;
    let Flora { config, ground, ledger, mycelium, sky, .. } = flora;
    let c = config.mycelium.clone();
    let sc = config.species(Species::Glowcap).clone();
    mycelium.ensure(mycelium.networks.len());
    std::mem::swap(&mut mycelium.sums, &mut mycelium.acc);
    mycelium.lights = mycelium.lights.wrapping_add(1);
    let mut relayout = false;
    let mut spores: Vec<(u32, Site, u32, u32)> = Vec::new();
    for i in 0..mycelium.networks.len() {
        let id = i as u32 + 1;
        let s = mycelium.sums[i];
        let fresh = std::mem::take(&mut mycelium.fresh[i]);
        let Some(n) = mycelium.networks[i].as_mut() else { continue };
        // ---- death (rule 8)
        if s.faces == 0 && !fresh {
            let mut n = mycelium.networks[i].take().expect("checked above");
            ledger.store_to_litter += n.store.organic;
            to_litter(config, ground, ledger, n.home, n.store);
            if let Some(tr) = n.troop.take() {
                ledger.caps_to_litter += tr.caps.organic;
                to_litter(config, ground, ledger, tr.site, tr.caps);
            }
            mycelium.layouts[i].clear();
            relayout = true;
            continue;
        }
        if s.faces == 0 {
            // Founded this cycle and not yet stepped: judged at the next close.
            continue;
        }
        // ---- the wet spell (rule 6)
        let mean = s.mean_wet();
        if mean >= c.flush_wet {
            n.wet_s += dt;
        } else if mean < c.dry_below {
            n.wet_s = 0.0;
        }
        if let Some((home, _)) = s.home {
            n.home = home;
        }
        // ---- a store over its cap dies to the litter at home
        let cap = c.store_cap(s.mass);
        if n.store.organic > cap && n.store.organic > 0.0 {
            let f = (n.store.organic - cap) / n.store.organic;
            let out = take_share(&mut n.store, f);
            ledger.store_to_litter += out.organic;
            to_litter(config, ground, ledger, n.home, out);
        }
        // ---- the flush
        if n.troop.is_none() && cap > 0.0 && n.store.organic >= cap * (1.0 - 1e-12) && n.wet_s >= c.flush_wet_s {
            n.flushes += 1;
            n.troop = Some(Troop { site: n.home, caps: Taken::default(), peak: n.store.organic, age_s: 0.0 });
            relayout = true;
            mycelium.layouts[i].clear();
        }
        // ---- the troop's life: rise, stand, fade
        let Some(tr) = n.troop.as_mut() else { continue };
        let (a0, a1) = (tr.age_s, tr.age_s + dt);
        tr.age_s = a1;
        if c.troop_rise_s > 0.0 && a0 < c.troop_rise_s {
            let share = (a1.min(c.troop_rise_s) - a0) / c.troop_rise_s;
            let want = (tr.peak * share).min(n.store.organic);
            if want > 0.0 && n.store.organic > 0.0 {
                let f = want / n.store.organic;
                let out = take_share(&mut n.store, f);
                tr.caps.add(out);
                ledger.caps_built += out.organic;
            }
        } else if !(c.troop_rise_s > 0.0) && a0 == 0.0 {
            let f = (tr.peak / n.store.organic.max(f64::MIN_POSITIVE)).min(1.0);
            let out = take_share(&mut n.store, f);
            tr.caps.add(out);
            ledger.caps_built += out.organic;
        }
        let peaked = a0 < c.troop_rise_s.max(0.0) && a1 >= c.troop_rise_s || (c.troop_rise_s <= 0.0 && a0 == 0.0);
        if peaked {
            spores.push((id, tr.site, n.flushes, c.spore_tries));
        }
        let end_fade = c.troop_life_s + c.troop_fade_s;
        if a1 > c.troop_life_s && tr.caps.organic > 0.0 {
            let share = if a1 >= end_fade || !(c.troop_fade_s > 0.0) {
                1.0
            } else {
                let fading = (a1 - a0.max(c.troop_life_s)) / c.troop_fade_s;
                (tr.peak * fading / tr.caps.organic).min(1.0)
            };
            let out = take_share(&mut tr.caps, share);
            ledger.caps_to_litter += out.organic;
            let site = tr.site;
            to_litter(config, ground, ledger, site, out);
        }
        let risen = a1 >= c.troop_rise_s;
        if risen && !(tr.caps.organic > 1e-15) {
            // Gone: eaten or faded. What dust is left goes to the litter.
            let tr = n.troop.take().expect("standing");
            ledger.caps_to_litter += tr.caps.organic;
            to_litter(config, ground, ledger, tr.site, tr.caps);
            mycelium.layouts[i].clear();
            relayout = true;
        }
    }
    // ---- spores (rule 7), cast in id order
    for (id, from, flush, tries) in spores {
        for t in 0..tries {
            let caps_left = mycelium.get(id).and_then(|n| n.troop.as_ref()).map_or(0.0, |tr| tr.caps.organic);
            if !(caps_left > 0.0) {
                break;
            }
            let mut rng = Rng::keyed(DOMAIN_MYC_SPORE, seed, u64::from(id), (u64::from(flush) << 16) | u64::from(t));
            let r = c.spore_reach_m * rng.unit().sqrt() / voxel_m;
            let a = std::f64::consts::TAU * rng.unit();
            let (dx, dz) = ((r * a.cos()).round() as i64, (r * a.sin()).round() as i64);
            let Some((x, z)) = view.config.wrap().step(from.x, from.z, dx, dz) else { continue };
            let Some(y) = view.supports_in_column(i64::from(x), z).into_iter().min_by_key(|&y| (i64::from(y) - i64::from(from.y)).abs()) else { continue };
            let to = Site { x, y, z };
            if view.material_at(i64::from(x), y, z).is_built() {
                continue;
            }
            let (litter, wood, owned) = match ground.binary_search_by_key(&to, |g| g.site) {
                // A trace under the floor is open ground (rule 5).
                Ok(i) => (ground[i].litter, ground[i].dead_wood, ground[i].myc >= c.gone_per_m2 * area),
                Err(_) => (0.0, 0.0, false),
            };
            if owned {
                continue;
            }
            let dark = sc.darkness(sky_of(sky, &view, to));
            if !(c.capacity(litter, wood, dark, area) > 0.0) || face_wetness(&view, &sc, to, dark) < c.found_wet_min {
                continue;
            }
            let out = {
                let Some(Some(n)) = mycelium.networks.get_mut(id as usize - 1) else { break };
                let Some(tr) = n.troop.as_mut() else { break };
                let share = (c.inoculum_kg / tr.caps.organic).min(1.0);
                take_share(&mut tr.caps, share)
            };
            if !(out.organic > 0.0) {
                continue;
            }
            let new = mycelium.alloc(Network { store: Taken::default(), wet_s: 0.0, flushes: 0, home: to, troop: None });
            let gi = crate::step::provisioned_slot(config, ground, to, ledger);
            let g = &mut ground[gi];
            clear_trace(config, g, ledger);
            g.myc += out.organic;
            g.myc_mineral += out.mineral;
            g.myc_energy += out.energy;
            g.net = new;
            ledger.caps_spored += out.organic;
            mycelium.sums[new as usize - 1] = NetSums { faces: 1, mass: out.organic, ..NetSums::default() };
        }
    }
    if relayout || mycelium.stale {
        rebuild_layouts(flora, world);
    }
}

// ------------------------------------------------------------------------------ layouts

/// **A troop's layout** (Wrysk's scattered troop): its caps, biggest in the middle and falling
/// outward, each on a face of its own within the troop's radius of its site, none on touching
/// faces while free faces remain. One pure function of the world seed, the network, its
/// flush count, the troop's peak and site, and the terrain.
fn layout(c: &MyceliumConfig, view: &VoxelView<'_>, net: u32, flushes: u32, peak: f64, site: Site) -> Vec<CapSlot> {
    let sizes = cap_sizes(c, peak);
    if sizes.is_empty() {
        return Vec::new();
    }
    let voxel_m = view.config.voxel_m;
    let r = (c.troop_radius(peak) / voxel_m).max(0.0);
    let ri = r.floor() as i64;
    let mut rng = Rng::keyed(DOMAIN_MYC_LAYOUT, view.config.seed, u64::from(net), u64::from(flushes));
    // Candidates in the disc, nearest first, each jittered by under half a face.
    let mut cand: Vec<(f64, i64, i64)> = Vec::new();
    for dz in -ri..=ri {
        for dx in -ri..=ri {
            let d2 = (dx * dx + dz * dz) as f64;
            if d2 > r * r + 1e-9 {
                continue;
            }
            cand.push((d2.sqrt() + 0.5 * rng.unit(), dx, dz));
        }
    }
    cand.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let wrap = view.config.wrap();
    let faces: Vec<(i64, i64, Site)> = cand
        .iter()
        .filter_map(|&(_, dx, dz)| {
            let (x, z) = wrap.step(site.x, site.z, dx, dz)?;
            crate::seeds::support_near(view, i64::from(x), z, site.y).map(|s| (dx, dz, s))
        })
        .collect();
    let mut picked: Vec<usize> = Vec::new();
    for (i, f) in faces.iter().enumerate() {
        if picked.len() == sizes.len() {
            break;
        }
        if picked.iter().all(|&j| (faces[j].0 - f.0).abs() > 1 || (faces[j].1 - f.1).abs() > 1) {
            picked.push(i);
        }
    }
    // Free faces remain: then touching ones, nearest first.
    for i in 0..faces.len() {
        if picked.len() == sizes.len() {
            break;
        }
        if !picked.contains(&i) {
            picked.push(i);
        }
    }
    let total: f64 = sizes.iter().take(picked.len()).map(|&s| c.cap_mass_kg[s as usize]).sum();
    let scale = if total > 0.0 { peak / total } else { 0.0 };
    picked
        .into_iter()
        .zip(&sizes)
        .map(|(i, &size)| CapSlot { site: faces[i].2, size, mass: c.cap_mass_kg[size as usize] * scale })
        .collect()
}

/// A troop of `peak` kg's caps' sizes, biggest first: from the biggest size that fits
/// downwards, at most `size_counts` of each, while the peak has room; one of the smallest if
/// nothing fits.
pub fn cap_sizes(c: &MyceliumConfig, peak: f64) -> Vec<u8> {
    let n = c.cap_mass_kg.len().min(u8::MAX as usize);
    if n == 0 || !(peak > 0.0) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut rest = peak;
    let mut level = 0usize;
    for s in (0..n).rev() {
        let m = c.cap_mass_kg[s];
        if !(m > 0.0) || (out.is_empty() && m > rest + 1e-12) {
            continue;
        }
        let most = c.size_counts.get(level).or(c.size_counts.last()).copied().unwrap_or(1) as usize;
        level += 1;
        let k = most.min(((rest + 1e-12) / m).floor() as usize);
        for _ in 0..k {
            out.push(s as u8);
        }
        rest -= k as f64 * m;
    }
    if out.is_empty() {
        out.push(0);
    }
    out
}

/// Every standing troop's layout and the cover map, from the terrain now.
fn rebuild_layouts(flora: &mut Flora, world: &World) {
    let view = world.view();
    let m = &mut flora.mycelium;
    m.ensure(m.networks.len());
    for (i, n) in m.networks.iter().enumerate() {
        m.layouts[i] = match n.as_ref().and_then(|n| n.troop.as_ref().map(|t| (n.flushes, t))) {
            Some((flushes, tr)) => layout(&flora.config.mycelium, &view, i as u32 + 1, flushes, tr.peak, tr.site),
            None => Vec::new(),
        };
    }
    m.rebuild_cover();
    m.stale = false;
}

// ------------------------------------------------------------------------------ saves and edits

/// Every face's mycelium, for the save (the compact ground's layout is unchanged).
pub(crate) fn faces_for_save(ground: &[Ground]) -> Vec<MycFace> {
    ground
        .iter()
        .filter(|g| g.myc > 0.0 || g.net != 0)
        .map(|g| MycFace { site: g.site, myc: g.myc, mineral: g.myc_mineral, energy: g.myc_energy, net: g.net })
        .collect()
}

/// The saved faces back onto the ground; derived state rebuilt (from `world` when given).
pub(crate) fn restore(flora: &mut Flora, faces: Vec<MycFace>, world: Option<&World>) {
    for f in faces {
        if let Ok(i) = flora.ground.binary_search_by_key(&f.site, |g| g.site) {
            let g = &mut flora.ground[i];
            g.myc = f.myc;
            g.myc_mineral = f.mineral;
            g.myc_energy = f.energy;
            g.net = f.net;
        }
    }
    match world {
        Some(w) => flora.rebuild_mycelium(w),
        None => {
            // Mass and faces only; the reads and the layouts at the first step.
            let m = &mut flora.mycelium;
            m.sums = vec![NetSums::default(); m.networks.len()];
            for g in flora.ground.iter().filter(|g| g.myc > 0.0 && g.net != 0) {
                if let Some(s) = m.sums.get_mut(g.net as usize - 1) {
                    s.faces += 1;
                    s.mass += g.myc;
                }
            }
            m.ensure(m.networks.len());
            m.stale = !m.networks.is_empty();
        }
    }
}

/// A face leaving the world (a terrain edit took its support): its mycelium, and the caps of a
/// troop standing on it, booked out as removed.
pub(crate) fn removed_face(m: &mut Mycelium, ledger: &mut FloraLedger, g: &Ground) {
    ledger.removed_organic_out += g.myc;
    ledger.removed_mineral_out += g.myc_mineral;
    ledger.removed_energy_out += g.myc_energy;
    for n in m.networks.iter_mut().flatten() {
        if n.troop.as_ref().is_some_and(|t| t.site == g.site) {
            m.lights = m.lights.wrapping_add(1);
            let tr = n.troop.take().expect("checked");
            ledger.removed_organic_out += tr.caps.organic;
            ledger.removed_mineral_out += tr.caps.mineral;
            ledger.removed_energy_out += tr.caps.energy;
            m.stale = true;
        }
    }
}

/// A dug face: its mycelium and a troop standing on it, as litter in the colony's parcel.
pub(crate) fn dug_face(m: &mut Mycelium, g: &Ground) -> Taken {
    let mut t = Taken { organic: g.myc, mineral: g.myc_mineral, energy: g.myc_energy };
    for n in m.networks.iter_mut().flatten() {
        if n.troop.as_ref().is_some_and(|tr| tr.site == g.site) {
            m.lights = m.lights.wrapping_add(1);
            t.add(n.troop.take().expect("checked").caps);
        }
    }
    m.stale = true;
    t
}

/// **Rule 9 on bare ground**: whether [`Flora::found_mycelium`] would take `site` (a support
/// face) on a world with no dead matter on it yet, from the face's darkness alone: an unbuilt
/// face whose capacity with no litter and no wood is above zero. A world with one such face
/// founds at least one network. The capgnawer's dark food gate asks it of a fresh world
/// before anything is seeded (`cubarium-voxel-sim`, `found.rs`).
pub fn mycelium_founds_bare(config: &FloraConfig, view: &VoxelView<'_>, site: Site) -> bool {
    if view.material_at(i64::from(site.x), site.y, site.z).is_built() {
        return false;
    }
    let dark = config.species(Species::Glowcap).darkness(view.sky_visibility(i64::from(site.x), site.y, site.z));
    config.mycelium.capacity(0.0, 0.0, dark, view.config.voxel_m * view.config.voxel_m) > 0.0
}

// ------------------------------------------------------------------------------ the calls

impl Flora {
    /// **Rule 9, a new world's networks**: on the best faces (most capacity first: logs, dark
    /// floors and deep litter), at least `found_spacing_m` apart, one network each
    /// ([`Flora::found_network`]), and `found_spacing_m` from every face a network that
    /// already lives holds (a re-found, or a map editor's fill over a living world). Returns
    /// how many were founded. World founding calls it (`cubarium-voxel-sim`, `habitat.rs`,
    /// the fungus stage), after the founder logs are laid.
    pub fn found_mycelium(&mut self, world: &World) -> usize {
        let view = world.view();
        let cfg = view.config;
        let area = cfg.voxel_m * cfg.voxel_m;
        let c = self.config.mycelium.clone();
        let sc = self.config.species(Species::Glowcap).clone();
        let mut cand: Vec<(f64, Site)> = Vec::new();
        for z in 0..cfg.depth {
            for x in 0..i64::from(cfg.width) {
                for y in view.supports_in_column(x, z) {
                    if view.material_at(x, y, z).is_built() {
                        continue;
                    }
                    let site = Site { x: x as u32, y, z };
                    let (litter, wood) = self.view().ground_at(site).map_or((0.0, 0.0), |g| (g.litter, g.dead_wood));
                    let dark = sc.darkness(sky_of(&self.sky, &view, site));
                    let k = c.capacity(litter, wood, dark, area);
                    if k > 0.0 {
                        cand.push((k, site));
                    }
                }
            }
        }
        cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let spacing = c.found_spacing_m.max(0.0);
        let cell = (spacing / cfg.voxel_m).ceil().max(1.0) as i64;
        let wrap = cfg.wrap().metres(cfg.voxel_m);
        let mut grid: FxHashMap<(i64, i64), Vec<Site>> = FxHashMap::default();
        let (gw, gd) = ((i64::from(cfg.width) + cell - 1) / cell, (i64::from(cfg.depth) + cell - 1) / cell);
        // The networks that already live keep their room: each face they hold is a site the
        // new ones stay `found_spacing_m` from.
        for g in self.ground.iter().filter(|g| g.net != 0) {
            grid.entry((i64::from(g.site.x) / cell, i64::from(g.site.z) / cell)).or_default().push(g.site);
        }
        let mut n = 0;
        for (_, site) in cand {
            let (cx, cz) = (i64::from(site.x) / cell, i64::from(site.z) / cell);
            let p = (f64::from(site.x) * cfg.voxel_m, f64::from(site.z) * cfg.voxel_m);
            let near = (-1..=1).any(|ox| {
                (-1..=1).any(|oz| {
                    grid.get(&((cx + ox).rem_euclid(gw), (cz + oz).rem_euclid(gd))).is_some_and(|v| {
                        v.iter().any(|o| {
                            let q = (f64::from(o.x) * cfg.voxel_m, f64::from(o.z) * cfg.voxel_m);
                            let dy = (f64::from(o.y) - f64::from(site.y)) * cfg.voxel_m;
                            wrap.dist2(p, q) + dy * dy < spacing * spacing
                        })
                    })
                })
            });
            if near {
                continue;
            }
            if self.found_network(world, site).is_some() {
                grid.entry((cx, cz)).or_default().push(site);
                n += 1;
            }
        }
        n
    }

    /// **One network founded at `site`** (rule 9's disc): every face within `found_radius_m`
    /// (by the film's support search from `site`'s row) that is nobody's and has capacity takes
    /// mycelium at its capacity, and the store starts half full, all booked
    /// `seeded_*_in`. `None` when `site` itself is somebody's or has no capacity.
    pub fn found_network(&mut self, world: &World, site: Site) -> Option<u32> {
        let view = world.view();
        let cfg = view.config;
        let area = cfg.voxel_m * cfg.voxel_m;
        let c = self.config.mycelium.clone();
        let sc = self.config.species(Species::Glowcap).clone();
        if !view.is_support(i64::from(site.x), site.y, site.z) {
            return None;
        }
        let r = (c.found_radius_m / cfg.voxel_m).max(0.0);
        let ri = r.floor() as i64;
        let mut disc: Vec<(Site, f64, f64)> = Vec::new();
        for dz in -ri..=ri {
            for dx in -ri..=ri {
                if ((dx * dx + dz * dz) as f64) > r * r + 1e-9 {
                    continue;
                }
                let Some((x, z)) = cfg.wrap().step(site.x, site.z, dx, dz) else { continue };
                let face = if dx == 0 && dz == 0 { Some(site) } else { crate::seeds::support_near(&view, i64::from(x), z, site.y) };
                let Some(face) = face else { continue };
                let (litter, wood, owned) = self.view().ground_at(face).map_or((0.0, 0.0, false), |g| (g.litter, g.dead_wood, g.net != 0 || g.myc > 0.0));
                if owned {
                    if face == site {
                        return None;
                    }
                    continue;
                }
                let dark = sc.darkness(sky_of(&self.sky, &view, face));
                let k = c.capacity(litter, wood, dark, area);
                if k > 0.0 {
                    disc.push((face, k, face_wetness(&view, &sc, face, dark)));
                } else if face == site {
                    return None;
                }
            }
        }
        disc.sort_by_key(|e| e.0);
        disc.dedup_by_key(|e| e.0);
        self.crowns.touched.restart();
        let (n_t, e_t) = (sc.n_tissue, sc.energy_density);
        let id = self.mycelium.alloc(Network { store: Taken::default(), wet_s: 0.0, flushes: 0, home: site, troop: None });
        let mut sums = NetSums::default();
        for &(face, k, w) in &disc {
            let i = crate::step::provisioned_slot(&self.config, &mut self.ground, face, &mut self.ledger);
            let g = &mut self.ground[i];
            g.myc = k;
            g.myc_mineral = n_t * k;
            g.myc_energy = e_t * k;
            g.net = id;
            self.ledger.seeded_organic_in += k;
            self.ledger.seeded_mineral_in += n_t * k;
            self.ledger.seeded_energy_in += e_t * k;
            self.ledger.myc_seeded += k;
            sums.add_face(face, k, k, w, c.dry_below);
        }
        let store = 0.5 * c.store_cap(sums.mass);
        let net = self.mycelium.networks[id as usize - 1].as_mut().expect("just made");
        net.store = Taken { organic: store, mineral: n_t * store, energy: e_t * store };
        if let Some((home, _)) = sums.home {
            net.home = home;
        }
        self.ledger.seeded_organic_in += store;
        self.ledger.seeded_mineral_in += n_t * store;
        self.ledger.seeded_energy_in += e_t * store;
        self.ledger.myc_seeded += store;
        self.mycelium.sums[id as usize - 1] = sums;
        Some(id)
    }

    /// **The networks' derived state rebuilt** from the ground and the world: each network's
    /// sums by one pass over the ground (what a load does), the troops' layouts and the
    /// cover map. The cycle under way starts again at its next first slice.
    pub fn rebuild_mycelium(&mut self, world: &World) {
        let view = world.view();
        let area = view.config.voxel_m * view.config.voxel_m;
        let c = &self.config.mycelium;
        let sc = self.config.species(Species::Glowcap);
        let m = &mut self.mycelium;
        let n = m.networks.len();
        m.sums = vec![NetSums::default(); n];
        m.acc = vec![NetSums::default(); n];
        m.fresh = vec![false; n];
        m.cycle = Cycle::default();
        for g in self.ground.iter().filter(|g| g.myc > 0.0 && g.net != 0) {
            let Some(s) = m.sums.get_mut(g.net as usize - 1) else { continue };
            let (w, _, k) = face_read(c, sc, &view, &self.sky, g, area);
            s.add_face(g.site, g.myc, k, w, c.dry_below);
        }
        m.ensure(n);
        rebuild_layouts(self, world);
    }

    /// Found a single-face network already in fruit for a frozen arena or a fixture.
    /// Both starting stocks are kg dry and enter through the same seed books as rule 9.
    /// Ordinary founding starts with a store and waits for rain instead.
    pub fn seed_troop(&mut self, world: &World, site: Site, myc: f64, caps: f64) -> Option<u32> {
        let view = world.view();
        if !(myc.is_finite() && myc > 0.0 && caps.is_finite() && caps > 0.0)
            || !view.is_support(i64::from(site.x), site.y, site.z)
            || self.view().ground_at(site).is_some_and(|g| g.net != 0 || g.myc > 0.0)
        {
            return None;
        }
        let sc = self.config.species(Species::Glowcap);
        let (n, e) = (sc.n_tissue, sc.energy_density);
        let c = &self.config.mycelium;
        let troop = Troop {
            site, peak: caps, age_s: c.troop_rise_s,
            caps: Taken { organic: caps, mineral: n * caps, energy: e * caps },
        };
        let id = self.mycelium.alloc(Network {
            home: site, store: Taken::default(), wet_s: 0.0, flushes: 1, troop: Some(troop),
        });
        self.crowns.touched.restart();
        let i = crate::step::provisioned_slot(&self.config, &mut self.ground, site, &mut self.ledger);
        let g = &mut self.ground[i];
        g.net = id;
        g.myc = myc;
        g.myc_mineral = n * myc;
        g.myc_energy = e * myc;
        self.ledger.seeded_organic_in += myc + caps;
        self.ledger.seeded_mineral_in += n * (myc + caps);
        self.ledger.seeded_energy_in += e * (myc + caps);
        self.ledger.myc_seeded += myc + caps;
        let (wet, _, k) = face_read(c, sc, &view, &self.sky, g, view.config.voxel_m.powi(2));
        let j = id as usize - 1;
        self.mycelium.sums[j].add_face(site, myc, k, wet, c.dry_below);
        let slots = layout(c, &view, id, 1, caps, site);
        for slot in &slots {
            self.mycelium.cover.entry(slot.site).or_default().push(id);
        }
        self.mycelium.layouts[j] = slots;
        self.mycelium.lights = self.mycelium.lights.wrapping_add(1);
        Some(id)
    }

    /// Test plumbing (MYC-DRAW's pictures and tests): **network `net`'s troop posed** on its
    /// home face, `peak` kg at its flush, `caps` kg standing (fewer than `peak`: eaten or fading
    /// from the edge inward), `age_s` since its flush; its layout and the cover map rebuilt
    /// from `world`. It books nothing, so the layer's books do not close over it: never for a
    /// running world. `false` when `net` does not live.
    #[doc(hidden)]
    pub fn pose_troop(&mut self, world: &World, net: u32, peak: f64, caps: f64, age_s: f64) -> bool {
        let sc = self.config.species(Species::Glowcap);
        let (n_t, e_t) = (sc.n_tissue, sc.energy_density);
        let Some(n) = self.mycelium.networks.get_mut((net as usize).wrapping_sub(1)).and_then(Option::as_mut) else {
            return false;
        };
        let caps = caps.clamp(0.0, peak.max(0.0));
        n.troop = Some(Troop { site: n.home, caps: Taken { organic: caps, mineral: n_t * caps, energy: e_t * caps }, peak: peak.max(0.0), age_s });
        rebuild_layouts(self, world);
        true
    }

    /// **Caps eaten** from network `net`'s troop: up to `want`, pro rata, booked consumed and
    /// `caps_taken`. `None` when there is no troop or nothing to take.
    pub fn take_caps(&mut self, net: u32, want: f64) -> Option<Taken> {
        let tr = self.mycelium.networks.get_mut((net as usize).checked_sub(1)?)?.as_mut()?.troop.as_mut()?;
        let caps = &mut tr.caps;
        let taken = take_pool(&mut caps.organic, &mut caps.mineral, &mut caps.energy, want)?;
        if caps.organic <= 0.0 {
            self.mycelium.lights = self.mycelium.lights.wrapping_add(1);
        }
        // A bite anywhere changes the offer everywhere in the troop. Invalidate
        // all those mouth plans before the next body's serial claim.
        for s in &self.mycelium.layouts[net as usize - 1] {
            self.crowns.touched.ground(s.site);
        }
        self.ledger.caps_taken += taken.organic;
        Some(self.book_consumed(taken))
    }

    /// **Mycelium grazed** off `site`'s ground pool: up to `want` and at most the edible share
    /// ([`FloraView::edible_mycelium_at`]), pro rata, booked consumed and `myc_taken`. (Named
    /// for the ground pool; the glowcap stands' own take is gone, MYC-CLEAN.)
    pub fn take_ground_mycelium(&mut self, site: Site, want: f64) -> Option<Taken> {
        let i = self.ground.binary_search_by_key(&site, |g| g.site).ok()?;
        let edible = self.view().edible_mycelium_at(site);
        let want = if want.is_finite() { want.min(edible) } else { want };
        self.crowns.touched.ground(site);
        let g = &mut self.ground[i];
        let taken = take_pool(&mut g.myc, &mut g.myc_mineral, &mut g.myc_energy, want)?;
        if !(g.myc > 0.0) {
            g.myc = 0.0;
            g.myc_mineral = 0.0;
            g.myc_energy = 0.0;
            g.net = 0;
        }
        self.ledger.myc_taken += taken.organic;
        Some(self.book_consumed(taken))
    }
}

impl<'a> FloraView<'a> {
    /// Every standing troop, with its network's id, in id order.
    pub fn troops(&self) -> impl Iterator<Item = (u32, &'a Troop)> + use<'a> {
        let m: &'a Mycelium = self.mycelium;
        m.networks
            .iter()
            .enumerate()
            .filter_map(|(i, n)| n.as_ref().and_then(|n| n.troop.as_ref()).map(|t| (i as u32 + 1, t)))
    }

    /// Revision of the troops that can emit light. Derived, never saved.
    pub fn troop_lights_revision(&self) -> u64 {
        self.mycelium.lights
    }

    /// A troop with a cap still standing here. Overlapping layouts can uncover
    /// an earlier troop as the later one is eaten.
    pub fn troop_at(&self, site: Site) -> Option<u32> {
        self.mycelium.cover.get(&site)?.iter().rev().copied().find(|&net| {
            self.filled_slots(net).any(|(s, _)| s.site == site)
        })
    }

    fn filled_slots(&self, net: u32) -> impl Iterator<Item = (&CapSlot, f64)> {
        let mut left = self.edible_caps(net);
        self.mycelium.layouts.get(net as usize - 1).into_iter().flatten().map_while(move |s| {
            if !(left > 0.0 && s.mass > 0.0) {
                return None;
            }
            let fill = (left / s.mass).min(1.0);
            left -= s.mass;
            Some((s, fill))
        })
    }

    /// The caps network `net`'s troop holds, kg: all of a cap is edible.
    pub fn edible_caps(&self, net: u32) -> f64 {
        self.mycelium.get(net).and_then(|n| n.troop.as_ref()).map_or(0.0, |t| t.caps.organic.max(0.0))
    }

    /// The mycelium a grazer can reach on `site`: `graze_fraction` of the face's.
    pub fn edible_mycelium_at(&self, site: Site) -> f64 {
        self.ground_at(site).map_or(0.0, |g| self.edible_ground_mycelium(g))
    }

    /// As [`Self::edible_mycelium_at`] during a ground scan, without a second lookup.
    pub fn edible_ground_mycelium(&self, g: &Ground) -> f64 {
        self.config.mycelium.graze_fraction.clamp(0.0, 1.0) * g.myc.max(0.0)
    }

    /// Network `net`, if it lives.
    pub fn network(&self, net: u32) -> Option<&'a Network> {
        self.mycelium.get(net)
    }

    /// Every living network's id, in order.
    pub fn network_ids(&self) -> impl Iterator<Item = u32> + use<'a> {
        let m: &'a Mycelium = self.mycelium;
        m.networks.iter().enumerate().filter(|(_, n)| n.is_some()).map(|(i, _)| i as u32 + 1)
    }

    /// Network `net`'s sums at its last closed cycle (or the load's rebuild).
    pub fn network_sums(&self, net: u32) -> Option<NetSums> {
        self.mycelium.get(net)?;
        self.mycelium.sums.get(net as usize - 1).copied()
    }

    /// **Every cap as drawn**, appended to `out` in network then slot order: a troop's layout
    /// filled from the middle out to what it holds now, so eaten and faded caps go from the
    /// edge inward. Nothing for a network without a troop.
    pub fn troop_caps(&self, out: &mut Vec<CapDraw>) {
        for (net, _) in self.troops() {
            for (slot, (s, fill)) in self.filled_slots(net).enumerate() {
                out.push(CapDraw {
                    id: (1u64 << 63) | (u64::from(net) << 8) | (slot as u64 & 0xff),
                    site: s.site,
                    size: s.size,
                    fill: fill as f32,
                    lit: true,
                    net,
                });
            }
        }
    }
}
