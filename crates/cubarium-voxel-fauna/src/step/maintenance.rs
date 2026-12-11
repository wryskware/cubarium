//! Step 2, maintenance: upkeep, riders, the gut and digestion, healing, eggs, growth and dispersal, the circadian state.

use super::*;
use crate::ecs::Emit;

/// Step 2: the upkeep, out of fuel, reserve and then body.
///
/// Respiration is one helper shared with the motor budget: organic matter from the
/// fuel, then reserve and body, each stock's energy leaving at its own density.
/// Only tissue sheds mineral to the gut. It returns what was paid and how much
/// of it came out of the body — the body's share is the structural loss a founder's
/// `Self` channel reports, and it is internal tissue loss, not a fictitious injury
/// model.
pub(super) fn respire(fauna: &mut crate::live::Cx<'_>, i: usize, want: f64, kind: Respiration) -> (f64, f64) {
    let (core, animals) = fauna.split();
    let Some((out, from_body)) = respire_body(&core.config, &mut animals[i], want) else {
        return (0.0, 0.0);
    };
    let paid = out.organic;
    let founder = fauna.animals[i].founder;
    book_respired(fauna.ledger_mut(), paid, kind);
    fauna.ledger_mut().heat_out += out.energy;
    // The balance measures' spend by lineage (counters only).
    if let Some(f) = founder {
        match kind {
            Respiration::Maintenance => fauna.ledger_mut().upkeep_by_founder[f.index()] += paid,
            Respiration::Motor | Respiration::Hunt => fauna.ledger_mut().motor_by_founder[f.index()] += paid,
            _ => {}
        }
    }
    (paid, from_body)
}

/// ECS-S1b: [`respire`]'s **body side**, on the body alone (so a component-mode stage can
/// run it in parallel and book the rest in id order): what left and the structure's share of
/// it, `None` when nothing was paid. The ledger side (the respiration and its split, the
/// heat, the lineage's spend) is the caller's.
pub(super) fn respire_body(config: &crate::FaunaConfig, a: &mut Animal, want: f64) -> Option<(Taken, f64)> {
    if !(want > 0.0) {
        return None;
    }
    let brood_share = if a.reproduction.brood > 0.0 {
        body::effective_config(config, a).reproduction.brood_share
    } else {
        0.0
    };
    let reserve_before = a.reserve;
    let (out, from_body) = withdraw(a, want);
    let paid = out.organic;
    if !(paid > 0.0) {
        return None;
    }
    // The brood pays its share of what the reserve respired (D1b): the κ-rule splits net
    // income, so the soma's share of upkeep is not charged to the eggs.
    if brood_share > 0.0 {
        a.reproduction.brood =
            (a.reproduction.brood - brood_share * (reserve_before - a.reserve)).max(0.0);
    }
    // The mineral that organic matter held is shed to the gut, so a body's mineral stays
    // in proportion to its tissue instead of banking for life; the energy leaves as heat.
    a.gut.mineral += out.mineral;
    Some((out, from_body))
}

/// **Organic matter out of a body**, the one pro-rata rule respiration and a parasite's
/// drain share: nitrogen-free fuel first at its own energy density, then reserve and
/// structure at their tissue density — the rule the plant layer's dead pools use,
/// so a body half respired is the same stuff it was. A body taken down to nothing hands
/// over every unit of its mineral and energy rather than keeping float dust. Returns the
/// three currencies that left and how much organic matter came out of the structure.
pub(super) fn withdraw(a: &mut Animal, want: f64) -> (Taken, f64) {
    let (fuel, tissue, from_body) = withdraw_parts(a, want);
    (
        Taken {
            organic: fuel.organic + tissue.organic,
            mineral: tissue.mineral,
            energy: fuel.energy + tissue.energy,
        },
        from_body,
    )
}

/// [`withdraw`] with its two parts kept apart: the fuel that left, the reserve and
/// structure tissue that left, and the structure's share of that tissue.
pub(super) fn withdraw_parts(a: &mut Animal, want: f64) -> (Taken, Taken, f64) {
    if !(want > 0.0) {
        return (Taken::default(), Taken::default(), 0.0);
    }
    let fuel = take_fuel(a, want);
    let (tissue, from_body) = withdraw_tissue(a, (want - fuel.organic).max(0.0));
    (fuel, tissue, from_body)
}

/// **Tissue out of a body, its fuel untouched**: `want` organic matter from the reserve
/// first, then the structure, the mineral and energy pro rata over reserve and structure
/// (the tissue density). Returns what left and the structure's share of it. A rider's take
/// ([`drain_riders`]) is this: LJ-RIDER, the documented rule ("reserve first, then
/// structure, all three currencies at the host's density"), so a host's fuel is never
/// part of it.
pub(super) fn withdraw_tissue(a: &mut Animal, want: f64) -> (Taken, f64) {
    if !(want > 0.0) {
        return (Taken::default(), 0.0);
    }
    let before = a.body + a.reserve;
    // The organism budget's upkeep with no income at this point of the tick: the reserve
    // first, and what it cannot pay is the body's dieback, respired out of the structure.
    let up = Budget::default().upkeep(&mut a.reserve, want);
    let from_body = up.unpaid.min(a.body);
    let paid = up.from_reserve + from_body;
    if !(paid > 0.0) {
        return (Taken::default(), 0.0);
    }
    a.body -= from_body;
    let share = |stock: f64| {
        if paid >= before {
            stock
        } else {
            pro_rata(stock, paid, before)
        }
    };
    let e = share(a.energy);
    let m = share(a.mineral);
    a.energy -= e;
    a.mineral -= m;
    (
        Taken {
            organic: paid,
            mineral: m,
            energy: e,
        },
        from_body,
    )
}

/// Nitrogen-free fuel out at its own stored energy density.
pub(super) fn take_fuel(a: &mut Animal, want: f64) -> Taken {
    let organic = want.max(0.0).min(a.fuel);
    let energy = if organic >= a.fuel {
        a.fuel_energy
    } else {
        pro_rata(a.fuel_energy, organic, a.fuel)
    };
    a.fuel -= organic;
    a.fuel_energy -= energy;
    Taken {
        organic,
        mineral: 0.0,
        energy,
    }
}

/// A reduced config cap returns excess fuel as digestion heat, conserving all stocks.
pub(crate) fn cap_fuel(fauna: &mut crate::live::Cx<'_>, i: usize) {
    let cap =
        body::effective_config(&fauna.config, &fauna.animals[i]).fuel_cap * fauna.animals[i].body;
    let excess = (fauna.animals[i].fuel - cap).max(0.0);
    if excess > 0.0 {
        let out = take_fuel(&mut fauna.animals[i], excess);
        book_respired(fauna.ledger_mut(), out.organic, Respiration::Digestion);
        fauna.ledger_mut().heat_out += out.energy;
    }
}

/// `organic` out of the reserve, which must hold it, with the mineral and energy at the
/// body's own density: a gestation instalment's and a clutch's one pro-rata rule.
pub(crate) fn take_from_reserve(a: &mut Animal, organic: f64) -> Taken {
    // RESERVE-DUST: never past what the reserve holds. A caller's "must hold it" can miss
    // by rounding (nursing splits one give across young by `room / rooms`, whose shares can
    // sum a hair past it); what is not taken stays in the reserve, and the caller books
    // the returned `organic`, which is what left.
    let organic = organic.min(a.reserve).max(0.0);
    let before = a.body + a.reserve;
    let mineral = pro_rata(a.mineral, organic, before);
    let energy = pro_rata(a.energy, organic, before);
    a.reserve -= organic;
    a.mineral -= mineral;
    a.energy -= energy;
    Taken {
        organic,
        mineral,
        energy,
    }
}

