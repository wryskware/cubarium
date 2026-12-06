//! **The perception core** (SENSES-CORE, S1 of the senses pass;
//! `design/7_Research/senses-review-2026-10-06.md` §3 and §5, with Astra's design in
//! `design/7_Research/astra-senses-2026-10-06.md`): one record per body of what it senses,
//! which its heuristics read and nothing else.
//!
//! # The record ([`Percept`])
//!
//! Fixed size, per body, kept in [`crate::Fauna`] by id:
//! - **tracks**: the bodies sensed at its last remote sensing, nearest first (at most
//!   [`MAX_TRACKS`]), each a [`Track`] — its class to the observer (prey, threat, kin), its
//!   position then (the **last-known** point), the 3D distance, bearing and elevation, the
//!   **modality mask** of every sense that detected it ([`SIGHT`], [`HEARING`], [`TREMOR`]),
//!   the loudness and footfall received, its size, and the tick it was sensed;
//! - **best**: per class ([`class`]), the strongest (nearest) item of the latest sensing that
//!   had one, kept with its tick when a later sensing has none — memory, aged by the tick;
//! - **focus**: the one body a behaviour pursues ([`Percept::focus`]), its last-known point
//!   updated only on a sensing that has it; a pursuit walks there and gives up after
//!   [`crate::PerceptionConfig::give_up_s`];
//! - **scent**: per channel, the level and gradient where it stands ([`crate::scent`]);
//! - **tremor**: the footfall felt on its left and right;
//! - **carcasses**: the usable carcasses within the hunt's carcass scan (a hunter's);
//! - **light** (S3, [`crate::light`]): the ambient light, the looming shadow, the brightest
//!   still beacon and the brightest moving one ([`LightReading`]);
//! - **marks** (S3): the failed-visit memory, places marked "no reward here" until they
//!   decay, and the beacon being inspected ([`Visit`]).
//!
//! # Who fills it
//!
//! A lineage whose [`crate::SenseTable`] is **live** (the Veilhound in S1) is filled by the
//! core:
//! - **Remote senses** at [`crate::PerceptionConfig::remote_hz`], staggered by id
//!   ([`sense_pass`]): bodies are binned each tick; an observer weighs at most
//!   `max_candidates` prey and threats, nearest first (and the nearest of its own lineage),
//!   each with **one terrain ray** from its eye to the body's middle that all three senses
//!   share — clear, sight may see and hearing and tremor arrive whole; blocked, no sight and
//!   hearing and tremor times the occlusion knob. Range is the **3D** distance. Hearing's
//!   emission is `speed^a × length^b` over the distance. Tremor reaches only from bodies on
//!   the ground.
//! - **Tick-rate parts** at each of its controller samples ([`refresh`]): the tremor
//!   reading, the scent reading, the carcasses.
//!
//! S2 turns on the frondgrazer's, loftstrider's, seedporter's and littershredder's tables, with
//! two inputs from their responses ([`crate::vigil`]): a grazer with its head down between
//! scans sees [`crate::SenseTable::feeding_sight_fraction`] of its range, and a running body
//! is louder by its [`crate::Vigilance::run_noise`]. An observer weighs up to
//! [`crate::SenseTable::kin_tracks`] of its own lineage, and a dependent young its mother
//! besides (SP-FOLLOW, [`crate::nurse::weighs_as_mother`]).
//!
//! The ripple-snail and colonist also have live tables. A lineage with its table off
//! (the lanternjaw) uses the **interim rules** in [`refresh`]:
//! - threats: the flee rule's — the nearest body that hunts it ([`crate::kind_of`]: moving,
//!   or within 0.5 m) within `flee_sight_m`, ahead, on a ray of the predation occupancy;
//! - prey: the lanternjaw patrol's — every body it takes ([`crate::is_prey_of`]) within its
//!   `hunt.sight_m` ahead on that ray, or whose tremor reaches it within `tremor_radius_m`;
//! - tremor: every moving body within `tremor_radius_m` ([`crate::FaunaView::tremor`]).

use cubarium_voxel::{DT, VoxelView};
use serde::{Deserialize, Serialize};

use crate::scent::{ScentChannel, ScentReading};
use crate::{Animal, FaunaConfig, Founder, SenseTable};

/// The modality bits of a [`Track::modes`].
pub const SIGHT: u8 = 1;
pub const HEARING: u8 = 2;
pub const TREMOR: u8 = 4;
/// Smell is never a body's: it marks a draw up a scent ([`crate::FaunaLedger::pack_draws_by_sense`]).
pub const SMELL: u8 = 8;
/// The ledger's modality order: `[sight, hearing, tremor, smell]`.
pub const MODALITIES: [u8; 4] = [SIGHT, HEARING, TREMOR, SMELL];

/// The tracks one record holds at most (a capacity, not ecology: the core weighs at most
/// [`crate::PerceptionConfig::max_candidates`] plus one).
pub const MAX_TRACKS: usize = 32;
/// The carcasses one record holds at most.
pub const MAX_CARCASSES: usize = 8;
/// The funnel events one record remembers ([`Percept::first`]; a capacity).
pub const FUNNEL_MEMORY: usize = 32;
/// The failed-visit marks one body holds at once (a cache size, not ecology).
pub const MAX_MARKS: usize = 8;

/// What a sensed body is to the observer ([`Track::class`]).
pub mod class {
    /// On its hunter's list.
    pub const PREY: u8 = 0;
    /// Its own lineage on the other's list.
    pub const THREAT: u8 = 1;
    /// Its own lineage.
    pub const KIN: u8 = 2;
    /// Food, beacons and unknowns: S2 and S3's.
    pub const FOOD: u8 = 3;
    pub const BEACON: u8 = 4;
    pub const UNKNOWN: u8 = 5;
    pub const COUNT: usize = 6;
}

/// The hunt funnel's stages ([`crate::FaunaLedger::funnel`]).
pub const SENSED: usize = 0;
pub const APPROACHED: usize = 1;
pub const STRUCK: usize = 2;
pub const KILLED: usize = 3;
pub const EATEN: usize = 4;
pub const FUNNEL_STAGES: [&str; 5] = ["sensed", "approached", "struck", "killed", "eaten"];

/// One sensed body (module note).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Holds a body.
    pub known: bool,
    pub id: u64,
    /// Its lineage's [`Founder::index`].
    pub lineage: u8,
    /// [`class`].
    pub class: u8,
    /// [`SIGHT`] | [`HEARING`] | [`TREMOR`]: every sense that detected it.
    pub modes: u8,
    /// Where it was: its centre on the ring and its base height, metres, and its face.
    pub x: f64,
    pub z: f64,
    pub y_m: f64,
    pub site: (u32, u32, u32),
    /// Its base over the support under it, metres (0 on the ground).
    pub lift_m: f64,
    /// On the ground (walking, not climbing), and climbing.
    pub grounded: bool,
    pub climbing: bool,
    /// Moved within the still window ([`crate::moved_recently`]).
    pub moving: bool,
    /// From the observer's eye to its middle, metres (3D), and the bearing from the
    /// observer's heading (radians, positive to the right) and elevation.
    pub d_m: f64,
    pub bearing: f64,
    pub elevation: f64,
    /// The loudness heard and the footfall felt from it.
    pub loud: f64,
    pub felt: f64,
    /// Its length, metres.
    pub size_m: f64,
    /// The tick it was sensed.
    pub tick: u64,
    /// Its heading then, radians (S2: a herd bolts the way a neighbour runs).
    pub heading: f64,
    /// **FEAR**: its posture as seen ([`posture`]); [`posture::ACTIVE`] unless sight detected
    /// it (a posture is read by eye: a still body is neither heard nor felt).
    pub posture: u8,
    /// **Lame as seen** (CONTRACTS): sight detected it with its wound at or over the
    /// perception's `lame_wound`.
    #[serde(default)]
    pub lame: bool,
    /// **Its stance as seen** (LS-DEFEND, [`stance`]): read by eye only, [`stance::NONE`]
    /// unless sight detected it.
    #[serde(default)]
    pub stance: u8,
}

