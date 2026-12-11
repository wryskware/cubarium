//! Step 5, the act: motion, feeding, strikes, hits, kills and climbing.
//!
//! **ECS-S4: the act in component mode** (`design/fauna-ecs-plan-2026-10-19.md` §2 row 7).
//! Two passes:
//! 1. **Motion, in parallel** ([`act`]'s [`Bodies::each_body`] pass): every body's act up to
//!    the point where it touches the plants or another body — a rider's stillness, a groomer
//!    held in contact, a walker's sprint gate, motor cost, sweep, ledges, jump and wall climb,
//!    a flyer's flush, takeoff, flight and landing — on its own body (`Own.me`, the body the
//!    iterator hands out), its own side entries ([`crate::side::Sides`], staged) and claims for the
//!    ledger, the tap and its flush entry. It reads the layer **as the act began** (the
//!    roster, the side maps) and the plants as they stood before anyone fed.
//! 2. **The rest, serially in id order** (a lane over the components, ECS-S8a: `crate::live`):
//!    every flyer's flush entry first (ASTRA-FIX-1 D2), then each body's side entries and claims,
//!    then its [`Tail`] — a walker's bite on its due tick (a strike's start or a mouthful
//!    through the plant layer's `take_*`), a strike's windup or lunge ([`strike_tick`]), a
//!    flyer's sip, a glider's whole act (not yet ported), the pollen brush and the speed
//!    record. Two eaters on one stock keep the first-come order of their ids; strike
//!    outcomes stay [`Hit`] events applied after the act (`step::finish`).
//!
//! **ACT-TAILS:** the reads of a walker's bite (no hunter, no hand picker) and a flyer's sip
//! are made in pass 1 ([`plan_tail`]); pass 2 takes such a plan's withdrawal and books only
//! when the plants' change list says nothing the search read has moved since ([`Fresh`]), and
//! otherwise searches again at the body's turn, so the world is pass 2's alone.

use super::*;
#[cfg(feature = "profile")]
use crate::act_profile::{self as ap, Stage};
use crate::own::{Own, Claim, claim};

#[cfg(test)]
#[path = "act_tails_tests.rs"]
mod tails_tests;
#[cfg(test)]
#[path = "sip_scan_tests.rs"]
mod sip_scan_tests;
#[cfg(test)]
#[path = "act_prey_tests.rs"]
mod prey_tests;

/// What one body's act leaves for the serial pass, after its parallel motion.
pub(super) struct Acted {
    /// Its staged side state ([`Own::take_side`]) and the kinds it wrote.
    side: (Option<Box<crate::side::Sides>>, crate::side::Kinds),
    claims: Vec<Claim>,
    /// A flyer's flush entry when its motion changed it (`Some(None)`: ended), applied for
    /// every body before any tail ([`act`]).
    flush: Option<Option<crate::flush::Flush>>,
    /// Its pose as the act began (the pollen brush and the speed record).
    before: crate::Pose,
    tail: Tail,
    /// ACT-TAILS: its tail's search, made in the parallel pass ([`plan_tail`]).
    plan: Option<Plan>,
}

/// The serial part of one body's act (module note, pass 2).
pub(super) enum Tail {
    /// A rider, or a body held in grooming contact: nothing else this tick, and not a mover
    /// (no pollen brush, no speed record).
    Still,
    /// The act is done.
    Done,
    /// A walker's strike windup or lunge ([`strike_tick`]).
    Strike(crate::Hunter),
    /// A walker's bite on its due tick, from the post-motion mouth: a strike's start, or a
    /// mouthful ([`founder_feed`]); `walked` when its sweep delivered forward motion.
    Feed { manifest: crate::Manifest, geometry: crate::Body, feed: f64, walked: bool },
    /// A flyer's sip ([`flyer_sip`]), then its state: `Cropping`, or `otherwise`.
    Sip { manifest: crate::Manifest, shape: crate::flight::Shape, feed: f64, otherwise: State },
    /// A glider's whole act ([`glider::glider_act`]), on the live layer.
    Glider(crate::Glider),
}

/// Step 5: resolve each founder's held actions. A body with no lineage rests.
///
/// Component mode (module note): the motion pass over the bodies, then the serial pass in id
/// order on the roster, then every rider carried to its host.
#[allow(clippy::too_many_arguments)]
pub(super) fn act(
    fauna: &mut FaunaCore,
    bodies: &mut Bodies<'_, '_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    seed: u64,
    tick: u64,
    sky: &Sky,
    hits: &mut Vec<Hit>,
) {
    #[cfg(feature = "profile")]
    let prepare_timer = ap::wall(Stage::Prepare);
    let threads = fauna.pool_threads.max(1);
    // FLUSH: the bodies a flyer may sense coming at it, the hunters (indices into the roster
    // the motion pass reads: no body leaves during the act).
    let roster = bodies.roster();
    let hunters: Vec<usize> = (0..roster.len())
        .filter(|&k| {
            let o = &roster[k];
            o.attached.is_none() && o.founder.is_some_and(|f| fauna.config.founder(f).active_hunter().is_some())
        })
        .collect();
    // ACT-TAILS: the feeding tails' searches are made in the parallel pass, on the plants as
    // the act began, when the plants' change list can say what the serial pass moved since
    // ([`Fresh`]); a vine sip's only when the blooms are already cut (a take builds nothing).
    let start = flora.view().touch_cursor();
    let planning = flora.view().touched_since(start).is_some_and(|t| t.is_empty());
    #[cfg(test)]
    let planning = planning && !tails_tests::PLAN_OFF.with(|c| c.get());
    let sips = planning && {
        let fv = flora.view();
        fv.cover.face_count() == 0 || fv.cover.indexed_for(fv.config)
    };
    #[cfg(feature = "profile")]
    drop(prepare_timer);
    #[cfg(feature = "profile")]
    let motion_timer = ap::wall(Stage::MotionWall);
    let acted = {
        let plants: &Flora = flora;
        let hunters = &hunters;
        bodies.each_body_balanced(fauna, threads, |fz, a, out: &mut crate::ecs::Emit<'_, Acted>| {
            let Ok(i) = fz.animals.binary_search_by_key(&a.id, |b| b.id) else {
                return;
            };
            let mut o = Own::frozen(*fz, i);
            #[cfg(feature = "profile")]
            let _context = ap::Context::enter(o.me.founder);
            #[cfg(feature = "profile")]
            let motion = ap::start(Stage::Motion, o.me.founder);
            let before = o.me.pose;
            let mut flush = None;
            let tail = act_motion(&mut o, view, plants, sky, hunters, &mut flush);
            #[cfg(feature = "profile")]
            ap::body(&o.me, &o.config, matches!(tail, Tail::Still));
            #[cfg(feature = "profile")]
            drop(motion);
            let plan = plan_tail(&o, view, plants, &tail, planning, sips);
            *a = *o.me;
            out.push(Acted { side: o.take_side(), claims: std::mem::take(&mut o.claims), flush, before, tail, plan });
        })
    };
    // ASTRA-FIX-1 D2: every mover's flush entry, in id order, before any tail. A strike's
    // escape readout (`flush::fled`) reads the prey's flush as its motion left it, as its
    // contact reads its pose, whichever of the two has the lower id. (It was the body's own
    // claim, applied at its turn, so a lower-id hunter read a higher-id flyer's old entry.)
    // ECS-S8a: the serial pass in a lane, on the components, in id order; then the riders.
    #[cfg(feature = "profile")]
    drop(motion_timer);
    #[cfg(feature = "profile")]
    let _serial = ap::wall(Stage::SerialWall);
    bodies.lane(fauna, |fauna| {
        let mut acted = acted;
        // Colony P1 (J-WOOD-MEAT): the tick's strike intents, drained here — the first a hunter
        // asked for, resolved at its turn in this id-order pass, so its strike starts, lands and
        // is dodged in serial order with the wildlife's.
        #[cfg(feature = "profile")]
        let flush_timer = ap::wall(Stage::Flush);
        let intents = colony_intents(fauna);
        for (id, acted) in &mut acted {
            let id = *id;
            match acted.flush.take() {
                Some(Some(f)) => {
                    fauna.side.flushes.insert(id, f);
                }
                Some(None) => {
                    fauna.side.flushes.remove(&id);
                }
                None => {}
            }
        }
        #[cfg(feature = "profile")]
        drop(flush_timer);
        let mut fresh = Fresh::new(flora, view, start, planning, fauna.ledger.eaten_remains_organic);
        for (id, acted) in acted {
            let Ok(i) = fauna.animals.binary_search_by_key(&id, |a| a.id) else {
                continue;
            };
            act_serial(fauna, view, flora, seed, tick, sky, hits, i, acted, &mut fresh);
            // RS-SEAMS: its catch claims on pods, at its turn in id order.
            resolve_pod_catches(fauna, view, flora, id);
            if let Some(&prey) = intents.get(&id)
                && let Ok(i) = fauna.animals.binary_search_by_key(&id, |a| a.id)
            {
                #[cfg(feature = "profile")]
                let _strike = ap::start(Stage::ColonyStrike, fauna.animals[i].founder);
                colony_strike(fauna, i, view, prey);
            }
        }
        // RS-SEAMS: a claim whose hunter did not act this tick (gone from the roster) is stale.
        fauna.pod_catches.clear();
        #[cfg(feature = "profile")]
        let _carry = ap::wall(Stage::Carry);
        carry_riders(fauna);
    });
}

/// **Hunter `id`'s catch claims on pods** (RS-SEAMS, [`crate::pods::PodCatch`]), in the order
/// they were claimed, at its turn of the act's serial pass: each takes one head out of its pod
/// ([`crate::pods::PodField::take_one`]; a pod emptied or deleted before this turn gives
/// nothing), books it and hands the parcel to [`crate::skewgaze::deliver_catch`]. A hunter no
/// longer in the lane takes nothing.
fn resolve_pod_catches(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, id: u64) {
    if fauna.pod_catches.is_empty() {
        return;
    }
    let mut mine = Vec::new();
    fauna.pod_catches.retain(|c| {
        let it = c.hunter == id;
        if it {
            mine.push(*c);
        }
        !it
    });
    for c in mine {
        let Ok(i) = fauna.animals.binary_search_by_key(&id, |a| a.id) else { return };
        let Some(parcel) = fauna.pods.take_one(c.pod) else { continue };
        // RS-RIMLING: booked by the eater, every currency (`RimlingBooks::adults_caught`).
        crate::pods::book_catch(&mut fauna.ledger_mut().rimling, crate::pods::CAUGHT_HUNTER, parcel);
        crate::skewgaze::deliver_catch(fauna, view, flora, i, parcel, c.for_nest);
    }
}

/// One body's motion (pass 1), on its own body and the layer as the act began.
/// A flyer's changed flush entry goes to `flush` (see [`Acted::flush`]).
pub(super) fn act_motion(
    o: &mut Own<'_>,
    view: &VoxelView<'_>,
    flora: &Flora,
    sky: &Sky,
    hunters: &[usize],
    flush: &mut Option<Option<crate::flush::Flush>>,
) -> Tail {
    let founder = o.me.founder;
    // A rider has no motion, feeding or strike of its own (parasite §2): it is alive
    // this tick and still, and is carried after the act.
    if o.me.attached.is_some() {
        if let Some(f) = founder {
            founder_tick(o, f);
        }
        o.me.speed_m_s = 0.0;
        o.me.still_ticks = o.me.still_ticks.saturating_add(1);
        return Tail::Still;
    }
    // Contact owns this body's act even between controller samples. The post-act
    // grooming pass checks again after every host has moved and all strikes landed.
    // (`holding` reads the body's roster row: its own body is unchanged so far.)
    if crate::groom::holding(o, o.i, view) {
        o.me.state = State::Resting;
        o.me.speed_m_s = 0.0;
        o.me.still_ticks = o.me.still_ticks.saturating_add(1);
        if let Some(f) = founder {
            founder_tick(o, f);
            crate::gait::rest_own(o, f);
        }
        return Tail::Still;
    }
    let (flyer, glider) = founder.map_or((None, None), |f| (o.config.founder(f).flight, o.config.founder(f).glider));
    match (flyer, glider) {
        (Some(flight), _) => flyer_motion(o, view, flora, sky, flight, hunters, flush),
        (None, Some(g)) => Tail::Glider(g),
        (None, None) => {
            if o.me.state == State::Asleep {
                // No movement, no feeding; the founder's tick is still counted alive.
                if let Some(f) = founder {
                    founder_tick(o, f);
                }
                Tail::Done
            } else if founder.is_some() {
                founder_motion(o, view)
            } else {
                o.me.state = State::Resting;
                Tail::Done
            }
        }
    }
}

/// One body's serial pass (pass 2), on the live roster: its side entries and claims, its
/// tail, a walker's base, the pollen brush and the speed record.
#[allow(clippy::too_many_arguments)]
pub(super) fn act_serial(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    seed: u64,
    tick: u64,
    sky: &Sky,
    hits: &mut Vec<Hit>,
    i: usize,
    acted: Acted,
    fresh: &mut Fresh,
) {
    #[cfg(feature = "profile")]
    let _context = ap::Context::enter(fauna.animals[i].founder);
    #[cfg(feature = "profile")]
    let _body = ap::nested(Stage::SerialBody);
    #[cfg(feature = "profile")]
    let claims_timer = ap::nested(Stage::Claims);
    let Acted { side, claims, flush: _, before, tail, plan } = acted;
    if let (Some(s), kinds) = side {
        let id = fauna.animals[i].id;
        s.apply(&mut fauna.side, id, kinds);
    }
    for c in claims {
        c(fauna);
    }
    #[cfg(feature = "profile")]
    drop(claims_timer);
    let walker = fauna.animals[i].founder.is_none_or(|f| {
        let phys = fauna.config.founder(f);
        phys.flight.is_none() && phys.glider.is_none()
    });
    #[cfg(feature = "profile")]
    let tail_timer = match &tail {
        Tail::Glider(_) => ap::nested(Stage::Glider),
        Tail::Feed { .. } => ap::nested(Stage::FeedTail),
        _ => None,
    };
    match (tail, plan) {
        (Tail::Still, _) => return,
        (Tail::Done, _) => {}
        (Tail::Glider(g), plan) => {
            // A glider on its feet bites as a walker does, the field's sward too.
            fresh.field_bitten = true;
            let prey = planned_prey(fauna, i, plan);
            glider::glider_act(fauna, view, flora, seed, tick, sky, hits, g, i, prey)
        }
        (Tail::Sip { manifest, shape, feed, otherwise }, plan) => {
            let founder = fauna.animals[i].founder.expect("a founder body");
            let phys = *fauna.config.founder(founder);
            let fed = match plan {
                Some(Plan::Sip(p)) if fresh.holds(flora, &p.region, fauna.ledger.eaten_remains_organic) && fauna.animals[i] == p.me => {
                    #[cfg(feature = "profile")]
                    let _planned = ap::nested(Stage::Planned);
                    #[cfg(test)]
                    tails_tests::count(true);
                    #[cfg(debug_assertions)]
                    debug_assert_eq!(
                        p.found,
                        sip_search(&flora.view(), view, &fauna.animals[i], &manifest, &phys, shape, feed),
                        "ACT-TAILS: a fresh sip plan is the serial search"
                    );
                    sip_take(fauna, i, view, flora, &manifest, &phys, shape, feed, p.found)
                }
                plan => {
                    #[cfg(feature = "profile")]
                    if plan.is_some() {
                        drop(ap::nested(Stage::Stale));
                    }
                    #[cfg(test)]
                    if plan.is_some() {
                        tails_tests::count(false);
                    }
                    let _ = plan;
                    flyer_sip(fauna, i, view, flora, &manifest, &phys, shape, feed)
                }
            };
            fauna.animals[i].state = if fed { State::Cropping } else { otherwise };
        }
        (Tail::Feed { manifest, geometry, feed, walked }, Some(Plan::Feed(p))) => {
            let founder = fauna.animals[i].founder.expect("a founder body");
            let phys = *fauna.config.founder(founder);
            // The plan's colony guard, asked again of the live colonies (a claim may have
            // moved one): cheap, and the only part of the search the plants' list cannot vouch for.
            let guard_holds = |fauna: &crate::live::Cx<'_>, flora: &Flora| match &p.found {
                Found::Bite(s) => crate::colony::guard_of(fauna, &flora.view(), s.meal, founder) == s.guard,
                _ => true,
            };
            let fed = if fresh.holds(flora, &p.region, fauna.ledger.eaten_remains_organic) && fauna.animals[i] == p.me && guard_holds(fauna, flora) {
                #[cfg(feature = "profile")]
                let _planned = ap::nested(Stage::Planned);
                #[cfg(test)]
                tails_tests::count(true);
                let FeedPlan { found, site_y, fragment, .. } = *p;
                #[cfg(debug_assertions)]
                {
                    let live = feed_gate(&fauna.animals[i], view, &manifest, feed).map(|(pose, site_y)| {
                        let cols = body::mouth_columns(view, &pose, &geometry);
                        bite_search(&*fauna, &flora.view(), view, &fauna.animals[i], &cols, site_y, &geometry, &manifest, &phys, feed)
                    });
                    let planned = match &found {
                        Found::Refused => None,
                        Found::Nothing => Some(None),
                        Found::Bite(s) => Some(Some(s.clone())),
                    };
                    debug_assert_eq!(planned, live, "ACT-TAILS: a fresh bite plan is the serial search");
                }
                match found {
                    Found::Refused | Found::Nothing => false,
                    Found::Bite(s) => {
                        fresh.field_bitten |= matches!(s.meal, body::Meal::Field { .. });
                        bite_take(fauna, i, view, flora, &manifest, &phys, site_y, Some(s), fragment)
                    }
                }
            } else {
                #[cfg(feature = "profile")]
                drop(ap::nested(Stage::Stale));
                #[cfg(test)]
                tails_tests::count(false);
                fresh.field_bitten = true;
                founder_feed(fauna, i, view, flora, &manifest, &geometry, &phys, feed)
            };
            // As [`founder_tail`] leaves a body that is no hunter.
            fauna.animals[i].state = if fed {
                State::Cropping
            } else if walked {
                State::Walking
            } else {
                State::Resting
            };
        }
        (t, plan) => {
            if matches!(t, Tail::Feed { .. }) {
                fresh.field_bitten = true;
            }
            let prey = planned_prey(fauna, i, plan);
            founder_tail(fauna, i, view, flora, seed, tick, hits, t, prey)
        }
    }
    #[cfg(feature = "profile")]
    drop(tail_timer);
    #[cfg(feature = "profile")]
    let _post = ap::nested(Stage::Post);
    let v = view.config.voxel_m;
    if walker {
        // A walker's base is the top of its support face (F1).
        let a = &mut fauna.animals[i];
        a.pose.y_m = crate::surface_m(a.site.y, v);
    }
    // SEEDPORTER-POLLEN: pollen brushes off a body that carries it onto the vine flowers
    // it moved into touch with.
    if fauna.animals[i].founder.is_some_and(|f| fauna.config.founder(f).pollen_by_contact) {
        brush_pollen(fauna, view, flora, &before, i);
    }
    // What the body did, for the senses of others (predation §2.2): its ground speed
    // this tick, and how long it has been still.
    let ring = view.config.wrap_m();
    let length = crate::body_of(&fauna.config, &fauna.animals[i]).map_or(v, |b| b.length_m);
    let still_speed = fauna.config.predation.still_speed_bl_per_s * length;
    let a = &mut fauna.animals[i];
    let (dx, dz) = ring.delta((before.x, before.z), (a.pose.x, a.pose.z));
    let speed = (dx * dx + dz * dz).sqrt() / DT;
    a.speed_m_s = if speed.is_finite() { speed } else { 0.0 };
    if a.speed_m_s > still_speed {
        a.still_ticks = 0;
    } else {
        a.still_ticks = a.still_ticks.saturating_add(1);
    }
}

/// A [`PreyPlan`]'s scan when the lane can use it ([`PreyPlan::fresh`]).
fn planned_prey(fauna: &crate::live::Cx<'_>, i: usize, plan: Option<Plan>) -> Option<Option<u64>> {
    match plan {
        Some(Plan::Prey(p)) => p.fresh(fauna, i),
        _ => None,
    }
}

/// **ACT-TAILS: a feeding tail's search, made in the parallel pass.** A walker's bite and a
/// flyer's sip read the plants, their own body and (a bite) the colonies, then write. The
/// reads are the costly part, so the motion pass makes them for every body on the layer as
/// the act began ([`plan_tail`]); the serial pass, in id order, takes the plan's withdrawal
/// and books ([`bite_take`], [`sip_take`]) when nothing the search read has moved since
/// ([`Fresh::holds`], the body itself unchanged, a bite's colony guard the same), and
/// otherwise searches again, serially, as before. Either way the take is the serial one's,
/// on the same inputs, so the world is the same.
pub(super) enum Plan {
    Feed(Box<FeedPlan>),
    Sip(Box<SipPlan>),
    Prey(Box<PreyPlan>),
}

/// **ACT-LANE: a hunter's capsule scan, made in the parallel pass** ([`prey_in_capsule_as`]):
/// a walking hunter's feed tail ([`founder_tail`]) and a glider's catch ([`glider::glider_act`])
/// read every body, the costliest read of the serial lane. The plan scans the others as the
/// act began (as every walker's motion sees them) from the body as its motion left it. The
/// lane uses it while the body is unchanged and the prey found is still in the roster (no
/// strike on a body that is gone), and otherwise scans again at the body's turn. Unlike a
/// feeding plan it is not the lane's scan: a prey that moved in the lane since is judged where
/// it stood.
pub(super) struct PreyPlan {
    me: Animal,
    prey: Option<u64>,
}

impl PreyPlan {
    /// The planned scan's answer, or `None` when the lane must scan again.
    fn fresh(&self, fauna: &crate::live::Cx<'_>, i: usize) -> Option<Option<u64>> {
        let ok = fauna.animals[i] == self.me && self.prey.is_none_or(|p| fauna.animals.binary_search_by_key(&p, |a| a.id).is_ok());
        #[cfg(feature = "profile")]
        if !ok {
            drop(ap::nested(Stage::PreyStale));
        }
        #[cfg(test)]
        prey_tests::count(ok);
        ok.then_some(self.prey)
    }
}

/// A walker's planned bite.
pub(super) struct FeedPlan {
    /// The body as the search read it.
    me: Animal,
    site_y: u32,
    found: Found,
    region: Region,
    /// A littershredder's litter meal: the ground's length and the faces its meal fragments
    /// ([`cubarium_voxel_flora::Flora::litter_fragment_reach`]), read with the search.
    fragment: Option<(usize, Vec<u32>)>,
}

