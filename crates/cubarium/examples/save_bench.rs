//! **SAVE-ZSTD's bench**: how big a save is and how long it takes to write and read, per
//! layer, on a founded and briefly stepped world. CPU only, no windows.
//!
//! `save_bench config=config/desktop/terrarium-wide.toml [width= height= depth=] seed=1
//! threads=8 minutes=1 reps=5 [colonists=N] [out=DIR]`
//!
//! Prints, per layer (`world`, `flora`, `fauna`) and for the whole save (`all`):
//! - `SIZE layer=… raw=BYTES disk=BYTES`, the actual compressed file size;
//! - `TIME layer=… op=encode|decode reps=R min_ms=… median_ms=…`, including compression
//!   or decompression, each rep timed alone. With `out=DIR`, whole-save `save|load`
//!   timings include file I/O as well.
//!
//! `colonists=N` places up to N colonists with the god tool ([`Sim::spawn_colonist`]) on dry
//! faces spread over the map before stepping, so the colony layer's save extension holds state.
//! `out=DIR` also writes the three layers there (`world.bin`, `flora.bin`, `fauna.bin`).
//! Run through labd and `scripts/run-study.py`.
use anyhow::{Context, Result, bail};
use cubarium::voxel::{load_config, params_of};
use cubarium_voxel::{World, savefile};
use cubarium_voxel_fauna::Senses;
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::found::{LayerConfig, Seeds, found};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::path::Path;
use std::time::Instant;

/// Each of `reps` runs of `f` timed alone, ms: `(min, median)`.
fn timed<T>(reps: usize, mut f: impl FnMut() -> T) -> (f64, f64, T) {
    let mut ms = Vec::with_capacity(reps);
    let mut last = None;
    for _ in 0..reps {
        let t = Instant::now();
        let v = std::hint::black_box(f());
        ms.push(t.elapsed().as_secs_f64() * 1e3);
        last = Some(v);
    }
    ms.sort_by(f64::total_cmp);
    (ms[0], ms[ms.len() / 2], last.expect("at least one rep"))
}

