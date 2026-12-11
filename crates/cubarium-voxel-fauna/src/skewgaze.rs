//! **The skewgaze** (RS-SKEWGAZE; working name): a jay-size bird, about 80 g live and 24 g dry,
//! living in bonded territorial pairs that hunt rimlings by day, fall back to fruit, and
//! carry prey to chicks in a nest (plan `/build/scratch/RIMLING-PLAN/plan.md` §2 "Skewgaze",
//! design note `design/rimling-bird-bellwing-2026-12-03.md`, the owner's "Pest review" and
//! "Bonded groups review" in `design/fauna.md`, "The new bird, the skewgaze" and "Bonded groups and territory").
//!
//! Plainly: ordinary individual animal bodies. Its eggs and chicks live inside the pair's nest
//! record, one entry per chick ([`crate::nesting::Chick`]), until each fledges as a body (the
//! bellwing's precedent). Every number is a knob in [`SkewgazeConfig`] (`fauna.skewgaze.*`).
//!
//! - **The pair** ([`step`]): the reciprocal mate bond in [`crate::bonds`] is the authority on
//!   partners (both mate slots written by [`crate::bonds::on_pair`]; read through [`mate_of`]).
//!   Mature unpaired birds of opposite sex within [`SkewgazeConfig::meet_m`] of each other pair
//!   when each is the other's first choice: the least related (by the pedigree,
//!   [`crate::kin::relatedness`]), then the nearest, then the lower id. A relative is taken
//!   only when no less related bird is there (Wrysk 2026-12-04: relatedness is a preference,
//!   not a ban). Mates within `meet_m` refresh their tie at every step. No odour, marks or dens.
//! - **The ground** (a [`crate::nesting::Patch`] on its holder, in the per-lineage claim map):
//!   a disc of [`SkewgazeConfig::ground_radius_m`] round the nest's tree. A pair with none
//!   claims the nearest free crowned vaulttree within [`SkewgazeConfig::site_search_m`] of its
//!   female whose disc keeps clear of every other skewgaze ground (proposals in id order). The
//!   holder's [`crate::nesting::Patch::male`] mirrors its living mate for the map. Either mate
//!   that sees a skewgaze stranger inside the disc ([`steer_own`]) chases it with its call for
//!   [`SkewgazeConfig::chase_s`], and the stranger shuns the disc for
//!   [`SkewgazeConfig::shun_s`] (non-lethal, the bellwing's rule). Floaters stay on the map,
//!   hunt and eat on ground no pair holds, and pair or settle where a ground is free. A
//!   bellwing's patch and a skewgaze's ground are in two maps and never block each other.
//! - **Hunting** ([`steer_own`], then the act's catch claims and [`deliver_catch`]): by day,
//!   pods within its sight, flying or settled on a plant (Wrysk 2026-12-10: it takes rimlings
//!   that are not flying too; [`crate::pods::PodBins`]), outside other pairs' grounds; it
//!   flies at the nearest on its ordinary flight controller and claims one head
//!   ([`crate::pods::claim_catch`]) only when its mouth is within
//!   [`SkewgazeConfig::bill_reach_m`] of the pod, one catch per handling time
//!   ([`SkewgazeConfig::catch_cooldown_s`]). Feeding itself, it takes a head only while that
//!   head fits its stomach (stomach plus head within the full event,
//!   `full_tolerance · capacity`); when a swallowed head leaves no room for another its meal ends
//!   (the full event, its eating latch off) and it digests until its latch asks again. A parent
//!   filling its bill for the nest is not gated by its own stomach (SKEWGAZE-FILL). Perched on a crown or a vine it also gleans a
//!   settled pod straight below it (within bill reach on the plane, no deeper below its perch
//!   than [`SkewgazeConfig::glean_depth_m`]), sitting still, as a jay picks insects off the
//!   plant it sits in (SKEWGAZE-GLEAN); a pod it has not closed on for
//!   [`SkewgazeConfig::glean_give_up_s`] is skipped for [`SkewgazeConfig::glean_skip_s`] and
//!   it hunts another. It hunts while its eating latch is on, or while starving with room in
//!   its stomach ([`hunts`]). A hungry adult also takes small littershredders and
//!   free lanternjaw young no heavier than [`SkewgazeConfig::prey_max_ratio`] of itself (never a
//!   carcass), and, with neither in sight, fruit from stands and vines.
//! - **The nest and its young** ([`step`]): a pair holding a ground lays a clutch of
//!   [`SkewgazeConfig::brood`] eggs paid by the mother; they hatch after
//!   [`SkewgazeConfig::incubation_s`]. A chick is fed only rimlings a parent carries in its bill
//!   ([`crate::nesting::NestState::bill`], counted in its stored matter) and delivers within
//!   [`SkewgazeConfig::nest_reach_m`] of the nest's point in 3D; the hungry chick holding the
//!   most matter is fed first. A chick keeps the delivery at the prey yield (the rest falls to
//!   the litter at the nest), pays its upkeep and, hungry and unfed for
//!   [`SkewgazeConfig::chick_starve_s`], dies to the litter at the nest. Grown to
//!   [`SkewgazeConfig::fledge_fraction`] of an adult it fledges as a body at the nest. A widowed
//!   parent keeps the ground and finishes the brood but lays no clutch alone; with both dead the
//!   nest fails to the litter at the nest. Cargo on a dead carrier falls where it died.

use cubarium_voxel::{DT, VoxelView};
use cubarium_voxel_flora::{DepositKind, Flora, FloraView, Site, Taken};
use serde::{Deserialize, Serialize};

use crate::nesting::{CHICK_SLOTS, Chick, ClaimMap, Disc, Nest, NestAt, Patch};
use crate::{Animal, Food, Founder};

/// **The skewgaze's life table** (`fauna.skewgaze.*`; every number a knob with a registry row).
/// Day- and year-stated defaults follow the world's clocks ([`SkewgazeConfig::derived`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkewgazeConfig {
    /// The pair life's clock, seconds: pairing, grounds, laying, the nest, deliveries, fruit
    /// and small-prey takes run this often. 2.
    pub step_s: f64,
    /// A fledged bird pairs and breeds this long after it fledged, seconds (a founded or
    /// arrived bird is grown). One biological year (the note's first breeding at 1 year).
    pub mature_s: f64,
    /// Two birds this near meet: unpaired ones may pair, mates refresh their tie, metres. 8.
    pub meet_m: f64,
    /// The most bonds one bird keeps, slots. 4.
    pub bond_slots: u32,
    /// The half-life of a tie while apart, world days (the mate tie included). 20.
    pub bond_half_fade_days: f64,
    /// A pair's ground: a disc of this radius round its nest's tree, metres. 5.08 (the note's
    /// about 81 m² a pair: a 512 world at the 2 % leaf share).
    pub ground_radius_m: f64,
    /// A pair with no ground claims a free nest tree within this of its female, metres. 64.
    pub site_search_m: f64,
    /// The nest's height in its tree's crown, as a share of the crown band from its bottom.
    /// 0.5 (a sheltered fork at mid-crown).
    pub nest_height_share: f64,
    /// A chase's length, seconds: the resident flies at the stranger this long. 3.
    pub chase_s: f64,
    /// A chased stranger shuns the ground this long, seconds. 1 world day.
    pub shun_s: f64,
    /// The residents tolerate their own fledged young this long after fledging, seconds. 1
    /// world day.
    pub young_grace_s: f64,
    /// It hunts rimlings only while the daylight is at least this, fraction 0-1. 0.25.
    pub hunt_light_min: f64,
    /// Its mouth takes a rimling, a small animal or fruit within this, metres. 0.3.
    pub bill_reach_m: f64,
    /// Its handling time (SKEWGAZE-FILL, Wrysk 2026-12-11, card 20261211-67pfm): at most one
    /// catch (a rimling or a small animal) per this, seconds, the time to seize, handle and
    /// swallow one. 2 (a jay handles and swallows a small insect in about 1-3 s). Its gut, not
    /// this, sets its pace: it takes heads for itself only while the next fits its stomach
    /// ([`hunts`], the room rule in [`steer_own`]). Was 18 (a fixed gap of about twice a
    /// pair's need), retired.
    pub catch_cooldown_s: f64,
    /// SKEWGAZE-GLEAN: perched on a crown or a vine, it gleans a settled pod straight below it
    /// (within [`SkewgazeConfig::bill_reach_m`] of its mouth on the plane) no deeper than this
    /// below its perch, reaching down through the leaves as a jay picks insects off the plant it
    /// sits in, metres. 1.5 (about one crown's depth: a pod on a stand sits at the crown's
    /// middle, a vine pod half a voxel off its face, both found ~1.1 m under the leaf top a
    /// bird lands on).
    pub glean_depth_m: f64,
    /// SKEWGAZE-GLEAN: a pod it has not closed on (come a bill's reach nearer than its nearest
    /// yet, or into reach) for this long is given up, seconds. 5 (a few seconds: a flight
    /// across its sight takes about that).
    pub glean_give_up_s: f64,
    /// SKEWGAZE-GLEAN: a pod given up is skipped this long, and it hunts another, seconds. 60
    /// (a world minute: time to try the other pods around it, a few seconds each).
    pub glean_skip_s: f64,
    /// A parent delivers its bill's cargo within this of the nest's point (3D), metres. 0.5.
    pub nest_reach_m: f64,
    /// A littershredder or a free lanternjaw young is its prey at most this × its own
    /// structure (the owner: "fully grown littershredders are probably too big"). 0.5: a
    /// littershredder's newborn is 0.0084 against the bird's 0.024 (0.35), so at the first pick of
    /// 0.25 no living littershredder was ever its prey; at 0.5 it takes those up to 0.012, a
    /// tenth of a grown one (RS-SKEWGAZE-FIX; a placeholder: the owner's to set).
    pub prey_max_ratio: f64,
    /// Eggs a clutch, at most the nest record's slots (4). 2 (the note's brood of 2).
    pub brood: u32,
    /// One egg's organic matter, × the adult `body_max`. 0.1.
    pub egg_fraction: f64,
    /// A chick fledges at this organic matter, × the adult `body_max`. 1 (the note: a fledged
    /// young is 24 g of tissue).
    pub fledge_fraction: f64,
    /// The share of a fledgling's matter built as structure; the rest is its reserve. 0.85.
    pub fledge_body_share: f64,
    /// The mother lays only from reserve above this share of her reserve cap. 0.25.
    pub lay_floor: f64,
    /// Eggs incubate this long, seconds. 5 world days (the note).
    pub incubation_s: f64,
    /// Chicks are fed toward fledging over this, seconds: a chick under its share of the way
    /// from egg to fledging at its age is hungry. 10 world days (the note).
    pub nestling_s: f64,
    /// No new clutch sooner than this after the last was laid, seconds, when it fledged. One
    /// biological year (the note's one brood a year).
    pub brood_interval_s: f64,
    /// After a brood that failed, a new clutch no sooner than this after the failure, seconds.
    /// 1 world day.
    pub retry_s: f64,
    /// A chick's upkeep, × the lineage's awake maintenance on its matter. 1.
    pub chick_upkeep_share: f64,
    /// A hungry chick unfed this long dies, seconds. 1 world day.
    pub chick_starve_s: f64,
}

