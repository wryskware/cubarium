//! `render_feed_encode` (RENDER-FEED, RF-ENCODE): times the end state's CPU side on a save.
//! A measurement, not a check.
//!
//! ```text
//! cargo run --release -p cubarium --example render_feed_encode -- --save DIR \
//!     [--config config/desktop/terrarium.toml] [--set 'k = v']... [--dry 60] [--rain 60] \
//!     [--threads 10] [--csv OUT.csv] [--keep-rain] [--serial]
//! ```
//!
//! Loads an app save as `render_delta_count` does (the app's sim settings), ends its rain
//! event (unless `--keep-rain`), then:
//! - **install:** the producer's whole lanes (`FieldFeed::reset_from`), the scene
//!   (`SnapshotCopier::fill_scene`) and the encoder's whole packet (`Encoder::whole_snapshot`);
//! - **dry:** `--dry` ticks; **shower:** the tick after a forced shower
//!   (`force_rain(RainMode::Shower)`); **rain:** `--rain` more ticks. A tick whose world
//!   tick is a multiple of 40 (a plant step) is its own phase, **plant**.
//!
//! Every tick: the session's post (`fill_scene` with the producer, on a pool of `--threads`:
//! the producer's part is `feed fields`) and the encoder (`encode_snapshot`), as the hosted
//! app will run them, one version a tick. Output: CSV, one row a tick, and a summary on
//! stdout: median and p95 per phase of each time and list size.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};

use cubarium::sink::gpu::voxel::encode::{Encoded, Encoder};
use cubarium::sink::gpu::voxel::feed::FieldFeed;
use cubarium::sink::gpu::voxel::snapshot::{PackSnapshot, SnapshotCopier};
use cubarium::voxel::VoxelConfig;

/// One tick's numbers, in [`COLUMNS`] order after the tick and phase.
const COLUMNS: [&str; 24] = [
    "sim_ms",
    "post_ms",
    "feed_ms",
    "terrain_ms",
    "stands_ms",
    "ground_ms",
    "encode_ms",
    "marks_ms",
    "instances_ms",
    "figures_ms",
    // RF-SWITCH 4b: the mark walk's laps, and the process's resident set (MiB).
    "marks_stands_ms",
    "marks_cands_ms",
    "marks_judge_ms",
    "marks_apply_ms",
    "rss_mib",
    "material",
    "water",
    "pore",
    "marks",
    "upserts",
    "removes",
    "rows",
    "shapes",
    "whole_lists",
];

fn sizes(p: &Encoded) -> [f64; 9] {
    let lane = |l: &cubarium::sink::gpu::voxel::feed::Lane| if l.whole { l.vals.len() } else { l.cells.len() } as f64;
    let whole = [p.material.whole, p.fields.water.whole, p.fields.pore.whole, p.marks.whole, p.instances_whole].iter().filter(|&&w| w).count();
    [
        lane(&p.material),
        lane(&p.fields.water),
        lane(&p.fields.pore),
        p.marks.cells.len() as f64,
        p.upserts.len() as f64,
        p.removes.len() as f64,
        p.rows.len() as f64,
        p.shapes.len() as f64,
        whole as f64,
    ]
}

fn part(snap: &PackSnapshot, name: &str) -> f64 {
    snap.copy_parts().iter().find(|p| p.0 == name).map_or(0.0, |p| p.1)
}

