//! **FLEE-SITE's probe**: why colonists flee their butcher sites. Load a save, spawn colonists
//! the way the session's dev spawn does (`Sim::spawn_colonist` at one point, heading 0), step,
//! and log for **each flight start** (a colonist's vigil turning to `fleeing`): the tick, the
//! colonist, its order, the threat it flees (its track: senses, moving, posture, distance; the
//! real body: species, state, distance, speed, heading off the bearing to the colonist, eating,
//! pack, rest) and every fresh threat track its record holds (pressing/watched as the flight
//! reads them). Also each order event (taken, interrupted, refused, done, closed) and the
//! end's counts. Headless; readouts only, never gameplay.
//!
//! `flee_site_probe load=DIR SECONDS [at=X,Y,Z] [n=6] [store=auto|off] [threads=N] [out=FILE]`
//! (`at` metres; default the live capture's site `19.5586,3.90625,7.20910`).
use std::io::Write as _;
use std::path::Path;

use cubarium_voxel_colony::{DesignationKind, Status};
use cubarium_voxel_fauna::perception::{class, HEARING, SIGHT, TREMOR};
use cubarium_voxel_fauna::{Founder, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

/// From `(ax, az)` to `(bx, bz)` on a ring `ring` round, shortest way.
fn wrapped(ax: f64, az: f64, bx: f64, bz: f64, ring: f64) -> (f64, f64) {
    let dx = (bx - ax + ring / 2.0).rem_euclid(ring) - ring / 2.0;
    (dx, bz - az)
}

fn modes(m: u8) -> String {
    let mut s = String::new();
    if m & SIGHT != 0 {
        s.push('S');
    }
    if m & HEARING != 0 {
        s.push('H');
    }
    if m & TREMOR != 0 {
        s.push('T');
    }
    if s.is_empty() {
        s.push('-');
    }
    s
}

fn posture(p: u8) -> &'static str {
    match p {
        0 => "active",
        1 => "rest",
        2 => "asleep",
        3 => "doze",
        _ => "?",
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let seconds: f64 = pos.first().ok_or("SECONDS")?.parse().map_err(|e| format!("{e}"))?;
    let at: Vec<f64> = get("at=").unwrap_or("19.5585823059082,3.90625,7.20909690856934").split(',').map(|v| v.parse().unwrap()).collect();
    let n: u32 = get("n=").unwrap_or("6").parse().map_err(|e| format!("{e}"))?;
    let mut out: Box<dyn std::io::Write> = match get("out=") {
        Some(p) => Box::new(std::fs::File::create(p).map_err(|e| e.to_string())?),
        None => Box::new(std::io::stdout()),
    };
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let vm = sim.world().config().voxel_m;
    let ring = f64::from(sim.world().config().width) * vm;
    {
        let st = cubarium_voxel_colony::state(sim.fauna());
        writeln!(out, "START tick {} stores {} designations {} colonists {}", sim.fauna().tick(), st.stores.0.len(), st.designations.list.len(), cubarium_voxel_colony::colonists(sim.fauna()).len()).ok();
        if st.stores.0.is_empty() && get("store=").unwrap_or("auto") == "auto" {
            let cap = sim.fauna().config().settlement.store_organic;
            let id = cubarium_voxel_colony::place_store(sim.fauna_mut(), [at[0], at[1], at[2]], vm, cap)?;
            writeln!(out, "STORE placed {id} at {at:?}").ok();
        }
    }
    let mut ids = Vec::new();
    for _ in 0..n {
        let id = sim.spawn_colonist(cubarium_voxel_sim::edit::At::Point { x_m: at[0], y_m: at[1], z_m: at[2], aloft: false }, 0.0)?;
        ids.push(id);
    }
    writeln!(out, "SPAWN {ids:?} at {at:?}").ok();
    let t0 = sim.fauna().tick();
    let hz = f64::from(TICK_HZ);
    let ticks = (seconds * hz) as u64;
    let mut was_fleeing: std::collections::BTreeMap<u64, bool> = Default::default();
    let mut status: std::collections::BTreeMap<u64, (Status, Option<(u64, String)>, usize)> = Default::default();
    let mut flees = 0u32;
    let mut flees_on_order = 0u32;
    let mut by_cause: std::collections::BTreeMap<String, u32> = Default::default();
    let mut refusals = 0u32;
    let mut jobs: std::collections::BTreeMap<u64, String> = Default::default();
    for _ in 0..ticks {
        sim.step();
        let f = sim.fauna();
        let now = f.tick();
        // The colony stamps refusals with the world's tick (the boundary's), not the animals'.
        let wnow = sim.world().tick();
        let t = (now - t0) as f64 / hz;
        let st = cubarium_voxel_colony::state(f);
        // Order events.
        for d in &st.designations.list {
            let intr = d.interrupted.map(|i| (i.by, format!("{i:?}")));
            let cur = (d.status, intr.clone(), d.refusals.len());
            let prev = status.get(&d.id).cloned();
            if prev.as_ref() != Some(&cur) {
                let site = d.place(vm, |_| None, |_| None);
                let kind = d.kind.name();
                match (&prev, d.status) {
                    (None, _) => writeln!(out, "ORDER t {t:.2} #{} {kind} new at {site:?} {:?}", d.id, d.status).ok(),
                    (Some((ps, _, _)), s) if *ps != s => writeln!(out, "ORDER t {t:.2} #{} {kind} {:?} -> {:?} blocked {:?}", d.id, ps, s, d.blocked).ok(),
                    _ => None,
                };
                if let Some((_, pi, _)) = &prev
                    && *pi != intr
                    && let Some(i) = d.interrupted
                {
                    writeln!(out, "ORDER t {t:.2} #{} {kind} interrupted {:?} by {}", d.id, i.cause, i.by).ok();
                }
                let before = prev.as_ref().map_or(0, |p| p.2);
                if d.refusals.len() > before || prev.is_some() && d.refusals.iter().any(|r| r.last == wnow) {
                    for r in d.refusals.iter().filter(|r| r.last == wnow) {
                        refusals += 1;
                        writeln!(out, "REFUSE t {t:.2} #{} {kind} by {} {:?}", d.id, r.by, r.why).ok();
                    }
                }
                status.insert(d.id, cur);
            } else {
                for r in d.refusals.iter().filter(|r| r.last == wnow) {
                    refusals += 1;
                    writeln!(out, "REFUSE t {t:.2} #{} {} by {} {:?}", d.id, d.kind.name(), r.by, r.why).ok();
                }
            }
        }
        // Colonist job changes (kind, order, yielded, load in hands, places remembered).
        for &id in &ids {
            let Some((_, j, c, _)) = cubarium_voxel_colony::colonist(f, id) else { continue };
            let w = cubarium_voxel_colony::wary(f, id).map_or(0, |w| w.fled.len());
            let key = format!("{:?} {:?} yielded {} load {} remembered {}", j.kind, j.designation, j.yielded.is_some(), c.load.is_some(), w);
            if jobs.get(&id) != Some(&key) {
                writeln!(out, "JOB t {t:.2} colonist {id} {key}").ok();
                jobs.insert(id, key);
            }
        }
        // Flight starts.
        let view = f.view();
        for &id in &ids {
            let Some(a) = view.animal(id) else { continue };
            let Some(p) = f.percept(id) else { continue };
            let fleeing = p.vigil.fleeing;
            let was = was_fleeing.insert(id, fleeing).unwrap_or(false);
            if !fleeing || was {
                continue;
            }
            flees += 1;
            let job = cubarium_voxel_colony::colonist(f, id).map(|(_, j, _, _)| j);
            let order = job.as_ref().and_then(|j| j.designation);
            if order.is_some() {
                flees_on_order += 1;
            }
            let phys = f.config().founder(Founder::Colonist);
            let start = cubarium_voxel_fauna::temperament::Dials::of(f.config(), a).vigilance(&phys.vigilance).flee_start_m;
            writeln!(
                out,
                "FLEE t {t:.2} tick {now} colonist {id} at ({:.2},{:.2},{:.2}) job {:?} order {order:?} flee_start {start:.2} flee_id {} bolt {}",
                a.pose.x,
                a.pose.y_m,
                a.pose.z,
                job.as_ref().map(|j| j.kind),
                p.vigil.flee_id,
                p.vigil.bolt_until > now
            )
            .ok();
            let readout = cubarium_voxel_fauna::vigil::threat_readout(f.config(), a, p, now, ring, vm);
            for tr in p.tracks().iter().filter(|t| t.class == class::THREAT) {
                let r = readout.iter().find(|r| r.0 == tr.id);
                let body = view.animal(tr.id);
                let (bd, bstate) = body.map_or((f64::NAN, "gone".to_string()), |b| {
                    let (dx, dz) = wrapped(a.pose.x, a.pose.z, b.pose.x, b.pose.z, ring);
                    // Heading off the bearing from it to the colonist (0: facing it).
                    let w = ((-dx).atan2(-dz) - b.pose.heading_rad).rem_euclid(std::f64::consts::TAU);
                    let off = if w > std::f64::consts::PI { std::f64::consts::TAU - w } else { w };
                    (
                        dx.hypot(dz),
                        format!(
                            "{:?} {:?} speed {:.2} facing_off {:.0}deg eating {} pack {} rest {} strike {} hunt {:?} still_ticks {}",
                            b.founder,
                            b.state,
                            b.speed_m_s,
                            off.to_degrees(),
                            b.eating,
                            b.pack.map_or(-1, |m| m.pack as i64),
                            b.rest.is_some(),
                            b.strike.is_some(),
                            b.hunt.mode,
                            b.still_ticks
                        ),
                    )
                });
                let cause = if tr.id == p.vigil.flee_id {
                    let c = format!("{} {}", modes(tr.modes), if tr.moving { "moving" } else { posture(tr.posture) });
                    *by_cause.entry(c.clone()).or_default() += 1;
                    "TRIGGER"
                } else {
                    "track"
                };
                writeln!(
                    out,
                    "  {cause} {} age {} senses {} moving {} posture {} track_d {:.2} pressing {:?} watched {:?} | body d {bd:.2} {bstate}",
                    tr.id,
                    now.saturating_sub(tr.tick),
                    modes(tr.modes),
                    tr.moving,
                    posture(tr.posture),
                    r.map_or(f64::NAN, |r| r.1),
                    r.map(|r| r.2),
                    r.map(|r| r.3),
                )
                .ok();
            }
        }
    }
    let st = cubarium_voxel_colony::state(sim.fauna());
    let butcher = |s: Status| st.designations.list.iter().filter(|d| matches!(d.kind, DesignationKind::Butcher { .. }) && d.status == s).count();
    writeln!(
        out,
        "END {seconds} s: flees {flees} (on an order {flees_on_order}), refusals {refusals}, butcher orders done {} open {} claimed {}; by cause {by_cause:?}",
        butcher(Status::Done),
        butcher(Status::Open),
        st.designations.list.iter().filter(|d| matches!(d.kind, DesignationKind::Butcher { .. }) && matches!(d.status, Status::Claimed(_))).count()
    )
    .ok();
    let led = cubarium_voxel_colony::ledger(sim.fauna());
    writeln!(out, "LEDGER {led:?}").ok();
    Ok(())
}
