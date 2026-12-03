//! `hosted_vram` (RF-VRAM): **where the hosted app's video memory goes**, headless. The real
//! hosted path runs a saved world as `hosted_capture` does ([`live`]); a sampler thread reads the
//! shared device's allocator report every millisecond, so the peak and what held it are caught,
//! not only the steady state. Phases: the install, the first free frame, `--settle` seconds at
//! the first size, then each `--resize` size in turn (`--hold` seconds each).
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example hosted_vram -- \
//!     --save DIR [--width 3840 --height 2160] [--resize 2560x1440,3840x2160] [--settle 20] \
//!     [--hold 10] [--out report.json] [--top 40] [--run 30 --light-frame] [--sun terrain] \
//!     [--orbit-distance 947]
//! ```
//!
//! BENCH-DIST: `--orbit-distance V` sets the free camera V voxels from its focus once the free
//! view opens (the opening distance moved with CAM-ZOOM: World 5 opened at 947, now 139). The
//! `LIGHT_FRAME`, `COUNT_FRAME` and `PLANT_ORBIT` lines carry `distance` (used),
//! `opening_distance`, `asked_distance` and `eye_lift` (the ground clearance's lift, 0 if idle).
//!
//! STEP4-MEASURE: with `--run` and `--light-frame` it also prints one `LIGHT_FRAME {json}`
//! line after the run: the passes' mean GPU ms over the run's free frames (the plant pass
//! split into visibility and shade), then one counted frame (`Hosted::free_count_next`:
//! texels, listed pixels, sun queries by pass, probes, plant fragments, samples and
//! texels), taken after the timed frames so counting never weighs on their times.
//! `--shadow V` (SHADOW-LOOK) draws variant V of `hosted_capture/shadow.rs` instead.
//! Without an override, plant and far-cover captures use the filtered map, and temporal
//! and one-light captures use the traced sun, as do plant orbit counts and replays.
//! `--sun terrain` draws with the timing-only terrain sun (`SunPath::HardwareTerrain`:
//! plants, logs and interim animals cast no shade) to price the plant march.
//!
//! Prints, per phase, the allocator's live and reserved bytes and its allocations by label
//! (count, bytes), largest first; then the peak and the labels held at it. `--out` writes the
//! same as JSON. It uses only the hosted API main had before RF-SWITCH and the shared device
//! ([`cubarium::sink::gpu::voxel::warm::shared_gpu`]), so it builds on either side.
// The counted frame is one `json!` object of many fields: more than the default expansion depth.
#![recursion_limit = "256"]
#[path = "hosted_capture/live.rs"]
mod live;
#[path = "hosted_capture/shadow.rs"]
mod shadow;
#[path = "hosted_capture/temporal.rs"]
mod temporal;
#[path = "hosted_capture/plant_quads.rs"]
mod plant_quads;
#[path = "hosted_capture/far_cover.rs"]
mod far_cover;
#[path = "hosted_capture/one_light.rs"]
mod one_light;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use cubarium_voxel::World;
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use live::Live;
use serde_json::json;

#[derive(Parser)]
#[command(about = "The hosted app's video memory by label, its peak and what held it")]
struct Args {
    #[arg(long, default_value = "config/desktop/terrarium-wide.toml")]
    config: PathBuf,
    #[arg(long)]
    save: PathBuf,
    #[arg(long, default_value_t = 3840)]
    width: u32,
    #[arg(long, default_value_t = 2160)]
    height: u32,
    /// Sizes to switch to after the settle, in order (`WxH`).
    #[arg(long, value_delimiter = ',')]
    resize: Vec<String>,
    #[arg(long, default_value_t = 20.0)]
    settle: f64,
    #[arg(long, default_value_t = 10.0)]
    hold: f64,
    #[arg(long, default_value_t = 40)]
    top: usize,
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long)]
    no_warm: bool,
    /// Seconds of the world running (speed 1, a downpour, the camera orbiting 12 degrees a
    /// second) after the resizes; prints each label's largest reading over them.
    #[arg(long, default_value_t = 0.0)]
    run: f64,
    /// The fine models on, as the app's Settings default has them (`FINE_DEFAULT`).
    #[arg(long)]
    fine: bool,
    /// Use the single-sample mesh primary. The bench config sets plant supersampling to one.
    #[arg(long)]
    one_sample: bool,
    /// Select the full-size four-sample reference independently of the configured scale.
    #[arg(long, conflicts_with_all = ["one_sample", "taa"])]
    four_samples: bool,
    /// Omit the fine models (enabled in the app).
    #[arg(long, conflicts_with = "fine")]
    no_fine: bool,
    /// Reuse plant quad corners in the visibility pass (the default).
    #[arg(long, conflicts_with = "non_indexed_plant_quads")]
    indexed_plant_quads: bool,
    /// Draw plant quads without indices for comparison.
    #[arg(long)]
    non_indexed_plant_quads: bool,
    /// Run the development temporal resolve at one terrain sample.
    #[arg(long)]
    taa: bool,
    /// Directory for temporal comparison media, with camera poses supplied separately.
    #[arg(long, requires = "cameras")]
    taa_capture: Option<PathBuf>,
    #[arg(long)]
    cameras: Option<PathBuf>,
    #[arg(long, value_enum, default_value = "all")]
    proof: temporal::Proof,
    /// Print the work counters from a paused, stationary view without a timed run.
    #[arg(long)]
    count_only: bool,
    /// Count four fixed quarter turns of the benchmark orbit on one paused feed.
    #[arg(long)]
    plant_orbit_count: bool,
    /// Compare the counted frame with the original terrain and figure walks on the same feed.
    /// Prime animal coverage at the preceding pose of the 12 degrees/sec, 60 fps orbit.
    #[arg(long, requires = "plant_orbit_count")]
    vine_depth_check: bool,
    /// Arms for the orbit count or far capture. In the count, `cells` uses non-indexed
    /// quads, `indexed` uses indexed quads, and `far<PX>` accepts `-indexed`, `-fill`
    /// and `-band<B>`. The capture uses the same quad mode for every arm.
    #[arg(long, value_delimiter = ',', default_value = "cells,indexed")]
    orbit_arms: Vec<String>,
    /// FAR-COVER-2: the far level of the plant cells at this handover (render pixels of a
    /// voxel's edge), from the install on (`--far-band`, `--far-fill`, `--far-budget`).
    #[arg(long)]
    far_cover: Option<f32>,
    #[arg(long, default_value_t = 0.5)]
    far_band: f32,
    #[arg(long)]
    far_fill: bool,
    #[arg(long, default_value_t = 256)]
    far_budget: u32,
    /// FAR-COVER-2: stills, crops and picks of `--orbit-arms` at the supplied camera poses.
    #[arg(long, requires = "cameras")]
    far_capture: Option<PathBuf>,
    /// With `--far-capture`: the far orbit film of the arms in place of the stills.
    #[arg(long)]
    far_film: bool,
    /// Paired cell / indexed-cell stills at the supplied camera poses.
    #[arg(long, requires = "cameras")]
    plant_capture: Option<PathBuf>,
    /// Record the paired far orbit film in place of the three stills.
    #[arg(long, requires = "plant_capture")]
    plant_film: bool,
    /// STEP4-MEASURE: print the run's `LIGHT_FRAME` line (pass means and one counted frame).
    #[arg(long)]
    light_frame: bool,
    /// Replay the same paused World 5 close view throughout the timing window.
    #[arg(long, requires = "light_frame")]
    frozen_vines: bool,
    /// Compare terrain lighting on one frozen hosted frame using close/mid/far cameras from JSON.
    #[arg(long, requires_all = ["light_frame", "out"])]
    one_light_cameras: Option<PathBuf>,
    /// Proof to run on the frozen world. Only the times arm records pass times.
    #[arg(long, value_enum, value_delimiter = ',', default_value = "pictures")]
    one_light_proof: Vec<one_light::Proof>,
    /// ONE-LIGHT-4: the edge proof's crop and frames: x,y,width,height,first,count (pixels of
    /// the asked size; frames of the far orbit at 12 degrees a second, 60 a second).
    #[arg(long, value_delimiter = ',')]
    one_light_crop: Vec<u32>,
    /// Compare main's plant shaders (in DIR/main) against this build on one locked GPU snapshot.
    #[arg(long)]
    plant_replay: Option<PathBuf>,
    #[arg(long, default_value = "middle")]
    replay_zoom: String,
    /// Body-cube sun path to measure.
    #[arg(long, value_enum)]
    figure_sun: Option<live::FigureSunArg>,
    /// STEP4-MEASURE: `app` (the app's sun) or `terrain` (the terrain alone in hardware:
    /// timing only, a different picture).
    #[arg(long, default_value = "app")]
    sun: String,
    /// Development sun path, e.g. map_all or map_plants_coarse_1024.
    #[arg(long)]
    shadow: Option<String>,
    /// SHADOW-LOOK: after the settle, time these variants interleaved in one process (each
    /// `V` or `V@WxH`, drawn at that size), `--cycles` rounds of `--window` seconds each, the
    /// world running as `--run` runs it; one `SHADOW_CYCLE` line. Interleaving keeps a load
    /// another process puts on the card the same across the variants.
    #[arg(long, value_delimiter = ',')]
    shadow_cycle: Vec<String>,
    #[arg(long, default_value_t = 2)]
    cycles: u32,
    #[arg(long, default_value_t = 4.0)]
    window: f64,
    /// BENCH-DIST: the free camera's distance from its focus (voxels), set once the free view
    /// opens and before anything is measured, as the wheel sets it (held to ZOOM_MIN..ZOOM_MAX),
    /// so `--run`, `--light-frame`, `--count-only`, `--plant-orbit-count` and the shadow cycle
    /// measure that view rather than the opening one. Unset: the opening view, as before.
    #[arg(long)]
    orbit_distance: Option<f32>,
}

