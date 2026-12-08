//! **SP-NURSE: mothers nurse their young** (Wrysk, 2026-10-11: "sure lets add nursing").
//!
//! A seedporter young eats fruit from birth, but fruit carries a fifth of the nitrogen its
//! tissue needs (mineral 0.01 per organic against `n_tissue` 0.05), so a bite builds at most a
//! fifth of its matter as tissue and the young grows slowly. Real primates solve this with
//! milk: the mother concentrates nitrogen from a large fruit intake into her own tissue and
//! passes it on. Here her **reserve** is that concentrate: mineral-funded organic matter at
//! her body's own density.
//!
//! - **The mother link.** A young born out of a live-bearer's gestation records its mother's
//!   id ([`crate::Animal::mother`]).
//! - **Nursing** ([`nurse`]). While a young is younger than `weaning_age_s` and within
//!   `nurse_radius_m` (3D) of its living mother, she passes reserve to it at up to
//!   `nurse_rate_per_s` × her body, never below `nurse_reserve_floor` × her reserve cap (she
//!   feeds herself first) and never more than the young's reserve room. The young receives
//!   `nurse_efficiency` of it, organic matter, mineral and energy alike; the rest is respired.
//!   The transfer is the Veilhound den's reserve fallback ([`crate::pack::pass_reserve`]), so
//!   there is one conservation path. **Twins share by room**: each tick's milk is split
//!   between her nursing young in proportion to their reserve room, so the emptier one gets
//!   more and neither is fed past its room.
//! - **The follow** ([`mother_pull`]). While dependent, the young's group pull
//!   ([`crate::herding::group_pull`]) targets its mother, when it senses her, instead of the
//!   troop's mean, with the tighter comfort `follow_m` (the leash `leash_m` when that is on)
//!   and the weight `follow_pull`. It reads only the young's own percept record. Real infants
//!   are carried; carrying is a pose, and poses are art, so it is not here.
//! - **The mother as its food source** (SP-FOLLOW, [`mother_goal_own`]). The drift above only
//!   leans a walking turn, so a young feeding, climbing, perched or on a fruit walk was never
//!   drawn (an 8-seed check: about 1–2 % of dependent time in contact). With `leash_m` on, a
//!   dependent young with reserve room (hungry) goes to its mother as it would go to fruit,
//!   over its own foraging, by the fruit walk's route and climb (`step::glider::to_mother`),
//!   so it reaches her up a tree too; in contact it holds still and nurses. A sated young
//!   forages on its own within `leash_m` of her and goes back past it. Fleeing still wins.
//!   STILL-REST: hungry counts only while she has milk to give (her reserve above her floor):
//!   a young beside a mother at her floor forages on its own within the leash, as a sated one.
//! - **Its mother in its senses.** It weighs her on every remote sensing on top of its
//!   lineage's `kin_tracks` (the seedporter weighs one: the nearest of its kind, usually its
//!   twin, so its mother was almost never in its record), and it **remembers** where it last
//!   sensed her for `mother_memory_s` ([`crate::Fauna::mother_seen`], session state), heading
//!   there when she is out of its senses, until it gets there. **In contact it feels her**
//!   (SP-FOLLOW-2): a newborn beside a still, silent mother on a vine, out of its field or
//!   past a terrace step, took the spot where it last sensed her for one she had left, forgot
//!   her within seconds of its birth, and never found her again.
//!
//! **Never scored.** Nursing is no fitness or reward term; the ledger's `nursed_*` lines are
//! readouts only.

use serde::{Deserialize, Serialize};

use cubarium_voxel::weather::EcologyClocks;
use cubarium_voxel::{DT, VoxelView};

use crate::herding::Pull;
use crate::perception::class;
use crate::{FaunaCore, Founder};

