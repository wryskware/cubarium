//! `veilhound_meeting_scene`: two Veilhound groups founded on a small flat world with their
//! dens a set distance apart, run until they meet (BONDS P4's meeting ladder), printing one
//! line per meeting and the ledger's meeting counters. CPU only; no window, no GPU.
//!
//! ```text
//! cargo run -p cubarium --release --example veilhound_meeting_scene -- \
//!     [--config config/desktop/terrarium.toml] [--apart M] [--size N] [--mark-min 5] \
//!     [--minutes 60] [--events 1] [--threads 1] [--report-min 5] [--save-at-meeting DIR]
//! ```
//!
//! The world is bare soil over bedrock (no plants, no prey, no water standing), `--apart`
//! metres along x between the two dens, three times that round the ring, 16 m deep. Each
//! group is `--size` grown adults (the preset's `pack_size` by default) founded on its den
//! as the founding founds one (`Fauna::found_group`: a mated pair and their grown young),
//! every body on the preset's heuristics. The default distance is 10 m, the dens' marked
//! ground touching: with no prey here a hound keeps within about 2 m of its den, so its
//! marks reach that far, and 10 m leaves the two groups' edges just inside `meet_m` (8 m).
//! Measured 2026-12-04 on the desktop preset: dens 16 m and 12 m apart never met in 30 and
//! 40 min; 8 m apart met at the founding, before any marking; 10 m apart marked for about
//! 14 min and then met.
//!
//! The run lets the groups mark for `--mark-min` simulated minutes, then runs until
//! `--events` meetings that began after that have ended, or `--minutes` in all. A meeting
//! is a pair of hounds, at least one holding the other in its meeting state
//! (`Hound::meet`); its line gives the tick it began and ended, the two hounds and their
//! groups, the highest rung either reached (display, chase, fight) and who yielded (or
//! died). Every `--report-min` minutes a status line gives the hounds alive and asleep in
//! each founding group, the marks laid, and the nearest distance between the two groups'
//! members. Last, the ledger's counters: meetings, yields, chases, fights (each counted by
//! the hound that took the step), Veilhound strikes, and Veilhounds killed by a hound.
//!
//! **A picture of the meeting**: with `--save-at-meeting DIR` the world is saved to `DIR` at
//! the first meeting begun after the marking time that reaches a display (a `cubarium_voxel_sim::saved` save) with a
//! `camera.json` framing the two hounds at the game's view angle (45 degrees down, 14 m
//! across); `feed_capture --save DIR --camera-file DIR/camera.json --cameras meeting
//! --gpu-target headless --gpu-capture OUT` renders it, and with `--film-seconds 40 --fps 60`
//! films the meeting on from there (`OUT/meeting.mp4`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use cubarium::voxel::load_config;
use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_fauna::{Departure, Fauna, Founder, MeetPhase, StartingStores, State, TICK_HZ};
use cubarium_voxel_flora::{Flora, Site};
use cubarium_voxel_sim::{Sim, SimConfig};

const VH: Founder = Founder::Chorister;
/// The soil's top row: bedrock at 0, soil 1..=GROUND.
const GROUND: u32 = 4;
/// The world's depth (z), metres.
const DEPTH_M: f64 = 16.0;
/// The meeting camera: the game's own view, `MAP_YAW` and `MAP_PITCH` in
/// `game/world/world_view.gd` (45 degrees down, never from straight above), perspective as
/// the app's free camera, framing this many metres across at the focus (hounds are about
/// 1 m long; 14 m holds both and the ground on each side).
const MAP_YAW_DEG: f64 = 45.0;
const MAP_PITCH_DEG: f64 = 45.0;
const FILM_ACROSS_M: f64 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Rung {
    Display,
    Chase,
    Fight,
}

impl Rung {
    fn name(self) -> &'static str {
        match self {
            Rung::Display => "display",
            Rung::Chase => "chase",
            Rung::Fight => "fight",
        }
    }
}

/// One meeting: a pair of hounds, `a` the one first seen holding it.
struct Event {
    start: u64,
    a: u64,
    b: u64,
    rung: Option<Rung>,
    yielded: Vec<u64>,
    died: Vec<u64>,
}