/// What a planned bite found.
pub(super) enum Found {
    /// [`feed_gate`] refused it: nothing is read or written.
    Refused,
    /// The mouth holds nothing of its diet.
    Nothing,
    Bite(BiteSearch),
}

/// A flyer's planned sip.
pub(super) struct SipPlan {
    me: Animal,
    found: SipFound,
    region: Region,
}

/// **Everything of the plants a search may have read**, for [`Fresh::clean`]: the columns it
/// read by site (a mouth's columns, or every column of a sip's reach, any height), the stands
/// the reach index offered it (`None`: the index was missing and it read them all), the
/// vine blooms whose faces it summed, and whether it read the ground-cover field.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Region {
    cols: Vec<(u32, u32)>,
    stands: Option<Vec<u32>>,
    blooms: Vec<cubarium_voxel_flora::Face>,
    field: bool,
    /// REMAINS: whether a dead body was in its mouth's reach (a diet with carrion in it).
    remains: bool,
}

impl Region {
    /// Nothing of the plants: a search the body's own state refused before it looked.
    fn none() -> Region {
        Region { stands: Some(Vec::new()), ..Region::default() }
    }

    /// Add the column `(x, z)` and the stands the reach index lists at it.
    fn column(&mut self, fv: &cubarium_voxel_flora::FloraView<'_>, view: &VoxelView<'_>, x: u32, z: u32) {
        let c = view.config;
        #[cfg(test)]
        crate::flight::sip_work::column();
        self.cols.push((x, z));
        match (&mut self.stands, fv.stands_near(i64::from(x), z, c.width, c.depth)) {
            (Some(near), Some(at)) => near.extend(at),
            _ => self.stands = None,
        }
    }

    fn sorted(mut self) -> Region {
        if let Some(near) = &mut self.stands {
            near.sort_unstable();
            near.dedup();
        }
        self.cols.sort_unstable();
        self.cols.dedup();
        self
    }

    /// A bite's: the mouth's columns ([`bite_search`] reads the ground and the fungi on them,
    /// and the stands and field cells whose discs reach them), and the field when a cover
    /// the diet eats could be there.
    fn mouth(fv: &cubarium_voxel_flora::FloraView<'_>, view: &VoxelView<'_>, cols: &[(i64, u32)], diet: crate::Diet, remains: &[crate::Remains], site_y: u32, left: Option<crate::Founder>) -> Region {
        let mut r = Region::none();
        let width = i64::from(view.config.width);
        for &(x, z) in cols {
            r.column(fv, view, x.rem_euclid(width) as u32, z);
        }
        r.field = !fv.field.is_empty()
            && cubarium_voxel_flora::Species::ALL
                .iter()
                .any(|&sp| fv.config.species(sp).ground_cover && diet.accepts(fv.config.species(sp).trophic));
        r.remains = diet.eats(Food::Carrion) && body::mouth_remains(remains, view, cols, site_y, left).is_some();
        r.sorted()
    }

    /// A sip's: every column within `reach` of the mouth's point `p` and one more on each side
    /// ([`crate::flight::sip_in_reach`] reads the stands the index lists there and the vine
    /// faces of their solid cells), and the blooms of the vine faces in reach (their flowers'
    /// nectar is the patch's stock).
    fn reach(fv: &cubarium_voxel_flora::FloraView<'_>, view: &VoxelView<'_>, p: (f64, f64, f64), reach: f64) -> Region {
        let mut r = Region::none();
        let c = view.config;
        let v = c.voxel_m;
        if !(reach >= 0.0 && reach.is_finite()) {
            r.stands = None;
            return r;
        }
        let (x0, x1) = (((p.0 - reach) / v).floor() as i64 - 2, ((p.0 + reach) / v).floor() as i64 + 1);
        let (z0, z1) = (((p.2 - reach) / v).floor() as i64 - 2, ((p.2 + reach) / v).floor() as i64 + 1);
        let width = i64::from(c.width);
        for z in z0..=z1.min(z0 + i64::from(c.depth) - 1) {
            let Some(z) = c.wrap().z(z) else { continue };
            for x in x0..=x1.min(x0 + width - 1) {
                r.column(fv, view, x.rem_euclid(width) as u32, z as u32);
            }
        }
        if fv.cover.face_count() > 0 {
            for f in crate::flight::vine_patch(view, fv, p, reach, cubarium_voxel_flora::SpurPhase::Flower) {
                r.blooms.push(fv.cover.bloom_of(f.face));
            }
            r.blooms.sort_unstable();
            r.blooms.dedup();
        }
        r.sorted()
    }

    /// **[`Region::reach`]'s columns and stands, and the sip search's candidates, from one
    /// walk** (BELLWING-T1): the guard's rectangle (the reach and one more column on each
    /// side, two below) is walked once; the stands of its columns that also lie in the search's
    /// rectangle ([`crate::flight::candidate_span`]) are the candidates
    /// ([`crate::flight::bloom_candidates`]: ascending, each once; `None` when the reach index
    /// is missing at one of them). Should the guard's walk miss a search column (a world
    /// narrower than the halo), the candidates are gathered as before. `reach` is finite and
    /// not negative. The blooms are the caller's (from the search's patch); unsorted.
    fn reach_and_candidates(fv: &cubarium_voxel_flora::FloraView<'_>, view: &VoxelView<'_>, p: (f64, f64, f64), reach: f64) -> (Region, Option<Vec<u32>>) {
        let mut r = Region::none();
        let c = view.config;
        let v = c.voxel_m;
        let (x0, x1) = (((p.0 - reach) / v).floor() as i64 - 2, ((p.0 + reach) / v).floor() as i64 + 1);
        let (z0, z1) = (((p.2 - reach) / v).floor() as i64 - 2, ((p.2 + reach) / v).floor() as i64 + 1);
        let width = i64::from(c.width);
        let depth = i64::from(c.depth);
        // The search's columns, as wrapped sets: `ix0..=ix1` round the ring (at most the
        // width of them), `iz0..=iz1` round a torus or inside a ring's walls.
        let ((ix0, ix1), (iz0, iz1)) = crate::flight::candidate_span(c, p, reach);
        let wraps_z = c.topology.wraps_z();
        let in_x = |x: i64| ix1 >= ix0 && (x - ix0).rem_euclid(width) <= ix1 - ix0;
        let in_z = |z: i64| iz1 >= iz0 && if wraps_z { (z - iz0).rem_euclid(depth) <= iz1 - iz0 } else { (iz0..=iz1).contains(&z) };
        let inner_total = ((ix1 - ix0 + 1).max(0) * (iz1 - iz0 + 1).max(0)) as usize;
        let mut inner_seen = 0usize;
        let mut near: Option<Vec<u32>> = Some(Vec::new());
        for z in z0..=z1.min(z0 + depth - 1) {
            let Some(z) = c.wrap().z(z) else { continue };
            for x in x0..=x1.min(x0 + width - 1) {
                let x = x.rem_euclid(width) as u32;
                #[cfg(test)]
                crate::flight::sip_work::column();
                r.cols.push((x, z));
                let inner = in_x(i64::from(x)) && in_z(i64::from(z));
                inner_seen += usize::from(inner);
                match fv.stands_near(i64::from(x), z, c.width, c.depth) {
                    Some(at) => {
                        for i in at {
                            if let Some(s) = &mut r.stands {
                                s.push(i);
                            }
                            if inner && let Some(n) = &mut near {
                                n.push(i);
                            }
                        }
                    }
                    None => {
                        r.stands = None;
                        if inner {
                            near = None;
                        }
                    }
                }
            }
        }
        let near = if inner_seen == inner_total {
            near.map(|mut n| {
                n.sort_unstable();
                n.dedup();
                n
            })
        } else {
            crate::flight::bloom_candidates(view, fv, p, reach)
        };
        (r, near)
    }
}

/// **A flyer's sip search and its plan's guard from one reading of the plants**
/// (BELLWING-T1): [`sip_search`]'s answer and [`Region::reach`]'s region, the reach index's
/// columns walked once ([`Region::reach_and_candidates`]) and the vine patch read once
/// ([`crate::flight::SipScan`]) for the winner, the withdrawal's flowers and the guard's
/// blooms. A miss keeps its guard (a crown's layers can change inside the act).
fn sip_plan(
    fv: &cubarium_voxel_flora::FloraView<'_>,
    view: &VoxelView<'_>,
    a: &Animal,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    shape: crate::flight::Shape,
    effort: f64,
) -> (SipFound, Region) {
    if !a.eating {
        return (SipFound::NotEating, Region::none());
    }
    let reach = shape.r + phys.body_at(a.body).mouth_reach_m;
    let p = crate::flight::mouth_point(a, shape);
    if !(reach >= 0.0 && reach.is_finite()) {
        return (sip_search(fv, view, a, manifest, phys, shape, effort), Region::reach(fv, view, p, reach));
    }
    let (mut region, candidates) = Region::reach_and_candidates(fv, view, p, reach);
    let scan = crate::flight::sip_scan(view, fv, p, reach, candidates.as_deref());
    if fv.cover.face_count() > 0 {
        region.blooms = scan.patch.iter().map(|f| fv.cover.bloom_of(f.face)).collect();
        region.blooms.sort_unstable();
        region.blooms.dedup();
    }
    let found = sip_found(fv, a, manifest, phys, effort, p, scan.found, scan.flowers);
    (found, region.sorted())
}

/// **The feeding tail's search for one body, in the parallel pass** ([`Plan`]): a walker that
/// is no hunter and no hand picker (a hunter's tail reads the other bodies, which the serial
/// pass moves), and a flyer's sip when `sips` (the blooms are cut, [`act`]). On the body as its
/// motion left it and the plants as the act began.
fn plan_tail(o: &Own<'_>, view: &VoxelView<'_>, plants: &Flora, tail: &Tail, planning: bool, sips: bool) -> Option<Plan> {
    let fv = plants.view();
    let me: Animal = *o.me;
    let phys = o.config.founder(me.founder?);
    // ACT-LANE: a hunter's capsule scan ([`PreyPlan`]), asked under [`founder_tail`]'s gates
    // (no strike under way, no pup, wanting food), or [`glider::catch_scan`]'s.
    let prey = |geometry: &crate::Body| {
        #[cfg(feature = "profile")]
        let _plan = ap::nested(Stage::PreyPlan);
        let h = phys.active_hunter().expect("a hunter");
        Plan::Prey(Box::new(PreyPlan { me, prey: prey_in_capsule_as(o, o.i, &me, view, geometry, &h) }))
    };
    match tail {
        Tail::Feed { geometry, .. } if phys.active_hunter().is_some() => {
            // The pup gate is [`founder_tail`]'s (the stored pack is gone: a dependent hound).
            let pup = crate::pack::hound(&o.config, &me) && crate::social::dependent(&o.config, &me);
            (me.strike.is_none() && !pup && me.eating).then(|| prey(geometry))
        }
        Tail::Glider(_) => glider::catch_scan(view, &fv, &me, phys).then(|| prey(&phys.body_at(me.body))),
        Tail::Feed { manifest, geometry, feed, .. } if planning => {
            if glider::hand_picker(phys) {
                return None;
            }
            #[cfg(feature = "profile")]
            let _plan = ap::nested(Stage::EatPlan);
            let Some((pose, site_y)) = feed_gate(&me, view, manifest, *feed) else {
                return Some(Plan::Feed(Box::new(FeedPlan { me, site_y: 0, found: Found::Refused, region: Region::none(), fragment: None })));
            };
            let cols = body::mouth_columns(view, &pose, geometry);
            let found = match bite_search(o, &fv, view, &me, &cols, site_y, geometry, manifest, phys, *feed) {
                Some(s) => Found::Bite(s),
                None => Found::Nothing,
            };
            let region = Region::mouth(&fv, view, &cols, phys.eating_diet(), &o.see().remains, site_y, me.founder.and_then(|f| phys.dead_left(f)));
            // The meal's fragmenting is the costliest part of a shredder's take: its faces are
            // found here too, and marked at the take while the ground keeps its entries.
            let fragment = match &found {
                Found::Bite(s) if me.founder == Some(Founder::Blind) && s.bite > 0.0 => match s.meal {
                    body::Meal::Pool { site, food: Food::Litter } => plants.litter_fragment_reach(view, site).map(|r| (fv.ground.len(), r)),
                    _ => None,
                },
                _ => None,
            };
            Some(Plan::Feed(Box::new(FeedPlan { me, site_y, found, region, fragment })))
        }
        Tail::Sip { manifest, shape, feed, .. } if sips => {
            #[cfg(feature = "profile")]
            let _plan = ap::nested(Stage::SipPlan);
            let (found, region) = sip_plan(&fv, view, &me, manifest, phys, *shape, *feed);
            // BELLWING-T1's oracle: the one-walk plan is the search and the guard it replaced.
            #[cfg(test)]
            {
                let unfused = sip_search_unfused(&fv, view, &me, manifest, phys, *shape, *feed);
                assert_eq!(found, unfused, "BELLWING-T1: the planned sip is the unfused search");
                let guard = match unfused {
                    SipFound::NotEating => Region::none(),
                    _ => Region::reach(&fv, view, crate::flight::mouth_point(&me, *shape), shape.r + phys.body_at(me.body).mouth_reach_m),
                };
                assert_eq!(region, guard, "BELLWING-T1: the planned guard is Region::reach");
                sip_scan_tests::planned();
            }
            Some(Plan::Sip(Box::new(SipPlan { me, found, region })))
        }
        _ => None,
    }
}

/// **What the act's serial pass has moved of the plants so far** (ACT-TAILS), read off the
/// plants' change list ([`cubarium_voxel_flora::Touched`]) from the act's start: the columns of
/// every stand, ground entry and vine face listed, the stands by index, the blooms of the
/// faces, and whether the ground-cover field may have been bitten (no list names it: any
/// serial bite that could have is counted). Lives for one act; nothing of it is saved.
pub(super) struct Fresh {
    /// The list still reaches back to the act's start and the stand list kept its order.
    on: bool,
    seen: cubarium_voxel_flora::TouchCursor,
    width: usize,
    cols: Vec<u64>,
    stands: Vec<u64>,
    stand_count: usize,
    any_stand: bool,
    blooms: rustc_hash::FxHashSet<cubarium_voxel_flora::Face>,
    field_bitten: bool,
    /// REMAINS: the layer's remains bites when the act began ([`crate::FaunaLedger::eaten_remains_organic`]):
    /// a dead body was bitten since when it has moved (no plant list names a body).
    remains_mark: f64,
}

impl Fresh {
    fn new(flora: &Flora, view: &VoxelView<'_>, start: cubarium_voxel_flora::TouchCursor, on: bool, remains_mark: f64) -> Fresh {
        let width = view.config.width as usize;
        let n = flora.view().stands.len();
        let (cols, stands) = if on { (vec![0; (width * view.config.depth as usize).div_ceil(64)], vec![0; n.div_ceil(64)]) } else { (Vec::new(), Vec::new()) };
        Fresh { on, seen: start, width, cols, stands, stand_count: n, any_stand: false, blooms: Default::default(), field_bitten: false, remains_mark }
    }

    fn mark_col(&mut self, x: u32, z: u32) {
        let k = x as usize + z as usize * self.width;
        match self.cols.get_mut(k / 64) {
            Some(w) => *w |= 1 << (k % 64),
            None => self.on = false,
        }
    }

    fn col(&self, (x, z): (u32, u32)) -> bool {
        let k = x as usize + z as usize * self.width;
        self.cols.get(k / 64).is_none_or(|w| w & (1 << (k % 64)) != 0)
    }

    fn stand(&self, i: u32) -> bool {
        self.stands.get(i as usize / 64).is_none_or(|w| w & (1 << (i % 64)) != 0)
    }

    /// Read what the list has added since the last call.
    fn catch_up(&mut self, flora: &Flora) {
        if !self.on {
            return;
        }
        let fv = flora.view();
        let Some(t) = fv.touched_since(self.seen).filter(|t| t.splices.is_none() && !t.ground_all) else {
            self.on = false;
            return;
        };
        if fv.stands.len() != self.stand_count {
            self.on = false;
            return;
        }
        for &si in t.stands.iter() {
            let Some(stand) = fv.stands.get(si as usize) else {
                self.on = false;
                return;
            };
            self.stands[si as usize / 64] |= 1 << (si % 64);
            self.any_stand = true;
            self.mark_col(stand.site.x, stand.site.z);
        }
        for g in t.ground {
            self.mark_col(g.x, g.z);
        }
        for &slot in t.faces {
            let Some(cf) = fv.cover.in_slot(slot as usize) else {
                self.on = false;
                return;
            };
            self.blooms.insert(fv.cover.bloom_of(cf.face));
            self.mark_col(cf.face.x, cf.face.z);
        }
        self.seen = fv.touch_cursor();
    }

    /// Whether nothing in `region` has moved since the act began; `remains_now` is the layer's
    /// remains bites now.
    fn holds(&mut self, flora: &Flora, region: &Region, remains_now: f64) -> bool {
        self.catch_up(flora);
        self.on && self.clean(region) && !(region.remains && remains_now != self.remains_mark)
    }

    fn clean(&self, region: &Region) -> bool {
        !(region.field && self.field_bitten)
            && !region.cols.iter().any(|&c| self.col(c))
            && match &region.stands {
                Some(near) => !near.iter().any(|&i| self.stand(i)),
                None => !self.any_stand,
            }
            && !region.blooms.iter().any(|b| self.blooms.contains(b))
    }
}

/// The lineage's alive tick, as a claim.
fn founder_tick(o: &mut Own<'_>, f: Founder) {
    let k = f.index();
    claim!(o, move |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().founder_ticks_by_founder[k] += 1);
}

/// [`respire`] on the acting body: its body side now ([`respire_body`]), the ledger side
/// (the respiration and its split, the heat, the lineage's spend) as a claim, booked as
/// [`respire`] books it. What was paid, and the structure's share.
pub(super) fn respire_own(o: &mut Own<'_>, want: f64, kind: Respiration) -> (f64, f64) {
    respire_booked(o, want, kind, false)
}

/// [`respire_own`]'s motor respiration for a flyer aloft, its flight's share
/// (`respired_flight_out`) booked last in the same claim (BELLWING-T1: one boxed claim where
/// there were two, the books written in the order they were). Paying nothing books nothing:
/// the share's `+= 0` it skips leaves a total that only ever grows from zero as it was.
fn respire_flight_own(o: &mut Own<'_>, want: f64) -> (f64, f64) {
    respire_booked(o, want, Respiration::Motor, true)
}

fn respire_booked(o: &mut Own<'_>, want: f64, kind: Respiration, flight: bool) -> (f64, f64) {
    let Some((out, from_body)) = respire_body(&o.base.get().config, &mut o.me, want) else {
        return (0.0, 0.0);
    };
    let founder = o.me.founder;
    claim!(o, move |fauna: &mut crate::live::Cx<'_>| {
        let paid = out.organic;
        book_respired(fauna.ledger_mut(), paid, kind);
        fauna.ledger_mut().heat_out += out.energy;
        if let Some(f) = founder {
            match kind {
                Respiration::Maintenance => fauna.ledger_mut().upkeep_by_founder[f.index()] += paid,
                Respiration::Motor | Respiration::Hunt => fauna.ledger_mut().motor_by_founder[f.index()] += paid,
                _ => {}
            }
        }
        if flight {
            fauna.ledger_mut().respired_flight_out += paid;
        }
    });
    (out.organic, from_body)
}

/// **Pollen by contact** (SEEDPORTER-POLLEN, Wrysk 2026-10-09: "seedporters should also
/// polinate by moving accross them or around them"), for a body whose lineage has
/// [`crate::FounderPhysiology::pollen_by_contact`]: the open vine flowers its body moved
/// into touch with this tick — within [`crate::flight::PRESSED_M`] of its collision
/// cylinder (its footprint disc, or a flyer's span disc, its height tall) — are visited when it brings pollen from
/// another flower ([`crate::flight::brushed_flowers`] has the rule), booked to the flowers
/// ([`Flora::visit_face`]) and to the lineage's contact visits. A body that did not move
/// touched nothing new, so it is not scanned; nor is a world without vines.
pub(super) fn brush_pollen(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, before: &crate::Pose, i: usize) {
    let a = &fauna.animals[i];
    if a.pose == *before {
        return;
    }
    let Some(founder) = a.founder else {
        return;
    };
    let (visited, carries) = {
        let fv = flora.view();
        if fv.cover.face_count() == 0 {
            return;
        }
        // The body's own collision shape: a flyer's span disc, a walker's footprint disc.
        let phys = fauna.config.founder(founder);
        let shape = match phys.flight {
            Some(flight) => crate::flight::Shape::of(phys, &flight, a.body),
            None => {
                let g = phys.body_at(a.body);
                crate::flight::Shape {
                    r: g.footprint_radius(),
                    h: g.height_m.max(1e-6),
                }
            }
        };
        crate::flight::brushed_flowers(view, &fv, before, &a.pose, shape, crate::flight::PRESSED_M, a.last_bloom)
    };
    fauna.animals[i].last_bloom = carries;
    for f in visited {
        if flora.visit_face(f) {
            fauna.ledger_mut().contact_visits_by_founder[founder.index()] += 1;
        }
    }
}

/// One founder tick on the live layer (a glider on its feet walks this way): its motion
/// ([`founder_motion`]), then its tail ([`founder_tail`]).
pub(super) fn founder_act(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    seed: u64,
    tick: u64,
    hits: &mut Vec<Hit>,
) {
    let tail = Own::run(fauna, i, |o| founder_motion(o, view));
    founder_tail(fauna, i, view, flora, seed, tick, hits, tail, None);
}