/// **A lineage's nursing** (module note): its knobs. Off with `weaning_age_s` 0 or
/// `nurse_rate_per_s` 0.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Nursing {
    /// A young is nursed, and follows its mother, while younger than this, seconds; 0: off.
    pub weaning_age_s: f64,
    /// A young within this of its mother (3D, centre to centre) is nursed, metres.
    pub nurse_radius_m: f64,
    /// The most a mother passes per second, organic per unit of her body, split between her
    /// nursing young; 0: off.
    pub nurse_rate_per_s: f64,
    /// She never nurses below this fraction of her reserve cap (`reserve_cap · body`).
    pub nurse_reserve_floor: f64,
    /// The share of what she passes the young receives; the rest is respired.
    pub nurse_efficiency: f64,
    /// A dependent young that senses its mother beyond this drifts back toward her, metres;
    /// 0: the young keeps to the troop's pull.
    pub follow_m: f64,
    /// That drift's share of its walking turn (1: straight at its mother).
    pub follow_pull: f64,
    /// **SP-FOLLOW**: a sated dependent young forages on its own within this of its mother
    /// (3D), and goes back to her past it; a hungry one (reserve room) goes to her whatever
    /// the distance. Metres; 0: off (the drift only).
    pub leash_m: f64,
    /// Out of its senses, the young heads for where it last sensed its mother for this long,
    /// seconds; 0: only while it senses her.
    pub mother_memory_s: f64,
}

impl Default for Nursing {
    /// No nursing, no follow.
    fn default() -> Nursing {
        Nursing {
            weaning_age_s: 0.0,
            nurse_radius_m: 0.0,
            nurse_rate_per_s: 0.0,
            nurse_reserve_floor: 0.0,
            nurse_efficiency: 0.0,
            follow_m: 0.0,
            follow_pull: 0.0,
            leash_m: 0.0,
            mother_memory_s: 0.0,
        }
    }
}

impl Nursing {
    /// Whether nursing is on at all.
    pub fn on(&self) -> bool {
        self.weaning_age_s > 0.0 && self.nurse_rate_per_s > 0.0
    }

    /// Whether a dependent young keeps to its mother at all: nursing on, and the drift or the
    /// leash on.
    pub fn follows(&self) -> bool {
        self.on() && (self.follow_m > 0.0 || self.leash_m > 0.0)
    }
}

/// **Each lineage's nursing** (SP-NURSE): the seedporter's, the rest off. Its numbers, each a
/// knob (`fauna.founders.<lineage>.nursing.*`):
/// - `weaning_age_s` 7,200 s, 0.2 of the 10 h year: a common marmoset weans at about 2–3
///   months of its year;
/// - `nurse_rate_per_s` 2.2e-5 per unit of her body (0.079 body/h), CARE-COSTS (Wrysk
///   2026-11-02, option 2: about 1–2× the giver's best surplus): 1.7× her best reserve gain on
///   fruit, 80 % of her diet (0.047 body/h at a full stomach; carrion's 0.19 is rare), and 2×
///   her awake upkeep (0.040 body/h). Real mammals fund lactation by eating 2–4× their
///   non-breeding intake (Hammond & Diamond 1997), so milk runs at about 1–3× upkeep and is
///   paid from extra intake, not by draining her. Before, 2e-4 (a marmoset's milk per real day
///   mapped onto 96 world seconds) ran 15× her fruit income, so she drained to the floor within
///   minutes;
/// - `nurse_reserve_floor` 0.25 of her reserve cap: a mother in poor condition cuts milk, and
///   she keeps a quarter of a full reserve for herself, clear of the emergency at hunger 0.9;
/// - `nurse_efficiency` 0.8: mammary milk synthesis is about 80 % efficient;
/// - `nurse_radius_m` 0.5: contact, one of its 0.5 m adult lengths centre to centre;
/// - `follow_m` 0.4, inside the contact radius, so a young drifts back before it loses the
///   teat; `follow_pull` 0.8: an infant's keeping to its mother outweighs its own foraging
///   turn (the troop's pull is 0.5);
/// - `leash_m` 3 (SP-FOLLOW): young primates forage within a few metres of their mother
///   (six of its 0.5 m adult lengths, under the troop's 4 m comfort);
/// - `mother_memory_s` 120: a separated infant searches where it lost its mother for
///   minutes (twice the troop's one-minute memory: its mother is its whole food supply).
///
/// **Budget** (SP-NEWBORN's measured numbers, before these were set; the 0.51/h rate below is
/// the old 2e-4): a mother conceives only
/// full grown (a growing adult's reserve sits near 5 % of its cap, under the surplus floor), so
/// she is 0.71 with a 0.36 cap and a 0.09 floor. Fruit at 0.36–0.48 body/h, a fifth of it
/// nitrogen-funded, stores 0.05–0.07 organic/h: far under the 0.51/h rate, so she drains to
/// her floor within minutes and then passes her income; twins receive 0.04–0.055/h, 0.02–0.027
/// each, against a young's own 0.015/h at 0.145 (relative growth about 0.1/h → 0.25–0.3/h).
/// Re-conceived about 33 min after a birth (refractory plus surplus hold), her gestation draws
/// about 0.07/h, near all her income, so milk then falls to little (a marmoset is pregnant and
/// lactating at once too).
///
/// The loftstrider is a live-bearer too, but its calves are another design thread's: off.
/// **Each lineage's nursing** derived from `clocks` and the mother's awake upkeep `maint_per_s`:
/// `weaning_age_s = 0.2 * bio_year_s` and `nurse_rate_per_s = 1.2 * maint_per_s`.
pub fn nursing_derived(founder: Founder, clocks: EcologyClocks, maint_per_s: f64) -> Nursing {
    match founder {
        Founder::Seedporter => Nursing {
            weaning_age_s: 0.2 * clocks.bio_year_s,
            nurse_radius_m: 0.5,
            nurse_rate_per_s: 1.2 * maint_per_s,
            nurse_reserve_floor: 0.25,
            nurse_efficiency: 0.8,
            follow_m: 0.4,
            follow_pull: 0.8,
            leash_m: 3.0,
            mother_memory_s: 120.0,
        },
        _ => Nursing::default(),
    }
}