fn main() -> Result<()> {
    // The post's parts are timed only with the pack laps on.
    if std::env::var("CUBARIUM_PACK_LAPS").as_deref() != Ok("1") {
        bail!("run with CUBARIUM_PACK_LAPS=1 (the post's parts are timed only then)");
    }
    let mut config = PathBuf::from("config/desktop/terrarium.toml");
    let mut set: Vec<String> = Vec::new();
    let mut save: Option<PathBuf> = None;
    let (mut dry, mut rain, mut threads) = (60usize, 60usize, 10usize);
    let mut csv_path = PathBuf::from("render_feed_encode.csv");
    let (mut keep_rain, mut serial) = (false, false);
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().context("missing value");
        match k.as_str() {
            "--config" => config = v()?.into(),
            "--set" => set.push(v()?),
            "--save" => save = Some(v()?.into()),
            "--dry" => dry = v()?.parse()?,
            "--rain" => rain = v()?.parse()?,
            "--threads" => threads = v()?.parse()?,
            "--csv" => csv_path = v()?.into(),
            "--keep-rain" => keep_rain = true,
            "--serial" => serial = true,
            _ => bail!("unknown argument {k}"),
        }
    }
    let save = save.context("--save DIR is required")?;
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
    let p = cubarium_session::prepare_loaded(&cfg.sim, &save).map_err(anyhow::Error::msg)?;
    let mut sim = cubarium_session::create::ready_sim(p.world, p.flora, p.fauna, cfg.sim.sim_config());
    cubarium_session::create::set_water_every(&mut sim, cfg.sim.water_every);
    cubarium_session::create::open_closed_outlet(&mut sim);
    if !keep_rain {
        let ended = sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Clear);
        eprintln!("render_feed_encode: rain event ended: {ended}");
    }
    cfg.sim.world = sim.world().view().config.clone();
    let lib = cubarium::voxel::load_models(&cfg).context("the baked models (organisms = models)")?;
    let mut enc = Encoder::new(&cfg, lib)?;
    let pool = Arc::new(rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("feed-{i}")).build()?);
    // RF-SWITCH: the encoder's instance compare runs on the same pool, as in the hosted pack
    // (`--serial` times it on one thread, as before).
    if !serial {
        enc.set_pool(Some(pool.clone()));
    }
    let mut feed = FieldFeed::new(pool);
    let mut copier = SnapshotCopier::new(0);
    let mut snap = PackSnapshot::default();
    let clock = |tick: u64| tick as f64 / f64::from(cubarium_voxel::TICK_HZ);
    let c = &cfg.sim.world;
    eprintln!("render_feed_encode: {} x {} x {}; tick {}; {threads} threads", c.width, c.height, c.depth, sim.world().tick());

    // Install: the producer reset (its next fill is whole), the scene with the whole
    // lanes, the whole packet.
    {
        let wv = sim.world();
        let view = wv.view();
        let at = Instant::now();
        feed.reset();
        copier.fill_scene(&view, sim.flora().view(), sim.fauna().view(), &mut feed, &mut snap);
        let post_ms = at.elapsed().as_secs_f64() * 1e3;
        let feed_ms = part(&snap, "feed fields");
        let at = Instant::now();
        let p = enc.whole_snapshot(&mut snap, clock(wv.tick()));
        let encode_ms = at.elapsed().as_secs_f64() * 1e3;
        let z = sizes(&p);
        println!(
            "install: post {post_ms:.1} ms (producer whole {feed_ms:.1} ms), whole encode {encode_ms:.1} ms; material {} water {} pore {} marks {} instances {} rows {} shapes {}",
            z[0], z[1], z[2], z[3], z[4], z[6], z[7]
        );
    }

    let mut csv = std::io::BufWriter::new(std::fs::File::create(&csv_path)?);
    writeln!(csv, "tick,phase,{}", COLUMNS.join(","))?;
    let mut rows: Vec<(&'static str, [f64; 24])> = Vec::new();
    let total = dry + 1 + rain;
    for t in 1..=total {
        if t == dry + 1 {
            let ok = sim.world_mut().force_rain(cubarium_voxel::weather::RainMode::Shower);
            eprintln!("render_feed_encode: a shower forced before tick {t}: {ok}");
        }
        let at = Instant::now();
        sim.step();
        let sim_ms = at.elapsed().as_secs_f64() * 1e3;
        let wv = sim.world();
        let tick = wv.tick();
        let view = wv.view();
        let at = Instant::now();
        copier.fill_scene(&view, sim.flora().view(), sim.fauna().view(), &mut feed, &mut snap);
        let post_ms = at.elapsed().as_secs_f64() * 1e3;
        let at = Instant::now();
        let p = enc.encode_snapshot(&mut snap, clock(tick));
        let encode_ms = at.elapsed().as_secs_f64() * 1e3;
        let phase = if tick % 40 == 0 {
            "plant"
        } else if t <= dry {
            "dry"
        } else if t == dry + 1 {
            "shower"
        } else {
            "rain"
        };
        let z = sizes(&p);
        let row = [
            sim_ms,
            post_ms,
            part(&snap, "feed fields"),
            part(&snap, "copy terrain"),
            part(&snap, "copy stands"),
            part(&snap, "copy ground"),
            encode_ms,
            p.laps[0],
            p.laps[1],
            p.laps[2],
            p.mark_laps[0],
            p.mark_laps[1],
            p.mark_laps[2],
            p.mark_laps[3],
            cubarium::render_meter::rss_bytes().map_or(0.0, |b| b as f64 / (1u64 << 20) as f64),
            z[0],
            z[1],
            z[2],
            z[3],
            z[4],
            z[5],
            z[6],
            z[7],
            z[8],
        ];
        writeln!(csv, "{tick},{phase},{}", row.iter().map(|v| format!("{v:.3}")).collect::<Vec<_>>().join(","))?;
        eprintln!(
            "tick {tick} {phase}: sim {sim_ms:.0} ms, post {post_ms:.1} ms, encode {encode_ms:.1} ms (marks {:.1}: judge {:.1}); water {} pore {} upserts {} marks {}",
            p.laps[0], p.mark_laps[2], z[1], z[2], z[4], z[3]
        );
        rows.push((phase, row));
    }
    csv.flush()?;

    println!("phase,stat,{}", COLUMNS.join(","));
    for phase in ["dry", "shower", "rain", "plant"] {
        let of: Vec<&[f64; 24]> = rows.iter().filter(|r| r.0 == phase).map(|r| &r.1).collect();
        if of.is_empty() {
            println!("{phase},none");
            continue;
        }
        for (stat, q) in [("p50", 0.5), ("p95", 0.95), ("max", 1.0)] {
            let vals: Vec<String> = (0..COLUMNS.len())
                .map(|i| {
                    let mut v: Vec<f64> = of.iter().map(|r| r[i]).collect();
                    v.sort_by(f64::total_cmp);
                    let k = ((v.len() - 1) as f64 * q).round() as usize;
                    format!("{:.2}", v[k])
                })
                .collect();
            println!("{phase},{stat},{}", vals.join(","));
        }
        println!("{phase},n,{}", of.len());
    }
    Ok(())
}