/// Step 2: **the parasites' take** (`design/handoffs/voxel-predation-parasite-2026-10-01.md`
/// §3, re-tied by LANTERNJAW-LIFE). Each rider takes [`crate::rider_take_per_s`] — its own
/// body × `parasite_take_body_per_day` per ecological day, so more the bigger it is — out of
/// its host's reserve, then structure, at the host's tissue density ([`withdraw_tissue`]:
/// the host's fuel is not part of it, LJ-RIDER). The rider retains the digestible share
/// and voids the rest through its gut. The host gives no
/// more than the host bears (`parasite_host_bear_per_day` × the host's body; one that wants
/// more drops off this tick, [`drop_off_grown`]). A transfer inside this layer, so no
/// boundary flow moves; the host's structural share is its `Self` channel's loss, as an
/// upkeep's is. Nothing protects the host: one drained below `body_min` starves as any other.
pub(super) fn drain_riders(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, threads: usize) {
    let day = fauna.config.life.ecological_day_s;
    if !(day > 0.0) || !(fauna.config.parasite_take_body_per_day > 0.0) {
        return;
    }
    let config: &crate::FaunaConfig = &fauna.config;
    let bear_per_s = config.parasite_host_bear_per_day / day;
    // ECS-S2, component mode in three passes, so each pass writes only the body it is on:
    // 1. every rider, as it stands now (after its upkeep): its host and its body;
    let mut riders: Vec<(u64, u64, f64)> = bodies
        .each_body(fauna, threads, |_, a, out: &mut Emit<'_, (u64, f64)>| {
            if let Some(hold) = a.attached {
                out.push((hold.host, a.body));
            }
        })
        .into_iter()
        .map(|(rider, (host, body))| (host, rider, body))
        .collect();
    if riders.is_empty() {
        return;
    }
    riders.sort_unstable_by_key(|&(host, rider, _)| (host, rider));
    // 2. each host shares one allowance based on its starting structure, in rider id order.
    let riders = &riders;
    let mut given: Vec<(u64, Drained)> = bodies
        .each_body(fauna, threads, |_, host, out: &mut Emit<'_, Drained>| {
            let id = host.id;
            let start = riders.partition_point(|&(h, _, _)| h < id);
            let mut allowance = bear_per_s * host.body * DT;
            for &(_, rider, rider_body) in riders[start..].iter().take_while(|&&(h, _, _)| h == id) {
                if allowance <= 0.0 {
                    break;
                }
                let want = (crate::rider_take_per_s(config, rider_body) * DT).min(allowance);
                // LJ-RIDER: tissue only, the host's fuel untouched. The take used to go through
                // `withdraw_parts`, fuel first: on a fed host nearly all of it was fuel, which
                // the rider kept only up to its fuel cap and respired past it, so its reserve
                // got next to nothing and young riders on well-fed hosts starved.
                let (tissue, from_body) = withdraw_tissue(host, want);
                allowance -= tissue.organic;
                if host.founder.is_some() && from_body > 0.0 {
                    host.founder_state.feedback.structural_loss += from_body;
                }
                out.push(Drained { rider, tissue, host_founder: host.founder });
            }
        })
        .into_iter()
        .map(|(_, d)| (d.rider, d))
        .collect();
    given.sort_unstable_by_key(|&(rider, _)| rider);
    // 3. each rider retains its digestible share at the host's tissue density.
    let given = &given;
    let kept = bodies.each_body(fauna, threads, |_, rider, out: &mut Emit<'_, Kept>| {
        let Ok(k) = given.binary_search_by_key(&rider.id, |&(r, _)| r) else {
            return;
        };
        let d = &given[k].1;
        let mut waste = d.tissue;
        let kept = take_from_pool(&mut waste, d.tissue.organic * config.parasite_tissue_yield);
        rider.reserve += kept.organic;
        rider.mineral += kept.mineral;
        rider.energy += kept.energy;
        rider.gut.organic += waste.organic;
        rider.gut.mineral += waste.mineral;
        rider.gut.energy += waste.energy;
        out.push(Kept { taken_organic: d.tissue.organic, host_founder: d.host_founder });
    });
    // The serial apply, in rider id order: the roster loop's bookings in its order.
    let mut fauna = bodies.apply(fauna);
    for (_, k) in kept {
        fauna.ledger_mut().parasite_taken_organic += k.taken_organic;
        if let Some(f) = k.host_founder {
            fauna.ledger_mut().rider_take_lost_by_founder[f.index()] += k.taken_organic;
        }
    }
}

/// What a host gave one rider ([`drain_riders`], pass 2).
pub(super) struct Drained {
    rider: u64,
    tissue: Taken,
    host_founder: Option<crate::Founder>,
}

/// What a rider took and what the ledger books for it ([`drain_riders`], pass 3).
pub(super) struct Kept {
    taken_organic: f64,
    host_founder: Option<crate::Founder>,
}

/// Step 2, after growth: **a rider drops off** (§4) where its host stands, a free juvenile
/// from here on, when it reaches its detach size — `parasite_detach_body_fraction` × its
/// lineage's `body_max` — or (LANTERNJAW-LIFE, Wrysk 2026-10-10: "they should drop off when
/// theyre too big") when it has **outgrown its host**: its host no longer bears its take
/// ([`crate::host_bears`]), whatever its size. One that outgrew its host below its detach
/// size then looks for a host that bears it (LJ-HOSTSWITCH, [`seek_hosts`]) while
/// `parasite_switch` is on.
pub(super) fn drop_off_grown(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>) {
    let fraction = fauna.config.parasite_detach_body_fraction;
    let give_up = cubarium_voxel::ticks_at_least_one(fauna.config.parasite_switch_give_up_s);
    for r in 0..fauna.animals.len() {
        let Some(hold) = fauna.animals[r].attached else {
            continue;
        };
        let Ok(h) = fauna.animals.binary_search_by_key(&hold.host, |a| a.id) else {
            continue;
        };
        let host = fauna.animals[h];
        let line = fraction * body::effective_config(&fauna.config, &fauna.animals[r]).body_max;
        let rider = fauna.animals[r].body;
        if rider < line && crate::host_bears(&fauna.config, rider, host.body) {
            continue;
        }
        crate::release(&mut fauna.animals[r], &host);
        fauna.step_off_beside(view, r, &host);
        fauna.ledger_mut().rider_dropoffs += 1;
        if rider < line && fauna.config.parasite_switch {
            let (rid, until) = (fauna.animals[r].id, fauna.tick + give_up);
            fauna.side.host_quests.insert(rid, until);
            fauna.host_switch.tried += 1;
        }
    }
    seek_hosts(fauna, view);
}

/// Step 2, after the drop-offs: **an outgrown rider takes a new host** (LJ-HOSTSWITCH; Wrysk
/// 2026-10-10: an outgrown larva looks for a bigger host). Each one looking, in id order,
/// takes the nearest host that bears it within `parasite_attach_radius_m` — the hatchlings'
/// rule, [`bearing_host`] — onto its back as a hatchling does. One at or past its detach
/// size needs none and stops looking; one past its give-up tick goes on free. The walk to a
/// host farther off is its heuristic's ([`host_seek`]). LJ-QUEST: a hostless hatchling
/// (`side.hatch_quests`) looks by the same rule; its first host is booked as a hatchling's
/// (`riders_attached`) and its quest in [`crate::HatchQuestTally`], not as a switch.
pub(super) fn seek_hosts(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>) {
    if fauna.side.host_quests.is_empty() {
        return;
    }
    let tick = fauna.tick;
    let ring = view.config.wrap_m();
    let fraction = fauna.config.parasite_detach_body_fraction;
    // In id order (a BTreeMap's before ECS-S7b): a quest's end can reach the state.
    let mut quests: Vec<(u64, u64)> = fauna.side.host_quests.iter().map(|(&id, &until)| (id, until)).collect();
    quests.sort_unstable();
    for (id, until) in quests {
        // LJ-QUEST: a hatchling's first quest, not an outgrown rider's.
        let hatchling = fauna.side.hatch_quests.contains_key(&id);
        let end = |fauna: &mut crate::live::Cx<'_>| end_quest(fauna, id);
        let Ok(r) = fauna.animals.binary_search_by_key(&id, |a| a.id) else {
            // Gone (eaten, starved): nothing to tally.
            end(fauna);
            continue;
        };
        let a = fauna.animals[r];
        let Some(lineage) = a.founder else {
            end(fauna);
            continue;
        };
        if a.attached.is_some() {
            end(fauna);
            continue;
        }
        if a.body >= fraction * body::effective_config(&fauna.config, &a).body_max {
            end(fauna);
            if hatchling {
                fauna.hatch_quest_tally.grew += 1;
            } else {
                fauna.host_switch.grew += 1;
            }
            continue;
        }
        // Past its give-up tick it goes on free, even if a host has just come into reach
        // (LJ-QUEST-TESTS: the deadline is checked before contact).
        if tick >= until {
            end(fauna);
            if hatchling {
                fauna.hatch_quest_tally.gave_up += 1;
            } else {
                fauna.host_switch.gave_up += 1;
            }
            continue;
        }
        let at = (a.pose.x, a.pose.z);
        // Mid-strike or on a wall it finishes first; it takes a host from the ground.
        let free = a.strike.is_none() && a.mobility.climb.is_none();
        let radius = fauna.config.parasite_attach_radius_m;
        if let Some(host) = free.then(|| bearing_host(fauna, &[], lineage, a.body, at, radius, ring)).flatten() {
            let rider = &mut fauna.animals[r];
            rider.attached = Some(crate::Attachment { host: host.id });
            rider.site = host.site;
            rider.pose = host.pose;
            fauna.side.drop_plans.remove(&id);
            fauna.side.wading.remove(&id);
            fauna.side.trapped.remove(&id);
            end(fauna);
            if hatchling {
                fauna.ledger_mut().riders_attached += 1;
                fauna.hatch_quest_tally.hosted += 1;
                if let Some(f) = host.founder {
                    fauna.hatch_quest_tally.by_host[f.index()] += 1;
                }
            } else {
                fauna.host_switch.made += 1;
                if let Some(f) = host.founder {
                    fauna.host_switch.by_host[f.index()] += 1;
                }
            }
            continue;
        }
    }
}

/// A quest's end: the body is no longer looking (and, LJ-QUEST, no longer a hatchling's).
fn end_quest(fauna: &mut crate::live::Cx<'_>, id: u64) {
    fauna.side.host_quests.remove(&id);
    fauna.side.hatch_quests.remove(&id);
}

/// The write side's **host seek** (LJ-HOSTSWITCH): an outgrown rider looking for a new host,
/// over its own heuristic, walks straight at the nearest host that bears it within
/// `parasite_switch_radius_m` ([`bearing_host`]); `None` when it is not looking or none is
/// in reach, and its heuristic goes on (a lanternjaw is fast: it runs a host down rather
/// than waiting for one to pass, and hunts meanwhile when none is near).
pub(super) fn host_seek(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>) -> Option<Actions> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    if a.attached.is_some() || !fauna.side.host_quests().contains_key(&a.id) {
        return None;
    }
    let lineage = a.founder?;
    let ring = view.config.wrap_m();
    let host = bearing_host(fauna, &[], lineage, a.body, (a.pose.x, a.pose.z), fauna.config.parasite_switch_radius_m, ring)?;
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (host.pose.x, host.pose.z));
    Some(glider::walk_toward(a, dx, dz, 0.0))
}

