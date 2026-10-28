//! **VH-MEND's probe**: load a save, wound one grown Veilhound and empty its reserve, step the
//! world and trace that hound: where it lies (metres from its den), its wound, reserve,
//! stomach, latches, held intent and hunt, and the food that reaches it. Headless; readouts
//! only.
//!
//! `vh_mend_probe load=DIR SECONDS [hound=ID] [wound=W] [reserve=F] [every=S]`: `wound=` (0.3)
//! and `reserve=` (0, a fraction of its cap) are set on the hound at load; with no `hound=`
//! it picks the lowest-id grown member of the pack with the most grown members. Each `every`
//! seconds (10) one `T` line; each tick food enters its stomach a `FED` line is summed into
//! the next `T` line (`in_stomach`, and `at_den` when it happened within the den radius;
//! `reserve_jumps`, reserve rises over a thousandth of its body in a tick: a provisioning
//! transfer). `desperate=` sets `Tactics::desperate_s` for the run; `LS` is the nearest grown
//! loftstrider (metres); `VHDBG=1` adds DEN-REACH's census each line.
use std::path::Path;

use cubarium_voxel_fauna::{Founder, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let seconds: u64 = pos.first().ok_or("SECONDS")?.parse().map_err(|e| format!("{e}"))?;
    let every: u64 = get("every=").unwrap_or("10").parse().map_err(|e| format!("{e}"))?;
    let wound: f64 = get("wound=").unwrap_or("0.3").parse().map_err(|e| format!("{e}"))?;
    let reserve: f64 = get("reserve=").unwrap_or("0").parse().map_err(|e| format!("{e}"))?;
    let vh = Founder::Chorister;
    let mut s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    let grown: Vec<(u64, u64)> = s.fauna.view().animals.iter().filter(|a| a.founder == Some(vh)).filter_map(|a| a.pack.filter(|m| !m.pup).map(|m| (m.pack, a.id))).collect();
    let id = match get("hound=") {
        Some(v) => v.parse().map_err(|e| format!("{e}"))?,
        None => {
            let best = grown.iter().map(|&(p, _)| p).max_by_key(|&p| (grown.iter().filter(|g| g.0 == p).count(), std::cmp::Reverse(p))).ok_or("no grown Veilhound in a pack")?;
            grown.iter().filter(|g| g.0 == best).map(|g| g.1).min().ok_or("no hound")?
        }
    };
    let (pack, den) = {
        let a = s.fauna.view().animal(id).copied().ok_or("no such hound")?;
        let m = a.pack.ok_or("not a pack member")?;
        (m.pack, s.fauna.pack(m.pack).ok_or("no pack record")?.den)
    };
    let mates: Vec<u64> = grown.iter().filter(|g| g.0 == pack && g.1 != id).map(|g| g.1).collect();
    let pups = s.fauna.view().animals.iter().filter(|a| a.pack.is_some_and(|m| m.pack == pack && m.pup)).count();
    if let Some(d) = get("desperate=") {
        let d: f64 = d.parse().map_err(|e| format!("{e}"))?;
        set_desperate(&mut s.fauna, d);
    }
    let phys = *s.fauna.config().founder(vh);
    let pk = phys.pack.ok_or("a pack table")?;
    {
        let cap = phys.core.reserve_of(s.fauna.view().animal(id).map_or(0.0, |a| a.body));
        let mut a = s.fauna.body_mut(id);
        a.wound = wound;
        a.reserve = reserve * cap;
    }
    let v = s.world.config().voxel_m;
    let (dx0, dz0) = ((f64::from(den.x) + 0.5) * v, (f64::from(den.z) + 0.5) * v);
    println!(
        "PROBE hound {id} pack {pack} den {den:?} mates {mates:?} pups {pups} wound {wound} reserve {reserve} lie_up {} hunt_again {} give_up {} den_radius {} rest_radius {} desperate_s {}",
        pk.tactics.lie_up_wound, pk.tactics.hunt_again_wound, pk.tactics.give_up_wound, pk.den_radius_m, pk.rest_radius_m, desperate(&pk.tactics)
    );
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let hz = u64::from(TICK_HZ);
    let ring = sim.world().view().config.wrap_m();
    let dist = |x: f64, z: f64| {
        let (dx, dz) = ring.delta((dx0, dz0), (x, z));
        (dx * dx + dz * dz).sqrt()
    };
    let mut last = sim.fauna().view().animal(id).map_or(0.0, |a| a.stomach.organic());
    let mut last_reserve = sim.fauna().view().animal(id).map_or(0.0, |a| a.reserve);
    let (mut fed, mut fed_den, mut jumps) = (0.0, 0.0, 0.0);
    let led = |sim: &Sim| {
        let l = &sim.fauna().view().ledger;
        (l.regurgitated.organic, l.provision_received_organic)
    };
    let (r0, p0) = led(&sim);
    let mut first_hunt = None;
    for n in 1..=seconds * hz {
        sim.step();
        let fauna = sim.fauna();
        let Some(a) = fauna.view().animal(id).copied() else {
            println!("GONE t {:.1}", n as f64 / hz as f64);
            break;
        };
        let st = a.stomach.organic();
        let d = dist(a.pose.x, a.pose.z);
        if st > last + 1e-12 {
            fed += st - last;
            if d <= pk.den_radius_m {
                fed_den += st - last;
            }
        }
        // A reserve rise of over a thousandth of its body in one tick: a provisioning transfer
        // (digestion fills it far slower).
        if a.reserve - last_reserve > 1e-3 * a.body {
            jumps += a.reserve - last_reserve;
        }
        last = st;
        last_reserve = a.reserve;
        let hound = fauna.hound(id).copied().unwrap_or_default();
        if first_hunt.is_none() && hound.target.is_some() {
            first_hunt = Some(n);
            println!("HUNT t {:.1} target {:?} committed {} wound {:.3} reserve_frac {:.3} emerg {} den_m {:.2}", n as f64 / hz as f64, hound.target, hound.committed, a.wound, a.reserve / phys.core.reserve_of(a.body), a.emergency, d);
        }
        if n % (every * hz) == 0 {
            let (r, p) = led(&sim);
            // The nearest grown loftstrider (a kicker it may walk off from), metres.
            let ls = fauna
                .view()
                .animals
                .iter()
                .filter(|b| b.founder == Some(Founder::Loftstrider) && b.body >= 0.8 * fauna.config().founder(Founder::Loftstrider).core.body_max)
                .map(|b| {
                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (b.pose.x, b.pose.z));
                    (dx * dx + dz * dz).sqrt()
                })
                .fold(f64::INFINITY, f64::min);
            print!("LS {ls:.1} ");
            if std::env::var_os("VHDBG").is_some() {
                for c in cubarium_voxel_fauna::den_reach_census(fauna, &sim.world().view()) {
                    eprintln!("DENCENSUS {c:?}");
                }
                for line in cubarium_voxel_fauna::den_reach_components(fauna, &sim.world().view()) {
                    eprintln!("DENCOMP {line}");
                }
            }
            println!(
                "T {:.0} den_m {:.2} wound {:.3} reserve_frac {:.3} body {:.1} stomach {:.2} eat {} emerg {} intent {} target {:?} committed {} starving_tick {} in_stomach {:.2} at_den {:.2} reserve_jumps {:.2} pack_regurg {:.2} pack_fallback {:.2}",
                n as f64 / hz as f64,
                d,
                a.wound,
                a.reserve / phys.core.reserve_of(a.body),
                a.body,
                st,
                a.eating,
                a.emergency,
                cubarium_voxel_fauna::intent::menu_of(vh).name(usize::from(a.intent.held)),
                hound.target,
                hound.committed,
                starving_tick(&hound),
                fed,
                fed_den,
                jumps,
                r - r0,
                p - p0,
            );
        }
    }
    Ok(())
}

/// `desperate=S`: the knob for this run (VH-MEND).
fn set_desperate(fauna: &mut cubarium_voxel_fauna::Fauna, s: f64) {
    if let Some(p) = fauna.config_mut().founders[Founder::Chorister.index()].pack.as_mut() {
        p.tactics.desperate_s = s;
    }
}

/// The knob, where the build has it (VH-MEND).
fn desperate(t: &cubarium_voxel_fauna::Tactics) -> f64 {
    t.desperate_s
}

/// The starving clock, where the build has it (VH-MEND).
fn starving_tick(h: &cubarium_voxel_fauna::Hound) -> u64 {
    h.starving_tick
}