/// **A body's stance** as a sighted observer reads it (behaviour-AI §2.1): `GUARD` for a
/// loftstrider braced facing a threat; `RUSH` is the Veilhound's, reserved.
pub mod stance {
    pub const NONE: u8 = 0;
    pub const GUARD: u8 = 1;
    pub const RUSH: u8 = 2;
}

/// The stance sight shows of body `o`: its own, none asleep.
pub fn stance_of(o: &Animal) -> u8 {
    if o.state == crate::State::Asleep { stance::NONE } else { o.stance }
}

/// **A body's posture** as a sighted observer reads it (FEAR, [`posture_of`]).
pub mod posture {
    /// Up and about, or not seen: whatever it is doing, it may come.
    pub const ACTIVE: u8 = 0;
    /// Awake and still: no strike, not moving within the still window, not feeding (lying
    /// or standing, whatever its state: FEAR-2).
    pub const REST: u8 = 1;
    /// Asleep.
    pub const ASLEEP: u8 = 2;
    /// **CALLS-REST**: lying in light rest, head up ([`crate::sleep`]). Every rule but the
    /// sleeps-lighter rule reads it as [`ASLEEP`], as it read every sleeper before.
    pub const DOZE: u8 = 3;
}

/// **FEAR**: `o`'s posture ([`posture`]): asleep; still (awake, no strike under way, not
/// feeding, still for the predation table's `still_after_s`); else active. **FEAR-2**: still in
/// any awake state, not only [`crate::State::Resting`]: a Veilhound standing idle (its state
/// `Walking`, not due a step) reads the same to an eye as one lying awake, and FEAR's
/// `Resting` test left those idle hunters active. A body feeding ([`crate::State::Cropping`],
/// a hunter at a carcass) is active: FEAR's probe found prey fleeing a feeding Veilhound in at
/// most 1 % of the seedporter's flight ticks (0–8 % of the loftstrider's), too little to rule on.
pub fn posture_of(config: &FaunaConfig, o: &Animal) -> u8 {
    if crate::sleep::light_rest(o) {
        posture::DOZE
    } else if o.state == crate::State::Asleep {
        posture::ASLEEP
    } else if o.state != crate::State::Cropping && o.strike.is_none() && !crate::moved_recently(&config.predation, o) {
        posture::REST
    } else {
        posture::ACTIVE
    }
}

impl Track {
    /// Its last-known point as a [`cubarium_voxel_flora::Site`].
    pub fn face(&self) -> cubarium_voxel_flora::Site {
        cubarium_voxel_flora::Site { x: self.site.0, y: self.site.1, z: self.site.2 }
    }

    /// Ticks since it was sensed.
    pub fn age(&self, now: u64) -> u64 {
        now.saturating_sub(self.tick)
    }
}

/// **The light reading** (S3, [`crate::light`]): what its photoreceptor reads — one
/// receptor, so a direction and a level, never a shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LightReading {
    /// The light where its eye is: `sky × daylight`.
    pub ambient: f64,
    /// A shadow falling on it: `1 − d / loom_m` of the nearest moving body within its
    /// `loom_m` (0 none), and its bearing from the heading (radians, positive right).
    pub looming: f64,
    pub loom_bearing: f64,
    /// The brightest **still** beacon it sees (a clear line, not under a failed-visit mark):
    /// whether there is one, its kind ([`crate::BeaconKind`] as `u8`), its bearing and level,
    /// and where it is (ring `x`, `z`, height `y`, metres).
    pub beacon: bool,
    pub beacon_kind: u8,
    pub beacon_bearing: f64,
    pub beacon_level: f64,
    pub beacon_x: f64,
    pub beacon_z: f64,
    pub beacon_y: f64,
    /// The brightest **moving** light it sees (a lure on a body that moved): level (0 none)
    /// and bearing. A moving light repels.
    pub repel_level: f64,
    pub repel_bearing: f64,
    /// The tick the beacons were last read (they are read at the remote senses' rate).
    pub tick: u64,
}

/// **A failed-visit mark** (S3): "no reward here" around `(x, z)` (ring metres) until the
/// tick; 0 is an empty slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub x: f64,
    pub z: f64,
    pub until_tick: u64,
}

/// **The beacon being inspected** (S3): where, its kind, and the tick the inspection began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    pub active: bool,
    pub kind: u8,
    pub x: f64,
    pub z: f64,
    pub since: u64,
}

/// **A body's percept record** (module note).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Percept {
    /// The tick of its last remote sensing (or interim fill).
    pub tick: u64,
    pub n: u8,
    pub tracks: [Track; MAX_TRACKS],
    /// Per [`class`], the nearest item of the latest sensing that had one.
    #[serde(with = "crate::keys::by_track_class")]
    pub best: [Track; class::COUNT],
    /// The body a behaviour pursues, at its last-known point.
    pub focus: Track,
    #[serde(with = "crate::keys::by_scent")]
    pub scent: [ScentReading; ScentChannel::COUNT],
    pub tremor: [f64; 2],
    /// REMAINS: the usable dead bodies it knows, by remains id ([`crate::Remains::id`]). Saved
    /// under new names: an older save's carcass faces are a field removed, ignored.
    #[serde(default, rename = "n_carcass_ids")]
    pub n_carcasses: u8,
    #[serde(default, rename = "carcass_ids")]
    pub carcasses: [u64; MAX_CARCASSES],
    pub light: LightReading,
    /// **The failed-visit memory** (S3): places marked "no reward here", each until it
    /// decays ([`crate::LightConfig::mark_s`]).
    pub marks: [Mark; MAX_MARKS],
    /// The beacon it is inspecting.
    pub visit: Visit,
    /// **The funnel's memory**: `(stage, key, tick)` of the events it counted lately — a
    /// prey sensed or approached (by id), a carcass eaten (by face). An event counts once
    /// per episode: again only after [`crate::PerceptionConfig::give_up_s`] without it.
    pub recent: [(u8, u64, u64); FUNNEL_MEMORY],
    /// **Its ground response's state** (S2, [`crate::vigil`]): scans, flight, alarm,
    /// orientation, freeze.
    pub vigil: crate::Vigil,
    /// **Which light pays** (S3b, [`crate::light::expectation`]): per beacon class (near-IR,
    /// cyan) the learned offset from the innate reward expectation as of `expect_tick`; it
    /// relaxes back over `forget_s`. All zero: naive.
    pub expect: [f64; crate::light::CLASSES],
    pub expect_tick: u64,
    /// The tick of its last sip (0: none yet): a sip bout teaches once.
    pub last_sip: u64,
    /// **The ground it stands on** (BONDS stage 1, [`crate::marks::MarkField::classify`]): the
    /// freshest identified scent mark per class in its own mark cell at its last sensing, read
    /// through its own bonds. All zero for a lineage with no social table. By name; a save
    /// without it reads unmarked ground.
    #[serde(default)]
    pub ground: crate::marks::Ground,
}

impl Percept {
    /// Its current tracks.
    pub fn tracks(&self) -> &[Track] {
        &self.tracks[..usize::from(self.n).min(MAX_TRACKS)]
    }

    /// The track of body `id`, if sensed at its last sensing.
    pub fn track(&self, id: u64) -> Option<&Track> {
        self.tracks().iter().find(|t| t.id == id)
    }