/// After the act: **every rider is carried** to its host's place (§2) — the host's face,
/// and the host's pose as its anchor on the host's back — so a rider crosses a seam, a
/// ledge or a wall exactly as its host did.
pub(super) fn carry_riders(fauna: &mut crate::live::Cx<'_>) {
    for r in 0..fauna.animals.len() {
        let Some(hold) = fauna.animals[r].attached else {
            continue;
        };
        let Ok(h) = fauna.animals.binary_search_by_key(&hold.host, |a| a.id) else {
            continue;
        };
        let (site, pose) = (fauna.animals[h].site, fauna.animals[h].pose);
        let rider = &mut fauna.animals[r];
        rider.site = site;
        rider.pose = pose;
    }
}

/// One respiration on the boundary: the total and its named split, except provisioning
/// loss, which is included only in the total and the provisioning readouts.
pub(super) fn book_respired(l: &mut crate::FaunaLedger, paid: f64, kind: Respiration) {
    l.respired_out += paid;
    match kind {
        Respiration::Maintenance => l.respired_maintenance_out += paid,
        Respiration::Motor => l.respired_motor_out += paid,
        Respiration::Digestion => l.respired_digestion_out += paid,
        Respiration::Gestation => l.respired_gestation_out += paid,
        Respiration::Hunt => l.respired_hunt_out += paid,
        Respiration::Heal => l.respired_heal_out += paid,
        Respiration::Provision => {}
    }
}

/// The provisioning loss (roster R3, [`crate::pack`]): `organic` respired and `energy`
/// out as heat.
pub(crate) fn book_provision_loss(l: &mut crate::FaunaLedger, organic: f64, energy: f64) {
    if organic > 0.0 {
        book_respired(l, organic, Respiration::Provision);
    }
    l.heat_out += energy;
}

/// Step 2: every animal whose age is a multiple of the tick period converted from
/// [`crate::LifeConfig::gut_void_s`] (default 30 s) empties its gut
/// onto its own face as litter. Birth ticks stagger the voids; a gut holding only mineral
/// goes straight to the soluble pool (the flora layer's zero-organic deposit rule).
///
/// LATRINE ([`crate::bowel`]): a lineage that holds its waste ([`crate::Bowel::holds`], the
/// colonist) moves the void into its bowel instead; only a bowel past its capacity voids where
/// the body stands (an accident, `bowel_accidents`). Every other lineage is as before.
pub(super) fn void_guts(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, flora: &mut Flora, threads: usize) {
    let period = cubarium_voxel::ticks_at_least_one(fauna.config.life.gut_void_s);
    let config: &crate::FaunaConfig = &fauna.config;
    // ECS-S2: each body empties its own gut; the deposits land in id order.
    let dung = bodies.each_body(fauna, threads, |_, a, out: &mut Emit<'_, (Site, Taken, bool)>| {
        if a.age_ticks % period != 0 {
            return;
        }
        let gut = std::mem::take(&mut a.gut);
        let bowel = a.founder.map(|f| config.founder(f).bowel).filter(|b| b.holds);
        let Some(bowel) = bowel else {
            out.push((a.site, gut, false));
            return;
        };
        if !crate::bowel::held(a) {
            a.bowel_since = a.age_ticks;
        }
        a.bowel.organic += gut.organic;
        a.bowel.mineral += gut.mineral;
        a.bowel.energy += gut.energy;
        if a.bowel.organic > bowel.capacity(a) {
            out.push((a.site, std::mem::take(&mut a.bowel), true));
        }
    });
    let mut fauna = bodies.apply(fauna);
    for (_, (site, dung, accident)) in dung {
        if accident {
            fauna.ledger_mut().bowel_accidents += 1;
        }
        fauna.ledger_mut().book_deposit(flora, site, DepositKind::Litter, dung);
    }
}

/// **Rain grounds flyers** (backlog §12, Wrysk 2026-10-08: "rain should ground
/// bellwings"): each flying lineage's latch ([`Mobility::rain_grounded`]) goes on at the
/// rain rate per game second at or over its [`crate::Flight::rain_ground_m_per_s`],
/// and off once the rain is under that less [`crate::Flight::rain_ground_hysteresis_m_per_s`]
/// or has stopped.
pub(super) fn rain_latch(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, rain: f64, game_second_s: f64, threads: usize) {
    let config: &crate::FaunaConfig = &fauna.config;
    // ECS-S2: each body's own latch, from its own state and the config.
    bodies.each_body(fauna, threads, |_, a, _: &mut Emit<'_, ()>| {
        let Some(founder) = a.founder else {
            return;
        };
        let Some(flight) = config.founder(founder).flight else {
            return;
        };
        let m = &mut a.mobility;
        let threshold = if m.rain_grounded {
            flight.rain_ground_m_per_s - flight.rain_ground_hysteresis_m_per_s
        } else {
            flight.rain_ground_m_per_s
        };
        // Weather publishes its sim-time rate as f32. Use the nearest rate it can
        // represent at the cutoff so that this sample counts at the inclusive boundary.
        let threshold = f64::from((threshold / game_second_s) as f32) * game_second_s;
        m.rain_grounded = rain > 0.0 && rain >= threshold;
    });
}

/// Step 1b: who sleeps this tick, and the two latches — **one precedence**
/// (`design/metabolism-meals-2026-10-02.md` repair 2 item 7):
///
/// - **a. Safety and alert**: a body on a wall, flying, not perched (a glider), under
///   water, mid-strike or alerted by a hit ([`crate::PredationConfig::alert_s`]) stays
///   awake, as before.
/// - **b. The emergency latch** ([`Animal::emergency`]): on at reserve hunger
///   `wake_hunger`, off below `emergency_clear_hunger`. While on, the body is awake in any
///   phase; it may seek and eat when its eating latch is on, and with a full stomach it
///   stays up waiting for digestion.
/// - **c. Off-phase**: otherwise a body sleeps when its lineage's
///   [`Activity`](crate::Activity) says it is not its hour, where it stands.
/// - **d. On-phase**: awake. The eating latch decides whether it eats and hunts.
///
/// **The eating latch** ([`Animal::eating`]) goes on here, in an awake body that is
/// on-phase or in an emergency, once its stomach is at or under `s_start · K`; it goes off
/// only at a full event, where the intake is. A body that falls asleep drops its held
/// actions, so waking does not replay a stale stride; heuristic bodies carry no lineage
/// and never sleep. A recovery is dropped by a sleep that outlasts it.
pub(super) fn circadian(
    fauna: &mut FaunaCore,
    bodies: &mut Bodies<'_, '_>,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    clock_on: bool,
    daylight: f64,
    threads: usize,
) {
    // The roster is the bodies as they stand here (nothing written since the last frozen
    // point): the frozen view the pass reads the others from.
    // RHYTHMS-CADENCE: the running bodies a sleeper may hear (none to read while nobody
    // sleeps).
    let (loud, nurseries) = {
        let fz = bodies.frozen(fauna);
        let loud = if fz.animals.iter().any(|a| a.state == State::Asleep) {
            crate::rhythm::loud_bodies(&fz)
        } else {
            Vec::new()
        };
        // The dens raising dependent young (BONDS stage 1: dens, not packs): a grown hound's
        // bout at its den there is a provisioning one. Held as the grown hounds' ids.
        let mut dens: Vec<u64> = fz
            .animals
            .iter()
            .filter(|a| crate::pack::hound(&fz.config, a) && crate::social::dependent(&fz.config, a))
            .filter_map(|a| crate::pack::den_of(&fz, a.id).map(crate::pack::den_key))
            .collect();
        dens.sort_unstable();
        dens.dedup();
        let nurseries: Vec<u64> = if dens.is_empty() {
            Vec::new()
        } else {
            fz.animals
                .iter()
                .filter(|a| crate::pack::grown_hound(&fz.config, a))
                .filter(|a| crate::pack::den_of(&fz, a.id).is_some_and(|d| dens.binary_search(&crate::pack::den_key(d)).is_ok()))
                .map(|a| a.id)
                .collect()
        };
        (loud, nurseries)
    };
    // BRAIN-REST: the bouts and asks of bodies gone from the world go at the barrier, with
    // their entities (ECS-S7a, S7b).
    let c = Clock {
        view,
        clock_on,
        daylight,
        downpour: view.weather.mode == cubarium_voxel::weather::RainMode::Downpour,
        hours: crate::rhythm::hours_per_tick(&view.config.day),
        seed: view.config.seed,
        alert_ticks: u32::try_from(cubarium_voxel::ticks_at_least_one(fauna.config.predation.alert_s)).unwrap_or(u32::MAX),
        loud: &loud,
        nurseries: &nurseries,
    };
    // ECS-S2, component mode: each body settles its own rest from its own state and the
    // frozen layer. A body whose heuristic would ask the route caches (a pack adult's walk
    // home, a glider's better roost) bails, untouched, to the serial lane below.
    let settled = bodies.each_body_balanced(fauna, threads, |core, a, out: &mut Emit<'_, Option<Settled>>| {
        let mut me = *a;
        let mut s = Settled::default();
        let Some(before) = circadian_before(core, &c, &mut me, &mut s) else {
            return;
        };
        let ask = match before.rest {
            Some(_) => match frozen_rest_ask(core, &c, &mut me) {
                Some(ask) => ask,
                None => {
                    out.push(None);
                    return;
                }
            },
            None => core.side.rest_asks().get(&me.id).copied().unwrap_or_default(),
        };
        circadian_after(core, &c, &mut me, &before, ask, &mut s);
        *a = me;
        out.push(Some(s));
    });
    // The serial apply, in id order (ECS-S8b: in an apply over the frozen view, so its side
    // writes land on the bodies); then the bailed bodies, in id order.
    let mut bailed = Vec::new();
    bodies.frozen_lane(fauna, |cx| {
        for (id, s) in settled {
            match s {
                Some(s) => s.apply(cx, view, id),
                None => bailed.push(id),
            }
        }
    });
    // ECS-S8a: the bail lane reads the others from the frozen roster, as the roster loop did:
    // each redone body's frozen row is refreshed as it goes (a one-row frozen point: a later
    // bailed body hears and routes around it as redone, the rest as the pass found them), and
    // the redone bodies go to their components after, in id order. The route caches' asks
    // run in a lane over the frozen roster's rows (ECS-S8b: `Bodies::refresh_lane`), and each
    // redone body's apply in an apply over the frozen view, so the next one reads it.
    let mut redone = Vec::new();
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::spot::count("circadian.bailed", bailed.len() as u64);
    for id in bailed {
        let Ok(i) = bodies.roster().binary_search_by_key(&id, |a| a.id) else {
            continue;
        };
        let mut me = bodies.roster()[i];
        let mut s = Settled::default();
        let Some(before) = circadian_before(&bodies.frozen(fauna), &c, &mut me, &mut s) else {
            continue;
        };
        let ask = match before.rest {
            Some(_) => bodies.refresh_lane(fauna, |frozen| {
                frozen.animals[i] = me;
                let ask = heuristic_rest_ask(frozen, i, view, fv, c.downpour);
                me = frozen.animals[i];
                ask
            }),
            None => bodies.frozen(fauna).side.rest_asks().get(&me.id).copied().unwrap_or_default(),
        };
        circadian_after(&bodies.frozen(fauna), &c, &mut me, &before, ask, &mut s);
        bodies.refresh_row(i, me);
        bodies.frozen_lane(fauna, |cx| s.apply(cx, view, id));
        redone.push(me);
    }
    if !redone.is_empty() {
        bodies.lane(fauna, |cx| {
            for me in redone {
                if let Some(k) = cx.animals.index_of(me.id) {
                    cx.animals[k] = me;
                }
            }
        });
    }
}

