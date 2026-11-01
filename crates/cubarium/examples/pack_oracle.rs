//! `pack_oracle`: the change-only pack held to the full pack on a real world, every tick,
//! with the sim advancing (`cubarium::sink::gpu::voxel::oracle`). A check, not a test:
//! run it by name after touching the pack.
//!
//! ```text
//! cargo run --release -p cubarium --example pack_oracle -- \
//!     [--config config/desktop/terrarium.toml] [--set 'lighting = "lit"']... \
//!     [--state DIR | --save DIR | --seed 1 --found-ticks 6000] [--px 6] [--ticks 1200] [--shower-at 100]
//!     [--edit-every N] [--snapshot [--sweep N]]
//! ```
//!
//! `--save DIR` loads an app save (`world-N.voxel`, the session store's names) the way the app
//! does, as `pack_profile --save` does, and steps it with the app's sim settings.
//! `--edit-every N` digs a pit and builds a stack every `N` ticks (`pack_profile`'s edits).
//! `--sky-wait-s N` bounds the wait for both packs' sky planes before the first compared tick
//! (default 1800: a CPU bake of a 512² world takes minutes); the wait packs nothing while it waits.
//! `--clear` ends the save's rain event before the first tick (cloud rain is the world's).
//! `--timing` packs the change-only side alone and checks nothing: a CPU timing of the pack.
//! `--snapshot` (RB-PACK) packs the change-only side as the app does, through snapshots of the
//! live world ([`PackOracle::through_snapshots`]), with the config's pore sweep or `--sweep N`.
//! With `CUBARIUM_PACK_LAPS=1` (or the `pack-profile` feature) it also prints the change-only
//! pack's phases.
//!
//! `--state DIR` loads a saved world (`world.voxel` or `world.bin`, `flora.bin`, `fauna.bin`, as
//! `light_capture --state` writes them); without it the world is founded from `--seed`
//! and stepped `--found-ticks` first. The frames follow random legal interleavings
//! (`PackOracle::tick_random`, `--rng SEED`): packs refused while both buffers are read,
//! frames recorded, run and displaced in any order the presenters can make. Prints the
//! first mismatch and exits non-zero, or each pack's CPU time and bricks per tick.

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result, bail};

use cubarium::sink::gpu::voxel::oracle::{Frame, PackOracle};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::{Sim, SimConfig};