pub fn nursing_of(founder: Founder) -> Nursing {
    let maint = crate::derive::animal_spec(founder)
        .map(|s| crate::derive::maintenance_per_s(s, EcologyClocks::DEFAULT))
        .unwrap_or(0.0);
    nursing_derived(founder, EcologyClocks::DEFAULT, maint)
}

/// The nursing table of body `i`'s lineage, when on.
fn table_of(fauna: &(impl crate::live::AsSee + ?Sized), i: usize) -> Option<Nursing> {
    let fauna = &fauna.see();
    table_of_body(&fauna.config, fauna.animals.get(i)?)
}

/// [`table_of`] for the body `a` itself (ECS-S2).
fn table_of_body(config: &crate::FaunaConfig, a: &crate::Animal) -> Option<Nursing> {
    // TEMPERAMENT: a loner's leash is longer.
    let t = crate::temperament::Dials::of(config, a).nursing(&config.founder(a.founder?).nursing);
    t.on().then_some(t)
}

/// Whether body `i` is a **dependent young**: it knows its mother, its lineage nurses, and it
/// is younger than the weaning age. Says nothing of whether its mother is alive or near.
pub fn dependent(fauna: &(impl crate::live::AsSee + ?Sized), i: usize) -> bool {
    let fauna = &fauna.see();
    fauna.animals.get(i).is_some_and(|a| dependent_body(&fauna.config, a))
}

/// [`dependent`] for the body `a` itself (ECS-S2).
pub(crate) fn dependent_body(config: &crate::FaunaConfig, a: &crate::Animal) -> bool {
    crate::mother_body(a).is_some() && table_of_body(config, a).is_some_and(|t| (a.age_ticks as f64) * DT < t.weaning_age_s)
}

/// The 3D distance between bodies `a` and `b`, metres, x wrapping on the ring.
fn distance_3d(fauna: &(impl crate::live::AsSee + ?Sized), a: usize, b: usize, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
    let ring = ring.into();
    let fauna = &fauna.see();
    pose_distance_3d(fauna.animals[a].pose, fauna.animals[b].pose, ring)
}

/// [`distance_3d`] between poses `p` and `q`.
fn pose_distance_3d(p: crate::Pose, q: crate::Pose, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
    let ring = ring.into();
    let (dx, dz) = ring.delta((p.x, p.z), (q.x, q.z));
    (dx * dx + dz * dz + (q.y_m - p.y_m).powi(2)).sqrt()
}

