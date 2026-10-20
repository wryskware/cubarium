//! Step 2, maintenance: upkeep, riders, the gut and digestion, healing, eggs, growth and dispersal, the circadian state.

use super::*;

/// Step 2: the upkeep, out of fuel, reserve and then body.
///
/// Respiration is one helper shared with the motor budget: organic matter from the
/// fuel, then reserve and body, each stock's energy leaving at its own density.
/// Only tissue sheds mineral to the gut. It returns what was paid and how much
/// of it came out of the body — the body's share is the structural loss a founder's
/// `Self` channel reports, and it is internal tissue loss, not a fictitious injury
/// model.
pub(super) fn respire(fauna: &mut FaunaCore, i: usize, want: f64, kind: Respiration) -> (f64, f64) {
    let Some((out, from_body)) = respire_body(&fauna.config, &mut fauna.animals[i], want) else {
        return (0.0, 0.0);
    };
    let paid = out.organic;
    let founder = fauna.animals[i].founder;
    book_respired(fauna, paid, kind);
    fauna.ledger.heat_out += out.energy;
    // The balance measures' spend by lineage (counters only).
    if let Some(f) = founder {
        match kind {
            Respiration::Maintenance => fauna.ledger.upkeep_by_founder[f.index()] += paid,
            Respiration::Motor | Respiration::Hunt => fauna.ledger.motor_by_founder[f.index()] += paid,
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
/// structure tissue that left, and the structure's share of that tissue. A receiver that
/// books the parts into different stocks (a rider's fuel and reserve) takes each as it
/// left, so no part is a difference of two rounded totals and none can come out negative.
pub(super) fn withdraw_parts(a: &mut Animal, want: f64) -> (Taken, Taken, f64) {
    if !(want > 0.0) {
        return (Taken::default(), Taken::default(), 0.0);
    }
    let fuel = take_fuel(a, want);
    let before = a.body + a.reserve;
    // The organism budget's upkeep with no income at this point of the tick: the reserve
    // first, and what it cannot pay is the body's dieback, respired out of the structure.
    let up = Budget::default().upkeep(&mut a.reserve, (want - fuel.organic).max(0.0));
    let from_body = up.unpaid.min(a.body);
    let paid = up.from_reserve + from_body;
    if !(paid > 0.0) {
        return (fuel, Taken::default(), 0.0);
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
        fuel,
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
pub(crate) fn cap_fuel(fauna: &mut FaunaCore, i: usize) {
    let cap =
        body::effective_config(&fauna.config, &fauna.animals[i]).fuel_cap * fauna.animals[i].body;
    let excess = (fauna.animals[i].fuel - cap).max(0.0);
    if excess > 0.0 {
        let out = take_fuel(&mut fauna.animals[i], excess);
        book_respired(fauna, out.organic, Respiration::Digestion);
        fauna.ledger.heat_out += out.energy;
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
/// its host by [`withdraw`]'s pro-rata rule, into its own reserve, mineral and energy, never
/// more than the host bears (`parasite_host_bear_per_day` × the host's body; one that wants
/// more drops off this tick, [`drop_off_grown`]). A transfer inside this layer, so no
/// boundary flow moves; the host's structural share is its `Self` channel's loss, as an
/// upkeep's is. Nothing protects the host: one drained below `body_min` starves as any other.
pub(super) fn drain_riders(fauna: &mut FaunaCore) {
    let day = fauna.config.life.ecological_day_s;
    if !(day > 0.0) || !(fauna.config.parasite_take_body_per_day > 0.0) {
        return;
    }
    let bear_per_s = fauna.config.parasite_host_bear_per_day / day;
    for r in 0..fauna.animals.len() {
        let Some(hold) = fauna.animals[r].attached else {
            continue;
        };
        let Ok(h) = fauna.animals.binary_search_by_key(&hold.host, |a| a.id) else {
            continue;
        };
        let rate = crate::rider_take_per_s(&fauna.config, fauna.animals[r].body)
            .min(bear_per_s * fauna.animals[h].body);
        let want = rate * DT;
        let host = &mut fauna.animals[h];
        // RESERVE-DUST: the fuel and the tissue are taken as the host gave them. The
        // reserve's share used to be `taken − (fuel before − fuel after)`, a difference of
        // rounded totals: on a host holding far more fuel than the take, each tick's share
        // was a hair off zero, the same way every tick, and a rider whose reserve its
        // growth had spent to zero drifted below it.
        let (fuel, tissue, from_body) = withdraw_parts(host, want);
        let (fuel_taken, fuel_energy) = (fuel.organic, fuel.energy);
        if host.founder.is_some() && from_body > 0.0 {
            host.founder_state.feedback.structural_loss += from_body;
        }
        let taken_organic = fuel_taken + tissue.organic;
        fauna.ledger.parasite_taken_organic += taken_organic;
        if let Some(f) = fauna.animals[h].founder {
            fauna.ledger.rider_take_lost_by_founder[f.index()] += taken_organic;
        }
        let fuel_cap = body::effective_config(&fauna.config, &fauna.animals[r]).fuel_cap;
        let rider = &mut fauna.animals[r];
        let fuel_kept = fuel_taken.min((fuel_cap * rider.body - rider.fuel).max(0.0));
        let kept_energy = pro_rata(fuel_energy, fuel_kept, fuel_taken);
        rider.fuel += fuel_kept;
        rider.fuel_energy += kept_energy;
        rider.reserve += tissue.organic;
        rider.mineral += tissue.mineral;
        rider.energy += tissue.energy;
        book_respired(fauna, fuel_taken - fuel_kept, Respiration::Digestion);
        fauna.ledger.heat_out += fuel_energy - kept_energy;
    }
}

/// Step 2, after growth: **a rider drops off** (§4) where its host stands, a free juvenile
/// from here on, when it reaches its detach size — `parasite_detach_body_fraction` × its
/// lineage's `body_max` — or (LANTERNJAW-LIFE, Wrysk 2026-10-10: "they should drop off when
/// theyre too big") when it has **outgrown its host**: its host no longer bears its take
/// ([`crate::host_bears`]), whatever its size. One that outgrew its host below its detach
/// size then looks for a host that bears it (LJ-HOSTSWITCH, [`seek_hosts`]) while
/// `parasite_switch` is on.
pub(super) fn drop_off_grown(fauna: &mut FaunaCore, view: &VoxelView<'_>) {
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
        fauna.ledger.rider_dropoffs += 1;
        if rider < line && fauna.config.parasite_switch {
            fauna.host_quests.insert(fauna.animals[r].id, fauna.tick + give_up);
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
/// host farther off is its heuristic's ([`host_seek`]).
pub(super) fn seek_hosts(fauna: &mut FaunaCore, view: &VoxelView<'_>) {
    if fauna.host_quests.is_empty() {
        return;
    }
    let tick = fauna.tick;
    let ring = f64::from(view.config.width) * view.config.voxel_m;
    let fraction = fauna.config.parasite_detach_body_fraction;
    let quests: Vec<(u64, u64)> = fauna.host_quests.iter().map(|(&id, &until)| (id, until)).collect();
    for (id, until) in quests {
        let Ok(r) = fauna.animals.binary_search_by_key(&id, |a| a.id) else {
            // Gone (eaten, starved): nothing to tally.
            fauna.host_quests.remove(&id);
            continue;
        };
        let a = fauna.animals[r];
        let Some(lineage) = a.founder else {
            fauna.host_quests.remove(&id);
            continue;
        };
        if a.attached.is_some() {
            fauna.host_quests.remove(&id);
            continue;
        }
        if a.body >= fraction * body::effective_config(&fauna.config, &a).body_max {
            fauna.host_quests.remove(&id);
            fauna.host_switch.grew += 1;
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
            fauna.drop_plans.remove(&id);
            fauna.wading.remove(&id);
            fauna.trapped.remove(&id);
            fauna.host_quests.remove(&id);
            fauna.host_switch.made += 1;
            if let Some(f) = host.founder {
                fauna.host_switch.by_host[f.index()] += 1;
            }
            continue;
        }
        if tick >= until {
            fauna.host_quests.remove(&id);
            fauna.host_switch.gave_up += 1;
        }
    }
}

/// The write side's **host seek** (LJ-HOSTSWITCH): an outgrown rider looking for a new host,
/// over its own heuristic, walks straight at the nearest host that bears it within
/// `parasite_switch_radius_m` ([`bearing_host`]); `None` when it is not looking or none is
/// in reach, and its heuristic goes on (a lanternjaw is fast: it runs a host down rather
/// than waiting for one to pass, and hunts meanwhile when none is near).
pub(super) fn host_seek(fauna: &FaunaCore, i: usize, view: &VoxelView<'_>) -> Option<Actions> {
    let a = &fauna.animals[i];
    if a.attached.is_some() || !fauna.host_quests.contains_key(&a.id) {
        return None;
    }
    let lineage = a.founder?;
    let ring = f64::from(view.config.width) * view.config.voxel_m;
    let host = bearing_host(fauna, &[], lineage, a.body, (a.pose.x, a.pose.z), fauna.config.parasite_switch_radius_m, ring)?;
    let (dx, dz) = crate::pose::wrapped_delta(a.pose.x, a.pose.z, host.pose.x, host.pose.z, ring);
    Some(glider::walk_toward(a, dx, dz, 0.0))
}

/// After the act: **every rider is carried** to its host's place (§2) — the host's face,
/// and the host's pose as its anchor on the host's back — so a rider crosses a seam, a
/// ledge or a wall exactly as its host did.
pub(super) fn carry_riders(fauna: &mut FaunaCore) {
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

/// One respiration on the boundary: the total and its one split, the same addend at the
/// same point, so the three splits sum to the total to the bit.
pub(super) fn book_respired(fauna: &mut FaunaCore, paid: f64, kind: Respiration) {
    fauna.ledger.respired_out += paid;
    match kind {
        Respiration::Maintenance => fauna.ledger.respired_maintenance_out += paid,
        Respiration::Motor => fauna.ledger.respired_motor_out += paid,
        Respiration::Digestion => fauna.ledger.respired_digestion_out += paid,
        Respiration::Gestation => fauna.ledger.respired_gestation_out += paid,
        Respiration::Hunt => fauna.ledger.respired_hunt_out += paid,
        Respiration::Heal => fauna.ledger.respired_heal_out += paid,
        Respiration::Provision => {}
    }
}

/// The provisioning loss (roster R3, [`crate::pack`]): `organic` respired and `energy`
/// out as heat.
pub(crate) fn book_provision_loss(fauna: &mut FaunaCore, organic: f64, energy: f64) {
    if organic > 0.0 {
        book_respired(fauna, organic, Respiration::Provision);
    }
    fauna.ledger.heat_out += energy;
}

/// Step 2, last: every animal whose age is a multiple of [`crate::LifeConfig::gut_void_s`]
/// (30 s) empties its gut
/// onto its own face as litter. Birth ticks stagger the voids; a gut holding only mineral
/// goes straight to the soluble pool (the flora layer's zero-organic deposit rule).
pub(super) fn void_guts(fauna: &mut FaunaCore, flora: &mut Flora) {
    let period = cubarium_voxel::ticks_at_least_one(fauna.config.life.gut_void_s);
    for i in 0..fauna.animals.len() {
        let a = &mut fauna.animals[i];
        if a.age_ticks % period != 0 {
            continue;
        }
        let dung = std::mem::take(&mut a.gut);
        let site = a.site;
        fauna.book_deposit(flora, site, DepositKind::Litter, dung);
    }
}

/// **Rain grounds flyers** (backlog §12, Wrysk 2026-10-08: "rain should ground
/// bellwings"): each flying lineage's latch ([`Mobility::rain_grounded`]) goes on at the
/// world's rain rate (`rain`, m/s; the weather's one rate, what the plants read too) at or
/// over its [`crate::Flight::rain_ground_m_per_s`], and off once the rain is under that
/// less [`crate::Flight::rain_ground_hysteresis_m_per_s`] or has stopped.
pub(super) fn rain_latch(fauna: &mut FaunaCore, rain: f64) {
    for k in 0..fauna.animals.len() {
        let Some(founder) = fauna.animals[k].founder else {
            continue;
        };
        let Some(flight) = fauna.config.founder(founder).flight else {
            continue;
        };
        let m = &mut fauna.animals[k].mobility;
        m.rain_grounded = rain > 0.0
            && if m.rain_grounded {
                rain >= flight.rain_ground_m_per_s - flight.rain_ground_hysteresis_m_per_s
            } else {
                rain >= flight.rain_ground_m_per_s
            };
    }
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
pub(super) fn circadian(fauna: &mut FaunaCore, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, clock_on: bool, daylight: f64) {
    let downpour = view.weather.mode == cubarium_voxel::weather::RainMode::Downpour;
    let life = fauna.config.life;
    let v = view.config.voxel_m;
    let tick = fauna.tick;
    // RHYTHMS-CADENCE: the tick on the day's 24-hour clock, and the running bodies a sleeper
    // may hear (none to read while nobody sleeps).
    let hours = crate::rhythm::hours_per_tick(&view.config.day);
    let seed = view.config.seed;
    let loud = if fauna.animals.iter().any(|a| a.state == State::Asleep) {
        crate::rhythm::loud_bodies(fauna)
    } else {
        Vec::new()
    };
    let alert_ticks = u32::try_from(cubarium_voxel::ticks_at_least_one(fauna.config.predation.alert_s)).unwrap_or(u32::MAX);
    // The packs raising pups: an adult's bout there is a provisioning one.
    let mut nurseries: Vec<u64> = fauna
        .animals
        .iter()
        .filter_map(|a| a.pack.filter(|m| m.pup).map(|m| m.pack))
        .collect();
    nurseries.sort_unstable();
    nurseries.dedup();
    // BRAIN-REST: the saved asks and bouts of bodies gone from the world.
    if tick % 64 == 0 && !(fauna.rest_asks.is_empty() && fauna.brain_bouts.is_empty()) {
        let alive: rustc_hash::FxHashSet<u64> = fauna.animals.iter().map(|a| a.id).collect();
        fauna.rest_asks.retain(|id, _| alive.contains(id));
        fauna.brain_bouts.retain(|id, _| alive.contains(id));
    }
    for i in 0..fauna.animals.len() {
        let Some(founder) = fauna.animals[i].founder else {
            continue;
        };
        let phys = *fauna.config.founder(founder);
        let leaning = clock_on && phys.active == crate::Activity::Leaning;
        let shade = leaning && phys.rhythm.shade_is_night;
        // A dark-active body reads the light at its own face (§3.1B): the face's
        // terrain sky, cached per face. So does a leaning that takes shade for night.
        let sky = if clock_on && (phys.active.reads_face_light() || shade) {
            let a = &fauna.animals[i];
            match a.pose.column(v, view.config.depth) {
                Some((cx, cz)) => {
                    let wx = cx.rem_euclid(i64::from(view.config.width));
                    let y = a.sense_layer(v);
                    fauna.face_sky(view, wx, y, cz)
                }
                None => 1.0,
            }
        } else {
            1.0
        };
        // RHYTHMS-CADENCE: a leaning's rest bouts, drawn from its chance now.
        let dark_face = sky.clamp(0.0, 1.0) * daylight < life.day_line;
        {
            let a = &mut fauna.animals[i];
            if leaning {
                // TEMPERAMENT: a restless body's bouts are shorter.
                let rhythm = crate::temperament::Dials::of(&fauna.config, a).rhythm(&phys.rhythm);
                let p = rhythm.chance(fauna.horizon, dark_face);
                let left = crate::rhythm::advance(&rhythm, a.rest_ticks, p, hours, seed, a.id, tick);
                if a.rest_ticks == 0 && left > 0 {
                    fauna.ledger.rest_bouts_by_founder[founder.index()] += 1;
                }
                a.rest_ticks = left;
            } else {
                a.rest_ticks = 0;
            }
        }
        // CALLS-REST: the one wake rule (`rhythm::wakes`): a footfall it hears (a run, or a
        // rush where its lineage hears one), a heeded call, or in light rest a pressing threat.
        // It stays up for `alert_s`.
        if fauna.animals[i].state == State::Asleep {
            if let Some(why) = crate::rhythm::wakes(fauna, view, i, &loud) {
                fauna.animals[i].alert_ticks = fauna.animals[i].alert_ticks.max(alert_ticks);
                let k = founder.index();
                match why {
                    crate::rhythm::Wake::Footfall => fauna.ledger.alarm_wakes_by_founder[k] += 1,
                    crate::rhythm::Wake::Call => fauna.ledger.call_wakes_by_founder[k] += 1,
                    crate::rhythm::Wake::Sight => fauna.ledger.sight_wakes_by_founder[k] += 1,
                }
            }
        }
        let a = &fauna.animals[i];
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
                phys.active.awake_in(clock_on, daylight, sky, fauna.night, phys.active_window, &life)
            };
        let dark_awake = on_phase
            && clock_on
            && daylight >= life.day_line
            && (phys.active.reads_face_light() || (shade && dark_face));
        let free = a.alert_ticks == 0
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
        let rest = if free && !on_phase && !emergency {
            Some(Rest::Sleep)
        } else {
            None
        };
        // R3: a pack adult under its pack heuristic rests and sleeps at its den; away from
        // it, it stays awake while a reachable trip fits its reserve budget.
        // ROOSTS (backlog §12): a glider under its own heuristic, about to fall asleep on a
        // perch, stays up while a better roost (a vaulttree crown, a vine-climbed ledge top)
        // is in reach of its budget and reserve — den rest's rule. One already asleep stays.
        // CONTRACTS: rest through the action interface. A heuristic's rest decisions are its
        // requests to stay up (the walk home, the better roost), unchanged; a brain's request
        // to rest is granted when the body is free and not in an emergency. The rhythm stays
        // the backstop.
        if rest.is_none() {
            // CALLS-REST step 5: a bed search lasts one rest onset.
            fauna.animals[i].doze.bed_until = 0;
        }
        let ask = match rest {
            Some(_) => heuristic_rest_ask(fauna, i, view, fv, downpour),
            None => fauna.rest_asks.get(&fauna.animals[i].id).copied().unwrap_or_default(),
        };
        fauna.animals[i].intent.executed.rest = ask;
        // BRAIN-REST: a granted brain rest lasts one bout (`rest.brain_bout_s` from its first
        // granted tick), then the ask clears and the body is awake for its brain's next
        // sample; not inside a deep bout. Any other outcome (the rhythm's sleep, a wake, an
        // emergency, no ask) ends the bout record.
        let id = fauna.animals[i].id;
        let rest = match (rest, ask) {
            (Some(_), crate::RestAsk::Stay) => {
                fauna.brain_bouts.remove(&id);
                None
            }
            (Some(r), _) => {
                fauna.brain_bouts.remove(&id);
                Some(r)
            }
            (None, crate::RestAsk::Rest) if free && !emergency => {
                let bout = phys.rest.brain_bout_s;
                if bout.is_finite() && bout > 0.0 {
                    let until = *fauna
                        .brain_bouts
                        .entry(id)
                        .or_insert_with(|| tick + cubarium_voxel::ticks_at_least_one(bout));
                    if tick >= until && !crate::sleep::deep_asleep(&fauna.animals[i]) {
                        fauna.brain_bouts.remove(&id);
                        fauna.rest_asks.remove(&id);
                        fauna.animals[i].intent.executed.rest = crate::RestAsk::Default;
                        fauna.animals[i].homing_ticks = 0;
                        None
                    } else {
                        Some(Rest::Sleep)
                    }
                } else {
                    Some(Rest::Sleep)
                }
            }
            (None, _) => {
                fauna.brain_bouts.remove(&id);
                fauna.animals[i].homing_ticks = 0;
                None
            }
        };
        let a = &mut fauna.animals[i];
        a.alert_ticks = a.alert_ticks.saturating_sub(1);
        let was_asleep = a.state == State::Asleep;
        if emergency && !a.emergency && was_asleep {
            fauna.ledger.emergency_wakes_by_founder[founder.index()] += 1;
        }
        a.emergency = emergency;
        match rest {
            Some(reason) => {
                if a.state != State::Asleep {
                    a.state = State::Asleep;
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
            fauna.ledger.sleep_flips_by_founder[founder.index()] += 1;
        }
        if dark_awake && a.state != State::Asleep {
            fauna.ledger.dark_awake_ticks_by_founder[founder.index()] += 1;
        }
        // The eating latch goes on (rule 7: on-phase, or in an emergency; awake; not
        // riding a host).
        let nursing = a
            .pack
            .is_some_and(|m| !m.pup && nurseries.binary_search(&m.pack).is_ok());
        let kind = bout_kind_now(a, &phys, nursing);
        if !a.eating
            && a.state != State::Asleep
            && (on_phase || emergency)
            && a.attached.is_none()
            && a.stomach.organic() <= phys.gut.s_start(hungry) * phys.gut.capacity(a.body)
        {
            a.eating = true;
            a.bout = Some(crate::Bout {
                start_tick: tick,
                kind,
            });
        }
        if let Some(b) = a.bout.as_mut() {
            b.kind = b.kind.max(kind);
        }
        // CALLS-REST: the body's light-or-deep choice inside its rest ([`crate::sleep`]).
        let began = crate::sleep::step(fauna, i, founder, was_asleep, seed);
        let a = &fauna.animals[i];
        let k = founder.index();
        if a.state == State::Asleep {
            if a.doze.light {
                fauna.ledger.light_rest_ticks_by_founder[k] += 1;
            } else {
                fauna.ledger.deep_sleep_ticks_by_founder[k] += 1;
            }
        }
        if began {
            fauna.ledger.deep_bouts_by_founder[k] += 1;
        }
    }
}

/// **A heuristic's rest request** when its rhythm would put it to rest (CONTRACTS): stay up
/// while a pack adult must walk home to its den, or a glider under its own heuristic has a
/// better roost in reach (unless in a downpour or already asleep); else no request.
pub(super) fn heuristic_rest_ask(fauna: &mut FaunaCore, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, downpour: bool) -> crate::RestAsk {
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
pub(crate) fn off_phase(fauna: &FaunaCore, i: usize, clock_on: bool, daylight: f64) -> bool {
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
pub(crate) fn settle_full(fauna: &mut FaunaCore, i: usize) {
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
    let tick = fauna.tick;
    let a = &mut fauna.animals[i];
    a.eating = false;
    if let Some(b) = a.bout.take() {
        let k = b.kind.index();
        fauna.ledger.meals_by_founder_kind[f.index()][k] += 1;
        fauna.ledger.meal_ticks_by_founder_kind[f.index()][k] += tick.saturating_sub(b.start_tick);
    }
}

/// Raw food into a body's stomach, booked swallowed, then the full event.
pub(crate) fn swallow(fauna: &mut FaunaCore, i: usize, food: Food, t: Taken) {
    let p = &mut fauna.animals[i].stomach.pools[food.index()];
    p.organic += t.organic;
    p.mineral += t.mineral;
    p.energy += t.energy;
    let l = &mut fauna.ledger;
    l.swallowed.organic += t.organic;
    l.swallowed.mineral += t.mineral;
    l.swallowed.energy += t.energy;
    if fauna.animals[i].pack.is_some_and(|m| m.pup) {
        l.pup_swallowed_organic += t.organic;
    }
    if let Some(f) = fauna.animals[i].founder {
        l.swallowed_by_founder[f.index()] += t.organic;
        // A bite covers its controller interval: the balance measures' eating ticks.
        l.eating_ticks_by_founder[f.index()] += fauna.config.manifest(f).cadence_ticks();
    }
    settle_full(fauna, i);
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
pub(super) fn digest(fauna: &mut FaunaCore) {
    for i in 0..fauna.animals.len() {
        let a = &fauna.animals[i];
        let Some(f) = a.founder else {
            continue;
        };
        if a.stomach.is_empty() {
            continue;
        }
        let phys = *fauna.config.founder(f);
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
            let tau = phys.gut.digestion_s[food.index()] / speed;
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
            let t = take_from_pool(&mut fauna.animals[i].stomach.pools[food.index()], d);
            let l = &mut fauna.ledger;
            l.digested.organic += t.organic;
            l.digested.mineral += t.mineral;
            l.digested.energy += t.energy;
            l.digested_by_founder[f.index()] += t.organic;
            let fuel_before = fauna.animals[i].fuel;
            let placed = assimilate_food(fauna, i, &sc, t, phys.yield_for(food), phys.digestibility_for(food))
                + fauna.animals[i].fuel
                - fuel_before;
            fauna.ledger.assimilated_by_founder[f.index()] += placed;
            if fauna.animals[i].mobility.ashore {
                fauna.ledger.ashore_assimilated += placed;
            }
            fauna.animals[i].founder_state.feedback.intake += placed;
        }
    }
}

pub(super) fn maintenance(fauna: &mut FaunaCore) {
    for i in 0..fauna.animals.len() {
        // A founder body pays upkeep under its own physiology's rate.
        let sc = body::effective_config(&fauna.config, &fauna.animals[i]);
        let is_founder = fauna.animals[i].founder.is_some();
        // Asleep it pays its lineage's sleep factor of it; so does a flyer sitting out the
        // rain on a perch (backlog §12, Wrysk 2026-10-08: "should basically be like
        // sleeping while it rains").
        let m = fauna.animals[i].mobility;
        let rain_rest = m.rain_grounded && m.mode == crate::MobilityMode::Perched;
        let rest = match fauna.animals[i].founder {
            Some(founder) if fauna.animals[i].state == State::Asleep || rain_rest => {
                fauna.config.founder(founder).sleep_upkeep
            }
            _ => 1.0,
        };
        let a = &mut fauna.animals[i];
        a.age_ticks = a.age_ticks.saturating_add(1);
        // LIFE-HISTORY: a gestating body pays its lineage's pregnancy upkeep factor.
        let pregnant = if a.reproduction.escrow.is_some() {
            sc.reproduction.gestation_upkeep_factor.max(0.0)
        } else {
            1.0
        };
        let pup = a.pack.is_some_and(|m| m.pup);
        let want = sc.maintenance_per_s * rest * pregnant * a.body * DT;
        let (paid, from_body) = respire(fauna, i, want, Respiration::Maintenance);
        if pup {
            fauna.ledger.pup_upkeep_organic += paid;
        }
        if is_founder && from_body > 0.0 {
            fauna.animals[i].founder_state.feedback.structural_loss += from_body;
        }
    }
}

/// Step 2: **healing** (predation §2.4). A wound heals at [`crate::PredationConfig::wound_heal_per_s`],
/// each unit costing [`crate::PredationConfig::heal_cost`] × its body out of the **reserve** alone: a body
/// whose reserve cannot pay heals only as far as it can, and a starving one not at all.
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
/// The driver goes back to roster mode after it (`to_roster`, in `begin`).
pub(super) fn heal(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, threads: usize) {
    bodies.to_components(fauna);
    let config: &crate::FaunaConfig = &fauna.config;
    let cfg = config.predation;
    let healed = bodies.each_body(threads, |a, out: &mut crate::ecs::Emit<'_, Healed>| {
        if !(a.wound > 0.0) || !(a.reserve > 0.0) || !(a.body > 0.0) {
            return;
        }
        let unit = cfg.heal_cost * a.body;
        let mut healed = a.wound.min(cfg.wound_heal_per_s * DT);
        if unit > 0.0 && healed * unit > a.reserve {
            healed = a.reserve / unit;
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
    for (_, h) in healed {
        if let Some((out, _)) = h.paid {
            book_respired(fauna, out.organic, Respiration::Heal);
            fauna.ledger.heat_out += out.energy;
        }
        if let Some(f) = h.founder {
            fauna.ledger.healed_by_founder[f.index()] += h.healed;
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
pub(super) fn egg_upkeep(fauna: &mut FaunaCore) {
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
        book_respired(fauna, paid, Respiration::Maintenance);
        fauna.ledger.heat_out += heat;
    }
}

/// Step 2, second half: **growth on plant time**. New structure is
/// paid out of the reserve — a relabelling inside the body, so mineral and energy stay
/// where they are and no ledger moves — at `growth_max_per_s · DT · fullness`, where
/// `fullness` is the reserve over `reserve_cap · body`, at most one, and never past
/// `body_max` or what the reserve holds.
///
/// So however much a juvenile eats it cannot outgrow the cap, and one short of food slows
/// its growth instead of spending the reserve it lives on. Intake never builds structure
/// directly any more: it goes to the reserve ([`assimilate`]), and this is the only way
/// in to the body.
pub(super) fn grow(fauna: &mut FaunaCore) -> Vec<u64> {
    let mut matured = Vec::new();
    for i in 0..fauna.animals.len() {
        let sc = body::effective_config(&fauna.config, &fauna.animals[i]);
        let a = &mut fauna.animals[i];
        // The brood is at most the reserve; structure is built only above it (D1b).
        a.reproduction.brood = a.reproduction.brood_held(a.reserve);
        let free = a.reserve - a.reproduction.brood;
        let room = (sc.body_max - a.body).max(0.0);
        if !(room > 0.0) || !(free > 0.0) {
            continue;
        }
        let cap = sc.reserve_of(a.body);
        let fullness = if cap > 0.0 {
            (a.reserve / cap).min(1.0)
        } else {
            1.0
        };
        // The organism budget's build out of a held reserve, at par: a body's structure
        // costs no construction respiration and its mineral is already in it.
        let before = a.body;
        a.body += build_from(
            &mut a.reserve,
            (sc.growth_max_per_s * DT * fullness).min(room).min(free),
            1.0,
        );
        // The measured maturation: the tick it grows through its breeding size.
        if let Some(f) = a.founder {
            fauna.ledger.growth_by_founder[f.index()] += a.body - before;
            if before < sc.birth_body && a.body >= sc.birth_body {
                matured.push(a.id);
                fauna.ledger.matured_by_founder[f.index()] += 1;
                fauna.ledger.maturation_ticks_by_founder[f.index()] += a.age_ticks;
            }
        }
    }
    matured
}

/// Only this tick's transition candidates can leave. A candidate leaves when its group's
/// **established** members plus itself exceed `group_max`:
/// - a pack's group is its record; established is every member past independence (not a
///   pup), so pups at the den never count; the breeder never leaves;
/// - a herding lineage's group is its herd ([`crate::herd_labels`]: chains within
///   `herding.comfort_m`, x wrapping), whatever `herding.young_only`; established is every
///   adult.
///
/// Candidates still to be judged are not established yet; one that stays counts for the
/// candidates after it, so the order of a tick's arrivals cannot overfill a group.
pub(super) fn disperse(
    fauna: &mut FaunaCore,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    candidates: &[u64],
    at: crate::DispersalAt,
) {
    let ring = f64::from(view.config.width) * view.config.voxel_m;
    let mut pack_changed = false;
    for (k, &id) in candidates.iter().enumerate() {
        let pending = &candidates[k + 1..];
        let Some(i) = fauna.animals.iter().position(|a| a.id == id) else {
            continue;
        };
        let a = &fauna.animals[i];
        let Some(f) = a.founder else { continue };
        let phys = fauna.config.founder(f);
        let d = phys.dispersal;
        if !d.enabled || d.at != at {
            continue;
        }
        let established = if let Some(m) = a.pack {
            let Some(pack) = fauna.packs().iter().find(|p| p.id == m.pack) else {
                continue;
            };
            if pack.breeder == Some(id) {
                continue;
            }
            fauna
                .animals
                .iter()
                .filter(|o| {
                    o.id != id
                        && !pending.contains(&o.id)
                        && o.pack.is_some_and(|p| p.pack == m.pack && !p.pup)
                })
                .count()
        } else {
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
        fauna.ledger.deposited_organic_out += parcel.organic;
        fauna.ledger.deposited_mineral_out += parcel.mineral;
        fauna.ledger.deposited_energy_out += parcel.energy;
        let fed = a.stomach.total();
        fauna.ledger.stomach_out.organic += fed.organic;
        fauna.ledger.stomach_out.mineral += fed.mineral;
        fauna.ledger.stomach_out.energy += fed.energy;
        fauna.ledger.dispersed_by_founder[f.index()] += 1;
        let a = fauna.animals.remove(i);
        pack_changed |= a.pack.is_some();
        fauna.controllers.take(a.id);
        fauna.trapped.remove(&a.id);
        fauna.drop_plans.remove(&a.id);
        fauna.wading.remove(&a.id);
        fauna.flushes.remove(&a.id);
        fauna.free_riders(&a, Some(view));
    }
    if pack_changed {
        crate::pack::succession(fauna);
    }
}

/// **Hunger**: how far the reserve is short of its cap `reserve_cap · body`, from 0 (full)
/// to 1 (empty). A newborn's paid endowment above the cap reads as sated.
pub(crate) fn hunger(a: &Animal, sc: &SpeciesConfig) -> f64 {
    let cap = sc.reserve_of(a.body);
    if !(cap > 0.0) {
        return 0.0;
    }
    // The brood does not sate (D1b): a body saving for eggs is as hungry as the reserve
    // above its brood says.
    let fed = a.reserve - a.reproduction.brood_held(a.reserve);
    (1.0 - fed / cap).clamp(0.0, 1.0)
}

/// Step 2, after digestion: **the absorbed-N pool** (N-POOL). Each body's pool first builds
/// with its fuel where the reserve has room ([`pair_pool_with_fuel`]), then decays at
/// [`SpeciesConfig::n_pool_half_life_s`] and is held to [`SpeciesConfig::n_pool_cap`] ×
/// `n_tissue` × body; the decayed and overflowing N (deaminated: its N leaves as urea) goes
/// to the gut and out with the next void as dung. Mineral only moves.
pub(super) fn n_pool_step(fauna: &mut FaunaCore) {
    for i in 0..fauna.animals.len() {
        if !(fauna.animals[i].n_pool > 0.0) {
            continue;
        }
        let sc = body::effective_config(&fauna.config, &fauna.animals[i]);
        let a = &mut fauna.animals[i];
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
        book_pool(fauna, i, 0.0, built);
    }
}