impl Default for SkewgazeConfig {
    fn default() -> SkewgazeConfig {
        SkewgazeConfig::derived(cubarium_voxel::weather::EcologyClocks::DEFAULT)
    }
}

impl SkewgazeConfig {
    /// The table under `clocks`.
    pub fn derived(clocks: cubarium_voxel::weather::EcologyClocks) -> SkewgazeConfig {
        let day = clocks.day_s;
        SkewgazeConfig {
            step_s: 2.0,
            mature_s: clocks.bio_year_s,
            meet_m: 8.0,
            bond_slots: 4,
            bond_half_fade_days: 20.0,
            ground_radius_m: (81.0 / std::f64::consts::PI).sqrt(),
            site_search_m: 64.0,
            nest_height_share: 0.5,
            chase_s: 3.0,
            shun_s: day,
            young_grace_s: day,
            hunt_light_min: 0.25,
            bill_reach_m: 0.3,
            catch_cooldown_s: 2.0,
            glean_depth_m: 1.5,
            glean_give_up_s: 5.0,
            glean_skip_s: 60.0,
            nest_reach_m: 0.5,
            prey_max_ratio: 0.5,
            brood: 2,
            egg_fraction: 0.1,
            fledge_fraction: 1.0,
            fledge_body_share: 0.85,
            lay_floor: 0.25,
            incubation_s: 5.0 * day,
            nestling_s: 10.0 * day,
            brood_interval_s: clocks.bio_year_s,
            retry_s: day,
            chick_upkeep_share: 1.0,
            chick_starve_s: day,
        }
    }

    fn ticks(s: f64) -> u64 {
        cubarium_voxel::ticks_at_least_one(s.max(DT))
    }

    /// Eggs a clutch, within the record's slots.
    pub fn clutch(&self) -> usize {
        (self.brood as usize).min(CHICK_SLOTS)
    }
}

/// **The skewgaze's books** (`FaunaLedger::skewgaze`), cumulative counts and matter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkewgazeBooks {
    pub pairings: u64,
    pub claims: u64,
    /// Grounds lost with their nest tree.
    pub grounds_lost: u64,
    pub chases: u64,
    pub broods: u64,
    pub eggs: u64,
    pub hatched: u64,
    pub fledged: u64,
    pub chicks_starved: u64,
    /// Eggs and chicks lost when their tree went or both parents died.
    pub young_lost: u64,
    /// Nests a widowed mate took over.
    pub widowed: u64,
    /// Rimlings taken into a bill for the nest, delivered to a chick, eaten by the carrier
    /// (no chick to feed), dropped with a dead carrier.
    pub carried: u64,
    pub deliveries: u64,
    pub delivered_organic: f64,
    pub cargo_eaten: u64,
    pub cargo_dropped: u64,
    /// Fruit bites and their organic matter.
    pub fruit_bites: u64,
    pub fruit_organic: f64,
    /// Small animals taken (littershredders and free lanternjaw young).
    pub prey_taken: u64,
    /// Organic matter paid into eggs, kept by chicks from deliveries, fledged as bodies,
    /// burnt as chick upkeep, and lost to the litter (failures, the undigested share).
    pub paid_organic: f64,
    pub kept_organic: f64,
    pub fledged_organic: f64,
    pub chick_upkeep_organic: f64,
    pub litter_organic: f64,
}

/// The bond rules a skewgaze's table is read with: its own slots and fade over the
/// Veilhound's levels (its mate tie is written at the Veilhound's `pair_level` and freed under
/// its `bond_drop`; no other level is read for a bird).
pub(crate) fn rules(config: &crate::FaunaConfig) -> crate::bonds::Rules {
    let t = config.skewgaze;
    crate::bonds::Rules {
        social: crate::Social { bond_slots: t.bond_slots, half_fade_days: t.bond_half_fade_days, ..crate::Social::VEILHOUND },
        day_s: config.life.ecological_day_s,
    }
}

