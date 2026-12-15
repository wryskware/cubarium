//! **Light and flight** (S3 of the senses pass; `design/7_Research/senses-review-2026-10-06.md`
//! §1, §2 and §5 S3, with Astra's design in `design/7_Research/astra-senses-2026-10-06.md` and
//! Wrysk's choices D1–D3): the bright things, the one photoreceptor that reads them, and the
//! two lineages that follow them — the bellwing (no form vision: smell leads, brightness
//! steers) and the capgnawer (the glowcaps' cyan, weakly, when hungry and with no fungal
//! scent near). Every number is [`LightConfig`]'s or the lineage's [`crate::SenseTable`]'s.
//!
//! # Beacons ([`Beacon`])
//!
//! - **Flowers** — a bloomcrown's head holding nectar, a lanternberry's open flowers holding
//!   nectar, a latticevine face in flower holding nectar: near-IR reflectors, bright by the
//!   light falling on them (`sky × daylight`) × a reflectance that rises with the nectar they
//!   hold ([`flower_reflectance_at`], Wrysk 2026-10-09), dark at night. A whole plant is
//!   never a beacon; only its flower, and only while it holds nectar.
//! - **Glowcaps** — a glowcap with a cap: its own cyan light. A still cyan light draws a body
//!   only within its lineage's `senses.cyan_m` (the bellwing's, about a metre).
//! - **Lures** — a lanternjaw's lit lure, awake: its own cyan light, at the middle of its
//!   strike capsule inside its jaw band ([`lure_point`]); **moving** when the lanternjaw has
//!   moved within the still window ([`crate::moved_recently`]). **It mimics a flower**
//!   (BELLWING): it also emits near-IR ([`LightConfig::lure_nir`] × a flower's reflectance), so an
//!   eye with the `nir` channel sees its near-IR and its cyan together and reads it as a flower —
//!   the near-IR class ([`BeaconKind::class_seen`]); an eye without near-IR sees its cyan alone. It
//!   lays a flower's nectar scent too ([`LightConfig::lure_scent`], on its lanternjaw's
//!   face), so a flyer led by smell comes within sight of it. A visit that finds no nectar
//!   is a failed near-IR visit — the mimic's cost to the flowers' signal.
//!
//! Flowers and glowcaps are indexed on the plant clock. Colony edits update their
//! sources and the sky samples reached by terrain changes. Lures are read live.
//!
//! # The photoreceptor ([`refresh_light`])
//!
//! A beacon's **contrast** is its brightness over the light around it plus a floor (the
//! darkest background): a lure or a glowcap is bright in a cave and at night and washed out
//! in the open sun; a flower is bright by day and dark at night. The received **level** is
//! the contrast × `1 / (1 + (d / half_m)²)` (3D distance from the eye). Within the lineage's
//! `light_m`, at its `light_min` or above, on a clear terrain line: the brightest **still**
//! beacon not under a failed-visit mark is its beacon, the brightest **moving** one its
//! repellent. A body without the `nir` channel sees glowcaps and lures only. **Looming** is
//! the nearest moving body of another lineage within `loom_m` — but not, to a body drawn to a
//! lure, the lit lanternjaw or a strike begun on it while lured (LJ-HUNT,
//! [`LightConfig::lure_masks_loom`]: the lure entrances).
//!
//! # The bellwing ([`steer_flyer`])
//!
//! Over its hover-sip heuristic, while its table is live:
//! 1. a sip at the mouth stands (and a visit there was rewarded);
//! 2. **a looming shadow repels**: away from it and up;
//! 3. fed, perched, dropping or blocked: its heuristic's answer stands;
//! 4. **a moving light repels** when it outshines the brightest still one;
//! 5. **a still light attracts**: the approach — toward it, down or up to it, slowing near
//!    it, mouth held open; within `visit_m` it inspects; an inspection that brings no sip
//!    within `visit_s` **fails**: the place is marked "no reward here" for `mark_s` and the
//!    bellwing goes back to its search;
//! 6. **smell leads**: up the nectar plume's gradient where it smells it, in 3D — the
//!    plume comes from the flower head, so it leads to the flower, at its height
//!    (NECTAR-SCENT, [`crate::scent::nectar_plume`]);
//! 7. otherwise its heuristic (the wander, its flower fan).
//!
//! **LEADS-PAY** (`step::rove`): the approach (5) and the scent (6) are leads. A body that
//! has steered by leads for its `lead_give_up_bl` budget since its last sip gives the lead
//! up: the still light, or the plume's main source, is marked as a failed visit marks it
//! (unlearned), and its heuristic's answer stands. (It was found with nectar laid on the
//! ground at the plant's rooting face, which held hungry bellwings circling a metre or two
//! off the flower all night; NECTAR-SCENT moved the scent into the air at the bloom.)
//!
//! # Learning which light pays (S3b, [`expectation`])
//!
//! A flyer keeps a reward expectation per beacon **class** — near-IR (flowers) and cyan
//! (glowcaps, lures) — as an offset from the innate value ([`LightConfig::nir_innate`],
//! [`LightConfig::cyan_innate`]) in its percept record. A sip bout moves the class it came to
//! (the inspected beacon's, else near-IR: it sips at a flower) `learn_rate` of the way to 1; a
//! failed visit moves the visited class the same way to 0; the offset relaxes back with time
//! constant `forget_s`. A still beacon draws it by **level × expectation**, and a class
//! expected to pay under `expect_min` is not approached at all. A naive bellwing (both
//! classes innate) ranks beacons by level alone, as in S3: it falls for a still lure; an
//! experienced one passes it by. The spatial failed-visit mark stays as it is. Off
//! ([`LightConfig::learn`]): by level alone.
//!
//! # Two repairs (S3b)
//!
//! - **A beacon it cannot reach is given up**: a flyer steering for a still beacon short of
//!   it that has not moved for `visit_s` (wedged under a crown, against a wall) marks the
//!   place as a failed visit would, without learning from it ([`crate::FaunaLedger::stalled_visits`]).
//! - **Looming is an approach**: a moving body looms only while it closes on the eye fast
//!   enough to reach it within [`LightConfig::loom_tau_s`] (time to contact); a grazer
//!   cropping past or a capgnawer crossing under a hovering bellwing does not.
//!
//! # The capgnawer ([`steer_glow`], D2)
//!
//! Its fungal chemistry first (its forager's `Chem`): only hungry, with the chemistry under
//! [`LightConfig::glow_scent_gate`] and no food at its mouth, does a still cyan light within
//! its short `light_m` draw it; the inspection and the mark are the bellwing's.

use crate::own::{claim, side, Own};
use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraView, Species, StandLayer};
use serde::{Deserialize, Serialize};

use crate::perception::{LightReading, TerrainOnly, Visit};
use crate::{Actions, Animal, FaunaConfig, LightConfig, MobilityMode};

/// What a beacon is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BeaconKind {
    /// A flower holding nectar (near-IR, reflected).
    Flower,
    /// A glowcap's cap (cyan, emitted).
    Glowcap,
    /// A lanternjaw's lit lure (cyan, emitted).
    Lure,
}

/// The learned classes ([`BeaconKind::class`]): near-IR reflectors and cyan emitters.
pub const CLASSES: usize = 2;
/// The near-IR class (flowers).
pub const NIR: usize = 0;
/// The cyan class (glowcaps, lures).
pub const CYAN: usize = 1;

/// A kill's prey counts as **naive** about cyan (the readout
/// [`crate::FaunaLedger::naive_kills`]) while its cyan expectation is at least this fraction
/// of the innate value: a readout cut, not ecology.
pub const NAIVE_FRACTION: f64 = 0.5;

/// **What a flyer's light steer did with a controller sample** (S3b, the time budget,
/// [`crate::FaunaLedger::light_budget`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightMode {
    /// Sipping at its mouth.
    Sip,
    /// Evading a looming body.
    Loom,
    /// Fed, perched, dropping or blocked: its heuristic's answer.
    Held,
    /// Turned from a moving light.
    Repel,
    /// Gave up a beacon it stalled short of.
    Stall,
    ApproachFlower,
    ApproachGlowcap,
    ApproachLure,
    InspectFlower,
    InspectGlowcap,
    InspectLure,
    /// Led up the nectar smell.
    Scent,
    /// Its heuristic's search (wander, its flower fan).
    Search,
}

impl LightMode {
    pub const COUNT: usize = 13;
    pub const NAMES: [&'static str; 13] = [
        "sip", "loom", "held", "repel", "stall", "approach_flower", "approach_glowcap", "approach_lure", "inspect_flower", "inspect_glowcap", "inspect_lure", "scent", "search",
    ];

    fn approach(kind: u8) -> LightMode {
        match BeaconKind::from_index(kind) {
            BeaconKind::Flower => LightMode::ApproachFlower,
            BeaconKind::Glowcap => LightMode::ApproachGlowcap,
            BeaconKind::Lure => LightMode::ApproachLure,
        }
    }

    fn inspect(kind: u8) -> LightMode {
        match BeaconKind::from_index(kind) {
            BeaconKind::Flower => LightMode::InspectFlower,
            BeaconKind::Glowcap => LightMode::InspectGlowcap,
            BeaconKind::Lure => LightMode::InspectLure,
        }
    }
}

impl BeaconKind {
    pub const COUNT: usize = 3;

    /// Its learned class to an eye without near-IR: [`NIR`] for a flower, [`CYAN`] for a glowcap
    /// or a lure ([`BeaconKind::class_seen`] for an eye with it).
    pub fn class(self) -> usize {
        match self {
            BeaconKind::Flower => NIR,
            BeaconKind::Glowcap | BeaconKind::Lure => CYAN,
        }
    }
    /// Its class to an eye with (`nir`) or without the near-IR channel: a lure that shows near-IR
    /// ([`LightConfig::lure_nir`] > 0) is a flower — [`NIR`] — to a near-IR eye; otherwise
    /// [`BeaconKind::class`].
    pub fn class_seen(self, cfg: &LightConfig, nir: bool) -> usize {
        match self {
            BeaconKind::Lure if nir && cfg.lure_nir > 0.0 => NIR,
            k => k.class(),
        }
    }

    pub const ALL: [BeaconKind; 3] = [BeaconKind::Flower, BeaconKind::Glowcap, BeaconKind::Lure];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(k: u8) -> BeaconKind {
        match k {
            0 => BeaconKind::Flower,
            1 => BeaconKind::Glowcap,
            _ => BeaconKind::Lure,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BeaconKind::Flower => "flower",
            BeaconKind::Glowcap => "glowcap",
            BeaconKind::Lure => "lure",
        }
    }
}

/// **One bright thing** (module note): its kind, where it shines from (ring `x`, `z`,
/// height `y`, metres), the terrain sky visibility there (`0..=1`), its level — a lure's
/// lit fraction, a flower's nectar fill (its nectar over a full flower's,
/// `fauna.scent.nectar_full`, at most 1), 1 for a glowcap — and whether it moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beacon {
    pub kind: BeaconKind,
    pub x: f64,
    pub z: f64,
    pub y_m: f64,
    pub sky: f64,
    pub power: f64,
    pub moving: bool,
    /// The lure's body (0 for a flower or a glowcap).
    pub body: u64,
}

impl Beacon {
    /// Its brightness to an eye without near-IR: a flower's reflected light, a glowcap's or a
    /// lure's own cyan.
    pub fn brightness(&self, cfg: &LightConfig, daylight: f64) -> f64 {
        self.brightness_seen(cfg, daylight, false)
    }

    /// Its brightness to an eye with (`nir`) or without the near-IR channel: a lure shows a near-IR eye
    /// its near-IR ([`LightConfig::lure_nir`] × `flower_reflectance`) on top of its cyan.
    ///
    /// A flower's is the light falling on it × its reflectance, and **its nectar reflects
    /// near-IR** (Wrysk 2026-10-09): the reflectance rises with its fill, from `1 −
    /// nectar_nir_share` of `flower_reflectance` nearly drained to all of it full
    /// ([`flower_reflectance_at`]). A drained flower is dimmer: an honest signal. The lure
    /// mimics a full flower in full light.
    pub fn brightness_seen(&self, cfg: &LightConfig, daylight: f64, nir: bool) -> f64 {
        match self.kind {
            BeaconKind::Flower => flower_reflectance_at(cfg, self.power) * self.sky.clamp(0.0, 1.0) * daylight.clamp(0.0, 1.0),
            BeaconKind::Glowcap => cfg.glowcap_emission.max(0.0),
            BeaconKind::Lure => {
                let mimic = if nir { cfg.lure_nir.max(0.0) * cfg.flower_reflectance.max(0.0) } else { 0.0 };
                (cfg.lure_emission.max(0.0) + mimic) * self.power.clamp(0.0, 1.0)
            }
        }
    }

    /// Its contrast to an eye without near-IR: brightness over the light around it plus the floor.
    pub fn contrast(&self, cfg: &LightConfig, daylight: f64) -> f64 {
        self.contrast_seen(cfg, daylight, false)
    }

    /// Its contrast to an eye with (`nir`) or without the near-IR channel.
    pub fn contrast_seen(&self, cfg: &LightConfig, daylight: f64, nir: bool) -> f64 {
        let around = self.sky.clamp(0.0, 1.0) * daylight.clamp(0.0, 1.0);
        let b = self.brightness_seen(cfg, daylight, nir);
        let den = around + cfg.background_floor.max(0.0);
        if den > 0.0 { b / den } else if b > 0.0 { f64::INFINITY } else { 0.0 }
    }
}

/// **A flower's near-IR reflectance at nectar fill `fill`** (`0..=1`, Beacon::brightness_seen):
/// `flower_reflectance · (1 − s + s · fill)`, `s` the [`LightConfig::nectar_nir_share`].
pub fn flower_reflectance_at(cfg: &LightConfig, fill: f64) -> f64 {
    let s = cfg.nectar_nir_share.clamp(0.0, 1.0);
    cfg.flower_reflectance.max(0.0) * (1.0 - s + s * fill.clamp(0.0, 1.0))
}

/// **The reward expectation** of `kind`'s class in the record `p` at tick `now` (module note,
/// "Learning"): the innate value plus the learned offset, relaxed over `forget_s`.
pub fn expectation(cfg: &LightConfig, p: &crate::perception::Percept, kind: BeaconKind, now: u64) -> f64 {
    expectation_of(cfg, p, kind.class(), now)
}

/// [`expectation`] of the class `c` ([`NIR`] or [`CYAN`]).
pub fn expectation_of(cfg: &LightConfig, p: &crate::perception::Percept, c: usize, now: u64) -> f64 {
    let innate = if c == NIR { cfg.nir_innate } else { cfg.cyan_innate };
    let offset = p.expect[c];
    if offset == 0.0 {
        return innate;
    }
    let tau = cfg.forget_s * f64::from(crate::TICK_HZ);
    let dt = now.saturating_sub(p.expect_tick) as f64;
    let decay = if tau > 0.0 { (-dt / tau).exp() } else { 0.0 };
    innate + offset * decay
}