/// BENCH-DIST: the free camera's distance as the host opened it and as asked (`--orbit-distance`).
#[derive(Clone, Copy)]
struct Distance {
    opening: f32,
    asked: Option<f32>,
}

impl Distance {
    /// After the first free frame: read the opening distance and, if one is asked, set it through
    /// the free camera's zoom ([`cubarium::sink::gpu::voxel::hosted::Hosted::free_zoom`], the
    /// wheel's own step, clamped there to ZOOM_MIN..ZOOM_MAX), then let the drawn camera ease
    /// onto it.
    fn open(live: &mut Live, asked: Option<f32>) -> Result<Distance> {
        let opening = live.host.free_camera().context("no free camera after the first frame")?.zoom;
        if let Some(d) = asked {
            anyhow::ensure!(d.is_finite() && d > 0.0, "--orbit-distance takes a positive number of voxels, not {d}");
            live.host.free_zoom(d / opening);
            let start = Instant::now();
            loop {
                live.drain();
                let want = live.host.free_camera().context("no free camera")?.zoom;
                if live.host.free_shown_camera().is_some_and(|c| (c.zoom / want - 1.0).abs() < 1e-4) { break; }
                anyhow::ensure!(start.elapsed() < Duration::from_secs(30), "the camera never reached {want} voxels");
                std::thread::sleep(Duration::from_millis(2));
            }
            eprintln!("hosted_vram: orbit distance {} voxels (asked {d}, opening {opening})",
                live.host.free_camera().map_or(f32::NAN, |c| c.zoom));
        }
        Ok(Distance { opening, asked })
    }

    /// The distance fields of a JSON line: the drawn camera's distance now (`distance`, else the
    /// asked camera's), the eye's lift by the ground clearance (`eye_lift`: how far the drawn
    /// focus sits from the asked one, 0 when the clearance does not act), the opening distance
    /// and the asked one (`null` without `--orbit-distance`).
    fn json(self, live: &Live) -> serde_json::Value {
        let asked_cam = live.host.free_camera();
        let shown = live.host.free_shown_camera().or(asked_cam);
        let lift = match (shown, asked_cam) {
            (Some(a), Some(b)) => (0..3).map(|i| (a.focus[i] - b.focus[i]).powi(2)).sum::<f32>().sqrt(),
            _ => f32::NAN,
        };
        json!({"distance": shown.map(|c| c.zoom), "eye_lift": lift, "opening_distance": self.opening,
            "asked_distance": self.asked})
    }

    /// Merge [`Self::json`]'s fields into the object `v`.
    fn add_to(self, live: &Live, v: &mut serde_json::Value) {
        if let (Some(o), serde_json::Value::Object(d)) = (v.as_object_mut(), self.json(live)) {
            o.extend(d);
        }
    }
}