/// **Body `id`'s mate** as its bond table names it, while that mate is alive.
pub(crate) fn mate_of(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> Option<u64> {
    let see = fauna.see();
    let r = rules(&see.config);
    let m = see.side.bonds().get(&id)?.mate(see.tick, &r)?;
    see.animal_by_id(m).filter(|o| o.founder == Some(Founder::Skewgaze)).map(|_| m)
}

/// Whether `a` is grown enough to pair and breed: founded or arrived, or fledged at least
/// [`SkewgazeConfig::mature_s`] ago.
pub(crate) fn mature(t: &SkewgazeConfig, a: &Animal) -> bool {
    a.nesting.fledged.is_none() || a.age_ticks as f64 * DT >= t.mature_s
}

/// The mouth's point: the body's middle, metres.
fn mouth(config: &crate::FaunaConfig, a: &Animal) -> (f64, f64, f64) {
    let h = crate::body_of(config, a).map_or(0.0, |g| g.height_m);
    (a.pose.x, a.pose.y_m + 0.5 * h, a.pose.z)
}

fn dist3(ring: cubarium_voxel::WrapM, a: (f64, f64, f64), b: (f64, f64, f64)) -> f64 {
    (ring.dist2((a.0, a.2), (b.0, b.2)) + (a.1 - b.1) * (a.1 - b.1)).sqrt()
}

/// **Whether `o` is small prey for `me`** (module note): a littershredder, or a lanternjaw still
/// young and riding no host, no heavier than [`SkewgazeConfig::prey_max_ratio`] of `me`'s
/// structure; never an anchored body.
pub(crate) fn small_prey(config: &crate::FaunaConfig, me: &Animal, o: &Animal) -> bool {
    let t = config.skewgaze;
    let Some(f) = o.founder else { return false };
    if crate::anchored(o) || o.body > t.prey_max_ratio * me.body {
        return false;
    }
    match f {
        Founder::Blind => true,
        Founder::Lanternjaw => o.attached.is_none() && o.body < crate::body::effective_config(config, o).birth_body,
        _ => false,
    }
}

/// A brood's target matter a chick, and whether chick `c` is hungry at the nest's age: under
/// its share of the way from egg to fledging (over [`SkewgazeConfig::nestling_s`] from hatching).
fn hungry(t: &SkewgazeConfig, body_max: f64, nest: &Nest, c: &Chick) -> bool {
    let egg = t.egg_fraction * body_max;
    let target = t.fledge_fraction * body_max;
    let since = (nest.age_s - t.incubation_s).max(0.0);
    let share = if t.nestling_s > 0.0 { (since / t.nestling_s).clamp(0.0, 1.0) } else { 1.0 };
    c.organic < egg + (target - egg).max(0.0) * share
}

/// **Whether body `a` hunts for itself** (SKEWGAZE-GLEAN): its eating latch is on, or it is
/// starving (its emergency latch on) with room in its stomach below the full event. A starving
/// bird hunts: the latch alone is off from each full event until the stomach falls back to its
/// start, which a starving bird sitting on a fruiting crown spends most of its day in.
pub(crate) fn hunts(config: &crate::FaunaConfig, a: &Animal) -> bool {
    let gut = config.founder(Founder::Skewgaze).gut;
    a.eating || (a.emergency && a.stomach.organic() < gut.full_tolerance * gut.capacity(a.body))
}

/// **Whether a head of `organic` fits body `a`'s stomach** (SKEWGAZE-FILL): its stomach with the
/// head swallowed stays within the full event (`full_tolerance · capacity`), so a bird feeding
/// itself never overfills.
pub(crate) fn room_for(config: &crate::FaunaConfig, a: &Animal, organic: f64) -> bool {
    let gut = config.founder(Founder::Skewgaze).gut;
    a.stomach.organic() + organic <= gut.full_tolerance * gut.capacity(a.body)
}

/// Whether `nest` has hatched chicks, one of them hungry.
pub(crate) fn wants_food(t: &SkewgazeConfig, body_max: f64, nest: &Nest) -> bool {
    nest.hatched && nest.chicks[..nest.count as usize].iter().any(|c| hungry(t, body_max, nest, c))
}

/// The holder of the ground body `a` belongs to: itself, or its living mate if that holds one.
fn holder_of(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> Option<Animal> {
    if a.nesting.patch.is_some() {
        return Some(*a);
    }
    let see = fauna.see();
    let m = mate_of(&see, a.id)?;
    see.animal_by_id(m).filter(|o| o.nesting.patch.is_some()).copied()
}

/// **The skewgaze's steering** (module note), over its heuristic: `None` leaves its heuristic's
/// answer (a fed bird with nothing to do rests or perches as the hover-sip teacher has it). In
/// order: a shunning body flies out of the ground; a chase goes on; a resident that sees a
/// stranger inside its ground starts a chase with its call; a parent with cargo flies to the
/// nest while a chick is hungry; by day a hungry bird or a parent with an empty bill and a
/// hungry chick hunts a pod in reach (gleaning from its perch) or else the nearest, flying or settled,
/// skipping those it gave up on (claiming a head in reach), a hungry one the
/// nearest small prey it sees, then fruit; a resident outside its ground flies home; a hungry
/// bird with nothing found ranges on. Its mouth never sips (feed 0): it eats by its catches,
/// takes and fruit bites. Reads its own body and the frozen view; its writes are its own
/// (chase, catch clock, strike), a catch claim, a call and a shun claim on the stranger.
pub(crate) fn steer_own(
    fauna: &mut crate::own::Own<'_>,
    view: &VoxelView<'_>,
    fv: &FloraView<'_>,
    daylight: f64,
) -> Option<(crate::controller::Actions, f64, crate::Steer)> {
    use crate::controller::Actions;
    use crate::Steer;
    let me = *fauna.me;
    if me.founder != Some(Founder::Skewgaze) || me.attached.is_some() || me.state == crate::State::Asleep {
        return None;
    }
    if fauna.percept(me.id).is_some_and(|p| p.light.looming > 0.0) {
        return None;
    }
    let t = fauna.config.skewgaze;
    let ring = view.config.wrap_m();
    let tick = fauna.tick;
    let light = fauna.config.light;
    let pace = (light.lift_per_m, light.near_m, light.near_forward);
    let h = crate::body_of(&fauna.config, &me).map_or(0.0, |g| g.height_m);
    let at = |p: (f64, f64, f64)| (p.0, p.1 - 0.5 * h, p.2);
    let go = |to: (f64, f64, f64), stop: f64| crate::nesting::fly_to(&me, to, pace, ring, 0.0, stop);
    // 1. Driven off: out of the ground.
    if let Some(centre) = crate::nesting::shunned_here(fauna.base.get().claims.of(Founder::Skewgaze), &me, tick) {
        return Some((crate::nesting::fly_out(&me, centre, ring), 0.0, Steer::Nest));
    }
    // 2. The chase: at the stranger, until it ends or the stranger is gone.
    if let Some((target, until)) = me.nesting.chase {
        let o = if tick < until { fauna.see().animal_by_id(target).copied() } else { None };
        match o {
            Some(o) => {
                let (a, l) = go((o.pose.x, o.pose.y_m, o.pose.z), 0.0);
                return Some((a, l, Steer::Nest));
            }
            None => fauna.me.nesting.chase = None,
        }
    }
    let mate = mate_of(&fauna.see(), me.id);
    let holder = holder_of(&fauna.see(), &me);
    let ground = holder.and_then(|hb| hb.nesting.patch.map(|p| (hb.id, p)));
    // 3. A stranger seen inside the ground: chase it off, with the call.
    if let Some((hid, p)) = ground {
        let stranger = stranger_seen(fauna, &t, &me, mate, hid, &p, ring, tick);
        if let Some(o) = stranger {
            fauna.me.nesting.chase = Some((o.id, tick + SkewgazeConfig::ticks(t.chase_s)));
            crate::calls::emit_own(fauna, 0);
            let (id, until) = (o.id, tick + SkewgazeConfig::ticks(t.shun_s));
            fauna.claim(move |cx| {
                if let Ok(j) = cx.animals.binary_search_by_key(&id, |a| a.id) {
                    cx.animals[j].nesting.shun = Some((hid, until));
                }
                cx.ledger_mut().skewgaze.chases += 1;
            });
            let (a, l) = go((o.pose.x, o.pose.y_m, o.pose.z), 0.0);
            return Some((a, l, Steer::Nest));
        }
    }
    let body_max = crate::body::effective_config(&fauna.config, &me).body_max;
    let nest = holder.and_then(|hb| hb.nesting.nest);
    let chick_hungry = nest.is_some_and(|n| wants_food(&t, body_max, &n));
    // 4. Cargo for a hungry chick: to the nest's point, round the crown's leaves between.
    if me.nesting.bill.is_some()
        && chick_hungry
        && let Some(p) = ground.and_then(|(_, p)| p.nest_at)
    {
        let nest = (p.point[0], p.point[1], p.point[2]);
        let (a, l) = match around_crown(fv, &p, &me, h, view.config.voxel_m, ring) {
            Some(out) => go((out.0, at(nest).1, out.1), 0.5 * view.config.voxel_m),
            None => go(at(nest), 0.5 * t.nest_reach_m),
        };
        return Some((a, l, Steer::Nest));
    }
    // 5. Hunting, by day.
    let provisioning = chick_hungry && me.nesting.bill.is_none();
    let claims = fauna.base.get().claims.of(Founder::Skewgaze);
    let mine = |x: f64, z: f64| claims.at(x, z).is_none_or(|d| ground.is_some_and(|(hid, _)| d.owner == hid));
    let mut hunting = hunts(&fauna.config, &me);
    if daylight >= t.hunt_light_min && (hunting || provisioning) {
        let sight = fauna.config.founder(Founder::Skewgaze).senses.sight_m;
        let mut pods = Vec::new();
        fauna.pod_bins.around(me.pose.x, me.pose.z, sight, &mut pods);
        // SKEWGAZE-FILL: feeding itself, it hunts only a pod whose next head fits its stomach;
        // with pods in sight and none fitting it is full: it stops hunting (no prey, fruit or
        // ranging) and digests. A parent filling its bill for the nest is not gated by its
        // stomach.
        if !provisioning {
            let head = |id: u64| fauna.pods.get(id).map_or(0.0, |q| q.organic() / f64::from(q.count.max(1)));
            let any = !pods.is_empty();
            pods.retain(|&(id, _)| room_for(&fauna.config, &me, head(id)));
            if any && pods.is_empty() {
                hunting = false;
            }
        }
        let m = mouth(&fauna.config, &me);
        // SKEWGAZE-GLEAN: perched on leaves, a settled pod straight below within the glean
        // depth is in reach too; pods it gave up on are skipped while their skip lasts.
        let on_leaves = me.mobility.perch.is_some_and(|p| matches!(p.kind, crate::PerchKind::CrownTop | crate::PerchKind::VineFace));
        let skipped = |id: u64| me.nesting.skips.iter().any(|k| k.pod == id && tick < k.until);
        let gleans = |p: [f64; 3]| {
            on_leaves
                && ring.dist2((m.0, m.2), (p[0], p[2])) <= t.bill_reach_m * t.bill_reach_m
                && p[1] <= m.1
                && me.pose.y_m - p[1] <= t.glean_depth_m
        };
        // Each pod it may hunt: whether it is out of reach, its distance from the mouth (3D),
        // its id and point.
        let seen: Vec<(bool, f64, u64, [f64; 3])> = pods
            .iter()
            .filter(|&&(id, p)| mine(p[0], p[2]) && !skipped(id))
            .map(|&(id, p)| {
                let d = dist3(ring, m, (p[0], p[1], p[2]));
                let settled = fauna.pods.get(id).is_some_and(|q| !q.flying());
                (!(d <= t.bill_reach_m || (settled && gleans(p))), d, id, p)
            })
            .collect();
        // A pod in reach first, then the nearest, then the lower id.
        let pick = |skip: Option<u64>| {
            seen.iter()
                .filter(|x| Some(x.2) != skip)
                .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)))
                .copied()
        };
        let mut best = pick(None);
        // The give-up clock: a pod not closed on (into reach, or a bill's reach nearer than
        // its nearest yet) for `glean_give_up_s` is skipped for `glean_skip_s`.
        if let Some((out, d, pod, _)) = best {
            let held = me.nesting.glean.filter(|g| g.pod == pod);
            match held {
                Some(g) if out && d > g.nearest_m - t.bill_reach_m => {
                    if tick.saturating_sub(g.closed_tick) >= SkewgazeConfig::ticks(t.glean_give_up_s) {
                        let skips = &mut fauna.me.nesting.skips;
                        let slot = (0..skips.len()).min_by_key(|&k| skips[k].until).unwrap_or(0);
                        skips[slot] = crate::nesting::Skip { pod, until: tick + SkewgazeConfig::ticks(t.glean_skip_s) };
                        fauna.me.nesting.glean = None;
                        best = pick(Some(pod));
                        if let Some((_, d2, pod2, _)) = best {
                            fauna.me.nesting.glean = Some(crate::nesting::Glean { pod: pod2, nearest_m: d2, closed_tick: tick });
                        }
                    }
                }
                _ => fauna.me.nesting.glean = Some(crate::nesting::Glean { pod, nearest_m: d, closed_tick: tick }),
            }
        } else {
            fauna.me.nesting.glean = None;
        }
        if let Some((out, _, pod, p)) = best {
            let ready = me.nesting.catch_tick.is_none_or(|c| tick.saturating_sub(c) >= SkewgazeConfig::ticks(t.catch_cooldown_s));
            if !out && ready {
                crate::pods::claim_catch(fauna, pod, provisioning);
                fauna.me.nesting.catch_tick = Some(tick);
            }
            fauna.me.nesting.strike = None;
            // Gleaning from its perch it sits still; otherwise it flies at the pod.
            if !out && me.mobility.perch.is_some() {
                return Some((Actions { forward: 0.0, turn: 0.0, feed: 0.0 }, 0.0, Steer::Search));
            }
            let (a, l) = go(at((p[0], p[1], p[2])), 0.0);
            return Some((a, l, Steer::Search));
        }
    } else {
        fauna.me.nesting.glean = None;
    }
    if daylight >= t.hunt_light_min && hunting {
        // Small animals it sees.
        let prey = fauna.percept(me.id).and_then(|pc| {
            let see = fauna.see();
            pc.tracks[..usize::from(pc.n)]
                .iter()
                .filter(|tr| tr.known && mine(tr.x, tr.z))
                .filter_map(|tr| see.animal_by_id(tr.id).filter(|o| small_prey(&see.config, &me, o)).map(|o| (tr.d_m, *o)))
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)))
                .map(|x| x.1)
        });
        if let Some(o) = prey {
            fauna.me.nesting.strike = Some(o.id);
            let (a, l) = go(at(mouth(&fauna.config, &o)), 0.0);
            return Some((a, l, Steer::Search));
        }
        fauna.me.nesting.strike = None;
        // Fruit: the nearest fruiting crown it sees, outside other pairs' grounds.
        if let Some(p) = fruit_crown(view, fv, &me, fauna.config.founder(Founder::Skewgaze).senses.sight_m, &mine) {
            let (a, l) = go(at(p), 0.0);
            return Some((a, l, Steer::Fruit));
        }
    } else {
        fauna.me.nesting.strike = None;
    }
    // 6. Home: a resident outside its ground flies back.
    if let Some((_, p)) = ground
        && ring.dist2((me.pose.x, me.pose.z), (p.x_m, p.z_m)) > p.r_m * p.r_m
    {
        let (a, l) = go((p.x_m, me.pose.y_m, p.z_m), 0.0);
        return Some((a, l, Steer::Nest));
    }
    // 7. Hungry with nothing found: it ranges on, turning gently.
    if hunting {
        return Some((Actions { forward: 1.0, turn: 0.25, feed: 0.0 }, 0.0, Steer::Roam));
    }
    None
}