/// Body `i`'s reserve room: its cap less its reserve (negative when over).
fn reserve_room(fauna: &(impl crate::live::AsSee + ?Sized), i: usize) -> f64 {
    let fauna = &fauna.see();
    reserve_room_body(&fauna.config, &fauna.animals[i])
}

/// [`reserve_room`] for the body `a` itself.
fn reserve_room_body(config: &crate::FaunaConfig, a: &crate::Animal) -> f64 {
    crate::body::effective_config(config, a).reserve_of(a.body) - a.reserve
}

/// **Nursing** (module note), once a tick after maintenance: every living mother with a
/// nursing table passes reserve to her dependent young within her radius, split by their
/// reserve room. A mother's table sets the numbers; a young that is not hers, past weaning,
/// out of reach or without room gets nothing, and a mother who has died is not in the layer,
/// so her young go unfed.
pub(crate) fn nurse(fauna: &mut FaunaCore, bodies: &mut crate::ecs::Bodies<'_, '_>, view: &VoxelView<'_>, threads: usize) {
    if !Founder::ALL.iter().any(|&f| fauna.config.founder(f).nursing.on()) {
        return;
    }
    let ring = view.config.wrap_m();
    // SP-FOLLOW: the memories of the departed go at the barrier, with their entities (ECS-S7a;
    // a young's own is checked as it reads it).
    let config: &crate::FaunaConfig = &fauna.config;
    // ECS-S2, component mode in three passes, so each writes only the body it is on:
    // 1. every dependent young as it stands now: (mother id, young id, its pose, its room),
    //    mothers grouped in id order, each mother's young in id order;
    let mut young: Vec<(u64, u64, crate::Pose, f64)> = bodies
        .each_body(fauna, threads, |_, a, out: &mut crate::ecs::Emit<'_, (u64, crate::Pose, f64)>| {
            if !dependent_body(config, a) {
                return;
            }
            if let Some(m) = crate::mother_body(a) {
                out.push((m, a.pose, reserve_room_body(config, a)));
            }
        })
        .into_iter()
        .map(|(id, (m, pose, room))| (m, id, pose, room))
        .collect();
    if young.is_empty() {
        return;
    }
    young.sort_unstable_by_key(|&(m, id, _, _)| (m, id));
    // 2. each mother passes reserve to her young in reach with room, split by their rooms
    //    (her young are hers alone, so no other mother's transfer reaches them), from her
    //    reserve as the pass began. **The accepted one-tick lag** (ASTRA-FIX-1 R3, the parent's
    //    call 2026-10-20): a mother who is herself still nursed (G → M → C) gives from what
    //    she held before her own mother's transfer this tick, so what M takes in from G reaches
    //    C a tick later (at her floor, M gives C nothing that tick). Not serialised by chain and
    //    no weaning rule added for it; `nurse_tests`' three-generation case holds it;
    let young = &young;
    let given = bodies.each_body(fauna, threads, |_, g, out: &mut crate::ecs::Emit<'_, Nursed>| {
        let id = g.id;
        let start = young.partition_point(|&(m, _, _, _)| m < id);
        let brood = &young[start..start + young[start..].iter().take_while(|&&(m, _, _, _)| m == id).count()];
        if brood.is_empty() {
            return;
        }
        let Some(t) = table_of_body(config, g) else {
            return;
        };
        let eff = t.nurse_efficiency.clamp(0.0, 1.0);
        if !(eff > 0.0) {
            return;
        }
        // Her young in reach with room, and their rooms.
        let fed: Vec<(u64, f64)> = brood
            .iter()
            .filter(|&&(_, _, pose, _)| pose_distance_3d(g.pose, pose, ring) <= t.nurse_radius_m)
            .map(|&(_, k, _, room)| (k, room))
            .filter(|&(_, room)| room > 0.0)
            .collect();
        let rooms: f64 = fed.iter().map(|&(_, r)| r).sum();
        if fed.is_empty() || !(rooms > 0.0) {
            return;
        }
        let floor = t.nurse_reserve_floor.max(0.0) * crate::body::effective_config(config, g).reserve_of(g.body);
        let give = (t.nurse_rate_per_s * g.body * DT).min(g.reserve - floor).min(rooms / eff);
        if !(give > 0.0) {
            return;
        }
        let founder = g.founder;
        for (k, room) in fed {
            // [`crate::pack::pass_reserve`]'s giver side; the young's is pass 3.
            let taken = crate::step::take_from_reserve(g, give * (room / rooms));
            let lost_organic = taken.organic * (1.0 - eff);
            let lost_mineral = taken.mineral * (1.0 - eff);
            let lost_energy = taken.energy * (1.0 - eff);
            g.gut.mineral += lost_mineral;
            out.push(Nursed {
                young: k,
                organic: taken.organic - lost_organic,
                mineral: taken.mineral - lost_mineral,
                energy: taken.energy - lost_energy,
                lost_organic,
                lost_energy,
                given: taken.organic,
                founder,
            });
        }
    });
    // 3. each young takes in what its mother passed it.
    let mut received: Vec<(u64, usize)> = given.iter().enumerate().map(|(n, (_, t))| (t.young, n)).collect();
    received.sort_unstable();
    let (given_ref, received_ref) = (&given, &received);
    bodies.each_body(fauna, threads, |_, p, _: &mut crate::ecs::Emit<'_, ()>| {
        let id = p.id;
        let start = received_ref.partition_point(|&(k, _)| k < id);
        for &(_, n) in received_ref[start..].iter().take_while(|&&(k, _)| k == id) {
            let t = &given_ref[n].1;
            p.reserve += t.organic;
            p.mineral += t.mineral;
            p.energy += t.energy;
        }
    });
    // The serial apply, mother by mother in id order, as the roster loop booked them.
    let mut fauna = bodies.apply(fauna);
    for (_, t) in given {
        crate::step::book_provision_loss(fauna.ledger_mut(), t.lost_organic, t.lost_energy);
        if let Some(f) = t.founder {
            let l = fauna.ledger_mut();
            l.nursed_given_by_founder[f.index()] += t.given;
            l.nursed_received_by_founder[f.index()] += t.organic;
            l.provision_by_founder[f.index()] += t.given;
        }
    }
}