/// A walker's serial tail, on the live layer: its strike's windup or lunge, or its bite.
/// `prey`: its capsule scan when the motion pass made it ([`PreyPlan`]); `None` scans here.
#[allow(clippy::too_many_arguments)]
pub(super) fn founder_tail(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    seed: u64,
    tick: u64,
    hits: &mut Vec<Hit>,
    tail: Tail,
    prey: Option<Option<u64>>,
) {
    match tail {
        Tail::Strike(h) => {
            let phys = *fauna.config.founder(fauna.animals[i].founder.expect("a founder body"));
            strike_tick(fauna, i, view, &phys, h, seed, tick, hits);
            let (id, now) = (fauna.animals[i].id, fauna.tick);
            if let Some(tap) = fauna.tap.as_mut() {
                tap.gait(id, now, 0.0, 1.0);
            }
        }
        Tail::Feed { manifest, geometry, feed, walked } => {
            let phys = *fauna.config.founder(fauna.animals[i].founder.expect("a founder body"));
            // A carnivore's `feed` is a strike when a prey is in its capsule (predation
            // §2.3), and a mouthful of carrion otherwise.
            // R3: a pup's strike is refused, whatever its controller asks; and a hunter strikes
            // only while it wants food (repair 2 item 7).
            let pup = crate::pack::hound(&fauna.config, &fauna.animals[i]) && crate::social::dependent(&fauna.config, &fauna.animals[i]);
            // BONDS P4: a hound at a meeting's fight strikes its rival hungry or not.
            let rival = crate::pack::tactics::contest_rival(fauna, i);
            let wants = fauna.animals[i].eating || rival.is_some();
            let target = match phys.active_hunter() {
                Some(h) if fauna.animals[i].strike.is_none() && !pup && wants => {
                    prey.unwrap_or_else(|| prey_in_capsule(fauna, i, view, &geometry, &h))
                }
                _ => None,
            };
            // HUNTER-MEAL: a hunter whose mouth is over a usable carcass eats it; it does not
            // strike while that meal lies there. BONDS-RESOLVE: a meeting's fight is not a
            // hunt: food underfoot does not hold back its strike at the rival.
            let target = match target {
                Some(prey)
                    if rival != Some(prey)
                        && fauna.config.hunt.meal_first
                        && crate::hunt::mouth_on_carcass(&fauna.remains, view, &fauna.animals[i], &geometry, fauna.animals[i].founder.and_then(|f| phys.dead_left(f))) =>
                {
                    fauna.ledger_mut().hunt_strikes_withheld += 1;
                    None
                }
                t => t,
            };
            if let Some(prey) = target {
                if crate::pack::tactics::strike_rule(fauna, i).is_some_and(|r| r.target != Some(prey) && r.rival != Some(prey)) {
                    fauna.ledger_mut().hound_substitutions += 1;
                }
                start_strike(fauna, i, prey);
                return;
            }
            // BONDS-RIVAL-MEAT2: a hound at a meeting's display or fight takes no mouthful (the
            // meeting goes on until one side yields); its fight's feed was a strike request.
            if crate::pack::tactics::meeting_holds_mouth(fauna, i) {
                fauna.animals[i].state = if walked { State::Walking } else { State::Resting };
                return;
            }
            let fed = founder_feed(fauna, i, view, flora, &manifest, &geometry, &phys, feed);
            fauna.animals[i].state = if fed {
                State::Cropping
            } else if walked {
                State::Walking
            } else {
                State::Resting
            };
        }
        _ => {}
    }
}

/// One founder's motion: pay the motor budget on the **requested** equivalent
/// displacement, resolve the held motion on the continuous pose, re-derive the support
/// site from the pose and record the interval's motion feedback — on its own body (`o.me`),
/// its own side entries and claims. On the due tick the one local bite is its tail
/// ([`Tail::Feed`]), from the post-motion mouth; a strike's windup or lunge is its tail
/// too ([`Tail::Strike`]). A founder with a zero held action set (no controller yet, or a
/// controller at rest) pays no motor budget and eats nothing.
pub(super) fn founder_motion(o: &mut Own<'_>, view: &VoxelView<'_>) -> Tail {
    #[cfg(feature = "profile")]
    let _act_part = ap::nested(Stage::WalkMotion);
    let (founder, mut held, due) = {
        let a = &o.me;
        let founder = a.founder.expect("a founder body");
        (
            founder,
            a.founder_state.held,
            a.age_ticks % founder.manifest().cadence_ticks() == 0,
        )
    };
    // A decision chooses just one water-map edge. Stop when the feet enter its face,
    // and keep the mouth aimed at the water between decisions at the bank.
    if let Some(goal) = o.me.drink_goal {
        held = match goal {
            crate::maps::drinking::DrinkRoute::Walk { next, .. } if o.me.site == next => Actions::REST,
            _ => crate::wild_thirst::steer_to(&o.me, view, goal),
        };
    }
    // YOUNG-ROAM: a young body walks and runs at its own length's pace.
    let manifest = o.config.body_manifest(founder, o.me.body);
    let phys = *o.config.founder(founder);
    let sc = phys.core;
    if (o.controllers.layer(o.me.id) == crate::Layer::Brain && o.me.hunkered) || o.me.mobility.retract_ticks > 0 {
        held = Actions::REST;
    }
    founder_tick(o, founder);

    // A carnivore's lit lure costs `lure_power` × its awake upkeep (predation §2.2). It
    // lures only while it wants food (repair 2 item 7): a fed hunter's lure is dark.
    // Colony P1 (J-WOOD-MEAT): a colonist's strike (a colony job's) owns the tick the same way.
    if let Some(mut h) = crate::settlement::strike_hunter(&o.config, founder) {
        if founder == Founder::Colonist { h.strike_power = o.config.settlement.wood_meat.weapon(o.me.founder_state.spear_equipped).power; }
        if !o.me.eating {
            o.me.founder_state.lure = 0.0;
        }
        if o.me.founder_state.lure > 0.0 {
            let cost = h.lure_power * sc.maintenance_per_s * o.me.body * DT;
            respire_own(o, cost, Respiration::Hunt);
        }
        // A strike's windup and lunge own the tick; a recovery counts down.
        match o.me.strike {
            Some(s) if s.phase != StrikePhase::Recovery => return Tail::Strike(h),
            Some(mut s) => {
                s.ticks_left = s.ticks_left.saturating_sub(1);
                o.me.strike = (s.ticks_left > 0).then_some(s);
            }
            None => {}
        }
    }
    // The speed cap (predation §2.4): × (1 − wound_slow·wound), and `recovery_speed`
    // (half) in a recovery.
    {
        let pc = &o.config.predation;
        let a = &o.me;
        let mut slow = (1.0 - pc.wound_slow * a.wound).clamp(0.0, 1.0);
        // CISTERN-2: a colonist long without water is slower (`crate::thirst`); THIRST-B: a wild
        // drinker too (`crate::wild_thirst`, through the same call).
        slow *= crate::thirst::speed_factor(&o.config, a);
        if a.strike.is_some_and(|s| s.phase == StrikePhase::Recovery) {
            slow *= pc.recovery_speed;
        }
        held.forward *= slow;
    }
    // GAIT: a forward above cruise is a sprint, allowed on its feet while its stamina lasts.
    let on_feet = o.me.mobility.climb.is_none();
    crate::gait::gate_own(o, founder, on_feet, &mut held);

    // On a wall the tick is the climb's, and nothing else: no feeding, no sweep.
    if o.me.mobility.climb.is_some() {
        let k = founder.index();
        claim!(o, move |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().wall_ticks_by_founder[k] += 1);
        climb_tick(o, view, &manifest, &phys, held);
        return Tail::Done;
    }

    // The motor budget: `motor_respiration_per_s` of organic matter per unit of body
    // per second at full cruise, scaled by the requested equivalent displacement
    // `|v| + r·|yaw rate|` against the cruise reference. Turning while stopped is
    // permitted and paid; an attempt a wall blocks is attempted in full and paid in
    // full; zero movement is rest and pays nothing here.
    // The body this animal has right now: its footprint, its clearance, its mouth band
    // and its receptors are all fractions of it (decisions §1).
    let geometry = phys.body_at(o.me.body);
    let r = geometry.footprint_radius();
    let v_req = held.forward * manifest.cruise_m_per_s;
    let yaw_req = held.turn * manifest.yaw_cap_rad_per_s;
    let eq_rate = v_req.abs() + r * yaw_req.abs();
    let cost = phys.motor_respiration_per_s
        * o.me.body
        * (eq_rate / manifest.cruise_m_per_s)
        * DT;
    let (motor_paid, motor_body) = respire_own(o, cost, Respiration::Motor);

    // Paid heading motion on the continuous pose: turn, then a bounded sub-step sweep.
    // The sweep may put the body's feet on a support face within its lineage's step up
    // or down of the one it started on, so the standing layer goes in and comes back out
    // (`design/handoffs/voxel-founder-step-2026-09-22.md`; split up/down and the water
    // read against the body's own height by package mobility).
    let step_limits = phys.step_limits(view.config.voxel_m);
    let wall_friction = o.config.life.wall_friction;
    // WADE-OUT: a body wading its way out admits the way's water (`jump::Wade`). Its own
    // wading entry: nothing in the act wrote it before this.
    let wade_m = crate::own::Layer::layer(&*o).wade_limit(o.id).map_or(phys.wade_depth_m(&geometry), |w| w.max(phys.wade_depth_m(&geometry)));
    let (motion, standing_y) = {
        let a: &mut Animal = &mut o.me;
        let mut standing_y = a.site.y;
        let motion = body::resolve_motion_in(
            view,
            &mut a.pose,
            &mut standing_y,
            &manifest,
            &geometry,
            wade_m,
            step_limits,
            wall_friction,
            held,
            // A thirsty amphibious body is held to the water-bound rule until it has
            // drunk (AMPHIBIOUS-SNAIL).
            body::WaterRule::of(&phys).map(|mut r| {
                if a.mobility.thirsty {
                    r.land_moisture_min = None;
                }
                r
            }),
        );
        (motion, standing_y)
    };
    {
        let from = o.me.site.y;
        let k = founder.index();
        if standing_y > from {
            claim!(o, move |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().ledges_up_by_founder[k] += 1);
        } else if standing_y < from {
            claim!(o, move |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().ledges_down_by_founder[k] += 1);
        }
    }
    // The pose is authoritative for a founder: the support site follows the centre
    // column, and its layer follows whatever ledge the sweep stepped onto. Movement is
    // constrained so this always stays a support face; a pose that cannot be resolved at
    // all leaves the site as it was.
    {
        let a = &mut o.me;
        if let Some((cx, cz)) = a.pose.column_in(view.config.voxel_m, view.config.wrap()) {
            a.site = Site {
                x: cx.rem_euclid(i64::from(view.config.width)) as u32,
                y: standing_y,
                z: cz,
            };
        }
    }
    // DROP: walked to the edge its jump leaves from, facing the landing, it jumps down.
    jump::take_off_own(o, founder, view, held);
    // The interval's motion feedback, attempted and delivered separately, plus the
    // motor respiration the interval paid — the per-interval counter the search driver's
    // score reads alongside the ledger's own split.
    {
        let fb = &mut o.me.founder_state.feedback;
        fb.attempted_equivalent += motion.attempted_equivalent;
        fb.delivered_equivalent += motion.delivered_equivalent;
        fb.delivered_forward += motion.delivered_forward;
        fb.delivered_turn += motion.delivered_turn;
        fb.structural_loss += motor_body;
        fb.motor_respiration += motor_paid;
    }

    // A climber stopped by terrain it could go up or down attaches to the face instead;
    // one stopped under an overhang turns back (package mobility, decision 1).
    if motion.blocked && held.forward > 0.0 && phys.climbs_walls {
        match attach(&mut o.me, view, &phys, &geometry, step_limits) {
            Attach::Climbing => {
                o.me.state = State::Climbing;
                return Tail::Done;
            }
            // SNAIL-STUCK: a face that turns it round is in its search leg's way.
            Attach::TurnedBack => {
                let period_s = manifest.cadence_ticks().max(1) as f64 * DT;
                rove::turned_back_own(o, period_s, view.config.wrap_m());
            }
            Attach::Nothing => {}
        }
    }

    // Feeding: one attempt per controller interval, on the due tick, from the
    // post-motion mouth, through the plant layer's real withdrawals (the tail). A failed
    // or no-contact attempt transfers nothing.
    if due && held.feed > 0.0 {
        return Tail::Feed { manifest, geometry, feed: held.feed, walked: motion.delivered_forward > 0.0 };
    }
    o.me.state = if motion.delivered_forward > 0.0 {
        State::Walking
    } else {
        State::Resting
    };
    Tail::Done
}

/// **One flyer's motion** (F1, predation-and-flight §3.2–3.8), in place of a walker's, on its
/// own body, its flush entry and claims; its sip is its tail ([`Tail::Sip`]):
///
/// 1. **The perch**: a perched flyer whose perch is gone (a crown eaten, a face uncovered)
///    takes off when it is awake, the sky allows it and it can pay a takeoff (its reserve
///    and its body above `body_min`, as every motor cost is paid); else
///    it **drops** — straight down at the lift speed, paying nothing aloft — onto the
///    first perch below, or onto water too deep to stand in, where the drop ends and it
///    hovers on the surface (BW-STUCK).
/// 2. **Forced down**: in a downpour, grounded by rain ([`Mobility::rain_grounded`],
///    backlog §12), or sleepy (its lineage's rest hour and not hungry), a flyer aloft
///    descends (`lift` −1, steering as it likes) and a perched one cannot take off.
///    Grounded by the weather and awake, it instead rises under cover it can reach
///    overhead ([`crate::flight::cover_overhead`]: a crown or an overhang, the underside
///    roost), and it does not sip. Asleep it does nothing else (it sleeps only perched).
/// 3. **Perched**: `lift` up (down from an underside) or `forward` takes off, paying
///    `takeoff_s` of flight out of the reserve; otherwise it may turn where it is, and sip.
/// 4. **Aloft**: it pays `(factor − 1) ×` basal for the second beyond the upkeep it has
///    paid (`factor` the hover's at forward 0, the cruise's at full forward, linear
///    between; × `1 + rain / R₀` in rain), moves ([`crate::flight::move_through_air`]),
///    pays `climb_work_per_m × body ×` the height it gained, and lands on what it met.
/// 5. **A sip** ([`flyer_sip`], the tail): on the due tick, `feed` with a bloom in reach
///    while hovering (forward 0) or perched.
///
/// The perch, the cover and the foliage are read as the plants stood before this tick's
/// feeding (the motion pass runs before any bite).
pub(super) fn flyer_motion(
    o: &mut Own<'_>,
    view: &VoxelView<'_>,
    flora: &Flora,
    sky: &Sky,
    flight: crate::Flight,
    hunters: &[usize],
    out: &mut Option<Option<crate::flush::Flush>>,
) -> Tail {
    #[cfg(feature = "profile")]
    let _act_part = ap::nested(Stage::FlyMotion);
    let start = o.table().flushes().get(&o.id).copied();
    let mut flush = start;
    let tail = flyer_motion_in(o, view, flora, sky, flight, hunters, &mut flush);
    // Its flush entry, written back for every mover before the tails ([`act`]).
    if flush != start {
        *out = Some(flush);
    }
    tail
}

#[allow(clippy::too_many_arguments)]
fn flyer_motion_in(
    o: &mut Own<'_>,
    view: &VoxelView<'_>,
    flora: &Flora,
    sky: &Sky,
    flight: crate::Flight,
    hunters: &[usize],
    flush: &mut Option<crate::flush::Flush>,
) -> Tail {
    use crate::flight;
    use crate::{MobilityMode, PerchKind};
    let fv = flora.view();
    let founder = o.me.founder.expect("a founder body");
    let phys = *o.config.founder(founder);
    let manifest = o.config.body_manifest(founder, o.me.body);
    let sc = phys.core;
    founder_tick(o, founder);
    let (asleep, mut held, lift_held, due) = {
        let a = &o.me;
        (
            a.state == State::Asleep,
            a.founder_state.held,
            a.founder_state.lift,
            a.age_ticks % founder.manifest().cadence_ticks() == 0,
        )
    };
    {
        let pc = &o.config.predation;
        let a = &o.me;
        held.forward *= (1.0 - pc.wound_slow * a.wound).clamp(0.0, 1.0);
    }
    let shape = flight::Shape::of(&phys, &flight, o.me.body);
    let basal = sc.maintenance_per_s * o.me.body;
    let takeoff_cost = flight.takeoff_s * flight.flight_factor * basal;
    // (`off_phase` reads the body's roster row: its rhythm fields are not written in the act.)
    let sleepy = off_phase(o, o.i, sky.clock_on, sky.daylight) && !o.me.emergency;
    // Backlog §12: a downpour, or rain over its threshold (the latch), grounds it.
    let weather = sky.downpour || o.me.mobility.rain_grounded;
    let grounded = weather || sleepy;
    // JUVENILE-FOOD: a takeoff is paid like every other motor cost — out of the reserve,
    // then out of the body above its death line (`body_min`). Gated on the reserve alone, a
    // growing bellwing, whose growth spends its reserve down to nothing on the perch
    // overnight, woke hungry and could never take off again: it sat perched beside full
    // blooms until it starved (s1 minute 120: 3045 of ~3200 juvenile samples perched,
    // eating latch and emergency on, stomach empty, lift up, never airborne).
    let can_pay = |a: &Animal| a.fuel + a.reserve + (a.body - sc.body_min).max(0.0) >= takeoff_cost;
    let puddle = phys.drown_depth_m(&phys.body_at(o.me.body));
    // FLUSH (HUNT-ESCAPE, `crate::flush`): a hunter sensed coming sends it off in a burst.
    let escape = {
        let v = view.config.voxel_m;
        let ring = view.config.wrap_m();
        let calm = asleep || grounded || o.me.mobility.falling;
        let mut escape = crate::flush::step_own(o, flush, &flight, hunters, calm, v, ring);
        if escape.is_some_and(|e| e.takeoff) && o.me.mobility.mode == crate::MobilityMode::Perched {
            if can_pay(&o.me) {
                flyer_takeoff(o, takeoff_cost);
            } else {
                // Too spent to take off: it stays where the strike finds it.
                *flush = None;
                escape = None;
            }
        }
        escape
    };

    // 1. The perch.
    if o.me.mobility.mode == MobilityMode::Perched {
        let holds = flight::perch_holds(view, &fv, &o.me, shape, puddle);
        if !holds {
            if !asleep && !grounded && can_pay(&o.me) {
                flyer_takeoff(o, takeoff_cost);
            } else {
                let m = &mut o.me.mobility;
                m.mode = MobilityMode::Fly;
                m.perch = None;
                m.falling = true;
                claim!(o, |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().drops += 1);
            }
        }
    }
    let (mode, falling) = {
        let m = &o.me.mobility;
        (m.mode, m.falling)
    };
    if asleep && !falling {
        return Tail::Done;
    }

    // 2. The controls, and what the sky and the hour force.
    let (mut forward, mut turn, mut lift) = (held.forward.max(0.0), held.turn, lift_held);
    // A flush's burst moves at its own speed and climb (× cruise); otherwise 1 and the lift's.
    let (mut speed, mut climb) = (1.0, flight.lift_speed_fraction);
    if let Some(e) = escape {
        (forward, turn, lift) = (1.0, 0.0, 1.0);
        (speed, climb) = (e.speed, e.climb);
        held.feed = 0.0;
        o.me.pose.heading_rad = e.heading;
    }
    if falling {
        (forward, turn, lift) = (0.0, 0.0, -1.0);
    } else if grounded {
        // Grounded by the weather (awake), it rises to hang under cover it can reach
        // overhead; anything else brings it down onto what is below.
        let a = &o.me;
        lift = if weather
            && !sleepy
            && mode == MobilityMode::Fly
            && flight::cover_overhead(view, &fv, shape, flight.band_max_m, &a.pose)
        {
            1.0
        } else {
            -1.0
        };
    }

    let cruise = manifest.cruise_m_per_s;
    // The tick's motion of a pose through the air (step 4's): the turn, the foliage's
    // drag, then `forward` and `lift` against what is there.
    let motion = |pose: &mut crate::Pose, body: f64| {
        pose.heading_rad = (pose.heading_rad + turn * manifest.yaw_cap_rad_per_s * DT).rem_euclid(std::f64::consts::TAU);
        let slow = if flight::inside_foliage(view, &fv, shape, pose.x, pose.z, pose.y_m) {
            flight.foliage_speed_factor
        } else {
            1.0
        };
        let distance = forward * speed * cruise * slow * DT;
        let dy = lift * climb * cruise * DT;
        flight::float_on_water(view, shape, pose);
        // STILL-REST-2: a body in the rock is first put clear of it.
        flight::free_from_rock(view, &phys, &flight, body, pose);
        flight::move_through_air(view, &fv, shape, flight.band_max_m, puddle, pose, distance, dy)
    };

    // 3. Perched.
    if mode == MobilityMode::Perched {
        let kind = o.me.mobility.perch.map_or(PerchKind::Face, |p| p.kind);
        let wants = match kind {
            PerchKind::Underside => lift < 0.0 || forward > 0.0,
            _ => lift > 0.0 || forward > 0.0,
        };
        // BW-STARVE-FIX: a takeoff whose own tick's motion is refused and sets it back down
        // on the perch it left, where it was, leaves nothing: it is not taken (nor paid).
        // Held orders forward and up under a crown it hangs from, with the way ahead
        // blocked, rose it back onto the same underside every tick, each tick a paid
        // takeoff, and the same forward and down on a face against a wall: some starved.
        let stays = |a: &Animal| {
            let mut pose = a.pose;
            let m = motion(&mut pose, a.body);
            m.landed.is_some()
                && m.landed == a.mobility.perch
                && m.distance_m < flight::STILL_M
                && (pose.y_m - a.pose.y_m).abs() <= flight::PERCH_SLACK_M
        };
        if wants && !grounded && can_pay(&o.me) && !stays(&o.me) {
            flyer_takeoff(o, takeoff_cost);
        } else {
            let a = &mut o.me;
            a.pose.heading_rad = (a.pose.heading_rad + turn * manifest.yaw_cap_rad_per_s * DT)
                .rem_euclid(std::f64::consts::TAU);
            // On a face it stands on the top of whatever puddle is there.
            if let Some(crate::Perch {
                anchor: crate::PerchAnchor::Face(site),
                ..
            }) = a.mobility.perch
            {
                a.pose.y_m = crate::surface_m(site.y, view.config.voxel_m)
                    + view.standing_depth_m(i64::from(site.x), site.y, site.z);
            }
            // Grounded by the weather it does not sip (backlog §12).
            if due && held.feed > 0.0 && !weather {
                return Tail::Sip { manifest, shape, feed: held.feed, otherwise: State::Resting };
            }
            o.me.state = State::Resting;
            return Tail::Done;
        }
    }

    // 4. Aloft: the second's cost beyond basal, then the motion, then the lift work.
    let (mut motor_paid, mut motor_body) = (0.0, 0.0);
    if !falling {
        let factor = flight.hover_factor + (flight.flight_factor - flight.hover_factor) * forward;
        // Both rates are metres per game second.
        let shower = if flight.shower_rain_reference_m_per_s > 0.0 {
            1.0 + sky.rain_m_per_s / flight.shower_rain_reference_m_per_s
        } else {
            1.0
        };
        let cost = (factor - 1.0).max(0.0) * basal * DT * shower * speed;
        let (paid, body) = respire_flight_own(o, cost);
        motor_paid += paid;
        motor_body += body;
    }
    let moved = {
        let a = &mut o.me;
        let body = a.body;
        let moved = motion(&mut a.pose, body);
        if let Some(site) = flight::support_below(view, a.pose.x, a.pose.z, a.pose.y_m) {
            a.site = site;
        }
        if let Some(p) = moved.landed {
            a.mobility.mode = MobilityMode::Perched;
            a.mobility.perch = Some(p);
            a.mobility.falling = false;
        } else if moved.on_water {
            // BW-STUCK: a drop onto water too deep to stand in is over: it hovers on the
            // surface, a flyer aloft with its own controls back (it never perches there).
            a.mobility.falling = false;
        }
        let fb = &mut a.founder_state.feedback;
        fb.attempted_equivalent += forward * cruise * DT;
        fb.delivered_equivalent += moved.distance_m;
        fb.delivered_forward += moved.distance_m;
        moved
    };
    if let Some(p) = moved.landed {
        let k = p.kind.index();
        claim!(o, move |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().landings_by_perch[k] += 1);
        // A flush that runs into a face ends there.
        if escape.is_some() {
            *flush = None;
        }
    }
    if !falling && moved.rise_m > 0.0 {
        let work = flight.climb_work_per_m * o.me.body * moved.rise_m;
        let (paid, body) = respire_flight_own(o, work);
        motor_paid += paid;
        motor_body += body;
    }
    {
        let fb = &mut o.me.founder_state.feedback;
        fb.structural_loss += motor_body;
        fb.motor_respiration += motor_paid;
    }

    // 5. A sip, hovering or perched (the tail).
    let hovering = forward <= 0.0 || o.me.mobility.mode == MobilityMode::Perched;
    let otherwise = if moved.distance_m > 0.0 || moved.rise_m != 0.0 {
        State::Walking
    } else {
        State::Resting
    };
    if due && !falling && held.feed > 0.0 && hovering && !weather {
        return Tail::Sip { manifest, shape, feed: held.feed, otherwise };
    }
    o.me.state = otherwise;
    Tail::Done
}