/// A skewgaze stranger `me` sees inside the ground `p` held by `hid` (module note): not itself,
/// not its mate, not the residents' own young within [`SkewgazeConfig::young_grace_s`] of
/// fledging, not one already shunning the ground; and when `me` has no mate, not an unpaired
/// grown bird of the other sex (a widowed resident courts it rather than chases it).
#[allow(clippy::too_many_arguments)]
fn stranger_seen(
    fauna: &crate::own::Own<'_>,
    t: &SkewgazeConfig,
    me: &Animal,
    mate: Option<u64>,
    hid: u64,
    p: &Patch,
    ring: cubarium_voxel::WrapM,
    tick: u64,
) -> Option<Animal> {
    let pc = fauna.percept(me.id)?;
    let see = fauna.see();
    let lineage = Founder::Skewgaze.index() as u8;
    let grace = SkewgazeConfig::ticks(t.young_grace_s);
    let mut best: Option<(f64, Animal)> = None;
    for tr in &pc.tracks[..usize::from(pc.n)] {
        if !tr.known || tr.lineage != lineage || tr.id == me.id || Some(tr.id) == mate {
            continue;
        }
        let Some(o) = see.animal_by_id(tr.id).copied() else { continue };
        if ring.dist2((o.pose.x, o.pose.z), (p.x_m, p.z_m)) > p.r_m * p.r_m {
            continue;
        }
        let ours = o.nesting.fledged.is_some_and(|(parent, at)| (parent == hid || Some(parent) == mate || parent == me.id) && tick.saturating_sub(at) < grace);
        let leaving = o.nesting.shun.is_some_and(|(g, until)| g == hid && tick < until);
        let courted = mate.is_none() && mate_of(&see, o.id).is_none() && mature(t, &o) && crate::nesting::female(&o) != crate::nesting::female(me);
        if ours || leaving || courted {
            continue;
        }
        if best.is_none_or(|(d, b)| tr.d_m < d || (tr.d_m == d && o.id < b.id)) {
            best = Some((tr.d_m, o));
        }
    }
    best.map(|b| b.1)
}

/// The nearest crown of a stand hanging fruit within `sight` of `me` whose column `ok` allows,
/// as the point to fly to: the column's centre at the middle of its top foliage slab.
fn fruit_crown(view: &VoxelView<'_>, fv: &FloraView<'_>, me: &Animal, sight: f64, ok: &dyn Fn(f64, f64) -> bool) -> Option<(f64, f64, f64)> {
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let [r0, r1] = crate::near::stands_in_x_band(view, fv.stands, me.pose.x, sight);
    let mut best: Option<(f64, Site, (f64, f64, f64))> = None;
    for s in fv.stands[r0].iter().chain(fv.stands[r1].iter()) {
        if !(s.fruit > 0.0) {
            continue;
        }
        let (x, z) = ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v);
        let d2 = ring.dist2((me.pose.x, me.pose.z), (x, z));
        if d2 > sight * sight || !ok(x, z) {
            continue;
        }
        let (lo, hi) = crate::encounter::crown_slab_m(fv, s, v);
        if best.is_none_or(|(bd, bs, _)| d2 < bd || (d2 == bd && s.site < bs)) {
            best = Some((d2, s.site, (x, 0.5 * (lo + hi), z)));
        }
    }
    best.map(|b| b.2)
}

