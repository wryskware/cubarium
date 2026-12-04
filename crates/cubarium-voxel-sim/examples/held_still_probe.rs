//! **HELD-STILL's probe**: load a save, step it, and trace every body of the named lineages
//! once a second (place, state, steer, still reason, latches, still ticks, speed, pack,
//! homing, intent, hunt mode), then name the bodies the staged check would call frozen
//! (hungry and held still at every 1 Hz sample, as `staged::Window::sample` counts them) and
//! run the staged liveness window over the first `check=` minutes. Headless; readouts only.
//! Writes `OUT/trace.csv`, `OUT/held.csv` (per body: samples, held, excused), `OUT/verdict.txt`,
//! `OUT/DONE`. `held.csv` covers every lineage and adds each body's ticks in `State::Cropping`
//! (a one-tick state, set only on a due tick's bite) and its stomach's organic gain.
//!
//! `held_still_probe load=DIR MINUTES OUT founders=a,b [threads=N] [water_every=N] [check=3] [ids=1,2] [desperate_s=S]`
//!
//! `ids=` adds for those bodies, on stderr: their percept tracks every second (`TRACK`), their
//! site, heading and the solid layers round them every 10 s (`BODY`, `GRID`), and every tick
//! of the 2nd-4th second their held actions and motion feedback (`TICK`).
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{Founder, State, TICK_HZ, still_reason_of, VigilMode};
use cubarium_voxel_sim::{
    Sim, SimConfig,
    staged::{StageConfig, Window},
};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let minutes: u64 = pos.first().ok_or("MINUTES")?.parse().map_err(|e| format!("{e}"))?;
    let out = Path::new(pos.get(1).ok_or("OUT")?.as_str());
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let check: u64 = get("check=").unwrap_or("3").parse().map_err(|e| format!("{e}"))?;
    let names: Vec<&str> = get("founders=").ok_or("founders= required")?.split(',').collect();
    let founders: Vec<Founder> = Founder::ALL.into_iter().filter(|f| names.contains(&f.name())).collect();
    if founders.len() != names.len() {
        return Err(format!("unknown founder in {names:?}"));
    }
    let ids: Vec<u64> = get("ids=").map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
    let mut s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    // `desperate_s=S` overrides the Veilhound's VH-MEND clock in the loaded config (a probe knob).
    if let Some(v) = get("desperate_s=") {
        let secs: f64 = v.parse().map_err(|e| format!("desperate_s: {e}"))?;
        if let Some(p) = s.fauna.config_mut().founders[Founder::Chorister.index()].pack.as_mut() {
            p.tactics.desperate_s = secs;
            eprintln!("desperate_s={secs} (run line)");
        }
    }
    let start_min = s.minute;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let hz = u64::from(TICK_HZ);
    let per_min = 60 * hz;
    let stage_dir = out.join("stage");
    let cfg = StageConfig::from_args(&[format!("run={}", stage_dir.display()), format!("check_min={check}")])?.ok_or("cfg")?;
    let mut window = Some(Window::open(&sim));
    let mut trace = std::fs::File::create(out.join("trace.csv")).map_err(|e| e.to_string())?;
    writeln!(
        trace,
        "t_s,founder,id,x,y,z,state,steer,reason,held,eating,emergency,still_ticks,speed,mobility,hunkered,rest,pack,pup,homing,hunt,intent,subject,proposal,overridden,body,reserve,age_h,wound,yielding,fwd,turn,feed,phase,cadence,stomach,den_d,fb,crop_ticks"
    )
    .map_err(|e| e.to_string())?;
    // VEILHOUND-IDLE: per pack body of the named lineages each second, what a hunt start
    // reads: reserve hunger (growth buffer and brood held back, as the latch reads it), the
    // participants and packmates within the pack radius, the pack's record, the day phase,
    // and the prey it could take: lanternjaws within 20 m, those whose window size fits the
    // window of the participants round it, and the nearest of each.
    let mut packf = std::fs::File::create(out.join("pack.csv")).map_err(|e| e.to_string())?;
    writeln!(
        packf,
        "t_s,day_phase,id,stage,body,size,fullness,hunger,eating,emergency,state,partic,mates_r,window,target,feast,lj20,lj20_young,lj20_fit,lj_near_d,lj_near_size,lj_fit_d,lj_fit_size,prey20_fit,prey_fit_d,prey_fit_who"
    )
    .map_err(|e| e.to_string())?;
    // Per body: founder, samples, held samples, excused samples (staged::Window::sample's count).
    let mut held: BTreeMap<u64, (Founder, u64, u64, u64)> = BTreeMap::new();
    // Per body: ticks in State::Cropping over the check window; stomach organic at the
    // previous tick and its summed gains.
    let mut crop: BTreeMap<u64, u64> = BTreeMap::new();
    let mut stomach: BTreeMap<u64, (f64, f64)> = BTreeMap::new();
    for f in Founder::ALL {
        if let Some(pk) = sim.fauna().config().founder(f).pack {
            eprintln!("pack {}: follow_radius_m {} den_radius_m {}", f.name(), pk.follow_radius_m, pk.den_radius_m);
        }
        eprintln!("cadence {}: {} ticks", f.name(), sim.fauna().config().manifest(f).cadence_ticks());
    }
    for i in 0..minutes * per_min {
        sim.step();
        if let Some(w) = window.as_mut() {
            w.watch(&sim);
        }
        let n = i + 1;
        if n <= check * per_min {
            for a in sim.fauna().view().animals.iter().filter(|a| a.founder.is_some()) {
                if a.state == State::Cropping {
                    *crop.entry(a.id).or_default() += 1;
                }
                let s_now = a.stomach.organic();
                let e = stomach.entry(a.id).or_insert((s_now, 0.0));
                if s_now > e.0 {
                    e.1 += s_now - e.0;
                }
                e.0 = s_now;
            }
        }
        if (2 * hz..4 * hz).contains(&n) {
            let fauna = sim.fauna();
            for a in fauna.view().animals.iter().filter(|a| ids.contains(&a.id)) {
                let fb = a.founder_state.feedback;
                eprintln!(
                    "TICK {n} id {} hd {:.2} pose ({:.4},{:.4}) site {:?} held {:?} fb {:.4}/{:.4} df {:.4} dt {:.4} state {:?}",
                    a.id, a.pose.heading_rad.to_degrees(), a.pose.x, a.pose.z, a.site, a.founder_state.held, fb.delivered_equivalent, fb.attempted_equivalent, fb.delivered_forward, fb.delivered_turn, a.state
                );
            }
        }
        if n % hz != 0 {
            continue;
        }
        let fauna = sim.fauna();
        let v = fauna.view();
        let t = v.tick as f64 / hz as f64;
        for a in v.animals.iter() {
            let Some(f) = a.founder else { continue };
            let steer = fauna.steer_of(a.id);
            let freezes = fauna.config().founder(f).vigilance.mode == VigilMode::Freeze;
            let reason = still_reason_of(fauna.config(), a, steer, freezes, fauna.lying_up(a.id));
            let sampled = steer.is_some() || reason.is_some();
            let is_held = reason.is_none() && a.state != State::Cropping && a.still_ticks >= hz;
            if sampled && n <= check * per_min {
                let h = held.entry(a.id).or_insert((f, 0, 0, 0));
                h.1 += 1;
                h.2 += u64::from(is_held);
                h.3 += u64::from(reason.is_some());
            }
            if !founders.contains(&f) {
                continue;
            }
            let cadence = fauna.config().manifest(f).cadence_ticks();
            let ring = sim.world().config().wrap_m();
            let group = cubarium_voxel_fauna::social::group_of(fauna, a.id);
            let dependent = cubarium_voxel_fauna::social::dependent(fauna.config(), a);
            let den_d = fauna.den_of(a.id).map_or(-1.0, |den| {
                let vm = sim.world().config().voxel_m;
                let (dx, dz) = ring.delta((a.pose.x, a.pose.z), ((f64::from(den.x) + 0.5) * vm, (f64::from(den.z) + 0.5) * vm));
                (dx * dx + dz * dz).sqrt()
            });
            let fb = a.founder_state.feedback;
            let fb_ratio = if fb.attempted_equivalent > 1e-12 { fb.delivered_equivalent / fb.attempted_equivalent } else { -1.0 };
            let held_a = a.founder_state.held;
            let menu = cubarium_voxel_fauna::intent::menu_of(f);
            writeln!(
                trace,
                "{t:.0},{},{},{:.3},{:.3},{:.3},{:?},{:?},{},{},{},{},{},{:.3},{:?},{},{},{},{},{},{:?},{},{:?},{},{:?},{:.4},{:.4},{:.2},{:.2},{},{:.3},{:.3},{:.3},{},{},{:.6},{:.2},{:.3},{}",
                f.name(),
                a.id,
                a.pose.x,
                a.pose.y_m,
                a.pose.z,
                a.state,
                steer,
                reason.unwrap_or("-"),
                u8::from(is_held),
                u8::from(a.eating),
                u8::from(a.emergency),
                a.still_ticks,
                a.speed_m_s,
                a.mobility.mode,
                u8::from(a.hunkered),
                u8::from(a.rest.is_some()),
                group.unwrap_or(0),
                u8::from(dependent),
                a.homing_ticks,
                a.hunt.mode,
                menu.name(usize::from(a.intent.held)),
                a.intent.subject,
                menu.name(usize::from(a.intent.proposal)),
                a.intent.overridden,
                a.body,
                a.reserve,
                a.age_ticks as f64 / (3600.0 * hz as f64),
                a.wound,
                u8::from(a.yielding),
                held_a.forward,
                held_a.turn,
                held_a.feed,
                a.age_ticks % cadence,
                cadence,
                a.stomach.organic(),
                den_d,
                fb_ratio,
                crop.get(&a.id).copied().unwrap_or(0),
            )
            .map_err(|e| e.to_string())?;
            if let (Some(rules), Some(pk)) = (cubarium_voxel_fauna::bonds::Rules::of(fauna.config(), f), fauna.config().founder(f).pack) {
                let bonds = fauna.bonds_of(a.id);
                let mate = |id| bonds.iter().any(|b| b.peer == id
                    && b.strength >= rules.social.group_level
                    && !matches!(b.kind, cubarium_voxel_fauna::bonds::BondKind::Rival { .. }));
                let cfg = fauna.config();
                let phys = cfg.founder(f);
                let sc = cubarium_voxel_fauna::effective_config(cfg, a);
                let cap = sc.reserve_of(a.body);
                let mut held_back = a.reproduction.brood_held(a.reserve);
                if sc.holds_growth_floor(a.body) {
                    held_back = held_back.max(sc.growth_reserve_floor.clamp(0.0, 1.0) * cap);
                }
                let hunger = if cap > 0.0 { (1.0 - (a.reserve - held_back.min(a.reserve)) / cap).clamp(0.0, 1.0) } else { 0.0 };
                let fullness = if cap > 0.0 { a.reserve / cap } else { 0.0 };
                let ring = sim.world().config().wrap_m();
                let dist = |o: &cubarium_voxel_fauna::Animal| {
                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
                    (dx * dx + dz * dz).sqrt()
                };
                let partic = |o: &cubarium_voxel_fauna::Animal| {
                    mate(o.id) && !cubarium_voxel_fauna::social::dependent(cfg, o) && o.state != State::Asleep && (o.eating || o.emergency)
                };
                let size_of = |o: &cubarium_voxel_fauna::Animal| o.founder.map_or(o.body, |g| cfg.founder(g).size(o.body));
                let near_pack: Vec<_> = v.animals.iter().filter(|o| o.id != a.id && mate(o.id) && !cubarium_voxel_fauna::social::dependent(cfg, o) && dist(o) <= pk.pack_radius_m).collect();
                let partic_n = near_pack.iter().filter(|o| partic(o)).count();
                let window = size_of(a) + near_pack.iter().filter(|o| partic(o)).map(|o| size_of(o)).sum::<f64>();
                let ratio = phys.active_hunter().map_or(0.0, |h| h.prey_max_ratio);
                let hunts = |o: &cubarium_voxel_fauna::Animal| o.founder.is_some_and(|g| phys.active_hunter().is_some_and(|h| h.hunts(g)));
                let fits = |o: &cubarium_voxel_fauna::Animal| cubarium_voxel_fauna::window_size(cfg, o) <= ratio * window;
                let mut lj: Vec<(f64, f64, bool, bool)> = v
                    .animals
                    .iter()
                    .filter(|o| o.founder == Some(Founder::Lanternjaw) && dist(o) <= 20.0)
                    .map(|o| (dist(o), cubarium_voxel_fauna::window_size(cfg, o), o.body < cubarium_voxel_fauna::effective_config(cfg, o).birth_body, fits(o)))
                    .collect();
                lj.sort_by(|p, q| p.0.total_cmp(&q.0));
                let near = lj.first().copied();
                let fit = lj.iter().find(|x| x.3).copied();
                let mut prey: Vec<(f64, &str)> = v
                    .animals
                    .iter()
                    .filter(|o| o.id != a.id && o.founder != Some(Founder::Chorister) && hunts(o) && fits(o) && dist(o) <= 20.0)
                    .map(|o| (dist(o), o.founder.map_or("?", |g| g.name())))
                    .collect();
                prey.sort_by(|p, q| p.0.total_cmp(&q.0));
                let stage = if dependent { "pup" } else if sc.holds_growth_floor(a.body) { "young" } else { "grown" };
                let opt = |x: Option<u64>| x.map_or("-".to_string(), |x| x.to_string());
                writeln!(
                    packf,
                    "{t:.0},{:.4},{},{stage},{:.4},{:.4},{fullness:.3},{hunger:.3},{},{},{:?},{partic_n},{},{window:.4},{},{},{},{},{},{},{},{},{},{},{},{}",
                    sim.world().day_phase(),
                    a.id,
                    a.body,
                    size_of(a),
                    u8::from(a.eating),
                    u8::from(a.emergency),
                    a.state,
                    near_pack.len(),
                    opt(fauna.hound(a.id).and_then(|m| m.target)),
                    fauna.hound(a.id).and_then(|m| m.carcass).map_or("-".to_string(), |c| format!("body{c}")),
                    lj.len(),
                    lj.iter().filter(|x| x.2).count(),
                    lj.iter().filter(|x| x.3).count(),
                    near.map_or("-".to_string(), |x| format!("{:.2}", x.0)),
                    near.map_or("-".to_string(), |x| format!("{:.4}", x.1)),
                    fit.map_or("-".to_string(), |x| format!("{:.2}", x.0)),
                    fit.map_or("-".to_string(), |x| format!("{:.4}", x.1)),
                    prey.len(),
                    prey.first().map_or("-".to_string(), |x| format!("{:.2}", x.0)),
                    prey.first().map_or("-", |x| x.1),
                )
                .map_err(|e| e.to_string())?;
            }
            if ids.contains(&a.id) && (n / hz) % 10 == 1 {
                let wv = sim.world().view();
                let wc = sim.world().config();
                eprintln!(
                    "BODY t {t:.0} id {} site {:?} hd {:.1} pose ({:.3},{:.3},{:.3}) world {}x{}x{} voxel_m {} wrap {:?}",
                    a.id, a.site, a.pose.heading_rad.to_degrees(), a.pose.x, a.pose.y_m, a.pose.z, wc.width, wc.height, wc.depth, wc.voxel_m, wc.wrap()
                );
                // Solid columns round its site: for each (dx, dz), the solid layers from
                // site.y-1 to site.y+4 as a bit string (low layer first).
                for dz in -3i64..=3 {
                    let mut line = String::new();
                    for dx in -3i64..=3 {
                        let z = i64::from(a.site.z) + dz;
                        if z < 0 || z >= i64::from(wc.depth) {
                            line.push_str(" ------");
                            continue;
                        }
                        line.push(' ');
                        for y in a.site.y.saturating_sub(1)..=a.site.y + 4 {
                            line.push(if y < wc.height && wv.is_solid(i64::from(a.site.x) + dx, y, z as u32) { '#' } else { '.' });
                        }
                    }
                    eprintln!("GRID dz {dz:+} {line}");
                }
            }
            if ids.contains(&a.id) {
                // VH-STILL: a Veilhound's tactical memory (target, test phase, give-up, the
                // starving clock) and what it makes of each prey it senses.
                if let Some(hm) = fauna.hound(a.id) {
                    eprintln!(
                        "HOUND t {t:.0} id {} target {:?} committed {} test {:?} phase_s {:.1} gave_up_s {:.1} starving_s {:.1} desperate {} lying_up {} carcass {:?}",
                        a.id,
                        hm.target,
                        hm.committed,
                        hm.test,
                        v.tick.saturating_sub(hm.phase_tick) as f64 / hz as f64,
                        if hm.gave_up_tick > 0 { v.tick.saturating_sub(hm.gave_up_tick) as f64 / hz as f64 } else { -1.0 },
                        if hm.starving_tick > 0 { v.tick.saturating_sub(hm.starving_tick) as f64 / hz as f64 } else { -1.0 },
                        hm.desperate,
                        fauna.lying_up(a.id),
                        hm.carcass
                    );
                    for (pid, s) in fauna.hound_values(a.id) {
                        eprintln!("VALUE t {t:.0} id {} prey {pid} {s:?}", a.id);
                    }
                }
                let tracks = fauna.percept(a.id).map(|p| p.tracks().to_vec()).unwrap_or_default();
                for tr in &tracks {
                    let o = v.animal(tr.id).copied();
                    let d = ((tr.x - a.pose.x).powi(2) + (tr.z - a.pose.z).powi(2)).sqrt();
                    eprintln!(
                        "TRACK t {t:.0} id {} sees {} {:?} class {} d {d:.2} felt {:.3} state {:?}",
                        a.id,
                        tr.id,
                        o.and_then(|o| o.founder),
                        tr.class,
                        tr.felt,
                        o.map(|o| o.state)
                    );
                }
            }
        }
        if n % per_min == 0 {
            let minute = start_min + n / per_min;
            eprintln!("m{minute}");
            if minute == start_min + check
                && let Some(w) = window.take()
            {
                let verdict = w.verdict(&sim, &cfg);
                let line = match &verdict {
                    Ok(ok) => format!("check m{start_min}-{minute} ok: {ok}"),
                    Err(why) => format!("check m{start_min}-{minute} FAILED: {why}"),
                };
                eprintln!("{line}");
                std::fs::write(out.join("verdict.txt"), line + "\n").map_err(|e| e.to_string())?;
            }
        }
    }
    let mut hf = std::fs::File::create(out.join("held.csv")).map_err(|e| e.to_string())?;
    writeln!(hf, "founder,id,samples,held,excused,frozen,crop_ticks,stomach_gain").map_err(|e| e.to_string())?;
    for (id, (f, n, h, e)) in &held {
        let frozen = *n >= cfg.frozen_samples_min && h == n;
        writeln!(
            hf,
            "{},{id},{n},{h},{e},{},{},{:.6}",
            f.name(),
            u8::from(frozen),
            crop.get(id).copied().unwrap_or(0),
            stomach.get(id).map_or(0.0, |s| s.1)
        )
        .map_err(|e| e.to_string())?;
    }
    std::fs::write(out.join("DONE"), "done\n").map_err(|e| e.to_string())?;
    Ok(())
}