/// The circadian stage's shared inputs for the tick.
struct Clock<'a> {
    view: &'a VoxelView<'a>,
    clock_on: bool,
    daylight: f64,
    downpour: bool,
    hours: f64,
    seed: u64,
    alert_ticks: u32,
    /// The roster indices of the bodies a sleeper may hear ([`crate::rhythm::loud_bodies`]).
    loud: &'a [usize],
    nurseries: &'a [u64],
}

/// One body's circadian outcome for the layer ([`circadian`]'s serial apply): its lineage's
/// counters, its own entries of the rest maps, and a face sky to cache.
#[derive(Default)]
struct Settled {
    founder: Option<crate::Founder>,
    rest_bout: bool,
    wake: Option<crate::rhythm::Wake>,
    emergency_wake: bool,
    sleep_flip: bool,
    dark_awake: bool,
    light_rest: bool,
    deep_sleep: bool,
    deep_bout: bool,
    /// Its BRAIN-REST bout's end, when changed: `Some(None)` removes it.
    brain_bout: Option<Option<u64>>,
    rest_ask_removed: bool,
    /// The terrain sky of its face, read on a cache miss.
    sky: Option<((i64, u32, u32), f64)>,
}

impl Settled {
    fn apply(self, fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, id: u64) {
        if let Some((key, sky)) = self.sky {
            let version = view.terrain_version;
            if fauna.face_sky.0 != Some(version) {
                cubarium_voxel::voxel_reader!(FaceSky, whole);
                fauna.face_sky.0 = Some(version);
                fauna.face_sky.1.clear();
            }
            fauna.face_sky.1.entry(key).or_insert(sky);
        }
        match self.brain_bout {
            Some(Some(until)) => {
                fauna.side.brain_bouts.insert(id, until);
            }
            Some(None) => {
                fauna.side.brain_bouts.remove(&id);
            }
            None => {}
        }
        if self.rest_ask_removed {
            fauna.side.rest_asks.remove(&id);
        }
        let Some(founder) = self.founder else {
            return;
        };
        let k = founder.index();
        let l = fauna.ledger_mut();
        if self.rest_bout {
            l.rest_bouts_by_founder[k] += 1;
        }
        match self.wake {
            Some(crate::rhythm::Wake::Footfall) => l.alarm_wakes_by_founder[k] += 1,
            Some(crate::rhythm::Wake::Call) => l.call_wakes_by_founder[k] += 1,
            Some(crate::rhythm::Wake::Sight) => l.sight_wakes_by_founder[k] += 1,
            None => {}
        }
        if self.emergency_wake {
            l.emergency_wakes_by_founder[k] += 1;
        }
        if self.sleep_flip {
            l.sleep_flips_by_founder[k] += 1;
        }
        if self.dark_awake {
            l.dark_awake_ticks_by_founder[k] += 1;
        }
        if self.light_rest {
            l.light_rest_ticks_by_founder[k] += 1;
        }
        if self.deep_sleep {
            l.deep_sleep_ticks_by_founder[k] += 1;
        }
        if self.deep_bout {
            l.deep_bouts_by_founder[k] += 1;
        }
    }
}

/// What [`circadian_before`] settled for [`circadian_after`].
struct Before {
    founder: crate::Founder,
    phys: crate::FounderPhysiology,
    hungry: f64,
    emergency: bool,
    /// BONDS-PATROL: a hungry hound ([`crate::pack::hungry`]): its eating latch may come on
    /// out of its hours (whether it is kept up is [`crate::pack::stays_up`]).
    appetite: bool,
    on_phase: bool,
    dark_awake: bool,
    free: bool,
    rest: Option<Rest>,
}

/// The circadian rule's first half on body `a` (a lineage body; `None` for the rest): its
/// rest bout, a wake, its emergency latch and whether its rhythm puts it to rest.
fn circadian_before(core: &(impl crate::live::AsSee + ?Sized), c: &Clock<'_>, a: &mut Animal, s: &mut Settled) -> Option<Before> {
    let core = &core.see();
    let founder = a.founder?;
    let view = c.view;
    let life = core.config.life;
    let v = view.config.voxel_m;
    let tick = core.tick;
    s.founder = Some(founder);
    let phys = *core.config.founder(founder);
    let leaning = c.clock_on && phys.active == crate::Activity::Leaning;
    let shade = leaning && phys.rhythm.shade_is_night;
    // A dark-active body reads the light at its own face (§3.1B): the face's terrain sky,
    // cached per face. So does a leaning that takes shade for night.
    let sky = if c.clock_on && (phys.active.reads_face_light() || shade) {
        match a.pose.column_in(v, view.config.wrap()) {
            Some((cx, cz)) => {
                let wx = cx.rem_euclid(i64::from(view.config.width));
                let y = a.sense_layer(v);
                let key = (wx, y, cz);
                let cached = (core.face_sky.0 == Some(view.terrain_version)).then(|| core.face_sky.1.get(&key).copied()).flatten();
                cached.unwrap_or_else(|| {
                    let sky = view.sky_visibility(wx, y, cz);
                    s.sky = Some((key, sky));
                    sky
                })
            }
            None => 1.0,
        }
    } else {
        1.0
    };
    // RHYTHMS-CADENCE: a leaning's rest bouts, drawn from its chance now.
    let dark_face = sky.clamp(0.0, 1.0) * c.daylight < life.day_line;
    if leaning {
        // TEMPERAMENT: a restless body's bouts are shorter.
        let rhythm = crate::temperament::Dials::of(&core.config, a).rhythm(&phys.rhythm);
        let p = rhythm.chance(core.horizon, dark_face);
        let left = crate::rhythm::advance(&rhythm, a.rest_ticks, p, c.hours, c.seed, a.id, tick);
        if a.rest_ticks == 0 && left > 0 {
            s.rest_bout = true;
        }
        a.rest_ticks = left;
    } else {
        a.rest_ticks = 0;
    }
    // CALLS-REST: the one wake rule (`rhythm::wakes`): a footfall it hears (a run, or a
    // rush where its lineage hears one), a heeded call, or in light rest a pressing threat.
    // It stays up for `alert_s`.
    if a.state == State::Asleep {
        if let Some(why) = crate::rhythm::wakes_body(core, view, a, c.loud) {
            a.alert_ticks = a.alert_ticks.max(c.alert_ticks);
            s.wake = Some(why);
        }
    }
    let hungry = hunger(a, &phys.core);
    let emergency = if a.emergency {
        hungry >= phys.emergency_clear_hunger
    } else {
        hungry >= phys.wake_hunger
    };
    let on_phase = phys.lure_daylight
        || if leaning {
            a.rest_ticks == 0
        } else {
            phys.active.awake_in(c.clock_on, c.daylight, sky, core.night, phys.active_window, &life)
        };
    let dark_awake = on_phase
        && c.clock_on
        && c.daylight >= life.day_line
        && (phys.active.reads_face_light() || (shade && dark_face));
    let at_drink = a.drinking && a.state != State::Asleep
        && matches!(a.drink_goal, Some(crate::maps::drinking::DrinkRoute::Drink { .. }));
    let free = !at_drink && !crate::wild_thirst::weak(&core.config, a)
        && a.alert_ticks == 0
        && a.mobility.climb.is_none()
        && a.mobility.mode != crate::MobilityMode::Fly
        // A glider (F3) sleeps only perched.
        && (phys.glider.is_none() || a.mobility.mode == crate::MobilityMode::Perched)
        && a.mobility.submerged_ticks == 0
        // AMPHIBIOUS-SNAIL: an amphibious body out of water stays up to get back.
        && !a.mobility.ashore
        // Repair 3 item 4: attached (a rider) and falling bodies are awake.
        && a.attached.is_none()
        && !a.mobility.falling
        && !a
            .strike
            .is_some_and(|s| s.phase != StrikePhase::Recovery);
    // BONDS-PATROL: a hungry hound (its stomach, not its reserve) may switch its eating
    // latch on out of its hours. BONDS-GORGE: only one that gets up for food (its stomach
    // empty and its reserve under `search_reserve`) or has a meal there for it (its mouth on
    // a carcass, or one it knows of: BONDS-GORGE-FIX) is kept from sleep by its rhythm, and
    // one asleep wakes when either holds ([`crate::pack::stays_up`]); a well-stocked hound
    // with nothing to eat rests on an empty stomach.
    let appetite = crate::pack::hungry(&core.config, a);
    let stays_up = crate::pack::stays_up(core, view, a);
    let rest = if free && !on_phase && !emergency && !stays_up {
        Some(Rest::Sleep)
    } else {
        None
    };
    if rest.is_none() {
        // CALLS-REST step 5: a bed search lasts one rest onset.
        a.doze.bed_until = 0;
    }
    Some(Before { founder, phys, hungry, emergency, appetite, on_phase, dark_awake, free, rest })
}