/// **One caught rimling delivered** (the act's serial pass, after [`crate::pods::PodField::take_one`]):
/// claimed `for_nest` with an empty bill, it goes into body `i`'s bill as cargo; otherwise it is
/// eaten, into its stomach as larva-class prey, its dose into its body.
pub(crate) fn deliver_catch(
    fauna: &mut crate::live::Cx<'_>,
    _view: &VoxelView<'_>,
    _flora: &mut Flora,
    i: usize,
    parcel: crate::pods::Parcel,
    for_nest: bool,
) {
    if for_nest && fauna.animals[i].nesting.bill.is_none() {
        fauna.animals[i].nesting.bill = Some(parcel);
        fauna.ledger_mut().skewgaze.carried += 1;
        return;
    }
    eat_parcel(fauna, i, parcel);
}

/// A rimling eaten by body `i`: into its stomach (booked swallowed), its dose into its body. A
/// head that leaves no room for another of its size is the full event (SKEWGAZE-FILL): its meal
/// ends and its eating latch goes off until its stomach empties to its start.
fn eat_parcel(fauna: &mut crate::live::Cx<'_>, i: usize, parcel: crate::pods::Parcel) {
    fauna.animals[i].dose += parcel.dose;
    crate::step::swallow(fauna, i, Food::Larva, Taken { organic: parcel.organic, mineral: parcel.mineral, energy: parcel.energy });
    if fauna.animals[i].eating && !room_for(&fauna.config, &fauna.animals[i], parcel.organic) {
        crate::step::end_meal(fauna, i);
    }
}

/// The litter at `site` takes `t` (booked), counted in the books' litter.
fn to_litter(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, site: Site, t: Taken) {
    if !(t.organic > 0.0) && !(t.mineral > 0.0) && !(t.energy > 0.0) {
        return;
    }
    let l = fauna.ledger_mut();
    l.book_deposit(flora, site, DepositKind::Litter, t);
    l.skewgaze.litter_organic += t.organic;
}

/// **A skewgaze's death** (the death paths, before the corpse is weighed): its cargo falls to
/// the litter where it died; a ground holder's ground and nest go to its living mate (the
/// widow finishes the brood); with no mate left the nest fails to the litter at the nest.
pub(crate) fn on_death(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, j: usize) {
    if let Some(b) = fauna.animals[j].nesting.bill.take() {
        let site = fauna.animals[j].site;
        to_litter(fauna, flora, site, Taken { organic: b.organic, mineral: b.mineral, energy: b.energy });
        fauna.ledger_mut().skewgaze.cargo_dropped += 1;
    }
    let me = fauna.animals[j];
    let Some(p) = me.nesting.patch else { return };
    let heir = mate_of(fauna, me.id).filter(|&m| m != me.id).and_then(|m| fauna.animals.binary_search_by_key(&m, |a| a.id).ok());
    let nest = fauna.animals[j].nesting.nest.take();
    fauna.animals[j].nesting.patch = None;
    match heir {
        Some(k) if fauna.animals[k].nesting.patch.is_none() && fauna.animals[k].nesting.nest.is_none() => {
            let a = &mut fauna.animals[k];
            a.nesting.patch = Some(Patch { male: None, low_s: 0.0, ..p });
            a.nesting.nest = nest;
            a.nesting.last_brood_tick = me.nesting.last_brood_tick;
            a.nesting.failed_tick = me.nesting.failed_tick;
            fauna.ledger_mut().skewgaze.widowed += 1;
        }
        _ => {
            if let Some(n) = nest {
                fail_nest(fauna, flora, n);
            }
        }
    }
}

/// A nest lost whole: its eggs or chicks to the litter at the nest.
fn fail_nest(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, n: Nest) {
    let t = n.total();
    to_litter(fauna, flora, n.site, t);
    fauna.ledger_mut().skewgaze.young_lost += u64::from(n.count);
}

/// The phase the skewgaze's clock runs on (off the bellwing's nesting phase).
const PHASE: u64 = 5;

/// **The skewgaze's step** (the births' serial lane, every [`SkewgazeConfig::step_s`]; module
/// note): mates refresh and pair, holders' grounds follow their mates and trees, unclaimed pairs
/// claim, holders lay, nests incubate, take deliveries, pay upkeep, starve and fledge, cargo with
/// no chick to feed is eaten, hungry birds bite fruit in reach, and small prey in reach is taken.
pub(crate) fn step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, newborns: &mut Vec<Animal>) {
    let t = fauna.config.skewgaze;
    let tick = fauna.tick;
    let every = SkewgazeConfig::ticks(t.step_s);
    if !cubarium_voxel::cadence::on_phase(tick, every, PHASE) {
        return;
    }
    if !fauna.animals.iter().any(|a| a.founder == Some(Founder::Skewgaze)) {
        return;
    }
    let dt = every as f64 * DT;
    pair_step(fauna, view);
    grounds_step(fauna, view, flora);
    nests_step(fauna, view, flora, dt, newborns);
    fruit_step(fauna, view, flora, dt);
    prey_step(fauna, view, flora);
}

fn members(fauna: &crate::live::Cx<'_>) -> Vec<usize> {
    (0..fauna.animals.len()).filter(|&i| fauna.animals[i].founder == Some(Founder::Skewgaze)).collect()
}

fn index_of(fauna: &crate::live::Cx<'_>, id: u64) -> Option<usize> {
    fauna.animals.binary_search_by_key(&id, |a| a.id).ok()
}