/// Move the class `kind` has to the eye of `founder` ([`BeaconKind::class_seen`]) in the
/// record of `id` toward `outcome` (1 a sip, 0 a failed visit) by `learn_rate` (module
/// note); both offsets are brought up to now first.
fn learn(fauna: &mut Own<'_>, founder: crate::Founder, kind: BeaconKind, outcome: f64) {
    let cfg = fauna.config.light;
    if !cfg.learn {
        return;
    }
    let c = kind.class_seen(&cfg, fauna.config.founder(founder).senses.nir);
    let now = fauna.tick;
    let p = side!(fauna, percepts).entry();
    let now_e = [expectation_of(&cfg, p, NIR, now), expectation_of(&cfg, p, CYAN, now)];
    let innate = [cfg.nir_innate, cfg.cyan_innate];
    let mut e = now_e;
    e[c] += cfg.learn_rate.clamp(0.0, 1.0) * (outcome - e[c]);
    p.expect = [e[0] - innate[0], e[1] - innate[1]];
    p.expect_tick = now;
}

/// Whether the body `id` of `founder` is naive about the lure's class to its eye now (cyan,
/// or near-IR for a near-IR eye when the lure mimics a flower; the readout cut [`NAIVE_FRACTION`]): a
/// body with no record is.
pub(crate) fn naive(fauna: &(impl crate::live::AsSee + ?Sized), id: u64, founder: crate::Founder) -> bool {
    let fauna = &fauna.see();
    let cfg = fauna.config.light;
    let c = BeaconKind::Lure.class_seen(&cfg, fauna.config.founder(founder).senses.nir);
    let innate = if c == NIR { cfg.nir_innate } else { cfg.cyan_innate };
    fauna.side.percepts().get(&id).is_none_or(|p| expectation_of(&cfg, p, c, fauna.tick) >= NAIVE_FRACTION * innate)
}

/// The level a beacon of `contrast` is received at `d` metres (module note).
pub fn received(cfg: &LightConfig, contrast: f64, d: f64) -> f64 {
    let half = cfg.half_m.max(1e-9);
    contrast / (1.0 + (d / half) * (d / half))
}

#[path = "spread_beacons.rs"]
mod spread_beacons;
pub(crate) use spread_beacons::BeaconOrder;
use spread_beacons::SpreadBeacons;

/// Contiguous snapshot for callers requesting the entire ordered list.
#[doc(hidden)]
#[derive(Clone, Debug, Default)]
pub struct BeaconList {
    list: Vec<Beacon>,
    scent: Vec<f64>,
}

impl std::ops::Deref for Beacons {
    type Target = BeaconList;
    fn deref(&self) -> &BeaconList {
        match &self.spread {
            Some(s) => s.packed(self),
            None => &self.packed,
        }
    }
}

/// The animals' static light and scent sources. Spread steps and colony edits
/// patch the ordered emitter slots from the plant journal. Local terrain edits
/// change only the sky of emitters whose ray fan reaches an edited cell.
/// A missing journal or a bulk edit builds the sources and index afresh.
#[derive(Clone, Debug, Default)]
pub struct Beacons {
    /// Plant tick, terrain version, crown generation and splice epoch at the last read.
    /// The crown stamps distinguish edits between two reads in the same tick.
    stamp: Option<(u64, u64, u64, u64, u64)>,
    /// What the full build was made under; `None` for a hand-placed list.
    key: Option<BuildKey>,
    /// The full build's entries (the tree's), each with its source and its share as last
    /// read (`built_scent`). A dropped slot has `live[i] == u32::MAX`. A whole build
    /// stores live ranks here. The spread clock resolves ranks in its ordered slabs.
    built: Vec<Beacon>,
    built_scent: Vec<f64>,
    sources: Vec<Source>,
    /// POLLINATION: every vine bloom source's faces, `(storage slot, face)`, as
    /// [`Source::Bloom`] ranges index them.
    members: Vec<(u32, cubarium_voxel_flora::Face)>,
    live: Vec<u32>,
    packed: BeaconList,
    spread: Option<Box<SpreadBeacons>>,
    index: Option<BeaconNode>,
    /// PLANT-SPREAD E: on a spread plant step, the fixed-shape index instead
    /// ([`crate::beacon_grid`]), patched with the slice's splices; the world's
    /// `(width, depth, voxel_m)` it is laid on, `None` on a whole plant step.
    grid: Option<crate::beacon_grid::BeaconGrid>,
    grid_dims: Option<(u32, u32, f64)>,
    /// FAUNA-MAPS M2 (PLANT-CLOCK): where the plant layer's change list stood at the last read.
    /// While the build's key holds and the list reaches back to
    /// it, a new tick re-reads only the built entries whose stand or vine faces it names: every
    /// other one is, to the bit, what the last read found.
    touch: Option<cubarium_voxel_flora::TouchCursor>,
    /// How many of `sources` lead with a [`Source::Stand`] (ascending in `at`, as built).
    stand_sources: usize,
    /// Troops follow stands and precede blooms in a full build.
    troop_sources: usize,
    /// Every vine bloom member's `(slot, entry)`, by slot.
    by_slot: Vec<(u32, u32)>,
    /// PLANT-SPREAD F: the cover's [`cubarium_voxel_flora::Cover::reshapes`] at the last build
    /// or listed read.
    reshapes: Option<u64>,
    /// BEACON-PATCH: the crowns' [`cubarium_voxel_flora::CrownCache::spread_epoch`] at the last
    /// read: the whole live read ([`Beacons::live_update`]) holds only while it is unchanged.
    epoch: Option<u64>,
    /// Statistics: ticks read from the change list, and ticks read whole.
    pub(crate) listed: u64,
    pub(crate) whole: u64,
    /// BEACON-PATCH statistics: full builds, stand entries read afresh (their wood moved or
    /// their kind changed), and listed reads that read the vine blooms afresh.
    pub(crate) full: u64,
    #[cfg(test)]
    pub(crate) sky_reads: u64,
    #[cfg(test)]
    pub(crate) sky_candidates: u64,
    #[cfg(test)]
    pub(crate) patched_cells: u64,
    pub(crate) afresh: u64,
    pub(crate) blooms: u64,
}

/// What a full beacon build read the plant layer under (REFLEX-FIX): while it holds, the
/// layer has only been withdrawn from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BuildKey {
    generation: u64,
    /// The plant tick too when the layer gives no generation (a hand-built view): then
    /// every tick builds afresh, as before.
    tick: u64,
    terrain: u64,
    world: Option<u64>,
    stands: usize,
    faces: usize,
    vines: usize,
    /// Matter introduced by hand (a fixture's spur, a seeding) moves this.
    seeded_bits: u64,
    nectar_full_bits: u64,
}

impl BuildKey {
    fn of(view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64) -> BuildKey {
        let generation = fv.crowns.generation();
        BuildKey {
            generation,
            tick: if generation == 0 { fv.tick } else { 0 },
            terrain: view.terrain_version,
            world: view.terrain_cache_key().map(|k| k.0),
            stands: fv.stands.len(),
            faces: fv.cover.face_count(),
            vines: fv.cover.vines().len(),
            seeded_bits: fv.ledger.seeded_organic_in.to_bits(),
            nectar_full_bits: nectar_full.to_bits(),
        }
    }
}

/// What [`Beacons::reread`] found of one built entry.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Reread {
    /// Its beacon or share changed, or it dropped out or came back.
    changed: bool,
    /// It dropped out or came back: `list` wants [`Beacons::relist`].
    relist: bool,
    /// Its place, kind or share rose: the tree's bounds no longer hold it (the cells' index
    /// reads its cell again either way).
    bounds: bool,
}

impl Reread {
    const SAME: Reread = Reread { changed: false, relist: false, bounds: false };
}

/// Where a built beacon was read from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// Placed by hand (a test).
    #[cfg_attr(not(test), allow(dead_code))]
    Fixed,
    /// The stand at `at` in the view's stands, as it was built: its site, species and
    /// wood (its geometry's key).
    Stand { at: u32, site: cubarium_voxel_flora::Site, species: Species, wood_bits: u64, sky_row: u32 },
    /// One cyan light at a fruiting network's troop centre.
    Troop { net: u32 },
    /// A latticevine bloom (POLLINATION, `VineConfig::faces_per_bloom`): the covered faces
    /// `members[first..first + len]` of [`Beacons`], in flower when built. Read as one flower
    /// holding their nectar together.
    Bloom { first: u32, len: u32, sky_cell: u32 },
}

/// A shared spatial tree of the static beacons. Bounds are in metres, at the
/// flower's height; max_share bounds emission for exact strongest-source queries.
#[derive(Clone, Debug)]
struct BeaconNode {
    lo: [f64; 3],
    hi: [f64; 3],
    max_share: f64,
    sum_share: f64,
    children: Option<Box<[BeaconNode; 2]>>,
    entries: Vec<usize>,
}

impl BeaconNode {
    fn build(list: &[Beacon], scent: &[f64], entries: Vec<usize>) -> Option<Self> {
        Self::build_split(list, scent, entries, None)
    }

    /// [`BeaconNode::build`] of a node its parent split on `axis`. PLANT-SPREAD C: each split
    /// selects its median instead of sorting the whole node (the halves are the same sets),
    /// and a leaf sorts its few entries as the sorted split left them: the same tree.
    fn build_split(list: &[Beacon], scent: &[f64], mut entries: Vec<usize>, parent: Option<usize>) -> Option<Self> {
        if entries.is_empty() {
            return None;
        }
        let point = |i: usize| [list[i].x, list[i].y_m, list[i].z];
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut max_share: f64 = 0.0;
        let mut sum_share = 0.0;
        for &i in &entries {
            let p = point(i);
            for axis in 0..3 {
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
            if list[i].kind == BeaconKind::Flower {
                let share = scent.get(i).copied().unwrap_or(1.0).max(0.0);
                max_share = max_share.max(share);
                sum_share += share;
            }
        }
        let order = |axis: usize| move |a: &usize, b: &usize| point(*a)[axis].total_cmp(&point(*b)[axis]).then(a.cmp(b));
        let children = if entries.len() > 8 {
            let axis = (0..3)
                .max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b])))
                .unwrap();
            let mid = entries.len() / 2;
            entries.select_nth_unstable_by(mid, order(axis));
            let right = entries.split_off(mid);
            let left = std::mem::take(&mut entries);
            Some(Box::new([
                Self::build_split(list, scent, left, Some(axis)).unwrap(),
                Self::build_split(list, scent, right, Some(axis)).unwrap(),
            ]))
        } else {
            if let Some(axis) = parent {
                entries.sort_unstable_by(order(axis));
            }
            None
        };
        Some(Self {
            lo,
            hi,
            max_share,
            sum_share,
            children,
            entries,
        })
    }

    /// **[`BeaconNode::build`] on the compute pool** (PLANT-SPREAD D: a spread plant step
    /// rebuilds the tree every tick): the top [`PAR_LEVELS`] splits are made here exactly as
    /// the serial build makes them, the subtrees under them are built side by side, and the
    /// nodes are joined in place. The same tree, node for node.
    fn build_parallel(list: &[Beacon], scent: &[f64], entries: Vec<usize>, threads: usize) -> Option<Self> {
        if threads <= 1 || entries.len() < PAR_MIN {
            return Self::build(list, scent, entries);
        }
        let mut todo: Vec<(Vec<usize>, Option<usize>)> = Vec::new();
        let draft = Self::draft(list, scent, entries, None, PAR_LEVELS, &mut todo)?;
        let jobs: Vec<crate::par::Job<'_, Option<BeaconNode>>> = todo
            .into_iter()
            .map(|(e, parent)| -> crate::par::Job<'_, Option<BeaconNode>> { Box::new(move || Self::build_split(list, scent, e, parent)) })
            .collect();
        let mut built = crate::par::run(threads, jobs).into_iter();
        Some(draft.finish(&mut built))
    }

    /// The top `levels` splits of [`BeaconNode::build_split`], each subtree under them left to
    /// build (`todo`, in the order the serial build would reach them).
    fn draft(list: &[Beacon], scent: &[f64], mut entries: Vec<usize>, parent: Option<usize>, levels: u32, todo: &mut Vec<(Vec<usize>, Option<usize>)>) -> Option<Draft> {
        if entries.is_empty() {
            return None;
        }
        if levels == 0 || entries.len() <= 8 {
            todo.push((entries, parent));
            return Some(Draft::Todo);
        }
        // As `build_split` makes an inner node.
        let point = |i: usize| [list[i].x, list[i].y_m, list[i].z];
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut max_share: f64 = 0.0;
        let mut sum_share = 0.0;
        for &i in &entries {
            let p = point(i);
            for axis in 0..3 {
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
            if list[i].kind == BeaconKind::Flower {
                let share = scent.get(i).copied().unwrap_or(1.0).max(0.0);
                max_share = max_share.max(share);
                sum_share += share;
            }
        }
        let order = |axis: usize| move |a: &usize, b: &usize| point(*a)[axis].total_cmp(&point(*b)[axis]).then(a.cmp(b));
        let axis = (0..3).max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b]))).unwrap();
        let mid = entries.len() / 2;
        entries.select_nth_unstable_by(mid, order(axis));
        let right = entries.split_off(mid);
        let left = std::mem::take(&mut entries);
        let l = Self::draft(list, scent, left, Some(axis), levels - 1, todo).expect("a half of a split holds entries");
        let r = Self::draft(list, scent, right, Some(axis), levels - 1, todo).expect("a half of a split holds entries");
        Some(Draft::Split { lo, hi, max_share, sum_share, kids: Box::new([l, r]) })
    }

    fn distance(&self, p: (f64, f64, f64), ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
        let ring = ring.into();
        let gap = |v: f64, axis: usize| (self.lo[axis] - v).max(0.0).max(v - self.hi[axis]);
        let x = p.0.rem_euclid(ring.x_m);
        let dx = gap(x, 0).min(gap(x - ring.x_m, 0)).min(gap(x + ring.x_m, 0));
        let dy = gap(p.1, 1);
        let dz = if ring.z_m > 0.0 {
            let z = p.2.rem_euclid(ring.z_m);
            gap(z, 2).min(gap(z - ring.z_m, 2)).min(gap(z + ring.z_m, 2))
        } else { gap(p.2, 2) };
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    fn within(&self, p: (f64, f64, f64), ring: impl Into<cubarium_voxel::WrapM> + Copy, radius: impl Fn(f64) -> f64 + Copy, out: &mut Vec<usize>) {
        let ring = ring.into();
        if self.distance(p, ring) > radius(self.lo[1]) {
            return;
        }
        if let Some(children) = &self.children {
            for child in children.iter() {
                child.within(p, ring, radius, out);
            }
        } else {
            out.extend_from_slice(&self.entries);
        }
    }

    /// Refine bounds only until the pre-occlusion sum is known to cross the
    /// sensory floor. Aggregate emission gives a conservative upper bound, so
    /// whole distant regions can be rejected without reading their flowers.
    fn reaches(&self, upper: &impl Fn(&Self) -> f64, score: &impl Fn(usize) -> f64,
        threshold: f64, floor: f64) -> bool {
        let root_bound = upper(self);
        let mut pending = vec![(self, root_bound)];
        let mut remaining = root_bound;
        let mut total = 0.0;
        // Floating point cancellation in the running bound must not exclude a
        // source region at a floor boundary. This is numerical slack, not scent.
        let slack = 1e-12 * root_bound.abs().max(1.0);
        while total < floor {
            if total + remaining + slack < floor { return false; }
            let Some((node, bound)) = pending.pop() else { return false; };
            remaining -= bound;
            if let Some(children) = &node.children {
                let bounds = [upper(&children[0]), upper(&children[1])];
                let first = usize::from(bounds[1] > bounds[0]);
                for i in [1 - first, first] {
                    if bounds[i] > 0.0 {
                        remaining += bounds[i];
                        pending.push((&children[i], bounds[i]));
                    }
                }
            } else {
                for &i in &node.entries {
                    let level = score(i);
                    if level > threshold { total += level; }
                }
            }
        }
        true
    }

    fn strongest(
        &self,
        upper: &impl Fn(&Self) -> f64,
        score: &impl Fn(usize) -> f64,
        threshold: f64,
        limit: usize,
        out: &mut Vec<(f64, usize)>,
    ) {
        let bound = upper(self);
        if !(bound > threshold) || (out.len() == limit && bound < out.last().unwrap().0) {
            return;
        }
        if let Some(children) = &self.children {
            let first = usize::from(upper(&children[1]) > upper(&children[0]));
            children[first].strongest(upper, score, threshold, limit, out);
            children[1 - first].strongest(upper, score, threshold, limit, out);
        } else {
            for &i in &self.entries {
                let level = score(i);
                if !(level > threshold) {
                    continue;
                }
                out.push((level, i));
                out.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
                out.truncate(limit);
            }
        }
    }
}