    /// The usable carcasses it knows: their remains ids ([`crate::Remains::id`]), in id order.
    pub fn carcass_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.carcasses[..usize::from(self.n_carcasses).min(MAX_CARCASSES)].iter().copied()
    }

    /// Whether the funnel event `(stage, key)` begins a new episode at `now` — not seen
    /// within `window` ticks; it is remembered (or its tick refreshed) either way.
    pub fn first(&mut self, stage: usize, key: u64, now: u64, window: u64) -> bool {
        let stage = stage as u8;
        if let Some(e) = self.recent.iter_mut().find(|e| e.0 == stage && e.1 == key && e.2 != 0) {
            let new = now.saturating_sub(e.2) > window;
            e.2 = now.max(1);
            return new;
        }
        let k = (0..FUNNEL_MEMORY).min_by_key(|&k| self.recent[k].2).unwrap_or(0);
        self.recent[k] = (stage, key, now.max(1));
        true
    }

    /// Whether `(x, z)` is under a mark that has not decayed at `now` (within `radius` of
    /// its centre on a ring `ring` metres round).
    pub fn marked(&self, x: f64, z: f64, now: u64, radius: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> bool {
        let ring = ring.into();
        self.marks.iter().any(|m| {
            if m.until_tick <= now {
                return false;
            }
            let (dx, dz) = ring.delta((m.x, m.z), (x, z));
            dx * dx + dz * dz <= radius * radius
        })
    }

    /// Mark `(x, z)` "no reward here" until `until_tick`, over the slot that decays first.
    pub fn mark(&mut self, x: f64, z: f64, until_tick: u64) {
        let k = (0..MAX_MARKS).min_by_key(|&k| self.marks[k].until_tick).unwrap_or(0);
        self.marks[k] = Mark { x, z, until_tick };
    }

    fn set_tracks(&mut self, tracks: &[Track]) {
        let n = tracks.len().min(MAX_TRACKS);
        self.tracks = [Track::default(); MAX_TRACKS];
        self.tracks[..n].copy_from_slice(&tracks[..n]);
        self.n = n as u8;
    }

    /// Point the focus at body `id` (a pursuit begins): kept as it is when it already
    /// holds that body; else taken from its tracks, or unknown (aged from `now`).
    pub fn set_focus(&mut self, id: u64, now: u64) {
        if self.focus.known && self.focus.id == id {
            return;
        }
        self.focus = match self.track(id) {
            Some(t) => *t,
            None => Track { known: false, id, tick: now, ..Track::default() },
        };
    }
}

/// What one body is to another, for the record: prey on the observer's list, threat when
/// the observer is on the other's, kin of its own lineage; `None` for anything else (S1
/// weighs no other body). BONDS-FEED: a lineage whose grown body is not worth the observer's
/// while ([`crate::Hunter::worth_hunting`], ARRIVAL-2: "the bellwing is off its list") is no
/// prey to it, so a swarm of them takes none of its `max_candidates` from the prey it hunts.
pub(crate) fn class_of(config: &FaunaConfig, observer: &Animal, o: &Animal) -> Option<u8> {
    let (bf, of) = (observer.founder?, o.founder?);
    if bf == of {
        return Some(class::KIN);
    }
    let (hp, pp) = (config.founder(bf), config.founder(of));
    if hp.active_hunter().is_some_and(|h| h.hunts(of) && h.worth_hunting(pp.size(pp.core.body_max), hp.size(hp.core.body_max))) {
        return Some(class::PREY);
    }
    if config.founder(of).active_hunter().is_some_and(|h| h.hunts(bf)) {
        return Some(class::THREAT);
    }
    None
}

/// **Whether body `other` is a threat to `observer`** by the record's own relation ([`class_of`]:
/// `other`'s lineage hunts `observer`'s), whatever `other` is doing (ORDERS HUNT-DANGER: a
/// colonist weighing a hunt on it).
pub fn threat_to(config: &FaunaConfig, observer: &Animal, other: &Animal) -> bool {
    class_of(config, observer, other) == Some(class::THREAT)
}

/// The occupancy the core's ray is marched under: terrain (and the world's edges and free
/// water) only — no body or stand blocks it.
pub(crate) struct TerrainOnly;

impl crate::senses::CellOccupancy for TerrainOnly {
    fn any(&self, _cell: usize) -> bool {
        false
    }
    fn other_body(&self, _cell: usize, _observer_id: u64) -> bool {
        false
    }
    fn environment(&self, _cell: usize) -> Option<crate::senses::Fine> {
        None
    }
    fn pool_top(&self, _cell: usize) -> Option<f64> {
        None
    }
}

/// A body's base height, metres: its pose's off the ground, its sensing layer's top on it.
pub(crate) fn base_m(o: &Animal, v: f64) -> f64 {
    if o.mobility.mode != crate::MobilityMode::Ground && o.pose.y_m.is_finite() {
        o.pose.y_m
    } else {
        crate::surface_m(o.sense_layer(v), v)
    }
}

/// Hearing's emission ([`crate::PerceptionConfig`]): `speed^a × length^b`.
pub(crate) fn emission(config: &FaunaConfig, o: &Animal) -> f64 {
    let pc = &config.perception;
    let speed = if o.speed_m_s.is_finite() { o.speed_m_s.max(0.0) } else { 0.0 };
    if !(speed > 0.0) {
        return 0.0;
    }
    let length = crate::body_of(config, o).map_or(0.0, |g| g.length_m);
    speed.powf(pc.hearing_speed_exp) * length.max(0.0).powf(pc.hearing_size_exp)
}

/// One pair's cost readout.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Cost {
    pub pairs: u64,
    pub cells: u64,
}