/// [`heuristic_rest_ask`] on the frozen layer, for body `a` whose rhythm would put it to rest;
/// `None` where the heuristic would read the route caches ([`crate::pack::must_walk_home`]
/// past its first checks: a heuristic pack adult; [`glider::better_roost`]: an awake glider
/// under its own heuristic out of a downpour), which the serial lane asks live.
fn frozen_rest_ask(core: &(impl crate::live::AsSee + ?Sized), c: &Clock<'_>, a: &mut Animal) -> Option<crate::RestAsk> {
    let core = &core.see();
    let founder = a.founder?;
    let phys = core.config.founder(founder);
    // CALLS-REST step 5: a heuristic body looks for a bed with no hunter scent first.
    let heuristic = core.controllers.layer(a.id) == crate::Layer::Heuristic;
    if heuristic && crate::sleep::bed_ask_body(core, a, c.view) {
        return Some(crate::RestAsk::Stay);
    }
    let walks_home = heuristic && crate::pack::grown_hound(&core.config, a);
    let roosts = phys.glider.is_some() && !c.downpour && a.state != State::Asleep && heuristic;
    if walks_home || roosts {
        return None;
    }
    Some(crate::RestAsk::Default)
}

/// The circadian rule's second half on body `a`, with its rest request `ask`: a BRAIN-REST
/// bout, the sleep itself, the eating latch and the light-or-deep choice.
fn circadian_after(core: &(impl crate::live::AsSee + ?Sized), c: &Clock<'_>, a: &mut Animal, b: &Before, ask: crate::RestAsk, s: &mut Settled) {
    let core = &core.see();
    let tick = core.tick;
    let (founder, phys) = (b.founder, b.phys);
    a.intent.executed.rest = ask;
    // BRAIN-REST: a granted brain rest lasts one bout (`rest.brain_bout_s` from its first
    // granted tick), then the ask clears and the body is awake for its brain's next
    // sample; not inside a deep bout. Any other outcome (the rhythm's sleep, a wake, an
    // emergency, no ask) ends the bout record.
    let id = a.id;
    let was_bout = core.side.brain_bouts().get(&id).copied();
    let mut bout = was_bout;
    let rest = match (b.rest, ask) {
        (Some(_), crate::RestAsk::Stay) => {
            bout = None;
            None
        }
        (Some(r), _) => {
            bout = None;
            Some(r)
        }
        (None, crate::RestAsk::Rest) if b.free && !b.emergency => {
            let length = phys.rest.brain_bout_s;
            if length.is_finite() && length > 0.0 {
                let until = *bout.get_or_insert_with(|| tick + cubarium_voxel::ticks_at_least_one(length));
                if tick >= until && !crate::sleep::deep_asleep(a) {
                    bout = None;
                    s.rest_ask_removed = true;
                    a.intent.executed.rest = crate::RestAsk::Default;
                    a.homing_ticks = 0;
                    None
                } else {
                    Some(Rest::Sleep)
                }
            } else {
                Some(Rest::Sleep)
            }
        }
        (None, _) => {
            bout = None;
            a.homing_ticks = 0;
            None
        }
    };
    if bout != was_bout {
        s.brain_bout = Some(bout);
    }
    a.alert_ticks = a.alert_ticks.saturating_sub(1);
    let was_asleep = a.state == State::Asleep;
    if b.emergency && !a.emergency && was_asleep {
        s.emergency_wake = true;
    }
    a.emergency = b.emergency;
    match rest {
        Some(reason) => {
            if a.state != State::Asleep {
                a.state = State::Asleep;
                a.drink_goal = None;
                a.founder_state.held = Actions::REST;
                a.founder_state.lure = 0.0;
                a.founder_state.lift = 0.0;
            }
            a.rest = Some(reason);
            if a.strike.is_some_and(|s| s.phase == StrikePhase::Recovery) {
                a.strike = None;
            }
        }
        None => {
            if a.state == State::Asleep {
                a.state = State::Resting;
            }
            a.rest = None;
        }
    }
    if was_asleep != (a.state == State::Asleep) {
        s.sleep_flip = true;
    }
    if b.dark_awake && a.state != State::Asleep {
        s.dark_awake = true;
    }
    // The eating latch goes on (rule 7: on-phase, or in an emergency, or a hungry hound by
    // its stomach; awake; not riding a host).
    let nursing = c.nurseries.binary_search(&a.id).is_ok();
    let kind = bout_kind_now(a, &phys, nursing);
    if !a.eating
        && a.state != State::Asleep
        && (b.on_phase || b.emergency || b.appetite)
        && a.attached.is_none()
        && a.stomach.organic() <= phys.gut.s_start(b.hungry) * phys.gut.capacity(a.body)
    {
        a.eating = true;
        a.bout = Some(crate::Bout {
            start_tick: tick,
            kind,
        });
    }
    if let Some(bt) = a.bout.as_mut() {
        bt.kind = bt.kind.max(kind);
    }
    // CALLS-REST: the body's light-or-deep choice inside its rest ([`crate::sleep`]).
    let began = crate::sleep::step_body(core, a, founder, was_asleep, c.seed);
    if a.state == State::Asleep {
        if a.doze.light {
            s.light_rest = true;
        } else {
            s.deep_sleep = true;
        }
    }
    s.deep_bout = began;
}

/// **A heuristic's rest request** when its rhythm would put it to rest (CONTRACTS): stay up
/// while a pack adult must walk home to its den, or a glider under its own heuristic has a
/// better roost in reach (unless in a downpour or already asleep); else no request.
pub(super) fn heuristic_rest_ask(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, downpour: bool) -> crate::RestAsk {
    let founder = fauna.animals[i].founder.expect("a founder");
    let phys = *fauna.config.founder(founder);
    // CALLS-REST step 5: a heuristic body looks for a bed with no hunter scent first.
    let heuristic = fauna.controllers.layer(fauna.animals[i].id) == crate::Layer::Heuristic;
    if heuristic && crate::sleep::bed_ask(fauna, i, view) {
        return crate::RestAsk::Stay;
    }
    if crate::pack::must_walk_home(fauna, i, view)
        || (phys.glider.is_some()
            && !downpour
            && fauna.animals[i].state != State::Asleep
            && (fauna.controllers.layer(fauna.animals[i].id) == crate::Layer::Heuristic)
            && glider::better_roost(fauna, i, view, fv).is_some())
    {
        crate::RestAsk::Stay
    } else {
        crate::RestAsk::Default
    }
}

/// **Out of its waking now** (before the emergency latch): its lineage's rhythm says it is
/// not its hour, or, a leaning ([`crate::Activity::Leaning`]), it is in a rest bout. The
/// circadian stage settles the bout first each tick; the reflexes that send a body to its
/// rest (the roost, the den, a flyer's descent) read this.
pub(crate) fn off_phase(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, clock_on: bool, daylight: f64) -> bool {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let Some(f) = a.founder else {
        return false;
    };
    let phys = fauna.config.founder(f);
    if phys.active == crate::Activity::Leaning {
        return clock_on && a.rest_ticks > 0;
    }
    !phys.active.awake_in(clock_on, daylight, 1.0, fauna.night, phys.active_window, &fauna.config.life)
}

/// The reason a bout has this tick (repair 2 item 8): an emergency, then a body feeding
/// young (carrying an escrow, or a pack adult whose pack has pups; a giver's bout is also
/// marked where it regurgitates, [`crate::pack`]), then a juvenile under its lineage's
/// `birth_body`, else normal.
pub(super) fn bout_kind_now(a: &Animal, phys: &crate::FounderPhysiology, nursing: bool) -> crate::BoutKind {
    if a.emergency {
        crate::BoutKind::Emergency
    } else if a.reproduction.escrow.is_some() || nursing {
        crate::BoutKind::Provisioning
    } else if a.body < phys.core.birth_body {
        crate::BoutKind::Growth
    } else {
        crate::BoutKind::Normal
    }
}

/// **The full event** (repair 2 item 3): an eating body whose stomach has reached
/// `full_tolerance · K` stops wanting food, and its bout is booked as a meal of its kind
/// with its duration. Called wherever food enters a stomach.
pub(crate) fn settle_full(fauna: &mut crate::live::Cx<'_>, i: usize) {
    let a = &fauna.animals[i];
    let Some(f) = a.founder else {
        return;
    };
    if !a.eating {
        return;
    }
    let gut = fauna.config.founder(f).gut;
    if a.stomach.organic() < gut.full_tolerance * gut.capacity(a.body) {
        return;
    }
    end_meal(fauna, i);
}