/// Mates near each other refresh their tie; then mature unpaired birds pair by mutual first
/// choice (module note), in body order.
fn pair_step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>) {
    let t = fauna.config.skewgaze;
    let r = rules(&fauna.config);
    let now = fauna.tick;
    let ring = view.config.wrap_m();
    let near2 = t.meet_m * t.meet_m;
    let ms = members(fauna);
    let birds: Vec<Animal> = ms.iter().map(|&i| fauna.animals[i]).collect();
    let mates: Vec<Option<u64>> = birds.iter().map(|a| mate_of(fauna, a.id)).collect();
    // Mates together refresh their tie.
    for (k, a) in birds.iter().enumerate() {
        if let Some(m) = mates[k]
            && a.id < m
            && let Some(o) = birds.iter().find(|o| o.id == m)
            && ring.dist2((a.pose.x, a.pose.z), (o.pose.x, o.pose.z)) <= near2
        {
            for (x, y) in [(a.id, m), (m, a.id)] {
                fauna.side.bonds.entry(x).or_default().note(y, crate::bonds::BondKind::Mate, r.social.pair_level, now, &r, 0);
            }
        }
    }
    // First choices, from the state before any pairing.
    let kin = |fauna: &crate::live::Cx<'_>, id: u64| fauna.side.kin.get(&id).copied().unwrap_or(crate::kin::Kin::founder(id));
    let free = |k: usize| mates[k].is_none() && mature(&t, &birds[k]) && birds[k].nesting.nest.is_none();
    let mut choice: Vec<Option<u64>> = vec![None; birds.len()];
    for k in 0..birds.len() {
        if !free(k) {
            continue;
        }
        let a = &birds[k];
        let ka = kin(fauna, a.id);
        let mut best: Option<(f64, f64, u64)> = None;
        for (q, o) in birds.iter().enumerate() {
            if q == k || !free(q) || crate::nesting::female(o) == crate::nesting::female(a) {
                continue;
            }
            let d2 = ring.dist2((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
            if d2 > near2 {
                continue;
            }
            let rel = crate::kin::relatedness(a.id, &ka, o.id, &kin(fauna, o.id));
            let better = best.is_none_or(|(br, bd, bid)| rel.total_cmp(&br).then(d2.total_cmp(&bd)).then(o.id.cmp(&bid)).is_lt());
            if better {
                best = Some((rel, d2, o.id));
            }
        }
        choice[k] = best.map(|b| b.2);
    }
    for k in 0..birds.len() {
        let Some(b) = choice[k] else { continue };
        let a = birds[k].id;
        if a > b {
            continue;
        }
        let Some(q) = birds.iter().position(|o| o.id == b) else { continue };
        if choice[q] != Some(a) {
            continue;
        }
        if crate::bonds::on_pair(&mut fauna.side.bonds, &r, now, a, b) {
            fauna.ledger_mut().skewgaze.pairings += 1;
            // Two holders: the one with no nest (the higher id when neither has one) gives
            // its ground up, so a pair holds one.
            let (ia, ib) = (ms[k], ms[q]);
            if fauna.animals[ia].nesting.patch.is_some() && fauna.animals[ib].nesting.patch.is_some() {
                let give = if fauna.animals[ib].nesting.nest.is_none() { ib } else { ia };
                if fauna.animals[give].nesting.nest.is_none() {
                    fauna.animals[give].nesting.patch = None;
                }
            }
        }
    }
}

/// **The way round the nest tree's leaves** (step 4 of [`steer_own`]): a flyer cannot pass
/// up or down through a crown's leafy layer (it hangs under one it rises into and lands on
/// one it drops onto, [`crate::flight::move_through_air`]), so a bird with its body on the
/// other side of such a layer of the nest's tree from the nest point flies out past that
/// layer's edge and climbs or drops there, then comes in at the nest's height. The point
/// `(x, z)` one voxel beyond the widest such layer's rim, on the line from the trunk through
/// the bird; `None` when no leafy layer of the tree lies between (it flies straight in).
fn around_crown(fv: &FloraView<'_>, at: &NestAt, me: &Animal, h: f64, v: f64, ring: cubarium_voxel::WrapM) -> Option<(f64, f64)> {
    let stand = fv.stands_on(at.site).iter().find(|s| s.id == at.stand)?;
    let (base, top, nest_y) = (me.pose.y_m, me.pose.y_m + h, at.point[1]);
    let eps = crate::flight::EPS;
    let r_v = fv
        .profile_layers(stand)
        .into_iter()
        .filter(|l| l.kind.bears_foliage() && l.stock > 0.0)
        .filter(|l| {
            let (lo, hi) = (l.cell as f64 * v, (l.cell + 1) as f64 * v);
            // Below it with the nest above it, or above it with the nest below it.
            (base < hi - eps && nest_y >= hi - eps) || (top > lo + eps && nest_y <= lo + eps)
        })
        .map(|l| l.radius_v)
        .max_by(f64::total_cmp)?;
    let r = (r_v + 1.0) * v;
    let (dx, dz) = ring.delta((at.point[0], at.point[2]), (me.pose.x, me.pose.z));
    let d = (dx * dx + dz * dz).sqrt();
    let (ux, uz) = if d > 0.0 { (dx / d, dz / d) } else { (me.pose.heading_rad.sin(), me.pose.heading_rad.cos()) };
    // On a ring, a rim point off its front or back: the far side of the tree.
    ring.canon(at.point[0] + ux * r, at.point[2] + uz * r).or_else(|| ring.canon(at.point[0] - ux * r, at.point[2] - uz * r))
}

/// The crowned vaulttree `id`, if it still stands: its site and nest point.
fn nest_tree(fv: &FloraView<'_>, t: &SkewgazeConfig, id: u64, v: f64) -> Option<NestAt> {
    let s = fv.stands.iter().find(|s| s.id == id)?;
    nest_at(fv, t, s, v)
}

fn nest_at(fv: &FloraView<'_>, t: &SkewgazeConfig, s: &cubarium_voxel_flora::Stand, v: f64) -> Option<NestAt> {
    if s.species != crate::larva::STAND_HOST || s.profile_stage < 1 {
        return None;
    }
    let (lo, hi) = crate::larva::crown_band(fv, s)?;
    let (x, z) = ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v);
    Some(NestAt { stand: s.id, site: s.site, point: [x, lo + t.nest_height_share.clamp(0.0, 1.0) * (hi - lo), z] })
}

/// **The free nest site nearest `(x, z)`** within [`SkewgazeConfig::site_search_m`]: a crowned
/// vaulttree whose ground disc keeps clear of every disc in `held`; the lower site on a tie.
pub fn free_site(view: &VoxelView<'_>, fv: &FloraView<'_>, t: &SkewgazeConfig, held: &[Disc], x: f64, z: f64) -> Option<NestAt> {
    free_site_where(view, fv, t, held, x, z, |_| true)
}

fn free_site_where(
    view: &VoxelView<'_>, fv: &FloraView<'_>, t: &SkewgazeConfig, held: &[Disc],
    x: f64, z: f64, fits: impl Fn(&NestAt) -> bool,
) -> Option<NestAt> {
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let r = t.ground_radius_m;
    let reach2 = t.site_search_m * t.site_search_m;
    let mut best: Option<(f64, NestAt)> = None;
    for s in fv.stands.iter() {
        let Some(n) = nest_at(fv, t, s, v) else { continue };
        let d2 = ring.dist2((x, z), (n.point[0], n.point[2]));
        if d2 > reach2 {
            continue;
        }
        let clear = held.iter().all(|o| {
            let gap = o.r_m + r;
            ring.dist2((o.x_m, o.z_m), (n.point[0], n.point[2])) >= gap * gap
        });
        if clear && best.is_none_or(|(bd, b)| d2 < bd || (d2 == bd && n.site < b.site)) && fits(&n) {
            best = Some((d2, n));
        }
    }
    best.map(|b| b.1)
}

/// The disc of a ground held by `a`.
fn disc_of(a: &Animal) -> Option<Disc> {
    a.nesting.patch.map(|p| Disc { owner: a.id, male: p.male, x_m: p.x_m, z_m: p.z_m, r_m: p.r_m })
}

/// Holders' grounds follow their mates and their trees; then each pair with no ground claims the
/// free site nearest its female (in body order); the lineage's claim map is rebuilt.
fn grounds_step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora) {
    let t = fauna.config.skewgaze;
    let v = view.config.voxel_m;
    let ms = members(fauna);
    // Mates and trees.
    for &i in &ms {
        let Some(p) = fauna.animals[i].nesting.patch else { continue };
        let tree = p.nest_at.and_then(|n| nest_tree(&flora.view(), &t, n.stand, v));
        match tree {
            Some(n) => {
                let male = mate_of(fauna, fauna.animals[i].id);
                fauna.animals[i].nesting.patch = Some(Patch { male, nest_at: Some(NestAt { point: n.point, ..n }), ..p });
            }
            None => {
                fauna.animals[i].nesting.patch = None;
                fauna.ledger_mut().skewgaze.grounds_lost += 1;
                if let Some(n) = fauna.animals[i].nesting.nest.take() {
                    fauna.animals[i].nesting.failed_tick = Some(fauna.tick);
                    fail_nest(fauna, flora, n);
                }
            }
        }
    }
    // Claims by pairs with none.
    let mut discs: Vec<Disc> = ms.iter().filter_map(|&i| disc_of(&fauna.animals[i])).collect();
    let fv = flora.view();
    let mut proposals: Vec<(usize, NestAt)> = Vec::new();
    for &i in &ms {
        let a = fauna.animals[i];
        if a.nesting.patch.is_some() || !crate::nesting::female(&a) || !mature(&t, &a) {
            continue;
        }
        let Some(m) = mate_of(fauna, a.id) else { continue };
        if fauna.animals.iter().any(|o| o.id == m && o.nesting.patch.is_some()) {
            continue;
        }
        if let Some(n) = free_site(view, &fv, &t, &discs, a.pose.x, a.pose.z) {
            proposals.push((i, n));
        }
    }
    for (i, n) in proposals {
        let d = Disc { owner: fauna.animals[i].id, male: mate_of(fauna, fauna.animals[i].id), x_m: n.point[0], z_m: n.point[2], r_m: t.ground_radius_m };
        let ring = view.config.wrap_m();
        let clear = discs.iter().all(|o| {
            let gap = o.r_m + d.r_m;
            ring.dist2((o.x_m, o.z_m), (d.x_m, d.z_m)) >= gap * gap
        });
        if !clear {
            continue;
        }
        discs.push(d);
        fauna.animals[i].nesting.patch = Some(Patch { x_m: d.x_m, z_m: d.z_m, r_m: d.r_m, low_s: 0.0, male: d.male, nest_at: Some(n) });
        fauna.ledger_mut().skewgaze.claims += 1;
    }
    let tick = fauna.tick;
    fauna.claims.set(Founder::Skewgaze, ClaimMap::of(view, discs, tick));
}