fn main() -> Result<()> {
    let mut config = PathBuf::from("config/desktop/terrarium.toml");
    let mut set: Vec<String> = Vec::new();
    let mut state: Option<PathBuf> = None;
    let mut save: Option<PathBuf> = None;
    let mut edit_every: Option<u64> = None;
    let mut snapshot = false;
    let mut sweep: Option<u32> = None;
    let mut timing = false;
    let mut clear = false;
    let mut sky_wait_s: u64 = 1800;
    let (mut seed, mut found_ticks, mut ticks, mut shower_at, mut px) = (1u64, 0u64, 1200u64, None, None);
    let mut rng: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().context("missing value");
        match k.as_str() {
            "--config" => config = v()?.into(),
            "--set" => set.push(v()?),
            "--state" => state = Some(v()?.into()),
            "--save" => save = Some(v()?.into()),
            "--edit-every" => edit_every = Some(v()?.parse::<u64>()?.max(1)),
            "--snapshot" => snapshot = true,
            "--sweep" => sweep = Some(v()?.parse()?),
            "--timing" => timing = true,
            "--clear" => clear = true,
            "--sky-wait-s" => sky_wait_s = v()?.parse()?,
            "--seed" => seed = v()?.parse()?,
            "--found-ticks" => found_ticks = v()?.parse()?,
            "--ticks" => ticks = v()?.parse()?,
            "--shower-at" => shower_at = Some(v()?.parse::<u64>()?),
            "--px" => px = Some(v()?.parse::<u32>()?),
            "--rng" => rng = v()?.parse()?,
            _ => bail!("unknown argument {k}"),
        }
    }
    let mut table: toml::Table = std::fs::read_to_string(&config)?.parse()?;
    for line in &set {
        let s: toml::Table = line.parse()?;
        for (k, v) in s {
            match (table.get_mut(&k), v) {
                (Some(toml::Value::Table(t)), toml::Value::Table(s)) => t.extend(s),
                (_, v) => {
                    table.insert(k, v);
                }
            }
        }
    }
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    if let Some(px) = px {
        cfg.px_per_voxel = px;
    }
    let mut sim = match &save {
        Some(dir) => {
            let p = cubarium_session::prepare_loaded(&cfg.sim, dir).map_err(anyhow::Error::msg)?;
            let mut sim = cubarium_session::create::ready_sim(p.world, p.flora, p.fauna, cfg.sim.sim_config());
            cubarium_session::create::set_water_every(&mut sim, cfg.sim.water_every);
            cubarium_session::create::open_closed_outlet(&mut sim);
            sim
        }
        None => {
            let (world, flora, fauna) = load_or_found(&cfg, seed, found_ticks, state.as_ref())?;
            let mut senses = cubarium_voxel_fauna::Senses::with_cue(fauna.config().cue);
            senses.settle(&world.view(), &flora.view());
            let threads = cubarium_voxel::default_threads();
            Sim::new(world, flora, fauna, SimConfig::with_threads(threads), Some(senses))
        }
    };
    if clear {
        let ended = sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Clear);
        eprintln!("pack_oracle: rain event ended: {ended}");
    }
    // A save carries its own world: the projection and the packs are of its shape.
    cfg.sim.world = sim.world().view().config.clone();
    // RB-PACK-3: the stands whose shading discs cross the torus's z seam (the plant bytes
    // Canopy::own's seam fix changes are theirs; the field's tufts are not counted).
    if cfg.sim.world.wrap().wrap_z {
        let fv = sim.flora().view();
        let d = i64::from(cfg.sim.world.depth);
        let seam = fv
            .stands
            .iter()
            .filter(|s| {
                let z = i64::from(s.site.z);
                fv.layers(s).any(|l| {
                    let r = l.radius_v.max(0.0).floor() as i64;
                    l.cell > 0 && l.optical_depth > 0.0 && (z - r < 0 || z + r >= d)
                })
            })
            .count();
        eprintln!("pack_oracle: {seam} of {} stands cross the z seam", fv.stands.len());
    }
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut o = PackOracle::for_config(&cfg, proj, cubarium::voxel::load_models(&cfg), None);
    if snapshot {
        o = o.through_snapshots(sweep.unwrap_or(cfg.pack.pore_sweep));
    }
    if timing {
        o = o.timing_only();
    }
    let candle = |tick: u64| tick as f64 / f64::from(cubarium_voxel::TICK_HZ);

    // Both packs' sky planes first, so the comparison is whole. P-32: the first tick is
    // packed and checked, then the wait is on the bakes themselves, packing nothing until a
    // plane has landed: on World 5 the CPU bake takes minutes, and packing the world every
    // 5 ms to poll (the old loop) only took cores from it. Bounded by `--sky-wait-s`.
    let started = Instant::now();
    let mut sky_ticks = 0u32;
    loop {
        let w = sim.world();
        o.tick(&w.view(), sim.flora().view(), sim.fauna().view(), candle(w.tick()), Frame::Now)
            .map_err(anyhow::Error::msg)?;
        sky_ticks += 1;
        if timing || !o.light_pending() {
            break;
        }
        loop {
            let left = std::time::Duration::from_secs(sky_wait_s).saturating_sub(started.elapsed());
            if left.is_zero() {
                bail!(
                    "the sky planes never arrived: still pending {:.0} s after the first tick (--sky-wait-s {sky_wait_s}), {sky_ticks} ticks packed",
                    started.elapsed().as_secs_f64()
                );
            }
            if o.wait_sky(left.min(std::time::Duration::from_secs(30))) {
                break;
            }
            eprintln!("pack_oracle: waiting for the sky planes, {:.0} s", started.elapsed().as_secs_f64());
        }
    }
    if !timing {
        eprintln!(
            "pack_oracle: sky planes in {:.1} s after the first tick began ({sky_ticks} ticks packed)",
            started.elapsed().as_secs_f64()
        );
    }
    eprintln!(
        "pack_oracle: tick {} ({:.1} sim min), {} ticks to run",
        sim.world().tick(),
        sim.world().tick() as f64 / 1200.0,
        ticks
    );
    let (mut full_ms, mut delta_ms, mut bricks) = (Vec::new(), Vec::new(), Vec::new());
    let mut whole = 0;
    let mut raining = 0;
    let mut refused = 0;
    let mut phases: Vec<(&'static str, Vec<f64>)> = Vec::new();
    for k in 0..ticks {
        if let Some(n) = edit_every
            && k > 0
            && k % n == 0
        {
            let edits = pit_and_stack(sim.world(), k / n);
            sim.world_mut().apply_batch(&edits);
        }
        if Some(k) == shower_at {
            let ok = sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Shower);
            eprintln!("pack_oracle: a shower forced at tick {k}: {ok}");
        }
        sim.step();
        let w = sim.world();
        raining += usize::from(w.view().is_raining());
        let r = o
            .tick_random(&w.view(), sim.flora().view(), sim.fauna().view(), candle(w.tick()), &mut rng)
            .map_err(|e| anyhow::anyhow!("tick {k} (world tick {}): {e}", w.tick()))?;
        let Some(r) = r else {
            refused += 1;
            continue;
        };
        full_ms.push(r.full_ms);
        delta_ms.push(r.delta_ms);
        let n = delta_ms.len();
        for (name, ms) in &r.phases {
            match phases.iter_mut().find(|(m, _)| m == name) {
                Some((_, v)) => v.push(*ms),
                None => {
                    let mut v = vec![0.0; n - 1];
                    v.push(*ms);
                    phases.push((name, v));
                }
            }
        }
        for (_, v) in &mut phases {
            v.resize(n, 0.0);
        }
        match r.bricks {
            Some(b) => bricks.push(b as f64),
            None => whole += 1,
        }
    }
    let q = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let at = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
        format!("{:.3} / {:.3} / {:.3}", at(0.5), at(0.95), at(1.0))
    };
    println!(
        "pack_oracle: {ticks} ticks match ({raining} raining, {refused} packs refused). median / p95 / max: \
         full pack {} ms, change-only {} ms, bricks {} ({whole} whole-volume uploads), {} styles made",
        q(full_ms),
        q(delta_ms),
        if bricks.is_empty() { "-".into() } else { q(bricks) },
        o.styles_made()
    );
    if !phases.is_empty() {
        println!("change-only pack phases, median / p95 / max (ms; `#` rows are counts):");
        for (name, v) in phases {
            println!("  {name:20} {}", q(v));
        }
    }
    Ok(())
}