/// Splits [`BeaconNode::build_parallel`] makes before handing the subtrees to the pool, and the
/// fewest entries worth it. Numerics of the build's speed, not ecology.
const PAR_LEVELS: u32 = 3;
const PAR_MIN: usize = 4096;

/// A beacon tree's top while its subtrees build ([`BeaconNode::build_parallel`]).
enum Draft {
    Split { lo: [f64; 3], hi: [f64; 3], max_share: f64, sum_share: f64, kids: Box<[Draft; 2]> },
    /// A subtree built on the pool: the next result, in `todo`'s order.
    Todo,
}

impl Draft {
    fn finish(self, built: &mut impl Iterator<Item = Option<BeaconNode>>) -> BeaconNode {
        match self {
            Draft::Todo => built.next().flatten().expect("a subtree per todo"),
            Draft::Split { lo, hi, max_share, sum_share, kids } => {
                let [l, r] = *kids;
                let (l, r) = (l.finish(built), r.finish(built));
                BeaconNode { lo, hi, max_share, sum_share, children: Some(Box::new([l, r])), entries: Vec::new() }
            }
        }
    }
}

/// The top foliage-bearing layer of a stand (its flower head, a cap's top).
fn top_layer(fv: &FloraView<'_>, stand: &cubarium_voxel_flora::Stand) -> Option<StandLayer> {
    fv.profile_layers(stand).into_iter().filter(|l| l.kind.bears_foliage()).max_by_key(|l| l.cell)
}

impl Beacons {
    /// Bring the beacons up to the plant layer: nothing within one plant tick and terrain
    /// version; else the live read of the built beacons while the build's key holds, a
    /// full build when it does not (struct note). On the plant clock
    /// ([`crate::maps::MapsConfig::plant_clock`], [`Beacons::refresh_clocked`]).
    #[cfg(test)]
    pub(crate) fn refresh(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64) {
        self.refresh_clocked(view, fv, nectar_full, true);
    }

    /// [`Beacons::refresh`], the live read limited to the change list's entries when
    /// `plant_clock` is on and the list reaches back to the last read (FAUNA-MAPS M2): the
    /// same beacons, in the same order, at the same shares.
    pub(crate) fn refresh_clocked(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64, plant_clock: bool) {
        if self.current(view, fv, nectar_full) {
            return;
        }
        let stamp = Self::read_stamp(view, fv);
        // The plain list can turn a built light off, but cannot insert a
        // new one or move a reused network id. The spread index splices both.
        if self.spread.is_none() && self.stamp.is_some_and(|old| old.4 != stamp.4) {
            let start = self.stand_sources;
            let mut built = start..start + self.troop_sources;
            let v = view.config.voxel_m;
            for (net, tr) in fv.troops().filter(|(_, tr)| tr.caps.organic > 0.0) {
                let found = built.any(|i| {
                    let b = self.built[i];
                    matches!(self.sources[i], Source::Troop { net: n } if n == net)
                        && b.x == (f64::from(tr.site.x) + 0.5) * v
                        && b.z == (f64::from(tr.site.z) + 0.5) * v
                        && b.y_m == crate::surface_m(tr.site.y, v)
                });
                if !found {
                    self.key = None;
                    break;
                }
            }
        }
        self.stamp = Some(stamp);
        // PLANT-SPREAD E: a spread plant step's beacons are indexed by cells; a change of mode
        // builds afresh.
        let dims = (fv.config.spread_slices() > 1).then_some((view.config.width, view.config.depth, view.config.voxel_m));
        if dims != self.grid_dims {
            self.grid_dims = dims;
            self.key = None;
        }
        let key = BuildKey::of(view, fv, nectar_full);
        #[cfg(feature = "profile")]
        let mut terrain_timer = self.key.filter(|k| k.terrain != key.terrain)
            .map(|_| cubarium_voxel::profile::reader_timer(cubarium_voxel::profile::Reader::Beacons));
        let touch = fv.cover_cursor();
        // A terrain diff can move sky, but never a plant's position. Only accept
        // it alongside a complete plant journal from the same world.
        let previous = self.key.map(|k| BuildKey { terrain: key.terrain, ..k });
        let held = previous.is_some_and(|k| match self.grid_dims {
            Some(_) => BuildKey { stands: key.stands, faces: key.faces, vines: key.vines, ..k } == key,
            None => BuildKey { stands: key.stands, ..k } == key,
        });
        let mut listed = if plant_clock && held && touch.is_some() {
            self.touch
                .and_then(|cursor| fv.touched_since(cursor))
                .filter(|l| l.splices.is_some() || previous == Some(key))
        } else {
            None
        };
        if let Some(old) = self.key && old.terrain != key.terrain && listed.is_some() {
            if old.world.is_some() && self.patch_sky(view, old.terrain) {
                self.key = previous;
            } else {
                listed = None;
            }
        }
        let epoch = Some(fv.crowns.spread_epoch());
        if let Some(listed) = listed {
            // PLANT-SPREAD C oracle `beacons_splice`: after splices, a fresh build's list and
            // shares against the patched ones.
            if listed.splices.is_some() {
                let ok = cubarium_voxel::voxel_spot!("beacons.listed_spliced", { self.patch_listed(view, fv, nectar_full, &listed) });
                if ok && crate::maps::clock_oracle_on() {
                    let (list, scent, _, _) = Beacons::build_sourced(view, fv, nectar_full);
                    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                    let grid_same = match (&self.grid, self.grid_dims) {
                        (Some(g), Some((w, d, v))) => g.same_as_live(&self.built, &self.built_scent, Some(&self.live), w, d, v),
                        (None, None) => true,
                        _ => false,
                    };
                    let same = list == self.list && bits(&scent) == bits(&self.scent) && grid_same;
                    crate::maps::clock_book(crate::maps::ClockOracle::BeaconsSplice, same);
                }
                if ok {
                    self.listed += 1;
                    self.key = Some(key);
                    self.touch = touch;
                    self.epoch = epoch;
                    return;
                }
                // Built afresh below.
            } else {
            // FAUNA-MAPS-2 oracle `beacons_patch`: today's whole live read on a copy, against
            // the listed one.
            let whole = (crate::maps::clock_oracle_on() && self.spread.is_none()).then(|| {
                let mut copy = self.clone();
                let ok = copy.live_update(view, fv, nectar_full);
                (ok, copy)
            });
            let blooms_before = self.blooms;
            let ok = cubarium_voxel::voxel_spot!("beacons.listed", { self.patch_listed(view, fv, nectar_full, &listed) });
            if let Some((was_ok, copy)) = whole {
                // BEACON-PATCH: a listed read that holds is a full build's list and shares; the
                // whole read, where it holds too and the listed read cut no bloom afresh, leaves
                // every entry as the listed one. (The whole read re-reads no bloom afresh: it may
                // give up where the listed one holds, and where the cover reshaped it would keep
                // blooms the listed read cut afresh, which is why it is not taken then.)
                let was_ok = was_ok && self.blooms == blooms_before;
                let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                let (list, scent, _, _) = if ok { Beacons::build_sourced(view, fv, nectar_full) } else { Default::default() };
                let grid_same = match (&self.grid, self.grid_dims) {
                    (Some(g), Some((w, d, v))) => g.same_as_live(&self.built, &self.built_scent, Some(&self.live), w, d, v),
                    (None, None) => true,
                    _ => false,
                };
                let same = !ok
                    || (list == self.list
                        && bits(&scent) == bits(&self.scent)
                        && grid_same
                        && (!was_ok
                            || (copy.list == self.list
                                && bits(&copy.scent) == bits(&self.scent)
                                && copy.live == self.live
                                && bits(&copy.built_scent) == bits(&self.built_scent)
                                && copy.built == self.built)));
                crate::maps::clock_book(crate::maps::ClockOracle::BeaconsPatch, same);
            }
            if ok {
                self.listed += 1;
                self.touch = touch;
                self.epoch = epoch;
                return;
            }
            }
        } else if self.spread.is_none() && self.key == Some(key)
            // BEACON-PATCH: the whole read re-reads the built entries only, so it holds only
            // while no spread plant step re-read, grew, bore or removed a stand since (a
            // stand come into flower would have no entry), and while the cover cut its blooms
            // as they were read (a face covered or cleared since may regroup them).
            && self.epoch == epoch
            && self.reshapes == Some(fv.cover.reshapes())
            && cubarium_voxel::voxel_spot!("beacons.live_update", { self.live_update(view, fv, nectar_full) }) {
            self.whole += 1;
            self.touch = touch;
            self.epoch = epoch;
            if self.grid.is_some() {
                // The shares read whole: the cells read whole too.
                cubarium_voxel::voxel_spot!("beacons.live_reindex", { self.reindex() });
            }
            return;
        }
        self.touch = touch;
        self.epoch = epoch;
        #[cfg(feature = "profile")]
        if let Some(timer) = &mut terrain_timer { timer.whole(); }
        self.key = Some(key);
        self.full += 1;
        cubarium_voxel::voxel_spot!("beacons.full_build", {
            let (list, scent, sources, members) = Beacons::build_sourced(view, fv, nectar_full);
            self.members = members;
            self.set_built(list, scent, sources);
            if plant_clock && self.grid.is_some() {
                self.spread = Some(Box::new(SpreadBeacons::build(self, fv)));
                self.packed = BeaconList::default();
                self.by_slot.clear();
            }
        });
        // BEACON-PATCH: the blooms just built are the cover's as it stands, so the next listed
        // read re-reads them only for what the cover does after this.
        self.reshapes = Some(fv.cover.reshapes());
    }

    fn read_stamp(view: &VoxelView<'_>, fv: &FloraView<'_>) -> (u64, u64, u64, u64, u64) {
        (fv.tick, view.terrain_version, fv.crowns.generation(), fv.crowns.spread_epoch(), fv.troop_lights_revision())
    }

    /// Whether a refresh would do nothing: read at this plant tick, terrain and crowns, and
    /// built under this `nectar_full` (a knob changed between two reads of the same plant
    /// tick builds again; a hand-placed list, built under none, is held).
    fn current(&self, view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64) -> bool {
        self.stamp == Some(Self::read_stamp(view, fv)) && self.key.is_none_or(|k| k.nectar_full_bits == nectar_full.to_bits())
    }

    /// Terrain affects only the sky sample, never the emitter position or the index bounds.
    /// Find candidates in the existing spatial index, then test the world's exact fan.
    fn patch_sky(&mut self, view: &VoxelView<'_>, from: u64) -> bool {
        #[cfg(feature = "profile")]
        if cubarium_voxel::profile::record_off() { return false; }
        const MAX_EDITS: usize = 64;
        let Some(edits) = view.terrain_changes_since(from) else { return false };
        let mut cells = Vec::new();
        for e in edits.filter(|e| e.was.is_solid() != e.now.is_solid()) {
            cells.push(e.cell);
            if cells.len() > MAX_EDITS { return false; }
        }
        cells.sort_unstable();
        cells.dedup();
        let c = view.config;
        let v = c.voxel_m;
        let mut rows = Vec::new();
        let mut candidates = Vec::new();
        for &cell in &cells {
            let (x, y, z) = c.coords(cell as usize);
            rows.push(y);
            let p = ((f64::from(x) + 0.5) * v, (f64::from(y) + 0.5) * v, (f64::from(z) + 0.5) * v);
            // The shallowest ray climbs half its length. Bound its distance
            // from the *lowest emitter in this node*, allowing for the extent
            // of both voxels and a bloom's offset from the face it samples.
            let radius = |lowest| 2.0 * (p.1 - lowest) + 6.0 * v + 3.0 * crate::flight::EPS;
            if let Some(grid) = &self.grid {
                grid.within_height(p, c.wrap_m(), radius, &mut candidates);
            } else if let Some(tree) = &self.index {
                tree.within(p, c.wrap_m(), radius, &mut candidates);
            }
        }
        rows.sort_unstable();
        rows.dedup();
        candidates.sort_unstable();
        candidates.dedup();
        #[cfg(test)]
        { self.sky_candidates += candidates.len() as u64; }
        for i in candidates {
            let (x, y, z) = match self.sources[i] {
                Source::Stand { site, sky_row, .. } => (site.x, sky_row, site.z),
                Source::Troop { .. } => {
                    let b = self.built[i];
                    ((b.x / v) as u32, (b.y_m / v).round() as u32 - 1, (b.z / v) as u32)
                }
                Source::Bloom { sky_cell, .. } => c.coords(sky_cell as usize),
                Source::Fixed => return false,
            };
            if view.sky_rays_touch(i64::from(x), y, z, &cells, &rows) {
                let sky = view.sky_visibility(i64::from(x), y, z);
                self.built[i].sky = sky;
                if self.spread.is_none() && self.live[i] != u32::MAX {
                    self.packed.list[self.live[i] as usize].sky = sky;
                }
                #[cfg(test)]
                { self.sky_reads += 1; }
            }
        }
        // The following plant patch invalidates the spread index's packed list.
        true
    }

    /// Take a full build: every entry live, `list` the build itself.
    fn set_built(&mut self, list: Vec<Beacon>, scent: Vec<f64>, sources: Vec<Source>) {
        self.spread = None;
        self.reshapes = None;
        self.live = (0..list.len() as u32).collect();
        self.packed.list = list.clone();
        self.packed.scent = scent.clone();
        self.built = list;
        self.built_scent = scent;
        self.stand_sources = sources.iter().take_while(|s| matches!(s, Source::Stand { .. })).count();
        self.troop_sources = sources[self.stand_sources..].iter().take_while(|s| matches!(s, Source::Troop { .. })).count();
        self.by_slot.clear();
        for (i, s) in sources.iter().enumerate() {
            if let Source::Bloom { first, len, .. } = *s {
                // A list built by hand (a test) may carry no members: then no key, no listed read.
                for &(slot, _) in self.members.get(first as usize..(first + len) as usize).unwrap_or(&[]) {
                    self.by_slot.push((slot, i as u32));
                }
            }
        }
        self.by_slot.sort_unstable();
        self.sources = sources;
        self.reindex();
    }