/// A paid takeoff: `takeoff_s` of flight out of the reserve (the caller checked it holds
/// it), and the body is aloft where it was.
pub(super) fn flyer_takeoff(o: &mut Own<'_>, cost: f64) {
    let (paid, body) = respire_own(o, cost, Respiration::Motor);
    claim!(o, move |fauna: &mut crate::live::Cx<'_>| {
        fauna.ledger_mut().respired_flight_out += paid;
        fauna.ledger_mut().takeoffs += 1;
    });
    let a = &mut o.me;
    a.founder_state.feedback.motor_respiration += paid;
    a.founder_state.feedback.structural_loss += body;
    a.mobility.mode = crate::MobilityMode::Fly;
    a.mobility.perch = None;
    a.mobility.falling = false;
}

/// **A sip** (F1, §3.7): the gut's bite ([`gut_bite`]) out of the nearest bloom within the
/// mouth's reach (the body's radius plus its mouth reach, from its middle) — a
/// bloomcrown's nectar through [`Flora::take_stand_nectar`], a latticevine face's through
/// [`Flora::take_nectar`] — into the stomach's nectar pool, and the bloom recorded on the
/// body (the pollen seam). A sip at another bloom than the last is a pollinator's visit,
/// booked to it ([`Flora::visit_stand`], [`Flora::visit_face`]). Only while the eating
/// latch is on.
#[allow(clippy::too_many_arguments)]
pub(super) fn flyer_sip(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    shape: crate::flight::Shape,
    effort: f64,
) -> bool {
    #[cfg(feature = "profile")]
    let _act_part = ap::nested(Stage::Sip);
    let found = sip_search(&flora.view(), view, &fauna.animals[i], manifest, phys, shape, effort);
    sip_take(fauna, i, view, flora, manifest, phys, shape, effort, found)
}

/// What a sip reads before it takes anything ([`sip_search`]), as [`BiteSearch`] is a bite's.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum SipFound {
    /// The eating latch is off: nothing read, nothing written.
    NotEating,
    /// No bloom in the mouth's reach.
    Miss,
    Found(SipSearch),
}

/// A sip's bloom and the sip this body would take of it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SipSearch {
    bloom: crate::Bloom,
    stock: f64,
    place: cubarium_voxel_flora::FaceLayer,
    /// The mouth's point.
    p: (f64, f64, f64),
    bite: f64,
    /// At a vine, the flowers of every bloom the patch touches ([`crate::flight::bloom_flowers`]).
    sipped: Vec<cubarium_voxel_flora::Face>,
    /// The per-bloom sip ledger's kind ([`crate::sip_kind`]).
    kind: usize,
    /// BELLWING-PIGMENT: the pigment the bloom's nectar carries and its strength
    /// ([`crate::pigment::of_bloom`]), read with the kind.
    pigment: (Option<crate::pigment::Pigment>, f64),
}

/// [`flyer_sip`]'s search, read only: the bloom in the mouth's reach and the gut's bite of it.
pub(super) fn sip_search(
    fv: &cubarium_voxel_flora::FloraView<'_>,
    view: &VoxelView<'_>,
    a: &Animal,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    shape: crate::flight::Shape,
    effort: f64,
) -> SipFound {
    if !a.eating {
        return SipFound::NotEating;
    }
    let reach = shape.r + phys.body_at(a.body).mouth_reach_m;
    let p = crate::flight::mouth_point(a, shape);
    let scan = crate::flight::sip_scan(view, fv, p, reach, crate::flight::bloom_candidates(view, fv, p, reach).as_deref());
    sip_found(fv, a, manifest, phys, effort, p, scan.found, scan.flowers)
}

/// [`sip_search`]'s answer from its reading: the bloom found at the mouth's point `p` and the
/// flowers of the blooms its patch touches ([`crate::flight::SipScan`]).
#[allow(clippy::too_many_arguments)]
fn sip_found(
    fv: &cubarium_voxel_flora::FloraView<'_>,
    a: &Animal,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    effort: f64,
    p: (f64, f64, f64),
    found: Option<(crate::Bloom, f64, cubarium_voxel_flora::FaceLayer)>,
    flowers: Vec<(cubarium_voxel_flora::Face, f64)>,
) -> SipFound {
    let Some((bloom, stock, place)) = found else {
        return SipFound::Miss;
    };
    let bite = gut_bite(a, phys, Food::Nectar, manifest.controller_period_s, effort, stock);
    if !(bite > 0.0) {
        return SipFound::Found(SipSearch { bloom, stock, place, p, bite, sipped: Vec::new(), kind: 0, pigment: (None, 0.0) });
    }
    // VINE-C (Wrysk 2026-10-09, option C): a sip at a vine draws on every open flower in the
    // mouth's reach, each in proportion to what it holds (the stock read above is their sum).
    // POLLINATION (Wrysk 2026-10-22): and on the whole pool of each bloom those flowers are in.
    // BELLWING-T1: the flowers the search summed for that stock, not the patch read again.
    let sipped: Vec<cubarium_voxel_flora::Face> = match bloom {
        crate::Bloom::Stand(_) => Vec::new(),
        crate::Bloom::Vine(_) => flowers.into_iter().map(|f| f.0).collect(),
    };
    // POLLINATION: the per-bloom sip ledger's kind, read before the sip (a stand drained to
    // nothing still is the species it was).
    let kind = crate::sip_kind(fv, bloom, place);
    let pigment = crate::pigment::of_bloom(fv, bloom, place);
    SipFound::Found(SipSearch { bloom, stock, place, p, bite, sipped, kind, pigment })
}

/// [`sip_search`] before BELLWING-T1 (tests only, the oracle): the patch read for the stock
/// and again for the withdrawal.
#[cfg(test)]
pub(super) fn sip_search_unfused(
    fv: &cubarium_voxel_flora::FloraView<'_>,
    view: &VoxelView<'_>,
    a: &Animal,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    shape: crate::flight::Shape,
    effort: f64,
) -> SipFound {
    if !a.eating {
        return SipFound::NotEating;
    }
    let reach = shape.r + phys.body_at(a.body).mouth_reach_m;
    let p = crate::flight::mouth_point(a, shape);
    let Some((bloom, stock, place)) = crate::flight::sip_in_reach_unfused(view, fv, p, reach) else {
        return SipFound::Miss;
    };
    let bite = gut_bite(a, phys, Food::Nectar, manifest.controller_period_s, effort, stock);
    if !(bite > 0.0) {
        return SipFound::Found(SipSearch { bloom, stock, place, p, bite, sipped: Vec::new(), kind: 0, pigment: (None, 0.0) });
    }
    let sipped: Vec<cubarium_voxel_flora::Face> = match bloom {
        crate::Bloom::Stand(_) => Vec::new(),
        crate::Bloom::Vine(_) => {
            let patch = crate::flight::vine_patch(view, fv, p, reach, cubarium_voxel_flora::SpurPhase::Flower);
            crate::flight::bloom_flowers(fv, patch.into_iter().map(|r| r.face)).into_iter().map(|f| f.0).collect()
        }
    };
    let kind = crate::sip_kind(fv, bloom, place);
    let pigment = crate::pigment::of_bloom(fv, bloom, place);
    SipFound::Found(SipSearch { bloom, stock, place, p, bite, sipped, kind, pigment })
}

/// [`flyer_sip`]'s withdrawal and books, from its search, in the order the sip always booked
/// them. Whether the body fed.
#[allow(clippy::too_many_arguments)]
pub(super) fn sip_take(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    shape: crate::flight::Shape,
    effort: f64,
    found: SipFound,
) -> bool {
    let founder = match found {
        SipFound::NotEating => return false,
        _ => fauna.animals[i].founder.expect("a founder body"),
    };
    let SipFound::Found(SipSearch { bloom, stock, place, p, bite, sipped, kind, pigment }) = found else {
        fauna.ledger_mut().sip_misses_by_founder[founder.index()] += 1;
        return false;
    };
    // BELLWING-LIFE: a sip inside another's flower patch: passed up where it shuns the patch,
    // broken where a resident senses it and chases it off ([`crate::nesting::intrusion`], a
    // lookup in the claim map and the residents' rows by id).
    if let Some(t) = phys.nest
        && !territory_lets_sip(fauna, i, view, &t, p)
    {
        return false;
    }
    forage::note_bite(fauna, i, phys, Food::Nectar, manifest.controller_period_s, effort, stock, None);
    if !(bite > 0.0) {
        return false;
    }
    let taken = match bloom {
        crate::Bloom::Stand(site) => flora.take_stand_nectar_in(site, place, bite),
        crate::Bloom::Vine(_) => flora.take_nectar_patch(&sipped, bite),
    };
    let Some(taken) = taken else {
        return false;
    };
    let taken = fauna.ledger_mut().book_eaten(taken, Food::Nectar);
    let l = fauna.ledger_mut();
    // BELLWING-DECLINE: the sip is a bite by its founder like any other; the per-founder
    // intake row (the census's `nectar_kg`) read 0.0 for the bellwing's whole life without it.
    l.eaten_by_founder_food[founder.index()][Food::Nectar.index()] += taken.organic;
    l.bites_by_founder[founder.index()] += 1;
    l.bites_by_founder_food[founder.index()][Food::Nectar.index()] += 1;
    l.sips_by_bloom[match bloom {
        crate::Bloom::Stand(_) => 0,
        crate::Bloom::Vine(_) => 1,
    }] += 1;
    l.sips_by_kind[kind] += 1;
    // FLOWER-FRUIT (Wrysk 2026-10-09): a sip at a bloom other than the last it sipped at is
    // a pollinator's visit — it brings pollen from elsewhere — booked to the flowers it
    // came to, where the visits decide the fruit they set.
    //
    // VINE-C: at a vine the visit pollinates every open flower the body brushes — within
    // half its span (its wing disc) of where its mouth meets the wall — and every flower it
    // drank from.
    //
    // POLLINATION: a vine bloom is many faces; the pollen came from the bloom, so sips across
    // one bloom's faces are one visit, and the visit is booked once to each bloom brushed.
    let named = match bloom {
        crate::Bloom::Vine(face) => crate::Bloom::Vine(flora.view().cover.bloom_of(face)),
        stand => stand,
    };
    if fauna.animals[i].last_bloom != Some(named) {
        match bloom {
            crate::Bloom::Stand(site) => {
                flora.visit_stand_in(site, place);
            }
            crate::Bloom::Vine(face) => {
                let fv = flora.view();
                let brushed = crate::flight::pollinated_faces(view, &fv, p, face, shape.r, &sipped);
                let visits = crate::flight::one_per_bloom(&fv, brushed);
                for f in visits {
                    flora.visit_face(f);
                }
            }
        }
    }
    fauna.animals[i].last_bloom = Some(named);
    // BELLWING-PIGMENT: the nectar drunk carries its plant's pigment into the body's own
    // amounts (a lineage that takes none up has no gain). The sip itself is unchanged.
    {
        let a = &mut fauna.animals[i];
        crate::pigment::gain(&mut a.pigment, pigment.0, pigment.1, taken.organic, phys.core.body_max, &phys.pigment);
    }
    swallow(fauna, i, Food::Nectar, taken);
    true
}

/// **The territory at a sip** (BELLWING-LIFE): whether body `i` may sip at the mouth point `p`.
/// A chase breaks the sip and books it, sets the intruder's shun on the patch for
/// [`crate::nesting::Nesting::shun_s`] (its steering then flies it out of the patch), and gives
/// the resident that sensed it the intruder as its chase target for
/// [`crate::nesting::Nesting::chase_s`] (its steering flies at it): the chase is flown, and each
/// pays the motor it flies (BELLWING-LIFE-FIX; no flat charge). Serial: the act's own lane
/// writes the resident's target.
fn territory_lets_sip(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, t: &crate::nesting::Nesting, p: (f64, f64, f64)) -> bool {
    let me = fauna.animals[i];
    let tick = fauna.tick;
    let ring = view.config.wrap_m();
    // RS-SEAMS: only its own lineage's claims (another lineage's ground never closes a flower).
    let Some(lineage) = me.founder else { return true };
    let verdict = {
        let animals = &fauna.animals;
        let body_of = |id: u64| animals.binary_search_by_key(&id, |a| a.id).ok().map(|j| &animals[j]);
        crate::nesting::intrusion(t, fauna.claims.of(lineage), &me, p.0, p.2, tick, ring, body_of)
    };
    match verdict {
        crate::nesting::Intrusion::Free => true,
        crate::nesting::Intrusion::Shunned => {
            fauna.ledger_mut().nesting.sips_shunned += 1;
            false
        }
        crate::nesting::Intrusion::Chased(chaser) => {
            let Some(d) = fauna.claims.of(lineage).at(p.0, p.2) else { return true };
            let until = tick + cubarium_voxel::ticks_at_least_one(t.shun_s.max(DT));
            fauna.animals[i].nesting.shun = Some((d.owner, until));
            if let Ok(j) = fauna.animals.binary_search_by_key(&chaser, |a| a.id) {
                let end = tick + cubarium_voxel::ticks_at_least_one(t.chase_s.max(DT));
                fauna.animals[j].nesting.chase = Some((me.id, end));
            }
            let l = fauna.ledger_mut();
            l.nesting.chases += 1;
            l.nesting.sips_broken += 1;
            false
        }
    }
}

/// The jaw's point: the body's nose, `jaw_forward_length_fraction` of its length ahead of
/// its centre (half, for the lanternjaw).
pub(crate) fn jaw_of(x: f64, z: f64, heading: f64, length_m: f64, forward_fraction: f64) -> (f64, f64) {
    (
        x + forward_fraction * length_m * heading.sin(),
        z + forward_fraction * length_m * heading.cos(),
    )
}