/// UPLOAD-RING's terrain edits (`pack_profile --edit-every`): the `n`th dig, a 4×3×4 pit under
/// a column top and a 2×3×2 stone stack on a column eight cells along, at places fixed by `n`.
fn pit_and_stack(world: &World, n: u64) -> Vec<cubarium_voxel::CellEdit> {
    use cubarium_voxel::{CellEdit, Material};
    let view = world.view();
    let (w, h, d) = (view.config.width as u64, view.config.height, view.config.depth as u64);
    let x0 = ((n * 97) % w) as i64;
    let z0 = (8 + (n * 61) % d.saturating_sub(24).max(1)) as u32;
    let top = |x: i64, z: u32| (0..h).rev().find(|&y| view.material_at(x, y, z).is_solid());
    let mut edits = Vec::new();
    if let Some(t) = top(x0, z0) {
        for dz in 0..4 {
            for dx in 0..4 {
                for dy in 0..3u32 {
                    let (x, z) = (x0 + dx, z0 + dz);
                    let Some(y) = t.checked_sub(dy) else { continue };
                    let m = view.material_at(x, y, z);
                    if m.is_solid() && m != Material::Bedrock {
                        edits.push(CellEdit { x, y, z, material: Material::Air });
                    }
                }
            }
        }
    }
    let (x1, z1) = (x0 + 8, z0);
    if let Some(t) = top(x1, z1) {
        for dz in 0..2 {
            for dx in 0..2 {
                for dy in 1..=3u32 {
                    if t + dy < h {
                        edits.push(CellEdit { x: x1 + dx, y: t + dy, z: z1 + dz, material: Material::StoneWall });
                    }
                }
            }
        }
    }
    edits
}

fn load_or_found(cfg: &VoxelConfig, seed: u64, ticks: u64, state: Option<&PathBuf>) -> Result<(World, Flora, Fauna)> {
    if let Some(d) = state {
        // The one safe load: the bodies get their heuristics back, or they rest.
        let s = cubarium_voxel_sim::saved::load(d, &[]).map_err(anyhow::Error::msg)?;
        return Ok((s.world, s.flora, s.fauna));
    }
    let params = params_of(cfg, &[])?;
    let founded = found_habitat(
        &cfg.sim.world,
        &LayerConfig::new(&params, cfg.sim.world.voxel_m),
        params.fauna.founder_counts(),
        Seeds::from(seed),
        false,
    );
    let (world, flora, fauna) = (founded.world, founded.flora, founded.fauna);
    if ticks == 0 {
        return Ok((world, flora, fauna));
    }
    let mut senses = cubarium_voxel_fauna::Senses::with_cue(fauna.config().cue);
    senses.settle(&world.view(), &flora.view());
    let mut sim = Sim::new(world, flora, fauna, SimConfig::with_threads(cubarium_voxel::default_threads()), Some(senses));
    for _ in 0..ticks {
        sim.step();
    }
    Ok((sim.world().clone(), sim.flora().clone(), sim.fauna().clone()))
}