/// **A meal ends** ([`settle_full`]'s booking, also for a body full by its own rule, the
/// skewgaze's next head with no room, SKEWGAZE-FILL): the eating latch goes off and the bout is
/// booked as a meal of its kind with its duration.
pub(crate) fn end_meal(fauna: &mut crate::live::Cx<'_>, i: usize) {
    let Some(f) = fauna.animals[i].founder else {
        return;
    };
    let tick = fauna.tick;
    let a = &mut fauna.animals[i];
    a.eating = false;
    if let Some(b) = a.bout.take() {
        let k = b.kind.index();
        fauna.ledger_mut().meals_by_founder_kind[f.index()][k] += 1;
        fauna.ledger_mut().meal_ticks_by_founder_kind[f.index()][k] += tick.saturating_sub(b.start_tick);
    }
}

/// Raw food into a body's stomach, booked swallowed, then the full event.
pub(crate) fn swallow(fauna: &mut crate::live::Cx<'_>, i: usize, food: Food, t: Taken) {
    swallow_cured(fauna, i, food, t, false);
}

/// [`swallow`], for leaf bitten off a stand or field cell that was **cured** when `cured`
/// (THIRST-B: the water in what was swallowed is credited at the cured leaf's value,
/// [`crate::wild_thirst::credit_food`]; any other food ignores it).
pub(crate) fn swallow_cured(fauna: &mut crate::live::Cx<'_>, i: usize, food: Food, t: Taken, cured: bool) {
    // THIRST-B: the water in it, once, from the dry mass that entered the stomach.
    crate::wild_thirst::credit_food(fauna, i, food, t.organic, cured);
    let p = &mut fauna.animals[i].stomach.pools[food.index()];
    p.organic += t.organic;
    p.mineral += t.mineral;
    p.energy += t.energy;
    let pup = crate::pack::hound(&fauna.config, &fauna.animals[i]) && crate::social::dependent(&fauna.config, &fauna.animals[i]);
    let founder = fauna.animals[i].founder;
    let cadence = founder.map(|f| fauna.config.manifest(f).cadence_ticks());
    let l = fauna.ledger_mut();
    l.swallowed.organic += t.organic;
    l.swallowed.mineral += t.mineral;
    l.swallowed.energy += t.energy;
    if pup {
        l.pup_swallowed_organic += t.organic;
    }
    if let (Some(f), Some(cadence)) = (founder, cadence) {
        l.swallowed_by_founder[f.index()] += t.organic;
        if cured && food == Food::Foliage {
            l.cured_leaf_eaten_by_founder[f.index()] += t.organic;
        }
        // A bite covers its controller interval: the balance measures' eating ticks.
        l.eating_ticks_by_founder[f.index()] += cadence;
    }
    if let Some(f) = founder {
        // CENSUS-PLUS: by food (books only).
        fauna.census_books_mut().swallowed_by_founder_food[f.index()][food.index()] += t.organic;
    }
    settle_full(fauna, i);
}

/// **Colony P1 (CONTRACT): food from colony stock into body `i`'s stomach, bounded by its
/// room** — [`swallow`] of what fits: the stomach's capacity less what it holds now (the bound
/// [`gut_bite`] puts on a bite, without the mouth's rate or spill: the colonist is handed the
/// food). What it takes is `t` pro rata ([`take_from_pool`]), booked `swallowed` (by `swallow`)
/// and `swallowed_colony`, the colony's boundary inflow; the rest is `t` less it, left with
/// its owner. A body with no lineage, or a full stomach, takes nothing. Returns what it took.
pub(crate) fn swallow_bounded(fauna: &mut crate::live::Cx<'_>, i: usize, food: Food, t: Taken) -> Taken {
    let a = &fauna.animals[i];
    let Some(f) = a.founder else { return Taken::default() };
    let gut = fauna.config.founder(f).gut;
    let room = (gut.capacity(a.body) - a.stomach.organic()).max(0.0);
    let mut lot = t;
    let took = take_from_pool(&mut lot, room);
    if !(took.organic > 0.0) && !(took.mineral > 0.0) && !(took.energy > 0.0) {
        return Taken::default();
    }
    let l = fauna.ledger_mut();
    l.swallowed_colony.organic += took.organic;
    l.swallowed_colony.mineral += took.mineral;
    l.swallowed_colony.energy += took.energy;
    swallow(fauna, i, food, took);
    took
}

/// `organic` of raw food out of a pool, with its mineral and energy pro rata; the whole
/// pool when that is all of it, so no float dust is left.
pub(crate) fn take_from_pool(pool: &mut Taken, organic: f64) -> Taken {
    if !(organic > 0.0) || !(pool.organic > 0.0) {
        return Taken::default();
    }
    if organic >= pool.organic {
        return std::mem::take(pool);
    }
    let t = Taken {
        organic,
        mineral: pro_rata(pool.mineral, organic, pool.organic),
        energy: pro_rata(pool.energy, organic, pool.organic),
    };
    pool.organic -= t.organic;
    pool.mineral -= t.mineral;
    pool.energy -= t.energy;
    t
}

/// **The gut's bite** (repair 2 item 4): `b · body · period · effort` of raw food at the
/// mouth, diminished `E / (E + bite_half_stock)` by the stock `E` there, and never more
/// than reaches the stomach's room `K − S` after the share a sloppy feeder spills. Zero
/// unless the eating latch is on: a body that does not want food takes no bite, and a
/// full stomach stops the mouth.
pub(super) fn gut_bite(a: &Animal, phys: &crate::FounderPhysiology, food: Food, period_s: f64, effort: f64, stock: f64) -> f64 {
    if !a.eating || !(stock > 0.0) {
        return 0.0;
    }
    // A small body bites faster per unit of itself (the gut's mass exponent, D1b).
    let want = phys.gut.bite_per_body_s * phys.gut.throughput_factor(a.body, phys.core.body_max) * a.body * period_s * effort;
    if !(want > 0.0) {
        return 0.0;
    }
    let k = phys.bite_half_stock_for(food);
    let diminished = if k > 0.0 { want * (stock / (stock + k)) } else { want };
    let room = (phys.gut.capacity(a.body) - a.stomach.organic()).max(0.0);
    let reaches = (1.0 - phys.bite_spill_fraction.clamp(0.0, 1.0)).max(1e-12);
    diminished.min(room / reaches).max(0.0)
}

/// Step 2, after upkeep: **digestion** (repair 2 item 2, repair 3 item 1). Each food
/// class's pool empties at `S_c · dt / τ_c`, as far as the reserve has room for what it
/// yields: the assimilable classes' raw digestion is scaled down together so that their
/// effective, mineral-limited yields `y_eff` sum to at most `room = reserve cap −
/// reserve`. A class whose `y_eff` is zero (no mineral) **passes** at `S_c · dt / τ_c`
/// whatever the room: it places no reserve, so reserve room does not throttle it. Everything
/// digested or passed goes through the one assimilation rule ([`assimilate`]): the yield
/// into the reserve as far as its mineral funds it, the undigested share to egesta, the
/// unfunded share to fuel and its overflow respired; what is not digested stays in the stomach. No mineral is
/// invented.
pub(super) fn digest(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, threads: usize) {
    let config: &crate::FaunaConfig = &fauna.config;
    // ECS-S2: each body digests its own stomach; the ledger is booked in id order after, food
    // class by food class as the roster loop booked it.
    let digested = bodies.each_body(fauna, threads, |_, a, out: &mut Emit<'_, Digested>| {
        let Some(f) = a.founder else {
            return;
        };
        if a.stomach.is_empty() {
            return;
        }
        let phys = *config.founder(f);
        let sc = phys.core;
        let room = (sc.reserve_of(a.body) - a.reserve).max(0.0);
        // A small body digests faster per unit of itself (the gut's mass exponent, D1b).
        let speed = phys.gut.throughput_factor(a.body, sc.body_max);
        let mut raw = [0.0f64; Food::COUNT];
        let mut passing = [0.0f64; Food::COUNT];
        let mut yields = 0.0;
        // N-POOL: carbon the classes' own digestible N cannot fund, which the pool's N
        // already waiting can.
        let mut spare = 0.0;
        for food in Food::ALL {
            let p = a.stomach.pools[food.index()];
            if !(p.organic > 0.0) {
                continue;
            }
            let rate = speed * config.digestion_food_factor(f, a.body, food);
            if rate <= 0.0 {
                continue;
            }
            let tau = phys.gut.digestion_s[food.index()] / rate;
            let d = if tau > 0.0 { (p.organic * DT / tau).min(p.organic) } else { p.organic };
            let funded = if sc.n_tissue > 0.0 {
                phys.digestibility_for(food).clamp(0.0, 1.0) * p.mineral / (sc.n_tissue * p.organic)
            } else {
                f64::INFINITY
            };
            let y_eff = phys.yield_for(food).min(funded).max(0.0);
            if !(y_eff > 0.0) {
                passing[food.index()] = d;
                continue;
            }
            raw[food.index()] = d;
            yields += d * y_eff;
            spare += d * (phys.yield_for(food) - y_eff).max(0.0);
        }
        yields += spare.min(tissue_funded(a.n_pool, sc.n_tissue));
        let scale = if yields > room { room / yields } else { 1.0 };
        for food in Food::ALL {
            let d = raw[food.index()] * scale + passing[food.index()];
            if !(d > 0.0) {
                continue;
            }
            let t = take_from_pool(&mut a.stomach.pools[food.index()], d);
            let fuel_before = a.fuel;
            let (from_bite, assimilated) = assimilate_body(a, &sc, t, phys.yield_for(food), phys.digestibility_for(food));
            let placed = from_bite + a.fuel - fuel_before;
            a.founder_state.feedback.intake += placed;
            out.push(Digested { founder: f, taken: t, assimilated, placed, ashore: a.mobility.ashore });
        }
    });
    let mut fauna = bodies.apply(fauna);
    for (_, d) in digested {
        let k = d.founder.index();
        let l = fauna.ledger_mut();
        l.digested.organic += d.taken.organic;
        l.digested.mineral += d.taken.mineral;
        l.digested.energy += d.taken.energy;
        l.digested_by_founder[k] += d.taken.organic;
        book_assimilated(fauna.ledger_mut(), Some(d.founder), &d.assimilated);
        fauna.ledger_mut().assimilated_by_founder[k] += d.placed;
        if d.ashore {
            fauna.ledger_mut().ashore_assimilated += d.placed;
        }
    }
}