/// One mother's transfer to one young ([`nurse`], pass 2): what reaches the young, what was
/// lost on the way, what left her, and her lineage.
struct Nursed {
    young: u64,
    organic: f64,
    mineral: f64,
    energy: f64,
    lost_organic: f64,
    lost_energy: f64,
    given: f64,
    founder: Option<Founder>,
}

/// **The follow** (module note) for body `i`: `Some` while it is a dependent young that senses
/// its mother (a fresh kin track of her id) — `Some(None)` within `follow_m` of her (no pull,
/// not even the troop's), else `Some(Some(pull))` toward her at `follow_pull`. `None` leaves
/// the body to the troop's pull: not dependent, the follow off, or its mother not in sense.
///
/// YOUNG-ROAM: a weaned young (or one of a lineage that does not nurse) under its lineage's
/// roaming leash ([`crate::roam::leash`]) is pulled the same way, at the leash's comfort for
/// its age and its weight.
pub(crate) fn mother_pull<L: crate::own::Layer + ?Sized>(fauna: &L, i: usize, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<Option<Pull>> {
    let ring = ring.into();
    let (comfort, weight) = if dependent(&fauna.layer(), i) {
        let t = table_of(&fauna.layer(), i)?;
        if !(t.follow_m > 0.0) {
            return None;
        }
        // SP-FOLLOW: with the leash on, the young is left to itself within it ([`mother_goal_own`]).
        (if t.leash_m > 0.0 { t.leash_m.max(t.follow_m) } else { t.follow_m }, t.follow_pull.clamp(0.0, 1.0))
    } else {
        crate::roam::leash(&fauna.layer(), i)?
    };
    let a = &fauna.animal(i);
    let track = mother_track(fauna, i)?;
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (track.x, track.z));
    let d = dx.hypot(dz);
    Some((d > comfort).then(|| Pull { dx, dz, kin: 1, nearest_m: d, weight }))
}