    /// **The vine blooms read afresh** (PLANT-SPREAD F): every bloom entry dropped and the
    /// blooms built as a full build builds them, after the stand entries (kept), the cells'
    /// index patched by the change.
    fn rebuild_blooms(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64) {
        let n = self.built.len();
        let ns = self.stand_sources + self.troop_sources;
        let remap: Vec<u32> = (0..n as u32).map(|i| if (i as usize) < ns { i } else { u32::MAX }).collect();
        self.built.truncate(ns);
        self.built_scent.truncate(ns);
        self.sources.truncate(ns);
        self.live.truncate(ns);
        let mut members = Vec::new();
        Beacons::bloom_beacons(view, fv, nectar_full, fv.cover.flower_phase_in_slots(), &mut self.built, &mut self.built_scent, &mut self.sources, &mut members, (crate::par::pool_threads(), beacon_range_min()));
        let added: Vec<u32> = (ns as u32..self.built.len() as u32).collect();
        self.live.resize(self.built.len(), 0);
        self.members = members;
        self.by_slot.clear();
        for (i, src) in self.sources.iter().enumerate().skip(ns) {
            if let Source::Bloom { first, len, .. } = *src {
                for &(slot, _) in &self.members[first as usize..(first + len) as usize] {
                    self.by_slot.push((slot, i as u32));
                }
            }
        }
        self.by_slot.sort_unstable();
        self.relist();
        match self.grid.as_mut() {
            Some(g) => g.patch_live(&self.built, &self.built_scent, Some(&self.live), Some(&remap), &added, &[]),
            // BEACON-FIX: without cells the tree over the live entries is built again.
            None => self.reindex(),
        }
    }

    /// FAUNA-MAPS M2: [`Beacons::live_update`] over the built entries whose stand or vine
    /// faces `listed` names (the change list since the last read); every other entry is the
    /// last read's. `false` (the caller builds afresh) as there.
    fn patch_listed(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64, listed: &cubarium_voxel_flora::TouchedSince<'_>) -> bool {
        if let Some(mut spread) = self.spread.take() {
            let ok = spread.patch(self, view, fv, nectar_full, listed);
            self.spread = Some(spread);
            return ok;
        }
        // The clock was enabled over a list built in whole-read mode. Install the
        // ordered spread index with a full build before accepting its first splice.
        if listed.splices.as_ref().is_some_and(|s| self.grid.is_some() || !s.is_identity()) { return false; }
        let at_of = |s: &Source| match *s {
            Source::Stand { at, .. } => at,
            _ => u32::MAX,
        };
        // PLANT-SPREAD F: on a spread step the vines step too: the blooms are read afresh
        // when a face was covered or cleared (slots and blooms may have moved), a listed face
        // came into flower outside the built blooms, or a built bloom did more than give up
        // nectar (a face left flower, it filled); then only the stands are read entry by
        // entry. A withdrawal is read entry by entry as before, and a listed face out of
        // flower moved nothing a beacon reads.
        // BEACON-PATCH: a full build no longer clears the reshape stamp (it records the cover's
        // count), so the blooms are re-read for a reshape since the last read, listed faces or
        // not: the cover counts its blooms cut afresh (a loaded layer first indexed, a new
        // bloom shape) as a reshape, and lists no face for it.
        // BEACON-FIX: a reshape re-reads the blooms in either mode: a whole plant step's
        // layer (no cells) is reshaped too when a read first indexes it (a load, then a sip),
        // and its blooms then group otherwise than the built ones. The listed faces' tests
        // stay the spread step's: a whole step moves the generation and builds afresh.
        let reshaped = self.reshapes != Some(fv.cover.reshapes());
        let blooms_afresh = reshaped
            || (self.grid.is_some()
                && listed.faces.iter().any(|&s| {
                    let from = self.by_slot.partition_point(|&(t, _)| t < s);
                    let mut built = self.by_slot[from..].iter().take_while(|&&(t, _)| t == s).peekable();
                    match built.peek() {
                        None => {
                            let new = fv.cover.in_slot(s as usize).is_none_or(|f| f.spur == cubarium_voxel_flora::SpurPhase::Flower);
                            if new { cubarium_voxel::voxel_spot!("beacons.afresh_why.new_flower", {}); }
                            new
                        }
                        Some(_) => {
                            let other = built.any(|&(_, i)| !self.bloom_gave_only(fv, nectar_full, i as usize));
                            if other { cubarium_voxel::voxel_spot!("beacons.afresh_why.bloom_moved", {}); }
                            other
                        }
                    }
                }));
        if reshaped {
            cubarium_voxel::voxel_spot!("beacons.afresh_why.reshaped", {});
        }
        if blooms_afresh {
            self.blooms += 1;
            cubarium_voxel::voxel_spot!("beacons.blooms_afresh", { self.rebuild_blooms(view, fv, nectar_full) });
        }
        self.reshapes = Some(fv.cover.reshapes());
        let stands = &self.sources[..self.stand_sources];
        let mut entries: Vec<u32> = Vec::new();
        // A troop's last bite can come from any of its scattered caps.
        entries.extend((self.stand_sources..self.stand_sources + self.troop_sources).map(|i| i as u32));
        for &si in listed.stands.iter() {
            match stands.binary_search_by_key(&si, at_of) {
                Ok(k) => entries.push(k as u32),
                // BEACON-PATCH: a listed stand that was no beacon at the build and is one now
                // has no entry to patch (a take cannot make one: kept as a guard).
                Err(_) => {
                    if fv.stands.get(si as usize).is_some_and(|st| st.nectar > 0.0) {
                        cubarium_voxel::voxel_spot!("beacons.fail.stand_new", {});
                        return false;
                    }
                }
            }
        }
        for &slot in listed.faces.iter().filter(|_| !blooms_afresh) {
            let from = self.by_slot.partition_point(|&(s, _)| s < slot);
            entries.extend(self.by_slot[from..].iter().take_while(|&&(s, _)| s == slot).map(|&(_, i)| i));
        }
        if entries.is_empty() {
            return true;
        }
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::spot::count("beacons.listed_entries", entries.len() as u64);
        entries.sort_unstable();
        entries.dedup();
        let mut moved = false;
        let mut bounds = false;
        let mut changed: Vec<usize> = Vec::new();
        for &i in &entries {
            let i = i as usize;
            match self.reread(view, fv, nectar_full, i) {
                None => return false,
                Some(r) if !r.changed => {}
                Some(r) => {
                    moved |= r.relist;
                    bounds |= r.bounds;
                    changed.push(i);
                }
            }
        }
        match self.grid.as_mut() {
            Some(g) => {
                // A stand's cell is its site's: a changed entry is read again in its cell.
                let rescored: Vec<u32> = changed.iter().map(|&i| i as u32).collect();
                g.patch_live(&self.built, &self.built_scent, Some(&self.live), None, &[], &rescored);
            }
            None if bounds => self.reindex(),
            None => {}
        }
        if moved {
            self.relist();
        } else {
            // Only shares moved: each one's place in `list` holds it.
            for i in changed {
                let k = self.live[i] as usize;
                self.packed.list[k] = self.built[i];
                self.packed.scent[k] = self.built_scent[i];
            }
        }
        true
    }

    /// Whether bloom entry `i`'s faces did no more than give up nectar since it was built or
    /// last read ([`Beacons::reread`] would not fall back).
    fn bloom_gave_only(&self, fv: &FloraView<'_>, nectar_full: f64, i: usize) -> bool {
        let Source::Bloom { first, len, .. } = self.sources[i] else { return true };
        let full = nectar_full;
        let mut held = 0.0;
        for &(slot, face) in &self.members[first as usize..(first + len) as usize] {
            let Some(cf) = fv.cover.in_slot(slot as usize) else { return false };
            if cf.face != face || cf.spur != cubarium_voxel_flora::SpurPhase::Flower {
                cubarium_voxel::voxel_spot!("beacons.afresh_why.left_flower", {});
                return false;
            }
            if cf.in_flower() {
                held += cf.nectar;
            }
        }
        if !(held > 0.0) {
            return true;
        }
        let q = if full > 0.0 { (held / full).max(0.0) } else { 1.0 };
        let fell = self.live[i] != u32::MAX && q <= self.built_scent[i];
        if !fell { cubarium_voxel::voxel_spot!("beacons.afresh_why.bloom_rose", {}); }
        fell
    }

    /// Built entry `i` read again at its source, as [`Beacons::live_update`] reads it: `None`
    /// when a vine bloom did other than fall or drop out (or the entry is no longer its
    /// stand's), else what changed ([`Reread`]: its share or place, dropping out — `live[i]` is
    /// then `u32::MAX` — or coming back, and whether `list` wants [`Beacons::relist`]).
    ///
    /// BEACON-PATCH: a stand entry is its stand's beacon as a full build reads it
    /// ([`Beacons::stand_beacon`]), whatever moved: while its wood (its geometry's key) holds,
    /// the built beacon with the share read now; when the wood moved or the kind changed, the
    /// stand's beacon read afresh (its head's height and sky). The full build's terrain and
    /// sky hold while the key holds, so the entry is the one a full build gives.
    fn reread(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64, i: usize) -> Option<Reread> {
        let full = nectar_full;
        let share = |n: f64| if full > 0.0 { (n / full).max(0.0) } else { 1.0 };
        let was_live = self.live[i] != u32::MAX;
        // `None`: dropped out; `Some(share)`: live at that share.
        let now = match self.sources[i] {
            Source::Fixed => { cubarium_voxel::voxel_spot!("beacons.fail.fixed", {}); return None }
            Source::Troop { net } => (fv.edible_caps(net) > 0.0).then_some(0.0),
            Source::Stand { at, site, species, wood_bits, sky_row } => {
                let Some(st) = fv.stands.get(at as usize) else { cubarium_voxel::voxel_spot!("beacons.fail.stand_gone", {}); return None };
                if st.site != site || st.species != species {
                    cubarium_voxel::voxel_spot!("beacons.fail.stand_moved", {});
                    return None;
                }
                let kind = (st.nectar > 0.0).then_some(BeaconKind::Flower);
                match kind {
                    // No beacon now: it drops out (below).
                    None => None,
                    // Its built place and kind hold: only the share is read.
                    Some(k) if k == self.built[i].kind && st.wood.to_bits() == wood_bits => {
                        // Dormant entries may have been outside the live spatial bounds
                        // when terrain changed. Restore their current sky on revival.
                        if !was_live {
                            self.built[i].sky = view.sky_visibility(i64::from(site.x), sky_row, site.z);
                        }
                        Some(share(st.nectar))
                    }
                    // Its wood moved (its head may have moved) or its kind changed: read afresh.
                    Some(_) => {
                        cubarium_voxel::voxel_spot!("beacons.stand_afresh", {});
                        self.afresh += 1;
                        let (b, q, src) = Beacons::stand_beacon(view, fv, nectar_full, at as usize)?;
                        let placed = b.y_m.to_bits() != self.built[i].y_m.to_bits() || b.kind != self.built[i].kind;
                        let rose = !was_live || q > self.built_scent[i];
                        self.built[i] = b;
                        self.built_scent[i] = q;
                        self.sources[i] = src;
                        if !was_live {
                            self.live[i] = 0;
                        }
                        return Some(Reread { changed: true, relist: !was_live, bounds: placed || rose });
                    }
                }
            }
            Source::Bloom { first, len, .. } => {
                let mut held = 0.0;
                for &(slot, face) in &self.members[first as usize..(first + len) as usize] {
                    let Some(cf) = fv.cover.in_slot(slot as usize) else { cubarium_voxel::voxel_spot!("beacons.fail.bloom_slot_gone", {}); return None };
                    // A face that moved, or left flower (only a plant step does that).
                    if cf.face != face || cf.spur != cubarium_voxel_flora::SpurPhase::Flower {
                        cubarium_voxel::voxel_spot!("beacons.fail.bloom_face_moved", {});
                        return None;
                    }
                    if cf.in_flower() {
                        held += cf.nectar;
                    }
                }
                (held > 0.0).then(|| share(held))
            }
        };
        let stand = matches!(self.sources[i], Source::Stand { .. });
        match now {
            Some(q) => {
                // Back from empty, or fuller than it was: not a withdrawal. A stand's beacon
                // stays where it was built and takes the share (the index's bounds move); a
                // bloom's is read afresh with the blooms.
                let rose = !was_live || q > self.built_scent[i];
                if rose && !stand {
                    if was_live { cubarium_voxel::voxel_spot!("beacons.fail.rose", {}); } else { cubarium_voxel::voxel_spot!("beacons.fail.back_from_empty", {}); }
                    return None;
                }
                if !was_live {
                    self.live[i] = 0;
                }
                if q.to_bits() != self.built_scent[i].to_bits() || !was_live {
                    self.built_scent[i] = q;
                    if self.built[i].kind == BeaconKind::Flower {
                        self.built[i].power = q.min(1.0);
                    }
                    return Some(Reread { changed: true, relist: !was_live, bounds: rose });
                }
                Some(Reread::SAME)
            }
            None => {
                if was_live {
                    self.live[i] = u32::MAX;
                    return Some(Reread { changed: true, relist: true, bounds: false });
                }
                Some(Reread::SAME)
            }
        }
    }

    /// `list` and `scent` again from the live built entries, in built order.
    fn relist(&mut self) {
        self.packed.list.clear();
        self.packed.scent.clear();
        for i in 0..self.built.len() {
            if self.live[i] != u32::MAX {
                self.live[i] = self.packed.list.len() as u32;
                self.packed.list.push(self.built[i]);
                self.packed.scent.push(self.built_scent[i]);
            }
        }
    }

    /// Read every built beacon's nectar and caps at its source, as [`Beacons::build`]
    /// reads them; `false` (the caller builds afresh) when a vine bloom did other than fall
    /// or drop out ([`Beacons::reread`]). The tree is built again when a bound moved; the
    /// cells' index is the caller's.
    fn live_update(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64) -> bool {
        let mut changed = false;
        let mut bounds = false;
        for i in 0..self.built.len() {
            match self.reread(view, fv, nectar_full, i) {
                None => return false,
                Some(r) => {
                    changed |= r.changed;
                    bounds |= r.bounds;
                }
            }
        }
        if changed {
            self.relist();
        }
        if bounds && self.grid.is_none() {
            self.reindex();
        }
        true
    }

    fn reindex(&mut self) {
        match self.grid_dims {
            Some((w, d, v)) => {
                self.index = None;
                self.grid = Some(crate::beacon_grid::BeaconGrid::build_live(&self.built, &self.built_scent, Some(&self.live), w, d, v));
            }
            None => {
                self.grid = None;
                // BEACON-PATCH: the live entries only, in built order: the tree a full build
                // of them makes (the same splits, as the order of the indices is kept).
                let live: Vec<usize> = (0..self.built.len()).filter(|&i| self.live[i] != u32::MAX).collect();
                self.index = BeaconNode::build_parallel(&self.built, &self.built_scent, live, crate::par::pool_threads());
            }
        }
    }

    /// Local candidates for a finite light radius, in the beacon order (indices into `list`).
    fn nearby(&self, p: (f64, f64, f64), ring: impl Into<cubarium_voxel::WrapM> + Copy, radius: f64) -> Vec<usize> {
        let ring = ring.into();
        let mut out = Vec::new();
        if let Some(index) = &self.index {
            index.within(p, ring, |_| radius, &mut out);
        } else if let Some(g) = &self.grid {
            g.within(p, ring, radius, &mut out);
        }
        let mut out: Vec<_> = out.into_iter().filter_map(|i| self.live_at(i)).collect();
        out.sort_unstable();
        out
    }

    /// Built entry `i`'s place in `list`, `None` when it dropped out.
    fn live_at(&self, i: usize) -> Option<usize> {
        let k = self.live[i];
        (k != u32::MAX).then(|| self.spread.as_ref().map_or(k as usize, |s| s.rank(self.grid.as_ref().unwrap().order[i])))
    }

