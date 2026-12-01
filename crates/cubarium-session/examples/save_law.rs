//! Advance one headless arm from a game save, writing whole checkpoints at the
//! requested offsets. A fresh process can resume any checkpoint independently.
//! Arguments: source directory, destination root, threads, then ascending offsets.
use std::path::PathBuf;
use anyhow::{Context, Result, ensure};
use cubarium_session::{SimParams, create, prepare_loaded, store};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let source = PathBuf::from(args.next().context("source save")?);
    let dest = PathBuf::from(args.next().context("destination")?);
    let threads: usize = args.next().context("threads")?.parse()?;
    let offsets = args.map(|s| s.parse::<u64>()).collect::<Result<Vec<_>, _>>()?;
    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let exec = SimParams { threads, ..Default::default() };
    let mut p = prepare_loaded(&exec, &source).map_err(anyhow::Error::msg)?;
    if p.world.config().water_backend != cubarium_voxel::WaterBackend::Cpu {
        p.world.set_water_backend(cubarium_voxel::WaterBackend::Cpu);
    }
    let mut sim = create::ready_sim(p.world, p.flora, p.fauna, p.exec.sim_config());
    let start = sim.world().tick();
    for offset in offsets {
        let end = start.checked_add(offset).context("tick overflow")?;
        ensure!(end >= sim.world().tick(), "checkpoint offsets must increase");
        while sim.world().tick() < end { sim.step(); }
        let (w, f, a) = sim.layers();
        store::save_whole(&dest.join(offset.to_string()), w, f, &a.clone_for_save())?;
        println!("checkpoint +{offset} at tick {end}, {threads} threads");
    }
    Ok(())
}