/// **The sensed mother** (LS-DEFEND, behaviour-AI §11.6: the mother-follow primitive, any
/// lineage and any age): a fresh kin track of body `i`'s recorded living mother in its own
/// record, else `None` (no mother recorded, or not in its senses). The follow of a dependent
/// young ([`mother_pull`]) and a loftstrider calf's run to its mother ([`crate::defend`])
/// both read it.
pub(crate) fn mother_track<L: crate::own::Layer + ?Sized>(fauna: &L, i: usize) -> Option<crate::Track> {
    let a = fauna.layer().animals.get(i)?;
    let mother = crate::mother_body(a)?;
    let p = fauna.percept_now(a.id)?;
    let fresh = 2 * fauna.layer().config.perception.stagger_ticks();
    p.tracks().iter().find(|tr| tr.class == class::KIN && tr.id == mother && fauna.layer().tick.saturating_sub(tr.tick) <= fresh).copied()
}

/// Whether the body at `i` weighs body `o` as its mother on a remote sensing over its
/// lineage's kin cap ([`crate::perception`]): a dependent young whose lineage follows
/// ([`Nursing::follows`]), and `o` its mother.
///
/// YOUNG-ROAM: a young under its lineage's roaming leash weighs her too
/// ([`crate::roam::progress`]).
pub(crate) fn weighs_as_mother(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, o: u64) -> bool {
    let fauna = &fauna.see();
    fauna.animals.get(i).is_some_and(|a| crate::mother_body(a) == Some(o))
        && ((dependent(fauna, i) && table_of(fauna, i).is_some_and(|t| t.follows())) || crate::roam::progress(fauna, i).is_some())
}

/// **What a dependent young does about its mother** this controller sample ([`mother_goal_own`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum MotherGoal {
    /// In contact and hungry, and she has milk to give: it holds still beside her and nurses.
    Hold,
    /// It goes to her: where it senses her, or where it last did. Her centre on the ring and
    /// her base height, metres, her base over the support under her, and that support face.
    Go { x: f64, z: f64, y_m: f64, lift_m: f64, site: (u32, u32, u32) },
}

/// **The mother as its food source** (module note) for the body at `i`, `ring` the world's
/// x circumference: `None` leaves it to its heuristic — not a dependent young, the leash
/// off, its mother dead, out of its senses longer than `mother_memory_s`, or sated within
/// `leash_m` of her (and sated in contact); a young whose mother has no milk to give
/// ([`gives`], STILL-REST) counts as sated. It reads its own percept record and keeps the
/// memory of her ([`crate::Fauna::mother_seen`]); reaching where it last sensed her without
/// sensing her ends that memory. In contact it feels her (SP-FOLLOW-2, [`felt`]), so a
/// mother it touches is never taken for one who has left.
pub(crate) fn mother_goal_own(fauna: &mut crate::own::Own<'_>, view: &VoxelView<'_>) -> Option<MotherGoal> {
    use crate::own::side;
    let i = fauna.i;
    let ring = view.config.wrap_m();
    let id = fauna.id;
    let t = match table_of(fauna, i) {
        Some(t) if dependent(fauna, i) && t.leash_m > 0.0 => t,
        _ => {
            side!(fauna, mother_seen).delete();
            return None;
        }
    };
    let a = *fauna.me;
    let mother = crate::mother_body(&a)?;
    if fauna.see().animals.binary_search_by_key(&mother, |b| b.id).is_err() {
        side!(fauna, mother_seen).delete();
        return None;
    }
    let now = fauna.tick;
    let fresh = 2 * fauna.config.perception.stagger_ticks();
    let seen = fauna
        .percept(id)
        .and_then(|p| p.tracks().iter().find(|tr| tr.class == class::KIN && tr.id == mother && now.saturating_sub(tr.tick) <= fresh).copied());
    // SP-FOLLOW-2: in contact it feels her, whatever its eyes and ears give (a still, silent
    // mother behind it on a vine or past a terrace step is in none of its senses).
    let seen = seen.or_else(|| felt(fauna, i, mother, ring, t.nurse_radius_m, view));
    if let Some(tr) = seen {
        side!(fauna, mother_seen).insert(tr);
    }
    let memory = if t.mother_memory_s.is_finite() && t.mother_memory_s > 0.0 { cubarium_voxel::ticks_at_least_one(t.mother_memory_s) } else { 0 };
    let m = *side!(fauna, mother_seen).get()?;
    let sensed = now.saturating_sub(m.tick) <= fresh;
    if !sensed && now.saturating_sub(m.tick) > memory {
        side!(fauna, mother_seen).delete();
        return None;
    }
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (m.x, m.z));
    let d = dx.hypot(dz).hypot(m.y_m - a.pose.y_m);
    // STILL-REST: hungry for her milk while she has some to give. A mother at her floor
    // ([`gives`]) passes nothing, so a hungry young held beside her starved there (a young
    // on her stem, in contact, fourteen minutes still); now it forages on its own within the
    // leash, as a sated one does, and comes back to her past it.
    let hungry = reserve_room(fauna, i) > 0.0 && gives(fauna, mother);
    if d <= t.nurse_radius_m {
        if sensed {
            return hungry.then_some(MotherGoal::Hold);
        }
        // Where it last sensed her, and she is not there.
        side!(fauna, mother_seen).delete();
        return None;
    }
    if !hungry && d <= t.leash_m {
        return None;
    }
    Some(MotherGoal::Go { x: m.x, z: m.z, y_m: m.y_m, lift_m: m.lift_m, site: m.site })
}

