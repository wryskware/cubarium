//! FOUND-PEAK's founding comparison: found a world as the app's picker does
//! ([`draw_terrain`] with its feasibility probe, then [`found_terrain`]) and print what was
//! founded: accepted, the animal and stand counts, every placement and one digest of them,
//! so two builds' founding can be diffed. Headless, no GPU.
//! `found_digest [config=FILE.toml] [width=] [height=] [depth=] [seed=1] [threads=4]`
use anyhow::{Result, bail};
use cubarium::voxel::{load_config, params_of};
use cubarium_voxel_sim::found::{LayerConfig, PLACEMENT_TRIES, TerrainFounding, draw_terrain, found_terrain};
use std::hash::{Hash, Hasher};
use std::path::Path;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let get = |k: &str| args.iter().find_map(|a| a.strip_prefix(k));
    let num = |k: &str, d: u64| -> Result<u64> { Ok(get(k).map(str::parse).transpose()?.unwrap_or(d)) };
    let file = get("config=").unwrap_or("config/desktop/terrarium-wide.toml");
    let mut cfg = load_config(Path::new(file))?;
    cfg.sim.world.width = u32::try_from(num("width=", cfg.sim.world.width as u64)?)?;
    cfg.sim.world.height = u32::try_from(num("height=", cfg.sim.world.height as u64)?)?;
    cfg.sim.world.depth = u32::try_from(num("depth=", cfg.sim.world.depth as u64)?)?;
    cfg.sim.world.seed = num("seed=", 1)?;
    let threads = usize::try_from(num("threads=", 4)?)?.max(1);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    cubarium_voxel::water::prepare_pool(threads);
    let params = params_of(&cfg, &[])?;
    let layers = LayerConfig::new(&params, params.world.voxel_m);
    let counts = params.fauna.founder_counts();
    let asked = params.world.seed;
    let start = std::time::Instant::now();
    let terrain = draw_terrain(&params.world, Some(asked), 1, || asked, Some((&layers, counts)), &|| true)
        .map_err(|e| anyhow::anyhow!("no terrain: {e:?}"))?;
    let f = match found_terrain(terrain.world, terrain.seed, &layers, counts, PLACEMENT_TRIES, &()) {
        TerrainFounding::Founded(f) => f,
        TerrainFounding::Refused(why) => bail!("every placement refused: {why:?}"),
        TerrainFounding::Rejected(why) => bail!("terrain rejected: {why}"),
        TerrainFounding::Cancelled => bail!("founding cancelled"),
    };
    let mut digest = std::collections::hash_map::DefaultHasher::new();
    let fv = f.flora.view();
    for a in f.fauna.animals() {
        let line = format!("ANIMAL {} {:?} {:?} {:?} {:.9} {:.9} {:.9}", a.id, a.species, a.founder, a.site, a.pose.x, a.pose.z, a.pose.heading_rad);
        line.hash(&mut digest);
        println!("{line}");
    }
    for s in fv.stands.iter() {
        let line = format!("STAND {} {:?} {:?} {:?} {:.9} {:.9}", s.id, s.species, s.site, s.stage, s.wood, s.foliage);
        line.hash(&mut digest);
        println!("{line}");
    }
    println!(
        // A founded terrain is an accepted one (`mem_audit` prints the same).
        "FOUNDED seconds={:.3} accepted=true seed={} animals={} stands={} digest={:016x}",
        start.elapsed().as_secs_f64(),
        f.seed,
        f.fauna.animals().len(),
        fv.stands.len(),
        digest.finish()
    );
    Ok(())
}