/// **The pairwise senses for one pair** (module note): which of `b`'s senses (`table`, at
/// this light, its sight ranges times `sight_scale` — S2's head-down blind window) detect
/// `o` (its emission times `noise` — S2's loud run), sharing one terrain ray; `None` when
/// none does (no ray is marched when no sense could reach it).
#[allow(clippy::too_many_arguments)]
pub(crate) fn sense_pair(
    config: &FaunaConfig,
    view: &VoxelView<'_>,
    table: &SenseTable,
    day: bool,
    b: &Animal,
    o: &Animal,
    class: u8,
    tick: u64,
    cost: &mut Cost,
    sight_scale: f64,
    noise: f64,
) -> Option<Track> {
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (geometry, og) = (crate::body_of(config, b)?, crate::body_of(config, o)?);
    let origin = crate::senses::cone_origin(view, &b.pose, b.sense_layer(v), &geometry);
    let base = base_m(o, v);
    let mid = base + 0.5 * og.height_m;
    let (dx, dz) = ring.delta((b.pose.x, b.pose.z), (o.pose.x, o.pose.z));
    let ey = mid - origin.1;
    let dh = (dx * dx + dz * dz).sqrt();
    let d3 = (dh * dh + ey * ey).sqrt();
    let pc = &config.perception;
    let moving = crate::moved_recently(&config.predation, o);
    // What could reach it before the ray.
    let (fx, fz) = b.pose.forward();
    let cos = if dh > 0.0 { (dx * fx + dz * fz) / dh } else { 1.0 };
    let in_field = dh <= 0.0 || cos >= table.sight_half_angle_deg.to_radians().cos() - 1e-12;
    let range = table.sight_range_m(day) * if moving { 1.0 } else { table.sight_still_fraction.max(0.0) } * sight_scale.max(0.0);
    let may_see = range > 0.0 && d3 <= range && in_field;
    let e = emission(config, o) * noise.max(0.0);
    let may_hear = table.hearing_m > 0.0 && d3 <= table.hearing_m && e > 0.0;
    let grounded = o.mobility.mode == crate::MobilityMode::Ground && o.attached.is_none();
    let may_feel = table.tremor_m > 0.0 && d3 <= table.tremor_m && grounded && o.speed_m_s > 0.0;
    if !(may_see || may_hear || may_feel) {
        return None;
    }
    // The one ray.
    cost.pairs += 1;
    let blocked = if d3 > 0.0 {
        let dir = (dx / d3, ey / d3, dz / d3);
        let hit = crate::senses::ray_first_hit(view, &TerrainOnly, b.id, origin, dir, d3).map(|(h, _)| h);
        let walked = hit.unwrap_or(d3).min(d3);
        cost.cells += ((dx.abs() + ey.abs() + dz.abs()) * walked / d3 / v).ceil() as u64 + 1;
        hit.is_some_and(|h| h < d3 - v)
    } else {
        false
    };
    let through = if blocked { pc.occlusion.max(0.0) } else { 1.0 };
    let mut modes = 0u8;
    if may_see && !blocked {
        modes |= SIGHT;
    }
    let loud = if may_hear { e / d3.max(pc.hearing_near_m.max(1e-9)) * through } else { 0.0 };
    if may_hear && loud > 0.0 && loud >= table.hearing_min {
        modes |= HEARING;
    }
    let felt = if may_feel { crate::tremor_of(o, d3, config.predation.tremor_near_m) * through } else { 0.0 };
    if may_feel && felt > 0.0 && felt >= table.tremor_min {
        modes |= TREMOR;
    }
    if modes == 0 {
        return None;
    }
    let lift_m = if grounded {
        0.0
    } else {
        crate::flight::support_below(view, o.pose.x, o.pose.z, base)
            .map_or(0.0, |s| (base - crate::surface_m(s.y, v)).max(0.0))
    };
    let heading = b.pose.heading_rad;
    let bearing = {
        let d = (dx.atan2(dz) - heading).rem_euclid(std::f64::consts::TAU);
        if d > std::f64::consts::PI { d - std::f64::consts::TAU } else { d }
    };
    Some(Track {
        known: true,
        id: o.id,
        lineage: o.founder.map_or(u8::MAX, |f| f.index() as u8),
        class,
        modes,
        x: o.pose.x,
        z: o.pose.z,
        y_m: base,
        site: (o.site.x, o.site.y, o.site.z),
        lift_m,
        grounded: grounded && o.mobility.climb.is_none(),
        climbing: o.mobility.climb.is_some(),
        moving,
        d_m: d3,
        bearing,
        elevation: if dh > 0.0 || ey != 0.0 { ey.atan2(dh) } else { 0.0 },
        loud,
        felt,
        size_m: og.length_m,
        tick,
        heading: o.pose.heading_rad,
        posture: if modes & SIGHT != 0 { posture_of(config, o) } else { posture::ACTIVE },
        lame: modes & SIGHT != 0 && o.wound >= pc.lame_wound,
        stance: if modes & SIGHT != 0 { stance_of(o) } else { stance::NONE },
    })
}

/// Whether the world's light is day for sight: the clock off, or daylight at the day line
/// or above.
pub(crate) fn is_day(config: &FaunaConfig, clock_on: bool, daylight: f64) -> bool {
    !clock_on || daylight >= config.life.day_line
}

/// Bodies binned by `(x, z)` on the ring ([`crate::PerceptionConfig::bin_m`]).
struct Bins {
    wrap_z: bool,
    nx: usize,
    nz: usize,
    bin: f64,
    cells: Vec<Vec<u32>>,
}

