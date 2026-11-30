//! **FLUSH** (HUNT-ESCAPE; Wrysk 2026-10-10, role call 8, option B: keep catching perched
//! bellwings, but usually miss — "bellwing would be able to react very quickly, so catching
//! one shouldnt be all that easy"): a flyer's own escape from a ground hunter it senses
//! coming. A body reflex under every controller, run in the flyer's tick, so its timing is
//! the world's, not its controller period's.
//!
//! - **What it senses** is its looming sense (`senses.loom_m`, no form vision): a body on
//!   whose prey list it is ([`crate::is_prey_of`], the perception's threat class) whose
//!   **strike** has begun — the crouch and the lunge, the jaw rising at it within its strike
//!   band — with the jaw within `loom_m × hunter.strike_warning_scale` of its eye;
//!   a short arm grab gives less visual warning than a whole-body lunge. Or it is **closing** within
//!   `loom_m` fast enough to reach it within [`crate::LightConfig::loom_tau_s`] (the loom's
//!   own rule, measured to the body's middle).
//! - **The reaction**: `flush_reaction_s` after, it takes off (a perched one pays its
//!   takeoff as any takeoff is paid) and **bursts** for `flush_burst_s` at
//!   `flush_speed_factor` × its cruise, sideways off the threat's line of travel (its
//!   heading) and rising at `flush_climb_fraction` of the burst's speed. Whether the snap
//!   closes on it or on air is the strike's own capsule test, made where the flyer is when
//!   the lunge ends: reaction and burst against the striker's windup, lunge and reach.
//! - **After**: until `flush_s` after the takeoff it flies on along its escape heading,
//!   climbing, neither sipping nor choosing to land; then its controller has it back.
//! - **No flush** when it is asleep, falling, grounded (rain or its rest hour: torpid), or
//!   cannot pay the takeoff; a burst that runs into a face ends there (hemmed in). It
//!   senses nothing beyond `loom_m`, and nothing still and not striking.
//! - **The lure keeps working**: a flyer drawn to a lure ([`crate::light::drawn_to_lure`])
//!   reads it as a flower and does not track the lit lanternjaw behind it, and a strike
//!   that began on a lured flyer ([`crate::Strike::lure`]) is not sensed by it.

use crate::predation::StrikePhase;
use crate::{Animal, Founder};

/// One flyer's escape, kept in `side.flushes` ([`crate::side::SideTable`]) (saved with the body: LOAD-EQUAL).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Flush {
    /// The threat it flushed from.
    pub from: u64,
    /// Where the threat was and its heading when sensed: the line it escapes off when the
    /// threat is gone by the takeoff.
    pub from_x: f64,
    pub from_z: f64,
    pub from_heading: f64,
    /// The tick its burst begins (after the reaction), the tick the burst ends, and the
    /// tick it may come down again.
    pub go: u64,
    pub burst_until: u64,
    pub until: u64,
    /// Its escape heading, set when the burst begins.
    pub heading: Option<f64>,
}

/// What a flushing flyer does this tick ([`step`]): its heading, its speed (× cruise) and
/// its climb (× cruise).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Escape {
    pub heading: f64,
    pub speed: f64,
    pub climb: f64,
    /// The burst's first tick: a perched body takes off now.
    pub takeoff: bool,
}

fn ticks(s: f64) -> u64 {
    if s.is_finite() && s > 0.0 { (s / cubarium_voxel::DT).round().max(1.0) as u64 } else { 0 }
}