/// One counted frame as JSON (`WorkCounts`' fields by name).
fn counts_json(c: &cubarium_gpu::wgpu_backend::render_core::WorkCounts) -> serde_json::Value {
    let mut counts = json!({
        "temporal_pixels": c.temporal_reads[0], "temporal_fact_taps": c.temporal_reads[1],
        "temporal_coverage_reads": c.temporal_reads[2], "temporal_neighbour_colours": c.temporal_reads[3],
        "temporal_colour_taps": c.temporal_reads[4], "temporal_cold": c.temporal_reads[5],
        "image_aa_lanes": c.image_aa_reads,
        "scene_draws": c.scene_draws,
        "main": c.main, "main_stamped": c.main_stamped, "listed": c.listed, "shade_suns": c.shade_suns,
        "group_reads": c.group_reads, "vine_pixels": c.vine_pixels, "vine_walks": c.vine_walks,
        "fine_vine_pixels": c.fine_vine_pixels,
        "vine_compacted_pixels": c.vine_compacted_pixels, "vine_dispatches": c.vine_dispatches,
        "vine_steps": c.vine_steps,
        "shade_read_study": std::env::var("CUBARIUM_SHADE_READS").as_deref() == Ok("1"),
        "vine_walk_reads": c.vine_walk_reads, "terrain_map_reads": c.terrain_map_reads,
        "terrain_sun_steps": c.terrain_sun_steps, "figure_vine_walks": c.figure_vine_walks,
        "figure_vine_steps": c.figure_vine_steps, "figure_vine_reads": c.figure_vine_reads,
        "figure_vine_requests": c.figure_vine_requests,
        "one_light_pixels": c.one_light_pixels, "representative_reads": c.representative_reads, "one_light_blend": c.one_light_blend, "one_light_mixed": c.one_light_mixed,
        "other": c.other, "other_stamped": c.other_stamped, "reused": c.reused, "capped_px": c.capped_px,
        "borrowed": c.borrowed, "fallback": c.fallback, "shaded": c.shaded, "probes": c.probes,
        "probes_lost": c.probes_lost, "probes_reused": c.probes_reused, "jobs": c.jobs, "extra_suns": c.extra_suns,
        "plant_statistics": c.plant_statistics, "plant_census_cells": c.plant_census_cells,
        "plant_census_fragments": c.plant_census_fragments, "plant_certified_fragments": c.plant_certified_fragments,
        "far_blocks": c.far_blocks, "far_overflow": c.far_overflow, "far_blocks_by_px": c.far_blocks_by_px,
        "far_voxels": c.far_voxels, "far_frags": c.far_frags, "far_written": c.far_written, "far_filled": c.far_filled,
        "plant_frags": c.plant_frags, "plant_written": c.plant_written, "plant_pixels": c.plant_pixels,
        "plant_neighbour_frags": c.plant_neighbour_frags, "plant_terrain_frags": c.plant_terrain_frags,
        "plant_depth_writes": c.plant_depth_writes, "plant_write_limit_samples": c.plant_write_limit_samples,
        "plant_laps": c.life.plant_laps, "plant_hole_free_frags": c.plant_hole_free_frags,
        "plant_samples": c.plant_samples, "plant_hidden": c.plant_hidden, "plant_texels": c.plant_texels,
        "plant_suns": c.plant_suns, "plant_shown": c.plant_shown, "mesh_laps": c.mesh_laps, "glyph_laps": c.glyph_laps,
        "plant_cells": c.life.plant_cells, "plant_instances": c.life.plant_instances,
        "figure_draws": c.life.figure_draws, "figure_instances": c.life.figure_instances,
        "figure_frags": c.figure_frags, "figure_suns": c.figure_suns,
        "figure_cube_suns": c.figure_cube_suns,
        "hardware_sun": c.hardware_sun, "water_pixels": c.water.pixels, "water_traces": c.water.traces,
    });
    // PLANT-WHY: what bounds the plant passes (the visibility pass's draws, vertices and
    // pipeline statistics as the timed frames draw it; the light jobs and their sun queries).
    let plant_why = json!({
        "plant_draws": c.life.plant_draws, "plant_vertices": c.life.plant_vertices,
        "plant_instances_by_lap": c.plant_instances_by_lap.to_vec(),
        "plant_jobs_listed": c.plant_jobs_listed, "plant_job_suns": c.plant_job_suns,
        "plant_self_lit": c.plant_self_lit,
        "plant_stats": c.plant_stats.map(|s| json!({
            "vertices": s.vertices, "primitives_in": s.primitives_in,
            "primitives_out": s.primitives_out, "fragments": s.fragments,
        })),
    });
    if let (Some(all), serde_json::Value::Object(more)) = (counts.as_object_mut(), plant_why) {
        all.extend(more);
    }
    // FIGURE-WHY: what bounds the animal pass (its draws and instances by kind and distance,
    // what it left out, its uploads and layers, and its pipeline statistics as the timed
    // frames draw it, the body cubes' and the fine models' apart).
    let stats = |s: cubarium_gpu::wgpu_backend::render_core::plant_why::PlantStats| json!({
        "vertices": s.vertices, "primitives_in": s.primitives_in,
        "primitives_out": s.primitives_out, "fragments": s.fragments,
    });
    let l = &c.life;
    let figure_why = json!({
        "figure_vertices": 36 * l.figure_instances, "figure_laps": l.figure_laps,
        "figure_culled_instances": l.figure_culled_instances, "figure_hidden_instances": l.figure_hidden_instances,
        "figure_instances_by_band": l.figure_instances_by_band.to_vec(),
        "figure_band_edges": cubarium_gpu::wgpu_backend::render_core::figure_why::BAND_EDGES.to_vec(),
        "figure_upload_bytes": l.figure_upload_bytes, "figure_layer_px": l.figure_layer_px.to_vec(),
        "figure_stats": c.figure_stats.map(|s| json!({"coarse": stats(s.coarse), "fine": stats(s.fine)})),
        "fine": c.fine.map(|f| json!({
            "instances": f.instances, "entries": f.entries, "draws": f.draws, "faces": f.faces,
            "per_level": f.per_level.to_vec(), "fading": f.fading, "dropped": f.dropped, "live": f.live,
            "style_fading": f.style_fading, "bones": f.bones, "casters": f.casters, "cast_faces": f.cast_faces,
            "upload_bytes": f.upload_bytes,
        })),
    });
    if let (Some(all), serde_json::Value::Object(more)) = (counts.as_object_mut(), figure_why) {
        all.extend(more);
    }
    counts
}

fn load(dir: &Path) -> Result<(World, Flora, Fauna)> {
    if dir.join("world.voxel").is_file() {
        let s = cubarium_voxel_sim::saved::load(dir, &[]).map_err(anyhow::Error::msg)?;
        Ok((s.world, s.flora, s.fauna))
    } else {
        let s = cubarium_session::store::load_save(dir)?;
        Ok((s.world, s.flora, s.fauna))
    }
}

/// One reading: live and reserved bytes, and the live allocations by label (count, bytes).
#[derive(Clone, Default)]
struct Reading {
    live: u64,
    reserved: u64,
    by_label: BTreeMap<String, (u64, u64)>,
}