/// The horizontal distance from `(px, pz)` to the segment `a → b`, `x` on the ring.
pub(super) fn segment_distance(a: (f64, f64), b: (f64, f64), p: (f64, f64), ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
    let ring = ring.into();
    let (bx, bz) = ring.delta((a.0, a.1), (b.0, b.1));
    let (px, pz) = ring.delta((a.0, a.1), (p.0, p.1));
    let len2 = bx * bx + bz * bz;
    let t = if len2 > 0.0 {
        ((px * bx + pz * bz) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (dx, dz) = (px - t * bx, pz - t * bz);
    (dx * dx + dz * dz).sqrt()
}

/// Whether `prey`'s cylinder meets a capsule of radius `radius` along `jaw_from → jaw_to`
/// over the striker's jaw band (predation §2.3).
#[allow(clippy::too_many_arguments)]
pub(super) fn meets_capsule(
    config: &crate::FaunaConfig,
    view: &VoxelView<'_>,
    striker: &Animal,
    geometry: &crate::Body,
    h: &crate::Hunter,
    jaw_from: (f64, f64),
    jaw_to: (f64, f64),
    prey: &Animal,
) -> bool {
    let Some(pg) = crate::body_of(config, prey) else {
        return false;
    };
    let _v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let reach = geometry.footprint_radius() + pg.footprint_radius();
    if segment_distance(jaw_from, jaw_to, (prey.pose.x, prey.pose.z), ring) > reach {
        return false;
    }
    in_strike_band(view, striker, geometry, h, prey, &pg) || lunge_start_band(config, view, striker, geometry, h, prey, &pg)
}

/// **Two lunges that cross** (BONDS-CARCASS): whether the jaw's sweep `jaw_from` → `jaw_to`
/// met `prey` while the prey was itself lunging. [`meets_capsule`] tests the sweep against
/// where the prey is at the lunge's end; a prey lunging the other way at the same time moves
/// up to its own reach past the jaw meanwhile, so two Veilhounds lunging at each other from
/// under about a body length apart each ended behind the other's jaw and both missed, every
/// exchange. Here the sweep is taken relative to the prey's own lunge (its start
/// `from_x`/`from_z`, its motion since): the jaw meets it if that relative sweep comes within
/// reach of where its lunge began. Only a prey in its lunge, or whose lunge ended this tick or
/// the last (the bodies act in id order), is read; any other prey: false.
#[allow(clippy::too_many_arguments)]
pub(super) fn lunge_meets_lunger(
    config: &crate::FaunaConfig,
    view: &VoxelView<'_>,
    striker: &Animal,
    geometry: &crate::Body,
    h: &crate::Hunter,
    jaw_from: (f64, f64),
    jaw_to: (f64, f64),
    prey: &Animal,
) -> bool {
    let Some(ps) = prey.strike else { return false };
    let Some(ph) = prey.founder.and_then(|f| crate::settlement::strike_hunter(config, f)) else {
        return false;
    };
    let lunging = match ps.phase {
        StrikePhase::Lunge => true,
        StrikePhase::Recovery => ps.ticks_left.saturating_add(1) >= crate::Hunter::ticks(ph.recovery_s),
        StrikePhase::Windup => false,
    };
    if !lunging {
        return false;
    }
    let (dx, dz) = view.config.wrap_m().delta((ps.from_x, ps.from_z), (prey.pose.x, prey.pose.z));
    let began = Animal { pose: crate::Pose { x: ps.from_x, z: ps.from_z, ..prey.pose }, ..*prey };
    meets_capsule(config, view, striker, geometry, h, jaw_from, (jaw_to.0 - dx, jaw_to.1 - dz), &began)
}

/// **The lunge sweeps its band** (LJ-HUNT, [`crate::HuntConfig::lunge_sweeps_band`]): a
/// lanternjaw's lunge that stepped up or down a ledge on the way also meets a prey in the band
/// over the face it began on — the support face of its start column nearest the one it stands
/// on now, within its step limits. False off the switch, for another lineage, a perched
/// striker, or no lunge.
pub(super) fn lunge_start_band(
    config: &crate::FaunaConfig,
    view: &VoxelView<'_>,
    striker: &Animal,
    geometry: &crate::Body,
    h: &crate::Hunter,
    prey: &Animal,
    pg: &crate::Body,
) -> bool {
    let Some(s) = striker.strike else { return false };
    if !config.hunt.lunge_sweeps_band
        || striker.founder != Some(crate::Founder::Lanternjaw)
        || s.phase != StrikePhase::Lunge
        || striker.mobility.mode == crate::MobilityMode::Perched
    {
        return false;
    }
    let v = view.config.voxel_m;
    let Some((cx, cz)) = (crate::Pose { x: s.from_x, z: s.from_z, ..striker.pose }).column_in(v, view.config.wrap()) else {
        return false;
    };
    let limits = config.founder(crate::Founder::Lanternjaw).step_limits(v);
    // It stepped down at most `limits.down` from where it began, or up at most `limits.up`.
    match view.nearest_support(cx.rem_euclid(i64::from(view.config.width)), cz, striker.site.y, limits.up, limits.down) {
        Some(y) if y != striker.site.y => band_meets(view, crate::surface_m(y, v) + striker.wall_offset_m(), geometry, h, prey, pg),
        _ => false,
    }
}

/// The base of `striker`'s jaw band, metres: a perched body's pose height, a walker's
/// support face's top (plus its wall offset).
pub(super) fn band_base(view: &VoxelView<'_>, striker: &Animal) -> f64 {
    if striker.mobility.mode == crate::MobilityMode::Perched {
        striker.pose.y_m
    } else {
        crate::surface_m(striker.site.y, view.config.voxel_m) + striker.wall_offset_m()
    }
}

/// The strike capsule's height test ([`meets_capsule`]): the band from the striker's base up
/// its `strike_height_m` meets the prey's cylinder (`pg`, its body), its base on its support
/// face, or at its pose off the ground.
pub(crate) fn in_strike_band(
    view: &VoxelView<'_>,
    striker: &Animal,
    geometry: &crate::Body,
    h: &crate::Hunter,
    prey: &Animal,
    pg: &crate::Body,
) -> bool {
    band_meets(view, band_base(view, striker), geometry, h, prey, pg)
}

/// Whether the jaw band over the base `s0` (metres) meets `prey`'s cylinder (`pg`, its body).
pub(super) fn band_meets(view: &VoxelView<'_>, s0: f64, geometry: &crate::Body, h: &crate::Hunter, prey: &Animal, pg: &crate::Body) -> bool {
    let v = view.config.voxel_m;
    let band = (s0, s0 + h.strike_height_m(geometry));
    // A body off the ground (perched, flying, climbing, gliding) has its base at its
    // pose's height; a walker's is its support face's top.
    let p0 = if matches!(
        prey.mobility.mode,
        crate::MobilityMode::Perched | crate::MobilityMode::Fly | crate::MobilityMode::Climb | crate::MobilityMode::Glide
    ) && prey.pose.y_m.is_finite()
    {
        prey.pose.y_m
    } else {
        crate::surface_m(prey.site.y, v) + prey.wall_offset_m()
    };
    let body = (p0, p0 + pg.height_m);
    body.0 < band.1 && band.0 < body.1
}

/// The prey whose cylinder meets the **strike capsule** now — forward from the jaw by
/// `strike_reach` over the jaw band — nearest the jaw first; `None` when there is none
/// (predation §2.3). The prey list and the size window are [`crate::is_prey_of`]'s.
pub(crate) fn prey_in_capsule(
    fauna: &(impl crate::live::AsSee + ?Sized),
    i: usize,
    view: &VoxelView<'_>,
    geometry: &crate::Body,
    h: &crate::Hunter,
) -> Option<u64> {
    let a = fauna.see().animals[i];
    prey_in_capsule_as(fauna, i, &a, view, geometry, h)
}

/// [`prey_in_capsule`] for body `i` standing as `a` (ACT-LANE: the motion pass's plan reads
/// the body as its motion left it, and the others as the act began: [`Plan::Prey`]).
pub(super) fn prey_in_capsule_as(
    fauna: &(impl crate::live::AsSee + ?Sized),
    i: usize,
    a: &Animal,
    view: &VoxelView<'_>,
    geometry: &crate::Body,
    h: &crate::Hunter,
) -> Option<u64> {
    #[cfg(feature = "profile")]
    let _scan = ap::nested(Stage::PreyScan);
    let fauna = &fauna.see();
    if a.mobility.climb.is_some()
        || (a.founder == Some(crate::Founder::Seedporter) && fauna.night.since_set_h.is_finite()) {
        return None;
    }
    let ring = view.config.wrap_m();
    let jaw = jaw_of(
        a.pose.x,
        a.pose.z,
        a.pose.heading_rad,
        geometry.length_m,
        h.jaw_forward_length_fraction,
    );
    let reach = h.strike_reach_length_fraction * geometry.length_m;
    let tip = (
        jaw.0 + reach * a.pose.heading_rad.sin(),
        jaw.1 + reach * a.pose.heading_rad.cos(),
    );
    // The pack seam (R3): a pack member's window is its nearby adult packmates' body.
    let window = crate::pack::window_body(fauna, i, ring);
    // D2b: a patroller strikes only a prey its attack choice accepts this window.
    let choosy = fauna.config.hunt.patrol && (a.founder == Some(crate::Founder::Lanternjaw) && fauna.controllers.layer(a.id) == crate::Layer::Heuristic);
    // VH-TACTICS (§11.4): a tactics hound strikes its target, or a young body it substitutes.
    let rule = crate::pack::tactics::strike_rule(fauna, i);
    let mut best: Option<(f64, u64)> = None;
    let mut chosen: Option<(f64, u64)> = None;
    let mut projected = None;
    // ACT-LANE: no body farther from the jaw's reach than `far` meets the capsule (the first
    // test of [`meets_capsule`], with the widest body any lineage grows: a body is its adult
    // width scaled down), so the far ones are passed over before the table's tests. The same
    // answer, for a scan that reads every body.
    let widest = Founder::ALL.iter().map(|&f| fauna.config.founder(f).adult_width_m).fold(0.0_f64, |m, w| if w.is_nan() { f64::INFINITY } else { m.max(w) });
    let far = geometry.footprint_radius() + widest / 2.0;
    for o in &fauna.animals {
        // BONDS P4: a meeting's rival (a grown hound, [`crate::pack::tactics::contest_rival`])
        // is struck whatever the prey list and window say.
        let rival = rule.as_ref().is_some_and(|r| r.rival == Some(o.id));
        let far_off = segment_distance(jaw, tip, (o.pose.x, o.pose.z), ring) > far;
        #[cfg(test)]
        assert!(!far_off || !meets_capsule(&fauna.config, view, a, geometry, h, jaw, tip, o), "ACT-LANE: a body past the scan's bound meets the capsule");
        if o.id == a.id
            || far_off
            || o.mobility.climb.is_some()
            || !(rival || crate::predation::is_prey_in_window(&fauna.config, a, o, window))
            || !meets_capsule(&fauna.config, view, a, geometry, h, jaw, tip, o)
            || (!rival && choosy && fauna.config.hunt.strike_chosen_only && !crate::hunt::accepts(&fauna.config, a, o, fauna.tick))
            || rule.as_ref().is_some_and(|r| !r.allows(o.id))
        {
            continue;
        }
        // Check the same delivered sweep as resolve. Predict once, without changing
        // the world or paying a strike cost; prey can still move during the windup.
        let (end, from, to) = projected.get_or_insert_with(|| {
            let mut end = *a;
            let phys = fauna.config.founder(a.founder.expect("a founder body"));
            end.strike = Some(Strike { phase: StrikePhase::Lunge, ticks_left: crate::Hunter::ticks(h.lunge_s), prey: o.id, from_x: a.pose.x, from_z: a.pose.z, lure: false });
            for _ in 0..crate::Hunter::ticks(h.lunge_s) {
                advance_lunge(&fauna.config, view, &mut end, phys, h, geometry);
            }
            let (from, to) = lunge_jaws(&end, geometry, h, (a.pose.x, a.pose.z));
            (end, from, to)
        });
        if !meets_capsule(&fauna.config, view, end, geometry, h, *from, *to, o) {
            continue;
        }
        let (dx, dz) = ring.delta((jaw.0, jaw.1), (o.pose.x, o.pose.z));
        let d = dx * dx + dz * dz;
        if rule.as_ref().is_some_and(|r| r.target == Some(o.id) || r.rival == Some(o.id)) {
            chosen = Some((d, o.id));
        }
        if best.is_none_or(|(b, _)| d < b) {
            best = Some((d, o.id));
        }
    }
    // Its target first; else the nearest substitute.
    chosen.or(best).map(|(_, id)| id)
}

/// **STILL-REST: the strike a turn in place would give** body `a` at `prey`: whether, faced
/// straight at it where it stands, its strike capsule meets the prey now and the lunge it
/// would then deliver ([`prey_in_capsule`]'s projected sweep, [`advance_lunge`] over the
/// terrain) still meets it. A catch that waits for a prey turns in place until the capsule
/// takes it; a prey this refuses no turn ever brings into a strike (a seedporter on a ledge's
/// lip faced at a bellwing hanging under the overhang beyond it: the lunge cannot step off).
pub(crate) fn faced_lunge_meets(
    config: &crate::FaunaConfig,
    view: &VoxelView<'_>,
    a: &Animal,
    geometry: &crate::Body,
    h: &crate::Hunter,
    prey: &Animal,
) -> bool {
    let Some(founder) = a.founder else { return false };
    let ring = view.config.wrap_m();
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (prey.pose.x, prey.pose.z));
    let mut faced = *a;
    faced.pose.heading_rad = dx.atan2(dz).rem_euclid(std::f64::consts::TAU);
    let heading = faced.pose.heading_rad;
    let jaw = jaw_of(faced.pose.x, faced.pose.z, heading, geometry.length_m, h.jaw_forward_length_fraction);
    let reach = h.strike_reach_length_fraction * geometry.length_m;
    let tip = (jaw.0 + reach * heading.sin(), jaw.1 + reach * heading.cos());
    if !meets_capsule(config, view, &faced, geometry, h, jaw, tip, prey) {
        return false;
    }
    let phys = config.founder(founder);
    let mut end = faced;
    end.strike = Some(Strike { phase: StrikePhase::Lunge, ticks_left: crate::Hunter::ticks(h.lunge_s), prey: prey.id, from_x: a.pose.x, from_z: a.pose.z, lure: false });
    for _ in 0..crate::Hunter::ticks(h.lunge_s) {
        advance_lunge(config, view, &mut end, phys, h, geometry);
    }
    let (from, to) = lunge_jaws(&end, geometry, h, (a.pose.x, a.pose.z));
    meets_capsule(config, view, &end, geometry, h, from, to, prey)
}

/// **Bodies block** (VH-TACTICS, §11.4): the first body a lunge's jaw sweep from `from` to
/// `to` meets, if it is not `prey` and lies before it along the sweep — an adult standing
/// between a hound and a calf. `None`: nothing comes before the prey.
pub(super) fn first_in_sweep(config: &crate::FaunaConfig, view: &VoxelView<'_>, fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, geometry: &crate::Body, h: &crate::Hunter, from: (f64, f64), to: (f64, f64), prey: &Animal) -> Option<Animal> {
    let fauna = &fauna.see();
    let ring = view.config.wrap_m();
    let (sx, sz) = ring.delta((from.0, from.1), (to.0, to.1));
    let len2 = sx * sx + sz * sz;
    let along = |o: &Animal| {
        let (ox, oz) = ring.delta((from.0, from.1), (o.pose.x, o.pose.z));
        if len2 > 0.0 { (ox * sx + oz * sz) / len2 } else { 0.0 }
    };
    let at = along(prey);
    fauna
        .animals
        .iter()
        .filter(|o| o.id != a.id && o.id != prey.id && o.attached.is_none() && o.mobility.climb.is_none())
        .filter(|o| meets_capsule(config, view, a, geometry, h, from, to, o))
        .map(|o| (along(o), *o))
        // Ahead of where the jaw's sweep began, short of the prey.
        .filter(|(s, _)| *s > 0.0 && *s < at)
        .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.id.cmp(&y.1.id)))
        .map(|(_, o)| o)
}

/// Advance one lunge tick, on a copy when checking a prospective strike. The
/// terrain-constrained motion is shared with resolution so a nominal reach through
/// a wall or across an unsteppable face cannot start an endless series of misses.
pub(super) fn advance_lunge(
    config: &crate::FaunaConfig,
    view: &VoxelView<'_>,
    a: &mut Animal,
    phys: &crate::FounderPhysiology,
    h: &crate::Hunter,
    geometry: &crate::Body,
) {
    let founder = a.founder.expect("a founder body");
    let manifest = config.manifest(founder);
    let reach = h.strike_reach_length_fraction * geometry.length_m;
    let per_tick = reach / f64::from(crate::Hunter::ticks(h.lunge_s));
    let lunge = Actions {
        forward: per_tick / (manifest.cruise_m_per_s * DT),
        turn: 0.0,
        feed: 0.0,
    };
    let mut standing_y = a.site.y;
    if a.mobility.mode != crate::MobilityMode::Perched {
        body::resolve_motion(
            view,
            &mut a.pose,
            &mut standing_y,
            &manifest,
            geometry,
            phys.wade_depth_m(geometry),
            phys.step_limits(view.config.voxel_m),
            config.life.wall_friction,
            lunge,
        );
    }
    if let Some((cx, cz)) = a.pose.column_in(view.config.voxel_m, view.config.wrap()) {
        a.site = Site {
            x: cx.rem_euclid(i64::from(view.config.width)) as u32,
            y: standing_y,
            z: cz,
        };
    }
}

/// The jaw sweep actually delivered by the lunge; a perched catch extends its
/// arms, while a ground catch uses the body's terrain-constrained endpoint.
pub(super) fn lunge_jaws(
    a: &Animal,
    geometry: &crate::Body,
    h: &crate::Hunter,
    from: (f64, f64),
) -> ((f64, f64), (f64, f64)) {
    let heading = a.pose.heading_rad;
    let jaw_from = jaw_of(
        from.0,
        from.1,
        heading,
        geometry.length_m,
        h.jaw_forward_length_fraction,
    );
    let jaw_to = if a.mobility.mode == crate::MobilityMode::Perched {
        let reach = h.strike_reach_length_fraction * geometry.length_m;
        (
            jaw_from.0 + reach * heading.sin(),
            jaw_from.1 + reach * heading.cos(),
        )
    } else {
        jaw_of(
            a.pose.x,
            a.pose.z,
            heading,
            geometry.length_m,
            h.jaw_forward_length_fraction,
        )
    };
    (jaw_from, jaw_to)
}

/// One tick of a strike's **windup** or **lunge** (predation §2.3). The windup is a
/// crouch; at its end the strike's cost is paid, hit or miss, and the lunge begins. The
/// lunge moves the body forward `strike_reach` over its ticks under the ordinary step rule
/// — its own motion paid inside the strike cost — and on its last tick the jaw's swept
/// capsule is tested against the prey's cylinder **where the prey is now**: a miss by
/// geometry, or a contact, which the prey then dodges or takes as a [`Hit`] event.
#[allow(clippy::too_many_arguments)]
pub(super) fn strike_tick(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    phys: &crate::FounderPhysiology,
    h: crate::Hunter,
    seed: u64,
    tick: u64,
    hits: &mut Vec<Hit>,
) {
    #[cfg(feature = "profile")]
    let _act_part = ap::nested(Stage::Strike);
    let founder = fauna.animals[i].founder.expect("a founder body");
    let mut s = fauna.animals[i].strike.expect("a strike in progress");
    fauna.animals[i].state = State::Resting;
    if s.phase == StrikePhase::Windup {
        s.ticks_left = s.ticks_left.saturating_sub(1);
        if s.ticks_left > 0 {
            fauna.animals[i].strike = Some(s);
            return;
        }
        // The lunge: paid now, whatever it meets.
        let body = fauna.animals[i].body;
        let cost = h.strike_cost_s * phys.core.maintenance_per_s * body;
        respire(fauna, i, cost, Respiration::Hunt);
        // FINDINGS-FIX-2: the lure draw at the lunge, before its loom closes the visit.
        let lure = s.lure || crate::light::drawn_to_lure(fauna, s.prey);
        let a = &fauna.animals[i];
        s = Strike {
            phase: StrikePhase::Lunge,
            ticks_left: crate::Hunter::ticks(h.lunge_s),
            from_x: a.pose.x,
            from_z: a.pose.z,
            lure,
            ..s
        };
    }
    // One lunge tick: `strike_reach / lunge ticks` forward, turn held still.
    let geometry = phys.body_at(fauna.animals[i].body);
    let (core, animals) = fauna.split();
    advance_lunge(&core.config, view, &mut animals[i], phys, &h, &geometry);
    s.ticks_left = s.ticks_left.saturating_sub(1);
    if s.ticks_left > 0 {
        fauna.animals[i].strike = Some(s);
        return;
    }
    // Contact: the jaw's sweep from where the lunge began to where it ended.
    let a = fauna.animals[i];
    let (jaw_from, jaw_to) = lunge_jaws(&a, &geometry, &h, (s.from_x, s.from_z));
    let prey = fauna
        .animals
        .binary_search_by_key(&s.prey, |p| p.id)
        .ok()
        .map(|j| fauna.animals[j]);
    // VH-TACTICS (§11.4): a lunge contacts the first body along its path. A body before the
    // prey that the strike takes (its list and window) takes it; any other blocks it.
    let mut blocked = false;
    let prey = match prey {
        Some(p) if h.lunge_blocks && meets_capsule(&fauna.config, view, &a, &geometry, &h, jaw_from, jaw_to, &p) => {
            match first_in_sweep(&fauna.config, view, fauna, &a, &geometry, &h, jaw_from, jaw_to, &p) {
                Some(b) => {
                    let ring = view.config.wrap_m();
                    let window = crate::pack::window_body(fauna, i, ring);
                    fauna.ledger_mut().lunges_blocked += 1;
                    if crate::predation::is_prey_in_window(&fauna.config, &a, &b, window) {
                        Some(b)
                    } else {
                        blocked = true;
                        Some(p)
                    }
                }
                None => Some(p),
            }
        }
        p => p,
    };
    if let Some(p) = prey {
        let contact = !blocked
            && (meets_capsule(&fauna.config, view, &a, &geometry, &h, jaw_from, jaw_to, &p)
                || lunge_meets_lunger(&fauna.config, view, &a, &geometry, &h, jaw_from, jaw_to, &p))
            && (founder != crate::Founder::Seedporter || crate::is_prey_of(&fauna.config, &a, &p));
        if sp_miss_tap(&a, &p) {
            let pg = crate::body_of(&fauna.config, &p).unwrap();
            let horizontal = segment_distance(jaw_from, jaw_to, (p.pose.x, p.pose.z), view.config.wrap_m());
            eprintln!("SPMISS contact tick={} hunter={} prey={} contact={} fled={} lure={} distance={} radius={} band={} takeable={} ax={} az={} ay={} px={} pz={} py={} mode={:?} reach={} length={}", tick, a.id, p.id, contact, crate::flush::fled(fauna, p.id), s.lure, horizontal, geometry.footprint_radius() + pg.footprint_radius(), in_strike_band(view, &a, &geometry, &h, &p, &pg), crate::is_prey_of(&fauna.config, &a, &p), a.pose.x, a.pose.z, a.pose.y_m, p.pose.x, p.pose.z, p.pose.y_m, p.mobility.mode, h.strike_reach_length_fraction * geometry.length_m, geometry.length_m);
        }
        // FLUSH: a jaw that closed on air because its prey had burst away from it.
        if !contact && crate::flush::fled(fauna, p.id) {
            if let Some(pf) = p.founder {
                fauna.ledger_mut().flush_escapes_by_founder[pf.index()] += 1;
            }
        }
        // HUNT-ESCAPE: a grown body with a counter-strike answers the strike that reached it.
        if contact {
            if let Some(answer) = counter_answer(&fauna.config, view, &a, jaw_to, &p) {
                hits.push(answer);
            }
        }
        if contact {
            let pf = p.founder.expect("a prey has a lineage");
            let pp = *fauna.config.founder(pf);
            let ring = view.config.wrap_m();
            let (dx, dz) = ring.delta((p.pose.x, p.pose.z), (a.pose.x, a.pose.z));
            let (fx, fz) = p.pose.forward();
            let from_rear = dx * fx + dz * fz < 0.0;
            let cap = pp.core.reserve_of(p.body);
            let condition = if cap > 0.0 { p.reserve / cap } else { 0.0 };
            // D5 (S2): a live prey's awareness is whether its record holds the striker.
            let (awareness, aware) = {
                let record = fauna.percept(p.id);
                (
                    crate::vigil::awareness(&fauna.config, &p, record, a.id, tick),
                    crate::vigil::aware_of(&fauna.config, record, a.id, tick),
                )
            };
            if pp.senses.live && p.state != State::Asleep {
                if aware {
                    fauna.ledger_mut().vigil.aware_strikes[pf.index()] += 1;
                } else {
                    fauna.ledger_mut().vigil.unaware_strikes[pf.index()] += 1;
                }
            }
            // HUNKER: a hunkered prey neither dodges nor runs; its shield may turn the strike,
            // and turned over by the pack it has no armour at all.
            let guard = crate::vigil::guard(&fauna.config, &p, fauna.percept(p.id), tick);
            let (chance, armour) = match guard {
                crate::vigil::Guard::Open => {
                    (crate::dodge_chance_with(&fauna.config.predation, pp.agility, awareness, from_rear, condition), pp.armour)
                }
                crate::vigil::Guard::Shield(_) => (0.0, pp.armour),
                crate::vigil::Guard::Bared => (0.0, 0.0),
            };
            let glanced = match guard {
                // A keyed draw of its own, apart from the dodge's.
                crate::vigil::Guard::Shield(shield) => crate::dodges(shield, seed ^ GLANCE_KEY, a.id, p.id, tick),
                _ => false,
            };
            // HERD: a closed adult between the jaw and its calf obstructs the lunge.
            // Its own keyed draw avoids changing the existing shield/dodge draws.
            let exposure = crate::vigil::shelter_exposure(fauna, &p, &a, view.config.wrap_m(), view.config.voxel_m);
            let covered = crate::dodges(1.0 - exposure, seed ^ 0x5348_454C_5445_5200, a.id, p.id, tick);
            if sp_miss_tap(&a, &p) {
                eprintln!("SPMISS defence tick={} hunter={} prey={} chance={} awareness={} agility={} aspect={} condition={} covered={} glanced={} dodged={}", tick, a.id, p.id, chance, awareness, pp.agility, from_rear, condition, covered, glanced, crate::dodges(chance, seed, a.id, p.id, tick));
            }
            if covered {
                // A missed reach: no damage, no body transfers, and normal recovery below.
            } else if glanced {
                fauna.ledger_mut().vigil.glances[pf.index()] += 1;
            } else if crate::dodges(chance, seed, a.id, p.id, tick) {
                fauna.ledger_mut().dodges_by_founder[founder.index()] += 1;
            } else {
                // Counted when `apply_hit` lands it on a live prey, not here.
                let damage = if p.body > 0.0 {
                    // A retracted amphibious body is closed (AMPHIBIOUS-SNAIL): slower
                    // to eat, not immune.
                    let closed = match pp.amphibious {
                        Some(am) if p.mobility.retract_ticks > 0 => 1.0 - am.retract_armour,
                        _ => 1.0,
                    };
                    h.strike_power * (phys.size(a.body) / pp.size(p.body)) * (1.0 - armour) * closed
                } else {
                    1.0
                };
                hits.push(Hit {
                    prey: p.id,
                    damage,
                    by: founder,
                    striker: a.id,
                    lure: s.lure,
                    counter: false,
                });
            }
        }
    }
    if prey.is_none() && founder == crate::Founder::Seedporter && sp_miss_enabled() {
        eprintln!("SPMISS missing tick={} hunter={} prey={} lure={}", tick, a.id, s.prey, s.lure);
    }
    fauna.animals[i].strike = Some(Strike {
        phase: StrikePhase::Recovery,
        ticks_left: crate::Hunter::ticks(h.recovery_s),
        ..s
    });
}

/// **The counter-strike** ([`crate::Counter`], HUNT-ESCAPE): the answer of a grown `prey`
/// with a counter to the strike of `striker` that reached it, its jaw ending at `jaw_to` —
/// a [`Hit`] on the striker, `damage × (S_prey / S_striker) × (1 − the striker's armour)`,
/// when that jaw is within the counter's reach of the prey's footprint. `None` for a
/// juvenile, a rider, a lineage with no counter, or a jaw out of its reach.
pub(super) fn counter_answer(config: &crate::FaunaConfig, view: &VoxelView<'_>, striker: &Animal, jaw_to: (f64, f64), prey: &Animal) -> Option<Hit> {
    let pf = prey.founder?;
    // LS-DEFEND (§3.3, one kick, one budget): a lineage with a kick answers a landed bite
    // only through its kick-back ([`crate::kick::kick_back`]), never a second, free counter.
    if config.founder(pf).kick.is_some() {
        return None;
    }
    let c = config.founder(pf).counter?;
    let sf = striker.founder?;
    if prey.attached.is_some() || prey.body < crate::effective_config(config, prey).birth_body || !(striker.body > 0.0) {
        return None;
    }
    let pg = crate::body_of(config, prey)?;
    let ring = view.config.wrap_m();
    let (dx, dz) = ring.delta((prey.pose.x, prey.pose.z), (jaw_to.0, jaw_to.1));
    if (dx * dx + dz * dz).sqrt() > pg.footprint_radius() + c.reach {
        return None;
    }
    let armour = config.founder(sf).armour;
    let damage = c.damage * (config.founder(pf).size(prey.body) / config.founder(sf).size(striker.body)) * (1.0 - armour).clamp(0.0, 1.0);
    (damage.is_finite() && damage > 0.0).then_some(Hit { prey: striker.id, damage, by: pf, striker: prey.id, lure: false, counter: true })
}

/// The key the shield's glance draw is salted with, apart from the dodge's (a pure numeric).
pub(super) const GLANCE_KEY: u64 = 0x6c61_6e63_6500_0001;