impl Bins {
    fn build(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Bins {
        let fauna = &fauna.see();
        let v = view.config.voxel_m;
        let ring = view.config.wrap_m();
        let depth = f64::from(view.config.depth) * v;
        let bin = if fauna.config.perception.bin_m.is_finite() && fauna.config.perception.bin_m > 0.0 {
            fauna.config.perception.bin_m.max(v)
        } else {
            ring.x_m.max(depth)
        };
        let nx = ((ring.x_m / bin).ceil() as usize).max(1);
        let nz = ((depth / bin).ceil() as usize).max(1);
        let mut cells = vec![Vec::new(); nx * nz];
        for (k, a) in fauna.animals.iter().enumerate() {
            if a.attached.is_some() {
                continue;
            }
            let (ix, iz) = Bins::cell(a.pose.x, a.pose.z, bin, nx, nz);
            cells[iz * nx + ix].push(k as u32);
        }
        Bins { wrap_z: view.config.topology.wraps_z(), nx, nz, bin, cells }
    }

    fn cell(x: f64, z: f64, bin: f64, nx: usize, nz: usize) -> (usize, usize) {
        let ix = ((x / bin).floor() as i64).rem_euclid(nx as i64) as usize;
        let iz = ((z / bin).floor().max(0.0) as usize).min(nz - 1);
        (ix, iz)
    }

    /// Every body index in the bins within `reach` of `(x, z)`, each once.
    fn around(&self, x: f64, z: f64, reach: f64, out: &mut Vec<u32>) {
        out.clear();
        let r = (reach / self.bin).ceil() as i64 + 1;
        let (cx, cz) = Bins::cell(x, z, self.bin, self.nx, self.nz);
        let span_x = (2 * r + 1).min(self.nx as i64);
        let x0 = cx as i64 - if span_x == self.nx as i64 { cx as i64 } else { r };
        for ox in 0..span_x {
            let ix = (x0 + ox).rem_euclid(self.nx as i64) as usize;
            let rows = cubarium_voxel::Wrap { width: self.nx as u32, depth: self.nz as u32, wrap_z: self.wrap_z }.z_span(cz as u32, r as u32);
            for iz in rows.iter().map(|z| z as usize) {
                out.extend_from_slice(&self.cells[iz * self.nx + ix]);
            }
        }
    }
}

/// **One remote sensing** of the body at `i` (live), from scratch: its candidates, one ray
/// each, its tracks nearest first.
fn sense_one(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, bins: &Bins, day: bool, i: usize, cost: &mut Cost, scratch: &mut Vec<u32>) -> Vec<Track> {
    let fauna = &fauna.see();
    let b = &fauna.animals[i];
    let Some(f) = b.founder else { return Vec::new() };
    // RHYTHMS-CADENCE: a body that has stood still senses farther (`SenseTable::still_gain`).
    let mut table = fauna.config.founder(f).senses.sensing(b.still_ticks);
    // CALLS-REST: in light rest it senses at its `rest.rest_sense` share.
    if crate::sleep::light_rest(b) {
        table = table.resting(fauna.config.founder(f).rest.rest_sense);
    }
    let reach = table.reach_m(day);
    if !(reach > 0.0) {
        return Vec::new();
    }
    let _v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    bins.around(b.pose.x, b.pose.z, reach, scratch);
    let mut cand: Vec<(f64, u64, usize, u8)> = Vec::new();
    for &k in scratch.iter() {
        let o = &fauna.animals[k as usize];
        if o.id == b.id {
            continue;
        }
        let Some(c) = class_of(&fauna.config, b, o) else { continue };
        let (dx, dz) = ring.delta((b.pose.x, b.pose.z), (o.pose.x, o.pose.z));
        let dh = (dx * dx + dz * dz).sqrt();
        if dh > reach {
            continue;
        }
        cand.push((dh, o.id, k as usize, c));
    }
    cand.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    let cap = fauna.config.perception.max_candidates as usize;
    let kin_cap = table.kin_tracks as usize;
    let mut weighed = 0usize;
    let mut kin = 0usize;
    let mut out: Vec<Track> = Vec::new();
    // S2: head down between scans, it sees a fraction of its range.
    let now = fauna.tick;
    let sight_scale = if fauna.side.percepts().get(&b.id).is_some_and(|p| p.vigil.head_down(now)) { table.feeding_sight_fraction } else { 1.0 };
    // SP-FOLLOW: a dependent young weighs its mother over its kin cap
    // ([`crate::nurse::weighs_as_mother`]); `None` when it has none to weigh, or once weighed.
    let mut mother = crate::mother_body(b).filter(|&m| crate::nurse::weighs_as_mother(fauna, i, m) && cand.iter().any(|c| c.1 == m));
    // BONDS stage 1: the kin it weighs, its strongest bonds in range first (`kin_bonded_share`).
    let kin_chosen = bonded_kin(fauna, b, &table, &cand, mother);
    for &(_, oid, k, c) in &cand {
        if c == class::KIN && mother == Some(oid) {
            mother = None;
        } else if c == class::KIN {
            if kin >= kin_cap || kin_chosen.as_ref().is_some_and(|ch| !ch.contains(&oid)) {
                continue;
            }
            kin += 1;
        } else {
            if weighed >= cap {
                continue;
            }
            weighed += 1;
        }
        let o = &fauna.animals[k];
        let noise = run_noise(fauna, o, now);
        if let Some(t) = sense_pair(&fauna.config, view, &table, day, b, o, c, now, cost, sight_scale, noise) {
            out.push(t);
        }
        if weighed >= cap && kin >= kin_cap && mother.is_none() {
            break;
        }
    }
    out.sort_by(|p, q| p.d_m.total_cmp(&q.d_m).then(p.id.cmp(&q.id)));
    out
}

/// **The kin body `b` weighs** this sensing (BONDS stage 1, `kin_bonded_share`): `None` for a
/// lineage with no social table or no share (nearest first, as before). Else the ids chosen:
/// first up to `ceil(share × kin_tracks)` of the kin candidates it holds a live bond to, its
/// dependent young first, then the strongest (the lower id on a tie); then the nearest of
/// the rest up to `kin_tracks`. `mother` (weighed over the cap) is left out.
fn bonded_kin(fauna: &crate::live::See<'_>, b: &Animal, table: &crate::SenseTable, cand: &[(f64, u64, usize, u8)], mother: Option<u64>) -> Option<Vec<u64>> {
    if !(table.kin_bonded_share > 0.0) {
        return None;
    }
    let r = crate::bonds::Rules::of_body(&fauna.config, b)?;
    let cap = table.kin_tracks as usize;
    let keep = ((table.kin_bonded_share.min(1.0) * cap as f64).ceil() as usize).min(cap);
    let kin: Vec<u64> = cand.iter().filter(|c| c.3 == class::KIN && Some(c.1) != mother).map(|c| c.1).collect();
    let now = fauna.tick;
    let mut chosen: Vec<u64> = Vec::with_capacity(cap);
    if let Some(t) = fauna.side.bonds().get(&b.id) {
        let mut ranked: Vec<(bool, f64, u64)> = kin
            .iter()
            .filter_map(|&o| {
                let s = t.get(o, now, &r)?;
                Some((!(s.kind == crate::bonds::BondKind::Young && s.dependent_care(now)), s.read(now, &r), o))
            })
            .collect();
        ranked.sort_by(|x, y| x.0.cmp(&y.0).then(y.1.total_cmp(&x.1)).then(x.2.cmp(&y.2)));
        chosen.extend(ranked.iter().take(keep).map(|x| x.2));
    }
    for o in kin {
        if chosen.len() >= cap {
            break;
        }
        if !chosen.contains(&o) {
            chosen.push(o);
        }
    }
    Some(chosen)
}

/// A body's emission factor (S2): its lineage's [`crate::Vigilance::run_noise`] while it runs
/// (flees or bolts), else 1.
pub(crate) fn run_noise(fauna: &(impl crate::live::AsSee + ?Sized), o: &Animal, now: u64) -> f64 {
    let fauna = &fauna.see();
    let running = fauna.side.percepts().get(&o.id).is_some_and(|p| p.vigil.running(now));
    match o.founder {
        Some(f) if running => fauna.config.founder(f).vigilance.run_noise,
        _ => 1.0,
    }
}

/// Whether terrain leaves the straight line from `from` to `to` (metres) open (S2's still
/// fruit seen across the ground): the core's one-ray rule.
pub(crate) fn line_clear(view: &VoxelView<'_>, id: u64, from: (f64, f64, f64), to: (f64, f64, f64)) -> bool {
    let ring = view.config.wrap_m();
    let (dx, dz) = ring.delta((from.0, from.2), (to.0, to.2));
    let dy = to.1 - from.1;
    let d = (dx * dx + dy * dy + dz * dz).sqrt();
    if !(d > 0.0) {
        return true;
    }
    let dir = (dx / d, dy / d, dz / d);
    crate::senses::ray_first_hit(view, &TerrainOnly, id, from, dir, d).is_none_or(|(h, _)| h >= d - view.config.voxel_m)
}

/// Fold a sensing's tracks into a record: the tracks, the best per class (kept when this
/// sensing has none of a class), the focus's last-known point; and the funnel's newly
/// sensed prey (a prey not in the record's previous tracks).
fn fold<L: crate::own::Rules + ?Sized>(fauna: &mut L, id: u64, founder: Founder, tracks: &[Track], classes: Option<&[u8]>) {
    let tick = fauna.layer().tick;
    let window = funnel_window(&fauna.layer().config);
    let p = fauna.percept_mut(id);
    // A class not refreshed keeps its tracks.
    let mut all: Vec<Track> = match classes {
        Some(cs) => p.tracks().iter().filter(|t| !cs.contains(&t.class)).copied().collect(),
        None => Vec::new(),
    };
    all.extend_from_slice(tracks);
    p.set_tracks(&all);
    p.tick = tick;
    for c in 0..class::COUNT {
        if let Some(t) = tracks.iter().filter(|t| usize::from(t.class) == c).min_by(|a, b| a.d_m.total_cmp(&b.d_m)) {
            p.best[c] = *t;
        }
    }
    if let Some(t) = tracks.iter().find(|t| t.id == p.focus.id) {
        p.focus = *t;
    }
    let mut new: Vec<usize> = Vec::new();
    for t in tracks.iter().filter(|t| t.class == class::PREY) {
        if p.first(SENSED, t.id, tick, window) && usize::from(t.lineage) < Founder::COUNT {
            new.push(usize::from(t.lineage));
        }
    }
    if !new.is_empty() {
        fauna.defer(move |f| {
            for prey in new {
                f.ledger_mut().funnel[founder.index()][prey][SENSED] += 1;
            }
        });
    }
}

/// **The core's remote pass** for the tick (module note): every awake or lightly resting,
/// free body of a live lineage whose id falls on this tick of the stagger senses; records are written in
/// body order. (The records of the dead go at the barrier, with their entities: ECS-S7a.)
pub(crate) fn sense_pass(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, clock_on: bool, daylight: f64, threads: usize) {
    #[cfg(feature = "profile")]
    let _timer = cubarium_voxel::profile::start(cubarium_voxel::profile::Phase::FaunaRemote);
    let stagger = fauna.config.perception.stagger_ticks();
    let tick = fauna.tick;
    let sensing: Vec<usize> = fauna
        .animals
        .iter()
        .enumerate()
        .filter(|(_, a)| {
            a.founder.is_some_and(|f| fauna.config.founder(f).senses.live)
                && (a.state != crate::State::Asleep || crate::sleep::light_rest(a))
                && a.attached.is_none()
                && a.id % stagger == tick % stagger
        })
        .map(|(i, _)| i)
        .collect();
    if sensing.is_empty() {
        return;
    }
    let day = is_day(&fauna.config, clock_on, daylight);
    let bins = Bins::build(fauna, view);
    let dt_s = stagger as f64 * DT;
    type Sensed = (usize, Vec<Track>, Cost, Option<crate::odour::Odour>);
    let results: Vec<Sensed> = {
        let fz = crate::live::AsSee::see(fauna);
        let fauna = &fz;
        let bins = &bins;
        let one = move |i: usize| {
            let mut cost = Cost::default();
            let mut scratch = Vec::new();
            let t = sense_one(fauna, view, bins, day, i, &mut cost, &mut scratch);
            // BONDS-ODOUR: asleep beside sleeping kin, its odour moves (read from the frozen
            // view here; written to its own body in the fold).
            let odour = crate::odour::slept(fauna, &fauna.animals[i], &t, dt_s);
            (i, t, cost, odour)
        };
        let ranges = crate::par::ranges(sensing.len(), threads.max(1) * 2, 4);
        if ranges.len() <= 1 {
            sensing.iter().map(|&i| one(i)).collect()
        } else {
            let sensing = &sensing;
            let jobs: Vec<crate::par::Job<'_, Vec<Sensed>>> = ranges
                .into_iter()
                .map(|r| -> crate::par::Job<'_, Vec<Sensed>> {
                    Box::new(move || sensing[r].iter().map(|&i| one(i)).collect())
                })
                .collect();
            crate::par::run(threads, jobs).into_iter().flatten().collect()
        }
    };
    for (i, tracks, cost, odour) in results {
        let (id, founder) = (fauna.animals[i].id, fauna.animals[i].founder.expect("a live lineage"));
        fold(fauna, id, founder, &tracks, None);
        if let Some(o) = odour {
            fauna.side.odour.insert(id, o);
        }
        // BONDS stage 1: time together grows its bonds; it reads and lays the marks where it stands.
        social_sense(fauna, i, view, &tracks);
        // CALLS-REST step 2: the sensed calls (the frondgrazer's bolt alarm) are heard here.
        crate::calls::sense_alarms(fauna, id, founder);
        let l = fauna.ledger_mut();
        l.percept_sensings += 1;
        l.percept_pairs += cost.pairs;
        l.percept_ray_cells += cost.cells;
    }
}

