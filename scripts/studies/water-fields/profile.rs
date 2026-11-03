//! Shared measurement harness staged unchanged into both pinned source commits.
//! No renderer. Weather controls follow the SIM-10X steady-rain probe.
use anyhow::Result;
use cubarium_session::{SimParams, create, prepare_loaded};
use cubarium_voxel::{
    Command,
    profile::{self, Phase, rules},
    weather::RainMode,
};
use cubarium_voxel_fauna::{Departure, Fauna, Food, Founder, TICK_HZ};
use serde_json::json;
use std::{collections::BTreeMap, path::PathBuf, time::Instant};

fn stats(f: &Fauna) -> serde_json::Value {
    let view = f.view();
    let l = view.ledger;
    let snail = Founder::RippleSnail;
    let i = snail.index();
    json!({"thirst_deaths": l.departed_founder(snail, Departure::Desiccation),
        "eggs_laid": l.eggs_laid_by_founder[i], "film_eaten": l.eaten_by_founder_food[i][Food::Film.index()],
        "body_hours": l.alive_ticks_by_founder[i] as f64 / f64::from(TICK_HZ) / 3600.0,
        "snails": view.animals.iter().filter(|a| a.founder == Some(snail)).count()})
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |key: &str| {
        args.iter()
            .find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_owned))
    };
    if let Some(file) = arg("stats") {
        println!("{}", stats(&Fauna::load(&std::fs::read(file)?)?));
        return Ok(());
    }
    let save = PathBuf::from(arg("save").expect("save=DIR"));
    let threads: usize = arg("threads").unwrap_or("10".into()).parse()?;
    let minutes: u64 = arg("minutes").unwrap_or("30".into()).parse()?;
    let rain = arg("rain").unwrap_or("dry".into());
    anyhow::ensure!(rain == "dry" || rain == "steady", "rain=dry|steady");
    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let exec = SimParams {
        threads,
        ..SimParams::default()
    };
    let prepared = prepare_loaded(&exec, &save).map_err(anyhow::Error::msg)?;
    let mut sim = create::ready_sim(
        prepared.world,
        prepared.flora,
        prepared.fauna,
        exec.sim_config(),
    );
    create::set_water_every(&mut sim, exec.water_every);
    create::open_closed_outlet(&mut sim);
    let ticks = 60 * u64::from(TICK_HZ);
    println!(
        "{}",
        json!({"kind":"start", "rain":rain, "threads":threads, "minutes":minutes, "stats": stats(sim.fauna())})
    );
    let checkpoint = PathBuf::from(arg("checkpoint").expect("checkpoint=DIR"));
    cubarium_voxel_sim::staged::instant_check(&sim, 1.0e-6).map_err(anyhow::Error::msg)?;
    let mut act = cubarium_voxel_fauna::act_profile::Window::default();
    for minute in 0..=minutes {
        // minute 0 is the untimed one-minute warmup/liveness segment
        let before: BTreeMap<_, _> = sim
            .fauna()
            .view()
            .animals
            .iter()
            .map(|a| (a.id, (a.pose.x, a.pose.z)))
            .collect();
        profile::reset();
        let at = Instant::now();
        let mut raining = 0;
        for _ in 0..ticks {
            let w = sim.world_mut();
            if rain == "dry" {
                w.force_rain(RainMode::Clear);
            } else if w.weather().mode() == RainMode::Clear {
                // Study water supply, identical in both arms. Never a simulation default.
                if w.config().closed_water_budget && w.atmosphere_m3() < 50.0 {
                    w.apply(Command::AddAtmosphere { volume_m3: 500.0 });
                }
                anyhow::ensure!(
                    w.force_rain(RainMode::Downpour),
                    "steady-rain fixture refused forced rain"
                );
            }
            raining += u64::from(sim.world().weather().mode() != RainMode::Clear);
            sim.step();
        }
        let elapsed = at.elapsed().as_secs_f64();
        cubarium_voxel_sim::staged::instant_check(&sim, 1.0e-6).map_err(anyhow::Error::msg)?;
        let (w, fl, fa) = sim.layers();
        cubarium_voxel_sim::saved::save(&checkpoint, w, fl, fa, sim.world().tick() / ticks)
            .map_err(anyhow::Error::msg)?;

        let moved = sim
            .fauna()
            .view()
            .animals
            .iter()
            .filter(|a| {
                before
                    .get(&a.id)
                    .is_some_and(|p| *p != (a.pose.x, a.pose.z))
            })
            .count();
        anyhow::ensure!(moved > 0, "no animal moved in minute {minute}");
        if rain == "steady" {
            anyhow::ensure!(raining == ticks, "rain fixture lapsed");
        }
        let phases: BTreeMap<_, _> = Phase::ALL
            .into_iter()
            .map(|p| (p.name(), profile::nanos(p) as f64 / ticks as f64 / 1e6))
            .collect();
        let rules: BTreeMap<_, _> = rules::Rule::ALL
            .iter()
            .map(|&r| {
                let [ns, calls, took] = rules::read(r);
                (
                    r.name(),
                    [
                        ns as f64 / ticks as f64 / 1e6,
                        calls as f64 / ticks as f64,
                        took as f64 / ticks as f64,
                    ],
                )
            })
            .collect();
        act.report(minute, ticks);
        println!(
            "{}",
            json!({"kind": if minute == 0 {"warmup"} else {"window"}, "minute":minute,
            "tick_ms":elapsed*1000.0/ticks as f64, "phases":phases, "rules":rules,
            "moved":moved, "raining_ticks":raining, "stats":stats(sim.fauna())})
        );
    }
    Ok(())
}