/// Whether body `mother` has milk to give now: a living body with a nursing table whose
/// reserve stands above her floor (`nurse_reserve_floor` × her reserve cap), the line
/// [`nurse`] never passes reserve below.
fn gives(fauna: &(impl crate::live::AsSee + ?Sized), mother: u64) -> bool {
    let fauna = &fauna.see();
    let Ok(g) = fauna.animals.binary_search_by_key(&mother, |b| b.id) else { return false };
    let g = &fauna.animals[g];
    table_of_body(&fauna.config, g).is_some_and(|t| {
        let floor = t.nurse_reserve_floor.max(0.0) * crate::body::effective_config(&fauna.config, g).reserve_of(g.body);
        t.nurse_efficiency > 0.0 && g.reserve > floor
    })
}

/// **Touch** (SP-FOLLOW-2): the track of its mother, by id, that the body at `i` feels in
/// contact with her (within `radius_m`, 3D, as nursing takes it), else `None`. Her centre,
/// base height, support face and lift, as a sensing records them.
fn felt(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, mother: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy, radius_m: f64, view: &VoxelView<'_>) -> Option<crate::Track> {
    let ring = ring.into();
    let fauna = &fauna.see();
    let g = fauna.animals.binary_search_by_key(&mother, |b| b.id).ok()?;
    if !(distance_3d(fauna, i, g, ring) <= radius_m) {
        return None;
    }
    let (a, o) = (&fauna.animals[i], &fauna.animals[g]);
    let v = view.config.voxel_m;
    let base = crate::perception::base_m(o, v);
    let grounded = o.mobility.mode == crate::MobilityMode::Ground && o.attached.is_none();
    let lift_m = if grounded {
        0.0
    } else {
        crate::flight::support_below(view, o.pose.x, o.pose.z, base).map_or(0.0, |s| (base - crate::surface_m(s.y, v)).max(0.0))
    };
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
    Some(crate::Track {
        known: true,
        id: o.id,
        lineage: o.founder.map_or(u8::MAX, |f| f.index() as u8),
        class: class::KIN,
        x: o.pose.x,
        z: o.pose.z,
        y_m: base,
        site: (o.site.x, o.site.y, o.site.z),
        lift_m,
        grounded: grounded && o.mobility.climb.is_none(),
        climbing: o.mobility.climb.is_some(),
        d_m: dx.hypot(dz).hypot(base - a.pose.y_m),
        tick: fauna.tick,
        heading: o.pose.heading_rad,
        ..crate::Track::default()
    })
}