/// Whether bodies `a` and `b` are in a contest with each other (a meeting either holds
/// against the other, past carrying on): not calm time together.
fn contesting(fauna: &crate::live::Cx<'_>, a: u64, b: u64) -> bool {
    let c = |x: u64, y: u64| fauna.side.hounds.get(&x).is_some_and(|h| h.meet.contests(y));
    c(a, b) || c(b, a)
}

/// Whether body `a` is calm for its bonds (BONDS stage 1): its flight is not running and it
/// is in no emergency.
fn calm(fauna: &crate::live::Cx<'_>, a: &Animal, now: u64) -> bool {
    !a.emergency && !fauna.side.percepts.get(&a.id).is_some_and(|p| p.vigil.running(now))
}

/// **A sensing's bonds and marks** (BONDS stage 1, the bond plan §2), for body `i` of a
/// lineage with a social table, in the sense pass's serial fold (body order):
/// - **Bond growth**: every kin track of this sensing within `bond_near_m`, both calm (no
///   flight running, no emergency), adds the sensing's interval as time together to its own
///   slot ([`crate::bonds::Bonds::grow`]), at `together_rest_weight` when both rest (asleep)
///   or both are in a feeding bout. Its own table only.
/// - **Reading the ground**: its own mark cell classed by its pack odour (the overlap rule,
///   [`crate::marks::MarkField::classify`]) into [`Percept::ground`].
/// - **Laying** (a grown body holding a den and a living mate, awake; Wrysk 2026-12-06: as in
///   wolves, the breeding pair marks): on ground that is not foreign it lays a mark of its
///   whole odour in its cell when its pack's mark there is older than `mark_refresh` or
///   missing (any marking packmate refreshes it), and at once over a fresh mark of another
///   pack (over-marking). It never marks foreign ground (fresh marks of other packs and none
///   of its own). A grown hound with no mate lays nothing and still reads its pack's marks
///   as its own. The shared field, written here in body order.
fn social_sense(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, tracks: &[Track]) {
    let a = fauna.animals[i];
    let Some(r) = crate::bonds::Rules::of_body(&fauna.config, &a) else { return };
    let now = fauna.tick;
    let s = r.social;
    // Bond growth.
    if let Some(fa) = crate::bonds::familiar_after_s(&fauna.config, &a) {
        let dt_s = fauna.config.perception.stagger_ticks() as f64 * DT;
        let me_calm = calm(fauna, &a, now);
        let near: Vec<(u64, f64)> = if me_calm {
            tracks
                .iter()
                .filter(|t| t.class == class::KIN && t.d_m <= s.bond_near_m)
                .filter_map(|t| {
                    let o = fauna.animals.binary_search_by_key(&t.id, |b| b.id).ok().map(|k| fauna.animals[k])?;
                    if !calm(fauna, &o, now) || contesting(fauna, a.id, o.id) {
                        return None;
                    }
                    let resting = a.state == crate::State::Asleep && o.state == crate::State::Asleep;
                    let eating = a.bout.is_some() && o.bout.is_some();
                    Some((o.id, if resting || eating { s.together_rest_weight } else { 1.0 }))
                })
                .collect()
        } else {
            Vec::new()
        };
        if !near.is_empty() {
            let t = fauna.side.bonds.entry(a.id).or_default();
            for (o, w) in near {
                t.grow(o, now, &r, dt_s, w, fa);
            }
        }
    }
    // The ground it stands on.
    let width_m = f64::from(view.config.width) * view.config.voxel_m;
    let cell = crate::marks::MarkCell::at(a.pose.x, a.pose.z, width_m, s.mark_cell_m);
    let odour = fauna.side.odour.get(&a.id).copied();
    let ground = fauna.marks.classify(&r, cell, now, odour.as_ref());
    crate::own::Rules::percept_mut(fauna, a.id).ground = ground;
    // Laying: its whole odour (BONDS-ODOUR), by the breeding pair only.
    let den = fauna.side.place_memory.get(&a.id).and_then(|m| m.den);
    let Some(odour) = odour else { return };
    if den.is_none() || a.state == crate::State::Asleep || crate::social::dependent(&fauna.config, &a) || ground.is_foreign() {
        return;
    }
    if crate::bonded::living_mate(fauna, a.id).is_none() {
        return;
    }
    let refresh = (s.mark_refresh_days * r.day_s / DT) as u64;
    let stale = fauna.marks.laid_by(&r, cell, &odour).is_none_or(|t| now.saturating_sub(t) >= refresh);
    let intruder = ground.foreign > 0.0;
    if stale || intruder {
        fauna.marks.lay(&r, cell, &odour, now);
        fauna.ledger_mut().marks_laid += 1;
    }
}

/// [`sense_pass`] between ticks (tests): the remote pass over the owner's bodies, in a lane.
#[cfg(test)]
pub(crate) fn sense_pass_on(fauna: &mut crate::Fauna, view: &VoxelView<'_>, clock_on: bool, daylight: f64, threads: usize) {
    fauna.lane(|cx| sense_pass(cx, view, clock_on, daylight, threads));
}

/// **The carcass scan** of body `a` where it stands now: the edible dead bodies within
/// `hunt.carcass_scan_m` (a juvenile lanternjaw's shortened), not its own lineage's dead it
/// leaves, the nearest [`MAX_CARCASSES`], in id order (the meal step chooses by route or by
/// distance with its own tie-break). [`refresh`] writes it into the record; BONDS-GORGE-INDEP:
/// [`crate::pack::tactics::meal_known`] reads it for an awake hound deciding whether to sleep
/// (it looks before it sleeps).
pub(crate) fn carcass_scan(config: &FaunaConfig, remains: &[crate::remains::Remains], a: &Animal, view: &VoxelView<'_>) -> Vec<u64> {
    let Some(founder) = a.founder else { return Vec::new() };
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let scan = config.hunt.carcass_scan_m.max(0.0) * config.lanternjaw_juvenile_factor(founder, a.body, config.hatchling_carcass_range_fraction);
    // BONDS stage 1: its own lineage's dead, where it leaves them, are no carcass it knows.
    let left = config.founder(founder).dead_left(founder);
    let mut near: Vec<(f64, u64)> = remains
        .iter()
        .filter(|r| r.edible() && !r.left_by(left))
        .filter_map(|r| {
            let s = r.site;
            let (x, z) = ((f64::from(s.x) + 0.5) * v, (f64::from(s.z) + 0.5) * v);
            let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
            let d = (dx * dx + dz * dz).sqrt();
            (d <= scan).then_some((d, r.id))
        })
        .collect();
    near.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
    near.truncate(MAX_CARCASSES);
    near.sort_by_key(|p| p.1);
    near.into_iter().map(|(_, id)| id).collect()
}