/// Laying, incubation, deliveries, chick upkeep, starvation and fledging; then cargo with no
/// chick to feed is eaten.
fn nests_step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, dt: f64, newborns: &mut Vec<Animal>) {
    let t = fauna.config.skewgaze;
    let tick = fauna.tick;
    let ring = view.config.wrap_m();
    let phys = *fauna.config.founder(Founder::Skewgaze);
    let interval = SkewgazeConfig::ticks(t.brood_interval_s);
    let retry = SkewgazeConfig::ticks(t.retry_s);
    for i in members(fauna) {
        let Some(p) = fauna.animals[i].nesting.patch else { continue };
        let Some(at) = p.nest_at else { continue };
        let holder = fauna.animals[i];
        let sc = crate::body::effective_config(&fauna.config, &holder);
        let body_max = sc.body_max;
        // Laying: a holder with a living grown mate, its pair's mother paying.
        if holder.nesting.nest.is_none() {
            let ready = match holder.nesting.failed_tick {
                Some(f) => tick.saturating_sub(f) >= retry,
                None => holder.nesting.last_brood_tick.is_none_or(|b| tick.saturating_sub(b) >= interval),
            };
            let Some(k) = mate_of(fauna, holder.id).and_then(|m| index_of(fauna, m)) else { continue };
            let mate = fauna.animals[k];
            if !ready || !mature(&t, &holder) || !mature(&t, &mate) {
                continue;
            }
            let (mi, fi) = if crate::nesting::female(&holder) { (i, k) } else { (k, i) };
            if !crate::nesting::female(&fauna.animals[mi]) || crate::nesting::female(&fauna.animals[fi]) {
                continue;
            }
            let n = t.clutch();
            let egg = t.egg_fraction * body_max;
            let mother = fauna.animals[mi];
            let floor = t.lay_floor * crate::body::effective_config(&fauna.config, &mother).reserve_of(mother.body);
            if n == 0 || !(egg > 0.0) || mother.reserve - floor < n as f64 * egg {
                continue;
            }
            let paid = crate::step::take_from_reserve(&mut fauna.animals[mi], n as f64 * egg);
            fauna.animals[mi].reproduction.given += paid.organic;
            let mut chicks = [Chick::default(); CHICK_SLOTS];
            let (mut lo, mut lm, mut le) = (paid.organic, paid.mineral, paid.energy);
            for (c, chick) in chicks.iter_mut().enumerate().take(n) {
                let last = c + 1 == n;
                let s = 1.0 / n as f64;
                let (o, m, e) = if last { (lo, lm, le) } else { (paid.organic * s, paid.mineral * s, paid.energy * s) };
                lo -= o;
                lm -= m;
                le -= e;
                *chick = Chick { organic: o, mineral: m, energy: e, dose: 0.0, unfed_s: 0.0 };
            }
            let nest = Nest {
                site: at.site,
                count: n as u32,
                organic: 0.0,
                mineral: 0.0,
                energy: 0.0,
                age_s: 0.0,
                hatched: false,
                unfed_s: 0.0,
                owed: 0.0,
                present: false,
                chicks,
                parents: [fauna.animals[mi].id, fauna.animals[fi].id],
                fledged_any: false,
            };
            let h = &mut fauna.animals[i].nesting;
            h.nest = Some(nest);
            h.last_brood_tick = Some(tick);
            h.failed_tick = None;
            let l = &mut fauna.ledger_mut().skewgaze;
            l.broods += 1;
            l.eggs += n as u64;
            l.paid_organic += paid.organic;
            continue;
        }
        let Some(mut nest) = fauna.animals[i].nesting.nest else { continue };
        nest.age_s += dt;
        if !nest.hatched {
            if nest.age_s >= t.incubation_s {
                nest.hatched = true;
                fauna.ledger_mut().skewgaze.hatched += u64::from(nest.count);
            }
            fauna.animals[i].nesting.nest = Some(nest);
            continue;
        }
        // Deliveries: each parent with cargo within reach of the nest's point, to the hungry
        // chick holding the most matter.
        let yield_ = phys.yield_by_food[Food::Larva.index()].clamp(0.0, 1.0);
        let parents: Vec<usize> = std::iter::once(i).chain(mate_of(fauna, holder.id).and_then(|m| index_of(fauna, m))).collect();
        for k in parents {
            let carrier = fauna.animals[k];
            let Some(b) = carrier.nesting.bill else { continue };
            let point = (at.point[0], at.point[1], at.point[2]);
            if dist3(ring, mouth(&fauna.config, &carrier), point) > t.nest_reach_m {
                continue;
            }
            let n = nest.count as usize;
            let Some(c) = (0..n).filter(|&c| hungry(&t, body_max, &nest, &nest.chicks[c])).max_by(|&a, &b| nest.chicks[a].organic.total_cmp(&nest.chicks[b].organic).then(b.cmp(&a))) else { continue };
            fauna.animals[k].nesting.bill = None;
            let kept = Taken { organic: yield_ * b.organic, mineral: yield_ * b.mineral, energy: yield_ * b.energy };
            let rest = Taken { organic: b.organic - kept.organic, mineral: b.mineral - kept.mineral, energy: b.energy - kept.energy };
            let ch = &mut nest.chicks[c];
            ch.organic += kept.organic;
            ch.mineral += kept.mineral;
            ch.energy += kept.energy;
            ch.dose += b.dose;
            ch.unfed_s = 0.0;
            to_litter(fauna, flora, nest.site, rest);
            let l = &mut fauna.ledger_mut().skewgaze;
            l.deliveries += 1;
            l.delivered_organic += b.organic;
            l.kept_organic += kept.organic;
        }
        // Upkeep and hunger, then starvation and fledging.
        let upkeep = t.chick_upkeep_share.max(0.0) * phys.core.maintenance_per_s * dt;
        let target = t.fledge_fraction * body_max;
        let mut fledged_any = nest.fledged_any;
        let mut c = 0;
        while c < nest.count as usize {
            let ch = nest.chicks[c];
            let burn = (upkeep * ch.organic).min(ch.organic).max(0.0);
            let heat = if ch.organic > 0.0 { ch.energy * burn / ch.organic } else { 0.0 };
            let mut ch = Chick { organic: ch.organic - burn, energy: ch.energy - heat, ..ch };
            {
                let l = fauna.ledger_mut();
                l.respired_out += burn;
                l.respired_maintenance_out += burn;
                l.heat_out += heat;
                l.skewgaze.chick_upkeep_organic += burn;
            }
            if hungry(&t, body_max, &nest, &ch) {
                ch.unfed_s += dt;
            }
            let starved = ch.unfed_s >= t.chick_starve_s || !(ch.organic > 0.0);
            let grown = !starved && ch.organic >= target * (1.0 - 1e-9);
            if starved || grown {
                remove_chick(&mut nest, c);
                if starved {
                    to_litter(fauna, flora, nest.site, Taken { organic: ch.organic, mineral: ch.mineral, energy: ch.energy });
                    fauna.ledger_mut().skewgaze.chicks_starved += 1;
                } else {
                    fledge(fauna, &t, i, &nest, &at, ch, view.config.voxel_m, newborns);
                    fledged_any = true;
                }
                continue;
            }
            nest.chicks[c] = ch;
            c += 1;
        }
        if nest.count == 0 {
            fauna.animals[i].nesting.nest = None;
            // A brood none of whose young fledged failed: the retry wait applies; after one
            // that fledged a young, the interval.
            if !fledged_any {
                fauna.animals[i].nesting.failed_tick = Some(tick);
            }
        } else {
            nest.fledged_any = fledged_any;
            fauna.animals[i].nesting.nest = Some(nest);
        }
    }
    // Cargo with no chick of its pair's to feed is eaten by its carrier.
    for i in members(fauna) {
        let a = fauna.animals[i];
        let Some(b) = a.nesting.bill else { continue };
        let body_max = crate::body::effective_config(&fauna.config, &a).body_max;
        let feeding = holder_of(fauna, &a).and_then(|h| h.nesting.nest).is_some_and(|n| n.hatched && n.count > 0 && n.chicks[..n.count as usize].iter().any(|c| c.organic < t.fledge_fraction * body_max));
        if !feeding {
            fauna.animals[i].nesting.bill = None;
            eat_parcel(fauna, i, b);
            fauna.ledger_mut().skewgaze.cargo_eaten += 1;
        }
    }
}

fn remove_chick(nest: &mut Nest, c: usize) {
    let n = nest.count as usize;
    for k in c..n.saturating_sub(1) {
        nest.chicks[k] = nest.chicks[k + 1];
    }
    if n > 0 {
        nest.chicks[n - 1] = Chick::default();
        nest.count -= 1;
    }
}

/// A grown chick fledges: a body at the nest's point, flying, holding the chick's matter and
/// dose, its pedigree from the nest's parents.
#[allow(clippy::too_many_arguments)]
fn fledge(fauna: &mut crate::live::Cx<'_>, t: &SkewgazeConfig, i: usize, nest: &Nest, at: &NestAt, ch: Chick, v: f64, newborns: &mut Vec<Animal>) {
    let holder = fauna.animals[i];
    let sc = crate::body::effective_config(&fauna.config, &holder);
    let lifespan = fauna.config.founder(Founder::Skewgaze).core.lifespan_median_s;
    let site = at.site;
    let pose = crate::Pose { x: at.point[0], y_m: at.point[1], z: at.point[2], ..crate::Pose::at_site(site, v) };
    let body = (t.fledge_body_share * ch.organic).max(sc.body_min).min(ch.organic);
    let mut young = crate::step::newborn(
        fauna,
        (crate::Species::Frondgrazer, Some(Founder::Skewgaze)),
        (site, pose),
        body,
        Taken { organic: ch.organic, mineral: ch.mineral, energy: ch.energy },
        lifespan,
        Some(holder.temperament),
    );
    young.dose = ch.dose;
    young.mobility.mode = crate::MobilityMode::Fly;
    young.mobility.perch = None;
    // Its parents: the holder's id is the one the residents tolerate it by.
    young.nesting.fledged = Some((holder.id, fauna.tick));
    let [mo, fa] = nest.parents;
    let kin_of = |fauna: &crate::live::Cx<'_>, id: u64| fauna.side.kin.get(&id).copied();
    let (km, kf) = (kin_of(fauna, mo), kin_of(fauna, fa));
    let kin = crate::kin::Kin::of_birth(young.id, (mo, km.as_ref()), Some((fa, kf.as_ref())));
    fauna.side.kin.insert(young.id, kin);
    newborns.push(young);
    let l = &mut fauna.ledger_mut().skewgaze;
    l.fledged += 1;
    l.fledged_organic += ch.organic;
}