/// **One [`Hit`] applied** (predation §2.4, §2.5): the wound adds, the hit wakes the prey
/// and keeps it up for [`crate::PredationConfig::alert_s`], and a wound of 1 kills — the whole body to
/// carrion on its face, a carcass record on the pool, departed `Killed { by }`. A prey
/// that is gone already is left alone: it dies once.
pub(crate) fn apply_hit(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, prey: u64, damage: f64, by: Founder, view: Option<&VoxelView<'_>>) {
    if fauna.animals.binary_search_by_key(&prey, |a| a.id).is_err() {
        return;
    }
    // A hit is counted where it lands: on a prey still alive.
    fauna.ledger_mut().hits_by_founder[by.index()] += 1;
    wound(fauna, flora, prey, damage, by, view);
}

/// **A counter-strike applied** ([`counter_answer`], HUNT-ESCAPE): the attacker `hit.prey`
/// takes the wound by the hit path ([`wound`]); the answering body `hit.striker`, if it
/// still lives, pays its counter's cost. Booked as a counter, not a hit.
pub(super) fn apply_counter(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, hit: &Hit, view: Option<&VoxelView<'_>>) {
    if fauna.animals.binary_search_by_key(&hit.prey, |a| a.id).is_err() {
        return;
    }
    fauna.ledger_mut().counters_by_founder[hit.by.index()] += 1;
    fauna.ledger_mut().counter_wound_by_founder[hit.by.index()] += hit.damage;
    if let Ok(k) = fauna.animals.binary_search_by_key(&hit.striker, |a| a.id) {
        let phys = *fauna.config.founder(hit.by);
        if let Some(c) = phys.counter {
            let cost = c.cost * phys.core.maintenance_per_s * fauna.animals[k].body;
            respire(fauna, k, cost, Respiration::Hunt);
        }
    }
    wound(fauna, flora, hit.prey, hit.damage, hit.by, view);
}

/// The wound of a hit on the live body `prey` ([`apply_hit`]'s, less its booking).
pub(super) fn wound(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, prey: u64, damage: f64, by: Founder, view: Option<&VoxelView<'_>>) {
    let Ok(j) = fauna.animals.binary_search_by_key(&prey, |a| a.id) else {
        return;
    };
    let alert_s = fauna.config.predation.alert_s;
    let harmed = damage.is_finite() && damage > 0.0;
    let young = crate::roam::young_of_mother(&fauna.config, &fauna.animals[j]);
    if let (true, Some(f)) = (harmed, fauna.animals[j].founder) {
        let t = &mut fauna.harm_tally;
        t.wounds[by.index()][f.index()] += 1;
        if young {
            t.young_wounds[by.index()][f.index()] += 1;
        }
    }
    let (mut core, animals) = fauna.split();
    let a = &mut animals[j];
    if harmed {
        a.drink_goal = None;
        a.wound += damage;
    }
    if a.state == State::Asleep {
        a.state = State::Resting;
        if let Some(f) = a.founder {
            core.ledger_mut().sleep_flips_by_founder[f.index()] += 1;
        }
    }
    a.rest = None;
    a.alert_ticks = u32::try_from(cubarium_voxel::ticks_at_least_one(alert_s)).unwrap_or(u32::MAX);
    if a.wound >= 1.0 {
        if let (true, Some(f)) = (young, a.founder) {
            core.harm_tally.young_kills[by.index()][f.index()] += 1;
        }
        kill(fauna, flora, j, Departure::Killed { by }, view);
    }
}

/// A death by `cause` of the body at `j`, now: an open gestation is resolved first, then
/// the whole body becomes its remains record ([`crate::Remains`]) and the death is booked,
/// by the one path every death that leaves a body takes ([`lay_remains`]).
pub(super) fn kill(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, j: usize, cause: Departure, view: Option<&VoxelView<'_>>) {
    kill_into(fauna, flora, j, cause, view, None);
}

/// The same kill path; an immediate eater (the killer, a groomer) takes its first bite off
/// the fresh body before the record is laid.
pub(crate) fn kill_into(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, j: usize, cause: Departure, view: Option<&VoxelView<'_>>, eater: Option<u64>) {
    let rule = body::effective_config(&fauna.config, &fauna.animals[j]).reproduction;
    fail_gestation(fauna, j, &rule);
    // BELLWING-LIFE: her nest fails to the litter at the nest, not into the carcass.
    crate::nesting::book_death(fauna, j, cause);
    crate::nesting::lose_nest(fauna, flora, j);
    if crate::pack::hound(&fauna.config, &fauna.animals[j]) && crate::social::dependent(&fauna.config, &fauna.animals[j]) {
        fauna.ledger_mut().pups_lost_other += 1;
    }
    // S3: a kill of a prey drawn to a lure.
    if let (Departure::Killed { by }, Some(f)) = (cause, fauna.animals[j].founder) {
        if crate::light::drawn_to_lure(fauna, fauna.animals[j].id) {
            fauna.ledger_mut().lure_kills[f.index()] += 1;
        }
        // S3b: a prey with a light sense still naive about the lure's class to its eye (cyan, or near-IR when the lure mimics a flower).
        if fauna.config.founder(f).senses.light_m > 0.0 && crate::light::naive(fauna, fauna.animals[j].id, f) {
            fauna.ledger_mut().naive_kills[by.index()][f.index()] += 1;
        }
    }
    if let (Departure::Killed { by }, Some(Founder::Browser)) = (cause, fauna.animals[j].founder) {
        let prey = &fauna.animals[j];
        let posture = if prey.body < fauna.config.founder(Founder::Browser).core.birth_body {
            if fauna.world_geometry.is_some_and(|(_, vm)| crate::vigil::sheltered(fauna, prey, fauna.geometry_wrap(), vm)) { 0 } else { 1 }
        } else if prey.hunkered { 2 } else if fauna.percept(prey.id).is_some_and(|p| p.vigil.running(fauna.tick)) { 3 } else { 4 };
        fauna.ledger_mut().vigil.grazer_kills_by_posture[by.index()][posture] += 1;
    }
    sp_miss_depart(fauna, &fauna.animals[j], cause);
    let a = fauna.animals.remove(j);
    // BONDS stage 1: the survivors forget the dead (a widowed mate may pair again).
    crate::bonded::forget_dead(fauna, &[a.id]);
    fauna.controllers.take(a.id);
    fauna.side.trapped.remove(&a.id);
    fauna.side.drop_plans.remove(&a.id);
    fauna.side.wading.remove(&a.id);
    fauna.side.flushes.remove(&a.id);
    fauna.free_riders(&a, view);
    if let (Departure::Killed { by }, Some(f)) = (cause, a.founder) {
        fauna.ledger_mut().funnel[by.index()][f.index()][crate::perception::KILLED] += 1;
        if let Some(r) = fauna.census_readout_mut() {
            r.predation.push(crate::CensusPredation { prey_id: a.id, predator: by, prey: f, prey_body: a.body, kill: true });
        }
        // HUNKER's readout: the kill by the prey's age class.
        if a.body < fauna.config.founder(f).core.birth_body {
            fauna.ledger_mut().vigil.kills_juvenile[f.index()] += 1;
        } else {
            fauna.ledger_mut().vigil.kills_adult[f.index()] += 1;
        }
    }
    let ground = view.map(|v| crate::remains::lie(v, &fauna.config, a.founder, a.body, a.pose, a.site));
    lay_remains(fauna, flora, &a, cause, eater, ground);
}

/// An ordinary death (starved, drowned, dried out, aged, fallen): the body becomes its
/// remains record over its footprint ([`lay_remains`]), as a kill's does.
pub(super) fn bury_corpse(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, a: &Animal, cause: Departure, view: &VoxelView<'_>) {
    let ground = crate::remains::lie(view, &fauna.config, a.founder, a.body, a.pose, a.site);
    lay_remains(fauna, flora, a, cause, None, Some(ground));
}

/// **CARCASS: the faces a body's corpse sheds to.** The body's own face first, then the
/// support face of every other column its footprint disc overlaps (the collision disc,
/// [`crate::Body::footprint_radius`], at its pose: the overlap test is the sweep's own,
/// strict), in `x` then `z` order: each column's face nearest the body's layer within
/// its lineage's step ([`VoxelView::nearest_support`], the step rule's question). A column
/// with no such face (a ledge's edge, a wall, past a ring's wall) takes nothing; a body
/// with no geometry, or whose disc reaches no other face, sheds to its own face alone.
/// Each column once, however small the world.
/// (Tests: the death paths read it through [`crate::remains::lie`], which keeps only the faces
/// that hold the body.)
#[cfg(test)]
pub(crate) fn corpse_faces(view: &VoxelView<'_>, config: &crate::FaunaConfig, a: &Animal) -> Vec<Site> {
    body_faces(view, config, a.founder, a.body, a.pose, a.site)
}

/// [`corpse_faces`] for a body of lineage `founder` and size `body` lying at `pose` on `site`
/// (a remains record, where it lies).
pub(crate) fn body_faces(view: &VoxelView<'_>, config: &crate::FaunaConfig, founder: Option<Founder>, body: f64, pose: crate::Pose, site: Site) -> Vec<Site> {
    let mut faces = vec![site];
    let Some(f) = founder else { return faces };
    let phys = config.founder(f);
    let r = phys.body_at(body).footprint_radius();
    let c = view.config;
    let v = c.voxel_m;
    let (cx, cz) = (pose.x, pose.z);
    if !(r > 0.0) || !(v > 0.0) || !cx.is_finite() || !cz.is_finite() {
        return faces;
    }
    let step = phys.step_limits(v);
    let wrap = c.wrap();
    let (x0, x1) = (((cx - r) / v).floor() as i64, ((cx + r) / v).floor() as i64);
    let (z0, z1) = (((cz - r) / v).floor() as i64, ((cz + r) / v).floor() as i64);
    for x in x0..=x1 {
        for z in z0..=z1 {
            let Some((wx, wz)) = wrap.col(x, z) else { continue };
            if faces.iter().any(|s| s.x == wx && s.z == wz) {
                continue;
            }
            let qx = cx.clamp(x as f64 * v, (x as f64 + 1.0) * v);
            let qz = cz.clamp(z as f64 * v, (z as f64 + 1.0) * v);
            let (dx, dz) = (cx - qx, cz - qz);
            if dx * dx + dz * dz >= r * r {
                continue;
            }
            if let Some(y) = view.nearest_support(i64::from(wx), wz, site.y, step.down, step.up) {
                faces.push(Site { x: wx, y, z: wz });
            }
        }
    }
    faces
}

/// **REMAINS: the one path a dead body takes** ([`crate::Remains`]), whatever killed it.
/// The whole animal, whatever is left of it (a corpse with no organic matter left is still a
/// corpse with mineral in it), stays on this layer as its record, lying at its pose on its
/// face with the faces that hold it under its footprint (`ground`, [`crate::remains::lie`]: a
/// body whose ground is gone comes down its column; `None` without the ground at hand: its own
/// face, read again at the next settle); the stomach's raw food goes with it as raw matter.
/// An immediate `eater` (a killer, a groomer) takes its first bite off the fresh body first,
/// as far as its stomach has room. The death is booked. The record holds what the body held at
/// death, before the bite, so a kill and an ordinary death of the same body lay the same record.
fn lay_remains(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, a: &Animal, cause: Departure, eater: Option<u64>, ground: Option<(Site, Vec<Site>)>) {
    let (site, faces) = ground.unwrap_or_else(|| {
        fauna.remains_ground = None;
        (a.site, vec![a.site])
    });
    let fed = a.stomach.total();
    let at_death = corpse_contents(a);
    let mut record = crate::Remains {
        id: a.id,
        lineage: a.founder,
        body: a.body,
        // It lies on its face: a body that died aloft or on a wall comes down to it.
        pose: crate::Pose { y_m: fauna.world_geometry.map_or(a.pose.y_m, |(_, v)| crate::encounter::surface_m(site.y, v)), ..a.pose },
        site,
        faces,
        died_tick: fauna.tick,
        cause,
        held: at_death,
        at_death,
        rot: 0.0,
    };
    if let Some(i) = eater.and_then(|id| fauna.animals.binary_search_by_key(&id, |a| a.id).ok()) {
        let f = fauna.animals[i].founder.expect("a corpse eater");
        let room = (fauna.config.founder(f).gut.capacity(fauna.animals[i].body) - fauna.animals[i].stomach.organic()).max(0.0);
        let taken = crate::remains::take(&mut record, room);
        if taken.organic > 0.0 {
            // Internal body-to-stomach transfer, not an intake across the flora boundary.
            fauna.ledger_mut().book_eaten_remains(taken);
            fauna.animals[i].bite = crate::LastBite(Some(Site { y: site.y + 1, ..site }));
            if let Some(prey) = a.founder {
                fauna.ledger_mut().eaten_carrion_by_founder_prey[f.index()][prey.index()] += taken.organic;
            }
            let taken = ingest_bite(fauna, i, flora, Food::Carrion, taken, false);
            fauna.ledger_mut().eaten_carrion_by_founder[f.index()] += taken.organic;
            if crate::remains::is_prey(cause) {
                fauna.census_books_mut().kill_swallowed_by_founder[f.index()] += taken.organic;
            }
        }
    }
    crate::remains::insert(&mut fauna.remains, record);
    let l = fauna.ledger_mut();
    l.stomach_out.organic += fed.organic;
    l.stomach_out.mineral += fed.mineral;
    l.stomach_out.energy += fed.energy;
    fauna.ledger_mut().deaths += 1;
    fauna.ledger_mut().book_departure(a, cause);
}

/// What a blocked climber did with the face in front of it.
pub(super) enum Attach {
    /// It is on the face now.
    Climbing,
    /// The way along the face was shut (an overhang, a roof, no room at the far end): it
    /// turned round.
    TurnedBack,
    /// There was no face: it stays blocked, as any body does.
    Nothing,
}

/// The axis step `(dx, dz)` nearest a heading, and the heading that points exactly along
/// it (`Pose::forward` is `(sin h, cos h)`).
pub(super) fn axis_of(heading: f64) -> ((i64, i64), f64) {
    let (fx, fz) = (heading.sin(), heading.cos());
    let dir = if fx.abs() >= fz.abs() {
        (if fx >= 0.0 { 1 } else { -1 }, 0)
    } else {
        (0, if fz >= 0.0 { 1 } else { -1 })
    };
    (dir, heading_of(dir))
}

/// The heading that points exactly along an axis step.
pub(super) fn heading_of(dir: (i64, i64)) -> f64 {
    match dir {
        (1, 0) => std::f64::consts::FRAC_PI_2,
        (-1, 0) => 3.0 * std::f64::consts::FRAC_PI_2,
        (0, 1) => 0.0,
        _ => std::f64::consts::PI,
    }
}

/// The coordinate, along the axis of `dir`, of the plane between column `col` and the
/// next one along `dir`, and the pose coordinate `r` beyond it on side `side` (`1` past
/// the plane in `dir`, `-1` short of it).
pub(super) fn beside_plane(col: i64, dir: i64, voxel_m: f64, r: f64, side: f64) -> f64 {
    let plane = if dir > 0 {
        (col + 1) as f64
    } else {
        col as f64
    } * voxel_m;
    // A hair more than the radius, so the disc is tangent to the face and never in it.
    plane + side * dir as f64 * r * (1.0 + 1e-9)
}