/// What a reflex is about to read of its record ([`refresh`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Want {
    pub threats: bool,
    pub prey: bool,
    pub tremor: bool,
    pub scent: bool,
    pub carcasses: bool,
}

/// **The tick-rate parts and the interim rules** (module note) of the body at `i`, before a
/// reflex reads its record: for a live lineage the tremor and scent readings and the
/// carcasses; for any other the parts `want` asks for, by the rules its reflexes ran on
/// before the senses pass.
pub(crate) fn refresh<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    occupancy: Option<crate::senses::Occ<'_>>,
    want: Want,
) {
    let a = fauna.animal(i);
    let Some(founder) = a.founder else { return };
    let table = fauna.layer().core().config.founder(founder).senses;
    if want.carcasses {
        let near = carcass_scan(&fauna.layer().core().config, &fauna.layer().core().remains, &a, view);
        let p = fauna.percept_mut(a.id);
        p.n_carcasses = near.len() as u8;
        for (k, id) in near.into_iter().enumerate() {
            p.carcasses[k] = id;
        }
    }
    if table.live {
        if want.tremor || want.prey || want.threats {
            let t = tremor_reading(&fauna.layer(), view, &a, &table);
            fauna.percept_mut(a.id).tremor = t;
        }
        if want.scent || want.prey {
            let s = fauna.layer().scent.read(view, &a);
            fauna.percept_mut(a.id).scent = s;
        }
        return;
    }
    if want.tremor {
        let t = fauna.layer().tremor(view, a.id);
        fauna.percept_mut(a.id).tremor = t;
    }
    if want.threats {
        let t = interim_threat(&fauna.layer(), view, &a, occupancy);
        fold(fauna, a.id, founder, t.as_slice(), Some(&[class::THREAT]));
    }
    if want.prey {
        let t = interim_prey(&fauna.layer(), view, &a, occupancy);
        fold(fauna, a.id, founder, &t, Some(&[class::PREY]));
    }
}

/// The live tremor reading: footfall `mass × speed / d²` of every moving body on the ground
/// within its `tremor_m`, split left and right of its heading (no ray: refreshed when
/// requested at controller samples).
pub(crate) fn tremor_reading(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, table: &SenseTable) -> [f64; 2] {
    let fauna = &fauna.see();
    let mut out = [0.0, 0.0];
    if !(table.tremor_m > 0.0) {
        return out;
    }
    let ring = view.config.wrap_m();
    let (fx, fz) = a.pose.forward();
    let (rx, rz) = (fz, -fx);
    let near = fauna.config.predation.tremor_near_m;
    for o in &fauna.animals {
        if o.id == a.id || !(o.speed_m_s > 0.0) || o.mobility.mode != crate::MobilityMode::Ground || o.attached.is_some() {
            continue;
        }
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
        let d = (dx * dx + dz * dz).sqrt();
        if d > table.tremor_m {
            continue;
        }
        let t = crate::tremor_of(o, d, near);
        let side = dx * rx + dz * rz;
        if side > 0.0 {
            out[1] += t;
        } else if side < 0.0 {
            out[0] += t;
        } else {
            out[0] += 0.5 * t;
            out[1] += 0.5 * t;
        }
    }
    out
}

/// A track of `o` by the interim rules: position now, 2D distance in `d_m`.
fn interim_track(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, o: &Animal, class: u8, modes: u8, felt: f64) -> Track {
    let fauna = &fauna.see();
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
    let bearing = {
        let d = (dx.atan2(dz) - a.pose.heading_rad).rem_euclid(std::f64::consts::TAU);
        if d > std::f64::consts::PI { d - std::f64::consts::TAU } else { d }
    };
    Track {
        known: true,
        id: o.id,
        lineage: o.founder.map_or(u8::MAX, |f| f.index() as u8),
        class,
        modes,
        x: o.pose.x,
        z: o.pose.z,
        y_m: base_m(o, v),
        site: (o.site.x, o.site.y, o.site.z),
        lift_m: 0.0,
        grounded: o.mobility.mode == crate::MobilityMode::Ground && o.mobility.climb.is_none(),
        climbing: o.mobility.climb.is_some(),
        moving: crate::moved_recently(&fauna.config.predation, o),
        d_m: (dx * dx + dz * dz).sqrt(),
        bearing,
        elevation: 0.0,
        loud: 0.0,
        felt,
        size_m: crate::body_of(&fauna.config, o).map_or(0.0, |g| g.length_m),
        tick: fauna.tick,
        heading: o.pose.heading_rad,
        posture: if modes & SIGHT != 0 { posture_of(&fauna.config, o) } else { posture::ACTIVE },
        lame: modes & SIGHT != 0 && o.wound >= fauna.config.perception.lame_wound,
        stance: if modes & SIGHT != 0 { stance_of(o) } else { stance::NONE },
    }
}

/// The flee rule's threat (predation §2.7), unchanged: the nearest body within
/// `flee_sight_m` that is a threat by [`crate::kind_of`], ahead of it, on a ray of the
/// predation occupancy that meets the body.
fn interim_threat(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, occupancy: Option<crate::senses::Occ<'_>>) -> Option<Track> {
    let fauna = &fauna.see();
    let occupancy = occupancy?;
    let config = &fauna.config;
    let geometry = crate::body_of(config, a)?;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let origin = crate::senses::cone_origin(view, &a.pose, a.sense_layer(v), &geometry);
    let (fx, fz) = a.pose.forward();
    let mut nearest: Option<(f64, usize)> = None;
    for (k, o) in fauna.animals.iter().enumerate() {
        if o.id == a.id {
            continue;
        }
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
        let d = (dx * dx + dz * dz).sqrt();
        if d > config.predation.flee_sight_m || nearest.is_some_and(|(n, _)| d >= n) {
            continue;
        }
        if crate::kind_of(config, a, o, d) != crate::BodyKind::Threat {
            continue;
        }
        if dx * fx + dz * fz < 0.0 {
            continue;
        }
        let Some(og) = crate::body_of(config, o) else { continue };
        let ty = crate::surface_m(o.sense_layer(v), v) + 0.5 * og.height_m;
        let (ex, ey, ez) = (dx, ty - origin.1, dz);
        let dist = (ex * ex + ey * ey + ez * ez).sqrt();
        if !(dist > 0.0) {
            continue;
        }
        let dir = (ex / dist, ey / dist, ez / dist);
        let seen = matches!(
            crate::senses::ray_first_hit(view, &occupancy, a.id, origin, dir, dist + og.width_m),
            Some((hit, crate::senses::Fine::Body)) if hit >= dist - og.width_m - v
        );
        if seen {
            nearest = Some((d, k));
        }
    }
    let (_, k) = nearest?;
    Some(interim_track(fauna, view, a, &fauna.animals[k], class::THREAT, SIGHT, 0.0))
}