    /// Built entry `i`'s scent share when it is a live flower (the queries' score).
    fn live_flower_share(&self, i: usize) -> Option<f64> {
        (self.live[i] != u32::MAX && self.built[i].kind == BeaconKind::Flower)
            .then(|| self.built_scent.get(i).copied().unwrap_or(1.0))
    }

    /// The strongest flower emissions, exactly ranked by the existing plume kernel.
    /// Tree bounds skip regions that cannot displace any of the retained sources.
    pub(crate) fn strongest_flowers(
        &self,
        p: (f64, f64, f64),
        ring: impl Into<cubarium_voxel::WrapM> + Copy,
        voxel_m: f64,
        amp: f64,
        spread: f64,
        rate: f64,
        threshold: f64,
        limit: usize,
    ) -> Vec<usize> {
        let ring = ring.into();
        let mut out = Vec::new();
        let level = |share: f64, r: f64| {
            rate * share * amp * crate::scent::bessel_k0(r.max(voxel_m) / spread)
        };
        let score = |i: usize| {
            let Some(share) = self.live_flower_share(i) else { return 0.0 };
            let b = &self.built[i];
            let (dx, dz) = ring.delta((p.0, p.2), (b.x, b.z));
            let dy = b.y_m - p.1;
            level(share, (dx * dx + dy * dy + dz * dz).sqrt())
        };
        if let Some(index) = &self.index {
            index.strongest(&|node| level(node.max_share, node.distance(p, ring)), &score, threshold, limit, &mut out);
        } else if let Some(g) = &self.grid {
            g.strongest(&|a| level(a.max_share, a.distance(p, ring)), &score, threshold, limit, &mut out);
        }
        // Built order and `list` order agree, so ranking ties break as a fresh build's.
        let mut indices: Vec<_> = out.into_iter().filter_map(|(_, i)| self.live_at(i)).collect();
        indices.sort_unstable();
        indices
    }

    pub(crate) fn flowers_reach_floor(&self, p: (f64, f64, f64), ring: impl Into<cubarium_voxel::WrapM> + Copy,
        voxel_m: f64, amp: f64, spread: f64, rate: f64, threshold: f64, floor: f64) -> bool {
            let ring = ring.into();
        if floor <= 0.0 { return true; }
        let level = |share: f64, r: f64| rate * share * amp * crate::scent::bessel_k0(r.max(voxel_m) / spread);
        let score = |i: usize| {
            let Some(share) = self.live_flower_share(i) else { return 0.0 };
            let b = &self.built[i];
            let (dx, dz) = ring.delta((p.0, p.2), (b.x, b.z));
            let dy = b.y_m - p.1;
            level(share, (dx * dx + dy * dy + dz * dz).sqrt())
        };
        if let Some(g) = &self.grid {
            return g.reaches(&|a| {
                let distance = a.distance(p, ring);
                if level(a.max_share, distance) <= threshold { 0.0 } else { level(a.sum_share, distance) }
            }, &score, threshold, floor);
        }
        let Some(index) = &self.index else { return false; };
        index.reaches(&|node| {
            let distance = node.distance(p, ring);
            if level(node.max_share, distance) <= threshold { 0.0 }
            else { level(node.sum_share, distance) }
        }, &score, threshold, floor)
    }

    pub(crate) fn flower_source(&self, i: usize, rate: f64) -> ((f64, f64, f64), f64) {
        let (b, share) = self.ordered_entry(i);
        (
            (b.x, b.y_m, b.z),
            rate * share,
        )
    }

    fn ordered_entry(&self, rank: usize) -> (&Beacon, f64) {
        if let Some(s) = &self.spread {
            let slot = s.slot(rank);
            (&self.built[slot], self.built_scent[slot])
        } else {
            (&self.packed.list[rank], self.packed.scent.get(rank).copied().unwrap_or(1.0))
        }
    }

    /// The flowers as smell sources: each with its scent share ([`Beacons::scent_shares`]).
    #[cfg(test)]
    pub(crate) fn flowers_by_scent(&self) -> impl Iterator<Item = (&Beacon, f64)> + '_ {
        self.list.iter().zip(self.scent.iter().copied().chain(std::iter::repeat(1.0))).filter(|(b, _)| b.kind == BeaconKind::Flower)
    }

    /// Every flower holding nectar and every glowcap with a cap (module note).
    /// With each its scent share (NECTAR-SCENT): a flower's nectar over
    /// `nectar_full` (1 when that is not positive), 0 for a glowcap.
    #[cfg(test)]
    pub(crate) fn build(view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64) -> (Vec<Beacon>, Vec<f64>) {
        let (list, scent, _, _) = Beacons::build_sourced(view, fv, nectar_full);
        (list, scent)
    }

    /// [`Beacons::build`] with each beacon's source, and the vine blooms' faces.
    #[allow(clippy::type_complexity)]
    fn build_sourced(
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        nectar_full: f64,
    ) -> (Vec<Beacon>, Vec<f64>, Vec<Source>, Vec<(u32, cubarium_voxel_flora::Face)>) {
        Self::build_sourced_with_flowers(view, fv, nectar_full, fv.cover.flower_phase_in_slots())
    }

    fn troop_beacon(view: &VoxelView<'_>, net: u32, site: cubarium_voxel_flora::Site) -> (Beacon, f64, Source) {
        let v = view.config.voxel_m;
        let beacon = Beacon {
            kind: BeaconKind::Glowcap,
            x: (f64::from(site.x) + 0.5) * v,
            z: (f64::from(site.z) + 0.5) * v,
            y_m: crate::surface_m(site.y, v),
            sky: view.sky_visibility(i64::from(site.x), site.y, site.z),
            power: 1.0,
            moving: false,
            body: 0,
        };
        (beacon, 0.0, Source::Troop { net })
    }

    /// A stand emits only while its flower holds nectar.
    fn stand_beacon(view: &VoxelView<'_>, fv: &FloraView<'_>, nectar_full: f64, at: usize) -> Option<(Beacon, f64, Source)> {
        let c = view.config;
        let v = c.voxel_m;
        let full = nectar_full;
        let share = |n: f64| if full > 0.0 { (n / full).max(0.0) } else { 1.0 };
        let st = &fv.stands[at];
        if !(st.nectar > 0.0) {
            return None;
        }
        let kind = BeaconKind::Flower;
        let (row, y_m) = match top_layer(fv, st) {
            Some(l) => (l.cell.max(0) as u32, (l.cell + 1) as f64 * v),
            None => (st.site.y, crate::surface_m(st.site.y, v)),
        };
        let row = row.min(c.height.saturating_sub(1));
        let sky = view.sky_visibility(i64::from(st.site.x), row, st.site.z);
        let beacon = Beacon {
            kind,
            x: (f64::from(st.site.x) + 0.5) * v,
            z: (f64::from(st.site.z) + 0.5) * v,
            y_m,
            sky,
            power: share(st.nectar).min(1.0),
            moving: false,
            body: 0,
        };
        let q = share(st.nectar);
        Some((beacon, q, Source::Stand { at: at as u32, site: st.site, species: st.species, wood_bits: st.wood.to_bits(), sky_row: row }))
    }

    fn build_sourced_with_flowers<'a>(
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        nectar_full: f64,
        flowers: impl Iterator<Item = (usize, &'a cubarium_voxel_flora::CoveredFace)>,
    ) -> (Vec<Beacon>, Vec<f64>, Vec<Source>, Vec<(u32, cubarium_voxel_flora::Face)>) {
        Self::build_split(view, fv, nectar_full, flowers, (crate::par::pool_threads(), beacon_range_min()))
    }

    /// [`Beacons::build_sourced_with_flowers`] split over `split.0` threads in ranges of at
    /// least `split.1` stands or blooms.
    fn build_split<'a>(
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        nectar_full: f64,
        flowers: impl Iterator<Item = (usize, &'a cubarium_voxel_flora::CoveredFace)>,
        split: (usize, usize),
    ) -> (Vec<Beacon>, Vec<f64>, Vec<Source>, Vec<(u32, cubarium_voxel_flora::Face)>) {
        let (threads, min) = split;
        let mut out = Vec::new();
        let mut scent = Vec::new();
        let mut sources = Vec::new();
        // FIRST-TICK: the stands read side by side in ranges, folded back in stand order. A
        // beacon's sky is the world's memo of a fan of rays, empty after a load or a whole
        // clear: read one by one, the first build after a load marched every beacon's fan in
        // turn. Each stand's beacon reads only the frozen layers, so the fold is the list one
        // pass in stand order builds, whatever the thread count.
        let ranges = crate::par::ranges(fv.stands.len(), threads, min);
        let jobs: Vec<crate::par::Job<'_, Vec<(Beacon, f64, Source)>>> = ranges
            .into_iter()
            .map(|r| -> crate::par::Job<'_, _> {
                Box::new(move || r.filter_map(|at| Beacons::stand_beacon(view, fv, nectar_full, at)).collect())
            })
            .collect();
        for part in crate::par::run(threads, jobs) {
            for (b, q, src) in part {
                out.push(b);
                scent.push(q);
                sources.push(src);
            }
        }
        for (net, tr) in fv.troops().filter(|(_, tr)| tr.caps.organic > 0.0) {
            let (b, q, src) = Self::troop_beacon(view, net, tr.site);
            out.push(b);
            scent.push(q);
            sources.push(src);
        }
        let mut members = Vec::new();
        Beacons::bloom_beacons(view, fv, nectar_full, flowers, &mut out, &mut scent, &mut sources, &mut members, split);
        (out, scent, sources, members)
    }

    /// The vine blooms' beacons as a full build reads them, after the stands', appended to
    /// `out`, `scent` and `sources`, their faces to `members`; read over `split.0` threads in
    /// ranges of at least `split.1` blooms.
    #[allow(clippy::too_many_arguments)]
    fn bloom_beacons<'a>(
        view: &VoxelView<'_>,
        fv: &FloraView<'_>,
        nectar_full: f64,
        flowers: impl Iterator<Item = (usize, &'a cubarium_voxel_flora::CoveredFace)>,
        out: &mut Vec<Beacon>,
        scent: &mut Vec<f64>,
        sources: &mut Vec<Source>,
        members: &mut Vec<(u32, cubarium_voxel_flora::Face)>,
        split: (usize, usize),
    ) {
        let c = view.config;
        let v = c.voxel_m;
        let full = nectar_full;
        let share = |n: f64| if full > 0.0 { (n / full).max(0.0) } else { 1.0 };
        // POLLINATION (Wrysk 2026-10-22): a latticevine bloom — one face, or the faces of one
        // cluster (`VineConfig::faces_per_bloom`, `Cover::bloom_of`) — is one flower: one beacon holding the nectar of
        // its faces in flower together, at the face in flower nearest their middle; a bloom
        // whose flowers hold none is no beacon. Its place is read from every face in flower,
        // nectar or not, so a withdrawal never moves it. Blooms in the order of their first
        // face in flower.
        let mut blooms: Vec<(cubarium_voxel_flora::Face, Vec<(u32, cubarium_voxel_flora::Face, f64)>)> = Vec::new();
        let mut at: rustc_hash::FxHashMap<cubarium_voxel_flora::Face, usize> = rustc_hash::FxHashMap::default();
        for (slot, f) in flowers {
            let b = fv.cover.bloom_of(f.face);
            let k = *at.entry(b).or_insert_with(|| {
                blooms.push((b, Vec::new()));
                blooms.len() - 1
            });
            blooms[k].1.push((slot as u32, f.face, if f.in_flower() { f.nectar } else { 0.0 }));
        }
        #[cfg(feature = "profile")]
        {
            use cubarium_voxel::profile::{Count, add};
            add(Count::BeaconBloomReads, blooms.iter().map(|(_, faces)| faces.len() as u64).sum());
            add(Count::BeaconBloomGroups, blooms.len() as u64);
        }
        let width = f64::from(c.width) * v;
        // One bloom's beacon and the nectar it holds; `None` when it is no beacon.
        let beacon_of = |faces: &[(u32, cubarium_voxel_flora::Face, f64)]| -> Option<(Beacon, f64, u32)> {
            // The faces' points, `x` taken around the ring to the first face's copy.
            let point = |face: cubarium_voxel_flora::Face| -> Option<(f64, f64, f64, (u32, u32, u32))> {
                let (x, y, z) = face.front(view)?;
                // The flower is on the rock face, not at the centre of the air voxel
                // in front. Keep the point just outside the plane for terrain sight rays.
                let (nx, ny, nz) = face.dir.offset();
                let inset = 0.5 * v - crate::flight::EPS;
                Some((
                    ((f64::from(x) + 0.5) * v - nx as f64 * inset).rem_euclid(width),
                    (f64::from(y) + 0.5) * v - ny as f64 * inset,
                    (f64::from(z) + 0.5) * v - nz as f64 * inset,
                    (x, y, z),
                ))
            };
            let points: Vec<_> = faces.iter().filter_map(|&(_, face, _)| point(face)).collect();
            let first = points.first().copied()?;
            let unwrap = |px: f64| px + ((first.0 - px) / width).round() * width;
            let n = points.len() as f64;
            let mid = (
                points.iter().map(|p| unwrap(p.0)).sum::<f64>() / n,
                points.iter().map(|p| p.1).sum::<f64>() / n,
                points.iter().map(|p| p.2).sum::<f64>() / n,
            );
            let d2 = |p: &(f64, f64, f64, (u32, u32, u32))| {
                let (dx, dy, dz) = (unwrap(p.0) - mid.0, p.1 - mid.1, p.2 - mid.2);
                dx * dx + dy * dy + dz * dz
            };
            let mut best = first;
            for p in &points[1..] {
                if d2(p) < d2(&best) {
                    best = *p;
                }
            }
            let held: f64 = faces.iter().map(|f| f.2).sum();
            if !(held > 0.0) {
                return None;
            }
            let (x, y, z) = best.3;
            Some((
                Beacon {
                    kind: BeaconKind::Flower,
                    x: best.0,
                    z: best.2,
                    y_m: best.1,
                    sky: view.sky_visibility(i64::from(x), y, z),
                    power: share(held).min(1.0),
                    moving: false,
                    body: 0,
                },
                held,
                c.index(i64::from(x), y, z) as u32,
            ))
        };
        // FIRST-TICK: the blooms read side by side in ranges (each its own sky fan, see
        // `build_sourced_with_flowers`), folded back in bloom order.
        let (threads, min) = split;
        let blooms = &blooms;
        let beacon_of = &beacon_of;
        let jobs: Vec<crate::par::Job<'_, Vec<Option<(Beacon, f64, u32)>>>> = crate::par::ranges(blooms.len(), threads, min)
            .into_iter()
            .map(|r| -> crate::par::Job<'_, _> { Box::new(move || blooms[r].iter().map(|(_, faces)| beacon_of(faces)).collect()) })
            .collect();
        let built = crate::par::run(threads, jobs).into_iter().flatten();
        for ((_, faces), got) in blooms.iter().zip(built) {
            let Some((beacon, held, sky_cell)) = got else { continue };
            scent.push(share(held));
            sources.push(Source::Bloom { first: members.len() as u32, len: faces.len() as u32, sky_cell });
            members.extend(faces.iter().map(|&(slot, face, _)| (slot, face)));
            out.push(beacon);
        }
    }

    /// The static beacons as last built.
    pub fn list(&self) -> &[Beacon] {
        &self.list
    }

    /// A test's hand-placed beacons, held until the plant layer or the terrain changes.
    #[cfg(test)]
    pub(crate) fn fixed(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, list: Vec<Beacon>) {
        let scent = vec![1.0; list.len()];
        self.fixed_with_scent(view, fv, list.into_iter().zip(scent).collect());
    }

    /// [`Beacons::fixed`] with each beacon's scent share given.
    #[cfg(test)]
    pub(crate) fn fixed_with_scent(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, list: Vec<(Beacon, f64)>) {
        self.stamp = Some(Self::read_stamp(view, fv));
        self.key = None;
        let (list, scent): (Vec<Beacon>, Vec<f64>) = list.into_iter().unzip();
        let sources = vec![Source::Fixed; list.len()];
        self.set_built(list, scent, sources);
    }
}