/// **Attach to a face**. The body's sweep was refused
/// while it held forward effort; if the column ahead along its heading's axis is a wall
/// taller than its step ([`body::wall_ascent`]) or a cliff deeper than its step down
/// ([`body::wall_descent`]) and the body is pressed against it, it goes onto the face:
/// heading snapped into the face, pose tangent to it (hanging beside the cliff for a
/// descent), and a [`crate::WallClimb`] on the body. Its `site` stays where it stood.
///
/// The way along the face is checked **whole, here**, for the column (overhang, roof,
/// room at the end) and for the body's disc over every layer it will pass; a shut way
/// turns the body round (the brief's overhang rule). Water at the far end deeper than it
/// wades refuses the face the way it refuses a step, without a turn. An open way is
/// climbed on the following ticks by [`climb_tick`].
pub(super) fn attach(
    me: &mut Animal,
    view: &VoxelView<'_>,
    phys: &crate::FounderPhysiology,
    geometry: &crate::Body,
    step_limits: crate::StepLimits,
) -> Attach {
    let c = view.config;
    let v = c.voxel_m;
    let a = *me;
    let r = geometry.footprint_radius();
    let headroom = geometry.headroom_voxels(v);
    let Some((cx, cz)) = a.pose.column_in(v, c.wrap()) else {
        return Attach::Nothing;
    };
    let cx = cx.rem_euclid(i64::from(c.width));
    let (dir, into) = axis_of(a.pose.heading_rad);
    // Pressed against it: the centre within a radius of the plane it faces.
    let (along, col) = if dir.0 != 0 {
        (a.pose.x, cx)
    } else {
        (a.pose.z, i64::from(cz))
    };
    let plane = beside_plane(col, if dir.0 != 0 { dir.0 } else { dir.1 }, v, 0.0, 0.0);
    let gap = if dir.0 != 0 {
        // x wraps: measure the short way round.
        let w = f64::from(c.width) * v;
        let d = (plane - along).rem_euclid(w);
        d.min(w - d)
    } else {
        (plane - along).abs()
    };
    if gap > r * (1.0 + 1e-3) {
        return Attach::Nothing;
    }
    let y = a.site.y;
    let up = body::wall_ascent(view, cx, y, cz, dir, headroom, step_limits.up);
    let (face, ascending) = match up {
        body::Face::Not => (
            body::wall_descent(view, cx, y, cz, dir, headroom, step_limits.down),
            false,
        ),
        other => (other, true),
    };
    let turn_back = |a: &mut Animal| {
        a.pose.heading_rad =
            (a.pose.heading_rad + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
        Attach::TurnedBack
    };
    let to_y = match face {
        body::Face::Not => return Attach::Nothing,
        body::Face::Blocked => return turn_back(me),
        body::Face::Climb(to_y) => to_y,
    };
    let ax = (cx + dir.0).rem_euclid(i64::from(c.width));
    let az = (i64::from(cz) + dir.1) as u32;
    let to = Site {
        x: ax as u32,
        y: to_y,
        z: az,
    };
    // The body's own passage: its disc at the pose it climbs at, over every layer it
    // will pass, and at the pose it will stand in at the end.
    let s = if dir.0 != 0 { dir.0 } else { dir.1 };
    let hang_side = if ascending { -1.0 } else { 1.0 };
    let climb_at = beside_plane(col, s, v, r, hang_side);
    let end_at = beside_plane(col, s, v, r, 1.0);
    let at = |coord: f64| -> (f64, f64) {
        if dir.0 != 0 {
            (coord.rem_euclid(f64::from(c.width) * v), a.pose.z)
        } else {
            (a.pose.x, coord)
        }
    };
    let (px, pz) = at(climb_at);
    let (ex, ez) = at(end_at);
    let (lo, hi) = (y.min(to_y) + 1, (y.max(to_y) + headroom).min(c.height - 1));
    let end_layers = to_y + 1..=(to_y + headroom).min(c.height - 1);
    if !body::disc_clear(view, px, pz, r, lo..=hi) || !body::disc_clear(view, ex, ez, r, end_layers)
    {
        return turn_back(me);
    }
    // Water at the far end deeper than it wades is refused the way a step into it is:
    // the body stays where it is and does not turn on its own.
    if view.water_depth_m(ax, to_y, az) > phys.wade_depth_m(geometry) {
        return Attach::Nothing;
    }
    // A water-bound body (roster R2b) climbs only to a face with standing water within
    // its margin, refused as a step there would be (a stranded body is not held).
    if let Some(rule) = body::WaterRule::of(phys).map(|mut r| {
        if a.mobility.thirsty {
            r.land_moisture_min = None;
        }
        r
    }) && rule.admits(view, cx, y, cz)
        && !rule.admits(view, ax, to_y, az)
    {
        return Attach::Nothing;
    }
    let a = me;
    a.pose.x = px;
    a.pose.z = pz;
    a.pose.heading_rad = if ascending {
        into
    } else {
        (into + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
    };
    a.mobility.climb = Some(crate::WallClimb {
        ascending,
        from: a.site,
        to,
        dir: (dir.0 as i8, dir.1 as i8),
        progress_m: 0.0,
        rise_m: f64::from(y.abs_diff(to_y)) * v,
    });
    Attach::Climbing
}

/// **One tick on a face**. The feet move along it at half
/// the walking pace the held forward effort asks for, `0.5 · forward · cruise`, and the
/// motor cost is the walking cost at that effort × [`crate::FounderPhysiology::
/// wall_climb_cost_factor`]. Turn effort does not turn a body on a face (the heading stays
/// into it); a turn with no forward backs it off the face ([`back_off_face`]). The
/// interval's motion feedback books the climbing gait's own request (half pace at
/// the held effort) as attempted and what the feet covered as delivered, so an open face
/// reads as an open road on the motor-delivery channel. At the end of the face it stands
/// on the far face, beside the plane, heading on in the direction it came: a wall's top
/// or a cliff's foot. If the far face is gone by then (terrain moved) it slides back to
/// where it started and turns round.
pub(super) fn climb_tick(
    o: &mut Own<'_>,
    view: &VoxelView<'_>,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    held: Actions,
) {
    let founder = o.me.founder.expect("a founder body");
    let climb_speed_fraction = phys.climb_speed_fraction;
    // TRAPS: a turn asked with no forward is a wish to turn round, which a face does not
    // allow: the body goes back the way it came, at the climbing pace of the turn's effort,
    // and stands on the face it started from, facing away. (Every reflex walk turns in place
    // toward a target behind it; on a face that held it there for good.)
    if !(held.forward > 0.0) && held.turn != 0.0 && held.turn.is_finite() {
        back_off_face(o, view, manifest, phys, held.turn.abs().min(1.0));
        return;
    }
    let effort = held.forward.clamp(0.0, 1.0);
    let cost = phys.motor_respiration_per_s
        * o.me.body
        * effort
        * phys.wall_climb_cost_factor
        * DT;
    let (motor_paid, motor_body) = respire_own(o, cost, Respiration::Motor);
    let rate = climb_speed_fraction * effort * manifest.cruise_m_per_s;
    let a = &mut o.me;
    let mut climb = a.mobility.climb.expect("a body on a face");
    let before = climb.progress_m;
    climb.progress_m = (climb.progress_m + rate * DT).min(climb.rise_m);
    let moved = climb.progress_m - before;
    {
        let fb = &mut a.founder_state.feedback;
        // What the climbing gait was asked for — half pace at this effort — so a face
        // with nothing in the way delivers all of it, as open ground does.
        fb.attempted_equivalent += rate * DT;
        fb.delivered_equivalent += moved;
        fb.delivered_forward += moved;
        fb.structural_loss += motor_body;
        fb.motor_respiration += motor_paid;
    }
    // Holding on without going anywhere (no forward effort) is not climbing (LOAD-CLIMB):
    // a walker's still tick is Resting.
    a.state = if moved > 0.0 { State::Climbing } else { State::Resting };
    if climb.progress_m < climb.rise_m - 1e-12 {
        a.mobility.climb = Some(climb);
        return;
    }
    // The end of the face.
    let c = view.config;
    let v = c.voxel_m;
    let geometry = phys.body_at(a.body);
    let r = geometry.footprint_radius();
    let headroom = geometry.headroom_voxels(v);
    let dir = (i64::from(climb.dir.0), i64::from(climb.dir.1));
    let s = if dir.0 != 0 { dir.0 } else { dir.1 };
    let col = if dir.0 != 0 {
        i64::from(climb.from.x)
    } else {
        i64::from(climb.from.z)
    };
    let end_at = beside_plane(col, s, v, r, 1.0);
    let (ex, ez) = if dir.0 != 0 {
        (end_at.rem_euclid(f64::from(c.width) * v), a.pose.z)
    } else {
        (a.pose.x, end_at)
    };
    let to = climb.to;
    let top = (to.y + headroom).min(c.height - 1);
    let travel = heading_of(dir);
    a.mobility.climb = None;
    if view.is_support(i64::from(to.x), to.y, to.z)
        && body::disc_clear(view, ex, ez, r, to.y + 1..=top)
    {
        a.pose.x = ex;
        a.pose.z = ez;
        a.pose.heading_rad = travel;
        a.site = to;
        let k = founder.index();
        if climb.ascending {
            claim!(o, move |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().wall_ascents_by_founder[k] += 1);
        } else {
            claim!(o, move |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().wall_descents_by_founder[k] += 1);
        }
    } else {
        // Back where it started, facing away from the face.
        let back = beside_plane(col, s, v, r, -1.0);
        if dir.0 != 0 {
            a.pose.x = back.rem_euclid(f64::from(c.width) * v);
        } else {
            a.pose.z = back;
        }
        a.pose.heading_rad = (travel + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
    }
}

/// **Back off a face** (TRAPS, [`climb_tick`]): the climber at `i` goes back along its face
/// toward where it started, at the climbing pace of `effort` and the climbing cost; at the
/// start it stands on the face it came from (its `site` all along), beside the plane on that
/// side, facing away from the face. The interval's feedback books the move as delivered
/// (it is not forward progress).
pub(super) fn back_off_face(
    o: &mut Own<'_>,
    view: &VoxelView<'_>,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    effort: f64,
) {
    let cost = phys.motor_respiration_per_s * o.me.body * effort * phys.wall_climb_cost_factor * DT;
    let (motor_paid, motor_body) = respire_own(o, cost, Respiration::Motor);
    let rate = phys.climb_speed_fraction * effort * manifest.cruise_m_per_s;
    let a = &mut o.me;
    let mut climb = a.mobility.climb.expect("a body on a face");
    let before = climb.progress_m;
    climb.progress_m = (climb.progress_m - rate * DT).max(0.0);
    let moved = before - climb.progress_m;
    {
        let fb = &mut a.founder_state.feedback;
        fb.attempted_equivalent += rate * DT;
        fb.delivered_equivalent += moved;
        fb.structural_loss += motor_body;
        fb.motor_respiration += motor_paid;
    }
    a.state = if moved > 0.0 { State::Climbing } else { State::Resting };
    if climb.progress_m > 1e-12 {
        a.mobility.climb = Some(climb);
        return;
    }
    // Back at the start: off the face, on its own side of the plane, facing away.
    let c = view.config;
    let v = c.voxel_m;
    let r = phys.body_at(a.body).footprint_radius();
    let dir = (i64::from(climb.dir.0), i64::from(climb.dir.1));
    let s = if dir.0 != 0 { dir.0 } else { dir.1 };
    let col = if dir.0 != 0 { i64::from(climb.from.x) } else { i64::from(climb.from.z) };
    let back = beside_plane(col, s, v, r, -1.0);
    if dir.0 != 0 {
        a.pose.x = back.rem_euclid(f64::from(c.width) * v);
    } else {
        a.pose.z = back;
    }
    a.pose.heading_rad = (heading_of(dir) + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU);
    a.site = climb.from;
    a.mobility.climb = None;
    a.state = State::Walking;
}

/// The shared raw-food ingestion path for normal bites and groomed prey. `cured`: leaf off a
/// cured stand or field cell (THIRST-B, [`swallow_cured`]).
pub(super) fn ingest_bite(fauna: &mut crate::live::Cx<'_>, i: usize, flora: &mut Flora, food: Food, taken: Taken, cured: bool) -> Taken {
    let founder = fauna.animals[i].founder.expect("a feeding founder");
    fauna.ledger_mut().eaten_by_founder_food[founder.index()][food.index()] += taken.organic;
    // The sloppy feeder (roster R1): `bite_spill_fraction` of what the plant layer gave
    // falls at once to the litter at its standing face, pro rata in all three currencies,
    // booked `deposited_*`; only the rest reaches the gut.
    let spill_fraction = fauna.config.founder(founder).bite_spill_fraction.clamp(0.0, 1.0);
    let taken = if spill_fraction > 0.0 {
        let spilt = Taken {
            organic: taken.organic * spill_fraction,
            mineral: taken.mineral * spill_fraction,
            energy: taken.energy * spill_fraction,
        };
        let face = fauna.animals[i].site;
        fauna.ledger_mut().book_deposit(flora, face, DepositKind::Litter, spilt);
        Taken {
            organic: taken.organic - spilt.organic,
            mineral: taken.mineral - spilt.mineral,
            energy: taken.energy - spilt.energy,
        }
    } else {
        taken
    };
    fauna.ledger_mut().bites_by_founder[founder.index()] += 1;
    fauna.ledger_mut().bites_by_founder_food[founder.index()][food.index()] += 1;
    swallow_cured(fauna, i, food, taken, cured);
    taken
}

/// The whole corpse, before any food capacity or yield is applied.
pub(super) fn corpse_contents(a: &Animal) -> Taken {
    let seeds = a.gut_seeds.total();
    let fed = a.stomach.total();
    Taken {
        organic: a.organic() + a.gut.organic + a.bowel.organic + seeds.organic + fed.organic,
        mineral: a.mineral + a.n_pool + a.gut.mineral + a.bowel.mineral + seeds.mineral + fed.mineral,
        energy: a.energy + a.fuel_energy + a.gut.energy + a.bowel.energy + seeds.energy + fed.energy,
    }
}

/// SP-GROOM: reuse the catch's kill-to-carcass and raw-food ingestion paths.
pub(crate) fn groom_prey(fauna: &mut crate::live::Cx<'_>, flora: &mut Flora, groomer: u64, rider: u64, view: &VoxelView<'_>) {
    let Ok(j) = fauna.animals.binary_search_by_key(&rider, |a| a.id) else { return; };
    let prey = fauna.animals[j];
    let Some(pf) = prey.founder else { return; };
    let Some(gf) = fauna.animal_by_id(groomer).and_then(|a| a.founder) else { return; };
    // A grooming removal is neither a grown drop-off nor a freed rider.
    fauna.animals[j].attached = None;
    kill_into(fauna, flora, j, Departure::Groomed, Some(view), Some(groomer));
    fauna.ledger_mut().groomed_by_groomer[gf.index()] += 1;
    fauna.ledger_mut().groomed_by_rider[pf.index()] += 1;
}

/// Use the same terrain route and directed walking machinery as a fruit approach.
pub(crate) fn groom_approach<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, host: (f64,u64,Site), seek: f64) -> Option<Actions> {
    glider::walk_target(fauna, i, view, fv, &[host], seek, 0.0).map(|(go,_)| go)
}

/// The founder's supported local bite: the blind founder takes **detritus** — litter or
/// carrion off the ground under its mouth region, or cap tissue off a fungal stand in
/// its band — and the browser crops a vascular stand whose crown cells it touches. One
/// withdrawal per attempt, through the plant layer's own `take_*`, debiting the real
/// stocks. Nothing in reach, a mouth in the air, or an unsupported body transfers
/// nothing at all.
///
/// Decisions §3 gave the shredder its three foods; since R0 every lineage's foods are its
/// physiology's diet list. There is no new action: `bite` still means "take what is at
/// the mouth", and [`body::mouth_meal_worth`] resolves which of the diet's foods that is (the
/// richest available, ties in [`Food::ALL`] order). Since the minimal gut the bite goes
/// raw into that food class's stomach pool ([`swallow`]); digestion ([`digest`]) applies
/// the class's `yield` ([`crate::FounderPhysiology::yield_for`]) later.
#[allow(clippy::too_many_arguments)]
pub(super) fn founder_feed(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    manifest: &crate::Manifest,
    geometry: &crate::Body,
    phys: &crate::FounderPhysiology,
    effort: f64,
) -> bool {
    #[cfg(feature = "profile")]
    let _act_part = ap::nested(Stage::Eat);
    let Some((pose, site_y)) = feed_gate(&fauna.animals[i], view, manifest, effort) else {
        return false;
    };
    // COLONIST-BODY: a hand picker takes the fruit in its hands' reach first (a walker
    // with fruit in its diet and no glider: the colonist); else its mouth's meal.
    if glider::hand_picker(phys) && glider::hand_fruit_feed(fauna, i, view, flora, manifest, phys, effort) {
        return true;
    }
    let cols = body::mouth_columns(view, &pose, geometry);
    let found = bite_search(&*fauna, &flora.view(), view, &fauna.animals[i], &cols, site_y, geometry, manifest, phys, effort);
    bite_take(fauna, i, view, flora, manifest, phys, site_y, found, None)
}

/// [`founder_feed`]'s gate: a body that wants food (the eating latch, repair 2 item 3), with
/// effort, its pose in a column and supported there. Its pose and support row, or `None`
/// (no bite and nothing written).
pub(super) fn feed_gate(a: &Animal, view: &VoxelView<'_>, manifest: &crate::Manifest, effort: f64) -> Option<(crate::Pose, u32)> {
    if !a.eating || !(effort > 0.0) {
        return None;
    }
    let (cx, cz) = a.pose.column_in(view.config.voxel_m, view.config.wrap())?;
    let cx = cx.rem_euclid(i64::from(view.config.width));
    crate::passage_view(view, manifest.founder.passes_doors()).is_support(cx, a.site.y, cz).then_some((a.pose, a.site.y))
}

/// **What a walker's bite reads before it takes anything** ([`bite_search`]): the meal at the
/// mouth and everything the withdrawal and its books need that is read off the plants, the
/// body and the colonies before the first write. A pure function of them, so a search made on
/// the layer as the act began is the serial one's wherever nothing it read has moved since
/// (ACT-TAILS, [`Fresh`]).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BiteSearch {
    meal: body::Meal,
    stock: f64,
    food: Food,
    /// The colony guarding the bitten stand and its factor ([`crate::colony::guard_of`]).
    guard: Option<(usize, f64)>,
    bite: f64,
    /// The effort the patch's offer is noted at ([`forage::note_bite`]).
    noted: f64,
    /// With no bite at a deterring colony: whether an undeterred mouth would have bitten.
    open_bite: bool,
    layers: std::ops::RangeInclusive<i64>,
    plant: Option<cubarium_voxel_flora::Species>,
    carcass_of: Option<(usize, Site)>,
    bitten: Option<Site>,
    host_before: Option<(u64, f64)>,
    /// THIRST-B: the bitten leaf's stand or field cell was cured (drought-dormant straw), read
    /// before the withdrawal ([`crate::wild_thirst`]). False for every other meal.
    cured: bool,
}

/// [`founder_feed`]'s search: which food is at the mouth over `cols` and the bite this body
/// would take of it, read only. `None` when the mouth holds nothing of its diet.
#[allow(clippy::too_many_arguments)]
pub(super) fn bite_search(
    fauna: &(impl crate::live::AsSee + ?Sized),
    fv: &cubarium_voxel_flora::FloraView<'_>,
    view: &VoxelView<'_>,
    a: &Animal,
    cols: &[(i64, u32)],
    site_y: u32,
    geometry: &crate::Body,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    effort: f64,
) -> Option<BiteSearch> {
    let founder = a.founder.expect("a founder body");
    // Which food is at this mouth, and how much of it — the `E` the bite diminishes
    // with — before anything is withdrawn: the richest of the lineage's diet
    // ([`body::mouth_meal_worth`]). Its class is the source's own: a pool names it, and a
    // stand's is its species' income rule.
    let diet = phys.eating_diet();
    let (meal, stock, _) = body::mouth_meal_worth(fv, &fauna.see().remains, view, cols, site_y, geometry, diet, &phys.mouth_weigh(), phys.dead_left(founder))?;
    let food = meal.food();
    // LS-BROWSE: how far the stand's reachable foliage is stripped from its own full, and how
    // slowly this mouth picks leaves (both 1 for a lineage without the knobs).
    // COLONY C4: a foliage bite at a stand a colony guards, and that colony's deterrence while
    // it defends (`1 − deter · defend`; seedporters never deterred), the third factor.
    let guard = crate::colony::guard_of(fauna, fv, meal, founder);
    let deter = guard.map_or(1.0, |g| g.1);
    let (strip, handling) = browse_factors(fv, view, phys, meal, cols, site_y, geometry, deter);
    // The bite this body, this stock and this stomach's room allow.
    let bite = gut_bite(a, phys, food, manifest.controller_period_s, effort * strip * handling, stock);
    // FORAGE-LEAVE: what this patch offers the mouth, for the giving-up rule. The offer is
    // the stand's (its stripping counts), not the picking's: a slow mouth does not make a
    // stand poorer than the one it remembers.
    //
    // CAPGNAWER-STAGE: a stand's induced defence takes `(1 − d)` of every bite
    // (`Flora::take_foliage_of`), so the offer counts it (`teachers.give_up_defence_weight`):
    // a body leaves a stand that defends itself as it leaves a bare one. A cap bite on the
    // fungus's own face makes up its defended shortfall from the exposed mycelium (below),
    // which no defence guards, so there the defence costs the mouth nothing.
    let defence = match meal {
        body::Meal::Stand { root, place, .. } => fv.stand_in(root, place).map_or(0.0, |s| {
            let topped = food == Food::CapTissue
                && root.y == site_y
                && body::mouth_crown_layers(site_y, geometry, view.config.voxel_m).contains(&(i64::from(site_y) + 1))
                && fv.edible_foliage(s) < bite
                && fv.config.species(s.species).mycelium_graze_fraction.clamp(0.0, 1.0) * s.wood.max(0.0) > 0.0;
            if topped { 0.0 } else { s.defence.clamp(0.0, 1.0) }
        }),
        _ => 0.0,
    };
    let see = fauna.see();
    let undefended = 1.0 - see.config.teachers.give_up_defence_weight.clamp(0.0, 1.0) * defence;
    let noted = effort * strip * undefended;
    if !(bite > 0.0) {
        // Complete deterrence still costs the colony when this mouth could otherwise bite.
        let open_bite = guard.is_some_and(|(_, factor)| {
            factor < 1.0 && {
                let (open_strip, open_handling) = browse_factors(fv, view, phys, meal, cols, site_y, geometry, 1.0);
                gut_bite(a, phys, food, manifest.controller_period_s, effort * open_strip * open_handling, stock) > 0.0
            }
        });
        return Some(BiteSearch {
            meal,
            stock,
            food,
            guard,
            bite,
            noted,
            open_bite,
            layers: 0..=-1,
            plant: None,
            carcass_of: None,
            bitten: None,
            host_before: None,
            cured: false,
        });
    }
    // The mouth's own cell range, handed to the plant layer: a foliage bite comes out
    // of the layers the band reaches, lowest first, and the crown above them is not
    // offered (`design/handoffs/voxel-plant-layers-2026-09-22.md`).
    let layers = body::mouth_crown_layers(site_y, geometry, view.config.voxel_m);
    // Whose tissue this is, read before the withdrawal, so the report says which
    // species was actually eaten.
    // The place on the face is the food's: cap tissue off the fungus, foliage off the plant.
    let plant = match meal {
        body::Meal::Stand { root, place, .. } => fv.stand_in(root, place).map(|s| s.species),
        body::Meal::Mycelium { root } => fv.fungus_at(root).map(|s| s.species),
        body::Meal::Field { species, .. } => Some(species),
        body::Meal::Pool { .. } | body::Meal::Remains { .. } => None,
    };
    // The funnel's eaten stage (SENSES-CORE): a bite of a carcass, by the dead body's lineage
    // and its face. REMAINS: a dead body is a carcass; carrion on the ground is none.
    let carcass_of = match meal {
        body::Meal::Remains { id } => fauna.see().remains.iter().find(|r| r.id == id).and_then(|r| r.lineage.map(|f| (f.index(), r.site))),
        _ => None,
    };
    // The aim's cell (FEED-ROLLOUT round 2): where this bite comes from, read before the
    // withdrawal and kept on the body only if the bite is taken. Presentation memory: no
    // rule reads it ([`crate::LastBite`]).
    let bitten = match meal {
        body::Meal::Stand { root, place, .. } => body::bitten_cell(fv, view, root, place, cols, &layers),
        body::Meal::Mycelium { root } => Some(Site { y: root.y + 1, ..root }),
        body::Meal::Field { cell, species } => fv.field.bitten_cell(fv.config, cell, species, &layers),
        body::Meal::Pool { site, .. } => Some(Site { y: site.y + 1, ..site }),
        body::Meal::Remains { id } => fauna.see().remains.iter().find(|r| r.id == id).map(|r| Site { y: r.site.y + 1, ..r.site }),
    };
    // LARVA (decision 4, "b+c"): a bite off a vaulttree host takes its larvae by accident,
    // the eaten fraction of its edible foliage; read before the withdrawal.
    let host_before = match meal {
        body::Meal::Stand { root, place, food: Food::Foliage } => {
            fv.stand_in(root, place).filter(|s| crate::larva::stand_hosts(fv, s)).map(|s| (s.id, fv.edible_foliage(s)))
        }
        _ => None,
    };
    // THIRST-B / THIRST-A: whether the leaf is cured straw, read before the bite can take the
    // last of it (always read so `cured_leaf_eaten_by_founder` books thirst-off control runs too;
    // `wild_thirst::credit_food` still gates on `wild_thirst.on`).
    let cured = match meal {
        body::Meal::Stand { root, place, food: Food::Foliage } => fv.stand_in(root, place).is_some_and(|s| s.cured),
        body::Meal::Field { cell, species } => fv.field.cell_at(cell).and_then(|c| c.stock(species)).is_some_and(|s| s.cured),
        _ => false,
    };
    Some(BiteSearch { meal, stock, food, guard, bite, noted, open_bite: false, layers, plant, carcass_of, bitten, host_before, cured })
}

/// [`founder_feed`]'s withdrawal and books, from its search: the patch's offer noted, then
/// one withdrawal through the plant layer's own `take_*` and everything it books, in the
/// order the bite always booked them. Whether the body fed. `fragment` is a plan's
/// fragmenting ([`FeedPlan::fragment`]), used while the ground has kept its entries.
#[allow(clippy::too_many_arguments)]
pub(super) fn bite_take(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    manifest: &crate::Manifest,
    phys: &crate::FounderPhysiology,
    site_y: u32,
    found: Option<BiteSearch>,
    fragment: Option<(usize, Vec<u32>)>,
) -> bool {
    let Some(BiteSearch { meal, stock, food, guard, bite, noted, open_bite, layers, plant, carcass_of, bitten, host_before, cured }) = found else {
        return false;
    };
    let founder = fauna.animals[i].founder.expect("a founder body");
    forage::note_bite(fauna, i, phys, food, manifest.controller_period_s, noted, stock, None);
    if !(bite > 0.0) {
        if let Some((k, factor)) = guard
            && open_bite
        {
            let biter = fauna.animals[i].id;
            crate::colony::note_bite(fauna, k, factor, biter);
        }
        return false;
    }
    let mut mycelium = 0.0;
    let taken = match meal {
        body::Meal::Stand { root, place, .. } => {
            let Some(mut caps) = flora.take_foliage_of(root, place, bite, &layers).map(|t| t.taken) else { return false; };
            if food == Food::CapTissue && root.y == site_y && layers.contains(&(i64::from(site_y)+1)) {
                if let Some(t) = flora.take_mycelium(root, (bite-caps.organic).max(0.0)) {
                    mycelium = t.organic;
                    caps.organic += t.organic;
                    caps.mineral += t.mineral;
                    caps.energy += t.energy;
                }
            }
            Some(caps)
        },
        body::Meal::Mycelium { root } => flora.take_mycelium(root, bite).inspect(|t| { mycelium = t.organic; }),
        body::Meal::Field { cell, species } => flora.take_field_foliage(cell, species, bite, &layers),
        body::Meal::Pool { site, food } => match food {
            Food::Litter => {
                let taken = flora.take_litter(site, bite);
                if taken.is_some() && founder == Founder::Blind {
                    #[cfg(feature = "profile")]
                    let _fragment = ap::nested(Stage::Fragment);
                    // ACT-TAILS: the faces the plan found, while the ground has kept its
                    // entries (the indices still name them); else found here.
                    #[cfg(test)]
                    let planned = fragment.is_some();
                    match fragment {
                        Some((len, reach)) if flora.view().ground.len() == len => {
                            #[cfg(test)]
                            tails_tests::law::fragment(true);
                            debug_assert_eq!(
                                flora.litter_fragment_reach(view, site).as_deref(),
                                Some(&reach[..]),
                                "ACT-TAILS: a planned fragmenting is the serial one"
                            );
                            flora.fragment_litter_at(&reach)
                        }
                        _ => {
                            #[cfg(test)]
                            if planned {
                                tails_tests::law::fragment(false);
                            }
                            flora.fragment_litter_world(view, site)
                        }
                    }
                }
                taken
            },
            Food::Carrion => flora.take_carrion(site, bite),
            Food::Film => flora.take_film(site, bite),
            Food::CapTissue | Food::Foliage | Food::Nectar | Food::Fruit | Food::Larva => {
                unreachable!("a stand's tissue is not a ground pool")
            }
        },
        // REMAINS: a bite off a dead body, inside this layer.
        body::Meal::Remains { id } => fauna.remains.iter_mut().find(|r| r.id == id).map(|r| crate::remains::take(r, bite)).filter(|t| t.organic > 0.0),
    };
    let Some(taken) = taken else {
        return false;
    };
    let from_remains = matches!(meal, body::Meal::Remains { .. });
    // CENSUS-PLUS: whether these remains were live prey (a kill or a groomed rider).
    let of_prey = match meal {
        body::Meal::Remains { id } => crate::remains::find(&fauna.remains, id).is_some_and(|r| crate::remains::is_prey(r.cause)),
        _ => false,
    };
    if let Some((k, factor)) = guard {
        let biter = fauna.animals[i].id;
        crate::colony::note_bite(fauna, k, factor, biter);
    }
    if food == Food::Foliage
        && let Some(plant) = plant
    {
        fauna.ledger_mut().foliage_bites_by_founder_plant[founder.index()][plant.index()] += 1;
    }
    fauna.animals[i].bite = crate::LastBite(bitten);
    fauna.ledger_mut().eaten_mycelium_by_founder[founder.index()] += mycelium;
    // A bite off a dead body moves matter inside this layer: counted as a bite of its food,
    // not an intake across the boundary (the kill's first bite's rule).
    let mut taken = if from_remains {
        fauna.ledger_mut().book_eaten_remains(taken)
    } else {
        fauna.ledger_mut().book_eaten(taken, food)
    };
    // The larvae ride in the bite as foliage: a transfer inside this layer, not eaten in.
    if let Some((id, edible)) = host_before
        && edible > 0.0
        && let Some(larvae) = crate::larva::browse_larvae(fauna, id, taken.organic / edible)
    {
        taken.organic += larvae.organic;
        taken.mineral += larvae.mineral;
        taken.energy += larvae.energy;
    }
    // CHECK-DIET: whose carcass this raw carrion was.
    if let Some((prey, _)) = carcass_of
        && prey < Founder::COUNT
    {
        fauna.ledger_mut().eaten_carrion_by_founder_prey[founder.index()][prey] += taken.organic;
    }
    #[cfg(feature = "profile")]
    let ingest = ap::nested(Stage::Ingest);
    let taken = ingest_bite(fauna, i, flora, food, taken, cured);
    #[cfg(feature = "profile")]
    drop(ingest);
    // CENSUS-PLUS: the leaf by host, and live prey's carrion (books only).
    match meal {
        body::Meal::Stand { .. } if food == Food::Foliage => fauna.census_books_mut().leaf_swallowed_by_founder_host[founder.index()][0] += taken.organic,
        body::Meal::Field { .. } => fauna.census_books_mut().leaf_swallowed_by_founder_host[founder.index()][1] += taken.organic,
        _ if of_prey => fauna.census_books_mut().kill_swallowed_by_founder[founder.index()] += taken.organic,
        _ => {}
    }
    if let Some(plant) = plant {
        fauna.ledger_mut().bites_by_plant[plant.index()] += 1;
        fauna.ledger_mut().eaten_by_plant[plant.index()] += taken.organic;
    }
    if food == Food::Carrion {
        fauna.ledger_mut().eaten_carrion_by_founder[founder.index()] += taken.organic;
        if let Some((prey, site)) = carcass_of {
            let id = fauna.animals[i].id;
            crate::perception::eaten(fauna, id, founder, prey, site);
        }
        // A hound eating at its own feast, that dead body (repair 3's measure; BONDS stage 1:
        // the hound's own bookkeeping, not a pack's).
        if let body::Meal::Remains { id: c } = meal {
            let id = fauna.animals[i].id;
            if let Some(h) = fauna.side.hounds.get_mut(&id).filter(|h| h.feast == Some(c)) {
                h.feast_eaten += taken.organic;
            }
        }
    }
    true
}

/// **LS-BROWSE: a browser's bite at a stand** (Wrysk 2026-10-14), as factors on the gut's
/// full-effort bite: `(strip, handling)`.
///
/// - `strip`: `share^strip_exponent`, `share` the edible foliage of the layers the mouth
///   reaches over what they hold above their floors when the stand is full
///   ([`body::reachable_layer_fill`]), in `[0, 1]`. Easy leaves go first: a leafy crown gives
///   full bites, a stripped one small ones, however far its stock still is above
///   `bite_half_stock`.
/// - `handling`: [`crate::FounderPhysiology::foliage_handling`], the picking rate.
///
/// - `deter` (COLONY C4, colony plan §6): the third factor, `1 − deter · defend` at a stand
///   whose colony defends ([`crate::colony::guard_of`]), else 1, folded into `strip`: the
///   bite and the patch's offer to the giving-up rule ([`forage::note_bite`]) shrink together.
///
/// `(1, 1)` for any meal but a stand's foliage, and for a lineage without the knobs (then
/// `(deter, 1)` for a stand's foliage).
#[allow(clippy::too_many_arguments)]
pub(crate) fn browse_factors(
    fv: &cubarium_voxel_flora::FloraView<'_>,
    view: &VoxelView<'_>,
    phys: &crate::FounderPhysiology,
    meal: body::Meal,
    cols: &[(i64, u32)],
    site_y: u32,
    geometry: &crate::Body,
    deter: f64,
) -> (f64, f64) {
    let handling = if phys.foliage_handling.is_finite() { phys.foliage_handling.clamp(0.0, 1.0) } else { 1.0 };
    let p = phys.strip_exponent;
    // A field cell's sward (GROUNDCOVER-3): the same stripping, of the cover's layers in
    // the mouth's band against what they hold above their floors at full foliage.
    if let body::Meal::Field { cell, species } = meal {
        if !(p > 0.0 && p.is_finite()) {
            return (1.0, handling);
        }
        let layers = body::mouth_crown_layers(site_y, geometry, view.config.voxel_m);
        // Over the layers whose discs reach the mouth, as a stand's reachable layers are.
        let covers = |r: f64| body::field_disc_covers(view, cell, r, cols);
        let (edible, full) = fv.field.reach_of_where(fv.config, cell, species, Some(&layers), covers);
        let share = if full > 0.0 { (edible / full).clamp(0.0, 1.0) } else { 1.0 };
        return (share.powf(p), handling);
    }
    let body::Meal::Stand { root, place, food: Food::Foliage } = meal else {
        return (1.0, 1.0);
    };
    let deter = if deter.is_finite() { deter.clamp(0.0, 1.0) } else { 1.0 };
    if !(p > 0.0 && p.is_finite()) {
        return (deter, handling);
    }
    let Some(stand) = fv.stand_in(root, place) else {
        return (deter, handling);
    };
    let layers = body::mouth_crown_layers(site_y, geometry, view.config.voxel_m);
    let (edible, full) = body::reachable_layer_fill(fv, view, stand, cols, &layers);
    let share = if full > 0.0 { (edible / full).clamp(0.0, 1.0) } else { 1.0 };
    (share.powf(p) * deter, handling)
}

/// A bite becoming tissue and fuel (N-POOL): the food class's yield of its matter is
/// absorbed and its digestible share of protein N joins the body's absorbed-N pool
/// ([`Animal::n_pool`]); the absorbed matter is stored into the reserve **as far as the pool's
/// N pays for it**, the undigested `(1 − yield)` share and the indigestible N are egested to
/// the gut, the absorbed matter the pool cannot fund fills fuel and its overflow is respired,
/// and energy follows at the bite's own density. N left in the pool then pairs with stored
/// fuel ([`pair_pool_with_fuel`]) and otherwise waits for the next bite's carbon, decaying
/// to the gut meanwhile ([`n_pool_step`]); the gut is voided as dung ([`void_guts`]).
///
/// **The pool comes before the tissue.** `n_tissue` is mineral per unit of tissue *built*,
/// so the reserve takes at most `n_pool / n_tissue` of this bite's absorbed matter. A
/// foliage bite (0.02 mineral at digestibility 0.65) funds about a quarter of its own
/// matter against tissue's 0.05; a larva's (0.05 at 0.8) more than its yield of 0.5, and the
/// N its own carbon cannot match waits for a fruit's.
///
/// **The yield and the digestibility are the food's, not the eater's**: the caller hands in
/// [`crate::FounderPhysiology::yield_for`] and
/// [`crate::FounderPhysiology::digestibility_for`] for what was actually eaten.
///
/// **No mineral reserve beyond the pool.** [`Animal::mineral`] is an inventory of what is
/// already in the tissue and not a stock growth may draw on; only the pool's absorbed N,
/// which decays within hours, funds new tissue.
/// Returns the organic matter placed into the reserve (from the bite and from fuel). The
/// caller adds the fuel change when recording total assimilation and prior-interval intake
/// feedback, so fuel moved into the reserve is not counted twice.
#[cfg(test)]
pub(super) fn assimilate_food(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    sc: &SpeciesConfig,
    t: Taken,
    yield_fraction: f64,
    digestibility: f64,
) -> f64 {
    let (placed, booked) = assimilate_body(&mut fauna.animals[i], sc, t, yield_fraction, digestibility);
    let founder = fauna.animals[i].founder;
    book_assimilated(fauna.ledger_mut(), founder, &booked);
    placed
}

/// What [`assimilate_body`] leaves the ledger to book ([`book_assimilated`]): the N into the
/// pool and the N it built, the respired overflow and the heat.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Assimilated {
    n_in: f64,
    built: f64,
    respired: f64,
    heat: f64,
}