/// Whether the hunter at `a` sees `o` by the patrol's rule: ahead of it and not hidden, by
/// the flee rule's ray against the predation occupancy (every body seen without one).
fn interim_sees(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, occupancy: Option<crate::senses::Occ<'_>>, a: &Animal, o: &Animal, (dx, dz): (f64, f64)) -> bool {
    let fauna = &fauna.see();
    let (fx, fz) = a.pose.forward();
    if dx * fx + dz * fz < 0.0 {
        return false;
    }
    let Some(occupancy) = occupancy else {
        return true;
    };
    let config = &fauna.config;
    let (Some(geometry), Some(og)) = (crate::body_of(config, a), crate::body_of(config, o)) else {
        return false;
    };
    let v = view.config.voxel_m;
    let origin = crate::senses::cone_origin(view, &a.pose, a.sense_layer(v), &geometry);
    let ty = base_m(o, v) + 0.5 * og.height_m;
    let (ex, ey, ez) = (dx, ty - origin.1, dz);
    let dist = (ex * ex + ey * ey + ez * ez).sqrt();
    if !(dist > 0.0) {
        return true;
    }
    let dir = (ex / dist, ey / dist, ez / dist);
    matches!(
        crate::senses::ray_first_hit(view, &occupancy, a.id, origin, dir, dist + og.width_m),
        Some((hit, crate::senses::Fine::Body)) if hit >= dist - og.width_m - v
    )
}

/// The patrol's prey (the detritus web D2), unchanged: every body it takes
/// ([`crate::is_prey_of`]) within `max(hunt.sight_m, tremor_radius_m)` that it sees within
/// `hunt.sight_m` or whose tremor reaches it within `tremor_radius_m`; in body order.
fn interim_prey(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &Animal, occupancy: Option<crate::senses::Occ<'_>>) -> Vec<Track> {
    let fauna = &fauna.see();
    let cfg = fauna.config.hunt;
    let pc = fauna.config.predation;
    let ring = view.config.wrap_m();
    let reach = cfg.sight_m.max(pc.tremor_radius_m);
    let mut out: Vec<(f64, Track)> = Vec::new();
    for o in &fauna.animals {
        if o.id == a.id || !crate::is_prey_of(&fauna.config, a, o) {
            continue;
        }
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
        let d = (dx * dx + dz * dz).sqrt();
        if d > reach {
            continue;
        }
        let felt = if d <= pc.tremor_radius_m { crate::tremor_of(o, d, pc.tremor_near_m) } else { 0.0 };
        let seen = d <= cfg.sight_m && interim_sees(fauna, view, occupancy, a, o, (dx, dz));
        if !(seen || felt > 0.0) {
            continue;
        }
        let modes = if seen { SIGHT } else { 0 } | if felt > 0.0 { TREMOR } else { 0 };
        out.push((d, interim_track(fauna, view, a, o, class::PREY, modes, felt)));
    }
    if out.len() > MAX_TRACKS {
        out.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.id.cmp(&q.1.id)));
        out.truncate(MAX_TRACKS);
        out.sort_by_key(|p| p.1.id);
    }
    out.into_iter().map(|(_, t)| t).collect()
}

/// **The funnel's approached stage**: hunter `a` sets out after prey `prey` (a pack target,
/// a draw, a patrol's engage); counted once per episode ([`Percept::first`]).
///
/// On either base ([`crate::own::Rules`], FAUNA-MAPS stage 1): the hunter's own record is its
/// write, the funnel's count a claim.
pub(crate) fn approach<L: crate::own::Rules + ?Sized>(fauna: &mut L, hunter: u64, prey: u64) {
    let (hf, pf, now, window) = {
        let layer = fauna.layer();
        let Some(hf) = layer.animal_by_id(hunter).and_then(|a| a.founder) else { return };
        let Some(pf) = layer.animal_by_id(prey).and_then(|a| a.founder) else { return };
        (hf, pf, layer.tick, funnel_window(&layer.config))
    };
    if fauna.percept_mut(hunter).first(APPROACHED, prey, now, window) {
        fauna.defer(move |f| f.ledger_mut().funnel[hf.index()][pf.index()][APPROACHED] += 1);
    }
}

/// The funnel's episode, ticks: the pursuit's memory ([`crate::PerceptionConfig::give_up_s`]).
pub(crate) fn funnel_window(config: &FaunaConfig) -> u64 {
    cubarium_voxel::ticks_at_least_one(config.perception.give_up_s)
}

/// **The funnel's eaten stage**: hunter `hunter` bites the carcass of a `prey` on `face`;
/// counted once per carcass and hunter.
pub(crate) fn eaten(fauna: &mut crate::live::Cx<'_>, hunter: u64, hf: Founder, prey: usize, face: cubarium_voxel_flora::Site) {
    if prey >= Founder::COUNT {
        return;
    }
    let key = (u64::from(face.x) << 42) | (u64::from(face.y) << 21) | u64::from(face.z);
    let (now, window) = (fauna.tick, funnel_window(&fauna.config));
    if fauna.side.percepts.entry(hunter).or_default().first(EATEN, key, now, window) {
        fauna.ledger_mut().funnel[hf.index()][prey][EATEN] += 1;
    }
}

/// Whether hunter `h` (its table `hunter`, current body) could take a sensed body where it
/// was: on the ground, or with its elevated base within the hunter's strike height.
/// A rearing hunter also reaches a body clinging to a wall within that band.
pub fn in_reach(config: &FaunaConfig, h: &Animal, t: &Track) -> bool {
    // A ground prey can be pursued over walkable terrain; the route finds a strike
    // surface at its elevation. An elevated perch needs the vertical reach check.
    if t.grounded {
        return true;
    }
    let (Some(geometry), Some(table)) = (crate::body_of(config, h), h.founder.and_then(|f| config.founder(f).active_hunter())) else {
        return false;
    };
    if t.climbing && table.vertical_reach_m <= 0.0 {
        return false;
    }
    // Compare with this hunter's base, not the terrain directly under the prey: a
    // mesa-top body can stand on terrain while still being above a hunter below.
    t.y_m < h.pose.y_m + table.strike_height_m(&geometry)
}

/// **SCENT-CARRION**: whether lineage `f` follows the carrion channel to a meal — its
/// carrion scent switch on ([`crate::HuntConfig::carrion_scent`]) with the meal rule
/// ([`crate::HuntConfig::meal_first`]), and it is an active hunter that eats carrion and
/// smells ([`crate::SenseTable::smell_min`] above 0). On the shipped tables it holds for the
/// Veilhound, the lanternjaw and the seedporter. Its readers: the Veilhound tactic's carrion
/// trail, and the patrol's patch cue ([`patch_channels`]: the lanternjaw's, and a searching
/// Veilhound's). The seedporter's catch reads no scent, so nothing changes for it.
pub fn follows_carrion(config: &FaunaConfig, f: Founder) -> bool {
    let p = config.founder(f);
    config.hunt.carrion_scent
        && config.hunt.meal_first
        && p.active_hunter().is_some()
        && p.diet.eats(crate::Food::Carrion)
        && p.senses.smell_min > 0.0
}

/// The channels a patrolling hunter of lineage `f` reads in its patch choice
/// ([`crate::HuntConfig::patch_scent_weight`]): its prey's ([`prey_channels`]) and, when it
/// follows carrion ([`follows_carrion`]), the carrion channel.
pub fn patch_channels(config: &FaunaConfig, f: Founder) -> [bool; ScentChannel::COUNT] {
    let mut out = prey_channels(config, f);
    out[ScentChannel::Carrion.index()] = follows_carrion(config, f);
    out
}

/// The levels and gradients of the channels hunter lineage `f` follows for its prey: every
/// channel whose layers are all on its list, and which its own lineage does not lay.
pub fn prey_channels(config: &FaunaConfig, f: Founder) -> [bool; ScentChannel::COUNT] {
    let mut out = [false; ScentChannel::COUNT];
    let Some(h) = config.founder(f).active_hunter() else { return out };
    let own = config.founder(f).senses.scent;
    for ch in ScentChannel::ALL {
        if ch == ScentChannel::Carrion || own == Some(ch) {
            continue;
        }
        let mut layers = Founder::ALL.iter().filter(|&&g| config.founder(g).senses.scent == Some(ch)).peekable();
        out[ch.index()] = layers.peek().is_some() && layers.all(|&g| h.hunts(g));
    }
    out
}