fn read(device: &wgpu::Device) -> Option<Reading> {
    let r = device.generate_allocator_report()?;
    let mut by_label: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for a in &r.allocations {
        let e = by_label.entry(a.name.clone()).or_default();
        e.0 += 1;
        e.1 += a.size;
    }
    Some(Reading { live: r.total_allocated_bytes, reserved: r.total_reserved_bytes, by_label })
}

fn mib(b: u64) -> f64 {
    b as f64 / (1u64 << 20) as f64
}

fn show(phase: &str, r: &Reading, top: usize) -> serde_json::Value {
    println!("== {phase}: live {:.1} MiB, reserved {:.1} MiB", mib(r.live), mib(r.reserved));
    let mut rows: Vec<_> = r.by_label.iter().collect();
    rows.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    for (name, (n, bytes)) in rows.iter().take(top) {
        println!("  {:>9.1} MiB  x{:<5} {name}", mib(*bytes), n);
    }
    json!({
        "phase": phase, "live_mib": mib(r.live), "reserved_mib": mib(r.reserved),
        "labels": rows.iter().map(|(name, (n, bytes))| json!({"label": name, "count": n, "mib": mib(*bytes)})).collect::<Vec<_>>(),
    })
}

/// The sampler's peak: the reading with the most live bytes, its phase, and the most reserved.
#[derive(Default)]
struct Peak {
    live: Reading,
    phase: String,
    reserved: u64,
}