/// ECS-S2: [`assimilate_food`]'s **body side**, on the body alone (digestion runs it in a
/// component-mode pass): returns what it returns, and what the ledger books.
pub(super) fn assimilate_body(
    a: &mut Animal,
    sc: &SpeciesConfig,
    t: Taken,
    yield_fraction: f64,
    digestibility: f64,
) -> (f64, Assimilated) {
    let tissue_n = a.mineral;
    // Protein N: the digestible share joins the pool, the rest leaves with the dung.
    let n_in = (digestibility.clamp(0.0, 1.0) * t.mineral).max(0.0);
    a.n_pool += n_in;
    a.gut.mineral += t.mineral - n_in;
    // The feeding income function: the food's yield of the bite, as far as the pool's N
    // can pay for the tissue.
    let absorbed = (yield_fraction * t.organic).clamp(0.0, t.organic.max(0.0));
    let funded = tissue_funded(a.n_pool, sc.n_tissue);
    let assimilated = absorbed.min(funded);
    // The absorbed share the pool cannot fund, exactly zero when it pays for the whole
    // yield; the egested share is the remainder, so the three add up.
    let unfunded = absorbed - assimilated;
    let egested = (t.organic - absorbed).max(0.0);

    // The organism budget: the income stored into the reserve, up to `reserve_cap · body`.
    // Structure is built out of the reserve at the growth rate ([`grow`]), never straight
    // from a bite. What the reserve cannot hold is respired at the close; normal digestion
    // scales its raw withdrawals to the available reserve room ([`digest`]).
    let mut budget = Budget::new(assimilated, funded);
    let placed = budget.store((sc.reserve_of(a.body) - a.reserve).max(0.0));
    a.reserve += placed;
    take_pool_n(a, sc, placed);
    earmark_brood(a, sc, placed);
    let fuel_kept = unfunded.min((sc.fuel_cap * a.body - a.fuel).max(0.0));
    a.fuel += fuel_kept;
    let respired = unfunded - fuel_kept + budget.close();

    // Energy: the density of what was eaten, so nothing is created for any food.
    let kept_energy = pro_rata(t.energy, placed, t.organic);
    a.energy += kept_energy;
    let fuel_energy =
        pro_rata(t.energy, fuel_kept, t.organic).min((t.energy - kept_energy).max(0.0));
    a.fuel_energy += fuel_energy;
    let egested_energy = if t.organic > 0.0 {
        (t.energy * (egested / t.organic)).min((t.energy - kept_energy - fuel_energy).max(0.0))
    } else {
        0.0
    };
    let heat = (t.energy - kept_energy - fuel_energy - egested_energy).max(0.0);
    a.gut.organic += egested;
    a.gut.energy += egested_energy;
    // N the bite's carbon could not match builds with the stored fuel's.
    let from_fuel = pair_pool_with_fuel(a, sc);
    let built = a.mineral - tissue_n;

    (placed + from_fuel, Assimilated { n_in, built, respired, heat })
}

/// [`assimilate_body`]'s ledger side, for a body of lineage `founder`: the N-POOL readouts,
/// the respiration and the heat, in that order.
pub(super) fn book_assimilated(l: &mut crate::FaunaLedger, founder: Option<crate::Founder>, s: &Assimilated) {
    book_assimilated_n(l, founder, s.n_in, s.built);
    book_respired(l, s.respired, Respiration::Digestion);
    l.heat_out += s.heat;
}

/// [`assimilate_food`] for a bite whose protein is wholly digestible: the per-bite cases'
/// entry, where the digestibility is not what is being asked about.
#[cfg(test)]
pub(super) fn assimilate(fauna: &mut crate::Fauna, i: usize, sc: &SpeciesConfig, t: Taken, yield_fraction: f64) -> f64 {
    fauna.lane(|cx| assimilate_food(cx, i, sc, t, yield_fraction, 1.0))
}

/// The pool's N in `placed` of new reserve tissue moves into the tissue's inventory.
pub(super) fn take_pool_n(a: &mut Animal, sc: &SpeciesConfig, placed: f64) {
    let n = (sc.n_tissue * placed).clamp(0.0, a.n_pool.max(0.0));
    a.n_pool -= n;
    a.mineral += n;
}

/// The N-POOL diagnostics: N into the pool and N it built, by lineage.
pub(super) fn book_assimilated_n(l: &mut crate::FaunaLedger, founder: Option<crate::Founder>, absorbed: f64, built: f64) {
    if let Some(f) = founder {
        l.n_absorbed_by_founder[f.index()] += absorbed;
        l.n_built_by_founder[f.index()] += built;
    }
}

/// The brood (D1b): a mature body earmarks its share of the income for its next clutch,
/// up to what that clutch costs.
pub(super) fn earmark_brood(a: &mut Animal, sc: &SpeciesConfig, placed: f64) {
    let rule = sc.reproduction;
    if rule.brood_share > 0.0 && a.body >= sc.birth_body {
        let target = rule.brood_target(sc, a.body);
        if a.reproduction.brood < target {
            a.reproduction.brood = (a.reproduction.brood + rule.brood_share * placed).min(target);
        }
    }
}

/// **The pool's N builds with the fuel's carbon** (N-POOL): absorbed N no bite's carbon
/// matched builds reserve tissue out of the nitrogen-free fuel, as far as the reserve has
/// room, at par (the reserve is stored, not built), the fuel's energy pro rata. A transfer
/// inside the body: nothing is respired or created. Returns the organic matter moved.
pub(super) fn pair_pool_with_fuel(a: &mut Animal, sc: &SpeciesConfig) -> f64 {
    if !(a.n_pool > 0.0) || !(a.fuel > 0.0) {
        return 0.0;
    }
    let room = (sc.reserve_of(a.body) - a.reserve).max(0.0);
    let x = a.fuel.min(tissue_funded(a.n_pool, sc.n_tissue)).min(room).max(0.0);
    if !(x > 0.0) {
        return 0.0;
    }
    let out = take_fuel(a, x);
    a.reserve += out.organic;
    a.energy += out.energy;
    take_pool_n(a, sc, out.organic);
    earmark_brood(a, sc, out.organic);
    out.organic
}

/// Begin the common windup, used by walking and perched catchers.
pub(crate) fn start_strike(fauna: &mut crate::live::Cx<'_>, i: usize, prey: u64) {
    let founder = fauna.animals[i].founder.expect("founder");
    let h = crate::settlement::strike_hunter(&fauna.config, founder).expect("a hunter");
    let lure = crate::light::drawn_to_lure(fauna, prey);
    let a = &mut fauna.animals[i];
    a.strike = Some(Strike {
        phase: StrikePhase::Windup,
        ticks_left: crate::Hunter::ticks(h.windup_s),
        prey,
        from_x: a.pose.x,
        from_z: a.pose.z,
        lure,
    });
    a.state = State::Resting;
    fauna.ledger_mut().strikes_by_founder[founder.index()] += 1;
    if let Ok(j) = fauna.animals.binary_search_by_key(&prey, |p| p.id) {
        if let Some(pf) = fauna.animals[j].founder {
            fauna.ledger_mut().strikes_on_by_founder[pf.index()] += 1;
            fauna.ledger_mut().funnel[founder.index()][pf.index()][crate::perception::STRUCK] += 1;
            let prey_body = fauna.animals[j].body;
            if let Some(r) = fauna.census_readout_mut() {
                r.predation.push(crate::CensusPredation { prey_id: prey, predator: founder, prey: pf, prey_body, kill: false });
            }
            // D2b readout: a patroller's strike its choice did not accept.
            let choosy =
                fauna.config.hunt.patrol && (founder == crate::Founder::Lanternjaw && fauna.controllers.layer(fauna.animals[i].id) == crate::Layer::Heuristic);
            if choosy
                && !crate::hunt::accepts(
                    &fauna.config,
                    &fauna.animals[i],
                    &fauna.animals[j],
                    fauna.tick,
                )
            {
                fauna.ledger_mut().strikes_unchosen_by_prey[pf.index()] += 1;
            }
        }
    }
    if let Ok(j) = fauna.animals.binary_search_by_key(&prey, |p| p.id) {
        let a = &fauna.animals[i];
        let p = &fauna.animals[j];
        if sp_miss_tap(a, p) {
            eprintln!("SPMISS start tick={} hunter={} prey={} lure={} ax={} az={} ay={} px={} pz={} py={} mode={:?} hbody={} pbody={}", fauna.tick, a.id, p.id, lure, a.pose.x, a.pose.z, a.pose.y_m, p.pose.x, p.pose.z, p.pose.y_m, p.mobility.mode, a.body, p.body);
        }
    }
}

pub(super) fn sp_miss_tap(a: &Animal, p: &Animal) -> bool {
    sp_miss_enabled()
        && a.founder == Some(crate::Founder::Seedporter)
        && p.founder == Some(crate::Founder::Bellwing)
}

pub(super) fn sp_miss_depart(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, cause: Departure) {
    let fauna = &fauna.see();
    if !sp_miss_enabled() { return; }
    if a.founder == Some(crate::Founder::Bellwing) {
        eprintln!("SPMISS departure tick={} prey={} cause={:?}", fauna.tick, a.id, cause);
    }
    if a.founder == Some(crate::Founder::Seedporter) {
        if let Some(s) = a.strike.filter(|s| s.phase != StrikePhase::Recovery) {
            eprintln!("SPMISS abort tick={} hunter={} prey={} cause={:?}", fauna.tick, a.id, s.prey, cause);
        }
    }
}

/// Opt-in strike outcome diagnostic (`SP_MISS_TAP=1`, unset by default). Records
/// seedporter/bellwing starts, contact geometry/mobility, defence, damage and
/// departures to stderr. The environment is read once; the disabled path is a
/// cached boolean check. Used by `runs/sp-miss/summarize.py` for local probes.
pub(super) fn sp_miss_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("SP_MISS_TAP").is_some())
}

// ------------------------------------------------------------------ colony strikes (J-WOOD-MEAT)

/// **The tick's strike intents** (colony P1 CONTRACT's queue, [`crate::ecs::ExtLane::strike_intent`]),
/// taken out of the core: the first each hunter asked for, by hunter. Empty in every world
/// without colonists.
fn colony_intents(fauna: &mut crate::live::Cx<'_>) -> std::collections::BTreeMap<u64, u64> {
    let mut out = std::collections::BTreeMap::new();
    for (hunter, prey) in std::mem::take(&mut fauna.strike_intents) {
        out.entry(hunter).or_insert(prey);
    }
    out
}

/// **A colony job's strike intent resolved** (colony P1 §7.6, Astra 16): the colonist at `i`
/// starts a strike on `prey` through the predators' own machine ([`start_strike`], then
/// [`strike_tick`] on the ticks after: the windup, the cost at the thrust, the thrust under the
/// step rule, the contact against where the prey is then, its guard, armour and dodge on a
/// keyed draw, the recovery) — never a hit of its own. It starts only when the strike's
/// capsule meets the prey now **and** along the thrust it would deliver (the wild hunter's
/// test, [`prey_in_capsule`], for its one named prey), with no terrain between its hand and the
/// prey's body (the colonist's own passage view: a door is open to it, a wall is not), the
/// colonist free to strike (awake, on its feet, no strike or recovery running) and the prey a
/// free body (not riding, climbing or anchored). Otherwise nothing happens: the intent was only
/// asked. Returns whether a strike started.
pub(super) fn colony_strike(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, prey: u64) -> bool {
    let a = fauna.animals[i];
    let Some(founder) = a.founder else { return false };
    if founder != Founder::Colonist {
        return false;
    }
    let Some(h) = crate::settlement::strike_hunter(&fauna.config, founder) else { return false };
    if prey == a.id
        || a.strike.is_some()
        || a.state == State::Asleep
        || a.attached.is_some()
        || a.mobility.climb.is_some()
        || a.mobility.falling
    {
        return false;
    }
    let Ok(j) = fauna.animals.binary_search_by_key(&prey, |p| p.id) else { return false };
    let p = fauna.animals[j];
    if p.attached.is_some() || p.mobility.climb.is_some() || crate::anchored(&p) || p.founder.is_none() {
        return false;
    }
    let phys = *fauna.config.founder(founder);
    let geometry = phys.body_at(a.body);
    let jaw = jaw_of(a.pose.x, a.pose.z, a.pose.heading_rad, geometry.length_m, h.jaw_forward_length_fraction);
    let reach = h.strike_reach_length_fraction * geometry.length_m;
    let tip = (jaw.0 + reach * a.pose.heading_rad.sin(), jaw.1 + reach * a.pose.heading_rad.cos());
    if !meets_capsule(&fauna.config, view, &a, &geometry, &h, jaw, tip, &p) {
        return false;
    }
    // The thrust it would deliver, predicted on a copy (the wild test's).
    let mut end = a;
    end.strike = Some(Strike { phase: StrikePhase::Lunge, ticks_left: crate::Hunter::ticks(h.lunge_s), prey, from_x: a.pose.x, from_z: a.pose.z, lure: false });
    for _ in 0..crate::Hunter::ticks(h.lunge_s) {
        advance_lunge(&fauna.config, view, &mut end, &phys, &h, &geometry);
    }
    let (from, to) = lunge_jaws(&end, &geometry, &h, (a.pose.x, a.pose.z));
    if !meets_capsule(&fauna.config, view, &end, &geometry, &h, from, to, &p) {
        return false;
    }
    // No terrain between the hand (at half its band) and the prey's middle.
    let Some(pg) = crate::body_of(&fauna.config, &p) else { return false };
    let hand_y = band_base(view, &a) + 0.5 * h.strike_height_m(&geometry);
    let prey_y = p.pose.y_m + 0.5 * pg.height_m;
    let own = crate::passage_view(view, founder.passes_doors());
    if !crate::perception::line_clear(&own, a.id, (jaw.0, hand_y, jaw.1), (p.pose.x, prey_y, p.pose.z)) {
        return false;
    }
    start_strike(fauna, i, prey);
    true
}