/// **The lure's point** (module note): over a lanternjaw's standing surface by
/// [`LightConfig::lure_height_fraction`] of its height, ahead of its centre at the middle of
/// its strike capsule; `None` for a body whose table pays no lure.
pub fn lure_point(config: &FaunaConfig, a: &Animal, voxel_m: f64) -> Option<(f64, f64, f64)> {
    let h = config.founder(a.founder?).active_hunter()?;
    if !(h.lure_power > 0.0) {
        return None;
    }
    let g = crate::body_of(config, a)?;
    let ahead = (h.jaw_forward_length_fraction + 0.5 * h.strike_reach_length_fraction) * g.length_m;
    let base = if a.pose.y_m.is_finite() { a.pose.y_m } else { crate::surface_m(a.site.y, voxel_m) };
    Some((
        a.pose.x + ahead * a.pose.heading_rad.sin(),
        a.pose.z + ahead * a.pose.heading_rad.cos(),
        base + config.light.lure_height_fraction.max(0.0) * g.height_m,
    ))
}

/// **A lit lure as a flying rimling pod meets it** (RS-RIMLING, plan §2 "Eaters": at night a lit
/// lure within a few metres turns flying pods toward it; a strike takes one head): the jaw's
/// body, its lure's point `[x, height, z]`, and whether it can strike now (its eating latch on,
/// no strike under way).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PodLure {
    pub(crate) body: u64,
    pub(crate) at: [f64; 3],
    pub(crate) ready: bool,
}

/// **The lit lures for the pods** (RS-RIMLING): every lure lit now ([`lures`]: awake, free, its
/// lure lit, which the lanternjaw does at night), in body order, with its jaw's readiness.
pub(crate) fn pod_lures(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<PodLure> {
    let fauna = &fauna.see();
    let mut out: Vec<PodLure> = lures_from(&fauna.config, fauna.animals.iter(), view)
        .into_iter()
        .map(|b| {
            let ready = fauna
                .animals
                .iter()
                .find(|a| a.id == b.body)
                .is_some_and(|a| a.eating && a.strike.is_none() && a.state != crate::State::Asleep);
            PodLure { body: b.body, at: [b.x, b.y_m, b.z], ready }
        })
        .collect();
    out.sort_by_key(|l| l.body);
    out
}

/// **A lure's strike on a pod** (RS-RIMLING): jaw `body` takes one head of `pod`
/// ([`crate::pods::take_one_of`]) into its stomach as meat ([`crate::Food::Carrion`], booked
/// swallowed), its dose into the jaw, and recovers as after any strike (its table's
/// `recovery_s`); booked a lure kill of the rimling and a catch at the lure. `false`, changing
/// nothing, for a body no longer in the lane or with no hunter table.
pub(crate) fn strike_pod(fauna: &mut crate::live::Cx<'_>, body: u64, pod: &mut crate::pods::RimlingPod) -> bool {
    let Ok(j) = fauna.animals.binary_search_by_key(&body, |a| a.id) else { return false };
    let Some(f) = fauna.animals[j].founder else { return false };
    let Some(h) = fauna.config.founder(f).active_hunter() else { return false };
    if pod.count == 0 {
        return false;
    }
    let parcel = crate::pods::take_one_of(pod);
    let meat = cubarium_voxel_flora::Taken { organic: parcel.organic, mineral: parcel.mineral, energy: parcel.energy };
    crate::step::swallow(fauna, j, crate::Food::Carrion, meat);
    // CENSUS-PLUS: a caught rimling is live prey (books only).
    fauna.census_books_mut().kill_swallowed_by_founder[f.index()] += meat.organic;
    let a = &mut fauna.animals[j];
    a.dose += parcel.dose;
    let ticks = crate::Hunter::ticks(h.recovery_s);
    if ticks > 0 {
        a.strike = Some(crate::Strike {
            phase: crate::StrikePhase::Recovery,
            ticks_left: ticks,
            prey: body,
            from_x: a.pose.x,
            from_z: a.pose.z,
            lure: true,
        });
    }
    let l = fauna.ledger_mut();
    l.lure_kills[crate::Founder::Rimling.index()] += 1;
    crate::pods::book_catch(&mut l.rimling, crate::pods::CAUGHT_LURE, parcel);
    true
}

/// The lit lures now: every awake, free body with a lure lit ([`crate::FounderState::lure`]).
pub fn lures(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<Beacon> {
    let fauna = &fauna.see();
    lures_from(&fauna.config, fauna.animals.iter(), view)
}

fn lures_from<'a>(config: &FaunaConfig, animals: impl Iterator<Item = &'a Animal>, view: &VoxelView<'_>) -> Vec<Beacon> {
    let c = view.config;
    let v = c.voxel_m;
    let depth = f64::from(c.depth) * v;
    animals
        .filter(|a| a.state != crate::State::Asleep && a.attached.is_none() && a.founder_state.lure > 0.0)
        .filter_map(|a| {
            let (x, z, y) = lure_point(config, a, v)?;
            let z = if c.topology.wraps_z() { c.wrap_m().canon(x, z)?.1 } else { z.clamp(0.0, (depth - 1e-6).max(0.0)) };
            Some(Beacon {
                kind: BeaconKind::Lure,
                x,
                z,
                y_m: y,
                sky: view.sky_visibility(i64::from(a.site.x), a.site.y, a.site.z),
                power: a.founder_state.lure,
                moving: crate::moved_recently(&config.predation, a),
                body: a.id,
            })
        })
        .collect()
}

/// Rebuilt from the roster before each frozen decision pass. Movement, growth,
/// births and deaths are therefore visible at the next pass; live serial decisions
/// do not read this snapshot. Buckets contain only free, recently moving bodies.
#[derive(Clone, Debug, Default)]
pub(crate) struct BodyLights {
    cells: rustc_hash::FxHashMap<(u32, u32), Vec<(usize, crate::Body)>>,
    lures: Vec<Beacon>,
    stamp: Option<(u64, u64, usize)>,
}

impl BodyLights {
    // A spatial bucket size in voxels, not an ecological distance.
    const CELL: u32 = 8;

    pub(crate) fn new(config: &FaunaConfig, animals: &[Animal], view: &VoxelView<'_>, tick: u64) -> Self {
        let mut cells: rustc_hash::FxHashMap<_, Vec<_>> = rustc_hash::FxHashMap::default();
        let c = view.config;
        for (i, a) in animals.iter().enumerate() {
            if a.attached.is_some() || !crate::moved_recently(&config.predation, a) { continue; }
            let Some(g) = crate::body_of(config, a) else { continue };
            let Some((x, z)) = c.wrap_m().canon(a.pose.x, a.pose.z) else { continue };
            let Some((cx, cz)) = c.wrap().col((x / c.voxel_m).floor() as i64, (z / c.voxel_m).floor() as i64) else { continue };
            cells.entry((cx / Self::CELL, cz / Self::CELL)).or_default().push((i, g));
        }
        Self { cells, lures: lures_from(config, animals.iter(), view),
            stamp: Some((tick, view.terrain_version, animals.len())) }
    }

    fn nearby(&self, view: &VoxelView<'_>, a: &Animal, radius: f64) -> Vec<(usize, crate::Body)> {
        let c = view.config;
        if !radius.is_finite() {
            let mut all: Vec<_> = self.cells.values().flatten().copied().collect();
            all.sort_unstable_by_key(|&(i, _)| i);
            return all;
        }
        // One column of conservative padding also covers roundoff at a radius edge.
        let lo = |p: f64| ((p - radius) / c.voxel_m).floor() as i64 - 1;
        let hi = |p: f64| ((p + radius) / c.voxel_m).floor() as i64 + 1;
        let Some(zs) = c.wrap().z_interval(lo(a.pose.z), hi(a.pose.z)) else { return Vec::new() };
        let mut xs: Vec<_> = c.wrap().x_interval(lo(a.pose.x), hi(a.pose.x)).iter().map(|x| x / Self::CELL).collect();
        let mut zs: Vec<_> = zs.iter().map(|z| z / Self::CELL).collect();
        xs.sort_unstable(); xs.dedup();
        zs.sort_unstable(); zs.dedup();
        let mut out = Vec::new();
        for x in xs {
            for &z in &zs {
                if let Some(cell) = self.cells.get(&(x, z)) { out.extend_from_slice(cell); }
            }
        }
        // Equal-distance looms retain the first body in the original roster.
        out.sort_unstable_by_key(|&(i, _)| i);
        out
    }
}

/// The bearing of `(dx, dz)` from `heading`, radians in `(−π, π]`, positive to the right.
fn bearing(heading: f64, dx: f64, dz: f64) -> f64 {
    use std::f64::consts::{PI, TAU};
    let d = (dx.atan2(dz) - heading).rem_euclid(TAU);
    if d > PI { d - TAU } else { d }
}

/// A body's eye: its centre column at its eye height over its base.
pub(crate) fn eye_of(config: &FaunaConfig, a: &Animal, v: f64) -> Option<(f64, f64, f64)> {
    let g = crate::body_of(config, a)?;
    Some((a.pose.x, crate::perception::base_m(a, v) + g.eye_m, a.pose.z))
}

/// FIRST-TICK: the fewest stands or blooms one job of a full beacon build reads (a cost
/// shape, not ecology): below it the split does not pay.
const BEACON_RANGE_MIN: usize = 2048;

/// FIRST-TICK-TESTS: a test's override of [`BEACON_RANGE_MIN`] (0: none), so that a small
/// world's full builds split (1) or never split (`usize::MAX`). Compiled into tests only.
#[cfg(test)]
pub(crate) static BEACON_RANGE_MIN_TEST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// [`BEACON_RANGE_MIN`], or a test's override of it.
fn beacon_range_min() -> usize {
    #[cfg(test)]
    {
        let n = BEACON_RANGE_MIN_TEST.load(std::sync::atomic::Ordering::Relaxed);
        if n > 0 {
            return n;
        }
    }
    BEACON_RANGE_MIN
}

/// At most this many beacons are tested for a clear line per reading, brightest first (a
/// cost bound, not ecology).
const MAX_LIGHT_RAYS: usize = 4;

/// **The photoreceptor's reading** of the body at `i` (module note), written to its record's
/// [`crate::perception::LightReading`]: the looming every call, the beacons at the remote
/// senses' rate (staggered by id) or when it has none yet. `daylight` is the sky's (1 with
/// the clock off).
pub(crate) fn refresh_light(fauna: &mut Own<'_>, view: &VoxelView<'_>, fv: &FloraView<'_>, daylight: f64) {
    #[cfg(feature = "profile")]
    let _timer = cubarium_voxel::profile::start_fine(cubarium_voxel::profile::Phase::FaunaLight);
    let a = *fauna.me;
    let Some(founder) = a.founder else { return };
    let table = fauna.config.founder(founder).senses;
    if !(table.light_m > 0.0) && !(table.loom_m > 0.0) {
        return;
    }
    if eye_of(&fauna.config, &a, view.config.voxel_m).is_none() {
        return;
    }
    if light_due_of(fauna, fauna.percept(a.id), &a) && table.light_m > 0.0 && !beacons_warm(fauna, view, fv) {
        // FAUNA-PAR: the beacons are warmed before the parallel pass ([`warm_beacons`]); a
        // live decision brings them up as the old rule did.
        match fauna.live_mut() {
            Some(f) => {
                let (full, clock) = (f.config.scent.nectar_full, f.config.maps.plant_clock);
                f.beacons.refresh_clocked(view, fv, full, clock);
            }
            None => {
                fauna.bail();
                return;
            }
        }
    }
    let bodies = fauna.is_frozen().then_some(&fauna.light_bodies)
        .filter(|b| b.stamp == Some((fauna.tick, view.terrain_version, fauna.see().animals.len())));
    if let Some(reading) = light_reading_among(fauna, fauna.percept(a.id), &a, view, daylight, bodies) {
        side!(fauna, percepts).entry().light = reading;
    }
}

/// FAUNA-PAR: whether the beacons are current for this tick's plants and terrain (their
/// refresh would do nothing).
pub(crate) fn beacons_warm(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, fv: &FloraView<'_>) -> bool {
    let fauna = &fauna.see();
    fauna.beacons.current(view, fv, fauna.config.scent.nectar_full)
}

/// FAUNA-PAR: bring the beacons up before the parallel pass when any lineage with a due body
/// reads them (a light sense or a nectar smell).
#[cfg(test)]
pub(crate) fn warm_beacons(fauna: &mut crate::FaunaCore, view: &VoxelView<'_>, fv: &FloraView<'_>, founders: &[bool; crate::Founder::COUNT]) {
    if beacons_read(&fauna.config, founders) {
        warm_beacons_in(&mut fauna.beacons, &fauna.config, view, fv);
    }
}

/// Whether a lineage with a due body (`founders`, by index) reads the beacons in its write
/// side: a live light sense or a live nectar smell ([`warm_beacons`]' condition).
pub(crate) fn beacons_read(config: &FaunaConfig, founders: &[bool; crate::Founder::COUNT]) -> bool {
    crate::Founder::ALL.iter().any(|&f| {
        founders[f.index()] && {
            let t = config.founder(f).senses;
            t.live && (t.light_m > 0.0 || t.smell_min > 0.0)
        }
    })
}

/// [`warm_beacons`]' refresh on beacons held apart from their layer (ANIMAL-WARM: taken out
/// for the stage's side-by-side refreshes), under the layer's `config`.
pub(crate) fn warm_beacons_in(beacons: &mut Beacons, config: &FaunaConfig, view: &VoxelView<'_>, fv: &FloraView<'_>) {
    #[cfg(feature = "profile")]
    let at = cubarium_voxel::profile::now();
    beacons.refresh_clocked(view, fv, config.scent.nectar_full, config.maps.plant_clock);
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::WarmBeacons, at, false);
}

/// Whether body `a`'s beacons are read this tick: at the remote senses' rate (staggered by
/// id), or when it has never read them; `p` its record as it now stands.
pub(crate) fn light_due_of(fauna: &(impl crate::live::AsSee + ?Sized), p: Option<&crate::Percept>, a: &Animal) -> bool {
    let fauna = &fauna.see();
    let stagger = fauna.config.perception.stagger_ticks();
    p.is_none_or(|p| p.light.tick == 0) || a.id % stagger == fauna.tick % stagger
}

/// **The photoreceptor's reading** of body `a` as [`refresh_light`] writes it, read only:
/// the beacons must already be refreshed when they are due ([`light_due_of`]). `None` for a
/// body with no light sense or no eye. The v3 observation reads it for a body whose
/// reflexes do not refresh its record ([`crate::observe_v3`]).
pub(crate) fn light_reading(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, view: &VoxelView<'_>, daylight: f64) -> Option<LightReading> {
    let fauna = &fauna.see();
    light_reading_of(fauna, fauna.side.percepts().get(&a.id), a, view, daylight)
}