/// The nearest body among `hunters` (indices into the animals) that the flyer `a` senses
/// looming at it now (module note), `None` when there is none.
pub(crate) fn sensed_threat(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal, hunters: &[usize], v: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<usize> {
    let ring = ring.into();
    let fauna = &fauna.see();
    let founder = a.founder?;
    let table = fauna.config.founder(founder).senses;
    if !(table.loom_m > 0.0) {
        return None;
    }
    let eye = crate::light::eye_of(&fauna.config, a, v)?;
    let lured = crate::light::drawn_to_lure(fauna, a.id);
    let tau = fauna.config.light.loom_tau_s;
    let mut best: Option<(f64, usize)> = None;
    for &k in hunters {
        let o = &fauna.animals[k];
        if o.id == a.id || o.attached.is_some() || o.founder == Some(founder) {
            continue;
        }
        let Some(og) = crate::body_of(&fauna.config, o) else { continue };
        let (dx, dz) = ring.delta((eye.0, eye.2), (o.pose.x, o.pose.z));
        let span = table.loom_m + og.length_m;
        if dx.abs() > span || dz.abs() > span {
            continue;
        }
        if !crate::is_prey_of(&fauna.config, o, a) {
            continue;
        }
        // The lure: the lit lanternjaw behind the flower it is drawn to is no threat to it.
        if lured && o.founder_state.lure > 0.0 {
            continue;
        }
        let striking = o.strike.filter(|s| s.phase != StrikePhase::Recovery);
        let d = match striking {
            Some(s) if s.prey == a.id && s.lure => continue,
            Some(_) => {
                // The strike looms from its start: the jaw, within its band, nearest the eye.
                let Some(h) = fauna.config.founder(o.founder?).active_hunter() else { continue };
                let jaw = crate::step::jaw_of(o.pose.x, o.pose.z, o.pose.heading_rad, og.length_m, h.jaw_forward_length_fraction);
                let (jx, jz) = ring.delta((eye.0, eye.2), (jaw.0, jaw.1));
                let s0 = crate::perception::base_m(o, v);
                let dy = eye.1.clamp(s0, s0 + h.strike_height_m(&og)) - eye.1;
                let d = (jx * jx + dy * dy + jz * jz).sqrt();
                if !(h.strike_warning_scale > 0.0) || d > table.loom_m * h.strike_warning_scale {
                    continue;
                }
                d
            }
            None => {
                if !crate::moved_recently(&fauna.config.predation, o) {
                    continue;
                }
                let dy = crate::perception::base_m(o, v) + 0.5 * og.height_m - eye.1;
                let d = (dx * dx + dy * dy + dz * dz).sqrt();
                let h = (dx * dx + dz * dz).sqrt();
                let (vx, vz) = (o.speed_m_s * o.pose.heading_rad.sin(), o.speed_m_s * o.pose.heading_rad.cos());
                let toward = if h > 0.0 { -(vx * dx + vz * dz) / h } else { 0.0 };
                if !(toward > 0.0) || (tau > 0.0 && d >= tau * toward) {
                    continue;
                }
                d
            }
        };
        if d <= table.loom_m && best.is_none_or(|(b, _)| d < b) {
            best = Some((d, k));
        }
    }
    best.map(|(_, k)| k)
}

/// The heading off a threat's line of travel: square to its heading, on the flyer's side of
/// the line (the flyer's id picks a side when it is on the line itself).
fn escape_heading(a: &Animal, tx: f64, tz: f64, theading: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> f64 {
    let ring = ring.into();
    let (hx, hz) = (theading.sin(), theading.cos());
    let (dx, dz) = ring.delta((tx, tz), (a.pose.x, a.pose.z));
    let along = dx * hx + dz * hz;
    let (px, pz) = (dx - along * hx, dz - along * hz);
    let side = if px * px + pz * pz > 1e-12 {
        // Which side of the heading the flyer is on: +1 its right (x of (hz, -hx)).
        if px * hz - pz * hx >= 0.0 { 1.0 } else { -1.0 }
    } else if a.id % 2 == 0 {
        1.0
    } else {
        -1.0
    };
    // Right of a heading θ (x = sin, z = cos) is θ + π/2.
    (theading + side * std::f64::consts::FRAC_PI_2).rem_euclid(std::f64::consts::TAU)
}

/// **The flush's tick** for the acting flyer (`o`, [`crate::own`]; module note): `calm` when
/// it cannot flush now (asleep, falling, grounded). `slot` is its entry of
/// `side.flushes` ([`crate::side::SideTable`]), read and written here and written back by the caller (ECS-S4: the
/// act's parallel motion pass reads the layer as the act began). `None` leaves the flyer to
/// its controller.
#[allow(clippy::too_many_arguments)]
pub(crate) fn step_own(o: &mut crate::own::Own<'_>, slot: &mut Option<Flush>, flight: &crate::Flight, hunters: &[usize], calm: bool, v: f64, ring: impl Into<cubarium_voxel::WrapM> + Copy) -> Option<Escape> {
    let ring = ring.into();
    let a = *o.me;
    let founder: Founder = a.founder?;
    if calm || !(flight.flush_speed_factor > 0.0) || !o.config.founder(founder).senses.live || a.attached.is_some() {
        *slot = None;
        return None;
    }
    let now = o.tick;
    if slot.is_some_and(|f| now >= f.until) {
        *slot = None;
    }
    if slot.is_none() {
        let k = sensed_threat(o, &a, hunters, v, ring)?;
        let t = o.see().animals[k];
        // TEMPERAMENT: a bold flyer reacts later.
        let go = now + ticks(crate::temperament::Dials::of(&o.config, &a).flight(flight).flush_reaction_s);
        let burst_until = go + ticks(flight.flush_burst_s).max(1);
        let until = (go + ticks(flight.flush_s)).max(burst_until);
        *slot = Some(Flush { from: t.id, from_x: t.pose.x, from_z: t.pose.z, from_heading: t.pose.heading_rad, go, burst_until, until, heading: None });
    }
    let f = (*slot)?;
    if now < f.go {
        return None;
    }
    let (heading, takeoff) = match f.heading {
        Some(h) => (h, false),
        None => {
            // The burst begins: off the threat's line as it is now (or as it was sensed).
            let seen = o.see().animals;
            let (tx, tz, th) = seen
                .binary_search_by_key(&f.from, |t| t.id)
                .ok()
                .map(|j| seen[j])
                .map_or((f.from_x, f.from_z, f.from_heading), |t| (t.pose.x, t.pose.z, t.pose.heading_rad));
            let h = escape_heading(&a, tx, tz, th, ring);
            if let Some(e) = slot.as_mut() {
                e.heading = Some(h);
            }
            let k = founder.index();
            o.claim(move |fauna: &mut crate::live::Cx<'_>| fauna.ledger_mut().flushes_by_founder[k] += 1);
            (h, true)
        }
    };
    Some(if now < f.burst_until {
        Escape { heading, speed: flight.flush_speed_factor, climb: flight.flush_climb_fraction * flight.flush_speed_factor, takeoff }
    } else {
        Escape { heading, speed: 1.0, climb: flight.lift_speed_fraction, takeoff }
    })
}

/// Whether the body `id` has burst from a threat and is still in its flush (the strike's
/// escape readout).
pub(crate) fn fled(fauna: &(impl crate::live::AsSee + ?Sized), id: u64) -> bool {
    let fauna = &fauna.see();
    fauna.side.flushes().get(&id).is_some_and(|f| f.heading.is_some())
}
