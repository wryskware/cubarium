//! LS-NURSE trace: every loftstrider calf beside its mother, from a saved run.
//!
//! ```text
//! cargo run --release -p cubarium --example ls_nurse_trace -- load=DIR minutes=180 out=DIR \
//!     [every_s=30] [threads=4] [max_age_s=14400] [set=PATH=VALUE ...]
//! ```
//!
//! Loads a saved run (a staged checkpoint), applies `set=`s over its own configs as
//! `voxel_census load= set=` does, installs the default heuristics and steps `minutes`. Every
//! `every_s` simulated seconds it writes one row per loftstrider that knows its mother and is
//! younger than `max_age_s` to `out/calves.csv`: its age, its distance to its mother (ground
//! and 3D; empty when she is gone), its body over the adult's (`body_max`), its reserve over its
//! cap, its mother's reserve over hers, whether it is a dependent (nursing) young, the layer that
//! steered it, and the lineage's milk given and received so far this run (the ledger's
//! `nursed_*`, cumulative from the load). `out/status` holds the minute reached (liveness),
//! `out/DONE` is written at the end.
//!
//! Liveness: after the first simulated minute it checks that some animal moved, and stops with
//! `out/FAILED` if none did. Measurement only: it changes nothing in the run.

use cubarium::voxel::install_founders_with;
use cubarium_voxel_fauna::{Founder, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::io::Write;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k).map(str::to_string));
    let dir = get("load=").expect("load=DIR");
    let out = PathBuf::from(get("out=").expect("out=DIR"));
    let minutes: f64 = get("minutes=").map_or(180.0, |s| s.parse().expect("minutes="));
    let every_s: f64 = get("every_s=").map_or(30.0, |s| s.parse().expect("every_s="));
    let max_age_s: f64 = get("max_age_s=").map_or(4.0 * 3600.0, |s| s.parse().expect("max_age_s="));
    let threads: usize = get("threads=").map_or(4, |s| s.parse().expect("threads="));
    cubarium_voxel::set_thread_override(threads);
    std::fs::create_dir_all(&out).expect("out dir");

    let driven = cubarium::voxel::policy_founders(&[]);
    let saved = cubarium_voxel_sim::saved::load(std::path::Path::new(&dir), &driven).unwrap_or_else(|e| panic!("load: {e}"));
    let (world, mut flora, mut fauna, minute0) = (saved.world, saved.flora, saved.fauna, saved.minute);
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=").map(str::to_string)).collect();
    if !sets.is_empty() {
        let loaded = cubarium_voxel_sim::params::Params::over_loaded(world.config().clone(), flora.config(), fauna.config().clone(), &sets)
            .unwrap_or_else(|e| panic!("the parameter set: {e}"));
        flora.replace_config(loaded.flora.clone()).unwrap_or_else(|e| panic!("set= flora: {e}"));
        fauna.replace_config(loaded.params.fauna.clone()).unwrap_or_else(|e| panic!("set= fauna: {e}"));
    }
    install_founders_with(&mut fauna, &[]).expect("default heuristic controllers");
    let n = fauna.config().founder(Founder::Loftstrider).nursing;
    eprintln!("loaded {dir} at minute {minute0}: animals {}; sets {sets:?}; loftstrider nursing {n:?}", fauna.view().animals.len());
    let ring = world.config().wrap_m();
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());

    let mut csv = std::io::BufWriter::new(std::fs::File::create(out.join("calves.csv")).expect("calves.csv"));
    writeln!(
        csv,
        "minute,calf,mother,age_s,mother_alive,dist_m,dist3d_m,calf_size,calf_reserve_frac,mother_reserve_frac,dependent,steer,milk_given,milk_received"
    )
    .unwrap();
    let ls = Founder::Loftstrider.index();
    let ticks = (minutes * 60.0 * TICK_HZ as f64).round() as u64;
    let every = ((every_s * TICK_HZ as f64).round() as u64).max(1);
    let minute_ticks = 60 * TICK_HZ as u64;
    let poses0: Vec<(u64, f64, f64)> = sim.fauna().view().animals.iter().map(|a| (a.id, a.pose.x, a.pose.z)).collect();
    for t in 1..=ticks {
        sim.step();
        let minute = minute0 as f64 + t as f64 / minute_ticks as f64;
        if t == minute_ticks {
            let moved = sim.fauna().view().animals.iter().any(|a| poses0.iter().any(|&(id, x, z)| id == a.id && ((a.pose.x - x).abs() > 0.05 || (a.pose.z - z).abs() > 0.05)));
            if !moved {
                std::fs::write(out.join("FAILED"), "liveness: no animal moved in the first minute\n").ok();
                eprintln!("liveness failed: no animal moved");
                std::process::exit(2);
            }
        }
        if t % minute_ticks == 0 {
            std::fs::write(out.join("status"), format!("{minute:.0}\n")).ok();
        }
        if t % every != 0 {
            continue;
        }
        let fauna = sim.fauna();
        let config = fauna.config();
        let view = fauna.view();
        let (given, received) = (view.ledger.nursed_given_by_founder[ls], view.ledger.nursed_received_by_founder[ls]);
        for (i, a) in view.animals.iter().enumerate() {
            if a.founder != Some(Founder::Loftstrider) {
                continue;
            }
            let Some(mid) = a.mother else { continue };
            let age_s = a.age_ticks as f64 / TICK_HZ as f64;
            if age_s > max_age_s {
                continue;
            }
            let core = cubarium_voxel_fauna::effective_config(config, a);
            let cap = core.reserve_of(a.body).max(1e-12);
            let m = view.animal(mid);
            let (alive, d, d3, mres) = match m {
                Some(m) => {
                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (m.pose.x, m.pose.z));
                    let mcap = cubarium_voxel_fauna::effective_config(config, m).reserve_of(m.body).max(1e-12);
                    (1, format!("{:.3}", dx.hypot(dz)), format!("{:.3}", dx.hypot(dz).hypot(m.pose.y_m - a.pose.y_m)), format!("{:.4}", m.reserve / mcap))
                }
                None => (0, String::new(), String::new(), String::new()),
            };
            writeln!(
                csv,
                "{minute:.2},{},{mid},{age_s:.0},{alive},{d},{d3},{:.4},{:.4},{mres},{},{:?},{given:.3},{received:.3}",
                a.id,
                a.body / core.body_max.max(1e-12),
                a.reserve / cap,
                u8::from(cubarium_voxel_fauna::nurse::dependent(fauna, i)),
                fauna.steer_of(a.id),
            )
            .unwrap();
        }
    }
    csv.flush().unwrap();
    std::fs::write(out.join("DONE"), format!("ok: {minutes} min from minute {minute0}\n")).ok();
}