/// [`light_reading`] with body `a`'s record `own` as it now stands (FAUNA-PAR: a decision's
/// own record, [`crate::own`]).
pub(crate) fn light_reading_of(fauna: &(impl crate::live::AsSee + ?Sized), own: Option<&crate::Percept>, a: &Animal, view: &VoxelView<'_>, daylight: f64) -> Option<LightReading> {
    light_reading_among(fauna, own, a, view, daylight, None)
}

/// A frozen decision uses the stage's local body candidates; live readers rebuild
/// from their current roster, including any earlier decision's writes.
fn light_reading_among(fauna: &(impl crate::live::AsSee + ?Sized), own: Option<&crate::Percept>, a: &Animal, view: &VoxelView<'_>, daylight: f64, bodies: Option<&BodyLights>) -> Option<LightReading> {
    let fauna = &fauna.see();
    let founder = a.founder?;
    let table = fauna.config.founder(founder).senses;
    if !(table.light_m > 0.0) && !(table.loom_m > 0.0) {
        return None;
    }
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let eye = eye_of(&fauna.config, a, v)?;
    let tick = fauna.tick;
    // Looming: the nearest moving body of another lineage within `loom_m` (3D, to its middle).
    // LJ-HUNT (`lure_masks_loom`): drawn to a lure, it sees no loom in a lit lanternjaw, nor in
    // a strike begun on it while lured; and that lure, moving, is still its beacon (below).
    let masks = fauna.config.light.lure_masks_loom;
    let lured = masks && drawn_to_lure_of(own);
    let striking_me = |o: &Animal| masks && o.strike.is_some_and(|s| s.prey == a.id && s.lure);
    let mut loom: Option<(f64, f64)> = None;
    if table.loom_m > 0.0 {
        let nearby = bodies.map(|b| b.nearby(view, a, table.loom_m)).unwrap_or_default();
        let full = bodies.is_none().then(|| fauna.animals.iter().enumerate());
        for (i, geometry) in nearby.into_iter().map(|(i, g)| (i, Some(g)))
            .chain(full.into_iter().flatten().map(|(i, _)| (i, None))) {
            let o = &fauna.animals[i];
            if o.id == a.id || o.founder == Some(founder) || o.attached.is_some() || !crate::moved_recently(&fauna.config.predation, o) {
                continue;
            }
            if (lured && o.founder_state.lure > 0.0) || striking_me(o) {
                continue;
            }
            let Some(og) = geometry.or_else(|| crate::body_of(&fauna.config, o)) else { continue };
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
            if dx.abs() > table.loom_m + og.length_m || dz.abs() > table.loom_m + og.length_m {
                continue;
            }
            let dy = crate::perception::base_m(o, v) + 0.5 * og.height_m - eye.1;
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            // S3b: only a body closing in, to reach the eye within `loom_tau_s` (its ground
            // velocity toward the eye; `dx, dz` run from the eye to it).
            let tau = fauna.config.light.loom_tau_s;
            let closing = || {
                let h = (dx * dx + dz * dz).sqrt();
                let (vx, vz) = (o.speed_m_s * o.pose.heading_rad.sin(), o.speed_m_s * o.pose.heading_rad.cos());
                let toward = if h > 0.0 { -(vx * dx + vz * dz) / h } else { 0.0 };
                toward > 0.0 && d < tau * toward
            };
            if d <= table.loom_m && (tau <= 0.0 || closing()) && loom.is_none_or(|(n, _)| d < n) {
                loom = Some((d, bearing(a.pose.heading_rad, dx, dz)));
            }
        }
    }
    let due = light_due_of(fauna, own, a);
    let ambient = daylight.clamp(0.0, 1.0) * view.sky_visibility(eye.0.div_euclid(v) as i64, a.sense_layer(v), a.site.z);
    let mut reading = own.map(|p| p.light).unwrap_or_default();
    reading.ambient = ambient;
    reading.looming = loom.map_or(0.0, |(d, _)| (1.0 - d / table.loom_m).clamp(0.0, 1.0).max(1e-9));
    reading.loom_bearing = loom.map_or(0.0, |(_, b)| b);
    if due && table.light_m > 0.0 {
        let cfg = fauna.config.light;
        let record = own.copied().unwrap_or_default();
        let live_lures;
        let lures = if let Some(bodies) = bodies { &bodies.lures } else {
            live_lures = lures(fauna, view);
            &live_lures
        };
        // S3b: a still beacon draws by level × its class's expectation; a class expected to
        // pay under `expect_min` is passed by. Moving lights repel by level.
        // BELLWING: the class and the level are the ones its eye sees (a lure is a flower to a
        // near-IR eye when it mimics one).
        let weight = |k: BeaconKind| if cfg.learn { expectation_of(&cfg, &record, k.class_seen(&cfg, table.nir), tick) } else { 1.0 };
        let mut seen: Vec<(f64, f64, f64, Beacon)> = Vec::new();
        let nearby = fauna.beacons.nearby(eye, ring, table.light_m);
        for b in nearby.into_iter().map(|i| fauna.beacons.ordered_entry(i).0).chain(lures.iter()) {
            if (b.kind == BeaconKind::Lure && b.body == a.id) || (!table.nir && b.kind == BeaconKind::Flower) {
                continue;
            }
            // LJ-HUNT: a lure it is drawn to, or one whose strike began on it while lured, does
            // not turn into a repellent when it moves (the lunge): it stays the still light it
            // follows.
            let entranced = b.kind == BeaconKind::Lure
                && b.moving
                && (lured || fauna.animal_by_id(b.body).is_some_and(|o| striking_me(o)));
            let b = &Beacon { moving: b.moving && !entranced, ..*b };
            let (dx, dz) = ring.delta((eye.0, eye.2), (b.x, b.z));
            if dx.abs() > table.light_m || dz.abs() > table.light_m {
                continue;
            }
            let dy = b.y_m - eye.1;
            let d = (dx * dx + dy * dy + dz * dz).sqrt();
            if d > table.light_m {
                continue;
            }
            if !b.moving && record.marked(b.x, b.z, tick, cfg.mark_radius_m, ring) {
                continue;
            }
            // FLOWER-FRUIT: a still cyan light draws only up close (`cyan_m`).
            if !b.moving && table.cyan_m > 0.0 && d > table.cyan_m && b.kind.class_seen(&cfg, table.nir) == CYAN {
                continue;
            }
            let level = received(&cfg, b.contrast_seen(&cfg, daylight, table.nir), d);
            if level >= table.light_min && level > 0.0 {
                let score = if b.moving { level } else { level * weight(b.kind) };
                if !b.moving && cfg.learn && weight(b.kind) < cfg.expect_min {
                    continue;
                }
                seen.push((score, level, d, *b));
            }
        }
        seen.sort_by(|p, q| q.0.total_cmp(&p.0).then(p.2.total_cmp(&q.2)));
        let (mut still, mut moving): (Option<(f64, Beacon)>, Option<(f64, Beacon)>) = (None, None);
        for &(_, level, d, b) in seen.iter().take(MAX_LIGHT_RAYS) {
            if (b.moving && moving.is_some()) || (!b.moving && still.is_some()) {
                continue;
            }
            let (dx, dz) = ring.delta((eye.0, eye.2), (b.x, b.z));
            let dy = b.y_m - eye.1;
            let clear = d <= 0.0 || {
                let dir = (dx / d, dy / d, dz / d);
                crate::senses::ray_first_hit(view, &TerrainOnly, a.id, eye, dir, d).is_none_or(|(h, _)| h >= d - v)
            };
            if !clear {
                continue;
            }
            if b.moving {
                moving = Some((level, b));
            } else {
                still = Some((level, b));
            }
        }
        reading.beacon = still.is_some();
        if let Some((level, b)) = still {
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (b.x, b.z));
            reading.beacon_kind = b.kind.index() as u8;
            reading.beacon_level = level;
            reading.beacon_bearing = bearing(a.pose.heading_rad, dx, dz);
            reading.beacon_x = b.x;
            reading.beacon_z = b.z;
            reading.beacon_y = b.y_m;
        } else {
            reading.beacon_level = 0.0;
        }
        match moving {
            Some((level, b)) => {
                let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (b.x, b.z));
                reading.repel_level = level;
                reading.repel_bearing = bearing(a.pose.heading_rad, dx, dz);
            }
            None => reading.repel_level = 0.0,
        }
        reading.tick = tick.max(1);
    }
    Some(reading)
}

/// What an inspection came to ([`inspect`]).
enum Inspection {
    /// Still inspecting (or just begun).
    Going,
    /// It failed: the place is marked.
    Failed,
}

/// The inspection of the beacon in the record of the body at `i`, which is within
/// `visit_m` of it: begun now (counted), going on, or failed after `visit_s` (marked and
/// counted).
fn inspect(fauna: &mut Own<'_>, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Inspection {
    let ring = ring.into();
    let a = *fauna.me;
    let Some(founder) = a.founder else { return Inspection::Going };
    let cfg = fauna.config.light;
    let tick = fauna.tick;
    let p = side!(fauna, percepts).entry();
    let (bx, bz, kind) = (p.light.beacon_x, p.light.beacon_z, p.light.beacon_kind);
    let same = p.visit.active && {
        let (dx, dz) = ring.delta((p.visit.x, p.visit.z), (bx, bz));
        dx * dx + dz * dz <= cfg.mark_radius_m * cfg.mark_radius_m
    };
    if !same {
        p.visit = Visit { active: true, kind, x: bx, z: bz, since: tick };
        claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().beacon_visits[founder.index()][usize::from(kind).min(BeaconKind::COUNT - 1)] += 1);
        return Inspection::Going;
    }
    if tick.saturating_sub(p.visit.since) < cubarium_voxel::ticks_at_least_one(cfg.visit_s) {
        return Inspection::Going;
    }
    let until = tick + cubarium_voxel::ticks_at_least_one(cfg.mark_s);
    p.mark(bx, bz, until);
    p.visit = Visit::default();
    p.light.beacon = false;
    claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().failed_visits[founder.index()][usize::from(kind).min(BeaconKind::COUNT - 1)] += 1);
    Inspection::Failed
}

/// The open inspection of body `id`, at `(x, z)`, closed as failed when the body is farther
/// than `visit_m` + `visit_leave_m` from it (horizontally): marked for `mark_s`, counted in
/// `failed_visits` and `left_visits`, and its class taught 0.
fn left_visit(fauna: &mut Own<'_>, x: f64, z: f64, founder: crate::Founder, ring: impl Into<cubarium_voxel::WrapM> + Copy) {
    let ring = ring.into();
    let cfg = fauna.config.light;
    let tick = fauna.tick;
    let Some(p) = side!(fauna, percepts).get_mut() else { return };
    if !p.visit.active {
        return;
    }
    let (dx, dz) = ring.delta((x, z), (p.visit.x, p.visit.z));
    let r = cfg.visit_m + cfg.visit_leave_m.max(0.0);
    if dx * dx + dz * dz <= r * r {
        return;
    }
    let (vx, vz, kind) = (p.visit.x, p.visit.z, p.visit.kind);
    p.mark(vx, vz, tick + cubarium_voxel::ticks_at_least_one(cfg.mark_s));
    p.visit = Visit::default();
    let k = usize::from(kind).min(BeaconKind::COUNT - 1);
    claim!(fauna, move |f: &mut crate::live::Cx<'_>| {
        f.ledger_mut().failed_visits[founder.index()][k] += 1;
        f.ledger_mut().left_visits[founder.index()][k] += 1;
    });
    learn(fauna, founder, BeaconKind::from_index(kind), 0.0);
}

/// The inspection of the body `id` ended in a meal (its mouth took food): no mark.
fn rewarded(fauna: &mut Own<'_>) {
    if let Some(p) = side!(fauna, percepts).get_mut() {
        p.visit = Visit::default();
    }
}

/// Away from a bearing (radians from the heading, positive right): a full turn to the
/// other side.
fn away(bearing: f64) -> f64 {
    if bearing > 0.0 { -1.0 } else { 1.0 }
}

/// **The bellwing's light and smell** over its heuristic (module note): `asked` and
/// `asked_lift` are its heuristic's answer this sample; `Some((actions, lift))` replaces
/// them, `None` leaves them. Only a live table with a light sense on a flyer.
#[cfg(test)]
pub(crate) fn steer_flyer(
    fauna: &mut crate::Fauna,
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    daylight: f64,
    asked: Actions,
    asked_lift: f64,
) -> Option<(Actions, f64)> {
    fauna.lane(|cx| Own::run(cx, i, |o| steer_flyer_own(o, view, fv, daylight, asked, asked_lift)))
}