/// One food class digested in one body, for [`digest`]'s serial apply.
pub(super) struct Digested {
    founder: crate::Founder,
    taken: Taken,
    assimilated: Assimilated,
    placed: f64,
    ashore: bool,
}

pub(super) fn maintenance(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, threads: usize) {
    let config: &crate::FaunaConfig = &fauna.config;
    // ECS-S2: each body pays its own upkeep ([`respire_body`]); the respiration, its heat and
    // the lineage's spend are booked in id order after, as [`respire`] booked them.
    let paid = bodies.each_body(fauna, threads, |_, a, out: &mut Emit<'_, Upkept>| {
        // A founder body pays upkeep under its own physiology's rate.
        let sc = body::effective_config(config, a);
        let is_founder = a.founder.is_some();
        // Asleep it pays its lineage's sleep factor of it; so does a flyer sitting out the
        // rain on a perch (backlog §12, Wrysk 2026-10-08: "should basically be like
        // sleeping while it rains").
        let m = a.mobility;
        let rain_rest = m.rain_grounded && m.mode == crate::MobilityMode::Perched;
        // WALL-MATERIALS: asleep in a shelter, its cover saves its share of the sleep upkeep.
        let cover = if a.state == State::Asleep { (1.0 - a.founder_state.sleep_cover).clamp(0.0, 1.0) } else { 1.0 };
        let rest = match a.founder {
            Some(founder) if a.state == State::Asleep || rain_rest => config.founder(founder).sleep_upkeep * cover,
            _ => 1.0,
        };
        a.age_ticks = a.age_ticks.saturating_add(1);
        // LIFE-HISTORY: a gestating body pays its lineage's pregnancy upkeep factor.
        let pregnant = if a.reproduction.escrow.is_some() {
            sc.reproduction.gestation_upkeep_factor.max(0.0)
        } else {
            1.0
        };
        let pup = crate::pack::hound(config, a) && crate::social::dependent(config, a);
        let want = sc.maintenance_per_s * rest * pregnant * a.body * DT;
        let Some((taken, from_body)) = respire_body(config, a, want) else {
            return;
        };
        if is_founder && from_body > 0.0 {
            a.founder_state.feedback.structural_loss += from_body;
        }
        out.push(Upkept { taken, founder: a.founder, pup });
    });
    let mut fauna = bodies.apply(fauna);
    for (_, u) in paid {
        let paid = u.taken.organic;
        book_respired(fauna.ledger_mut(), paid, Respiration::Maintenance);
        fauna.ledger_mut().heat_out += u.taken.energy;
        if let Some(f) = u.founder {
            fauna.ledger_mut().upkeep_by_founder[f.index()] += paid;
        }
        if u.pup {
            fauna.ledger_mut().pup_upkeep_organic += paid;
        }
    }
}

/// One body's upkeep, for [`maintenance`]'s serial apply: what its respiration took, its
/// lineage, and whether it is a pup.
pub(super) struct Upkept {
    taken: Taken,
    founder: Option<crate::Founder>,
    pup: bool,
}

/// Step 2: **healing** (predation §2.4). A wound heals at [`crate::PredationConfig::wound_heal_per_s`],
/// each unit costing [`crate::PredationConfig::heal_cost`] (or its lineage's
/// [`crate::FounderPhysiology::heal_cost`]) × its body out of the **reserve** alone: a body
/// whose reserve cannot pay heals only as far as it can, and a starving one not at all.
/// CARE-COSTS: only the reserve above [`crate::PredationConfig::heal_reserve_floor`] × its cap
/// pays; at or under the floor the wound waits until the reserve rises past it.
///
/// **ECS-S1b's template port, in component mode** (design/fauna-ecs-plan-2026-10-19.md §2):
/// 1. enter component mode (`to_components`: the roster scattered into the bodies if it is
///    ahead);
/// 2. one pass over the bodies ([`Bodies::each_body`], `par_iter_mut` with `threads > 1`):
///    each body heals itself from its own state and the frozen config, and hands what the
///    shared ledger needs to the apply ([`Healed`]);
/// 3. the serial apply, in id order: the respiration, its heat and the lineage's healing
///    booked in the order the roster loop booked them, so the folds are today's to the bit.
///
/// ECS-S2: the stages around it run in component mode too (`begin`), so it costs no sync.
pub(super) fn heal(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, threads: usize) {
    let config: &crate::FaunaConfig = &fauna.config;
    let cfg = config.predation;
    let healed = bodies.each_body(fauna, threads, |_, a, out: &mut crate::ecs::Emit<'_, Healed>| {
        if !(a.wound > 0.0) || !(a.reserve > 0.0) || !(a.body > 0.0) {
            return;
        }
        // CARE-COSTS: the lineage's own cost, and the reserve above the healing floor. With
        // the floor 0 the available reserve is the reserve itself, so the old path is exact.
        let heal_cost = a.founder.and_then(|f| config.founder(f).heal_cost).unwrap_or(cfg.heal_cost);
        let floor = if cfg.heal_reserve_floor > 0.0 {
            cfg.heal_reserve_floor * crate::body::effective_config(config, a).reserve_of(a.body)
        } else {
            0.0
        };
        let available = a.reserve - floor;
        if !(available > 0.0) {
            return;
        }
        let unit = heal_cost * a.body;
        let mut healed = a.wound.min(cfg.wound_heal_per_s * DT);
        if unit > 0.0 && healed * unit > available {
            healed = available / unit;
        }
        if !(healed > 0.0) {
            return;
        }
        let paid = respire_body(config, a, healed * unit);
        if paid.is_none() && unit > 0.0 {
            return;
        }
        a.wound = (a.wound - healed).max(0.0);
        out.push(Healed { paid, healed, founder: a.founder });
    });
    let mut fauna = bodies.apply(fauna);
    for (_, h) in healed {
        if let Some((out, _)) = h.paid {
            book_respired(fauna.ledger_mut(), out.organic, Respiration::Heal);
            fauna.ledger_mut().heat_out += out.energy;
        }
        if let Some(f) = h.founder {
            fauna.ledger_mut().healed_by_founder[f.index()] += h.healed;
        }
    }
}

/// One body's healing, for [`heal`]'s serial apply: what its respiration paid (none when the
/// cost was nothing), how much wound it healed, and its lineage.
pub(super) struct Healed {
    paid: Option<(Taken, f64)>,
    healed: f64,
    founder: Option<crate::Founder>,
}

/// Step 2: a **dormant egg's upkeep** (predation §2.13): [`crate::PredationConfig::egg_upkeep_per_s`] of
/// its own organic matter, respired with the energy at its own density; its mineral stays
/// in the egg.
pub(super) fn egg_upkeep(fauna: &mut crate::live::Apply<'_>) {
    let upkeep = fauna.config.predation.egg_upkeep_per_s;
    for k in 0..fauna.clutches.len() {
        let c = &mut fauna.clutches[k];
        if c.dormancy.is_none() || !(c.organic > 0.0) {
            continue;
        }
        let paid = (upkeep * c.organic * DT).min(c.organic);
        let heat = pro_rata(c.energy, paid, c.organic);
        c.organic -= paid;
        c.energy -= heat;
        book_respired(fauna.ledger_mut(), paid, Respiration::Maintenance);
        fauna.ledger_mut().heat_out += heat;
    }
}

