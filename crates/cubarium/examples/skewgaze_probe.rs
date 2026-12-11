//! SKEWGAZE-CATCH probe: what a skewgaze perceives and does while rimlings are about.
//!
//! ```text
//! cargo run --release -p cubarium --example skewgaze_probe -- load=DIR seconds=120 [every=10] [threads=8]
//! ```
//!
//! Loads a saved run as `voxel_census load=` does (default heuristics), steps `seconds` of world
//! time and, every `every` ticks, prints one line per skewgaze: its state, latch, reserve, pose,
//! steer layer, the pods on the plane within its sight (flying, settled), the nearest pod by the
//! 3D distance from its mouth (the one its hunt picks) and that pod's plane distance and height
//! difference; then the rimling catches over the window. Measurement only.

use cubarium::voxel::install_founders_with;
use cubarium_voxel_fauna::{Founder, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k).map(str::to_string));
    let dir = get("load=").expect("load=DIR");
    let seconds: f64 = get("seconds=").map_or(120.0, |s| s.parse().expect("seconds="));
    let every: u64 = get("every=").map_or(10, |s| s.parse().expect("every="));
    let threads: usize = get("threads=").map_or(8, |s| s.parse().expect("threads="));
    cubarium_voxel::set_thread_override(threads);
    let driven = cubarium::voxel::policy_founders(&[]);
    let saved = cubarium_voxel_sim::saved::load(std::path::Path::new(&dir), &driven).unwrap_or_else(|e| panic!("load: {e}"));
    let (world, flora, mut fauna, minute) = (saved.world, saved.flora, saved.fauna, saved.minute);
    install_founders_with(&mut fauna, &[]).expect("default heuristic controllers");
    let sg = Founder::Skewgaze;
    let sight = fauna.config().founder(sg).senses.sight_m;
    let t = fauna.config().skewgaze;
    eprintln!(
        "loaded {dir} at minute {minute}: skewgaze {} pods {} heads {} sight {sight} bill_reach {} hunt_light_min {}",
        fauna.view().animals.iter().filter(|a| a.founder == Some(sg)).count(),
        fauna.pods().pods().len(),
        fauna.pods().heads(),
        t.bill_reach_m,
        t.hunt_light_min
    );
    // The pods' heights against the ground and the canopy, once: settled and flying.
    {
        let wv = world.view();
        let mut hist = std::collections::BTreeMap::<(bool, i64), u64>::new();
        for p in fauna.pods().pods() {
            let flying = matches!(p.state, cubarium_voxel_fauna::pods::PodState::Flying { .. });
            let v = wv.config.voxel_m;
            let cx = (p.pos[0] / v).floor() as i64;
            let cz = ((p.pos[2] / v).floor() as i64).rem_euclid(i64::from(wv.config.depth)) as u32;
            let top = ((p.pos[1] / v).floor() as i64 - 1).max(0) as u32;
            let ground = wv.highest_support_in(cx, cz, 0, top).map_or(f64::NAN, |y| f64::from(y + 1) * v);
            let above = ((p.pos[1] - ground) / 0.5).floor() as i64;
            *hist.entry((flying, above)).or_default() += u64::from(p.count);
        }
        eprintln!("pod heads by (flying, height over support below in 0.5 m bins): {hist:?}");
        let mut hosts = std::collections::BTreeMap::<&str, (u64, u64)>::new();
        for p in fauna.pods().pods() {
            let k = match p.state {
                cubarium_voxel_fauna::pods::PodState::Flying { .. } => "flying",
                cubarium_voxel_fauna::pods::PodState::Settled { host: cubarium_voxel_fauna::larva::LarvaHost::Stand(_) } => "stand",
                cubarium_voxel_fauna::pods::PodState::Settled { host: cubarium_voxel_fauna::larva::LarvaHost::Vine(_) } => "vine",
                cubarium_voxel_fauna::pods::PodState::Settled { .. } => "field",
            };
            let e = hosts.entry(k).or_default();
            e.0 += 1;
            e.1 += u64::from(p.count);
        }
        eprintln!("pods (count, heads) by host: {hosts:?}");
        for id in [118u64, 119, 254] {
            if let Some(p) = fauna.pods().get(id) {
                eprintln!("pod {id}: pos {:?} state {:?} count {}", p.pos, p.state, p.count);
            }
        }
    }
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
    let caught0 = sim.fauna().view().ledger.rimling.adults_caught;
    let ticks = (seconds * TICK_HZ as f64).round() as u64;
    let mut prev_target: std::collections::BTreeMap<u64, (u64, f64)> = Default::default();
    // SKEWGAZE-GLEAN: catches per bird (a new catch tick seen at a sample; at most one per cooldown).
    let mut catches: std::collections::BTreeMap<u64, (Option<u64>, u32)> = Default::default();
    for k in 0..ticks {
        sim.step();
        if k % every != 0 {
            continue;
        }
        let fauna = sim.fauna();
        let wv = sim.world().view();
        let ring = f64::from(wv.config.width) * wv.config.voxel_m;
        let wrap = |a: f64, b: f64| {
            let d = (a - b).rem_euclid(ring);
            if d > ring / 2.0 { d - ring } else { d }
        };
        let phase = sim.world().day_phase();
        for a in fauna.view().animals.iter().filter(|a| a.founder == Some(sg)) {
            let h = fauna.config().founder(sg).body_at(a.body).height_m;
            let m = (a.pose.x, a.pose.y_m + 0.5 * h, a.pose.z);
            let (mut nf, mut ns) = (0u32, 0u32);
            let mut best: Option<(f64, f64, f64, u64, bool, u32)> = None;
            for p in fauna.pods().pods() {
                let (dx, dz) = (wrap(p.pos[0], m.0), wrap(p.pos[2], m.2));
                let dp = dx.hypot(dz);
                if dp > sight {
                    continue;
                }
                let flying = matches!(p.state, cubarium_voxel_fauna::pods::PodState::Flying { .. });
                if flying { nf += 1 } else { ns += 1 }
                let dy = p.pos[1] - m.1;
                let d3 = dp.hypot(dy);
                if best.is_none_or(|b| d3 < b.0) {
                    best = Some((d3, dp, dy, p.id, flying, p.count));
                }
            }
            let closing = match (best, prev_target.get(&a.id)) {
                (Some(b), Some(&(id, d))) if id == b.3 => format!("{:+.3}", b.0 - d),
                _ => "new".to_string(),
            };
            if let Some(b) = best {
                prev_target.insert(a.id, (b.3, b.0));
            }
            let loom = fauna.percept(a.id).map_or(-1.0, |p| p.light.looming);
            let ground = a.nesting.patch.map(|p| format!("({:.1},{:.1} r{:.1})", p.x_m, p.z_m, p.r_m)).unwrap_or_default();
            let bestf = best.map_or("-".to_string(), |b| {
                format!("pod {} {} n{} d3 {:.2} plane {:.2} dy {:+.2} closing {closing}", b.3, if b.4 { "fly" } else { "set" }, b.5, b.0, b.1, b.2)
            });
            let bm = fauna.config().founder(sg).core.body_min;
            let e = catches.entry(a.id).or_insert((a.nesting.catch_tick, 0));
            if a.nesting.catch_tick != e.0 {
                *e = (a.nesting.catch_tick, e.1 + 1);
            }
            let gut = fauna.config().founder(sg).gut;
            let pools: Vec<String> = cubarium_voxel_fauna::Food::ALL
                .iter()
                .filter(|f| a.stomach.pools[f.index()].organic > 0.0)
                .map(|f| format!("{f:?}:{:.5}", a.stomach.pools[f.index()].organic))
                .collect();
            println!(
                "  stomach={:.5}/{:.5} (K) {pools:?} glean={:?}",
                a.stomach.organic(),
                gut.capacity(a.body),
                a.nesting.glean,
            );
            println!(
                "  rain_mm_h={:.1} held={:?} lift={:.2} rain_grounded={} emergency={} fuel={:.5} body_min={bm:.4} perch={:?}",
                f64::from(wv.weather.rain_m_per_s) * 3.6e6,
                a.founder_state.held,
                a.founder_state.lift,
                a.mobility.rain_grounded,
                a.emergency,
                a.fuel,
                a.mobility.perch
            );
            println!(
                "t={} ph={phase:.3} id={} st={:?} mode={:?} eat={} res={:.4}/{:.4} pos=({:.2},{:.2},{:.2}) spd={:.2} steer={:?} loom={loom:.2} catch={:?} strike={:?} bill={} ground={ground} pods f{nf} s{ns} | {bestf}",
                fauna.view().tick,
                a.id,
                a.state,
                a.mobility.mode,
                a.eating,
                a.reserve,
                a.body,
                a.pose.x,
                a.pose.y_m,
                a.pose.z,
                a.speed_m_s,
                fauna.steer_of(a.id),
                a.nesting.catch_tick,
                a.nesting.strike,
                a.nesting.bill.is_some(),
            );
        }
    }
    for (id, (_, n)) in &catches {
        eprintln!("bird {id}: {n} catches");
    }
    let c1 = sim.fauna().view().ledger.rimling.adults_caught;
    eprintln!(
        "caught over the window: hunter {:.0} lure {:.0}",
        c1[0].heads - caught0[0].heads,
        c1[1].heads - caught0[1].heads
    );
}