/// Hungry awake birds bite fruit within their bill's reach (a stand's crown or a vine's fruit):
/// a bite of the gut's rate over the step, as far as the stomach has room.
fn fruit_step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, dt: f64) {
    let t = fauna.config.skewgaze;
    let phys = *fauna.config.founder(Founder::Skewgaze);
    for i in members(fauna) {
        let a = fauna.animals[i];
        if !a.eating || a.state == crate::State::Asleep || a.attached.is_some() {
            continue;
        }
        let room = (phys.gut.capacity(a.body) - a.stomach.organic()).max(0.0);
        let bite = (phys.gut.bite_per_body_s * a.body * dt).min(room);
        if !(bite > 0.0) {
            continue;
        }
        let p = mouth(&fauna.config, &a);
        let found = crate::flight::fruit_source_in_reach(view, &flora.view(), p, t.bill_reach_m, Some(None));
        let Some((source, _, place)) = found else { continue };
        let taken = match source {
            crate::Bloom::Stand(site) => flora.take_stand_fruit_in(site, place, bite),
            crate::Bloom::Vine(_) => {
                let faces: Vec<_> = crate::flight::vine_patch(view, &flora.view(), p, t.bill_reach_m, cubarium_voxel_flora::SpurPhase::Fruit)
                    .into_iter()
                    .map(|r| r.face)
                    .collect();
                flora.take_fruit_patch(&faces, bite)
            }
        };
        let Some(taken) = taken else { continue };
        let taken = fauna.ledger_mut().book_eaten(taken, Food::Fruit);
        {
            let l = fauna.ledger_mut();
            l.eaten_by_founder_food[Founder::Skewgaze.index()][Food::Fruit.index()] += taken.organic;
            l.bites_by_founder[Founder::Skewgaze.index()] += 1;
            l.bites_by_founder_food[Founder::Skewgaze.index()][Food::Fruit.index()] += 1;
            l.skewgaze.fruit_bites += 1;
            l.skewgaze.fruit_organic += taken.organic;
        }
        crate::step::swallow(fauna, i, Food::Fruit, taken);
    }
}

/// A bird flying at small prey takes it when its mouth is within reach and its catch clock
/// allows: the prey is killed and eaten (as far as its stomach has room; the rest lies as its
/// remains), booked as a kill by the skewgaze.
fn prey_step(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora) {
    let t = fauna.config.skewgaze;
    let tick = fauna.tick;
    let ring = view.config.wrap_m();
    let hunters: Vec<(u64, u64)> = members(fauna).into_iter().filter_map(|i| fauna.animals[i].nesting.strike.map(|p| (fauna.animals[i].id, p))).collect();
    for (hid, pid) in hunters {
        let (Some(i), Some(j)) = (index_of(fauna, hid), index_of(fauna, pid)) else { continue };
        let (me, o) = (fauna.animals[i], fauna.animals[j]);
        let ready = me.nesting.catch_tick.is_none_or(|c| tick.saturating_sub(c) >= SkewgazeConfig::ticks(t.catch_cooldown_s));
        if !ready || !hunts(&fauna.config, &me) || !small_prey(&fauna.config, &me, &o) {
            continue;
        }
        if dist3(ring, mouth(&fauna.config, &me), mouth(&fauna.config, &o)) > t.bill_reach_m {
            continue;
        }
        fauna.animals[i].nesting.catch_tick = Some(tick);
        fauna.animals[i].nesting.strike = None;
        crate::step::kill_into(fauna, flora, j, crate::Departure::Killed { by: Founder::Skewgaze }, Some(view), Some(hid));
        fauna.ledger_mut().skewgaze.prey_taken += 1;
    }
}

/// The two aloft poses must both fit before founding imports either bird.
fn pair_poses(view: &VoxelView<'_>, phys: &crate::FounderPhysiology, site: &NestAt) -> Option<[crate::Pose; 2]> {
    let flight = phys.flight?;
    if phys.counted() || phys.glider.is_some() {
        return None;
    }
    let (body, _) = crate::StartingStores::FULL.resolve(&phys.core)?;
    let at = |direction| {
        let (x, z) = view.config.wrap_m().canon(site.point[0] + direction * phys.adult_width_m, site.point[2])?;
        let pose = crate::Pose { x, z, heading_rad: 0.0, y_m: site.point[1] };
        crate::flight::placement(view, phys, &flight, body, &pose)?;
        Some(pose)
    };
    Some([at(-1.0)?, at(1.0)?])
}

/// A free crowned tree anywhere on the map near which both arriving birds fit.
pub fn arrival_site(fauna: &crate::Fauna, world: &cubarium_voxel::World, flora: &Flora) -> Option<NestAt> {
    let view = world.view();
    let c = view.config;
    let (w, d) = (f64::from(c.width) * c.voxel_m, f64::from(c.depth) * c.voxel_m);
    let t = SkewgazeConfig { site_search_m: w.hypot(d), ..fauna.config().skewgaze };
    let held = crate::nesting::held_discs(fauna.animals().iter(), Founder::Skewgaze);
    let phys = fauna.config().founder(Founder::Skewgaze);
    free_site_where(&view, &flora.view(), &t, &held, w / 2.0, d / 2.0, |site| pair_poses(&view, phys, site).is_some())
}

/// A bonded pair at the nearest free crowned tree within the site search radius.
/// The female holds the nest ground. If either bird cannot fit, no pair is imported.
pub fn found_pair(fauna: &mut crate::Fauna, world: &cubarium_voxel::World, flora: &Flora, x: f64, z: f64) -> Option<[u64; 2]> {
    let view = world.view();
    let t = fauna.config().skewgaze;
    let phys = fauna.config().founder(Founder::Skewgaze);
    let held = crate::nesting::held_discs(fauna.animals().iter(), Founder::Skewgaze);
    let site = free_site_where(&view, &flora.view(), &t, &held, x, z, |site| pair_poses(&view, phys, site).is_some())?;
    let poses = pair_poses(&view, phys, &site)?;
    let mut ids = [0u64; 2];
    for (id, pose) in ids.iter_mut().zip(poses) {
        // IntroduceAloft reads the same placement and stores, with no occupancy check.
        assert!(fauna.apply(world, crate::Command::IntroduceAloft {
            pose, founder: Founder::Skewgaze, stores: crate::StartingStores::FULL,
        }), "preflighted skewgaze aloft placement");
        *id = fauna.view().ledger.births - 1;
    }
    let [f, m] = ids;
    let r = rules(fauna.config());
    let now = fauna.view().tick;
    let disc = Patch { x_m: site.point[0], z_m: site.point[2], r_m: t.ground_radius_m, low_s: 0.0, male: Some(m), nest_at: Some(site) };
    fauna.lane(|cx| {
        crate::bonds::on_pair(&mut cx.side.bonds, &r, now, f, m);
        if let Some(i) = index_of(cx, f) {
            cx.animals[i].nesting.female = Some(true);
            cx.animals[i].nesting.patch = Some(disc);
        }
        if let Some(i) = index_of(cx, m) {
            cx.animals[i].nesting.female = Some(false);
        }
    });
    Some(ids)
}

/// Live pairs, held nest grounds, active nests and hatched chicks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Census {
    pub pairs: u64,
    pub grounds: u64,
    pub nests: u64,
    pub chicks: u64,
}

pub fn census(fauna: &crate::Fauna) -> Census {
    let mut out = Census::default();
    for a in fauna.animals().iter().filter(|a| a.founder == Some(Founder::Skewgaze)) {
        if mate_of(fauna, a.id).is_some_and(|mate| mate > a.id && mate_of(fauna, mate) == Some(a.id)) {
            out.pairs += 1;
        }
        out.grounds += u64::from(a.nesting.patch.is_some_and(|p| p.nest_at.is_some()));
        if let Some(n) = a.nesting.nest {
            out.nests += 1;
            if n.hatched {
                out.chicks += u64::from(n.count);
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "skewgaze_tests.rs"]
mod tests;