/// Step 2, second half: **growth on plant time**. New structure is
/// paid out of the reserve — a relabelling inside the body, so mineral and energy stay
/// where they are and no ledger moves — at `growth_max_per_s · DT · clamp((fullness − floor) / (1 − floor), 0, 1)`,
/// where `fullness` is reserve / capacity and `floor` is `growth_reserve_floor` for a
/// young body ([`SpeciesConfig::holds_growth_floor`], the bodies [`hunger`] holds it for)
/// and zero for any other. Growth preserves both brood and the reserve floor, including
/// the capacity added by the new structure.
///
/// So however much a juvenile eats it cannot outgrow the cap, and one short of food slows
/// its growth instead of spending the reserve it lives on. Intake never builds structure
/// directly any more: it goes to the reserve ([`assimilate`]), and this is the only way
/// in to the body.
pub(super) fn grow(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, threads: usize) -> Vec<u64> {
    let config: &crate::FaunaConfig = &fauna.config;
    // ECS-S2: each body builds its own structure; the lineage readouts and the matured ids
    // are booked in id order after.
    let grown = bodies.each_body(fauna, threads, |_, a, out: &mut Emit<'_, Grown>| {
        let sc = body::effective_config(config, a);
        // The brood is at most the reserve; structure is built only above it (D1b).
        a.reproduction.brood = a.reproduction.brood_held(a.reserve);
        let free = a.reserve - a.reproduction.brood;
        let room = (sc.body_max - a.body).max(0.0);
        if !(room > 0.0) || !(free > 0.0) {
            return;
        }
        let cap = sc.reserve_of(a.body);
        let fullness = if cap > 0.0 {
            (a.reserve / cap).min(1.0)
        } else {
            1.0
        };
        // Only a young body holds the buffer (BW-STARVE-FIX: an adult that shrank by
        // starving regrows from any reserve, as `hunger` already read it).
        let floor = if sc.holds_growth_floor(a.body) { sc.growth_reserve_floor } else { 0.0 };
        let rate = if floor < 1.0 {
            ((fullness - floor) / (1.0 - floor)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        // New structure also raises reserve capacity. Holding the floor at the final
        // body size requires reserve - built >= floor * reserve_cap * (body + built).
        // The brood and floor overlap: neither may be spent, but they are not summed.
        let above_floor = ((a.reserve - floor * cap) / (1.0 + floor * sc.reserve_cap)).max(0.0);
        // The organism budget's build out of a held reserve, at par: a body's structure
        // costs no construction respiration and its mineral is already in it.
        let before = a.body;
        a.body += build_from(
            &mut a.reserve,
            (sc.growth_max_per_s * DT * rate)
                .min(room)
                .min(free)
                .min(above_floor),
            1.0,
        );
        // The measured maturation: the tick it grows through its breeding size.
        if let Some(founder) = a.founder {
            out.push(Grown {
                founder,
                grew: a.body - before,
                matured: before < sc.birth_body && a.body >= sc.birth_body,
                age_ticks: a.age_ticks,
            });
        }
    });
    let mut matured = Vec::new();
    let mut fauna = bodies.apply(fauna);
    for (id, g) in grown {
        let k = g.founder.index();
        fauna.ledger_mut().growth_by_founder[k] += g.grew;
        if g.matured {
            matured.push(id);
            fauna.ledger_mut().matured_by_founder[k] += 1;
            fauna.ledger_mut().maturation_ticks_by_founder[k] += g.age_ticks;
        }
    }
    matured
}

/// One body's growth, for [`grow`]'s serial apply.
pub(super) struct Grown {
    founder: crate::Founder,
    grew: f64,
    matured: bool,
    age_ticks: u64,
}

/// Only this tick's transition candidates can leave. A candidate leaves when its group's
/// **established** members plus itself exceed `group_max`:
/// - BONDS stage 1 (decision 2): a pack lineage's body never leaves the world this way;
/// - a herding lineage's group is its herd ([`crate::herd_labels`]: chains within
///   `herding.comfort_m`, x wrapping), whatever `herding.young_only`; established is every
///   adult.
///
/// Candidates still to be judged are not established yet; one that stays counts for the
/// candidates after it, so the order of a tick's arrivals cannot overfill a group.
pub(super) fn disperse(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    candidates: &[u64],
    at: crate::DispersalAt,
) {
    let ring = view.config.wrap_m();
    for (k, &id) in candidates.iter().enumerate() {
        let pending = &candidates[k + 1..];
        let Some(i) = fauna.animals.iter().position(|a| a.id == id) else {
            continue;
        };
        let a = &fauna.animals[i].clone();
        let Some(f) = a.founder else { continue };
        let phys = fauna.config.founder(f);
        let d = phys.dispersal;
        if !d.enabled || d.at != at {
            continue;
        }
        // BONDS stage 1 (decision 2): nothing removes a hound; a grown young stays, and may
        // leave by hunger ranging and pairing, never out of the world.
        if crate::pack::hound(&fauna.config, a) {
            continue;
        }
        let established = {
            // LS-DEFEND (§11.6): a herding lineage's group is its herd whether the pull is for
            // the young only or for all ages (`herding.young_only` no longer gates it).
            if at != crate::DispersalAt::Adult || phys.herding.comfort_m <= 0.0 {
                continue;
            }
            let lineage: Vec<&Animal> =
                fauna.animals.iter().filter(|o| o.founder == Some(f)).collect();
            let herd = crate::herd_labels(&lineage, phys.herding.comfort_m, ring);
            let Some(me) = lineage.iter().position(|o| o.id == id) else { continue };
            lineage
                .iter()
                .zip(&herd)
                .filter(|(o, h)| {
                    **h == herd[me]
                        && o.id != id
                        && !pending.contains(&o.id)
                        && o.body >= phys.core.birth_body
                })
                .count()
        };
        let count = established + 1;
        if count <= d.group_max as usize {
            continue;
        }
        // Deposit first: if the parcel is refused, keep the animal and all its matter.
        // Unlike book_deposit's other callers, this path must never fall back to export.
        let parcel = Taken {
            organic: a.stored_organic(),
            mineral: a.stored_mineral(),
            energy: a.stored_energy(),
        };
        if !flora.deposit_recycled(
            a.site,
            cubarium_voxel_flora::Deposit {
                kind: DepositKind::Litter,
                organic: parcel.organic,
                mineral: parcel.mineral,
                energy: parcel.energy,
            },
        ) {
            continue;
        }
        fauna.ledger_mut().deposited_organic_out += parcel.organic;
        fauna.ledger_mut().deposited_mineral_out += parcel.mineral;
        fauna.ledger_mut().deposited_energy_out += parcel.energy;
        let fed = a.stomach.total();
        fauna.ledger_mut().stomach_out.organic += fed.organic;
        fauna.ledger_mut().stomach_out.mineral += fed.mineral;
        fauna.ledger_mut().stomach_out.energy += fed.energy;
        fauna.ledger_mut().dispersed_by_founder[f.index()] += 1;
        let a = fauna.animals.remove(i);
        fauna.controllers.take(a.id);
        fauna.side.trapped.remove(&a.id);
        fauna.side.drop_plans.remove(&a.id);
        fauna.side.wading.remove(&a.id);
        fauna.side.flushes.remove(&a.id);
        fauna.free_riders(&a, Some(view));
    }
}

/// **Hunger**: how far the reserve is short of its cap `reserve_cap · body`, from 0 (full)
/// to 1 (empty). A newborn's paid endowment above the cap reads as sated.
///
/// What a body holds back does not sate: the brood (D1b), and for a young body (under
/// `birth_body`) the growth buffer, `growth_reserve_floor · cap`, which [`grow`] never
/// spends (YOUNG-GROWTH, 2026-10-27). The two overlap as they do in [`grow`]. Without
/// this, a young at its buffer read half sated: it slept through every off-phase hour
/// and waited for an empty stomach before eating again, where the same young under the
/// old rule (reserve spent to near zero) fed round the clock.
pub(crate) fn hunger(a: &Animal, sc: &SpeciesConfig) -> f64 {
    let cap = sc.reserve_of(a.body);
    if !(cap > 0.0) {
        return 0.0;
    }
    let mut held = a.reproduction.brood_held(a.reserve);
    if sc.holds_growth_floor(a.body) {
        held = held.max(sc.growth_reserve_floor.clamp(0.0, 1.0) * cap);
    }
    let fed = a.reserve - held.min(a.reserve);
    (1.0 - fed / cap).clamp(0.0, 1.0)
}

/// Step 2, after digestion: **the absorbed-N pool** (N-POOL). Each body's pool first builds
/// with its fuel where the reserve has room ([`pair_pool_with_fuel`]), then decays at
/// [`SpeciesConfig::n_pool_half_life_s`] and is held to [`SpeciesConfig::n_pool_cap`] ×
/// `n_tissue` × body; the decayed and overflowing N (deaminated: its N leaves as urea) goes
/// to the gut and out with the next void as dung. Mineral only moves.
///
/// BELLWING-PIGMENT: the same pass fades each body's nectar pigment by its lineage's
/// half-life ([`crate::pigment::fade`]), its own write, so the fade costs no pass of its own.
pub(super) fn n_pool_step(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, threads: usize) {
    let config: &crate::FaunaConfig = &fauna.config;
    let pigment_kept: [f32; crate::Founder::COUNT] =
        crate::Founder::ALL.map(|f| crate::pigment::kept(config.founder(f).pigment.half_life_s, DT));
    // ECS-S2: each body's own pool; the N-POOL readouts are booked in id order after.
    let built = bodies.each_body(fauna, threads, |_, a, out: &mut Emit<'_, (Option<crate::Founder>, f64)>| {
        if let Some(f) = a.founder {
            crate::pigment::fade(&mut a.pigment, pigment_kept[f.index()]);
        }
        if !(a.n_pool > 0.0) {
            return;
        }
        let sc = body::effective_config(config, a);
        let tissue_n = a.mineral;
        pair_pool_with_fuel(a, &sc);
        let built = a.mineral - tissue_n;
        let kept = if sc.n_pool_half_life_s > 0.0 {
            0.5f64.powf(DT / sc.n_pool_half_life_s)
        } else {
            0.0
        };
        let cap = (sc.n_pool_cap * sc.n_tissue * a.body).max(0.0);
        let after = (a.n_pool * kept).min(cap).max(0.0);
        let lost = a.n_pool - after;
        a.n_pool = after;
        a.gut.mineral += lost;
        out.push((a.founder, built));
    });
    let mut fauna = bodies.apply(fauna);
    for (_, (founder, built)) in built {
        book_assimilated_n(fauna.ledger_mut(), founder, 0.0, built);
    }
}

#[cfg(test)]
mod growth_tests;

#[cfg(test)]
mod young_maturation_tests;