/// [`steer_flyer`] for the deciding body ([`crate::own`]).
pub(crate) fn steer_flyer_own(
    fauna: &mut Own<'_>,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    daylight: f64,
    asked: Actions,
    asked_lift: f64,
) -> Option<(Actions, f64)> {
    let a = *fauna.me;
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    let table = phys.senses;
    phys.flight?;
    if !table.live || a.attached.is_some() {
        return None;
    }
    let _v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let budget = |fauna: &mut Own<'_>, m: LightMode| claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().light_budget[founder.index()][m as usize] += 1);
    // Its controller period: one sample of a lead (LEADS-PAY).
    let period_s = fauna.config.manifest(founder).cadence_ticks().max(1) as f64 * cubarium_voxel::DT;
    // 1. A sip at its mouth stands: an inspection that ends in a sip is rewarded, and (S3b) a
    //    new sip bout teaches its class — the inspected beacon's, else near-IR (a flower).
    if asked.feed > 0.5 && asked.forward == 0.0 && asked.turn == 0.0 && asked_lift == 0.0 {
        budget(fauna, LightMode::Sip);
        let tick = fauna.tick;
        let gap = cubarium_voxel::ticks_at_least_one(fauna.config.light.visit_s);
        let visit_m = fauna.config.light.visit_m;
        let p = side!(fauna, percepts).entry();
        let bout = p.last_sip == 0 || tick.saturating_sub(p.last_sip) > gap;
        p.last_sip = tick;
        // FINDINGS-FIX: the sip credits the inspected beacon only at it (within `visit_m`);
        // elsewhere it is a flower's, and the far visit closes with the sip, unlearned.
        let at_visit = {
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (p.visit.x, p.visit.z));
            dx * dx + dz * dz <= visit_m * visit_m
        };
        let visited = (p.visit.active && at_visit).then_some(p.visit.kind);
        if bout {
            let kind = visited.map_or(BeaconKind::Flower, BeaconKind::from_index);
            if let Some(k) = visited {
                claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().sipped_visits[founder.index()][usize::from(k).min(BeaconKind::COUNT - 1)] += 1);
            }
            learn(fauna, founder, kind, 1.0);
        }
        rewarded(fauna);
        crate::step::rove::tasted(fauna);
        return None;
    }
    // FINDINGS-FIX: an open inspection it has flown away from (beyond `visit_m` +
    // `visit_leave_m`) is closed as failed: marked, counted, its class taught 0.
    left_visit(fauna, a.pose.x, a.pose.z, founder, ring);
    refresh_light(fauna, view, fv, daylight);
    if fauna.bailed() {
        return None;
    }
    let p = *fauna.percept(a.id)?;
    // 2. A looming shadow repels: away and up.
    if p.light.looming > 0.0 {
        claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().loom_samples[founder.index()] += 1);
        budget(fauna, LightMode::Loom);
        rewarded(fauna);
        return Some((Actions { forward: 1.0, turn: away(p.light.loom_bearing), feed: 0.0 }, 1.0));
    }
    // 3. Fed, perched, dropping or blocked: its heuristic's.
    let fb = a.founder_state.feedback;
    let refused = fb.attempted_equivalent > 0.0 && fb.delivered_equivalent / fb.attempted_equivalent < fauna.config.teachers.motor_refused;
    if !a.eating || a.mobility.mode != MobilityMode::Fly || a.mobility.falling || refused {
        budget(fauna, LightMode::Held);
        return None;
    }
    let cfg = fauna.config.light;
    // 4. A moving light repels when it outshines the brightest still one.
    if p.light.repel_level > 0.0 && p.light.repel_level >= p.light.beacon_level {
        claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().repel_samples[founder.index()] += 1);
        budget(fauna, LightMode::Repel);
        return Some((Actions { forward: 1.0, turn: away(p.light.repel_bearing), feed: 0.0 }, asked_lift));
    }
    // 5. A still light attracts.
    if p.light.beacon {
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (p.light.beacon_x, p.light.beacon_z));
        let dh = (dx * dx + dz * dz).sqrt();
        let h = phys.body_at(a.body).height_m;
        let lift = (cfg.lift_per_m * (p.light.beacon_y - 0.5 * h - a.pose.y_m)).clamp(-1.0, 1.0);
        let want = dx.atan2(dz);
        // A nearby flower is inspected only once the mouth can actually sip it.
        // Stopping at visit_m left wall flowers outside the smaller sip radius.
        let can_sip = || {
            let s = crate::flight::Shape::of(&phys, &phys.flight.expect("a flyer"), a.body);
            crate::flight::bloom_in_reach(view, fv, crate::flight::mouth_point(&a, s),
                s.r + phys.body_at(a.body).mouth_reach_m).is_some()
        };
        if dh <= cfg.visit_m && (p.light.beacon_kind != BeaconKind::Flower as u8 || can_sip()) {
            let kind = p.light.beacon_kind;
            if let Inspection::Failed = inspect(fauna, ring) {
                learn(fauna, founder, BeaconKind::from_index(kind), 0.0);
                budget(fauna, LightMode::inspect(kind));
                return None;
            }
            claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().beacon_samples[founder.index()] += 1);
            budget(fauna, LightMode::inspect(kind));
            let mut act = crate::hunt::head(a.pose.heading_rad, want, 0.0, 1.0);
            act.forward = 0.0;
            return Some((act, lift));
        }
        // S3b: short of it and not moving for `visit_s` — wedged — it gives the beacon up;
        // LEADS-PAY: so it does when its leads have run past their budget without a sip.
        let spent = crate::step::rove::lead_spent(fauna, period_s);
        if spent || a.still_ticks >= cubarium_voxel::ticks_at_least_one(cfg.visit_s) {
            let until = fauna.tick + cubarium_voxel::ticks_at_least_one(cfg.mark_s);
            let rec = side!(fauna, percepts).entry();
            rec.mark(p.light.beacon_x, p.light.beacon_z, until);
            rec.visit = Visit::default();
            rec.light.beacon = false;
            if spent {
                budget(fauna, LightMode::Search);
            } else {
                claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().stalled_visits[founder.index()] += 1);
                budget(fauna, LightMode::Stall);
            }
            return None;
        }
        claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().beacon_samples[founder.index()] += 1);
        budget(fauna, LightMode::approach(p.light.beacon_kind));
        let forward = if dh <= cfg.near_m { cfg.near_forward } else { 1.0 };
        return Some((crate::hunt::head(a.pose.heading_rad, want, forward, 1.0), lift));
    }
    // 6. Smell leads: up the nectar plume's gradient (NECTAR-SCENT: in the air, around the
    //    bloom, so up it in 3D leads to the flower head itself).
    if table.smell_min > 0.0 {
        let Some(s) = smell_nectar_own(fauna, &a, view, fv, table.smell_min) else { return None };
        let gh = (s.gx * s.gx + s.gz * s.gz).sqrt();
        if s.level >= table.smell_min && (gh > 0.0 || s.gy != 0.0) && !scent_from_marked_of(fauna, fauna.percept(a.id), view, s.source) {
            // LEADS-PAY: a scent followed past the budget without a sip: its source is
            // marked, and the scent from it passed by.
            if crate::step::rove::lead_spent(fauna, period_s) {
                if let Some((x, _, z)) = s.source {
                    let until = fauna.tick + cubarium_voxel::ticks_at_least_one(cfg.mark_s);
                    side!(fauna, percepts).entry().mark(x, z, until);
                }
                budget(fauna, LightMode::Search);
                return None;
            }
            claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().scent_led_samples[founder.index()] += 1);
            budget(fauna, LightMode::Scent);
            // Along the gradient: its level part sets the heading and the forward effort, its
            // height part the lift, in proportion (full lift is the flight's
            // `lift_speed_fraction` of the cruise), the larger of the two at full effort.
            let lsf = phys.flight.map_or(1.0, |f| f.lift_speed_fraction).max(1e-9);
            let m = gh.max(s.gy.abs() / lsf);
            let want = if gh > 0.0 { s.gx.atan2(s.gz) } else { a.pose.heading_rad };
            let lift = (s.gy / (lsf * m)).clamp(-1.0, 1.0);
            return Some((crate::hunt::head(a.pose.heading_rad, want, (gh / m).clamp(0.0, 1.0), 0.0), lift));
        }
    }
    budget(fauna, LightMode::Search);
    None
}

/// FINDINGS-FIX-2: whether the nectar scent bellwing `a` smells comes from a place it has
/// marked "no reward here": the plume's main source (the flower or lit lure giving the most
/// of it, [`crate::scent::Plume::source`]) under one of its marks, by the light rule's own
/// mark test (`mark_radius_m`, for the mark's `mark_s`). Such a scent is passed by as the
/// marked beacon is.
fn scent_from_marked_of(fauna: &(impl crate::live::AsSee + ?Sized), record: Option<&crate::Percept>, view: &VoxelView<'_>, source: Option<(f64, f64, f64)>) -> bool {
    let fauna = &fauna.see();
    let Some(record) = record else { return false };
    let Some((x, _, z)) = source else { return false };
    let ring = view.config.wrap_m();
    record.marked(x, z, fauna.tick, fauna.config.light.mark_radius_m, ring)
}

/// **The nectar plume bellwing `a` smells** (NECTAR-SCENT, [`crate::scent::nectar_plume`]),
/// at its eye: every flower holding nectar and every lit lure but its own, by 3D distance
/// from the bloom; nothing under `floor`.
pub(crate) fn smell_nectar(fauna: &mut crate::live::Cx<'_>, a: &Animal, view: &VoxelView<'_>, fv: &FloraView<'_>, floor: f64) -> crate::scent::Plume {
    #[cfg(feature = "profile")]
    let _timer = cubarium_voxel::profile::start_fine(cubarium_voxel::profile::Phase::FaunaNectar);
    let v = view.config.voxel_m;
    let Some(eye) = eye_of(&fauna.config, a, v) else { return crate::scent::Plume::default() };
    let (full, clock) = (fauna.config.scent.nectar_full, fauna.config.maps.plant_clock);
    fauna.beacons.refresh_clocked(view, fv, full, clock);
    crate::scent::nectar_plume_indexed(fauna, view, eye, a.id, floor)
}

/// [`smell_nectar`] for the deciding body: `None` when the beacons are not warm on a frozen
/// base (the decision bailed).
fn smell_nectar_own(fauna: &mut Own<'_>, a: &Animal, view: &VoxelView<'_>, fv: &FloraView<'_>, floor: f64) -> Option<crate::scent::Plume> {
    if !beacons_warm(fauna, view, fv) {
        match fauna.live_mut() {
            Some(f) => return Some(smell_nectar(f, a, view, fv, floor)),
            None => {
                fauna.bail();
                return None;
            }
        }
    }
    #[cfg(feature = "profile")]
    let _timer = cubarium_voxel::profile::start_fine(cubarium_voxel::profile::Phase::FaunaNectar);
    let v = view.config.voxel_m;
    let Some(eye) = eye_of(&fauna.config, a, v) else { return Some(crate::scent::Plume::default()) };
    // FAUNA-MAPS M2: a frozen decision's lures are the stage's, laid from the same frozen
    // roster before the pass (`BodyLights`), instead of a scan of every body per smell.
    let stage = fauna.config.maps.plant_clock && fauna.is_frozen();
    let lures = stage
        .then_some(&fauna.light_bodies)
        .filter(|b| b.stamp == Some((fauna.tick, view.terrain_version, fauna.see().animals.len())))
        .map(|b| b.lures.as_slice());
    if let Some(stage) = lures.filter(|_| crate::maps::clock_oracle_on()) {
        let roster = crate::light::lures(fauna, view);
        crate::maps::clock_book(crate::maps::ClockOracle::NectarLures, roster.as_slice() == stage);
    }
    Some(crate::scent::nectar_plume_lured(fauna, view, eye, a.id, floor, lures))
}

/// **The capgnawer's cyan** (D2, module note) over its forager: `asked` is its forager's
/// answer, `fungal` the response its `Chem` reads (`None` when it reads none). `Some`
/// replaces the answer. Only a live table with a light sense on a body that walks.
#[cfg(test)]
pub(crate) fn steer_glow(
    fauna: &mut crate::Fauna,
    i: usize,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    daylight: f64,
    asked: Actions,
    fungal: Option<f64>,
) -> Option<Actions> {
    fauna.lane(|cx| Own::run(cx, i, |o| steer_glow_own(o, view, fv, daylight, asked, fungal)))
}

/// [`steer_glow`] for the deciding body ([`crate::own`]).
pub(crate) fn steer_glow_own(
    fauna: &mut Own<'_>,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    daylight: f64,
    asked: Actions,
    fungal: Option<f64>,
) -> Option<Actions> {
    let a = *fauna.me;
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    let table = phys.senses;
    if !table.live || !(table.light_m > 0.0) || phys.flight.is_some() || a.attached.is_some() || a.mobility.climb.is_some() {
        return None;
    }
    // Food at its mouth: its forager eats, and an inspection that ends here is rewarded.
    if asked.feed > 0.5 {
        rewarded(fauna);
        reset_glow_approach(fauna);
        return None;
    }
    let cfg = fauna.config.light;
    // Its chemistry leads; fed, it does not look.
    if !a.eating || fungal.is_some_and(|q| q >= cfg.glow_scent_gate) {
        reset_glow_approach(fauna);
        return None;
    }
    refresh_light(fauna, view, fv, daylight);
    if fauna.bailed() {
        return None;
    }
    let p = *fauna.percept(a.id)?;
    if !p.light.beacon {
        reset_glow_approach(fauna);
        return None;
    }
    let ring = view.config.wrap_m();
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (p.light.beacon_x, p.light.beacon_z));
    let dh = (dx * dx + dz * dz).sqrt();
    let want = dx.atan2(dz);
    // Capgnawers do not patrol as hunters, so their existing hunt memory can hold
    // a bounded light approach. Circling counts as movement: still_ticks cannot
    // catch it. Allow one sensed-range traversal at cruise plus visit_s, then mark
    // the unrewarded place just as a stalled bellwing does. No new saved state.
    if founder == crate::Founder::Capgnawer {
        let manifest = fauna.config.manifest(founder);
        let tick = fauna.tick;
        let m = &mut fauna.me.hunt;
        let (px, pz) = ring.delta((m.patch.0, m.patch.1), (p.light.beacon_x, p.light.beacon_z));
        if m.mode != crate::HuntMode::Travel || px.hypot(pz) > cfg.mark_radius_m {
            m.mode = crate::HuntMode::Travel;
            m.samples = 0;
            m.patch = (p.light.beacon_x, p.light.beacon_z);
        }
        let travel_s = table.light_m / manifest.cruise_m_per_s.max(1e-9);
        let cadence_s = manifest.cadence_ticks() as f64 / f64::from(crate::TICK_HZ);
        let budget = ((travel_s + cfg.visit_s) / cadence_s).ceil().max(1.0);
        if f64::from(m.samples) >= budget {
            let rec = side!(fauna, percepts).entry();
            rec.mark(p.light.beacon_x, p.light.beacon_z,
                tick + cubarium_voxel::ticks_at_least_one(cfg.mark_s));
            rec.visit = Visit::default();
            rec.light.beacon = false;
            claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().stalled_visits[founder.index()] += 1);
            reset_glow_approach(fauna);
            return None;
        }
        m.samples = m.samples.saturating_add(1);
    }
    claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().beacon_samples[founder.index()] += 1);
    // A walking body's centre need not reach the light: its footprint or turning
    // circle can hold it just outside visit_m. Start the existing no-reward timer
    // in the near band while it keeps approaching, so this cannot orbit forever.
    if dh <= cfg.near_m.max(cfg.visit_m) {
        if let Inspection::Failed = inspect(fauna, ring) {
            reset_glow_approach(fauna);
            return None;
        }
    }
    if dh <= cfg.visit_m {
        let mut act = crate::hunt::head(a.pose.heading_rad, want, 0.0, 1.0);
        act.forward = 0.0;
        return Some(act);
    }
    let forward = if dh <= cfg.near_m { cfg.near_forward } else { 1.0 };
    Some(crate::hunt::head(a.pose.heading_rad, want, forward, 1.0))
}

fn reset_glow_approach(fauna: &mut Own<'_>) {
    if fauna.me.founder == Some(crate::Founder::Capgnawer) {
        fauna.me.hunt.mode = crate::HuntMode::Idle;
        fauna.me.hunt.samples = 0;
    }
}

/// Whether the body `id` is drawn to a lure now — inspecting one, or with a lure its
/// brightest still beacon (the lure-kill readout).
pub(crate) fn drawn_to_lure(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> bool {
    let fauna = &fauna.see();
    drawn_to_lure_of(fauna.side.percepts().get(&id))
}

/// [`drawn_to_lure`] on the body's record `p` as it now stands.
pub(crate) fn drawn_to_lure_of(p: Option<&crate::Percept>) -> bool {
    let lure = BeaconKind::Lure.index() as u8;
    p.is_some_and(|p| (p.visit.active && p.visit.kind == lure) || (p.light.beacon && p.light.beacon_kind == lure))
}

#[cfg(test)]
#[path = "beacon_live_tests.rs"]
mod beacon_live_tests;
#[cfg(test)]
#[path = "first_tick_indep_tests.rs"]
mod first_tick_indep_tests;
#[cfg(test)]
#[path = "beacon_patch_tests.rs"]
mod beacon_patch_tests;
#[cfg(test)]
#[path = "beacon_patch_indep_tests.rs"]
mod beacon_patch_indep_tests;
#[cfg(test)]
#[path = "patch_follow_beacon_indep_tests.rs"]
mod patch_follow_beacon_indep_tests;
#[cfg(test)]
#[path = "load_equal_indep_tests.rs"]
mod load_equal_indep_tests;
#[cfg(test)]
#[path = "fm2_light_tests.rs"]
pub(crate) mod fm2_tests;

crate::memory::owner!(Beacons { vectors [built, built_scent, sources, live, members, by_slot] maps [] fields [index, packed, spread] });
crate::memory::owner!(BeaconNode { vectors [entries] maps [] fields [children] });

#[cfg(test)]
#[path = "reflex_light_tests.rs"]
pub(crate) mod reflex_independent_tests;

crate::memory::owner!(BeaconList { vectors [list, scent] maps [] fields [] });