/// Up to `n` colonists on dry support faces spread over the map (a fixed stride, so both arms
/// of an A/B place the same ones).
fn place_colonists(sim: &mut Sim, n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let faces: Vec<(u32, u32, u32)> = {
        let world = sim.world();
        let c = world.config();
        let view = world.view();
        let mut out = Vec::new();
        for z in 0..c.depth {
            for x in 0..c.width {
                let Some(s) = cubarium_voxel_flora::highest_support(&view, i64::from(x), z) else { continue };
                if s.y + 1 >= c.height || view.free[c.index(i64::from(x), s.y + 1, z)] > 1e-6 {
                    continue;
                }
                out.push((x, s.y, z));
            }
        }
        out
    };
    let stride = (faces.len() / (4 * n).max(1)).max(1);
    let mut placed = 0;
    for (k, &(x, y, z)) in faces.iter().step_by(stride).enumerate() {
        if placed >= n {
            break;
        }
        if sim.spawn_colonist(At::Face { x, y, z }, (k % 6) as f64).is_ok() {
            placed += 1;
        }
    }
    placed
}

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
    let threads = usize::try_from(num("threads=", 8)?)?.max(1);
    let reps = usize::try_from(num("reps=", 5)?)?.max(1);
    let colonists = usize::try_from(num("colonists=", 0)?)?;
    let minutes = get("minutes=").unwrap_or("1").parse::<f64>()?;
    if !minutes.is_finite() || minutes < 0.0 {
        bail!("minutes must be finite and nonnegative");
    }
    let ticks = (minutes * 60.0 / cubarium_voxel::DT).ceil() as u64;
    cubarium_voxel_sim::prepare_compute_pool(threads);
    cubarium_voxel::water::prepare_pool(threads);
    println!(
        "BENCH {}x{}x{} seed={} minutes={minutes} ticks={ticks} threads={threads} reps={reps} colonists={colonists} config={file}",
        cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, cfg.sim.world.seed
    );
    let start = Instant::now();
    let params = params_of(&cfg, &[])?;
    let layers = LayerConfig::new(&params, params.world.voxel_m);
    let made = found(&params.world, &layers, params.fauna.founder_counts(), Seeds::Asked(params.world.seed), false);
    let mut senses = Senses::new();
    senses.settle(&made.world.view(), &made.flora.view());
    let mut sim = Sim::new(made.world, made.flora, made.fauna, SimConfig::with_threads(threads), Some(senses));
    let placed = place_colonists(&mut sim, colonists);
    for _ in 0..ticks {
        sim.step();
    }
    println!(
        "WORLD seconds={:.1} tick={} animals={} stands={} colonists_placed={placed}",
        start.elapsed().as_secs_f64(),
        sim.world().tick(),
        sim.fauna().animals().len(),
        sim.flora().view().stands.len()
    );

    let (world, flora, fauna) = (sim.world(), sim.flora(), sim.fauna());
    let (we_min, we_med, wb) = timed(reps, || savefile::compress(&world.save()));
    let (fe_min, fe_med, fb) = timed(reps, || savefile::compress(&cubarium_voxel_flora::snapshot::encode(flora)));
    let (ae_min, ae_med, ab) = timed(reps, || savefile::compress(&fauna.save()));
    let (wd_min, wd_med, w2) = timed(reps, || World::load(&wb).expect("the world reads back"));
    let (fd_min, fd_med, _) =
        timed(reps, || cubarium_voxel_flora::snapshot::decode_in_world(&fb, &w2).expect("the plants read back"));
    let (ad_min, ad_med, _) = timed(reps, || cubarium_voxel_sim::saved::decode_fauna(&ab).expect("the animals read back"));
    let mut total = (0usize, 0usize);
    for (layer, bytes) in [("world", &wb), ("flora", &fb), ("fauna", &ab)] {
        let raw = savefile::decompress(bytes)?.len();
        total.0 += raw;
        total.1 += bytes.len();
        println!("SIZE layer={layer} raw={raw} disk={}", bytes.len());
    }
    println!("SIZE layer=all raw={} disk={} level={}", total.0, total.1, savefile::LEVEL);
    for (layer, op, min, med) in [
        ("world", "encode", we_min, we_med),
        ("flora", "encode", fe_min, fe_med),
        ("fauna", "encode", ae_min, ae_med),
        ("all", "encode", we_min + fe_min + ae_min, we_med + fe_med + ae_med),
        ("world", "decode", wd_min, wd_med),
        ("flora", "decode", fd_min, fd_med),
        ("fauna", "decode", ad_min, ad_med),
        ("all", "decode", wd_min + fd_min + ad_min, wd_med + fd_med + ad_med),
    ] {
        println!("TIME layer={layer} op={op} reps={reps} min_ms={min:.2} median_ms={med:.2}");
    }
    if let Some(dir) = get("out=") {
        let dir = Path::new(dir);
        std::fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
        let (min, med, ()) = timed(reps, || {
            for (name, bytes) in [
                ("world.bin", savefile::compress(&world.save())),
                ("flora.bin", savefile::compress(&cubarium_voxel_flora::snapshot::encode(flora))),
                ("fauna.bin", savefile::compress(&fauna.save())),
            ] {
                std::fs::write(dir.join(name), bytes).expect("writing benchmark layer");
            }
        });
        println!("TIME layer=all op=save reps={reps} min_ms={min:.2} median_ms={med:.2}");
        let (min, med, loaded) = timed(reps, || cubarium_voxel_sim::saved::load(dir, &[]));
        loaded.map_err(anyhow::Error::msg)?;
        println!("TIME layer=all op=load reps={reps} min_ms={min:.2} median_ms={med:.2}");
    }
    Ok(())
}