/// STEP4-MEASURE: one counted frame (`Hosted::free_count_next`), drawn as the run goes on
/// (the camera still orbiting).
fn counted_frame(live: &mut Live) -> Result<cubarium_gpu::wgpu_backend::render_core::WorkCounts> {
    live.host.free_count_next();
    let (start, mut last) = (Instant::now(), Instant::now());
    loop {
        if let Some(c) = live.host.free_take_counts() {
            return Ok(c);
        }
        anyhow::ensure!(start.elapsed() < Duration::from_secs(30), "the counted frame never came");
        live.drain();
        let dt = last.elapsed().as_secs_f32();
        last = Instant::now();
        live.host.free_orbit(12.0 * dt, 0.0);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// STEP4-MEASURE: the run's pass means since `before`, then one counted frame drawn as the
/// run goes on (the camera still orbiting), as one `LIGHT_FRAME` line on stdout.
/// `hardware_sun_before`: whether the counted frame taken just before the timed window traced
/// its sun in hardware (REVIEW-RENDER-FIX: with the one after, the whole window traced; the
/// hardware sun, once compiled, stays).
fn light_frame(live: &mut Live, before: &cubarium::sink::gpu::voxel::hosted::HostedStats, hardware_sun_before: bool, distance: Distance) -> Result<()> {
    use cubarium::sink::gpu::voxel::hosted::{PASS_NAMES, PLANT_PASS_NAMES};
    let after = live.host.stats();
    let frames = after.pass_free_n - before.pass_free_n;
    anyhow::ensure!(frames > 0, "no timed free frames in the run");
    let mean = |name: &str| -> f64 {
        let i = PASS_NAMES.iter().position(|n| *n == name).expect("a pass name");
        (after.passes[i] - before.passes[i]) / frames as f64
    };
    let mut passes: serde_json::Map<String, serde_json::Value> =
        PASS_NAMES.iter().filter(|n| n.starts_with("free_")).map(|n| (n.to_string(), json!(mean(n)))).collect();
    for (i, name) in PLANT_PASS_NAMES.iter().enumerate() {
        passes.insert(name.to_string(), json!((after.plant_passes[i] - before.plant_passes[i]) / frames as f64));
    }
    let counts = counted_frame(live)?;
    let d = distance.json(live);
    let metric = json!({
        "distance": d["distance"], "opening_distance": d["opening_distance"],
        "asked_distance": d["asked_distance"], "eye_lift": d["eye_lift"],
        "hardware_sun_before": hardware_sun_before,
        "configured_sun": live.host.sun_shadows().name(),
        "frames": frames, "frame_gpu_ms": (after.free_gpu_ms - before.free_gpu_ms) / frames as f64,
        "terrain_shade_ms": mean("free_shade") + mean("free_extra"), "plant_pass_ms": mean("free_plants"),
        "figure_pass_ms": mean("free_figures"), "figure_cube_sun_ms": mean("free_figure_cube_sun"),
        "map_mean_ms": PLANT_PASS_NAMES.iter().enumerate().filter(|(_, n)| n.starts_with("sun_")).map(|(i, _)| (after.plant_passes[i] - before.plant_passes[i]) / frames as f64).sum::<f64>(),
        "map_worst_ms": after.shadow_map_max_ms, "passes": passes, "counts": counts_json(&counts),
    });
    println!("LIGHT_FRAME {metric}");
    Ok(())
}

/// One entry of `--shadow-cycle`: the variant and the picture's size.
fn cycle_entry(e: &str, size: (u32, u32)) -> Result<(&str, (u32, u32))> {
    match e.split_once('@') {
        None => Ok((e, size)),
        Some((v, wh)) => {
            let (w, h) = wh.split_once('x').context("V@WxH")?;
            Ok((v, (w.parse()?, h.parse()?)))
        }
    }
}

/// SHADOW-LOOK: the variants timed interleaved (one warm round untimed, then `cycles` timed
/// rounds of `window` seconds each, a second's switch first), the world running in a
/// downpour and the camera orbiting as `--run` does; then one counted frame each. Prints one
/// `SHADOW_CYCLE {json}` line: per entry, the free frames' mean GPU ms by pass and its counts.
fn shadow_cycle(live: &mut Live, args: &Args, size: (u32, u32)) -> Result<()> {
    use cubarium::sink::gpu::voxel::hosted::{PASS_NAMES, PLANT_PASS_NAMES};
    let entries: Vec<(&str, (u32, u32))> = args.shadow_cycle.iter().map(|e| cycle_entry(e, size)).collect::<Result<_>>()?;
    for (v, _) in &entries {
        shadow::edit(v).map(drop)?;
    }
    live.session.console("weather downpour");
    live.session.console("speed 1");
    live.session.console("p off");
    let run = |live: &mut Live, seconds: f64| -> Result<()> {
        let (start, mut last) = (Instant::now(), Instant::now());
        while start.elapsed().as_secs_f64() < seconds {
            live.drain();
            if let Some(e) = live.host.error() {
                anyhow::bail!("the renderer failed: {e}");
            }
            let dt = last.elapsed().as_secs_f32();
            last = Instant::now();
            live.host.free_orbit(12.0 * dt, 0.0);
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    };
    let switch = |live: &mut Live, v: &str, s: (u32, u32)| -> Result<()> {
        live.host.free_edit_look(shadow::edit(v)?);
        if live.size != s {
            live.host.free_set_size(s);
            live.size = s;
        }
        Ok(())
    };
    let n = PASS_NAMES.len();
    let mut sums = vec![(0u64, 0.0f64, vec![0.0f64; n], vec![0.0f64; PLANT_PASS_NAMES.len()], 0.0f64); entries.len()];
    for round in 0..=args.cycles {
        for (i, &(v, s)) in entries.iter().enumerate() {
            switch(live, v, s)?;
            run(live, if round == 0 { 2.0 } else { 1.0 })?;
            if round == 0 {
                continue;
            }
            let until = Instant::now() + Duration::from_secs(90);
            while counted_frame(live)?.hardware_sun != shadow::path(v)?.hardware() {
                anyhow::ensure!(Instant::now() < until, "wrong sun path before {v}");
                run(live, 0.5)?;
            }
            let before = live.host.begin_shadow_measurement();
            run(live, args.window)?;
            let after = live.host.stats();
            let e = &mut sums[i];
            e.4 = e.4.max(after.shadow_map_max_ms);
            e.0 += after.pass_free_n - before.pass_free_n;
            e.1 += after.free_gpu_ms - before.free_gpu_ms;
            for k in 0..n {
                e.2[k] += after.passes[k] - before.passes[k];
            }
            for k in 0..PLANT_PASS_NAMES.len() {
                e.3[k] += after.plant_passes[k] - before.plant_passes[k];
            }
        }
        eprintln!("hosted_vram: shadow round {round} done");
    }
    let mut out = Vec::new();
    for (i, &(v, s)) in entries.iter().enumerate() {
        switch(live, v, s)?;
        run(live, 1.0)?;
        let until = Instant::now() + Duration::from_secs(90);
        let counts = loop {
            let c = counted_frame(live)?;
            if c.hardware_sun == shadow::path(v)?.hardware() { break c; }
            anyhow::ensure!(Instant::now() < until, "wrong sun path after {v}");
            run(live, 0.5)?;
        };
        let (frames, gpu, passes, plants, worst) = &sums[i];
        anyhow::ensure!(*frames > 0 && counts.hardware_sun == shadow::path(v)?.hardware(), "no valid timing for {v}");
        let f = *frames as f64;
        let mut p: serde_json::Map<String, serde_json::Value> = PASS_NAMES.iter().enumerate()
            .filter(|(_, n)| n.starts_with("free_")).map(|(k, n)| (n.to_string(), json!(passes[k] / f))).collect();
        for (k, name) in PLANT_PASS_NAMES.iter().enumerate() {
            p.insert(name.to_string(), json!(plants[k] / f));
        }
        out.push(json!({"entry": args.shadow_cycle[i], "variant": v, "size": [s.0, s.1], "frames": frames,
            "map_worst_ms": worst, "map_mean_ms": PLANT_PASS_NAMES.iter().enumerate().filter(|(_, n)| n.starts_with("sun_")).map(|(i, _)| plants[i] / f).sum::<f64>(), "frame_gpu_ms": gpu / f, "passes": p, "counts": counts_json(&counts)}));
    }
    live.session.console("p on");
    println!("SHADOW_CYCLE {}", json!({"cycles": args.cycles, "window_s": args.window, "entries": out}));
    Ok(())
}

fn replay(live: &mut Live, root: &Path, zoom: &str, fine: bool) -> Result<()> {
    let factor = match zoom {
        "near" => 0.25, "middle" => 1.0, "far" => 2.0,
        _ => anyhow::bail!("unknown replay zoom {zoom}"),
    };
    let plant = std::fs::read_to_string(root.join("main/rcore_plant.wgsl"))?;
    let cull = std::fs::read_to_string(root.join("main/life_cull.wgsl"))?;
    let dir = root.join(if fine { "fine-on" } else { "fine-off" }).join(zoom);
    std::fs::create_dir_all(&dir)?;
    live.host.set_fine_enabled(fine);
    let mut camera = live.host.free_camera().context("free camera")?;
    camera.zoom *= factor;
    // Keep the hosted fine-model preparation close to the requested view. The
    // replay uses this exact camera even if interactive zoom encounters its ceiling.
    live.host.free_zoom(factor);
    live.session.console("weather downpour");
    live.session.console("speed 1");
    live.session.console("p off");
    let mut mismatch = false;
    for phase in 0..6 {
        // Six samples over the default 30-second gust, including its 2.3-second flutter.
        live.run_for(6.1)?;
        let look = live.host.free_look().context("free camera look")?;
        let capture = live.host.replay_plant_visibility(camera, look, live.size, &plant, &cull)?;
        let [a, b] = &capture.frames;
        let colour = a.0.chunks_exact(4).zip(b.0.chunks_exact(4)).filter(|(x,y)| x != y).count();
        let pick = a.1.iter().zip(&b.1).filter(|(x,y)| x[..2] != y[..2]).count();
        let surface = a.1.iter().zip(&b.1).filter(|(x,y)| x != y).count();
        mismatch |= colour + surface != 0;
        let result = json!({"phase":phase,"zoom":camera.zoom,"fine":fine,"size":capture.size,
            "clock":capture.clock,"tip_range":capture.tip_range,"growing":capture.growing,
            "fading":capture.fading,"colour_pixels":colour,"pick_pixels":pick,"full_surface_pixels":surface});
        println!("PLANT_REPLAY {result}");
        std::fs::write(dir.join(format!("{phase}.json")), result.to_string())?;
        for (arm, (rgba, ids)) in ["main", "branch"].into_iter().zip(capture.frames) {
            let prefix = format!("{phase}-{arm}");
            let png = std::fs::File::create(dir.join(format!("{prefix}.png")))?;
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(png), live.size.0, live.size.1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header()?.write_image_data(&rgba)?;
            std::fs::write(dir.join(format!("{prefix}.rgba32uint")), bytemuck::cast_slice(&ids))?;
        }
    }
    anyhow::ensure!(!mismatch, "plant replay differed; per-phase counts in {}", dir.display());
    Ok(())
}

/// FAR-COVER-2: an orbit arm by name: whether it indexes quad corners, and its far level.
fn orbit_arm(name: &str, base: cubarium_gpu::wgpu_backend::render_core::life::plant_far::FarSettings)
    -> Result<(bool, Option<cubarium_gpu::wgpu_backend::render_core::life::plant_far::FarSettings>)> {
    let mut parts = name.split('-');
    let head = parts.next().unwrap_or_default();
    let (mut indexed, mut far) = match head {
        "cells" => (false, None),
        "indexed" => (true, None),
        h if h.starts_with("far") => (false, Some(cubarium_gpu::wgpu_backend::render_core::life::plant_far::FarSettings {
            px: h[3..].parse().with_context(|| format!("arm {name}: far<PX>"))?, ..base })),
        _ => anyhow::bail!("unknown orbit arm {name}"),
    };
    for p in parts {
        match (p, far.as_mut()) {
            ("indexed", _) => indexed = true,
            ("fill", Some(f)) => f.fill = true,
            (b, Some(f)) if b.starts_with("band") => f.band = b[4..].parse().with_context(|| format!("arm {name}: band<B>"))?,
            _ => anyhow::bail!("unknown orbit arm part {p} in {name}"),
        }
    }
    Ok((indexed, far))
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    if args.vine_depth_check {
        cubarium_gpu::wgpu_backend::mesh_core::enable_vine_depth_comparison();
    }
    let root = std::env::current_dir()?;
    let (world, flora, fauna) = load(&args.save)?;
    let config = root.join(&args.config);
    let size = (args.width, args.height);
    let mut sizes = Vec::new();
    for s in &args.resize {
        let (w, h) = s.split_once('x').context("--resize takes WxH")?;
        sizes.push((w.parse::<u32>()?, h.parse::<u32>()?));
    }
    cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
    let gpu = cubarium::sink::gpu::voxel::warm::shared_gpu()?;
    println!("device: {}", gpu.name);
    // PLANT-WHY: the plant probe this run draws with (`CUBARIUM_PLANT_WHY`; an unknown name
    // stops here).
    println!("plant_why: {}", cubarium_gpu::wgpu_backend::render_core::plant_why::PlantWhy::get().name());

    let phase = Arc::new(Mutex::new(String::from("open")));
    let peak = Arc::new(Mutex::new(Peak::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = {
        let (gpu, phase, peak, stop) = (gpu.clone(), phase.clone(), peak.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Some(r) = read(&gpu.device)
                    && let Ok(mut p) = peak.lock()
                {
                    p.reserved = p.reserved.max(r.reserved);
                    if r.live > p.live.live {
                        p.phase = phase.lock().map(|s| s.clone()).unwrap_or_default();
                        p.live = r;
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let set_phase = |name: &str| {
        if let Ok(mut p) = phase.lock() {
            *p = name.to_string();
        }
    };

    let mut phases = Vec::new();
    let t0 = Instant::now();
    set_phase("install");
    // World 5's sky bake advances by a fixed amount per submitted frame. Its inputs are
    // world-space. Give it a small presentation while it works, then draw at the asked size.
    let install_size = if args.one_light_cameras.is_some() { (320, 180) } else { size };
    let mut live = Live::open(&config, &root, install_size, world, flora, fauna, !args.no_warm)?;
    if let Some(mode) = args.figure_sun {
        mode.apply(&live);
    }
    // These named comparisons predate the new app look. Preserve their reference arm
    // when repeated from a recorded command, including whether fine models were loaded.
    let historical_comparison = args.taa_capture.is_some() || args.one_light_cameras.is_some()
        || args.plant_replay.is_some() || args.plant_capture.is_some() || args.far_capture.is_some()
        || args.plant_orbit_count || !args.shadow_cycle.is_empty();
    let fine = args.fine || (!historical_comparison && !args.no_fine);
    live.host.set_fine_enabled(fine);
    if args.four_samples || (historical_comparison && !args.one_sample && !args.taa) {
        live.host.set_antialiasing(cubarium_voxel::registry::Antialiasing::FourSamples);
    }
    if args.one_sample {
        live.host.free_edit_look(|look| {
            use cubarium_gpu::wgpu_backend::render_core::{Antialias, Primary};
            look.primary = Primary::Mesh { samples: 1 };
            look.aa = Antialias::None;
            look.temporal = None;
        });
    }
    if args.non_indexed_plant_quads {
        live.host.free_edit_look(|l| l.indexed_plant_quads = false);
    } else if args.indexed_plant_quads {
        live.host.free_edit_look(|l| l.indexed_plant_quads = true);
    }
    let far_base = cubarium_gpu::wgpu_backend::render_core::life::plant_far::FarSettings {
        px: args.far_cover.unwrap_or(2.0), band: args.far_band, fill: args.far_fill, budget: args.far_budget,
    };
    if args.far_cover.is_some() { live.host.free_edit_look(|l| l.far_cover = Some(far_base)); }
    let orbit_arms = args.orbit_arms.iter().map(|a| orbit_arm(a, far_base)).collect::<Result<Vec<_>>>()?;
    if args.taa { live.host.free_enable_temporal(); }
    use cubarium_voxel::registry::SunShadows;
    match args.sun.as_str() {
        "app" if args.shadow.is_none() && (args.plant_capture.is_some() || args.far_capture.is_some()) => {
            live.host.set_sun_shadows(SunShadows::Map);
        }
        "app" if args.shadow.is_none() && (args.taa_capture.is_some() || args.one_light_cameras.is_some()
            || args.plant_orbit_count || args.plant_replay.is_some()) =>
        {
            live.host.set_sun_shadows(SunShadows::Traced);
        }
        "app" => {}
        "terrain" => live.host.free_edit_look(|l| l.sun = cubarium_gpu::wgpu_backend::render_core::SunPath::HardwareTerrain),
        other => anyhow::bail!("--sun takes app or terrain, not {other}"),
    }
    if let Some(v) = &args.shadow {
        anyhow::ensure!(args.sun == "app", "--shadow sets the sun itself: leave --sun at app");
        live.host.free_edit_look(shadow::edit(v)?);
        eprintln!("hosted_vram: shadow variant {v}");
    }
    let at = live.pause_at(None, Duration::from_secs(240))?;
    eprintln!("hosted_vram: paused at tick {at} after {:.1} s", t0.elapsed().as_secs_f64());
    set_phase("first frame");
    live.first_frame(Duration::from_secs(240))?;
    eprintln!("hosted_vram: first free frame after {:.1} s", t0.elapsed().as_secs_f64());
    let distance = Distance::open(&mut live, args.orbit_distance)?;
    phases.push(show(&format!("first frame {}x{}", install_size.0, install_size.1), &read(&gpu.device).unwrap_or_default(), args.top));
    set_phase(&format!("settle {}x{}", install_size.0, install_size.1));
    if args.frozen_vines {
        live.host.free_place(cubarium_gpu::wgpu_backend::render_core::CoreCamera::perspective(
            [78.80925,27.007225,399.67487],0.,26.565052,35.,101.49103));
    }
    let n = live.run_for(args.settle)?;
    eprintln!("hosted_vram: {n} settle frames");
    phases.push(show(&format!("settled {}x{}", install_size.0, install_size.1), &read(&gpu.device).unwrap_or_default(), args.top));
    if let Some(dir) = &args.taa_capture { temporal::capture(&mut live, dir, args.cameras.as_ref().unwrap(), args.proof)?; }
    if let Some(dir) = &args.plant_capture {
        plant_quads::capture(&mut live, dir, args.cameras.as_ref().unwrap(), args.plant_film)?;
    }
    if let Some(dir) = &args.far_capture {
        let arms: Vec<far_cover::Arm> = args.orbit_arms.iter().zip(&orbit_arms).map(|(n, a)| (n.clone(), a.1)).collect();
        far_cover::capture(&mut live, dir, args.cameras.as_ref().unwrap(), &arms, args.far_film)?;
    }
    if args.plant_orbit_count {
        let cam = live.host.free_camera().context("no benchmark camera")?;
        let distance_json = distance.json(&live);
        live.host.with_frozen_free_view(cam, size, |gpu, renderer, core, look| {
            // FAR-COVER-2: the far level built through before any arm is counted.
            if let Some(far) = orbit_arms.iter().find_map(|a| a.1) {
                let mode = cubarium_gpu::wgpu_backend::render_core::CoreLook { far_cover: Some(far), ..look };
                let mut n = 0;
                while core.far_cover_waiting() > 0 && n < 400 {
                    core.render(gpu, renderer, &cam.view(size), mode, size)?;
                    n += 1;
                }
                anyhow::ensure!(core.far_cover_waiting() == 0, "the far level still has bricks to build");
                eprintln!("hosted_vram: far level built after {n} more frames");
            }
            core.set_counting(gpu, true);
            let result = (|| -> Result<()> {
                for angle in [0.0, 90.0, 180.0, 270.0] {
                    let mut pose = cam;
                    pose.yaw_deg += angle;
                    for (name, (indexed, far)) in args.orbit_arms.iter().zip(&orbit_arms) {
                        let mode = cubarium_gpu::wgpu_backend::render_core::CoreLook { indexed_plant_quads: *indexed, far_cover: *far, ..look };
                        if args.vine_depth_check {
                            core.set_presentation_seconds(Some(0.0));
                            core.set_fine_clock(0.0);
                            let mut previous = pose;
                            previous.yaw_deg -= 12.0 / 60.0;
                            core.render(gpu, renderer, &previous.view(size), mode, size)?;
                            for _ in 0..128 {
                                if !core.shadow_work_pending() { break; }
                                core.render(gpu, renderer, &previous.view(size), mode, size)?;
                            }
                            anyhow::ensure!(!core.shadow_work_pending(), "shadow map still updating at yaw {angle}");
                        }
                        let (rgba, _) = core.render(gpu, renderer, &pose.view(size), mode, size)?;
                        let stats = core.far_cover_stats().map(|s| json!({"frames": s.frames, "built": s.built, "built_last": s.built_last,
                            "built_max": s.built_max, "waiting": s.waiting, "changed": s.changed, "restarts": s.restarts,
                            "pages": s.pages, "bytes": s.bytes}));
                        let mut line = json!({"yaw": pose.yaw_deg, "arm": name, "indexed": indexed,
                            "far": far.map(|f| json!({"px": f.px, "band": f.band, "fill": f.fill})),
                            "counts": counts_json(&core.work_counts(gpu)?), "far_stats": stats});
                        if let (Some(o), Some(d)) = (line.as_object_mut(), distance_json.as_object()) {
                            o.extend(d.clone());
                        }
                        println!("PLANT_ORBIT {line}");
                        if args.vine_depth_check {
                            let surface = core.read_surface(gpu)?;
                            use cubarium_gpu::wgpu_backend::render_core::VineDepthReference;
                            for path in [VineDepthReference::Terrain, VineDepthReference::Figure] {
                                core.set_vine_depth_reference(Some(path));
                                let (reference, _) = core.render(gpu, renderer, &pose.view(size), mode, size)?;
                                let picks = core.read_surface(gpu)?;
                                let diff = rgba.iter().zip(&reference).filter(|(a, b)| a != b).count();
                                let pick_diff = surface.iter().zip(&picks).filter(|(a, b)| a != b).count();
                                println!("VINE_FRAME yaw={angle} reference={path:?} differing_rgba_bytes={diff} differing_picks={pick_diff}");
                                anyhow::ensure!(diff == 0 && pick_diff == 0, "vine-depth mismatch against {path:?} at yaw {angle}");
                            }
                            core.set_vine_depth_reference(None);
                        }
                    }
                }
                Ok(())
            })();
            core.set_counting(gpu, false);
            result
        })?;
    }
    if args.count_only {
        live.host.free_count_still();
        let start = Instant::now();
        loop {
            live.drain();
            if let Some(c) = live.host.free_take_counts() {
                let mut line = counts_json(&c);
                distance.add_to(&live, &mut line);
                println!("COUNT_FRAME {line}");
                break;
            }
            anyhow::ensure!(start.elapsed() < Duration::from_secs(30), "the counted frame never came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    if let Some(cameras) = args.one_light_cameras.as_ref() {
        let start = Instant::now();
        loop {
            let counts = counted_frame(&mut live)?;
            live.drain();
            let baked = live.latest.as_ref().is_some_and(|f| f.lighting_ready);
            let unlit = live.host.stats().unlit;
            eprintln!("comparison readiness after {:.1}s: hardware_sun={} baked={baked} unlit={unlit}",
                      start.elapsed().as_secs_f64(), counts.hardware_sun);
            if counts.hardware_sun && baked && !unlit { break; }
            anyhow::ensure!(start.elapsed() < Duration::from_secs(140), "lighting did not settle");
            live.run_for(2.0)?;
        }
        live.host.free_set_size(size);
        live.size = size;
        live.latest = None;
        live.settled(Duration::from_millis(500), Duration::from_millis(100), Duration::from_secs(15))?;
        for &proof in &args.one_light_proof {
            let crop = <[u32; 6]>::try_from(args.one_light_crop.as_slice()).ok();
            one_light::compare(&live.host, size, cameras, args.out.as_ref().unwrap(), proof, crop)?;
        }
    }
    if let Some(dir) = &args.plant_replay { replay(&mut live, dir, &args.replay_zoom, fine)?; }
    for s in sizes {
        set_phase(&format!("resize to {}x{}", s.0, s.1));
        live.host.free_set_size(s);
        live.size = s;
        let n = live.run_for(args.hold)?;
        eprintln!("hosted_vram: {n} frames at {}x{}", s.0, s.1);
        phases.push(show(&format!("held {}x{}", s.0, s.1), &read(&gpu.device).unwrap_or_default(), args.top));
    }
    if !args.shadow_cycle.is_empty() {
        shadow_cycle(&mut live, &args, size)?;
    }
    let far_upkeep = |live: &mut Live, when: &str| -> Result<()> {
        if args.far_cover.is_none() { return Ok(()); }
        let cam = live.host.free_camera().context("no camera")?;
        let s = live.host.with_frozen_free_view(cam, size, |_, _, core, _| Ok(core.far_cover_stats()))?;
        if let Some(s) = s {
            println!("FAR_UPKEEP {}", json!({"when": when, "frames": s.frames, "built": s.built, "built_max": s.built_max,
                "waiting": s.waiting, "changed": s.changed, "restarts": s.restarts, "pages": s.pages, "bytes": s.bytes,
                "changed_built": s.changed_built, "changed_frames": s.changed_frames, "changed_max": s.changed_max,
                "changed_wait_max": s.changed_wait_max}));
        }
        Ok(())
    };
    if args.run > 0.0 { far_upkeep(&mut live, "before the run")?; }
    if args.frozen_vines {
        let (_, vines) = live.host.vine_counts().context("no hosted vine frame")?;
        anyhow::ensure!(vines.waiting == 0 && vines.fading == 0, "vine bricks still building; increase settle");
        let cam = live.host.free_shown_camera().context("no shown camera")?;
        live.host.with_frozen_free_frame(|gpu,renderer,core,look| {
            let view = cam.view(size);
            core.set_fine_clock(0.);
            core.set_presentation_seconds(Some(0.));
            core.reset_water_weather();
            core.reset_history();
            core.set_counting(gpu,false);
            core.render(gpu,renderer,&view,look,size)?;
            let before = core.hardware_sun_drawn();
            let start = Instant::now();
            let mut sum = [0.;5];
            let mut frames = 0u32;
            while start.elapsed().as_secs_f64() < args.run {
                let (_, t) = core.render(gpu,renderer,&view,look,size)?;
                let t = t.context("GPU timestamps unavailable")?;
                for (out,v) in sum.iter_mut().zip([t.frame()+t.resolve,t.raster,t.shade,t.extra,t.resolve]) { *out += v; }
                frames += 1;
            }
            anyhow::ensure!(frames > 0, "empty timing window");
            let [frame,raster,shade,extra,resolve] = sum.map(|v|v/f64::from(frames));
            core.set_counting(gpu,true);
            core.render(gpu,renderer,&view,look,size)?;
            let counts = core.work_counts(gpu)?;
            println!("LIGHT_FRAME {}",json!({"hardware_sun_before":before,"counts":counts_json(&counts),
                "frames":frames,"frame_gpu_ms":frame,"vine":vines,"passes":{"free_raster":raster,"free_shade":shade,"free_extra":extra,"resolve":resolve}}));
            Ok(())
        })?;
    } else if args.run > 0.0 {
        set_phase("running");
        // REVIEW-RENDER-FIX: whether the sun traced in hardware as the timed window opens (a
        // counted frame of its own, outside the window's means).
        let hardware_sun_before = if args.light_frame { counted_frame(&mut live)?.hardware_sun } else { false };
        let before = live.host.begin_shadow_measurement();
        if args.light_frame {
            eprintln!("LIGHT_BEGIN");
        }
        let base = read(&gpu.device).unwrap_or_default();
        let mut most: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        let mut most_live = 0u64;
        live.session.console("weather downpour");
        live.session.console("speed 1");
        live.session.console("p off");
        if std::env::var_os("CUBARIUM_SHADOW_COUNTS").is_some() { eprintln!("SHADOW_COUNT_BEGIN"); }
        let (start, mut last, mut sampled) = (Instant::now(), Instant::now(), Instant::now());
        let mut n = 0u64;
        while start.elapsed().as_secs_f64() < args.run {
            n += u64::from(live.drain().is_some());
            let dt = last.elapsed().as_secs_f32();
            last = Instant::now();
            live.host.free_orbit(12.0 * dt, 0.0);
            if sampled.elapsed() >= Duration::from_millis(250)
                && let Some(r) = read(&gpu.device)
            {
                sampled = Instant::now();
                most_live = most_live.max(r.live);
                for (k, v) in r.by_label {
                    let e = most.entry(k).or_default();
                    *e = (e.0.max(v.0), e.1.max(v.1));
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if std::env::var_os("CUBARIUM_SHADOW_COUNTS").is_some() { eprintln!("SHADOW_COUNT_END"); }
        if args.light_frame {
            light_frame(&mut live, &before, hardware_sun_before, distance)?;
        }
        live.session.console("p on");
        eprintln!("hosted_vram: {n} frames running");
        far_upkeep(&mut live, "after the run")?;
        println!("== running {:.0} s: largest live {:.1} MiB (paused {:.1}); labels that grew:", args.run, mib(most_live), mib(base.live));
        let mut grew: Vec<_> = most.iter().map(|(k, v)| (k.clone(), v.1, base.by_label.get(k).map_or(0, |b| b.1))).filter(|r| r.1 > r.2).collect();
        grew.sort_by(|a, b| (b.1 - b.2).cmp(&(a.1 - a.2)));
        for (k, m, b) in grew.iter().take(args.top) {
            println!("  +{:>8.1} MiB  ({:.1} -> {:.1})  {k}", mib(m - b), mib(*b), mib(*m));
        }
        phases.push(json!({"phase": "running", "largest_live_mib": mib(most_live),
            "grew": grew.iter().map(|(k, m, b)| json!({"label": k, "from_mib": mib(*b), "to_mib": mib(*m)})).collect::<Vec<_>>()}));
    }
    stop.store(true, Ordering::Relaxed);
    let _ = sampler.join();
    let p = peak.lock().map_err(|_| anyhow::anyhow!("peak poisoned"))?;
    let peak_json = show(&format!("PEAK (during {})", p.phase), &p.live, args.top);
    println!("peak reserved {:.1} MiB", mib(p.reserved));
    if let Some(out) = &args.out {
        std::fs::write(out, serde_json::to_string_pretty(&json!({
            "device": gpu.name, "size": [size.0, size.1], "phases": phases, "peak": peak_json, "peak_reserved_mib": mib(p.reserved),
        }))?)?;
    }
    drop(p);
    live.close();
    Ok(())
}