struct Args {
    config: String,
    apart: Option<f64>,
    size: Option<usize>,
    mark_min: f64,
    minutes: f64,
    events: usize,
    threads: usize,
    report_min: f64,
    save_at_meeting: Option<PathBuf>,
}

fn args() -> Result<Args> {
    let mut a = Args {
        config: "config/desktop/terrarium.toml".into(),
        apart: None,
        size: None,
        mark_min: 5.0,
        minutes: 60.0,
        events: 1,
        threads: 1,
        report_min: 5.0,
        save_at_meeting: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut val = || it.next().with_context(|| format!("{k} VALUE"));
        match k.as_str() {
            "--config" => a.config = val()?,
            "--apart" => a.apart = Some(val()?.parse()?),
            "--size" => a.size = Some(val()?.parse()?),
            "--mark-min" => a.mark_min = val()?.parse()?,
            "--minutes" => a.minutes = val()?.parse()?,
            "--events" => a.events = val()?.parse()?,
            "--threads" => a.threads = val()?.parse()?,
            "--report-min" => a.report_min = val()?.parse()?,
            "--save-at-meeting" => a.save_at_meeting = Some(PathBuf::from(val()?)),
            _ => bail!("unexpected argument {k}"),
        }
    }
    Ok(a)
}

fn main() -> Result<()> {
    let args = args()?;
    cubarium_voxel::set_thread_override(args.threads.max(1));
    let cfg = load_config(Path::new(&args.config))?;
    let params = cfg.sim.resolve_sets(&[])?;
    let table = params.fauna.founder(VH).pack.context("the Veilhound has a pack table")?;
    let apart = args.apart.unwrap_or(10.0);
    let size = args.size.unwrap_or(table.pack_size);
    ensure!(apart > 0.0 && size > 0, "--apart and --size must be positive");

    // The flat world: bare soil, `apart` between the dens, three times it round the ring.
    let base = cfg.sim.world.clone();
    let v = base.voxel_m;
    let width = ((3.0 * apart / v).ceil() as u32).max(64);
    let depth = ((DEPTH_M / v).ceil() as u32).max(16);
    let c = Config { width, height: 28, depth, ..base };
    let mut world = World::empty(c.clone());
    let mut edits = Vec::with_capacity((width * depth * (GROUND + 1)) as usize);
    for z in 0..depth {
        for x in 0..width {
            edits.push(CellEdit { x: i64::from(x), y: 0, z, material: Material::Bedrock });
            for y in 1..=GROUND {
                edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world.apply_batch(&edits);
    let flora = Flora::new(params.flora.clone().rescaled_to(v));
    let mut fauna = Fauna::new(params.fauna.clone());

    let mid = f64::from(width) * v * 0.5;
    let den_at = |x_m: f64| Site { x: (x_m / v).floor() as u32, y: GROUND, z: depth / 2 };
    let dens = [den_at(mid - 0.5 * apart), den_at(mid + 0.5 * apart)];
    let mut founded: [Vec<u64>; 2] = [Vec::new(), Vec::new()];
    for (k, den) in dens.iter().enumerate() {
        let heading = if k == 0 { std::f64::consts::FRAC_PI_2 } else { -std::f64::consts::FRAC_PI_2 };
        founded[k] = fauna.found_group(&world, *den, VH, StartingStores::FULL, heading, size);
        ensure!(!founded[k].is_empty(), "group {k} could not be founded at {den:?}");
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    println!(
        "world {}x{}x{} cells at {v} m; dens {apart:.1} m apart at {:?} and {:?}; groups {:?} and {:?}",
        width, c.height, depth, dens[0], dens[1], founded[0], founded[1]
    );
    // Each founder's life left as founded (an introduced adult arrives at a steady
    // population's age: `draw_lifespan_ticks`), against the lineage's median lifespan.
    let left: Vec<String> = founded
        .iter()
        .flatten()
        .filter_map(|&id| fauna.view().animal(id).map(|a| format!("#{id} {:.1}", (a.lifespan_ticks - a.age_ticks) as f64 / (60.0 * f64::from(TICK_HZ)))))
        .collect();
    println!(
        "life left at founding, minutes: {} (median lifespan {:.1} min)",
        left.join(", "),
        params.fauna.founder(VH).core.lifespan_median_s / 60.0
    );

    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::with_threads(args.threads.max(1)));
    let hz = u64::from(TICK_HZ);
    let ticks = |m: f64| (m * 60.0 * hz as f64).round() as u64;
    let (mark_ticks, cap, report) = (ticks(args.mark_min), ticks(args.minutes), ticks(args.report_min).max(1));
    let all: Vec<u64> = founded.iter().flatten().copied().collect();
    let side = |id: u64| if founded[0].contains(&id) { "A" } else if founded[1].contains(&id) { "B" } else { "-" };
    let mut open: BTreeMap<(u64, u64), Event> = BTreeMap::new();
    let mut ended_after_mark = 0usize;
    let mut saved = false;
    let start_tick = sim.world().tick();

    let mut t = 0u64;
    while t < cap {
        sim.step();
        t += 1;
        let tick = sim.world().tick();
        let fauna = sim.fauna();
        let alive = |id: u64| fauna.view().animal(id).is_some();
        // The hounds holding a meeting now, by unordered pair.
        let mut now: BTreeMap<(u64, u64), Vec<(u64, MeetPhase)>> = BTreeMap::new();
        for a in fauna.view().animals.iter().filter(|a| a.founder == Some(VH)) {
            let Some(m) = fauna.hound(a.id).map(|h| h.meet) else { continue };
            let (Some(r), true) = (m.rival, m.phase != MeetPhase::None) else { continue };
            now.entry((a.id.min(r), a.id.max(r))).or_default().push((a.id, m.phase));
        }
        for (&pair, sides) in &now {
            let e = open.entry(pair).or_insert_with(|| Event {
                start: tick,
                a: sides[0].0,
                b: if sides[0].0 == pair.0 { pair.1 } else { pair.0 },
                rung: None,
                yielded: Vec::new(),
                died: Vec::new(),
            });
            for &(id, phase) in sides {
                let rung = match phase {
                    MeetPhase::Display => Some(Rung::Display),
                    MeetPhase::Chase => Some(Rung::Chase),
                    MeetPhase::Fight => Some(Rung::Fight),
                    MeetPhase::Yield => {
                        if !e.yielded.contains(&id) {
                            e.yielded.push(id);
                        }
                        None
                    }
                    MeetPhase::None => None,
                };
                e.rung = e.rung.max(rung);
            }
            if !saved && e.rung.is_some() && e.start - start_tick >= mark_ticks {
                if let Some(dir) = &args.save_at_meeting {
                    save_meeting(&sim, dir, e.a, e.b)?;
                    saved = true;
                }
            }
        }
        let done: Vec<(u64, u64)> = open.keys().filter(|k| !now.contains_key(k)).copied().collect();
        for k in done {
            let mut e = open.remove(&k).expect("an open meeting");
            e.died = [e.a, e.b].into_iter().filter(|&id| !alive(id)).collect();
            let list = |ids: &[u64]| if ids.is_empty() { "nobody".to_string() } else { ids.iter().map(|i| format!("#{i}")).collect::<Vec<_>>().join(" ") };
            println!(
                "meeting: ticks {}..{} (min {:.2}..{:.2}): #{} (group {}) and #{} (group {}); highest rung {}; yielded {}; died {}",
                e.start, tick,
                (e.start - start_tick) as f64 / (60 * hz) as f64, (tick - start_tick) as f64 / (60 * hz) as f64,
                e.a, side(e.a), e.b, side(e.b),
                e.rung.map_or("none (one side yielded at once)", Rung::name),
                list(&e.yielded), list(&e.died),
            );
            if e.start - start_tick >= mark_ticks {
                ended_after_mark += 1;
            }
        }
        if t % report == 0 {
            status(&sim, &founded, t, hz);
        }
        if ended_after_mark >= args.events {
            break;
        }
        if all.iter().all(|&id| !alive(id)) {
            println!("every founded hound is dead");
            break;
        }
    }
    if ended_after_mark < args.events {
        println!("cap: {:.1} min passed with {ended_after_mark} meeting(s) begun after the {:.1} min of marking ended", args.minutes, args.mark_min);
    }
    status(&sim, &founded, t, hz);
    let l = &sim.fauna().view().ledger;
    println!(
        "counters: meetings {} meeting_yields {} meeting_chases {} meeting_fights {} veilhound_strikes {} veilhounds_killed_by_a_hound {} marks_laid {}",
        l.meetings,
        l.meeting_yields,
        l.meeting_chases,
        l.meeting_fights,
        l.strikes_by_founder[VH.index()],
        l.departed_founder(VH, Departure::Killed { by: VH }),
        l.marks_laid,
    );
    let deaths: Vec<String> = Departure::ALL
        .iter()
        .filter_map(|&d| {
            let n = l.departed_founder(VH, d);
            (n > 0).then(|| format!("{d:?} {n}"))
        })
        .collect();
    println!("Veilhound deaths by cause: {}", if deaths.is_empty() { "none".to_string() } else { deaths.join(", ") });
    Ok(())
}

/// The status line: per founding group the hounds alive and asleep, the marks laid, and the
/// nearest distance between a living member of each group (ground, round the ring).
fn status(sim: &Sim, founded: &[Vec<u64>; 2], t: u64, hz: u64) {
    let fauna = sim.fauna();
    let view = fauna.view();
    let wrap = sim.world().config().wrap_m();
    let members = |k: usize| founded[k].iter().filter_map(|&id| view.animal(id)).collect::<Vec<_>>();
    let (a, b) = (members(0), members(1));
    let asleep = |m: &[&cubarium_voxel_fauna::Animal]| m.iter().filter(|x| x.state == State::Asleep).count();
    let nearest = a.iter()
        .flat_map(|x| b.iter().map(move |y| wrap.delta((x.pose.x, x.pose.z), (y.pose.x, y.pose.z))))
        .map(|(dx, dz)| dx.hypot(dz))
        .fold(f64::INFINITY, f64::min);
    println!(
        "status min {:.1}: group A {} alive {} asleep; group B {} alive {} asleep; marks laid {}; nearest A-B {:.1} m; hounds now {}",
        t as f64 / (60 * hz) as f64,
        a.len(), asleep(&a), b.len(), asleep(&b),
        view.ledger.marks_laid, nearest,
        view.animals.iter().filter(|x| x.founder == Some(VH)).count(),
    );
}

/// Save the world at a meeting with a camera framing hounds `a` and `b` (`feed_capture`'s
/// camera file: voxels and degrees), focused between them.
fn save_meeting(sim: &Sim, dir: &Path, a: u64, b: u64) -> Result<()> {
    let view = sim.fauna().view();
    let (Some(x), Some(y)) = (view.animal(a), view.animal(b)) else { return Ok(()) };
    let v = sim.world().config().voxel_m;
    let (dx, dz) = sim.world().config().wrap_m().delta((x.pose.x, x.pose.z), (y.pose.x, y.pose.z));
    let focus = [(x.pose.x + 0.5 * dx) / v, f64::from(GROUND + 1), (x.pose.z + 0.5 * dz) / v];
    let minute = sim.world().tick() / (60 * u64::from(TICK_HZ));
    cubarium_voxel_sim::saved::save(dir, sim.world(), sim.flora(), sim.fauna(), minute).map_err(anyhow::Error::msg)?;
    let camera = format!(
        "{{\"meeting\": {{\"focus\": [{:.2}, {:.2}, {:.2}], \"yaw_deg\": {MAP_YAW_DEG}, \"pitch_deg\": {MAP_PITCH_DEG}, \"across\": {:.1}, \"perspective\": true}}}}\n",
        focus[0], focus[1], focus[2], FILM_ACROSS_M / v
    );
    std::fs::write(dir.join("camera.json"), camera)?;
    println!("saved the meeting of #{a} and #{b} at tick {} to {}", sim.world().tick(), dir.display());
    Ok(())
}
